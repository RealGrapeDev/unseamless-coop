//! The revive of another player's copy after a death in the session: the pure decisions behind the cdylib's
//! `revive_players.rs` (docs/plans/2026-12-06/02-revive-remote-players.md, live switch `revive_players`).
//!
//! Static analysis of 2.7.2.0 (read-only; addresses and words only): the target decision `0x140400CF0`, for any
//! player but the main one, leaves the reason mask's transparency bit (0x80, the mask the decision writes at
//! ChrIns+0x1B0) clear and gives the entry target 2 (neither drawn nor updated) when bit 0 at `[[chr+0x58]+0xC8]+0x24`
//! is set and the product of the tint alphas +0x240, +0x238 and +0x248 is not above 0. A dead player's copy keeps the
//! game's death fade (alpha 0) after its player respawned inside the session, and nothing undoes it but the viewer's
//! own reload. These functions decide when the cdylib undoes it in place, in the game's own restore order.
//!
//! docs/plans/2026-12-07c/09-revived-copy-slides.md (live switch `revive_watch`): the bit at `[[chr+0x58]+0xC8]+0x24`
//! is the death-done latch (build 23 called it the fade bit): the death handler `0x1403FCE20` is its only setter, and the
//! death check `0x1403F8550` clears the death flag while it is set. The probes of a revived copy ([`after_secs`],
//! [`re_death_seen`], [`revived_anim`]) are decided here. The spec's fix (the game's own in-place revive, `revive_full`)
//! is not built: its research stopped it (PORT item 134), so no `Path` / `choose` / `Guard` / `re_death` exist.
//!
//! Kept here so the rules are tested on the host; the cdylib only reads the copy and writes its fields.

use std::time::{Duration, Instant};

/// The reason mask's bit for "the transparency test passed" (ChrIns+0x1B0).
pub const MASK_TRANSPARENT_OK: u32 = 0x80;
/// The player set entry's target (entry +9) of a copy that is neither drawn nor updated.
pub const TARGET_HELD: u8 = 2;
/// A "watching" word (the dead player's spectate ask) this fresh says the player is still dead: no revive.
pub const WATCHING_HOLD: Duration = Duration::from_secs(2);
/// A try is judged (and tried again or given up) this long after it.
pub const RETRY_AFTER: Duration = Duration::from_secs(3);
/// Tries per load of the dead player.
pub const MAX_TRIES: u8 = 2;
/// A stale "watching" word at most this old dates a death first seen on a copy that already looks dead (a record made
/// after the player's words stopped: its own load had begun). Older words are no sign.
pub const WORD_MEMORY: Duration = Duration::from_secs(120);

/// What this game holds for another player's copy (one read).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CopyRead {
    /// The player set entry's target (entry +9): 4 drawn and updated, 2 held.
    pub target: u8,
    /// The target decision's reason mask (ChrIns+0x1B0).
    pub mask: u32,
    /// Bit 0 at `[[chr+0x58]+0xC8]+0x24`: the death-done latch (the death handler sets it, the game's restore clears it).
    pub latch: bool,
    /// The product of the tint alphas +0x240, +0x238 and +0x248.
    pub alpha_product: f32,
}

/// Whether the copy is held by the transparency test: target 2 and the mask without the transparency bit.
pub fn still_hidden(c: &CopyRead) -> bool {
    c.target == TARGET_HELD && c.mask & MASK_TRANSPARENT_OK == 0
}

/// Whether the copy fails the target decision's transparency gate exactly as a death fade leaves it: held (target 2,
/// no transparency bit), the death-done latch set and the alphas' product not above 0 (a NaN product passes the game's
/// test, so it is no candidate either). A copy with the latch clear and alpha 0 (camouflage, an invisible effect) is drawn
/// by the game's own rule and is never a candidate.
pub fn gate_failed(c: &CopyRead) -> bool {
    still_hidden(c) && c.latch && c.alpha_product <= 0.0
}

/// What the copy's death looks like this pass.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Signs {
    /// ChrIns+0x1C5 bit 7 (the death flag) now.
    pub death_flag: bool,
    /// The same at the last pass.
    pub death_flag_before: bool,
    /// [`gate_failed`] now.
    pub candidate: bool,
    /// The last "watching" word from that player (its game asks while its player is dead).
    pub watching_at: Option<Instant>,
}

/// When the copy's current death was first seen (pure). `prev` is the mark so far, `revived_at` the last revive of
/// this copy, `loaded_at` the player's last "finished loading" word. A death marked before the later of those two is
/// over (or waits for its revive or retry): it keeps its mark until a new death shows, a watching word after it or
/// the death flag turning on again (so a second death is never judged against an older load). With no mark yet: the
/// first fresh watching word (its own time), the death flag turning on (now), or, for a copy that already looks dead
/// (the death flag, or a candidate) when first looked at, the player's last watching word within [`WORD_MEMORY`] (its
/// words stop when its own load begins, so the death may be older than this pass: whichever comes first, the load
/// word or the end of the fade, the revive follows), else now.
pub fn death_mark(
    prev: Option<Instant>,
    revived_at: Option<Instant>,
    loaded_at: Option<Instant>,
    signs: &Signs,
    now: Instant,
) -> Option<Instant> {
    let flag_on = signs.death_flag && !signs.death_flag_before;
    if let Some(p) = prev {
        let Some(since) = revived_at.max(loaded_at) else { return prev };
        if p > since {
            return prev;
        }
        if let Some(w) = signs.watching_at.filter(|w| *w > since) {
            return Some(w);
        }
        return if flag_on { Some(now) } else { prev };
    }
    if let Some(w) = signs.watching_at.filter(|w| now.saturating_duration_since(*w) < WATCHING_HOLD) {
        return Some(w);
    }
    if flag_on {
        return Some(now);
    }
    if signs.death_flag || signs.candidate {
        let remembered = signs.watching_at.filter(|w| now.saturating_duration_since(*w) <= WORD_MEMORY);
        return Some(remembered.unwrap_or(now));
    }
    None
}

/// What is known about one copy and its player.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Seen {
    /// The copy's current death ([`death_mark`]).
    pub death_seen_at: Option<Instant>,
    /// The player's last "finished loading" word: when it came and the player's load number.
    pub loaded_at: Option<(Instant, u32)>,
    /// The player's last "watching" word.
    pub watching_at: Option<Instant>,
    /// The load the tries below belong to.
    pub revived_for_load: Option<u32>,
    /// Tries for that load (a give-up counts as one more, so it is given once).
    pub tries: u8,
    /// The last try.
    pub tried_at: Option<Instant>,
}

/// What to do with a copy this pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Wait,
    Revive,
    GiveUp,
}

/// Whether to revive the copy now (pure). `Wait` unless all hold: the copy is held ([`gate_failed`] for the first try
/// of a load; for the retry and the give-up, the spec's test "the target still reads 2": after a try the alphas read 1
/// and the mask may carry the transparency bit while another gate still holds the copy); its player's load came after
/// the death mark; no watching word within [`WATCHING_HOLD`]; this game is not loading; and fewer than [`MAX_TRIES`]
/// tries for that load, a retry only [`RETRY_AFTER`] the last one. After the last try, [`Step::GiveUp`] once (the
/// caller counts it as a try).
pub fn should_revive(c: &CopyRead, s: &Seen, this_game_loading: bool, now: Instant) -> Step {
    if this_game_loading {
        return Step::Wait;
    }
    let (Some((loaded, load)), Some(death)) = (s.loaded_at, s.death_seen_at) else {
        return Step::Wait;
    };
    if loaded <= death {
        return Step::Wait;
    }
    if s.watching_at.is_some_and(|w| now.saturating_duration_since(w) < WATCHING_HOLD) {
        return Step::Wait;
    }
    let tries = if s.revived_for_load == Some(load) { s.tries } else { 0 };
    let held = if tries == 0 { gate_failed(c) } else { c.target == TARGET_HELD };
    if !held {
        return Step::Wait;
    }
    if tries > 0 && s.tried_at.is_some_and(|t| now.saturating_duration_since(t) < RETRY_AFTER) {
        return Step::Wait;
    }
    match tries {
        t if t < MAX_TRIES => Step::Revive,
        MAX_TRIES => Step::GiveUp,
        _ => Step::Wait,
    }
}

/// The death-done latch is read every frame for this long after a revive: set again inside it, the copy's death
/// handler ran again (spec 09's re-death warning).
pub const RE_DEATH_WINDOW: Duration = Duration::from_secs(3);
/// The revived window: every change of the copy's animation is logged this long after a revive.
pub const REVIVED_WINDOW: Duration = Duration::from_secs(10);
/// At most this many animation lines per revive in the revived window.
pub const REVIVED_LINES: u32 = 40;

/// The seconds after a try at which its "after" lines are written: build 23's +1 s and +3 s, and +10 s with the probe on
/// (live switch `revive_watch`).
pub fn after_secs(watch: bool) -> &'static [u64] {
    if watch { &[1, 3, 10] } else { &[1, 3] }
}

/// Whether the after line at `secs` is the probe's own (+10 s) rather than one of build 23's (+1 s, +3 s): the probe's
/// lines have their own budget (spec 09 review).
pub fn after_is_probe(secs: u64) -> bool {
    !after_secs(false).contains(&secs)
}

/// What the frame watch remembers of one revive (live switch `revive_watch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Watch {
    /// The death-done latch read clear since the revive (or the revive cleared it itself).
    pub latch_clear_seen: bool,
    /// The re-death warning was written for this revive.
    pub warned: bool,
    /// The copy's animation at the last frame read.
    pub last_anim: Option<i32>,
    /// Animation lines written for this revive.
    pub anim_lines: u32,
    /// docs/plans/2026-12-08/13 decision 5: the latch read set again with the copy alive (HP above 0, no death
    /// animation) was noted once.
    pub latch_only_noted: bool,
}

impl Watch {
    /// A watch for a revive that cleared the latch itself (`cleared`) or wrote nothing (the latch must first read clear).
    pub fn new(cleared: bool) -> Self {
        Self { latch_clear_seen: cleared, ..Self::default() }
    }
}

/// Whether the frame watch is still due `since` the revive (the revived window is the longer of the two).
pub fn watch_due(since: Duration) -> bool {
    since <= REVIVED_WINDOW
}

/// One frame's latch read `since` the revive (pure): `true` exactly once per revive, the first time the latch reads set
/// again within [`RE_DEATH_WINDOW`] after it was clear (the copy's death handler ran again). An unread latch (`None`)
/// tells nothing.
pub fn re_death_seen(w: &mut Watch, latch: Option<bool>, since: Duration) -> bool {
    if w.warned || since > RE_DEATH_WINDOW {
        return false;
    }
    match latch {
        Some(false) => {
            w.latch_clear_seen = true;
            false
        }
        Some(true) if w.latch_clear_seen => {
            w.warned = true;
            true
        }
        _ => false,
    }
}

/// docs/plans/2026-12-08/13 decision 5: what one frame's latch read means for the re-death warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReDeath {
    /// Nothing to write.
    Nothing,
    /// The copy died again: the latch set again with HP 0 or a death animation (the warning, once per revive).
    Died,
    /// The latch set again, but the copy reads alive (HP above 0, no death animation): one info line, no warning
    /// (build 24's false "died again" at HP 522: the copy then moved 45 m, fully visible).
    LatchOnly,
}

/// Whether a player animation id is a death animation (pure): the 18000-18999 group (the clips the dead copies froze at
/// in the logs, 18002 and 18032), with any prefix above a million (`a000_018002` and the like).
pub fn is_death_anim(anim: i32) -> bool {
    anim >= 0 && (anim % 1_000_000) / 1_000 == 18
}

/// [`re_death_seen`] that counts a death only with HP 0 (or below) or a death animation (pure, decision 5). A latch set
/// again on a living copy is [`ReDeath::LatchOnly`] once per revive and keeps the watch open, so a real death later in
/// the window still warns.
pub fn re_death_step(w: &mut Watch, latch: Option<bool>, since: Duration, hp: i32, anim: i32) -> ReDeath {
    if w.warned || since > RE_DEATH_WINDOW {
        return ReDeath::Nothing;
    }
    match latch {
        Some(false) => {
            w.latch_clear_seen = true;
            ReDeath::Nothing
        }
        Some(true) if w.latch_clear_seen && (hp <= 0 || is_death_anim(anim)) => {
            w.warned = true;
            ReDeath::Died
        }
        Some(true) if w.latch_clear_seen && !w.latch_only_noted => {
            w.latch_only_noted = true;
            ReDeath::LatchOnly
        }
        _ => ReDeath::Nothing,
    }
}

/// One frame's animation read `since` the revive (pure): `true` when it is to be logged: within [`REVIVED_WINDOW`], the
/// first read and every change after it, at most [`REVIVED_LINES`] per revive (a change past the cap is still
/// remembered, so the cap never turns into a late line).
pub fn revived_anim(w: &mut Watch, anim: i32, since: Duration) -> bool {
    if since > REVIVED_WINDOW || w.last_anim == Some(anim) {
        return false;
    }
    w.last_anim = Some(anim);
    if w.anim_lines >= REVIVED_LINES {
        return false;
    }
    w.anim_lines += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faded() -> CopyRead {
        CopyRead { target: 2, mask: 0x416, latch: true, alpha_product: 0.0 }
    }

    fn shown() -> CopyRead {
        CopyRead { target: 4, mask: 0x496, latch: false, alpha_product: 1.0 }
    }

    /// A copy whose player died at `t0 + 1 s` and loaded (L7) at `t0 + 10 s`; nothing tried yet.
    fn seen(t0: Instant) -> Seen {
        Seen {
            death_seen_at: Some(t0 + Duration::from_secs(1)),
            loaded_at: Some((t0 + Duration::from_secs(10), 7)),
            watching_at: Some(t0 + Duration::from_secs(5)),
            ..Seen::default()
        }
    }

    #[test]
    fn gate_failed_needs_all_four() {
        assert!(gate_failed(&faded()));
        assert!(!gate_failed(&CopyRead { target: 4, ..faded() }));
        assert!(!gate_failed(&CopyRead { mask: 0x496, ..faded() }));
        assert!(!gate_failed(&CopyRead { latch: false, ..faded() }));
        assert!(!gate_failed(&CopyRead { alpha_product: 0.5, ..faded() }));
        assert!(gate_failed(&CopyRead { alpha_product: -0.0, ..faded() }));
        assert!(!gate_failed(&CopyRead { alpha_product: f32::NAN, ..faded() }), "the game's test passes a NaN product");
        assert!(!gate_failed(&shown()));
    }

    #[test]
    fn bit_0_clear_with_zero_alpha_is_not_a_candidate() {
        // Camouflage and the like: alpha 0 but the death-done latch clear; the game draws it by its own rule.
        let c = CopyRead { target: 4, mask: 0x496, latch: false, alpha_product: 0.0 };
        assert!(!gate_failed(&c));
        let t0 = Instant::now();
        assert_eq!(should_revive(&c, &seen(t0), false, t0 + Duration::from_secs(11)), Step::Wait);
    }

    #[test]
    fn a_copy_loaded_after_its_death_is_revived() {
        let t0 = Instant::now();
        assert_eq!(should_revive(&faded(), &seen(t0), false, t0 + Duration::from_secs(11)), Step::Revive);
        // Not held: nothing to do.
        assert_eq!(should_revive(&shown(), &seen(t0), false, t0 + Duration::from_secs(11)), Step::Wait);
    }

    #[test]
    fn a_load_before_the_death_does_not_count() {
        let t0 = Instant::now();
        let s = Seen { loaded_at: Some((t0, 6)), death_seen_at: Some(t0 + Duration::from_secs(1)), ..Seen::default() };
        assert_eq!(should_revive(&faded(), &s, false, t0 + Duration::from_secs(11)), Step::Wait);
        // No load word at all (an old build, a lost side channel): build 21's picture.
        let s = Seen { loaded_at: None, ..seen(t0) };
        assert_eq!(should_revive(&faded(), &s, false, t0 + Duration::from_secs(11)), Step::Wait);
        // No death seen yet: wait for the mark.
        let s = Seen { death_seen_at: None, ..seen(t0) };
        assert_eq!(should_revive(&faded(), &s, false, t0 + Duration::from_secs(11)), Step::Wait);
    }

    #[test]
    fn a_fresh_watching_word_holds_the_revive() {
        let t0 = Instant::now();
        let s = Seen { watching_at: Some(t0 + Duration::from_secs(10)), ..seen(t0) };
        let at = |ms: u64| t0 + Duration::from_secs(10) + Duration::from_millis(ms);
        assert_eq!(should_revive(&faded(), &s, false, at(1900)), Step::Wait);
        assert_eq!(should_revive(&faded(), &s, false, at(2100)), Step::Revive);
    }

    #[test]
    fn nothing_happens_while_this_game_loads() {
        let t0 = Instant::now();
        assert_eq!(should_revive(&faded(), &seen(t0), true, t0 + Duration::from_secs(11)), Step::Wait);
    }

    #[test]
    fn the_same_load_is_revived_at_most_twice() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(20);
        let tried = |tries: u8, ago: u64| Seen {
            revived_for_load: Some(7),
            tries,
            tried_at: Some(now - Duration::from_millis(ago)),
            ..seen(t0)
        };
        // Still held 3 s after the first try (the alphas may read 1 again): one retry.
        let held = CopyRead { alpha_product: 1.0, latch: false, ..faded() };
        assert_eq!(should_revive(&held, &tried(1, 3100), false, now), Step::Revive);
        // Not before the 3 s.
        assert_eq!(should_revive(&held, &tried(1, 2900), false, now), Step::Wait);
        // Drawn after the first try: done.
        assert_eq!(should_revive(&shown(), &tried(1, 3100), false, now), Step::Wait);
        // Held by another gate after the try (the transparency bit back in the mask, target still 2): the retry and
        // the give-up still come, so the warn lines name what holds it.
        let other_gate = CopyRead { mask: 0x496, ..held };
        assert!(!still_hidden(&other_gate));
        assert_eq!(should_revive(&other_gate, &tried(1, 3100), false, now), Step::Revive);
        assert_eq!(should_revive(&other_gate, &tried(2, 3100), false, now), Step::GiveUp);
        // Two tries: give up once, then nothing for this load.
        assert_eq!(should_revive(&held, &tried(2, 3100), false, now), Step::GiveUp);
        assert_eq!(should_revive(&held, &tried(3, 3100), false, now), Step::Wait);
        // A first try still needs the whole gate (a copy held by another rule is not ours).
        assert_eq!(should_revive(&held, &seen(t0), false, now), Step::Wait);
        // The next load of the same player starts again.
        let next = Seen { loaded_at: Some((t0 + Duration::from_secs(19), 8)), ..tried(3, 3100) };
        assert_eq!(should_revive(&faded(), &next, false, now), Step::Revive);
    }

    #[test]
    fn the_death_mark_comes_from_the_first_sign() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(10);
        // Nothing dead-looking: no mark.
        assert_eq!(death_mark(None, None, None, &Signs::default(), now), None);
        // The copy fading out or its death flag: now.
        let candidate = Signs { candidate: true, ..Signs::default() };
        assert_eq!(death_mark(None, None, None, &candidate, now), Some(now));
        let flag = Signs { death_flag: true, ..Signs::default() };
        assert_eq!(death_mark(None, None, None, &flag, now), Some(now));
        // A fresh watching word: its own time (earlier than this pass).
        let w = now - Duration::from_millis(800);
        let watching = Signs { watching_at: Some(w), candidate: true, ..Signs::default() };
        assert_eq!(death_mark(None, None, None, &watching, now), Some(w));
        // A stale watching word alone is no sign.
        let stale = Signs { watching_at: Some(now - Duration::from_secs(5)), ..Signs::default() };
        assert_eq!(death_mark(None, None, None, &stale, now), None);
        // The first mark stays.
        let first = t0 + Duration::from_secs(1);
        assert_eq!(death_mark(Some(first), None, None, &watching, now), Some(first));
    }

    #[test]
    fn after_a_revive_only_a_new_death_moves_the_mark() {
        let t0 = Instant::now();
        let death = t0 + Duration::from_secs(1);
        let loaded = t0 + Duration::from_secs(10);
        let revived = t0 + Duration::from_secs(12);
        let now = t0 + Duration::from_secs(15);
        // Still (or again) a candidate with the death flag still on: the old mark (the retry may run).
        let held = Signs { candidate: true, death_flag: true, death_flag_before: true, ..Signs::default() };
        assert_eq!(death_mark(Some(death), Some(revived), Some(loaded), &held, now), Some(death));
        // A watching word older than the revive: the old death.
        let old_word = Signs { watching_at: Some(t0 + Duration::from_secs(9)), ..Signs::default() };
        assert_eq!(death_mark(Some(death), Some(revived), Some(loaded), &old_word, now), Some(death));
        // A watching word after the revive: a new death at that word.
        let w = t0 + Duration::from_secs(14);
        let new_word = Signs { watching_at: Some(w), ..Signs::default() };
        assert_eq!(death_mark(Some(death), Some(revived), Some(loaded), &new_word, now), Some(w));
        // The death flag turning on again: a new death now.
        let flag_on = Signs { death_flag: true, death_flag_before: false, ..Signs::default() };
        assert_eq!(death_mark(Some(death), Some(revived), Some(loaded), &flag_on, now), Some(now));
        // A new death already marked stays.
        let later = now + Duration::from_secs(1);
        assert_eq!(death_mark(Some(now), Some(revived), Some(loaded), &flag_on, later), Some(now));
        // With the new mark, the load that was revived no longer counts.
        let s = Seen {
            death_seen_at: Some(w),
            loaded_at: Some((loaded, 7)),
            revived_for_load: Some(7),
            tries: 1,
            tried_at: Some(revived),
            ..Seen::default()
        };
        assert_eq!(should_revive(&faded(), &s, false, now + Duration::from_secs(5)), Step::Wait);
    }

    /// Review of spec 02: a death that was never revived (the copy never failed the gate after the player's load, or
    /// the switch was off) must not date a second death of the same player: that death waits for its own load.
    #[test]
    fn a_second_death_is_not_judged_against_the_older_load() {
        let t0 = Instant::now();
        let first = t0 + Duration::from_secs(1);
        let loaded = t0 + Duration::from_secs(10);
        // The first death's mark stays through the load while nothing new shows (the revive of that load can run).
        let quiet = Signs { death_flag: true, death_flag_before: true, candidate: true, ..Signs::default() };
        assert_eq!(death_mark(Some(first), None, Some(loaded), &quiet, t0 + Duration::from_secs(11)), Some(first));
        // A new watching word after the load: a new death at that word.
        let w = t0 + Duration::from_secs(20);
        let dead_again = Signs { watching_at: Some(w), ..Signs::default() };
        let mark = death_mark(Some(first), None, Some(loaded), &dead_again, t0 + Duration::from_secs(21));
        assert_eq!(mark, Some(w));
        // Its words stop (its respawn load has begun) and the copy is faded: the older load does not count.
        let s = Seen { death_seen_at: mark, loaded_at: Some((loaded, 7)), watching_at: Some(w), ..Seen::default() };
        assert_eq!(should_revive(&faded(), &s, false, t0 + Duration::from_secs(30)), Step::Wait);
        // Its own load word (L8) does.
        let s = Seen { loaded_at: Some((t0 + Duration::from_secs(35), 8)), ..s };
        assert_eq!(should_revive(&faded(), &s, false, t0 + Duration::from_secs(36)), Step::Revive);
        // The death flag turning on after the load is a new death too.
        let flag_on = Signs { death_flag: true, death_flag_before: false, ..Signs::default() };
        let now = t0 + Duration::from_secs(22);
        assert_eq!(death_mark(Some(first), None, Some(loaded), &flag_on, now), Some(now));
    }

    /// Review of spec 02 ("whichever comes first"): a copy first looked at when it already looks dead takes the
    /// player's last watching word as its death, so a load that came after that word still revives it.
    #[test]
    fn a_copy_first_seen_dead_is_dated_by_the_last_word() {
        let t0 = Instant::now();
        let w = t0 + Duration::from_secs(5);
        let now = t0 + Duration::from_secs(12);
        let faded_now = Signs { watching_at: Some(w), death_flag: true, death_flag_before: true, candidate: true };
        let mark = death_mark(None, None, Some(t0 + Duration::from_secs(10)), &faded_now, now);
        assert_eq!(mark, Some(w));
        let s = Seen { death_seen_at: mark, loaded_at: Some((t0 + Duration::from_secs(10), 7)), watching_at: Some(w), ..Seen::default() };
        assert_eq!(should_revive(&faded(), &s, false, now), Step::Revive);
        // A word after the last load (its new load still running): the revive waits for the next load word.
        let late = t0 + Duration::from_secs(11);
        let mark = death_mark(None, None, Some(t0 + Duration::from_secs(10)), &Signs { watching_at: Some(late), ..faded_now }, now + Duration::from_secs(3));
        assert_eq!(mark, Some(late));
        let s = Seen { death_seen_at: mark, ..s };
        assert_eq!(should_revive(&faded(), &s, false, now + Duration::from_secs(3)), Step::Wait);
        // A word older than WORD_MEMORY is no sign of this death: now.
        let later = w + WORD_MEMORY + Duration::from_secs(1);
        assert_eq!(death_mark(None, None, None, &faded_now, later), Some(later));
        // No sign at all: no mark, whatever the last word.
        assert_eq!(death_mark(None, None, None, &Signs { watching_at: Some(w), ..Signs::default() }, now), None);
    }

    /// Spec 09: the after lines at +1 and +3 s (build 23), and +10 s with `revive_watch` on.
    #[test]
    fn after_lines_at_1_3_10() {
        assert_eq!(after_secs(true), &[1, 3, 10]);
        assert_eq!(after_secs(false), &[1, 3]);
        assert!(after_secs(true).iter().filter(|s| after_is_probe(**s)).eq([10].iter()));
        assert!(watch_due(Duration::from_secs(10)));
        assert!(!watch_due(Duration::from_millis(10_001)));
    }

    /// Spec 09: the latch set again within 3 s of a revive warns once; a latch never seen clear, an unread one or one
    /// set after 3 s does not.
    #[test]
    fn re_death_warn_once_within_3_s() {
        let ms = Duration::from_millis;
        // The revive cleared it: set again at 400 ms warns, once.
        let mut w = Watch::new(true);
        assert!(!re_death_seen(&mut w, Some(false), ms(16)));
        assert!(re_death_seen(&mut w, Some(true), ms(400)));
        assert!(!re_death_seen(&mut w, Some(true), ms(420)));
        assert!(!re_death_seen(&mut w, Some(false), ms(500)));
        assert!(!re_death_seen(&mut w, Some(true), ms(600)), "one warning per revive");
        // Nothing written (switch off): the latch still set from the death is no new death until it read clear.
        let mut w = Watch::new(false);
        assert!(!re_death_seen(&mut w, Some(true), ms(16)));
        assert!(!re_death_seen(&mut w, None, ms(32)));
        assert!(!re_death_seen(&mut w, Some(false), ms(48)));
        assert!(re_death_seen(&mut w, Some(true), ms(64)));
        // After the window: no warning.
        let mut w = Watch::new(true);
        assert!(!re_death_seen(&mut w, Some(true), ms(3001)));
        assert!(re_death_seen(&mut w, Some(true), ms(3000)), "3 s itself is inside");
    }

    /// docs/plans/2026-12-08/13 decision 5: "died again" only with HP 0 or a death animation.
    #[test]
    fn died_again_needs_hp_0_or_a_death_animation() {
        let ms = Duration::from_millis;
        // Build 24's case: latch set again 85 ms after the revive, anim 13020120, HP 522: no warning, one note.
        let mut w = Watch::new(true);
        assert_eq!(re_death_step(&mut w, Some(true), ms(85), 522, 13_020_120), ReDeath::LatchOnly);
        assert_eq!(re_death_step(&mut w, Some(true), ms(100), 522, 13_020_120), ReDeath::Nothing, "noted once");
        // A real death later in the window still warns, once.
        assert_eq!(re_death_step(&mut w, Some(true), ms(900), 0, 18_002), ReDeath::Died);
        assert_eq!(re_death_step(&mut w, Some(true), ms(950), 0, 18_002), ReDeath::Nothing);
        // A death animation at HP above 0 (the HP not synced yet) counts.
        let mut w = Watch::new(true);
        assert_eq!(re_death_step(&mut w, Some(true), ms(200), 300, 18_032), ReDeath::Died);
        // HP 0 counts with any animation.
        let mut w = Watch::new(true);
        assert_eq!(re_death_step(&mut w, Some(true), ms(200), 0, 63_000), ReDeath::Died);
        // The latch must read clear first, and the window holds.
        let mut w = Watch::new(false);
        assert_eq!(re_death_step(&mut w, Some(true), ms(16), 0, 18_002), ReDeath::Nothing);
        assert_eq!(re_death_step(&mut w, Some(false), ms(32), 0, 18_002), ReDeath::Nothing);
        assert_eq!(re_death_step(&mut w, Some(true), ms(48), 0, 18_002), ReDeath::Died);
        let mut w = Watch::new(true);
        assert_eq!(re_death_step(&mut w, Some(true), ms(3_001), 0, 18_002), ReDeath::Nothing);
        assert_eq!(re_death_step(&mut w, None, ms(10), 0, 18_002), ReDeath::Nothing);
        // The death group.
        assert!(is_death_anim(18_000) && is_death_anim(18_999) && is_death_anim(1_018_002));
        assert!(!is_death_anim(17_999) && !is_death_anim(19_000) && !is_death_anim(13_020_120) && !is_death_anim(-1));
    }

    /// Spec 09: the revived window logs the first animation and every change for 10 s, at most 40 per revive.
    #[test]
    fn revived_window_logs_each_change_for_10_s() {
        let ms = Duration::from_millis;
        let mut w = Watch::new(true);
        assert!(revived_anim(&mut w, 18060, ms(16)), "the first read is logged (a frozen death clip shows here)");
        assert!(!revived_anim(&mut w, 18060, ms(32)));
        assert!(revived_anim(&mut w, 10004050, ms(48)));
        assert!(revived_anim(&mut w, 63000, ms(9_900)));
        assert!(!revived_anim(&mut w, 10000000, ms(10_001)), "the window is over");
        // The cap: 40 lines, then quiet, and a change past the cap is remembered.
        let mut w = Watch::new(true);
        let written = (0..50).filter(|i| revived_anim(&mut w, *i, ms(100))).count();
        assert_eq!(written as u32, REVIVED_LINES);
        assert_eq!(w.last_anim, Some(49));
    }
}
