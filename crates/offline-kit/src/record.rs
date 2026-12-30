//! Records sampled calls of a few game functions, for the in-game DLL.
//!
//! The DLL places its own entry hooks (its hook code owns that) and calls [`Recorder::on_call`] with the registers.
//! Nothing is recorded until [`Recorder::arm`], which belongs right after a snapshot was taken, on the same frame:
//! the snapshot then holds the memory the calls worked on, and the recorder adds what has changed since.
//! No allocation, no lock, no logging on that path; a strict time budget per frame.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

use crate::calls::{R8, R9, RCX, RDX, RSP, Regs};

/// Functions one config may name.
pub const MAX_FUNCTIONS: usize = 32;
/// Stack bytes stored per call: return address, shadow space and 12 stack arguments.
const STACK: usize = 8 + 32 + 96;

/// One line of the config: `NAME ADDRESS [every=N] [per_frame=N] [bytes=N]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    /// As in the notes (exe at 0x140000000).
    pub address: u64,
    /// Record every Nth call.
    pub every: u32,
    pub per_frame: u32,
    /// Bytes copied from behind each pointer argument.
    pub bytes: u32,
}

/// Reads the config. Empty lines and `#` comments are skipped; an empty config is fine and records nothing.
pub fn parse(config: &str) -> Result<Vec<Function>, String> {
    let mut out: Vec<Function> = vec![];
    for (n, line) in config.lines().enumerate() {
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| format!("line {}: {what}", n + 1);
        let mut parts = line.split_whitespace();
        let name: String = parts.next().unwrap().chars().take(60).collect();
        let address =
            parts.next().and_then(|a| u64::from_str_radix(a.trim_start_matches("0x"), 16).ok()).ok_or_else(|| bad("no address"))?;
        let mut f = Function { name, address, every: 1, per_frame: 16, bytes: 256 };
        for p in parts {
            let (k, v) = p.split_once('=').ok_or_else(|| bad("expected name=value"))?;
            let v: u32 = v.parse().map_err(|_| bad("not a number"))?;
            match k {
                "every" => f.every = v.max(1),
                "per_frame" => f.per_frame = v,
                "bytes" => f.bytes = v.min(4096),
                _ => return Err(bad("unknown setting")),
            }
        }
        out.push(f);
    }
    if out.len() > MAX_FUNCTIONS {
        return Err(format!("{} functions; at most {MAX_FUNCTIONS}", out.len()));
    }
    Ok(out)
}

#[derive(Default)]
struct Counter {
    seen: AtomicU32,
    recorded: AtomicU32,
}

/// Fixed-size part of a record in the arena; the pointers' memory follows it.
#[repr(C)]
struct Head {
    /// Whole size, written last: 0 marks a record that was not finished.
    len: AtomicU32,
    function: u32,
    thread: u32,
    blocks: u32,
    frame: u64,
    order: u64,
    regs: Regs,
    stack: [u8; STACK],
    stack_len: u32,
}

pub struct Recorder {
    functions: Vec<Function>,
    exe_base: u64,
    counters: Vec<Counter>,
    arena: Box<[UnsafeCell<u128>]>,
    used: AtomicUsize,
    order: AtomicU64,
    frame: AtomicU64,
    frames_left: AtomicU32,
    on: AtomicBool,
    /// Ticks spent this frame by all threads together, and the most that is allowed.
    spent: AtomicU64,
    budget: u64,
    dropped: AtomicU32,
}
// SAFETY: every arena byte range is handed out once by `used` and written by one thread; readers take the finished
// length with Acquire and only after recording is switched off.
unsafe impl Sync for Recorder {}
// SAFETY: as above.
unsafe impl Send for Recorder {}

#[link(name = "ntdll", kind = "raw-dylib")]
#[allow(non_snake_case)]
unsafe extern "system" {
    fn NtReadVirtualMemory(process: isize, at: u64, out: *mut u8, len: usize, read: *mut usize) -> i32;
}

/// Reads our own process's memory; a bad address is refused, never a fault.
fn read(at: u64, out: *mut u8, len: usize) -> bool {
    let mut n = 0;
    // SAFETY: the kernel checks the source; the caller owns `out`.
    unsafe { NtReadVirtualMemory(-1, at, out, len, &mut n) >= 0 && n == len }
}

impl Recorder {
    /// `ticks_per_us`: speed of the time stamp counter. `budget_us`: time per frame, over all threads.
    pub fn new(functions: Vec<Function>, exe_base: u64, arena_bytes: usize, budget_us: u32, ticks_per_us: u64) -> Recorder {
        let counters = functions.iter().map(|_| Counter::default()).collect();
        let arena = (0..arena_bytes / 16).map(|_| UnsafeCell::new(0)).collect();
        Recorder {
            functions,
            exe_base,
            counters,
            arena,
            used: AtomicUsize::new(0),
            order: AtomicU64::new(0),
            frame: AtomicU64::new(0),
            frames_left: AtomicU32::new(0),
            on: AtomicBool::new(false),
            spent: AtomicU64::new(0),
            budget: u64::from(budget_us) * ticks_per_us,
            dropped: AtomicU32::new(0),
        }
    }

    /// The functions to hook, in slot order, with their addresses in this process.
    pub fn functions(&self) -> impl Iterator<Item = (usize, &str, u64)> {
        self.functions.iter().enumerate().map(|(i, f)| (i, f.name.as_str(), f.address - crate::PREFERRED_BASE + self.exe_base))
    }

    /// Records this frame and `frames - 1` after it. Call right after a snapshot was taken.
    pub fn arm(&self, frame: u64, frames: u32) {
        self.frames_left.store(frames, SeqCst);
        self.begin(frame);
    }

    /// Call at every other frame boundary.
    pub fn frame_boundary(&self, frame: u64) {
        if self.on.load(Relaxed) {
            self.frames_left.fetch_sub(1, SeqCst);
            self.begin(frame);
        }
    }

    fn begin(&self, frame: u64) {
        self.on.store(false, SeqCst);
        self.frame.store(frame, SeqCst);
        self.spent.store(0, SeqCst);
        for c in &self.counters {
            c.seen.store(0, Relaxed);
            c.recorded.store(0, Relaxed);
        }
        self.on.store(self.frames_left.load(SeqCst) > 0 && !self.functions.is_empty(), SeqCst);
    }

    /// Call at the function's first instruction, on whichever thread runs it. Off: one memory read.
    ///
    /// # Safety
    /// `regs` must be the registers at the function's entry, with `rsp` pointing at the return address.
    #[inline]
    pub unsafe fn on_call(&self, slot: usize, regs: &Regs) {
        if self.on.load(Relaxed) {
            self.record(slot, regs);
        }
    }

    #[cold]
    fn record(&self, slot: usize, regs: &Regs) {
        let (Some(f), Some(c)) = (self.functions.get(slot), self.counters.get(slot)) else { return };
        if !c.seen.fetch_add(1, Relaxed).is_multiple_of(f.every) || self.spent.load(Relaxed) >= self.budget {
            return;
        }
        if c.recorded.fetch_add(1, Relaxed) >= f.per_frame {
            return;
        }
        let start = crate::tsc();
        let order = self.order.fetch_add(1, Relaxed);
        // Pointer arguments: four registers and four stack arguments, each block with a 16-byte head.
        let block = 16 + (f.bytes as usize).next_multiple_of(16);
        let size = (size_of::<Head>() + 8 * block).next_multiple_of(16);
        let at = self.used.fetch_add(size, Relaxed);
        if at + size > self.arena.len() * 16 {
            self.dropped.fetch_add(1, Relaxed);
            return;
        }
        let base = self.arena[at / 16].get().cast::<u8>();
        // SAFETY: `size` bytes at `base` are ours alone (see the Sync note); Head fits its alignment of 16.
        unsafe {
            let head = base.cast::<Head>();
            (*head).len.store(0, Relaxed);
            (*head).function = slot as u32;
            (*head).thread = windows::Win32::System::Threading::GetCurrentThreadId();
            (*head).frame = self.frame.load(Relaxed);
            (*head).order = order;
            (*head).regs = *regs;
            // Close to the top of its stack a thread may have less than the usual amount.
            let rsp = regs.int[RSP];
            let mut n = STACK;
            while n > 8 && !read(rsp, (&raw mut (*head).stack).cast(), n) {
                n = if n > 40 { 40 } else { 8 };
            }
            (*head).stack_len = n as u32;
            let mut blocks = 0;
            if f.bytes > 0 {
                let on_stack = |i: usize| {
                    let from = 40 + i * 8;
                    if from + 8 <= n { u64::from_le_bytes((&(*head).stack)[from..from + 8].try_into().unwrap()) } else { 0 }
                };
                let args = [regs.int[RCX], regs.int[RDX], regs.int[R8], regs.int[R9], on_stack(0), on_stack(1), on_stack(2), on_stack(3)];
                for a in args {
                    if !(0x1_0000..0x7fff_ffff_0000).contains(&a) || self.spent.load(Relaxed) + (crate::tsc() - start) >= self.budget {
                        continue;
                    }
                    let b = base.add(size_of::<Head>().next_multiple_of(16) + blocks as usize * block);
                    // Up to the end of the page when the whole block cannot be read.
                    let len = [f.bytes as usize, (f.bytes as usize).min(4096 - (a & 0xfff) as usize)]
                        .into_iter()
                        .find(|n| read(a, b.add(16), *n));
                    if let Some(len) = len {
                        b.cast::<u64>().write(a);
                        b.cast::<u64>().add(1).write(len as u64);
                        blocks += 1;
                    }
                }
            }
            (*head).blocks = blocks;
            (*head).len.store(size as u32, Release);
        }
        self.spent.fetch_add(crate::tsc() - start, Relaxed);
    }

    /// Calls that found the arena full.
    pub fn dropped(&self) -> u32 {
        self.dropped.load(Relaxed)
    }

    /// Whether the armed frames are over, so that [`finish`](Self::finish) may be called.
    pub fn done(&self) -> bool {
        !self.on.load(SeqCst)
    }

    /// The calls file, to be written on another thread at least one frame after recording ended. Empties the arena.
    pub fn finish(&self) -> Vec<u8> {
        self.on.store(false, SeqCst);
        let end = self.used.load(SeqCst).min(self.arena.len() * 16);
        let mut calls = vec![];
        let mut at = 0;
        while at + size_of::<Head>() <= end {
            let base = self.arena[at / 16].get().cast::<u8>();
            // SAFETY: recording is over; a record whose length was stored with Release is complete.
            unsafe {
                let head = base.cast::<Head>();
                let len = (*head).len.swap(0, AcqRel) as usize;
                if len == 0 {
                    break;
                }
                let f = &self.functions[(*head).function as usize];
                let block = 16 + (f.bytes as usize).next_multiple_of(16);
                let memory = (0..(*head).blocks as usize)
                    .map(|i| {
                        let b = base.add(size_of::<Head>().next_multiple_of(16) + i * block);
                        let n = b.cast::<u64>().add(1).read() as usize;
                        (b.cast::<u64>().read(), std::slice::from_raw_parts(b.add(16), n).to_vec())
                    })
                    .collect();
                calls.push(crate::calls::Call {
                    name: f.name.clone(),
                    function: f.address - crate::PREFERRED_BASE + self.exe_base,
                    regs: (*head).regs,
                    stack: (&(*head).stack)[..(*head).stack_len as usize].to_vec(),
                    memory,
                    thread: (*head).thread,
                    frame: (*head).frame,
                    order: (*head).order,
                });
                at += len;
            }
        }
        self.used.store(0, SeqCst);
        crate::calls::encode(self.exe_base, &calls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_is_read_and_faults_are_named() {
        let c = "# hot functions\n\nskin 0x140b4b250 every=10 per_frame=4 bytes=512\ncull 141a7c4e0\n";
        let f = parse(c).unwrap();
        assert_eq!(f[0], Function { name: "skin".into(), address: 0x140b4b250, every: 10, per_frame: 4, bytes: 512 });
        assert_eq!((f[1].address, f[1].every), (0x141a7c4e0, 1));
        assert_eq!(parse("").unwrap(), []);
        assert!(parse("x").unwrap_err().contains("line 1"));
        assert!(parse("x 1 y=2").is_err());
        assert!(parse(&"a 0x140001000\n".repeat(33)).is_err());
    }

    fn at_entry(args: [u64; 2], stack: &[u64]) -> Regs {
        let mut r = Regs::default();
        r.int[RCX] = args[0];
        r.int[RDX] = args[1];
        r.int[RSP] = stack.as_ptr() as u64;
        r
    }

    #[test]
    fn calls_are_recorded_only_while_armed_and_within_the_limits() {
        let f = parse("a 0x140001000 every=2 per_frame=3 bytes=32\nb 0x140002000 bytes=0").unwrap();
        let r = Recorder::new(f, 0x7ff6_0000_0000, 1 << 20, 100_000, 4000);
        assert_eq!(r.functions().nth(1).unwrap(), (1, "b", 0x7ff6_0000_2000));
        let object = [0x1111_1111_1111_1111u64; 8];
        let stack = [7u64; 32];
        let regs = at_entry([&raw const object as u64, 5], &stack);
        let call = |slot, n| (0..n).for_each(|_| unsafe { r.on_call(slot, &regs) });
        call(0, 5);
        r.arm(40, 2);
        call(0, 20); // 3 of the 10 that are due
        call(1, 1);
        r.frame_boundary(41);
        call(0, 1);
        r.frame_boundary(42);
        assert!(r.done());
        call(0, 5);
        let (base, calls) = crate::calls::decode(&r.finish()).unwrap();
        assert_eq!(base, 0x7ff6_0000_0000);
        let got: Vec<_> = calls.iter().map(|c| (c.name.as_str(), c.frame, c.order)).collect();
        assert_eq!(got, [("a", 40, 0), ("a", 40, 1), ("a", 40, 2), ("b", 40, 3), ("a", 41, 4)]);
        assert_eq!(calls[0].memory, [(&raw const object as u64, vec![0x11; 32])]);
        assert_eq!(calls[0].regs, regs);
        assert_eq!(calls[0].stack[..16], [7, 0, 0, 0, 0, 0, 0, 0].repeat(2));
        assert_eq!(calls[0].function, 0x7ff6_0000_1000);
        // The arena starts over.
        assert_eq!(crate::calls::decode(&r.finish()).unwrap().1.len(), 0);
    }

    #[test]
    fn the_time_budget_holds_and_a_bad_pointer_does_no_harm() {
        let f = parse("a 0x140001000 per_frame=1000000 bytes=4096").unwrap();
        let r = Recorder::new(f, crate::PREFERRED_BASE, 256 << 20, 50, 3700);
        let stack = [0u64; 32];
        let regs = at_entry([0xdead_0000_0000, 0x7ff0_0000_0001], &stack);
        r.arm(1, 1);
        for _ in 0..100_000 {
            unsafe { r.on_call(0, &regs) };
        }
        let spent = r.spent.load(SeqCst);
        // One call may run over the line; it is a handful of system calls.
        assert!(spent < 50 * 3700 * 4, "{spent}");
        let calls = crate::calls::decode(&r.finish()).unwrap().1;
        assert!(!calls.is_empty() && calls.len() < 2000 && calls.iter().all(|c| c.memory.is_empty()), "{}", calls.len());
    }
}
