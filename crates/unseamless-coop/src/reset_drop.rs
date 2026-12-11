//! docs/plans/2026-12-11/01-reset-bound-drop.md (live switch `reset_drop_guard`, PORT item 186): a member disconnect
//! right after this game's world reset, and the world resets after it. The rules are in
//! `unseamless_core::reset_drop`; this module keeps the last reset, arms the guard and answers the reset paths
//! (solo_rules' rest resets, instant_join's reset).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use unseamless_core::reset_drop;

/// This game's last world reset (net_watch's monotonic ms; 0 none) and its reason.
static LAST_RESET_MS: AtomicU64 = AtomicU64::new(0);
static LAST_RESET_WHY: Mutex<String> = Mutex::new(String::new());
/// A reset-bound drop was seen this run.
static ARMED: AtomicBool = AtomicBool::new(false);
/// Resets skipped (for the lines' cap) and whether the player was told.
static SKIPPED: AtomicU32 = AtomicU32::new(0);
static TOLD: AtomicBool = AtomicBool::new(false);
const SKIP_LINES_MAX: u32 = 30;

/// A world reset is about to run on this game (game thread): when, and why (both reset paths call this).
pub(crate) fn note_reset(why: &str) {
    LAST_RESET_MS.store(crate::net_watch::mono_ms().max(1), Ordering::Relaxed);
    if let Ok(mut w) = LAST_RESET_WHY.try_lock() {
        w.clear();
        w.push_str(why);
    }
    if partner_present() {
        // The 5 s around this reset (network tick gaps, packet gaps, Steam's queue), as the instant join's reset has.
        crate::net_watch::watch_reset(why);
    }
}

fn last_reset() -> Option<u64> {
    let at = LAST_RESET_MS.load(Ordering::Relaxed);
    (at != 0).then_some(at)
}

/// session_probe, for each member-disconnected line (game thread): the text that line gets ("" when no reset came
/// before it); a reset-bound one arms the guard.
pub(crate) fn on_member_disconnected(at_ms: u64) -> String {
    let Some(reset) = last_reset() else { return String::new() };
    let why = LAST_RESET_WHY.try_lock().map(|w| w.clone()).unwrap_or_default();
    let Some(after) = reset_drop::bound_to_reset(Some(reset), at_ms) else {
        return format!(", last world reset {} ms before ({why})", at_ms.saturating_sub(reset));
    };
    if crate::solo_rules::live_reset_drop_guard() && !ARMED.swap(true, Ordering::Relaxed) {
        log::warn!(
            "reset_drop: a member disconnected {after} ms after this game's world reset ({why}) - from now on (until the game closes) no world reset runs while another player is in this session (switch reset_drop_guard)"
        );
    }
    format!(", {after} ms after this game's world reset ({why}): reset-bound")
}

/// Whether another player is in this game's session now.
fn partner_present() -> bool {
    crate::boss_clear::session_manager().is_some_and(|sm| crate::boss_clear::session_entries(sm).len() > 1)
}

/// Whether the world reset `why` is skipped now (game thread; said in a line, and once on screen).
pub(crate) fn skip(why: &str) -> bool {
    let armed = ARMED.load(Ordering::Relaxed);
    if !reset_drop::skip_reset(crate::solo_rules::live_reset_drop_guard(), armed, armed && partner_present()) {
        return false;
    }
    if SKIPPED.fetch_add(1, Ordering::Relaxed) < SKIP_LINES_MAX {
        log::info!("reset_drop: world reset skipped ({why}) - a reset dropped a player earlier this run, and another player is in the session");
    }
    if !TOLD.swap(true, Ordering::Relaxed) {
        crate::coop_messages::show("Resting no longer resets enemies while you play together, to keep everyone connected.");
    }
    true
}
