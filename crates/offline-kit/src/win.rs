//! Thin wrappers over the system calls the offline tools share.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_FREE, MEMORY_BASIC_INFORMATION, VirtualQueryEx};
use windows::Win32::System::ProcessStatus::{
    K32EnumProcessModulesEx, K32GetModuleBaseNameW, K32GetModuleInformation, LIST_MODULES_ALL, MODULEINFO,
};
use windows::Win32::System::Threading::GetThreadDescription;

use crate::meta::Module;

pub type Res<T> = Result<T, String>;

/// Turns a system error into text with what was being done.
pub trait Doing<T> {
    fn doing(self, what: &str) -> Res<T>;
}
impl<T, E: std::fmt::Display> Doing<T> for Result<T, E> {
    fn doing(self, what: &str) -> Res<T> {
        self.map_err(|e| format!("{what}: {e}"))
    }
}

/// A kernel handle, closed on drop.
#[derive(Debug)]
pub struct Handle(pub HANDLE);
// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: our own handle, closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[link(name = "ntdll", kind = "raw-dylib")]
#[allow(non_snake_case)]
unsafe extern "system" {
    pub fn NtSuspendProcess(process: HANDLE) -> i32;
    pub fn NtResumeProcess(process: HANDLE) -> i32;
    pub fn NtGetNextThread(process: HANDLE, thread: HANDLE, access: u32, attributes: u32, flags: u32, next: *mut HANDLE) -> i32;
    pub fn NtQueryInformationThread(thread: HANDLE, class: u32, out: *mut u8, len: u32, ret: *mut u32) -> i32;
    pub fn NtCreateProcessStateChange(out: *mut HANDLE, access: u32, attributes: *const u8, process: HANDLE, reserved: u64) -> i32;
    pub fn NtChangeProcessState(change: HANDLE, process: HANDLE, action: u32, info: *const u8, len: usize, reserved: u64) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
#[allow(non_snake_case)]
unsafe extern "system" {
    pub fn QueryThreadCycleTime(thread: HANDLE, cycles: *mut u64) -> i32;
}

/// Processor cycles a thread has used, 0 when unknown.
pub fn cycles(thread: HANDLE) -> u64 {
    let mut c = 0;
    // SAFETY: a query into our own variable.
    unsafe { QueryThreadCycleTime(thread, &mut c) };
    c
}

/// ReadProcessMemory without error text; true when all of it was read.
pub fn read(process: HANDLE, at: u64, out: &mut [u8]) -> bool {
    let mut n = 0;
    // SAFETY: the kernel checks the source; the destination is our own slice.
    let r = unsafe {
        windows::Win32::System::Diagnostics::Debug::ReadProcessMemory(
            process,
            at as *const _,
            out.as_mut_ptr().cast(),
            out.len(),
            Some(&mut n),
        )
    };
    r.is_ok() && n == out.len()
}

pub fn write(process: HANDLE, at: u64, data: &[u8]) -> bool {
    // SAFETY: the kernel checks the destination, which lies in a process of ours.
    unsafe {
        windows::Win32::System::Diagnostics::Debug::WriteProcessMemory(process, at as *const _, data.as_ptr().cast(), data.len(), None)
    }
    .is_ok()
}

/// One run of equal pages as VirtualQueryEx tells it.
#[derive(Clone, Copy, Debug)]
pub struct Raw {
    pub at: u64,
    pub size: u64,
    /// Whole protection value, cache bits included.
    pub protect: u32,
    pub kind: u32,
    pub committed: bool,
}

/// Everything in a process's address space that is not free.
pub fn walk(process: HANDLE) -> Vec<Raw> {
    let mut out = vec![];
    let mut at = 0u64;
    loop {
        let mut i = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: a query; the buffer is ours.
        if unsafe { VirtualQueryEx(process, Some(at as *const _), &mut i, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            return out;
        }
        if i.State != MEM_FREE {
            out.push(Raw {
                at: i.BaseAddress as u64,
                size: i.RegionSize as u64,
                protect: i.Protect.0,
                kind: i.Type.0,
                committed: i.State == MEM_COMMIT,
            });
        }
        at = i.BaseAddress as u64 + i.RegionSize as u64;
    }
}

/// The modules of a process by address, file names only.
pub fn modules(process: HANDLE) -> Vec<Module> {
    let mut list = vec![windows::Win32::Foundation::HMODULE::default(); 1024];
    let mut need = 0;
    // SAFETY: the buffers are ours and as large as stated.
    unsafe {
        if K32EnumProcessModulesEx(process, list.as_mut_ptr(), (list.len() * 8) as u32, &mut need, LIST_MODULES_ALL.0).as_bool() {
            list.truncate(need as usize / 8);
        } else {
            list.clear();
        }
        let mut out: Vec<Module> = list
            .iter()
            .filter_map(|m| {
                let mut info = MODULEINFO::default();
                K32GetModuleInformation(process, *m, &mut info, size_of::<MODULEINFO>() as u32).as_bool().then_some(())?;
                let mut name = [0u16; 260];
                let n = K32GetModuleBaseNameW(process, Some(*m), &mut name) as usize;
                let name = String::from_utf16_lossy(&name[..n]);
                Some(Module { base: info.lpBaseOfDll as u64, size: info.SizeOfImage as u64, name })
            })
            .collect();
        out.sort_by_key(|m| m.base);
        out
    }
}

/// The engine's name for a thread: printable ASCII only, long numbers (which could be account numbers) blanked.
pub fn thread_name(thread: HANDLE) -> String {
    // SAFETY: the returned string is ours to free.
    let s = unsafe {
        let Ok(p) = GetThreadDescription(thread) else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p.0.cast())));
        s
    };
    clean_name(&s)
}

pub fn clean_name(s: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(40).chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        out.push_str(if digits.len() >= 9 { "#" } else { &digits });
        digits.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

pub fn sha256(data: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    // SAFETY: input and output are our own slices.
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Bytes free on the drive that holds a folder.
pub fn free_disk(dir: &std::path::Path) -> Res<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    // SAFETY: the out pointer is ours.
    unsafe { GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir), Some(&mut free), None, None) }.doing("free disk space")?;
    Ok(free)
}

/// (free physical memory, free commit) in bytes.
pub fn free_memory() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the structure is ours and its length is set.
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
    }
    (m.ullAvailPhys, m.ullAvailPageFile)
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_numbers_and_odd_characters_leave_a_thread_name() {
        assert_eq!(super::clean_name("GXWorkerThread11"), "GXWorkerThread11");
        assert_eq!(super::clean_name("peer 76561190000000000\n\u{1F600}x"), "peer #x");
    }

    #[test]
    fn the_hash_is_sha_256() {
        assert_eq!(super::sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
