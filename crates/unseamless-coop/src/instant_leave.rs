//! Fork (2026-12-03): the in-place ("instant") leave. Owner: "Can we also start a research on instant leave if the
//! players are in the same location, like how the instant join works?", "couldnt we run the same grace reload on
//! leave like we do on the join?", then "Yes, add it". Plan: docs/INSTANT-LEAVE-PLAN.md (Experiment A).
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 76): a guest that leaves is out of the session within a
//! second (lobby and protocol 0, the host's character gone) but still in a Remote world (world type 1, flag mode 1);
//! about 5 s later the Lua "OnLeave_Limit" (`0x14059E490`) starts the trip home, a full load. Here, once the session
//! is gone, this game's world is switched back in place with the calls the load's MoveMapStep constructor makes in
//! its Local branch (world type, role, player data, flag world mode, own NG+), the home character type (the go-home's
//! `0x1405F5A50` and the constructor's `0x140AFE540`, then the live character's type), the "came from another world"
//! marks cleared; on the next frame a world reset as a rest at a grace (instant_join's), and the modules that act
//! once per load act (world_load::bump). The queued OnLeave_Limit is then skipped (it would load home slot 0 and
//! restore the empty home record).
//!
//! Only when the spot is reachable in its own world (grace_watch), the player alive, not riding, no boss fight and no
//! load running; otherwise the game's own trip home runs as before. Live switch `instant_leave`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{GameDataMan, WorldChrMan};
use ilhook::x64::{CallbackOption, HookFlags, Registers};

use crate::solo_rules::{Live, live};

const RVA: u64 = 0x1_4000_0000;
const SM_GLOBAL: u64 = 0x1_43d8_1560;
const GM_GLOBAL: u64 = 0x1_43d7_09a8;
const GDM_GLOBAL: u64 = 0x1_43d6_4fb8;
const FM_GLOBAL: u64 = 0x1_43d6_f4d8;
const HOME_STASH_GLOBAL: u64 = 0x1_43d7_5410;

/// The Lua "OnLeave_Limit": the trip home after a leave (`void(closure, event proxy, args)`).
const GO_HOME: u64 = 0x1_4059_e490;
const GO_HOME_HEAD: &[u8] = &[
    0x40, 0x53, 0x56, 0x57, 0x48, 0x81, 0xEC, 0xC0, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x44, 0x24, 0x48, 0xFE, 0xFF, 0xFF, 0xFF,
];

const EVENT_SYSTEM_GLOBAL: u64 = 0x1_43d6_ec60;

const CALLS: [(&str, u64, &[u8]); 26] = [
    ("block events load", 0x1_4058_7d60, &[0x48, 0x8B, 0xC4, 0x57, 0x48, 0x83, 0xEC, 0x70, 0x48, 0xC7, 0x40, 0xB8, 0xFE, 0xFF, 0xFF, 0xFF]),
    ("block events unload", 0x1_4058_8290, &[0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x60, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF]),
    ("common events load", 0x1_4058_8200, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0xF9, 0xE8]),
    ("common events unload", 0x1_4058_8730, &[0x40, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xF1, 0xE8]),
    ("discard snapshots", 0x1_4059_2da0, &[0x48, 0x83, 0xEC, 0x28, 0x33, 0xC9, 0xE8, 0xB5, 0x6B, 0x0E, 0x00, 0x33, 0xC9, 0xE8]),
    ("discard area snapshot", 0x1_4067_99f0, &[0x0F, 0xB6, 0xD1, 0x48, 0x8B, 0x0D, 0xAE, 0x6F, 0x6F, 0x03, 0xE9, 0x81, 0x49, 0x00]),
    ("has chr snapshot", 0x1_4067_b0f0, &[0x0F, 0xB6, 0xD1, 0x84, 0xC9, 0x74, 0x1A, 0x83, 0xFA, 0x01, 0x75, 0x12, 0x48, 0x8B, 0x05, 0xA5]),
    ("has geom snapshot", 0x1_4067_b190, &[0x0F, 0xB6, 0xD1, 0x84, 0xC9, 0x74, 0x1A, 0x83, 0xFA, 0x01, 0x75, 0x12, 0x48, 0x8B, 0x05, 0x05]),
    ("has area snapshot", 0x1_4067_b1d0, &[0x0F, 0xB6, 0xD1, 0x84, 0xC9, 0x74, 0x1A, 0x83, 0xFA, 0x01, 0x75, 0x12, 0x48, 0x8B, 0x05, 0xC5]),
    ("events held", 0x1_4067_a2e0, &[0x48, 0x8B, 0x05, 0xC1, 0x66, 0x6F, 0x03, 0x80, 0xB8, 0xAD, 0x0D, 0x00, 0x00, 0x00]),
    ("set world type", 0x1_4067_c1b0, &[0x48, 0x8B, 0x05, 0xF1, 0x47, 0x6F, 0x03, 0x88, 0x88, 0xCA, 0x0B, 0x00, 0x00, 0xC3]),
    ("set role", 0x1_4067_bcf0, &[0x48, 0x8B, 0x05, 0xB1, 0x4C, 0x6F, 0x03, 0x88, 0x88, 0x88, 0x0D, 0x00, 0x00, 0xC3]),
    ("set role 2", 0x1_4067_bd90, &[0x48, 0x8B, 0x05, 0x11, 0x4C, 0x6F, 0x03, 0x88, 0x88, 0x89, 0x0D, 0x00, 0x00, 0xC3]),
    ("phantom container off", 0x1_4024_7780, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x81, 0xC1, 0x58, 0x01, 0x00, 0x00, 0x33, 0xD2, 0xE8]),
    ("flag world mode", 0x1_405d_20c0, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xFA, 0x48, 0x8B, 0xD9, 0x85]),
    ("flag local", 0x1_405d_0920, &[0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83]),
    ("flag index", 0x1_405d_0610, &[0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83]),
    ("flag list clear", 0x1_405c_ec10, &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x81, 0xE0, 0x00, 0x00, 0x00, 0x48, 0x8B, 0xF9]),
    ("own NG+", 0x1_4025_7de0, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0xCD, 0xD1, 0xB0, 0x03, 0x80, 0xB9, 0x39, 0x01]),
    ("session goods out (1)", 0x1_4025_7940, &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0x05, 0x6B, 0xD6, 0xB0, 0x03, 0x48, 0x8B, 0x58]),
    ("session goods out (2)", 0x1_4025_7a50, &[0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x56, 0x41, 0x56, 0x41, 0x57, 0x48]),
    ("home chr type", 0x1_405f_5a50, &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x05, 0xBB, 0x75, 0x77, 0x03, 0x0F, 0xB6, 0xD9]),
    ("chr type to player data", 0x1_40af_e540, &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0x05, 0x13, 0x30, 0x28, 0x03, 0xBB, 0x01, 0x00]),
    ("set chr type", 0x1_403f_62f0, &[0x48, 0x83, 0xEC, 0x28, 0x89, 0x51, 0x68, 0xE8, 0x44, 0x15, 0x00, 0x00, 0x48, 0x83, 0xC4, 0x28]),
    ("clear arrival marks", 0x1_4067_ab30, &[0x48, 0x8B, 0x05, 0x71, 0x5E, 0x6F, 0x03, 0xC6, 0x80, 0xC4, 0x0A, 0x00, 0x00, 0x00]),
    ("set came-from mark", 0x1_4067_c150, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9, 0x74, 0x14, 0x41, 0x83, 0xF8, 0x01, 0x75, 0x1B]),
];

static BASE: AtomicUsize = AtomicUsize::new(0);
static READY: AtomicU32 = AtomicU32::new(0);
/// Frames in a row with no session while still in a Remote world.
static NO_SESSION_FRAMES: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy)]
enum Stage {
    /// Switched back; the world reset runs on a later frame (then the events, when `events`).
    Switched { at: Instant, events: bool },
    /// World reset done; the own world's events are started again on a later frame.
    Events { at: Instant },
    /// Done; the queued OnLeave_Limit is skipped until `until` (or the next load).
    Done { until: Instant, load: u32 },
}
static STAGE: Mutex<Option<Stage>> = Mutex::new(None);
/// The last refusal logged (so a guard that holds for many frames logs once).
static LAST_REFUSAL: Mutex<String> = Mutex::new(String::new());

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn va(base: usize, v: u64) -> usize {
    base + (v - RVA) as usize
}

fn global(base: usize, v: u64) -> usize {
    peek::<usize>(va(base, v))
}

fn f(base: usize, name: &str) -> usize {
    CALLS.iter().find(|(n, _, _)| *n == name).map(|(_, v, _)| va(base, *v)).unwrap_or(0)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    for (name, v, bytes) in CALLS.iter() {
        if !crate::patch::code_matches(va(base, *v), bytes) {
            log::warn!("instant_leave: {name} at {:#x} does not read as expected; the instant leave is off", va(base, *v));
            return;
        }
    }
    let site = va(base, GO_HOME);
    if !crate::patch::code_matches(site, GO_HOME_HEAD) {
        log::warn!("instant_leave: OnLeave_Limit at {site:#x} does not read as expected; the instant leave is off");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in its 20 stolen bytes; the body calls the
    // original with the same three arguments unless this module's own leave already brought the player home.
    match unsafe { crate::hook::place_retn("instant_leave: OnLeave_Limit", site, go_home_hook, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            READY.store(1, Ordering::Relaxed);
            log::info!("instant_leave: OnLeave_Limit hooked at {site:#x}");
        }
        Err(e) => log::warn!("instant_leave: hooking OnLeave_Limit failed: {e:?}"),
    }
}

fn go_home_hook(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let skip = std::panic::catch_unwind(skip_go_home).unwrap_or(false);
    let msg = peek::<u32>(r.r8 as usize + 0x10);
    let ret = peek::<usize>(r.rsp as usize);
    if skip {
        log::info!("instant_leave: the game's trip home (OnLeave_Limit, message {msg}, from {ret:#x}) skipped: already home in place");
        crate::leave_lock::after_in_place(crate::leave_lock::InPlace::ReturnSkip);
        return 0;
    }
    log::info!(
        "instant_leave: the game's trip home (OnLeave_Limit, message {msg}, from {ret:#x}) runs (world type {})",
        world_type(BASE.load(Ordering::Relaxed))
    );
    // SAFETY: ilhook's trampoline of `void(closure, proxy, args)`.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize
}

fn skip_go_home() -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let Ok(mut g) = STAGE.lock() else { return false };
    let done = matches!(&*g, Some(Stage::Done { until, load }) if Instant::now() < *until && crate::world_load::seq() == *load);
    if done && world_type(base) == 0 && session_gone(base) {
        *g = None;
        return true;
    }
    false
}

fn world_type(base: usize) -> u8 {
    peek::<u8>(global(base, GM_GLOBAL) + 0xbca)
}

/// No session: lobby state and protocol both 0.
fn session_gone(base: usize) -> bool {
    let sm = global(base, SM_GLOBAL);
    sm >= 0x10000 && peek::<u32>(sm + 0x0c) == 0 && peek::<u32>(sm + 0x10) == 0
}

fn main_player() -> usize {
    crate::sdk::with_instance::<WorldChrMan, _>(|w| w.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0)).unwrap_or(0)
}

/// The ride state of `player` (`[[[player+0x190]+0xE8]+0x10]+0x50`; 0 = on foot or no reading).
fn ride_state(player: usize) -> i32 {
    let ride = peek::<usize>(peek::<usize>(peek::<usize>(player + 0x190) + 0xe8) + 0x10);
    if ride >= 0x10000 { peek::<i32>(ride + 0x50) } else { 0 }
}

/// Whether no in-place leave is under way (no stage held).
pub(crate) fn idle() -> bool {
    STAGE.lock().is_ok_and(|g| g.is_none())
}

/// Whether an in-place leave is between its switch and its end (leave_lock.rs; a lock that cannot be taken counts).
pub(crate) fn switching() -> bool {
    STAGE.try_lock().map(|g| matches!(&*g, Some(Stage::Switched { .. } | Stage::Events { .. }))).unwrap_or(true)
}

/// Whether this game's player is riding (the same reading [`blocked`] refuses on). Game thread.
pub(crate) fn riding() -> bool {
    let player = main_player();
    player >= 0x10000 && ride_state(player) != 0
}

fn refuse(why: String) {
    if let Ok(mut last) = LAST_REFUSAL.lock()
        && *last != why
    {
        log::info!("instant_leave: not in place ({why}); the game's trip home runs");
        *last = why;
    }
}

/// Why the in-place leave may not run now (None: it may).
fn blocked(base: usize, step: usize) -> Option<String> {
    let gm = global(base, GM_GLOBAL);
    if peek::<u8>(gm + 0x10) != 0 {
        return Some("a load is requested".into());
    }
    if step >= 0x10000 && peek::<u8>(step + 0x12a) != 0 {
        return Some("the map exit is running".into());
    }
    if crate::join_speed::loading() {
        return Some("a load is running".into());
    }
    let player = main_player();
    if player < 0x10000 {
        return Some("no player".into());
    }
    if crate::solo_rules::player_alive() != Some(true) {
        return Some("the player is dead or not active".into());
    }
    let ride = ride_state(player);
    if ride != 0 {
        return Some(format!("riding (state {ride})"));
    }
    if crate::sdk::with_instance::<GameDataMan, _>(|g| g.boss_fight_active).unwrap_or(false) || crate::boss_rules::held() {
        return Some("a boss fight".into());
    }
    if crate::pseudo_multi::ceremony_on() {
        return Some("a pseudo-multiplayer ceremony".into());
    }
    // A world change reached its own world in this session: a load brings its own world's map and scripts in the new
    // era (docs/WORLD-CHANGES-PLAN.md fix 4).
    if crate::flag_sync::world_change_waits() {
        return Some("a world change happened in this session (it goes home through a load)".into());
    }
    match crate::grace_watch::reachable_here() {
        Some((true, _)) => {}
        Some((false, why)) => return Some(format!("not reachable at home: {why}")),
        None => return Some("no position reading".into()),
    }
    let stash = global(base, HOME_STASH_GLOBAL);
    if stash < 0x10000 || peek::<i32>(stash + 4) != 0 {
        return Some(format!("home character type stash {stash:#x} reads {}", peek::<i32>(stash + 4)));
    }
    None
}

/// From instant_join's hook at InGameStep's update entry (game thread), with InGameStep as `step`.
pub fn at_ingame_update(step: usize) {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || READY.load(Ordering::Relaxed) == 0 || !live(Live::InstantLeave) {
        return;
    }
    // A switched world: the world reset on a later frame. The game calls run with STAGE unlocked (review 2026-12-03: a
    // call that ran the queued trip home on this thread would have locked it again and frozen the game).
    let stage = STAGE.lock().ok().and_then(|g| *g);
    match stage {
        Some(Stage::Switched { at, events }) => {
            if at.elapsed() < Duration::from_millis(50) {
                return;
            }
            crate::instant_join::rest(base, "this game's instant leave");
            log::info!("instant_leave: world reset {:.0} ms after the switch", at.elapsed().as_secs_f32() * 1000.0);
            if events {
                set_stage(Some(Stage::Events { at: Instant::now() }));
            } else {
                finish("no load since the instant join: its events are its own");
            }
            return;
        }
        Some(Stage::Events { at }) => {
            if at.elapsed() < Duration::from_millis(100) {
                return;
            }
            restart_events(base);
            finish("its events started again");
            return;
        }
        // The game's queued trip home never came (in time, or before a load): later leaves are not held back by it
        // (review 2026-12-03: a Done kept for good made every later leave take the slow path, unlogged).
        Some(Stage::Done { until, load }) if Instant::now() >= until || crate::world_load::seq() != load => {
            log::info!("instant_leave: the game's trip home did not come after the leave in place; ready again");
            set_stage(None);
        }
        _ => {}
    }
    if world_type(base) != 1 || !session_gone(base) {
        NO_SESSION_FRAMES.store(0, Ordering::Relaxed);
        return;
    }
    if NO_SESSION_FRAMES.fetch_add(1, Ordering::Relaxed) + 1 < 2 {
        return;
    }
    if STAGE.lock().is_ok_and(|g| g.is_some()) {
        return;
    }
    if let Some(why) = blocked(base, step) {
        refuse(why);
        return;
    }
    // A Melina shown here for another player goes first, through her controller's own Remove step (spec 2026-12-07c/07
    // decision 6): the switch must not leave a mirrored character of the host's world standing in this one.
    crate::melina_mirror::remove_before_switch();
    switch_home(base);
}

fn set_stage(stage: Option<Stage>) {
    if let Ok(mut g) = STAGE.lock() {
        *g = stage;
    }
}

fn finish(why: &str) {
    crate::world_load::bump("instant leave: back in its own world");
    log::info!("instant_leave: home in place ({why})");
    // No load made the event proxy again: the going-home lock and its leaving word go here (spec 2026-12-28/02).
    crate::leave_lock::after_in_place(crate::leave_lock::InPlace::Return);
    set_stage(Some(Stage::Done { until: Instant::now() + Duration::from_secs(30), load: crate::world_load::seq() }));
}

/// After a load in the host's world, the guest's game started its events there as a guest; the ones that check "is
/// this my world" when they start ended (common event 0's initialisers, respawn and warp handlers, NPC quest
/// managers), and a rest restarts only Restart-on-rest events. They are started again as at a load: every loaded
/// block's events and the common events, unloaded then loaded (the per-block pair is what open-world streaming runs
/// during play).
fn restart_events(base: usize) {
    let ev = global(base, EVENT_SYSTEM_GLOBAL);
    let t = |name: &str| f(base, name);
    // SAFETY: byte-checked game functions (install) on the game thread, a frame after the world reset.
    let held = unsafe { std::mem::transmute::<usize, extern "win64" fn() -> u8>(t("events held"))() };
    if ev < 0x10000 || held != 0 {
        log::warn!("instant_leave: events not restarted (event system {ev:#x}, held {held})");
        return;
    }
    let blocks = crate::instant_join::loaded_blocks(base);
    // SAFETY: as above; the block calls take `(event system, &block id)` with ids the game listed as loaded, the
    // common calls `(event system)`.
    unsafe {
        let block = |name: &str, id: &u32| std::mem::transmute::<usize, extern "win64" fn(usize, *const u32)>(t(name))(ev, id);
        for b in &blocks {
            block("block events unload", b);
        }
        std::mem::transmute::<usize, extern "win64" fn(usize)>(t("common events unload"))(ev);
        std::mem::transmute::<usize, extern "win64" fn(usize)>(t("common events load"))(ev);
        for b in &blocks {
            block("block events load", b);
        }
    }
    let ids: Vec<String> = blocks.iter().map(|b| format!("{b:#x}")).collect();
    log::info!("instant_leave: own events started again: common, and {} block(s) {}", blocks.len(), ids.join(" "));
}

fn switch_home(base: usize) {
    let gm = global(base, GM_GLOBAL);
    let gdm = global(base, GDM_GLOBAL);
    let pgd = peek::<usize>(gdm + 8);
    let fm = global(base, FM_GLOBAL);
    let player = main_player();
    if gm < 0x10000 || gdm < 0x10000 || pgd < 0x10000 || fm < 0x10000 || player < 0x10000 {
        refuse("the game's managers are not all there".into());
        return;
    }
    let started = Instant::now();
    log::info!(
        "instant_leave: the session is gone in a Remote world; switching home in place (flag mode {}, chr type {} / {}, \
         PGD+0xE7 {}, marks B28 {} B29 {} B58 {} B59 {})",
        peek::<u32>(fm + 0x78),
        peek::<i32>(pgd + 0x98),
        peek::<i32>(player + 0x68),
        peek::<u8>(pgd + 0xe7),
        peek::<u8>(gm + 0xb28),
        peek::<u8>(gm + 0xb29),
        peek::<u8>(gm + 0xb58),
        peek::<u8>(gm + 0xb59)
    );
    // SAFETY: byte-checked game functions (install), called on the game thread inside InGameStep's own update, with
    // the arguments of the game's own call sites (the MoveMapStep constructor's Local branch, the go-home's thunk,
    // CreateDrawPlan); docs/PORT-2.7.2.0.md item 76.
    unsafe {
        type V0 = extern "win64" fn();
        type V1 = extern "win64" fn(usize);
        type VB = extern "win64" fn(u8);
        let t = |name: &str| f(base, name);
        // The world setup of a Local load.
        std::mem::transmute::<usize, VB>(t("set world type"))(0);
        std::mem::transmute::<usize, VB>(t("set role"))(0);
        std::mem::transmute::<usize, VB>(t("set role 2"))(0);
        ((pgd + 0xe5) as *mut u8).write_volatile(0);
        std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(t("phantom container off"))(pgd + 0x2b0);
        std::mem::transmute::<usize, extern "win64" fn(usize, u32)>(t("flag world mode"))(fm, 0);
        std::mem::transmute::<usize, V1>(t("flag local"))(fm);
        std::mem::transmute::<usize, V1>(t("flag index"))(fm);
        std::mem::transmute::<usize, V1>(t("flag list clear"))(fm);
        // The mode switch left the game's own ends of temporary map flags off; a load would switch them on again.
        crate::temp_life::home_switched(fm);
        std::mem::transmute::<usize, V0>(t("own NG+"))();
        std::mem::transmute::<usize, V0>(t("session goods out (1)"))();
        std::mem::transmute::<usize, V0>(t("session goods out (2)"))();
        // The home character type: stashed type -> GameDataMan -> player data -> the live character.
        std::mem::transmute::<usize, VB>(t("home chr type"))(0);
        std::mem::transmute::<usize, V0>(t("chr type to player data"))();
        let v = peek::<i32>(pgd + 0x98);
        let chr_type = if (v.wrapping_add(1) as u32) <= 0x17 { v } else { -1 };
        std::mem::transmute::<usize, extern "win64" fn(usize, i32)>(t("set chr type"))(player, chr_type);
        // The "came from another world" marks.
        std::mem::transmute::<usize, V0>(t("clear arrival marks"))();
        std::mem::transmute::<usize, extern "win64" fn(u8, u8)>(t("set came-from mark"))(0, 0);
        std::mem::transmute::<usize, extern "win64" fn(u8, u8)>(t("set came-from mark"))(1, 0);
    }
    log::info!(
        "instant_leave: switched in {:.1} ms: world type {}, flag mode {}, chr type {} / {}; world reset next frame",
        started.elapsed().as_secs_f32() * 1000.0,
        peek::<u8>(gm + 0xbca),
        peek::<u32>(fm + 0x78),
        peek::<i32>(pgd + 0x98),
        peek::<i32>(player + 0x68)
    );
    discard_snapshots(base);
    // The grace probe (docs/plans/2026-12-06/12-grace-after-leave-probe.md, live switch `leave_watch`, log only): armed
    // here, before the world reset and the events' restart, for 90 s.
    crate::leave_watch::arm(crate::leave_watch::Arm::Leave);
    // Straight after an instant join (no load in the host's world) the own world's events are still the own ones.
    let events = crate::instant_join::joined_at_loads() != Some(crate::join_speed::loads()) && live(Live::LeaveEvents);
    if let Ok(mut g) = STAGE.lock() {
        *g = Some(Stage::Switched { at: Instant::now(), events });
    }
}

/// The own world's snapshot from the join (characters, assets, area) is dropped, as the game's own Lua go-home
/// `0x1405A89A0` does: kept, the next load would put the world back as it was at the join. Only with world type 0
/// (the save writer would otherwise write slot 0 as the own world).
fn discard_snapshots(base: usize) {
    let t = |name: &str| f(base, name);
    // SAFETY: byte-checked game functions (install) on the game thread: the slot reads `bool(u8 slot)`, the event
    // hold read `bool()`, the discards `void()` and `void(u8 slot)`.
    unsafe {
        let has = |name: &str, slot: u8| std::mem::transmute::<usize, extern "win64" fn(u8) -> u8>(t(name))(slot);
        let slots = || {
            format!(
                "chr {}/{}, geom {}/{}, area {}/{}",
                has("has chr snapshot", 0),
                has("has chr snapshot", 1),
                has("has geom snapshot", 0),
                has("has geom snapshot", 1),
                has("has area snapshot", 0),
                has("has area snapshot", 1)
            )
        };
        let before = slots();
        let events_held = std::mem::transmute::<usize, extern "win64" fn() -> u8>(t("events held"))();
        if world_type(base) != 0 {
            log::warn!("instant_leave: world type is not 0; the snapshots ({before}) are kept");
            return;
        }
        std::mem::transmute::<usize, extern "win64" fn()>(t("discard snapshots"))();
        std::mem::transmute::<usize, extern "win64" fn(u8)>(t("discard area snapshot"))(0);
        log::info!("instant_leave: snapshots (slot 0/1) {before} -> {}; events held {events_held}", slots());
    }
}
