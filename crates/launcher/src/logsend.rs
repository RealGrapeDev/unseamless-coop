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

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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

/// Zip this session's logs and post them. `Ok(text)` says what was sent; `Err` why not.
pub fn send(dir: &Path, session: &Session) -> Result<String, String> {
    let ((host, path), _) = webhook(dir).ok_or("no log webhook configured")?;
    let folder = dir.join("unseamless-coop");

    // This session's files: the launcher log, and the mod log(s) of this game process.
    let mut files: Vec<PathBuf> = vec![folder.join("launcher.log")];
    let suffix = format!("-{}.log", session.game_pid);
    if let Ok(entries) = std::fs::read_dir(folder.join("logs")) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(&suffix) {
                files.push(e.path());
            }
        }
    }
    let files: Vec<PathBuf> = files.into_iter().filter(|f| f.is_file()).collect();
    let zip = folder.join(format!("session-{}.zip", session.game_pid));
    let _ = std::fs::remove_file(&zip);
    let mut tar = Command::new(r"C:\Windows\System32\tar.exe");
    tar.args(["-a", "-c", "-f"]).arg(&zip).arg("-C").arg(&folder);
    for f in &files {
        tar.arg(f.strip_prefix(&folder).unwrap_or(f));
    }
    hide_window(&mut tar);
    let status = tar.status().map_err(|e| format!("zipping the logs: {e}"))?;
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
    let text = summary(session, dump);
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
    Ok(format!("sent {} file(s), {} KB", files.len(), bytes.len() / 1024))
}

/// One Discord line about the session.
pub fn summary(s: &Session, crash_dump: bool) -> String {
    let minutes = s.ran_for.as_secs() / 60;
    let seconds = s.ran_for.as_secs() % 60;
    let verdict = if s.exit_code == 0 {
        "closed normally".to_string()
    } else if s.exit_code >= 0xC000_0000 {
        format!("**CRASHED** (exit code {:#x})", s.exit_code)
    } else {
        format!("closed with exit code {:#x}", s.exit_code)
    };
    format!(
        "Session log from **{}**: the game {verdict} after {minutes} min {seconds} s{}.",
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
        assert_eq!(summary(&s(0), false), "Session log from **Partner**: the game closed normally after 2 min 5 s.");
        assert!(summary(&s(0xC000_0374), true).contains("**CRASHED** (exit code 0xc0000374)"));
        assert!(summary(&s(0xC000_0374), true).contains("crash dump"));
        assert_eq!(json_string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}
