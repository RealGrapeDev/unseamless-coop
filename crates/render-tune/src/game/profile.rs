//! The profiling session inside the game (`crate::profile` holds its rules). Two halves: [`Run`] on the main thread, in
//! the frame-begin task, and [`Files`] on the log thread, which does everything slow.
//!
//! What it does to the game, only in a session: starts the CPU sampler, waits at a frame boundary while another program
//! copies the memory, and writes the frame limiter's mode, two dwords the settings screen owns too. The mode never
//! reaches GraphicsConfig.xml: neither its writer 0x140E96BD0 nor its reader 0x140E97BA1 knows the `FrameRateLimit` entry
//! of the settings table (0x143B500B0; every other entry has one use in each. Static, 2.7.2.0).

use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use eldenring::cs::{CSCamExt, CSCamera, WorldAreaTime, WorldChrMan};
use fromsoftware_shared::FromStatic;
use offline_kit::signal::{GameSide, Outcome};

use crate::frame::{FRAME_END, GROUPS, Place, Raw, cut, main_order};
use crate::game::auto::{Auto, Left, Watch, World};
use crate::game::{mem, os, probes, reads, say, seconds};
use crate::profile::{self, Blocks, Do, Now, Plan, Session, Tag};

/// The window object and the frame limiter, each with its class table; what lies in them is in `reads.rs`.
const WINDOW: usize = 0x1_4459_2930;
const WINDOW_VTABLE_OFFSET: usize = 0x1_42C0_3498 - 0x1_4000_0000;
const LIMITER: usize = 0x1_4459_0B78;
const LIMITER_VTABLE_OFFSET: usize = 0x1_42C0_1608 - 0x1_4000_0000;
/// The live settings block in the window object (the copy the settings screen wants is at +0xD0): six sizes, +0x18 the
/// screen mode, +0x20 the limiter's mode, +0x24 to +0x60 the quality levels.
const SETTINGS: usize = 0x6C;
const MODE: usize = 0x8C;
const MODE_WANTED: usize = 0xF0;
const FPS_60: u32 = 1;
const FPS_120: u32 = 3;

/// The cutscene manager (+8 the object, its +0x14C bit 0: playing), the menu manager (+0x1C: not 0 while a menu holds the
/// controls) and the weather (+0x2A: its number, which the event test 0x140647EA0 compares).
const CUTSCENE: usize = 0x1_43D7_5AE8;
const MENU: usize = 0x1_43D7_2840;
const WEATHER: usize = 0x1_43D7_0410;

/// Phase numbers of our own beside the game's 169 groups.
const AFTER_FRAME: u16 = 0x100;
const LIMITER_WAIT: u16 = 0x101;

// ---- phases ------------------------------------------------------------------------------------------

/// The main thread tells the sampler what it is about to do.
static PHASES: AtomicBool = AtomicBool::new(false);
static MAIN: AtomicU32 = AtomicU32::new(0);
/// Which group follows each on the main thread, learned from the frames.
static NEXT: [AtomicU16; GROUPS] = [const { AtomicU16::new(u16::MAX) }; GROUPS];

/// A probe ran in `group` on `thread`. Two loads while no session runs.
pub fn stamped(group: usize, thread: u32) {
    if PHASES.load(Relaxed) && thread == MAIN.load(Relaxed) {
        let phase = if probes::place() == Place::Start { group as u16 } else { after(group) };
        cpu_sampler::set_phase(phase);
    }
}

fn after(group: usize) -> u16 {
    match NEXT.get(group).map(|n| n.load(Relaxed)) {
        _ if group == FRAME_END => AFTER_FRAME,
        Some(u16::MAX) | None => (group + 1) as u16,
        Some(next) => next,
    }
}

/// Around the frame limiter's function.
pub fn limiter_begins() {
    if PHASES.load(Relaxed) {
        cpu_sampler::set_phase(LIMITER_WAIT);
    }
}

pub fn limiter_ended() {
    if PHASES.load(Relaxed) {
        cpu_sampler::set_phase(0);
    }
}

// ---- the end -----------------------------------------------------------------------------------------

static CLOSING: AtomicBool = AtomicBool::new(false);
/// The limiter mode to put back, plus one; 0 while it is the game's own.
static MODE_BEFORE: AtomicU32 = AtomicU32::new(0);

/// The game's shutdown loop begins (main thread): the sampler ends before anything is taken down, and the cap goes back.
pub fn closing() {
    if session().is_none() || CLOSING.swap(true, Relaxed) {
        return;
    }
    end("the game is closing");
}

fn end(why: &str) {
    PHASES.store(false, Relaxed);
    let stats = cpu_sampler::stop();
    let cap = match MODE_BEFORE.swap(0, Relaxed) {
        0 => "the frame cap was the game's own".to_string(),
        before => match window() {
            // SAFETY: main thread; the window object was just found by its class table and still holds our value.
            Some((w, FPS_120, _)) => unsafe {
                mem::write_u32(w + MODE_WANTED, before - 1);
                mem::write_u32(w + MODE, before - 1);
                format!("the frame cap is the game's own again (mode {})", before - 1)
            },
            _ => "the frame cap was changed by somebody else and is left alone".to_string(),
        },
    };
    say(format!("profile: over, {why}; {cap}; {}", stats.map_or("the sampler did not run".into(), |s| sampler_text(&s))));
}

fn sampler_text(s: &cpu_sampler::Stats) -> String {
    format!(
        "sampler: {} main ({} waiting) and {} worker samples in {} frames, threads held {:.0} us a frame, {:.0} us at worst, {} MB",
        s.main_samples,
        s.main_waiting,
        s.other_samples,
        s.covered_frames,
        s.held_us_per_frame,
        s.worst_hold_us,
        s.file_bytes >> 20
    )
}

fn session() -> Option<&'static Session> {
    profile::session()?.as_ref().ok()
}

// ---- main thread -------------------------------------------------------------------------------------

/// The log thread may start the sampler / has started it.
static SAMPLER: AtomicU8 = AtomicU8::new(0);
const WANTED: u8 = 1;
const RUNS: u8 = 2;
/// The number of the copy that is being written (0: none), and how the last one turned out (1 good, 2 bad).
static WRITING: AtomicU32 = AtomicU32::new(0);
static WRITTEN: AtomicU8 = AtomicU8::new(0);
/// What belongs beside a snapshot, for the log thread.
static STATE: Mutex<Option<(u32, String)>> = Mutex::new(None);
/// The other program's channel; made by the log thread.
static CHANNEL: OnceLock<GameSide> = OnceLock::new();

/// Frames in the world before the sampler starts: the calls are replaced after 300 and must be in place by then.
const START_AFTER: u32 = 600;
/// Undisturbed this long after a copy is written before frames count again.
const SETTLE_S: f64 = 2.0;

pub struct Run {
    plan: Plan,
    blocks: Blocks,
    sampler: bool,
    message: Option<fn(&str) -> bool>,
    frames: u32,
    /// The state at the start of the running frame.
    tag: Tag,
    now: Now,
    take: Option<u32>,
    clean_from: f64,
    sampling: bool,
    cap_lines: u32,
    /// The player lives.
    alive: bool,
    /// Copies the autopilot asked for.
    copies: u32,
    /// The session plays itself: this decides instead of the plan.
    auto: Option<Auto>,
    /// The phase of the running stop, to begin the sampler's blocks anew with each.
    mark: u16,
    /// Set when another tool changed the limiter's code.
    pub limiter_changed: bool,
}

impl Run {
    pub fn new(session: &Session, message: Option<fn(&str) -> bool>) -> Self {
        Self {
            plan: Plan::new(&session.wishes),
            blocks: if session.wishes.auto { Blocks::of(profile::SHORT_BLOCK_S) } else { Blocks::default() },
            sampler: session.wishes.sampler,
            message,
            frames: 0,
            tag: Tag::default(),
            now: Now::default(),
            take: None,
            clean_from: 0.0,
            sampling: false,
            cap_lines: 0,
            alive: false,
            copies: 0,
            auto: Auto::new(session),
            mark: 0,
            limiter_changed: false,
        }
    }

    pub fn tag(&self) -> Tag {
        self.tag
    }

    /// First thing in the frame-begin task: the boundary at which the memory is copied.
    pub fn boundary(&mut self) {
        cpu_sampler::frame_begin();
        if PHASES.load(Relaxed) {
            cpu_sampler::set_phase(after(0));
        }
        self.frames = self.frames.wrapping_add(1);
        let Some(n) = self.take.take() else { return };
        let Some(side) = CHANNEL.get() else {
            if let Some(a) = &mut self.auto {
                a.copied(false);
            }
            return;
        };
        // The sampler and the copy must not hold threads against each other.
        cpu_sampler::pause(true);
        self.sampling = false;
        let state = self.state(n);
        let asked = Instant::now();
        let outcome = side.frame_boundary(self.frames as u64, Some(n));
        let taken = matches!(outcome, Outcome::Taken { .. });
        if taken {
            WRITING.store(n, Relaxed);
            if let Ok(mut s) = STATE.lock() {
                *s = Some((n, state));
            }
        }
        say(match outcome {
            Outcome::Taken { us, .. } => format!("profile: snapshot {n} taken at frame {}, the game stood still for {:.1} ms; it is being written", self.frames, us as f64 / 1000.0),
            Outcome::NoTaker => format!("profile: no snapshot {n}, the snapshot program is not running"),
            Outcome::Refused => format!("profile: no snapshot {n}, the snapshot program refused (its reason is in snapshot.log)"),
            Outcome::TimedOut | Outcome::Nothing => format!("profile: no snapshot {n}, the snapshot program did not answer"),
        });
        match &mut self.auto {
            Some(a) => a.copied(taken),
            None => self.plan.snapshot(taken, &self.now),
        }
        // `now` is from the frame before. The game may have stood still for half a minute, also when nothing came of it.
        self.clean_from = self.now.t + asked.elapsed().as_secs_f64() + SETTLE_S;
    }

    /// Once a frame after the area is known. `characters`: updated every frame.
    pub fn frame(&mut self, area: u32, near: u32) {
        let slow_look = self.frames.is_multiple_of(5);
        let in_world = area != 0 && self.look(slow_look);
        self.step(seconds(), in_world, area, near);
    }

    fn step(&mut self, t: f64, in_world: bool, area: u32, near: u32) {
        match WRITTEN.swap(0, Relaxed) {
            0 => {}
            result => {
                if self.auto.is_none() {
                    self.plan.written(result == 1);
                }
                self.clean_from = t + SETTLE_S;
            }
        }
        let writing = WRITING.load(Relaxed) != 0;
        // Behind another window the game paces its frames differently: they count for nothing.
        let behind = self.auto.as_ref().is_some_and(|a| !a.in_front());
        let disturbed = writing || t < self.clean_from || behind;
        let quiet = self.tag.flags & (profile::MENU | profile::CUTSCENE) == 0;
        self.now = Now { t, in_world, playing: in_world && quiet, area, near, writing };

        if CLOSING.load(Relaxed) {
            self.tag.flags |= profile::LOADING;
            return;
        }
        let what = match self.auto.take() {
            None => self.plan.step(self.now),
            Some(mut a) => {
                self.plan.clock(&self.now);
                let has = |flag: u32| self.tag.flags & flag != 0;
                let left = a.step(&World {
                    t,
                    in_world,
                    alive: self.alive,
                    menu: has(profile::MENU),
                    cutscene: has(profile::CUTSCENE),
                    at: self.tag.player,
                    look: self.tag.look,
                    area,
                    writing,
                });
                self.auto = Some(a);
                match left {
                    Left::Nothing => Do::Nothing,
                    Left::RaiseCap => Do::RaiseCap,
                    // The number of the copy: one more than were asked for so far.
                    Left::Snapshot => {
                        self.copies += 1;
                        Do::Snapshot(self.copies)
                    }
                }
            }
        };
        match what {
            Do::Nothing => {}
            Do::Say(text) => {
                let shown = self.message.is_some_and(|m| m(text));
                say(format!("profile: {} \"{text}\"", if shown { "told the player:" } else { "could not show" }));
            }
            Do::Snapshot(n) => self.take = Some(n),
            Do::RaiseCap => {
                let result = self.raise();
                let again = match &mut self.auto {
                    None => self.plan.raised(result.is_ok()),
                    Some(a) => {
                        a.raised(t, result.is_ok());
                        true
                    }
                };
                say(match result {
                    Ok(text) => format!("profile: second part, {text}"),
                    Err(why) if again => format!("profile: second part, the 120 fps mode was refused ({why}); it is tried again a little later"),
                    Err(why) => format!("profile: second part, the 120 fps mode was refused ({why}) and is given up: the session stays at the game's own cap"),
                });
            }
        }
        if self.frames.is_multiple_of(30) {
            self.hold_cap();
        }

        if self.sampler && self.frames.is_multiple_of(30) && self.plan.world > 0.0 && in_world {
            MAIN.store(probes::thread_id(), Relaxed);
            if self.frames > START_AFTER && self.plan.world >= START_AFTER as f64 / 60.0 {
                let _ = SAMPLER.compare_exchange(0, WANTED, Relaxed, Relaxed);
            }
        }
        let mut may = in_world && !disturbed && self.take.is_none();
        self.tag.stop = 0;
        if let Some(a) = &self.auto {
            self.tag.stop = a.mark();
            may &= crate::auto::measured(a.phase());
            // The same blocks at the same moments of every stop.
            if self.tag.stop != std::mem::replace(&mut self.mark, self.tag.stop) {
                self.blocks = Blocks::of(profile::SHORT_BLOCK_S);
            }
        }
        let on = SAMPLER.load(Relaxed) == RUNS && self.blocks.step(t, may);
        if on != self.sampling || self.frames.is_multiple_of(300) {
            cpu_sampler::pause(!on);
            self.sampling = on;
        }
        let bit = |on: bool, flag: u32| if on { flag } else { 0 };
        self.tag.flags = self.tag.flags & (profile::MENU | profile::CUTSCENE)
            | bit(on, profile::SAMPLING)
            | bit(disturbed || self.take.is_some(), profile::DISTURBED)
            | bit(!in_world, profile::LOADING)
            | bit(cap_is_ours(), profile::SECOND);
    }

    /// Reads where the player is and what is on; false in a load. Most of it every fifth frame.
    fn look(&mut self, slow: bool) -> bool {
        let tag = &mut self.tag;
        if slow {
            let cutscene = mem::ptr(mem::at(CUTSCENE)).and_then(|p| mem::ptr(p + 8)).and_then(|m| mem::u32_at(m + 0x14C)).is_some_and(|b| b & 1 != 0);
            let menu = mem::ptr(mem::at(MENU)).and_then(|m| mem::u32_at(m + 0x1C)).is_some_and(|g| g != 0);
            tag.flags = if menu { profile::MENU } else { 0 } | if cutscene { profile::CUTSCENE } else { 0 };
            tag.weather = mem::ptr(mem::at(WEATHER)).and_then(|w| mem::read::<2>(w + 0x2A)).map_or(u16::MAX, u16::from_le_bytes);
            if let Some(b) = settings() {
                let f = mem::Fields(&b);
                // Window, full screen, borderless: each with a size of its own.
                let mode = f.u32(0x18).min(2) as usize;
                tag.size = [f.u32(mode * 8).min(65535) as u16, f.u32(mode * 8 + 4).min(65535) as u16];
                (tag.ray_tracing, tag.cap) = (f.u32(0x58).min(255) as u8, f.u32(0x20).min(255) as u8);
            }
        }
        // SAFETY: main thread inside a task, as the SDK asks; no reference leaves this function.
        unsafe {
            if let Ok(time) = WorldAreaTime::instance() {
                tag.clock = time.clock.date.hours() as u16 * 60 + time.clock.date.minutes() as u16;
            }
            if let Ok(camera) = CSCamera::instance() {
                let (at, to) = (camera.pers_cam_1.position(), camera.pers_cam_1.forward());
                (tag.camera, tag.look) = ([at.0, at.1, at.2], [to.0, to.1, to.2]);
            }
            let Ok(world) = WorldChrMan::instance() else { return false };
            let Some(p) = world.main_player.as_ref() else { return false };
            tag.player = [p.block_position.x, p.block_position.y, p.block_position.z];
            // Only the autopilot asks. A character that is being made or taken down has no modules yet or any more: the way
            // to them (the first one holds the health) is looked at before it is used.
            if self.auto.is_some() {
                let modules = mem::ptr(&raw const p.chr_ins.modules as usize).and_then(mem::ptr).is_some();
                self.alive = p.chr_ins.chr_flags1c8.is_active() && modules && !p.chr_ins.chr_flags1c5.death_flag() && p.chr_ins.modules.data.hp > 0;
            }
            p.chr_ins.chr_flags1c8.is_active()
        }
    }

    /// Everything that must be the same for another session to stand at the same place (offline-kit's list).
    fn state(&self, n: u32) -> String {
        let t = &self.tag;
        let mut s = format!(
            "snapshot={n}\nframe={}\nqpc={}\nseconds={:.2}\nsecond_part={}\narea={}\narea_id={:#010x}\nplayer={:?}\ncamera={:?}\nlook={:?}\nclock={:02}:{:02}\nweather={}\nresolution={}x{}\nray_tracing={}\ncap_mode={}\nupdated_every_frame={}\n",
            self.frames,
            probes::now(),
            self.now.t,
            cap_is_ours(),
            crate::report::area_name(self.now.area),
            self.now.area,
            t.player,
            t.camera,
            t.look,
            t.clock / 60,
            t.clock % 60,
            t.weather,
            t.size[0],
            t.size[1],
            t.ray_tracing,
            t.cap,
            self.now.near,
        );
        for (name, value) in settings_text() {
            s.push_str(&format!("{name}={value}\n"));
        }
        for line in reads::values() {
            s.push_str(&format!("value={line}\n"));
        }
        s
    }

    fn raise(&mut self) -> Result<String, String> {
        if self.limiter_changed {
            return Err("another tool changed the frame limiter".into());
        }
        let (w, live, wanted) = window().ok_or("the window object is not the one we know")?;
        if (live, wanted) != (FPS_60, FPS_60) {
            return Err(format!("the limiter's mode is {live} / {wanted} instead of {FPS_60}"));
        }
        let target = limiter_target().ok_or("the frame limiter is not the one we know")?;
        if (target - 1.0 / 60.0).abs() > 1e-4 {
            return Err(format!("the limiter aims at {:.3} ms instead of 16.667", target * 1000.0));
        }
        write_mode(w);
        MODE_BEFORE.store(live + 1, Relaxed);
        let seen = window().map_or((0, 0), |(_, a, b)| (a, b));
        Ok(format!("the limiter's mode is {} / {} (120 fps), it was {live}", seen.0, seen.1))
    }

    /// The settings screen writes the whole block when it closes; the mode of its own copy may be the old one.
    fn hold_cap(&mut self) {
        if MODE_BEFORE.load(Relaxed) == 0 {
            return;
        }
        let Some((w, live, wanted)) = window() else { return };
        if (live, wanted) == (FPS_120, FPS_120) {
            return;
        }
        let ours = [live, wanted].iter().all(|m| [FPS_60, FPS_120].contains(m));
        if ours {
            write_mode(w);
        } else {
            MODE_BEFORE.store(0, Relaxed);
        }
        self.cap_lines += 1;
        if self.cap_lines <= 10 || !ours {
            say(format!("profile: the limiter's mode became {live} / {wanted}; {}", if ours { "120 fps again" } else { "left alone from here on" }));
        }
    }
}

/// The 120 fps mode is on because we set it, and nobody else has changed it since.
fn cap_is_ours() -> bool {
    MODE_BEFORE.load(Relaxed) != 0
}

/// The window object, its live and its wanted limiter mode.
fn window() -> Option<(usize, u32, u32)> {
    let w = mem::ptr(mem::at(WINDOW)).filter(|w| mem::ptr(*w) == Some(mem::at(0x1_4000_0000) + WINDOW_VTABLE_OFFSET))?;
    Some((w, mem::u32_at(w + MODE)?, mem::u32_at(w + MODE_WANTED)?))
}

/// The game's window, for the autopilot.
pub fn window_handle() -> Option<usize> {
    mem::ptr(window()?.0 + 8)
}

fn write_mode(w: usize) {
    // SAFETY: main thread, frame-begin task; the object was just found by its class table and both fields read. The
    // limiter reads the mode once a frame on this thread.
    unsafe {
        mem::write_u32(w + MODE_WANTED, FPS_120);
        mem::write_u32(w + MODE, FPS_120);
    }
}

fn limiter_target() -> Option<f32> {
    let f = mem::ptr(mem::at(LIMITER)).filter(|f| mem::ptr(*f) == Some(mem::at(0x1_4000_0000) + LIMITER_VTABLE_OFFSET))?;
    mem::u32_at(f + 0x1C).map(f32::from_bits)
}

fn settings() -> Option<[u8; 0x64]> {
    mem::read(window()?.0 + SETTINGS)
}

/// The names GraphicsConfig.xml has for them, with the game's own numbers.
fn settings_text() -> Vec<(&'static str, u32)> {
    const NAMES: [(&str, usize); 18] = [
        ("ScreenMode", 0x18),
        ("Auto-detect", 0x1C),
        ("FrameRateLimit", 0x20),
        ("QualitySetting", 0x24),
        ("TextureQuality", 0x28),
        ("Antialiasing", 0x2C),
        ("SSAO", 0x30),
        ("DepthOfField", 0x34),
        ("MotionBlur", 0x38),
        ("ShadowQuality", 0x3C),
        ("LightingQuality", 0x40),
        ("EffectsQuality", 0x44),
        ("ReflectionQuality", 0x48),
        ("WaterSurfaceQuality", 0x4C),
        ("ShadeQuality", 0x50),
        ("VolumetricEffectQuality", 0x54),
        ("RaytracingQuality", 0x58),
        ("GIDataQuality", 0x5C),
    ];
    let Some(b) = settings() else { return Vec::new() };
    let f = mem::Fields(&b);
    NAMES.iter().map(|(n, o)| (*n, f.u32(*o))).chain([("GrassQuality", f.u32(0x60))]).collect()
}

// ---- log thread --------------------------------------------------------------------------------------

/// A copy that is not written after this long never will be.
const WRITE_LIMIT_S: u64 = 600;
/// A sampler that ended by itself is started again this often.
const STARTS_MOST: u32 = 3;

/// What both files say about the session, beside their columns.
fn more(session: &Session, dll: &str) -> [(&'static str, String); 4] {
    let w = &session.wishes;
    [("dll", dll.to_string()), ("with_coop", w.with_coop.to_string()), ("second_part", w.second_part.to_string()), ("auto", w.auto.to_string())]
}

pub struct Files {
    session: &'static Session,
    parts: Option<File>,
    places: Option<File>,
    buffer: Vec<u8>,
    place_buffer: Vec<u8>,
    order: Vec<(usize, u32)>,
    n: u32,
    ticks_per_ms: f32,
    first: i64,
    copy_since: Option<Instant>,
    starts: u32,
    failed: bool,
    card: Option<os::Card>,
    /// When the card was last asked or looked for, and its answer until the next frame is written.
    card_at: f64,
    card_ms: f32,
    /// The log thread's half of a session that plays itself.
    auto: Option<Watch>,
}

impl Files {
    pub fn new(session: &'static Session, ticks_per_ms: f32, dll: &str) -> Self {
        let create = |name: &str| {
            File::create_new(session.dir.join(name)).map_err(|e| say(format!("profile: {name} could not be made ({}): no frames are kept", e.kind()))).ok()
        };
        let (mut parts, mut places) = (create("parts.bin"), create("frames.okf"));
        let more = more(session, dll);
        if let Some(f) = &mut parts {
            let _ = f.write_all(profile::header(ticks_per_ms, &probes::names(), &more).as_bytes());
        }
        if let Some(f) = &mut places {
            // The settings can change on the way: each frame's are in parts.bin.
            let _ = f.write_all(offline_kit::frames::header(&more).as_bytes());
        }
        if session.wishes.snapshots > 0 {
            match GameSide::new() {
                Ok(side) => {
                    // A copy can hold the whole game for half a minute. Windows would put a "not responding" window in place
                    // of its own after five seconds, and the autopilot would think that another window came in front.
                    // SAFETY: a setting of this process alone.
                    unsafe { windows::Win32::UI::WindowsAndMessaging::DisableProcessWindowsGhosting() };
                    drop(CHANNEL.set(side));
                }
                Err(e) => say(format!("profile: no snapshots, their channel could not be made ({e})")),
            }
        }
        let auto = Watch::new(session);
        let first = if auto.is_some() { "a fixed route".to_string() } else { format!("{} min", session.wishes.first_part_minutes) };
        say(format!(
            "profile: SESSION, {first} at the game's cap{}, up to {} snapshots, sampler {} (threads held {} us a frame at most, in half of the time); ray-tracing updates stay overlapped, no comparison; {}",
            if session.wishes.second_part { ", then 120 fps" } else { "" },
            session.wishes.snapshots,
            if session.wishes.sampler { "on" } else { "off" },
            session.wishes.frame_budget_us,
            if session.wishes.with_coop { "the co-op mod's features run too" } else { "of the co-op mod only the save copy runs" }
        ));
        Self {
            session,
            parts,
            places,
            buffer: Vec::with_capacity(1 << 20),
            place_buffer: Vec::with_capacity(1 << 17),
            order: Vec::with_capacity(GROUPS),
            n: 0,
            ticks_per_ms,
            first: 0,
            copy_since: None,
            starts: 0,
            failed: false,
            card: None,
            card_at: 0.0,
            card_ms: profile::NOT_ASKED,
            auto,
        }
    }

    /// Asks the kernel about once a second how long this process kept the card busy (as `Writer::system` does for the log).
    fn card(&mut self, t: f64) {
        if t - self.card_at < if self.card.is_some() { 1.0 } else { 5.0 } {
            return;
        }
        self.card_at = t;
        match &mut self.card {
            // `find` begins the count.
            None => self.card = os::Card::find(),
            // Not written yet (no frame since): one answer for both.
            Some(card) => self.card_ms = card.busy().map_or(profile::NOT_ASKED, |ms| ms as f32 + self.card_ms.max(0.0)),
        }
    }

    pub fn frame(&mut self, raw: &Raw) {
        let Some(tag) = &raw.tag else { return };
        profile::followers(raw, &mut self.order, |a, b| NEXT[a].store(b as u16, Relaxed));
        self.n += 1;
        if self.first == 0 {
            self.first = raw.start;
        }
        main_order(raw, &mut self.order);
        let Some(f) = cut(raw, &self.order, probes::place(), self.ticks_per_ms) else { return };
        let stamps = profile::Stamps { order: &self.order, place: probes::place(), ticks_per_ms: self.ticks_per_ms };
        let card = std::mem::replace(&mut self.card_ms, profile::NOT_ASKED);
        profile::record(&mut self.buffer, self.n, raw, tag, &f, &stamps, card);
        let ms = ((raw.start - self.first) as f64 / self.ticks_per_ms as f64) as u32;
        let c = raw.counters.characters;
        let place = profile::place_record(self.n, ms, raw.area, c[0], c.iter().sum(), tag, &f);
        self.place_buffer.extend(place);
    }

    /// Some twenty times a second.
    pub fn work(&mut self) {
        self.write(1 << 16);
        self.state();
        self.copy();
        self.sampler();
        self.card(seconds());
        if let Some(a) = &mut self.auto {
            a.work(self.n);
        }
    }

    fn write(&mut self, at_least: usize) {
        if self.buffer.len() < at_least && !CLOSING.load(Relaxed) {
            return;
        }
        let one = |f: &mut Option<File>, b: &mut Vec<u8>| f.as_mut().is_none_or(|f| f.write_all(b).is_ok());
        let ok = one(&mut self.parts, &mut self.buffer) & one(&mut self.places, &mut self.place_buffer);
        self.buffer.clear();
        self.place_buffer.clear();
        if !ok && !std::mem::replace(&mut self.failed, true) {
            say("profile: frames could not be written (disk full?)".into());
        }
    }

    fn state(&mut self) {
        let Some((n, text)) = STATE.lock().ok().and_then(|mut s| s.take()) else { return };
        let file = self.session.snapshots_dir().join(format!("state-tag-{n}.txt"));
        if let Err(e) = std::fs::write(&file, text) {
            say(format!("profile: the state beside snapshot {n} could not be written ({})", e.kind()));
        }
    }

    /// Waits for the snapshot program to have written and opened the copy.
    fn copy(&mut self) {
        let n = WRITING.load(Relaxed);
        if n == 0 {
            return;
        }
        let since = self.copy_since.get_or_insert_with(Instant::now).elapsed().as_secs();
        let result = std::fs::read_to_string(self.session.snapshots_dir().join(format!("verify-tag-{n}.txt")));
        let (ok, text) = match result {
            Ok(text) => {
                let size = text.lines().find(|l| l.trim_end().ends_with(" stored")).map_or(String::new(), |l| format!("; {}", l.trim()));
                (text.starts_with("ok"), format!("{}{size}", text.lines().next().unwrap_or("an empty answer")))
            }
            Err(_) if since < WRITE_LIMIT_S => return,
            Err(_) => (false, format!("FAILED: not written after {WRITE_LIMIT_S} s")),
        };
        say(format!("profile: snapshot {n} checked with replay info: {text}"));
        self.copy_since = None;
        WRITTEN.store(if ok { 1 } else { 2 }, Relaxed);
        WRITING.store(0, Relaxed);
    }

    fn sampler(&mut self) {
        match SAMPLER.load(Relaxed) {
            WANTED if !CLOSING.load(Relaxed) => {
                self.starts += 1;
                let mut c = cpu_sampler::Config::new(self.session.dir.join(format!("cpu-{}.csp", self.starts)));
                c.main_thread = Some(MAIN.load(Relaxed));
                c.frame_budget_us = self.session.wishes.frame_budget_us;
                // Enough for the wider frame budget at 120 fps: about 1500 looks a second of some 30 us.
                c.cpu_budget_permille = 50;
                c.other_hz = 1000;
                c.max_bytes = 512 << 20;
                c.phase_names = vec![(AFTER_FRAME, "after the last step: Steam, window messages".into()), (LIMITER_WAIT, "frame limiter".into())];
                c.on_event = Some(|line| say(format!("profile: {line}")));
                match cpu_sampler::start(c) {
                    Ok(()) => {
                        // It waits for the main thread's word before it looks.
                        cpu_sampler::pause(true);
                        PHASES.store(true, Relaxed);
                        SAMPLER.store(RUNS, Relaxed);
                        say(format!("profile: the sampler runs (cpu-{}.csp), in blocks on and off", self.starts));
                    }
                    Err(e) => {
                        SAMPLER.store(u8::MAX, Relaxed);
                        say(format!("profile: no sampler: {e}"));
                    }
                }
            }
            RUNS if !CLOSING.load(Relaxed) => {
                let Some(stats) = cpu_sampler::stats().filter(|s| s.ended.is_some()) else { return };
                PHASES.store(false, Relaxed);
                let again = self.starts < STARTS_MOST;
                SAMPLER.store(if again { WANTED } else { u8::MAX }, Relaxed);
                say(format!("profile: {}; {}", sampler_text(&stats), if again { "it is started again" } else { "it stays off" }));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sampler and the cap are process-wide: tests that use them take turns.
    static TURN: Mutex<()> = Mutex::new(());

    /// A session in small: this thread is the "game", another one the snapshot program, and the sampler is the real one.
    /// The session's clock runs 60 times as fast as the frames.
    #[test]
    fn a_session_samples_takes_a_snapshot_and_keeps_every_frame() {
        use offline_kit::signal::TakerSide;
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        let dir = std::env::temp_dir().join(format!("render-tune-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("snapshots")).unwrap();
        let wishes = profile::Wishes { snapshots: 1, second_part: false, ..profile::Wishes::default() };
        let session: &'static Session = Box::leak(Box::new(Session { dir: dir.clone(), wishes }));
        static SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let mut run = Run::new(session, Some(|text| SHOWN.lock().is_ok_and(|mut s| { s.push(text.into()); true })));
        let mut files = Files::new(session, 10_000.0, "test");
        let taker = TakerSide::open(std::process::id()).unwrap();
        taker.set_ready(true);
        let to = dir.join("snapshots");
        let other = std::thread::spawn(move || {
            let r = taker.wait(60_000).expect("asked for a snapshot");
            taker.answer(true);
            std::fs::write(to.join(format!("verify-tag-{}.txt", r.tag)), "ok snap-001\n    9.000 GB in 5 regions: stored\n").unwrap();
            r
        });
        let mut disturbed = 0;
        let mut sampled = [0u32; 2];
        for n in 0..1500u32 {
            run.boundary();
            let start = probes::now();
            while probes::now() - start < 40_000 {
                std::hint::spin_loop();
            }
            run.step(n as f64 * 0.1, true, 60, 1);
            let tag = run.tag();
            disturbed += (tag.flags & profile::DISTURBED != 0) as u32;
            sampled[(tag.flags & profile::SAMPLING != 0) as usize] += 1;
            let mut raw = Raw { start: n as i64 * 160_000 + 1, next: (n as i64 + 1) * 160_000 + 1, main: 7, tag: Some(tag), ..Raw::default() };
            for (i, g) in [0].into_iter().chain(crate::frame::BORDERS.iter().map(|b| b.2)).enumerate() {
                (raw.at[g], raw.thread[g]) = (i as u32 * 10_000 + 1, 7);
            }
            files.frame(&raw);
            files.work();
        }
        CLOSING.store(true, Relaxed);
        end("test");
        files.work();
        CLOSING.store(false, Relaxed);
        SAMPLER.store(0, Relaxed);
        assert_eq!(other.join().unwrap().tag, 1);
        let stats = cpu_sampler::stats().unwrap();
        // Blocks with and without: half of the frames each, and the samples only from one half.
        assert!(sampled[0] > 400 && sampled[1] > 400, "{sampled:?}");
        assert!(stats.covered_frames > 300 && stats.covered_frames <= sampled[1] as u64 && stats.main_samples > 100, "{sampled:?} {stats:?}");
        assert!((20..200).contains(&disturbed), "{disturbed}");
        let state = std::fs::read_to_string(dir.join("snapshots/state-tag-1.txt")).unwrap();
        assert!(state.starts_with("snapshot=1\n") && state.contains("area=m00_00_00_60\n"), "{state}");
        let parts = std::fs::metadata(dir.join("parts.bin")).unwrap().len() as usize;
        assert_eq!((parts - profile::header(10_000.0, &probes::names(), &more(session, "test")).len()) / profile::RECORD, 1500);
        let (_, places) = offline_kit::frames::parse(&std::fs::read(dir.join("frames.okf")).unwrap()).unwrap();
        assert_eq!(places.len(), 1500);
        assert_eq!(*SHOWN.lock().unwrap(), [profile::WARNING, profile::SAVED]);
        assert!(std::fs::metadata(dir.join("cpu-1.csp")).unwrap().len() > 1000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session that plays itself, without a game around it: its files, its limits' first step, the script's stop file.
    #[test]
    fn a_session_that_plays_itself_writes_its_state_and_stops_when_told() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        let dir = std::env::temp_dir().join(format!("render-tune-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("snapshots")).unwrap();
        let wishes = profile::Wishes { snapshots: 0, auto: true, sampler: false, ..profile::Wishes::default() };
        let session: &'static Session = Box::leak(Box::new(Session { dir: dir.clone(), wishes }));
        let (mut run, mut files) = (Run::new(session, None), Files::new(session, 10_000.0, "test"));
        crate::game::STARTED.get_or_init(Instant::now);
        let mut go = |from: f64| {
            for n in 0..40 {
                run.boundary();
                run.step(from + n as f64 * 0.1, false, 0, 0);
                files.work();
            }
            run.tag()
        };
        // No window of the game in front: marked as disturbed, and nothing goes on.
        assert_eq!(go(1.0).flags & (profile::DISTURBED | profile::LOADING), profile::DISTURBED | profile::LOADING);
        let state = || std::fs::read_to_string(dir.join("state.json")).unwrap();
        assert!(state().contains("\"step\":\"start screens\"") && state().contains("\"over\":\"\""), "{}", state());
        std::fs::write(dir.join("stop"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(600));
        go(6.0);
        assert!(state().contains("\"over\":\"stopped\"") && state().contains("asked to stop"), "{}", state());
        let log = std::fs::read_to_string(dir.join("auto.log")).unwrap();
        assert!(log.starts_with("the autopilot waits") && log.contains("STOPPED") && log.ends_with("the game was asked to close\n"), "{log}");
        assert_eq!(std::fs::read_to_string(dir.join("stops.csv")).unwrap().trim(), crate::auto::RECORD_HEAD);
        crate::game::auto::tests::forget();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn object(len: usize) -> usize {
        Vec::leak(vec![0u64; len.div_ceil(8)]).as_ptr() as usize
    }

    fn put(at: usize, v: u32) {
        // SAFETY: a test object of ours, large enough and aligned.
        unsafe { mem::write_u32(at, v) };
    }

    fn put_ptr(at: usize, v: usize) {
        put(at, v as u32);
        put(at + 4, (v >> 32) as u32);
    }

    /// The cap against objects laid out as the notes say: set once, held against the settings screen, put back.
    #[test]
    fn the_cap_is_raised_held_and_put_back() {
        let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
        mem::fake_image();
        let (w, f) = (object(0x140), object(0x40));
        put_ptr(mem::at(WINDOW), w);
        put_ptr(mem::at(LIMITER), f);
        put_ptr(w, mem::at(0x1_4000_0000) + WINDOW_VTABLE_OFFSET);
        put(w + MODE, 1);
        put(w + MODE_WANTED, 1);
        put(f + 0x1C, (1.0f32 / 60.0).to_bits());
        let session = Session { dir: std::env::temp_dir(), wishes: profile::Wishes { snapshots: 0, ..Default::default() } };
        let mut run = Run::new(&session, None);
        let modes = || (mem::u32_at(w + MODE).unwrap(), mem::u32_at(w + MODE_WANTED).unwrap());

        // An object that is not the limiter, a mode we do not know, another target, changed code: nothing is written.
        assert!(run.raise().is_err());
        put_ptr(f, mem::at(0x1_4000_0000) + LIMITER_VTABLE_OFFSET);
        put(w + MODE, 2);
        assert!(run.raise().is_err());
        put(w + MODE, 1);
        put(f + 0x1C, (1.0f32 / 85.0).to_bits());
        assert!(run.raise().is_err());
        put(f + 0x1C, (1.0f32 / 60.0).to_bits());
        run.limiter_changed = true;
        assert!(run.raise().is_err());
        assert_eq!(modes(), (1, 1));

        // Refused in the session's course: the frames stay the first part's, and it is tried again.
        let at = |run: &mut Run, t: f64| {
            run.step(t, true, 60, 1);
            run.tag.flags & profile::SECOND != 0
        };
        run.plan.world = 600.0;
        assert!(!at(&mut run, 1.0) && !at(&mut run, 1.5));
        assert!(!at(&mut run, 11.5) && modes() == (1, 1));
        run.limiter_changed = false;
        assert!(!at(&mut run, 12.0) && modes() == (1, 1), "not at once");
        run.plan.world = 700.0;
        assert!(at(&mut run, 12.5) && modes() == (3, 3));
        // The settings screen closes with the old mode in its copy.
        put(w + MODE_WANTED, 1);
        run.hold_cap();
        assert_eq!(modes(), (3, 3));
        end("test");
        assert_eq!(modes(), (1, 1));
        run.hold_cap();
        assert_eq!(modes(), (1, 1), "nothing is held after the end");
        // Somebody else's mode is left alone.
        run.raise().unwrap();
        put(w + MODE, 2);
        run.hold_cap();
        assert_eq!(modes(), (2, 3));
        assert!(!cap_is_ours());
        end("test");
        assert_eq!(modes(), (2, 3));

        // The settings are read from the same object.
        put(w + SETTINGS + 0x18, 2);
        put(w + SETTINGS + 0x10, 1920);
        put(w + SETTINGS + 0x14, 1080);
        put(w + SETTINGS + 0x58, 3);
        assert!(settings_text().contains(&("RaytracingQuality", 3)));
        assert!(!run.look(true), "no player: a load");
        assert_eq!((run.tag.size, run.tag.ray_tracing, run.tag.cap), ([1920, 1080], 3, 2));
    }

    #[test]
    fn a_phase_is_the_group_that_comes_next() {
        NEXT[0x30].store(0x44, Relaxed);
        assert_eq!((after(0x30), after(0x31), after(FRAME_END)), (0x44, 0x32, AFTER_FRAME));
    }
}
