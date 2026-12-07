//! Fork (2026-12-06, docs/plans/2026-12-06/09-summon-signs-probe.md): which NPC summon signs ("golden signs") each game
//! places, and every summon from a sign with its caller and party count. Log only; nothing here changes the game.
//! Owner (test 7): "The guest is unable to see the golden summon signs."
//!
//! Why the guest sees none (static and live, PORT item 115): the game's own map scripts place the NPC signs with
//! PlaceNPCSummonSign (2003[25]) only in the player's own world (90005780 waits on a "world type 0" condition, 90005790
//! ends at once on a visitor); a session guest is a visitor. Build 23 lets the guest see and touch the host's signs
//! (the host's game then summons); this probe gives the facts it needs.
//!
//! Static analysis of 2.7.2.0 (read-only):
//! - The 2003[25] handler (in the bank 2003 handler `0x14056CF80`, which keeps the running event in rsi) calls
//!   `0x14060BA50(sign ctrl = [CSEventManImp+0x60], type, &NPC entity, &region, summon flag, block, dismiss flag,
//!   byte)` at `0x14056E380`: four register and four stack arguments (entry +0x28 summon flag, +0x30 block, +0x38
//!   dismiss flag, +0x40 the byte); it is the function's only direct caller. With a sign manager at the ctrl's +0x48 it
//!   passes everything on to the manager's add (`0x1406FACA0` -> `0x1406FD3A0`, which stores the NPC entity at the
//!   sign's +0x234, the flags at +0x238 / +0x23C and the type at +0x2E). The manager's sign map size is at +0x18 (the
//!   SDK's SosSignMan layout: inferred, not read in the code).
//! - The summon from a sign `0x1406F8DB0(sign manager, sign)`: a null sign returns at once (`test rdx,rdx; je`, a
//!   relative jump, so the hook sits after it at `0x1406F8DB9`, where the stack is still the entry's); the party count
//!   PartyMemberInfo +0x1C (`[GameMan+0xD90]`, the getter `0x14067B5D0`) against the session limit
//!   `[CSSessionManager+0x170]`; a sign already asked for in the manager's list at +0x60; an NPC sign (+0x234 non-zero)
//!   is summoned through `0x1406FE9D0`, the character lookup and the party add. No multiplayer test of its own. Callers:
//!   the touch (return `0x1405B20C1`) and the add-time path in `0x1406FEDB0` (returns `0x1406FEF5E`, `0x1406FEFCC`).
//!
//! Live switch `sign_watch` (on): off at start, nothing is hooked; switched off later, the hooks only call the original.
//! At most [`LOG_MAX`] lines a session, flag_sync's sign flag edges included (one cap line).
//!
//! The reads (no OS question on the game thread where it can be avoided: `door_watch::readable` asks the OS, 6 to 17 ms
//! a question in this game, for a region not seen in the last second). Read directly, with no memory check: the fields
//! the game's own code reads in the same call, by the landmarks checked at install (the add's ctrl +0x48 and its sign
//! manager, which the add then uses; the summon's GameMan -> PartyMemberInfo +0x1C, the session limit, the asked list
//! below the limit, the sign of a touch or of the add-time path, which those callers just looked up or added), the add's
//! NPC entity and region when they are the 2003[25] handler's own stack locals ([`handler_locals`]), and GameMan's world
//! type (the singleton, read the same way by flag_sync and grace_watch). Still checked by `readable`: a summon from an
//! unknown caller. An add's entity and region from another caller are checked by `readable_now`: a check that
//! `os_check_budget` refused puts the placed line off to the next add, its slot not taken ([`add_ids`]). The event and
//! script words of a placed line (after its line is granted: at most once per NPC and load, on the game that places the
//! sign) are checked by `readable_always`, outside the budget (cross review of build 22: a refusal there lost them for
//! the load).

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::Registers;

/// `0x14060BA50`, the 2003[25] sign add of the event sign ctrl (hooked; 20 bytes moved, no relative operand). The guard
/// runs on to the ctrl's sign manager test `cmp qword [rcx+0x48], 0`.
const SIGN_ADD_OFFSET: usize = 0x1_4060_ba50 - 0x1_4000_0000;
const SIGN_ADD_PROLOGUE: [u8; 42] = [
    0x88, 0x54, 0x24, 0x10, 0x4C, 0x8B, 0xDC, 0x57, 0x48, 0x83, 0xEC, 0x60, 0x49, 0xC7, 0x43, 0xE0, 0xFE, 0xFF, 0xFF, 0xFF,
    0x49, 0x89, 0x5B, 0x18, 0x49, 0x89, 0x73, 0x20, 0x49, 0x8B, 0xF9, 0x49, 0x8B, 0xF0, 0x48, 0x8B, 0xD9, 0x48, 0x83, 0x79,
    0x48, 0x00,
];
/// The add's stack arguments the hook forwards (summon flag, block, dismiss flag, byte).
pub(crate) const ADD_STACK_SLOTS: usize = 4;
/// Landmark: the 2003[25] handler's argument stores and its call of the add (`0x14056E350`..`0x14056E384`).
const SIGN_ADD_CALL_OFFSET: usize = 0x1_4056_e350 - 0x1_4000_0000;
const SIGN_ADD_CALL_PROLOGUE: [u8; 53] = [
    0x44, 0x38, 0x74, 0x24, 0x78, 0x0F, 0x95, 0xC0, 0x88, 0x44, 0x24, 0x38, 0x44, 0x89, 0x6C, 0x24, 0x30, 0x8B, 0x44, 0x24,
    0x68, 0x89, 0x44, 0x24, 0x28, 0x44, 0x89, 0x64, 0x24, 0x20, 0x4C, 0x8D, 0x4C, 0x24, 0x60, 0x4C, 0x8D, 0x44, 0x24, 0x7C,
    0x41, 0x0F, 0xB6, 0xD7, 0x48, 0x8B, 0x49, 0x60, 0xE8, 0xCB, 0xD6, 0x09, 0x00,
];
/// Landmark: the bank 2003 handler keeps the running event in rsi (`mov rsi, r8` at `0x14056CFC3`).
const SIGN_HANDLER_EVENT_OFFSET: usize = 0x1_4056_cfc3 - 0x1_4000_0000;
const SIGN_HANDLER_EVENT_PROLOGUE: [u8; 3] = [0x49, 0x8B, 0xF0];
/// The add's return address in the 2003[25] handler (rva): there rsi is the running event.
const RET_ADD_FROM_SCRIPT: usize = 0x56_E385;
/// Where the 2003[25] handler's `lea r8, [rsp+0x7C]` (&NPC entity) and `lea r9, [rsp+0x60]` (&region) point, counted
/// from the add's entry rsp (the call pushed 8 bytes): the handler's own live stack frame (`SIGN_ADD_CALL_PROLOGUE`).
const HANDLER_ENTITY_AT: u64 = 8 + 0x7C;
const HANDLER_REGION_AT: u64 = 8 + 0x60;

/// Landmark: the summon's entry, its null-sign return (`test rdx,rdx; je`: relative, not hooked).
const SIGN_SUMMON_ENTRY_OFFSET: usize = 0x1_406f_8db0 - 0x1_4000_0000;
const SIGN_SUMMON_ENTRY_PROLOGUE: [u8; 9] = [0x48, 0x85, 0xD2, 0x0F, 0x84, 0x22, 0x02, 0x00, 0x00];
/// `0x1406F8DB9`, the summon after its null test (hooked; 15 bytes moved, no relative operand; the stack is the entry's).
/// The guard runs on to the party read's call.
const SIGN_SUMMON_OFFSET: usize = 0x1_406f_8db9 - 0x1_4000_0000;
const SIGN_SUMMON_PROLOGUE: [u8; 26] = [
    0x48, 0x89, 0x5C, 0x24, 0x20, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0x6C, 0x24, 0x30, 0x48, 0x8B, 0xDA, 0x48, 0x89,
    0x74, 0x24, 0x40, 0x48, 0x8B, 0xF9,
];
/// Landmark: the summon's party read (the PartyMemberInfo getter, CSSessionManager, `mov esi, [rax+0x1C]`).
const SIGN_PARTY_READ_OFFSET: usize = 0x1_406f_8dd3 - 0x1_4000_0000;
const SIGN_PARTY_READ_PROLOGUE: [u8; 18] = [0xE8, 0xF8, 0x27, 0xF8, 0xFF, 0x4C, 0x8B, 0x15, 0x81, 0x87, 0x68, 0x03, 0x48, 0x8B, 0xE8, 0x8B, 0x70, 0x1C];
/// Landmark: the summon's tests: the limit `[r10+0x170]`, the asked list `[rdi+0x60]` (sign id at the entry's +0x10
/// pointer), the NPC test `[rbx+0x234]` and the type byte `[rbx+0x2E]`.
const SIGN_SUMMON_TESTS_OFFSET: usize = 0x1_406f_8e18 - 0x1_4000_0000;
const SIGN_SUMMON_TESTS_PROLOGUE: [u8; 64] = [
    0x41, 0x3B, 0xB2, 0x70, 0x01, 0x00, 0x00, 0x0F, 0x8D, 0xA2, 0x01, 0x00, 0x00, 0x4C, 0x8B, 0x47, 0x60, 0x8B, 0x13, 0x49,
    0x8B, 0x00, 0x49, 0x3B, 0xC0, 0x74, 0x14, 0x48, 0x8B, 0x48, 0x10, 0x39, 0x11, 0x0F, 0x84, 0x88, 0x01, 0x00, 0x00, 0x48,
    0x8B, 0x00, 0x49, 0x3B, 0xC0, 0x75, 0xEC, 0x83, 0xBB, 0x34, 0x02, 0x00, 0x00, 0x00, 0x0F, 0x85, 0x89, 0x00, 0x00, 0x00,
    0x0F, 0xB6, 0x53, 0x2E,
];
/// Landmark: the PartyMemberInfo getter `0x14067B5D0` (`[GameMan] -> +0xD90`).
const SIGN_PMI_GETTER_OFFSET: usize = 0x1_4067_b5d0 - 0x1_4000_0000;
const SIGN_PMI_GETTER_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x05, 0xD1, 0x53, 0x6F, 0x03, 0x48, 0x8B, 0x80, 0x90, 0x0D, 0x00, 0x00, 0xC3];
/// Landmarks: the summon's three direct calls (the touch, the add-time path twice).
const SIGN_TOUCH_CALL_OFFSET: usize = 0x1_405b_20bc - 0x1_4000_0000;
const SIGN_TOUCH_CALL_PROLOGUE: [u8; 5] = [0xE8, 0xEF, 0x6C, 0x14, 0x00];
const SIGN_AT_ADD_CALL_A_OFFSET: usize = 0x1_406f_ef59 - 0x1_4000_0000;
const SIGN_AT_ADD_CALL_A_PROLOGUE: [u8; 5] = [0xE8, 0x52, 0x9E, 0xFF, 0xFF];
const SIGN_AT_ADD_CALL_B_OFFSET: usize = 0x1_406f_efc7 - 0x1_4000_0000;
const SIGN_AT_ADD_CALL_B_PROLOGUE: [u8; 5] = [0xE8, 0xE4, 0x9D, 0xFF, 0xFF];
/// The summon's return addresses (rva): the touch, and the add-time path in `0x1406FEDB0`.
const RET_TOUCH: usize = 0x5B_20C1;
const RET_AT_ADD: [usize; 2] = [0x6F_EF5E, 0x6F_EFCC];

/// `GameMan` (PartyMemberInfo at +0xD90) and `CSSessionManager` (the session player limit at +0x170).
const SIGN_GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const SIGN_SESSION_MAN_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;

/// The sign ctrl's sign manager; the manager's sign count (map size), its asked list's head; a sign's id, type, NPC
/// entity, summon and dismiss flags.
const CTRL_MAN: usize = 0x48;
const MAN_SIGN_COUNT: usize = 0x18;
const MAN_ASKED: usize = 0x60;
const SIGN_TYPE: usize = 0x2E;
const SIGN_NPC: usize = 0x234;
const SIGN_SUMMON_FLAG: usize = 0x238;
const SIGN_DISMISS_FLAG: usize = 0x23C;
/// Nodes of the asked list walked at most.
const ASKED_WALK_MAX: usize = 64;
/// The 2003[25] argument words read through draw_watch's reader (type, NPC, region, summon flag, dismiss flag, byte).
const SCRIPT_ARG_WORDS: usize = 6;

/// Lines a session in all (the placed and summon lines and flag_sync's sign flag edges).
pub(crate) const LOG_MAX: u32 = 100;
/// Placements remembered per load (the once-per-(entity, load) rule).
const PLACED_MAX: usize = 256;

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
static PLACED: Mutex<Option<Placed>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass addresses checked by `door_watch::readable`, or the hooked call's own entry stack.
    unsafe { (addr as *const T).read_volatile() }
}

/// A readable value at `addr`, else None.
fn read<T: Copy + Default>(addr: usize) -> Option<T> {
    crate::door_watch::readable(addr, std::mem::size_of::<T>()).then(|| peek::<T>(addr))
}

/// A value at `addr`: read directly when `trusted` (a field the game's own code reads in the same call; see the module
/// note), else only when `door_watch::readable` says so. None below 0x10000 (a null object).
fn get<T: Copy + Default>(trusted: bool, addr: usize) -> Option<T> {
    if addr < 0x10000 {
        None
    } else if trusted {
        Some(peek::<T>(addr))
    } else {
        read::<T>(addr)
    }
}

/// The add's NPC entity (r8) and region (r9) as [`get`] reads them (pure apart from `ask` / `value`): directly when
/// they are the handler's own locals, else after `ask` (`door_watch::readable_now`). None: `os_check_budget` refused a
/// check (cross review of build 22); the caller then puts the placed line off to the next add without taking its
/// once-per-NPC slot, instead of writing it, or keying it, with a `?` the budget made.
fn add_ids(
    local: bool,
    (r8, r9): (usize, usize),
    ask: impl Fn(usize, usize) -> Option<bool>,
    value: impl Fn(usize) -> u32,
) -> Option<(Option<u32>, Option<u32>)> {
    let one = |addr: usize| -> Option<Option<u32>> {
        if addr < 0x10000 {
            Some(None)
        } else if local {
            Some(Some(value(addr)))
        } else {
            Some(ask(addr, 4)?.then(|| value(addr)))
        }
    };
    Some((one(r8)?, one(r9)?))
}

/// Whether the add's r8 / r9 are the 2003[25] handler's own stack locals (pure): then they are read directly.
fn handler_locals(rsp: u64, r8: u64, r9: u64) -> bool {
    r8 == rsp.wrapping_add(HANDLER_ENTITY_AT) && r9 == rsp.wrapping_add(HANDLER_REGION_AT)
}

/// One line of this probe (or a sign flag edge of flag_sync): true to write it (at most [`LOG_MAX`] a session).
pub(crate) fn take_line() -> bool {
    crate::door_watch::take_line(&LOGS, LOG_MAX, "sign_watch: log")
}

/// Whether the switch is on and the cap still open (one load each; the hot paths ask this first).
fn watching() -> bool {
    crate::solo_rules::live_sign_watch() && crate::door_watch::cap_open(&LOGS, LOG_MAX)
}

/// Who called the summon (pure, by return rva).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Caller {
    Touch,
    AtAdd,
    Other,
}

fn caller_of(ret_rva: usize) -> Caller {
    if ret_rva == RET_TOUCH {
        Caller::Touch
    } else if RET_AT_ADD.contains(&ret_rva) {
        Caller::AtAdd
    } else {
        Caller::Other
    }
}

fn caller_text(caller: Caller) -> &'static str {
    match caller {
        Caller::Touch => "touch",
        Caller::AtAdd => "at the add",
        Caller::Other => "other",
    }
}

/// Whether the summon's reads skip the memory check (pure): the touch and the add-time path pass a sign they just
/// looked up or added, and the summon reads the same objects at once; an unknown caller is checked.
fn reads_trusted(caller: Caller) -> bool {
    caller != Caller::Other
}

/// Whether the asked list is read (pure): the game walks it only below the party limit (signed compare, as the game's
/// `jge`).
fn walks_asked(party: Option<u32>, limit: Option<u32>) -> bool {
    matches!((party, limit), (Some(p), Some(l)) if (p as i32) < (l as i32))
}

/// The placements logged in the current load: (load, NPC entity) once each (pure).
#[derive(Default)]
struct Placed {
    load: u32,
    entities: HashSet<u32>,
}

impl Placed {
    /// Whether NPC `entity` is new in load `load`; a new load forgets the old ones; a full set takes nothing more.
    fn first_time(&mut self, load: u32, entity: u32) -> bool {
        if load != self.load {
            self.load = load;
            self.entities.clear();
        }
        if self.entities.len() >= PLACED_MAX && !self.entities.contains(&entity) {
            return false;
        }
        self.entities.insert(entity)
    }
}

/// `n` or `?` (pure).
fn opt_text<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "?".to_string(), |v| v.to_string())
}

/// What the summon was going to do, from the reads before it ran (pure; the game's own order: party first, then the
/// asked list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    PartyFull,
    AlreadyAsked,
    Summons,
    Unknown,
}

fn verdict(party: Option<u32>, limit: Option<u32>, asked: Option<bool>) -> Verdict {
    match (party, limit) {
        (Some(p), Some(l)) if p as i32 >= l as i32 => Verdict::PartyFull,
        (Some(_), Some(_)) => match asked {
            Some(true) => Verdict::AlreadyAsked,
            Some(false) => Verdict::Summons,
            None => Verdict::Unknown,
        },
        _ => Verdict::Unknown,
    }
}

fn verdict_text(v: Verdict, npc: bool) -> &'static str {
    match (v, npc) {
        (Verdict::PartyFull, _) => "party full, nothing summoned",
        (Verdict::AlreadyAsked, _) => "already asked for, nothing summoned",
        (Verdict::Summons, true) => "the NPC is summoned",
        (Verdict::Summons, false) => "a player summon is asked (if the session allows it)",
        (Verdict::Unknown, _) => "unknown (a read failed)",
    }
}

/// The placed line (pure).
fn placed_line(
    load: u32,
    event: Option<(u32, u16)>,
    args: &PlacedArgs,
    signs: (Option<u64>, Option<u64>),
    caller_rva: usize,
    raw: Option<&[u32]>,
    world: &str,
) -> String {
    let ev = event.map_or_else(|| "?".to_string(), |(id, _)| id.to_string());
    let slot = event.map_or_else(|| "?".to_string(), |(_, slot)| slot.to_string());
    let raw = raw.map_or_else(|| "?".to_string(), |w| w.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","));
    format!(
        "sign_watch: L{load} event {ev} placed an NPC sign — type {}, NPC {}, region {}, summon flag {}, dismiss flag {}, byte {}; signs {} -> {} (slot {slot}, block {:#x}, caller rva {caller_rva:#x}, script args {raw}, {world})",
        args.sign_type,
        opt_text(args.npc),
        opt_text(args.region),
        args.summon_flag,
        args.dismiss_flag,
        args.byte,
        opt_text(signs.0),
        opt_text(signs.1),
        args.block,
    )
}

/// The add's arguments as the 2003[25] handler passed them.
struct PlacedArgs {
    sign_type: u8,
    npc: Option<u32>,
    region: Option<u32>,
    summon_flag: u32,
    block: u32,
    dismiss_flag: u32,
    byte: u8,
}

/// The arguments from the entry registers and the four stack slots (pure apart from the two pointer reads).
fn placed_args(rdx: u64, npc: Option<u32>, region: Option<u32>, slots: &[u64; ADD_STACK_SLOTS]) -> PlacedArgs {
    PlacedArgs {
        sign_type: rdx as u8,
        npc,
        region,
        summon_flag: slots[0] as u32,
        block: slots[1] as u32,
        dismiss_flag: slots[2] as u32,
        byte: slots[3] as u8,
    }
}

/// The summon line (pure).
#[allow(clippy::too_many_arguments)]
fn summon_line(
    caller: &str,
    caller_rva: usize,
    sign_type: Option<u8>,
    npc: Option<u32>,
    party: Option<u32>,
    limit: Option<u32>,
    result: &str,
    after: (Option<u32>, Option<u64>, Option<u64>),
    flags: (Option<u32>, Option<u32>),
    world: &str,
) -> String {
    let npc_sign = match npc {
        Some(0) => "no",
        Some(_) => "yes",
        None => "?",
    };
    format!(
        "sign_watch: a summon from a sign ({caller}) — type {}, npc sign {npc_sign}, party {}/{}, result {result} (NPC {}, caller rva {caller_rva:#x}, party then {}, signs {} -> {}, summon flag {}, dismiss flag {}, {world})",
        opt_text(sign_type),
        opt_text(party),
        opt_text(limit),
        opt_text(npc),
        opt_text(after.0),
        opt_text(after.1),
        opt_text(after.2),
        opt_text(flags.0),
        opt_text(flags.1),
    )
}

/// The GameMan singleton (its static pointer is in the exe's own data, always mapped); None while it is null.
fn game_man() -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let gm = peek::<usize>(base + SIGN_GAME_MAN_OFFSET);
    (gm >= 0x10000).then_some(gm)
}

/// This game's party count (PartyMemberInfo +0x1C; the summon's getter reads the same, `SIGN_PMI_GETTER_PROLOGUE`).
fn party_count(trusted: bool) -> Option<u32> {
    let pmi = get::<usize>(trusted, game_man()? + 0xd90)?;
    get::<u32>(trusted, pmi + 0x1c)
}

/// The session player limit (`[CSSessionManager]+0x170`; the static pointer is in the exe's own data). None while the
/// manager is null (the game then makes it before its compare).
fn party_limit(trusted: bool) -> Option<u32> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    get::<u32>(trusted, peek::<usize>(base + SIGN_SESSION_MAN_OFFSET) + 0x170)
}

/// `world type {w}, lobby {l:?}` for a written line (GameMan +0xBCA read directly, as flag_sync and grace_watch do).
fn world_text() -> String {
    let world = game_man().map(|gm| peek::<u8>(gm + 0xbca));
    let lobby = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    format!("world type {}, lobby {lobby:?}", opt_text(world))
}

fn sign_count(trusted: bool, man: usize) -> Option<u64> {
    if man < 0x10000 {
        return None;
    }
    get::<u64>(trusted, man + MAN_SIGN_COUNT)
}

/// Whether sign `id` is in the manager's asked list (the summon's duplicate test); None when a node cannot be read or
/// the walk is longer than [`ASKED_WALK_MAX`].
fn asked_before(trusted: bool, man: usize, id: u32) -> Option<bool> {
    if man < 0x10000 {
        return None;
    }
    let head = get::<usize>(trusted, man + MAN_ASKED)?;
    let mut node = get::<usize>(trusted, head)?;
    for _ in 0..ASKED_WALK_MAX {
        if node == head {
            return Some(false);
        }
        let value = get::<usize>(trusted, node + 0x10)?;
        if get::<u32>(trusted, value)? == id {
            return Some(true);
        }
        node = get::<usize>(trusted, node)?;
    }
    None
}

pub fn install(base: usize, on: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on {
        log::info!("sign_watch: not hooked (sign_watch off at start)");
        return;
    }
    let add_marks: [(&str, usize, &[u8]); 2] = [
        ("the 2003[25] handler's call of the sign add", SIGN_ADD_CALL_OFFSET, &SIGN_ADD_CALL_PROLOGUE),
        ("the bank 2003 handler's event register", SIGN_HANDLER_EVENT_OFFSET, &SIGN_HANDLER_EVENT_PROLOGUE),
    ];
    install_with_marks("the NPC sign add", base, SIGN_ADD_OFFSET, &SIGN_ADD_PROLOGUE, &add_marks, add_hook);
    let summon_marks: [(&str, usize, &[u8]); 7] = [
        ("the summon's null test", SIGN_SUMMON_ENTRY_OFFSET, &SIGN_SUMMON_ENTRY_PROLOGUE),
        ("the summon's party read", SIGN_PARTY_READ_OFFSET, &SIGN_PARTY_READ_PROLOGUE),
        ("the summon's tests", SIGN_SUMMON_TESTS_OFFSET, &SIGN_SUMMON_TESTS_PROLOGUE),
        ("the party getter", SIGN_PMI_GETTER_OFFSET, &SIGN_PMI_GETTER_PROLOGUE),
        ("the touch's call", SIGN_TOUCH_CALL_OFFSET, &SIGN_TOUCH_CALL_PROLOGUE),
        ("the add-time call (first)", SIGN_AT_ADD_CALL_A_OFFSET, &SIGN_AT_ADD_CALL_A_PROLOGUE),
        ("the add-time call (second)", SIGN_AT_ADD_CALL_B_OFFSET, &SIGN_AT_ADD_CALL_B_PROLOGUE),
    ];
    install_with_marks("the summon from a sign", base, SIGN_SUMMON_OFFSET, &SIGN_SUMMON_PROLOGUE, &summon_marks, summon_hook);
}

/// Install one hook when its landmarks read as expected; else one line naming the first site that differs, no hook.
fn install_with_marks(
    name: &str,
    base: usize,
    offset: usize,
    prologue: &[u8],
    marks: &[(&str, usize, &[u8])],
    body: fn(*mut Registers, usize) -> usize,
) {
    if let Some((_, at, _)) = marks.iter().find(|(_, at, bytes)| !crate::door_watch::code_matches(base + at, bytes)) {
        log::warn!("sign_watch: {name} not hooked (the code differs at {:#x})", 0x1_4000_0000 + at);
        return;
    }
    crate::door_watch::install_probe_retn("sign_watch", name, base + offset, prologue, body);
}

fn add_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // Eight arguments: the four registers and the stack slots +0x28..+0x40 at entry, forwarded raw (hook.rs RETN_ARITY).
    let slots = crate::hook::stack_slots::<ADD_STACK_SLOTS>(r.rsp);
    let on = watching();
    // The add reads the ctrl's +0x48 itself (its guarded prologue) and hands a non-null manager to the manager's add.
    let before = if on {
        catch_unwind(AssertUnwindSafe(|| get::<usize>(true, r.rcx as usize + CTRL_MAN).and_then(|m| sign_count(true, m)))).ok().flatten()
    } else {
        None
    };
    let ret = crate::hook::forward_with_stack(r, ori, &slots);
    if on {
        let _ = catch_unwind(AssertUnwindSafe(|| note_add(r, &slots, before)));
    }
    ret as usize
}

fn note_add(r: &Registers, slots: &[u64; ADD_STACK_SLOTS], before: Option<u64>) {
    let base = BASE.load(Ordering::Relaxed);
    // The handler's own stack locals are read directly; anything else is checked.
    let local = handler_locals(r.rsp, r.r8, r.r9);
    let ids = add_ids(local, (r.r8 as usize, r.r9 as usize), |addr, len| crate::door_watch::readable_now(addr, len), peek::<u32>);
    let (npc, region) = ids.unwrap_or((None, None));
    let args = placed_args(r.rdx, npc, region, slots);
    crate::flag_sync::watch_flag(args.summon_flag);
    crate::flag_sync::watch_flag(args.dismiss_flag);
    // A check the budget refused: the line waits for the next add (no slot taken).
    if ids.is_none() {
        return;
    }
    let load = crate::world_load::seq();
    let first = {
        let Ok(mut placed) = PLACED.try_lock() else { return };
        placed.get_or_insert_with(Placed::default).first_time(load, args.npc.unwrap_or(0))
    };
    if !first || !take_line() {
        return;
    }
    // The return address on the entry stack (this thread's own stack: no memory check needed).
    let caller_rva = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    // Only from the 2003[25] handler is rsi the running event (its landmarks were checked at install). Once per NPC and
    // load (the slot is taken): outside the budget, as `draw_watch::script_args` is.
    let event = if caller_rva == RET_ADD_FROM_SCRIPT && crate::door_watch::readable_always(r.rsi as usize, 0x38) {
        crate::door_watch::event_of(r.rsi as usize)
    } else {
        None
    };
    let raw = event.and_then(|_| crate::draw_watch::script_args(r.rsi as usize, SCRIPT_ARG_WORDS));
    let raw = raw.as_ref().filter(|(bank, index, _)| (*bank, *index) == (2003, 25)).map(|(_, _, w)| w.as_slice());
    let after = get::<usize>(true, r.rcx as usize + CTRL_MAN).and_then(|m| sign_count(true, m));
    log::info!("{}", placed_line(load, event, &args, (before, after), caller_rva, raw, &world_text()));
}

fn summon_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of `0x1406F8DB0` after its null test (sign manager, sign): register arguments only.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

/// What the summon hook reads before the original runs.
struct Before {
    caller_rva: usize,
    /// The caller is known: reads go without the memory check ([`reads_trusted`]).
    trusted: bool,
    sign_type: Option<u8>,
    npc: Option<u32>,
    party: Option<u32>,
    limit: Option<u32>,
    asked: Option<bool>,
    signs: Option<u64>,
    flags: (Option<u32>, Option<u32>),
}

fn summon_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let before = if watching() { catch_unwind(AssertUnwindSafe(|| read_summon(r))).ok() } else { None };
    let ret = summon_original(r, ori);
    if let Some(before) = before {
        let _ = catch_unwind(AssertUnwindSafe(|| note_summon(r, before)));
    }
    ret as usize
}

fn read_summon(r: &Registers) -> Before {
    let base = BASE.load(Ordering::Relaxed);
    let (man, sign) = (r.rcx as usize, r.rdx as usize);
    let caller_rva = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    let trusted = reads_trusted(caller_of(caller_rva));
    let id = get::<u32>(trusted, sign);
    // +0x238 / +0x23C lie in the same sign as the +0x234 the summon reads (the add writes all three).
    let flags = (get::<u32>(trusted, sign + SIGN_SUMMON_FLAG), get::<u32>(trusted, sign + SIGN_DISMISS_FLAG));
    // The flags' edges are logged from now on (a sign this game placed before the hook, or one placed elsewhere).
    for flag in [flags.0, flags.1].into_iter().flatten() {
        crate::flag_sync::watch_flag(flag);
    }
    let (party, limit) = (party_count(trusted), party_limit(trusted));
    // The asked list only where the game walks it (below the limit); the verdict needs it nowhere else.
    let asked = if walks_asked(party, limit) { id.and_then(|id| asked_before(trusted, man, id)) } else { None };
    Before {
        caller_rva,
        trusted,
        sign_type: get::<u8>(trusted, sign + SIGN_TYPE),
        npc: get::<u32>(trusted, sign + SIGN_NPC),
        party,
        limit,
        asked,
        signs: sign_count(trusted, man),
        flags,
    }
}

fn note_summon(r: &Registers, b: Before) {
    if !take_line() {
        return;
    }
    let caller = caller_text(caller_of(b.caller_rva));
    let result = verdict_text(verdict(b.party, b.limit, b.asked), b.npc.is_some_and(|e| e != 0));
    let after = (party_count(b.trusted), b.signs, sign_count(b.trusted, r.rcx as usize));
    log::info!(
        "{}",
        summon_line(caller, b.caller_rva, b.sign_type, b.npc, b.party, b.limit, result, after, b.flags, &world_text())
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_is_named() {
        assert_eq!(caller_of(0x5B_20C1), Caller::Touch);
        assert_eq!(caller_of(0x6F_EF5E), Caller::AtAdd);
        assert_eq!(caller_of(0x6F_EFCC), Caller::AtAdd);
        assert_eq!(caller_of(0x5B_20BC), Caller::Other);
        assert_eq!(caller_of(0), Caller::Other);
        assert_eq!(caller_text(Caller::Touch), "touch");
        assert_eq!(caller_text(Caller::AtAdd), "at the add");
        assert_eq!(caller_text(Caller::Other), "other");
        // The return addresses are the instructions after the guarded calls.
        assert_eq!(RET_TOUCH, SIGN_TOUCH_CALL_OFFSET + 5);
        assert_eq!(RET_AT_ADD, [SIGN_AT_ADD_CALL_A_OFFSET + 5, SIGN_AT_ADD_CALL_B_OFFSET + 5]);
        assert_eq!(RET_ADD_FROM_SCRIPT, SIGN_ADD_CALL_OFFSET + SIGN_ADD_CALL_PROLOGUE.len());
    }

    #[test]
    fn a_placement_is_logged_once_per_npc_and_load() {
        let mut placed = Placed::default();
        assert!(placed.first_time(1, 10000600));
        assert!(!placed.first_time(1, 10000600));
        assert!(placed.first_time(1, 10000601));
        // A new load allows it again.
        assert!(placed.first_time(2, 10000600));
        assert!(!placed.first_time(2, 10000600));
        // A full set takes nothing new, keeps answering for what it holds.
        let mut full = Placed::default();
        for e in 0..PLACED_MAX as u32 {
            assert!(full.first_time(5, e));
        }
        assert!(!full.first_time(5, 999_999));
        assert!(!full.first_time(5, 0));
        assert!(full.first_time(6, 999_999));
    }

    #[test]
    fn the_verdict_follows_the_games_order() {
        assert_eq!(verdict(Some(2), Some(6), Some(false)), Verdict::Summons);
        assert_eq!(verdict(Some(6), Some(6), Some(false)), Verdict::PartyFull);
        assert_eq!(verdict(Some(7), Some(6), None), Verdict::PartyFull);
        assert_eq!(verdict(Some(1), Some(6), Some(true)), Verdict::AlreadyAsked);
        assert_eq!(verdict(Some(1), Some(6), None), Verdict::Unknown);
        assert_eq!(verdict(None, Some(6), Some(false)), Verdict::Unknown);
        assert_eq!(verdict(Some(1), None, Some(false)), Verdict::Unknown);
        assert_eq!(verdict_text(Verdict::Summons, true), "the NPC is summoned");
        assert_eq!(verdict_text(Verdict::Summons, false), "a player summon is asked (if the session allows it)");
        assert_eq!(verdict_text(Verdict::PartyFull, true), "party full, nothing summoned");
    }

    #[test]
    fn the_add_arguments_come_from_the_registers_and_four_slots() {
        let a = placed_args(0xAB_01, Some(10000600), Some(10002600), &[10008600, 0x0a00_0000, 10008601, 0x1_01]);
        assert_eq!((a.sign_type, a.npc, a.region), (1, Some(10000600), Some(10002600)));
        assert_eq!((a.summon_flag, a.block, a.dismiss_flag, a.byte), (10008600, 0x0a00_0000, 10008601, 1));
    }

    #[test]
    fn the_lines_read_as_the_spec_says() {
        let a = placed_args(1, Some(10000600), None, &[10008600, 0x0a00_0000, 10008601, 0]);
        let line = placed_line(3, Some((90005780, 0)), &a, (Some(0), Some(1)), RET_ADD_FROM_SCRIPT, Some(&[1, 10000600]), "world type 0, lobby None");
        assert!(line.starts_with(
            "sign_watch: L3 event 90005780 placed an NPC sign — type 1, NPC 10000600, region ?, summon flag 10008600, dismiss flag 10008601, byte 0; signs 0 -> 1 ("
        ));
        assert!(line.contains("block 0xa000000, caller rva 0x56e385, script args 1,10000600, world type 0"));
        let none = placed_line(3, None, &a, (None, None), 0x10, None, "w");
        assert!(none.contains("event ? placed") && none.contains("signs ? -> ?") && none.contains("script args ?"));
        let s = summon_line("touch", RET_TOUCH, Some(1), Some(10000600), Some(2), Some(6), "the NPC is summoned", (Some(3), Some(1), Some(0)), (Some(10008600), None), "w");
        // The spec's sentence exactly; everything else in the trailing parenthesis.
        assert!(s.starts_with("sign_watch: a summon from a sign (touch) — type 1, npc sign yes, party 2/6, result the NPC is summoned (NPC 10000600, caller rva 0x5b20c1, "));
        assert!(s.contains("party then 3, signs 1 -> 0, summon flag 10008600, dismiss flag ?"));
        assert!(summon_line("at the add", RET_AT_ADD[0], Some(4), Some(0), None, None, "x", (None, None, None), (None, None), "w").contains("npc sign no, party ?/?"));
        let other = summon_line(caller_text(Caller::Other), 0x12_3456, None, None, None, None, "x", (None, None, None), (None, None), "w");
        assert!(other.starts_with("sign_watch: a summon from a sign (other) — type ?, npc sign ?, party ?/?") && other.contains("caller rva 0x123456"));
    }

    #[test]
    fn known_callers_and_the_handlers_locals_are_read_without_asking_the_os() {
        // The touch and the add-time path: direct reads; anything else: checked.
        assert!(reads_trusted(caller_of(RET_TOUCH)));
        assert!(reads_trusted(caller_of(RET_AT_ADD[0])) && reads_trusted(caller_of(RET_AT_ADD[1])));
        assert!(!reads_trusted(caller_of(0x12_3456)));
        // The asked list only below the limit, as the game's `jge` walks it.
        assert!(walks_asked(Some(1), Some(6)));
        assert!(!walks_asked(Some(6), Some(6)));
        assert!(!walks_asked(Some(7), Some(6)));
        assert!(!walks_asked(None, Some(6)) && !walks_asked(Some(1), None));
        // The handler's `lea r9, [rsp+0x60]` and `lea r8, [rsp+0x7C]`, counted from the add's entry rsp.
        let rsp = 0x0000_00AB_CDEF_1000u64;
        assert!(handler_locals(rsp, rsp + 0x84, rsp + 0x68));
        assert!(!handler_locals(rsp, rsp + 0x68, rsp + 0x84));
        assert!(!handler_locals(rsp, 0x1234_5678, rsp + 0x68));
        let lea = |reg: u8, disp: u64| [0x4C, 0x8D, reg, 0x24, (disp - 8) as u8];
        let has = |bytes: [u8; 5]| SIGN_ADD_CALL_PROLOGUE.windows(5).any(|w| w == bytes);
        assert!(has(lea(0x44, HANDLER_ENTITY_AT)), "lea r8 = the entity");
        assert!(has(lea(0x4C, HANDLER_REGION_AT)), "lea r9 = the region");
        // A null object is never read, checked or not.
        assert_eq!(get::<u32>(true, 0x18), None);
        assert_eq!(get::<u32>(false, 0x170), None);
        assert_eq!(sign_count(true, 0), None);
        assert_eq!(asked_before(true, 0, 7), None);
    }

    /// Cross review of build 22: the add's entity and region from another caller are checked by `readable_now`; a check
    /// `os_check_budget` refused (None) puts the placed line off (no `?` from the budget, no slot taken), a real "no"
    /// reads `?`, and the handler's own locals are never checked.
    #[test]
    fn a_placement_read_the_budget_refused_is_put_off() {
        let value = |addr: usize| addr as u32;
        let (r8, r9) = (0x2_0000, 0x3_0000);
        let both = Some((Some(0x2_0000), Some(0x3_0000)));
        assert_eq!(add_ids(true, (r8, r9), |_, _| panic!("the handler's locals are read directly"), value), both);
        assert_eq!(add_ids(false, (r8, r9), |_, _| Some(true), value), both);
        assert_eq!(add_ids(false, (r8, r9), |_, _| Some(false), value), Some((None, None)), "unreadable: `?`");
        assert_eq!(add_ids(false, (r8, r9), |addr, _| (addr != r9).then_some(true), value), None, "the region's check refused");
        assert_eq!(add_ids(false, (r8, r9), |addr, _| if addr == r8 { None } else { panic!("put off at the first refusal") }, value), None);
        // A null pointer is never read or checked.
        assert_eq!(add_ids(false, (0x18, 0), |_, _| panic!("null"), value), Some((None, None)));
        assert_eq!(add_ids(true, (0x18, r9), |_, _| panic!("locals"), value), Some((None, Some(0x3_0000))));
    }
}
