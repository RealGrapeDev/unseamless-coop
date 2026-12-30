//! The link lives through a guest's scene (docs/plans/2026-12-28/07-a-guests-rest-plays-its-own-scene.md decision 8, PORT item
//! 192, live switch `scene_net_drain`; the rules are `unseamless_core::own_scene`).
//!
//! While a scene plays, this game does not run the world's network readers; a guest alone in one leaves everything the host
//! sends in its receive pool (2048 chunks, 4096 with `recv_pool_large`), and an empty pool closes the link (live, 2026-12-09).
//! Four message types make up the bulk (in the worst window of fourteen host logs outside a death, 520 of 538 chunks a second):
//! - 0x01 and 0x04, the players' and enemies' states. The game sends types 0 to 6 unreliably; the next one replaces them;
//! - 0x24 and 0x26, "this character / my player got that effect" (time given, effect id; `0x1403EE690` takes the time that has
//!   passed off a lasting one). Reliable, and sent again every frame while something keeps giving the effect: a host at a grace
//!   sends 200 a second.
//!
//! So while a scene plays on a guest, and only while the game itself has stopped asking for them, they are read away with the
//! game's own poll `0x140CB1EE0(session manager, type, buffer, size) -> length` (it unlinks one message of one member, frees its
//! chunks and returns its length: `0x142042C50`). State messages are dropped. Of each effect the last message is kept, and the
//! game's next own read of that type gets it back through net_trace's per-member read hook ([`hand_back`]), before anything
//! newer: the game's own handler applies it, as it would have applied the queue after the scene.

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::own_scene::{self as rule, Effect, Kept};

const POLL_OFFSET: usize = 0x1_40cb_1ee0 - 0x1_4000_0000;
const POLL_PROLOGUE: [u8; 20] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x41, 0x56, 0x41, 0x57,
];
/// More than any message of the four types.
const BUFFER: usize = 4096;
const LINE_EVERY: Duration = Duration::from_secs(2);
const LINES_MAX: u32 = 300;

static BASE: AtomicUsize = AtomicUsize::new(0);
static POLL_OK: AtomicBool = AtomicBool::new(false);
/// net_trace's per-member read is hooked: without it nobody could say whether the game still reads, nor hand an effect back.
static READ_HOOKED: AtomicBool = AtomicBool::new(false);
static LINES: AtomicU32 = AtomicU32::new(0);
/// When the game last asked for a player state by itself (`net_watch::mono_ms`; 0: never).
static GAME_ASKED: AtomicU64 = AtomicU64::new(0);
static KEPT: Mutex<Kept> = Mutex::new(Kept::new());
/// How many are kept (the read hook's first look).
static KEPT_N: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread is inside this module's own poll.
    static OURS: Cell<bool> = const { Cell::new(false) };
}

/// What was read away since the last line.
struct Window {
    /// It is this player's own scene.
    own: bool,
    since: Instant,
    line_at: Instant,
    /// Messages read of [`rule::STATE_KINDS`] and [`rule::EFFECT_KINDS`].
    read: [u32; 4],
}
static WINDOW: Mutex<Option<Window>> = Mutex::new(None);

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let ok = crate::door_watch::code_matches(base + POLL_OFFSET, &POLL_PROLOGUE);
    POLL_OK.store(ok, Ordering::Relaxed);
    if !ok {
        log::warn!("scene_drain: the game's message poll does not read as expected; the host's messages wait in the pool while a scene plays");
    }
}

/// net_trace hooked the per-member read.
pub(crate) fn read_hooked() {
    READ_HOOKED.store(true, Ordering::Relaxed);
}

/// Whether the read that runs on this thread is this module's own.
pub(crate) fn ours() -> bool {
    OURS.with(Cell::get)
}

/// The per-member read, asked by the game itself: a kept effect message of this member goes into its buffer (Some: its length)
/// in place of the queue's next one.
pub(crate) fn hand_back(from: impl FnOnce() -> u64, kind: u32, buf: usize, size: u32) -> Option<u32> {
    let kind = (kind & 0xff) as u8;
    if kind == rule::STATE_KINDS[0] {
        GAME_ASKED.store(crate::net_watch::mono_ms().max(1), Ordering::Relaxed);
        return None;
    }
    if KEPT_N.load(Ordering::Relaxed) == 0 || !rule::EFFECT_KINDS.contains(&kind) || buf < 0x10000 {
        return None;
    }
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let effect = kept.take(from(), kind, size as usize);
    KEPT_N.store(kept.len(), Ordering::Relaxed);
    drop(kept);
    let effect = effect?;
    let bytes = effect.bytes();
    // SAFETY: the reader's own buffer of `size` bytes, no smaller than the message (checked by `take`).
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len()) };
    Some(bytes.len() as u32)
}

/// The per-member read, asked by this module: an effect message is kept.
pub(crate) fn took(from: u64, kind: u32, buf: usize, len: u32) {
    let kind = (kind & 0xff) as u8;
    if !rule::EFFECT_KINDS.contains(&kind) || buf < 0x10000 || len as usize > BUFFER {
        return;
    }
    // SAFETY: this module's own buffer, `len` bytes of it just written by the game's read.
    let bytes = unsafe { std::slice::from_raw_parts(buf as *const u8, len as usize) };
    let Some(effect) = Effect::new(from, kind, bytes) else { return };
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.put(effect);
    KEPT_N.store(kept.len(), Ordering::Relaxed);
}

fn forget_kept() {
    if KEPT_N.swap(0, Ordering::Relaxed) != 0 {
        KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }
}

/// The live session manager of a guest whose session runs (protocol 6).
fn guest_session() -> Option<usize> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let at = s as *const CSSessionManager as usize;
        let runs = crate::session::read(s).lobby_state == LobbyState::Client && crate::patch::field::<u32>(at, 0x10) == 6;
        runs.then_some(at)
    })
    .flatten()
}

/// One message of `kind` read away; false: none left.
fn read_one(sm: usize, kind: u8, buf: &mut [u64; BUFFER / 8]) -> bool {
    let site = BASE.load(Ordering::Relaxed) + POLL_OFFSET;
    OURS.with(|o| o.set(true));
    // SAFETY: the byte-checked poll every handler of the game uses, on the game thread, with the live session manager and a
    // buffer of the size named.
    let len = unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, u32, *mut u64, u32) -> u32>(site)(sm, u32::from(kind), buf.as_mut_ptr(), BUFFER as u32)
    };
    OURS.with(|o| o.set(false));
    len != 0
}

/// Every frame, from cutscene_watch's tick: `playing` a scene plays on this game, `own` it is this player's own.
pub(crate) fn frame(playing: bool, own: bool) {
    let loading = crate::join_speed::in_load();
    let session = guest_session().filter(|_| !loading);
    if session.is_none() {
        forget_kept();
    }
    let asked = Some(GAME_ASKED.load(Ordering::Relaxed))
        .filter(|t| *t != 0)
        .map(|t| Duration::from_millis(crate::net_watch::mono_ms().saturating_sub(t)));
    let on = POLL_OK.load(Ordering::Relaxed) && READ_HOOKED.load(Ordering::Relaxed) && crate::solo_rules::live_scene_net_drain();
    let Some(sm) = session.filter(|_| rule::drains(on, true, playing, asked)) else {
        if !playing || session.is_none() {
            finish_line();
        }
        return;
    };
    let mut buf = [0u64; BUFFER / 8];
    let mut read = [0u32; 4];
    for (n, kind) in read.iter_mut().zip(rule::STATE_KINDS.into_iter().chain(rule::EFFECT_KINDS)) {
        let effect = rule::EFFECT_KINDS.contains(&kind);
        while *n < rule::DRAIN_PER_FRAME {
            // With no room left for one more, the rest wait in the pool.
            if effect && KEPT_N.load(Ordering::Relaxed) >= rule::KEPT_MAX {
                break;
            }
            if !read_one(sm, kind, &mut buf) {
                break;
            }
            *n += 1;
        }
    }
    let now = Instant::now();
    let Ok(mut window) = WINDOW.try_lock() else { return };
    let w = window.get_or_insert(Window { own, since: now, line_at: now, read: [0; 4] });
    for (sum, n) in w.read.iter_mut().zip(read) {
        *sum += n;
    }
    if now.saturating_duration_since(w.line_at) >= LINE_EVERY {
        w.line_at = now;
        let read = std::mem::take(&mut w.read);
        write_line(own, now.saturating_duration_since(w.since), read);
    }
}

/// The scene is over: what the last window read.
fn finish_line() {
    let Some(w) = WINDOW.try_lock().ok().and_then(|mut w| w.take()) else { return };
    write_line(w.own, w.since.elapsed(), w.read);
}

fn write_line(own: bool, since: Duration, read: [u32; 4]) {
    if !crate::door_watch::take_line(&LINES, LINES_MAX, "scene_drain: lines") {
        return;
    }
    log::info!(
        "net: {} {:.1} s, drained 0x01 x{} 0x04 x{}, 0x24 x{} 0x26 x{} ({} different ones kept), other kinds unread [{}]",
        if own { "own scene" } else { "scene" },
        since.as_secs_f32(),
        read[0],
        read[1],
        read[2],
        read[3],
        KEPT_N.load(Ordering::Relaxed),
        unread_text(&crate::net_trace::read_notes(), Instant::now())
    );
}

/// The types that were read steadily and are not now, with their rate then (from any member, the largest).
fn unread_text(notes: &[((u64, u8), crate::net_trace::ReadNote)], now: Instant) -> String {
    let mut kinds: std::collections::BTreeMap<u8, f32> = std::collections::BTreeMap::new();
    for ((_, kind), n) in notes {
        if n.per_s >= 0.5 && now.saturating_duration_since(n.last) >= Duration::from_secs(1) {
            let rate = kinds.entry(*kind).or_default();
            *rate = rate.max(n.per_s);
        }
    }
    kinds.iter().map(|(k, r)| format!("{k:#04x} {r:.0}/s")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kept effect goes back to the read of its own member and type, once, and never into a buffer it does not fit in.
    #[test]
    fn a_kept_effect_is_handed_back_once() {
        let message = [1u32, 4289];
        took(7, 0x26, message.as_ptr() as usize, 8);
        took(7, 0x26, [2u32, 4289].as_ptr() as usize, 8);
        took(7, 0x01, message.as_ptr() as usize, 8);
        let mut out = [0u32; 4];
        let at = out.as_mut_ptr() as usize;
        assert_eq!(hand_back(|| 9, 0x26, at, 8), None, "another member's queue");
        assert_eq!(hand_back(|| 7, 0x24, at, 16), None, "another type");
        assert_eq!(hand_back(|| 7, 0x26, at, 8), Some(8));
        assert_eq!(out[..2], [2, 4289], "the last one");
        assert_eq!(hand_back(|| 7, 0x26, at, 8), None);
        took(7, 0x26, message.as_ptr() as usize, 8);
        forget_kept();
        assert_eq!(hand_back(|| 7, 0x26, at, 8), None);
        assert!(!ours());
    }
}
