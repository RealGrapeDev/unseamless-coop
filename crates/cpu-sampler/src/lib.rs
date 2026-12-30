//! A small sampling CPU profiler that lives inside the process it measures. See README.md.
//!
//! ```no_run
//! cpu_sampler::start(cpu_sampler::Config::new("logs/cpu-1.csp"))?;     // once, not from DllMain
//! // on the game's main thread, every frame:
//! cpu_sampler::frame_begin();
//! cpu_sampler::set_phase(0x4a);                                        // before each task group
//! // before the game shuts down or the DLL is unloaded:
//! let summary = cpu_sampler::stop();
//! # Ok::<(), cpu_sampler::StartError>(())
//! ```

#![cfg(all(windows, target_arch = "x86_64"))]

mod file;
mod modules;
mod os;
mod sampler;
mod stacks;
mod unwind;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GetModuleHandleExW};
use windows::Win32::System::Threading::{
    CreateEventW, CreateThread, GetCurrentThreadId, SetEvent, THREAD_CREATION_FLAGS, WaitForMultipleObjects,
};
use windows::core::PCWSTR;

/// What to measure and how much it may cost. [`Config::new`] gives the values meant for the game.
#[derive(Clone, Debug)]
pub struct Config {
    /// The file to write. It must not exist yet; its folder must.
    pub output: PathBuf,
    /// The main thread's id. None: the thread that calls [`frame_begin`] first.
    pub main_thread: Option<u32>,
    /// Wanted samples per second of the main thread. The budgets below usually hold it lower.
    pub main_hz: u32,
    /// Wanted samples per second of all other threads together.
    pub other_hz: u32,
    /// Name prefixes of the other threads to sample. All other threads only get their CPU time counted.
    pub workers: Vec<String>,
    /// Hard cap on the time threads are held per frame, in microseconds (every held thread counts as if the main
    /// thread had been held).
    pub frame_budget_us: u32,
    /// Hard cap on the sampler thread's own CPU time, in 1/1000 of one core.
    pub cpu_budget_permille: u32,
    /// Bytes of stack copied per sample (4 KiB to 64 KiB). Deeper frames are cut off.
    pub stack_bytes: usize,
    /// Frames longer than this are "slow". 0: 1.3 times the usual frame, and at least 2 ms over it.
    pub slow_frame_us: u32,
    /// No sampling when the last [`frame_begin`] is longer ago than this, which also covers the start and the end of
    /// the process. 0: sample always (tests).
    pub frame_gate_ms: u32,
    /// How often the call chain of one waiting place of the main thread is looked up (a waiting thread is otherwise
    /// never suspended). 0: never.
    pub wait_stacks: u8,
    /// Size limit of the file. Past half of it, only every second 10 s window is sampled, past 3/4 every fourth and so
    /// on, so a long session still fits.
    pub max_bytes: u64,
    /// Names for phase numbers the offline tool does not know (it reads the task groups' names from the exe).
    pub phase_names: Vec<(u16, String)>,
    /// Called on the sampler's thread with a line for the log.
    pub on_event: Option<fn(&str)>,
}

impl Config {
    pub fn new(output: impl Into<PathBuf>) -> Self {
        Config {
            output: output.into(),
            main_thread: None,
            main_hz: 1000,
            other_hz: 500,
            workers: ["FD4JobWorker", "GXWorkerThread", "GXRenderThread", "HavokWorkerThread"].map(String::from).into(),
            frame_budget_us: 200,
            cpu_budget_permille: 10,
            stack_bytes: 8 << 10,
            slow_frame_us: 0,
            frame_gate_ms: 500,
            wait_stacks: 4,
            max_bytes: 64 << 20,
            phase_names: vec![],
            on_event: None,
        }
    }
}

#[derive(Debug)]
pub enum StartError {
    AlreadyRunning,
    /// The output file could not be created (it exists, or its folder does not).
    File(std::io::Error),
    Os(windows::core::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            StartError::AlreadyRunning => f.write_str("the sampler is already running"),
            StartError::File(e) => write!(f, "the sampler's file: {e}"),
            StartError::Os(e) => write!(f, "the sampler's thread: {}", e.code()),
        }
    }
}
impl std::error::Error for StartError {}

/// Totals since [`start`], renewed once a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub seconds: f64,
    pub frames: u64,
    /// Frames the sampler was active in from start to end.
    pub covered_frames: u64,
    pub main_samples: u64,
    pub main_waiting: u64,
    pub other_samples: u64,
    /// Times a thread was held, and for how long in total and at worst.
    pub holds: u64,
    pub held_us: f64,
    pub worst_hold_us: f64,
    /// Mean time threads were held per covered frame, over the whole run.
    pub held_us_per_frame: f64,
    /// The sampler thread's own CPU time in 1/1000 of one core, in the last second.
    pub cpu_permille: f64,
    pub file_bytes: u64,
    /// Why the sampler ended, once it has.
    pub ended: Option<String>,
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static MAIN: AtomicU32 = AtomicU32::new(0);
static PHASE: AtomicU32 = AtomicU32::new(0);
/// Number of the current frame (0: none yet) and the start times of the last 256.
static FRAME: AtomicU32 = AtomicU32::new(0);
static STARTS: [AtomicI64; 256] = [const { AtomicI64::new(0) }; 256];
static STATS: Mutex<Option<Stats>> = Mutex::new(None);
static CONTROL: Mutex<Option<Control>> = Mutex::new(None);

struct Control {
    thread: HANDLE,
    id: u32,
    stop: HANDLE,
    done: HANDLE,
}
// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Control {}

/// Tags what the main thread does from here on. One relaxed store; call it as often as you like.
#[inline]
pub fn set_phase(phase: u16) {
    PHASE.store(u32::from(phase), Ordering::Relaxed);
}

/// Holds the sampler back (no thread is held and nothing is recorded) or lets it go on; [`start`] begins unpaused. One
/// store, from any thread: for blocks with and without the sampler, whose difference is what it costs.
#[inline]
pub fn pause(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// Marks the start of a frame. Main thread only. About 30 ns.
#[inline]
pub fn frame_begin() {
    if !RUNNING.load(Ordering::Relaxed) {
        return;
    }
    if MAIN.load(Ordering::Relaxed) == 0 {
        // SAFETY: a plain query.
        MAIN.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    }
    let n = FRAME.load(Ordering::Relaxed).wrapping_add(1);
    STARTS[n as usize & 255].store(os::now(), Ordering::Relaxed);
    FRAME.store(n, Ordering::Release);
}

/// The totals so far (None before the first [`start`]).
pub fn stats() -> Option<Stats> {
    lock(&STATS).clone()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn close(h: HANDLE) {
    // SAFETY: our own handle, closed once.
    unsafe {
        let _ = CloseHandle(h);
    }
}

/// Starts the sampler's thread. Nothing is sampled until the first [`frame_begin`].
pub fn start(config: Config) -> Result<(), StartError> {
    let mut control = lock(&CONTROL);
    if let Some(c) = control.take() {
        // A sampler that ended by itself may be replaced; a running one may not.
        if RUNNING.load(Ordering::SeqCst) || !wait_done(&c, 0) {
            *control = Some(c);
            return Err(StartError::AlreadyRunning);
        }
        release(c);
    }
    let out = file::Out::create(&config.output, config.max_bytes.max(1 << 20)).map_err(StartError::File)?;
    MAIN.store(config.main_thread.unwrap_or(0), Ordering::SeqCst);
    FRAME.store(0, Ordering::SeqCst);
    PHASE.store(0, Ordering::SeqCst);
    PAUSED.store(false, Ordering::SeqCst);
    *lock(&STATS) = Some(Stats::default());

    // SAFETY: plain creation calls; `job` is taken over by the new thread, or taken back when there is none.
    unsafe {
        let stop = CreateEventW(None, true, false, None).map_err(StartError::Os)?;
        let done = CreateEventW(None, true, false, None).map_err(|e| {
            close(stop);
            StartError::Os(e)
        })?;
        // The thread keeps this module (our host DLL) loaded until it has left our code for good.
        let mut module = HMODULE::default();
        let fail = |e| {
            close(stop);
            close(done);
            StartError::Os(e)
        };
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, PCWSTR(thread_main as *const u16), &mut module).map_err(fail)?;
        let job = Box::into_raw(Box::new(Job { config, out, stop, done, module }));
        let mut id = 0;
        RUNNING.store(true, Ordering::SeqCst);
        match CreateThread(None, 256 << 10, Some(thread_main), Some(job.cast()), THREAD_CREATION_FLAGS(0), Some(&mut id)) {
            Ok(thread) => *control = Some(Control { thread, id, stop, done }),
            Err(e) => {
                RUNNING.store(false, Ordering::SeqCst);
                drop(Box::from_raw(job));
                let _ = windows::Win32::Foundation::FreeLibrary(module);
                return Err(fail(e));
            }
        }
    }
    Ok(())
}

/// Stops the sampler, finishes the file and returns the totals. When it returns, no thread is held and the sampler
/// touches nothing any more. Call it before the game's shutdown and before unloading the DLL; also safe in `DllMain`
/// at process exit, where the sampler's thread is already gone.
pub fn stop() -> Option<Stats> {
    let mut control = lock(&CONTROL);
    let c = control.take()?;
    // SAFETY: our own event.
    unsafe {
        let _ = SetEvent(c.stop);
        // From the sampler's own callback: it stops after returning.
        if GetCurrentThreadId() == c.id || !wait_done(&c, 5000) {
            *control = Some(c);
            return stats();
        }
    }
    release(c);
    RUNNING.store(false, Ordering::SeqCst);
    stats()
}

/// Waits for the "done" event, or for the thread's end when the process killed it.
fn wait_done(c: &Control, ms: u32) -> bool {
    // SAFETY: two handles we own.
    unsafe { WaitForMultipleObjects(&[c.done, c.thread], false, ms).0 < WAIT_OBJECT_0.0 + 2 }
}

fn release(c: Control) {
    close(c.thread);
    close(c.stop);
    close(c.done);
}

struct Job {
    config: Config,
    out: file::Out,
    stop: HANDLE,
    done: HANDLE,
    module: HMODULE,
}

unsafe extern "system" fn thread_main(job: *mut core::ffi::c_void) -> u32 {
    // SAFETY: `start` made this box and gave it to us alone.
    let Job { config, out, stop, done, module } = *unsafe { Box::from_raw(job.cast::<Job>()) };
    let event = config.on_event;
    let why = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sampler::run(config, out, stop)));
    RUNNING.store(false, Ordering::SeqCst);
    let why = why.unwrap_or_else(|_| "an internal error".into());
    if let Some(s) = lock(&STATS).as_mut() {
        s.ended = Some(why.clone());
    }
    if let Some(f) = event {
        let _ = std::panic::catch_unwind(|| f(&format!("cpu sampler ended: {why}")));
    }
    drop(why);
    // SAFETY: `done` is closed only after it was signalled. The last call gives the module reference back and ends the
    // thread without returning into our code. `done` comes first so that `stop` never waits for the thread's own exit,
    // which needs the loader lock.
    unsafe {
        let _ = SetEvent(done);
        windows::Win32::System::LibraryLoader::FreeLibraryAndExitThread(module, 0)
    }
}
