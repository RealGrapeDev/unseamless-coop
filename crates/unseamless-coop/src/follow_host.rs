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

fn log_some() -> bool {
    LOGS.fetch_add(1, Ordering::Relaxed) < 200
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        .filter(|l| matches!(l, LobbyState::Host | LobbyState::Client))
}

// ---------------------------------------------------------------------------------------------------------------
// Places: comparable across the open world's map tiles.

/// A place in metres a distance can be taken in: the open world's tiles (areas 60 and 61; block bytes area, x, z,
/// level; tile size 256 m << level) share one grid, every other map only itself.
fn grid(block: u32, pos: [f32; 3]) -> (u32, [f32; 3]) {
    let area = block >> 24;
    let level = block & 0xff;
    if (area == 60 || area == 61) && level <= 2 {
        let size = 256.0 * (1u32 << level) as f32;
        let (x, z) = (((block >> 16) & 0xff) as f32, ((block >> 8) & 0xff) as f32);
        return ((area << 8) | level, [x * size + pos[0], pos[1], z * size + pos[2]]);
    }
    (block, pos)
}

/// How far apart two places are (`None`: different maps, not comparable).
fn apart(a: (u32, [f32; 3]), b: (u32, [f32; 3])) -> Option<f32> {
    let (ga, pa) = grid(a.0, a.1);
    let (gb, pb) = grid(b.0, b.1);
    (ga == gb).then(|| ((pa[0] - pb[0]).powi(2) + (pa[1] - pb[1]).powi(2) + (pa[2] - pb[2]).powi(2)).sqrt())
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

/// The traveller's place sent after its trip began says it is dead (respawn_target sends `alive 0` only at 0 HP).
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
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        watch_own_moves();
        follow_pending();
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
    if !moves || !host || lobby() != Some(LobbyState::Client) || crate::solo_rules::player_alive() != Some(true) {
        return;
    }
    if let Ok(mut p) = PENDING.lock() {
        *p = Some(Pending { spot, at: Instant::now(), load: crate::world_load::seq(), quiet_since: None });
    }
}

/// A living guest goes to a moved player's place once its own cutscene is over, unless the game already carried it
/// there (the cutscene sync) or it loaded by itself.
fn follow_pending() {
    let Ok(mut guard) = PENDING.lock() else { return };
    let Some(p) = guard.as_mut() else { return };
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
