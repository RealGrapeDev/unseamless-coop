//! Spectate-on-death target selection — the pure, host-tested decision behind the
//! `always_spectate_on_death` modifier (`coop/features/spectate.rs`).
//!
//! When the local player dies in a co-op session, instead of staring at their own corpse the camera
//! follows a living partner until they revive. *Which* partner to follow each frame is the only real
//! decision, and it must be **sticky**: pick one and stay on them while they live, so the view doesn't
//! flicker between teammates as the roster reorders frame to frame (a phantom set's iteration order is
//! not stable across joins/leaves — see `coop/features/nameplates.rs`). This module is that choice and
//! nothing else; the cdylib feeds it the live roster and applies the result to the game camera.
//!
//! Kept here (not in the cdylib) so the policy is unit-tested on the host, per the project's
//! "decision logic in core" split (AGENTS.md > Code layout).

/// One co-op partner the local (dead) player could spectate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpectateCandidate {
    /// Stable per-partner identity. The cdylib uses the phantom `ChrIns` pointer as the handle until
    /// the session core wires real SteamIDs (the same stand-in `nameplates` uses for its color key) —
    /// constant for a loaded phantom across frames, which is exactly what stickiness needs.
    pub id: u64,
    /// Whether this partner is currently alive (a dead partner is no use to spectate).
    pub alive: bool,
}

impl SpectateCandidate {
    pub fn new(id: u64, alive: bool) -> Self {
        Self { id, alive }
    }
}

/// Choose the partner to follow this frame, sticky on the current target:
/// - **Keep `current`** while it is still present *and* alive — no per-frame flicker between teammates.
/// - Otherwise **adopt the first living candidate** in roster order (the current target died, left, or
///   we weren't spectating anyone yet).
/// - `None` when no partner is alive — the caller then releases the camera (there's nothing to watch).
///
/// Pure: the caller owns all liveness/availability reads; this only arbitrates between them.
pub fn select_target(candidates: &[SpectateCandidate], current: Option<u64>) -> Option<u64> {
    if let Some(cur) = current
        && candidates.iter().any(|c| c.id == cur && c.alive)
    {
        return Some(cur);
    }
    candidates.iter().find(|c| c.alive).map(|c| c.id)
}

/// One player's skill (Ash of War) box as its own HUD step filled it, sent to a player who spectates it (progress kind
/// 34, text "id grey short"; docs/plans/2026-12-06/11-spectate-skill-box.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skill {
    /// The SwordArtsParam id the HUD step looked up; -1 when it found no row (the game's empty skill box).
    pub id: i32,
    /// The box's greyed byte (0 or 1).
    pub grey: u8,
    /// The box's "not enough FP" byte (0 or 1).
    pub short: u8,
}

impl Skill {
    /// The message text: "id grey short".
    pub fn encode(&self) -> String {
        format!("{} {} {}", self.id, self.grey, self.short)
    }

    /// Exactly three integers: an id and two bytes that are each 0 or 1 (the HUD's own flags; anything else comes from
    /// a broken message and is refused rather than written into the HUD).
    pub fn decode(text: &str) -> Option<Skill> {
        let mut parts = text.split_whitespace();
        let id = parts.next()?.parse().ok()?;
        let grey = parts.next()?.parse().ok()?;
        let short = parts.next()?.parse().ok()?;
        (parts.next().is_none() && grey <= 1 && short <= 1).then_some(Skill { id, grey, short })
    }
}

/// What a spectator's skill box shows this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownSkill {
    /// The watched player's skill: (id, grey, short); an id below 0 is the game's own empty box with those bytes.
    Id(i32, u8, u8),
    /// The game's own empty box (no row), nothing greyed or FP-marked.
    Empty,
}

/// The spectator's skill box: the watched game's latest message; without one this frame, the skill already shown for
/// this watch (a late or missing message never changes the box); else the empty box. Never the spectator's own skill:
/// the caller passes only the watched game's messages and what this watch showed.
pub fn shown_skill(watched: Option<Skill>, last_shown: Option<Skill>) -> ShownSkill {
    match watched.or(last_shown) {
        Some(s) => ShownSkill::Id(s.id, s.grey, s.short),
        None => ShownSkill::Empty,
    }
}

/// The HUD's ammo element as a player's own HUD step showed it (docs/plans/2026-12-09/12-spectating-shows-ammo-and-swaps.md,
/// PORT item 169): its shown byte and its two slots, (item id as the HUD's descriptor holds it, count); id -1 = none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ammo {
    pub shown: bool,
    pub slots: [(i32, i32); 2],
}

/// A player's bottom-left items message (progress kind 28): the four slots (right, left, spell, quick item) and, from
/// version 2 on, the ammo element. Version 1 is the four "id count" pairs; version 2 appends `2`, the shown byte and the
/// two ammo pairs (14 integers). A message with no ammo read (no HUD capture yet) goes out as version 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemsMsg {
    pub slots: [(i32, i32); 4],
    pub ammo: Option<Ammo>,
}

/// The version marker of an items message with ammo.
pub const ITEMS_V2: i32 = 2;

impl ItemsMsg {
    pub fn encode(&self) -> String {
        let mut words: Vec<String> = self.slots.iter().map(|(id, n)| format!("{id} {n}")).collect();
        if let Some(a) = self.ammo {
            words.push(format!("{ITEMS_V2} {}", u8::from(a.shown)));
            words.extend(a.slots.iter().map(|(id, n)| format!("{id} {n}")));
        }
        words.join(" ")
    }

    /// Exactly 8 integers (version 1: no ammo) or 14 with the version 2 marker and a shown byte of 0 or 1.
    pub fn decode(text: &str) -> Option<ItemsMsg> {
        let p: Vec<i32> = text.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
        let pair = |i: usize| (p[i], p[i + 1]);
        let slots = |p: &[i32]| [(p[0], p[1]), (p[2], p[3]), (p[4], p[5]), (p[6], p[7])];
        match p.len() {
            8 => Some(ItemsMsg { slots: slots(&p), ammo: None }),
            14 if p[8] == ITEMS_V2 && (0..=1).contains(&p[9]) => {
                Some(ItemsMsg { slots: slots(&p), ammo: Some(Ammo { shown: p[9] == 1, slots: [pair(10), pair(12)] }) })
            }
            _ => None,
        }
    }
}

/// What the spectator's ammo element shows (pure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmmoShow {
    /// The spectator's own element, as the game built it (`spectate_ammo` off: build 25).
    Own,
    /// Hidden: the watched player shows none, or its game sends version 1 (no ammo known).
    Hidden,
    /// The watched player's two slots.
    Watched([(i32, i32); 2]),
}

/// The spectator's ammo element for a watched player's message ammo (`None`: a version 1 message or no message).
pub fn ammo_show(switch_on: bool, ammo: Option<Ammo>) -> AmmoShow {
    match (switch_on, ammo) {
        (false, _) => AmmoShow::Own,
        (true, Some(a)) if a.shown => AmmoShow::Watched(a.slots),
        (true, _) => AmmoShow::Hidden,
    }
}

/// Whether a watched slot changed its item (pure): a known earlier item with another id. A count change (a quick item
/// used, arrows shot) is no swap; the first items of a watch (`old` unknown) are no change.
pub fn slot_changed(old: Option<(i32, i32)>, new: (i32, i32)) -> bool {
    old.is_some_and(|(id, _)| id != new.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(id: u64) -> SpectateCandidate {
        SpectateCandidate::new(id, true)
    }
    fn dead(id: u64) -> SpectateCandidate {
        SpectateCandidate::new(id, false)
    }

    #[test]
    fn no_candidates_yields_none() {
        assert_eq!(select_target(&[], None), None);
        assert_eq!(select_target(&[], Some(7)), None);
    }

    #[test]
    fn all_dead_yields_none() {
        assert_eq!(select_target(&[dead(1), dead(2)], None), None);
        // even if we were spectating one of them, a now-dead roster releases.
        assert_eq!(select_target(&[dead(1), dead(2)], Some(1)), None);
    }

    #[test]
    fn picks_first_living_when_not_yet_spectating() {
        assert_eq!(select_target(&[dead(1), alive(2), alive(3)], None), Some(2));
    }

    #[test]
    fn sticky_keeps_current_while_alive_despite_order() {
        // 3 is listed last but is the current target and still alive → stay on 3, don't snap to 1.
        assert_eq!(select_target(&[alive(1), alive(2), alive(3)], Some(3)), Some(3));
    }

    #[test]
    fn switches_when_current_dies() {
        assert_eq!(select_target(&[alive(1), dead(3)], Some(3)), Some(1));
    }

    #[test]
    fn switches_when_current_leaves_roster() {
        // current target 9 is gone from the roster entirely → adopt the first living one.
        assert_eq!(select_target(&[alive(1), alive(2)], Some(9)), Some(1));
    }

    #[test]
    fn skill_text_round_trips() {
        for s in [Skill { id: 10_000, grey: 0, short: 1 }, Skill { id: -1, grey: 1, short: 0 }, Skill { id: 0, grey: 0, short: 0 }] {
            assert_eq!(Skill::decode(&s.encode()), Some(s));
        }
        assert_eq!(Skill { id: 2_400, grey: 1, short: 1 }.encode(), "2400 1 1");
        assert_eq!(Skill::decode("  2400   0 1 "), Some(Skill { id: 2_400, grey: 0, short: 1 }));
    }

    #[test]
    fn decode_rejects_two_and_four_numbers() {
        assert_eq!(Skill::decode("2400 0"), None);
        assert_eq!(Skill::decode("2400 0 1 5"), None);
        assert_eq!(Skill::decode(""), None);
        assert_eq!(Skill::decode("2400 x 1"), None);
        // The two bytes are the HUD's flags: 0 or 1 only.
        assert_eq!(Skill::decode("2400 2 0"), None);
        assert_eq!(Skill::decode("2400 0 -1"), None);
    }

    #[test]
    fn a_shown_skill_is_kept_through_a_missing_message() {
        let shown = Skill { id: 2_400, grey: 0, short: 1 };
        assert_eq!(shown_skill(None, Some(shown)), ShownSkill::Id(2_400, 0, 1));
        // A message replaces it (a swap or two-handing on the watched game).
        let next = Skill { id: 3_100, grey: 1, short: 0 };
        assert_eq!(shown_skill(Some(next), Some(shown)), ShownSkill::Id(3_100, 1, 0));
        // A message with no row stays the watched game's (empty) skill, with its bytes.
        assert_eq!(shown_skill(Some(Skill { id: -1, grey: 0, short: 0 }), Some(shown)), ShownSkill::Id(-1, 0, 0));
    }

    #[test]
    fn no_message_gives_the_empty_box_never_the_own() {
        assert_eq!(shown_skill(None, None), ShownSkill::Empty);
    }

    // docs/plans/2026-12-09/12-spectating-shows-ammo-and-swaps.md (PORT item 169).

    #[test]
    fn items_v2_round_trips_ammo() {
        let slots = [(2_000_000, 1), (31_000_000, 1), (0x4000_0FA0, 1), (0x4000_03E8, 12)];
        let m = ItemsMsg { slots, ammo: Some(Ammo { shown: true, slots: [(50_000_000, 99), (50_010_000, 20)] }) };
        assert_eq!(ItemsMsg::decode(&m.encode()), Some(m));
        assert!(m.encode().ends_with(" 2 1 50000000 99 50010000 20"), "{}", m.encode());
        let hidden = ItemsMsg { slots, ammo: Some(Ammo { shown: false, slots: [(-1, 0), (-1, 0)] }) };
        assert_eq!(ItemsMsg::decode(&hidden.encode()), Some(hidden));
        // No ammo read: version 1, which a build 25 game reads.
        let v1 = ItemsMsg { slots, ammo: None };
        assert_eq!(v1.encode().split_whitespace().count(), 8);
        assert_eq!(ItemsMsg::decode(&v1.encode()), Some(v1));
        // Junk: a wrong marker, a shown byte other than 0/1, a wrong length.
        assert_eq!(ItemsMsg::decode("1 1 2 1 3 1 4 1 3 1 5 1 6 1"), None);
        assert_eq!(ItemsMsg::decode("1 1 2 1 3 1 4 1 2 2 5 1 6 1"), None);
        assert_eq!(ItemsMsg::decode("1 1 2 1 3 1 4 1 2 1 5 1"), None);
    }

    #[test]
    fn a_v1_message_hides_ammo() {
        let v1 = ItemsMsg::decode("1 1 2 1 3 1 4 1").unwrap();
        assert_eq!(ammo_show(true, v1.ammo), AmmoShow::Hidden);
        assert_eq!(ammo_show(true, None), AmmoShow::Hidden, "no message");
        assert_eq!(ammo_show(true, Some(Ammo { shown: false, slots: [(7, 1), (8, 1)] })), AmmoShow::Hidden, "the watched HUD shows none");
        let a = Ammo { shown: true, slots: [(7, 30), (-1, 0)] };
        assert_eq!(ammo_show(true, Some(a)), AmmoShow::Watched([(7, 30), (-1, 0)]));
        assert_eq!(ammo_show(false, Some(a)), AmmoShow::Own, "switch off: build 25");
    }

    #[test]
    fn only_a_changed_slot_highlights() {
        assert!(slot_changed(Some((100, 1)), (200, 1)));
        assert!(!slot_changed(Some((100, 1)), (100, 1)));
        assert!(!slot_changed(Some((0x4000_03E8, 12)), (0x4000_03E8, 11)), "a quick item used is no swap");
        assert!(!slot_changed(None, (100, 1)), "the first items of a watch");
        assert!(slot_changed(Some((-1, 0)), (100, 1)) && slot_changed(Some((100, 1)), (-1, 0)));
    }
}
