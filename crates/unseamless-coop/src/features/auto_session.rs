//! Config-driven **auto-start** of a co-op session — the headless equivalent of the overlay's Open
//! World / Join world actions. With `[debug] auto_session = "host" | "join"`, this fires the matching
//! [`crate::coop`] action as soon as Steam networking is ready and we're in gameplay, with no overlay
//! interaction, and again after a failed attempt or a dropped session (fork, 2026-11-30: a join that
//! starts before the host's world is open gives up after 20 s, so one shot often missed). It exists for a machine that can't use the overlay (e.g. the hudhook DX12
//! present-hook crashing on some native-Windows GPUs): set `[debug] overlay = false` + an
//! `auto_session`, and the machine still connects. `off` (the default) registers nothing.
//!
//! It gates on exactly the same preconditions the overlay menu uses to *enable* Open/Join (Steam
//! networking ready, in gameplay, and not already in a session), so it can't fire `host`/`join` before
//! they'd work. The derived-role rig guide composes with it: `auto_session` sets the lobby intent the
//! guide's connect step reads, so a guide on the *host* machine still derives `Host` from the
//! auto-triggered Open World.

use std::time::{Duration, Instant};

use eldenring::cs::CSTaskGroupIndex;
use unseamless_core::config::{AutoSession, Config};

use unseamless_core::notifications::{DEFAULT_TOAST_SECS, Severity};

use crate::feature::{Feature, Tick};

/// Wait this long after a host/join attempt that ended (failed, or a session that dropped) before
/// trying again. A join gives up after 20 s when no world is open yet, so a joiner whose game loads
/// before the host's simply keeps trying until the host's world is there.
const RETRY_GAP: Duration = Duration::from_secs(15);
/// Stop retrying after this many attempts (about half an hour of a partner not showing up).
const MAX_ATTEMPTS: u32 = 120;

/// Build the auto-session feature for `[debug] auto_session`, or an empty set when it's `off`. Mirrors
/// the `probe_features` / `rig_guide::feature` assembly so `app::build_features` can just `extend`.
pub fn feature(config: &Config) -> Vec<Box<dyn Feature>> {
    match config.debug.auto_session {
        AutoSession::Off => Vec::new(),
        intent => vec![Box::new(AutoSessionFeature {
            intent,
            attempts: 0,
            last: None,
            armed: false,
            key_down: false,
            told: false,
            prompted: false,
            closed_logged: false,
        })],
    }
}

/// Fires the configured Open/Join once the gate opens, and again whenever we are out of a session
/// (the attempt failed, or the session ended) after [`RETRY_GAP`], up to [`MAX_ATTEMPTS`].
pub struct AutoSessionFeature {
    intent: AutoSession,
    attempts: u32,
    last: Option<Instant>,
    /// Join only: the connect key was pressed and a join waits for its gate (fork, 2026-12-02).
    armed: bool,
    /// The connect key's state last frame (one join per press).
    key_down: bool,
    /// Whether "press the key to join" was shown since the last attempt.
    told: bool,
    /// Join, with session_flow active: the join prompt was said in this stay at home (the guest's view Home; spec
    /// 2026-12-05b/06 item 7: build 20 said it once per load, twice 2 s apart at the start).
    prompted: bool,
    /// Host, with session_flow not active: the "closed world" line was logged for the current closing.
    closed_logged: bool,
}

impl AutoSessionFeature {
    /// Join only: whether to go ahead now. With `gameplay.connect_key` set, a join waits for a press of it
    /// in the game window in front (each failed join waits for the next press); empty joins by itself.
    fn join_wanted(&mut self) -> bool {
        let key = crate::state::with(|c| unseamless_core::config::function_key_code(&c.gameplay.connect_key));
        let Some(vk) = key else { return true };
        // SAFETY: a plain Win32 key-state query.
        let down = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
        let pressed = down && !self.key_down && crate::features::session_actions::this_game_in_front();
        self.key_down = down;
        if pressed && !self.armed {
            self.armed = true;
            log::info!("auto-session: the connect key was pressed — joining");
            crate::notify::with_mut(|n| n.toast(Severity::Info, "Joining the co-op session...".to_string(), DEFAULT_TOAST_SECS));
        }
        if !self.armed && !self.told {
            self.told = true;
            let name = crate::state::with(|c| c.gameplay.connect_key.trim().to_ascii_uppercase());
            log::info!("auto-session: ready to join — waiting for {name}");
            crate::notify::with_mut(|n| n.toast(Severity::Info, format!("Press {name} to join the co-op session"), DEFAULT_TOAST_SECS));
        }
        self.armed
    }
}

impl Feature for AutoSessionFeature {
    fn name(&self) -> &'static str {
        "auto-session"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, _tick: Tick) {
        // 2026-12-04 (session_flow.rs): with the flow active the connect key does what the own item does while
        // out of a session, on both roles: the host opens a closed world, the guest joins.
        let flow = crate::session_flow::active();
        // The join prompt is re-armed whenever the guest's view leaves Home (every frame, before the early returns
        // below; it is said only where the prompt is due, further down).
        if !crate::session_flow::guest_is_home() {
            self.prompted = false;
        }
        let key = crate::state::with(|c| unseamless_core::config::function_key_code(&c.gameplay.connect_key));
        if flow && let Some(vk) = key {
            // SAFETY: a plain Win32 key-state query.
            let down = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
            let pressed = down && !self.key_down && crate::features::session_actions::this_game_in_front();
            self.key_down = down;
            if pressed {
                log::info!("auto-session: the connect key was pressed");
                crate::session_flow::key_connect();
            }
        }
        // A host with its partner linked starts counting from zero again (it keeps its lobby across guests, so
        // the attempts of before are no measure of a partner who never shows up).
        if flow && self.intent == AutoSession::Host && crate::coop::session_flags().in_session && crate::coop::is_linked() {
            self.attempts = 0;
        }
        if self.attempts >= MAX_ATTEMPTS {
            return;
        }
        // Same gate the overlay uses to enable Open/Join: don't fire until Steam networking is up AND
        // we're in gameplay. Just wait on any frame they don't both hold.
        if crate::steam_ready::status() != crate::steam_ready::Status::Ready {
            return;
        }
        if !crate::playstate::in_gameplay() {
            return;
        }
        // In a session (connecting, linked, or a manual Open/Join): nothing to do until it ends.
        if crate::coop::session_flags().in_session {
            return;
        }
        if self.intent == AutoSession::Host {
            // A closed world holds the host start below. With the flow not active nothing on screen says so and
            // the connect key does not open it: one log line per closing names what does.
            let closed = crate::session_items::world_closed();
            if closed && !flow && !self.closed_logged {
                log::info!(
                    "auto-session: the world is closed and session_flow is not active — not opening it;                      the Co-op: Open World item (or a game restart) opens it again"
                );
            }
            self.closed_logged = closed && !flow;
        }
        if self.intent == AutoSession::Join && flow && key.is_some() {
            // The press edge above is the only way a join starts. Say so once per stay at home (again only after
            // the guest's view left Home and came back).
            if join_prompt_due(&mut self.prompted, crate::session_flow::guest_is_home()) {
                let name = crate::state::with(|c| c.gameplay.connect_key.trim().to_ascii_uppercase());
                log::info!("auto-session: ready to join — waiting for {name}");
                crate::session_flow::say(format!("Press {name} to join your partner's world."));
            }
            return;
        }
        if self.intent == AutoSession::Join && flow {
            // No connect key: join by itself, from home only, and not more often than the retry gap.
            if !crate::session_flow::guest_is_home() || self.last.is_some_and(|t| t.elapsed() < RETRY_GAP) {
                return;
            }
        } else if self.intent == AutoSession::Join {
            // Joining waits for the connect key (no retry gap after a press: the press is the retry).
            if !self.join_wanted() {
                return;
            }
            self.armed = false;
            self.told = false;
        } else if self.last.is_some_and(|t| t.elapsed() < RETRY_GAP) || crate::session_items::world_closed() {
            // A world closed with the session item stays closed until the item opens it again.
            return;
        }
        self.attempts += 1;
        self.last = Some(Instant::now());
        let cfg = crate::state::snapshot();
        match self.intent {
            AutoSession::Host => {
                log::info!("auto-session: opening world (host), attempt {} [debug.auto_session]", self.attempts);
                crate::coop::host(&cfg);
            }
            AutoSession::Join => {
                log::info!("auto-session: joining world (join), attempt {} [debug.auto_session]", self.attempts);
                crate::coop::join(&cfg);
            }
            AutoSession::Off => {} // unreachable (Off registers no feature), but keep the match total
        }
        if self.attempts == MAX_ATTEMPTS {
            log::warn!("auto-session: giving up after {MAX_ATTEMPTS} attempts");
        }
    }
}

/// The join prompt's step (pure): say it on a frame at home when it was not said in this stay; leaving home re-arms it.
fn join_prompt_due(prompted: &mut bool, home: bool) -> bool {
    if !home {
        *prompted = false;
        return false;
    }
    !std::mem::replace(prompted, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_join_prompt_is_said_once_per_stay_at_home() {
        let mut prompted = false;
        assert!(join_prompt_due(&mut prompted, true), "first frame at home");
        assert!(!join_prompt_due(&mut prompted, true), "the next frame (build 20: again after the first load's end)");
        assert!(!join_prompt_due(&mut prompted, true));
        assert!(!join_prompt_due(&mut prompted, false), "searching, joining, in the world");
        assert!(join_prompt_due(&mut prompted, true), "home again: said again");
    }
}
