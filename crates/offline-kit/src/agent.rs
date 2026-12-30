//! The child process of the replay host: it owns the address space the snapshot is mapped into and makes the calls.
//!
//! It is as dumb as possible. The parent is its debugger, reads and writes [`CTL`] directly (both run the same exe at
//! the same fixed address) and handles every fault. While a call runs, no system DLL can be executed at all: the few
//! harmless system functions that game code needs everywhere are emulated here, everything else stops the replay.

use std::mem::offset_of;
use std::sync::atomic::{Ordering::SeqCst, compiler_fence};

use crate::calls::Regs;

/// In rax at the agent's own breakpoints: ready for a command, or an emulated function gave up.
pub const READY: u64 = 0x5245_4144_595F_4F4B;
pub const GAVE_UP: u64 = 0x4741_5645_5F55_5021;

/// One block to copy back before every run.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Copy3 {
    pub to: u64,
    pub from: u64,
    pub len: u64,
}

/// Fields of the thread block (TEB) that are replaced during a call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TebFields {
    pub stack_base: u64,
    pub stack_limit: u64,
    pub deallocation: u64,
    pub thread_id: u64,
    pub tls: u64,
    pub fls: u64,
}

#[repr(C, align(16))]
pub struct Control {
    pub regs: Regs,
    /// Registers when the function returned, same order.
    pub out: Regs,
    pub target: u64,
    pub start: u64,
    pub ticks: u64,
    pub teb: TebFields,
    saved: TebFields,
    saved_rsp: u64,
    saved_mxcsr: u32,

    pub command: u32,
    pub runs: u32,
    pub cold: u32,
    pub restore: u64,
    pub restore_len: u64,
    pub touched: u64,
    pub touched_len: u64,
    /// Array for the ticks of each run, or 0.
    pub times: u64,

    /// For the emulated functions.
    pub snapshot_teb: u64,
    pub qpc: u64,
    pub qpc_frequency: u64,
    pub heap: u64,
    pub heap_end: u64,
    /// Bytes in use when a call begins (blocks a recorded call brought along), and now.
    pub heap_floor: u64,
    pub heap_used: u64,
    pub emulated: u64,
    pub exe_base: u64,
    pub exe_size: u64,

    /// For loading a replacement and for the unwind table.
    pub path: [u16; 1024],
    pub symbol: [u8; 256],
    pub answer: u64,
    pub answer2: u64,
}

pub const RUN: u32 = 1;
pub const LOAD: u32 = 2;
pub const UNWIND_TABLE: u32 = 3;

// SAFETY: plain numbers; all zero is valid.
pub static mut CTL: Control = unsafe { std::mem::zeroed() };

macro_rules! teb {
    ($f:ident) => {
        offset_of!(Control, teb) + offset_of!(TebFields, $f)
    };
}
macro_rules! saved {
    ($f:ident) => {
        offset_of!(Control, saved) + offset_of!(TebFields, $f)
    };
}

std::arch::global_asm!(
    ".globl offline_kit_call",
    ".globl offline_kit_returned",
    "offline_kit_call:",
    "push rbx", "push rbp", "push rsi", "push rdi", "push r12", "push r13", "push r14", "push r15",
    "sub rsp, 168",
    "movaps [rsp], xmm6", "movaps [rsp+16], xmm7", "movaps [rsp+32], xmm8", "movaps [rsp+48], xmm9",
    "movaps [rsp+64], xmm10", "movaps [rsp+80], xmm11", "movaps [rsp+96], xmm12", "movaps [rsp+112], xmm13",
    "movaps [rsp+128], xmm14", "movaps [rsp+144], xmm15",
    "lea r15, [rip + {ctl}]",
    "stmxcsr [r15 + {smx}]",
    "mov [r15 + {srsp}], rsp",
    "mov rax, gs:[0x08]", "mov [r15 + {s0}], rax", "mov rax, [r15 + {t0}]", "mov gs:[0x08], rax",
    "mov rax, gs:[0x10]", "mov [r15 + {s1}], rax", "mov rax, [r15 + {t1}]", "mov gs:[0x10], rax",
    "mov rax, gs:[0x1478]", "mov [r15 + {s2}], rax", "mov rax, [r15 + {t2}]", "mov gs:[0x1478], rax",
    "mov rax, gs:[0x48]", "mov [r15 + {s3}], rax", "mov rax, [r15 + {t3}]", "mov gs:[0x48], rax",
    "mov rax, gs:[0x58]", "mov [r15 + {s4}], rax", "mov rax, [r15 + {t4}]", "mov gs:[0x58], rax",
    "mov rax, gs:[0x17C8]", "mov [r15 + {s5}], rax", "mov rax, [r15 + {t5}]", "mov gs:[0x17C8], rax",
    "ldmxcsr [r15 + {mx}]",
    "vzeroupper",
    "cld",
    "movaps xmm0, [r15 + {x}]", "movaps xmm1, [r15 + {x}+16]", "movaps xmm2, [r15 + {x}+32]",
    "movaps xmm3, [r15 + {x}+48]", "movaps xmm4, [r15 + {x}+64]", "movaps xmm5, [r15 + {x}+80]",
    "mov rsp, [r15 + 32]",
    "lea rax, [rip + offline_kit_returned]",
    "mov [rsp], rax",
    "mov rbx, [r15 + 24]", "mov rbp, [r15 + 40]", "mov rsi, [r15 + 48]", "mov rdi, [r15 + 56]",
    "mov r12, [r15 + 96]", "mov r13, [r15 + 104]", "mov r14, [r15 + 112]", "mov r15, [r15 + 120]",
    "lfence", "rdtsc", "lfence",
    "shl rdx, 32", "or rax, rdx",
    "mov [rip + {ctl} + {start}], rax",
    "mov rcx, [rip + {ctl} + 8]", "mov rdx, [rip + {ctl} + 16]",
    "mov r8, [rip + {ctl} + 64]", "mov r9, [rip + {ctl} + 72]", "mov r10, [rip + {ctl} + 80]", "mov r11, [rip + {ctl} + 88]",
    "mov rax, [rip + {ctl}]",
    "jmp qword ptr [rip + {ctl} + {target}]",
    // The function returns here; the parent also sends the thread here to give a call up.
    "offline_kit_returned:",
    "mov [rip + {ctl} + {out}], rax",
    "mov [rip + {ctl} + {out} + 16], rdx",
    "lfence", "rdtsc", "lfence",
    "shl rdx, 32", "or rax, rdx",
    "sub rax, [rip + {ctl} + {start}]",
    "mov [rip + {ctl} + {ticks}], rax",
    "lea rax, [rip + {ctl} + {out}]",
    "mov [rax + 8], rcx", "mov [rax + 24], rbx", "mov [rax + 32], rsp", "mov [rax + 40], rbp", "mov [rax + 48], rsi",
    "mov [rax + 56], rdi", "mov [rax + 64], r8", "mov [rax + 72], r9", "mov [rax + 80], r10", "mov [rax + 88], r11",
    "mov [rax + 96], r12", "mov [rax + 104], r13", "mov [rax + 112], r14", "mov [rax + 120], r15",
    "movups [rax + {xo}], xmm0", "movups [rax + {xo} + 16], xmm1",
    "stmxcsr [rax + {mo}]",
    "cld",
    "lea r15, [rip + {ctl}]",
    "mov rsp, [r15 + {srsp}]",
    "mov rax, [r15 + {s0}]", "mov gs:[0x08], rax", "mov rax, [r15 + {s1}]", "mov gs:[0x10], rax",
    "mov rax, [r15 + {s2}]", "mov gs:[0x1478], rax", "mov rax, [r15 + {s3}]", "mov gs:[0x48], rax",
    "mov rax, [r15 + {s4}]", "mov gs:[0x58], rax", "mov rax, [r15 + {s5}]", "mov gs:[0x17C8], rax",
    "ldmxcsr [r15 + {smx}]",
    "vzeroupper",
    "movaps xmm6, [rsp]", "movaps xmm7, [rsp+16]", "movaps xmm8, [rsp+32]", "movaps xmm9, [rsp+48]",
    "movaps xmm10, [rsp+64]", "movaps xmm11, [rsp+80]", "movaps xmm12, [rsp+96]", "movaps xmm13, [rsp+112]",
    "movaps xmm14, [rsp+128]", "movaps xmm15, [rsp+144]",
    "add rsp, 168",
    "pop r15", "pop r14", "pop r13", "pop r12", "pop rdi", "pop rsi", "pop rbp", "pop rbx",
    "ret",
    ".globl offline_kit_nothing",
    "offline_kit_nothing:",
    "ret",
    ctl = sym CTL,
    x = const offset_of!(Regs, xmm),
    mx = const offset_of!(Regs, mxcsr),
    out = const offset_of!(Control, out),
    xo = const offset_of!(Regs, xmm),
    mo = const offset_of!(Regs, mxcsr),
    target = const offset_of!(Control, target),
    start = const offset_of!(Control, start),
    ticks = const offset_of!(Control, ticks),
    srsp = const offset_of!(Control, saved_rsp),
    smx = const offset_of!(Control, saved_mxcsr),
    t0 = const teb!(stack_base), t1 = const teb!(stack_limit), t2 = const teb!(deallocation),
    t3 = const teb!(thread_id), t4 = const teb!(tls), t5 = const teb!(fls),
    s0 = const saved!(stack_base), s1 = const saved!(stack_limit), s2 = const saved!(deallocation),
    s3 = const saved!(thread_id), s4 = const saved!(tls), s5 = const saved!(fls),
);

unsafe extern "C" {
    fn offline_kit_call();
    fn offline_kit_returned();
    fn offline_kit_nothing();
}

pub fn returned() -> u64 {
    offline_kit_returned as *const () as u64
}
/// A function that does nothing, to measure the cost of measuring.
pub fn nothing() -> u64 {
    offline_kit_nothing as *const () as u64
}

fn stop(code: u64, a: u64, b: u64) {
    compiler_fence(SeqCst);
    // SAFETY: the parent is always attached as the debugger and continues after the breakpoint.
    unsafe { std::arch::asm!("int3", in("rax") code, in("rcx") a, in("rdx") b) };
    compiler_fence(SeqCst);
}

/// The child's whole life. Never returns; the parent ends the process.
pub fn agent_main() -> ! {
    loop {
        stop(READY, 0, 0);
        // SAFETY: the only thread; the parent writes only while we stand at the breakpoint.
        unsafe {
            let c = &raw mut CTL;
            match (&raw const (*c).command).read_volatile() {
                RUN => run(c),
                LOAD => load(c),
                UNWIND_TABLE => {
                    use windows::Win32::System::Diagnostics::Debug::RtlAddFunctionTable;
                    let entries = std::slice::from_raw_parts((*c).answer as *const _, (*c).answer2 as usize);
                    (*c).answer = u64::from(RtlAddFunctionTable(entries, (*c).target));
                }
                _ => {}
            }
        }
    }
}

/// Runs the call `runs` times. No system call, no library call: every DLL is locked while this runs.
unsafe fn run(c: *mut Control) {
    // SAFETY: the parent filled the lists with addresses that are valid in this process.
    unsafe {
        let mut i = 0;
        // Read each time: the parent sets it to 0 when a call was given up.
        while i < (&raw const (*c).runs).read_volatile() as usize {
            for k in 0..(*c).restore_len as usize {
                let b = ((*c).restore as *const Copy3).add(k).read();
                std::arch::asm!("rep movsb", inout("rdi") b.to => _, inout("rsi") b.from => _, inout("rcx") b.len => _,
                    options(nostack, preserves_flags));
            }
            (*c).heap_used = (*c).heap_floor;
            if (*c).cold != 0 {
                for k in 0..(*c).touched_len as usize {
                    let page = ((*c).touched as *const u64).add(k).read();
                    for line in 0..64 {
                        std::arch::x86_64::_mm_clflush((page + line * 64) as *const u8);
                    }
                }
                std::arch::x86_64::_mm_mfence();
            }
            offline_kit_call();
            if (*c).times != 0 {
                ((*c).times as *mut u64).add(i).write((*c).ticks);
            }
            i += 1;
        }
    }
}

unsafe fn load(c: *mut Control) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    // SAFETY: the parent wrote zero-ended strings.
    unsafe {
        (*c).answer = 0;
        match LoadLibraryW(windows::core::PCWSTR((&raw const (*c).path).cast())) {
            Ok(m) => {
                (*c).answer2 = m.0 as u64;
                if let Some(f) = GetProcAddress(m, windows::core::PCSTR((&raw const (*c).symbol).cast())) {
                    (*c).answer = f as usize as u64;
                }
            }
            Err(e) => (*c).answer2 = e.code().0 as u32 as u64 | 1 << 63,
        }
    }
}

// ---- emulated system functions ----
// They run with the snapshot's thread-local data in place, so nothing here may use this program's own.

/// Reasons an emulated function gives up.
pub const REASONS: [&str; 6] = [
    "",
    "waits for a lock that another thread holds in the snapshot",
    "releases a lock it does not hold",
    "the replay's own heap is full",
    "frees, resizes or measures a Windows heap block made before the snapshot",
    "asks for thread data the kit cannot read",
];

fn give_up(reason: u64, object: u64) {
    stop(GAVE_UP, reason, object);
}
fn count() {
    // SAFETY: one thread.
    unsafe { CTL.emulated += 1 };
}
fn ctl<T: Copy>(f: impl Fn(&Control) -> T) -> T {
    // SAFETY: one thread, and no reference is kept.
    unsafe {
        let c = &raw const CTL;
        f(&*c)
    }
}

#[repr(C)]
struct CriticalSection {
    debug: u64,
    lock_count: i32,
    recursion: i32,
    owner: u64,
    semaphore: u64,
    spin: u64,
}

unsafe extern "system" fn enter(cs: *mut CriticalSection) {
    count();
    let me = ctl(|c| c.teb.thread_id);
    // SAFETY: the game passes its own lock.
    unsafe {
        if (*cs).recursion != 0 && (*cs).owner != me {
            return give_up(1, cs as u64);
        }
        if (*cs).recursion == 0 {
            (*cs).lock_count = -2;
            (*cs).owner = me;
        }
        (*cs).recursion += 1;
    }
}
unsafe extern "system" fn try_enter(cs: *mut CriticalSection) -> i32 {
    // SAFETY: as above.
    unsafe {
        if (*cs).recursion != 0 && (*cs).owner != ctl(|c| c.teb.thread_id) {
            count();
            return 0;
        }
        enter(cs);
    }
    1
}
unsafe extern "system" fn leave(cs: *mut CriticalSection) {
    count();
    // SAFETY: as above.
    unsafe {
        if (*cs).recursion <= 0 {
            return give_up(2, cs as u64);
        }
        (*cs).recursion -= 1;
        if (*cs).recursion == 0 {
            (*cs).owner = 0;
            (*cs).lock_count = -1;
        }
    }
}
unsafe extern "system" fn lock_exclusive(l: *mut u64) {
    count();
    // SAFETY: the game passes its own lock (SRW: bit 0 = held, sharers in the bits from 4 up).
    unsafe {
        if *l != 0 {
            return give_up(1, l as u64);
        }
        *l = 1;
    }
}
unsafe extern "system" fn try_lock_exclusive(l: *mut u64) -> u8 {
    count();
    // SAFETY: as above.
    unsafe {
        if *l != 0 {
            return 0;
        }
        *l = 1;
    }
    1
}
unsafe extern "system" fn unlock_exclusive(l: *mut u64) {
    count();
    // SAFETY: as above.
    unsafe {
        if *l != 1 {
            return give_up(2, l as u64);
        }
        *l = 0;
    }
}
unsafe extern "system" fn lock_shared(l: *mut u64) {
    count();
    // SAFETY: as above.
    unsafe {
        if *l == 0 {
            *l = 0x11;
        } else if *l & 0xF == 1 && *l > 0xF {
            *l += 0x10;
        } else {
            give_up(1, l as u64);
        }
    }
}
unsafe extern "system" fn try_lock_shared(l: *mut u64) -> u8 {
    // SAFETY: as above.
    unsafe {
        if *l != 0 && (*l & 0xF != 1 || *l <= 0xF) {
            count();
            return 0;
        }
        lock_shared(l);
    }
    1
}
unsafe extern "system" fn unlock_shared(l: *mut u64) {
    count();
    // SAFETY: as above.
    unsafe {
        if *l & 0xF != 1 || *l <= 0xF {
            return give_up(2, l as u64);
        }
        *l = if *l == 0x11 { 0 } else { *l - 0x10 };
    }
}
extern "system" fn thread_id() -> u32 {
    count();
    ctl(|c| c.teb.thread_id) as u32
}
unsafe extern "system" fn process_id() -> u32 {
    count();
    // SAFETY: the snapshot's thread block is mapped at its old address.
    unsafe { *((ctl(|c| c.snapshot_teb) + 0x40) as *const u32) }
}
unsafe extern "system" fn last_error() -> u32 {
    count();
    // SAFETY: as above.
    unsafe { *((ctl(|c| c.snapshot_teb) + 0x68) as *const u32) }
}
unsafe extern "system" fn set_last_error(e: u32) {
    count();
    // SAFETY: as above.
    unsafe { *((ctl(|c| c.snapshot_teb) + 0x68) as *mut u32) = e }
}
/// The thread's slot from TlsAlloc: 64 in the thread block, 1024 more behind a pointer.
unsafe fn tls_slot(i: u32) -> *mut u64 {
    let teb = ctl(|c| c.snapshot_teb);
    // SAFETY: as above.
    unsafe {
        if i < 64 {
            return (teb + 0x1480 + u64::from(i) * 8) as *mut u64;
        }
        let more = *((teb + 0x1780) as *const u64);
        if more == 0 || i >= 64 + 1024 {
            give_up(5, i.into());
        }
        (more + u64::from(i - 64) * 8) as *mut u64
    }
}
unsafe extern "system" fn tls_get(i: u32) -> u64 {
    count();
    // SAFETY: as above.
    unsafe { *tls_slot(i) }
}
unsafe extern "system" fn tls_set(i: u32, v: u64) -> i32 {
    count();
    // SAFETY: as above.
    unsafe { *tls_slot(i) = v };
    1
}
/// Clocks stand still at the snapshot's moment, so that a replay can be repeated.
unsafe extern "system" fn counter(out: *mut u64) -> i32 {
    count();
    // SAFETY: the caller's variable.
    unsafe { *out = ctl(|c| c.qpc) };
    1
}
unsafe extern "system" fn frequency(out: *mut u64) -> i32 {
    count();
    // SAFETY: the caller's variable.
    unsafe { *out = ctl(|c| c.qpc_frequency) };
    1
}
extern "system" fn milliseconds() -> u64 {
    count();
    ctl(|c| (c.qpc as u128 * 1000 / c.qpc_frequency.max(1) as u128) as u64)
}
/// Windows heap calls get memory of the replay itself; addresses repeat from run to run.
unsafe extern "system" fn heap_alloc(_heap: u64, _flags: u32, size: u64) -> u64 {
    count();
    let need = (size + 16).next_multiple_of(16);
    // SAFETY: one thread; the arena belongs to the replay.
    unsafe {
        let c = &raw mut CTL;
        let at = (*c).heap + (*c).heap_used;
        if at + need > (*c).heap_end {
            give_up(3, size);
            return 0;
        }
        (*c).heap_used += need;
        *(at as *mut u64) = size;
        std::arch::asm!("rep stosb", inout("rdi") at + 16 => _, inout("rcx") need - 16 => _, in("al") 0u8, options(nostack, preserves_flags));
        at + 16
    }
}
fn ours(p: u64) -> bool {
    ctl(|c| p > c.heap && p < c.heap_end)
}
extern "system" fn heap_free(_heap: u64, _flags: u32, p: u64) -> i32 {
    count();
    if p != 0 && !ours(p) {
        give_up(4, p);
    }
    1
}
unsafe extern "system" fn heap_size(_heap: u64, _flags: u32, p: u64) -> u64 {
    count();
    if !ours(p) {
        give_up(4, p);
        return 0;
    }
    // SAFETY: the size stands before each of our blocks.
    unsafe { *((p - 16) as *const u64) }
}
unsafe extern "system" fn heap_realloc(heap: u64, flags: u32, p: u64, size: u64) -> u64 {
    // SAFETY: old and new block are ours.
    unsafe {
        let old = heap_size(heap, flags, p);
        let new = heap_alloc(heap, flags, size);
        if new != 0 {
            std::arch::asm!("rep movsb", inout("rdi") new => _, inout("rsi") p => _, inout("rcx") old.min(size) => _, options(nostack, preserves_flags));
        }
        new
    }
}

/// Finds the module an address belongs to; Windows does not know the mapped exe as one. C++ exceptions ask this.
unsafe extern "system" fn pc_to_header(pc: u64, base: *mut u64) -> u64 {
    count();
    let (exe, size) = ctl(|c| (c.exe_base, c.exe_size));
    let found = if pc >= exe && pc < exe + size { exe } else { 0 };
    // SAFETY: the caller's variable.
    unsafe { *base = found };
    found
}

/// Signals to other threads that reach nobody. Reports success.
extern "system" fn signal() -> i32 {
    count();
    1
}
unsafe extern "system" fn release_semaphore(_semaphore: u64, _count: i32, before: *mut i32) -> i32 {
    count();
    if !before.is_null() {
        // SAFETY: the caller's variable.
        unsafe { *before = 0 };
    }
    1
}

/// What is emulated, under every name Windows exports it. `no_wake`: signals to other threads too.
pub fn emulated(no_wake: bool) -> Vec<(&'static str, u64)> {
    let e = |f: *const ()| f as u64;
    let mut list = vec![
        ("EnterCriticalSection", e(enter as _)),
        ("RtlEnterCriticalSection", e(enter as _)),
        ("TryEnterCriticalSection", e(try_enter as _)),
        ("RtlTryEnterCriticalSection", e(try_enter as _)),
        ("LeaveCriticalSection", e(leave as _)),
        ("RtlLeaveCriticalSection", e(leave as _)),
        ("AcquireSRWLockExclusive", e(lock_exclusive as _)),
        ("RtlAcquireSRWLockExclusive", e(lock_exclusive as _)),
        ("TryAcquireSRWLockExclusive", e(try_lock_exclusive as _)),
        ("RtlTryAcquireSRWLockExclusive", e(try_lock_exclusive as _)),
        ("ReleaseSRWLockExclusive", e(unlock_exclusive as _)),
        ("RtlReleaseSRWLockExclusive", e(unlock_exclusive as _)),
        ("AcquireSRWLockShared", e(lock_shared as _)),
        ("RtlAcquireSRWLockShared", e(lock_shared as _)),
        ("TryAcquireSRWLockShared", e(try_lock_shared as _)),
        ("RtlTryAcquireSRWLockShared", e(try_lock_shared as _)),
        ("ReleaseSRWLockShared", e(unlock_shared as _)),
        ("RtlReleaseSRWLockShared", e(unlock_shared as _)),
        ("GetCurrentThreadId", e(thread_id as _)),
        ("GetCurrentProcessId", e(process_id as _)),
        ("GetLastError", e(last_error as _)),
        ("RtlGetLastWin32Error", e(last_error as _)),
        ("SetLastError", e(set_last_error as _)),
        ("RtlSetLastWin32Error", e(set_last_error as _)),
        ("TlsGetValue", e(tls_get as _)),
        ("TlsSetValue", e(tls_set as _)),
        ("QueryPerformanceCounter", e(counter as _)),
        ("RtlQueryPerformanceCounter", e(counter as _)),
        ("QueryPerformanceFrequency", e(frequency as _)),
        ("RtlQueryPerformanceFrequency", e(frequency as _)),
        ("GetTickCount", e(milliseconds as _)),
        ("GetTickCount64", e(milliseconds as _)),
        ("timeGetTime", e(milliseconds as _)),
        ("HeapAlloc", e(heap_alloc as _)),
        ("RtlAllocateHeap", e(heap_alloc as _)),
        ("HeapFree", e(heap_free as _)),
        ("RtlFreeHeap", e(heap_free as _)),
        ("HeapSize", e(heap_size as _)),
        ("RtlSizeHeap", e(heap_size as _)),
        ("RtlPcToFileHeader", e(pc_to_header as _)),
        ("HeapReAlloc", e(heap_realloc as _)),
        ("RtlReAllocateHeap", e(heap_realloc as _)),
    ];
    if no_wake {
        list.push(("ReleaseSemaphore", e(release_semaphore as _)));
        let names = [
            "SetEvent",
            "ResetEvent",
            "WakeConditionVariable",
            "WakeAllConditionVariable",
            "RtlWakeConditionVariable",
            "RtlWakeAllConditionVariable",
            "WakeByAddressSingle",
            "WakeByAddressAll",
            "RtlWakeAddressSingle",
            "RtlWakeAddressAll",
        ];
        list.extend(names.map(|n| (n, e(signal as _))));
    }
    list
}

/// Calls that start Windows' own exception handling. With `--seh` they open the system DLLs for the rest of the run.
pub const EXCEPTION_FUNCTIONS: [&str; 8] = [
    "RaiseException",
    "RtlRaiseException",
    "RtlUnwind",
    "RtlUnwindEx",
    "RtlLookupFunctionEntry",
    "RtlVirtualUnwind",
    "RtlCaptureContext",
    "RtlRestoreContext",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assembly_and_the_structures_agree() {
        assert_eq!(offset_of!(Regs, xmm), 128);
        assert_eq!(offset_of!(Control, regs), 0);
        assert_eq!(offset_of!(Control, out) % 16, 0);
    }

    #[test]
    fn a_free_lock_is_taken_nested_and_given_back() {
        let mut cs = CriticalSection { debug: 0, lock_count: -1, recursion: 0, owner: 0, semaphore: 0, spin: 0 };
        let mut srw = 0u64;
        // SAFETY: our own data; nothing gives up here.
        unsafe {
            CTL.teb.thread_id = 5;
            enter(&mut cs);
            assert_eq!(try_enter(&mut cs), 1);
            assert_eq!((cs.lock_count, cs.recursion, cs.owner), (-2, 2, 5));
            leave(&mut cs);
            leave(&mut cs);
            assert_eq!((cs.lock_count, cs.recursion, cs.owner), (-1, 0, 0));
            cs = CriticalSection { recursion: 1, owner: 6, ..cs };
            assert_eq!(try_enter(&mut cs), 0);
            lock_shared(&mut srw);
            lock_shared(&mut srw);
            assert_eq!(try_lock_exclusive(&mut srw), 0);
            unlock_shared(&mut srw);
            unlock_shared(&mut srw);
            assert_eq!(srw, 0);
            lock_exclusive(&mut srw);
            unlock_exclusive(&mut srw);
            assert_eq!(srw, 0);
        }
    }
}
