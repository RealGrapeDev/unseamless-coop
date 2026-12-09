//! Fork (2026-12-02): the moment this game finished loading a world (its player became active again
//! after a load, a reload, a warp or a respawn). Owner: "We should be finding the correct moments to
//! update / fix any values we set rather than spamming them." Modules that must act once after a load
//! (rebuilding other players, the guest's multiplay role, a guest's flags kept for its own world) compare
//! [`seq`] with the last value they acted on instead of polling on a timer.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eldenring::cs::WorldChrMan;
use fromsoftware_shared::Subclass;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU32 = AtomicU32::new(0);
/// Review of docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md: the session roster's changes as this game saw
/// them (combat_caps' roster read, once a second in the world).
static ROSTER_EPOCH: AtomicU32 = AtomicU32::new(0);

/// How many loads this game has finished (bumped on the frame its player becomes active).
pub fn seq() -> u32 {
    SEQ.load(Ordering::Relaxed)
}

/// Whether this game's player was active at this frame's [`tick`] (false during a load, a reload or a respawn):
/// world_mirror.rs trusts its learned flag heap only while it is (spec 2026-12-08/10 review).
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// A member joined or left this game's session (combat_caps, game thread).
pub fn roster_changed() {
    ROSTER_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// The scope of the per-key log budgets (`log_budgets`, spec 2026-12-08/14): a new load, or a member joining or leaving
/// the session. The host can stay in one load through a guest's join, instant leave and rejoin in place; each of those
/// starts the budgets over, so the rejoin's flag lines are written again.
pub fn log_scope() -> u64 {
    log_scope_of(seq(), ROSTER_EPOCH.load(Ordering::Relaxed))
}

/// [`log_scope`] from its two counters (pure).
fn log_scope_of(seq: u32, roster: u32) -> u64 {
    (u64::from(seq) << 32) | u64::from(roster)
}

/// A world change with no load (instant_leave.rs: a guest back in its own world in place): the modules that act once
/// per load act now.
pub fn bump(why: &str) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    log::info!("world_load: a world change without a load (#{n}): {why}");
}

/// Every frame on the game thread, before the modules that read [`seq`].
pub fn tick() {
    let active = crate::sdk::with_instance::<WorldChrMan, _>(|w| {
        w.main_player.as_ref().is_some_and(|p| p.superclass().chr_flags1c8.is_active())
    })
    .unwrap_or(false);
    if active && !ACTIVE.swap(true, Ordering::Relaxed) {
        let n = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        log::info!("world_load: this game finished loading (#{n})");
        // The grace probe's control (docs/plans/2026-12-06/12-grace-after-leave-probe.md): an own-world load end, out
        // of a session only (live switch `leave_watch`, log only).
        crate::leave_watch::arm(crate::leave_watch::Arm::Load);
    } else if !active && ACTIVE.swap(false, Ordering::Relaxed) {
        // A load starts (spec 2026-12-09b/11, PORT item 180): common event 0's client-load arm ends with its load.
        crate::solo_rules::story_load_started();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review of spec 2026-12-08/14: the log budgets' scope moves on a load and on a roster change, and never repeats.
    #[test]
    fn the_log_scope_moves_on_a_load_or_a_roster_change() {
        let a = log_scope_of(16, 0);
        assert_ne!(a, log_scope_of(16, 1), "a guest left in place");
        assert_ne!(log_scope_of(16, 1), log_scope_of(16, 2), "and rejoined");
        assert_ne!(a, log_scope_of(17, 0), "a load");
        assert_ne!(log_scope_of(1, 0), log_scope_of(0, 1));
    }
}
