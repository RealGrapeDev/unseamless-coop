//! Who a boss fights (docs/plans/2026-12-07c/04-boss-targets-probe.md, PORT item 129). Owner: "When the host died, the
//! boss simply stopped moving and attacking", "godrick did not interact with them and the guest had infinite stamina
//! due to not being in combat". It hooks nothing; it reads once a frame from `features/session_actions.rs`.
//!
//! - **The fight** ([`fight_bosses`]): boss_rules' fight while it is on, and, because boss_rules drops its own fight
//!   mark on the frame this player's HP reaches 0 (the very case fix A is for), kept through this player's death in it
//!   (dead or held) until a load, this player alive again outside a fight, or [`DEAD_FIGHT_MAX`]; its bosses are then
//!   boss_rules' fight bosses (`boss_view().fight`, the slots that last counted). partner_motion's fight lines use it
//!   too, so a dead host's fight lines keep the fight's own caps.
//! - **The target lines** (live switch `boss_target_watch`, probe; host): while the fight is on, each of the
//!   fight's bosses (resolved by handle every frame, nothing kept across frames but handles) once a second and on every
//!   target change: its animation, HP and AI target named `this player`, `peer copy #i` (its player-set index), `none`,
//!   `other (..)` or `unknown (..)`, with the target's HP and state; the same lines at the host's own death (0, 1, 6 and
//!   10 s) and at every cutscene end of the fight; every other player's copy (chr type, team, HP, made by a join or a
//!   rebuild, entry status / update) at fight on and every 5 s, and each time it appears in the player set (every host
//!   frame in a session, fight or not; labelled by rebuild_players' last rebuild at that moment, with its age); the
//!   fight's own world flags (Godrick's 10009201/02/04, R5) on change. On a guest: its own chr type and team at every
//!   load and fight on. On both: the sprint stamina line (stamina spent per second over 5 s of sprinting in a fight).
//! - **The retarget** (live switch `boss_retarget`, host only; owner decision 9): a fight boss whose target is this
//!   game's dead or held player while another player lives in the fight gets the game's own 2004[16] pair, the target
//!   clear `0x1402CA4F0` and the replan `0x1402CA830`, on the game thread; a boss with no target for 3 s gets the replan
//!   alone (`unseamless_core::boss_target`). No target is ever written: the AI chooses again by its own rules.
//! - **The target share** (live switch `boss_target_share`, host only; docs/plans/2026-12-11/08): a fight boss that fix
//!   A and fix B leave alone, which has named this living, free player for 20 s while a living partner copy hit it at
//!   least 3 times in those 20 s (combat_watch's hit record, [`note_copy_hit`]), gets the same checked clear and replan
//!   pair, at most every 20 s and 6 times a fight (`unseamless_core::boss_target::share_nudge`); its target is read
//!   back at +1 s and +5 s. With the switch on, each target line also names the boss's distance to the host and to each
//!   copy, and its team type (log only).
//! - **The guest in battle** (live switch `guest_in_battle`): reserved, not built (R2 named no game setter for the
//!   player's battle state); one install line says so.
//!
//! The target read (static, 2.7.2.0): ChrIns vtable +0x1D0 (EnemyIns: `0x1404D0580`, the ComManipulator at +0x580
//! while its type is 5 = Com, else null: a character another game runs has none here), its +0xC0 (the AI), +0xC950 (the
//! `CSTargetingSystem`), `0x14033E830(targeting system)` = the current target accessor or null. A
//! `CSChrInsHandleTargetAccessor` holds the target's FieldInsHandle at +8; an object, sound or remembered-spot target has
//! another class. Every function called here is byte-checked at install (the whole function) and every object's class
//! is checked by its vtable before it is used; an unreadable step reads `unknown` and nothing acts. Every field is read
//! through `patch::field` (an object below 0x10000 reads the default), a character's modules too (a copy at entry
//! status 2 may not have them wired yet: its HP reads unknown).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{
    CSChrDataModule, CSChrPhysicsModule, CSChrTimeActModule, CSChrTimeActModuleAnim, CSSessionManager, ChrIns, ChrInsModuleContainer, LobbyState, WorldChrMan,
};
use fromsoftware_shared::Subclass;
use unseamless_core::boss_target::{self, Act, CopyHits, Facts, ShareFacts, Target};

use crate::door_watch::take_line;
use crate::patch::field;

/// EnemyIns's vtable +0x1D0 (the AI holder getter): the ComManipulator while the AI runs in this game, else null.
const AI_GETTER_OFFSET: usize = 0x1_404d_0580 - 0x1_4000_0000;
const AI_GETTER_PROLOGUE: [u8; 48] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0x48, 0x8B, 0x89, 0x80, 0x05, 0x00, 0x00, 0x48, 0x8B, 0x01, 0xFF, 0x50,
    0x10, 0x83, 0xF8, 0x05, 0x75, 0x0D, 0x48, 0x8B, 0x83, 0x80, 0x05, 0x00, 0x00, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3, 0x33, 0xC0,
    0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
];
/// The targeting system's current target (reads only: its search slots' lists).
const TARGET_NOW_OFFSET: usize = 0x1_4033_e830 - 0x1_4000_0000;
const TARGET_NOW_PROLOGUE: [u8; 153] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8D, 0x59, 0x10, 0x48, 0x8B, 0xCB, 0xE8, 0xEE, 0x44, 0x00, 0x00, 0x48, 0x8B, 0xCB,
    0x84, 0xC0, 0x75, 0x12, 0xE8, 0xA2, 0x28, 0x00, 0x00, 0x48, 0x8B, 0xC8, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xE9, 0xD5, 0xAB, 0xFF,
    0xFF, 0xE8, 0xC0, 0x2A, 0x00, 0x00, 0x48, 0x8B, 0xCB, 0x84, 0xC0, 0x75, 0x12, 0xE8, 0xA4, 0x25, 0x00, 0x00, 0x48, 0x8B, 0xC8,
    0x48, 0x83, 0xC4, 0x20, 0x5B, 0xE9, 0xB7, 0xAB, 0xFF, 0xFF, 0xE8, 0x82, 0x3B, 0x00, 0x00, 0x48, 0x8B, 0xCB, 0x84, 0xC0, 0x75,
    0x19, 0x33, 0xD2, 0xE8, 0xD4, 0x26, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x30, 0x48, 0x8B, 0xC8, 0x48, 0x83, 0xC4, 0x20, 0x5B,
    0xE9, 0x92, 0xAB, 0xFF, 0xFF, 0xE8, 0x5D, 0x29, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x75, 0xC4, 0x48, 0x8B, 0xCB, 0xE8, 0xB0, 0x48,
    0x00, 0x00, 0x84, 0xC0, 0x74, 0x0D, 0x48, 0x8B, 0xCB, 0xE8, 0x84, 0x28, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x75, 0xAB, 0x33, 0xC0,
    0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
];
/// 2004[16]'s helper: the character's targeting system vtable +0x18 (the clear).
const CLEAR_OFFSET: usize = 0x1_402c_a4f0 - 0x1_4000_0000;
const CLEAR_PROLOGUE: [u8; 67] = [
    0x48, 0x83, 0xEC, 0x28, 0x48, 0x85, 0xC9, 0x74, 0x33, 0x48, 0x8B, 0x01, 0xFF, 0x90, 0xD0, 0x01, 0x00, 0x00, 0x48, 0x85, 0xC0,
    0x74, 0x25, 0x48, 0x8B, 0x88, 0xC0, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC9, 0x74, 0x19, 0x48, 0x8B, 0x89, 0x50, 0xC9, 0x00, 0x00,
    0x48, 0x85, 0xC9, 0x74, 0x0D, 0x48, 0x8B, 0x01, 0xFF, 0x50, 0x18, 0xB0, 0x01, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x32, 0xC0, 0x48,
    0x83, 0xC4, 0x28, 0xC3,
];
/// 2004[20]'s helper: the replan request (the AI's replan mark, and on a Com-run character its command block's mark).
const REPLAN_OFFSET: usize = 0x1_402c_a830 - 0x1_4000_0000;
const REPLAN_PROLOGUE: [u8; 97] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x40, 0x32, 0xFF, 0x48, 0x8B, 0xD9, 0x48, 0x85, 0xC9, 0x74, 0x29,
    0x48, 0x8B, 0x01, 0xFF, 0x90, 0xD0, 0x01, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x1B, 0x48, 0x8B, 0x88, 0xC0, 0x00, 0x00, 0x00,
    0x48, 0x85, 0xC9, 0x74, 0x0F, 0x48, 0x81, 0xC1, 0xE8, 0xDE, 0x00, 0x00, 0xE8, 0x45, 0xBF, 0x00, 0x00, 0x40, 0xB7, 0x01, 0x48,
    0x8B, 0xCB, 0xE8, 0x9A, 0x83, 0x12, 0x00, 0x84, 0xC0, 0x40, 0x0F, 0xB6, 0xC7, 0x74, 0x08, 0x48, 0x8B, 0x4B, 0x18, 0xC6, 0x41,
    0x1A, 0x01, 0x48, 0x8B, 0x5C, 0x24, 0x30, 0x48, 0x83, 0xC4, 0x20, 0x5F, 0xC3,
];
/// The clear's body (CSTargetingSystem vtable +0x18): every search slot's entries marked invalid, its own target info
/// reset. Not called directly; checked so the pair does what was read.
const CLEAR_BODY_OFFSET: usize = 0x1_4033_a6c0 - 0x1_4000_0000;
const CLEAR_BODY_PROLOGUE: [u8; 54] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xE8, 0x82, 0x37, 0x00, 0x00, 0x48, 0x8D, 0x8B, 0xD0, 0x01, 0x00, 0x00,
    0xE8, 0x96, 0xED, 0xFF, 0xFF, 0x48, 0x8D, 0x8B, 0x0C, 0x03, 0x00, 0x00, 0xE8, 0x7A, 0xAD, 0x00, 0x00, 0xC7, 0x83, 0x14, 0x03,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
];
/// The replan's body (AI +0xDEE8): its replan byte set, and the owner's command block's replan mark.
const REPLAN_BODY_OFFSET: usize = 0x1_402d_67b0 - 0x1_4000_0000;
const REPLAN_BODY_PROLOGUE: [u8; 62] = [
    0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xC6, 0x41, 0x10, 0x01, 0x48, 0x8B, 0x09, 0xE8, 0x0B, 0xB8, 0xFE, 0xFF,
    0x48, 0x85, 0xC0, 0x74, 0x1E, 0x48, 0x8B, 0x0B, 0xE8, 0xFE, 0xB7, 0xFE, 0xFF, 0x48, 0x8B, 0xC8, 0x48, 0x8B, 0x10, 0xFF, 0x52,
    0x30, 0x48, 0x85, 0xC0, 0x74, 0x08, 0x48, 0x8B, 0x40, 0x18, 0xC6, 0x40, 0x1A, 0x01, 0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3,
];
/// RTTI vtables: the AI's targeting system and the target accessors' classes.
const TARGETING_SYSTEM_VTABLE: usize = 0x1_42a1_fae8 - 0x1_4000_0000;
const CHR_TARGET_VTABLE: usize = 0x1_42a1_e998 - 0x1_4000_0000;
const OBJ_TARGET_VTABLE: usize = 0x1_42a1_edc8 - 0x1_4000_0000;
const SOUND_TARGET_VTABLE: usize = 0x1_42a1_efc8 - 0x1_4000_0000;
const MEMORY_TARGET_VTABLE: usize = 0x1_42a1_f1c8 - 0x1_4000_0000;

/// ChrIns vtable slot of the AI holder getter.
const AI_GETTER_SLOT: usize = 0x1d0;
/// EnemyIns's manipulator pointer (read by the getter; checked non-null before the call).
const ENEMY_MANIPULATOR: usize = 0x580;
/// The ComManipulator's AI, the AI's targeting system, the targeting system's clear slot.
const MANIPULATOR_AI: usize = 0xc0;
const AI_TARGETING: usize = 0xc950;
const TARGETING_CLEAR_SLOT: usize = 0x18;
/// The command block the replan marks on a Com-run character (ChrIns +0x18; checked non-null before a replan).
const CHR_COMMANDS: usize = 0x18;
/// A character target's handle in its accessor.
const ACCESSOR_HANDLE: usize = 0x8;
/// ChrIns's handle and its player-set entry (SDK fields), the entry's status and update bytes.
const CHR_HANDLE: usize = std::mem::offset_of!(ChrIns, field_ins_handle);
const CHR_SET_ENTRY: usize = std::mem::offset_of!(ChrIns, chr_set_entry);
const CHR_TYPE: usize = std::mem::offset_of!(ChrIns, chr_type);
const TEAM_TYPE: usize = std::mem::offset_of!(ChrIns, team_type);
const ENTRY_STATUS: usize = 8;
/// A character's modules, its data and TimeAct modules, their HP and animation fields, its flag byte and death bit.
const CHR_MODULES: usize = std::mem::offset_of!(ChrIns, modules);
const MODULES_DATA: usize = std::mem::offset_of!(ChrInsModuleContainer, data);
const MODULES_TIME_ACT: usize = std::mem::offset_of!(ChrInsModuleContainer, time_act);
const DATA_HP: usize = std::mem::offset_of!(CSChrDataModule, hp);
const DATA_MAX_HP: usize = std::mem::offset_of!(CSChrDataModule, max_hp);
const TA_QUEUE: usize = std::mem::offset_of!(CSChrTimeActModule, anim_queue);
const TA_READ_IDX: usize = std::mem::offset_of!(CSChrTimeActModule, read_idx);
const TA_QUEUE_LEN: usize = 10;
const TA_ANIM_SIZE: usize = std::mem::size_of::<CSChrTimeActModuleAnim>();
const TA_ANIM_ID: usize = std::mem::offset_of!(CSChrTimeActModuleAnim, anim_id);
const CHR_FLAGS_1C5: usize = std::mem::offset_of!(ChrIns, chr_flags1c5);
const DEATH_FLAG_BIT: u8 = 0x80;
/// A character's physics module and its position (the target lines' distances, docs/plans/2026-12-11/08).
const MODULES_PHYSICS: usize = std::mem::offset_of!(ChrInsModuleContainer, physics);
const PHYSICS_POSITION: usize = std::mem::offset_of!(CSChrPhysicsModule, position);

/// Lines per fight: the target lines, the retarget's, the fight flags', the copies', the sprint lines.
const TARGET_LINES_MAX: u32 = 600;
const RETARGET_LINES_MAX: u32 = 60;
const FLAG_LINES_MAX: u32 = 100;
const COPY_LINES_MAX: u32 = 100;
const SPRINT_LINES_MAX: u32 = 60;
const SHARE_LINES_MAX: u32 = 40;
/// Lines per session: copies first seen, this guest's own type lines, unread bosses.
const FIRST_SEEN_MAX: u32 = 100;
const OWN_LINES_MAX: u32 = 50;
const UNREAD_MAX: u32 = 30;
static FIRST_SEEN_LINES: AtomicU32 = AtomicU32::new(0);
static OWN_LINES: AtomicU32 = AtomicU32::new(0);
static UNREAD_LINES: AtomicU32 = AtomicU32::new(0);

/// A boss line once a second; the copies every 5 s; the fight flags once a second.
const LINE_EVERY: Duration = Duration::from_secs(1);
const COPIES_EVERY: Duration = Duration::from_secs(5);
const FLAGS_EVERY: Duration = Duration::from_secs(1);
/// The host's death marks (seconds after its HP reached 0 in a fight).
const DEATH_MARKS: [u64; 4] = [0, 1, 6, 10];
/// A retarget's result is read back this long after it.
const READBACK_AFTER: Duration = Duration::from_secs(1);
/// A copy that appears this soon after rebuild_players set a member's join_wait was built by that rebuild.
const REBUILD_WINDOW: Duration = Duration::from_secs(5);
/// The fight is kept for a dead or held player at most this long (boss_rules' own hold limit).
const DEAD_FIGHT_MAX: Duration = Duration::from_secs(15 * 60);
/// Sprinting: on foot, at least this fast across the ground (m/s; a run is slower, Torrent is excluded).
const SPRINT_SPEED: f32 = 6.0;
/// A sprint line per this much sprinting.
const SPRINT_WINDOW: f32 = 5.0;
/// Frames further apart than this (a load, a pause) or faster than this (a warp) are not counted.
const SPRINT_GAP: f32 = 0.25;
const SPRINT_WARP: f32 = 30.0;

/// The fight flags read per boss map (R5: Godrick's 100092xx, toggled by EMEVD 2003[66] every 20-40 s in his fight;
/// meaning unknown). Keyed by the map area of a fight boss's handle (handle bits 56..63).
const FIGHT_FLAGS: [(u8, [u32; 3]); 1] = [(10, [10_009_201, 10_009_202, 10_009_204])];

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The target read's functions matched at install.
static READ_OK: AtomicBool = AtomicBool::new(false);
/// The clear and replan (and their bodies, and the targeting system's clear slot) matched at install.
static FIX_OK: AtomicBool = AtomicBool::new(false);

/// The partner copies' hits on the fight's bosses (docs/plans/2026-12-11/08, the share nudge's count), fed by
/// combat_watch's hit record on the game thread (its tick), read here.
static COPY_HITS: Mutex<CopyHits> = Mutex::new(CopyHits::new());

/// From combat_watch's hit record (game thread): another player's copy `copy` hit fight boss `boss` at `at_ms` (mono
/// ms). Kept only with `boss_target_share` on (off: build 27, nothing kept).
pub(crate) fn note_copy_hit(boss: u64, copy: u64, at_ms: u64) {
    if !crate::solo_rules::live_boss_target_share() {
        return;
    }
    if let Ok(mut hits) = COPY_HITS.try_lock() {
        hits.note(boss, copy, at_ms);
    }
}

/// The fight as boss_watch sees it: off; boss_rules' fight on (in load `load`); or kept for this player's death in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FightLatch {
    Idle,
    On { load: u32 },
    Dead { load: u32, since: Instant },
}

/// The latch's next value (pure): boss_rules' fight on -> on; off while this player is dead or held right after a frame
/// of it on in the same load -> kept (`Dead`), and kept while it stays dead or held in that load for at most
/// [`DEAD_FIGHT_MAX`]; anything else (alive with the fight off, a load, dead outside a fight) -> idle.
fn latch_step(prev: FightLatch, fight_on: bool, dead_or_held: bool, load: u32, now: Instant) -> FightLatch {
    if fight_on {
        return FightLatch::On { load };
    }
    if !dead_or_held {
        return FightLatch::Idle;
    }
    match prev {
        FightLatch::On { load: l } if l == load => FightLatch::Dead { load, since: now },
        FightLatch::Dead { load: l, since } if l == load && now.saturating_duration_since(since) <= DEAD_FIGHT_MAX => prev,
        _ => FightLatch::Idle,
    }
}

static FIGHT_LATCH: Mutex<FightLatch> = Mutex::new(FightLatch::Idle);

/// The fight's bosses (`u64::MAX` for an empty slot) while this player's boss fight is on, its own death in it
/// included; `None` outside one. boss_rules' `fight_on` goes off on the frame this player's HP reaches 0 (and stays
/// off while it is held), so a dead or held player keeps the fight it died in until a load, being alive again with no
/// fight, or [`DEAD_FIGHT_MAX`]; its bosses are then boss_rules' fight bosses (the slots that last counted). Steps the
/// latch (the same answer for any number of calls in a frame): boss_watch's tick every frame, partner_motion's fight
/// lines.
pub(crate) fn fight_bosses() -> Option<[u64; 3]> {
    let on = crate::boss_rules::fight_on();
    let dead_or_held = crate::solo_rules::player_alive() == Some(false) || crate::boss_rules::held();
    let latch = match FIGHT_LATCH.try_lock() {
        Ok(mut l) => {
            *l = latch_step(*l, on, dead_or_held, crate::world_load::seq(), Instant::now());
            *l
        }
        Err(_) => FightLatch::Idle,
    };
    if on {
        return Some(crate::boss_rules::fight_boss_handles().unwrap_or([u64::MAX; 3]));
    }
    matches!(latch, FightLatch::Dead { .. }).then(|| crate::boss_rules::boss_view().fight)
}

/// A fight boss's AI target and its target character's handle as this module's host read last stored them (for
/// claim_watch's owner line, docs/plans/2026-12-07/04, log only): `None` with `boss_target_watch` off, outside a fight,
/// on a guest (no read there) or for a handle that is none of the fight's bosses. A stored value only: no read, no call.
/// `Boss` keeps no read time, so no age.
pub(crate) fn target_now(handle: u64) -> Option<(Target, u64)> {
    if !crate::solo_rules::live_boss_target_watch() || handle as u32 == u32::MAX {
        return None;
    }
    let guard = STATE.try_lock().ok()?;
    let st = guard.as_ref()?;
    if !st.fight {
        return None;
    }
    st.bosses.iter().find(|b| b.handle == handle).map(|b| (b.target, b.target_handle))
}

/// The lines of [`guest_start_line`] this session.
static GUEST_START_LINES: AtomicU32 = AtomicU32::new(0);
const GUEST_START_LINES_MAX: u32 = 60;

/// Spec 2026-12-08/04's log list (boss_intro, on the host after a guest started a boss, once a second for 10 s): every
/// boss bar slot's boss as this game reads it: its anim, HP and AI target ("no AI of this game" when its AI does not
/// run here: who runs the boss for the guest). Log only, with `boss_target_watch` on; line `n` of `of`.
pub(crate) fn guest_start_line(n: u32, of: u32) {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !crate::solo_rules::live_boss_target_watch() {
        return;
    }
    let Some(p) = players() else { return };
    let mut parts = Vec::new();
    for handle in crate::boss_rules::boss_view().bars {
        if handle == 0 || handle as u32 == u32::MAX {
            continue;
        }
        match boss_chr(handle) {
            Ok(chr) => {
                let read = read_target(base, chr, &p);
                parts.push(boss_text(handle, chr, &read, &p, false));
            }
            Err(why) => parts.push(format!("boss {handle:#x} {why}")),
        }
    }
    if parts.is_empty() {
        parts.push("no boss bar up".to_string());
    }
    if take_line(&GUEST_START_LINES, GUEST_START_LINES_MAX, "boss_watch: guest start lines") {
        log::info!("boss_watch: after a guest start ({n}/{of}): {}", parts.join("; "));
    }
}

/// Byte-check the functions this module calls (no hook). One line each for the read and the fix; the reserved fix D
/// names why it is not built.
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let read = [("the AI holder getter", AI_GETTER_OFFSET, &AI_GETTER_PROLOGUE[..]), ("the current target", TARGET_NOW_OFFSET, &TARGET_NOW_PROLOGUE[..])];
    let read_bad: Vec<&str> = read.iter().filter(|(_, o, p)| !crate::door_watch::code_matches(base + o, p)).map(|(n, _, _)| *n).collect();
    READ_OK.store(read_bad.is_empty(), Ordering::Relaxed);
    if read_bad.is_empty() {
        log::info!("boss_watch: the boss target read checked (the AI holder getter, the current target)");
    } else {
        log::warn!("boss_watch: {} differ - every boss target reads unknown and boss_retarget stays off", read_bad.join(", "));
    }
    let fix = [
        ("the target clear", CLEAR_OFFSET, &CLEAR_PROLOGUE[..]),
        ("the replan", REPLAN_OFFSET, &REPLAN_PROLOGUE[..]),
        ("the clear's body", CLEAR_BODY_OFFSET, &CLEAR_BODY_PROLOGUE[..]),
        ("the replan's body", REPLAN_BODY_OFFSET, &REPLAN_BODY_PROLOGUE[..]),
    ];
    let mut fix_bad: Vec<&str> = fix.iter().filter(|(_, o, p)| !crate::door_watch::code_matches(base + o, p)).map(|(n, _, _)| *n).collect();
    if field::<usize>(base, TARGETING_SYSTEM_VTABLE + TARGETING_CLEAR_SLOT) != base + CLEAR_BODY_OFFSET {
        fix_bad.push("the targeting system's clear slot");
    }
    FIX_OK.store(read_bad.is_empty() && fix_bad.is_empty(), Ordering::Relaxed);
    if !read_bad.is_empty() {
        log::warn!("boss_retarget: off (the target read differs)");
    } else if fix_bad.is_empty() {
        log::info!("boss_retarget: the game's target clear and replan checked (2004[16]/[20] helpers)");
    } else {
        log::warn!("boss_retarget: {} differ - the fix stays off", fix_bad.join(", "));
    }
    log::info!(
        "guest_in_battle: reserved, not built (research R2 named no game setter for a player's battle state: the free sprint's option is registered only in the protected code; PORT item 129)"
    );
}

/// What a boss's target accessor is, by its class (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Chr,
    Object,
    Sound,
    Memory,
    UnknownClass,
}

fn accessor_kind(vtable_rva: usize) -> Kind {
    match vtable_rva {
        CHR_TARGET_VTABLE => Kind::Chr,
        OBJ_TARGET_VTABLE => Kind::Object,
        SOUND_TARGET_VTABLE => Kind::Sound,
        MEMORY_TARGET_VTABLE => Kind::Memory,
        _ => Kind::UnknownClass,
    }
}

/// A character target named by handle (pure): an empty handle is no target, this game's player's handle is this
/// player, a handle in the player set (`copies`, indexed by player-set slot, `u64::MAX` where none) is that copy,
/// anything else another character.
fn name_chr(handle: u64, own: u64, copies: &[u64]) -> (Target, Option<usize>) {
    if handle as u32 == u32::MAX {
        (Target::Nothing, None)
    } else if handle == own {
        (Target::ThisPlayer, None)
    } else if let Some(i) = copies.iter().position(|c| *c == handle) {
        (Target::PeerCopy, Some(i))
    } else {
        (Target::Other, None)
    }
}

/// One boss's target this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Read {
    target: Target,
    /// The target character's handle (`u64::MAX` for no character).
    handle: u64,
    kind: Option<Kind>,
    /// A peer copy's player-set slot.
    tag: Option<usize>,
    /// Why it reads unknown.
    why: &'static str,
}

impl Read {
    const fn unknown(why: &'static str) -> Self {
        Read { target: Target::Unknown, handle: u64::MAX, kind: None, tag: None, why }
    }

    fn name(&self) -> String {
        match (self.target, self.kind) {
            (Target::ThisPlayer, _) => "this player".to_string(),
            (Target::PeerCopy, _) => format!("peer copy #{}", self.tag.unwrap_or(usize::MAX)),
            (Target::Nothing, _) => "none".to_string(),
            (Target::Other, Some(Kind::Chr)) => format!("other (character {:#x})", self.handle),
            (Target::Other, Some(Kind::Object)) => "other (object)".to_string(),
            (Target::Other, Some(Kind::Sound)) => "other (sound)".to_string(),
            (Target::Other, Some(Kind::Memory)) => "other (remembered spot)".to_string(),
            (Target::Other, _) => "other".to_string(),
            (Target::Unknown, _) => format!("unknown ({})", self.why),
        }
    }
}

/// A character's address, status and update bytes for a player-set slot.
#[derive(Clone, Copy, Debug)]
struct Slot {
    chr: usize,
    status: u8,
    update: u8,
}

/// Whether an entry status means a built character whose fields may be read (2 and 4; the copies read 4 in every
/// fight of the 2026-12-08 session).
fn built(status: u8) -> bool {
    status == 2 || status == 4
}

/// This game's player and the other players' slots (player-set index -> slot), read this frame.
struct Players {
    main: usize,
    own_handle: u64,
    slots: Vec<Option<Slot>>,
    /// The slots' handles (`u64::MAX` for the main player, an empty slot or one not built).
    handles: Vec<u64>,
}

fn players() -> Option<Players> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0);
        let set = &wcm.player_chr_set;
        let mut slots = Vec::with_capacity(set.capacity as usize);
        let mut handles = Vec::with_capacity(set.capacity as usize);
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer, status and update type (raw bytes).
            let (chr, status, update) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_update_type).cast::<u8>()),
                )
            };
            let slot = chr.map(|c| Slot { chr: c.as_ptr() as usize, status, update }).filter(|s| s.chr != main);
            handles.push(slot.filter(|s| built(s.status)).map(|s| field::<u64>(s.chr, CHR_HANDLE)).unwrap_or(u64::MAX));
            slots.push(slot);
        }
        Players { main, own_handle: if main >= 0x10000 { field::<u64>(main, CHR_HANDLE) } else { u64::MAX }, slots, handles }
    })
}

/// A fight boss's character by handle, with its entry's back pointer and status checked; `Err` says why not (the
/// enemies' entry statuses are not known yet: the line names it).
fn boss_chr(handle: u64) -> Result<usize, String> {
    let chr = crate::horse_watch::chr_by_handle(handle).ok_or_else(|| "no character".to_string())?;
    let entry = field::<usize>(chr, CHR_SET_ENTRY);
    if entry < 0x10000 || field::<usize>(entry, 0) != chr {
        return Err("its set entry does not point back".to_string());
    }
    let status = field::<u8>(entry, ENTRY_STATUS);
    if built(status) { Ok(chr) } else { Err(format!("entry status {status}")) }
}

/// The boss's ComManipulator through the game's getter, or 0 (not run by this game's AI, or a check failed).
fn ai_holder(base: usize, chr: usize) -> usize {
    let vtable = field::<usize>(chr, 0);
    if vtable < 0x10000 || field::<usize>(vtable, AI_GETTER_SLOT) != base + AI_GETTER_OFFSET || field::<usize>(chr, ENEMY_MANIPULATOR) < 0x10000 {
        return 0;
    }
    // SAFETY: the byte-checked EnemyIns getter, the character's own vtable entry, its manipulator non-null; game thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + AI_GETTER_OFFSET)(chr) }
}

/// The boss's AI target (the game's own getter on its targeting system, class-checked).
fn read_target(base: usize, chr: usize, p: &Players) -> Read {
    if !READ_OK.load(Ordering::Relaxed) {
        return Read::unknown("the read's code differs");
    }
    let holder = ai_holder(base, chr);
    if holder < 0x10000 {
        return Read::unknown("no AI of this game");
    }
    let ai = field::<usize>(holder, MANIPULATOR_AI);
    let targeting = field::<usize>(ai, AI_TARGETING);
    if ai < 0x10000 || targeting < 0x10000 || field::<usize>(targeting, 0) != base + TARGETING_SYSTEM_VTABLE {
        return Read::unknown("no targeting system");
    }
    // SAFETY: the byte-checked getter (list reads only) on a class-checked targeting system; game thread.
    let accessor = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(base + TARGET_NOW_OFFSET)(targeting) };
    if accessor < 0x10000 {
        return Read { target: Target::Nothing, handle: u64::MAX, kind: None, tag: None, why: "" };
    }
    let kind = accessor_kind(field::<usize>(accessor, 0).wrapping_sub(base));
    match kind {
        Kind::Chr => {
            let handle = field::<u64>(accessor, ACCESSOR_HANDLE);
            let (target, tag) = name_chr(handle, p.own_handle, &p.handles);
            Read { target, handle, kind: Some(kind), tag, why: "" }
        }
        Kind::UnknownClass => Read::unknown("a target of an unread class"),
        _ => Read { target: Target::Other, handle: u64::MAX, kind: Some(kind), tag: None, why: "" },
    }
}

/// A character's HP, max HP, animation id and death flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChrState {
    hp: i32,
    max_hp: i32,
    anim: i32,
    dead_flag: bool,
}

/// A character's state through guarded field reads (a copy at entry status 2 may not have its modules wired: then
/// `None`, nothing dereferenced); the animation reads -1 when its TimeAct module is not there.
fn chr_state(chr: usize) -> Option<ChrState> {
    let modules = field::<usize>(chr, CHR_MODULES);
    let data = field::<usize>(modules, MODULES_DATA);
    if modules < 0x10000 || data < 0x10000 {
        return None;
    }
    let ta = field::<usize>(modules, MODULES_TIME_ACT);
    let anim = if ta < 0x10000 {
        -1
    } else {
        let slot = field::<u32>(ta, TA_READ_IDX) as usize % TA_QUEUE_LEN;
        field::<i32>(ta, TA_QUEUE + slot * TA_ANIM_SIZE + TA_ANIM_ID)
    };
    Some(ChrState {
        hp: field::<i32>(data, DATA_HP),
        max_hp: field::<i32>(data, DATA_MAX_HP),
        anim,
        dead_flag: field::<u8>(chr, CHR_FLAGS_1C5) & DEATH_FLAG_BIT != 0,
    })
}

/// The target's HP and state for its line (`None`: not a character).
fn target_hp(read: &Read, p: &Players, held: bool) -> Option<(i32, &'static str)> {
    let chr = match read.target {
        Target::ThisPlayer => p.main,
        Target::PeerCopy => p.slots.get(read.tag?).copied().flatten().map(|s| s.chr)?,
        Target::Other if read.kind == Some(Kind::Chr) => boss_chr(read.handle).ok()?,
        _ => return None,
    };
    if chr < 0x10000 {
        return None;
    }
    let ChrState { hp, dead_flag, .. } = chr_state(chr)?;
    let state = if read.target == Target::ThisPlayer && held {
        "held"
    } else if hp <= 0 {
        "dead"
    } else if dead_flag {
        // docs/plans/2026-12-08/13: build 24 called this "dead" (100 lines of a revived copy at HP 522 fighting).
        "alive, death flag set"
    } else {
        "alive"
    };
    Some((hp, state))
}

/// Whether the host's death mark `done` (0..4: 0, 1, 6, 10 s) is due `since` its death (pure).
fn death_mark_due(since: Duration, done: usize) -> bool {
    DEATH_MARKS.get(done).is_some_and(|s| since >= Duration::from_secs(*s))
}

/// One fight boss as this game watched it (keyed by its handle: a slot whose handle changes starts again).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Boss {
    handle: u64,
    target: Target,
    target_handle: u64,
    none_since: Option<Instant>,
    line_at: Option<Instant>,
    last_clear: Option<Instant>,
    /// The last replan call, alone (fix B) or as the clear's second call.
    last_replan: Option<Instant>,
    repick_counted: bool,
    repicks: u32,
    clears: u32,
    replans: u32,
    readback_at: Option<Instant>,
    /// Its "not readable" line was written (once a fight).
    unread_logged: bool,
    /// docs/plans/2026-12-08/13: the "fix B skipped" line was written for this stretch with no target.
    skip_logged: bool,
    /// Same spec (decision 4): the "targets the dead guest copy" line was written while that case lasts.
    peer_logged: bool,
    /// docs/plans/2026-12-11/08: since when it has named this living, free player without a break, its share nudges
    /// this fight, the last one, and the open follow-up (the nudge's number and its +1 s target).
    held_since: Option<Instant>,
    nudges: u32,
    last_nudge: Option<Instant>,
    share_follow: Option<ShareFollow>,
}

/// The follow-up of one share nudge: its time and number, the target read at +1 s.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShareFollow {
    at: Instant,
    n: u32,
    one_s: Option<Read>,
}

/// The share's follow-up reads after a nudge.
const SHARE_FOLLOW_FIRST: Duration = Duration::from_secs(1);
const SHARE_FOLLOW_LAST: Duration = Duration::from_secs(5);

impl Boss {
    const fn new(handle: u64) -> Self {
        Boss {
            handle,
            target: Target::Unknown,
            target_handle: u64::MAX,
            none_since: None,
            line_at: None,
            last_clear: None,
            last_replan: None,
            repick_counted: false,
            repicks: 0,
            clears: 0,
            replans: 0,
            readback_at: None,
            unread_logged: false,
            skip_logged: false,
            peer_logged: false,
            held_since: None,
            nudges: 0,
            last_nudge: None,
            share_follow: None,
        }
    }
}

/// The slot's watch for `handle` (pure): kept while the slot holds the same handle, started again when it changes.
fn boss_for(seen: &mut Boss, handle: u64) -> &mut Boss {
    if seen.handle != handle {
        *seen = Boss::new(handle);
    }
    seen
}

/// A per-fight line counter: `true` while under `max`; the first line over it writes the cap line.
fn fight_line(n: &mut u32, max: u32, what: &str) -> bool {
    *n = n.saturating_add(1);
    if *n == max + 1 {
        log::info!("{what}: line cap reached for this fight ({max} lines)");
    }
    *n <= max
}

#[derive(Default)]
struct FightLines {
    targets: u32,
    retarget: u32,
    flags: u32,
    copies: u32,
    sprint: u32,
    share: u32,
}

/// This player's sprint in a fight: the last frame's time, ground position and stamina; the sprint seconds and the
/// stamina change over them.
#[derive(Default)]
struct Sprint {
    last: Option<(Instant, [f32; 2], i32)>,
    secs: f32,
    change: i64,
}

struct State {
    fight: bool,
    lines: FightLines,
    bosses: [Boss; 3],
    death_at: Option<Instant>,
    death_marks: usize,
    was_dead: bool,
    was_playing: bool,
    playing_at: Option<Instant>,
    /// Other players' copies in this game's player set now (handle, made by), noted on the frame each appeared.
    copies: Vec<(u64, &'static str)>,
    copies_at: Option<Instant>,
    flags: Vec<(u32, Option<bool>)>,
    flags_at: Option<Instant>,
    own_load: Option<u32>,
    sprint: Sprint,
}

impl State {
    fn new() -> Self {
        State {
            fight: false,
            lines: FightLines::default(),
            bosses: [Boss::new(u64::MAX); 3],
            death_at: None,
            death_marks: 0,
            was_dead: false,
            was_playing: false,
            playing_at: None,
            copies: Vec::new(),
            copies_at: None,
            flags: Vec::new(),
            flags_at: None,
            own_load: None,
            sprint: Sprint::default(),
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

/// This game's player: HP, max HP, stamina, ground position (x, z), mounted, chr type, team.
struct Own {
    hp: i32,
    max_hp: i32,
    stamina: i32,
    ground: [f32; 2],
    mounted: bool,
    chr_type: i32,
    team: u8,
}

fn own() -> Option<Own> {
    crate::sdk::with_active_main_player(|p| {
        let addr = p as *const _ as usize;
        let c = p.superclass();
        let data = &c.modules.data;
        let pos = c.modules.physics.position;
        let ride = &c.modules.ride;
        Own {
            hp: data.hp,
            max_hp: data.max_hp,
            stamina: data.stamina,
            ground: [pos.0, pos.2],
            mounted: ride.is_mounted || ride.is_mounting,
            chr_type: field::<i32>(addr, CHR_TYPE),
            team: field::<u8>(addr, TEAM_TYPE),
        }
    })
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(frame);
}

fn frame() {
    // Every frame, whatever the switches: the latch must see the frame before this player's death.
    let bosses = fight_bosses();
    let base = BASE.load(Ordering::Relaxed);
    let watch = crate::solo_rules::live_boss_target_watch();
    let fix = crate::solo_rules::live_boss_retarget() && FIX_OK.load(Ordering::Relaxed);
    // docs/plans/2026-12-11/08: the share nudge uses the same checked pair, behind its own switch.
    let share = crate::solo_rules::live_boss_target_share() && FIX_OK.load(Ordering::Relaxed);
    let Ok(mut guard) = STATE.try_lock() else { return };
    let lobby = lobby();
    let in_session = matches!(lobby, Some(LobbyState::Host | LobbyState::Client));
    if base == 0 || !in_session || !(watch || fix || share) {
        if !in_session {
            *guard = None;
            if let Ok(mut hits) = COPY_HITS.try_lock() {
                hits.clear();
            }
        }
        return;
    }
    let st = guard.get_or_insert_with(State::new);
    let host = lobby == Some(LobbyState::Host);
    let now = Instant::now();
    let fight = bosses.is_some();
    let started = fight && !st.fight;
    if started {
        st.lines = FightLines::default();
        st.bosses = [Boss::new(u64::MAX); 3];
        st.flags.clear();
        st.copies_at = None;
        st.sprint = Sprint::default();
    }
    st.fight = fight;
    let playing = crate::cutscene_watch::playing();
    let scene_ended = st.was_playing && !playing;
    if playing {
        st.playing_at = Some(now);
    }
    st.was_playing = playing;
    let quiet = !playing && st.playing_at.is_none_or(|t| now.saturating_duration_since(t) >= boss_target::CUTSCENE_QUIET);
    let me = own();
    if watch && !host {
        guest_lines(st, me.as_ref(), started);
    }
    // The host's copies are noted every frame in a session, fight or not (R4: made by a join or a rebuild, as it appears).
    let players = if host { players() } else { None };
    if watch && let Some(p) = players.as_ref() {
        note_copies(st, p);
    }
    if !fight {
        st.death_at = None;
        st.was_dead = false;
        return;
    }
    if watch && let Some(me) = me.as_ref() {
        sprint_step(st, me, now);
    }
    if let (Some(p), Some(handles)) = (players.as_ref(), bosses) {
        host_frame(st, base, p, &handles, me.as_ref(), Ctx { now, watch, fix, share, quiet, scene_ended, started });
    }
}

/// A guest's own chr type and team at every load and at fight on (R4).
fn guest_lines(st: &mut State, me: Option<&Own>, started: bool) {
    let Some(me) = me else { return };
    let load = crate::world_load::seq();
    let why = if st.own_load != Some(load) {
        st.own_load = Some(load);
        "load"
    } else if started {
        "fight on"
    } else {
        return;
    };
    if take_line(&OWN_LINES, OWN_LINES_MAX, "boss_watch: own type lines") {
        log::info!("boss_watch: own chr type {} team {} ({why})", me.chr_type, me.team);
    }
}

/// The sprint line (both roles, in a fight): stamina spent per second over each [`SPRINT_WINDOW`] s of sprinting.
fn sprint_step(st: &mut State, me: &Own, now: Instant) {
    let s = &mut st.sprint;
    let last = s.last.replace((now, me.ground, me.stamina));
    let Some((t, ground, stamina)) = last else { return };
    let dt = now.saturating_duration_since(t).as_secs_f32();
    if dt <= 0.0 || dt > SPRINT_GAP || me.hp <= 0 || me.mounted {
        return;
    }
    let speed = ((me.ground[0] - ground[0]).powi(2) + (me.ground[1] - ground[1]).powi(2)).sqrt() / dt;
    if !(SPRINT_SPEED..SPRINT_WARP).contains(&speed) {
        return;
    }
    s.secs += dt;
    s.change += i64::from(me.stamina) - i64::from(stamina);
    if s.secs < SPRINT_WINDOW {
        return;
    }
    let spent = -(s.change as f32) / s.secs;
    let secs = s.secs;
    s.secs = 0.0;
    s.change = 0;
    if fight_line(&mut st.lines.sprint, SPRINT_LINES_MAX, "boss_watch: sprint stamina") {
        log::info!("boss_watch: sprint stamina: spent {spent:.1}/s over {secs:.1} s of sprinting (battle state unknown)");
    }
}

#[derive(Clone, Copy)]
struct Ctx {
    now: Instant,
    watch: bool,
    fix: bool,
    share: bool,
    quiet: bool,
    scene_ended: bool,
    started: bool,
}

fn host_frame(st: &mut State, base: usize, p: &Players, handles: &[u64; 3], me: Option<&Own>, cx: Ctx) {
    let dead = me.is_some_and(|m| m.max_hp > 0 && m.hp <= 0);
    let held = crate::boss_rules::held();
    if dead && !st.was_dead {
        st.death_at = Some(cx.now);
        st.death_marks = 0;
        for b in &mut st.bosses {
            b.repicks = 0;
            b.clears = 0;
        }
    }
    if !dead && !held {
        st.death_at = None;
    }
    st.was_dead = dead;
    let others = crate::boss_rules::others_alive();
    let other_alive = others > 0 || crate::respawn_target::living_in_fight();
    // docs/plans/2026-12-08/13: the boss bar slots now (decision 3: an active boss is in one), this player's own fight
    // mark, and whether the other player's fresh place says dead (decision 4: a held guest sends it, spec decision 1).
    let bars = crate::boss_rules::boss_view().bars;
    let this_in_fight = crate::boss_rules::fight_on();
    let other_held = crate::respawn_target::any_place(|s, age| !s.alive && age <= unseamless_core::wipe::PLACE_FRESH);
    if cx.watch {
        copies_lines(st, p, cx);
    }
    // The death mark due this frame (one per frame), and the cutscene end: every boss's line.
    let mark = st.death_at.and_then(|t| {
        let since = cx.now.saturating_duration_since(t);
        death_mark_due(since, st.death_marks).then_some(since)
    });
    if mark.is_some() {
        st.death_marks += 1;
    }
    for (slot, &handle) in handles.iter().enumerate() {
        if handle as u32 == u32::MAX {
            st.bosses[slot] = Boss::new(handle);
            continue;
        }
        let b = boss_for(&mut st.bosses[slot], handle);
        let chr = match boss_chr(handle) {
            Ok(chr) => chr,
            Err(why) => {
                if cx.watch && !b.unread_logged && take_line(&UNREAD_LINES, UNREAD_MAX, "boss_watch: unread bosses") {
                    log::info!("boss_watch: boss {handle:#x} not read ({why}); nothing acts on it");
                }
                b.unread_logged = true;
                continue;
            }
        };
        let read = read_target(base, chr, p);
        let changed = (read.target, read.handle) != (b.target, b.target_handle);
        b.target = read.target;
        b.target_handle = read.handle;
        b.none_since = if read.target == Target::Nothing { Some(b.none_since.unwrap_or(cx.now)) } else { None };
        // docs/plans/2026-12-11/08: how long it has named this living, free player without a break.
        b.held_since = if read.target == Target::ThisPlayer && !dead && !held { Some(b.held_since.unwrap_or(cx.now)) } else { None };
        // A re-pick of the dead host within a second of a clear (counted once per clear).
        let since_clear = b.last_clear.map(|t| cx.now.saturating_duration_since(t));
        if boss_target::repicked(read.target, since_clear, b.repick_counted) {
            b.repick_counted = true;
            b.repicks += 1;
            if b.repicks == boss_target::REPICKS_MAX {
                log::warn!(
                    "boss_retarget: boss {handle:#x} chose the dead host again {} ms after a clear ({} of {}) - stopped for this death",
                    since_clear.unwrap_or_default().as_millis(),
                    b.repicks,
                    boss_target::REPICKS_MAX
                );
            }
        }
        let line_due = b.line_at.is_none_or(|t| cx.now.saturating_duration_since(t) >= LINE_EVERY);
        let lines = &mut st.lines;
        if cx.watch && (changed || line_due || mark.is_some() || cx.scene_ended || cx.started) {
            b.line_at = Some(cx.now);
            if fight_line(&mut lines.targets, TARGET_LINES_MAX, "boss_watch: target lines") {
                let mut text = boss_text(handle, chr, &read, p, held);
                if cx.share {
                    // docs/plans/2026-12-11/08 (log only): the boss's distances to the host and each copy, its team.
                    text.push_str(&place_text(chr, p));
                }
                match (mark, st.death_at) {
                    (Some(since), _) => log::info!("boss_watch: host death +{} s: {text}", since.as_secs()),
                    (None, Some(t)) if cx.scene_ended => {
                        log::info!("boss_watch: host death +{} s (cutscene end): {text}", cx.now.saturating_duration_since(t).as_secs())
                    }
                    (None, None) if cx.scene_ended => log::info!("boss_watch: cutscene end: {text}"),
                    _ => log::info!("boss_watch: {text}"),
                }
            }
        }
        if let Some(at) = b.readback_at
            && cx.now >= at
        {
            b.readback_at = None;
            if fight_line(&mut lines.retarget, RETARGET_LINES_MAX, "boss_retarget") {
                log::info!("boss_retarget: boss {handle:#x} 1 s later: target {}", read.name());
            }
        }
        // docs/plans/2026-12-11/08: a share nudge's follow-up, its target at +1 s and at +5 s.
        if let Some(f) = b.share_follow {
            let since = cx.now.saturating_duration_since(f.at);
            if f.one_s.is_none() && since >= SHARE_FOLLOW_FIRST {
                b.share_follow = Some(ShareFollow { one_s: Some(read), ..f });
            }
            if since >= SHARE_FOLLOW_LAST {
                b.share_follow = None;
                if fight_line(&mut lines.share, SHARE_LINES_MAX, "boss_share") {
                    log::info!(
                        "boss_share: boss {handle:#x} nudge #{}: +1 s target {}; +5 s target {}",
                        f.n,
                        f.one_s.map_or_else(|| "?".to_string(), |r| r.name()),
                        read.name()
                    );
                }
            }
        }
        let boss_alive = chr_state(chr).is_some_and(|c| c.hp > 0);
        let facts = Facts {
            host: true,
            in_session: true,
            switch: cx.fix,
            fight_on: true,
            in_fight_bosses: true,
            boss_alive,
            boss_active: bars.contains(&handle),
            this_in_fight,
            target: read.target,
            this_dead_or_held: dead || held,
            other_alive_in_fight: other_alive,
            cutscene_quiet_1s: cx.quiet,
            no_target_for: b.none_since.map(|t| cx.now.saturating_duration_since(t)).unwrap_or_default(),
            since_last_clear: b.last_clear.map(|t| cx.now.saturating_duration_since(t)),
            since_last_replan: b.last_replan.map(|t| cx.now.saturating_duration_since(t)),
            repicks_this_death: b.repicks,
            replans_this_fight: b.replans,
        };
        let act = boss_target::retarget(&facts);
        // docs/plans/2026-12-08/13 decision 3: fix B held back by its new gate, one line per stretch with no target.
        if read.target != Target::Nothing {
            b.skip_logged = false;
        } else if !b.skip_logged
            && let Some(why) = boss_target::fix_b_skipped(&facts)
        {
            b.skip_logged = true;
            if fight_line(&mut lines.retarget, RETARGET_LINES_MAX, "boss_retarget") {
                log::info!("boss_watch: fix B skipped - boss {handle:#x} {}", why.text());
            }
        }
        // Decision 4 (log only in build 25: PORT item 129's R1b is not settled, PORT item 155): a boss on the dead, held
        // guest's copy while this host lives.
        let copy_hp = read.tag.and_then(|i| p.slots.get(i).copied().flatten()).and_then(|s| chr_state(s.chr)).map(|c| c.hp);
        let peer = cx.fix && boss_target::dead_peer_target(true, true, boss_alive, read.target, copy_hp, other_held, !dead && !held);
        if !peer {
            b.peer_logged = false;
        } else if !b.peer_logged {
            b.peer_logged = true;
            if fight_line(&mut lines.retarget, RETARGET_LINES_MAX, "boss_retarget") {
                log::info!(
                    "boss_watch: boss {handle:#x} targets the dead guest copy #{} - {}",
                    read.tag.unwrap_or(usize::MAX),
                    if boss_target::PEER_CLEAR_BUILT { "cleared and replanned" } else { "logged only" }
                );
            }
        }
        // docs/plans/2026-12-11/08: a boss fix A and fix B leave alone that has held the living host 20 s while a living
        // copy kept hitting it gets the same clear and replan pair (the AI chooses again by its own rules).
        if cx.share
            && let Some((nudge, copy, hits, held_for)) = share_check(b, handle, boss_alive, other_alive, act, p, cx)
            && act_allowed(chr, nudge)
        {
            // SAFETY: the byte-checked 2004[16] helper on a boss this frame's lookup found (EnemyIns getter checked in
            // read_target, which named its target this frame); game thread.
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + CLEAR_OFFSET)(chr) };
            // SAFETY: the byte-checked 2004[20] helper on the same boss, its command block non-null; game thread.
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + REPLAN_OFFSET)(chr) };
            b.last_replan = Some(cx.now);
            b.last_nudge = Some(cx.now);
            b.nudges += 1;
            b.held_since = None;
            b.share_follow = Some(ShareFollow { at: cx.now, n: b.nudges, one_s: None });
            if fight_line(&mut lines.share, SHARE_LINES_MAX, "boss_share") {
                log::info!(
                    "boss_share: boss {handle:#x} held the host {} s while copy #{copy} hit it {hits} times - cleared and replanned (#{})",
                    held_for.as_secs(),
                    b.nudges
                );
            }
            continue;
        }
        if act == Act::Leave || !act_allowed(chr, act) {
            continue;
        }
        if act == Act::Clear {
            // SAFETY: the byte-checked 2004[16] helper on a boss this frame's lookup found (EnemyIns getter checked in
            // read_target, which named its target this frame); game thread.
            unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + CLEAR_OFFSET)(chr) };
        }
        // SAFETY: the byte-checked 2004[20] helper on the same boss, its command block non-null; game thread.
        unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u8>(base + REPLAN_OFFSET)(chr) };
        b.last_replan = Some(cx.now);
        b.readback_at = Some(cx.now + READBACK_AFTER);
        if act == Act::Clear {
            b.last_clear = Some(cx.now);
            b.repick_counted = false;
            b.clears += 1;
            if fight_line(&mut lines.retarget, RETARGET_LINES_MAX, "boss_retarget") {
                let living = p.handles.iter().enumerate().find_map(|(i, h)| {
                    let s = p.slots.get(i).copied().flatten()?;
                    (*h != u64::MAX && s.status == 4 && chr_state(s.chr).is_some_and(|c| c.hp > 0 && !c.dead_flag)).then(|| format!("peer copy #{i}"))
                });
                log::info!(
                    "boss_retarget: boss {handle:#x} targets this player ({}) while {} is in the fight - target cleared and replanned (#{} this death)",
                    if dead { "dead" } else { "held" },
                    living.unwrap_or_else(|| "a living player".to_string()),
                    b.clears
                );
            }
        } else {
            b.replans += 1;
            if fight_line(&mut lines.retarget, RETARGET_LINES_MAX, "boss_retarget") {
                log::info!(
                    "boss_retarget: boss {handle:#x} without a target for {:.1} s - replan requested (#{} this fight)",
                    facts.no_target_for.as_secs_f32(),
                    b.replans
                );
            }
        }
    }
    if cx.watch {
        flag_lines(st, handles, cx.now);
    }
}

/// The share nudge's decision for one boss this frame (docs/plans/2026-12-11/08): `Some((act, copy index, its hits, how
/// long the host was held))` when [`boss_target::share_act`] says so. The copies are counted only once the host has
/// been held [`boss_target::SHARE_HELD_FOR`] (the living copy with the most hits on this boss in the window).
fn share_check(b: &Boss, handle: u64, boss_alive: bool, other_alive: bool, act: Act, p: &Players, cx: Ctx) -> Option<(Act, usize, u32, Duration)> {
    let held_for = b.held_since.map(|t| cx.now.saturating_duration_since(t));
    let mut best: Option<(usize, u32)> = None;
    if held_for.is_some_and(|d| d >= boss_target::SHARE_HELD_FOR) {
        let now_ms = crate::net_watch::mono_ms();
        let hits = COPY_HITS.try_lock().ok()?;
        for (i, h) in p.handles.iter().enumerate() {
            let Some(s) = p.slots.get(i).copied().flatten() else { continue };
            if *h == u64::MAX || s.status != 4 || !chr_state(s.chr).is_some_and(|c| c.hp > 0 && !c.dead_flag) {
                continue;
            }
            let n = hits.count(handle, *h, now_ms);
            if best.is_none_or(|(_, m)| n > m) {
                best = Some((i, n));
            }
        }
    }
    let facts = ShareFacts {
        host: true,
        in_session: true,
        switch: cx.share,
        fight_on: true,
        boss_alive,
        cutscene_quiet_1s: cx.quiet,
        held_host_for: held_for,
        copy_alive_in_fight: best.is_some() && other_alive,
        copy_hits: best.map_or(0, |(_, n)| n),
        since_last_nudge: b.last_nudge.map(|t| cx.now.saturating_duration_since(t)),
        nudges_this_fight: b.nudges,
    };
    let nudge = boss_target::share_act(act, &facts)?;
    let (copy, hits) = best?;
    Some((nudge, copy, hits, held_for.unwrap_or_default()))
}

/// A character's physics position through guarded field reads (`None`: its modules are not wired, or not a number).
fn chr_position(chr: usize) -> Option<[f32; 3]> {
    let modules = field::<usize>(chr, CHR_MODULES);
    let physics = field::<usize>(modules, MODULES_PHYSICS);
    if modules < 0x10000 || physics < 0x10000 {
        return None;
    }
    let p = field::<[f32; 4]>(physics, PHYSICS_POSITION);
    p[..3].iter().all(|v| v.is_finite()).then_some([p[0], p[1], p[2]])
}

/// The target line's tail (docs/plans/2026-12-11/08, log only): the boss's distance to this player and to each built
/// copy at status 4, and its team type: ` | dist host {d} m, copy #i {d} m, team {t}`.
fn place_text(chr: usize, p: &Players) -> String {
    let dist = |other: usize| -> String {
        match chr_position(chr).zip(chr_position(other)) {
            Some((a, b)) => format!("{:.1}", ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()),
            None => "?".to_string(),
        }
    };
    let mut parts = vec![format!("dist host {} m", if p.main >= 0x10000 { dist(p.main) } else { "?".to_string() })];
    for (i, slot) in p.slots.iter().enumerate() {
        if let Some(s) = slot
            && s.status == 4
            && p.handles.get(i).is_some_and(|h| *h != u64::MAX)
        {
            parts.push(format!("copy #{i} {} m", dist(s.chr)));
        }
    }
    parts.push(format!("team {}", field::<u8>(chr, TEAM_TYPE)));
    format!(" | {}", parts.join(", "))
}

/// The last checks before a call: the boss is still run by this game's AI (the getter's result), and for the replan
/// its command block (the replan's unguarded write on a Com-run character) is there.
fn act_allowed(chr: usize, act: Act) -> bool {
    act != Act::Leave && field::<usize>(chr, CHR_COMMANDS) >= 0x10000 && ai_holder(BASE.load(Ordering::Relaxed), chr) >= 0x10000
}

/// `boss {h} anim {a} hp {n}/{m} target {..} (target hp {x}, {alive|dead|held})`.
fn boss_text(handle: u64, chr: usize, read: &Read, p: &Players, held: bool) -> String {
    let own = match chr_state(chr) {
        Some(c) => format!("anim {} hp {}/{}", c.anim, c.hp, c.max_hp),
        None => "anim ? hp ? (modules not wired)".to_string(),
    };
    let tail = target_hp(read, p, held).map(|(hp, s)| format!(" (target hp {hp}, {s})")).unwrap_or_default();
    format!("boss {handle:#x} {own} target {}{tail}", read.name())
}

/// What made a copy that appeared now (pure): a rebuild by rebuild_players within [`REBUILD_WINDOW`] before, else a
/// join (`since`: the last rebuild's age, `None` for none this session).
fn made_by(since: Option<Duration>) -> &'static str {
    if since.is_some_and(|d| d <= REBUILD_WINDOW) { "rebuild" } else { "join" }
}

/// The last rebuild's age for a first-seen line (pure).
fn rebuild_age(since: Option<Duration>) -> String {
    match since {
        Some(d) => format!("last rebuild {:.1} s before", d.as_secs_f32()),
        None => "no rebuild this session".to_string(),
    }
}

/// The copies' first sight (host, every frame in a session): a copy that left the player set is forgotten, so its next
/// appearance (a rebuild after a load, a rejoin) is noted again; each copy is noted on the frame it appears, labelled
/// by [`made_by`] then, with one line naming the last rebuild's age.
fn note_copies(st: &mut State, p: &Players) {
    st.copies.retain(|(c, _)| p.handles.contains(c));
    for (i, h) in p.handles.iter().enumerate() {
        if *h == u64::MAX || st.copies.iter().any(|(c, _)| c == h) {
            continue;
        }
        let since = crate::rebuild_players::since_rebuild();
        let made = made_by(since);
        st.copies.push((*h, made));
        if take_line(&FIRST_SEEN_LINES, FIRST_SEEN_MAX, "boss_watch: copies first seen")
            && let Some(s) = p.slots.get(i).copied().flatten()
        {
            log::info!("boss_watch: copy #{i} first seen: {} ({})", copy_text(s, made), rebuild_age(since));
        }
    }
}

/// The other players' copies (host, in the fight): all of them at fight on and every 5 s.
fn copies_lines(st: &mut State, p: &Players, cx: Ctx) {
    if !cx.started && st.copies_at.is_some_and(|t| cx.now.saturating_duration_since(t) < COPIES_EVERY) {
        return;
    }
    st.copies_at = Some(cx.now);
    for (i, slot) in p.slots.iter().enumerate() {
        let Some(s) = slot else { continue };
        let made = st.copies.iter().find(|(c, _)| *c == p.handles[i]).map(|(_, m)| *m).unwrap_or("unknown");
        if fight_line(&mut st.lines.copies, COPY_LINES_MAX, "boss_watch: copy lines") {
            log::info!("boss_watch: copy #{i} {}", copy_text(*s, made));
        }
    }
}

/// `chr type {c} team {t} hp {x} made by {..} status {s}/{u}` (fields only for a built copy).
fn copy_text(s: Slot, made: &str) -> String {
    if !built(s.status) {
        return format!("not built, made by {made} status {}/{}", s.status, s.update);
    }
    let hp = chr_state(s.chr).map_or_else(|| "? (modules not wired)".to_string(), |c| c.hp.to_string());
    format!(
        "chr type {} team {} hp {hp} made by {made} status {}/{}",
        field::<i32>(s.chr, CHR_TYPE),
        field::<u8>(s.chr, TEAM_TYPE),
        s.status,
        s.update
    )
}

/// The fight's own world flags (R5), read once a second; a line per change (the first read of a fight included).
fn flag_lines(st: &mut State, handles: &[u64; 3], now: Instant) {
    if st.flags_at.is_some_and(|t| now.saturating_duration_since(t) < FLAGS_EVERY) {
        return;
    }
    st.flags_at = Some(now);
    for (area, ids) in FIGHT_FLAGS {
        if !handles.iter().any(|h| *h as u32 != u32::MAX && (h >> 56) as u8 == area) {
            continue;
        }
        for id in ids {
            let now_on = crate::flag_sync::read_flag(id);
            let seen = match st.flags.iter_mut().find(|(f, _)| *f == id) {
                Some(entry) => entry,
                None => {
                    st.flags.push((id, None));
                    st.flags.last_mut().expect("just pushed")
                }
            };
            if now_on.is_some() && seen.1 != now_on {
                seen.1 = now_on;
                if fight_line(&mut st.lines.flags, FLAG_LINES_MAX, "boss_watch: fight flag lines") {
                    log::info!("boss_watch: fight flag {id} {}", if now_on == Some(true) { "on" } else { "off" });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_naming() {
        let own = 0x0A00_0000_0000_0001u64;
        let copies = [u64::MAX, 0x0A00_0000_0000_0002, u64::MAX, 0x0A00_0000_0000_0003];
        assert_eq!(name_chr(own, own, &copies), (Target::ThisPlayer, None));
        assert_eq!(name_chr(0x0A00_0000_0000_0003, own, &copies), (Target::PeerCopy, Some(3)));
        assert_eq!(name_chr(0xFFFF_FFFF_FFFF_FFFF, own, &copies), (Target::Nothing, None));
        assert_eq!(name_chr(0x0000_0001_FFFF_FFFF, own, &copies), (Target::Nothing, None));
        assert_eq!(name_chr(0x0A00_0000_0000_0009, own, &copies), (Target::Other, None));
        // An empty player slot never names a target.
        assert_eq!(name_chr(0x0A00_0000_0000_0009, own, &[u64::MAX; 4]), (Target::Other, None));
        // The accessor classes.
        assert_eq!(accessor_kind(CHR_TARGET_VTABLE), Kind::Chr);
        assert_eq!(accessor_kind(OBJ_TARGET_VTABLE), Kind::Object);
        assert_eq!(accessor_kind(SOUND_TARGET_VTABLE), Kind::Sound);
        assert_eq!(accessor_kind(MEMORY_TARGET_VTABLE), Kind::Memory);
        assert_eq!(accessor_kind(TARGETING_SYSTEM_VTABLE), Kind::UnknownClass);
        // The names in the lines.
        let r = |target, kind, tag| Read { target, handle: 0x0A00_0000_0000_0009, kind, tag, why: "" };
        assert_eq!(r(Target::ThisPlayer, Some(Kind::Chr), None).name(), "this player");
        assert_eq!(r(Target::PeerCopy, Some(Kind::Chr), Some(1)).name(), "peer copy #1");
        assert_eq!(r(Target::Nothing, None, None).name(), "none");
        assert_eq!(r(Target::Other, Some(Kind::Chr), None).name(), "other (character 0xa00000000000009)");
        assert_eq!(r(Target::Other, Some(Kind::Memory), None).name(), "other (remembered spot)");
        assert_eq!(Read::unknown("no AI of this game").name(), "unknown (no AI of this game)");
    }

    #[test]
    fn death_marks_at_0_1_6_10() {
        let ms = Duration::from_millis;
        let mut done = 0;
        let mut at = Vec::new();
        for t in (0..15_000u64).step_by(100) {
            if death_mark_due(ms(t), done) {
                done += 1;
                at.push(t);
            }
        }
        assert_eq!(at, vec![0, 1_000, 6_000, 10_000]);
        assert!(!death_mark_due(ms(60_000), 4));
    }

    #[test]
    fn nothing_kept_across_frames() {
        // A slot's watch is keyed by the boss's handle: the same handle keeps it, another handle (a new boss, a phase's
        // own character, the slot emptied) starts it again. No character address is part of it.
        let mut seen = Boss::new(0x0A00_0000_0000_0010);
        boss_for(&mut seen, 0x0A00_0000_0000_0010).replans = 4;
        assert_eq!(boss_for(&mut seen, 0x0A00_0000_0000_0010).replans, 4);
        assert_eq!(*boss_for(&mut seen, 0x0A00_0000_0000_0011), Boss::new(0x0A00_0000_0000_0011));
        assert_eq!(*boss_for(&mut seen, u64::MAX), Boss::new(u64::MAX));
        // The fight lines' cap: one cap line, then nothing.
        let mut n = 0;
        let written = (0..10).filter(|_| fight_line(&mut n, 3, "test")).count();
        assert_eq!(written, 3);
        assert!(built(4) && built(2) && !built(0) && !built(1) && !built(3) && !built(5));
    }

    #[test]
    fn the_fight_outlives_this_players_death_in_it() {
        // The review's case (Godrick 3): boss_rules' fight is on, the host's HP reaches 0 (boss_rules drops its fight
        // that same frame, before this tick), then the host is held while the guest fights on.
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut l = FightLatch::Idle;
        l = latch_step(l, true, false, 7, at(0));
        assert_eq!(l, FightLatch::On { load: 7 });
        l = latch_step(l, false, true, 7, at(16));
        assert_eq!(l, FightLatch::Dead { load: 7, since: at(16) });
        // Any number of calls in a frame give the same answer (partner_motion and the tick both step it).
        assert_eq!(latch_step(l, false, true, 7, at(16)), l);
        for ms in [1_000, 6_000, 60_000, 180_000] {
            l = latch_step(l, false, true, 7, at(ms));
            assert!(matches!(l, FightLatch::Dead { .. }), "{ms} ms");
        }
        // With the fight kept, the dead host's boss still reaches the decision: the death marks and the clear.
        let since = Duration::from_millis(16);
        assert!(death_mark_due(since, 0));
        let facts = Facts {
            host: true,
            in_session: true,
            switch: true,
            fight_on: matches!(l, FightLatch::On { .. } | FightLatch::Dead { .. }),
            in_fight_bosses: true,
            boss_alive: true,
            boss_active: true,
            this_in_fight: false,
            target: Target::ThisPlayer,
            this_dead_or_held: true,
            other_alive_in_fight: true,
            cutscene_quiet_1s: true,
            no_target_for: Duration::ZERO,
            since_last_clear: None,
            since_last_replan: None,
            repicks_this_death: 0,
            replans_this_fight: 0,
        };
        assert_eq!(boss_target::retarget(&facts), Act::Clear);
        // The respawn's load ends it; so do this player alive again with no fight, and the hold's own limit.
        assert_eq!(latch_step(l, false, true, 8, at(200_000)), FightLatch::Idle);
        assert_eq!(latch_step(l, false, false, 7, at(200_000)), FightLatch::Idle);
        let late = t0 + Duration::from_millis(16) + DEAD_FIGHT_MAX + Duration::from_secs(1);
        assert_eq!(latch_step(l, false, true, 7, late), FightLatch::Idle);
        // A death outside a fight, or after the fight aged out while alive, keeps nothing.
        assert_eq!(latch_step(FightLatch::Idle, false, true, 7, at(0)), FightLatch::Idle);
        let aged = latch_step(FightLatch::On { load: 7 }, false, false, 7, at(0));
        assert_eq!(latch_step(aged, false, true, 7, at(16)), FightLatch::Idle);
        // A fight that was on in another load is not this death's.
        assert_eq!(latch_step(FightLatch::On { load: 6 }, false, true, 7, at(0)), FightLatch::Idle);
        // The fight coming back (a respawn into the arena) is on again.
        assert_eq!(latch_step(l, true, false, 8, at(300_000)), FightLatch::On { load: 8 });
    }

    #[test]
    fn a_copy_is_labelled_when_it_appears() {
        assert_eq!(made_by(None), "join");
        assert_eq!(made_by(Some(Duration::from_secs(2))), "rebuild");
        assert_eq!(made_by(Some(REBUILD_WINDOW)), "rebuild");
        assert_eq!(made_by(Some(Duration::from_secs(120))), "join");
        assert_eq!(rebuild_age(None), "no rebuild this session");
        assert_eq!(rebuild_age(Some(Duration::from_millis(2_500))), "last rebuild 2.5 s before");
    }

    #[test]
    fn a_character_without_modules_reads_nothing() {
        // No object, or an object whose modules pointer is empty: nothing dereferenced, `None`.
        assert_eq!(chr_state(0), None);
        let blank = vec![0u8; CHR_MODULES + 8];
        assert_eq!(chr_state(blank.as_ptr() as usize), None);
        // The SDK's death flag is bit 7 of the flag byte (the death fade's own constant in revive_players).
        assert_eq!(CHR_FLAGS_1C5, 0x1C5);
        assert_eq!(DEATH_FLAG_BIT, 1 << 7);
    }
}
