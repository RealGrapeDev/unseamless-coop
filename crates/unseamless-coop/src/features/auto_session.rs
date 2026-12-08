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

use crate::coop::LinkEnd;
use crate::feature::{Feature, Tick};
use crate::session_probe::{JoinEnd, JoinState};

/// Wait this long after a host/join attempt that ended (failed, or a session that dropped) before
/// trying again. A join gives up after 20 s when no world is open yet, so a joiner whose game loads
/// before the host's simply keeps trying until the host's world is there.
const RETRY_GAP: Duration = Duration::from_secs(15);
/// Stop retrying after this many attempts (about half an hour of a partner not showing up).
const MAX_ATTEMPTS: u32 = 120;
/// Spec 2026-12-07b/06 (`rejoin_retry`): a retry series ends this long after it armed.
const SERIES_MAX: Duration = Duration::from_secs(300);
/// A try whose end never came (no link end, no join end) lets the next try go after this long.
const TRY_STALL: Duration = Duration::from_secs(60);
/// A held failure sentence waits this long for its end to arm (or go on with) a series before it is said.
const HELD_GRACE: Duration = Duration::from_secs(1);
/// An end counts with another end this recent (a goodbye a few frames before the game session's end stops both).
const END_TOGETHER: Duration = Duration::from_secs(30);
/// An own leave (F10 or the item) within this long stops a retry.
const OWN_LEAVE_RECENT: Duration = Duration::from_secs(10);
/// Spec 2026-12-08 02: a refusal belongs to a join end this close to it.
const REFUSAL_WITH_END: Duration = Duration::from_secs(5);

/// What an end means for the guest's retry series (spec 2026-12-07b/06, owner decision 4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Retry {
    /// Never retried (its words for the log).
    Stop(&'static str),
    /// Tried again by itself.
    Again(&'static str),
    /// Neither.
    Nothing,
}

/// The retry of a link end and a join end that came together (pure). Stop wins over Again.
fn retry_kind(link: Option<LinkEnd>, join: Option<JoinEnd>, own_leave_recent: bool, verdict_differs: bool) -> Retry {
    if own_leave_recent {
        return Retry::Stop("own leave");
    }
    if verdict_differs {
        return Retry::Stop("builds differ");
    }
    let link = match link {
        Some(LinkEnd::ByeReceived(_)) => Retry::Stop("goodbye"),
        Some(LinkEnd::OwnBye | LinkEnd::Quit) => Retry::Stop("own leave"),
        Some(LinkEnd::Differ) => Retry::Stop("builds differ"),
        Some(LinkEnd::NotFound) => Retry::Stop("not listed"),
        Some(LinkEnd::GaveUp) => Retry::Again("gave up"),
        Some(LinkEnd::LostEnd) => Retry::Again("lost"),
        Some(LinkEnd::LobbyLost) => Retry::Again("lobby lost"),
        Some(LinkEnd::Refused) => Retry::Again("refused"),
        Some(LinkEnd::Leave | LinkEnd::AbsenceLeft | LinkEnd::SetupFailed) | None => Retry::Nothing,
    };
    let join = match join {
        Some(JoinEnd::Unsupported) => Retry::Stop("unsupported"),
        Some(JoinEnd::NoSocketLayer) => Retry::Stop("no socket layer"),
        Some(JoinEnd::OwnLeave | JoinEnd::Cancelled) => Retry::Stop("own leave"),
        Some(JoinEnd::SessionEndedByGame) => Retry::Again("session ended"),
        Some(JoinEnd::TwoAttemptsFailed) => Retry::Again("two attempts failed"),
        Some(JoinEnd::NotJoinedAfterLink) => Retry::Again("not joined after the link"),
        Some(JoinEnd::RecoveryTimedOut) => Retry::Again("recovery timed out"),
        Some(JoinEnd::LobbyStuck) => Retry::Again("lobby stuck"),
        Some(JoinEnd::Joined | JoinEnd::SideChannelOff | JoinEnd::Superseded | JoinEnd::Blocked) | None => Retry::Nothing,
    };
    match (link, join) {
        (s @ Retry::Stop(_), _) | (_, s @ Retry::Stop(_)) => s,
        (a @ Retry::Again(_), _) | (_, a @ Retry::Again(_)) => a,
        _ => Retry::Nothing,
    }
}

/// An end's meaning inside a series that already runs (pure; review of 2026-12-07b/06, test sheet row 6): a search that
/// found no listed world goes on with the series (a host whose lobby was lost, or that relaunches, is not listed again
/// until it reopens); only a not-found with no series running stops (and says "No open world found..."). The series'
/// 5 minutes still bound it.
fn in_series(kind: Retry, running: bool) -> Retry {
    match kind {
        Retry::Stop("not listed") if running => Retry::Again("not listed"),
        other => other,
    }
}

/// Whether an end arms a new series (pure): one that can pass, unless a series ran out its 5 minutes since the last
/// press of the connect key or the last join (review: a try still running at the cap, ending after it, armed a new
/// series right after "Press F9 to try again"). Returns the reason.
fn arms(kind: Retry, timed_out: bool) -> Option<&'static str> {
    match kind {
        Retry::Again(why) if !timed_out => Some(why),
        _ => None,
    }
}

/// The time-up latch's step (pure): set when a series ends at its 5 minutes, cleared by a press of the connect key
/// or a join.
fn timed_out_step(timed_out: bool, ended_time_up: bool, pressed: bool, joined: bool) -> bool {
    (timed_out || ended_time_up) && !pressed && !joined
}

/// The wait before try `tries + 1` (pure): 3, 5, 10, 20 s, then every 30 s.
fn retry_gap(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0 => 3,
        1 => 5,
        2 => 10,
        3 => 20,
        _ => 30,
    })
}

/// The guest's retry series: armed by an end that can pass, it joins again by itself (F9's own call).
#[derive(Clone, Copy, Debug)]
struct RetrySeries {
    armed_at: Instant,
    tries: u32,
    /// When the next try may go; `None` while a try waits for its end.
    next_at: Option<Instant>,
    /// When the last try went.
    tried_at: Option<Instant>,
    /// "Reconnecting..." was said for this series.
    said: bool,
    why: &'static str,
}

/// Why a series ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SeriesEnd {
    Joined,
    Stopped(&'static str),
    TimeUp,
}

/// Whether a series ends now (pure): a join, an end that stops it, an own leave since it armed, 5 minutes.
fn series_end(series: &RetrySeries, now: Instant, joined: bool, stop: Option<&'static str>, own_leave: bool) -> Option<SeriesEnd> {
    if joined {
        Some(SeriesEnd::Joined)
    } else if own_leave {
        Some(SeriesEnd::Stopped("own leave"))
    } else if let Some(why) = stop {
        Some(SeriesEnd::Stopped(why))
    } else if now.saturating_duration_since(series.armed_at) >= SERIES_MAX {
        Some(SeriesEnd::TimeUp)
    } else {
        None
    }
}

/// Whether a series' next try goes now (pure): its time came (or its last try's end never did), the guest is home,
/// the join driver idle, no side-channel session, Steam ready and in gameplay.
fn try_due(series: &RetrySeries, now: Instant, home: bool, idle: bool, in_session: bool, ready: bool) -> bool {
    let time = match series.next_at {
        Some(t) => now >= t,
        None => series.tried_at.is_none_or(|t| now.saturating_duration_since(t) >= TRY_STALL),
    };
    time && home && idle && !in_session && ready
}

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
            retry: Retrier::default(),
            since: Instant::now(),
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
    /// Spec 2026-12-07b/06 (`rejoin_retry`): the guest's retry series and what it remembers.
    retry: Retrier,
    /// Ends before this (the feature's start or the last press of the connect key) do not count.
    since: Instant,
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
                // Spec 2026-12-07b/06: a press starts a new series (the press is its first try).
                self.retry.pressed();
                self.since = Instant::now();
                crate::session_flow::key_connect();
            }
        }
        let retrying = self.retry_frame(flow, key.is_some());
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
            // the guest's view left Home and came back). A retry series that runs (or ran in this stay) said its own.
            if retrying {
                self.prompted = true;
            }
            if join_prompt_due(&mut self.prompted, crate::session_flow::guest_is_home()) {
                let name = crate::state::with(|c| c.gameplay.connect_key.trim().to_ascii_uppercase());
                log::info!("auto-session: ready to join — waiting for {name}");
                crate::session_flow::say(format!("Press {name} to join your partner's world."));
            }
            return;
        }
        if self.intent == AutoSession::Join && flow {
            // No connect key: join by itself, from home only, and not more often than the retry gap (a retry series
            // that runs makes the tries itself).
            if retrying || !crate::session_flow::guest_is_home() || self.last.is_some_and(|t| t.elapsed() < RETRY_GAP) {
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

impl AutoSessionFeature {
    /// Spec 2026-12-07b/06 (`rejoin_retry`, owner decision 4): the guest's retry series, every frame. Gathers what
    /// [`Retrier::step`] reads (the newest link and join ends since the last press, the held failure sentences, the
    /// guest's state), says what it says and makes its try (F9's own `coop::join`). Returns whether a series runs.
    fn retry_frame(&mut self, flow: bool, has_key: bool) -> bool {
        let on = flow && self.intent == AutoSession::Join && crate::solo_rules::live_rejoin_retry();
        let since = self.since;
        let join_state = crate::session_probe::join_state();
        let frame = RetryFrame {
            now: Instant::now(),
            on,
            held: crate::session_flow::held_failures(),
            link: crate::coop::last_link_end().filter(|(_, _, at)| *at >= since).map(|(_, e, at)| (e, at)),
            join: crate::session_probe::last_join_end().filter(|(_, _, at)| *at >= since).map(|(_, e, at)| (e, at)),
            own_leave_within: &crate::session_flow::own_leave_within,
            builds_differ: crate::coop::builds_differ(),
            joined: join_state == JoinState::InSession,
            home: crate::session_flow::guest_is_home(),
            idle: join_state == JoinState::Idle,
            in_session: crate::coop::session_flags().in_session,
            ready: crate::steam_ready::status() == crate::steam_ready::Status::Ready && crate::playstate::in_gameplay(),
            key: has_key.then(|| crate::state::with(|c| c.gameplay.connect_key.trim().to_ascii_uppercase())),
            refused: crate::session_probe::last_refusal()
                .filter(|(_, at)| *at >= since)
                .map(|(joined, at)| (at.saturating_duration_since(joined).as_millis() as u64, at)),
            reopen_mark: (crate::steam::reopen_from_host(), crate::steam::game_lobby_from_host()),
            kick_reopen: crate::solo_rules::live_kick_reopen(),
            host_in: crate::coop::linked_peer()
                .and_then(crate::net_watch::last_in_age)
                .and_then(|age| Instant::now().checked_sub(age)),
        };
        let out = self.retry.step(frame);
        for text in out.say {
            crate::session_flow::say(text);
        }
        if out.try_now {
            let cfg = crate::state::snapshot();
            crate::coop::join(&cfg);
        }
        out.running
    }
}

/// What the retry series reads on a frame (gathered by [`AutoSessionFeature::retry_frame`]; plain values in the tests).
struct RetryFrame<'a> {
    now: Instant,
    /// The flow active, intent Join, `rejoin_retry` on.
    on: bool,
    /// Failure sentences session_flow held since the last frame.
    held: Vec<String>,
    /// The newest link end and join end since the last press of the connect key (and when).
    link: Option<(LinkEnd, Instant)>,
    join: Option<(JoinEnd, Instant)>,
    /// `session_flow::own_leave_within`.
    own_leave_within: &'a dyn Fn(Duration) -> bool,
    builds_differ: bool,
    /// The join driver in the game session.
    joined: bool,
    /// The guest's view Home, the join driver Idle, a side-channel session, Steam ready and in gameplay.
    home: bool,
    idle: bool,
    in_session: bool,
    ready: bool,
    /// The connect key's name, if one is set.
    key: Option<String>,
    /// Spec 2026-12-08 02: the last kick leave (0x81040007) since the last press: ms after its "joined", and when.
    refused: Option<(u64, Instant)>,
    /// The host's published reopen count (`u32::MAX`: none) and game session (0: none).
    reopen_mark: (u32, u64),
    /// Live switch `kick_reopen`.
    kick_reopen: bool,
    /// Spec 2026-12-08 02 (relink split): when the last game packet from the host (the side-channel partner) was read.
    host_in: Option<Instant>,
}

/// A refused try's wait for the host's reopen (spec 2026-12-08 02).
#[derive(Clone, Copy, Debug)]
struct ReopenWait {
    refused_at: Instant,
    mark: (u32, u64),
}

/// Whether the host's mark moved since `before` (pure): a new game session (a withdrawn one, 0, is not yet a new one).
/// A new reopen count alone is not: the host bumps it before its old session has ended, so the same lobby pass can still
/// carry the old session's id (review of spec 02); the count is for the log.
fn reopen_changed(before: (u32, u64), now: (u32, u64)) -> bool {
    unseamless_core::session_join::reopen_seen(before.1, now.1)
}

/// A relink after a refusal (spec 2026-12-08 02): when it was refused, when its wait ended, and the first game packet
/// from the host read after that (the Steam relay connect done; the rest up to "joined" is the handshake).
#[derive(Clone, Copy, Debug)]
struct Relink {
    refused_at: Instant,
    wait_end: Instant,
    first_in: Option<Instant>,
}

impl Relink {
    /// The relink's line at the join (pure).
    fn line(&self, now: Instant) -> String {
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis();
        let split = match self.first_in {
            Some(first) => format!(
                "{} ms to the host's first game packet (Steam relay connect), {} ms from it to joined (handshake)",
                ms(self.wait_end, first),
                ms(first, now)
            ),
            None => format!("{} ms joining, no game packet from the host seen before joined", ms(self.wait_end, now)),
        };
        format!(
            "auto_session: rejoined {} ms after the refusal ({} ms waiting for the reopen, {split})",
            ms(self.refused_at, now),
            ms(self.refused_at, self.wait_end)
        )
    }
}

/// The reopen count in a line.
fn mark_text(count: u32) -> String {
    if count == u32::MAX { "none".to_string() } else { count.to_string() }
}

/// What the retry series does on a frame.
#[derive(Debug, Default, PartialEq, Eq)]
struct RetryOut {
    /// Sentences to say, in order.
    say: Vec<String>,
    /// Make a try now (F9's own `coop::join`).
    try_now: bool,
    /// A series runs.
    running: bool,
}

/// The guest's retry series and what it remembers between frames (no game or Steam reads: [`RetryFrame`] brings them).
#[derive(Default)]
struct Retrier {
    series: Option<RetrySeries>,
    /// A series ran out its 5 minutes: no new series arms until the connect key is pressed or a join (review).
    timed_out: bool,
    /// The link end and the join end last looked at (when they were recorded).
    link_seen: Option<Instant>,
    join_seen: Option<Instant>,
    /// Held failure sentences, and when they were taken.
    held: Vec<(String, Instant)>,
    /// Spec 2026-12-08 02: the refusal last looked at, the wait for the host's reopen, and the relink's two parts
    /// (when it was refused, when its wait ended) for the line at the next join.
    refusal_seen: Option<Instant>,
    reopen_wait: Option<ReopenWait>,
    relink: Option<Relink>,
}

impl Retrier {
    /// A press of the connect key: the running series ends (the press is the new series' first try) and the time-up
    /// latch clears.
    fn pressed(&mut self) {
        if self.series.take().is_some() {
            log::info!("auto-session: retry series ended: stopped: the connect key");
        }
        self.timed_out = timed_out_step(self.timed_out, false, true, false);
    }

    /// One frame: an end that can pass arms (or goes on with) the series, one that cannot ends it; held failure
    /// sentences are dropped while a series runs and said (after [`HELD_GRACE`]) when none does.
    fn step(&mut self, f: RetryFrame<'_>) -> RetryOut {
        let now = f.now;
        let mut out = RetryOut::default();
        for text in f.held {
            self.held.push((text, now));
        }
        if !f.on {
            self.timed_out = false;
            if self.series.take().is_some() {
                log::info!("auto-session: retry series ended: stopped: switched off");
            }
            out.say.extend(self.held.drain(..).map(|(text, _)| text));
            return out;
        }
        // The ends that came since the last frame (each looked at once), with any other end this recent.
        let fresh = f.link.is_some_and(|(_, at)| self.link_seen != Some(at)) || f.join.is_some_and(|(_, at)| self.join_seen != Some(at));
        if let Some((_, at)) = f.link {
            self.link_seen = Some(at);
        }
        if let Some((_, at)) = f.join {
            self.join_seen = Some(at);
        }
        let kind = if fresh {
            let recent = |at: Instant| now.saturating_duration_since(at) <= END_TOGETHER;
            in_series(
                retry_kind(
                    f.link.filter(|(_, at)| recent(*at)).map(|(e, _)| e),
                    f.join.filter(|(_, at)| recent(*at)).map(|(e, _)| e),
                    (f.own_leave_within)(OWN_LEAVE_RECENT),
                    f.builds_differ,
                ),
                self.series.is_some(),
            )
        } else {
            Retry::Nothing
        };
        // Spec 2026-12-08 02: the host session refused the rejoin (its kick leave within 2 s of "joined"): not a failed
        // try; the next one waits for the host's reopen (or 20 s).
        let refused = match (f.join, f.refused) {
            (Some((JoinEnd::SessionEndedByGame, end_at)), Some((ms, at)))
                if fresh
                    && f.kick_reopen
                    && self.refusal_seen != Some(at)
                    && end_at.max(at).saturating_duration_since(end_at.min(at)) <= REFUSAL_WITH_END
                    && unseamless_core::session_join::refused_after_join(unseamless_core::session_join::REFUSED_CODE, ms) =>
            {
                Some((ms, at))
            }
            _ => None,
        };
        if let Some((ms, at)) = refused {
            self.refusal_seen = Some(at);
            self.reopen_wait = Some(ReopenWait { refused_at: at, mark: f.reopen_mark });
            self.relink = None;
            log::info!(
                "auto_session: refused by the host session (0x81040007 {ms} ms after joined) - waiting for a reopen (usc_reopen {})",
                mark_text(f.reopen_mark.0)
            );
        }
        // The relink's first game packet from the host after its wait (the Steam relay connect done).
        if let Some(relink) = self.relink.as_mut()
            && relink.first_in.is_none()
            && let Some(at) = f.host_in.filter(|at| *at >= relink.wait_end)
        {
            relink.first_in = Some(at);
        }
        // The running series: ended, or its next try scheduled after an end that can pass.
        let mut time_up: Option<&'static str> = None;
        if let Some(series) = self.series.as_mut() {
            let stop = match kind {
                Retry::Stop(why) => Some(why),
                _ => None,
            };
            let own_leave = (f.own_leave_within)(now.saturating_duration_since(series.armed_at));
            match series_end(series, now, f.joined, stop, own_leave) {
                Some(end) => {
                    let words = match end {
                        SeriesEnd::Joined => "joined".to_string(),
                        SeriesEnd::Stopped(why) => format!("stopped: {why}"),
                        SeriesEnd::TimeUp => "5 minutes".to_string(),
                    };
                    log::info!("auto-session: retry series ended: {words}");
                    if end == SeriesEnd::Joined
                        && let Some(relink) = self.relink.take()
                    {
                        log::info!("{}", relink.line(now));
                    }
                    self.reopen_wait = None;
                    if end == SeriesEnd::TimeUp {
                        time_up = Some(series.why);
                    }
                    self.series = None;
                }
                None => {
                    if let Retry::Again(why) = kind {
                        if refused.is_some() {
                            // The refused try is not counted.
                            series.tries = series.tries.saturating_sub(1);
                        }
                        series.why = why;
                        series.next_at = Some(now + retry_gap(series.tries));
                    }
                }
            }
        } else if let Some(why) = arms(kind, self.timed_out) {
            log::info!("auto-session: retry series armed ({why}); try 1 in {} s", retry_gap(0).as_secs());
            self.series = Some(RetrySeries { armed_at: now, tries: 0, next_at: Some(now + retry_gap(0)), tried_at: None, said: false, why });
        }
        // "Reconnecting..." once per series.
        if let Some(series) = self.series.as_mut()
            && !series.said
        {
            series.said = true;
            out.say.push(crate::session_flow::RETRY_ARMED.to_string());
        }
        self.timed_out = timed_out_step(self.timed_out, time_up.is_some(), false, f.joined);
        if let Some(why) = time_up {
            // The series' own sentence replaces the held ones; a series that last found no listed world says so.
            self.held.clear();
            out.say.push(match (why, &f.key) {
                ("not listed", _) => crate::session_flow::RETRY_NOT_LISTED.to_string(),
                (_, Some(name)) => crate::session_flow::RETRY_TIME_UP.replace("{key}", name),
                (_, None) => crate::session_flow::RETRY_TIME_UP_NO_KEY.to_string(),
            });
        }
        // After the time-up sentence, the end of a try that was still running says nothing more (it said it).
        if self.series.is_some() || (self.timed_out && matches!(kind, Retry::Again(_))) {
            self.held.clear();
        } else {
            let (due, wait): (Vec<_>, Vec<_>) = self.held.drain(..).partition(|(_, at)| now.saturating_duration_since(*at) >= HELD_GRACE);
            self.held = wait;
            out.say.extend(due.into_iter().map(|(text, _)| text));
        }
        // A try, when it is due.
        let Some(series) = self.series.as_mut() else { return out };
        out.running = true;
        if let Some(wait) = self.reopen_wait {
            let changed = reopen_changed(wait.mark, f.reopen_mark);
            let waited = now.saturating_duration_since(wait.refused_at);
            if !unseamless_core::session_join::reopen_wait_over(changed, waited.as_millis() as u64) {
                return out;
            }
            self.reopen_wait = None;
            self.relink = Some(Relink { refused_at: wait.refused_at, wait_end: now, first_in: None });
            log::info!(
                "auto_session: {} {} ms after the refusal (usc_reopen {} -> {}) - trying again",
                if changed { "the host reopened its world" } else { "no reopen seen" },
                waited.as_millis(),
                mark_text(wait.mark.0),
                mark_text(f.reopen_mark.0)
            );
            if series.next_at.is_some_and(|t| t > now) {
                series.next_at = Some(now);
            }
        }
        if try_due(series, now, f.home, f.idle, f.in_session, f.ready) {
            series.tries += 1;
            series.tried_at = Some(now);
            series.next_at = None;
            log::info!("auto-session: retry {} ({})", series.tries, series.why);
            out.try_now = true;
        }
        out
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

    #[test]
    fn retry_kind_table() {
        use LinkEnd as L;
        // Every link end alone.
        let link = |e| retry_kind(Some(e), None, false, false);
        assert_eq!(link(L::ByeReceived(1)), Retry::Stop("goodbye"));
        assert_eq!(link(L::ByeReceived(3)), Retry::Stop("goodbye"));
        assert_eq!(link(L::OwnBye), Retry::Stop("own leave"));
        assert_eq!(link(L::Quit), Retry::Stop("own leave"));
        assert_eq!(link(L::Differ), Retry::Stop("builds differ"));
        assert_eq!(link(L::NotFound), Retry::Stop("not listed"));
        assert_eq!(link(L::GaveUp), Retry::Again("gave up"));
        assert_eq!(link(L::LostEnd), Retry::Again("lost"));
        assert_eq!(link(L::LobbyLost), Retry::Again("lobby lost"));
        assert_eq!(link(L::Refused), Retry::Again("refused"));
        assert_eq!(link(L::Leave), Retry::Nothing);
        assert_eq!(link(L::AbsenceLeft), Retry::Nothing);
        assert_eq!(link(L::SetupFailed), Retry::Nothing);
        // Every join end alone.
        let join = |e| retry_kind(None, Some(e), false, false);
        assert_eq!(join(JoinEnd::Unsupported), Retry::Stop("unsupported"));
        assert_eq!(join(JoinEnd::NoSocketLayer), Retry::Stop("no socket layer"));
        assert_eq!(join(JoinEnd::OwnLeave), Retry::Stop("own leave"));
        assert_eq!(join(JoinEnd::Cancelled), Retry::Stop("own leave"));
        assert_eq!(join(JoinEnd::SessionEndedByGame), Retry::Again("session ended"));
        assert_eq!(join(JoinEnd::TwoAttemptsFailed), Retry::Again("two attempts failed"));
        assert_eq!(join(JoinEnd::NotJoinedAfterLink), Retry::Again("not joined after the link"));
        assert_eq!(join(JoinEnd::RecoveryTimedOut), Retry::Again("recovery timed out"));
        assert_eq!(join(JoinEnd::LobbyStuck), Retry::Again("lobby stuck"));
        assert_eq!(join(JoinEnd::Joined), Retry::Nothing);
        assert_eq!(join(JoinEnd::SideChannelOff), Retry::Nothing);
        assert_eq!(join(JoinEnd::Superseded), Retry::Nothing);
        assert_eq!(join(JoinEnd::Blocked), Retry::Nothing);
        assert_eq!(retry_kind(None, None, false, false), Retry::Nothing);
        // Stop wins: the game session that ended after a goodbye is not retried.
        assert_eq!(retry_kind(Some(L::ByeReceived(2)), Some(JoinEnd::SessionEndedByGame), false, false), Retry::Stop("goodbye"));
        assert_eq!(retry_kind(Some(L::GaveUp), Some(JoinEnd::Unsupported), false, false), Retry::Stop("unsupported"));
        assert_eq!(retry_kind(Some(L::LostEnd), Some(JoinEnd::SessionEndedByGame), false, false), Retry::Again("lost"));
        // Builds that differ are never retried.
        assert_eq!(retry_kind(Some(L::GaveUp), None, false, true), Retry::Stop("builds differ"));
    }

    #[test]
    fn retry_gaps_3_5_10_20_then_30() {
        let gaps: Vec<u64> = (0..7).map(|n| retry_gap(n).as_secs()).collect();
        assert_eq!(gaps, vec![3, 5, 10, 20, 30, 30, 30]);
    }

    fn series(armed_at: Instant) -> RetrySeries {
        RetrySeries { armed_at, tries: 0, next_at: Some(armed_at + retry_gap(0)), tried_at: None, said: true, why: "gave up" }
    }

    #[test]
    fn the_series_ends_at_5_minutes_on_a_join_or_on_stop() {
        let t0 = Instant::now();
        let s = series(t0);
        assert_eq!(series_end(&s, t0 + Duration::from_secs(10), false, None, false), None);
        assert_eq!(series_end(&s, t0 + Duration::from_secs(299), false, None, false), None);
        assert_eq!(series_end(&s, t0 + Duration::from_secs(300), false, None, false), Some(SeriesEnd::TimeUp));
        assert_eq!(series_end(&s, t0 + Duration::from_secs(20), true, None, false), Some(SeriesEnd::Joined));
        assert_eq!(series_end(&s, t0 + Duration::from_secs(20), false, Some("not listed"), false), Some(SeriesEnd::Stopped("not listed")));
        // A join wins over the time cap.
        assert_eq!(series_end(&s, t0 + Duration::from_secs(400), true, None, false), Some(SeriesEnd::Joined));
    }

    #[test]
    fn a_try_waits_for_home_and_an_idle_driver() {
        let t0 = Instant::now();
        let mut s = series(t0);
        let at = t0 + Duration::from_secs(3);
        assert!(!try_due(&s, t0 + Duration::from_secs(2), true, true, false, true), "before its gap");
        assert!(try_due(&s, at, true, true, false, true));
        assert!(!try_due(&s, at, false, true, false, true), "not home");
        assert!(!try_due(&s, at, true, false, false, true), "the join driver busy");
        assert!(!try_due(&s, at, true, true, true, true), "a side-channel session");
        assert!(!try_due(&s, at, true, true, false, false), "Steam not ready or not in gameplay");
        // A try waits for its end; one that never comes lets the next try go after 60 s.
        s.tries = 1;
        s.tried_at = Some(at);
        s.next_at = None;
        assert!(!try_due(&s, at + Duration::from_secs(30), true, true, false, true));
        assert!(try_due(&s, at + TRY_STALL, true, true, false, true));
    }

    #[test]
    fn a_series_that_ran_out_waits_for_the_key_or_a_join() {
        // Review of 2026-12-07b/06: the try still running at the 5 minutes ends after them (gave up, Again); no new
        // series arms ("Reconnecting..." right after "Press F9 to try again") until the key is pressed or a join.
        let again = Retry::Again("gave up");
        assert_eq!(arms(again, false), Some("gave up"));
        let latched = timed_out_step(false, true, false, false);
        assert!(latched, "the series ended at its 5 minutes");
        assert_eq!(arms(again, latched), None, "the running try's end arms nothing");
        assert!(timed_out_step(latched, false, false, false), "kept until the key or a join");
        assert!(!timed_out_step(latched, false, true, false), "the connect key");
        assert!(!timed_out_step(latched, false, false, true), "a join");
        assert_eq!(arms(Retry::Stop("goodbye"), false), None);
        assert_eq!(arms(Retry::Nothing, false), None);
    }

    #[test]
    fn a_world_not_listed_goes_on_with_a_running_series() {
        // Row 6, host side: the host's lobby is gone until it reopens; a try in that gap finds nothing listed.
        let not_listed = retry_kind(Some(LinkEnd::NotFound), None, false, false);
        assert_eq!(not_listed, Retry::Stop("not listed"));
        assert_eq!(in_series(not_listed, true), Retry::Again("not listed"), "a running series goes on");
        assert_eq!(in_series(not_listed, false), Retry::Stop("not listed"), "no series: said and stopped");
        // Nothing else changes meaning inside a series.
        for kind in [Retry::Stop("goodbye"), Retry::Stop("builds differ"), Retry::Again("gave up"), Retry::Nothing] {
            assert_eq!(in_series(kind, true), kind);
        }
    }

    const NO_LEAVE: &dyn Fn(Duration) -> bool = &|_| false;

    /// A frame of a guest at home, idle, Steam ready, the connect key F9, with the given ends and held sentences.
    fn frame(now: Instant, link: Option<(LinkEnd, Instant)>, join: Option<(JoinEnd, Instant)>, held: &[&str]) -> RetryFrame<'static> {
        RetryFrame {
            now,
            on: true,
            held: held.iter().map(|t| t.to_string()).collect(),
            link,
            join,
            own_leave_within: NO_LEAVE,
            builds_differ: false,
            joined: false,
            home: true,
            idle: true,
            in_session: false,
            ready: true,
            key: Some("F9".to_string()),
            refused: None,
            reopen_mark: (u32::MAX, 0),
            kick_reopen: true,
            host_in: None,
        }
    }

    /// Spec 2026-12-08 02: a rejoin the host session refused 159 ms after "joined" is not counted; the next try waits for
    /// the host's reopen (a new usc_reopen) and goes at once when it comes, or after 20 s without one.
    #[test]
    fn a_refused_rejoin_waits_for_the_reopen_and_is_not_counted() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut r = Retrier::default();
        let refused_frame = |now: Instant, mark: (u32, u64)| {
            let mut f = frame(now, None, Some((JoinEnd::SessionEndedByGame, at(160))), &[]);
            f.refused = Some((159, at(159)));
            f.reopen_mark = mark;
            f
        };
        // The end arms a series; its first try would be 3 s later, but it waits for the reopen.
        let out = r.step(refused_frame(at(200), (0, 0x10)));
        assert!(out.running && !out.try_now);
        assert!(r.reopen_wait.is_some());
        assert_eq!(r.series.map(|s| s.tries), Some(0));
        assert!(!r.step(refused_frame(at(5_000), (0, 0x10))).try_now, "3 s passed, no reopen yet");
        assert!(!r.step(refused_frame(at(6_000), (0, 0))).try_now, "the session withdrawn is not a reopen");
        // The count bumped while the old session is still published (the host's leave is not done): no try yet.
        assert!(!r.step(refused_frame(at(7_000), (1, 0x10))).try_now, "a new count with the old session");
        assert!(!r.step(refused_frame(at(8_000), (1, 0))).try_now, "a new count with no session yet");
        // The host's reopen (its new session): the try goes at once.
        assert!(r.step(refused_frame(at(9_000), (1, 0x11))).try_now);
        assert!(r.reopen_wait.is_none());
        // The relink's split: the host's first game packet after the wait, then joined.
        let mut f = refused_frame(at(10_000), (1, 0x11));
        f.host_in = Some(at(8_500));
        r.step(f);
        assert!(r.relink.is_some_and(|l| l.first_in.is_none()), "a packet from before the wait is not the relay connect");
        let mut f = refused_frame(at(12_000), (1, 0x11));
        f.host_in = Some(at(11_500));
        r.step(f);
        assert_eq!(r.relink.and_then(|l| l.first_in), Some(at(11_500)));
        let mut f = refused_frame(at(12_100), (1, 0x11));
        f.host_in = Some(at(12_050));
        r.step(f);
        assert_eq!(r.relink.and_then(|l| l.first_in), Some(at(11_500)), "the first packet is kept");
        let line = r.relink.map(|l| l.line(at(14_000))).unwrap_or_default();
        assert!(line.contains("2500 ms to the host's first game packet") && line.contains("2500 ms from it to joined"), "{line}");
        // Without a reopen: 20 s.
        let mut r = Retrier::default();
        r.step(refused_frame(at(200), (u32::MAX, 0x10)));
        assert!(!r.step(refused_frame(at(19_000), (u32::MAX, 0x10))).try_now);
        assert!(r.step(refused_frame(at(20_200), (u32::MAX, 0x10))).try_now);
        // Off: build 24's retry (try 1 after 3 s, counted).
        let mut r = Retrier::default();
        let mut f = refused_frame(at(200), (0, 0x10));
        f.kick_reopen = false;
        r.step(f);
        assert!(r.reopen_wait.is_none());
        let mut f = refused_frame(at(3_300), (0, 0x10));
        f.kick_reopen = false;
        assert!(r.step(f).try_now);
        assert!(!reopen_changed((0, 0x10), (1, 0x10)), "a count alone is not a reopen");
        assert!(reopen_changed((0, 0x10), (0, 0x11)));
        assert!(!reopen_changed((0, 0x10), (0, 0)));
    }

    #[test]
    fn the_series_runs_end_to_end_with_its_sentences_and_tries() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut r = Retrier::default();
        // A give-up: armed, "Reconnecting..." once, the held failure dropped, no try before 3 s.
        let out = r.step(frame(at(0), Some((LinkEnd::GaveUp, at(0))), None, &["Couldn't reach your friend, no response. Try again."]));
        assert_eq!(out, RetryOut { say: vec![crate::session_flow::RETRY_ARMED.to_string()], try_now: false, running: true });
        assert_eq!(r.step(frame(at(2), Some((LinkEnd::GaveUp, at(0))), None, &[])), RetryOut { running: true, ..Default::default() });
        // The first try at 3 s; none again while it runs.
        assert!(r.step(frame(at(3), Some((LinkEnd::GaveUp, at(0))), None, &[])).try_now);
        assert!(!r.step(frame(at(10), Some((LinkEnd::GaveUp, at(0))), None, &[])).try_now);
        // Its end (refused, held): nothing said, the next try 5 s later.
        let out = r.step(frame(at(23), Some((LinkEnd::Refused, at(23))), None, &["No open world found with this password."]));
        assert_eq!(out, RetryOut { running: true, ..Default::default() });
        assert!(!r.step(frame(at(27), Some((LinkEnd::Refused, at(23))), None, &[])).try_now);
        assert!(r.step(frame(at(28), Some((LinkEnd::Refused, at(23))), None, &[])).try_now);
        // A join ends it.
        let mut joined = frame(at(40), Some((LinkEnd::Refused, at(23))), None, &[]);
        joined.joined = true;
        assert_eq!(r.step(joined), RetryOut::default());
        assert!(r.series.is_none() && !r.timed_out);
    }

    #[test]
    fn a_try_still_running_at_5_minutes_arms_nothing_after_them() {
        // Review of 2026-12-07b/06, finding 1, end to end.
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut r = Retrier::default();
        r.step(frame(at(0), Some((LinkEnd::GaveUp, at(0))), None, &[]));
        assert!(r.step(frame(at(3), Some((LinkEnd::GaveUp, at(0))), None, &[])).try_now);
        // A try at 290 s, still running at 300 s: the time-up sentence, the series over.
        r.series.as_mut().unwrap().next_at = Some(at(290));
        assert!(r.step(frame(at(290), Some((LinkEnd::GaveUp, at(0))), None, &[])).try_now);
        let out = r.step(frame(at(300), Some((LinkEnd::GaveUp, at(0))), None, &[]));
        assert_eq!(out.say, vec![crate::session_flow::RETRY_TIME_UP.replace("{key}", "F9")]);
        assert!(!out.running);
        // That try gives up at 310 s: no new series, no "Reconnecting...", its own sentence not said again.
        let late = Some((LinkEnd::GaveUp, at(310)));
        assert_eq!(r.step(frame(at(310), late, None, &["Couldn't reach your friend, no response. Try again."])), RetryOut::default());
        assert_eq!(r.step(frame(at(312), late, None, &[])), RetryOut::default());
        // A press of the connect key: the next end that can pass arms a series again.
        r.pressed();
        let out = r.step(frame(at(340), Some((LinkEnd::GaveUp, at(340))), None, &[]));
        assert_eq!(out.say, vec![crate::session_flow::RETRY_ARMED.to_string()]);
        assert!(out.running);
    }

    #[test]
    fn not_listed_goes_on_inside_a_series_and_is_said_outside_one() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let not_found = crate::session_flow::RETRY_NOT_LISTED;
        // No series: the held not-found sentence is said once its grace passed (not at once), nothing armed.
        let mut r = Retrier::default();
        assert_eq!(r.step(frame(at(0), Some((LinkEnd::NotFound, at(0))), None, &[not_found])), RetryOut::default());
        assert_eq!(r.step(frame(at(1), Some((LinkEnd::NotFound, at(0))), None, &[])).say, vec![not_found.to_string()]);
        // Row 6, host side: a series armed by a lost link; the host's world is not listed for a while: it goes on.
        let mut r = Retrier::default();
        r.step(frame(at(0), Some((LinkEnd::LostEnd, at(0))), None, &[]));
        assert!(r.step(frame(at(3), Some((LinkEnd::LostEnd, at(0))), None, &[])).try_now);
        let out = r.step(frame(at(23), Some((LinkEnd::NotFound, at(23))), None, &[not_found]));
        assert_eq!(out, RetryOut { running: true, ..Default::default() });
        assert!(r.step(frame(at(28), Some((LinkEnd::NotFound, at(23))), None, &[])).try_now, "tried again");
        // Its 5 minutes run out on a not-listed try: the series' end says the not-found sentence.
        let out = r.step(frame(at(300), Some((LinkEnd::NotFound, at(23))), None, &[]));
        assert_eq!(out.say, vec![not_found.to_string()]);
    }

    #[test]
    fn an_own_leave_never_retries() {
        for link in [Some(LinkEnd::GaveUp), Some(LinkEnd::LostEnd), Some(LinkEnd::Refused), None] {
            for join in [Some(JoinEnd::SessionEndedByGame), Some(JoinEnd::TwoAttemptsFailed), None] {
                assert_eq!(retry_kind(link, join, true, false), Retry::Stop("own leave"));
            }
        }
        // An own leave since the series armed ends it.
        let t0 = Instant::now();
        assert_eq!(series_end(&series(t0), t0 + Duration::from_secs(5), false, None, true), Some(SeriesEnd::Stopped("own leave")));
    }
}
