//! How the in-game DLL and the snapshot program talk: one small shared block and two events, named after the game's
//! process id. Nothing is injected; the DLL only waits at a frame boundary while the other program does the work.

use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering::SeqCst};

use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_ALL_ACCESS, GetCurrentProcessId, GetCurrentThreadId, OpenEventW, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::HSTRING;

const MAGIC: u32 = 0x314B_464F;
const IDLE: u32 = 0;
const ASKED: u32 = 1;
const WORKING: u32 = 2;
const TAKEN: u32 = 3;
const REFUSED: u32 = 4;

#[repr(C)]
pub struct Shared {
    magic: AtomicU32,
    /// The snapshot program is attached and prepared.
    ready: AtomicU32,
    /// The snapshot program (its user) wants one at the next frame boundary; the value is the tag + 1.
    want: AtomicU32,
    state: AtomicU32,
    frame: AtomicU64,
    tag: AtomicU32,
    thread: AtomicU32,
    asked: AtomicI64,
    /// The snapshot program's process, so that nobody waits for a dead one.
    taker: AtomicU32,
}

struct Channel {
    map: HANDLE,
    view: *mut Shared,
    request: HANDLE,
    done: HANDLE,
}
// SAFETY: kernel handles and a shared block of atomics.
unsafe impl Send for Channel {}
// SAFETY: as above.
unsafe impl Sync for Channel {}

impl Channel {
    fn open(pid: u32, create: bool) -> windows::core::Result<Channel> {
        let name = |s: &str| HSTRING::from(format!("Local\\offline-kit-{pid}{s}"));
        // SAFETY: plain creation calls; the view is as large as the structure.
        unsafe {
            let map = if create {
                CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 4096, &name(""))?
            } else {
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &name(""))?
            };
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 4096).Value.cast::<Shared>();
            let mut c = Channel { map, view, request: HANDLE::default(), done: HANDLE::default() };
            if view.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            if create {
                c.request = CreateEventW(None, false, false, &name("-request"))?;
                c.done = CreateEventW(None, false, false, &name("-done"))?;
                c.shared().magic.store(MAGIC, SeqCst);
            } else {
                c.request = OpenEventW(EVENT_ALL_ACCESS, false, &name("-request"))?;
                c.done = OpenEventW(EVENT_ALL_ACCESS, false, &name("-done"))?;
            }
            Ok(c)
        }
    }
    fn shared(&self) -> &Shared {
        // SAFETY: mapped for as long as the channel lives; only atomics.
        unsafe { &*self.view }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        // SAFETY: our own view and handles, released once.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.cast() });
            for h in [self.map, self.request, self.done] {
                if !h.is_invalid() {
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nobody asked for a snapshot.
    Nothing,
    /// One was asked for, but the snapshot program is not running.
    NoTaker,
    /// The memory is frozen in a copy; the game goes on. Time this frame boundary took, in microseconds.
    Taken { tag: u32, us: u64 },
    /// The snapshot program said no (disk, memory, ...); its own log has the reason.
    Refused,
    /// No answer in time.
    TimedOut,
}

/// The DLL's side. Create it once at start; keep it for the life of the process.
pub struct GameSide {
    channel: Channel,
    /// How long to wait for the snapshot program to begin.
    pub patience_ms: u32,
}

/// How long to wait for a snapshot program that has begun and still lives. When the memory cannot be cloned, the whole
/// process stands still while it is copied to disk; the program gives up well before this.
const WORK_MS: u32 = 120_000;

impl GameSide {
    pub fn new() -> windows::core::Result<GameSide> {
        // SAFETY: a plain query.
        let pid = unsafe { GetCurrentProcessId() };
        Ok(GameSide { channel: Channel::open(pid, true)?, patience_ms: 1000 })
    }

    /// Call at the start of every frame on the main thread. `trigger` asks for a snapshot now, with a number that
    /// names the moment. Without one, and with nobody asking outside, this is one memory read.
    pub fn frame_boundary(&self, frame: u64, trigger: Option<u32>) -> Outcome {
        let s = self.channel.shared();
        let want = s.want.load(SeqCst);
        if want == 0 && trigger.is_none() {
            return Outcome::Nothing;
        }
        if s.ready.load(SeqCst) == 0 {
            return Outcome::NoTaker;
        }
        s.want.store(0, SeqCst);
        let tag = trigger.unwrap_or(want.wrapping_sub(1));
        let start = crate::qpc();
        s.frame.store(frame, SeqCst);
        s.tag.store(tag, SeqCst);
        // SAFETY: plain calls on our own events.
        unsafe {
            s.thread.store(GetCurrentThreadId(), SeqCst);
            s.asked.store(start, SeqCst);
            // A late answer to an earlier, abandoned request.
            WaitForSingleObject(self.channel.done, 0);
            s.state.store(ASKED, SeqCst);
            let _ = SetEvent(self.channel.request);
            if WaitForSingleObject(self.channel.done, self.patience_ms) != WAIT_OBJECT_0 {
                if s.state.compare_exchange(ASKED, IDLE, SeqCst, SeqCst).is_ok() {
                    return Outcome::TimedOut;
                }
                // It has begun. The state decides, not the wait's result: this process may have stood still meanwhile.
                let taker = OpenProcess(PROCESS_SYNCHRONIZE, false, s.taker.load(SeqCst));
                let until = start + i64::from(WORK_MS) * crate::qpc_frequency() / 1000;
                while s.state.load(SeqCst) == WORKING && crate::qpc() < until {
                    match &taker {
                        Ok(t) if WaitForMultipleObjects(&[self.channel.done, *t], false, 1000).0 == WAIT_OBJECT_0.0 + 1 => break,
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
                if let Ok(t) = taker {
                    let _ = CloseHandle(t);
                }
            }
        }
        let us = ((crate::qpc() - start) as i128 * 1_000_000 / crate::qpc_frequency() as i128) as u64;
        match s.state.swap(IDLE, SeqCst) {
            TAKEN => Outcome::Taken { tag, us },
            REFUSED => Outcome::Refused,
            _ => Outcome::TimedOut,
        }
    }
}

/// What the DLL asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub frame: u64,
    pub tag: u32,
    pub thread: u32,
    /// When it began to wait (performance counter).
    pub asked: i64,
}

/// The snapshot program's side.
pub struct TakerSide {
    channel: Channel,
}

impl TakerSide {
    /// None while the game has no such DLL loaded.
    pub fn open(pid: u32) -> Option<TakerSide> {
        let channel = Channel::open(pid, false).ok()?;
        (channel.shared().magic.load(SeqCst) == MAGIC).then_some(TakerSide { channel })
    }
    pub fn set_ready(&self, ready: bool) {
        // SAFETY: a plain query.
        self.channel.shared().taker.store(unsafe { GetCurrentProcessId() }, SeqCst);
        self.channel.shared().ready.store(ready.into(), SeqCst);
    }
    /// Asks the DLL to stop at its next frame boundary.
    pub fn want(&self, tag: u32) {
        self.channel.shared().want.store(tag.wrapping_add(1), SeqCst);
    }
    /// Waits for a request. After Some, [`answer`](Self::answer) must follow.
    pub fn wait(&self, ms: u32) -> Option<Request> {
        let s = self.channel.shared();
        // SAFETY: our own event.
        if unsafe { WaitForSingleObject(self.channel.request, ms) } != WAIT_OBJECT_0 {
            return None;
        }
        s.state.compare_exchange(ASKED, WORKING, SeqCst, SeqCst).ok()?;
        Some(Request { frame: s.frame.load(SeqCst), tag: s.tag.load(SeqCst), thread: s.thread.load(SeqCst), asked: s.asked.load(SeqCst) })
    }
    pub fn answer(&self, taken: bool) {
        self.channel.shared().state.store(if taken { TAKEN } else { REFUSED }, SeqCst);
        // SAFETY: our own event.
        unsafe {
            let _ = SetEvent(self.channel.done);
        }
    }
}

impl Drop for TakerSide {
    fn drop(&mut self) {
        self.set_ready(false);
        self.channel.shared().want.store(0, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_answered_and_nothing_waits_without_a_taker() {
        let game = GameSide::new().unwrap();
        assert_eq!(game.frame_boundary(1, None), Outcome::Nothing);
        assert_eq!(game.frame_boundary(1, Some(3)), Outcome::NoTaker);
        let taker = TakerSide::open(std::process::id()).unwrap();
        taker.set_ready(true);
        let t = std::thread::spawn(move || {
            let r = taker.wait(5000).unwrap();
            taker.answer(true);
            let r2 = taker.wait(5000).unwrap();
            taker.answer(false);
            // The user asks from outside.
            taker.want(9);
            let r3 = taker.wait(5000).unwrap();
            taker.answer(true);
            (r, r2, r3)
        });
        assert!(matches!(game.frame_boundary(5, Some(2)), Outcome::Taken { tag: 2, .. }));
        assert_eq!(game.frame_boundary(6, Some(0)), Outcome::Refused);
        while !matches!(game.frame_boundary(7, None), Outcome::Taken { tag: 9, .. }) {
            std::thread::yield_now();
        }
        let (r, r2, r3) = t.join().unwrap();
        assert_eq!((r.frame, r.tag, r2.frame, r3.tag), (5, 2, 6, 9));
        assert_eq!(game.frame_boundary(8, Some(1)), Outcome::NoTaker);
    }

    /// A program that takes a request and dies: the game waits for its end, not for the whole limit.
    #[test]
    fn a_dead_taker_does_not_hold_the_game() {
        let mut gone = std::process::Command::new("cmd").args(["/c", "ping -n 3 127.0.0.1 >nul"]).spawn().unwrap();
        // A channel of its own: the other test uses this process's.
        let name = std::process::id() ^ 0x4000_0000;
        let game = GameSide { channel: Channel::open(name, true).unwrap(), patience_ms: 200 };
        let taker = TakerSide::open(name).unwrap();
        taker.set_ready(true);
        taker.channel.shared().taker.store(gone.id(), SeqCst);
        let t = std::thread::spawn(move || taker.wait(5000).map(|_| taker));
        let start = std::time::Instant::now();
        assert_eq!(game.frame_boundary(1, Some(1)), Outcome::TimedOut);
        assert!((1.0..20.0).contains(&start.elapsed().as_secs_f64()), "{:?}", start.elapsed());
        assert!(t.join().unwrap().is_some());
        let _ = gone.wait();
    }
}
