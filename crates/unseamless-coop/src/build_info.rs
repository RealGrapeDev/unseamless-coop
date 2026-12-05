//! Fork (2026-12-04): which build this DLL is, and the notice a player gets when the partner runs another one
//! (docs/plans/2026-12-04/05-build-identity-licence-publish.md).
//!
//! **Identity.** `build.rs` bakes in the release number (`dev` unless the publish script built it) and the
//! source id; [`init`] adds the SHA-256 of the DLL file that is actually loaded, so two different files can
//! never name themselves alike. The three make the token each game publishes on the co-op lobby (`steam.rs`,
//! `usc_build`). The stamp is one whole literal in the DLL: the release tool finds it in the built file and
//! refuses to sign a DLL stamped with another release number (`crates/launcher/src/release.rs`).
//!
//! **Notice.** The co-op driver thread judges the partner's token (`coop.rs`) and reports a text here, or
//! "the builds match". The game thread shows a pending text on the game's own message line
//! (`coop_messages::show`, the only thing a player sees with the overlay off): twice, the second time once a
//! game session exists, with retries while the game's queue refuses it, and never two notices' first tries
//! less than 10 s apart (what is reported follows from what the partner's PC publishes). Live switch
//! `build_warning` gates only that on-screen message; every log line is written either way. The decisions are
//! `unseamless_core::build_check` (host-tested); this file is the clock, the lock and the log lines.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::Instant;

use unseamless_core::build_check::{self, Build, Delivery, MAX_REFUSED, Reported};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;

/// The build stamp, whole in the DLL: the marker, the release number, the source id, a closing `;`.
/// The marker text must appear in no other literal of this crate (comments do not count): the release
/// tool takes the first one it finds.
pub const STAMP: &str = concat!("USC-STAMP release=", env!("UNSEAMLESS_RELEASE"), " id=", env!("UNSEAMLESS_BUILD_ID"), ";");

/// This build: release, source id, and the loaded file's id (16 hex, or `unknown`).
static OURS: OnceLock<Build> = OnceLock::new();
/// The mismatch notice on its way to the screen. The only state the driver thread and the game thread share.
static NOTICE: Mutex<Delivery> = Mutex::new(Delivery::new());
/// A notice is pending (a cheap early-out for the per-frame tick).
static PENDING: AtomicBool = AtomicBool::new(false);
/// The clock behind [`now_ms`].
static START: OnceLock<Instant> = OnceLock::new();

fn compiled() -> Build {
    Build { release: env!("UNSEAMLESS_RELEASE").to_string(), id: env!("UNSEAMLESS_BUILD_ID").to_string(), dll: "unknown".to_string() }
}

/// The bytes of our own DLL file, from the module handle `DllMain` stored.
fn own_file(module: usize) -> Option<Vec<u8>> {
    let mut buf = [0u16; 1024];
    // SAFETY: our own module handle and a buffer of the stated length.
    let n = unsafe { GetModuleFileNameW(Some(HMODULE(module as *mut c_void)), &mut buf) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    std::fs::read(OsString::from_wide(&buf[..n])).ok()
}

/// Read and hash our own file, and write the one line that names this build. Runs once on the init thread,
/// right after the logger (off the loader lock; a few milliseconds). The file's path is never logged: it
/// holds the Windows user name.
pub fn init(module: usize) {
    let (dll, size) = match own_file(module) {
        Some(bytes) => (build_check::dll_id(&bytes), bytes.len()),
        None => ("unknown".to_string(), 0),
    };
    let _ = OURS.set(Build { dll: dll.clone(), ..compiled() });
    // The stamp goes in as an argument, whole: its parts are never written into a format string.
    log::info!("build: {} dll_sha256={} size={}", STAMP, dll, size);
}

/// This build (before [`init`]: without the file's id).
pub fn ours() -> Build {
    OURS.get().cloned().unwrap_or_else(compiled)
}

/// The token this game publishes on the co-op lobby.
pub fn token() -> String {
    build_check::token(&ours())
}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// The co-op driver's verdict for the session `generation`: `Some(text)` for builds that differ (the text
/// is shown), `None` for builds that match (a pending text is dropped). A report from an older session than
/// the last one heard is ignored.
pub fn report(generation: u64, text: Option<&str>) {
    let result = {
        let mut notice = NOTICE.lock().unwrap_or_else(|e| e.into_inner());
        let result = notice.report(generation, text, now_ms());
        PENDING.store(notice.pending(), Ordering::Relaxed);
        result
    };
    match result {
        Reported::Armed => log::info!("build: mismatch notice armed: {}", text.unwrap_or_default()),
        Reported::Cleared => log::info!("build: mismatch notice cleared (the builds match now)"),
        Reported::TooSoon => log::info!("build: mismatch notice not armed again (same text within 60 s)"),
        Reported::Ignored | Reported::Pending | Reported::Nothing => {}
    }
}

/// Game thread, every frame: hand a pending notice to the game's message line when its time has come.
pub fn tick() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !PENDING.load(Ordering::Relaxed) {
            return;
        }
        // Held to the end of the tick, across the `show` call, so no answer of the queue is lost between the
        // call and its count; the driver's `report` waits a few microseconds at most. Busy: next frame.
        let mut notice = match NOTICE.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        let now = now_ms();
        let Some(text) = notice.due(now, crate::coop_messages::in_any_session()).map(str::to_string) else {
            return;
        };
        if !crate::solo_rules::live_build_warning() {
            notice.drop_pending();
            PENDING.store(notice.pending(), Ordering::Relaxed);
            log::info!("build: mismatch notice not shown (build_warning is off): {text}");
            return;
        }
        if !crate::playstate::in_gameplay() {
            return; // a loading screen or the title: wait, the try is not counted
        }
        if !crate::coop_messages::can_show() {
            // Final: the functions do not come back within one run of the game.
            notice.drop_pending();
            PENDING.store(notice.pending(), Ordering::Relaxed);
            log::warn!("build: mismatch notice not shown (the game's message functions are not armed): {text}");
            return;
        }
        if crate::coop_messages::show(&text) {
            let n = notice.accepted(now);
            log::info!("build: mismatch notice accepted by the game's message queue (showing {n} of 2): {text}");
        } else {
            let (n, given_up) = notice.refused(now);
            if given_up {
                log::warn!("build: mismatch notice given up after {MAX_REFUSED} refusals: {text}");
            } else if n == 1 || n.is_multiple_of(5) {
                log::info!("build: mismatch notice refused by the game's message queue (try {n} of {MAX_REFUSED})");
            }
        }
        PENDING.store(notice.pending(), Ordering::Relaxed);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `stamp_of` in the release tool looks for the marker, then reads up to 80 bytes to the `;`.
    #[test]
    fn the_stamp_has_the_form_the_release_tool_reads() {
        assert!(STAMP.starts_with("USC-STAMP release="));
        assert_eq!(STAMP.matches(" id=").count(), 1);
        assert!(STAMP.ends_with(';'));
        assert_eq!(STAMP.matches(';').count(), 1);
        assert!(STAMP.is_ascii());
        assert!(STAMP.len() <= 98, "{} bytes", STAMP.len());
        let body = &STAMP["USC-STAMP release=".len()..STAMP.len() - 1];
        let (release, id) = body.split_once(" id=").unwrap();
        assert_eq!(release, env!("UNSEAMLESS_RELEASE"));
        assert_eq!(id, env!("UNSEAMLESS_BUILD_ID"));
        assert!(release == "dev" || release.parse::<u64>().is_ok());
        // Both parts are legal token fields, so the token parses back.
        let mine = Build { release: release.into(), id: id.into(), dll: "0123456789abcdef".into() };
        assert_eq!(build_check::parse(&build_check::token(&mine)), Some(mine));
    }
}
