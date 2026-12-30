//! Reading the game's memory so that a wrong address costs a `None`, never a crash, and the one way to write.
//!
//! Reads go through `ReadProcessMemory` on our own process: it checks the pages itself (0.5 us for 8 bytes, 1.2 us
//! for 948, measured 2026-12-28 with the `read_cost` test; `VirtualQuery` takes milliseconds on the game's heaps).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcess;

/// The image base the addresses in this crate are written for.
const LISTED_BASE: usize = 0x1_4000_0000;
/// ELDEN RING 2.7.2.0: the link time and the image size in the executable's header
/// (`node scripts/port/peek.cjs`-style read of the file; any other build of the game has another pair).
const LINK_TIME: u32 = 0x6AAB_F7E7;
const IMAGE_SIZE: u32 = 0x05DF_D600;

static BASE: OnceLock<usize> = OnceLock::new();

/// Does the image at `base` carry the header of 2.7.2.0?
pub fn is_supported(base: usize) -> bool {
    let Some(pe) = u32_at(base + 0x3C) else { return false };
    let pe = base + pe as usize;
    u32_at(pe + 8) == Some(LINK_TIME) && u32_at(pe + 0x50) == Some(IMAGE_SIZE)
}

/// The game's image base, or why this is not the game this crate was written for.
pub fn init() -> Result<usize, String> {
    // SAFETY: asks for the process's own executable; no reference is taken.
    let base = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("no executable handle: {e}"))?.0 as usize;
    if !is_supported(base) {
        return Err("not ELDEN RING 2.7.2.0 (link time or image size differ)".into());
    }
    Ok(*BASE.get_or_init(|| base))
}

/// Where the game's image is and how long.
pub fn image() -> Option<(usize, usize)> {
    BASE.get().map(|b| (*b, IMAGE_SIZE as usize))
}

/// Another image for a test: the game's executable mapped as a file.
#[cfg(test)]
pub fn use_image(base: usize) {
    BASE.set(base).expect("run this test alone");
}

/// A stand-in for the game's image, for tests: a zeroed block as large as the addresses used here reach.
#[cfg(test)]
pub fn fake_image() -> usize {
    use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    // SAFETY: new zeroed memory of the test program; runnable, so that a test can put functions of its own there.
    *BASE.get_or_init(|| unsafe { VirtualAlloc(None, 0x0487_0000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize)
}

/// Put a jump to a function of the test at a listed address of the stand-in image.
#[cfg(test)]
pub fn fake_function(listed: usize, to: usize) {
    let mut code = [0xFFu8, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    code[6..].copy_from_slice(&to.to_le_bytes());
    fake_image();
    // SAFETY: inside the block above, which is writable; nothing runs there yet.
    unsafe { (at(listed) as *mut u8).copy_from_nonoverlapping(code.as_ptr(), code.len()) };
}

/// Where a listed address is in this process.
pub fn at(listed: usize) -> usize {
    BASE.get().copied().unwrap_or(LISTED_BASE) + (listed - LISTED_BASE)
}

/// Fill `out` from `addr`; `false` when any byte of it is not readable.
pub fn bytes(addr: usize, out: &mut [u8]) -> bool {
    if !(0x1_0000..0x7FFF_FFFF_0000).contains(&addr) {
        return false;
    }
    let mut got = 0usize;
    // SAFETY: `out` is a valid writable buffer of its length; the source is checked by the call itself.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), addr as *const c_void, out.as_mut_ptr().cast(), out.len(), Some(&mut got)) };
    ok.is_ok() && got == out.len()
}

pub fn read<const N: usize>(addr: usize) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    bytes(addr, &mut b).then_some(b)
}

pub fn u8_at(addr: usize) -> Option<u8> {
    read::<1>(addr).map(|b| b[0])
}

pub fn u32_at(addr: usize) -> Option<u32> {
    read(addr).map(u32::from_le_bytes)
}

pub fn i64_at(addr: usize) -> Option<i64> {
    read(addr).map(i64::from_le_bytes)
}

/// A pointer that is not null.
pub fn ptr(addr: usize) -> Option<usize> {
    read(addr).map(|b| u64::from_le_bytes(b) as usize).filter(|p| *p != 0)
}

/// Little-endian fields of a buffer that was read in one go. Out of range reads as 0.
pub struct Fields<'a>(pub &'a [u8]);

impl Fields<'_> {
    fn four(&self, o: usize) -> [u8; 4] {
        self.0.get(o..o + 4).and_then(|b| b.try_into().ok()).unwrap_or_default()
    }
    pub fn u8(&self, o: usize) -> u8 {
        self.0.get(o).copied().unwrap_or(0)
    }
    pub fn u32(&self, o: usize) -> u32 {
        u32::from_le_bytes(self.four(o))
    }
    pub fn i32(&self, o: usize) -> i32 {
        i32::from_le_bytes(self.four(o))
    }
    pub fn f32(&self, o: usize) -> f32 {
        f32::from_le_bytes(self.four(o))
    }
    pub fn u64(&self, o: usize) -> u64 {
        u64::from(self.u32(o)) | u64::from(self.u32(o + 4)) << 32
    }
    pub fn vec3(&self, o: usize) -> [f32; 3] {
        [self.f32(o), self.f32(o + 4), self.f32(o + 8)]
    }
}

/// Write one aligned dword of a game object.
///
/// # Safety
/// Main thread, in the frame-begin task, straight after the caller has read this very field and the chain of
/// pointers and landmarks that leads to it: no game code runs in between, so the object is alive and the field is
/// ordinary writable heap memory. A field another thread may read meanwhile is one aligned dword, which it sees whole.
pub unsafe fn write_u32(addr: usize, value: u32) {
    // SAFETY: the caller's contract; the field is 4-byte aligned in the game's own object.
    unsafe { (addr as *mut u32).write_volatile(value) }
}

/// As [`write_u32`], for a field of one byte.
///
/// # Safety
/// The same as for [`write_u32`].
pub unsafe fn write_u8(addr: usize, value: u8) {
    // SAFETY: the caller's contract; one byte has no alignment.
    unsafe { (addr as *mut u8).write_volatile(value) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_address_reads_as_nothing() {
        let value = 0x1234_5678u32;
        let at = &raw const value as usize;
        assert_eq!(u32_at(at), Some(value));
        assert_eq!(u32_at(0), None);
        assert_eq!(u32_at(8), None);
        assert_eq!(u32_at(0x0000_7FFF_FFFE_FFF8), None);
        assert_eq!(ptr(usize::MAX - 3), None);
        assert!(init().is_err(), "a test program is not the game");
    }

    #[test]
    fn fields_past_the_end_read_as_zero() {
        let f = Fields(&[1, 0, 0, 0, 2]);
        assert_eq!((f.u32(0), f.u8(4), f.u32(4), f.u64(0)), (1, 2, 0, 1));
    }

    /// The cost of a guarded read, for the log's claim (`cargo test -p render-tune -- --ignored --nocapture read_cost`).
    #[test]
    #[ignore = "a measurement"]
    fn read_cost() {
        let block = vec![7u8; 4096];
        let mut out = [0u8; 0x3B4];
        for size in [8usize, 0x3B4] {
            let start = std::time::Instant::now();
            for _ in 0..100_000 {
                assert!(bytes(block.as_ptr() as usize, &mut out[..size]));
            }
            println!("{size} bytes: {:.0} ns", start.elapsed().as_nanos() as f64 / 100_000.0);
        }
    }
}
