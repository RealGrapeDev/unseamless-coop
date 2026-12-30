//! Snapshot, call recording and offline replay for our own ELDEN RING install. See README.md.
//!
//! The in-game DLL needs [`signal`], [`record`] and [`frames`]; the rest are the offline tools.

#![cfg(all(windows, target_arch = "x86_64"))]

pub mod calls;
pub mod frames;
pub mod record;
pub mod signal;

#[cfg(feature = "tools")]
pub mod agent;
#[cfg(feature = "tools")]
pub mod host;
#[cfg(feature = "tools")]
pub mod meta;
#[cfg(feature = "tools")]
pub mod pe;
#[cfg(feature = "tools")]
pub mod snap;
#[cfg(feature = "tools")]
pub mod take;
#[cfg(feature = "tools")]
pub mod tasks;
#[cfg(feature = "tools")]
pub mod win;

/// The address the exe prefers, which all notes and listings use. The game itself runs elsewhere (its exe has
/// address randomisation on), so every tool translates.
pub const PREFERRED_BASE: u64 = 0x1_4000_0000;

pub const PAGE: u64 = 0x1000;

/// Raw time stamp counter, serialised so that the work before it is done.
#[inline(always)]
pub fn tsc() -> u64 {
    // SAFETY: both instructions exist on every x86-64 processor.
    unsafe {
        core::arch::x86_64::_mm_lfence();
        let t = core::arch::x86_64::_rdtsc();
        core::arch::x86_64::_mm_lfence();
        t
    }
}

/// Performance counter ticks.
pub fn qpc() -> i64 {
    let mut v = 0;
    // SAFETY: a plain query that cannot fail on this Windows.
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn qpc_frequency() -> i64 {
    let mut v = 0;
    // SAFETY: as above.
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceFrequency(&mut v);
    }
    v.max(1)
}
