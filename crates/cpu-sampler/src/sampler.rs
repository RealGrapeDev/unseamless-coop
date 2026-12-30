//! The sampler's thread: pacing, budgets, the short moment a thread is held, and the file.

use std::fmt::Write as _;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentThread, GetCurrentThreadId, INFINITE, SetThreadDescription,
    SetThreadPriority, SetWaitableTimer, THREAD_PRIORITY_TIME_CRITICAL, TIMER_ALL_ACCESS, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::w;

use crate::file::{self, FRAME_COVERED, FRAME_SLOW, Kind, Out, Sample, flag, quote};
use crate::modules::{self, Modules};
use crate::os::{self, Registers, Thread};
use crate::stacks::{End, Stacks};
use crate::unwind::Window;
use crate::{Config, FRAME, MAIN, PAUSED, PHASE, STARTS, STATS, Stats, lock};

/// Module number of a wait that was recorded without a stack.
const WAIT_ONLY: u8 = 254;
/// What a held thread may lose outside the measured span, on the safe side: on this PC the span alone already counts a
/// little more than the thread really loses (`dummy_game overhead`).
const HIDDEN_US: f64 = 2.0;
/// About what a hold costs without the stack copy.
const HELD_US: f64 = 15.0;
/// A hold longer than this makes the sampler leave the thread alone for a while.
const LONG_HOLD_US: f64 = 100.0;
/// Threads tested in one turn; one of those found running is held.
const TESTS: usize = 6;
/// The part of the frame budget meant for the threads beside the main thread.
const OTHERS: f64 = 0.2;
/// When no thread has a wanted name, the busiest threads started by the exe are taken instead, up to this many.
const UNNAMED: usize = 24;
const MAX_SAMPLED: usize = 48;
const MAX_THREADS: usize = 600;

struct Target {
    thread: Thread,
    id: u32,
    name: String,
    /// Its start address lies in the exe.
    of_exe: bool,
    cycles: u64,
    /// Index in samples; None: only its CPU time is counted.
    slot: Option<u8>,
    /// The stack's upper end and the lowest address known to be usable (below it lies the guard page).
    stack: (u64, u64),
    chain: Vec<(u64, u32)>,
    /// Ticks to leave it alone, and how long the last such pause was.
    pause: u32,
    last_pause: u32,
}

/// What one hold brought back.
enum Held {
    Got {
        stack: usize,
        phase: u16,
        frame: u32,
    },
    /// Somebody else has the loader lock, or had suspended the thread.
    Blind,
    /// The thread is gone or does not let itself be read.
    Refused,
}

/// Holds one thread, copies its registers and a piece of its stack, and lets it go.
///
/// Between suspend and resume there are only system calls on memory that already exists: no allocation, no lock, no
/// loader, nothing that can panic. The loader lock is *held* throughout, but taken before (try only, so a thread that
/// owns it is never waited for) and given back after. It is there for the end of the process: `ExitProcess` kills all
/// other threads under that lock. Without it, it could kill this thread just after it had suspended the exiting
/// thread, which would then never wake up, and the game would hang on exit.
fn grab(target: &Target, regs: &mut Registers, stack: &mut [u8], cost: &mut f64) -> Held {
    let handle = target.thread.0;
    let (top, limit) = target.stack;
    let (mut taken, mut cookie) = (0u32, 0usize);
    let mut before = 0u32;
    let mut copied = 0usize;
    // SAFETY: the calls get valid pointers to our own memory. The resume follows on every path once the suspend worked.
    unsafe {
        if os::LdrLockLoaderLock(2, &mut taken, &mut cookie) < 0 || taken != 1 {
            return Held::Blind;
        }
        let t0 = os::now();
        let mut stopped = t0;
        let suspended = os::NtSuspendThread(handle, &mut before) >= 0;
        let mut read = false;
        let (mut phase, mut frame) = (0, 0);
        if suspended {
            // Suspending only asks. This call returns once the thread has really stopped.
            read = os::NtGetContextThread(handle, &mut regs.0) >= 0;
            stopped = os::now();
            phase = PHASE.load(Ordering::Relaxed);
            frame = FRAME.load(Ordering::Relaxed);
            let rsp = regs.0.Rsp;
            // Never below the known limit: touching another thread's guard page would break its stack's growth.
            if read && before == 0 && rsp >= limit && rsp < top {
                let n = ((top - rsp) as usize).min(stack.len());
                let status = os::NtReadVirtualMemory(HANDLE(-1isize as *mut _), rsp as *const u8, stack.as_mut_ptr(), n, &mut copied);
                if status < 0 {
                    copied = 0;
                }
            }
            while os::NtResumeThread(handle, std::ptr::null_mut()) < 0 && !target.thread.ended() {}
        }
        let end = os::now();
        os::LdrUnlockLoaderLock(0, cookie);
        *cost = us(end - t0) + HIDDEN_US;
        // A thread inside a system call goes on with it and only stops on its way out, so most of a long wait for it
        // was the thread's own work and not a hold.
        if *cost > 2.0 * HELD_US && read && in_system_call(regs.0.Rip) {
            *cost = (us(end - stopped) + HELD_US).min(*cost);
        }
        match (suspended && read, before) {
            (true, 0) => Held::Got { stack: copied, phase: phase as u16, frame },
            (true, _) => Held::Blind,
            _ => Held::Refused,
        }
    }
}

/// Totals of one second.
#[derive(Default)]
struct Second {
    main: u32,
    main_waiting: u32,
    main_ticks: u32,
    other: u32,
    other_tests: u32,
    blind: u32,
    cut: u32,
    lost: u32,
    holds: u32,
    held: f64,
    worst: f64,
    long: u32,
    frames: u32,
    covered: u32,
}

struct Sampler {
    config: Config,
    out: Out,
    modules: Modules,
    stacks: Stacks,
    targets: Vec<Target>,
    slots: usize,
    scans: u32,
    /// Since when the threads' processor time is counted for the next census.
    counted_from: i64,
    /// Index of the main thread, and the sampled others in turn.
    main: Option<usize>,
    others: Vec<usize>,
    /// How likely a tick also looks at the others, and the time they may still be held (grows back with time).
    other_chance: f64,
    tokens: f64,
    regs: Registers,
    stack: Vec<u8>,
    samples: Vec<(i64, Sample)>,
    frames: Vec<(i64, i64, u32)>,
    /// The frame last seen, its start and the usual frame length.
    frame: u32,
    frame_start: i64,
    usual: f64,
    /// Time threads were held in the current frame.
    spent: f64,
    /// Usual cost of one hold.
    cost: f64,
    /// Mean time between ticks, us.
    period: f64,
    active_since: Option<i64>,
    last_tick: i64,
    second: Second,
    total: Stats,
    sites: Vec<(u64, u8)>,
    random: u64,
    began: i64,
}

/// Whether the address is where a system call returns to (right behind a `syscall` instruction).
fn in_system_call(rip: u64) -> bool {
    let mut b = [0; 2];
    os::read(rip.wrapping_sub(2), &mut b) && b == [0x0f, 0x05]
}

fn us(ticks: i64) -> f64 {
    ticks as f64 * 1e6 / os::frequency() as f64
}

fn tenths(ticks: i64) -> u32 {
    (i128::from(ticks) * 10_000_000 / i128::from(os::frequency())).clamp(0, u32::MAX.into()) as u32
}

fn blank(t: &Target, stands_for: f64) -> Sample {
    Sample {
        offset: 0,
        node: 0,
        flags: 0,
        time: 0,
        frame: FRAME.load(Ordering::Relaxed),
        phase: PHASE.load(Ordering::Relaxed) as u16,
        weight: weight(stands_for),
        thread: t.slot.unwrap_or(0),
        module: WAIT_ONLY,
    }
}

fn weight(us: f64) -> u16 {
    (us / 4.0).round().clamp(1.0, 65535.0) as u16
}

/// How likely a tick may hold a thread, by how much of the frame's budget is gone: always in the first half, then less
/// and less, so a long frame is still covered to its end. A sample taken with a chance of 1/4 counts four times.
fn chance(spent: f64, cost: f64, budget: f64) -> f64 {
    ((budget - spent - cost) / (budget * 0.5)).clamp(0.0, 1.0)
}

/// Whether the 10 s window `n` is sampled when the file is filled to `share`.
fn window_open(share: f64, n: u64) -> bool {
    let halvings = (-(1.0 - share.clamp(0.0, 0.999)).log2()).floor() as u32;
    n.is_multiple_of(1 << halvings)
}

fn is_slow(length_us: f64, usual_us: f64, fixed_us: u32) -> bool {
    if fixed_us > 0 { length_us > f64::from(fixed_us) } else { length_us > (usual_us * 1.3).max(usual_us + 2000.0) }
}

pub fn run(config: Config, out: Out, stop: HANDLE) -> String {
    // SAFETY: settings of our own thread, and our own timer.
    let timer = unsafe {
        // Highest priority: a sampler that is itself pushed off its core would keep the held thread waiting.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let _ = SetThreadDescription(GetCurrentThread(), w!("cpu-sampler"));
        match CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) {
            Ok(t) => Thread(t),
            Err(_) => return "no high resolution timer".into(),
        }
    };
    let now = os::now();
    let period = 1e6 / f64::from(config.main_hz.clamp(10, 10_000));
    let mut s = Sampler {
        modules: Modules::default(),
        stacks: Stacks::new(18),
        targets: Vec::with_capacity(MAX_THREADS),
        slots: 0,
        scans: 0,
        counted_from: now,
        main: None,
        others: Vec::with_capacity(MAX_SAMPLED),
        other_chance: 0.2,
        tokens: 0.0,
        regs: Registers::new(),
        stack: vec![0; config.stack_bytes.clamp(4 << 10, 64 << 10) & !7],
        samples: Vec::with_capacity(4096),
        frames: Vec::with_capacity(1024),
        frame: 0,
        frame_start: 0,
        usual: 0.0,
        spent: 0.0,
        cost: 25.0,
        period,
        active_since: None,
        last_tick: now,
        second: Second::default(),
        total: Stats::default(),
        sites: Vec::with_capacity(512),
        random: now as u64 | 1,
        began: now,
        config,
        out,
    };
    s.header();
    let why = s.work(stop, timer.0);
    s.flush(true);
    let rest = std::mem::take(&mut s.second);
    s.add_up(&rest);
    let t = &s.total;
    let text = format!(
        "{{\"k\":\"end\",\"why\":{},\"seconds\":{:.1},\"holds\":{},\"held_us\":{:.0},\"worst_us\":{:.1}}}",
        quote(&why),
        us(os::now() - s.began) / 1e6,
        t.holds,
        t.held_us,
        t.worst_hold_us
    );
    s.out.json(os::now(), &text, true);
    s.total.file_bytes = s.out.written;
    s.total.seconds = us(os::now() - s.began) / 1e6;
    *lock(&STATS) = Some(s.total.clone());
    why
}

impl Sampler {
    fn header(&mut self) {
        // SAFETY: a query for the exe's own base.
        let exe = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None) }.map_or(0, |m| m.0 as u64);
        let c = &self.config;
        let phases: Vec<String> = c.phase_names.iter().map(|(n, s)| format!("[{n},{}]", quote(s))).collect();
        let text = format!(
            "{{\"k\":\"header\",\"exe\":{},\"exe_id\":\"{:016x}\",\"qpc_hz\":{},\"frame_budget_us\":{},\"cpu_budget_permille\":{},\
             \"main_hz\":{},\"other_hz\":{},\"stack_bytes\":{},\"slow_frame_us\":{},\"frame_gate_ms\":{},\"phases\":[{}]}}",
            quote(&os::image_at(exe).map(|i| i.1).unwrap_or_default()),
            modules::identity(exe).unwrap_or(0),
            os::frequency(),
            c.frame_budget_us,
            c.cpu_budget_permille,
            c.main_hz,
            c.other_hz,
            self.stack.len(),
            c.slow_frame_us,
            c.frame_gate_ms,
            phases.join(",")
        );
        self.out.json(self.began, &text, false);
        // The exe is module 0 and ntdll module 1, whatever is sampled first.
        self.learn(exe);
        // SAFETY: as above.
        if let Ok(m) = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("ntdll.dll")) } {
            self.learn(m.0 as u64);
        }
    }

    fn learn(&mut self, at: u64) {
        if let Some(m) = self.modules.discover(at) {
            let text = format!(
                "{{\"k\":\"module\",\"n\":{},\"name\":{},\"base\":\"{:x}\",\"size\":{},\"stamp\":{}}}",
                m.index,
                quote(&m.name),
                m.base,
                m.end - m.base,
                m.stamp
            );
            self.out.json(os::now(), &text, false);
        }
    }

    fn next_random(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 11) as f64 / (1u64 << 53) as f64
    }

    fn say(&self, text: &str) {
        if let Some(f) = self.config.on_event {
            f(text);
        }
    }

    fn work(&mut self, stop: HANDLE, timer: HANDLE) -> String {
        let wait = |us: f64| -> bool {
            let due = -((us * 10.0) as i64).max(1);
            // SAFETY: our own timer and the stop event.
            unsafe {
                if SetWaitableTimer(timer, &due, 0, None, None, false).is_err() {
                    return WaitForSingleObject(stop, 1 + (us / 1000.0) as u32) == WAIT_OBJECT_0;
                }
                WaitForMultipleObjects(&[stop, timer], false, INFINITE) == WAIT_OBJECT_0
            }
        };
        // SAFETY: a pseudo handle.
        let me = unsafe { GetCurrentThread() };
        let (mut last_second, mut last_scan, mut last_flush) = (os::now(), 0, os::now());
        let mut own = os::cycles(me);
        // SAFETY: always available on x86-64.
        let mut tsc = unsafe { std::arch::x86_64::_rdtsc() };
        let (mut over_cpu, mut over_frame, mut long_holds) = (0, 0, 0);
        loop {
            // A tick anywhere between half and one and a half periods, so it cannot fall into step with the frame.
            // The timer fires on the next 0.5 ms mark, hence the 250 us.
            let sleep = self.period * (0.5 + self.next_random()) - 250.0;
            if wait(if self.active_since.is_some() { sleep.max(50.0) } else { 20_000.0 }) {
                return "stopped".into();
            }
            let now = os::now();
            self.follow_frames(now);

            if us(now - last_second) >= 1e6 {
                let seconds = us(now - last_second) / 1e6;
                last_second = now;
                // SAFETY: as above.
                let (c, t) = (os::cycles(me), unsafe { std::arch::x86_64::_rdtsc() });
                let cpu = (c - own) as f64 * 1000.0 / (t - tsc).max(1) as f64;
                let hz = (t - tsc) as f64 / seconds;
                (own, tsc) = (c, t);
                let s = &self.second;
                // The first second also reads the function tables, and a second with a thread scan costs more.
                over_cpu = if cpu > f64::from(self.config.cpu_budget_permille) { over_cpu + 1 } else { 0 };
                let per_frame = s.held / f64::from(s.covered.max(1));
                over_frame = if s.covered > 3 && per_frame > f64::from(self.config.frame_budget_us) { over_frame + 1 } else { 0 };
                long_holds = if s.long > 10 && s.long * 10 > s.holds { long_holds + 1 } else { 0 };
                self.finish_second(cpu, hz, seconds);
                if over_cpu >= 5 {
                    return format!("over its processor budget ({cpu:.1} of {} permille)", self.config.cpu_budget_permille);
                }
                if over_frame >= 3 {
                    return format!("over its frame budget ({per_frame:.0} us a frame)");
                }
                if long_holds >= 5 {
                    return "holding threads takes too long".into();
                }
                if self.out.failed {
                    return "the file cannot be written".into();
                }
            }

            let fresh = FRAME.load(Ordering::Relaxed) != 0 && us(now - self.frame_start) < f64::from(self.config.frame_gate_ms) * 1e3;
            let gate = (self.config.frame_gate_ms == 0 || fresh) && !PAUSED.load(Ordering::Relaxed);
            let share = self.out.written as f64 / (self.out.limit - file::RESERVE) as f64;
            let open = gate && MAIN.load(Ordering::Relaxed) != 0 && window_open(share, (us(now - self.began) / 1e7) as u64);
            if open && self.active_since.is_none() {
                self.count_from(now);
            }
            if open && (last_scan == 0 || us(now - last_scan) > 5e6) {
                last_scan = now;
                self.scan();
                if self.main.is_none() {
                    return "the main thread is gone".into();
                }
            }
            if !open {
                if self.active_since.take().is_some() {
                    // The processor time up to here belongs to what was sampled.
                    if self.main.is_some() {
                        last_scan = now;
                        self.scan();
                    }
                    if !self.flush(false) {
                        return "the file is full".into();
                    }
                }
                continue;
            }
            let now = os::now();
            if self.active_since.is_none() {
                self.active_since = Some(now);
                self.last_tick = now;
                continue;
            }
            self.tick(now);
            if self.samples.len() > 3500 || self.frames.len() > 1000 || us(now - last_flush) > 2e6 {
                last_flush = now;
                if !self.flush(false) {
                    return "the file is full".into();
                }
            }
        }
    }

    /// Sampling goes on after a break: the threads' processor time in the break is left out of the census.
    fn count_from(&mut self, now: i64) {
        for t in &mut self.targets {
            t.cycles = os::cycles(t.thread.0);
        }
        self.counted_from = now;
    }

    /// Takes over the frames the main thread has started since the last tick.
    fn follow_frames(&mut self, now: i64) {
        let current = FRAME.load(Ordering::Acquire);
        if current == self.frame {
            // Without frames the budget counts per 60th of a second.
            if self.config.frame_gate_ms == 0 && current == 0 && us(now - self.frame_start) > 16_667.0 {
                self.frame_start = now;
                self.spent = 0.0;
                self.second.covered += 1;
                self.usual = 16_667.0;
            }
            return;
        }
        if current.wrapping_sub(self.frame) > 200 {
            self.frame = current.wrapping_sub(1);
            self.frame_start = STARTS[self.frame as usize & 255].load(Ordering::Relaxed);
        }
        while self.frame != current {
            let next = self.frame.wrapping_add(1);
            let start = STARTS[next as usize & 255].load(Ordering::Relaxed);
            if self.frame != 0 {
                let length = us(start - self.frame_start);
                let slow = is_slow(length, self.usual, self.config.slow_frame_us) && self.usual > 0.0;
                let covered = self.active_since.is_some_and(|a| a <= self.frame_start);
                // A slowly moving median.
                self.usual = if self.usual == 0.0 { length } else { self.usual * if length > self.usual { 1.01 } else { 0.99 } };
                if slow {
                    for (_, s) in self.samples.iter_mut().rev().take_while(|(_, s)| s.frame >= self.frame) {
                        s.flags |= if s.frame == self.frame { flag::SLOW } else { 0 };
                    }
                }
                self.second.frames += 1;
                self.second.covered += u32::from(covered);
                self.total.frames += 1;
                if covered && self.frames.len() < self.frames.capacity() {
                    let n = self.frame & (FRAME_COVERED - 1) | FRAME_COVERED | if slow { FRAME_SLOW } else { 0 };
                    self.frames.push((self.frame_start, start - self.frame_start, n));
                }
            }
            (self.frame, self.frame_start) = (next, start);
        }
        self.spent = 0.0;
    }

    fn tick(&mut self, now: i64) {
        let gap = us(now - self.last_tick);
        self.last_tick = now;
        let budget = f64::from(self.config.frame_budget_us);
        if let Some(m) = self.main {
            let p = chance(self.spent, self.cost, budget);
            self.visit_main(m, now, gap, p);
        }
        self.tokens = (self.tokens + gap * budget * OTHERS / self.usual.max(1000.0)).min(self.cost * 6.0);
        if !self.others.is_empty() && self.next_random() < self.other_chance {
            self.visit_others(now, gap);
        }
    }

    fn visit_main(&mut self, i: usize, now: i64, gap: f64, p: f64) {
        let t = &mut self.targets[i];
        if t.pause > 0 {
            t.pause -= 1;
            return;
        }
        let blank = blank(t, gap);
        self.second.main_ticks += 1;
        if let Some(w) = os::waiting(t.thread.0) {
            self.second.main_waiting += 1;
            self.push(now, Sample { offset: w.argument as u32, node: u32::from(w.syscall), flags: flag::WAIT, ..blank });
            if p >= 1.0 && self.new_site(w, blank.phase) {
                self.hold(i, now, blank, Some(w));
            }
        } else if p <= 0.0 {
            // The frame's budget is gone. The time still counts for its phase.
            self.push(now, Sample { flags: flag::BLIND, ..blank });
        } else if p >= 1.0 || self.next_random() < p {
            self.hold(i, now, Sample { weight: weight(gap / p), ..blank }, None);
            self.second.main += 1;
        }
    }

    /// Tests a few of the other threads, picked at random, and holds one of those that run. Its weight makes up for
    /// the ones not tested and not held, which keeps the estimate free of bias. Waiting threads leave no sample: the
    /// offline tool sees their waiting as the time without samples.
    fn visit_others(&mut self, now: i64, gap: f64) {
        let all = self.others.len();
        let tests = TESTS.min(all);
        let (mut running, mut found) = ([0; TESTS], 0);
        for k in 0..tests {
            let j = k + (self.next_random() * (all - k) as f64) as usize;
            self.others.swap(k, j);
            let t = &mut self.targets[self.others[k]];
            if t.pause > 0 {
                t.pause -= 1;
            } else if os::waiting(t.thread.0).is_none() {
                running[found] = self.others[k];
                found += 1;
            }
        }
        self.second.other_tests += tests as u32;
        if found == 0 {
            return;
        }
        let p = chance(self.spent, self.cost, f64::from(self.config.frame_budget_us)).min((self.tokens / self.cost - 1.0) / 2.0);
        if p <= 0.0 || self.next_random() >= p {
            return;
        }
        let i = running[(self.next_random() * found as f64) as usize];
        let stands_for = gap / (p * self.other_chance) * found as f64 * all as f64 / tests as f64;
        let blank = blank(&self.targets[i], stands_for);
        self.hold(i, now, blank, None);
        self.second.other += 1;
    }

    /// Holds one thread and records where it is. `learn`: the thread waits, and only the place is wanted.
    fn hold(&mut self, i: usize, now: i64, blank: Sample, learn: Option<os::Wait>) {
        let mut cost = 0.0;
        let held = grab(&self.targets[i], &mut self.regs, &mut self.stack, &mut cost);
        if cost > 0.0 {
            self.spent += cost;
            if Some(i) != self.main {
                self.tokens -= cost;
            }
            self.cost += (cost.min(100.0) - self.cost) * 0.02;
            self.second.holds += 1;
            self.second.held += cost;
            self.second.worst = self.second.worst.max(cost);
            let t = &mut self.targets[i];
            if cost > LONG_HOLD_US {
                self.second.long += 1;
                t.last_pause = (t.last_pause * 2).clamp(8, 1024);
                t.pause = t.last_pause;
            } else {
                t.last_pause -= t.last_pause.min(1);
            }
        }
        match held {
            Held::Refused => {
                self.targets[i].pause = 1000;
            }
            Held::Blind => {
                self.second.blind += 1;
                if learn.is_none() {
                    self.push(now, Sample { flags: flag::BLIND, ..blank });
                }
            }
            Held::Got { stack, phase, frame } => {
                let r = &self.regs.0;
                let window = (stack > 0).then(|| Window { low: r.Rsp, bytes: &self.stack[..stack] });
                let t = &mut self.targets[i];
                let (top, node, end) = self.stacks.walk(&self.modules, window, [r.Rip, r.Rsp, r.Rbp], &mut t.chain);
                if stack == 0 {
                    t.stack = bounds(&t.thread);
                }
                let place = Sample { offset: top as u32, module: (top >> 32) as u8, node, phase, frame, ..blank };
                match learn {
                    None => {
                        let flags = match end {
                            End::Whole => 0,
                            End::Cut => flag::CUT,
                            End::Lost => flag::LOST,
                        };
                        self.second.cut += u32::from(end == End::Cut);
                        self.second.lost += u32::from(end == End::Lost);
                        self.push(now, Sample { flags, ..place });
                    }
                    Some(w) => {
                        let text = format!(
                            "{{\"k\":\"wait\",\"syscall\":{},\"arg\":{},\"phase\":{},\"module\":{},\"offset\":{},\"node\":{}}}",
                            w.syscall, w.argument as u32, blank.phase, place.module, place.offset, node
                        );
                        self.out.json(now, &text, false);
                    }
                }
            }
        }
        while let Some(at) = self.stacks.unknown.pop() {
            self.learn(at);
        }
    }

    /// Whether this waiting place's call chain should be looked up (the first few times it is seen).
    fn new_site(&mut self, w: os::Wait, phase: u16) -> bool {
        let key = u64::from(w.syscall) << 48 | u64::from(phase) << 32 | w.argument & 0xffff_ffff;
        if let Some(s) = self.sites.iter_mut().find(|s| s.0 == key) {
            s.1 = s.1.saturating_add(1);
            return s.1 <= self.config.wait_stacks;
        }
        if self.sites.len() == self.sites.capacity() || self.config.wait_stacks == 0 {
            return false;
        }
        self.sites.push((key, 1));
        true
    }

    fn push(&mut self, now: i64, s: Sample) {
        if self.samples.len() < self.samples.capacity() {
            self.samples.push((now, s));
        }
    }

    /// Brings the thread list up to date and writes every thread's CPU time since the last scan.
    fn scan(&mut self) {
        let main = MAIN.load(Ordering::Relaxed);
        // SAFETY: a plain query.
        let me = unsafe { GetCurrentThreadId() };
        self.targets.retain(|t| !t.thread.ended());
        for thread in os::own_threads(MAX_THREADS) {
            let id = thread.id();
            if id == me || self.targets.len() >= MAX_THREADS || self.targets.iter().any(|t| t.id == id) {
                continue;
            }
            let start = os::start_address(thread.0);
            self.learn(start);
            let place = self.modules.find(start).map(|m| (m.index, start - m.base));
            let cycles = os::cycles(thread.0);
            self.targets.push(Target {
                id,
                name: String::new(),
                of_exe: place.is_some_and(|p| p.0 == 0),
                cycles,
                slot: None,
                stack: (0, 0),
                chain: vec![],
                pause: 0,
                last_pause: 0,
                thread,
            });
            let (m, o) = place.unwrap_or((modules::NO_MODULE, 0));
            let text = format!("{{\"k\":\"start\",\"id\":{id},\"module\":{m},\"offset\":{o}}}");
            self.out.json(os::now(), &text, false);
        }
        let now = os::now();
        let mut census = format!("{{\"k\":\"census\",\"us\":{:.0},\"c\":[", us(now - self.counted_from));
        self.counted_from = now;
        self.scans += 1;
        let nobody = self.scans > 2 && self.others.is_empty();
        let main_cycles = self.targets.iter().find(|t| t.id == main).map_or(0, |t| os::cycles(t.thread.0) - t.cycles);
        for i in 0..self.targets.len() {
            let t = &mut self.targets[i];
            // Threads are often named only after they have started.
            let name = if t.name.is_empty() { os::thread_name(t.thread.0) } else { String::new() };
            let renamed = !name.is_empty();
            if renamed {
                t.name = name;
            }
            let wanted = t.id == main || self.config.workers.iter().any(|w| t.name.starts_with(w.as_str()));
            let c = os::cycles(t.thread.0);
            let busy = nobody && t.of_exe && c - t.cycles > main_cycles / 50 && self.slots <= UNNAMED;
            let added = t.slot.is_none() && (wanted || busy) && self.slots < MAX_SAMPLED;
            if added {
                t.slot = Some(self.slots as u8);
                self.slots += 1;
                t.stack = bounds(&t.thread);
                t.chain.reserve(crate::stacks::DEPTH);
            }
            if c > t.cycles {
                let _ = write!(census, "{}[{},{}]", if census.ends_with('[') { "" } else { "," }, t.id, (c - t.cycles) / 1000);
            }
            t.cycles = c;
            if renamed || added {
                let slot = t.slot.map_or(-1, i32::from);
                let text =
                    format!("{{\"k\":\"thread\",\"id\":{},\"slot\":{slot},\"main\":{},\"name\":{}}}", t.id, t.id == main, quote(&t.name));
                self.out.json(os::now(), &text, false);
            }
        }
        census.push_str("]}");
        self.out.json(os::now(), &census, false);
        self.main = self.targets.iter().position(|t| t.id == main);
        self.others.clear();
        self.others.extend((0..self.targets.len()).filter(|&i| self.targets[i].slot.is_some() && Some(i) != self.main));
        if self.modules.refresh() {
            self.stacks.forget_code();
        }
    }

    fn add_up(&mut self, s: &Second) {
        let t = &mut self.total;
        t.main_samples += u64::from(s.main);
        t.main_waiting += u64::from(s.main_waiting);
        t.other_samples += u64::from(s.other);
        t.holds += u64::from(s.holds);
        t.held_us += s.held;
        t.worst_hold_us = t.worst_hold_us.max(s.worst);
        t.covered_frames += u64::from(s.covered);
        t.held_us_per_frame = t.held_us / t.covered_frames.max(1) as f64;
    }

    fn finish_second(&mut self, cpu: f64, tsc_hz: f64, seconds: f64) {
        let s = std::mem::take(&mut self.second);
        self.add_up(&s);
        let t = &mut self.total;
        t.seconds += seconds;
        t.cpu_permille = cpu;
        t.file_bytes = self.out.written;
        *lock(&STATS) = Some(t.clone());
        if s.main_ticks == 0 {
            return;
        }
        let text = format!(
            "{{\"k\":\"stats\",\"main\":{},\"waiting\":{},\"other\":{},\"tests\":{},\"blind\":{},\"cut\":{},\"lost\":{},\"holds\":{},\
             \"held_us\":{:.0},\"worst_us\":{:.1},\"frames\":{},\"covered\":{},\"cpu\":{cpu:.2},\"period_us\":{:.0},\"nodes\":{},\"tsc_mhz\":{:.1}}}",
            s.main,
            s.main_waiting,
            s.other,
            s.other_tests,
            s.blind,
            s.cut,
            s.lost,
            s.holds,
            s.held,
            s.worst,
            s.frames,
            s.covered,
            self.period,
            self.stacks.len(),
            tsc_hz / 1e6
        );
        self.out.json(os::now(), &text, false);
        if s.long >= 10 {
            self.say(&format!("cpu sampler: {} holds over {LONG_HOLD_US} us in a second, worst {:.0} us", s.long, s.worst));
        }

        // Pace: about as many holds as three quarters of the frame budget have room for in a usual frame, and no more
        // than the processor budget allows. Waiting threads are free.
        let mut factor = 1.0f64;
        if s.covered > 0 {
            let running = f64::from(s.main_ticks - s.main_waiting) / f64::from(s.covered);
            let room = f64::from(self.config.frame_budget_us) * (1.0 - OTHERS) * 0.7 / self.cost;
            factor = running / room.max(0.5);
        }
        factor = factor.max(cpu / (f64::from(self.config.cpu_budget_permille) * 0.85));
        let wanted = f64::from(self.config.frame_budget_us) * OTHERS * 0.7 / self.cost * f64::from(s.covered.max(1));
        let most = (f64::from(self.config.other_hz) * self.period / 1e6).min(1.0);
        self.other_chance = (self.other_chance * (wanted / f64::from(s.other.max(1))).clamp(0.6, 1.5)).clamp(0.01, most.max(0.01));
        let fastest = 1e6 / f64::from(self.config.main_hz.clamp(10, 10_000));
        self.period = (self.period * factor.clamp(0.8, 1.5)).clamp(fastest, 20_000.0);
    }

    /// Writes what is collected. Samples of the running frame stay back until its length is known (unless `all`).
    fn flush(&mut self, all: bool) -> bool {
        let mut ok = true;
        let nodes = self.stacks.new_nodes();
        if !nodes.is_empty() {
            let mut b = vec![0u8; 32];
            for (parent, place) in nodes {
                b.extend_from_slice(&parent.to_le_bytes());
                b.extend_from_slice(&(*place as u32).to_le_bytes());
                b.extend_from_slice(&((place >> 32) as u32).to_le_bytes());
            }
            let n = nodes.len();
            ok &= self.out.block(Kind::Nodes, n as u32, 0, self.stacks.written as u32, &mut b, false);
            self.stacks.written += n;
        }
        let full = self.samples.len() > 3500;
        let n = if all || full { self.samples.len() } else { self.samples.partition_point(|(_, s)| s.frame < self.frame) };
        if n > 0 {
            let (time, frame) = (self.samples[0].0, self.samples.iter().take(n).map(|s| s.1.frame).min().unwrap_or(0));
            let mut b = vec![0u8; 32];
            for (t, s) in self.samples.drain(..n) {
                b.extend_from_slice(&Sample { time: tenths(t - time), ..s }.bytes(frame));
            }
            ok &= self.out.block(Kind::Samples, n as u32, time, frame, &mut b, false);
        }
        if !self.frames.is_empty() {
            let time = self.frames[0].0;
            let mut b = vec![0u8; 32];
            for (start, length, n) in &self.frames {
                b.extend_from_slice(&tenths(start - time).to_le_bytes());
                b.extend_from_slice(&tenths(*length).to_le_bytes());
                b.extend_from_slice(&n.to_le_bytes());
            }
            ok &= self.out.block(Kind::Frames, self.frames.len() as u32, time, 0, &mut b, false);
            self.frames.clear();
        }
        ok
    }
}

/// The stack's upper end and its lowest usable address now, from the thread's TEB. The stack only grows downwards, so
/// an old lower address stays safe.
fn bounds(t: &Thread) -> (u64, u64) {
    let read = || {
        let teb = os::teb(t.0)?;
        Some((os::read_u64(teb + 8)?, os::read_u64(teb + 16)?))
    };
    read().unwrap_or((0, u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chance_falls_with_the_spent_budget_and_never_breaks_it() {
        assert_eq!(chance(0.0, 25.0, 200.0), 1.0);
        assert_eq!(chance(75.0, 25.0, 200.0), 1.0);
        assert!((chance(125.0, 25.0, 200.0) - 0.5).abs() < 1e-9);
        assert_eq!(chance(175.0, 25.0, 200.0), 0.0);
    }

    #[test]
    fn a_filling_file_halves_the_windows() {
        let open = |share| (0..64).filter(|&n| window_open(share, n)).count();
        assert_eq!([open(0.0), open(0.49), open(0.51), open(0.76), open(0.9), open(1.0)], [64, 64, 32, 16, 8, 1]);
    }

    #[test]
    fn slow_frames() {
        assert!(!is_slow(18_000.0, 16_667.0, 0) && is_slow(22_000.0, 16_667.0, 0));
        assert!(!is_slow(3_900.0, 2_000.0, 0) && is_slow(4_100.0, 2_000.0, 0));
        assert!(is_slow(20_001.0, 90_000.0, 20_000));
    }

    #[test]
    fn a_thread_waiting_and_a_thread_running_are_told_apart_and_held() {
        use std::sync::atomic::{AtomicU32, AtomicU64};
        static IDS: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
        static WORK: AtomicU64 = AtomicU64::new(1);
        for (k, slot) in IDS.iter().enumerate() {
            std::thread::spawn(move || {
                slot.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
                loop {
                    if k == 0 {
                        std::thread::sleep(std::time::Duration::from_secs(100));
                    } else {
                        WORK.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        let mut threads = os::own_threads(500);
        let mut take = |k: usize| {
            let id = IDS[k].load(Ordering::SeqCst);
            let thread = threads.swap_remove(threads.iter().position(|t| t.id() == id).unwrap());
            Target {
                id,
                name: String::new(),
                of_exe: false,
                cycles: 0,
                slot: None,
                stack: bounds(&thread),
                chain: vec![],
                pause: 0,
                last_pause: 0,
                thread,
            }
        };
        let (sleeper, worker) = (take(0), take(1));
        assert!(os::waiting(sleeper.thread.0).is_some() && os::waiting(worker.thread.0).is_none());
        let (mut regs, mut stack, mut cost) = (Registers::new(), vec![0; 8192], 0.0);
        let mut good = 0;
        for _ in 0..200 {
            if let Held::Got { stack: n, .. } = grab(&worker, &mut regs, &mut stack, &mut cost) {
                assert!(n > 0 && cost > HIDDEN_US);
                good += 1;
            }
        }
        assert!(good > 150, "{good}");
        // Suspended by somebody else: seen as such, and still suspended once afterwards, by them alone.
        let mut before = 0;
        assert!(unsafe { os::NtSuspendThread(worker.thread.0, &mut before) } >= 0);
        assert!((0..20).any(|_| matches!(grab(&worker, &mut regs, &mut stack, &mut cost), Held::Blind)));
        assert!(unsafe { os::NtResumeThread(worker.thread.0, &mut before) } >= 0 && before == 1);
        let w = WORK.load(Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(WORK.load(Ordering::Relaxed) > w);
    }
}
