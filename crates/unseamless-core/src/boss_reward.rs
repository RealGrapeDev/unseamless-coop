//! docs/plans/2026-12-11/03-guest-boss-reward.md (live switches `helper_reward_veto` and `boss_reward_after_load`, PORT
//! items 188 and 189): a guest's boss reward (pure decisions).
//!
//! Build 27 at Margit and at Godrick, on the guest: the host's reward copy was awarded 0.05 s after the kill and its
//! item-get queue then stayed "waiting" (presses did nothing) until the guest's next load; 5 s after the kill the
//! game's reward handler (return address rva 0x5f046e, award mode 6) added lot 5410, the helper's reward (the Rune
//! Arc the guest saw), to the same stuck queue. A guest in a co-op session is not a summoned helper: the helper's
//! reward is not given, and the boss reward copies (event lots, remembrances, NPC gifts) wait for the guest's next load
//! (where the queue was seen to work) or [`AFTER_DEFEAT_MAX`].
//!
//! Revised after review (2026-12-11): one clock (net_watch's monotonic ms) for the defeat and the load's end; the fight
//! holds whatever an earlier defeat says (the second boss of a run); a defeat record that cannot be read this frame, or
//! a defeat counted that the record does not have yet, reads as a defeat just now (hold, never free); the cap is 180 s.

/// The return address of the game's helper reward award (the boss reward handler's call of the lot award).
pub const HELPER_REWARD_RET_RVA: usize = 0x5f_046e;
/// The award mode the helper reward is given with (r8 of the lot award).
pub const HELPER_REWARD_MODE: u32 = 6;
/// A reward copy waits this long after the guest's boss defeat at most (no load ended after it: it is given then, with
/// a line that says so). Build 27's stuck window lasted 21 s (Margit) and 15 s (Godrick).
pub const AFTER_DEFEAT_MAX_MS: u64 = 180_000;
/// After a load that ended after the defeat, the copy waits this much more (the world settles; the queue's first frames).
pub const AFTER_LOAD_MS: u64 = 2_000;

/// Whether this award is the helper's reward on a guest and is not given: the switch on, a guest in a session, the
/// reward handler's call (its return address) and its mode.
pub fn helper_reward_vetoed(switch_on: bool, guest_in_session: bool, ret_rva: usize, mode: u32) -> bool {
    switch_on && guest_in_session && ret_rva == HELPER_REWARD_RET_RVA && mode == HELPER_REWARD_MODE
}

/// A copy another game sent this one, by what it gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CopyKind {
    /// A map treasure (each player picks up its own; never a boss reward).
    Treasure,
    /// An event script's item lot (the host's boss reward: lot 10000 at Margit, 10010 at Godrick).
    EventLot,
    /// A remembrance (lot 10011 at Godrick went first into the stuck queue).
    Remembrance,
    /// An NPC conversation's item lot: the same lot award, so the same item-get queue.
    Gift,
}

/// Whether a copy of this kind waits with the boss reward: every kind given through the lot award (and so through the
/// item-get queue) that can come in the boss's window. Treasures do not (each player picks up its own).
pub fn held_kind(kind: CopyKind) -> bool {
    matches!(kind, CopyKind::EventLot | CopyKind::Remembrance | CopyKind::Gift)
}

/// What this game knows of its last boss defeat, on net_watch's monotonic clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LastDefeat {
    /// None this run.
    None,
    /// Its record is busy this frame, or a defeat was counted that the record does not have yet: read as a defeat just
    /// now (hold, never free).
    Unknown,
    /// At this time (ms).
    At(u64),
}

/// The inputs of [`reward_waits`] on one clock: (ms since the defeat, ms since a load that ended after the defeat
/// ended). `last_load_end_ms`: when this game's last load ended (0: none yet); `loading`: a load is on now (a load that
/// ended before it does not count).
pub fn wait_inputs(defeat: LastDefeat, now_ms: u64, last_load_end_ms: u64, loading: bool) -> (Option<u64>, Option<u64>) {
    match defeat {
        LastDefeat::None => (None, None),
        LastDefeat::Unknown => (Some(0), None),
        LastDefeat::At(at) => {
            let after = (last_load_end_ms > at && !loading).then(|| now_ms.saturating_sub(last_load_end_ms));
            (Some(now_ms.saturating_sub(at)), after)
        }
    }
}

/// Whether a boss reward copy waits on a guest now: while its boss fight is on (whatever an earlier defeat says), or
/// while its last defeat was under [`AFTER_DEFEAT_MAX_MS`] ago and no load that ended after it has been over for
/// [`AFTER_LOAD_MS`]. `since_defeat_ms` None: no defeat this run.
pub fn reward_waits(
    switch_on: bool,
    guest: bool,
    fight_on: bool,
    since_defeat_ms: Option<u64>,
    load_end_after_defeat_ms_ago: Option<u64>,
) -> bool {
    if !switch_on || !guest {
        return false;
    }
    if fight_on {
        return true;
    }
    let Some(since) = since_defeat_ms else { return false };
    since < AFTER_DEFEAT_MAX_MS && !load_end_after_defeat_ms_ago.is_some_and(|ago| ago >= AFTER_LOAD_MS)
}

/// Why held copies go (the release line), when [`reward_waits`] says no more.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Release {
    /// A load that ended after the defeat has been over this long (ms): the case the hold is for.
    Load(u64),
    /// [`AFTER_DEFEAT_MAX_MS`] passed and no load ended after the defeat: the copy may stick as in build 27.
    Cap,
    /// The switch is off, this game is no longer a guest, or there is no defeat to wait on.
    NoHold,
}

/// [`Release`] for the same inputs as [`reward_waits`] (only meaningful when it says no).
pub fn release_reason(switch_on: bool, guest: bool, since_defeat_ms: Option<u64>, load_end_after_defeat_ms_ago: Option<u64>) -> Release {
    match (switch_on && guest, since_defeat_ms, load_end_after_defeat_ms_ago) {
        (true, Some(_), Some(ago)) if ago >= AFTER_LOAD_MS => Release::Load(ago),
        (true, Some(since), _) if since >= AFTER_DEFEAT_MAX_MS => Release::Cap,
        _ => Release::NoHold,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000;

    #[test]
    fn only_the_reward_handlers_helper_award_on_a_guest_is_vetoed() {
        assert!(helper_reward_vetoed(true, true, 0x5f046e, 6));
        assert!(!helper_reward_vetoed(false, true, 0x5f046e, 6), "switch off: build 27");
        assert!(!helper_reward_vetoed(true, false, 0x5f046e, 6), "the host, or no session");
        assert!(!helper_reward_vetoed(true, true, 0x56dfed, 6), "an event script's award");
        assert!(!helper_reward_vetoed(true, true, 0x5f046e, 4), "another mode");
    }

    #[test]
    fn a_guests_reward_waits_for_a_load_after_the_defeat_or_the_cap() {
        assert!(reward_waits(true, true, false, Some(S), None), "right after the kill");
        assert!(reward_waits(true, true, false, Some(20 * S), Some(500)), "the load just ended");
        assert!(!reward_waits(true, true, false, Some(25 * S), Some(3 * S)), "2 s after the load");
        assert!(reward_waits(true, true, false, Some(179 * S), None), "no load yet, under the cap");
        assert!(!reward_waits(true, true, false, Some(180 * S), None), "the cap and no load");
        assert!(!reward_waits(true, true, false, None, None), "no boss defeat this run");
        assert!(!reward_waits(true, false, true, Some(S), None), "the host");
        assert!(!reward_waits(false, true, true, Some(S), None), "switch off: build 27");
        assert!(reward_waits(true, true, true, None, None), "the fight is on, before any defeat");
    }

    #[test]
    fn a_second_boss_fight_holds_whatever_the_first_defeat_says() {
        // Margit beaten 10 minutes ago and a load since: Godrick's fight is on, so a copy in it waits.
        let (since, after) = wait_inputs(LastDefeat::At(0), 600 * S, 30 * S, false);
        assert_eq!((since, after), (Some(600 * S), Some(570 * S)));
        assert!(!reward_waits(true, true, false, since, after), "between the bosses: nothing waits");
        assert!(reward_waits(true, true, true, since, after), "the second fight is on: the stale defeat does not free it");
        // Godrick's defeat recorded at 600 s: the earlier load (ended at 30 s) does not count for it.
        let (since, after) = wait_inputs(LastDefeat::At(600 * S), 610 * S, 30 * S, false);
        assert_eq!(after, None);
        assert!(reward_waits(true, true, false, since, after));
    }

    #[test]
    fn only_a_load_that_ended_after_the_defeat_and_is_over_frees_it() {
        // The load ended before the defeat (the arrival load): it does not count.
        assert_eq!(wait_inputs(LastDefeat::At(100 * S), 105 * S, 50 * S, false), (Some(5 * S), None));
        // The helper-return trip's load ended 21 s after the kill, 2.5 s ago: free.
        let (since, after) = wait_inputs(LastDefeat::At(100 * S), 123_500, 121 * S, false);
        assert_eq!(after, Some(2_500));
        assert!(!reward_waits(true, true, false, since, after));
        assert_eq!(release_reason(true, true, since, after), Release::Load(2_500));
        // A second load is on now: the one that ended does not count while it runs.
        assert_eq!(wait_inputs(LastDefeat::At(100 * S), 130 * S, 121 * S, true).1, None);
    }

    #[test]
    fn an_unreadable_defeat_record_holds() {
        // The record's lock is busy (or the defeat count moved before the record did): a defeat just now.
        let (since, after) = wait_inputs(LastDefeat::Unknown, 500 * S, 400 * S, false);
        assert_eq!((since, after), (Some(0), None));
        assert!(reward_waits(true, true, false, since, after), "busy reads as hold, never as free");
        assert_eq!(wait_inputs(LastDefeat::None, 500 * S, 400 * S, false), (None, None));
    }

    #[test]
    fn the_release_line_names_the_load_or_the_cap() {
        assert_eq!(release_reason(true, true, Some(181 * S), None), Release::Cap);
        assert_eq!(release_reason(true, true, Some(200 * S), Some(3 * S)), Release::Load(3 * S), "a load wins over the cap");
        assert_eq!(release_reason(true, false, Some(S), None), Release::NoHold, "no longer a guest");
        assert_eq!(release_reason(false, true, Some(S), None), Release::NoHold, "switch off");
        assert_eq!(release_reason(true, true, None, None), Release::NoHold);
    }

    #[test]
    fn rewards_remembrances_and_gifts_wait_treasures_do_not() {
        assert!(held_kind(CopyKind::EventLot));
        assert!(held_kind(CopyKind::Remembrance));
        assert!(held_kind(CopyKind::Gift));
        assert!(!held_kind(CopyKind::Treasure));
    }
}
