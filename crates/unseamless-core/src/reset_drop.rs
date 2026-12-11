//! docs/plans/2026-12-11/01-reset-bound-drop.md (live switch `reset_drop_guard`, PORT item 186): a partner dropped
//! right after a world reset, and the world resets after that (pure decisions).
//!
//! Build 27's loop after Godrick: every host world reset with the guest in the session (a guest's rest, the host's
//! rest, the instant join's reset) was followed 170-330 ms later by the game's own "member disconnected" on both
//! games (caller rva 0x2641606), then "A connection error occurred". Before that kill the same resets passed. What in
//! the reset ends the member is not known. Here: a member disconnect that comes within [`BOUND_WINDOW_MS`] of this
//! game's last world reset counts as reset-bound; after one, this game runs no world reset while another player is
//! in its session (until the game closes), so a rejoin is not dropped by the next reset.

/// A member disconnect this soon after a world reset counts as bound to it. Live (build 27): 170-330 ms, five times.
pub const BOUND_WINDOW_MS: u64 = 1_000;

/// How long after a world reset (ms) a member disconnect at `at_ms` came, when it counts as reset-bound:
/// `reset_at_ms` is this game's last world reset (`None`: none yet).
pub fn bound_to_reset(reset_at_ms: Option<u64>, at_ms: u64) -> Option<u64> {
    let reset = reset_at_ms?;
    let after = at_ms.checked_sub(reset)?;
    (after <= BOUND_WINDOW_MS).then_some(after)
}

/// Whether a world reset is skipped: the switch on, a reset-bound drop seen this run, and another player in this
/// game's session (alone, the reset cannot drop anyone and runs as before).
pub fn skip_reset(switch_on: bool, armed: bool, partner_present: bool) -> bool {
    switch_on && armed && partner_present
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
    fn only_an_armed_switch_with_a_partner_skips() {
        assert!(skip_reset(true, true, true));
        assert!(!skip_reset(false, true, true), "switch off: build 27");
        assert!(!skip_reset(true, false, true), "no reset-bound drop yet");
        assert!(!skip_reset(true, true, false), "alone");
    }
}
