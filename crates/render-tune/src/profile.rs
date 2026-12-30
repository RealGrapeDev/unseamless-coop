//! The profiling session (pure part): what the session script asks for, what happens when, and the two files with one
//! record per frame.
//!
//! A session exists only when the environment names its folder ([`ENV`], set by scripts/win/profile-session.ps1).
//! Without it nothing of this runs: no thread is held, no memory is copied and the frame cap stays the game's.
//!
//! The course of it, in time spent playing (loads, menus' title screen and cutscenes do not count):
//! - first part (10 minutes) at the game's 60 fps, then its own 120 fps mode for the rest;
//! - the CPU sampler in blocks of 20 s, on-off-off-on, so that its own cost can be measured and taken out;
//! - up to four copies of the game's memory, the first early.
//!
//! In an automatic session (`auto`, the script's `-Auto`) the autopilot in `auto.rs` decides all of that by its stops.
//!
//! The overlapped ray-tracing updates (R3) stay on throughout and are not compared here: their blocks would lie across
//! the sampler's, and the functions they replace would come and go in the ranking. Their gain is measured by the
//! comparison of a normal start.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use offline_kit::frames as okf;
use serde::Deserialize;

use crate::frame::{Frame, GROUPS, PARTS, Raw, main_order};
use crate::frame::{Place, steps};
use crate::timers::{TIMERS, Timer};

/// Names the session's folder. It holds `session.toml` ([`Wishes`]).
pub const ENV: &str = "UNSEAMLESS_PROFILE_DIR";
/// Every save copy's extension starts with this, so no real save can be named by mistake.
pub const SAVE_PREFIX: &str = "uprof";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wishes {
    /// The save file of this session: `ER0000.<this>`, a copy the script made.
    pub save_extension: String,
    /// Run the co-op mod's features too (a second session that shows what they cost). Off: the game alone.
    pub with_coop: bool,
    pub snapshots: u32,
    pub first_part_minutes: f32,
    /// The 120 fps part.
    pub second_part: bool,
    pub sampler: bool,
    /// How long all threads together may be held in a frame.
    pub frame_budget_us: u32,
    /// The session plays itself (`auto.rs`): the same route in both parts, instead of the clock below.
    pub auto: bool,
}

impl Default for Wishes {
    fn default() -> Self {
        Self {
            save_extension: String::new(),
            with_coop: false,
            snapshots: 4,
            first_part_minutes: 10.0,
            second_part: true,
            sampler: true,
            frame_budget_us: 300,
            auto: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub dir: PathBuf,
    pub wishes: Wishes,
}

impl Session {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dir.join("session.toml")).map_err(|e| format!("session.toml: {}", e.kind()))?;
        let mut wishes: Wishes = toml::from_str(&text).map_err(|e| format!("session.toml: {}", e.message().lines().next().unwrap_or("unreadable")))?;
        let ext = &wishes.save_extension;
        // The one thing that must be right: the game writes to this name.
        if !ext.starts_with(SAVE_PREFIX) || ext.len() > 40 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!("session.toml: the save extension does not start with {SAVE_PREFIX}"));
        }
        wishes.snapshots = wishes.snapshots.min(4);
        wishes.first_part_minutes = if wishes.first_part_minutes.is_finite() { wishes.first_part_minutes.clamp(1.0, 120.0) } else { 10.0 };
        wishes.frame_budget_us = wishes.frame_budget_us.clamp(50, 1000);
        Ok(Self { dir: dir.to_path_buf(), wishes })
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.dir.join("snapshots")
    }
}

/// This process's session; the environment is read once. `Some(Err)`: one was asked for and cannot be had.
pub fn session() -> Option<&'static Result<Session, String>> {
    static SESSION: OnceLock<Option<Result<Session, String>>> = OnceLock::new();
    SESSION.get_or_init(|| std::env::var_os(ENV).map(|dir| Session::load(Path::new(&dir)))).as_ref()
}

/// Where the DLL says whether it runs the session: `ok <process>` once the game is led to the session's save copy, or
/// `REFUSED <process> <why>` just before it ends the game. The script waits for it.
pub const ANSWER: &str = "dll.txt";

/// Writes [`ANSWER`] into the folder the environment names, whatever is wrong with the rest of the session.
pub fn answer(result: Result<(), &str>) {
    if let Some(dir) = std::env::var_os(ENV) {
        answer_in(Path::new(&dir), result);
    }
}

fn answer_in(dir: &Path, result: Result<(), &str>) {
    let pid = std::process::id();
    let text = match result {
        Ok(()) => format!("ok {pid}\n"),
        Err(why) => format!("REFUSED {pid} {}\n", why.replace(['\n', '\r'], " ")),
    };
    // Written beside and renamed: whoever waits for the file never sees half of it. Without it the script ends the game.
    let part = dir.join("dll.part");
    let _ = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, dir.join(ANSWER)));
}

// ---- what happens when -----------------------------------------------------------------------------

/// Characters updated every frame that count as "several enemies near" (the player and its horse are among them).
const MANY: u32 = 8;
/// In play this long without a break before anything is started.
const STEADY_S: f64 = 10.0;
/// Between the announcement and the copy.
const WARNING_S: f64 = 5.0;
/// Between two messages, so that each can be read.
const MESSAGE_S: f64 = 6.0;
const FIRST_SNAPSHOT_S: f64 = 60.0;
/// After a refused copy, and how many are tried before it is given up.
const REFUSED_S: f64 = 180.0;
const REFUSED_MOST: u32 = 2;
/// The 120 fps mode, when it was refused: tried again after this long, and how often in all.
const CAP_AGAIN_S: f64 = 60.0;
const CAP_TRIES: u32 = 5;

pub const WARNING: &str = "Snapshot in 5 seconds: the game stops for a moment";
pub const SAVED: &str = "Snapshot saved";
pub const NOT_SAVED: &str = "The snapshot did not work, just play on";
pub const SECOND_PART: &str = "Second part: the frame cap is now 120";
pub const ASK: &str = "If you like: Ray Tracing off, lower resolution (graphics menu)";

/// What the main thread sees in this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    /// Seconds since the start.
    pub t: f64,
    /// The player is in the world, not in a load.
    pub in_world: bool,
    /// And neither in a menu nor in a cutscene.
    pub playing: bool,
    pub area: u32,
    /// Characters updated every frame.
    pub near: u32,
    /// A copy is being written.
    pub writing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Nothing,
    Say(&'static str),
    /// Take the snapshot with this number, now.
    Snapshot(u32),
    /// Switch to the 120 fps mode.
    RaiseCap,
}

struct Taken {
    world: f64,
    area: u32,
    near: u32,
}

/// The session's course.
pub struct Plan {
    snapshots: u32,
    first_part_s: f64,
    second_part: bool,
    last: f64,
    /// Time in the world so far, and since when the player has been playing without a break.
    pub world: f64,
    steady: Option<f64>,
    taken: Vec<Taken>,
    warned: Option<f64>,
    refused: u32,
    not_before: f64,
    /// World time at which the second part began: the 120 fps mode is really on since then.
    second_from: Option<f64>,
    cap_tries: u32,
    cap_not_before: f64,
    says: VecDeque<&'static str>,
    said: f64,
}

impl Plan {
    pub fn new(w: &Wishes) -> Self {
        Self {
            snapshots: w.snapshots,
            first_part_s: w.first_part_minutes as f64 * 60.0,
            second_part: w.second_part,
            last: 0.0,
            world: 0.0,
            steady: None,
            taken: Vec::new(),
            warned: None,
            refused: 0,
            not_before: 0.0,
            second_from: None,
            cap_tries: 0,
            cap_not_before: 0.0,
            says: VecDeque::new(),
            said: f64::MIN,
        }
    }

    /// The time in the world goes on (all of the plan that an automatic session uses).
    pub fn clock(&mut self, now: &Now) {
        let dt = now.t - self.last;
        self.last = now.t;
        if now.in_world && (0.0..1.0).contains(&dt) {
            self.world += dt;
        }
    }

    pub fn step(&mut self, now: Now) -> Do {
        self.clock(&now);
        self.steady = if now.playing { self.steady.or(Some(now.t)) } else { None };
        if let Some(text) = self.says.front()
            && now.in_world
            && now.t - self.said >= MESSAGE_S
        {
            let text = *text;
            self.says.pop_front();
            self.said = now.t;
            return Do::Say(text);
        }
        let steady = self.steady.is_some_and(|s| now.t - s >= STEADY_S);
        if let Some(warned) = self.warned {
            if now.t - warned < WARNING_S {
                return Do::Nothing;
            }
            if now.playing && !now.writing {
                self.warned = None;
                return Do::Snapshot(self.taken.len() as u32 + 1);
            }
            // A door, a menu or a cutscene came in between: wait a little for it, then look for another moment.
            if now.t - warned > WARNING_S + 20.0 {
                self.warned = None;
            }
            return Do::Nothing;
        }
        if !steady || now.writing || !self.says.is_empty() || now.t - self.said < MESSAGE_S {
            return Do::Nothing;
        }
        if self.second_part && self.second_from.is_none() && self.world >= self.first_part_s.max(self.cap_not_before) {
            return Do::RaiseCap;
        }
        if self.wants_snapshot(&now) {
            self.warned = Some(now.t);
            self.said = now.t;
            return Do::Say(WARNING);
        }
        Do::Nothing
    }

    /// The first early, so that a fault shows while there is time; one later in the first part; two in the second. Each
    /// waits for a moment with several enemies near (until there is one), then for another area, but not for ever.
    fn wants_snapshot(&self, now: &Now) -> bool {
        let n = self.taken.len();
        if n as u32 >= self.snapshots || self.refused >= REFUSED_MOST || self.world < self.not_before {
            return false;
        }
        let Some(last) = self.taken.last() else { return self.world >= FIRST_SNAPSHOT_S };
        let since = self.world - last.world;
        let fits = if self.taken.iter().any(|t| t.near >= MANY) { self.taken.iter().all(|t| t.area != now.area) } else { now.near >= MANY };
        let second = match self.second_from {
            Some(from) => self.world - from,
            // Without a second part its two copies only keep their distance.
            None if !self.second_part => since,
            None => 0.0,
        };
        match n {
            1 => since >= 240.0 && (fits || since >= 420.0),
            2 => since >= 180.0 && second >= 90.0 && (fits || second >= 420.0),
            _ => since >= 240.0 && second >= 90.0 && (fits || since >= 900.0),
        }
    }

    /// What became of [`Do::Snapshot`]: the memory is copied (its writing goes on), or nothing was taken.
    pub fn snapshot(&mut self, taken: bool, now: &Now) {
        if taken {
            self.taken.push(Taken { world: self.world, area: now.area, near: now.near });
        } else {
            self.refused += 1;
            self.not_before = self.world + REFUSED_S;
            self.says.push_back(NOT_SAVED);
        }
    }

    /// The copy is written and was opened once, or it is no good: then there is no point in more of them.
    pub fn written(&mut self, ok: bool) {
        self.says.push_back(if ok { SAVED } else { NOT_SAVED });
        if !ok {
            self.refused = REFUSED_MOST;
        }
    }

    /// What became of [`Do::RaiseCap`]. When the mode could not be set there is no second part, and the owner is asked for
    /// nothing: it is tried again a minute later, a few times (one frame can be a bad moment). Returns whether it will be.
    pub fn raised(&mut self, on: bool) -> bool {
        if on {
            self.second_from = Some(self.world);
            self.says.extend([SECOND_PART, ASK]);
            return false;
        }
        self.cap_tries += 1;
        self.cap_not_before = self.world + CAP_AGAIN_S;
        // Given up: the snapshots kept for the second part are taken in the first.
        self.second_part = self.cap_tries < CAP_TRIES;
        self.second_part
    }
}

/// The sampler's blocks: on, off, off, on and so on, each 20 s of undisturbed time in the world.
pub struct Blocks {
    since: Option<f64>,
    n: u32,
    length: f64,
}

/// In an automatic session: short enough for every phase of a stop to have both kinds in the same places each time.
pub const SHORT_BLOCK_S: f64 = 5.0;

impl Default for Blocks {
    fn default() -> Self {
        Self::of(20.0)
    }
}

impl Blocks {
    pub fn of(length: f64) -> Self {
        Self { since: None, n: 0, length }
    }

    /// Whether the sampler looks in this frame.
    pub fn step(&mut self, t: f64, may: bool) -> bool {
        if !may {
            self.since = None;
            return false;
        }
        if t - *self.since.get_or_insert(t) >= self.length {
            self.since = Some(t);
            self.n = self.n.wrapping_add(1);
        }
        matches!(self.n % 4, 0 | 3)
    }
}

// ---- the frames on disk ----------------------------------------------------------------------------

/// What the main thread adds to a frame's record in a session.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tag {
    pub flags: u32,
    pub camera: [f32; 3],
    pub look: [f32; 3],
    pub player: [f32; 3],
    /// Minute of the game's day.
    pub clock: u16,
    pub weather: u16,
    pub size: [u16; 2],
    /// The game's own numbers: 0 off to 4 for ray tracing, 0 to 3 for 30 / 60 / 85 / 120 fps.
    pub ray_tracing: u8,
    pub cap: u8,
    /// The automatic session's stop and phase (`auto::mark`), 0 outside of one.
    pub stop: u16,
}

pub const SAMPLING: u32 = 1;
/// A copy of the memory is being made or written, or was a moment ago.
pub const DISTURBED: u32 = 2;
pub const MENU: u32 = 4;
pub const LOADING: u32 = 8;
pub const CUTSCENE: u32 = 16;
/// The 120 fps mode is on, set by us. The plan alone never sets this.
pub const SECOND: u32 = 32;

/// The columns of `parts.bin`, in order: name and type (`u32`, `i64`, `f32`, `u16`; `[n]` that many of them). The report
/// tool reads the file by this line alone.
pub fn columns() -> String {
    let parts: Vec<String> = crate::frame::BORDERS.iter().map(|b| format!("part_{}:f32", b.1)).collect();
    format!(
        "frame:u32,flags:u32,start:i64,area:u32,near:u32,period:f32,work:f32,wait:f32,mods:f32,{},own:f32,{},card:f32,width:u16,height:u16,ray_tracing:u16,cap:u16,gpu_behind:u16,weather:u16,steps:u16[{GROUPS}],stop:u16",
        parts.join(","),
        TIMER_NAMES.map(|n| format!("t_{n}:f32")).join(","),
    )
}

/// In the order of [`Timer`]. Times on the main thread, but `deferred`, which runs on the render thread.
const TIMER_NAMES: [&str; TIMERS] =
    ["sync73", "begin_wait", "gpu_wait", "limiter", "present", "begin", "end", "scene", "deferred", "rt_lists", "textures"];

pub const RECORD: usize = 4 * 2 + 8 + 4 * 2 + 4 * (4 + PARTS + 1 + TIMERS + 1) + 2 * (6 + GROUPS + 1);

/// The text before the records.
pub fn header(ticks_per_ms: f32, names: &[String], more: &[(&str, String)]) -> String {
    let mut s = format!("render-tune parts 1\ncolumns={}\nrecord={RECORD}\nticks_per_ms={ticks_per_ms}\ngroups={}\n", columns(), names.join(","));
    for (k, v) in more {
        s.push_str(&format!("{k}={}\n", v.replace(['\n', '\r'], " ")));
    }
    s.push('\n');
    s
}

/// The main thread's stamps of one frame, and how to read them.
pub struct Stamps<'a> {
    pub order: &'a [(usize, u32)],
    pub place: Place,
    pub ticks_per_ms: f32,
}

/// In [`record`]'s `card` for a frame at which the card was not asked.
pub const NOT_ASKED: f32 = -1.0;

/// One frame for `parts.bin`. The steps are microseconds of the main thread per task group (65.5 ms at most). `card`: ms
/// this process kept the graphics card busy since the last frame that has such a number (about once a second).
pub fn record(out: &mut Vec<u8>, n: u32, raw: &Raw, tag: &Tag, f: &Frame, stamps: &Stamps, card: f32) {
    let from = out.len();
    let ms = |ticks: u32| ticks as f32 / stamps.ticks_per_ms;
    out.extend(n.to_le_bytes());
    out.extend(tag.flags.to_le_bytes());
    out.extend(raw.start.to_le_bytes());
    out.extend(raw.area.to_le_bytes());
    out.extend(raw.counters.characters[0].to_le_bytes());
    for v in [f.period, f.work, f.wait, f.mods].iter().chain(&f.parts).chain([&f.own]) {
        out.extend(v.to_le_bytes());
    }
    for (i, t) in raw.timers.iter().enumerate() {
        out.extend(ms(if i == Timer::Deferred as usize { t.ticks } else { t.main }).to_le_bytes());
    }
    out.extend(card.to_le_bytes());
    for v in [tag.size[0], tag.size[1], tag.ray_tracing.into(), tag.cap.into(), raw.counters.gpu_behind.into(), tag.weather] {
        out.extend(v.to_le_bytes());
    }
    let mut us = [0u16; GROUPS];
    steps(stamps.order, stamps.place, stamps.ticks_per_ms, |g, ms| us[g] = (us[g] as f32 + ms * 1000.0).round().clamp(0.0, 65535.0) as u16);
    for v in us.iter().chain([&tag.stop]) {
        out.extend(v.to_le_bytes());
    }
    debug_assert_eq!(out.len() - from, RECORD);
}

/// The same frame for `frames.okf`, which compares sessions at equal places. Frames the sampler looked at do not count
/// there: only frames without flags are compared.
pub fn place_record(n: u32, time_ms: u32, area: u32, near: u32, loaded: u32, tag: &Tag, f: &Frame) -> [u8; okf::SIZE] {
    let has = |bit: u32, flag: u8| if tag.flags & bit != 0 { flag } else { 0 };
    okf::Frame {
        frame: n,
        time_ms,
        work_us: (f.work * 1000.0) as u32,
        sim_us: (f.sim() * 1000.0) as u32,
        camera: tag.camera,
        look: tag.look.map(|v| (v * 32767.0) as i16),
        player: tag.player,
        area,
        clock: tag.clock,
        weather: tag.weather.min(255) as u8,
        flags: has(MENU, okf::FLAG_MENU) | has(LOADING, okf::FLAG_LOADING) | has(CUTSCENE, okf::FLAG_CUTSCENE) | has(DISTURBED | SAMPLING, okf::FLAG_DISTURBED),
        // The player is one of them.
        near: near.saturating_sub(1).min(255) as u8,
        loaded: loaded.min(255) as u8,
    }
    .encode()
}

/// Which group follows which on the main thread, from a finished frame. The probes run when a group's work is done, so
/// from there on the time belongs to the next group.
pub fn followers(raw: &Raw, order: &mut Vec<(usize, u32)>, mut f: impl FnMut(usize, usize)) {
    main_order(raw, order);
    for pair in order.windows(2) {
        f(pair[0].0, pair[1].0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{BORDERS, FRAME_BEGIN, cut};

    fn wishes() -> Wishes {
        Wishes { save_extension: "uprof1".into(), ..Wishes::default() }
    }

    /// Plays `seconds` at 60 fps and notes what the plan does; every copy takes 30 s to write.
    fn play(plan: &mut Plan, t: &mut f64, seconds: f64, area: u32, near: u32, all: &mut Vec<(f64, Do)>, playing: bool) {
        let mut done_at = None;
        let end = *t + seconds;
        while *t < end {
            *t += 1.0 / 60.0;
            if done_at.is_some_and(|d| *t >= d) {
                done_at = None;
                plan.written(true);
            }
            let now = Now { t: *t, in_world: true, playing, area, near, writing: done_at.is_some() };
            match plan.step(now) {
                Do::Nothing => continue,
                Do::Snapshot(n) => {
                    plan.snapshot(true, &now);
                    done_at = Some(*t + 30.0);
                    all.push((*t, Do::Snapshot(n)));
                }
                Do::RaiseCap => {
                    plan.raised(true);
                    all.push((*t, Do::RaiseCap));
                }
                other => all.push((*t, other)),
            }
        }
    }

    fn times(all: &[(f64, Do)], what: impl Fn(&Do) -> bool) -> Vec<f64> {
        all.iter().filter(|(_, d)| what(d)).map(|(t, _)| t.round()).collect()
    }

    #[test]
    fn an_owner_who_does_nothing_special_still_gets_the_whole_session() {
        let (mut plan, mut t, mut all) = (Plan::new(&wishes()), 0.0, Vec::new());
        play(&mut plan, &mut t, 2700.0, 60, 1, &mut all, true);
        let copies = times(&all, |d| matches!(d, Do::Snapshot(_)));
        assert_eq!(copies.len(), 4, "{all:?}");
        assert!(copies[0] < 70.0 && copies[1] < 600.0 && copies[2] > 690.0 && copies[3] < 2000.0, "{copies:?}");
        assert_eq!(times(&all, |d| *d == Do::RaiseCap), [600.0]);
        // Each copy is announced 5 s before, and the owner is asked once.
        let warned = times(&all, |d| *d == Do::Say(WARNING));
        assert!(warned.iter().zip(&copies).all(|(w, c)| (c - w - 5.0).abs() <= 1.0), "{warned:?} {copies:?}");
        assert_eq!((times(&all, |d| *d == Do::Say(ASK)).len(), times(&all, |d| *d == Do::Say(SAVED)).len()), (1, 4));
        let said: Vec<f64> = all.iter().filter(|(_, d)| matches!(d, Do::Say(_))).map(|(t, _)| *t).collect();
        assert!(said.windows(2).all(|w| w[1] - w[0] >= 5.9), "{said:?}");
    }

    #[test]
    fn enemies_come_first_then_another_area() {
        let (mut plan, mut t, mut all) = (Plan::new(&wishes()), 0.0, Vec::new());
        play(&mut plan, &mut t, 330.0, 1, 1, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 1);
        play(&mut plan, &mut t, 20.0, 1, 12, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 2);
        // There has been one with enemies: from now on another area is wanted, enemies or not.
        play(&mut plan, &mut t, 400.0, 1, 12, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 2);
        play(&mut plan, &mut t, 20.0, 2, 1, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 3);
    }

    #[test]
    fn a_refused_cap_is_tried_again_and_is_never_a_second_part() {
        // Refused twice, then taken; and refused every time.
        for refusals in [2, u32::MAX] {
            let (mut plan, mut tried, mut copies, mut says) = (Plan::new(&wishes()), Vec::new(), Vec::new(), 0);
            for i in 0..2700 * 60 {
                let now = Now { t: i as f64 / 60.0, in_world: true, playing: true, area: 1, near: 1, writing: false };
                match plan.step(now) {
                    Do::RaiseCap => {
                        tried.push(plan.world.round());
                        let on = tried.len() as u32 > refusals;
                        assert_eq!(plan.raised(on), !on && tried.len() < 5);
                        assert_eq!(plan.second_from.is_some(), on);
                    }
                    Do::Snapshot(_) => {
                        plan.snapshot(true, &now);
                        copies.push(plan.world.round());
                    }
                    Do::Say(t) => says += (t == SECOND_PART || t == ASK) as u32,
                    Do::Nothing => {}
                }
            }
            let all = if refusals == 2 { 3 } else { 5 };
            assert_eq!(tried.len(), all, "{tried:?}");
            assert!(tried.windows(2).all(|w| w[1] - w[0] >= 60.0 && w[1] - w[0] < 80.0), "{tried:?}");
            assert_eq!((copies.len(), says), (4, if refusals == 2 { 2 } else { 0 }), "{copies:?}");
        }
    }

    #[test]
    fn nothing_happens_in_menus_and_loads() {
        let (mut plan, mut t, mut all) = (Plan::new(&wishes()), 0.0, Vec::new());
        play(&mut plan, &mut t, 1000.0, 60, 1, &mut all, false);
        assert_eq!(all, []);
        // The warning was given, then a menu opened and stayed: no copy, and a new warning later.
        play(&mut plan, &mut t, 11.0, 60, 1, &mut all, true);
        assert_eq!(all[0].1, Do::RaiseCap);
        play(&mut plan, &mut t, 13.5, 60, 1, &mut all, true);
        assert_eq!(all.last().unwrap().1, Do::Say(WARNING), "{all:?}");
        play(&mut plan, &mut t, 60.0, 60, 1, &mut all, false);
        assert!(times(&all, |d| matches!(d, Do::Snapshot(_))).is_empty());
        play(&mut plan, &mut t, 20.0, 60, 1, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 1);
    }

    #[test]
    fn copies_that_fail_are_given_up() {
        let mut plan = Plan::new(&wishes());
        let mut tried = Vec::new();
        for i in 0..2000 * 60 {
            let now = Now { t: i as f64 / 60.0, in_world: true, playing: true, area: 1, near: 1, writing: false };
            if let Do::Snapshot(_) = plan.step(now) {
                plan.snapshot(false, &now);
                tried.push(plan.world.round());
            }
        }
        assert_eq!(tried.len(), 2, "{tried:?}");
        assert!(tried[1] - tried[0] >= 180.0);
        // One that cannot be opened ends it at once.
        let (mut plan, mut t, mut all) = (Plan::new(&wishes()), 0.0, Vec::new());
        play(&mut plan, &mut t, 70.0, 1, 1, &mut all, true);
        plan.written(false);
        play(&mut plan, &mut t, 2000.0, 1, 1, &mut all, true);
        assert_eq!(times(&all, |d| matches!(d, Do::Snapshot(_))).len(), 1);
    }

    #[test]
    fn the_sampler_works_in_blocks_that_cancel_a_drift() {
        let mut b = Blocks::default();
        let on: Vec<bool> = (0..160).map(|s| b.step(s as f64, true)).collect();
        assert_eq!(on.chunks(20).map(|c| c.iter().filter(|x| **x).count()).collect::<Vec<_>>(), [20, 0, 0, 20, 20, 0, 0, 20]);
        assert!(!b.step(160.0, false));
        assert!(b.step(161.0, true), "a broken block starts again");
    }

    #[test]
    fn a_session_names_a_save_of_its_own_or_is_refused() {
        let dir = std::env::temp_dir().join(format!("render-tune-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let load = |text: &str| {
            std::fs::write(dir.join("session.toml"), text).unwrap();
            Session::load(&dir)
        };
        let good = load("save_extension = \"uprof20261229\"\nsnapshots = 9\nfirst_part_minutes = 0.1\n").unwrap();
        assert_eq!((good.wishes.snapshots, good.wishes.first_part_minutes, good.wishes.with_coop), (4, 1.0, false));
        for bad in ["", "save_extension = \"sl2\"", "save_extension = \"co2\"", "save_extension = \"uprof.sl2\"", "save_extension = \"uprof1\"\nwrong = 1"] {
            assert!(load(bad).is_err(), "{bad}");
        }
        // The script reads the process and the reason from one line.
        answer_in(&dir, Err("session.toml: not\nreadable"));
        assert_eq!(std::fs::read_to_string(dir.join(ANSWER)).unwrap(), format!("REFUSED {} session.toml: not readable\n", std::process::id()));
        answer_in(&dir, Ok(()));
        assert_eq!(std::fs::read_to_string(dir.join(ANSWER)).unwrap(), format!("ok {}\n", std::process::id()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(Session::load(&dir).is_err());
    }

    /// A made-up session for the report tool: `SESSION_DIR=<new folder> cargo test -p render-tune --features profile-session -- --ignored made_up`, then
    /// `node crates/cpu-sampler/tool/session-selftest.cjs <folder>`.
    #[test]
    #[ignore = "writes a folder for the report tool's own test"]
    fn a_made_up_session_for_the_report_tool() {
        let dir = PathBuf::from(std::env::var_os("SESSION_DIR").expect("SESSION_DIR"));
        std::fs::create_dir_all(dir.join("snapshots/snap-001")).unwrap();
        std::fs::write(dir.join("snapshots/snap-001/snapshot.txt"), "offline-kit 1\nmoment frame=9 tag=1 qpc=1\n").unwrap();
        std::fs::write(dir.join("snapshots/verify-tag-1.txt"), "ok snap-001\n").unwrap();
        std::fs::write(dir.join("snapshots/state-tag-1.txt"), "area=m60_43_36_00\nsecond_part=false\nresolution=1920x1080\n").unwrap();
        let names: Vec<String> = (0..GROUPS).map(|g| format!("Group{g}")).collect();
        let mut out = header(10_000.0, &names, &[("dll", "made-up".into()), ("with_coop", "false".into()), ("second_part", "true".into())]).into_bytes();
        let (mut blocks, mut start, mut order) = (Blocks::default(), 1_000_000i64, Vec::new());
        for n in 1..=32_000u32 {
            // Three stretches: 16.7 ms with 9 ms of work; the 120 fps mode with ray tracing, where 11 ms of work are 6 of
            // waiting for the card; the same without it, 6 ms of work. The sampler adds 0.2 ms, every 50th frame is slow.
            let second = n > 8_000;
            let ray_tracing = if n > 16_000 { 0 } else { 3 };
            let waits = if second && ray_tracing != 0 { 60_000 } else { 10_000 };
            let sampling = blocks.step(start as f64 / 1e7, true);
            let slow = if n % 50 == 0 { 60_000 } else { 0 };
            let work: u32 = if second { 50_000 } else { 80_000 } + waits + if sampling { 2_000 } else { 0 } + slow;
            let period = work.max(if second { 83_333 } else { 166_667 });
            let mut raw = Raw { start, next: start + period as i64, main: 7, area: 0x3C2B_2400, ..Raw::default() };
            (raw.at[FRAME_BEGIN], raw.thread[FRAME_BEGIN]) = (1, 7);
            for (i, (_, _, g)) in BORDERS.iter().enumerate() {
                // The slow frames are slow in the physics part.
                let at = (work - slow) / PARTS as u32 * (i as u32 + 1) + if i >= 2 { slow } else { 0 };
                (raw.at[*g], raw.thread[*g]) = (at + 1, 7);
            }
            raw.timers[Timer::GpuWait as usize].main = waits;
            main_order(&raw, &mut order);
            let f = cut(&raw, &order, Place::End, 10_000.0).unwrap();
            let flags = if sampling { SAMPLING } else { 0 } | if second { SECOND } else { 0 };
            // The settings screen puts the old mode back for a moment.
            let cap = if second && !(9_000..9_020).contains(&n) { 3 } else { 1 };
            let tag = Tag { flags, size: [1920, 1080], cap, ray_tracing, ..Tag::default() };
            // The card needs 11 ms for a frame with ray tracing and 4 without; it is asked every 60 frames.
            let card = if n % 60 != 0 { NOT_ASKED } else { 60.0 * if ray_tracing == 0 { 4.0 } else { 11.0 } };
            record(&mut out, n, &raw, &tag, &f, &Stamps { order: &order, place: Place::End, ticks_per_ms: 10_000.0 }, card);
            start = raw.next;
        }
        std::fs::write(dir.join("parts.bin"), out).unwrap();
    }

    #[test]
    fn a_frame_on_disk_can_be_read_by_its_header() {
        let mut raw = Raw { start: 5, next: 160_005, main: 7, area: 60, ..Raw::default() };
        let mut t = 5_000;
        (raw.at[FRAME_BEGIN], raw.thread[FRAME_BEGIN]) = (t + 1, 7);
        for (_, _, g) in BORDERS {
            t += 10_000;
            (raw.at[g], raw.thread[g]) = (t + 1, 7);
        }
        raw.timers[Timer::Limiter as usize].main = 20_000;
        let mut order = Vec::new();
        let mut next = Vec::new();
        followers(&raw, &mut order, |a, b| next.push((a, b)));
        assert_eq!(next[0], (FRAME_BEGIN, BORDERS[0].2));
        let f = cut(&raw, &order, Place::End, 10_000.0).unwrap();
        let tag = Tag { flags: SAMPLING | SECOND, size: [1920, 1080], cap: 3, look: [0.0, 0.0, 1.0], ..Tag::default() };
        let mut out = Vec::new();
        record(&mut out, 9, &raw, &tag, &f, &Stamps { order: &order, place: Place::End, ticks_per_ms: 10_000.0 }, 12.5);
        assert_eq!(out.len(), RECORD);

        // Walk the columns the way the report tool does.
        let mut at = 0;
        let mut found = std::collections::BTreeMap::new();
        for c in columns().split(',') {
            let (name, kind) = c.split_once(':').unwrap();
            let (kind, n) = kind.split_once('[').map_or((kind, 1), |(k, n)| (k, n.trim_end_matches(']').parse().unwrap()));
            let size = match kind {
                "u32" | "f32" => 4,
                "i64" => 8,
                "u16" => 2,
                _ => panic!("{kind}"),
            };
            found.insert(name.to_string(), at);
            at += size * n;
        }
        assert_eq!(at, RECORD);
        let f32_at = |name: &str| f32::from_le_bytes(out[found[name]..][..4].try_into().unwrap());
        let u16_at = |name: &str, i: usize| u16::from_le_bytes(out[found[name] + 2 * i..][..2].try_into().unwrap());
        assert_eq!((f32_at("period"), f32_at("part_scene"), f32_at("t_limiter")), (16.0, 1.0, 2.0));
        assert_eq!(f32_at("card"), 12.5);
        assert_eq!((u16_at("width", 0), u16_at("cap", 0), u16_at("steps", BORDERS[0].2)), (1920, 3, 1000));

        let text = okf::header(&[("cap", "60".into())]).into_bytes();
        let file: Vec<u8> = text.into_iter().chain(place_record(9, 1, 60, 3, 40, &tag, &f)).collect();
        let (_, frames) = okf::parse(&file).unwrap();
        assert_eq!((frames[0].flags, frames[0].near, frames[0].look[2], frames[0].work_us), (okf::FLAG_DISTURBED, 2, 32767, 11_500));
    }
}
