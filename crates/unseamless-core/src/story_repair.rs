//! Boss-story flags this character's own world missed because older builds held them back
//! (docs/plans/2026-12-28/16-the-missed-boss-story-flags-are-set.md, PORT item 201): the pure rule and its table behind the
//! cdylib's `flag_sync/story_repair.rs`, live switch `story_flag_repair`.
//!
//! A boss's last script sets its defeat flag and its story flag in one run, one right after the other, and ends at its first
//! step once the defeat flag is on. Builds 23-28 wrote the first into a guest's own world and kept the second out as a "shop"
//! flag, so there the boss is dead and its story never moves on. In a save only the game has touched the two always agree.
//!
//! Owner, 2026-12-29: "Yes, all the testing is on new characters and we play together 100% of the testing". So a defeat flag
//! counts as this party's own kill.
//!
//! What the other scripts do when such a flag comes on late (all event scripts, 2.7.2.0):
//! - common event 1100 waits for each of them and gives that boss's reward lot, unless the lot's item flag is on already
//!   ([`Pair::reward`]). So nothing is set while the save says "no reward yet" and this character's record of taken items says
//!   otherwise ([`Why::RewardUnsure`]);
//! - common event 910 waits for 9130 while 310 is off, then moves the player and plays the falling star: only where that scene is
//!   done ([`Pair::after`]);
//! - common event 900 waits for 9116 whenever that is off, also in a world whose capital has burned, then burns it and moves the
//!   player there: 13000800 -> 9116 is NOT in the table;
//! - the rest are steps of quests, doors that open and an achievement.

/// One boss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// Set by the boss's last script, and written into the own world by every build.
    pub defeat: u32,
    /// Set by the same run right after it, with no wait, test or jump between them.
    pub story: u32,
    /// The item flag of the lot common event 1100 gives for `story`; on: the event has ended, nothing is given.
    pub reward: u32,
    /// A flag that must be on first: the scene waiting for `story` is done.
    pub after: Option<u32>,
}

const fn pair(defeat: u32, story: u32) -> Pair {
    Pair { defeat, story, reward: 510_000 + (story - 9_100) * 10, after: None }
}

/// Every pair, in the story flags' order.
pub const PAIRS: [Pair; 27] = [
    pair(10_000_800, 9_101),
    pair(11_000_800, 9_104),
    pair(11_050_800, 9_107),
    pair(12_040_800, 9_108),
    pair(12_030_850, 9_111),
    pair(12_050_800, 9_112),
    pair(13_000_830, 9_115),
    // Its reward is the great rune, with the rune's own flag.
    Pair { reward: 197, ..pair(14_000_800, 9_118) },
    pair(15_000_850, 9_119),
    pair(15_000_800, 9_120),
    pair(16_000_800, 9_122),
    pair(19_000_800, 9_123),
    Pair { after: Some(310), ..pair(1_252_380_800, 9_130) },
    pair(1_252_520_800, 9_131),
    pair(12_090_800, 9_133),
    pair(20_000_800, 9_140),
    pair(20_010_800, 9_143),
    pair(21_010_800, 9_146),
    pair(22_000_800, 9_148),
    pair(25_000_800, 9_155),
    pair(28_000_800, 9_156),
    pair(2_044_450_800, 9_160),
    pair(2_050_480_800, 9_162),
    pair(2_049_480_800, 9_164),
    pair(1_039_540_800, 9_182),
    pair(1_051_570_800, 9_184),
    pair(2_048_440_800, 9_190),
];

/// "This character has left the Stranded Graveyard for Limgrave" (event 18000021, once per character; a guest that did it in the
/// host's world has it at home too). Not among the flags an old build once wrote into a new character (2026-12-04).
pub const REACHED_LIMGRAVE: u32 = 102;
/// No boss of the table falls before this much play time; a new character with one dead is not believed.
pub const PLAYED_MS: u32 = 20 * 60 * 1000;

/// Whether this character can have beaten any boss of the table: it reached Limgrave and has played a while. Unreadable: no.
pub fn past_the_start(reached_limgrave: Option<bool>, played_ms: Option<u32>) -> bool {
    reached_limgrave == Some(true) && played_ms.is_some_and(|ms| ms >= PLAYED_MS)
}

/// Why a missed flag is left off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A scene of the game waits for it, and this world has not had that scene.
    SceneAhead,
    /// The save says the reward was not taken, the record of taken items says it was (or cannot be read): the game would
    /// give it, perhaps a second time.
    RewardUnsure,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::SceneAhead => "the scene that waits for it has not played in this world",
            Why::RewardUnsure => "the game might give its reward a second time",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The boss lives, the flag is on already, or one of the two cannot be read.
    Nothing,
    /// Set it. `owed`: this character never took the reward, so the game gives it now, once.
    Set { owed: bool },
    Leave(Why),
}

/// What to do about one pair. `on`: a flag in this character's own world (None: unreadable); `took`: whether the character's
/// record of taken items has an item flag (None: no record).
pub fn judge(pair: &Pair, on: impl Fn(u32) -> Option<bool>, took: impl Fn(u32) -> Option<bool>) -> Verdict {
    if on(pair.defeat) != Some(true) || on(pair.story) != Some(false) {
        return Verdict::Nothing;
    }
    if pair.after.is_some_and(|scene| on(scene) != Some(true)) {
        return Verdict::Leave(Why::SceneAhead);
    }
    match on(pair.reward) {
        Some(true) => Verdict::Set { owed: false },
        Some(false) if took(pair.reward) == Some(false) => Verdict::Set { owed: true },
        _ => Verdict::Leave(Why::RewardUnsure),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::story_class::{self, Whose};

    fn world(on: &[u32]) -> impl Fn(u32) -> Option<bool> + '_ {
        |id| Some(on.contains(&id))
    }

    fn of(story: u32) -> Pair {
        *PAIRS.iter().find(|p| p.story == story).unwrap()
    }

    #[test]
    fn the_table_holds_each_boss_once() {
        for (n, p) in PAIRS.iter().enumerate() {
            assert!(n == 0 || PAIRS[n - 1].story < p.story, "{p:?}");
            assert!(PAIRS.iter().filter(|q| q.defeat == p.defeat || q.reward == p.reward).count() == 1, "{p:?}");
            // A map's own boss flag, and a story flag builds 23-28 took for the shop's.
            assert!(p.defeat >= 10_000_000 && matches!(p.defeat % 1_000, 800 | 830 | 850), "{p:?}");
            assert_eq!(story_class::whose(p.story, false, true), Whose::Story);
        }
        assert_eq!((of(9_101).defeat, of(9_101).reward), (10_000_800, 510_010));
        assert_eq!((of(9_190).reward, of(9_118).reward), (510_900, 197));
        assert_eq!(PAIRS.iter().filter(|p| p.after.is_some()).count(), 1);
    }

    /// Setting 9116 late burns the capital, a second time where it has burned; 9440 is no boss's.
    #[test]
    fn a_flag_that_changes_the_world_is_not_repaired() {
        assert!(PAIRS.iter().all(|p| !matches!(p.story, 9_116 | 9_440) && p.defeat != 13_000_800));
    }

    /// The friend's own world, 2026-12-10: Godrick dead, his reward taken, 9101 off.
    #[test]
    fn a_missed_flag_is_set_and_nothing_is_given_again() {
        let took = |_| Some(true);
        assert_eq!(judge(&of(9_101), world(&[10_000_800, 510_010]), took), Verdict::Set { owed: false });
        // Once set: nothing more to do.
        assert_eq!(judge(&of(9_101), world(&[10_000_800, 510_010, 9_101]), took), Verdict::Nothing);
    }

    #[test]
    fn a_world_with_nothing_missed_is_left_alone() {
        let all: Vec<u32> = PAIRS.iter().flat_map(|p| [p.defeat, p.story]).collect();
        for p in &PAIRS {
            assert_eq!(judge(p, world(&[]), |_| Some(false)), Verdict::Nothing);
            assert_eq!(judge(p, world(&all), |_| Some(false)), Verdict::Nothing);
            // A story flag alone is never touched, and nothing is judged by what cannot be read.
            assert_eq!(judge(p, world(&[p.story]), |_| Some(false)), Verdict::Nothing);
            assert_eq!(judge(p, |_| None, |_| Some(false)), Verdict::Nothing);
        }
    }

    #[test]
    fn a_reward_is_given_once_or_not_at_all() {
        let dead = [10_000_800];
        assert_eq!(judge(&of(9_101), world(&dead), |_| Some(false)), Verdict::Set { owed: true });
        assert_eq!(judge(&of(9_101), world(&dead), |_| Some(true)), Verdict::Leave(Why::RewardUnsure));
        assert_eq!(judge(&of(9_101), world(&dead), |_| None), Verdict::Leave(Why::RewardUnsure));
        let unread = |id: u32| (id != 510_010).then_some(id == 10_000_800);
        assert_eq!(judge(&of(9_101), unread, |_| Some(false)), Verdict::Leave(Why::RewardUnsure));
    }

    #[test]
    fn the_falling_star_must_have_fallen() {
        let took = |_| Some(true);
        assert_eq!(judge(&of(9_130), world(&[1_252_380_800, 510_300]), took), Verdict::Leave(Why::SceneAhead));
        assert_eq!(judge(&of(9_130), world(&[1_252_380_800, 510_300, 310]), took), Verdict::Set { owed: false });
    }

    #[test]
    fn a_new_character_is_never_repaired() {
        assert!(past_the_start(Some(true), Some(PLAYED_MS)));
        assert!(!past_the_start(Some(false), Some(PLAYED_MS)));
        assert!(!past_the_start(Some(true), Some(PLAYED_MS - 1)));
        assert!(!past_the_start(None, Some(PLAYED_MS)) && !past_the_start(Some(true), None));
    }
}
