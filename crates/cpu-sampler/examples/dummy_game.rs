//! A stand-in for the game with known costs, to prove the sampler and to try to break it.
//!
//! ```text
//! dummy_game run SECONDS OUT.csp      60 fps with known functions, workers, heap, lock, loader and thread churn
//! dummy_game hard SECONDS OUT.csp     the same with 5000 holds a second and no budget, to provoke a deadlock
//! dummy_game small SECONDS OUT.csp    hard, into a file of at most 4 MB
//! dummy_game calm SECONDS OUT.csp     the same without the churn, for the accuracy
//! dummy_game overhead SECONDS OUT.csp what sampling steals from a thread that never rests
//! dummy_game exits COUNT              ends processes in several ways in the middle of heavy sampling, looks for hangs
//! dummy_game unload COUNT             loads, uses and unloads a host DLL again and again
//! ```
//! `run` also writes OUT.csp.truth.json: the names and the really measured times, for `tool/verify.cjs`.
#![allow(clippy::missing_safety_doc)]

use std::arch::x86_64::_rdtsc;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use cpu_sampler::{Config, frame_begin, set_phase};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, HANDLE};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR, s, w};

static TSC_PER_US: AtomicU64 = AtomicU64::new(3700);
static STOP: AtomicBool = AtomicBool::new(false);
static SLOW: AtomicBool = AtomicBool::new(false);

fn tsc() -> u64 {
    // SAFETY: always there on x86-64.
    unsafe { _rdtsc() }
}

fn calibrate() {
    let (t, c) = (Instant::now(), tsc());
    while t.elapsed() < Duration::from_millis(50) {}
    TSC_PER_US.store((tsc() - c) / t.elapsed().as_micros() as u64, SeqCst);
}

/// Functions with a known cost. Each burns its time in its own loop, measures itself and adds that to its totals
/// (all frames, slow frames).
macro_rules! busy {
    ($($name:ident = $salt:literal),* $(,)?) => {
        #[allow(non_upper_case_globals)]
        mod spent { use super::*; $(pub static $name: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];)* }
        $(#[inline(never)]
        fn $name(us: u64) {
            let start = tsc();
            let end = start + us * TSC_PER_US.load(Relaxed);
            let mut x: u64 = $salt;
            let mut now = start;
            while now < end {
                for _ in 0..8 { x = black_box(x.wrapping_mul($salt).rotate_left(7) ^ now); }
                now = tsc();
            }
            black_box(x);
            spent::$name[usize::from(SLOW.load(Relaxed))].fetch_add(now - start, Relaxed);
        })*
        fn truth() -> Vec<(&'static str, usize, [u64; 2])> {
            vec![$((stringify!($name), $name as *const () as usize, [spent::$name[0].load(SeqCst), spent::$name[1].load(SeqCst)])),*]
        }
    };
}
busy! {
    integrate = 0x9e3779b97f4a7c15, collide = 0xc2b2ae3d27d4eb4f, animate = 0x165667b19e3779f9, sort_draws = 0x27d4eb2f165667c5,
    record_list = 0x85ebca6b9e3779b1, load_burst = 0xd6e8feb86659fd93, tiny_step = 0xa0761d6478bd642f, job_cloth = 0xe7037ed1a0b428db,
    job_ai = 0x8ebc6af09c88c6e3, frame_limiter = 0x589965cc75374cc3, wait_for_workers = 0x1d8e4e27c47d124f,
}

#[inline(never)]
fn physics_step() {
    integrate(2000);
    collide(1000);
    black_box(());
}

/// Deep recursion with a stack array, so that the chain is long.
#[inline(never)]
fn draw_tree(depth: u32) -> u64 {
    let pad = black_box([u64::from(depth); 12]);
    if depth == 0 {
        record_list(1500)
    } else {
        black_box(draw_tree(depth - 1));
    }
    black_box(pad)[3]
}

/// Heap work: the time goes to the system's allocator.
#[inline(never)]
fn allocate(us: u64) {
    let end = tsc() + us * TSC_PER_US.load(Relaxed);
    let mut keep: Vec<Vec<u8>> = Vec::new();
    let mut n = 1usize;
    while tsc() < end {
        n = n.wrapping_mul(0x5851_f42d).wrapping_add(11);
        keep.push(Vec::with_capacity(16 + (n >> 8) % 3000));
        if keep.len() > 64 {
            keep.swap_remove(n % 64);
        }
    }
    black_box(keep);
}

const WORKERS: usize = 6;
static JOBS: Mutex<u64> = Mutex::new(0);
static JOB_READY: Condvar = Condvar::new();
static JOBS_LEFT: AtomicU32 = AtomicU32::new(0);

fn worker(n: usize) {
    let mut seen = 0;
    loop {
        {
            let mut round = JOBS.lock().unwrap();
            while *round == seen {
                round = JOB_READY.wait(round).unwrap();
            }
            seen = *round;
        }
        if n.is_multiple_of(2) {
            job_cloth(2000)
        } else {
            job_ai(1000)
        }
        JOBS_LEFT.fetch_sub(1, SeqCst);
        if STOP.load(SeqCst) {
            return;
        }
    }
}

/// Waits like the game's join: a busy loop until all jobs are done.
#[inline(never)]
fn join_workers() {
    while JOBS_LEFT.load(SeqCst) != 0 {
        wait_for_workers(2);
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new().name(name.into()).spawn(f).unwrap()
}

/// Everything around the game that could upset the sampler.
fn churn() {
    for n in 0..3 {
        spawn(&format!("heap churn {n}"), || {
            while !STOP.load(Relaxed) {
                allocate(300);
                std::thread::sleep(Duration::from_micros(200));
            }
        });
    }
    static HOT: Mutex<u64> = Mutex::new(0);
    for n in 0..2 {
        spawn(&format!("HavokWorkerThread lock {n}"), || {
            while !STOP.load(Relaxed) {
                for _ in 0..2000 {
                    *HOT.lock().unwrap() += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
    }
    // Sampled by name, holds the loader lock again and again.
    spawn("HavokWorkerThread loader", || {
        while !STOP.load(Relaxed) {
            for dll in [w!("version.dll"), w!("winmm.dll"), w!("dbghelp.dll")] {
                // SAFETY: loads and frees a system library.
                unsafe {
                    if let Ok(m) = LoadLibraryW(dll) {
                        let _ = FreeLibrary(m);
                    }
                }
            }
        }
    });
    // Threads that are found by name and die while they are sampled.
    spawn("spawner", || {
        while !STOP.load(Relaxed) {
            let t = spawn("GXWorkerThread short", || {
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(700) {
                    allocate(500);
                }
            });
            t.join().unwrap();
        }
    });
}

/// Suspends random workers for a moment, as a crash handler or another tool would.
fn disturb(ids: Vec<u32>) {
    spawn("suspender", move || {
        let mut k = 0;
        while !STOP.load(Relaxed) {
            k += 1;
            // SAFETY: our own threads; every suspend is followed by its resume.
            unsafe {
                if let Ok(h) = OpenThread(THREAD_SUSPEND_RESUME, false, ids[k % ids.len()]) {
                    SuspendThread(h);
                    let t = tsc();
                    while tsc() - t < 150 * TSC_PER_US.load(Relaxed) {
                        std::hint::spin_loop();
                    }
                    ResumeThread(h);
                    let _ = CloseHandle(h);
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    });
}

fn run(seconds: f64, out: PathBuf, sample: bool, mode: &str) {
    let calm = mode == "calm";
    if !calm {
        churn();
    }
    let ids: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(vec![])));
    for n in 0..WORKERS {
        spawn(&format!("FD4JobWorker:{n}"), move || {
            // SAFETY: a plain query.
            ids.lock().unwrap().push(unsafe { GetCurrentThreadId() });
            worker(n)
        });
    }
    std::thread::sleep(Duration::from_millis(300));
    if !calm {
        disturb(ids.lock().unwrap().clone());
    }
    if sample {
        let c = Config { phase_names: vec![(0x200, "dummy wait".into())], on_event: Some(|t| println!("event: {t}")), ..Config::new(&out) };
        let hard = Config {
            main_hz: 5000,
            other_hz: 5000,
            frame_budget_us: 100_000,
            cpu_budget_permille: 1000,
            stack_bytes: 64 << 10,
            ..c.clone()
        };
        cpu_sampler::start(match mode {
            "hard" => hard,
            "small" => Config { max_bytes: 4 << 20, ..hard },
            _ => c,
        })
        .unwrap();
    }
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    let frame = 16_667 * TSC_PER_US.load(Relaxed);
    let (mut n, mut slow_frames, mut asleep) = (0u64, 0u64, 0u64);
    let mut next = tsc() + frame;
    // Whole-frame totals leave out the first second, which the sampler spends on getting ready.
    while Instant::now() < end {
        n += 1;
        let slow = n % 40 == 0;
        slow_frames += u64::from(slow);
        frame_begin();
        SLOW.store(slow, Relaxed);
        set_phase(0x40);
        *JOBS.lock().unwrap() += 1;
        JOBS_LEFT.store(WORKERS as u32, SeqCst);
        JOB_READY.notify_all();
        physics_step();
        set_phase(0x4a);
        animate(1500);
        if slow {
            load_burst(15_000);
        }
        for _ in 0..50 {
            tiny_step(4);
        }
        join_workers();
        set_phase(0x62);
        allocate(1000);
        set_phase(0x99);
        sort_draws(1000);
        draw_tree(20);
        set_phase(0x200);
        let t = tsc();
        std::thread::sleep(Duration::from_millis(3));
        asleep += tsc() - t;
        set_phase(0xa4);
        let now = tsc();
        if next > now {
            frame_limiter((next - now) / TSC_PER_US.load(Relaxed));
            next += frame;
        } else {
            next = now + frame;
        }
    }
    let stats = cpu_sampler::stop();
    STOP.store(true, SeqCst);
    println!("{n} frames, {slow_frames} slow");
    println!("{stats:#?}");
    // SAFETY: a query for our own base.
    let base = unsafe { GetModuleHandleW(None) }.unwrap().0 as usize;
    let ms = |c: u64| c as f64 / TSC_PER_US.load(Relaxed) as f64 / 1000.0;
    let mut rows: Vec<String> = truth()
        .into_iter()
        .map(|(name, at, [a, b])| {
            format!("{{\"name\":\"{name}\",\"offset\":{},\"normal_ms\":{:.3},\"slow_ms\":{:.3}}}", at - base, ms(a), ms(b))
        })
        .collect();
    for (name, at) in [
        ("physics_step", physics_step as *const () as usize),
        ("draw_tree", draw_tree as *const () as usize),
        ("allocate", allocate as *const () as usize),
        ("join_workers", join_workers as *const () as usize),
    ] {
        rows.push(format!("{{\"name\":\"{name}\",\"offset\":{}}}", at - base));
    }
    let text = format!(
        "{{\"frames\":{},\"slow_frames\":{slow_frames},\"asleep_ms\":{:.3},\"functions\":[{}]}}",
        n - 1,
        ms(asleep),
        rows.join(",")
    );
    std::fs::write(out.with_extension("csp.truth.json"), text).unwrap();
}

/// A loop that never rests sees every interruption as a jump of the clock. `tool/overhead.cjs` puts these jumps next to
/// the sampler's own times, which leaves out what other programs steal.
fn overhead(seconds: f64, out: PathBuf) {
    // SAFETY: our own thread's priority: other programs should not take part in this measurement.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let per_us = TSC_PER_US.load(Relaxed);
    let qpc = || {
        let mut v = 0;
        // SAFETY: a plain query.
        unsafe {
            let _ = windows::Win32::System::Performance::QueryPerformanceCounter(&mut v);
        }
        v
    };
    cpu_sampler::start(Config::new(&out)).unwrap();
    let (start, mut last, mut frame) = (tsc(), tsc(), 0);
    let mut gaps: Vec<(i64, u64)> = Vec::with_capacity(1 << 20);
    while last - start < (seconds * 1e6) as u64 * per_us {
        let now = tsc();
        if now - last > per_us / 4 && gaps.len() < gaps.capacity() {
            gaps.push((qpc(), now - last));
        }
        last = now;
        if now - frame > 16_667 * per_us {
            frame_begin();
            frame = now;
        }
    }
    println!("{:#?}", cpu_sampler::stop());
    let rows: Vec<String> = gaps.iter().map(|(at, d)| format!("[{at},{:.2}]", *d as f64 / per_us as f64)).collect();
    std::fs::write(out.with_extension("csp.gaps.json"), format!("[{}]", rows.join(","))).unwrap();
}

/// The process that is to end: samples itself as hard as it can and then goes down in the given way.
fn dying(kind: &str, after_us: u64) -> ! {
    let file = std::env::temp_dir().join(format!("cpu-sampler-exit-{}.csp", std::process::id()));
    // Process ids come back.
    let _ = std::fs::remove_file(&file);
    let c = Config { main_hz: 10_000, other_hz: 10_000, frame_budget_us: 1_000_000, cpu_budget_permille: 1000, ..Config::new(file) };
    for n in 0..4 {
        spawn(&format!("FD4JobWorker:{n}"), || {
            loop {
                allocate(1000);
            }
        });
    }
    cpu_sampler::start(c).unwrap();
    let t = tsc();
    while tsc() - t < after_us * TSC_PER_US.load(Relaxed) {
        frame_begin();
        allocate(200);
    }
    if kind == "check" {
        println!("{:?}", cpu_sampler::stop());
        std::process::exit(0);
    }
    // SAFETY: ends the process.
    unsafe {
        match kind {
            "terminate" => {
                let _ = TerminateProcess(GetCurrentProcess(), 0);
            }
            "worker" => {
                std::thread::spawn(|| ExitProcess(0)).join().unwrap();
            }
            _ => ExitProcess(0),
        }
    }
    unreachable!()
}

fn exits(count: usize) {
    let me = std::env::current_exe().unwrap();
    for kind in ["exit", "terminate", "worker"] {
        let (mut hung, mut bad, mut worst) = (0, 0, Duration::ZERO);
        for batch in 0..count.div_ceil(8) {
            let mut kids: Vec<_> = (0..8)
                .map(|k| {
                    let after = 60_000 + (batch * 8 + k) as u64 * 977 % 20_000;
                    std::process::Command::new(&me).args(["dying", kind, &after.to_string()]).spawn().unwrap()
                })
                .collect();
            let t = Instant::now();
            for kid in &mut kids {
                loop {
                    if let Some(s) = kid.try_wait().unwrap() {
                        bad += usize::from(s.code() != Some(0));
                        break;
                    }
                    if t.elapsed() > Duration::from_secs(8) {
                        hung += 1;
                        let _ = kid.kill();
                        let _ = kid.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                let _ = std::fs::remove_file(std::env::temp_dir().join(format!("cpu-sampler-exit-{}.csp", kid.id())));
            }
            worst = worst.max(t.elapsed());
        }
        println!("{kind}: {} processes, {hung} hung, {bad} with a wrong exit code, slowest batch {worst:?}", count.div_ceil(8) * 8);
    }
}

fn unload(count: usize) {
    let dll = HSTRING::from(std::env::current_exe().unwrap().with_file_name("host_dll.dll").as_os_str());
    let (mut holds, mut stayed) = (0, 0);
    for n in 0..count {
        // SAFETY: the DLL next to this program, with the three functions named here.
        unsafe {
            let m = LoadLibraryW(PCWSTR(dll.as_ptr())).unwrap();
            let start: unsafe extern "C" fn(*const u8) -> bool = std::mem::transmute(GetProcAddress(m, s!("host_start")).unwrap());
            let frame: extern "C" fn() = std::mem::transmute(GetProcAddress(m, s!("host_frame")).unwrap());
            let stop: extern "C" fn() -> u64 = std::mem::transmute(GetProcAddress(m, s!("host_stop")).unwrap());
            let file = std::env::temp_dir().join(format!("cpu-sampler-unload-{}-{n}.csp", std::process::id()));
            assert!(start(format!("{}\0", file.display()).as_ptr()));
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(60) {
                frame();
                allocate(500);
            }
            if n % 2 == 1 {
                // Unloading without stop: the sampler's own reference keeps the DLL in place.
                let _ = FreeLibrary(m);
                assert!(GetModuleHandleW(PCWSTR(dll.as_ptr())).is_ok());
            }
            holds += stop();
            if n.is_multiple_of(2) {
                let _ = FreeLibrary(m);
            }
            let t = Instant::now();
            while GetModuleHandleW(PCWSTR(dll.as_ptr())).is_ok() && t.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(1));
            }
            stayed += usize::from(GetModuleHandleW(PCWSTR(dll.as_ptr())).is_ok());
            let _ = std::fs::remove_file(file);
        }
    }
    println!("{count} rounds, {holds} holds, still loaded afterwards: {stayed}");
}

fn main() {
    let _ = HANDLE::default();
    calibrate();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    match a[..] {
        [mode @ ("run" | "calm" | "hard" | "small"), s, out] => run(s.parse().unwrap(), out.into(), true, mode),
        [mode, s, out, "--off"] => run(s.parse().unwrap(), out.into(), false, mode),
        ["overhead", s, out] => overhead(s.parse().unwrap(), out.into()),
        ["exits", n] => exits(n.parse().unwrap()),
        ["unload", n] => unload(n.parse().unwrap()),
        ["dying", kind, us] => dying(kind, us.parse().unwrap()),
        _ => println!("dummy_game run|hard|small|calm SECONDS OUT.csp | overhead SECONDS OUT.csp | exits COUNT | unload COUNT"),
    }
}
