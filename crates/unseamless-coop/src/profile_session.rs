//! The co-op side of a profiling session (`scripts/win/profile-session.ps1`, `render_tune::profile`). Only in a build with
//! the cargo feature `profile-session`, which the script's own build has and the DLL friends get never has
//! (docs/plans/2026-12-28/17-render-fixes-in-the-co-op-dll.md; `unseamless_release pack` refuses such a file).
//!
//! A session exists when the environment names its folder. Without one this build starts like any other.

use std::path::Path;

use unseamless_core::config::Config;

/// `true`: a session of the game alone was started and nothing else of the mod may be. A session that cannot be had ends
/// the game here.
pub fn take_over(config: &Config, base: &Path) -> bool {
    match render_tune::profile_session() {
        None => log::info!("this build can run a profiling session; none was asked for"),
        Some(Ok(session)) if !session.with_coop => {
            install_alone(&session, base);
            return true;
        }
        // With the co-op mod's features the usual start goes on. The save copy is the one thing that must be right.
        Some(Ok(session)) if session.save_extension == config.save.file_extension => {
            log::info!("profiling session with the co-op mod's features; the save is ER0000.{}", session.save_extension);
        }
        Some(Ok(_)) => refuse("it names another save copy than this folder's settings"),
        Some(Err(why)) => refuse(&why),
    }
    false
}

/// Of the co-op mod only the save redirect and the message line run, so that what is measured is the game. No feature is
/// registered, nothing else is hooked and no connection is made. The save redirect goes to the copy the script made, and
/// the graphics settings go to a copy too.
fn install_alone(session: &render_tune::ProfileSession, base: &Path) {
    crate::crashdump::install();
    log::info!("PROFILING SESSION: no co-op feature runs; the save is ER0000.{}", session.save_extension);
    // SAFETY: as in `app::pre_task_startup`: once, on the init thread, before the game opens its save.
    let _ = unsafe { redirect_saves(&session.save_extension) };
    // SAFETY: asks for the process's own executable; no reference is taken.
    match unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) } {
        Ok(exe) => crate::coop_messages::show_only(exe.0 as usize),
        Err(e) => log::warn!("profiling session: no messages on screen ({e})"),
    }
    crate::app::spawn_render_tune(base.to_path_buf());
}

/// `saves::install` for this build. In a session the graphics settings go to a copy as well, the script is told once the
/// copies are in place, and a failure ends the game.
///
/// # Safety
/// As `saves::install`.
pub unsafe fn redirect_saves(ext: &str) -> Result<(), crate::hook::HookError> {
    if render_tune::profile_session().is_none() {
        // SAFETY: the caller's contract.
        return unsafe { crate::saves::install(ext) };
    }
    // SAFETY: the caller's contract.
    if let Err(e) = unsafe { crate::saves::install_for_session(ext) } {
        refuse(&format!("the game could not be led to the session's save copy ({e})"));
    }
    render_tune::profile_answer(Ok(()));
    Ok(())
}

/// Ends the game before it can open the player's real save. No message box: the game would run on behind it. The reason
/// goes to the log and to the session's script, which is waiting for it and tells the player.
fn refuse(why: &str) -> ! {
    log::error!("PROFILING SESSION REFUSED, the game is closed: {why}");
    log::logger().flush();
    render_tune::profile_answer(Err(why));
    crate::guard::end_now()
}
