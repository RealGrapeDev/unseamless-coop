//! The cheap memory question: are these bytes readable right now?
//!
//! `VirtualQuery` (door_watch.rs) walks the whole run of equal pages an address lies in to find the run's end. The game's
//! heaps are runs of 0.9 to 1.6 GB, so one question took 5 to 35 ms on the asking thread: most of the partner's frames
//! over 50 ms in the logs of 2026-12-10. `QueryWorkingSetEx` looks at one page: about 2 microseconds whatever the size
//! of the run (measured with a 1.5 GB run, test `cost`). It changes nothing: no page is brought in and no guard page is
//! used up, which a trial read could do.
//!
//! It only ever says yes. A page that is not in memory at the moment (never touched, paged out, free, a guard page)
//! gets no answer here and goes the old way, so an address the old question refused is still refused.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use windows::Win32::System::ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
use windows::Win32::System::Threading::GetCurrentProcess;

const PAGE: usize = 0x1000;
/// More pages than this in one question go the old way.
const PAGES_MAX: usize = 32;
/// How long a yes is kept, the same second door_watch keeps its regions.
const KEEP_MS: u64 = 1_000;

/// The pages that were readable a moment ago, by the low bits of their number: (page number << 28) | milliseconds. One
/// word per page, so a reader never sees half an entry.
const KEPT: usize = 2048;
static PAGES: [AtomicU64; KEPT] = [const { AtomicU64::new(0) }; KEPT];
const TIME_BITS: u32 = 28;
const TIME_MASK: u64 = (1 << TIME_BITS) - 1;

/// Questions asked here, the nanoseconds they took, and those left to the old way.
static ASKED: AtomicU64 = AtomicU64::new(0);
static NANOS: AtomicU64 = AtomicU64::new(0);
static LEFT: AtomicU64 = AtomicU64::new(0);
/// The next count of questions that gets a line.
static NEXT_LINE: AtomicU64 = AtomicU64::new(1_000);

fn entry(page: usize, ms: u64) -> u64 {
    (page as u64) << TIME_BITS | (ms & TIME_MASK)
}

/// Whether an entry says `page` was readable less than [`KEEP_MS`] before `ms` (pure). The time wraps after 3 days.
fn fresh(kept: u64, page: usize, ms: u64) -> bool {
    kept >> TIME_BITS == page as u64 && page != 0 && (ms.wrapping_sub(kept) & TIME_MASK) < KEEP_MS
}

/// The answer's flags (pure): bit 0 in memory, bits 4 to 14 the protection.
fn readable_page(flags: usize) -> bool {
    const NO_ACCESS: usize = 0x01;
    const GUARD: usize = 0x100;
    let protection = flags >> 4 & 0x7FF;
    flags & 1 != 0 && protection != 0 && protection & (NO_ACCESS | GUARD) == 0
}

/// `true`: every byte of `addr..addr + len` is readable now, or was within the last second. `false`: not known here.
pub(crate) fn resident(addr: usize, len: usize) -> bool {
    if addr < 0x1_0000 {
        return false;
    }
    let Some(last) = addr.checked_add(len.max(1) - 1) else { return false };
    let (first, last) = (addr / PAGE, last / PAGE);
    let count = last - first + 1;
    if last >> (64 - TIME_BITS) != 0 || count > PAGES_MAX {
        return false;
    }
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let from = Instant::now();
    let ms = from.saturating_duration_since(*EPOCH.get_or_init(Instant::now)).as_millis() as u64;
    let kept = |page: usize| fresh(PAGES[page % KEPT].load(Relaxed), page, ms);
    if (first..=last).all(kept) {
        return true;
    }
    let mut ask = [PSAPI_WORKING_SET_EX_INFORMATION::default(); PAGES_MAX];
    for (a, page) in ask.iter_mut().zip(first..=last) {
        a.VirtualAddress = (page * PAGE) as *mut _;
    }
    // SAFETY: `ask` is a writable array of at least `count` entries; the addresses in it are only looked up.
    let answered = unsafe {
        let size = size_of::<PSAPI_WORKING_SET_EX_INFORMATION>() * count;
        K32QueryWorkingSetEx(GetCurrentProcess(), ask.as_mut_ptr().cast(), size as u32).as_bool()
    };
    // SAFETY: every bit pattern is a valid flags word.
    let yes = answered && ask[..count].iter().all(|a| readable_page(unsafe { a.VirtualAttributes.Flags }));
    if yes {
        (first..=last).for_each(|page| PAGES[page % KEPT].store(entry(page, ms), Relaxed));
    } else {
        LEFT.fetch_add(1, Relaxed);
    }
    let nanos = NANOS.fetch_add(from.elapsed().as_nanos() as u64, Relaxed);
    let asked = ASKED.fetch_add(1, Relaxed) + 1;
    let line = NEXT_LINE.load(Relaxed);
    if asked >= line && NEXT_LINE.compare_exchange(line, line * 4, Relaxed, Relaxed).is_ok() {
        log::info!(
            "mem_ask: {asked} memory questions answered page by page in {:.1} ms ({:.1} us each), {} of them left to the slow question",
            nanos as f64 / 1e6,
            nanos as f64 / 1e3 / asked as f64,
            LEFT.load(Relaxed)
        );
    }
    yes
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_GUARD, PAGE_NOACCESS, PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc,
        VirtualFree, VirtualProtect,
    };

    /// `pages` fresh pages of our own, touched.
    fn pages(pages: usize) -> usize {
        // SAFETY: new private memory of this test.
        unsafe {
            let at = VirtualAlloc(None, pages * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(at, 0);
            (0..pages).for_each(|i| ((at + i * PAGE) as *mut u8).write_volatile(1));
            at
        }
    }

    fn protect(at: usize, how: PAGE_PROTECTION_FLAGS) {
        let mut old = PAGE_PROTECTION_FLAGS::default();
        // SAFETY: a page of this test.
        unsafe { VirtualProtect(at as *const _, PAGE, how, &mut old) }.unwrap();
    }

    #[test]
    fn readable_memory_says_yes() {
        let on_stack = 5u64;
        assert!(resident(&raw const on_stack as usize, 8));
        assert!(resident(pages as *const () as usize, 4), "code");
        let at = pages(4);
        assert!(resident(at, 4 * PAGE) && resident(at + PAGE - 4, 8) && resident(at, 0));
        let at = pages(1);
        protect(at, PAGE_READONLY);
        assert!(resident(at, 16));
    }

    #[test]
    fn anything_else_is_left_to_the_old_question() {
        assert!(!resident(0, 8) && !resident(0x1000, 8) && !resident(0xDEAD_BEEF_0000, 8));
        assert!(!resident(usize::MAX - 3, 8) && !resident(0x7FFF_FFFF_F000, 8) && !resident(0xFFFF_8000_0000_0000, 8));
        let at = pages(3);
        protect(at + PAGE, PAGE_NOACCESS);
        protect(at + 2 * PAGE, PAGE_READWRITE | PAGE_GUARD);
        assert!(resident(at, PAGE) && !resident(at, PAGE + 1) && !resident(at + PAGE, 1) && !resident(at + 2 * PAGE, 1));
        // The guard page is still one: asking did not use it up.
        let mut info = windows::Win32::System::Memory::MEMORY_BASIC_INFORMATION::default();
        // SAFETY: fills our struct.
        unsafe { windows::Win32::System::Memory::VirtualQuery(Some((at + 2 * PAGE) as *const _), &mut info, size_of_val(&info)) };
        assert_eq!(info.Protect, PAGE_READWRITE | PAGE_GUARD);
        // Given back to Windows (a page never asked about before, so nothing is kept).
        let gone = pages(1);
        // SAFETY: this test's own memory, not used again.
        unsafe { VirtualFree(gone as *mut _, 0, MEM_RELEASE) }.unwrap();
        assert!(!resident(gone, 8));
        assert!(!resident(pages(1), PAGES_MAX * PAGE + 1), "too long for one question");
    }

    #[test]
    fn a_kept_page_runs_out() {
        let e = entry(0x1_2345, 500);
        assert!(fresh(e, 0x1_2345, 500) && fresh(e, 0x1_2345, 1_499));
        assert!(!fresh(e, 0x1_2345, 1_500) && !fresh(e, 0x1_2346, 500) && !fresh(0, 0, 0));
        let late = entry(7, TIME_MASK);
        assert!(fresh(late, 7, TIME_MASK + 10), "over the wrap");
    }

    #[test]
    fn the_flags_are_read_as_documented() {
        let flags = |valid: usize, protection: usize| valid | protection << 4;
        assert!(readable_page(flags(1, 0x04)) && readable_page(flags(1, 0x20)));
        assert!(!readable_page(flags(0, 0x04)) && !readable_page(flags(1, 0)));
        assert!(!readable_page(flags(1, 0x01)) && !readable_page(flags(1, 0x104)));
    }

    /// `cargo test -p unseamless-coop -- --ignored --nocapture mem_ask`
    #[test]
    #[ignore = "a measurement with 1.5 GB"]
    fn cost() {
        const SIZE: usize = 1536 << 20;
        let at = pages(SIZE / PAGE);
        let each = |n: u32, f: &dyn Fn(usize)| {
            let from = Instant::now();
            (0..n).for_each(|i| f(i as usize));
            from.elapsed().as_secs_f64() * 1e6 / n as f64
        };
        let new = each(2_000, &|i| assert!(resident(at + (i + KEPT) * PAGE, 8)));
        let again = each(100_000, &|_| assert!(resident(at + 100 * PAGE, 8)));
        let old = each(20, &|i| {
            let mut info = windows::Win32::System::Memory::MEMORY_BASIC_INFORMATION::default();
            // SAFETY: fills our struct.
            unsafe { windows::Win32::System::Memory::VirtualQuery(Some((at + i * PAGE) as *const _), &mut info, size_of_val(&info)) };
        });
        println!("one page: {new:.2} us; the same page again: {again:.3} us; VirtualQuery: {old:.0} us");
    }
}
