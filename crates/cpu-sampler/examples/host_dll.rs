//! The smallest possible host DLL: `dummy_game unload` loads and unloads it with the sampler running.
use std::ffi::{CStr, c_char};

/// # Safety
/// `path` is a zero-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn host_start(path: *const c_char) -> bool {
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
    cpu_sampler::start(cpu_sampler::Config { frame_gate_ms: 0, ..cpu_sampler::Config::new(path) }).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn host_frame() {
    cpu_sampler::frame_begin();
}

/// Holds counted so far.
#[unsafe(no_mangle)]
pub extern "C" fn host_stop() -> u64 {
    cpu_sampler::stop().map_or(0, |s| s.holds)
}
