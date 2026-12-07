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

/// How many loads this game has finished (bumped on the frame its player becomes active).
pub fn seq() -> u32 {
    SEQ.load(Ordering::Relaxed)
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
    } else if !active {
        ACTIVE.store(false, Ordering::Relaxed);
    }
}
