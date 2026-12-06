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
//!
//! Build 21 (docs/plans/2026-12-05b/05-melina-torrent-probes.md, live switch `melina_watch`, log only): the update
//! hook also remembers what each talk script's instance showed in the last frames (values only), and when flag_sync
//! sees Melina's conversation flags (4651, 4653, 4681) set by Talk, the talk scripts active then are named: talk ESD id,
//! map block, the grace's talk (a script that asked the grace questions, env 37 / 38) or an NPC's, base talk id and
//! line, and the one whose update was running.
//!
//! Build 21 (docs/plans/2026-12-05b/06-session-side-fixes.md item 2, live switch `talk_once`): build 20 started one
//! listened line twice (17 ms apart on the host, 100 ms on the guest). The listener now starts the same (base talk id,
//! line) of the same NPC (talk ESD, block) at most once in 0.5 s, whichever talk script's update reports it; a skipped
//! repeat is logged once per start (at most 50 lines) with both scripts' addresses, and the start line names the talk
//! script and its ESD id, so the cause shows. Review: a second talk script of the same NPC (its own instance) does not
//! start the talk at all while the first instance is seen playing it (its own updates), however long; the 0.5 s limit
//! is for a restart on the same instance.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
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
    /// The last talk this game started for the other player, per NPC (talk ESD, block): spec 2026-12-05b/06 item 2.
    starts: HashMap<Key, LastStart>,
}

/// A talk line started for the other player: which, when, and by which talk script's update (an address to name in the
/// log, never read).
#[derive(Clone, Copy, Debug, PartialEq)]
struct LastStart {
    key: StartKey,
    at: Instant,
    script: usize,
    /// The talk instance it was started on (an address to compare, never read later).
    ti: usize,
    /// The last time that instance's own update saw it playing the started talk (active, the same base talk id); the
    /// start time until then.
    live_at: Instant,
    /// A skipped repeat of it was logged (one line per start, not one per frame of the 0.5 s).
    skip_logged: bool,
}

/// What a start is the same as (talk ESD, block, base talk id, line).
type StartKey = (i32, u32, i32, i32);

/// A listener starts the same line of the same NPC at most once in this time (live switch `talk_once`). Build 20 started
/// one twice 17 ms and 100 ms apart.
const TALK_REPEAT: Duration = Duration::from_millis(500);
/// Skipped repeats logged, at most.
const REPEAT_LINES_MAX: u32 = 50;
static REPEAT_LINES: AtomicU32 = AtomicU32::new(0);

/// Whether a listener may start `key` on the instance `ti` now (pure).
/// - On the instance the last start was made on: not the same line within [`TALK_REPEAT`] of that start (the instance
///   not active yet a frame after the start); after it the start is made again (still not active).
/// - On another instance of the same NPC (a second talk script reporting the same ESD and block; review of spec
///   2026-12-05b/06): not the same talk, at any line, while the first instance plays it, that is within [`TALK_REPEAT`]
///   of the start or of the last update that saw it playing; with no time limit while it keeps playing.
/// - Another NPC, another talk, or nothing started: yes.
fn listen_due(last: Option<&LastStart>, key: StartKey, ti: usize, now: Instant) -> bool {
    let Some(s) = last else { return true };
    let same_talk = (s.key.0, s.key.1, s.key.2) == (key.0, key.1, key.2);
    if s.ti != ti {
        return !same_talk || now.saturating_duration_since(s.at.max(s.live_at)) >= TALK_REPEAT;
    }
    s.key != key || now.saturating_duration_since(s.at) >= TALK_REPEAT
}

/// The started instance's own update (pure): it is playing the started talk -> remembered as playing now.
fn note_live(last: &mut LastStart, ti: usize, active: bool, base: i32, now: Instant) {
    if last.ti == ti && active && base == last.key.2 {
        last.live_at = now;
    }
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

/// What one talk script's update showed (melina_watch): values read in its own update, never a pointer read later.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    script: usize,
    ti: usize,
    esd: i32,
    block: u32,
    active: bool,
    base: i32,
    line: i32,
    at: Instant,
}

/// Scripts remembered (only those whose instance was active: every loaded talk script updates each frame, and an
/// inactive one must never push an active one out), and how far back an update counts as "this frame" for a flag line.
const RECENT_MAX: usize = 32;
const RECENT_WINDOW: Duration = Duration::from_millis(250);
static RECENT: Mutex<Vec<Seen>> = Mutex::new(Vec::new());
/// The script whose update began last (a Talk flag is set from inside a talk script's update).
static LAST_SCRIPT: AtomicUsize = AtomicUsize::new(0);
/// Talk instances of the scripts that asked the grace questions (solo_rules' talk question log), with the load they
/// were seen in (an instance address of an earlier load may belong to another script now).
const GRACE_TIS_MAX: usize = 16;
static GRACE_TIS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());
const FLAG_LINE_MAX: u32 = 20;
static FLAG_LINES: AtomicU32 = AtomicU32::new(0);

/// Keep one update's values (pure): an inactive update only takes its own script's entry out; an active one replaces
/// its script's entry, or goes in with the oldest entry out when full. So the list holds active scripts only.
fn recent_put(list: &mut Vec<Seen>, seen: Seen) {
    if !seen.active {
        list.retain(|s| s.script != seen.script);
        return;
    }
    if let Some(old) = list.iter_mut().find(|s| s.script == seen.script) {
        *old = seen;
        return;
    }
    if list.len() >= RECENT_MAX
        && let Some(oldest) = list.iter().enumerate().min_by_key(|(_, s)| s.at).map(|(i, _)| i)
    {
        list.remove(oldest);
    }
    list.push(seen);
}

/// The scripts whose instance was active in an update within [`RECENT_WINDOW`] of `now` (pure), in update order.
fn active_recent(list: &[Seen], now: Instant) -> Vec<Seen> {
    let mut out: Vec<Seen> = list.iter().filter(|s| s.active && now.saturating_duration_since(s.at) <= RECENT_WINDOW).copied().collect();
    out.sort_by_key(|s| s.at);
    out
}

/// The flag line (pure): each active script, the grace's or an NPC's, and the one whose update was running.
fn flag_scripts_text(flag: u32, active: &[Seen], grace_tis: &[usize], updating: usize) -> String {
    let parts: Vec<String> = active
        .iter()
        .map(|s| {
            let kind = if grace_tis.contains(&s.ti) { "grace" } else { "npc" };
            let now = if s.script == updating { ", updating now" } else { "" };
            format!("{} block {:#x} ({kind}{now}) talk {} line {}", s.esd, s.block, s.base, s.line)
        })
        .collect();
    let list = if parts.is_empty() { "none".to_string() } else { parts.join("; ") };
    format!("talk_sync: flag {flag} set by Talk — active talk scripts: {list}")
}

/// From solo_rules' talk question log (live switch `melina_watch`): the talk instance of a script that asked a grace
/// question.
pub(crate) fn note_grace_talk(ti: usize) {
    if ti < 0x10000 {
        return;
    }
    let load = crate::world_load::seq();
    if let Ok(mut list) = GRACE_TIS.try_lock() {
        grace_put(&mut list, ti, load);
    }
}

/// Keep a grace talk instance for `load` (pure): entries of other loads go, at most [`GRACE_TIS_MAX`] are kept.
fn grace_put(list: &mut Vec<(usize, u32)>, ti: usize, load: u32) {
    list.retain(|(_, l)| *l == load);
    if list.iter().any(|(t, _)| *t == ti) {
        return;
    }
    if list.len() >= GRACE_TIS_MAX {
        list.remove(0);
    }
    list.push((ti, load));
}

/// From flag_sync (game thread, inside the flag setter; live switch `melina_watch`): one of Melina's conversation flags
/// was set by Talk. At most [`FLAG_LINE_MAX`] lines a game and one cap line.
pub(crate) fn note_talk_flag(flag: u32) {
    if !crate::door_watch::cap_open(&FLAG_LINES, FLAG_LINE_MAX) {
        return;
    }
    let now = Instant::now();
    let active = RECENT.try_lock().map(|list| active_recent(&list, now)).unwrap_or_default();
    let load = crate::world_load::seq();
    let graces: Vec<usize> =
        GRACE_TIS.try_lock().map(|list| list.iter().filter(|(_, l)| *l == load).map(|(t, _)| *t).collect()).unwrap_or_default();
    let text = flag_scripts_text(flag, &active, &graces, LAST_SCRIPT.load(Ordering::Relaxed));
    if crate::door_watch::take_line(&FLAG_LINES, FLAG_LINE_MAX, "talk_sync: Talk flag lines") {
        log::info!("{text}");
    }
}

/// Remember what this script's update shows (melina_watch): a few reads of the script and its instance.
fn remember(script: usize) {
    LAST_SCRIPT.store(script, Ordering::Relaxed);
    let ti = peek::<usize>(script + SCRIPT_TI);
    let (active, base, line) = if ti >= 0x10000 {
        (peek::<u8>(ti + TI_ACTIVE) != 0, peek::<i32>(ti + TI_BASE), peek::<i32>(ti + TI_LINE))
    } else {
        (false, 0, 0)
    };
    let seen = Seen {
        script,
        ti,
        esd: peek::<i32>(script + SCRIPT_ESD),
        block: peek::<u32>(script + SCRIPT_BLOCK),
        active,
        base,
        line,
        at: Instant::now(),
    };
    if let Ok(mut list) = RECENT.try_lock() {
        recent_put(&mut list, seen);
    }
}

fn on_update(script: usize) {
    if script >= 0x10000 && crate::solo_rules::live_melina_watch() {
        remember(script);
    }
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
        listen(ti, active, base, line, l, Starter { script, key, starts: &mut state.starts });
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

/// Who is about to start a talk for the other player: the talk script whose update runs, its NPC, and the last starts.
struct Starter<'a> {
    script: usize,
    key: Key,
    starts: &'a mut HashMap<Key, LastStart>,
}

/// Play the other player's conversation on this game's instance `ti`.
fn listen(ti: usize, active: bool, base: i32, line: i32, l: &mut Listened, who: Starter) {
    let game = BASE.load(Ordering::Relaxed);
    if active && let Some(s) = who.starts.get_mut(&who.key) {
        // The instance a start was made on is seen playing it (values of this update, no read of another instance).
        note_live(s, ti, active, base, Instant::now());
    }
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
        let now = Instant::now();
        let start_key: StartKey = (who.key.0, who.key.1, l.base, l.line);
        let last = who.starts.get(&who.key).copied();
        if crate::solo_rules::live_talk_once() && !listen_due(last.as_ref(), start_key, ti, now) {
            // Spec 2026-12-05b/06 item 2 and its review: the same line of the same NPC again within 0.5 s on the same
            // instance (not yet active a frame after the start), or the same talk on another script's instance while
            // the first one plays it: not started again.
            l.started = true;
            if let Some(prev) = last
                && !prev.skip_logged
                && crate::door_watch::take_line(&REPEAT_LINES, REPEAT_LINES_MAX, "talk_sync: skipped repeats")
            {
                if let Some(s) = who.starts.get_mut(&who.key) {
                    s.skip_logged = true;
                }
                log::info!(
                    "talk_sync: the other player's talk {} (line {}) of ESD {} block {:#x} was started {:.0} ms ago by talk script {:#x}; not started again for talk script {:#x}",
                    l.base,
                    l.line,
                    who.key.0,
                    who.key.1,
                    now.saturating_duration_since(prev.at).as_secs_f32() * 1000.0,
                    prev.script,
                    who.script
                );
            }
            return;
        }
        if who.starts.len() >= 64 {
            who.starts.retain(|_, s| now.saturating_duration_since(s.at.max(s.live_at)) < Duration::from_secs(2));
        }
        who.starts
            .insert(who.key, LastStart { key: start_key, at: now, script: who.script, ti, live_at: now, skip_logged: false });
        log::info!(
            "talk_sync: playing the other player's talk {} (line {}) here (talk script {:#x}, ESD {} block {:#x})",
            l.base,
            l.line,
            who.script,
            who.key.0,
            who.key.1
        );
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

#[cfg(test)]
mod talk_once_tests {
    use super::*;

    const TI1: usize = 0x7ff6_1000_0000;
    const TI2: usize = 0x7ff6_2000_0000;

    fn started(key: StartKey, ti: usize, at: Instant) -> LastStart {
        LastStart { key, at, script: 0x7ff6_0000_1000, ti, live_at: at, skip_logged: false }
    }

    #[test]
    fn the_same_line_starts_at_most_once_in_half_a_second() {
        let t0 = Instant::now();
        let key: StartKey = (100400, 0x0A01_0000, 80000100, 0);
        let s = started(key, TI1, t0);
        assert!(listen_due(None, key, TI1, t0), "nothing started yet");
        assert!(!listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(17)), "17 ms later (build 20, host)");
        assert!(!listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(100)), "100 ms later (build 20, guest)");
        assert!(listen_due(Some(&s), key, TI1, t0 + Duration::from_millis(500)), "after 0.5 s, still not active");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000100, 1), TI1, t0), "the next line");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000200, 0), TI1, t0), "another talk");
        assert!(listen_due(Some(&s), (100401, 0x0A01_0000, 80000100, 0), TI1, t0), "another NPC");
    }

    /// Review of spec 06: two talk scripts report the same (ESD, block), each with its own instance. The second never
    /// starts the talk while the first instance plays it, however long, at any line; once the first stops playing (or
    /// its script stops updating), after 0.5 s it may.
    #[test]
    fn a_second_script_of_the_same_npc_does_not_start_the_talk_again() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let key: StartKey = (100400, 0x0A01_0000, 80000100, 0);
        let mut s = started(key, TI1, t0);
        assert!(!listen_due(Some(&s), key, TI2, ms(17)), "the second script 17 ms later (build 20, host)");
        // The first instance's own updates see it playing the talk (lines 0 and 1).
        note_live(&mut s, TI1, true, 80000100, ms(400));
        note_live(&mut s, TI1, true, 80000100, ms(3000));
        assert_eq!(s.live_at, ms(3000));
        assert!(!listen_due(Some(&s), key, TI2, ms(600)), "past 0.5 s, the first instance still plays");
        assert!(!listen_due(Some(&s), key, TI2, ms(3100)), "3 s on, still playing");
        assert!(!listen_due(Some(&s), (100400, 0x0A01_0000, 80000100, 1), TI2, ms(3100)), "the talker's next line");
        // The second instance's updates never count as the first one playing.
        note_live(&mut s, TI2, true, 80000100, ms(5000));
        assert_eq!(s.live_at, ms(3000));
        // Nor does the first instance active with another talk or not active.
        note_live(&mut s, TI1, true, 80000200, ms(5000));
        note_live(&mut s, TI1, false, 80000100, ms(5000));
        assert_eq!(s.live_at, ms(3000));
        assert!(listen_due(Some(&s), key, TI2, ms(3500)), "0.5 s after the first instance was last seen playing");
        assert!(listen_due(Some(&s), (100400, 0x0A01_0000, 80000200, 0), TI2, ms(17)), "another talk");
        assert!(listen_due(Some(&s), (100401, 0x0A01_0000, 80000100, 0), TI2, ms(17)), "another NPC");
        // The same instance still follows the 0.5 s rule of its own start.
        assert!(listen_due(Some(&s), key, TI1, ms(600)));
    }
}

#[cfg(test)]
mod melina_watch_tests {
    use super::*;

    fn seen(script: usize, ti: usize, active: bool, at: Instant) -> Seen {
        Seen { script, ti, esd: 1000 + script as i32, block: 0x3C2A_2500, active, base: 7000, line: 2, at }
    }

    /// A script's newer update replaces its entry; a full list of active scripts drops its oldest entry.
    #[test]
    fn the_recent_list_keeps_one_entry_per_script_and_drops_the_oldest() {
        let t = Instant::now();
        let mut list = Vec::new();
        recent_put(&mut list, seen(1, 0x10_0000, true, t));
        recent_put(&mut list, seen(1, 0x10_0000, true, t + Duration::from_millis(16)));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].at, t + Duration::from_millis(16));
        for i in 2..=RECENT_MAX + 1 {
            recent_put(&mut list, seen(i, 0x20_0000, true, t + Duration::from_millis(20 + i as u64)));
        }
        assert_eq!(list.len(), RECENT_MAX);
        assert!(list.iter().all(|s| s.script != 1), "the oldest went");
    }

    /// Review of spec 05: many inactive talk scripts updating after an active one in the same frame never push it
    /// out, and a script whose instance went inactive leaves the list.
    #[test]
    fn inactive_updates_never_push_out_an_active_script() {
        let t = Instant::now();
        let mut list = Vec::new();
        recent_put(&mut list, seen(1, 0x10_0000, true, t));
        for i in 2..=RECENT_MAX * 4 {
            recent_put(&mut list, seen(i, 0x20_0000, false, t + Duration::from_micros(i as u64)));
        }
        assert_eq!(list.iter().map(|s| s.script).collect::<Vec<_>>(), [1]);
        assert_eq!(active_recent(&list, t + Duration::from_millis(5)).len(), 1);
        recent_put(&mut list, seen(1, 0x10_0000, false, t + Duration::from_millis(16)));
        assert!(list.is_empty(), "its conversation ended");
    }

    /// Only active scripts updated within the window are named, in update order.
    #[test]
    fn only_active_scripts_of_the_last_frames_count() {
        let t = Instant::now();
        let list = vec![
            seen(3, 0x30_0000, true, t + Duration::from_millis(300)),
            seen(1, 0x10_0000, true, t),
            seen(2, 0x20_0000, false, t + Duration::from_millis(300)),
            seen(4, 0x40_0000, true, t + Duration::from_millis(290)),
        ];
        let now = t + Duration::from_millis(310);
        let active = active_recent(&list, now);
        assert_eq!(active.iter().map(|s| s.script).collect::<Vec<_>>(), [4, 3]);
    }

    /// The line names the grace's talk, an NPC's, and the script whose update was running.
    #[test]
    fn the_flag_line_reads_as_specified() {
        let t = Instant::now();
        let active = [seen(1, 0x10_0000, true, t), seen(2, 0x20_0000, true, t)];
        assert_eq!(
            flag_scripts_text(4681, &active, &[0x10_0000], 2),
            "talk_sync: flag 4681 set by Talk — active talk scripts: 1001 block 0x3c2a2500 (grace) talk 7000 line 2; 1002 block 0x3c2a2500 (npc, updating now) talk 7000 line 2"
        );
        assert_eq!(flag_scripts_text(4651, &[], &[], 0), "talk_sync: flag 4651 set by Talk — active talk scripts: none");
    }

    /// Grace instances are kept per load.
    #[test]
    fn grace_instances_belong_to_their_load() {
        let mut list = Vec::new();
        grace_put(&mut list, 0x10_0000, 4);
        grace_put(&mut list, 0x10_0000, 4);
        assert_eq!(list, [(0x10_0000, 4)]);
        grace_put(&mut list, 0x20_0000, 5);
        assert_eq!(list, [(0x20_0000, 5)]);
        for i in 0..GRACE_TIS_MAX + 2 {
            grace_put(&mut list, 0x30_0000 + i * 0x100, 5);
        }
        assert_eq!(list.len(), GRACE_TIS_MAX);
    }
}
