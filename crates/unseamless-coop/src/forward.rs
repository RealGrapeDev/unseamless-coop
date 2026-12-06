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

/// Turn forwarding on/off (the driver enables it for a forwarding client).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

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
    if high || (q.len() >= CAP && q.iter().any(|(_, _, h)| *h)) {
        // Priority: a full queue drops its oldest ordinary line first ([`evict_at`]).
        let mut evicted = 0u64;
        while q.len() >= CAP {
            let at = evict_at(q.iter().map(|(_, _, h)| *h));
            q.remove(at);
            evicted += 1;
        }
        q.push_back((level, message, high));
        if evicted > 0 {
            QUEUE_DROPS.fetch_add(evicted, Ordering::Relaxed);
        }
        return;
    }
    let evicted = push_capped(&mut q, (level, message, high), CAP);
    if evicted > 0 {
        QUEUE_DROPS.fetch_add(evicted as u64, Ordering::Relaxed);
    }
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

/// The probe lines and the periodic network lines that are not forwarded (by their text's start).
const DROPPED_STARTS: [&str; 5] = ["presence-probe:", "session-probe:", "net: messages ", "net: side channel ", "net: peer-"];

/// Where a record goes in the forward (pure): warnings and errors always first; the probes and the periodic `net:`
/// lines (`net: messages ...`, `net: side channel ...`, `net: {peer} — in ...`) not at all; the boss, session, cutscene,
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
        assert_eq!(r(Level::Info, "unseamless_coop::net_trace", "net: +16 ms side channel read tag 0x55"), Rank::Low);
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
