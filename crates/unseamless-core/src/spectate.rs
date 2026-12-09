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

/// A watched slot's select byte in this frame's swapped formatter call (docs/plans/2026-12-09b/15-spectate-swap-cue.md,
/// PORT item 184): the game's own flash ("Normal" on the slot's Flash clip) or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashState {
    /// Select byte 1: the game plays the slot's flash.
    Flash,
    /// Select byte 0: no flash (the spectator's own d-pad pulse is masked too).
    Quiet,
}

/// Whether a watched slot flashes (pure): a flash still pending from an earlier rebuild, or a rebuild of the kept items
/// for a change of the SAME watch (`same_watch`: the same watched character, the same sending game, items from its
/// message before and after; `changed`: [`slot_changed`]). A new watch, another watched character or sender, the first
/// message after this game's own copy, or a message gap that refills the same items never flash.
pub fn swap_flash(same_watch: bool, changed: bool, flash_pending: bool) -> FlashState {
    if flash_pending || (same_watch && changed) { FlashState::Flash } else { FlashState::Quiet }
}

/// The fallback cue's length in HUD frames (about 0.1 s): the slot shows empty, then the new item.
pub const CUE_FRAMES: u32 = 6;

/// What a watched slot shows this frame while the fallback cue runs (pure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueState {
    /// The cue: the slot is formatted empty.
    Empty,
    /// The kept item (no cue, or the cue is over).
    Item,
}

/// The fallback cue (pure): a slot whose flash did not read back starts a cue at frame `changed_at` (this module's own
/// HUD frame count); it shows empty for [`CUE_FRAMES`] frames from there, then the item.
pub fn swap_cue(frame: u32, changed_at: Option<u32>) -> CueState {
    match changed_at {
        Some(at) if frame >= at && frame - at < CUE_FRAMES => CueState::Empty,
        _ => CueState::Item,
    }
}

/// A player's pouch as its own HUD step showed it (docs/plans/2026-12-09b/16-spectate-pouch.md, PORT item 185): whether
/// the pouch panel was open (its own pouch button held) and the four pouch slots (item id as the HUD's descriptor holds
/// it, count; id -1 = none). Progress kind 76, the items family's version 3: `3 held id n id n id n id n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PouchMsg {
    pub held: bool,
    pub slots: [(i32, i32); 4],
}

/// The version marker of a pouch message (the items family's version 3; kind 28 stays at versions 1 and 2).
pub const POUCH_V3: i32 = 3;
/// A held pouch shows on the spectator while its last message is younger than this (the watched game refreshes a held
/// pouch once a second, so a lost release closes the panel 2.5 s after the last held message).
pub const HELD_STALE_MS: u64 = 2_500;
/// The watched game sends at most one pouch message per this many ms (a change inside it goes out at the next tick).
pub const POUCH_SEND_GAP_MS: u64 = 100;
/// While held, the watched game sends its pouch again after this many ms with no change (the refresh).
pub const POUCH_REFRESH_MS: u64 = 1_000;

impl PouchMsg {
    pub fn encode(&self) -> String {
        let mut words = vec![format!("{POUCH_V3} {}", u8::from(self.held))];
        words.extend(self.slots.iter().map(|(id, n)| format!("{id} {n}")));
        words.join(" ")
    }

    /// Exactly 10 integers with the marker 3, or 10 or more with a marker above 3 (a later build's tail is ignored); the
    /// held byte 0 or 1.
    pub fn decode(text: &str) -> Option<PouchMsg> {
        let p: Vec<i32> = text.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
        let shape = (p.len() == 10 && p[0] == POUCH_V3) || (p.len() >= 10 && p[0] > POUCH_V3);
        if !shape || !(0..=1).contains(&p[1]) {
            return None;
        }
        Some(PouchMsg { held: p[1] == 1, slots: [(p[2], p[3]), (p[4], p[5]), (p[6], p[7]), (p[8], p[9])] })
    }
}

/// Whether the watched game sends its pouch now (pure): never inside [`POUCH_SEND_GAP_MS`] of the last message; else
/// when a watch began (`started`, kept by the caller until a message went out), nothing was sent yet, held or a slot
/// changed, or the pouch is held and the last message is [`POUCH_REFRESH_MS`] old.
pub fn pouch_send(started: bool, now_ms: u64, last: Option<(PouchMsg, u64)>, msg: PouchMsg) -> bool {
    let Some((last, sent_ms)) = last else { return true };
    let gap = now_ms.saturating_sub(sent_ms);
    if gap < POUCH_SEND_GAP_MS {
        return false;
    }
    started || last != msg || (msg.held && gap >= POUCH_REFRESH_MS)
}

/// What the spectator's pouch panel shows (pure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PouchShow {
    /// The spectator's own pouch with its own button (`spectate_pouch` off: build 26).
    Own,
    /// No pouch message from the watched game (a build 26 game, its switch off, none yet): the panel stays closed
    /// (which also masks the spectator's own pouch button), the slots untouched.
    Hidden,
    /// The watched player's pouch: open while `held`, its four slots.
    Watched { held: bool, slots: [(i32, i32); 4] },
}

impl PouchShow {
    /// The panel's shown byte to write after the HUD step (`None`: leave the step's own value).
    pub fn shown_byte(&self) -> Option<u8> {
        match self {
            PouchShow::Own => None,
            PouchShow::Hidden => Some(0),
            PouchShow::Watched { held, .. } => Some(u8::from(*held)),
        }
    }
}

/// The spectator's pouch for the watched game's latest pouch message and its age in ms (pure): a held message older
/// than [`HELD_STALE_MS`] counts as released.
pub fn pouch_show(switch_on: bool, msg: Option<(PouchMsg, u64)>) -> PouchShow {
    match (switch_on, msg) {
        (false, _) => PouchShow::Own,
        (true, None) => PouchShow::Hidden,
        (true, Some((m, age_ms))) => PouchShow::Watched { held: m.held && age_ms < HELD_STALE_MS, slots: m.slots },
    }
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

    // docs/plans/2026-12-09b/15-spectate-swap-cue.md (PORT item 184).

    #[test]
    fn a_change_of_the_same_watch_flashes_once() {
        // The rebuild for a change of the same watch marks the slot; its next swapped call flashes.
        let pending = swap_flash(true, slot_changed(Some((100, 1)), (200, 1)), false) == FlashState::Flash;
        assert!(pending);
        // That call consumed it: the next frame (no new change) is quiet.
        assert_eq!(swap_flash(true, false, false), FlashState::Quiet);
        // A flash still pending (no HUD step yet) stays pending through a refill of the same items.
        assert_eq!(swap_flash(true, false, true), FlashState::Flash);
    }

    #[test]
    fn a_new_watch_does_not_flash() {
        // Another watched character, another sender, or the first message after this game's copy: not the same watch.
        assert_eq!(swap_flash(false, true, false), FlashState::Quiet);
        assert_eq!(swap_flash(false, slot_changed(None, (100, 1)), false), FlashState::Quiet);
    }

    #[test]
    fn no_change_no_flash() {
        assert_eq!(swap_flash(true, slot_changed(Some((100, 1)), (100, 1)), false), FlashState::Quiet);
        assert_eq!(swap_flash(true, slot_changed(Some((0x4000_03E8, 12)), (0x4000_03E8, 11)), false), FlashState::Quiet, "a quick item used");
    }

    #[test]
    fn a_second_change_flashes_again() {
        assert_eq!(swap_flash(true, slot_changed(Some((100, 1)), (200, 1)), false), FlashState::Flash);
        assert_eq!(swap_flash(true, false, false), FlashState::Quiet);
        assert_eq!(swap_flash(true, slot_changed(Some((200, 1)), (100, 1)), false), FlashState::Flash);
    }

    #[test]
    fn a_failed_read_back_cues_six_frames() {
        assert_eq!(CUE_FRAMES, 6);
        assert_eq!(swap_cue(10, None), CueState::Item, "no cue");
        let cue: Vec<CueState> = (40..48).map(|f| swap_cue(f, Some(41))).collect();
        assert_eq!(cue[0], CueState::Item, "the frame before the cue starts");
        assert!(cue[1..7].iter().all(|c| *c == CueState::Empty), "six frames empty: {cue:?}");
        assert_eq!(cue[7], CueState::Item, "then the new item");
    }

    // docs/plans/2026-12-09b/16-spectate-pouch.md (PORT item 185).

    fn pouch(held: bool) -> PouchMsg {
        PouchMsg { held, slots: [(0x4000_03E8, 3), (-1, 0), (0x4000_0FA0, 1), (0x4000_0BB8, 10)] }
    }

    #[test]
    fn a_pouch_message_round_trips() {
        for m in [pouch(true), pouch(false), PouchMsg { held: false, slots: [(-1, 0); 4] }] {
            assert_eq!(PouchMsg::decode(&m.encode()), Some(m));
            assert_eq!(m.encode().split_whitespace().count(), 10);
        }
        assert!(pouch(true).encode().starts_with("3 1 "), "{}", pouch(true).encode());
    }

    #[test]
    fn the_items_message_is_unchanged_by_the_pouch() {
        // Kind 28 stays byte-identical to build 26's (versions 1 and 2), and a pouch text is no items message.
        let slots = [(2_000_000, 1), (31_000_000, 1), (0x4000_0FA0, 1), (0x4000_03E8, 12)];
        assert_eq!(ItemsMsg { slots, ammo: None }.encode(), "2000000 1 31000000 1 1073745824 1 1073742824 12");
        let v2 = ItemsMsg { slots, ammo: Some(Ammo { shown: true, slots: [(50_000_000, 99), (-1, 0)] }) };
        assert_eq!(v2.encode(), "2000000 1 31000000 1 1073745824 1 1073742824 12 2 1 50000000 99 -1 0");
        // A pouch text is no items message (each rides its own progress kind: 28 and 76).
        assert_eq!(ItemsMsg::decode(&pouch(true).encode()), None);
    }

    #[test]
    fn a_pouch_message_needs_marker_3_and_a_held_of_0_or_1() {
        assert_eq!(PouchMsg::decode("2 1 1 1 2 1 3 1 4 1"), None, "marker 2");
        assert_eq!(PouchMsg::decode("3 2 1 1 2 1 3 1 4 1"), None, "held 2");
        assert_eq!(PouchMsg::decode("3 -1 1 1 2 1 3 1 4 1"), None, "held -1");
        assert_eq!(PouchMsg::decode("3 1 1 1 2 1 3 1 4"), None, "9 integers");
        assert_eq!(PouchMsg::decode("3 1 1 1 2 1 3 1 4 1 5"), None, "marker 3 with a tail");
        assert_eq!(PouchMsg::decode("3 1 1 1 2 x 3 1 4 1"), None);
        assert_eq!(PouchMsg::decode(""), None);
    }

    #[test]
    fn a_later_pouch_tail_is_ignored() {
        let m = PouchMsg::decode("4 1 1 1 2 1 3 1 4 1 99 98").unwrap();
        assert_eq!(m, PouchMsg { held: true, slots: [(1, 1), (2, 1), (3, 1), (4, 1)] });
        assert_eq!(PouchMsg::decode("4 0 1 1 2 1 3 1 4 1"), Some(PouchMsg { held: false, ..m }));
        assert_eq!(PouchMsg::decode("4 3 1 1 2 1 3 1 4 1 7"), None, "a later marker still needs held 0 or 1");
    }

    #[test]
    fn the_pouch_is_sent_on_change_capped_and_refreshed_while_held() {
        let (open, closed) = (pouch(true), pouch(false));
        // Nothing sent yet: out at once.
        assert!(pouch_send(true, 5_000, None, closed));
        // Unchanged and not held: never again.
        assert!(!pouch_send(false, 9_000, Some((closed, 5_000)), closed));
        // A change: out, but not inside 100 ms of the last message (the next tick takes it).
        assert!(!pouch_send(false, 5_050, Some((closed, 5_000)), open));
        assert!(pouch_send(false, 5_100, Some((closed, 5_000)), open));
        // Held: refreshed once a second.
        assert!(!pouch_send(false, 5_900, Some((open, 5_100)), open));
        assert!(pouch_send(false, 6_100, Some((open, 5_100)), open));
        // A new watch sends again (after the 100 ms gap).
        assert!(pouch_send(true, 9_000, Some((closed, 5_000)), closed));
        assert!(!pouch_send(true, 5_010, Some((closed, 5_000)), closed));
    }

    #[test]
    fn a_stale_hold_hides_the_pouch() {
        let m = pouch(true);
        assert_eq!(pouch_show(true, Some((m, 300))), PouchShow::Watched { held: true, slots: m.slots });
        assert_eq!(pouch_show(true, Some((m, HELD_STALE_MS - 1))).shown_byte(), Some(1));
        assert_eq!(pouch_show(true, Some((m, HELD_STALE_MS))), PouchShow::Watched { held: false, slots: m.slots });
        assert_eq!(pouch_show(true, Some((m, HELD_STALE_MS))).shown_byte(), Some(0));
        assert_eq!(pouch_show(true, Some((pouch(false), 10))).shown_byte(), Some(0), "released");
    }

    #[test]
    fn no_pouch_message_masks_the_own_button() {
        assert_eq!(pouch_show(true, None), PouchShow::Hidden);
        assert_eq!(PouchShow::Hidden.shown_byte(), Some(0));
    }

    #[test]
    fn the_switch_off_is_build_26() {
        assert_eq!(pouch_show(false, Some((pouch(true), 10))), PouchShow::Own);
        assert_eq!(pouch_show(false, None), PouchShow::Own);
        assert_eq!(PouchShow::Own.shown_byte(), None);
    }
}
