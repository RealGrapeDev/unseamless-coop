//! A hit, a gesture or a spell counts for whoever makes it: the pure decisions behind the cdylib's `hand_waits.rs`
//! (docs/plans/2026-12-28/15-a-hit-or-gesture-counts-for-whoever-makes-it.md, PORT item 198, live switch `guest_hand_waits`).
//!
//! Static analysis of 2.7.2.0's event scripts (ids, instruction indexes and numbers only). A hidden wall, a seal, a statue that
//! wants a gesture: their scripts wait for "my world" (3[26]) together with something this game's own player does. The guest's
//! copy stands at the same wait and could see the guest's hit, but it reads "another world" and never gets on. Answered "my
//! world" there, it goes on by itself, and the game carries the host's copy over the same step (message 0x31), as it does for
//! doors and levers (`fog_rules::is_interaction`).
//!
//! What a script is comes from its own instruction list ([`read`]), once per event id. An instruction is named by its
//! index; [`Own`] holds the first 128 (the longest of these scripts has 26).

use crate::fog_rules::{Raw, WorldTest, labels, owner_only, world_test};
use crate::party_place::{Known, LOCAL_PLAYER, decides, known};

/// The entities a script names this game's own player by when it asks who hit something: 10000, 20000 (whoever the event is
/// about, at a hit test this game's player) and 40000.
const OWN_ATTACKERS: [u32; 3] = [LOCAL_PLAYER, 20000, 40000];

/// What the player does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// It hits a thing (3[23], 5[1]).
    Hit,
    /// A gesture, a spell, an item or somebody's grab leaves an effect on it (4[5]).
    Effect,
}

impl Kind {
    pub fn text(self) -> &'static str {
        match self {
            Kind::Hit => "hit",
            Kind::Effect => "effect",
        }
    }
}

/// The world tests of a script, by instruction index (the first 128).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Own(u128);

impl Own {
    fn add(&mut self, at: usize) {
        if at < 128 {
            self.0 |= 1 << at;
        }
    }

    pub fn has(self, at: usize) -> bool {
        at < 128 && self.0 >> at & 1 != 0
    }

    pub fn list(self) -> Vec<usize> {
        (0..128).filter(|at| self.has(*at)).collect()
    }
}

/// What a script does with the player's hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hand {
    /// Nothing of this kind: every world test keeps its answer.
    #[default]
    None,
    /// It waits for a deed any player can do: these world tests answer "my world" on a guest.
    Deed { kind: Kind, own: Own },
    /// It waits for this player's own loss (the last grab of 20010800) and takes a character out of the fight for good: these
    /// tests answer "another world" on the host while another player stands, and a guest keeps the game's answer (the same).
    Loss { own: Own },
}

/// What the guest's and the host's world tests need to know of one script.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Script {
    pub hand: Hand,
    /// Its tests that keep a character from being made invincible in the own world ([`beast_guard`]).
    pub beasts: Own,
}

/// Read a script (pure), from its instructions with its caller's parameters filled in (`fog_rules::filled`: whether a hidden
/// wall's script names a thing is the caller's word).
pub fn read(list: &[Raw]) -> Script {
    let mut beasts = Own::default();
    (0..list.len()).filter(|at| beast_guard(list, *at)).for_each(|at| beasts.add(at));
    Script { hand: classify(list), beasts }
}

/// Whether a thing, not a character: the entity numbers' thousands digit is 1 for the maps' assets and 0 for their characters.
/// Hits on a character are its AI's and its quest's.
fn thing(entity: Option<u32>) -> bool {
    entity.is_some_and(|e| e / 1000 % 10 == 1)
}

fn deed(i: &Known) -> Option<Kind> {
    let own = |k| i.word(k).is_some_and(|w| OWN_ATTACKERS.contains(&w));
    if (i.is(3, 23) || i.is(5, 1)) && own(2) && thing(i.word(1)) {
        Some(Kind::Hit)
    } else if i.is(4, 5) && matches!(i.word(1), Some(LOCAL_PLAYER | 20000)) && i.byte(12) == Some(1) {
        Some(Kind::Effect)
    } else {
        None
    }
}

/// A test of the event's own wait (condition group 0), or "wait for this group" (1000[0]).
fn waits(i: &Known) -> bool {
    i.group() == Some(0) || i.is(1000, 0)
}

/// The group a wait passes with (None: it waits for something else, or for a group that does not hold).
fn waited_group(i: &Known) -> Option<i8> {
    let (group, state) = match (i.is(0, 0), i.is(1000, 0)) {
        (true, _) => (i.byte(2)?, i.byte(1)?),
        (_, true) => (i.byte(1)?, i.byte(0)?),
        _ => return None,
    };
    (state == 1).then_some(group as i8)
}

/// The "my world" conditions (3[26]) that must hold together with a deed for the wait that ends `part` to pass, and the deed.
fn joined(part: &[Known]) -> (Vec<usize>, Option<Kind>) {
    let (mut tests, mut kind) = (Vec::new(), None);
    let Some(root) = part.last().and_then(waited_group) else { return (tests, kind) };
    for i in part {
        let (Some(what), Some(group)) = (deed(i), i.group()) else { continue };
        let groups = decides(part, group, |_| true);
        if group == 0 || !groups.contains(&root) {
            continue;
        }
        for (k, _) in part.iter().enumerate().filter(|(_, w)| w.own_world() && w.group().is_some_and(|g| g > 0 && groups.contains(&g))) {
            kind = Some(what);
            if !tests.contains(&k) {
                tests.push(k);
            }
        }
    }
    (tests, kind)
}

/// The last instruction an immediate world test covers (None: not such a test, or its label is not there).
fn covered_to(ins: &[Known], ids: &[(u32, u32)], at: usize) -> Option<usize> {
    let last = match world_test(*ids.get(at)?, ins[at].byte(0))? {
        WorldTest::Skip(n) => at + n as usize,
        WorldTest::Goto(l) => labels(ids).iter().find(|(k, n)| *k > at && *n == l)?.0,
        WorldTest::End => ids.len(),
    };
    Some(last.min(ids.len() - 1))
}

fn sets_flag(i: &Known) -> bool {
    i.is(2003, 66) || i.is(2003, 69)
}

/// What a script does with the player's hand (pure). Not a deed: a script that hands something to the world's owner ([`owner_only`]), sets the player's respawn point (2003[23]), or ends a guest's
/// copy before the wait, unless it waits for a hit and then only sets flags.
fn classify(list: &[Raw]) -> Hand {
    let ins = known(list, &[]);
    let ids: Vec<(u32, u32)> = list.iter().map(|i| (i.0, i.1)).collect();
    if ids.iter().any(|i| owner_only(*i) || *i == (2003, 23)) {
        return Hand::None;
    }
    let mut own = Own::default();
    let (mut first, mut kind) = (None, None);
    let mut from = 0;
    for at in 0..ins.len() {
        if !waits(&ins[at]) {
            continue;
        }
        let (tests, what) = joined(&ins[from..=at]);
        for k in &tests {
            own.add(from + k);
            first = first.or(Some(at));
        }
        kind = kind.or(what);
        from = at + 1;
    }
    let (Some(first), Some(kind)) = (first, kind) else { return Hand::None };
    let invincible = |on: u8| ins.iter().any(|i| i.is(2004, 15) && i.byte(4) == Some(on));
    if invincible(1) && !invincible(0) {
        return if kind == Kind::Effect { Hand::Loss { own } } else { Hand::None };
    }
    let conditions = own;
    for at in 0..ins.len() {
        let Some(last) = covered_to(&ins, &ids, at).filter(|_| ins[at].byte(1) == Some(1)) else { continue };
        let covered = at + 1..=last;
        if ids[at] == (1003, 14) {
            if at > first {
                continue;
            }
            // The guest's copy would never get to the wait.
            if kind != Kind::Hit || !ins[first + 1..].iter().all(|i| sets_flag(i) || (1000..2000).contains(&i.bank)) {
                return Hand::None;
            }
            own.add(at);
        } else if conditions.list().iter().any(|k| covered.contains(k)) || flags_only(&ins[at + 1..=last]) {
            // It jumps over the wait, or it only keeps a flag from being set: every game may set that one (doors do).
            own.add(at);
        }
    }
    Hand::Deed { kind, own }
}

fn flags_only(covered: &[Known]) -> bool {
    covered.iter().any(sets_flag) && covered.iter().all(|i| sets_flag(i) || i.bank == 1014)
}

/// The last flag the range of the world test at `at` sets, and to what (pure; `list` with the caller's parameters filled in,
/// `fog_rules::filled`): reads the flag so already, somebody has done it and the game's answer stands.
pub fn sets(list: &[Raw], at: usize) -> Option<(u32, bool)> {
    let ins = known(list, &[]);
    let ids: Vec<(u32, u32)> = list.iter().map(|i| (i.0, i.1)).collect();
    let last = covered_to(&ins, &ids, at)?;
    let set = ins.get(at + 1..=last)?.iter().rev().find(|i| sets_flag(i))?;
    Some((set.word(1).filter(|f| *f != 0)?, set.byte(8)? != 0))
}

/// Whether the world test at `at` is "in my own world, do not make this character invincible" (1003[12] for operand 0 over
/// nothing but 2004[15]) (pure): the beasts of the rise puzzles. A hit on an invincible body is not recorded, so a guest's hits
/// never count.
fn beast_guard(list: &[Raw], at: usize) -> bool {
    let ins = known(list, &[]);
    let ids: Vec<(u32, u32)> = list.iter().map(|i| (i.0, i.1)).collect();
    if ids.get(at) != Some(&(1003, 12)) || ins[at].byte(1) != Some(0) {
        return false;
    }
    let Some(last) = covered_to(&ins, &ids, at) else { return false };
    last > at && ins[at + 1..=last].iter().all(|i| i.is(2004, 15) && i.byte(4) == Some(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scripts that wait for a deed (instructions as "bank index word word ..."; one that only acts has no words).
    const DEEDS: [(u32, &str); 15] = [
        (90005525, "1003 101 256 14000612; 3 26 1; 3 23 1 14001612 20000; 0 0 65792; 2003 69 0 14000612 1; 2003 18; 1014 0; 2005 3"),
        (16002520, "1003 101 256 30170620; 3 26 1; 3 23 1 30171620 20000; 0 0 65792; 2003 69 0 30170620 1; 2003 18; 1014 0; 2005 3"),
        (16002620, "1003 101 256 16000624; 3 26 1; 3 23 255 16001624 20000; 3 3 511 16001624 10000; 0 0 16711937; 0 0 65792; 2003 69 0 16000624 1; 2003 18; 1014 0; 2005 3"),
        (35002820, "1003 101 0 35000820; 2003 18; 1000 4 0; 1014 0; 2003 18; 3 26 1; 3 0 257 35002800; 3 2 257 10000 35002820; 3 23 1 35001820 20000; 0 0 65792; 2003 18; 2003 66 0 35000820 1; 1000 4 0"),
        (1035420701, "2005 3; 1003 101 257 1035420701; 2005 3; 2006 4; 3 26 1; 3 23 1 1035421700 20000; 0 0 65792; 2003 69 0 1035420701 1; 2004 10; 2004 39; 2004 31; 2003 18; 1001 0; 2006 5; 2003 18; 2004 5; 1001 1; 2006 3; 1001 0; 1014 1; 2005 3; 1001 1; 2004 10; 2004 39; 2004 31; 1000 4 0"),
        (1043373732, "1003 13 256; 1003 2 256 1044342300; 3 23 254 1043371700 20000; 0 0 16646401; 3 26 1; 0 0 65792; 2003 66 0 1043379357 1; 1014 0; 1003 0 1 1043379357; 2006 3; 1001 0; 2005 3; 1001 0; 2004 5; 2004 39; 1000 4 0"),
        (1040532680, "1003 14 256; 3 26 1; 3 23 1 1040531651 20000; 0 0 65792; 2003 66 0 1040530680 1; 1000 4 0"),
        (90005638, "1003 101 0 2044460500; 2005 3; 2005 3; 1000 4 0; 1014 0; 2005 13; 2005 13; 2006 5; 2006 4; 2006 5; 2006 4; 3 26 1; 5 1 1 2044461500 20000; 0 0 65792; 2005 13; 2005 1; 2006 5; 2006 5; 2006 4; 2006 4; 2005 13; 1001 6; 2005 1; 2003 66 0 2044460500 1; 1001 0; 2007 1"),
        (90005639, "1003 101 0 2045410500; 2005 3; 2005 13; 2005 4; 1000 4 0; 1014 0; 2005 3; 2005 4; 2005 13; 2005 13; 3 26 1; 5 1 1 2045411500 20000; 0 0 65792; 2005 13; 2005 1; 1001 0; 2005 3; 2005 4; 2003 66 0 2045410500 1"),
        (21012576, "1003 101 0 21010576; 2003 18; 1000 4 0; 1014 0; 2003 18; 3 2 257 10000 21012576; 4 5 1 10000 102334 1; 3 26 1; 0 0 65792; 1001 0; 2003 69 0 21010576 1; 2003 18"),
        (11003723, "1003 1 2 11009556; 2005 3; 1000 4 0; 2005 3; 2003 69 0 11009468 1; 3 3 257 20000 11000716; 3 26 1; 4 5 1 20000 1673014 1; 1000 0 257; 2006 3; 2003 18; 2005 3; 2003 18; 2003 69 0 11009556 1; 2003 69 0 11009469 1; 2003 69 0 11009468 0; 1000 4 0"),
        (1034432580, "1003 101 256 1034430580; 2003 18; 3 26 1; 3 2 257 10000 1034432580; 4 5 1 10000 485 1; 0 0 65792; 2003 69 0 1034430580 1; 1014 0; 2003 18; 2009 0; 1000 4 0"),
        (1039482610, "1003 101 0 1039480610; 2005 3; 2006 5; 1000 4 0; 1014 0; 2006 5; 2006 4; 3 26 1; 3 2 257 10000 1039480610; 4 5 1 10000 485 1; 4 5 1 10000 486 1; 0 0 65792; 2003 69 0 1039480610 1; 2007 1; 2010 2; 2005 3; 2006 5; 1000 4 0"),
        (14000720, "1003 2 256 14009300; 3 26 1; 3 2 257 10000 14002080; 4 5 1 10000 14307 1; 0 0 65792; 2003 66 0 14009300 1; 1000 4 0"),
        (90005410, "1003 101 256 30032100; 3 26 1; 4 5 1 30031100 9500 1; 0 0 66047; 3 0 511 30032100; 0 0 16711936; 1003 12 257; 2003 69 0 30032100 1; 1014 0; 2004 71; 3 26 3; 4 5 3 20000 202 1; 0 0 197117; 3 0 253 30032100; 0 0 16580864; 1003 12 257; 2003 69 0 30032100 0; 1000 4 1"),
    ];
    /// Not one: hits on a character counted for its quest, a respawn point, a player's own note.
    const OTHERS: [(u32, &str); 4] = [
        (31003705, "1003 13 257; 1001 1; 3 23 2 31000800 10000; 3 0 2 3683; 3 26 2; 0 0 131328; 2003 69 0 31002713 1; 1000 4 0; 1014 1; 3 0 256 31002713; 2004 2; 1000 4 0"),
        (31003715, "1003 14 256; 1001 1; 3 23 3 31000850 10000; 3 0 3 3683; 3 26 3; 0 0 196864; 2003 69 0 31002722 1; 1000 4 0"),
        (14002080, "1003 14 256; 3 26 1; 3 2 257 10000 14002080; 4 5 1 10000 14307 1; 0 0 65792; 2003 23 16002080; 2000 5; 2003 66 0 16000540 1"),
        (1752, "2000 2; 1003 14 256; 1003 2 256 710710; 3 0 257 60110; 3 0 257 700550; 4 5 1 10000 9530 1; 3 26 1; 0 0 65792; 2003 66 0 710710 1"),
    ];
    const LOSS: &str = "3 26 1; 4 5 1 10000 19680 1; 0 0 65792; 2004 39; 2004 15 20010800 1; 2004 12";

    /// A script text with its instructions apart by ";".
    fn script(text: &str) -> Vec<Raw> {
        text.split(';')
            .map(|l| {
                let mut n = l.split_whitespace().map(|v| v.parse::<u32>().expect("a number"));
                (n.next().unwrap(), n.next().unwrap(), n.collect())
            })
            .collect()
    }

    fn of(id: u32) -> Vec<Raw> {
        script(DEEDS.iter().chain(&OTHERS).find(|s| s.0 == id).expect("in the lists").1)
    }

    fn own(list: &[Raw]) -> Option<(Kind, Vec<usize>)> {
        match classify(list) {
            Hand::Deed { kind, own } => Some((kind, own.list())),
            _ => None,
        }
    }

    #[test]
    fn the_deeds_are_found_with_their_world_tests() {
        let (hit, effect) = (Kind::Hit, Kind::Effect);
        let want: [(u32, Kind, &[usize]); 15] = [
            (90005525, hit, &[1]),
            (16002520, hit, &[1]),
            (16002620, hit, &[1]),
            (35002820, hit, &[5]),
            (1035420701, hit, &[4]),
            (1043373732, hit, &[0, 4]),
            (1040532680, hit, &[0, 1]),
            (90005638, hit, &[11]),
            (90005639, hit, &[10]),
            (21012576, effect, &[7]),
            (11003723, effect, &[6]),
            (1034432580, effect, &[2]),
            (1039482610, effect, &[7]),
            (14000720, effect, &[1]),
            (90005410, effect, &[6, 10, 15]),
        ];
        for ((id, text), (want_id, kind, at)) in DEEDS.iter().zip(want) {
            assert_eq!(*id, want_id);
            assert_eq!(own(&script(text)), Some((kind, at.to_vec())), "{id}");
        }
    }

    #[test]
    fn hits_on_a_character_and_personal_waits_are_not_one() {
        for (id, text) in OTHERS {
            assert_eq!(classify(&script(text)), Hand::None, "{id}");
        }
        // A wall's script on a character is that character's business.
        let mut wall = of(90005525);
        wall[2].2[1] = 14_000_612;
        assert_eq!(classify(&wall), Hand::None);
        // The hit of another character, or "has not the effect".
        let mut other = of(90005525);
        other[2].2[2] = 14_000_700;
        assert_eq!(classify(&other), Hand::None);
        let mut without = of(1034432580);
        without[4].2[3] = 0;
        assert_eq!(classify(&without), Hand::None);
        assert_eq!(classify(&[]), Hand::None);
    }

    #[test]
    fn a_wait_with_an_owner_step_is_not_one() {
        for step in [(2009, 8), (2003, 11), (2003, 12), (2002, 11), (2004, 28), (2003, 23)] {
            let mut list = of(90005525);
            list.push((step.0, step.1, vec![0]));
            assert_eq!(classify(&list), Hand::None, "{step:?}: a boss start by a hit, a warp, a respawn point");
        }
    }

    #[test]
    fn my_world_must_hold_together_with_the_deed() {
        // Beside the hit in an "any of" group it guards nothing, and in a wait of its own it is another question.
        assert_eq!(classify(&script("3 26 255; 3 23 255 14001612 20000; 0 0 16711936; 2003 69 0 5 1")), Hand::None);
        assert_eq!(classify(&script("3 26 1; 0 0 65792; 3 23 1 14001612 20000; 0 0 65792; 2003 69 0 5 1")), Hand::None);
        // "Another world" is no such test.
        assert_eq!(classify(&script("3 26 257; 3 23 1 14001612 20000; 0 0 65792; 2003 69 0 5 1")), Hand::None);
        // Waited for until it does not hold.
        assert_eq!(classify(&script("3 26 1; 3 23 1 14001612 20000; 0 0 65536; 2003 69 0 5 1")), Hand::None);
    }

    #[test]
    fn tests_after_the_wait_stay_true() {
        // A lot behind "skip if another world" is the host's; a flag alone every game may set.
        let lot = script("3 26 1; 3 23 1 14001612 20000; 0 0 65792; 1003 12 257; 2003 4 101; 1003 12 257; 2003 69 0 5 1; 1003 14 256; 2003 4 102");
        assert_eq!(own(&lot), Some((Kind::Hit, vec![0, 5])));
        // An end before the wait: only for a hit that then sets flags and nothing else.
        let ended = |after: &str| classify(&script(&format!("1003 14 256; 3 26 1; 3 23 1 1040531651 20000; 0 0 65792; {after}")));
        assert!(matches!(ended("2003 66 0 5 1; 1000 4 0"), Hand::Deed { .. }));
        assert_eq!(ended("2003 66 0 5 1; 2003 4 101"), Hand::None);
    }

    /// What a jump over the wait keeps from being set: with the flag as wanted, the deed is done and the game's answer stands
    /// (a guest that comes later sees 1043373732's bush gone).
    #[test]
    fn a_deed_already_done_is_not_waited_for() {
        assert_eq!(sets(&of(1043373732), 0), Some((1_043_379_357, true)));
        assert_eq!(sets(&of(1040532680), 0), Some((1_040_530_680, true)));
        let pillar = of(90005410);
        assert_eq!((sets(&pillar, 6), sets(&pillar, 15)), (Some((30_032_100, true)), Some((30_032_100, false))));
        assert_eq!((sets(&pillar, 10), sets(&pillar, 99)), (None, None), "no immediate world test");
    }

    /// 20012821: the last grab ends the fight for the grabbed player and makes the boss untouchable until the world starts over.
    #[test]
    fn a_loss_is_not_a_deed() {
        assert!(matches!(classify(&script(LOSS)), Hand::Loss { own } if own.list() == [0]));
        // Invincible for a while only: a scene, not a loss.
        assert!(matches!(classify(&script(&format!("{LOSS}; 1001 0 2; 2004 15 20010800 0"))), Hand::Deed { .. }));
    }

    #[test]
    fn the_beasts_can_be_hit() {
        // 1034432613 at 3, 1035472207 (two of them).
        let one = script("1003 2 256 1033400610; 2004 5; 2004 39; 1003 12 1; 2004 15 1033400610 1; 3 0 257 1034432616; 0 0 65792; 2004 5");
        assert!(beast_guard(&one, 3) && !beast_guard(&one, 0) && !beast_guard(&one, 99));
        let two = script("2004 5; 1003 12 2; 2004 15 1035470202 1; 2004 15 1035470220 1; 3 0 257 1035472211");
        assert_eq!(read(&two).beasts.list(), vec![1]);
        assert_eq!(read(&of(90005525)).beasts, Own::default());
        // Something else in its range, "another world", or invincible off: the game's answer.
        assert!(!beast_guard(&script("1003 12 2; 2004 15 1 1; 2003 11 1"), 0));
        assert!(!beast_guard(&script("1003 12 257; 2004 15 1 1"), 0));
        assert!(!beast_guard(&script("1003 12 1; 2004 15 1 0"), 0));
        assert!(!beast_guard(&script("1003 12 0; 2004 15 1 1"), 0));
    }
}
