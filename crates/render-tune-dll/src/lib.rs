//! `unseamless_render.dll`: the render-tune library on its own, for a game without the co-op mod (any mod loader can
//! load it). The co-op DLL carries the same library and starts it itself, so this file is not part of a release; beside
//! the co-op mod the second copy sees the first and does nothing.
//!
//! Only `DLL_PROCESS_ATTACH` is handled, on purpose: the library's tasks point into this image and cannot be
//! unregistered, so the DLL stays loaded for the life of the process.

use std::ffi::c_void;

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::core::BOOL;

#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        let module = module.0 as usize;
        // Off the loader lock and off the main thread. A panic must not reach the loader: a thread that cannot be
        // made leaves the game as it is.
        let _ = std::panic::catch_unwind(|| {
            std::thread::Builder::new().name("render-tune start".into()).spawn(move || {
                let _ = std::panic::catch_unwind(|| run(module));
            })
        });
    }
    true.into()
}

fn run(module: usize) {
    let Some(dll_dir) = render_tune::folder_of(module) else { return };
    const NAME: &str = "unseamless_render.dll";
    let options = render_tune::Options { dll_dir: dll_dir.clone(), name: NAME, ticks: render_tune::Ticks::OwnTask, message: None };
    // Refused (another game version, anti-cheat, the co-op mod runs the same library): the game goes on untouched.
    if let Err(why) = render_tune::start(options) {
        render_tune::log_refused(&dll_dir, NAME, &why);
    }
}
