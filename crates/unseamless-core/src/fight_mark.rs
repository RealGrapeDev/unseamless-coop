//! "This visitor is in the boss fight": the pure decisions behind the cdylib's `fight_mark.rs`
//! (docs/plans/2026-12-28/06-the-guest-is-marked-as-in-the-boss-fight.md, PORT item 191, live switches
//! `fight_entered_step` and `fight_copy_mark`).
//!
//! Static analysis of 2.7.2.0 (addresses and numbers only). The exe names 20 bosses (`0x142A055C0`, again at `0x142A28940`)
//! whose AI drops every other player's character from its targets unless that character carries SpEffect 4260. A visitor's own
//! game gives itself 4260, and sends it, while the "entered" flag of such a boss is on ([`mark_flag`]). That flag is the last
//! step of the visitor's boss fog, common event 9005801 (X0 the boss is beaten, X4 the fog, X8 the region just inside it, X12
//! the fight has started, X16 entered): after the walk by the action button. Who gets in another way never does that step.
//!
//! The region X8 is no arena: in the map files it is a strip 1 to 7 m deep on the inner side of the fog, across the way in
//! (all 128 gates read; for the 20 bosses the boss stands on the strip's side of the fog, 28 to 105 m away). So a player is
//! followed ([`Presence`]): it is in the fight when it was in the strip shortly before the start or at any time since, or when it
//! stands past the fog close to the boss.

use std::time::{Duration, Instant};

use crate::fog_rules::{Raw, fog_walk};
use crate::party_place::{Known, LOCAL_PLAYER, known};

/// The effect the marked players carry.
pub const MARK_EFFECT: i32 = 4260;

/// One boss fog gate, as the visitor's half of its fog names it (the common event 9005801, or a copy with a number of its own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    /// The boss's defeat flag; the boss's entity id has the same number.
    pub defeat: u32,
    /// The fog's asset.
    pub fog: u32,
    /// The strip just inside the fog.
    pub region: u32,
    pub started: u32,
    pub entered: u32,
}

/// The gate of a visitor's boss fog (`party_place::OwnType::Helper`) from its instructions with the caller's parameters filled
/// in ([`crate::fog_rules::filled`]): "the boss is not beaten" and "somebody is through" before the action button, the walk, the
/// strip it leads to, the "entered" flag. None: no fog (12032896 only sets such a flag), or a part is missing.
pub fn gate(list: &[Raw]) -> Option<Gate> {
    let ins = known(list, &[]);
    let word = |i: &Known, k| i.word(k).filter(|w| *w != 0);
    let button = ins.iter().position(|i| i.is(3, 24))?;
    let walk = fog_walk(&ins, button)?;
    let flag = |on: u8| ins[..button].iter().find(|i| i.is(3, 0) && i.byte(1) == Some(on)).and_then(|i| word(i, 1));
    let after = &ins[walk..];
    Some(Gate {
        defeat: flag(0)?,
        fog: word(&ins[button], 2)?,
        region: after.iter().find(|i| i.is(3, 2) && i.word(1) == Some(LOCAL_PLAYER)).and_then(|i| word(i, 2))?,
        started: flag(1)?,
        entered: after.iter().find(|i| i.is(2003, 66) && i.byte(8) == Some(1)).and_then(|i| word(i, 1))?,
    })
}

/// The "entered" flag a visitor's own script turns on (the last step of its fog, or all that 12032896 and 13002846 do).
pub fn entered_flag(list: &[Raw]) -> Option<u32> {
    known(list, &[]).iter().find(|i| i.is(2003, 66) && i.byte(8) == Some(1)).and_then(|i| i.word(1)).filter(|f| *f != 0)
}

/// The "entered" flag the game asks for a boss of its list (`0x14037EE30`).
pub fn mark_flag(boss: u32) -> u32 {
    boss / 10 * 10 + 2006
}

/// Whether the character `entity` is a boss of this gate's fight: the one its defeat flag names, or one of the game's list that
/// asks for this gate's flag (a second phase with a character of its own).
pub fn boss_of(gate: &Gate, entity: u32, listed: &[u32]) -> bool {
    entity == gate.defeat || (mark_flag(entity) == gate.entered && listed.contains(&entity))
}

/// Being in the strip counts this long: the start's own waits and a walk on from it (some arenas start further in, with no fog
/// up on the first visit).
pub const STRIP_FRESH: Duration = Duration::from_secs(10);
/// Past the fog and this close to the boss, for [`BOSS_STAND`], is in its room (a scene or a warp put the player there, or this
/// game only sees it now).
pub const BOSS_NEAR: f32 = 40.0;
pub const BOSS_NEAR_HEIGHT: f32 = 10.0;
pub const BOSS_STAND: Duration = Duration::from_secs(1);
/// On the outer side of the fog and this close to it: outside. Further away the fog's side says nothing.
pub const GATE_NEAR: f32 = 15.0;

/// The distance across the ground.
pub fn across(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// Which side of the fog `at` is on: past it (the strip's side), outside, or None when fog and strip name no direction.
pub fn past_fog(at: [f32; 3], fog: [f32; 3], strip: [f32; 3]) -> Option<bool> {
    let (dx, dz) = (strip[0] - fog[0], strip[2] - fog[2]);
    (dx.hypot(dz) >= 0.3).then(|| (at[0] - fog[0]) * dx + (at[2] - fog[2]) * dz > 0.0)
}

/// Whether `at` is close to a boss standing at `boss`.
pub fn by_boss(at: [f32; 3], boss: [f32; 3]) -> bool {
    across(at, boss) <= BOSS_NEAR && (at[1] - boss[1]).abs() <= BOSS_NEAR_HEIGHT
}

/// Where a player's body stands at one gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The game's own region test on X8.
    pub in_strip: bool,
    pub past_fog: Option<bool>,
    /// To the strip, across the ground.
    pub gate_away: f32,
    /// Close to a living boss of this gate.
    pub by_boss: bool,
}

/// One look at a player's body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// No living body (dead, held, not loaded): whatever was known about it is over.
    Gone,
    /// Not readable now: nothing changes.
    Unread,
    At(Spot),
}

/// Whether one player is in one gate's fight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Presence {
    inside: bool,
    strip_at: Option<Instant>,
    boss_since: Option<Instant>,
}

impl Presence {
    /// One look at the player. `started`: the fight is on (X12 on, the boss not beaten).
    pub fn step(&mut self, started: bool, look: Look, now: Instant) -> bool {
        let at = match look {
            Look::Gone => {
                *self = Presence::default();
                return false;
            }
            Look::Unread => return self.inside,
            Look::At(at) => at,
        };
        if at.in_strip {
            self.strip_at = Some(now);
        } else if at.past_fog == Some(false) && at.gate_away <= GATE_NEAR {
            *self = Presence::default();
        }
        if !started {
            self.inside = false;
            self.boss_since = None;
            return false;
        }
        self.boss_since = (at.past_fog == Some(true) && at.by_boss).then(|| self.boss_since.unwrap_or(now));
        self.inside |= self.strip_at.is_some_and(|t| now.saturating_duration_since(t) <= STRIP_FRESH)
            || self.boss_since.is_some_and(|t| now.saturating_duration_since(t) >= BOSS_STAND);
        self.inside
    }

    pub fn inside(&self) -> bool {
        self.inside
    }
}

/// This guest at one gate, for the skipped step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnteredView {
    pub defeated: bool,
    pub started: bool,
    /// The "entered" flag here.
    pub on: bool,
    /// This player stands (not dead, not held as a spectator); None: not readable.
    pub stands: Option<bool>,
    pub inside: bool,
    /// The flag is from before a load or a restart of the fight.
    pub left_over: bool,
    /// How often it was set in this stay in the fight.
    pub sets: u32,
}

/// Sets of the flag in one stay (something else may end it again).
pub const SETS_MAX: u32 = 3;

/// What the "entered" flag becomes here: on once this player is in the started fight, off when it dies, and off when the flag
/// was left over from before and this player is not in the fight. None: as it is.
pub fn entered_step(v: EnteredView) -> Option<bool> {
    let stands = v.stands?;
    if v.on {
        return (!stands || (v.left_over && !v.inside)).then_some(false);
    }
    (stands && v.started && !v.defeated && v.inside && v.sets < SETS_MAX).then_some(true)
}

/// Another player's copy, for the mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyView {
    /// A boss that sees marked players only runs on this game, alive, and the copy is in its fight.
    pub needed: bool,
    pub marked: bool,
    /// Since the mark was first missed, or since the last try.
    pub lacking: Duration,
    pub tries: u32,
}

/// The mark is given after this long without it (the player's own game gives and sends it at once).
pub const COPY_AFTER: Duration = Duration::from_secs(1);
/// Tries per copy.
pub const COPY_TRIES: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyStep {
    /// Nothing is missing.
    Fine,
    Wait,
    Mark,
    /// The tries are used up and it still lacks the mark.
    GiveUp,
}

pub fn copy_due(v: CopyView) -> CopyStep {
    if !v.needed || v.marked {
        CopyStep::Fine
    } else if v.lacking < COPY_AFTER {
        CopyStep::Wait
    } else if v.tries < COPY_TRIES {
        CopyStep::Mark
    } else {
        CopyStep::GiveUp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exe's list.
    const LISTED: [u32; 20] = [
        10_000_800, 11_000_800, 11_050_800, 11_050_801, 12_040_800, 12_050_800, 13_000_800, 13_000_801, 15_000_800, 16_000_800, 16_000_801,
        20_000_800, 20_010_800, 20_010_801, 21_010_800, 21_010_801, 28_000_800, 2_044_450_800, 2_048_440_800, 2_054_390_800,
    ];
    const GODRICK: Gate = Gate { defeat: 10_000_800, fog: 10_001_800, region: 10_002_800, started: 10_002_805, entered: 10_002_806 };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn at(in_strip: bool, past: bool, gate_away: f32, by_boss: bool) -> Look {
        Look::At(Spot { in_strip, past_fog: Some(past), gate_away, by_boss })
    }

    const STANDS: EnteredView = EnteredView { defeated: false, started: true, on: false, stands: Some(true), inside: true, left_over: false, sets: 0 };

    #[test]
    fn the_flag_formula_gives_the_exes_flags() {
        // X16 of the 15 gates in front of these bosses, as the map scripts start them.
        let flags = [
            10_002_806, 11_002_806, 11_052_806, 11_052_806, 12_042_806, 12_052_806, 13_002_806, 13_002_806, 15_002_806, 16_002_806, 16_002_806,
            20_002_806, 20_012_806, 20_012_806, 21_012_806, 21_012_806, 28_002_806, 2_044_452_806, 2_048_442_806, 2_054_392_806,
        ];
        assert_eq!(LISTED.map(mark_flag), flags);
    }

    /// The visitor's half as its scripts hold it: `lead` instructions before the wait on the button, `gap` between the walk and
    /// the "entered" flag.
    fn visitors(lead: &[Raw], gate: Gate, gap: usize) -> Vec<Raw> {
        let mut list = lead.to_vec();
        list.extend([
            (3, 0, vec![1, gate.defeat]),
            (3, 0, vec![257, gate.started]),
            (4, 3, vec![1, 10000, 1, 0x3F80_0000]),
            (3, 24, vec![1, 10000, gate.fog]),
            (0, 0, vec![65792]),
            (2004, 14, vec![10000, gate.region, 60060, 1]),
            (4, 3, vec![2, 10000, 1, 0x3F80_0000]),
            (3, 2, vec![510, 10000, gate.region, 0x3F80_0000]),
        ]);
        list.extend(vec![(1001, 0, vec![1]); gap]);
        list.push((2003, 66, vec![0, gate.entered, 1]));
        list
    }

    #[test]
    fn the_gate_is_read_from_the_visitors_script() {
        // 9005801 at Godrick; 31002831, 22002830 and 12032840 (its warp follows) have numbers of their own.
        let lead: Vec<Raw> = vec![(2000, 2, vec![0]), (1003, 2, vec![256, 10_000_800])];
        assert_eq!(gate(&visitors(&lead, GODRICK, 5)), Some(GODRICK));
        assert_eq!(gate(&visitors(&[], GODRICK, 0)), Some(GODRICK));
        // 2051452841 waits for "started" once more before it asks (index 3).
        let ymir = Gate { defeat: 2_051_450_800, fog: 2_051_451_802, region: 2_051_452_802, started: 2_051_452_805, entered: 2_051_452_806 };
        assert_eq!(gate(&visitors(&[(3, 0, vec![256, ymir.started])], ymir, 6)), Some(ymir));
        // A part missing or not filled in: no gate.
        for part in [
            Gate { defeat: 0, ..GODRICK },
            Gate { fog: 0, ..GODRICK },
            Gate { region: 0, ..GODRICK },
            Gate { started: 0, ..GODRICK },
            Gate { entered: 0, ..GODRICK },
        ] {
            assert_eq!(gate(&visitors(&lead, part, 5)), None);
        }
        let whole = visitors(&lead, GODRICK, 5);
        assert_eq!(gate(&whole[..whole.len() - 1]), None);
        // 13002846 has no button and no walk: only its flag.
        let music = [(3, 0, vec![1, 5]), (3, 0, vec![257, 6]), (4, 3, vec![1, 10000, 1, 0x3F80_0000]), (0, 0, vec![65792]), (2003, 66, vec![0, 13_002_836, 1])];
        assert_eq!((gate(&music), entered_flag(&music)), (None, Some(13_002_836)));
        assert_eq!((entered_flag(&whole), entered_flag(&music[..4])), (Some(GODRICK.entered), None));
    }

    #[test]
    fn a_second_phase_belongs_to_its_gate() {
        let gate = Gate { defeat: 13_000_800, entered: 13_002_806, ..GODRICK };
        assert!(boss_of(&gate, 13_000_800, &LISTED) && boss_of(&gate, 13_000_801, &LISTED));
        assert!(!boss_of(&gate, 13_000_802, &LISTED), "an add");
        assert!(!boss_of(&gate, 13_000_850, &LISTED) && !boss_of(&gate, 10_000_800, &LISTED));
        assert!(boss_of(&gate, 13_000_800, &[]), "the defeat flag's own, list or not");
    }

    #[test]
    fn the_strip_is_the_way_in_not_the_room() {
        let t = Instant::now();
        let mut p = Presence::default();
        // Outside at the fog, then in the strip as the guest's own fog script starts the fight, then deep in the room.
        assert!(!p.step(false, at(false, false, 3.0, false), t));
        assert!(!p.step(false, at(true, true, 1.0, false), t + ms(16)), "nothing has started");
        assert!(p.step(true, at(true, true, 1.0, false), t + ms(32)));
        for s in [1, 60, 600] {
            assert!(p.step(true, at(false, true, 60.0, false), t + ms(s * 1000)), "{s} s in the fight, far from fog and boss");
        }
        // A frame that cannot be read changes nothing; a death ends it, and standing up outside does not bring it back.
        assert!(p.step(true, Look::Unread, t + ms(601_000)));
        assert!(!p.step(true, Look::Gone, t + ms(602_000)) && !p.inside());
        assert!(!p.step(true, at(false, false, 200.0, false), t + ms(603_000)));
    }

    #[test]
    fn a_start_further_in_counts_who_just_walked_in() {
        let t = Instant::now();
        let mut p = Presence::default();
        assert!(!p.step(false, at(true, true, 0.5, false), t));
        assert!(!p.step(false, at(false, true, 8.0, false), t + ms(3_000)));
        assert!(p.step(true, at(false, true, 20.0, false), t + ms(9_000)));
        // Through long ago (and gone another way): not in the fight that starts now.
        let mut q = Presence::default();
        q.step(false, at(true, true, 0.5, false), t);
        assert!(!q.step(true, at(false, true, 300.0, false), t + ms(20_000)));
        // In and out again before the start.
        let mut r = Presence::default();
        r.step(false, at(true, true, 0.5, false), t);
        r.step(false, at(false, false, 4.0, false), t + ms(1_000));
        assert!(!r.step(true, at(false, false, 4.0, false), t + ms(2_000)));
    }

    #[test]
    fn past_the_fog_beside_the_boss_is_in_the_room() {
        let t = Instant::now();
        let mut p = Presence::default();
        assert!(!p.step(true, at(false, true, 40.0, true), t), "not at the first look");
        assert!(p.step(true, at(false, true, 40.0, true), t + ms(1_000)));
        let mut outside = Presence::default();
        for s in 0..5 {
            assert!(!outside.step(true, at(false, false, 12.0, true), t + ms(s * 1000)), "behind the fog wall, however close the boss is");
        }
        // The geometry: the fog 2 m in front of the strip, the boss 43 m behind it.
        let (fog, strip, boss) = ([0.0, 0.0, 0.0], [0.0, 0.0, 2.0], [-3.0, -7.7, 45.5]);
        assert_eq!(past_fog([5.0, 0.0, 30.0], fog, strip), Some(true));
        assert_eq!(past_fog([5.0, 0.0, -1.0], fog, strip), Some(false));
        assert_eq!(past_fog([5.0, 0.0, 1.0], fog, fog), None);
        assert!(by_boss([0.0, 0.0, 30.0], boss) && !by_boss([0.0, 0.0, 2.0], boss) && !by_boss([0.0, 30.0, 45.0], boss));
        assert_eq!(across([0.0, 9.0, 0.0], [3.0, -9.0, 4.0]), 5.0);
    }

    #[test]
    fn set_once_inside_a_started_fight() {
        assert_eq!(entered_step(STANDS), Some(true));
        for no in [
            EnteredView { on: true, ..STANDS },
            EnteredView { started: false, ..STANDS },
            EnteredView { defeated: true, ..STANDS },
            EnteredView { inside: false, ..STANDS },
            EnteredView { stands: Some(false), ..STANDS },
            EnteredView { stands: None, ..STANDS },
            EnteredView { sets: SETS_MAX, ..STANDS },
        ] {
            assert_eq!(entered_step(no), None, "{no:?}");
        }
    }

    #[test]
    fn cleared_on_death_and_outside_after_a_load() {
        let on = EnteredView { on: true, ..STANDS };
        assert_eq!(entered_step(EnteredView { stands: Some(false), ..on }), Some(false));
        assert_eq!(entered_step(EnteredView { left_over: true, inside: false, started: false, ..on }), Some(false));
        assert_eq!(entered_step(EnteredView { left_over: true, ..on }), None, "in the fight again: it stays");
        assert_eq!(entered_step(EnteredView { inside: false, ..on }), None, "the game's own set is not undone");
        assert_eq!(entered_step(EnteredView { left_over: true, inside: false, stands: None, ..on }), None);
    }

    #[test]
    fn a_copy_is_marked_after_a_second_and_at_most_three_times() {
        let v = CopyView { needed: true, marked: false, lacking: ms(0), tries: 0 };
        assert_eq!(copy_due(v), CopyStep::Wait);
        for tries in 0..COPY_TRIES {
            assert_eq!(copy_due(CopyView { lacking: ms(999), tries, ..v }), CopyStep::Wait);
            assert_eq!(copy_due(CopyView { lacking: ms(1_000), tries, ..v }), CopyStep::Mark);
        }
        assert_eq!(copy_due(CopyView { lacking: ms(1_000), tries: COPY_TRIES, ..v }), CopyStep::GiveUp);
        assert_eq!(copy_due(CopyView { marked: true, lacking: ms(9_000), ..v }), CopyStep::Fine);
    }

    #[test]
    fn only_a_marked_only_boss_needs_it() {
        assert_eq!(copy_due(CopyView { needed: false, marked: false, lacking: ms(60_000), tries: 0 }), CopyStep::Fine);
        // Margit, Radahn's and every other boss's flag is no flag of the list.
        assert!(!LISTED.iter().any(|b| mark_flag(*b) == mark_flag(10_000_850)));
    }
}
