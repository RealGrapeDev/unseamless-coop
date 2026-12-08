//! 2026-12-04: what the player is told about the co-op session, and what the session items and the connect key
//! do (docs/plans/2026-12-04/01-session-reopen-and-items.md; docs/PORT-2.7.2.0.md).
//!
//! Roles are fixed by config (`[debug] auto_session = "host" | "join"`): the host's item opens and closes its
//! world, the guest's item joins and leaves, the connect key (F9) does what the own item does while out of a
//! session, and the wrong item says why it does nothing.
//!
//! There is no stored state machine. The **view** a player sees ([`HostView`], [`GuestView`]) is a pure function
//! of facts read each frame: the game's lobby state and roster, the side channel, the two drivers' states
//! (`session_probe.rs`) and one stored fact, [`WORLD_CLOSED`]. A change of view is logged and gives one sentence
//! on the game's own message line (`coop_messages::show`; the mod's toasts are invisible with the overlay off),
//! and the item's name follows the view.
//!
//! A guest's view remembers two things the frame's facts cannot tell (review of 2026-12-04): that it already was
//! in the host's world (a reload there keeps lobby Client but leaves protocol 6 for the whole load, and is not
//! an end of the session), and that a session ended and its own world has not settled since ([`RETURNING`];
//! "not settled" alone is every loading screen of its own world).
//!
//! Who owns what: `session_probe.rs` the drivers and "is the old session gone"; this module the role,
//! [`WORLD_CLOSED`], the views and the sentences; `features/session_actions.rs` the leave; `coop.rs` the side
//! channel, its generation and the goodbye; `steam.rs` the lobby data.
//!
//! Game thread, except where a function says otherwise.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::config::AutoSession;
use unseamless_core::menu::SessionPhase;

use crate::session_probe::{CreateState, JoinState, LOBBY_CLIENT, LOBBY_HOST, LOBBY_NONE, LOBBY_TRY_JOIN};
use crate::solo_rules::{Live, live};

/// Progress kind of a session goodbye (`id` = one of the `BYE_*` codes, `who` = the sender's name). Sent by the
/// co-op driver thread on its way out (`coop.rs`), received into `progress`'s own queue.
pub const KIND_SESSION: u8 = 40;
/// The sender left the session on purpose (a guest's item or leave key).
pub const BYE_LEFT: u32 = 1;
/// The sender is the host and closed its world.
pub const BYE_HOST_CLOSED: u32 = 2;
/// The sender's game is shutting down.
pub const BYE_QUIT: u32 = 3;

const HOST_OPEN: &str = "Your world is open. Waiting for your partner.";
const HOST_REOPENING: &str = "Your world's session ended. Opening it again...";
const HOST_CLOSED: &str = "Your world is closed.";
const HOST_CANNOT_OPEN: &str = "Your world cannot be opened again in this game session. Restart the game.";
/// `host_repair` on (docs/plans/2026-12-07b/05-rejoin-in-place-game.md): the create driver stops only for bytes that
/// differ (the create, the reset or a repair's entry), which a restart does not cure either.
const HOST_CANNOT_OPEN_VERSION: &str = "Opening your world is not available with this game version.";
const GUEST_SEARCHING: &str = "Looking for your partner's world...";
const GUEST_JOINING: &str = "Found your partner. Joining their world...";
const GUEST_JOINED: &str = "You joined {name}'s world.";
const GUEST_BACK: &str = "You are back in your own world.";
const GUEST_STILL_RETURNING: &str = "Still returning to your own world. Try again in a moment.";
const HOST_USED_GUEST_ITEM: &str =
    "Co-op: Join World is your partner's item. You host: use Co-op: Open World / Close World.";
const GUEST_USED_HOST_ITEM: &str = "Only the host opens a world. Use Co-op: Join World.";
const NOT_READY: &str = "Co-op is not ready yet. Try again in a moment.";
const HOST_PARTNER_LEFT: &str = "{name} left your world. Your world stays open.";
const HOST_PARTNER_LOST: &str = "{name} lost connection. Your world stays open.";
const GUEST_LEFT: &str = "You left {name}'s world.";
const GUEST_HOST_CLOSED: &str = "{name} closed their world.";
const GUEST_LOST: &str = "The connection to {name}'s world was lost.";
const LINK_UNSTABLE: &str = "The co-op link to {name} is unstable.";
const LINK_BACK: &str = "The co-op link is back.";
const NOT_OPEN_YET: &str = "Your partner's world is not open yet. Waiting...";
const JOIN_WAITS: &str = "Joining as soon as your own world has settled...";
const JOIN_FAILED: &str = "Could not join your partner's world. Try again.";
const CANNOT_JOIN: &str = "Joining again needs a game restart.";
/// `join_rebuild` on (same spec): the one join refusal left, the join wrapper's bytes differ (no restart cures it).
const JOIN_UNSUPPORTED: &str = "Joining is not available with this game version.";
const LEAVE_REFUSED: &str = "Leaving is not available with this game version.";
const NO_WORLD_FOUND: &str = "No open world found. Ask your partner to open their world, then try again.";
/// Spec 2026-12-07b/06: the guest's retry series (auto_session), said once when it arms and once when its time is up
/// (`{key}` = the connect key's name).
pub(crate) const RETRY_ARMED: &str = "Reconnecting to your partner's world...";
pub(crate) const RETRY_TIME_UP: &str = "Couldn't reach your partner's world. Press {key} to try again.";
pub(crate) const RETRY_TIME_UP_NO_KEY: &str = "Couldn't reach your partner's world.";
/// A series whose last try found no listed world ends with the not-found sentence (review of 2026-12-07b/06).
pub(crate) const RETRY_NOT_LISTED: &str = NO_WORLD_FOUND;
/// The co-op driver's text when a join search found no lobby (`coop.rs` `run_discovery`).
const DRIVER_NO_WORLD: &str = "No open world found with this password.";

/// A "lost" sentence waits this many frames for the goodbye that names the real reason (it comes from another
/// thread on 100 ms polls, up to a few hundred ms after the roster or lobby change).
const END_WAIT_FRAMES: u64 = 90;
/// A goodbye or an own leave explains an end for this long.
const END_REASON_AGE: Duration = Duration::from_secs(5);
const SAY_GAP: Duration = Duration::from_secs(2);
const SAY_RETRY_FRAMES: u64 = 30;
const SAY_GIVE_UP: Duration = Duration::from_secs(10);
const SAY_QUEUE_MAX: usize = 8;
const CLOSED_REMINDER_GAP: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    Host,
    Guest,
    None,
}

impl Role {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Guest => "guest",
            Role::None => "none",
        }
    }
}

/// This game's role, from the live config's `debug.auto_session` (any thread: one short config lock).
pub(crate) fn role() -> Role {
    match crate::state::with(|c| c.debug.auto_session) {
        AutoSession::Host => Role::Host,
        AutoSession::Join => Role::Guest,
        AutoSession::Off => Role::None,
    }
}

/// Whether the flow is active: the live switch, the co-op modules (their readings and the message line), and
/// the driver of this game's role. Not active: both items and the connect key act as they did before.
pub(crate) fn active() -> bool {
    live(Live::SessionFlow)
        && crate::solo_rules::modules_installed()
        && match role() {
            Role::Host => crate::session_probe::has_create_driver(),
            Role::Guest => crate::session_probe::has_join_driver(),
            Role::None => false,
        }
}

/// What a host sees. Stored as its `u8`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum HostView {
    Closed = 0,
    CannotOpen = 1,
    Opening = 2,
    Open = 3,
    WithGuest = 4,
}

impl HostView {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => HostView::Closed,
            1 => HostView::CannotOpen,
            3 => HostView::Open,
            4 => HostView::WithGuest,
            _ => HostView::Opening,
        }
    }

    fn name(self) -> &'static str {
        match self {
            HostView::Closed => "Closed",
            HostView::CannotOpen => "CannotOpen",
            HostView::Opening => "Opening",
            HostView::Open => "Open",
            HostView::WithGuest => "WithGuest",
        }
    }
}

/// What a guest sees. Stored as its `u8`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum GuestView {
    Home = 0,
    Searching = 1,
    Joining = 2,
    InWorld = 3,
    Returning = 4,
}

impl GuestView {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => GuestView::Searching,
            2 => GuestView::Joining,
            3 => GuestView::InWorld,
            4 => GuestView::Returning,
            _ => GuestView::Home,
        }
    }

    fn name(self) -> &'static str {
        match self {
            GuestView::Home => "Home",
            GuestView::Searching => "Searching",
            GuestView::Joining => "Joining",
            GuestView::InWorld => "InWorld",
            GuestView::Returning => "Returning",
        }
    }
}

/// The host closed its world (item, leave key, an ending): nothing opens it again but Open World / the connect
/// key or a game restart. The one stored fact of the flow.
static WORLD_CLOSED: AtomicBool = AtomicBool::new(false);
/// The game session's roster size (0 without a session manager). Also read by the co-op driver thread.
pub(crate) static PLAYERS: AtomicU32 = AtomicU32::new(0);
/// Whether the frame before was in a session (lobby Host or Client), and when a session last ended.
static WAS_IN_SESSION: AtomicBool = AtomicBool::new(false);
static ENDED_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// A game session of this game ended and this game has not been settled in its own world since (a guest's
/// "Returning"). Set on the end edge ([`tick_facts`]), cleared by [`still_returning`].
static RETURNING: AtomicBool = AtomicBool::new(false);
/// When this player last left on purpose (a guest's or a role-less game's leave).
static OWN_LEAVE: Mutex<Option<Instant>> = Mutex::new(None);
/// The last goodbye received: (code, the sender's name, when).
static LAST_BYE: Mutex<Option<(u32, String, Instant)>> = Mutex::new(None);
/// The partner's Steam name as the game's roster last showed it (on screen only: a persona name never goes into
/// a log, docs/plans/2026-12-04/03-log-privacy.md), and that player's Steam ID (for its log tag only; 0 = unknown).
static PARTNER: Mutex<(String, u64)> = Mutex::new((String::new(), 0));
static HOST_VIEW: AtomicU8 = AtomicU8::new(HostView::Opening as u8);
static GUEST_VIEW: AtomicU8 = AtomicU8::new(GuestView::Home as u8);
/// Failure reasons from the co-op driver thread, waiting to be said.
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Spec 2026-12-07b/06 (`rejoin_retry`): failure sentences held for the guest's retry series; auto_session takes
/// them ([`held_failures`]), drops them when a series arms or goes on, and says them when it does not.
static HELD: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// A session end whose sentence waits for its reason: this module's tick count when it was seen.
static END_PENDING: Mutex<Option<u64>> = Mutex::new(None);
static TICKS: AtomicU64 = AtomicU64::new(0);
static ROLE_LOGGED: AtomicBool = AtomicBool::new(false);
static CANNOT_OPEN_SAID: AtomicBool = AtomicBool::new(false);
static LINK_SILENT: AtomicBool = AtomicBool::new(false);
/// The closed-world reminder: the last load it looked at, and when it was last said.
static REMINDER_SEQ: AtomicU32 = AtomicU32::new(0);
static REMINDER_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// A sentence for the game's message line, and the text this module's and `coop_messages`' log lines carry for
/// it. They differ only when the sentence names the partner by its Steam name, which no log sink could recognise.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Line {
    screen: String,
    log: String,
}

struct SayQueue {
    items: VecDeque<Line>,
    shown_at: Option<Instant>,
    /// When the front message was first refused by the game's queue, and the tick it is tried again on.
    first_try: Option<Instant>,
    next_try: u64,
}

static SAY: Mutex<SayQueue> =
    Mutex::new(SayQueue { items: VecDeque::new(), shown_at: None, first_try: None, next_try: 0 });

/// Whether the host closed its world (any thread).
pub(crate) fn world_closed() -> bool {
    WORLD_CLOSED.load(Ordering::Relaxed)
}

/// Close the host's world (any thread: the ending hook calls it). Logged on the edge only.
pub(crate) fn close_world(why: &str) {
    if !WORLD_CLOSED.swap(true, Ordering::Relaxed) {
        log::info!("session_flow: world closed ({why})");
    }
}

/// Open the host's world again: the create driver's stop counters start over and a leave still held is dropped.
pub(crate) fn open_world(why: &str) {
    if WORLD_CLOSED.swap(false, Ordering::Relaxed) {
        log::info!("session_flow: world open ({why})");
    }
    crate::session_probe::host_reopened();
    crate::features::session_actions::clear_held_leave();
}

/// This player left on purpose just now (picks the guest's "You left" sentence).
pub(crate) fn note_own_leave() {
    *OWN_LEAVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

pub(crate) fn own_leave_within(d: Duration) -> bool {
    OWN_LEAVE.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() <= d)
}

/// Whether a game session of this game ended within `d` (any thread).
pub(crate) fn ended_within(d: Duration) -> bool {
    ENDED_AT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() <= d)
}

/// Every frame, modules or not (it reads the session manager through the SDK only): the roster size, and the
/// moment a session ended.
pub(crate) fn tick_facts() {
    let (lobby, players) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let v = crate::session::read(s);
        (v.lobby_state, v.players)
    })
    .unwrap_or((LobbyState::None, 0));
    PLAYERS.store(players as u32, Ordering::Relaxed);
    let in_session = matches!(lobby, LobbyState::Host | LobbyState::Client);
    if WAS_IN_SESSION.swap(in_session, Ordering::Relaxed) && !in_session {
        *ENDED_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        RETURNING.store(true, Ordering::Relaxed);
    }
}

/// Whether a guest whose session ended is still on its way home: the latch of the end ([`RETURNING`]) holds
/// until lobby None, its own world type and a settled home are all read together. An ordinary load of its own
/// world later (which also reads "not settled") is not a return.
fn still_returning(latch: bool, lobby: u32, world_type: u8, settled: bool) -> bool {
    latch && (lobby != LOBBY_NONE || world_type != 0 || !settled)
}

/// The host's view, first match.
fn host_view(closed: bool, lobby: u32, players: u32, side_open: bool, create: CreateState) -> HostView {
    if closed {
        HostView::Closed
    } else if lobby == LOBBY_HOST && players >= 2 {
        HostView::WithGuest
    } else if lobby == LOBBY_HOST && side_open {
        // A game session with no password lobby a guest can find is not "open" yet.
        HostView::Open
    } else if create == CreateState::Stopped {
        HostView::CannotOpen
    } else {
        HostView::Opening
    }
}

/// What the guest's view is worked out from.
#[derive(Clone, Copy, Debug)]
struct GuestFacts {
    join: JoinState,
    coop_in_session: bool,
    linked: bool,
    lobby: u32,
    protocol: u32,
    /// A session ended and home has not been settled since ([`still_returning`]).
    returning: bool,
    /// The view of the frame before was InWorld.
    was_in_world: bool,
}

/// The guest's view, first match.
///
/// In the host's world = lobby Client with protocol 6 (Ingame), and it stays that while the lobby stays Client:
/// a guest that reloads inside the host's world (its death, a trip, following the host through a load) keeps
/// lobby Client and has protocol 7 (WaitReentryToMap) for the whole load. Protocol 7 is only reached from 6;
/// the first join's own protocol states (1 to 5) read Joining as long as the view was not InWorld before.
fn guest_view(f: &GuestFacts) -> GuestView {
    let wants = matches!(f.join, JoinState::Wanted | JoinState::Joining | JoinState::Leaving);
    if f.lobby == LOBBY_CLIENT && (f.protocol == 6 || f.protocol == 7 || f.was_in_world) {
        GuestView::InWorld
    } else if f.lobby == LOBBY_TRY_JOIN || f.lobby == LOBBY_CLIENT || (wants && f.linked) {
        GuestView::Joining
    } else if f.join == JoinState::Wanted || (f.coop_in_session && !f.linked) {
        GuestView::Searching
    } else if f.returning {
        GuestView::Returning
    } else {
        GuestView::Home
    }
}

/// What a change of view says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Msg {
    None,
    /// A sentence (`{name}` = the partner).
    Text(&'static str),
    /// The host's guest is gone and the host's session is still up: the sentence waits for the reason.
    PartnerGone,
    /// The guest's session ended: the sentence waits for the reason.
    SessionEnd,
}

/// The message of a change `from` -> `to` (the views of `role`, as their `u8`). `lobby_is_host`: the host's game
/// session is still up.
fn message_for(role: Role, from: u8, to: u8, lobby_is_host: bool) -> Msg {
    match role {
        Role::Host => {
            use HostView::*;
            match (HostView::from_u8(from), HostView::from_u8(to)) {
                (Closed | Opening | CannotOpen, Open) => Msg::Text(HOST_OPEN),
                (WithGuest, Open) => Msg::PartnerGone,
                (WithGuest, Opening) if lobby_is_host => Msg::PartnerGone,
                (Open | WithGuest, Opening) if !lobby_is_host => Msg::Text(HOST_REOPENING),
                (_, Closed) => Msg::Text(HOST_CLOSED),
                (_, CannotOpen) => Msg::Text(HOST_CANNOT_OPEN),
                _ => Msg::None,
            }
        }
        Role::Guest => {
            use GuestView::*;
            match (GuestView::from_u8(from), GuestView::from_u8(to)) {
                (Home | Returning, Searching) => Msg::Text(GUEST_SEARCHING),
                (Home | Searching | Returning, Joining) => Msg::Text(GUEST_JOINING),
                (_, InWorld) => Msg::Text(GUEST_JOINED),
                (InWorld, _) => Msg::SessionEnd,
                (Returning, Home) => Msg::Text(GUEST_BACK),
                _ => Msg::None,
            }
        }
        Role::None => Msg::None,
    }
}

/// The sentence of a pending end, once its reason is known: a goodbye (`bye`, its code, at most 5 s old) or an
/// own leave (within 5 s) at once, "lost" only after [`END_WAIT_FRAMES`].
fn end_sentence(role: Role, bye: Option<u32>, own_leave: bool, waited_frames: u64) -> Option<&'static str> {
    let late = waited_frames >= END_WAIT_FRAMES;
    match role {
        Role::Host => match bye {
            Some(BYE_LEFT | BYE_QUIT) => Some(HOST_PARTNER_LEFT),
            _ => late.then_some(HOST_PARTNER_LOST),
        },
        Role::Guest => {
            if own_leave {
                Some(GUEST_LEFT)
            } else if matches!(bye, Some(BYE_HOST_CLOSED | BYE_QUIT)) {
                Some(GUEST_HOST_CLOSED)
            } else {
                late.then_some(GUEST_LOST)
            }
        }
        // Nothing to say; the pending end is dropped once it is late.
        Role::None => late.then_some(""),
    }
}

/// What an item (1 host item, 2 guest item) does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    OpenWorld,
    Join,
    Leave,
    Say(&'static str),
    Nothing,
}

/// What `which` item does for `role` in its view (`view` = that role's view as its `u8`).
fn item_action(role: Role, which: u8, view: u8) -> Action {
    match (role, which) {
        (Role::Host, 1) => match HostView::from_u8(view) {
            HostView::Closed => Action::OpenWorld,
            HostView::CannotOpen => Action::Say(HOST_CANNOT_OPEN),
            HostView::Opening | HostView::Open | HostView::WithGuest => Action::Leave,
        },
        (Role::Guest, 2) => match GuestView::from_u8(view) {
            GuestView::Home => Action::Join,
            GuestView::Searching | GuestView::Joining | GuestView::InWorld => Action::Leave,
            GuestView::Returning => Action::Say(GUEST_STILL_RETURNING),
        },
        (Role::Host, 2) => Action::Say(HOST_USED_GUEST_ITEM),
        (Role::Guest, 1) => Action::Say(GUEST_USED_HOST_ITEM),
        _ => Action::Nothing,
    }
}

/// The name an item shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ItemName {
    HostOpen,
    HostOpening,
    HostClose,
    HostNotYours,
    GuestJoin,
    GuestReturning,
    GuestLeave,
    GuestNotYours,
}

fn item_name_for(role: Role, which: u8, host: HostView, guest: GuestView) -> ItemName {
    match (role, which) {
        (Role::Host, 1) => match host {
            HostView::Closed | HostView::CannotOpen => ItemName::HostOpen,
            HostView::Opening => ItemName::HostOpening,
            HostView::Open | HostView::WithGuest => ItemName::HostClose,
        },
        (Role::Host, _) => ItemName::GuestNotYours,
        (Role::Guest, 2) => match guest {
            GuestView::Home => ItemName::GuestJoin,
            GuestView::Returning => ItemName::GuestReturning,
            _ => ItemName::GuestLeave,
        },
        (Role::Guest, _) => ItemName::HostNotYours,
        (Role::None, 1) => ItemName::HostOpen,
        (Role::None, _) => ItemName::GuestJoin,
    }
}

/// The name of `which` item (1 host item, 2 guest item) from the stored views (any thread).
pub(crate) fn item_name(which: u8) -> ItemName {
    item_name_for(
        role(),
        which,
        HostView::from_u8(HOST_VIEW.load(Ordering::Relaxed)),
        GuestView::from_u8(GUEST_VIEW.load(Ordering::Relaxed)),
    )
}

/// `{name}` filled in: the partner's name, or "Your partner" / "your partner" when none is known.
fn fill_name(text: &str, name: Option<&str>) -> String {
    match name {
        Some(n) => text.replace("{name}", n),
        None => match text.strip_prefix("{name}") {
            Some(rest) => format!("Your partner{}", rest.replace("{name}", "your partner")),
            None => text.replace("{name}", "your partner"),
        },
    }
}

/// The partner's name for the screen and for the log: the roster's (a Steam persona name: the log gets that
/// player's tag in its place, or nothing when the id is not known), else the last goodbye's (a character name,
/// which logs carry anyway).
fn partner_names() -> (Option<String>, Option<String>) {
    let (roster, id) = PARTNER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !roster.trim().is_empty() {
        return (Some(roster), (id != 0).then(|| unseamless_core::diagnostics::peer_tag(id)));
    }
    let bye = LAST_BYE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|b| b.1.clone()).unwrap_or_default();
    // ("Your partner" is what a game with no character name sends.)
    let name = (!bye.trim().is_empty() && bye != "Your partner").then_some(bye);
    (name.clone(), name)
}

/// A sentence with `{name}` filled in twice: for the screen, and for the log.
fn named_line(text: &str, screen_name: Option<&str>, log_name: Option<&str>) -> Line {
    Line { screen: fill_name(text, screen_name), log: fill_name(text, log_name) }
}

fn say_named(text: &str) {
    let (screen, log) = partner_names();
    say_line(named_line(text, screen.as_deref(), log.as_deref()));
}

/// Queue a sentence for the game's message line. At most [`SAY_QUEUE_MAX`] wait (the oldest is dropped, logged);
/// [`tick`] shows one every 2 s, in gameplay only. Works with the flow not active too (its queue is emptied by
/// [`tick`], so it needs the co-op modules). The sentence that is already last in the queue is not added twice.
pub(crate) fn say(text: String) {
    say_line(Line { log: text.clone(), screen: text });
}

fn say_line(line: Line) {
    let Ok(mut q) = SAY.lock() else { return };
    if line.screen.is_empty() || q.items.back() == Some(&line) {
        return;
    }
    if q.items.len() >= SAY_QUEUE_MAX
        && let Some(dropped) = q.items.pop_front()
    {
        q.first_try = None;
        log::info!("session_flow: message dropped (queue full): {}", dropped.log);
    }
    q.items.push_back(line);
}

/// Show the front message, if it is time.
fn pump_say(ticks: u64) {
    if !crate::playstate::in_gameplay() || crate::sdk::with_active_main_player(|_| ()).is_none() {
        return;
    }
    let line = {
        let Ok(q) = SAY.lock() else { return };
        if q.shown_at.is_some_and(|t| t.elapsed() < SAY_GAP) || ticks < q.next_try {
            return;
        }
        match q.items.front() {
            Some(t) => t.clone(),
            None => return,
        }
    };
    // The game call runs with the queue unlocked. Its log lines carry the log text.
    let shown = crate::coop_messages::show_logged_as(&line.screen, &line.log);
    let Ok(mut q) = SAY.lock() else { return };
    if q.items.front() != Some(&line) {
        return;
    }
    if shown {
        q.items.pop_front();
        q.shown_at = Some(Instant::now());
        q.first_try = None;
    } else if q.first_try.get_or_insert_with(Instant::now).elapsed() >= SAY_GIVE_UP {
        log::warn!("session_flow: not shown after 10 s: {}", line.log);
        q.items.pop_front();
        q.first_try = None;
    } else {
        q.next_try = ticks + SAY_RETRY_FRAMES;
    }
}

/// The join driver: the host has no game session to join yet.
pub(crate) fn not_open_yet() {
    say(NOT_OPEN_YET.to_string());
}

/// The join driver: the join waits for this game's own world.
pub(crate) fn join_waits() {
    say(JOIN_WAITS.to_string());
}

/// The join driver: the request ended without a session.
pub(crate) fn join_failed() {
    // Spec 2026-12-07b/06: held for the retry (auto_session says it when the join's end is final).
    if hold_failure(crate::solo_rules::live_rejoin_retry(), role() == Role::Guest, active(), true) {
        hold(JOIN_FAILED.to_string());
        return;
    }
    say(JOIN_FAILED.to_string());
}

/// Whether a failure's sentence is held for the retry series (pure): the switch on, a guest, the flow active and a
/// failure that can pass.
fn hold_failure(retry_on: bool, guest: bool, active: bool, retryable: bool) -> bool {
    retry_on && guest && active && retryable
}

fn hold(text: String) {
    log::info!("session_flow: held for the retry: {text}");
    if let Ok(mut h) = HELD.lock()
        && h.len() < 8
    {
        h.push(text);
    }
}

/// The failure sentences held for the retry series, taken (auto_session, the game thread).
pub(crate) fn held_failures() -> Vec<String> {
    HELD.lock().map(|mut h| std::mem::take(&mut *h)).unwrap_or_default()
}

/// The join driver: no further join can be made in this game process (`join_rebuild` off only).
pub(crate) fn guest_cannot_join() {
    say(CANNOT_JOIN.to_string());
}

/// The join driver (`join_rebuild` on): the join wrapper's bytes differ from the charted ones; said on any press.
pub(crate) fn join_unsupported() {
    say(JOIN_UNSUPPORTED.to_string());
}

/// The host's "cannot open" sentence: with `host_repair` on only bytes that differ stop the create driver, so the
/// sentence names the game version, not a restart (pure; `repair` = the switch).
fn cannot_open_text(text: &'static str, repair: bool) -> &'static str {
    if text == HOST_CANNOT_OPEN && repair { HOST_CANNOT_OPEN_VERSION } else { text }
}

/// `session_actions`: the leave entry does not read as expected.
pub(crate) fn leave_refused() {
    say(LEAVE_REFUSED.to_string());
}

/// The co-op driver thread: an attempt failed (`why` = its plain-words reason). Only queued here; [`tick`] says it.
/// Spec 2026-12-07b/06: a `retryable` failure of a guest is held for the retry series instead ([`held_failures`]).
pub(crate) fn driver_failed(why: &str, retryable: bool) {
    if hold_failure(crate::solo_rules::live_rejoin_retry(), role() == Role::Guest, active(), retryable) {
        hold(failed_text(why));
        return;
    }
    if let Ok(mut f) = FAILED.lock()
        && f.len() < 8
    {
        f.push(why.to_string());
    }
}

/// How a driver failure is said.
fn failed_text(why: &str) -> String {
    if why == DRIVER_NO_WORLD { NO_WORLD_FOUND.to_string() } else { why.to_string() }
}

fn do_action(action: Action, why: &'static str) {
    match action {
        Action::Nothing => {}
        Action::Say(text) => say(cannot_open_text(text, crate::solo_rules::live_host_repair()).to_string()),
        Action::Leave => crate::features::session_actions::leave_session_now(why),
        Action::OpenWorld | Action::Join => {
            if crate::steam_ready::status() != crate::steam_ready::Status::Ready || !crate::playstate::in_gameplay() {
                say(NOT_READY.to_string());
                return;
            }
            if action == Action::OpenWorld {
                open_world(why);
                if !crate::coop::session_flags().in_session {
                    crate::coop::host(&crate::state::snapshot());
                }
            } else {
                crate::coop::join(&crate::state::snapshot());
            }
        }
    }
}

fn stored_view(role: Role) -> u8 {
    match role {
        Role::Host => HOST_VIEW.load(Ordering::Relaxed),
        Role::Guest => GUEST_VIEW.load(Ordering::Relaxed),
        Role::None => 0,
    }
}

/// An item was used by the local player (1 host item, 2 guest item); `why` goes into the log lines.
pub(crate) fn item_used(which: u8, why: &'static str) {
    let role = role();
    if matches!((role, which), (Role::Host, 2) | (Role::Guest, 1)) {
        log::info!(
            "session_flow: wrong item ({} used the {} item)",
            role.name(),
            if which == 1 { "host" } else { "guest" }
        );
    }
    do_action(item_action(role, which, stored_view(role)), why);
}

/// What the connect key does (pure; `repair` = the `host_repair` switch).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeyConnect {
    /// What the own item does.
    Item,
    /// The host's world is opening (a repair, a wait or a backoff): the create driver starts over now.
    Nudge,
    Nothing,
}

fn key_connect_for(role: Role, view: u8, repair: bool) -> KeyConnect {
    match role {
        Role::Host => match HostView::from_u8(view) {
            HostView::Closed | HostView::CannotOpen => KeyConnect::Item,
            HostView::Opening if repair => KeyConnect::Nudge,
            _ => KeyConnect::Nothing,
        },
        Role::Guest if matches!(GuestView::from_u8(view), GuestView::Home | GuestView::Returning) => KeyConnect::Item,
        _ => KeyConnect::Nothing,
    }
}

/// The connect key: what the own item does while out of a session, nothing otherwise. With `host_repair` on, a host
/// whose world is still opening (a repair, a wait or a backoff) has the create driver start over at once.
pub(crate) fn key_connect() {
    let role = role();
    let view = stored_view(role);
    match key_connect_for(role, view, crate::solo_rules::live_host_repair()) {
        KeyConnect::Item => do_action(item_action(role, if role == Role::Host { 1 } else { 2 }, view), "F9"),
        KeyConnect::Nudge => {
            log::info!("session_flow: F9 while the world is opening: the create driver starts over");
            crate::session_probe::host_reopened();
        }
        KeyConnect::Nothing => {}
    }
}

/// Whether the guest's stored view is Home (auto_session's join prompt and its key-less join).
pub(crate) fn guest_is_home() -> bool {
    GuestView::from_u8(GUEST_VIEW.load(Ordering::Relaxed)) == GuestView::Home
}

/// Every frame, right before `session_items::tick` (needs the co-op modules).
pub(crate) fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(tick_inner));
}

fn tick_inner() {
    let ticks = TICKS.fetch_add(1, Ordering::Relaxed) + 1;
    let role = role();
    if !ROLE_LOGGED.swap(true, Ordering::Relaxed) {
        log::info!("session_flow: role {}", role.name());
    }
    if !active() {
        // Nothing follows the views: goodbyes and driver failures are not kept for a later switch-on. A goodbye
        // still ends its sender's load for net_watch (a player who leaves mid-load never sends "finished").
        for e in crate::progress::take_session() {
            crate::net_watch::partner_loaded(e.from);
        }
        if let Ok(mut f) = FAILED.lock() {
            f.clear();
        }
        pump_say(ticks);
        return;
    }
    // 1. Goodbyes. A goodbye starts nothing: it only picks the sentence of an end.
    for e in crate::progress::take_session() {
        let what = match e.id {
            BYE_LEFT => "left",
            BYE_HOST_CLOSED => "host closed",
            BYE_QUIT => "quit",
            _ => "unknown",
        };
        log::info!("session_flow: goodbye from {}: {what}", unseamless_core::diagnostics::peer_tag(e.from));
        crate::net_watch::partner_loaded(e.from);
        *LAST_BYE.lock().unwrap_or_else(|e| e.into_inner()) = Some((e.id, e.who, Instant::now()));
    }
    // 2. The partner's name (and id, for its log tag), while the roster has it.
    let name = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        s.players.iter().filter(|p| !p.is_local_player).find_map(|p| {
            let units = &p.base.steam_name.bytes;
            let len = units.iter().position(|c| *c == 0).unwrap_or(units.len());
            let name = String::from_utf16_lossy(&units[..len]);
            (!name.trim().is_empty()).then_some((name, p.base.steam_id))
        })
    })
    .flatten();
    if let Some(partner) = name {
        *PARTNER.lock().unwrap_or_else(|e| e.into_inner()) = partner;
    }
    // 3. The view.
    let (lobby, protocol) = crate::session_probe::snapshot().map_or((LOBBY_NONE, 0), |s| (s.lobby, s.protocol));
    let (from, to, names) = match role {
        Role::Host => {
            let to = host_view(
                world_closed(),
                lobby,
                PLAYERS.load(Ordering::Relaxed),
                crate::coop::lobby_open(),
                crate::session_probe::create_state(),
            );
            let from = HostView::from_u8(HOST_VIEW.swap(to as u8, Ordering::Relaxed));
            (from as u8, to as u8, (from.name(), to.name()))
        }
        _ => {
            let returning = still_returning(
                RETURNING.load(Ordering::Relaxed),
                lobby,
                crate::session_probe::world_type(),
                crate::session_probe::home_settled(),
            );
            if !returning {
                RETURNING.store(false, Ordering::Relaxed);
            }
            let to = guest_view(&GuestFacts {
                join: crate::session_probe::join_state(),
                coop_in_session: crate::coop::session_flags().in_session,
                linked: crate::coop::is_linked(),
                lobby,
                protocol,
                returning,
                was_in_world: GuestView::from_u8(GUEST_VIEW.load(Ordering::Relaxed)) == GuestView::InWorld,
            });
            let from = GuestView::from_u8(GUEST_VIEW.swap(to as u8, Ordering::Relaxed));
            (from as u8, to as u8, (from.name(), to.name()))
        }
    };
    if from != to {
        log::info!("session_flow: {} {} -> {}", role.name(), names.0, names.1);
        match message_for(role, from, to, lobby == LOBBY_HOST) {
            Msg::None => {}
            Msg::Text(text) => {
                // The restart (or version) sentence is said once per process.
                if text != HOST_CANNOT_OPEN || !CANNOT_OPEN_SAID.swap(true, Ordering::Relaxed) {
                    say_named(cannot_open_text(text, crate::solo_rules::live_host_repair()));
                }
            }
            Msg::PartnerGone | Msg::SessionEnd => {
                *END_PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(ticks);
            }
        }
    }
    pending_end(role, to, lobby, ticks);
    closed_reminder(role, to);
    link_edge(lobby);
    // 4. What the co-op driver thread could not do.
    let failed: Vec<String> = FAILED.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default();
    for why in failed {
        say(failed_text(&why));
    }
    // 5. The message line.
    pump_say(ticks);
}

/// How long a pending end has waited for its reason, in frames, for [`end_sentence`]. A guest whose lobby still
/// (or again) reads Client has not lost its session: the wait does not count there, so "lost" is never concluded.
fn end_waited(role: Role, lobby: u32, start: u64, ticks: u64) -> u64 {
    if role == Role::Guest && lobby == LOBBY_CLIENT { 0 } else { ticks.saturating_sub(start) }
}

/// A pending end gets its sentence once the reason is known (or the wait is over).
fn pending_end(role: Role, view: u8, lobby: u32, ticks: u64) {
    let Some(start) = *END_PENDING.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let clear = || *END_PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // A guest that reads "in the host's world" again before the sentence was said never left it.
    if role == Role::Guest && GuestView::from_u8(view) == GuestView::InWorld {
        clear();
        return;
    }
    let bye = LAST_BYE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|b| b.2.elapsed() <= END_REASON_AGE)
        .map(|b| b.0);
    if let Some(text) = end_sentence(role, bye, own_leave_within(END_REASON_AGE), end_waited(role, lobby, start, ticks)) {
        say_named(text);
        clear();
    }
}

/// A closed world is said again after a load, at most once a minute (the item's name says it too).
fn closed_reminder(role: Role, view: u8) {
    let seq = crate::world_load::seq();
    if REMINDER_SEQ.swap(seq, Ordering::Relaxed) == seq || role != Role::Host || HostView::from_u8(view) != HostView::Closed {
        return;
    }
    let mut at = REMINDER_AT.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_some_and(|t| t.elapsed() < CLOSED_REMINDER_GAP) {
        return;
    }
    *at = Some(Instant::now());
    let key = crate::state::with(|c| {
        let name = c.gameplay.connect_key.trim().to_ascii_uppercase();
        unseamless_core::config::function_key_code(&name).map(|_| name)
    });
    say(match key {
        Some(key) => format!("Your world is closed. Use Co-op: Open World or press {key}."),
        None => "Your world is closed. Use Co-op: Open World.".to_string(),
    });
}

/// What a change of the side channel's silence says while the game session is up (`{name}` = the partner).
/// "Back" only when the link really answers again (`Connected`): a silence that ends because the link itself
/// ended (the host back to waiting in its kept lobby, a leave) says nothing here; the end has its own sentence.
fn link_sentence(was_silent: bool, phase: SessionPhase, game_session_up: bool) -> Option<&'static str> {
    let silent = phase == SessionPhase::ContactLost;
    if silent == was_silent || !game_session_up {
        None
    } else if silent {
        Some(LINK_UNSTABLE)
    } else {
        (phase == SessionPhase::Connected).then_some(LINK_BACK)
    }
}

/// The side channel went silent / came back while the game session is up (a message only).
fn link_edge(lobby: u32) {
    let phase = crate::coop::session_status().phase;
    let was_silent = LINK_SILENT.swap(phase == SessionPhase::ContactLost, Ordering::Relaxed);
    if let Some(text) = link_sentence(was_silent, phase, lobby == LOBBY_HOST || lobby == LOBBY_CLIENT) {
        say_named(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRY_CREATE: u32 = 1;
    const ON_LEAVE: u32 = 7;

    #[test]
    fn a_retryable_failure_is_held_and_a_final_one_said() {
        // Held: the switch on, a guest, the flow active, a failure that can pass.
        assert!(hold_failure(true, true, true, true));
        // Said as today: a final failure, the switch off, a host, the flow not active.
        assert!(!hold_failure(true, true, true, false));
        assert!(!hold_failure(false, true, true, true));
        assert!(!hold_failure(true, false, true, true));
        assert!(!hold_failure(true, true, false, true));
        // The held sentences are handed over once, in order.
        let _ = held_failures();
        hold("one".to_string());
        hold("two".to_string());
        assert_eq!(held_failures(), vec!["one".to_string(), "two".to_string()]);
        assert!(held_failures().is_empty());
        // The not-listed sentence is the one the failure says (held like the others: a running series goes on after
        // it, review of 2026-12-07b/06; said by auto_session when no series runs), and the series' end when its last
        // try found no listed world.
        assert_eq!(failed_text(DRIVER_NO_WORLD), NO_WORLD_FOUND);
        assert_eq!(RETRY_NOT_LISTED, NO_WORLD_FOUND);
    }

    #[test]
    fn host_view_table() {
        use CreateState::*;
        // Closed wins over everything, a session included.
        assert_eq!(host_view(true, LOBBY_HOST, 2, true, Up), HostView::Closed);
        assert_eq!(host_view(true, LOBBY_NONE, 0, false, Stopped), HostView::Closed);
        // A guest in the session.
        assert_eq!(host_view(false, LOBBY_HOST, 2, true, Up), HostView::WithGuest);
        assert_eq!(host_view(false, LOBBY_HOST, 2, false, Up), HostView::WithGuest);
        // Host with the password lobby is open; Host without it reads Opening (nobody can find it).
        assert_eq!(host_view(false, LOBBY_HOST, 1, true, Up), HostView::Open);
        assert_eq!(host_view(false, LOBBY_HOST, 1, false, Up), HostView::Opening);
        // No session: the driver's stop is "cannot open", anything else is on its way.
        assert_eq!(host_view(false, LOBBY_NONE, 0, true, Stopped), HostView::CannotOpen);
        assert_eq!(host_view(false, LOBBY_NONE, 0, true, Waiting), HostView::Opening);
        assert_eq!(host_view(false, TRY_CREATE, 0, true, InFlight), HostView::Opening);
        assert_eq!(host_view(false, ON_LEAVE, 1, true, Up), HostView::Opening);
        assert_eq!(host_view(false, LOBBY_NONE, 0, false, NotHost), HostView::Opening);
    }

    fn facts() -> GuestFacts {
        GuestFacts {
            join: JoinState::Idle,
            coop_in_session: false,
            linked: false,
            lobby: LOBBY_NONE,
            protocol: 0,
            returning: false,
            was_in_world: false,
        }
    }

    #[test]
    fn guest_view_table() {
        // A fresh guest is Home, never Returning: not settled yet, another world type, nothing counts before
        // a session ended.
        assert_eq!(guest_view(&facts()), GuestView::Home);
        assert!(!still_returning(false, LOBBY_NONE, 1, false));
        // 1. Client and Ingame.
        assert_eq!(guest_view(&GuestFacts { lobby: LOBBY_CLIENT, protocol: 6, ..facts() }), GuestView::InWorld);
        // A reload inside the host's world (a death, a trip): lobby Client, protocol 7 for the whole load, then
        // whatever the re-entry passes through. Still in the host's world: no change of view, so no sentence.
        let there = GuestFacts { lobby: LOBBY_CLIENT, was_in_world: true, ..facts() };
        for protocol in [7, 3, 4, 5, 6, 0] {
            assert_eq!(guest_view(&GuestFacts { protocol, ..there }), GuestView::InWorld);
        }
        assert_eq!(guest_view(&GuestFacts { lobby: LOBBY_CLIENT, protocol: 7, ..facts() }), GuestView::InWorld);
        // The lobby left Client: the session is over, whatever the view was.
        for lobby in [LOBBY_NONE, ON_LEAVE] {
            assert_ne!(guest_view(&GuestFacts { lobby, protocol: 6, was_in_world: true, ..facts() }), GuestView::InWorld);
        }
        // 2. The join is under way: lobby 4, Client before the first Ingame, or a wanted join with the link up.
        assert_eq!(guest_view(&GuestFacts { lobby: LOBBY_TRY_JOIN, ..facts() }), GuestView::Joining);
        for protocol in 1..=5 {
            assert_eq!(guest_view(&GuestFacts { lobby: LOBBY_CLIENT, protocol, ..facts() }), GuestView::Joining);
        }
        for join in [JoinState::Wanted, JoinState::Joining, JoinState::Leaving] {
            assert_eq!(guest_view(&GuestFacts { join, coop_in_session: true, linked: true, ..facts() }), GuestView::Joining);
        }
        // 3. Searching: a wanted join without the link, or the side channel still looking.
        assert_eq!(guest_view(&GuestFacts { join: JoinState::Wanted, coop_in_session: true, ..facts() }), GuestView::Searching);
        assert_eq!(guest_view(&GuestFacts { coop_in_session: true, ..facts() }), GuestView::Searching);
        // 4. Returning, only after a session ended: the lobby, the world type or the settle still say "not home".
        assert!(still_returning(true, ON_LEAVE, 0, true));
        assert!(still_returning(true, LOBBY_NONE, 1, true));
        assert!(still_returning(true, LOBBY_NONE, 0, false));
        assert_eq!(guest_view(&GuestFacts { returning: true, lobby: ON_LEAVE, ..facts() }), GuestView::Returning);
        assert_eq!(guest_view(&GuestFacts { returning: true, ..facts() }), GuestView::Returning);
        // A search or a join asked for on the way home is shown first.
        assert_eq!(guest_view(&GuestFacts { returning: true, coop_in_session: true, ..facts() }), GuestView::Searching);
        // 5. Home again once all three read "home" together; the latch is then gone, so a later load of its own
        // world (not settled for a while, every time) is Home, not another return.
        assert!(!still_returning(true, LOBBY_NONE, 0, true));
        assert!(!still_returning(false, LOBBY_NONE, 0, false));
        assert_eq!(guest_view(&facts()), GuestView::Home);
        // A linked side channel with no join wanted is Home too.
        assert_eq!(guest_view(&GuestFacts { coop_in_session: true, linked: true, ..facts() }), GuestView::Home);
    }

    #[test]
    fn a_reload_in_the_hosts_world_is_not_an_end() {
        // The whole of a guest's death in the host's world, frame by frame: Ingame, the reload, Ingame again.
        let mut view = GuestView::Joining;
        let mut said = Vec::new();
        for protocol in [6, 6, 7, 7, 7, 6, 6] {
            let was_in_world = view == GuestView::InWorld;
            let to = guest_view(&GuestFacts { lobby: LOBBY_CLIENT, protocol, was_in_world, ..facts() });
            if to != view {
                said.push(message_for(Role::Guest, view as u8, to as u8, false));
            }
            view = to;
        }
        // One sentence: the join. Nothing about a lost connection, no second "You joined".
        assert_eq!(said, vec![Msg::Text(GUEST_JOINED)]);
        // And a pending end is never concluded as "lost" while the lobby still reads Client, however long it waits.
        assert_eq!(end_waited(Role::Guest, LOBBY_CLIENT, 10, 5000), 0);
        assert_eq!(end_sentence(Role::Guest, None, false, end_waited(Role::Guest, LOBBY_CLIENT, 10, 5000)), None);
        // Out of the session it counts, for both roles (a host's lobby stays Host when its guest is gone).
        assert_eq!(end_waited(Role::Guest, LOBBY_NONE, 10, 100), 90);
        assert_eq!(end_waited(Role::Guest, ON_LEAVE, 10, 100), 90);
        assert_eq!(end_waited(Role::Host, LOBBY_HOST, 10, 100), 90);
        assert_eq!(end_sentence(Role::Guest, None, false, end_waited(Role::Guest, LOBBY_NONE, 10, 100)), Some(GUEST_LOST));
    }

    #[test]
    fn the_link_is_back_only_when_it_answers_again() {
        use SessionPhase::*;
        // Silent with the game session up: unstable. Answering again: back.
        assert_eq!(link_sentence(false, ContactLost, true), Some(LINK_UNSTABLE));
        assert_eq!(link_sentence(true, Connected, true), Some(LINK_BACK));
        // The silence ended because the link ended (the host waits again in its kept lobby, a leave, a new
        // search): nothing is "back".
        for phase in [Hosting, Solo, Connecting] {
            assert_eq!(link_sentence(true, phase, true), None);
        }
        // No change, or no game session: nothing.
        assert_eq!(link_sentence(true, ContactLost, true), None);
        assert_eq!(link_sentence(false, Connected, true), None);
        assert_eq!(link_sentence(false, ContactLost, false), None);
        assert_eq!(link_sentence(true, Connected, false), None);
    }

    #[test]
    fn item_action_table() {
        let h = |v: HostView| item_action(Role::Host, 1, v as u8);
        assert_eq!(h(HostView::Closed), Action::OpenWorld);
        assert_eq!(h(HostView::CannotOpen), Action::Say(HOST_CANNOT_OPEN));
        // Spec 05: with `host_repair` on the item says the version sentence (only differing bytes stop the driver);
        // off, build 23's restart sentence. Every other sentence passes through unchanged.
        let Action::Say(text) = h(HostView::CannotOpen) else { panic!("a sentence") };
        assert_eq!(cannot_open_text(text, true), HOST_CANNOT_OPEN_VERSION);
        assert_eq!(cannot_open_text(text, false), HOST_CANNOT_OPEN);
        assert!(!HOST_CANNOT_OPEN_VERSION.contains("Restart"));
        assert_eq!(cannot_open_text(HOST_USED_GUEST_ITEM, true), HOST_USED_GUEST_ITEM);
        assert_eq!(h(HostView::Opening), Action::Leave);
        assert_eq!(h(HostView::Open), Action::Leave);
        assert_eq!(h(HostView::WithGuest), Action::Leave);
        let g = |v: GuestView| item_action(Role::Guest, 2, v as u8);
        assert_eq!(g(GuestView::Home), Action::Join);
        assert_eq!(g(GuestView::Searching), Action::Leave);
        assert_eq!(g(GuestView::Joining), Action::Leave);
        assert_eq!(g(GuestView::InWorld), Action::Leave);
        assert_eq!(g(GuestView::Returning), Action::Say(GUEST_STILL_RETURNING));
        // The wrong item gives a sentence and nothing else, in every view.
        for v in 0..5u8 {
            assert_eq!(item_action(Role::Host, 2, v), Action::Say(HOST_USED_GUEST_ITEM));
            assert_eq!(item_action(Role::Guest, 1, v), Action::Say(GUEST_USED_HOST_ITEM));
            assert_eq!(item_action(Role::None, 1, v), Action::Nothing);
            assert_eq!(item_action(Role::None, 2, v), Action::Nothing);
        }
        // The names follow the same views.
        assert_eq!(item_name_for(Role::Host, 1, HostView::Closed, GuestView::Home), ItemName::HostOpen);
        assert_eq!(item_name_for(Role::Host, 1, HostView::CannotOpen, GuestView::Home), ItemName::HostOpen);
        assert_eq!(item_name_for(Role::Host, 1, HostView::Opening, GuestView::Home), ItemName::HostOpening);
        assert_eq!(item_name_for(Role::Host, 1, HostView::WithGuest, GuestView::Home), ItemName::HostClose);
        assert_eq!(item_name_for(Role::Host, 2, HostView::Open, GuestView::Home), ItemName::GuestNotYours);
        assert_eq!(item_name_for(Role::Guest, 2, HostView::Opening, GuestView::Home), ItemName::GuestJoin);
        assert_eq!(item_name_for(Role::Guest, 2, HostView::Opening, GuestView::Returning), ItemName::GuestReturning);
        assert_eq!(item_name_for(Role::Guest, 2, HostView::Opening, GuestView::Searching), ItemName::GuestLeave);
        assert_eq!(item_name_for(Role::Guest, 1, HostView::Opening, GuestView::InWorld), ItemName::HostNotYours);
    }

    /// Spec 05: F9 on a host whose world is opening (a repair, a wait or a backoff) has the create driver start over
    /// (`host_reopened`) with `host_repair` on; off, nothing (build 23). Closed and CannotOpen use the item as before; the
    /// guest's key is unchanged.
    #[test]
    fn f9_in_opening_nudges_the_create_driver() {
        let opening = HostView::Opening as u8;
        assert_eq!(key_connect_for(Role::Host, opening, true), KeyConnect::Nudge);
        assert_eq!(key_connect_for(Role::Host, opening, false), KeyConnect::Nothing);
        for repair in [true, false] {
            assert_eq!(key_connect_for(Role::Host, HostView::Closed as u8, repair), KeyConnect::Item);
            assert_eq!(key_connect_for(Role::Host, HostView::CannotOpen as u8, repair), KeyConnect::Item);
            assert_eq!(key_connect_for(Role::Host, HostView::Open as u8, repair), KeyConnect::Nothing);
            assert_eq!(key_connect_for(Role::Host, HostView::WithGuest as u8, repair), KeyConnect::Nothing);
            assert_eq!(key_connect_for(Role::Guest, GuestView::Home as u8, repair), KeyConnect::Item);
            assert_eq!(key_connect_for(Role::Guest, GuestView::Returning as u8, repair), KeyConnect::Item);
            assert_eq!(key_connect_for(Role::Guest, GuestView::Searching as u8, repair), KeyConnect::Nothing);
            assert_eq!(key_connect_for(Role::Guest, GuestView::InWorld as u8, repair), KeyConnect::Nothing);
            assert_eq!(key_connect_for(Role::None, opening, repair), KeyConnect::Nothing);
        }
    }

    #[test]
    fn message_for_table() {
        let host = |from: HostView, to: HostView, up: bool| message_for(Role::Host, from as u8, to as u8, up);
        for from in [HostView::Closed, HostView::Opening, HostView::CannotOpen] {
            assert_eq!(host(from, HostView::Open, true), Msg::Text(HOST_OPEN));
        }
        // The guest is gone, the session is up: the sentence waits for the reason.
        assert_eq!(host(HostView::WithGuest, HostView::Open, true), Msg::PartnerGone);
        assert_eq!(host(HostView::WithGuest, HostView::Opening, true), Msg::PartnerGone);
        // The session itself ended.
        assert_eq!(host(HostView::WithGuest, HostView::Opening, false), Msg::Text(HOST_REOPENING));
        assert_eq!(host(HostView::Open, HostView::Opening, false), Msg::Text(HOST_REOPENING));
        // Only the password lobby went away under an open session: nothing to say.
        assert_eq!(host(HostView::Open, HostView::Opening, true), Msg::None);
        for from in [HostView::Opening, HostView::Open, HostView::WithGuest, HostView::CannotOpen] {
            assert_eq!(host(from, HostView::Closed, false), Msg::Text(HOST_CLOSED));
        }
        assert_eq!(host(HostView::Opening, HostView::CannotOpen, false), Msg::Text(HOST_CANNOT_OPEN));
        // Spec 05: the sentence shown for it (the version one with `host_repair` on).
        let Msg::Text(text) = host(HostView::Opening, HostView::CannotOpen, false) else { panic!("a sentence") };
        assert_eq!(cannot_open_text(text, true), "Opening your world is not available with this game version.");
        assert_eq!(cannot_open_text(text, false), HOST_CANNOT_OPEN);
        assert_eq!(cannot_open_text(HOST_OPEN, true), HOST_OPEN);
        // The guest's version sentence names no restart either.
        assert_eq!(JOIN_UNSUPPORTED, "Joining is not available with this game version.");
        assert!(!JOIN_UNSUPPORTED.contains("restart"));
        assert_eq!(host(HostView::Open, HostView::WithGuest, true), Msg::None);
        assert_eq!(host(HostView::Closed, HostView::Opening, false), Msg::None);

        let guest = |from: GuestView, to: GuestView| message_for(Role::Guest, from as u8, to as u8, false);
        assert_eq!(guest(GuestView::Home, GuestView::Searching), Msg::Text(GUEST_SEARCHING));
        assert_eq!(guest(GuestView::Returning, GuestView::Searching), Msg::Text(GUEST_SEARCHING));
        for from in [GuestView::Home, GuestView::Searching, GuestView::Returning] {
            assert_eq!(guest(from, GuestView::Joining), Msg::Text(GUEST_JOINING));
        }
        assert_eq!(guest(GuestView::Joining, GuestView::InWorld), Msg::Text(GUEST_JOINED));
        for to in [GuestView::Home, GuestView::Searching, GuestView::Joining, GuestView::Returning] {
            assert_eq!(guest(GuestView::InWorld, to), Msg::SessionEnd);
        }
        assert_eq!(guest(GuestView::Returning, GuestView::Home), Msg::Text(GUEST_BACK));
        // A join that gave up says its own sentence elsewhere.
        assert_eq!(guest(GuestView::Joining, GuestView::Home), Msg::None);
        assert_eq!(guest(GuestView::Searching, GuestView::Home), Msg::None);
        assert_eq!(guest(GuestView::Joining, GuestView::Returning), Msg::None);
        assert_eq!(message_for(Role::None, 0, 3, true), Msg::None);
    }

    #[test]
    fn end_sentence_waits_for_the_goodbye() {
        // Host: "left" at once with the goodbye (a quit counts as one), "lost" only after 90 frames.
        assert_eq!(end_sentence(Role::Host, Some(BYE_LEFT), false, 0), Some(HOST_PARTNER_LEFT));
        assert_eq!(end_sentence(Role::Host, Some(BYE_QUIT), false, 0), Some(HOST_PARTNER_LEFT));
        assert_eq!(end_sentence(Role::Host, None, false, 0), None);
        assert_eq!(end_sentence(Role::Host, None, false, 89), None);
        assert_eq!(end_sentence(Role::Host, None, false, 90), Some(HOST_PARTNER_LOST));
        // A goodbye that came a little later still picks "left".
        assert_eq!(end_sentence(Role::Host, Some(BYE_LEFT), false, 40), Some(HOST_PARTNER_LEFT));
        // Guest: its own leave at once (and first), "closed" at once with the host's goodbye, else "lost" late.
        assert_eq!(end_sentence(Role::Guest, None, true, 0), Some(GUEST_LEFT));
        assert_eq!(end_sentence(Role::Guest, Some(BYE_HOST_CLOSED), true, 0), Some(GUEST_LEFT));
        assert_eq!(end_sentence(Role::Guest, Some(BYE_HOST_CLOSED), false, 0), Some(GUEST_HOST_CLOSED));
        assert_eq!(end_sentence(Role::Guest, Some(BYE_QUIT), false, 0), Some(GUEST_HOST_CLOSED));
        assert_eq!(end_sentence(Role::Guest, None, false, 89), None);
        assert_eq!(end_sentence(Role::Guest, None, false, 90), Some(GUEST_LOST));
        // A guest's goodbye to a guest explains nothing.
        assert_eq!(end_sentence(Role::Guest, Some(BYE_LEFT), false, 10), None);
    }

    #[test]
    fn a_sentence_names_the_partner_or_says_your_partner() {
        assert_eq!(fill_name(HOST_PARTNER_LEFT, Some("Melina")), "Melina left your world. Your world stays open.");
        assert_eq!(fill_name(HOST_PARTNER_LEFT, None), "Your partner left your world. Your world stays open.");
        assert_eq!(fill_name(GUEST_LOST, None), "The connection to your partner's world was lost.");
        assert_eq!(fill_name(GUEST_JOINED, Some("Melina")), "You joined Melina's world.");
        assert_eq!(fill_name(HOST_CLOSED, None), HOST_CLOSED);
        assert_eq!(failed_text(DRIVER_NO_WORLD), NO_WORLD_FOUND);
        assert_eq!(failed_text("Steam networking unavailable."), "Steam networking unavailable.");
    }

    #[test]
    fn a_steam_name_is_on_screen_only_and_the_log_gets_the_tag() {
        // Every sentence that names the partner: the roster's Steam name on screen, the player's tag in the log.
        let (persona, tag) = ("Some Steam Name", "peer-k0a1b2c3d");
        for text in [GUEST_JOINED, HOST_PARTNER_LEFT, HOST_PARTNER_LOST, GUEST_LEFT, GUEST_HOST_CLOSED, GUEST_LOST, LINK_UNSTABLE] {
            assert!(text.contains("{name}"), "{text}");
            let line = named_line(text, Some(persona), Some(tag));
            assert!(line.screen.contains(persona) && !line.screen.contains(tag), "{}", line.screen);
            assert!(line.log.contains(tag) && !line.log.contains(persona), "{}", line.log);
            // The roster gave no id: the log says "your partner", never the name.
            let line = named_line(text, Some(persona), None);
            assert!(line.screen.contains(persona));
            assert!(!line.log.contains(persona) && line.log.to_lowercase().contains("your partner"), "{}", line.log);
        }
        assert_eq!(
            named_line(GUEST_JOINED, Some(persona), Some(tag)),
            Line { screen: "You joined Some Steam Name's world.".to_string(), log: "You joined peer-k0a1b2c3d's world.".to_string() }
        );
        // A character name (from a goodbye) is the same in both; a sentence without a name is one text.
        let line = named_line(GUEST_HOST_CLOSED, Some("Melina"), Some("Melina"));
        assert_eq!(line.screen, line.log);
        let line = named_line(HOST_OPEN, Some(persona), Some(tag));
        assert_eq!((line.screen.as_str(), line.log.as_str()), (HOST_OPEN, HOST_OPEN));
    }
}
