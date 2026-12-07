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

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::Registers;

const DRAW_2005_OFFSET: usize = 0x1_4057_2360 - 0x1_4000_0000;
const DRAW_2005_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D];
const DRAW_2006_OFFSET: usize = 0x1_4057_4f80 - 0x1_4000_0000;
const DRAW_2006_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x30, 0x49];
const DRAW_2012_OFFSET: usize = 0x1_4057_1510 - 0x1_4000_0000;
const DRAW_2012_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x74, 0x24, 0x20, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x49, 0x8B, 0x80, 0xD0, 0x00, 0x00];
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

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects or ranges checked by `door_watch::readable`.
    unsafe { (addr as *const T).read_volatile() }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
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

/// Whether an instruction is watched (pure): 2005 index 1, 2, 3 (asset destroy, restore, enable state), 5, 6, 14
/// (ObjAct states); 2006 index 1-6 (asset effects); 2012 index 1 (map part).
fn watched(bank: u32, index: u32) -> bool {
    match bank {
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
    if crate::solo_rules::live_draw_watch() && crate::door_watch::cap_open(&LOGS, DRAW_LOG_MAX) {
        let _ = catch_unwind(AssertUnwindSafe(|| note(r.r8 as usize)));
    }
    call_original(r, ori) as usize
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

/// Read the running instruction before the handler runs it, and log it once per generation.
fn note(event: usize) {
    let Some((id, slot)) = crate::door_watch::event_of(event) else { return };
    // This probe's own lines stay under `os_check_budget`: a refused check skips the call (no key is kept), and the
    // next call of the instruction tries again.
    let readable = |addr: usize, len: usize| crate::door_watch::readable(addr, len);
    let Some((ins, bank, index)) = current_instruction(event, readable) else { return };
    if !watched(bank, index) {
        return;
    }
    let block = peek::<u32>(event + 0x7c);
    let Some(list) = instruction_args(event, ins, ARG_WORDS, readable) else { return };
    let mut arr = [0u32; ARG_WORDS];
    arr[..list.len()].copy_from_slice(&list);
    // A load since the last generation starts a new one.
    let load = crate::world_load::seq();
    if GEN_LOAD.swap(load, Ordering::Relaxed) != load {
        new_generation(&format!("load L{load}"));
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
        assert!(!watched(2005, 4));
        assert!(!watched(2003, 66));
        assert!(!watched(2006, 0) && !watched(2006, 7));
        assert!(!watched(2012, 2));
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
