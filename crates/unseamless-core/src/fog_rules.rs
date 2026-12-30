//! Boss fogs and boss intros on a guest (docs/plans/2026-12-07c/02-guest-fog-and-boss-intro.md, live switches
//! `intro_keeps_world` and `guest_fog_follow`): the pure decisions of solo_feel.rs and solo_rules.rs.
//!
//! - Which event scripts a guest works by hand ([`is_interaction`]) and which hand something to the world's owner
//!   ([`owner_only`]): those keep every vanilla world answer on the guest, so a boss intro plays the phantom's scene
//!   (2002[3], no warp) and only the host's game runs the boss, the bar, the banner and the cutscene with a warp.
//! - A world test (1003[12] skip / 1003[13] goto / 1003[14] end) whose covered range plays a cutscene keeps its true
//!   answer in a script that stays a hand interaction ([`covers_cutscene`], [`keeps_true`]).
//! - The boss fogs (docs/plans/2026-12-28/12-every-boss-fog-lets-both-players-in.md, PORT item 197): the owner's half is found
//!   by what its script does ([`owner_fog`]) and answers a guest as its owner up to the guard before the entry
//!   ([`fog_forced`]); the visitor's half is a script that asks for a co-op phantom alone (`party_place::OwnType::Helper`).
//! - The event parameters (X0, X4, ...) as the game substitutes them ([`ParamEntry`], [`filled`]).
//!
//! An instruction is `(bank, index)` as the game's script data holds it (`door_watch::instruction_ids`), or a [`Raw`] one with
//! its argument words (`door_watch::whole_script`).

use crate::party_place::{Known, known};

/// One instruction with its argument words.
pub type Raw = crate::temp_flags::Ins;

/// One EMEVD instruction id: (bank, index).
pub type Ins = (u32, u32);

/// Instructions that make a script something the player does with their own hands: an action button in an area
/// (3[24]), an ObjAct use (5[2]) and the ObjAct's own state (2005[5] / [6] / [14]) (solo_feel.rs, build 20).
pub const INTERACTION_INSTRUCTIONS: [Ins; 5] = [(3, 24), (5, 2), (2005, 5), (2005, 6), (2005, 14)];

/// Build 23's owner-only list (2009[6] boss room entry, 2004[28] network update authority): the rule with live switch
/// `intro_keeps_world` off.
pub const BUILD23_OWNER_ONLY: [Ins; 2] = [(2009, 6), (2004, 28)];

/// Whether an instruction hands something to the world's owner (spec 02 decision 1; names from the EMEDF list):
/// 2009[4] ActivateMultiplayerdependantBuffs, 2009[6] IssueBossRoomEntryNotification, 2009[8]
/// SendInvadingPhantomsHome, 2009[11] SendAllPhantomsHome, 2009[12] SendAllPhantomsHomeAndUpdateServerPvpStats,
/// 2003[11] DisplayBossHealthBar, 2003[12] HandleBossDefeatAndDisplayBanner, 2003[16] TriggerMultiplayerEvent, 2002[11]
/// PlayCutsceneToPlayerAndWarp, 2002[12] PlayCutsceneToPlayerAndWarpWithWeatherAndTime, 2004[28]
/// SetNetworkUpdateAuthority. An explicit list: 2009[0] RegisterLadder and 2009[3] RegisterBonfire belong to ladders and
/// graces (hand interactions), and an unknown bank-2009 index is not owner-only either.
pub fn owner_only(i: Ins) -> bool {
    matches!(
        i,
        (2009, 4 | 6 | 8 | 11 | 12) | (2003, 11 | 12 | 16) | (2002, 11 | 12) | (2004, 28)
    )
}

/// Whether a script with these instructions is the player's own interaction (the rule with `intro_keeps_world` on).
pub fn is_interaction(ids: &[Ins]) -> bool {
    ids.iter().any(|i| INTERACTION_INSTRUCTIONS.contains(i)) && !ids.iter().any(|i| owner_only(*i))
}

/// Build 23's rule (`intro_keeps_world` off).
pub fn is_interaction_build23(ids: &[Ins]) -> bool {
    ids.iter().any(|i| INTERACTION_INSTRUCTIONS.contains(i)) && !ids.iter().any(|i| BUILD23_OWNER_ONLY.contains(i))
}

/// The owner-only instructions a script holds, each once, in script order (the class line).
pub fn owner_only_held(ids: &[Ins]) -> Vec<Ins> {
    let mut held = Vec::new();
    for i in ids {
        if owner_only(*i) && !held.contains(i) {
            held.push(*i);
        }
    }
    held
}

/// `bank[index]` list text (`2009[8], 2002[11]`).
pub fn ids_text(ids: &[Ins]) -> String {
    ids.iter().map(|(b, i)| format!("{b}[{i}]")).collect::<Vec<_>>().join(", ")
}

/// An immediate world test and what it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTest {
    /// 1003[12] SkipIfPlayerIsInWorldType: skip this many lines.
    Skip(u32),
    /// 1003[13] GotoIfPlayerIsInWorldType: go to this label (1014[n]).
    Goto(u32),
    /// 1003[14] EndIfPlayerIsInWorldType.
    End,
}

/// The world test an instruction is, from its first argument byte (the line count of a skip, the label of a goto; an
/// end's first byte is its end kind). None: not a world test, or a skip / goto whose argument was not read.
pub fn world_test(ins: Ins, first_arg: Option<u8>) -> Option<WorldTest> {
    match ins {
        (1003, 12) => first_arg.map(|n| WorldTest::Skip(u32::from(n))),
        (1003, 13) => first_arg.map(|l| WorldTest::Goto(u32::from(l))),
        (1003, 14) => Some(WorldTest::End),
        _ => None,
    }
}

/// The labels of a script: (instruction index, label number) of every 1014[n].
pub fn labels(ids: &[Ins]) -> Vec<(usize, u32)> {
    ids.iter().enumerate().filter(|(_, i)| i.0 == 1014).map(|(k, i)| (k, i.1)).collect()
}

/// Whether the range a world test at `at` covers holds a bank-2002 (cutscene) instruction (decision 2): a skip covers
/// `at+1 ..= at+n`, a goto `at+1 ..=` its label (the first 1014[L] after the test), an end everything after it. A goto
/// whose label is not found reads as covering (the true answer is the safe one).
pub fn covers_cutscene(ids: &[Ins], labels: &[(usize, u32)], at: usize, test: WorldTest) -> bool {
    let last = match test {
        WorldTest::Skip(n) => at.saturating_add(n as usize),
        WorldTest::Goto(l) => match labels.iter().find(|(k, n)| *k > at && *n == l) {
            Some((k, _)) => *k,
            None => return true,
        },
        WorldTest::End => usize::MAX,
    };
    ids.iter().enumerate().skip(at.saturating_add(1)).take_while(|(k, _)| *k <= last).any(|(_, i)| i.0 == 2002)
}

/// The boss intros a world test may turn into a warp: 2002[11] and 2002[12] (the cutscene with a warp, with and without
/// its weather and time; docs/plans/2026-12-08/04 decision 4). 2002[3] (no warp) and every other cutscene are not.
pub const WARP_INTROS: [u32; 2] = [11, 12];

/// Whether the world test at `at` is the one that guards a boss intro's warp (spec 2026-12-08/04 decision 4): a
/// 1003[12/13/14] whose covered range ([`covers_cutscene`]'s rule) holds a 2002[11] or [12] with no other world test
/// between it and that intro (Margit 10002860: index 29, not the 2009[8] test at 27). An unreadable argument, a goto
/// with no label or any other instruction is not one: the warp branch is kept.
pub fn covers_intro(ids: &[Ins], at: usize, first_arg: Option<u8>) -> bool {
    let Some(test) = ids.get(at).and_then(|i| world_test(*i, first_arg)) else { return false };
    let last = match test {
        WorldTest::Skip(n) => at.saturating_add(n as usize),
        WorldTest::Goto(l) => match labels(ids).iter().find(|(k, n)| *k > at && *n == l) {
            Some((k, _)) => *k,
            None => return false,
        },
        WorldTest::End => usize::MAX,
    };
    for (k, i) in ids.iter().enumerate().skip(at.saturating_add(1)) {
        if k > last {
            return false;
        }
        if i.0 == 2002 && WARP_INTROS.contains(&i.1) {
            return true;
        }
        if world_test(*i, Some(1)).is_some() {
            return false;
        }
    }
    false
}

/// Whether a world test of a hand-interaction script keeps its true answer on the guest: only a script that plays a
/// cutscene somewhere (any bank-2002 instruction) is concerned; in one, an unreadable index or test keeps the true
/// answer, a readable one keeps it when its covered range plays a cutscene. An end test (1003[14]) whose range runs a
/// command (bank 2000 and up) before its first cutscene does not ([`end_runs_commands_first`]): its true answer would
/// end the guest's whole interaction, flags, items and ObjAct states included, where build 23's "own world" ran them and
/// only the scene waited for the host's.
pub fn keeps_true(ids: &[Ins], at: Option<usize>, first_arg: Option<u8>) -> bool {
    if !ids.iter().any(|i| i.0 == 2002) {
        return false;
    }
    let Some(at) = at else { return true };
    let Some(test) = ids.get(at).and_then(|i| world_test(*i, first_arg)) else {
        return true;
    };
    covers_cutscene(ids, &labels(ids), at, test) && (test != WorldTest::End || end_runs_commands_first(ids, at).is_none())
}

/// For an end test at `at` whose range plays a cutscene: the first command (bank 2000 and up, not a cutscene) the
/// script runs before that cutscene, if any (the reason such a test keeps build 23's answer; its log line). None: not
/// an end test, no cutscene after it, or the cutscene comes first.
pub fn end_runs_commands_first(ids: &[Ins], at: usize) -> Option<Ins> {
    if ids.get(at) != Some(&(1003, 14)) {
        return None;
    }
    let after = ids.get(at.saturating_add(1)..)?;
    let scene = after.iter().position(|i| i.0 == 2002)?;
    after[..scene].iter().find(|i| i.0 >= 2000).copied()
}

/// The local player's entity id in a script.
pub const LOCAL_PLAYER: u32 = 10000;
/// The co-op (white) phantom chr type a visitor's own scripts ask for.
pub const COOP_PHANTOM_TYPE: i8 = 1;
/// The animation of the walk through a fog (2004[14], the player turned to the region behind it).
const FOG_WALK_ANIM: u32 = 60060;

/// The first walk through a fog at or after `from`.
pub(crate) fn fog_walk(ins: &[Known], from: usize) -> Option<usize> {
    let walks = |i: &Known| i.is(2004, 14) && i.word(0) == Some(LOCAL_PLAYER) && i.word(2) == Some(FOG_WALK_ANIM);
    (from..ins.len()).find(|k| walks(&ins[*k]))
}

/// The world owner's half of a boss fog, by its instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OwnerFog {
    /// The action button at the fog (3[24]; its asset is word 2).
    pub button: usize,
    /// The world test before the entry steps (1003[13], another world goes past them).
    pub guard: usize,
    /// The networked "somebody is through" flag X12 (2003[69]; the flag is word 1).
    pub started: usize,
}

impl OwnerFog {
    /// Whether an immediate world test at `at` answers "my world" on a guest (pure): up to the guard. The guard and
    /// everything after it keep the game's answer: only the host's game takes the boss's authority.
    pub fn own_world_at(self, at: usize) -> bool {
        at < self.guard
    }
}

/// The owner's half of a boss fog (pure): the button, the walk through, then a world test, the entry steps of the boss
/// room (2009[6], 2004[28] or 2009[4]) and the "somebody is through" flag. The common event 9005800 and its eight copies
/// with numbers of their own; nothing else in the game's scripts.
pub fn owner_fog(list: &[Raw], params: &[ParamEntry]) -> Option<OwnerFog> {
    let ins = known(list, params);
    let first = |from: usize, which: &[Ins]| (from..ins.len()).find(|k| which.iter().any(|(b, i)| ins[*k].is(*b, *i)));
    let button = first(0, &[(3, 24)])?;
    let walk = fog_walk(&ins, button)?;
    let entry = first(walk, &[(2009, 6), (2004, 28), (2009, 4)])?;
    let world = |i: &Known| i.is(1003, 12) || i.is(1003, 13) || i.is(1003, 14);
    let guard = (walk..entry).rev().find(|k| world(&ins[*k])).filter(|k| ins[*k].byte(1) == Some(1))?;
    Some(OwnerFog { button, guard, started: first(entry, &[(2003, 69)])? })
}

/// Whether an owner's boss fog gives a guest "own world" (pure): with `guest_boss_fog_first` on, while its X12 reads off
/// (nobody is through), and after that as long as no visitor's fog offers the way in at the same button (`offered`). X12
/// unread (None): forced. `follow_on`, live switch `guest_fog_follow`; off: always forced (build 23).
pub fn fog_forced(guest: bool, switch_first: bool, x12_on: Option<bool>, offered: bool, follow_on: bool) -> bool {
    guest && switch_first && !(follow_on && x12_on == Some(true) && offered)
}

/// One parameter entry of an event (the script data's parameter table, 0x20 bytes each: +0 instruction index, +8
/// target byte in that instruction's arguments, +0x10 source byte in the event's parameters, +0x18 byte count).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamEntry {
    pub instruction: u32,
    pub target: u64,
    pub source: u64,
    pub count: u32,
}

/// The u32 the game substitutes into instruction `instruction` at argument byte `target`, from the event's parameter
/// bytes; None when no 4-byte entry targets it or its source lies outside the bytes.
pub fn param_word(entries: &[ParamEntry], params: &[u8], instruction: u32, target: u64) -> Option<u32> {
    let e = entries.iter().find(|e| e.instruction == instruction && e.target == target && e.count >= 4)?;
    let at = usize::try_from(e.source).ok()?;
    let bytes = params.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// A script's instructions with its caller's parameters filled in, as the game does it when each one runs (bytes past the
/// caller's own read as 0).
pub fn filled(list: &[Raw], entries: &[ParamEntry], params: &[u8]) -> Vec<Raw> {
    let mut out = list.to_vec();
    for e in entries {
        let Some((_, _, words)) = out.get_mut(e.instruction as usize) else { continue };
        for k in 0..u64::from(e.count.min(256)) {
            let at = (e.target.saturating_add(k)) as usize;
            let Some(word) = words.get_mut(at / 4) else { break };
            let byte = params.get(e.source.saturating_add(k) as usize).copied().unwrap_or(0);
            let shift = at % 4 * 8;
            *word = (*word & !(0xff << shift)) | (u32::from(byte) << shift);
        }
    }
    out
}

/// The parameter bytes as little-endian u32 words (the log line; a short tail is dropped).
pub fn param_words(params: &[u8]) -> Vec<u32> {
    params.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Godrick's intro script 10002810 (guest run 4 dump, 2026-12-08: 73 instructions).
    const GODRICK_INTRO: [Ins; 73] = [
        (1003, 101), (2004, 5), (2004, 39), (2004, 4), (2005, 3), (2005, 3), (2005, 3), (1003, 101), (2005, 3), (2005, 3),
        (1000, 4), (1014, 10), (2005, 3), (2005, 3), (1000, 4), (1014, 0), (2005, 6), (2004, 1), (4, 3), (4, 3), (4, 3),
        (4, 3), (4, 3), (1000, 2), (1003, 101), (2003, 18), (2005, 3), (2005, 3), (2005, 3), (2005, 3), (3, 0), (3, 2),
        (0, 0), (2006, 1), (2006, 1), (2006, 1), (2006, 1), (2006, 1), (1003, 12), (2009, 8), (1003, 12), (2002, 11),
        (1000, 3), (2002, 3), (1001, 6), (1003, 12), (2008, 4), (2006, 2), (2006, 2), (2006, 2), (2006, 2), (2006, 2),
        (2005, 3), (2005, 3), (2004, 41), (2005, 3), (2003, 18), (2003, 69), (1000, 103), (1014, 1), (2005, 3), (2005, 3),
        (2005, 3), (2005, 3), (2005, 3), (2004, 41), (3, 0), (3, 2), (0, 0), (1014, 2), (2004, 1), (2004, 34), (2003, 11),
    ];
    /// Godrick's defeat script 10002800 (host and guest dumps, 2026-12-08).
    const GODRICK_DEFEAT: [Ins; 31] = [
        (1003, 2), (4, 2), (2004, 4), (2004, 4), (2006, 2), (2006, 2), (2006, 2), (1001, 0), (2010, 2), (3, 26), (4, 0),
        (4, 5), (0, 0), (3, 0), (0, 0), (2003, 12), (1003, 12), (2003, 16), (2003, 69), (2003, 66), (1003, 12),
        (2003, 66), (1003, 1), (2003, 66), (2003, 68), (2006, 1), (2006, 1), (2005, 6), (11, 2), (0, 0), (2010, 7),
    ];

    #[test]
    fn godrick_intro_is_not_an_interaction() {
        assert!(is_interaction_build23(&GODRICK_INTRO), "build 23 classed it as a hand interaction (report 9)");
        assert!(!is_interaction(&GODRICK_INTRO));
        assert_eq!(owner_only_held(&GODRICK_INTRO), vec![(2009, 8), (2002, 11), (2003, 11)]);
        assert_eq!(ids_text(&owner_only_held(&GODRICK_INTRO)), "2009[8], 2002[11], 2003[11]");
        // The guest's owner branch (index 40 skips the warp scene) and the phantom branch (43, the plain scene).
        assert_eq!(GODRICK_INTRO[41], (2002, 11));
        assert_eq!(GODRICK_INTRO[43], (2002, 3));
    }

    #[test]
    fn godrick_defeat_script_keeps_world() {
        assert!(is_interaction_build23(&GODRICK_DEFEAT));
        assert!(!is_interaction(&GODRICK_DEFEAT));
        assert_eq!(owner_only_held(&GODRICK_DEFEAT), vec![(2003, 12), (2003, 16)]);
    }

    #[test]
    fn doors_and_levers_keep_their_class() {
        // 90005500 (the Stranded Graveyard door; its dump is cut at 80 instructions), 10002501, 18000050, 10012560.
        let door: Vec<Ins> = [
            (3, 0), (3, 0), (0, 0), (3, 0), (3, 0), (0, 0), (0, 0), (3, 0), (1000, 101), (1003, 101), (1003, 203),
            (2005, 6), (2005, 6), (5, 2), (3, 0), (3, 2), (1000, 10), (3, 0), (0, 0), (0, 0), (0, 0), (0, 0), (1003, 203),
            (2005, 6), (1003, 203), (2003, 69), (2003, 69), (2003, 66), (1000, 107), (1003, 101),
        ]
        .to_vec();
        let lever = [
            (3, 0), (3, 0), (1000, 101), (2005, 7), (2005, 6), (1000, 4), (1014, 0), (2005, 6), (3, 26), (5, 2), (0, 0),
            (2003, 69), (2003, 66), (1001, 0), (2005, 6), (2003, 18),
        ];
        let chapel = [
            (1003, 14), (1003, 2), (2005, 6), (3, 0), (3, 24), (0, 0), (0, 0), (0, 0), (1000, 107), (2007, 9), (1001, 0),
            (1003, 2), (1014, 0), (2005, 6),
        ];
        let objacts = [(1003, 101), (3, 26), (3, 0), (0, 0), (2003, 66), (1014, 0), (2005, 14), (2005, 14), (2005, 14), (2005, 14)];
        for ids in [&door[..], &lever[..], &chapel[..], &objacts[..]] {
            assert!(is_interaction_build23(ids));
            assert!(is_interaction(ids));
            assert!(owner_only_held(ids).is_empty());
            // None of them plays a cutscene: no world test of theirs is kept true.
            assert!(!keeps_true(ids, Some(0), Some(0)));
            assert!(!keeps_true(ids, None, None));
        }
        // 18000050's end test at 0 covers its whole script, which plays no scene.
        assert!(!covers_cutscene(&chapel, &labels(&chapel), 0, WorldTest::End));
    }

    #[test]
    fn ladders_and_graces_are_not_owner_only() {
        assert!(!owner_only((2009, 0)));
        assert!(!owner_only((2009, 3)));
        assert!(!owner_only((2009, 1)));
        assert!(!owner_only((2009, 13)));
        for i in [4, 6, 8, 11, 12] {
            assert!(owner_only((2009, i)), "2009[{i}]");
        }
        for i in [(2003, 11), (2003, 12), (2003, 16), (2002, 11), (2002, 12), (2004, 28)] {
            assert!(owner_only(i));
        }
        // Plain scenes, flags and the bar's neighbours are not.
        for i in [(2002, 3), (2002, 1), (2003, 66), (2003, 69), (2004, 1), (2003, 18)] {
            assert!(!owner_only(i));
        }
        let ladder = [(2005, 6), (2009, 0), (1000, 4)];
        assert!(is_interaction(&ladder));
        let grace = [(3, 24), (2009, 3)];
        assert!(is_interaction(&grace));
        for i in [4, 6, 8, 11, 12] {
            assert!(!is_interaction(&[(2005, 6), (2009, i)]), "2009[{i}]");
        }
    }

    #[test]
    fn a_lever_with_a_plain_scene_keeps_the_true_answer_only_at_that_test() {
        // A lever: the button, a skip over the scene for the other world, the scene, then a skip over a flag.
        let lever = [(3, 24), (0, 0), (1003, 12), (2002, 3), (2003, 66), (1003, 12), (2003, 66), (2005, 6)];
        assert!(is_interaction(&lever));
        assert!(keeps_true(&lever, Some(2), Some(1)));
        assert!(!keeps_true(&lever, Some(5), Some(1)));
        // A skip of 0 lines covers nothing.
        assert!(!keeps_true(&lever, Some(2), Some(0)));
    }

    #[test]
    fn covered_range_forms() {
        let ids = [(1003, 12), (1003, 13), (1003, 14), (2003, 66), (1014, 3), (2002, 3), (1014, 4), (2003, 66)];
        let l = labels(&ids);
        assert_eq!(l, vec![(4, 3), (6, 4)]);
        // Skip: 1..=2 holds no scene, 1..=5 does.
        assert!(!covers_cutscene(&ids, &l, 0, WorldTest::Skip(2)));
        assert!(covers_cutscene(&ids, &l, 0, WorldTest::Skip(5)));
        assert!(covers_cutscene(&ids, &l, 0, WorldTest::Skip(200)));
        // Goto: to L3 (index 4) holds none, to L4 (index 6) holds the scene at 5; a missing label reads as covering.
        assert!(!covers_cutscene(&ids, &l, 1, WorldTest::Goto(3)));
        assert!(covers_cutscene(&ids, &l, 1, WorldTest::Goto(4)));
        assert!(covers_cutscene(&ids, &l, 1, WorldTest::Goto(9)));
        // A label before the test is not its target.
        assert!(covers_cutscene(&ids, &l, 5, WorldTest::Goto(3)));
        // End: everything after.
        assert!(covers_cutscene(&ids, &l, 2, WorldTest::End));
        assert!(!covers_cutscene(&ids, &l, 5, WorldTest::End));
        // The world test from its first argument byte; a skip or goto with no argument is unreadable.
        assert_eq!(world_test((1003, 12), Some(2)), Some(WorldTest::Skip(2)));
        assert_eq!(world_test((1003, 13), Some(3)), Some(WorldTest::Goto(3)));
        assert_eq!(world_test((1003, 14), None), Some(WorldTest::End));
        assert_eq!(world_test((1003, 12), None), None);
        assert_eq!(world_test((1003, 101), Some(1)), None);
        // Unreadable index, unreadable argument or a non-test at the index: the true answer (scripts with a scene).
        assert!(keeps_true(&ids, None, Some(1)));
        assert!(keeps_true(&ids, Some(0), None));
        assert!(keeps_true(&ids, Some(3), Some(1)));
        assert!(keeps_true(&ids, Some(99), Some(1)));
        assert!(!keeps_true(&ids, Some(0), Some(2)));
    }

    #[test]
    fn an_end_test_with_effects_before_its_scene_keeps_the_own_world_answer() {
        // An interaction guarded by "end if in another world", its button, a flag and an item, then a plain scene:
        // the true answer would end the guest's whole interaction, so the test keeps build 23's "own world".
        let effects_first = [(1003, 14), (3, 24), (0, 0), (2003, 66), (2003, 4), (2002, 3), (1000, 4)];
        assert!(covers_cutscene(&effects_first, &labels(&effects_first), 0, WorldTest::End));
        assert_eq!(end_runs_commands_first(&effects_first, 0), Some((2003, 66)));
        assert!(!keeps_true(&effects_first, Some(0), Some(0)));
        // The scene before any command (only conditions, waits and control flow in between): kept true.
        let scene_first = [(1003, 14), (3, 24), (0, 0), (1001, 0), (2002, 3), (2003, 66)];
        assert_eq!(end_runs_commands_first(&scene_first, 0), None);
        assert!(keeps_true(&scene_first, Some(0), Some(0)));
        // A skip or goto over the same commands is unchanged (the script goes on after its range).
        let skip = [(1003, 12), (2003, 66), (2002, 3), (2003, 66), (3, 24)];
        assert_eq!(end_runs_commands_first(&skip, 0), None);
        assert!(keeps_true(&skip, Some(0), Some(2)));
        // Not an end test, or no scene after it: None.
        assert_eq!(end_runs_commands_first(&[(1003, 14), (2003, 66)], 0), None);
        assert_eq!(end_runs_commands_first(&effects_first, 1), None);
        assert_eq!(end_runs_commands_first(&effects_first, 99), None);
        // 916 (every guest log of 2026-12-08: the m20_01 trip): its end test at 1 runs a dialog before the warp scene.
        // Under the current rule 916 is not a hand interaction (2002[11] is owner-only), so this rule never asks.
        let trip = [
            (2000, 2), (1003, 14), (1003, 2), (1003, 101), (3, 4), (1000, 101), (3, 26), (3, 6), (0, 0), (3, 24), (0, 0),
            (2007, 10), (1003, 2), (1001, 0), (1014, 0), (2003, 66), (2003, 66), (2003, 23), (2000, 5), (2003, 80),
            (2002, 11),
        ];
        assert_eq!(end_runs_commands_first(&trip, 1), Some((2007, 10)));
        assert!(!is_interaction(&trip) && is_interaction_build23(&trip));
    }

    /// A script of `len` instructions that holds these (index, bank, id, words); the rest are labels.
    fn sparse(len: usize, held: &[(usize, u32, u32, &[u32])]) -> Vec<Raw> {
        let mut list: Vec<Raw> = vec![(1014, 99, Vec::new()); len];
        for (at, bank, index, words) in held {
            list[*at] = (*bank, *index, words.to_vec());
        }
        list
    }

    /// Words of a world test: skip / goto / end `first`, "another world" (1) or "my world" (0).
    fn asks(first: u32, other: u32) -> u32 {
        first | other << 8
    }

    /// An owner's fog as its script holds it: the button, the walk, the guard, the entry steps, X12 (the first one networked).
    fn owner(id: u32, len: usize, button: usize, walk: usize, guard: usize, x12: usize, gotos: [usize; 2]) -> (u32, Vec<Raw>, OwnerFog) {
        let mut held: Vec<(usize, u32, u32, Vec<u32>)> = vec![
            (gotos[0], 1003, 13, vec![asks(3, 1)]),
            (gotos[1], 1003, 13, vec![asks(2, 1)]),
            (button, 3, 24, vec![3, 10000, 1]),
            (walk, 2004, 14, vec![10000, 2, 60060, 1]),
            (walk + 2, 2004, 14, vec![10000, 2, 60060, 0]),
            (guard, 1003, 13, vec![asks(2, 1)]),
            (x12 - 1, 2009, 4, vec![5]),
            (x12, 2003, 69, vec![0, 7, 1]),
            (x12 + 1, 1003, 14, vec![asks(0, 1)]),
            (x12 + 4, 1003, 14, vec![asks(0, 1)]),
            (len - 3, 2004, 14, vec![10000, 2, 60060, 1]),
        ];
        held.sort();
        let list = sparse(len, &held.iter().map(|(a, b, i, w)| (*a, *b, *i, &w[..])).collect::<Vec<_>>());
        (id, list, OwnerFog { button, guard, started: x12 })
    }

    /// The common fog and its eight copies (indexes as read from the 2.7.2.0 scripts).
    fn owners() -> [(u32, Vec<Raw>, OwnerFog); 9] {
        [
            owner(9005800, 63, 18, 26, 43, 48, [15, 22]),
            owner(30052870, 63, 18, 26, 43, 48, [15, 22]),
            owner(31192845, 63, 18, 26, 43, 48, [15, 22]),
            owner(31002830, 64, 19, 27, 44, 49, [16, 23]),
            owner(31002870, 64, 19, 27, 44, 49, [16, 23]),
            owner(31102815, 63, 17, 25, 42, 48, [14, 21]),
            owner(31212815, 63, 17, 25, 42, 48, [14, 21]),
            owner(16002846, 66, 18, 26, 46, 51, [15, 22]),
            owner(12022869, 61, 18, 25, 42, 46, [15, 22]),
        ]
    }

    #[test]
    fn the_owner_fogs_are_found_and_nothing_else() {
        for (id, list, fog) in owners() {
            assert_eq!(owner_fog(&list, &[]), Some(fog), "{id}");
        }
        // 12032830: its button and walk come after the entry steps (the owner gets in another way).
        let other = sparse(
            51,
            &[(30, 1003, 13, &[asks(2, 1)]), (31, 2009, 6, &[0]), (35, 2003, 69, &[0, 7, 1]), (45, 3, 24, &[10, 10000, 1]), (47, 2004, 14, &[10000, 2, 60060, 1])],
        );
        assert_eq!(owner_fog(&other, &[]), None);
        // 11002503: a button, a walk, no entry. 9005801, the visitor's half: no entry either.
        assert_eq!(owner_fog(&sparse(12, &[(0, 1003, 14, &[asks(0, 1)]), (5, 3, 24, &[1, 10000, 1]), (10, 2004, 14, &[10000, 2, 60060, 1])]), &[]), None);
        // The walk of another character, or a turn with another animation, is none.
        for (word, value) in [(0, 20_010_700), (2, 0)] {
            let (_, mut list, _) = owner(9005800, 63, 18, 26, 43, 48, [15, 22]);
            for i in list.iter_mut().filter(|i| i.0 == 2004) {
                i.2[word] = value;
            }
            assert_eq!(owner_fog(&list, &[]), None);
        }
        assert_eq!(owner_fog(&[], &[]), None);
    }

    /// 9005800 gets exactly the answers builds 20 to 27 gave it by its pinned indexes.
    #[test]
    fn the_common_fog_answers_as_before() {
        let (_, list, fog) = owners()[0].clone();
        // Its flag X12 comes from the caller: the word is a parameter's, the place is the same.
        let entry = ParamEntry { instruction: 48, target: 4, source: 12, count: 4 };
        assert_eq!(owner_fog(&list, &[entry]), Some(fog));
        let tests: Vec<usize> = (0..list.len()).filter(|k| list[*k].0 == 1003).collect();
        assert_eq!(tests, vec![15, 22, 43, 49, 52]);
        assert_eq!(tests.into_iter().filter(|at| fog.own_world_at(*at)).collect::<Vec<_>>(), vec![15, 22]);
    }

    #[test]
    fn the_guard_and_the_entry_keep_the_true_answer() {
        for (id, list, fog) in owners() {
            assert!(!fog.own_world_at(fog.guard), "{id}: the boss's authority stays the host's");
            assert!((fog.guard..list.len()).all(|at| !fog.own_world_at(at)));
            assert!(fog.own_world_at(fog.button));
        }
        // A guard that asks for "my world" is another script.
        let (_, mut list, fog) = owners()[0].clone();
        list[fog.guard].2[0] = asks(2, 0);
        assert_eq!(owner_fog(&list, &[]), None);
    }

    #[test]
    fn a_started_fog_without_a_visitors_half_stays_open() {
        // Nobody through -> forced; somebody through and the visitor's fog offers -> the game's; unread -> forced.
        assert!(fog_forced(true, true, Some(false), false, true) && fog_forced(true, true, Some(false), true, true));
        assert!(!fog_forced(true, true, Some(true), true, true));
        assert!(fog_forced(true, true, None, true, true));
        // 31002870 has no visitor's half; that of 31102815 waits for a flag of its own first.
        assert!(fog_forced(true, true, Some(true), false, true));
        // guest_fog_follow off: build 23, forced whatever X12 reads.
        assert!(fog_forced(true, true, Some(true), true, false) && fog_forced(true, true, Some(false), true, false));
        // Not a guest, or guest-first off: never.
        for x12 in [None, Some(false), Some(true)] {
            assert!(!fog_forced(false, true, x12, false, true) && !fog_forced(true, false, x12, false, true));
        }
    }

    #[test]
    fn a_callers_parameters_are_filled_in() {
        // 9005800 at Godrick: X0 10000800, X12 10002805, and two bytes into the middle of a word.
        let params: Vec<u8> = [10_000_800u32, 10_001_800, 10_002_800, 10_002_805, 0xBBAA].iter().flat_map(|w| w.to_le_bytes()).collect();
        let list: Vec<Raw> = vec![(1003, 101, vec![266, 0]), (2003, 69, vec![0, 0, 1]), (2005, 13, vec![0x11223344])];
        let entries = [
            ParamEntry { instruction: 0, target: 4, source: 0, count: 4 },
            ParamEntry { instruction: 1, target: 4, source: 12, count: 4 },
            ParamEntry { instruction: 2, target: 1, source: 16, count: 2 },
            // Past the script, past the words, past the caller's bytes.
            ParamEntry { instruction: 9, target: 0, source: 0, count: 4 },
            ParamEntry { instruction: 1, target: 12, source: 0, count: 4 },
        ];
        let out = filled(&list, &entries, &params);
        assert_eq!(out, vec![(1003, 101, vec![266, 10_000_800]), (2003, 69, vec![0, 10_002_805, 1]), (2005, 13, vec![0x11BBAA44])]);
        let short = [ParamEntry { instruction: 1, target: 4, source: 18, count: 4 }];
        assert_eq!(filled(&list, &short, &params)[1].2, vec![0, 0, 1], "a caller that passes fewer reads 0");
        assert_eq!(filled(&list, &[], &[]), list);
        assert_eq!((param_word(&entries, &params, 1, 4), param_word(&short, &params, 1, 4)), (Some(10_002_805), None));
        assert_eq!(param_word(&entries, &params, 2, 1), None, "two bytes are no word");
        assert_eq!(param_words(&params[..10]), vec![10_000_800, 10_001_800]);
    }
}
