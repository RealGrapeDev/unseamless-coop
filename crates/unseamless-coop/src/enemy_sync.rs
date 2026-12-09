//! Fork (2026-12-07, docs/plans/2026-12-07/03-fast-enemy-sync.md, design C): each game sends the positions of the enemies
//! it runs (message 0x04) every frame instead of every 83 ms, whenever every game of the session says it can take them.
//!
//! The 0x04 sender (`0x1404E2CF0`, from WorldChrMan's update) starts a pass over the character sets when the session
//! manager's timer check `0x140CB1360` answers "due" (its +0x1CC timer at 0.067 s or more: every 5th frame at 60 fps);
//! a pass already running goes on over the next frames and is never restarted by "due" (research 2). A forwarding `Retn`
//! hook on that check answers "due" without calling the game only when the call comes from the sender's site (its return
//! address `0x1404E2DE2`) and [`combat::enemy_sync_due`] holds: every game offers `FAST_ENEMY` (spec 02's
//! `combat_caps::fast_enemy_ok`, which needs this game's own switch, this hook and its enemy floor too) and no load is
//! near (this game's own load, another player's load word until its "finished" word or goodbye, a roster member whose
//! game is not in the world here yet, and 2 s after any of them). Every other call (the player sync's) goes
//! to the original; the timer field and its constant are never written (the player sync reads the same timer: research
//! 3). The receiving side is `partner_motion`'s enemy floor (research 4: an enemy copy's NetAIManipulator divides the
//! error by the time since its last record, as the player chase does).
//!
//! Log only otherwise: a line when it turns on or off (with the reason), and every 5 s while on (and while off when
//! 0x04 went out or enemy copies moved, marked "(off)", the game's own 12 a second as the baseline): passes and forced
//! answers a second, the 0x04 messages one receiver gets a second and their bytes, the per-call limit [+0x13E0] and the
//! characters a pass (research 6), and the enemy chase's applies, floors and snaps (`partner_motion`). The budgets fill
//! again at each load of this game and each boss fight start. No player-visible message. With `fast_enemy_sync` off in
//! the switch file at start the check is not hooked (build 23).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::combat;
use unseamless_core::diagnostics::peer_tag;

/// The session manager's 67 ms timer check (a 19-byte leaf, no function-table entry): load +0x1CC, compare with the
/// 0.067 constant (a rip-relative operand, which ilhook's relocation rewrites), set "above or equal", return. The 15
/// bytes the hook moves: the load (8) and the compare (7); no jump of the image lands inside them (research 1).
const TIMER_OFFSET: usize = 0x1_40cb_1360 - 0x1_4000_0000;
const TIMER_PROLOGUE: [u8; 15] = [0xF3, 0x0F, 0x10, 0x81, 0xCC, 0x01, 0x00, 0x00, 0x0F, 0x2F, 0x05, 0xB1, 0xE4, 0xEE, 0x01];
/// The 0x04 sender's call of the check returns here (then: the result tested, the pass flag, the cursor).
const SENDER_RETURN_OFFSET: usize = 0x1_404e_2de2 - 0x1_4000_0000;
/// The 0x04 sender itself (the port script checks that the call before [`SENDER_RETURN_OFFSET`] is inside it).
#[cfg_attr(not(test), allow(dead_code))]
const SENDER_FN_OFFSET: usize = 0x1_404e_2cf0 - 0x1_4000_0000;
/// The sender's object (rbx at the call, callee-saved: `[WorldChrMan+0x1E5E0]`, research 6): its pass flag (a new pass
/// starts only while it is 0) and its per-call limit of characters.
const PASS_FLAG: usize = 0x13DC;
const PER_CALL_LIMIT: usize = 0x13E0;
/// The enemy positions message type.
const KIND_ENEMY_POSITIONS: u32 = 4;
/// A Steam id at +0x10 of a session member (net_trace's `MEMBER_STEAM_ID`).
const MEMBER_STEAM_ID: usize = 0x10;

/// The window of the 5 s line (ms).
const WINDOW_MS: u64 = 5_000;
/// This module's on/off lines (one per change), and its 5 s lines (an hour of them), per load of this game and per boss
/// fight start (review 2026-12-07, as the fix batch's spec 11: never one budget per session).
const LINES_MAX: u32 = 200;
const WINDOW_LINES_MAX: u32 = 720;
/// The budgets fill again at most this often (ms): a load flag that flapped must not lift the cap.
const REFILL_EVERY_MS: u64 = 30_000;
/// Another player's load word with no "finished" word or goodbye holds the pause this long at most (ms; review
/// 2026-12-07: net_watch's 30 s expiry let a longer load get 60 messages a second; loads of 33-40 s are on record). A
/// lost word costs at most this much fast sync, never traffic into a loading game.
const HELD_LOAD_MAX_MS: u64 = 120_000;
static LINES: AtomicU32 = AtomicU32::new(0);
static WINDOW_LINES: AtomicU32 = AtomicU32::new(0);

static BASE: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Every game offers `FAST_ENEMY` and this game's switch is on (as of the last tick).
static EVERY_OK: AtomicBool = AtomicBool::new(false);
/// A load is near (as of the last tick): no forced answer.
static LOAD_NEAR: AtomicBool = AtomicBool::new(true);
/// Window counters (any thread; relaxed atomics, never a lock in a hook).
static PASSES: AtomicU32 = AtomicU32::new(0);
static FORCED: AtomicU32 = AtomicU32::new(0);
static LIMIT: AtomicU32 = AtomicU32::new(0);
/// The 0x04 messages to one receiver (the first other member a window's sends go to), their bytes and records.
static RECEIVER: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU32 = AtomicU32::new(0);
static SENT_BYTES: AtomicU64 = AtomicU64::new(0);
static SENT_RECORDS: AtomicU32 = AtomicU32::new(0);

/// Whether the timer check is hooked (spec 02's `timer_hook`).
/// Spec 2026-12-08/03 F4 (`horse_copy_vanilla_sync`, PORT item 145): the 0x04 sender's per-character test (`test r15,
/// r15; je; test rax, rax; je; test byte [rax], 2; je`: 15 bytes, three short jumps ilhook relocates; no jump of the
/// image lands inside them). rbp is the character; r15 zero skips it (the first `je`, the pass's own "next character").
const OWN_HORSE_SKIP_OFFSET: usize = 0x1_404e_2eba - 0x1_4000_0000;
const OWN_HORSE_SKIP_PROLOGUE: [u8; 15] = [0x4D, 0x85, 0xFF, 0x74, 0x62, 0x48, 0x85, 0xC0, 0x74, 0x5D, 0xF6, 0x00, 0x02, 0x74, 0x58];
/// The sender's last timer call was answered by us (a forced pass), not by the game.
static LAST_CALL_FORCED: AtomicBool = AtomicBool::new(false);
/// When this game's own horse last went out in a 0x04 pass (`net_watch::mono_ms` + 1; 0 = never).
static OWN_HORSE_SENT_MS: AtomicU64 = AtomicU64::new(0);
/// This game's own horse left out of forced passes (the 5 s line).
static OWN_HORSE_SKIPS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn hooked() -> bool {
    HOOKED.load(Ordering::Relaxed)
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass the stack of a hooked call, the sender's own object (rbx at its call, research 6), a session
    // member the game is sending to, or the message buffer it sends.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// Hook the timer check (boot, with `gameplay.solo_rules`), when `on` (the switch file at start).
pub(crate) fn install(base: usize, on: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on {
        log::info!("enemy_sync: fast_enemy_sync is off in the switch file - the timer check is not hooked (no fast enemy sync)");
        return;
    }
    let site = base + TIMER_OFFSET;
    if !code_reads(site, &TIMER_PROLOGUE) {
        log::warn!("enemy_sync: the timer check reads differently at {site:#x} - not hooked (no fast enemy sync)");
        return;
    }
    // SAFETY: a byte-checked function entry; ilhook relocates the rip-relative compare it moves; the body forwards the
    // entry registers to the original or answers 1 for the 0x04 sender's call.
    match unsafe { crate::hook::place_retn("enemy_sync: TIMER_OFFSET", site, on_timer, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.store(true, Ordering::Relaxed);
            log::info!("enemy_sync: the timer check hooked at {site:#x} (enemy positions every frame whenever every game can take them)");
        }
        Err(e) => {
            log::warn!("enemy_sync: the timer check reads differently at {site:#x} - not hooked (no fast enemy sync): {e:?}");
            return;
        }
    }
    install_own_horse_skip(base);
}

/// F4's send side: the sender's per-character test hooked (only with the timer hook: no forced pass, nothing to pace).
fn install_own_horse_skip(base: usize) {
    let site = base + OWN_HORSE_SKIP_OFFSET;
    if !code_reads(site, &OWN_HORSE_SKIP_PROLOGUE) {
        log::warn!("enemy_sync: the sender's character test reads differently at {site:#x} - own horse not paced (sent every forced pass)");
        return;
    }
    // SAFETY: 15 byte-checked bytes (three tests and their short jumps, relocated by ilhook) that no jump lands inside;
    // the callback reads rbp's handle and may clear r15, which only makes the game's own first test skip the character.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "enemy_sync: OWN_HORSE_SKIP_OFFSET",
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| on_own_horse(regs)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("enemy_sync: the sender's character test hooked at {site:#x} (own horse at the game's own pace in forced passes)");
        }
        Err(e) => log::warn!("enemy_sync: the sender's character test hook failed: {e:?} - own horse not paced"),
    }
}

/// At the sender's per-character test: in a forced pass, this game's own horse is left out while its last record is
/// younger than the game's own pace ([`unseamless_core::motion::flip::own_horse_skip`]); while it carries this player
/// with `rider_no_snap` on it goes out in every pass (spec 2026-12-09/11 decision 3,
/// [`unseamless_core::motion::flip::own_horse_paced`]).
fn on_own_horse(regs: *mut Registers) {
    if !LAST_CALL_FORCED.load(Ordering::Relaxed) || !crate::solo_rules::live_horse_copy_vanilla_sync() {
        return;
    }
    let own = crate::horse_watch::own_horse_handle();
    // SAFETY: ilhook's saved registers of this call: rbp = the pass's character (read), r15 written below.
    let r = unsafe { &mut *regs };
    let chr = r.rbp as usize;
    if own == 0 || own == u64::MAX || r.r15 == 0 || chr < 0x10000 || peek::<u64>(chr + 8) != own {
        return;
    }
    let now = crate::net_watch::mono_ms();
    let at = OWN_HORSE_SENT_MS.load(Ordering::Relaxed);
    let since = (at != 0).then(|| std::time::Duration::from_millis(now.saturating_sub(at - 1)));
    let paced = unseamless_core::motion::flip::own_horse_paced(crate::solo_rules::live_rider_no_snap(), crate::horse_watch::own_horse_carries());
    if paced && unseamless_core::motion::flip::own_horse_skip(true, since) {
        r.r15 = 0;
        OWN_HORSE_SKIPS.fetch_add(1, Ordering::Relaxed);
    } else {
        OWN_HORSE_SENT_MS.store(now + 1, Ordering::Relaxed);
    }
}

/// The timer check: "due" for the 0x04 sender while [`combat::enemy_sync_due`] holds, else the game's own answer. From
/// the sender, the pass start and the per-call limit are counted (its object is rbx, research 6).
fn on_timer(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook's saved registers of this call (read only).
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    let from_sender = base != 0 && peek::<usize>(r.rsp as usize) == base + SENDER_RETURN_OFFSET;
    let forced = combat::enemy_sync_due(EVERY_OK.load(Ordering::Relaxed), LOAD_NEAR.load(Ordering::Relaxed), from_sender);
    let ret = if forced {
        1
    } else {
        // SAFETY: `ori` is the trampoline of a one-argument (rcx) leaf; the four registers are forwarded unchanged.
        let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
        ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
    };
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::EnemyTimer);
    if from_sender {
        LAST_CALL_FORCED.store(forced, Ordering::Relaxed);
        let _ = catch_unwind(AssertUnwindSafe(|| note_call(r.rbx as usize, ret & 0xFF != 0, forced)));
    }
    ret
}

/// The sender's call: a "due" answer with the pass flag clear starts a pass (the game's own test, read before it runs).
fn note_call(sender: usize, due: bool, forced: bool) {
    if sender < 0x10000 {
        return;
    }
    if forced {
        FORCED.fetch_add(1, Ordering::Relaxed);
    }
    if pass_starts(due, peek::<u8>(sender + PASS_FLAG)) {
        PASSES.fetch_add(1, Ordering::Relaxed);
    }
    LIMIT.store(peek::<u32>(sender + PER_CALL_LIMIT), Ordering::Relaxed);
}

/// Whether the sender starts a new pass (pure): a "due" answer while no pass runs (research 2).
fn pass_starts(due: bool, pass_flag: u8) -> bool {
    due && pass_flag == 0
}

/// net_trace's per-member send (any thread): a 0x04 message to the window's receiver is counted, with its bytes and its
/// records (the message's first byte). One receiver: the first other member a window's 0x04 goes to.
pub(crate) fn on_send(member: usize, kind: u32, data: usize, len: u32) {
    if kind != KIND_ENEMY_POSITIONS || len == 0 || !HOOKED.load(Ordering::Relaxed) {
        return;
    }
    let peer = peek::<u64>(member + MEMBER_STEAM_ID);
    if peer == 0 || Some(peer) == crate::steam::self_steam_id() {
        return;
    }
    let first = match RECEIVER.compare_exchange(0, peer, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => peer,
        Err(now) => now,
    };
    if !counts_for(first, peer) {
        return;
    }
    SENT.fetch_add(1, Ordering::Relaxed);
    SENT_BYTES.fetch_add(u64::from(len), Ordering::Relaxed);
    SENT_RECORDS.fetch_add(u32::from(peek::<u8>(data)), Ordering::Relaxed);
}

/// Whether a send to `peer` counts in the window that follows `receiver` (pure).
fn counts_for(receiver: u64, peer: u64) -> bool {
    peer != 0 && peer == receiver
}

/// Who holds the pause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loader {
    ThisGame,
    /// Another player's load word.
    Other(u64),
    /// A roster member whose game is not in the world here (a join load sends no load word; review 2026-12-07).
    Joining(u64),
}

/// Who holds the pause now (pure): this game's own load; else the lowest Steam id with a held load word under
/// [`HELD_LOAD_MAX_MS`] (`held` = (id, age ms), only roster members when the roster is known); else the first roster
/// member not in the world here (`not_here`, combat_caps).
fn pause_by(own_load: bool, held: &[(u64, u64)], roster: Option<&[u64]>, not_here: Option<u64>) -> Option<Loader> {
    if own_load {
        return Some(Loader::ThisGame);
    }
    let member = |id: u64| roster.filter(|r| !r.is_empty()).is_none_or(|r| r.contains(&id));
    held.iter()
        .filter(|&&(id, age)| age < HELD_LOAD_MAX_MS && member(id))
        .map(|&(id, _)| id)
        .min()
        .map(Loader::Other)
        .or(not_here.map(Loader::Joining))
}

/// The held load words that just passed [`HELD_LOAD_MAX_MS`] (pure): roster members not yet named in `said`.
fn newly_expired(held: &[(u64, u64)], said: &[u64]) -> Vec<u64> {
    held.iter().filter(|&&(id, age)| age >= HELD_LOAD_MAX_MS && !said.contains(&id)).map(|&(id, _)| id).collect()
}

/// The on/off words (pure): on while every game can and no load is near; paused (naming who loads, the last one seen
/// during the 2 s after it) while a load is near; else spec 02's reason (`caps_words`, "off (...)").
fn status_text(every_ok: bool, caps_words: &str, near: Option<Loader>, tag: impl Fn(u64) -> String) -> String {
    match (every_ok, near) {
        (true, None) => "on (every game can)".to_string(),
        (true, Some(Loader::ThisGame)) => "off (paused: this game loading)".to_string(),
        (true, Some(Loader::Other(id))) => format!("off (paused: {} loading)", tag(id)),
        (true, Some(Loader::Joining(id))) => format!("off (paused: {} joining)", tag(id)),
        (false, _) if caps_words.starts_with("off") => caps_words.to_string(),
        (false, _) => "off (this game cannot)".to_string(),
    }
}

/// Whether the 5 s line is written (pure): always while fast sync runs; while it is off only in the world when 0x04
/// went out to the window's receiver or enemy copies moved (the game's own rate as the baseline; review 2026-12-07).
fn window_due(on: bool, world: bool, sent: u32, applies: u32) -> bool {
    on || (world && (sent > 0 || applies > 0))
}

/// The 5 s line (pure): `on` fast sync ran at the window's end ("(off)" else), `secs` the window, the counters, the
/// enemy chase part from `partner_motion`.
#[allow(clippy::too_many_arguments)]
fn window_text(on: bool, secs: f32, passes: u32, forced: u32, sent: u32, bytes: u64, records: u32, limit: u32, chase: &str) -> String {
    let secs = secs.max(0.001);
    let per_pass = if passes == 0 { 0 } else { records.div_ceil(passes) };
    let state = if on { "" } else { " (off)" };
    format!(
        "enemy_sync{state}: passes {:.0}/s (forced {:.0}/s), 0x04 sent {:.0}/s, {:.1} KB/s, limit {limit} a call, {per_pass} characters a pass (an enemy every {} frames){chase}",
        passes as f32 / secs,
        forced as f32 / secs,
        sent as f32 / secs,
        bytes as f32 / secs / 1024.0,
        combat::expected_gap_frames(per_pass, limit)
    )
}

struct State {
    /// In a session (lobby Host or Client) as of the last tick.
    lobby: bool,
    /// The last load seen near (monotonic ms) and who held it.
    last_load: Option<(u64, Loader)>,
    /// The last on/off words written.
    words: Option<String>,
    window_from: u64,
    /// This game's own load as of the last tick, and the boss fight as of the last window (the budgets fill again at
    /// each start).
    own_load: bool,
    fight: bool,
    /// When the budgets last filled again (monotonic ms).
    refilled: Option<u64>,
    /// The held load words as last read (kept while net_watch's map is busy), and those named as expired.
    held: Vec<(u64, u64)>,
    expired_said: Vec<u64>,
}

impl State {
    fn new(now: u64) -> Self {
        Self {
            lobby: false,
            last_load: None,
            words: None,
            window_from: now,
            own_load: false,
            fight: false,
            refilled: None,
            held: Vec::new(),
            expired_said: Vec::new(),
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn line(text: impl FnOnce() -> String) {
    if crate::door_watch::take_line(&LINES, LINES_MAX, "enemy_sync") {
        log::info!("{}", text());
    }
}

/// Per frame on the game thread (`features/session_actions.rs` `module_ticks`, after `combat_caps`).
pub(crate) fn tick() {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        // A panic (none is expected) leaves its state unknown: no forced answer.
        EVERY_OK.store(false, Ordering::Relaxed);
        LOAD_NEAR.store(true, Ordering::Relaxed);
    }
}

/// The window counters taken (they start again): (passes, forced, sent, bytes, records).
fn take_window() -> (u32, u32, u32, u64, u32) {
    let taken = (
        PASSES.swap(0, Ordering::Relaxed),
        FORCED.swap(0, Ordering::Relaxed),
        SENT.swap(0, Ordering::Relaxed),
        SENT_BYTES.swap(0, Ordering::Relaxed),
        SENT_RECORDS.swap(0, Ordering::Relaxed),
    );
    RECEIVER.store(0, Ordering::Relaxed);
    taken
}

/// The budgets fill again (a load of this game or a boss fight start), at most every [`REFILL_EVERY_MS`].
fn refill(st: &mut State, now: u64) {
    if st.refilled.is_none_or(|at| now.saturating_sub(at) >= REFILL_EVERY_MS) {
        st.refilled = Some(now);
        LINES.store(0, Ordering::Relaxed);
        WINDOW_LINES.store(0, Ordering::Relaxed);
    }
}

fn work() {
    let timer = HOOKED.load(Ordering::Relaxed);
    if !timer && !crate::partner_motion::enemy_floor_hooked() {
        return;
    }
    let now = crate::net_watch::mono_ms();
    let Ok(mut g) = STATE.try_lock() else { return };
    let st = g.get_or_insert_with(|| State::new(now));
    let (lobby, world) = crate::partner_motion::session_flags();
    if !lobby {
        EVERY_OK.store(false, Ordering::Relaxed);
        LOAD_NEAR.store(true, Ordering::Relaxed);
        if st.lobby {
            if st.words.as_deref().is_some_and(|w| w.starts_with("on")) {
                line(|| "enemy_sync: off (session over)".to_string());
            }
            LINES.store(0, Ordering::Relaxed);
            WINDOW_LINES.store(0, Ordering::Relaxed);
            crate::net_watch::forget_held_loads();
            let _ = take_window();
            let _ = crate::partner_motion::enemy_chase_text(1.0);
        }
        *st = State::new(now);
        return;
    }
    st.lobby = true;
    let own_load = crate::join_speed::loading() || crate::join_speed::in_load() || !world;
    if own_load && !st.own_load {
        // A load of this game: the budgets fill again.
        refill(st, now);
    }
    st.own_load = own_load;
    if let Some(held) = crate::net_watch::held_loads() {
        st.held = held;
    }
    let roster = crate::combat_caps::roster_now();
    let roster = roster.as_deref();
    let members: Vec<(u64, u64)> =
        st.held.iter().copied().filter(|&(id, _)| roster.filter(|r| !r.is_empty()).is_none_or(|r| r.contains(&id))).collect();
    st.expired_said.retain(|id| st.held.iter().any(|(h, _)| h == id));
    for id in newly_expired(&members, &st.expired_said) {
        line(|| {
            format!(
                "enemy_sync: {}'s load word is {} s old with no finished word - counted as done",
                peer_tag(id),
                HELD_LOAD_MAX_MS / 1000
            )
        });
        st.expired_said.push(id);
    }
    let loader = pause_by(own_load, &st.held, roster, crate::combat_caps::first_not_here());
    if let Some(who) = loader {
        st.last_load = Some((now, who));
    }
    let near = combat::load_near(loader.is_some(), st.last_load.map(|(at, _)| at), now);
    // docs/plans/2026-12-09b/06 decision 3 (live switch `scene_busy_pause`): a guest's scene is still busy after the
    // host's ended; its game reads none of our messages meanwhile, so the forced 0x04 stops (the game's own rate stays).
    let paused = crate::cutscene_watch::sends_paused();
    let every = timer && crate::solo_rules::live_fast_enemy_sync() && crate::combat_caps::fast_enemy_ok() && !paused;
    LOAD_NEAR.store(near, Ordering::Relaxed);
    EVERY_OK.store(every, Ordering::Relaxed);
    if timer {
        let near_who = near.then(|| st.last_load.map(|(_, w)| w)).flatten();
        let caps_words = if paused { "off (paused: a guest's scene is busy)".to_string() } else { crate::combat_caps::fast_words() };
        let words = status_text(every, &caps_words, near_who, peer_tag);
        if st.words.as_deref() != Some(words.as_str()) {
            line(|| format!("enemy_sync: {words}"));
            st.words = Some(words);
        }
    }
    if now.saturating_sub(st.window_from) < WINDOW_MS {
        return;
    }
    let secs = now.saturating_sub(st.window_from) as f32 / 1000.0;
    st.window_from = now;
    // Cross review of build 24: the fight kept through this player's death in it (boss_watch's latch), as the other
    // combat lines scope it.
    let fight = crate::boss_watch::fight_bosses().is_some();
    if fight && !st.fight {
        // A boss fight started: the budgets fill again, so the fight has its lines.
        refill(st, now);
    }
    st.fight = fight;
    let (mut chase, applies) = crate::partner_motion::enemy_chase_text(secs);
    let horse_skips = OWN_HORSE_SKIPS.swap(0, Ordering::Relaxed);
    if horse_skips > 0 {
        chase.push_str(&format!("; own horse left out of {horse_skips} forced passes (the game's own pace)"));
    }
    if let Some(horses) = crate::partner_motion::remote_horse_floor_text() {
        chase.push_str(&horses);
    }
    let (passes, forced, sent, bytes, records) = take_window();
    let on = every && !near;
    if window_due(on, world, sent, applies)
        && crate::door_watch::take_line(&WINDOW_LINES, WINDOW_LINES_MAX, "enemy_sync: 5 s lines")
    {
        log::info!("{}", window_text(on, secs, passes, forced, sent, bytes, records, LIMIT.load(Ordering::Relaxed), &chase));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_starts_only_on_a_due_answer_while_none_runs() {
        assert!(pass_starts(true, 0));
        assert!(!pass_starts(true, 1), "a running pass is never restarted");
        assert!(!pass_starts(false, 0));
        assert!(!pass_starts(false, 1));
    }

    #[test]
    fn only_the_windows_receiver_is_counted() {
        assert!(counts_for(7, 7));
        assert!(!counts_for(7, 8), "a second receiver's copy of the same message is not counted twice");
        assert!(!counts_for(0, 0));
    }

    #[test]
    fn the_words_say_on_paused_or_spec_02s_reason() {
        let tag = |id: u64| format!("p{id}");
        assert_eq!(status_text(true, "on (every game can)", None, tag), "on (every game can)");
        assert_eq!(status_text(true, "on (every game can)", Some(Loader::ThisGame), tag), "off (paused: this game loading)");
        assert_eq!(status_text(true, "on (every game can)", Some(Loader::Other(3)), tag), "off (paused: p3 loading)");
        assert_eq!(status_text(true, "on (every game can)", Some(Loader::Joining(5)), tag), "off (paused: p5 joining)");
        assert_eq!(status_text(false, "off (p4 not heard)", None, tag), "off (p4 not heard)");
        assert_eq!(status_text(false, "off (p4 cannot)", Some(Loader::ThisGame), tag), "off (p4 cannot)");
        // spec 02 still says on for a frame after this game's switch went off: this game's own reason.
        assert_eq!(status_text(false, "on (every game can)", None, tag), "off (this game cannot)");
    }

    #[test]
    fn the_window_line_gives_rates_the_pass_and_the_gap() {
        let text = window_text(true, 5.0, 300, 240, 300, 5 * 1024 * 10, 900, 8, "; x");
        assert_eq!(
            text,
            "enemy_sync: passes 60/s (forced 48/s), 0x04 sent 60/s, 10.0 KB/s, limit 8 a call, 3 characters a pass (an enemy every 1 frames); x"
        );
        // More characters a pass than the limit: an enemy every ceil(n / L) frames.
        assert!(window_text(true, 5.0, 10, 0, 30, 0, 200, 8, "").contains("20 characters a pass (an enemy every 3 frames)"));
        // An empty window divides by nothing.
        assert!(window_text(true, 0.0, 0, 0, 0, 0, 0, 0, "").contains("0 characters a pass (an enemy every 1 frames)"));
        // Off: the game's own rate, marked.
        assert!(window_text(false, 5.0, 60, 0, 60, 0, 60, 8, "").starts_with("enemy_sync (off): passes 12/s (forced 0/s)"));
    }

    /// Review 2026-12-07: the 5 s line is written while off too when something moved (the 12 a second baseline), never
    /// out of the world while off.
    #[test]
    fn the_window_line_is_written_while_off_when_enemies_moved() {
        assert!(window_due(true, true, 0, 0));
        assert!(window_due(true, false, 0, 0));
        assert!(window_due(false, true, 60, 0));
        assert!(window_due(false, true, 0, 300));
        assert!(!window_due(false, true, 0, 0), "nothing sent, no enemy copy moved: no line");
        assert!(!window_due(false, false, 60, 300), "out of the world while off: no line");
    }

    /// Review 2026-12-07 (findings on the load pause): another player's load word holds the pause past net_watch's 30 s
    /// until its "finished" word or goodbye (up to the safety expiry), a member that left the roster does not hold it, and
    /// a roster member not in the world here (a join load sends no load word) holds it too.
    #[test]
    fn the_pause_holds_through_long_loads_and_joins() {
        const B: u64 = 0x1100_0000_0000_0002;
        const C: u64 = 0x1100_0000_0000_0003;
        assert_eq!(pause_by(true, &[(B, 0)], Some(&[B]), Some(C)), Some(Loader::ThisGame));
        // A 40 s load: still paused (build 24's first cut let go at 30 s).
        assert_eq!(pause_by(false, &[(B, 40_000)], Some(&[B]), None), Some(Loader::Other(B)));
        assert_eq!(pause_by(false, &[(B, HELD_LOAD_MAX_MS - 1)], Some(&[B]), None), Some(Loader::Other(B)));
        // A lost "finished" word: counted as done after the safety expiry.
        assert_eq!(pause_by(false, &[(B, HELD_LOAD_MAX_MS)], Some(&[B]), None), None);
        // A member that left the session mid-load (no goodbye seen) does not hold it; with no roster known, every word does.
        assert_eq!(pause_by(false, &[(B, 1_000)], Some(&[C]), None), None);
        assert_eq!(pause_by(false, &[(B, 1_000)], None, None), Some(Loader::Other(B)));
        assert_eq!(pause_by(false, &[(B, 1_000)], Some(&[]), None), Some(Loader::Other(B)));
        // The lowest Steam id first.
        assert_eq!(pause_by(false, &[(C, 1_000), (B, 2_000)], Some(&[B, C]), None), Some(Loader::Other(B)));
        // A rejoin within 90 s: no load word, its copy not in the world here yet.
        assert_eq!(pause_by(false, &[], Some(&[B, C]), Some(C)), Some(Loader::Joining(C)));
        assert_eq!(pause_by(false, &[], Some(&[B]), None), None);
        // An expired word is named once.
        assert_eq!(newly_expired(&[(B, HELD_LOAD_MAX_MS), (C, 1_000)], &[]), [B]);
        assert!(newly_expired(&[(B, HELD_LOAD_MAX_MS + 5)], &[B]).is_empty());
    }

    #[test]
    fn the_hook_site_constants_are_the_charted_ones() {
        assert_eq!(TIMER_OFFSET, 0xCB_1360);
        assert_eq!(SENDER_RETURN_OFFSET, 0x4E_2DE2);
        const { assert!(SENDER_FN_OFFSET < SENDER_RETURN_OFFSET) };
        assert_eq!(TIMER_PROLOGUE.len(), 15);
    }
}
