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
//!
//! Build 23 (docs/plans/2026-12-07b/04-session-side-fixes.md items 3 and 4, same switch): a `(repeated N times, first
//! t1, last t2)` line carries the guest's times of the first and the last repeat (build 22 printed only the time of the
//! count line); npc_plain_look's look lines stay home with the probes (21 of them, every look -1, used the join's line
//! budget in test 8); the host's forwarded files start with a clock line (`forward: forwarded from {peer}: its clock
//! reads {+/-ms} against this PC's`, from the shared-clock pings, [`clock_line`]) and repeat it every
//! [`CLOCK_LINE_EVERY`] in the stream ([`ClockMarks`], [`with_clock_lines`]). Not switchable: the character names this
//! game learned are masked in every forwarded line (`privacy::forward_text`).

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

/// One folded text: when its window started, its first text, how often it came again in the window, and the wall
/// times (since 1970) of its first and last repeat.
struct Fold {
    since: std::time::Instant,
    first: String,
    again: u32,
    first_again: std::time::Duration,
    last_again: std::time::Duration,
}

impl Fold {
    /// The count line of a window with repeats (pure): its repeats' first and last times, then the first text.
    fn count_line(&self) -> String {
        format!(
            "(repeated {} times, first {}, last {}) {}",
            self.again,
            utc_clock_text(self.first_again),
            utc_clock_text(self.last_again),
            self.first
        )
    }
}

/// The repeated-line folder (pure apart from its clock argument).
#[derive(Default)]
struct Folder {
    texts: std::collections::HashMap<String, Fold>,
    /// Count lines of windows that ended before [`Folder::due`] saw them (a new window of the same text began).
    ended: Vec<String>,
}

impl Folder {
    /// Whether an ordinary line is sent (true) or folded into its text's window (false). `wall`: this PC's time since
    /// 1970, for the count line.
    fn admit(&mut self, text: &str, now: std::time::Instant, wall: std::time::Duration) -> bool {
        let key = masked(text);
        if let Some(f) = self.texts.get_mut(&key)
            && now.saturating_duration_since(f.since) < FOLD_WINDOW
        {
            if f.again == 0 {
                f.first_again = wall;
            }
            f.again += 1;
            f.last_again = wall;
            return false;
        }
        if !self.texts.contains_key(&key) && self.texts.len() >= FOLD_MAX {
            // Full: the line is sent and not remembered (its window ends at the next flush).
            return true;
        }
        // A new window; an ended one's count goes out with the next [`Folder::due`].
        let fold = Fold { since: now, first: text.to_string(), again: 0, first_again: wall, last_again: wall };
        if let Some(old) = self.texts.insert(key, fold)
            && old.again > 0
            && self.ended.len() < FOLD_MAX
        {
            self.ended.push(old.count_line());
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
                out.push(f.count_line());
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

/// Our own networking and forwarding modules, whose lines stay in the guest's own log (pure). docs/plans/2026-12-09b/04:
/// `coop_messages` (the game's co-op texts, "hidden" / "let through") is not one of them: build 26's prefix test caught
/// it with `coop`, so the host never saw the guest's text lines.
pub(crate) fn own_network_target(target: &str) -> bool {
    (target.starts_with("unseamless_coop::coop") && !target.starts_with("unseamless_coop::coop_messages"))
        || target.starts_with("unseamless_coop::steam")
        || target.starts_with("unseamless_coop::forward")
}

/// The modules whose lines go first (the last part of the record's target). docs/plans/2026-12-09b/04: `coop_messages`
/// (rare: the game's co-op texts in a session).
const HIGH_MODULES: [&str; 11] = [
    "coop_messages",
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

/// The probe lines and the periodic network lines that are not forwarded (by their text's start). Build 23 (spec
/// 2026-12-07b/04 item 3): npc_plain_look's look lines too (solo_rules, live switch `npc_plain_look`).
const DROPPED_STARTS: [&str; 7] = [
    "presence-probe:",
    "session-probe:",
    "net: messages ",
    "net: side channel ",
    "net: peer-",
    "net: +",
    "solo_rules: look of a non-player character",
];

/// Where a record goes in the forward (pure): warnings and errors always first; the probes, the periodic `net:`
/// lines (`net: messages ...`, `net: side channel ...`, `net: {peer} — in ...`), the per-message traces (`net: +...`,
/// build 22) and the NPC look probe's lines (build 23) not at all; the boss, session, cutscene,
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

/// A time since 1970 as the UTC time of day `hh:mm:ss.mmm` (pure; net_watch's long-frame tails too).
pub(crate) fn utc_clock_text(since_epoch: std::time::Duration) -> String {
    let ms_of_day = since_epoch.as_millis() % 86_400_000;
    let (h, m, s, ms) = (ms_of_day / 3_600_000, ms_of_day / 60_000 % 60, ms_of_day / 1000 % 60, ms_of_day % 1000);
    format!("{h:02}:{m:02}:{s:02}.{ms:03}")
}

/// How often the host's forwarded files repeat the clock line in the stream (spec 2026-12-07b/04 item 3).
pub(crate) const CLOCK_LINE_EVERY: std::time::Duration = std::time::Duration::from_secs(300);
/// The most clock lines kept per file (a day of them).
const CLOCK_MARKS_MAX: usize = 288;
/// Where the forwarded file's header ends and its records begin (`LogBundle::forwarded_artifacts`).
const BEGIN_FORWARDED: &str = "==== begin forwarded log ====\n";

/// The clock line of a forwarded file (pure): the guest's clock against this PC's (`clock`: offset ms, the sample's
/// age ms; the shared clock's best sample of the last minute, or the last one this PC had).
pub(crate) fn clock_line(peer: &str, clock: Option<(i64, u64)>) -> String {
    match clock {
        Some((offset, age_ms)) => format!(
            "forward: forwarded from {peer}: its clock reads {offset:+} ms against this PC's (shared clock, {} s old); the times in its lines are its own",
            age_ms / 1000
        ),
        None => format!(
            "forward: forwarded from {peer}: its clock against this PC's is not measured yet (no shared-clock answer from it); the times in its lines are its own"
        ),
    }
}

/// The sequence number of the last record line of a forwarded file (pure): its lines start with `[` and the number.
pub(crate) fn last_seq(contents: &str) -> Option<u32> {
    contents.lines().rev().find_map(record_seq)
}

/// A record line's sequence number (`[  123] INFO  ...`), if the line is one.
fn record_seq(line: &str) -> Option<u32> {
    let rest = line.strip_prefix('[')?;
    let (number, _) = rest.split_once(']')?;
    number.trim().parse().ok()
}

/// A forwarded file with its clock lines (pure): `first` right after the header, each mark `(seq, line)` after the
/// record `seq` and its continuation lines (before the first record with a higher number), marks past the last record at
/// the end. Without the header's end marker the contents are returned as they are.
pub(crate) fn with_clock_lines(contents: &str, first: &str, marks: &[(u32, String)]) -> String {
    let Some(at) = contents.find(BEGIN_FORWARDED) else { return contents.to_string() };
    let (head, body) = contents.split_at(at + BEGIN_FORWARDED.len());
    let mut out = String::with_capacity(contents.len() + first.len() + 1 + marks.len() * 160);
    out.push_str(head);
    out.push_str(&format!("[clock] {first}\n"));
    let mut pending = marks.iter().peekable();
    let mut lines = body.split('\n').peekable();
    while let Some(line) = lines.next() {
        if let Some(seq) = record_seq(line) {
            while let Some((_, text)) = pending.next_if(|(after, _)| *after < seq) {
                out.push_str(&format!("[clock] {text}\n"));
            }
        }
        out.push_str(line);
        if lines.peek().is_some() {
            out.push('\n');
        }
    }
    for (_, text) in pending {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("[clock] {text}"));
    }
    out
}

/// The clock lines of the host's forwarded files (spec 2026-12-07b/04 item 3): per (run id, peer) file, when the last
/// one went into the stream, the lines put there (after which record), and per peer the last clock this PC had.
#[derive(Default)]
pub(crate) struct ClockMarks {
    files: std::collections::HashMap<(String, String), MarkedFile>,
    known: std::collections::HashMap<String, (i64, u64, std::time::Instant)>,
}

/// One file's clock lines: when the last went in, and each with the record it follows.
type MarkedFile = (std::time::Instant, Vec<(u32, String)>);

impl ClockMarks {
    /// The clock of `peer` now (pure apart from the arguments): the live one (offset, age ms) when there is one (kept),
    /// else the last kept one, its age grown by the time since.
    pub(crate) fn clock(&mut self, peer: &str, live: Option<(i64, u64)>, now: std::time::Instant) -> Option<(i64, u64)> {
        if let Some((offset, age)) = live {
            self.known.insert(peer.to_string(), (offset, age, now));
            return live;
        }
        let (offset, age, at) = self.known.get(peer)?;
        Some((*offset, age.saturating_add(now.saturating_duration_since(*at).as_millis() as u64)))
    }

    /// The marks of one file at `now`: its first write starts the clock (the header carries that line); then every
    /// [`CLOCK_LINE_EVERY`] `line` goes in after the last record so far (`seq`; none yet: nothing).
    pub(crate) fn marks(&mut self, run: &str, peer: &str, now: std::time::Instant, seq: Option<u32>, line: &str) -> Vec<(u32, String)> {
        let entry = self.files.entry((run.to_string(), peer.to_string())).or_insert_with(|| (now, Vec::new()));
        if now.saturating_duration_since(entry.0) >= CLOCK_LINE_EVERY
            && let Some(seq) = seq
            && entry.1.len() < CLOCK_MARKS_MAX
        {
            entry.0 = now;
            entry.1.push((seq, line.to_string()));
        }
        entry.1.clone()
    }
}

/// The host's clock lines (written by coop.rs on the co-op thread and the export thread).
pub(crate) static CLOCK_MARKS: Mutex<Option<ClockMarks>> = Mutex::new(None);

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
        if own_network_target(target) {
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
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        if !high
            && folds(target)
            && let Ok(mut folder) = FOLDER.try_lock()
            && !folder.get_or_insert_with(Folder::default).admit(&text, std::time::Instant::now(), since)
        {
            return;
        }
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
        // Build 23 (spec 2026-12-07b/04 item 3): the NPC look probe's lines stay home too.
        assert_eq!(
            r(Level::Info, "unseamless_coop::solo_rules", "solo_rules: look of a non-player character in a session — NpcParam 1"),
            Rank::Drop
        );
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
        // The wall clock: 05:50:00.000 UTC plus the same seconds.
        let w = |secs: u64| std::time::Duration::from_millis(1_796_622_600_000 + secs * 1000);
        let mut f = Folder::default();
        assert!(f.admit("SpEffect 11826 applied to entity 1", t, w(0)));
        assert!(!f.admit("SpEffect 11826 applied to entity 2", t + s(1), w(1)));
        assert!(!f.admit("SpEffect 11827 applied to entity 3", t + s(9), w(9)));
        assert!(f.admit("another line 5", t + s(2), w(2)));
        assert!(f.due(t + s(5)).is_empty(), "the window is still open");
        assert_eq!(f.due(t + s(12)), vec!["(repeated 2 times, first 05:50:01.000, last 05:50:09.000) SpEffect 11826 applied to entity 1".to_string()]);
        // A new window after the flush; a line that never came again leaves no count line.
        assert!(f.admit("SpEffect 1 applied to entity 9", t + s(13), w(13)));
        assert!(f.due(t + s(30)).is_empty());
        // A window that ended while nothing was flushed (the drain held) keeps its count line.
        assert!(f.admit("held 1", t + s(40), w(40)));
        assert!(!f.admit("held 2", t + s(41), w(41)));
        assert!(f.admit("held 3", t + s(55), w(55)));
        assert_eq!(f.due(t + s(56)), vec!["(repeated 1 times, first 05:50:41.000, last 05:50:41.000) held 1".to_string()]);
        // Full: a new text is sent and not folded.
        let mut f = Folder::default();
        for i in 0..FOLD_MAX {
            assert!(f.admit(&format!("text {}", "x".repeat(i)), t, w(0)));
        }
        assert!(f.admit("brand new", t, w(0)));
        assert!(f.admit("brand new", t, w(0)), "not remembered while full");
    }

    /// Spec 2026-12-07b/04 item 3: a count line carries the times of its first and its last repeat, not only the time
    /// it was sent (build 22's guest sent `(repeated 1 times)` ten seconds after the repeat).
    #[test]
    fn a_repeat_line_carries_its_first_and_last_time() {
        let t = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let ms = std::time::Duration::from_millis;
        let base = 1_796_622_600_000u64;
        let mut f = Folder::default();
        assert!(f.admit("look 1", t, ms(base)));
        assert!(!f.admit("look 2", t + ms(1_250), ms(base + 1_250)));
        assert!(!f.admit("look 3", t + ms(3_500), ms(base + 3_500)));
        assert!(!f.admit("look 4", t + ms(7_020), ms(base + 7_020)));
        let lines = f.due(t + s(11));
        assert_eq!(lines, vec!["(repeated 3 times, first 05:50:01.250, last 05:50:07.020) look 1".to_string()]);
    }

    /// Spec 2026-12-07b/04 item 3: each forwarded file starts with the clock line; later clock lines go into the stream
    /// after the record that was last when they were taken (continuation lines stay with their record).
    #[test]
    fn the_clock_line_leads_each_file() {
        let first = clock_line("peer-k1", Some((13_465, 12_400)));
        assert_eq!(
            first,
            "forward: forwarded from peer-k1: its clock reads +13465 ms against this PC's (shared clock, 12 s old); the times in its lines are its own"
        );
        assert!(clock_line("peer-k1", Some((-80, 0))).contains("reads -80 ms"));
        assert!(clock_line("peer-k1", None).contains("not measured yet"));
        let file = "==== unseamless-coop forwarded log ====\nrun_id  = 1\n==== begin forwarded log ====\n[    1] INFO  a\n[    2] INFO  b\n        more of b\n[    3] INFO  c";
        assert_eq!(last_seq(file), Some(3));
        assert_eq!(last_seq("==== begin forwarded log ====\n"), None);
        let out = with_clock_lines(file, "FIRST", &[(2, "AFTER 2".to_string()), (3, "AFTER 3".to_string())]);
        assert_eq!(
            out,
            "==== unseamless-coop forwarded log ====\nrun_id  = 1\n==== begin forwarded log ====\n[clock] FIRST\n[    1] INFO  a\n[    2] INFO  b\n        more of b\n[clock] AFTER 2\n[    3] INFO  c\n[clock] AFTER 3"
        );
        assert_eq!(with_clock_lines("no header", "FIRST", &[]), "no header");
        // The marks: the first write starts the clock; one line per 5 min after the last record then.
        let t = std::time::Instant::now();
        let mut m = ClockMarks::default();
        assert!(m.marks("r1", "peer-k1", t, Some(10), "L0").is_empty());
        assert!(m.marks("r1", "peer-k1", t + std::time::Duration::from_secs(299), Some(50), "L1").is_empty());
        assert_eq!(m.marks("r1", "peer-k1", t + CLOCK_LINE_EVERY, Some(60), "L2"), vec![(60, "L2".to_string())]);
        assert_eq!(m.marks("r1", "peer-k1", t + CLOCK_LINE_EVERY * 2, None, "L3").len(), 1, "no record yet: no line");
        assert!(m.marks("r2", "peer-k1", t + CLOCK_LINE_EVERY * 3, Some(1), "L4").is_empty(), "another link's file");
        // The clock: the live one kept; without one, the last kept one with its age grown.
        assert_eq!(m.clock("peer-k1", None, t), None);
        assert_eq!(m.clock("peer-k1", Some((13_465, 2_000)), t), Some((13_465, 2_000)));
        assert_eq!(m.clock("peer-k1", None, t + std::time::Duration::from_secs(30)), Some((13_465, 32_000)));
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

    /// docs/plans/2026-12-09b/04: the guest's co-op text lines reach the host; the side channel's own lines stay home.
    #[test]
    fn coop_message_lines_are_forwarded() {
        assert!(!own_network_target("unseamless_coop::coop_messages"));
        assert!(own_network_target("unseamless_coop::coop"));
        assert!(own_network_target("unseamless_coop::steam"));
        assert!(own_network_target("unseamless_coop::forward"));
        assert!(!own_network_target("unseamless_coop::sign_watch"));
    }
}
