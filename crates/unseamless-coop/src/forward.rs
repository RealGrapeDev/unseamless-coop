//! Client-side **debug-log forwarding** queue (rung 2 of [`docs/COOP-CONNECTION.md`]).
//!
//! When `[debug] forward_to_host` is on and we're a co-op *client*, the host aggregates everyone's
//! logs in one place (the host-tested [`Peer::forward_log`](unseamless_core::peer::Peer::forward_log)
//! → `LogBundle`). This module is the missing link the side-channel needed: a [`ForwardLogger`] tees
//! every emitted record into a bounded queue, and the co-op driver ([`crate::coop`]) drains it each
//! tick, mapping records through `Peer::forward_log` (which seq-stamps and rate-limits them) onto the
//! wire. Inert until the driver decides this session is a forwarding client.
//!
//! ## No feedback loop, no cross-thread stall
//! Forwarding a record triggers a Steam send, and a send that logs would re-enter the logger. Two
//! guards prevent amplification: (1) [`drain`] sets a **thread-local** "in forward" flag around the
//! send loop, so *anything* logged on the driver thread while forwarding — in any module or crate —
//! is dropped rather than re-enqueued (a target-agnostic loop breaker); (2) [`ForwardLogger::log`]
//! also drops records from our own networking modules outright (noise reduction — the host doesn't
//! need a client's view of its own side-channel). The bounded queue + the `Peer`'s rate limiter are
//! the remaining backstops. Critically, [`drain`] copies the queue out and **releases the lock
//! before** doing any network I/O, so a producer thread (a game-frame feature, the overlay) logging
//! a record never blocks on a Steam send.
//!
//! ## Priority (live switch `forward_priority`, spec docs/plans/2026-12-05b/06-session-side-fixes.md item 3)
//! Build 20's host got about a quarter of the guest's lines, most of them probe and periodic network lines. With the
//! switch on, [`forward_rank`] drops the presence and session probes and the periodic `net:` lines here (they stay in
//! the guest's own log), each drain sends the boss, session, cutscene, follow, respawn and door lines and every warning
//! first (the `Peer`'s rate limit takes the rest in order), a full queue drops its oldest ordinary line first, and each
//! line starts with the guest's UTC time (`hh:mm:ss.mmm`) inside the message text (the record format is unchanged).
//! Off: build 20's forwarding (every line in order, no time).
//!
//! Build 22 (docs/plans/2026-12-06/13-session-side-fixes.md item 3, same switch): the per-message `net: +` lines stay
//! home too; the periodic diagnostic block is forwarded once per link (the first; later ones stay in the guest's log);
//! an ordinary line whose text (numbers masked) comes again within [`FOLD_WINDOW`] is sent once, then one
//! `(repeated N times) ...` line ([`Folder`]); and nothing is sent until the host has had a second to authenticate
//! this game ([`hold_due`]): build 21's guest drained from the session's start, before the host had verified its proof,
//! and the host drops log records of a peer it has not linked (`Peer::handle`, `Log`), so the first 32 records after
//! the rejoin never reached it. While held, a full queue keeps its oldest lines (the first records) and drops new
//! ones, whatever their rank. Flag and load lines are never folded ([`FOLD_EXEMPT_MODULES`]).

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};

use log::{LevelFilter, Log, Metadata, Record};
use simplelog::{Config as SlConfig, SharedLogger};
use unseamless_core::diagnostics::LogLevel;
use unseamless_core::util::{ReentryGuard, push_capped};

/// Bounded backlog of records awaiting forward, so a logging burst can't grow it without bound. The
/// driver drains it ~10×/s and the `Peer` rate-limits the wire, so this is the only place records
/// could accumulate; drop-oldest past the cap (losing the *oldest* unsent line, like the ring buffer).
const CAP: usize = 256;

/// Queued records: level, text, and whether it ranks [`Rank::High`] (always false with `forward_priority` off).
static QUEUE: OnceLock<Mutex<VecDeque<(LogLevel, String, bool)>>> = OnceLock::new();
/// Off until the co-op driver finds it's a forwarding client (`!is_host && forward_to_host`). While
/// off, [`ForwardLogger::log`] does nothing past a relaxed atomic load, so a normal session pays
/// nothing for this logger being installed.
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Records dropped because the queue was full (the oldest unsent line each), counted for the whole process
/// (2026-12-05 spec 05 item 6: nothing said that the host's forwarded copy is a sample).
static QUEUE_DROPS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Set on the driver thread for the duration of a [`drain`] send loop (via core's
    /// [`ReentryGuard`]). While set, this thread's own log records are dropped by
    /// [`ForwardLogger::log`], so the act of forwarding can't enqueue more work to forward —
    /// regardless of which module/crate emitted the line.
    static IN_FORWARD: Cell<bool> = const { Cell::new(false) };
}

/// Create the shared queue. Call **before** [`forward_logger`] is installed (in `app::install`,
/// alongside `logbuf::init`, ahead of `logger::init`).
pub fn init() {
    let _ = QUEUE.set(Mutex::new(VecDeque::new()));
}

/// Turn forwarding on/off (the driver enables it for a forwarding client). Turning it on starts a link: with
/// `forward_priority` on the queue is held until [`release_hold`], and the next periodic diagnostic block is sent.
pub fn set_enabled(on: bool) {
    if on {
        HOLD.store(crate::solo_rules::live_forward_priority(), Ordering::Relaxed);
        DIAG_SENT.store(false, Ordering::Relaxed);
    }
    ENABLED.store(on, Ordering::Relaxed);
}

/// Set while the queue waits for the host to authenticate this game (nothing is drained).
static HOLD: AtomicBool = AtomicBool::new(false);
/// Whether this link has forwarded its periodic diagnostic block.
static DIAG_SENT: AtomicBool = AtomicBool::new(false);
/// How long after this game has the host's proof the queue still waits (the host verifies this game's proof about
/// one message trip later).
pub const FORWARD_HOLD: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether the queue is held ([`set_enabled`]).
pub fn holding() -> bool {
    HOLD.load(Ordering::Relaxed)
}

/// Whether the hold ends now (pure): this game has had the host's proof for [`FORWARD_HOLD`] (`linked_for`; None: not
/// yet).
pub fn hold_due(linked_for: Option<std::time::Duration>) -> bool {
    linked_for.is_some_and(|d| d >= FORWARD_HOLD)
}

/// Ends the hold: the held records go with the next drain.
pub fn release_hold() {
    HOLD.store(false, Ordering::Relaxed);
}

/// Whether a record is the periodic diagnostic block (pure; diag.rs `dump("periodic")`).
fn periodic_block(text: &str) -> bool {
    text.starts_with("\n==== unseamless-coop diagnostic: periodic")
}

/// How long a repeated ordinary line is folded.
const FOLD_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
/// The most texts folded at once.
const FOLD_MAX: usize = 64;

/// A text with every run of digits (and the hex letters right after them) as `#` (pure): the key of a repeated line.
fn masked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_number = false;
    for c in text.chars() {
        let part = if in_number { c.is_ascii_hexdigit() || c == 'x' || c == 'X' } else { c.is_ascii_digit() };
        if part {
            if !in_number {
                out.push('#');
            }
            in_number = true;
        } else {
            in_number = false;
            out.push(c);
        }
    }
    out
}

/// One folded text: when its window started, its first text, and how often it came again in the window.
struct Fold {
    since: std::time::Instant,
    first: String,
    again: u32,
}

/// The repeated-line folder (pure apart from its clock argument).
#[derive(Default)]
struct Folder {
    texts: std::collections::HashMap<String, Fold>,
    /// Count lines of windows that ended before [`Folder::due`] saw them (a new window of the same text began).
    ended: Vec<String>,
}

impl Folder {
    /// Whether an ordinary line is sent (true) or folded into its text's window (false).
    fn admit(&mut self, text: &str, now: std::time::Instant) -> bool {
        let key = masked(text);
        if let Some(f) = self.texts.get_mut(&key)
            && now.saturating_duration_since(f.since) < FOLD_WINDOW
        {
            f.again += 1;
            return false;
        }
        if !self.texts.contains_key(&key) && self.texts.len() >= FOLD_MAX {
            // Full: the line is sent and not remembered (its window ends at the next flush).
            return true;
        }
        // A new window; an ended one's count goes out with the next [`Folder::due`].
        if let Some(old) = self.texts.insert(key, Fold { since: now, first: text.to_string(), again: 0 })
            && old.again > 0
            && self.ended.len() < FOLD_MAX
        {
            self.ended.push(format!("(repeated {} times) {}", old.again, old.first));
        }
        true
    }

    /// The `(repeated N times) ...` lines of the windows that ended; ended windows are forgotten.
    fn due(&mut self, now: std::time::Instant) -> Vec<String> {
        let mut out = std::mem::take(&mut self.ended);
        self.texts.retain(|_, f| {
            if now.saturating_duration_since(f.since) < FOLD_WINDOW {
                return true;
            }
            if f.again > 0 {
                out.push(format!("(repeated {} times) {}", f.again, f.first));
            }
            false
        });
        out
    }
}

static FOLDER: Mutex<Option<Folder>> = Mutex::new(None);

/// Drain every queued record, handing each to `f` (the driver maps it through `Peer::forward_log`).
/// Non-blocking: if a producer momentarily holds the lock, skip this tick and drain on the next.
///
/// `f` does network I/O (Steam sends), so the queue is copied out and the lock **released** before
/// any `f` call — otherwise a producer thread logging into [`push`] would block on a send. The send
/// loop runs under a [`ReentryGuard`] on [`IN_FORWARD`] so any record `f`'s path logs (on this
/// thread) is dropped, not re-enqueued.
///
/// Each record passes the privacy scrub on its way out (`privacy::forward_text`, live switch
/// `log_privacy`): the queue holds lines as the statements wrote them, and this is where they leave the
/// PC. (The wire truncation, 2048 bytes at encode time, happens later: it can shorten a tag or a
/// placeholder at the very end of a message, it cannot bring anything back.)
pub fn drain(mut f: impl FnMut(LogLevel, String)) {
    let Some(m) = QUEUE.get() else { return };
    if HOLD.load(Ordering::Relaxed) {
        return;
    }
    // The ended windows of repeated lines (queued as ordinary lines behind this drain's own).
    let folded = FOLDER.try_lock().ok().and_then(|mut f| f.as_mut().map(|f| f.due(std::time::Instant::now()))).unwrap_or_default();
    if !folded.is_empty() {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        for text in folded {
            push(LogLevel::Info, format!("{} {text}", utc_clock_text(since)), false);
        }
    }
    let batch: Vec<(LogLevel, String, bool)> = {
        let mut q = match m.try_lock() {
            Ok(q) => q,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        q.drain(..).collect()
    };
    // High-ranked lines first, each group in its own order (all false with `forward_priority` off: unchanged).
    let (high, low): (Vec<_>, Vec<_>) = batch.into_iter().partition(|(_, _, high)| *high);
    IN_FORWARD.with(|flag| {
        let _guard = ReentryGuard::enter(flag);
        for (level, message, _) in high.into_iter().chain(low) {
            let message = crate::privacy::forward_text(message);
            f(level, message);
        }
    });
}

/// Enqueue a record for forwarding, dropping the oldest when full (the shared host-tested
/// drop-oldest discipline, [`push_capped`]); each dropped record is counted ([`queue_drops`]). With high-ranked
/// lines in play (`forward_priority`), a full queue drops its oldest ordinary line first.
fn push(level: LogLevel, message: String, high: bool) {
    let Some(m) = QUEUE.get() else { return };
    let mut q = m.lock().unwrap_or_else(|p| p.into_inner());
    let dropped = enqueue(&mut q, (level, message, high), HOLD.load(Ordering::Relaxed), CAP);
    if dropped > 0 {
        QUEUE_DROPS.fetch_add(dropped, Ordering::Relaxed);
    }
}

/// Puts one record (level, text, high) in a queue of at most `cap` (pure apart from the queue); returns how many
/// records were dropped (evicted ones, or the new one).
fn enqueue<T>(q: &mut VecDeque<(T, String, bool)>, record: (T, String, bool), held: bool, cap: usize) -> u64 {
    // Held for the host's authentication (item 3): the first records stay. A new record over the cap is dropped,
    // whatever its rank: a high one would otherwise evict one of the held first records.
    if held && q.len() >= cap {
        return 1;
    }
    if record.2 || (q.len() >= cap && q.iter().any(|(_, _, h)| *h)) {
        // Priority: a full queue drops its oldest ordinary line first ([`evict_at`]).
        let mut evicted = 0u64;
        while q.len() >= cap && !q.is_empty() {
            let at = evict_at(q.iter().map(|(_, _, h)| *h));
            q.remove(at);
            evicted += 1;
        }
        q.push_back(record);
        return evicted;
    }
    push_capped(q, record, cap) as u64
}

/// Which queued record a full queue drops (pure): the oldest ordinary one, else the oldest.
fn evict_at(high: impl Iterator<Item = bool>) -> usize {
    high.enumerate().find(|(_, h)| !*h).map_or(0, |(i, _)| i)
}

/// A record's place in the forward (pure; live switch `forward_priority`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rank {
    /// Not forwarded (it stays in the guest's own log).
    Drop,
    /// Forwarded after the high lines of the same drain.
    Low,
    /// Forwarded first.
    High,
}

/// The modules whose lines go first (the last part of the record's target).
const HIGH_MODULES: [&str; 10] = [
    "boss_rules",
    "session_flow",
    "cutscene_watch",
    "cutscene",
    "follow_host",
    "respawn_target",
    "guest_objacts",
    "objact_watch",
    "door_watch",
    "wall_watch",
];

/// The modules whose ordinary lines are never folded (item 3): their lines differ by the ids the logs are aligned and
/// judged by (flags, loads), so each one is forwarded as in build 21.
const FOLD_EXEMPT_MODULES: [&str; 2] = ["flag_sync", "world_load"];

/// Whether a record's repeated lines may be folded (pure): not for the modules in [`FOLD_EXEMPT_MODULES`] (any part of
/// the target, so their submodules too).
fn folds(target: &str) -> bool {
    !target.split("::").any(|part| FOLD_EXEMPT_MODULES.contains(&part))
}

/// The probe lines and the periodic network lines that are not forwarded (by their text's start).
const DROPPED_STARTS: [&str; 6] = ["presence-probe:", "session-probe:", "net: messages ", "net: side channel ", "net: peer-", "net: +"];

/// Where a record goes in the forward (pure): warnings and errors always first; the probes, the periodic `net:`
/// lines (`net: messages ...`, `net: side channel ...`, `net: {peer} — in ...`) and the per-message traces (`net: +...`,
/// build 22) not at all; the boss, session, cutscene,
/// follow, respawn, door and wall modules first; everything else after them.
pub(crate) fn forward_rank(level: log::Level, target: &str, text: &str) -> Rank {
    if level <= log::Level::Warn {
        return Rank::High;
    }
    if DROPPED_STARTS.iter().any(|s| text.starts_with(s)) {
        return Rank::Drop;
    }
    let module = target.rsplit("::").next().unwrap_or(target);
    if HIGH_MODULES.contains(&module) { Rank::High } else { Rank::Low }
}

/// A time since 1970 as the UTC time of day `hh:mm:ss.mmm` (pure).
fn utc_clock_text(since_epoch: std::time::Duration) -> String {
    let ms_of_day = since_epoch.as_millis() % 86_400_000;
    let (h, m, s, ms) = (ms_of_day / 3_600_000, ms_of_day / 60_000 % 60, ms_of_day / 1000 % 60, ms_of_day % 1000);
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

/// How many records this process dropped from the full forward queue (never sent to the host).
pub fn queue_drops() -> u64 {
    QUEUE_DROPS.load(Ordering::Relaxed)
}

/// A `simplelog::SharedLogger` that tees records into the forward queue — but only while [`ENABLED`]
/// and never our own networking modules' lines (the feedback guard). Installed alongside the file and
/// ring loggers via `CombinedLogger` (see [`crate::logger`]).
pub struct ForwardLogger {
    level: LevelFilter,
}

/// Build the forward logger at the given verbosity (match the file logger's level), boxed for
/// `CombinedLogger`.
pub fn forward_logger(level: LevelFilter) -> Box<ForwardLogger> {
    Box::new(ForwardLogger { level })
}

impl Log for ForwardLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record) {
        // Off (the common case) or a record above our level: nothing to do but a relaxed atomic load.
        // `IN_FORWARD` is the reentrancy guard: while this thread is inside a forward send loop, drop
        // everything it logs so forwarding can't enqueue more forwarding (target-/crate-agnostic).
        if !ENABLED.load(Ordering::Relaxed)
            || IN_FORWARD.with(|f| f.get())
            || !self.enabled(record.metadata())
        {
            return;
        }
        // Noise reduction (not the loop guard above): don't forward our own networking/forwarding
        // lines — the host doesn't need a client's view of its own side-channel chatter.
        let target = record.target();
        if target.starts_with("unseamless_coop::coop")
            || target.starts_with("unseamless_coop::steam")
            || target.starts_with("unseamless_coop::forward")
        {
            return;
        }
        let level = LogLevel::from_log_level(record.level());
        if !crate::solo_rules::live_forward_priority() {
            push(level, record.args().to_string(), false);
            return;
        }
        let text = record.args().to_string();
        let high = match forward_rank(record.level(), target, &text) {
            Rank::Drop => return,
            Rank::Low => false,
            Rank::High => true,
        };
        // Item 3: one periodic diagnostic block per link; repeated ordinary lines folded.
        if periodic_block(&text) && DIAG_SENT.swap(true, Ordering::Relaxed) {
            return;
        }
        if !high
            && folds(target)
            && let Ok(mut folder) = FOLDER.try_lock()
            && !folder.get_or_insert_with(Folder::default).admit(&text, std::time::Instant::now())
        {
            return;
        }
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        push(level, format!("{} {text}", utc_clock_text(since)), high);
    }

    fn flush(&self) {}
}

impl SharedLogger for ForwardLogger {
    fn level(&self) -> LevelFilter {
        self.level
    }

    fn config(&self) -> Option<&SlConfig> {
        None
    }

    fn as_log(self: Box<Self>) -> Box<dyn Log> {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;

    #[test]
    fn each_forward_rule_ranks_its_line() {
        let r = forward_rank;
        // Warnings and errors always first, even from a probe.
        assert_eq!(r(Level::Warn, "unseamless_coop::features::presence_probe", "presence-probe: x"), Rank::High);
        assert_eq!(r(Level::Error, "unseamless_coop::net_watch", "net: messages sent to x"), Rank::High);
        // The probes and the periodic network lines stay home.
        assert_eq!(r(Level::Info, "unseamless_coop::features::presence_probe", "presence-probe: world characters"), Rank::Drop);
        assert_eq!(r(Level::Info, "unseamless_coop::session_probe", "session-probe: game-p2p"), Rank::Drop);
        assert_eq!(r(Level::Info, "unseamless_coop::net_trace", "net: messages sent to peer-k1 over 2.0 s"), Rank::Drop);
        assert_eq!(r(Level::Info, "unseamless_coop::coop", "net: side channel to peer-k1 — state 3"), Rank::Drop);
        assert_eq!(r(Level::Info, "unseamless_coop::net_watch", "net: peer-k1 — in 0.0 packets/s"), Rank::Drop);
        // Other net lines are ordinary (a long frame, a message trace).
        assert_eq!(r(Level::Info, "unseamless_coop::net_watch", "net: this game's frame took 1136 ms"), Rank::Low);
        // Build 22 (spec 13 item 3): the per-message traces stay home too.
        assert_eq!(r(Level::Info, "unseamless_coop::net_trace", "net: +16 ms side channel read tag 0x55"), Rank::Drop);
        assert_eq!(r(Level::Warn, "unseamless_coop::net_trace", "net: +16 ms late"), Rank::High);
        // The modules that go first.
        for module in HIGH_MODULES {
            assert_eq!(r(Level::Info, &format!("unseamless_coop::{module}"), "x"), Rank::High, "{module}");
        }
        assert_eq!(r(Level::Info, "unseamless_core::cutscene", "x"), Rank::High);
        assert_eq!(r(Level::Debug, "unseamless_coop::door_watch", "x"), Rank::High);
        // Everything else after them.
        assert_eq!(r(Level::Info, "unseamless_coop::solo_rules", "solo_rules: condition"), Rank::Low);
        assert_eq!(r(Level::Info, "unseamless_coop::flag_sync", "flag_sync: x"), Rank::Low);
        assert_eq!(r(Level::Info, "unseamless_coop::boss_rules_extra", "x"), Rank::Low, "a whole module name only");
    }

    /// Spec 13 item 3: the periodic block is told apart (sent once per link by the logger); other dumps are not.
    #[test]
    fn the_periodic_block_is_told_apart() {
        assert!(periodic_block("\n==== unseamless-coop diagnostic: periodic ====\nbuild 22"));
        assert!(!periodic_block("\n==== unseamless-coop diagnostic: boot ====\n"));
        assert!(!periodic_block("net: periodic"));
    }

    /// Spec 13 item 3: a repeated ordinary line (numbers masked) is sent once per 10 s, then one count line.
    #[test]
    fn a_repeated_line_is_sent_once_then_counted() {
        assert_eq!(masked("SpEffect 11826 applied to entity 1041370340 (rva 0x5698c2)"), "SpEffect # applied to entity # (rva #)");
        assert_eq!(masked("no numbers"), "no numbers");
        let t = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let mut f = Folder::default();
        assert!(f.admit("SpEffect 11826 applied to entity 1", t));
        assert!(!f.admit("SpEffect 11826 applied to entity 2", t + s(1)));
        assert!(!f.admit("SpEffect 11827 applied to entity 3", t + s(9)));
        assert!(f.admit("another line 5", t + s(2)));
        assert!(f.due(t + s(5)).is_empty(), "the window is still open");
        assert_eq!(f.due(t + s(12)), vec!["(repeated 2 times) SpEffect 11826 applied to entity 1".to_string()]);
        // A new window after the flush; a line that never came again leaves no count line.
        assert!(f.admit("SpEffect 1 applied to entity 9", t + s(13)));
        assert!(f.due(t + s(30)).is_empty());
        // A window that ended while nothing was flushed (the drain held) keeps its count line.
        assert!(f.admit("held 1", t + s(40)));
        assert!(!f.admit("held 2", t + s(41)));
        assert!(f.admit("held 3", t + s(55)));
        assert_eq!(f.due(t + s(56)), vec!["(repeated 1 times) held 1".to_string()]);
        // Full: a new text is sent and not folded.
        let mut f = Folder::default();
        for i in 0..FOLD_MAX {
            assert!(f.admit(&format!("text {}", "x".repeat(i)), t));
        }
        assert!(f.admit("brand new", t));
        assert!(f.admit("brand new", t), "not remembered while full");
    }

    /// Spec 13 item 3: nothing is drained until the host has had a second to verify this game's proof.
    #[test]
    fn the_queue_waits_for_the_hosts_link() {
        assert!(!hold_due(None));
        assert!(!hold_due(Some(std::time::Duration::from_millis(999))));
        assert!(hold_due(Some(FORWARD_HOLD)));
    }

    /// Spec 13 item 3: while held, a full queue keeps its first records whatever the new record's rank; once the hold
    /// is over, a high line evicts the oldest ordinary one again.
    #[test]
    fn a_held_queue_keeps_its_first_records() {
        let rec = |t: &str, high: bool| ((), t.to_string(), high);
        let mut q = VecDeque::new();
        assert_eq!(enqueue(&mut q, rec("first", false), true, 3), 0);
        assert_eq!(enqueue(&mut q, rec("second", true), true, 3), 0, "room left: a high line is queued while held");
        assert_eq!(enqueue(&mut q, rec("third", false), true, 3), 0);
        assert_eq!(enqueue(&mut q, rec("ordinary", false), true, 3), 1);
        assert_eq!(enqueue(&mut q, rec("boss line", true), true, 3), 1, "a high line does not evict a held record");
        let texts: Vec<&str> = q.iter().map(|r| r.1.as_str()).collect();
        assert_eq!(texts, ["first", "second", "third"]);
        // Not held: the high line takes the oldest ordinary record's place.
        assert_eq!(enqueue(&mut q, rec("boss line", true), false, 3), 1);
        let texts: Vec<&str> = q.iter().map(|r| r.1.as_str()).collect();
        assert_eq!(texts, ["second", "third", "boss line"]);
        // An ordinary line with a high one queued: the oldest ordinary goes.
        assert_eq!(enqueue(&mut q, rec("late", false), false, 3), 1);
        let texts: Vec<&str> = q.iter().map(|r| r.1.as_str()).collect();
        assert_eq!(texts, ["second", "boss line", "late"]);
    }

    /// Spec 13 item 3: flag and load lines are never folded (the logs are aligned by their ids).
    #[test]
    fn flag_and_load_lines_are_not_folded() {
        assert!(!folds("unseamless_coop::flag_sync"));
        assert!(!folds("unseamless_coop::flag_sync::handins"));
        assert!(!folds("unseamless_coop::world_load"));
        assert!(folds("unseamless_coop::solo_rules"));
        assert!(folds("unseamless_coop::flag_sync_extra"), "a whole module name only");
    }

    #[test]
    fn a_full_queue_drops_its_oldest_ordinary_line() {
        assert_eq!(evict_at([true, true, false, false].into_iter()), 2);
        assert_eq!(evict_at([false, true].into_iter()), 0);
        assert_eq!(evict_at([true, true].into_iter()), 0, "only high lines: the oldest");
        assert_eq!(evict_at(std::iter::empty()), 0);
    }

    #[test]
    fn the_guests_time_reads_as_utc() {
        let d = std::time::Duration::from_millis;
        assert_eq!(utc_clock_text(d(0)), "00:00:00.000");
        // 2026-12-06 04:36:51.313 UTC.
        assert_eq!(utc_clock_text(d(1_796_531_811_313)), "04:36:51.313");
        assert_eq!(utc_clock_text(d(86_399_999)), "23:59:59.999");
        assert_eq!(utc_clock_text(d(86_400_000)), "00:00:00.000");
    }
}
