//! Fork (2026-12-02): connection and choppiness evidence (log only). Run 33: the guest's session ended
//! with code 0x81040006, which the network session raises when one of its connections is dead (static
//! analysis of 2.7.2.0: `0x1423FF640` walks the session's connections `[+0x4F0..+0x4F8)`; a connection
//! whose state `+0x68` is 0 while the session state `+0x3CC` is 2 leaves through `0x1423FF380`); and the
//! partner meter saw the host's character move on only ~14 frames a second with 2 s holds. Neither says
//! whether the packets stopped / came in bursts, or the game applied them unevenly. This module counts
//! the game's own packets per player:
//! - received: the socket worker `0x142644B70` reads each packet (`ReadP2PPacket`, channel 30), finds the
//!   connection by sender (+0x138) and hands it to `0x142647D60` -> `0x142646810(conn + 0x20, data, len)`
//!   (hooked here, register-preserving; sender = `[rcx + 0x118]`);
//! - sent: session_probe's hook on the game's send wrapper `0x142644AD0(mgr, steam id, data, len, ..)`
//!   calls [`on_send`].
//!
//! Every [`WINDOW`] in a session it logs, per player: packets and bytes in/out per second, the longest
//! gap each way, and Steam's state of the game's P2P link (`ISteamNetworking::GetP2PSessionState`:
//! active, connecting, error, relayed, bytes/packets queued; never the address). A gap over
//! [`GAP_NOTE`] is logged when the next packet arrives. Frames over [`STALL`] are logged with what the
//! game was doing. Live switch `net_watch`.
//!
//! 2026-12-06 (docs/plans/2026-12-06/04-smooth-partner-movement.md), also under `net_watch`:
//! - B2, the side-channel clock: in a session every [`motion::clock::PING_EVERY_MS`] a ping (progress kind
//!   [`KIND_TIME_PING`], this game's wall time in ms); every game answers at once ([`KIND_TIME_PONG`], the ping's time and
//!   its own); the round trip with the smallest time of the last minute gives the offset between the two PCs' clocks, one
//!   line a minute. [`shared_clock_ms`] is the host's clock (B3's event lines).
//! - B4, frame attribution: this mod's own module ticks per frame on the game thread (the timed ticks of
//!   session_actions, summed by [`game_step_took`]; the co-op thread's steps are not in it); the slow-frame line names
//!   the frames where ours took over [`OURS_SLOW`] and the longest.
//! - B6: around each world reset this mod runs (5 s before to 5 s after), the network thread's longest tick gap (a
//!   log-only hook on its per-tick sleep entry, [`NET_TICK_ENTRY_OFFSET`]), the longest gap between game packets read or
//!   sent, and the most packets Steam held queued, one line per reset. Gaps are kept as the longest per second of the
//!   last [`GAP_SECONDS`] seconds, so the 33 ms ticks after a reset cannot push the hole out.
//!
//! 2026-12-07 (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md): the unread guard (live switch `unread_guard`;
//! see its section below).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::diagnostics::peer_tag;
use unseamless_core::motion;

const WINDOW: Duration = Duration::from_secs(2);
const GAP_NOTE: Duration = Duration::from_millis(1000);
const STALL: Duration = Duration::from_millis(250);
const SLOW_FRAME: Duration = Duration::from_millis(25);

const RECV_OFFSET: usize = 0x1_4264_6810 - 0x1_4000_0000;
const RECV_PROLOGUE: [u8; 14] = [0x4C, 0x8B, 0xDC, 0x53, 0x55, 0x41, 0x56, 0x48, 0x81, 0xEC, 0xA0, 0x08, 0x00, 0x00];
/// The sender's Steam id, from the receive function's `rcx` (connection + 0x20; the id at +0x138).
const RECV_SENDER: usize = 0x118;

static BASE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default, Clone, Copy)]
struct Way {
    packets: u32,
    bytes: u64,
    last: Option<Instant>,
    max_gap: Duration,
}

impl Way {
    fn note(&mut self, len: u32) -> Option<Duration> {
        let now = Instant::now();
        let gap = self.last.map(|t| now - t);
        if let Some(g) = gap {
            self.max_gap = self.max_gap.max(g);
        }
        self.last = Some(now);
        self.packets += 1;
        self.bytes += u64::from(len);
        gap
    }
}

#[derive(Default)]
struct Peer {
    inbound: Way,
    outbound: Way,
}

static PEERS: Mutex<Option<HashMap<u64, Peer>>> = Mutex::new(None);

struct Clock {
    last_frame: Option<Instant>,
    window_start: Instant,
    /// Frames of [`SLOW_FRAME`] or more in this window, and the longest frame, outside this game's cutscenes.
    slow: u32,
    longest: Duration,
    /// Frames of [`SLOW_FRAME`] or more while this game's cutscene played (a 30 fps cutscene makes every frame one;
    /// spec 2026-12-05b/06 item 6): counted apart, named in the note only.
    slow_cut: u32,
    /// B4: frames whose own module ticks took over [`OURS_SLOW`], how many of them were slow frames, the longest.
    ours_over: u32,
    ours_in_slow: u32,
    ours_longest: Duration,
    /// Spec 2026-12-07c/11 decision 4 (`log_budgets`): the same with the hooks' time added (frames over [`OURS_SLOW`],
    /// how many were slow frames, and the frame where ticks and hooks together took longest, with its parts).
    all_over: u32,
    all_in_slow: u32,
    all_longest: OursFrame,
}
static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// This process's monotonic clock in ms (since its first use).
static MONO_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

pub(crate) fn mono_ms() -> u64 {
    MONO_START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// This PC's wall clock (UTC ms since 1970), the clock of the log lines' time stamps.
fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `Progress` kinds of the side-channel clock (docs/plans/2026-12-06/04 B2): a ping (`id` = the pinging game's wall time
/// in ms, low 32 bits; `who` = its nonce) and its pong (`id` = the ping's `id`; `who` = the answering game's wall time,
/// the ping's nonce, whether the answering game hosts). Build 21 does not know them: it logs `unknown progress kind 36`
/// once per ping, so while a player of the session has left 3 pings unanswered (never a ping or pong from it), a game
/// pings only every 5 minutes.
pub const KIND_TIME_PING: u8 = 36;
pub const KIND_TIME_PONG: u8 = 37;
/// Pings kept for their pongs.
const PINGS_KEPT: usize = 8;

struct TimeSync {
    nonce: u32,
    last_ping: Option<u64>,
    /// The players a ping or pong came from this session, and the pings sent while each other player was in it.
    heard: std::collections::HashSet<u64>,
    tries: HashMap<u64, u32>,
    /// When the session's roster was last read for the quiet rate (at most once a second).
    members_read: Option<u64>,
    silent: u32,
    /// (id sent = wall ms low 32 bits, wall ms, monotonic ms) of the last pings.
    sent: Vec<(u32, u64, u64)>,
    peers: HashMap<u64, motion::clock::Best>,
    host: Option<u64>,
    last_line: Option<u64>,
}

static TIME_SYNC: Mutex<Option<TimeSync>> = Mutex::new(None);

fn with_time_sync<R>(f: impl FnOnce(&mut TimeSync) -> R) -> Option<R> {
    let mut g = TIME_SYNC.try_lock().ok()?;
    let t = g.get_or_insert_with(|| TimeSync {
        // A per-run number: the process id mixed with the start time (no randomness source is needed, only a value two
        // games are unlikely to share).
        nonce: std::process::id().wrapping_mul(2_654_435_761) ^ (wall_ms() as u32),
        last_ping: None,
        heard: std::collections::HashSet::new(),
        tries: HashMap::new(),
        members_read: None,
        silent: 0,
        sent: Vec::new(),
        peers: HashMap::new(),
        host: None,
        last_line: None,
    });
    Some(f(t))
}

fn hosting() -> bool {
    session().is_some_and(|(l, _)| l == LobbyState::Host)
}

/// The other game's clock minus this one's (ms) for the host's clock: `Some(0)` on the host; on a guest the host's best
/// sample of the last minute; `None` before one.
pub fn peer_clock_offset() -> Option<i64> {
    if hosting() {
        return Some(0);
    }
    with_time_sync(|t| t.host.and_then(|h| t.peers.get(&h)).and_then(|b| b.best(mono_ms())).map(|b| b.0)).flatten()
}

/// The shared clock (the host's wall clock, ms) and whether the offset is known (else this game's own clock).
pub(crate) fn shared_clock_ms() -> (u64, bool) {
    let now = wall_ms();
    match peer_clock_offset() {
        Some(offset) => (now.saturating_add_signed(offset), true),
        None => (now, false),
    }
}

/// The clock of the player whose tag is `tag` against this game's (spec 2026-12-07b/04 item 3, the host's forwarded files):
/// (that game's clock minus this one's in ms, the sample's age in ms), from the best sample of the last minute; None
/// before one, or out of a session.
pub(crate) fn peer_clock_by_tag(tag: &str) -> Option<(i64, u64)> {
    let now = mono_ms();
    with_time_sync(|t| {
        t.peers.iter().find(|(id, _)| peer_tag(**id) == tag).and_then(|(_, b)| b.best_with_age(now)).map(|(offset, _, age)| (offset, age))
    })
    .flatten()
}

/// From flag_sync: another game's ping. Answered at once, whatever this game's switches say.
pub(crate) fn on_time_ping(from: u64, id: u32, who: &str) {
    let Some(nonce) = motion::clock::parse_ping(who) else { return };
    let host = hosting();
    let _ = with_time_sync(|t| t.heard.insert(from));
    crate::progress::report(KIND_TIME_PONG, id, motion::clock::pong_text(wall_ms(), nonce, host));
}

/// From flag_sync: a pong; used only for this game's own ping (its nonce and id).
pub(crate) fn on_time_pong(from: u64, id: u32, who: &str) {
    let Some((t2, nonce, host)) = motion::clock::parse_pong(who) else { return };
    let now = mono_ms();
    let _ = with_time_sync(|t| {
        t.heard.insert(from);
        if nonce != t.nonce {
            return;
        }
        let Some(&(_, t1, at)) = t.sent.iter().find(|s| s.0 == id) else { return };
        let rtt = now.saturating_sub(at);
        if rtt > motion::clock::PONG_MAX_MS {
            return;
        }
        t.peers.entry(from).or_default().add(now, motion::clock::offset_ms(t1, t2, rtt), rtt as u32);
        if host {
            t.host = Some(from);
        }
    });
}

/// Per frame (`net_watch`): a ping when due, the minute's clock line; outside a session everything starts again.
fn clock_tick(in_session: bool) {
    let now = mono_ms();
    let lines = with_time_sync(|t| {
        if !in_session {
            t.last_ping = None;
            t.heard.clear();
            t.tries.clear();
            t.members_read = None;
            t.silent = 0;
            t.sent.clear();
            t.peers.clear();
            t.host = None;
            t.last_line = None;
            return Vec::new();
        }
        // The quiet rate is per player: a build 21 player in the session (it logs every ping as an unknown kind) quiets
        // the pings even when another player answers them. The roster is read at most once a second, and only once a
        // ping could be due at the normal rate.
        let mut members = Vec::new();
        if t.last_ping.is_none_or(|l| now.saturating_sub(l) >= motion::clock::PING_EVERY_MS)
            && t.members_read.is_none_or(|r| now.saturating_sub(r) >= 1_000)
        {
            t.members_read = Some(now);
            members = other_members();
            t.silent = motion::clock::silent_tries(&members, &t.heard, &t.tries);
        }
        if !members.is_empty() && motion::clock::ping_due(now, t.last_ping, t.silent) {
            let wall = wall_ms();
            t.last_ping = Some(now);
            for m in members.iter().filter(|m| !t.heard.contains(m)) {
                let n = t.tries.entry(*m).or_insert(0);
                *n = n.saturating_add(1);
            }
            if t.sent.len() >= PINGS_KEPT {
                t.sent.remove(0);
            }
            t.sent.push((wall as u32, wall, now));
            crate::progress::report(KIND_TIME_PING, wall as u32, motion::clock::ping_text(t.nonce));
        }
        if t.last_line.is_some_and(|l| now.saturating_sub(l) < motion::clock::LINE_EVERY_MS) {
            return Vec::new();
        }
        let lines: Vec<String> = t
            .peers
            .iter()
            .filter_map(|(id, b)| {
                let (offset, rtt, n) = b.best(now)?;
                let host = if t.host == Some(*id) { ", the host" } else { "" };
                Some(format!(
                    "net: clock — the other game ({}{host}) reads {offset:+} ms from this one (round trip {rtt} ms, best of {n})",
                    peer_tag(*id)
                ))
            })
            .collect();
        if !lines.is_empty() {
            t.last_line = Some(now);
        }
        lines
    })
    .unwrap_or_default();
    for line in lines {
        log::info!("{line}");
    }
}

/// A frame whose own module ticks took more than this counts in the slow-frame line (B4).
const OURS_SLOW: Duration = Duration::from_millis(4);
/// This mod's own module ticks on the game thread since the last frame (µs; session_actions' timed ticks, summed by
/// [`game_step_took`]).
static OURS_MICROS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The slow-frame line's own part (pure, B4): frames where this mod's ticks took over [`OURS_SLOW`], how many of them
/// were slow frames, and the longest.
fn ours_note(over: u32, in_slow: u32, longest: Duration) -> String {
    format!("; ours over 4 ms in {over} frame(s) ({in_slow} of the slow ones), longest {:.1} ms", longest.as_secs_f32() * 1000.0)
}

/// One frame of this mod's own time (spec 2026-12-07c/11 decision 4): its module ticks, its timed hooks (OS queries left
/// out) and door_watch's OS queries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OursFrame {
    ticks: Duration,
    hooks_ns: u64,
    os_ns: u64,
    /// Spec 2026-12-08/10 (live switch `mirror_cheap_reads`): the OS queries are counted once. They were asked inside the
    /// module ticks or the timed hooks, whose times already hold them; build 24 added them a second time.
    os_once: bool,
}

impl OursFrame {
    fn total(&self) -> Duration {
        let os = if self.os_once { 0 } else { self.os_ns };
        self.ticks + Duration::from_nanos(self.hooks_ns.saturating_add(os))
    }
}

/// The slow-frame line's own part with `log_budgets` (pure, decision 4): build 23's "ours" timed the module ticks only,
/// so it was read as all of ours; now ours is ticks and hooks, and the longest frame's parts carry their own labels.
fn ours_note_split(over: u32, in_slow: u32, longest: OursFrame, hooks_timed: bool) -> String {
    let ms = |ns: u64| ns as f64 / 1_000_000.0;
    let total = longest.total().as_secs_f64() * 1000.0;
    let ticks = longest.ticks.as_secs_f64() * 1000.0;
    if hooks_timed && longest.os_once {
        format!(
            "; ours (module ticks and hooks) over 4 ms in {over} frame(s) ({in_slow} of the slow ones), longest {total:.1} ms: module ticks {ticks:.1} ms, hooks {:.1} ms, of which OS queries {:.1} ms",
            ms(longest.hooks_ns),
            ms(longest.os_ns)
        )
    } else if hooks_timed {
        format!(
            "; ours (module ticks and hooks) over 4 ms in {over} frame(s) ({in_slow} of the slow ones), longest {total:.1} ms: module ticks {ticks:.1} ms, hooks {:.1} ms, OS queries {:.1} ms",
            ms(longest.hooks_ns),
            ms(longest.os_ns)
        )
    } else {
        format!(
            "; ours over 4 ms in {over} frame(s) ({in_slow} of the slow ones), longest {total:.1} ms: module ticks {ticks:.1} ms (hooks not timed: hook_timing off)"
        )
    }
}

/// The last frame's hook time (OS queries left out) and OS query time (ns): written by [`hook_tick`] (0 when the hooks
/// are not timed), read by [`frame`] in the same game-thread tick.
static FRAME_HOOKS_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FRAME_OS_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// ---- docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 2 (`log_budgets`): stats on change ----------
//
// Build 23 wrote each player's stats line every 2 s whatever changed (1.17 MB of the host's 11.6 MB with the message
// counts and the side channel's line). With the switch the line is written when its shape changed (the rates' and gaps'
// bands, a stale last packet, Steam's link state) or [`STATS_EVERY`] after the last one; the steady probe pings' counts
// ride on it.

/// A player's stats line is written at least this often.
const STATS_EVERY: Duration = Duration::from_secs(30);

/// What a player's stats line must show at once when it changes (pure).
#[derive(Clone, Debug, PartialEq, Eq)]
struct StatsShape {
    in_rate: u8,
    out_rate: u8,
    in_gap: u8,
    out_gap: u8,
    /// The last packet in arrived within 1 s.
    in_fresh: bool,
    /// Steam's link: 0 unreachable, 1 no session, else (active, connecting, error, relay, anything queued).
    link: (u8, u8, u8, u8, u8, bool),
}

/// The band of a packet rate (per second; pure): 0 below 0.5, then 10, 25, 45 and 75 (30 and 60 a second differ).
fn rate_band(per_s: f32) -> u8 {
    [0.5f32, 10.0, 25.0, 45.0, 75.0].iter().filter(|t| per_s >= **t).count() as u8
}

/// The band of a longest gap (ms; pure): 50, 150, 500 and 2000.
fn gap_band(ms: f32) -> u8 {
    [50.0f32, 150.0, 500.0, 2000.0].iter().filter(|t| ms >= **t).count() as u8
}

/// Steam's link as the shape keeps it (pure).
fn link_shape(sess: Option<Option<P2PSessionState>>) -> (u8, u8, u8, u8, u8, bool) {
    match sess {
        None => (0, 0, 0, 0, 0, false),
        Some(None) => (1, 0, 0, 0, 0, false),
        Some(Some(st)) => (2, st.active, st.connecting, st.error, st.relay, st.bytes_queued != 0 || st.packets_queued != 0),
    }
}

/// Whether a player's stats line is due (pure): the first, a changed shape, or [`STATS_EVERY`] since the last.
fn stats_due(last: Option<&(StatsShape, Instant)>, shape: &StatsShape, now: Instant) -> bool {
    match last {
        None => true,
        Some((was, at)) => was != shape || now.saturating_duration_since(*at) >= STATS_EVERY,
    }
}

/// The last stats line written per player (its shape and when).
static STATS_SHOWN: Mutex<Option<HashMap<u64, (StatsShape, Instant)>>> = Mutex::new(None);

/// The probe pings' counts for the stats line (pure): empty when none.
fn heartbeat_text(sent: u32, refused: u32, syn: u32) -> String {
    if sent == 0 && refused == 0 && syn == 0 {
        return String::new();
    }
    format!(" | probe pings since the last line: {sent} sent, {refused} refused, {syn} SYN suppressed")
}

/// Network-thread activity (B6): the last game packet read or sent (monotonic ms) and the gaps between them, kept as
/// the longest per second ([`GapBuckets`]).
struct Activity {
    last: Option<u64>,
    gaps: GapBuckets,
}

static ACTIVITY: Mutex<Activity> = Mutex::new(Activity { last: None, gaps: GapBuckets::new() });

/// A game packet was read or sent (try_lock, never a line).
fn network_activity() {
    let now = mono_ms();
    if let Ok(mut a) = ACTIVITY.try_lock()
        && let Some(last) = a.last.replace(now)
    {
        a.gaps.note(now, now.saturating_sub(last));
    }
}

/// The network thread's tick (B6, static analysis of 2.7.2.0, docs/PORT-2.7.2.0.md item 73): the `NWMTSocketManager`
/// thread's tick `0x14263F180` sends the game thread's queued packets, then calls `0x14263C900` (the manager's vtable
/// `0x14327C238` slot +0x80, its only reference in the image; whole-image scan: no jump, call, rva or absolute value lands
/// in its first 15 bytes), which sleeps `[mgr+0x6C]` ms and then drains every socket's receive. Its entry runs once per
/// tick: the gap between two entries is the tick's whole period. mov [rsp+8],rbx; mov [rsp+10h],rbp; mov [rsp+18h],rsi:
/// the 15 bytes the hook moves, no relative operand. Log only (`net_watch`): one clock read and a try_lock.
const NET_TICK_ENTRY_OFFSET: usize = 0x1_4263_c900 - 0x1_4000_0000;
const NET_TICK_ENTRY_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18];

/// Seconds of gap history (B6): the longest gap that ended in each second, a ring.
const GAP_SECONDS: usize = 16;

/// The longest gap that ended in each of the last [`GAP_SECONDS`] seconds of the monotonic clock (pure).
#[derive(Clone, Copy)]
struct GapBuckets {
    /// (second, longest gap in ms that ended in it); `u64::MAX` = empty.
    secs: [(u64, u32); GAP_SECONDS],
}

impl GapBuckets {
    const fn new() -> Self {
        Self { secs: [(u64::MAX, 0); GAP_SECONDS] }
    }

    /// A gap of `gap` ms ended at `end_ms`.
    fn note(&mut self, end_ms: u64, gap: u64) {
        let sec = end_ms / 1000;
        let slot = &mut self.secs[(sec % GAP_SECONDS as u64) as usize];
        if slot.0 != sec {
            *slot = (sec, 0);
        }
        slot.1 = slot.1.max(gap.min(u64::from(u32::MAX)) as u32);
    }

    /// The longest gap that ended from `from_ms` to `to_ms` (whole seconds: a gap that ended in the second of `from_ms`
    /// counts), 0 when none is kept.
    fn longest(&self, from_ms: u64, to_ms: u64) -> u32 {
        let (from, to) = (from_ms / 1000, to_ms / 1000);
        self.secs.iter().filter(|(s, _)| *s != u64::MAX && *s >= from && *s <= to).map(|(_, g)| *g).max().unwrap_or(0)
    }
}

/// The gap still open at `to_ms` since the last activity `last` (pure): 0 when there was none, or only after `to_ms`.
fn open_gap(last: Option<u64>, to_ms: u64) -> u32 {
    last.filter(|l| *l <= to_ms).map_or(0, |l| to_ms.saturating_sub(l).min(u64::from(u32::MAX)) as u32)
}

/// The network thread's ticks (B6): the last entry per manager (`rcx`; a second manager's ticks never shorten the
/// first one's gaps), and their gaps.
struct Ticks {
    last: [(usize, u64); 4],
    gaps: GapBuckets,
    hooked: bool,
}

impl Ticks {
    /// A tick of manager `mgr` at `now_ms`: its gap since that manager's last tick is noted.
    fn note(&mut self, mgr: usize, now_ms: u64) {
        if mgr == 0 {
            return;
        }
        if let Some(slot) = self.last.iter_mut().find(|s| s.0 == mgr) {
            self.gaps.note(now_ms, now_ms.saturating_sub(slot.1));
            slot.1 = now_ms;
            return;
        }
        // A manager not seen before takes the slot ticked longest ago.
        if let Some(slot) = self.last.iter_mut().min_by_key(|s| s.1) {
            *slot = (mgr, now_ms);
        }
    }

    /// The latest tick of any manager.
    fn latest(&self) -> Option<u64> {
        self.last.iter().filter(|s| s.0 != 0).map(|s| s.1).max()
    }

    fn forget(&mut self) {
        self.last = [(0, 0); 4];
    }
}

static TICKS: Mutex<Ticks> = Mutex::new(Ticks { last: [(0, 0); 4], gaps: GapBuckets::new(), hooked: false });

/// On entry to the network thread's sleep (the network thread; `net_watch`): one tick.
fn network_tick(mgr: usize) {
    let now = mono_ms();
    if let Ok(mut t) = TICKS.try_lock() {
        t.note(mgr, now);
    }
}

fn install_net_tick(base: usize) {
    let site = base + NET_TICK_ENTRY_OFFSET;
    if !code_reads(site, &NET_TICK_ENTRY_PROLOGUE) {
        log::warn!("net_watch: the network thread's tick at {site:#x} does not read as expected; its gaps are not measured");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the 15 moved bytes; the callback reads rcx
    // as a number and the clock, and keeps them in this module's own state.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "net_watch: NET_TICK_ENTRY_OFFSET",
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    if crate::solo_rules::live_net_watch() {
                        // ilhook's saved registers of this call (inside the install's unsafe).
                        network_tick((*regs).rcx as usize);
                    }
                }));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            if let Ok(mut t) = TICKS.lock() {
                t.hooked = true;
            }
            log::info!("net_watch: the network thread's tick hooked at {site:#x} (its gaps around world resets)");
        }
        Err(e) => log::warn!("net_watch: the network thread's tick hook failed: {e:?}"),
    }
}

/// `net_watch` was switched off: the clocks of the gaps start again when it is on (a gap across the off time is not
/// the game's), and this mod's tick time of the off frames is dropped.
static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn watch_off() {
    if !WATCHING.load(Ordering::Relaxed) {
        return;
    }
    OURS_MICROS.store(0, Ordering::Relaxed);
    // try_lock on the game thread: a lock the network thread holds this instant is cleared on the next frame.
    let (Ok(mut a), Ok(mut t)) = (ACTIVITY.try_lock(), TICKS.try_lock()) else { return };
    a.last = None;
    t.forget();
    WATCHING.store(false, Ordering::Relaxed);
}

/// A world reset (B6): its reason, when (monotonic ms), the most packets Steam held queued so far, the last sample time.
struct ResetWatch {
    why: String,
    at: u64,
    queued: i32,
    sampled: Option<u64>,
}

static RESETS: Mutex<Vec<ResetWatch>> = Mutex::new(Vec::new());
const RESET_AROUND_MS: u64 = 5_000;
const RESET_LINES_MAX: u32 = 60;
static RESET_LINES: AtomicU32 = AtomicU32::new(0);

/// Per frame (`net_watch`, in a session): Steam's queue once a second for each reset being watched, and its line 5 s
/// after it.
fn reset_tick() {
    let now = mono_ms();
    let Ok(mut resets) = RESETS.try_lock() else { return };
    if resets.is_empty() {
        return;
    }
    let peers: Vec<u64> = PEERS.try_lock().ok().and_then(|g| g.as_ref().map(|m| m.keys().copied().collect())).unwrap_or_default();
    for r in resets.iter_mut() {
        if r.sampled.is_none_or(|s| now.saturating_sub(s) >= 1000) {
            r.sampled = Some(now);
            for id in &peers {
                if let Some(st) = p2p_raw(*id) {
                    r.queued = r.queued.max(st.packets_queued);
                }
            }
        }
    }
    let (due, keep): (Vec<ResetWatch>, Vec<ResetWatch>) =
        std::mem::take(&mut *resets).into_iter().partition(|r| now.saturating_sub(r.at) >= RESET_AROUND_MS);
    *resets = keep;
    drop(resets);
    for r in due {
        // From 5 s before the reset to now (5 s after it, within a frame): the gaps that ended in it, and the one still
        // open now.
        let from = r.at.saturating_sub(RESET_AROUND_MS);
        let packets = ACTIVITY.try_lock().ok().map(|a| a.gaps.longest(from, now).max(open_gap(a.last, now)));
        let ticks = TICKS
            .try_lock()
            .ok()
            .filter(|t| t.hooked)
            .map(|t| t.gaps.longest(from, now).max(open_gap(t.latest(), now)));
        if crate::door_watch::take_line(&RESET_LINES, RESET_LINES_MAX, "net: around world resets") {
            let ms = |g: Option<u32>| g.map_or("?".to_string(), |g| g.to_string());
            log::info!(
                "net: around world reset {}: longest network tick gap {} ms, longest packet gap {} ms, queued sends {}",
                r.why,
                ms(ticks),
                ms(packets),
                r.queued
            );
        }
    }
}

fn with_peer(id: u64, f: impl FnOnce(&mut Peer)) {
    if id == 0 {
        return;
    }
    if let Ok(mut g) = PEERS.try_lock() {
        f(g.get_or_insert_with(HashMap::new).entry(id).or_default());
    }
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    install_pool_close(base);
    install_net_tick(base);
    let site = base + RECV_OFFSET;
    if !code_reads(site, &RECV_PROLOGUE) {
        log::warn!("net_watch: the packet receive at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
    // callback only reads two registers and the sender field, and counts.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "net_watch: RECV_OFFSET",
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    // ilhook's saved registers of this call (inside the install's unsafe).
                    let (conn, len) = ((*regs).rcx as usize, (*regs).r8 as u32);
                    if !crate::solo_rules::live_net_watch() {
                        return;
                    }
                    network_activity();
                    let from = peek::<u64>(conn + RECV_SENDER);
                    let mut gap = None;
                    with_peer(from, |p| gap = p.inbound.note(len));
                    if let Some(g) = gap
                        && g >= GAP_NOTE
                    {
                        log::info!("net: no game packets from {} for {:.2} s (now one of {len} bytes)", peer_tag(from), g.as_secs_f32());
                    }
                }));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("net_watch: game packet receive hooked at {site:#x}");
        }
        Err(e) => log::warn!("net_watch: receive hook failed: {e:?}"),
    }
}

/// The receive deposit's close for an empty pool (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md, live switch
/// `recv_pool_watch`, log only). Static, 2.7.2.0 (read-only): the deposit `0x142042DF0` keeps its connection in rdi
/// from its entry to its end (callee-saved, written once) and closes it with the reason 0x8000000800000000 (that
/// reason's one producer in .text, at `0x142043190`; build 20: the guest's member list dropped the host with it) when
/// the connection has no pool (`[conn+0x90]`) or the pool's free list (`[pool+0x20]`, the fixed-chunk allocator
/// `0x1420436A0`) gives no chunk, also for a later chunk of a large message after the earlier ones went back. Three jumps
/// reach the site; none lands inside the moved instructions. The pool's chunk size is at +0x10 and its chunk count at
/// +0x14 (its set-up `0x1420436C0`).
const POOL_CLOSE_OFFSET: usize = 0x1_4204_3183 - 0x1_4000_0000;
/// mov byte [rdi+9Ch],1; mov rax,[rdi]; mov r8b,1; mov rdx,8000000800000000h: the 23 bytes the hook moves, no relative
/// operand.
const POOL_CLOSE_PROLOGUE: [u8; 23] = [
    0xC6, 0x87, 0x9C, 0x00, 0x00, 0x00, 0x01, 0x48, 0x8B, 0x07, 0x41, 0xB0, 0x01, 0x48, 0xBA, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00,
    0x80,
];
const POOL_LINES_MAX: u32 = 8;
static POOL_LINES: AtomicU32 = AtomicU32::new(0);

/// The close hook, when `recv_pool_watch` is on at start (each call reads it again).
fn install_pool_close(base: usize) {
    if !crate::solo_rules::live_recv_pool_watch() {
        log::info!("net_watch: the receive pool close is not hooked (recv_pool_watch is off)");
        return;
    }
    let site = base + POOL_CLOSE_OFFSET;
    if !code_reads(site, &POOL_CLOSE_PROLOGUE) {
        log::warn!("net_watch: the receive pool close at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: byte-checked instructions with no relative operand, none of them a jump target; the callback reads rdi
    // and the fields the deposit itself read, and logs (registers untouched).
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "net_watch: POOL_CLOSE_OFFSET",
            site,
            |regs: *mut Registers| {
                let _ = catch_unwind(AssertUnwindSafe(|| on_pool_close((*regs).rdi as usize)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("net_watch: the receive pool close hooked at {site:#x}");
        }
        Err(e) => log::warn!("net_watch: receive pool close hook failed: {e:?}"),
    }
}

/// The network library is closing `conn` for an empty receive pool (any thread: only cached views of the game).
fn on_pool_close(conn: usize) {
    if !crate::solo_rules::live_recv_pool_watch() || !crate::door_watch::cap_open(&POOL_LINES, POOL_LINES_MAX) || conn < 0x10000 {
        return;
    }
    let pool = peek::<usize>(conn + 0x90);
    // The deposit read the pool pointer and, with a pool, its free list: the same object's fields.
    let fields = (pool >= 0x10000).then(|| (peek::<usize>(pool + 0x20) != 0, peek::<u32>(pool + 0x10), peek::<u32>(pool + 0x14)));
    if crate::door_watch::take_line(&POOL_LINES, POOL_LINES_MAX, "net: receive pool closes") {
        log::info!(
            "{}",
            pool_close_text(conn, fields, crate::cutscene_watch::lobby_text(), &crate::cutscene_watch::state_text_cached())
        );
    }
}

/// The close line (pure): the pool, its free list, its chunks, the lobby and the cutscene as the last frame read them.
fn pool_close_text(conn: usize, pool: Option<(bool, u32, u32)>, lobby: &str, cutscene: &str) -> String {
    let pool = match pool {
        None => "pool null".to_string(),
        Some((free, size, count)) => {
            format!("pool set, free list {}, {count} chunks of {size} B", if free { "not empty" } else { "empty" })
        }
    };
    format!(
        "net: the network library closed a connection ({conn:#x}) for an empty receive pool ({pool}; lobby {lobby}, cutscene {cutscene}) — the member-left line that follows names the player"
    )
}

/// From session_probe's hook on the game's send wrapper: a packet to `to`.
pub fn on_send(to: u64, len: u32) {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    network_activity();
    let mut gap = None;
    with_peer(to, |p| gap = p.outbound.note(len));
    if let Some(g) = gap
        && g >= GAP_NOTE
    {
        log::info!("net: sent nothing to {} for {:.2} s (now {len} bytes)", peer_tag(to), g.as_secs_f32());
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct P2PSessionState {
    active: u8,
    connecting: u8,
    error: u8,
    relay: u8,
    bytes_queued: i32,
    packets_queued: i32,
    _remote_ip: u32,
    _remote_port: u16,
}

/// Steam's view of the game's P2P link to `peer` (flat API `SteamAPI_ISteamNetworking_GetP2PSessionState`).
fn p2p_state(peer: u64) -> Option<String> {
    p2p_session(peer).map(p2p_text)
}

/// Steam's link state as the stats line writes it.
fn p2p_text(sess: Option<P2PSessionState>) -> String {
    match sess {
        None => "no P2P session".to_string(),
        Some(st) => format!(
            "p2p active {} connecting {} error {} relay {} queued {} B / {} packets",
            st.active, st.connecting, st.error, st.relay, st.bytes_queued, st.packets_queued
        ),
    }
}

/// Steam's state of the link to `peer`, when it has one.
fn p2p_raw(peer: u64) -> Option<P2PSessionState> {
    p2p_session(peer).flatten()
}

/// `None`: the Steam API is not reachable; `Some(None)`: no P2P session with `peer`.
fn p2p_session(peer: u64) -> Option<Option<P2PSessionState>> {
    type Accessor = unsafe extern "C" fn() -> *mut std::ffi::c_void;
    type GetState = unsafe extern "C" fn(*mut std::ffi::c_void, u64, *mut P2PSessionState) -> bool;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::core::s;
    // SAFETY: plain Win32 lookups in the already-loaded steam_api64.dll; the exports have these flat-API
    // signatures (Steamworks SDK); the state struct is ours and written by Steam.
    unsafe {
        let module = GetModuleHandleA(s!("steam_api64.dll")).ok()?;
        let accessor = GetProcAddress(module, s!("SteamAPI_SteamNetworking_v006"))?;
        let get = GetProcAddress(module, s!("SteamAPI_ISteamNetworking_GetP2PSessionState"))?;
        type Proc = unsafe extern "system" fn() -> isize;
        let iface = std::mem::transmute::<Proc, Accessor>(accessor)();
        if iface.is_null() {
            return None;
        }
        let mut st = P2PSessionState::default();
        if !std::mem::transmute::<Proc, GetState>(get)(iface, peer, &mut st) {
            return Some(None);
        }
        Some(Some(st))
    }
}

fn session() -> Option<(LobbyState, u32)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (crate::session::read(s).lobby_state, peek::<u32>(s as *const CSSessionManager as usize + 0x10))
    })
}

/// Each known player's last packet times and Steam's P2P state, right now (any thread).
pub fn log_links_now(why: &str) {
    let links: Vec<(u64, Option<Instant>, Option<Instant>)> = PEERS
        .try_lock()
        .ok()
        .and_then(|g| g.as_ref().map(|m| m.iter().map(|(id, p)| (*id, p.inbound.last, p.outbound.last)).collect()))
        .unwrap_or_default();
    let ago = |t: Option<Instant>| t.map_or("never".to_string(), |t| format!("{:.2} s ago", t.elapsed().as_secs_f32()));
    for (id, last_in, last_out) in links {
        log::info!(
            "net: {why} — {}: last packet in {}, out {} | {}",
            peer_tag(id),
            ago(last_in),
            ago(last_out),
            p2p_state(id).unwrap_or_else(|| "p2p state unavailable".to_string())
        );
    }
}

/// Spec 2026-12-07c/01 (drop probes): how long ago the last game packet from `peer` was read, or None (never, or the
/// table is busy: `try_lock`, any thread).
pub(crate) fn last_in_age(peer: u64) -> Option<Duration> {
    PEERS.try_lock().ok()?.as_ref()?.get(&peer)?.inbound.last.map(|t| t.elapsed())
}

/// The Steam exports [`link_brief`] calls, resolved once a process (0: not yet; steam_api64 not loaded then).
static P2P_ACCESSOR: AtomicUsize = AtomicUsize::new(0);
static P2P_GET_STATE: AtomicUsize = AtomicUsize::new(0);

/// Spec 2026-12-08 02 (member-state probes, PORT item 144): the last packet in and out for `peer` and Steam's P2P
/// active/error flags, in one short text. The two Steam exports are looked up once (no OS call per line); the table is
/// read with `try_lock` (any thread).
pub(crate) fn link_brief(peer: u64) -> String {
    type Accessor = unsafe extern "C" fn() -> *mut std::ffi::c_void;
    type GetState = unsafe extern "C" fn(*mut std::ffi::c_void, u64, *mut P2PSessionState) -> bool;
    let ages = PEERS.try_lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(&peer).map(|p| (p.inbound.last, p.outbound.last))));
    let ago = |t: Option<Instant>| t.map_or("never".to_string(), |t| format!("{} ms", t.elapsed().as_millis()));
    let packets = match ages {
        Some((i, o)) => format!("last packet in {} out {}", ago(i), ago(o)),
        None => "last packets unknown".to_string(),
    };
    if P2P_GET_STATE.load(Ordering::Relaxed) == 0 {
        use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        use windows::core::s;
        // SAFETY: plain Win32 lookups in the already-loaded steam_api64.dll (once, until found).
        unsafe {
            if let Ok(module) = GetModuleHandleA(s!("steam_api64.dll"))
                && let (Some(a), Some(g)) =
                    (GetProcAddress(module, s!("SteamAPI_SteamNetworking_v006")), GetProcAddress(module, s!("SteamAPI_ISteamNetworking_GetP2PSessionState")))
            {
                P2P_ACCESSOR.store(a as usize, Ordering::Relaxed);
                P2P_GET_STATE.store(g as usize, Ordering::Relaxed);
            }
        }
    }
    let (a, g) = (P2P_ACCESSOR.load(Ordering::Relaxed), P2P_GET_STATE.load(Ordering::Relaxed));
    if a == 0 || g == 0 {
        return format!("{packets}, p2p unknown");
    }
    // SAFETY: the flat-API exports found above (Steamworks SDK signatures); the state struct is ours.
    let state = unsafe {
        let iface = std::mem::transmute::<usize, Accessor>(a)();
        let mut st = P2PSessionState::default();
        if iface.is_null() {
            None
        } else if std::mem::transmute::<usize, GetState>(g)(iface, peer, &mut st) {
            Some(Some(st))
        } else {
            Some(None)
        }
    };
    match state {
        None => format!("{packets}, p2p unknown"),
        Some(None) => format!("{packets}, no P2P session"),
        Some(Some(st)) => format!("{packets}, p2p active {} error {}", st.active, st.error),
    }
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(quick_net_tick));
    let _ = catch_unwind(AssertUnwindSafe(|| crate::send_budget::tick(last_reset_age())));
    let _ = catch_unwind(AssertUnwindSafe(hook_tick));
    let _ = catch_unwind(AssertUnwindSafe(frame));
    let _ = catch_unwind(AssertUnwindSafe(unread_guard_tick));
    let _ = catch_unwind(AssertUnwindSafe(kill_watch_tick));
}

/// The game's network thread period (docs/PORT-2.7.2.0.md items 73 and 90). Static analysis of 2.7.2.0: the
/// `NWMTSocketManager` thread (`DLNW3D::MTInternalThreadSteamSocketManager`, vtable `0x14327C238`) runs `while
/// (on) tick()`, `0x14263F180`: the game thread's queued sends, then `0x14263C900`: `Sleep([mgr+0x6C] * 1000 us)`
/// (`imul ecx,[rcx+6Ch],3E8h` at `0x14263C917`, re-read every tick), then every socket's receive drain
/// (`0x142644B70`, ReadP2PPacket) and the reliable layer. `[mgr+0x6C]` = 33 (`0x140CAD682`, copied in by Init):
/// both directions at ~30 Hz, so the per-frame player syncs travel and are read two at a time, and the two
/// games' slightly different periods (33.54 / 33.80 ms measured) give a ~4.3 s beat of 67 ms holes (the
/// partner's stutter on the 2026-12-02 two-PC run). Timeouts and keepalives use absolute deadlines.
///
/// The chain ([`net_manager`]), the session's own network singleton only: the container the drivers use,
/// `[CSSessionManager + 0x48 + 0x18]` (ManagerImplSteam) -> `+0x708` SocketManagerHolder -> `+0x10` the wrapper
/// (vtable checked) -> `+8` the thread's manager (vtable checked). The bring-up state `[sub+0x10]` is not part
/// of it: only the game's own bring-up `0x140CAD600` sets it to 1, and this mod calls the establish handler
/// itself, so a walk that asked for it never reached the manager (until 2026-12-04 the period never changed).
///
/// The settled rule ([`unsettled`], [`wanted_period`]; its one exception is a world reset, below): the period is
/// [`NET_TICK_MS`] only while the session is settled (lobby Host or Client, protocol 6, two or more players, this game
/// not loading, no instant join running, no other player loading ([`KIND_LOADING`]), every other player's character in
/// this game) and has been for [`NET_SETTLE`], counted again from every world reset this mod runs; it is 33 again on the
/// frame that stops being true. A join, this game's own loads (from the moment it leaves the in-world step) and another player's
/// loads keep the game's 33 ms. A host has no join stage of its own, and a guest's blocks may be
/// waited for as long as the settle time itself, so on a host a guest's join counts as running from the
/// roster's growth to the world reset the host runs for it ([`joins_open`]; given up after
/// [`NET_JOIN_WAIT`], for a guest that loads as usual). When the session ends while the period is 8, a
/// manager inside the game image (it outlives the session) gets 33 back; one outside the image belongs to
/// its session and is never touched after it ([`put_back`], [`put_back_case`]). Only the values 33 and 8 are
/// ever replaced, and never by 0 (the sleep is skipped then and the thread spins). Live switch
/// `quick_net_tick`; off puts 33 back.
///
/// A world reset runs on the short tick whatever the settle clock says ([`reset_fast`], docs/plans/2026-12-28/01, PORT
/// item 186, live switch `reset_fast_tick`): from just before the reset ([`note_world_reset`]) until 3 s after it. It
/// sends about 330 messages at once, and only a tick of the network thread frees what the game counts against a
/// partner; the reset a guest's join runs always fell into the 10 s this rule holds 33 ms.
///
/// Lines: the `now sleeps` lines (two per load of either player) and the session's own lines (reachable or
/// not, the put-back, the 60 s note, a foreign period) each have a budget of [`NET_TICK_LOG_MAX`] lines per
/// [`NET_LOG_WINDOW`] ([`Lines`]). The budgets fill again, so a long evening of loads never silences the
/// lines of a later session, and a period the game keeps writing back cannot flood the log.
const NET_TICK_MS: u32 = 8;
const NET_TICK_VANILLA: u32 = 33;
const NET_SLEEP_CODE: usize = 0x1_4263_c917 - 0x1_4000_0000;
const NET_SLEEP_BYTES: [u8; 7] = [0x69, 0x49, 0x6C, 0xE8, 0x03, 0x00, 0x00];
const NET_THREAD_VTABLE: usize = 0x1_4327_c238 - 0x1_4000_0000;
/// The wrapper's vtable (session_probe.rs holds the same address as `WRAPPER_VTABLE_OFFSET`).
const NET_WRAPPER_VTABLE: usize = 0x1_4327_bf80 - 0x1_4000_0000;
/// The CSSessionManager pointer. Its network sub-object ("sub") starts at +0x48.
const NET_SESSION_MAN: usize = 0x1_43d8_1560 - 0x1_4000_0000;
const NET_SESSION_SUB: usize = 0x48;
const NET_SETTLE: Duration = Duration::from_secs(10);
const NET_WAIT_NOTE: Duration = Duration::from_secs(60);
/// The longest a host waits for the world reset of a guest's join before its settle clock may start anyway:
/// the guest's block wait and a margin (a guest that loads as usual sends no reset).
const NET_JOIN_WAIT: Duration = crate::instant_join::BLOCKS_MAX.saturating_add(Duration::from_secs(5));
/// The lines of one kind (see [`Lines`]) logged per [`NET_LOG_WINDOW`].
const NET_TICK_LOG_MAX: u32 = 40;
const NET_LOG_WINDOW: Duration = Duration::from_secs(600);
/// 0 unchecked, 1 the sleep reads as charted, 2 not.
static NET_TICK_CODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// A world reset ran on this game (instant_join::rest): the settle clock starts again.
static NET_RESET_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From instant_join::rest. Sets NET_RESET_SEEN; with `net_watch` on, B6 watches the 5 s after it (`why` names it).
pub(crate) fn world_reset_seen(why: &str) {
    NET_RESET_SEEN.store(true, Ordering::Relaxed);
    if crate::solo_rules::live_net_watch()
        && let Ok(mut resets) = RESETS.try_lock()
        && resets.len() < 8
    {
        resets.push(ResetWatch { why: why.to_string(), at: mono_ms(), queued: 0, sampled: None });
    }
}

/// `Progress` kind: "this game's load has started" (`id` = its `world_load::seq`, `who` empty), sent by join_speed's
/// step hook when the step machine leaves the in-world step. 2026-12-05 spec 05 item 2: in build 19 the host kept
/// 8 ms through the guest's 4.5 s death reload, because the guest's phantom stayed Active in the host's player set
/// the whole time. The load ends with that game's "finished loading" word (show_players' `KIND_LOADED`), or with its
/// session goodbye. That game sends this word only while its live switch `show_players` is on, because only then is
/// the "finished" word sent (join_speed's `load_word_due`); with it off, its loads do not hold this game's period
/// (as in build 19), and the 30 s expiry stays the fallback for a lost word. An older
/// build sends neither this nor reads it (it logs `unknown progress kind 32` once per load of this game).
pub const KIND_LOADING: u8 = 32;
/// Another player's load word older than this counts as done (a lost "finished" word never holds 33 ms for good).
const NET_PARTNER_LOAD_MAX: Duration = Duration::from_secs(30);
const NET_PARTNER_LOAD_LOGS_MAX: u32 = 20;
static NET_PARTNER_LOAD_LOGS: AtomicU32 = AtomicU32::new(0);
/// The other players whose load started and has not ended, by Steam id, with when the word arrived (game thread:
/// progress delivery and [`quick_net_tick`]).
static PARTNER_LOADS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);
/// The same words for spec 03's load pause (docs/plans/2026-12-07/03-fast-enemy-sync.md, review 2026-12-07): kept
/// until that player's "finished loading" word or goodbye, never dropped by the 30 s expiry above (a load longer than
/// 30 s must not get 60 enemy position messages a second); spec 03 applies its own, much longer safety expiry and
/// forgets them at its session end ([`forget_held_loads`]).
static HELD_LOADS: Mutex<Option<HashMap<u64, Instant>>> = Mutex::new(None);

/// Game thread (flag_sync's progress dispatch): another player's load started.
pub(crate) fn partner_loading(from: u64) {
    let now = Instant::now();
    if let Ok(mut g) = PARTNER_LOADS.lock() {
        g.get_or_insert_with(HashMap::new).insert(from, now);
    }
    if let Ok(mut g) = HELD_LOADS.lock() {
        g.get_or_insert_with(HashMap::new).insert(from, now);
    }
}

/// Game thread (flag_sync's progress dispatch): another player's load ended (its "finished loading" word). Also
/// called by session_flow for that player's session goodbye: a player who leaves mid-load (quit to the title screen)
/// never sends the "finished" word (review 2026-12-05).
pub(crate) fn partner_loaded(from: u64) {
    if let Ok(mut g) = PARTNER_LOADS.lock()
        && let Some(loads) = g.as_mut()
    {
        loads.remove(&from);
    }
    if let Ok(mut g) = HELD_LOADS.lock()
        && let Some(loads) = g.as_mut()
    {
        loads.remove(&from);
    }
}

/// Whether another player's load runs at `now`: the words older than [`NET_PARTNER_LOAD_MAX`] are dropped first
/// (counted as done). Returns (a load runs, the senders dropped now).
fn partner_loads_due(loads: &mut HashMap<u64, Instant>, now: Instant) -> (bool, Vec<u64>) {
    let mut dropped = Vec::new();
    loads.retain(|from, since| {
        let keep = now.saturating_duration_since(*since) < NET_PARTNER_LOAD_MAX;
        if !keep {
            dropped.push(*from);
        }
        keep
    });
    (!loads.is_empty(), dropped)
}

/// How many of the expired senders `dropped` look like a lost "finished" word: those still in this game's session
/// roster `members`. One no longer there left the session mid-load (no goodbye seen): no line for it.
fn lost_load_words(dropped: &[u64], members: &[u64]) -> usize {
    dropped.iter().filter(|from| members.contains(from)).count()
}

/// The Steam ids of the other players in this game's session roster (read when a load word expires, by the clock
/// ping and the unread guard, and at most once a second by `combat_caps`; game thread).
pub(crate) fn other_members() -> Vec<u64> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        s.players.iter().filter(|p| !p.is_local_player).map(|p| p.base.steam_id).collect::<Vec<u64>>()
    })
    .unwrap_or_default()
}

/// The held load words (pure): (Steam id, age in ms at `now`), lowest Steam id first.
fn held_ages(loads: &HashMap<u64, Instant>, now: Instant) -> Vec<(u64, u64)> {
    let mut ages: Vec<(u64, u64)> = loads
        .iter()
        .map(|(id, since)| (*id, u64::try_from(now.saturating_duration_since(*since).as_millis()).unwrap_or(u64::MAX)))
        .collect();
    ages.sort_unstable();
    ages
}

/// Every other player's load word that has not ended (its "finished" word or goodbye), with its age in ms (game
/// thread; spec 03's load pause, which decides itself how old is too old). None while the map is busy.
pub(crate) fn held_loads() -> Option<Vec<(u64, u64)>> {
    let g = HELD_LOADS.try_lock().ok()?;
    Some(g.as_ref().map(|l| held_ages(l, Instant::now())).unwrap_or_default())
}

/// Spec 03's session end: the held words are forgotten.
pub(crate) fn forget_held_loads() {
    if let Ok(mut g) = HELD_LOADS.lock()
        && let Some(loads) = g.as_mut()
    {
        loads.clear();
    }
}

/// [`partner_loads_due`] on the live map, with its capped line; out of a session the map is emptied.
fn partner_loading_now(in_session: bool, now: Instant) -> bool {
    let Ok(mut g) = PARTNER_LOADS.lock() else { return false };
    let Some(loads) = g.as_mut() else { return false };
    if !in_session {
        loads.clear();
        return false;
    }
    let (running, dropped) = partner_loads_due(loads, now);
    if !dropped.is_empty() {
        for _ in 0..lost_load_words(&dropped, &other_members()) {
            if crate::door_watch::take_line(&NET_PARTNER_LOAD_LOGS, NET_PARTNER_LOAD_LOGS_MAX, "net: expired load words") {
                log::info!("net: another player's load word is {} s old; counted as done", NET_PARTNER_LOAD_MAX.as_secs());
            }
        }
    }
    running
}

/// A link of the chain from the session manager to its network thread's manager.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Link {
    SessionManager,
    Container,
    Holder,
    Wrapper,
    WrapperVtable,
    ThreadManager,
    ThreadManagerVtable,
}

impl Link {
    fn text(self) -> &'static str {
        match self {
            Link::SessionManager => "session manager",
            Link::Container => "container",
            Link::Holder => "holder",
            Link::Wrapper => "wrapper",
            Link::WrapperVtable => "wrapper vtable",
            Link::ThreadManager => "thread manager",
            Link::ThreadManagerVtable => "thread manager vtable",
        }
    }
}

/// Whether a value read from the chain can be an object's address (not small, 8-byte aligned).
fn usable(p: usize) -> bool {
    p >= 0x10000 && p.is_multiple_of(8)
}

/// The session's network thread manager, or the first link that is missing.
fn net_manager(read: &dyn Fn(usize) -> usize, base: usize) -> Result<usize, Link> {
    let man = read(base + NET_SESSION_MAN);
    if !usable(man) {
        return Err(Link::SessionManager);
    }
    // [CSSessionManager+0x60]: the container the drivers use.
    let container = read(man + NET_SESSION_SUB + 0x18);
    if !usable(container) {
        return Err(Link::Container);
    }
    let holder = read(container + 0x708);
    if !usable(holder) {
        return Err(Link::Holder);
    }
    let wrapper = read(holder + 0x10);
    if !usable(wrapper) {
        return Err(Link::Wrapper);
    }
    if read(wrapper) != base + NET_WRAPPER_VTABLE {
        return Err(Link::WrapperVtable);
    }
    let mgr = read(wrapper + 8);
    if !usable(mgr) {
        return Err(Link::ThreadManager);
    }
    if read(mgr) != base + NET_THREAD_VTABLE {
        return Err(Link::ThreadManagerVtable);
    }
    Ok(mgr)
}

/// None when the session is settled, else why not (the first reason that holds).
fn unsettled(
    in_session: bool,
    protocol: u32,
    players: usize,
    loading: bool,
    joining: bool,
    partner_loading: bool,
    others_here: usize,
) -> Option<&'static str> {
    if !in_session {
        Some("this game is not in a session")
    } else if protocol != 6 {
        Some("a join or a reload is running")
    } else if players < 2 {
        Some("no other player is in the session")
    } else if loading {
        Some("this game is loading")
    } else if joining {
        Some("an instant join is running")
    } else if partner_loading {
        Some("another player is loading")
    } else if others_here.saturating_add(1) < players {
        Some("another player's character is not in this game")
    } else {
        None
    }
}

/// The period wanted now: 8 ms only with the switch on, and the session settled for [`NET_SETTLE`] or a world reset
/// running ([`reset_fast`]).
fn wanted_period(switch_on: bool, settled_for: Option<Duration>, reset_fast: bool) -> u32 {
    if switch_on && (reset_fast || settled_for >= Some(NET_SETTLE)) { NET_TICK_MS } else { NET_TICK_VANILLA }
}

/// Whether a world reset `since_ms` ago holds the short tick (`on`: its live switch): in a session that is up, with
/// another player in it.
fn reset_fast(on: bool, in_session: bool, protocol: u32, players: usize, since_ms: Option<u64>) -> bool {
    on && in_session && protocol == 6 && players >= 2 && unseamless_core::send_budget::reset_window(since_ms)
}

/// When this game's last world reset started (monotonic ms + 1; 0: none yet).
static LAST_RESET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The age of this game's last world reset in ms.
pub(crate) fn last_reset_age() -> Option<u64> {
    LAST_RESET.load(Ordering::Relaxed).checked_sub(1).map(|at| mono_ms().saturating_sub(at))
}

/// How many guests' joins a host still waits on. The roster's growth (`was` -> `players`) opens one per new
/// member, a world reset on this game (a host runs one when a guest's in-place join is done) closes one, and
/// no more are open than there are guests.
fn joins_open(open: usize, was: usize, players: usize, reset: bool) -> usize {
    open.saturating_add(players.saturating_sub(was)).saturating_sub(usize::from(reset)).min(players.saturating_sub(1))
}

/// Host: whether a guest's join is still open ([`joins_open`], as the last frame's tick left it: from the roster's
/// growth to the world reset this game runs for it, at most [`NET_JOIN_WAIT`]). None when unknown (the tick has not run,
/// or its lock is busy). boss_start's host-ready check: a guest-started boss waits while one is open (the join's world
/// reset re-creates every character).
pub(crate) fn guest_join_open() -> Option<bool> {
    NET_TICK.try_lock().ok()?.as_ref().map(|t| t.joins_open > 0)
}

#[derive(PartialEq, Eq, Debug)]
enum Step {
    Same,
    Foreign,
    Write,
}

/// What to do with a period that reads `now` when `want` is wanted: only the game's 33 and this mod's 8 are replaced.
fn period_step(now: u32, want: u32) -> Step {
    if now == want {
        Step::Same
    } else if now != NET_TICK_VANILLA && now != NET_TICK_MS {
        Step::Foreign
    } else {
        Step::Write
    }
}

/// Whether the period field (+0x6C, 4 bytes) of a manager at `addr` lies inside the image.
fn in_image(addr: usize, base: usize, size: usize) -> bool {
    size != 0 && addr >= base && addr.saturating_add(0x70) <= base.saturating_add(size)
}

/// What [`put_back`] finds at the manager it remembered.
#[derive(PartialEq, Eq, Debug)]
enum PutBack {
    /// In the image, the thread manager, still this mod's 8: 33 is written.
    Write,
    /// Not in the game image: it belongs to its session. Nothing of it is read.
    Outside,
    /// In the image, but the object there no longer carries the thread manager's vtable.
    Replaced,
    /// In the image, the thread manager, but its period reads this and no longer 8 (the game wrote it back).
    Reads(u32),
}

/// The case [`put_back`] is in. The vtable is read only for an address inside the image, the period only
/// behind the right vtable.
fn put_back_case(inside: bool, vtable_ok: impl FnOnce() -> bool, period: impl FnOnce() -> u32) -> PutBack {
    if !inside {
        return PutBack::Outside;
    }
    if !vtable_ok() {
        return PutBack::Replaced;
    }
    match period() {
        NET_TICK_MS => PutBack::Write,
        other => PutBack::Reads(other),
    }
}

/// (lobby state, the raw lobby word [G+0xC], the protocol word [G+0x10], the roster count).
fn session_view() -> Option<(LobbyState, u32, u32, usize)> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let view = crate::session::read(s);
        let g = s as *const CSSessionManager as usize;
        (view.lobby_state, peek::<u32>(g + 0xC), peek::<u32>(g + 0x10), view.players)
    })
}

/// SizeOfImage from the mapped header of an image (the game's, or this mod's own for solo_rules' warp line), or 0.
pub(crate) fn image_size(base: usize) -> usize {
    let e = peek::<u32>(base + 0x3C) as usize;
    if e == 0 || e > 0x1000 {
        return 0;
    }
    peek::<u32>(base + e + 0x50) as usize
}

/// The chain's values, for the "not reachable" line.
fn chain_text(base: usize) -> String {
    let next = |from: usize, off: usize| if usable(from) { peek::<usize>(from + off) } else { 0 };
    let man = peek::<usize>(base + NET_SESSION_MAN);
    let sub = if usable(man) { man + NET_SESSION_SUB } else { 0 };
    let container = next(sub, 0x18);
    let holder = next(container, 0x708);
    let wrapper = next(holder, 0x10);
    let mgr = next(wrapper, 8);
    format!(
        "bring-up state [sub+0x10]={}, enable [sub+0x20]={}, container {container:#x}, holder {holder:#x}, wrapper {wrapper:#x}, thread manager {mgr:#x}",
        peek::<u32>(sub + 0x10),
        peek::<u8>(sub + 0x20)
    )
}

/// A budget of log lines that fills again: [`NET_TICK_LOG_MAX`] lines per [`NET_LOG_WINDOW`], counted from the
/// window's first line.
#[derive(Default)]
struct Lines {
    since: Option<Instant>,
    count: u32,
}

impl Lines {
    /// The number of the line asked for at `at` within its window (1 is the first).
    fn take(&mut self, at: Instant) -> u32 {
        if self.since.is_none_or(|s| at.saturating_duration_since(s) >= NET_LOG_WINDOW) {
            self.since = Some(at);
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
        self.count
    }
}

/// One `net:` line of this function, under the budget of its kind. The window's last line says that it is.
fn net_note(lines: &mut Lines, at: Instant, text: impl FnOnce() -> String) {
    let n = lines.take(at);
    if n < NET_TICK_LOG_MAX {
        log::info!("net: {}", text());
    } else if n == NET_TICK_LOG_MAX {
        log::info!(
            "net: {} (line {NET_TICK_LOG_MAX} of this kind in {} min: the next ones are not logged until {} min after the first)",
            text(),
            NET_LOG_WINDOW.as_secs() / 60,
            NET_LOG_WINDOW.as_secs() / 60
        );
    }
}

/// 33 back into a manager that outlives its session. Only inside the image. `when` says why now: the session
/// ended, or its chain broke while the lobby still stands.
fn put_back(t: &mut NetTick, base: usize, at: Instant, when: &str) {
    if !t.holding_fast {
        return;
    }
    let mgr = t.fast_mgr;
    // The image is never unmapped, so these reads are safe whatever became of the session; nothing outside it is read.
    let case = put_back_case(
        in_image(mgr, base, image_size(base)),
        || peek::<usize>(mgr) == base + NET_THREAD_VTABLE,
        || peek::<u32>(mgr + 0x6C),
    );
    if case == PutBack::Write {
        // SAFETY: an aligned u32 field of a vtable-checked object in the game image's static memory.
        unsafe { ((mgr + 0x6C) as *mut u32).write_volatile(NET_TICK_VANILLA) };
    }
    net_note(&mut t.session_lines, at, || match case {
        PutBack::Write => {
            format!("{when}; its network thread ({mgr:#x}, in the game image) sleeps {NET_TICK_VANILLA} ms per tick again (was {NET_TICK_MS} ms)")
        }
        PutBack::Outside => format!(
            "{when} while its network thread slept {NET_TICK_MS} ms per tick; its thread manager ({mgr:#x}) is not in the game image and is left alone"
        ),
        PutBack::Replaced => format!(
            "{when} while its network thread slept {NET_TICK_MS} ms per tick; the object at its thread manager's address ({mgr:#x}, in the game image) no longer carries the thread manager's vtable and is left alone"
        ),
        PutBack::Reads(period) => format!(
            "{when}; its network thread ({mgr:#x}, in the game image) already sleeps {period} ms per tick, no longer this mod's {NET_TICK_MS}: nothing to put back"
        ),
    });
    t.holding_fast = false;
    t.fast_mgr = 0;
}

/// [`quick_net_tick`]'s state (game thread only).
struct NetTick {
    frames: u32,
    /// The raw lobby word of the last frame (u32::MAX at start), for change detection.
    last_lobby: u32,
    settled_since: Option<Instant>,
    two_players_since: Option<Instant>,
    /// This function wrote 8 (or found 8) in the manager `fast_mgr` and has not taken it back.
    holding_fast: bool,
    fast_mgr: usize,
    /// The settle rule reached 8 ms at least once in this session.
    was_fast: bool,
    chain_seen: Option<Result<(), Link>>,
    /// The last foreign period logged (0: none).
    foreign_seen: u32,
    wait_noted: bool,
    /// Host only: the roster count of the last Host frame, the guests' joins still open ([`joins_open`]) and
    /// when the roster last grew.
    last_players: usize,
    joins_open: usize,
    join_since: Option<Instant>,
    /// The budget of the `now sleeps` lines, and the one of every other line of this function.
    period_lines: Lines,
    session_lines: Lines,
}
static NET_TICK: Mutex<Option<NetTick>> = Mutex::new(None);

fn quick_net_tick() {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    if NET_TICK_CODE.load(Ordering::Relaxed) == 0 {
        let ok = crate::patch::code_matches(base + NET_SLEEP_CODE, &NET_SLEEP_BYTES);
        NET_TICK_CODE.store(if ok { 1 } else { 2 }, Ordering::Relaxed);
        if !ok {
            log::warn!("net: the network thread's sleep does not read as expected; its period is left alone");
        }
    }
    if NET_TICK_CODE.load(Ordering::Relaxed) != 1 {
        return;
    }
    let Ok(mut g) = NET_TICK.lock() else { return };
    let t = g.get_or_insert_with(|| NetTick {
        frames: 0,
        last_lobby: u32::MAX,
        settled_since: None,
        two_players_since: None,
        holding_fast: false,
        fast_mgr: 0,
        was_fast: false,
        chain_seen: None,
        foreign_seen: 0,
        wait_noted: false,
        last_players: 0,
        joins_open: 0,
        join_since: None,
        period_lines: Lines::default(),
        session_lines: Lines::default(),
    });
    t.frames = t.frames.wrapping_add(1);
    let (lobby, lobby_word, protocol, players) = session_view().unwrap_or((LobbyState::None, 0, 0, 0));
    // Settled or not, every frame (the period drops on the frame the session stops being settled).
    let in_session = matches!(lobby, LobbyState::Host | LobbyState::Client);
    // From the moment this game leaves the in-world step (join_speed::in_load), not only from step 0.
    let loading = crate::join_speed::loading() || crate::join_speed::in_load();
    let reset = NET_RESET_SEEN.swap(false, Ordering::Relaxed);
    let at = Instant::now();
    // A host has no join stage of its own: a guest's join is open from the roster's growth to the world reset
    // this game runs for it. Without it the host's settle time could run out while the guest still waits for
    // its blocks (as long as the settle time), and 8 ms would start just before that reset.
    if lobby == LobbyState::Host {
        if players > t.last_players {
            t.join_since = Some(at);
        }
        t.joins_open = joins_open(t.joins_open, t.last_players, players, reset);
        t.last_players = players;
        // The guest's word came and the reset waits for this game's own scene: the join stays open until it ran.
        let word_came = crate::solo_rules::join_reset_waits();
        if t.joins_open > 0 && !word_came && t.join_since.is_none_or(|s| at.saturating_duration_since(s) >= NET_JOIN_WAIT) {
            t.joins_open = 0;
            net_note(&mut t.session_lines, at, || {
                format!(
                    "no world reset for a guest's join in {} s (the guest loads as usual, or its word was lost): the settle time no longer waits for it",
                    NET_JOIN_WAIT.as_secs()
                )
            });
        }
    } else {
        t.joins_open = 0;
    }
    let joining = crate::instant_join::busy() || t.joins_open > 0;
    let partner_loading = partner_loading_now(in_session, at);
    // The player-set walk runs only when every earlier term passes.
    let why = unsettled(in_session, protocol, players, loading, joining, partner_loading, players).or_else(|| {
        unsettled(in_session, protocol, players, loading, joining, partner_loading, crate::show_players::others_here())
    });
    t.settled_since = match (why, t.settled_since) {
        (Some(_), _) => None,
        (None, Some(since)) if !reset => Some(since),
        (None, _) => Some(at),
    };
    t.two_players_since = if in_session && players >= 2 { t.two_players_since.or(Some(at)) } else { None };
    let switch_on = crate::solo_rules::live_quick_net_tick();
    let settled = t.settled_since.is_some_and(|s| s.elapsed() >= NET_SETTLE);
    let for_reset = !settled && reset_fast(crate::solo_rules::live_reset_fast_tick(), in_session, protocol, players, last_reset_age());
    let want = wanted_period(switch_on, t.settled_since.map(|s| s.elapsed()), for_reset);
    // The walk: on a lobby change, when the period has to change, and about once a second (a re-init writes the
    // period back).
    let changed = lobby_word != t.last_lobby;
    t.last_lobby = lobby_word;
    let due = changed
        || (t.holding_fast && want == NET_TICK_VANILLA)
        || (!t.holding_fast && want == NET_TICK_MS)
        || t.frames.is_multiple_of(60);
    if !due {
        return;
    }
    // No session, a failed attempt, or a leave is running: the chain is not read at all.
    if !matches!(lobby, LobbyState::TryToCreateSession | LobbyState::Host | LobbyState::TryToJoinSession | LobbyState::Client) {
        put_back(t, base, at, "the session ended");
        if lobby == LobbyState::None {
            t.chain_seen = None;
            t.wait_noted = false;
            t.was_fast = false;
            t.foreign_seen = 0;
        }
        return;
    }
    let mgr = match net_manager(&peek::<usize>, base) {
        Ok(mgr) => mgr,
        Err(link) => {
            // Outside Host / Client a failed walk is silent (the holder is not built yet).
            if in_session && t.chain_seen != Some(Err(link)) {
                net_note(&mut t.session_lines, at, || {
                    format!("the session's network thread is not reachable: the chain stops at {} ({})", link.text(), chain_text(base))
                });
                t.chain_seen = Some(Err(link));
            }
            // The lobby still stands here, so this is not the session's end.
            put_back(t, base, at, "the session's chain is no longer reachable");
            return;
        }
    };
    let now = peek::<u32>(mgr + 0x6C);
    if in_session && t.chain_seen != Some(Ok(())) {
        net_note(&mut t.session_lines, at, || {
            format!(
                "the session's network thread is reachable (thread manager {mgr:#x}, {now} ms per tick); {NET_TICK_MS} ms starts once the session has been settled for 10 s"
            )
        });
        t.chain_seen = Some(Ok(()));
    }
    let why_33 = why.unwrap_or(if switch_on { "the session has been settled for less than 10 s" } else { "live switch quick_net_tick is off" });
    match period_step(now, want) {
        Step::Same => t.holding_fast = now == NET_TICK_MS,
        Step::Foreign => {
            // Anything but the game's own value or ours: left alone, logged once per value.
            if t.foreign_seen != now {
                net_note(&mut t.session_lines, at, || {
                    format!("the session's network thread sleeps {now} ms per tick, neither the game's 33 nor this mod's 8 (not changed)")
                });
                t.foreign_seen = now;
            }
            t.holding_fast = false;
        }
        Step::Write => {
            // SAFETY: an aligned u32 field of the live socket-manager object, reached through two checked vtables
            // on this frame; the thread reads it once per tick, so a plain store is seen on its next tick.
            unsafe { ((mgr + 0x6C) as *mut u32).write_volatile(want) };
            let reason = if want == NET_TICK_MS { "the session has been settled for 10 s" } else { why_33 };
            net_note(&mut t.period_lines, at, || {
                if for_reset {
                    format!("network thread {want} ms for a world reset (was {now} ms)")
                } else {
                    format!("the session's network thread ({mgr:#x}) now sleeps {want} ms per tick (was {now} ms): {reason}")
                }
            });
            t.holding_fast = want == NET_TICK_MS;
        }
    }
    t.fast_mgr = if t.holding_fast { mgr } else { 0 };
    t.was_fast |= t.holding_fast && !for_reset;
    if !t.wait_noted && !t.was_fast && switch_on && t.two_players_since.is_some_and(|s| s.elapsed() >= NET_WAIT_NOTE) {
        let here = crate::show_players::others_here();
        net_note(&mut t.session_lines, at, || {
            format!(
                "the network thread stays at 33 ms per tick: 8 ms did not start in 60 s with two players ({why_33}; protocol {protocol}, players {players}, other characters here {here})"
            )
        });
        t.wait_noted = true;
    }
}

static PARAMS_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// NetworkParam's timeouts, once (one of them may be the deadline that ended run 33's session).
fn log_timeouts() {
    if PARAMS_LOGGED.load(Ordering::Relaxed) {
        return;
    }
    let line = crate::sdk::with_instance::<eldenring::cs::SoloParamRepository, _>(|repo| {
        repo.rows::<eldenring::cs::NetworkParam>().next().map(|(_, row)| {
            format!(
                "host_time_out_time {} s, guest_player_no_time_out_time {} s, host_player_no_time_out_time {} s, terminate_timeout_time {}",
                row.host_time_out_time(),
                row.guest_player_no_time_out_time(),
                row.host_player_no_time_out_time(),
                row.terminate_timeout_time()
            )
        })
    })
    .flatten();
    if let Some(line) = line {
        PARAMS_LOGGED.store(true, Ordering::Relaxed);
        log::info!("net: NetworkParam timeouts — {line}");
    }
}

fn frame() {
    if !crate::solo_rules::live_net_watch() {
        watch_off();
        return;
    }
    WATCHING.store(true, Ordering::Relaxed);
    log_timeouts();
    let Ok(mut clock) = CLOCK.lock() else { return };
    let c = clock.get_or_insert_with(|| Clock {
        last_frame: None,
        window_start: Instant::now(),
        slow: 0,
        longest: Duration::ZERO,
        slow_cut: 0,
        ours_over: 0,
        ours_in_slow: 0,
        ours_longest: Duration::ZERO,
        all_over: 0,
        all_in_slow: 0,
        all_longest: OursFrame::default(),
    });
    let now = Instant::now();
    let sess = session();
    let in_session = sess.is_some_and(|(l, _)| matches!(l, LobbyState::Host | LobbyState::Client));
    let frame_time = c.last_frame.map(|last| now - last);
    // B4: this mod's module ticks since the last frame (the same interval as `frame_time`).
    let ours = Duration::from_micros(OURS_MICROS.swap(0, Ordering::Relaxed));
    if in_session && let Some(ft) = frame_time && !crate::cutscene_watch::playing_cached() {
        c.ours_longest = c.ours_longest.max(ours);
        if ours > OURS_SLOW {
            c.ours_over += 1;
            if ft >= SLOW_FRAME {
                c.ours_in_slow += 1;
            }
        }
        // Spec 2026-12-07c/11 decision 4: the same with this frame's hooks and OS queries (hook_tick ran just before).
        let all = OursFrame {
            ticks: ours,
            hooks_ns: FRAME_HOOKS_NS.load(Ordering::Relaxed),
            os_ns: FRAME_OS_NS.load(Ordering::Relaxed),
            os_once: crate::solo_rules::live_mirror_cheap_reads(),
        };
        if all.total() > c.all_longest.total() {
            c.all_longest = all;
        }
        if all.total() > OURS_SLOW {
            c.all_over += 1;
            if ft >= SLOW_FRAME {
                c.all_in_slow += 1;
            }
        }
    }
    clock_tick(in_session);
    if in_session {
        reset_tick();
    }
    if in_session && let Some(ft) = frame_time {
        // Frames of 25 ms or more (a dropped frame at 60 fps) and the longest, per window: stutter on this game. A frame
        // while this game's cutscene plays (as cutscene_watch's tick read it this frame) is counted apart.
        if crate::cutscene_watch::playing_cached() {
            if ft >= SLOW_FRAME {
                c.slow_cut += 1;
            }
        } else {
            if ft >= SLOW_FRAME {
                c.slow += 1;
            }
            c.longest = c.longest.max(ft);
        }
    }
    if let Some(last) = c.last_frame.replace(now)
        && now - last >= STALL
        && in_session
    {
        log::info!(
            "net: this game's frame took {:.0} ms (session {:?}, cutscene state {})",
            (now - last).as_secs_f32() * 1000.0,
            sess,
            crate::cutscene_watch::state_text()
        );
    }
    if now - c.window_start < WINDOW {
        return;
    }
    let secs = (now - c.window_start).as_secs_f32().max(0.001);
    let window_from = c.window_start;
    c.window_start = now;
    let (slow, longest, slow_cut) = (std::mem::take(&mut c.slow), std::mem::take(&mut c.longest), std::mem::take(&mut c.slow_cut));
    let (ours_over, ours_in_slow, ours_longest) =
        (std::mem::take(&mut c.ours_over), std::mem::take(&mut c.ours_in_slow), std::mem::take(&mut c.ours_longest));
    let (all_over, all_in_slow, all_longest) =
        (std::mem::take(&mut c.all_over), std::mem::take(&mut c.all_in_slow), std::mem::take(&mut c.all_longest));
    let budgets = crate::solo_rules::live_log_budgets();
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): each frame of 250 ms or more since the last line, with the hooks' share.
    // Review: a window whose only slow frames were in this game's cutscene has no slow-frame line; its long frames get
    // a line of their own, so every long frame's share is written once.
    let tails = take_long_frames();
    if in_session && let Some(note) = slow_note(slow, longest, slow_cut, secs) {
        let ours = if budgets {
            ours_note_split(all_over, all_in_slow, all_longest, crate::solo_rules::live_hook_timing())
        } else {
            ours_note(ours_over, ours_in_slow, ours_longest)
        };
        log::info!("{note}{ours}{tails}");
    } else if in_session && let Some(line) = cutscene_long_note(&tails) {
        log::info!("{line}");
    }
    let peers: Vec<(u64, Peer)> = PEERS
        .lock()
        .ok()
        .and_then(|mut g| g.as_mut().map(|m| m.iter_mut().map(|(id, p)| (*id, std::mem::take(p))).collect()))
        .unwrap_or_default();
    if !in_session {
        return;
    }
    for (id, p) in peers {
        // Keep the last-packet times across windows (only the counts and gaps reset).
        with_peer(id, |q| {
            q.inbound.last = p.inbound.last;
            q.outbound.last = p.outbound.last;
        });
        // The packets-in rate of this window, its start and its end, for the unread guard.
        if let Ok(mut rates) = IN_RATES.try_lock() {
            rates.get_or_insert_with(HashMap::new).insert(id, (p.inbound.packets as f32 / secs, window_from, now));
        }
        let since = |w: &Way| w.last.map_or("never".to_string(), |t| format!("{:.2} s ago", t.elapsed().as_secs_f32()));
        let sess = p2p_session(id);
        // Spec 2026-12-07c/11 decision 2 (`log_budgets`): on change or every 30 s, with the probe pings' counts.
        let mut pings = String::new();
        if budgets {
            let shape = StatsShape {
                in_rate: rate_band(p.inbound.packets as f32 / secs),
                out_rate: rate_band(p.outbound.packets as f32 / secs),
                in_gap: gap_band(p.inbound.max_gap.as_secs_f32() * 1000.0),
                out_gap: gap_band(p.outbound.max_gap.as_secs_f32() * 1000.0),
                in_fresh: p.inbound.last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)),
                link: link_shape(sess),
            };
            let Ok(mut shown) = STATS_SHOWN.try_lock() else { continue };
            let shown = shown.get_or_insert_with(HashMap::new);
            if !stats_due(shown.get(&id), &shape, now) {
                continue;
            }
            shown.insert(id, (shape, now));
            let (sent, refused, syn) = crate::session_probe::take_heartbeat_counts(id);
            pings = heartbeat_text(sent, refused, syn);
        }
        log::info!(
            "net: {} — in {:.1} packets/s {:.0} B/s, longest gap {:.0} ms, last {} | out {:.1} packets/s {:.0} B/s, longest gap {:.0} ms | {}{pings}",
            peer_tag(id),
            p.inbound.packets as f32 / secs,
            p.inbound.bytes as f32 / secs,
            p.inbound.max_gap.as_secs_f32() * 1000.0,
            since(&p.inbound),
            p.outbound.packets as f32 / secs,
            p.outbound.bytes as f32 / secs,
            p.outbound.max_gap.as_secs_f32() * 1000.0,
            sess.map(p2p_text).unwrap_or_else(|| "p2p state unavailable".to_string())
        );
    }
}

// ---- the unread guard (docs/plans/2026-12-07b/02-boss-clear-keeps-session.md, live switch `unread_guard`) --------------
//
// Build 22 (SEAMLESS-TEST-9): after a boss kill the host stopped reading the guest's character sync (0x01, 0x18) while
// the guest's packets kept arriving; the receive pool (2048 chunks a connection) filled and the network library closed
// the link about 34 s later. The guard follows, per session member, its per-frame character sync
// (`unseamless_core::boss_clear::GUARDED_KINDS`, 0x01: the one type a member's game sends every frame while its player is
// in the world) once this game has read it steadily for 6 s in this session (net_trace's read notes). Unread for 3 s
// while that member's packets keep arriving (a window of this module's per-player line that began after the last read,
// above 10 a second, the last packet under 1 s old: so only with `net_watch` on), the member not loading and its last
// load more than 10 s ago, the session running, this game not loading, no cutscene and neither in the last 10 s: one
// warning per episode (20 a session), then one re-arm of the member's copy (show_players::rearm, at most 3 a member a
// session). A read that closes an unsteady window ends the watch (a trickle is not a per-frame sync). The discard of old
// messages is not built: calling the per-member read outside its handler's poll was not cleared by the research (PORT
// item 121, R5).

/// A player's last per-player window: packets in per second, the window's start and its end.
type InWindow = (f32, Instant, Instant);
/// The packets-in window of each player (net_watch's per-player line).
static IN_RATES: Mutex<Option<HashMap<u64, InWindow>>> = Mutex::new(None);
const GUARD_EVERY: Duration = Duration::from_millis(500);
/// A packets-in rate older than this, or a last packet older than this, does not count as arriving.
const IN_FRESH: Duration = Duration::from_secs(5);
const IN_LAST_FRESH: Duration = Duration::from_secs(1);
/// R5 (PORT item 121): the per-member read called outside its handler's poll is not cleared; no discard.
const DISCARD_CLEARED: bool = false;
const GUARD_WARN_MAX: u32 = 20;
static GUARD_WARNS: AtomicU32 = AtomicU32::new(0);
const GUARD_LINES_MAX: u32 = 60;
static GUARD_LINES: AtomicU32 = AtomicU32::new(0);
const POOL_GUESS_EVERY: Duration = Duration::from_secs(2);
const POOL_GUESS_LINES_MAX: u32 = 100;
static POOL_GUESS_LINES: AtomicU32 = AtomicU32::new(0);

/// One member's link as the guard reads it.
#[derive(Debug, Clone, Copy, Default)]
struct MemberLink {
    /// This module's last per-player window: packets in per second, the window's start and end.
    window: Option<InWindow>,
    last_packet: Option<Instant>,
    /// Its load word says a load runs.
    loading: bool,
    /// When its game last said it finished a load (show_players).
    load_end: Option<Instant>,
}

/// The member's packets-in rate when its packets count as arriving with nothing of the type read since `last_read`
/// (pure): not loading and not within `LOAD_SETTLE` of its last load's end; a fresh window above `PACKETS_IN_RATE` that
/// began after the last read (a window from before a stop or a load never counts); the last packet under 1 s old.
fn arriving(l: &MemberLink, last_read: Option<Instant>, now: Instant) -> Option<f32> {
    use unseamless_core::boss_clear::{LOAD_SETTLE, PACKETS_IN_RATE};
    if l.loading || l.load_end.is_some_and(|t| now.saturating_duration_since(t) < LOAD_SETTLE) {
        return None;
    }
    let (rate, from, to) = l.window?;
    let fresh = rate > PACKETS_IN_RATE && now.saturating_duration_since(to) < IN_FRESH;
    let after_read = last_read.is_none_or(|r| from >= r);
    let last_ok = l.last_packet.is_some_and(|t| now.saturating_duration_since(t) < IN_LAST_FRESH);
    (fresh && after_read && last_ok).then_some(rate)
}

/// One read note as the guard takes it (net_trace's `ReadNote`).
#[derive(Debug, Clone, Copy)]
struct NoteView {
    peer: u64,
    kind: u8,
    last: Instant,
    per_s: f32,
    /// Steady read windows in a row.
    steady: u32,
}

/// One watched (member, type): its episode and the rate it was read at.
#[derive(Debug, Clone, Copy)]
struct Watched {
    watch: unseamless_core::boss_clear::TypeWatch,
    rate: f32,
}

/// What the guard keeps in a session.
#[derive(Debug, Default)]
struct GuardBook {
    watched: HashMap<(u64, u8), Watched>,
    /// When each member was first seen in this session: a read note older than that is not this session's.
    joined: HashMap<u64, Instant>,
    /// The re-arms done per member this session.
    rearms: HashMap<u64, u32>,
}

/// What one pass decided for one watched (member, type).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GuardAct {
    peer: u64,
    kind: u8,
    guard: unseamless_core::boss_clear::Guard,
    unread: Duration,
    /// The member's packets-in rate when they count as arriving (the guard's first condition).
    in_rate: Option<f32>,
    pool_use: Option<f32>,
    /// This episode's re-arm was due but the member had its `REARMS_PER_MEMBER` this session.
    rearm_capped: bool,
}

/// The game state one pass reads.
#[derive(Debug, Clone, Copy)]
struct GuardCtx {
    protocol: u32,
    /// This game loads, or did within `LOAD_SETTLE`.
    loading: bool,
    /// A cutscene plays here, or did within `LOAD_SETTLE`.
    cutscene: bool,
}

/// One pass of the unread guard (pure). Forgets the members that left; notes when each member was first seen; watches a
/// member's type once `watch_kind` says so; a read that closed an unsteady window ends that watch; follows each watched
/// type's reads; returns the step of every watched type (sorted). A re-arm past `REARMS_PER_MEMBER` is not done.
fn guard_pass(
    book: &mut GuardBook,
    notes: &[NoteView],
    links: &HashMap<u64, MemberLink>,
    members: &[u64],
    now: Instant,
    ctx: GuardCtx,
) -> Vec<GuardAct> {
    use unseamless_core::boss_clear::{Guard, REARMS_PER_MEMBER, TypeWatch, WATCH_RATE, estimated_pool_use, unread_step, watch_kind};
    book.watched.retain(|(peer, _), _| members.contains(peer));
    book.joined.retain(|peer, _| members.contains(peer));
    book.rearms.retain(|peer, _| members.contains(peer));
    for &m in members {
        book.joined.entry(m).or_insert(now);
    }
    for n in notes {
        let Some(&since) = book.joined.get(&n.peer) else { continue };
        if n.last < since {
            continue;
        }
        let key = (n.peer, n.kind);
        let unwatch = match book.watched.get_mut(&key) {
            Some(w) => {
                let new_read = w.watch.last_read.is_none_or(|t| t < n.last);
                if new_read && !watch_kind(n.kind, n.steady) {
                    true
                } else {
                    if new_read {
                        w.watch.read(n.last);
                    }
                    if n.per_s >= WATCH_RATE {
                        w.rate = n.per_s;
                    }
                    false
                }
            }
            None => {
                if watch_kind(n.kind, n.steady) {
                    let mut watch = TypeWatch::default();
                    watch.read(n.last);
                    book.watched.insert(key, Watched { watch, rate: n.per_s });
                }
                false
            }
        };
        if unwatch {
            book.watched.remove(&key);
        }
    }
    let mut acts = Vec::new();
    for (&(peer, kind), w) in book.watched.iter_mut() {
        let unread = w.watch.last_read.map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        let pool_use = estimated_pool_use(w.rate, unread);
        let link = links.get(&peer).copied().unwrap_or_default();
        let in_rate = arriving(&link, w.watch.last_read, now);
        let guard = unread_step(&w.watch, now, in_rate.is_some(), ctx.protocol, ctx.loading, ctx.cutscene, pool_use, DISCARD_CLEARED);
        let mut rearm_capped = false;
        if guard == Guard::Rearm {
            let done = book.rearms.entry(peer).or_insert(0);
            if *done >= REARMS_PER_MEMBER {
                rearm_capped = true;
            } else {
                *done += 1;
            }
        }
        // A capped re-arm still counts as this episode's (no retry every pass).
        w.watch.did(guard);
        let guard = if rearm_capped { Guard::Nothing } else { guard };
        acts.push(GuardAct { peer, kind, guard, unread, in_rate, pool_use, rearm_capped });
    }
    acts.sort_by_key(|a| (a.peer, a.kind));
    acts
}

/// A member's copy as the warning shows it (game thread).
fn copy_text(steam_id: u64) -> String {
    match crate::show_players::copy_views().into_iter().find(|c| c.steam_id == steam_id) {
        Some(c) => format!(
            "{:#x} status {} update {} draw bit {} fade entry {}",
            c.addr,
            c.load,
            c.update,
            u8::from(!c.hidden),
            if c.fading { "yes" } else { "no" }
        ),
        None => "none here".to_string(),
    }
}

struct GuardState {
    book: GuardBook,
    next: Instant,
    next_pool_line: Instant,
    /// This game's own load or cutscene was seen until this moment plus `LOAD_SETTLE`.
    rest_until: Option<Instant>,
}

static GUARD: Mutex<Option<GuardState>> = Mutex::new(None);

/// Every frame on the game thread; a pass every [`GUARD_EVERY`] in a session.
fn unread_guard_tick() {
    use unseamless_core::boss_clear::LOAD_SETTLE;
    let now = Instant::now();
    let Ok(mut g) = GUARD.try_lock() else { return };
    let st = g.get_or_insert_with(|| GuardState { book: GuardBook::default(), next: now, next_pool_line: now, rest_until: None });
    if now < st.next {
        return;
    }
    st.next = now + GUARD_EVERY;
    let sess = session();
    let in_session = sess.is_some_and(|(l, _)| matches!(l, LobbyState::Host | LobbyState::Client));
    if !in_session {
        st.book = GuardBook::default();
        st.rest_until = None;
        GUARD_WARNS.store(0, Ordering::Relaxed);
        return;
    }
    let (loading, cutscene) = (crate::join_speed::in_load(), crate::cutscene_watch::playing_cached());
    if loading || cutscene {
        st.rest_until = Some(now + LOAD_SETTLE);
    }
    let resting = st.rest_until.is_some_and(|t| now < t);
    let notes: Vec<NoteView> = crate::net_trace::read_notes()
        .into_iter()
        .map(|((peer, kind), n)| NoteView { peer, kind, last: n.last, per_s: n.per_s, steady: n.steady })
        .collect();
    let members = other_members();
    let rates: HashMap<u64, InWindow> = IN_RATES.try_lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    let lasts: HashMap<u64, Option<Instant>> =
        PEERS.try_lock().ok().and_then(|g| g.as_ref().map(|m| m.iter().map(|(id, p)| (*id, p.inbound.last)).collect())).unwrap_or_default();
    let loads: HashMap<u64, Instant> = PARTNER_LOADS.try_lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    let links: HashMap<u64, MemberLink> = members
        .iter()
        .map(|&m| {
            let link = MemberLink {
                window: rates.get(&m).copied(),
                last_packet: lasts.get(&m).copied().flatten(),
                loading: loads.get(&m).is_some_and(|t| now.saturating_duration_since(*t) < NET_PARTNER_LOAD_MAX),
                load_end: crate::show_players::last_loaded(m).map(|(t, _)| t),
            };
            (m, link)
        })
        .collect();
    let ctx = GuardCtx { protocol: sess.map_or(0, |(_, p)| p), loading: loading || resting, cutscene };
    let acts = guard_pass(&mut st.book, &notes, &links, &members, now, ctx);
    let pool_line_due = now >= st.next_pool_line;
    for a in &acts {
        guard_act(a);
        if pool_line_due && a.in_rate.is_some() && a.unread >= unseamless_core::boss_clear::UNREAD_WARN {
            st.next_pool_line = now + POOL_GUESS_EVERY;
            if crate::solo_rules::live_recv_pool_watch()
                && crate::door_watch::take_line(&POOL_GUESS_LINES, POOL_GUESS_LINES_MAX, "net_watch: estimated pool lines")
            {
                log::info!(
                    "net_watch: receive pool about {:.0} % used (estimated: {}'s type {:#04x} unread {:.1} s)",
                    a.pool_use.unwrap_or(0.0) * 100.0,
                    peer_tag(a.peer),
                    a.kind,
                    a.unread.as_secs_f32()
                );
            }
        }
    }
}

/// What the guard does for one step (game thread).
fn guard_act(a: &GuardAct) {
    use unseamless_core::boss_clear::Guard;
    if a.rearm_capped {
        if crate::door_watch::take_line(&GUARD_LINES, GUARD_LINES_MAX, "net_watch: re-arm lines") {
            log::info!(
                "net_watch: {}'s copy not re-armed again (unread type {:#04x}; {} re-arms this session already)",
                peer_tag(a.peer),
                a.kind,
                unseamless_core::boss_clear::REARMS_PER_MEMBER
            );
        }
        return;
    }
    match a.guard {
        Guard::Nothing | Guard::Discard => {}
        Guard::Warn => {
            if crate::door_watch::take_line(&GUARD_WARNS, GUARD_WARN_MAX, "net_watch: unread warnings") {
                log::warn!(
                    "net_watch: {}'s type {:#04x} messages unread for {:.1} s while its packets arrive ({:.0}/s); pool about {:.0} % used (estimated); its copy: {}",
                    peer_tag(a.peer),
                    a.kind,
                    a.unread.as_secs_f32(),
                    a.in_rate.unwrap_or(0.0),
                    a.pool_use.unwrap_or(0.0) * 100.0,
                    copy_text(a.peer)
                );
            }
        }
        Guard::Rearm => {
            if !crate::solo_rules::live_unread_guard() {
                if crate::door_watch::take_line(&GUARD_LINES, GUARD_LINES_MAX, "net_watch: re-arm lines") {
                    log::info!("net_watch: would re-arm {}'s copy (unread type {:#04x}; unread_guard off)", peer_tag(a.peer), a.kind);
                }
                return;
            }
            let (chr, step) = crate::show_players::rearm(a.peer);
            if crate::door_watch::take_line(&GUARD_LINES, GUARD_LINES_MAX, "net_watch: re-arm lines") {
                log::info!("net_watch: re-armed {}'s copy {chr:#x} (unread type {:#04x}): {step:?}", peer_tag(a.peer), a.kind);
            }
        }
    }
}

/// The slow-frame note of a window (pure; spec 2026-12-05b/06 item 6): written only for slow frames outside this game's
/// cutscenes; the cutscene's are named in it.
fn slow_note(slow: u32, longest: Duration, slow_cut: u32, secs: f32) -> Option<String> {
    if slow == 0 {
        return None;
    }
    let mut note = format!(
        "net: this game had {slow} frame(s) of 25 ms or more outside cutscenes in the last {secs:.1} s, the longest {:.0} ms",
        longest.as_secs_f32() * 1000.0
    );
    if slow_cut > 0 {
        note.push_str(&format!("; {slow_cut} more during a cutscene"));
    }
    Some(note)
}

/// The line for long frames that no slow-frame line carries (pure; spec 2026-12-07b/04 item 1, review): None without
/// any.
fn cutscene_long_note(tails: &str) -> Option<String> {
    (!tails.is_empty()).then(|| format!("net: this game's frames of 250 ms or more during a cutscene{tails}"))
}

/// A link step slower than this is named (spec 2026-12-05b/06 item 4).
const STEP_SLOW: Duration = Duration::from_millis(50);
const STEP_LINES_MAX: u32 = 50;
static STEP_LINES: AtomicU32 = AtomicU32::new(0);

/// Whether a step that took `took` is named (pure).
fn step_is_slow(took: Duration) -> bool {
    took > STEP_SLOW
}

/// One of this mod's own steps ran from `started` until now on `thread` ("the game thread", "the co-op thread"): a step
/// over [`STEP_SLOW`] logs `net: {step} took {ms} ms on {thread}`, at most [`STEP_LINES_MAX`] lines a game (live switch
/// `net_watch`; log only). Costs one clock read; nothing else under the limit.
pub(crate) fn step_took(step: &str, thread: &str, started: Instant) {
    step_note(step, thread, started.elapsed());
}

fn step_note(step: &str, thread: &str, took: Duration) {
    if step_is_slow(took)
        && crate::solo_rules::live_net_watch()
        && crate::door_watch::take_line(&STEP_LINES, STEP_LINES_MAX, "net: slow steps")
    {
        log::info!("net: {step} took {:.0} ms on {thread}", took.as_secs_f32() * 1000.0);
    }
}

/// One of this mod's module ticks on the game thread (session_actions' timed ticks, with `net_watch` on): its time
/// counts in this frame's own time (B4), then as [`step_took`]. The co-op thread's steps call [`step_took`] only: they
/// run beside the game thread and cost it no frame time.
pub(crate) fn game_step_took(step: &str, started: Instant) {
    let took = started.elapsed();
    OURS_MICROS.fetch_add(took.as_micros().min(u128::from(u32::MAX)) as u64, Ordering::Relaxed);
    step_note(step, "the game thread", took);
}

// ---- docs/plans/2026-12-06/13-session-side-fixes.md item 5 (live switch `net_watch`, log only) ----------------------
//
// Live (build 21, test 7): the guest's kill gave it +1039 runes; the host's own event script set the enemy's flag
// 1041370340 at the same moment (event 90005300, the common enemy death event, ran just then) but the host gained no
// runes; the host had rested 1.2 s before. Here: an enemy's death flag that comes on in this game with no kill runes on
// this game within [`KILL_PAIR`] (the other player's kill) gets one line with the flag, its event and the age of this
// game's last world reset. Nothing is sent: the other game's runes are not known here.

/// Event scripts that set an enemy's death flag: 90005300 (inferred from the live dump above: the common enemy death
/// event); more are learned from flags an event sets within [`KILL_LEARN`] after this game's own kill.
const KILL_EVENTS_SEED: [u32; 1] = [90_005_300];
const KILL_EVENTS_MAX: usize = 32;
/// A kill's runes and its death flag closer than this belong together.
const KILL_PAIR: Duration = Duration::from_secs(1);
/// A map-block flag an event sets this soon after this game's kill names an enemy death event.
const KILL_LEARN: Duration = Duration::from_millis(200);
/// Pending flags and remembered kills (each a small ring).
const KILL_RING: usize = 32;
const KILL_LINES_MAX: u32 = 50;
static KILL_LINES: AtomicU32 = AtomicU32::new(0);
const KILL_LEARN_LINES_MAX: u32 = 20;
static KILL_LEARN_LINES: AtomicU32 = AtomicU32::new(0);
/// Flags whose event could not be read (not in the memory-check cache) are counted and said at most once per this
/// long, so a quiet log tells "no unshared kill" from "not judged".
const KILL_UNREAD_EVERY: Duration = Duration::from_secs(60);
const KILL_UNREAD_LINES_MAX: u32 = 30;
static KILL_UNREAD_LINES: AtomicU32 = AtomicU32::new(0);

/// This game's kills and the enemy death flags waiting for them (pure state; [`kill_watch`] holds it).
struct KillWatch {
    /// When this game gained runes from an enemy's death.
    kills: std::collections::VecDeque<Instant>,
    /// Enemy death flags that came on here: (flag, event, when), judged [`KILL_PAIR`] later.
    flags: std::collections::VecDeque<(u32, u32, Instant)>,
    /// The enemy death events (seed and learned).
    events: Vec<u32>,
    /// This game's last world reset.
    last_reset: Option<Instant>,
    /// Flags whose event was not read (event 0) since the last count line, and when that line was written.
    unread: u32,
    unread_said: Option<Instant>,
}

/// An enemy's death flag with no kill runes on this game (pure result of [`KillWatch::due`]).
#[derive(Debug, PartialEq)]
struct Unshared {
    flag: u32,
    event: u32,
    /// How long before the flag this game's last world reset ran (None: none this session).
    reset_before: Option<Duration>,
}

impl KillWatch {
    fn new() -> Self {
        Self {
            kills: std::collections::VecDeque::new(),
            flags: std::collections::VecDeque::new(),
            events: KILL_EVENTS_SEED.to_vec(),
            last_reset: None,
            unread: 0,
            unread_said: None,
        }
    }

    /// The count of flags not judged for want of their event, when its line is due (at most once per
    /// [`KILL_UNREAD_EVERY`]); the count starts over.
    fn unread_due(&mut self, now: Instant) -> Option<u32> {
        if self.unread == 0 || self.unread_said.is_some_and(|t| now.saturating_duration_since(t) < KILL_UNREAD_EVERY) {
            return None;
        }
        self.unread_said = Some(now);
        Some(std::mem::take(&mut self.unread))
    }

    fn kill(&mut self, at: Instant) {
        if self.kills.len() >= KILL_RING {
            self.kills.pop_front();
        }
        self.kills.push_back(at);
    }

    fn reset(&mut self, at: Instant) {
        self.last_reset = Some(at);
    }

    /// A map-block flag an event script turned on: kept when its event sets enemy death flags; an unknown event right
    /// after this game's kill is learned (returned).
    fn flag(&mut self, flag: u32, event: u32, at: Instant) -> Option<u32> {
        if event == 0 {
            // Not judged: the event was not in the memory-check cache (counted for [`KillWatch::unread_due`]).
            self.unread = self.unread.saturating_add(1);
            return None;
        }
        if self.events.contains(&event) {
            if self.flags.len() >= KILL_RING {
                self.flags.pop_front();
            }
            self.flags.push_back((flag, event, at));
            return None;
        }
        let after_kill = self.kills.iter().any(|k| at >= *k && at.saturating_duration_since(*k) <= KILL_LEARN);
        if event != 0 && after_kill && self.events.len() < KILL_EVENTS_MAX {
            self.events.push(event);
            return Some(event);
        }
        None
    }

    /// The flags whose pairing time is over and that no kill of this game matched.
    fn due(&mut self, now: Instant) -> Vec<Unshared> {
        let mut out = Vec::new();
        while let Some(&(flag, event, at)) = self.flags.front() {
            if now.saturating_duration_since(at) < KILL_PAIR {
                break;
            }
            self.flags.pop_front();
            let paired = self.kills.iter().any(|k| {
                let gap = if *k >= at { k.saturating_duration_since(at) } else { at.saturating_duration_since(*k) };
                gap <= KILL_PAIR
            });
            if !paired {
                let reset_before = self.last_reset.filter(|r| *r <= at).map(|r| at.saturating_duration_since(r));
                out.push(Unshared { flag, event, reset_before });
            }
        }
        out
    }
}

/// The line of one unshared kill (pure).
fn unshared_text(u: &Unshared) -> String {
    let reset = match u.reset_before {
        Some(d) => format!("this game's last world reset ran {:.1} s before", d.as_secs_f32()),
        None => "no world reset on this game before it".to_string(),
    };
    format!(
        "net: enemy flag {} came on here (event {}) with no kill runes on this game within 1 s — the other player's kill; \
         the other game's runes are not reported to this game; {reset}",
        u.flag, u.event
    )
}

static KILL_WATCH: Mutex<Option<KillWatch>> = Mutex::new(None);

fn kill_watch(f: impl FnOnce(&mut KillWatch)) {
    if let Ok(mut w) = KILL_WATCH.try_lock() {
        f(w.get_or_insert_with(KillWatch::new));
    }
}

fn kill_watch_on() -> bool {
    crate::solo_rules::live_net_watch() && matches!(session(), Some((LobbyState::Host | LobbyState::Client, _)))
}

/// This game runs a world reset next (solo_rules::world_reset, instant_join::rest; the game thread): the network
/// thread gets its short tick before the reset's messages, not on the next frame.
pub(crate) fn note_world_reset() {
    LAST_RESET.store(mono_ms() + 1, Ordering::Relaxed);
    crate::send_budget::world_reset();
    let _ = catch_unwind(AssertUnwindSafe(quick_net_tick));
    if crate::solo_rules::live_net_watch() {
        kill_watch(|w| w.reset(Instant::now()));
    }
}

/// This game's player gained runes from an enemy's death (boss_rules' rune hook, in a session).
pub(crate) fn note_kill_runes() {
    if crate::solo_rules::live_net_watch() {
        kill_watch(|w| w.kill(Instant::now()));
    }
}

/// A map-block flag (10 digits) an event script turned on here (flag_sync's setter hook); `event` is the script's id
/// (0 when it could not be read).
pub(crate) fn note_event_flag(flag: u32, event: u32) {
    if !kill_watch_on() {
        return;
    }
    let mut learned = None;
    kill_watch(|w| learned = w.flag(flag, event, Instant::now()));
    if let Some(event) = learned
        && crate::door_watch::take_line(&KILL_LEARN_LINES, KILL_LEARN_LINES_MAX, "net: enemy death events")
    {
        log::info!("net: event {event} set flag {flag} right after this game's kill — taken as an enemy death event");
    }
}

/// Every frame: the enemy death flags whose second is over.
fn kill_watch_tick() {
    if !crate::solo_rules::live_net_watch() {
        return;
    }
    let mut due = Vec::new();
    let mut unread = None;
    kill_watch(|w| {
        let now = Instant::now();
        if !w.flags.is_empty() {
            due = w.due(now);
        }
        unread = w.unread_due(now);
    });
    for u in &due {
        if crate::door_watch::take_line(&KILL_LINES, KILL_LINES_MAX, "net: unshared kills") {
            log::info!("{}", unshared_text(u));
        }
    }
    if let Some(n) = unread
        && crate::door_watch::take_line(&KILL_UNREAD_LINES, KILL_UNREAD_LINES_MAX, "net: unjudged map-block flags")
    {
        log::info!(
            "net: {n} map-block flag(s) an event script turned on here had their event outside the memory-check cache — not judged for unshared kills"
        );
    }
}

// ---- docs/plans/2026-12-07b/04-session-side-fixes.md item 1 (live switch `hook_timing`, log only) ----------------------
//
// Live (build 22, test 8, G1): 8 guest frames of 400-450 ms in about 2.6 min of session, some before the boss kill; the
// B4 line said "ours over 4 ms in 0 frames", but it times the module ticks, not the hooks. The hot hooks: the world
// condition 'character type' about 8,500 calls a second on the guest, 'multiplay state' about 2,500 (host) and 1,900
// (guest), grace usable about 400 (`solo_rules::log_condition`), net_trace's per-member read and send at message rate, and
// door_watch's OS memory asks (about 11.6 ms each on the guest). Here each of them is timed per call (this mod's own part:
// after the original returned), into fixed slots: per 2 s window the calls, the total and the longest call; per frame the
// total and the slot that took most. A frame of [`STALL`] or more in a session gets that share in the slow-frame line;
// a window line is written only when a slot passed [`HOOK_SLOT_NOTE`] in it or such a frame happened. With the switch
// off no hook reads the clock (the switch is read once a frame into [`HOOK_TIMING_ON`]).

/// The timed hooks, each one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookSlot {
    /// solo_rules' 'character type' world condition (EcTestChrType).
    CharType,
    /// solo_rules' 'multiplay state' world condition.
    MultiplayState,
    /// solo_rules' grace usable query (env 37).
    GraceUsable,
    /// The other logged world conditions (client type count, is my world, is my world now, is my map owner, grace level).
    OtherCondition,
    /// net_trace's per-member read.
    TraceRead,
    /// net_trace's per-member send.
    TraceSend,
    /// door_watch's OS memory asks (the time the OS took).
    OsAsk,
    /// combat_watch's hit hooks (the damage modules' "receive a hit", docs/plans/2026-12-07/01-combat-probes.md).
    CombatHit,
    /// enemy_sync's timer check (docs/plans/2026-12-07/03-fast-enemy-sync.md).
    EnemyTimer,
    /// party_view's place tests (docs/plans/2026-12-28/04).
    Place,
    /// party_view's dead and HP tests of this player (docs/plans/2026-12-28/05).
    Life,
}

const HOOK_SLOTS: usize = 11;

impl HookSlot {
    const ALL: [HookSlot; HOOK_SLOTS] = [
        HookSlot::CharType,
        HookSlot::MultiplayState,
        HookSlot::GraceUsable,
        HookSlot::OtherCondition,
        HookSlot::TraceRead,
        HookSlot::TraceSend,
        HookSlot::OsAsk,
        HookSlot::CombatHit,
        HookSlot::EnemyTimer,
        HookSlot::Place,
        HookSlot::Life,
    ];

    fn text(self) -> &'static str {
        match self {
            HookSlot::CharType => "condition 'character type'",
            HookSlot::MultiplayState => "condition 'multiplay state'",
            HookSlot::GraceUsable => "grace usable",
            HookSlot::OtherCondition => "other conditions",
            HookSlot::TraceRead => "session read",
            HookSlot::TraceSend => "session send",
            HookSlot::OsAsk => "OS memory asks",
            HookSlot::CombatHit => "combat hit",
            HookSlot::EnemyTimer => "enemy sync timer",
            HookSlot::Place => "place tests",
            HookSlot::Life => "dead and HP tests",
        }
    }
}

/// A window line is written when one slot took more than this in the window (µs), or a long frame happened.
const HOOK_SLOT_NOTE: u64 = 2_000;
/// The window lines of one game written only for a slot's time (one every 2 s at most: 30 min of them).
const HOOK_LINES_MAX: u32 = 900;
static HOOK_LINES: AtomicU32 = AtomicU32::new(0);
/// The window lines with a long frame in them have their own cap (review: the slot-only lines must not use up the
/// lines of the stalls the probe is for).
const HOOK_LONG_LINES_MAX: u32 = 900;
static HOOK_LONG_LINES: AtomicU32 = AtomicU32::new(0);
/// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 1 (`log_budgets`): build 23's 900 a session
/// ran out on the host at 02:12:29, before Stormveil and Godrick; with the switch each kind has this many per load. Review
/// of the spec: its 150 a load would have run out in about 5 minutes of one long load (a line every 2 s window while the
/// OS asks keep a slot busy), sooner than build 23's 900 did, so a load keeps build 23's whole-session number and the
/// session total is only a safety cap ([`HOOK_SAFETY_MAX`] per kind, on the build 23 counters).
const HOOK_LOAD_LINES_MAX: u32 = 900;
const HOOK_SAFETY_MAX: u32 = 6_000;
static HOOK_LOAD_LINES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static HOOK_LONG_LOAD_LINES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One hook-timing window line of kind `cap`: build 23's session caps, or with `log_budgets` the load's and the safety cap.
fn hook_take_line(cap: HookCap) -> bool {
    if crate::solo_rules::live_log_budgets() {
        let load = crate::world_load::seq();
        let (per_load, session, what, whole) = match cap {
            HookCap::Long => (
                &HOOK_LONG_LOAD_LINES,
                &HOOK_LONG_LINES,
                "net_watch: hook timing with a long frame",
                "net_watch: hook timing with a long frame (whole session)",
            ),
            HookCap::Slots => (&HOOK_LOAD_LINES, &HOOK_LINES, "net_watch: hook timing", "net_watch: hook timing (whole session)"),
        };
        return crate::door_watch::take_load_line(per_load, load, HOOK_LOAD_LINES_MAX, what)
            && crate::door_watch::take_line(session, HOOK_SAFETY_MAX, whole);
    }
    match cap {
        HookCap::Long => crate::door_watch::take_line(&HOOK_LONG_LINES, HOOK_LONG_LINES_MAX, "net_watch: hook timing with a long frame"),
        HookCap::Slots => crate::door_watch::take_line(&HOOK_LINES, HOOK_LINES_MAX, "net_watch: hook timing"),
    }
}
/// The long frames kept for the next slow-frame line (more in one window are counted, not described).
const LONG_FRAMES_KEPT: usize = 8;

/// One slot's window: calls, total and longest call (ns).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct SlotStats {
    calls: u32,
    total_ns: u64,
    max_ns: u64,
}

/// The hooks' counters (any thread; relaxed atomics, never a lock in a hook).
struct HookCounters {
    calls: [AtomicU32; HOOK_SLOTS],
    total: [std::sync::atomic::AtomicU64; HOOK_SLOTS],
    max: [std::sync::atomic::AtomicU64; HOOK_SLOTS],
    /// This frame's time per slot (taken by the game thread's tick).
    frame: [std::sync::atomic::AtomicU64; HOOK_SLOTS],
}

impl HookCounters {
    const fn new() -> Self {
        Self {
            calls: [const { AtomicU32::new(0) }; HOOK_SLOTS],
            total: [const { std::sync::atomic::AtomicU64::new(0) }; HOOK_SLOTS],
            max: [const { std::sync::atomic::AtomicU64::new(0) }; HOOK_SLOTS],
            frame: [const { std::sync::atomic::AtomicU64::new(0) }; HOOK_SLOTS],
        }
    }

    /// One call of `slot` that took `ns`.
    fn add(&self, slot: HookSlot, ns: u64) {
        let i = slot as usize;
        self.calls[i].fetch_add(1, Ordering::Relaxed);
        self.total[i].fetch_add(ns, Ordering::Relaxed);
        self.max[i].fetch_max(ns, Ordering::Relaxed);
        self.frame[i].fetch_add(ns, Ordering::Relaxed);
    }

    /// The window's counts, started over.
    fn take_window(&self) -> [SlotStats; HOOK_SLOTS] {
        std::array::from_fn(|i| SlotStats {
            calls: self.calls[i].swap(0, Ordering::Relaxed),
            total_ns: self.total[i].swap(0, Ordering::Relaxed),
            max_ns: self.max[i].swap(0, Ordering::Relaxed),
        })
    }

    /// This frame's time per slot (ns), started over.
    fn take_frame(&self) -> [u64; HOOK_SLOTS] {
        std::array::from_fn(|i| self.frame[i].swap(0, Ordering::Relaxed))
    }

    fn clear(&self) {
        let _ = self.take_window();
        let _ = self.take_frame();
    }
}

static HOOKS: HookCounters = HookCounters::new();
/// `hook_timing`, read once a frame by [`hook_tick`]: the hooks read only this.
static HOOK_TIMING_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A hook's start time when `hook_timing` is on (one clock read), else None (no clock read).
pub(crate) fn hook_clock() -> Option<Instant> {
    HOOK_TIMING_ON.load(Ordering::Relaxed).then(Instant::now)
}

/// A timed hook call of `slot` that started at `started` (the second clock read).
pub(crate) fn hook_time(slot: HookSlot, started: Instant) {
    HOOKS.add(slot, started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64);
}

/// A call of `slot` whose time the caller measured already (door_watch's OS asks, in µs): no clock read here.
pub(crate) fn hook_time_us(slot: HookSlot, micros: u32) {
    if HOOK_TIMING_ON.load(Ordering::Relaxed) {
        HOOKS.add(slot, u64::from(micros) * 1_000);
    }
}

/// Times a hook's own part from its creation to its drop (`let _timer = HookTimer::start(..)` after the original
/// returned). Nothing with `hook_timing` off.
pub(crate) struct HookTimer(HookSlot, Option<Instant>);

impl HookTimer {
    pub(crate) fn start(slot: HookSlot) -> Self {
        Self(slot, hook_clock())
    }

    /// For a hook with work of its own before the original too: `before` is that part's time ([`hook_part`]); the
    /// call counts once, with both parts (the start is moved back by `before`, so the original's time is left out).
    pub(crate) fn start_with(slot: HookSlot, before: Option<Duration>) -> Self {
        let before = before.unwrap_or_default();
        Self(slot, hook_clock().map(|now| now.checked_sub(before).unwrap_or(now)))
    }
}

/// The time since `started` (a [`hook_clock`] read; None with `hook_timing` off: no clock read).
pub(crate) fn hook_part(started: Option<Instant>) -> Option<Duration> {
    started.map(|s| s.elapsed())
}

impl Drop for HookTimer {
    fn drop(&mut self) {
        if let Some(started) = self.1 {
            hook_time(self.0, started);
        }
    }
}

/// The slot that took most of a frame (pure): None when the hooks took nothing.
fn largest_slot(frame: &[u64; HOOK_SLOTS]) -> Option<(HookSlot, u64)> {
    let (i, ns) = frame.iter().enumerate().max_by_key(|(_, ns)| **ns)?;
    (*ns > 0).then_some((HookSlot::ALL[i], *ns))
}

/// A frame of [`STALL`] or more in a session, as the slow-frame line describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LongFrame {
    /// The UTC time it ended (`hh:mm:ss.mmm`).
    at: String,
    ms: u32,
    hooks_ns: u64,
    most: Option<HookSlot>,
}

impl LongFrame {
    fn of(at: String, took: Duration, frame: &[u64; HOOK_SLOTS]) -> Self {
        Self {
            at,
            ms: took.as_millis().min(u128::from(u32::MAX)) as u32,
            hooks_ns: frame.iter().sum(),
            most: largest_slot(frame).map(|(slot, _)| slot),
        }
    }

    /// The slow-frame line's tail for this frame (pure).
    fn tail(&self) -> String {
        format!(
            "; the hooks took {} µs of the {} ms frame at {} (most: {})",
            self.hooks_ns / 1_000,
            self.ms,
            self.at,
            self.most.map_or("none", HookSlot::text)
        )
    }
}

/// The window line (pure): every slot called in the window, when one of them took more than [`HOOK_SLOT_NOTE`] or a
/// long frame happened (`long_frames`); else None. `tails`: the long frames' own tails when the slow-frame line will not
/// carry them (`net_watch` off).
fn hooks_line(stats: &[SlotStats; HOOK_SLOTS], long_frames: u32, tails: &str) -> Option<String> {
    let busy = stats.iter().any(|s| s.total_ns / 1_000 > HOOK_SLOT_NOTE);
    if !busy && long_frames == 0 {
        return None;
    }
    let parts: Vec<String> = HookSlot::ALL
        .iter()
        .zip(stats.iter())
        .filter(|(_, s)| s.calls > 0)
        .map(|(slot, s)| {
            format!("{} {} calls {} µs (max {:.1} µs)", slot.text(), s.calls, s.total_ns / 1_000, s.max_ns as f64 / 1_000.0)
        })
        .collect();
    let mut line = format!("net_watch: hooks over 2 s — {}", if parts.is_empty() { "no calls".to_string() } else { parts.join("; ") });
    if long_frames > 0 {
        line.push_str(&format!("; {long_frames} frame(s) of 250 ms or more in it{tails}"));
    }
    Some(line)
}

/// [`hook_tick`]'s state (game thread).
struct HookWindow {
    last_frame: Option<Instant>,
    window_start: Option<Instant>,
    long_in_window: u32,
    /// Long frames for the next slow-frame line ([`take_long_frames`]).
    long: Vec<LongFrame>,
}

static HOOK_WINDOW: Mutex<HookWindow> = Mutex::new(HookWindow { last_frame: None, window_start: None, long_in_window: 0, long: Vec::new() });

/// Per frame on the game thread, before [`frame`]: the switch into [`HOOK_TIMING_ON`], this frame's hook time, and the
/// window line.
fn hook_tick() {
    let on = crate::solo_rules::live_hook_timing();
    let was = HOOK_TIMING_ON.swap(on, Ordering::Relaxed);
    FRAME_HOOKS_NS.store(0, Ordering::Relaxed);
    FRAME_OS_NS.store(0, Ordering::Relaxed);
    let Ok(mut w) = HOOK_WINDOW.try_lock() else { return };
    if !on {
        if was {
            HOOKS.clear();
            *w = HookWindow { last_frame: None, window_start: None, long_in_window: 0, long: Vec::new() };
        }
        return;
    }
    let now = Instant::now();
    let in_session = session().is_some_and(|(l, _)| matches!(l, LobbyState::Host | LobbyState::Client));
    let frame_ns = HOOKS.take_frame();
    // Spec 2026-12-07c/11 decision 4: this frame's hook and OS time for the slow-frame line's "ours" (frame, next).
    let os_ns = frame_ns[HookSlot::OsAsk as usize];
    FRAME_HOOKS_NS.store(frame_ns.iter().sum::<u64>().saturating_sub(os_ns), Ordering::Relaxed);
    FRAME_OS_NS.store(os_ns, Ordering::Relaxed);
    let took = w.last_frame.replace(now).map(|last| now - last);
    if !in_session {
        // Out of a session nothing is said; the window starts again.
        let _ = HOOKS.take_window();
        w.window_start = None;
        w.long_in_window = 0;
        w.long.clear();
        return;
    }
    if let Some(took) = took
        && took >= STALL
    {
        w.long_in_window += 1;
        if w.long.len() < LONG_FRAMES_KEPT {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            w.long.push(LongFrame::of(crate::forward::utc_clock_text(since), took, &frame_ns));
        }
    }
    let start = *w.window_start.get_or_insert(now);
    if now - start < WINDOW {
        return;
    }
    w.window_start = Some(now);
    let stats = HOOKS.take_window();
    let long_frames = std::mem::take(&mut w.long_in_window);
    // With `net_watch` off there is no slow-frame line: the frames' tails go into this line.
    let tails: String = if crate::solo_rules::live_net_watch() { String::new() } else { w.long.drain(..).map(|f| f.tail()).collect() };
    drop(w);
    if let Some(line) = hooks_line(&stats, long_frames, &tails)
        && hook_steady_due(long_frames, now)
        && hook_take_line(hook_line_cap(long_frames))
    {
        log::info!("{line}");
    }
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (`log_budgets`): a window line with only the
/// slots' time (989 lines, 465 KB on build 24's host) is written every 30 s; a window with a long frame always.
static HOOK_STEADY: Mutex<Option<(Instant, unseamless_core::log_budget::Steady)>> = Mutex::new(None);

/// Whether this window's line is due (game thread; a busy lock writes it).
fn hook_steady_due(long_frames: u32, now: Instant) -> bool {
    if !crate::solo_rules::live_log_budgets() {
        return true;
    }
    let Ok(mut g) = HOOK_STEADY.try_lock() else { return true };
    let (origin, steady) = g.get_or_insert_with(|| (now, Default::default()));
    hook_line_due(long_frames, steady, now.saturating_duration_since(*origin).as_secs_f64())
}

/// The window line's gate (pure): a long frame always writes; the slots' time alone every 30 s.
fn hook_line_due(long_frames: u32, steady: &mut unseamless_core::log_budget::Steady, now: f64) -> bool {
    long_frames > 0 || steady.due(0, now, unseamless_core::log_budget::STEADY_SECS)
}

/// Which cap a window line counts against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HookCap {
    /// A long frame happened in the window.
    Long,
    /// Only a slot's time.
    Slots,
}

/// The cap of a window line with `long_frames` frames of 250 ms or more (pure).
fn hook_line_cap(long_frames: u32) -> HookCap {
    if long_frames > 0 { HookCap::Long } else { HookCap::Slots }
}

/// The long frames kept since the last call, as the slow-frame line's tails (game thread).
fn take_long_frames() -> String {
    HOOK_WINDOW.try_lock().map(|mut w| w.long.drain(..).map(|f| f.tail()).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-08/14 decision 1: the slot-only hook lines every 30 s; a long frame's line always.
    #[test]
    fn slot_only_hook_lines_every_30_s() {
        let mut s = unseamless_core::log_budget::Steady::default();
        assert!(hook_line_due(0, &mut s, 0.0));
        assert!(!hook_line_due(0, &mut s, 2.0));
        assert!(hook_line_due(1, &mut s, 4.0), "a long frame");
        assert!(!hook_line_due(0, &mut s, 28.0));
        assert!(hook_line_due(0, &mut s, 30.0));
    }

    /// Spec 2026-12-07b/04 item 1: each slot sums its calls, time and longest call per window; the frame's time is kept
    /// apart and taken per frame; a taken window starts over.
    #[test]
    fn hook_time_sums_per_window() {
        let c = HookCounters::new();
        c.add(HookSlot::CharType, 400);
        c.add(HookSlot::CharType, 1_600);
        c.add(HookSlot::OsAsk, 11_600_000);
        let frame = c.take_frame();
        assert_eq!(frame[HookSlot::CharType as usize], 2_000);
        assert_eq!(frame[HookSlot::OsAsk as usize], 11_600_000);
        assert_eq!(c.take_frame(), [0; HOOK_SLOTS], "the frame starts over");
        c.add(HookSlot::CharType, 1_000);
        let w = c.take_window();
        assert_eq!(w[HookSlot::CharType as usize], SlotStats { calls: 3, total_ns: 3_000, max_ns: 1_600 });
        assert_eq!(w[HookSlot::OsAsk as usize], SlotStats { calls: 1, total_ns: 11_600_000, max_ns: 11_600_000 });
        assert_eq!(w[HookSlot::TraceSend as usize], SlotStats::default());
        assert_eq!(c.take_window(), [SlotStats::default(); HOOK_SLOTS], "the window starts over");
        assert_eq!(HookSlot::ALL.len(), HOOK_SLOTS);
        for (i, slot) in HookSlot::ALL.iter().enumerate() {
            assert_eq!(*slot as usize, i);
        }
    }

    /// Spec 2026-12-07b/04 item 1: a long frame's tail names the hooks' total and the slot that took most of it.
    #[test]
    fn a_long_frame_names_its_largest_slot() {
        let mut frame = [0u64; HOOK_SLOTS];
        frame[HookSlot::CharType as usize] = 3_200_000;
        frame[HookSlot::MultiplayState as usize] = 900_000;
        frame[HookSlot::OsAsk as usize] = 11_600_000;
        assert_eq!(largest_slot(&frame), Some((HookSlot::OsAsk, 11_600_000)));
        let f = LongFrame::of("05:50:00.125".to_string(), Duration::from_millis(431), &frame);
        assert_eq!(f.tail(), "; the hooks took 15700 µs of the 431 ms frame at 05:50:00.125 (most: OS memory asks)");
        let quiet = LongFrame::of("05:50:07.000".to_string(), Duration::from_millis(412), &[0; HOOK_SLOTS]);
        assert_eq!(largest_slot(&[0; HOOK_SLOTS]), None);
        assert_eq!(quiet.tail(), "; the hooks took 0 µs of the 412 ms frame at 05:50:07.000 (most: none)");
    }

    /// Spec 2026-12-07b/04 item 1: no window line while every slot stays at 2 ms or less and no long frame happened;
    /// one past it lists every slot that was called.
    #[test]
    fn no_timing_line_below_the_threshold() {
        let mut stats = [SlotStats::default(); HOOK_SLOTS];
        stats[HookSlot::CharType as usize] = SlotStats { calls: 17_000, total_ns: 2_000_000, max_ns: 3_000 };
        stats[HookSlot::TraceRead as usize] = SlotStats { calls: 240, total_ns: 120_000, max_ns: 900 };
        assert_eq!(hooks_line(&stats, 0, ""), None, "2 ms exactly is not past it");
        stats[HookSlot::CharType as usize].total_ns = 2_001_000;
        assert_eq!(
            hooks_line(&stats, 0, "").as_deref(),
            Some(
                "net_watch: hooks over 2 s — condition 'character type' 17000 calls 2001 µs (max 3.0 µs); session read 240 calls 120 µs (max 0.9 µs)"
            )
        );
        // A long frame writes the line whatever the slots took.
        let quiet = [SlotStats::default(); HOOK_SLOTS];
        assert_eq!(
            hooks_line(&quiet, 2, "; tail").as_deref(),
            Some("net_watch: hooks over 2 s — no calls; 2 frame(s) of 250 ms or more in it; tail")
        );
    }

    /// Review of spec 2026-12-07b/04 item 1: a window whose long frames came in a cutscene (no slow-frame line) writes
    /// them in a line of their own; none, no line.
    #[test]
    fn a_cutscene_long_frame_still_gets_its_share() {
        assert_eq!(slow_note(0, Duration::ZERO, 1, 2.0), None, "a cutscene-only window has no slow-frame line");
        let tail = LongFrame::of("05:52:05.500".to_string(), Duration::from_millis(430), &[0; HOOK_SLOTS]).tail();
        assert_eq!(
            cutscene_long_note(&tail).as_deref(),
            Some(
                "net: this game's frames of 250 ms or more during a cutscene; the hooks took 0 µs of the 430 ms frame at 05:52:05.500 (most: none)"
            )
        );
        assert_eq!(cutscene_long_note(""), None);
    }

    /// Review of spec 2026-12-07b/04 item 1: a window with a long frame counts against its own cap, so the slot-only
    /// lines cannot use up the stalls' lines.
    #[test]
    fn a_long_frame_window_has_its_own_cap() {
        assert_eq!(hook_line_cap(0), HookCap::Slots);
        assert_eq!(hook_line_cap(1), HookCap::Long);
        let slots = AtomicU32::new(HOOK_LINES_MAX);
        let long = AtomicU32::new(0);
        assert!(!crate::door_watch::take_line(&slots, HOOK_LINES_MAX, "test"), "the slot-only cap is used up");
        assert!(crate::door_watch::take_line(&long, HOOK_LONG_LINES_MAX, "test"), "a long frame's line is still written");
    }

    /// Review of spec 2026-12-07b/04 item 1: a hook with a part before the original counts once with both parts.
    #[test]
    fn a_two_part_hook_counts_once_with_both_parts() {
        HOOK_TIMING_ON.store(true, Ordering::Relaxed);
        let before = Some(Duration::from_millis(5));
        drop(HookTimer::start_with(HookSlot::GraceUsable, before));
        HOOK_TIMING_ON.store(false, Ordering::Relaxed);
        let w = HOOKS.take_window();
        let _ = HOOKS.take_frame();
        let s = w[HookSlot::GraceUsable as usize];
        assert_eq!(s.calls, 1);
        assert!(s.total_ns >= 5_000_000, "the part before the original is in: {}", s.total_ns);
        assert_eq!(hook_part(None), None, "with hook_timing off no clock is read");
    }

    #[test]
    fn the_slow_frame_line_names_our_own_frames() {
        assert_eq!(
            ours_note(2, 1, Duration::from_micros(6_400)),
            "; ours over 4 ms in 2 frame(s) (1 of the slow ones), longest 6.4 ms"
        );
        assert_eq!(ours_note(0, 0, Duration::ZERO), "; ours over 4 ms in 0 frame(s) (0 of the slow ones), longest 0.0 ms");
    }

    #[test]
    fn the_gaps_around_a_reset_keep_the_hole_through_the_slow_ticks_after_it() {
        // A 220 ms hole just after a reset at 10 s, then 5 s of 33 ms ticks (the settle time after a reset): kept.
        let mut b = GapBuckets::new();
        b.note(10_200, 220);
        for i in 0..150u64 {
            b.note(10_233 + i * 33, 33);
        }
        assert_eq!(b.longest(5_000, 15_200), 220);
        // A gap that ended in the second of the window's start counts; one a second before it does not.
        b.note(4_100, 300);
        assert_eq!(b.longest(4_900, 15_200), 300);
        assert_eq!(b.longest(5_000, 15_200), 220);
        // The ring holds 16 s: second 20 takes second 4's slot, and second 4 is never read as second 20.
        b.note(20_500, 40);
        assert_eq!(b.longest(4_000, 4_999), 0);
        assert_eq!(b.longest(16_000, 20_999), 40);
        assert_eq!(GapBuckets::new().longest(0, 100_000), 0);
        // The gap still open at the line's time.
        assert_eq!(open_gap(Some(9_500), 15_000), 5_500);
        assert_eq!(open_gap(Some(20_000), 15_000), 0);
        assert_eq!(open_gap(None, 15_000), 0);
    }

    #[test]
    fn each_network_manager_has_its_own_tick_gaps() {
        let mut t = Ticks { last: [(0, 0); 4], gaps: GapBuckets::new(), hooked: true };
        // Two managers ticking 33 ms apart each, interleaved: their gaps stay 33 ms.
        for i in 0..10u64 {
            t.note(0xA000, 1_000 + i * 33);
            t.note(0xB000, 1_010 + i * 33);
        }
        assert_eq!(t.gaps.longest(0, 2_000), 33);
        // One stalls 250 ms: seen, although the other kept ticking.
        t.note(0xB000, 1_010 + 9 * 33 + 250);
        assert_eq!(t.gaps.longest(0, 2_000), 250);
        assert_eq!(t.latest(), Some(1_010 + 9 * 33 + 250));
        // A null manager is ignored; after forget, the first tick has no gap.
        t.note(0, 5_000);
        t.forget();
        t.note(0xA000, 9_000);
        assert_eq!(t.gaps.longest(5_000, 9_999), 0);
    }

    #[test]
    fn only_the_game_threads_module_ticks_count_as_ours() {
        // The co-op thread's step (a Steam lobby call) is not this frame's time; a game-thread module tick is.
        let started = Instant::now().checked_sub(Duration::from_millis(10)).unwrap_or_else(Instant::now);
        let before = OURS_MICROS.load(Ordering::Relaxed);
        step_took("the game lobby exchange", "the co-op thread", started);
        assert_eq!(OURS_MICROS.load(Ordering::Relaxed), before);
        game_step_took("door_watch", started);
        assert!(OURS_MICROS.load(Ordering::Relaxed) >= before + 10_000);
    }

    #[test]
    fn the_clock_kinds_are_new() {
        assert_eq!((KIND_TIME_PING, KIND_TIME_PONG), (36, 37));
        for used in [KIND_LOADING, crate::cutscene_watch::KIND_SCENE_END, crate::session_flow::KIND_SESSION] {
            assert!(used != KIND_TIME_PING && used != KIND_TIME_PONG);
        }
    }

    #[test]
    fn slow_frames_of_a_cutscene_are_counted_apart() {
        let ms = Duration::from_millis;
        assert_eq!(slow_note(0, ms(0), 60, 2.0), None, "only cutscene frames: no note");
        assert_eq!(
            slow_note(3, ms(1136), 0, 2.0).as_deref(),
            Some("net: this game had 3 frame(s) of 25 ms or more outside cutscenes in the last 2.0 s, the longest 1136 ms")
        );
        assert_eq!(
            slow_note(1, ms(40), 58, 2.0).as_deref(),
            Some("net: this game had 1 frame(s) of 25 ms or more outside cutscenes in the last 2.0 s, the longest 40 ms; 58 more during a cutscene")
        );
    }

    #[test]
    fn only_a_step_over_50_ms_is_named() {
        assert!(!step_is_slow(Duration::from_millis(3)));
        assert!(!step_is_slow(Duration::from_millis(50)));
        assert!(step_is_slow(Duration::from_millis(51)));
        assert!(step_is_slow(Duration::from_millis(1136)));
    }

    /// A stand-in image base, and the five objects of a whole chain.
    const IMAGE: usize = 0x7ff6_1000_0000;
    const MAN: usize = 0x1000_0000;
    const CONTAINER: usize = 0x2000_0000;
    const HOLDER: usize = 0x3000_0000;
    const WRAPPER: usize = 0x4000_0000;
    const MGR: usize = 0x5000_0000;

    /// Where each link's value is read from, in the chain's order, and the value of a whole chain.
    fn links() -> [(Link, usize, usize); 7] {
        [
            (Link::SessionManager, IMAGE + NET_SESSION_MAN, MAN),
            (Link::Container, MAN + NET_SESSION_SUB + 0x18, CONTAINER),
            (Link::Holder, CONTAINER + 0x708, HOLDER),
            (Link::Wrapper, HOLDER + 0x10, WRAPPER),
            (Link::WrapperVtable, WRAPPER, IMAGE + NET_WRAPPER_VTABLE),
            (Link::ThreadManager, WRAPPER + 8, MGR),
            (Link::ThreadManagerVtable, MGR, IMAGE + NET_THREAD_VTABLE),
        ]
    }

    fn chain() -> HashMap<usize, usize> {
        links().iter().map(|(_, at, value)| (*at, *value)).collect()
    }

    /// The walk over a fake memory map (a missing key reads 0).
    fn walk(memory: &HashMap<usize, usize>) -> Result<usize, Link> {
        net_manager(&|a| memory.get(&a).copied().unwrap_or(0), IMAGE)
    }

    #[test]
    fn the_chain_reaches_the_manager_without_the_bring_up_state() {
        let memory = chain();
        let read = |a: usize| {
            assert_ne!(a, MAN + NET_SESSION_SUB + 0x10, "the bring-up state is not part of the chain");
            memory.get(&a).copied().unwrap_or(0)
        };
        assert_eq!(net_manager(&read, IMAGE), Ok(MGR));
    }

    #[test]
    fn each_missing_link_is_named() {
        let texts =
            ["session manager", "container", "holder", "wrapper", "wrapper vtable", "thread manager", "thread manager vtable"];
        for ((link, at, _), text) in links().into_iter().zip(texts) {
            let mut memory = chain();
            memory.remove(&at);
            assert_eq!(walk(&memory), Err(link));
            assert_eq!(link.text(), text);
        }
        // Another object's vtable is not the one either.
        let mut memory = chain();
        memory.insert(WRAPPER, IMAGE + NET_THREAD_VTABLE);
        assert_eq!(walk(&memory), Err(Link::WrapperVtable));
        let mut memory = chain();
        memory.insert(MGR, IMAGE + NET_WRAPPER_VTABLE);
        assert_eq!(walk(&memory), Err(Link::ThreadManagerVtable));
        assert_eq!(walk(&chain()), Ok(MGR));
    }

    #[test]
    fn a_small_or_unaligned_pointer_stops_the_walk() {
        let pointers = [Link::SessionManager, Link::Container, Link::Holder, Link::Wrapper, Link::ThreadManager];
        for (link, at, _) in links().into_iter().filter(|(l, _, _)| pointers.contains(l)) {
            for bad in [0xFFFFusize, 0x6000_0004] {
                let mut memory = chain();
                memory.insert(at, bad);
                assert_eq!(walk(&memory), Err(link), "{bad:#x} at the {}", link.text());
            }
        }
    }

    #[test]
    fn settled_needs_ingame_two_players_no_load_no_join_and_their_characters() {
        assert_eq!(unsettled(true, 6, 2, false, false, false, 1), None);
        assert_eq!(unsettled(false, 6, 2, false, false, false, 1), Some("this game is not in a session"));
        assert_eq!(unsettled(true, 7, 2, false, false, false, 1), Some("a join or a reload is running"));
        assert_eq!(unsettled(true, 6, 1, false, false, false, 1), Some("no other player is in the session"));
        assert_eq!(unsettled(true, 6, 2, true, false, false, 1), Some("this game is loading"));
        assert_eq!(unsettled(true, 6, 2, false, true, false, 1), Some("an instant join is running"));
        assert_eq!(unsettled(true, 6, 2, false, false, false, 0), Some("another player's character is not in this game"));
        assert_eq!(unsettled(true, 6, 3, false, false, false, 1), Some("another player's character is not in this game"));
        // The first reason that holds is the one named.
        assert_eq!(unsettled(false, 3, 0, true, true, false, 0), Some("this game is not in a session"));
        assert_eq!(unsettled(true, 6, 2, true, true, false, 0), Some("this game is loading"));
        // No overflow: more characters than players reads as settled.
        assert_eq!(unsettled(true, 6, 2, false, false, false, usize::MAX), None);
        // 2026-12-05: another player's load (its word arrived, its "finished" word not yet) keeps 33 ms, though its
        // character stays in this game's player set (build 19: Active through the guest's whole death reload).
        assert_eq!(unsettled(true, 6, 2, false, false, true, 1), Some("another player is loading"));
        // After a join and this game's own load, before the player-set walk.
        assert_eq!(unsettled(true, 6, 2, true, false, true, 1), Some("this game is loading"));
        assert_eq!(unsettled(true, 6, 2, false, true, true, 1), Some("an instant join is running"));
        assert_eq!(unsettled(true, 6, 2, false, false, true, 0), Some("another player is loading"));
    }

    #[test]
    fn a_partner_load_ends_with_its_word_or_after_30_s() {
        let t0 = Instant::now();
        let mut loads = HashMap::new();
        assert_eq!(partner_loads_due(&mut loads, t0), (false, vec![]), "nobody loading");
        loads.insert(7u64, t0);
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_millis(4_500)), (true, vec![]), "a 4.5 s death reload");
        // Its "finished loading" word (or its session goodbye) removes it (partner_loaded).
        loads.remove(&7);
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_secs(5)), (false, vec![]));
        // A lost "finished" word: counted as done at 30 s, once.
        loads.insert(7, t0);
        loads.insert(9, t0 + Duration::from_secs(20));
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_millis(29_999)), (true, vec![]));
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_secs(30)), (true, vec![7]), "the older word dropped");
        assert!(!loads.contains_key(&7) && loads.contains_key(&9));
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_secs(50)), (false, vec![9]));
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_secs(60)), (false, vec![]));
        // An instant from before the word (a clock read earlier) is not an overflow.
        loads.insert(3, t0 + Duration::from_secs(70));
        assert_eq!(partner_loads_due(&mut loads, t0 + Duration::from_secs(69)), (true, vec![]));
    }

    /// Spec 03's load pause reads every held word with its age, lowest Steam id first; nothing expires here (review
    /// 2026-12-07: the 30 s expiry let 60 messages a second reach a game still loading).
    #[test]
    fn held_load_words_keep_their_age_past_thirty_seconds() {
        let t0 = Instant::now();
        let mut loads = HashMap::new();
        assert!(held_ages(&loads, t0).is_empty());
        loads.insert(7u64, t0 + Duration::from_secs(10));
        loads.insert(3u64, t0);
        assert_eq!(held_ages(&loads, t0 + Duration::from_secs(11)), [(3, 11_000), (7, 1_000)]);
        assert_eq!(held_ages(&loads, t0 + Duration::from_secs(45)), [(3, 45_000), (7, 35_000)]);
        // A clock read from before the word is age 0, not an overflow.
        assert_eq!(held_ages(&loads, t0), [(3, 0), (7, 0)]);
        assert_eq!(loads.len(), 2, "nothing is dropped by the read");
    }

    #[test]
    fn an_expired_load_word_of_a_player_who_left_logs_nothing() {
        // 7 is still in the roster (its "finished" word was lost): one line. 9 left mid-load: none.
        assert_eq!(lost_load_words(&[7, 9], &[7]), 1);
        assert_eq!(lost_load_words(&[9], &[7]), 0);
        assert_eq!(lost_load_words(&[9], &[]), 0, "the roster could not be read: no line");
        assert_eq!(lost_load_words(&[], &[7]), 0);
    }

    #[test]
    fn the_pool_close_line_names_the_pool_and_the_moment() {
        let text = pool_close_text(0x1234_0000, Some((false, 1024, 512)), "Client", "playing (0x401)");
        assert!(text.contains("(0x12340000)"), "{text}");
        assert!(text.contains("pool set, free list empty, 512 chunks of 1024 B; lobby Client, cutscene playing (0x401)"), "{text}");
        let text = pool_close_text(0x1234_0000, Some((true, 64, 8)), "Host", "idle (0x0)");
        assert!(text.contains("free list not empty"), "{text}");
        let text = pool_close_text(0x1234_0000, None, "unknown", "unknown");
        assert!(text.contains("(pool null; lobby unknown"), "{text}");
    }

    #[test]
    fn the_progress_kind_for_a_load_start_is_free() {
        let others = [
            crate::show_players::KIND_LOADED,
            crate::follow_host::KIND_MOVED,
            crate::session_flow::KIND_SESSION,
            crate::spectate_items::KIND_ITEMS,
            crate::respawn_target::KIND_SPOT,
            crate::spectate_hud::KIND_WATCHING,
            unseamless_core::protocol::progress_kind::GRACE,
        ];
        assert_eq!(KIND_LOADING, 32);
        assert!(!others.contains(&KIND_LOADING));
    }

    #[test]
    fn the_fast_period_needs_the_switch_and_ten_settled_seconds() {
        assert_eq!(wanted_period(false, Some(Duration::from_secs(11)), false), NET_TICK_VANILLA);
        assert_eq!(wanted_period(true, None, false), NET_TICK_VANILLA);
        assert_eq!(wanted_period(true, Some(Duration::from_millis(9_900)), false), NET_TICK_VANILLA);
        assert_eq!(wanted_period(true, Some(Duration::from_secs(10)), false), NET_TICK_MS);
        assert_eq!((NET_TICK_VANILLA, NET_TICK_MS), (33, 8));
    }

    /// The reset 2-3 s after a guest's rejoin (the four drops after Godrick): the session is not settled, the tick is short.
    #[test]
    fn a_reset_runs_on_the_short_tick() {
        assert!(reset_fast(true, true, 6, 2, Some(0)));
        assert_eq!(wanted_period(true, None, true), NET_TICK_MS);
        assert_eq!(wanted_period(true, Some(Duration::from_secs(2)), true), NET_TICK_MS);
        // Not with its switch off, out of a session, during the bring-up, or alone; quick_net_tick off keeps 33.
        assert!(!reset_fast(false, true, 6, 2, Some(0)));
        assert!(!reset_fast(true, false, 6, 2, Some(0)));
        assert!(!reset_fast(true, true, 5, 2, Some(0)));
        assert!(!reset_fast(true, true, 6, 1, Some(0)));
        assert_eq!(wanted_period(false, None, true), NET_TICK_VANILLA);
    }

    #[test]
    fn the_window_ends_after_3_s() {
        assert!(reset_fast(true, true, 6, 2, Some(2_999)));
        assert!(!reset_fast(true, true, 6, 2, Some(3_000)));
        assert!(!reset_fast(true, true, 6, 2, None));
    }

    #[test]
    fn only_33_and_8_are_ever_replaced() {
        assert_eq!(period_step(33, 8), Step::Write);
        assert_eq!(period_step(8, 33), Step::Write);
        assert_eq!(period_step(8, 8), Step::Same);
        assert_eq!(period_step(33, 33), Step::Same);
        assert_eq!(period_step(16, 8), Step::Foreign);
        assert_eq!(period_step(0, 33), Step::Foreign);
    }

    #[test]
    fn only_a_manager_inside_the_image_is_put_back() {
        let (base, size) = (IMAGE, 0x500_0000usize);
        assert!(!in_image(base - 8, base, size));
        assert!(in_image(base, base, size));
        // The last address whose period field (+0x6C, 4 bytes) still fits, and one past it.
        assert!(in_image(base + size - 0x70, base, size));
        assert!(!in_image(base + size - 0x70 + 1, base, size));
        assert!(!in_image(base + 0x1000, base, 0));
        assert!(!in_image(usize::MAX - 4, base, size));
    }

    #[test]
    fn the_put_back_names_which_case_held() {
        let unread = || -> bool { panic!("the vtable of a manager outside the image is not read") };
        let no_period = || -> u32 { panic!("the period is read only behind the thread manager's vtable") };
        assert_eq!(put_back_case(false, unread, no_period), PutBack::Outside);
        assert_eq!(put_back_case(true, || false, no_period), PutBack::Replaced);
        assert_eq!(put_back_case(true, || true, || NET_TICK_MS), PutBack::Write);
        // The game wrote its own period back before this mod came to it: nothing is written.
        assert_eq!(put_back_case(true, || true, || NET_TICK_VANILLA), PutBack::Reads(33));
        assert_eq!(put_back_case(true, || true, || 16), PutBack::Reads(16));
    }

    #[test]
    fn a_host_waits_for_the_world_reset_of_each_guests_join() {
        // The host's own entry is not a join.
        assert_eq!(joins_open(0, 0, 1, false), 0);
        // A guest joins: open until the world reset the host runs for it.
        assert_eq!(joins_open(0, 1, 2, false), 1);
        assert_eq!(joins_open(1, 2, 2, false), 1);
        assert_eq!(joins_open(1, 2, 2, true), 0);
        // A world reset with no join open, and one in the frame of another guest's arrival.
        assert_eq!(joins_open(0, 2, 2, true), 0);
        assert_eq!(joins_open(1, 2, 3, true), 1);
        // Two guests at once; a guest that leaves during its join closes it.
        assert_eq!(joins_open(0, 1, 3, false), 2);
        assert_eq!(joins_open(2, 3, 2, false), 1);
        assert_eq!(joins_open(1, 2, 1, false), 0);
        assert_eq!(joins_open(usize::MAX, 1, usize::MAX, false), usize::MAX - 1);
        // The wait covers the guest's whole block wait, so the reset cannot come after it by the guest's clock.
        assert!(NET_JOIN_WAIT > crate::instant_join::BLOCKS_MAX);
        // An open join reads as a join that is running.
        assert_eq!(unsettled(true, 6, 2, false, joins_open(0, 1, 2, false) > 0, false, 1), Some("an instant join is running"));
    }

    #[test]
    fn a_line_budget_fills_again_and_is_not_shared() {
        let start = Instant::now();
        let (mut loads, mut session) = (Lines::default(), Lines::default());
        // Two lines per load: twenty loads use the window up, the twenty-first is not logged.
        for n in 1..=NET_TICK_LOG_MAX {
            assert_eq!(loads.take(start + Duration::from_secs(u64::from(n))), n);
        }
        assert!(loads.take(start + Duration::from_secs(100)) > NET_TICK_LOG_MAX);
        // The session's own lines have their own budget: the loads did not use it.
        assert_eq!(session.take(start + Duration::from_secs(100)), 1);
        // A window starts at its first line (1 s) and the budget is whole again once it is over.
        assert!(loads.take(start + NET_LOG_WINDOW) > NET_TICK_LOG_MAX);
        assert_eq!(loads.take(start + Duration::from_secs(1) + NET_LOG_WINDOW), 1);
        assert_eq!(loads.take(start + Duration::from_secs(2) + NET_LOG_WINDOW), 2);
    }

    #[test]
    fn a_kill_elsewhere_is_named_with_the_reset_age() {
        let ms = Duration::from_millis;
        let t = Instant::now();
        let mut w = KillWatch::new();
        w.reset(t);
        // The other player's kill: the flag comes on, no runes here.
        assert_eq!(w.flag(1_041_370_340, 90_005_300, t + ms(1200)), None);
        assert!(w.due(t + ms(1500)).is_empty(), "not judged before its second is over");
        let due = w.due(t + ms(2300));
        assert_eq!(due, vec![Unshared { flag: 1_041_370_340, event: 90_005_300, reset_before: Some(ms(1200)) }]);
        assert!(unshared_text(&due[0]).contains("ran 1.2 s before"));
        assert!(w.due(t + ms(5000)).is_empty(), "said once");
        // This game's own kill: runes just after the flag pair with it.
        w.flag(1_041_370_341, 90_005_300, t + ms(6000));
        w.kill(t + ms(6400));
        assert!(w.due(t + ms(7100)).is_empty());
        // Runes just before the flag pair too.
        w.kill(t + ms(8000));
        w.flag(1_041_370_342, 90_005_300, t + ms(8300));
        assert!(w.due(t + ms(9400)).is_empty());
    }

    #[test]
    fn an_event_setting_a_flag_right_after_a_kill_is_learned() {
        let ms = Duration::from_millis;
        let t = Instant::now();
        let mut w = KillWatch::new();
        // Another event's flag with no kill near: not kept, not learned.
        assert_eq!(w.flag(1_040_000_001, 12_345, t), None);
        assert!(w.due(t + ms(3000)).is_empty());
        w.kill(t + ms(4000));
        assert_eq!(w.flag(1_040_000_002, 12_345, t + ms(4100)), Some(12_345));
        assert_eq!(w.flag(1_040_000_003, 12_345, t + ms(4150)), None, "learned once, then kept");
        // An unknown event (0) is never learned, only counted.
        assert_eq!(w.flag(1_040_000_004, 0, t + ms(4100)), None);
        assert_eq!(w.unread, 1);
        // No reset seen: said so.
        let due = w.due(t + ms(9000));
        assert_eq!(due.len(), 0, "the kill at 4.0 s pairs with the flag at 4.15 s");
        w.flag(1_040_000_005, 12_345, t + ms(20_000));
        let due = w.due(t + ms(22_000));
        assert_eq!(due.len(), 1);
        assert!(unshared_text(&due[0]).contains("no world reset"));
    }

    /// Spec 13 item 5 (review): a flag whose event could not be read is neither kept nor lost silently: it is counted,
    /// and the count is said at most once a minute.
    #[test]
    fn a_flag_whose_event_was_not_read_is_counted() {
        let s = Duration::from_secs;
        let t = Instant::now();
        let mut w = KillWatch::new();
        assert_eq!(w.unread_due(t), None, "nothing to say");
        w.flag(1_041_370_340, 0, t);
        w.flag(1_041_370_341, 0, t);
        assert!(w.flags.is_empty(), "not kept: its event is not known");
        assert!(w.due(t + s(2)).is_empty());
        assert_eq!(w.unread_due(t + s(1)), Some(2));
        w.flag(1_041_370_342, 0, t + s(2));
        assert_eq!(w.unread_due(t + s(30)), None, "once a minute at most");
        assert_eq!(w.unread_due(t + s(61)), Some(1));
        assert_eq!(w.unread_due(t + s(200)), None, "the count started over");
    }

    const RUNNING: GuardCtx = GuardCtx { protocol: unseamless_core::boss_clear::PROTOCOL_RUNNING, loading: false, cutscene: false };

    /// A steady 0x01 read note at `last` (60 a second, 3 steady windows).
    fn steady(peer: u64, last: Instant) -> NoteView {
        NoteView { peer, kind: 0x01, last, per_s: 60.0, steady: unseamless_core::boss_clear::STEADY_WINDOWS }
    }

    /// Member 7's packets at 60 a second in a window from `from` to `now`, the last packet just now.
    fn flowing(from: Instant, now: Instant) -> HashMap<u64, MemberLink> {
        HashMap::from([(7, MemberLink { window: Some((60.0, from, now)), last_packet: Some(now), loading: false, load_end: None })])
    }

    /// A book that has seen member 7 since `t` (the first pass of the session).
    fn joined_at(t: Instant) -> GuardBook {
        let mut book = GuardBook::default();
        assert!(guard_pass(&mut book, &[], &HashMap::new(), &[7], t, RUNNING).is_empty());
        book
    }

    /// A member's steady per-frame type is watched, warned about after 3 s unread while its packets arrive, re-armed
    /// once, and a read ends the episode; a member that left is forgotten.
    #[test]
    fn the_guard_warns_then_rearms_a_watched_type_once() {
        use unseamless_core::boss_clear::Guard;
        let t = Instant::now();
        let ms = |n: u64| Duration::from_millis(n);
        let read = t + ms(100);
        let mut book = joined_at(t);
        let notes = [steady(7, read), NoteView { peer: 7, kind: 0x18, last: read, per_s: 0.5, steady: 0 }];
        let step = |book: &mut GuardBook, at: u64| {
            let now = t + ms(at);
            guard_pass(book, &notes, &flowing(read + ms(1), now), &[7], now, RUNNING)
        };
        let acts = step(&mut book, 600);
        assert_eq!(acts.len(), 1, "only the steady per-frame type is watched");
        assert_eq!((acts[0].kind, acts[0].guard), (0x01, Guard::Nothing));
        assert_eq!(step(&mut book, 2_600)[0].guard, Guard::Nothing);
        let warn = step(&mut book, 3_100)[0];
        assert_eq!((warn.guard, warn.in_rate), (Guard::Warn, Some(60.0)), "the warning carries the packets-in rate");
        assert_eq!(step(&mut book, 3_600)[0].guard, Guard::Rearm);
        assert_eq!(step(&mut book, 4_100)[0].guard, Guard::Nothing, "one re-arm an episode");
        assert_eq!(step(&mut book, 9_100)[0].guard, Guard::Nothing, "no discard (R5 not cleared)");
        // A read ends the episode; the next one warns again.
        let read2 = t + ms(9_100);
        let later = [steady(7, read2)];
        let now = t + ms(9_600);
        assert_eq!(guard_pass(&mut book, &later, &flowing(read2, now), &[7], now, RUNNING)[0].guard, Guard::Nothing);
        let now = t + ms(12_200);
        assert_eq!(guard_pass(&mut book, &later, &flowing(read2, now), &[7], now, RUNNING)[0].guard, Guard::Warn);
        // The member left: forgotten.
        assert!(guard_pass(&mut book, &later, &HashMap::new(), &[], now, RUNNING).is_empty());
        assert!(book.watched.is_empty() && book.joined.is_empty());
    }

    /// No step while the member's packets do not arrive, during a load or a cutscene, or outside a running session.
    #[test]
    fn the_guard_rests_without_packets_in_a_load_or_a_cutscene() {
        use unseamless_core::boss_clear::Guard;
        let t = Instant::now();
        let read = t + Duration::from_millis(100);
        let notes = [steady(7, read)];
        let at = t + Duration::from_secs(10);
        for (ctx, arriving) in [
            (RUNNING, false),
            (GuardCtx { loading: true, ..RUNNING }, true),
            (GuardCtx { cutscene: true, ..RUNNING }, true),
            (GuardCtx { protocol: 3, ..RUNNING }, true),
        ] {
            let mut book = joined_at(t);
            let links = if arriving { flowing(read, at) } else { HashMap::new() };
            let acts = guard_pass(&mut book, &notes, &links, &[7], at, ctx);
            assert_eq!(acts[0].guard, Guard::Nothing, "{ctx:?} arriving {arriving}");
        }
        // The estimate: 60 a second for 9.9 s over 2048 chunks.
        let mut book = joined_at(t);
        let acts = guard_pass(&mut book, &notes, &flowing(read, at), &[7], at, RUNNING);
        assert!((acts[0].pool_use.unwrap() - 594.0 / 2048.0).abs() < 1e-3);
    }

    /// Review of the guard: a burst read at 60 a second for 2 s, then silence (0x02's cycle, the 0x0e death spam, or a
    /// single 0x01 burst) is never watched, so it never warns or re-arms.
    #[test]
    fn a_burst_then_silence_is_never_watched() {
        let t = Instant::now();
        let read = t + Duration::from_millis(100);
        let mut book = joined_at(t);
        let notes = [
            NoteView { peer: 7, kind: 0x01, last: read, per_s: 60.0, steady: 1 },
            NoteView { peer: 7, kind: 0x02, last: read, per_s: 120.0, steady: 0 },
            NoteView { peer: 7, kind: 0x0e, last: read, per_s: 62.0, steady: 5 },
        ];
        for s in 1..30 {
            let now = t + Duration::from_secs(s);
            assert!(guard_pass(&mut book, &notes, &flowing(read, now), &[7], now, RUNNING).is_empty(), "{s} s");
        }
    }

    /// A watched type whose next read closes an unsteady window (a trickle) is no longer watched.
    #[test]
    fn a_trickle_ends_the_watch() {
        let t = Instant::now();
        let read = t + Duration::from_millis(100);
        let mut book = joined_at(t);
        let now = t + Duration::from_secs(1);
        assert_eq!(guard_pass(&mut book, &[steady(7, read)], &flowing(read, now), &[7], now, RUNNING).len(), 1);
        let trickle = NoteView { peer: 7, kind: 0x01, last: t + Duration::from_secs(5), per_s: 2.0, steady: 0 };
        let now = t + Duration::from_secs(6);
        assert!(guard_pass(&mut book, &[trickle], &flowing(read, now), &[7], now, RUNNING).is_empty());
    }

    /// Review of the guard: a read note from before the member was seen in this session (an older session, or before
    /// a leave and rejoin) is not this session's: nothing is watched from it.
    #[test]
    fn an_older_sessions_read_is_not_watched() {
        let t = Instant::now();
        let old_read = t;
        let rejoin = t + Duration::from_secs(300);
        let mut book = joined_at(rejoin);
        for s in [1, 4, 10] {
            let now = rejoin + Duration::from_secs(s);
            assert!(guard_pass(&mut book, &[steady(7, old_read)], &flowing(rejoin, now), &[7], now, RUNNING).is_empty());
        }
    }

    /// Review of the guard: the member's own load (its load word, or a load that ended under 10 s ago) and a packets-in
    /// window that began before the last read never count as "its packets arrive".
    #[test]
    fn a_loading_member_is_not_guarded() {
        use unseamless_core::boss_clear::Guard;
        let t = Instant::now();
        let read = t + Duration::from_millis(100);
        let now = t + Duration::from_secs(5);
        let ok = MemberLink { window: Some((60.0, read, now)), last_packet: Some(now), loading: false, load_end: None };
        assert_eq!(arriving(&ok, Some(read), now), Some(60.0));
        assert_eq!(arriving(&MemberLink { loading: true, ..ok }, Some(read), now), None, "its load word runs");
        let just_loaded = MemberLink { load_end: Some(now - Duration::from_secs(9)), ..ok };
        assert_eq!(arriving(&just_loaded, Some(read), now), None, "its load ended 9 s ago");
        let long_ago = MemberLink { load_end: Some(now - Duration::from_secs(11)), ..ok };
        assert_eq!(arriving(&long_ago, Some(read), now), Some(60.0));
        let before = MemberLink { window: Some((60.0, read - Duration::from_millis(500), now)), ..ok };
        assert_eq!(arriving(&before, Some(read), now), None, "the window began before the last read");
        let slow = MemberLink { window: Some((6.0, read, now)), ..ok };
        assert_eq!(arriving(&slow, Some(read), now), None, "6 packets a second");
        let quiet = MemberLink { last_packet: Some(now - Duration::from_secs(2)), ..ok };
        assert_eq!(arriving(&quiet, Some(read), now), None, "no packet for 2 s");
        let stale = MemberLink { window: Some((60.0, read, now - Duration::from_secs(5))), ..ok };
        assert_eq!(arriving(&stale, Some(read), now), None, "the window is 5 s old");
        // In a pass: a loading member is never warned about.
        let mut book = joined_at(t);
        let links = HashMap::from([(7, MemberLink { loading: true, ..ok })]);
        let acts = guard_pass(&mut book, &[steady(7, read)], &links, &[7], now, RUNNING);
        assert_eq!(acts[0].guard, Guard::Nothing);
    }

    /// At most `REARMS_PER_MEMBER` re-arms a member a session; the next episode's re-arm is reported as capped.
    #[test]
    fn re_arms_are_capped_per_member() {
        use unseamless_core::boss_clear::{Guard, REARMS_PER_MEMBER};
        let t = Instant::now();
        let mut book = joined_at(t);
        let mut rearms = 0;
        let mut capped = 0;
        for episode in 0..(REARMS_PER_MEMBER + 2) as u64 {
            let read = t + Duration::from_secs(1 + episode * 20);
            for half in 1..20u64 {
                let now = read + Duration::from_millis(half * 500);
                let acts = guard_pass(&mut book, &[steady(7, read)], &flowing(read, now), &[7], now, RUNNING);
                rearms += acts.iter().filter(|a| a.guard == Guard::Rearm).count();
                capped += acts.iter().filter(|a| a.rearm_capped).count();
            }
        }
        assert_eq!(rearms, REARMS_PER_MEMBER as usize);
        assert_eq!(capped, 2);
    }

    /// Spec 2026-12-07c/11 decision 2 (`log_budgets`): a player's stats line is written the first time, when a band or the
    /// link changes, and otherwise only every 30 s; a rate's small wobble is no change.
    #[test]
    fn stats_only_on_change_or_30_s() {
        let t = Instant::now();
        let link = link_shape(Some(Some(P2PSessionState { active: 1, ..Default::default() })));
        let shape = |in_rate: f32, gap: f32| StatsShape {
            in_rate: rate_band(in_rate),
            out_rate: rate_band(60.0),
            in_gap: gap_band(gap),
            out_gap: gap_band(18.0),
            in_fresh: true,
            link,
        };
        let first = shape(59.9, 34.0);
        assert!(stats_due(None, &first, t), "the first line");
        let last = (first.clone(), t);
        // 59.9 -> 60.5 packets/s and 34 -> 27 ms: the same bands, no line before 30 s.
        assert!(!stats_due(Some(&last), &shape(60.5, 27.0), t + Duration::from_secs(2)));
        assert!(!stats_due(Some(&last), &shape(60.0, 30.0), t + Duration::from_millis(29_999)));
        assert!(stats_due(Some(&last), &shape(60.0, 30.0), t + STATS_EVERY), "30 s since the last line");
        // 30 -> 60 a second (the quick net tick taking hold), a 600 ms hole, a stale last packet, a relay: at once.
        assert!(stats_due(Some(&last), &shape(30.0, 34.0), t + Duration::from_secs(2)));
        assert!(stats_due(Some(&last), &shape(59.9, 600.0), t + Duration::from_secs(2)));
        assert!(stats_due(Some(&last), &StatsShape { in_fresh: false, ..first.clone() }, t + Duration::from_secs(2)));
        let relay = link_shape(Some(Some(P2PSessionState { active: 1, relay: 1, ..Default::default() })));
        assert!(stats_due(Some(&last), &StatsShape { link: relay, ..first.clone() }, t + Duration::from_secs(2)));
        assert_ne!(link_shape(None), link_shape(Some(None)), "no Steam API vs no session");
        assert_eq!((rate_band(0.0), rate_band(0.5), rate_band(30.0), rate_band(60.0), rate_band(80.0)), (0, 1, 3, 4, 5));
        assert_eq!((gap_band(34.0), gap_band(120.0), gap_band(400.0), gap_band(1500.0), gap_band(6500.0)), (0, 1, 2, 3, 4));
        assert_eq!(heartbeat_text(0, 0, 0), "");
        assert_eq!(heartbeat_text(15, 0, 3), " | probe pings since the last line: 15 sent, 0 refused, 3 SYN suppressed");
    }

    /// Spec 2026-12-07c/11 decision 4: with `log_budgets` the slow-frame line's "ours" is ticks and hooks together, and
    /// the longest frame's parts carry their own labels; without hook timing it says the hooks were not timed.
    #[test]
    fn ours_adds_the_hooks_with_their_own_label() {
        let f = OursFrame { ticks: Duration::from_micros(200), hooks_ns: 1_300_000, os_ns: 32_600_000, os_once: false };
        assert_eq!(f.total(), Duration::from_micros(34_100));
        assert_eq!(
            ours_note_split(1, 1, f, true),
            "; ours (module ticks and hooks) over 4 ms in 1 frame(s) (1 of the slow ones), longest 34.1 ms: module ticks 0.2 ms, hooks 1.3 ms, OS queries 32.6 ms"
        );
        assert!(ours_note_split(0, 0, OursFrame::default(), false).contains("hooks not timed"));
        // Spec 2026-12-08/10: with `mirror_cheap_reads` the OS queries are counted once (inside the ticks and hooks).
        let once = OursFrame { ticks: Duration::from_micros(20_200), hooks_ns: 1_300_000, os_ns: 19_600_000, os_once: true };
        assert_eq!(once.total(), Duration::from_micros(21_500));
        assert_eq!(
            ours_note_split(1, 1, once, true),
            "; ours (module ticks and hooks) over 4 ms in 1 frame(s) (1 of the slow ones), longest 21.5 ms: module ticks 20.2 ms, hooks 1.3 ms, of which OS queries 19.6 ms"
        );
        // Build 23's note is unchanged for the switch off.
        assert_eq!(
            ours_note(0, 0, Duration::from_micros(700)),
            "; ours over 4 ms in 0 frame(s) (0 of the slow ones), longest 0.7 ms"
        );
        // Review of the spec: a load writes no fewer hook-timing lines than build 23's whole session did; the session
        // total is a safety cap above that.
        const { assert!(HOOK_LOAD_LINES_MAX >= HOOK_LINES_MAX && HOOK_LOAD_LINES_MAX >= HOOK_LONG_LINES_MAX) };
        const { assert!(HOOK_SAFETY_MAX > HOOK_LOAD_LINES_MAX) };
    }
}
