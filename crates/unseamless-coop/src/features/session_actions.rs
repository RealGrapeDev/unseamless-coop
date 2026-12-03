//! Surfaces session actions the user requested from the overlay menu.
//!
//! The overlay (Present thread) enqueues a [`SessionAction`](unseamless_core::protocol::SessionAction)
//! when a menu row is activated; this feature drains the queue ([`crate::actionq`]) each frame on the
//! game thread and routes it. The lobby-lifecycle verbs (Open World / Join world / Leave world) drive
//! the co-op side-channel + lobby discovery ([`crate::coop`]); the host-only in-world toggles
//! (lock/PvP/…) are still the rig-gated apply layer ahead (rung 3) and toast a placeholder for now.
//!
//! The overlay only enqueues an action when its menu row is *enabled* (gated on Steam-readiness +
//! in-game + session state via [`unseamless_core::menu::SessionContext`]), so this layer trusts the
//! gating and doesn't re-check it.

use unseamless_core::notifications::{DEFAULT_TOAST_SECS, Severity};
use unseamless_core::protocol::SessionAction;

use crate::feature::{Feature, Tick};

#[derive(Default)]
pub struct SessionActionsTick {
    /// The leave key was down last frame (act on the press, not while held).
    leave_key_down: bool,
}

impl SessionActionsTick {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every co-op module's per-frame work (game thread).
    fn module_ticks() {
        // Solo-like rules that switch with the session (no-op unless gameplay.solo_rules installed them).
        crate::solo_rules::tick();
        // Shared progress from the other games (no-op unless flag_sync installed).
        crate::flag_sync::tick();
        // The partner's movement meter (log only).
        crate::partner_motion::tick();
        // The host's "<name> has joined" message.
        crate::coop_messages::tick();
        // Travel together: report trips, and the partner's follow prompt.
        crate::travel::tick();
        // A member whose character went missing in this game's reload is built again.
        crate::rebuild_players::tick();
        // Cutscene logs and the black-screen rescue.
        crate::cutscene_watch::tick();
        // Packets per player, Steam's link state, frame stalls (log only).
        crate::net_watch::tick();
        // Every session message by type (summary; each one while a load is near).
        crate::net_trace::tick();
        // Rune count changes (log; shared runes build on it).
        crate::runes::tick();
        // Endings and the next journey: the host's held request, the guest's follow at home.
        crate::ending::tick();
        // Unique treasures and event rewards: the other players' copies, the ledger seed.
        crate::items_both::tick();
        // The host's graces on a guest's map.
        crate::grace_map::tick();
        // The session items: stamped rows, the give, and a use waiting to run.
        crate::session_items::tick();
        // Boss fights: hold a dead player as a spectator, release on the boss's death / a rest.
        crate::boss_rules::tick();
        // While another player is dead: this player's HUD gauges for its spectator.
        crate::spectate_hud::tick();
        crate::respawn_target::tick();
        // What moves the host moves the guest: moves without a load (cutscenes), a held death following a trip.
        crate::follow_host::tick();
        // A guest's last grace (log, and the fix after its rest).
        crate::grace_watch::tick();
        // The guest's load after a summon (timing logs, the texture cap, the sync nudge).
        crate::join_speed::tick();
        // Another player's character left hidden after a load is shown (once, at the right moment).
        crate::show_players::tick();
        // Another player's Torrent (log; the summon behind a switch).
        crate::horse_watch::tick();
        // The in-place join's blocks and rest (instant_join.rs).
        crate::instant_join::tick();
    }
}

/// Whether this process owns the foreground window (two games run on one PC on the test rig, and
/// `GetAsyncKeyState` is global: only the game in front may act on a key).
pub(crate) fn this_game_in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain Win32 queries with no pointers kept; `pid` is a local out-parameter.
    unsafe {
        let window = GetForegroundWindow();
        if window.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        pid == std::process::id()
    }
}

/// Fork (2026-12-01): leave the co-op session on purpose (`gameplay.leave_session_key`). Lets the
/// game's own `leave_session` through stay_connected's gate once, calls it on the live session manager
/// (game thread), and drops the mod's side channel so the join driver does not join again; the game
/// then lets "Quit Game" be used without Alt+F4.
pub(crate) fn leave_session_now() {
    let Some(manager) = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
        s as *const eldenring::cs::CSSessionManager as usize
    }) else {
        log::warn!("leave-session key: no session manager yet");
        return;
    };
    let lobby = crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    log::info!("leave-session key: leaving the co-op session (lobby state {lobby:?})");
    crate::session_probe::stop_joining();
    crate::stay_connected::allow_next_leave();
    let base = match unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleA(windows::core::PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("leave-session key: GetModuleHandle(NULL) failed: {e}");
            return;
        }
    };
    type LeaveSession = unsafe extern "system" fn(usize);
    // SAFETY: `leave_session` (`0x140cb1560`, charted and byte-checked by stay_connected's install) takes
    // the CSSessionManager; this runs on the game thread (feature tick), where the game calls it too.
    let leave: LeaveSession =
        unsafe { std::mem::transmute::<usize, LeaveSession>(base + crate::stay_connected::LEAVE_SESSION_OFFSET) };
    unsafe { leave(manager) };
    crate::coop::leave();
    crate::notify::with_mut(|n| n.toast(Severity::Info, "Left the co-op session".to_string(), DEFAULT_TOAST_SECS));
}

impl Feature for SessionActionsTick {
    fn name(&self) -> &'static str {
        "session-actions"
    }

    // Default phase (`FrameBegin`): runs every frame, including at menus/title where the overlay is
    // usable. Registered after `notifications` (the ager), so toasts it pushes age from next frame.

    fn on_frame(&mut self, _tick: Tick) {
        // The moment this game finished loading (read by the modules below).
        crate::world_load::tick();
        // The co-op modules below exist only when gameplay.solo_rules installed them.
        if crate::solo_rules::modules_installed() {
            Self::module_ticks();
        }
        // The leave key: act once per press, only in the game window in front.
        let key = crate::state::with(|c| unseamless_core::config::function_key_code(&c.gameplay.leave_session_key));
        if let Some(vk) = key {
            // SAFETY: a plain Win32 key-state query.
            let down = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) } as u16
                & 0x8000
                != 0;
            if down && !self.leave_key_down && this_game_in_front() {
                leave_session_now();
            }
            self.leave_key_down = down;
        }
        for action in crate::actionq::drain() {
            log::info!("menu requested session action {action:?}");
            match action {
                // Lobby lifecycle: start hosting / joining (reading the live config for the password),
                // or tear the session down. The co-op driver owns the progress banners + result toasts.
                SessionAction::OpenWorld => crate::coop::host(&crate::state::snapshot()),
                SessionAction::JoinWorld => crate::coop::join(&crate::state::snapshot()),
                SessionAction::LeaveWorld => crate::coop::leave(),
                // In-world toggles (host-only) are the rung-3 apply layer still ahead.
                SessionAction::LockWorld
                | SessionAction::UnlockWorld
                | SessionAction::TogglePvp
                | SessionAction::TogglePvpTeams
                | SessionAction::ToggleFriendlyFire => {
                    crate::notify::with_mut(|n| {
                        n.toast(
                            Severity::Info,
                            format!("{} (not wired up yet)", action.label()),
                            DEFAULT_TOAST_SECS,
                        )
                    });
                }
            }
        }
    }
}
