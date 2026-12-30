//! The log file: its own, one per run, capped in size, every line through the privacy scrub.
//!
//! Beside the co-op mod it goes into the mod's log folder, named so that the launcher sends it with the session's
//! other logs (`*-<process id>.log`); without the mod it gets a folder of its own beside the DLL.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use unseamless_core::scrub::{self, Hits, Scrubber, Tags};

const PREFIX: &str = "render_tune-";
/// Runs kept, this one included.
const KEEP: usize = 5;
/// The routine lines stop this far below the limit, so the lines that prove a change still fit.
const RESERVE: u64 = 256 * 1024;

/// Lines of one kind that may come again and again (a condition that comes and goes, a value that moves): so many are
/// written, then one says that the rest is only counted. That way they cannot use up the room of the lines that come once.
pub struct Capped {
    written: u32,
    left_out: u32,
}

impl Capped {
    const MOST: u32 = 40;

    pub const fn new() -> Self {
        Self { written: 0, left_out: 0 }
    }

    /// The line as it is to be written, if it is.
    pub fn pass(&mut self, text: String) -> Option<String> {
        if self.written == Self::MOST {
            self.left_out += 1;
            return None;
        }
        self.written += 1;
        Some(if self.written == Self::MOST { format!("{text} (line {} of its kind: from here on they are only counted)", Self::MOST) } else { text })
    }

    pub fn left_out(&self) -> u32 {
        self.left_out
    }
}

/// How much a line matters once the file is nearly full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// Summaries and slow frames.
    Routine,
    /// The header, what a part did, what a check found.
    Proof,
}

pub struct LogFile<W: Write = File> {
    out: W,
    scrub: Scrubber,
    written: u64,
    limit: u64,
    full_said: bool,
    /// Lines not written because the file was full.
    dropped: u64,
}

/// `<dir>/unseamless-coop/logs` when the co-op mod's folder is there, else `<dir>/render-tune/logs`.
pub fn data_dir(dll_dir: &Path) -> PathBuf {
    let mods = dll_dir.join("unseamless-coop");
    if mods.is_dir() { mods } else { dll_dir.join("render-tune") }
}

impl LogFile<File> {
    pub fn create(data: &Path, now: u64, pid: u32, max_mb: u32) -> std::io::Result<Self> {
        let dir = data.join("logs");
        fs::create_dir_all(&dir)?;
        prune(&dir, KEEP - 1);
        // Never over another file: a second copy in this process may start in the same second.
        let mut at = now;
        let out = loop {
            match File::create_new(dir.join(format!("{PREFIX}{at}-{pid}.log"))) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && at < now + 10 => at += 1,
                other => break other?,
            }
        };
        Ok(Self::new(out, max_mb as u64 * 1024 * 1024))
    }
}

impl<W: Write> LogFile<W> {
    pub fn new(out: W, limit: u64) -> Self {
        Self { out, scrub: Scrubber::from_env(Tags::Mask), written: 0, limit, full_said: false, dropped: 0 }
    }

    /// One line, with the seconds since the start in front.
    pub fn line(&mut self, seconds: f64, weight: Weight, text: &str) {
        let text = scrub::contained_text(&self.scrub, &format!("[{seconds:9.2}] {text}"), &mut Hits::default());
        let len = text.len() as u64 + 1;
        let limit = if weight == Weight::Routine { self.limit.saturating_sub(RESERVE) } else { self.limit };
        if self.written + len > limit {
            self.dropped += 1;
            if !self.full_said && self.written + 160 <= self.limit {
                self.full_said = true;
                self.put(&format!("[{seconds:9.2}] log: size limit reached; no more summaries in this file"));
            }
            return;
        }
        self.put(&text);
    }

    fn put(&mut self, text: &str) {
        // Logging never fails loudly: a full disk costs the lines.
        if writeln!(self.out, "{text}").is_ok() {
            self.written += text.len() as u64 + 1;
        }
    }

    pub fn flush(&mut self) {
        let _ = self.out.flush();
    }
}

/// Keep the newest `keep` run logs of ours (the names sort by time); nothing else in the folder is touched.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(PREFIX) && n.ends_with(".log"))
        .collect();
    names.sort_unstable();
    let old = names.len().saturating_sub(keep);
    for name in &names[..old] {
        let _ = fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_file_keeps_room_for_the_proof_lines() {
        let mut buf = Vec::new();
        let limit = RESERVE + 2_000;
        let mut log = LogFile::new(&mut buf, limit);
        for _ in 0..1_000 {
            log.line(1.0, Weight::Routine, "a summary of about fifty characters, more or less");
        }
        assert!(log.dropped > 900);
        assert!(log.written < 2_200);
        log.line(2.0, Weight::Proof, "proof");
        let text = String::from_utf8(buf).unwrap();
        assert_eq!(text.matches("size limit reached").count(), 1);
        assert!(text.ends_with("proof\n"));
        assert!(text.len() as u64 <= limit);
    }

    #[test]
    fn lines_that_come_again_and_again_are_capped_and_counted() {
        let mut c = Capped::new();
        let written: Vec<String> = (0..100).filter_map(|i| c.pass(format!("line {i}"))).collect();
        assert_eq!((written.len(), c.left_out()), (40, 60));
        assert_eq!(written[0], "line 0");
        assert!(written[39].starts_with("line 39 (line 40 of its kind"), "{}", written[39]);
    }

    #[test]
    fn the_folder_depends_on_the_co_op_mod_and_old_runs_go() {
        let root = std::env::temp_dir().join(format!("render-tune-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(data_dir(&root), root.join("render-tune"));
        fs::create_dir_all(root.join("unseamless-coop").join("logs")).unwrap();
        let data = data_dir(&root);
        assert_eq!(data, root.join("unseamless-coop"));
        let logs = data.join("logs");
        fs::write(logs.join("unseamless_coop-1-2.log"), "x").unwrap();
        for t in 100..108 {
            drop(LogFile::create(&data, t, 42, 1).unwrap());
        }
        let mut names: Vec<_> = fs::read_dir(&logs).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), KEEP + 1);
        assert_eq!(names[0], "render_tune-103-42.log");
        assert_eq!(names[KEEP], "unseamless_coop-1-2.log");
        drop(LogFile::create(&data, 107, 42, 1).unwrap());
        assert!(logs.join("render_tune-107-42.log").exists() && logs.join("render_tune-108-42.log").exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
