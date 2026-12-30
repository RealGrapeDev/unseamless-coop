//! Walking a copied piece of stack with the unwind tables (.pdata / .xdata) of the images.
//!
//! This never calls `RtlVirtualUnwind` or `RtlLookupFunctionEntry`: both may take the loader's lock, and they want live
//! stack memory. It follows only what a call chain needs: the return addresses and `rbp`. The result per code address
//! is a small [`Step`], which the sampler caches, so the tables are read once per address and not once per sample.

/// Reads image memory (unwind data and, at the top frame, code bytes). A failed read ends the walk.
pub trait Memory {
    fn read(&self, at: u64, out: &mut [u8]) -> bool;
}

/// One image's function table: (begin, end, unwind data) as offsets from the image base, sorted by begin.
pub struct Functions<'a> {
    pub base: u64,
    pub table: &'a [[u32; 3]],
}

impl Functions<'_> {
    pub fn find(&self, rva: u32) -> Option<[u32; 3]> {
        let i = self.table.partition_point(|f| f[0] <= rva);
        let f = *self.table.get(i.checked_sub(1)?)?;
        (rva < f[1]).then_some(f)
    }
}

/// Which register a stack location is measured from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum From {
    Rsp,
    Rbp,
}

/// How to leave one frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// The return address lies at `ret`, the caller's `rbp` at `rbp` (None: the function did not save it).
    Frame { ret: (From, i32), rbp: Option<(From, i32)> },
    /// No table entry for a frame that needs one, or unreadable or unusual unwind data.
    Unknown,
}

const RBP: u8 = 5;
const LEAF: Step = Step::Frame { ret: (From::Rsp, 0), rbp: None };

struct Info {
    prolog: u8,
    codes: [u16; 256],
    count: usize,
    frame_register: u8,
    frame_offset: i32,
    parent: Option<[u32; 3]>,
}

fn info(memory: &dyn Memory, base: u64, rva: u32) -> Option<Info> {
    let mut head = [0; 4];
    if !memory.read(base + u64::from(rva), &mut head) {
        return None;
    }
    let version = head[0] & 7;
    if version != 1 && version != 2 {
        return None;
    }
    let count = head[2] as usize;
    let mut raw = [0u8; 512];
    if count > 0 && !memory.read(base + u64::from(rva) + 4, &mut raw[..count * 2]) {
        return None;
    }
    let mut codes = [0; 256];
    for (c, b) in codes.iter_mut().zip(raw.as_chunks::<2>().0).take(count) {
        *c = u16::from_le_bytes(*b);
    }
    let flags = head[0] >> 3;
    let mut parent = None;
    if flags & 4 != 0 {
        let mut b = [0; 12];
        if !memory.read(base + u64::from(rva) + 4 + (count as u64).next_multiple_of(2) * 2, &mut b) {
            return None;
        }
        parent = Some(entry(&b));
    }
    Some(Info { prolog: head[1], codes, count, frame_register: head[3] & 15, frame_offset: i32::from(head[3] >> 4) * 16, parent })
}

fn entry(b: &[u8; 12]) -> [u32; 3] {
    let at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    [at(0), at(4), at(8)]
}

/// An entry whose unwind field has its low bit set points at another entry.
fn resolve(memory: &dyn Memory, base: u64, f: [u32; 3]) -> Option<[u32; 3]> {
    if f[2] & 1 == 0 {
        return Some(f);
    }
    let mut b = [0; 12];
    memory.read(base + u64::from(f[2] & !1), &mut b).then(|| entry(&b)).filter(|f| f[2] & 1 == 0)
}

/// The first entry of the function an entry belongs to (compilers split functions into chained pieces).
pub fn root(memory: &dyn Memory, functions: &Functions, f: [u32; 3]) -> u32 {
    let mut f = f;
    for _ in 0..32 {
        let Some(g) = resolve(memory, functions.base, f) else { break };
        match info(memory, functions.base, g[2]).and_then(|i| i.parent) {
            Some(p) => f = p,
            None => return g[0],
        }
    }
    f[0]
}

/// How to leave the frame at `pc`. `top`: `pc` is where the thread was stopped, not a return address, so it can be
/// anywhere, also in the middle of building or tearing down its frame.
pub fn step(memory: &dyn Memory, functions: &Functions, pc: u64, top: bool) -> Step {
    let base = functions.base;
    let rva = pc.wrapping_sub(base) as u32;
    let Some(f) = functions.find(rva) else {
        // Only a leaf function (no frame, no calls) may have no entry.
        return if top { LEAF } else { Step::Unknown };
    };
    let Some(f) = resolve(memory, base, f) else { return Step::Unknown };
    let Some(mut i) = info(memory, base, f[2]) else { return Step::Unknown };
    let offset = rva.wrapping_sub(f[0]);
    // Checked before anything else, as Windows does: with early exits an epilogue can lie inside the "prologue" bytes.
    if top && let Some(s) = epilogue(memory, functions, pc, f, &i) {
        return s;
    }

    let mut executed = if top && offset < u32::from(i.prolog) { offset as u8 } else { 255 };
    let mut at = (From::Rsp, 0i32);
    let mut rbp = None;
    // What SAVE_NONVOL offsets are measured from: the frame register once it is set up, else rsp after the prologue.
    let mut frame = (From::Rsp, 0i32);
    let set_up = |i: &Info, executed: u8| {
        i.frame_register == RBP && (executed == 255 || (0..i.count).any(|c| i.codes[c] >> 8 & 15 == 3 && i.codes[c] as u8 <= executed))
    };
    if set_up(&i, executed) {
        frame = (From::Rbp, -i.frame_offset);
    }
    for _ in 0..32 {
        let mut c = 0;
        while c < i.count {
            let code = i.codes[c];
            let (done, op, arg) = (code as u8 <= executed, code >> 8 & 15, code >> 12);
            let slot = |n: usize| i32::from(i.codes.get(c + n).copied().unwrap_or(0));
            let mut used = 1;
            match op {
                // PUSH_NONVOL
                0 if done => {
                    if arg as u8 == RBP {
                        rbp = Some(at);
                    }
                    at.1 += 8;
                }
                0 => {}
                // ALLOC_LARGE
                1 => {
                    let size = if arg == 0 { slot(1) * 8 } else { slot(1) | slot(2) << 16 };
                    used = if arg == 0 { 2 } else { 3 };
                    if done {
                        at.1 = at.1.wrapping_add(size);
                    }
                }
                // ALLOC_SMALL
                2 => at.1 += if done { i32::from(arg) * 8 + 8 } else { 0 },
                // SET_FPREG. A frame register other than rbp (rare) is not tracked: rsp is then taken as unchanged
                // since the prologue, which is right unless the function also uses alloca.
                3 => {
                    if done && i.frame_register == RBP {
                        at = (From::Rbp, -i.frame_offset);
                    }
                }
                // SAVE_NONVOL, SAVE_NONVOL_FAR
                4 | 5 => {
                    used = if op == 4 { 2 } else { 3 };
                    if done && arg as u8 == RBP {
                        let o = if op == 4 { slot(1) * 8 } else { slot(1) | slot(2) << 16 };
                        rbp = Some((frame.0, frame.1.wrapping_add(o)));
                    }
                }
                // version 2: EPILOG; version 1: SAVE_XMM and its FAR form. Then SAVE_XMM128 and its FAR form.
                6 | 8 => used = 2,
                7 | 9 => used = 3,
                // PUSH_MACHFRAME (exception dispatch) and anything new.
                _ => return Step::Unknown,
            }
            c += used;
        }
        let Some(p) = i.parent else { return Step::Frame { ret: at, rbp } };
        let Some(p) = resolve(memory, base, p) else { return Step::Unknown };
        let Some(next) = info(memory, base, p[2]) else { return Step::Unknown };
        i = next;
        executed = 255;
    }
    Step::Unknown
}

/// The frame when `pc` is inside an epilogue: [add rsp, n | lea rsp, [rbp+n]] pop... ret/jmp.
fn epilogue(memory: &dyn Memory, functions: &Functions, pc: u64, f: [u32; 3], i: &Info) -> Option<Step> {
    let mut b = [0u8; 40];
    // Near the end of the code section fewer bytes may be readable.
    if !memory.read(pc, &mut b) && !memory.read(pc, &mut b[..12]) {
        return None;
    }
    let word = |k: usize| i32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
    let mut at = (From::Rsp, 0i32);
    let mut k = 0;
    match b[..4] {
        [0x48, 0x83, 0xc4, n] => (at.1, k) = (i32::from(n as i8), 4),
        [0x48, 0x81, 0xc4, _] => (at.1, k) = (word(3), 7),
        [0x48, 0x8d, 0x65, n] if i.frame_register == RBP => (at, k) = ((From::Rbp, i32::from(n as i8)), 4),
        [0x48, 0x8d, 0xa5, _] if i.frame_register == RBP => (at, k) = ((From::Rbp, word(3)), 7),
        _ => {}
    }
    let mut rbp = None;
    while k < 30 {
        let (reg, len) = match b[k..k + 2] {
            [x @ 0x40..=0x4f, r @ 0x58..=0x5f] => (r - 0x58 + (x & 1) * 8, 2),
            [r @ 0x58..=0x5f, _] => (r - 0x58, 1),
            _ => break,
        };
        if reg == RBP {
            rbp = Some(at);
        }
        at.1 += 8;
        k += len;
    }
    let leaves = |target: u64| {
        // A jump back into the same function (or another piece of it) is not a tail call.
        let rva = target.wrapping_sub(functions.base) as u32;
        match functions.find(rva) {
            Some(t) => root(memory, functions, t) != root(memory, functions, f),
            None => true,
        }
    };
    let after = |len: usize, d: i32| (pc + (k + len) as u64).wrapping_add_signed(i64::from(d));
    let ends = match b[k..k + 3] {
        [0xc3, ..] | [0xc2, ..] | [0xf3, 0xc3, _] => true,
        [0xff, 0x25, _] => true,
        [0x48, 0xff, m] => m >> 3 & 7 == 4,
        [0xe9, ..] => leaves(after(5, word(k + 1))),
        [0xeb, d, _] => leaves(after(2, i32::from(d as i8))),
        _ => false,
    };
    ends.then_some(Step::Frame { ret: at, rbp })
}

/// A copy of part of a stack: the bytes from address `low` up.
pub struct Window<'a> {
    pub low: u64,
    pub bytes: &'a [u8],
}

impl Window<'_> {
    pub fn word(&self, at: u64) -> Option<u64> {
        let o = usize::try_from(at.checked_sub(self.low)?).ok()?;
        Some(u64::from_le_bytes(*self.bytes.get(o..)?.first_chunk()?))
    }
}

/// Applies one step. None when the location lies outside the copied window.
pub fn apply(step: Step, window: &Window, rsp: &mut u64, rbp: &mut u64) -> Option<u64> {
    let Step::Frame { ret, rbp: saved } = step else { return None };
    let place = |(from, o): (From, i32)| (if from == From::Rsp { *rsp } else { *rbp }).wrapping_add_signed(i64::from(o));
    let at = place(ret);
    // The stack only ever unwinds upwards.
    if at < *rsp {
        return None;
    }
    let pc = window.word(at)?;
    // A saved rbp that cannot be read is left alone: only a later frame that needs it is lost.
    let next = saved.and_then(|s| window.word(place(s)));
    *rsp = at + 8;
    if let Some(v) = next {
        *rbp = v;
    }
    Some(pc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Diagnostics::Debug::{CONTEXT, IMAGE_RUNTIME_FUNCTION_ENTRY, RtlVirtualUnwind, UNW_FLAG_NHANDLER};

    struct Live;
    impl Memory for Live {
        fn read(&self, at: u64, out: &mut [u8]) -> bool {
            crate::os::read(at, out)
        }
    }

    /// The function table of a mapped image, copied out of its headers.
    fn table(base: u64) -> Vec<[u32; 3]> {
        crate::modules::function_table(base).expect("a function table")
    }

    /// Compares every kind of position in an image's functions with Windows' own unwinder. Fake stack: every word holds
    /// a distinct value, so a wrong offset cannot give the right answer by chance.
    fn compare(base: u64, table: &[[u32; 3]], every: usize) -> (usize, Vec<String>) {
        const WORDS: usize = 0x8_0000;
        let stack: Vec<u64> = (0..WORDS as u64).map(|i| 0x5a5a_0000_0000 + i * 8).collect();
        let low = stack.as_ptr() as u64;
        // SAFETY: a plain view of the vector's bytes.
        let bytes = unsafe { std::slice::from_raw_parts(stack.as_ptr().cast::<u8>(), WORDS * 8) };
        let window = Window { low, bytes };
        let functions = Functions { base, table };
        // Windows wants the entry in its table, not a copy: it looks at chained neighbours.
        let u32_at = |at: u64| crate::os::read_u32(at).unwrap();
        let pe = base + u64::from(u32_at(base + 0x3c));
        let (pdata, size) = (base + u64::from(u32_at(pe + 160)), u32_at(pe + 164));
        let places: std::collections::HashMap<u32, u64> =
            (0..u64::from(size / 12)).map(|i| pdata + i * 12).map(|at| (u32_at(at), at)).collect();
        let entry_at = |begin: u32| places[&begin];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut checked = 0;
        let mut wrong = vec![];
        for f in table.iter().step_by(every) {
            let len = f[1].saturating_sub(f[0]);
            if len == 0 {
                continue;
            }
            for k in 0..6u32 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                // The first bytes (prologue), the last bytes (epilogue) and anywhere.
                let o = match k {
                    0 | 1 => (seed % 24) as u32 % len,
                    2 | 3 => len - 1 - (seed % 16) as u32 % len,
                    _ => (seed % u64::from(len)) as u32,
                };
                let pc = base + u64::from(f[0] + o);
                // The position may be inside an instruction. Read from there, the end of `pop r12` is `pop rsp`, on which
                // Windows walks off our fake stack.
                let mut code = [0; 16];
                if !crate::os::read(pc, &mut code) || (0..16).any(|i| code[i] == 0x5c && (i == 0 || code[i - 1] & 0xf1 != 0x41)) {
                    continue;
                }
                let ours = step(&Live, &functions, pc, true);
                if ours == Step::Unknown {
                    continue;
                }
                let (mut rsp, mut rbp) = (low + 0x20_0000, low + 0x20_1000);
                #[repr(align(16))]
                struct A(CONTEXT);
                let mut c = A(CONTEXT::default());
                // Any register may serve as a frame register somewhere: all point into the fake stack.
                let r = &mut c.0;
                for (k, r) in [&mut r.Rax, &mut r.Rbx, &mut r.Rcx, &mut r.Rdx, &mut r.Rsi, &mut r.Rdi, &mut r.R8, &mut r.R9]
                    .into_iter()
                    .chain([&mut r.R10, &mut r.R11, &mut r.R12, &mut r.R13, &mut r.R14, &mut r.R15])
                    .enumerate()
                {
                    *r = low + 0x10_0000 + k as u64 * 0x1000;
                }
                c.0.Rip = pc;
                c.0.Rsp = rsp;
                c.0.Rbp = rbp;
                // Other frame registers: the value they would have in a function without alloca is not known here.
                let Some(e) = resolve(&Live, base, *f) else { continue };
                let Some(i) = info(&Live, base, e[2]) else { continue };
                if i.frame_register != 0 && i.frame_register != RBP {
                    continue;
                }
                let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
                // SAFETY: the entry describes the mapped image, and every stack address lies inside our fake stack.
                unsafe {
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        base,
                        pc,
                        entry_at(f[0]) as *mut IMAGE_RUNTIME_FUNCTION_ENTRY,
                        &mut c.0,
                        &mut data,
                        &mut frame,
                        None,
                    );
                }
                let Some(got) = apply(ours, &window, &mut rsp, &mut rbp) else { continue };
                checked += 1;
                if (got, rsp, rbp) != (c.0.Rip, c.0.Rsp, c.0.Rbp) {
                    wrong.push(format!(
                        "{:#x}+{o:#x} of {len:#x}: ours {ours:?} rip {got:#x} rsp {:#x} rbp {rbp:#x}, Windows rip {:#x} rsp {:#x} rbp {:#x}",
                        f[0],
                        rsp.wrapping_sub(low),
                        c.0.Rip,
                        c.0.Rsp.wrapping_sub(low),
                        c.0.Rbp
                    ));
                }
            }
        }
        (checked, wrong)
    }

    #[test]
    fn the_same_frames_as_windows_in_system_libraries() {
        for name in ["ntdll.dll", "kernelbase.dll", "kernel32.dll", "ucrtbase.dll", "d3d12.dll", "dxgi.dll", "user32.dll"] {
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            // SAFETY: loads a system library into the test process.
            let Ok(m) = (unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) }) else {
                continue;
            };
            let base = m.0 as u64;
            let table = table(base);
            let (checked, wrong) = compare(base, &table, 1);
            println!("{name}: {} entries, {checked} positions, {} differ", table.len(), wrong.len());
            for w in wrong.iter().take(6) {
                println!("  {w}");
            }
            assert!(checked > 1000);
            // Some positions fall inside an instruction, where both read nonsense.
            assert!(wrong.len() * 1000 <= checked * 2, "{name}: more than 0.2 % differ");
        }
    }

    /// The same for an exe on disk that is only laid out in memory, never loaded or run:
    /// `CPU_SAMPLER_EXE=... cargo test --release -- --ignored exe_on_disk --nocapture`
    #[test]
    #[ignore = "needs CPU_SAMPLER_EXE"]
    fn the_same_frames_as_windows_in_an_exe_on_disk() {
        let raw = std::fs::read(std::env::var("CPU_SAMPLER_EXE").unwrap()).unwrap();
        let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3c);
        let sections = u16::from_le_bytes([raw[pe + 6], raw[pe + 7]]) as usize;
        let optional = u16::from_le_bytes([raw[pe + 20], raw[pe + 21]]) as usize;
        let mut image = vec![0u8; u32_at(pe + 24 + 56) + 0x10000];
        let shift = image.as_ptr().align_offset(0x10000);
        let image = &mut image[shift..];
        image[..0x1000].copy_from_slice(&raw[..0x1000]);
        for s in 0..sections {
            let h = pe + 24 + optional + s * 40;
            let (size, rva, raw_size, at) = (u32_at(h + 8), u32_at(h + 12), u32_at(h + 16), u32_at(h + 20));
            let n = size.min(raw_size);
            image[rva..rva + n].copy_from_slice(&raw[at..at + n]);
        }
        let base = image.as_ptr() as u64;
        let table = table(base);
        assert!(table.is_sorted_by_key(|f| f[0]));
        let (checked, wrong) = compare(base, &table, 1);
        println!("{} entries, {checked} positions, {} differ", table.len(), wrong.len());
        for w in wrong.iter().take(20) {
            println!("  {w}");
        }
        assert!(wrong.len() * 1000 <= checked * 2);
    }

    #[test]
    fn lookups_respect_gaps_and_ends() {
        let t = [[0x1000, 0x1010, 0], [0x1020, 0x1030, 0]];
        let f = Functions { base: 0, table: &t };
        assert_eq!(f.find(0xfff), None);
        assert_eq!(f.find(0x1000), Some(t[0]));
        assert_eq!(f.find(0x100f), Some(t[0]));
        assert_eq!(f.find(0x1010), None);
        assert_eq!(f.find(0x102f), Some(t[1]));
        assert_eq!(f.find(0x1030), None);
    }

    #[test]
    fn a_step_never_reads_outside_the_window() {
        let bytes = [0u8; 32];
        let w = Window { low: 0x1000, bytes: &bytes };
        assert_eq!(w.word(0x1018), Some(0));
        assert_eq!(w.word(0x1019), None);
        assert_eq!(w.word(0xfff), None);
        let (mut rsp, mut rbp) = (0x1000, 0);
        assert_eq!(apply(Step::Frame { ret: (From::Rsp, 32), rbp: None }, &w, &mut rsp, &mut rbp), None);
        assert_eq!(apply(Step::Frame { ret: (From::Rbp, 0x1000), rbp: None }, &w, &mut 0x1008, &mut 0), None);
        assert_eq!(rsp, 0x1000);
    }
}
