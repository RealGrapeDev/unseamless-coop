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
        intent => vec![Box::new(AutoSessionFeature { intent, attempts: 0, last: None })],
    }
}

/// Fires the configured Open/Join once the gate opens, and again whenever we are out of a session
/// (the attempt failed, or the session ended) after [`RETRY_GAP`], up to [`MAX_ATTEMPTS`].
pub struct AutoSessionFeature {
    intent: AutoSession,
    attempts: u32,
    last: Option<Instant>,
}

impl Feature for AutoSessionFeature {
    fn name(&self) -> &'static str {
        "auto-session"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        CSTaskGroupIndex::FrameBegin
    }

    fn on_frame(&mut self, _tick: Tick) {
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
        if self.last.is_some_and(|t| t.elapsed() < RETRY_GAP) {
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
