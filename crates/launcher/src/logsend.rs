//! Send a session's logs to the group's Discord channel when the game closes, so a tester never
//! has to collect and send anything.
//!
//! On by the presence of `unseamless-coop/log_webhook.txt` next to the launcher (the first line: a
//! Discord webhook link). That file is private: it goes into a friend's first-install zip and the
//! release owner's own test folder, never into a public build or the repo (anyone holding the
//! link can post to that one channel).
//!
//! After the game exits, the launcher zips this session's files (the launcher log and the mod log
//! the game process wrote, picked by its process id) and posts them with a one-line summary: the
//! game's exit code (a crash shows as a large `0xC...` code), how long it ran, and whether Windows
//! wrote a crash dump. The dump itself is not sent (large, and it holds the game's whole memory).
//! A failed send is logged and dropped: it never blocks anything.
//!
//! **Nothing is sent as it lies on disk** (docs/plans/2026-12-04/03-log-privacy.md). Every file is
//! first copied, line by line through the privacy scrub, into a staging folder
//! (`unseamless-coop/send-<game pid>/`), and only those copies are zipped ([`stage`]). A line an
//! independent check still objects to after the scrub is replaced by a placeholder in the copy and
//! the upload goes ahead; the whole send is refused only when staging itself fails. Of
//! `launcher.log`, which is never truncated, only this session's part is staged
//! ([`session_tail`]). Player tags are keyed with the co-op password read at send time, the way
//! the mod keys them; a run log written under another key gets its leftovers masked instead.

use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use unseamless_core::scrub::{self, Hits, Scrubber, Tags};

/// The private file that holds the webhook link.
pub const WEBHOOK_FILE: &str = "log_webhook.txt";
/// Discord's attachment limit without boosts is larger; stay well under it.
const MAX_UPLOAD: usize = 8 * 1024 * 1024;

/// The webhook link from `dir/unseamless-coop/log_webhook.txt` (first line), if it is a Discord
/// webhook, and the tester's name for the summary line (second line; "tester" when absent).
pub fn webhook(dir: &Path) -> Option<((String, String), String)> {
    let text = std::fs::read_to_string(dir.join("unseamless-coop").join(WEBHOOK_FILE)).ok()?;
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let target = parse_webhook(lines.next()?)?;
    let name: String = lines.next().unwrap_or("tester").chars().filter(|c| !c.is_control() && *c != '*' && *c != '@').take(40).collect();
    Some((target, name))
}

/// `https://discord.com/api/webhooks/<id>/<token>` (or discordapp.com) -> (host, path). Anything
/// else is refused: logs only ever go to a Discord webhook.
pub fn parse_webhook(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    if !matches!(host, "discord.com" | "discordapp.com" | "canary.discord.com" | "ptb.discord.com") {
        return None;
    }
    let tail = path.strip_prefix("api/webhooks/")?;
    let mut parts = tail.split('/');
    let id = parts.next()?;
    let token = parts.next()?;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) || token.is_empty() || parts.next().is_some() {
        return None;
    }
    if !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    Some((host.to_string(), format!("/api/webhooks/{id}/{token}?wait=true")))
}

/// What a session left behind, for the summary line.
pub struct Session {
    pub game_pid: u32,
    pub exit_code: u32,
    pub ran_for: Duration,
    pub label: String,
}

/// What [`stage`] made: scrubbed copies of this session's logs, and what the scrub found in them.
pub struct Staged {
    /// The staging folder (`unseamless-coop/send-<game pid>`). The caller removes it.
    pub folder: PathBuf,
    /// The staged files, relative to the folder, with `/` (`launcher.log`, `logs/<name>`).
    pub names: Vec<String>,
    /// What the scrub changed, summed over the staged files.
    pub hits: Hits,
    /// Lines the check objected to after the scrub; they were replaced by a placeholder.
    pub withheld: u64,
    /// The tag key's fingerprint as the mod prints it (`kf=1a2b`), or `none` without a valid password.
    pub key: String,
    /// Run logs whose header names another key: their leftovers were masked, not tagged.
    pub key_mismatch: u32,
    /// Inputs that could not be read and were left out.
    pub skipped: u32,
}

impl Staged {
    /// The line for `launcher.log`.
    pub fn note(&self) -> String {
        format!(
            "logs: scrubbed {} file(s) before sending (ids {}, user folders {}, old tags {}, secrets {}, withheld {}; key {}, key mismatch {}, skipped {})",
            self.names.len(),
            self.hits.ids(),
            self.hits.paths,
            self.hits.old_tags,
            self.hits.secrets,
            self.withheld,
            self.key,
            self.key_mismatch,
            self.skipped
        )
    }
}

/// How many lines of `launcher.log` are sent at most (live maximum between two starts: about 50).
const LAUNCHER_TAIL_MAX: usize = 400;

/// Where this session's part of `launcher.log` starts: at the second-last line that contains
/// `] launcher start` (the second-last keeps the update hand-over, where a replaced launcher starts
/// the new one; 0 when there are fewer than two), but never more than the last 400 lines.
pub fn session_tail(lines: &[&[u8]]) -> usize {
    const START: &[u8] = b"] launcher start";
    let mut starts = lines.iter().enumerate().rev().filter(|(_, line)| line.windows(START.len()).any(|w| w == START));
    let second_last = starts.nth(1).map_or(0, |(index, _)| index);
    second_last.max(lines.len().saturating_sub(LAUNCHER_TAIL_MAX))
}

/// The key fingerprint a run log's header names: the text between `kf=` and the next `,`, space or
/// line end on the first line that starts with `privacy     = keyed-1` (the header line, which comes
/// before the config block). `head` is the file's first 4096 bytes.
pub fn header_kf(head: &[u8]) -> Option<String> {
    const LINE: &[u8] = b"privacy     = keyed-1";
    let line = head.split(|b| *b == b'\n').find(|line| line.starts_with(LINE))?;
    let at = line.windows(3).position(|w| w == b"kf=")? + 3;
    let rest = &line[at..];
    let end = rest.iter().position(|b| matches!(*b, b',' | b' ' | b'\r')).unwrap_or(rest.len());
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// A writer that remembers that a write failed, so a failed copy can be told apart: the staging
/// folder (refuse the send) or the input (leave that file out).
struct Tracked<W: Write> {
    inner: W,
    failed: bool,
}

impl<W: Write> Write for Tracked<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf).inspect_err(|_| self.failed = true)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush().inspect_err(|_| self.failed = true)
    }
}

/// How one input ended.
enum Copied {
    Staged(scrub::FileStats),
    /// The input could not be read: it is left out and counted.
    Skipped,
}

/// Copy one input through the scrub into the staging folder. `Err`: the staging folder could not be
/// written (the `io::Error` text, which names no path).
fn stage_one(scrubber: &Scrubber, input: &mut dyn std::io::BufRead, to: &Path) -> Result<Copied, String> {
    let file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut out = Tracked { inner: BufWriter::new(file), failed: false };
    let copied = scrub::copy_scrubbed(scrubber, input, &mut out, true);
    let flushed = out.flush();
    let failed = out.failed;
    drop(out);
    match (copied, flushed) {
        (Ok(stats), Ok(())) => Ok(Copied::Staged(stats)),
        (Err(e), _) | (_, Err(e)) if failed => {
            let _ = std::fs::remove_file(to);
            Err(e.to_string())
        }
        _ => {
            // The input broke off: no half-written copy stays.
            let _ = std::fs::remove_file(to);
            Ok(Copied::Skipped)
        }
    }
}

/// Make scrubbed copies of this session's logs in `folder/send-<game pid>/` (`folder` is
/// `<launcher dir>/unseamless-coop`): this session's part of `launcher.log`, and every
/// `logs/*-<game pid>.log`. The originals are never zipped. `password` is the co-op password when
/// the config holds a valid one: it keys the tags as the mod does.
///
/// `Err`: nothing can be sent. Either there is no log at all, or the staging folder could not be
/// written (`staging the logs: <why>`); the folder is removed again in both cases. An input that
/// cannot be opened or read is no failure: it is left out and counted.
pub fn stage(folder: &Path, game_pid: u32, password: Option<&str>) -> Result<Staged, String> {
    let own = format!("send-{game_pid}");
    let staging = folder.join(&own);
    // Left by an interrupted send (nothing else makes that name): `send-` followed only by digits.
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let digits = name.strip_prefix("send-").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
            if digits && entry.path().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    let refuse = |why: String| {
        let _ = std::fs::remove_dir_all(&staging);
        format!("staging the logs: {why}")
    };
    if staging.exists() {
        // This send's own folder could not be removed above: its old contents would be sent along.
        return Err(refuse("an older staging folder could not be removed".to_string()));
    }
    std::fs::create_dir_all(staging.join("logs")).map_err(|e| refuse(e.to_string()))?;

    // The key of the tags: the one the mod derives from the same password, or none.
    let (tags, key) = match password {
        Some(password) => {
            let key = unseamless_core::crypto::peer_tag_key(password);
            (Tags::Key(key), format!("kf={}", unseamless_core::crypto::key_fingerprint(&key)))
        }
        None => (Tags::Mask, "none".to_string()),
    };
    let keyed = password.is_some();
    let scrubber = Scrubber::from_env(tags);
    let masker = Scrubber::from_env(Tags::Mask);

    let mut staged = Staged { folder: staging.clone(), names: Vec::new(), hits: Hits::default(), withheld: 0, key, key_mismatch: 0, skipped: 0 };
    let take = |staged: &mut Staged, name: String, copied: Copied| match copied {
        Copied::Staged(stats) => {
            staged.names.push(name);
            staged.hits.add(&stats.hits);
            staged.withheld += stats.withheld;
        }
        Copied::Skipped => staged.skipped += 1,
    };

    // The launcher log: only this session's part (the file is never truncated).
    match std::fs::read(folder.join("launcher.log")) {
        Ok(bytes) => {
            let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
            let kept = lines[session_tail(&lines)..].concat();
            let copied = stage_one(&scrubber, &mut kept.as_slice(), &staging.join("launcher.log")).map_err(&refuse)?;
            take(&mut staged, "launcher.log".to_string(), copied);
        }
        // Missing or unreadable: left out and counted, like any other input.
        Err(_) => staged.skipped += 1,
    }

    // The mod's log(s) of this game process.
    let suffix = format!("-{game_pid}.log");
    let mut names: Vec<String> = std::fs::read_dir(folder.join("logs"))
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(&suffix)).collect())
        .unwrap_or_default();
    names.sort();
    for name in names {
        let path = folder.join("logs").join(&name);
        if !path.is_file() {
            continue;
        }
        let mut head = [0u8; 4096];
        let opened = std::fs::File::open(&path).and_then(|mut file| {
            let mut filled = 0;
            while filled < head.len() {
                match file.read(&mut head[filled..])? {
                    0 => break,
                    n => filled += n,
                }
            }
            file.seek(SeekFrom::Start(0))?;
            Ok((file, filled))
        });
        let Ok((file, filled)) = opened else {
            staged.skipped += 1;
            continue;
        };
        // Which scrubber: the keyed one for a log of the same key (or of a build that named none);
        // for a log written under another key (another password, or a random key) the masking one,
        // so one file never holds tags of two keys.
        let own_key = match header_kf(&head[..filled]) {
            _ if !keyed => true,
            None => true,
            Some(kf) => staged.key == format!("kf={kf}"),
        };
        if !own_key {
            staged.key_mismatch += 1;
        }
        let which = if keyed && own_key { &scrubber } else { &masker };
        let copied = stage_one(which, &mut BufReader::new(file), &staging.join("logs").join(&name)).map_err(&refuse)?;
        take(&mut staged, format!("logs/{name}"), copied);
    }

    if staged.names.is_empty() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("no log files to send".to_string());
    }
    Ok(staged)
}

/// Zip this session's logs and post them. `Ok(text)` says what was sent; `Err` why not. `note` is
/// handed one line for the launcher's own log: what the scrub found in the copies that are sent.
pub fn send(dir: &Path, session: &Session, note: &dyn Fn(&str)) -> Result<String, String> {
    let ((host, path), _) = webhook(dir).ok_or("no log webhook configured")?;
    let folder = dir.join("unseamless-coop");

    // Scrubbed copies of this session's files; the originals are never zipped.
    let staged = stage(&folder, session.game_pid, crate::update::config_password(dir).as_deref())?;
    note(&staged.note());
    let zip = folder.join(format!("session-{}.zip", session.game_pid));
    let _ = std::fs::remove_file(&zip);
    let mut tar = Command::new(r"C:\Windows\System32\tar.exe");
    tar.args(["-a", "-c", "-f"]).arg(&zip).arg("-C").arg(&staged.folder);
    for name in &staged.names {
        tar.arg(name);
    }
    hide_window(&mut tar);
    let status = tar.status();
    let _ = std::fs::remove_dir_all(&staged.folder);
    let status = status.map_err(|e| format!("zipping the logs: {e}"))?;
    if !status.success() {
        return Err("zipping the logs failed".to_string());
    }
    let bytes = std::fs::read(&zip).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&zip);
    if bytes.len() > MAX_UPLOAD {
        return Err(format!("the logs are too large to send ({} bytes)", bytes.len()));
    }

    let dump = std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join("CrashDumps").join(format!("eldenring.exe.{}.dmp", session.game_pid)))
        .is_some_and(|p| p.is_file());
    let text = summary(session, dump, staged.withheld);
    let boundary = format!("unseamless{:016x}", session.game_pid as u64 ^ (bytes.len() as u64).rotate_left(17));
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n").as_bytes());
    body.extend_from_slice(format!("{{\"content\":{}}}\r\n", json_string(&text)).as_bytes());
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"session-{}.zip\"\r\nContent-Type: application/zip\r\n\r\n", session.game_pid)
            .as_bytes(),
    );
    body.extend_from_slice(&bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let headers = format!("Content-Type: multipart/form-data; boundary={boundary}");
    let (status, _) = crate::update::https_request(&host, "POST", &path, &headers, &body, 256 * 1024)?;
    if !(200..300).contains(&status) {
        return Err(format!("Discord answered HTTP {status}"));
    }
    Ok(format!("sent {} file(s), {} KB", staged.names.len(), bytes.len() / 1024))
}

/// One Discord line about the session. `withheld`: lines the privacy check replaced in what was sent.
pub fn summary(s: &Session, crash_dump: bool, withheld: u64) -> String {
    let minutes = s.ran_for.as_secs() / 60;
    let seconds = s.ran_for.as_secs() % 60;
    let verdict = if s.exit_code == 0 {
        "closed normally".to_string()
    } else if s.exit_code >= 0xC000_0000 {
        format!("**CRASHED** (exit code {:#x})", s.exit_code)
    } else {
        format!("closed with exit code {:#x}", s.exit_code)
    };
    let withheld = if withheld > 0 { format!(" ({withheld} lines withheld by the privacy check)") } else { String::new() };
    format!(
        "Session log from **{}**: the game {verdict} after {minutes} min {seconds} s{}{withheld}.",
        s.label,
        if crash_dump { "; Windows wrote a crash dump on that PC" } else { "" }
    )
}

/// A JSON string literal.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Run a console tool without flashing a console window (the launcher has none).
fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_discord_webhook_links_are_accepted() {
        let ok = parse_webhook("https://discord.com/api/webhooks/123/abc-DEF_9").unwrap();
        assert_eq!(ok, ("discord.com".to_string(), "/api/webhooks/123/abc-DEF_9?wait=true".to_string()));
        assert!(parse_webhook("http://discord.com/api/webhooks/123/abc").is_none(), "no plain http");
        assert!(parse_webhook("https://evil.example/api/webhooks/123/abc").is_none(), "other hosts");
        assert!(parse_webhook("https://discord.com.evil.example/api/webhooks/123/abc").is_none());
        assert!(parse_webhook("https://discord.com/api/webhooks/abc/def").is_none(), "id must be digits");
        assert!(parse_webhook("https://discord.com/api/webhooks/123/abc/extra").is_none());
        assert!(parse_webhook("https://discord.com/api/webhooks/123/a?b=c").is_none());
    }

    #[test]
    fn the_summary_says_how_the_game_ended() {
        let s = |code| Session { game_pid: 1, exit_code: code, ran_for: Duration::from_secs(125), label: "Partner".into() };
        assert_eq!(summary(&s(0), false, 0), "Session log from **Partner**: the game closed normally after 2 min 5 s.");
        assert!(summary(&s(0xC000_0374), true, 0).contains("**CRASHED** (exit code 0xc0000374)"));
        assert!(summary(&s(0xC000_0374), true, 0).contains("crash dump"));
        assert_eq!(
            summary(&s(0), false, 3),
            "Session log from **Partner**: the game closed normally after 2 min 5 s (3 lines withheld by the privacy check)."
        );
        assert!(summary(&s(0xC000_0374), true, 1).ends_with("crash dump on that PC (1 lines withheld by the privacy check)."));
        assert_eq!(json_string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }

    #[test]
    fn session_tail_starts_at_the_second_last_start() {
        let tail = |text: &str| {
            let lines: Vec<&[u8]> = text.as_bytes().split_inclusive(|b| *b == b'\n').collect();
            session_tail(&lines)
        };
        let start = "[1] launcher start (build for ELDEN RING 2.7.2.0)\n";
        // No start line, one start line: everything.
        assert_eq!(tail(""), 0);
        assert_eq!(tail("[1] a\n[2] b\n"), 0);
        assert_eq!(tail(&format!("[1] old\n{start}[2] b\n")), 0);
        // Two: from the first of them (the update hand-over stays in).
        assert_eq!(tail(&format!("[1] old\n{start}[2] update: started the new launcher\n{start}[3] game\n")), 1);
        // Five: from the second-last.
        let five = format!("{start}[1] a\n{start}[2] b\n{start}[3] c\n{start}[4] d\n{start}[5] e\n");
        assert_eq!(tail(&five), 6);
        // A line that only mentions a start is no start line.
        assert_eq!(tail(&format!("{start}[2] waiting for the launcher start\n{start}")), 0);
        // Never more than the last 400 lines.
        let long = format!("{start}{}{start}[9] end\n", "[5] line\n".repeat(1000));
        assert_eq!(tail(&long), 1003 - 400);
        let long = format!("{}{start}[8] x\n{start}[9] end\n", "[5] line\n".repeat(1000));
        assert_eq!(tail(&long), 1000);
    }

    #[test]
    fn header_kf_reads_the_fingerprint() {
        let header = |privacy: &str| {
            format!("==== unseamless-coop run ====\nrun_id      = 1-2\nsession_id  = (not joined)\n{privacy}---- config ----\n[debug]\nnote = \"kf=ffff\"\n==== begin log ====\n10:00 log privacy: on (live switch log_privacy), key kf=eeee, profile folders known: 2\n")
        };
        assert_eq!(header_kf(header("privacy     = keyed-1 kf=1a2b, user folders masked\n").as_bytes()), Some("1a2b".to_string()));
        assert_eq!(header_kf(header("privacy     = keyed-1 kf=1a2b, user folders masked\r\n").as_bytes()), Some("1a2b".to_string()));
        assert_eq!(header_kf(header("privacy     = keyed-1 kf=random, user folders masked\n").as_bytes()), Some("random".to_string()));
        assert_eq!(header_kf(b"privacy     = keyed-1 kf=9f00"), Some("9f00".to_string()));
        assert_eq!(header_kf(b"privacy     = keyed-1 kf=9f00\r\n"), Some("9f00".to_string()));
        // No header line (the log of an older build): a `kf=` on a later line is not read.
        assert_eq!(header_kf(header("").as_bytes()), None);
        assert_eq!(header_kf(b"privacy     = keyed-1, user folders masked\n"), None);
        assert_eq!(header_kf(b""), None);
    }

    /// A made-up id: the constant upper half of an individual account's id and an account number.
    fn made_up_id(account: u32) -> u64 {
        (0x0110_0001u64 << 32) | account as u64
    }

    fn temp_folder(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let folder = std::env::temp_dir().join(format!("usc-logsend-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(folder.join("logs")).unwrap();
        folder
    }

    #[test]
    fn staging_never_copies_an_original() {
        let folder = temp_folder("stage");
        let pid = 4242u32;
        let password = "a made-up password";
        let key = unseamless_core::crypto::peer_tag_key(password);
        let kf = unseamless_core::crypto::key_fingerprint(&key);
        let (a, b) = (made_up_id(0x0012_3456), made_up_id(0x0065_4321));
        // The profile folder shape, put together from pieces (the release gate looks for it in shipped files).
        let profile = format!("C:{sep}Users{sep}somebody", sep = '\\');
        let old_tag = format!("peer-{:08x}", unseamless_core::diagnostics::fnv_low32(b));

        let launcher = format!(
            "[1] launcher start (build for ELDEN RING 2.7.2.0)\n[2] game: {profile}\\Games\\eldenring.exe\n[3] an older session of {a}\n\
             [10] launcher start (build for ELDEN RING 2.7.2.0)\n[11] update: started the new launcher\n\
             [12] launcher start (build for ELDEN RING 2.7.2.0)\n[13] game: {profile}\\Games\\eldenring.exe\n[14] seen {a:#x} and {old_tag}\n[15] game exited\n"
        );
        std::fs::write(folder.join("launcher.log"), &launcher).unwrap();
        let run = format!(
            "==== unseamless-coop run ====\r\nrun_id      = 1-{pid}\r\nprivacy     = keyed-1 kf={kf}, user folders masked\r\n---- config ----\r\npassword = \"<redacted>\"\r\n==== begin log ====\r\n\
             10:00 steam: own SteamID {a} (via x)\r\n10:01 saves in {profile}\\AppData\\Roaming\\EldenRing\\{b}\\ER0000.sl2\r\n\
             10:02 net: [{}]\r\n10:03 a hex id inside a longer word z{a:x}z\r\n10:04 the last line, without a terminator",
            a.to_le_bytes().iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
        );
        let run_name = format!("unseamless_coop-1-{pid}.log");
        std::fs::write(folder.join("logs").join(&run_name), &run).unwrap();
        // A log of another key, a log of another game process, and leftovers of interrupted sends.
        let other_key = format!("unseamless_coop-2-{pid}.log");
        std::fs::write(folder.join("logs").join(&other_key), format!("privacy     = keyed-1 kf=random, user folders masked\nid {a}\n")).unwrap();
        std::fs::write(folder.join("logs").join("unseamless_coop-1-777.log"), format!("id {a}\n")).unwrap();
        std::fs::create_dir_all(folder.join("send-999").join("logs")).unwrap();
        std::fs::write(folder.join("send-999").join("launcher.log"), "left behind").unwrap();
        std::fs::create_dir_all(folder.join("send-notes")).unwrap();
        std::fs::create_dir_all(folder.join(format!("send-{pid}"))).unwrap();
        std::fs::write(folder.join(format!("send-{pid}")).join("stale.log"), format!("id {a}")).unwrap();

        let staged = stage(&folder, pid, Some(password)).unwrap();
        assert_eq!(staged.folder, folder.join(format!("send-{pid}")));
        assert_eq!(staged.names, ["launcher.log".to_string(), format!("logs/{run_name}"), format!("logs/{other_key}")]);
        assert!(!folder.join("send-999").exists(), "a leftover staging folder is removed");
        assert!(folder.join("send-notes").exists(), "anything else is left alone");
        assert!(!staged.folder.join("stale.log").exists(), "this send's own leftover is gone");
        assert_eq!(staged.key, format!("kf={kf}"));
        assert_eq!((staged.key_mismatch, staged.skipped, staged.withheld), (1, 0, 1));
        assert!(staged.hits.ids() >= 4 && staged.hits.paths >= 2 && staged.hits.old_tags == 1, "{:?}", staged.hits);
        assert_eq!(
            staged.note(),
            format!(
                "logs: scrubbed 3 file(s) before sending (ids {}, user folders {}, old tags 1, secrets 0, withheld 1; key kf={kf}, key mismatch 1, skipped 0)",
                staged.hits.ids(),
                staged.hits.paths
            )
        );

        let read = |name: &str| std::fs::read_to_string(staged.folder.join(name)).unwrap();
        let tag_a = unseamless_core::diagnostics::peer_tag_with(&key, a);
        let tag_b = unseamless_core::diagnostics::peer_tag_with(&key, b);
        // The launcher log: from the second-last start on, scrubbed.
        let sent = read("launcher.log");
        assert_eq!(
            sent,
            format!(
                "[10] launcher start (build for ELDEN RING 2.7.2.0)\n[11] update: started the new launcher\n\
                 [12] launcher start (build for ELDEN RING 2.7.2.0)\n[13] game: C:\\Users\\<user>\\Games\\eldenring.exe\n[14] seen {tag_a} and {tag_b}\n[15] game exited\n"
            )
        );
        // The run log: every line is there, none as it was where it held something.
        let sent = read(&format!("logs/{run_name}"));
        assert_eq!(sent.lines().count(), run.lines().count(), "the right number of lines");
        assert_eq!(sent.matches("\r\n").count(), run.matches("\r\n").count(), "line ends as they were");
        assert!(sent.contains(&format!("steam: own SteamID {tag_a} (via x)")), "{sent}");
        assert!(sent.contains(&format!("saves in C:\\Users\\<user>\\AppData\\Roaming\\EldenRing\\{tag_b}\\ER0000.sl2")), "{sent}");
        assert!(sent.contains(&format!("net: [.. .. .. .. 01 00 10 01 <{tag_a}>]")), "{sent}");
        assert!(sent.contains("<line 10 withheld by the privacy check: id-hex>"), "{sent}");
        assert!(sent.ends_with("10:04 the last line, without a terminator"));
        // A log written under another key: masked, never tagged with this key.
        assert_eq!(read(&format!("logs/{other_key}")), "privacy     = keyed-1 kf=random, user folders masked\nid <steam-id>\n");
        // Nothing staged holds an id form or a user folder, and no original changed.
        for name in &staged.names {
            for line in read(name).lines() {
                assert_eq!(scrub::objection(line.as_bytes()), None, "{name}: {line}");
            }
            let text = read(name);
            assert!(!text.contains(&a.to_string()) && !text.contains(&b.to_string()) && !text.contains("somebody"), "{name}");
        }
        assert_eq!(std::fs::read_to_string(folder.join("launcher.log")).unwrap(), launcher);
        assert_eq!(std::fs::read_to_string(folder.join("logs").join(&run_name)).unwrap(), run);

        // Without a valid password: masked, no tag, no mismatch counted.
        let _ = std::fs::remove_dir_all(&staged.folder);
        let staged = stage(&folder, pid, None).unwrap();
        assert_eq!((staged.key.as_str(), staged.key_mismatch), ("none", 0));
        let sent = std::fs::read_to_string(staged.folder.join(format!("logs/{run_name}"))).unwrap();
        assert!(sent.contains("steam: own SteamID <steam-id> (via x)") && !sent.contains("peer-k"), "{sent}");
        assert!(staged.note().contains("; key none, key mismatch 0, skipped 0)"), "{}", staged.note());

        // No log of that game process and no launcher log: nothing to send, and no folder stays.
        std::fs::remove_file(folder.join("launcher.log")).unwrap();
        assert_eq!(stage(&folder, 31337, Some(password)).err().as_deref(), Some("no log files to send"));
        assert!(!folder.join("send-31337").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
