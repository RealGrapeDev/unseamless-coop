//! Fork (2026-12-05): why an ObjAct door, lever or chest shows or refuses its "Open" prompt on this game, and whether
//! the other game's door use arrived. Log only; nothing here changes the game and no game function is called
//! (docs/plans/2026-12-05/02-wall-and-door-probes.md, probe B).
//!
//! Owner, build 19: "The guest was unable to open the doors, the prompt never appeared." door_watch.rs sees only the
//! script action-button regions; the doors opened in build 19 were ObjAct doors, which it never saw.
//!
//! Static analysis of 2.7.2.0 (read-only):
//! - Each ObjAct sub-manager's update `0x1405C0C50(man, _)` reads its enable byte `man+0x10` and, only when it is set,
//!   registers a candidate (`0x1405C1D30`) and runs the finder `0x1405C1080(man, _)` with the same `man`; then each
//!   entry of the array `[man+0x78]` (count `[man+0x80]`, stride 0xE0) is updated. So a finder line always reads
//!   enable 1; a sub-manager with the byte off has no finder line at all.
//! - The finder keeps its choice at `man+0x85` (candidate), `+0x88`, `+0x8C` (ActionButtonParam id), `+0x90`; it
//!   gives up while `[CSMenuMan]+0x1C` is set or the player's state word `[[[P+0x190]+0x88]+0x10]+0x68` is not 0, and
//!   tests each entry with the reach test `0x1405B98B0(entry, actor)` (its region function is `0x140A67620`, not the
//!   one door_watch hooks). The actor comes from the spectate camera override (`WorldChrManDbg+0xB8`) when one is set.
//! - The press check `0x1405BBC20(entry, actor)` reads only the ObjActParam key requirement (a goods item in this
//!   game's inventory, or a SpEffect); its refusal shows a failure message, so it never causes "no prompt".
//! - This game's door use `0x1405C04A0(man, index, user)` is sent to the others; another game's use is applied by
//!   `0x1405C05D0(sub-manager, index, user, kind)` only when the receiving loop `0x1405C4840` found a loaded matching
//!   sub-manager: a use for a door not loaded here is dropped silently.
//!
//! The finder's game-wide inputs (the menu gate, the state word, the camera override) are read once per frame by
//! [`tick`], not per sub-manager, and logged only once a value has held for [`INPUTS_SETTLE`]: they flip with every
//! action in a fight, and a stale one (the case the probe is for) holds. Every pointer behind them is checked once per
//! load and pointer (door_watch::Known), not once a second: a per-frame `readable` would ask the OS about each object
//! every second (6 to 17 ms a question in this game).
//!
//! Live switch `objact_watch` (off: the hooks only call the original).

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};

use crate::door_watch::{Known, cap_open, take_line};

const OBJACT_FINDER_OFFSET: usize = 0x1_405c_1080 - 0x1_4000_0000;
const OBJACT_FINDER_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0xA1];
const OBJACT_REACH_OFFSET: usize = 0x1_405b_98b0 - 0x1_4000_0000;
const OBJACT_REACH_PROLOGUE: [u8; 16] = [0x40, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x81, 0xEC, 0x30, 0x01, 0x00, 0x00, 0x48];
const OBJACT_PRESS_OFFSET: usize = 0x1_405b_bc20 - 0x1_4000_0000;
const OBJACT_PRESS_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x48, 0x89, 0x74, 0x24, 0x20, 0x57];
const OBJACT_USE_HERE_OFFSET: usize = 0x1_405c_04a0 - 0x1_4000_0000;
const OBJACT_USE_HERE_PROLOGUE: [u8; 14] = [0x4C, 0x89, 0x44, 0x24, 0x18, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x58, 0x48, 0x63, 0xF2];
const OBJACT_USE_REMOTE_OFFSET: usize = 0x1_405c_05d0 - 0x1_4000_0000;
const OBJACT_USE_REMOTE_PROLOGUE: [u8; 16] = [0x4C, 0x89, 0x44, 0x24, 0x18, 0x55, 0x53, 0x56, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48];
/// `CSMenuMan` (its `+0x1C` word stops the finder while set).
const OBJACT_MENU_MAN_OFFSET: usize = 0x1_43d7_2840 - 0x1_4000_0000;

/// At most this many entries are walked in one sub-manager (the array holds far fewer in practice).
const ENTRY_MAX: usize = 2048;
const ENTRY_STRIDE: usize = 0xe0;
/// The entry walk runs at most this often per sub-manager.
const WALK_EVERY: Duration = Duration::from_millis(500);
/// Sub-managers tracked at once, entry handles kept in reach at once.
const MANAGERS_MAX: usize = 32;
const REACH_SLOTS: usize = 256;
/// The finder's inputs are logged once a value has held this long.
const INPUTS_SETTLE: Duration = Duration::from_secs(1);

/// Lines per session, by kind (each kind writes one cap line when it runs out: door_watch::take_line).
const FINDER_LOG_MAX: u32 = 400;
const INPUT_LOG_MAX: u32 = 200;
const ENTRY_LOG_MAX: u32 = 600;
const SUMMARY_LOG_MAX: u32 = 100;
const REACH_LOG_MAX: u32 = 400;
const PRESS_LOG_MAX: u32 = 200;
const USE_LOG_MAX: u32 = 200;
const LOAD_LOG_MAX: u32 = 200;

static BASE: AtomicUsize = AtomicUsize::new(0);
static FINDER_LOGS: AtomicU32 = AtomicU32::new(0);
static INPUT_LOGS: AtomicU32 = AtomicU32::new(0);
static ENTRY_LOGS: AtomicU32 = AtomicU32::new(0);
static SUMMARY_LOGS: AtomicU32 = AtomicU32::new(0);
static REACH_LOGS: AtomicU32 = AtomicU32::new(0);
static PRESS_LOGS: AtomicU32 = AtomicU32::new(0);
static HERE_LOGS: AtomicU32 = AtomicU32::new(0);
static REMOTE_LOGS: AtomicU32 = AtomicU32::new(0);
static LOAD_LOGS: AtomicU32 = AtomicU32::new(0);
/// Door uses this session (here, from the other game) and at the last load-end line.
static USES_HERE: AtomicU32 = AtomicU32::new(0);
static USES_REMOTE: AtomicU32 = AtomicU32::new(0);
static USES_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
static USES_HERE_AT_LOAD: AtomicU32 = AtomicU32::new(0);
static USES_REMOTE_AT_LOAD: AtomicU32 = AtomicU32::new(0);
/// Reach tests since the last load end, and how many answered "in reach".
static REACH_TESTS: AtomicU32 = AtomicU32::new(0);
static REACH_YES: AtomicU32 = AtomicU32::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects or ranges checked by `door_watch::readable`.
    unsafe { (addr as *const T).read_volatile() }
}

/// A field behind a pointer, only when its bytes are readable (cached region check; used only for a line being
/// written).
fn peek_checked<T: Copy + Default>(addr: usize) -> Option<T> {
    crate::door_watch::readable(addr, std::mem::size_of::<T>()).then(|| peek::<T>(addr))
}

/// The ObjAct entry states (the game's own debug names, static): 0 watch, 1 request, 2 reserve, 3 execute, 4 stopped.
fn state_name(state: u32) -> String {
    match state {
        0 => "watch".to_string(),
        1 => "request".to_string(),
        2 => "reserve".to_string(),
        3 => "execute".to_string(),
        4 => "stopped".to_string(),
        other => format!("?{other}"),
    }
}

/// The spectate camera override relative to this game's player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Camera {
    None,
    Own,
    Other(usize),
}

/// The override as the finder sees it (pure): none, this game's own player, or another character.
fn camera_of(override_chr: usize, own_player: usize) -> Camera {
    match override_chr {
        0 => Camera::None,
        o if o == own_player => Camera::Own,
        o => Camera::Other(o),
    }
}

/// The override as a line reads it (pure).
fn camera_text(camera: Camera) -> String {
    match camera {
        Camera::None => "none".to_string(),
        Camera::Own => "own".to_string(),
        Camera::Other(o) => format!("other {o:#x}"),
    }
}

/// How many entries one walk reads (pure): the array's count, never below 0 or above [`ENTRY_MAX`].
fn walk_count(count: i32) -> usize {
    usize::try_from(count).unwrap_or(0).min(ENTRY_MAX)
}

/// The entries whose state changed since the last walk (pure): `(index, old, new)`; the first walk of a sub-manager
/// (nothing kept yet) only keeps the states.
fn state_changes(kept: &mut Vec<u32>, now: &[u32]) -> Vec<(usize, u32, u32)> {
    if kept.is_empty() {
        kept.extend_from_slice(now);
        return Vec::new();
    }
    let changes = now.iter().enumerate().filter_map(|(i, s)| kept.get(i).filter(|old| *old != s).map(|old| (i, *old, *s))).collect();
    kept.clear();
    kept.extend_from_slice(now);
    changes
}

/// A walk's array: (load, array address, count).
type ArrayKey = (u32, usize, usize);

/// Whether this walk reads the array checked last (pure): `Some(readable)` for the same load, array and count (no
/// memory question). Anything else (a new load, a rebuilt or regrown array, a sub-manager freed and another one at
/// its address) starts the states over, so the first walk after it only keeps them, and needs one memory question.
fn array_known(kept: &mut Option<(ArrayKey, bool)>, states: &mut Vec<u32>, now: ArrayKey) -> Option<bool> {
    match *kept {
        Some((key, ok)) if key == now => Some(ok),
        _ => {
            *kept = None;
            states.clear();
            None
        }
    }
}

/// What the finder decided, per sub-manager, compared every frame (a line only on a change).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FinderTuple {
    candidate: u8,
    abp: i32,
    f88: i32,
    f90: i32,
    enable: u8,
    press: u8,
}

/// Whether the tuple changed (pure); keeps the new one.
fn tuple_changed(last: &mut Option<FinderTuple>, now: FinderTuple) -> bool {
    if *last == Some(now) {
        return false;
    }
    *last = Some(now);
    true
}

/// The finder's game-wide inputs, read once per frame by [`tick`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Inputs {
    menu_gate: Option<u32>,
    idle_word: Option<i32>,
    camera: Camera,
}

fn inputs_text(i: &Inputs) -> String {
    format!(
        "menu gate {} idle word {} camera override {}",
        i.menu_gate.map_or_else(|| "?".to_string(), |v| format!("{v:#x}")),
        opt(i.idle_word),
        camera_text(i.camera)
    )
}

/// A value logged only once it has held for [`INPUTS_SETTLE`] and differs from the last one logged (pure): flips
/// faster than that (every action in a fight) write nothing, a value that stays is written once.
struct Settle<T> {
    shown: Option<T>,
    pending: Option<(T, Instant)>,
}

impl<T: Copy + PartialEq> Settle<T> {
    const fn new() -> Self {
        Self { shown: None, pending: None }
    }

    fn step(&mut self, value: T, now: Instant) -> Option<T> {
        match self.pending {
            Some((v, _)) if v == value => {}
            _ => self.pending = Some((value, now)),
        }
        let (v, since) = self.pending?;
        if self.shown != Some(v) && now.saturating_duration_since(since) >= INPUTS_SETTLE {
            self.shown = Some(v);
            return Some(v);
        }
        None
    }
}

/// One sub-manager's kept state.
struct Manager {
    man: usize,
    tuple: Option<FinderTuple>,
    states: Vec<u32>,
    /// The array the states belong to and whether it was readable.
    array: Option<(ArrayKey, bool)>,
    walked: Option<Instant>,
    summary_load: u32,
}

#[derive(Default)]
struct State {
    managers: Vec<Manager>,
    /// The entry handles in reach at their last test, for the load [`State::reach_load`] (a load starts over).
    in_reach: HashSet<u64>,
    reach_load: u32,
    /// The last press line: (entry handle, allowed, when).
    press: Option<(u64, bool, Instant)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The finder's inputs: the pointers behind them (menu, modules, node, state object), the settle, the latest value.
static KNOWN: Mutex<Known<4>> = Mutex::new(Known::new());
static SETTLE: Mutex<Settle<Inputs>> = Mutex::new(Settle::new());
static LATEST: Mutex<Option<Inputs>> = Mutex::new(None);

/// Whether a reach answer is a change (pure): a handle counts as "not in reach" until a test says it is, so only real
/// edges are logged (not every entry's first "no" after each load). At most [`REACH_SLOTS`] handles are kept in reach
/// at once; one more is not logged.
fn reach_changed(in_reach: &mut HashSet<u64>, handle: u64, now: bool) -> bool {
    if now {
        if in_reach.contains(&handle) || in_reach.len() >= REACH_SLOTS {
            return false;
        }
        in_reach.insert(handle)
    } else {
        in_reach.remove(&handle)
    }
}

/// A `Retn` probe site: (name, address, entry bytes, body).
type RetnSite = (&'static str, usize, &'static [u8], fn(*mut Registers, usize) -> usize);
/// A jump-back probe site: (name, address, entry bytes, body).
type BackSite = (&'static str, usize, &'static [u8], fn(&Registers));

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let retn: [RetnSite; 3] = [
        ("the ObjAct finder", base + OBJACT_FINDER_OFFSET, &OBJACT_FINDER_PROLOGUE, finder_hook),
        ("the ObjAct reach test", base + OBJACT_REACH_OFFSET, &OBJACT_REACH_PROLOGUE, reach_hook),
        ("the ObjAct press check", base + OBJACT_PRESS_OFFSET, &OBJACT_PRESS_PROLOGUE, press_hook),
    ];
    for (name, site, prologue, body) in retn {
        crate::door_watch::install_probe_retn("objact_watch", name, site, prologue, body);
    }
    let back: [BackSite; 2] = [
        ("this game's door use", base + OBJACT_USE_HERE_OFFSET, &OBJACT_USE_HERE_PROLOGUE, use_here),
        ("the other game's door use", base + OBJACT_USE_REMOTE_OFFSET, &OBJACT_USE_REMOTE_PROLOGUE, use_remote),
    ];
    for (name, site, prologue, body) in back {
        if !crate::door_watch::code_matches(site, prologue) {
            log::warn!("objact_watch: {name} not hooked (the code differs at {site:#x})");
            continue;
        }
        let callback = move |regs: *mut Registers| {
            if crate::solo_rules::live_objact_watch() {
                // SAFETY: ilhook entry registers (read only).
                let r = unsafe { &*regs };
                let _ = catch_unwind(AssertUnwindSafe(|| body(r)));
            }
        };
        // SAFETY: a byte-checked function entry whose stolen bytes (14 or more) hold no relative instruction; the
        // callback only reads registers and logs, then the original runs unchanged.
        let hook = unsafe { hook_closure_jmp_back(site, callback, CallbackOption::None, HookFlags::empty()) };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("objact_watch: {name} hooked at {site:#x}");
            }
            Err(e) => log::warn!("objact_watch: hooking {name} failed: {e:?}"),
        }
    }
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of a register-argument function (the finder's, the reach test's and the press
    // check's two arguments); extra register arguments are inert.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

/// This game's player (`WorldChrMan` main player) and the spectate camera override (`WorldChrManDbg+0xB8`).
fn player_and_override() -> (usize, usize) {
    let player = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize))
        .flatten()
        .unwrap_or(0);
    let override_chr =
        crate::sdk::with_instance::<eldenring::cs::WorldChrManDbg, _>(|d| d.cam_override_chr_ins.map(|p| p.as_ptr() as usize))
            .flatten()
            .unwrap_or(0);
    (player, override_chr)
}

/// The player's state word the finder checks (`[[[P+0x190]+0x88]+0x10]+0x68`, 0 = idle), if readable. `player` is the
/// SDK's main player (live); each link behind it is checked once per load and pointer.
fn idle_word(known: &mut Known<4>, player: usize, load: u32) -> Option<i32> {
    let modules = peek::<usize>(player + 0x190);
    if !known.check(1, modules, 0x90, load, crate::door_watch::readable) {
        return None;
    }
    let node = peek::<usize>(modules + 0x88);
    if !known.check(2, node, 0x18, load, crate::door_watch::readable) {
        return None;
    }
    let state = peek::<usize>(node + 0x10);
    if !known.check(3, state, 0x6c, load, crate::door_watch::readable) {
        return None;
    }
    Some(peek::<i32>(state + 0x68))
}

/// `[CSMenuMan]+0x1C` (the finder gives up while it is set), if readable. The static is in the exe's image (always
/// mapped); the menu object is checked once per load and pointer.
fn menu_gate(known: &mut Known<4>, load: u32) -> Option<u32> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let menu = peek::<usize>(base + OBJACT_MENU_MAN_OFFSET);
    known.check(0, menu, 0x20, load, crate::door_watch::readable).then(|| peek::<u32>(menu + 0x1c))
}

/// An entry's ActionButtonParam id (`[entry+0x90]+0x28`) and door flag (`[entry+0x98]+0x10`), if readable.
fn entry_param(entry: usize) -> (Option<i32>, Option<u32>) {
    let param = peek::<usize>(entry + 0x90);
    let abp = peek_checked::<i32>(param + 0x28);
    let door = peek::<usize>(entry + 0x98);
    let flag = peek_checked::<u32>(door + 0x10).filter(|f| *f != 0);
    (abp, flag)
}

fn flag_text(flag: Option<u32>) -> String {
    match flag {
        None => "none".to_string(),
        Some(id) => match crate::flag_sync::read_flag(id) {
            Some(true) => format!("{id} = on"),
            Some(false) => format!("{id} = off"),
            None => format!("{id} = ?"),
        },
    }
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "?".to_string(), |v| v.to_string())
}

fn finder_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if crate::solo_rules::live_objact_watch() {
        let _ = catch_unwind(AssertUnwindSafe(|| after_finder(r.rcx as usize)));
    }
    ret as usize
}

/// What the finder decided, on a change; the entries' states every [`WALK_EVERY`]; a summary once per load. Reads only
/// fields of `man` (the live sub-manager the game passed): no memory question per frame.
fn after_finder(man: usize) {
    if man < 0x10000 {
        return;
    }
    let tuple = FinderTuple {
        candidate: peek::<u8>(man + 0x85),
        abp: peek::<i32>(man + 0x8c),
        f88: peek::<i32>(man + 0x88),
        f90: peek::<i32>(man + 0x90),
        enable: peek::<u8>(man + 0x10),
        press: peek::<u8>(man + 0x84),
    };
    let now = Instant::now();
    let load = crate::world_load::seq();
    // Decide under the lock; read the entries and write the lines after it.
    let (changed, walk, summary) = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let state = guard.get_or_insert_with(State::default);
        if !state.managers.iter().any(|m| m.man == man) {
            if state.managers.len() >= MANAGERS_MAX {
                state.managers.remove(0);
            }
            state.managers.push(Manager { man, tuple: None, states: Vec::new(), array: None, walked: None, summary_load: u32::MAX });
        }
        let Some(m) = state.managers.iter_mut().find(|m| m.man == man) else { return };
        let changed = tuple_changed(&mut m.tuple, tuple);
        let walk = m.walked.is_none_or(|t| now.saturating_duration_since(t) >= WALK_EVERY);
        if walk {
            m.walked = Some(now);
        }
        let summary = walk && m.summary_load != load;
        if summary {
            m.summary_load = load;
        }
        (changed, walk, summary)
    };
    if changed && take_line(&FINDER_LOGS, FINDER_LOG_MAX, "objact_watch: finder") {
        let inputs = LATEST.try_lock().ok().and_then(|l| *l).map_or_else(|| "inputs ?".to_string(), |i| inputs_text(&i));
        log::info!(
            "objact_watch: L{load} finder {man:#x}: candidate {} abp {} ({}, {}) | enable {} press {} | {inputs} ({})",
            tuple.candidate,
            tuple.abp,
            tuple.f88,
            tuple.f90,
            tuple.enable,
            tuple.press,
            crate::door_watch::who_line()
        );
    }
    if walk {
        walk_entries(man, load, summary);
    }
}

/// Read every entry's state and log the changes. The array is checked with one memory question only when it is new
/// (a new load, another array or count); the same array again asks nobody.
fn walk_entries(man: usize, load: u32, summary: bool) {
    let array = peek::<usize>(man + 0x78);
    let count = walk_count(peek::<i32>(man + 0x80));
    if count == 0 || array < 0x10000 {
        return;
    }
    let key: ArrayKey = (load, array, count);
    let known = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let Some(m) = guard.as_mut().and_then(|s| s.managers.iter_mut().find(|m| m.man == man)) else { return };
        array_known(&mut m.array, &mut m.states, key)
    };
    let readable = match known {
        Some(ok) => ok,
        None => {
            let ok = crate::door_watch::readable(array, count * ENTRY_STRIDE);
            let Ok(mut guard) = STATE.try_lock() else { return };
            if let Some(m) = guard.as_mut().and_then(|s| s.managers.iter_mut().find(|m| m.man == man)) {
                m.array = Some((key, ok));
            }
            ok
        }
    };
    if !readable {
        return;
    }
    let states: Vec<u32> = (0..count).map(|i| peek::<u32>(array + i * ENTRY_STRIDE + 0x50)).collect();
    let changes = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let Some(m) = guard.as_mut().and_then(|s| s.managers.iter_mut().find(|m| m.man == man)) else { return };
        if m.array != Some((key, true)) {
            return;
        }
        state_changes(&mut m.states, &states)
    };
    for (i, old, new) in changes {
        if !take_line(&ENTRY_LOGS, ENTRY_LOG_MAX, "objact_watch: entry states") {
            break;
        }
        let entry = array + i * ENTRY_STRIDE;
        let (abp, flag) = entry_param(entry);
        log::info!(
            "objact_watch: L{load} entry {i} handle {:#x} kick event {} state {}->{} abp {} door flag {} kick {} change {} send {}",
            peek::<u64>(entry + 0x48),
            peek::<i32>(entry + 8),
            state_name(old),
            state_name(new),
            opt(abp),
            flag_text(flag),
            peek::<u8>(entry + 0x80),
            peek::<u8>(entry + 0x81),
            peek::<u8>(entry + 0x82)
        );
    }
    if summary && take_line(&SUMMARY_LOGS, SUMMARY_LOG_MAX, "objact_watch: sub-manager summaries") {
        let mut by_state = [0usize; 5];
        let mut other = 0usize;
        for s in &states {
            match by_state.get_mut(*s as usize) {
                Some(n) => *n += 1,
                None => other += 1,
            }
        }
        log::info!(
            "objact_watch: L{load}: sub-manager {man:#x}: {} entries, states watch {} request {} reserve {} execute {} stopped {}{}",
            states.len(),
            by_state[0],
            by_state[1],
            by_state[2],
            by_state[3],
            by_state[4],
            if other > 0 { format!(" other {other}") } else { String::new() }
        );
    }
}

fn reach_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if crate::solo_rules::live_objact_watch() {
        let _ = catch_unwind(AssertUnwindSafe(|| after_reach(r.rcx as usize, r.rdx as usize, ret as u8 != 0)));
    }
    ret as usize
}

/// The reach answer per entry, on a real change (counted for the load-end line in any case).
fn after_reach(entry: usize, actor: usize, in_reach: bool) {
    if entry < 0x10000 {
        return;
    }
    REACH_TESTS.fetch_add(1, Ordering::Relaxed);
    if in_reach {
        REACH_YES.fetch_add(1, Ordering::Relaxed);
    }
    if !cap_open(&REACH_LOGS, REACH_LOG_MAX) {
        return;
    }
    let handle = peek::<u64>(entry + 0x48);
    let changed = {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let state = guard.get_or_insert_with(State::default);
        let load = crate::world_load::seq();
        if state.reach_load != load {
            state.reach_load = load;
            state.in_reach.clear();
        }
        reach_changed(&mut state.in_reach, handle, in_reach)
    };
    if !changed || !take_line(&REACH_LOGS, REACH_LOG_MAX, "objact_watch: reach answers") {
        return;
    }
    let (player, _) = player_and_override();
    let (abp, _) = entry_param(entry);
    log::info!(
        "objact_watch: L{} entry {handle:#x} in reach {} (actor is this game's own player {}, state {}, abp {})",
        crate::world_load::seq(),
        if in_reach { "yes" } else { "no" },
        if actor == player && actor != 0 { "yes" } else { "no" },
        state_name(peek::<u32>(entry + 0x50)),
        opt(abp)
    );
}

fn press_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if crate::solo_rules::live_objact_watch() && cap_open(&PRESS_LOGS, PRESS_LOG_MAX) {
        let _ = catch_unwind(AssertUnwindSafe(|| after_press(r.rcx as usize, r.rdx as usize, ret as u8 != 0)));
    }
    ret as usize
}

/// One line per press (the same entry and answer again within 2 s is the same press).
fn after_press(entry: usize, actor: usize, allowed: bool) {
    if entry < 0x10000 {
        return;
    }
    let handle = peek::<u64>(entry + 0x48);
    let now = Instant::now();
    {
        let Ok(mut guard) = STATE.try_lock() else { return };
        let state = guard.get_or_insert_with(State::default);
        if let Some((h, a, at)) = state.press
            && h == handle
            && a == allowed
            && now.saturating_duration_since(at) < Duration::from_secs(2)
        {
            return;
        }
        state.press = Some((handle, allowed, now));
    }
    if !take_line(&PRESS_LOGS, PRESS_LOG_MAX, "objact_watch: presses") {
        return;
    }
    let param = peek::<usize>(entry + 0x90);
    let readable = crate::door_watch::readable(param, 0x30);
    let field = |off: usize| if readable { peek::<u8>(param + off).to_string() } else { "?".to_string() };
    let message = if readable { peek::<i32>(param + 4).to_string() } else { "?".to_string() };
    let (_, flag) = entry_param(entry);
    let (player, _) = player_and_override();
    log::info!(
        "objact_watch: L{} press entry {handle:#x} -> {} (requirement {}/{}, bypass {}, failure msg {message}, door flag {}, actor own {}, chr type {})",
        crate::world_load::seq(),
        if allowed { "allowed" } else { "refused" },
        field(0x21),
        field(0x22),
        field(0x8),
        flag_text(flag),
        if actor == player && actor != 0 { "yes" } else { "no" },
        opt(crate::door_watch::own_chr_type())
    );
}

/// This game uses a door (`0x1405C04A0(man, index, user)`): the use goes to the other games.
fn use_here(r: &Registers) {
    let n = USES_HERE.fetch_add(1, Ordering::Relaxed) + 1;
    if take_line(&HERE_LOGS, USE_LOG_MAX, "objact_watch: uses here") {
        log::info!("objact_watch: L{} use here: entry index {} (sent to the others) #{n}", crate::world_load::seq(), r.rdx as i32);
    }
}

/// Another game's door use matched a loaded sub-manager here (`0x1405C05D0(sub-manager, index, user, kind)`).
fn use_remote(r: &Registers) {
    let n = USES_REMOTE.fetch_add(1, Ordering::Relaxed) + 1;
    if take_line(&REMOTE_LOGS, USE_LOG_MAX, "objact_watch: uses from the other game") {
        log::info!(
            "objact_watch: L{} use from the other game applied: entry index {} kind {} #{n}",
            crate::world_load::seq(),
            r.rdx as i32,
            r.r9 as i32
        );
    }
}

/// Every frame on the game thread (session_actions): the finder's inputs, and at each load end the door uses and reach
/// tests since the last one.
pub fn tick() {
    if !crate::solo_rules::live_objact_watch() {
        return;
    }
    let _ = catch_unwind(|| {
        inputs_frame();
        load_end();
    });
}

/// The finder's game-wide inputs, once per frame; a line once a new value has held for [`INPUTS_SETTLE`].
fn inputs_frame() {
    let load = crate::world_load::seq();
    let (player, override_chr) = player_and_override();
    let inputs = {
        let Ok(mut known) = KNOWN.try_lock() else { return };
        Inputs {
            menu_gate: menu_gate(&mut known, load),
            idle_word: if player >= 0x10000 { idle_word(&mut known, player, load) } else { None },
            camera: camera_of(override_chr, player),
        }
    };
    if let Ok(mut latest) = LATEST.try_lock() {
        *latest = Some(inputs);
    }
    let settled = {
        let Ok(mut settle) = SETTLE.try_lock() else { return };
        settle.step(inputs, Instant::now())
    };
    if let Some(v) = settled
        && take_line(&INPUT_LOGS, INPUT_LOG_MAX, "objact_watch: finder inputs")
    {
        log::info!("objact_watch: L{load} finder inputs (held {} s): {} ({})", INPUTS_SETTLE.as_secs(), inputs_text(&v), crate::door_watch::who_line());
    }
}

/// At each load end (every one, also with no door used: a zero is the evidence that a use never arrived).
fn load_end() {
    let load = crate::world_load::seq();
    let before = USES_LOAD.swap(load, Ordering::Relaxed);
    if before == load {
        return;
    }
    let (here, remote) = (USES_HERE.load(Ordering::Relaxed), USES_REMOTE.load(Ordering::Relaxed));
    let here_before = USES_HERE_AT_LOAD.swap(here, Ordering::Relaxed);
    let remote_before = USES_REMOTE_AT_LOAD.swap(remote, Ordering::Relaxed);
    let tests = REACH_TESTS.swap(0, Ordering::Relaxed);
    let yes = REACH_YES.swap(0, Ordering::Relaxed);
    // The first frame (no load ended yet) only starts the counts.
    if before == u32::MAX || !take_line(&LOAD_LOGS, LOAD_LOG_MAX, "objact_watch: load-end uses") {
        return;
    }
    log::info!(
        "objact_watch: L{load} uses: {} here, {} from the other game since the last load ({here} / {remote} this session); reach tests since the last load {tests}, {yes} in reach",
        here.wrapping_sub(here_before),
        remote.wrapping_sub(remote_before)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_change_is_logged_once() {
        let mut kept = Vec::new();
        // The first walk only keeps the states.
        assert!(state_changes(&mut kept, &[0, 0, 4]).is_empty());
        assert_eq!(state_changes(&mut kept, &[0, 3, 4]), [(1, 0, 3)]);
        // The same states again: nothing.
        assert!(state_changes(&mut kept, &[0, 3, 4]).is_empty());
        assert_eq!(state_changes(&mut kept, &[1, 3, 0]), [(0, 0, 1), (2, 4, 0)]);
        // A grown array: the new entries are kept, not logged.
        assert!(state_changes(&mut kept, &[1, 3, 0, 2]).is_empty());
        assert_eq!(kept, [1, 3, 0, 2]);
    }

    /// A new load, or another array or count at the same sub-manager address, starts the states over: the next walk
    /// only keeps them (no "changed" line for doors that never changed), and asks about the array once.
    #[test]
    fn a_new_load_or_array_starts_the_states_over() {
        let mut kept = None;
        let mut states = Vec::new();
        assert_eq!(array_known(&mut kept, &mut states, (4, 0x5000_0000, 3)), None);
        kept = Some(((4, 0x5000_0000, 3), true));
        assert!(state_changes(&mut states, &[0, 0, 4]).is_empty());
        // The same array in the same load: known, the states stand.
        assert_eq!(array_known(&mut kept, &mut states, (4, 0x5000_0000, 3)), Some(true));
        assert_eq!(states, [0, 0, 4]);
        // The next load (a freed sub-manager's address reused, the array rebuilt): over.
        assert_eq!(array_known(&mut kept, &mut states, (5, 0x5000_0000, 3)), None);
        assert!(states.is_empty() && kept.is_none());
        assert!(state_changes(&mut states, &[4, 4, 0]).is_empty(), "the first walk after a load only keeps the states");
        kept = Some(((5, 0x5000_0000, 3), true));
        // Another array or count: over too.
        assert_eq!(array_known(&mut kept, &mut states, (5, 0x5100_0000, 3)), None);
        kept = Some(((5, 0x5100_0000, 3), false));
        assert_eq!(array_known(&mut kept, &mut states, (5, 0x5100_0000, 3)), Some(false), "a refusal is kept, not asked again");
        assert_eq!(array_known(&mut kept, &mut states, (5, 0x5100_0000, 4)), None);
    }

    #[test]
    fn the_entry_walk_stops_at_the_count_cap() {
        assert_eq!(walk_count(0), 0);
        assert_eq!(walk_count(-5), 0);
        assert_eq!(walk_count(37), 37);
        assert_eq!(walk_count(2048), 2048);
        assert_eq!(walk_count(100_000), ENTRY_MAX);
    }

    #[test]
    fn an_unchanged_finder_tuple_writes_nothing() {
        let tuple = FinderTuple { candidate: 1, abp: 9000, f88: 3, f90: 7, enable: 1, press: 0 };
        let mut last = None;
        assert!(tuple_changed(&mut last, tuple));
        assert!(!tuple_changed(&mut last, tuple));
        assert!(tuple_changed(&mut last, FinderTuple { candidate: 0, ..tuple }));
        assert!(tuple_changed(&mut last, FinderTuple { candidate: 0, press: 1, ..tuple }));
        assert!(!tuple_changed(&mut last, FinderTuple { candidate: 0, press: 1, ..tuple }));
    }

    /// The finder's inputs flip with every action in a fight: nothing is written until a value holds for
    /// [`INPUTS_SETTLE`], and a held value is written once.
    #[test]
    fn the_finder_inputs_are_logged_once_they_hold() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let idle = Inputs { menu_gate: Some(0), idle_word: Some(0), camera: Camera::None };
        let busy = Inputs { idle_word: Some(7), ..idle };
        let mut s = Settle::new();
        assert_eq!(s.step(idle, ms(0)), None);
        assert_eq!(s.step(idle, ms(1000)), Some(idle));
        assert_eq!(s.step(idle, ms(5000)), None);
        // A fight: busy and idle every 300 ms: nothing.
        for k in 0..20 {
            let v = if k % 2 == 0 { busy } else { idle };
            assert_eq!(s.step(v, ms(6000 + k * 300)), None, "flip {k}");
        }
        // A stale state word that stays: written once, after a second.
        assert_eq!(s.step(busy, ms(20_000)), None);
        assert_eq!(s.step(busy, ms(20_900)), None);
        assert_eq!(s.step(busy, ms(21_000)), Some(busy));
        assert_eq!(s.step(busy, ms(30_000)), None);
    }

    /// Only real reach edges are logged: an entry's first "no" (every entry, after every load) is not a change.
    #[test]
    fn a_reach_answer_is_logged_on_a_real_change_only() {
        let mut set = HashSet::new();
        assert!(!reach_changed(&mut set, 0x10, false));
        assert!(!reach_changed(&mut set, 0x10, false));
        assert!(reach_changed(&mut set, 0x10, true));
        assert!(!reach_changed(&mut set, 0x10, true));
        assert!(reach_changed(&mut set, 0x10, false));
        // Many handles out of reach cost no slot; the table holds the ones in reach.
        for h in 0..10_000u64 {
            assert!(!reach_changed(&mut set, 0x1000 + h, false));
        }
        assert!(set.is_empty());
        for h in 0..REACH_SLOTS as u64 {
            assert!(reach_changed(&mut set, 0x10_0000 + h, true));
        }
        assert!(!reach_changed(&mut set, 0x20_0000, true), "a full table logs no more");
        assert!(reach_changed(&mut set, 0x10_0000, false));
        assert!(reach_changed(&mut set, 0x20_0000, true), "a freed slot is used again");
    }

    #[test]
    fn state_names_follow_the_games_table() {
        let names: Vec<String> = (0..5).map(state_name).collect();
        assert_eq!(names, ["watch", "request", "reserve", "execute", "stopped"]);
        assert_eq!(state_name(9), "?9");
    }

    #[test]
    fn the_override_reads_none_own_or_other() {
        let text = |o: usize, own: usize| camera_text(camera_of(o, own));
        assert_eq!(text(0, 0x7ff0_0000), "none");
        assert_eq!(text(0x7ff0_0000, 0x7ff0_0000), "own");
        assert_eq!(text(0x7ff0_1000, 0x7ff0_0000), "other 0x7ff01000");
        let i = Inputs { menu_gate: Some(0x10), idle_word: None, camera: camera_of(0x7ff0_1000, 0x7ff0_0000) };
        assert_eq!(inputs_text(&i), "menu gate 0x10 idle word ? camera override other 0x7ff01000");
    }
}
