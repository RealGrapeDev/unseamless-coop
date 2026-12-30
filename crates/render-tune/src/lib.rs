//! Frame timing and rendering fixes for ELDEN RING 2.7.2.0, usable from any DLL in the game's process.
//!
//! What it does, all of it on by default:
//! - **measures**: the real frame cut into its parts, the frame limiter's wait, the wait for the graphics
//!   card, slow frames with their likely cause, video memory, pipelines, far-shadow refreshes, processor time per
//!   group of threads, and whether another tool already changed the game code this plan touches (`report.rs`);
//! - **the dark flicker**: draws every environment-light box the plain way (`ambient.rs`);
//! - **the far shadow jump**: refreshes the stored sun shadows in small steps (`shadow.rs`);
//! - **the ray-tracing updates**: moving objects no longer wait for each other (`overlap.rs`), measured by itself while
//!   the owner plays alone (`compare.rs`);
//! - **hitches**: smaller video memory blocks and pipelines that are kept longer (`values.rs`).
//!
//! Only in a build with the feature `profile-session` (never the one friends get), and there only when its script asks for it
//! through the environment (`profile.rs`): the CPU sampler, copies of
//! the game's memory for offline tests, a record of every frame, and the game's own 120 fps mode for the second part. If
//! the script asks for that too, the session plays itself with a pad of its own (`auto.rs`).
//!
//! There, but off by default: a shorter ray-tracing distance (`values.rs`), because it can be seen.
//!
//! Rules it keeps: no Direct3D or DXGI object or function is touched. Game code is changed in one way only: the target
//! of a 5-byte call whose bytes are exactly the game's (`game/patch.rs`; 18 calls for the timing, two for the updates).
//! Every write checks the way to the field, a landmark and the exact original value first, and can be undone; a part
//! that meets something it does not know switches itself off and says so in the log; nothing reaches a save. The addresses are 2.7.2.0's, and the
//! executable's header is checked before the first read: on any other version nothing runs.
//!
//! The whole surface: [`start`] once on a thread of your own (it waits for the game's task system), and [`tick`] once
//! a frame if the host runs the frame-begin task itself. Only one copy works per process; the second gets
//! [`Refused::AlreadyActive`].
//!
//! The DLL that holds this library must stay loaded: its tasks cannot be unregistered.

mod ambient;
#[cfg(all(windows, feature = "profile-session"))]
mod auto;
mod cause;
mod compare;
mod frame;
#[cfg(windows)]
mod game;
mod logfile;
mod overlap;
#[cfg(all(windows, feature = "profile-session"))]
mod profile;
mod report;
mod settings;
mod shadow;
mod sites;
mod stats;
mod timers;
mod values;

use std::path::PathBuf;

/// Who runs the frame-begin work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ticks {
    /// The library registers its own task.
    OwnTask,
    /// The host calls [`tick`] once a frame, on the main thread, in the FrameBegin task group.
    Host,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The folder of the DLL: settings and logs go below it.
    pub dll_dir: PathBuf,
    /// The host's name for the log header.
    pub name: &'static str,
    pub ticks: Ticks,
    /// Shows a line to the player in the game's own style; called on the main thread inside a task, returns whether the
    /// game took it. Used by a profiling session only.
    pub message: Option<fn(&str) -> bool>,
}

/// The parts that change something, for [`set_part`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    PlainLightBoxes = 0,
    SmoothFarShadows = 1,
    /// The overlapped ray-tracing updates.
    OverlapUpdates = 2,
    /// 64 MB video memory blocks.
    SmallBlocks = 3,
    /// Pipelines kept six times as long.
    KeepPipelines = 4,
    /// The shorter ray-tracing distance (off unless asked for).
    LightRayTracing = 5,
    /// The timed calls: they change nothing but the time stamps.
    TimedCalls = 6,
}

#[cfg_attr(not(windows), allow(dead_code))]
const PARTS: usize = 7;

/// Why nothing was started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The process is not ELDEN RING 2.7.2.0.
    WrongGame(String),
    /// The game was started with its anti-cheat.
    AntiCheat(String),
    /// Another DLL in this process already runs this library.
    AlreadyActive,
    NoLog(String),
    /// The game's task system did not come up in time.
    NoTasks,
    /// A profiling session was asked for and its folder cannot be used.
    #[cfg(feature = "profile-session")]
    Session(String),
}

impl Refused {
    /// In plain words, for a log.
    pub fn text(&self) -> String {
        match self {
            Refused::WrongGame(why) => why.clone(),
            Refused::AntiCheat(why) => format!("the anti-cheat is on ({why})"),
            Refused::AlreadyActive => "another DLL in this process already runs it".into(),
            Refused::NoLog(why) => format!("no log file ({why})"),
            Refused::NoTasks => "the game's task system did not come up".into(),
            #[cfg(feature = "profile-session")]
            Refused::Session(why) => format!("the profiling session cannot start ({why})"),
        }
    }
}

/// The profiling session this process was started for, if any: what the host needs to know of it. The environment is
/// read once.
#[cfg(all(windows, feature = "profile-session"))]
pub fn profile_session() -> Option<Result<ProfileSession, String>> {
    profile::session().map(|s| s.as_ref().map(|s| ProfileSession { save_extension: s.wishes.save_extension.clone(), with_coop: s.wishes.with_coop }).map_err(Clone::clone))
}

/// Tells the session's script that the game uses the session's save copy, or why the host is about to end the game. With
/// the save copy in place, a session that plays itself gets its pad here, before the game looks for pads.
#[cfg(all(windows, feature = "profile-session"))]
pub fn profile_answer(result: Result<(), &str>) {
    if result.is_ok() {
        game::prepare_session();
    }
    profile::answer(result);
}

/// See [`profile_session`].
#[cfg(feature = "profile-session")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSession {
    /// The game must read and write `ER0000.<this>` and nothing else.
    pub save_extension: String,
    /// The host's own features run too.
    pub with_coop: bool,
}

/// Write one line saying why [`start`] refused, in a log file of its own (for a host without a log).
#[cfg(windows)]
pub fn log_refused(dll_dir: &std::path::Path, name: &str, why: &Refused) {
    game::log_refused(dll_dir, name, why)
}

/// Start measuring and fixing. Blocks until the game's task system is up: never call it on the main thread or in
/// `DllMain`.
#[cfg(windows)]
pub fn start(options: Options) -> Result<(), Refused> {
    game::start(options)
}

/// The host's per-frame call (does nothing with [`Ticks::OwnTask`]).
#[cfg(windows)]
pub fn tick() {
    game::tick()
}

/// Switch a fix off (the game's value goes back) or on again; taken within half a second.
#[cfg(windows)]
pub fn set_part(part: Part, on: bool) {
    game::set_part(part, on)
}

/// The folder of a loaded module (its handle as a number), for [`Options::dll_dir`].
#[cfg(windows)]
pub fn folder_of(module: usize) -> Option<PathBuf> {
    game::folder_of(module)
}
