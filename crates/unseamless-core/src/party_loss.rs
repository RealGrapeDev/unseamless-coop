//! Where a script asks "is the player dead" or "how much HP is left", the whole party answers: the pure decisions behind
//! the cdylib's `party_view.rs` and `boss_rules.rs` (docs/plans/2026-12-28/05-the-loss-asks-the-whole-party.md, PORT item
//! 190, live switches `scripted_loss_host_dies` and `held_host_alive`).
//!
//! Static analysis of 2.7.2.0 and of its event scripts (ids, instruction indexes and numbers only). Two questions about
//! entity 10000 (each game's own player) decide a fight for everybody:
//! - the Chapel's loss, 10010030, asked in the host's world only: it passes when the host is dead, or at exactly 1 HP while
//!   the boss lives. When it passes there, the game's own message 0x31 makes the guest's copy pass too. While another player
//!   stands in the fight both tests are answered "no" ([`loss_gate`], [`mask`]), and the host is not held at 1 HP
//!   ([`floor_write`]).
//! - a boss's next step (its second phase, its defeat) that ends, or waits, for a dead host ([`dead_step`]). While the host's
//!   death is held and a guest fights on, the player reads alive and at full HP there ([`held_answer`]). A step with a branch
//!   of its own for a host that lies dead inside the arena, and an end for one that lies outside, reads the player inside.
use std::time::Duration;

use crate::fog_rules::ParamEntry;
use crate::party_place::{Ins, Known, LOCAL_PLAYER, decides, known};

/// The Chapel's loss: the event that decides it (own world only), its map, the flag its wait asks for (the fight has begun),
/// its boss's flag, and the flag "the opening is over" (set in the Stranded Graveyard; the event ends at its start with it
/// on).
pub const LOSS_EVENT: u32 = 10_010_030;
pub const LOSS_MAP: u32 = 0x0A01_0000;
pub const FIGHT_BEGUN_FLAG: u32 = 10_010_801;
pub const LOSS_BOSS_FLAG: u32 = 10_010_800;
pub const OPENING_OVER_FLAG: u32 = 101;
/// The graveyard's arrival scene after a loss: its map, event, scene and the instruction that plays it (2002[3]).
pub const ARRIVAL_MAP: u32 = 0x1200_0000;
pub const ARRIVAL_EVENT: u32 = 18_000_020;
pub const ARRIVAL_SCENE: i32 = 60_430_000;
/// Event 10010031 holds the player at 1 HP while the Chapel's fight is on: 2004[12] (SetCharacterImmortality: entity u32,
/// enabled byte), on once the fog is passed, off when the player leaves the arena or the boss dies.
pub const IMMORTALITY_EVENT: u32 = 10_010_031;
pub const IMMORTALITY_BANK: u32 = 2004;
pub const IMMORTALITY_INDEX: u32 = 12;

/// Another player that is only missing (not seen down) still counts as standing this long.
pub const MISSING_COUNTS: Duration = Duration::from_secs(3);
/// The arrival scene waits at most this long for the players that come along.
pub const ARRIVAL_WAIT: Duration = Duration::from_secs(15);

/// Whether another player still stands in the fight (pure). `counts`: one counts for a held death
/// ([`crate::wipe::counts_for_hold`]). `seen_down`: the others are seen dead. `missing_for`: since when none counts. Seen
/// down ends it at once; a copy that is being rebuilt, or a late place message, does not.
pub fn standing(counts: bool, seen_down: bool, missing_for: Option<Duration>) -> bool {
    counts || (!seen_down && missing_for.is_some_and(|d| d < MISSING_COUNTS))
}

/// What the Chapel's loss looks like on this game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LossView {
    /// Live switch `scripted_loss_host_dies`.
    pub switch_on: bool,
    /// Everything the rule needs is in place: the dead test, the HP test, the 2004 handler and the immortality write.
    pub charted: bool,
    /// This game is the session's host.
    pub host: bool,
    /// This player is in the Chapel ([`LOSS_MAP`]).
    pub loss_map: bool,
    /// The boss is beaten ([`LOSS_BOSS_FLAG`]).
    pub boss_beaten: bool,
    /// The loss is behind this world already ([`OPENING_OVER_FLAG`], or [`LOSS_EVENT`]'s own flag).
    pub lost_before: bool,
    /// Another player stands in the fight ([`standing`]).
    pub standing: bool,
}

/// Whether the Chapel's loss is not decided by this host's own body (pure, decision 2).
pub fn loss_gate(v: LossView) -> bool {
    v.switch_on && v.charted && v.host && v.loss_map && !v.boss_beaten && !v.lost_before && v.standing
}

/// Whether the host's death is one the gate already covered (pure, decision 3). Kept until this player is alive again or a
/// load ran, so a win that comes between the death and the restart does not turn it into a loss. It starts at 0 HP: the
/// game's dead test follows seconds later, at the end of the death animation.
pub fn latch(before: bool, gate: bool, own_alive: Option<bool>, new_load: bool) -> bool {
    !new_load && own_alive != Some(true) && (before || (gate && own_alive == Some(false)))
}

/// Whether the event's two tests are answered "not lost" now (pure): the gate, or a covered death while another player still
/// stands.
pub fn mask(v: LossView, latched: bool) -> bool {
    loss_gate(v) || (latched && v.switch_on && v.charted && v.host && v.standing)
}

/// The host's hold at 1 HP follows the mask (pure, decision 4). `armed`: the event switched it on in this load and not off
/// since. `now`: how it reads (None: no active player). What to write, if anything: a dead host gets nothing.
pub fn floor_write(armed: bool, masked: bool, own_alive: bool, now: Option<bool>) -> Option<bool> {
    let wanted = !masked;
    (armed && own_alive && now.is_some_and(|n| n != wanted)).then_some(wanted)
}

/// Whether a 2004[12] of the event is skipped (pure): switching it on under the mask, and on a guest always (the copy that
/// entity 10000 names there is the host's).
pub fn floor_skipped(event: u32, entity: u32, enabled: bool, guest: bool, switch_on: bool, masked: bool) -> bool {
    event == IMMORTALITY_EVENT && entity == LOCAL_PLAYER && enabled && if guest { switch_on } else { masked }
}

/// Whether a player comes along to the graveyard after a wipe (pure): not one that lives somewhere else. `place`: its last
/// place message (alive, block).
pub fn comes_along(place: Option<(bool, u32)>) -> bool {
    place.is_none_or(|(alive, block)| !alive || block == 0 || block == LOSS_MAP || block == ARRIVAL_MAP)
}

/// Whether the arrival scene waits another frame (pure, decision 6): somebody who comes along is not there yet.
pub fn arrival_waits(missing: usize, waited: Duration) -> bool {
    missing > 0 && waited < ARRIVAL_WAIT
}

/// One test of the player's life, as a script asks it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LifeTest {
    /// 4[0]: dead (true) or alive (false).
    Dead(bool),
    /// 4[14]: its HP compared (0 =, 1 not, 2 more, 3 less, 4 at least, 5 at most) with a number.
    Hp(u8, i32),
    /// 4[2]: its HP as a part of the full bar, compared the same way.
    HpRate(u8, f32),
}

/// The game's comparison (`0x140578290`).
fn compare<T: PartialOrd>(op: u8, a: T, b: T) -> bool {
    match op {
        0 => a == b,
        1 => a != b,
        2 => a > b,
        3 => a < b,
        4 => a >= b,
        5 => a <= b,
        _ => false,
    }
}

/// The answer for a living player at full HP (pure); `full`: that player's full HP.
pub fn held_answer(test: LifeTest, full: i32) -> bool {
    match test {
        LifeTest::Dead(wanted) => !wanted,
        LifeTest::Hp(op, value) => compare(op, full, value),
        LifeTest::HpRate(op, value) => compare(op, 1.0, value),
    }
}

/// The answer for a dead player (pure).
fn dead_answer(test: LifeTest) -> bool {
    match test {
        LifeTest::Dead(wanted) => wanted,
        LifeTest::Hp(op, value) => compare(op, 0, value),
        LifeTest::HpRate(op, value) => compare(op, 0.0, value),
    }
}

/// An instruction's question about this player's life (None: another instruction, another character, a parameter's word).
fn life_test(i: &Known) -> Option<LifeTest> {
    if i.word(1) != Some(LOCAL_PLAYER) {
        return None;
    }
    if i.is(4, 0) {
        Some(LifeTest::Dead(i.byte(8)? != 0))
    } else if i.is(4, 14) {
        Some(LifeTest::Hp(i.byte(8)?, i.word(3)? as i32))
    } else if i.is(4, 2) {
        Some(LifeTest::HpRate(i.byte(8)?, f32::from_bits(i.word(3)?)))
    } else {
        None
    }
}

/// What a boss's step reads about a held dead host while a guest fights on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeadStep {
    /// The game's own answers: no such step.
    #[default]
    No,
    /// It stops for a dead player: alive, at full HP and nowhere in a pit.
    Living,
    /// It goes on for a player dead inside a region and ends for one dead outside it: dead, and inside.
    Inside,
}

/// Whether a script is a step of a boss fight that stops for a dead player (pure, decision 7): it plays a scene or hands out
/// a boss's defeat, it asks another character's state (the boss's), and it needs this player alive in its wait or ends when
/// this player is dead. A script that jumps on such a test (1000[101]) has a branch of its own for a dead player: its life
/// tests are left alone, and when that branch is only for one dead INSIDE a region while it ends for one dead outside the
/// same region, the player reads inside. One that asks nobody else's state (the warps and scenes of a player's own story) is
/// left alone.
pub fn dead_step(list: &[Ins], params: &[ParamEntry]) -> DeadStep {
    let ins = known(list, params);
    let shows = ins.iter().any(|i| i.bank == 2002 || i.is(2003, 12));
    let boss = ins.iter().any(|i| i.bank == 4 && i.word(1) != Some(LOCAL_PLAYER));
    if !shows || !boss {
        return DeadStep::No;
    }
    let (mut stops, mut jumps) = (false, false);
    // The regions a dead player must be outside of for an end, and inside of for a jump.
    let (mut ends_outside, mut jumps_inside) = (Vec::new(), Vec::new());
    for i in &ins {
        let (Some(test), Some(group)) = (life_test(i), i.group()) else { continue };
        let (dead, alive) = (dead_answer(test), held_answer(test, i32::MAX));
        if dead == alive {
            continue;
        }
        let groups = decides(&ins, group, |_| true);
        let asks = |bank: u32, index: u32, state: Option<bool>| {
            ins.iter().any(|j| {
                j.is(bank, index)
                    && j.byte(2).is_some_and(|b| groups.contains(&(b as i8)))
                    && state.is_none_or(|s| j.byte(1).is_some_and(|b| (b != 0) == s))
            })
        };
        // The regions this test's own "all of" group asks for as well.
        let regions = |inside: bool| {
            ins.iter()
                .filter(move |j| group > 0 && j.is(3, 2) && j.group() == Some(group) && j.place() == Some(inside))
                .filter_map(|j| j.word(2))
                .collect::<Vec<u32>>()
        };
        jumps |= asks(1000, 101, None);
        if asks(1000, 101, Some(dead)) {
            jumps_inside.extend(regions(true));
        }
        if asks(1000, 2, Some(dead)) {
            ends_outside.extend(regions(false));
        }
        // The wait passes only with this test: every group from it up to the wait (0) needs all of its tests.
        let waits = alive && group >= 0 && decides(&ins, group, |g| g >= 0).contains(&0);
        // "End when the group holds" with the dead one, or "end when it does not" with the living one.
        stops |= waits || asks(1000, 2, Some(dead));
    }
    match (jumps, stops) {
        (true, _) if ends_outside.iter().any(|r| jumps_inside.contains(r)) => DeadStep::Inside,
        (false, true) => DeadStep::Living,
        _ => DeadStep::No,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: LossView =
        LossView { switch_on: true, charted: true, host: true, loss_map: true, boss_beaten: false, lost_before: false, standing: true };
    const S: fn(u64) -> Duration = Duration::from_secs;

    /// Instructions as "bank index word word ..." (as in party_place's tests).
    fn script(text: &str) -> Vec<Ins> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let mut n = l.split(' ').map(|v| v.parse::<u32>().expect("a number"));
                (n.next().unwrap(), n.next().unwrap(), n.collect())
            })
            .collect()
    }

    fn shape(text: &str) -> bool {
        dead_step(&script(text), &[]) == DeadStep::Living
    }

    #[test]
    fn the_hosts_body_alone_does_not_decide_the_loss() {
        // The host at 1 HP, or dead, with the guest in the fight: not lost.
        assert!(mask(HELD, false));
        let dead = latch(false, loss_gate(HELD), Some(false), false);
        assert!(dead && mask(HELD, dead));
        // Both down: at once.
        let down = LossView { standing: standing(false, true, Some(S(0))), ..HELD };
        assert!(!mask(down, dead), "the guest falls too: the loss");
        // Alone, or the switch off: the game's loss, whole.
        assert!(!mask(LossView { standing: standing(false, false, None), ..HELD }, false));
        assert!(!mask(LossView { switch_on: false, ..HELD }, dead));
        assert!(!mask(LossView { charted: false, ..HELD }, dead), "a test or the write not in place");
        // A guest's game never answers for the host; another map; the Chapel visited again later.
        assert!(!mask(LossView { host: false, ..HELD }, dead));
        assert!(!mask(LossView { loss_map: false, ..HELD }, false));
        assert!(!mask(LossView { lost_before: true, ..HELD }, false));
    }

    #[test]
    fn a_missing_copy_is_not_a_fall() {
        assert!(standing(true, false, None));
        assert!(standing(false, false, Some(S(2))), "being rebuilt, or a place message late");
        assert!(!standing(false, false, Some(S(3))), "gone: the link is lost, or the guest quit");
        assert!(!standing(false, true, Some(S(0))), "seen dead");
        assert!(standing(true, true, None), "a third player stands");
    }

    /// The guest wins while the host lies dead: that death stays covered until the host is up again.
    #[test]
    fn a_covered_death_outlives_the_win() {
        let won = LossView { boss_beaten: true, ..HELD };
        let covered = latch(true, loss_gate(won), Some(false), false);
        assert!(covered && mask(won, covered));
        // The body unreadable in the map's exit: still that death.
        assert!(latch(true, false, None, false));
        assert!(mask(LossView { loss_map: false, ..won }, true));
        // Up again, or a load: over. A new death after the win is the game's own way out of the Chapel.
        assert!(!latch(true, false, Some(true), false));
        assert!(!latch(true, true, Some(false), true));
        assert!(!mask(won, latch(false, loss_gate(won), Some(false), false)));
        // The guest falls too after the win, or the session ends.
        assert!(!mask(LossView { standing: false, ..won }, true));
        assert!(!mask(LossView { host: false, ..won }, true));
    }

    #[test]
    fn the_floor_follows_the_gates_edges() {
        // The event switches it on under the mask: skipped, so it reads off and stays off.
        assert!(floor_skipped(IMMORTALITY_EVENT, 10_000, true, false, true, true));
        assert_eq!(floor_write(true, true, true, Some(false)), None);
        // The guest falls (or leaves): back on, once; the guest joins mid-fight: off again.
        assert_eq!(floor_write(true, false, true, Some(false)), Some(true));
        assert_eq!(floor_write(true, false, true, Some(true)), None);
        assert_eq!(floor_write(true, true, true, Some(true)), Some(false));
        // Not switched on by the event, a dead host, nobody there: nothing.
        assert_eq!(floor_write(false, false, true, Some(false)), None);
        assert_eq!(floor_write(true, false, false, Some(false)), None);
        assert_eq!(floor_write(true, false, true, None), None);
    }

    #[test]
    fn only_10010030_and_entity_10000() {
        assert_eq!((LOSS_EVENT, LOCAL_PLAYER), (10_010_030, 10_000));
        let skipped = |event, entity, on, guest, switch, masked| floor_skipped(event, entity, on, guest, switch, masked);
        assert!(!skipped(IMMORTALITY_EVENT, 10_000, true, false, true, false), "nobody else stands: the game's");
        assert!(!skipped(IMMORTALITY_EVENT, 10_000, false, false, true, true), "switching it off always runs");
        assert!(!skipped(IMMORTALITY_EVENT, LOSS_BOSS_FLAG, true, false, true, true), "the boss");
        assert!(!skipped(LOSS_EVENT, 10_000, true, false, true, true), "another event");
        // On a guest 10000 is the host's copy.
        assert!(skipped(IMMORTALITY_EVENT, 10_000, true, true, true, false));
        assert!(!skipped(IMMORTALITY_EVENT, 10_000, false, true, true, false));
        assert!(!skipped(IMMORTALITY_EVENT, 10_000, true, true, false, false), "switch off");
    }

    #[test]
    fn the_arrival_scene_waits_for_who_comes_along() {
        assert!(comes_along(Some((false, 0x0A01_0000))), "down in the Chapel");
        assert!(comes_along(Some((true, ARRIVAL_MAP))) && comes_along(None) && comes_along(Some((true, 0))));
        assert!(!comes_along(Some((true, 0x3C2A_2400))), "lives in Limgrave");
        assert!(arrival_waits(1, S(14)) && !arrival_waits(1, S(15)) && !arrival_waits(0, S(0)));
    }

    #[test]
    fn a_held_player_reads_alive_at_full_hp() {
        assert!(!held_answer(LifeTest::Dead(true), 455) && held_answer(LifeTest::Dead(false), 455));
        for (op, value, answer) in [(0, 0, false), (0, 1, false), (1, 0, true), (2, 0, true), (3, 1, false), (4, 455, true), (5, 0, false), (9, 0, false)] {
            assert_eq!(held_answer(LifeTest::Hp(op, value), 455), answer, "{op} {value}");
        }
        assert!(!held_answer(LifeTest::HpRate(0, 0.0), 455) && held_answer(LifeTest::HpRate(0, 1.0), 455));
        assert!(!held_answer(LifeTest::HpRate(5, 0.0), 455));
    }

    /// 13002811, 16002811, 1252382800 and 19002800, their instructions that matter (0.55 and 0.01 as f32 bits; the boss of
    /// 1252382800 is 1252380800).
    const MALIKETH: &str = "4 2 1 13000801 5 1057803469 0 1065353216
        0 0 65792
        4 14 241 10000 5 0 0 1065353216
        3 2 497 10000 13002815 1065353216
        1000 2 15794432
        2002 11 13000040 0 13002820 13000000 10000 0 0";
    const RYKARD: &str = "3 26 1
        4 2 1 16000801 5 1008981770 0 1065353216
        0 0 65792
        3 26 2
        4 0 2 10000 0 1065353216
        4 5 2 16000801 11920 1 1065353216
        0 0 131328
        4 2 247 10000 0 0 0 1065353216
        4 0 247 10000 1 1065353216
        1000 2 16187648
        2002 3 16000020 0 10000";
    const RADAHN: &str = "4 14 1 1252380800 5 0 0 1065353216
        0 0 65792
        4 0 2 1252380800 1 1065353216
        4 0 2 10000 0 1065353216
        0 0 131328
        2003 12 1252380800 16";

    #[test]
    fn maliketh_rykard_and_radahn_have_the_dead_step_shape() {
        assert!(shape(MALIKETH) && shape(RYKARD) && shape(RADAHN));
        // Each of Rykard's two stops alone: the wait for a living host, the end for a dead one.
        assert!(shape(&RYKARD.replace("1000 2 16187648", "1001 0 0")));
        assert!(shape(&RYKARD.replace("4 0 2 10000 0 1065353216", "1001 0 0")));
        // The Elden Beast's ending (reached only after the defeat let the hold go).
        assert!(shape("4 0 0 19000800 1 1065353216\n2003 12 19000800 27\n4 2 2 10000 0 0 0 1065353216\n1000 2 131328\n2002 11 19000050 0 19002814 19000000 10000 19000 0"));
        // In an "any of" group the living host is not needed; no scene and no defeat: nothing is lost by the stop.
        assert!(!shape(&RADAHN.replace("4 0 2 10000", "4 0 254 10000").replace("4 0 2 1252380800", "4 0 254 1252380800").replace("131328", "16646400")));
        assert!(!shape(&RADAHN.replace("2003 12 1252380800 16", "2003 66 0 1252380800 1")));
        // Another character's death, or a word a caller overwrites.
        assert!(!shape(&RADAHN.replace("4 0 2 10000", "4 0 2 1252380801")));
        assert_eq!(dead_step(&script(RADAHN), &[ParamEntry { instruction: 3, target: 4, source: 0, count: 4 }]), DeadStep::No);
    }

    /// 10002811's instructions 1, 3, 5 to 10 and 14.
    const GODRICK: &str = "4 5 255 10000800 14785 1 1065353216
        0 0 16711936
        4 14 14 10000 5 0 0 1065353216
        3 2 14 10000 10002156 1065353216
        1000 2 917760
        4 14 15 10000 5 0 0 1065353216
        3 2 271 10000 10002156 1065353216
        1000 101 983311
        2002 3 10000030 0 10000";

    /// Instructions 5 to 7 end it for a host dead OUTSIDE the arena, 8 to 10 jump on for one dead inside: a held host reads
    /// inside wherever it lies, and still dead (its label 15 is the branch for that).
    #[test]
    fn godricks_phase_reads_a_host_dead_outside_as_inside() {
        assert_eq!(dead_step(&script(GODRICK), &[]), DeadStep::Inside);
        // Only the jump: no end to get past. Two different regions: nothing says that "inside" is right for both.
        assert_eq!(dead_step(&script(&GODRICK.replace("1000 2 917760", "1001 0 0")), &[]), DeadStep::No);
        assert_eq!(dead_step(&script(&GODRICK.replace("3 2 14 10000 10002156", "3 2 14 10000 10002157")), &[]), DeadStep::No);
        // An end for the dead without a place: being inside would not help.
        assert_eq!(dead_step(&script(&GODRICK.replace("3 2 14 10000 10002156 1065353216", "1001 0 0")), &[]), DeadStep::No);
    }

    #[test]
    fn the_chapel_and_invasions_do_not() {
        // 10010030: it has a rule of its own (its end is on the compiled group, 1000[8]).
        assert!(!shape("3 26 1
            4 14 2 10010800 2 0 0 1065353216
            4 14 2 10000 0 1 0 1065353216
            4 0 3 10000 1 1065353216
            0 0 131583
            0 0 197119
            0 0 16711937
            0 0 65792
            1000 8 196864
            2002 12 10010000 0 18002020 18000000 10000 10010 256 3212836864 1968641"));
        // 900, 910 and 915: a player's own warp and scene, no boss asked.
        assert!(!shape("1001 0 1084647014\n4 0 2 10000 1 1065353216\n1000 2 131328\n2002 11 13000050 0 11052010 11050000 10000 13000 1"));
        assert!(!shape("4 0 2 10000 1 1065353216\n1000 2 131328\n3 30 657734903 0\n1000 101 16187657\n2002 10 60510011 0 10000 1281 3212836864 1971713"));
        assert!(!shape("4 0 2 10000 1 1065353216\n1000 2 131328\n2003 14 3026237 2045462020 10000"));
        // 21000714 (its enemy comes from the caller, no scene) and 1042322510 (a jump before a warp).
        assert!(!shape("4 14 255 10000 5 0 0 1065353216\n4 14 255 0 5 0 0 1065353216\n0 0 16711936\n4 14 2 10000 5 0 0 1065353216\n1000 1 131073\n2003 66 0 0 1"));
        assert!(!shape("4 14 1 10000 0 0 0 1065353216\n1000 101 65812\n2003 14 11 11002697 60"));
    }
}
