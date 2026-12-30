//! Where a world script asks about the player (entity 10000), the party answers
//! (docs/plans/2026-12-28/04-any-party-member-counts-where-a-script-asks-where-the-player-is.md, PORT item 189; the pure
//! decisions are `unseamless_core::party_place`). Owner: "The guest walking up to the gate after talking to Gostoc does not
//! open the door. The host has to walk up."
//!
//! Static analysis of 2.7.2.0 (read-only). A script asks for the player's place in three ways, and entity 10000 is always this
//! game's own body (`0x1405EF480`):
//! - `CS::EcTestRegionSide`, EMEVD 3[2] (vtable `0x142A62818`, slot 1 `0x140582390(cond, _, event)`): +0x28 the mode (0 the
//!   plain test), +0x29 inside (1) or outside, +0x2C the entity, +0x30 the region, +0x34 the count (f32), +0x38 "a ratio",
//!   the verdict in bit 0 of +0x18;
//! - `CS::EcTestDistance`, EMEVD 3[3] (`0x14057B770`, hooked by solo_rules, which calls [`distance_test`]): +0x2C and +0x30
//!   the entities, +0x34 the radius, +0x38 the count, +0x3C "a ratio";
//! - the immediate region test of EMEVD 1003[200-202], `0x140582070(event, &entity, &region, side, count, ratio)`, the last
//!   two on the stack (`[rsp+0x28]` an f32, `[rsp+0x30]` a byte); the answer in al.
//!
//! The original always runs first. When its answer could be another with a member's body inside ("inside" said no, "outside"
//! said yes) and the event is one that counts the party, every other member's living copy ([`crate::boss_start`]'s list and
//! its alive rule) is asked the same thing: the region by the game's own helper `0x1405F21E0(chr, &region)`, the distance
//! from the copy's position (the one that helper reads) to the other entity's (`0x1405EF9A0(out, &entity)`). One inside turns
//! the answer round, in the condition's own verdict bit or in al; nothing else is written. The copies are read at every such
//! ask: only a party event asks, a handful a frame (PORT item 189, R3), and a list kept for the frame could outlive one.
//!
//! What a script is comes from its own instruction list, once per event id ([`rule::classify`]); a boss start keeps its own
//! waits, lines and walker record (boss_start.rs). Live switches `party_place` (off: only boss starts count a guest) and
//! `boss_start_any_player`; `guest_own_type` asks the same list ([`own_type`]).
//!
//! The same layer answers for the player's LIFE (docs/plans/2026-12-28/05-the-loss-asks-the-whole-party.md, PORT item 190;
//! the pure decisions are `unseamless_core::party_loss`). Three conditions ask for it, each with the verdict in bit 0 of +0x18,
//! asked once a frame and once when an event registers them (`0x140584B20`), so "end if" checks go through them too:
//! - `CS::EcTestChrDead`, EMEVD 4[0] (`0x140579300`): +0x28 the mode, +0x29 dead (1) or alive, +0x2C the entity, +0x30 how the
//!   count is compared, +0x34 the count (f32), +0x38 "a ratio";
//! - `CS::EcTestChrHpVal`, 4[14] (`0x140579970`) and `CS::EcTestChrHpRate`, 4[2] (`0x1405797E0`): +0x28 the entity, +0x2C the
//!   comparison, +0x30 the HP (i32) or the part of the full bar (f32), +0x34, +0x38 and +0x3C the count as above.
//!
//! The Chapel's loss (10010030) asks boss_rules ([`crate::boss_rules::loss_test`]); a boss's next step that stops for a dead
//! player reads the held host alive, at full HP and nowhere in a pit while a guest fights on (live switch `held_host_alive`);
//! one with a branch of its own for a player dead inside the arena reads it dead, and inside.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::boss_start::{self as start_rule, CopySeen, DistanceRow, Recognised};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::party_loss::{self, DeadStep, LifeTest};
use unseamless_core::party_place::{self as rule, Ask, Class, OwnType, PlaceTest, Script};

use crate::boss_start::DEFERRED;

/// `CS::EcTestRegionSide`'s test (vtable slot 1). Its first 14 bytes are moved by the hook library: three plain
/// instructions and the call of its evaluator `0x140582310` (a relative call, relocated by the library; the guard holds
/// its displacement, so the relocated call goes exactly there).
const REGION_SIDE_TEST_OFFSET: usize = 0x1_4058_2390 - 0x1_4000_0000;
const REGION_SIDE_TEST_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xE8, 0x72, 0xFF, 0xFF, 0xFF];
/// `CS::EcTestRegionSide`'s vtable: its slot 1 must be the test above (checked at install).
const REGION_SIDE_VTABLE_OFFSET: usize = 0x1_42a6_2818 - 0x1_4000_0000;
/// The immediate region test (its callers are the 1003 bank handler's three uses, `0x140570B9B` / `0x140570C53` /
/// `0x140570D16`). The moved bytes are whole plain instructions.
const REGION_NOW_OFFSET: usize = 0x1_4058_2070 - 0x1_4000_0000;
const REGION_NOW_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00];
/// Its stack arguments: the count (an f32's bits) and the ratio byte.
pub(crate) const NOW_STACK_SLOTS: usize = 2;
/// `bool(out: *mut [f32; 4], &entity id)`: where an entity is, as the distance test itself asks it (a character, an asset or
/// a region); `out` is 16-byte aligned.
const ENTITY_PLACE_OFFSET: usize = 0x1_405e_f9a0 - 0x1_4000_0000;
const ENTITY_PLACE_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x18, 0x48, 0x89, 0x74, 0x24, 0x20, 0x57, 0x48, 0x83, 0xEC, 0x40];

/// `CS::EcTestChrDead`'s test (its vtable's slot 1). The moved bytes are three plain instructions and the call of its reader
/// `0x1405793C0`, relocated by the hook library as in the region test.
const DEAD_TEST_OFFSET: usize = 0x1_4057_9300 - 0x1_4000_0000;
const DEAD_TEST_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xE8, 0xB2, 0x00, 0x00, 0x00];
const DEAD_TEST_VTABLE_OFFSET: usize = 0x1_42a6_02f8 - 0x1_4000_0000;
/// `CS::EcTestChrHpVal`'s and `CS::EcTestChrHpRate`'s tests (slot 1 of their vtables; whole plain instructions are moved). Both
/// begin alike, so the vtable slot tells which is which.
const HP_TEST_OFFSET: usize = 0x1_4057_9970 - 0x1_4000_0000;
const HP_TEST_PROLOGUE: [u8; 14] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x0F, 0xBE, 0x51, 0x2C];
const HP_TEST_VTABLE_OFFSET: usize = 0x1_42a6_0460 - 0x1_4000_0000;
const HP_RATE_TEST_OFFSET: usize = 0x1_4057_97e0 - 0x1_4000_0000;
const HP_RATE_TEST_PROLOGUE: [u8; 14] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x0F, 0xBE, 0x51, 0x2C];
const HP_RATE_TEST_VTABLE_OFFSET: usize = 0x1_42a6_03e8 - 0x1_4000_0000;

const LINES_PER_LOAD: u32 = 40;
const CLASS_LINES_MAX: u32 = 600;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ENTITY_PLACE_OK: AtomicBool = AtomicBool::new(false);
/// What each event id's script is: kept for the session (a start-up script's or an unreadable list's for the load).
static SCRIPTS: Mutex<Option<Recognised<Script>>> = Mutex::new(None);
/// Whether each event id's script is a boss's step that stops for a dead player, and how ([`party_loss::dead_step`]).
static DEAD_STEPS: Mutex<Option<Recognised<DeadStep>>> = Mutex::new(None);
/// The dead test's and the HP test's hooks are in (the Chapel's rule needs both).
static DEAD_HOOKED: AtomicBool = AtomicBool::new(false);
static HP_HOOKED: AtomicBool = AtomicBool::new(false);
static LINES: AtomicU64 = AtomicU64::new(0);
static CLASS_LINES: AtomicU32 = AtomicU32::new(0);
/// The lines said in this load: (load, [(event id or map block, what)]).
type SaidList = (u32, Vec<(u32, Said)>);
static SAID: Mutex<SaidList> = Mutex::new((0, Vec::new()));
const SAID_MAX: usize = 512;

/// The one-a-load lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Yes,
    StillInside,
    Waits,
    Unreadable,
    /// A boss's step read this held host alive (its dead test, an HP test, its place), or inside the arena.
    HeldDead,
    HeldHp,
    HeldPlace,
    HeldInside,
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// Install (solo_rules' install list). `on`: `party_place` or `boss_start_any_player` is not off in the switch file at start.
/// A mismatch: that hook is not placed, one warning, the game's own answer.
pub fn install(base: usize, on: bool) {
    BASE.store(base, Ordering::Relaxed);
    install_life_tests(base);
    let helper = crate::boss_start::install(base);
    if crate::door_watch::code_matches(base + ENTITY_PLACE_OFFSET, &ENTITY_PLACE_PROLOGUE) {
        ENTITY_PLACE_OK.store(true, Ordering::Relaxed);
    } else {
        log::warn!("party_place: the game's 'where is this entity' differs; a distance test counts only this player's own body");
    }
    if !on {
        log::info!(
            "party_place: the region tests not hooked (live switches party_place and boss_start_any_player are off in the switch file at start); only this player's body counts in them"
        );
        return;
    }
    if !helper {
        log::warn!("party_place: the region tests not hooked (the containment helper's code differs); only this player's body counts in them");
        return;
    }
    let test = base + REGION_SIDE_TEST_OFFSET;
    let slot = peek::<usize>(base + REGION_SIDE_VTABLE_OFFSET + 8) == test;
    if slot && crate::door_watch::code_matches(test, &REGION_SIDE_TEST_PROLOGUE) {
        place("party_view: the region test", test, region_test_hook);
    } else {
        log::warn!("party_place: the region test not hooked ({}); only this player's body counts in it", if slot { "its code differs" } else { "not in its vtable" });
    }
    let now = base + REGION_NOW_OFFSET;
    if crate::door_watch::code_matches(now, &REGION_NOW_PROLOGUE) {
        place("party_view: the region test now", now, region_now_hook);
    } else {
        log::warn!("party_place: the immediate region test not hooked (its code differs); only this player's body counts in it");
    }
}

fn place(name: &str, site: usize, body: fn(*mut Registers, usize) -> usize) -> bool {
    // SAFETY: a byte-checked function entry; the moved bytes are plain instructions and, in the region and dead tests, a
    // relative call the hook library relocates (its displacement is part of the guard). Every body calls the original first,
    // with every argument the game passed.
    match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("party_place: hooked {name} ({:#x})", site - BASE.load(Ordering::Relaxed) + 0x1_4000_0000);
            true
        }
        Err(e) => {
            log::warn!("party_place: {name} not hooked (the hook library refused: {e:?})");
            false
        }
    }
}

/// The three tests of the player's life. A mismatch: that one is not hooked, the game's own answer; without the first two the
/// Chapel's loss stays the game's own.
fn install_life_tests(base: usize) {
    let hook = |name: &str, at: usize, bytes: &[u8], vtable: usize, body: fn(*mut Registers, usize) -> usize| {
        let site = base + at;
        if peek::<usize>(base + vtable + 8) != site || !crate::door_watch::code_matches(site, bytes) {
            log::warn!("{name} not hooked (its code or its vtable differs); it asks only this player's own body");
            return false;
        }
        place(name, site, body)
    };
    let dead = hook("party_view: the dead test", DEAD_TEST_OFFSET, &DEAD_TEST_PROLOGUE, DEAD_TEST_VTABLE_OFFSET, dead_test_hook);
    DEAD_HOOKED.store(dead, Ordering::Relaxed);
    let hp = hook("party_view: the HP test", HP_TEST_OFFSET, &HP_TEST_PROLOGUE, HP_TEST_VTABLE_OFFSET, hp_test_hook);
    HP_HOOKED.store(hp, Ordering::Relaxed);
    hook("party_view: the HP rate test", HP_RATE_TEST_OFFSET, &HP_RATE_TEST_PROLOGUE, HP_RATE_TEST_VTABLE_OFFSET, hp_rate_test_hook);
}

/// Whether both tests the Chapel's loss asks are hooked.
pub(crate) fn loss_tests_hooked() -> bool {
    DEAD_HOOKED.load(Ordering::Relaxed) && HP_HOOKED.load(Ordering::Relaxed)
}

/// The arguments [`call_original`] forwards (the rows of `hook::RETN_ARITY`: each condition's test takes three registers).
#[cfg(test)]
pub(crate) const CALL_ORIGINAL_FORWARDS: usize = <OriginalFn as crate::hook::Arity>::ARGS;
type OriginalFn = extern "win64" fn(u64, u64, u64, u64) -> u64;

fn call_original(r: &Registers, ori: usize) -> u64 {
    // SAFETY: ilhook's trampoline of a condition's test (register arguments only).
    let f: OriginalFn = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9)
}

fn region_test_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::Place);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this < 0x10000 || peek::<u32>(this + 0x2c) != rule::LOCAL_PLAYER {
            return;
        }
        let region = Where::Region(peek::<u32>(this + 0x30));
        condition(this, r.r8 as usize, region, peek::<f32>(this + 0x34), peek::<u8>(this + 0x38) != 0);
    }));
    ret as usize
}

fn region_now_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let slots = crate::hook::stack_slots::<NOW_STACK_SLOTS>(r.rsp);
    let ret = crate::hook::forward_with_stack(r, ori, &slots);
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::Place);
    let answer = catch_unwind(AssertUnwindSafe(|| {
        if peek::<u32>(r.rdx as usize) != rule::LOCAL_PLAYER {
            return None;
        }
        let test = PlaceTest {
            mode: 0,
            inside: r.r9 as u8 != 0,
            target: f32::from_bits(slots[0] as u32),
            ratio: slots[1] as u8 != 0,
            vanilla: ret as u8 != 0,
        };
        answered(r.rcx as usize, Where::Region(peek::<u32>(r.r8 as usize)), test)
    }))
    .unwrap_or(None);
    match answer {
        Some(yes) => ((ret & !0xff) | u64::from(yes)) as usize,
        None => ret as usize,
    }
}

/// From solo_rules' distance test hook (game thread, after the game's own test; `this` the condition, `event` the asking
/// event).
pub(crate) fn distance_test(this: usize, event: usize) {
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::Place);
    if this < 0x10000 {
        return;
    }
    let Some(row) = start_rule::distance_row(peek::<u32>(this + 0x2c), peek::<u32>(this + 0x30), peek::<f32>(this + 0x34)) else { return };
    condition(this, event, Where::Distance(row), peek::<f32>(this + 0x38), peek::<u8>(this + 0x3c) != 0);
}

/// One evaluated place condition about this player: its verdict bit is turned round when the party says so.
fn condition(this: usize, event: usize, at: Where, target: f32, ratio: bool) {
    let test = PlaceTest {
        mode: peek::<u8>(this + 0x28),
        inside: peek::<u8>(this + 0x29) != 0,
        target,
        ratio,
        vanilla: peek::<u8>(this + 0x18) & 1 != 0,
    };
    if test.mode == 0 && test.inside && test.vanilla {
        if held_step(event) == DeadStep::Living {
            held_line(event, Said::HeldPlace);
            answer(this, false);
        } else {
            crate::boss_start::own_body_inside(event);
        }
        return;
    }
    // "Dead and outside" ends the step, "dead and inside" is its own branch: a held host lies inside.
    if test.open() && matches!(at, Where::Region(_)) && held_step(event) == DeadStep::Inside {
        held_line(event, Said::HeldInside);
        answer(this, test.inside);
        return;
    }
    if let Some(yes) = answered(event, at, test) {
        answer(this, yes);
    }
}

/// Write a condition's verdict.
fn answer(this: usize, yes: bool) {
    let flags = (this + 0x18) as *mut u8;
    // SAFETY: the live condition object the game's own test just evaluated (its flags byte, bit 0 the verdict).
    unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | u8::from(yes)) };
}

// ---- the player's life ---------------------------------------------------------------------------------------------------

/// "One character, no ratio": the count's comparison byte, the count and the ratio byte of a life test at `at`.
fn one_player(at: usize) -> bool {
    peek::<u8>(at) == 0 && peek::<f32>(at + 4) == 1.0 && peek::<u8>(at + 8) == 0
}

fn dead_test_hook(regs: *mut Registers, ori: usize) -> usize {
    life_hook(regs, ori, |this| {
        // Mode 0 is the plain test; no script asks the edge modes about the player.
        (peek::<u32>(this + 0x2c) == rule::LOCAL_PLAYER && peek::<u8>(this + 0x28) == 0 && one_player(this + 0x30))
            .then(|| LifeTest::Dead(peek::<u8>(this + 0x29) != 0))
    })
}

fn hp_test_hook(regs: *mut Registers, ori: usize) -> usize {
    life_hook(regs, ori, |this| {
        (peek::<u32>(this + 0x28) == rule::LOCAL_PLAYER && one_player(this + 0x34))
            .then(|| LifeTest::Hp(peek::<u8>(this + 0x2c), peek::<i32>(this + 0x30)))
    })
}

fn hp_rate_test_hook(regs: *mut Registers, ori: usize) -> usize {
    life_hook(regs, ori, |this| {
        (peek::<u32>(this + 0x28) == rule::LOCAL_PLAYER && one_player(this + 0x34))
            .then(|| LifeTest::HpRate(peek::<u8>(this + 0x2c), peek::<f32>(this + 0x30)))
    })
}

/// The three bodies: the original first; then, for a test of this player's life, the party's answer.
fn life_hook(regs: *mut Registers, ori: usize, read: impl Fn(usize) -> Option<LifeTest>) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this < 0x10000 {
            return;
        }
        // Another character's test ends here: the enemies' scripts ask these all the time.
        let Some(test) = read(this) else { return };
        let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::Life);
        if let Some(yes) = life_answer(r.r8 as usize, test, peek::<u8>(this + 0x18) & 1 != 0) {
            answer(this, yes);
        }
    }));
    ret as usize
}

/// The answer in place of the game's own (None: the game's own, `vanilla`, stands).
fn life_answer(event: usize, test: LifeTest, vanilla: bool) -> Option<bool> {
    let (id, _slot) = crate::door_watch::event_of(event)?;
    if id == party_loss::LOSS_EVENT {
        return (vanilla && crate::boss_rules::loss_test(matches!(test, LifeTest::Hp(..)))).then_some(false);
    }
    let full = crate::sdk::with_active_main_player(|p| {
        use fromsoftware_shared::Subclass;
        p.superclass().modules.data.max_hp
    })?;
    let yes = party_loss::held_answer(test, full);
    let what = if matches!(test, LifeTest::Dead(_)) { Said::HeldDead } else { Said::HeldHp };
    if yes == vanilla || held_step(event) != DeadStep::Living {
        return None;
    }
    held_line(event, what);
    Some(yes)
}

/// What `event` reads about this host while it lies dead and a guest fights on (`held_host_alive`): only a boss's step that
/// stops for a dead player gets another answer than the game's.
fn held_step(event: usize) -> DeadStep {
    if !crate::solo_rules::live_held_host_alive() || !crate::boss_rules::host_carried() {
        return DeadStep::No;
    }
    let Some((id, _slot)) = crate::door_watch::event_of(event) else { return DeadStep::No };
    let load = crate::world_load::seq();
    let known = DEAD_STEPS.lock().ok().and_then(|mut kept| kept.get_or_insert_with(Recognised::default).get(id, load));
    known.unwrap_or_else(|| {
        let step = crate::door_watch::whole_script(event).map(|(list, params)| party_loss::dead_step(&list, &params));
        if let Ok(mut kept) = DEAD_STEPS.lock() {
            kept.get_or_insert_with(Recognised::default).put(id, load, step, DeadStep::No);
        }
        step.unwrap_or_default()
    })
}

/// The line of an answer given for [`held_step`], once per event, question and load.
fn held_line(event: usize, what: Said) {
    let Some((id, _slot)) = crate::door_watch::event_of(event) else { return };
    let load = crate::world_load::seq();
    if first_said(load, id, what) && crate::door_watch::take_load_line(&LINES, load, LINES_PER_LOAD, "party_place: lines") {
        let (asked, read) = match what {
            Said::HeldDead => ("dead", "alive"),
            Said::HeldHp => ("hp", "alive"),
            Said::HeldInside => ("place", "inside the arena"),
            _ => ("place", "not there"),
        };
        log::info!("held_host_alive: event {id} asked 10000 {asked} -> {read}");
    }
}

/// What a script asks the player's place against.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Where {
    Region(u32),
    Distance(DistanceRow),
}

impl std::fmt::Display for Where {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Where::Region(r) => write!(f, "region {r}"),
            Where::Distance(d) => write!(f, "distance {:.1} m of {}", d.radius, d.other),
        }
    }
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// Host (`Some(true)`), a guest in the host's world (`Some(false)`), or neither.
pub(crate) fn is_host() -> Option<bool> {
    match lobby()? {
        LobbyState::Host => Some(true),
        LobbyState::Client if crate::flag_sync::this_world_type() != 0 => Some(false),
        _ => None,
    }
}

/// Whether this game is a guest in the host's world.
pub(crate) fn guest_here() -> bool {
    is_host() == Some(false)
}

/// The answer the party gives in place of the game's own (None: the game's own stands).
fn answered(event: usize, at: Where, test: PlaceTest) -> Option<bool> {
    if !test.open() {
        return None;
    }
    let (id, _slot) = crate::door_watch::event_of(event)?;
    let load = crate::world_load::seq();
    // The kept answer first: the common enemy wake-ups ask every frame, and for them nothing more is read.
    let known = known(id, load);
    if known.is_some_and(|s| !rule::counts(s.class, true, test.inside) && !rule::counts(s.class, false, test.inside)) {
        return None;
    }
    let host = is_host()?;
    if known.is_some_and(|s| !rule::counts(s.class, host, test.inside)) || (!host && test.inside) {
        return None;
    }
    // The host's running boss starts (event, map block), for its guests' cutscene test (boss_intro).
    if known.is_some_and(|s| s.class == Class::Boss) {
        crate::boss_intro::start_asked(id, peek::<u32>(event + 0x7c), load);
    }
    let on = crate::solo_rules::live_party_place();
    if !on && !host {
        return None;
    }
    // The copies before the script: with no living one nothing more is read.
    let found = crate::boss_start::copy_list();
    if !found.iter().any(|c| c.2) {
        return None;
    }
    let script = match known {
        Some(script) => script,
        None => read(id, event, load),
    };
    if !rule::counts(script.class, host, test.inside) || (!on && script.class != Class::Boss) {
        return None;
    }
    let copies = look(&found, at);
    let seen: Vec<CopySeen> = copies.iter().map(|c| c.seen).collect();
    let ask = rule::ask(test, &seen);
    // A memory check waiting for its budget: the script waits a frame ("inside" not yet, "everyone out" not yet), no line.
    if matches!(ask, Ask::CopyUnreadable(i) if copies[i].why == DEFERRED) {
        return (!test.inside).then_some(false);
    }
    if script.class == Class::Boss {
        return crate::boss_start::decide(id, event, load, &at, ask, &copies).then_some(true);
    }
    match ask {
        Ask::NotOurs | Ask::NoCopyInside => None,
        Ask::CopyUnreadable(i) => {
            say(load, id, Said::Unreadable, || {
                format!("event {id} {at}: peer copy {} unreadable ({}), this player outside - the game's own answer", peer_tag(copies[i].steam_id), copies[i].why)
            });
            None
        }
        Ask::CopyInside(i) => {
            let who = peer_tag(copies[i].steam_id);
            if let Err(why) = rule::may_answer(script.class, test.inside, true, crate::boss_start::host_state()) {
                say(load, id, Said::Waits, || format!("event {id} {at}: peer copy {who} inside, this player outside - waits: the host is {}", why.text()));
                return None;
            }
            if test.inside {
                say(load, id, Said::Yes, || format!("event {id} {at}: peer copy {who} inside, this player outside - answered yes"));
            } else {
                say(load, id, Said::StillInside, || format!("event {id} {at}: this player outside, peer copy {who} still inside - everyone out only when {who} leaves"));
            }
            Some(test.inside)
        }
    }
}

/// One other member's copy as one place test sees it.
pub(crate) struct CopyNow {
    pub steam_id: u64,
    pub seen: CopySeen,
    /// Why `seen.inside` is unknown ("" when known).
    pub why: &'static str,
}

/// The copies of the list with, for a living one, whether it is inside.
fn look(found: &[(usize, u64, bool)], at: Where) -> Vec<CopyNow> {
    let other = match at {
        Where::Distance(row) => entity_place(row.other),
        Where::Region(_) => None,
    };
    found
        .iter()
        .enumerate()
        .map(|(k, &(chr, steam_id, alive))| {
            let inside = if !alive {
                Ok(false)
            } else {
                match at {
                    Where::Region(region) => crate::boss_start::in_region(k, chr, region),
                    Where::Distance(row) => other
                        .ok_or("the other entity has no place")
                        .and_then(|other| Ok(rule::within(crate::boss_start::copy_position(k, chr)?, other, row.radius))),
                }
            };
            let (inside, why) = match inside {
                Ok(inside) => (Some(inside && stands_here(chr)), ""),
                Err(why) => (None, why),
            };
            CopyNow { steam_id, seen: CopySeen { alive, inside }, why }
        })
        .collect()
}

/// Whether a copy found inside stands on ground this game has loaded ([`rule::has_place`]).
pub(crate) fn stands_here(chr: usize) -> bool {
    // SAFETY: a copy of the player set at the in-world status, read just now (its block fields are part of the ChrIns).
    let block = crate::boss_start::copy_block(unsafe { &*(chr as *const eldenring::cs::PlayerIns) });
    rule::has_place(block, &crate::solo_rules::loaded_blocks_cached().unwrap_or_default())
}

/// Where the game finds entity `id` (what its own distance test measures from). With a player in the world.
pub(crate) fn entity_place(id: u32) -> Option<[f32; 3]> {
    if !ENTITY_PLACE_OK.load(Ordering::Relaxed) {
        return None;
    }
    #[repr(C, align(16))]
    struct Out([f32; 4]);
    let mut out = Out([0.0; 4]);
    // SAFETY: the game's own lookup (byte-checked at install), asked in the world: right after the game's distance test asked
    // it for the same entity, or on the game thread's tick (fight_mark). It writes the 16 aligned bytes of `out` and answers
    // false when there is no such entity.
    let f: extern "win64" fn(*mut Out, *const u32) -> u8 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + ENTITY_PLACE_OFFSET) };
    let [x, y, z, _] = if f(&mut out, &id) != 0 { out.0 } else { return None };
    Some([x, y, z])
}

// ---- what a script is ---------------------------------------------------------------------------------------------------

/// The kept answer for event `id` (None: not read yet). The lock is only ever held for one lookup.
fn known(id: u32, load: u32) -> Option<Script> {
    SCRIPTS.lock().ok()?.get_or_insert_with(Recognised::default).get(id, load)
}

/// Read what event `id` (running at `event`) is from its instruction list, and keep it.
fn read(id: u32, event: usize, load: u32) -> Script {
    let script = crate::door_watch::whole_script(event).map(|(list, params)| rule::classify(&list, &params));
    if let Ok(mut kept) = SCRIPTS.lock() {
        kept.get_or_insert_with(Recognised::default).put(id, load, script, Script::UNREAD);
    }
    if crate::door_watch::take_line(&CLASS_LINES, CLASS_LINES_MAX, "party_place: event classes") {
        match script {
            Some(s) => log::info!("party_place: event {id} class {}", s.class.text()),
            None => log::info!("party_place: event {id} class ? (its instructions could not be read; the game's own answers in this load)"),
        }
    }
    script.unwrap_or(Script::UNREAD)
}

fn script(id: u32, event: usize) -> Script {
    let load = crate::world_load::seq();
    known(id, load).unwrap_or_else(|| read(id, event, load))
}

/// Whether event `id` is a boss start (None: not read yet).
pub(crate) fn boss_start(id: u32) -> Option<bool> {
    known(id, crate::world_load::seq()).map(|s| s.class == Class::Boss)
}

/// How a guest answers event `id`'s questions about its own character type (solo_rules, `guest_own_type`).
pub(crate) fn own_type(id: u32, event: usize) -> OwnType {
    script(id, event).own_type
}

/// Notes a one-a-load line; whether it is the first of its kind in this load.
fn first_said(load: u32, key: u32, what: Said) -> bool {
    SAID.try_lock().is_ok_and(|mut s| {
        if s.0 != load {
            *s = (load, Vec::new());
        }
        let first = !s.1.contains(&(key, what)) && s.1.len() < SAID_MAX;
        if first {
            s.1.push((key, what));
        }
        first
    })
}

fn say(load: u32, key: u32, what: Said, text: impl FnOnce() -> String) {
    if first_said(load, key, what) && crate::door_watch::take_load_line(&LINES, load, LINES_PER_LOAD, "party_place: lines") {
        log::info!("party_place: {}", text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guard is the test's whole moved run: three plain instructions and the call whose displacement lands on the
    /// evaluator `0x140582310` (the hook library relocates it there).
    #[test]
    fn the_moved_call_lands_on_the_evaluator() {
        let p = REGION_SIDE_TEST_PROLOGUE;
        let rel = i32::from_le_bytes([p[10], p[11], p[12], p[13]]);
        assert_eq!(p[9], 0xE8);
        let after = 0x1_4000_0000 + REGION_SIDE_TEST_OFFSET + 14;
        assert_eq!(after.wrapping_add_signed(rel as isize), 0x1_4058_2310);
        // ilhook moves at least 14 bytes: the guard covers exactly whole instructions up to there.
        assert_eq!(p.len(), 14);
        assert_eq!(CALL_ORIGINAL_FORWARDS, 4);
        // The dead test's moved call lands on its reader the same way; the HP tests move plain instructions only.
        let p = DEAD_TEST_PROLOGUE;
        let rel = i32::from_le_bytes([p[10], p[11], p[12], p[13]]);
        assert_eq!((p[9], p.len()), (0xE8, 14));
        assert_eq!((0x1_4000_0000 + DEAD_TEST_OFFSET + 14).wrapping_add_signed(rel as isize), 0x1_4057_93C0);
        assert_eq!(HP_TEST_PROLOGUE, HP_RATE_TEST_PROLOGUE);
    }

    /// The life tests' layout as the game's own functions read it: a condition about one player passes the shape test, a count
    /// of two or a ratio does not.
    #[test]
    fn a_life_test_is_about_one_player() {
        let mut fields = [0u8; 16];
        fields[4..8].copy_from_slice(&1.0f32.to_le_bytes());
        assert!(one_player(fields.as_ptr() as usize));
        fields[8] = 1;
        assert!(!one_player(fields.as_ptr() as usize), "a ratio");
        fields[8] = 0;
        fields[4..8].copy_from_slice(&2.0f32.to_le_bytes());
        assert!(!one_player(fields.as_ptr() as usize), "two characters");
    }

    #[test]
    fn the_lines_name_the_place() {
        assert_eq!(Where::Region(10_000_755).to_string(), "region 10000755");
        assert_eq!(Where::Distance(DistanceRow { other: 10_000_850, radius: 25.0 }).to_string(), "distance 25.0 m of 10000850");
    }
}
