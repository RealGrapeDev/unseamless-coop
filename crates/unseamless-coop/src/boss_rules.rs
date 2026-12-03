//! Fork (2026-12-02): boss fights in a session. Owner: "Each player gets their own remembrance copy and
//! runes. If a player dies in a boss fight, they are spectating the other player until they either the
//! other player kills the boss, or touches a grace. If the player beats the boss, the boss runes would go
//! into their death runes they pick up."
//!
//! Static analysis of 2.7.2.0 (read-only):
//! - a boss fight shows a health bar: CSFeMan `[0x143D72910]` +0x5BF0 + slot * 0x20 (3 slots), +8 the
//!   boss's handle (-1 = empty); readable on both games (a guest's GameDataMan never marks a fight);
//! - the death sequence's steps run on `CSDeathRestartEvent` (rcx) with the Lua event proxy (rdx); the
//!   host's/solo chain reaches `0x1405A8590` (then the fade and the respawn kick), a guest's
//!   `0x1405A9330` (recovery, the respawn target, the go-home); skipping that step holds the respawn,
//!   calling it later continues it;
//! - `WorldChrManDbg.cam_override_chr_ins` makes the camera follow another character; ChrCam
//!   `[[0x143D6D018]+0x1ECF0]` +0x7C is the camera type (7 = death camera, which never leaves by itself);
//! - runes: `0x140652B40(PlayerIns, amount, apply_rate)` adds to the local player (kills: return rvas
//!   `0x652D16` / `0x652D2B`; the boss payout `0x1405EBB90` jumps into it); vanilla credits every game's
//!   own player for every death it simulates, so kills are NOT forwarded; the lost runes are
//!   GameDataMan's BloodstainData `rune_count` (-1 = none), read when picked up.
//!
//! This module (live switch `boss_rules`; spectating under `boss_spectate`):
//! - a death within [`FIGHT_RECENT`] of a boss bar being shown, with the partner alive in the session,
//!   holds that step; while held the camera follows the partner;
//! - released (the held step is called with this game's current death event) when the boss dies (a boss
//!   flag here or from the partner), the partner rests at a grace, the partner is dead or gone for
//!   [`PARTNER_GONE`], the session ends, or after [`HOLD_MAX`];
//! - runes this game's player earns while held (kills, the boss) end up in the lost runes: they are credited to
//!   the rune count as usual, because the held death's own rune drop (`0x1405961D0` in the host's respawn kick,
//!   `0x1405A8D2F`, which runs after the hold ends) takes the whole count into a new bloodstain. (Until
//!   2026-12-02 they were added to the existing bloodstain — the previous death's — which that drop then
//!   replaced, losing them. On a guest the game never drops runes: a white phantom is not in the drop's chr-type
//!   mask 0xCC1E003C at `0x1405A938B`, so a guest keeps them.)
//! - every rune gain is logged with its caller (live switch `net_watch`), to confirm the vanilla
//!   crediting live.
//!
//! 2026-12-03 (test 1), live switch `death_hold` (on; off = the late hold above). Owner: "hold the You Died, and the
//! whole death process until all the players die", "id like the player death animation to play out for them still so
//! it doesnt instantly go to spectating. It should still hold the You Died until someone touches a grace", and "the you
//! died shouldnt show for the new host game moves script. it should only show when someone touches a grace, or when
//! the boss is defeated." Static analysis of 2.7.2.0 (research notes, not in the repo):
//! - a death is noticed by an event watcher (event 4006 on entity 10000, registered by `0x1405A9410` with once = 0)
//!   that calls the death sequence's first step `0x14059FB20(this, proxy, args)` on every poll while the player is
//!   dead; that step asks for the YOU DIED banner (`0x140595F50` -> CSFeMan+0x3760) and starts the chain (host/solo:
//!   on-death event 4090 ... `0x1405A8590`, fade, respawn kick; guest: ... `0x1405A9330`);
//! - skipping the first step holds all of it; the death animation, 0 HP and the camera are not part of the chain;
//! - there is no revive in place: every way back is a respawn load.
//!
//! So any death in a session while another player lives skips the first step (no banner, no fade). Spectating starts
//! after [`SPECTATE_AFTER`] (the death animation). Released:
//! - normally (the first step runs: YOU DIED, the usual respawn) when a living player rests at a grace, the boss is
//!   defeated, every other player is down or gone, the session ends, or after [`HOLD_MAX`];
//! - quietly (no banner: the late step runs directly, the first step stays skipped until the load) when this player's
//!   map block changes while held: the host's world moved on by script (test 1: the Grafted Scion's scripted loss
//!   carried the dead guest to the Stranded Graveyard, where it stayed held).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, WorldChrMan, WorldChrManDbg};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};

const FIGHT_RECENT: Duration = Duration::from_secs(15);
const PARTNER_GONE: Duration = Duration::from_secs(3);
const HOLD_MAX: Duration = Duration::from_secs(15 * 60);

const FE_MAN_OFFSET: usize = 0x1_43d7_2910 - 0x1_4000_0000;
const BOSS_BARS: usize = 0x5BF0;
const WORLD_CHR_MAN_OFFSET: usize = 0x1_43d6_d018 - 0x1_4000_0000;
const CHR_CAM: usize = 0x1_ECF0;
/// The death event singleton path the held step is re-read from: `[[0x143D6EED8]+0x18]+0x58` = this,
/// `[[0x143D6EED8]+0x8]` = the proxy.
const DEATH_EVENT_OFFSET: usize = 0x1_43d6_eed8 - 0x1_4000_0000;

const HOST_STEP_OFFSET: usize = 0x1_405a_8590 - 0x1_4000_0000;
const HOST_STEP_PROLOGUE: [u8; 11] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x81, 0xEC, 0x40, 0x05, 0x00, 0x00];
const GUEST_STEP_OFFSET: usize = 0x1_405a_9330 - 0x1_4000_0000;
const GUEST_STEP_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
/// The death sequence's first step (its prologue is shared by other functions, so it is checked at this fixed place).
const DEATH_START_OFFSET: usize = 0x1_4059_fb20 - 0x1_4000_0000;
const DEATH_START_PROLOGUE: [u8; 32] = [
    0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x6C, 0x24, 0xD9, 0x48, 0x81, 0xEC,
    0xD0, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x45, 0xC7, 0xFE, 0xFF, 0xFF, 0xFF,
];
/// The death animation plays before spectating starts.
const SPECTATE_AFTER: Duration = Duration::from_secs(4);
/// A map block change that lasts this long releases quietly.
const MOVED_FOR: Duration = Duration::from_secs(1);
/// After a normal release the first step must run again within this; otherwise it is called once from here.
const START_AGAIN_WITHIN: Duration = Duration::from_secs(2);
const ADD_RUNES_OFFSET: usize = 0x1_4065_2b40 - 0x1_4000_0000;
const ADD_RUNES_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];
/// Return rvas into the kill reward (`0x140652BB0`).
const RET_KILL: [usize; 2] = [0x65_2D16, 0x65_2D2B];
/// The boss payout's callers (it jumps into the add, so the add returns there); call sites and the
/// addresses after them, until a live run names the exact one.
const RET_BOSS: [usize; 4] = [0x59_A38D, 0x59_A392, 0x5A_9451, 0x5A_9456];
const RET_RUNE_ITEM: usize = 0x65_CE9E;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORI_HOST: AtomicUsize = AtomicUsize::new(0);
static ORI_GUEST: AtomicUsize = AtomicUsize::new(0);
static ORI_START: AtomicUsize = AtomicUsize::new(0);
/// The first step is hooked: without it, `death_hold` falls back to the late hold.
static START_HOOKED: AtomicBool = AtomicBool::new(false);
static RUNE_LOGS: AtomicU32 = AtomicU32::new(0);
static OTHER_STARTS: AtomicU32 = AtomicU32::new(0);
/// Boss defeats seen (flag_sync counts this game's boss flags and the partner's).
pub static BOSS_DEFEATS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Host,
    Guest,
}

struct Held {
    step: Step,
    this: usize,
    proxy: usize,
    r8: u64,
    since: Instant,
    defeats: u32,
    rests: (u32, u32),
    partner_missing_since: Option<Instant>,
    spectating: bool,
    /// The camera override this module last wrote (written only when it changes).
    cam_target: Option<usize>,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

/// A death held at the first step (`death_hold`).
struct Early {
    since: Instant,
    defeats: u32,
    rests: (u32, u32),
    partner_missing_since: Option<Instant>,
    spectating: bool,
    cam_target: Option<usize>,
    /// This player's map block when the hold began, and since when it has read another one.
    block: Option<u32>,
    moved_since: Option<Instant>,
    /// The quiet release is waiting for the host's place (logged once).
    waiting_logged: bool,
    /// A living player's trip is being waited for (logged once per trip).
    trip_logged: bool,
}

/// What the first step does after a release, until this player is alive again or a load ran.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum After {
    /// Nothing released: a new death may be held.
    Idle,
    /// Released normally: the first step runs (YOU DIED). `since` checks that the game called it again.
    Normal { load: u32, since: Instant, ran: bool },
    /// Released quietly: the first step stays skipped (the late step already started the respawn).
    Quiet { load: u32 },
}

static EARLY: Mutex<Option<Early>> = Mutex::new(None);
static AFTER: Mutex<After> = Mutex::new(After::Idle);
static LAST_FIGHT: Mutex<Option<Instant>> = Mutex::new(None);
/// This living player's boss fight, for moves (follow_host): refreshed while a boss bar shows and through a cutscene
/// that began during the fight (a boss's second phase: the bar goes, a cutscene moves the players, a new bar comes);
/// dropped when this player dies (a fight it lost is over for it: the Grafted Scion's scripted loss).
static FIGHT_ON: Mutex<Option<Instant>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn in_session() -> bool {
    matches!(lobby(), Some(LobbyState::Host | LobbyState::Client))
}

/// Whether a boss health bar is shown now.
fn boss_bar_shown() -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let fe = peek::<usize>(base + FE_MAN_OFFSET);
    fe >= 0x10000 && (0..3).any(|slot| peek::<u64>(fe + BOSS_BARS + slot * 0x20 + 8) != u64::MAX)
}

/// Whether this (living) player is in a boss fight now, its phase cutscenes included (owner, 2026-12-03: "There are
/// bosses in the game with second phases followed by a cutscene that moves the player. If the guest is dead while that
/// happens, would our current rule make the guest alive again"). Sent with its place; such a move never revives a dead
/// player nor warps a living guest (the game's own cutscene moves the players in the arena).
pub(crate) fn fight_on() -> bool {
    FIGHT_ON.lock().ok().and_then(|t| *t).is_some_and(|t| t.elapsed() <= FIGHT_RECENT)
}

fn fight_recent() -> bool {
    LAST_FIGHT.lock().ok().and_then(|t| *t).is_some_and(|t| t.elapsed() <= FIGHT_RECENT)
}

/// Whether another player's character, as this game holds it, is alive. 2026-12-03 (test 2): this game does not set
/// the death flag on other players' characters (the host "spectated" the dead guest at HP 0), so HP decides too.
fn remote_alive(chr: &eldenring::cs::PlayerIns) -> bool {
    let c = chr.superclass();
    let data = &c.modules.data;
    !c.chr_flags1c5.death_flag() && (data.max_hp <= 0 || data.hp > 0)
}

/// The first other player's character that is in the world and alive (its address).
fn partner_alive() -> Option<usize> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        (0..set.capacity as usize).find_map(|i| {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let chr = chr?;
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || status != 4 {
                return None;
            }
            // SAFETY: a remote player at the normal active status.
            remote_alive(unsafe { chr.as_ref() }).then_some(addr)
        })
    })
    .flatten()
}

/// Whether this game is in a session now (other modules).
pub(crate) fn in_session_now() -> bool {
    in_session()
}

/// Whether another player's character in this game is dead (spectate_hud sends its gauges then).
pub(crate) fn other_player_dead() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        (0..set.capacity as usize).any(|i| {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { return false };
            if Some(chr.as_ptr() as usize) == main || status != 4 {
                return false;
            }
            // SAFETY: a remote player at the normal active status.
            !remote_alive(unsafe { chr.as_ref() })
        })
    })
    .unwrap_or(false)
}

/// The partner's rest counters (host: the guests' rests; guest: the host's world resets).
fn partner_rests() -> (u32, u32) {
    (
        crate::steam::GUEST_RESTS_FROM_GUESTS.load(Ordering::Relaxed),
        crate::steam::WORLD_RESETS_FROM_HOST.load(Ordering::Relaxed),
    )
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    type Body = fn(*mut Registers, usize) -> usize;
    let hooks: [(&str, usize, &[u8], Body); 4] = [
        ("death sequence start", base + DEATH_START_OFFSET, &DEATH_START_PROLOGUE, gate_start),
        ("death step (host)", base + HOST_STEP_OFFSET, &HOST_STEP_PROLOGUE, gate_host_step),
        ("death step (guest)", base + GUEST_STEP_OFFSET, &GUEST_STEP_PROLOGUE, gate_guest_step),
        ("rune add", base + ADD_RUNES_OFFSET, &ADD_RUNES_PROLOGUE, gate_add_runes),
    ];
    for (name, site, bytes, body) in hooks {
        if !code_reads(site, bytes) {
            log::warn!("boss_rules: {name} at {site:#x} does not read as expected; not hooked");
            continue;
        }
        // SAFETY: a byte-checked function entry; the body forwards to the original (or holds it).
        match unsafe { hook_closure_retn(site, body, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                if site == base + DEATH_START_OFFSET {
                    START_HOOKED.store(true, Ordering::Relaxed);
                }
                log::info!("boss_rules: {name} hooked at {site:#x}");
            }
            Err(e) => log::warn!("boss_rules: hooking {name} failed: {e:?}"),
        }
    }
}

fn call_step(ori: usize, this: u64, proxy: u64, r8: u64) -> u64 {
    // SAFETY: `ori` is ilhook's trampoline of a (this, proxy, r8) step; extra arguments are inert.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(this, proxy, r8, 0)
}

fn gate_host_step(regs: *mut Registers, ori: usize) -> usize {
    ORI_HOST.store(ori, Ordering::Relaxed);
    gate_step(regs, ori, Step::Host)
}

fn gate_guest_step(regs: *mut Registers, ori: usize) -> usize {
    ORI_GUEST.store(ori, Ordering::Relaxed);
    gate_step(regs, ori, Step::Guest)
}

/// The death step: held while the partner fights on, else the original.
fn gate_step(regs: *mut Registers, ori: usize, step: Step) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let hold = catch_unwind(AssertUnwindSafe(|| {
        if death_hold_on()
            || !crate::solo_rules::live_boss_rules()
            || !in_session()
            || !fight_recent()
            || partner_alive().is_none()
        {
            return false;
        }
        let Ok(mut held) = HELD.lock() else { return false };
        if held.is_some() {
            return false;
        }
        *held = Some(Held {
            step,
            this: r.rcx as usize,
            proxy: r.rdx as usize,
            r8: r.r8,
            since: Instant::now(),
            defeats: BOSS_DEFEATS.load(Ordering::Relaxed),
            rests: partner_rests(),
            partner_missing_since: None,
            spectating: false,
            cam_target: None,
        });
        log::info!("boss_rules: died in a boss fight with the partner still fighting — holding the respawn ({step:?} step), spectating");
        true
    }))
    .unwrap_or(false);
    if hold {
        return 0;
    }
    call_step(ori, r.rcx, r.rdx, r.r8) as usize
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let bar = boss_bar_shown();
    if bar && let Ok(mut t) = LAST_FIGHT.lock() {
        *t = Some(Instant::now());
    }
    if let Ok(mut f) = FIGHT_ON.lock() {
        match crate::solo_rules::player_alive() {
            Some(false) => *f = None,
            Some(true) if bar || (crate::cutscene_watch::playing() && f.is_some_and(|t| t.elapsed() <= FIGHT_RECENT)) => {
                *f = Some(Instant::now())
            }
            _ => {}
        }
    }
    early_frame();
    let Ok(mut guard) = HELD.lock() else { return };
    let Some(held) = guard.as_mut() else { return };
    let partner = partner_alive();
    match (partner, held.partner_missing_since) {
        (Some(_), _) => held.partner_missing_since = None,
        (None, None) => held.partner_missing_since = Some(Instant::now()),
        _ => {}
    }
    let why = if BOSS_DEFEATS.load(Ordering::Relaxed) != held.defeats {
        Some("the boss was defeated")
    } else if partner_rests() != held.rests {
        Some("the partner rested at a grace")
    } else if held.partner_missing_since.is_some_and(|t| t.elapsed() >= PARTNER_GONE) {
        Some("the partner is down or gone")
    } else if !in_session() {
        Some("the session ended")
    } else if held.since.elapsed() >= HOLD_MAX {
        Some("the hold ran out")
    } else if !crate::solo_rules::live_boss_rules() {
        Some("boss_rules was switched off")
    } else {
        None
    };
    if let Some(why) = why {
        let held = guard.take().expect("checked above");
        drop(guard);
        release(held, why);
        return;
    }
    spectate(held, partner);
}

/// Point the camera at the partner while held (the game's own camera override, which persists): written
/// only when the target changes — the partner found, gone (its character pointer is never left behind),
/// or replaced.
fn spectate(held: &mut Held, partner: Option<usize>) {
    let on = crate::solo_rules::live_boss_spectate();
    let target = if on { partner } else { None };
    if target == held.cam_target {
        return;
    }
    held.cam_target = target;
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| {
        dbg.cam_override_chr_ins = target.and_then(|a| std::ptr::NonNull::new(a as *mut eldenring::cs::ChrIns));
    });
    if target.is_some() && !held.spectating {
        held.spectating = true;
        reset_camera(true);
        log::info!("boss_rules: spectating the partner");
    }
}

/// ChrCam: leave the death camera (+0x7C type 0) and ask for a reset (+0x78).
fn reset_camera(leave_death_cam: bool) {
    let base = BASE.load(Ordering::Relaxed);
    let cam = peek::<usize>(peek::<usize>(base + WORLD_CHR_MAN_OFFSET) + CHR_CAM);
    if cam < 0x10000 {
        return;
    }
    // SAFETY: the live ChrCam's camera type and reset byte (game thread).
    unsafe {
        if leave_death_cam && ((cam + 0x7c) as *const u32).read_volatile() == 7 {
            ((cam + 0x7c) as *mut u32).write_volatile(0);
        }
        ((cam + 0x78) as *mut u8).write_volatile(1);
    }
}

fn release(held: Held, why: &str) {
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| dbg.cam_override_chr_ins = None);
    reset_camera(false);
    let base = BASE.load(Ordering::Relaxed);
    let ev = peek::<usize>(base + DEATH_EVENT_OFFSET);
    let (this, proxy) = (peek::<usize>(ev + 0x18) + 0x58, peek::<usize>(ev + 0x8));
    let ori = match held.step {
        Step::Host => ORI_HOST.load(Ordering::Relaxed),
        Step::Guest => ORI_GUEST.load(Ordering::Relaxed),
    };
    let (this, proxy) = if this > 0x10058 && proxy >= 0x10000 { (this, proxy) } else { (held.this, held.proxy) };
    log::info!(
        "boss_rules: {why} — respawning (held {:.0} s; death event {this:#x} proxy {proxy:#x}, at the hold {:#x} / {:#x})",
        held.since.elapsed().as_secs_f32(),
        held.this,
        held.proxy
    );
    if ori != 0 {
        call_step(ori, this as u64, proxy as u64, held.r8);
    }
}

/// Whether this game's player is held as a spectator now.
pub fn held() -> bool {
    HELD.try_lock().ok().is_some_and(|h| h.is_some()) || EARLY.try_lock().ok().is_some_and(|h| h.is_some())
}

/// Whether this game's player's death was held and has just been released (until it is alive again or a load ran):
/// the respawn that follows may go next to a living player (respawn_target).
pub(crate) fn released_from_hold() -> bool {
    AFTER.try_lock().ok().is_some_and(|a| *a != After::Idle)
}

/// Whether this game's player is spectating another player now (the HUD shows that player), and whom.
pub fn spectating() -> Option<usize> {
    // 2026-12-03 (no HUD flicker): another thread may hold the lock for a moment (the save entry's hook); then the
    // last answer stands, so a frame never shows this player's own HUD by a busy lock.
    match EARLY.try_lock() {
        Ok(h) => {
            let target = h.as_ref().and_then(|e| e.cam_target);
            SPECTATING.store(target.unwrap_or(0), Ordering::Relaxed);
            target
        }
        Err(_) => Some(SPECTATING.load(Ordering::Relaxed)).filter(|t| *t != 0),
    }
}

/// [`spectating`]'s last answer (0: none).
static SPECTATING: AtomicUsize = AtomicUsize::new(0);

/// The early hold is in use: its switch is on and the first step is hooked.
fn death_hold_on() -> bool {
    crate::solo_rules::live_death_hold() && START_HOOKED.load(Ordering::Relaxed)
}

/// Maps whose fight is a scripted loss: the world owner's death there moves the story on without a load (the Grafted
/// Scion in the Chapel of Anticipation, m10_01_00_00 -> the Stranded Graveyard). Test 2's host log (2026-12-03).
const SCRIPTED_LOSS_BLOCKS: [u32; 1] = [0x0A01_0000];
/// A held player there waits this long for the host's scripted move (its place) before "every other player is down".
const SCRIPTED_LOSS_WAIT: Duration = Duration::from_secs(60);

fn scripted_loss_here() -> bool {
    own_block().is_some_and(|b| SCRIPTED_LOSS_BLOCKS.contains(&b))
}

/// How long every other player is down before a held death is let go: longer in a scripted loss, where the host's
/// death is the story's and its move to the next map follows (follow_host then respawns this player there quietly).
fn partner_gone_after() -> Duration {
    if scripted_loss_here() { SCRIPTED_LOSS_WAIT } else { PARTNER_GONE }
}

/// Two map blocks are the same map: equal, or open-world tiles (areas 60, 61) of the same grid level.
fn same_map(a: u32, b: u32) -> bool {
    let open = |x: u32| matches!(x >> 24, 60 | 61);
    a == b || (open(a) && open(b) && a >> 24 == b >> 24 && a & 0xff == b & 0xff)
}

/// This player's current map block (dead players included).
fn own_block() -> Option<u32> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().map(|p| i32::from(p.current_block_id) as u32)
    })
    .flatten()
    .filter(|b| *b != 0 && *b != u32::MAX)
}

fn call_start(ori: usize, this: u64, proxy: u64, args: u64) {
    // SAFETY: `ori` is ilhook's trampoline of the first step `(this, proxy, args)`, on the game thread.
    let f: extern "win64" fn(u64, u64, u64) = unsafe { std::mem::transmute(ori) };
    f(this, proxy, args);
}

/// The death sequence's first step: skipped while this death is held (see the module notes).
fn gate_start(regs: *mut Registers, ori: usize) -> usize {
    ORI_START.store(ori, Ordering::Relaxed);
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let skip = catch_unwind(AssertUnwindSafe(|| {
        if !death_hold_on() {
            return false;
        }
        let Ok(mut after) = AFTER.lock() else { return false };
        match *after {
            After::Quiet { .. } => return true,
            After::Normal { load, since, .. } => {
                // Only this game's own death counts as the game having run the first step (review 2026-12-03: on the
                // host the call for a guest's death marked it, start_once was skipped, and the host stayed at 0 HP).
                if crate::solo_rules::player_alive() == Some(false) {
                    *after = After::Normal { load, since, ran: true };
                }
                return false;
            }
            After::Idle => {}
        }
        drop(after);
        let Ok(mut early) = EARLY.lock() else { return false };
        if early.is_some() {
            return true;
        }
        if !in_session() || partner_alive().is_none() {
            return false;
        }
        // 2026-12-03 (test 2): the first step also runs on the host when a guest dies. Only this game's own death is
        // held; any other call is the game's, as before the hold existed.
        if crate::solo_rules::player_alive() != Some(false) {
            if OTHER_STARTS.fetch_add(1, Ordering::Relaxed) < 5 {
                log::info!("boss_rules: the death sequence started while this player is alive (another player's death) — left to the game");
            }
            return false;
        }
        // The world owner's death in a scripted loss plays the story on (review 2026-12-03, test 2's log: the Grafted
        // Scion's loss cutscene came only after the hold let go): never held.
        if lobby() != Some(LobbyState::Client) && scripted_loss_here() {
            log::info!("boss_rules: died in a scripted loss (map {:#x}) — the game's own story runs, not held", own_block().unwrap_or(0));
            return false;
        }
        crate::follow_host::trip_done();
        *early = Some(Early {
            since: Instant::now(),
            defeats: BOSS_DEFEATS.load(Ordering::Relaxed),
            rests: partner_rests(),
            partner_missing_since: None,
            spectating: false,
            cam_target: None,
            block: own_block(),
            moved_since: None,
            waiting_logged: false,
            trip_logged: false,
        });
        log::info!(
            "boss_rules: died with another player alive — holding the death sequence (no YOU DIED){}",
            if fight_recent() { " in a boss fight" } else { "" }
        );
        true
    }))
    .unwrap_or(false);
    if skip {
        return 0;
    }
    call_start(ori, r.rcx, r.rdx, r.r8);
    0
}

/// Per frame: the held death's spectating and releases, and the first step's state after a release.
fn early_frame() {
    // After a release: back to idle once this player is alive again or a load ran.
    if let Ok(mut after) = AFTER.lock() {
        let load = crate::world_load::seq();
        let alive = crate::solo_rules::player_alive() == Some(true);
        match *after {
            After::Quiet { load: l } | After::Normal { load: l, .. } if alive || load != l => *after = After::Idle,
            After::Normal { load: l, since, ran: false } if since.elapsed() >= START_AGAIN_WITHIN => {
                // The game did not call the first step again (its watcher stopped): run it once from here.
                *after = After::Normal { load: l, since, ran: true };
                drop(after);
                start_once();
            }
            _ => {}
        }
    }
    let Ok(mut guard) = EARLY.lock() else { return };
    let Some(early) = guard.as_mut() else { return };
    let partner = partner_alive();
    match (partner, early.partner_missing_since) {
        (Some(_), _) => early.partner_missing_since = None,
        (None, None) => early.partner_missing_since = Some(Instant::now()),
        _ => {}
    }
    // 2026-12-03 (follow_host): a living player on a trip (or moved by a cutscene) is not "gone"; once its new place
    // has arrived, this player respawns there quietly.
    let trip = crate::follow_host::trip_state();
    if trip == crate::follow_host::TripState::Waiting {
        early.partner_missing_since = None;
        if !early.trip_logged {
            early.trip_logged = true;
            log::info!("boss_rules: a living player is travelling — waiting for its new place before respawning there");
        }
    }
    let block = own_block();
    // Open-world tiles of one grid are one map (review 2026-12-03: a body sliding across a 256 m tile edge counted as
    // "the map changed").
    let moved = matches!((early.block, block), (Some(a), Some(b)) if !same_map(a, b));
    match (moved, early.moved_since) {
        (true, None) => early.moved_since = Some(Instant::now()),
        (false, Some(_)) => early.moved_since = None,
        _ => {}
    }
    let normal = if BOSS_DEFEATS.load(Ordering::Relaxed) != early.defeats {
        Some("the boss was defeated")
    } else if partner_rests() != early.rests {
        Some("a living player rested at a grace")
    } else if early.partner_missing_since.is_some_and(|t| t.elapsed() >= partner_gone_after()) {
        Some("every other player is down or gone")
    } else if !in_session() {
        Some("the session ended")
    } else if early.since.elapsed() >= HOLD_MAX {
        Some("the hold ran out")
    } else if !death_hold_on() {
        Some("death_hold was switched off")
    } else {
        None
    };
    if let Some(why) = normal {
        let early = guard.take().expect("checked above");
        drop(guard);
        release_early(early, why, false, None);
        return;
    }
    if trip == crate::follow_host::TripState::Arrived && !crate::cutscene_watch::playing() {
        let early = guard.take().expect("checked above");
        drop(guard);
        crate::follow_host::trip_done();
        release_early(early, "a living player travelled or was moved on", true, None);
        return;
    }
    // 2026-12-03 (test 2): a guest's quiet release reloads at the host's place, so it waits until a living player's place
    // in the new block has arrived (respawn_target); meanwhile it stays held and spectating.
    let place_known = lobby() != Some(LobbyState::Client)
        || !crate::solo_rules::live_reload_at_host()
        || block.is_some_and(crate::respawn_target::spot_in_block);
    // Inside the living player's boss fight (a phase change's cutscene), host or guest: still spectating (review
    // 2026-12-03: the host had no such guard).
    let in_fight = crate::respawn_target::living_in_fight();
    if early.moved_since.is_some_and(|t| t.elapsed() >= MOVED_FOR) && (!place_known || in_fight) && !early.waiting_logged {
        early.waiting_logged = true;
        if in_fight {
            log::info!("boss_rules: this player's map changed while held, inside the living player's boss fight (a phase change) — still spectating");
        } else {
            log::info!("boss_rules: this player's map changed while held — waiting for the host's place there before the quiet respawn");
        }
    }
    if early.moved_since.is_some_and(|t| t.elapsed() >= MOVED_FOR) && place_known && !in_fight {
        let from = early.block;
        let early = guard.take().expect("checked above");
        drop(guard);
        release_early(early, "the host's world moved on (this player's map changed)", true, from.zip(block));
        return;
    }
    if early.since.elapsed() >= SPECTATE_AFTER {
        spectate_early(early, partner);
    }
}

fn spectate_early(early: &mut Early, partner: Option<usize>) {
    let on = crate::solo_rules::live_boss_spectate();
    let target = if on { partner } else { None };
    if target == early.cam_target {
        return;
    }
    early.cam_target = target;
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| {
        dbg.cam_override_chr_ins = target.and_then(|a| std::ptr::NonNull::new(a as *mut eldenring::cs::ChrIns));
    });
    if target.is_some() && !early.spectating {
        early.spectating = true;
        reset_camera(true);
        log::info!("boss_rules: spectating the partner (after the death animation)");
    }
}

/// The current death event's `this` and proxy (`[[0x143D6EED8]+0x18]+0x58`, `[[0x143D6EED8]+0x8]`).
fn death_event() -> Option<(usize, usize)> {
    let base = BASE.load(Ordering::Relaxed);
    let ev = peek::<usize>(base + DEATH_EVENT_OFFSET);
    let this = crate::patch::field::<usize>(ev, 0x18);
    let proxy = crate::patch::field::<usize>(ev, 0x8);
    (this >= 0x10000 && proxy >= 0x10000).then_some((this + 0x58, proxy))
}

/// The first step once from here (after a normal release the game's watcher did not call it again).
fn start_once() {
    let ori = ORI_START.load(Ordering::Relaxed);
    let Some((this, proxy)) = death_event() else {
        log::warn!("boss_rules: the death event is not readable; the first step was not run again");
        return;
    };
    if ori == 0 || crate::solo_rules::player_alive() != Some(false) {
        return;
    }
    log::info!("boss_rules: the first step was not called again after the release — running it once");
    let args = [0u8; 0x20];
    call_start(ori, this as u64, proxy as u64, args.as_ptr() as u64);
}

fn release_early(early: Early, why: &str, quiet: bool, moved: Option<(u32, u32)>) {
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| dbg.cam_override_chr_ins = None);
    reset_camera(false);
    let load = crate::world_load::seq();
    let held_for = early.since.elapsed().as_secs_f32();
    if !quiet {
        if let Ok(mut after) = AFTER.lock() {
            *after = After::Normal { load, since: Instant::now(), ran: false };
        }
        log::info!("boss_rules: {why} — the death sequence runs (YOU DIED, the usual respawn; held {held_for:.0} s)");
        return;
    }
    if let Ok(mut after) = AFTER.lock() {
        *after = After::Quiet { load };
    }
    let (from, to) = moved.unwrap_or_default();
    let Some((this, proxy)) = death_event() else {
        log::warn!("boss_rules: {why}, but the death event is not readable — the normal death runs instead");
        if let Ok(mut after) = AFTER.lock() {
            *after = After::Normal { load, since: Instant::now(), ran: false };
        }
        return;
    };
    let base = BASE.load(Ordering::Relaxed);
    let guest = lobby() == Some(LobbyState::Client);
    let (step, name) = if guest { (GUEST_STEP_OFFSET, "guest") } else { (HOST_STEP_OFFSET, "host") };
    log::info!(
        "boss_rules: {why} (block {from:#x} -> {to:#x}) — quiet respawn, no YOU DIED ({name} step from here; held {held_for:.0} s)"
    );
    // The hooked step's own entry: our hook (death_hold on) forwards it to the original. A guest's step takes r8b = 0
    // from its thunk (0x1405A7A59); the host's step does not read r8.
    let _ = call_step(base + step, this as u64, proxy as u64, 0);
}

/// The rune add: logged with its cause (while held, the runes are credited as usual; see the module notes).
fn gate_add_runes(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let base = BASE.load(Ordering::Relaxed);
    let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
    let amount = r.rdx as i32;
    let cause = if RET_KILL.contains(&ret) {
        "an enemy's death"
    } else if RET_BOSS.contains(&ret) {
        "the boss"
    } else if ret == RET_RUNE_ITEM {
        "a rune item"
    } else {
        "another source"
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let spectating = (RET_KILL.contains(&ret) || RET_BOSS.contains(&ret)) && amount > 0 && held();
        if RUNE_LOGS.fetch_add(1, Ordering::Relaxed) < 2000 && crate::solo_rules::live_net_watch() && in_session() {
            log::info!(
                "runes: +{amount} (rate {}) from {cause} (rva {ret:#x}){}",
                r.r8 as u8 != 0,
                if spectating { " — while spectating: the death's rune drop takes them into the lost runes" } else { "" }
            );
        }
    }));
    // SAFETY: `ori` is ilhook's trampoline of the (PlayerIns, amount, apply_rate) add.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9) as usize
}

