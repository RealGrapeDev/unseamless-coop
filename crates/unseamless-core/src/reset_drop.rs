//! docs/plans/2026-12-11/01-reset-bound-drop.md (live switch `reset_drop_guard`, PORT item 186): a partner dropped
//! right after a world reset, and the world resets after that (pure decisions).
//!
//! Build 27's loop after Godrick: every host world reset with the guest in the session (a guest's rest, the host's
//! rest, the instant join's reset) was followed 170-330 ms later by the game's own "member disconnected" on both
//! games (caller rva 0x2641606), then "A connection error occurred". About twelve resets with the guest in the
//! session passed without a drop before Godrick's kill; after it, four of four dropped. What in the reset ends the
//! member is not known. Here: a member disconnect that comes within [`BOUND_WINDOW_MS`] of this game's last world
//! reset counts as reset-bound and arms the guard for the partner that was in the session at that reset; after it,
//! the host runs no world reset while that partner is in its session (until the game closes), so a rejoin is not
//! dropped by the next reset. A guest never skips its own resets (its instant join's, its follow of the host's):
//! all five drops came after a host reset, and a guest that skipped would keep a world its host has reset.
//!
//! Revised after review (2026-12-12): host-only, armed per partner (not for any partner), the deferred reset path
//! checked too.

/// A member disconnect this soon after a world reset counts as bound to it. Live (build 27): 170-330 ms, five times.
pub const BOUND_WINDOW_MS: u64 = 1_000;

/// How long after a world reset (ms) a member disconnect at `at_ms` came, when it counts as reset-bound:
/// `reset_at_ms` is this game's last world reset (`None`: none yet).
pub fn bound_to_reset(reset_at_ms: Option<u64>, at_ms: u64) -> Option<u64> {
    let reset = reset_at_ms?;
    let after = at_ms.checked_sub(reset)?;
    (after <= BOUND_WINDOW_MS).then_some(after)
}

/// The partner key armed when the partner at the reset is not known (no link read): any partner then counts.
pub const ANY_PARTNER: u64 = 0;

/// Whether the partners in the session now include one the guard was armed for (`armed`: the partners whose
/// reset-bound drop was seen this run; [`ANY_PARTNER`] counts for every partner present). A partner present whose
/// key is not known ([`ANY_PARTNER`] in `present`: the link is down) matches any armed partner, the safe side.
pub fn armed_for(armed: &[u64], present: &[u64]) -> bool {
    !present.is_empty()
        && !armed.is_empty()
        && (present.contains(&ANY_PARTNER) || armed.iter().any(|a| *a == ANY_PARTNER || present.contains(a)))
}

/// The key to arm for a reset-bound drop: the partner linked at the reset, or [`ANY_PARTNER`] when none was read.
pub fn arm_key(partner_at_reset: Option<u64>) -> u64 {
    partner_at_reset.filter(|p| *p != ANY_PARTNER).unwrap_or(ANY_PARTNER)
}

/// Whether a world reset is skipped: the switch on, this game the host, and a partner in the session whose
/// reset-bound drop was seen this run (alone, the reset cannot drop anyone and runs as before).
pub fn skip_reset(switch_on: bool, host: bool, armed_partner_present: bool) -> bool {
    switch_on && host && armed_partner_present
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build 27's five drops: 310, 169, 188, 179 and 185 ms after the reset.
    #[test]
    fn build_27s_drops_are_bound() {
        for (reset, drop) in [(1_000u64, 1_310u64), (5_000, 5_169), (9_000, 9_188), (12_000, 12_179), (20_000, 20_185)] {
            assert_eq!(bound_to_reset(Some(reset), drop), Some(drop - reset));
        }
    }

    #[test]
    fn a_late_early_or_resetless_drop_is_not_bound() {
        assert_eq!(bound_to_reset(None, 5_000), None);
        assert_eq!(bound_to_reset(Some(1_000), 2_001), None, "over the window");
        assert_eq!(bound_to_reset(Some(1_000), 2_000), Some(1_000), "the window's edge counts");
        assert_eq!(bound_to_reset(Some(3_000), 2_000), None, "a disconnect before the reset");
    }

    #[test]
    fn only_an_armed_host_switch_with_that_partner_skips() {
        assert!(skip_reset(true, true, true));
        assert!(!skip_reset(false, true, true), "switch off: build 27");
        assert!(!skip_reset(true, true, false), "no armed partner present");
    }

    #[test]
    fn a_guest_never_skips() {
        assert!(!skip_reset(true, false, true));
        assert!(!skip_reset(true, false, false));
    }

    #[test]
    fn arming_is_per_partner() {
        let armed = [arm_key(Some(7))];
        assert!(armed_for(&armed, &[7]), "the partner that dropped");
        assert!(armed_for(&armed, &[3, 7]), "with another guest too");
        assert!(!armed_for(&armed, &[3]), "another partner joins: resets run");
        assert!(!armed_for(&armed, &[]), "alone");
        assert!(!armed_for(&[], &[7]), "nothing armed");
    }

    #[test]
    fn an_unknown_partner_arms_for_any() {
        assert_eq!(arm_key(None), ANY_PARTNER);
        assert_eq!(arm_key(Some(ANY_PARTNER)), ANY_PARTNER);
        assert!(armed_for(&[arm_key(None)], &[3]));
        assert!(!armed_for(&[arm_key(None)], &[]), "still not alone");
    }

    #[test]
    fn a_present_partner_of_unknown_key_matches_any_armed() {
        assert!(armed_for(&[7], &[ANY_PARTNER]));
        assert!(!armed_for(&[], &[ANY_PARTNER]), "nothing armed");
    }

    /// The arming is kept by the caller for the run: a session closed and reopened with the same partner is still armed.
    #[test]
    fn arming_survives_a_session_reopen() {
        let mut armed: Vec<u64> = Vec::new();
        armed.push(arm_key(Some(7)));
        // The session closes (nobody present), then the same partner joins again.
        assert!(!armed_for(&armed, &[]));
        assert!(armed_for(&armed, &[7]));
    }

    #[test]
    fn an_unbound_drop_never_arms() {
        // The caller arms only when bound_to_reset answers Some.
        assert_eq!(bound_to_reset(Some(1_000), 2_500), None);
        assert_eq!(bound_to_reset(None, 2_500), None);
    }
}
