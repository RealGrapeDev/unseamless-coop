//! Fork (2026-12-03, test 2 note 3): a dead guest's reload goes to the host. Live switch `reload_at_host` (on).
//!
//! Test 2: the host lost the Grafted Scion's scripted fight and its game moved to the Stranded Graveyard; the dead
//! guest's death reload put it alone in the Chapel, whose own script then sent it to the title.
//!
//! Static analysis of 2.7.2.0 (research notes, not in the repo):
//! - the guest's death step `0x1405A9330` sets home slot 0's flag (`0x140595F30(proxy, 0)`: +0xB28 = 1), then the
//!   return target `0x140595BF0` takes the load's block from slot 0 (+0xB00). After our instant join that slot was
//!   never recorded (test 2: 0xFFFFFFFF), so the load fell back to the save's own spot;
//! - the load's start position resolver `0x140AFE740` reads the slot of the current world type (a guest: slot 1,
//!   flag +0xB58, entity +0xB54, position +0xB30, rotation +0xB40), converted against the loaded block;
//! - with no slot flags, the return target and the resolver take the last grace (+0xB60, flag +0xB5F: the grace
//!   branch, as fast travel sets it).
//!
//! So, just before the return target runs for that step (grace_watch's hook): slots 0 and 1 get a living player's last
//! safe ground spot (its replay recorder, the same reading the game's own slot recorder makes) and +0xB58 = 1. When
//! every other player is dead too, the guest goes to the host's last grace instead (+0xB60/+0xB5F/+0xB6C, slot flags
//! cleared). With neither, the game's own choice stays (logged).
//!
//! The spot: every living game sends its own (block, position, rotation, last grace) once a second while another
//! player asks (a dead player's game asks while it is dead; spectate_hud) or is dead. While held, a map move releases
//! the guest quietly only once a living player's spot in the new block has arrived (boss_rules).
//!
//! 2026-12-05b (docs/plans/2026-12-05b/03-scripted-loss-return.md): a fight-off edge sends this player's place on the
//! next tick ([`send_soon`], live switch `scripted_loss_ends_fight`), and every sent place whose block or fight changed
//! is logged (at most 50 lines), so the host's place during cutscenes is seen rather than inferred.
//!
//! 2026-12-07b (docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item 122): while this player's own death
//! restart is pending (boss_rules::own_death_restart: the Chapel holds the world owner at 1 HP through its real death)
//! the place it sends says dead (live switch `death_restart_runs`), so a held dead guest waits for the host's new place;
//! cross review of the merged batch: only once that restart's go-home has run in this load (a bare HP-floor mark, as
//! the first step's calls for the guest's death can leave on the host in the Scion's normal loss, sends alive as build
//! 22, so the host's cutscene move still releases the held guest);
//! a guest's own story move after a Scion win reloads at its own new respawn point, not at the host (`death_move_follows`).
//!
//! 2026-12-08 (docs/plans/2026-12-08/13-the-first-wipe-and-small-fixes.md decision 1, live switch `held_death_place`,
//! PORT item 155): this player's own held death, or its death in a boss fight, is a reason to send too: at once, then
//! every [`SEND_EVERY`] while it lasts, saying dead (alive false) with this player's block and the fight flag, so the
//! other game's wipe test has a fresh "dead" place (build 24's Margit fight 1: the guest's held death sent nothing, the
//! host's own death then found "copy stale, place message none" and no wipe was noted). Research 1: no receiver's
//! respawn choice uses a dead place except the everyone-down grace fallback ([`choose`]); a dead place only replaces
//! that player's older living place, so a respawn never goes next to a dead player.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Progress kind: this player's place (`who` = block, position, rotation, last grace, alive).
pub const KIND_SPOT: u8 = 25;

const SEND_EVERY: Duration = Duration::from_secs(1);
/// A living player's spot is used for a reload this long.
const SPOT_FRESH: Duration = Duration::from_secs(30);
/// A map move waits for a spot this fresh in the new block.
const MOVE_FRESH: Duration = Duration::from_secs(3);
/// A dead player's last grace is used this long.
const GRACE_FRESH: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) block: u32,
    pub(crate) pos: [f32; 3],
    pub(crate) rot: [f32; 3],
    pub(crate) grace: u32,
    pub(crate) alive: bool,
    /// That player was in a boss fight (boss_rules::fight_on): a move then is the fight's own (a second phase).
    pub(crate) fight: bool,
}

static LAST_SENT: Mutex<Option<Instant>> = Mutex::new(None);
static SEQ: AtomicU32 = AtomicU32::new(0);
type Received = HashMap<u64, (Spot, Instant)>;
static RECEIVED: Mutex<Option<Received>> = Mutex::new(None);
static LOGS: AtomicU32 = AtomicU32::new(0);
/// Each sender's last (block, alive, fight), for the change line (docs/plans/2026-12-05/01; written with
/// `fight_needs_boss_here` on or off).
type Seen = HashMap<u64, (u32, bool, bool)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
static SEEN_LOGS: AtomicU32 = AtomicU32::new(0);
/// The last sent place's (block, fight), for the sent line (2026-12-05b; written whatever the switches say).
static SENT_KEY: Mutex<Option<(u32, bool)>> = Mutex::new(None);
static SENT_LOGS: AtomicU32 = AtomicU32::new(0);
/// docs/plans/2026-12-08/13: the last tick's death stage ([`held_stage`]: 0 none, 1 dead in a boss fight, 2 held); each
/// rise sends at once and writes the "(dead in a boss fight)" / "(held)" line, and that line's budget. Review: stepped
/// every tick, so it falls back to 0 when the death ends and the next death of the session rises again.
static HELD_STAGE: AtomicU8 = AtomicU8::new(0);
static HELD_LOGS: AtomicU32 = AtomicU32::new(0);

pub(crate) fn encode(s: &Spot) -> String {
    format!(
        "{} {} {} {} {} {} {} {} {} {}",
        s.block, s.pos[0], s.pos[1], s.pos[2], s.rot[0], s.rot[1], s.rot[2], s.grace, s.alive as u8, s.fight as u8
    )
}

pub(crate) fn decode(text: &str) -> Option<Spot> {
    let p: Vec<&str> = text.split_whitespace().collect();
    if p.len() != 9 && p.len() != 10 {
        return None;
    }
    let f = |i: usize| p[i].parse::<f32>().ok().filter(|v| v.is_finite());
    Some(Spot {
        block: p[0].parse().ok()?,
        pos: [f(1)?, f(2)?, f(3)?],
        rot: [f(4)?, f(5)?, f(6)?],
        grace: p[7].parse().ok()?,
        alive: match p[8] {
            "1" => true,
            "0" => false,
            _ => return None,
        },
        fight: match p.get(9) {
            Some(&"1") => true,
            Some(&"0") | None => false,
            _ => return None,
        },
    })
}

fn last_grace() -> u32 {
    let gm = crate::grace_watch::game_man();
    crate::patch::field::<u32>(gm, 0xb60)
}

/// Per frame on the game thread: send this player's place while another player asks or is dead.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::solo_rules::live_reload_at_host() || !crate::boss_rules::in_session_now() {
            HELD_STAGE.store(0, Ordering::Relaxed);
            return;
        }
        // docs/plans/2026-12-08/13 decision 1: this player's held death (or its death in a boss fight) sends too.
        let fight = crate::boss_rules::fight_on() || crate::boss_rules::fight_recent();
        let held = crate::boss_rules::held();
        let held_death = held_death_sends(crate::solo_rules::live_held_death_place(), held, crate::solo_rules::player_alive(), fight);
        let stage = held_stage(held_death, held);
        let first_held = stage_rises(HELD_STAGE.swap(stage, Ordering::Relaxed), stage);
        if !held_death && !crate::spectate_hud::asked_recently() && !crate::boss_rules::other_player_dead() {
            return;
        }
        let due = first_held || LAST_SENT.lock().ok().is_some_and(|t| t.is_none_or(|t| t.elapsed() >= SEND_EVERY));
        if !due {
            return;
        }
        // The last safe ground spot (a dead player is not put back in mid-air), unless it still reads another map than
        // the one this player stands in (after a trip or a move with no load it can lag): then the live place.
        let live = crate::follow_host::live_place();
        let recorded = crate::grace_watch::own_spot().filter(|(b, _, _)| live.is_none_or(|(l, _, _)| *b == l));
        let place = recorded.or_else(|| live.map(|(b, p, yaw)| (b, p, [0.0, yaw, 0.0])));
        // 2026-12-07b (`death_restart_runs`): a death restart at the HP floor is a death (test 8: "alive true" at HP 1);
        // cross review: only once its go-home ran in this load, never for a bare floor mark.
        let alive = !unseamless_core::death_restart::place_says_dead(
            crate::solo_rules::live_death_restart_runs(),
            crate::boss_rules::own_death_restart(),
            crate::solo_rules::death_restart_ran_this_load(),
        );
        let spot = match place {
            // Decision 1: a held or fight death says dead with this player's own block (build 24 sent block 0 and only
            // when asked, so the host's wipe test, which needs the fight's area, could not use it).
            _ if held_death => Spot {
                block: crate::boss_rules::own_block().unwrap_or(0),
                pos: [0.0; 3],
                rot: [0.0; 3],
                grace: last_grace(),
                alive: false,
                fight,
            },
            Some((block, pos, rot)) => Spot { block, pos, rot, grace: last_grace(), alive, fight: crate::boss_rules::fight_on() },
            None if crate::solo_rules::player_alive() == Some(false) => {
                Spot { block: 0, pos: [0.0; 3], rot: [0.0; 3], grace: last_grace(), alive: false, fight: false }
            }
            None => return,
        };
        if let Ok(mut t) = LAST_SENT.lock() {
            *t = Some(Instant::now());
        }
        let key = (spot.block, spot.fight);
        let changed = SENT_KEY.lock().ok().is_some_and(|mut k| sent_line_due(k.replace(key), key));
        if first_held {
            if crate::door_watch::take_line(&HELD_LOGS, 50, "respawn_target: held places") {
                log::info!(
                    "respawn_target: sent this player's place: block {:#x} fight {} alive false ({})",
                    spot.block,
                    spot.fight,
                    if held { "held" } else { "dead in a boss fight" }
                );
            }
        } else if changed && crate::door_watch::take_line(&SENT_LOGS, 50, "respawn_target: sent places") {
            log::info!(
                "respawn_target: sent this player's place: block {:#x} pos ({:.1}, {:.1}, {:.1}) fight {}",
                spot.block, spot.pos[0], spot.pos[1], spot.pos[2], spot.fight
            );
        }
        crate::progress::report(KIND_SPOT, SEQ.fetch_add(1, Ordering::Relaxed), encode(&spot));
    }));
}

/// docs/plans/2026-12-08/13 decision 1 (pure): this player's death is a reason to send its place (switch
/// `held_death_place` on): held by boss_rules, or dead (HP 0) while its boss fight is on or recent; never while it reads
/// alive. Off: build 24 (only while another player asks or is dead).
fn held_death_sends(switch: bool, held: bool, alive: Option<bool>, fight: bool) -> bool {
    switch && alive != Some(true) && (held || (alive == Some(false) && fight))
}

/// docs/plans/2026-12-08/13 decision 1 (pure): the death stage this tick: 0 no held or fight death, 1 dead in a boss
/// fight (HP 0 comes 2.7-6 s before boss_rules holds the death, build 24), 2 held.
fn held_stage(held_death: bool, held: bool) -> u8 {
    match (held_death, held) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    }
}

/// Review of spec 13 (pure): a stage above the last tick's sends at once and writes its line (0 -> 1 "dead in a boss
/// fight", 1 -> 2 or 0 -> 2 "held"), so every death of a session is seen, and a held one says "(held)" too.
fn stage_rises(prev: u8, now: u8) -> bool {
    now > prev
}

/// The sent line is written when the place's (block, fight) differs from the last one sent.
fn sent_line_due(prev: Option<(u32, bool)>, now: (u32, bool)) -> bool {
    prev != Some(now)
}

/// 2026-12-05b (boss_rules, a fight-off edge with `scripted_loss_ends_fight` on): the next tick sends this player's
/// place at once instead of up to [`SEND_EVERY`] later. It still sends only while another player asks or is dead.
pub(crate) fn send_soon() {
    if let Ok(mut t) = LAST_SENT.lock() {
        *t = None;
    }
}

/// Another game's place (flag_sync's progress dispatch).
pub fn on_spot(from: u64, text: &str) {
    let Some(spot) = decode(text) else {
        log::warn!("respawn_target: unreadable place from another game: {text:?}");
        return;
    };
    if let Ok(mut r) = RECEIVED.lock() {
        r.get_or_insert_with(HashMap::new).insert(from, (spot, Instant::now()));
    }
    let now = (spot.block, spot.alive, spot.fight);
    let changed = SEEN.lock().ok().is_some_and(|mut m| m.get_or_insert_with(HashMap::new).insert(from, now) != Some(now));
    if changed && crate::door_watch::take_line(&SEEN_LOGS, 200, "respawn_target: places") {
        log::info!("respawn_target: another player's place: block {:#x} alive {} fight {}", spot.block, spot.alive, spot.fight);
    }
}

/// A place another game sent some other way (follow_host's cutscene move): kept as that player's newest.
pub(crate) fn record(from: u64, spot: Spot) {
    if let Ok(mut r) = RECEIVED.lock() {
        r.get_or_insert_with(HashMap::new).insert(from, (spot, Instant::now()));
    }
}

/// A player started a trip: its last place is no longer where it is (follow_host). Returns that place's block.
pub(crate) fn forget(from: u64) -> Option<(u32, [f32; 3])> {
    let mut r = RECEIVED.lock().ok()?;
    r.as_mut()?.remove(&from).and_then(|(s, _)| s.alive.then_some((s.block, s.pos)))
}

/// That player's newest place and when it arrived.
pub(crate) fn spot_from(from: u64) -> Option<(Spot, Instant)> {
    let r = RECEIVED.lock().ok()?;
    r.as_ref()?.get(&from).copied()
}

/// docs/plans/2026-12-07c/05-boss-wipe-and-grace.md (decision 7, read only): the newest place message from any session
/// member, with its age.
pub(crate) fn newest_place() -> Option<(Spot, Duration)> {
    let r = RECEIVED.lock().ok()?;
    r.as_ref()?.values().max_by_key(|(_, t)| *t).map(|(s, t)| (*s, t.elapsed()))
}

/// Review of the build 25 merge (3+ players): every sender's newest place message with its age (boss_rules' place view
/// folds them per sender); `None` when the table could not be read.
pub(crate) fn places_now() -> Option<Vec<(Spot, Duration)>> {
    let r = RECEIVED.lock().ok()?;
    Some(r.as_ref().map(|r| r.values().map(|(s, t)| (*s, t.elapsed())).collect()).unwrap_or_default())
}

/// Same spec: every sender's newest place message younger than `max_age` and in `map`'s area (areas compared by
/// `block >> 24`, as boss_rules' bars: an arena's tiles and blocks are one area), folded by [`places_alive`]: `Some(true)`
/// when any says alive, `Some(false)` when some say dead and none alive, `None`: no such message.
///
/// Review of spec 13 (3+ players): build 24 took the newest message of any sender. A held player now sends a dead place
/// in the fight's area every second, so with a third player alive the answer flipped with whichever arrived last and a
/// death could read as a wipe. With two players (one sender) the answer is the same as before.
pub(crate) fn fresh_place_alive(max_age: Duration, map: u32) -> Option<bool> {
    let r = RECEIVED.lock().ok()?;
    places_alive(r.as_ref()?.values().map(|(s, t)| place_alive_in(s.block, s.alive, t.elapsed(), max_age, map)))
}

/// Review of spec 13 (3+ players): whether any sender's newest place, with its age, passes `f` (not only the newest of
/// all senders, which a held player's dead place every second can hide).
pub(crate) fn any_place(f: impl Fn(&Spot, Duration) -> bool) -> bool {
    let Ok(r) = RECEIVED.lock() else { return false };
    r.as_ref().is_some_and(|r| r.values().any(|(s, t)| f(s, t.elapsed())))
}

/// [`fresh_place_alive`]'s fold (pure): one answer per sender; any alive wins, else any dead, else none.
fn places_alive(each: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    each.into_iter().flatten().reduce(|a, b| a || b)
}

/// [`fresh_place_alive`]'s test (pure).
fn place_alive_in(block: u32, alive: bool, age: Duration, max_age: Duration, map: u32) -> Option<bool> {
    (age <= max_age && block != 0 && block >> 24 == map >> 24).then_some(alive)
}

/// The newest living player's spot within `fresh`.
fn living_spot(fresh: Duration) -> Option<Spot> {
    let r = RECEIVED.lock().ok()?;
    r.as_ref()?
        .values()
        .filter(|(s, t)| s.alive && t.elapsed() <= fresh)
        .max_by_key(|(_, t)| *t)
        .map(|(s, _)| *s)
}

/// Whether a living player's fresh spot lies in `block` (a held guest's map move waits for it), outside a boss fight:
/// a move inside one (a second phase's cutscene) leaves the dead player spectating.
pub fn spot_in_block(block: u32) -> bool {
    living_spot(MOVE_FRESH).is_some_and(|s| s.block == block && !s.fight)
}

/// Whether the newest living player's place says it is in a boss fight (boss_rules' log).
pub fn living_in_fight() -> bool {
    living_spot(MOVE_FRESH).is_some_and(|s| s.fight)
}

/// Where a dead guest reloads: a living player's spot, else a dead player's last grace.
fn choose() -> Option<Spot> {
    if let Some(s) = living_spot(SPOT_FRESH) {
        return Some(s);
    }
    let r = RECEIVED.lock().ok()?;
    r.as_ref()?
        .values()
        .filter(|(s, t)| !s.alive && s.grace != 0 && t.elapsed() <= GRACE_FRESH)
        .max_by_key(|(_, t)| *t)
        .map(|(s, _)| *s)
}

/// Both home slots get `s` and both "use me" flags are set; a grace or entity pick from before is cleared. The return
/// target takes slot 0's block (+0xB28) and the start position resolver the slot of the world type (own world: 0,
/// a guest: 1), so both point at the same place whatever the world type.
pub(crate) fn point_reload_at(gm: usize, s: &Spot) -> bool {
    if !crate::grace_watch::write_slot(0, s.block, s.pos, s.rot) || !crate::grace_watch::write_slot(1, s.block, s.pos, s.rot) {
        return false;
    }
    // SAFETY: GameMan's slot flags (the bytes `0x14067D040(slot)` sets) and its pending grace / entity picks (cleared
    // as `0x14067AB30` clears them at every load), on the game thread before the return target reads them.
    unsafe {
        ((gm + 0xb28) as *mut u8).write_volatile(1);
        ((gm + 0xb58) as *mut u8).write_volatile(1);
        ((gm + 0xb5e) as *mut u8).write_volatile(0);
        ((gm + 0xb68) as *mut u32).write_volatile(0);
    }
    true
}

/// grace_watch's hook on the return target, when the guest's death step calls it: point the reload at the host.
pub fn before_death_reload() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // 2026-12-07b (`death_move_follows`): this guest's own story move after a Scion win reloads at its own new
        // respawn point (the post-loss grace its game just set), in the host's world, not at the host (whatever
        // `reload_at_host` says: that switch is about following the host).
        if crate::boss_rules::own_story_move() && crate::boss_rules::in_session_now() {
            let (gm, grace) = (crate::grace_watch::game_man(), last_grace());
            if gm >= 0x10000 && grace != 0 {
                point_reload_at_grace(gm, grace);
                if LOGS.fetch_add(1, Ordering::Relaxed) < 50 {
                    log::info!("respawn_target: this guest's own story move — its death reload goes to its new respawn point (grace {grace})");
                }
                return;
            }
        }
        if !crate::solo_rules::live_reload_at_host() || !crate::boss_rules::in_session_now() {
            return;
        }
        let gm = crate::grace_watch::game_man();
        if gm < 0x10000 {
            return;
        }
        let n = LOGS.fetch_add(1, Ordering::Relaxed);
        match choose() {
            Some(s) if s.alive => {
                if !point_reload_at(gm, &s) {
                    return;
                }
                if n < 50 {
                    log::info!(
                        "respawn_target: the guest's death reload goes to the host's place: block {:#x} ({:.1}, {:.1}, {:.1})",
                        s.block, s.pos[0], s.pos[1], s.pos[2]
                    );
                }
            }
            Some(s) => {
                point_reload_at_grace(gm, s.grace);
                if n < 50 {
                    log::info!("respawn_target: everyone is down — the guest's death reload goes to the host's grace {}", s.grace);
                }
            }
            None => {
                if n < 50 {
                    log::warn!("respawn_target: no place from another player — the guest's death reload keeps the game's own choice");
                }
            }
        }
    }));
}

/// The reload goes to `grace` (the grace branch): GameMan's respawn and slot fields, written as fast travel writes the
/// grace (flag 1) and with the slot flags cleared.
fn point_reload_at_grace(gm: usize, grace: u32) {
    // SAFETY: GameMan's respawn and slot fields, on the game thread before the return target reads them.
    unsafe {
        ((gm + 0xb60) as *mut u32).write_volatile(grace);
        ((gm + 0xb5f) as *mut u8).write_volatile(1);
        ((gm + 0xb6c) as *mut u32).write_volatile(grace);
        ((gm + 0xb28) as *mut u8).write_volatile(0);
        ((gm + 0xb58) as *mut u8).write_volatile(0);
    }
}

/// A living player's place is used for the host's respawn only this fresh (sent once a second while the dead host
/// asks; an older one means that player is loading or gone).
const HOST_SPOT_FRESH: Duration = Duration::from_secs(3);

/// grace_watch's hook on the return target, when the host's death kick (`0x1405A89A0`) calls it. 2026-12-03 (owner:
/// "if it happens to the host, it happens to the guest"; test sheet: "comes back next to them"): a held death of the
/// host that ends while another player lives (a rest, a boss kill, that player's trip) respawns the host next to that
/// player instead of at its own last grace. Live switch `respawn_near_living`. Static analysis: the kick sets no
/// slot flag of its own, so the return target takes the grace branch (+0xB5E = 1); with slot 0's flag set it takes
/// slot 0's block, and the resolver (own world: slot 0) its position. Everyone down: the game's own grace respawn.
pub fn before_host_death_reload() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !crate::solo_rules::live_respawn_near_living() || !crate::boss_rules::in_session_now() {
            return;
        }
        if !crate::boss_rules::released_from_hold() || crate::boss_rules::other_player_dead() {
            return;
        }
        let gm = crate::grace_watch::game_man();
        if gm < 0x10000 {
            return;
        }
        let n = LOGS.fetch_add(1, Ordering::Relaxed);
        let Some(s) = living_spot(HOST_SPOT_FRESH) else {
            if n < 50 {
                log::info!("respawn_target: no fresh place from a living player — the host's respawn keeps its own grace");
            }
            return;
        };
        if point_reload_at(gm, &s) && n < 50 {
            log::info!(
                "respawn_target: the host's respawn goes next to a living player: block {:#x} ({:.1}, {:.1}, {:.1})",
                s.block, s.pos[0], s.pos[1], s.pos[2]
            );
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-07c/05: a place counts for the hold only while fresh and in the fight's area.
    #[test]
    fn a_place_counts_only_fresh_and_in_the_fights_area() {
        let two = Duration::from_secs(2);
        assert_eq!(place_alive_in(0x0A00_0000, true, Duration::from_millis(500), two, 0x0A00_0000), Some(true));
        assert_eq!(place_alive_in(0x0A00_0000, false, Duration::from_millis(500), two, 0x0A00_0000), Some(false));
        assert_eq!(place_alive_in(0x0A00_0000, true, Duration::from_millis(2500), two, 0x0A00_0000), None);
        assert_eq!(place_alive_in(0x3C2A_2400, true, Duration::ZERO, two, 0x0A00_0000), None);
        assert_eq!(place_alive_in(0, false, Duration::ZERO, two, 0x0A00_0000), None);
    }

    #[test]
    fn a_place_round_trips_as_text() {
        let s = Spot { block: 0x1200_0000, pos: [-1.27, 6.0, 5.59], rot: [0.0, 1.5, 0.0], grace: 18_002_020, alive: true, fight: true };
        assert_eq!(decode(&encode(&s)), Some(s));
        // Build 16's nine fields: no fight.
        assert_eq!(decode("1 2 3 4 5 6 7 8 1").map(|s| s.fight), Some(false));
        assert_eq!(decode("1 2 3 4 5 6 7 8 1 7"), None);
        assert_eq!(decode("1 2 3"), None);
        assert_eq!(decode("1 2 3 4 5 6 7 8 2"), None);
        assert_eq!(decode("1 NaN 3 4 5 6 7 8 1"), None);
    }

    #[test]
    fn a_sent_place_is_logged_when_its_block_or_fight_changes() {
        assert!(sent_line_due(None, (0x1200_0000, false)));
        assert!(!sent_line_due(Some((0x1200_0000, false)), (0x1200_0000, false)));
        // The host's fight drops in the Stranded Graveyard.
        assert!(sent_line_due(Some((0x1200_0000, true)), (0x1200_0000, false)));
        // The host's block changes in its fight.
        assert!(sent_line_due(Some((0x0A01_0000, true)), (0x1200_0000, true)));
    }

    /// docs/plans/2026-12-08/13 decision 1: a held death (or a death in a boss fight) sends its place, saying dead, with
    /// its block (the host's wipe test needs the fight's area); the switch off is build 24.
    #[test]
    fn a_held_death_sends_its_place() {
        // Held: sends, with the alive read dead or unknown (a frame where the main player is not active).
        assert!(held_death_sends(true, true, Some(false), false));
        assert!(held_death_sends(true, true, None, true));
        // Dead in a fight, not held (the hold skipped it): sends too.
        assert!(held_death_sends(true, false, Some(false), true));
        // Dead outside a fight and not held: build 24's rule only (asked or the other dead).
        assert!(!held_death_sends(true, false, Some(false), false));
        // Alive: never (a release pending reads alive again).
        assert!(!held_death_sends(true, true, Some(true), true));
        assert!(!held_death_sends(true, false, Some(true), true));
        // Switch off: build 24.
        assert!(!held_death_sends(false, true, Some(false), true));
        // What it sends is a dead place in the fight's area: the host's wipe test reads it as dead (build 24's block 0
        // read as no place at all).
        let s = Spot { block: 0x0A00_0000, pos: [0.0; 3], rot: [0.0; 3], grace: 10_001_952, alive: false, fight: true };
        let back = decode(&encode(&s)).unwrap_or(Spot { alive: true, ..s });
        assert!(!back.alive);
        let two = Duration::from_secs(2);
        assert_eq!(place_alive_in(back.block, back.alive, Duration::from_millis(300), two, 0x0A00_0000), Some(false));
        assert_eq!(place_alive_in(0, false, Duration::from_millis(300), two, 0x0A00_0000), None);
    }

    /// Review of spec 13: the held-death edge is stepped every tick, so a second death in the same session sends at once
    /// and writes its line again; a fight death that is then held writes "(held)" too.
    #[test]
    fn every_held_death_of_a_session_rises() {
        let mut prev = 0;
        let mut rises = Vec::new();
        // Fight 1: dead at HP 0 (2.8 s before the hold), held, revived; fight 2: the same again; then a held death
        // that is held from its first tick.
        for (held_death, held) in
            [(false, false), (true, false), (true, false), (true, true), (true, true), (false, false), (true, false), (true, true), (false, false), (true, true)]
        {
            let now = held_stage(held_death, held);
            rises.push(stage_rises(prev, now));
            prev = now;
        }
        assert_eq!(rises, [false, true, false, true, false, false, true, true, false, true]);
        // A hold let go while still dead in the fight (stage 2 -> 1) is not a new death.
        assert!(!stage_rises(held_stage(true, true), held_stage(true, false)));
    }

    /// Review of spec 13 (3+ players): one living sender in the fight's area outweighs a held one's dead place, whichever
    /// arrived last; only dead places say dead; none say nothing.
    #[test]
    fn a_living_sender_outweighs_a_held_ones_dead_place() {
        assert_eq!(places_alive([Some(false), Some(true)]), Some(true));
        assert_eq!(places_alive([Some(true), Some(false)]), Some(true));
        assert_eq!(places_alive([Some(false), None, Some(false)]), Some(false));
        assert_eq!(places_alive([None, None]), None);
        assert_eq!(places_alive(std::iter::empty()), None);
        // Two players: the one sender's answer, as build 24.
        assert_eq!(places_alive([Some(false)]), Some(false));
        assert_eq!(places_alive([Some(true)]), Some(true));
    }

    #[test]
    fn send_soon_makes_the_next_tick_due() {
        if let Ok(mut t) = LAST_SENT.lock() {
            *t = Some(Instant::now());
        }
        send_soon();
        assert!(LAST_SENT.lock().ok().is_some_and(|t| t.is_none_or(|t| t.elapsed() >= SEND_EVERY)));
    }
}
