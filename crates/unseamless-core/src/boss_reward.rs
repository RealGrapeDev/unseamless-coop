//! docs/plans/2026-12-11/03-guest-boss-reward.md (live switches `helper_reward_veto` and `boss_reward_after_load`, PORT
//! items 188 and 189): a guest's boss reward (pure decisions).
//!
//! Build 27 at Margit and at Godrick, on the guest: the host's reward copy was awarded 0.05 s after the kill and its
//! item-get queue then stayed "waiting" (presses did nothing) until the guest's next load; 5 s after the kill the
//! game's reward handler (return address rva 0x5f046e, award mode 6) added lot 5410, the helper's reward (the Rune
//! Arc the guest saw), to the same stuck queue. A guest in a co-op session is not a summoned helper: the helper's
//! reward is not given, and the boss reward copy waits for the guest's next load (where the queue was seen to work)
//! or [`AFTER_DEFEAT_MAX`].

use std::time::Duration;

/// The return address of the game's helper reward award (the boss reward handler's call of the lot award).
pub const HELPER_REWARD_RET_RVA: usize = 0x5f_046e;
/// The award mode the helper reward is given with (r8 of the lot award).
pub const HELPER_REWARD_MODE: u32 = 6;
/// A reward copy waits this long after the guest's boss defeat at most (no load came: it is given then).
pub const AFTER_DEFEAT_MAX: Duration = Duration::from_secs(60);
/// After the load ended, the copy waits this much more (the world settles; the queue's first frames).
pub const AFTER_LOAD: Duration = Duration::from_secs(2);

/// Whether this award is the helper's reward on a guest and is not given: the switch on, a guest in a session, the
/// reward handler's call (its return address) and its mode.
pub fn helper_reward_vetoed(switch_on: bool, guest_in_session: bool, ret_rva: usize, mode: u32) -> bool {
    switch_on && guest_in_session && ret_rva == HELPER_REWARD_RET_RVA && mode == HELPER_REWARD_MODE
}

/// Whether a boss reward copy waits on a guest now. `since_defeat`: time since this game's last boss defeat (None:
/// none this run); `load_ended_since_defeat`: how long ago a load that started after that defeat ended (None: no such
/// load yet).
pub fn reward_waits(switch_on: bool, guest: bool, since_defeat: Option<Duration>, load_ended_since_defeat: Option<Duration>) -> bool {
    if !switch_on || !guest {
        return false;
    }
    let Some(since) = since_defeat else { return false };
    if since >= AFTER_DEFEAT_MAX {
        return false;
    }
    match load_ended_since_defeat {
        Some(after) => after < AFTER_LOAD,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reward_handlers_helper_award_on_a_guest_is_vetoed() {
        assert!(helper_reward_vetoed(true, true, 0x5f046e, 6));
        assert!(!helper_reward_vetoed(false, true, 0x5f046e, 6), "switch off: build 27");
        assert!(!helper_reward_vetoed(true, false, 0x5f046e, 6), "the host, or no session");
        assert!(!helper_reward_vetoed(true, true, 0x56dfed, 6), "an event script's award");
        assert!(!helper_reward_vetoed(true, true, 0x5f046e, 4), "another mode");
    }

    #[test]
    fn a_guests_reward_waits_for_its_load_or_a_minute() {
        let s = Duration::from_secs;
        assert!(reward_waits(true, true, Some(s(1)), None), "right after the kill");
        assert!(reward_waits(true, true, Some(s(20)), Some(Duration::from_millis(500))), "the load just ended");
        assert!(!reward_waits(true, true, Some(s(25)), Some(s(3))), "2 s after the load");
        assert!(!reward_waits(true, true, Some(s(60)), None), "a minute and no load");
        assert!(!reward_waits(true, true, None, None), "no boss defeat this run");
        assert!(!reward_waits(true, false, Some(s(1)), None), "the host");
        assert!(!reward_waits(false, true, Some(s(1)), None), "switch off: build 27");
    }
}
