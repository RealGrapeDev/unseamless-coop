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
//! on the first frame after the game calls that first step (2026-12-05b, live switch `spectate_at_death_end`: the call
//! is the game's own YOU DIED moment, the end of the death animation; off: [`SPECTATE_AFTER_OLD`] after it, build 20).
//! Released:
//! - normally (the first step runs: YOU DIED, the usual respawn) when a living player rests at a grace, the boss is
//!   defeated, every other player is down or gone, the session ends, or after [`HOLD_MAX`];
//! - quietly (no banner: the late step runs directly, the first step stays skipped until the load) when this player's
//!   map block changes while held: the host's world moved on by script (test 1: the Grafted Scion's scripted loss
//!   carried the dead guest to the Stranded Graveyard, where it stayed held).
//!
//! 2026-12-05 (build 19, docs/plans/2026-12-05/01-scripted-death-no-spectate.md), live switch `fight_needs_boss_here`:
//! the Grafted Scion's scripted loss left the host at 1 HP and its boss bar slot kept the Scion's handle (static: only
//! the event's "bar off", a boss clear / phantom leave and world setup empty the slots; the HUD loop `0x140771C10`
//! never does), so the host's fight stayed on in the Stranded Graveyard and the dead guest spectated until a rest. A
//! bar now counts only while its boss is in this player's own area: the slot's handle names the boss's map block in
//! its high dword (the game's lookup `0x140508CD0` is keyed on it), compared by the area byte (`block >> 24`); a
//! global-set boss (block 0 or `u32::MAX`) and an unusable lookup count as before. A held death that hears of a move
//! inside a fight waits (follow_host's trip) until that player's fight is over, then respawns next to it quietly; never
//! while this game's own cutscene plays. Live switch `spectate_camera_guard`: a living, unheld player never keeps the
//! camera override (`WorldChrManDbg+0xB8`; the door prompt finder `0x140509040` looks around that character).
//!
//! 2026-12-05b (build 21, docs/plans/2026-12-05b/03-scripted-loss-return.md), live switch `scripted_loss_ends_fight`:
//! build 20 brought the dead guest back 19.45 s after the host's Grafted Scion cutscene, 14.96 s of it the fight mark's
//! 15 s tail. A living player's fight mark now drops at once when it stands outside the area of its fight's own
//! scripted-loss boss ([`SCRIPTED_LOSS_BLOCKS`]; [`left_lost_fight`], [`left_this_fight`]), and every fight-off edge
//! sends this player's place on the next tick (respawn_target::send_soon). The scripted loss chains two cutscenes
//! (10010000, then 60430000 from event 18000020) with a 40-70 ms gap: a held death's quiet release (both paths) waits
//! until this game's cutscene has been off [`RELEASE_QUIET`] ([`cutscene_over`]). Other bosses keep the 15 s tail; a
//! probe names any boss of another map found in another area during a fight's cutscene.
//!
//! 2026-12-05b (build 21, docs/plans/2026-12-05b/04-spectate-at-death-end.md), live switch `spectate_at_death_end`:
//! build 20 spectated a fixed 4 s after the hold; the owner saw that as "a short delay". Static analysis of 2.7.2.0
//! (read-only): the death watcher's poll (`0x1405AC380`) calls the first step only once a per-character death mark
//! reads set (`0x1403F4740`: a plain bit test, no timer). Only `0x1403FCE20` (from `0x1403EDA70`) sets it, and that is
//! reached from the anim-event handler (an ordinary death: the death animation's own end), the kill-volume code, and
//! the HP-0 handler only under a per-character flag or a virtual check (falls, kill volumes: at about 0 HP). So the
//! hold already is the end of the death animation: spectating now begins on the next frame ([`spectate_due`]; the
//! camera is never written inside the game's event poll). The log gives 0 HP ([`DEAD_AT`]) -> the mark -> spectate
//! and the camera's type, and a probe ([`cam_probe`], whatever the switch says) says whether ChrCam went (back) into
//! type 7 within [`CAM_PROBE_FOR`] (the ChrCam switch at `0x1403B1549`; `0x1403F3A50` reads the fall camera request,
//! ChrIns+0x1C8 bit 2). Re-traced for the review (2026-12-05, direct call sites only): `0x1403FCE20` sets the mark
//! unconditionally and has four callers, `0x1403EDA70` and its twin `0x1403EDB60` (both skip a set mark; the anim-event
//! handler `0x140428E70` calls the first and tail-calls the second), `0x1403EE830` (tail-jumped from `0x1405EEC10`) and
//! a site at `0x1403F536C` in a split function not named here; `0x1403EDA70` has a fourth caller, `0x1403E93C0`, reached
//! only indirectly. So other paths than the death animation can set the mark; the hold spectates at the mark whatever
//! set it, and the timing lines show how long after 0 HP it came. Review 2026-12-05b: those camera reads check their links (WorldChrMan, ChrCam, this player)
//! once per load ([`CAM_KNOWN`], asked on the 0 HP frame), never on the cut; a hold released inside the probe's 2 s
//! still writes its camera line ([`cam_probe_release_text`]).
//!
//! 2026-12-07b (build 23, docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item 122), live switches
//! `death_restart_runs` and `death_move_follows`: test 8's host fell off the Chapel after a Scion win; the Chapel held it
//! at 1 HP while the game ran its real death, and the go-home gate skipped its death restart (HP > 0 read as alive).
//! The first step now notes this player's own death before every early return ([`note_death_start`]): dead, or (the
//! world owner in a scripted-loss map) at the HP floor with no other player dead ([`OwnDeath`]; solo_rules' gate lets a
//! go-home through while it holds in this load, respawn_target sends this player as dead meanwhile); one line per
//! sequence (calls within 2 s are one), 5 sequences a session; a watchdog line when such a death has run 10 s with no
//! hold and no load. A guest's own death in a scripted-loss map after its boss was beaten, with this game's own story
//! move set (its respawn point became the map's post-loss grace in this load, [`SCRIPTED_LOSS_STORY`]) within
//! `STORY_LEAD` of its own death's start, is not held (or, set a frame after the hold began, released into the death
//! restart): it reloads at that grace in the host's world and follow_host tells the host ([`guest_story_check`]). Set
//! long before (test 8's G1: the host's fall made the guest's event set it, then kill the guest 2.45 s later) it is the
//! host's move: held as build 22, released quietly by the host's "H|".
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, SoloParamRepository, SpEffectParam, WorldChrMan, WorldChrManDbg};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::death_restart::{DriveWhy, GateClear, OwnDeathTrace, Step as DStep};
use unseamless_core::wipe::{self, Cam, WipeWhy};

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
/// Build 20: spectating began this long after the hold (the game's death mark). 2026-12-05b: used only with
/// `spectate_at_death_end` off; on, spectating begins on the first frame after the mark ([`spectate_due`]).
const SPECTATE_AFTER_OLD: Duration = Duration::from_secs(4);
/// ChrCam's camera type (+0x7C) and its death camera (7).
const CAM_TYPE: usize = 0x7C;
const DEATH_CAM: u32 = 7;
/// ChrIns+0x1C8 bit 2: the fall-death camera request (read by `0x1403F3A50`, called at `0x1403B14DA`; the ChrCam type
/// switch at `0x1403B1549` enters type 7 on it).
const FALL_CAM_REQUEST: usize = 0x1C8;
/// The camera probe watches this long after spectating begins, once per hold, at most [`CAM_PROBE_LINES`] lines a game.
const CAM_PROBE_FOR: Duration = Duration::from_secs(2);
const CAM_PROBE_LINES: u32 = 20;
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
/// Rune lines printed (spec 2026-12-05b/06 item 1: only printed lines count, an amount of 0 is never logged).
static RUNE_LOGS: AtomicU32 = AtomicU32::new(0);
const RUNE_LOG_MAX: u32 = 2000;
static OTHER_STARTS: AtomicU32 = AtomicU32::new(0);
/// 2026-12-07b: the own-death lines written (one per sequence, at most 5 a session).
static OWN_LINES: AtomicU32 = AtomicU32::new(0);
const OWN_LINES_MAX: u32 = 5;
/// 2026-12-07b: this player's own death as the first step saw it (signal (b), the watchdog, the sequences).
static OWN_DEATH: Mutex<OwnDeath> = Mutex::new(OwnDeath::new());
/// 2026-12-07b (`death_move_follows`): the load (+ 1; 0 = none) in which this guest's own death was its story move.
static STORY_MOVE_LOAD: AtomicU32 = AtomicU32::new(0);
/// 2026-12-07b: this game's respawn point (`GameMan+0xB60`) at the start of the current load: (load, value).
static STORY_BASE: Mutex<Option<(u32, u32)>> = Mutex::new(None);
/// Review of spec 03: when this game's own story move was first seen set in the current load: (load, when).
static STORY_SEEN: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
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
    /// The held-state line: when it was last written and how often (docs/plans/2026-12-05/01).
    state_logged_at: Option<Instant>,
    state_logs: u32,
    /// A quiet release waited for this game's cutscene to stay off [`RELEASE_QUIET`] (logged once per hold).
    debounce_logged: bool,
    /// 2026-12-05b: when this player's HP went to 0 ([`DEAD_AT`] at the hold; `None`: unknown), when spectating began,
    /// and whether the camera probe is done for this hold.
    dead_at: Option<Instant>,
    spectate_began: Option<Instant>,
    cam_probe_done: bool,
    /// Spec 2026-12-07c/05: the camera's place line (waiting for a living copy), once per hold.
    wait_logged: bool,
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

/// This player's own death as the death sequence's first step saw it (2026-12-07b).
struct OwnDeath {
    /// The load the last own-death call came in (`None`: none yet).
    load: Option<u32>,
    /// The last own-death call, and when this sequence began.
    last_call: Option<Instant>,
    began: Option<Instant>,
    /// The watchdog: since when this death has run without a hold (`None`: not watched), and whether it was reported.
    unheld_since: Option<Instant>,
    reported: bool,
    /// The last call that was not this player's own death (its own sequences, for its line).
    other_last: Option<Instant>,
}

impl OwnDeath {
    const fn new() -> Self {
        OwnDeath { load: None, last_call: None, began: None, unheld_since: None, reported: false, other_last: None }
    }

    /// One own-death call in `load`: whether it begins a new sequence (its line is due; the watchdog starts again).
    fn own_call(&mut self, load: u32, now: Instant) -> bool {
        let since = self.last_call.map(|t| now.saturating_duration_since(t));
        let new = unseamless_core::death_restart::new_sequence(since) || self.load != Some(load);
        self.load = Some(load);
        self.last_call = Some(now);
        if new {
            self.began = Some(now);
            self.unheld_since = Some(now);
            self.reported = false;
        }
        new
    }

    /// One call for another player's death: whether it begins a new sequence of those.
    fn other_call(&mut self, now: Instant) -> bool {
        let new = unseamless_core::death_restart::new_sequence(self.other_last.map(|t| now.saturating_duration_since(t)));
        self.other_last = Some(now);
        new
    }

    /// When this player's own death sequence began, if it was in `load`.
    fn began_in(&self, load: u32) -> Option<Instant> {
        if self.load == Some(load) { self.began } else { None }
    }

    /// Signal (b): an own-death call in this load, recently.
    fn pending(&self, load: u32, now: Instant) -> bool {
        unseamless_core::death_restart::own_death_pending(self.load, load, self.last_call.map(|t| now.saturating_duration_since(t)))
    }

    /// The watchdog, once a frame: `held` (or loading) restarts its time, a load or HP back above the floor ends it.
    /// Returns the time since the death began when its "stuck" line is due (once per death).
    /// 2026-12-07c (spec 05, decision 8): `others_down` (every other player reads down, by copy and place) waits 20 s.
    fn watchdog(&mut self, load: u32, held: bool, recovered: bool, now: Instant, others_down: bool) -> Option<Duration> {
        let since = self.unheld_since?;
        if self.load != Some(load) || recovered {
            self.unheld_since = None;
            return None;
        }
        if held {
            self.unheld_since = Some(now);
            return None;
        }
        let unheld = now.saturating_duration_since(since);
        if !unseamless_core::death_restart::stuck_due(unheld, false, false, self.reported, others_down) {
            return None;
        }
        self.reported = true;
        Some(now.saturating_duration_since(self.began.unwrap_or(since)))
    }
}

static EARLY: Mutex<Option<Early>> = Mutex::new(None);
static AFTER: Mutex<After> = Mutex::new(After::Idle);
static LAST_FIGHT: Mutex<Option<Instant>> = Mutex::new(None);
/// This living player's boss fight, for moves (follow_host): refreshed while a boss bar shows and through a cutscene
/// that began during the fight (a boss's second phase: the bar goes, a cutscene moves the players, a new bar comes);
/// dropped when this player dies (a fight it lost is over for it: the Grafted Scion's scripted loss).
/// 2026-12-05 (`fight_needs_boss_here`): "a boss bar shows" means a bar whose boss is in this player's own area
/// ([`boss_bar_here`]), for this mark and [`LAST_FIGHT`] alike.
static FIGHT_ON: Mutex<Option<Instant>> = Mutex::new(None);
/// [`fight_on`]'s value on the last frame (its edges are logged), and how many edge lines were written.
static FIGHT_WAS: AtomicBool = AtomicBool::new(false);
static FIGHT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Each boss bar slot's last (handle, meaning), for the slot line; and how many slot lines were written.
static SLOTS: Mutex<[(u64, Option<Bar>); 3]> = Mutex::new([(u64::MAX, None); 3]);
static SLOT_LOGS: AtomicU32 = AtomicU32::new(0);
/// The character lookup's guard did not match (logged once).
static LOOKUP_WARNED: AtomicBool = AtomicBool::new(false);
/// Camera overrides cleared on a living, unheld player (logged at most 20 times).
static CAM_GUARD_LOGS: AtomicU32 = AtomicU32::new(0);
/// The held-state line comes this often while a death is held, at most [`HELD_LINES_MAX`] times per hold.
const HELD_LINE_EVERY: Duration = Duration::from_secs(5);
const HELD_LINES_MAX: u32 = 60;
/// 2026-12-05b (`scripted_loss_ends_fight`): a held death's quiet release waits until this game's cutscene has been off
/// this long (the Grafted Scion's scripted loss chains two cutscenes with a 40-70 ms gap between them).
const RELEASE_QUIET: Duration = Duration::from_secs(1);
/// Since when this game's cutscene has been off (`None` while one plays); set at the top of every frame.
static NO_CUTSCENE_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
/// The handles of the boss bar slots that counted for this player's fight on the last frame any did (the fight's own
/// bosses, `u64::MAX` for the other slots): only such a slot, left behind in a scripted loss's map, ends the fight at
/// once (a stale Scion slot must not end a later fight elsewhere).
static FIGHT_BOSSES: Mutex<[u64; 3]> = Mutex::new([u64::MAX; 3]);
/// Probe: the "not a scripted loss" line was written in this fight (cleared at each fight-on edge), and how many were.
static NOT_LOSS_LOGGED: AtomicBool = AtomicBool::new(false);
static NOT_LOSS_LOGS: AtomicU32 = AtomicU32::new(0);
/// 2026-12-05b (`spectate_at_death_end`'s timing lines): when this player's HP was first seen at 0 (`player_alive()`
/// became `Some(false)`), cleared when it is alive again; set in [`frame`], read when a death is held.
static DEAD_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// Camera probe lines written this game ([`CAM_PROBE_LINES`] at most, then one cap line).
static CAM_PROBE_LOGS: AtomicU32 = AtomicU32::new(0);
/// Review 2026-12-05b: the camera reads' links (WorldChrMan, its ChrCam, this game's player), each checked once per
/// load and pointer (`door_watch::Known`): one OS question per link a load, asked first on this player's 0 HP frame
/// ([`cam_warm_due`]), not on the spectate cut. Taken with `try_lock`: busy reads as unknown.
static CAM_KNOWN: Mutex<crate::door_watch::Known<3>> = Mutex::new(crate::door_watch::Known::new());
const CAM_LINK_WCM: usize = 0;
const CAM_LINK_CAM: usize = 1;
const CAM_LINK_PLAYER: usize = 2;

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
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

/// What one boss bar slot means for this living player's fight (docs/plans/2026-12-05/01).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bar {
    /// No boss in the slot (selector `0xFFFFFFFF`).
    Empty,
    /// Its boss exists in this player's area (a global-set boss that exists; or the lookup cannot be used: the raw
    /// test; or it cannot run now, a load, and the boss's map is not in another area).
    Counts,
    /// Its boss's map is in another area than this player's (found or not).
    Elsewhere,
    /// Its boss no longer exists (a slot left behind).
    Gone,
}

impl Bar {
    fn text(self) -> &'static str {
        match self {
            Bar::Empty => "empty",
            Bar::Counts => "counts",
            Bar::Elsewhere => "its boss is in another area",
            Bar::Gone => "its boss is gone",
        }
    }
}

/// What the game's character lookup said for one boss bar slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lookup {
    /// It found the character.
    Found,
    /// It ran and did not find it.
    Missing,
    /// It cannot run now (this game's main player is not active: a load).
    Later,
    /// Its guard did not match (`horse_watch::lookup_ok`): never used this run.
    Unusable,
}

/// handle: the slot's u64 at +8 (low dword the selector, high dword the boss's map block); lookup: what the game's
/// lookup said; own: this player's block. A bar counts only for a character that exists, in this player's area (areas
/// compared by `block >> 24`, so the tiles and blocks of one area never read as elsewhere); global-set characters
/// (block 0 or `u32::MAX`) have no area and count when they exist. The area needs no lookup: a boss in another area is
/// elsewhere during a load too (review 2026-12-05: a stale slot must not refresh the fight on load frames); only a
/// lookup whose guard failed keeps today's raw test for every slot.
fn bar_state(handle: u64, lookup: Lookup, own: Option<u32>) -> Bar {
    if handle as u32 == u32::MAX {
        return Bar::Empty;
    }
    if lookup == Lookup::Unusable {
        return Bar::Counts;
    }
    let block = (handle >> 32) as u32;
    let has_area = block != 0 && block != u32::MAX;
    if has_area && own.is_some_and(|own| own >> 24 != block >> 24) {
        return Bar::Elsewhere;
    }
    match lookup {
        Lookup::Found | Lookup::Later | Lookup::Unusable => Bar::Counts,
        Lookup::Missing => Bar::Gone,
    }
}

/// `FIGHT_ON`'s next value: dropped when this player is dead; dropped too while this living player stands outside the
/// area of its fight's scripted-loss boss with no bar of this area (`left`, `scripted_loss_ends_fight`: the stale slot
/// keeps it true until the next load, so the cutscene clause cannot bring the mark back); refreshed while `bar` or while
/// a cutscene plays within [`FIGHT_RECENT`] of the last refresh (a phase change's cutscene), else kept (unknown HP: a
/// load).
fn next_fight(prev: Option<Instant>, now: Instant, alive: Option<bool>, bar: bool, playing: bool, left: bool) -> Option<Instant> {
    match alive {
        Some(false) => None,
        Some(true) if left && !bar => None,
        Some(true) if bar || (playing && fight_fresh(prev, now)) => Some(now),
        _ => prev,
    }
}

/// Whether a boss bar slot's boss is a scripted loss's (its map, the handle's high dword, in [`SCRIPTED_LOSS_BLOCKS`])
/// while this player stands in another area (areas compared by `block >> 24`, as [`bar_state`]). No character lookup:
/// a boss that reads Missing or Later counts the same. This player's block unknown: false (the 15 s tail).
fn left_lost_fight(handle: u64, own: Option<u32>) -> bool {
    if handle as u32 == u32::MAX {
        return false;
    }
    let map = (handle >> 32) as u32;
    SCRIPTED_LOSS_BLOCKS.contains(&map) && own.is_some_and(|own| own >> 24 != map >> 24)
}

/// Whether the slot that left a scripted loss ([`left_lost_fight`]) is one of this fight's own bosses (the slots that
/// counted on the last frame any did): a slot left behind from an earlier fight never ends a later one.
fn left_this_fight(handle: u64, bosses: &[u64; 3]) -> bool {
    handle as u32 != u32::MAX && bosses.contains(&handle)
}

/// Why the fight mark went off, for its edge line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FightOff {
    /// This player died (or the mark was dropped while its HP was unknown).
    Died,
    /// No bar counted for [`FIGHT_RECENT`].
    NoBar,
    /// This player stands outside the area of its fight's scripted-loss boss.
    LeftLoss { map: u32, own: u32 },
}

/// The reason for a fight-off edge: the mark still set means it aged out; dropped while alive and outside a scripted
/// loss's area means [`FightOff::LeftLoss`]; any other drop is a death.
fn off_reason(marked: bool, alive: Option<bool>, left: Option<(u32, u32)>) -> FightOff {
    match (marked, alive, left) {
        (true, _, _) => FightOff::NoBar,
        (false, Some(true), Some((map, own))) => FightOff::LeftLoss { map, own },
        _ => FightOff::Died,
    }
}

/// The fight-off edge line's reason text (`rule`: `fight_needs_boss_here`).
fn off_text(off: FightOff, rule: bool) -> String {
    match (off, rule) {
        (FightOff::Died, _) => "this player died".to_string(),
        (FightOff::LeftLoss { map, own }, _) => format!("this player left the scripted loss's map {map:#x} for {own:#x}"),
        (FightOff::NoBar, true) => "no boss bar of this area for 15 s".to_string(),
        (FightOff::NoBar, false) => "no boss bar for 15 s".to_string(),
    }
}

/// [`NO_CUTSCENE_SINCE`]'s next value: `None` while a cutscene plays, else the first frame with none.
fn cutscene_off_since(prev: Option<Instant>, playing: bool, now: Instant) -> Option<Instant> {
    if playing { None } else { Some(prev.unwrap_or(now)) }
}

/// Whether a held death's quiet release may fire as far as this game's cutscene goes: none plays and (`wait`:
/// `scripted_loss_ends_fight`) none has for [`RELEASE_QUIET`], so a release never lands between two chained cutscenes.
/// `wait` false: build 20's `!playing`.
fn cutscene_over(playing: bool, quiet_for: Option<Duration>, wait: bool) -> bool {
    !playing && (!wait || quiet_for.is_some_and(|d| d >= RELEASE_QUIET))
}

/// The held line's cutscene part: `playing` or `off {s} s`.
fn cutscene_text(playing: bool, quiet_for: Option<Duration>) -> String {
    match (playing, quiet_for) {
        (true, _) => "playing".to_string(),
        (false, Some(d)) => format!("off {:.1} s", d.as_secs_f32()),
        (false, None) => "off".to_string(),
    }
}

/// 2026-12-05b (`spectate_at_death_end`): whether a held death spectates now. `at_end` (the switch on): at once, since
/// the hold itself is the game's death mark (its YOU DIED moment, the end of the death animation); off: build 20's
/// [`SPECTATE_AFTER_OLD`] after the hold.
fn spectate_due(held_for: Duration, at_end: bool) -> bool {
    at_end || held_for >= SPECTATE_AFTER_OLD
}

/// [`DEAD_AT`]'s next value: set on the first frame this player's HP reads 0, kept while dead or unknown (no active
/// player: a load), cleared when alive.
fn dead_at_step(prev: Option<Instant>, alive: Option<bool>, now: Instant) -> Option<Instant> {
    match alive {
        Some(true) => None,
        Some(false) => Some(prev.unwrap_or(now)),
        None => prev,
    }
}

/// Review 2026-12-05b: whether this frame is this player's 0 HP frame ([`DEAD_AT`] newly set), where the camera links
/// are checked ahead of the spectate cut.
fn cam_warm_due(prev: Option<Instant>, next: Option<Instant>) -> bool {
    prev.is_none() && next.is_some()
}

/// Review 2026-12-05b: the camera probe's closing line when a hold is released while it still watches (`done` false):
/// how long it watched, or that spectating never began. `None` when the probe already wrote its line (or its cap shut).
fn cam_probe_release_text(spectate_for: Option<Duration>, done: bool) -> Option<String> {
    if done {
        return None;
    }
    Some(match spectate_for {
        Some(d) => format!(
            "boss_rules: the camera stayed out of type 7 for {} ms after spectating began (the hold was released first)",
            d.as_millis()
        ),
        None => "boss_rules: no camera probe for this death (the hold was released before spectating began)".to_string(),
    })
}

/// The hold line's timing part: how long after 0 HP the game marked the death done (the first step's call).
fn mark_text(dead_for: Option<Duration>) -> String {
    match dead_for {
        Some(d) => format!("the game marked the death done {:.2} s after 0 HP", d.as_secs_f32()),
        None => "0 HP time unknown".to_string(),
    }
}

/// The spectate line's timing part: since 0 HP, since the game's death mark (the hold), and the camera's type then.
fn spectate_text(dead_for: Option<Duration>, mark_for: Duration, cam_type: Option<u32>) -> String {
    let dead = match dead_for {
        Some(d) => format!("{:.2} s after 0 HP", d.as_secs_f32()),
        None => "0 HP time unknown".to_string(),
    };
    let cam = cam_type.map_or_else(|| "unknown".to_string(), |t| t.to_string());
    format!("{dead}, {} ms after the game's death mark, camera type {cam}", mark_for.as_millis())
}

/// One frame of the camera probe.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CamProbe {
    /// Still watching.
    Watch,
    /// The camera reads the death camera (type 7) while the override is set: the line, then done.
    Seen,
    /// [`CAM_PROBE_FOR`] passed without that: the "stayed out" line, then done.
    Never,
}

/// The camera probe's step: `since` spectating began, ChrCam's type now, whether the camera override is set now.
fn cam_probe_step(since: Duration, cam_type: Option<u32>, override_set: bool) -> CamProbe {
    if since <= CAM_PROBE_FOR && override_set && cam_type == Some(DEATH_CAM) {
        CamProbe::Seen
    } else if since >= CAM_PROBE_FOR {
        CamProbe::Never
    } else {
        CamProbe::Watch
    }
}

/// Probe: a slot whose boss was found in another area during a fight's cutscene and whose map is not a scripted loss's
/// (does a real phase change ever cross an area?).
fn elsewhere_not_a_loss(state: Bar, lookup: Lookup, fight: bool, playing: bool, handle: u64) -> bool {
    state == Bar::Elsewhere && lookup == Lookup::Found && fight && playing && !SCRIPTED_LOSS_BLOCKS.contains(&((handle >> 32) as u32))
}

/// Whether a fight mark refreshed at `t` still holds at `now`.
fn fight_fresh(t: Option<Instant>, now: Instant) -> bool {
    t.is_some_and(|t| now.saturating_duration_since(t) <= FIGHT_RECENT)
}

/// What [`boss_bar_here`] saw this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BarsHere {
    /// A slot counts for this player's fight.
    counts: bool,
    /// The handles of the slots that count (`u64::MAX` for the others).
    counting: [u64; 3],
    /// The first slot whose boss is a scripted loss's while this player stands in another area ([`left_lost_fight`]):
    /// its handle, its map block and this player's block.
    left: Option<(u64, u32, u32)>,
}

impl BarsHere {
    const NONE: BarsHere = BarsHere { counts: false, counting: [u64::MAX; 3], left: None };
}

/// Whether a boss bar's boss is in this player's own area now ([`bar_state`] per slot). Outside a session the raw
/// test (the fight bit is only sent in sessions). Every slot's (handle, meaning) change is logged (at most 100 lines),
/// whatever `fight_needs_boss_here` says: with it off the answer is not used, the lines are a probe. While the lookup
/// cannot run (a load) no slot line is written and the slots' last values are kept, so loads do not use the budget.
/// 2026-12-05b: also the counting slots' handles and a slot that left a scripted loss (`playing`: this game's cutscene,
/// for the "not a scripted loss" probe, written whatever `scripted_loss_ends_fight` says).
fn boss_bar_here(playing: bool) -> BarsHere {
    if !in_session() {
        return BarsHere { counts: boss_bar_shown(), ..BarsHere::NONE };
    }
    let base = BASE.load(Ordering::Relaxed);
    let fe = peek::<usize>(base + FE_MAN_OFFSET);
    if fe < 0x10000 {
        return BarsHere::NONE;
    }
    if !crate::horse_watch::lookup_ok() && base != 0 && !LOOKUP_WARNED.swap(true, Ordering::Relaxed) {
        log::info!("boss_rules: the character lookup does not read as expected — boss bars count as before");
    }
    let usable = crate::horse_watch::lookup_ok();
    let ready = crate::horse_watch::lookup_ready();
    let own = own_block();
    let fight = fight_on();
    let mut slots = SLOTS.lock().ok();
    let mut out = BarsHere::NONE;
    for slot in 0..3 {
        let handle = peek::<u64>(fe + BOSS_BARS + slot * 0x20 + 8);
        let empty = handle as u32 == u32::MAX;
        let chr = if ready && !empty { crate::horse_watch::chr_by_handle(handle) } else { None };
        let lookup = match (usable, ready, chr) {
            (false, _, _) => Lookup::Unusable,
            (true, false, _) => Lookup::Later,
            (true, true, Some(_)) => Lookup::Found,
            (true, true, None) => Lookup::Missing,
        };
        let state = bar_state(handle, lookup, own);
        // Spec 2026-12-08/04 decision 8: the bar of a fight this player was judged far from (the host after its hold) and
        // has not entered by its own fog is elsewhere: never this player's fight, place bit, held death or wipe.
        let state = if state == Bar::Counts && crate::boss_intro::bar_elsewhere((handle >> 32) as u32, chr) { Bar::Elsewhere } else { state };
        if state == Bar::Counts {
            out.counts = true;
            out.counting[slot] = handle;
        }
        if out.left.is_none()
            && let Some(own) = own.filter(|_| left_lost_fight(handle, own))
        {
            out.left = Some((handle, (handle >> 32) as u32, own));
        }
        if elsewhere_not_a_loss(state, lookup, fight, playing, handle)
            && !NOT_LOSS_LOGGED.swap(true, Ordering::Relaxed)
            && crate::door_watch::take_line(&NOT_LOSS_LOGS, 20, "boss_rules: bosses of other maps elsewhere in a fight")
        {
            log::info!(
                "boss_rules: a boss bar's boss is in an area this player left (map {:#x}, this player {:#x}) — not a scripted loss, the 15 s tail applies",
                (handle >> 32) as u32,
                own.unwrap_or(0)
            );
        }
        if lookup != Lookup::Later
            && let Some(seen) = slots.as_mut()
            && seen[slot] != (handle, Some(state))
        {
            seen[slot] = (handle, Some(state));
            if crate::door_watch::take_line(&SLOT_LOGS, 100, "boss_rules: boss bar slots") {
                let found = match chr {
                    _ if !usable => "lookup unusable".to_string(),
                    _ if empty => "no character".to_string(),
                    Some(a) => format!("character {a:#x}, ChrIns block {:#x}", peek::<u32>(a + 0x30)),
                    None => "not found".to_string(),
                };
                log::info!(
                    "boss_rules: boss bar slot {slot}: handle {handle:#x} (its map {:#x}) -> {found}, this player in {:#x} — {} for the fight",
                    (handle >> 32) as u32,
                    own.unwrap_or(0),
                    state.text()
                );
            }
        }
    }
    out
}

/// The fight mark's edges, logged (at most 200 lines per game). 2026-12-05b: a fight-on edge re-arms the "not a scripted
/// loss" probe; a fight-off edge (`send`: `scripted_loss_ends_fight`) sends this player's place on the next tick.
fn log_fight_edge(bar: bool, off: FightOff, rule: bool, send: bool) {
    let on = fight_on();
    if FIGHT_WAS.swap(on, Ordering::Relaxed) == on {
        return;
    }
    if on {
        NOT_LOSS_LOGGED.store(false, Ordering::Relaxed);
    } else if send {
        crate::respawn_target::send_soon();
    }
    if !crate::door_watch::take_line(&FIGHT_LOGS, 200, "boss_rules: fight edges") {
        return;
    }
    if on {
        let why = match (bar, rule) {
            (true, true) => "a boss bar of this area",
            (true, false) => "a boss bar",
            (false, _) => "a cutscene in the fight",
        };
        log::info!("boss_rules: fight on ({why})");
    } else {
        log::info!("boss_rules: fight off ({})", off_text(off, rule));
    }
}

/// Whether this (living) player is in a boss fight now, its phase cutscenes included (owner, 2026-12-03: "There are
/// bosses in the game with second phases followed by a cutscene that moves the player. If the guest is dead while that
/// happens, would our current rule make the guest alive again"). Sent with its place; such a move never revives a dead
/// player nor warps a living guest (the game's own cutscene moves the players in the arena).
pub(crate) fn fight_on() -> bool {
    FIGHT_ON.lock().ok().is_some_and(|t| fight_fresh(*t, Instant::now()))
}

/// docs/plans/2026-12-06/04-smooth-partner-movement.md (B3, `net_watch`, log only): while this player's boss fight is on,
/// the handles of the fight's own boss bar slots ([`FIGHT_BOSSES`], `u64::MAX` for the others); `None` outside a fight.
pub(crate) fn fight_boss_handles() -> Option<[u64; 3]> {
    if !fight_on() {
        return None;
    }
    FIGHT_BOSSES.try_lock().ok().map(|b| *b)
}

pub(crate) fn fight_recent() -> bool {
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

/// docs/plans/2026-12-06/07-boss-talk-and-echo.md (talk_sync's `boss_talk_local`, owner decision 3): how long after a
/// boss bar last counted for this player's fight ([`LAST_FIGHT`]) the fight's own bosses ([`FIGHT_BOSSES`]) still make
/// a talk the boss's. [`FIGHT_BOSSES`] is never cleared (only overwritten while a bar counts), so it needs this bound.
pub(crate) const BOSS_TALK_WINDOW: Duration = Duration::from_secs(10);

/// What decides whether a talk's owner is a boss (talk_sync, spec 2026-12-06/07): the three boss bar slots' handles
/// now (CSFeMan +0x5BF0 + slot * 0x20 + 8, `u64::MAX` when unreadable), the fight's own bosses and how long ago a bar
/// last counted (`None`: never, or the lock was busy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BossView {
    pub bars: [u64; 3],
    pub fight: [u64; 3],
    pub last_fight_ago: Option<Duration>,
}

/// The boss bar slots, the fight's bosses and the last fight's age now (plain reads; locks taken with `try_lock`, a
/// busy one reads as nothing known). Called from talk_sync's talk script update hook and the talk question hook.
pub(crate) fn boss_view() -> BossView {
    let base = BASE.load(Ordering::Relaxed);
    let fe = if base == 0 { 0 } else { peek::<usize>(base + FE_MAN_OFFSET) };
    let mut bars = [u64::MAX; 3];
    if fe >= 0x10000 {
        for (slot, bar) in bars.iter_mut().enumerate() {
            *bar = peek::<u64>(fe + BOSS_BARS + slot * 0x20 + 8);
        }
    }
    let fight = FIGHT_BOSSES.try_lock().map(|b| *b).unwrap_or([u64::MAX; 3]);
    let last_fight_ago = LAST_FIGHT.try_lock().ok().and_then(|t| *t).map(|t| t.elapsed());
    BossView { bars, fight, last_fight_ago }
}

/// Whether `handle` (a talk instance's owner, +0x40) is a boss of this fight (pure): in a boss bar slot now, or one of
/// the fight's own bosses while a bar counted within [`BOSS_TALK_WINDOW`]. An empty or unreadable handle (0, or its low
/// half all ones as an empty bar slot reads) never is.
pub(crate) fn fight_boss_in(handle: u64, view: &BossView) -> bool {
    if handle == 0 || handle as u32 == u32::MAX {
        return false;
    }
    view.bars.contains(&handle) || (view.last_fight_ago.is_some_and(|a| a <= BOSS_TALK_WINDOW) && view.fight.contains(&handle))
}

/// Whether `handle` is a boss of this fight now ([`fight_boss_in`] on [`boss_view`]).
pub(crate) fn is_fight_boss(handle: u64) -> bool {
    fight_boss_in(handle, &boss_view())
}

/// When this player's HP was first seen at 0 ([`DEAD_AT`]; `None` while alive, or when the lock is busy).
pub(crate) fn dead_since() -> Option<Instant> {
    DEAD_AT.try_lock().ok().and_then(|t| *t)
}

/// How many other players' characters in this game are in the world and alive ([`partner_alive`]'s test, counted;
/// talk_sync's `boss_death_line_quiet` line).
pub(crate) fn others_alive() -> u32 {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        (0..set.capacity as usize)
            .filter(|&i| {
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
                remote_alive(unsafe { chr.as_ref() })
            })
            .count() as u32
    })
    .unwrap_or(0)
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

/// 2026-12-07b, signal (b) of the go-home gate: this player's own death sequence was seen in this load, recently (dead,
/// or at the HP floor with no other player dead).
pub(crate) fn own_death_restart() -> bool {
    OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).pending(crate::world_load::seq(), Instant::now())
}

/// 2026-12-07b: this guest's own death in this load was its story move (respawn_target points its reload at its own
/// respawn point; gate_step never holds it).
pub(crate) fn own_story_move() -> bool {
    STORY_MOVE_LOAD.load(Ordering::Relaxed) == crate::world_load::seq().wrapping_add(1)
}

/// The death mark (`[[chr+0x58]+0xC8]+0x24` bit 0, the bit the death watcher's poll `0x1403F4740` tests) of this game's
/// player, as text for the lines ("1", "0", "unknown"). Probe only (PORT item 122: whether a living player ever has it).
pub(crate) fn own_death_mark_text() -> String {
    let chr = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| p.as_ptr() as usize))
        .flatten()
        .unwrap_or(0);
    let holder = crate::patch::field::<usize>(chr, 0x58);
    let block = crate::patch::field::<usize>(holder, 0xC8);
    if block < 0x10000 {
        return "unknown".to_string();
    }
    (crate::patch::field::<u32>(block, 0x24) & 1).to_string()
}

/// This game's player's current animation id (probe for the own-death line; `None` = no active player).
fn own_anim() -> Option<i32> {
    crate::sdk::with_active_main_player(|p| {
        let ta = &p.superclass().modules.time_act;
        let slot = (ta.read_idx as usize) % ta.anim_queue.len();
        ta.anim_queue[slot].anim_id
    })
}

/// Each scripted loss's map, its boss's flag and the grace its story move sets as the respawn point (the Grafted Scion:
/// 10010800, the Stranded Graveyard's 18002020; test 8: both games' `GameMan+0xB60` turned 18002020 at the host's fall,
/// the guest's from 10012020, the host's from 10012020 after 0 at the load).
pub(crate) const SCRIPTED_LOSS_STORY: [(u32, u32, u32); 1] = [(0x0A01_0000, 10_010_800, 18_002_020)];

/// This game's respawn point (`GameMan+0xB60`; 0 when GameMan is not there).
fn respawn_point() -> u32 {
    crate::patch::field::<u32>(crate::grace_watch::game_man(), 0xb60)
}

/// The respawn point at the start of the current load (taken on the first ask in a load: every frame from [`frame`]).
fn story_base(now: u32) -> u32 {
    let load = crate::world_load::seq();
    let mut base = STORY_BASE.lock().unwrap_or_else(PoisonError::into_inner);
    match *base {
        Some((l, v)) if l == load => v,
        _ => {
            *base = Some((load, now));
            now
        }
    }
}

/// 2026-12-07b: (in a scripted-loss map, its boss beaten, this game's own story move set in this load).
pub(crate) fn death_move_facts() -> (bool, bool, bool) {
    let Some(block) = own_block() else { return (false, false, false) };
    let Some(&(_, boss_flag, grace)) = SCRIPTED_LOSS_STORY.iter().find(|(b, _, _)| *b == block) else {
        return (false, false, false);
    };
    let beaten = crate::flag_sync::read_flag(boss_flag) == Some(true);
    (true, beaten, own_story_set(grace))
}

/// Whether this game's respawn point became `grace` in this load.
fn own_story_set(grace: u32) -> bool {
    let now = respawn_point();
    let at_load = story_base(now);
    unseamless_core::death_restart::story_set(now, at_load, grace)
}

/// Review of spec 03: when this game's own story move was first seen set in this load (`set`: it is set now; recorded
/// on the first frame or call that sees it). `None` while it is not set.
fn story_seen(set: bool) -> Option<Instant> {
    if !set {
        return None;
    }
    let load = crate::world_load::seq();
    let mut seen = STORY_SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    match *seen {
        Some((l, t)) if l == load => Some(t),
        _ => {
            let now = Instant::now();
            *seen = Some((load, now));
            Some(now)
        }
    }
}

/// Per frame (no flag read): the story move's first sight in this load, in a scripted-loss map.
fn note_story_seen() {
    let grace = own_block().and_then(|b| SCRIPTED_LOSS_STORY.iter().find(|(m, _, _)| *m == b).map(|&(_, _, g)| g));
    let _ = story_seen(grace.is_some_and(own_story_set));
}

/// What the first step's own note found (2026-12-07b).
#[derive(Clone, Copy, Default)]
struct StartNote {
    /// This player's own death (dead, or at the HP floor with no other player dead).
    own: bool,
    /// A new sequence of calls for another player's death (its line is due).
    other_line: bool,
    /// This guest's own story move: not held.
    guest_story: bool,
    /// 2026-12-08 (spec 01): this call began a new sequence of this player's own death.
    new_own: bool,
}

/// The first step's note, before every early return (so signal (b) and the watchdog work with the hold off).
fn note_death_start() -> StartNote {
    let hp = crate::solo_rules::own_hp();
    // The other players' state and the place matter only above 0 HP (the floor's test). Review of spec 03 (finding 5):
    // the floor exists only for the world owner (lobby Host or no session) in a scripted-loss map.
    let above = hp.is_some_and(|h| h > 0);
    // Spec 2026-12-09/06: a host whose floor effect was vetoed in this load has no floor (its death is a real one).
    let floor_here = above && lobby() != Some(LobbyState::Client) && scripted_loss_here() && !floor_vetoed();
    let other_dead = floor_here && other_player_dead();
    let own = unseamless_core::death_restart::own_death_start(hp, other_dead, floor_here);
    let now = Instant::now();
    let load = crate::world_load::seq();
    let mut note = StartNote { own, ..StartNote::default() };
    let mut d = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner);
    if own {
        let new = d.own_call(load, now);
        drop(d);
        // 2026-12-08 (spec 01): the driver's trace of this death starts with its sequence.
        note.new_own = new;
        if new {
            drive_begin(load, now);
        }
        if new && hp.is_some_and(|h| h > 0) && crate::door_watch::take_line(&OWN_LINES, OWN_LINES_MAX, "boss_rules: own death lines") {
            log::info!(
                "boss_rules: this player's own death at an HP floor (HP {}, map {:#x}, death mark {}, anim {}) — left to the game; {}",
                hp.unwrap_or(0),
                own_block().unwrap_or(0),
                own_death_mark_text(),
                own_anim().map_or_else(|| "unknown".to_string(), |a| a.to_string()),
                if crate::solo_rules::live_death_restart_runs() { "its restart will run" } else { "death_restart_runs is off: build 22's gate" }
            );
        }
    } else {
        note.other_line = d.other_call(now);
        drop(d);
    }
    if own && hp.is_some_and(|h| h <= 0) {
        note.guest_story = guest_story_check();
        if note.guest_story {
            mark_guest_story("not held: it moves on by itself");
        }
    }
    note
}

/// A dead guest's own story move (owner decision 6, `death_move_follows`): in a scripted-loss map whose boss was
/// beaten, with this game's own story move set within `STORY_LEAD` of its own death's start (review of spec 03: test
/// 8's G1 had it set 2.45 s before the event killed the guest, at the host's fall: the host's move, held as build 22).
fn guest_story_check() -> bool {
    if lobby() != Some(LobbyState::Client) || !crate::solo_rules::live_death_move_follows() {
        return false;
    }
    let (map, beaten, story) = death_move_facts();
    let story_at = story_seen(story);
    let began = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).began_in(crate::world_load::seq());
    let own = story && unseamless_core::death_restart::story_came_with_own_death(story_at, began);
    !unseamless_core::death_restart::guest_held(map, beaten, own, true)
}

/// The guest's own story move, once per load: noted (respawn_target's reload at its grace, follow_host's report after
/// the reload, gate_step's late hold skips it) and logged.
fn mark_guest_story(what: &str) {
    let mark = crate::world_load::seq().wrapping_add(1);
    if STORY_MOVE_LOAD.swap(mark, Ordering::Relaxed) != mark {
        log::info!(
            "boss_rules: a guest's death after the boss here was beaten, with its own story move set (grace {}) — {what}",
            respawn_point()
        );
        crate::follow_host::story_move_due();
    }
}

/// Review of spec 03: a guest whose death was held at its first step, and whose own story move is seen within
/// `STORY_LEAD` of that death's start (the respawn point set a frame after 0 HP), is released into its death restart.
/// Asked only in that window (cheap otherwise).
fn guest_story_after_hold() -> bool {
    let began = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).began_in(crate::world_load::seq());
    began.is_some_and(|t| t.elapsed() <= unseamless_core::death_restart::STORY_LEAD) && guest_story_check()
}

/// 2026-12-07b, log only (whatever `death_restart_runs` says): this player's own death began, ran 10 s with no hold and
/// no load (an active player, HP not back above the floor) -> one warn line per death.
fn death_watchdog() {
    let now = Instant::now();
    let held = held();
    let hp = crate::solo_rules::own_hp();
    let recovered = hp.is_some_and(|h| h > unseamless_core::death_restart::HP_FLOOR);
    // Spec 2026-12-07c/05 (decision 8): asked only while this player's own death is watched.
    let watched = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).unheld_since.is_some();
    let others_down = watched && in_session() && !alive_by_copy_or_place();
    let due = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).watchdog(
        crate::world_load::seq(),
        held || hp.is_none(),
        recovered,
        now,
        others_down,
    );
    let Some(since) = due else { return };
    let (decision, rva) = crate::solo_rules::last_go_home();
    log::warn!(
        "boss_rules: death restart stuck — {:.1} s since this player's death began, no load and no hold (lobby {:?}, HP {}, last go-home {decision} at caller rva {rva:#x})",
        since.as_secs_f32(),
        lobby(),
        hp.unwrap_or(0)
    );
}

// ---- 2026-12-08 (docs/plans/2026-12-08/01-guest-death-after-a-boss-kill.md, PORT item 143) ------------------------
//
// The guest death chain's stop byte (decision 1, `death_gate_clear`) and the respawn driver (decision 2,
// `death_restart_driver`). Static analysis of 2.7.2.0 (read-only, research 1): the first step `0x14059FB20` keeps its rcx
// (the death object) and hands it unchanged to each next step through the step functor (`0x140597250` stores it, the
// invoke `0x1405A4140` passes it back as rcx), along both guest chains (`0x1405A76E0` -> `0x1405A7A70` -> `0x1405A7800`
// -> `0x1405A7950` -> `0x1405A7A50` -> `0x1405A9330`; `0x1405A3C90` -> `0x1405A4020` -> `0x1405A3D90` -> `0x1405A3EE0`
// -> `0x1405A3FE0` -> `0x1405A9330`). The three reads of the first chain are landmarks ([`STOP_READ_A_OFFSET`] ..).
// Research 2 found no other reader in the Lua-event region and none reached through the death object, but the owner's
// class could not be named statically, so the clear is research 2's fallback: the death window only (cleared at the
// death start, set back to 1 once that death's go-home ran or this player is up again, in the same load, never by the
// driver's step).

/// The guest chain's stop-byte reads (`mov rax,[reg]; cmp byte [rax+0xC],0`): after the 4042 send (`0x1405A7800`), the
/// next step (`0x1405A7950`) and the jump to the guest step (`0x1405A7A50`). Landmarks: the byte means what decision 1
/// says only while they read so.
const STOP_READ_A_OFFSET: usize = 0x1_405a_7852 - 0x1_4000_0000;
const STOP_READ_A_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x07, 0x80, 0x78, 0x0C, 0x00];
const STOP_READ_B_OFFSET: usize = 0x1_405a_7982 - 0x1_4000_0000;
const STOP_READ_B_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x01, 0x80, 0x78, 0x0C, 0x00];
const STOP_READ_C_OFFSET: usize = 0x1_405a_7a50 - 0x1_4000_0000;
const STOP_READ_C_PROLOGUE: [u8; 7] = [0x48, 0x8B, 0x01, 0x80, 0x78, 0x0C, 0x00];
/// The stop byte: the death object's owner (`[rcx]`) +0xC.
const STOP_BYTE: usize = 0xC;
/// The three reads matched at install.
static STOP_READS_OK: AtomicBool = AtomicBool::new(false);
/// P1 / P3 / P4 / P6 lines a session (each family its own cap).
static GATE_LINES: AtomicU32 = AtomicU32::new(0);
static CHAIN_LINES: AtomicU32 = AtomicU32::new(0);
static DRIVER_LINES: AtomicU32 = AtomicU32::new(0);
static HOLD_CHECK_LINES: AtomicU32 = AtomicU32::new(0);
const SPEC01_LINES_MAX: u32 = 40;
/// The host's "H|" story moves seen (follow_host's `on_moved`), for the driver's trigger.
static HOST_MOVES: AtomicU32 = AtomicU32::new(0);
/// Our own step calls are on (the driver's, or release_early's quiet path: gate_step lets them through).
static DRIVER_CALLING: AtomicBool = AtomicBool::new(false);
/// One of our step calls reached the game's step (gate_step forwarded it) for this player's own death: a later game step
/// for that death is refused. Review of spec 01: kept per death (cleared at each own death's start and end), set only
/// when the step really ran.
static OUR_STEP_RAN: AtomicBool = AtomicBool::new(false);

/// The stop byte as this death's start found it.
struct StopGate {
    load: u32,
    began: Option<Instant>,
    obj: usize,
    owner: usize,
    cleared: bool,
    restored: bool,
}

static STOP_GATE: Mutex<Option<StopGate>> = Mutex::new(None);

/// This player's own death as the driver follows it.
struct DriveState {
    load: u32,
    /// The clock of [`OwnDeathTrace`]: the death's start, moved on while the death is held (a held death's chain only
    /// starts at its release).
    began: Instant,
    trace: OwnDeathTrace,
    /// The counters when the death began: go-homes run, the partner's rests, the host's moves.
    go_home_base: u32,
    rests: (u32, u32),
    host_moves: u32,
    in_session: bool,
    /// Since when no other player reads alive (by copy or place), in a session.
    gone_since: Option<Instant>,
    chain_logged: bool,
    wait_logged: bool,
    exhausted: bool,
}

static DRIVE: Mutex<Option<DriveState>> = Mutex::new(None);

/// A read of `T` at `addr` only when the address is readable (an OS question when the region is not cached: once per
/// death or boss clear).
fn read_checked<T: Copy + Default>(addr: usize) -> Option<T> {
    crate::door_watch::readable_always(addr, std::mem::size_of::<T>()).then(|| peek::<T>(addr))
}

/// The death event's object and its owner, every link checked (`[[0x143D6EED8]+0x18]+0x58`, then `[that]`).
pub(crate) fn death_owner() -> Option<(usize, usize)> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let ev = read_checked::<usize>(base + DEATH_EVENT_OFFSET).filter(|e| *e >= 0x10000)?;
    let inner = read_checked::<usize>(ev + 0x18).filter(|e| *e >= 0x10000)?;
    let obj = inner + 0x58;
    let owner = read_checked::<usize>(obj).filter(|o| *o >= 0x10000)?;
    Some((obj, owner))
}

/// The stop byte of `owner`, checked.
pub(crate) fn stop_byte(owner: usize) -> Option<u8> {
    read_checked::<u8>(owner + STOP_BYTE)
}

/// Install: the three stop-byte reads.
fn check_stop_reads(base: usize) {
    let ok = [
        (STOP_READ_A_OFFSET, &STOP_READ_A_PROLOGUE),
        (STOP_READ_B_OFFSET, &STOP_READ_B_PROLOGUE),
        (STOP_READ_C_OFFSET, &STOP_READ_C_PROLOGUE),
    ]
    .iter()
    .all(|(o, b)| crate::door_watch::code_matches(base + o, *b));
    STOP_READS_OK.store(ok, Ordering::Relaxed);
    if ok {
        log::info!("boss_rules: the guest death chain's three stop-byte reads are where charted (death_gate_clear may act)");
    } else {
        log::warn!("boss_rules: the guest death chain's stop-byte reads differ; the stop byte is only logged (the driver still runs)");
    }
}

/// The host's "H|" story move arrived (follow_host).
pub(crate) fn note_host_moved() {
    HOST_MOVES.fetch_add(1, Ordering::Relaxed);
}

/// Decision 1, at the first call of this player's own death sequence that runs the game's chain (`obj`: the first
/// step's rcx): the stop byte is read through the chain's own object, cleared on a Client with `boss_clear_stays` on, and
/// P1 is written. Inside the game's event poll: `try_lock` only.
fn stop_gate(obj: usize) {
    let load = crate::world_load::seq();
    // A busy lock or no sequence in this load: not decided on this call (the next call of the sequence decides).
    let Some(began) = OWN_DEATH.try_lock().ok().and_then(|d| d.began_in(load)) else { return };
    let began = Some(began);
    let Ok(mut g) = STOP_GATE.try_lock() else { return };
    if g.as_ref().is_some_and(|s| s.load == load && s.began == began) {
        return;
    }
    let owner = read_checked::<usize>(obj).filter(|o| *o >= 0x10000);
    let byte = owner.and_then(stop_byte);
    let client = lobby() == Some(LobbyState::Client);
    let decision = if !crate::solo_rules::live_death_gate_clear() {
        GateClear::Leave("death_gate_clear off")
    } else if !STOP_READS_OK.load(Ordering::Relaxed) {
        GateClear::Leave("the chain's stop-byte reads differ")
    } else {
        unseamless_core::death_restart::gate_clear(client, crate::solo_rules::live_boss_clear_stays(), byte)
    };
    let mut cleared = false;
    if let (GateClear::Clear, Some(o)) = (decision, owner) {
        // SAFETY: the byte at the death object's owner +0xC, read just above through checked reads (live: the chain is
        // about to read it on this thread); the value the vanilla reload would have rebuilt.
        unsafe { ((o + STOP_BYTE) as *mut u8).write_volatile(0) };
        cleared = true;
    }
    *g = Some(StopGate { load, began, obj, owner: owner.unwrap_or(0), cleared, restored: false });
    drop(g);
    if crate::door_watch::take_line(&GATE_LINES, SPEC01_LINES_MAX, "boss_rules: death chain gate lines") {
        let (clear, ago) = match crate::boss_clear::phantom_clear_in(load) {
            Some(t) => ("yes", format!("{:.1}", t.elapsed().as_secs_f32())),
            None => ("no", "-".to_string()),
        };
        let what = match decision {
            GateClear::Clear if cleared => "cleared".to_string(),
            GateClear::Clear => "left (no owner)".to_string(),
            GateClear::Leave(why) => format!("left ({why})"),
        };
        log::info!(
            "boss_rules: death chain gate - object {obj:#x} owner {:#x} byte {} (lobby {:?}, phantom clear this load {clear}, {ago} s after it) - {what}",
            owner.unwrap_or(0),
            byte.map_or_else(|| "unreadable".to_string(), |b| b.to_string()),
            lobby()
        );
    }
}

/// Research 2's fallback: the byte this death cleared is set back to 1 once its window is over (`why`), in its load.
fn stop_gate_restore(why: &str) {
    let Ok(mut g) = STOP_GATE.try_lock() else { return };
    let Some(s) = g.as_mut() else { return };
    if !s.cleared || s.restored {
        return;
    }
    s.restored = true;
    let same_load = s.load == crate::world_load::seq();
    // Review of spec 01: not while loading (the load sequence moves only at the load's end; the owner may be in its
    // teardown): then the byte is left 0, as the reload rebuilds it.
    let active = crate::solo_rules::own_hp().is_some();
    let byte = if same_load && active && read_checked::<usize>(s.obj) == Some(s.owner) { stop_byte(s.owner) } else { None };
    let restore = unseamless_core::death_restart::restore_due(true, same_load, active, true, byte);
    if restore {
        // SAFETY: the same owner's byte this death cleared, re-read just above (same load, same owner, still 0).
        unsafe { ((s.owner + STOP_BYTE) as *mut u8).write_volatile(1) };
    }
    if crate::door_watch::take_line(&DRIVER_LINES, SPEC01_LINES_MAX, "boss_rules: death driver lines") {
        if restore {
            log::info!("boss_rules: stop byte set to 1 ({why}: the death window is over; research 2's fallback)");
        } else {
            log::info!(
                "boss_rules: stop byte left ({why}; load same {}, player there {}, byte {})",
                if same_load { "yes" } else { "no" },
                if active { "yes" } else { "no" },
                byte.map_or_else(|| "unreadable".to_string(), |b| b.to_string())
            );
        }
    }
}

/// The chain's sends (net_trace's 0x0e out, family 0x36; one call per member): kept for this player's own death.
pub(crate) fn note_chain_send(family: u32, id: u32) {
    if family != 0x36 || !unseamless_core::death_restart::CHAIN_IDS.contains(&id) {
        return;
    }
    let Ok(mut g) = DRIVE.try_lock() else { return };
    if let Some(d) = g.as_mut().filter(|d| d.load == crate::world_load::seq()) {
        let at = d.began.elapsed();
        d.trace.note_send(id, at);
    }
}

/// A new own death sequence (the first step's note): the driver's trace starts.
fn drive_begin(load: u32, now: Instant) {
    OUR_STEP_RAN.store(false, Ordering::Relaxed);
    let Ok(mut g) = DRIVE.try_lock() else { return };
    *g = Some(DriveState {
        load,
        began: now,
        trace: OwnDeathTrace::default(),
        go_home_base: crate::solo_rules::go_home_runs().0,
        rests: partner_rests(),
        host_moves: HOST_MOVES.load(Ordering::Relaxed),
        in_session: in_session(),
        gone_since: None,
        chain_logged: false,
        wait_logged: false,
        exhausted: false,
    });
}

/// The death step's entry for this player's own death: its time (the "0x1B" step), and whether this call is refused (a
/// late game step after ours for the same death, decision 2). Review of spec 01: only while this player's own death is
/// on (HP at the floor or below), so a step for another player's death is neither timed nor refused.
fn note_step_and_refuse(step: Step) -> bool {
    let own = crate::solo_rules::own_hp().is_some_and(|h| h <= unseamless_core::death_restart::HP_FLOOR);
    if !own {
        return false;
    }
    let load = crate::world_load::seq();
    if let Ok(mut g) = DRIVE.try_lock()
        && let Some(d) = g.as_mut().filter(|d| d.load == load)
    {
        let at = d.began.elapsed();
        d.trace.step.get_or_insert(at);
    }
    let refuse = crate::solo_rules::live_death_restart_driver()
        && unseamless_core::death_restart::refuse_step(
            OUR_STEP_RAN.load(Ordering::Relaxed),
            DRIVER_CALLING.load(Ordering::Relaxed),
            own,
        );
    if refuse && crate::door_watch::take_line(&DRIVER_LINES, SPEC01_LINES_MAX, "boss_rules: death driver lines") {
        log::info!("boss_rules: a late {step:?} death step after ours - refused (one step per death)");
    }
    refuse
}

/// P3: once per own death, at its go-home, load or driver.
fn chain_line(d: &mut DriveState) {
    if d.chain_logged {
        return;
    }
    d.chain_logged = true;
    if crate::door_watch::take_line(&CHAIN_LINES, SPEC01_LINES_MAX, "boss_rules: own death chain lines") {
        log::info!("boss_rules: own death chain - {}", d.trace.line());
    }
}

/// The step's line word.
fn step_word(step: DStep) -> &'static str {
    match step {
        DStep::GuestStep => "guest",
        DStep::HostStep => "host",
        DStep::StayReload => "stay-in-session reload",
    }
}

/// Per frame: the watchdog's line (build 23) and, with `death_restart_driver` on, the driver (decision 2).
fn death_driver() {
    death_watchdog();
    let now = Instant::now();
    let load = crate::world_load::seq();
    // Review of spec 01: a busy lock is unknown, not held: that frame is skipped with the trace kept (only a known hold
    // restarts the clock).
    let held = held_known();
    let hp = crate::solo_rules::own_hp();
    let Ok(mut g) = DRIVE.lock() else { return };
    let Some(d) = g.as_mut() else { return };
    // A load ends the death (P3); the stop byte is not written in another load.
    if d.load != load {
        d.trace.loaded = true;
        chain_line(d);
        if d.trace.driven.is_some() && crate::door_watch::take_line(&DRIVER_LINES, SPEC01_LINES_MAX, "boss_rules: death driver lines") {
            log::info!("boss_rules: death restart driven - a load came {:.1} s after the death began", d.began.elapsed().as_secs_f32());
        }
        *g = None;
        OUR_STEP_RAN.store(false, Ordering::Relaxed);
        drop(g);
        stop_gate_restore("a load came");
        return;
    }
    let Some(held) = held else { return };
    // A held death's chain only starts at its release: the clock, the sends and the (c) triggers' bases start again
    // there (review of spec 01: the rest or move that released it is not a trigger for the chain it starts).
    if held && d.trace.driven.is_none() {
        d.began = now;
        d.trace = OwnDeathTrace::default();
        d.gone_since = None;
        d.rests = partner_rests();
        d.host_moves = HOST_MOVES.load(Ordering::Relaxed);
        d.in_session = in_session();
        return;
    }
    if held {
        return;
    }
    let at = now.saturating_duration_since(d.began);
    let (runs, rva) = crate::solo_rules::go_home_runs();
    let mut window_over = None;
    if runs != d.go_home_base && d.trace.go_home.is_none() {
        d.trace.go_home = Some((at, rva));
        chain_line(d);
        if let Some((_, t)) = d.trace.driven
            && crate::door_watch::take_line(&DRIVER_LINES, SPEC01_LINES_MAX, "boss_rules: death driver lines")
        {
            log::info!("boss_rules: death restart driven - go-home came in {:.1} s", at.saturating_sub(t).as_secs_f32());
        }
        window_over = Some("its go-home ran");
    }
    // Alive again above the floor: over.
    if hp.is_some_and(|h| h > unseamless_core::death_restart::HP_FLOOR) {
        chain_line(d);
        *g = None;
        OUR_STEP_RAN.store(false, Ordering::Relaxed);
        drop(g);
        stop_gate_restore("this player is alive again");
        return;
    }
    // The event triggers (c).
    let session = in_session();
    // Cross review of build 25: the walker rule only for a death in a boss fight ([`rule_here`]).
    let others_alive = counts_for_hold_here(rule_here(), partner_alive().is_some(), place_says_alive());
    d.gone_since = if session && !others_alive { Some(d.gone_since.unwrap_or(now)) } else { None };
    let trigger = if partner_rests() != d.rests {
        Some(DriveWhy::HostRested)
    } else if HOST_MOVES.load(Ordering::Relaxed) != d.host_moves {
        Some(DriveWhy::HostStoryMove)
    } else if d.in_session && !session {
        Some(DriveWhy::SessionEnded)
    // Spec 04 decision 9: an alive partner out of this fight already reads gone through `counts_for_hold_here` above
    // (its `gone_since` runs), so no separate "out" input here.
    } else if down_or_out_here(rule_here(), d.gone_since.is_some_and(|t| t.elapsed() >= partner_gone_after()), false) {
        Some(DriveWhy::PartnerGone)
    } else {
        None
    };
    let noted = unseamless_core::death_restart::note_trigger(d.trace.noted, trigger, at);
    if noted != d.trace.noted && d.trace.driven.is_none() && !d.trace.finished() {
        d.trace.noted = noted;
        let sent = d.trace.sent_4042();
        let waits = sent.is_none_or(|t| at < t + unseamless_core::death_restart::TRIGGER_AFTER_4042);
        if waits
            && !d.wait_logged
            && let Some((why, t)) = noted
            && crate::door_watch::take_line(&DRIVER_LINES, SPEC01_LINES_MAX, "boss_rules: death driver lines")
        {
            d.wait_logged = true;
            log::info!(
                "boss_rules: driver trigger {} noted at +{:.1} s - waits for the chain (4042 {})",
                why.text(),
                t.as_secs_f32(),
                sent.map_or_else(|| "not yet".to_string(), |s| format!("sent +{:.1}", s.as_secs_f32()))
            );
        }
    }
    if !crate::solo_rules::live_death_restart_driver() || d.exhausted {
        drop(g);
        if let Some(why) = window_over {
            stop_gate_restore(why);
        }
        return;
    }
    let playing = crate::cutscene_watch::playing();
    let quiet = !playing && NO_CUTSCENE_SINCE.lock().ok().and_then(|t| *t).is_some_and(|t| t.elapsed() >= RELEASE_QUIET);
    let loading = hp.is_none();
    let client = lobby() == Some(LobbyState::Client);
    let mut next = None;
    if let Some(why) = unseamless_core::death_restart::driver_due(&d.trace, at, held, quiet, loading, None)
        // At the HP floor (a world owner held at 1 HP) only a chain seen stalling after 4042 is driven.
        .filter(|w| hp.is_some_and(|h| h <= 0) || *w == DriveWhy::StalledAfter4042)
    {
        let step = unseamless_core::death_restart::first_step(client);
        d.trace.driven = Some((why, at));
        next = Some((step, Some(why)));
    } else if unseamless_core::death_restart::fallback_due(&d.trace, at) && !loading {
        match unseamless_core::death_restart::next_fallback(client, &d.trace.tried) {
            Some(step) => next = Some((step, None)),
            None => {
                d.exhausted = true;
                log::error!(
                    "boss_rules: death restart driven - every step tried ({}), no go-home and no load; this player stays dead (the host's rest or a restart ends it)",
                    d.trace.tried.iter().map(|s| s.text()).collect::<Vec<_>>().join(", ")
                );
                return;
            }
        }
    }
    let Some((step, first)) = next else {
        drop(g);
        if let Some(why) = window_over {
            stop_gate_restore(why);
        }
        return;
    };
    d.trace.tried.push(step);
    d.trace.last_try = Some(at);
    if first.is_some() {
        chain_line(d);
    }
    drop(g);
    let byte = death_owner().and_then(|(_, o)| stop_byte(o));
    let byte_text = byte.map_or_else(|| "unreadable".to_string(), |b| b.to_string());
    if let Some(why) = first {
        crate::coop_messages::show("Finishing your respawn...");
        log::info!("boss_rules: death restart driven ({}), stop byte {byte_text}, {} step from here", why.text(), step_word(step));
    } else {
        log::info!("boss_rules: death restart driven - none after 5 s - trying {} (stop byte {byte_text})", step.text());
    }
    // Review of spec 01: the stop byte is not written here (decision 6's "otherwise"); it is set back only once this
    // death's go-home ran, this player is up again or a load came.
    if !run_step_from_here(step) {
        log::warn!("boss_rules: death restart driven - the {} could not be called (the death event or the go-home hook is not there)", step.text());
    }
}

/// Decision 7 (spec 04 decision 9): the `intro_by_walker` rule (switch 193) as spec 01 reads it.
fn walker_rule() -> bool {
    crate::solo_rules::live_intro_by_walker()
}

/// Cross review of build 25: the walker rule as a held death applies it, only to a death in a boss fight (core
/// `wipe::walker_rule_applies`: this player's fight recent). Any other death keeps build 24's answer (another player alive
/// by its copy or place holds), so an open-world death next to a living partner is held and spectates as before.
fn rule_here() -> bool {
    wipe::walker_rule_applies(walker_rule(), fight_recent())
}

/// Decision 7 / spec 04 decision 9 (wired at the build 25 merge): whether another player counts as alive for this
/// player's held death. Rule on: core `wipe::counts_for_hold` (alive AND in this fight: the fresh place message's fight
/// bit and area, else the living copy in the fight's chunk). Rule off: build 24's answer (copy or place).
fn counts_for_hold_here(rule: bool, by_copy: bool, by_place: bool) -> bool {
    if !rule {
        return by_copy || by_place;
    }
    hold_counts(rule, by_copy, by_place, copy_in_fight_chunk(), place_view())
}

/// [`counts_for_hold_here`]'s rule (pure): rule off keeps build 24's `by_copy || by_place` (`hold_by_place` and the
/// fight's recency already in `by_place`); rule on asks core `wipe::counts_for_hold`.
fn hold_counts(rule: bool, by_copy: bool, by_place: bool, chunk: Option<bool>, place: Option<wipe::PlaceView>) -> bool {
    if !rule {
        return by_copy || by_place;
    }
    wipe::counts_for_hold(true, by_copy, chunk, place)
}

/// Decision 7 / spec 04 decision 9: whether the others are seen down or (rule on) alive but out of this fight, so a
/// walker alone in its fight owes the wipe. Rule off: build 24's answer (seen down only).
fn down_or_out_here(rule: bool, seen_down: bool, others_out: bool) -> bool {
    wipe::down_or_out(rule, seen_down, others_out)
}

/// Spec 04 decision 9: another player reads alive (its copy, or a fresh place message saying alive) while it does not
/// count for the hold: alive but out of this fight. Rule off: never.
fn others_out_here(rule: bool, by_copy: bool, counts: bool) -> bool {
    rule && !counts && (by_copy || place_view().is_some_and(|p| p.fresh && p.alive))
}

/// Spec 04 decision 9's view of the place messages: alive, fresh (within `wipe::PLACE_FRESH`), its fight bit, and
/// whether its block is in this fight's area (areas compared by `block >> 24`, as `respawn_target::fresh_place_alive`).
/// Review of the build 25 merge (3+ players): one view per sender, folded by core `wipe::fold_places` (a sender that
/// counts wins, then a living one out of the fight), not the newest message of any sender: a held third player's dead
/// place every second no longer hides a living fighter's. With two players (one sender) the answer is unchanged.
fn place_view() -> Option<wipe::PlaceView> {
    let map = this_fight_map();
    let views = crate::respawn_target::places_now()?;
    wipe::fold_places(views.into_iter().map(|(s, age)| wipe::PlaceView {
        alive: s.alive,
        fresh: age <= wipe::PLACE_FRESH,
        fight: s.fight,
        this_area: s.block != 0 && map.is_some_and(|m| s.block >> 24 == m >> 24),
    }))
}

/// Spec 04 decision 9: whether the first living other player's copy stands in this fight's chunk (core
/// `nearby::same_place` since docs/plans/2026-12-09b/03: one chunk, or a large tile holding it; no distance). `None`: no living copy, its block unreadable, or no fight block.
fn copy_in_fight_chunk() -> Option<bool> {
    let fight = this_fight_map()?;
    let block = partner_copy_block()?;
    Some(unseamless_core::nearby::same_place(block, fight))
}

/// The map block of the first other player's living copy at the normal active status (as [`partner_alive`]), by the one
/// copy-block helper (docs/plans/2026-12-09b/03 decision 3: `current_block_id` is kept for the main player only, so a
/// copy read 0xFFFFFFFF there and the hold check said "copy chunk ?"; a large-tile id counts as the tile it holds).
fn partner_copy_block() -> Option<u32> {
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
            if Some(chr.as_ptr() as usize) == main || status != 4 {
                return None;
            }
            // SAFETY: a remote player at the normal active status.
            let chr = unsafe { chr.as_ref() };
            if remote_alive(chr) { crate::boss_start::copy_block(chr) } else { None }
        })
    })
    .flatten()
}

/// Spec 04's hold-check line, written here (decision 7), once per own death sequence, in spec 04's format:
/// `hold check - partner alive {y|n}, in this fight {y|n} (place {fight|no fight|none} {age} ms, copy chunk
/// {same|other|?}) - {counts|out}`, plus the walker rule.
fn hold_check_line(by_copy: bool, by_place: bool, counts: bool) {
    if crate::door_watch::take_line(&HOLD_CHECK_LINES, SPEC01_LINES_MAX, "boss_rules: hold check lines") {
        let place = place_view();
        let chunk = copy_in_fight_chunk();
        let in_fight = place.filter(|p| p.fresh).map_or(chunk == Some(true), |p| p.fight && p.this_area);
        log::info!(
            "boss_rules: hold check - partner alive {}, in this fight {} (place {} {} ms, copy chunk {}) - {} (copy {}, walker rule {})",
            if by_copy || by_place { "y" } else { "n" },
            if in_fight { "y" } else { "n" },
            match place {
                Some(p) if p.fight => "fight",
                Some(_) => "no fight",
                None => "none",
            },
            place_age_ms(),
            match chunk {
                Some(true) => "same",
                Some(false) => "other",
                None => "?",
            },
            if counts { "counts" } else { "out" },
            if by_copy { "alive" } else { "not alive" },
            match (walker_rule(), fight_recent()) {
                (true, true) => "on",
                (true, false) => "on, no fight: build 24",
                (false, _) => "off",
            }
        );
    }
}

/// The partner's rest counters (host: the guests' rests; guest: the host's world resets).
fn partner_rests() -> (u32, u32) {
    (
        crate::steam::GUEST_RESTS_FROM_GUESTS.load(Ordering::Relaxed),
        crate::steam::world_resets_from_host(),
    )
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    // 2026-12-08 (spec 01): the guest death chain's stop-byte reads (landmarks, no hook).
    check_stop_reads(base);
    // Spec 2026-12-09b/02: the immortality write (landmark, no hook).
    check_immortal_write(base);
    // Spec 2026-12-07c/05: the game's bar-off (called by the load-end guard only; never hooked).
    let bar_off_ok = code_reads(base + BAR_OFF_OFFSET, &BAR_OFF_PROLOGUE);
    BAR_OFF_OK.store(bar_off_ok, Ordering::Relaxed);
    if bar_off_ok {
        log::info!("boss_rules: the bar-off at {:#x} reads as charted (the load-end guard may call it)", base + BAR_OFF_OFFSET);
    } else {
        log::warn!("boss_rules: the bar-off at {:#x} does not read as expected; the load-end guard only logs", base + BAR_OFF_OFFSET);
    }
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
        match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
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
    // 2026-12-08 (spec 01): the step's time for the driver, and a late game step after the driver's is refused.
    if catch_unwind(|| note_step_and_refuse(step)).unwrap_or(false) {
        return 0;
    }
    let hold = catch_unwind(AssertUnwindSafe(|| {
        if death_hold_on()
            || !crate::solo_rules::live_boss_rules()
            || !in_session()
            || !fight_recent()
            || partner_alive().is_none()
            || own_story_move()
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
    // 2026-12-08 (spec 01 review): our own step reached the game's step: a later game step for this death is refused.
    if DRIVER_CALLING.load(Ordering::Relaxed) {
        OUR_STEP_RAN.store(true, Ordering::Relaxed);
    }
    call_step(ori, r.rcx, r.rdx, r.r8) as usize
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(frame));
}

fn frame() {
    let now = Instant::now();
    // Spec 2026-12-09/06: the scripted loss's veto, floor and loop guard.
    loss_tick();
    let playing = crate::cutscene_watch::playing();
    // 2026-12-05b: since when this game's cutscene has been off (the quiet releases' wait, `scripted_loss_ends_fight`).
    if let Ok(mut t) = NO_CUTSCENE_SINCE.lock() {
        *t = cutscene_off_since(*t, playing, now);
    }
    // Spec 2026-12-07c/05: the wipe's life and the load-end guard, before the bars are read (a bar it takes down is
    // not read as a fight this frame).
    wipe_frame(now);
    load_end_guard(now);
    // 2026-12-05 (`fight_needs_boss_here`): a bar counts only while its boss is in this player's area; the filtered
    // test runs (and logs its slots) in a session whatever the switch says.
    let rule = crate::solo_rules::live_fight_needs_boss_here();
    let loss_rule = crate::solo_rules::live_scripted_loss_ends_fight();
    let here = boss_bar_here(playing);
    let bar = if rule { here.counts } else { boss_bar_shown() };
    if bar && let Ok(mut t) = LAST_FIGHT.lock() {
        *t = Some(now);
    }
    // The fight's own bosses: the slots that counted on the last frame any did.
    let bosses = match FIGHT_BOSSES.lock() {
        Ok(mut b) => {
            if here.counts {
                *b = here.counting;
            }
            *b
        }
        Err(_) => [u64::MAX; 3],
    };
    // 2026-12-05b (`scripted_loss_ends_fight`, with `fight_needs_boss_here`): standing outside the area of this fight's
    // scripted-loss boss ends the fight at once.
    let left = here.left.filter(|(handle, _, _)| rule && loss_rule && left_this_fight(*handle, &bosses));
    let alive = crate::solo_rules::player_alive();
    // 2026-12-05b: when this player's HP went to 0 (the hold and spectate lines' timings).
    let mut warm = false;
    if let Ok(mut t) = DEAD_AT.lock() {
        let next = dead_at_step(*t, alive, now);
        warm = cam_warm_due(*t, next);
        *t = next;
    }
    // Review 2026-12-05b: the camera links' OS questions (once per load) on the 0 HP frame, in a session only, so the
    // spectate cut and the probe after it read from `CAM_KNOWN`.
    if warm && in_session() {
        let _ = cam_type();
        let _ = fall_cam_request();
    }
    let mut off = FightOff::Died;
    if let Ok(mut f) = FIGHT_ON.lock() {
        *f = next_fight(*f, now, alive, bar, playing, left.is_some());
        off = off_reason(f.is_some(), alive, left.map(|(_, map, own)| (map, own)));
    }
    log_fight_edge(bar, off, rule, loss_rule);
    // 2026-12-07b: the respawn point at the load's start (the story move's baseline) and, in a scripted-loss map, when
    // the story move was first seen (before early_frame, which reads it).
    if crate::grace_watch::game_man() >= 0x10000 {
        let _ = story_base(respawn_point());
        note_story_seen();
    }
    early_frame();
    camera_guard();
    death_driver();
    absent_fight_notice();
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

/// Whether the camera guard acts: its switch on, this player alive (HP > 0), no death held (early or late) and no
/// release pending.
fn camera_guard_acts(on: bool, alive: Option<bool>, holding: bool, after_idle: bool) -> bool {
    on && alive == Some(true) && !holding && after_idle
}

/// `spectate_camera_guard` (docs/plans/2026-12-05/01): a living player whose game holds no death never keeps the
/// camera override; the door prompt finder (`0x140509040`) and the camera follow that character. A value found there
/// is cleared and logged. The locks are taken with `lock()`: a busy lock must never read as "not held".
fn camera_guard() {
    let on = crate::solo_rules::live_spectate_camera_guard();
    if !on {
        return;
    }
    let alive = crate::solo_rules::player_alive();
    if alive != Some(true) {
        return;
    }
    let Ok(early) = EARLY.lock() else { return };
    let early_held = early.is_some();
    drop(early);
    let Ok(late) = HELD.lock() else { return };
    let late_held = late.is_some();
    drop(late);
    let Ok(after) = AFTER.lock() else { return };
    let idle = *after == After::Idle;
    drop(after);
    if !camera_guard_acts(on, alive, early_held || late_held, idle) {
        return;
    }
    let Some(left) = crate::sdk::with_instance::<WorldChrManDbg, _>(|dbg| dbg.cam_override_chr_ins.map(|p| p.as_ptr() as usize))
        .flatten()
    else {
        return;
    };
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| dbg.cam_override_chr_ins = None);
    reset_camera(false);
    if crate::door_watch::take_line(&CAM_GUARD_LOGS, 20, "boss_rules: camera guard") {
        log::info!("boss_rules: cleared a stale camera override (it followed {left:#x}); this player is alive and not held");
    }
}

/// Whether this player counts as alive for its place and moves (follow_host::live_place, grace_watch::own_spot):
/// HP > 0, no held death and no release pending. Build 19: the held guest's death flag was clear at 0 HP (game code
/// clears it), so it sent its cutscene move as a living one.
pub(crate) fn alive_for_places() -> bool {
    alive_for_places_with(crate::solo_rules::player_alive(), held(), released_from_hold())
}

fn alive_for_places_with(alive: Option<bool>, held: bool, released: bool) -> bool {
    alive == Some(true) && !held && !released
}

/// Whether a held death's map change releases it quietly now: moved long enough, a living player's place there known,
/// not inside that player's fight, and (`rule`) not while this game's own cutscene is busy (test 2: the release fired
/// at cutscene state 0x401). `busy`: build 20 passed "a cutscene plays"; 2026-12-05b passes `!cutscene_over(..)` (with
/// `scripted_loss_ends_fight`: also the first [`RELEASE_QUIET`] after one). `rule`: [`move_waits_for_cutscene`].
fn quiet_move_release(moved_long_enough: bool, place_known: bool, in_fight: bool, rule: bool, busy: bool) -> bool {
    moved_long_enough && place_known && !in_fight && !(rule && busy)
}

/// Whether the map path's quiet release waits for this game's cutscene: build 20 only with `fight_needs_boss_here`
/// (`rule`); 2026-12-05b review: also whenever `scripted_loss_ends_fight` (`wait`) is on, so with either switch layout
/// that switch's promise holds (no release between two chained cutscenes, both paths). Both off: build 20 exactly.
fn move_waits_for_cutscene(rule: bool, wait: bool) -> bool {
    rule || wait
}

/// Whether this game's player is held as a spectator now.
pub fn held() -> bool {
    HELD.try_lock().ok().is_some_and(|h| h.is_some()) || EARLY.try_lock().ok().is_some_and(|h| h.is_some())
}

/// [`held`] with a busy lock told apart (boss_start's host-ready check, where unknown is "not ready"): None when a lock is
/// held elsewhere (the save entry's hook at times) and the other one does not already say held.
pub(crate) fn held_known() -> Option<bool> {
    let held = HELD.try_lock().ok().map(|h| h.is_some());
    let early = EARLY.try_lock().ok().map(|h| h.is_some());
    match (held, early) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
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
/// Also the death debuffs' list of deaths that do not count (features/death_debuffs.rs, `debuff_skip_scripted_loss`).
pub(crate) const SCRIPTED_LOSS_BLOCKS: [u32; 1] = [0x0A01_0000];
/// Each scripted loss's map and the map its story moves the players to (build 21's logs: the host's fight-off "left the
/// scripted loss's map 0xa010000 for 0x12000000"; the dead guest's own block went the same way 25 s after its death).
/// The death debuffs count a death there unless this move follows (build 22 review: the Chapel's revisit through the
/// Four Belfries waygate is the same map, with a real Grafted Scion).
pub(crate) const SCRIPTED_LOSS_MOVES: [(u32, u32); 1] = [(0x0A01_0000, 0x1200_0000)];
/// A held player there waits this long for the host's scripted move (its place) before "every other player is down".
const SCRIPTED_LOSS_WAIT: Duration = Duration::from_secs(60);

fn scripted_loss_here() -> bool {
    own_block().is_some_and(|b| SCRIPTED_LOSS_BLOCKS.contains(&b))
}

/// Whether this player is in a scripted-loss map now (draw_watch's 2004[12] reads only there).
pub(crate) fn scripted_loss_map_now() -> bool {
    scripted_loss_here()
}

/// How long every other player is down before a held death is let go: longer in a scripted loss, where the host's
/// death is the story's and its move to the next map follows (follow_host then respawns this player there quietly).
fn partner_gone_after() -> Duration {
    // Spec 2026-12-09/06: a host held with its floor vetoed waits for no story move (its wipe is a wipe).
    if scripted_loss_here() && !floor_vetoed() { SCRIPTED_LOSS_WAIT } else { PARTNER_GONE }
}

// ---- the Chapel's scripted loss for a host (docs/plans/2026-12-09/06-chapel-loss-for-both.md, PORT item 163) ----------

/// The tick's answer for the next immortality instruction (draw_watch's bank-2004 hook reads it): skip it.
static LOSS_VETO_OK: AtomicBool = AtomicBool::new(false);
/// The load (seq + 1) in which the floor (the host's immortality) was skipped, and in which it was put back (0: none).
static LOSS_VETOED_LOAD: AtomicU32 = AtomicU32::new(0);
static LOSS_RESTORED_LOAD: AtomicU32 = AtomicU32::new(0);
/// A veto was followed by a load with the boss not beaten (the loop guard, this session).
static LOSS_SPENT: AtomicBool = AtomicBool::new(false);
/// A floor-effect apply was seen (its param line is due once a session) and the line was written.
static LOSS_FLOOR_SEEN: AtomicBool = AtomicBool::new(false);
static LOSS_PARAM_LOGGED: AtomicBool = AtomicBool::new(false);
/// The held instruction's last step written (0 none, 1 held, 2 won, 3 wipe), so each step logs once per load.
static LOSS_STEP_LOGGED: AtomicU32 = AtomicU32::new(0);
static LOSS_LINES: AtomicU32 = AtomicU32::new(0);
/// The load (seq + 1) whose held real death was written.
static LOSS_DEATH_LOGGED: AtomicU32 = AtomicU32::new(0);
const LOSS_LINES_MAX: u32 = 40;

/// One scripted-loss line, inside [`LOSS_LINES_MAX`] a session (one cap line after).
fn loss_line() -> bool {
    let n = LOSS_LINES.fetch_add(1, Ordering::Relaxed);
    if n == LOSS_LINES_MAX {
        log::info!("{}", unseamless_core::log_budget::cap_line("scripted_loss lines", LOSS_LINES_MAX, unseamless_core::log_budget::Per::Session));
    }
    n < LOSS_LINES_MAX
}

/// The scripted loss's boss flag in this map (`SCRIPTED_LOSS_STORY`), read.
fn loss_boss_beaten() -> bool {
    own_block()
        .and_then(|b| SCRIPTED_LOSS_STORY.iter().find(|(m, _, _)| *m == b))
        .is_some_and(|&(_, flag, _)| crate::flag_sync::read_flag(flag) == Some(true))
}

/// What the scripted loss's rules read (`full`: with the boss flag, the others and this player's HP; else the cheap
/// fields only, for the death poll).
fn loss_view(full: bool) -> wipe::LossView {
    let load = crate::world_load::seq().wrapping_add(1);
    let mut v = wipe::LossView {
        switch_on: crate::solo_rules::live_scripted_loss_host_dies(),
        host: lobby() == Some(LobbyState::Host),
        loss_map: scripted_loss_here(),
        vetoed: LOSS_VETOED_LOAD.load(Ordering::Relaxed) == load,
        restored: LOSS_RESTORED_LOAD.load(Ordering::Relaxed) == load,
        spent: LOSS_SPENT.load(Ordering::Relaxed),
        ..wipe::LossView::default()
    };
    if full {
        v.boss_beaten = loss_boss_beaten();
        v.others_alive = others_alive();
        v.own_alive = crate::solo_rules::own_hp().is_some_and(|h| h > 0);
    }
    v
}

/// Whether this host's floor is off in this load (vetoed, not put back): its death is a real one.
fn floor_vetoed() -> bool {
    wipe::floor_off(loss_view(false))
}

/// solo_rules' SpEffect hook: an apply of 4290 by the event script (R1's param line is due).
pub(crate) fn note_loss_floor_seen() {
    LOSS_FLOOR_SEEN.store(true, Ordering::Relaxed);
}

/// Spec 2026-12-11/02 revised (`chapel_4290_veto`): whether the immortality skip's conditions hold now (this frame's
/// [`wipe::scripted_loss_veto`]), so solo_rules' SpEffect hook vetoes 4290 too. Read only: the veto's load is marked
/// by the immortality skip alone.
pub(crate) fn loss_veto_ok() -> bool {
    LOSS_VETO_OK.load(Ordering::Relaxed)
}

// docs/plans/2026-12-09b/02-chapel-immortality-skipped.md (PORT item 171). R b (static, read-only): 2004[12]'s setter
// `0x1405E2BD0` takes the instruction's resolved target and the enabled byte; for one character it jumps to
// `0x1405F5EF0`, which sets bit 7 of byte +0x19A of the character's first module (`[[ChrIns+0x190]+0]`, the data
// module; the SDK leaves the byte unnamed) and nothing else. The guard below is that write's bytes; the read line and
// the put-back read and write that bit on this game's player only.

/// `mov rax,[rax+0x190]; shl bl,7; mov rcx,[rax]; and byte [rcx+0x19A],0x7F; or [rcx+0x19A],bl` (the setter's
/// single-character write).
const IMMORTAL_WRITE_OFFSET: usize = 0x1_405f_5f08 - 0x1_4000_0000;
const IMMORTAL_WRITE_PROLOGUE: [u8; 26] = [
    0x48, 0x8B, 0x80, 0x90, 0x01, 0x00, 0x00, 0xC0, 0xE3, 0x07, 0x48, 0x8B, 0x08, 0x80, 0xA1, 0x9A, 0x01, 0x00, 0x00, 0x7F, 0x08, 0x99,
    0x9A, 0x01, 0x00, 0x00,
];
/// The immortality bit's byte in the data module, and the bit.
const IMMORTAL_BYTE: usize = 0x19a;
const IMMORTAL_BIT: u8 = 0x80;
/// The write reads as charted (install): the bit is read and put back.
static IMMORTAL_OK: AtomicBool = AtomicBool::new(false);
/// The last immortality state written in a line (0 none, 1 off, 2 on).
static IMMORTAL_SHOWN: AtomicU32 = AtomicU32::new(0);
/// 2004[12] lines this load: (load seq + 1) << 8 | count.
static IMMORTAL_LINES: AtomicU32 = AtomicU32::new(0);
const IMMORTAL_LINES_PER_LOAD: u32 = 10;
/// The load (seq + 1) whose skip line and whose 10010030 "fired by" line were written.
static IMMORTAL_SKIP_LOGGED: AtomicU32 = AtomicU32::new(0);
static LOSS_FIRED_LOGGED: AtomicU32 = AtomicU32::new(0);
/// Spec 2026-12-11/02: the load (seq + 1) whose floor kill was written, and the lines after it.
static FLOOR_KILL_LOAD: AtomicU32 = AtomicU32::new(0);
static FLOOR_KILL_LINES: AtomicU32 = AtomicU32::new(0);
/// Spec 2026-12-11/02 revised: when this load's first floor-kill write was (net_watch's monotonic ms), and whether it
/// gave up (the load (seq + 1) whose give-up line was written).
static FLOOR_KILL_AT: AtomicU64 = AtomicU64::new(0);
static FLOOR_KILL_GAVE_UP: AtomicU32 = AtomicU32::new(0);
/// Second review (2026-12-12): the load (seq + 1) whose released wipe is waiting, and since when (monotonic ms).
static WIPE_WAIT_LOAD: AtomicU32 = AtomicU32::new(0);
static WIPE_WAIT_AT: AtomicU64 = AtomicU64::new(0);

/// This game's player's data module, the byte holding the immortality bit (None: no active player or the write is
/// not charted).
fn immortal_byte() -> Option<usize> {
    if !IMMORTAL_OK.load(Ordering::Relaxed) {
        return None;
    }
    let chr = crate::sdk::with_active_main_player(|p| p as *mut _ as usize)?;
    let modules = peek::<usize>(chr + 0x190);
    let data = peek::<usize>(modules);
    (data >= 0x10000).then_some(data + IMMORTAL_BYTE)
}

/// Whether this game's player is immortal now (the event's 2004[12]).
fn host_immortal() -> Option<bool> {
    immortal_byte().map(|b| peek::<u8>(b) & IMMORTAL_BIT != 0)
}

/// Decision 4's put-back: the same bit the setter writes, on this game's player (game thread).
fn put_immortality_back() -> bool {
    let Some(b) = immortal_byte() else { return false };
    // SAFETY: the data module of this game's active player (read just above), one byte the event's setter writes.
    unsafe {
        let p = b as *mut u8;
        p.write_volatile(p.read_volatile() | IMMORTAL_BIT);
    }
    true
}

/// Install: the immortality write's guard (no hook).
fn check_immortal_write(base: usize) {
    let ok = code_reads(base + IMMORTAL_WRITE_OFFSET, &IMMORTAL_WRITE_PROLOGUE);
    IMMORTAL_OK.store(ok, Ordering::Relaxed);
    if !ok {
        log::warn!("boss_rules: the immortality write at {:#x} does not read as expected; scripted_loss puts nothing back", base + IMMORTAL_WRITE_OFFSET);
    }
}

/// draw_watch's bank-2004 hook, a 2004[12] (SetCharacterImmortality) about to run in this game (game thread): its line
/// in the Chapel (first [`IMMORTAL_LINES_PER_LOAD`] a load), and whether it is skipped
/// ([`wipe::chapel_immortality_skip`], decision 1): then the caller answers "done" without the game's handler.
pub(crate) fn immortality_instruction(event: u32, entity: u32, enabled: u8) -> bool {
    if !scripted_loss_here() {
        return false;
    }
    let host = lobby() == Some(LobbyState::Host);
    let skip = wipe::chapel_immortality_skip(event, wipe::IMMORTALITY_BANK, wipe::IMMORTALITY_INDEX, (entity, enabled), host, loss_view(true))
        && take_loss_veto();
    let load = crate::world_load::seq().wrapping_add(1);
    if skip && IMMORTAL_SKIP_LOGGED.swap(load, Ordering::Relaxed) != load {
        log::info!(
            "scripted_loss: immortality 2004[12] on the host skipped (event {event}, entity {entity}; partner alive in the fight, boss not beaten)"
        );
    }
    let key = (load & 0xff_ffff) << 8;
    let seen = IMMORTAL_LINES.load(Ordering::Relaxed);
    let count = if seen & !0xff == key { seen & 0xff } else { 0 };
    if count < IMMORTAL_LINES_PER_LOAD {
        IMMORTAL_LINES.store(key | (count + 1), Ordering::Relaxed);
        log::info!(
            "scripted_loss: 2004[12] event {event} entity {entity} {} -> {}",
            if enabled != 0 { "on" } else { "off" },
            if skip { "skipped" } else { "ran" }
        );
    }
    skip
}

/// draw_watch's 2004[12] skip: whether the immortality instruction now is skipped (the tick's answer), and if so,
/// notes it.
pub(crate) fn take_loss_veto() -> bool {
    if !LOSS_VETO_OK.load(Ordering::Relaxed) {
        return false;
    }
    LOSS_VETOED_LOAD.store(crate::world_load::seq().wrapping_add(1), Ordering::Relaxed);
    LOSS_STEP_LOGGED.store(0, Ordering::Relaxed);
    true
}

/// boss_intro's bank-2002 hook, for 10010030's scene instruction on the host: `Some(false)` holds it (answered 0, asked
/// again next frame), `None` runs the game's own handler (decisions 2-3).
pub(crate) fn scripted_loss_step() -> Option<bool> {
    let view = loss_view(true);
    let load = crate::world_load::seq().wrapping_add(1);
    if view.loss_map && LOSS_FIRED_LOGGED.swap(load, Ordering::Relaxed) != load && loss_line() {
        let by = match crate::solo_rules::own_hp() {
            Some(h) if h <= 0 => "dead".to_string(),
            Some(1) => "hp==1".to_string(),
            Some(h) => format!("neither (hp {h})"),
            None => "dead (no active player)".to_string(),
        };
        log::info!("scripted_loss: {} fired by {by}", wipe::LOSS_EVENT);
    }
    // Spec 2026-12-11/02 (`chapel_floor_kill`, revised 2026-12-12): the floor is off, yet the host is held alive (a
    // floor not known): HP 0 is written every frame for up to 2 s while the scene is held; from the frame its death
    // shows, it is held like any boss death. Still alive after 2 s: the game's own scene (build 27), never a soft lock.
    let hp = crate::solo_rules::own_hp();
    let due = wipe::floor_kill_due(crate::solo_rules::live_chapel_floor_kill(), view, hp);
    let now = crate::net_watch::mono_ms();
    let first = FLOOR_KILL_LOAD.swap(load, Ordering::Relaxed) != load;
    if first && due {
        FLOOR_KILL_AT.store(now.max(1), Ordering::Relaxed);
        FLOOR_KILL_LINES.store(0, Ordering::Relaxed);
    }
    let since = (!first).then(|| now.saturating_sub(FLOOR_KILL_AT.load(Ordering::Relaxed)));
    if !due && first {
        // Not due on this load's first ask: the next due frame starts the window.
        FLOOR_KILL_LOAD.store(0, Ordering::Relaxed);
    }
    match wipe::floor_kill_step(due, since) {
        wipe::FloorKill::Off => {}
        wipe::FloorKill::Write => {
            let written = crate::sdk::with_active_main_player(|p| {
                p.superclass_mut().modules.data.hp = 0;
            })
            .is_some();
            if first {
                let immortal = host_immortal().map_or("?", |on| if on { "on" } else { "off" });
                log::info!(
                    "scripted_loss: the host is held alive at {} HP with its floor off (immortality bit {immortal}; partner alive, boss not beaten) - {}",
                    hp.unwrap_or(-1),
                    if written { "its HP written 0 (every frame for up to 2 s): its death is held while the partner fights on" } else { "no active player to write" }
                );
            } else if FLOOR_KILL_LINES.fetch_add(1, Ordering::Relaxed) < 3 {
                log::info!(
                    "scripted_loss: the host is still alive ({} HP, {} ms after the first write) - written 0 again, the scene stays held",
                    hp.unwrap_or(-1),
                    since.unwrap_or(0)
                );
            }
            return Some(false);
        }
        wipe::FloorKill::GiveUp => {
            if FLOOR_KILL_GAVE_UP.swap(load, Ordering::Relaxed) != load {
                log::warn!(
                    "scripted_loss: the host stayed alive ({} HP) for 2 s of HP 0 writes - the game's own scene runs (build 27: both to the graveyard)",
                    hp.unwrap_or(-1)
                );
            }
            return None;
        }
    }
    let step = wipe::scripted_loss_held(view);
    let (code, text, answer) = match step {
        wipe::Hold::Vanilla => return None,
        wipe::Hold::Hold => (1, "held (host held, partner alive)", Some(false)),
        wipe::Hold::Release(wipe::LossEnd::Won) => (2, "released (won): the game's scene for everyone", None),
        wipe::Hold::Release(wipe::LossEnd::Wipe) => {
            // Second review (2026-12-12): a wipe's load comes within seconds; no load after
            // [`wipe::WIPE_WAIT_MAX_MS`] means the host is not really dead, so the game's own scene runs (no soft lock).
            if WIPE_WAIT_LOAD.swap(load, Ordering::Relaxed) != load {
                WIPE_WAIT_AT.store(now.max(1), Ordering::Relaxed);
            }
            if wipe::wipe_still_waits(now.saturating_sub(WIPE_WAIT_AT.load(Ordering::Relaxed))) {
                (3, "released (wipe): waits for the wipe's load, which drops it", Some(false))
            } else {
                (4, "released (wipe), but no load came in 20 s: the game's own scene runs (build 27)", None)
            }
        }
    };
    if LOSS_STEP_LOGGED.swap(code, Ordering::Relaxed) != code && loss_line() {
        log::info!("scripted_loss: {} 2002[12] {text}", wipe::LOSS_EVENT);
    }
    answer
}

/// Per frame: the veto's answer for the next apply, the floor put back when nobody else is alive, the loop guard and
/// R3's line after the load that follows a veto, and R1's param line once.
fn loss_tick() {
    if !in_session() {
        LOSS_SPENT.store(false, Ordering::Relaxed);
    }
    let view = loss_view(true);
    LOSS_VETO_OK.store(wipe::scripted_loss_veto(view), Ordering::Relaxed);
    let load = crate::world_load::seq().wrapping_add(1);
    // Spec 2026-12-09b/02 decision 4: the host's immortality put back (the setter's own bit); without the charted write,
    // no put-back (fallback): the host dies later, 10010030 fires by death, the game's scene to the graveyard.
    if wipe::scripted_loss_restore(view) {
        LOSS_RESTORED_LOAD.store(load, Ordering::Relaxed);
        let back = put_immortality_back();
        if loss_line() {
            if back {
                log::info!("scripted_loss: the host's immortality put back (nobody else alive in the fight): the loss is the game's again");
            } else {
                log::info!("scripted_loss: nobody else alive in the fight; the host's immortality not put back (its write not charted): the loss is the game's again at the host's death");
            }
        }
    }
    if view.loss_map && view.host {
        let shown = match host_immortal() {
            Some(true) => 2,
            Some(false) => 1,
            None => 0,
        };
        if shown != 0 && IMMORTAL_SHOWN.swap(shown, Ordering::Relaxed) != shown && loss_line() {
            log::info!("scripted_loss: host immortality {}", if shown == 2 { "on" } else { "off" });
        }
    }
    let vetoed = LOSS_VETOED_LOAD.load(Ordering::Relaxed);
    if vetoed != 0 && vetoed != load && crate::world_load::active() {
        LOSS_VETOED_LOAD.store(0, Ordering::Relaxed);
        LOSS_STEP_LOGGED.store(0, Ordering::Relaxed);
        let beaten = view.boss_beaten || crate::flag_sync::read_flag(SCRIPTED_LOSS_STORY[0].1) == Some(true);
        let spent = wipe::veto_spent(Some(vetoed), load, beaten);
        if spent {
            LOSS_SPENT.store(true, Ordering::Relaxed);
        }
        if loss_line() {
            let flag = |id: u32| crate::flag_sync::read_flag(id).map_or("?", |v| if v { "on" } else { "off" });
            log::info!(
                "scripted_loss: the load after the veto: map {:#x}, respawn point {}, flags 1020 {} 9021 {} 10010030 {} 10010800 {}{}",
                own_block().unwrap_or(0),
                respawn_point(),
                flag(1020),
                flag(9021),
                flag(wipe::LOSS_EVENT),
                flag(SCRIPTED_LOSS_STORY[0].1),
                if spent { "; the boss is not beaten: the next Chapel fight this session keeps the game's floor (the loop guard)" } else { "" }
            );
        }
    }
    if LOSS_FLOOR_SEEN.load(Ordering::Relaxed) && !LOSS_PARAM_LOGGED.swap(true, Ordering::Relaxed) {
        let row = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            repo.get::<SpEffectParam>(wipe::LOSS_FLOOR_EFFECT as u32).map(|p| {
                format!(
                    "state info {}, change HP rate {}, change HP point {}, condition HP {}, condition HP rate {}, duration {}",
                    p.state_info(),
                    p.change_hp_rate(),
                    p.change_hp_point(),
                    p.condition_hp(),
                    p.condition_hp_rate(),
                    p.effect_endurance()
                )
            })
        })
        .flatten()
        .unwrap_or_else(|| "row not read".to_string());
        log::info!("scripted_loss: floor effect {} param (R1): {row}", wipe::LOSS_FLOOR_EFFECT);
    }
}

/// Two map blocks are the same map: equal, or open-world tiles (areas 60, 61) of the same grid level.
fn same_map(a: u32, b: u32) -> bool {
    let open = |x: u32| matches!(x >> 24, 60 | 61);
    a == b || (open(a) && open(b) && a >> 24 == b >> 24 && a & 0xff == b & 0xff)
}

/// This player's current map block (dead players included).
pub(crate) fn own_block() -> Option<u32> {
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
    // 2026-12-07b: this player's own death is noted before every early return (signal (b), the watchdog, a guest's own
    // story move), with the hold on or off.
    let note = catch_unwind(note_death_start).unwrap_or_default();
    let skip = catch_unwind(AssertUnwindSafe(|| {
        // Spec 2026-12-07c/05: each early exit for this player's own death writes its reason (first 10 a session per
        // reason, one per sequence; the release path and an existing hold are not skips).
        let own_dead = note.own && crate::solo_rules::player_alive() == Some(false);
        if !death_hold_on() {
            let why = if crate::solo_rules::live_death_hold() { Skip::NotArmed } else { Skip::SwitchOff };
            if own_dead {
                skip_line(why);
            }
            if note.own {
                not_held_line(why.text());
            }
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
                drop(after);
                if note.own {
                    not_held_line("the last hold's release still runs (until this player is alive again or a load)");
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
        // 2026-12-07b (`death_move_follows`): a guest's own story move after the boss here was beaten is not held.
        if note.guest_story {
            if own_dead {
                skip_line(Skip::GuestStory);
            }
            not_held_line(Skip::GuestStory.text());
            return false;
        }
        if !in_session() {
            if own_dead {
                skip_line(Skip::NotInSession);
            }
            if note.own {
                not_held_line(Skip::NotInSession.text());
            }
            return false;
        }
        // Spec 2026-12-07c/05 (decision 7, `hold_by_place`): the other player is alive by this game's copy of it, or by
        // its fresh place message in this fight (sweep F6: a copy rebuilt by the host's own load read not alive).
        let by_copy = partner_alive().is_some();
        let by_place = !by_copy && place_says_alive();
        // 2026-12-08 (spec 01 decision 7, spec 04 decision 9): asked through the step 0 rules' call sites.
        // Cross review of build 25: only a death in a boss fight takes the walker rule ([`rule_here`]).
        let counts = counts_for_hold_here(rule_here(), by_copy, by_place);
        if own_dead && note.new_own {
            hold_check_line(by_copy, by_place, counts);
        }
        if !counts {
            if own_dead {
                skip_line(Skip::NoOtherAlive);
                // Decision 1 / 9: no one else alive while this player's fight was on: a wipe. Review (findings 9, 11):
                // only when the others are SEEN down (every other copy at status 4 reads dead, or a fresh place says
                // dead); a missing or rebuilding copy with no fresh place is unknown, not a wipe.
                if crate::solo_rules::live_wipe_reset_first() && fight_recent() {
                    let out = others_out_here(rule_here(), by_copy, counts);
                    let down_seen = down_or_out_here(rule_here(), others_seen_down() || place_says_dead(), out);
                    if wipe::wipe_here(true, true, true, false, down_seen) {
                        drop(early);
                        note_wipe(WipeWhy::AllDownHere, &[], None);
                    } else {
                        no_wipe_line();
                    }
                }
            }
            if note.own {
                not_held_line(Skip::NoOtherAlive.text());
            }
            return false;
        }
        // 2026-12-03 (test 2): the first step also runs on the host when a guest dies. Only this game's own death is
        // held; any other call is the game's, as before the hold existed. 2026-12-07b: this player's own death at an HP
        // floor is left to the game too (its line came from the note); one line per sequence, 5 sequences a session.
        if crate::solo_rules::player_alive() != Some(false) {
            if !note.own && note.other_line && OTHER_STARTS.fetch_add(1, Ordering::Relaxed) < 5 {
                log::info!(
                    "boss_rules: the death sequence started while this player is alive (HP {}, death mark {}; another player's death) — left to the game",
                    crate::solo_rules::own_hp().unwrap_or(0),
                    own_death_mark_text()
                );
            }
            if note.own {
                not_held_line("this player is not at 0 HP (an HP floor: left to the game)");
            }
            return false;
        }
        // The world owner's death in a scripted loss plays the story on (review 2026-12-03, test 2's log: the Grafted
        // Scion's loss cutscene came only after the hold let go): never held. docs/plans/2026-12-08/13 decision 5: its
        // line once per death (build 24 wrote it on 8 frames in a row), with the reason line's budget.
        // Spec 2026-12-09/06 (`scripted_loss_host_dies`): a host whose floor was vetoed dies like the guest: held.
        if lobby() != Some(LobbyState::Client)
            && scripted_loss_here()
            && floor_vetoed()
            && LOSS_DEATH_LOGGED.swap(crate::world_load::seq().wrapping_add(1), Ordering::Relaxed) != crate::world_load::seq().wrapping_add(1)
            && loss_line()
        {
            log::info!("scripted_loss: the host's real death in the scripted loss (floor 4290 vetoed) - held like any boss death while a partner fights on");
        }
        if lobby() != Some(LobbyState::Client) && scripted_loss_here() && !floor_vetoed() {
            if skip_line(Skip::ScriptedLoss) {
                log::info!("boss_rules: died in a scripted loss (map {:#x}) — the game's own story runs, not held", own_block().unwrap_or(0));
            }
            not_held_line(Skip::ScriptedLoss.text());
            return false;
        }
        crate::follow_host::trip_done();
        // Review of spec 13: this sequence was held, so its later first-step calls after a normal release write no
        // "own death not held" line.
        not_held_mark();
        // 2026-12-05b: this runs inside the game's event poll; a busy lock reads as "unknown", never waits.
        let dead_at = DEAD_AT.try_lock().ok().and_then(|t| *t);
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
            state_logged_at: None,
            state_logs: 0,
            debounce_logged: false,
            dead_at,
            spectate_began: None,
            cam_probe_done: false,
            wait_logged: false,
        });
        log::info!(
            "boss_rules: died with another player alive — holding the death sequence (no YOU DIED){} — {}",
            if fight_recent() { " in a boss fight" } else { "" },
            mark_text(dead_at.map(|t| t.elapsed()))
        );
        if by_place && crate::door_watch::take_line(&PLACE_LINES, SPEC05_LINES_MAX, "boss_rules: holds by place") {
            log::info!("boss_rules: held by the other player's place (copy {}, place alive {} ms ago)", other_copy().text(), place_age_ms());
        }
        true
    }))
    .unwrap_or(false);
    if skip {
        return 0;
    }
    // 2026-12-08 (spec 01 decision 1): this player's own death runs the game's chain now: its stop byte first.
    if note.own {
        let obj = r.rcx as usize;
        let _ = catch_unwind(|| stop_gate(obj));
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
    // Spec 2026-12-07c/05 (decision 7, `hold_by_place`): a fresh place message saying alive keeps the hold too; the
    // missing time starts only when neither the copy nor the place says alive (off: the copy alone, build 23).
    let by_place = partner.is_none() && place_says_alive();
    early.partner_missing_since = wipe::missing_since(early.partner_missing_since, partner.is_some() || by_place, Instant::now());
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
    // Review of spec 03: this guest's own story move seen right after the hold began (owner decision 6).
    let own_story = guest_story_after_hold();
    let mut all_gone = false;
    let normal = if own_story {
        Some("this guest's own story move (its death after the boss here was beaten)")
    } else if BOSS_DEFEATS.load(Ordering::Relaxed) != early.defeats {
        Some("the boss was defeated")
    } else if partner_rests() != early.rests {
        Some("a living player rested at a grace")
    } else if early.partner_missing_since.is_some_and(|t| t.elapsed() >= partner_gone_after()) {
        all_gone = true;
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
        // Spec 2026-12-07c/05 (decision 1 / 9): a held death let go because every other player is down, in a fight: a wipe.
        if all_gone && crate::solo_rules::live_wipe_reset_first() && wipe::wipe_here(in_session(), fight_recent(), true, false, true) {
            note_wipe(WipeWhy::HeldReleased, &[], None);
        }
        release_early(early, why, false, None);
        if own_story {
            mark_guest_story("released from the hold: it moves on by itself");
        }
        return;
    }
    // 2026-12-05b (`scripted_loss_ends_fight`): both quiet releases wait until this game's cutscene has been off
    // RELEASE_QUIET (the scripted loss's two cutscenes have a 40-70 ms gap), the map path whatever
    // `fight_needs_boss_here` says (move_waits_for_cutscene); off: build 20's `!playing`.
    let playing = crate::cutscene_watch::playing();
    let quiet_for = NO_CUTSCENE_SINCE.lock().ok().and_then(|t| *t).map(|t| t.elapsed());
    let wait = crate::solo_rules::live_scripted_loss_ends_fight();
    let over = cutscene_over(playing, quiet_for, wait);
    let arrived = trip == crate::follow_host::TripState::Arrived;
    if arrived && over {
        let early = guard.take().expect("checked above");
        drop(guard);
        crate::follow_host::trip_done();
        release_early(early, "a living player travelled or was moved on", true, None);
        return;
    }
    if arrived && !playing {
        note_debounce(early);
    }
    // 2026-12-03 (test 2): a guest's quiet release reloads at the host's place, so it waits until a living player's place
    // in the new block has arrived (respawn_target); meanwhile it stays held and spectating.
    let place_known = lobby() != Some(LobbyState::Client)
        || !crate::solo_rules::live_reload_at_host()
        || block.is_some_and(crate::respawn_target::spot_in_block);
    // Inside the living player's boss fight (a phase change's cutscene), host or guest: still spectating (review
    // 2026-12-03: the host had no such guard).
    let in_fight = crate::respawn_target::living_in_fight();
    // The held-state line (docs/plans/2026-12-05/01): every 5 s, at most 60 per hold.
    if early.state_logs < HELD_LINES_MAX && early.state_logged_at.is_none_or(|t| t.elapsed() >= HELD_LINE_EVERY) {
        early.state_logged_at = Some(Instant::now());
        early.state_logs += 1;
        let yes = |b: bool| if b { "yes" } else { "no" };
        log::info!(
            "boss_rules: held {:.0} s — own block {:#x} -> {:#x} (moved {}), a living player's place here {}, that player in a fight {}, trip {:?}, cutscene {}",
            early.since.elapsed().as_secs_f32(),
            early.block.unwrap_or(0),
            block.unwrap_or(0),
            yes(moved),
            yes(block.is_some_and(crate::respawn_target::spot_in_block)),
            yes(in_fight),
            trip,
            cutscene_text(playing, quiet_for)
        );
    }
    if early.moved_since.is_some_and(|t| t.elapsed() >= MOVED_FOR) && (!place_known || in_fight) && !early.waiting_logged {
        early.waiting_logged = true;
        if in_fight {
            log::info!("boss_rules: this player's map changed while held, inside the living player's boss fight (a phase change) — still spectating");
        } else {
            log::info!("boss_rules: this player's map changed while held — waiting for the host's place there before the quiet respawn");
        }
    }
    let moved_long_enough = early.moved_since.is_some_and(|t| t.elapsed() >= MOVED_FOR);
    let rule = move_waits_for_cutscene(crate::solo_rules::live_fight_needs_boss_here(), wait);
    if quiet_move_release(moved_long_enough, place_known, in_fight, rule, !over) {
        let from = early.block;
        let early = guard.take().expect("checked above");
        drop(guard);
        release_early(early, "the host's world moved on (this player's map changed)", true, from.zip(block));
        return;
    }
    if quiet_move_release(moved_long_enough, place_known, in_fight, rule, playing) {
        note_debounce(early);
    }
    // 2026-12-05b (`spectate_at_death_end`): spectating begins on the first frame after the game's death mark (the
    // hold), still after every release check above; off: build 20's 4 s. The camera probe runs either way.
    if spectate_due(early.since.elapsed(), crate::solo_rules::live_spectate_at_death_end()) {
        spectate_early(early, partner, by_place);
    }
    cam_probe(early);
}

/// A quiet release would have fired but for [`RELEASE_QUIET`]: logged once per hold.
fn note_debounce(early: &mut Early) {
    if !early.debounce_logged {
        early.debounce_logged = true;
        log::info!("boss_rules: a quiet release waits for this game's cutscene to stay off 1 s");
    }
}

/// The camera of a held death. Spec 2026-12-07c/05 (decision 7): the living copy; when there is none and the place
/// says alive (`by_place`), the death camera stays (one line naming the copy it would have followed) until a copy reads
/// alive. Review (finding 10): the spec's "follow the copy at status 4 although it reads dead" is not built: that copy
/// is the one the game replaces when the other player re-enters after its reload, and nothing charted shows that the
/// game clears the camera override (WorldChrManDbg +0xB8, read every frame by the camera and the button player
/// `0x140509040`) before it frees a remote PlayerIns; build 23 only ever pointed it at a living copy.
fn spectate_early(early: &mut Early, partner: Option<usize>, by_place: bool) {
    let on = crate::solo_rules::live_boss_spectate();
    let copy = if partner.is_none() && by_place { other_copy() } else { CopyState::None };
    let at_four = match copy {
        CopyState::Alive(a) | CopyState::Dead(a) => Some(a),
        CopyState::None | CopyState::Stale => None,
    };
    let cam = wipe::camera(partner.is_some(), at_four.is_some(), by_place);
    let aim = if cam == Cam::Copy { partner } else { None };
    let target = if on { aim } else { None };
    if on && by_place && cam != Cam::Copy && !early.wait_logged {
        early.wait_logged = true;
        if crate::door_watch::take_line(&PLACE_LINES, SPEC05_LINES_MAX, "boss_rules: holds by place") {
            let would = match (cam, at_four) {
                (Cam::CopyByPlace, Some(a)) => format!("its copy {a:#x} reads {}, not followed until it reads alive", copy.text()),
                _ => format!("no copy here, copy {}", copy.text()),
            };
            log::info!(
                "boss_rules: spectate waits for the partner's living copy (place alive {} ms ago; {would}) - death camera kept",
                place_age_ms()
            );
        }
    }
    if target == early.cam_target {
        return;
    }
    early.cam_target = target;
    let _ = crate::sdk::with_instance_mut::<WorldChrManDbg, _>(|dbg| {
        dbg.cam_override_chr_ins = target.and_then(|a| std::ptr::NonNull::new(a as *mut eldenring::cs::ChrIns));
    });
    if target.is_some() && !early.spectating {
        early.spectating = true;
        early.spectate_began = Some(Instant::now());
        // The camera's type before the reset leaves the death camera (2026-12-05b timing line).
        let cam = cam_type();
        reset_camera(true);
        log::info!(
            "boss_rules: spectating the partner ({})",
            spectate_text(early.dead_at.map(|t| t.elapsed()), early.since.elapsed(), cam)
        );
    }
}

/// ChrCam's camera type now (`[[0x143D6D018]+0x1ECF0]+0x7C`), when readable (no WorldChrMan or ChrCam, or the link
/// cache busy: `None`). Review 2026-12-05b: the links go through [`CAM_KNOWN`], so each pointer is asked of the OS once
/// per load, not once a second.
fn cam_type() -> Option<u32> {
    let base = BASE.load(Ordering::Relaxed);
    let wcm = peek::<usize>(base + WORLD_CHR_MAN_OFFSET);
    let mut known = CAM_KNOWN.try_lock().ok()?;
    cam_type_known(&mut known, crate::world_load::seq(), wcm, peek::<usize>, peek::<u32>, &mut crate::door_watch::readable)
}

/// [`cam_type`]'s reads through `known` (link 0 WorldChrMan's ChrCam field, link 1 ChrCam's type): pure apart from
/// `read_ptr`, `read_type` and `ask`, which is asked only about a pointer not yet answered in `load`.
fn cam_type_known(
    known: &mut crate::door_watch::Known<3>,
    load: u32,
    wcm: usize,
    read_ptr: impl Fn(usize) -> usize,
    read_type: impl Fn(usize) -> u32,
    ask: &mut dyn FnMut(usize, usize) -> bool,
) -> Option<u32> {
    if !known.check(CAM_LINK_WCM, wcm, 8, load, |w, len| ask(w.wrapping_add(CHR_CAM), len)) {
        return None;
    }
    let cam = read_ptr(wcm + CHR_CAM);
    known.check(CAM_LINK_CAM, cam, 4, load, |c, len| ask(c.wrapping_add(CAM_TYPE), len)).then(|| read_type(cam + CAM_TYPE))
}

/// This game's player's fall-death camera request (ChrIns+0x1C8 bit 2), when readable (through [`CAM_KNOWN`]).
fn fall_cam_request() -> Option<u8> {
    let chr = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| wcm.main_player.as_ref().map(|p| p.as_ptr() as usize)).flatten()?;
    let mut known = CAM_KNOWN.try_lock().ok()?;
    known
        .check(CAM_LINK_PLAYER, chr, 1, crate::world_load::seq(), |c, len| crate::door_watch::readable(c.wrapping_add(FALL_CAM_REQUEST), len))
        .then(|| (peek::<u8>(chr + FALL_CAM_REQUEST) >> 2) & 1)
}

/// 2026-12-05b probe (written whatever `spectate_at_death_end` says): for [`CAM_PROBE_FOR`] after spectating began,
/// once per hold, the first frame ChrCam reads the death camera (type 7) with the camera override set: the fall camera
/// request then, the override, the time since spectating began; or one line that it stayed out of type 7.
fn cam_probe(early: &mut Early) {
    if early.cam_probe_done {
        return;
    }
    let Some(began) = early.spectate_began else { return };
    if !crate::door_watch::cap_open(&CAM_PROBE_LOGS, CAM_PROBE_LINES) {
        early.cam_probe_done = true;
        return;
    }
    let over = crate::sdk::with_instance::<WorldChrManDbg, _>(|dbg| dbg.cam_override_chr_ins.map(|p| p.as_ptr() as usize))
        .flatten();
    let since = began.elapsed();
    match cam_probe_step(since, cam_type(), over.is_some()) {
        CamProbe::Watch => {}
        CamProbe::Seen => {
            early.cam_probe_done = true;
            if crate::door_watch::take_line(&CAM_PROBE_LOGS, CAM_PROBE_LINES, "boss_rules: camera probe") {
                let bit = fall_cam_request().map_or_else(|| "unknown".to_string(), |b| b.to_string());
                log::info!(
                    "boss_rules: the camera went to type 7 {} ms after spectating began (fall camera request {bit}, override {:#x})",
                    since.as_millis(),
                    over.unwrap_or(0)
                );
            }
        }
        CamProbe::Never => {
            early.cam_probe_done = true;
            if crate::door_watch::take_line(&CAM_PROBE_LOGS, CAM_PROBE_LINES, "boss_rules: camera probe") {
                log::info!("boss_rules: the camera stayed out of type 7 for 2 s after spectating began");
            }
        }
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
    // Review 2026-12-05b: one camera line per held death, also when the release comes inside the probe's 2 s.
    if let Some(line) = cam_probe_release_text(early.spectate_began.map(|t| t.elapsed()), early.cam_probe_done)
        && crate::door_watch::take_line(&CAM_PROBE_LOGS, CAM_PROBE_LINES, "boss_rules: camera probe")
    {
        log::info!("{line}");
    }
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
    let (from, to) = moved.unwrap_or_default();
    if death_event().is_none() {
        log::warn!("boss_rules: {why}, but the death event is not readable — the normal death runs instead");
        if let Ok(mut after) = AFTER.lock() {
            *after = After::Normal { load, since: Instant::now(), ran: false };
        }
        return;
    }
    let step = unseamless_core::death_restart::first_step(lobby() == Some(LobbyState::Client));
    log::info!(
        "boss_rules: {why} (block {from:#x} -> {to:#x}) — quiet respawn, no YOU DIED ({} step from here; held {held_for:.0} s)",
        step_word(step)
    );
    let _ = run_step_from_here(step);
}

/// The death's next step called from here (release_early's quiet path, factored out for the death driver; 2026-12-08
/// spec 01): the first step stays skipped until this player is alive or a load ran (`After::Quiet`), then the guest step
/// (r8 = 0), the host step, or solo_rules' stay-in-session reload. Returns whether it was called (the death event
/// readable).
fn run_step_from_here(step: DStep) -> bool {
    let Some((this, proxy)) = death_event() else { return false };
    let load = crate::world_load::seq();
    if let Ok(mut after) = AFTER.lock() {
        *after = After::Quiet { load };
    }
    let base = BASE.load(Ordering::Relaxed);
    // The hooked step's own entry: our hook (death_hold on) forwards it to the original. A guest's step takes r8b = 0
    // from its thunk (0x1405A7A59); the host's step does not read r8.
    // Our own call: gate_step lets it through (and marks that ours ran for this death).
    let offset = match step {
        DStep::GuestStep => GUEST_STEP_OFFSET,
        DStep::HostStep => HOST_STEP_OFFSET,
        DStep::StayReload => return crate::solo_rules::stay_reload_from_here(proxy),
    };
    DRIVER_CALLING.store(true, Ordering::Relaxed);
    let _ = call_step(base + offset, this as u64, proxy as u64, 0);
    DRIVER_CALLING.store(false, Ordering::Relaxed);
    true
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
        if amount == 0 || !crate::solo_rules::live_net_watch() || !in_session() {
            return;
        }
        // docs/plans/2026-12-06/13-session-side-fixes.md item 5: this game's kill runes, for net_watch's unshared kill line.
        if amount > 0 && RET_KILL.contains(&ret) {
            crate::net_watch::note_kill_runes();
        }
        let logged = RUNE_LOGS.load(Ordering::Relaxed);
        let (print, count) = rune_log_step(amount, logged);
        if !print || RUNE_LOGS.compare_exchange(logged, count, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return;
        }
        let spectating = (RET_KILL.contains(&ret) || RET_BOSS.contains(&ret)) && amount > 0 && held();
        log::info!(
            "runes: +{amount} (rate {}) from {cause} (rva {ret:#x}){}",
            r.r8 as u8 != 0,
            if spectating { " — while spectating: the death's rune drop takes them into the lost runes" } else { "" }
        );
        if count == RUNE_LOG_MAX {
            log::info!("runes: the rune log reached its {RUNE_LOG_MAX} lines; later rune gains are not logged");
        }
    }));
    // SAFETY: `ori` is ilhook's trampoline of the (PlayerIns, amount, apply_rate) add.
    let f: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9) as usize
}

/// One rune add against the log's budget (pure): (print it, the printed count after it). An amount of 0 is neither
/// printed nor counted; the budget's last line is printed (the caller adds the cap line); after it nothing.
fn rune_log_step(amount: i32, logged: u32) -> (bool, u32) {
    if amount == 0 || logged >= RUNE_LOG_MAX {
        return (false, logged);
    }
    (true, logged + 1)
}

// ---- docs/plans/2026-12-07c/05-boss-wipe-and-grace.md (live switches `wipe_reset_first`, `hold_by_place`) ----

/// Progress kind 51: the host's "death reset pending" notice (`id` = the fight's first block, `who` = its blocks in hex,
/// no name). Sent from solo_rules' go-home only after a wipe the host saw (decision 9); a living guest ignores it. A
/// build 23 peer logs it as an unknown kind and ignores it.
pub(crate) const KIND_DEATH_RESET: u8 = 51;

/// The guests whose absent-fight wipe this host confirmed (cleared once their place says alive again).
static ABSENT_SENT: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// Cross review of build 25: the boss defeat count [`absent_fight_notice`] last saw and when it changed (`None`: the count
/// was 0 when first seen, no defeat yet).
static ABSENT_DEFEAT: Mutex<Option<(u32, Option<Instant>)>> = Mutex::new(None);
/// Cross review of build 25: the "not confirmed, a kill" line was written for the latest defeat (one line per defeat,
/// within the notice lines' budget).
static ABSENT_KILL_LOGGED: AtomicBool = AtomicBool::new(false);

/// Spec 2026-12-08/04 decision 9 (`intro_by_walker`, with `wipe_reset_first`): on the host, a guest whose fresh place says
/// dead in a fight this host is not in (its fight off, or another area's), with nobody else's fresh place alive in that
/// fight, owes that fight's wipe: the host sends the kind 51 notice (that fight's block) once per guest death, so the
/// guest's `guest_acts` gate opens.
fn absent_fight_notice() {
    // Cross review of build 25: a guest dead after (or held through) a boss kill still says "dead, fight" for its fight's
    // tail; the host's own fight mark can end first. No notice within `wipe::ABSENT_AFTER_DEFEAT` of a defeat seen here
    // (tracked every frame, before the rule's checks; the count first seen is the baseline, not a defeat).
    let defeats = BOSS_DEFEATS.load(Ordering::Relaxed);
    let since_defeat = ABSENT_DEFEAT.try_lock().ok().and_then(|mut d| {
        match *d {
            None => *d = Some((defeats, None)),
            Some((n, _)) if n != defeats => {
                *d = Some((defeats, Some(Instant::now())));
                ABSENT_KILL_LOGGED.store(false, Ordering::Relaxed);
            }
            Some(_) => {}
        }
        d.and_then(|(_, at)| at).map(|at| at.elapsed())
    });
    if !crate::solo_rules::live_intro_by_walker() || !crate::solo_rules::live_wipe_reset_first() || lobby() != Some(LobbyState::Host) {
        return;
    }
    let Some(roster) = crate::combat_caps::roster_now() else { return };
    let places: Vec<(u64, crate::respawn_target::Spot)> = roster
        .iter()
        .filter_map(|id| crate::respawn_target::spot_from(*id).filter(|(_, at)| at.elapsed() <= wipe::PLACE_FRESH).map(|(s, _)| (*id, s)))
        .collect();
    let own = own_block();
    let fight = fight_on();
    let Ok(mut sent) = ABSENT_SENT.try_lock() else { return };
    sent.retain(|id| places.iter().any(|(p, s)| p == id && !s.alive));
    for (id, spot) in &places {
        let dead_in_fight = !spot.alive && spot.fight;
        let in_that = |block: u32| unseamless_core::boss_intro::loaded_with(block, spot.block);
        let host_in = fight && own.is_some_and(in_that);
        let other_in = places.iter().any(|(p, s)| p != id && s.alive && s.fight && in_that(s.block));
        if other_in || !wipe::host_confirms_absent_fight(true, in_session(), host_in, dead_in_fight) || sent.contains(id) {
            continue;
        }
        if wipe::defeat_holds_notice(since_defeat) {
            if !ABSENT_KILL_LOGGED.swap(true, Ordering::Relaxed)
                && crate::door_watch::take_line(&NOTICE_LINES, SPEC05_LINES_MAX, "boss_rules: notice lines")
            {
                log::info!(
                    "boss_rules: absent-fight wipe not confirmed for {} (block {:#x}) - a boss was defeated {:.1} s ago: a kill, not a wipe",
                    unseamless_core::diagnostics::peer_tag(*id),
                    spot.block,
                    since_defeat.unwrap_or_default().as_secs_f32()
                );
            }
            continue;
        }
        sent.push(*id);
        crate::progress::report(KIND_DEATH_RESET, spot.block, unseamless_core::boss_intro::absent_text(&wipe::blocks_text(&[spot.block]), *id));
        log::info!(
            "boss_rules: absent-fight wipe confirmed for {} (host not in the fight of block {:#x}) - notice sent",
            unseamless_core::diagnostics::peer_tag(*id),
            spot.block
        );
    }
}
/// The game's bar-off `0x1405ED570(slot)` (EMEVD 2003[11] DisplayBossHealthBar with "disabled": `0x14056D9B1`, its only
/// caller): empties CSFeMan's slot (+0x5BF0 + slot * 0x20, through `0x14076EFF0`, slots 0-2 bounds-checked) and, with no
/// bar left (`0x1405F0FE0`) and the player alive, calls the manager `[0x143D74F28]`'s `+0x10` with `0x140A31AF0(_, 0,
/// 0)` and tail-jumps `0x140257C90`. It hands a null CSFeMan or a null manager to the game's error routine, so both are
/// read first. No send, no session change, no load (static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md item 130).
const BAR_OFF_OFFSET: usize = 0x1_405e_d570 - 0x1_4000_0000;
const BAR_OFF_PROLOGUE: [u8; 8] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xD9];
/// The manager the bar-off calls when no bar is left (`[0x143D74F28]`, its `+0x10`).
const BAR_OFF_MANAGER_OFFSET: usize = 0x1_43d7_4f28 - 0x1_4000_0000;
/// The bar-off reads as charted (install).
static BAR_OFF_OK: AtomicBool = AtomicBool::new(false);
/// A wipe this game owes (guest) or saw (host), until the first load end after it + `OWED_AFTER_LOAD`, or the session's
/// end.
static WIPE_OWED: Mutex<Option<WipeOwed>> = Mutex::new(None);
/// The load-end guard (a guest in a session, `wipe_reset_first`): armed `GUARD_ARMED` at each own load end.
static GUARD: Mutex<Option<Guard>> = Mutex::new(None);
/// The last load the guard and the wipe's load-end check saw.
static GUARD_LOAD: AtomicU32 = AtomicU32::new(0);
/// Lines of this spec (wipe owed, notices, the guard, holds by place), each family capped per session (review, finding
/// 7: the counts start again at each session's start, [`new_session_lines`]).
static WIPE_LINES: AtomicU32 = AtomicU32::new(0);
static NOTICE_LINES: AtomicU32 = AtomicU32::new(0);
static GUARD_LINES: AtomicU32 = AtomicU32::new(0);
static PLACE_LINES: AtomicU32 = AtomicU32::new(0);
const SPEC05_LINES_MAX: u32 = 40;
/// The hold's skip-reason lines (first [`SKIP_LINES_MAX`] a session per reason, one per own-death sequence).
static SKIP_LINES: Mutex<ReasonLines> = Mutex::new(ReasonLines::new());
const SKIP_LINES_MAX: u32 = 10;
/// docs/plans/2026-12-08/13 decision 6: the "own death not held" line, one per own-death sequence (whatever the exit),
/// at most [`NOT_HELD_MAX`] a session.
static NOT_HELD: Mutex<NotHeldLines> = Mutex::new(NotHeldLines { sequence: None, count: 0 });
const NOT_HELD_MAX: u32 = 10;
/// The guard takes a bar down at most this often per arm.
const GUARD_ACTS_MAX: u32 = 3;
/// In a session on the last frame (the per-session line counts start again at its start).
static SPEC05_SESSION: AtomicBool = AtomicBool::new(false);
/// The load (`seq + 1`) whose "no wipe noted" line was written (once per load).
static NO_WIPE_LOAD: AtomicU32 = AtomicU32::new(0);
/// The last own load end (its number and when), for a host's notice that comes just after a guest's death restart.
static LOAD_END_AT: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
/// Review (findings 9, 11): the host's notice counts for a guest whose own death restart's load ended this recently
/// (the host's notice is sent at its own go-home, which can follow the guest's reload when the host died first).
const NOTICE_AFTER_RESTART: Duration = Duration::from_secs(10);

/// A wipe owed (decision 1) or, on the host, seen here (decision 9).
#[derive(Clone, Debug)]
pub(crate) struct WipeOwed {
    /// The fight's map blocks (its bar slots' bosses, else this player's block).
    pub blocks: Vec<u32>,
    /// The fight's bosses (bar slot handles).
    pub bosses: Vec<u64>,
    pub why: WipeWhy,
    /// Review (findings 9, 11): the host's notice (kind 51) confirmed it. A guest acts (its reset, the load-end check,
    /// the guard, a followed reset's whole block) only on a confirmed wipe ([`wipe::guest_acts`]).
    pub confirmed: bool,
    /// When it was set, in which load, and when the first load end after it came.
    pub at: Instant,
    load: u32,
    load_end: Option<Instant>,
    /// The load-end check of the reset ran (once per wipe).
    checked: bool,
}

/// The load-end guard of one load.
struct Guard {
    load: u32,
    at: Instant,
    /// Each slot's handle when last seen (a new non-empty handle is a fill).
    seen: [u64; 3],
    acts: u32,
    /// Fills without a wipe owed, for their 5 s follow-up line: (slot, when, handle).
    follow: Vec<(usize, Instant, u64)>,
    /// Review (findings 9, 11): fills seen with no confirmed wipe, judged again by their own fill time if the host's
    /// notice confirms the wipe while the guard is armed (the notice can come after this guest's load end): (slot,
    /// handle, when it filled).
    unconfirmed: Vec<(usize, u64, Instant)>,
}

/// Why the first step did not hold this player's own death (the reason lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skip {
    SwitchOff,
    NotArmed,
    GuestStory,
    NotInSession,
    NoOtherAlive,
    ScriptedLoss,
}

impl Skip {
    const COUNT: usize = 6;

    fn text(self) -> &'static str {
        match self {
            Skip::SwitchOff => "switch off",
            Skip::NotArmed => "not armed: the death sequence's first step is not hooked",
            Skip::GuestStory => "a guest's own story move",
            Skip::NotInSession => "not in a session",
            Skip::NoOtherAlive => "no other player alive",
            Skip::ScriptedLoss => "scripted-loss map",
        }
    }
}

/// The reason lines' budget (pure): one line per reason per own-death sequence (the game polls the first step every
/// frame while dead), at most [`SKIP_LINES_MAX`] a session per reason.
struct ReasonLines {
    sequence: [Option<Instant>; Skip::COUNT],
    counts: [u32; Skip::COUNT],
}

impl ReasonLines {
    const fn new() -> Self {
        ReasonLines { sequence: [None; Skip::COUNT], counts: [0; Skip::COUNT] }
    }

    /// Whether `why`'s line is written for the sequence that began at `sequence`.
    fn take(&mut self, why: Skip, sequence: Instant) -> bool {
        let i = why as usize;
        if self.sequence[i] == Some(sequence) || self.counts[i] >= SKIP_LINES_MAX {
            return false;
        }
        self.sequence[i] = Some(sequence);
        self.counts[i] += 1;
        true
    }
}

/// This game's copy of the other player (the first other entry of the player set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyState {
    None,
    /// At entry status 4, alive ([`remote_alive`]).
    Alive(usize),
    /// At entry status 4, reading dead (death flag or HP 0).
    Dead(usize),
    /// Present at another status (being rebuilt).
    Stale,
}

impl CopyState {
    fn text(self) -> &'static str {
        match self {
            CopyState::None => "none",
            CopyState::Alive(_) => "alive",
            CopyState::Dead(_) => "dead",
            CopyState::Stale => "stale",
        }
    }
}

/// [`CopyState`] now: the first alive copy at status 4, else the first copy at status 4, else stale if any other
/// player's character is in the set.
fn other_copy() -> CopyState {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut state = CopyState::None;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main {
                continue;
            }
            if status != 4 {
                if state == CopyState::None {
                    state = CopyState::Stale;
                }
                continue;
            }
            // SAFETY: a remote player at the normal active status.
            if remote_alive(unsafe { chr.as_ref() }) {
                return CopyState::Alive(addr);
            }
            if !matches!(state, CopyState::Dead(_)) {
                state = CopyState::Dead(addr);
            }
        }
        state
    })
    .unwrap_or(CopyState::None)
}

/// The map a held death's place test compares with: this fight's bosses' blocks while a fight is recent, else this
/// player's own block (decision 7: "in this fight's map").
fn this_fight_map() -> Option<u32> {
    if fight_recent() {
        let bosses = FIGHT_BOSSES.lock().map(|b| *b).unwrap_or([u64::MAX; 3]);
        if let Some(&b) = wipe::fight_blocks(&bosses, None).first() {
            return Some(b);
        }
    }
    own_block()
}

/// Review (findings 9, 11): every other player's copy in this game is present at entry status 4 and reads dead (at
/// least one). A copy missing or at another status (being rebuilt) is unknown, not down.
fn others_seen_down() -> bool {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        let mut dead = 0;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            if Some(chr.as_ptr() as usize) == main {
                continue;
            }
            // SAFETY: a remote player at the normal active status.
            if status != 4 || remote_alive(unsafe { chr.as_ref() }) {
                return false;
            }
            dead += 1;
        }
        dead > 0
    })
    .unwrap_or(false)
}

/// Review (findings 9, 11): the other player's fresh place message (2 s, this fight's area) says dead.
fn place_says_dead() -> bool {
    fight_recent()
        && this_fight_map().and_then(|m| crate::respawn_target::fresh_place_alive(wipe::PLACE_FRESH, m)) == Some(false)
}

/// Once per load: this player's death in a fight found no one alive, but nobody was seen down.
fn no_wipe_line() {
    let mark = crate::world_load::seq().wrapping_add(1);
    if NO_WIPE_LOAD.swap(mark, Ordering::Relaxed) == mark {
        return;
    }
    if crate::door_watch::take_line(&WIPE_LINES, SPEC05_LINES_MAX, "boss_rules: wipe lines") {
        log::info!(
            "boss_rules: no wipe noted - no other player reads alive, but none is seen down (copy {}, place message {}): unknown, not a wipe",
            other_copy().text(),
            place_text()
        );
    }
}

/// Review (finding 7): this spec's line counts are per session; they start again when a session begins.
fn new_session_lines() {
    for c in [&WIPE_LINES, &NOTICE_LINES, &GUARD_LINES, &PLACE_LINES] {
        c.store(0, Ordering::Relaxed);
    }
    if let Ok(mut l) = SKIP_LINES.lock() {
        *l = ReasonLines::new();
    }
    if let Ok(mut l) = NOT_HELD.lock() {
        *l = NotHeldLines { sequence: None, count: 0 };
    }
    crate::flag_sync::wipe_lines_new_session();
}

/// Whether the other player's fresh place message says alive in this fight (decision 7; `hold_by_place` on, a fight
/// recent).
fn place_says_alive() -> bool {
    if !crate::solo_rules::live_hold_by_place() || !fight_recent() {
        return false;
    }
    let place = this_fight_map()
        .and_then(|m| crate::respawn_target::fresh_place_alive(wipe::PLACE_FRESH, m))
        .map(|alive| (alive, Duration::ZERO, true));
    wipe::other_alive(false, true, place)
}

/// Decision 7: another player is alive by this game's copy of it, or by its fresh place message.
fn alive_by_copy_or_place() -> bool {
    let copy = partner_alive().is_some();
    wipe::other_alive(copy, false, None) || place_says_alive()
}

/// The place message's part of the lines: "{age} ms ago says alive|dead" or "none".
fn place_text() -> String {
    match crate::respawn_target::newest_place() {
        Some((s, age)) => format!("{} ms ago says {}", age.as_millis(), if s.alive { "alive" } else { "dead" }),
        None => "none".to_string(),
    }
}

/// The age of the newest place message, in ms, for the lines.
fn place_age_ms() -> u128 {
    crate::respawn_target::newest_place().map_or(0, |(_, age)| age.as_millis())
}

/// One skip-reason line (only for this player's own death; first 10 a session per reason, one per sequence). Returns
/// whether it was written (docs/plans/2026-12-08/13: the scripted-loss line follows it, once per death).
fn skip_line(why: Skip) -> bool {
    let Some(began) = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).began_in(crate::world_load::seq()) else {
        return false;
    };
    let due = SKIP_LINES.lock().map(|mut l| l.take(why, began)).unwrap_or(false);
    if due {
        log::info!("boss_rules: hold skipped ({}; copy {}, place message {})", why.text(), other_copy().text(), place_text());
    }
    due
}

/// docs/plans/2026-12-08/13 decision 6: the "own death not held" lines' budget (pure): one line per own-death sequence,
/// whatever exit the first step took first, at most [`NOT_HELD_MAX`] a session.
struct NotHeldLines {
    sequence: Option<Instant>,
    count: u32,
}

impl NotHeldLines {
    fn take(&mut self, sequence: Instant) -> bool {
        if self.sequence == Some(sequence) || self.count >= NOT_HELD_MAX {
            return false;
        }
        self.sequence = Some(sequence);
        self.count += 1;
        true
    }

    /// Review of spec 13: a held sequence is marked as seen (no line, no budget), so the game's next first-step call
    /// for the same death after a normal release (AFTER Normal) is not a false "not held" line.
    fn mark(&mut self, sequence: Instant) {
        self.sequence = Some(sequence);
    }
}

/// The line's text (pure): `own death not held - {why} ({guest|host} alive {y|n}, fight {y|n}; first step {s} s after
/// 0 HP)`. `guest`: this game hosts (the other player is the guest); `after_zero`: since this player's HP read 0.
fn not_held_text(why: &str, guest: bool, other_alive: bool, fight: bool, after_zero: Option<Duration>) -> String {
    let yn = |b: bool| if b { "y" } else { "n" };
    let zero = match after_zero {
        Some(d) => format!("first step {:.2} s after 0 HP", d.as_secs_f32()),
        None => "0 HP time unknown".to_string(),
    };
    format!(
        "boss_rules: own death not held - {why} ({} alive {}, fight {}; {zero})",
        if guest { "guest" } else { "host" },
        yn(other_alive),
        yn(fight)
    )
}

/// Decision 6: why this player's own death was not held, one line per sequence at the first step's exit (the host's
/// death at 08:26:08 with the guest alive wrote nothing in build 24). Never waits on a busy lock (the event poll).
fn not_held_line(why: &str) {
    let Some(began) = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).began_in(crate::world_load::seq()) else {
        return;
    };
    let due = NOT_HELD.try_lock().map(|mut l| l.take(began)).unwrap_or(false);
    if !due {
        return;
    }
    let other_alive = partner_alive().is_some() || place_says_alive();
    let after_zero = DEAD_AT.try_lock().ok().and_then(|t| *t).map(|t| t.elapsed());
    log::info!("{}", not_held_text(why, lobby() != Some(LobbyState::Client), other_alive, fight_recent(), after_zero));
}

/// Review of spec 13: the hold path marks this own-death sequence ([`NotHeldLines::mark`]). Never waits on a busy lock.
fn not_held_mark() {
    let Some(began) = OWN_DEATH.lock().unwrap_or_else(PoisonError::into_inner).began_in(crate::world_load::seq()) else {
        return;
    };
    if let Ok(mut l) = NOT_HELD.try_lock() {
        l.mark(began);
    }
}

/// Sets (or widens) the wipe this game owes or saw (decision 1 / 9) and writes its line once per load. `after_load`: the
/// host's notice taken just after this guest's death restart load ended (at that moment): the wipe belongs to the load
/// before, whose load end that was.
fn note_wipe(why: WipeWhy, extra: &[u32], after_load: Option<Instant>) {
    let bosses: Vec<u64> =
        FIGHT_BOSSES.lock().map(|b| b.iter().copied().filter(|h| *h as u32 != u32::MAX).collect()).unwrap_or_default();
    let mut blocks = wipe::fight_blocks(&bosses, own_block());
    for b in extra {
        if *b != 0 && *b != u32::MAX && !blocks.contains(b) {
            blocks.push(*b);
        }
    }
    let now = Instant::now();
    let (load, load_end) = match after_load {
        Some(t) => (crate::world_load::seq().wrapping_sub(1), Some(t)),
        None => (crate::world_load::seq(), None),
    };
    let confirmed = why == WipeWhy::HostNotice;
    let mut owed = WIPE_OWED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(o) = owed.as_mut().filter(|o| o.load == load && (after_load.is_some() || o.load_end.is_none())) {
        for b in blocks {
            if !o.blocks.contains(&b) {
                o.blocks.push(b);
            }
        }
        let newly = confirmed && !o.confirmed;
        o.confirmed |= confirmed;
        drop(owed);
        if newly && crate::door_watch::take_line(&WIPE_LINES, SPEC05_LINES_MAX, "boss_rules: wipe lines") {
            log::info!("boss_rules: wipe owed - confirmed by the host's notice");
        }
        return;
    }
    let line = blocks_line(&blocks);
    let boss_line = bosses.iter().map(|h| format!("{h:#x}")).collect::<Vec<_>>().join(", ");
    *owed = Some(WipeOwed { blocks, bosses, why, confirmed, at: now, load, load_end, checked: false });
    drop(owed);
    if crate::door_watch::take_line(&WIPE_LINES, SPEC05_LINES_MAX, "boss_rules: wipe lines") {
        let guest = lobby() == Some(LobbyState::Client);
        log::info!(
            "boss_rules: wipe owed - blocks [{line}] bosses [{boss_line}] ({}){}",
            why.text(),
            if guest && !confirmed { "; acted on only once the host's notice confirms it" } else { "" }
        );
    }
}

/// `0xa000000, 0x3c2a2400` (for the lines).
fn blocks_line(blocks: &[u32]) -> String {
    blocks.iter().map(|b| format!("{b:#x}")).collect::<Vec<_>>().join(", ")
}

/// The wipe this guest owes (or the host saw), if any.
pub(crate) fn wipe_owed() -> Option<WipeOwed> {
    WIPE_OWED.lock().ok().and_then(|o| o.clone())
}

/// The wipe a guest acts on (review, findings 9 and 11): owed and confirmed by the host's notice.
pub(crate) fn wipe_to_act_on() -> Option<WipeOwed> {
    wipe_owed().filter(|o| wipe::guest_acts(o.confirmed))
}

/// Whether this game saw a wipe itself (its own death found no one alive in a fight, or its hold was let go because
/// every other player is down or gone): solo_rules' go-home sends the notice on the host then.
pub(crate) fn wiped_here() -> bool {
    WIPE_OWED.lock().ok().is_some_and(|o| o.as_ref().is_some_and(|o| o.why.seen_here()))
}

/// The blocks a followed world reset clears whole (decision 4): only a confirmed wipe's, while it is owed. Review
/// (findings 1, 12): not the last fight's bosses' blocks (`FIGHT_BOSSES` is never cleared), so a rest or a field death
/// long after a fight keeps build 23's newest-56 rule with every cleared flag asked about.
pub(crate) fn reset_fight_blocks() -> Vec<u32> {
    wipe_to_act_on().map(|o| o.blocks).unwrap_or_default()
}

/// From flag_sync's progress dispatch: the host's "death reset pending" (kind 51, decision 9).
pub(crate) fn on_death_reset_pending(who: &str) {
    let _ = catch_unwind(AssertUnwindSafe(|| death_reset_pending(who)));
}

fn death_reset_pending(who: &str) {
    if lobby() != Some(LobbyState::Client) {
        return;
    }
    let say = |text: String| {
        if crate::door_watch::take_line(&NOTICE_LINES, SPEC05_LINES_MAX, "boss_rules: death reset notices") {
            log::info!("{text}");
        }
    };
    if !crate::solo_rules::live_wipe_reset_first() {
        say("boss_rules: death reset pending received - ignored (wipe_reset_first is off)".to_string());
        return;
    }
    // Spec 2026-12-08/04 review fix: an absent-fight notice names its one target (a broadcast; any other dead or held
    // player must not take it as its own fight's wipe).
    let Some((who, target)) = unseamless_core::boss_intro::split_absent(who) else {
        say("boss_rules: death reset pending received - ignored (its target does not read)".to_string());
        return;
    };
    if !unseamless_core::boss_intro::notice_names_me(target, crate::steam::self_steam_id()) {
        say("boss_rules: death reset pending received - ignored (an absent-fight notice for another player)".to_string());
        return;
    }
    let Some(blocks) = wipe::parse_blocks(who) else {
        say("boss_rules: death reset pending received - ignored (its blocks do not read)".to_string());
        return;
    };
    let dead = crate::solo_rules::player_alive() == Some(false);
    let this_held = held();
    let restart = own_death_restart() || released_from_hold();
    // Review (findings 9, 11): a guest whose own death restart's load ended moments ago is still in that wipe (the host
    // died first and its go-home came after the guest's reload).
    let after_load = if dead || this_held || restart { None } else { restart_load_ended() };
    if !wipe::owe_on_notice(dead, this_held, restart || after_load.is_some()) {
        say("boss_rules: death reset pending received - ignored (this player is alive)".to_string());
        return;
    }
    let what = if dead {
        "dead".to_string()
    } else if this_held {
        "held".to_string()
    } else if let Some(t) = after_load {
        format!("restarted: its death restart's load ended {} ms ago", t.elapsed().as_millis())
    } else {
        "restarting".to_string()
    };
    say(format!("boss_rules: death reset pending received - wipe owed (this player {what}; blocks [{}])", blocks_line(&blocks)));
    note_wipe(WipeWhy::HostNotice, &blocks, after_load);
}

/// When this guest's own death restart's load ended, if that was the last load and within [`NOTICE_AFTER_RESTART`].
fn restart_load_ended() -> Option<Instant> {
    if crate::solo_rules::last_load_kind() != crate::leave_watch::Arm::DeathLoad {
        return None;
    }
    let load = crate::world_load::seq();
    LOAD_END_AT
        .lock()
        .ok()
        .and_then(|l| *l)
        .filter(|(l, t)| *l == load && t.elapsed() <= NOTICE_AFTER_RESTART)
        .map(|(_, t)| t)
}

/// Per frame, first: the wipe's life (dropped at the session's end or `OWED_AFTER_LOAD` after the first load end after
/// it), and at each own load end the wipe's reset check (flag_sync) and the guard's arm.
fn wipe_frame(now: Instant) {
    let load = crate::world_load::seq();
    let session = in_session();
    if session && !SPEC05_SESSION.swap(true, Ordering::Relaxed) {
        new_session_lines();
    } else if !session {
        SPEC05_SESSION.store(false, Ordering::Relaxed);
    }
    let new_load = GUARD_LOAD.swap(load, Ordering::Relaxed) != load;
    let mut check: Option<(Vec<u32>, Instant)> = None;
    if let Ok(mut owed) = WIPE_OWED.lock() {
        let drop_it = match owed.as_mut() {
            None => false,
            Some(_) if !session => true,
            Some(o) => {
                if o.load != load && o.load_end.is_none() {
                    o.load_end = Some(now);
                }
                // Review (findings 9, 11): the load-end check only for a wipe the host's notice confirmed; a notice that
                // comes after the load end confirms it later, and the check runs then.
                if o.load != load && !o.checked && wipe::guest_acts(o.confirmed) {
                    o.checked = true;
                    check = Some((o.blocks.clone(), o.at));
                }
                o.load_end.is_some_and(|t| now.saturating_duration_since(t) >= wipe::OWED_AFTER_LOAD)
            }
        };
        if drop_it {
            *owed = None;
        }
    }
    let guest = lobby() == Some(LobbyState::Client);
    let on = crate::solo_rules::live_wipe_reset_first();
    if let Some((blocks, at)) = check
        && guest
        && on
    {
        crate::flag_sync::wipe_load_end(&blocks, at);
    }
    if !new_load {
        return;
    }
    if let Ok(mut l) = LOAD_END_AT.lock() {
        *l = Some((load, now));
    }
    if let Ok(mut g) = GUARD.lock() {
        *g = (guest && session && on)
            .then(|| Guard { load, at: now, seen: [u64::MAX; 3], acts: 0, follow: Vec::new(), unconfirmed: Vec::new() });
    }
}

/// The load-end guard (decision 3), every frame before the bars are read: a slot that fills while armed is logged;
/// with a wipe owed the fight ends and the game's bar-off takes the bar down; without one the host's place is logged
/// now and 5 s later, nothing written.
fn load_end_guard(now: Instant) {
    let Ok(mut guard) = GUARD.lock() else { return };
    let Some(g) = guard.as_mut() else { return };
    let since = now.saturating_duration_since(g.at);
    let armed = wipe::guard_armed(since);
    if !armed && g.follow.is_empty() {
        *guard = None;
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let fe = peek::<usize>(base + FE_MAN_OFFSET);
    let handles: [u64; 3] = if fe >= 0x10000 {
        [0, 1, 2].map(|slot| peek::<u64>(fe + BOSS_BARS + slot * 0x20 + 8))
    } else {
        [u64::MAX; 3]
    };
    // The follow-ups (log only).
    let mut due = Vec::new();
    g.follow.retain(|&(slot, at, handle)| {
        let ready = now.saturating_duration_since(at) >= wipe::GUARD_FOLLOW_UP;
        if ready {
            due.push((slot, handle));
        }
        !ready
    });
    for (slot, handle) in due {
        if crate::door_watch::take_line(&GUARD_LINES, SPEC05_LINES_MAX, "boss_rules: load-end guard lines") {
            log::info!(
                "boss_rules: bar slot {slot} (boss {handle:#x}) 5 s later: host place {}; slot now {} - left as is",
                host_place_text(),
                if handles[slot] as u32 == u32::MAX { "empty" } else { "filled" }
            );
        }
    }
    if !armed {
        return;
    }
    let load = g.load;
    let owed_record = wipe_to_act_on();
    // (slot, handle, when it filled, judged again after a late confirmation)
    let mut fills: Vec<(usize, u64, Instant, bool)> = Vec::new();
    for (slot, &handle) in handles.iter().enumerate() {
        let filled = handle as u32 != u32::MAX;
        if !filled || g.seen[slot] == handle {
            g.seen[slot] = handle;
            continue;
        }
        g.seen[slot] = handle;
        fills.push((slot, handle, now, false));
    }
    if owed_record.is_some() {
        for (slot, handle, at) in std::mem::take(&mut g.unconfirmed) {
            if handles[slot] == handle {
                fills.push((slot, handle, at, true));
            }
        }
    }
    for (slot, handle, fill_at, late) in fills {
        // Review (findings 8, 9, 11): only a wipe the host's notice confirmed, only its own fight's bar, only the
        // stale refill that comes with the load's first event scripts (judged by the fill's own time), and never
        // while the host's place (sent since this load ended) says it fights: a real retry keeps its bar.
        let owed = owed_record.is_some();
        let since = fill_at.saturating_duration_since(g.at);
        let started = crate::draw_watch::events_started(load).map(|t| fill_at.saturating_duration_since(t));
        let events = match started {
            Some(d) => format!("{} ms after events started", d.as_millis()),
            None => "events not started as far as draw_watch saw".to_string(),
        };
        let block = (handle >> 32) as u32;
        let its_fight = owed_record.as_ref().is_some_and(|o| o.bosses.contains(&handle) || o.blocks.contains(&block));
        let stale = wipe::stale_refill_window(since, started);
        // Review of spec 13: any sender's place (a held third player's dead place every second must not hide the host's).
        let host_fighting =
            crate::respawn_target::any_place(|s, age| s.alive && s.fight && age < now.saturating_duration_since(g.at));
        let acts = wipe::guard_acts(true, owed, armed, its_fight, stale, host_fighting);
        let again = if late {
            format!(" (judged again: the host's notice confirmed the wipe {} ms after it filled)", now.saturating_duration_since(fill_at).as_millis())
        } else {
            String::new()
        };
        if crate::door_watch::take_line(&GUARD_LINES, SPEC05_LINES_MAX, "boss_rules: load-end guard lines") {
            let verdict = if acts {
                "takes it down".to_string()
            } else if !owed {
                format!("no confirmed wipe{}", if wipe_owed().is_some() { " (one owed, not confirmed by the host)" } else { "" })
            } else if !its_fight {
                "leaves it (another fight's bar)".to_string()
            } else if !stale {
                "leaves it (past the stale refill's window: a real attempt)".to_string()
            } else {
                "leaves it (the host's place says it fights)".to_string()
            };
            log::info!(
                "boss_rules: bar slot {slot} filled {} ms after load end ({events}): boss {handle:#x} block {block:#x}; wipe owed {owed}{}; host place {}; guard {verdict}{again}",
                since.as_millis(),
                match &owed_record {
                    Some(o) if o.bosses.contains(&handle) => " (its boss)",
                    Some(o) if o.blocks.contains(&block) => " (its block)",
                    Some(_) => " (another boss)",
                    None => "",
                },
                host_place_text()
            );
        }
        if acts {
            if g.acts >= GUARD_ACTS_MAX {
                continue;
            }
            g.acts += 1;
            end_stale_fight(slot);
        } else if !late {
            if !owed {
                g.unconfirmed.push((slot, handle, fill_at));
            }
            g.follow.push((slot, now, handle));
        }
    }
}

/// The host's place for the guard's lines: "alive {a} fight {f} ({age} ms ago)" or "none".
fn host_place_text() -> String {
    match crate::respawn_target::newest_place() {
        Some((s, age)) => format!("alive {} fight {} ({} ms ago)", s.alive, s.fight, age.as_millis()),
        None => "none".to_string(),
    }
}

/// A stale bar after a wipe: the bar comes down through the game's own bar-off and this game's fight ends (its place
/// goes out on the next tick). Review (finding 5): when the bar-off is not available nothing is written (the bar would
/// turn the fight back on the next frame): one line only.
fn end_stale_fight(slot: usize) {
    if let Err(why) = bar_off_ready() {
        if crate::door_watch::take_line(&GUARD_LINES, SPEC05_LINES_MAX, "boss_rules: load-end guard lines") {
            log::info!("boss_rules: stale bar after a wipe - bar-off not available ({why}); nothing written, the bar stays");
        }
        return;
    }
    bar_off(slot);
    if let Ok(mut f) = FIGHT_ON.lock() {
        *f = None;
    }
    if let Ok(mut t) = LAST_FIGHT.lock() {
        *t = None;
    }
    if FIGHT_WAS.swap(false, Ordering::Relaxed) {
        crate::respawn_target::send_soon();
    }
    if crate::door_watch::take_line(&GUARD_LINES, SPEC05_LINES_MAX, "boss_rules: load-end guard lines") {
        log::info!("boss_rules: stale bar after a wipe - fight ended, bar taken down by the game's bar-off (slot {slot})");
    }
}

/// Whether the game's bar-off may be called now (its code as charted, both globals it would report as null present,
/// no load running).
fn bar_off_ready() -> Result<(), &'static str> {
    if !BAR_OFF_OK.load(Ordering::Relaxed) {
        return Err("its code does not read as charted");
    }
    let base = BASE.load(Ordering::Relaxed);
    if peek::<usize>(base + FE_MAN_OFFSET) < 0x10000 {
        return Err("no CSFeMan");
    }
    let manager = peek::<usize>(base + BAR_OFF_MANAGER_OFFSET);
    if manager < 0x10000 || peek::<usize>(manager + 0x10) < 0x10000 {
        return Err("no sound manager");
    }
    if crate::join_speed::loading() || crate::join_speed::in_load() {
        return Err("a load runs");
    }
    Ok(())
}

/// The game's bar-off for `slot` (see [`BAR_OFF_PROLOGUE`]), on the game thread, outside a load; only after
/// [`bar_off_ready`] said yes on the same frame.
fn bar_off(slot: usize) {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: a byte-checked entry taking one i32 (the slot, 0-2, which it bounds-checks itself), called on the game
    // thread (the per-frame tick) as the event handler calls it, with both globals it would report as null read first.
    let f: extern "win64" fn(i32) = unsafe { std::mem::transmute(base + BAR_OFF_OFFSET) };
    f(slot as i32);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-07c/05: the first step is polled every frame while dead; each reason writes one line per own
    /// death sequence, at most 10 a session per reason, and reasons do not share a budget.
    #[test]
    fn one_reason_line_per_reason() {
        let mut lines = ReasonLines::new();
        let t0 = Instant::now();
        let first = (0..60).filter(|_| lines.take(Skip::NoOtherAlive, t0)).count();
        assert_eq!(first, 1, "one line for the sequence's many calls");
        assert!(lines.take(Skip::NotInSession, t0), "another reason has its own line");
        assert!(lines.take(Skip::NoOtherAlive, t0 + Duration::from_secs(5)), "a new sequence");
        for i in 3..=SKIP_LINES_MAX {
            assert!(lines.take(Skip::NoOtherAlive, t0 + Duration::from_secs(5 * u64::from(i))));
        }
        assert!(!lines.take(Skip::NoOtherAlive, t0 + Duration::from_secs(500)), "10 a session");
        assert!(lines.take(Skip::ScriptedLoss, t0 + Duration::from_secs(500)));
        let texts: Vec<&str> = [Skip::SwitchOff, Skip::NotArmed, Skip::GuestStory, Skip::NotInSession, Skip::NoOtherAlive, Skip::ScriptedLoss]
            .iter()
            .map(|s| s.text())
            .collect();
        assert_eq!(texts.len(), Skip::COUNT);
        assert!(texts.iter().all(|t| !t.is_empty()));
    }

    /// docs/plans/2026-12-08/13 decision 6: one "own death not held" line per sequence whatever the exit, 10 a session;
    /// the line names the other player's role, its life, the fight and the first step's delay after 0 HP.
    #[test]
    fn an_unheld_own_death_names_why_once() {
        let mut l = NotHeldLines { sequence: None, count: 0 };
        let t0 = Instant::now();
        assert_eq!((0..60).filter(|_| l.take(t0)).count(), 1);
        for i in 1..NOT_HELD_MAX {
            assert!(l.take(t0 + Duration::from_secs(u64::from(i))));
        }
        assert!(!l.take(t0 + Duration::from_secs(600)), "10 a session");
        let text = not_held_text(Skip::NoOtherAlive.text(), true, false, true, Some(Duration::from_millis(6_000)));
        assert_eq!(text, "boss_rules: own death not held - no other player alive (guest alive n, fight y; first step 6.00 s after 0 HP)");
        let text = not_held_text("x", false, true, false, None);
        assert!(text.contains("(host alive y, fight n; 0 HP time unknown)"));
    }

    /// Review of spec 13: a held death's sequence is marked, so the first step's call after its normal release writes no
    /// "not held" line and spends no budget; the next death's sequence still gets its line.
    #[test]
    fn a_held_death_released_normally_is_not_named_unheld() {
        let mut l = NotHeldLines { sequence: None, count: 0 };
        let t0 = Instant::now();
        l.mark(t0);
        assert!(!l.take(t0), "the same sequence after the release");
        assert_eq!(l.count, 0);
        assert!(l.take(t0 + Duration::from_secs(30)));
        assert_eq!(l.count, 1);
    }

    /// docs/plans/2026-12-07b/03: the game polls the first step every frame while dead; 5 calls within 2 s are one
    /// sequence (one line), a call after a longer gap or in another load is a new one.
    #[test]
    fn one_own_death_line_per_sequence() {
        let mut d = OwnDeath::new();
        let t0 = Instant::now();
        let lines = (0..5u64).filter(|i| d.own_call(3, t0 + Duration::from_millis(17 * i))).count();
        assert_eq!(lines, 1);
        assert!(!d.own_call(3, t0 + Duration::from_millis(1900)));
        assert!(d.own_call(3, t0 + Duration::from_millis(1900) + Duration::from_millis(2001)));
        assert!(d.own_call(4, t0 + Duration::from_secs(5)));
        // Another player's calls count their own sequences.
        assert!(d.other_call(t0));
        assert!(!d.other_call(t0 + Duration::from_millis(500)));
        assert!(d.other_call(t0 + Duration::from_secs(3)));
    }

    #[test]
    fn the_mark_clears_at_the_next_load() {
        let mut d = OwnDeath::new();
        let t0 = Instant::now();
        assert!(!d.pending(3, t0));
        d.own_call(3, t0);
        assert!(d.pending(3, t0 + Duration::from_secs(5)));
        assert!(!d.pending(4, t0 + Duration::from_secs(5)));
        // Stale within the load (a stray call long ago).
        assert!(!d.pending(3, t0 + unseamless_core::death_restart::OWN_DEATH_FRESH + Duration::from_secs(1)));
    }

    /// The watchdog: 10 s of an own death with no hold and no load -> one line; a hold restarts its time; a load or HP
    /// back above the floor ends it.
    #[test]
    fn the_death_watchdog_reports_once() {
        let mut d = OwnDeath::new();
        let t0 = Instant::now();
        assert_eq!(d.watchdog(3, false, false, t0, false), None);
        d.own_call(3, t0);
        assert_eq!(d.watchdog(3, false, false, t0 + Duration::from_secs(9), false), None);
        assert_eq!(d.watchdog(3, false, false, t0 + Duration::from_secs(10), false), Some(Duration::from_secs(10)));
        assert_eq!(d.watchdog(3, false, false, t0 + Duration::from_secs(20), false), None);
        // Held for a while: the time starts again when the hold ends.
        let mut h = OwnDeath::new();
        h.own_call(3, t0);
        assert_eq!(h.watchdog(3, true, false, t0 + Duration::from_secs(30), false), None);
        assert_eq!(h.watchdog(3, false, false, t0 + Duration::from_secs(35), false), None);
        assert_eq!(h.watchdog(3, false, false, t0 + Duration::from_secs(40), false), Some(Duration::from_secs(40)));
        // A load ends it.
        let mut l = OwnDeath::new();
        l.own_call(3, t0);
        assert_eq!(l.watchdog(4, false, false, t0 + Duration::from_secs(11), false), None);
        assert_eq!(l.watchdog(3, false, false, t0 + Duration::from_secs(12), false), None);
        // HP back above the floor ends it.
        let mut r = OwnDeath::new();
        r.own_call(3, t0);
        assert_eq!(r.watchdog(3, false, true, t0 + Duration::from_secs(11), false), None);
        // Spec 2026-12-07c/05 (decision 8): with every other player down it waits 20 s.
        let mut w = OwnDeath::new();
        w.own_call(3, t0);
        assert_eq!(w.watchdog(3, false, false, t0 + Duration::from_secs(10), true), None);
        assert_eq!(w.watchdog(3, false, false, t0 + Duration::from_secs(20), true), Some(Duration::from_secs(20)));
    }

    /// Every scripted-loss map has its story row (boss flag, post-loss grace), and the rows agree with the moves.
    #[test]
    fn every_scripted_loss_has_its_story_row() {
        for block in SCRIPTED_LOSS_BLOCKS {
            let row = SCRIPTED_LOSS_STORY.iter().find(|(b, _, _)| *b == block);
            assert!(row.is_some_and(|(_, flag, grace)| *flag != 0 && *grace != 0), "{block:#x}");
            assert!(SCRIPTED_LOSS_MOVES.iter().any(|(from, _)| *from == block));
        }
        assert_eq!(SCRIPTED_LOSS_STORY[0], (0x0A01_0000, 10_010_800, 18_002_020));
    }

    /// Spec 2026-12-06/07: a talk's owner is the boss when a bar slot holds its handle now, or when it was one of the
    /// fight's bosses and a bar counted within 10 s; empty or unreadable handles never are.
    #[test]
    fn a_talk_owner_is_the_boss_by_its_bar_or_the_recent_fight() {
        let margit = 0x0a00_0000_1000_0018_u64;
        let view = |bars: [u64; 3], fight: [u64; 3], ago: Option<u64>| BossView {
            bars,
            fight,
            last_fight_ago: ago.map(Duration::from_secs),
        };
        let none = [u64::MAX; 3];
        assert!(fight_boss_in(margit, &view([margit, u64::MAX, u64::MAX], none, None)), "in a bar slot now");
        assert!(fight_boss_in(margit, &view(none, [u64::MAX, margit, u64::MAX], Some(10))), "the fight's boss, 10 s on");
        assert!(!fight_boss_in(margit, &view(none, [margit, u64::MAX, u64::MAX], Some(11))), "the fight's boss, 11 s on");
        assert!(!fight_boss_in(margit, &view(none, [margit, u64::MAX, u64::MAX], None)), "no fight known");
        assert!(!fight_boss_in(0x0a00_0000_1000_0019, &view([margit, u64::MAX, u64::MAX], none, Some(0))), "another character");
        assert!(!fight_boss_in(u64::MAX, &view(none, none, Some(0))), "an empty handle matches no empty slot");
        assert!(!fight_boss_in(0x0a00_0000_ffff_ffff, &view([0x0a00_0000_ffff_ffff, u64::MAX, u64::MAX], none, Some(0))));
        assert!(!fight_boss_in(0, &view([0, 0, 0], [0, 0, 0], Some(0))), "an unreadable owner");
    }

    const SCION: u64 = 0x0A01_0000_1000_0042;

    #[test]
    fn the_rune_log_keeps_its_budget_for_real_gains() {
        assert_eq!(rune_log_step(0, 10), (false, 10), "+0 is not logged and does not count");
        assert_eq!(rune_log_step(5, 0), (true, 1));
        assert_eq!(rune_log_step(5, 1999), (true, 2000), "the last line; the cap line follows it");
        assert_eq!(rune_log_step(5, 2000), (false, 2000));
        assert_eq!(rune_log_step(-3, 7), (true, 8), "a loss still logs");
    }

    #[test]
    fn a_boss_counts_only_in_this_players_area() {
        use Lookup::{Found, Missing, Unusable};
        // The Grafted Scion's slot in the Stranded Graveyard: elsewhere, found or not.
        assert_eq!(bar_state(SCION, Found, Some(0x1200_0000)), Bar::Elsewhere);
        assert_eq!(bar_state(SCION, Missing, Some(0x1200_0000)), Bar::Elsewhere);
        // In the Chapel itself.
        assert_eq!(bar_state(SCION, Found, Some(0x0A01_0000)), Bar::Counts);
        assert_eq!(bar_state(SCION, Missing, Some(0x0A01_0000)), Bar::Gone);
        // Same area, another block.
        assert_eq!(bar_state(0x0B05_0000_1000_0001, Found, Some(0x0B00_0000)), Bar::Counts);
        // Open-world tiles of one area.
        assert_eq!(bar_state(0x3C2B_2400_1000_0001, Found, Some(0x3C2A_2400)), Bar::Counts);
        // Empty slots.
        assert_eq!(bar_state(0x0A01_0000_FFFF_FFFF, Found, Some(0x0A01_0000)), Bar::Empty);
        assert_eq!(bar_state(u64::MAX, Unusable, None), Bar::Empty);
        // Global-set bosses: no area.
        assert_eq!(bar_state(0xFFFF_FFFF_1000_0001, Found, Some(0x1200_0000)), Bar::Counts);
        assert_eq!(bar_state(0xFFFF_FFFF_1000_0001, Missing, Some(0x1200_0000)), Bar::Gone);
        assert_eq!(bar_state(0x0000_0000_1000_0001, Found, Some(0x1200_0000)), Bar::Counts);
        assert_eq!(bar_state(0x0000_0000_1000_0001, Missing, Some(0x1200_0000)), Bar::Gone);
        // The lookup's guard failed: today's raw test for every slot; this player's block unknown: found counts.
        assert_eq!(bar_state(SCION, Unusable, Some(0x1200_0000)), Bar::Counts);
        assert_eq!(bar_state(SCION, Found, None), Bar::Counts);
    }

    #[test]
    fn a_load_keeps_a_stale_slot_of_another_area_out_of_the_fight() {
        // Review 2026-12-05: the host rests in the Stranded Graveyard with the Scion's slot left behind; during the load
        // the lookup cannot run, and the slot must stay elsewhere (it would refresh LAST_FIGHT on every load frame).
        assert_eq!(bar_state(SCION, Lookup::Later, Some(0x1200_0000)), Bar::Elsewhere);
        // A boss of this area, or one with no area, is not called gone because of a load.
        assert_eq!(bar_state(SCION, Lookup::Later, Some(0x0A01_0000)), Bar::Counts);
        assert_eq!(bar_state(0xFFFF_FFFF_1000_0001, Lookup::Later, Some(0x1200_0000)), Bar::Counts);
        assert_eq!(bar_state(0x0000_0000_1000_0001, Lookup::Later, Some(0x1200_0000)), Bar::Counts);
        // This player's block unknown too: today's raw test.
        assert_eq!(bar_state(SCION, Lookup::Later, None), Bar::Counts);
        // An empty slot stays empty.
        assert_eq!(bar_state(0x0A01_0000_FFFF_FFFF, Lookup::Later, Some(0x1200_0000)), Bar::Empty);
    }

    #[test]
    fn a_fight_ends_15_s_after_its_cutscene_without_a_boss_here() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // The Scion's bar here at 0 s; the loss cutscene plays from 1 s to 10 s (t0) with no bar of this area.
        let mut f = next_fight(None, at(0), Some(true), true, false, false);
        assert_eq!(f, Some(at(0)));
        for s in 1..=10 {
            f = next_fight(f, at(s), Some(true), false, true, false);
            assert_eq!(f, Some(at(s)));
        }
        // After t0 nothing refreshes it ...
        for s in [11, 15, 20, 25] {
            f = next_fight(f, at(s), Some(true), false, false, false);
            assert_eq!(f, Some(at(10)));
        }
        assert!(fight_fresh(f, at(25)));
        // ... and 15 s after t0 the fight is off.
        assert!(!fight_fresh(f, at(26)));
        // A later cutscene does not bring a stale fight back.
        assert_eq!(next_fight(f, at(30), Some(true), false, true, false), Some(at(10)));
        // A phase change: a bar here again at t0 + 10 s refreshes it.
        assert_eq!(next_fight(f, at(20), Some(true), true, false, false), Some(at(20)));
        // Unknown HP (a load) keeps it; death drops it.
        assert_eq!(next_fight(f, at(20), None, true, true, false), Some(at(10)));
        assert_eq!(next_fight(f, at(20), Some(false), true, true, false), None);
    }

    #[test]
    fn a_living_player_is_alive_for_places_only_with_hp() {
        assert!(alive_for_places_with(Some(true), false, false));
        // Build 19: 0 HP with the death flag clear.
        assert!(!alive_for_places_with(Some(false), false, false));
        // An unwired or loading player.
        assert!(!alive_for_places_with(None, false, false));
        // Held, or just released by the mod.
        assert!(!alive_for_places_with(Some(true), true, false));
        assert!(!alive_for_places_with(Some(true), false, true));
    }

    #[test]
    fn the_camera_guard_acts_only_on_a_living_unheld_player() {
        assert!(camera_guard_acts(true, Some(true), false, true));
        assert!(!camera_guard_acts(false, Some(true), false, true));
        assert!(!camera_guard_acts(true, Some(false), false, true));
        assert!(!camera_guard_acts(true, None, false, true));
        assert!(!camera_guard_acts(true, Some(true), true, true));
        assert!(!camera_guard_acts(true, Some(true), false, false));
    }

    #[test]
    fn a_quiet_move_release_waits_for_this_games_cutscene() {
        assert!(quiet_move_release(true, true, false, true, false));
        // Test 2: the release fired while the guest's own cutscene still played.
        assert!(!quiet_move_release(true, true, false, true, true));
        // Switch off: today's rule.
        assert!(quiet_move_release(true, true, false, false, true));
        assert!(!quiet_move_release(false, true, false, true, false));
        assert!(!quiet_move_release(true, false, false, true, false));
        assert!(!quiet_move_release(true, true, true, true, false));
    }

    /// The Scion's handle as build 20's host logged it (H:8814).
    const SCION_LIVE: u64 = 0x0A01_0000_1010_0001;

    #[test]
    fn a_scripted_loss_is_left_only_by_its_own_area() {
        // The Stranded Graveyard after the Scion's move: left.
        assert!(left_lost_fight(SCION_LIVE, Some(0x1200_0000)));
        assert!(left_lost_fight(SCION, Some(0x1200_0000)));
        // Still in the Chapel (same area, another block too).
        assert!(!left_lost_fight(SCION_LIVE, Some(0x0A01_0000)));
        assert!(!left_lost_fight(SCION_LIVE, Some(0x0A00_0000)));
        // This player's block unknown: the 15 s tail.
        assert!(!left_lost_fight(SCION_LIVE, None));
        // An empty selector.
        assert!(!left_lost_fight(0x0A01_0000_FFFF_FFFF, Some(0x1200_0000)));
        assert!(!left_lost_fight(u64::MAX, Some(0x1200_0000)));
        // A map outside the list (another block of area 10, Limgrave tiles, a global-set boss).
        assert!(!left_lost_fight(0x0A00_0000_1000_0001, Some(0x1200_0000)));
        assert!(!left_lost_fight(0x3C2B_2400_1000_0001, Some(0x1200_0000)));
        assert!(!left_lost_fight(0xFFFF_FFFF_1000_0001, Some(0x1200_0000)));
    }

    #[test]
    fn only_this_fights_own_boss_ends_it() {
        // The Scion counted in slot 0 during the fight.
        assert!(left_this_fight(SCION_LIVE, &[SCION_LIVE, u64::MAX, u64::MAX]));
        assert!(left_this_fight(SCION_LIVE, &[u64::MAX, u64::MAX, SCION_LIVE]));
        // A later fight elsewhere (another boss counts) with the Scion's slot left behind: not this fight's boss.
        assert!(!left_this_fight(SCION_LIVE, &[SCION_LIVE + 1, u64::MAX, u64::MAX]));
        assert!(!left_this_fight(SCION_LIVE, &[u64::MAX; 3]));
        // An empty handle is never a boss.
        assert!(!left_this_fight(u64::MAX, &[u64::MAX; 3]));
    }

    #[test]
    fn leaving_a_scripted_loss_ends_the_fight_but_a_phase_change_does_not() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let f = Some(at(0));
        // Left, a cutscene plays, the mark fresh: dropped.
        assert_eq!(next_fight(f, at(1000), Some(true), false, true, true), None);
        // Not left, a cutscene plays, fresh: refreshed (a phase change).
        assert_eq!(next_fight(f, at(1000), Some(true), false, true, false), Some(at(1000)));
        // Dead: dropped either way.
        assert_eq!(next_fight(f, at(1000), Some(false), false, true, false), None);
        assert_eq!(next_fight(f, at(1000), Some(false), true, false, true), None);
        // A bar of this area still counts: the fight stays on whatever the stale slot says.
        assert_eq!(next_fight(f, at(1000), Some(true), true, true, true), Some(at(1000)));
        // Unknown HP (a load): kept.
        assert_eq!(next_fight(f, at(1000), None, false, true, true), f);
    }

    #[test]
    fn the_fight_off_line_names_its_reason() {
        assert_eq!(off_reason(true, Some(true), None), FightOff::NoBar);
        assert_eq!(off_reason(true, Some(true), Some((0x0A01_0000, 0x1200_0000))), FightOff::NoBar);
        assert_eq!(
            off_reason(false, Some(true), Some((0x0A01_0000, 0x1200_0000))),
            FightOff::LeftLoss { map: 0x0A01_0000, own: 0x1200_0000 }
        );
        assert_eq!(off_reason(false, Some(false), Some((0x0A01_0000, 0x1200_0000))), FightOff::Died);
        assert_eq!(off_reason(false, Some(false), None), FightOff::Died);
        assert_eq!(off_reason(false, None, None), FightOff::Died);
        assert_eq!(
            off_text(FightOff::LeftLoss { map: 0x0A01_0000, own: 0x1200_0000 }, true),
            "this player left the scripted loss's map 0xa010000 for 0x12000000"
        );
        assert_eq!(off_text(FightOff::Died, true), "this player died");
        assert_eq!(off_text(FightOff::NoBar, true), "no boss bar of this area for 15 s");
        assert_eq!(off_text(FightOff::NoBar, false), "no boss bar for 15 s");
    }

    #[test]
    fn a_quiet_release_waits_one_second_after_this_games_cutscene() {
        // The 70 ms gap between the scripted loss's two cutscenes: not over.
        assert!(!cutscene_over(false, Some(Duration::from_millis(70)), true));
        assert!(!cutscene_over(false, Some(Duration::from_millis(999)), true));
        assert!(cutscene_over(false, Some(Duration::from_secs(1)), true));
        // Still playing, or never seen off.
        assert!(!cutscene_over(true, Some(Duration::from_secs(5)), true));
        assert!(!cutscene_over(false, None, true));
        // Switch off: build 20's !playing.
        assert!(cutscene_over(false, Some(Duration::from_millis(70)), false));
        assert!(cutscene_over(false, None, false));
        assert!(!cutscene_over(true, Some(Duration::from_secs(5)), false));
        // The move path: the gap keeps it busy with the switch on.
        assert!(!quiet_move_release(true, true, false, true, !cutscene_over(false, Some(Duration::from_millis(70)), true)));
        assert!(quiet_move_release(true, true, false, true, !cutscene_over(false, Some(Duration::from_secs(1)), true)));
    }

    /// Review of 2026-12-05b: the map path waits for this game's cutscene (and its RELEASE_QUIET) whenever
    /// `scripted_loss_ends_fight` is on, also with `fight_needs_boss_here` off; both off is build 20 (no wait).
    #[test]
    fn the_map_release_waits_for_the_cutscene_with_either_switch() {
        assert!(move_waits_for_cutscene(true, false));
        assert!(move_waits_for_cutscene(false, true));
        assert!(move_waits_for_cutscene(true, true));
        assert!(!move_waits_for_cutscene(false, false));
        let gap = Some(Duration::from_millis(70));
        // fight_needs_boss_here off, scripted_loss_ends_fight on: the 70 ms gap and a playing cutscene hold it.
        assert!(!quiet_move_release(true, true, false, move_waits_for_cutscene(false, true), !cutscene_over(false, gap, true)));
        assert!(!quiet_move_release(true, true, false, move_waits_for_cutscene(false, true), !cutscene_over(true, None, true)));
        assert!(quiet_move_release(true, true, false, move_waits_for_cutscene(false, true), !cutscene_over(false, Some(Duration::from_secs(1)), true)));
        // Both off: build 20, the release fires even while a cutscene plays.
        assert!(quiet_move_release(true, true, false, move_waits_for_cutscene(false, false), !cutscene_over(true, None, false)));
        // fight_needs_boss_here on, scripted_loss_ends_fight off: build 20's `!playing`.
        assert!(!quiet_move_release(true, true, false, move_waits_for_cutscene(true, false), !cutscene_over(true, None, false)));
        assert!(quiet_move_release(true, true, false, move_waits_for_cutscene(true, false), !cutscene_over(false, gap, false)));
    }

    #[test]
    fn the_cutscene_clock_starts_at_the_first_frame_without_one() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(cutscene_off_since(None, false, at(0)), Some(at(0)));
        assert_eq!(cutscene_off_since(Some(at(0)), false, at(500)), Some(at(0)));
        assert_eq!(cutscene_off_since(Some(at(0)), true, at(600)), None);
        assert_eq!(cutscene_off_since(None, true, at(700)), None);
        assert_eq!(cutscene_off_since(None, false, at(770)), Some(at(770)));
        assert_eq!(cutscene_text(true, None), "playing");
        assert_eq!(cutscene_text(false, Some(Duration::from_millis(1250))), "off 1.2 s");
        assert_eq!(cutscene_text(false, None), "off");
    }

    #[test]
    fn the_not_a_scripted_loss_probe_names_only_other_maps() {
        use Lookup::{Found, Missing};
        let stormveil = 0x0A00_0000_1000_0001;
        assert!(elsewhere_not_a_loss(Bar::Elsewhere, Found, true, true, stormveil));
        // The Scion itself is a scripted loss.
        assert!(!elsewhere_not_a_loss(Bar::Elsewhere, Found, true, true, SCION_LIVE));
        // Not found, no fight, no cutscene, or not elsewhere.
        assert!(!elsewhere_not_a_loss(Bar::Elsewhere, Missing, true, true, stormveil));
        assert!(!elsewhere_not_a_loss(Bar::Elsewhere, Found, false, true, stormveil));
        assert!(!elsewhere_not_a_loss(Bar::Elsewhere, Found, true, false, stormveil));
        assert!(!elsewhere_not_a_loss(Bar::Counts, Found, true, true, stormveil));
    }

    /// Build 20's host (H:8814-10331), replayed frame by frame (10 ms): the bar counts from t0, the first cutscene plays
    /// from t0+33.4 s, the host stands in the Stranded Graveyard from t0+52.3 s, a 40 ms gap at t0+54.15 s, the second
    /// cutscene until t0+109 s. Switch on: the fight is off from t0+52.3 s and stays off. Switch off: on until t0+124 s.
    #[test]
    fn the_scion_replay_ends_the_fight_when_the_host_leaves_the_chapel() {
        let start = Instant::now();
        let replay = |switch: bool| -> Vec<(u64, bool)> {
            let mut f = None;
            let mut bosses = [u64::MAX; 3];
            let mut out = Vec::new();
            for ms in (0..130_000u64).step_by(10) {
                let now = start + Duration::from_millis(ms);
                let own = if ms < 52_300 { 0x0A01_0000 } else { 0x1200_0000 };
                let bar = bar_state(SCION_LIVE, Lookup::Found, Some(own)) == Bar::Counts;
                if bar {
                    bosses = [SCION_LIVE, u64::MAX, u64::MAX];
                }
                let playing = (33_400..54_150).contains(&ms) || (54_190..109_000).contains(&ms);
                let left = switch && left_lost_fight(SCION_LIVE, Some(own)) && left_this_fight(SCION_LIVE, &bosses);
                f = next_fight(f, now, Some(true), bar, playing, left);
                out.push((ms, fight_fresh(f, now)));
            }
            out
        };
        for (ms, on) in replay(true) {
            assert_eq!(on, ms < 52_300, "switch on at {ms} ms");
        }
        for (ms, on) in replay(false) {
            assert_eq!(on, ms < 124_000, "switch off at {ms} ms");
        }
    }

    /// A guest held through the scripted loss (build 20's G:8743/9037/9638): its first cutscene ends, 70 ms later the
    /// second starts, it ends; frame by frame (10 ms), the trip release with the switch on fires only 1 s after the
    /// second ends; with it off, already in the gap.
    #[test]
    fn a_held_guest_never_releases_between_the_two_cutscenes() {
        let start = Instant::now();
        let first_release = |wait: bool| -> Option<u64> {
            let mut since = None;
            for ms in (0..20_000u64).step_by(10) {
                let now = start + Duration::from_millis(ms);
                let playing = ms < 5_000 || (5_070..15_000).contains(&ms);
                since = cutscene_off_since(since, playing, now);
                let quiet_for = since.map(|t| now.saturating_duration_since(t));
                if cutscene_over(playing, quiet_for, wait) {
                    return Some(ms);
                }
            }
            None
        };
        assert_eq!(first_release(true), Some(16_000));
        assert_eq!(first_release(false), Some(5_000));
    }

    /// 2026-12-05b (`spectate_at_death_end`): on, a held death spectates at the game's death mark itself; off, build
    /// 20's 4 s after it.
    #[test]
    fn spectating_starts_at_the_games_death_mark() {
        assert!(spectate_due(Duration::ZERO, true));
        assert!(spectate_due(Duration::from_millis(16), true));
        assert!(!spectate_due(Duration::ZERO, false));
        assert!(!spectate_due(Duration::from_millis(3_900), false));
        assert!(spectate_due(Duration::from_secs(4), false));
        assert!(spectate_due(Duration::from_millis(4_001), false));
    }

    /// Build 20's guest death replayed frame by frame (16 ms): the hold at 3.83 s after 0 HP; on, spectating on the
    /// first frame after the mark; off, 4 s later.
    #[test]
    fn build_20s_death_spectates_one_frame_after_the_mark() {
        let first = |at_end: bool| -> Option<u64> {
            let mark = 3_834u64;
            (mark..mark + 10_000).step_by(16).skip(1).find(|ms| spectate_due(Duration::from_millis(ms - mark), at_end)).map(|ms| ms - mark)
        };
        assert_eq!(first(true), Some(16));
        assert_eq!(first(false), Some(4_000));
    }

    /// 0 HP is stamped once per death: on the first dead frame, kept while dead and through a load (no player), gone
    /// when alive again; a second death gets its own time.
    #[test]
    fn zero_hp_is_stamped_on_the_first_dead_frame() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(dead_at_step(None, Some(true), at(0)), None);
        assert_eq!(dead_at_step(None, None, at(0)), None);
        let dead = dead_at_step(None, Some(false), at(100));
        assert_eq!(dead, Some(at(100)));
        assert_eq!(dead_at_step(dead, Some(false), at(3_000)), Some(at(100)));
        assert_eq!(dead_at_step(dead, None, at(5_000)), Some(at(100)));
        assert_eq!(dead_at_step(dead, Some(true), at(9_000)), None);
        assert_eq!(dead_at_step(None, Some(false), at(20_000)), Some(at(20_000)));
    }

    /// The hold and spectate lines carry 0 HP -> the mark -> spectate and the camera's type; an unknown part says so.
    #[test]
    fn the_timing_lines_read_as_specified() {
        assert_eq!(mark_text(Some(Duration::from_millis(3_834))), "the game marked the death done 3.83 s after 0 HP");
        assert_eq!(mark_text(None), "0 HP time unknown");
        assert_eq!(
            spectate_text(Some(Duration::from_millis(3_850)), Duration::from_millis(16), Some(7)),
            "3.85 s after 0 HP, 16 ms after the game's death mark, camera type 7"
        );
        assert_eq!(
            spectate_text(None, Duration::from_millis(4_001), None),
            "0 HP time unknown, 4001 ms after the game's death mark, camera type unknown"
        );
    }

    /// The camera probe: type 7 with the override set inside 2 s is seen; type 7 without the override, or another
    /// type, keeps watching; 2 s without it ends the watch.
    #[test]
    fn the_camera_probe_sees_type_7_only_with_the_override_within_2_s() {
        let ms = Duration::from_millis;
        assert_eq!(cam_probe_step(ms(0), Some(0), true), CamProbe::Watch);
        assert_eq!(cam_probe_step(ms(300), Some(7), true), CamProbe::Seen);
        assert_eq!(cam_probe_step(ms(300), Some(7), false), CamProbe::Watch);
        assert_eq!(cam_probe_step(ms(300), None, true), CamProbe::Watch);
        assert_eq!(cam_probe_step(ms(1_999), Some(2), true), CamProbe::Watch);
        assert_eq!(cam_probe_step(ms(2_000), Some(7), true), CamProbe::Seen);
        assert_eq!(cam_probe_step(ms(2_000), Some(0), true), CamProbe::Never);
        assert_eq!(cam_probe_step(ms(2_500), Some(7), true), CamProbe::Never);
    }

    /// Review 2026-12-05b: a hold released inside the probe's 2 s still gets its one camera line; a probe that already
    /// wrote its line (or whose cap shut) adds none.
    #[test]
    fn a_release_inside_the_probe_still_writes_the_camera_line() {
        assert_eq!(
            cam_probe_release_text(Some(Duration::from_millis(640)), false).as_deref(),
            Some("boss_rules: the camera stayed out of type 7 for 640 ms after spectating began (the hold was released first)")
        );
        assert_eq!(
            cam_probe_release_text(None, false).as_deref(),
            Some("boss_rules: no camera probe for this death (the hold was released before spectating began)")
        );
        assert_eq!(cam_probe_release_text(Some(Duration::from_millis(640)), true), None);
        assert_eq!(cam_probe_release_text(None, true), None);
    }

    /// Review 2026-12-05b: the camera links are asked of the OS once per load and pointer (warmed on the 0 HP frame), so
    /// the cut and 2 s of probe frames ask nothing more; a new load or a new ChrCam asks again; a refused link is `None`.
    #[test]
    fn the_camera_reads_ask_the_os_once_per_load() {
        let (wcm, cam) = (0x7ff0_0000_0000usize, 0x7ff0_1000_0000usize);
        let read_ptr = |a: usize| if a == wcm + CHR_CAM { cam } else { 0 };
        let read_type = |a: usize| if a == cam + CAM_TYPE { 7 } else { 0 };
        let mut known = crate::door_watch::Known::<3>::new();
        let asked = std::cell::RefCell::new(Vec::new());
        let mut ask = |a: usize, _len: usize| {
            asked.borrow_mut().push(a);
            true
        };
        for _ in 0..125 {
            assert_eq!(cam_type_known(&mut known, 4, wcm, read_ptr, read_type, &mut ask), Some(7));
        }
        assert_eq!(*asked.borrow(), vec![wcm + CHR_CAM, cam + CAM_TYPE]);
        assert_eq!(cam_type_known(&mut known, 5, wcm, read_ptr, read_type, &mut ask), Some(7));
        assert_eq!(asked.borrow().len(), 4);
        let moved = |a: usize| if a == wcm + CHR_CAM { cam + 0x1000 } else { 0 };
        assert_eq!(cam_type_known(&mut known, 5, wcm, moved, |_| 0, &mut ask), Some(0));
        assert_eq!(asked.borrow().len(), 5);
        assert_eq!(cam_type_known(&mut known, 5, 0, read_ptr, read_type, &mut ask), None);
        let mut refuse = |_: usize, _: usize| false;
        let mut fresh = crate::door_watch::Known::<3>::new();
        assert_eq!(cam_type_known(&mut fresh, 5, wcm, read_ptr, read_type, &mut refuse), None);
        assert!(cam_warm_due(None, Some(Instant::now())));
        assert!(!cam_warm_due(Some(Instant::now()), Some(Instant::now())));
        assert!(!cam_warm_due(None, None));
    }

    /// 2026-12-08 (spec 01, wired to spec 04's decision 9 at the build 25 merge): decision 7's rules (rule off: build
    /// 24's answers; rule on: alive AND in this fight, an alive partner out of it counts as out), the step words of the
    /// lines, and the three stop-byte reads charted as the chain reads them.
    #[test]
    fn the_death_driver_helpers() {
        assert!(walker_rule());
        // Rule off: build 24 (copy or place; seen down only).
        assert!(hold_counts(false, true, false, Some(false), None));
        assert!(hold_counts(false, false, true, None, None));
        assert!(!hold_counts(false, false, false, Some(true), None));
        assert!(down_or_out_here(false, true, true));
        assert!(!down_or_out_here(false, false, true));
        assert!(!others_out_here(false, true, false));
        // Rule on: a fresh place decides (alive, fight bit, this area); with none, the living copy in the fight's chunk.
        let place = |alive, fight, this_area| Some(wipe::PlaceView { alive, fresh: true, fight, this_area });
        assert!(hold_counts(true, true, false, None, place(true, true, true)));
        assert!(!hold_counts(true, true, false, Some(true), place(true, false, true)));
        // Cross review of build 25: outside a boss fight the rule does not apply (`rule_here`), so a living partner
        // beside an open-world death, its place saying no fight, holds it as in build 24.
        assert!(hold_counts(wipe::walker_rule_applies(true, false), true, false, Some(true), place(true, false, true)));
        assert!(!others_out_here(wipe::walker_rule_applies(true, false), true, false));
        assert!(!hold_counts(true, true, true, Some(true), place(true, true, false)));
        assert!(hold_counts(true, true, false, Some(true), None));
        assert!(!hold_counts(true, true, false, Some(false), None));
        assert!(hold_counts(true, true, false, None, None));
        assert!(!hold_counts(true, false, false, None, None));
        // A walker alone in its fight owes the wipe: out counts with the rule on.
        assert!(down_or_out_here(true, false, true));
        assert!(down_or_out_here(true, true, false));
        assert!(!down_or_out_here(true, false, false));
        assert!(others_out_here(true, true, false));
        assert!(!others_out_here(true, true, true));
        assert_eq!(step_word(DStep::GuestStep), "guest");
        assert_eq!(step_word(DStep::HostStep), "host");
        assert_eq!(step_word(DStep::StayReload), "stay-in-session reload");
        // mov rax,[rdi] / mov rax,[rcx]; cmp byte [rax+0xC],0: the byte at the owner's +0xC.
        for read in [STOP_READ_A_PROLOGUE, STOP_READ_B_PROLOGUE, STOP_READ_C_PROLOGUE] {
            assert_eq!(&read[3..7], &[0x80, 0x78, STOP_BYTE as u8, 0x00]);
        }
    }
}
