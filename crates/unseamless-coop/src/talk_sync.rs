//! Fork (2026-12-02): NPC dialogue is heard by both players. Owner: "any dialogue that plays is played
//! for the guest so they can hear what is going on? Same with the dialogue skipping if the host skips
//! dialogue it should also skip for the guest", "If the guest talks to any NPC, the host should also be
//! able to hear NPC talking to the guest."
//!
//! Static analysis of 2.7.2.0 (read-only): a conversation runs only in the talking player's game. Each
//! NPC's talk script (`TalkScript`, its talk ESD id at +0x20, its map block at +0x58) owns a talk
//! instance at +0x28 (`CSNpcTalkIns`: +0x04 base talk id, +0x08 line index, +0x2D active, +0x2F
//! unskippable, +0x50 fixed time (-1.0 = by the voice), +0x54 elapsed, +0x58 the line's duration).
//! `TalkScript::Update` `0x140EA2B10(script, dt)` runs every frame for scripts near the player; the line
//! driver below it moves to the next line when the elapsed time reaches the duration (or the player
//! skips). `0x140E9CE20(ti, talk id, a2, flag, unskippable, style)` starts a talk on an instance
//! (voice from the NPC, subtitle) without the "heard" flags of the talk command's wrapper;
//! `0x140E9D380(ti)` ends it.
//!
//! So, inside a hook on `TalkScript::Update` (before it runs, registers untouched):
//! - **The talker:** a script whose instance is active and whose (base, line) changed is reported as
//!   `Progress` kind [`KIND_LINE`]; its end as [`KIND_END`]. Whoever talks drives the lines and skips.
//! - **The listener:** a reported line for a script this game also runs starts the same talk on its own
//!   instance, unskippable (the listener cannot skip), and moves it on (elapsed = duration) until it is at
//!   the talker's line; an end ends it. A listener already in its own conversation with that NPC is left
//!   alone. Too far away (no update for that script) -> nothing is played.
//!
//! Live switch `talk_sync`.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};

/// `Progress` kind: the talker's NPC is on a line (`id` = base talk id, `who` = "name|esd|block|line").
pub const KIND_LINE: u8 = 11;
/// `Progress` kind: the talker's conversation ended (`id` = base talk id, `who` = "name|esd|block").
pub const KIND_END: u8 = 12;
/// A listened conversation with no news for this long is dropped.
const REMOTE_STALE: Duration = Duration::from_secs(30);

const UPDATE_OFFSET: usize = 0x1_40ea_2b10 - 0x1_4000_0000;
const UPDATE_PROLOGUE: [u8; 11] = [0xF3, 0x0F, 0x11, 0x4C, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
const START_OFFSET: usize = 0x1_40e9_ce20 - 0x1_4000_0000;
const START_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x48, 0x89, 0x68, 0x10];
const END_OFFSET: usize = 0x1_40e9_d380 - 0x1_4000_0000;
const END_PROLOGUE: [u8; 10] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10];

const SCRIPT_ESD: usize = 0x20;
const SCRIPT_TI: usize = 0x28;
const SCRIPT_BLOCK: usize = 0x58;
const TI_BASE: usize = 0x04;
const TI_LINE: usize = 0x08;
const TI_ACTIVE: usize = 0x2D;
const TI_ELAPSED: usize = 0x54;
const TI_DURATION: usize = 0x58;

static BASE: AtomicUsize = AtomicUsize::new(0);

/// A talk script: (talk ESD id, map block).
type Key = (i32, u32);

struct Listened {
    base: i32,
    line: i32,
    ended: bool,
    at: Instant,
    /// Whether this game started the talk on its instance (so it may move it on / end it).
    started: bool,
    /// This game's talk instance for that NPC (an address to compare, never kept to read later).
    ti: usize,
}

#[derive(Default)]
struct State {
    /// This game's own conversations: the last (base, line) reported per script.
    own: HashMap<Key, (i32, i32)>,
    /// The other player's conversations this game plays along.
    listened: HashMap<Key, Listened>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Received lines / ends, waiting for the next update of their script.
static INBOX: Mutex<Vec<(Key, i32, i32, bool)>> = Mutex::new(Vec::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

/// Install the update hook (boot, with `gameplay.solo_rules`).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let sites = [
        ("talk script update", base + UPDATE_OFFSET, &UPDATE_PROLOGUE[..]),
        ("talk start", base + START_OFFSET, &START_PROLOGUE[..]),
        ("talk end", base + END_OFFSET, &END_PROLOGUE[..]),
    ];
    for (name, site, bytes) in sites {
        if !code_reads(site, bytes) {
            log::warn!("talk_sync: {name} at {site:#x} does not read as expected; dialogue sync off");
            return;
        }
    }
    // SAFETY: a byte-checked function entry; the callback only reads the script, and calls the game's own
    // talk start / end on this script's instance, on the thread that is updating it.
    let hook = unsafe {
        hook_closure_jmp_back(
            base + UPDATE_OFFSET,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    // ilhook's saved registers of this call (rcx = the script); inside the install's unsafe.
                    let script = (*regs).rcx as usize;
                    on_update(script);
                }));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("talk_sync: talk script update hooked at {:#x}", base + UPDATE_OFFSET);
        }
        Err(e) => log::warn!("talk_sync: talk script update hook failed: {e:?}"),
    }
}

/// From flag_sync's receiver (game thread): the other player's conversation moved.
pub fn on_progress(kind: u8, base: u32, who: &str) {
    let mut parts = who.split('|').skip(1);
    let esd = parts.next().and_then(|v| v.parse::<i32>().ok());
    let block = parts.next().and_then(|v| v.parse::<u32>().ok());
    let line = parts.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    let (Some(esd), Some(block)) = (esd, block) else { return };
    if let Ok(mut inbox) = INBOX.lock()
        && inbox.len() < 256
    {
        inbox.push(((esd, block), base as i32, line, kind == KIND_END));
    }
}

/// Whether the other player is in a conversation with the NPC whose talk instance is `ti` (owner: "Only
/// one person should be able to talk / interact with the NPC at any given time").
pub fn busy_elsewhere(ti: usize) -> bool {
    ti >= 0x10000
        && crate::solo_rules::live_talk_sync()
        && STATE
            .try_lock()
            .ok()
            .and_then(|s| s.as_ref().map(|s| s.listened.values().any(|l| l.ti == ti && !l.ended)))
            .unwrap_or(false)
}

fn in_session() -> bool {
    crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .is_some_and(|l| matches!(l, eldenring::cs::LobbyState::Host | eldenring::cs::LobbyState::Client))
}

fn on_update(script: usize) {
    if script < 0x10000 || !crate::solo_rules::live_talk_sync() {
        return;
    }
    let ti = peek::<usize>(script + SCRIPT_TI);
    if ti < 0x10000 {
        return;
    }
    let key: Key = (peek::<i32>(script + SCRIPT_ESD), peek::<u32>(script + SCRIPT_BLOCK));
    let Ok(mut guard) = STATE.try_lock() else { return };
    let state = guard.get_or_insert_with(State::default);
    if let Ok(mut inbox) = INBOX.try_lock() {
        for (k, base, line, ended) in inbox.drain(..) {
            let entry =
                state.listened.entry(k).or_insert(Listened { base, line, ended, at: Instant::now(), started: false, ti: 0 });
            if entry.base != base {
                entry.started = false;
            }
            entry.base = base;
            entry.line = line;
            entry.ended = ended;
            entry.at = Instant::now();
        }
    }
    state.listened.retain(|_, l| l.at.elapsed() < REMOTE_STALE);
    let active = peek::<u8>(ti + TI_ACTIVE) != 0;
    let (base, line) = (peek::<i32>(ti + TI_BASE), peek::<i32>(ti + TI_LINE));
    if let Some(l) = state.listened.get_mut(&key) {
        l.ti = ti;
        listen(ti, active, base, line, l);
        if l.ended {
            state.listened.remove(&key);
        }
        // What this game plays for the other player is not reported back.
        state.own.remove(&key);
        return;
    }
    // The talker side: report line changes and the end.
    match (active, state.own.get(&key).copied()) {
        (true, last) if last != Some((base, line)) => {
            state.own.insert(key, (base, line));
            if in_session() {
                let who = format!("{}|{}|{}|{line}", crate::flag_sync::own_name(), key.0, key.1);
                crate::progress::report(KIND_LINE, base as u32, who);
            }
        }
        (false, Some((last_base, _))) => {
            state.own.remove(&key);
            if in_session() {
                let who = format!("{}|{}|{}", crate::flag_sync::own_name(), key.0, key.1);
                crate::progress::report(KIND_END, last_base as u32, who);
            }
        }
        _ => {}
    }
}

/// Play the other player's conversation on this game's instance `ti`.
fn listen(ti: usize, active: bool, base: i32, line: i32, l: &mut Listened) {
    let game = BASE.load(Ordering::Relaxed);
    if l.ended {
        if l.started && active && base == l.base {
            // SAFETY: the game's talk end (byte-checked at install) on this script's own instance, on the
            // thread updating it.
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(game + END_OFFSET)(ti) };
        }
        return;
    }
    if active && base == l.base && !l.started {
        // Both games play these lines themselves (an NPC's ambient lines near both players): nothing to
        // follow, and not a conversation that blocks talking to the NPC.
        l.ended = true;
        return;
    }
    if !active || base != l.base {
        if active && !l.started {
            // This player is in its own conversation with the NPC: leave it alone.
            return;
        }
        log::info!("talk_sync: playing the other player's talk {} (line {}) here", l.base, l.line);
        // SAFETY: the game's talk start (byte-checked at install) on this script's own instance, on the
        // thread updating it: talk id, a2 -1 (timed by the voice), flag -1, unskippable, style 0.
        unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, i32, i32, i32, u8, u8)>(game + START_OFFSET)(
                ti, l.base, -1, -1, 1, 0,
            )
        };
        l.started = true;
        return;
    }
    if l.started && line < l.line {
        // The talker is further on (it advanced or skipped): end this line now; the game's own line driver
        // moves to the next one (one line per frame).
        let duration = peek::<f32>(ti + TI_DURATION);
        // SAFETY: the instance's own elapsed-time field, which its line driver reads and resets.
        unsafe { ((ti + TI_ELAPSED) as *mut f32).write_volatile(duration) };
    }
}
