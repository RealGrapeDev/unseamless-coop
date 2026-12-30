//! Costs and behaviour of the OS calls the sampler is built on, measured on this PC.
#![allow(non_snake_case)]
use std::sync::atomic::*;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::*;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQueryInformationThread(h: HANDLE, class: u32, out: *mut u8, len: u32, ret: *mut u32) -> i32;
    fn LdrLockLoaderLock(flags: u32, disp: *mut u32, cookie: *mut usize) -> i32;
    fn LdrUnlockLoaderLock(flags: u32, cookie: usize) -> i32;
}
fn qpc() -> i64 {
    let mut v = 0;
    unsafe { QueryPerformanceCounter(&mut v).unwrap() };
    v
}
#[repr(C, align(16))]
struct Ctx(CONTEXT);
fn pct(v: &mut [f64], name: &str) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    println!(
        "{name:44} n={n} p50={:.2} p90={:.2} p99={:.2} max={:.2} mean={:.2}",
        v[n / 2],
        v[n * 9 / 10],
        v[n * 99 / 100],
        v[n - 1],
        v.iter().sum::<f64>() / n as f64
    );
}
static STOP: AtomicBool = AtomicBool::new(false);
fn main() {
    let us = |t: i64| t as f64 / 10.0;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    }
    static TID: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
    static ADDR: AtomicUsize = AtomicUsize::new(0);
    std::thread::spawn(|| {
        TID[0].store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
        let mut x = 1u64;
        let mut big = [0u8; 20000];
        ADDR.store(big.as_ptr() as usize, Ordering::SeqCst);
        while !STOP.load(Ordering::Relaxed) {
            x = x.wrapping_mul(3).rotate_left(5);
            big[(x % 20000) as usize] = x as u8;
        }
        std::hint::black_box((x, big));
    });
    std::thread::spawn(|| {
        TID[1].store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
        loop {
            std::thread::sleep(Duration::from_secs(1000));
        }
    });
    std::thread::spawn(|| {
        TID[2].store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
        loop {
            let t = qpc();
            while qpc() - t < 20_000 {}
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    let hs: Vec<HANDLE> = TID
        .iter()
        .map(|t| unsafe {
            OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, false, t.load(Ordering::SeqCst)).unwrap()
        })
        .collect();
    let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).unwrap() };
    let wait = |us: i64| unsafe {
        let due = -us * 10;
        SetWaitableTimer(timer, &due, 0, None, None, false).unwrap();
        WaitForSingleObject(timer, INFINITE);
    };
    for req in [300i64, 500, 700, 1000, 1300] {
        let mut v = vec![];
        let mut c0 = 0;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c0).unwrap() };
        for _ in 0..500 {
            let t = qpc();
            wait(req);
            v.push(us(qpc() - t));
        }
        let mut c1 = 0;
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c1).unwrap() };
        pct(&mut v, &format!("timer asked {req} us"));
        println!("    own cycles per wake: {} (~{:.2} us)", (c1 - c0) / 500, (c1 - c0) as f64 / 500.0 / 3700.0);
    }
    for (i, name) in ["spinning", "sleeping", "2 ms on / 2 ms off"].iter().enumerate() {
        println!("--- {name}");
        let mut last = 0u64;
        let mut zero = 0;
        let mut waiting = 0;
        let mut d = vec![];
        let mut tq = vec![];
        let mut tl = vec![];
        let mut st = 0;
        let mut info = [0u64; 3];
        for _ in 0..1000 {
            wait(1000);
            let mut c = 0;
            let t0 = qpc();
            unsafe { QueryThreadCycleTime(hs[i], &mut c).unwrap() };
            let t1 = qpc();
            let mut r = 0;
            let s = unsafe { NtQueryInformationThread(hs[i], 21, (&raw mut info).cast(), 24, &mut r) };
            let t2 = qpc();
            if s >= 0 {
                waiting += 1
            } else {
                st = s
            }
            if c == last {
                zero += 1
            }
            d.push((c - last) as f64 / 3700.0);
            last = c;
            tq.push(us(t1 - t0));
            tl.push(us(t2 - t1));
        }
        d.remove(0);
        pct(&mut d, "cycle delta per ms (us)");
        println!("    unchanged {zero}/1000; LastSystemCall says waiting {waiting}/1000, else status {st:#x}, info {info:x?}");
        pct(&mut tq, "QueryThreadCycleTime us");
        pct(&mut tl, "ThreadLastSystemCall us");
    }
    println!("--- suspend");
    for (i, name) in ["spinning", "sleeping"].iter().enumerate() {
        for flags in [CONTEXT_CONTROL_AMD64, CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64] {
            for copy in [0usize, 4096, 8192, 16384] {
                let mut all = vec![];
                let mut a = vec![];
                let mut b = vec![];
                let mut c = vec![];
                let mut e = vec![];
                let mut buf = vec![0u8; 16384];
                let mut ll = vec![];
                for _ in 0..1000 {
                    wait(500);
                    let mut ctx: Ctx = unsafe { std::mem::zeroed() };
                    ctx.0.ContextFlags = flags;
                    let mut n = 0;
                    let tl = qpc();
                    let mut disp = 0;
                    let mut ck = 0;
                    unsafe { LdrLockLoaderLock(2, &mut disp, &mut ck) };
                    let t0 = qpc();
                    unsafe { SuspendThread(hs[i]) };
                    let t1 = qpc();
                    unsafe { GetThreadContext(hs[i], &mut ctx.0).unwrap() };
                    let t2 = qpc();
                    if copy > 0 {
                        let _ =
                            unsafe { ReadProcessMemory(GetCurrentProcess(), ctx.0.Rsp as _, buf.as_mut_ptr().cast(), copy, Some(&mut n)) };
                    }
                    let t3 = qpc();
                    unsafe { ResumeThread(hs[i]) };
                    let t4 = qpc();
                    if disp == 1 {
                        unsafe { LdrUnlockLoaderLock(0, ck) };
                    }
                    let t5 = qpc();
                    all.push(us(t4 - t0));
                    a.push(us(t1 - t0));
                    b.push(us(t2 - t1));
                    c.push(us(t3 - t2));
                    e.push(us(t4 - t3));
                    ll.push(us(t0 - tl + t5 - t4));
                }
                println!("{name} flags {:#x} copy {copy}", flags.0);
                pct(&mut all, "  whole");
                pct(&mut a, "  suspend");
                pct(&mut b, "  context");
                pct(&mut c, "  copy");
                pct(&mut e, "  resume");
                pct(&mut ll, "  loader lock try+release");
            }
        }
    }
    STOP.store(true, Ordering::SeqCst);
}
