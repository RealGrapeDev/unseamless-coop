//! The one way this crate changes game code: the four target bytes of a 5-byte call are replaced so that it leads to a
//! function of ours, which runs the game's own function. Nothing is moved or cut out; undoing puts four bytes back.
//!
//! - The five bytes must be exactly the game's. Anything else (ERSS and other tools change game code too) means nothing
//!   is written and the log says whose module the bytes lead to.
//! - The four bytes are swapped with one locked instruction that writes only over the bytes it expects, and they lie in
//!   one cache line ([`sites::in_one_line`]), so a processor running that code sees the old call or the new one.
//! - A call reaches 2 GB: the steps to our functions lie in one small page near the game's image, filled once and
//!   then made read-and-run only.

use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::game::{compare, mem};
use crate::sites::{self, Call};

/// A replaced call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patch {
    /// Where the five bytes are in this process.
    pub at: usize,
    pub old: [u8; 4],
    pub new: [u8; 4],
}

/// Everything in place now, for the comparison with the file on disk. Held over the change of the code and the entry
/// here together, and over the comparison's reading: it must never see one without the other, or our own call would be
/// taken for another tool's. Only the frame start (when a call is placed or undone) and the log thread take it.
static PLACED: Mutex<Vec<Patch>> = Mutex::new(Vec::new());

fn placed() -> MutexGuard<'static, Vec<Patch>> {
    PLACED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The steps to our functions: `jmp [rip]` with the address behind it, 16 bytes each.
pub struct Steps {
    page: usize,
    count: usize,
}

const STEP: usize = 16;
const PAGE: usize = 0x1000;
/// Windows hands out memory in pieces of 64 KB.
const PIECE: usize = 0x1_0000;

impl Steps {
    /// One page within reach of the whole image at `base` (`size` bytes long), holding a step to each function.
    pub fn new(base: usize, size: usize, to: &[usize]) -> Option<Self> {
        if to.len() * STEP > PAGE {
            return None;
        }
        // Free places behind the image first, then before it, at most 1 GB away. An address that is taken fails at once.
        let after = (base + size).next_multiple_of(PIECE);
        let before = base & !(PIECE - 1);
        let near = (0..0x4000).map(|i| after + i * PIECE).chain((1..0x4000).filter_map(|i| before.checked_sub(i * PIECE)));
        for hint in near {
            // SAFETY: a new private page of our own at a place Windows says is free; nothing existing is touched.
            let page = unsafe { VirtualAlloc(Some(hint as *const c_void), PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
            if page == 0 {
                continue;
            }
            let mut old = PAGE_PROTECTION_FLAGS::default();
            // SAFETY: the page is ours, writable and large enough (checked above); it is made runnable only after it is
            // filled, and never written again.
            let ready = unsafe {
                for (i, f) in to.iter().enumerate() {
                    let step = (page + i * STEP) as *mut u8;
                    step.copy_from_nonoverlapping([0xFF, 0x25, 0, 0, 0, 0].as_ptr(), 6);
                    step.add(6).copy_from_nonoverlapping(f.to_le_bytes().as_ptr(), 8);
                }
                VirtualProtect(page as *const c_void, PAGE, PAGE_EXECUTE_READ, &mut old).is_ok()
                    && FlushInstructionCache(GetCurrentProcess(), Some(page as *const c_void), PAGE).is_ok()
            };
            return ready.then_some(Self { page, count: to.len() });
        }
        None
    }

    fn at(&self, index: usize) -> Option<usize> {
        (index < self.count).then_some(self.page + index * STEP)
    }
}

/// Lead `call` to the step `index`. The error says why nothing was written.
///
/// # Safety
/// The function behind the step takes the arguments of the call's own target, runs it exactly once with them and
/// returns its result. It stays loaded for the life of the process.
pub unsafe fn place(call: &Call, steps: &Steps, index: usize) -> Result<Patch, String> {
    // SAFETY: the caller's contract.
    unsafe { place_at(mem::at(call.at as usize), call.bytes(), steps, index) }
}

/// As [`place`], for the five bytes `game` at `at` in this process.
unsafe fn place_at(at: usize, game: [u8; 5], steps: &Steps, index: usize) -> Result<Patch, String> {
    let seen = mem::read::<5>(at).ok_or("not readable")?;
    if seen != game {
        let to = compare::follow(at as u64).unwrap_or_else(|| "no jump there".into());
        return Err(format!("holds {seen:02x?} instead of {game:02x?}, {to}"));
    }
    if !sites::in_one_line(at as u64) {
        return Err("its bytes cross a cache line".into());
    }
    let step = steps.at(index).ok_or("no step for it")?;
    let new = sites::relative(at as u64, step as u64).ok_or("our page is too far away")?;
    let patch = Patch { at, old: [game[1], game[2], game[3], game[4]], new };
    let mut placed = placed();
    // Room first: nothing may fail between the change and its entry.
    placed.reserve(1);
    if !swap(at + 1, patch.old, new) {
        return Err("another tool wrote there at the same moment, or the page could not be opened".into());
    }
    placed.push(patch);
    Ok(patch)
}

/// Is the call still the one we wrote? The game repairs some of its code by itself, and other tools may come later.
pub fn holds(patch: &Patch) -> bool {
    mem::read::<4>(patch.at + 1) == Some(patch.new)
}

/// Put the game's bytes back; `false` when they are not ours any more (another tool changed them since: left alone).
pub fn undo(patch: &Patch) -> bool {
    let mut placed = placed();
    let done = swap(patch.at + 1, patch.new, patch.old);
    if done {
        placed.retain(|p| p != patch);
    }
    done
}

/// Read the code at `at` as it would be without our own changes; `false` when it cannot be read.
pub fn read_without_ours(at: usize, live: &mut [u8]) -> bool {
    let placed = placed();
    if !mem::bytes(at, live) {
        return false;
    }
    for p in placed.iter() {
        let Some(o) = (p.at + 1).checked_sub(at) else { continue };
        if let Some(b) = live.get_mut(o..o + 4)
            && *b == p.new
        {
            b.copy_from_slice(&p.old);
        }
    }
    true
}

/// Swap four code bytes if they are `from`, at once for every processor.
fn swap(at: usize, from: [u8; 4], to: [u8; 4]) -> bool {
    let mut old = PAGE_PROTECTION_FLAGS::default();
    let page = at as *const c_void;
    // SAFETY: the bytes were just read as the call they are, so the page is mapped code. It stays runnable while it is
    // writable, and its protection goes back afterwards. The locked exchange writes only over `from`.
    unsafe {
        if VirtualProtect(page, 4, PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            return false;
        }
        let expected = u32::from_le_bytes(from);
        let mut seen = expected;
        // A plain atomic asks for an aligned address, which code does not have; the locked instruction does not.
        std::arch::asm!(
            "lock cmpxchg dword ptr [{at}], {to:e}",
            at = in(reg) at,
            to = in(reg) u32::from_le_bytes(to),
            inout("eax") seen,
            options(nostack),
        );
        let mut mine = PAGE_PROTECTION_FLAGS::default();
        let _ = VirtualProtect(page, 4, old, &mut mine);
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(page), 4);
        seen == expected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static GAME: AtomicUsize = AtomicUsize::new(0);
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn ours(a: usize, b: usize, c: usize, d: usize) -> usize {
        CALLS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the test code below: adds its first two arguments.
        let game: unsafe extern "system" fn(usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(GAME.load(Ordering::Relaxed)) };
        unsafe { game(a, b, c, d) }
    }

    /// A small "game": a function that calls another one which adds rcx and rdx.
    fn game() -> (usize, [u8; 5]) {
        // SAFETY: a page of this test's own, filled before it is made runnable.
        unsafe {
            let page = VirtualAlloc(None, PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            let caller = [0x48u8, 0x83, 0xEC, 0x28, 0xE8, 0x37, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3];
            let callee = [0x48u8, 0x8D, 0x04, 0x11, 0xC3];
            (page as *mut u8).copy_from_nonoverlapping(caller.as_ptr(), caller.len());
            ((page + 0x40) as *mut u8).copy_from_nonoverlapping(callee.as_ptr(), callee.len());
            let mut old = PAGE_PROTECTION_FLAGS::default();
            VirtualProtect(page as *const c_void, PAGE, PAGE_EXECUTE_READ, &mut old).unwrap();
            (page, [0xE8, 0x37, 0, 0, 0])
        }
    }

    #[test]
    fn a_call_is_led_through_ours_and_back() {
        let (page, bytes) = game();
        GAME.store(page + 0x40, Ordering::Relaxed);
        // SAFETY: the code written above.
        let run: unsafe extern "system" fn(usize, usize) -> usize = unsafe { std::mem::transmute(page) };
        let steps = Steps::new(page, PAGE, &[ours as *const () as usize]).unwrap();
        // SAFETY: `ours` keeps the contract.
        unsafe {
            assert_eq!(run(2, 3), 5);
            assert!(place_at(page + 4, [0xE8, 0x38, 0, 0, 0], &steps, 0).unwrap_err().starts_with("holds"));
            assert!(place_at(page + 4, bytes, &steps, 1).is_err());
            assert_eq!((run(2, 3), CALLS.load(Ordering::Relaxed)), (5, 0));
            let p = place_at(page + 4, bytes, &steps, 0).unwrap();
            assert_eq!((run(20, 3), CALLS.load(Ordering::Relaxed)), (23, 1));
            assert!(place_at(page + 4, bytes, &steps, 0).is_err(), "not vanilla any more");
            // The comparison with the disk does not see our own change.
            let mut live = mem::read::<16>(page).unwrap();
            assert_ne!(live[4..9], bytes);
            assert!(read_without_ours(page, &mut live));
            assert_eq!(live[4..9], bytes);
            assert!(undo(&p) && !undo(&p));
            assert_eq!(mem::read::<5>(page + 4), Some(bytes));
            assert_eq!((run(2, 3), CALLS.load(Ordering::Relaxed)), (5, 1));
        }
    }

    #[test]
    fn a_call_can_change_while_other_threads_run_it() {
        let (page, bytes) = game();
        static ADD: AtomicUsize = AtomicUsize::new(0);
        ADD.store(page + 0x40, Ordering::Relaxed);
        unsafe extern "system" fn through(a: usize, b: usize, c: usize, d: usize) -> usize {
            // SAFETY: the test's own adding function.
            let game: unsafe extern "system" fn(usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(ADD.load(Ordering::Relaxed)) };
            unsafe { game(a, b, c, d) }
        }
        let steps = Steps::new(page, PAGE, &[through as *const () as usize]).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    // SAFETY: the code written by `game`, changed only by whole calls.
                    let run: unsafe extern "system" fn(usize, usize) -> usize = unsafe { std::mem::transmute(page) };
                    let mut i = 0usize;
                    while !stop.load(Ordering::Relaxed) {
                        i += 1;
                        assert_eq!(unsafe { run(i, 7) }, i + 7);
                    }
                });
            }
            // The comparison with the disk runs at the same time and never sees a call of ours as a change.
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let mut live = [0u8; 16];
                    assert!(read_without_ours(page, &mut live));
                    assert_eq!(live[4..9], bytes);
                }
            });
            for _ in 0..2_000 {
                // SAFETY: `through` keeps the contract.
                let p = unsafe { place_at(page + 4, bytes, &steps, 0) }.unwrap();
                assert!(undo(&p));
            }
            stop.store(true, Ordering::Relaxed);
        });
    }
}
