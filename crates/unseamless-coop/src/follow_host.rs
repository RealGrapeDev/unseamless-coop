//! Fork (2026-12-03): what moves the host moves the guest. Owner: "We need to make sure that if it happens to the host,
//! it happens to the guest. It seems like we are running into this issue a lot. Are these special cases with the
//! grafted scion? Or can this be a broader fix rather than a targeted one. If the host gets the new location after the
//! scion, the guest should follow as well".
//!
//! The ways the host's game moves the host, from static analysis of 2.7.2.0 and the test 2 logs (notes in
//! docs/FOLLOW-HOST-PLAN.md):
//! - a warp: every trip goes through the warp core `0x1405F8E70` (fast travel from WarpNextStage_Bonfire
//!   `0x140596470`, the go-home wrapper `0x140596450`, the scripted warps). travel.rs sends each one; a fast travel
//!   keeps its prompt, any other warp of the living host is taken along by a living guest (`follow_host_warps`);
//! - a move with no load: a cutscene that ends with the player somewhere else. Test 2: the Grafted Scion's scripted
//!   loss played cutscene 10010000 and then 60430000 back to back, and the host stood in the Stranded Graveyard (m18)
//!   with no load and no warp. Only the game's cutscene sync (packet 0x68) carried the guest's character along, and
//!   only because that guest was in the same place. This module watches for it on every living player: the place
//!   before a cutscene is compared with the place once it has ended (no load in between); a move of more than
//!   [`MOVE_MIN`] or into another map is sent ([`KIND_MOVED`]). A living guest that is still elsewhere once its own
//!   cutscene has ended is warped there (travel::warp_to_place); a dead player's held death follows quietly.
//!   Live switch `follow_host_moves`;
//! - a death respawn: not followed by the living (a dead host goes back to the living players instead:
//!   respawn_target, `respawn_near_living`).
//!
//! 2026-12-07b (live switch `death_move_follows`, docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item
//! 122): a death restart that is the story's move ([`story_move_due`]: the host's in a scripted-loss map, solo_rules'
//! go-home gate; a guest's own after a Scion win, boss_rules) is reported once the load after it has finished with this
//! player active ([`KIND_MOVED`], "H|" or "G|" with the live place): a living guest follows the host's, a held guest is
//! released there (build 21's paths); a guest's own tells the host ([`on_moved`]: "{name} has moved on to {place}").
//!
//! A held death and a trip (boss_rules): when a living player starts a trip or is moved, its last place is dropped
//! (respawn_target), and the hold no longer ends after [`TRIP_WAIT`] of that player missing; once its place in the new
//! map has arrived, the dead player respawns there with no YOU DIED (the owner's rule: "the you died shouldnt show for
//! the new host game moves script"). Live switch `respawn_near_living`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};

use crate::respawn_target::Spot;

/// Progress kind: this player was moved without a load (`who` = its new place, as respawn_target's KIND_SPOT).
pub const KIND_MOVED: u8 = 27;

/// A move shorter than this within the same map is not one (a boss intro places the player a few metres on).
const MOVE_MIN: f32 = 40.0;
/// The place is read this long after the cutscene ended (the character settles on the ground).
const SETTLE: Duration = Duration::from_millis(1500);
/// ... and given up this long after it (no place readable: dead, or loading).
const SETTLE_MAX: Duration = Duration::from_secs(10);
/// The place before a cutscene is sampled this often.
const SAMPLE_EVERY: Duration = Duration::from_millis(500);
/// A held death waits this long for a traveller's new place.
const TRIP_WAIT: Duration = Duration::from_secs(60);
/// A traveller's place counts as its new one after this long even in the map it left (a trip inside one map).
const ARRIVE_ANYWAY: Duration = Duration::from_secs(15);
/// A living guest moves to a moved player only once no cutscene of its own has played for this long ...
const FOLLOW_QUIET: Duration = Duration::from_secs(1);
/// ... and gives up after this long.
const FOLLOW_MAX: Duration = Duration::from_secs(30);

static SEQ: AtomicU32 = AtomicU32::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);

/// 2026-12-07b: a story move is given up this long after it was due with no load, or after the load with no place.
const STORY_WAIT: Duration = Duration::from_secs(60);

/// A death restart that is the story's move, reported after the next load (2026-12-07b).
struct StoryMove {
    /// The load it was due in, this player's block then, its role ("H" host, "G" guest) and when it was due.
    load: u32,
    from: u32,
    role: &'static str,
    at: Instant,
    /// When a later load was first seen finished.
    loaded_at: Option<Instant>,
}

static STORY: Mutex<Option<StoryMove>> = Mutex::new(None);
/// The host's "moved on" message: the last (sender, this game's load) it was shown for (once per move).
static STORY_SHOWN: Mutex<Option<(u64, u32)>> = Mutex::new(None);
/// Review of spec 03: the load (+ 1; 0 = none) in which this host's own death restart was the story's move.
static HOST_STORY_LOAD: AtomicU32 = AtomicU32::new(0);

/// 2026-12-07b: this player's death restart is the story's move (solo_rules' go-home gate for the host, boss_rules for a
/// guest's own move after a Scion win): remembered with the current load and the role; reported by [`tick`] once a later
/// load has finished with this player active. Outside a session nothing is remembered.
pub fn story_move_due() {
    let role = match lobby() {
        Some(LobbyState::Host) => "H",
        Some(LobbyState::Client) => "G",
        _ => return,
    };
    let load = crate::world_load::seq();
    if role == "H" {
        HOST_STORY_LOAD.store(load.wrapping_add(1), Ordering::Relaxed);
    }
    let from = crate::boss_rules::own_block().unwrap_or(0);
    if let Ok(mut s) = STORY.lock() {
        *s = Some(StoryMove { load, from, role, at: Instant::now(), loaded_at: None });
    }
    log::info!("follow_host: this player's death restart is the story's move ({role}) — its place is sent after the load");
}

/// What a due story move does this frame (pure): wait, give up (why), or report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoryStep {
    Wait,
    GiveUp(&'static str),
    Report,
}

/// [`StoryStep`] from the facts: `loaded` (a later load has finished), `due_for` (since it was due), `loaded_for` (since
/// the load was first seen finished), `place` (this player's live place is readable), `session`.
fn story_step(loaded: bool, due_for: Duration, loaded_for: Option<Duration>, place: bool, session: bool) -> StoryStep {
    if !session {
        StoryStep::GiveUp("not in a session any more")
    } else if !loaded {
        if due_for > STORY_WAIT { StoryStep::GiveUp("no load came") } else { StoryStep::Wait }
    } else if place {
        StoryStep::Report
    } else if loaded_for.is_some_and(|d| d > STORY_WAIT) {
        StoryStep::GiveUp("no place after the load")
    } else {
        StoryStep::Wait
    }
}

/// The story move's report, once (tick).
fn report_story_move() {
    let Ok(mut guard) = STORY.lock() else { return };
    let Some(m) = guard.as_mut() else { return };
    let loaded = crate::world_load::seq() != m.load;
    if loaded && m.loaded_at.is_none() {
        m.loaded_at = Some(Instant::now());
    }
    let place = if loaded { live_place() } else { None };
    match story_step(loaded, m.at.elapsed(), m.loaded_at.map(|t| t.elapsed()), place.is_some(), lobby().is_some()) {
        StoryStep::Wait => {}
        StoryStep::GiveUp(why) => {
            guard.take();
            log::info!("follow_host: the story's move was not sent: {why}");
        }
        StoryStep::Report => {
            let Some(m) = guard.take() else { return };
            drop(guard);
            let Some((block, pos, yaw)) = place else { return };
            let grace = crate::patch::field::<u32>(crate::grace_watch::game_man(), 0xb60);
            let spot = Spot { block, pos, rot: [0.0, yaw, 0.0], grace, alive: true, fight: crate::boss_rules::fight_on() };
            log::info!(
                "follow_host: this player's death restart was the story's move: block {:#x} -> {:#x} ({:.1}, {:.1}, {:.1}) — {}",
                m.from,
                block,
                pos[0],
                pos[1],
                pos[2],
                if m.role == "H" { "the others follow" } else { "the host is told" }
            );
            crate::progress::report(KIND_MOVED, SEQ.fetch_add(1, Ordering::Relaxed), format!("{}|{}", m.role, crate::respawn_target::encode(&spot)));
        }
    }
}

/// Whether a moved player's place is a scripted loss's story destination (its map and post-loss grace), the host's
/// message's test for a guest's "G|" move (a build 22 guest's cutscene move to the same place reads the same).
fn story_spot(spot: &Spot) -> bool {
    crate::boss_rules::SCRIPTED_LOSS_STORY.iter().any(|(from, _, grace)| {
        spot.grace == *grace
            && crate::boss_rules::SCRIPTED_LOSS_MOVES.iter().any(|(f, to)| f == from && *to == spot.block)
    })
}

/// The host tells its player once per guest move: `prev` the last (sender, load) shown.
fn story_message_due(prev: Option<(u64, u32)>, from: u64, load: u32) -> bool {
    prev != Some((from, load))
}

/// Review of spec 03 (finding 2): this host's own story move was due in this load or the one before it (`own`: that
/// load + 1, 0 = none): a guest's move to the same place then followed the host, and the host is not told "moved on".
fn host_moved_first(own: u32, load: u32) -> bool {
    own != 0 && load.wrapping_sub(own.wrapping_sub(1)) <= 1
}

/// The host's message for a guest's own story move (owner decision 6), once per move.
fn tell_host(from: u64, spot: &Spot) {
    if !crate::solo_rules::live_death_move_follows() || lobby() != Some(LobbyState::Host) || !story_spot(spot) {
        return;
    }
    let load = crate::world_load::seq();
    if host_moved_first(HOST_STORY_LOAD.load(Ordering::Relaxed), load) {
        log::info!("follow_host: a guest's move to block {:#x} came after this host's own story move — no message", spot.block);
        return;
    }
    let due = STORY_SHOWN.lock().ok().is_some_and(|mut s| {
        let due = story_message_due(*s, from, load);
        *s = Some((from, load));
        due
    });
    if !due {
        return;
    }
    let name = crate::revive_players::name_of_player(from).unwrap_or_else(|| "Your partner".to_string());
    let place = crate::travel::grace_place(spot.block, spot.grace).unwrap_or_else(|| "the next area".to_string());
    log::info!("follow_host: a guest moved on by itself to block {:#x} (grace {}) — the host is told", spot.block, spot.grace);
    crate::coop_messages::show_logged_as(&format!("{name} has moved on to {place}"), &format!("a guest has moved on to {place}"));
}

fn log_some() -> bool {
    LOGS.fetch_add(1, Ordering::Relaxed) < 200
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .filter(|l| matches!(l, LobbyState::Host | LobbyState::Client))
}

// ---------------------------------------------------------------------------------------------------------------
// Places: comparable across the open world's map tiles.

/// How far apart two places are (`None`: different maps, not comparable): the open world's tiles share one grid
/// (moved into core with `grid` by spec 2026-12-08/08, which reuses them for Melina's block bridge).
fn apart(a: (u32, [f32; 3]), b: (u32, [f32; 3])) -> Option<f32> {
    unseamless_core::melina_mirror::apart(a, b)
}

fn moved(before: (u32, [f32; 3]), after: (u32, [f32; 3])) -> bool {
    apart(before, after).is_none_or(|d| d > MOVE_MIN)
}

/// This player's live place: `PlayerIns.current_block_id` (a level-00 block) and `block_position` (local to it, as the
/// home slots hold it), refreshed by the game every frame (`0x14065B1B0`, docs/PORT-2.7.2.0.md item 16). The replay
/// recorder's last safe spot (grace_watch::own_spot) can lag behind a move with no load. Alive and active only.
/// 2026-12-05 (`fight_needs_boss_here`): alive is HP > 0 and no held death (boss_rules::alive_for_places); build 19's
/// held guest sent its cutscene move as a living one at 0 HP with the death flag clear.
pub(crate) fn live_place() -> Option<(u32, [f32; 3], f32)> {
    use fromsoftware_shared::Subclass;
    let rule = crate::solo_rules::live_fight_needs_boss_here().then(crate::boss_rules::alive_for_places);
    crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|wcm| {
        wcm.main_player.as_ref().and_then(|p| {
            let player = &**p;
            let c = player.superclass();
            (c.chr_flags1c8.is_active() && rule.unwrap_or_else(|| !c.chr_flags1c5.death_flag())).then(|| {
                let bp = &player.block_position;
                (i32::from(player.current_block_id) as u32, [bp.x, bp.y, bp.z], bp.yaw)
            })
        })
    })
    .flatten()
    .filter(|(b, _, _)| *b != 0 && *b != u32::MAX)
}

// ---------------------------------------------------------------------------------------------------------------
// Trips and held deaths.

struct Trip {
    from: u64,
    at: Instant,
    /// The trip's target block (+0x14), and the traveller's last place before it (block, position).
    target: u32,
    before: Option<(u32, [f32; 3])>,
}

static TRIP: Mutex<Option<Trip>> = Mutex::new(None);

/// What a held death does about another player's trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TripState {
    /// No trip (or switched off): the usual releases.
    None,
    /// A living player is on its way: "every other player is gone" does not count yet.
    Waiting,
    /// Its new place has arrived: respawn there, quietly.
    Arrived,
}

/// A living player started a trip (travel.rs) or was moved (on_moved): its last place no longer holds.
pub fn trip_started(from: u64, target: u32) {
    let before = crate::respawn_target::forget(from);
    if let Ok(mut t) = TRIP.lock() {
        *t = Some(Trip { from, at: Instant::now(), target, before });
    }
}

fn arrived(trip: &Trip, spot: &Spot, received: Instant) -> bool {
    arrived_with(crate::solo_rules::live_fight_needs_boss_here(), trip, spot, received)
}

/// [`arrived`] with the switch `fight_needs_boss_here` as a parameter: on, a place sent while the traveller is still in a
/// boss fight is never its arrival (2026-12-05: the Grafted Scion's scripted loss moved the host inside the fight; the
/// dead guest waits until the host's fight is over, then respawns next to it), [`ARRIVE_ANYWAY`] included.
fn arrived_with(fight_rule: bool, trip: &Trip, spot: &Spot, received: Instant) -> bool {
    received >= trip.at
        && spot.alive
        && !(fight_rule && spot.fight)
        && (spot.block == trip.target
            // Moved from its last place, open-world tiles compared on one grid (review 2026-12-03: a raw block compare
            // took a spot sent across a tile edge before the trip's load as the arrival).
            || trip.before.is_some_and(|b| moved(b, (spot.block, spot.pos)))
            || received.duration_since(trip.at) >= ARRIVE_ANYWAY)
}

/// boss_rules, while this player's death is held.
pub fn trip_state() -> TripState {
    if !crate::solo_rules::live_respawn_near_living() {
        return TripState::None;
    }
    let Ok(mut guard) = TRIP.lock() else { return TripState::None };
    let Some(trip) = guard.as_ref() else { return TripState::None };
    let newest = crate::respawn_target::spot_from(trip.from);
    if trip.at.elapsed() > TRIP_WAIT {
        *guard = None;
        if newest.is_some_and(|(s, _)| s.fight) {
            log::info!("follow_host: the traveller was still in a boss fight after {} s — the usual release applies", TRIP_WAIT.as_secs());
        } else {
            log::info!("follow_host: no new place from the traveller within {} s — the usual release applies", TRIP_WAIT.as_secs());
        }
        return TripState::None;
    }
    // 2026-12-05 (`fight_needs_boss_here`): a traveller that went down after its trip began never arrives; waiting for
    // it would hold "every other player is down" back for the whole TRIP_WAIT (a boss wipe after a phase change's move).
    if crate::solo_rules::live_fight_needs_boss_here() && newest.is_some_and(|(s, received)| traveller_down(trip, &s, received)) {
        *guard = None;
        log::info!("follow_host: the traveller is down — the usual release applies");
        return TripState::None;
    }
    match newest {
        Some((spot, received)) if arrived(trip, &spot, received) => TripState::Arrived,
        _ => TripState::Waiting,
    }
}

/// The traveller's place sent after its trip began says it is dead (respawn_target sends `alive 0` for a dead player with
/// no place, and, with `death_restart_runs`, once this player's own death restart's go-home has run in this load; never
/// for a bare HP-floor mark: unseamless_core::death_restart::place_says_dead).
fn traveller_down(trip: &Trip, spot: &Spot, received: Instant) -> bool {
    received >= trip.at && !spot.alive
}

/// boss_rules: a hold began (an older trip is not this death's), or it was released for the trip.
pub fn trip_done() {
    if let Ok(mut t) = TRIP.lock() {
        *t = None;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Moves without a load.

#[derive(Default)]
struct Watch {
    /// The place before the cutscene (sampled while none plays) and when it was read.
    before: Option<(u32, [f32; 3])>,
    sampled: Option<Instant>,
    playing: bool,
    /// The last cutscene ended at; this game's load count when the cutscene began.
    ended: Option<Instant>,
    load: u32,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// A moved player's place a living guest is still to go to.
struct Pending {
    spot: Spot,
    at: Instant,
    load: u32,
    quiet_since: Option<Instant>,
    /// The "offer held - own boss fight on" line was written for this move (spec 2026-12-08/04).
    held_said: bool,
    /// When the hold for this game's own fight began (spec 2026-12-08/04 review fix: at most `OFFER_HOLD_MAX`).
    held_since: Option<Instant>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        watch_own_moves();
        follow_pending();
        report_story_move();
    }));
}

fn watch_own_moves() {
    let Ok(mut guard) = WATCH.lock() else { return };
    if !crate::solo_rules::live_follow_host_moves() || lobby().is_none() {
        *guard = None;
        return;
    }
    let w = guard.get_or_insert_with(Watch::default);
    let playing = crate::cutscene_watch::playing();
    let load = crate::world_load::seq();
    if playing {
        if !w.playing {
            w.playing = true;
            w.load = load;
        }
        w.ended = None;
        return;
    }
    if w.playing {
        w.playing = false;
        w.ended = Some(Instant::now());
    }
    let Some(ended) = w.ended else {
        // No cutscene: keep the place it would start from (a load starts it over).
        if load != w.load {
            w.before = None;
            w.load = load;
        }
        if w.sampled.is_none_or(|t| t.elapsed() >= SAMPLE_EVERY) {
            w.sampled = Some(Instant::now());
            if let Some((block, pos, _)) = live_place() {
                w.before = Some((block, pos));
            }
        }
        return;
    };
    if load != w.load {
        // A load came with it: a warp (travel.rs) or a respawn, not a move in place.
        w.ended = None;
        w.before = None;
        return;
    }
    if ended.elapsed() < SETTLE {
        return;
    }
    let Some((block, pos, yaw)) = live_place() else {
        if ended.elapsed() > SETTLE_MAX {
            w.ended = None;
        }
        return;
    };
    w.ended = None;
    let before = w.before.replace((block, pos));
    let Some(before) = before else { return };
    if !moved(before, (block, pos)) {
        return;
    }
    // The facing, from the same moment as the position (2026-12-03: the recorder's rotation could be from before the
    // move). The live yaw is the y angle of the character's rotation (`0x1403EEBF0`, PlayerIns +0x6CC); the game's
    // own recorder stores its rotation the same way, (0, y angle, 0) (`0x1404E5730`), which is what the slot takes.
    let rot = [0.0, yaw, 0.0];
    let fight = crate::boss_rules::fight_on();
    let grace = crate::patch::field::<u32>(crate::grace_watch::game_man(), 0xb60);
    let spot = Spot { block, pos, rot, grace, alive: true, fight };
    log::info!(
        "follow_host: a cutscene moved this player without a load: block {:#x} -> {:#x} ({:.1}, {:.1}, {:.1}) — {}",
        before.0,
        block,
        pos[0],
        pos[1],
        pos[2],
        if fight { "inside a boss fight (a phase change): the others are only told" } else { "the others follow" }
    );
    // "H|": the host was moved (a living guest follows); "G|": another guest (only a held death follows it).
    let role = if lobby() == Some(LobbyState::Host) { "H" } else { "G" };
    crate::progress::report(KIND_MOVED, SEQ.fetch_add(1, Ordering::Relaxed), format!("{role}|{}", crate::respawn_target::encode(&spot)));
}

/// Another game's player was moved without a load (flag_sync's progress dispatch).
pub fn on_moved(from: u64, text: &str) {
    let (host, text) = match text.split_once('|') {
        Some(("H", rest)) => (true, rest),
        Some(("G", rest)) => (false, rest),
        _ => (false, ""),
    };
    let Some(spot) = crate::respawn_target::decode(text) else {
        log::warn!("follow_host: unreadable move from another game: {text:?}");
        return;
    };
    // 2026-12-08 (docs/plans/2026-12-08/01): the host's story move is one of the death driver's triggers.
    if host {
        crate::boss_rules::note_host_moved();
    }
    // The held death's follow belongs to `respawn_near_living`, the living guest's warp to `follow_host_moves`
    // (review 2026-12-03: both were gated on the second).
    let moves = crate::solo_rules::live_follow_host_moves();
    if !moves && !crate::solo_rules::live_respawn_near_living() {
        return;
    }
    log::info!("follow_host: another player was moved without a load to block {:#x} ({:.1}, {:.1}, {:.1})", spot.block, spot.pos[0], spot.pos[1], spot.pos[2]);
    // Inside a boss fight (a second phase's cutscene): the game moves the players in the arena itself; a dead player
    // stays spectating until the boss is defeated or someone rests, a living guest is not warped.
    if spot.fight {
        // 2026-12-05 (`fight_needs_boss_here`, build 19): the Grafted Scion's scripted loss moved the host inside its
        // fight; returning here kept the dead guest spectating until a rest. Now the move is a trip whose arrival
        // waits until that player's fight is over (`arrived`); a real phase change keeps its fight on, the trip runs
        // out after TRIP_WAIT and the dead keep spectating. A living guest is still never warped during a fight.
        if crate::solo_rules::live_fight_needs_boss_here() {
            if crate::solo_rules::live_respawn_near_living() {
                trip_started(from, spot.block);
            }
            crate::respawn_target::record(from, spot);
            log::info!(
                "follow_host: that move was inside a boss fight — a dead player waits until that player's fight is over (up to {} s); nobody is warped",
                TRIP_WAIT.as_secs()
            );
            return;
        }
        crate::respawn_target::record(from, spot);
        log::info!("follow_host: that move was inside a boss fight — the dead keep spectating, nobody is warped");
        return;
    }
    // A held death follows it like a trip that has already arrived.
    // 2026-12-05b (`scripted_loss_ends_fight`, docs/plans/2026-12-05b/03-scripted-loss-return.md): after the Grafted
    // Scion's scripted loss the host's fight mark is already off when this move is sent (its cutscene end + SETTLE), so
    // the move takes this branch: a trip that has already arrived (boss_rules releases it once this game's cutscene
    // has been off 1 s), and a living guest left in the Chapel is warped after its own cutscene (FOLLOW_QUIET; "if it
    // happens to the host, it happens to the guest"). A trip started after the dead guest already respawned by the map
    // path is harmless: a new hold calls `trip_done()`, and a player that is not held never reads `trip_state`.
    if crate::solo_rules::live_respawn_near_living() {
        trip_started(from, spot.block);
    }
    crate::respawn_target::record(from, spot);
    // 2026-12-07b (`death_move_follows`): a guest's own story move tells the host; the host follows by its own jump.
    if !host {
        tell_host(from, &spot);
    }
    if !moves || !host || lobby() != Some(LobbyState::Client) || crate::solo_rules::player_alive() != Some(true) {
        return;
    }
    if let Ok(mut p) = PENDING.lock() {
        *p = Some(Pending { spot, at: Instant::now(), load: crate::world_load::seq(), quiet_since: None, held_said: false, held_since: None });
    }
}

/// A living guest goes to a moved player's place once its own cutscene is over, unless the game already carried it
/// there (the cutscene sync) or it loaded by itself.
fn follow_pending() {
    let Ok(mut guard) = PENDING.lock() else { return };
    let Some(p) = guard.as_mut() else { return };
    // Spec 2026-12-08/04 decision 11 (`intro_by_walker`): the host's move reaches a guest whose own boss fight is on only
    // after that fight ends (the wait restarts from its end). Review fix: only a fight this guest walked into (the host's
    // notice named it the walker this load; a move out of the host's own fight, as the Grafted Scion's scripted loss, is
    // followed as build 24 did), and at most `OFFER_HOLD_MAX` in all.
    let held_for = p.held_since.map_or(Duration::ZERO, |t| t.elapsed());
    if crate::world_load::seq() == p.load
        && crate::solo_rules::live_intro_by_walker()
        && unseamless_core::boss_intro::offer_waits(crate::boss_rules::fight_on(), crate::boss_intro::walked_here(), held_for)
    {
        p.held_since.get_or_insert_with(Instant::now);
        if !p.held_said {
            p.held_said = true;
            log::info!("follow_host: offer held - own boss fight on");
        }
        p.at = Instant::now();
        p.quiet_since = None;
        return;
    }
    let give_up = if crate::world_load::seq() != p.load {
        Some("this game loaded by itself meanwhile")
    } else if crate::solo_rules::player_alive() != Some(true) || crate::boss_rules::held() {
        Some("this player is dead (its respawn follows instead)")
    } else if !crate::solo_rules::live_follow_host_moves() || lobby() != Some(LobbyState::Client) {
        Some("switched off or not a guest any more")
    } else if p.at.elapsed() > FOLLOW_MAX {
        Some("this game's own cutscene did not end in time")
    } else {
        None
    };
    if let Some(why) = give_up {
        guard.take();
        if log_some() {
            log::info!("follow_host: not following the move: {why}");
        }
        return;
    }
    if crate::cutscene_watch::playing() {
        p.quiet_since = None;
        return;
    }
    let quiet = *p.quiet_since.get_or_insert_with(Instant::now);
    if quiet.elapsed() < FOLLOW_QUIET {
        return;
    }
    let Some((block, pos, _)) = live_place() else { return };
    let Some(p) = guard.take() else { return };
    drop(guard);
    if !moved((block, pos), (p.spot.block, p.spot.pos)) {
        log::info!("follow_host: this player is already there (the game carried it along) — nothing to do");
        return;
    }
    if !crate::travel::warp_to_place("your partner", &p.spot) {
        log::warn!("follow_host: the warp to the moved player's place could not start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_world_tiles_share_one_grid() {
        // m60_42_36_00 and its neighbour m60_43_36_00: 5 m apart across the tile edge.
        let a = (0x3C2A_2400, [254.0, 10.0, 100.0]);
        let b = (0x3C2B_2400, [3.0, 10.0, 100.0]);
        assert!((apart(a, b).unwrap() - 5.0).abs() < 0.01);
        assert!(!moved(a, b));
        // A dungeon and the open world: not comparable, so a move.
        assert_eq!(apart((0x0A01_0000, [0.0; 3]), a), None);
        assert!(moved((0x0A01_0000, [0.0; 3]), a));
        // The same dungeon: 50 m is a move, 10 m is not.
        assert!(moved((0x0A01_0000, [0.0; 3]), (0x0A01_0000, [50.0, 0.0, 0.0])));
        assert!(!moved((0x0A01_0000, [0.0; 3]), (0x0A01_0000, [10.0, 0.0, 0.0])));
    }

    #[test]
    fn a_trip_arrives_in_its_target_or_a_new_map() {
        let at = Instant::now();
        let trip = Trip { from: 1, at, target: 0x1200_0000, before: Some((0x0A01_0000, [0.0; 3])) };
        let spot = |block| Spot { block, pos: [0.0; 3], rot: [0.0; 3], grace: 0, alive: true, fight: false };
        assert!(arrived(&trip, &spot(0x1200_0000), at));
        assert!(arrived(&trip, &spot(0x3C2A_2400), at));
        // Still the map it left: not yet (unless it has been a while).
        assert!(!arrived(&trip, &spot(0x0A01_0000), at));
        // An open-world spot one tile over, a few metres from its last place (sent before the trip's load): not yet.
        let field = Trip { from: 1, at, target: 0x1200_0000, before: Some((0x3C2A_2400, [255.0, 0.0, 10.0])) };
        let edge = Spot { block: 0x3C2B_2400, pos: [1.0, 0.0, 10.0], rot: [0.0; 3], grace: 0, alive: true, fight: false };
        assert!(!arrived(&field, &edge, at));
        assert!(arrived(&trip, &spot(0x0A01_0000), at + ARRIVE_ANYWAY));
        // A dead traveller's place is not an arrival.
        assert!(!arrived(&trip, &Spot { alive: false, ..spot(0x1200_0000) }, at));
    }

    /// 2026-12-05 (docs/plans/2026-12-05/01): the Grafted Scion's scripted loss moved the host to the Stranded
    /// Graveyard inside its fight. Its places that still say "fight" are not the trip's arrival (ARRIVE_ANYWAY
    /// included); the first one without the fight is. With the switch off, today's rule.
    #[test]
    fn a_trip_inside_a_fight_arrives_once_the_fight_is_over() {
        let at = Instant::now();
        let trip = Trip { from: 1, at, target: 0x1200_0000, before: Some((0x0A01_0000, [0.0; 3])) };
        let spot = |block, fight| Spot { block, pos: [0.0; 3], rot: [0.0; 3], grace: 0, alive: true, fight };
        // In the target block, still fighting: not yet; once the fight is over: arrived.
        assert!(!arrived_with(true, &trip, &spot(0x1200_0000, true), at));
        assert!(arrived_with(true, &trip, &spot(0x1200_0000, false), at + Duration::from_secs(16)));
        // Moved from its last place (another block than the target), still fighting: not yet; then arrived.
        assert!(!arrived_with(true, &trip, &spot(0x3C2A_2400, true), at));
        assert!(arrived_with(true, &trip, &spot(0x3C2A_2400, false), at));
        // ARRIVE_ANYWAY waits for the fight too.
        assert!(!arrived_with(true, &trip, &spot(0x0A01_0000, true), at + ARRIVE_ANYWAY));
        assert!(arrived_with(true, &trip, &spot(0x0A01_0000, false), at + ARRIVE_ANYWAY));
        // Switch off: the fight is not looked at.
        assert!(arrived_with(false, &trip, &spot(0x1200_0000, true), at));
        // A place from before the trip never counts.
        if let Some(earlier) = at.checked_sub(Duration::from_secs(1)) {
            assert!(!arrived_with(true, &trip, &spot(0x1200_0000, false), earlier));
        }
    }

    /// docs/plans/2026-12-07b/03: a story move waits for a later load and this player's place there, then reports once;
    /// it is given up without a load for 60 s, without a place 60 s after the load, or out of a session.
    #[test]
    fn a_story_move_reports_after_the_load() {
        let s = Duration::from_secs;
        assert_eq!(story_step(false, s(5), None, true, true), StoryStep::Wait);
        assert_eq!(story_step(false, s(61), None, false, true), StoryStep::GiveUp("no load came"));
        assert_eq!(story_step(true, s(8), Some(s(0)), false, true), StoryStep::Wait);
        assert_eq!(story_step(true, s(8), Some(s(1)), true, true), StoryStep::Report);
        assert_eq!(story_step(true, s(90), Some(s(61)), false, true), StoryStep::GiveUp("no place after the load"));
        assert_eq!(story_step(true, s(1), Some(s(1)), true, false), StoryStep::GiveUp("not in a session any more"));
    }

    /// The host's message: only for the Stranded Graveyard with its grace (the Chapel's story destination), once per
    /// guest and load.
    #[test]
    fn the_host_is_told_once_per_guest_story_move() {
        let spot = |block, grace| Spot { block, pos: [0.0; 3], rot: [0.0; 3], grace, alive: true, fight: false };
        assert!(story_spot(&spot(0x1200_0000, 18_002_020)));
        assert!(!story_spot(&spot(0x1200_0000, 10_012_020)));
        assert!(!story_spot(&spot(0x0A01_0000, 18_002_020)));
        assert!(story_message_due(None, 7, 3));
        assert!(!story_message_due(Some((7, 3)), 7, 3));
        assert!(story_message_due(Some((7, 3)), 8, 3));
        assert!(story_message_due(Some((7, 3)), 7, 4));
    }

    /// Review of spec 03 (finding 2): the host jumped first (its story move due in load 5); a guest's move to the
    /// Stranded Graveyard that arrives in load 5 or 6 followed it: no "moved on" message. Long after, or with no own
    /// move, the message shows.
    #[test]
    fn no_moved_on_message_after_the_hosts_own_story_move() {
        assert!(host_moved_first(6, 5));
        assert!(host_moved_first(6, 6));
        assert!(!host_moved_first(6, 7));
        assert!(!host_moved_first(0, 5));
        assert!(!host_moved_first(0, 0));
        // The host's move due in load 0 (stored as 1).
        assert!(host_moved_first(1, 0));
        assert!(host_moved_first(1, 1));
    }

    /// A traveller whose place after the trip began says it is dead is down (the trip ends: the usual release); one
    /// sent before the trip, or a living one, is not.
    #[test]
    fn a_traveller_down_after_its_trip_ends_the_wait() {
        let at = Instant::now();
        let trip = Trip { from: 1, at, target: 0x1200_0000, before: None };
        let dead = Spot { block: 0, pos: [0.0; 3], rot: [0.0; 3], grace: 7, alive: false, fight: false };
        assert!(traveller_down(&trip, &dead, at));
        assert!(!traveller_down(&trip, &Spot { alive: true, ..dead }, at));
        if let Some(earlier) = at.checked_sub(Duration::from_secs(1)) {
            assert!(!traveller_down(&trip, &dead, earlier));
        }
    }
}
