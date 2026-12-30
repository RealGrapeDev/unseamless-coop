//! R3, the overlapped ray-tracing updates (game side; the rule and why it is right are in `crate::overlap`).
//!
//! Two calls of the game lead here. The loop call (0x141AB1175) runs once per ray-tracing job with that job's own
//! command list: it takes one of our lists, runs the game's loop, and records one full barrier if any update is still
//! unwaited. The update call (0x141AC334D) runs inside that loop on the same thread: it records the update through the
//! game's own function (0x141BF0390) with scratch memory of our own and leaves the barrier out. A command list that did
//! not come through the loop call always goes the game's way.
//!
//! No Direct3D call is made here: barriers, updates and buffers all go through the game's wrappers, so a tool that
//! stands in for the Direct3D objects sees ordinary, legal calls. No lock and no allocation in a job; the scratch
//! buffers are made at the frame start on the main thread, two a frame, by the game's own creator with the description
//! the game uses for its own scratch buffer. They stay for the life of the process.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

use crate::game::mem;
use crate::overlap::{How, LISTS, List, SLOT_BYTES, SLOTS, Why};
use crate::sites::{LOOP, UPDATE};

/// Barriers: (command list, count, descriptions of 32 bytes; byte 0 the kind, 2 = UAV; +8 the resource, null = all).
const BARRIER: usize = 0x1_41E9_0200;
/// Records one update: (shape, job context, scratch buffer) -> done.
const RECORD: usize = 0x1_41BF_0390;
/// Makes a buffer: (device, out, description, 0, 0, 0, options) -> 0 when it worked.
const CREATE: usize = 0x1_419F_22A0;
const GRAPHICS: usize = 0x1_447F_6400;

/// Updates go the overlapped way.
static ON: AtomicBool = AtomicBool::new(false);
/// Taken back for a block of the on/off comparison.
static PAUSED: AtomicBool = AtomicBool::new(false);

struct Lane {
    /// The job context it belongs to right now; 0: free.
    owner: AtomicUsize,
    list: UnsafeCell<List>,
    /// The scratch buffers, by slot; 0: not made yet.
    buffers: [AtomicUsize; SLOTS],
    /// Slots that were asked for so far.
    wanted: AtomicUsize,
}

// SAFETY: `list` is only touched by the thread that owns the lane (it swapped `owner` from 0 to its own context and
// stores 0 when it is done; the acquire/release pair hands the list over), and by nobody else.
unsafe impl Sync for Lane {}

static LANES: [Lane; LISTS] = [const {
    Lane {
        owner: AtomicUsize::new(0),
        list: UnsafeCell::new(List::EMPTY),
        buffers: [const { AtomicUsize::new(0) }; SLOTS],
        wanted: AtomicUsize::new(0),
    }
}; LISTS];

/// What happened since the last look, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub overlapped: u32,
    pub barriers: u32,
    /// The game's way: switched off, first builds, too large, no buffer yet.
    pub off: u32,
    pub first: u32,
    pub large: u32,
    pub waiting: u32,
    pub no_lane: u32,
}

static OVERLAPPED: AtomicU32 = AtomicU32::new(0);
static BARRIERS: AtomicU32 = AtomicU32::new(0);
static OFF: AtomicU32 = AtomicU32::new(0);
static FIRST: AtomicU32 = AtomicU32::new(0);
static LARGE: AtomicU32 = AtomicU32::new(0);
static WAITING: AtomicU32 = AtomicU32::new(0);
static NO_LANE: AtomicU32 = AtomicU32::new(0);

/// Every update since the start, whichever way it went.
static ALL: AtomicU32 = AtomicU32::new(0);

/// Moves while the game updates ray-tracing shapes at all (it does not with ray tracing off).
pub fn all() -> u32 {
    ALL.load(Relaxed)
}

pub fn counts() -> Counts {
    let take = |c: &AtomicU32| c.swap(0, Relaxed);
    Counts {
        overlapped: take(&OVERLAPPED),
        barriers: take(&BARRIERS),
        off: take(&OFF),
        first: take(&FIRST),
        large: take(&LARGE),
        waiting: take(&WAITING),
        no_lane: take(&NO_LANE),
    }
}

/// The functions the two calls are led to, in the order of [`crate::sites::LOOP`], [`crate::sites::UPDATE`].
pub fn stand_ins() -> [usize; 2] {
    [run_loop as *const () as usize, update as *const () as usize]
}

pub fn switch(on: bool) {
    ON.store(on, Relaxed);
}

/// From the log thread, at any time: a job looks once, when it takes its list, and goes that way to its end.
pub fn pause(paused: bool) {
    PAUSED.store(paused, Relaxed);
}

/// In place and wanted, paused or not.
pub fn switched() -> bool {
    ON.load(Relaxed)
}

fn active() -> bool {
    ON.load(Relaxed) && !PAUSED.load(Relaxed)
}

type Two = unsafe extern "system" fn(usize, usize) -> u8;
type Four = unsafe extern "system" fn(usize, usize, usize, usize) -> usize;

/// Record one barrier on everything this context wrote.
///
/// # Safety
/// `context` is the open job context of the calling thread, with its command list at +8.
unsafe fn barrier(context: usize) {
    // SAFETY: the game's own barrier wrapper; it copies the description before it returns.
    unsafe {
        let commands = *((context + 8) as *const usize);
        if commands == 0 {
            return;
        }
        let description: [u64; 4] = [2, 0, 0, 0];
        let f: unsafe extern "system" fn(usize, u32, *const u64) = std::mem::transmute(mem::at(BARRIER));
        f(commands, 1, description.as_ptr());
    }
    BARRIERS.fetch_add(1, Relaxed);
}

/// In place of the game's object loop: (job, scene, the job's context pointer, the shared counter).
unsafe extern "system" fn run_loop(job: usize, scene: usize, context: usize, counter: usize) -> usize {
    // SAFETY: the game's own loop with its own arguments.
    let game: Four = unsafe { std::mem::transmute(mem::at(LOOP.target as usize)) };
    // SAFETY: the third argument points to the job's local that holds its context; the loop itself reads it for every
    // object, and the job has checked that it is not null.
    let own = unsafe { *(context as *const usize) };
    let lane = if active() && own != 0 { LANES.iter().find(|l| l.owner.compare_exchange(0, own, Acquire, Relaxed).is_ok()) } else { None };
    // SAFETY: as above.
    let r = unsafe { game(job, scene, context, counter) };
    if let Some(lane) = lane {
        // SAFETY: this thread owns the lane until the store below; the context is still open (the job submits it after
        // this call returns).
        unsafe {
            let list = &mut *lane.list.get();
            if list.open() > 0 {
                barrier(own);
                list.waited();
            }
        }
        lane.owner.store(0, Release);
    }
    r
}

/// In place of the game's update: (job context, shape) -> done.
unsafe extern "system" fn update(context: usize, shape: usize) -> u8 {
    // SAFETY: the game's own update with its own arguments.
    let game: Two = unsafe { std::mem::transmute(mem::at(UPDATE.target as usize)) };
    ALL.fetch_add(1, Relaxed);
    // Only this thread can have stored its own context, so a relaxed look finds it.
    let Some(lane) = LANES.iter().find(|l| context != 0 && l.owner.load(Relaxed) == context) else {
        (if active() { &NO_LANE } else { &OFF }).fetch_add(1, Relaxed);
        return unsafe { game(context, shape) };
    };
    // SAFETY: this thread owns the lane. The shape is the object the game's update reads the same fields of: +0xB1 the
    // first-build mark, +0x20 the scratch size of an update.
    unsafe {
        let list = &mut *lane.list.get();
        let first = *((shape + 0xB1) as *const u8) != 0;
        let scratch = *((shape + 0x20) as *const u64);
        let mut slot_wanted = 0;
        let plan = list.plan(shape, first, scratch, |s| {
            slot_wanted = s + 1;
            lane.buffers.get(s).is_some_and(|b| b.load(Acquire) != 0)
        });
        if slot_wanted > lane.wanted.load(Relaxed) {
            lane.wanted.store(slot_wanted, Relaxed);
        }
        if plan.barrier {
            barrier(context);
            list.waited();
        }
        let slot = match plan.how {
            How::Slot(s) => s,
            How::Game(why) => {
                match why {
                    Why::FirstBuild => &FIRST,
                    Why::TooLarge => &LARGE,
                    Why::NoBuffer => &WAITING,
                }
                .fetch_add(1, Relaxed);
                return game(context, shape);
            }
        };
        let Some(buffer) = lane.buffers.get(slot) else { return game(context, shape) };
        let record: unsafe extern "system" fn(usize, usize, usize) -> u8 = std::mem::transmute(mem::at(RECORD));
        if record(shape, context, buffer.load(Acquire)) == 0 {
            // Nothing was recorded; the game's update returns the same without a barrier.
            return 0;
        }
        OVERLAPPED.fetch_add(1, Relaxed);
        if list.recorded(shape) {
            barrier(context);
            list.waited();
        }
        1
    }
}

/// The description and the options the game's scratch getter (0x141A3D9C0) makes its buffer with, with our size.
#[repr(C, align(16))]
struct Description([u32; 8]);
#[repr(C, align(16))]
struct Choices([u32; 24]);

const fn description() -> Description {
    // +0 size, +4 a zero byte, +6 the word 0x108 (use), the rest 0.
    Description([SLOT_BYTES, 0x0108_0000, 0, 0, 0, 0, 0, 0])
}

const fn choices() -> Choices {
    let mut o = [0u32; 24];
    o[4] = 0x0100_0000; // the byte at +0x13
    o[9] = 0x20;
    o[10] = 1;
    o[11] = 0x20;
    Choices(o)
}

/// Once a frame at the frame start, on the main thread. The error ends the part.
pub fn between_frames() -> Result<(), String> {
    for (i, lane) in LANES.iter().enumerate() {
        // Every job ended inside its step of the frame before.
        if lane.owner.load(Acquire) != 0 {
            return Err(format!("list {i} was not closed in the frame before"));
        }
    }
    if !active() {
        return Ok(());
    }
    let mut left = 2;
    for lane in &LANES {
        for buffer in lane.buffers.iter().take(lane.wanted.load(Relaxed)) {
            if buffer.load(Relaxed) == 0 {
                let new = create().ok_or("a scratch buffer could not be made")?;
                buffer.store(new, Release);
                left -= 1;
                if left == 0 {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// The switch is process-wide: tests that use it take turns.
#[cfg(test)]
pub static SWITCH_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Scratch buffers made so far (64 KB of video memory each).
pub fn buffers() -> usize {
    LANES.iter().flat_map(|l| &l.buffers).filter(|b| b.load(Relaxed) != 0).count()
}

fn create() -> Option<usize> {
    // The first field of the graphics system is the device object.
    let device = mem::ptr(mem::at(GRAPHICS)).and_then(mem::ptr)?;
    let (mut out, d, mut o) = (0usize, description(), choices());
    // SAFETY: the game's own creator, called as its scratch getter calls it; that one runs on several threads while
    // others create textures, so it may run here. The code of both was compared with the disk before this part started.
    let done = unsafe {
        let f: unsafe extern "system" fn(usize, *mut usize, *const u32, usize, usize, usize, *mut u32) -> u8 =
            std::mem::transmute(mem::at(CREATE));
        f(device, &mut out, d.0.as_ptr(), 0, 0, 0, o.0.as_mut_ptr())
    };
    (done == 0 && out != 0).then_some(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The constants against the code of the real executable (called by `compare::tests::real_executable`).
    pub fn against_the_game() {
        let imm = |at: usize| mem::u32_at(mem::at(at));
        // The scratch getter's description and options.
        assert_eq!(imm(0x1_41A3_DA68 + 1), Some(0x108));
        assert_eq!(mem::read::<8>(mem::at(0x1_41A3_DA93)).map(|b| (b[7], u32::from_le_bytes([b[3], b[4], b[5], b[6]]))), Some((1, 0x93)));
        assert_eq!((imm(0x1_41A3_DA9B + 3), imm(0x1_41A3_DA9B + 7)), (Some(0xA4), Some(0x20)));
        assert_eq!((imm(0x1_41A3_DAAE + 3), imm(0x1_41A3_DAAE + 7)), (Some(0xAC), Some(0x20)));
        // The update reads the first-build mark at +0xB1 and the scratch size at +0x20; the record function takes the
        // command list from +8 of the context.
        assert_eq!(imm(0x1_41AA_14DF + 2), Some(0xB1));
        assert_eq!(mem::read::<4>(mem::at(0x1_41AA_156C)), Some([0x48, 0x8B, 0x52, 0x20]));
        assert_eq!(mem::read::<4>(mem::at(0x1_41BF_0394)), Some([0x4C, 0x8B, 0x4A, 0x08]));
        // The game's own barrier description: byte 2 at its start.
        assert_eq!(mem::read::<5>(mem::at(0x1_41AA_154B)), Some([0xC6, 0x44, 0x24, 0x20, 0x02]));
        // A null resource is allowed for this kind of barrier (its branch stores 0).
        assert_eq!(mem::read::<2>(mem::at(0x1_41E9_1763)), Some([0x33, 0xC9]));
    }

    #[test]
    fn the_options_sit_where_the_game_puts_them() {
        let bytes: Vec<u8> = choices().0.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!((bytes[0x13], bytes[0x24], bytes[0x28], bytes[0x2C]), (1, 0x20, 1, 0x20));
        assert_eq!(bytes.iter().filter(|b| **b != 0).count(), 4);
        let bytes: Vec<u8> = description().0.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!((&bytes[..4], &bytes[4..8]), (&0x1_0000u32.to_le_bytes()[..], &[0, 0, 8, 1][..]));
    }

    /// What the "graphics card" was given, per job context.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Op {
        Barrier,
        Ours { shape: usize, buffer: usize },
        Game { shape: usize },
    }

    static OPS: std::sync::Mutex<Vec<(usize, Op)>> = std::sync::Mutex::new(Vec::new());
    static MADE: AtomicUsize = AtomicUsize::new(0);
    /// The shared counter of the jobs, and the shapes.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static SHAPES: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

    fn op(context: usize, op: Op) {
        OPS.lock().unwrap().push((context, op));
    }

    unsafe extern "system" fn game_barrier(commands: usize, count: u32, d: *const u64) {
        // SAFETY: the caller hands 32 bytes per entry.
        let d = unsafe { [*d, *d.add(1), *d.add(2), *d.add(3)] };
        assert_eq!((count, d), (1, [2, 0, 0, 0]));
        op(commands, Op::Barrier);
    }

    unsafe extern "system" fn game_record(shape: usize, context: usize, buffer: usize) -> u8 {
        assert!(buffer != 0);
        op(context, Op::Ours { shape, buffer });
        1
    }

    unsafe extern "system" fn game_update(context: usize, shape: usize) -> u8 {
        op(context, Op::Game { shape });
        1
    }

    unsafe extern "system" fn game_create(device: usize, out: *mut usize, d: *const u32, a: usize, b: usize, c: usize, o: *mut u32) -> u8 {
        // SAFETY: as `create` calls it.
        unsafe {
            assert_eq!((device, *d, *d.add(1), a, b, c, *o.add(11)), (0x7777_0000, SLOT_BYTES, 0x0108_0000, 0, 0, 0, 0x20));
            *out = 0x10_0000 + MADE.fetch_add(1, Relaxed);
        }
        0
    }

    /// The game's loop: takes shapes by the shared counter and runs the (replaced) update call for each.
    unsafe extern "system" fn game_loop(_job: usize, _scene: usize, context: usize, _counter: usize) -> usize {
        loop {
            let i = NEXT.fetch_add(1, Relaxed);
            let Some(shape) = SHAPES.lock().unwrap().get(i).copied() else { return 99 };
            // SAFETY: a context and a shape laid out below.
            assert_eq!(unsafe { update(*(context as *const usize), shape) }, 1);
            if i.is_multiple_of(7) {
                std::thread::yield_now();
            }
        }
    }

    /// One "frame": 12 jobs on 12 threads, each with a context of its own.
    fn frame(contexts: &[usize]) -> Vec<(usize, Op)> {
        NEXT.store(0, Relaxed);
        OPS.lock().unwrap().clear();
        std::thread::scope(|s| {
            for c in contexts {
                s.spawn(move || {
                    let own = *c;
                    // SAFETY: as the job calls its loop.
                    assert_eq!(unsafe { run_loop(1, 2, &raw const own as usize, 4) }, 99);
                });
            }
        });
        std::mem::take(&mut *OPS.lock().unwrap())
    }

    /// The whole game side against functions that only write down what they are asked for.
    #[test]
    fn twelve_jobs_overlap_their_updates_and_close_their_lists() {
        let _turn = SWITCH_TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        mem::fake_function(BARRIER, game_barrier as *const () as usize);
        mem::fake_function(RECORD, game_record as *const () as usize);
        mem::fake_function(CREATE, game_create as *const () as usize);
        mem::fake_function(LOOP.target as usize, game_loop as *const () as usize);
        mem::fake_function(UPDATE.target as usize, game_update as *const () as usize);
        let object = |len: usize| Vec::leak(vec![0u64; len / 8]).as_mut_ptr() as usize;
        let graphics = object(0x10);
        // SAFETY: the test's own objects.
        unsafe {
            *(graphics as *mut usize) = 0x7777_0000;
            *(mem::at(GRAPHICS) as *mut usize) = graphics;
        }
        // A context's command list is itself here, so barriers and updates carry the same name.
        let contexts: Vec<usize> = (0..12)
            .map(|_| {
                let c = object(0x10);
                // SAFETY: as above.
                unsafe { *((c + 8) as *mut usize) = c };
                c
            })
            .collect();
        *SHAPES.lock().unwrap() = (0..218)
            .map(|i| {
                let s = object(0x100);
                // SAFETY: as above. Shape 5 is built for the first time, shape 9 is huge.
                unsafe {
                    *((s + 0x20) as *mut u64) = if i == 9 { 0x40_0000 } else { 1152 };
                    *((s + 0xB1) as *mut u8) = (i == 5) as u8;
                }
                s
            })
            .collect();

        // Switched off: the game's way, nothing of ours.
        let ops = frame(&contexts);
        assert!(ops.len() == 218 && ops.iter().all(|(_, o)| matches!(o, Op::Game { .. })));
        assert_eq!(counts(), Counts { off: 218, ..Counts::default() });

        // On, but no buffer exists yet: still the game's way, and the buffers are asked for.
        switch(true);
        frame(&contexts);
        assert!(counts().waiting > 0);
        assert_eq!(between_frames(), Ok(()));
        assert!((1..=2).contains(&buffers()), "two a frame at most");
        // Everything on one list first, so that it uses all of its slots.
        for _ in 0..200 {
            frame(&contexts[..1]);
            frame(&contexts);
            between_frames().unwrap();
        }
        assert!(buffers() >= SLOTS && buffers() <= LISTS * SLOTS);
        counts();
        for own in [&contexts[..], &contexts[..1]] {
            let ops = frame(own);
            for c in own {
                let mut running: Vec<(usize, usize)> = Vec::new();
                for (_, o) in ops.iter().filter(|(x, _)| x == c) {
                    match o {
                        Op::Barrier => running.clear(),
                        Op::Game { shape } => assert!(running.iter().all(|(s, _)| s != shape)),
                        Op::Ours { shape, buffer } => {
                            assert!(running.iter().all(|(s, b)| s != shape && b != buffer));
                            running.push((*shape, *buffer));
                        }
                    }
                }
                assert!(running.is_empty(), "a list ended without its barrier");
            }
            let mut seen: Vec<usize> =
                ops.iter().filter_map(|(_, o)| match o { Op::Barrier => None, Op::Game { shape } | Op::Ours { shape, .. } => Some(*shape) }).collect();
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), 218, "every shape is updated once");
        }
        let c = counts();
        assert_eq!((c.off, c.first, c.large, c.no_lane), (0, 2, 2, 0));
        assert!(c.overlapped + c.waiting == 432 && c.barriers <= 12 + 7, "{c:?}");
        pause(true);
        assert!(frame(&contexts).iter().all(|(_, o)| matches!(o, Op::Game { .. })), "a pause of the comparison");
        pause(false);
        // A list that was never closed ends the part.
        LANES[3].owner.store(1, Relaxed);
        assert!(between_frames().unwrap_err().contains("list 3"));
        LANES[3].owner.store(0, Relaxed);
        // An update outside the loop goes the game's way.
        OPS.lock().unwrap().clear();
        let shape = SHAPES.lock().unwrap()[0];
        // SAFETY: as in the loop.
        unsafe { update(contexts[0], shape) };
        assert_eq!(*OPS.lock().unwrap(), [(contexts[0], Op::Game { shape })]);
        switch(false);
    }
}
