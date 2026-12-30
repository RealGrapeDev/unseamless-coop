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
//! Live switch `sign_watch` (on): the probe's lines. The add and the summon are hooked when `sign_watch` or
//! `guest_npc_signs` is on at start (build 24): `sign_watch` off then means no probe line, the hooks acting only for
//! `guest_npc_signs`; both off at start, nothing is hooked (build 23 with the probe off). Switched off later, the probe
//! writes no line.
//!
//! Build 24 (docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md, PORT item 135): the guest sees exactly the gold
//! signs the host's game shows, a guest's touch summons that NPC through the host's game, and the field signs the
//! host's scripts place or delete are mirrored onto the guest (the section below the summon hook). Live switch
//! `guest_npc_signs` (on); off: build 23 (the guest's own game decides its signs and runs its own touch). The sign
//! map, the ceremony word and the lookup's result are read directly on the game thread, as the game's own sign update
//! reads them every frame ([`direct`]; review of build 24: the budgeted OS checks refused walks the host's answers
//! depend on and asked the OS about once a second for a whole session).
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

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, WorldChrMan};
use fromsoftware_shared::Subclass;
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

/// `on`: the probe (`sign_watch`); `signs_on`: the gold signs for the guest (`guest_npc_signs`). The add and the
/// summon are hooked for either; the context and the delete only for the signs.
pub fn install(base: usize, on: bool, signs_on: bool) {
    BASE.store(base, Ordering::Relaxed);
    if !on && !signs_on {
        log::info!("sign_watch: not hooked (sign_watch and guest_npc_signs off at start)");
        return;
    }
    // Spec 07 decision 1: the game calls are checked before any hook of this module (build 24 checked them after its
    // own add hook and read that hook's jump as a difference: CALLS_OK stayed off and every guest's touch was "busy").
    for step in INSTALL_STEPS {
        match step {
            Step::CheckCalls if signs_on => CALLS_OK.store(check_calls(base), Ordering::Relaxed),
            Step::Add => {
                let add_marks: [(&str, usize, &[u8]); 2] = [
                    ("the 2003[25] handler's call of the sign add", SIGN_ADD_CALL_OFFSET, &SIGN_ADD_CALL_PROLOGUE),
                    ("the bank 2003 handler's event register", SIGN_HANDLER_EVENT_OFFSET, &SIGN_HANDLER_EVENT_PROLOGUE),
                ];
                install_with_marks(hook_name(step), base, SIGN_ADD_OFFSET, &SIGN_ADD_PROLOGUE, &add_marks, add_hook);
            }
            Step::Summon => {
                let summon_marks: [(&str, usize, &[u8]); 7] = [
                    ("the summon's null test", SIGN_SUMMON_ENTRY_OFFSET, &SIGN_SUMMON_ENTRY_PROLOGUE),
                    ("the summon's party read", SIGN_PARTY_READ_OFFSET, &SIGN_PARTY_READ_PROLOGUE),
                    ("the summon's tests", SIGN_SUMMON_TESTS_OFFSET, &SIGN_SUMMON_TESTS_PROLOGUE),
                    ("the party getter", SIGN_PMI_GETTER_OFFSET, &SIGN_PMI_GETTER_PROLOGUE),
                    ("the touch's call", SIGN_TOUCH_CALL_OFFSET, &SIGN_TOUCH_CALL_PROLOGUE),
                    ("the add-time call (first)", SIGN_AT_ADD_CALL_A_OFFSET, &SIGN_AT_ADD_CALL_A_PROLOGUE),
                    ("the add-time call (second)", SIGN_AT_ADD_CALL_B_OFFSET, &SIGN_AT_ADD_CALL_B_PROLOGUE),
                ];
                install_with_marks(hook_name(step), base, SIGN_SUMMON_OFFSET, &SIGN_SUMMON_PROLOGUE, &summon_marks, summon_hook);
            }
            Step::Context if signs_on => {
                let context_marks: [(&str, usize, &[u8]); 6] = [
                    ("the update's call", SIGN_UPDATE_CALL_OFFSET, &SIGN_UPDATE_CALL_PROLOGUE),
                    ("the touch search's call", SIGN_SEARCH_CALL_OFFSET, &SIGN_SEARCH_CALL_PROLOGUE),
                    ("the debug byte's copy", SIGN_DEBUG_COPY_OFFSET, &SIGN_DEBUG_COPY_PROLOGUE),
                    ("the rule's +0x69 test", SIGN_FORCE_TEST_OFFSET, &SIGN_FORCE_TEST_PROLOGUE),
                    ("the touch search's rule thunk", SIGN_RULE_THUNK_OFFSET, &SIGN_RULE_THUNK_PROLOGUE),
                    ("the rule thunk's stub", SIGN_RULE_STUB_OFFSET, &SIGN_RULE_STUB_PROLOGUE),
                ];
                if install_with_marks(hook_name(step), base, SIGN_CONTEXT_OFFSET, &SIGN_CONTEXT_PROLOGUE, &context_marks, context_hook) {
                    CONTEXT_HOOKED.store(true, Ordering::Relaxed);
                }
            }
            Step::Delete if signs_on => {
                let delete_marks: [(&str, usize, &[u8]); 2] = [
                    ("the 2003[82] delete thunk", SIGN_DELETE_THUNK_OFFSET, &SIGN_DELETE_THUNK_PROLOGUE),
                    ("the 2003[82] handler's call", SIGN_DELETE_CALL_OFFSET, &SIGN_DELETE_CALL_PROLOGUE),
                ];
                install_with_marks(hook_name(step), base, SIGN_DELETE_OFFSET, &SIGN_DELETE_PROLOGUE, &delete_marks, delete_hook);
            }
            _ => {}
        }
    }
    if !signs_on {
        log::info!("sign_watch: the gold signs for the guest are off (guest_npc_signs off at start)");
    }
}

/// The install's steps in order (spec 07 decision 1: the call check first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    CheckCalls,
    Add,
    Summon,
    Context,
    Delete,
}

const INSTALL_STEPS: [Step; 5] = [Step::CheckCalls, Step::Add, Step::Summon, Step::Context, Step::Delete];

/// This module's hooks: the step that places each, its name, its entry and its checked prologue's length (the bytes a
/// hook there may take; ilhook writes 14).
const HOOKS: [(Step, &str, usize, usize); 4] = [
    (Step::Add, "the NPC sign add", SIGN_ADD_OFFSET, SIGN_ADD_PROLOGUE.len()),
    (Step::Summon, "the summon from a sign", SIGN_SUMMON_OFFSET, SIGN_SUMMON_PROLOGUE.len()),
    (Step::Context, "the sign context", SIGN_CONTEXT_OFFSET, SIGN_CONTEXT_PROLOGUE.len()),
    (Step::Delete, "the sign delete", SIGN_DELETE_OFFSET, SIGN_DELETE_PROLOGUE.len()),
];

/// The name of the hook a step places (pure).
fn hook_name(step: Step) -> &'static str {
    HOOKS.iter().find(|(s, ..)| *s == step).map_or("?", |(_, name, ..)| name)
}

/// The game functions this module calls (the summon, the add, the delete, the lookup, the rule, the region test, the
/// busy test, the party getter), with the bytes each must read.
const CALL_CHECKS: [(&str, usize, &[u8]); 13] = [
    ("the summon's null test", SIGN_SUMMON_ENTRY_OFFSET, &SIGN_SUMMON_ENTRY_PROLOGUE),
    ("the sign add", SIGN_ADD_OFFSET, &SIGN_ADD_PROLOGUE),
    ("the 2003[82] delete thunk", SIGN_DELETE_THUNK_OFFSET, &SIGN_DELETE_THUNK_PROLOGUE),
    ("the 2003[82] handler's call", SIGN_DELETE_CALL_OFFSET, &SIGN_DELETE_CALL_PROLOGUE),
    ("the character lookup", SIGN_CHR_LOOKUP_OFFSET, &SIGN_CHR_LOOKUP_PROLOGUE),
    ("the summon's lookup", SIGN_SUMMON_LOOKUP_OFFSET, &SIGN_SUMMON_LOOKUP_PROLOGUE),
    ("the summon's WorldChrMan", SIGN_WCM_LOAD_OFFSET, &SIGN_WCM_LOAD_PROLOGUE),
    ("the summon's CSEventMan", SIGN_EVENT_MAN_LOAD_OFFSET, &SIGN_EVENT_MAN_LOAD_PROLOGUE),
    ("the rule", SIGN_RULE_OFFSET, &SIGN_RULE_PROLOGUE),
    ("the rule's body", SIGN_RULE_CORE_OFFSET, &SIGN_RULE_CORE_PROLOGUE),
    ("the region test", SIGN_REGION_OFFSET, &SIGN_REGION_PROLOGUE),
    ("the busy test", SIGN_BUSY_OFFSET, &SIGN_BUSY_PROLOGUE),
    ("the party getter", SIGN_PMI_GETTER_OFFSET, &SIGN_PMI_GETTER_PROLOGUE),
];

/// Whether every game function this module calls reads as charted: one WARN per differing site, or one INFO line.
fn check_calls(base: usize) -> bool {
    let mut ok = true;
    for (name, at, bytes) in CALL_CHECKS {
        if !crate::patch::code_matches(base + at, bytes) {
            ok = false;
            log::warn!("sign_watch: {name} differs at {:#x}; no game call of the gold signs (summon, add, delete, lookup)", 0x1_4000_0000 + at);
        }
    }
    if ok {
        log::info!("sign_watch: the gold signs' game calls read as charted ({} sites)", CALL_CHECKS.len());
    }
    ok
}

/// Install one hook when its landmarks read as expected; else one line naming the first site that differs, no hook.
fn install_with_marks(
    name: &str,
    base: usize,
    offset: usize,
    prologue: &[u8],
    marks: &[(&str, usize, &[u8])],
    body: fn(*mut Registers, usize) -> usize,
) -> bool {
    if let Some((_, at, _)) = marks.iter().find(|(_, at, bytes)| !crate::door_watch::code_matches(base + at, bytes)) {
        log::warn!("sign_watch: {name} not hooked (the code differs at {:#x})", 0x1_4000_0000 + at);
        return false;
    }
    crate::door_watch::install_probe_retn("sign_watch", name, base + offset, prologue, body)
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
    // Build 24: the host keeps its scripts' placements for a guest (only the 2003[25] handler's own call).
    if ROLE.load(Ordering::Relaxed) == ROLE_HOST && CONTEXT_HOOKED.load(Ordering::Relaxed) && crate::solo_rules::live_guest_npc_signs() {
        let _ = catch_unwind(AssertUnwindSafe(|| host_placed(r, &slots)));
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
    // Build 24: a session guest's touch of a gold sign goes to the host; its own summon does not run. Neither does the
    // add-time summon of a copy this guest's mirror is adding (review of build 24: the add's own path `0x1406FEDB0`
    // summons at once for some sign types; on a guest that would add the host's NPC to the guest's own party).
    let role = ROLE.load(Ordering::Relaxed);
    if role == ROLE_GUEST && CONTEXT_HOOKED.load(Ordering::Relaxed) {
        if let Ok(Some(ret)) = catch_unwind(AssertUnwindSafe(|| guest_touch(r))) {
            return ret;
        }
        if MIRROR_ADDING.with(std::cell::Cell::get)
            && let Ok(Some(ret)) = catch_unwind(AssertUnwindSafe(|| guest_add_time_summon(r)))
        {
            return ret;
        }
    }
    // Build 24: the host's own touch of a gold sign is told to the guests (their gone lines name a summon).
    let host_touch = if role == ROLE_HOST && CONTEXT_HOOKED.load(Ordering::Relaxed) && crate::solo_rules::live_guest_npc_signs() {
        catch_unwind(AssertUnwindSafe(|| host_touch_before(r))).ok().flatten()
    } else {
        None
    };
    let before = if watching() { catch_unwind(AssertUnwindSafe(|| read_summon(r))).ok() } else { None };
    let ret = summon_original(r, ori);
    if let Some(before) = before {
        let _ = catch_unwind(AssertUnwindSafe(|| note_summon(r, before)));
    }
    if let Some((entity, text)) = host_touch {
        crate::progress::report(KIND_SIGN_RESULT, entity, text);
    }
    ret as usize
}

thread_local! {
    /// The guest's mirror is inside the game's add (`add_copy`, game thread): the summon hook skips the add-time summon.
    static MIRROR_ADDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A summon from the add-time path while this guest's mirror adds a copy: not run, 0 returned (both add-time calls
/// ignore the return value, as the touch does: static, PORT item 135). Some(return value) when skipped.
fn guest_add_time_summon(r: &Registers) -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let caller_rva = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    if caller_of(caller_rva) != Caller::AtAdd || !crate::solo_rules::live_guest_npc_signs() {
        return None;
    }
    // The add-time path passes the sign it just added; the summon reads +0x234 at once.
    let entity = peek::<u32>(r.rdx as usize + SIGN_NPC);
    if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
        log::info!("sign_mirror: the game's add would summon NPC {entity} at once on this guest; not run (the host's game summons)");
    }
    Some(0)
}

/// Before the host's own touch summon of an NPC sign, with a build 24 guest listening: the NPC entity and the answer
/// the game's tests give (the summon's own reads; for an NPC sign nothing else refuses), as a `SIGN_RESULT` with nonce
/// 0 (no guest's request has it).
fn host_touch_before(r: &Registers) -> Option<(u32, String)> {
    let base = BASE.load(Ordering::Relaxed);
    if caller_of(peek::<usize>(r.rsp as usize).wrapping_sub(base)) != Caller::Touch {
        return None;
    }
    let (man, sign) = (r.rcx as usize, r.rdx as usize);
    let entity = peek::<u32>(sign + SIGN_NPC);
    if entity == 0 || !try_signs(|s| s.publisher.asked(Instant::now())).unwrap_or(false) {
        return None;
    }
    let (party, limit) = (party_count(true), party_limit(true));
    let asked = if walks_asked(party, limit) { get::<u32>(true, sign).and_then(|id| asked_before(true, man, id)) } else { None };
    let answer = match verdict(party, limit, asked) {
        Verdict::Summons => Summon::Summoned,
        Verdict::PartyFull => Summon::PartyFull,
        Verdict::AlreadyAsked => Summon::AlreadyAsked,
        Verdict::Unknown => Summon::Busy,
    };
    Some((entity, ns::encode_result(answer, 0, party, limit)))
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

// ---- Build 24: the gold signs for the guest (docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md, PORT item 135) ---
//
// The host decides, the guest shows exactly what the host shows: the host reads its own sign map every 0.25 s and
// sends each NPC sign's shown byte (+0x30, what its game's update just wrote); the guest's hook on the sign context sets
// the context's debug byte +0x69 (the rule's common end then answers "shown") only for a sign the host shows, fresh
// within 2 s. A guest's touch of a gold sign is sent to the host instead of running the guest's own summon; the host's
// game summons through its own `0x1406F8DB0` (party limit, asked list). Field signs the host's scripts place or delete
// are mirrored onto the guest. Live switch `guest_npc_signs` (on); off: build 23.

pub(crate) use unseamless_core::npc_signs::{
    KIND_REGION_IN, KIND_SIGN_AVAILABLE, KIND_SIGN_GONE, KIND_SIGN_PLACED, KIND_SIGN_RESULT, KIND_SIGN_SHOWN, KIND_SIGN_SUMMON,
};
use unseamless_core::npc_signs::{self as ns, Asking, HostShown, Mirror, Placed as SignPlaced, Publisher, RegionWords, Site, Summon, ViewLog, Watched};

/// `0x1406F3440`, the sign context (rcx = the caller's context on its own stack, rdx = the sign manager, r8 = "an NPC
/// sign", r9 = the sign's +0x32 byte, one stack argument at entry +0x28; returns the context): hooked (19 bytes moved,
/// no relative operand). The guard runs on to its `mov rdi, rcx`. Ten direct callers; only the update's and the touch
/// search's ever act.
const SIGN_CONTEXT_OFFSET: usize = 0x1_406f_3440 - 0x1_4000_0000;
const SIGN_CONTEXT_PROLOGUE: [u8; 38] = [
    0x48, 0x89, 0x4C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF, 0x48,
    0x89, 0x6C, 0x24, 0x48, 0x48, 0x89, 0x74, 0x24, 0x50, 0x41, 0x8B, 0xE8, 0x48, 0x8B, 0xF2, 0x48, 0x8B, 0xF9,
];
/// The context's stack slots the hook forwards: its one stack argument (the byte its callers store at their
/// [rsp+0x20]) and two more slots of the caller's own frame, because two callers (the update and `0x1406FE130`) store a
/// local at their [rsp+0x30] before the call and the port script's byte scan counts that as a seventh argument.
/// Forwarding a slot the function never reads is harmless (the caller's own frame, mapped for the call).
pub(crate) const CONTEXT_STACK_SLOTS: usize = 3;
/// Landmark: the update `0x140700490`'s call (rbx the map node, [rbx+0x28] the sign, r8 the NPC test, the call, then
/// the NPC test stored at ctx+0x33 (`setne [rbp-0x26]`, the context at rbp-0x59) and the busy test's call).
const SIGN_UPDATE_CALL_OFFSET: usize = 0x1_4070_04f0 - 0x1_4000_0000;
const SIGN_UPDATE_CALL_PROLOGUE: [u8; 72] = [
    0x48, 0x8B, 0x43, 0x28, 0x48, 0x85, 0xC0, 0x74, 0x0C, 0x83, 0xB8, 0x34, 0x02, 0x00, 0x00, 0x00, 0x45, 0x8B, 0xC6, 0x75,
    0x03, 0x45, 0x8B, 0xC4, 0xC6, 0x44, 0x24, 0x20, 0x00, 0x44, 0x0F, 0xB6, 0x48, 0x32, 0x49, 0x8B, 0xD7, 0x48, 0x8D, 0x4D,
    0xA7, 0xE8, 0x22, 0x2F, 0xFF, 0xFF, 0x90, 0x48, 0x8B, 0x43, 0x28, 0x48, 0x85, 0xC0, 0x74, 0x43, 0x83, 0xB8, 0x34, 0x02,
    0x00, 0x00, 0x00, 0x0F, 0x95, 0x45, 0xDA, 0xE8, 0xC8, 0x2A, 0xAD, 0xFF,
];
/// Landmark: the touch search `0x1406FB260`'s call (the same shape: rbx the node, the context at rbp-0x10, +0x33 at
/// rbp+0x23).
const SIGN_SEARCH_CALL_OFFSET: usize = 0x1_406f_b34b - 0x1_4000_0000;
const SIGN_SEARCH_CALL_PROLOGUE: [u8; 56] = [
    0x45, 0x8B, 0xC5, 0x44, 0x39, 0xAF, 0x34, 0x02, 0x00, 0x00, 0x41, 0x0F, 0x95, 0xC0, 0xC6, 0x44, 0x24, 0x20, 0x00, 0x44,
    0x0F, 0xB6, 0x4F, 0x32, 0x49, 0x8B, 0xD7, 0x48, 0x8D, 0x4D, 0xF0, 0xE8, 0xD1, 0x80, 0xFF, 0xFF, 0x90, 0x48, 0x8B, 0x06,
    0x83, 0xB8, 0x34, 0x02, 0x00, 0x00, 0x00, 0x0F, 0x95, 0x45, 0x23, 0xE8, 0x7D, 0x7C, 0xAD, 0xFF,
];
/// Landmark: the context builder `0x1406F3D70` copies the debug byte `0x143D70ED5` (0 in the image) into ctx+0x69.
const SIGN_DEBUG_COPY_OFFSET: usize = 0x1_406f_3dfc - 0x1_4000_0000;
const SIGN_DEBUG_COPY_PROLOGUE: [u8; 11] = [0x0F, 0xB6, 0x05, 0xD2, 0xD0, 0x67, 0x03, 0x41, 0x88, 0x46, 0x69];
/// Landmark: the rule `0x1406F38C0`'s common end: ctx+0x69 set -> "shown" on every path.
const SIGN_FORCE_TEST_OFFSET: usize = 0x1_406f_3ce1 - 0x1_4000_0000;
const SIGN_FORCE_TEST_PROLOGUE: [u8; 14] = [0x80, 0x7F, 0x69, 0x00, 0x74, 0x08, 0x40, 0xB6, 0x01, 0xBB, 0x01, 0x00, 0x00, 0x00];
/// The update's rule `0x1406F3610(ctx, &sign type)` up to its tail jump to `0x1406F38C0` (called for the view line
/// only, before the force: the rule writes only its home slots and the out pointer this wrapper passes as null).
const SIGN_RULE_OFFSET: usize = 0x1_406f_3610 - 0x1_4000_0000;
const SIGN_RULE_PROLOGUE: [u8; 70] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x80, 0x79, 0x24, 0x00, 0x48, 0x8B, 0xFA, 0x48, 0x8B, 0xD9,
    0x74, 0x13, 0x48, 0x8B, 0xCA, 0xE8, 0x42, 0x7B, 0xAE, 0xFF, 0x84, 0xC0, 0x74, 0x07, 0x44, 0x0F, 0xB6, 0x43, 0x24, 0xEB,
    0x05, 0x44, 0x0F, 0xB6, 0x43, 0x21, 0x45, 0x33, 0xC9, 0x48, 0x8B, 0xD7, 0x48, 0x8B, 0xCB, 0x48, 0x8B, 0x5C, 0x24, 0x30,
    0x48, 0x83, 0xC4, 0x20, 0x5F, 0xE9, 0x6A, 0x02, 0x00, 0x00,
];
/// The rule itself `0x1406F38C0(ctx, &sign type, byte, out)` (the wrapper's tail jump and the stub land here; its
/// prologue up to `xor ebx, ebx`: the byte argument taken as `movzx ebp, r8b`, the out pointer only stored to its home
/// slot). Called for the touch search's view line as the stub calls it: r8 = ctx+0x21, a null out pointer, as the
/// touch search passes (its r8 to the thunk is 0) (review of build 24: the wrapper picks ctx+0x24 for some sign types).
const SIGN_RULE_CORE_OFFSET: usize = 0x1_406f_38c0 - 0x1_4000_0000;
const SIGN_RULE_CORE_PROLOGUE: [u8; 47] = [
    0x48, 0x8B, 0xC4, 0x4C, 0x89, 0x48, 0x20, 0x48, 0x89, 0x50, 0x10, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56,
    0x41, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x40, 0xB8, 0xFE, 0xFF, 0xFF, 0xFF, 0x48, 0x89, 0x58, 0x18, 0x41, 0x0F,
    0xB6, 0xE8, 0x48, 0x8B, 0xF9, 0x33, 0xDB,
];
/// The context byte the touch search's stub passes to the rule.
const CTX_TOUCH_RULE_BYTE: usize = 0x21;
/// Landmarks (research 7): the touch search's rule thunk `0x1406F3600` (an Arxan stub: one `jmp`) and its target,
/// which passes the same context on to `0x1406F38C0` (r8 = ctx+0x21): the touch search honours +0x69 too.
const SIGN_RULE_THUNK_OFFSET: usize = 0x1_406f_3600 - 0x1_4000_0000;
const SIGN_RULE_THUNK_PROLOGUE: [u8; 5] = [0xE9, 0x69, 0x35, 0xD7, 0x04];
const SIGN_RULE_STUB_OFFSET: usize = 0x1_4546_6b6e - 0x1_4000_0000;
const SIGN_RULE_STUB_PROLOGUE: [u8; 24] = [
    0x4D, 0x8B, 0xC8, 0x44, 0x0F, 0xB6, 0x41, 0x21, 0x48, 0x8D, 0x64, 0x24, 0xF8, 0x48, 0x89, 0x0C, 0x24, 0x48, 0x8D, 0x0D,
    0x3A, 0xCD, 0x28, 0xFB,
];
/// Landmark: the busy test `0x1401D3000`: [[0x143D61EE0]+0x68] +0x30 or +0x48 non-zero (read, not called).
const SIGN_BUSY_OFFSET: usize = 0x1_401d_3000 - 0x1_4000_0000;
const SIGN_BUSY_PROLOGUE: [u8; 90] = [
    0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0xD5, 0xEE, 0xB8, 0x03, 0x48, 0x85, 0xC9, 0x75, 0x2E, 0x48, 0x8D, 0x0D, 0x56,
    0xEE, 0xB8, 0x03, 0xE8, 0x24, 0x19, 0xCF, 0x01, 0x4C, 0x8B, 0xC8, 0x4C, 0x8D, 0x05, 0x92, 0x50, 0x0C, 0x03, 0xBA, 0xB4,
    0x00, 0x00, 0x00, 0x48, 0x8D, 0x0D, 0x6E, 0x9A, 0x7F, 0x02, 0xE8, 0xC9, 0x9C, 0xCE, 0x01, 0x48, 0x8B, 0x0D, 0xA2, 0xEE,
    0xB8, 0x03, 0x48, 0x8B, 0x49, 0x68, 0x48, 0x83, 0x79, 0x30, 0x00, 0x0F, 0x95, 0xC0, 0x48, 0x83, 0x79, 0x48, 0x00, 0x0F,
    0xB6, 0xD0, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x0F, 0x45, 0xD0,
];
/// The region test `0x1406FCD00(&node+0x28)` (called for the view line only; it reads CSEventMan's ctrl and lists).
const SIGN_REGION_OFFSET: usize = 0x1_406f_cd00 - 0x1_4000_0000;
const SIGN_REGION_PROLOGUE: [u8; 76] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0x48, 0x8B, 0x0D, 0x78, 0x2A, 0x67, 0x03, 0x48, 0x85, 0xC9, 0x75,
    0x2E, 0x48, 0x8D, 0x0D, 0x86, 0x51, 0x66, 0x03, 0xE8, 0x1F, 0x7C, 0x7C, 0x01, 0x4C, 0x8B, 0xC8, 0x4C, 0x8D, 0x05, 0x8D,
    0xB3, 0xB9, 0x02, 0xBA, 0xB4, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x0D, 0x69, 0xFD, 0x2C, 0x02, 0xE8, 0xC4, 0xFF, 0x7B, 0x01,
    0x48, 0x8B, 0x0D, 0x45, 0x2A, 0x67, 0x03, 0x48, 0x8B, 0x49, 0x60, 0xE8, 0x54, 0xF2, 0xF0, 0xFF,
];
/// `0x1406FD8A0`, the sign manager's delete (rcx = the manager, rdx = &NPC entity): hooked here (15 bytes moved, no
/// relative operand; the guard runs on through its `je`), because the 2003[82] thunk `0x14060BF20` that jumps to it is
/// 14 bytes ending in its relative `jne`. Reached only by that jump (no other reference in the image).
const SIGN_DELETE_OFFSET: usize = 0x1_406f_d8a0 - 0x1_4000_0000;
const SIGN_DELETE_PROLOGUE: [u8; 21] = [
    0x40, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x44, 0x8B, 0x02, 0x48, 0x8B, 0xF1, 0x45, 0x85, 0xC0, 0x0F, 0x84, 0x09, 0x01, 0x00,
    0x00,
];
/// The 2003[82] thunk `0x14060BF20(sign ctrl, &NPC entity)` (landmark; the guest calls it to delete its own copies).
const SIGN_DELETE_THUNK_OFFSET: usize = 0x1_4060_bf20 - 0x1_4000_0000;
const SIGN_DELETE_THUNK_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0x49, 0x48, 0x48, 0x85, 0xC9, 0x0F, 0x85, 0x73, 0x19, 0x0F, 0x00, 0xC3];
/// Landmark: the bank 2003 handler's only call of the thunk (CSEventMan's +0x60, &entity at its [rsp+0x68]).
const SIGN_DELETE_CALL_OFFSET: usize = 0x1_4056_e41f - 0x1_4000_0000;
const SIGN_DELETE_CALL_PROLOGUE: [u8; 21] = [
    0x48, 0x8B, 0x0D, 0x62, 0x13, 0x80, 0x03, 0x48, 0x8D, 0x54, 0x24, 0x68, 0x48, 0x8B, 0x49, 0x60, 0xE8, 0xEC, 0xDA, 0x09,
    0x00,
];
/// The delete's return address in the 2003[82] handler (rva): there rdx is the handler's own local.
const RET_DELETE_FROM_SCRIPT: usize = 0x56_E434;
/// The game's character lookup by entity `0x140508D80(WorldChrMan, &entity)`; the summon dereferences its result's +8
/// with no test, so the host looks first. Landmark: the summon's own call of it.
const SIGN_CHR_LOOKUP_OFFSET: usize = 0x1_4050_8d80 - 0x1_4000_0000;
const SIGN_CHR_LOOKUP_PROLOGUE: [u8; 27] = [
    0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x33, 0xDB, 0x48, 0x8B, 0xEA,
    0x48, 0x8B, 0xF1, 0x39, 0x1A, 0x74, 0x48,
];
const SIGN_SUMMON_LOOKUP_OFFSET: usize = 0x1_406f_8f22 - 0x1_4000_0000;
const SIGN_SUMMON_LOOKUP_PROLOGUE: [u8; 19] = [
    0x48, 0x8D, 0x93, 0x34, 0x02, 0x00, 0x00, 0xE8, 0x52, 0xFE, 0xE0, 0xFF, 0x48, 0x8B, 0xCD, 0x48, 0x8B, 0x50, 0x08,
];
/// Landmarks: the summon's loads of WorldChrMan and CSEventMan (rip-relative: the statics below).
const SIGN_WCM_LOAD_OFFSET: usize = 0x1_406f_8ee8 - 0x1_4000_0000;
const SIGN_WCM_LOAD_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x0D, 0x29, 0x41, 0x67, 0x03];
const SIGN_EVENT_MAN_LOAD_OFFSET: usize = 0x1_406f_8f3a - 0x1_4000_0000;
const SIGN_EVENT_MAN_LOAD_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x0D, 0x47, 0x68, 0x67, 0x03];
/// Statics in the exe's own data: CSEventMan (its +0x60 is the event sign ctrl), WorldChrMan, the SOS database.
const SIGN_EVENT_MAN_OFFSET: usize = 0x1_43d6_f788 - 0x1_4000_0000;
const SIGN_WORLD_CHR_MAN_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const SIGN_SOS_DB_OFFSET: usize = 0x1_43d6_1ee0 - 0x1_4000_0000;

/// The event ctrl's offset in CSEventMan; the map's head in the manager; a map node's left, parent, right, nil byte and
/// sign; a sign's shown byte; the context's bytes the view line reads (the debug byte the hook sets).
const EVENT_MAN_CTRL: usize = 0x60;
const MAN_HEAD: usize = 0x10;
const NODE_PARENT: usize = 0x8;
const NODE_RIGHT: usize = 0x10;
const NODE_NIL: usize = 0x19;
const NODE_SIGN: usize = 0x28;
const SIGN_SHOWN_BYTE: usize = 0x30;
const CTX_SLOTS: [usize; 3] = [0x0, 0x4, 0x8];
const CTX_HOST_TERM: usize = 0x1C;
const CTX_CLIENT: usize = 0x1D;
const CTX_AREA: usize = 0x28;
const CTX_PENDING: usize = 0x31;
const CTX_DEBUG: usize = 0x69;
/// PartyMemberInfo's ceremony word (the NPC host entity of a pseudo-multiplayer fight; the visitor test reads it).
const PMI_CEREMONY: usize = 0x178;
/// Map nodes walked at most (the map size is read first).
const WALK_MAX: usize = 128;
/// Field signs the host remembers for a guest's ask.
const HOST_PLACED_MAX: usize = 64;
/// The host's queued requests at most (one guest touch each).
const REQUESTS_MAX: usize = 8;
/// How often the guest tries its waiting field signs.
const MIRROR_EVERY: Duration = Duration::from_secs(1);
/// `SIGN_GONE`'s reason: the host's script deleted the sign (2003[82]); or a placement of the host's script is no longer
/// in the host's map (a world reset, a load, a summon: Part A of the review of build 24).
const GONE_SCRIPT: &str = "script";
const GONE_MAP: &str = "map";

/// Lines a session: the guest's view lines, the host's verdict lines, the summon lines, the mirror lines.
const VIEW_LOG_MAX: u32 = 80;
const HOST_LOG_MAX: u32 = 40;
const SUMMON_LOG_MAX: u32 = 40;
const MIRROR_LOG_MAX: u32 = 60;
static VIEW_LOGS: AtomicU32 = AtomicU32::new(0);
static HOST_LOGS: AtomicU32 = AtomicU32::new(0);
static SUMMON_LOGS: AtomicU32 = AtomicU32::new(0);
static MIRROR_LOGS: AtomicU32 = AtomicU32::new(0);

const ROLE_NONE: u8 = 0;
const ROLE_HOST: u8 = 1;
const ROLE_GUEST: u8 = 2;
/// This game's role as the last tick read it (the hooks' cheap gate).
static ROLE: AtomicU8 = AtomicU8::new(ROLE_NONE);
/// The lobby word ([CSSessionManager+0xC]) and the ceremony test as the last tick read them.
static LOBBY_WORD: AtomicU32 = AtomicU32::new(0);
static CEREMONY: AtomicBool = AtomicBool::new(false);
/// The sign context hook was placed.
static CONTEXT_HOOKED: AtomicBool = AtomicBool::new(false);
/// The game functions this module calls read as charted (the summon, the add, the delete, the lookup, the rule, the
/// region test).
static CALLS_OK: AtomicBool = AtomicBool::new(false);
static SIGNS: Mutex<Option<Signs>> = Mutex::new(None);

/// The module's session state (game thread; the hooks only `try_lock` it).
#[derive(Default)]
struct Signs {
    role: u8,
    /// Guest: the host's verdicts, and the view lines written.
    shown: HostShown,
    view: ViewLog,
    /// Host: what was sent, the last map read, the load the whole list was sent for, an ask waiting.
    publisher: Publisher,
    host_read_at: Option<Instant>,
    host_load: u32,
    full_due: bool,
    /// Host: its scripts' placements (for a guest's ask).
    placed_here: HashMap<u32, SignPlaced>,
    /// Guest: the field-sign mirror, its last try, the copies to delete; the NPC signs of its own map it watches (for
    /// the gone line).
    mirror: Mirror,
    mirror_at: Option<Instant>,
    /// (entity, the load its copy was added in): deleted once the player is active, and only in that same load (review
    /// of spec 07).
    to_delete: Vec<(u32, u32)>,
    watched: Watched,
    /// Guest: the request in flight, the last nonce, the last ask.
    asking: Option<Asking>,
    nonce: u32,
    asked_at: Option<Instant>,
    asked_load: Option<u32>,
    /// Host: requests to answer (entity, nonce, the block the guest named; 0: none).
    requests: Vec<(u32, u32, u32)>,
    /// Host: its summons for a guest, waiting for the NPC to join (spec 07's follow-up line).
    joins: Vec<Join>,
    /// Host (spec 2026-12-09/07 decision 4): the guests' area words of the sign event, and the (area, load) answers
    /// already logged.
    regions: RegionWords,
    region_lines: Vec<(u32, u32)>,
    /// Guest (same decision): its last area word per area entity (inside, when sent).
    region_sent: HashMap<u32, (bool, Instant)>,
    /// Messages for the player (shown by the tick).
    messages: Vec<&'static str>,
    /// Both (docs/plans/2026-12-09b/04 decision 4): the NPCs summoned from a sign in this session (the host's summon for
    /// a guest, the guest's "summoned" answer), watched for their death; the last watch.
    fellows: Vec<Fellow>,
    fellow_at: Option<Instant>,
}

fn with_signs<R>(f: impl FnOnce(&mut Signs) -> R) -> Option<R> {
    let mut g = SIGNS.lock().ok()?;
    Some(f(g.get_or_insert_with(Signs::default)))
}

fn try_signs<R>(f: impl FnOnce(&mut Signs) -> R) -> Option<R> {
    let mut g = SIGNS.try_lock().ok()?;
    Some(f(g.get_or_insert_with(Signs::default)))
}

/// The role by lobby (pure).
fn role_of(lobby: Option<LobbyState>) -> u8 {
    match lobby {
        Some(LobbyState::Host) => ROLE_HOST,
        Some(LobbyState::Client) => ROLE_GUEST,
        _ => ROLE_NONE,
    }
}

/// The lobby and the lobby word the visitor test `0x1409FA6D0` compares with 6 ([CSSessionManager+0xC]).
fn lobby_now() -> (Option<LobbyState>, u32) {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let sm = s as *const CSSessionManager as usize;
        (Some(crate::session::read(s).lobby_state), peek::<u32>(sm + 0xC))
    })
    .unwrap_or((None, 0))
}

/// The ceremony word (PartyMemberInfo +0x178): None while GameMan or its PartyMemberInfo is null. Read directly, as
/// the party getter `0x14067B5D0` and the visitor test `0x1409FA6D0` read the same fields every frame (review of build
/// 24: a budgeted OS check here asked the OS about once a second for a whole session).
fn ceremony_word() -> Option<u32> {
    let pmi = direct::<usize>(game_man()? + 0xd90)?;
    direct::<u32>(pmi + PMI_CEREMONY)
}

fn player_active() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        w.main_player.as_ref().is_some_and(|p| p.superclass().chr_flags1c8.is_active())
    })
    .unwrap_or(false)
}

/// The highest user-mode address a direct read accepts.
const USER_TOP: usize = 0x7FFF_FFFE_FFFF;

/// Whether a `len`-byte read at `addr` passes the direct reader's checks (pure): not a null object, in user space,
/// aligned to its size (the game's own objects and map nodes are).
fn direct_ok(addr: usize, len: usize) -> bool {
    addr >= 0x10000 && addr.checked_add(len).is_some_and(|end| end <= USER_TOP) && addr.is_multiple_of(len.max(1))
}

/// A value of a game object the game's own code reads on this same thread every frame, read directly (review of build
/// 24): the sign map chain [CSEventMan]+0x60 -> +0x48 -> the map's nodes and signs, which the sign update `0x140700490`
/// walks every frame with no check, and PartyMemberInfo. No OS question (each cost 10 to 35 ms on these PCs, and the
/// shared budget refused walks the host's verdicts and answers depend on); None for a null, misaligned or kernel
/// address. Only ever called on the game thread (the tick, and the game's own calls the tick makes).
fn direct<T: Copy + Default>(addr: usize) -> Option<T> {
    direct_ok(addr, std::mem::size_of::<T>()).then(|| peek::<T>(addr))
}

/// The event sign ctrl (`[CSEventMan]+0x60`).
fn sign_ctrl(base: usize) -> Option<usize> {
    let em = peek::<usize>(base + SIGN_EVENT_MAN_OFFSET);
    direct::<usize>(em + EVENT_MAN_CTRL).filter(|c| *c >= 0x10000)
}

/// The sign manager (the ctrl's +0x48).
fn sign_manager(base: usize) -> Option<usize> {
    direct::<usize>(sign_ctrl(base)? + CTRL_MAN).filter(|m| *m >= 0x10000)
}

/// One NPC sign of the map: (entity, shown byte, the sign).
type MapSign = (u32, bool, usize);

/// The manager's NPC signs, walked in the order the game's update walks them (an MSVC map: the head's left is the first
/// node, a node's +0x19 marks the head), every read [`direct`]. None when a link is null or misaligned or the walk is
/// longer than the map's size (never a budget refusal: the host's verdicts and answers depend on this walk).
fn walk_signs(man: usize) -> Option<Vec<MapSign>> {
    walk_with(man, &|addr, len| match len {
        1 => direct::<u8>(addr).map(u64::from),
        4 => direct::<u32>(addr).map(u64::from),
        _ => direct::<u64>(addr),
    })
}

/// [`walk_signs`] over a reader `rd(addr, len)` (1, 4 or 8 bytes, zero-extended; pure apart from `rd`). Every step is
/// bounded: a map that does not end within its own size (or [`WALK_MAX`]) gives None.
fn walk_with(man: usize, rd: &impl Fn(usize, usize) -> Option<u64>) -> Option<Vec<MapSign>> {
    let ptr = |a: usize| rd(a, 8).map(|v| v as usize).filter(|p| *p >= 0x10000);
    let nil = |n: usize| rd(n + NODE_NIL, 1).map(|b| b != 0);
    let size = rd(man + MAN_SIGN_COUNT, 8)? as usize;
    if size > WALK_MAX {
        return None;
    }
    let head = ptr(man + MAN_HEAD)?;
    let mut node = ptr(head)?;
    let mut out = Vec::new();
    for _ in 0..=size {
        if node == head {
            return Some(out);
        }
        let sign = rd(node + NODE_SIGN, 8)? as usize;
        if sign >= 0x10000 {
            let entity = rd(sign + SIGN_NPC, 4)? as u32;
            if entity != 0 {
                out.push((entity, rd(sign + SIGN_SHOWN_BYTE, 1)? != 0, sign));
            }
        }
        // The in-order successor, as the update `0x140700490` steps.
        let right = ptr(node + NODE_RIGHT)?;
        if !nil(right)? {
            node = right;
            let mut steps = 0;
            loop {
                let left = ptr(node)?;
                if nil(left)? {
                    break;
                }
                node = left;
                steps += 1;
                if steps > WALK_MAX {
                    return None;
                }
            }
        } else {
            let mut parent = ptr(node + NODE_PARENT)?;
            let mut steps = 0;
            while !nil(parent)? && node == ptr(parent + NODE_RIGHT)? {
                node = parent;
                parent = ptr(parent + NODE_PARENT)?;
                steps += 1;
                if steps > WALK_MAX {
                    return None;
                }
            }
            node = parent;
        }
    }
    None
}

/// Whether the game's own character lookup finds NPC `entity` with a character behind it (what the summon
/// dereferences).
fn npc_found(base: usize, entity: u32) -> bool {
    if !CALLS_OK.load(Ordering::Relaxed) {
        return false;
    }
    let wcm = peek::<usize>(base + SIGN_WORLD_CHR_MAN_OFFSET);
    if wcm < 0x10000 {
        return false;
    }
    let id = entity;
    // SAFETY: the byte-checked lookup `0x140508D80(WorldChrMan, &entity)` on the game thread, as the summon calls it; it
    // only reads the character sets.
    let found = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> usize>(base + SIGN_CHR_LOOKUP_OFFSET)(wcm, &id) };
    // The lookup's own result, read as the summon reads it right after the same call (no OS question).
    direct::<usize>(found + 8).is_some_and(|chr| chr >= 0x10000)
}

/// `1`, `0` or `?` (pure).
fn bit_text(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    }
}

/// What the game's own update would write without the force (pure): not busy, the rule, the region.
fn game_says(busy: Option<bool>, rule: Option<bool>, region: Option<bool>) -> &'static str {
    match (busy, rule, region) {
        (Some(false), Some(true), Some(true)) => "shown",
        (Some(_), Some(_), Some(_)) => "hidden",
        _ => "?",
    }
}

/// The context bytes a view line names (read on the caller's own stack).
struct CtxTerms {
    slots: [u32; 3],
    host_term: u8,
    client: u8,
    area: u8,
    pending: u8,
    debug: u8,
}

/// The guest's view line (pure).
#[allow(clippy::too_many_arguments)]
fn view_text(
    entity: u32,
    site: Site,
    terms: (Option<bool>, Option<bool>, Option<bool>),
    ctx: &CtxTerms,
    npc: bool,
    host: Option<(bool, Duration)>,
    forced: bool,
) -> String {
    let (busy, rule, region) = terms;
    let (host_says, age) = ns::host_text(host);
    format!(
        "sign_view: NPC {entity} ({}) - game says {} (busy {}, rule {}, region {}; slots {},{},{}, host-term {}, client {}, area {}, npc {}, pending {}, debug {}); host shows {host_says} ({age} ms); forced {}",
        site.text(),
        game_says(busy, rule, region),
        bit_text(busy),
        bit_text(rule),
        bit_text(region),
        ctx.slots[0],
        ctx.slots[1],
        ctx.slots[2],
        ctx.host_term,
        ctx.client,
        ctx.area,
        u8::from(npc),
        ctx.pending,
        ctx.debug,
        if forced { "y" } else { "n" },
    )
}

fn context_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let slots = crate::hook::stack_slots::<CONTEXT_STACK_SLOTS>(r.rsp);
    let ret = crate::hook::forward_with_stack(r, ori, &slots);
    // Only a session guest, only an NPC sign (r8 = 1, the callers' NPC test); everything else is the original alone.
    if ROLE.load(Ordering::Relaxed) == ROLE_GUEST && r.r8 as u32 == 1 {
        let _ = catch_unwind(AssertUnwindSafe(|| after_context(r)));
    }
    ret as usize
}

/// After the context was built: the force (+0x69 = 1) when the host shows this NPC's sign, and the view line.
fn after_context(r: &Registers) {
    let base = BASE.load(Ordering::Relaxed);
    // The return address on the entry stack (this thread's own stack).
    let ret_rva = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    let Some(site) = ns::context_site(ret_rva) else { return };
    let ctx = r.rcx as usize;
    // Both callers keep the map node in rbx and read the sign from [rbx+0x28] right before the call (landmarks).
    let node = r.rbx as usize;
    if ctx < 0x10000 || node < 0x10000 {
        return;
    }
    let sign = peek::<usize>(node + NODE_SIGN);
    if sign < 0x10000 {
        return;
    }
    let entity = peek::<u32>(sign + SIGN_NPC);
    if entity == 0 {
        return;
    }
    let now = Instant::now();
    let load = crate::world_load::seq();
    let switch = crate::solo_rules::live_guest_npc_signs();
    let (lobby, ceremony) = (LOBBY_WORD.load(Ordering::Relaxed), CEREMONY.load(Ordering::Relaxed));
    // The tick holds the lock only between game calls on this same thread: a busy lock is never met here, and if it
    // were, the sign stays as the game decided this frame.
    let Some((host, forced, log)) = try_signs(|s| {
        let host = s.shown.get(entity, now);
        let forced = ns::force_shown(true, switch, true, true, lobby, ceremony, host);
        let log = crate::door_watch::cap_open(&VIEW_LOGS, VIEW_LOG_MAX)
            && s.view.changed(entity, site, load, forced, host.map(|h| ns::fresh_and_shown(Some(h))));
        (host, forced, log)
    }) else {
        return;
    };
    if log && crate::door_watch::take_line(&VIEW_LOGS, VIEW_LOG_MAX, "sign_watch: sign_view") {
        // Before the force: the game's own verdict.
        let line = view_text(entity, site, game_terms(base, site, ctx, node, sign), &ctx_terms(ctx), true, host, forced);
        log::info!("{line}");
    }
    if forced {
        // SAFETY: the context the original just built on its caller's stack (rcx), which the caller reads next.
        unsafe { ((ctx + CTX_DEBUG) as *mut u8).write_volatile(1) };
    }
}

fn ctx_terms(ctx: usize) -> CtxTerms {
    CtxTerms {
        slots: CTX_SLOTS.map(|o| peek::<u32>(ctx + o)),
        host_term: peek::<u8>(ctx + CTX_HOST_TERM),
        client: peek::<u8>(ctx + CTX_CLIENT),
        area: peek::<u8>(ctx + CTX_AREA),
        pending: peek::<u8>(ctx + CTX_PENDING),
        debug: peek::<u8>(ctx + CTX_DEBUG),
    }
}

/// The busy test, the rule and the region test the caller runs next, for the view line only (the game reads the same
/// objects in the same frame, so no memory question; no OS call). The rule as each site calls it: the update through
/// its wrapper `0x1406F3610`, the touch search through its stub's call of `0x1406F38C0` with ctx+0x21.
fn game_terms(base: usize, site: Site, ctx: usize, node: usize, sign: usize) -> (Option<bool>, Option<bool>, Option<bool>) {
    let sos = peek::<usize>(base + SIGN_SOS_DB_OFFSET);
    let inner = if sos >= 0x10000 { peek::<usize>(sos + 0x68) } else { 0 };
    let busy = (inner >= 0x10000).then(|| peek::<u64>(inner + 0x30) != 0 || peek::<u64>(inner + 0x48) != 0);
    if !CALLS_OK.load(Ordering::Relaxed) {
        return (busy, None, None);
    }
    let rule = match site {
        // SAFETY: the byte-checked rule wrapper `0x1406F3610(ctx, &sign type)` (it writes only its home slots; its out
        // pointer is null) on the context the original just built, as the update calls it next.
        Site::Update => unsafe {
            std::mem::transmute::<usize, extern "win64" fn(usize, usize) -> u8>(base + SIGN_RULE_OFFSET)(ctx, sign + SIGN_TYPE) != 0
        },
        // SAFETY: the byte-checked rule `0x1406F38C0` (the wrapper's own tail, so the same writes) with the arguments
        // the touch search's stub passes: the context, &sign type, ctx+0x21 and a null out pointer.
        Site::TouchSearch => unsafe {
            let byte = peek::<u8>(ctx + CTX_TOUCH_RULE_BYTE);
            std::mem::transmute::<usize, extern "win64" fn(usize, usize, u64, usize) -> u8>(base + SIGN_RULE_CORE_OFFSET)(
                ctx,
                sign + SIGN_TYPE,
                u64::from(byte),
                0,
            ) != 0
        },
    };
    // The region test asserts on a null CSEventMan: called only with one (the update calls it in the same frame).
    let region = (peek::<usize>(base + SIGN_EVENT_MAN_OFFSET) >= 0x10000).then(|| {
        // SAFETY: the byte-checked region test `0x1406FCD00(&node+0x28)`, as both callers pass it.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + SIGN_REGION_OFFSET)(node + NODE_SIGN) != 0 }
    });
    (busy, Some(rule), region)
}

/// The next request nonce (pure): the first one of a process is seeded from its id and the clock, so two guests of one
/// host (who both hear every answer) do not share a nonce; then one up, never 0.
fn next_nonce(last: u32, pid: u32, nanos: u32) -> u32 {
    let next = if last == 0 { pid.wrapping_mul(0x9E37_79B1) ^ nanos } else { last.wrapping_add(1) };
    if next == 0 { 1 } else { next }
}

/// The guest's touch of a gold sign (the summon hook, before the original): sent to the host, the guest's own summon
/// not run. Some(return value) when handled; None runs the original.
fn guest_touch(r: &Registers) -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let caller_rva = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    if caller_rva != RET_TOUCH {
        return None;
    }
    // The touch passes a sign it just looked up; the summon reads +0x234 at once (trusted, module note).
    let entity = peek::<u32>(r.rdx as usize + SIGN_NPC);
    let role = ROLE.load(Ordering::Relaxed);
    if !ns::forward_touch(role == ROLE_GUEST, role != ROLE_NONE, crate::solo_rules::live_guest_npc_signs(), entity != 0, caller_rva) {
        return None;
    }
    let now = Instant::now();
    // Research 1: the touch handler ignores the summon's return value; 0 is the party-full path's "nothing happened".
    let sent = try_signs(|s| {
        if s.asking.is_some_and(|a| !a.overdue(now)) {
            return false;
        }
        s.nonce = next_nonce(s.nonce, std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()));
        s.asking = Some(Asking { entity, nonce: s.nonce, at: now });
        // Spec 2026-12-09/07 decision 1: no "Summoning..." of ours; the request names this player's block.
        crate::progress::report(KIND_SIGN_SUMMON, entity, ns::encode_request(own_block().unwrap_or(0), s.nonce));
        true
    });
    if sent == Some(true) {
        // The game's own 4058 text comes right after this touch (build 25: 0.03 ms later); it is let through once.
        crate::coop_messages::let_next_through(TOUCH_TEXT_WINDOW, "the game's summon text");
        if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
            log::info!("sign_summon: guest touch NPC {entity} -> request sent");
        }
    }
    Some(0)
}

fn delete_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    if ROLE.load(Ordering::Relaxed) == ROLE_HOST && crate::solo_rules::live_guest_npc_signs() {
        let _ = catch_unwind(AssertUnwindSafe(|| host_deleted(r)));
    }
    // SAFETY: ilhook's trampoline of `0x1406FD8A0` (sign manager, &entity): register arguments only.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// The host's script deleted a sign (2003[82]): a guest's copy goes too.
fn host_deleted(r: &Registers) {
    let base = BASE.load(Ordering::Relaxed);
    if peek::<usize>(r.rsp as usize).wrapping_sub(base) != RET_DELETE_FROM_SCRIPT {
        return;
    }
    // The handler's own local (`lea rdx, [rsp+0x68]`, landmark).
    let entity = peek::<u32>(r.rdx as usize);
    if entity == 0 {
        return;
    }
    let send = try_signs(|s| {
        s.placed_here.remove(&entity);
        s.publisher.asked(Instant::now())
    })
    .unwrap_or(false);
    if send {
        crate::progress::report(KIND_SIGN_GONE, entity, GONE_SCRIPT.to_string());
    }
    if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
        log::info!("sign_mirror: the host's script deleted NPC {entity}'s sign (sent: {send})");
    }
}

/// The host's script placed a sign (the add hook, after the original): kept for a guest's ask and sent.
fn host_placed(r: &Registers, slots: &[u64; ADD_STACK_SLOTS]) {
    let base = BASE.load(Ordering::Relaxed);
    if peek::<usize>(r.rsp as usize).wrapping_sub(base) != RET_ADD_FROM_SCRIPT || !handler_locals(r.rsp, r.r8, r.r9) {
        return;
    }
    let (entity, region) = (peek::<u32>(r.r8 as usize), peek::<u32>(r.r9 as usize));
    if entity == 0 {
        return;
    }
    let a = placed_args(r.rdx, Some(entity), Some(region), slots);
    let p = SignPlaced { sign_type: a.sign_type, region, summon_flag: a.summon_flag, block: a.block, dismiss_flag: a.dismiss_flag, byte: a.byte };
    let send = try_signs(|s| {
        if s.placed_here.len() < HOST_PLACED_MAX || s.placed_here.contains_key(&entity) {
            s.placed_here.insert(entity, p);
        }
        s.publisher.asked(Instant::now())
    })
    .unwrap_or(false);
    if send {
        crate::progress::report(KIND_SIGN_PLACED, entity, p.encode());
    }
}

/// From flag_sync: kinds 57-61, 73 and 74 (game thread).
pub(crate) fn on_progress(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    let role = role_of(lobby);
    let now = Instant::now();
    let _ = with_signs(|s| match e.kind {
        KIND_SIGN_SHOWN if role == ROLE_HOST && e.who == ns::ASK => {
            s.publisher.ask(now);
            s.full_due = true;
        }
        KIND_SIGN_SHOWN if role == ROLE_GUEST => {
            for (entity, _, shown) in ns::decode_shown(&e.who).unwrap_or_default() {
                s.shown.note(entity, shown, now);
            }
        }
        // Spec 2026-12-09/07 decision 3: the host's availability stands for its verdict (same map, same force rule).
        KIND_SIGN_AVAILABLE if role == ROLE_GUEST => {
            for (entity, block, available) in ns::decode_shown(&e.who).unwrap_or_default() {
                let was = ns::fresh_and_shown(s.shown.get(entity, now));
                s.shown.note(entity, available, now);
                if available && !was && crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_available") {
                    log::info!(
                        "sign_watch: guest shows NPC {entity} sign: host says available (sign block {block:#x}; host {} from this player)",
                        others_text()
                    );
                }
            }
        }
        // Same spec, decision 4: a guest's own area test of the sign event.
        KIND_REGION_IN if role == ROLE_HOST => {
            if let Some((inside, block)) = ns::parse_region_word(&e.who) {
                s.regions.note(e.id, e.from, inside, block, now);
            }
        }
        KIND_SIGN_SUMMON if role == ROLE_HOST => {
            if let Some((block, nonce)) = ns::decode_request(&e.who)
                && s.requests.len() < REQUESTS_MAX
            {
                s.requests.push((e.id, nonce, block));
            }
        }
        KIND_SIGN_RESULT if role == ROLE_GUEST => {
            let result = ns::decode_result(&e.who);
            // Any summon the host's game ran (another guest's request, the host's own touch: nonce 0) names a later
            // gone line's reason.
            if let Some((Summon::Summoned, _, _, _)) = result {
                s.watched.summoned(e.id, now);
            }
            if let Some((r, nonce, _, _)) = result
                && let Some(a) = s.asking
                && a.answered_by(e.id, nonce)
            {
                s.asking = None;
                // Spec 2026-12-09/07 decision 1: a summon gets no text of ours; the game's own "summoned as a
                // cooperator" row (build 25: 10 s later, as the NPC arrived) is let through once.
                if let Some(m) = r.message() {
                    s.messages.push(m);
                }
                if r == Summon::Summoned {
                    crate::coop_messages::let_next_through(JOINED_TEXT_WINDOW, "the game's summoned text");
                    add_fellow(&mut s.fellows, e.id, now);
                }
                if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
                    log::info!("sign_summon: result {} after {} ms (NPC {})", r.text(), now.saturating_duration_since(a.at).as_millis(), e.id);
                }
            }
        }
        KIND_SIGN_PLACED if role == ROLE_GUEST => {
            if let Some(p) = SignPlaced::decode(&e.who) {
                s.mirror.placed(e.id, p);
            }
        }
        // Forgotten either way; a copy this game added is deleted by the tick.
        KIND_SIGN_GONE if role == ROLE_GUEST => {
            if e.who == GONE_SCRIPT {
                s.watched.script_gone(e.id, now);
            }
            let added_load = s.mirror.added.get(&e.id).copied();
            if s.mirror.gone(e.id)
                && let Some(added_load) = added_load
            {
                // Its own deleted line says it; no gone line for a copy this game deletes itself.
                s.watched.forget(e.id);
                s.to_delete.push((e.id, added_load));
            }
        }
        _ => {}
    });
}

/// Every frame on the game thread: the role for the hooks; the host's verdicts and answers; the guest's ask, its
/// request's time-out, its field-sign copies; the player's messages.
pub fn tick() {
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let base = BASE.load(Ordering::Relaxed);
    let (lobby, word) = lobby_now();
    let role = role_of(lobby);
    ROLE.store(role, Ordering::Relaxed);
    LOBBY_WORD.store(word, Ordering::Relaxed);
    // Nothing of the gold signs is hooked (guest_npc_signs off at start, or a landmark differed): no reads at all.
    if !CONTEXT_HOOKED.load(Ordering::Relaxed) {
        return;
    }
    let switch = crate::solo_rules::live_guest_npc_signs();
    // Only a guest with the switch on forces signs: only then is the ceremony word read (directly, as the game does).
    if role != ROLE_GUEST || !switch {
        CEREMONY.store(false, Ordering::Relaxed);
    } else if let Some(w) = ceremony_word() {
        CEREMONY.store(w != 0, Ordering::Relaxed);
    }
    let now = Instant::now();
    let load = crate::world_load::seq();
    let active = player_active();
    let (messages, left) = with_signs(|s| {
        let mut left = Vec::new();
        if s.role != role {
            // The guest left (review of build 24): its copies of the host's field signs go before anything resets
            // this game's world (the in-place leave waits two frames with no session, then switches the world).
            if s.role == ROLE_GUEST {
                left = s.mirror.added.iter().map(|(e, l)| (*e, *l)).collect();
                // A delete still waiting for an active frame goes with them.
                left.extend(s.to_delete.iter().copied());
                left.sort_unstable();
            }
            let nonce = s.nonce;
            *s = Signs { role, nonce, ..Signs::default() };
        }
        (std::mem::take(&mut s.messages), left)
    })
    .unwrap_or_default();
    for m in messages {
        crate::coop_messages::show(m);
    }
    if !left.is_empty() {
        delete_on_leave(base, &left, active, load);
    }
    match role {
        ROLE_GUEST => guest_frame(base, switch, active, now, load),
        ROLE_HOST => host_frame(base, switch, active, now, load),
        _ => {}
    }
    if role != ROLE_NONE && switch && crate::solo_rules::live_npc_sign_anywhere() {
        watch_fellows(now);
    }
}

fn guest_frame(base: usize, switch: bool, active: bool, now: Instant, load: u32) {
    let (ask, overdue, mirror_due, deletes) = with_signs(|s| {
        // Once per load (at most every 5 s) and every 30 s while in the session: the host's ask runs out 75 s after the
        // last one (review of build 24), so a host whose build 24 guest left stops sending.
        let ask = switch && active && ns::ask_due(s.asked_at.map(|t| now.saturating_duration_since(t)), s.asked_load != Some(load));
        if ask {
            s.asked_at = Some(now);
            s.asked_load = Some(load);
        }
        let overdue = s.asking.filter(|a| a.overdue(now));
        if overdue.is_some() {
            s.asking = None;
            s.messages.push(ns::MSG_NO_ANSWER);
        }
        // The map is walked only with something to watch or add: a host verdict came, a placement waits, a copy or a
        // watched sign exists.
        let work = !s.shown.is_empty() || !s.mirror.pending.is_empty() || !s.mirror.added.is_empty() || !s.watched.is_empty();
        let mirror_due = switch && active && work && s.mirror_at.is_none_or(|t| now.saturating_duration_since(t) >= MIRROR_EVERY);
        if mirror_due {
            s.mirror_at = Some(now);
        }
        // A copy is deleted only while the player is active (review of spec 07: the host's gone can come while this
        // game is still loading); the list waits for that frame.
        let deletes = if active { std::mem::take(&mut s.to_delete) } else { Vec::new() };
        (ask, overdue, mirror_due, deletes)
    })
    .unwrap_or((false, None, false, Vec::new()));
    if ask {
        crate::progress::report(KIND_SIGN_SHOWN, 0, ns::ASK.to_string());
    }
    if let Some(a) = overdue
        && crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon")
    {
        log::info!("sign_summon: result none after {} ms (NPC {}): the host did not answer", ns::ANSWER_WAIT.as_millis(), a.entity);
    }
    if !deletes.is_empty() {
        let present = sign_manager(base).and_then(walk_signs);
        let mut wait = Vec::new();
        for (entity, added_load) in deletes {
            let here = present.as_ref().map(|list| list.iter().any(|(e, _, _)| *e == entity));
            match delete_step(active, added_load, load, here) {
                DeleteStep::Delete => {
                    let _ = delete_copy(base, entity, "the host's script deleted its sign");
                }
                DeleteStep::Wait => wait.push((entity, added_load)),
                DeleteStep::Drop(why) => {
                    if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
                        log::info!("sign_mirror: NPC {entity}'s copy not deleted ({why})");
                    }
                }
            }
        }
        if !wait.is_empty() {
            let _ = with_signs(|s| s.to_delete.extend(wait));
        }
    }
    if mirror_due && CALLS_OK.load(Ordering::Relaxed) {
        mirror_step(base, load, now);
    }
}

/// The guest deletes a copy it added, through the game's 2003[82] thunk (it deletes the first sign of that NPC); one
/// line with `why`. False when the ctrl or the calls are missing (nothing called).
fn delete_copy(base: usize, entity: u32, why: &str) -> bool {
    if !CALLS_OK.load(Ordering::Relaxed) {
        return false;
    }
    let Some(ctrl) = sign_ctrl(base) else { return false };
    let id = entity;
    // SAFETY: the byte-checked 2003[82] thunk `0x14060BF20(ctrl, &entity)` on the game thread, with the ctrl the game's
    // own handler passes; it deletes the first sign of that NPC (the copy this game added).
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32)>(base + SIGN_DELETE_THUNK_OFFSET)(ctrl, &id) };
    if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
        log::info!("sign_mirror: deleted NPC {entity} ({why})");
    }
    true
}

/// The guest left the session (review of build 24): its copies of the host's field signs are deleted on the first frame
/// its lobby is not Client, while its world is still the host's (the in-place leave switches it two frames later at
/// the earliest), so no host sign stays in its own world. A copy not deleted (a load running, the calls not charted)
/// is named.
fn delete_on_leave(base: usize, entities: &[(u32, u32)], active: bool, load: u32) {
    let present = if active { sign_manager(base).and_then(walk_signs) } else { None };
    for &(entity, added_load) in entities {
        let here = present.as_ref().map(|list| list.iter().any(|(e, _, _)| *e == entity));
        let why = match delete_step(active, added_load, load, here) {
            DeleteStep::Delete if delete_copy(base, entity, "the session ended") => continue,
            DeleteStep::Delete => "no sign ctrl or the calls differ",
            DeleteStep::Wait if active => "this game's sign map could not be read",
            DeleteStep::Wait => "the player is not active (a load)",
            DeleteStep::Drop(why) => why,
        };
        if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
            log::info!("sign_mirror: NPC {entity}'s copy not deleted at the session's end ({why})");
        }
    }
}

/// What to do with a copy this game added, which the host's gone (or the session's end) says to delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeleteStep {
    /// Not now: the player is not active (a load), or this game's sign map could not be read.
    Wait,
    Delete,
    /// Never: the copy is already gone, and the game's delete (the first sign of that NPC) could take another sign.
    Drop(&'static str),
}

/// The step for one copy (pure; review of spec 07): only while the player is active, only in the load the copy was
/// added in (a load since cleared it; a sign of that NPC now in the map is this game's own, which the delete would
/// take), and only while a sign of that NPC is still in the map.
fn delete_step(active: bool, added_load: u32, load: u32, present: Option<bool>) -> DeleteStep {
    if !active {
        DeleteStep::Wait
    } else if added_load != load {
        DeleteStep::Drop("a load since it was added cleared it")
    } else {
        match present {
            Some(true) => DeleteStep::Delete,
            Some(false) => DeleteStep::Drop("it is no longer in this game's map"),
            None => DeleteStep::Wait,
        }
    }
}

/// The guest's map, once a second: the end of every watched sign (a host verdict names it, or this game added it),
/// then the waiting placements tried.
fn mirror_step(base: usize, load: u32, now: Instant) {
    let Some(man) = sign_manager(base) else { return };
    let Some(present) = walk_signs(man) else { return };
    let has = |list: &[MapSign], e: u32| list.iter().any(|(x, _, _)| *x == e);
    let entities: Vec<u32> = present.iter().map(|(e, _, _)| *e).collect();
    let (lost, candidates) = with_signs(|s| {
        // The copies this game added count from their own load; the signs a host verdict names from now.
        for (e, at) in &s.mirror.added {
            s.watched.seen_since(*e, *at);
        }
        for e in &entities {
            if s.shown.get(*e, now).is_some() || s.mirror.added.contains_key(e) {
                s.watched.seen(*e, load);
            }
        }
        let shown = &s.shown;
        let lost: Vec<(u32, &'static str, bool)> = s
            .watched
            .lost(&entities, load, now, |e| shown.get(e, now))
            .into_iter()
            .map(|(e, why)| (e, why, s.mirror.copy_lost(e, load).is_some()))
            .collect();
        let candidates: Vec<(u32, SignPlaced)> =
            s.mirror.pending.iter().filter(|(e, _)| s.mirror.may_try(**e, load)).map(|(e, p)| (*e, *p)).collect();
        (lost, candidates)
    })
    .unwrap_or_default();
    for (entity, why, copy) in lost {
        if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
            let whose = if copy { "added by this game" } else { "not added by this game" };
            log::info!("sign_watch: guest copy of NPC {entity} gone ({why}; {whose}) at L{load}");
        }
    }
    if candidates.is_empty() {
        return;
    }
    if !crate::instant_join::loaded_blocks_checked(base) {
        return;
    }
    let blocks = crate::instant_join::loaded_blocks(base);
    for (entity, p) in candidates {
        let exists = has(&present, entity);
        let block_loaded = blocks.contains(&p.block);
        let npc = !exists && block_loaded && npc_found(base, entity);
        if let Some(why) = ns::add_refusal(block_loaded, npc, exists) {
            // Once per placement and reason (review of build 24: once a load spent the session's cap on a boss sign
            // this game holds anyway).
            let first = with_signs(|s| s.mirror.first_refusal(entity, why)).unwrap_or(false);
            if first && crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
                log::info!("sign_mirror: refused({why}) NPC {entity} block {:#x}", p.block);
            }
            continue;
        }
        if !ns::may_add_copy(block_loaded, npc, exists) {
            continue;
        }
        let added = add_copy(base, entity, &p);
        let _ = with_signs(|s| s.mirror.tried(entity, load, added));
        if crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
            if added {
                log::info!("sign_mirror: added NPC {entity} block {:#x}", p.block);
            } else {
                log::info!("sign_mirror: refused(the game's add made no sign) NPC {entity} block {:#x}", p.block);
            }
        }
    }
}

/// The guest adds its own copy of a field sign through the game's add, as the 2003[25] handler calls it; whether the
/// sign is in the map afterwards.
fn add_copy(base: usize, entity: u32, p: &SignPlaced) -> bool {
    let Some(ctrl) = sign_ctrl(base) else { return false };
    let (id, region) = (entity, p.region);
    type Add = extern "win64" fn(usize, u64, *const u32, *const u32, u64, u64, u64, u64);
    // The summon hook skips the add-time summon while this is set (this thread only).
    MIRROR_ADDING.with(|a| a.set(true));
    // SAFETY: the byte-checked add `0x14060BA50` (its entry is our add hook, which forwards all eight arguments) on the
    // game thread with the handler's eight arguments: the ctrl, the type, &entity, &region, the summon flag, the block,
    // the dismiss flag and the byte. It looks the NPC up itself and refuses a duplicate.
    unsafe {
        std::mem::transmute::<usize, Add>(base + SIGN_ADD_OFFSET)(
            ctrl,
            u64::from(p.sign_type),
            &id,
            &region,
            u64::from(p.summon_flag),
            u64::from(p.block),
            u64::from(p.dismiss_flag),
            u64::from(p.byte),
        )
    };
    MIRROR_ADDING.with(|a| a.set(false));
    sign_manager(base).and_then(walk_signs).is_some_and(|list| list.iter().any(|(e, _, _)| *e == entity))
}

fn host_frame(base: usize, switch: bool, active: bool, now: Instant, load: u32) {
    let requests = with_signs(|s| std::mem::take(&mut s.requests)).unwrap_or_default();
    for (entity, nonce, block) in requests {
        if switch {
            answer_request(base, entity, nonce, block, active);
        } else if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
            log::info!("sign_summon: request NPC {entity} from a guest not answered (guest_npc_signs off)");
        }
    }
    follow_joins(base, now);
    // Only while a build 24 guest asked in the last 75 s (review of build 24: no walk, no line, nothing sent for a
    // session with no such guest).
    let due = switch
        && active
        && with_signs(|s| {
            let due = s.publisher.asked(now) && s.host_read_at.is_none_or(|t| now.saturating_duration_since(t) >= ns::HOST_EVERY);
            if due {
                s.host_read_at = Some(now);
            }
            due
        })
        .unwrap_or(false);
    if !due {
        return;
    }
    let Some(man) = sign_manager(base) else { return };
    let Some(list) = walk_signs(man) else { return };
    // Spec 2026-12-09/07 decision 3 (`npc_sign_anywhere`): each sign's verdict for a guest is its availability (in the
    // map, room in the party, not asked), read as the summon reads them; off: the host's own shown byte (build 25).
    let anywhere = crate::solo_rules::live_npc_sign_anywhere();
    let (party_now, limit_now) = if anywhere { (party_count(true), party_limit(true)) } else { (None, None) };
    let verdicts: Vec<bool> = list
        .iter()
        .map(|(_, shown, sign)| {
            if !anywhere {
                return *shown;
            }
            let asked = if walks_asked(party_now, limit_now) { get::<u32>(true, *sign).and_then(|id| asked_before(true, man, id)) } else { None };
            ns::available(true, party_now, limit_now, asked)
        })
        .collect();
    let (changes, send, placed, gone) = with_signs(|s| {
        // A placement of the host's script that is no longer in the host's map (a world reset or a load cleared it, a
        // summon took it): the guest's copy goes too (Part A of the review of build 24; the host's script sends it
        // again when it places the sign again).
        let mut gone: Vec<u32> = s.placed_here.keys().filter(|e| !list.iter().any(|(x, _, _)| x == *e)).copied().collect();
        gone.sort_unstable();
        for e in &gone {
            s.placed_here.remove(e);
        }
        let current: Vec<(u32, u32, bool)> =
            list.iter().zip(&verdicts).map(|((e, _, _), v)| (*e, s.placed_here.get(e).map_or(0, |p| p.block), *v)).collect();
        let changes = s.publisher.changes(&current);
        let full = s.full_due || s.host_load != load;
        let send = s.publisher.to_send(&current, &changes, full, now);
        let placed: Vec<(u32, SignPlaced)> = if full { s.placed_here.iter().map(|(e, p)| (*e, *p)).collect() } else { Vec::new() };
        if full {
            s.full_due = false;
            s.host_load = load;
        }
        (changes, send, placed, gone)
    })
    .unwrap_or_default();
    if !changes.is_empty() {
        let (party, limit) = (party_count(true), party_limit(true));
        for (e, _, shown) in &changes {
            if crate::door_watch::take_line(&HOST_LOGS, HOST_LOG_MAX, "sign_watch: host sign_view") {
                if anywhere {
                    log::info!("sign_watch: host NPC {e} sign available {} for a guest (party {}/{})", yn(Some(*shown)), opt_text(party), opt_text(limit));
                } else {
                    log::info!("{}", ns::host_line(*e, *shown, party, limit));
                }
            }
        }
    }
    let kind = if anywhere { KIND_SIGN_AVAILABLE } else { KIND_SIGN_SHOWN };
    for (n, text) in ns::shown_messages(&send) {
        crate::progress::report(kind, n, text);
    }
    for (e, p) in placed {
        crate::progress::report(KIND_SIGN_PLACED, e, p.encode());
    }
    for e in &gone {
        crate::progress::report(KIND_SIGN_GONE, *e, GONE_MAP.to_string());
    }
    // One line a walk, however many went.
    if !gone.is_empty() && crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_mirror") {
        let list = gone.iter().map(|e| e.to_string()).collect::<Vec<_>>().join(", ");
        log::info!("sign_mirror: the host's placed signs of NPC {list} are no longer in its map at L{load} (gone sent)");
    }
}

/// The host answers a guest's touch: its game summons from its own sign through `0x1406F8DB0` when the game's own
/// tests (party limit, asked list) would. For an NPC sign the summon has no refusal after those two tests (static,
/// PORT item 135), so the answer is what the call does; the party count is not raised within the call (the live probe
/// line: "party 2/6 ... party then 2"), so it cannot be read back.
fn answer_request(base: usize, entity: u32, nonce: u32, block: u32, active: bool) {
    let alive = crate::solo_rules::player_alive();
    let scene = crate::cutscene_watch::scene_busy();
    let ready = active && alive == Some(true) && !scene;
    let man = sign_manager(base);
    // A walk that could not finish is "busy", never "no sign" (review of build 24).
    let walked = man.and_then(walk_signs);
    let found = walked.as_ref().and_then(|list| list.iter().find(|(e, _, _)| *e == entity).map(|(_, shown, s)| (*shown, *s)));
    let sign = found.map(|(_, s)| s);
    // Its own game must show the sign now (review of build 24: its own player could not touch a hidden one either);
    // spec 2026-12-09/07 decision 2 (`npc_sign_anywhere`): not for a guest's request (research R2: the summon reads no
    // player position or range).
    let shown = found.is_some_and(|(shown, _)| shown);
    let anywhere = crate::solo_rules::live_npc_sign_anywhere();
    let npc = ready && (shown || anywhere) && found.is_some() && npc_found(base, entity);
    // The summon's own reads, read as it reads them (module note): GameMan's PartyMemberInfo, the session limit, the
    // asked list of the manager just walked (below the limit), the id of a sign of its map.
    let (party, limit) = (party_count(true), party_limit(true));
    let asked = match (man, sign) {
        (Some(m), Some(s)) if walks_asked(party, limit) => get::<u32>(true, s).and_then(|id| asked_before(true, m, id)),
        _ => None,
    };
    let answer = ns::host_answer(ready && walked.is_some(), sign.is_some(), shown, !anywhere, npc, party, limit, asked);
    let mut summoned = false;
    if answer == Summon::Summoned
        && let (Some(m), Some(s)) = (man, sign)
    {
        // The sign's summon flag, read before the call (the follow-up line waits for it).
        let flag = get::<u32>(true, s + SIGN_SUMMON_FLAG).unwrap_or(0);
        // SAFETY: the byte-checked summon `0x1406F8DB0(sign manager, sign)` on the game thread with this game's own
        // manager and a sign of its map (the NPC found by the lookup the summon dereferences); its own tests decide.
        // The SIGNS lock is not held here (host_frame took the requests first); the summon hook leaves a caller that
        // is not the touch alone before it takes any lock (PORT item 149, research 2).
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, usize)>(base + SIGN_SUMMON_ENTRY_OFFSET)(m, s) };
        let _ = with_signs(|st| {
            if st.joins.len() < REQUESTS_MAX {
                st.joins.push(Join { entity, flag, party, at: Instant::now() });
            }
            add_fellow(&mut st.fellows, entity, Instant::now());
        });
        summoned = true;
        // docs/plans/2026-12-09b/04 decision 3: the game's "summoned as a cooperator" row reaches the host too (build 26:
        // 10 s after the summon, hidden); inside npc_sign_anywhere's behaviour (this path runs with guest_npc_signs on).
        if anywhere {
            crate::coop_messages::let_next_through(JOINED_TEXT_WINDOW, "the game's summoned text (a guest's summon)");
        }
    }
    crate::progress::report(KIND_SIGN_RESULT, entity, ns::encode_result(answer, nonce, party, limit));
    if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
        // The block the guest named, else the one the host's own script placed the sign in.
        let host_block = if block != 0 { Some(block) } else { with_signs(|s| s.placed_here.get(&entity).map(|p| p.block)).flatten() };
        // Only while ready (review of spec 07): the block list is a game call, never made for a log line during a load.
        let loaded = host_block.filter(|_| ready).and_then(|b| {
            crate::instant_join::loaded_blocks_checked(base).then(|| crate::instant_join::loaded_blocks(base).contains(&b))
        });
        let facts = RequestFacts {
            entity,
            answer: answer.text(),
            party,
            limit,
            alive,
            active,
            scene,
            walked: walked.is_some(),
            sign: sign.is_some(),
            shown,
            npc,
            calls: CALLS_OK.load(Ordering::Relaxed),
            block: host_block,
            loaded,
            need_shown: !anywhere,
            apart: others_text(),
        };
        log::info!("{}", request_line(&facts));
        if summoned {
            log::info!("sign_summon: summoned NPC {entity} for a guest (party {}/{})", opt_text(party), opt_text(limit));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// A guest's NPC sign without the host near (docs/plans/2026-12-09/07-guest-signs-without-the-host.md, PORT item 164,
// live switch `npc_sign_anywhere`, decision 4). Research R1: the sign event 90005780 places its sign once its group 1
// holds: a flag (3[0]), own world (3[26]), the NPC's backread (4[7]) and 3[3] "entity 10000 within 10 m of the event's
// area entity". A guest's copy of the event runs its own tests (build 25: its 3[26] answered 0 at every load), so its
// own 3[3] verdict says whether the guest stands at the sign; the host's test of the same area turns true on a fresh
// guest word (spec 2026-12-09/02's distance pattern, keyed by the area entity because one event id places every sign).

/// A guest's touch opens the filter for the game's 4058 text this long (build 25: queued 0.03 ms after the touch).
const TOUCH_TEXT_WINDOW: Duration = Duration::from_secs(1);
/// A "summoned" answer opens it for the game's "summoned as a cooperator" row this long (build 25: 10 s after).
const JOINED_TEXT_WINDOW: Duration = Duration::from_secs(30);
/// The host's area answer lines kept per session (with their (area, load) memory).
const REGION_LINES_MAX: usize = 32;

/// From solo_rules' distance test hook (`STORY_DISTANCE_TEST`, game thread, after the game's own test; `this` the
/// condition, `event` the asking event): only the sign event's 3[3] rows with entity 10000. On a guest its verdict's
/// edges (and a keepalive while inside) go to the host; on the host a false test turns true while a guest is inside
/// that area by a fresh word.
pub(crate) fn region_test(this: usize, event: usize) {
    if this < 0x10000 || event < 0x10000 || !crate::solo_rules::live_npc_sign_anywhere() || !crate::solo_rules::live_guest_npc_signs() {
        return;
    }
    // Nothing of the gold signs is hooked (guest_npc_signs off at start, or a landmark differed): build 25.
    if !CONTEXT_HOOKED.load(Ordering::Relaxed) {
        return;
    }
    let role = ROLE.load(Ordering::Relaxed);
    if role == ROLE_NONE {
        return;
    }
    let Some((id, _)) = crate::door_watch::event_of(event) else { return };
    if id != ns::SIGN_EVENT {
        return;
    }
    let inside = peek::<u8>(this + 0x29) != 0;
    let Some(row) = unseamless_core::boss_start::distance_row(peek::<u32>(this + 0x2c), peek::<u32>(this + 0x30), peek::<f32>(this + 0x34)).filter(|_| inside)
    else {
        return;
    };
    let verdict = peek::<u8>(this + 0x18) & 1 != 0;
    let now = Instant::now();
    let load = crate::world_load::seq();
    if role == ROLE_GUEST {
        let send = try_signs(|s| {
            let last = s.region_sent.get(&row.other).map(|(v, at)| (*v, now.saturating_duration_since(*at)));
            let send = ns::region_send(last, verdict);
            if let Some(v) = send {
                s.region_sent.insert(row.other, (v, now));
            }
            (send, last.map(|l| l.0))
        });
        let Some((Some(inside), was)) = send else { return };
        let block = own_block().unwrap_or(0);
        crate::progress::report(KIND_REGION_IN, row.other, ns::region_word(inside, block));
        // Edges only (a keepalive is not logged).
        if was != Some(inside) && crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_area") {
            log::info!(
                "sign_watch: guest area test of event {id} entity {} r {:.1} -> {} at L{load} (block {block:#x}) - sent to the host",
                row.other,
                row.radius,
                if inside { "inside" } else { "outside" }
            );
        }
        return;
    }
    if role != ROLE_HOST {
        return;
    }
    let Some((found, first)) = try_signs(|s| {
        let found = s.regions.inside(row.other, now);
        let yes = ns::region_yes(verdict, true, true, id, found.is_some());
        let first = yes && !s.region_lines.contains(&(row.other, load));
        if first {
            if s.region_lines.len() >= REGION_LINES_MAX {
                s.region_lines.remove(0);
            }
            s.region_lines.push((row.other, load));
        }
        (found.filter(|_| yes), first)
    }) else {
        return;
    };
    let Some((from, block, age)) = found else { return };
    let flags = (this + 0x18) as *mut u8;
    // SAFETY: the live condition object the game's own test just evaluated (its flags byte, bit 0 the verdict), as
    // party_view writes it.
    unsafe { flags.write_volatile(flags.read_volatile() | 1) };
    if first && crate::door_watch::take_line(&MIRROR_LOGS, MIRROR_LOG_MAX, "sign_watch: sign_area") {
        log::info!(
            "sign_watch: region {} tested yes for a guest (event {id}, r {:.1}; {} in block {block:#x}, word {} ms old) at L{load}",
            row.other,
            row.radius,
            unseamless_core::diagnostics::peer_tag(from),
            age.as_millis()
        );
    }
}

/// This player's map block (the main player's current block).
fn own_block() -> Option<u32> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| i32::from(p.current_block_id) as u32))
        .flatten()
        .filter(|b| *b != 0 && *b != u32::MAX)
}

/// How far the other players stand from this one (their copies in this game's player set): `3.2 m`, `another chunk`,
/// `?`, several joined by `, `; `nobody` when there is no other player. docs/plans/2026-12-09b/03 decision 3: a copy's
/// block comes from the one copy-block helper (`current_block_id` and `block_position` are kept for the main player
/// only), the place rule is `nearby::same_place`, and the distance is between the two physics positions (one frame:
/// both characters are in this game's physics world).
fn others_text() -> String {
    let texts = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let me = wcm.main_player.as_ref()?;
        let my_block = i32::from(me.current_block_id) as u32;
        let my_pos = me.superclass().chr_flags1c8.is_active().then(|| {
            let p = me.superclass().modules.physics.position;
            [p.0, p.1, p.2]
        });
        let main = me.as_ptr() as usize;
        let set = &wcm.player_chr_set;
        let mut out = Vec::new();
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain reads of its pointer and raw status byte.
            let (chr, status) = unsafe {
                let entry = set.entries.as_ptr().add(i);
                (std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)), std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()))
            };
            let Some(chr) = chr else { continue };
            if chr.as_ptr() as usize == main || status != 4 {
                continue;
            }
            // SAFETY: a PlayerIns of the set at the in-world status; its block fields are part of it, its physics module is
            // read only when the character is active (wired).
            let p = unsafe { chr.as_ref() };
            let their_pos = p.superclass().chr_flags1c8.is_active().then(|| {
                let q = p.superclass().modules.physics.position;
                [q.0, q.1, q.2]
            });
            out.push(match crate::boss_start::copy_block(p) {
                Some(b) if !unseamless_core::nearby::same_place(b, my_block) => "another chunk".to_string(),
                Some(_) => match (my_pos, their_pos) {
                    (Some(a), Some(b)) if unseamless_core::nearby::distance(a, b).is_finite() => format!("{:.1} m", unseamless_core::nearby::distance(a, b)),
                    _ => "?".to_string(),
                },
                None => "?".to_string(),
            });
        }
        Some(out)
    })
    .flatten();
    match texts {
        Some(t) if !t.is_empty() => t.join(", "),
        Some(_) => "nobody".to_string(),
        None => "?".to_string(),
    }
}

/// What the host read for a guest's request (for its line).
struct RequestFacts {
    entity: u32,
    answer: &'static str,
    party: Option<u32>,
    limit: Option<u32>,
    alive: Option<bool>,
    active: bool,
    scene: bool,
    walked: bool,
    sign: bool,
    shown: bool,
    npc: bool,
    calls: bool,
    block: Option<u32>,
    loaded: Option<bool>,
    /// Spec 2026-12-09/07: whether the host's shown byte was needed (`npc_sign_anywhere` off), and how far the host
    /// stands from the guest (the guest's own area test said it is at the sign).
    need_shown: bool,
    apart: String,
}

/// `y`, `n` or `?` (pure).
fn yn(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "y",
        Some(false) => "n",
        None => "?",
    }
}

/// The host's line for a guest's request, naming every input of its answer (pure).
fn request_line(f: &RequestFacts) -> String {
    let ready = f.active && f.alive == Some(true) && !f.scene;
    format!(
        "sign_summon: request NPC {} from a guest -> {} (party {}/{}; ready {} [alive {}, active {}, scene {}], walked {}, sign {}, shown {}{}, npc {}, calls {}, host block {} loaded {}; host {} from the guest)",
        f.entity,
        f.answer,
        opt_text(f.party),
        opt_text(f.limit),
        yn(Some(ready)),
        yn(f.alive),
        yn(Some(f.active)),
        yn(Some(f.scene)),
        yn(Some(f.walked)),
        yn(Some(f.sign)),
        yn(Some(f.shown)),
        if f.need_shown { "" } else { " (not needed)" },
        yn(Some(f.npc)),
        if f.calls { "on" } else { "off" },
        f.block.map_or_else(|| "?".to_string(), |b| format!("{b:#x}")),
        yn(f.loaded),
        f.apart,
    )
}

/// The host's summon for a guest, until the NPC joins or the wait runs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Join {
    entity: u32,
    /// The sign's summon flag (0: not read).
    flag: u32,
    /// The party before the call.
    party: Option<u32>,
    at: Instant,
}

/// How long the host waits for the NPC to join before its "not joined" line.
const JOIN_WAIT: Duration = Duration::from_secs(20);

/// A waiting summon's state this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum JoinStep {
    Wait,
    /// The NPC joined (its summon flag came on, or the party grew) after this many seconds.
    Joined(f32),
    NotJoined,
}

/// The step for one waiting summon (pure): joined once the sign's summon flag is on or the party is larger than before
/// the call; not joined once `JOIN_WAIT` passed without either.
fn join_step(j: &Join, now: Instant, party: Option<u32>, flag_on: Option<bool>) -> JoinStep {
    let grew = matches!((j.party, party), (Some(before), Some(now)) if now > before);
    let waited = now.saturating_duration_since(j.at);
    if flag_on == Some(true) || grew {
        JoinStep::Joined(waited.as_secs_f32())
    } else if waited >= JOIN_WAIT {
        JoinStep::NotJoined
    } else {
        JoinStep::Wait
    }
}

/// Every host frame: the follow-up line of each summon for a guest (capped with the request lines).
fn follow_joins(base: usize, now: Instant) {
    let joins = with_signs(|s| s.joins.clone()).unwrap_or_default();
    if joins.is_empty() {
        return;
    }
    let (party, limit) = (party_count(true), party_limit(true));
    let mut done: Vec<Join> = Vec::new();
    for j in &joins {
        let flag_on = if j.flag == 0 { None } else { crate::flag_sync::read_flag(j.flag) };
        match join_step(j, now, party, flag_on) {
            JoinStep::Wait => continue,
            JoinStep::Joined(secs) => {
                if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
                    log::info!(
                        "sign_summon: NPC {} joined for a guest after {secs:.1} s (party {}/{}, summon flag {} {}; host {} from the guest)",
                        j.entity,
                        opt_text(party),
                        opt_text(limit),
                        j.flag,
                        match flag_on {
                            Some(true) => "on",
                            Some(false) => "off",
                            None => "?",
                        },
                        others_text()
                    );
                }
            }
            JoinStep::NotJoined => {
                if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
                    let shown = sign_manager(base)
                        .and_then(walk_signs)
                        .map(|list| list.iter().any(|(e, shown, _)| *e == j.entity && *shown));
                    log::info!(
                        "sign_summon: NPC {} not joined after {} s (party {}, flag {}, sign shown {})",
                        j.entity,
                        JOIN_WAIT.as_secs(),
                        opt_text(party),
                        match flag_on {
                            Some(true) => "on",
                            Some(false) => "off",
                            None => "?",
                        },
                        yn(shown)
                    );
                }
            }
        }
        done.push(*j);
    }
    let _ = with_signs(|s| remove_done(&mut s.joins, &done));
}

/// Drop the waits that ended (pure; review of spec 07): each by its own start, so a second summon of the same NPC keeps
/// waiting for its own line.
fn remove_done(joins: &mut Vec<Join>, done: &[Join]) {
    joins.retain(|j| !done.contains(j));
}

// ---------------------------------------------------------------------------------------------------------------
// The game's own summon texts on the host (docs/plans/2026-12-09b/04-summon-texts-on-the-host.md, PORT item 173, inside
// live switch `npc_sign_anywhere` with `guest_npc_signs`). Build 26 live: the host hid "Summoning cooperator..." (its
// 4058 from the guest), "... summoned as a cooperator" and "... has died" (05:00:35, about 3 s after the NPC's HP read
// 0): only the guest opened let-through windows. Now the host opens one for each, and both games open one at a summoned
// NPC's death.

/// The guest's touch event (Lua family 0x36, id 4058) that queues "Summoning cooperator..." on the host.
const SUMMON_TEXT_EVENT: (u32, u32) = (0x36, 4058);
/// A summoned NPC's death opens the filter for the game's "<NPC> has died" this long (build 26: 2.5-3.3 s after).
const DEATH_TEXT_WINDOW: Duration = Duration::from_secs(10);
/// The NPCs watched for their death at most, how often, and how long one not found is kept.
const FELLOWS_MAX: usize = 6;
const FELLOW_EVERY: Duration = Duration::from_millis(500);
const FELLOW_GONE: Duration = Duration::from_secs(60);

/// Whether a Lua event read from another game opens the summon-text window (pure, decision 2): inbound, the touch event,
/// this game the host, both switches on.
fn summon_text_window(inbound: bool, family: u32, id: u32, host: bool, signs: bool, anywhere: bool) -> bool {
    inbound && (family, id) == SUMMON_TEXT_EVENT && host && signs && anywhere
}

/// net_trace's Lua event read (game thread, before its own log gate): the guest's 4058 opens the host's window.
pub(crate) fn on_lua_event(inbound: bool, family: u32, id: u32) {
    let host = ROLE.load(Ordering::Relaxed) == ROLE_HOST;
    if summon_text_window(inbound, family, id, host, crate::solo_rules::live_guest_npc_signs(), crate::solo_rules::live_npc_sign_anywhere()) {
        crate::coop_messages::let_next_through(TOUCH_TEXT_WINDOW, "the game's summon text (a guest's touch)");
    }
}

/// One summoned NPC watched for its death.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fellow {
    entity: u32,
    /// Seen alive since the summon (a death edge needs one).
    alive_seen: bool,
    /// Last found.
    last: Instant,
}

/// Watch one more summoned NPC (pure): a known one starts over, a full list drops its oldest.
fn add_fellow(list: &mut Vec<Fellow>, entity: u32, now: Instant) {
    list.retain(|f| f.entity != entity);
    if list.len() >= FELLOWS_MAX {
        list.remove(0);
    }
    list.push(Fellow { entity, alive_seen: false, last: now });
}

/// One watch of a summoned NPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FellowStep {
    Keep,
    /// Seen alive, now dead: the death text's window opens.
    Died,
    /// Not found for [`FELLOW_GONE`] (sent home, the area left): no longer watched.
    Forget,
}

/// The step for one watched NPC (pure): `dead` its state now (None: not found).
fn fellow_step(f: &mut Fellow, dead: Option<bool>, now: Instant) -> FellowStep {
    match dead {
        Some(false) => {
            f.alive_seen = true;
            f.last = now;
            FellowStep::Keep
        }
        Some(true) if f.alive_seen => FellowStep::Died,
        Some(true) => {
            f.last = now;
            FellowStep::Keep
        }
        None if now.saturating_duration_since(f.last) >= FELLOW_GONE => FellowStep::Forget,
        None => FellowStep::Keep,
    }
}

/// Every [`FELLOW_EVERY`]: each summoned NPC's state by its entity id (plain reads, boss_start's lookup); a death opens
/// the window for the game's "<NPC> has died" (decision 4, owner decision 3).
fn watch_fellows(now: Instant) {
    let list = with_signs(|s| {
        if s.fellows.is_empty() || s.fellow_at.is_some_and(|t| now.saturating_duration_since(t) < FELLOW_EVERY) {
            return Vec::new();
        }
        s.fellow_at = Some(now);
        s.fellows.clone()
    })
    .unwrap_or_default();
    if list.is_empty() {
        return;
    }
    let before: Vec<Fellow> = list.clone();
    let mut kept = Vec::with_capacity(list.len());
    for mut f in list {
        // Dead: the death flag, or an active character's HP at 0 (its modules are read only when active).
        let dead = crate::boss_start::with_entity(f.entity, |c| c.chr_flags1c5.death_flag() || (c.chr_flags1c8.is_active() && c.modules.data.hp <= 0));
        match fellow_step(&mut f, dead, now) {
            FellowStep::Keep => kept.push(f),
            FellowStep::Died => {
                crate::coop_messages::let_next_through(DEATH_TEXT_WINDOW, "the game's died text (a summoned NPC)");
                if crate::door_watch::take_line(&SUMMON_LOGS, SUMMON_LOG_MAX, "sign_watch: sign_summon") {
                    log::info!("sign_summon: summoned NPC {} died here - the game's death text is let through", f.entity);
                }
            }
            FellowStep::Forget => {}
        }
    }
    let _ = with_signs(|s| {
        // An entry added (or started over) since the list was taken keeps its new state.
        let fresh: Vec<Fellow> = s.fellows.iter().filter(|f| !before.contains(f)).copied().collect();
        kept.retain(|k| !fresh.iter().any(|f| f.entity == k.entity));
        s.fellows = kept;
        s.fellows.extend(fresh);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-09b/04 decision 2: only the guest's inbound 4058 on the host with both switches opens the window.
    #[test]
    fn the_guests_touch_event_opens_the_hosts_window() {
        assert!(summon_text_window(true, 0x36, 4058, true, true, true));
        assert!(!summon_text_window(false, 0x36, 4058, true, true, true), "this game's own send");
        assert!(!summon_text_window(true, 0x36, 4057, true, true, true));
        assert!(!summon_text_window(true, 0x35, 4058, true, true, true));
        assert!(!summon_text_window(true, 0x36, 4058, false, true, true), "a guest opens its own at the touch");
        assert!(!summon_text_window(true, 0x36, 4058, true, false, true));
        assert!(!summon_text_window(true, 0x36, 4058, true, true, false));
    }

    /// Decision 4: a summoned NPC seen alive and then dead opens the death text's window once; one never seen alive does
    /// not; one not found for a minute is forgotten.
    #[test]
    fn a_summoned_npcs_death_is_seen_once() {
        let t0 = Instant::now();
        let mut list = Vec::new();
        add_fellow(&mut list, 10000716, t0);
        add_fellow(&mut list, 10000716, t0);
        assert_eq!(list.len(), 1, "one entry per NPC");
        let mut f = list[0];
        assert_eq!(fellow_step(&mut f, None, t0 + Duration::from_secs(1)), FellowStep::Keep, "still materialising");
        assert_eq!(fellow_step(&mut f, Some(true), t0 + Duration::from_secs(2)), FellowStep::Keep, "never seen alive");
        assert_eq!(fellow_step(&mut f, Some(false), t0 + Duration::from_secs(3)), FellowStep::Keep);
        assert_eq!(fellow_step(&mut f, Some(true), t0 + Duration::from_secs(60)), FellowStep::Died);
        let mut g = Fellow { entity: 1, alive_seen: true, last: t0 };
        assert_eq!(fellow_step(&mut g, None, t0 + FELLOW_GONE - Duration::from_millis(1)), FellowStep::Keep);
        assert_eq!(fellow_step(&mut g, None, t0 + FELLOW_GONE), FellowStep::Forget);
        for e in 0..FELLOWS_MAX as u32 + 1 {
            add_fellow(&mut list, e, t0);
        }
        assert_eq!(list.len(), FELLOWS_MAX);
        assert!(!list.iter().any(|f| f.entity == 10000716), "the oldest went");
    }

    /// Spec 07 decision 1: every call check whose bytes a hook of this module may take runs before that hook is placed
    /// (build 24 checked the sign add after hooking it). The overlay would read through the hook anyway; the order keeps
    /// the check independent of it.
    #[test]
    fn no_call_check_reads_an_entry_this_module_already_hooked() {
        let at = |step: Step| INSTALL_STEPS.iter().position(|s| *s == step).unwrap();
        let check = at(Step::CheckCalls);
        let mut overlaps = 0;
        for (step, name, offset, len) in HOOKS {
            let end = offset + len.max(crate::hook::HOOK_JUMP_LEN);
            for (call, site, bytes) in CALL_CHECKS {
                if site < end && offset < site + bytes.len() {
                    overlaps += 1;
                    assert!(check < at(step), "{call} is checked after {name} is hooked");
                }
            }
        }
        // The sign add is both a call check and a hook (the build 24 bug); the summon hook starts right after the
        // summon's null test and does not overlap it.
        assert_eq!(overlaps, 1);
        assert_eq!(SIGN_SUMMON_ENTRY_OFFSET + SIGN_SUMMON_ENTRY_PROLOGUE.len(), SIGN_SUMMON_OFFSET);
        // Every step runs once, the check first; every hook has a step.
        assert_eq!(INSTALL_STEPS[0], Step::CheckCalls);
        for (step, name, ..) in HOOKS {
            assert_eq!(INSTALL_STEPS.iter().filter(|s| **s == step).count(), 1);
            assert_eq!(hook_name(step), name);
        }
        assert_eq!(hook_name(Step::CheckCalls), "?");
        assert_eq!(CALL_CHECKS.len(), 13);
    }

    #[test]
    fn the_request_line_names_every_input() {
        let mut f = RequestFacts {
            entity: 10000716,
            answer: "busy",
            party: Some(2),
            limit: Some(6),
            alive: Some(true),
            active: true,
            scene: false,
            walked: true,
            sign: true,
            shown: true,
            npc: false,
            calls: false,
            block: Some(0x1f2a_0000),
            loaded: Some(true),
            need_shown: true,
            apart: "3.2 m".to_string(),
        };
        assert_eq!(
            request_line(&f),
            "sign_summon: request NPC 10000716 from a guest -> busy (party 2/6; ready y [alive y, active y, scene n], walked y, sign y, shown y, npc n, calls off, host block 0x1f2a0000 loaded y; host 3.2 m from the guest)"
        );
        f.answer = "summoned";
        f.npc = true;
        f.calls = true;
        f.alive = None;
        f.party = None;
        f.block = None;
        f.loaded = None;
        f.shown = false;
        f.need_shown = false;
        f.apart = "another chunk".to_string();
        assert_eq!(
            request_line(&f),
            "sign_summon: request NPC 10000716 from a guest -> summoned (party ?/6; ready n [alive ?, active y, scene n], walked y, sign y, shown n (not needed), npc y, calls on, host block ? loaded ?; host another chunk from the guest)"
        );
    }

    #[test]
    fn a_summon_for_a_guest_is_followed_until_it_joins_or_twenty_seconds_pass() {
        let t0 = Instant::now();
        let j = Join { entity: 10000716, flag: 10002164, party: Some(2), at: t0 };
        let later = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(join_step(&j, t0, Some(2), Some(false)), JoinStep::Wait);
        assert_eq!(join_step(&j, later(19), Some(2), None), JoinStep::Wait);
        assert_eq!(join_step(&j, later(10), Some(2), Some(true)), JoinStep::Joined(10.0));
        assert_eq!(join_step(&j, later(4), Some(3), Some(false)), JoinStep::Joined(4.0));
        // A party read that failed is no growth.
        assert_eq!(join_step(&j, later(4), None, Some(false)), JoinStep::Wait);
        assert_eq!(join_step(&j, later(20), Some(2), Some(false)), JoinStep::NotJoined);
        assert_eq!(join_step(&j, later(25), Some(1), None), JoinStep::NotJoined);
        // The flag wins even at the end of the wait.
        assert_eq!(join_step(&j, later(20), Some(2), Some(true)), JoinStep::Joined(20.0));
        assert_eq!((yn(Some(true)), yn(Some(false)), yn(None)), ("y", "n", "?"));
    }

    /// Review of spec 07: a second summon of the same NPC keeps its own wait when the first one ends.
    #[test]
    fn a_second_summon_of_the_same_npc_keeps_its_own_wait() {
        let t0 = Instant::now();
        let first = Join { entity: 10000716, flag: 10002164, party: Some(2), at: t0 };
        let second = Join { at: t0 + Duration::from_secs(15), ..first };
        let other = Join { entity: 10000717, ..first };
        let mut joins = vec![first, second, other];
        // At 20 s the first ran out; the second waits for its own 20 s.
        let at = t0 + Duration::from_secs(20);
        assert_eq!(join_step(&first, at, Some(2), Some(false)), JoinStep::NotJoined);
        assert_eq!(join_step(&second, at, Some(2), Some(false)), JoinStep::Wait);
        remove_done(&mut joins, &[first, other]);
        assert_eq!(joins, vec![second]);
        // The second call is the one that works: its own line comes.
        assert_eq!(join_step(&joins[0], t0 + Duration::from_secs(22), Some(3), Some(true)), JoinStep::Joined(7.0));
    }

    /// Review of spec 07: a copy is deleted only while the player is active, only in the load it was added in, and only
    /// while a sign of that NPC is still in the map (the game's delete takes the first sign of that NPC).
    #[test]
    fn a_copy_is_deleted_only_while_active_in_its_own_load_and_present() {
        // The host's gone came while this game loads: it waits.
        assert_eq!(delete_step(false, 7, 7, Some(true)), DeleteStep::Wait);
        assert_eq!(delete_step(false, 7, 8, None), DeleteStep::Wait);
        // Active in the same load with the copy there: deleted.
        assert_eq!(delete_step(true, 7, 7, Some(true)), DeleteStep::Delete);
        // A load since the add cleared the copy; a sign of that NPC now is this game's own: never deleted.
        assert!(matches!(delete_step(true, 7, 8, Some(true)), DeleteStep::Drop(_)));
        assert!(matches!(delete_step(true, 7, 8, Some(false)), DeleteStep::Drop(_)));
        // The copy is already gone (a summon took it): nothing to delete.
        assert!(matches!(delete_step(true, 7, 7, Some(false)), DeleteStep::Drop(_)));
        // The map could not be read: try again on a later frame.
        assert_eq!(delete_step(true, 7, 7, None), DeleteStep::Wait);
    }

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

    /// Build 24: the return addresses the hooks key on are the instructions after the charted calls, and the context
    /// bytes the hook and the view line use are the ones the landmarks show.
    #[test]
    fn the_gold_sign_sites_are_the_landmarks_calls() {
        let after_call = |at: usize, bytes: &[u8], from: usize| at + from + bytes[from..].iter().position(|b| *b == 0xE8).unwrap() + 5;
        assert_eq!(ns::CONTEXT_RET_UPDATE, after_call(SIGN_UPDATE_CALL_OFFSET, &SIGN_UPDATE_CALL_PROLOGUE, 0));
        assert_eq!(ns::CONTEXT_RET_TOUCH_SEARCH, after_call(SIGN_SEARCH_CALL_OFFSET, &SIGN_SEARCH_CALL_PROLOGUE, 0));
        assert_eq!(RET_DELETE_FROM_SCRIPT, after_call(SIGN_DELETE_CALL_OFFSET, &SIGN_DELETE_CALL_PROLOGUE, 0));
        assert_eq!(ns::TOUCH_RET, RET_TOUCH);
        assert_eq!(ns::context_site(ns::CONTEXT_RET_UPDATE), Some(Site::Update));
        // Both callers store the stack argument (`mov byte [rsp+0x20], 0`); the hook forwards it and two more slots.
        let store = [0xC6, 0x44, 0x24, 0x20, 0x00];
        for bytes in [&SIGN_UPDATE_CALL_PROLOGUE[..], &SIGN_SEARCH_CALL_PROLOGUE[..]] {
            assert!(bytes.windows(5).any(|w| w == store));
        }
        assert_eq!(CONTEXT_STACK_SLOTS, 3);
        // Both read the sign from [rbx+0x28] and test its +0x234 (the hook reads the same).
        assert!(SIGN_UPDATE_CALL_PROLOGUE.starts_with(&[0x48, 0x8B, 0x43, NODE_SIGN as u8]));
        assert!(SIGN_SEARCH_CALL_PROLOGUE.windows(4).any(|w| w == [0x34, 0x02, 0x00, 0x00]) && SIGN_NPC == 0x234);
        // The builder copies the debug byte to ctx+0x69; the rule's common end tests it.
        assert_eq!(*SIGN_DEBUG_COPY_PROLOGUE.last().unwrap() as usize, CTX_DEBUG);
        assert_eq!(SIGN_FORCE_TEST_PROLOGUE[2] as usize, CTX_DEBUG);
        // The manager delete moves 15 bytes with no relative operand; its `je` follows them.
        assert_eq!(&SIGN_DELETE_PROLOGUE[15..17], &[0x0F, 0x84]);
        // The thunk ends in the relative `jne` to the delete (why the hook is on the delete itself).
        let rel = i32::from_le_bytes(SIGN_DELETE_THUNK_PROLOGUE[9..13].try_into().unwrap());
        assert_eq!((SIGN_DELETE_THUNK_OFFSET as i64 + 13 + rel as i64) as usize, SIGN_DELETE_OFFSET);
        // The summon's lookup call lands on the character lookup.
        let rel = i32::from_le_bytes(SIGN_SUMMON_LOOKUP_PROLOGUE[8..12].try_into().unwrap());
        assert_eq!((SIGN_SUMMON_LOOKUP_OFFSET as i64 + 12 + rel as i64) as usize, SIGN_CHR_LOOKUP_OFFSET);
        // The rip-relative loads name the statics.
        let target = |at: usize, b: &[u8]| (at as i64 + 7 + i32::from_le_bytes(b[3..7].try_into().unwrap()) as i64) as usize;
        assert_eq!(target(SIGN_WCM_LOAD_OFFSET, &SIGN_WCM_LOAD_PROLOGUE), SIGN_WORLD_CHR_MAN_OFFSET);
        assert_eq!(target(SIGN_EVENT_MAN_LOAD_OFFSET, &SIGN_EVENT_MAN_LOAD_PROLOGUE), SIGN_EVENT_MAN_OFFSET);
        assert_eq!(target(SIGN_DELETE_CALL_OFFSET, &SIGN_DELETE_CALL_PROLOGUE), SIGN_EVENT_MAN_OFFSET);
        assert_eq!(SIGN_DELETE_CALL_PROLOGUE[15] as usize, EVENT_MAN_CTRL);
        // The rule thunk jumps to the stub, which passes the same context on.
        let rel = i32::from_le_bytes(SIGN_RULE_THUNK_PROLOGUE[1..5].try_into().unwrap());
        assert_eq!((SIGN_RULE_THUNK_OFFSET as i64 + 5 + rel as i64) as usize, SIGN_RULE_STUB_OFFSET);
    }

    /// Review of build 24: the touch search's view line calls the rule as the touch search's stub does (the wrapper's
    /// tail target, with ctx+0x21 as its byte), not through the update's wrapper.
    #[test]
    fn the_touch_searchs_rule_is_called_as_its_stub_calls_it() {
        // The wrapper ends in `jmp` to the rule body.
        let tail = SIGN_RULE_PROLOGUE.len() - 5;
        assert_eq!(SIGN_RULE_PROLOGUE[tail], 0xE9);
        let rel = i32::from_le_bytes(SIGN_RULE_PROLOGUE[tail + 1..].try_into().unwrap());
        assert_eq!((SIGN_RULE_OFFSET as i64 + SIGN_RULE_PROLOGUE.len() as i64 + rel as i64) as usize, SIGN_RULE_CORE_OFFSET);
        // The wrapper passes ctx+0x24 or ctx+0x21 (`movzx r8d, byte [rbx+..]`); the stub always ctx+0x21.
        let wrapper_bytes = |disp: u8| SIGN_RULE_PROLOGUE.windows(5).any(|w| w == [0x44, 0x0F, 0xB6, 0x43, disp]);
        assert!(wrapper_bytes(0x24) && wrapper_bytes(0x21));
        assert!(SIGN_RULE_STUB_PROLOGUE.windows(5).any(|w| w == [0x44, 0x0F, 0xB6, 0x41, CTX_TOUCH_RULE_BYTE as u8]));
        // The stub hands the touch search's r8 on as r9 (`mov r9, r8`): the touch search passes 0 (a null out pointer).
        assert_eq!(&SIGN_RULE_STUB_PROLOGUE[..3], &[0x4D, 0x8B, 0xC8]);
        // The body takes the byte from r8b and only stores r9 and rdx to its home slots.
        assert!(SIGN_RULE_CORE_PROLOGUE.windows(4).any(|w| w == [0x41, 0x0F, 0xB6, 0xE8]));
        assert_eq!(&SIGN_RULE_CORE_PROLOGUE[3..11], &[0x4C, 0x89, 0x48, 0x20, 0x48, 0x89, 0x50, 0x10]);
    }

    /// Review of build 24: the sign map is read directly (no OS question, no budget), refusing only what can never be
    /// a game object.
    #[test]
    fn direct_reads_refuse_null_kernel_and_misaligned_addresses() {
        assert!(direct_ok(0x7FF6_1234_5000, 8));
        assert!(direct_ok(0x10000, 1));
        assert!(!direct_ok(0x18, 8), "a null object's field");
        assert!(!direct_ok(0xFFFF_8000_0000_0000, 8), "kernel space");
        assert!(!direct_ok(usize::MAX - 3, 8), "wraps");
        assert!(!direct_ok(0x7FF6_1234_5004, 8), "a misaligned pointer");
        assert!(direct_ok(0x7FF6_1234_5004, 4));
        assert!(direct_ok(0x7FF6_1234_5019, 1), "a node's nil byte");
        assert_eq!(direct::<u64>(0x20), None);
    }

    #[test]
    fn a_nonce_is_seeded_per_process_then_counts_up() {
        let a = next_nonce(0, 4100, 123_456);
        let b = next_nonce(0, 7200, 123_456);
        assert_ne!(a, b, "two guests' first nonces differ");
        assert_eq!(next_nonce(a, 4100, 999), a.wrapping_add(1));
        assert_eq!(next_nonce(u32::MAX, 1, 1), 1, "never 0");
        assert_eq!(next_nonce(0, 0, 0), 1);
    }

    #[test]
    fn the_role_follows_the_lobby() {
        assert_eq!(role_of(Some(LobbyState::Host)), ROLE_HOST);
        assert_eq!(role_of(Some(LobbyState::Client)), ROLE_GUEST);
        assert_eq!(role_of(Some(LobbyState::None)), ROLE_NONE);
        assert_eq!(role_of(Some(LobbyState::TryToJoinSession)), ROLE_NONE);
        assert_eq!(role_of(None), ROLE_NONE);
    }

    #[test]
    fn the_view_line_names_the_games_terms_and_the_hosts() {
        assert_eq!(game_says(Some(false), Some(true), Some(true)), "shown");
        assert_eq!(game_says(Some(true), Some(true), Some(true)), "hidden");
        assert_eq!(game_says(Some(false), Some(false), Some(true)), "hidden");
        assert_eq!(game_says(Some(false), Some(true), None), "?");
        let ctx = CtxTerms { slots: [1, 0, 3], host_term: 0, client: 1, area: 2, pending: 0, debug: 0 };
        let line = view_text(10000600, Site::Update, (Some(false), Some(false), None), &ctx, true, Some((true, Duration::from_millis(300))), true);
        assert!(line.starts_with("sign_view: NPC 10000600 (update) - game says ? (busy 0, rule 0, region ?; slots 1,0,3, host-term 0, client 1, area 2, npc 1, pending 0, debug 0); host shows "));
        assert!(line.ends_with("; forced y"));
        let none = view_text(7, Site::TouchSearch, (None, None, None), &ctx, true, None, false);
        assert!(none.contains("(touch search) - game says ?") && none.ends_with("forced n"));
    }

    /// The map walk visits the signs in the update's order (an MSVC map: in-order), skips player signs, and gives up on
    /// a map that does not end within its size.
    #[test]
    fn the_map_walk_follows_the_games_order() {
        use std::collections::HashMap as Mem;
        let (man, head, a, b, c) = (0x10_0000usize, 0x20_0000usize, 0x30_0000usize, 0x40_0000usize, 0x50_0000usize);
        let (sa, sb, sc) = (0x60_0000usize, 0x70_0000usize, 0x80_0000usize);
        let mut m: Mem<usize, u64> = Mem::new();
        let node = |m: &mut Mem<usize, u64>, at: usize, left: usize, parent: usize, right: usize, nil: u8, sign: usize| {
            m.insert(at, left as u64);
            m.insert(at + NODE_PARENT, parent as u64);
            m.insert(at + NODE_RIGHT, right as u64);
            m.insert(at + NODE_NIL, u64::from(nil));
            m.insert(at + NODE_SIGN, sign as u64);
        };
        node(&mut m, head, a, b, c, 1, 0);
        node(&mut m, b, a, head, c, 0, sb);
        node(&mut m, a, head, b, head, 0, sa);
        node(&mut m, c, head, b, head, 0, sc);
        m.insert(man + MAN_HEAD, head as u64);
        m.insert(man + MAN_SIGN_COUNT, 3);
        for (s, e, shown) in [(sa, 10000600u64, 1u64), (sb, 0, 1), (sc, 10000700, 0)] {
            m.insert(s + SIGN_NPC, e);
            m.insert(s + SIGN_SHOWN_BYTE, shown);
        }
        fn rd(mem: &Mem<usize, u64>) -> impl Fn(usize, usize) -> Option<u64> + '_ {
            move |addr, _len| mem.get(&addr).copied()
        }
        let list = walk_with(man, &rd(&m)).unwrap();
        assert_eq!(list, vec![(10000600, true, sa), (10000700, false, sc)]);
        // A size too small for the nodes: None, not a guess.
        m.insert(man + MAN_SIGN_COUNT, 1);
        assert_eq!(walk_with(man, &rd(&m)), None);
        m.insert(man + MAN_SIGN_COUNT, (WALK_MAX + 1) as u64);
        assert_eq!(walk_with(man, &rd(&m)), None);
        // A refused read: None.
        m.insert(man + MAN_SIGN_COUNT, 3);
        m.remove(&(c + NODE_RIGHT));
        assert_eq!(walk_with(man, &rd(&m)), None);
        // An empty map: the head's left is the head.
        let mut e: Mem<usize, u64> = Mem::new();
        node(&mut e, head, head, head, head, 1, 0);
        e.insert(man + MAN_HEAD, head as u64);
        e.insert(man + MAN_SIGN_COUNT, 0);
        assert_eq!(walk_with(man, &rd(&e)), Some(Vec::new()));
    }
}
