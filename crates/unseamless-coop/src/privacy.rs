//! Log privacy on this PC: the key of the player tags, the scrubber of the log sinks, and their counters
//! (docs/plans/2026-12-04/03-log-privacy.md). The rules themselves are `unseamless_core::scrub`.
//!
//! What leaves this PC (the run log through the launcher's log sending, the lines forwarded to the host)
//! must not carry a raw Steam ID, a user folder name or a secret. Two layers:
//! - Statements print a tag, never an id. **Rule for new code:** a statement that prints a player id uses
//!   `unseamless_core::diagnostics::peer_tag`, [`word`] or `unseamless_core::scrub::hex_head`. A bare
//!   32-bit account id has no shape any sink could recognise, so a statement that could print one must
//!   not print it at all.
//! - The sinks scrub what statements still let through ([`sink_line`] for the run file on the writer
//!   thread, [`forward_text`] for forwarded lines), behind the live switch `log_privacy`. The key, the
//!   header and the statements are not switchable: a change mid-run would split one player into two tags.
//!
//! Nothing in the sink functions logs (they run inside the logger).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use unseamless_core::config::Config;
use unseamless_core::scrub::{self, Hits, Scrubber, Tags};
use unseamless_core::{crypto, diagnostics};

/// This PC's scrubber: the shape rules, this PC's own profile folders and (after [`init`]) the lobby
/// token of the configured password. Tags come from the process key.
static SCRUB: OnceLock<Scrubber> = OnceLock::new();

fn scrubber() -> &'static Scrubber {
    // A call before `init` still scrubs (shapes and folders; no lobby token literal).
    SCRUB.get_or_init(|| Scrubber::from_env(Tags::Global))
}

static INIT: AtomicBool = AtomicBool::new(false);
/// What `init` found, for [`log_start`] (the logger is not up when `init` runs).
static SHARED: AtomicBool = AtomicBool::new(false);
static KEY_SET: AtomicBool = AtomicBool::new(false);
static STORED: AtomicBool = AtomicBool::new(false);
static LITERALS: AtomicUsize = AtomicUsize::new(0);

/// Set the tag key and build the scrubber. The first call of `logger::init`, before anything can log
/// or make a tag. Nothing here logs and nothing here can fail: every step has a value to fall back on.
///
/// The key is derived from the co-op password, so the other PC of a session makes the same tags. A
/// password that is too short never keys a tag: the key is random for this run (the game stops at the
/// password guard a moment later anyway).
pub fn init(config: &Config) {
    if INIT.swap(true, Ordering::SeqCst) {
        return;
    }
    let shared = config.password_is_valid();
    let key = if shared { crypto::peer_tag_key(&config.session.password) } else { crate::config::random_key() };
    let set = diagnostics::set_tag_key(key, shared);
    let mut scrubber = Scrubber::from_env(Tags::Global);
    if shared {
        // The lobby token is public on Steam but says which lobby is this group's; no statement prints
        // it today, and none will get it into a log.
        scrubber.add_secret_literal(&crypto::lobby_discovery_token(&config.session.password), "<lobby-token>");
    }
    let stored = SCRUB.set(scrubber).is_ok();
    SHARED.store(shared, Ordering::Relaxed);
    KEY_SET.store(set, Ordering::Relaxed);
    STORED.store(stored, Ordering::Relaxed);
    LITERALS.store(self::scrubber().literal_count(), Ordering::Relaxed);
}

/// The fingerprint of the tag key as every line of this process prints it: 4 hex digits exactly when
/// the key came from the password and was set before any tag was made, else `random`.
pub fn kf() -> String {
    diagnostics::tag_key_fingerprint()
}

/// The run-log header's `privacy` value.
pub fn header_value() -> String {
    format!("keyed-1 kf={}, user folders masked", kf())
}

/// The start lines of the run log (called by `logger::init` once the logger is up). `inline`: the
/// file sink scrubs on the logging thread (debug-assertions builds, or the writer thread did not start).
pub fn log_start(inline: bool) {
    let on = if crate::solo_rules::live_log_privacy() { "on" } else { "off" };
    log::info!(
        "log privacy: {on} (live switch log_privacy), key kf={}, profile folders known: {}",
        kf(),
        LITERALS.load(Ordering::Relaxed)
    );
    let shared = SHARED.load(Ordering::Relaxed);
    if !shared {
        log::warn!("log privacy: the co-op password is too short; tags use a random key for this run");
    }
    if shared && !KEY_SET.load(Ordering::Relaxed) {
        log::warn!("log privacy: a tag was made before start-up; tags use a random key for this run");
    }
    if !STORED.load(Ordering::Relaxed) {
        log::warn!("log privacy: the scrubber was built before start-up; the lobby token is not masked");
    }
    if inline {
        log::info!("log privacy: scrubbing on the logging thread (no writer thread)");
    }
}

/// A text a statement is about to print, scrubbed with this PC's folders and the shape rules. Always
/// on (not behind the live switch) and contained.
pub fn text(text: &str) -> String {
    scrub::contained_text(scrubber(), text, &mut Hits::default())
}

/// A path a statement is about to print ([`text`] under the name that says why).
pub fn path(text: &str) -> String {
    self::text(text)
}

/// A 64-bit value that may be a player id (a register, a field of a game object): its tag when it is
/// one, else the value as hex.
pub fn word(value: u64) -> String {
    if scrub::is_steam_id(value) { diagnostics::peer_tag(value) } else { format!("{value:#x}") }
}

static LINES: AtomicU64 = AtomicU64::new(0);
/// Lines written as they are (the live switch was off).
static RAW_LINES: AtomicU64 = AtomicU64::new(0);
static ID_LINES: AtomicU64 = AtomicU64::new(0);
static PATH_LINES: AtomicU64 = AtomicU64::new(0);
static SECRET_LINES: AtomicU64 = AtomicU64::new(0);
static OLD_TAG_LINES: AtomicU64 = AtomicU64::new(0);
static LONG_LINES: AtomicU64 = AtomicU64::new(0);
static NS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Lines whose scrub took more than a millisecond.
static SLOW_LINES: AtomicU64 = AtomicU64::new(0);
const SLOW_NS: u64 = 1_000_000;
/// The first lines the sink caught an id in, as scrubbed: they name the statements that still print one.
static FIRST: Mutex<Vec<String>> = Mutex::new(Vec::new());
const FIRST_KEPT: usize = 8;
const FIRST_CHARS: usize = 100;

/// The file sinks: scrub one run-log line (without its terminator) into `out`, count it and time it.
/// Appends to `out`; never logs.
pub fn sink_line(line: &[u8], out: &mut Vec<u8>) {
    LINES.fetch_add(1, Ordering::Relaxed);
    if line.len() > scrub::MAX_LINE {
        // Cannot happen behind the framer (it reports such a line itself, see `count_long`); kept for a
        // direct caller. The contained scrub writes the placeholder.
        LONG_LINES.fetch_add(1, Ordering::Relaxed);
    }
    let from = out.len();
    let mut hits = Hits::default();
    let started = Instant::now();
    scrub::contained_line_bytes(scrubber(), line, out, &mut hits);
    let ns = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    NS_TOTAL.fetch_add(ns, Ordering::Relaxed);
    if ns > SLOW_NS {
        SLOW_LINES.fetch_add(1, Ordering::Relaxed);
    }
    if hits.paths > 0 {
        PATH_LINES.fetch_add(1, Ordering::Relaxed);
    }
    if hits.secrets > 0 {
        SECRET_LINES.fetch_add(1, Ordering::Relaxed);
    }
    if hits.old_tags > 0 {
        OLD_TAG_LINES.fetch_add(1, Ordering::Relaxed);
    }
    if hits.ids() > 0 {
        ID_LINES.fetch_add(1, Ordering::Relaxed);
        // Skipped when busy or poisoned: this must never wait or panic inside the logger.
        if let Ok(mut first) = FIRST.try_lock()
            && first.len() < FIRST_KEPT
        {
            first.push(String::from_utf8_lossy(&out[from..]).chars().take(FIRST_CHARS).collect());
        }
    }
}

/// The file sinks with the live switch off: `lines` lines were written as they are.
pub fn count_raw(lines: u64) {
    LINES.fetch_add(lines, Ordering::Relaxed);
    RAW_LINES.fetch_add(lines, Ordering::Relaxed);
}

/// The file sinks: the framer gave up on a line over `scrub::MAX_LINE` (a placeholder was written).
pub fn count_long() {
    LINES.fetch_add(1, Ordering::Relaxed);
    LONG_LINES.fetch_add(1, Ordering::Relaxed);
}

/// The forward sink: a record on its way to the host (the guest's co-op driver thread). With the live
/// switch off it goes as it is; the host scrubs on arrival either way.
pub fn forward_text(message: String) -> String {
    if crate::solo_rules::live_log_privacy() {
        scrub::contained_text(scrubber(), &message, &mut Hits::default())
    } else {
        message
    }
}

/// The diag report's `log privacy` section. `id_catch_lines` above 0 means a statement still prints a
/// raw id (the sink caught it; `first_id_catches` names the lines); path catches are expected.
pub fn fields() -> Vec<(&'static str, String)> {
    let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    let (lines, raw) = (load(&LINES), load(&RAW_LINES));
    let first = FIRST.lock().unwrap_or_else(|p| p.into_inner());
    let first = if first.is_empty() { "(none)".to_string() } else { first.join(" | ") };
    vec![
        ("switch", if crate::solo_rules::live_log_privacy() { "on" } else { "off" }.to_string()),
        ("key", format!("kf={}", kf())),
        ("lines", lines.to_string()),
        ("raw_lines", raw.to_string()),
        ("id_catch_lines", load(&ID_LINES).to_string()),
        ("first_id_catches", first),
        ("path_catch_lines", load(&PATH_LINES).to_string()),
        ("secret_catch_lines", load(&SECRET_LINES).to_string()),
        ("old_tag_lines", load(&OLD_TAG_LINES).to_string()),
        ("dropped_long_lines", load(&LONG_LINES).to_string()),
        ("scrub_panics", scrub::scrub_panics().to_string()),
        ("scrub_avg_ns", (load(&NS_TOTAL) / lines.saturating_sub(raw).max(1)).to_string()),
        ("slow_lines", load(&SLOW_LINES).to_string()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up id: the constant upper half of an individual account's id and an account number.
    fn made_up_id(account: u32) -> u64 {
        (0x0110_0001u64 << 32) | account as u64
    }

    #[test]
    fn word_tags_ids_and_prints_the_rest_as_hex() {
        let id = made_up_id(0x0012_3456);
        assert_eq!(word(id), diagnostics::peer_tag(id));
        assert!(word(id).starts_with("peer-k"));
        assert_eq!(word(0), "0x0");
        assert_eq!(word(0x7ff6_abcd_1234), "0x7ff6abcd1234");
        // One below and one above the id range are plain numbers.
        assert_eq!(word(made_up_id(0) - 1), format!("{:#x}", made_up_id(0) - 1));
        assert_eq!(word(made_up_id(u32::MAX) + 1), format!("{:#x}", made_up_id(u32::MAX) + 1));
    }

    #[test]
    fn the_sink_scrubs_counts_and_remembers_the_first_id_lines() {
        let id = made_up_id(77);
        let (lines, ids) = (LINES.load(Ordering::Relaxed), ID_LINES.load(Ordering::Relaxed));
        let mut out = b"kept:".to_vec();
        sink_line(format!("steam: own SteamID {id} seen").as_bytes(), &mut out);
        assert_eq!(String::from_utf8(out).unwrap(), format!("kept:steam: own SteamID {} seen", diagnostics::peer_tag(id)));
        assert!(LINES.load(Ordering::Relaxed) > lines && ID_LINES.load(Ordering::Relaxed) > ids);
        let all = fields();
        let get = |key: &str| all.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone()).unwrap();
        assert!(get("first_id_catches").contains("steam: own SteamID peer-k"), "{}", get("first_id_catches"));
        assert!(!get("first_id_catches").contains(&id.to_string()));
        // The section's keys, in the order the proof run reads them; the longest have 18 characters.
        let keys: Vec<&str> = all.iter().map(|(k, _)| *k).collect();
        assert_eq!(
            keys,
            [
                "switch",
                "key",
                "lines",
                "raw_lines",
                "id_catch_lines",
                "first_id_catches",
                "path_catch_lines",
                "secret_catch_lines",
                "old_tag_lines",
                "dropped_long_lines",
                "scrub_panics",
                "scrub_avg_ns",
                "slow_lines"
            ]
        );
        assert_eq!(keys.iter().map(|k| k.len()).max(), Some(18));
        // An ordinary line passes unchanged; the statement helpers scrub too.
        let mut out = Vec::new();
        sink_line(b"an ordinary line", &mut out);
        assert_eq!(out, b"an ordinary line");
        assert_eq!(text(&format!("id {id:#x}")), format!("id {}", diagnostics::peer_tag(id)));
        assert_eq!(path("/home/deck/x"), "/home/<user>/x");
        assert_eq!(forward_text(format!("raw {id}")), format!("raw {}", diagnostics::peer_tag(id)));
    }
}
