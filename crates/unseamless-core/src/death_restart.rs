//! A death restart's go-home is never skipped (docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item
//! 122): the pure decisions. The cdylib's go-home hook (solo_rules), the death sequence's first step (boss_rules), the
//! story move (follow_host) and the place sent to the others (respawn_target) drive them.
//!
//! Test 8 (build 22, the owner's host): the Chapel of Anticipation holds the world owner at 1 HP, so a fall left the
//! host at 1 HP while the game ran its real death; the host's death kick (`0x1405A89A0`) then called the go-home
//! wrapper (`0x140596450`) once, the gate read "alive" (HP > 0) and skipped it, and the game never asked again: the
//! host stood in the death fall until it quit to the menu. A death restart is now recognised by two signals:
//! - (a) a charted caller: the return address of the wrapper's call inside the host's death kick or the phantom
//!   death go-home (`0x1405A9330`), each checked at install, each on its own ([`DEATH_SITE_RVAS`]; the check runs before
//!   any hook goes onto those functions: boss_rules hooks `0x1405A9330`'s entry as its "death step (guest)");
//! - (b) this player's own death sequence seen in this load, recently, at 0 HP or (the world owner in a scripted-loss
//!   map only) at the HP floor ([`HP_FLOOR`]) with no other player dead ([`own_death_start`], [`own_death_pending`]);
//!   never for the boss-clear handler's call ([`BOSS_CLEAR_RET_RVA`]: a living player's boss-clear go-home stays
//!   skipped).
//!
//! Static analysis of 2.7.2.0 (read-only; PORT item 122): the call at `0x1405A8CD8` (return `0x1405A8CDD`) lies inside
//! `0x1405A89A0`..`0x1405A8D9A` right after its call of the return target `0x140595BF0`; the call at `0x1405A93C8`
//! (return `0x1405A93CD`) inside `0x1405A9330`..`0x1405A93F0`; the boss-clear handler's at `0x140598BD8` (return
//! `0x140598BDD`) inside `0x140598B70`..`0x140598BEA`. All three are `E8` calls of `0x140596450`.

use std::time::Duration;

/// The go-home wrapper the death sites call (`0x140596450`, as an image offset).
pub const GO_HOME_WRAPPER_RVA: usize = 0x59_6450;
/// The return addresses (image offsets) of the wrapper's calls in a death restart: the host's death kick, the phantom
/// (guest) death go-home.
pub const DEATH_SITE_RVAS: [usize; 2] = [0x5A_8CDD, 0x5A_93CD];
/// The functions those calls lie in (their entries, from the exception table).
pub const DEATH_SITE_FN_RVAS: [usize; 2] = [0x5A_89A0, 0x5A_9330];
/// The return address of the boss-clear return handler's call (`0x140598B70`): a living player's go-home, never a
/// death restart.
pub const BOSS_CLEAR_RET_RVA: usize = 0x59_8BDD;
/// The HP a world owner is held at by a scripted-loss map (the Chapel: "own hp -48", 49 -> 1, then "hp 1/396").
pub const HP_FLOOR: i32 = 1;
/// Calls of the death sequence's first step this close together are one sequence (the game polls it every frame).
pub const SEQUENCE_GAP: Duration = Duration::from_secs(2);
/// Signal (b) holds this long after the last first-step call of this player's own death (test 8: the kick came 5.3 s
/// after the sequence began).
pub const OWN_DEATH_FRESH: Duration = Duration::from_secs(30);
/// The watchdog: this long after this player's own death began (not held, no load), the restart is called stuck.
pub const STUCK_AFTER: Duration = Duration::from_secs(10);
/// 2026-12-07c (spec 05, decision 8): the watchdog's limit while every other player reads down (a wipe: the guest's
/// go-home waits for "everyone is down", G4's near-miss came 10 s after its death, 0.6 s before its go-home ran).
pub const STUCK_AFTER_ALL_DOWN: Duration = Duration::from_secs(20);
/// ... and not while the death's own chain moves: a visitor's takes its steps up to 3.3 s apart, 14 s in all (live 2026-12-10).
pub const CHAIN_MOVES: Duration = Duration::from_secs(6);
/// A guest's own story move: its respawn point became the post-loss grace within this long of its own death's start
/// (either side). Test 8's guest (G1): the host's fall made the guest's own event set it 2.45 s BEFORE the event killed
/// the guest (the host moved first: held, build 22); the host's own fall: HP first, the flag and the respawn point
/// within the next frames.
pub const STORY_LEAD: Duration = Duration::from_secs(1);

/// Whether a go-home's return address is one of the charted death sites whose own install check passed (`sites_ok[i]`
/// for [`DEATH_SITE_RVAS`]`[i]`: one site failing its check never turns off the other).
pub fn is_death_site(ret_rva: usize, sites_ok: [bool; 2]) -> bool {
    DEATH_SITE_RVAS.iter().zip(sites_ok).any(|(site, ok)| ok && *site == ret_rva)
}

/// Whether a go-home is a death restart: a charted death site (a), or this player's own death seen (b) unless the
/// caller is the boss-clear handler.
pub fn death_restart(ret_rva: usize, sites_ok: [bool; 2], own_death_seen: bool) -> bool {
    is_death_site(ret_rva, sites_ok) || (own_death_seen && ret_rva != BOSS_CLEAR_RET_RVA)
}

/// The install check of one charted death site: what failed, for its warn line (`None`: the site is used). `call_ok`:
/// the five bytes before the return address are an `E8` call of the go-home wrapper; `entry_ok`: its function's entry
/// reads as charted (read before any hook goes onto it).
pub fn site_check_failure(call_ok: bool, entry_ok: bool) -> Option<&'static str> {
    match (call_ok, entry_ok) {
        (true, true) => None,
        (false, _) => Some("call"),
        (true, false) => Some("entry"),
    }
}

/// Whether the go-home is skipped: armed, in a co-op session, this player alive, not a pseudo-multiplayer trip and not
/// a death restart. Without `death_restart` this is build 22's rule.
pub fn go_home_skip(armed: bool, in_session: bool, alive: bool, pseudo_trip: bool, death_restart: bool) -> bool {
    armed && in_session && alive && !pseudo_trip && !death_restart
}

/// Why a go-home that is not skipped runs, for its line (first reason that applies).
pub fn run_reason(armed: bool, in_session: bool, alive: bool, pseudo_trip: bool, death_restart: bool) -> &'static str {
    if !armed {
        "not armed"
    } else if !in_session {
        "not in a session"
    } else if !alive {
        "dead"
    } else if pseudo_trip {
        "pseudo-multiplayer trip"
    } else if death_restart {
        "a death restart"
    } else {
        "skipped"
    }
}

/// Whether a warp is a living player's trip (travel together): a death warp never is.
pub fn warp_is_living_trip(alive: bool, death_warp: bool) -> bool {
    alive && !death_warp
}

/// What a death restart means for the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathMove {
    /// A plain death: nobody follows.
    None,
    /// The host's death restart in a scripted-loss map with its own story move set: the story's move (a living guest
    /// follows, a held guest is released there).
    HostStory,
    /// A guest's own death after the boss there was beaten, with its own story move set: it moves on by itself, the
    /// host is told.
    GuestStory,
}

/// [`DeathMove`] from the death's facts. `own_story_set`: this game's own respawn point (`GameMan+0xB60`) became the
/// map's post-loss grace since the last load ([`story_set`]).
pub fn death_move(host: bool, scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool) -> DeathMove {
    if !scripted_loss_map || !own_story_set {
        DeathMove::None
    } else if host {
        DeathMove::HostStory
    } else if boss_beaten {
        DeathMove::GuestStory
    } else {
        DeathMove::None
    }
}

/// Whether a guest's death may be held as today (the other hold rules still apply): false only for a guest's own
/// story move after the scripted-loss boss was beaten (owner decision 6). The Scion's normal loss (boss not beaten)
/// is held as before.
pub fn guest_held(scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool, client: bool) -> bool {
    !(client && death_move(false, scripted_loss_map, boss_beaten, own_story_set) == DeathMove::GuestStory)
}

/// Whether a call of the death sequence's first step is this player's own death: dead (HP 0 or less), or at the HP
/// floor with no other player dead where the floor exists (`floor_here`: the world owner, lobby Host or no session, in
/// a scripted-loss map). A living player above the floor is not (test 8: the guest's game called the first step for the
/// host's fall with the guest at full HP and the host's copy still alive at 1 HP; build 22 logs also show calls right
/// after a load, before the others' copies were active), nor a guest or a player elsewhere who happens to be at 1 HP
/// when another player's death starts (that call is the other player's).
pub fn own_death_start(hp: Option<i32>, other_dead: bool, floor_here: bool) -> bool {
    match hp {
        Some(hp) if hp <= 0 => true,
        Some(hp) => floor_here && hp <= HP_FLOOR && !other_dead,
        None => false,
    }
}

/// Whether this guest's story move came with its own death (owner decision 6): its respawn point became the post-loss
/// grace (`story_at`, first seen in this load) within [`STORY_LEAD`] of this player's own death's start
/// (`death_began`), either side. Set long before (the host's fall made the guest's own event set it, then kill the
/// guest 2.45 s later: the host moved first) or long after (a held dead guest's event at the host's later fall), it is
/// not this guest's own move: the death is held as build 22 and the host's "H|" releases it quietly.
pub fn story_came_with_own_death(story_at: Option<std::time::Instant>, death_began: Option<std::time::Instant>) -> bool {
    match (story_at, death_began) {
        (Some(s), Some(d)) => s.saturating_duration_since(d).max(d.saturating_duration_since(s)) <= STORY_LEAD,
        _ => false,
    }
}

/// Whether a first-step call begins a new sequence (`since_last`: time since the previous call, `None` = none yet).
pub fn new_sequence(since_last: Option<Duration>) -> bool {
    since_last.is_none_or(|d| d > SEQUENCE_GAP)
}

/// Whether signal (b) holds: the mark was set in the current load (`mark_load`: the load it was set in, `None` = none)
/// and its last call is recent.
pub fn own_death_pending(mark_load: Option<u32>, current_load: u32, since_last_call: Option<Duration>) -> bool {
    mark_load == Some(current_load) && since_last_call.is_some_and(|d| d <= OWN_DEATH_FRESH)
}

/// Whether this game's own story move is set: its respawn point reads the map's post-loss grace now and did not at the
/// start of the load.
pub fn story_set(respawn_now: u32, respawn_at_load: u32, post_loss_grace: u32) -> bool {
    post_loss_grace != 0 && respawn_now == post_loss_grace && respawn_at_load != post_loss_grace
}

/// Where a `call rel32` whose next instruction is at `ret` goes.
pub fn call_target(ret: usize, rel32: i32) -> usize {
    ret.wrapping_add_signed(rel32 as isize)
}

/// Whether a charted death site reads as a call of the go-home wrapper: `E8` five bytes before the return address,
/// with its target the wrapper.
pub fn site_calls_go_home(opcode: u8, ret: usize, rel32: i32, wrapper: usize) -> bool {
    opcode == 0xE8 && call_target(ret, rel32) == wrapper
}

/// The watchdog's verdict: this player's own death has run `unheld_for` without a hold, no load came, and it was not
/// reported yet. 2026-12-07c (spec 05): `others_down` (every other player reads down) waits [`STUCK_AFTER_ALL_DOWN`].
pub fn stuck_due(unheld_for: Duration, loaded: bool, held: bool, reported: bool, others_down: bool) -> bool {
    let limit = if others_down { STUCK_AFTER_ALL_DOWN } else { STUCK_AFTER };
    !loaded && !held && !reported && unheld_for >= limit
}

/// Whether this player's place goes out as dead (respawn_target; cross review of the merged batch): the switch on, this
/// player's own death pending (signal (b)) AND its death restart's go-home already ran in this load. A bare HP-floor mark
/// is not enough: in the Scion's normal scripted loss the host, held at 1 HP, can be marked by the first step's calls
/// for the GUEST's death before the guest's copy reads dead; sending "dead" then would make the held guest drop the
/// host's cutscene move ("the traveller is down") and stay spectating until the mark aged out (up to
/// [`OWN_DEATH_FRESH`]). Before its go-home runs the place goes out alive, as in build 22.
pub fn place_says_dead(switch_on: bool, own_death_pending: bool, restart_ran_this_load: bool) -> bool {
    switch_on && own_death_pending && restart_ran_this_load
}

// ---- 2026-12-08 (docs/plans/2026-12-08/01-guest-death-after-a-boss-kill.md, PORT item 143) --------------------------
//
// The guest death chain's stop byte and the respawn driver. Static analysis of 2.7.2.0 (read-only): the guest chain's
// steps `0x1405A7800`, `0x1405A7950` and `0x1405A7A50` (and the second copy's `0x1405A3D90`, `0x1405A3EE0`,
// `0x1405A3FE0`) return at once when the byte at the death object's owner +0xC (`[[rcx]+0xC]`) is not 0; the only writer
// of 1 in the Lua-event region is `BlockClear2` on its phantom branch. Build 24 keeps a phantom in the same load after a
// boss clear (boss_clear_stays), so that byte stays set and the guest's next death in that load stops after its 4042
// send (the Scion's forced death, 2026-12-08 G1).

/// The driver's trigger (a): this long after the chain's 4042 send with no step (normal 3.26-3.35 s).
pub const DRIVE_AFTER_4042: Duration = Duration::from_secs(5);
/// The driver's trigger (b): this long after the death began with no go-home (normal about 8.3 s), only while the
/// chain has sent no 4042 and none of its sends for [`SENDS_QUIET`] (a slow chain that still sends is running).
pub const DRIVE_AFTER_DEATH: Duration = Duration::from_secs(12);
/// Decision 5: an event trigger (c) acts only this long after the chain's 4042 send with no step (the YOU DIED is never
/// cut short). Review of spec 01: 3.5 s left 0.15-0.25 s over the normal 3.26-3.35 s gap, which the game's own
/// game-time timer can lose to a few slow frames; 4.5 s leaves over a second.
pub const TRIGGER_AFTER_4042: Duration = Duration::from_millis(4500);
/// Review of spec 01: once this death's step ran (the guest step's go-home is in it; the host step's comes later from
/// its functor), only a go-home still missing this long after the step counts as a stall (the host chain's whole run,
/// release to go-home, is 5.3-5.4 s live).
pub const DRIVE_AFTER_STEP: Duration = Duration::from_secs(8);
/// Trigger (b) waits until the chain's last send is this old.
pub const SENDS_QUIET: Duration = Duration::from_secs(5);
/// A driver step with no go-home and no load this long after it: the next step ([`next_fallback`]).
pub const FALLBACK_AFTER: Duration = Duration::from_secs(5);
/// The guest chain's Lua events (family 0x36) as this game sends them: 4063, 4090, 4042.
pub const CHAIN_IDS: [u32; 3] = [4063, 4090, 4042];

/// Why the driver finished a death.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveWhy {
    /// (a) The chain sent 4042 and no step came within [`DRIVE_AFTER_4042`].
    StalledAfter4042,
    /// (b) No go-home within [`DRIVE_AFTER_DEATH`] of the death's start (no 4042, the chain's sends quiet).
    NoStepIn12s,
    /// The death step ran and no go-home came within [`DRIVE_AFTER_STEP`] of it.
    NoGoHomeAfterStep,
    /// (c) A host rest or world reset.
    HostRested,
    /// (c) The host's "H|" story move.
    HostStoryMove,
    /// (c) The session ended.
    SessionEnded,
    /// (c) Every other player down or gone.
    PartnerGone,
}

impl DriveWhy {
    /// The words for the lines.
    pub fn text(self) -> &'static str {
        match self {
            DriveWhy::StalledAfter4042 => "4042 sent, no step after 5 s",
            DriveWhy::NoStepIn12s => "no go-home 12 s after the death began",
            DriveWhy::NoGoHomeAfterStep => "the death step ran, no go-home 8 s after it",
            DriveWhy::HostRested => "the host rested or reset the world",
            DriveWhy::HostStoryMove => "the host's story move",
            DriveWhy::SessionEnded => "the session ended",
            DriveWhy::PartnerGone => "every other player is down or gone",
        }
    }

    /// Whether this is an event trigger (c), which waits for the chain's 4042 send plus [`TRIGGER_AFTER_4042`].
    pub fn is_event(self) -> bool {
        !matches!(self, DriveWhy::StalledAfter4042 | DriveWhy::NoStepIn12s | DriveWhy::NoGoHomeAfterStep)
    }
}

/// What the death start does with the stop byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateClear {
    /// Write it back to 0 before the first step runs.
    Clear,
    /// Leave it (why, for P1).
    Leave(&'static str),
}

/// Decision 1: at this player's own death start, the stop byte read at the death object's owner +0xC (`None`:
/// unreadable) is cleared only on a Client with `boss_clear_stays` on and only from exactly 1. The host is never written
/// (its BlockClear2 branch never sets the byte); a byte other than 0 or 1 is not ours to touch.
pub fn gate_clear(client: bool, stays_on: bool, byte: Option<u8>) -> GateClear {
    match byte {
        None => GateClear::Leave("unreadable"),
        Some(b) if b > 1 => GateClear::Leave("not 0 or 1"),
        Some(0) => GateClear::Leave("already 0"),
        Some(_) if !client => GateClear::Leave("not a guest: log only"),
        Some(_) if !stays_on => GateClear::Leave("boss_clear_stays off: the game's own trip home rebuilds it"),
        Some(_) => GateClear::Clear,
    }
}

/// Research 2's fallback (the death window): a byte this death cleared is set back to 1 once this death's go-home ran
/// or this player is alive again, in the same load, while this player's character is there (not loading: review of
/// spec 01, the owner may be in a reload's teardown before the load sequence moves) and the byte still reads 0 (a load
/// or another writer since is left alone). The driver's own step does not end the window (decision 6's "otherwise":
/// the driver writes no byte).
pub fn restore_due(cleared: bool, same_load: bool, player_active: bool, window_over: bool, byte_now: Option<u8>) -> bool {
    cleared && same_load && player_active && window_over && byte_now == Some(0)
}

/// A step the driver can run from where the chain stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The phantom's death step `0x1405A9330` (r8 = 0).
    GuestStep,
    /// The host's death step `0x1405A8590`.
    HostStep,
    /// solo_rules' stay-in-the-host's-world reload through the go-home wrapper (a Client only).
    StayReload,
}

impl Step {
    pub fn text(self) -> &'static str {
        match self {
            Step::GuestStep => "guest step",
            Step::HostStep => "host step",
            Step::StayReload => "stay-in-session reload",
        }
    }
}

/// This player's own death as the driver sees it: times since the death began.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnDeathTrace {
    /// The chain's sends of 4063, 4090 and 4042 ([`CHAIN_IDS`], first of each).
    pub sends: [Option<Duration>; 3],
    /// The death step's entry (the guest or host step: the "0x1B" step after the chain's timer).
    pub step: Option<Duration>,
    /// The go-home that ran for this death, and its caller's rva.
    pub go_home: Option<(Duration, usize)>,
    /// A load came.
    pub loaded: bool,
    /// The driver acted: why, and when.
    pub driven: Option<(DriveWhy, Duration)>,
    /// The steps the driver ran, in order, and when the last one ran.
    pub tried: Vec<Step>,
    pub last_try: Option<Duration>,
    /// An event trigger (c) seen before it could act (remembered, decision 5), and when.
    pub noted: Option<(DriveWhy, Duration)>,
}

impl OwnDeathTrace {
    /// One of the chain's sends (family 0x36): the first of each id is kept.
    pub fn note_send(&mut self, id: u32, at: Duration) {
        if let Some(i) = CHAIN_IDS.iter().position(|c| *c == id) {
            self.sends[i].get_or_insert(at);
        }
    }

    /// The 4042 send.
    pub fn sent_4042(&self) -> Option<Duration> {
        self.sends[2]
    }

    /// The chain's newest send (any of [`CHAIN_IDS`]).
    pub fn last_send(&self) -> Option<Duration> {
        self.sends.iter().flatten().max().copied()
    }

    /// Whether the chain took a step within `quiet` before `now` (all since the death began): it is running, not stuck.
    pub fn moved_within(&self, quiet: Duration, now: Duration) -> bool {
        let steps = [self.last_send(), self.step, self.go_home.map(|(at, _)| at)];
        steps.into_iter().flatten().max().is_some_and(|at| now.saturating_sub(at) < quiet)
    }

    /// Whether this death is over for the driver (its go-home ran or a load came).
    pub fn finished(&self) -> bool {
        self.go_home.is_some() || self.loaded
    }

    /// P3: `4063 +{t}, 4090 +{t}, 4042 +{t}, 0x1B +{t}|none, go-home {rva}|none +{t}, driver no|{why}`.
    pub fn line(&self) -> String {
        let t = |d: Option<Duration>| d.map_or_else(|| "none".to_string(), |d| format!("+{:.2}", d.as_secs_f32()));
        let go = match self.go_home {
            Some((d, rva)) => format!("{rva:#x} +{:.2}", d.as_secs_f32()),
            None => "none".to_string(),
        };
        let driver = match self.driven {
            Some((why, d)) => {
                let tried: Vec<&str> = self.tried.iter().map(|s| s.text()).collect();
                format!("{} at +{:.2} ({})", why.text(), d.as_secs_f32(), tried.join(" -> "))
            }
            None => "no".to_string(),
        };
        format!(
            "4063 {}, 4090 {}, 4042 {}, 0x1B {}, go-home {go}, load {}, driver {driver}",
            t(self.sends[0]),
            t(self.sends[1]),
            t(self.sends[2]),
            t(self.step),
            if self.loaded { "yes" } else { "no" }
        )
    }
}

/// Whether the driver is due for this own death (`now`: since it began; HP at the floor or below and an own death in
/// this load are the caller's): not held, no go-home or load yet, not driven yet (once per death), no cutscene (and 1 s
/// after one: `cutscene_quiet_1s`), not loading, and:
/// - the death step already ran: only its go-home missing [`DRIVE_AFTER_STEP`] after it (review of spec 01: a running
///   chain is never overtaken, so the host step's pending go-home never gets a second one);
/// - 4042 sent, no step: (c) an event trigger (`trigger` now, or one remembered in `d.noted`) once 4042 is
///   [`TRIGGER_AFTER_4042`] old, else (a) once it is [`DRIVE_AFTER_4042`] old;
/// - no 4042 yet: (b) [`DRIVE_AFTER_DEATH`] since the death began with the chain's sends quiet for [`SENDS_QUIET`]
///   (decision 5: before 4042 only (b) applies).
pub fn driver_due(
    d: &OwnDeathTrace,
    now: Duration,
    held: bool,
    cutscene_quiet_1s: bool,
    loading: bool,
    trigger: Option<DriveWhy>,
) -> Option<DriveWhy> {
    if held || d.finished() || d.driven.is_some() || !cutscene_quiet_1s || loading {
        return None;
    }
    if let Some(s) = d.step {
        return (now >= s + DRIVE_AFTER_STEP).then_some(DriveWhy::NoGoHomeAfterStep);
    }
    if let Some(t) = d.sent_4042() {
        if now >= t + DRIVE_AFTER_4042 {
            return Some(DriveWhy::StalledAfter4042);
        }
        let event = trigger.filter(|w| w.is_event()).or(d.noted.map(|(w, _)| w));
        return event.filter(|_| now >= t + TRIGGER_AFTER_4042);
    }
    (now >= DRIVE_AFTER_DEATH && d.last_send().is_none_or(|s| now >= s + SENDS_QUIET)).then_some(DriveWhy::NoStepIn12s)
}

/// The first step the driver runs: a Client's guest step, else (the host, or no session) the host step.
pub fn first_step(client: bool) -> Step {
    if client { Step::GuestStep } else { Step::HostStep }
}

/// The next step after `tried` gave no go-home or load: on a Client guest step -> host step -> stay-in-session reload
/// -> none; elsewhere the host step alone (a host never runs the phantom's step, which leaves a session).
pub fn next_fallback(client: bool, tried: &[Step]) -> Option<Step> {
    let order: &[Step] = if client { &[Step::GuestStep, Step::HostStep, Step::StayReload] } else { &[Step::HostStep] };
    order.iter().copied().find(|s| !tried.contains(s))
}

/// Whether the driver's next step is due: driven, no go-home or load, and [`FALLBACK_AFTER`] since its last step.
pub fn fallback_due(d: &OwnDeathTrace, now: Duration) -> bool {
    d.driven.is_some() && !d.finished() && d.last_try.is_some_and(|t| now >= t + FALLBACK_AFTER)
}

/// Decision 5's remembered trigger: an event seen before it could act is kept (the first one) until it acts.
pub fn note_trigger(noted: Option<(DriveWhy, Duration)>, trigger: Option<DriveWhy>, now: Duration) -> Option<(DriveWhy, Duration)> {
    noted.or(trigger.filter(|w| w.is_event()).map(|w| (w, now)))
}

/// Whether a death step call is refused (decision 2): a step of ours (the driver's or a quiet release's) already reached
/// the game's step for this own death, this call is not ours, and it comes while this player's own death is still on
/// (review of spec 01: per death, not per load; a step for another player's death, or after this player is up again,
/// is never refused).
pub fn refuse_step(our_step_ran_this_death: bool, ours: bool, own_death_on: bool) -> bool {
    our_step_ran_this_death && !ours && own_death_on
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test 8: the host's death kick at HP 1 in a session.
    #[test]
    fn the_test_8_host_runs() {
        let restart = death_restart(0x5A_8CDD, [true, true], false);
        assert!(restart);
        assert!(!go_home_skip(true, true, true, false, restart));
        assert_eq!(run_reason(true, true, true, false, restart), "a death restart");
        // Build 22's rule (no death restart): skipped.
        assert!(go_home_skip(true, true, true, false, false));
    }

    #[test]
    fn the_phantom_death_site_runs() {
        let restart = death_restart(0x5A_93CD, [true, true], false);
        assert!(restart);
        assert!(!go_home_skip(true, true, true, false, restart));
    }

    #[test]
    fn a_boss_clear_go_home_of_a_living_guest_is_still_skipped() {
        let restart = death_restart(BOSS_CLEAR_RET_RVA, [true, true], false);
        assert!(!restart);
        assert!(go_home_skip(true, true, true, false, restart));
        // Not even with a stray own-death mark: the boss-clear handler is never a death restart.
        assert!(!death_restart(BOSS_CLEAR_RET_RVA, [true, true], true));
        assert!(go_home_skip(true, true, true, false, death_restart(BOSS_CLEAR_RET_RVA, [true, true], true)));
    }

    #[test]
    fn the_own_death_signal_runs_without_a_charted_site() {
        assert!(death_restart(0x12_3456, [true, true], true));
        assert!(death_restart(0x12_3456, [false, false], true));
        assert!(!death_restart(0x12_3456, [true, true], false));
        assert!(!go_home_skip(true, true, true, false, death_restart(0x12_3456, [true, true], true)));
    }

    #[test]
    fn a_dead_player_and_the_solo_case_run_as_today() {
        // Dead: never skipped, whatever the signals.
        assert!(!go_home_skip(true, true, false, false, false));
        assert_eq!(run_reason(true, true, false, false, false), "dead");
        // Out of a session: never skipped.
        assert!(!go_home_skip(true, false, true, false, false));
        assert_eq!(run_reason(true, false, true, false, false), "not in a session");
        // Not armed, a pseudo-multiplayer trip: as today.
        assert!(!go_home_skip(false, true, true, false, false));
        assert_eq!(run_reason(false, true, true, false, false), "not armed");
        assert!(!go_home_skip(true, true, true, true, false));
        assert_eq!(run_reason(true, true, true, true, false), "pseudo-multiplayer trip");
    }

    #[test]
    fn sites_off_after_a_failed_check_leave_only_the_own_death_signal() {
        for site in DEATH_SITE_RVAS {
            assert!(is_death_site(site, [true, true]));
            assert!(!is_death_site(site, [false, false]));
            assert!(!death_restart(site, [false, false], false));
            assert!(death_restart(site, [false, false], true));
        }
        // The function entries are not return addresses.
        for f in DEATH_SITE_FN_RVAS {
            assert!(!is_death_site(f, [true, true]));
        }
    }

    /// Review of spec 03 (finding 1): boss_rules hooks the phantom death go-home's entry; one site failing its check
    /// never turns the other off (the host's death kick is still a death restart), and the check names what failed.
    #[test]
    fn one_failed_site_leaves_the_other() {
        assert!(is_death_site(DEATH_SITE_RVAS[0], [true, false]));
        assert!(!is_death_site(DEATH_SITE_RVAS[1], [true, false]));
        assert!(!is_death_site(DEATH_SITE_RVAS[0], [false, true]));
        assert!(is_death_site(DEATH_SITE_RVAS[1], [false, true]));
        // Test 9 row 4: the guest dead and held (other_dead), the host at the floor: signal (b) is not set, (a) runs it.
        assert!(!own_death_start(Some(1), true, true));
        assert!(death_restart(DEATH_SITE_RVAS[0], [true, false], false));
        assert!(!go_home_skip(true, true, true, false, death_restart(DEATH_SITE_RVAS[0], [true, false], false)));
        assert_eq!(site_check_failure(true, true), None);
        assert_eq!(site_check_failure(false, true), Some("call"));
        assert_eq!(site_check_failure(false, false), Some("call"));
        assert_eq!(site_check_failure(true, false), Some("entry"));
    }

    #[test]
    fn a_death_warp_is_not_a_living_trip() {
        assert!(warp_is_living_trip(true, false));
        assert!(!warp_is_living_trip(true, true));
        assert!(!warp_is_living_trip(false, true));
        assert!(!warp_is_living_trip(false, false));
    }

    #[test]
    fn death_move_table() {
        for host in [true, false] {
            for map in [true, false] {
                for beaten in [true, false] {
                    for story in [true, false] {
                        let want = if !map || !story {
                            DeathMove::None
                        } else if host {
                            DeathMove::HostStory
                        } else if beaten {
                            DeathMove::GuestStory
                        } else {
                            DeathMove::None
                        };
                        assert_eq!(death_move(host, map, beaten, story), want, "host {host} map {map} beaten {beaten} story {story}");
                    }
                }
            }
        }
        // Test 8's host (HP-floor death in the Chapel, after the win): the story's move.
        assert_eq!(death_move(true, true, true, true), DeathMove::HostStory);
        // A host's death in the Chapel with no story move set (the revisit): a plain death.
        assert_eq!(death_move(true, true, true, false), DeathMove::None);
    }

    #[test]
    fn the_normal_scripted_loss_still_holds_the_guest() {
        // The Scion not beaten: held, with or without the story move.
        assert!(guest_held(true, false, true, true));
        assert!(guest_held(true, false, false, true));
        // Outside a scripted-loss map: as today.
        assert!(guest_held(false, true, true, true));
        // The host's side never changes here.
        assert!(guest_held(true, true, true, false));
    }

    #[test]
    fn a_guest_jump_after_a_win_is_not_held() {
        assert!(!guest_held(true, true, true, true));
        // Without its own story move (the game did not move it on): held as today.
        assert!(guest_held(true, true, false, true));
    }

    #[test]
    fn only_this_players_own_death_starts_the_mark() {
        // Dead: its own, anywhere.
        assert!(own_death_start(Some(0), false, false));
        assert!(own_death_start(Some(-5), true, false));
        // At the floor, nobody else dead, the world owner in a scripted-loss map: its own (test 8's host).
        assert!(own_death_start(Some(1), false, true));
        // At the floor with another player dead: that player's (signal (a) still covers the kick).
        assert!(!own_death_start(Some(1), true, true));
        // Above the floor: never (test 8's guest at full HP during the host's fall; a call right after a load).
        assert!(!own_death_start(Some(396), false, true));
        assert!(!own_death_start(Some(2), false, true));
        assert!(!own_death_start(None, false, true));
    }

    /// Review of spec 03 (finding 5): the floor counts only where it exists. A guest (or a player outside a scripted-loss
    /// map) at 1 HP while another player's death starts is not marked (its HostDead go-home stays skipped, its place
    /// stays "alive").
    #[test]
    fn a_living_player_at_one_hp_elsewhere_is_not_marked() {
        assert!(!own_death_start(Some(1), false, false));
        assert!(!own_death_start(Some(HP_FLOOR), false, false));
        // Its own real death still counts.
        assert!(own_death_start(Some(0), false, false));
    }

    /// Review of spec 03 (finding 2): test 8's G1 order. The host's fall made the guest's own event set the respawn
    /// point (and 10010030) at G 05:52:30.80; the event killed the guest at 05:52:33.25 (0 HP), with the host at 1 HP.
    /// The story came 2.45 s before the guest's own death: not its own move, so the death is held (build 22) and the
    /// host's "H|" releases it quietly. A guest's own jump (its death and its story move together) is not held.
    #[test]
    fn the_host_fall_kill_of_a_guest_is_held() {
        let t0 = std::time::Instant::now();
        let killed = t0 + Duration::from_millis(2450);
        let own = story_came_with_own_death(Some(t0), Some(killed));
        assert!(!own);
        assert!(guest_held(true, true, own, true));
        // Its own jump: HP 0 first, the story within a frame or two.
        let jump = story_came_with_own_death(Some(t0 + Duration::from_millis(16)), Some(t0));
        assert!(jump);
        assert!(!guest_held(true, true, jump, true));
        assert!(story_came_with_own_death(Some(t0), Some(t0 + STORY_LEAD)));
        // A held guest whose event ran much later (at the host's fall): not its own move either.
        assert!(!story_came_with_own_death(Some(t0 + Duration::from_secs(20)), Some(t0)));
        // Nothing seen: no move.
        assert!(!story_came_with_own_death(None, Some(t0)));
        assert!(!story_came_with_own_death(Some(t0), None));
    }

    #[test]
    fn calls_close_together_are_one_sequence() {
        assert!(new_sequence(None));
        assert!(!new_sequence(Some(Duration::from_millis(17))));
        assert!(!new_sequence(Some(SEQUENCE_GAP)));
        assert!(new_sequence(Some(SEQUENCE_GAP + Duration::from_millis(1))));
    }

    #[test]
    fn the_own_death_mark_holds_in_its_load_while_fresh() {
        assert!(own_death_pending(Some(3), 3, Some(Duration::from_secs(5))));
        // The next load clears it.
        assert!(!own_death_pending(Some(3), 4, Some(Duration::from_secs(1))));
        // None set (also before the first load).
        assert!(!own_death_pending(None, 0, Some(Duration::from_secs(1))));
        assert!(own_death_pending(Some(0), 0, Some(Duration::from_secs(1))));
        // Stale.
        assert!(!own_death_pending(Some(3), 3, Some(OWN_DEATH_FRESH + Duration::from_secs(1))));
        assert!(!own_death_pending(Some(3), 3, None));
    }

    #[test]
    fn the_story_move_is_set_by_a_change_in_this_load() {
        // Test 8's host: 0 at the load, 10012020 at the Chapel grace, 18002020 at the fall.
        assert!(story_set(18_002_020, 0, 18_002_020));
        assert!(!story_set(10_012_020, 0, 18_002_020));
        // Already the post-loss grace at the load (a revisit after resting there): not this load's move.
        assert!(!story_set(18_002_020, 18_002_020, 18_002_020));
        // No grace charted for the map.
        assert!(!story_set(0, 5, 0));
    }

    #[test]
    fn the_charted_sites_read_as_calls_of_the_wrapper() {
        // 2.7.2.0's bytes: E8 73 D7 FE FF before 0x1405A8CDD, E8 83 D0 FE FF before 0x1405A93CD.
        let base = 0x1_4000_0000usize;
        assert!(site_calls_go_home(0xE8, base + 0x5A_8CDD, 0xFFFE_D773u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(site_calls_go_home(0xE8, base + 0x5A_93CD, 0xFFFE_D083u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(!site_calls_go_home(0xE9, base + 0x5A_93CD, 0xFFFE_D083u32 as i32, base + GO_HOME_WRAPPER_RVA));
        assert!(!site_calls_go_home(0xE8, base + 0x5A_93CD, 0, base + GO_HOME_WRAPPER_RVA));
    }

    #[test]
    fn the_watchdog_fires_once_after_ten_unheld_seconds() {
        assert!(stuck_due(STUCK_AFTER, false, false, false, false));
        assert!(!stuck_due(STUCK_AFTER - Duration::from_millis(1), false, false, false, false));
        assert!(!stuck_due(STUCK_AFTER, true, false, false, false));
        assert!(!stuck_due(STUCK_AFTER, false, true, false, false));
        assert!(!stuck_due(STUCK_AFTER, false, false, true, false));
    }

    /// Spec 2026-12-07c/05 decision 8: with every other player down the stuck line waits 20 s (G4's guest went home
    /// through "everyone is down" 10.6 s after its death).
    #[test]
    fn the_watchdog_waits_20_s_when_everyone_is_down() {
        assert!(!stuck_due(STUCK_AFTER, false, false, false, true));
        assert!(!stuck_due(Duration::from_millis(10_600), false, false, false, true));
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN - Duration::from_millis(1), false, false, false, true));
        assert!(stuck_due(STUCK_AFTER_ALL_DOWN, false, false, false, true));
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN, false, false, true, true), "once per death");
        assert!(!stuck_due(STUCK_AFTER_ALL_DOWN, true, false, false, true), "a load ends it");
    }

    /// Cross review: a stray HP-floor mark (the host at 1 HP in the Scion's normal loss, marked by the first step's
    /// calls for the guest's death) never sends the host's place as dead; the real death restart does once its
    /// go-home ran in this load; the switch off is build 22 (always alive).
    #[test]
    fn a_bare_floor_mark_does_not_send_the_place_as_dead() {
        assert!(!place_says_dead(true, true, false), "the normal scripted loss: marked, no restart ran");
        assert!(place_says_dead(true, true, true), "the host's fall: its restart's go-home ran");
        assert!(!place_says_dead(true, false, true), "the mark expired or a new load");
        assert!(!place_says_dead(false, true, true), "death_restart_runs off: build 22");
    }

    // ---- 2026-12-08 (spec 01, PORT item 143) ----

    #[test]
    fn the_stop_byte_is_cleared_only_on_a_client_with_stays_on() {
        assert_eq!(gate_clear(true, true, Some(1)), GateClear::Clear);
        assert!(matches!(gate_clear(false, true, Some(1)), GateClear::Leave(_)), "the host only logs");
        assert!(matches!(gate_clear(true, false, Some(1)), GateClear::Leave(_)), "boss_clear_stays off");
        assert!(matches!(gate_clear(false, false, Some(1)), GateClear::Leave(_)));
        assert_eq!(gate_clear(true, true, Some(0)), GateClear::Leave("already 0"));
    }

    #[test]
    fn a_byte_other_than_0_or_1_is_left() {
        assert_eq!(gate_clear(true, true, Some(2)), GateClear::Leave("not 0 or 1"));
        assert_eq!(gate_clear(true, true, Some(0xFF)), GateClear::Leave("not 0 or 1"));
        assert_eq!(gate_clear(true, true, None), GateClear::Leave("unreadable"));
    }

    #[test]
    fn a_cleared_byte_is_set_back_only_after_its_death_in_the_same_load() {
        assert!(restore_due(true, true, true, true, Some(0)));
        assert!(!restore_due(false, true, true, true, Some(0)), "not cleared by this death");
        assert!(!restore_due(true, false, true, true, Some(0)), "a load came");
        assert!(!restore_due(true, true, false, true, Some(0)), "loading: the owner may be in teardown");
        assert!(!restore_due(true, true, true, false, Some(0)), "the death still runs");
        assert!(!restore_due(true, true, true, true, Some(1)), "someone set it already");
        assert!(!restore_due(true, true, true, true, None), "unreadable");
    }

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    /// G1's stall: 4063 at +0, 4090 at +1.47, 4042 at +4.82, then nothing.
    fn g1() -> OwnDeathTrace {
        let mut d = OwnDeathTrace::default();
        d.note_send(4063, secs(0.0));
        d.note_send(4090, secs(1.47));
        d.note_send(4042, secs(4.82));
        d
    }

    #[test]
    fn the_driver_is_due_after_4042_with_no_0x1b() {
        let d = g1();
        assert_eq!(driver_due(&d, secs(9.81), false, true, false, None), None);
        assert_eq!(driver_due(&d, secs(9.83), false, true, false, None), Some(DriveWhy::StalledAfter4042));
        // A normal chain: the step 3.3 s after 4042, its go-home.
        let mut ok = g1();
        ok.step = Some(secs(8.1));
        assert_eq!(driver_due(&ok, secs(10.0), false, true, false, None), None);
        ok.go_home = Some((secs(8.1), 0x5A_93CD));
        assert_eq!(driver_due(&ok, secs(30.0), false, true, false, None), None);
        // The first of each send is kept; another id is ignored.
        let mut d2 = g1();
        d2.note_send(4042, secs(20.0));
        d2.note_send(4079, secs(1.0));
        assert_eq!(d2.sent_4042(), Some(secs(4.82)));
    }

    #[test]
    fn the_driver_is_due_12_s_after_the_death() {
        let d = OwnDeathTrace::default();
        assert_eq!(driver_due(&d, DRIVE_AFTER_DEATH - Duration::from_millis(1), false, true, false, None), None);
        assert_eq!(driver_due(&d, DRIVE_AFTER_DEATH, false, true, false, None), Some(DriveWhy::NoStepIn12s));
        // Out of a session (no sends): the same.
        assert_eq!(driver_due(&d, secs(15.0), false, true, false, None), Some(DriveWhy::NoStepIn12s));
    }

    #[test]
    fn a_host_rest_or_session_end_drives_only_after_4042_and_4_5_s() {
        let d = g1();
        for why in [DriveWhy::HostRested, DriveWhy::HostStoryMove, DriveWhy::SessionEnded, DriveWhy::PartnerGone] {
            assert_eq!(driver_due(&d, secs(8.33), false, true, false, Some(why)), None, "{why:?} 3.5 s after 4042: the step may be late");
            assert_eq!(driver_due(&d, secs(9.31), false, true, false, Some(why)), None, "{why:?} inside the margin");
            assert_eq!(driver_due(&d, secs(9.33), false, true, false, Some(why)), Some(why), "{why:?}");
        }
        // The timed triggers are not events.
        assert!(!DriveWhy::StalledAfter4042.is_event());
        assert!(!DriveWhy::NoStepIn12s.is_event());
        assert!(!DriveWhy::NoGoHomeAfterStep.is_event());
        assert_eq!(driver_due(&d, secs(9.33), false, true, false, Some(DriveWhy::NoStepIn12s)), None);
    }

    #[test]
    fn a_trigger_before_4042_waits() {
        // A rest at +2 s: no 4042 yet, nothing acts; remembered, it acts at 4042 + 4.5 s.
        let mut d = OwnDeathTrace::default();
        d.note_send(4063, secs(0.0));
        d.noted = note_trigger(d.noted, Some(DriveWhy::HostRested), secs(2.0));
        assert_eq!(d.noted, Some((DriveWhy::HostRested, secs(2.0))));
        assert_eq!(driver_due(&d, secs(2.0), false, true, false, None), None);
        d.note_send(4042, secs(4.82));
        assert_eq!(driver_due(&d, secs(9.0), false, true, false, None), None);
        assert_eq!(driver_due(&d, secs(9.33), false, true, false, None), Some(DriveWhy::HostRested));
        // The first trigger is kept.
        assert_eq!(note_trigger(d.noted, Some(DriveWhy::SessionEnded), secs(3.0)), Some((DriveWhy::HostRested, secs(2.0))));
        assert_eq!(note_trigger(None, Some(DriveWhy::NoStepIn12s), secs(3.0)), None);
        assert_eq!(note_trigger(None, None, secs(3.0)), None);
        // With no 4042 ever, only (b) applies.
        let late = OwnDeathTrace { noted: Some((DriveWhy::SessionEnded, secs(1.0))), ..OwnDeathTrace::default() };
        assert_eq!(driver_due(&late, secs(11.0), false, true, false, None), None);
        assert_eq!(driver_due(&late, secs(12.0), false, true, false, None), Some(DriveWhy::NoStepIn12s));
    }

    #[test]
    fn never_while_held_in_a_cutscene_or_loading() {
        let d = g1();
        let late = secs(30.0);
        assert_eq!(driver_due(&d, late, true, true, false, None), None, "held");
        assert_eq!(driver_due(&d, late, false, false, false, None), None, "a cutscene or within 1 s of one");
        assert_eq!(driver_due(&d, late, false, true, true, None), None, "loading");
        let mut loaded = g1();
        loaded.loaded = true;
        assert_eq!(driver_due(&loaded, late, false, true, false, None), None, "a load came");
        assert_eq!(driver_due(&d, late, false, true, false, None), Some(DriveWhy::StalledAfter4042));
    }

    #[test]
    fn once_per_death() {
        let mut d = g1();
        assert!(driver_due(&d, secs(10.0), false, true, false, None).is_some());
        d.driven = Some((DriveWhy::StalledAfter4042, secs(10.0)));
        d.tried.push(Step::GuestStep);
        d.last_try = Some(secs(10.0));
        assert_eq!(driver_due(&d, secs(30.0), false, true, false, Some(DriveWhy::SessionEnded)), None);
        // Its fallbacks come 5 s apart while nothing came.
        assert!(!fallback_due(&d, secs(14.9)));
        assert!(fallback_due(&d, secs(15.0)));
        d.go_home = Some((secs(12.0), 0x5A_93CD));
        assert!(!fallback_due(&d, secs(20.0)), "the go-home came");
        assert!(!fallback_due(&OwnDeathTrace::default(), secs(20.0)), "never driven");
        // A late game step after ours for this death is refused; our own calls pass; another death's step passes.
        assert!(refuse_step(true, false, true));
        assert!(!refuse_step(true, true, true));
        assert!(!refuse_step(false, false, true));
        assert!(!refuse_step(true, false, false), "this player is up again, or the step is another player's death");
        assert!(d.line().contains("driver 4042 sent, no step after 5 s"));
        assert!(d.line().contains("go-home 0x5a93cd +12.00"));
        assert!(g1().line().contains("0x1B none, go-home none, load no, driver no"));
    }

    #[test]
    fn a_running_step_is_never_overtaken() {
        // The game's step ran 3.3 s after 4042 (the host step's go-home comes later from its functor).
        let mut d = g1();
        d.step = Some(secs(8.12));
        for why in [None, Some(DriveWhy::PartnerGone), Some(DriveWhy::HostRested)] {
            assert_eq!(driver_due(&d, secs(9.33), false, true, false, why), None, "an event trigger after the step");
            assert_eq!(driver_due(&d, secs(12.0), false, true, false, why), None, "(b) after the step");
        }
        d.noted = Some((DriveWhy::PartnerGone, secs(3.0)));
        assert_eq!(driver_due(&d, secs(16.1), false, true, false, None), None);
        assert_eq!(driver_due(&d, secs(16.12), false, true, false, None), Some(DriveWhy::NoGoHomeAfterStep));
        d.go_home = Some((secs(9.0), 0x5A_8CDD));
        assert_eq!(driver_due(&d, secs(30.0), false, true, false, None), None, "its go-home came");
    }

    #[test]
    fn a_slow_chain_that_still_sends_is_not_cut_into() {
        // 4042 at +8.5 (a slow chain): (b) does not act at 12 s; (a) acts at 4042 + 5 s.
        let mut d = OwnDeathTrace::default();
        d.note_send(4063, secs(0.0));
        d.note_send(4090, secs(4.0));
        d.note_send(4042, secs(8.5));
        assert_eq!(driver_due(&d, secs(12.0), false, true, false, None), None);
        assert_eq!(driver_due(&d, secs(12.9), false, true, false, Some(DriveWhy::SessionEnded)), None, "4042 + 4.4 s");
        assert_eq!(driver_due(&d, secs(13.0), false, true, false, Some(DriveWhy::SessionEnded)), Some(DriveWhy::SessionEnded));
        assert_eq!(driver_due(&d, secs(13.5), false, true, false, None), Some(DriveWhy::StalledAfter4042));
        // No 4042 yet but a send at +9: (b) waits for the sends to be quiet 5 s.
        let mut s = OwnDeathTrace::default();
        s.note_send(4063, secs(0.0));
        s.note_send(4090, secs(9.0));
        assert_eq!(s.last_send(), Some(secs(9.0)));
        assert_eq!(driver_due(&s, secs(12.0), false, true, false, None), None);
        assert_eq!(driver_due(&s, secs(13.9), false, true, false, None), None);
        assert_eq!(driver_due(&s, secs(14.0), false, true, false, None), Some(DriveWhy::NoStepIn12s));
    }

    #[test]
    fn fallback_order_guest_host_stay() {
        assert_eq!(first_step(true), Step::GuestStep);
        assert_eq!(first_step(false), Step::HostStep);
        assert_eq!(next_fallback(true, &[]), Some(Step::GuestStep));
        assert_eq!(next_fallback(true, &[Step::GuestStep]), Some(Step::HostStep));
        assert_eq!(next_fallback(true, &[Step::GuestStep, Step::HostStep]), Some(Step::StayReload));
        assert_eq!(next_fallback(true, &[Step::GuestStep, Step::HostStep, Step::StayReload]), None);
        // The host (or no session): its own step only.
        assert_eq!(next_fallback(false, &[]), Some(Step::HostStep));
        assert_eq!(next_fallback(false, &[Step::HostStep]), None);
    }
}
