//! Fork (2026-12-05): which assets, asset effects, map parts and ObjAct states the world's scripts change, per game.
//! Log only; nothing here changes the game (docs/plans/2026-12-05/02-wall-and-door-probes.md, probe A).
//!
//! Why: build 19's white walls in the Stranded Graveyard (owner: "It was on both of our screens. It appeared to the
//! fogwall that prevents multiplayer from exploring the map together"). The walls are most likely the engine's
//! multiplayer-only assets (wall_watch.rs), not script-drawn; this probe confirms that (no line for the wall's
//! entities on either game) and logs every ObjAct state the scripts set (2005[5]/[6]/[14]), which the door prompt
//! question needs.
//!
//! Static analysis of 2.7.2.0 (read-only): the EMEVD bank dispatcher `0x140569040(handler table, _, event)` calls the
//! bank 2005 handler `0x140572360`, the bank 2006 handler `0x140574F80` and the bank 2012 handler `0x140571510`, each
//! with the running `CSEmkEventIns` in r8 and four register arguments, verdict in al. The instruction is at
//! `[event+0xD0]` (bank, index at +4, argument length at +8, argument offset at +0x10); the arguments at
//! `[event+0xD8]`, or, when that is 0, at `data + [data+0x78] + offset` with `data = [[event+0xC8]+8]` (none when
//! `[data+0x78]` is -1): the 2006 handler's own choice (`0x140574FBC`, resolver `0x140CE3A30`), so a shared common
//! script's parameters arrive resolved.
//!
//! Each (generation, bank, index, event, slot, block, arguments) is logged once; a generation is a load, the world
//! reset after a rest, or a dead guest's reload. Live switch `draw_watch` (off: the hooks only call the original).
//!
//! Live switch `presence_diff` (docs/plans/2026-12-07c/08-world-mirror-npcs.md, PORT item 133): the bank 2004 handler
//! `0x140569740` (the same dispatcher, the same `(table, _, event, _)` shape; its jump table takes `[ins+4] - 1`) is
//! hooked too, and its index 5 (the character enable, arguments entity and state) is logged once per generation as
//! `2004[5] .. chr {entity} -> on|off`; every character enable (2004[5]) and asset enable (2005[3]) of the current
//! generation is kept with its event (world_mirror.rs's presence diff), and on a guest each event's flag tests (3[0],
//! 3[1], 1003[1], 1003[2]) once per event id that hid something. Only in a session (offline, after the line cap, the
//! hooks only call the original, as build 23). The keep path's memory checks use [`keep_readable`]: pages the OS
//! answered for are kept 10 s, and a miss asks within `os_check_budget` (over it, the call keeps nothing and a later
//! one tries again).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::Registers;
use unseamless_core::world_mirror::Thing;

/// The bank 2004 handler (characters): `mov rax,rsp; mov [rax+8],rbx; push rbp/rsi/rdi/r12/r13/r14` (16 bytes, no
/// relative instruction).
const DRAW_2004_OFFSET: usize = 0x1_4056_9740 - 0x1_4000_0000;
const DRAW_2004_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x48, 0x89, 0x58, 0x08, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56];
const DRAW_2005_OFFSET: usize = 0x1_4057_2360 - 0x1_4000_0000;
const DRAW_2005_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D];
const DRAW_2006_OFFSET: usize = 0x1_4057_4f80 - 0x1_4000_0000;
const DRAW_2006_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x30, 0x49];
const DRAW_2012_OFFSET: usize = 0x1_4057_1510 - 0x1_4000_0000;
const DRAW_2012_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x74, 0x24, 0x20, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x49, 0x8B, 0x80, 0xD0, 0x00, 0x00];
/// docs/plans/2026-12-09b/11 (PORT item 180, live switch `guest_rest_story`): the bank 2000 handler (system; index 0
/// starts an event: slot word at +0, event id at +4). The dispatcher `0x140569040` calls it with the same `(table, _,
/// event, _)` shape as the 2004 handler (r8 = the running `CSEmkEventIns`, its instruction at `[r8+0xD0]`, index at +4;
/// arguments from the `+0xD8` override, else the resolver `0x140CE3A30`, as [`instruction_args`] reads them); it answers
/// al = 1 for a handled index (0 for an unknown one), so a skipped 2000[0] answers 1 without the original and the event
/// advances as after a run. Entry: `mov rax,rsp; push rbp; lea rbp,[rax-0x1D8]; sub rsp,0x2D0` (18 bytes, no relative
/// operand; found from the dispatcher's bank 0x7D0 branch, handler object at `[rcx+0]`).
const DRAW_2000_OFFSET: usize = 0x1_4057_5bb0 - 0x1_4000_0000;
const DRAW_2000_PROLOGUE: [u8; 18] = [0x48, 0x8B, 0xC4, 0x55, 0x48, 0x8D, 0xA8, 0x28, 0xFE, 0xFF, 0xFF, 0x48, 0x81, 0xEC, 0xD0, 0x02, 0x00, 0x00];
/// `GameMan` (this game's world type at `+0xBCA`, 0 = its own world).
const DRAW_GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;

/// Lines per game and session.
const DRAW_LOG_MAX: u32 = 4000;
/// Argument words shown (16 bytes).
const ARG_WORDS: usize = 4;

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
static GEN: AtomicU32 = AtomicU32::new(0);
/// The load number the current generation started at (u32::MAX: none yet).
static GEN_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
/// docs/plans/2026-12-07c/05-boss-wipe-and-grace.md (boss_rules' load-end guard line, log only): the load and the
/// moment its first watched instruction ran (its scripts started), when the lock was free.
static GEN_LOAD_AT: Mutex<Option<(u32, std::time::Instant)>> = Mutex::new(None);

/// When the scripts of `load` started, as far as this probe saw (its first watched instruction in that load).
pub(crate) fn events_started(load: u32) -> Option<std::time::Instant> {
    GEN_LOAD_AT.try_lock().ok().and_then(|g| *g).filter(|(l, _)| *l == load).map(|(_, t)| t)
}

/// (bank, index, event id, slot, block, argument count, arguments).
type DrawKey = (u32, u32, u32, u16, u32, u8, [u32; ARG_WORDS]);

/// The keys logged in the current generation.
#[derive(Default)]
struct Drawn {
    generation: u32,
    keys: HashSet<DrawKey>,
}

impl Drawn {
    /// Whether `key` is new in generation `generation` (pure); a new generation forgets the old keys.
    fn first_time(&mut self, generation: u32, key: DrawKey) -> bool {
        if generation != self.generation {
            self.generation = generation;
            self.keys.clear();
        }
        self.keys.insert(key)
    }
}

static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

/// Whether the bank 2004 handler is hooked (presence_diff says once when it is not: assets only).
static CHR_HOOKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INIT_HOOKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The enables of one generation: (thing, entity) -> (enabled, event id, block), the last one each.
#[derive(Default)]
struct Enables {
    generation: u32,
    load: u32,
    last: HashMap<(Thing, u32), (bool, u32, u32)>,
}

impl Enables {
    /// Keep an enable of generation `generation` at load `load` (pure): a new generation or load forgets the old ones; at
    /// most [`ENABLES_MAX`] entities a generation.
    fn note(&mut self, generation: u32, load: u32, key: (Thing, u32), value: (bool, u32, u32)) {
        if generation != self.generation || load != self.load {
            self.generation = generation;
            self.load = load;
            self.last.clear();
        }
        if self.last.len() < ENABLES_MAX || self.last.contains_key(&key) {
            self.last.insert(key, value);
        }
    }
}

const ENABLES_MAX: usize = 8192;
static ENABLES: Mutex<Option<Enables>> = Mutex::new(None);

/// Each enabling event's flag tests, once per event id: (first, last) flag ids (a single flag: first == last).
static EVENT_FLAGS: Mutex<Option<FlagTests>> = Mutex::new(None);
/// Event id -> its flag tests.
type FlagTests = HashMap<u32, Vec<(u32, u32)>>;
const EVENT_FLAGS_MAX: usize = 2048;
/// Flag tests kept per event.
const FLAG_TESTS_MAX: usize = 8;
/// Instructions read per event for its flag tests.
const FLAG_TEST_INSTRUCTIONS: usize = 512;

/// Pages the OS (or the last second's regions) called readable, for the keep path: page -> when; per (load, generation).
struct KeepPages {
    key: (u32, u32),
    pages: HashMap<usize, std::time::Instant>,
}
static KEEP_PAGES: Mutex<Option<KeepPages>> = Mutex::new(None);
/// How long a page answer is kept (the region cache keeps 1 s; events and their scripts stay put while they run).
const KEEP_PAGE_TTL: std::time::Duration = std::time::Duration::from_secs(10);
const KEEP_PAGES_MAX: usize = 4096;
/// Pages one check may span and still be kept page by page.
const KEEP_SPAN_MAX: usize = 16;

/// A memory check of the keep path is over `os_check_budget` now: nothing is kept, a later call tries again.
struct Busy;

/// The pages `[addr, addr + len)` covers (pure): (first, last) page numbers; None for an empty or wrapping range.
fn pages_of(addr: usize, len: usize) -> Option<(usize, usize)> {
    let last = addr.checked_add(len.max(1))? - 1;
    Some((addr >> 12, last >> 12))
}

/// presence_diff's memory check (review fix): no budgeted OS ask per handler call for the whole run. A range whose
/// pages were called readable in the last [`KEEP_PAGE_TTL`] (this load and generation) asks nobody; else the last
/// second's regions; else `door_watch::readable_now` (budgeted; None over the budget).
fn keep_readable(addr: usize, len: usize) -> Option<bool> {
    if addr < 0x10000 {
        return Some(false);
    }
    let Some((first, last)) = pages_of(addr, len) else { return Some(false) };
    if last - first >= KEEP_SPAN_MAX {
        return crate::door_watch::readable_now(addr, len);
    }
    let key = (crate::world_load::seq(), GEN.load(Ordering::Relaxed));
    let now = std::time::Instant::now();
    if let Ok(mut p) = KEEP_PAGES.try_lock() {
        let p = p.get_or_insert_with(|| KeepPages { key, pages: HashMap::new() });
        if p.key != key || p.pages.len() >= KEEP_PAGES_MAX {
            p.key = key;
            p.pages.clear();
        }
        if (first..=last).all(|pg| p.pages.get(&pg).is_some_and(|t| now.saturating_duration_since(*t) < KEEP_PAGE_TTL)) {
            return Some(true);
        }
    }
    let ok = if crate::door_watch::readable_cached(addr, len) { true } else { crate::door_watch::readable_now(addr, len)? };
    if ok
        && let Ok(mut p) = KEEP_PAGES.try_lock()
        && let Some(p) = p.as_mut()
        && p.key == key
    {
        for pg in first..=last {
            p.pages.insert(pg, now);
        }
    }
    Some(ok)
}

/// Whether the enables are kept now (live switch `presence_diff`, in a session only).
fn keeping() -> bool {
    crate::solo_rules::live_presence_diff() && crate::world_mirror::in_session()
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects or ranges checked by `door_watch::readable`.
    unsafe { (addr as *const T).read_volatile() }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let chr = crate::door_watch::install_probe_retn(
        "draw_watch",
        "the bank 2004 handler (character enables)",
        base + DRAW_2004_OFFSET,
        &DRAW_2004_PROLOGUE,
        chr_hook,
    );
    CHR_HOOKED.store(chr, Ordering::Relaxed);
    // Spec 2026-12-09b/11 decision 2 (B): common event 0's inits on a client load (solo_rules::story_init_skip).
    let init = crate::door_watch::install_probe_retn(
        "draw_watch",
        "the bank 2000 handler (event starts)",
        base + DRAW_2000_OFFSET,
        &DRAW_2000_PROLOGUE,
        init_hook,
    );
    INIT_HOOKED.store(init, Ordering::Relaxed);
    let sites: [(&str, usize, &[u8]); 3] = [
        ("the bank 2005 handler (assets, ObjAct states)", base + DRAW_2005_OFFSET, &DRAW_2005_PROLOGUE),
        ("the bank 2006 handler (asset effects)", base + DRAW_2006_OFFSET, &DRAW_2006_PROLOGUE),
        ("the bank 2012 handler (map parts)", base + DRAW_2012_OFFSET, &DRAW_2012_PROLOGUE),
    ];
    for (name, site, prologue) in sites {
        crate::door_watch::install_probe_retn("draw_watch", name, site, prologue, handler_hook);
    }
}

/// A new generation: every instruction is logged once more from now on (a load, the world reset after a rest, a dead
/// guest's reload).
pub fn new_generation(why: &str) {
    let n = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    if crate::solo_rules::live_draw_watch() && LOGS.load(Ordering::Relaxed) < DRAW_LOG_MAX {
        log::info!("draw_watch: L{} generation {n} ({why})", crate::world_load::seq());
    }
}

/// The current generation (world_mirror.rs: a new one after a followed reset asks the host again).
pub(crate) fn generation() -> u32 {
    GEN.load(Ordering::Relaxed)
}

/// Whether the bank 2004 handler is hooked (character enables are kept).
pub(crate) fn characters_hooked() -> bool {
    CHR_HOOKED.load(Ordering::Relaxed)
}

/// The enables kept in the current generation and load: (thing, entity, enabled, event id, block). Empty when nothing
/// was kept since the last load.
pub(crate) fn enables_now() -> Vec<(Thing, u32, bool, u32, u32)> {
    let load = crate::world_load::seq();
    ENABLES
        .lock()
        .ok()
        .and_then(|e| {
            e.as_ref()
                .filter(|e| e.load == load && e.generation == GEN.load(Ordering::Relaxed))
                .map(|e| e.last.iter().map(|((t, n), (on, ev, b))| (*t, *n, *on, *ev, *b)).collect())
        })
        .unwrap_or_default()
}

/// An event's flag tests as kept (None: not read).
pub(crate) fn event_flags(event_id: u32) -> Option<Vec<(u32, u32)>> {
    EVENT_FLAGS.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(&event_id).cloned()))
}

/// What an enable instruction enables (pure): 2004[5] a character, 2005[3] an asset.
fn enable_thing(bank: u32, index: u32) -> Option<Thing> {
    match (bank, index) {
        (2004, 5) => Some(Thing::Chr),
        (2005, 3) => Some(Thing::Asset),
        _ => None,
    }
}

/// The flag test of an instruction (pure, its argument words): 3[0] IfEventFlag, 1003[1] SkipIfEventFlag and
/// 1003[2] EndIfEventFlag hold the flag at word 1; 3[1] IfBatchEventFlags the range at words 1 and 2. A 0 (a common
/// script's parameter slot) is no test.
fn flag_test_of(bank: u32, op: u32, words: &[u32]) -> Option<(u32, u32)> {
    match (bank, op) {
        (3, 0) | (1003, 1) | (1003, 2) => words.get(1).filter(|f| **f != 0).map(|f| (*f, *f)),
        (3, 1) => match (words.get(1), words.get(2)) {
            (Some(&a), Some(&b)) if a != 0 && b >= a => Some((a, b)),
            _ => None,
        },
        _ => None,
    }
}

/// Read a running event's flag tests (its whole script, as `door_watch::dump_event` reads it): at most
/// [`FLAG_TESTS_MAX`], in order, no repeats; empty when the script cannot be read. Its memory checks are
/// [`keep_readable`]'s: Err when one is over the budget (nothing kept; the event's next enable tries again).
fn read_flag_tests(event: usize) -> Result<Vec<(u32, u32)>, Busy> {
    let busy = std::cell::Cell::new(false);
    let readable = |addr: usize, len: usize| match keep_readable(addr, len) {
        Some(ok) => ok,
        None => {
            busy.set(true);
            false
        }
    };
    let tests = flag_tests_with(event, readable);
    if busy.get() { Err(Busy) } else { Ok(tests.unwrap_or_default()) }
}

/// [`read_flag_tests`] with its memory check (None: the script cannot be read).
fn flag_tests_with(event: usize, readable: impl Fn(usize, usize) -> bool) -> Option<Vec<(u32, u32)>> {
    if !readable(event + 0xa0, 0x10) {
        return None;
    }
    let (ctx, header) = (peek::<usize>(event + 0xa0), peek::<usize>(event + 0xa8));
    if !readable(ctx + 8, 8) || !readable(header, 0x18) {
        return None;
    }
    let data = peek::<usize>(ctx + 8);
    if !readable(data, 0x80) {
        return None;
    }
    let count = (peek::<u64>(header + 8) as usize).min(FLAG_TEST_INSTRUCTIONS);
    let first = data + peek::<u64>(data + 0x28) as usize + peek::<u64>(header + 0x10) as usize;
    let args = data.wrapping_add(peek::<u64>(data + 0x78) as usize);
    if count == 0 || !readable(first, count * 0x20) {
        return None;
    }
    let mut out: Vec<(u32, u32)> = Vec::new();
    for i in 0..count {
        let ins = first + i * 0x20;
        let (bank, op) = (peek::<u32>(ins), peek::<u32>(ins + 4));
        if !matches!((bank, op), (3, 0) | (3, 1) | (1003, 1) | (1003, 2)) {
            continue;
        }
        let (len, off) = (peek::<u64>(ins + 8) as usize, peek::<i64>(ins + 0x10));
        let shown = len.min(12);
        let at = args.wrapping_add(off as usize);
        if off < 0 || shown < 8 || !readable(at, shown) {
            continue;
        }
        let list: Vec<u32> = (0..shown / 4).map(|k| peek::<u32>(at + k * 4)).collect();
        if let Some(test) = flag_test_of(bank, op, &list)
            && !out.contains(&test)
        {
            out.push(test);
            if out.len() >= FLAG_TESTS_MAX {
                break;
            }
        }
    }
    Some(out)
}

/// Keep an enable for the presence diff, and (on a guest, for an event that hides something: the diff names only what
/// this game hides) its event's flag tests once per event id.
fn keep_enable(event: usize, id: u32, block: u32, thing: Thing, args: &[u32]) {
    let (Some(&entity), Some(&state)) = (args.first(), args.get(1)) else { return };
    let load = crate::world_load::seq();
    if GEN_LOAD.swap(load, Ordering::Relaxed) != load {
        new_generation(&format!("load L{load}"));
    }
    let generation = GEN.load(Ordering::Relaxed);
    let on = state & 0xff != 0;
    if let Ok(mut e) = ENABLES.try_lock() {
        e.get_or_insert_with(Enables::default).note(generation, load, (thing, entity), (on, id, block));
    }
    if on || crate::flag_sync::this_world_type() == 0 {
        return;
    }
    let known = EVENT_FLAGS.lock().ok().is_none_or(|m| m.as_ref().is_some_and(|m| m.contains_key(&id) || m.len() >= EVENT_FLAGS_MAX));
    if known {
        return;
    }
    let Ok(tests) = read_flag_tests(event) else { return };
    if let Ok(mut m) = EVENT_FLAGS.lock() {
        m.get_or_insert_with(HashMap::new).insert(id, tests);
    }
}

/// Whether an instruction is watched (pure): 2005 index 1, 2, 3 (asset destroy, restore, enable state), 5, 6, 14
/// (ObjAct states); 2006 index 1-6 (asset effects); 2012 index 1 (map part); 2004 index 5 (character enable, live
/// switch `presence_diff`).
fn watched(bank: u32, index: u32) -> bool {
    match bank {
        2004 => index == 5,
        2005 => matches!(index, 1 | 2 | 3 | 5 | 6 | 14),
        2006 => (1..=6).contains(&index),
        2012 => index == 1,
        _ => false,
    }
}

/// The instruction's argument address (pure): `[event+0xD8]` when set; else `data + [data+0x78] + offset`, none with
/// no data or `[data+0x78]` = -1 (the 2006 handler's own choice and its resolver).
fn args_address(d8: usize, data: usize, data78: u64, offset: u64) -> Option<usize> {
    if d8 != 0 {
        return Some(d8);
    }
    if data == 0 || data78 == u64::MAX {
        return None;
    }
    Some(data.wrapping_add(data78 as usize).wrapping_add(offset as usize))
}

/// Little-endian u32 words of argument bytes (pure; a short tail is dropped).
fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

/// `a0,a1,...` (pure).
fn args_text(words: &[u32]) -> String {
    words.iter().map(|w| w.to_string()).collect::<Vec<_>>().join(",")
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of a bank handler `(table, _, event, _)`, four register arguments, result in al.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn handler_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // The gate stays open for one call past the cap, so the cap line can be written (crate::door_watch::take_line).
    let lines = crate::solo_rules::live_draw_watch() && crate::door_watch::cap_open(&LOGS, DRAW_LOG_MAX);
    // presence_diff keeps the asset enables (2005[3]) whatever the line cap, in a session.
    let keep = keeping();
    if lines || keep {
        let _ = catch_unwind(AssertUnwindSafe(|| note(r.r8 as usize, lines, keep)));
    }
    call_original(r, ori) as usize
}

/// docs/plans/2026-12-09b/02 (PORT item 171), R a (static, read-only): the bank 2004 handler answers al = 1 when it ran
/// an instruction (0 for an unknown index); its index 12 (SetCharacterImmortality: entity u32 at +0, enabled byte at
/// +4) calls the setter and then the handler's common tail (bookkeeping only), so a skipped 12 answers 1 without the
/// original and the event advances as after a run.
const HANDLER_DONE: usize = 1;

/// The running instruction, if it is a 2004[12] in a session with switch `scripted_loss_host_dies` on: (event id,
/// entity, enabled). Reads through `door_watch::readable_always` only after the cheap checks (game thread).
fn immortality_args(event: usize) -> Option<(u32, u32, u8)> {
    if !crate::solo_rules::live_scripted_loss_host_dies() || !crate::world_mirror::in_session() {
        return None;
    }
    let (id, _) = crate::door_watch::event_of(event)?;
    // Only in the Chapel (the memory checks below are OS calls; elsewhere no 2004 instruction pays them).
    if !crate::boss_rules::scripted_loss_map_now() {
        return None;
    }
    let readable = |addr: usize, len: usize| crate::door_watch::readable_always(addr, len);
    let (ins, bank, index) = current_instruction(event, readable)?;
    if bank != unseamless_core::wipe::IMMORTALITY_BANK || index != unseamless_core::wipe::IMMORTALITY_INDEX {
        return None;
    }
    let list = instruction_args(event, ins, 2, readable)?;
    Some((id, list.first().copied()?, list.get(1).map_or(0, |w| *w as u8)))
}

/// The bank 2004 handler (live switch `presence_diff` only, in a session; else the original alone): its index 5 lines
/// and enables; and (spec 2026-12-09b/02) the Chapel's immortality on the host skipped.
fn chr_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let skip = catch_unwind(AssertUnwindSafe(|| {
        immortality_args(r.r8 as usize).is_some_and(|(id, entity, enabled)| crate::boss_rules::immortality_instruction(id, entity, enabled))
    }))
    .unwrap_or(false);
    if skip {
        return HANDLER_DONE;
    }
    if keeping() {
        let lines = crate::door_watch::cap_open(&LOGS, DRAW_LOG_MAX);
        let _ = catch_unwind(AssertUnwindSafe(|| note(r.r8 as usize, lines, true)));
    }
    call_original(r, ori) as usize
}

/// The bank 2000 handler (spec 2026-12-09b/11 decision 2): a 2000[0] of common event 0 that B skips answers
/// [`HANDLER_DONE`] without the original; everything else runs the original. The cheap check (one atomic) comes first.
fn init_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let skip = catch_unwind(AssertUnwindSafe(|| crate::solo_rules::story_init_skip(r.r8 as usize))).unwrap_or(false);
    if skip {
        return HANDLER_DONE;
    }
    call_original(r, ori) as usize
}

/// Whether the bank 2000 handler is hooked (solo_rules' B answer needs it).
pub(crate) fn inits_hooked() -> bool {
    INIT_HOOKED.load(Ordering::Relaxed)
}

/// The running instruction of an event (`CSEmkEventIns`): its address, bank and index; None when the event's block,
/// data holder or instruction cannot be read (`readable`: the memory check, budgeted for this probe's own lines).
fn current_instruction(event: usize, readable: impl Fn(usize, usize) -> bool) -> Option<(usize, u32, u32)> {
    if !readable(event + 0x7c, 4) || !readable(event + 0xc8, 0x18) {
        return None;
    }
    let ins = peek::<usize>(event + 0xd0);
    if !readable(ins, 0x18) {
        return None;
    }
    Some((ins, peek::<u32>(ins), peek::<u32>(ins + 4)))
}

/// The running instruction's argument words (at most `max_words`), resolved as the handler resolves them
/// ([`args_address`]); None when there is no argument address (`readable` as for [`current_instruction`]).
fn instruction_args(event: usize, ins: usize, max_words: usize, readable: impl Fn(usize, usize) -> bool) -> Option<Vec<u32>> {
    let (length, offset) = (peek::<u64>(ins + 8), peek::<u64>(ins + 0x10));
    let d8 = peek::<usize>(event + 0xd8);
    let (data, data78) = if d8 == 0 {
        let holder = peek::<usize>(event + 0xc8);
        let data = if readable(holder + 8, 8) { peek::<usize>(holder + 8) } else { 0 };
        let data78 = if data != 0 && readable(data + 0x78, 8) { peek::<u64>(data + 0x78) } else { u64::MAX };
        (data, data78)
    } else {
        (0, 0)
    };
    let at = args_address(d8, data, data78, offset)?;
    let shown = (length as usize).min(max_words * 4);
    let bytes: Vec<u8> = if shown > 0 && readable(at, shown) { (0..shown).map(|k| peek::<u8>(at + k)).collect() } else { Vec::new() };
    Some(words(&bytes))
}

/// The event's running instruction (bank, index) and its first `max_words` argument words, through the same reader as
/// this probe's lines (sign_watch.rs: the 2003[25] sign placement's arguments). `event` must be a checked event
/// (`door_watch::event_of`). Cross review of build 22: its memory checks are `door_watch::readable_always` (outside
/// `os_check_budget`): its one caller is sign_watch's placed line, written once per NPC and load after its slot is
/// taken, so a refused check would lose the event's words for that load (spec 13 did the same for `dump_event`).
pub(crate) fn script_args(event: usize, max_words: usize) -> Option<(u32, u32, Vec<u32>)> {
    let readable = |addr: usize, len: usize| crate::door_watch::readable_always(addr, len);
    let (ins, bank, index) = current_instruction(event, readable)?;
    Some((bank, index, instruction_args(event, ins, max_words, readable)?))
}

/// Read the running instruction before the handler runs it, and log it once per generation (`lines`); keep the
/// character and asset enables (`keep`, live switch `presence_diff`).
fn note(event: usize, lines: bool, keep: bool) {
    let Some((id, slot)) = crate::door_watch::event_of(event) else { return };
    // This probe's own lines stay under `os_check_budget`: a refused check skips the call (no key is kept), and the
    // next call of the instruction tries again. With the lines closed (presence_diff's keep alone), the keep path's
    // page answers ([`keep_readable`]). Spec 2026-12-08/10 (live switch `mirror_cheap_reads`; build 24's guest: 1428
    // checks from here): the lines use the keep path's page answers too (a page checked once is not asked again for
    // 10 s in its load and generation; the events' scripts are not the flag heap, PORT item 152).
    let readable: fn(usize, usize) -> bool = if lines && !crate::solo_rules::live_mirror_cheap_reads() {
        |addr, len| crate::door_watch::readable(addr, len)
    } else {
        |addr, len| keep_readable(addr, len) == Some(true)
    };
    let Some((ins, bank, index)) = current_instruction(event, readable) else { return };
    if !watched(bank, index) {
        return;
    }
    let block = peek::<u32>(event + 0x7c);
    let Some(list) = instruction_args(event, ins, ARG_WORDS, readable) else { return };
    if keep && let Some(thing) = enable_thing(bank, index) {
        keep_enable(event, id, block, thing, &list);
    }
    // 2004[5] is presence_diff's alone: its line below; draw_watch's own lines are the other banks.
    if !lines || (bank == 2004 && !keep) || (bank != 2004 && !crate::solo_rules::live_draw_watch()) {
        return;
    }
    let mut arr = [0u32; ARG_WORDS];
    arr[..list.len()].copy_from_slice(&list);
    // A load since the last generation starts a new one.
    let load = crate::world_load::seq();
    if GEN_LOAD.swap(load, Ordering::Relaxed) != load {
        new_generation(&format!("load L{load}"));
        if let Ok(mut at) = GEN_LOAD_AT.try_lock() {
            *at = Some((load, std::time::Instant::now()));
        }
    }
    let generation = GEN.load(Ordering::Relaxed);
    let key: DrawKey = (bank, index, id, slot, block, list.len() as u8, arr);
    let first = {
        let Ok(mut drawn) = DRAWN.try_lock() else { return };
        drawn.get_or_insert_with(Drawn::default).first_time(generation, key)
    };
    if !first {
        return;
    }
    if !crate::door_watch::take_line(&LOGS, DRAW_LOG_MAX, "draw_watch: log") {
        return;
    }
    if bank == 2004 {
        let state = if list.get(1).is_some_and(|s| s & 0xff != 0) { "on" } else { "off" };
        log::info!("draw_watch: L{load} g{generation} 2004[5] event {id} slot {slot} chr {} -> {state}", list.first().copied().unwrap_or(0));
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let game_man = peek::<usize>(base + DRAW_GAME_MAN_OFFSET);
    let world_type = if crate::door_watch::readable(game_man + 0xbca, 1) { peek::<u8>(game_man + 0xbca).to_string() } else { "?".to_string() };
    let lobby = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let chr_type = crate::door_watch::own_chr_type().map_or_else(|| "?".to_string(), |t| t.to_string());
    log::info!(
        "draw_watch: L{load} g{generation} {bank}[{index}] event {id} slot {slot} block {block:#x} args {} (world type {world_type}, lobby {lobby:?}, own chr type {chr_type})",
        args_text(&list)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_come_from_d8_else_the_resolved_data() {
        assert_eq!(args_address(0x5000, 0x9000, 0x40, 0x10), Some(0x5000));
        assert_eq!(args_address(0, 0x9000, 0x40, 0x10), Some(0x9050));
        assert_eq!(args_address(0, 0x9000, u64::MAX, 0x10), None);
        assert_eq!(args_address(0, 0, 0x40, 0x10), None);
    }

    #[test]
    fn only_the_drawing_and_objact_instructions_are_watched() {
        assert!(watched(2005, 3));
        assert!(watched(2005, 6));
        assert!(watched(2005, 1) && watched(2005, 2) && watched(2005, 5) && watched(2005, 14));
        assert!(watched(2006, 4));
        assert!(watched(2006, 1) && watched(2006, 6));
        assert!(watched(2012, 1));
        assert!(watched(2004, 5));
        assert!(!watched(2004, 4) && !watched(2004, 6));
        assert!(!watched(2005, 4));
        assert!(!watched(2003, 66));
        assert!(!watched(2006, 0) && !watched(2006, 7));
        assert!(!watched(2012, 2));
    }

    /// docs/plans/2026-12-07c/08-world-mirror-npcs.md: 2004[5] enables a character, 2005[3] an asset; the flag tests of
    /// an enabling event come from 3[0], 3[1], 1003[1] and 1003[2] (Stormveil's 10003700: 3265-3268 and 10009514).
    #[test]
    fn enables_and_flag_tests_are_read_from_their_instructions() {
        assert_eq!(enable_thing(2004, 5), Some(Thing::Chr));
        assert_eq!(enable_thing(2005, 3), Some(Thing::Asset));
        assert_eq!(enable_thing(2005, 1), None);
        assert_eq!(enable_thing(2004, 4), None);
        assert_eq!(flag_test_of(3, 1, &[0x0001_0001, 3265, 3268]), Some((3265, 3268)));
        assert_eq!(flag_test_of(3, 0, &[0x0001_0001, 10_009_514]), Some((10_009_514, 10_009_514)));
        assert_eq!(flag_test_of(1003, 2, &[0x0001_0000, 10_009_350]), Some((10_009_350, 10_009_350)));
        assert_eq!(flag_test_of(1003, 1, &[1, 0]), None, "a parameter slot");
        assert_eq!(flag_test_of(3, 1, &[1, 3268, 3265]), None);
        assert_eq!(flag_test_of(3, 0, &[1]), None);
        assert_eq!(flag_test_of(2003, 66, &[1, 3269]), None);
    }

    /// The keep path's page answers cover every page a check spans.
    #[test]
    fn a_check_covers_its_pages() {
        assert_eq!(pages_of(0x1_0000, 0x10), Some((0x10, 0x10)));
        assert_eq!(pages_of(0x1_0ff8, 0x10), Some((0x10, 0x11)));
        assert_eq!(pages_of(0x1_1000, 0x1000), Some((0x11, 0x11)));
        assert_eq!(pages_of(0x1_1000, 0), Some((0x11, 0x11)));
        assert_eq!(pages_of(usize::MAX, 2), None);
    }

    /// The enables of one generation and load: the last state each; a new generation or load starts again.
    #[test]
    fn enables_keep_the_last_state_of_a_generation() {
        let mut e = Enables::default();
        e.note(3, 7, (Thing::Chr, 10_000_700), (false, 10_003_700, 0x0A00_0000));
        e.note(3, 7, (Thing::Chr, 10_000_700), (true, 10_003_700, 0x0A00_0000));
        e.note(3, 7, (Thing::Asset, 10_001_700), (false, 10_003_700, 0x0A00_0000));
        assert_eq!(e.last.get(&(Thing::Chr, 10_000_700)), Some(&(true, 10_003_700, 0x0A00_0000)));
        assert_eq!(e.last.len(), 2);
        e.note(4, 7, (Thing::Asset, 10_001_700), (true, 10_003_700, 0x0A00_0000));
        assert_eq!(e.last.len(), 1);
        e.note(4, 8, (Thing::Chr, 1), (true, 2, 3));
        assert_eq!(e.last.len(), 1);
        assert!(e.last.contains_key(&(Thing::Chr, 1)));
    }

    #[test]
    fn a_new_generation_allows_a_key_again() {
        let mut drawn = Drawn::default();
        let key: DrawKey = (2005, 3, 18000050, 0, 0x1200_0000, 2, [18001542, 1, 0, 0]);
        assert!(drawn.first_time(1, key));
        assert!(!drawn.first_time(1, key));
        let other: DrawKey = (2005, 3, 18000050, 0, 0x1200_0000, 2, [18001542, 0, 0, 0]);
        assert!(drawn.first_time(1, other));
        assert!(drawn.first_time(2, key));
        assert!(!drawn.first_time(2, key));
    }

    #[test]
    fn the_2006_4_argument_bytes_format_to_their_u32_values() {
        let bytes = [0x66, 0x06, 0x12, 0x01, 0x65, 0x00, 0x00, 0x00, 0x9a, 0x4c, 0x0c, 0x00];
        let list = words(&bytes);
        assert_eq!(list, [0x0112_0666, 0x65, 0x000c_4c9a]);
        assert_eq!(args_text(&list), "17958502,101,806042");
        // A short tail is dropped, no bytes print nothing.
        assert_eq!(words(&[1, 0, 0, 0, 9]), [1]);
        assert_eq!(args_text(&words(&[])), "");
    }
}
