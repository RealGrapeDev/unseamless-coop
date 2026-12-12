//! docs/plans/2026-12-11/01-reset-bound-drop.md (live switch `reset_drop_guard`, PORT item 186): a member disconnect
//! right after this game's world reset, and the world resets after it. The rules are in
//! `unseamless_core::reset_drop`; this module keeps the last reset, arms the guard per partner and answers the reset
//! paths (solo_rules' rest resets and its deferred reset, instant_join's reset).
//!
//! Revised after review (2026-12-12): only the host skips (a guest's own reset always runs); the guard is armed for
//! the partner that was linked at the reset that dropped (kept for the run, across session reopens); the host tells
//! its guests when it skips a reset; and a probe lists the progress words this game sent between the reset and the
//! drop, with the link state, to look for what in the reset ends the member.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use unseamless_core::reset_drop;

/// `Progress` kind (append-only, plan 2026-12-11/01 revised): the host skipped a world reset because of the guard
/// (`id` unused, `who` the host's name). A guest shows the same on-screen line once. An older build logs it as unknown.
pub(crate) const KIND_RESET_SKIPPED: u8 = 80;

/// This game's last world reset (net_watch's monotonic ms; 0 none), its reason and the partner linked at it.
static LAST_RESET_MS: AtomicU64 = AtomicU64::new(0);
static LAST_RESET_WHY: Mutex<String> = Mutex::new(String::new());
static LAST_RESET_PEER: AtomicU64 = AtomicU64::new(0);
/// The partners a reset-bound drop was seen for this run ([`reset_drop::ANY_PARTNER`]: not known).
static ARMED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// Resets skipped (for the lines' cap) and whether the player was told.
static SKIPPED: AtomicU32 = AtomicU32::new(0);
static TOLD: AtomicBool = AtomicBool::new(false);
const SKIP_LINES_MAX: u32 = 30;
/// Probe: the progress kinds this game queued in the second after its last reset with a partner present.
static SENT_AFTER_RESET: Mutex<Vec<(u64, u8)>> = Mutex::new(Vec::new());
const SENT_MAX: usize = 32;

const SKIP_TEXT: &str = "Enemies no longer come back when you rest while you play together, to keep everyone connected.";

/// A world reset is about to run on this game (game thread): when, and why (every reset path calls this).
pub(crate) fn note_reset(why: &str) {
    LAST_RESET_MS.store(crate::net_watch::mono_ms().max(1), Ordering::Relaxed);
    LAST_RESET_PEER.store(crate::coop::linked_peer().unwrap_or(reset_drop::ANY_PARTNER), Ordering::Relaxed);
    if let Ok(mut w) = LAST_RESET_WHY.try_lock() {
        w.clear();
        w.push_str(why);
    }
    if let Ok(mut s) = SENT_AFTER_RESET.try_lock() {
        s.clear();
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

/// progress::report: a word queued for the other games (probe; kept for the second after a reset only).
pub(crate) fn note_sent(kind: u8) {
    let Some(reset) = last_reset() else { return };
    let after = crate::net_watch::mono_ms().saturating_sub(reset);
    if after > reset_drop::BOUND_WINDOW_MS {
        return;
    }
    if let Ok(mut s) = SENT_AFTER_RESET.try_lock()
        && s.len() < SENT_MAX
    {
        s.push((after, kind));
    }
}

/// The probe's text: the words queued between the reset and `upto_ms` after it.
fn sent_text(upto_ms: u64) -> String {
    let words: Vec<String> = SENT_AFTER_RESET
        .try_lock()
        .map(|s| s.iter().filter(|(at, _)| *at <= upto_ms).map(|(at, k)| format!("{k}@{at}")).collect())
        .unwrap_or_default();
    if words.is_empty() { "none".into() } else { words.join(" ") }
}

/// session_probe, for each member-disconnected line (game thread): the text that line gets ("" when no reset came
/// before it); a reset-bound one arms the guard for the partner linked at that reset.
pub(crate) fn on_member_disconnected(at_ms: u64) -> String {
    let Some(reset) = last_reset() else { return String::new() };
    let why = LAST_RESET_WHY.try_lock().map(|w| w.clone()).unwrap_or_default();
    let Some(after) = reset_drop::bound_to_reset(Some(reset), at_ms) else {
        return format!(", last world reset {} ms before ({why})", at_ms.saturating_sub(reset));
    };
    let key = reset_drop::arm_key(Some(LAST_RESET_PEER.load(Ordering::Relaxed)));
    log::info!(
        "reset_drop: probe - words queued after the reset: {}; link now {}; this game {}",
        sent_text(after),
        if crate::coop::is_linked() { "up" } else { "down" },
        if crate::solo_rules::is_host() { "hosts" } else { "is a guest" }
    );
    if crate::solo_rules::live_reset_drop_guard()
        && let Ok(mut armed) = ARMED.lock()
        && !armed.contains(&key)
    {
        armed.push(key);
        log::warn!(
            "reset_drop: a member disconnected {after} ms after this game's world reset ({why}) - from now on (until the game closes) the host runs no world reset while that partner ({}) is in the session (switch reset_drop_guard)",
            if key == reset_drop::ANY_PARTNER { "not known, so any partner" } else { "the linked one" }
        );
    }
    format!(", {after} ms after this game's world reset ({why}): reset-bound")
}

/// Whether another player is in this game's session now.
fn partner_present() -> bool {
    crate::boss_clear::session_manager().is_some_and(|sm| crate::boss_clear::session_entries(sm).len() > 1)
}

/// The partners in this game's session now, by key (none when alone; [`reset_drop::ANY_PARTNER`] when one is there
/// but the link has not named it).
fn present_keys() -> Vec<u64> {
    if !partner_present() {
        return Vec::new();
    }
    vec![crate::coop::linked_peer().unwrap_or(reset_drop::ANY_PARTNER)]
}

/// Whether the world reset `why` is skipped now (game thread; said in a line, once on screen, and to the guests).
/// Only the host skips: a guest's own reset always runs.
pub(crate) fn skip(why: &str) -> bool {
    let armed_present = ARMED.lock().map(|a| reset_drop::armed_for(&a, &present_keys())).unwrap_or(false);
    if !reset_drop::skip_reset(crate::solo_rules::live_reset_drop_guard(), crate::solo_rules::is_host(), armed_present) {
        return false;
    }
    if SKIPPED.fetch_add(1, Ordering::Relaxed) < SKIP_LINES_MAX {
        log::info!(
            "reset_drop: world reset skipped ({why}) - a reset dropped this partner earlier this run, and it is in the session"
        );
        crate::progress::report(KIND_RESET_SKIPPED, 0, crate::flag_sync::own_name());
    }
    if !TOLD.swap(true, Ordering::Relaxed) {
        crate::coop_messages::show(SKIP_TEXT);
    }
    true
}

/// flag_sync: the host skipped a reset (a guest shows the line once).
pub(crate) fn on_reset_skipped() {
    if crate::solo_rules::is_host() {
        return;
    }
    if !TOLD.swap(true, Ordering::Relaxed) {
        log::info!("reset_drop: the host skipped a world reset - a reset dropped a player earlier this run");
        crate::coop_messages::show(SKIP_TEXT);
    }
}
