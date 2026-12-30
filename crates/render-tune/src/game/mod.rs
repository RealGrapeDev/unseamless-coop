//! The game side: a frame-begin task on the main thread that closes the last frame's record and applies the fixes,
//! and a log thread that does everything slow.

#[cfg(feature = "profile-session")]
mod auto;
mod compare;
mod mem;
mod os;
mod overlap;
mod patch;
mod probes;
#[cfg(feature = "profile-session")]
mod profile;
mod reads;
mod timers;

use std::cell::UnsafeCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eldenring::cs::{CSTaskGroupIndex, CSTaskImp, WorldChrMan};
use eldenring::fd4::FD4TaskData;
use fromsoftware_shared::{FromStatic, SharedTaskImpExt};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HMODULE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::core::HSTRING;

use crate::ambient;
use crate::compare::{Compare, Do};
use crate::frame::{Place, Raw};
use crate::game::compare::State;
use crate::logfile::{self, Capped, LogFile, Weight};
use crate::report::Report;
use crate::settings::Settings;
use crate::shadow;
use crate::sites::{self, WATCHED};
use crate::stats::Typical;
use crate::timers::CALLS;
use crate::values::{self, Numbers, Step};
use crate::{Options, PARTS, Part, Refused, Ticks};

/// How long the game may take to bring its task system up.
const TASKS_WITHIN: Duration = Duration::from_secs(180);
/// The fixes look at their fields this often, in frames.
const LOOK_EVERY: u32 = 30;

static STARTED: OnceLock<Instant> = OnceLock::new();
static BEGIN: Mutex<Option<Begin>> = Mutex::new(None);
static HOST_TICKS: AtomicBool = AtomicBool::new(false);
/// Lines from the main thread for the log thread; only written when something changed.
static SAID: Mutex<Vec<(f64, String)>> = Mutex::new(Vec::new());
/// The main thread's id and the map block the player is on, for the log thread.
static MAIN: AtomicU32 = AtomicU32::new(0);
static AREA: AtomicU32 = AtomicU32::new(0);
/// Per fix: what the code comparison says (0 not compared, 1 the game's own, 2 changed) and what the host asked for
/// (0 nothing, 1 on, 2 off).
static CODE: [AtomicU8; PARTS] = [const { AtomicU8::new(0) }; PARTS];
static ASKED: [AtomicU8; PARTS] = [const { AtomicU8::new(0) }; PARTS];
/// The player is in the world and nobody else is.
static ALONE: AtomicBool = AtomicBool::new(false);
/// The path tracer's DLL is in the process: it reads and rebuilds the same ray-tracing shapes, so ours must keep off them.
static PATH_TRACER: AtomicBool = AtomicBool::new(false);
/// Another tool changed the frame limiter's code.
static LIMITER_CHANGED: AtomicBool = AtomicBool::new(false);

fn seconds() -> f64 {
    STARTED.get().map_or(0.0, |s| s.elapsed().as_secs_f64())
}

fn say(text: String) {
    if let Ok(mut said) = SAID.lock()
        && said.len() < 256
    {
        said.push((seconds(), text));
    }
}

/// A session that plays itself gets its pad; in every other start this does nothing.
#[cfg(feature = "profile-session")]
pub fn prepare_session() {
    auto::prepare();
}

pub fn set_part(part: Part, on: bool) {
    ASKED[part as usize].store(if on { 1 } else { 2 }, Ordering::Relaxed);
}

pub fn folder_of(module: usize) -> Option<std::path::PathBuf> {
    compare::module_path(Some(HMODULE(module as *mut _)))?.parent().map(Path::to_path_buf)
}

/// See [`crate::log_refused`].
pub fn log_refused(dll_dir: &Path, name: &str, why: &Refused) {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let data = logfile::data_dir(dll_dir);
    if let Ok(mut log) = LogFile::create(&data, unix, std::process::id(), 1) {
        log.line(seconds(), Weight::Proof, &format!("render-tune {} in {name}: nothing started and nothing changed: {}", env!("CARGO_PKG_VERSION"), why.text()));
    }
}

/// See [`crate::start`].
pub fn start(options: Options) -> Result<(), Refused> {
    mem::init().map_err(Refused::WrongGame)?;
    #[cfg(feature = "profile-session")]
    let session = crate::profile::session().map(|s| s.as_ref().map_err(|e| Refused::Session(e.clone()))).transpose()?;
    if let Some(why) = anticheat() {
        return Err(Refused::AntiCheat(why));
    }
    claim()?;
    let _ = STARTED.set(Instant::now());

    let data = logfile::data_dir(&options.dll_dir);
    let (settings, notes) = match std::fs::read_to_string(data.join("render_tune.toml")) {
        Ok(text) => Settings::parse(&text),
        Err(_) => (Settings::default(), Vec::new()),
    };
    #[cfg(feature = "profile-session")]
    let settings = if session.is_some() {
        let mut settings = settings;
        // A session needs the probes and the timed calls, and it is no time for a comparison (see profile.rs).
        (settings.measure.enabled, settings.measure.timed_calls, settings.measure.compare) = (true, true, false);
        settings.measure.max_log_mb = 64;
        settings
    } else {
        settings
    };
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut log = LogFile::create(&data, unix, std::process::id(), settings.measure.max_log_mb).map_err(|e| Refused::NoLog(e.kind().to_string()))?;
    header(&mut log, options.name, unix, &settings, &notes);

    let disk = compare::Disk::load(compare::module_path(None).as_deref(), mem::at(0x1_4000_0000));
    let mut watch = Watch { disk, states: vec![State::Unknown; WATCHED.len()], first: true };
    watch.check(&mut log);

    let mut ticks = 0i64;
    // SAFETY: a valid out pointer.
    let _ = unsafe { QueryPerformanceFrequency(&mut ticks) };
    let ticks_per_ms = (ticks.max(1) as f64 / 1000.0) as f32;
    log.line(seconds(), Weight::Proof, &format!("timing: one probe costs about {:.0} ns, {} groups", probes::cost(), crate::frame::GROUPS));

    let ring = RING.get_or_init(Ring::default);
    #[cfg_attr(not(feature = "profile-session"), allow(unused_mut))]
    let mut begin_state = Begin::new(&settings, ticks_per_ms);
    #[cfg(feature = "profile-session")]
    {
        begin_state.profile = session.map(|s| profile::Run::new(s, options.message));
    }
    *BEGIN.lock().unwrap_or_else(|p| p.into_inner()) = Some(begin_state);
    #[cfg(feature = "profile-session")]
    let files = session.map(|s| profile::Files::new(s, ticks_per_ms, &own_id()));
    HOST_TICKS.store(options.ticks == Ticks::Host, Ordering::Relaxed);
    let measure = settings.measure.clone();
    let writer = std::thread::Builder::new().name("render-tune log".into()).spawn(move || {
        // A fault in the log thread ends the log, nothing else.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let writer = Writer::new(log, watch, ring, ticks_per_ms, &measure);
            #[cfg(feature = "profile-session")]
            let writer = Writer { profile: files, ..writer };
            writer.run()
        }));
    });
    if writer.is_err() {
        return Err(Refused::NoLog("the log thread did not start".into()));
    }

    let Some(tasks) = wait_for_tasks() else {
        say("the game's task system did not come up: nothing is measured and nothing is changed".into());
        return Err(Refused::NoTasks);
    };
    if options.ticks == Ticks::OwnTask {
        std::mem::forget(tasks.run_recurring(|_: &FD4TaskData| begin(), CSTaskGroupIndex::FrameBegin));
    }
    if settings.measure.enabled {
        probes::register(tasks);
    }
    say(format!("tasks registered; the frame-begin task is {}", if options.ticks == Ticks::OwnTask { "our own" } else { "the host's" }));
    Ok(())
}

pub fn tick() {
    if HOST_TICKS.load(Ordering::Relaxed) {
        begin();
    }
}

/// The per-frame work, contained: a panic switches everything off instead of reaching the game.
fn begin() {
    // Never waits: nobody else holds this lock for longer than the start.
    let Ok(mut state) = BEGIN.try_lock() else { return };
    let Some(b) = state.as_mut() else { return };
    if catch_unwind(AssertUnwindSafe(|| b.frame())).is_err() {
        *state = None;
        let _ = catch_unwind(|| say("the frame task failed: measuring and fixes are off (values already written stay)".into()));
    }
}

/// Why this process must not be touched: the game was started through its anti-cheat.
fn anticheat() -> Option<String> {
    if os::foreign_modules().iter().any(|m| m.to_lowercase().starts_with("easyanticheat")) {
        return Some("an anti-cheat module is loaded".into());
    }
    // Our own launchers set this marker (one of them carries the protected starter's file name).
    if std::env::var_os(unseamless_core::LAUNCH_MARKER).is_some() {
        return None;
    }
    (parent_name()?.eq_ignore_ascii_case("start_protected_game.exe")).then(|| "started by the game's protected starter".into())
}

fn parent_name() -> Option<String> {
    let mut all: Vec<(u32, u32, String)> = Vec::new();
    // SAFETY: a ToolHelp walk with a correctly sized entry; the snapshot is closed again.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            all.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..n])));
            more = Process32NextW(snapshot, &mut e).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    let parent = all.iter().find(|p| p.0 == std::process::id())?.1;
    all.into_iter().find(|p| p.0 == parent).map(|p| p.2)
}

/// One copy of this library per process: the separate DLL and the co-op DLL can both carry it.
fn claim() -> Result<(), Refused> {
    let name = HSTRING::from(format!("Local\\unseamless-render-tune-{}", std::process::id()));
    // SAFETY: a named mutex with default security; the handle stays open for the process's life on purpose.
    unsafe {
        let mutex = CreateMutexW(None, false, &name);
        let there = GetLastError() == ERROR_ALREADY_EXISTS;
        match mutex {
            Ok(_) if !there => Ok(()),
            _ => Err(Refused::AlreadyActive),
        }
    }
}

fn wait_for_tasks() -> Option<&'static CSTaskImp> {
    let until = Instant::now() + TASKS_WITHIN;
    loop {
        // The SDK reports a singleton that is not registered yet as an error at once: ask again.
        match CSTaskImp::wait_for_instance(Duration::from_secs(1)) {
            Ok(t) => return Some(t),
            Err(_) if Instant::now() >= until => return None,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn header(log: &mut LogFile, name: &str, unix: u64, settings: &Settings, notes: &[String]) {
    let own = own_module().and_then(|m| compare::module_path(Some(m)));
    let file = own.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = own_id();
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    for line in [
        format!("render-tune {} in {name}: {file} sha256 {id}; unix time {unix}, process {}", env!("CARGO_PKG_VERSION"), std::process::id()),
        format!("game: ELDEN RING 2.7.2.0 (header checked); {cores} logical processors"),
        format!("settings: {}", settings.line()),
    ] {
        log.line(0.0, Weight::Proof, &line);
    }
    for note in notes {
        log.line(0.0, Weight::Proof, note);
    }
}

/// The first half of the SHA-256 of the file this code came from.
fn own_id() -> String {
    own_module().and_then(|m| compare::module_path(Some(m))).and_then(|p| std::fs::read(p).ok()).map_or_else(
        || "unknown".to_string(),
        |b| Sha256::digest(&b)[..8].iter().map(|x| format!("{x:02x}")).collect(),
    )
}

fn own_module() -> Option<HMODULE> {
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
    };
    let mut m = HMODULE::default();
    // SAFETY: asks which module holds one of our own functions.
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(own_module as *const () as *const u16),
            &mut m,
        )
    }
    .ok()?;
    Some(m)
}

// ---- main thread -----------------------------------------------------------------------------

/// One value fix with its switch.
struct Tuned<F> {
    fix: F,
    /// Wanted by the settings or the host.
    on: bool,
    /// Off for the rest of the run: a value or the code was not what it has to be.
    ended: bool,
    /// Lines written about it (a value that is written again and again must not fill the log).
    lines: u32,
}

impl<F> Tuned<F> {
    fn new(fix: F, on: bool) -> Self {
        Self { fix, on, ended: false, lines: 0 }
    }

    /// The host's wish, taken once; `true` when the part was just switched off.
    fn asked(&mut self, part: Part) -> bool {
        match ASKED[part as usize].swap(0, Ordering::Relaxed) {
            1 => self.on = true,
            2 => return std::mem::replace(&mut self.on, false),
            _ => {}
        }
        false
    }

    fn say(&mut self, text: String) {
        self.lines += 1;
        if self.lines <= 40 {
            say(text);
        }
    }
}

struct Begin {
    found: reads::Found,
    frames: u32,
    start: i64,
    begin: i64,
    limiter_read: bool,
    own: u32,
    area: u32,
    ticks_per_ms: f32,
    measure: bool,
    /// The real frame time, for the shadow age.
    period: Typical,
    placing: Option<probes::Placing>,
    marks: Tuned<ambient::Fix>,
    shadows: Tuned<shadow::Fix>,
    wish: shadow::Wish,
    cutscene: bool,
    blocks: Tuned<Numbers<3>>,
    pipelines: Tuned<Numbers<9>>,
    rays: Tuned<Numbers<2>>,
    overlap: Tuned<Vec<patch::Patch>>,
    timed: Tuned<Vec<patch::Patch>>,
    /// The page with the steps to our functions: made once, when the first call is replaced.
    steps: Option<patch::Steps>,
    /// Frames in the world so far; the calls are replaced after the first seconds, when other tools are done.
    in_world: u32,
    /// Only in a profiling session.
    #[cfg(feature = "profile-session")]
    profile: Option<profile::Run>,
}

/// Frames in the world before a call of the game is replaced.
const CALLS_AFTER: u32 = 300;

/// The sets of numbers a fix has written, as text.
fn block_text(v: &[u32; 3]) -> String {
    format!("{} / {} / {} MB", v[0] >> 20, v[1] >> 20, v[2] >> 20)
}

fn age_text(v: &[u32; 9]) -> String {
    format!("over {} pipelines {} frames, over {} {}, over {} {}", v[0], v[1], v[3], v[4], v[6], v[7])
}

fn ray_text(v: &[u32; 2]) -> String {
    format!("distance x{}, occlusion rays x{}", f32::from_bits(v[0]), f32::from_bits(v[1]))
}

/// One look at a fix that is only numbers.
fn look_at_numbers<const N: usize>(t: &mut Tuned<Numbers<N>>, part: Part, name: &str, fields: Option<[usize; N]>, text: fn(&[u32; N]) -> String) {
    let off = t.asked(part);
    if t.ended || (!t.on && !off) {
        return;
    }
    let Some(fields) = fields else { return };
    let read = || {
        let mut out = [0u32; N];
        for (o, at) in out.iter_mut().zip(fields) {
            *o = mem::u32_at(at)?;
        }
        Some(out)
    };
    let Some(seen) = read() else { return };
    let write = |v: &[u32; N]| {
        for ((at, new), old) in fields.iter().zip(v).zip(&seen) {
            if new != old {
                // SAFETY: main thread, frame-begin task; the way to the fields, their landmarks and all their values
                // were read just above.
                unsafe { mem::write_u32(*at, *new) };
            }
        }
    };
    let code = CODE[part as usize].load(Ordering::Relaxed);
    let step = if off || code == 2 { t.fix.undo(seen) } else if code == 1 { t.fix.step(seen) } else { return };
    match step {
        Step::Keep | Step::Elsewhere => {}
        Step::Write(v) => {
            write(&v);
            t.say(format!("{name}: {} -> {} (reads back {})", text(&seen), text(&v), if read() == Some(v) { "right" } else { "WRONG" }));
        }
        Step::Off { why, restore } => {
            if let Some(v) = restore {
                write(&v);
            }
            let why = if code == 2 { "the game code that reads the numbers was changed by another tool" } else { why };
            t.say(format!("{name}: OFF, {why} (seen {}, {})", text(&seen), if restore.is_some() { "the game's put back" } else { "nothing written" }));
            t.ended = !off;
        }
    }
}

impl Begin {
    fn new(s: &Settings, ticks_per_ms: f32) -> Self {
        Self {
            found: reads::Found::default(),
            frames: 0,
            start: 0,
            begin: 0,
            limiter_read: false,
            own: 0,
            area: 0,
            ticks_per_ms,
            measure: s.measure.enabled,
            period: Typical::default(),
            placing: s.measure.enabled.then(probes::Placing::default),
            marks: Tuned::new(ambient::Fix::default(), s.ambient.plain_boxes),
            shadows: Tuned::new(shadow::Fix::default(), s.far_shadows.smooth),
            wish: shadow::Wish {
                max_age_seconds: s.far_shadows.max_age_seconds,
                near_degrees: s.far_shadows.near_degrees,
                far_degrees: s.far_shadows.far_degrees,
            },
            cutscene: false,
            blocks: Tuned::new(Numbers::new(values::BLOCKS, values::SMALL_BLOCKS, &[]), s.hitches.small_blocks),
            pipelines: Tuned::new(Numbers::new(values::PIPELINES, values::KEPT_PIPELINES, &[]), s.hitches.keep_pipelines),
            rays: Tuned::new(
                Numbers::new(
                    values::RAYS,
                    [s.ray_tracing.distance.to_bits(), if s.ray_tracing.two_rays { 0.5f32.to_bits() } else { values::RAYS[1] }],
                    &values::OTHER_RAYS,
                ),
                s.ray_tracing.light_profile,
            ),
            overlap: Tuned::new(Vec::new(), s.ray_tracing.overlap_updates),
            timed: Tuned::new(Vec::new(), s.measure.enabled && s.measure.timed_calls),
            steps: None,
            in_world: 0,
            #[cfg(feature = "profile-session")]
            profile: None,
        }
    }

    fn frame(&mut self) {
        #[cfg(feature = "profile-session")]
        if let Some(p) = &mut self.profile {
            p.boundary();
        }
        let now = probes::now();
        let last_end = probes::last_end();
        // The limiter's stamp belongs to this frame only when it lies between the last step and now.
        let limiter = reads::limiter_end(&self.found).filter(|t| *t <= now && *t > self.begin && *t >= last_end);
        let start = limiter.unwrap_or(now);
        if self.start != 0 {
            let ms = (start - self.start) as f32 / self.ticks_per_ms;
            if self.area != 0 && ms < 200.0 {
                self.period.add(ms);
            }
            if self.measure {
                self.close(start);
            }
        } else {
            MAIN.store(probes::thread_id(), Ordering::Relaxed);
        }
        (self.start, self.begin, self.limiter_read) = (start, now, limiter.is_some());

        if self.frames.is_multiple_of(10) {
            let players;
            (self.area, players) = area();
            AREA.store(self.area, Ordering::Relaxed);
            ALONE.store(self.area != 0 && players == 1, Ordering::Relaxed);
        }
        #[cfg(feature = "profile-session")]
        if let Some(p) = &mut self.profile {
            p.limiter_changed = LIMITER_CHANGED.load(Ordering::Relaxed);
            p.frame(self.area, reads::characters().map_or(0, |c| c[0]));
        }
        self.in_world = self.in_world.saturating_add((self.area != 0) as u32);
        if self.frames.is_multiple_of(LOOK_EVERY) {
            self.found = reads::find();
            self.look_at_marks();
            self.look_at_shadows();
            look_at_numbers(&mut self.blocks, Part::SmallBlocks, "video memory blocks", reads::block_sizes(), block_text);
            look_at_numbers(&mut self.pipelines, Part::KeepPipelines, "pipelines kept", reads::pipeline_ages(), age_text);
            look_at_numbers(&mut self.rays, Part::LightRayTracing, "light ray tracing", reads::rays(), ray_text);
            self.look_at_calls();
        }
        if !self.overlap.fix.is_empty()
            && let Err(why) = overlap::between_frames()
        {
            self.end_overlap(&why);
            self.overlap.ended = true;
        }
        self.frames = self.frames.wrapping_add(1);
        if self.area != 0
            && let Some(placing) = &mut self.placing
            && let Some(place) = placing.step(reads::counter_address(&self.found))
        {
            self.placing = None;
            say(match place {
                Place::End => "probes run after the game's own work in their step (measured on the renderer's frame counter)".into(),
                Place::Start => "probes run before the game's own work in their step: every part is shifted by one step to fit".into(),
                Place::Unknown => "where the probes run in their step could not be measured: the end is assumed".to_string(),
            });
        }
        self.own = (probes::now() - now).clamp(0, u32::MAX as i64) as u32;
    }

    /// Hand the finished frame to the log thread.
    fn close(&mut self, next: i64) {
        let Some(ring) = RING.get() else { return };
        let counters = reads::counters(&self.found);
        #[cfg(feature = "profile-session")]
        let tag = self.profile.as_ref().map(|p| p.tag());
        let (start, begin, limiter_read, own, area) = (self.start, self.begin, self.limiter_read, self.own, self.area);
        let filled = ring.push(|raw| {
            (raw.start, raw.next, raw.limiter_read, raw.own, raw.area) = (start, next, limiter_read, own, area);
            raw.main = probes::thread_id();
            raw.counters = counters;
            raw.timers = timers::take(start);
            raw.recorded = timers::recorded();
            #[cfg(feature = "profile-session")]
            {
                raw.tag = tag;
            }
            probes::take(raw);
            raw.at[0] = u32::try_from(begin - start + 1).unwrap_or(0);
            raw.thread[0] = raw.main;
        });
        if !filled {
            // The log thread is behind: the frame is dropped, its stamps must still go.
            probes::take(&mut Raw::default());
            timers::take(start);
        }
    }

    /// The two parts that replace calls: put them in place once everything else in the process has settled, take them
    /// out when they are switched off or when another tool changed the code around them.
    fn look_at_calls(&mut self) {
        let off = self.timed.asked(Part::TimedCalls);
        if off && !self.timed.fix.is_empty() {
            let (all, back) = (self.timed.fix.len(), self.timed.fix.drain(..).filter(patch::undo).count());
            self.timed.say(format!("timed calls: off, {back} of {all} calls are the game's again"));
        }
        if self.overlap.asked(Part::OverlapUpdates) {
            self.end_overlap("switched off");
        }
        let code = CODE[Part::OverlapUpdates as usize].load(Ordering::Relaxed);
        if code == 2 && self.overlap.on && !self.overlap.ended {
            self.end_overlap("the game code it relies on was changed by another tool (see the lines about game code)");
            self.overlap.ended = true;
        }
        if PATH_TRACER.load(Ordering::Relaxed) && !(self.overlap.ended && self.rays.ended) {
            const WHY: &str = "the path tracer (erpt.dll) is in the process";
            if self.overlap.on && !self.overlap.ended {
                self.end_overlap(WHY);
            }
            if self.rays.on && !self.rays.ended {
                say(format!("light ray tracing: off, {WHY}"));
                // Taken back at the next look at its numbers, which ends the part as well.
                set_part(Part::LightRayTracing, false);
            }
            (self.overlap.ended, self.rays.ended) = (true, !self.rays.on);
        }
        if !self.overlap.fix.iter().all(patch::holds) {
            self.end_overlap("a call we had replaced was changed again by somebody else");
            self.overlap.ended = true;
        }
        if self.in_world < CALLS_AFTER {
            return;
        }
        let timed = self.timed.on && !self.timed.ended && self.timed.fix.is_empty();
        let overlap = self.overlap.on && !self.overlap.ended && self.overlap.fix.is_empty() && code == 1;
        if !timed && !overlap {
            return;
        }
        if self.steps.is_none() {
            let mut ours = timers::stand_ins(probes::thread_id());
            ours.extend(overlap::stand_ins());
            self.steps = mem::image().and_then(|(base, size)| patch::Steps::new(base, size, &ours));
        }
        let Some(steps) = &self.steps else {
            (self.timed.ended, self.overlap.ended) = (true, true);
            say("no free memory near the game: no call is timed and the ray-tracing updates stay the game's".into());
            return;
        };
        if timed {
            let mut refused = Vec::new();
            for (i, (_, call)) in CALLS.iter().enumerate() {
                // SAFETY: step `i` leads to the stand-in for this call's own target (`timers::stand_ins`).
                match unsafe { patch::place(call, steps, i) } {
                    Ok(p) => self.timed.fix.push(p),
                    Err(why) => refused.push(format!("{} at {:#x}: {why}", call.name, call.at)),
                }
            }
            let placed = self.timed.fix.len();
            self.timed.say(format!("timed calls: {placed} of {} in place", CALLS.len()));
            for r in refused {
                self.timed.say(format!("timed calls: left alone, {r}"));
            }
            self.timed.ended = placed == 0;
        }
        if overlap {
            for (i, call) in [sites::LOOP, sites::UPDATE].iter().enumerate() {
                // SAFETY: the steps behind the timers' lead to the stand-ins in this order (`overlap::stand_ins`). No
                // ray-tracing job runs at the frame start: the main thread waits for all of them inside their step.
                match unsafe { patch::place(call, steps, CALLS.len() + i) } {
                    Ok(p) => self.overlap.fix.push(p),
                    Err(why) => {
                        self.end_overlap(&format!("{} at {:#x} {why}", call.name, call.at));
                        self.overlap.ended = true;
                        return;
                    }
                }
            }
            overlap::switch(true);
            self.overlap.say("ray-tracing updates: overlapped from now on (both calls in place, scratch memory is made as it is needed)".into());
        }
    }

    /// The game's own updates again, from this frame on.
    fn end_overlap(&mut self, why: &str) {
        overlap::switch(false);
        let (all, back) = (self.overlap.fix.len(), self.overlap.fix.drain(..).filter(patch::undo).count());
        self.overlap.say(format!("ray-tracing updates: the game's own way, {why} ({back} of {all} replaced calls put back)"));
    }

    fn look_at_marks(&mut self) {
        let off = self.marks.asked(Part::PlainLightBoxes);
        if self.marks.ended || (!self.marks.on && !off) {
            return;
        }
        let Some(at) = reads::box_marks() else { return };
        let Some(seen) = mem::u8_at(at) else { return };
        let code = CODE[Part::PlainLightBoxes as usize].load(Ordering::Relaxed);
        let step = if off || code == 2 { self.marks.fix.undo(seen) } else if code == 1 { self.marks.fix.step(seen) } else { return };
        match step {
            ambient::Step::Keep => {}
            ambient::Step::Write(v) => {
                // SAFETY: main thread, frame-begin task; manager, vtable and value were read just above.
                unsafe { mem::write_u8(at, v) };
                let after = mem::u8_at(at).map(u32::from);
                self.marks.say(format!("light boxes: marks {seen} -> {v} (reads back {}): every box is drawn plainly", show(after)));
            }
            ambient::Step::Off { why, restore } => {
                if let Some(v) = restore {
                    // SAFETY: as above; the field still holds the value we wrote.
                    unsafe { mem::write_u8(at, v) };
                }
                let why = if code == 2 { "the game code that reads the value was changed by another tool" } else { why };
                self.marks.say(format!("light boxes: OFF, {why} (marks {seen:#x}, {})", if restore.is_some() { "put back to 1" } else { "nothing written" }));
                self.marks.ended = !off;
            }
        }
    }

    fn look_at_shadows(&mut self) {
        let off = self.shadows.asked(Part::SmoothFarShadows);
        if self.shadows.ended || (!self.shadows.on && !off) {
            return;
        }
        let Some(s) = self.found.shadows else { return };
        let Some(seen) = reads::shadow_values(s) else { return };
        let code = CODE[Part::SmoothFarShadows as usize].load(Ordering::Relaxed);
        let fps = (self.area != 0 && self.period.ready()).then(|| 1000.0 / self.period.get().max(0.1));
        let step = if off || code == 2 {
            self.shadows.fix.undo(seen)
        } else if code == 1 {
            self.shadows.fix.step(seen, &self.wish, fps)
        } else {
            return;
        };
        let cutscene = step == shadow::Step::Cutscene;
        if cutscene != self.cutscene {
            self.cutscene = cutscene;
            self.shadows.say(format!("far shadows: the game's cutscene values are {}", if cutscene { "in; left alone" } else { "gone" }));
        }
        match step {
            shadow::Step::Keep | shadow::Step::Cutscene => {}
            shadow::Step::Write(v) => {
                write_shadows(s, &v);
                let fps = fps.map_or_else(|| "60 fps assumed".to_string(), |f| format!("at {f:.0} fps"));
                self.shadows.say(format!(
                    "far shadows: {} -> {} ({fps}; reads back {})",
                    shadow_text(&seen),
                    shadow_text(&v),
                    if reads::shadow_values(s) == Some(v) { "right" } else { "WRONG" }
                ));
            }
            shadow::Step::Off { why, restore } => {
                if let Some(v) = restore {
                    write_shadows(s, &v);
                }
                let why = if code == 2 { "the game code that reads the values was changed by another tool" } else { why };
                self.shadows.say(format!(
                    "far shadows: OFF, {why} (values {}, {})",
                    shadow_text(&seen),
                    if restore.is_some() { "the game's put back" } else { "nothing written" }
                ));
                self.shadows.ended = !off;
            }
        }
    }
}

/// Write the three values that differ from the game's (the first two angle limits are never touched).
fn write_shadows(s: usize, v: &shadow::Values) {
    let (age, angle) = reads::shadow_fields(s);
    // SAFETY: main thread, frame-begin task; the scene, its landmarks and all five values were read by the caller in
    // this same task, and nothing of the game ran since.
    unsafe {
        mem::write_u32(age, v.age as u32);
        mem::write_u32(angle[2], v.angle[2]);
        mem::write_u32(angle[3], v.angle[3]);
    }
}

fn shadow_text(v: &shadow::Values) -> String {
    let d = v.angle.map(|b| f32::from_bits(b).to_degrees());
    format!("{} frames / {:.2} / {:.2} degrees", v.age, d[2], d[3])
}

fn show(v: Option<u32>) -> String {
    v.map_or_else(|| "nothing".into(), |v| v.to_string())
}

/// The map block the player stands on (0 without a player) and the number of players in the world.
fn area() -> (u32, usize) {
    // SAFETY: main thread inside a task, as the SDK asks; the reference does not leave this function.
    match unsafe { WorldChrMan::instance() } {
        // The set is only counted: another player's character may still be loading.
        Ok(w) => (w.main_player.as_ref().map_or(0, |p| i32::from(p.current_block_id) as u32), w.player_chr_set.characters().count()),
        Err(_) => (0, 0),
    }
}

// ---- frames on their way to the log thread -----------------------------------------------------

static RING: OnceLock<Ring> = OnceLock::new();
const SLOTS: usize = 256;

/// One writer (the frame-begin task), one reader (the log thread), no lock, no allocation after the start.
struct Ring {
    slots: Box<[UnsafeCell<Raw>]>,
    written: AtomicUsize,
    read: AtomicUsize,
    dropped: AtomicU32,
}

// SAFETY: a slot is touched by the writer only while `written - read < SLOTS` says it is free, and by the reader only
// while `read < written` says it is full; the release/acquire pairs on the two counters hand it over.
unsafe impl Sync for Ring {}
// SAFETY: plain data.
unsafe impl Send for Ring {}

impl Default for Ring {
    fn default() -> Self {
        Self {
            slots: (0..SLOTS).map(|_| UnsafeCell::new(Raw::default())).collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicU32::new(0),
        }
    }
}

impl Ring {
    fn push(&self, fill: impl FnOnce(&mut Raw)) -> bool {
        let at = self.written.load(Ordering::Relaxed);
        if at.wrapping_sub(self.read.load(Ordering::Acquire)) >= SLOTS {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        // SAFETY: the slot is free (see the `Sync` note) and this is the only writer.
        fill(unsafe { &mut *self.slots[at % SLOTS].get() });
        self.written.store(at.wrapping_add(1), Ordering::Release);
        true
    }

    fn pop(&self, take: impl FnOnce(&Raw)) -> bool {
        let at = self.read.load(Ordering::Relaxed);
        if at == self.written.load(Ordering::Acquire) {
            return false;
        }
        // SAFETY: the slot is full (see the `Sync` note) and this is the only reader.
        take(unsafe { &*self.slots[at % SLOTS].get() });
        self.read.store(at.wrapping_add(1), Ordering::Release);
        true
    }
}

// ---- log thread ----------------------------------------------------------------------------------

/// The comparison of the watched game code with the file on disk.
struct Watch {
    disk: compare::Disk,
    states: Vec<State>,
    first: bool,
}

impl Watch {
    fn check(&mut self, log: &mut LogFile) {
        let mut same = 0;
        for (site, old) in WATCHED.iter().zip(&mut self.states) {
            let new = self.disk.check(site);
            same += (new == State::Vanilla) as u32;
            if new != *old || (self.first && new == State::Unknown) {
                let text = match &new {
                    State::Vanilla if self.first => None,
                    State::Vanilla => Some("the game's own again".to_string()),
                    State::Unknown => Some("could not be compared".to_string()),
                    State::Changed(what) => Some(format!("CHANGED by another tool, {what}")),
                };
                if let Some(text) = text {
                    log.line(seconds(), Weight::Proof, &format!("game code: {} at {:#x}: {text}", site.name, 0x1_4000_0000u64 + site.rva as u64));
                }
                *old = new;
            }
        }
        if self.first {
            log.line(seconds(), Weight::Proof, &format!("game code: {same} of {} watched places are the game's own", WATCHED.len()));
            let call = mem::read::<5>(mem::at(0x1_4000_0000) + sites::UPDATE_CALL.rva as usize);
            let text = if call == Some(sites::UPDATE.bytes()) { "is the game's own call" } else { "is NOT the game's own call" };
            log.line(seconds(), Weight::Proof, &format!("ray-tracing update call at 0x141ac334d {text}"));
            self.first = false;
        }
        let limiter = WATCHED.iter().position(|s| s.name == "frame limiter").map(|i| &self.states[i]);
        LIMITER_CHANGED.store(!matches!(limiter, Some(State::Vanilla)), Ordering::Relaxed);
        // Each fix needs the code that reads its values unchanged.
        let ok = |need: &[sites::Site]| {
            let all: Vec<&State> = WATCHED.iter().zip(&self.states).filter(|(s, _)| need.contains(s)).map(|(_, st)| st).collect();
            if all.iter().any(|s| matches!(s, State::Changed(_))) {
                2
            } else if all.len() == need.len() && all.iter().all(|s| **s == State::Vanilla) {
                1
            } else {
                0
            }
        };
        CODE[Part::PlainLightBoxes as usize].store(ok(&[sites::BOX_LIST, sites::BOX_DRAW]), Ordering::Relaxed);
        CODE[Part::SmoothFarShadows as usize].store(ok(&[sites::SHADOW_RULE]), Ordering::Relaxed);
        CODE[Part::OverlapUpdates as usize].store(ok(&sites::OVERLAP), Ordering::Relaxed);
        CODE[Part::SmallBlocks as usize].store(ok(&[sites::BLOCK_NEW, sites::BLOCK_USE]), Ordering::Relaxed);
        CODE[Part::KeepPipelines as usize].store(ok(&[sites::PIPELINE_DROP]), Ordering::Relaxed);
        // These two rely on no code: a changed call is left alone by itself, and the rays are only read as numbers.
        CODE[Part::LightRayTracing as usize].store(1, Ordering::Relaxed);
        CODE[Part::TimedCalls as usize].store(1, Ordering::Relaxed);
    }
}

/// Something that comes round again.
struct Every {
    next: Instant,
    every: Duration,
}

impl Every {
    fn new(first: f32, every: f32) -> Self {
        Self { next: Instant::now() + Duration::from_secs_f32(first), every: Duration::from_secs_f32(every) }
    }

    fn due(&mut self) -> bool {
        let now = Instant::now();
        let due = now >= self.next;
        if due {
            self.next = now + self.every;
        }
        due
    }
}

/// What the light-box looks add up to between two summaries.
#[derive(Default)]
struct BoxLooks {
    looks: u32,
    condition: u32,
    /// Times the dark condition began.
    began: u32,
    entered: u32,
    last: ambient::Finding,
}

struct Writer {
    log: LogFile,
    watch: Watch,
    ring: &'static Ring,
    report: Report,
    measure: bool,
    window: f32,
    threads: os::Threads,
    card: Option<os::Card>,
    values: Vec<String>,
    boxes: BoxLooks,
    /// The lines that can repeat all evening: the dark condition's and the values'.
    dark_lines: Capped,
    value_lines: Capped,
    frames: u32,
    stamp: (u64, Instant),
    /// The on/off comparison and its own reading of the card.
    compare: Option<(Compare, Option<os::Card>, f64)>,
    /// The number of ray-tracing updates at the last look and when it last moved.
    updates_seen: (u32, f64),
    /// Only in a profiling session.
    #[cfg(feature = "profile-session")]
    profile: Option<profile::Files>,
}

impl Writer {
    fn new(log: LogFile, watch: Watch, ring: &'static Ring, ticks_per_ms: f32, m: &crate::settings::Measure) -> Self {
        Self {
            log,
            watch,
            ring,
            report: Report::new(ticks_per_ms, probes::names(), m.summary_seconds),
            measure: m.enabled,
            window: m.summary_seconds,
            threads: os::Threads::default(),
            card: None,
            values: Vec::new(),
            boxes: BoxLooks::default(),
            dark_lines: Capped::new(),
            value_lines: Capped::new(),
            frames: 0,
            stamp: (os::time_stamp(), Instant::now()),
            compare: (m.enabled && m.compare).then(|| (Compare::new("overlapped ray-tracing updates"), None, 0.0)),
            updates_seen: (0, f64::MIN),
            #[cfg(feature = "profile-session")]
            profile: None,
        }
    }

    fn run(mut self) {
        // SAFETY: our own thread's pseudo handle.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        let mut modules = Every::new(30.0, 600.0);
        // Other tools hook the game in its first seconds: look again soon, then now and then.
        let mut code = Every::new(5.0, 60.0);
        let mut values = Every::new(3.0, 5.0);
        let mut scan = Every::new(5.0, 30.0);
        let mut system = Every::new(self.window, self.window);
        let mut boxes = Every::new(5.0, 1.0);
        let mut areas = Every::new(120.0, 120.0);
        let mut tracer = Every::new(0.0, 1.0);
        let mut known: Vec<String> = Vec::new();
        loop {
            self.drain();
            self.compare();
            timers::learn_chunks();
            #[cfg(feature = "profile-session")]
            if let Some(p) = &mut self.profile {
                p.work();
            }
            if tracer.due() && !PATH_TRACER.load(Ordering::Relaxed) && os::loaded(windows::core::w!("erpt.dll")) {
                PATH_TRACER.store(true, Ordering::Relaxed);
                self.compare = None;
                self.log.line(seconds(), Weight::Proof, "the path tracer (erpt.dll) is in the process: the overlapped ray-tracing updates and the light ray-tracing profile switch off");
            }
            if modules.due() {
                let mut now = os::foreign_modules();
                now.sort_unstable();
                now.dedup();
                let new: Vec<&str> = now.iter().filter(|m| !known.contains(m)).map(|s| s.as_str()).collect();
                if !new.is_empty() {
                    self.log.line(seconds(), Weight::Proof, &format!("modules not from Windows: {}", new.join(", ")));
                }
                // The start-up check runs before the game's own code; an anti-cheat that came later ends everything.
                if now.iter().any(|m| m.to_lowercase().starts_with("easyanticheat")) {
                    ASKED.iter().for_each(|a| a.store(2, Ordering::Relaxed));
                    self.measure = false;
                    self.log.line(seconds(), Weight::Proof, "an anti-cheat module is loaded: the fixes are taken back and the measuring stops");
                }
                known = now;
            }
            if code.due() {
                self.watch.check(&mut self.log);
            }
            if values.due() {
                self.values();
            }
            if self.measure {
                if scan.due() {
                    self.threads.scan(MAIN.load(Ordering::Relaxed));
                    if self.card.is_none() {
                        self.card = os::Card::find();
                    }
                }
                if boxes.due() && AREA.load(Ordering::Relaxed) != 0 {
                    self.boxes();
                }
                if system.due() {
                    self.system();
                }
                if areas.due() {
                    let (log, report) = (&mut self.log, &self.report);
                    report.areas(&mut |w, l| log.line(seconds(), w, &l));
                }
            }
            self.log.flush();
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn drain(&mut self) {
        let said = SAID.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
        for (at, text) in said {
            self.log.line(at, Weight::Proof, &text);
        }
        self.report.set_place(probes::place());
        let (log, report, frames, compare) = (&mut self.log, &mut self.report, &mut self.frames, &mut self.compare);
        #[cfg(feature = "profile-session")]
        let profile = &mut self.profile;
        while self.ring.pop(|raw| {
            *frames += 1;
            #[cfg(feature = "profile-session")]
            if let Some(p) = profile {
                p.frame(raw);
            }
            report.frame(raw, &mut |w, l| log.line(seconds(), w, &l));
            if let (Some((c, ..)), Some((period, work))) = (compare.as_mut(), report.counted) {
                c.frame(period, work);
            }
        }) {}
    }

    /// One step of the on/off comparison. Both states draw the same picture, and a pause takes effect job by job.
    fn compare(&mut self) {
        let Some((c, card, busy)) = &mut self.compare else { return };
        let now = seconds();
        let all = overlap::all();
        if all != self.updates_seen.0 {
            self.updates_seen = (all, now);
        }
        // Without updates (ray tracing off, a menu) there is nothing to measure.
        let may = ALONE.load(Ordering::Relaxed) && overlap::switched() && now - self.updates_seen.1 < 1.0;
        let step = c.step(now, may, || {
            if card.is_none() {
                *card = os::Card::find();
            }
            // The reading gives the time since the last one: it is added up here.
            *busy += card.as_mut()?.busy()?;
            Some(*busy)
        });
        match step {
            Do::Nothing => {}
            Do::Set(on) => overlap::pause(!on),
            Do::End { keep, line } => {
                overlap::pause(!keep);
                self.compare = None;
                self.log.line(seconds(), Weight::Proof, &line);
            }
        }
    }

    /// The ray-tracing updates since the last summary, per frame.
    fn updates(&mut self, frames: u32) {
        let c = overlap::counts();
        let all = c.overlapped + c.off + c.first + c.large + c.waiting + c.no_lane;
        if all == 0 {
            return;
        }
        let per = |n: u32| n as f32 / frames as f32;
        self.log.line(
            seconds(),
            Weight::Routine,
            &format!(
                "ray-tracing updates a frame: {:.1} overlapped with {:.1} barriers, {:.1} the game's way ({:.1} while it was off, {:.2} first builds, {:.2} too large, {:.2} without a buffer yet, {:.2} without a list); {} scratch buffers, {} MB{}",
                per(c.overlapped),
                per(c.barriers),
                per(all - c.overlapped),
                per(c.off),
                per(c.first),
                per(c.large),
                per(c.waiting),
                per(c.no_lane),
                overlap::buffers(),
                overlap::buffers() / 16,
                self.compare.as_ref().and_then(|(c, ..)| c.progress()).map(|p| format!("; {p}")).unwrap_or_default()
            ),
        );
    }

    fn values(&mut self) {
        let now = reads::values();
        for line in now.iter().filter(|l| !self.values.contains(l)) {
            if let Some(text) = self.value_lines.pass(format!("value: {line}")) {
                self.log.line(seconds(), Weight::Proof, &text);
            }
        }
        self.values = now;
    }

    fn boxes(&mut self) {
        let Some(regions) = reads::regions() else { return };
        let now = ambient::look(&regions);
        let b = &mut self.boxes;
        b.looks += 1;
        b.condition += now.condition as u32;
        b.entered += (now.inside != b.last.inside) as u32;
        b.began += (now.condition && !b.last.condition) as u32;
        // Written at the moment it starts, so it can be laid beside the moment somebody saw the flicker.
        let line = if now.condition && !b.last.condition {
            let who: Vec<String> = now.dark.iter().map(|(i, d)| format!("box {i} at {d:.0} m")).collect();
            Some(format!("light boxes: DARK CONDITION, a box the game marks lacks light of its own to draw: {}", who.join(", ")))
        } else if !now.condition && b.last.condition {
            Some("light boxes: the dark condition is over".to_string())
        } else {
            None
        };
        b.last = now;
        if let Some(text) = line.and_then(|l| self.dark_lines.pass(l)) {
            self.log.line(seconds(), Weight::Proof, &text);
        }
    }

    fn system(&mut self) {
        let (tsc, at) = std::mem::replace(&mut self.stamp, (os::time_stamp(), Instant::now()));
        let ms = (self.stamp.1 - at).as_secs_f64() * 1000.0;
        let frames = std::mem::take(&mut self.frames);
        let threads = self.threads.line((self.stamp.0.wrapping_sub(tsc)) as f64 / ms.max(1.0), ms);
        if frames == 0 {
            return;
        }
        self.log.line(seconds(), Weight::Routine, &format!("processor, percent of one core: {threads}"));
        if let Some(card) = &mut self.card {
            let busy = card.busy().map_or_else(
                || "unknown".into(),
                |b| format!("{:.0} % ({:.2} ms a real frame, upscaling and generated frames included)", b * 100.0 / ms, b / frames as f64),
            );
            let mb = |b: u64| b >> 20;
            let memory = card
                .memory()
                .map_or_else(|| "unknown".into(), |(used, budget, shared)| format!("{} of {} MB allowed, {} MB in system memory", mb(used), mb(budget), mb(shared)));
            self.log.line(seconds(), Weight::Routine, &format!("graphics card, this process: busy {busy}; video memory {memory}"));
        }
        self.updates(frames);
        let b = std::mem::take(&mut self.boxes);
        if b.looks > 0 {
            let inside: Vec<String> = b.last.inside.iter().map(|i| i.to_string()).collect();
            self.log.line(
                seconds(),
                Weight::Routine,
                &format!(
                    "light boxes: {} loaded, {} drawable, camera inside {}, that changed {} time(s); dark condition in {} of {} looks, began {} time(s){}{}",
                    b.last.boxes,
                    b.last.listed,
                    if inside.is_empty() { "none".into() } else { inside.join(" ") },
                    b.entered,
                    b.condition,
                    b.looks,
                    b.began,
                    match self.dark_lines.left_out() {
                        0 => String::new(),
                        n => format!(" ({n} lines about it left out so far)"),
                    },
                    if b.last.dark.is_empty() {
                        String::new()
                    } else {
                        format!("; without light: {}", b.last.dark.iter().map(|(i, d)| format!("{i} at {d:.0} m")).collect::<Vec<_>>().join(", "))
                    }
                ),
            );
        }
        self.boxes.last = b.last;
        let dropped = self.ring.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            self.log.line(seconds(), Weight::Routine, &format!("our log thread fell behind: {dropped} frames not recorded"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The switches are process-wide: tests that use them take turns.
    static TURN: Mutex<()> = Mutex::new(());

    /// A zeroed object of the "game", kept for the test's life.
    fn object(len: usize) -> usize {
        Vec::leak(vec![0u64; len.div_ceil(8)]).as_ptr() as usize
    }

    fn put(addr: usize, v: u32) {
        // SAFETY: a test object of ours, large enough and aligned.
        unsafe { mem::write_u32(addr, v) };
    }

    fn put_ptr(addr: usize, v: usize) {
        put(addr, v as u32);
        put(addr + 4, (v >> 32) as u32);
    }

    /// The two fixes against objects laid out as the notes say, from the first look to the undo.
    #[test]
    fn the_fixes_write_only_their_fields_and_take_them_back() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        let root = object(0x14000);
        put_ptr(mem::at(0x1_447F_67C8), root);
        put_ptr(root + 0xC630, mem::at(0x1_42F1_EB20));
        put(root + 0xCC88, 0x101); // as in the live game: the next byte is another flag
        let (manager, stage, scenes, scene) = (object(0x20), object(0x700), object(0x140), object(0xC4B0));
        put_ptr(mem::at(0x1_43D8_2150), manager);
        put_ptr(manager + 0x10, stage);
        put_ptr(stage + 0x398, scenes);
        put_ptr(scenes + 0x38, scene);
        put(scene + 0x5564, 4);
        put(scene + 0x4C80, 1 << 8);
        let play = || {
            put(scene + 0x4A40, 300);
            for (i, bits) in shadow::VANILLA.angle.into_iter().enumerate() {
                put(scene + 0x5554 + i * 4, bits);
            }
        };
        play();
        let mut b = Begin::new(&Settings::default(), 10_000.0);
        let look = |b: &mut Begin| {
            b.found = reads::find();
            b.look_at_marks();
            b.look_at_shadows();
        };
        let marks = || mem::u32_at(root + 0xCC88).unwrap();
        let shadows = || reads::shadow_values(scene + 0x3E70).unwrap();

        // Code not compared yet, then the manager not ready and the scene's vtable unknown: nothing is written.
        CODE.iter().for_each(|c| c.store(0, Ordering::Relaxed));
        put_ptr(scenes, mem::at(0x1_42F1_0AE0));
        put(root + 0xC648, 1);
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));
        CODE.iter().for_each(|c| c.store(1, Ordering::Relaxed));
        put(root + 0xC648, 0);
        put_ptr(scenes, 0x1234_5678);
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));

        // Everything in place.
        put(root + 0xC648, 1);
        put_ptr(scenes, mem::at(0x1_42F1_0AE0));
        look(&mut b);
        let ours = b.wish.values(60.0);
        assert_eq!((marks(), shadows()), (0x100, ours));
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x100, ours));
        assert_eq!(mem::u32_at(root + 0xCC84), Some(0));
        assert_eq!(mem::u32_at(root + 0xCC8C), Some(0));

        // Another tool changes the code that reads the values: both go back.
        CODE.iter().for_each(|c| c.store(2, Ordering::Relaxed));
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));
        assert!(b.marks.ended && b.shadows.ended);
        CODE.iter().for_each(|c| c.store(1, Ordering::Relaxed));
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));

        // The host's switch: off puts back, on writes again.
        let mut b = Begin::new(&Settings::default(), 10_000.0);
        look(&mut b);
        set_part(Part::PlainLightBoxes, false);
        set_part(Part::SmoothFarShadows, false);
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x101, shadow::VANILLA));
        set_part(Part::PlainLightBoxes, true);
        set_part(Part::SmoothFarShadows, true);
        look(&mut b);
        assert_eq!((marks(), shadows()), (0x100, ours));

        // A value nobody knows ends the part and stays.
        put(scene + 0x4A40, 77);
        look(&mut b);
        assert_eq!(shadows().age, 77);
        assert!(b.shadows.ended && !b.marks.ended);

        // The per-frame counters read the same objects.
        put(scene + 0x5440, 3);
        put(scene + 0x4D78 + 3 * 0x1A0, 9);
        put(scene + 0x4D60 + 3 * 0x1A0 + 4, (-1.0f32).to_bits());
        let c = reads::counters(&reads::find());
        assert!(c.shadows && !c.graphics);
        assert_eq!((c.shadow_work, c.shadow_new, c.shadow_dir[1]), (3, [0, 9], [0.0, -1.0, 0.0]));
        assert!(reads::values().iter().any(|l| l.starts_with("light box marks: 0x0")));
    }

    /// The light profile is in, then erpt.dll appears: the numbers go back and both ray-tracing parts stay off.
    #[test]
    fn the_path_tracer_ends_the_ray_tracing_parts() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let _switch = overlap::SWITCH_TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        let (root, quality) = (object(0x14000), object(0x100));
        put_ptr(mem::at(0x1_447F_67C8), root);
        put_ptr(root + 0x13A60, quality);
        put(quality + 0xCC, 0x01_0101);
        let numbers = || [mem::u32_at(quality + 0xE4).unwrap(), mem::u32_at(quality + 0xD8).unwrap()];
        put(quality + 0xE4, values::RAYS[0]);
        put(quality + 0xD8, values::RAYS[1]);
        CODE.iter().for_each(|c| c.store(1, Ordering::Relaxed));
        let mut settings = Settings::default();
        settings.ray_tracing.light_profile = true;
        let mut b = Begin::new(&settings, 10_000.0);
        let look = |b: &mut Begin| {
            look_at_numbers(&mut b.rays, Part::LightRayTracing, "light ray tracing", reads::rays(), ray_text);
            b.look_at_calls();
        };
        look(&mut b);
        assert_ne!(numbers(), values::RAYS);
        assert!(!b.overlap.ended);
        PATH_TRACER.store(true, Ordering::Relaxed);
        (0..3).for_each(|_| look(&mut b));
        assert_eq!(numbers(), values::RAYS);
        assert!(b.overlap.ended && b.rays.ended);
        // Asked for again: they stay off.
        set_part(Part::LightRayTracing, true);
        set_part(Part::OverlapUpdates, true);
        (0..3).for_each(|_| look(&mut b));
        assert_eq!(numbers(), values::RAYS);
        PATH_TRACER.store(false, Ordering::Relaxed);
        ASKED.iter().for_each(|a| a.store(0, Ordering::Relaxed));
        let said = std::mem::take(&mut *SAID.lock().unwrap());
        assert!(said.iter().any(|(_, l)| l.contains("ray-tracing updates: the game's own way, the path tracer")), "{said:?}");
    }

    #[test]
    fn the_ring_hands_frames_over_in_order_and_drops_when_full() {
        let ring = Ring::default();
        for i in 0..SLOTS + 5 {
            assert_eq!(ring.push(|r| r.next = i as i64), i < SLOTS);
        }
        assert_eq!(ring.dropped.load(Ordering::Relaxed), 5);
        for i in 0..SLOTS {
            assert!(ring.pop(|r| assert_eq!(r.next, i as i64)));
        }
        assert!(!ring.pop(|_| ()));
        std::thread::scope(|s| {
            s.spawn(|| (0..10_000i64).for_each(|i| while !ring.push(|r| (r.start, r.next) = (i, i)) {}));
            let mut want = 0;
            while want < 10_000 {
                ring.pop(|r| {
                    assert_eq!((r.start, r.next), (want, want));
                    want += 1;
                });
            }
        });
    }

    #[test]
    fn only_one_copy_per_process() {
        assert_eq!(claim(), Ok(()));
        assert_eq!(claim(), Err(Refused::AlreadyActive));
    }

    #[test]
    fn a_program_that_is_not_the_game_is_refused_before_anything_else() {
        let dir = std::env::temp_dir().join("render-tune-not-the-game");
        let refused = start(Options { dll_dir: dir.clone(), name: "test", ticks: Ticks::OwnTask, message: None });
        assert!(matches!(refused, Err(Refused::WrongGame(_))));
        assert!(!dir.exists(), "no file was written");
        tick();
    }

    #[test]
    fn a_switch_is_taken_once() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        let mut t = Tuned::new((), true);
        assert!(!t.asked(Part::PlainLightBoxes));
        set_part(Part::PlainLightBoxes, false);
        assert!(t.asked(Part::PlainLightBoxes) && !t.on);
        assert!(!t.asked(Part::PlainLightBoxes));
        set_part(Part::PlainLightBoxes, true);
        assert!(!t.asked(Part::PlainLightBoxes) && t.on);
    }
}
