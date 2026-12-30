//! The timed calls and the recording chunks (`crate::timers` says what they are for).
//!
//! What runs inside the game here: two clock reads and four relaxed additions around a function the game was about to
//! run anyway. No lock, no allocation, nothing that can panic or fail.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicUsize, Ordering::Relaxed};

use crate::game::mem;
#[cfg(feature = "profile-session")]
use crate::game::profile;
use crate::game::probes::{now, thread_id};
use crate::timers::{All, CALLS, CHUNKS, Half, SHUTDOWN_LIMITER, TIMERS, Taken, Timer};

struct Slot {
    ticks: AtomicU32,
    main: AtomicU32,
    longest: AtomicU32,
    calls: AtomicU32,
    end: AtomicI64,
    /// The game's function.
    game: AtomicUsize,
}

static SLOTS: [Slot; TIMERS] = [const {
    Slot {
        ticks: AtomicU32::new(0),
        main: AtomicU32::new(0),
        longest: AtomicU32::new(0),
        calls: AtomicU32::new(0),
        end: AtomicI64::new(0),
        game: AtomicUsize::new(0),
    }
}; TIMERS];

/// The main thread, whose share is counted by itself.
static MAIN: AtomicU32 = AtomicU32::new(0);

fn note(slot: &Slot, from: i64) {
    let to = now();
    let ticks = (to - from).clamp(0, u32::MAX as i64) as u32;
    slot.ticks.fetch_add(ticks, Relaxed);
    slot.longest.fetch_max(ticks, Relaxed);
    slot.calls.fetch_add(1, Relaxed);
    if thread_id() == MAIN.load(Relaxed) {
        slot.main.fetch_add(ticks, Relaxed);
    }
    slot.end.store(to, Relaxed);
}

/// A timed stand-in for a game function with up to four arguments (whole numbers and pointers). All four registers are
/// handed on, whatever the function uses of them.
macro_rules! timed {
    ($name:ident, $timer:expr) => {
        unsafe extern "system" fn $name(a: usize, b: usize, c: usize, d: usize) -> usize {
            const I: usize = $timer as usize;
            let slot = &SLOTS[I];
            // SAFETY: `game` holds the address of the function this call led to (stored before the call was replaced);
            // it gets the arguments the game gave it.
            let game: unsafe extern "system" fn(usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(slot.game.load(Relaxed)) };
            let from = now();
            let r = unsafe { game(a, b, c, d) };
            note(slot, from);
            r
        }
    };
}

timed!(sync73, Timer::Sync73);
timed!(begin_wait, Timer::BeginWait);
timed!(gpu_wait, Timer::GpuWait);
timed!(begin, Timer::Begin);
timed!(end, Timer::End);
timed!(scene, Timer::Scene);
timed!(deferred, Timer::Deferred);
timed!(rt_lists, Timer::RtLists);

timed!(limiter_timed, Timer::Limiter);

/// The limiter, which a profiling session's samples know as a phase of its own.
unsafe extern "system" fn limiter(a: usize, b: usize, c: usize, d: usize) -> usize {
    #[cfg(feature = "profile-session")]
    profile::limiter_begins();
    // SAFETY: the arguments the game gave.
    let r = unsafe { limiter_timed(a, b, c, d) };
    #[cfg(feature = "profile-session")]
    profile::limiter_ended();
    r
}

/// The limiter's call in the game's shutdown loop (0x140DED4B0), which runs nowhere else.
unsafe extern "system" fn last_limiter(a: usize, b: usize, c: usize, d: usize) -> usize {
    #[cfg(feature = "profile-session")]
    profile::closing();
    // SAFETY: as above.
    unsafe { limiter(a, b, c, d) }
}

/// The present function has a fifth argument, on the stack.
unsafe extern "system" fn present(a: usize, b: usize, c: usize, d: usize, e: usize) -> usize {
    let slot = &SLOTS[Timer::Present as usize];
    // SAFETY: as in `timed!`; the fifth argument is copied from where the game put it.
    let game: unsafe extern "system" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(slot.game.load(Relaxed)) };
    let from = now();
    let r = unsafe { game(a, b, c, d, e) };
    note(slot, from);
    r
}

type Many = unsafe extern "system" fn(
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> usize;

/// Texture creation takes 16 arguments. Two more words are copied than it has: they are the caller's own stack, read
/// and handed on without a meaning.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn textures(
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
    i: usize,
    j: usize,
    k: usize,
    l: usize,
    m: usize,
    n: usize,
    o: usize,
    p: usize,
    q: usize,
    r: usize,
) -> usize {
    let slot = &SLOTS[Timer::Textures as usize];
    // SAFETY: as in `timed!`, with the stack arguments copied word by word.
    let game: Many = unsafe { std::mem::transmute(slot.game.load(Relaxed)) };
    let from = now();
    let out = unsafe { game(a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r) };
    note(slot, from);
    out
}

/// Our function for each entry of [`CALLS`]. Also stores the game's functions: call it before the first is replaced.
pub fn stand_ins(main: u32) -> Vec<usize> {
    MAIN.store(main, Relaxed);
    CALLS
        .iter()
        .map(|(t, call)| {
            SLOTS[*t as usize].game.store(mem::at(call.target as usize), Relaxed);
            match t {
                Timer::Sync73 => sync73 as *const () as usize,
                Timer::BeginWait => begin_wait as *const () as usize,
                Timer::GpuWait => gpu_wait as *const () as usize,
                Timer::Limiter if call.at == SHUTDOWN_LIMITER => last_limiter as *const () as usize,
                Timer::Limiter => limiter as *const () as usize,
                Timer::Present => present as *const () as usize,
                Timer::Begin => begin as *const () as usize,
                Timer::End => end as *const () as usize,
                Timer::Scene => scene as *const () as usize,
                Timer::Deferred => deferred as *const () as usize,
                Timer::RtLists => rt_lists as *const () as usize,
                Timer::Textures => textures as *const () as usize,
            }
        })
        .collect()
}

/// Take and clear what the finished frame left (`start`: its first tick).
pub fn take(start: i64) -> All {
    let mut out = All::default();
    for (o, s) in out.iter_mut().zip(&SLOTS) {
        let end = s.end.swap(0, Relaxed).wrapping_sub(start);
        *o = Taken {
            ticks: s.ticks.swap(0, Relaxed),
            main: s.main.swap(0, Relaxed),
            longest: s.longest.swap(0, Relaxed),
            calls: s.calls.swap(0, Relaxed),
            end: if end >= 0 { u32::try_from(end + 1).unwrap_or(0) } else { 0 },
        };
    }
    out
}

/// The game's own chunk times (0x1447F8770, one dword per chunk, written by 0x141B3F300 and its two siblings while the
/// byte 0x143C2B861 is 1), and the table that says which half records each chunk.
const CHUNK_TIMES: usize = 0x1_447F_8770;
const CHUNK_TIMING_ON: usize = 0x1_43C2_B861;
const CHUNK_TABLE: usize = 0x1_43C2_BE50;

static HALVES: [AtomicU8; CHUNKS] = [const { AtomicU8::new(0) }; CHUNKS];
static CHUNKS_KNOWN: AtomicBool = AtomicBool::new(false);
/// Recorded now / later, ticks summed over all threads.
static RECORDED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// Read the table until it is filled in (a few times a second; the log thread).
pub fn learn_chunks() {
    if CHUNKS_KNOWN.load(Relaxed) || mem::u8_at(mem::at(CHUNK_TIMING_ON)) != Some(1) {
        return;
    }
    let Some(table) = mem::read::<{ crate::timers::CHUNK_ROWS * crate::timers::CHUNK_ROW }>(mem::at(CHUNK_TABLE)) else { return };
    let Some(halves) = crate::timers::chunk_halves(&table) else { return };
    for (to, half) in HALVES.iter().zip(halves) {
        to.store(if half == Half::Now { 1 } else { 2 }, Relaxed);
    }
    CHUNKS_KNOWN.store(true, Relaxed);
}

/// Once a frame on the main thread, right after the frame start has waited for the render thread: nothing is being
/// recorded then. One guarded read of 428 bytes.
pub fn read_chunks() {
    if !CHUNKS_KNOWN.load(Relaxed) {
        return;
    }
    let Some(b) = mem::read::<{ CHUNKS * 4 }>(mem::at(CHUNK_TIMES)) else { return };
    let mut sums = [0u32; 2];
    for (four, half) in b.as_chunks::<4>().0.iter().zip(&HALVES) {
        let ticks = u32::from_le_bytes(*four);
        // A chunk of over a second is no time (one that never ran reads 0).
        if let Some(sum) = sums.get_mut((half.load(Relaxed) as usize).wrapping_sub(1))
            && ticks < 10_000_000
        {
            *sum = sum.saturating_add(ticks);
        }
    }
    for (to, sum) in RECORDED.iter().zip(sums) {
        to.store(sum, Relaxed);
    }
}

pub fn recorded() -> [u32; 2] {
    [RECORDED[0].load(Relaxed), RECORDED[1].load(Relaxed)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_hands_everything_on_and_counts() {
        unsafe extern "system" fn game4(a: usize, b: usize, c: usize, d: usize) -> usize {
            std::thread::sleep(std::time::Duration::from_millis(2));
            a * 1000 + b * 100 + c * 10 + d
        }
        unsafe extern "system" fn game5(a: usize, b: usize, c: usize, d: usize, e: usize) -> usize {
            a * 10_000 + b * 1000 + c * 100 + d * 10 + e
        }
        #[allow(clippy::too_many_arguments)]
        unsafe extern "system" fn game16(
            a: usize,
            _: usize,
            _: usize,
            d: usize,
            e: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            _: usize,
            o: usize,
            p: usize,
        ) -> usize {
            a * 10_000 + d * 1000 + e * 100 + o * 10 + p
        }
        stand_ins(thread_id());
        for (t, f) in [
            (Timer::Sync73, game4 as *const () as usize),
            (Timer::Present, game5 as *const () as usize),
            (Timer::Textures, game16 as *const () as usize),
        ] {
            SLOTS[t as usize].game.store(f, Relaxed);
        }
        let start = now();
        // SAFETY: the functions above.
        unsafe {
            assert_eq!(sync73(1, 2, 3, 4), 1234);
            assert_eq!(sync73(4, 3, 2, 1), 4321);
            assert_eq!(present(1, 2, 3, 4, 5), 12345);
            // The caller of the real function knows of 16 arguments only.
            type Real = unsafe extern "system" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
            let as_the_game_calls: Real = std::mem::transmute(textures as *const ());
            assert_eq!(as_the_game_calls(1, 0, 0, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 5), 12345);
        }
        let t = take(start);
        let s = t[Timer::Sync73 as usize];
        assert_eq!((s.calls, t[Timer::Present as usize].calls, t[Timer::Textures as usize].calls), (2, 1, 1));
        assert!(s.ticks >= s.longest && s.longest >= 10_000 && s.main == s.ticks && s.end > s.ticks);
        assert_eq!(take(start), All::default(), "taken once");
    }
}
