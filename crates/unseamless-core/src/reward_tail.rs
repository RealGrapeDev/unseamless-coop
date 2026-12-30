//! A script's reward for a deed, given on the game that ran the deed: the pure decisions behind the cdylib's `guest_alone.rs`
//! (docs/plans/2026-12-28/11-a-map-only-the-guest-has-loaded.md, PORT item 196, live switch `guest_script_rewards`).
//!
//! Static analysis of 2.7.2.0's event scripts (ids, instruction indexes and numbers only). A named enemy's or a field boss's
//! script waits for the death on every game, sets its "dead" flag, and only then asks "is this my world" (1003[14]); the item
//! lot after that question is the host's alone. When the host does not have the map, nobody gets it. The script's shape says
//! which question that is: it comes after a wait, and nothing but item lots and waits comes behind it. A question at a map
//! start (the field bosses' second chance, 90005860 at 6) stays the host's.

use crate::fog_rules::{ParamEntry, param_word};
use crate::temp_flags::Ins;

/// One 4-byte argument of a script: as the list holds it, or a caller's parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Word {
    instruction: u32,
    byte: u64,
    raw: u32,
    param: bool,
}

impl Word {
    /// Word `k` of instruction `at`. None: not there, or a parameter overwrites a part of it only.
    fn of(list: &[Ins], entries: &[ParamEntry], at: usize, k: usize) -> Option<Word> {
        let raw = *list.get(at)?.2.get(k)?;
        let (instruction, byte) = (at as u32, k as u64 * 4);
        let mut over = entries.iter().filter(|e| e.instruction == instruction && e.target < byte + 4 && byte < e.target + u64::from(e.count));
        let param = match (over.next(), over.next()) {
            (None, _) => false,
            (Some(e), None) if e.target == byte && e.count == 4 => true,
            _ => return None,
        };
        Some(Word { instruction, byte, raw, param })
    }

    fn value(&self, entries: &[ParamEntry], bytes: &[u8]) -> Option<u32> {
        if self.param { param_word(entries, bytes, self.instruction, self.byte) } else { Some(self.raw) }
    }
}

/// A test that guards a reward: the lots behind it and the flags its script turned on for the deed just before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tail {
    lots: Vec<Word>,
    flags: Vec<Word>,
}

impl Tail {
    /// The lots this started event gives (`bytes`: its caller's parameters). None: a word could not be read, or no lot at all.
    pub fn lots(&self, entries: &[ParamEntry], bytes: &[u8]) -> Option<Vec<u32>> {
        let mut lots = Vec::new();
        for word in &self.lots {
            let lot = word.value(entries, bytes)?;
            // 0 and -1: the caller has no lot here.
            if lot as i32 > 0 {
                lots.push(lot);
            }
        }
        (!lots.is_empty()).then_some(lots)
    }

    /// The flags this started event turned on for the deed.
    pub fn flags(&self, entries: &[ParamEntry], bytes: &[u8]) -> Vec<u32> {
        self.flags.iter().filter_map(|w| w.value(entries, bytes)).filter(|f| *f as i32 > 0).collect()
    }
}

/// "End if this is another world" (1003[14], end kind 0, world type 1).
fn ends_in_another_world(ins: &Ins) -> bool {
    (ins.0, ins.1) == (1003, 14) && ins.2.first().is_some_and(|w| w & 0xFFFF == 0x0100)
}

/// A wait of the event itself (its main condition group) for something in the world: a flag, a character, an asset, a hit, or a
/// group of such tests. A time alone is no deed.
fn main_wait(ins: &Ins) -> bool {
    (matches!(ins.0, 3 | 4 | 5 | 9 | 11) || (ins.0, ins.1) == (0, 0)) && ins.2.first().is_some_and(|w| w & 0xFF == 0)
}

/// What the test at `at` guards (pure), from the script's own list and the entries of its parameter table. None: anything but a
/// reward for a deed the script waited for.
pub fn tail(list: &[Ins], entries: &[ParamEntry], at: usize) -> Option<Tail> {
    let is_end = |i: &Ins| (i.0, i.1) == (1000, 4);
    if !ends_in_another_world(list.get(at)?) || entries.iter().any(|e| e.instruction == at as u32) {
        return None;
    }
    let from = list[..at].iter().rposition(is_end).map_or(0, |k| k + 1);
    if !list[from..at].iter().any(main_wait) {
        return None;
    }
    let mut lots = Vec::new();
    for (k, ins) in list.iter().enumerate().skip(at + 1) {
        match (ins.0, ins.1) {
            (1000, 4) | (1014, _) => break,
            // A wait of some seconds; "end if this parameter is that" (as a number, or as its whole word).
            (1001, 0) | (1000, 6 | 111) => {}
            (2003, 4 | 36) => lots.push(Word::of(list, entries, k, 0)?),
            _ => return None,
        }
    }
    if lots.is_empty() {
        return None;
    }
    // 2003[66] / [69] with kind 0 (an event flag) and state 1.
    let set_on = |k: usize| {
        let ins = &list[k];
        if ins.0 != 2003 || !matches!(ins.1, 66 | 69) {
            return None;
        }
        let word = |n| Word::of(list, entries, k, n).filter(|w| !w.param).map(|w| w.raw & 0xFF);
        (word(0) == Some(0) && word(2) == Some(1)).then(|| Word::of(list, entries, k, 1)).flatten()
    };
    Some(Tail { lots, flags: (from..at).filter_map(set_on).collect() })
}

/// The lots a started event gives behind the test at `at`, when that test guards a reward for a deed (pure).
pub fn award_after_wait(list: &[Ins], entries: &[ParamEntry], bytes: &[u8], at: usize) -> Option<Vec<u32>> {
    tail(list, entries, at)?.lots(entries, bytes)
}

/// Whether a guest's own script gives these lots (pure): each has an item flag of its own (`flag`: None, it has none), so a
/// second copy is refused on either game, and not one the game's own flag list carries (it would mark the other game's copy
/// taken).
pub fn each_given_once(lots: &[u32], flag: impl Fn(u32) -> Option<u32>, carried: impl Fn(u32) -> bool) -> bool {
    !lots.is_empty() && lots.iter().all(|l| flag(*l).is_some_and(|f| f != 0 && !carried(f)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Instructions as "bank index word word ... {byte<-source ...}", with the caller's 4-byte parameters.
    fn script(text: &str) -> (Vec<Ins>, Vec<ParamEntry>) {
        let (mut list, mut entries) = (Vec::new(), Vec::new());
        for (at, line) in text.lines().map(str::trim).filter(|l| !l.is_empty()).enumerate() {
            let mut words = Vec::new();
            for part in line.split(' ') {
                match part.split_once("<-") {
                    Some((target, source)) => entries.push(ParamEntry {
                        instruction: at as u32,
                        target: target.parse().unwrap(),
                        source: source.parse().unwrap(),
                        count: 4,
                    }),
                    None => words.push(part.parse::<u32>().expect("a number")),
                }
            }
            list.push((words[0], words[1], words[2..].to_vec()));
        }
        (list, entries)
    }

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn lots(text: &str, params: &[u32], at: usize) -> Option<Vec<u32>> {
        let (list, entries) = script(text);
        award_after_wait(&list, &entries, &bytes(params), at)
    }

    /// 90005300, a named enemy: X0 its dead flag, X4 the enemy, X8 the lot, X12 a wait, X16 a choice.
    const NAMED: &str = "1003 101 0 0 4<-0
        1000 5 3 0 0 4<-16
        2004 5 0 0 0<-4
        2004 37 0 0<-4
        1000 4 0
        2004 5 0 0 0<-4
        2004 39 0 0 0<-4
        2004 4 0 0 0<-4
        1000 4 0
        1014 0
        4 15 0 0 1 1065353216 4<-4
        1001 0 0 0<-12
        2003 66 0 0 1 4<-0
        1003 14 256
        1000 6 0 0 1 4<-16
        1000 6 0 0 0 4<-8
        2003 36 0 0<-8
        1000 4 0";
    const NAMED_PARAMS: [u32; 5] = [1_041_380_340, 1_041_380_340, 40_104, 0, 0];

    /// 90005860, a field boss: X0 and X4 its flags, X8 the boss, X16 the lot. Its first test is the host's second chance.
    const FIELD_BOSS: &str = "1000 5 1 0 0 4<-16
        2004 76 0 0 0<-0 4<-16
        1003 101 0 0 4<-0
        2004 5 0 0 0<-8
        2004 39 0 0 0<-8
        2004 4 0 0 0<-8
        1003 14 256
        1000 6 0 0 0 4<-16
        1001 0 1065353216
        2003 36 0 0<-16
        1000 4 0
        1014 0
        4 14 0 0 5 0 0 1065353216 4<-8
        1001 0 1073741824
        2010 2 0 5 888880000 0<-8
        4 0 0 0 1 1065353216 4<-8
        1000 10 6 0 3 4<-12
        1000 10 4 0 2 4<-12
        1000 10 2 0 1 4<-12
        2003 12 0 18 0<-8
        1000 103 1
        2003 12 0 17 0<-8
        1000 103 1
        2003 12 0 16 0<-8
        1000 103 1
        2003 12 0 15 0<-8
        1014 1
        2003 66 0 0 1 4<-0
        1000 10 1 0 0 4<-4
        2003 66 0 0 1 4<-4
        1003 14 256
        1000 6 0 0 0 4<-16
        1001 0 1084227584
        2003 36 0 0<-16
        1000 4 0
        1001 0 0 0<-20";
    const FIELD_PARAMS: [u32; 6] = [1_042_360_800, 0, 1_042_360_800, 0, 30_110, 0];

    #[test]
    fn the_named_enemys_reward_counts() {
        assert_eq!(lots(NAMED, &NAMED_PARAMS, 13), Some(vec![40_104]));
        // Any other index, or a test that ends the host's copy, is not it.
        assert_eq!(lots(NAMED, &NAMED_PARAMS, 12), None);
        assert_eq!(lots(&NAMED.replace("1003 14 256", "1003 14 0"), &NAMED_PARAMS, 13), None);
        assert_eq!(lots(&NAMED.replace("1003 14 256", "1003 14 257"), &NAMED_PARAMS, 13), None, "a restart");
        // The flag the script set for the death goes with it.
        let (list, entries) = script(NAMED);
        assert_eq!(tail(&list, &entries, 13).unwrap().flags(&entries, &bytes(&NAMED_PARAMS)), vec![1_041_380_340]);
    }

    #[test]
    fn the_field_boss_after_the_kill_counts_at_the_start_it_does_not() {
        assert_eq!(lots(FIELD_BOSS, &FIELD_PARAMS, 30), Some(vec![30_110]));
        assert_eq!(lots(FIELD_BOSS, &FIELD_PARAMS, 6), None);
        let (list, entries) = script(FIELD_BOSS);
        let tail = tail(&list, &entries, 30).unwrap();
        assert_eq!(tail.flags(&entries, &bytes(&FIELD_PARAMS)), vec![1_042_360_800], "a flag the caller left at 0 is none");
    }

    #[test]
    fn a_tail_with_a_flag_scene_or_message_is_the_hosts() {
        // 90005390 sets a networked flag behind the lot; 90005861 shows a message.
        let flag = NAMED.replace("2003 36 0 0<-8", "2003 36 0 0<-8\n2003 69 0 0 1 4<-0");
        assert_eq!(lots(&flag, &NAMED_PARAMS, 13), None);
        let message = FIELD_BOSS.replace("1001 0 1084227584\n", "2007 4 0 0<-20\n");
        assert_eq!(lots(&message, &FIELD_PARAMS, 30), None);
        let scene = NAMED.replace("1000 6 0 0 1 4<-16", "2002 3 100 0 10000");
        assert_eq!(lots(&scene, &NAMED_PARAMS, 13), None);
        // A jump could land behind the lots.
        let jump = NAMED.replace("1000 6 0 0 1 4<-16", "1000 105 2 0 1 4<-16");
        assert_eq!(lots(&jump, &NAMED_PARAMS, 13), None);
    }

    #[test]
    fn a_test_before_any_wait_is_the_hosts() {
        // 10003726 (Gostoc's gate) asks first; a reward behind such a question stays the host's too.
        assert_eq!(lots("1003 14 256\n3 2 0 10000 10000755\n2003 4 10100", &[], 0), None);
        assert_eq!(lots("1001 0 1065353216\n1003 14 256\n2003 4 10100", &[], 1), None, "a time is no deed");
        assert_eq!(lots("1 0 0 10\n1003 14 256\n2003 4 10100", &[], 1), None, "nor in a group");
        // A test in another group is no wait of the event; the group folded into the main one is.
        assert_eq!(lots("3 0 257 60100\n1003 14 256\n2003 4 10100", &[], 1), None);
        assert_eq!(lots("3 0 257 60100\n0 0 65792\n1003 14 256\n2003 4 10100", &[], 2), Some(vec![10_100]));
    }

    #[test]
    fn lots_come_from_the_parameters() {
        assert_eq!(lots(NAMED, &[1, 2, 40_170, 0, 0], 13), Some(vec![40_170]));
        assert_eq!(lots(NAMED, &[1, 2, 0, 0, 0], 13), None, "no lot given to this enemy");
        assert_eq!(lots(NAMED, &[1, 2, u32::MAX, 0, 0], 13), None);
        assert_eq!(lots(NAMED, &[1, 2], 13), None, "the parameters could not be read");
        // A parameter that overwrites half of the lot: not known.
        let (list, mut entries) = script(NAMED);
        entries.iter_mut().find(|e| e.instruction == 16).unwrap().count = 2;
        assert_eq!(award_after_wait(&list, &entries, &bytes(&NAMED_PARAMS), 13), None);
    }

    #[test]
    fn a_lot_without_a_flag_is_the_hosts() {
        let flag = |lot: u32| (lot != 20_240).then_some(lot + 400_000);
        let carried = |f: u32| f == 452_100;
        assert!(each_given_once(&[40_104], flag, carried));
        assert!(!each_given_once(&[40_104, 20_240], flag, carried), "nothing would stop a second copy");
        assert!(!each_given_once(&[52_100], flag, carried), "the game's own list would mark it taken for the other player");
        assert!(!each_given_once(&[], flag, carried));
        assert!(!each_given_once(&[1], |_| Some(0), carried));
    }
}
