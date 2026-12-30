//! A stand-in for the game, to prove the kit: threads, heaps, pointer-rich data, thread-local data, SIMD functions, a
//! task system laid out like the game's, several GB of ballast. It writes down what its functions really returned,
//! wrote and cost, so that the replay can be checked against it.

use std::cell::Cell;
use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::time::{Duration, Instant};

use offline_kit::calls::{Call, R8, RCX, RSP, Regs, encode};
use offline_kit::record::{Recorder, parse};
use offline_kit::signal::{GameSide, Outcome};
use offline_kit::{PREFERRED_BASE, qpc, qpc_frequency, tsc, win};
use windows::Win32::System::Threading::{
    CRITICAL_SECTION, EnterCriticalSection, GetCurrentThreadId, InitializeCriticalSection, LeaveCriticalSection,
};

// ---- the "game functions" ----

#[repr(C)]
struct Node {
    left: *mut Node,
    right: *mut Node,
    value: u64,
    weight: f32,
    visits: u32,
    name: [u8; 40],
}

/// Walks a tree of single heap blocks and changes every node.
#[inline(never)]
extern "C" fn tree_update(node: *mut Node, add: u64, scale: f32) -> u64 {
    // SAFETY: the tree is built below and owned by the main thread.
    unsafe {
        if node.is_null() {
            return 0;
        }
        let n = &mut *node;
        n.visits += 1;
        n.weight *= scale;
        n.value = n.value.rotate_left(7) ^ add;
        n.value.wrapping_add(tree_update(n.left, add + 1, scale)).wrapping_add(tree_update(n.right, add + 2, scale))
    }
}

/// Vertices through 3x4 matrices with SSE, like skinning code. `bones[i]` picks the matrix.
#[inline(never)]
extern "C" fn skin(out: *mut [f32; 4], vertices: *const [f32; 4], bones: *const u32, matrices: *const [[f32; 4]; 4], count: usize) {
    use std::arch::x86_64::*;
    // SAFETY: the arrays are as long as `count`; SSE is always there.
    unsafe {
        for i in 0..count {
            let m = &*matrices.add(*bones.add(i) as usize);
            let v = _mm_loadu_ps(vertices.add(i).cast());
            let r = |k: usize| _mm_loadu_ps(m[k].as_ptr());
            let mut s = _mm_mul_ps(r(0), _mm_shuffle_ps::<0x00>(v, v));
            s = _mm_add_ps(s, _mm_mul_ps(r(1), _mm_shuffle_ps::<0x55>(v, v)));
            s = _mm_add_ps(s, _mm_mul_ps(r(2), _mm_shuffle_ps::<0xaa>(v, v)));
            _mm_storeu_ps(out.add(i).cast(), _mm_add_ps(s, r(3)));
        }
    }
}

thread_local! {
    static COUNTERS: [Cell<u64>; 600] = const { [const { Cell::new(3) }; 600] };
}

/// Works on thread-local data, reached through the thread block and the exe's slot.
#[inline(never)]
extern "C" fn tls_count(i: usize, add: u64) -> u64 {
    COUNTERS.with(|c| {
        c[i].set(c[i].get() * 5 + add);
        c.iter().map(Cell::get).sum()
    })
}

#[repr(C)]
struct Locked {
    lock: CRITICAL_SECTION,
    total: u64,
    owner: u32,
}

/// Takes a Windows lock, as much of the game's code does.
#[inline(never)]
extern "C" fn locked_add(l: *mut Locked, add: u64) -> u64 {
    // SAFETY: the lock was initialised in `main`.
    unsafe {
        EnterCriticalSection(&mut (*l).lock);
        (*l).total += add;
        (*l).owner = GetCurrentThreadId();
        let t = (*l).total;
        LeaveCriticalSection(&mut (*l).lock);
        t
    }
}

/// Follows a chain of pointers spread over many pages: slow when the caches are cold.
#[inline(never)]
extern "C" fn chase(mut at: *const usize, steps: usize) -> usize {
    let mut sum = 0usize;
    for _ in 0..steps {
        // SAFETY: a closed ring built in `main`.
        unsafe {
            sum = sum.wrapping_add(at as usize);
            at = *at as *const usize;
        }
    }
    sum
}

/// Asks the operating system for something.
#[inline(never)]
extern "C" fn touches_the_system() -> u64 {
    std::fs::metadata("C:\\").map_or(1, |_| 2)
}

/// Waits for another thread, which does not exist in a replay.
#[inline(never)]
extern "C" fn waits_for_a_thread(flag: *const AtomicBool) -> u64 {
    // SAFETY: a static flag.
    while !unsafe { &*flag }.load(Acquire) {
        std::hint::spin_loop();
    }
    1
}

/// Its result depends on the clock.
#[inline(never)]
extern "C" fn reads_the_clock(out: *mut u64) -> u64 {
    // SAFETY: two words owned by the caller.
    unsafe {
        *out = tsc();
        *out.add(1) = 42;
    }
    7
}

/// Wakes other threads.
#[inline(never)]
extern "C" fn signals(event: isize) -> u64 {
    // SAFETY: an event made in `main`.
    unsafe { windows::Win32::System::Threading::SetEvent(windows::Win32::Foundation::HANDLE(event as *mut _)) }.map_or(0, |()| 1)
}

/// Runs code of another DLL, like a function that a mod has hooked.
#[inline(never)]
extern "C" fn through_a_dll(f: extern "C" fn(*mut Node, *const [f32; 4], u64), node: *mut Node) -> u64 {
    let row = [2f32, 0.0, 0.0, 3.0];
    f(node, &row, 5);
    // SAFETY: a node of ours.
    unsafe { (*node).value }
}

/// Fails on a null pointer.
#[inline(never)]
extern "C" fn reads_null(p: *const u64) -> u64 {
    // SAFETY: none; the point is the fault.
    unsafe { p.read_volatile() }
}

// Reads through a pointer under a structured exception handler; a bad pointer gives -1.
std::arch::global_asm!(
    ".globl guarded_read",
    ".seh_proc guarded_read",
    "guarded_read:",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    ".seh_endprologue",
    "2:",
    "mov rax, [rcx]",
    "nop",
    "3:",
    "jmp 5f",
    "4:",
    "mov rax, -1",
    "5:",
    "add rsp, 40",
    "ret",
    ".seh_handler __C_specific_handler, @except",
    ".seh_handlerdata",
    ".long 1",
    ".long (2b)@IMGREL",
    ".long (3b)@IMGREL",
    ".long 1",
    ".long (4b)@IMGREL",
    ".text",
    ".seh_endproc",
);
unsafe extern "C" {
    fn guarded_read(p: *const u64) -> u64;
}

// ---- a task system laid out like the game's (addresses in perf-research tasks.md) ----

#[repr(C)]
struct Task {
    vtable: *const [usize; 3],
    object: *mut Node,
    strength: u64,
    out: *mut [f32; 4],
    skin: *const Skin,
}
struct Skin {
    vertices: Vec<[f32; 4]>,
    bones: Vec<u32>,
    matrices: Vec<[[f32; 4]; 4]>,
}

#[repr(C)]
struct TaskData {
    vtable: usize,
    delta: f32,
    _pad: u32,
    group: u32,
    lane: u32,
}

/// A task's update: calls inner functions with arguments nobody outside can see, some of them on its own stack.
extern "C" fn task_update(task: *mut Task, data: *const TaskData) {
    // SAFETY: built in `main`.
    unsafe {
        let t = &*task;
        let local: [[f32; 4]; 4] = std::array::from_fn(|i| [(*data).delta * i as f32, 1.0, 2.0, t.strength as f32]);
        hot_inner(t.object, local.as_ptr(), t.strength);
        let s = &*t.skin;
        skin(t.out, s.vertices.as_ptr(), s.bones.as_ptr(), s.matrices.as_ptr(), 64);
        hot_inner((*t.object).left, local.as_ptr().add(1), t.strength + 1);
    }
}

#[inline(never)]
extern "C" fn hot_inner(node: *mut Node, row: *const [f32; 4], n: u64) {
    // SAFETY: as in `task_update`.
    unsafe {
        (*node).weight += (*row)[0] * (*row)[3];
        (*node).value ^= n;
    }
}
extern "C" fn unused_slot() {}

/// Writes generated vertices into graphics memory, as a renderer does.
#[inline(never)]
extern "C" fn fill_upload(out: *mut u32, count: usize, seed: u32) -> u32 {
    let mut v = seed;
    for i in 0..count {
        v = v.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        // SAFETY: inside the mapped buffer.
        unsafe { out.add(i).write_volatile(v) };
    }
    v
}

#[repr(C)]
struct Query {
    object: *mut Node,
    factor: f32,
    _pad: u32,
}
/// Called right after the snapshot with an argument block on the caller's stack and an object changed since.
#[inline(never)]
extern "C" fn recorded(q: *const Query, _b: u64, _c: u64, _d: u64, fifth: u64) -> u64 {
    // SAFETY: as in `main`.
    unsafe {
        let n = &mut *(*q).object;
        n.weight = n.weight * (*q).factor + 0.1;
        n.value = n.value.wrapping_mul(fifth);
        n.value ^ u64::from(n.weight.to_bits())
    }
}

static VTABLE: [fn_ptr; 3] = [fn_ptr(unused_slot as *const ()), fn_ptr(unused_slot as *const ()), fn_ptr(task_update as *const ())];
#[repr(transparent)]
#[allow(non_camel_case_types)]
struct fn_ptr(#[allow(dead_code)] *const ());
// SAFETY: code addresses.
unsafe impl Sync for fn_ptr {}

static TASK_MANAGER: AtomicU64 = AtomicU64::new(0);
static GROUP_TABLE: AtomicU64 = AtomicU64::new(0);
static ORDER: [[u32; 6]; 3] =
    [[0, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA], [0x4A, 0x5A, 0xAA, 0xAA, 0xAA, 0xAA], [0xA8, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA]];
static mut DELTA: f32 = 0.016;

fn leak(words: Vec<u64>) -> u64 {
    words.leak().as_ptr() as u64
}

/// Builds manager, queue map and group table with the game's offsets. `tasks`: (group, task).
fn build_task_system(tasks: &[(usize, *mut Task)]) {
    let step_id = |g: usize| 1000 + g as u64;
    let mut table = vec![0u64; 1 + 169];
    let mut nodes: Vec<(u64, u64)> = vec![];
    for g in [0usize, 0x4A, 0x5A, 0xA8] {
        let mut group = vec![0u64; 12];
        group[0x54 / 8] = step_id(g) << 32;
        table[1 + g] = leak(group);
        let list: Vec<u64> = tasks.iter().filter(|t| t.0 == g).flat_map(|t| [t.1 as u64, 0, 1]).collect();
        let n = list.len() as u64;
        let mut queue = vec![0u64; 0x1a];
        let at = leak(list);
        (queue[0x30 / 8], queue[0x38 / 8]) = (at, at + n * 8);
        nodes.push((step_id(g), leak(queue)));
    }
    // A red-black tree node: left, parent, right, colour and is-nil bytes at +0x18, key, value.
    let head = leak(vec![0, 0, 0, 0x0100, 0, 0]);
    let made: Vec<u64> = nodes.iter().map(|(k, v)| leak(vec![head, head, head, 0, *k, *v])).collect();
    // SAFETY: words we just leaked. The second key becomes the root.
    unsafe {
        let w = |at: u64, i: usize, v: u64| (at as *mut u64).add(i).write(v);
        w(made[1], 0, made[0]);
        w(made[1], 2, made[2]);
        w(made[2], 2, made[3]);
        w(head, 0, made[0]);
        w(head, 1, made[1]);
        w(head, 2, made[3]);
    }
    let queues = leak(vec![0, 0, 0, head]);
    let mut manager = vec![0u64; 16];
    manager[0x48 / 8] = queues;
    TASK_MANAGER.store(leak(manager), SeqCst);
    GROUP_TABLE.store(leak(table), SeqCst);
}

// ---- running it ----

struct Case {
    call: Call,
    /// Memory the function may change, and all memory it reads (for the cold timing).
    writes: Vec<(*mut u8, usize)>,
    reads: Vec<(*const u8, usize)>,
    run: Box<dyn Fn() -> u64>,
    /// Whether a replay is expected to give the same result.
    same: bool,
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn build_tree(depth: u32, r: &mut Random, all: &mut Vec<*mut Node>) -> *mut Node {
    if depth == 0 {
        return std::ptr::null_mut();
    }
    // Blocks of other sizes in between, so that the nodes are spread.
    std::mem::forget(vec![r.next() as u8; 64 + r.next() as usize % 900]);
    let left = build_tree(depth - 1, r, all);
    let right = build_tree(depth - 1, r, all);
    let n = Box::into_raw(Box::new(Node { left, right, value: r.next(), weight: 1.5, visits: 0, name: [7; 40] }));
    all.push(n);
    n
}

fn flush(at: *const u8, len: usize) {
    for i in (0..len).step_by(64) {
        // SAFETY: inside the block.
        unsafe { std::arch::x86_64::_mm_clflush(at.add(i)) };
    }
}

fn median(v: &mut [u64]) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Largest gap any busy thread saw, in time stamp ticks. Taken and reset by the reporter.
static GAP: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static NEVER: AtomicBool = AtomicBool::new(false);

fn main() {
    let (mut ballast_gb, mut seconds, mut churn_mb, mut snap_at, mut out, mut busy, mut gpu_mb) =
        (0f64, 5f64, 8usize, -1f64, None, 4, 0u32);
    // Of upload, readback and video memory.
    let mut gpu_kinds = String::from("urd");
    let mut dll = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let v = args.next().unwrap_or_default();
        match a.as_str() {
            "--ballast-gb" => ballast_gb = v.parse().unwrap(),
            "--seconds" => seconds = v.parse().unwrap(),
            "--churn-mb" => churn_mb = v.parse().unwrap(),
            "--snap-at" => snap_at = v.parse().unwrap(),
            "--truth" => out = Some(v),
            "--busy" => busy = v.parse().unwrap(),
            "--dll" => dll = Some(v),
            "--gpu-kinds" => gpu_kinds = v,
            "--gpu-mb" => gpu_mb = v.parse().unwrap(),
            _ => panic!("unknown {a}"),
        }
    }
    let ticks_per_us = {
        let (t, q) = (tsc(), qpc());
        std::thread::sleep(Duration::from_millis(100));
        (tsc() - t) as f64 / ((qpc() - q) as f64 * 1e6 / qpc_frequency() as f64)
    };

    let mut r = Random(0x9E37_79B9_7F4A_7C15);
    let mut nodes = vec![];
    let root = build_tree(12, &mut r, &mut nodes);
    let mut nodes2 = vec![];
    let task_tree = build_tree(5, &mut r, &mut nodes2);
    let n = 6000;
    let f = |r: &mut Random| (r.next() % 2000) as f32 / 1000.0 - 1.0;
    let data: &'static Skin = Box::leak(Box::new(Skin {
        vertices: (0..n).map(|_| [f(&mut r), f(&mut r), f(&mut r), 1.0]).collect(),
        bones: (0..n).map(|_| (r.next() % 200) as u32).collect(),
        matrices: (0..200).map(|_| std::array::from_fn(|_| std::array::from_fn(|_| f(&mut r)))).collect(),
    }));
    let skinned: &'static mut [[f32; 4]] = vec![[9f32; 4]; n].leak();
    let skinned = skinned.as_mut_ptr();
    let locked = Box::into_raw(Box::new(Locked { lock: CRITICAL_SECTION::default(), total: 5, owner: 0 }));
    // SAFETY: our own lock.
    unsafe { InitializeCriticalSection(&mut (*locked).lock) };
    // A ring over 16 MB, one pointer per 128 bytes in shuffled order.
    let slots = (16 << 20) / 128;
    let ring: &'static mut [usize] = vec![0usize; slots * 16].leak();
    let mut order: Vec<usize> = (0..slots).collect();
    for i in (1..slots).rev() {
        order.swap(i, r.next() as usize % (i + 1));
    }
    let ring_at = ring.as_ptr() as usize;
    for i in 0..slots {
        ring[order[i] * 16] = ring_at + order[(i + 1) % slots] * 128;
    }
    let ring = ring_at as *const usize;
    let clock: &'static mut [u64] = vec![0u64; 2].leak();
    let clock = clock.as_mut_ptr();
    // A lock that another thread takes and keeps.
    let held = Box::into_raw(Box::new(Locked { lock: CRITICAL_SECTION::default(), total: 0, owner: 0 }));
    let held_at = held as usize;
    // SAFETY: our own lock.
    unsafe { InitializeCriticalSection(&mut (*held).lock) };
    std::thread::spawn(move || {
        // SAFETY: as above.
        unsafe { EnterCriticalSection(&mut (*(held_at as *mut Locked)).lock) };
        loop {
            std::thread::park();
        }
    });
    let event = unsafe { windows::Win32::System::Threading::CreateEventW(None, true, false, None) }.unwrap().0 as isize;
    let hooked = Box::into_raw(Box::new(Node {
        left: std::ptr::null_mut(),
        right: std::ptr::null_mut(),
        value: 9,
        weight: 1.0,
        visits: 0,
        name: [2; 40],
    }));
    type Inner = extern "C" fn(*mut Node, *const [f32; 4], u64);
    let in_dll: Option<Inner> = dll.map(|d| {
        // SAFETY: our own test DLL and a function of that type in it.
        unsafe {
            let m = windows::Win32::System::LibraryLoader::LoadLibraryW(&windows::core::HSTRING::from(d)).unwrap();
            std::mem::transmute(windows::Win32::System::LibraryLoader::GetProcAddress(m, windows::core::s!("inner_same")).unwrap())
        }
    });
    let task = |i: u64| {
        Box::into_raw(Box::new(Task {
            vtable: VTABLE.as_ptr().cast(),
            object: nodes2[nodes2.len() - 1 - i as usize],
            strength: 10 + i,
            out: skinned,
            skin: data,
        }))
    };
    let (t0, t1) = (task(0), task(1));
    build_task_system(&[(0x4A, t0), (0x4A, t1), (0x5A, task(2))]);
    black_box(task_tree);

    let gpu = if gpu_mb > 0 { Some(gpu::hold(gpu_mb, &gpu_kinds)) } else { None };

    // Ballast that does not compress to nothing.
    let words = (ballast_gb * (1u64 << 30) as f64) as usize / 8;
    let mut ballast = vec![0u64; words.max(1 << 20)];
    let len = ballast.len();
    std::thread::scope(|s| {
        for (i, part) in ballast.chunks_mut(len.div_ceil(8)).enumerate() {
            s.spawn(move || {
                part.iter_mut().enumerate().for_each(|(k, w)| *w = (k as u64 ^ (i as u64) << 40).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            });
        }
    });
    let ballast: &'static mut [u64] = ballast.leak();
    let ballast_at = ballast.as_mut_ptr() as usize;

    // Busy threads: each keeps two counters on different pages one step apart, and watches the clock for gaps.
    let pairs: &'static [AtomicU64] = (0..busy * 1024).map(|_| AtomicU64::new(0)).collect::<Vec<_>>().leak();
    for t in 0..busy {
        std::thread::Builder::new()
            .name(format!("DummyWorker{t}"))
            .spawn(move || {
                let (a, b) = (&pairs[t * 1024], &pairs[t * 1024 + 512]);
                let mut last = tsc();
                while !STOP.load(Relaxed) {
                    a.fetch_add(1, SeqCst);
                    b.fetch_add(1, SeqCst);
                    let now = tsc();
                    GAP.fetch_max(now - last, Relaxed);
                    last = now;
                }
            })
            .unwrap();
    }

    let base = win::modules(windows::Win32::Foundation::HANDLE(-1isize as *mut _))
        .iter()
        .find(|m| m.name.to_lowercase().ends_with(".exe"))
        .map(|m| m.base)
        .unwrap();
    let signal = GameSide::new().unwrap();
    println!("ready pid={} base={base:#x}", std::process::id());

    // Frames: 4 ms apart, each writes `churn_mb` MB of ballast.
    let start = Instant::now();
    let (mut frame, mut snapped, mut works, mut second) = (0u64, false, vec![], 0);
    let recorder = Recorder::new(
        parse(&format!("recorded {:x} bytes=128", recorded as *const () as u64 - base + PREFERRED_BASE)).unwrap(),
        base,
        1 << 20,
        2000,
        ticks_per_us as u64,
    );
    let object = Box::into_raw(Box::new(Node {
        left: std::ptr::null_mut(),
        right: std::ptr::null_mut(),
        value: 3,
        weight: 0.5,
        visits: 0,
        name: [1; 40],
    }));
    let mut recorded_result = None;
    while start.elapsed().as_secs_f64() < seconds {
        frame += 1;
        let trigger = (!snapped && snap_at >= 0.0 && start.elapsed().as_secs_f64() >= snap_at).then_some(1);
        match signal.frame_boundary(frame, trigger) {
            Outcome::Nothing => {}
            o => {
                println!("{:6.2} s frame {frame}: {o:?}", start.elapsed().as_secs_f64());
                if matches!(o, Outcome::Taken { .. }) && recorded_result.is_none() {
                    // The hook's part, done by hand: the registers and stack a hook would see at the entry.
                    // SAFETY: our own object; the frame array stands for the caller's stack.
                    unsafe {
                        (*object).value = 0x1234_5678_9ABC;
                        let q = Query { object, factor: 0.7, _pad: 0 };
                        let stack = [0u64, 0, 0, 0, 0, 31, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                        let mut regs = Regs::default();
                        regs.int[RCX] = &raw const q as u64;
                        regs.int[R8] = object as u64;
                        regs.int[RSP] = stack.as_ptr() as u64;
                        recorder.arm(frame, 1);
                        let t = tsc();
                        recorder.on_call(0, &regs);
                        println!("recording one call took {:.1} us", (tsc() - t) as f64 / ticks_per_us);
                        let r = recorded(&q, 0, object as u64, 0, 31);
                        recorder.frame_boundary(frame + 1);
                        recorded_result = Some((r, (*object).value, (*object).weight.to_bits()));
                        assert!(recorder.done() && recorder.dropped() == 0);
                    }
                }
                snapped |= trigger.is_some() && o != Outcome::NoTaker;
            }
        }
        let t = tsc();
        for i in 0..churn_mb * 256 {
            let page = (frame as usize * churn_mb * 256 + i) * 7919 % (len / 512);
            // SAFETY: inside the ballast; only this thread writes it.
            unsafe { *(ballast_at as *mut u64).add(page * 512) = frame };
        }
        works.push(tsc() - t);
        std::thread::sleep(Duration::from_millis(4));
        if start.elapsed().as_secs() != second {
            second = start.elapsed().as_secs();
            works.sort_unstable();
            let us = |t: u64| t as f64 / ticks_per_us;
            println!(
                "{second:4} s: {} frames, frame work median {:.0} us, worst {:.0} us; longest gap in a busy thread {:.1} ms",
                works.len(),
                us(works[works.len() / 2]),
                us(*works.last().unwrap()),
                us(GAP.swap(0, SeqCst)) / 1e3
            );
            works.clear();
        }
    }
    STOP.store(true, SeqCst);
    std::thread::sleep(Duration::from_millis(50));
    let Some(out) = out else { return };

    // The truth: what the functions do to the very state the snapshot holds. Timed like the replay: one core, high
    // priority, the processor awake.
    // SAFETY: our own thread.
    unsafe {
        use windows::Win32::System::Threading::*;
        SetThreadAffinityMask(GetCurrentThread(), 1 << 6);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let awake = Instant::now();
    while awake.elapsed().as_millis() < 200 {
        std::hint::spin_loop();
    }
    let tree_writes: Vec<_> = nodes.iter().map(|n| (n.cast::<u8>(), size_of::<Node>())).collect();
    let tls = COUNTERS.with(|c| c.as_ptr().cast::<u8>().cast_mut());
    let va = |f: *const ()| f as u64;
    let reads_of = |w: &[(*mut u8, usize)]| w.iter().map(|x| (x.0.cast_const(), x.1)).collect::<Vec<_>>();
    let mut tree_call = Call::simple("tree_update", va(tree_update as *const ()), &[root as u64, 77]);
    tree_call.regs.xmm[2] = u128::from(1.25f32.to_bits());
    let skin_args = [skinned as u64, data.vertices.as_ptr() as u64, data.bones.as_ptr() as u64, data.matrices.as_ptr() as u64, n as u64];
    let mut cases = vec![
        Case {
            call: tree_call,
            reads: reads_of(&tree_writes),
            writes: tree_writes,
            run: Box::new(move || tree_update(root, 77, 1.25)),
            same: true,
        },
        Case {
            call: Call::simple("skin", va(skin as *const ()), &skin_args),
            writes: vec![(skinned.cast(), n * 16)],
            reads: vec![
                (skinned.cast(), n * 16),
                (data.vertices.as_ptr().cast(), n * 16),
                (data.bones.as_ptr().cast(), n * 4),
                (data.matrices.as_ptr().cast(), 200 * 64),
            ],
            run: Box::new(move || {
                skin(skinned, data.vertices.as_ptr(), data.bones.as_ptr(), data.matrices.as_ptr(), n);
                0
            }),
            same: true,
        },
        Case {
            call: Call::simple("tls_count", va(tls_count as *const ()), &[5, 9]),
            writes: vec![(tls, 4800)],
            reads: vec![(tls, 4800)],
            run: Box::new(|| tls_count(5, 9)),
            same: true,
        },
        Case {
            call: Call::simple("locked_add", va(locked_add as *const ()), &[locked as u64, 37]),
            writes: vec![(locked.cast(), size_of::<Locked>())],
            reads: vec![(locked.cast(), size_of::<Locked>())],
            run: Box::new(move || locked_add(locked, 37)),
            same: true,
        },
        Case {
            call: Call::simple("chase", va(chase as *const ()), &[ring as u64, 20_000]),
            writes: vec![],
            reads: vec![(ring.cast(), 16 << 20)],
            run: Box::new(move || chase(ring, 20_000) as u64),
            same: true,
        },
        Case {
            call: Call::simple("guarded_read", va(guarded_read as *const ()), &[0x18]),
            writes: vec![],
            reads: vec![],
            // SAFETY: the function handles the fault.
            run: Box::new(|| unsafe { guarded_read(0x18 as *const u64) }),
            same: true,
        },
        Case {
            call: Call::simple("reads_the_clock", va(reads_the_clock as *const ()), &[clock as u64]),
            writes: vec![(clock.cast(), 16)],
            reads: vec![],
            run: Box::new(move || reads_the_clock(clock)),
            same: false,
        },
        Case {
            call: Call::simple("touches_the_system", va(touches_the_system as *const ()), &[]),
            writes: vec![],
            reads: vec![],
            run: Box::new(|| touches_the_system()),
            same: false,
        },
        Case {
            call: Call::simple("waits_for_a_thread", va(waits_for_a_thread as *const ()), &[&raw const NEVER as u64]),
            writes: vec![],
            reads: vec![],
            run: Box::new(|| 0),
            same: false,
        },
        Case {
            call: Call::simple("reads_null", va(reads_null as *const ()), &[0]),
            writes: vec![],
            reads: vec![],
            run: Box::new(|| 0),
            same: false,
        },
    ];
    cases.push(Case {
        call: Call::simple("signals", va(signals as *const ()), &[event as u64]),
        writes: vec![],
        reads: vec![],
        run: Box::new(move || signals(event)),
        same: true,
    });
    cases.push(Case {
        call: Call::simple("held_lock", va(locked_add as *const ()), &[held as u64, 1]),
        writes: vec![],
        reads: vec![],
        run: Box::new(|| 0),
        same: false,
    });
    if let Some(f) = in_dll {
        cases.push(Case {
            call: Call::simple("through_a_dll", va(through_a_dll as *const ()), &[f as usize as u64, hooked as u64]),
            writes: vec![(hooked.cast(), size_of::<Node>())],
            reads: vec![(hooked.cast(), size_of::<Node>())],
            run: Box::new(move || through_a_dll(f, hooked)),
            same: true,
        });
    }
    if let Some((upload, _)) = &gpu {
        let upload = *upload;
        cases.push(Case {
            call: Call::simple("fill_upload", va(fill_upload as *const ()), &[upload as u64, 50_000, 7]),
            writes: vec![(upload, 200_000)],
            reads: vec![(upload, 200_000)],
            run: Box::new(move || fill_upload(upload.cast(), 50_000, 7).into()),
            same: true,
        });
    }
    black_box(reads_null as *const ());
    black_box(waits_for_a_thread as *const ());

    let notes = |a: u64| a - base + PREFERRED_BASE;
    let mut truth = String::new();
    let _ = writeln!(
        truth,
        "layout {:x} {:x} {:x} {:x} {:x}",
        notes(TASK_MANAGER.as_ptr() as u64),
        notes(GROUP_TABLE.as_ptr() as u64),
        notes(ORDER.as_ptr() as u64),
        ORDER.len(),
        notes(&raw const DELTA as u64)
    );
    let _ = writeln!(truth, "inner {:x}", notes(hot_inner as *const () as u64));
    let _ = writeln!(truth, "tasks {:x} {:x}", t0 as u64, t1 as u64);
    let pairs: Vec<String> =
        (0..busy).map(|t| format!("{:x}:{:x}", &raw const pairs[t * 1024] as u64, &raw const pairs[t * 1024 + 512] as u64)).collect();
    let _ = writeln!(truth, "pairs {}", pairs.join(" "));
    let ns = |t: u64| t as f64 / ticks_per_us * 1e3;
    for c in &cases {
        let saved: Vec<Vec<u8>> = c.writes.iter().map(|w| unsafe { std::slice::from_raw_parts(w.0, w.1) }.to_vec()).collect();
        let restore = || {
            for (w, s) in c.writes.iter().zip(&saved) {
                // SAFETY: our own data, copied back.
                unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), w.0, w.1) };
            }
        };
        let result = (c.run)();
        let written: Vec<u8> = c.writes.iter().flat_map(|w| unsafe { std::slice::from_raw_parts(w.0, w.1) }.to_vec()).collect();
        let hash = win::sha256(&written);
        let time = |cold: bool, n: usize| {
            let mut v: Vec<u64> = (0..n)
                .map(|_| {
                    restore();
                    if cold {
                        c.reads.iter().for_each(|r| flush(r.0, r.1));
                    }
                    let t = tsc();
                    black_box((c.run)());
                    tsc() - t
                })
                .collect();
            median(&mut v)
        };
        let warm = time(false, 200);
        let cold = time(true, 40);
        restore();
        let _ = writeln!(truth, "case {} {} {result:x} {hash} {:.0} {:.0}", c.call.name, u8::from(c.same), ns(warm), ns(cold));
        // Where the written bytes are, for reading them back from the replay.
        let ranges: Vec<String> = c.writes.iter().map(|w| format!("{:x}+{:x}", w.0 as u64, w.1)).collect();
        let _ = writeln!(truth, "writes {}", ranges.join(" "));
    }
    if let Some((r, value, weight)) = recorded_result {
        std::fs::write(format!("{out}.recorded.calls"), recorder.finish()).unwrap();
        let _ = writeln!(truth, "recorded {r:x} {value:x} {weight:x} {:x}", object as u64);
    }
    let calls: Vec<Call> = cases.into_iter().map(|c| c.call).collect();
    std::fs::write(format!("{out}.calls"), encode(base, &calls)).unwrap();
    std::fs::write(&out, truth).unwrap();
    println!("truth written");
    if let Some((_, release)) = gpu {
        release();
    }
}

#[cfg(not(feature = "dummy-gpu"))]
mod gpu {
    pub fn hold(_: u32, _: &str) -> (*mut u8, Box<dyn FnOnce()>) {
        panic!("build with --features dummy-gpu")
    }
}

/// Upload (write-combined), readback (cached) and video memory, as a game has them.
#[cfg(feature = "dummy-gpu")]
mod gpu {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

    /// The mapped upload buffer, and what releases everything.
    pub fn hold(mb: u32, kinds: &str) -> (*mut u8, Box<dyn FnOnce()>) {
        let mut upload = std::ptr::null_mut();
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain Direct3D calls on our own objects.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let mut keep = vec![];
            for (kind, heap, state) in [
                ('u', D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ),
                ('r', D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST),
                ('d', D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON),
            ] {
                if !kinds.contains(kind) {
                    continue;
                }
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: u64::from(mb) << 20,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_UNKNOWN,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                };
                let props = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
                let mut buffer: Option<ID3D12Resource> = None;
                device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut buffer).unwrap();
                let buffer = buffer.unwrap();
                if heap != D3D12_HEAP_TYPE_DEFAULT {
                    let mut p = std::ptr::null_mut();
                    buffer.Map(0, None, Some(&mut p)).unwrap();
                    std::slice::from_raw_parts_mut(p.cast::<u8>(), (mb as usize) << 20).fill(0x5A);
                    if kind == 'u' {
                        upload = p.cast();
                    }
                    println!("heap type {} mapped at {p:p}", heap.0);
                }
                keep.push(buffer);
            }
            println!("device made, {} buffers", keep.len());
            (upload, Box::new(move || drop((device, keep))))
        }
    }
}
