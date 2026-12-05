//! File logging, built for an agent to read after a session (see `unseamless-core::diagnostics`).
//!
//! Each run writes a timestamped, self-describing file under `unseamless-coop/logs/`: a [`RunInfo`]
//! header (mod version, build profile, platform, config) then the log. Old runs are kept (last
//! [`KEEP_LOGS`]) rather than truncated, so "the one from when it broke" survives. Verbosity
//! comes from `[debug]` config — off by default, so normal play only writes milestone lines.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use simplelog::{CombinedLogger, ConfigBuilder, SharedLogger, WriteLogger};
use unseamless_core::config::Config;
use unseamless_core::diagnostics::RunInfo;
use unseamless_core::scrub::{self, Framed, LineFramer};

/// Where logs go, relative to the install dir — next to the config, easy to zip and share.
const LOG_DIR: &str = "unseamless-coop/logs";
/// How many past run logs to keep.
const KEEP_LOGS: usize = 5;

static ACTIVE_LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static ACTIVE_RUN_ID: OnceLock<String> = OnceLock::new();

/// Build profile string — tells a log reader whether panic backtraces will have symbols. Keyed
/// on `debug_assertions` (on for both the `dev` and `diag` profiles, off for `release`), so it
/// names the symbol status it can actually detect rather than a specific profile it can't.
const PROFILE: &str = if cfg!(debug_assertions) {
    "debug-assertions on (symbols)"
} else {
    "release (stripped)"
};

/// The one place a run-log line is scrubbed (docs/plans/2026-12-04/03-log-privacy.md): a writer that joins
/// the fragments it is given into whole lines, passes each through the privacy scrub and hands the result
/// to `inner` with one `write_all`. A scrub per `write` call could never see a whole token: simplelog
/// writes one record as several calls (the time, the level, each formatted piece; `{:#x}` writes `0x`
/// and its digits separately). All three run-log writers are built on it: the writer thread's, the
/// direct fallback, and the debug-assertions one.
///
/// With the live switch `log_privacy` off everything is written as it is, as before this writer existed
/// (and its lines are counted as raw): no framing, so no length limit either. With the switch on, a line
/// over `scrub::MAX_LINE` is replaced by a placeholder, never cut. Write errors are dropped: logging must
/// never fail loudly, and `WriteLogger` could do nothing with them.
struct ScrubWrite<W: Write> {
    inner: W,
    framer: LineFramer,
    buf: Vec<u8>,
}

impl<W: Write> ScrubWrite<W> {
    fn new(inner: W) -> Self {
        Self { inner, framer: LineFramer::new(), buf: Vec::with_capacity(256) }
    }

    /// Scrub (or, with the switch off, keep), count and write one framed line.
    fn line(inner: &mut W, buf: &mut Vec<u8>, scrubbing: bool, framed: Framed) {
        buf.clear();
        match framed {
            Framed::Line(text, terminator) => {
                if scrubbing {
                    crate::privacy::sink_line(text, buf);
                } else {
                    buf.extend_from_slice(text);
                    crate::privacy::count_raw(1);
                }
                buf.extend_from_slice(terminator);
            }
            Framed::TooLong => {
                crate::privacy::count_long();
                buf.extend_from_slice(scrub::TOO_LONG_PLACEHOLDER.as_bytes());
                buf.push(b'\n');
            }
        }
        let _ = inner.write_all(buf);
    }

    /// `write` with the live switch's state handed in (`scrubbing`), so both ways can be tested.
    fn write_as(&mut self, scrubbing: bool, fragment: &[u8]) {
        // Taken apart first, so the closures can use `inner` and `buf` while `framer` is borrowed.
        let Self { inner, framer, buf } = self;
        if scrubbing {
            framer.push(fragment, &mut |framed| Self::line(inner, buf, true, framed));
            return;
        }
        // The switch is off: the bytes go out as they are, whatever the length of a line. Only what
        // the framer still holds from the time the switch was on has to be settled first.
        let mut rest = fragment;
        if framer.skipping() {
            // The tail of an over-long line that already got its placeholder: it goes by, to its newline.
            let cut = rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
            framer.push(&rest[..cut], &mut |_| {});
            rest = &rest[cut..];
            if rest.is_empty() {
                return;
            }
        }
        // The start of a line that was not finished yet goes out unscrubbed, like its rest (its newline,
        // which is still to come, counts it).
        framer.finish(&mut |framed| {
            if let Framed::Line(text, _) = framed {
                let _ = inner.write_all(text);
            }
        });
        let _ = inner.write_all(rest);
        let lines = rest.iter().filter(|b| **b == b'\n').count();
        if lines > 0 {
            crate::privacy::count_raw(lines as u64);
        }
    }

    /// `flush` with the live switch's state handed in.
    fn flush_as(&mut self, scrubbing: bool) -> std::io::Result<()> {
        let Self { inner, framer, buf } = self;
        framer.finish(&mut |framed| Self::line(inner, buf, scrubbing, framed));
        inner.flush()
    }
}

impl<W: Write> Write for ScrubWrite<W> {
    fn write(&mut self, fragment: &[u8]) -> std::io::Result<usize> {
        self.write_as(crate::solo_rules::live_log_privacy(), fragment);
        Ok(fragment.len())
    }

    /// Writes a pending unfinished line too. A partial line can only be pending inside a record, and
    /// simplelog calls `flush` only between records (under the same lock), so this never cuts a line
    /// in two; the writer thread's chunks end with a newline (see [`ThreadedLog`]).
    fn flush(&mut self) -> std::io::Result<()> {
        self.flush_as(crate::solo_rules::live_log_privacy())
    }
}

/// Release: the run log is written by its own thread. The 2026-12-02 two-PC run measured ~80-100 us of
/// game-thread time per line with the plain `File` (one write call per record), so a burst of 70 lines made
/// a 21-22 ms frame. simplelog hands one record over as several `write` calls, all under `WriteLogger`'s
/// lock and ending with a newline; they are joined here, so a record is one allocation and one channel
/// send of whole lines (before 2026-12-04 it was one of each per fragment). The writer thread scrubs every
/// line ([`ScrubWrite`]), writes everything queued and flushes whenever the queue runs dry, so at most the
/// records still in flight are lost if the game dies. The game thread never scrubs.
#[cfg(not(debug_assertions))]
enum ThreadedLog {
    Thread {
        tx: std::sync::mpsc::Sender<Vec<u8>>,
        /// The fragments of the record being written, until its newline.
        line: Vec<u8>,
    },
    /// The thread could not be started: scrub and write directly, on the logging thread.
    Direct(ScrubWrite<File>),
}

/// A record that grows past this without a newline is sent on in pieces (the writer thread's framer has
/// answered such a line with its placeholder long before, at `scrub::MAX_LINE`, and skips to its end
/// across the pieces, so no piece of an over-long line is scrubbed or written on its own; with the live
/// switch off the pieces are written one after the other as they are, which is the whole line).
#[cfg(not(debug_assertions))]
const THREAD_CHUNK_MAX: usize = 1024 * 1024;

#[cfg(not(debug_assertions))]
impl ThreadedLog {
    fn start(file: File) -> Self {
        let Ok(direct) = file.try_clone() else {
            return ThreadedLog::Direct(ScrubWrite::new(file));
        };
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let spawned = std::thread::Builder::new().name("usc-log-writer".into()).spawn(move || {
            let mut out = ScrubWrite::new(std::io::BufWriter::with_capacity(64 * 1024, file));
            while let Ok(first) = rx.recv() {
                let _ = out.write_all(&first);
                while let Ok(more) = rx.try_recv() {
                    let _ = out.write_all(&more);
                }
                let _ = out.flush();
            }
        });
        match spawned {
            Ok(_) => ThreadedLog::Thread { tx, line: Vec::with_capacity(256) },
            Err(_) => ThreadedLog::Direct(ScrubWrite::new(direct)),
        }
    }
}

#[cfg(not(debug_assertions))]
impl Write for ThreadedLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            ThreadedLog::Thread { tx, line } => {
                // No scrub here: this is the logging thread (often the game thread).
                line.extend_from_slice(buf);
                if line.ends_with(b"\n") || line.len() > THREAD_CHUNK_MAX {
                    let _ = tx.send(std::mem::replace(line, Vec::with_capacity(256)));
                }
                Ok(buf.len())
            }
            ThreadedLog::Direct(f) => f.write(buf),
        }
    }

    /// Hands on what is pending and nothing else. It must not wait for the writer thread: the crash
    /// filter calls it (crashdump.rs), and what is still queued when the process dies is lost, as before.
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            ThreadedLog::Thread { tx, line } => {
                if !line.is_empty() {
                    let _ = tx.send(std::mem::take(line));
                }
                Ok(())
            }
            ThreadedLog::Direct(f) => f.flush(),
        }
    }
}

/// A log-file writer that forces each record to disk (`sync_all`) right after writing it. A **hard**
/// crash (the native-Windows overlay DX12 access violation is one — not a Rust panic, so the panic hook
/// can't flush it) loses whatever the OS write cache hasn't persisted; without this, the log tail before
/// such a crash is lost (3 of 4 logs from the first friend test died with the tail gone — see
/// `docs/OVERLAY-RENDERING.md`). `File::flush` is a no-op (writes already go straight to the OS), so
/// durability needs the fsync. **Debug builds only** (`#[cfg(debug_assertions)]`, on for `dev`/`diag`,
/// off for `release`): a normal player's log keeps the buffered/no-fsync default with no perf cost, while
/// a diag crash-diagnosis run captures the death point. The cost is self-limiting — the overlay crash
/// fires at the *first* hooked Present (early), so only a handful of records get fsync'd before it dies,
/// not a sustained per-frame tax.
#[cfg(debug_assertions)]
struct DurableLog(File);

#[cfg(debug_assertions)]
impl Write for DurableLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(buf)?;
        let _ = self.0.sync_all(); // best-effort durability; logging must never fail loudly
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Initialize logging from the loaded config. Logs go under `<base>/unseamless-coop/logs/` (the
/// install dir, so they don't depend on the process cwd). Picks the level (verbose only when
/// `debug.enabled`), opens a fresh run log with the [`RunInfo`] header, prunes old logs, and
/// installs a panic hook that captures a backtrace.
pub fn init(config: &Config, base: &Path) {
    // First: the key of the player tags and this PC's scrubber, before anything can log or make a tag.
    crate::privacy::init(config);

    let level = if config.debug.enabled {
        config.debug.level.to_level_filter()
    } else {
        log::LevelFilter::Info
    };

    let run_id = run_id();
    // from_config redacts secrets internally — the header lands in a shareable log, so the type
    // makes it impossible to smuggle in an un-redacted config (and the password).
    let mut info = RunInfo::from_config(
        config,
        run_id.clone(),
        env!("CARGO_PKG_VERSION").to_string(),
        PROFILE.to_string(),
        // Baked by build.rs (see UNSEAMLESS_BUILD_ID there): the exact-source id, in every header.
        env!("UNSEAMLESS_BUILD_ID").to_string(),
        platform(),
        run_id.clone(),
    );
    // Which key the tags of this log were made with (the launcher compares it before it sends the log).
    info.privacy = crate::privacy::header_value();

    // Always set the panic hook, even if file logging fails to open.
    install_panic_hook();

    let dir = base.join(LOG_DIR);
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("unseamless-coop: cannot create {LOG_DIR}: {e}");
        return;
    }
    prune_old_logs(&dir);

    let path = dir.join(format!("unseamless_coop-{run_id}.log"));
    let mut file = match File::create(&path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("unseamless-coop: cannot create log {}: {e}", path.display());
            return;
        }
    };
    // The header is written directly, so it is scrubbed here (a value of a secret-named config key that
    // the redaction does not know, a path in a setting).
    let _ = file.write_all(crate::privacy::text(&info.header_block()).as_bytes());

    // Debug builds fsync each line (see [`DurableLog`]) so a hard crash can't lose the log tail;
    // release hands each record to a writer thread (see [`ThreadedLog`]). Either way a line passes the
    // privacy scrub on its way to the file ([`ScrubWrite`]).
    #[cfg(debug_assertions)]
    let file_writer = ScrubWrite::new(DurableLog(file));
    #[cfg(not(debug_assertions))]
    let file_writer = ThreadedLog::start(file);
    // Whether the file sink scrubs on the logging thread (said once in the log, see `privacy::log_start`).
    #[cfg(debug_assertions)]
    let inline = true;
    #[cfg(not(debug_assertions))]
    let inline = matches!(file_writer, ThreadedLog::Direct(_));

    let log_config = ConfigBuilder::new().set_time_format_rfc3339().build();
    // Tee into three sinks at the same level (so they all agree): the shareable run file, the
    // in-memory ring buffer the overlay's Log tab reads live (`crate::logbuf`), and the co-op
    // forward queue (`crate::forward`) — inert unless we're a forwarding client, then drained onto
    // the side-channel so the host aggregates this client's log.
    // `mut` is only exercised by the debug-only push below; release strips that, so allow it there.
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut loggers: Vec<Box<dyn SharedLogger>> = vec![
        WriteLogger::new(level, log_config, file_writer),
        crate::logbuf::ring_logger(level),
        crate::forward::forward_logger(level),
    ];
    // Debug-only: tee into the rig-guide queue so a running guide's `log_contains` predicates can see
    // log output. Inert (drops every record) until a guide enables it; stripped from release entirely.
    #[cfg(debug_assertions)]
    loggers.push(crate::guide_log::guide_logger(level));
    if CombinedLogger::init(loggers).is_err() {
        eprintln!("unseamless-coop: cannot initialize logger");
        return;
    }
    let _ = ACTIVE_RUN_ID.set(run_id.clone());
    let _ = ACTIVE_LOG_DIR.set(dir.clone());

    crate::privacy::log_start(inline);
    log::info!("logging at {level} -> {}", path.display());
    if !config.debug.enabled {
        log::info!("debug logging off; set [debug] enabled = true to capture verbose logs");
    }
}

/// Directory where this process writes its normal run log. Forwarded client-log artifacts use the
/// same folder so collecting `unseamless-coop/logs/` gets every machine's visible logs from the host.
pub fn active_log_dir() -> Option<PathBuf> {
    ACTIVE_LOG_DIR.get().cloned()
}

/// The run id used by the normal run log header and filename.
pub fn active_run_id() -> Option<String> {
    ACTIVE_RUN_ID.get().cloned()
}

/// Emit an `error!` line from inside an FFI **recovery branch** with no chance of itself unwinding
/// across the boundary. The log sinks lock mutexes and allocate, so a poisoned/contended sink can
/// panic; in a recovery branch (a firewall's `Err` arm, running in the same foreign-invoked frame)
/// that panic would escape the very boundary the firewall just contained. Same guard the panic hook
/// uses, lifted into a helper for the firewalls in app.rs / overlay.rs / input.rs / saves.rs. Cheap:
/// one `catch_unwind` on an already-cold path.
pub fn error_contained(args: std::fmt::Arguments) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| log::error!("{args}")));
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        // A panic inside the privacy scrub is contained where it happens (that one line becomes a
        // placeholder and is counted). Logging it from here would re-enter the very sink that is
        // scrubbing, and in the inline writer the logger's own lock, which this thread holds.
        if scrub::in_scrub() {
            return;
        }
        // The hook itself must never panic: a panic-while-panicking escalates to an immediate
        // abort, which the FFI firewall's catch_unwind (app.rs) cannot intercept. Capturing a
        // backtrace, formatting, and writing to the log file all allocate and could fail, so
        // swallow any failure here — degrade to "no log line", never to an abort.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // force_capture works regardless of RUST_BACKTRACE; symbol quality depends on the
            // build profile (use `--profile diag` for readable frames).
            let backtrace = std::backtrace::Backtrace::force_capture();
            log::error!("PANIC: {info}\nbacktrace:\n{backtrace}");
        }));
    }));
}

/// Sortable run id: epoch seconds + process id (uniqueness across concurrent launches).
fn run_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}-{}", std::process::id())
}

fn platform() -> String {
    let base = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    // We're a Windows PE; if these Proton/Steam vars are present we're under Proton on Linux.
    let proton = std::env::var_os("STEAM_COMPAT_DATA_PATH").is_some()
        || std::env::var_os("WINEPREFIX").is_some();
    if proton {
        format!("{base} (proton)")
    } else {
        base
    }
}

/// Keep only the newest [`KEEP_LOGS`] run logs; remove the rest. Run-id filenames sort
/// chronologically, so lexical order is age order.
fn prune_old_logs(dir: &PathBuf) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    n.starts_with("unseamless_coop-")
                        && !n.starts_with("unseamless_coop-forwarded-")
                        && n.ends_with(".log")
                })
        })
        .collect();
    logs.sort();
    // Leave room for the new file we're about to create.
    let keep = KEEP_LOGS.saturating_sub(1);
    if logs.len() > keep {
        for old in &logs[..logs.len() - keep] {
            let _ = fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholder_line() -> Vec<u8> {
        format!("{}\n", scrub::TOO_LONG_PLACEHOLDER).into_bytes()
    }

    #[test]
    fn with_the_switch_on_lines_are_framed_scrubbed_and_limited() {
        // A made-up id: the constant upper half of an individual account's id and an account number.
        let id = (0x0110_0001u64 << 32) | 0x0031_4159;
        let mut w = ScrubWrite::new(Vec::new());
        // One record reaches the writer in fragments; `{:#x}` arrives as "0x" and its digits.
        for fragment in ["10:00 [INFO] key=0x", &format!("{id:x}"), " done\n"] {
            w.write_as(true, fragment.as_bytes());
        }
        let tag = unseamless_core::diagnostics::peer_tag(id);
        assert_eq!(String::from_utf8(w.inner.clone()).unwrap(), format!("10:00 [INFO] key={tag} done\n"));
        // A line over the limit becomes the placeholder; the line after it is whole.
        w.inner.clear();
        let mut long = vec![b'x'; scrub::MAX_LINE + 1];
        long.push(b'\n');
        w.write_as(true, &long);
        w.write_as(true, b"next\n");
        assert_eq!(w.inner, [placeholder_line(), b"next\n".to_vec()].concat());
        // An unfinished line waits for its end; a flush writes it.
        w.inner.clear();
        w.write_as(true, b"half");
        assert!(w.inner.is_empty());
        w.flush_as(true).unwrap();
        assert_eq!(w.inner, b"half");
    }

    #[test]
    fn with_the_switch_off_everything_is_written_as_it_is() {
        let mut w = ScrubWrite::new(Vec::new());
        // A line over the scrub's limit is written whole (before the scrub existed it was, too): in one
        // piece, and in pieces with no newline for longer than the limit.
        let mut long = vec![b'x'; scrub::MAX_LINE + 100];
        long.push(b'\n');
        w.write_as(false, &long);
        assert_eq!(w.inner, long);
        w.inner.clear();
        for piece in long.chunks(1000) {
            w.write_as(false, piece);
        }
        w.write_as(false, b"next\n");
        assert_eq!(w.inner, [long.clone(), b"next\n".to_vec()].concat());
        // Fragments are not held back, and an old-shape tag stays as it was written.
        w.inner.clear();
        w.write_as(false, b"from peer-0a1b2c3d");
        assert_eq!(w.inner, b"from peer-0a1b2c3d");
        w.write_as(false, b" end\r\n");
        w.flush_as(false).unwrap();
        assert_eq!(w.inner, b"from peer-0a1b2c3d end\r\n");
    }

    #[test]
    fn switching_off_inside_a_line_loses_and_repeats_nothing() {
        // The start of a line was taken with the switch on, its end comes with the switch off.
        let mut w = ScrubWrite::new(Vec::new());
        w.write_as(true, b"begun ");
        w.write_as(false, b"and ended\nsecond\n");
        assert_eq!(w.inner, b"begun and ended\nsecond\n");
        // An over-long line got its placeholder with the switch on: its tail is not written after it.
        let mut w = ScrubWrite::new(Vec::new());
        w.write_as(true, &vec![b'x'; scrub::MAX_LINE + 1]);
        w.write_as(false, b"still that line");
        w.write_as(false, b", its end\nafter\n");
        assert_eq!(w.inner, [placeholder_line(), b"after\n".to_vec()].concat());
        // And back on: framing starts again with the next fragment.
        w.inner.clear();
        w.write_as(false, b"raw\n");
        w.write_as(true, b"scrubbed ");
        w.write_as(true, b"again\n");
        assert_eq!(w.inner, b"raw\nscrubbed again\n");
    }
}
