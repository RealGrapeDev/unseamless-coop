//! Where a world script asks "where is the player", any party member counts: the pure decisions behind the cdylib's
//! `party_view.rs` (docs/plans/2026-12-28/04-any-party-member-counts-where-a-script-asks-where-the-player-is.md, PORT item
//! 189, live switches `party_place` and `guest_own_type`).
//!
//! Static analysis of 2.7.2.0 and of its event scripts (ids, instruction indexes and numbers only). Entity 10000 is each
//! game's own main player. The game shares a passed wait itself (message 0x31: the other game's copy of the event at the same
//! step passes too), so most scripts already count everybody. Three kinds do not: a script that ends or waits "if this is not
//! my world" (1003[14], 3[26]) or that asks for the own type 0 alone, because its copy on a guest never gets through; and a
//! wait for "the player is outside", which passes when one player is, while another still stands inside.
//!
//! A script's class comes from its own instruction list, once per event id. Words a caller's parameter overwrites are not
//! read: 90005600 carries a 10000 there that never reaches the game.

use crate::boss_start::{CopySeen, HostState, HostWait};
use crate::fog_rules::ParamEntry;

/// One instruction: (bank, index, its argument words).
pub type Ins = crate::temp_flags::Ins;

/// The entity id every script uses for its own game's player.
pub const LOCAL_PLAYER: u32 = 10000;

/// Who a place test of entity 10000 in an event is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    /// A boss start (it shows a boss bar and waits for the player inside): any member starts it, once the host is ready.
    Boss,
    /// Runs in the host's world only and acts on the world: any member counts.
    Party,
    /// Asks for the own type 0 alone: any member counts, once the host is ready for what follows.
    PartyReady,
    /// Runs on every game and waits for "outside": outside means everybody.
    PartyOut,
    /// Acts on the player that walks in: that player only.
    Personal,
    /// The game shares it itself (or nothing in it asks for the player's place).
    Game,
}

impl Class {
    pub fn text(self) -> &'static str {
        match self {
            Class::Boss => "boss",
            Class::Party => "party",
            Class::PartyReady => "party (host ready)",
            Class::PartyOut => "party-out",
            Class::Personal => "personal",
            Class::Game => "game",
        }
    }
}

/// How a guest answers a script's questions about its own character type (decision 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OwnType {
    /// The script counts the host and a phantom alike: the game's own answer.
    Own,
    /// A lever or door for the world's owner only: a guest that stands at it is one.
    Owner,
    /// The visitor's own half of something (a boss fog, the "in the fight" flag): it asks for a co-op phantom and for no other
    /// type, so a guest is one (docs/plans/2026-12-28/12, live switch `guest_fog_follow`).
    Helper,
    /// Everything else: no phantom is seen (`no_coop_phantoms`).
    Hidden,
}

/// What one event script is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Script {
    pub class: Class,
    pub own_type: OwnType,
}

impl Script {
    /// A list that could not be read: the game's answers (the type rule stays as it was).
    pub const UNREAD: Script = Script { class: Class::Game, own_type: OwnType::Hidden };
}

/// An instruction with the bytes a parameter overwrites left out.
pub(crate) struct Known<'a> {
    pub(crate) bank: u32,
    index: u32,
    words: &'a [u32],
    at: u32,
    params: &'a [ParamEntry],
}

impl Known<'_> {
    fn overwritten(&self, from: u64, len: u64) -> bool {
        self.params.iter().any(|p| p.instruction == self.at && p.target < from + len && from < p.target + u64::from(p.count))
    }

    pub(crate) fn word(&self, k: usize) -> Option<u32> {
        let w = *self.words.get(k)?;
        (!self.overwritten(k as u64 * 4, 4)).then_some(w)
    }

    pub(crate) fn byte(&self, at: usize) -> Option<u8> {
        let w = *self.words.get(at / 4)?;
        (!self.overwritten(at as u64, 1)).then_some((w >> (at % 4 * 8)) as u8)
    }

    pub(crate) fn is(&self, bank: u32, index: u32) -> bool {
        (self.bank, self.index) == (bank, index)
    }

    fn names_player(&self) -> bool {
        (0..self.words.len()).any(|k| self.word(k) == Some(LOCAL_PLAYER))
    }

    /// The condition group a test of banks 0 to 11 belongs to (0 the event's own wait; negative: any of its tests is enough).
    pub(crate) fn group(&self) -> Option<i8> {
        (self.bank < 1000).then(|| self.byte(0)).flatten().map(|b| b as i8)
    }

    /// A place test of the player (3[2] a region, 3[3] a distance, 1003[200-202] a region now): whether it asks for "inside".
    pub(crate) fn place(&self) -> Option<bool> {
        let player = match (self.bank, self.index) {
            (3, 2) | (1003, 200..=202) => self.word(1) == Some(LOCAL_PLAYER),
            (3, 3) => self.word(1) == Some(LOCAL_PLAYER) || self.word(2) == Some(LOCAL_PLAYER),
            _ => false,
        };
        if player { self.byte(1).map(|side| side != 0) } else { None }
    }

    /// "Is this my world" as a wait (3[26] with 0).
    pub(crate) fn own_world(&self) -> bool {
        self.is(3, 26) && self.byte(1) == Some(0)
    }

    /// The character type a 4[3] asks the player for.
    fn own_type(&self) -> Option<u8> {
        if self.is(4, 3) && self.word(1) == Some(LOCAL_PLAYER) { self.byte(8) } else { None }
    }

    /// A test of the player's own state: an effect, HP, a ride, a kind of invasion, an item, an action button. Anywhere in the
    /// script: what the walker must hold or be cannot be asked of a copy here.
    fn own_state(&self) -> bool {
        match (self.bank, self.index) {
            (4, 2 | 5 | 10 | 14 | 31 | 32) | (1004, _) => self.word(1) == Some(LOCAL_PLAYER),
            (3, 4 | 16 | 24) => true,
            _ => false,
        }
    }

    /// An effect on the player: a cutscene or camera, a warp, an item, a message, a tutorial, or anything that names it.
    fn on_player(&self) -> bool {
        match (self.bank, self.index) {
            (2002 | 2008, _) | (2003, 4 | 14 | 23 | 24 | 36 | 43) | (2007, 1 | 4 | 14 | 15) | (2012, 8) => true,
            (2001..=2012, _) => self.names_player(),
            _ => false,
        }
    }
}

/// The groups a test of group `from` decides, itself included, through the script's 0[0] steps ("group A holds if group B
/// does"), as far as `through` lets a group pass.
pub(crate) fn decides(ins: &[Known], from: i8, through: impl Fn(i8) -> bool) -> Vec<i8> {
    let mut groups = vec![from];
    let mut k = 0;
    while k < groups.len() {
        let of = groups[k];
        for i in ins.iter().filter(|i| i.is(0, 0) && i.byte(2).map(|b| b as i8) == Some(of) && i.byte(1) == Some(1)) {
            if let Some(into) = i.group()
                && !groups.contains(&into)
                && through(into)
            {
                groups.push(into);
            }
        }
        k += 1;
    }
    groups
}

/// A raw instruction list with the entries of its parameter table.
pub(crate) fn known<'a>(list: &'a [Ins], params: &'a [ParamEntry]) -> Vec<Known<'a>> {
    list.iter().enumerate().map(|(at, (bank, index, words))| Known { bank: *bank, index: *index, words, at: at as u32, params }).collect()
}

/// What an event script is (pure), from its raw instruction list and the entries of its parameter table.
pub fn classify(list: &[Ins], params: &[ParamEntry]) -> Script {
    let ins = known(list, params);
    Script { class: class_of(&ins), own_type: own_type_of(&ins) }
}

fn class_of(ins: &[Known]) -> Class {
    let has = |bank, index| ins.iter().any(|i| i.is(bank, index));
    let places: Vec<(bool, Option<i8>)> = ins.iter().filter_map(|i| i.place().map(|inside| (inside, i.group()))).collect();
    if places.is_empty() {
        return Class::Game;
    }
    // 2000[2] with 0: the event is kept out of the game's sharing (a field boss's bar, shown to who is near).
    let unshared = ins.iter().any(|i| i.is(2000, 2) && i.byte(0) == Some(0));
    // "End when the player is in there" (Maliketh's second phase: falling into the pit) waits for nobody.
    let ends = |group: Option<i8>| {
        group.is_some_and(|g| {
            let groups = decides(ins, g, |_| true);
            ins.iter().any(|i| i.is(1000, 2) && i.byte(2).is_some_and(|b| groups.contains(&(b as i8))))
        })
    };
    if !unshared && has(2003, 11) && places.iter().any(|(inside, group)| *inside && !ends(*group)) {
        return Class::Boss;
    }
    // "An invader with that effect": a group that asks for type 2 is never about a player of ours.
    let invader = |group: Option<i8>| group.is_some_and(|g| g > 0 && ins.iter().any(|i| i.own_type() == Some(2) && i.group() == Some(g)));
    if has(2009, 6) || has(2009, 8) || ins.iter().any(|i| i.on_player() || (i.own_state() && !invader(i.group()))) {
        return Class::Personal;
    }
    // Its copy on a guest ends at once, or never gets through the wait the place is in.
    let ended = ins.iter().any(|i| i.is(1003, 14) && i.byte(1) == Some(1));
    let held = places.iter().filter_map(|(_, group)| *group).any(|group| {
        let all_of = decides(ins, group, |_| true);
        ins.iter().any(|i| i.own_world() && i.group().is_some_and(|g| g >= 0 && all_of.contains(&g)))
    });
    if ended || held {
        return Class::Party;
    }
    let types = own_types(ins);
    if types.contains(&0) && !types.contains(&1) {
        return Class::PartyReady;
    }
    if !unshared && places.iter().any(|(inside, _)| !*inside) { Class::PartyOut } else { Class::Game }
}

fn own_types(ins: &[Known]) -> Vec<u8> {
    ins.iter().filter_map(Known::own_type).collect()
}

fn own_type_of(ins: &[Known]) -> OwnType {
    let types = own_types(ins);
    let (host, phantom) = (types.contains(&0), types.contains(&1));
    // "The world's owner or a phantom", said with the world instead of type 0.
    let owner_or_phantom = ins.iter().any(|i| {
        i.own_type() == Some(1) && i.group().is_some_and(|g| g < 0 && ins.iter().any(|w| w.own_world() && w.group() == Some(g)))
    });
    if (host && phantom) || owner_or_phantom {
        OwnType::Own
    } else if host && ins.iter().any(|i| i.is(3, 24)) {
        OwnType::Owner
    } else if phantom && types.iter().all(|t| *t == 1) {
        OwnType::Helper
    } else {
        OwnType::Hidden
    }
}

/// One place test of the player, as the game's own answer left it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceTest {
    /// 0 the plain test (the verdict is the answer now); 1-3 the edge modes.
    pub mode: u8,
    /// It asks for "inside" (else "outside").
    pub inside: bool,
    /// The count compared with (1.0 for "one character").
    pub target: f32,
    /// The count is a ratio of a group.
    pub ratio: bool,
    /// The game's answer.
    pub vanilla: bool,
}

impl PlaceTest {
    /// The one shape the scripts ask about the player: now, one character, no ratio.
    pub fn plain(&self) -> bool {
        self.mode == 0 && self.target == 1.0 && !self.ratio
    }

    /// Whether a member's body inside could change the answer: "inside" said no, or "outside" said yes.
    pub fn open(&self) -> bool {
        self.plain() && self.inside != self.vanilla
    }
}

/// Whether a class counts the other members for this side of a place test on this game (pure). A boss start only ever
/// starts; a guest answers for others only where its own copy of the script runs on.
pub fn counts(class: Class, host: bool, inside: bool) -> bool {
    match class {
        Class::Boss => host && inside,
        Class::Party | Class::PartyReady => host,
        Class::PartyOut => !inside,
        Class::Personal | Class::Game => false,
    }
}

/// What the other members' copies say about one place test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The game's answer already counts everybody, or no other member lives here.
    NotOurs,
    /// Every living copy is outside.
    NoCopyInside,
    /// No living copy is known inside, and this one (index in the list) could not be read: the game's answer stands.
    CopyUnreadable(usize),
    /// This living copy (index in the list) is inside: "inside" becomes yes, "outside" no.
    CopyInside(usize),
}

/// Look at the copies for one test (pure). A living copy inside wins over an unreadable one; dead copies never count.
pub fn ask(test: PlaceTest, copies: &[CopySeen]) -> Ask {
    if !test.open() || !copies.iter().any(|c| c.alive) {
        return Ask::NotOurs;
    }
    let find = |inside: Option<bool>| copies.iter().position(|c| c.alive && c.inside == inside);
    match (find(Some(true)), find(None)) {
        (Some(i), _) => Ask::CopyInside(i),
        (None, Some(i)) => Ask::CopyUnreadable(i),
        (None, None) => Ask::NoCopyInside,
    }
}

/// Whether the host may be answered for now (pure). "Somebody is still inside" always holds: it starts nothing. A gate or an
/// ambush needs the host loaded and no join open (the join's world reset would undo it); a dead or watching host does not
/// block it. What follows an own-type script moves the host too, and so does a boss start with its intro still to come
/// (`scene`): those wait until it is ready. A later encounter moves nobody: a dead or watching host does not block it either.
pub fn may_answer(class: Class, inside: bool, scene: bool, host: HostState) -> Result<(), HostWait> {
    match class {
        _ if !inside => Ok(()),
        Class::PartyReady => host.ready(),
        Class::Boss if scene => host.ready(),
        Class::Boss => host.quiet(),
        _ => host.in_world(),
    }
}

/// Whether a copy has a place in this game's world (pure): not when it stands in a dungeon or castle map this game has not
/// loaded. Such a map's ground is not there, and nothing says where its characters are put beside the loaded maps. An open
/// world block, an unknown one, or an unread list: the copy's own position counts.
pub fn has_place(block: Option<u32>, loaded: &[u32]) -> bool {
    match block {
        Some(b) if matches!(b >> 24, 10..=49) && !loaded.is_empty() => loaded.iter().any(|l| l >> 16 == b >> 16),
        _ => true,
    }
}

/// The game's own distance test (`0x1405F1060`): the three axes, "at most the radius".
pub fn within(a: [f32; 3], b: [f32; 3], radius: f32) -> bool {
    let sum: f32 = (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum();
    sum <= radius * radius
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Instructions as "bank index word word ..." (word 0 of a test holds its group, side and flags as the script does).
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

    fn param(instruction: u32, target: u64) -> ParamEntry {
        ParamEntry { instruction, target, source: 0, count: 4 }
    }

    fn class(text: &str) -> Class {
        classify(&script(text), &[]).class
    }

    /// 10003726: end if this is not my world; the player in 10000755, five flags; the networked 10009500.
    const GATE: &str = "1003 14 256
        3 2 257 10000 10000755 1065353216
        3 0 257 3260
        3 0 1 3261
        3 0 257 10002731
        3 0 1 10009354
        3 0 1 10009355
        0 0 65792
        2003 69 0 10009500 1";

    const IN: CopySeen = CopySeen { alive: true, inside: Some(true) };
    const OUT: CopySeen = CopySeen { alive: true, inside: Some(false) };
    const DEAD_IN: CopySeen = CopySeen { alive: false, inside: Some(true) };
    const UNREAD: CopySeen = CopySeen { alive: true, inside: None };

    fn test(inside: bool, vanilla: bool) -> PlaceTest {
        PlaceTest { mode: 0, inside, target: 1.0, ratio: false, vanilla }
    }

    const READY: HostState = HostState { loaded: Some(true), joining: Some(false), cutscene_quiet: Some(true), alive: Some(true), held: Some(false) };

    #[test]
    fn gostocs_gate_is_a_party_event() {
        assert_eq!(classify(&script(GATE), &[]), Script { class: Class::Party, own_type: OwnType::Hidden });
        // "End if this IS my world" guards nothing for the host.
        assert_eq!(class(&GATE.replace("1003 14 256", "1003 14 0")), Class::Game);
        // Without the guard its copy on a guest runs too: the game shares the wait.
        assert_eq!(class(&GATE.replace("1003 14 256", "1003 2 256 10000500")), Class::Game);
        // No place of the player asked: nothing to answer.
        assert_eq!(class(&GATE.replace(" 10000 10000755", " 10000281 10000755")), Class::Game);
    }

    /// 90005600: a grace's figure goes while its owner stands near. Its bonfire line (2009[3]) carries 10000 where the
    /// caller's parameter goes; "my world" sits in the group of the distance test.
    #[test]
    fn a_default_word_a_parameter_overwrites_is_not_an_effect() {
        let grace = script(
            "2009 3 10000 0 0 0 0 0
            1000 10 1 0 0
            2004 39 0 0
            1003 101 256 0
            3 26 1
            3 3 257 10000 0 1084227584 1065353216
            3 0 257 0
            0 0 65792
            2004 39 0 0",
        );
        let params = [param(0, 0), param(0, 4), param(0, 20), param(5, 8), param(6, 4)];
        assert_eq!(classify(&grace, &params).class, Class::Party);
        assert_eq!(classify(&grace, &[]).class, Class::Personal, "a 10000 that is really there");
        // An overwritten entity in the place test itself: not known to be the player.
        assert_eq!(classify(&grace, &[param(0, 0), param(5, 4)]).class, Class::Game);
    }

    #[test]
    fn scenes_warps_items_and_own_effects_are_personal() {
        let with = |line: &str| class(&format!("{GATE}\n{line}"));
        for line in [
            "2002 11 10000050 0 10002712 10000000 10000 0 0",
            "2008 4 0",
            "2003 4 101600",
            "2003 14 10 0 0 0",
            "2003 36 0 0 0",
            "2003 43 0 0 0",
            "2007 1 4000 65537 0 1077936128",
            "2007 14 0",
            "2012 8 0",
            "2004 8 10000 514",
            "2003 18 10000 60451 0 1065353216",
        ] {
            assert_eq!(with(line), Class::Personal, "{line}");
        }
        // The walker's own state, an item, an action button, a fog.
        for line in ["4 5 1 10000 9640 0", "4 14 1 10000 5 0", "1004 5 0 10000 1", "3 16 1 17030000 1", "3 24 1 8301 0", "2009 6 0", "2009 8 0"] {
            assert_eq!(with(line), Class::Personal, "{line}");
        }
        // Another character's effect or state is not the player's.
        assert_eq!(with("2004 8 10000650 514"), Class::Party);
        assert_eq!(with("4 5 1 10000650 9640 0"), Class::Party);
        // "An invader with effect 3710" (the common wake-up's first lines) says nothing about a member.
        assert_eq!(with("4 3 9 10000 2 1065353216\n4 5 9 10000 3710 1"), Class::Party);
        // 2004[49] (a character's patrol route) acts on the character it names.
        assert_eq!(with("2004 49 18000400 18003420"), Class::Party);
    }

    /// 16002620: "my world" and the place in different groups, the place's folded into the other one.
    #[test]
    fn my_world_guards_the_group_the_place_flows_into() {
        let nested = "3 26 1
            3 23 255 16000620 20000 0
            3 3 511 16000620 10000 1065353216 1065353216
            0 0 16711937
            0 0 65792
            2003 69 0 16000625 1";
        assert_eq!(class(nested), Class::Party);
        // Beside the place in an "any of" group, it guards nothing: the guest's place passes its copy.
        assert_eq!(class("3 26 255\n3 2 511 10000 1 1065353216\n0 0 65792\n2003 69 0 5 1"), Class::Game);
        // "Another world" is no guard on a guest.
        assert_eq!(class(&nested.replace("3 26 1", "3 26 257")), Class::Game);
    }

    #[test]
    fn outside_waits_that_run_everywhere_are_party_out() {
        let out = "3 2 255 10000 12012257 1065353216\n0 0 16711937\n0 0 65792\n2003 69 0 12012257 1";
        assert_eq!(class(out), Class::PartyOut);
        assert_eq!(class(&format!("2000 2 0\n{out}")), Class::Game, "kept out of the game's sharing: each game's own");
        assert_eq!(class(&format!("2000 2 1\n{out}")), Class::PartyOut);
        assert_eq!(class(&out.replace("3 2 255", "3 2 511")), Class::Game, "an inside wait is shared by the game");
    }

    /// The first instructions that matter of 31102810 (its boss's AI is switched on elsewhere: no 2004[1]), of Margit's
    /// 10002860 (a distance start) and of the cave's 31032810.
    #[test]
    fn the_three_bosses_without_ai_on_are_boss_starts() {
        assert_eq!(class("3 2 257 10000 31102805 1065353216\n3 26 1\n0 0 65792\n2003 69 0 31100801 1\n2003 11 1 31100800 0 903970311"), Class::Boss);
        let margit = "3 26 1\n3 3 257 10000850 10000 1103626240 1065353216\n0 0 66047\n0 0 655616\n2009 8 0\n2002 11 10000010 0 10002852 10000000 10000 0 0\n2004 1 10000850 1\n2003 11 1 10000850 0 902130000";
        assert_eq!(class(margit), Class::Boss);
        assert_eq!(class("3 26 1\n3 2 257 10000 31032800 1065353216\n0 0 65792\n2004 1 31030800 1\n2003 11 1 31030800 0 1"), Class::Boss);
        // A bar with no place of the player is not a start a body triggers, and a place with no bar no boss.
        assert_eq!(class("2004 1 1 1\n2003 11 1 1 0 1"), Class::Game);
        assert_eq!(class(&margit.replace("2003 11 1 10000850 0 902130000", "2009 8 0")), Class::Personal);
        // 2049430830: a field boss's bar for who is near it, kept out of the game's sharing.
        assert_eq!(class("2000 2 0\n3 3 257 10000 5 1120403456 1065353216\n0 0 65792\n2003 11 1 0 0 0"), Class::Game);
        // 13002811 (Maliketh's second phase, with a bar of its own): "end when the player is dead or in the pit below" is no
        // start. A guest falling there must not end it on the host.
        let phase = "4 14 241 10000 5 0 0 1065353216\n3 2 497 10000 13002815 1065353216\n1000 2 15794432\n2002 3 13000040 0 10000\n2003 11 1 13000800 0 902110001";
        assert_eq!(class(phase), Class::Personal);
    }

    /// 90005882: the player OUTSIDE 12 m, a warp-in effect on the player, the bar at the end.
    #[test]
    fn evergaols_90005882_stay_the_games() {
        let evergaol = "1003 14 256\n2004 8 10000 190\n2004 8 10000 514\n3 3 255 10000 0 1094713344 1065353216\n0 0 16711936\n2004 1 0 1\n2003 11 1 0 0 0";
        let class = class(evergaol);
        assert_eq!(class, Class::Personal);
        assert!(!counts(class, true, false) && !counts(class, true, true));
    }

    #[test]
    fn a_copy_inside_opens_and_keeps_open() {
        assert_eq!(ask(test(true, false), &[OUT, IN]), Ask::CopyInside(1), "a member at the gate");
        assert_eq!(ask(test(false, true), &[IN]), Ask::CopyInside(0), "one still inside: not everybody is out");
        assert_eq!(ask(test(true, false), &[OUT]), Ask::NoCopyInside);
        // The game's own answer counts somebody inside already.
        assert_eq!(ask(test(true, true), &[IN]), Ask::NotOurs);
        assert_eq!(ask(test(false, false), &[IN]), Ask::NotOurs);
        // Dead copies never count; an unreadable one keeps the game's answer unless another is inside.
        assert_eq!(ask(test(true, false), &[DEAD_IN]), Ask::NotOurs);
        assert_eq!(ask(test(true, false), &[DEAD_IN, OUT]), Ask::NoCopyInside);
        assert_eq!(ask(test(true, false), &[OUT, UNREAD]), Ask::CopyUnreadable(1));
        assert_eq!(ask(test(true, false), &[UNREAD, IN]), Ask::CopyInside(1));
        assert_eq!(ask(test(true, false), &[]), Ask::NotOurs);
        // Only the shape the scripts ask.
        for t in [
            PlaceTest { mode: 1, ..test(true, false) },
            PlaceTest { target: 2.0, ..test(true, false) },
            PlaceTest { ratio: true, ..test(true, false) },
        ] {
            assert_eq!(ask(t, &[IN]), Ask::NotOurs, "{t:?}");
        }
    }

    #[test]
    fn outside_means_everybody() {
        // The host counts its guests both ways where only its own copy of the script runs; a guest never does there.
        for class in [Class::Party, Class::PartyReady] {
            assert!(counts(class, true, true) && counts(class, true, false));
            assert!(!counts(class, false, true) && !counts(class, false, false));
        }
        // A script that runs everywhere: every game holds "outside" for the others, "inside" is the game's.
        for host in [true, false] {
            assert!(counts(Class::PartyOut, host, false) && !counts(Class::PartyOut, host, true));
            assert!(!counts(Class::Game, host, true) && !counts(Class::Personal, host, false));
        }
        assert!(counts(Class::Boss, true, true) && !counts(Class::Boss, true, false) && !counts(Class::Boss, false, true));
    }

    #[test]
    fn a_dead_host_does_not_block_a_gate() {
        let dead = HostState { alive: Some(false), held: Some(true), cutscene_quiet: Some(false), ..READY };
        assert_eq!(may_answer(Class::Party, true, false, dead), Ok(()));
        assert_eq!(may_answer(Class::Boss, true, true, dead), Err(HostWait::Cutscene));
        assert_eq!(may_answer(Class::Boss, true, true, HostState { cutscene_quiet: Some(true), ..dead }), Err(HostWait::Dead));
        // A join's world reset would undo what a member starts now; "somebody is inside" holds through it.
        let joining = HostState { joining: Some(true), ..READY };
        assert_eq!(may_answer(Class::Party, true, false, joining), Err(HostWait::Joining));
        assert_eq!(may_answer(Class::Party, false, false, joining), Ok(()));
        assert_eq!(may_answer(Class::Party, true, false, HostState { loaded: None, ..READY }), Err(HostWait::Loading));
    }

    /// The host died on the way and is held because the guest lives: only a scene that would move the host waits for it.
    #[test]
    fn a_held_host_does_not_block_a_later_encounter() {
        let held = HostState { alive: Some(false), held: Some(true), ..READY };
        assert_eq!(may_answer(Class::Boss, true, false, held), Ok(()));
        assert_eq!(may_answer(Class::Boss, true, true, held), Err(HostWait::Dead));
        for (host, why) in [
            (HostState { loaded: Some(false), ..held }, HostWait::Loading),
            (HostState { joining: None, ..held }, HostWait::Joining),
            (HostState { cutscene_quiet: Some(false), ..held }, HostWait::Cutscene),
        ] {
            assert_eq!(may_answer(Class::Boss, true, false, host), Err(why));
        }
    }

    /// 10003734: the dark room's trap, whose follow-up scene moves every player.
    #[test]
    fn type_0_only_waits_for_a_ready_host() {
        let trap = "3 0 257 10009397\n3 2 257 10000 10002710 1065353216\n4 3 1 10000 0 1065353216\n0 0 65792\n2003 69 0 10009374 1";
        assert_eq!(classify(&script(trap), &[]), Script { class: Class::PartyReady, own_type: OwnType::Hidden });
        assert_eq!(may_answer(Class::PartyReady, true, false, HostState { held: Some(true), ..READY }), Err(HostWait::Held));
        assert_eq!(may_answer(Class::PartyReady, true, false, READY), Ok(()));
        // Asked for a phantom too (an enemy's wake-up): the game shares it, and a guest wakes it as itself.
        let wake = "4 3 255 10000 0 1065353216\n4 3 255 10000 17 1065353216\n4 3 255 10000 1 1065353216\n3 2 257 10000 5 1065353216\n0 0 16711937\n0 0 65792\n2004 1 5 1";
        assert_eq!(classify(&script(wake), &[]), Script { class: Class::Game, own_type: OwnType::Own });
    }

    #[test]
    fn the_own_type_is_hidden_unless_the_script_counts_both() {
        let own = |text: &str| classify(&script(text), &[]).own_type;
        // A script that never asks keeps nothing.
        assert_eq!(own(GATE), OwnType::Hidden);
        // 90005502: a lever that asks for the owner (or type 8).
        assert_eq!(own("4 3 241 10000 0 1065353216\n4 3 241 10000 8 1065353216\n3 24 254 8301 0"), OwnType::Owner);
        // 1040372200: "my world, or a phantom" in one group.
        assert_eq!(own("3 2 257 10000 5 1065353216\n3 26 255\n4 3 255 10000 1 1065353216\n0 0 16711937"), OwnType::Own);
        assert_eq!(own("3 26 1\n4 3 1 10000 1 1065353216\n4 3 2 10000 17 1065353216"), OwnType::Hidden, "both at once is something else");
        // A type asked of another character says nothing about this one.
        assert_eq!(own("4 3 255 10001 0 1065353216\n4 3 255 10001 1 1065353216"), OwnType::Hidden);
    }

    /// The visitor's fogs 9005801, 12032840, 22002830, 31002831 and 2051452841, and 12032896 and 13002846, which set the visitor's
    /// "in the fight" flag.
    #[test]
    fn type_1_alone_is_the_visitors_half() {
        let own = |text: &str| classify(&script(text), &[]).own_type;
        assert_eq!(own("3 0 1 10000800\n3 0 257 10002805\n4 3 1 10000 1 1065353216\n3 24 1 1 10001800\n0 0 65792"), OwnType::Helper);
        assert_eq!(own("4 3 1 10000 1 1065353216\n0 0 65792\n2003 66 0 13002836 1"), OwnType::Helper);
        // 1037542220: "my world, or a phantom" stays the game's own answer.
        assert_eq!(own("3 26 255\n4 3 255 10000 1 1065353216"), OwnType::Own);
    }

    /// The phantom walls (9005811 and its kin) ask for helpers and invaders in one script: nobody is walled in or out.
    #[test]
    fn helpers_and_invaders_together_stay_hidden() {
        let own = |text: &str| classify(&script(text), &[]).own_type;
        for other in [2, 8, 15, 16, 17, 18] {
            assert_eq!(own(&format!("4 3 255 10000 1 1065353216\n4 3 255 10000 {other} 1065353216")), OwnType::Hidden, "{other}");
        }
        assert_eq!(own("4 3 1 10000 2 1065353216"), OwnType::Hidden);
    }

    #[test]
    fn a_copy_in_an_unloaded_dungeon_has_no_place_here() {
        let loaded = [0x0A00_0000, 0x3C2A_2400];
        assert!(has_place(Some(0x0A00_0000), &loaded));
        assert!(!has_place(Some(0x0B0A_0000), &loaded), "at the Roundtable while the host is in Stormveil");
        assert!(!has_place(Some(0x0A01_0000), &loaded), "the Chapel's map is another one");
        assert!(has_place(Some(0x3C2B_2400), &loaded), "the open world is one ground");
        assert!(has_place(None, &loaded) && has_place(Some(0x0B0A_0000), &[]), "unknown: its position counts");
    }

    #[test]
    fn a_distance_is_the_games_own() {
        assert!(within([0.0; 3], [15.0, 0.0, 20.0], 25.0), "at the radius");
        assert!(!within([0.0; 3], [15.0, 0.1, 20.0], 25.0));
        assert!(!within([f32::NAN, 0.0, 0.0], [0.0; 3], 25.0));
    }
}
