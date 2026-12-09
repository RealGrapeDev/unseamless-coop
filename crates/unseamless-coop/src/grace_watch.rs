//! Fork (2026-12-02): a guest's last grace. Owner: "The guests last grace they sat at should also match
//! if they sat at a grace in the hosts world."
//!
//! Static analysis of 2.7.2.0 (read-only): the saved respawn point is GameMan `[0x143D709A8]` +0xB60 (a
//! grace's BonfireWarpParam `bonfireEntityId` + 1000; flag byte +0xB5F; +0xB6C the same id, not saved).
//! A rest sets them through talk command 101 (`0x1405F57E0` -> the setter `0x14067BF60(&id, flag)`, which
//! is `+0xB60 = id; +0xB5F = flag`, and `0x14067BA30(&id)`, `+0xB6C = id`); fast travel uses flag 1. No
//! guest/world-type check was found on that path (the grace's talk script itself may not run it for a
//! client). Leaving the session and a save reload use the home slot 0 (+0xB00 block, +0xB04 position,
//! +0xB28 its flag) instead, so those still return a guest to where it was before joining (not changed
//! here).
//!
//! This module:
//! - logs every change of +0xB5E/+0xB5F/+0xB60/+0xB64/+0xB68/+0xB6C/+0xB00/+0xB28/+0xB58/+0xBCA in a
//!   session (both games), to see what each rest does;
//! - when this game is a guest in the host's world and its player rests (solo_rules' rest hook), the
//!   grace is found from the grace table (BonfireWarpParam rows of the player's map block, the nearest
//!   to its position) and, if +0xB60 is not that grace, written then, the way fast travel writes it (live
//!   switch `guest_last_grace`); a log-only hook on the rest's own setter path `0x1405F57E0` shows
//!   whether the game sets it itself for a guest;
//! - owner: "The guest should spawn where they ended in the host world." At the two moments the home
//!   slot is used — just before this guest's game writes its save (the save entry `0x14067CC40`: a reload
//!   starts there) and just before its trip home from the host's world (solo_rules' warp-core hook, when
//!   the warp leaves the session) — with its player alive and not held as a spectator, home slot 0 is
//!   set to where the player is, exactly as the game records a slot at a world
//!   switch (`0x140AFEED0`): the player's block / position / rotation from its replay recorder
//!   (PlayerIns+0x5C8, the bloodstain history: a safe ground spot) through `0x140656630` / `0x1406566A0` /
//!   `0x1406565B0`, and the slot setters `0x14067C0A0` (block), `0x14067C100` (position), `0x14067C030`
//!   (rotation), `0x14067C070` (`[GameMan+0xBF0]`), `0x14067C0D0` (0). Leaving the session and a save
//!   reload then put the guest there in its own world (live switch `guest_end_place`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use eldenring::cs::{BonfireWarpParam, CSSessionManager, LobbyState, SoloParamRepository, WorldChrMan};
use fromsoftware_shared::Subclass;

const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const REST_SETTER_OFFSET: usize = 0x1_405f_57e0 - 0x1_4000_0000;
const REST_SETTER_PROLOGUE: [u8; 15] = [0x4C, 0x8B, 0xDC, 0x57, 0x48, 0x81, 0xEC, 0x90, 0x00, 0x00, 0x00, 0x49, 0xC7, 0x43, 0x88];
/// A grace this far from the player (in its block's coordinates) is not the one it rested at.
const GRACE_NEAR: f32 = 25.0;

static BASE: AtomicUsize = AtomicUsize::new(0);
static LAST: Mutex<Option<[u32; 10]>> = Mutex::new(None);
const SAVE_ENTRY_OFFSET: usize = 0x1_4067_cc40 - 0x1_4000_0000;
const SAVE_ENTRY_PROLOGUE: [u8; 14] = [0x48, 0x8B, 0xC4, 0x44, 0x88, 0x40, 0x18, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56];

const GET_BLOCK: (usize, &[u8]) = (0x1_4065_6630 - 0x1_4000_0000, &[0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30]);
const GET_POS: (usize, &[u8]) = (0x1_4065_66a0 - 0x1_4000_0000, &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x40]);
const GET_ROT: (usize, &[u8]) = (0x1_4065_65b0 - 0x1_4000_0000, &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x40]);
const GET_BF0: (usize, &[u8]) = (0x1_4067_9f30 - 0x1_4000_0000, &[0x48, 0x8B, 0x05]);
const SET_BLOCK: (usize, &[u8]) = (0x1_4067_c0a0 - 0x1_4000_0000, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9]);
const SET_POS: (usize, &[u8]) = (0x1_4067_c100 - 0x1_4000_0000, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9]);
const SET_ROT: (usize, &[u8]) = (0x1_4067_c030 - 0x1_4000_0000, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9]);
const SET_B20: (usize, &[u8]) = (0x1_4067_c070 - 0x1_4000_0000, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9]);
const SET_B24: (usize, &[u8]) = (0x1_4067_c0d0 - 0x1_4000_0000, &[0x44, 0x0F, 0xB6, 0xC1, 0x84, 0xC9]);

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

#[repr(C, align(16))]
#[derive(Default)]
struct Vec4([f32; 4]);

/// Point home slot 0 at this guest's place in the host's world, now (see the module notes). Called just
/// before a save and just before the trip home.
pub fn record_end_place(why: &str) {
    let _ = std::panic::catch_unwind(|| record(why));
}

fn record(why: &str) {
    let gm = game_man();
    if gm < 0x10000 || !crate::solo_rules::live_guest_end_place() || peek::<u8>(gm + 0xbca) == 0 || crate::boss_rules::held() {
        return;
    }
    // Owner's rule 5: only a spot this character can reach in its own world (else the slot keeps its join-time spot
    // on a save, and the trip home goes to its own last grace: see `before_return_target`).
    if let Some((false, why_not)) = reachable_here() {
        log::info!("grace_watch: {why} — the guest's spot is not reachable in its own world ({why_not}); its home point is left as it is");
        return;
    }
    let Some((block, pos, rot)) = own_spot() else { return };
    if !write_slot(0, block, pos, rot) {
        return;
    }
    log::info!(
        "grace_watch: {why} — the guest's home point is where it stands in the host's world: block {block:#x} ({:.1}, {:.1}, {:.1})",
        pos[0], pos[1], pos[2]
    );
}

/// Whether every home-slot function reads as expected (warned once if not).
fn slot_functions_ok(base: usize) -> bool {
    let fns = [GET_BLOCK, GET_POS, GET_ROT, GET_BF0, SET_BLOCK, SET_POS, SET_ROT, SET_B20, SET_B24];
    if base == 0 || fns.iter().any(|(off, bytes)| !code_reads(base + off, bytes)) {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!("grace_watch: a home-slot function does not read as expected; home points are not written");
        }
        return false;
    }
    true
}

/// This player's last safe ground spot (its replay recorder: block, block-local position, rotation), while alive.
pub(crate) fn own_spot() -> Option<(u32, [f32; 3], [f32; 3])> {
    let base = BASE.load(Ordering::Relaxed);
    if !slot_functions_ok(base) {
        return None;
    }
    // 2026-12-05 (`fight_needs_boss_here`, docs/plans/2026-12-05/01): the death flag can be clear at 0 HP (the game's
    // per-character death handler clears it); HP and the hold decide. Read before the player is borrowed below.
    let rule = crate::solo_rules::live_fight_needs_boss_here().then(crate::boss_rules::alive_for_places);
    let player = crate::sdk::with_active_main_player(|p| {
        let alive = rule.unwrap_or_else(|| !p.superclass().chr_flags1c5.death_flag());
        (alive && peek::<usize>(p as *mut eldenring::cs::PlayerIns as usize + 0x5c8) >= 0x10000)
            .then_some(p as *mut eldenring::cs::PlayerIns as usize)
    })
    .flatten()?;
    let mut block = 0u32;
    let mut pos = Vec4::default();
    let mut rot_scratch = Vec4::default();
    // SAFETY: byte-checked game functions with the shapes the game's own slot recorder (0x140AFEED0) uses, on the game
    // thread: getters (PlayerIns, out) reading its replay recorder (checked non-null).
    let rot = unsafe {
        let get_block = std::mem::transmute::<usize, extern "win64" fn(usize, *mut u32) -> *const u32>(base + GET_BLOCK.0);
        let get_pos = std::mem::transmute::<usize, extern "win64" fn(usize, *mut Vec4) -> *const f32>(base + GET_POS.0);
        let get_rot = std::mem::transmute::<usize, extern "win64" fn(usize, *mut Vec4) -> *const f32>(base + GET_ROT.0);
        get_block(player, &mut block);
        get_pos(player, &mut pos);
        let r = get_rot(player, &mut rot_scratch);
        if r.is_null() || block == 0 || block == u32::MAX {
            return None;
        }
        [*r, *r.add(1), *r.add(2)]
    };
    Some((block, [pos.0[0], pos.0[1], pos.0[2]], rot))
}

/// Write home slot `slot` (0 or 1): block, block-local position, rotation, +0xB20/+0xB50 from GameMan's +0xBF0 and
/// entity 0 (use the position), as the game's slot recorder writes it. The slot's "use me" flag is not touched.
pub(crate) fn write_slot(slot: u8, block: u32, pos: [f32; 3], rot: [f32; 3]) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    if slot > 1 || !slot_functions_ok(base) {
        return false;
    }
    let pos = Vec4([pos[0], pos[1], pos[2], 0.0]);
    let rot = Vec4([rot[0], rot[1], rot[2], 0.0]);
    let mut bf0 = 0u32;
    let zero = 0u32;
    // SAFETY: byte-checked GameMan getter (out) and slot setters (slot, value / &value), on the game thread.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(*mut u32) -> *const u32>(base + GET_BF0.0)(&mut bf0);
        let set_ref = |off: usize, value: *const u8| {
            std::mem::transmute::<usize, extern "win64" fn(u8, *const u8)>(base + off)(slot, value);
        };
        set_ref(SET_POS.0, pos.0.as_ptr().cast());
        set_ref(SET_ROT.0, rot.0.as_ptr().cast());
        set_ref(SET_BLOCK.0, (&block as *const u32).cast());
        std::mem::transmute::<usize, extern "win64" fn(u8, u32)>(base + SET_B20.0)(slot, bf0);
        set_ref(SET_B24.0, (&zero as *const u32).cast());
    }
    true
}

/// This character's own world, read while it is there (world type 0): its lit graces' flags and its last grace.
struct OwnWorld {
    name: String,
    lit: std::collections::HashSet<u32>,
    last_grace: u32,
}
static OWN: Mutex<Option<OwnWorld>> = Mutex::new(None);
static OWN_LOAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
static OWN_TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Dungeons (and legacy maps): the nearest grace of the spot's block must be this close and lit at home.
const REACH_DUNGEON: f32 = 150.0;
/// Open-world tiles (areas 60, 61): larger blocks, sparser graces.
const REACH_OPEN: f32 = 400.0;

fn snapshot_own_world() {
    let gm = game_man();
    if gm < 0x10000 || peek::<u8>(gm + 0xbca) != 0 || crate::sdk::with_active_main_player(|_| ()).is_none() {
        return;
    }
    let load = crate::world_load::seq();
    let periodic = OWN_TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(600);
    if OWN_LOAD.swap(load, Ordering::Relaxed) == load && !periodic {
        return;
    }
    let flags = crate::flag_sync::grace_flags();
    if flags.is_empty() {
        OWN_LOAD.store(u32::MAX, Ordering::Relaxed);
        return;
    }
    let lit: std::collections::HashSet<u32> = flags.into_iter().filter(|f| crate::flag_sync::read_flag(*f) == Some(true)).collect();
    let last_grace = peek::<u32>(gm + 0xb60);
    let name = crate::flag_sync::own_name();
    let changed = OWN.lock().ok().is_some_and(|o| o.as_ref().is_none_or(|o| o.lit.len() != lit.len() || o.last_grace != last_grace || o.name != name));
    if changed {
        log::info!("grace_watch: own world: {} graces lit, last grace {last_grace} ({name})", lit.len());
    }
    if let Ok(mut o) = OWN.lock() {
        *o = Some(OwnWorld { name, lit, last_grace });
    }
}

/// Whether a grace flag is lit in this character's own world: its own save's bit (every change of a session reaches it
/// at once, flag_sync's `home_write` and the grace groups), else its snapshot; a grace of a world era (Farum Azula,
/// Ashen Leyndell, Enir-Ilim, old Leyndell) only if its own world is in that era (docs/WORLD-CHANGES-PLAN.md fixes 3
/// and 5).
fn lit_at_home(flag: u32) -> bool {
    let lit = match crate::flag_sync::home_value(flag) {
        Some(state) => state,
        None => {
            let name = crate::flag_sync::own_name();
            OWN.lock().ok().is_some_and(|o| o.as_ref().is_some_and(|o| o.name == name && o.lit.contains(&flag)))
        }
    };
    if !lit || !crate::solo_rules::live_world_changes() {
        return lit;
    }
    crate::flag_sync::era_ok(flag, |f| crate::flag_sync::home_value(f) == Some(true))
}

/// A grace's place in one coordinate frame per group of maps that share it: the open world's tiles (areas 60, 61, 256 m
/// level-00 tiles) on one grid, Leyndell and Ashen Leyndell (m11_00 / m11_05) together, every other map on its own.
/// Review 2026-12-03: comparing every map of an area mixed maps with their own origins (Belurat m20_00 and Enir-Ilim
/// m20_01) and open-world tiles' local positions.
fn grace_frame(area: u8, gx: u8, gz: u8, pos: [f32; 3]) -> ((u8, u8), [f32; 3]) {
    match area {
        60 | 61 => ((area, u8::MAX), [f32::from(gx) * 256.0 + pos[0], pos[1], f32::from(gz) * 256.0 + pos[2]]),
        11 if gx == 0 || gx == 5 => ((11, 0), pos),
        _ => ((area, gx), pos),
    }
}

/// The lit-at-home grace nearest to the grace of respawn id `respawn` (in the same coordinate frame, [`grace_frame`]):
/// its respawn id.
fn nearest_lit_grace(respawn: u32) -> Option<u32> {
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        let rows: Vec<_> = repo.rows::<BonfireWarpParam>().map(|(_, r)| r).collect();
        let from = rows.iter().find(|r| r.bonfire_entity_id() != 0 && r.bonfire_entity_id() + 1000 == respawn)?;
        macro_rules! frame_of {
            ($r:expr) => {
                grace_frame($r.area_no(), $r.grid_x_no(), $r.grid_z_no(), [$r.pos_x(), $r.pos_y(), $r.pos_z()])
            };
        }
        let (frame, at) = frame_of!(from);
        rows.iter()
            .filter(|r| r.bonfire_entity_id() != 0 && r.eventflag_id() != 0 && r.eventflag_id() != from.eventflag_id())
            .filter_map(|r| {
                let (f, p) = frame_of!(r);
                (f == frame).then(|| (r, (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2)))
            })
            .filter(|(r, _)| lit_at_home(r.eventflag_id()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(r, _)| r.bonfire_entity_id() + 1000)
    })
    .flatten()
}

/// (reachable, why) for where this game's player stands (None: no reading). Owner's rule 5: "the guest appears at
/// its last spot in the host's world if that spot is reachable in its own world; otherwise at its own last grace."
/// Static analysis (docs/PORT-2.7.2.0.md item 63): the game has no reachability check at all; the test here is the
/// nearest grace of the spot's map block, lit in this character's own world and near enough (arena graces appear
/// only after the kill, so this also means the boss there is dead; it errs toward the grace).
pub(crate) fn reachable_here() -> Option<(bool, String)> {
    if OWN.lock().ok().is_none_or(|o| o.is_none()) {
        return Some((false, "no reading of its own world yet".to_string()));
    }
    let (block, x, y, z) = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().map(|p| {
            let player = &**p;
            let bp = &player.block_position;
            (i32::from(player.current_block_id) as u32, bp.x, bp.y, bp.z)
        })
    })
    .flatten()?;
    let (area, gx, gz) = ((block >> 24) as u8, (block >> 16) as u8, (block >> 8) as u8);
    let reach = if area == 60 || area == 61 { REACH_OPEN } else { REACH_DUNGEON };
    let nearest = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>()
            .filter(|(_, r)| r.area_no() == area && r.grid_x_no() == gx && r.grid_z_no() == gz && r.eventflag_id() != 0)
            .map(|(_, r)| {
                let d = ((r.pos_x() - x).powi(2) + (r.pos_y() - y).powi(2) + (r.pos_z() - z).powi(2)).sqrt();
                (r.eventflag_id(), d)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    })
    .flatten();
    // Spec 2026-12-05b/06 item 7: the id is the grace's event flag (BonfireWarpParam's eventflag_id, e.g. 71800), not a
    // row index or an entity id; the line says so.
    Some(match nearest {
        None => (false, format!("block {block:#x} has no grace")),
        Some((flag, d)) if d > reach => (false, format!("nearest grace (flag {flag}) is {d:.0} m away")),
        Some((flag, d)) if !lit_at_home(flag) => (false, format!("nearest grace (flag {flag}, {d:.0} m) is not lit in its own world")),
        Some((flag, d)) => (true, format!("nearest grace (flag {flag}, {d:.0} m) is lit at home")),
    })
}

/// The grace flag of a respawn id (bonfireEntityId + 1000).
fn grace_flag_of(respawn_id: u32) -> Option<u32> {
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>()
            .find(|(_, r)| r.bonfire_entity_id() != 0 && r.bonfire_entity_id() + 1000 == respawn_id)
            .map(|(_, r)| r.eventflag_id())
    })
    .flatten()
}

const RETURN_TARGET_OFFSET: usize = 0x1_4059_5bf0 - 0x1_4000_0000;
const RETURN_TARGET_PROLOGUE: [u8; 17] =
    [0x40, 0x55, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x45, 0xE8, 0xFE, 0xFF, 0xFF, 0xFF];
/// Its callers that do not leave the host's world: a guest's death (it reloads there, solo_rules 12) and the host's
/// kick.
const RETURN_TARGET_STAYS: [usize; 2] = [0x5A_93C5, 0x5A_8CD5];

/// The trip home's target `0x140595BF0(proxy)` (every go-home handler calls it after setting home slot 0's flag, and
/// before the warp): slot 0 (+0xB28) -> its block; else slot 1; else the last grace (+0xB60, +0xB5F -> the grace
/// path). For a guest leaving another's world: the spot it stands on if reachable at home (slot 0 written now,
/// before the target is read — the earlier write at the warp core came after it, so the spot was converted against
/// the old block), else its last grace if lit at home, else its own world's last grace: B60/B5F/B6C set as fast travel
/// sets them and the slot flags B28/B58 cleared, so the game takes its own grace branch.
fn before_return_target(caller: usize) {
    // 2026-12-03 (test 2): a guest's death reload goes to the host (respawn_target).
    if caller == RETURN_TARGET_STAYS[0] {
        crate::respawn_target::before_death_reload();
        return;
    }
    // 2026-12-03: the host's held death respawns next to a living player (respawn_target).
    if caller == RETURN_TARGET_STAYS[1] {
        crate::respawn_target::before_host_death_reload();
        return;
    }
    let gm = game_man();
    if gm < 0x10000 || peek::<u8>(gm + 0xbca) == 0 || !crate::solo_rules::live_guest_end_place() || RETURN_TARGET_STAYS.contains(&caller) {
        return;
    }
    if crate::pseudo_multi::ceremony_on() {
        return;
    }
    let alive = crate::sdk::with_active_main_player(|p| !p.superclass().chr_flags1c5.death_flag()).unwrap_or(false);
    if in_session() && alive {
        // The fork's go-home skip keeps this player in the host's world.
        return;
    }
    let reach = reachable_here();
    log::info!("grace_watch: trip home (caller rva {caller:#x}): reachable {reach:?}");
    if alive && !crate::boss_rules::held() && reach.as_ref().is_some_and(|r| r.0) {
        record("going home");
        return;
    }
    let current = peek::<u32>(gm + 0xb60);
    let own_last = OWN.lock().ok().and_then(|o| o.as_ref().map(|o| o.last_grace)).unwrap_or(0);
    let still_lit = |id: u32| id != 0 && grace_flag_of(id).is_some_and(lit_at_home);
    let grace = if still_lit(current) {
        current
    } else if still_lit(own_last) || !crate::solo_rules::live_world_changes() {
        own_last
    } else if let Some(near) = nearest_lit_grace(own_last).or_else(|| nearest_lit_grace(current)) {
        // Its own last grace is gone at home (a world change done together turned it off): the nearest lit one.
        log::info!("grace_watch: its own last grace {own_last} is not lit at home any more — the nearest lit grace {near}");
        near
    } else {
        own_last
    };
    if grace == 0 {
        log::info!("grace_watch: no grace known for the trip home; the game's own home point is kept");
        return;
    }
    log::info!("grace_watch: the trip home goes to grace {grace} (last grace {current}, own world's {own_last})");
    // SAFETY: GameMan's own respawn and home-slot fields, written as its setters 0x14067BF60 / 0x14067BA30 write the
    // grace (flag 1, as fast travel) and with the slot flags cleared, on the game thread before the target is read.
    unsafe {
        ((gm + 0xb60) as *mut u32).write_volatile(grace);
        ((gm + 0xb5f) as *mut u8).write_volatile(1);
        ((gm + 0xb6c) as *mut u32).write_volatile(grace);
        ((gm + 0xb28) as *mut u8).write_volatile(0);
        ((gm + 0xb58) as *mut u8).write_volatile(0);
    }
}

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let setter = base + REST_SETTER_OFFSET;
    if code_reads(setter, &REST_SETTER_PROLOGUE) {
        // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
        // callback only reads the id argument (rdx) and logs.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                "grace_watch: REST_SETTER_OFFSET",
                setter,
                |regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(|| {
                        let id = peek::<u32>((*regs).rdx as usize);
                        log::info!("grace_watch: a rest sets the respawn point to {id} (world type {})", peek::<u8>(game_man() + 0xbca));
                    });
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        if let Ok(h) = hook {
            std::mem::forget(h);
        }
    }
    let target = base + RETURN_TARGET_OFFSET;
    if code_reads(target, &RETURN_TARGET_PROLOGUE) {
        // SAFETY: a byte-checked entry (push/mov/sub only in the stolen bytes); the callback reads the return address
        // and writes GameMan's own home fields before the original reads them.
        let hook = unsafe {
            crate::hook::place_jmp_back(
                "grace_watch: RETURN_TARGET_OFFSET",
                target,
                |regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(|| {
                        let rsp = (*regs).rsp as usize;
                        let caller = peek::<usize>(rsp).wrapping_sub(BASE.load(Ordering::Relaxed));
                        before_return_target(caller);
                    });
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("grace_watch: the trip home's target hooked at {target:#x}");
            }
            Err(e) => log::warn!("grace_watch: the trip home's target hook failed: {e:?}"),
        }
    } else {
        log::warn!("grace_watch: the trip home's target at {target:#x} does not read as expected; not hooked");
    }
    let site = base + SAVE_ENTRY_OFFSET;
    if !code_reads(site, &SAVE_ENTRY_PROLOGUE) {
        log::warn!("grace_watch: the save entry at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
    // callback records the home slot on the thread that requests the save, before the save is built.
    // One hook per site: solo_feel's save log (read-only) runs from this hook too.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "grace_watch: SAVE_ENTRY_OFFSET",
            site,
            |regs: *mut ilhook::x64::Registers| {
                record_end_place("saving");
                crate::solo_feel::save_entry(regs);
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("grace_watch: save entry hooked at {site:#x} (the end place, and solo_feel's save log)");
        }
        Err(e) => log::warn!("grace_watch: save entry hook failed: {e:?}"),
    }
}

pub(crate) fn game_man() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 { 0 } else { peek::<usize>(base + GAME_MAN_OFFSET) }
}

fn in_session() -> bool {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .is_some_and(|l| matches!(l, LobbyState::Host | LobbyState::Client))
}

fn fields(gm: usize) -> [u32; 10] {
    [
        u32::from(peek::<u8>(gm + 0xb5e)),
        u32::from(peek::<u8>(gm + 0xb5f)),
        peek::<u32>(gm + 0xb60),
        peek::<u32>(gm + 0xb64),
        peek::<u32>(gm + 0xb68),
        peek::<u32>(gm + 0xb6c),
        peek::<u32>(gm + 0xb00),
        u32::from(peek::<u8>(gm + 0xb28)),
        u32::from(peek::<u8>(gm + 0xb58)),
        u32::from(peek::<u8>(gm + 0xbca)),
    ]
}

/// The grace this game's player is at: its respawn id (bonfireEntityId + 1000), the nearest grace of the
/// player's map block, and how far it is.
fn grace_here() -> Option<(u32, f32)> {
    let (block, x, y, z) = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().and_then(|p| {
            let player = &**p;
            player.superclass().chr_flags1c8.is_active().then(|| {
                let bp = &player.block_position;
                (i32::from(player.current_block_id) as u32, bp.x, bp.y, bp.z)
            })
        })
    })
    .flatten()?;
    let (area, gx, gz) = ((block >> 24) as u8, (block >> 16) as u8, (block >> 8) as u8);
    crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>()
            .filter(|(_, r)| r.area_no() == area && r.grid_x_no() == gx && r.grid_z_no() == gz && r.bonfire_entity_id() != 0)
            .map(|(_, r)| {
                let d = ((r.pos_x() - x).powi(2) + (r.pos_y() - y).powi(2) + (r.pos_z() - z).powi(2)).sqrt();
                (r.bonfire_entity_id() + 1000, d)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    })
    .flatten()
}

/// The grace this game's player rests at (its respawn id, the distance in m), for solo_rules' guest-rest probe (spec
/// 2026-12-09/01).
pub(crate) fn rest_grace() -> Option<(u32, f32)> {
    grace_here()
}

/// From solo_rules' rest hook: this game's player (a guest) rested at a grace in the host's world. The
/// From solo_rules' rest hook: this game's player (a guest) rested at a grace in the host's world. The
/// moment the rest's respawn point matters: written now if the game did not set it to this grace.
pub fn on_guest_rest() {
    let _ = std::panic::catch_unwind(|| {
        let here = grace_here();
        log::info!("grace_watch: the guest rested; nearest grace of its block: {here:?} (respawn id, distance m)");
        let gm = game_man();
        let Some((id, d)) = here else { return };
        if d > GRACE_NEAR || gm < 0x10000 || !crate::solo_rules::live_guest_last_grace() || peek::<u8>(gm + 0xbca) == 0 {
            return;
        }
        let was = peek::<u32>(gm + 0xb60);
        if was == id {
            log::info!("grace_watch: the guest's last grace is already {id}");
            return;
        }
        log::info!("grace_watch: the guest's last grace was {was}; setting it to {id} (the grace it rested at)");
        // SAFETY: GameMan's own respawn fields, written as its setters 0x14067BF60 (id, flag 1 as fast
        // travel) and 0x14067BA30 write them, on the game thread (inside the rest's wait step).
        unsafe {
            ((gm + 0xb60) as *mut u32).write_volatile(id);
            ((gm + 0xb5f) as *mut u8).write_volatile(1);
            ((gm + 0xb6c) as *mut u32).write_volatile(id);
        }
    });
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(snapshot_own_world);
    let _ = std::panic::catch_unwind(|| {
        let gm = game_man();
        // Spec 2026-12-05b/06 item 7: not while this game's player is out of the world (a load, a quit to the title);
        // the last values are kept and compared again afterwards.
        if gm < 0x10000 || !crate::runes::world_readable_for_logs() {
            return;
        }
        let now = fields(gm);
        if let Ok(mut last) = LAST.lock()
            && last.replace(now) != Some(now)
            && in_session()
        {
            log::info!(
                "grace_watch: GameMan b5e {} b5f {} b60 {} b64 {} b68 {} b6c {} | home b00 {:#x} b28 {} b58 {} | world type {}",
                now[0], now[1], now[2], now[3], now[4], now[5], now[6], now[7], now[8], now[9]
            );
        }
    });
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn graces_are_compared_only_in_a_shared_coordinate_frame() {
        // Open-world tiles join one grid: 10 m apart across a tile edge.
        let (a, pa) = grace_frame(60, 42, 36, [250.0, 0.0, 0.0]);
        let (b, pb) = grace_frame(60, 43, 36, [4.0, 0.0, 0.0]);
        assert_eq!(a, b);
        assert!((pb[0] - pa[0] - 10.0).abs() < 0.01);
        // Leyndell and Ashen Leyndell share one; the Roundtable and Belurat / Enir-Ilim do not.
        assert_eq!(grace_frame(11, 0, 0, [0.0; 3]).0, grace_frame(11, 5, 0, [0.0; 3]).0);
        assert_ne!(grace_frame(11, 0, 0, [0.0; 3]).0, grace_frame(11, 10, 0, [0.0; 3]).0);
        assert_ne!(grace_frame(20, 0, 0, [0.0; 3]).0, grace_frame(20, 1, 0, [0.0; 3]).0);
    }
}
