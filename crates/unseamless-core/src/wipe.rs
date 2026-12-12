//! docs/plans/2026-12-07c/05-boss-wipe-and-grace.md (pure): after a wipe (every player down in a boss fight) no one
//! keeps a boss bar, and a host who dies while the guest fights on is held by the guest's place message too.
//!
//! The coop crate keeps the state (boss_rules' `WIPE_OWED`, respawn_target's place messages); these are its decisions.
use std::time::Duration;

/// A place message is fresh this long (decision 7).
pub const PLACE_FRESH: Duration = Duration::from_secs(2);
/// The load-end guard is armed this long after each own load end on a guest (decision 3).
pub const GUARD_ARMED: Duration = Duration::from_secs(15);
/// The guard's log-only follow-up comes this long after a bar filled without a wipe owed (decision 3).
pub const GUARD_FOLLOW_UP: Duration = Duration::from_secs(5);
/// A wipe owed is dropped this long after the first load end that follows it.
pub const OWED_AFTER_LOAD: Duration = Duration::from_secs(15);
/// Review of spec 05 (findings 8 and 11): the stale bar of a wipe comes back with the load's first event scripts (G
/// 02:00:55.747, 17 ms after the events started, 2.7 s after the load end). The guard takes a bar down only when it
/// fills this soon after the events started; a later bar is a real attempt (a guest that walks into the fog first).
pub const GUARD_STALE: Duration = Duration::from_secs(5);
/// The same window counted from the load end when the events' start was not seen (draw_watch saw no instruction).
pub const GUARD_STALE_NO_EVENTS: Duration = Duration::from_secs(8);

/// Why a wipe is owed (decision 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipeWhy {
    /// This player's own death found no other player alive while its fight was on (`gate_start`).
    AllDownHere,
    /// This player's held death was let go because every other player is down or gone (`release_early`).
    HeldReleased,
    /// The host's "death reset pending" notice (kind 51), taken while this guest was dead, held or restarting.
    HostNotice,
}

impl WipeWhy {
    /// The wipe line's reason text.
    pub fn text(self) -> &'static str {
        match self {
            WipeWhy::AllDownHere => "all down here",
            WipeWhy::HeldReleased => "held death released",
            WipeWhy::HostNotice => "host's notice",
        }
    }

    /// Whether this game saw the wipe itself (the host's notice is sent only for such a wipe, decision 9).
    pub fn seen_here(self) -> bool {
        !matches!(self, WipeWhy::HostNotice)
    }
}

/// Whether this player's own death leaves a wipe here (decisions 1, 5, 6): in a session, its fight on, this player dead,
/// no other player alive (by its copy or its fresh place message) and (review of spec 05, findings 9 and 11) the other
/// player SEEN down (`down_seen`: its copy present at entry status 4 reading dead, or its fresh place message saying
/// dead). A missing or rebuilding copy with no fresh place is not evidence: no wipe. A death with another player alive
/// owes nothing.
pub fn wipe_here(in_session: bool, fight: bool, own_dead: bool, other_alive: bool, down_seen: bool) -> bool {
    in_session && fight && own_dead && !other_alive && down_seen
}

/// Whether a guest acts on a wipe it owes (review of spec 05, findings 9 and 11): only once the host's notice (kind 51,
/// sent only after a wipe the host saw) confirmed it. Its own "no one else alive" or "held death released" are noted
/// and logged but read this game's copy of the host, which a rebuild can leave reading dead while the host fights on
/// (sweep F6): acting on them alone could clear a live fight's flags and take a live bar down (decision 5).
pub fn guest_acts(confirmed_by_host: bool) -> bool {
    confirmed_by_host
}

/// Whether the host's notice makes this guest owe a wipe (decision 9): only while this guest's own player is dead, held
/// or in its own death restart. A living guest owes nothing.
pub fn owe_on_notice(this_dead: bool, this_held: bool, own_restart: bool) -> bool {
    this_dead || this_held || own_restart
}

/// Whether the host sends the notice from its go-home (decision 9): a death restart of the host in a session that
/// follows a wipe it saw itself.
pub fn host_sends_notice(host: bool, in_session: bool, death_restart: bool, wiped_here: bool) -> bool {
    host && in_session && death_restart && wiped_here
}

/// Whether the load-end guard takes a bar down (decision 3): a filled slot while the guard is armed and a wipe is owed.
/// A bar without a wipe owed is only logged (whatever the host's place says). Review of spec 05 (findings 8 and 11):
/// also only the wiped fight's bar (`its_fight`: one of its bosses or a boss of its blocks), only a stale refill
/// (`stale_window`, [`stale_refill_window`]) and never while the host's place, sent since this load ended, says it
/// fights (`host_fighting`): a real new attempt keeps its bar.
pub fn guard_acts(bar_filled: bool, wipe_owed: bool, armed: bool, its_fight: bool, stale_window: bool, host_fighting: bool) -> bool {
    bar_filled && wipe_owed && armed && its_fight && stale_window && !host_fighting
}

/// Whether a bar fill is early enough to be the wipe's stale refill: within [`GUARD_STALE`] of the load's events
/// starting (`since_events`), or, when their start was not seen, within [`GUARD_STALE_NO_EVENTS`] of the load end.
pub fn stale_refill_window(since_load_end: Duration, since_events: Option<Duration>) -> bool {
    match since_events {
        Some(e) => e <= GUARD_STALE,
        None => since_load_end <= GUARD_STALE_NO_EVENTS,
    }
}

/// Whether the guard is armed at `since_load_end` after an own load end.
pub fn guard_armed(since_load_end: Duration) -> bool {
    since_load_end < GUARD_ARMED
}

/// Whether another player counts as alive for a held death (decision 7): this game's copy of it alive, or (`switch`:
/// `hold_by_place`) its place message `place = (alive, age, in this fight's map)` alive, fresh (within
/// [`PLACE_FRESH`]) and in this fight's map. A place older than that or saying dead counts as gone.
pub fn other_alive(copy_alive: bool, switch: bool, place: Option<(bool, Duration, bool)>) -> bool {
    copy_alive || (switch && place.is_some_and(|(alive, age, here)| alive && age <= PLACE_FRESH && here))
}

/// Another player's fresh place message as a held death reads it (docs/plans/2026-12-08/04 decision 9): alive, fresh
/// (within [`PLACE_FRESH`]), its fight bit, and whether its place is in this fight's area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceView {
    pub alive: bool,
    pub fresh: bool,
    pub fight: bool,
    pub this_area: bool,
}

/// Whether another player counts as alive for a held death (spec 2026-12-08/04 decision 9; `rule` is the live switch
/// `intro_by_walker`): alive AND in this fight. A fresh place message decides when there is one (alive, the fight bit, in
/// this fight's area); with none, this game's living copy standing in the fight's chunk (`copy_in_chunk`, the nearby
/// rule's chunk test, no distance: an arena is larger than 50 m). An unreadable copy chunk with no place keeps build
/// 24's answer (counts), so a lost message never ends a live partner's fight. Rule off: build 24's
/// [`other_alive`] with `hold_by_place` on.
pub fn counts_for_hold(rule: bool, copy_alive: bool, copy_in_chunk: Option<bool>, place: Option<PlaceView>) -> bool {
    let fresh = place.filter(|p| p.fresh);
    if !rule {
        return copy_alive || fresh.is_some_and(|p| p.alive && p.this_area);
    }
    match fresh {
        Some(p) => p.alive && p.fight && p.this_area,
        None => copy_alive && copy_in_chunk != Some(false),
    }
}

/// `wipe_here`'s `down_seen` (spec 2026-12-08/04 decision 9): the other players seen down, or (rule on) alive but out of
/// this fight ("seen out"), so a walker alone in its fight owes the wipe. Rule off: build 24 (seen down only).
pub fn down_or_out(rule: bool, seen_down: bool, others_out: bool) -> bool {
    seen_down || (rule && others_out)
}

/// Whether the host confirms a guest's wipe in a fight the host is not in (spec 2026-12-08/04 decision 9): the session's
/// host, the host not in that fight, the guest's fresh place says dead in a fight. The host then sends the kind 51
/// notice for that guest.
pub fn host_confirms_absent_fight(host: bool, in_session: bool, host_in_that_fight: bool, guest_dead_in_fight: bool) -> bool {
    host && in_session && !host_in_that_fight && guest_dead_in_fight
}

/// Cross review of build 25: the host sends no absent-fight notice this long after a boss defeat it saw. A guest dead
/// after (or held through) a kill still says "dead, fight" for its own fight's tail (15 s after its own bar went off,
/// which follows the host's by the network's lag) plus a place's freshness ([`PLACE_FRESH`]); that is a kill, not a wipe.
pub const ABSENT_AFTER_DEFEAT: Duration = Duration::from_secs(30);

/// Cross review of build 25 (pure): whether a boss defeat this host saw `since_defeat` ago holds back the absent-fight
/// notice ([`ABSENT_AFTER_DEFEAT`]); none seen this session: no.
pub fn defeat_holds_notice(since_defeat: Option<Duration>) -> bool {
    since_defeat.is_some_and(|d| d <= ABSENT_AFTER_DEFEAT)
}

/// Cross review of build 25 (pure): spec 04 decision 9's rule ("alive AND in this fight", `rule` = the live switch
/// `intro_by_walker`) applies only to a death in a boss fight (`fight_recent`: this player's boss bar within the fight's
/// recency). Any other death keeps build 24's answer (another player alive by its copy or its place), so an open-world
/// death next to a living partner is held as before.
pub fn walker_rule_applies(rule: bool, fight_recent: bool) -> bool {
    rule && fight_recent
}

/// Review of the build 25 merge (3+ players, pure): the place view a held death reads, folded over every sender's newest
/// place (one view per sender). A sender that counts (fresh, alive, in a fight, in this area) wins; else a fresh living
/// one (alive but out of this fight); else a fresh one (dead); else any (stale). So a held third player's dead place
/// every second never hides a living fighter's, as `respawn_target::fresh_place_alive` since spec 13's review.
pub fn fold_places(each: impl IntoIterator<Item = PlaceView>) -> Option<PlaceView> {
    let rank = |p: &PlaceView| match (p.fresh, p.alive, p.fight && p.this_area) {
        (true, true, true) => 3,
        (true, true, false) => 2,
        (true, false, _) => 1,
        (false, ..) => 0,
    };
    each.into_iter().fold(None, |best: Option<PlaceView>, p| match best {
        Some(b) if rank(&b) >= rank(&p) => Some(b),
        _ => Some(p),
    })
}

/// The held death's missing time (decision 7): `None` while another player counts alive ([`other_alive`]), else since
/// the first frame it did not.
pub fn missing_since<T: Copy>(prev: Option<T>, other_alive: bool, now: T) -> Option<T> {
    if other_alive { None } else { Some(prev.unwrap_or(now)) }
}

/// Where a held death's camera goes (decision 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cam {
    /// This game's copy of the other player, alive.
    Copy,
    /// That player's copy (entry status 4) although it reads dead or stale: its place message says alive.
    CopyByPlace,
    /// No copy to follow: the death camera stays (no YOU DIED; the hold goes on).
    DeathCam,
}

/// The held death's camera (decision 7): the living copy; else, when the place says alive, the copy there whatever it
/// reads; else the death camera.
pub fn camera(copy_alive: bool, copy_present: bool, place_alive: bool) -> Cam {
    if copy_alive {
        Cam::Copy
    } else if place_alive && copy_present {
        Cam::CopyByPlace
    } else {
        Cam::DeathCam
    }
}

/// Whether a temp event flag belongs to a map block (decision 2): a legacy map's flags are `AABB####` (area AA, block BB:
/// `flag / 10000 == AA * 100 + BB`, eight digits); an open-world tile's (area 60) are `10XXZZ####` (`flag / 10000 ==
/// 100000 + XX * 100 + ZZ`, the block's grid x and z). Other areas, and a block of 0 or `u32::MAX`, match nothing.
pub fn flag_in_block(flag: u32, block: u32) -> bool {
    if block == 0 || block == u32::MAX {
        return false;
    }
    let area = block >> 24;
    let (b1, b2) = ((block >> 16) & 0xff, (block >> 8) & 0xff);
    let head = flag / 10_000;
    match area {
        60 => (1_000_000_000..2_000_000_000).contains(&flag) && head == 100_000 + b1 * 100 + b2,
        a if a < 60 => (10_000_000..100_000_000).contains(&flag) && head == a * 100 + b1,
        _ => false,
    }
}

/// The ids of `on_now` that belong to one of `blocks` (decision 2: no cap), in `on_now`'s order.
pub fn ids_in_blocks(on_now: &[u32], blocks: &[u32]) -> Vec<u32> {
    on_now.iter().copied().filter(|id| blocks.iter().any(|b| flag_in_block(*id, *b))).collect()
}

/// A followed world reset's plan (decision 4): every on flag of the fight's blocks is cleared (none of them capped);
/// the other blocks keep the newest-`limit` rule; the host is asked about at most `limit` of the cleared or kept ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResetPlan {
    /// The ids the reset takes (cleared or kept by the caller's own rule), newest first.
    pub taken: Vec<u32>,
    /// The ids asked about (at most `limit`).
    pub asked: Vec<u32>,
    /// The ids left as they are (other blocks, over the limit).
    pub left: Vec<u32>,
    /// How many of the fight's block's ids the newest-`limit` rule alone would have left.
    pub fight_extra: usize,
}

/// [`ResetPlan`] for the on ids `on_now` (newest first), the fight's `blocks` and the ask `limit`.
pub fn reset_plan(on_now: &[u32], blocks: &[u32], limit: usize) -> ResetPlan {
    let in_fight = |id: u32| blocks.iter().any(|b| flag_in_block(id, *b));
    let mut plan = ResetPlan::default();
    let mut others = 0;
    for (i, &id) in on_now.iter().enumerate() {
        if in_fight(id) {
            plan.taken.push(id);
            if i >= limit {
                plan.fight_extra += 1;
            }
        } else if others < limit {
            others += 1;
            plan.taken.push(id);
        } else {
            plan.left.push(id);
        }
    }
    plan.asked = plan.taken.iter().copied().take(limit).collect();
    plan
}

/// The blocks a fight's boss bar handles name (the handle's high dword; global-set bosses, 0 or `u32::MAX`, have none),
/// each once; `own` is used when none does.
pub fn fight_blocks(handles: &[u64], own: Option<u32>) -> Vec<u32> {
    let mut blocks: Vec<u32> = Vec::new();
    for h in handles {
        if *h as u32 == u32::MAX {
            continue;
        }
        let b = (h >> 32) as u32;
        if b != 0 && b != u32::MAX && !blocks.contains(&b) {
            blocks.push(b);
        }
    }
    if blocks.is_empty()
        && let Some(o) = own.filter(|o| *o != 0 && *o != u32::MAX)
    {
        blocks.push(o);
    }
    blocks
}

/// The notice's `who`: the blocks in hex, comma separated (no name: a build 23 peer logs it in its unknown-kind line).
pub fn blocks_text(blocks: &[u32]) -> String {
    blocks.iter().map(|b| format!("{b:08x}")).collect::<Vec<_>>().join(",")
}

/// [`blocks_text`] read back (at most 8 blocks; anything unreadable: `None`).
pub fn parse_blocks(who: &str) -> Option<Vec<u32>> {
    if who.is_empty() {
        return Some(Vec::new());
    }
    let blocks = who.split(',').map(|b| u32::from_str_radix(b.trim(), 16).ok()).collect::<Option<Vec<u32>>>()?;
    (blocks.len() <= 8).then_some(blocks)
}

// ---- the Chapel's scripted loss for a host (docs/plans/2026-12-09/06-chapel-loss-for-both.md, PORT item 163) ----------

/// The SpEffect the Chapel's event applies at the fight's start (build 25: to entity 20000 on the host, about 26 s
/// before the host was held at 1 HP). Build 26 vetoed it, and the host was still held at 1 HP: it has no HP role (its
/// param: state info 69, HP change 0). Kept for the R1 param line only; the floor is [`IMMORTALITY_EVENT`]'s 2004[12].
pub const LOSS_FLOOR_EFFECT: i32 = 4290;
/// The scripted loss's event and its cutscene (2002[12]: cutscene 10010000 to the Stranded Graveyard's 18002020).
pub const LOSS_EVENT: u32 = 10_010_030;
pub const LOSS_CUTSCENE: i32 = 10_010_000;

/// docs/plans/2026-12-09b/02 (PORT item 171): what really holds the host at 1 HP. Event 10010031 (own world only: the
/// host) runs 2004[12] SetCharacterImmortality(10000, 1) once the fog is passed and (10000, 0) when the player leaves
/// the arena or the boss dies; 4290 has no HP role (build 26's R1 line).
pub const IMMORTALITY_EVENT: u32 = 10_010_031;
/// The instruction's bank and index (2004[12], SetCharacterImmortality: entity u32, enabled byte).
pub const IMMORTALITY_BANK: u32 = 2004;
pub const IMMORTALITY_INDEX: u32 = 12;
/// The player's entity id in the event (10000: this game's player).
pub const IMMORTALITY_ENTITY: u32 = 10_000;

/// Whether this 2004[12] is skipped (pure, decision 1): the Chapel's own event turning immortality ON for the player,
/// in a host's game ([`scripted_loss_veto`]: switch on, the loss map, boss not beaten, another player alive, this host
/// alive, not spent). The off instruction, other events and a guest always run.
pub fn chapel_immortality_skip(event: u32, bank: u32, idx: u32, args: (u32, u8), host_lobby: bool, v: LossView) -> bool {
    event == IMMORTALITY_EVENT
        && bank == IMMORTALITY_BANK
        && idx == IMMORTALITY_INDEX
        && args.0 == IMMORTALITY_ENTITY
        && args.1 != 0
        && host_lobby
        && scripted_loss_veto(v)
}

/// What the scripted loss's rules read for this game (pure input).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LossView {
    /// Live switch `scripted_loss_host_dies`.
    pub switch_on: bool,
    /// This game is the session's host (the world owner with the floor).
    pub host: bool,
    /// This player is in a scripted-loss map (the Chapel, 0xA010000).
    pub loss_map: bool,
    /// The loss's boss is beaten (10010800).
    pub boss_beaten: bool,
    /// Other players alive in this game's world.
    pub others_alive: u32,
    /// This player is alive.
    pub own_alive: bool,
    /// The floor (the host's immortality, 2004[12]) was skipped in this load.
    pub vetoed: bool,
    /// The floor was put back in this load (nobody else alive).
    pub restored: bool,
    /// A veto was already followed by a load with the boss not beaten in this session: the next fight is vanilla.
    pub spent: bool,
}

/// What the held scripted-loss instruction (10010030's 2002[12]) does this step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossEnd {
    /// The boss is beaten: the game's own scene plays for everyone (the normal release).
    Won,
    /// Nobody is alive: the wipe's death restart loads, and the load drops the waiting instruction (still answered 0).
    Wipe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The game's own handler.
    Vanilla,
    /// Answered 0 (asked again next frame): the host is held and a partner fights on.
    Hold,
    /// The fight ended.
    Release(LossEnd),
}

/// Whether the floor (the immortality instruction, [`chapel_immortality_skip`]) is skipped (pure, decision 1): a living host in the loss's map, boss not beaten,
/// another player alive, the switch on and not spent. Alone (nobody else alive): vanilla.
pub fn scripted_loss_veto(v: LossView) -> bool {
    v.switch_on && v.host && v.loss_map && !v.boss_beaten && v.others_alive > 0 && v.own_alive && !v.spent
}

/// Whether the floor is put back (pure, decision 4): vetoed in this load, this host alive, nobody else alive, the boss
/// not beaten: from here the loss is the game's own (the host at 1 HP plays the story move).
pub fn scripted_loss_restore(v: LossView) -> bool {
    v.switch_on && v.host && v.loss_map && v.vetoed && !v.restored && v.own_alive && v.others_alive == 0 && !v.boss_beaten
}

/// Whether this host's floor is off in this load (pure): vetoed and not put back. boss_rules then treats its death as
/// any boss death (held, spectating) instead of the story's.
pub fn floor_off(v: LossView) -> bool {
    v.switch_on && v.host && v.loss_map && v.vetoed && !v.restored
}

/// The scripted loss instruction's step (pure, decisions 2-3): held while this host is down with the floor off and a
/// partner fights on; the boss beaten releases it (the scene for everyone); nobody alive leaves it to the wipe's load.
pub fn scripted_loss_held(v: LossView) -> Hold {
    if !floor_off(v) {
        return Hold::Vanilla;
    }
    if v.boss_beaten {
        Hold::Release(LossEnd::Won)
    } else if v.own_alive {
        Hold::Vanilla
    } else if v.others_alive == 0 {
        Hold::Release(LossEnd::Wipe)
    } else {
        Hold::Hold
    }
}

/// docs/plans/2026-12-11/02-chapel-floor-kill.md (live switch `chapel_floor_kill`, PORT item 187): the host held at 1 HP
/// although its floor is off (pure). Builds 25-27: the host reached 1 HP and stayed there with 4290 vetoed (build 26) and
/// with the immortality 2004[12] skipped (build 27): a third floor whose source is not known. 10010030 then fires by
/// hp==1 and its scene took both players to the graveyard. Here: with the floor off in this load, the host alive (any
/// HP of 1 or more, see below), the boss not beaten and a partner alive, the host is put down (its HP written 0), so its death is
/// held like any boss death while the partner fights on.
///
/// Revised after review (2026-12-12): any HP of 1 or more counts (the caller is 10010030's scene instruction, asked only
/// once the event fired, so a living host there is held by some floor whatever its HP reads), and the kill is one step
/// of [`floor_kill_step`]: HP 0 written every frame for up to [`FLOOR_KILL_MAX_MS`], then the game's own scene (build 27,
/// never a soft lock). A partner down first makes this false (nobody to fight on): the game's own loss.
pub fn floor_kill_due(switch_on: bool, v: LossView, hp: Option<i32>) -> bool {
    switch_on && floor_off(v) && v.own_alive && hp.is_some_and(|h| h >= 1) && v.others_alive > 0 && !v.boss_beaten
}

/// How long the floor kill writes HP 0 before it gives up and lets the game's own scene play (ms).
pub const FLOOR_KILL_MAX_MS: u64 = 2_000;

/// One frame of the floor kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorKill {
    /// Not due: the other rules decide.
    Off,
    /// Write HP 0 again and hold the scene this frame.
    Write,
    /// The host stayed alive past [`FLOOR_KILL_MAX_MS`]: run the game's own scene (both to the graveyard, build 27).
    GiveUp,
}

/// The floor kill's step (pure): `since_first_ms` is how long ago this load's first write was (`None`: this is it).
pub fn floor_kill_step(due: bool, since_first_ms: Option<u64>) -> FloorKill {
    if !due {
        return FloorKill::Off;
    }
    match since_first_ms {
        Some(ms) if ms > FLOOR_KILL_MAX_MS => FloorKill::GiveUp,
        _ => FloorKill::Write,
    }
}

/// docs/plans/2026-12-11/02 revised (live switch `chapel_4290_veto`): whether the event script's apply of 4290 is
/// vetoed (pure). Builds 26 and 27 each turned one of the two candidate floors off (26: 4290; 27: the immortality
/// 2004[12]) and the host was held at 1 HP both times; they were never both off. With both switches on, 4290 is
/// vetoed under the same conditions as the immortality skip ([`scripted_loss_veto`]).
///
/// Second review (2026-12-12): only on the player entities, this game's player (10000) or the players' group (20000,
/// the target build 25 logged for 4290 at the fight's start); 4290 on any other character still applies.
pub fn chapel_4290_veto(switch_on: bool, effect: i32, entity: u32, from_event_script: bool, veto_ok: bool) -> bool {
    switch_on && effect == LOSS_FLOOR_EFFECT && LOSS_FLOOR_ENTITIES.contains(&entity) && from_event_script && veto_ok
}

/// The entities a 4290 veto covers: this game's player and the players' group.
pub const LOSS_FLOOR_ENTITIES: [u32; 2] = [IMMORTALITY_ENTITY, 20_000];

/// How long a released wipe waits for its load before the game's own scene runs (ms): a wipe's load comes within
/// seconds of the last death, so a longer wait means the host is not really dead (a floor not known), and the game's
/// scene (build 27, both to the graveyard) is better than a soft lock (second review, 2026-12-12).
pub const WIPE_WAIT_MAX_MS: u64 = 20_000;

/// Whether a released wipe still waits for its load (pure): `since_ms` is how long it has waited.
pub fn wipe_still_waits(since_ms: u64) -> bool {
    since_ms <= WIPE_WAIT_MAX_MS
}

/// Whether a veto is spent (pure, the loop guard): a load came after a veto in this session with the boss not beaten
/// (a wipe's restart, or leaving), so the next Chapel fight keeps the game's floor and its story move.
pub fn veto_spent(vetoed_load: Option<u32>, load: u32, boss_beaten: bool) -> bool {
    vetoed_load.is_some_and(|l| l != load) && !boss_beaten
}

#[cfg(test)]
mod tests {

    /// docs/plans/2026-12-11/02: the floor kill (build 27's 22:42:35: HP 1 with 2004[12] skipped, the guest alive).
    #[test]
    fn a_host_held_at_1_hp_with_the_floor_off_is_put_down() {
        let v = LossView { switch_on: true, host: true, loss_map: true, others_alive: 1, own_alive: true, vetoed: true, ..LossView::default() };
        assert!(floor_kill_due(true, v, Some(1)));
        assert!(!floor_kill_due(false, v, Some(1)), "switch off: build 27");
        assert!(floor_kill_due(true, v, Some(2)), "revised: any living HP once the event fired");
        assert!(!floor_kill_due(true, LossView { vetoed: false, ..v }, Some(1)), "the floor is the game's (alone or spent)");
        assert!(!floor_kill_due(true, LossView { restored: true, ..v }, Some(1)), "put back: the loss is the game's");
        assert!(!floor_kill_due(true, LossView { others_alive: 0, ..v }, Some(1)), "nobody else alive");
        assert!(!floor_kill_due(true, LossView { boss_beaten: true, ..v }, Some(1)), "won");
        assert!(!floor_kill_due(true, LossView { own_alive: false, ..v }, Some(0)), "already down");
    }
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// Spec 2026-12-09/06: the host drops while the guest fights on: the floor is vetoed at the fight's start, the
    /// host's death is a real one (floor off), and its scene waits while the guest is alive.
    #[test]
    fn the_host_dies_while_the_partner_fights() {
        let start = LossView { switch_on: true, host: true, loss_map: true, others_alive: 1, own_alive: true, ..LossView::default() };
        assert!(scripted_loss_veto(start));
        // Spec 2026-12-09b/02: the veto is the skip of 10010031's 2004[12](10000, 1).
        assert!(chapel_immortality_skip(IMMORTALITY_EVENT, 2004, 12, (10_000, 1), true, start));
        let down = LossView { own_alive: false, vetoed: true, ..start };
        assert!(floor_off(down));
        assert_eq!(scripted_loss_held(down), Hold::Hold);
        assert!(!scripted_loss_restore(down), "a dead host gets no floor back");
        assert_eq!(scripted_loss_held(LossView { own_alive: true, ..down }), Hold::Vanilla, "alive: the game's own step");
        assert_eq!(scripted_loss_held(LossView { boss_beaten: true, ..down }), Hold::Release(LossEnd::Won));
        assert!(!scripted_loss_veto(LossView { switch_on: false, ..start }), "off: build 25");
        assert!(!scripted_loss_veto(LossView { host: false, ..start }), "a guest has no floor");
        assert!(!scripted_loss_veto(LossView { loss_map: false, ..start }));
        assert!(!scripted_loss_veto(LossView { boss_beaten: true, ..start }));
        assert!(!scripted_loss_veto(LossView { spent: true, ..start }), "the loop guard");
    }

    /// Alone, or once nobody else is alive, the loss is the game's: no veto, and a vetoed floor comes back.
    #[test]
    fn alone_the_loss_is_vanilla() {
        let alone = LossView { switch_on: true, host: true, loss_map: true, own_alive: true, ..LossView::default() };
        assert!(!scripted_loss_veto(alone));
        assert_eq!(scripted_loss_held(alone), Hold::Vanilla);
        let partner_down = LossView { vetoed: true, ..alone };
        assert!(scripted_loss_restore(partner_down));
        let restored = LossView { restored: true, ..partner_down };
        assert!(!scripted_loss_restore(restored), "once");
        assert!(!floor_off(restored));
        assert_eq!(scripted_loss_held(LossView { own_alive: false, ..restored }), Hold::Vanilla, "the floor is back: the story's");
    }

    /// Spec 2026-12-09b/02: only the Chapel event's immortality ON for this player, in a host's game with the veto due, is
    /// skipped; the off instruction, other events, entities, instructions and a guest run.
    #[test]
    fn only_the_chapel_immortality_on_the_host_is_skipped() {
        let v = LossView { switch_on: true, host: true, loss_map: true, others_alive: 1, own_alive: true, ..LossView::default() };
        assert!(chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 1), true, v));
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 0), true, v), "the off instruction runs");
        assert!(!chapel_immortality_skip(10_010_030, 2004, 12, (10_000, 1), true, v), "another event");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_010_800, 1), true, v), "another entity");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 8, (10_000, 1), true, v), "another instruction");
        assert!(!chapel_immortality_skip(10_010_031, 2003, 12, (10_000, 1), true, v), "another bank");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 1), false, v), "a guest's game");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 1), true, LossView { others_alive: 0, ..v }), "alone");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 1), true, LossView { switch_on: false, ..v }), "off");
        assert!(!chapel_immortality_skip(10_010_031, 2004, 12, (10_000, 1), true, LossView { spent: true, ..v }), "spent");
    }

    /// Nobody alive: the hold ends with the wipe (its load drops the instruction); a later load spends the veto.
    #[test]
    fn a_wipe_releases_the_hold() {
        let wipe = LossView { switch_on: true, host: true, loss_map: true, vetoed: true, ..LossView::default() };
        assert_eq!(scripted_loss_held(wipe), Hold::Release(LossEnd::Wipe));
        assert!(veto_spent(Some(7), 8, false));
        assert!(!veto_spent(Some(7), 7, false), "the same load");
        assert!(!veto_spent(Some(7), 8, true), "won");
        assert!(!veto_spent(None, 8, false));
        assert_eq!(LOSS_FLOOR_EFFECT, 4290);
    }

    #[test]
    fn wipe_owed_only_when_every_other_player_is_down() {
        // Godrick, 02:19: the host died first (held at HP 0), then the guest; the guest's copy of the host reads dead.
        assert!(wipe_here(true, true, true, false, true));
        assert!(!wipe_here(true, true, true, true, true), "another player alive");
        assert!(!wipe_here(true, false, true, false, true), "no fight: a field death");
        assert!(!wipe_here(false, true, true, false, true), "alone");
        assert!(!wipe_here(true, true, false, false, true), "this player alive");
        // A fresh place saying alive keeps the other player alive, so no wipe.
        let alive = other_alive(false, true, Some((true, MS(500), true)));
        assert!(!wipe_here(true, true, true, alive, true));
        // A stale place with the copy seen dead, or a fresh place saying dead: a wipe.
        assert!(wipe_here(true, true, true, other_alive(false, true, Some((true, MS(2500), true))), true));
        assert!(wipe_here(true, true, true, other_alive(false, true, Some((false, MS(100), true))), true));
        assert!(WipeWhy::AllDownHere.seen_here() && WipeWhy::HeldReleased.seen_here() && !WipeWhy::HostNotice.seen_here());
    }

    /// Review of spec 05 (findings 9 and 11): a missing or rebuilding copy of the other player with no fresh place
    /// message is no evidence that it is down (sweep F6: the host's rebuilt copy of the living guest failed the alive
    /// test): no wipe; and a guest acts on a wipe only once the host's notice confirmed it.
    #[test]
    fn a_missing_copy_is_not_a_wipe() {
        assert!(!wipe_here(true, true, true, false, false), "copy none or stale, no place: unknown");
        assert!(!guest_acts(false), "the guest's own reading alone");
        assert!(guest_acts(true), "the host's notice");
    }

    #[test]
    fn a_guest_death_with_the_host_alive_owes_nothing() {
        // The guest dies, the host fights on (its copy alive): held, no wipe; its reload rejoins a live fight.
        assert!(!wipe_here(true, true, true, other_alive(true, true, None), false));
        assert!(!wipe_here(true, true, true, other_alive(true, false, None), false));
        // Nor does the host send its notice for a death that was not a wipe.
        assert!(!host_sends_notice(true, true, true, false));
    }

    #[test]
    fn a_living_guest_ignores_the_hosts_notice() {
        assert!(!owe_on_notice(false, false, false));
        assert!(owe_on_notice(true, false, false));
        assert!(owe_on_notice(false, true, false));
        assert!(owe_on_notice(false, false, true));
    }

    #[test]
    fn the_host_sends_the_notice_only_after_a_wipe() {
        assert!(host_sends_notice(true, true, true, true));
        assert!(!host_sends_notice(false, true, true, true), "a guest never sends it");
        assert!(!host_sends_notice(true, false, true, true), "no session");
        assert!(!host_sends_notice(true, true, false, true), "not a death restart");
        assert!(!host_sends_notice(true, true, true, false), "the guest lives");
    }

    #[test]
    fn guard_acts_only_on_a_filled_slot_with_a_wipe_owed() {
        assert!(guard_acts(true, true, true, true, true, false));
        assert!(!guard_acts(false, true, true, true, true, false));
        assert!(!guard_acts(true, true, false, true, true, false));
        // A peaceful host's place alone never acts: no wipe owed, no action.
        assert!(!guard_acts(true, false, true, true, true, false));
        assert!(guard_armed(MS(14_999)));
        assert!(!guard_armed(GUARD_ARMED));
    }

    /// Review of spec 05 (findings 8 and 11): with a wipe owed, the guard takes down only the wiped fight's stale
    /// refill. Margit, G 02:00: the bar came back 17 ms after the events started (2.7 s after the load end) -> taken
    /// down. A guest that walks back through the fog 8-12 s after its load end, a bar of another fight, or a host whose
    /// fresh place says it fights -> the bar stays (log only).
    #[test]
    fn the_guard_leaves_a_real_retry_alone() {
        let stale = stale_refill_window(MS(2_717), Some(MS(17)));
        assert!(stale);
        assert!(guard_acts(true, true, true, true, stale, false), "the stale refill");
        let retry = stale_refill_window(MS(9_000), Some(MS(6_300)));
        assert!(!retry);
        assert!(!guard_acts(true, true, true, true, retry, false), "a guest back through the fog");
        assert!(!guard_acts(true, true, true, false, true, false), "another boss's bar");
        assert!(!guard_acts(true, true, true, true, true, true), "the host fights");
        // The events' start not seen: counted from the load end.
        assert!(stale_refill_window(MS(7_000), None));
        assert!(!stale_refill_window(MS(8_500), None));
    }

    /// Decision 7 (sweep F6, Godrick death 2): the host's copy of the guest was rebuilt by its own load and read not
    /// alive; the guest's fresh place said alive. The hold starts and its missing time never starts while the place
    /// messages keep coming; a stale or dead place lets it go after `PARTNER_GONE` (3 s) as today.
    #[test]
    fn the_place_message_keeps_the_hold() {
        let gone = Duration::from_secs(3);
        let place = |alive: bool, age: u64| Some((alive, MS(age), true));
        assert!(other_alive(false, true, place(true, 200)), "held by the place");
        assert!(!other_alive(false, false, place(true, 200)), "hold_by_place off: build 23");
        assert!(!other_alive(false, true, Some((true, MS(200), false))), "a place in another map");
        let t0 = Duration::ZERO;
        let mut missing = None;
        for frame in 0..240u64 {
            let now = t0 + MS(frame * 16);
            missing = missing_since(missing, other_alive(false, true, place(true, frame % 60 * 16)), now);
            assert!(missing.is_none_or(|m: Duration| now - m < gone));
        }
        assert!(missing.is_none(), "not released after 3 s");
        // Stale place: released 3 s later.
        let mut missing = None;
        let mut released = None;
        for frame in 0..400u64 {
            let now = t0 + MS(frame * 16);
            missing = missing_since(missing, other_alive(false, true, place(true, 2_100 + frame * 16)), now);
            if released.is_none() && missing.is_some_and(|m: Duration| now - m >= gone) {
                released = Some(now);
            }
        }
        assert!(released.is_some());
        // Dead place: released too.
        let mut missing = None;
        missing = missing_since(missing, other_alive(false, true, place(false, 10)), t0);
        missing = missing_since(missing, other_alive(false, true, place(false, 10)), t0 + gone);
        assert!(missing.is_some_and(|m| t0 + gone - m >= gone));
    }

    #[test]
    fn camera_falls_back_to_the_copy_by_place_then_the_death_cam() {
        assert_eq!(camera(true, true, false), Cam::Copy);
        assert_eq!(camera(true, true, true), Cam::Copy);
        assert_eq!(camera(false, true, true), Cam::CopyByPlace);
        assert_eq!(camera(false, false, true), Cam::DeathCam, "no copy here: the death camera stays");
        assert_eq!(camera(false, true, false), Cam::DeathCam);
    }

    #[test]
    fn flags_belong_to_their_map_block() {
        // Stormveil (m10_00_00_00): Margit's fight-start flag and Godrick's.
        assert!(flag_in_block(10_002_860, 0x0A00_0000));
        assert!(flag_in_block(10_002_805, 0x0A00_0000));
        assert!(!flag_in_block(10_002_860, 0x0A01_0000), "the Chapel is block 1");
        assert!(flag_in_block(10_012_805, 0x0A01_0000));
        // An open-world tile (m60_42_36_00).
        assert!(flag_in_block(1_042_362_800, 0x3C2A_2400));
        assert!(!flag_in_block(1_042_372_800, 0x3C2A_2400));
        assert!(!flag_in_block(71_800, 0x0A00_0000), "a grace flag of another range");
        assert!(!flag_in_block(10_002_860, 0), "no block");
        assert_eq!(ids_in_blocks(&[10_002_860, 71_800, 10_002_805], &[0x0A00_0000]), vec![10_002_860, 10_002_805]);
    }

    /// Decision 2: the wipe's reset has no cap (G 02:00:58: the 56 cap left 118 others on).
    #[test]
    fn the_wipe_ids_have_no_cap() {
        let on: Vec<u32> = (0..174).map(|i| 10_002_000 + i).collect();
        assert_eq!(ids_in_blocks(&on, &[0x0A00_0000]).len(), 174);
    }

    #[test]
    fn a_followed_reset_takes_the_whole_fight_block() {
        // Newest first: 60 other-block ids, then 30 of the fight's block.
        let mut on: Vec<u32> = (0..60).map(|i| 11_052_000 + i).collect();
        on.extend((0..30).map(|i| 10_002_800 + i));
        let plan = reset_plan(&on, &[0x0A00_0000], 56);
        assert_eq!(plan.taken.len(), 56 + 30);
        assert_eq!(plan.left.len(), 4);
        assert_eq!(plan.asked.len(), 56);
        assert_eq!(plan.fight_extra, 30, "every fight id was past the newest 56");
        // No fight block: the newest-56 rule alone.
        let plan = reset_plan(&on, &[], 56);
        assert_eq!((plan.taken.len(), plan.left.len(), plan.fight_extra), (56, 34, 0));
    }

    #[test]
    fn fight_blocks_come_from_the_bar_handles() {
        let h = |block: u32, sel: u32| (u64::from(block) << 32) | u64::from(sel);
        assert_eq!(fight_blocks(&[h(0x0A00_0000, 5), u64::MAX, h(0x0A00_0000, 6)], Some(0x0A01_0000)), vec![0x0A00_0000]);
        assert_eq!(fight_blocks(&[u64::MAX; 3], Some(0x0A01_0000)), vec![0x0A01_0000]);
        assert_eq!(fight_blocks(&[h(0, 5)], None), Vec::<u32>::new());
        let text = blocks_text(&[0x0A00_0000, 0x3C2A_2400]);
        assert_eq!(text, "0a000000,3c2a2400");
        assert_eq!(parse_blocks(&text), Some(vec![0x0A00_0000, 0x3C2A_2400]));
        assert_eq!(parse_blocks(""), Some(Vec::new()));
        assert_eq!(parse_blocks("zz"), None);
    }

    const IN_FIGHT: PlaceView = PlaceView { alive: true, fresh: true, fight: true, this_area: true };

    #[test]
    fn a_far_alive_partner_does_not_hold_the_walker() {
        // Alive, fresh, no fight: out.
        let out = PlaceView { fight: false, ..IN_FIGHT };
        assert!(!counts_for_hold(true, true, Some(true), Some(out)));
        // Alive in a fight of another area: out.
        assert!(!counts_for_hold(true, true, None, Some(PlaceView { this_area: false, ..IN_FIGHT })));
        // No place, the copy in another chunk: out.
        assert!(!counts_for_hold(true, true, Some(false), None));
    }

    #[test]
    fn a_partner_in_the_fight_still_holds() {
        assert!(counts_for_hold(true, true, Some(true), Some(IN_FIGHT)));
        // The copy unread or dead-looking but its fresh place in this fight: counts.
        assert!(counts_for_hold(true, false, None, Some(IN_FIGHT)));
        assert!(counts_for_hold(true, true, Some(true), None));
        // A fresh place saying dead: not alive.
        assert!(!counts_for_hold(true, true, Some(true), Some(PlaceView { alive: false, ..IN_FIGHT })));
    }

    #[test]
    fn no_place_and_an_unreadable_copy_keeps_build_24() {
        assert!(counts_for_hold(true, true, None, None));
        assert!(!counts_for_hold(true, false, None, None));
        // A stale place is no place.
        let stale = PlaceView { fresh: false, fight: false, ..IN_FIGHT };
        assert!(counts_for_hold(true, true, None, Some(stale)));
    }

    #[test]
    fn out_of_the_fight_counts_as_seen_for_the_wipe() {
        assert!(down_or_out(true, false, true));
        assert!(down_or_out(true, true, false));
        assert!(!down_or_out(true, false, false));
        assert!(wipe_here(true, true, true, false, down_or_out(true, false, true)));
    }

    #[test]
    fn the_host_confirms_only_a_fight_it_is_not_in() {
        assert!(host_confirms_absent_fight(true, true, false, true));
        assert!(!host_confirms_absent_fight(true, true, true, true));
        assert!(!host_confirms_absent_fight(false, true, false, true));
        assert!(!host_confirms_absent_fight(true, false, false, true));
        assert!(!host_confirms_absent_fight(true, true, false, false));
    }

    #[test]
    fn a_kill_holds_the_absent_fight_notice_back() {
        assert!(defeat_holds_notice(Some(Duration::ZERO)));
        assert!(defeat_holds_notice(Some(ABSENT_AFTER_DEFEAT)));
        assert!(!defeat_holds_notice(Some(ABSENT_AFTER_DEFEAT + Duration::from_millis(1))));
        assert!(!defeat_holds_notice(None));
        // The case of the review: the guest's tail (15 s) plus freshness still fits inside the quiet time.
        assert!(ABSENT_AFTER_DEFEAT >= Duration::from_secs(15) + PLACE_FRESH);
    }

    #[test]
    fn the_walker_rule_applies_only_in_a_fight() {
        assert!(walker_rule_applies(true, true));
        assert!(!walker_rule_applies(true, false));
        assert!(!walker_rule_applies(false, true));
        // An open-world death next to a living partner whose place says no fight: build 24 (held).
        let no_fight = PlaceView { fight: false, ..IN_FIGHT };
        assert!(counts_for_hold(walker_rule_applies(true, false), true, Some(true), Some(no_fight)));
        assert!(!counts_for_hold(walker_rule_applies(true, true), true, Some(true), Some(no_fight)));
    }

    #[test]
    fn a_living_fighters_place_outweighs_a_held_ones_dead_place() {
        let dead = PlaceView { alive: false, ..IN_FIGHT };
        let out = PlaceView { fight: false, ..IN_FIGHT };
        let stale = PlaceView { fresh: false, ..IN_FIGHT };
        // Either order: the living fighter counts.
        assert_eq!(fold_places([dead, IN_FIGHT]), Some(IN_FIGHT));
        assert_eq!(fold_places([IN_FIGHT, dead]), Some(IN_FIGHT));
        assert!(counts_for_hold(true, true, Some(true), fold_places([dead, IN_FIGHT])));
        // Alive but out beats dead (seen out); dead beats stale; nothing: none.
        assert_eq!(fold_places([dead, out]), Some(out));
        assert_eq!(fold_places([stale, dead]), Some(dead));
        assert_eq!(fold_places([stale]), Some(stale));
        assert_eq!(fold_places([]), None);
        // One sender: as the newest place before (two players unchanged).
        for p in [dead, out, stale, IN_FIGHT] {
            assert_eq!(fold_places([p]), Some(p));
        }
    }

    #[test]
    fn rule_off_gives_build_24() {
        let out = PlaceView { fight: false, ..IN_FIGHT };
        for (copy, chunk, place) in [(true, Some(false), Some(out)), (false, None, Some(out)), (false, None, None), (true, None, None)] {
            assert_eq!(counts_for_hold(false, copy, chunk, place), other_alive(copy, true, place.map(|p| (p.alive, Duration::ZERO, p.this_area))));
        }
        assert!(!down_or_out(false, false, true));
        assert!(down_or_out(false, true, true));
    }

    #[test]
    fn floor_kill_writes_for_two_seconds_then_gives_up() {
        assert_eq!(floor_kill_step(false, None), FloorKill::Off);
        assert_eq!(floor_kill_step(true, None), FloorKill::Write, "the first write");
        assert_eq!(floor_kill_step(true, Some(16)), FloorKill::Write, "every frame after it");
        assert_eq!(floor_kill_step(true, Some(FLOOR_KILL_MAX_MS)), FloorKill::Write, "the edge still writes");
        assert_eq!(floor_kill_step(true, Some(FLOOR_KILL_MAX_MS + 1)), FloorKill::GiveUp, "never a soft lock");
    }

    #[test]
    fn floor_kill_needs_a_living_host_and_partner() {
        let v = LossView { switch_on: true, host: true, loss_map: true, others_alive: 1, own_alive: true, vetoed: true, ..LossView::default() };
        assert!(floor_kill_due(true, v, Some(1)));
        assert!(floor_kill_due(true, v, Some(37)));
        assert!(!floor_kill_due(true, v, Some(0)), "already down");
        assert!(!floor_kill_due(true, v, None), "no player read");
        assert!(!floor_kill_due(true, LossView { others_alive: 0, ..v }, Some(1)), "the partner died first: the game's loss");
    }

    #[test]
    fn the_4290_veto() {
        assert!(chapel_4290_veto(true, LOSS_FLOOR_EFFECT, 10_000, true, true));
        assert!(chapel_4290_veto(true, LOSS_FLOOR_EFFECT, 20_000, true, true), "the players' group");
        assert!(!chapel_4290_veto(true, LOSS_FLOOR_EFFECT, 10_010_800, true, true), "another character");
        assert!(!chapel_4290_veto(false, LOSS_FLOOR_EFFECT, 10_000, true, true), "switch off: build 27");
        assert!(!chapel_4290_veto(true, 4291, 10_000, true, true), "another effect");
        assert!(!chapel_4290_veto(true, LOSS_FLOOR_EFFECT, 10_000, false, true), "another caller");
        assert!(!chapel_4290_veto(true, LOSS_FLOOR_EFFECT, 10_000, true, false), "the immortality skip's conditions not met");
    }

    #[test]
    fn a_released_wipe_stops_waiting() {
        assert!(wipe_still_waits(0));
        assert!(wipe_still_waits(WIPE_WAIT_MAX_MS));
        assert!(!wipe_still_waits(WIPE_WAIT_MAX_MS + 1), "no load 20 s after the wipe: the game's scene");
    }
}
