//! One frame as the probes saw it, cut into named parts (pure).
//!
//! The game runs 169 task groups in 137 fixed steps on six lanes, once per frame, inside one call on the main thread
//! (order table 0x142C084F0). A probe task sits in every group and stores a time stamp and its thread. On the main
//! thread the time between two neighbouring stamps is one step. Steps end when all lanes are done, so a step's time
//! includes waiting for the slowest lane. The frame limiter waits before the first step; it stores the moment its
//! wait ended (flipper `+0x28`, a raw performance counter value).

use crate::timers;

/// Task groups 0x00 (FrameBegin) to 0xA8 (FrameEnd).
pub const GROUPS: usize = 0xA9;
pub const FRAME_BEGIN: usize = 0x00;
pub const DRAW_STEP: usize = 0x99;
pub const DRAW_BEGIN: usize = 0x9A;
/// After the frame start and before the picture: the render thread has nothing left to record.
pub const SCENE_DRAW: usize = 0x9B;
/// The step that records the picture on the main thread, the menus' drawing included.
pub const PICTURE: usize = 0x9C;
pub const FRAME_END: usize = 0xA8;
/// The last group before the step that waits for the recording of the frame before (step 73), and that step's group.
pub const BEFORE_SYNC: usize = 0x61;
pub const SYNC: usize = 0x62;
/// The last group of the simulation (step 124).
pub const SIM_END: usize = 0x98;

/// The named parts of a frame, in order. The first group of the list after each is where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Flow,
    Characters,
    Physics,
    Poses,
    Damage,
    Menus,
    DrawPrep,
    Present,
    Scene,
    Submit,
    Files,
}

pub const PARTS: usize = 11;

/// Each part, its name in the log, and the last task group in it. Only groups that the order table runs alone on the
/// main lane are used as borders.
pub const BORDERS: [(Part, &str, usize); PARTS] = [
    (Part::Flow, "flow", 0x2F),         // system, input, resources, game flow, events, effects, network
    (Part::Characters, "chars", 0x52),  // characters, AI, behaviour
    (Part::Physics, "physics", 0x63),   // Havok world and the renderer's own update
    (Part::Poses, "poses", 0x5E),       // cloth, grass, bone matrices handed to the renderer
    (Part::Damage, "damage", 0x7A),     // after-physics character work and hits
    (Part::Menus, "menus", 0x98),       // menus, camera, draw parameters
    (Part::DrawPrep, "drawprep", 0x99), // camera copied to the renderer
    (Part::Present, "present", 0x9A),   // wait for the submit thread, Present of the frame before, frame start
    (Part::Scene, "scene", 0x9C),       // recording the picture on all threads
    (Part::Submit, "gpuwait", 0x9D),    // frame end: hand-over and the wait for the graphics card
    (Part::Files, "files", 0xA8),       // file step, flip, delayed deletes
];

/// Where in its group's queue a probe runs. A task added later should run after the game's own, but that was read from
/// code that hands the request on, not proven; [`place_of`] measures it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Place {
    /// Not measured yet; treated as the end.
    #[default]
    Unknown,
    End,
    Start,
}

/// The renderer's frame counter moves inside the game's own DrawBegin task. Seen from the probes in the group before,
/// in DrawBegin itself and in the group after it.
pub fn place_of(before: u64, at: u64, after: u64) -> Place {
    match (at.wrapping_sub(before), after.wrapping_sub(at)) {
        (1, 0) => Place::End,
        (0, 1) => Place::Start,
        _ => Place::Unknown,
    }
}

/// The game's own counters at the end of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    /// Which of the reads below worked.
    pub graphics: bool,
    /// Frames the graphics card was behind when the frame end had finished waiting (1: idle by then, 2: still busy
    /// with the frame before, which is what the game allows at most).
    pub gpu_behind: u8,
    /// Pipelines: held now, and built / failed / dropped since the game started.
    pub pso_held: u32,
    pub pso_built: u32,
    pub pso_failed: u32,
    pub pso_dropped: u32,
    /// Video memory blocks held, per pool (two buffer pools, small textures, textures), and the size in MB a new one
    /// gets now.
    pub blocks: [u16; 4],
    pub block_mb: [u16; 4],
    pub shadows: bool,
    /// The stored far shadow being redrawn (2 or 3), -1 none.
    pub shadow_work: i32,
    /// New sun directions taken by the 160-900 m and the 900-4000 m shadow since the scene was made.
    pub shadow_new: [u32; 2],
    /// The direction each of them is drawn with.
    pub shadow_dir: [[f32; 3]; 2],
    /// Characters updated every frame, every 2nd, 5th and 30th frame.
    pub characters: [u32; 4],
}

/// What the probes and the frame-begin task leave for one frame. Times are performance counter ticks after `start`.
#[derive(Clone, Debug)]
pub struct Raw {
    /// The end of the limiter's wait before this frame (or the FrameBegin probe when the limiter cannot be read).
    pub start: i64,
    pub limiter_read: bool,
    /// The same moment of the next frame.
    pub next: i64,
    /// Per group: ticks after `start` + 1 (0: the group did not run) and the thread.
    pub at: [u32; GROUPS],
    pub thread: [u32; GROUPS],
    pub main: u32,
    /// Our own time in the frame-begin task.
    pub own: u32,
    /// The map block the player is on; 0 outside the world.
    pub area: u32,
    pub counters: Counters,
    pub timers: timers::All,
    /// The recording chunks' own times, summed over all threads: recorded in the frame / by the render thread after it.
    /// They are read once the render thread is done, so they are those of the frame before. A chunk the game skipped
    /// keeps its last time.
    pub recorded: [u32; 2],
    /// Only in a profiling session.
    #[cfg(feature = "profile-session")]
    pub tag: Option<crate::profile::Tag>,
}

impl Default for Raw {
    fn default() -> Self {
        Self {
            start: 0,
            limiter_read: false,
            next: 0,
            at: [0; GROUPS],
            thread: [0; GROUPS],
            main: 0,
            own: 0,
            area: 0,
            counters: Counters::default(),
            timers: timers::All::default(),
            recorded: [0; 2],
            #[cfg(feature = "profile-session")]
            tag: None,
        }
    }
}

/// One frame in milliseconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub period: f32,
    /// The period without the limiter's wait.
    pub work: f32,
    /// From the last step to the end of the limiter's wait (window messages and Steam callbacks included).
    pub wait: f32,
    /// From there to our probe in the first step: every other mod's task in that group is in here.
    pub mods: f32,
    pub parts: [f32; PARTS],
    pub own: f32,
}

impl Frame {
    /// Simulation: everything before the drawing block.
    pub fn sim(&self) -> f32 {
        self.mods + self.parts[..Part::DrawPrep as usize].iter().sum::<f32>()
    }

    /// Drawing on the main thread without its two waits.
    pub fn draw(&self) -> f32 {
        self.parts[Part::DrawPrep as usize] + self.parts[Part::Scene as usize]
    }

    pub fn part(&self, p: Part) -> f32 {
        self.parts[p as usize]
    }
}

/// The main thread's stamps in time order: (group, ticks). `out` is reused.
pub fn main_order(raw: &Raw, out: &mut Vec<(usize, u32)>) {
    out.clear();
    out.extend(raw.at.iter().enumerate().filter(|(g, at)| **at != 0 && raw.thread[*g] == raw.main).map(|(g, at)| (g, *at - 1)));
    out.sort_unstable_by_key(|(_, at)| *at);
}

/// Cut a frame into its parts. `None` when the first or last stamp is missing or the times make no sense.
pub fn cut(raw: &Raw, order: &[(usize, u32)], place: Place, ticks_per_ms: f32) -> Option<Frame> {
    let ms = |ticks: i64| ticks as f32 / ticks_per_ms;
    let at = |group: usize| order.iter().position(|(g, _)| *g == group);
    let begin = at(FRAME_BEGIN)?;
    let end = at(FRAME_END)?;
    let period = raw.next - raw.start;
    let last = order[end].1 as i64;
    // Ten seconds is a stopped game, not a frame.
    if begin != 0 || period <= 0 || last > period || ms(period) > 10_000.0 {
        return None;
    }
    let mut f = Frame { period: ms(period), wait: ms(period - last), mods: ms(order[0].1 as i64), own: ms(raw.own as i64), ..Frame::default() };
    f.work = f.period - f.wait;
    let mut from = order[0].1;
    for (i, (_, _, group)) in BORDERS.iter().enumerate() {
        // The border is the end of the group: its own stamp, or the next one when probes run first in their group.
        let border = at(*group).map(|p| match place {
            Place::Start => order.get(p + 1).unwrap_or(&order[p]).1,
            _ => order[p].1,
        });
        // A group whose probe did not run on the main thread: its part is counted with the next one.
        let Some(border) = border.filter(|b| *b >= from) else { continue };
        f.parts[i] = ms((border - from) as i64);
        from = border;
    }
    Some(f)
}

/// The simulation in three pieces, in ms: up to the step that waits for the recording of the frame before, that step,
/// and the rest. The recording can only overlap the first piece.
pub fn halves(order: &[(usize, u32)], place: Place, ticks_per_ms: f32) -> Option<[f32; 3]> {
    let border = |group: usize| {
        let p = order.iter().position(|(g, _)| *g == group)?;
        Some(if place == Place::Start { order.get(p + 1)?.1 } else { order[p].1 })
    };
    let (a, b, c) = (border(BEFORE_SYNC)?, border(SYNC)?, border(SIM_END)?);
    let first = order.first()?.1;
    (first <= a && a <= b && b <= c).then(|| [a - first, b - a, c - b].map(|t| t as f32 / ticks_per_ms))
}

/// The steps of the main thread, in ms per group. `f(group, ms)`.
pub fn steps(order: &[(usize, u32)], place: Place, ticks_per_ms: f32, mut f: impl FnMut(usize, f32)) {
    for pair in order.windows(2) {
        let ms = (pair[1].1 - pair[0].1) as f32 / ticks_per_ms;
        f(if place == Place::Start { pair[0].0 } else { pair[1].0 }, ms);
    }
}

/// How far into the parallel steps each other thread's probes ran: per thread, the time from the main thread's stamp
/// before it to its own stamp. This is what a probe can see of a lane, a lower bound of its work.
pub fn lanes(raw: &Raw, order: &[(usize, u32)], ticks_per_ms: f32, mut f: impl FnMut(u32, f32)) {
    for (g, at) in raw.at.iter().enumerate().filter(|(g, at)| **at != 0 && raw.thread[*g] != raw.main) {
        let at = *at - 1;
        let before = order.partition_point(|(_, t)| *t <= at);
        if before > 0 {
            f(raw.thread[g], (at - order[before - 1].1) as f32 / ticks_per_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame of 160 000 ticks (16 ms at 10 MHz): the limiter ended at 0, each part is 1 ms, the last step at 11.5 ms.
    fn raw() -> Raw {
        let mut r = Raw { start: 1000, limiter_read: true, next: 161_000, main: 7, ..Raw::default() };
        let mut t = 5_000;
        r.at[FRAME_BEGIN] = t + 1;
        r.thread[FRAME_BEGIN] = 7;
        for (_, _, g) in BORDERS {
            t += 10_000;
            r.at[g] = t + 1;
            r.thread[g] = 7;
        }
        r
    }

    fn cut_it(r: &Raw, place: Place) -> Option<Frame> {
        let mut order = Vec::new();
        main_order(r, &mut order);
        cut(r, &order, place, 10_000.0)
    }

    #[test]
    fn a_frame_is_cut_into_its_parts() {
        let f = cut_it(&raw(), Place::End).unwrap();
        assert_eq!(f.period, 16.0);
        assert_eq!(f.mods, 0.5);
        assert_eq!(f.parts, [1.0; PARTS]);
        assert_eq!(f.wait, 4.5);
        assert_eq!(f.work, 11.5);
        assert_eq!(f.sim(), 6.5);
        assert_eq!(f.draw(), 2.0);
    }

    #[test]
    fn the_simulation_is_split_at_the_step_that_waits() {
        let order = vec![(0, 10_000), (BEFORE_SYNC, 40_000), (SYNC, 45_000), (0x64, 50_000), (SIM_END, 85_000), (DRAW_STEP, 90_000)];
        assert_eq!(halves(&order, Place::End, 10_000.0), Some([3.0, 0.5, 4.0]));
        assert_eq!(halves(&order, Place::Start, 10_000.0), Some([3.5, 0.5, 4.0]));
        assert_eq!(halves(&order[..3], Place::End, 10_000.0), None);
    }

    #[test]
    fn the_parts_and_the_waits_add_up_to_the_period() {
        for place in [Place::End, Place::Start, Place::Unknown] {
            let mut r = raw();
            r.at[0x4A] = 12_345;
            r.thread[0x4A] = 7;
            let f = cut_it(&r, place).unwrap();
            let sum = f.wait + f.mods + f.parts.iter().sum::<f32>();
            assert!((sum - f.period).abs() < 1e-3, "{place:?} {sum}");
        }
    }

    #[test]
    fn a_part_without_its_probe_goes_to_the_next_one() {
        let mut r = raw();
        r.at[0x63] = 0;
        let f = cut_it(&r, Place::End).unwrap();
        assert_eq!(f.part(Part::Physics), 0.0);
        assert_eq!(f.part(Part::Poses), 2.0);
    }

    #[test]
    fn broken_frames_are_refused() {
        let mut r = raw();
        r.at[FRAME_END] = 0;
        assert_eq!(cut_it(&r, Place::End), None);
        let mut r = raw();
        r.next = r.start;
        assert_eq!(cut_it(&r, Place::End), None);
        let mut r = raw();
        r.next = r.start + 1_000;
        assert_eq!(cut_it(&r, Place::End), None);
        assert_eq!(cut_it(&Raw::default(), Place::End), None);
    }

    #[test]
    fn a_probe_at_the_start_shifts_the_blame_by_one() {
        let order = vec![(1, 0), (2, 10_000), (3, 40_000)];
        let mut seen = Vec::new();
        steps(&order, Place::End, 10_000.0, |g, ms| seen.push((g, ms)));
        assert_eq!(seen, vec![(2, 1.0), (3, 3.0)]);
        seen.clear();
        steps(&order, Place::Start, 10_000.0, |g, ms| seen.push((g, ms)));
        assert_eq!(seen, vec![(1, 1.0), (2, 3.0)]);
    }

    #[test]
    fn the_frame_counter_tells_where_a_probe_runs() {
        assert_eq!(place_of(10, 11, 11), Place::End);
        assert_eq!(place_of(10, 10, 11), Place::Start);
        assert_eq!(place_of(10, 10, 10), Place::Unknown);
        assert_eq!(place_of(10, 0, 11), Place::Unknown);
    }

    #[test]
    fn a_lane_is_timed_from_the_main_stamp_before_it() {
        let mut r = raw();
        r.at[0x44] = 5_000 + 1 + 3_000;
        r.thread[0x44] = 9;
        let mut order = Vec::new();
        main_order(&r, &mut order);
        assert!(order.iter().all(|(g, _)| *g != 0x44));
        let mut seen = Vec::new();
        lanes(&r, &order, 10_000.0, |t, ms| seen.push((t, ms)));
        assert_eq!(seen, vec![(9, 0.3)]);
    }
}
