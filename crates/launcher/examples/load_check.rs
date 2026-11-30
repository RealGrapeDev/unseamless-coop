//! Load a DLL into this throwaway process and report the result: where it loaded, or the Win32
//! error with its text. Exits at once, so the mod's start-up thread has no time to do anything.
//!
//! ```text
//! cargo run -q -p launcher --example load_check -- run\unseamless_coop.dll
//! ```
//!
//! This separates "the DLL cannot load on this machine at all" (a missing dependency, a failing
//! `DllMain`) from "it cannot load into the game". It says nothing about the game process itself,
//! whose DLL search starts in the game folder.

use std::os::windows::ffi::OsStrExt;

use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Threading::ExitProcess;
use windows::core::PCWSTR;

fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: load_check <path to a dll>");
        std::process::exit(2);
    };
    let full = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone().into());
    // The mod's launch guard: without this marker its DllMain shows a box and closes the process.
    // SAFETY: single-threaded here.
    unsafe {
        std::env::set_var(unseamless_core::LAUNCH_MARKER, "1");
    }
    let wide: Vec<u16> = full.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path that outlives the call.
    let result = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) };
    let code = match result {
        Ok(module) => {
            println!("loaded {} at {:#x}", full.display(), module.0 as usize);
            0
        }
        Err(e) => {
            println!("FAILED to load {}: {e} (code {:#x})", full.display(), e.code().0);
            1
        }
    };
    // Leave before the loaded DLL's own threads act (a mod waits for a game that is not here).
    // SAFETY: plain process exit.
    unsafe { ExitProcess(code) }
}
