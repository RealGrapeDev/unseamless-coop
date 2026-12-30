//! The operating system calls. Everything used while a thread is suspended goes straight to ntdll's system call stubs:
//! no wrapper that could allocate, take a lock or look up an error text.

use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64};
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows::Win32::System::Threading::{GetCurrentProcess, GetThreadDescription, GetThreadId};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

pub const THREAD_BASIC: u32 = 0;
pub const THREAD_START_ADDRESS: u32 = 9;
pub const THREAD_LAST_SYSCALL: u32 = 21;
pub const STATUS_NO_MORE_ENTRIES: i32 = 0x8000_001Au32 as i32;

#[link(name = "ntdll", kind = "raw-dylib")]
#[allow(non_snake_case)]
unsafe extern "system" {
    pub fn NtSuspendThread(thread: HANDLE, previous: *mut u32) -> i32;
    pub fn NtResumeThread(thread: HANDLE, previous: *mut u32) -> i32;
    pub fn NtGetContextThread(thread: HANDLE, context: *mut CONTEXT) -> i32;
    pub fn NtReadVirtualMemory(process: HANDLE, at: *const u8, out: *mut u8, len: usize, read: *mut usize) -> i32;
    pub fn NtQueryInformationThread(thread: HANDLE, class: u32, out: *mut u8, len: u32, ret: *mut u32) -> i32;
    pub fn NtGetNextThread(process: HANDLE, thread: HANDLE, access: u32, attributes: u32, flags: u32, next: *mut HANDLE) -> i32;
    /// Flag 2 = try only. `disposition` 1 = taken, 2 = somebody else has it.
    pub fn LdrLockLoaderLock(flags: u32, disposition: *mut u32, cookie: *mut usize) -> i32;
    pub fn LdrUnlockLoaderLock(flags: u32, cookie: usize) -> i32;
}

/// The register block, aligned as the kernel wants it.
#[repr(C, align(16))]
pub struct Registers(pub CONTEXT);

impl Registers {
    pub fn new() -> Self {
        // Rip and Rsp are "control" registers; Rbp, which functions with a frame pointer need, counts as "integer".
        // Neither set touches the floating point state or the debug registers.
        Registers(CONTEXT { ContextFlags: CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64, ..Default::default() })
    }
}

pub fn now() -> i64 {
    let mut v = 0;
    // SAFETY: a plain query; cannot fail on Windows XP and later.
    unsafe {
        let _ = QueryPerformanceCounter(&mut v);
    }
    v
}

pub fn frequency() -> i64 {
    static F: OnceLock<i64> = OnceLock::new();
    *F.get_or_init(|| {
        let mut v = 0;
        // SAFETY: as above.
        unsafe {
            let _ = QueryPerformanceFrequency(&mut v);
        }
        v.max(1)
    })
}

/// Copies memory of this process; false (and an unspecified buffer) when any of it cannot be read. A bad address never
/// faults here. The caller keeps clear of stack guard pages (see `sampler::grab`).
pub fn read(at: u64, out: &mut [u8]) -> bool {
    let mut n = 0;
    // SAFETY: the kernel checks the source; the destination is our own slice.
    let status = unsafe { NtReadVirtualMemory(GetCurrentProcess(), at as *const u8, out.as_mut_ptr(), out.len(), &mut n) };
    status >= 0 && n == out.len()
}

pub fn read_u32(at: u64) -> Option<u32> {
    let mut b = [0; 4];
    read(at, &mut b).then(|| u32::from_le_bytes(b))
}

pub fn read_u64(at: u64) -> Option<u64> {
    let mut b = [0; 8];
    read(at, &mut b).then(|| u64::from_le_bytes(b))
}

/// What a waiting thread waits in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Wait {
    /// The system call number (named offline from ntdll's stubs).
    pub syscall: u16,
    /// Its first argument, usually the handle waited on.
    pub argument: u64,
}

/// Whether the thread is blocked in a system call right now, and in which. It only succeeds for a waiting thread, does
/// not disturb the thread and costs about 0.4 us.
pub fn waiting(thread: HANDLE) -> Option<Wait> {
    let mut info = [0u64; 3];
    let mut n = 0;
    // SAFETY: the buffer is the 24 bytes this class fills.
    let status = unsafe { NtQueryInformationThread(thread, THREAD_LAST_SYSCALL, info.as_mut_ptr().cast(), 24, &mut n) };
    (status >= 0).then_some(Wait { syscall: info[1] as u16, argument: info[0] })
}

/// The address of the thread's TEB.
pub fn teb(thread: HANDLE) -> Option<u64> {
    let mut info = [0u64; 6];
    let mut n = 0;
    // SAFETY: THREAD_BASIC_INFORMATION is 48 bytes; the TEB address is its second field.
    let status = unsafe { NtQueryInformationThread(thread, THREAD_BASIC, info.as_mut_ptr().cast(), 48, &mut n) };
    (status >= 0 && info[1] != 0).then_some(info[1])
}

pub fn start_address(thread: HANDLE) -> u64 {
    let mut at = 0u64;
    let mut n = 0;
    // SAFETY: the buffer is the pointer this class fills.
    unsafe { NtQueryInformationThread(thread, THREAD_START_ADDRESS, (&raw mut at).cast(), 8, &mut n) };
    at
}

pub fn cycles(thread: HANDLE) -> u64 {
    let mut c = 0;
    // SAFETY: a plain query on a handle we own.
    unsafe {
        let _ = QueryThreadCycleTime(thread, &mut c);
    }
    c
}

/// The thread's name, made safe for the file: printable ASCII, at most 40 characters, long digit runs blanked.
pub fn thread_name(thread: HANDLE) -> String {
    // SAFETY: the returned string is ours to free.
    unsafe {
        let Ok(p) = GetThreadDescription(thread) else { return String::new() };
        let s = p.to_string().unwrap_or_default();
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p.0.cast())));
        clean_name(&s)
    }
}

pub fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(40).collect();
    let mut out = String::new();
    let mut run = String::new();
    for c in s.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            run.push(c);
            continue;
        }
        // Anything as long as an account number is not a thread name we want in a file.
        out.push_str(if run.len() >= 9 { "#" } else { &run });
        run.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// The image (exe or DLL) that owns an address: its base and its file name without the folder.
pub fn image_at(at: u64) -> Option<(u64, String)> {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: a query; the buffer is ours.
    let n = unsafe { VirtualQuery(Some(at as *const _), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    if n == 0 || info.State != MEM_COMMIT || info.Type != MEM_IMAGE {
        return None;
    }
    let base = info.AllocationBase as u64;
    let mut path = [0u16; 1024];
    // SAFETY: as above.
    let n = unsafe { K32GetMappedFileNameW(GetCurrentProcess(), base as *const _, &mut path) } as usize;
    let path = String::from_utf16_lossy(&path[..n.min(path.len())]);
    // Only the file name: a folder can hold the Windows user name.
    Some((base, path.rsplit(['\\', '/']).next().unwrap_or("").to_string()))
}

/// A thread handle of ours, closed on drop.
pub struct Thread(pub HANDLE);
// SAFETY: a kernel handle may be used from any thread.
unsafe impl Send for Thread {}

impl Thread {
    pub fn id(&self) -> u32 {
        // SAFETY: a query on our handle.
        unsafe { GetThreadId(self.0) }
    }
    pub fn ended(&self) -> bool {
        // SAFETY: as above; time 0 never blocks. (The handles are opened with SYNCHRONIZE.)
        unsafe { windows::Win32::System::Threading::WaitForSingleObject(self.0, 0) != windows::Win32::Foundation::WAIT_TIMEOUT }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        // SAFETY: our own handle, closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// SUSPEND_RESUME | GET_CONTEXT | QUERY_INFORMATION | SYNCHRONIZE
const ACCESS: u32 = 0x2 | 0x8 | 0x40 | 0x10_0000;

/// Every thread of this process, in the kernel's order. Walks only our own process and takes no user-mode lock.
pub fn own_threads(limit: usize) -> Vec<Thread> {
    let mut out: Vec<Thread> = Vec::with_capacity(limit);
    let mut last = HANDLE::default();
    while out.len() < limit {
        let mut next = HANDLE::default();
        // SAFETY: `last` is null or a handle still held in `out`.
        let status = unsafe { NtGetNextThread(GetCurrentProcess(), last, ACCESS, 0, 0, &mut next) };
        if status < 0 {
            debug_assert!(status == STATUS_NO_MORE_ENTRIES || !out.is_empty());
            break;
        }
        out.push(Thread(next));
        last = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_long_numbers_and_odd_characters() {
        assert_eq!(clean_name("FD4JobWorker:3"), "FD4JobWorker:3");
        assert_eq!(clean_name("peer 76561190000000000 rx"), "peer # rx");
        assert_eq!(clean_name("76561190000000000"), "#");
        assert_eq!(clean_name("a\u{1F600}\n\"b"), "a\"b");
    }

    #[test]
    fn a_bad_address_is_refused_without_a_fault() {
        assert!(read_u64(8).is_none());
        let v = 0x1234_5678_9abcu64;
        assert_eq!(read_u64(&raw const v as u64), Some(v));
    }

    #[test]
    fn our_own_threads_and_the_image_are_found() {
        let me = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        assert!(own_threads(512).iter().any(|t| t.id() == me && !t.ended()));
        let (base, name) = image_at(own_threads as *const () as u64).unwrap();
        assert!(base != 0 && name.ends_with(".exe") && !name.contains('\\'), "{name}");
    }
}
