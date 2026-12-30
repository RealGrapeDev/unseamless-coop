//! The probe tasks: one tiny recurring task per task group, storing a time stamp and its thread. No locks, no
//! allocation. Two of them read a little of the game: the graphics steps in the first second (see [`Place`]), and the
//! one before the picture the game's own recording times.
//!
//! Registration is the SDK's own (`CSTaskImp::run_recurring`); the group table refuses a group that does not exist.
//! It is permanent: the DLL must stay loaded, and nothing here may unwind into the game.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use eldenring::cs::{CSTaskGroupIndex, CSTaskImp};
use eldenring::fd4::FD4TaskData;
use fromsoftware_shared::SharedTaskImpExt;
use windows::Win32::System::Performance::QueryPerformanceCounter;
use windows::Win32::System::Threading::GetCurrentThreadId;

use crate::frame::{self, FRAME_BEGIN, GROUPS, Place, Raw, SCENE_DRAW};
#[cfg(feature = "profile-session")]
use crate::game::profile;
use crate::game::{mem, timers};
use crate::report::PLACE_GROUPS;

static AT: [AtomicI64; GROUPS] = [const { AtomicI64::new(0) }; GROUPS];
static THREAD: [AtomicU32; GROUPS] = [const { AtomicU32::new(0) }; GROUPS];

/// Where the probes run in their group: 0 unknown, 1 end, 2 start.
static PLACE: AtomicU8 = AtomicU8::new(0);
/// The renderer's frame counter as the three probes around DrawBegin see it, while [`PLACE_WANTED`].
static PLACE_WANTED: AtomicBool = AtomicBool::new(false);
static COUNTER_AT: AtomicUsize = AtomicUsize::new(0);
static COUNTER: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub fn now() -> i64 {
    let mut t = 0i64;
    // SAFETY: a valid out pointer; the call cannot fail on any supported Windows.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

pub fn thread_id() -> u32 {
    // SAFETY: no arguments, no failure.
    unsafe { GetCurrentThreadId() }
}

fn stamp(group: usize) {
    let (Some(at), Some(thread)) = (AT.get(group), THREAD.get(group)) else { return };
    at.store(now(), Relaxed);
    let id = thread_id();
    thread.store(id, Relaxed);
    #[cfg(feature = "profile-session")]
    profile::stamped(group, id);
    if group == SCENE_DRAW {
        timers::read_chunks();
    }
    if PLACE_WANTED.load(Relaxed)
        && let Some(i) = PLACE_GROUPS.iter().position(|g| *g == group)
        && let Some(n) = mem::i64_at(COUNTER_AT.load(Relaxed))
    {
        COUNTER[i].store(n as u64, Relaxed);
    }
}

/// The SDK's name of a group.
pub fn names() -> Vec<String> {
    (0..GROUPS).map(|g| group(g).map_or_else(|| "?".into(), |g| format!("{g:?}"))).collect()
}

const _: () = assert!(CSTaskGroupIndex::FrameEnd as usize == frame::FRAME_END && GROUPS == frame::FRAME_END + 1);

fn group(g: usize) -> Option<CSTaskGroupIndex> {
    // SAFETY: the enum is `repr(u32)` and numbers its variants from FrameBegin = 0 to FrameEnd without a gap
    // (the assert above holds its last value).
    (g < GROUPS).then(|| unsafe { std::mem::transmute::<u32, CSTaskGroupIndex>(g as u32) })
}

/// A probe in every group but the first, which belongs to the frame-begin task.
pub fn register(tasks: &CSTaskImp) {
    for g in (0..GROUPS).filter(|g| *g != FRAME_BEGIN) {
        let Some(group) = group(g) else { continue };
        // `stamp` and what it calls have nothing that can panic, so no catch is needed at this boundary.
        std::mem::forget(tasks.run_recurring(move |_: &FD4TaskData| stamp(g), group));
    }
}

/// Take the finished frame's stamps into `raw` (whose `start` is set) and clear them.
pub fn take(raw: &mut Raw) {
    for (g, (at, thread)) in AT.iter().zip(&THREAD).enumerate() {
        let t = at.swap(0, Relaxed);
        let since = t.wrapping_sub(raw.start);
        raw.at[g] = if t != 0 && since >= 0 { u32::try_from(since + 1).unwrap_or(0) } else { 0 };
        raw.thread[g] = thread.load(Relaxed);
    }
}

pub fn last_end() -> i64 {
    AT[frame::FRAME_END].load(Relaxed)
}

pub fn place() -> Place {
    match PLACE.load(Relaxed) {
        1 => Place::End,
        2 => Place::Start,
        _ => Place::Unknown,
    }
}

/// Asks the three probes for the frame counter and decides after 60 frames that agree.
#[derive(Default)]
pub struct Placing {
    agree: u32,
    last: Place,
    tries: u32,
}

impl Placing {
    /// Once a frame until it returns a verdict.
    pub fn step(&mut self, counter: Option<usize>) -> Option<Place> {
        let counter = counter?;
        if self.tries == 0 {
            COUNTER_AT.store(counter, Relaxed);
            PLACE_WANTED.store(true, Relaxed);
        }
        self.tries += 1;
        let [a, b, c] = [0, 1, 2].map(|i| COUNTER[i].swap(0, Relaxed));
        let seen = if a == 0 || b == 0 || c == 0 { Place::Unknown } else { frame::place_of(a, b, c) };
        self.agree = if seen == self.last && seen != Place::Unknown { self.agree + 1 } else { 0 };
        self.last = seen;
        if self.agree < 60 && self.tries < 3_600 {
            return None;
        }
        PLACE_WANTED.store(false, Relaxed);
        let verdict = if self.agree >= 60 { seen } else { Place::Unknown };
        PLACE.store(match verdict { Place::End => 1, Place::Start => 2, Place::Unknown => 0 }, Relaxed);
        Some(verdict)
    }
}

/// The cost of one probe body in nanoseconds (the game's own call to it is not in this).
pub fn cost() -> f64 {
    const N: u32 = 20_000;
    let spare = GROUPS - 2;
    let start = std::time::Instant::now();
    for _ in 0..N {
        std::hint::black_box(&AT[spare]).store(now(), Relaxed);
        std::hint::black_box(&THREAD[spare]).store(thread_id(), Relaxed);
    }
    let ns = start.elapsed().as_nanos() as f64 / N as f64;
    AT[spare].store(0, Relaxed);
    ns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_has_a_name_and_the_borders_are_the_steps_we_mean() {
        let names = names();
        assert_eq!(names.len(), GROUPS);
        assert!(!names.contains(&"?".to_string()));
        for (g, want) in [
            (0x00, "FrameBegin"),
            (0x2F, "REMOTEMAN"),
            (0x52, "ChrIns_RagdollSafe"),
            (0x63, "HavokWorldUpdate_Post"),
            (0x5E, "LocationUpdate_PostCloth_Post"),
            (0x7A, "DmgMan_Post"),
            (0x98, "DbgDispStep"),
            (0x99, "DrawStep"),
            (0x9A, "DrawBegin"),
            (0x9C, "AdhocDraw"),
            (0x9D, "DrawEnd"),
            (0xA8, "FrameEnd"),
        ] {
            assert_eq!(names[g], want);
        }
    }

    #[test]
    fn stamps_are_taken_once() {
        let mut raw = Raw { start: now(), ..Raw::default() };
        stamp(5);
        stamp(GROUPS + 1);
        take(&mut raw);
        assert!(raw.at[5] > 0 && raw.thread[5] == thread_id());
        take(&mut raw);
        assert_eq!(raw.at[5], 0);
        assert!(cost() < 5_000.0);
    }
}
