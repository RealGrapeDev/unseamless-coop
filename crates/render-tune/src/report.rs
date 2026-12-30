//! From frames to log lines (pure): the 10-second summary, the per-area table and the slow frames.

use std::collections::BTreeMap;

use crate::cause::{self, Usual};
use crate::frame::{self, BORDERS, Counters, DRAW_STEP, Frame, GROUPS, PARTS, Part, Place, Raw};
use crate::logfile::Weight;
use crate::shadow;
use crate::stats::{Spread, Typical};
use crate::timers::{TIMERS, Timer};

/// Frames of the first seconds after the player appears belong to the load.
const SETTLE_MS: f32 = 5_000.0;
/// Slow-frame lines per summary window; the rest are counted.
const SLOW_LINES: u32 = 8;
/// Areas remembered; later ones share one entry.
const AREAS_MAX: usize = 64;

/// `m60_43_36_00` for a map block id; `none` outside the world.
pub fn area_name(id: u32) -> String {
    match id {
        0 => "none".into(),
        u32::MAX => "other".into(),
        _ => {
            let [a, b, c, d] = id.to_be_bytes();
            format!("m{a:02}_{b:02}_{c:02}_{d:02}")
        }
    }
}

/// The open world is one map per tile: its tiles are put together four by four, so an area holds enough frames.
fn area_key(id: u32) -> u32 {
    let [a, b, c, d] = id.to_be_bytes();
    if a == 60 || a == 61 { u32::from_be_bytes([a, b & !3, c & !3, d & 0x0F]) } else { id }
}

#[derive(Clone, Debug, Default)]
struct Window {
    ms: f64,
    period: Spread,
    work: Spread,
    sim: Spread,
    draw: Spread,
    wait: Spread,
    mods: Spread,
    parts: [Spread; PARTS],
    own: Spread,
    gpu_behind: u32,
    slow: u32,
    /// The renderer's scene time with and without a far shadow being redrawn.
    scene_shadow: [Spread; 2],
    jumps: [Jumps; 2],
    timed: Timed,
}

/// The timed calls of one window; empty while nothing is timed.
#[derive(Clone, Debug, Default)]
struct Timed {
    /// Frames in which the scene's timer ran.
    frames: u32,
    each: [Spread; TIMERS],
    /// Calls per timer, and the part on the main thread in ms.
    calls: [u32; TIMERS],
    main: [f64; TIMERS],
    longest: [f32; TIMERS],
    /// The picture step without the scene: the menus' drawing and what else runs there.
    ui: Spread,
    /// From the end of the ray-tracing lists to the end of their step.
    rt_rest: Spread,
    /// The simulation up to step 72, step 73, and from step 74 on.
    halves: [Spread; 3],
    /// Recording summed over all threads: in the frame, and by the render thread after it.
    recorded: [Spread; 2],
    characters: [u64; 4],
}

/// The steps of one far shadow, in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Jumps {
    count: u32,
    sum: f32,
    max: f32,
}

#[derive(Clone, Debug, Default)]
struct Area {
    ms: f64,
    period: Spread,
    work: Spread,
    sim: Spread,
    draw: Spread,
    gpu_wait: Spread,
    wait: Spread,
    gpu_behind: u32,
    slow: u32,
}

/// Turns frames into lines.
pub struct Report {
    ticks_per_ms: f32,
    names: Vec<String>,
    window_ms: f64,
    place: Place,
    win: Window,
    usual: Usual,
    step_usual: Vec<Typical>,
    /// Summed main-thread time per group in this window.
    step_sum: Vec<f64>,
    lanes: Vec<(u32, f64)>,
    order: Vec<(usize, u32)>,
    prev: Option<Counters>,
    window_start: Option<Counters>,
    area: u32,
    in_world_ms: f32,
    areas: BTreeMap<u32, Area>,
    /// Frames outside the world, in the load after it, and frames that could not be cut.
    outside: u32,
    broken: u32,
    /// The last frame's period and work in ms, if it was counted.
    pub counted: Option<(f32, f32)>,
}

impl Report {
    pub fn new(ticks_per_ms: f32, names: Vec<String>, window_seconds: f32) -> Self {
        Self {
            ticks_per_ms,
            names,
            window_ms: window_seconds as f64 * 1000.0,
            place: Place::Unknown,
            win: Window::default(),
            usual: Usual::default(),
            step_usual: vec![Typical::default(); GROUPS],
            step_sum: vec![0.0; GROUPS],
            lanes: Vec::new(),
            order: Vec::with_capacity(GROUPS),
            prev: None,
            window_start: None,
            area: 0,
            in_world_ms: 0.0,
            areas: BTreeMap::new(),
            outside: 0,
            broken: 0,
            counted: None,
        }
    }

    pub fn set_place(&mut self, place: Place) {
        self.place = place;
    }

    fn name(&self, group: usize) -> &str {
        self.names.get(group).map_or("?", |s| s.as_str())
    }

    /// One frame. Lines go to `out`.
    pub fn frame(&mut self, raw: &Raw, out: &mut dyn FnMut(Weight, String)) {
        self.counted = None;
        let mut order = std::mem::take(&mut self.order);
        frame::main_order(raw, &mut order);
        let cut = frame::cut(raw, &order, self.place, self.ticks_per_ms);
        self.order = order;
        let before = self.prev.replace(raw.counters);
        let Some(f) = cut else {
            self.broken += 1;
            return;
        };
        if raw.area == 0 {
            self.outside += 1;
            self.in_world_ms = 0.0;
            self.usual = Usual::default();
            return;
        }
        self.in_world_ms += f.period;
        if self.in_world_ms < SETTLE_MS {
            self.outside += 1;
            return;
        }
        if raw.area != self.area {
            out(Weight::Routine, format!("area: {} (was {})", area_name(raw.area), area_name(self.area)));
            self.area = raw.area;
        }
        self.counted = Some((f.period, f.work));
        let slow = cause::is_slow(&f, &self.usual);
        let moves = before.map(|b| cause::moves(&b, &raw.counters)).unwrap_or_default();
        if slow {
            self.win.slow += 1;
            if self.win.slow <= SLOW_LINES {
                let mut top: Option<(usize, f32)> = None;
                frame::steps(&self.order, self.place, self.ticks_per_ms, |g, ms| {
                    let extra = ms - self.step_usual[g].get();
                    if top.is_none_or(|(_, best)| extra > best) {
                        top = Some((g, extra));
                    }
                });
                let step = top.map(|(g, ms)| (self.name(g), ms));
                let text = cause::likely(&f, &self.usual, &moves, step);
                out(
                    Weight::Routine,
                    format!(
                        "slow frame {:.1} ms (usual {:.1}) in {}: work {:.1}, sim {:.1}, scene {:.1}, gpuwait {:.1}, present {:.1}, wait {:.1}{}; likely: {text}",
                        f.period,
                        self.usual.period.get(),
                        area_name(raw.area),
                        f.work,
                        f.sim(),
                        f.part(Part::Scene),
                        f.part(Part::Submit),
                        f.part(Part::Present),
                        f.wait,
                        self.timed_text(raw)
                    ),
                );
            }
        }
        self.usual.add(&f);
        self.count(&f, raw, before, slow);
        if self.win.ms >= self.window_ms {
            self.summary(raw.area, &raw.counters, out);
        }
    }

    /// The timed calls of one frame, for a slow frame's line.
    fn timed_text(&self, raw: &Raw) -> String {
        let t = |t: Timer| raw.timers[t as usize];
        let ms = |ticks: u32| ticks as f32 / self.ticks_per_ms;
        if t(Timer::Scene).calls == 0 {
            return String::new();
        }
        let mut s = format!(
            "; timed: sync73 {:.1}, begin wait {:.1}, gpu wait {:.1}, limiter {:.1}, present {:.1}, rt lists {:.1}, deferred {:.1}",
            ms(t(Timer::Sync73).ticks),
            ms(t(Timer::BeginWait).ticks),
            ms(t(Timer::GpuWait).ticks),
            ms(t(Timer::Limiter).ticks),
            ms(t(Timer::Present).ticks),
            ms(t(Timer::RtLists).ticks),
            ms(t(Timer::Deferred).ticks)
        );
        let x = t(Timer::Textures);
        if x.calls > 0 {
            s.push_str(&format!(", {} textures {:.1} ({:.1} on the main thread)", x.calls, ms(x.ticks), ms(x.main)));
        }
        s
    }

    fn count_timed(&mut self, raw: &Raw) {
        let ticks_per_ms = self.ticks_per_ms;
        let ms = |ticks: u32| ticks as f32 / ticks_per_ms;
        let scene = raw.timers[Timer::Scene as usize];
        if scene.calls == 0 {
            return;
        }
        let w = &mut self.win.timed;
        w.frames += 1;
        for (i, t) in raw.timers.iter().enumerate() {
            w.each[i].add(ms(t.ticks));
            w.calls[i] += t.calls;
            w.main[i] += ms(t.main) as f64;
            w.longest[i] = w.longest[i].max(ms(t.longest));
        }
        frame::steps(&self.order, self.place, ticks_per_ms, |g, step| {
            if g == frame::PICTURE {
                w.ui.add((step - ms(scene.ticks)).max(0.0));
            }
        });
        let lists_end = raw.timers[Timer::RtLists as usize].end;
        // The step's end is its own stamp (or the next one's when probes run first).
        let step_end = self.order.iter().position(|(g, _)| *g == DRAW_STEP).and_then(|p| match self.place {
            Place::Start => self.order.get(p + 1),
            _ => self.order.get(p),
        });
        if let Some((_, end)) = step_end.filter(|(_, end)| lists_end > 0 && *end + 1 >= lists_end) {
            w.rt_rest.add(ms(*end + 1 - lists_end));
        }
        if let Some(h) = frame::halves(&self.order, self.place, ticks_per_ms) {
            w.halves.iter_mut().zip(h).for_each(|(s, v)| s.add(v));
        }
        if raw.recorded != [0, 0] {
            w.recorded.iter_mut().zip(raw.recorded).for_each(|(s, v)| s.add(ms(v)));
        }
        w.characters.iter_mut().zip(raw.counters.characters).for_each(|(s, v)| *s += v as u64);
    }

    fn timed_lines(&self, out: &mut dyn FnMut(Weight, String)) {
        let w = &self.win.timed;
        if w.frames == 0 {
            return;
        }
        let n = w.frames as f32;
        let at = |t: Timer| &w.each[t as usize];
        let l = |s: &Spread| format!("{:.2}/{:.2}/{:.2}", s.at(0.5), s.at(0.95), s.max());
        let p50 = |t: Timer| at(t).at(0.5);
        out(
            Weight::Routine,
            format!(
                "main thread waits p50/p95/max: for the recording (step 73) {}, for the render thread {}, for the graphics card {}, limiter {}; the wall is {}",
                l(at(Timer::Sync73)),
                l(at(Timer::BeginWait)),
                l(at(Timer::GpuWait)),
                l(at(Timer::Limiter)),
                cause::wall(p50(Timer::Limiter), p50(Timer::Sync73), p50(Timer::BeginWait), p50(Timer::GpuWait))
            ),
        );
        let present = Timer::Present as usize;
        let on_main = w.main[present] * 2.0 >= (w.each[present].mean() * n) as f64;
        out(
            Weight::Routine,
            format!(
                "timed p50/p95/max: frame begin {}, present {} ({:.2} calls a frame, {}), scene {}, menus and rest of the picture step {}, frame end {}; render thread after it {}",
                l(at(Timer::Begin)),
                l(at(Timer::Present)),
                w.calls[present] as f32 / n,
                if on_main { "main thread" } else { "another thread" },
                l(at(Timer::Scene)),
                l(&w.ui),
                l(at(Timer::End)),
                l(at(Timer::Deferred))
            ),
        );
        out(
            Weight::Routine,
            format!(
                "ray-tracing lists {}, rest of their step {}; simulation: steps 0-72 {}, step 73 {}, steps 74-124 {}; recording summed over threads: in the frame {}, after it {}",
                l(at(Timer::RtLists)),
                l(&w.rt_rest),
                l(&w.halves[0]),
                l(&w.halves[1]),
                l(&w.halves[2]),
                l(&w.recorded[0]),
                l(&w.recorded[1])
            ),
        );
        let tex = Timer::Textures as usize;
        let c = w.characters.map(|c| c as f32 / n);
        out(
            Weight::Routine,
            format!(
                "textures created: {}, {:.1} ms together, {:.1} ms on the main thread, longest {:.1}, most in one frame {:.1} ms; characters updated every frame {:.0}, 2nd {:.0}, 5th {:.0}, 30th {:.0}",
                w.calls[tex],
                w.each[tex].mean() * n,
                w.main[tex],
                w.longest[tex],
                w.each[tex].max(),
                c[0],
                c[1],
                c[2],
                c[3]
            ),
        );
    }

    fn count(&mut self, f: &Frame, raw: &Raw, before: Option<Counters>, slow: bool) {
        self.count_timed(raw);
        let behind = raw.counters.graphics && raw.counters.gpu_behind >= 2;
        let w = &mut self.win;
        w.ms += f.period as f64;
        w.period.add(f.period);
        w.work.add(f.work);
        w.sim.add(f.sim());
        w.draw.add(f.draw());
        w.wait.add(f.wait);
        w.mods.add(f.mods);
        w.own.add(f.own);
        for (s, ms) in w.parts.iter_mut().zip(f.parts) {
            s.add(ms);
        }
        w.gpu_behind += behind as u32;
        if raw.counters.shadows {
            w.scene_shadow[(raw.counters.shadow_work >= 0) as usize].add(f.part(Part::Scene));
            if let Some(b) = before.filter(|b| b.shadows) {
                for i in 0..2 {
                    if raw.counters.shadow_new[i] == b.shadow_new[i].wrapping_add(1)
                        && let Some(deg) = shadow::jump_degrees(b.shadow_dir[i], raw.counters.shadow_dir[i])
                    {
                        let j = &mut w.jumps[i];
                        j.count += 1;
                        j.sum += deg;
                        j.max = j.max.max(deg);
                    }
                }
            }
        }
        let (order, usual, sums) = (&self.order, &mut self.step_usual, &mut self.step_sum);
        frame::steps(order, self.place, self.ticks_per_ms, |g, ms| {
            usual[g].add(ms);
            sums[g] += ms as f64;
        });
        let lanes = &mut self.lanes;
        frame::lanes(raw, order, self.ticks_per_ms, |thread, ms| match lanes.iter_mut().find(|(t, _)| *t == thread) {
            Some((_, sum)) => *sum += ms as f64,
            None => lanes.push((thread, ms as f64)),
        });
        let mut key = area_key(raw.area);
        if self.areas.len() >= AREAS_MAX && !self.areas.contains_key(&key) {
            key = u32::MAX;
        }
        let a = self.areas.entry(key).or_default();
        a.ms += f.period as f64;
        a.period.add(f.period);
        a.work.add(f.work);
        a.sim.add(f.sim());
        a.draw.add(f.draw());
        a.gpu_wait.add(f.part(Part::Submit));
        a.wait.add(f.wait);
        a.gpu_behind += behind as u32;
        a.slow += slow as u32;
        if self.window_start.is_none() {
            self.window_start = before;
        }
    }

    fn summary(&mut self, area: u32, now: &Counters, out: &mut dyn FnMut(Weight, String)) {
        let n = self.win.period.count().max(1);
        let w = &self.win;
        let fps = n as f64 * 1000.0 / w.ms.max(1.0);
        let behind = w.gpu_behind as f32 / n as f32;
        let gpu_wait = w.parts[Part::Submit as usize].at(0.5);
        out(
            Weight::Routine,
            format!(
                "frames {n} in {}: {fps:.1} fps; period {}; work {}; sim {}; draw {}; limiter {}; gpuwait {}; card behind {:.0} %; slow {}; limited by the {}",
                area_name(area),
                w.period.line(),
                w.work.line(),
                w.sim.line(),
                w.draw.short(),
                w.wait.short(),
                w.parts[Part::Submit as usize].short(),
                behind * 100.0,
                w.slow,
                cause::limited(w.wait.at(0.5), behind, gpu_wait)
            ),
        );
        let mut parts = format!("parts p50/p95: mods {}", w.mods.short());
        for (part, name, _) in BORDERS {
            parts.push_str(&format!(", {name} {}", w.parts[part as usize].short()));
        }
        parts.push_str(&format!("; our code {} max {:.3}", w.own.short(), w.own.max()));
        out(Weight::Routine, parts);

        self.timed_lines(out);
        let mut by_step: Vec<(usize, f64)> = self.step_sum.iter().copied().enumerate().filter(|(_, ms)| *ms > 0.0).collect();
        by_step.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top: Vec<String> = by_step.iter().take(8).map(|(g, ms)| format!("{} {:.2}", self.name(*g), ms / n as f64)).collect();
        let mut lanes: Vec<String> = self.lanes.iter().map(|(_, ms)| format!("{:.2}", ms / n as f64)).collect();
        lanes.sort_by(|a, b| b.cmp(a));
        out(Weight::Routine, format!("steps, ms a frame: {}; other lanes at least: {}", top.join(", "), or_none(&lanes.join(" "))));

        if let Some(start) = self.window_start.filter(|s| s.graphics && now.graphics) {
            let b = now.blocks;
            out(
                Weight::Routine,
                format!(
                    "pipelines: +{} built, +{} failed, +{} dropped, {} held; video memory blocks: {}+{}+{}+{}, {:+} since the last summary (a new one has {}, {}, {}, {} MB)",
                    now.pso_built.wrapping_sub(start.pso_built),
                    now.pso_failed.wrapping_sub(start.pso_failed),
                    now.pso_dropped.wrapping_sub(start.pso_dropped),
                    now.pso_held,
                    b[0],
                    b[1],
                    b[2],
                    b[3],
                    b.iter().map(|n| *n as i32).sum::<i32>() - start.blocks.iter().map(|n| *n as i32).sum::<i32>(),
                    now.block_mb[0],
                    now.block_mb[1],
                    now.block_mb[2],
                    now.block_mb[3]
                ),
            );
        }
        if now.shadows {
            let [idle, busy] = &w.scene_shadow;
            let jump = |j: &Jumps| {
                if j.count == 0 { "none".to_string() } else { format!("{} of {:.2} degrees (largest {:.2})", j.count, j.sum / j.count as f32, j.max) }
            };
            let share = busy.count() as f32 * 100.0 / (busy.count() + idle.count()).max(1) as f32;
            out(
                Weight::Routine,
                format!(
                    "far shadows: steps 160-900 m {}, 900-4000 m {}; redrawn in {share:.0} % of frames; scene time {:.2} ms then, {:.2} ms otherwise",
                    jump(&w.jumps[0]),
                    jump(&w.jumps[1]),
                    busy.mean(),
                    idle.mean()
                ),
            );
        }
        if self.outside + self.broken > 0 {
            out(Weight::Routine, format!("not counted since the last summary: {} frames in menus and loads, {} unreadable", self.outside, self.broken));
        }
        self.win = Window::default();
        self.step_sum.fill(0.0);
        self.lanes.clear();
        self.window_start = Some(*now);
        (self.outside, self.broken) = (0, 0);
    }

    /// The table of all areas so far, the longest stays first. Routine: it comes round all evening, and the room kept
    /// for the lines that come once is not for it.
    pub fn areas(&self, out: &mut dyn FnMut(Weight, String)) {
        let mut all: Vec<(&u32, &Area)> = self.areas.iter().collect();
        all.sort_by(|a, b| b.1.ms.total_cmp(&a.1.ms));
        for (key, a) in all.iter().take(12) {
            let n = a.period.count().max(1);
            let behind = a.gpu_behind as f32 / n as f32;
            out(
                Weight::Routine,
                format!(
                    "area {}: {:.0} s, {:.1} fps, work {} (over 8.3 ms {:.0} %, 11.8 ms {:.0} %), sim {}, draw {}, gpuwait {}, card behind {:.0} %, slow {}, limited by the {}",
                    area_name(**key),
                    a.ms / 1000.0,
                    n as f64 * 1000.0 / a.ms.max(1.0),
                    a.work.line(),
                    a.work.over(8.3) * 100.0,
                    a.work.over(11.8) * 100.0,
                    a.sim.short(),
                    a.draw.short(),
                    a.gpu_wait.short(),
                    behind * 100.0,
                    a.slow,
                    cause::limited(a.wait.at(0.5), behind, a.gpu_wait.at(0.5))
                ),
            );
        }
    }
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "none seen" } else { s }
}

/// The groups whose neighbours tell where a probe runs ([`frame::place_of`]).
pub const PLACE_GROUPS: [usize; 3] = [DRAW_STEP, frame::DRAW_BEGIN, 0x9B];

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(i: u32, scene_ms: f32) -> Raw {
        let mut r = Raw { start: 0, limiter_read: true, main: 1, area: 0x3C2B_2400, ..Raw::default() };
        let mut t = 1_000;
        (r.at[0], r.thread[0]) = (t, 1);
        for (part, _, g) in BORDERS {
            t += if part == Part::Scene { (scene_ms * 10_000.0) as u32 } else { 5_000 };
            (r.at[g], r.thread[g]) = (t, 1);
        }
        r.next = (t + 20_000) as i64;
        let second = (i / 60) as f32;
        r.counters = Counters {
            graphics: true,
            gpu_behind: 1,
            shadows: true,
            shadow_work: if i % 60 < 6 { 2 } else { -1 },
            shadow_new: [i / 60, 0],
            shadow_dir: [[(second * 0.1).to_radians().sin(), -(second * 0.1).to_radians().cos(), 0.0], [0.0, -1.0, 0.0]],
            ..Counters::default()
        };
        r
    }

    fn run(frames: impl Iterator<Item = Raw>) -> (Report, Vec<String>) {
        let mut report = Report::new(10_000.0, (0..GROUPS).map(|g| format!("g{g:02x}")).collect(), 10.0);
        let mut lines = Vec::new();
        for r in frames {
            report.frame(&r, &mut |_, l| lines.push(l));
        }
        (report, lines)
    }

    #[test]
    fn a_window_gives_one_block_of_lines() {
        let (_, lines) = run((0..1_700).map(|i| raw(i, 4.0)));
        assert_eq!(lines.iter().filter(|l| l.starts_with("frames ")).count(), 1, "{lines:#?}");
        let main = lines.iter().find(|l| l.starts_with("frames ")).unwrap();
        assert!(main.contains("m60_43_36_00") && main.contains("limited by the limiter"), "{main}");
        let shadows = lines.iter().find(|l| l.starts_with("far shadows")).unwrap();
        assert!(shadows.contains("of 0.10 degrees") && shadows.contains("900-4000 m none"), "{shadows}");
        assert!(shadows.contains("redrawn in 10 %"), "{shadows}");
    }

    #[test]
    fn the_timed_calls_get_their_lines_only_when_something_is_timed() {
        let (_, lines) = run((0..1_700).map(|i| raw(i, 4.0)));
        assert!(!lines.iter().any(|l| l.contains("sync73") || l.contains("step 73")), "{lines:#?}");
        let timed = |i: u32| {
            let mut r = raw(i, if i == 1_200 { 60.0 } else { 4.0 });
            for (t, ticks) in [(Timer::Scene, 20_000), (Timer::Sync73, 9_000), (Timer::Present, 3_000), (Timer::Textures, 40_000)] {
                r.timers[t as usize] = crate::timers::Taken { ticks, main: if t == Timer::Present { 0 } else { ticks }, longest: ticks, calls: 1, end: 5 };
            }
            r.recorded = [30_000, 50_000];
            r.counters.characters = [10, 5, 3, 40];
            r
        };
        let (_, lines) = run((0..1_700).map(timed));
        let has = |parts: &[&str]| assert!(lines.iter().any(|l| parts.iter().all(|p| l.contains(p))), "{parts:?} in {lines:#?}");
        has(&["main thread waits", "(step 73) 0.9", "the wall is recording the picture"]);
        has(&["present 0.3", "1.00 calls a frame, another thread"]);
        has(&["in the frame 3.0", "after it 5.0"]);
        has(&["textures created", "every frame 10, 2nd 5, 5th 3, 30th 40"]);
        has(&["slow frame", "timed: sync73 0.9", "1 textures 4.0"]);
    }

    #[test]
    fn a_slow_frame_is_named_and_the_lines_are_capped() {
        let (_, lines) = run((0..1_500).map(|i| raw(i, if i > 1_000 && i % 25 == 0 { 40.0 } else { 4.0 })));
        let slow: Vec<_> = lines.iter().filter(|l| l.starts_with("slow frame")).collect();
        assert!(slow.len() <= 2 * SLOW_LINES as usize && !slow.is_empty());
        assert!(slow[0].contains("likely: recording the picture"), "{}", slow[0]);
    }

    /// Four hours with as many slow frames in every ten seconds as the cap allows end below the size at which the summaries
    /// stop. (Measured on 2026-12-29: 16 to 18 KB a minute, so about 4 MB in four hours.)
    #[test]
    fn four_hours_fit_into_the_log() {
        let bad = |i: u32| {
            let mut r = raw(i, if i > 700 && i.is_multiple_of(20) { 40.0 } else { 4.0 });
            for t in [Timer::Scene, Timer::Sync73, Timer::Present, Timer::Textures, Timer::RtLists, Timer::GpuWait] {
                r.timers[t as usize] = crate::timers::Taken { ticks: 20_000, main: 20_000, longest: 20_000, calls: 1, end: 5 };
            }
            (r.recorded, r.counters.characters) = ([30_000, 50_000], [10, 5, 3, 40]);
            r
        };
        let (_, lines) = run((0..3_000).map(bad));
        // The time in front and the line's end.
        let size = |l: &String| l.len() as u64 + 14;
        let blocks = lines.iter().filter(|l| l.starts_with("frames ")).count() as u64;
        let (slow, block): (Vec<_>, Vec<_>) = lines.iter().partition(|l| l.starts_with("slow frame"));
        assert!(blocks >= 2 && slow.len() >= SLOW_LINES as usize, "{blocks} blocks, {} slow frames", slow.len());
        // The log thread's own four lines of each block, and the table of up to 12 areas every two minutes, by their live sizes.
        let ten_seconds = block.iter().map(|l| size(l)).sum::<u64>() / blocks + 4 * 250 + SLOW_LINES as u64 * slow.iter().map(|l| size(l)).max().unwrap();
        let four_hours = 4 * 360 * ten_seconds + 4 * 30 * 12 * 240;
        let measure = crate::settings::Measure::default();
        assert_eq!(measure.summary_seconds, 10.0);
        assert!(four_hours > 4 << 20 && four_hours < ((measure.max_log_mb as u64) << 20) - (256 << 10), "{four_hours}");
    }

    #[test]
    fn menus_and_the_first_seconds_are_left_out() {
        let menu = |i| Raw { area: 0, ..raw(i, 4.0) };
        let (report, lines) = run((0..2_000).map(menu).chain((0..300).map(|i| raw(i, 4.0))));
        assert!(lines.is_empty(), "{lines:?}");
        assert!(report.areas.is_empty());
    }

    #[test]
    fn open_world_tiles_share_an_area() {
        assert_eq!(area_name(area_key(0x3C2B_2600)), "m60_40_36_00");
        assert_eq!(area_name(area_key(0x0A00_0000)), "m10_00_00_00");
        let (report, _) = run((0..1_000).map(|i| raw(i, 4.0)));
        let mut lines = Vec::new();
        report.areas(&mut |w, l| {
            assert_eq!(w, Weight::Routine);
            lines.push(l);
        });
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("area m60_40_36_00"), "{}", lines[0]);
    }
}
