//! Which event flags are the story's, and which are each player's own
//! (docs/plans/2026-12-28/13-quest-and-boss-flags-are-not-held-back.md, PORT item 199): the pure rules behind the cdylib's
//! flag_sync, live switch `story_flags_kept`.
//!
//! The shop table names two flags per ware: a STOCK flag (what this player bought) and a RELEASE flag (what must have happened
//! before the ware is sold). Builds 23-29 kept both per player. A release flag is mostly the story itself: 29 boss-story flags
//! (9101-9190, 9440) and the steps of merchants' quests, which 24 of the 88 NPC step scripts read. Static, 2.7.2.0 (the
//! regulation's 340 release and 784 stock flags, every event and talk script):
//! - no stock flag lies in 9000-9999 or in a map block, so "release" and "story" cannot be mixed up there;
//! - some releases are opened by handing an item over: the bell bearings to the Twin Maiden Husks (11109710-11109765,
//!   11109790-11109799; 11109770-11109777 by the world owner's scripts) and the scrolls and prayer books to Corhyn (11109874-),
//!   Sellen (1044369244, -245, -250), Miriel (1037469300-) and Seluvis (1034509450-). The talk offers the hand-in only
//!   while the flag is off. Owner, 2026-12-28: "each player has to turn their bell bearing in. So the host hands it in for
//!   themselves, the guest hands it in for themselves." Such a flag is each player's own;
//! - three releases are switched on and off by the talk itself around its shop window;
//! - the row of the menu ("give the scroll") is built from a second flag, set while the menu opens because THIS player holds
//!   the item ([`TALK_ROWS`]): on another game it would offer a thing that player does not have.
//!
//! An NPC's block of twenty flags (3100-4599) also holds two that are no steps: the last, the number of its step script, and the
//! one before it, "run me again" ([`restart_flag`]).

/// The husks' talk marks its own window and new wares with these (11109786 is Melina's Roundtable trip, not theirs).
const HUSK_TALK: std::ops::RangeInclusive<u32> = 11_109_780..=11_109_785;

/// A talk's own menu rows for a thing this player holds, in id order: every flag a talk sets behind "the player has the item",
/// clears each time it opens the menu, and that nothing but the same NPC's talk reads (all talk and event scripts, 2.7.2.0).
/// Each game's talk makes them again from its own player's inventory.
const TALK_ROWS: [std::ops::RangeInclusive<u32>; 14] = [
    11_109_551..=11_109_551,
    11_109_624..=11_109_624,
    11_109_807..=11_109_807,
    // Corhyn: one a book, and "any of them".
    11_109_860..=11_109_870,
    11_109_886..=11_109_886,
    1_036_489_207..=1_036_489_207,
    1_037_429_264..=1_037_429_264,
    1_037_469_270..=1_037_469_270,
    1_039_399_211..=1_039_399_211,
    1_039_399_226..=1_039_399_226,
    1_044_369_214..=1_044_369_214,
    // Sellen: "any of them", and one a scroll.
    1_044_369_238..=1_044_369_240,
    1_044_369_243..=1_044_369_243,
    1_051_569_360..=1_051_569_360,
];

/// Flags that say "this player handed the item over", in id order.
const HAND_INS: [std::ops::RangeInclusive<u32>; 7] = [
    // The bell bearings, base game (goods 8910-8965), what the world owner's scripts add, and the expansion's (2008900-).
    11_109_710..=11_109_777,
    11_109_790..=11_109_799,
    // Scrolls and prayer books (goods 8850-8866).
    11_109_874..=11_109_884,
    1_034_509_450..=1_034_509_455,
    1_037_469_300..=1_037_469_316,
    1_044_369_244..=1_044_369_245,
    1_044_369_250..=1_044_369_250,
];

/// Whose a flag is, as far as the shop table and the hand-ins say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// Not a matter of the shop table.
    NoShopFlag,
    /// What happened in the world: sent, taken, mirrored and written home like any story flag.
    Story,
    /// This player handed an item over: not shared, kept in its own world, shown in its view of the host's.
    HandIn,
    /// This player's own and nowhere else (what it bought, wares its own save releases, a talk's own shop marks and menu rows).
    Own,
}

impl Whose {
    /// Never sent, never taken from another game.
    pub fn is_own(self) -> bool {
        matches!(self, Whose::HandIn | Whose::Own)
    }
}

/// Whether `id` says that this player handed an item over to a merchant.
pub fn hand_in(id: u32) -> bool {
    HAND_INS.iter().any(|r| r.contains(&id))
}

/// Every hand-in flag.
pub fn hand_ins() -> impl Iterator<Item = u32> {
    HAND_INS.iter().cloned().flatten()
}

/// The goods behind the hand-ins: scrolls and prayer books, the bell bearings, the expansion's. Each player gives its own away for
/// itself, so "quest hand-ins together" (the cdylib's handins.rs) never takes, asks for or hides one.
pub fn hand_in_goods(goods: u32) -> bool {
    matches!(goods, 8_850..=8_866 | 8_910..=8_965 | 2_008_900..=2_008_910)
}

/// Whose flag `id` is: `stock` / `release`: the shop table names it so.
pub fn whose(id: u32, stock: bool, release: bool) -> Whose {
    if hand_in(id) {
        Whose::HandIn
    } else if HUSK_TALK.contains(&id)
        || matches!(id, 2_045_429_330 | 2_045_429_331)
        || TALK_ROWS.iter().any(|r| r.contains(&id))
        || stock
    {
        Whose::Own
    } else if !release {
        Whose::NoShopFlag
    } else if (9_000..10_000).contains(&id) || id >= 10_000_000 {
        Whose::Story
    } else {
        // Groups 60, 65, 67, 68 (whetblades, cookbooks): the own save's, set by what this player holds.
        Whose::Own
    }
}

/// "This player has the gesture" and "this player saw the tutorial": the thing goes to the player whose game runs the script,
/// so the flag alone would keep the other player from ever getting it. And the time a player let pass at its grace: the grace
/// talk keeps one of three "from" and one of three "to" flags for its own player; common events 4841 and 4842 read them on every
/// game and share what comes of it. Its name for the log.
pub fn own_thing(id: u32) -> Option<&'static str> {
    match id {
        4_820..=4_822 | 4_825..=4_827 => Some("time let pass at a grace"),
        60_800..=60_899 => Some("gesture"),
        69_000..=69_999 => Some("tutorial"),
        _ => None,
    }
}

/// "Run me again": the flag before the number of an NPC's step script. The script clears it when it starts and waits for it at its
/// end (51 scripts; the game keeps the place free in every block of twenty up to 4599, and 4718 for the one of 4719). Never a step.
pub fn restart_flag(id: u32) -> bool {
    ((3_100..4_600).contains(&id) && id % 20 == 18) || id == 4_718
}

/// What only the NPC step scripts read, and only the host's game runs those: [`restart_flag`], and which of three graces a player
/// sits at (4828-4830, set by its grace talk, cleared by the scripts 4399, 4419 and 4439). The host's own never needs to travel;
/// a guest's is a word to the host.
pub fn for_step_scripts(id: u32) -> bool {
    restart_flag(id) || (4_828..=4_830).contains(&id)
}

/// An NPC's block of quest flags (its steps and the flag its step script leaves when it ends).
pub fn npc_block(id: u32) -> bool {
    (3_100..5_000).contains(&id)
}

/// Flags whose "off" travels too (NPC steps), or that never go off (what a boss's death did to the story): a second "on" says
/// nothing about them, so they are never learned as temporary.
pub fn never_learned(id: u32) -> bool {
    npc_block(id) || (9_100..9_200).contains(&id) || id == 9_440
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The release flags of the regulation that lie in the story group or a map block (118), as the audit listed them.
    const STORY_RELEASES: [u32; 29] = [
        9101, 9104, 9107, 9108, 9111, 9112, 9115, 9116, 9118, 9119, 9120, 9122, 9123, 9130, 9131, 9133, 9140, 9143, 9146, 9148, 9155,
        9156, 9160, 9162, 9164, 9182, 9184, 9190, 9440,
    ];
    const MAP_STORY: [u32; 26] = [
        10_009_516, 11_009_455, 11_109_919, 14_009_267, 16_009_208, 35_009_326, 99_019_775, 99_019_780, 1_034_450_800,
        1_034_509_360, 1_035_530_800, 1_036_439_209, 1_036_489_208, 1_038_419_270, 1_038_419_271, 1_038_519_257, 1_040_529_255,
        1_040_549_205, 1_042_369_416, 1_043_360_800, 1_044_529_255, 1_048_370_800, 1_050_400_800, 1_050_560_800, 1_254_560_800,
        2_051_459_206,
    ];
    const MAP_HAND_INS: [u32; 32] = [
        11_109_745, 11_109_748, 11_109_751, 11_109_765, 11_109_770, 11_109_774, 11_109_777, 11_109_792, 11_109_799, 11_109_874,
        11_109_875, 11_109_876, 11_109_877, 11_109_878, 11_109_881, 11_109_883, 11_109_884, 1_034_509_450, 1_034_509_451,
        1_034_509_455, 1_037_469_300, 1_037_469_301, 1_037_469_305, 1_037_469_306, 1_037_469_309, 1_037_469_312, 1_037_469_314,
        1_037_469_315, 1_037_469_316, 1_044_369_244, 1_044_369_245, 1_044_369_250,
    ];

    #[test]
    fn a_boss_story_flag_is_not_a_shop_flag() {
        for id in STORY_RELEASES.into_iter().chain(MAP_STORY) {
            assert_eq!(whose(id, false, true), Whose::Story, "{id}");
            assert!(!whose(id, false, true).is_own());
        }
    }

    #[test]
    fn stock_and_own_groups_stay_per_player() {
        // What this player bought, also where the same flag releases another ware (21 flags are both).
        assert_eq!(whose(67_000, true, true), Whose::Own);
        assert_eq!(whose(100_150, true, false), Whose::Own);
        assert_eq!(whose(1_042_369_416, true, true), Whose::Own);
        // Whetblades and cookbooks.
        for id in [60_150, 65_610, 67_020, 68_000, 6_001] {
            assert_eq!(whose(id, false, true), Whose::Own, "{id}");
        }
        // Not in the table at all.
        assert_eq!(whose(9_100, false, false), Whose::NoShopFlag);
        assert_eq!(whose(3_427, false, false), Whose::NoShopFlag);
        assert_eq!(whose(0, false, false), Whose::NoShopFlag);
    }

    #[test]
    fn an_item_handed_to_a_merchant_is_each_players_own() {
        for id in MAP_HAND_INS {
            assert_eq!(whose(id, false, true), Whose::HandIn, "{id}");
        }
        // Three books' flags are in no shop row; the talk sets them the same way.
        for id in [11_109_879, 11_109_880, 11_109_882] {
            assert_eq!(whose(id, false, false), Whose::HandIn, "{id}");
        }
        // The husks' own talk marks and the shop marks a talk switches around its window; not Melina's trip (11109786).
        for id in [11_109_780, 11_109_781, 11_109_785, 2_045_429_330, 2_045_429_331] {
            assert_eq!(whose(id, false, true), Whose::Own, "{id}");
        }
        assert_eq!(whose(11_109_786, false, false), Whose::NoShopFlag);
        // A menu row for a thing this player holds, in or out of the shop table.
        for id in [11_109_860, 11_109_867, 11_109_870, 11_109_886, 1_044_369_238, 1_044_369_239, 1_044_369_240, 1_044_369_243, 1_039_399_226] {
            assert_eq!(whose(id, false, false), Whose::Own, "{id}");
        }
        for id in [11_109_859, 11_109_871, 11_109_887, 1_044_369_236] {
            assert_eq!(whose(id, false, false), Whose::NoShopFlag, "{id}");
        }
        // Sellen's talk works with 1044369249 itself.
        assert_eq!(whose(1_044_369_249, false, false), Whose::NoShopFlag);
    }

    #[test]
    fn every_hand_in_is_listed_once() {
        let mut all: Vec<u32> = hand_ins().collect();
        assert!(all.iter().all(|id| hand_in(*id)) && !hand_in(0));
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
        // 68 + 10 bearings, 11 + 6 + 17 + 3 books.
        assert_eq!(n, 115);
    }

    /// Quest items stay "handed in together": Deathroot, Rya's necklace, a seedbed curse, the academy keys.
    #[test]
    fn bearings_and_books_are_no_quest_hand_in() {
        for goods in [8_850, 8_866, 8_910, 8_965, 2_008_900, 2_008_910] {
            assert!(hand_in_goods(goods), "{goods}");
        }
        for goods in [2_090, 8_109, 8_136, 8_164, 8_174, 8_193, 8_867, 8_909, 8_966, 8_980, 2_008_033] {
            assert!(!hand_in_goods(goods), "{goods}");
        }
    }

    #[test]
    fn gestures_and_tutorials_stay_own() {
        assert_eq!(own_thing(60_835), Some("gesture"));
        assert_eq!(own_thing(69_420), Some("tutorial"));
        for id in [60_799, 60_900, 60_510, 68_999, 70_000, 9_101] {
            assert_eq!(own_thing(id), None, "{id}");
        }
    }

    /// The 51 flags a step script clears at its start and waits for at its end (the decode), and what lies next to them.
    #[test]
    fn the_flag_before_a_step_scripts_number_is_no_step() {
        const SCRIPTS: [u32; 51] = [
            3119, 3199, 3239, 3279, 3379, 3399, 3419, 3439, 3459, 3479, 3579, 3599, 3619, 3639, 3659, 3679, 3699, 3719, 3739, 3759, 3779,
            3799, 3819, 3839, 3879, 3899, 3919, 3979, 4059, 4079, 4139, 4159, 4179, 4199, 4219, 4239, 4259, 4279, 4299, 4319, 4339, 4359,
            4379, 4399, 4419, 4439, 4459, 4479, 4499, 4579, 4719,
        ];
        for script in SCRIPTS {
            assert!(restart_flag(script - 1) && for_step_scripts(script - 1), "{script}");
            assert!(!restart_flag(script) && !restart_flag(script - 2), "{script}");
        }
        // Steps with the same last digits, and the grace talk's 4698.
        for id in [3_098, 3_187, 3_191, 4_698, 4_738, 4_758, 4_778, 4_798, 4_858, 4_898, 4_918] {
            assert!(!for_step_scripts(id), "{id}");
        }
        assert!((4_828..=4_830).all(for_step_scripts) && !restart_flag(4_828));
        // The time a player lets pass is its own (4820-4822 from, 4825-4827 to).
        for id in [4_820, 4_821, 4_822, 4_825, 4_826, 4_827] {
            assert!(own_thing(id).is_some() && !for_step_scripts(id), "{id}");
        }
        assert!([4_819, 4_823, 4_824, 4_828, 4_831].into_iter().all(|id| own_thing(id).is_none()));
    }

    #[test]
    fn npc_blocks_and_boss_story_are_never_learned() {
        for id in [3_100, 3_187, 4_705, 4_999, 9_100, 9_101, 9_190, 9_440] {
            assert!(never_learned(id), "{id}");
        }
        for id in [3_099, 5_000, 9_000, 9_200, 9_801, 551, 10_009_549, 1_042_369_202] {
            assert!(!never_learned(id), "{id}");
        }
    }
}
