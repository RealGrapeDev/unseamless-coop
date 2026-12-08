//! Rung 2 of [`docs/COOP-CONNECTION.md`]: the private Steam P2P **side-channel**.
//!
//! Runs the host-tested [`unseamless_core::peer::Session`] over a real Steam transport, so two
//! modded games' coordination layers actually talk — version handshake, the host pushing its
//! authoritative `ConfigSync`, liveness, and (client→host) debug-log forwarding. This is the
//! mod-coordination channel, **not** the game's own world/position sync (that's the rung-3 RE).
//!
//! ## Shape (mirrors the dev `bridge`)
//! The [`bridge`](crate::bridge) was the loopback rehearsal for exactly this: drive a `Session` on a
//! dedicated thread, applying any received config into the live [`crate::state`] so the game-thread
//! features pick it up. Here the transport is [`SteamP2PTransport`] over `ISteamNetworkingMessages`
//! (see [`crate::steam`]) instead of a TCP socket, and the peer is resolved by **password-keyed lobby
//! discovery** (rung 4, [`steam::LobbyDiscovery`]): both players key a Steam lobby off the shared
//! session password, the host (Open World) creating it and the joiner (Join world) entering it. The
//! role is the user's choice, triggered by the menu action — not started at launch and not derived from
//! who-creates-first. Unlike the bridge (a pure test harness), this also surfaces connection events to
//! the in-game overlay via [`crate::notify`].
//!
//! ## Why its own thread (not a game-frame task)
//! Steam's networking calls are thread-safe and the `Session`/`Peer` are pure core types, so the
//! driver lives off the game's task scheduler (like the bridge and the init/overlay threads). The
//! cross-thread state is the live config ([`crate::state`], a `Mutex`), the notifications
//! ([`crate::notify`], a `Mutex`), the forward queue ([`crate::forward`]), the connect report
//! ([`REPORT`]/[`EPOCH`], `Mutex`es read by the debug panel), and a handful of relaxed atomics: the
//! link diagnostic [`PHASE`], and the user-facing session lifecycle [`SESSION`]/[`IS_HOST`] (read each
//! frame by the overlay's Present thread via [`session_flags`]) coordinated by [`SESSION_GEN`] (the
//! generation that signals an in-flight driver to tear down — see [`stale`]).
//!
//! ## Cadence is load-bearing
//! `pump` (receive) runs every [`POLL_INTERVAL`] for a responsive handshake; `maintain` runs every
//! [`MAINTAIN_INTERVAL`] (~1 Hz) because the `Peer`'s liveness/refill constants are denominated in
//! *maintain ticks* (≈30 ticks of silence before "Lost contact"; see `peer.rs`). Keep that ~1 s beat
//! stable or those wall-clock meanings drift.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use unseamless_core::build_check::{self, Build, Partner, Verdict};
use unseamless_core::config::Config;
use unseamless_core::diagnostics::{ConnectReport, ForwardedLogArtifact, LobbyProgress, LobbyRole, VersionCheck, peer_tag};
use unseamless_core::menu::{
    LINKING_MESSAGE, OPENING_WORLD_MESSAGE, SEARCHING_WORLD_MESSAGE, SessionPhase, SessionStatus,
    WORLD_OPEN_WAITING_MESSAGE,
};
use unseamless_core::notifications::Severity;
use unseamless_core::peer::{
    CONFIG_SYNCED_MESSAGE, PEER_ARRIVED_MESSAGE, PEER_DEPARTED_MESSAGE, PEER_RETURNED_MESSAGE, Peer, ProgressEvent,
    Session, lost_contact_message, version_mismatch_message,
};
use unseamless_core::protocol::{ModMessage, PROTOCOL_VERSION, SharedSettings};
use unseamless_core::transport::{PeerId, Transport};

use crate::notify::{clear_banner, set_banner, toast};
use crate::steam::{self, LinkStatus, LobbyDiscovery, LobbyIntent, LobbyResult, Networking};

/// Poll the receive side this often (responsive handshake / config sync).
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Run `Session::maintain` this often — the heartbeat + host config re-assert + liveness sweep. The
/// `Peer`'s tick-denominated constants assume ~1 Hz here (see the module note).
const MAINTAIN_INTERVAL: Duration = Duration::from_secs(1);
/// Persist the host's staged forwarded-log artifacts at most this often. Staging happens when the
/// in-memory bundle changes; this cadence is only disk IO, and it runs on the co-op driver thread.
const FORWARDED_LOG_FLUSH_INTERVAL: Duration = Duration::from_secs(2);
/// How often a forwarding client says how much of its log reached the host ([`note_forwarded`]).
const FORWARD_NOTE_INTERVAL: Duration = Duration::from_secs(60);

/// Banner ids for the persistent connection conditions, so each updates in place / clears cleanly.
const BANNER_VERSION: &str = "coop-version";
const BANNER_LIVENESS: &str = "coop-liveness";
/// The session-lifecycle banner (opening / searching / world-open / linking), cleared once connected
/// or the session ends.
const BANNER_SESSION: &str = "coop-session";
/// The build mismatch banner (overlay only; the player-facing notice goes through `build_info`). Its own id:
/// set and cleared by the build verdict ([`note_build_verdict`]), and cleared when a session starts or is left.
const BANNER_BUILD: &str = "coop-build";

// ---- Session lifecycle (user-facing) --------------------------------------------------------------
//
// Distinct from `PHASE` (the rung-2 *link* diagnostic): `SESSION` is the user-facing "are we in a
// session, and as what" that drives the menu's [`unseamless_core::menu::SessionContext`] gating (Open
// World / Join disabled while in a session; Leave enabled). Read non-blocking by the overlay's Present
// thread via [`session_context`]; written only by the co-op driver thread + the action entry points.

/// User-facing session lifecycle tag stored in [`SESSION`]. Mirrors [`crate::steam_ready::Status`]'s
/// `as_u8`/`from_u8` shape so the `AtomicU8` keeps a stable wire of the variant rather than a bare
/// primitive the call sites have to remember the meaning of. (Named `SessionState` to avoid colliding
/// with the rung-2 [`Session`] transport type.)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
enum SessionState {
    /// Solo — no session.
    #[default]
    Off = 0,
    /// Host setting up / joiner searching / rung-2 linking.
    Connecting = 1,
    /// Host: lobby open, waiting for a friend.
    Hosting = 2,
    /// Partner linked.
    Connected = 3,
}

impl SessionState {
    /// Stable `u8` tag for publishing through [`SESSION`].
    fn as_u8(self) -> u8 {
        self as u8
    }

    /// The display-only [`SessionPhase`] this lifecycle state shows as on the overlay's Actions-tab
    /// status row ([`session_status`]). A separate mapping (not one shared enum) on purpose: this
    /// enum is the connect layer's internal atomic wire, `SessionPhase` the stable UI seam — keeping
    /// them distinct lets the internals be rebuilt without the UI's type moving underneath it.
    fn phase(self) -> SessionPhase {
        match self {
            SessionState::Off => SessionPhase::Solo,
            SessionState::Connecting => SessionPhase::Connecting,
            SessionState::Hosting => SessionPhase::Hosting,
            SessionState::Connected => SessionPhase::Connected,
        }
    }

    /// Inverse of [`as_u8`](SessionState::as_u8); an unknown tag falls back to [`SessionState::Off`]
    /// (the safe default — "no session"), so an unexpected tag never fabricates an in-session state.
    fn from_u8(v: u8) -> Self {
        match v {
            1 => SessionState::Connecting,
            2 => SessionState::Hosting,
            3 => SessionState::Connected,
            _ => SessionState::Off,
        }
    }
}

static SESSION: AtomicU8 = AtomicU8::new(SessionState::Off as u8);
/// Whether the active session is ours to host (Open World) vs joined (Join world). Only meaningful when
/// [`SESSION`] is not [`SessionState::Off`].
static IS_HOST: AtomicBool = AtomicBool::new(false);

/// Bumped on every [`host`]/[`join`]/[`leave`] so an in-flight driver thread learns its session ended
/// (Leave) or was superseded (a new Open/Join): the driver captures its generation at spawn and tears
/// down — leaving its Steam lobby — once the global generation no longer matches ([`stale`]). One
/// session at a time, so a single counter is the whole stop mechanism.
static SESSION_GEN: AtomicU64 = AtomicU64::new(0);

/// The rung-4-resolved partner SteamID64 of the current session (0 = none). Set at [`run_session`]
/// entry; read via [`linked_peer`] (gated on [`is_linked`], so a stale value is never returned live).
/// Consumers that need the peer identity to drive the *game's* own transport (the rung-3
/// transport-standup probe) read it here rather than threading it through.
static LINKED_PEER: AtomicU64 = AtomicU64::new(0);
/// Review of plan 2026-12-08/05: when the side channel last received a frame (`net_watch::mono_ms() + 1`; 0 = nothing
/// since the link started), for parry_sole's suppression (a silent channel cannot carry the claims).
static HEARD_MONO: AtomicU64 = AtomicU64::new(0);

/// How long ago the side channel last received a frame (ms), or `None` with nothing heard on this link.
pub(crate) fn heard_ago_ms() -> Option<u64> {
    match HEARD_MONO.load(Ordering::Relaxed) {
        0 => None,
        at => Some(crate::net_watch::mono_ms().saturating_sub(at - 1)),
    }
}

/// Has the session that captured `generation` been ended or superseded? The driver checks this each tick.
fn stale(generation: u64) -> bool {
    SESSION_GEN.load(Ordering::Relaxed) != generation
}

/// The current side-channel generation ([`SESSION_GEN`]). A value read off the lobby, a join request or a
/// goodbye is tagged with the generation it belongs to, and is only believed while that is still this one.
pub fn generation() -> u64 {
    SESSION_GEN.load(Ordering::Relaxed)
}

/// Whether this game hosts a password lobby a guest can find right now (open and waiting, or linked).
pub fn lobby_open() -> bool {
    IS_HOST.load(Ordering::Relaxed)
        && matches!(SessionState::from_u8(SESSION.load(Ordering::Relaxed)), SessionState::Hosting | SessionState::Connected)
}

/// Live switch `session_repeat` (docs/plans/2026-12-04/01-session-reopen-and-items.md).
fn session_repeat() -> bool {
    crate::solo_rules::live(crate::solo_rules::Live::SessionRepeat)
}

/// A goodbye for the partner, waiting for the driver thread of the generation it was said in:
/// `(generation, code, who)`. The driver sends it as one [`crate::session_flow::KIND_SESSION`] message on its
/// way out, when it is linked; it never goes through the progress queue, so it cannot reach a later partner.
static BYE: Mutex<Option<(u64, u32, String)>> = Mutex::new(None);

/// The goodbye of `generation`, if one waits (taken; another generation's is left alone).
fn take_bye(generation: u64) -> Option<(u32, String)> {
    let mut bye = BYE.lock().unwrap_or_else(|e| e.into_inner());
    if bye.as_ref().is_some_and(|b| b.0 == generation) { bye.take().map(|b| (b.1, b.2)) } else { None }
}

// ---- Rejoin probe (docs/plans/2026-12-07b/01-rejoin-without-restart.md, PORT item 120) -------------------------
//
// Log only, live switch `rejoin_watch`: what Steam holds for the partner before a link's first send, the first send
// Steam refuses in a link, the sends this game makes after the partner's goodbye, and the failures summed when the
// link ends. Test 8: after a partner quit, the surviving game kept sending to it for 3-4 s; those sends opened a new
// Steam connection to a player who was gone, and every send of the next link to that player failed (EResult 35) for
// the whole handshake. Nothing here changes a send or a session.

/// The last goodbye this game received, from whom and when (any link of this process).
static BYE_SEEN: Mutex<Option<(PeerId, Instant)>> = Mutex::new(None);
/// When this game's side-channel link to a player ended: its goodbye arrived or its link's driver returned (cleared
/// when a new link to that player starts). Read by the old game-link ping's line (session_probe).
static LINK_ENDED: Mutex<Option<(PeerId, Instant)>> = Mutex::new(None);
/// Lines per kind and process ([`crate::door_watch::take_line`]).
const REJOIN_LINES_MAX: u32 = 20;
static BEFORE_FIRST_SEND_LINES: AtomicU32 = AtomicU32::new(0);
static FIRST_FAILED_LINES: AtomicU32 = AtomicU32::new(0);
static AFTER_BYE_LINES: AtomicU32 = AtomicU32::new(0);
static FAILED_SUM_LINES: AtomicU32 = AtomicU32::new(0);
static HANDSHAKE_LINES: AtomicU32 = AtomicU32::new(0);
/// The sends after a goodbye are counted this long at most (or until the link ends).
const AFTER_BYE_WINDOW: Duration = Duration::from_secs(10);
/// Distinct failure codes kept per link.
const FAIL_CODES_MAX: usize = 8;

/// How long ago this game's link to `peer` ended (its goodbye or its driver's return), if it did and no new link to
/// it has started since.
pub(crate) fn link_ended_ago(peer: u64) -> Option<Duration> {
    let ended = LINK_ENDED.lock().unwrap_or_else(|e| e.into_inner());
    ended.filter(|(who, _)| *who == peer).map(|(_, at)| at.elapsed())
}

fn note_link_ended(peer: PeerId, now: Instant) {
    let mut ended = LINK_ENDED.lock().unwrap_or_else(|e| e.into_inner());
    if !ended.is_some_and(|(who, _)| who == peer) {
        *ended = Some((peer, now));
    }
}

/// Since the last goodbye from `peer` this game received, in words.
fn since_bye_text(peer: PeerId, now: Instant) -> String {
    let seen = *BYE_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    match seen {
        Some((who, at)) if who == peer => format!("{:.1} s after its last goodbye", now.saturating_duration_since(at).as_secs_f64()),
        _ => "no goodbye from it seen in this game".to_string(),
    }
}

/// One link's sends as Steam answered them, and the sends after the partner's goodbye (pure: the times are passed in).
#[derive(Debug)]
struct SendWatch {
    started: Instant,
    /// Sends Steam refused in this link, and their distinct codes in order.
    failed: u32,
    codes: Vec<i32>,
    /// The first refusal (code, since the link start), waiting for its line; `first_seen` stays once one was seen.
    first: Option<(i32, Duration)>,
    first_seen: bool,
    /// The partner's goodbye in this link, the sends since, and whether their line was written.
    bye_at: Option<Instant>,
    after_bye: u32,
    after_bye_told: bool,
}

impl SendWatch {
    fn new(now: Instant) -> Self {
        SendWatch {
            started: now,
            failed: 0,
            codes: Vec::new(),
            first: None,
            first_seen: false,
            bye_at: None,
            after_bye: 0,
            after_bye_told: false,
        }
    }

    /// One send and Steam's answer (`steam::RESULT_OK` = sent).
    fn on_send(&mut self, result: i32, now: Instant) {
        if self.bye_at.is_some() && !self.after_bye_told {
            self.after_bye += 1;
        }
        if result == steam::RESULT_OK {
            return;
        }
        self.failed += 1;
        if !self.codes.contains(&result) && self.codes.len() < FAIL_CODES_MAX {
            self.codes.push(result);
        }
        if !self.first_seen {
            self.first_seen = true;
            self.first = Some((result, now.saturating_duration_since(self.started)));
        }
    }

    /// The link's first refusal, once: (code, since the link start).
    fn take_first(&mut self) -> Option<(i32, Duration)> {
        self.first.take()
    }

    /// The partner's goodbye arrived (the first one of the link counts).
    fn on_goodbye(&mut self, now: Instant) {
        if self.bye_at.is_none() {
            self.bye_at = Some(now);
        }
    }

    /// The sends after the goodbye, once: when the link ends (`ended`) or [`AFTER_BYE_WINDOW`] after the goodbye.
    /// (sends, the span they were counted over).
    fn after_bye_due(&mut self, now: Instant, ended: bool) -> Option<(u32, Duration)> {
        let at = self.bye_at?;
        let span = now.saturating_duration_since(at);
        if self.after_bye_told || !(ended || span >= AFTER_BYE_WINDOW) {
            return None;
        }
        self.after_bye_told = true;
        Some((self.after_bye, span.min(AFTER_BYE_WINDOW)))
    }

    /// The refused sends of the link and their codes ("3, 35"), if any.
    fn failures(&self) -> Option<(u32, String)> {
        (self.failed > 0).then(|| (self.failed, self.codes.iter().map(i32::to_string).collect::<Vec<_>>().join(", ")))
    }
}

/// The side channel's full Steam state for a rejoin line ("no status" without the status query).
fn full_status(link_status: Option<&crate::steam::LinkStatus>, peer: PeerId) -> String {
    link_status.map_or_else(|| "no status (the status query did not resolve)".to_string(), |ls| ls.describe_full(peer))
}

/// Every frame of a link's loop (rejoin_watch on): the first refused send's line and the after-goodbye count.
fn rejoin_lines(watch: &RefCell<SendWatch>, link_status: Option<&crate::steam::LinkStatus>, peer: PeerId, now: Instant, ended: bool) {
    let first = watch.borrow_mut().take_first();
    if let Some((code, after)) = first
        && crate::door_watch::take_line(&FIRST_FAILED_LINES, REJOIN_LINES_MAX, "coop: first failed send")
    {
        log::info!(
            "coop: first failed send to {} (EResult {code}) {:.3} s after the link start, {}: {}",
            peer_tag(peer),
            after.as_secs_f64(),
            since_bye_text(peer, now),
            full_status(link_status, peer),
        );
    }
    let due = watch.borrow_mut().after_bye_due(now, ended);
    if let Some((n, span)) = due
        && crate::door_watch::take_line(&AFTER_BYE_LINES, REJOIN_LINES_MAX, "coop: sends after the goodbye")
    {
        log::info!(
            "coop: sends after the goodbye from {}: {n} over {:.1} s; {}",
            peer_tag(peer),
            span.as_secs_f64(),
            full_status(link_status, peer),
        );
    }
}

/// A link's end (rejoin_watch on): the last of [`rejoin_lines`], then the refused sends summed (`summary`: false when
/// the caller's own line already carries them, the handshake give-up).
fn rejoin_link_end(watch: &RefCell<SendWatch>, link_status: Option<&crate::steam::LinkStatus>, peer: PeerId, summary: bool) {
    let now = Instant::now();
    note_link_ended(peer, now);
    if !crate::solo_rules::live_rejoin_watch() {
        return;
    }
    rejoin_lines(watch, link_status, peer, now, true);
    let failures = watch.borrow().failures();
    if summary
        && let Some((n, codes)) = failures
        && crate::door_watch::take_line(&FAILED_SUM_LINES, REJOIN_LINES_MAX, "coop: failed sends this link")
    {
        log::info!("coop: {n} failed sends to {} this link (EResult {codes}); {}", peer_tag(peer), full_status(link_status, peer));
    }
}

// ---- The link's life (docs/plans/2026-12-07b/06-rejoin-in-place-link.md, PORT item 125) ---------------------------
//
// Live switch `link_lifecycle` (rejoin_retry reads the ends). Owner, test 8: "Is there a reason we are forced to
// restart to leave and rejoin or is there a way to fix this as well." Test 8: after a partner's goodbye this game kept
// sending to it for 3-4 s; those sends opened a new Steam session to a player who was gone, it failed (state 5), was
// never closed, and refused every send of the next link to that player for the whole handshake. Now a received goodbye
// mutes the link in the pump that read it and ends it; every end closes the Steam session it opened (our own goodbye
// acknowledged first; toward a partner without this fix only a broken one, so a build 22 partner is never left
// refusing); a link start closes a broken leftover; a refused send closes, accepts and says hello again; a guest lost
// 30 s more ends its link; a lobby that is no longer ours ends a link that went silent (never one that answers). No
// wire change: the goodbye is still Progress kind
// `KIND_SESSION`, codes 1-3.

/// How a side-channel link, or the search for one, ended (for the close, the log and auto_session's retry).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LinkEnd {
    /// The partner's goodbye (its `BYE_*` code).
    ByeReceived(u32),
    /// Our own goodbye was sent (F10, the item, the menu Leave).
    OwnBye,
    /// This driver went stale with no goodbye of ours sent (a leave before the link, a newer Open/Join, the join
    /// driver's quiet leave after a failed game join).
    Leave,
    /// This game is shutting down (`SteamAPI_Shutdown`).
    Quit,
    /// The handshake never completed within [`HANDSHAKE_TIMEOUT`].
    GaveUp,
    /// The host's partner left its lobby and the game session, silent ([`Absence::Left`]).
    AbsenceLeft,
    /// A guest silent [`LOST_END_AFTER`] past "lost" and not joining, or whose host's lobby passed to it.
    LostEnd,
    /// The host's own lobby is no longer its own.
    LobbyLost,
    /// The search never saw a lobby with this password.
    NotFound,
    /// The search saw a lobby with this password and never entered it (full, or refused).
    Refused,
    /// The handshake never completed and the builds differ.
    Differ,
    /// Steam or the lobby could not be set up.
    SetupFailed,
}

impl LinkEnd {
    /// A failure whose sentence is held for the guest's retry series (`auto_session::retry_kind` gives these `Again`;
    /// `NotFound` is `Again` only inside a series that runs, review of 2026-12-07b/06: auto_session says it when none
    /// does).
    pub(crate) fn retryable(self) -> bool {
        matches!(self, LinkEnd::GaveUp | LinkEnd::LostEnd | LinkEnd::LobbyLost | LinkEnd::Refused | LinkEnd::NotFound)
    }
}

impl std::fmt::Display for LinkEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkEnd::ByeReceived(code) => write!(f, "the partner's goodbye, code {code}"),
            LinkEnd::OwnBye => f.write_str("our goodbye"),
            LinkEnd::Leave => f.write_str("left with no goodbye of ours"),
            LinkEnd::Quit => f.write_str("this game quits"),
            LinkEnd::GaveUp => f.write_str("the handshake gave up"),
            LinkEnd::AbsenceLeft => f.write_str("the partner left the lobby and the game session"),
            LinkEnd::LostEnd => f.write_str("lost"),
            LinkEnd::LobbyLost => f.write_str("our lobby is no longer ours"),
            LinkEnd::NotFound => f.write_str("no lobby with this password was listed"),
            LinkEnd::Refused => f.write_str("the listed lobby was never entered"),
            LinkEnd::Differ => f.write_str("the handshake gave up and the builds differ"),
            LinkEnd::SetupFailed => f.write_str("Steam or the lobby could not be set up"),
        }
    }
}

/// The last end of this process: (the side-channel generation it ended, how, when).
static LAST_END: Mutex<Option<(u64, LinkEnd, Instant)>> = Mutex::new(None);
/// When this process's own host lobby was last lost ([`LinkEnd::LobbyLost`]).
static LOBBY_LOST_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// The build verdict of the current search or link says the builds differ (set on every change of the verdict to Same
/// or Differ; cleared when a search or a link starts, [`forget_build_verdict`]).
static BUILDS_DIFFER: AtomicBool = AtomicBool::new(false);
/// Line caps, 20 a session per kind.
const LINK_LINES_MAX: u32 = 20;
static BYE_END_LINES: AtomicU32 = AtomicU32::new(0);
static LINK_END_LINES: AtomicU32 = AtomicU32::new(0);
static BROKEN_START_LINES: AtomicU32 = AtomicU32::new(0);
static REPAIR_LINES: AtomicU32 = AtomicU32::new(0);
static LOST_END_LINES: AtomicU32 = AtomicU32::new(0);
static OWNER_LINES: AtomicU32 = AtomicU32::new(0);
static HOST_GAVE_UP_LINES: AtomicU32 = AtomicU32::new(0);
/// Steam's `ESteamNetworkingConnectionState`: connected, closed by the peer, a problem detected locally.
const STATE_CONNECTED: i32 = 3;
const STATE_CLOSED_BY_PEER: i32 = 4;
const STATE_PROBLEM_LOCALLY: i32 = 5;
/// `k_EResultNoConnection` and `k_EResultConnectFailed` (steamclientpublic.h): the send results a repair answers.
const RESULT_NO_CONNECTION: i32 = 3;
const RESULT_CONNECT_FAILED: i32 = 35;
/// Repairs are at least this far apart, and at most this many in the handshake (and again once linked).
const REPAIR_GAP: Duration = Duration::from_secs(2);
const REPAIRS_MAX: u32 = 10;
/// Our own goodbye's acknowledgement is polled this often, at most this long, before the close.
const ACK_POLL: Duration = Duration::from_millis(10);
const ACK_MAX: Duration = Duration::from_secs(1);
/// A guest lost this long past the "lost" edge (itself 30 silent maintain ticks) and not joining ends its link.
const LOST_END_AFTER: Duration = Duration::from_secs(30);
/// Readings in a row (a second apart) that end a link over the lobby's owner.
const OWNER_READINGS: u32 = 3;
/// The first release whose partner takes a close of our own end (this fix).
const FIX_RELEASE: u64 = 23;

/// The last end of a link or a search in this process (auto_session's retry).
pub(crate) fn last_link_end() -> Option<(u64, LinkEnd, Instant)> {
    *LAST_END.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this process's own host lobby was lost within `d` (steam's existence check waits longer then).
pub(crate) fn lobby_lost_within(d: Duration) -> bool {
    LOBBY_LOST_AT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() <= d)
}

/// Whether the build verdict of the current search or link says the builds differ (auto_session never retries then).
pub(crate) fn builds_differ() -> bool {
    BUILDS_DIFFER.load(Ordering::Relaxed)
}

/// A new search or link starts with no build verdict (review of 2026-12-07b/06: a Differ read on an earlier partner, or
/// an earlier build of the same partner, stopped every later retry until some link read Same).
fn forget_build_verdict() {
    BUILDS_DIFFER.store(false, Ordering::Relaxed);
}

fn record_end(generation: u64, end: LinkEnd) {
    let now = Instant::now();
    *LAST_END.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, end, now));
    if end == LinkEnd::LobbyLost {
        *LOBBY_LOST_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
    }
}

/// A session Steam holds broken: closed by the peer, or a problem detected locally.
fn broken_state(state: i32) -> bool {
    state == STATE_CLOSED_BY_PEER || state == STATE_PROBLEM_LOCALLY
}

/// Whether a link's end closes the Steam session (pure; decision 1, as reviewed). The partner's goodbye that it quits
/// (`BYE_QUIT`: its process exits, nothing of it is left to refuse): always. Every other end, ours or the partner's
/// (a goodbye that leaves its process up, a give-up, the partner gone from the lobby, a lost or lost-lobby end, builds
/// that differ): only when the partner runs this fix, or the session is broken anyway. A partner without the fix
/// (build 22) never calls `CloseSessionWithUser` and sends without AutoRestartBrokenSession, so a session we closed
/// would sit "closed by peer" on its side and refuse its next link in the same process (Steam's header). A search
/// that never linked has nothing to close.
fn close_at_end(end: LinkEnd, state: i32, partner_has_fix: bool) -> bool {
    match end {
        LinkEnd::ByeReceived(code) if code == crate::session_flow::BYE_QUIT => true,
        LinkEnd::ByeReceived(_)
        | LinkEnd::GaveUp
        | LinkEnd::AbsenceLeft
        | LinkEnd::LostEnd
        | LinkEnd::LobbyLost
        | LinkEnd::Differ
        | LinkEnd::OwnBye
        | LinkEnd::Leave
        | LinkEnd::Quit => partner_has_fix || broken_state(state),
        LinkEnd::NotFound | LinkEnd::Refused | LinkEnd::SetupFailed => false,
    }
}

/// Whether a link start closes what Steam holds for the partner before accepting (pure): only a broken session (states
/// 4 and 5); a connecting one (1-3) may be the partner's own new connect.
fn close_before_accept(state: i32) -> bool {
    broken_state(state)
}

/// Whether a refused send repairs the session now (pure): a refusal (EResult 3 or 35), Steam's state none or broken (0,
/// 4, 5: never a connect in progress through the relay, which takes seconds) and [`REPAIR_GAP`] since the last repair.
fn repair_due(result: i32, state: i32, since_last: Option<Duration>) -> bool {
    (result == RESULT_NO_CONNECTION || result == RESULT_CONNECT_FAILED)
        && (state == 0 || broken_state(state))
        && since_last.is_none_or(|d| d >= REPAIR_GAP)
}

/// Whether the partner runs this fix (pure): the same build, or a token whose release number is 23 or later. A
/// development build, an older or an unknown partner: no.
fn partner_has_fix(verdict: &Verdict, partner: &Partner) -> bool {
    if *verdict == Verdict::Same {
        return true;
    }
    let Partner::Token(text) = partner else { return false };
    build_check::parse(text).is_some_and(|b| {
        !b.release.is_empty() && b.release.bytes().all(|c| c.is_ascii_digit()) && b.release.parse::<u64>().is_ok_and(|n| n >= FIX_RELEASE)
    })
}

/// Spec 2026-12-07c/01 (sweep A F4): the partner-fix answer a link keeps (pure). A known reading (a build token, an older
/// partner, or a verdict) gives its answer; an unknown one (the partner gone from the lobby: no token and no verdict)
/// keeps what the link knew. Build 23 recomputed it and read a lobby leave as "no fix", so a link to a build-23 partner
/// ended with "Steam session left open".
fn kept_fix(kept: Option<bool>, verdict: &Verdict, partner: &Partner) -> Option<bool> {
    if *partner == Partner::Unknown && *verdict == Verdict::Unknown {
        return kept;
    }
    Some(partner_has_fix(verdict, partner))
}

/// How the wait for our own goodbye's acknowledgement ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ack {
    /// Both reliable counts read 0.
    Acked,
    /// The session is not connected (nothing more will be acknowledged).
    NotConnected(i32),
    /// Still unacknowledged after [`ACK_MAX`].
    Capped,
    /// No status query.
    NoStatus,
}

/// Wait for our goodbye to be acknowledged (pure but for the two closures): `read` gives (state, pending reliable,
/// sent unacked reliable), `wait` waits one poll and returns the time waited so far.
fn wait_for_ack(mut read: impl FnMut() -> Option<(i32, i32, i32)>, mut wait: impl FnMut() -> Duration, max: Duration) -> (Ack, Duration) {
    let mut waited = Duration::ZERO;
    loop {
        let Some((state, pending, unacked)) = read() else { return (Ack::NoStatus, waited) };
        if state != STATE_CONNECTED {
            return (Ack::NotConnected(state), waited);
        }
        if pending == 0 && unacked == 0 {
            return (Ack::Acked, waited);
        }
        if waited >= max {
            return (Ack::Capped, waited);
        }
        waited = wait();
    }
}

/// What a link needs of Steam: the side channel's sends and receives, its session and its status (a fake in the tests).
trait Wire {
    fn send_code(&self, peer: PeerId, bytes: &[u8]) -> i32;
    fn receive(&self) -> Vec<(PeerId, Vec<u8>)>;
    fn accept(&self, peer: PeerId) -> bool;
    fn close(&self, peer: PeerId) -> bool;
    /// (state, end reason, end text); `None` without the status query.
    fn end_of(&self, peer: PeerId) -> Option<(i32, i32, String)>;
    /// (state, pending reliable, sent unacked reliable); `None` without the status query.
    fn queue(&self, peer: PeerId) -> Option<(i32, i32, i32)>;
}

/// The real [`Wire`]: Steam's `ISteamNetworkingMessages` and the session status query.
struct SteamWire {
    net: Networking,
    status: Option<LinkStatus>,
}

impl Wire for SteamWire {
    fn send_code(&self, peer: PeerId, bytes: &[u8]) -> i32 {
        self.net.send_code(peer, bytes)
    }
    fn receive(&self) -> Vec<(PeerId, Vec<u8>)> {
        self.net.receive()
    }
    fn accept(&self, peer: PeerId) -> bool {
        self.net.accept_session(peer)
    }
    fn close(&self, peer: PeerId) -> bool {
        self.net.close_session(peer)
    }
    fn end_of(&self, peer: PeerId) -> Option<(i32, i32, String)> {
        self.status.as_ref().map(|s| s.end_of(peer))
    }
    fn queue(&self, peer: PeerId) -> Option<(i32, i32, i32)> {
        self.status.as_ref().map(|s| s.queue(peer))
    }
}

/// The cells a link's loop shares with its transport (one thread).
#[derive(Default)]
struct LinkFlags {
    /// Set: the transport sends nothing (the link is ending).
    closing: Cell<bool>,
    /// Set by the loop: linked, and a goodbye ends this link (`link_lifecycle` on; a guest, or a host under
    /// `session_repeat`). Only then does a goodbye mute the transport.
    linked: Cell<bool>,
    /// A send Steam refused with 3 or 35 (its code), for the repair.
    broken: Cell<Option<i32>>,
    /// The partner's goodbye code, as the transport read it.
    bye: Cell<Option<u32>>,
}

/// A link starts (`link_lifecycle` on): a broken session Steam still holds for the partner is closed first (read,
/// close), then accepted as before. Returns what was closed.
fn start_link<W: Wire>(wire: &W, peer: PeerId) -> Option<(i32, i32, String)> {
    let closed = wire.end_of(peer).filter(|(state, _, _)| close_before_accept(*state)).inspect(|_| {
        wire.close(peer);
    });
    wire.accept(peer);
    closed
}

/// Every end of a link (`link_lifecycle` on): mute it; with our goodbye sent, wait for it to be acknowledged (at most
/// [`ACK_MAX`]); close the Steam session when [`close_at_end`] says so (its state and end reason read first, the close
/// erases them); record the end; one line.
#[allow(clippy::too_many_arguments)]
fn end_link<W: Wire>(wire: &W, peer: PeerId, generation: u64, why: LinkEnd, flags: &LinkFlags, fix: bool, said_bye: bool, repairs: u32) {
    flags.closing.set(true);
    let ack = said_bye.then(|| {
        let start = Instant::now();
        wait_for_ack(
            || wire.queue(peer),
            || {
                std::thread::sleep(ACK_POLL);
                start.elapsed()
            },
            ACK_MAX,
        )
    });
    let (state, reason, text) = wire.end_of(peer).unwrap_or((-1, 0, String::from("no status")));
    let close = close_at_end(why, state, fix);
    let closed = close && wire.close(peer);
    record_end(generation, why);
    note_link_ended(peer, Instant::now());
    let session = match (close, closed) {
        (true, true) => "closed".to_string(),
        (true, false) => "left open (the close is not available)".to_string(),
        (false, _) => format!("left open: partner build {}", if fix { "has the fix" } else { "without the fix" }),
    };
    let repaired = if repairs > 0 { format!("; {repairs} repair(s) this link") } else { String::new() };
    if let LinkEnd::ByeReceived(code) = why {
        if crate::door_watch::take_line(&BYE_END_LINES, LINK_LINES_MAX, "coop: goodbye ends the link") {
            log::info!(
                "coop: goodbye from {} ends the link (code {code}); no further send; {session} — state {state} end reason {reason} \"{text}\"{repaired}",
                peer_tag(peer)
            );
        }
        return;
    }
    let acked = match ack {
        None => "no goodbye of ours to acknowledge".to_string(),
        Some((Ack::Acked, d)) => format!("acknowledged in {} ms", d.as_millis()),
        Some((Ack::NotConnected(s), d)) => format!("not acknowledged (state {s}) after {} ms", d.as_millis()),
        Some((Ack::Capped, d)) => format!("not acknowledged after {} ms", d.as_millis()),
        Some((Ack::NoStatus, _)) => "acknowledgement not readable (no status query)".to_string(),
    };
    if crate::door_watch::take_line(&LINK_END_LINES, LINK_LINES_MAX, "coop: link ended") {
        log::info!(
            "coop: link to {} ended ({why}); {acked}; Steam session {session} — state {state} end reason {reason} \"{text}\"{repaired}",
            peer_tag(peer)
        );
    }
}

/// End the published session of generation `g` only (a guest's link that ended at the partner's goodbye or as lost): the
/// generation moves on only if it is still `g` (never a session a new F9 just started), then the state reads Off with
/// no toast. The join driver then sees a newer generation (no quiet leave of its own).
fn end_generation(g: u64) -> bool {
    if !end_generation_in(&SESSION_GEN, g) {
        return false;
    }
    SESSION.store(SessionState::Off.as_u8(), Ordering::Relaxed);
    IS_HOST.store(false, Ordering::Relaxed);
    PHASE.store(Phase::Off.as_u8(), Ordering::Relaxed);
    clear_banner(BANNER_SESSION);
    clear_banner(BANNER_VERSION);
    clear_banner(BANNER_BUILD);
    clear_banner(BANNER_LIVENESS);
    true
}

/// [`end_generation`]'s step on the counter (pure but for the atomic): `g` -> `g + 1`, only from `g`.
fn end_generation_in(counter: &AtomicU64, g: u64) -> bool {
    counter.compare_exchange(g, g + 1, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

/// A guest's lost link ends (pure): lost for [`LOST_END_AFTER`] past the edge, and its join driver Idle or Wanted (a
/// join in flight or in the game session is ended by the join driver when the game's session ends).
fn lost_guest_ends(is_host: bool, lost_for: Option<Duration>, join: crate::session_probe::JoinState) -> bool {
    use crate::session_probe::JoinState;
    !is_host && lost_for.is_some_and(|d| d >= LOST_END_AFTER) && matches!(join, JoinState::Idle | JoinState::Wanted)
}

/// One reading of the lobby's owner (pure): a host counts readings that are not itself (another owner, or none: its
/// Steam dropped out of its own lobby), a guest readings that are itself (the host's lobby passed to it). True at
/// [`OWNER_READINGS`] in a row.
fn owner_lost(is_host: bool, owner_is_self: Option<bool>, count: &mut u32) -> bool {
    let off = if is_host { owner_is_self != Some(true) } else { owner_is_self == Some(true) };
    *count = if off { *count + 1 } else { 0 };
    *count >= OWNER_READINGS
}

/// Whether the lobby's owner ends the link (pure; review of 2026-12-07b/06): the owner readings say the lobby is lost
/// AND the link is silent (lost, or nothing heard for [`ABSENT_SILENCE`]): Steam's lobby is only discovery, and a link
/// that answers is never ended over it (the rule `Absence::Answers` already keeps). A guest also only while its join
/// driver is Idle or Wanted (a join in flight or in the game session is ended by the join driver, as [`lost_guest_ends`]).
fn owner_ends_link(is_host: bool, lobby_lost: bool, lost: bool, silent_for: Duration, join: crate::session_probe::JoinState) -> bool {
    use crate::session_probe::JoinState;
    lobby_lost && (lost || silent_for >= ABSENT_SILENCE) && (is_host || matches!(join, JoinState::Idle | JoinState::Wanted))
}

/// A host whose link ended (a goodbye, an absence, a give-up) while its lobby read as not its own (pure): it does not
/// wait in that lobby (no guest can find it there); its session ends and auto_session opens a new one.
fn kept_lobby_lost(is_host: bool, owner_readings: u32) -> bool {
    is_host && owner_readings >= OWNER_READINGS
}

/// [`kept_lobby_lost`]'s end: one line, the lost lobby noted (the existence check's 30 s wait), the generation ended.
fn end_in_lost_lobby(generation: u64) -> SessionEnd {
    if crate::door_watch::take_line(&OWNER_LINES, LINK_LINES_MAX, "coop: lobby owner") {
        log::info!("coop: our lobby is no longer ours (x3) and its link ended; not waiting in it");
    }
    *LOBBY_LOST_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    end_generation(generation);
    SessionEnd::Ended
}

/// The goodbye in a batch of the partner's frames, if any (read only: the frames go on to the `Peer` as they are).
fn goodbye_in(frames: &[(PeerId, Vec<u8>)]) -> Option<u32> {
    frames.iter().find_map(|(_, bytes)| match ModMessage::decode(bytes) {
        Ok(ModMessage::Progress { kind, id, .. }) if kind == crate::session_flow::KIND_SESSION => Some(id),
        _ => None,
    })
}

/// The co-op session flags the menu gates on. A named struct (not a `(bool, bool)` tuple) so the two
/// same-typed fields can't be silently swapped at the call site — a swap there would invert every menu
/// gate (enable Open/Join in a session, Leave out of it).
#[derive(Debug, Clone, Copy)]
pub struct SessionFlags {
    /// In a session (hosting/joining/connected) — gates Open World/Join off and Leave on.
    pub in_session: bool,
    /// The active session is ours to host (Open World) vs joined (Join world). Only meaningful when
    /// `in_session`.
    pub is_host: bool,
}

/// The current session flags for the menu's `SessionContext`, read from the overlay's Present thread.
pub fn session_flags() -> SessionFlags {
    SessionFlags {
        in_session: SessionState::from_u8(SESSION.load(Ordering::Relaxed)) != SessionState::Off,
        is_host: IS_HOST.load(Ordering::Relaxed),
    }
}

/// The connect-layer state for the overlay's Actions-tab **status row** — the richer, display-only
/// companion to [`session_flags`] (which stays the minimal gating view), read the same way: relaxed
/// atomics, safe from the Present thread every frame. The party size is the 1:1 side-channel's for
/// now — `2` once the partner links, `1` otherwise; the rung-3 roster will feed the real count
/// through this same accessor without the UI changing.
pub fn session_status() -> SessionStatus {
    let mut phase = SessionState::from_u8(SESSION.load(Ordering::Relaxed)).phase();
    // The lifecycle stays `Connected` while the partner is merely silent — the liveness sweep raises
    // the "Lost contact" banner but doesn't end the session (they may return). Fold the link
    // diagnostic in so the status row can't claim a live 2-player session that banner contradicts.
    if phase == SessionPhase::Connected && Phase::from_u8(PHASE.load(Ordering::Relaxed)) == Phase::Lost {
        phase = SessionPhase::ContactLost;
    }
    SessionStatus {
        phase,
        is_host: IS_HOST.load(Ordering::Relaxed),
        party_size: if phase == SessionPhase::Connected { 2 } else { 1 },
    }
}

/// Host setup budget: a host should reach an open lobby near-instantly (one existence-check list + a
/// `CreateLobby`); past this, Steam matchmaking is wedged. Once the lobby is open the timeout is
/// dropped (a host then waits for a friend indefinitely).
const HOST_SETUP_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a host waits in the open-and-waiting state before showing the one-time "both opened a
/// world?" nudge. Not a timeout — a legit host may wait far longer for a friend; this only updates the
/// banner. Sized well past the per-list retry + Valve indexing lag so a joiner who is simply still
/// searching has had ample time to appear before we suggest the swap.
const HOST_NUDGE_DELAY: Duration = Duration::from_secs(45);
/// Join search budget: short retry + give up (we only search for an already-open world). Past this, no
/// matching world was found — tell the user rather than spin forever.
const JOIN_TIMEOUT: Duration = Duration::from_secs(20);
/// Handshake budget once the partner is resolved: if the peer's `Hello` never arrives (one-way NAT,
/// peer crashed, P2P never opened), give up rather than sit "Linking…" forever. Generous headroom for a
/// slow P2P route to open.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);

/// Published connection phase for the diagnostic report's `coop` line (read from the game thread).
/// The driver is on its own thread, so this single relaxed atomic is the whole cross-thread readout.
/// Published connection-phase tag stored in [`PHASE`]. Same `as_u8`/`from_u8` shape as [`Session`] /
/// [`crate::steam_ready::Status`], so the diagnostic readout matches a named variant rather than a bare
/// `u8` the reader has to decode by hand.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
enum Phase {
    /// Discovery never started (no password / gated off) — driver never ran.
    #[default]
    Off = 0,
    /// Resolving identity + networking; partner not yet heard from.
    Linking = 1,
    /// Handshake complete (partner's Hello seen).
    Linked = 2,
    /// Was linked, partner went silent.
    Lost = 3,
    /// Discovery was attempted, but startup failed (no Steam ID / networking / timeout).
    Failed = 4,
}

impl Phase {
    /// Stable `u8` tag for publishing through [`PHASE`].
    fn as_u8(self) -> u8 {
        self as u8
    }

    /// Inverse of [`as_u8`](Phase::as_u8); an unknown tag falls back to [`Phase::Off`] (the safe
    /// default — "discovery never started").
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Phase::Linking,
            2 => Phase::Linked,
            3 => Phase::Lost,
            4 => Phase::Failed,
            _ => Phase::Off,
        }
    }
}

static PHASE: AtomicU8 = AtomicU8::new(Phase::Off as u8);

/// One-line co-op connection status for the diagnostic report's `coop` field (inside the `steam`
/// section), so a rig run (or a friend's shared log) shows at a glance whether the side-channel
/// linked up — and, crucially, distinguishes "not configured" from "configured but failed to start".
pub fn status_line() -> &'static str {
    match Phase::from_u8(PHASE.load(Ordering::Relaxed)) {
        Phase::Linking => "linking (Steam P2P)",
        Phase::Linked => "linked",
        Phase::Lost => "partner lost (silent)",
        Phase::Failed => "attempted, but couldn't start (see log)",
        Phase::Off => off_text(ATTEMPTED.load(Ordering::Relaxed)),
    }
}

/// [`status_line`]'s text for [`Phase::Off`]. Every leave sets `Off`, and a password that is too short stops the game
/// at start (`guard.rs`), so "no co-op password" was never the reason in a running game (build 19's guest dump after
/// going home said so). Before this process's first connection attempt nothing started; after it, one ended.
fn off_text(attempted: bool) -> &'static str {
    if attempted { "off (no session running; the last one ended)" } else { "off (no session started yet)" }
}

/// Whether the rung-2 side-channel handshake is currently complete (`Phase::Linked`), read from the
/// game thread like [`status_line`]. `Lost` reads as *not* linked: the partner has gone silent, so a
/// consumer gating work on a live peer (e.g. [`crate::session_probe::SessionCreateDriver`]) should
/// hold fire until the link recovers.
pub fn is_linked() -> bool {
    Phase::from_u8(PHASE.load(Ordering::Relaxed)) == Phase::Linked
}

/// The rung-4-resolved partner SteamID64, or `None` when not currently linked. For consumers that need
/// the peer identity to drive the *game's* own transport at it (the rung-3 transport-standup probe).
pub fn linked_peer() -> Option<u64> {
    if !is_linked() {
        return None;
    }
    match LINKED_PEER.load(Ordering::Relaxed) {
        0 => None,
        id => Some(id),
    }
}

// ---- Connect report (the per-stage "why did this attempt fail" telemetry) -------------------------
//
// Where `PHASE`/[`status_line`] is the one-word verdict, the [`ConnectReport`] records each stage and
// its timing so a *single* shared log from a failed two-player test distinguishes one-way NAT vs
// no-receive vs version mismatch vs an empty lobby filter without a second run. The driver lives on its
// own thread, so the report is shared behind a `Mutex` and snapshotted from the game thread for the
// diagnostic dump. Pure model + renderer are host-tested in [`unseamless_core::diagnostics`].

/// Live connect report, written by the driver/lobby code and snapshotted for the diag dump.
static REPORT: Mutex<ConnectReport> = Mutex::new(ConnectReport::new());
/// `true` once a connection attempt has begun (a peer was configured, or rung-4 discovery started), so
/// [`connect_report`] stays silent for a solo session that never tried to link.
static ATTEMPTED: AtomicBool = AtomicBool::new(false);
/// Epoch the report's `+Ns` stage timings are relative to — re-pinned at the start of *each* attempt.
/// Relative ordering (which stage came when) is what diagnoses a stuck link; wall-clock isn't needed.
/// A `Mutex<Option<Instant>>` (not a `OnceLock`) so a second Open/Join after a Leave re-arms it instead
/// of measuring against the first attempt's epoch.
static EPOCH: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Clone)]
struct ForwardedLogSnapshot {
    run_id: String,
    revision: u64,
    records: usize,
    /// How many forwarded records the host's privacy scrub had to change on arrival (`LogBundle::privacy_rewrites`).
    rewrites: u64,
    artifacts: Vec<ForwardedLogArtifact>,
}

static FORWARDED_LOGS: Mutex<Option<ForwardedLogSnapshot>> = Mutex::new(None);

/// Mark the start of a connection attempt: arm [`connect_report`], **reset the report**, and (re-)pin the
/// timing epoch. Connection is now repeatable per process (Leave → Open/Join), so each attempt starts
/// from a clean report + a fresh epoch — otherwise a retry's stage stamps read against the first
/// attempt's epoch and its `messages_sent/received` accumulate across attempts (misleading the one
/// shareable friend-test artifact).
fn begin_attempt() {
    ATTEMPTED.store(true, Ordering::Relaxed);
    with_report(|r| *r = ConnectReport::new());
    *EPOCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    // With repeatable sessions (live switch `session_repeat`) a new attempt keeps the logs a guest forwarded
    // in an earlier link of this run: each later link writes its own files (`run_session`, "-L<n>").
    if !session_repeat() {
        *FORWARDED_LOGS.lock().unwrap_or_else(|e| e.into_inner()) = None;
        clear_current_run_forwarded_logs();
    }
}

/// How many side-channel links this process has started (`run_session` entries).
static LINKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Elapsed since [`begin_attempt`], for stamping a stage. `0` if somehow called before an attempt began
/// (shouldn't happen — every stage note follows `begin_attempt` — but keeps this total).
fn elapsed() -> Duration {
    EPOCH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map_or(Duration::ZERO, |t| t.elapsed())
}

/// Mutate the shared report under its lock, recovering a poisoned lock rather than wedging diagnostics
/// (a panic mid-update must never make the report unreadable for the rest of the session).
pub(crate) fn with_report(f: impl FnOnce(&mut ConnectReport)) {
    let mut g = REPORT.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g);
}

/// Snapshot the connect report for the diagnostic dump — `None` until an attempt has begun (so a solo
/// log isn't cluttered with an all-"not reached" block). Non-blocking-ish (a short lock); safe from the
/// game-thread diag caller.
pub fn connect_report() -> Option<ConnectReport> {
    if !ATTEMPTED.load(Ordering::Relaxed) {
        return None;
    }
    Some(REPORT.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

/// Record a terminal failure reason (plain words) on the report, so a coarse `failed` phase carries its
/// "why" into the shared log.
fn record_failure(why: impl Into<String>) {
    let why = why.into();
    with_report(|r| r.failure = Some(why));
}

fn stage_forwarded_logs(peer: &Peer, run_id: &str, last_staged_revision: &mut u64) {
    let revision = peer.log_bundle().revision();
    if revision == *last_staged_revision {
        return;
    }
    *last_staged_revision = revision;
    let records = peer.log_bundle().len();
    let next = if records == 0 {
        None
    } else {
        Some(ForwardedLogSnapshot {
            run_id: run_id.to_string(),
            revision,
            records,
            rewrites: peer.log_bundle().privacy_rewrites(),
            artifacts: peer.log_bundle().forwarded_artifacts(run_id),
        })
    };
    *FORWARDED_LOGS.lock().unwrap_or_else(|e| e.into_inner()) = next;
}

fn forwarded_log_snapshot() -> Option<ForwardedLogSnapshot> {
    FORWARDED_LOGS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn forwarded_log_summary(snapshot: &ForwardedLogSnapshot) -> String {
    let mut out = format!(
        "run_id = {}\nrecords = {}\nfiles = {}\n",
        snapshot.run_id,
        snapshot.records,
        snapshot.artifacts.len()
    );
    for artifact in &snapshot.artifacts {
        out.push_str(&format!(
            "{} (peer {}, {} records)\n",
            artifact.file_name, artifact.peer, artifact.records
        ));
    }
    out
}

fn write_forwarded_log_snapshot(dir: &Path, snapshot: &ForwardedLogSnapshot) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for artifact in &snapshot.artifacts {
        std::fs::write(dir.join(&artifact.file_name), with_clock(&snapshot.run_id, &artifact.peer, &artifact.contents))?;
    }
    Ok(())
}

/// A forwarded file as written (spec 2026-12-07b/04 item 3, live switch `forward_priority`): its clock line first, and
/// one in the stream every 5 minutes (forward.rs). Off: the bundle's contents as they are (build 22).
fn with_clock(run_id: &str, peer: &str, contents: &str) -> String {
    if !crate::solo_rules::live_forward_priority() {
        return contents.to_string();
    }
    let now = Instant::now();
    let live = crate::net_watch::peer_clock_by_tag(peer);
    let mut guard = crate::forward::CLOCK_MARKS.lock().unwrap_or_else(|e| e.into_inner());
    let marks = guard.get_or_insert_with(Default::default);
    let line = crate::forward::clock_line(peer, marks.clock(peer, live, now));
    let kept = marks.marks(run_id, peer, now, crate::forward::last_seq(contents), &line);
    drop(guard);
    crate::forward::with_clock_lines(contents, &line, &kept)
}

fn clear_current_run_forwarded_logs() {
    let (Some(dir), Some(run_id)) = (crate::logger::active_log_dir(), crate::logger::active_run_id()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("unseamless_coop-forwarded-{run_id}-");
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue };
        if name.starts_with(&prefix) && name.ends_with(".log") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// How often at most the host says how many forwarded records it had to rewrite on arrival.
const REWRITE_LOG_INTERVAL: Duration = Duration::from_secs(60);

fn persist_forwarded_logs(
    dir: Option<&Path>,
    last_written_revision: &mut u64,
    announced: &mut bool,
    last_logged_rewrites: &mut Option<u64>,
    last_rewrite_log: &mut Instant,
) {
    let Some(dir) = dir else { return };
    let Some(snapshot) = forwarded_log_snapshot() else { return };
    if snapshot.records == 0 || snapshot.revision == *last_written_revision {
        return;
    }
    match write_forwarded_log_snapshot(dir, &snapshot) {
        Ok(()) => {
            *last_written_revision = snapshot.revision;
            if !*announced {
                *announced = true;
                log::info!("forwarded logs: writing client artifacts under {}", dir.display());
            }
            // The guest scrubs its lines before it sends them, so 0 is the expected count; anything else
            // means its scrub missed a line (or is switched off) and this PC still cleaned it. Said when
            // the count changes, at most once a minute.
            if *last_logged_rewrites != Some(snapshot.rewrites)
                && (last_logged_rewrites.is_none() || last_rewrite_log.elapsed() >= REWRITE_LOG_INTERVAL)
            {
                *last_logged_rewrites = Some(snapshot.rewrites);
                *last_rewrite_log = Instant::now();
                log::info!(
                    "forwarded logs: {} record(s), privacy rewrites on arrival: {}",
                    snapshot.records,
                    snapshot.rewrites
                );
            }
        }
        Err(e) => log::warn!("forwarded logs: couldn't write client artifacts under {}: {e}", dir.display()),
    }
}

/// Force-write the latest host-published forwarded-log snapshot for Export diagnostics, returning a
/// short index that the one-file export can include. This reads only process-local memory and writes
/// to disk from the export worker thread, not from the Present hook itself.
pub fn persist_forwarded_logs_for_export(module: usize) -> Option<String> {
    let snapshot = forwarded_log_snapshot()?;
    let dir = crate::logger::active_log_dir().unwrap_or_else(|| {
        crate::mods::self_dir(module)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("unseamless-coop")
            .join("logs")
    });
    match write_forwarded_log_snapshot(&dir, &snapshot) {
        Ok(()) => Some(forwarded_log_summary(&snapshot)),
        Err(e) => {
            log::error!("forwarded logs: failed to write client artifacts for export under {}: {e}", dir.display());
            Some(format!("{}\nwrite_failed = {e}", forwarded_log_summary(&snapshot).trim_end()))
        }
    }
}

// Rung-4 lobby-discovery stage notes — called from [`crate::steam`]'s poll-based discovery (on the co-op
// driver thread). Centralized here so all report mutation + timing stamping lives in one place. These
// run on the rung-4 lobby-discovery path driven by [`host`]/[`join`].

/// Record which side of lobby discovery we're playing (creates the `lobby` sub-report). The role is the
/// user's choice (`Host` for Open World, `Joiner` for Join world), recorded once when discovery acts on
/// it. Idempotent for a repeated *same* role (a `CreateLobby` retry re-announces `Host`) so it doesn't
/// wipe earlier stamps.
pub(crate) fn note_lobby_role(role: LobbyRole) {
    with_report(|r| {
        if r.lobby.as_ref().map(|l| l.role) != Some(role) {
            r.lobby = Some(LobbyProgress::new(role));
        }
    });
}
/// Host: the lobby was created and its password data published.
pub(crate) fn note_lobby_created() {
    let at = elapsed();
    with_report(|r| {
        if let Some(l) = r.lobby.as_mut() {
            l.created_at = Some(at);
        }
    });
}
/// Joiner: the filtered lobby list returned, with `candidates` matches (`0` = empty filter).
pub(crate) fn note_lobby_list(candidates: u32) {
    let at = elapsed();
    with_report(|r| {
        if let Some(l) = r.lobby.as_mut() {
            l.list_returned_at = Some(at);
            l.candidates = Some(candidates);
        }
    });
}
/// Joiner: we entered the lobby.
pub(crate) fn note_lobby_joined() {
    let at = elapsed();
    with_report(|r| {
        if let Some(l) = r.lobby.as_mut() {
            l.joined_at = Some(at);
        }
    });
}
/// The host's SteamID was read out of the lobby (the value that seeds rung 2).
pub(crate) fn note_lobby_host_resolved() {
    with_report(|r| {
        if let Some(l) = r.lobby.as_mut() {
            l.host_id_resolved = true;
        }
    });
}
/// A rung-4 lobby-discovery step failed — record the plain-words "why" on the report.
pub(crate) fn note_lobby_failure(why: impl Into<String>) {
    record_failure(why);
}

/// How often the discovery driver polls the lobby state machine while resolving a partner.
const LOBBY_DISCOVERY_POLL: Duration = Duration::from_millis(250);

/// **Open World** (host): create a password-keyed lobby and wait for a friend to join. Triggered by the
/// menu action, not at launch — a solo session pays nothing. The session password (the lobby key) is
/// guaranteed valid by the startup guard ([`crate::guard`]).
pub fn host(config: &Config) {
    start_session(config, LobbyIntent::Host);
}

/// **Join world** (client): search for an existing password-keyed lobby and enter it. Triggered by the
/// menu action.
pub fn join(config: &Config) {
    let generation = start_session(config, LobbyIntent::Join);
    // The game join that follows the link belongs to this request (game thread: every caller is a frame task).
    if session_repeat() {
        crate::session_probe::request_join(generation);
    }
}

/// Begin a session in the chosen role: bump the generation (superseding any prior session and signalling
/// any in-flight driver to tear down), publish the connecting state for the menu gating, and spawn one
/// detached driver thread. The create + poll mechanism is rig-proven
/// (`steam::run_lobby_callback_probe`); the joiner-finds-host leg across two machines is still validated
/// by the two-player friend test (RIG-VERIFY in `steam.rs`). Returns the new session's generation.
fn start_session(config: &Config, intent: LobbyIntent) -> u64 {
    let generation = SESSION_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let is_host = matches!(intent, LobbyIntent::Host);
    // Store IS_HOST *before* SESSION goes non-Off: a reader that checks `in_session` (SESSION) first and
    // then `is_host` (as `session_flags` and the rig-guide intent read do) must never see "in a session"
    // with a stale `is_host`. On x86_64 TSO this store order makes the flag/data handoff correct without
    // explicit Acquire/Release. Keep this order (and the SESSION-first order in `leave`/`fail_session`).
    IS_HOST.store(is_host, Ordering::Relaxed);
    SESSION.store(SessionState::Connecting.as_u8(), Ordering::Relaxed);
    // A new session starts without the last one's version and build banners (they stay up after a failed
    // session, so the reason is still readable until the retry).
    clear_banner(BANNER_VERSION);
    clear_banner(BANNER_BUILD);
    // Shared constants (not local literals) so the Actions-tab status row, which renders the same
    // copy from `SessionStatus::line`, can never drift from these banners.
    set_banner(
        BANNER_SESSION,
        Severity::Info,
        if is_host { OPENING_WORLD_MESSAGE } else { SEARCHING_WORLD_MESSAGE },
    );
    let password = config.session.password.clone();
    // Only a client forwards its debug log to the host, and only when asked; the host has nothing to
    // forward. Captured here and applied in `run_session` once we know the role held.
    let forward_pref = config.debug.forward_to_host;
    spawn_driver("unseamless-coop-lobby", move || run_discovery(password, intent, forward_pref, generation));
    generation
}

/// [`leave`], telling the partner why first: the driver thread of the session that ends sends one goodbye
/// (`code` = `session_flow::BYE_*`, `who` = this player's name) before it leaves its lobby, if it is linked.
pub fn leave_with(code: u32, who: String) {
    *BYE.lock().unwrap_or_else(|e| e.into_inner()) = Some((SESSION_GEN.load(Ordering::Relaxed), code, who));
    leave();
}

/// [`leave`] with no goodbye (the session ended on the other side, or a join gave up).
pub fn leave_quiet() {
    *BYE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    leave();
}

/// **Leave world**: end the active session. Bumps the generation (the in-flight driver sees it go
/// [`stale`], leaves its Steam lobby, and exits) and resets the published state + banners so the menu
/// re-enables Open World/Join. Safe to call with no active session (just resets state).
pub fn leave() {
    SESSION_GEN.fetch_add(1, Ordering::Relaxed);
    SESSION.store(SessionState::Off.as_u8(), Ordering::Relaxed);
    IS_HOST.store(false, Ordering::Relaxed);
    PHASE.store(Phase::Off.as_u8(), Ordering::Relaxed);
    clear_banner(BANNER_SESSION);
    clear_banner(BANNER_VERSION);
    clear_banner(BANNER_BUILD);
    clear_banner(BANNER_LIVENESS);
    toast(Severity::Info, "Left the session.");
}

/// Reset the published session state to "off" after a *failed* host/join attempt, toast the plain-words
/// reason, and clear the setup banner — so the menu re-enables Open World/Join for a retry. Distinct from
/// [`leave`] (a user-initiated end): this is the driver giving up. Does **not** bump the generation (the
/// driver is already exiting).
///
/// **No-op when [`stale`]:** if the session that captured `generation` was already ended (Leave) or
/// superseded (a new Open/Join), that newer session owns the published state, so a dying driver must not
/// clobber it back to "off". The guard lives here (not at each call site) so no caller can forget it —
/// the time-of-check/time-of-use gap between a caller's own `stale` check and these stores is what let a
/// timed-out driver reset a freshly-started session.
///
/// `end` (docs/plans/2026-12-07b/06-rejoin-in-place-link.md): the end's kind, recorded for auto_session's retry; a
/// retryable one ([`LinkEnd::retryable`]) has its sentence held for the retry series (`session_flow::driver_failed`).
fn fail_session(generation: u64, why: impl Into<String>, end: LinkEnd) {
    if stale(generation) {
        return;
    }
    let why = why.into();
    record_failure(why.clone());
    record_end(generation, end);
    // The toast below is invisible with the overlay off: session_flow says it on the game's message line.
    crate::session_flow::driver_failed(&why, end.retryable());
    PHASE.store(Phase::Failed.as_u8(), Ordering::Relaxed);
    SESSION.store(SessionState::Off.as_u8(), Ordering::Relaxed);
    IS_HOST.store(false, Ordering::Relaxed);
    clear_banner(BANNER_SESSION);
    toast(Severity::Warning, why);
}

/// Spawn a detached, named driver thread, logging (not panicking) if the OS refuses the thread.
/// Side-channel driver threads alive right now (they call Steam from their own thread).
static DRIVERS_LIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Counts one live driver thread for as long as it exists.
struct DriverAlive;

impl Drop for DriverAlive {
    fn drop(&mut self) {
        DRIVERS_LIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Fork (2026-12-01): end the side channel and wait (up to `max`) for its driver threads to exit, so
/// none of them calls Steam while the game shuts Steam down. Called from the `SteamAPI_Shutdown` hook
/// (`steam::install_shutdown_hook`). The host closed with the side channel open crashed in
/// `steam_api64.dll` during shutdown (a driver thread calling an unloaded Steam client); the guest, whose
/// channel the leave key had closed, exited cleanly. Returns how many threads were still alive.
pub fn shutdown_and_wait(max: Duration) -> u32 {
    // The partner is told this game quits (the driver thread sends it on its way out, if it is linked).
    *BYE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((SESSION_GEN.load(Ordering::Relaxed), crate::session_flow::BYE_QUIT, String::new()));
    SESSION_GEN.fetch_add(1, Ordering::Relaxed);
    SESSION.store(SessionState::Off.as_u8(), Ordering::Relaxed);
    let start = Instant::now();
    while DRIVERS_LIVE.load(Ordering::Relaxed) > 0 && start.elapsed() < max {
        std::thread::sleep(Duration::from_millis(10));
    }
    DRIVERS_LIVE.load(Ordering::Relaxed)
}

fn spawn_driver(name: &str, body: impl FnOnce() + Send + 'static) {
    DRIVERS_LIVE.fetch_add(1, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        let _alive = DriverAlive;
        body()
    });
    if spawned.is_err() {
        DRIVERS_LIVE.fetch_sub(1, Ordering::Relaxed);
    }
    if let Err(e) = spawned {
        log::warn!("coop: couldn't spawn the {name} thread: {e}");
    }
}

/// Rung-4 driver: resolve the partner via password-keyed Steam-lobby discovery in the role the user
/// chose (`intent`), then hand off to the rung-2 [`run_session`]. Tears down cleanly if the user Leaves
/// (the captured `generation` goes [`stale`]); every failure to start surfaces a plain-words toast via
/// [`fail_session`] and resets the menu so the user can retry.
fn run_discovery(password: String, intent: LobbyIntent, forward_pref: bool, generation: u64) {
    run_discovery_inner(password, intent, forward_pref, generation);
    // A goodbye of this generation that no linked session sent (the leave came before the link) is dropped.
    let _ = take_bye(generation);
}

fn run_discovery_inner(password: String, intent: LobbyIntent, forward_pref: bool, generation: u64) {
    begin_attempt();
    PHASE.store(Phase::Linking.as_u8(), Ordering::Relaxed);
    // Spec 2026-12-07b/06 (review): a build verdict belongs to the link it was read on; a new search starts unjudged.
    forget_build_verdict();

    let Some(self_id) = wait_self_id(generation) else {
        // `None` means either we went stale (user left — `fail_session` then no-ops) or the SteamID
        // genuinely never resolved; the toast is correct only in the latter, which the guard handles.
        log::warn!("coop: own SteamID never resolved (or session left); lobby discovery not started");
        fail_session(
            generation,
            "Steam isn't ready (own SteamID never resolved). Is Steam running and logged in?",
            LinkEnd::SetupFailed,
        );
        return;
    };
    with_report(|r| r.self_id_at = Some(elapsed()));

    let Some(mut discovery) = LobbyDiscovery::start(self_id, &password, intent, generation) else {
        log::warn!("coop: Steam matchmaking unavailable; lobby discovery not started");
        fail_session(generation, "Steam matchmaking unavailable (Steam not up or an export is missing).", LinkEnd::SetupFailed);
        return;
    };

    // Per-role setup budget: a host's is dropped once the lobby is open (then it waits for a friend
    // indefinitely); a joiner's bounds the whole search.
    let mut deadline = Some(
        Instant::now()
            + match intent {
                LobbyIntent::Host => HOST_SETUP_TIMEOUT,
                LobbyIntent::Join => JOIN_TIMEOUT,
            },
    );
    // First moment we entered the open-and-waiting state, to time the one-time nudge below.
    let mut hosting_since: Option<Instant> = None;
    let mut nudged = false;
    // Whether this host is waiting again in a lobby it kept (see below).
    let mut kept_lobby = false;
    // A host under `session_repeat` comes back here when its partner left the lobby: the lobby is kept and
    // the next partner (or the same one) is resolved in it.
    loop {
    let (peer_id, is_host) = loop {
        if stale(generation) {
            return; // user left (or superseded): dropping `discovery` leaves the lobby (its Drop)
        }
        match discovery.poll() {
            LobbyResult::Resolved { peer, is_host } => break (peer, is_host),
            LobbyResult::Hosting => {
                // Lobby is open: stop the setup timeout and switch the banner to the waiting state, once.
                // Guard the store on the generation so a driver that went stale between the loop-top check
                // and here can't publish HOSTING over a newer session's state.
                if deadline.take().is_some() && !stale(generation) {
                    SESSION.store(SessionState::Hosting.as_u8(), Ordering::Relaxed);
                    set_banner(BANNER_SESSION, Severity::Info, WORLD_OPEN_WAITING_MESSAGE);
                    hosting_since = Some(Instant::now());
                }
                // Soft one-time nudge: a host with no joiner after a good while may be the both-opened-a-
                // world case (if two friends both pick Open World, Valve indexing lag can leave both
                // hosting and waiting forever). Suggest one of them Join instead — but don't tear down (a
                // legit host may wait a long time). Generation-guarded like the HOSTING store so a stale
                // driver can't overwrite a newer session's banner.
                if !nudged
                    && hosting_since.is_some_and(|t| t.elapsed() >= HOST_NUDGE_DELAY)
                    && !stale(generation)
                {
                    nudged = true;
                    set_banner(
                        BANNER_SESSION,
                        Severity::Info,
                        "Still no one. If your friend also opened a world, one of you should Leave and Join instead.",
                    );
                }
                // A host waiting again in a lobby it kept goes on with the lobby data exchange: a game session
                // that ended (or was made again) while nobody was linked is withdrawn (or published) before the
                // next guest reads it, and "no guest's rest count" is read. Before the first link of a lobby
                // nothing is exchanged, as before.
                if kept_lobby {
                    discovery.exchange_game_lobby();
                }
            }
            LobbyResult::Pending => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    // Spec 2026-12-07b/06: a search that saw a lobby with this password and never entered it was
                    // refused (a full lobby: the ghost member of a guest's old process), not "nothing open".
                    let end = match intent {
                        LobbyIntent::Host => LinkEnd::SetupFailed,
                        LobbyIntent::Join if discovery.listed_once() => LinkEnd::Refused,
                        LobbyIntent::Join => LinkEnd::NotFound,
                    };
                    fail_session(
                        generation,
                        match intent {
                            LobbyIntent::Host => "Couldn't open the world. Steam matchmaking timed out.",
                            LobbyIntent::Join => "No open world found with this password.",
                        },
                        end,
                    );
                    return;
                }
            }
            LobbyResult::Failed(why) => {
                fail_session(generation, why, LinkEnd::SetupFailed);
                return;
            }
        }
        std::thread::sleep(LOBBY_DISCOVERY_POLL);
    };

    let forward = !is_host && forward_pref;
    // Human-readable discovery-resolve milestone for the run log / diagnostics. (The rig-guide
    // `two-player-join` no longer keys off this line — its connect step derives the role from the
    // Open/Join action and finishes on `coop: linked` next; this stays for log legibility.)
    log::info!(
        "coop: lobby discovery resolved partner {} (we are the {}); seeding rung 2",
        peer_tag(peer_id),
        if is_host { "host" } else { "client" },
    );
    // Hand the resolved peer + role to the rung-2 driver, keeping `discovery` alive so teardown can leave
    // the lobby — lobbies are discovery, not a new transport.
    match run_session(self_id, peer_id, is_host, forward, generation, &mut discovery) {
        // Dropping `discovery` leaves the lobby (its Drop).
        SessionEnd::Ended => return,
        // A guest's link ended at the host's goodbye or as lost (`link_lifecycle`): the published session of this
        // generation ends (never a newer one), and the lobby is left by the Drop.
        SessionEnd::PartnerLeft | SessionEnd::LostEnd => {
            end_generation(generation);
            return;
        }
        SessionEnd::PeerLeft => {
            if stale(generation) {
                return;
            }
            // Not plain stores: `leave()` on the game thread may run between the check above and here, and a
            // store would then publish "hosting" over its "off" with no driver and no lobby left behind it
            // (the next Open World would see "in a session" and never host).
            if !back_to_waiting(&SESSION, &PHASE) || stale(generation) {
                return;
            }
            clear_banner(BANNER_VERSION);
            // The overlay banner about that partner's build goes with it (a pending on-screen notice does not:
            // a friend who left to restart the launcher was the reason for it).
            clear_banner(BANNER_BUILD);
            clear_banner(BANNER_LIVENESS);
            set_banner(BANNER_SESSION, Severity::Info, WORLD_OPEN_WAITING_MESSAGE);
            log::info!("coop: our partner left the lobby; back to waiting (lobby kept)");
            deadline = None;
            hosting_since = Some(Instant::now());
            nudged = true;
            kept_lobby = true;
        }
    }
    }
}

/// A host whose partner left goes back to waiting in the lobby it kept: `Connected` (or still `Hosting`, when
/// the partner was gone before the handshake) becomes `Hosting`, and a link phase of `Linked` / `Lost` becomes
/// `Linking`. Compare-and-swap, so a value written since by `leave()` (`Off`) or by a newer session
/// (`Connecting`) is never overwritten. Returns whether this driver still owns the published state.
fn back_to_waiting(session: &AtomicU8, phase: &AtomicU8) -> bool {
    let hosting = SessionState::Hosting.as_u8();
    let ours = match session.compare_exchange(SessionState::Connected.as_u8(), hosting, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => true,
        Err(now) => now == hosting,
    };
    if ours {
        for from in [Phase::Linked, Phase::Lost] {
            let _ = phase.compare_exchange(from.as_u8(), Phase::Linking.as_u8(), Ordering::Relaxed, Ordering::Relaxed);
        }
    }
    ours
}

/// A partner that is missing from a host's lobby must also have been silent on the side channel for this long
/// before its link ends (each side sends a ping and its hello once a second, `MAINTAIN_INTERVAL`).
const ABSENT_SILENCE: Duration = Duration::from_secs(3);

/// What a host makes of a partner that is missing from its lobby's member list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Absence {
    /// Fewer than three checks in a row: nothing yet.
    Wait,
    /// Gone from the lobby and from the game session, and silent on the side channel: the link ends.
    Left,
    /// Still in the game session: the link is kept.
    InGame,
    /// Not in the game session, but the side channel still hears it: the link is kept. Steam's member list alone
    /// never ends a link that answers (review of 2026-12-05: a guest that had linked and was still on its way
    /// into the game session would have lost the side channel for the whole session over one wrong reading).
    Answers,
}

/// `absent_checks`: checks in a row (a second apart) without the partner in the lobby; `players`: the game
/// session's roster size; `silent_for`: since the side channel last received a frame from the partner.
fn absence(absent_checks: u32, players: u32, silent_for: Duration) -> Absence {
    if absent_checks < 3 {
        Absence::Wait
    } else if players >= 2 {
        Absence::InGame
    } else if silent_for < ABSENT_SILENCE {
        Absence::Answers
    } else {
        Absence::Left
    }
}

/// How a linked side-channel session ended.
enum SessionEnd {
    /// For good: the caller returns and its lobby is left.
    Ended,
    /// A host's partner left the lobby (and the game session): the host goes back to waiting in the lobby it keeps.
    PeerLeft,
    /// Guest (`link_lifecycle`): the host's goodbye ended the link. The caller ends this generation's session.
    PartnerLeft,
    /// Guest (`link_lifecycle`): the link was lost and is not coming back (or the host's lobby passed to us).
    LostEnd,
}

/// RAII reset for client log-forwarding: created (set on) only for a forwarding client, it turns
/// forwarding back off on drop, so no run_session exit path — Leave, failure, or a panic unwinding the
/// driver thread — can leave the forward queue capturing with nothing to drain it.
struct ForwardGuard;
impl Drop for ForwardGuard {
    fn drop(&mut self) {
        crate::forward::set_enabled(false);
    }
}

/// The rung-2 driver: stand up a `Session` over Steam P2P to the resolved partner, then pump/maintain
/// it until the user Leaves (the captured `generation` goes [`stale`]). The caller owns `discovery`: its
/// [`Drop`] leaves the Steam lobby once the caller returns, on every path. A failure to *start* the transport
/// degrades via [`fail_session`] (toast + reset), never aborts.
///
/// 2026-12-04: a host under `session_repeat` gets [`SessionEnd::PeerLeft`] back when its partner is gone
/// from the lobby and from the game session and its side channel is silent ([`absence`]), and keeps the lobby
/// for the next one.
fn run_session(
    self_id: PeerId,
    peer_id: PeerId,
    is_host: bool,
    forward: bool,
    generation: u64,
    // The caller's, for the game-lobby exchange on its lobby data (`exchange_game_lobby`, once a second) and
    // the partner's presence in a host's lobby.
    discovery: &mut LobbyDiscovery,
) -> SessionEnd {
    // Every `Ended` below makes the caller return and drop `discovery`, whose `Drop` leaves the Steam lobby —
    // so teardown can't forget to leave it on any path (timeout, failure, Leave, or a panic unwinding the
    // driver thread). `fail_session` no-ops when the generation is stale, so these are safe to call
    // unconditionally.
    if self_id == peer_id {
        log::error!("coop: resolved partner is our own SteamID; nothing to connect to");
        fail_session(generation, "Resolved partner is our own SteamID, nothing to connect to.", LinkEnd::SetupFailed);
        return SessionEnd::Ended;
    }
    // Publish the peer for consumers that drive the game's own transport at it (the rung-3
    // transport-standup probe). Gated by `is_linked()` in [`linked_peer`], so this is safe to leave set.
    LINKED_PEER.store(peer_id, Ordering::Relaxed);
    // The host (the lobby creator) is authoritative for the shared settings; the client adopts them.
    let host_id = if is_host { self_id } else { peer_id };

    // Spec 2026-12-05b/06 item 4: the link steps are timed (log only; a step over 50 ms is named).
    let setup_started = Instant::now();
    let Some(net) = Networking::resolve() else {
        log::warn!("coop: ISteamNetworkingMessages unavailable; side-channel not started");
        fail_session(generation, "Steam networking unavailable, couldn't open the co-op channel.", LinkEnd::SetupFailed);
        return SessionEnd::Ended;
    };
    // Fork (2026-12-02): the side channel's Steam link status every few seconds (connection logs).
    let link_status = LinkStatus::resolve();
    // Spec 2026-12-07b/06: the link's Steam calls, shared by the transport and this loop (one thread).
    let wire = Rc::new(SteamWire { net, status: link_status });
    let mut last_link_log = Instant::now();
    // Spec 2026-12-08/14 decision 1 (`log_budgets`): the side channel's state line on a state change or every 30 s.
    let mut link_steady = unseamless_core::log_budget::Steady::default();
    let link_origin = Instant::now();
    // Rejoin probe (`rejoin_watch`): a new link to this player starts; what Steam holds for it before this link
    // touches it (the new side channel, and the old game link).
    {
        let mut ended = LINK_ENDED.lock().unwrap_or_else(|e| e.into_inner());
        if ended.is_some_and(|(who, _)| who == peer_id) {
            *ended = None;
        }
    }
    if crate::solo_rules::live_rejoin_watch()
        && crate::door_watch::take_line(&BEFORE_FIRST_SEND_LINES, REJOIN_LINES_MAX, "coop: before the first send")
    {
        log::info!(
            "coop: before the first send to {}: {}; game p2p {}",
            peer_tag(peer_id),
            full_status(link_status.as_ref(), peer_id),
            crate::session_probe::game_p2p_state(peer_id),
        );
    }
    // We know the peer out of band, so accept its session up front rather than waiting on the
    // SessionRequest callback (which we deliberately don't pump — see COOP-CONNECTION.md). The first
    // outbound send also implicitly opens the session from our side.
    // Spec 2026-12-07b/06 (`link_lifecycle`, C3): a broken session Steam still holds for this player (closed by it, or
    // failed here) is closed first, so it cannot refuse this link's sends.
    if crate::solo_rules::live_link_lifecycle() {
        if let Some((state, reason, text)) = start_link(&*wire, peer_id)
            && crate::door_watch::take_line(&BROKEN_START_LINES, LINK_LINES_MAX, "coop: a broken session before the link")
        {
            log::info!(
                "coop: a broken session to {} before the link (state {state}, end reason {reason} \"{text}\"); closed",
                peer_tag(peer_id)
            );
        }
    } else {
        wire.accept(peer_id);
    }
    with_report(|r| r.session_accepted_at = Some(elapsed()));

    log::info!(
        "coop: side-channel up as {} with partner {} (Steam P2P)",
        if is_host { "host" } else { "client" },
        peer_tag(peer_id),
    );
    // A joiner has nothing open yet; show the linking state until the handshake lands. (A host already
    // shows "world open — waiting"; the connected toast supersedes both on link.)
    if !is_host {
        set_banner(BANNER_SESSION, Severity::Info, LINKING_MESSAGE);
    }

    let watch = Rc::new(RefCell::new(SendWatch::new(Instant::now())));
    let flags = Rc::new(LinkFlags::default());
    let transport = SteamP2PTransport {
        net: Rc::clone(&wire),
        local_id: self_id,
        peer_id,
        watch: Rc::clone(&watch),
        flags: Rc::clone(&flags),
    };
    let mut peer =
        Peer::new(self_id, host_id, PROTOCOL_VERSION, crate::state::snapshot(), crate::config::fresh_auth_nonce());
    if is_host {
        // Fresh per-hosted-session epoch (binding-supplied, like the auth nonce): a client lingering
        // from a previous session we hosted sees the epoch change and adopts our restarted config
        // generation instead of stalling on the old session's high-water mark.
        peer.set_config_epoch(crate::config::fresh_config_epoch());
    }
    let mut session = Session::new(peer, transport);
    session.connect();
    crate::net_watch::step_took("the side channel setup", "the co-op thread", setup_started);

    // Enable client log-forwarding for the session behind an RAII guard, so it's reset on *every* exit —
    // Leave, a panic unwinding the loop, anything — never left stuck on for the rest of the process.
    let _forward_guard = forward.then(|| {
        crate::forward::set_enabled(true);
        log::info!("coop: forwarding this client's debug log to the host");
        ForwardGuard
    });

    // Seed the change-detector with the config we started from, so only a *received* host ConfigSync
    // (which differs) drives a live-config write + "synced" toast — not the no-op initial seed.
    let mut mirrored = session.peer().config().clone();
    let mut last_maintain = Instant::now();
    let run_id = crate::logger::active_run_id().unwrap_or_else(|| "unknown-run".to_string());
    // Each later link of this process writes its own forwarded-log files (`begin_attempt` keeps the earlier ones).
    let link = LINKS.fetch_add(1, Ordering::Relaxed) + 1;
    let run_id = if session_repeat() && link >= 2 { format!("{run_id}-L{link}") } else { run_id };
    let log_dir = crate::logger::active_log_dir();
    let mut last_forwarded_stage_revision = 0;
    let mut last_forwarded_write_revision = 0;
    let mut last_forwarded_flush = Instant::now();
    let mut announced_forwarded_logs = false;
    let mut last_logged_rewrites: Option<u64> = None;
    let mut last_rewrite_log = Instant::now();
    // Bound the handshake: once the partner is resolved we expect its `Hello` promptly. If it never
    // arrives (one-way NAT, peer crashed, P2P never opened), don't sit "Linking…"/"waiting" forever —
    // give up with a plain-words toast so the user can retry instead of being stuck until they Leave.
    let connect_deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let mut linked = false;
    // The build check (docs/plans/2026-12-04/05-build-identity-licence-publish.md): every session starts from a
    // clean reading of the partner's build (a host keeps `discovery` across guests), and judges each change of it.
    discovery.forget_partner_build();
    forget_build_verdict();
    let our_build = crate::build_info::ours();
    let mut partner_seen = Partner::Unknown;
    let mut build_verdict = Verdict::Unknown;
    // Spec 2026-12-07c/01 (sweep A F4): whether the partner runs the fix, as the first known reading of this link said
    // it; a later Unknown reading (the partner left the lobby) keeps it ([`kept_fix`]). The next link starts fresh.
    let mut fix_kept: Option<bool> = None;
    let mut lost = false;
    let mut relinks = 0u64;
    // Host, `session_repeat`: the partner's presence in our lobby, asked once a second.
    let mut presence_at = Instant::now();
    let mut absent_checks = 0u32;
    let mut absent_logged: Option<Absence> = None;
    // When the side channel last received a frame from the partner (the start counts: nothing heard yet).
    let mut heard_at = Instant::now();
    HEARD_MONO.store(0, Ordering::Relaxed);
    // A forwarding client's sample counts (docs/plans/2026-12-05/05-session-side-fixes.md item 6): lines sent this
    // link, and the queue drops of this process before it.
    let mut forwarded_sent = 0u64;
    let queue_drops_before = crate::forward::queue_drops();
    let mut forward_note_at = Instant::now();
    // docs/plans/2026-12-06/13-session-side-fixes.md item 3: when this game first had the host's proof (the host
    // verifies ours about one message trip later; until then it drops our log records).
    let mut host_proof_at: Option<Instant> = None;
    // Spec 2026-12-07b/06 (`link_lifecycle`): the repairs of this link (all, and those of the current phase: before the
    // link, then once linked), the last one, when the link went lost, and the lobby owner's readings.
    let mut repairs = 0u32;
    let mut repairs_phase = 0u32;
    let mut last_repair: Option<Instant> = None;
    let mut lost_at: Option<Instant> = None;
    let mut owner_at = Instant::now();
    let mut owner_readings = 0u32;

    // Plan 2026-12-08/05: this thread is the one a parry claim or answer wakes.
    crate::progress::set_driver(std::thread::current());
    loop {
        // Spec 2026-12-07b/06: both switches are read each pass. A goodbye ends the link (and mutes the transport in
        // the pump that reads it) only once linked, on a guest or a host that keeps its lobby.
        let lifecycle = crate::solo_rules::live_link_lifecycle();
        let honour_bye = lifecycle && linked && (!is_host || session_repeat());
        flags.linked.set(honour_bye);
        // Teardown: the user Left (or a new session superseded us). The caller then drops `discovery` (the
        // lobby is left) and `_forward_guard` resets forwarding; nothing else to undo.
        if stale(generation) {
            // The goodbye of this session, if one was left for it: one message, sent before the lobby is left.
            let bye = take_bye(generation);
            let mut said = false;
            if let Some((code, who)) = bye.clone()
                && linked
            {
                let out = session.peer_mut().progress(crate::session_flow::KIND_SESSION, code, who);
                session.broadcast(out);
                said = true;
                log::info!("coop: said goodbye (code {code})");
            }
            if forward {
                note_forwarded(forwarded_sent, session.peer().dropped_logs(), crate::forward::queue_drops().saturating_sub(queue_drops_before));
            }
            if lifecycle {
                // Our goodbye is acknowledged before the close (at most 1 s, inside the shutdown hook's 3 s).
                let why = match bye {
                    Some((crate::session_flow::BYE_QUIT, _)) => LinkEnd::Quit,
                    _ if said => LinkEnd::OwnBye,
                    _ => LinkEnd::Leave,
                };
                end_link(&*wire, peer_id, generation, why, &flags, fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen)), said, repairs);
            }
            rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
            return SessionEnd::Ended;
        }

        // Client: ship locally-produced debug logs the host asked us to forward, before the pump so
        // they go out this tick. The `Peer` rate-limits, so a burst can't flood the channel.
        if forward {
            if crate::forward::holding() {
                if host_proof_at.is_none() && session.peer().is_linked(peer_id) {
                    host_proof_at = Some(Instant::now());
                }
                if crate::forward::hold_due(host_proof_at.map(|at| at.elapsed())) {
                    crate::forward::release_hold();
                    log::info!("coop: the host has had this game's proof for a second; forwarding the held log records");
                }
            }
            crate::forward::drain(|level, message| {
                let out = session.peer_mut().forward_log(level, message);
                if !out.is_empty() {
                    forwarded_sent += 1;
                }
                session.broadcast(out);
            });
            if forward_note_at.elapsed() >= FORWARD_NOTE_INTERVAL {
                forward_note_at = Instant::now();
                note_forwarded(forwarded_sent, session.peer().dropped_logs(), crate::forward::queue_drops().saturating_sub(queue_drops_before));
            }
        }

        // Fork: shared progress, game thread -> side channel.
        for (kind, id, who) in crate::progress::drain_outgoing() {
            let out = session.peer_mut().progress(kind, id, who);
            session.broadcast(out);
        }
        if session.pump() > 0 {
            heard_at = Instant::now();
            HEARD_MONO.store(crate::net_watch::mono_ms() + 1, Ordering::Relaxed);
        }
        // Fork: shared progress, side channel -> game thread.
        let mut received = session.peer_mut().take_progress();
        // Spec 2026-12-07b/06 (C1): the goodbye the transport read (it muted the link before the `Peer` saw the batch).
        // A goodbye the `Peer` did not queue (its proof not verified yet) still reaches session_flow for its sentence.
        let read_bye = flags.bye.take();
        let peer_bye = received.iter().find(|e| e.kind == crate::session_flow::KIND_SESSION && e.from == peer_id).map(|e| e.id);
        if honour_bye
            && peer_bye.is_none()
            && let Some(code) = read_bye
        {
            received.push(ProgressEvent { from: peer_id, kind: crate::session_flow::KIND_SESSION, id: code, who: String::new() });
        }
        let bye_code = peer_bye.or(read_bye.filter(|_| honour_bye));
        // Rejoin probe: the partner's goodbye (with `link_lifecycle` off the link itself goes on as before).
        if bye_code.is_some() {
            let now = Instant::now();
            *BYE_SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((peer_id, now));
            note_link_ended(peer_id, now);
            watch.borrow_mut().on_goodbye(now);
        }
        crate::progress::deliver(received);
        // The goodbye ends the link at once (owner decision 3): nothing more is sent to a player who is leaving. A host
        // passes it over in its lobby until it is seen gone (it leaves the lobby only after its goodbye) and waits for
        // the next partner; a guest's session of this generation ends (its caller).
        if honour_bye && let Some(code) = bye_code {
            end_link(
                &*wire,
                peer_id,
                generation,
                LinkEnd::ByeReceived(code),
                &flags,
                fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen)),
                false,
                repairs,
            );
            if forward {
                note_forwarded(forwarded_sent, session.peer().dropped_logs(), crate::forward::queue_drops().saturating_sub(queue_drops_before));
            }
            rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
            if kept_lobby_lost(is_host, owner_readings) {
                return end_in_lost_lobby(generation);
            }
            if is_host {
                discovery.skip_peer(peer_id);
                return SessionEnd::PeerLeft;
            }
            return SessionEnd::PartnerLeft;
        }
        // Spec 2026-12-07b/06 (C5): a send Steam refused (3 or 35) on a session it holds broken or not at all is
        // repaired: closed, accepted and the hello said again, at most every 2 s and 10 times a phase. A connect in
        // progress (states 1-3, seconds through the relay) is left alone.
        if lifecycle
            && !flags.closing.get()
            && let Some(code) = flags.broken.take()
            && repairs_phase < REPAIRS_MAX
            && last_repair.is_none_or(|t| t.elapsed() >= REPAIR_GAP)
            && let Some((state, reason, text)) = wire.end_of(peer_id)
            && repair_due(code, state, last_repair.map(|t| t.elapsed()))
        {
            if repairs == 0 && crate::door_watch::take_line(&REPAIR_LINES, LINK_LINES_MAX, "coop: repairing the side channel") {
                log::info!(
                    "coop: repairing the side channel to {}: send EResult {code}, state {state}, end reason {reason} \"{text}\"; closed, accepted, hello again",
                    peer_tag(peer_id)
                );
            }
            wire.close(peer_id);
            wire.accept(peer_id);
            session.connect();
            repairs += 1;
            repairs_phase += 1;
            last_repair = Some(Instant::now());
        }
        if crate::solo_rules::live_rejoin_watch() {
            rejoin_lines(&watch, link_status.as_ref(), peer_id, Instant::now(), false);
        }
        if session.peer().relinks() != relinks {
            relinks = session.peer().relinks();
            log::info!("coop: peer re-linked with a new nonce; sequence gates reset");
        }
        // A host keeps its lobby: when the partner is gone from it (three checks in a row, a second apart) and
        // from the game session, and nothing came from it on the side channel for 3 s, this link ends and the
        // caller waits for the next partner in the same lobby.
        if is_host && session_repeat() && presence_at.elapsed() >= Duration::from_secs(1) {
            presence_at = Instant::now();
            if discovery.peer_present(peer_id) {
                absent_checks = 0;
                absent_logged = None;
            } else {
                absent_checks += 1;
                let verdict = absence(absent_checks, crate::session_flow::PLAYERS.load(Ordering::Relaxed), heard_at.elapsed());
                match verdict {
                    Absence::Wait => {}
                    Absence::Left => {
                        if lifecycle {
                            end_link(
                                &*wire,
                                peer_id,
                                generation,
                                LinkEnd::AbsenceLeft,
                                &flags,
                                fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen)),
                                false,
                                repairs,
                            );
                        }
                        rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
                        if lifecycle && kept_lobby_lost(is_host, owner_readings) {
                            return end_in_lost_lobby(generation);
                        }
                        return SessionEnd::PeerLeft;
                    }
                    // Logged once per absence and reason.
                    Absence::InGame | Absence::Answers => {
                        if absent_logged != Some(verdict) {
                            absent_logged = Some(verdict);
                            if verdict == Absence::InGame {
                                log::info!("coop: the partner left our lobby but is still in the game session; link kept");
                            } else if crate::solo_rules::live_rejoin_watch() {
                                log::info!(
                                    "coop: the partner is not in our lobby's member list but its link still answers; link kept ({})",
                                    since_bye_text(peer_id, Instant::now())
                                );
                            } else {
                                log::info!("coop: the partner is not in our lobby's member list but its link still answers; link kept");
                            }
                        }
                    }
                }
            }
        }
        // The host game's session lobby id, host -> joiner, over our lobby's data (see the steam module).
        let step = Instant::now();
        discovery.exchange_game_lobby();
        crate::net_watch::step_took("the game lobby exchange", "the co-op thread", step);
        // The build tokens, both ways, over the same lobby. Judged on every change of the reading, linked or not
        // (two builds whose wire versions differ never link, and are told so here); `linked` is the value the
        // last pass left and only labels the log line.
        let step = Instant::now();
        discovery.exchange_build();
        crate::net_watch::step_took("the lobby build read", "the co-op thread", step);
        if *discovery.partner_build() != partner_seen {
            partner_seen = discovery.partner_build().clone();
            let v = build_check::verdict(&our_build, &partner_seen);
            fix_kept = kept_fix(fix_kept, &v, &partner_seen);
            if v != build_verdict {
                build_verdict = v;
                match build_verdict {
                    Verdict::Same => BUILDS_DIFFER.store(false, Ordering::Relaxed),
                    Verdict::Differ(_) => BUILDS_DIFFER.store(true, Ordering::Relaxed),
                    Verdict::Unknown => {}
                }
                let step = Instant::now();
                note_build_verdict(generation, &our_build, &partner_seen, &build_verdict, linked);
                crate::net_watch::step_took("the build check and its notice", "the co-op thread", step);
            }
        }
        if is_host {
            stage_forwarded_logs(session.peer(), &run_id, &mut last_forwarded_stage_revision);
        }

        if let Some(ls) = &link_status
            && last_link_log.elapsed() >= Duration::from_secs(2)
            && crate::solo_rules::live_net_watch()
        {
            last_link_log = Instant::now();
            let text = ls.describe(peer_id);
            let key = unseamless_core::log_budget::link_state_key(&text);
            let at = link_origin.elapsed().as_secs_f64();
            if !crate::solo_rules::live_log_budgets() || link_steady.due(key, at, unseamless_core::log_budget::STEADY_SECS) {
                log::info!("net: side channel to {} — {}", peer_tag(peer_id), text);
            }
        }
        if last_maintain.elapsed() >= MAINTAIN_INTERVAL {
            session.maintain();
            last_maintain = Instant::now();
        }
        if is_host && last_forwarded_flush.elapsed() >= FORWARDED_LOG_FLUSH_INTERVAL {
            persist_forwarded_logs(
                log_dir.as_deref(),
                &mut last_forwarded_write_revision,
                &mut announced_forwarded_logs,
                &mut last_logged_rewrites,
                &mut last_rewrite_log,
            );
            last_forwarded_flush = Instant::now();
        }

        adopt_host_config(&session, is_host, &mut mirrored);

        let was_linked = linked;
        let was_lost = lost;
        let step = Instant::now();
        update_link_status(&session, peer_id, &mut linked, &mut lost);
        crate::net_watch::step_took("the link status update", "the co-op thread", step);
        if linked && !was_linked {
            // Spec 2026-12-07b/06: the repairs start counting again once linked.
            repairs_phase = 0;
        }
        if lifecycle {
            // Spec 2026-12-07b/06 (D): on the "lost" edge, one repair check (a broken session only); a guest lost a
            // further 30 s and not joining ends its link (the host keeps it while its lobby lists the partner).
            if lost && !was_lost {
                lost_at = Some(Instant::now());
                if let Some((state, reason, text)) = wire.end_of(peer_id)
                    && broken_state(state)
                    && repairs_phase < REPAIRS_MAX
                {
                    if repairs == 0 && crate::door_watch::take_line(&REPAIR_LINES, LINK_LINES_MAX, "coop: repairing the side channel") {
                        log::info!(
                            "coop: repairing the side channel to {}: lost, state {state}, end reason {reason} \"{text}\"; closed, accepted, hello again",
                            peer_tag(peer_id)
                        );
                    }
                    wire.close(peer_id);
                    wire.accept(peer_id);
                    session.connect();
                    repairs += 1;
                    repairs_phase += 1;
                    last_repair = Some(Instant::now());
                }
            } else if !lost {
                lost_at = None;
            }
            if lost_guest_ends(is_host, lost_at.map(|t| t.elapsed()), crate::session_probe::join_state()) {
                if crate::door_watch::take_line(&LOST_END_LINES, LINK_LINES_MAX, "coop: lost and not joining") {
                    log::info!(
                        "coop: {} lost for {} s and not joining; link ended",
                        peer_tag(peer_id),
                        heard_at.elapsed().as_secs()
                    );
                }
                end_link(&*wire, peer_id, generation, LinkEnd::LostEnd, &flags, fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen)), false, repairs);
                rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
                return SessionEnd::LostEnd;
            }
            // Spec 2026-12-07b/06 (D): the lobby's owner, once a second. A host whose Steam dropped out of its own
            // lobby ends the link and its session (auto_session opens a new lobby); a guest the host's lobby passed
            // to ends its link and leaves it. Review: only a link that went silent (one that answers is kept, and a
            // host's later end of it does not wait in the lost lobby: `kept_lobby_lost`), and a guest only when not
            // joining or in the game session.
            if owner_at.elapsed() >= Duration::from_secs(1) {
                owner_at = Instant::now();
                let reading = discovery.owner_is_self();
                let lobby_lost = owner_lost(is_host, reading, &mut owner_readings);
                if owner_ends_link(is_host, lobby_lost, lost, heard_at.elapsed(), crate::session_probe::join_state()) {
                    let fix = fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen));
                    if is_host {
                        if crate::door_watch::take_line(&OWNER_LINES, LINK_LINES_MAX, "coop: lobby owner") {
                            log::info!(
                                "coop: our lobby is no longer ours (owner {} x3); link ended",
                                match reading {
                                    Some(true) => "self",
                                    Some(false) => "other",
                                    None => "unreadable",
                                }
                            );
                        }
                        end_link(&*wire, peer_id, generation, LinkEnd::LobbyLost, &flags, fix, false, repairs);
                        rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
                        // No failure sentence: the host's view goes Opening and auto_session opens a new lobby.
                        end_generation(generation);
                        return SessionEnd::Ended;
                    }
                    if crate::door_watch::take_line(&OWNER_LINES, LINK_LINES_MAX, "coop: lobby owner") {
                        log::info!("coop: the host's lobby passed to us; leaving it");
                    }
                    end_link(&*wire, peer_id, generation, LinkEnd::LostEnd, &flags, fix, false, repairs);
                    rejoin_link_end(&watch, link_status.as_ref(), peer_id, true);
                    return SessionEnd::LostEnd;
                }
            }
        }
        if linked && !was_linked && !stale(generation) {
            // Handshake landed: mark the session connected and drop the setup banner (the connected
            // toast from `update_link_status` is the user-facing confirmation). Guarded on the generation
            // so a superseded driver can't publish CONNECTED over a newer session's state.
            SESSION.store(SessionState::Connected.as_u8(), Ordering::Relaxed);
            clear_banner(BANNER_SESSION);
            // In-world presence (an *effect*, so ER-voiced): announce the partner's arrival alongside —
            // not replacing — the plain "connected" confirmation `update_link_status` just toasted.
            toast(Severity::Info, PEER_ARRIVED_MESSAGE);
        }

        // Handshake never landed within budget: give up rather than hang. (Once linked, liveness — not
        // this deadline — governs; a transient drop is handled by the "lost contact" banner.)
        if !linked && Instant::now() >= connect_deadline {
            log::warn!("coop: partner {} never completed the handshake; giving up", peer_tag(peer_id));
            if matches!(build_verdict, Verdict::Differ(_)) {
                log::warn!(
                    "coop: the handshake never completed and the builds differ - that is the likely cause (see BUILD MISMATCH above)"
                );
            }
            if crate::solo_rules::live_rejoin_watch()
                && crate::door_watch::take_line(&HANDSHAKE_LINES, REJOIN_LINES_MAX, "coop: handshake never completed")
            {
                let (n, codes) = watch.borrow().failures().unwrap_or((0, String::new()));
                log::info!(
                    "coop: the handshake with {} never completed: {n} failed sends{} ({}); {}",
                    peer_tag(peer_id),
                    if n > 0 { format!(" (EResult {codes})") } else { String::new() },
                    since_bye_text(peer_id, Instant::now()),
                    full_status(link_status.as_ref(), peer_id),
                );
            }
            // Spec 2026-12-07b/06: the give-up ends the link (its session closed); builds that differ are their own end
            // (never retried).
            let why = if matches!(build_verdict, Verdict::Differ(_)) { LinkEnd::Differ } else { LinkEnd::GaveUp };
            if lifecycle {
                end_link(&*wire, peer_id, generation, why, &flags, fix_kept.unwrap_or_else(|| partner_has_fix(&build_verdict, &partner_seen)), false, repairs);
            }
            if forward {
                note_forwarded(forwarded_sent, session.peer().dropped_logs(), crate::forward::queue_drops().saturating_sub(queue_drops_before));
            }
            // A host that keeps its lobby goes back to waiting in it, nothing said: the guest is passed over until it is
            // seen gone (or 30 s), then any member is resolved again. (Off: build 23 left the lobby and auto_session
            // opened it again 15 s later.)
            if lifecycle && is_host && session_repeat() {
                if crate::door_watch::take_line(&HOST_GAVE_UP_LINES, LINK_LINES_MAX, "coop: the handshake gave up") {
                    log::info!("coop: the handshake with {} gave up; back to waiting in our lobby", peer_tag(peer_id));
                }
                rejoin_link_end(&watch, link_status.as_ref(), peer_id, false);
                if kept_lobby_lost(is_host, owner_readings) {
                    return end_in_lost_lobby(generation);
                }
                discovery.skip_peer(peer_id);
                return SessionEnd::PeerLeft;
            }
            fail_session(generation, "Couldn't reach your friend, no response. Try again.", why);
            rejoin_link_end(&watch, link_status.as_ref(), peer_id, false);
            return SessionEnd::Ended;
        }

        // Plan 2026-12-08/05: a park instead of a sleep, so a parry claim or answer reported meanwhile wakes the loop at
        // once (progress::report unparks it); 8 ms while a sole pair is in a fight or near a candidate enemy.
        std::thread::park_timeout(crate::parry_sole::poll_interval(POLL_INTERVAL));
    }
}

/// A forwarding client's note on how much of its log reached the host: every [`FORWARD_NOTE_INTERVAL`] and once when
/// the link ends. The coop module's lines are not forwarded (forward.rs's noise filter), so this stays in the guest's
/// own log, which is complete. Build 19's forwarded copy was read as "stopped after 27 s"; it was a sample running to
/// the guest's leave (32 lines at once, then 8 a second; a full queue drops its oldest line).
fn note_forwarded(sent: u64, limited: u64, dropped: u64) {
    log::info!("{}", forwarded_text(sent, limited, dropped));
}

fn forwarded_text(sent: u64, limited: u64, dropped: u64) -> String {
    format!(
        "coop: forwarded {sent} line(s) to the host so far; {limited} held back by the rate limit (8 a second), {dropped} dropped from the full queue — the host's copy is a sample, this log is complete"
    )
}

/// A changed build verdict: one log line, the notice for the game's message line (`build_info`, which a
/// player sees with the overlay off) and the overlay banner. Nothing on a session's exit path cancels a
/// notice: it lives in `build_info`, and a friend who left to restart the launcher was the reason for it.
/// `Unknown` does nothing (the steam line already says why) and cancels nothing.
fn note_build_verdict(generation: u64, ours: &Build, partner: &Partner, verdict: &Verdict, linked: bool) {
    match verdict {
        Verdict::Unknown => {}
        Verdict::Same => {
            log::info!("coop: builds match (dll {}, {}; linked={linked})", ours.dll, build_check::name(ours));
            crate::build_info::report(generation, None);
            if !stale(generation) {
                clear_banner(BANNER_BUILD);
            }
        }
        Verdict::Differ(text) => {
            let theirs = match partner {
                Partner::Token(token) => token.as_str(),
                Partner::Older | Partner::Unknown => "none (older build)",
            };
            log::warn!(
                "coop: BUILD MISMATCH - ours {}, partner's {theirs} (linked={linked}); notice: {text}",
                build_check::token(ours)
            );
            crate::build_info::report(generation, Some(text));
            if !stale(generation) {
                set_banner(BANNER_BUILD, Severity::Warning, text.clone());
            }
        }
    }
}

/// Client-side config adoption, run each loop tick: when the host pushes an updated authoritative
/// `ConfigSync`, apply *only* the shared subset into the live config (a narrowed
/// [`crate::state::update`], not a whole-config `set`), so a concurrent menu write to a machine-local
/// field isn't clobbered by the sync — then toast it once. `mirrored` is the change-detector seed,
/// updated in place so only a *changed* sync re-applies (the no-op initial seed never toasts). A no-op
/// for a host: its own config is authoritative, so it has nothing to adopt.
fn adopt_host_config<W: Wire>(session: &Session<SteamP2PTransport<W>>, is_host: bool, mirrored: &mut Config) {
    if is_host {
        return;
    }
    let cfg = session.peer().config();
    if *cfg != *mirrored {
        let shared = SharedSettings::from(cfg);
        *mirrored = cfg.clone();
        crate::state::update(move |c| shared.apply_to(c));
        // Log the adoption (not just toast it) so a guide can auto-finish the "host settings adopted"
        // step from the run log, and the client's own (locally captured / exportable) log shows it took
        // the host's config. NOTE: this stays in the client's OWN log — `forward.rs` drops
        // `unseamless_coop::coop`-target records as side-channel noise, so it does not reach the host's
        // forwarded bundle (fine: the joiner's guide auto-finishes off its own log). One-shot per
        // changed sync, so `info!` is right. rig-guides `two-player-join` + `rung3-create-drive`
        // auto-finish on the stable substring `coop: adopted host config` — keep that fragment.
        log::info!("coop: adopted host config (settings synced)");
        toast(Severity::Info, CONFIG_SYNCED_MESSAGE);
    }
}

/// Surface connection transitions to the in-game overlay: a one-time "connected" toast on the
/// partner's first `Hello` (with a version-mismatch banner if majors differ), and a "Lost contact"
/// banner that sets/clears on the liveness edge. Mirrors the `Peer`'s own internal notifications
/// (which only the harness reads) onto the global [`crate::notify`] surface the overlay draws.
fn update_link_status(
    session: &Session<SteamP2PTransport>,
    peer_id: PeerId,
    linked: &mut bool,
    lost: &mut bool,
) {
    let peer = session.peer();
    if !*linked
        && let Some(&their_version) = peer.known_peers().get(&peer_id)
    {
        *linked = true;
        PHASE.store(Phase::Linked.as_u8(), Ordering::Relaxed);
        let compatible = PROTOCOL_VERSION.compatible_with(their_version);
        // Record the handshake stage + version verdict on the connect report, so a stuck-then-linked
        // attempt shows *when* it linked and whether the versions agree (not just the coarse phase).
        with_report(|r| {
            r.handshake_at = Some(elapsed());
            r.version = if compatible { VersionCheck::Match } else { VersionCheck::Mismatch };
        });
        // Log the link edge (not just toast it), so the moment-of-link lands in the run log — the live
        // `info` log otherwise can't show *when* rung 2 linked (only the on-demand diag dump could). A
        // one-shot session milestone (not hot-path), so `info!` is right; `peer_tag` keeps a raw
        // SteamID64 out of the (locally captured / exportable) log. NOTE: this stays in each machine's
        // OWN log — it does NOT reach the host's forwarded bundle, since `forward.rs` drops
        // `unseamless_coop::coop`-target records as side-channel noise (see there). Fine: each machine's
        // guide auto-finishes off its own `coop: linked`.
        // rig-guides `two-player-join` + `rung3-create-drive` auto-finish on the stable substring
        // `coop: linked` — keep that fragment if you reword the rest.
        log::info!(
            "coop: linked with partner {} (rung 2); versions {}",
            peer_tag(peer_id),
            if compatible { "match" } else { "mismatch" },
        );
        toast(Severity::Info, format!("Co-op partner connected ({})", peer_tag(peer_id)));
        if !compatible {
            set_banner(
                BANNER_VERSION,
                Severity::Warning,
                version_mismatch_message(peer_id, their_version, PROTOCOL_VERSION),
            );
        }
    }
    // Liveness flips only matter once we've linked (before that, "not heard from" is just "not yet").
    if *linked {
        let now_lost = peer.is_stale(peer_id);
        if now_lost != *lost {
            *lost = now_lost;
            if now_lost {
                PHASE.store(Phase::Lost.as_u8(), Ordering::Relaxed);
                set_banner(BANNER_LIVENESS, Severity::Warning, lost_contact_message(peer_id));
                // In-world presence (an *effect*, so ER-voiced): additive to the plain "Lost contact"
                // banner above — the banner keeps its plain diagnostic voice; this is the lore-voice
                // companion announcing the departure.
                toast(Severity::Info, PEER_DEPARTED_MESSAGE);
            } else {
                PHASE.store(Phase::Linked.as_u8(), Ordering::Relaxed);
                clear_banner(BANNER_LIVENESS);
                // Symmetric to the departure toast: a transient liveness blip never un-links the peer,
                // so coming back is a *return*, not a fresh arrival. Without this the lore voice would
                // only ever say "departed" on a flapping connection and never welcome them back.
                toast(Severity::Info, PEER_RETURNED_MESSAGE);
            }
        }
    }
}

/// Block until rung 1 publishes our own SteamID, or [`SELF_ID_TIMEOUT`] elapses, or the session goes
/// [`stale`] (the user Left / superseded while we waited) — all three return `None`. The stale check
/// stops a driver from lingering up to the full timeout after a Leave. In practice this returns near-
/// instantly: Open/Join are gated on Steam being ready, which already requires the SteamID resolved.
fn wait_self_id(generation: u64) -> Option<PeerId> {
    // The plain wait loop + its budget/cadence live in [`steam`] (shared with the readiness probe);
    // here we keep our own loop only to interleave the stale-session early-out, reusing those
    // constants so the two waiters can't drift.
    let deadline = Instant::now() + steam::SELF_ID_TIMEOUT;
    loop {
        if stale(generation) {
            return None;
        }
        if let Some(id) = steam::self_steam_id() {
            return Some(id);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(steam::SELF_ID_POLL);
    }
}

/// A [`Transport`] over Steam's `ISteamNetworkingMessages` to a single, known partner. In a 2-player
/// session "broadcast" is just "send to the one peer"; `poll` drains our channel, reads each frame's
/// real sender, and keeps only those from the configured partner (the explicit trust gate). The byte
/// payload is one encoded [`unseamless_core::protocol::ModMessage`] — `ISteamNetworkingMessages` is
/// message-oriented, so each send maps to exactly one received frame (no stream framing needed, unlike
/// the TCP bridge).
struct SteamP2PTransport<W: Wire = SteamWire> {
    net: Rc<W>,
    local_id: PeerId,
    peer_id: PeerId,
    /// This link's sends as Steam answered them (rejoin probe; shared with the link's loop, one thread).
    watch: Rc<RefCell<SendWatch>>,
    /// Spec 2026-12-07b/06: the link's lifecycle cells (shared with the link's loop, one thread).
    flags: Rc<LinkFlags>,
}

impl<W: Wire> Transport for SteamP2PTransport<W> {
    fn send(&mut self, bytes: &[u8]) {
        // Spec 2026-12-07b/06 (C1): a link that is ending sends nothing (not even the pump's broadcast after the
        // goodbye was read in the same pump).
        if self.flags.closing.get() {
            return;
        }
        // Count only sends Steam accepted for delivery — paired with the received count below, a
        // `sent > 0, received = 0` report is the unambiguous one-way-NAT signature.
        let result = self.net.send_code(self.peer_id, bytes);
        if result == steam::RESULT_OK {
            with_report(|r| r.messages_sent += 1);
        }
        if result == RESULT_NO_CONNECTION || result == RESULT_CONNECT_FAILED {
            self.flags.broken.set(Some(result));
        }
        self.watch.borrow_mut().on_send(result, Instant::now());
    }

    fn poll(&mut self) -> Vec<(PeerId, Vec<u8>)> {
        let frames = self.net.receive();
        // Count *all* frames that arrived on our channel, before the peer filter below: the report
        // question is "did any P2P traffic reach us at all" (the NAT/auth answer), not "did the right
        // peer reply". In a 2-player session these are the same, but counting pre-filter keeps the
        // received tally honest even if a stray frame slips through.
        if !frames.is_empty() {
            let n = frames.len() as u64;
            with_report(|r| r.messages_received += n);
        }
        // Trust boundary: only accept frames from the *configured* partner. Steam already won't
        // deliver from a user whose session we never accepted (we accept only `peer_id`), but that's
        // an implicit Steam semantic — make the 2-player invariant explicit here so a stray frame
        // from anyone else is dropped before it can reach the `Peer` (roster, actions, liveness).
        let frames: Vec<(PeerId, Vec<u8>)> = frames.into_iter().filter(|(from, _)| *from == self.peer_id).collect();
        // Spec 2026-12-07b/06 (C1): once linked, the partner's goodbye mutes the link before the `Peer` handles the
        // batch, so the broadcast at the end of this pump sends nothing to a player who is leaving.
        if self.flags.linked.get()
            && !self.flags.closing.get()
            && let Some(code) = goodbye_in(&frames)
        {
            self.flags.closing.set(true);
            self.flags.bye.set(Some(code));
        }
        frames
    }

    fn local_id(&self) -> PeerId {
        self.local_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_forwarding_note_names_the_three_counts() {
        assert_eq!(
            forwarded_text(1754, 10_900, 3),
            "coop: forwarded 1754 line(s) to the host so far; 10900 held back by the rate limit (8 a second), 3 dropped from the full queue — the host's copy is a sample, this log is complete"
        );
    }

    #[test]
    fn the_off_text_follows_the_first_attempt() {
        assert_eq!(off_text(false), "off (no session started yet)");
        assert_eq!(off_text(true), "off (no session running; the last one ended)");
        assert!(!off_text(true).contains("password") && !off_text(false).contains("password"));
    }

    #[test]
    fn a_host_goes_back_to_waiting_only_over_its_own_state() {
        let run = |session: SessionState, phase: Phase| {
            let (s, p) = (AtomicU8::new(session.as_u8()), AtomicU8::new(phase.as_u8()));
            let ours = back_to_waiting(&s, &p);
            (ours, SessionState::from_u8(s.load(Ordering::Relaxed)), Phase::from_u8(p.load(Ordering::Relaxed)))
        };
        // The partner left a linked (or silent) session: hosting and waiting again.
        assert_eq!(run(SessionState::Connected, Phase::Linked), (true, SessionState::Hosting, Phase::Linking));
        assert_eq!(run(SessionState::Connected, Phase::Lost), (true, SessionState::Hosting, Phase::Linking));
        // The partner was gone before the handshake landed: still hosting.
        assert_eq!(run(SessionState::Hosting, Phase::Linking), (true, SessionState::Hosting, Phase::Linking));
        // `leave()` ran in between (the leave key, Close World): its "off" stays, and so does its phase.
        assert_eq!(run(SessionState::Off, Phase::Off), (false, SessionState::Off, Phase::Off));
        // A newer session has started: nothing of it is touched.
        assert_eq!(run(SessionState::Connecting, Phase::Linking), (false, SessionState::Connecting, Phase::Linking));
        assert_eq!(run(SessionState::Connecting, Phase::Linked), (false, SessionState::Connecting, Phase::Linked));
    }

    #[test]
    fn a_link_that_still_answers_is_never_ended_on_lobby_membership_alone() {
        let (quiet, heard) = (Duration::from_secs(3), Duration::from_millis(900));
        // One or two checks without the partner in the lobby: nothing yet, whatever else reads.
        assert_eq!(absence(1, 1, quiet), Absence::Wait);
        assert_eq!(absence(2, 0, Duration::from_secs(60)), Absence::Wait);
        // The partner left: gone from the lobby and the game session, and its driver stopped sending.
        assert_eq!(absence(3, 1, quiet), Absence::Left);
        assert_eq!(absence(3, 0, Duration::from_secs(40)), Absence::Left);
        // Never heard at all (the handshake did not land) counts from the session's start.
        assert_eq!(absence(5, 1, Duration::from_secs(5)), Absence::Left);
        // Still in the game session: kept, silent or not.
        assert_eq!(absence(3, 2, quiet), Absence::InGame);
        assert_eq!(absence(9, 2, heard), Absence::InGame);
        // Not in the roster yet (the game join is in flight) and missing from Steam's member list, but its pings
        // still arrive: the link is kept, and it ends on a later check once the pings have stopped for 3 s.
        assert_eq!(absence(3, 1, heard), Absence::Answers);
        assert_eq!(absence(30, 0, Duration::from_millis(2999)), Absence::Answers);
        assert_eq!(absence(31, 0, quiet), Absence::Left);
    }

    /// Spec 2026-12-07b/01 (rejoin probe): from the partner's goodbye on, every send is counted (refused or not), and
    /// the count is told once: when the link ends, or 10 s after the goodbye (then the link's end tells nothing more).
    #[test]
    fn sends_after_a_goodbye_are_counted_until_the_link_ends() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = SendWatch::new(t0);
        w.on_send(steam::RESULT_OK, at(10));
        assert_eq!(w.after_bye_due(at(20), true), None, "no goodbye: nothing to tell");
        w.on_goodbye(at(1000));
        w.on_goodbye(at(1500));
        w.on_send(steam::RESULT_OK, at(1100));
        w.on_send(35, at(2000));
        w.on_send(steam::RESULT_OK, at(3000));
        assert_eq!(w.after_bye_due(at(4000), false), None, "the link goes on, under 10 s");
        assert_eq!(w.after_bye_due(at(4500), true), Some((3, Duration::from_millis(3500))));
        assert_eq!(w.after_bye_due(at(5000), true), None, "told once");
        w.on_send(steam::RESULT_OK, at(5000));
        assert_eq!(w.after_bye, 3, "not counted after the line");

        // A link that goes on past 10 s: told at 10 s, over 10 s.
        let mut w = SendWatch::new(t0);
        w.on_goodbye(at(0));
        for i in 0..5 {
            w.on_send(steam::RESULT_OK, at(i * 100));
        }
        assert_eq!(w.after_bye_due(at(9999), false), None);
        assert_eq!(w.after_bye_due(at(12_000), false), Some((5, AFTER_BYE_WINDOW)));
        assert_eq!(w.after_bye_due(at(13_000), true), None);
    }

    /// Spec 2026-12-07b/01: a link's first refused send is told once (with its time since the link start); later
    /// refusals are only counted, with their distinct codes, for the link's end.
    #[test]
    fn the_first_failed_send_is_logged_once_per_link() {
        let t0 = Instant::now();
        let mut w = SendWatch::new(t0);
        w.on_send(steam::RESULT_OK, t0);
        assert_eq!(w.take_first(), None);
        assert_eq!(w.failures(), None);
        w.on_send(35, t0 + Duration::from_micros(17));
        w.on_send(35, t0 + Duration::from_millis(500));
        w.on_send(3, t0 + Duration::from_secs(1));
        assert_eq!(w.take_first(), Some((35, Duration::from_micros(17))));
        assert_eq!(w.take_first(), None, "once");
        w.on_send(35, t0 + Duration::from_secs(2));
        assert_eq!(w.take_first(), None, "a later refusal is not a first one");
        assert_eq!(w.failures(), Some((4, "35, 3".to_string())));
        // The next link starts its own watch.
        let mut next = SendWatch::new(t0 + Duration::from_secs(5));
        next.on_send(3, t0 + Duration::from_secs(6));
        assert_eq!(next.take_first(), Some((3, Duration::from_secs(1))));
    }

    // ---- Spec 2026-12-07b/06: the link's lifecycle (a fake wire in place of Steam) ----

    const ME: PeerId = 0x0100_0000_0000_0001;
    const THEM: PeerId = 0x0100_0000_0000_0002;

    /// A fake [`Wire`]: inbound frames, the send count, a log of the session calls, and Steam's answers.
    #[derive(Default)]
    struct FakeWire {
        inbound: RefCell<Vec<(PeerId, Vec<u8>)>>,
        sends: Cell<u32>,
        calls: RefCell<Vec<&'static str>>,
        send_result: Cell<i32>,
        /// `end_of`'s answer (`None`: no status query).
        end: RefCell<Option<(i32, i32, String)>>,
        /// `queue`'s answers, one per call (the last one repeats).
        queue: RefCell<Vec<(i32, i32, i32)>>,
    }

    impl Wire for FakeWire {
        fn send_code(&self, _peer: PeerId, _bytes: &[u8]) -> i32 {
            self.sends.set(self.sends.get() + 1);
            self.send_result.get()
        }
        fn receive(&self) -> Vec<(PeerId, Vec<u8>)> {
            std::mem::take(&mut *self.inbound.borrow_mut())
        }
        fn accept(&self, _peer: PeerId) -> bool {
            self.calls.borrow_mut().push("accept");
            true
        }
        fn close(&self, _peer: PeerId) -> bool {
            self.calls.borrow_mut().push("close");
            true
        }
        fn end_of(&self, _peer: PeerId) -> Option<(i32, i32, String)> {
            self.calls.borrow_mut().push("end_of");
            self.end.borrow().clone()
        }
        fn queue(&self, _peer: PeerId) -> Option<(i32, i32, i32)> {
            self.calls.borrow_mut().push("queue");
            let mut q = self.queue.borrow_mut();
            if q.len() > 1 { Some(q.remove(0)) } else { q.first().copied() }
        }
    }

    fn test_peer(id: PeerId, host: PeerId, nonce: u8) -> Peer {
        let mut config = Config::default();
        config.session.password = "test-password".into();
        Peer::new(id, host, PROTOCOL_VERSION, config, [nonce; unseamless_core::protocol::AUTH_NONCE_LEN])
    }

    fn bye_frame(code: u32) -> (PeerId, Vec<u8>) {
        (THEM, ModMessage::Progress { seq: 1, kind: crate::session_flow::KIND_SESSION, id: code, who: String::new() }.encode())
    }

    /// The partner's hello (its `Peer::connect`), which our `Peer` answers with sends.
    fn hello_frames() -> Vec<(PeerId, Vec<u8>)> {
        test_peer(THEM, THEM, 0x22).connect().into_iter().map(|m| (THEM, m.encode())).collect()
    }

    fn session_over(wire: &Rc<FakeWire>, flags: &Rc<LinkFlags>) -> Session<SteamP2PTransport<FakeWire>> {
        let transport = SteamP2PTransport {
            net: Rc::clone(wire),
            local_id: ME,
            peer_id: THEM,
            watch: Rc::new(RefCell::new(SendWatch::new(Instant::now()))),
            flags: Rc::clone(flags),
        };
        Session::new(test_peer(ME, THEM, 0x11), transport)
    }

    #[test]
    fn a_received_goodbye_means_no_send_after_the_pump_that_read_it() {
        // Control: without the goodbye our Peer answers the hello (sends go out).
        let wire = Rc::new(FakeWire::default());
        let flags = Rc::new(LinkFlags::default());
        flags.linked.set(true);
        wire.inbound.borrow_mut().extend(hello_frames());
        let mut session = session_over(&wire, &flags);
        session.pump();
        assert!(wire.sends.get() > 0, "the hello is answered");
        assert!(!flags.closing.get());
        // The same batch with the partner's goodbye in it: nothing is sent in the pump that read it, or after.
        let wire = Rc::new(FakeWire::default());
        let flags = Rc::new(LinkFlags::default());
        flags.linked.set(true);
        wire.inbound.borrow_mut().extend(hello_frames());
        wire.inbound.borrow_mut().push(bye_frame(crate::session_flow::BYE_QUIT));
        let mut session = session_over(&wire, &flags);
        session.pump();
        assert_eq!(wire.sends.get(), 0, "no send after the goodbye was read");
        assert!(flags.closing.get());
        assert_eq!(flags.bye.get(), Some(crate::session_flow::BYE_QUIT));
        session.maintain();
        session.connect();
        assert_eq!(wire.sends.get(), 0, "nor in a later maintain or hello");
    }

    #[test]
    fn a_goodbye_before_the_link_is_ignored() {
        let wire = Rc::new(FakeWire::default());
        let flags = Rc::new(LinkFlags::default());
        wire.inbound.borrow_mut().push(bye_frame(crate::session_flow::BYE_LEFT));
        assert_eq!(goodbye_in(&[bye_frame(crate::session_flow::BYE_LEFT)]), Some(crate::session_flow::BYE_LEFT));
        let mut session = session_over(&wire, &flags);
        session.pump();
        assert!(!flags.closing.get(), "not linked: the goodbye does not mute the link");
        assert_eq!(flags.bye.get(), None);
        session.connect();
        assert!(wire.sends.get() > 0);
    }

    #[test]
    fn the_switch_off_keeps_build_23s_link() {
        // With `link_lifecycle` off the loop never sets `linked` or `closing`: a goodbye is read as before (the
        // Peer's progress), the transport keeps sending, and a refused send changes nothing the loop acts on.
        let flags = LinkFlags::default();
        assert!(!flags.linked.get() && !flags.closing.get() && flags.broken.get().is_none() && flags.bye.get().is_none());
        let wire = Rc::new(FakeWire::default());
        let flags = Rc::new(flags);
        wire.inbound.borrow_mut().extend(hello_frames());
        wire.inbound.borrow_mut().push(bye_frame(crate::session_flow::BYE_HOST_CLOSED));
        let mut session = session_over(&wire, &flags);
        session.pump();
        assert!(wire.sends.get() > 0);
        assert!(!flags.closing.get());
        assert!(wire.calls.borrow().is_empty(), "no close, no accept, no status read");
    }

    #[test]
    fn a_refused_send_marks_the_link_for_a_repair() {
        let wire = Rc::new(FakeWire::default());
        let flags = Rc::new(LinkFlags::default());
        let mut session = session_over(&wire, &flags);
        wire.send_result.set(steam::RESULT_OK);
        session.connect();
        assert_eq!(flags.broken.get(), None);
        wire.send_result.set(RESULT_CONNECT_FAILED);
        session.connect();
        assert_eq!(flags.broken.get(), Some(35));
        flags.broken.set(None);
        wire.send_result.set(RESULT_NO_CONNECTION);
        session.connect();
        assert_eq!(flags.broken.get(), Some(3));
    }

    #[test]
    fn the_start_closes_only_a_broken_session() {
        for (state, closes) in [(4, true), (5, true), (0, false), (1, false), (2, false), (3, false)] {
            let wire = FakeWire::default();
            *wire.end.borrow_mut() = Some((state, 1001, "reason".to_string()));
            let closed = start_link(&wire, THEM);
            assert_eq!(closed.is_some(), closes, "state {state}");
            let want: Vec<&str> = if closes { vec!["end_of", "close", "accept"] } else { vec!["end_of", "accept"] };
            assert_eq!(*wire.calls.borrow(), want, "state {state}");
        }
        // No status query: accepted as before.
        let wire = FakeWire::default();
        assert_eq!(start_link(&wire, THEM), None);
        assert_eq!(*wire.calls.borrow(), vec!["end_of", "accept"]);
        assert!(close_before_accept(4) && close_before_accept(5));
        assert!(!close_before_accept(0) && !close_before_accept(3));
    }

    #[test]
    fn close_at_end_table() {
        use LinkEnd::*;
        use crate::session_flow::{BYE_HOST_CLOSED, BYE_LEFT, BYE_QUIT};
        // The partner quits (its process exits): always closed.
        for state in [0, 1, 2, 3, 4, 5] {
            assert!(close_at_end(ByeReceived(BYE_QUIT), state, false), "state {state}: the partner's process exits");
        }
        // Every other end, ours or the partner's: closed toward a partner with the fix, or a broken session; never
        // toward a partner without the fix (build 22) whose process stays up, in states 0-3 (review 2026-12-07b/06).
        for end in [ByeReceived(BYE_LEFT), ByeReceived(BYE_HOST_CLOSED), GaveUp, AbsenceLeft, LostEnd, LobbyLost, Differ, OwnBye, Leave, Quit] {
            for state in [0, 1, 2, 3] {
                assert!(close_at_end(end, state, true), "{end:?} state {state}: a partner with the fix");
                assert!(!close_at_end(end, state, false), "{end:?} state {state}: a build 22 partner keeps its session");
            }
            assert!(close_at_end(end, 4, false) && close_at_end(end, 5, false), "{end:?}: broken anyway");
        }
        for end in [NotFound, Refused, SetupFailed] {
            assert!(!close_at_end(end, 4, true), "{end:?}: never linked");
        }
        // The retryable ends are the ones auto_session tries again.
        let retry: Vec<LinkEnd> =
            [ByeReceived(1), OwnBye, Leave, Quit, GaveUp, AbsenceLeft, LostEnd, LobbyLost, NotFound, Refused, Differ, SetupFailed]
                .into_iter()
                .filter(|e| e.retryable())
                .collect();
        assert_eq!(retry, vec![GaveUp, LostEnd, LobbyLost, NotFound, Refused]);
    }

    #[test]
    fn partner_has_fix_reads_same_or_release_23() {
        let token = |release: &str| Partner::Token(format!("1|{release}|abc123|def456"));
        assert!(partner_has_fix(&Verdict::Same, &Partner::Unknown));
        assert!(partner_has_fix(&Verdict::Unknown, &token("23")));
        assert!(partner_has_fix(&Verdict::Differ("x".into()), &token("24")));
        assert!(partner_has_fix(&Verdict::Unknown, &token("100")));
        assert!(!partner_has_fix(&Verdict::Unknown, &token("22")));
        assert!(!partner_has_fix(&Verdict::Unknown, &token("dev")));
        assert!(!partner_has_fix(&Verdict::Unknown, &Partner::Older));
        assert!(!partner_has_fix(&Verdict::Unknown, &Partner::Unknown));
        assert!(!partner_has_fix(&Verdict::Unknown, &Partner::Token("garbage".into())));
    }

    /// Spec 2026-12-07c/01 (sweep A F4): the first known reading of a link decides; a lobby leave (Unknown) keeps it; a
    /// new link (None) starts fresh.
    #[test]
    fn the_fix_verdict_survives_a_lobby_leave() {
        let token = |release: &str| Partner::Token(format!("1|{release}|abc123|def456"));
        // Link start: nothing known yet.
        assert_eq!(kept_fix(None, &Verdict::Unknown, &Partner::Unknown), None);
        // The partner's build-23 token arrives: the fix is known.
        let kept = kept_fix(None, &Verdict::Differ("x".into()), &token("23"));
        assert_eq!(kept, Some(true));
        // The partner leaves the lobby: the reading turns Unknown, the answer stays.
        assert_eq!(kept_fix(kept, &Verdict::Unknown, &Partner::Unknown), Some(true));
        // Same build, then the leave.
        let same = kept_fix(None, &Verdict::Same, &Partner::Unknown);
        assert_eq!(same, Some(true));
        assert_eq!(kept_fix(same, &Verdict::Unknown, &Partner::Unknown), Some(true));
        // A known older partner is a known "no", kept the same way.
        let older = kept_fix(None, &Verdict::Unknown, &Partner::Older);
        assert_eq!(older, Some(false));
        assert_eq!(kept_fix(older, &Verdict::Unknown, &Partner::Unknown), Some(false));
        // A new known reading in the same link replaces it.
        assert_eq!(kept_fix(Some(true), &Verdict::Unknown, &token("22")), Some(false));
        // The next link starts from None again: Unknown stays unknown (build 23's answer, no fix).
        assert_eq!(kept_fix(None, &Verdict::Unknown, &Partner::Unknown), None);
    }

    #[test]
    fn a_repair_never_closes_a_connecting_session() {
        for state in [1, 2, 3] {
            assert!(!repair_due(35, state, None), "state {state}: a connect in progress");
            assert!(!repair_due(3, state, None), "state {state}");
        }
        for state in [0, 4, 5] {
            assert!(repair_due(35, state, None), "state {state}");
            assert!(repair_due(3, state, None), "state {state}");
        }
        // Only a refusal repairs.
        assert!(!repair_due(1, 4, None));
        assert!(!repair_due(2, 4, None));
    }

    #[test]
    fn repairs_are_two_seconds_apart() {
        assert!(!repair_due(35, 4, Some(Duration::from_millis(1999))));
        assert!(repair_due(35, 4, Some(REPAIR_GAP)));
        assert!(repair_due(35, 4, Some(Duration::from_secs(9))));
        assert_eq!(REPAIRS_MAX, 10);
    }

    #[test]
    fn our_goodbye_is_acknowledged_before_the_close() {
        // The pure wait, on a simulated clock: acknowledged, not connected, capped, no status.
        let poll = |answers: Vec<Option<(i32, i32, i32)>>| {
            let mut answers = answers.into_iter();
            let mut clock = Duration::ZERO;
            wait_for_ack(
                move || answers.next().flatten(),
                move || {
                    clock += ACK_POLL;
                    clock
                },
                ACK_MAX,
            )
        };
        assert_eq!(poll(vec![Some((3, 1, 0)), Some((3, 0, 1)), Some((3, 0, 0))]), (Ack::Acked, ACK_POLL * 2));
        assert_eq!(poll(vec![Some((3, 1, 0)), Some((4, 1, 0))]), (Ack::NotConnected(4), ACK_POLL));
        assert_eq!(poll(vec![None]), (Ack::NoStatus, Duration::ZERO));
        let (ack, waited) = poll(vec![Some((3, 1, 1)); 200]);
        assert_eq!(ack, Ack::Capped);
        assert!(waited >= ACK_MAX && waited < ACK_MAX + ACK_POLL * 2);
        // The link's end: muted, the queue read until acknowledged, then the status, then the close.
        let wire = FakeWire::default();
        *wire.queue.borrow_mut() = vec![(3, 1, 0), (3, 0, 0)];
        *wire.end.borrow_mut() = Some((3, 0, String::new()));
        let flags = LinkFlags::default();
        end_link(&wire, THEM, 0, LinkEnd::OwnBye, &flags, true, true, 0);
        assert!(flags.closing.get());
        assert_eq!(*wire.calls.borrow(), vec!["queue", "queue", "end_of", "close"]);
        // A build 22 partner: acknowledged, the session left open.
        let wire = FakeWire::default();
        *wire.queue.borrow_mut() = vec![(3, 0, 0)];
        *wire.end.borrow_mut() = Some((3, 0, String::new()));
        end_link(&wire, THEM, 0, LinkEnd::OwnBye, &LinkFlags::default(), false, true, 0);
        assert_eq!(*wire.calls.borrow(), vec!["queue", "end_of"]);
        // No goodbye of ours: no wait.
        let wire = FakeWire::default();
        end_link(&wire, THEM, 0, LinkEnd::GaveUp, &LinkFlags::default(), true, false, 2);
        assert_eq!(*wire.calls.borrow(), vec!["end_of", "close"]);
        // A give-up toward a partner without the fix (build 22), its session connecting: left open (review).
        let wire = FakeWire::default();
        *wire.end.borrow_mut() = Some((1, 0, String::new()));
        end_link(&wire, THEM, 0, LinkEnd::GaveUp, &LinkFlags::default(), false, false, 0);
        assert_eq!(*wire.calls.borrow(), vec!["end_of"]);
    }

    #[test]
    fn end_generation_ends_only_its_own_generation() {
        let counter = AtomicU64::new(7);
        assert!(!end_generation_in(&counter, 6), "an older generation's end moves nothing");
        assert_eq!(counter.load(Ordering::Relaxed), 7);
        assert!(end_generation_in(&counter, 7));
        assert_eq!(counter.load(Ordering::Relaxed), 8);
        assert!(!end_generation_in(&counter, 7), "once");
        assert_eq!(counter.load(Ordering::Relaxed), 8);
    }

    #[test]
    fn a_lost_guest_ends_only_when_not_joining() {
        use crate::session_probe::JoinState::*;
        let long = Some(LOST_END_AFTER);
        assert!(lost_guest_ends(false, long, Idle));
        assert!(lost_guest_ends(false, long, Wanted));
        assert!(!lost_guest_ends(false, long, Joining), "the join driver ends a join in flight");
        assert!(!lost_guest_ends(false, long, Leaving));
        assert!(!lost_guest_ends(false, long, InSession), "in the game session: the join driver ends it");
        assert!(!lost_guest_ends(false, Some(Duration::from_secs(29)), Idle), "not yet");
        assert!(!lost_guest_ends(false, None, Idle), "not lost");
        assert!(!lost_guest_ends(true, long, Idle), "a host keeps its link while its lobby lists the partner");
    }

    #[test]
    fn three_foreign_owner_readings_lose_the_lobby() {
        // A host: readings that are not itself, three in a row.
        let mut n = 0;
        assert!(!owner_lost(true, Some(false), &mut n));
        assert!(!owner_lost(true, None, &mut n));
        assert!(owner_lost(true, Some(false), &mut n));
        // One reading of itself starts the count again.
        let mut n = 0;
        assert!(!owner_lost(true, Some(false), &mut n));
        assert!(!owner_lost(true, Some(false), &mut n));
        assert!(!owner_lost(true, Some(true), &mut n));
        assert!(!owner_lost(true, Some(false), &mut n));
        // A guest: the host's lobby passed to it (readings of itself); unreadable is not.
        let mut n = 0;
        assert!(!owner_lost(false, None, &mut n));
        assert!(!owner_lost(false, Some(false), &mut n));
        assert!(!owner_lost(false, Some(true), &mut n));
        assert!(!owner_lost(false, Some(true), &mut n));
        assert!(owner_lost(false, Some(true), &mut n));
    }

    #[test]
    fn a_new_search_forgets_the_build_verdict() {
        // Review of 2026-12-07b/06: a Differ read on an earlier partner (or an earlier build of this one) no longer
        // stops the retries of a later search; run_discovery_inner and run_session both start with this.
        BUILDS_DIFFER.store(true, Ordering::Relaxed);
        assert!(builds_differ());
        forget_build_verdict();
        assert!(!builds_differ());
    }

    #[test]
    fn a_link_that_answers_is_never_ended_over_the_lobby_owner() {
        use crate::session_probe::JoinState::*;
        let quiet = ABSENT_SILENCE;
        let heard = Duration::from_millis(200);
        // Review of 2026-12-07b/06: a host dropped from its own lobby for a few seconds while the relay link to its
        // guest still answers keeps the link (and the guest in its world keeps the side channel).
        assert!(!owner_ends_link(true, true, false, heard, Idle), "host: the link answers");
        assert!(!owner_ends_link(false, true, false, heard, Idle), "guest: the link answers");
        // Silent (lost, or nothing heard for 3 s): ended.
        assert!(owner_ends_link(true, true, true, heard, InSession), "host: lost");
        assert!(owner_ends_link(true, true, false, quiet, Joining), "host: silent");
        assert!(owner_ends_link(false, true, false, quiet, Idle));
        assert!(owner_ends_link(false, true, true, heard, Wanted));
        // A guest joining or in the game session: the join driver ends those, never the owner readings.
        assert!(!owner_ends_link(false, true, true, quiet, InSession), "guest in the host's world");
        assert!(!owner_ends_link(false, true, true, quiet, Joining));
        assert!(!owner_ends_link(false, true, true, quiet, Leaving));
        // No lost lobby: nothing.
        assert!(!owner_ends_link(true, false, true, quiet, Idle));
        // A host whose link ends later while its lobby still reads lost does not wait in that lobby.
        assert!(kept_lobby_lost(true, OWNER_READINGS));
        assert!(!kept_lobby_lost(true, OWNER_READINGS - 1));
        assert!(!kept_lobby_lost(false, OWNER_READINGS), "a guest never waits in a lobby");
    }
}
