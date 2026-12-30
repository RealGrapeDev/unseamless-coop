//! Taking a snapshot of a running process from outside.
//!
//! The process is frozen, its thread registers are read, its address space is cloned (copy on write) and it runs on.
//! The clone is then written to disk at leisure. Only the clone's creation is felt as a pause.
//!
//! Windows can refuse to clone a process (error 1450 on the real game). Then the process stands still while its memory is
//! read directly and written to the fastest disk ([`Target::copy_held`]): seconds instead of milliseconds, but no memory.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_ALL_AMD64, GetThreadContext};
use windows::Win32::System::Diagnostics::ProcessSnapshotting::{
    HPSS, PSS_CAPTURE_VA_CLONE, PSS_QUERY_VA_CLONE_INFORMATION, PSS_VA_CLONE_INFORMATION, PssCaptureSnapshot, PssFreeSnapshot,
    PssQuerySnapshot,
};
use windows::Win32::System::Memory::{PAGE_GUARD, PAGE_NOACCESS, PAGE_NOCACHE, PAGE_WRITECOMBINE};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetThreadId, OpenProcess, PROCESS_CREATE_PROCESS, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_SUSPEND_RESUME, PROCESS_VM_OPERATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
};

use crate::meta::{Meta, Region, SLOT, State, Thread, lay_out};
use crate::win::{self, Doing, Handle, Res};

/// Under this much free disk space nothing is taken.
pub const MIN_FREE_DISK: u64 = 60 << 30;
/// Commit that must stay free after the clone is made.
const SPARE_COMMIT: u64 = 2 << 30;
/// Shared memory read after the pause: at most this much.
const MAX_LATE: u64 = 2 << 30;
const PRIVATE: u32 = 0x20000;
const MAPPED: u32 = 0x40000;
/// The longest a process may stand still for a direct copy: then the copy is given up and the process goes on.
pub const LONGEST_HOLD: Duration = Duration::from_secs(60);
/// When even giving up does not come through (a disk that hangs), the watchdog lets the process go this much later.
const WATCHDOG_AFTER: Duration = Duration::from_secs(10);
/// Disk space that stays free beside a file in the staging folder.
const SPARE_STAGING: u64 = 30 << 30;

const NOTE: &str = "README - PRIVATE, DO NOT SHARE.txt";
const README: &str = "\
THESE FILES ARE PRIVATE. NEVER SHARE THEM.

memory.bin is a copy of the game's whole memory. It can hold your account name, your Steam ID, character names,
the names of players you met, chat, and other personal data. Do not upload it, do not send it to anybody, do not
attach it to a bug report. The offline tools never print text from it.
Delete the whole folder when the work is done.
";

/// The target, opened and checked before the moment comes, so that nothing slow is left for the pause.
pub struct Target {
    process: Handle,
    change: Option<Handle>,
    exe_name: String,
    exe_sha256: String,
}

/// A frozen copy, not yet on disk.
pub struct Frozen {
    clone: HPSS,
    memory: HANDLE,
    threads: Vec<(Handle, Vec<u8>)>,
    /// Times in microseconds: freezing and reading registers, cloning, whole pause.
    pub freeze_us: u64,
    pub clone_us: u64,
    pub pause_us: u64,
    /// Memory Windows had to promise for the clone.
    pub commit: u64,
    qpc: i64,
}

impl Drop for Frozen {
    fn drop(&mut self) {
        // SAFETY: our own snapshot handle, freed once.
        unsafe {
            PssFreeSnapshot(GetCurrentProcess(), self.clone);
        }
    }
}

fn micros(since: Instant) -> u64 {
    since.elapsed().as_micros() as u64
}

impl Target {
    pub fn open(pid: u32) -> Res<Target> {
        let access = PROCESS_QUERY_INFORMATION
            | PROCESS_VM_READ
            | PROCESS_VM_OPERATION
            | PROCESS_DUP_HANDLE
            | PROCESS_CREATE_PROCESS
            | PROCESS_SUSPEND_RESUME
            | PROCESS_SET_INFORMATION;
        // SAFETY: plain calls with our own buffers.
        unsafe {
            let process = Handle(OpenProcess(access, false, pid).doing("opening the game (is it running as administrator?)")?);
            let mut path = [0u16; 1024];
            let mut n = path.len() as u32;
            QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut n)
                .doing("the exe's name")?;
            let path = PathBuf::from(String::from_utf16_lossy(&path[..n as usize]));
            let exe_sha256 = win::sha256(&std::fs::read(&path).doing("reading the exe")?);
            // A freeze through this object ends by itself if we die, so the game can never stay frozen.
            let mut change = HANDLE::default();
            let status = win::NtCreateProcessStateChange(&mut change, 0x1F_0001, std::ptr::null(), process.0, 0);
            let exe_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Ok(Target { process, change: (status >= 0).then_some(Handle(change)), exe_name, exe_sha256 })
        }
    }

    pub fn exe(&self) -> (&str, &str) {
        (&self.exe_name, &self.exe_sha256)
    }

    pub fn handle(&self) -> HANDLE {
        self.process.0
    }

    /// Private memory of the target, which is what a clone must be able to double in the worst case.
    pub fn private_bytes(&self) -> u64 {
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: the structure is ours; the extended one begins with the plain one.
        unsafe {
            let _ = K32GetProcessMemoryInfo(self.process.0, (&raw mut c).cast(), size);
        }
        c.PrivateUsage as u64
    }

    /// Whether the disk has room. Call it before every snapshot.
    pub fn check_room(&self, dir: &Path) -> Res<()> {
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        let free = win::free_disk(dir)?;
        if free < MIN_FREE_DISK {
            return Err(format!("only {:.0} GB free on the target drive; {} GB are required", gb(free), MIN_FREE_DISK >> 30));
        }
        Ok(())
    }

    /// Why a clone is not even tried: Windows must promise as much memory again as the process has.
    pub fn check_memory(&self) -> Res<()> {
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        let private = self.private_bytes();
        let (_, commit) = win::free_memory();
        if commit < private + SPARE_COMMIT {
            return Err(format!("Windows can promise only {:.1} GB more memory, a clone may need {:.1} GB", gb(commit), gb(private + SPARE_COMMIT)));
        }
        Ok(())
    }

    fn set_frozen(&self, frozen: bool) -> i32 {
        // SAFETY: handles we own; action 0 suspends, 1 resumes.
        unsafe {
            match &self.change {
                Some(c) => win::NtChangeProcessState(c.0, self.process.0, !frozen as u32, std::ptr::null(), 0, 0),
                None if frozen => win::NtSuspendProcess(self.process.0),
                None => win::NtResumeProcess(self.process.0),
            }
        }
    }

    /// Every thread with its registers. Asking for them also waits until a frozen thread has really stopped.
    fn registers(&self) -> Vec<(Handle, Vec<u8>)> {
        let mut threads: Vec<(Handle, Vec<u8>)> = Vec::with_capacity(512);
        let mut last = HANDLE::default();
        // SAFETY: `last` is null or a handle still held in `threads`; the context buffer is aligned and ours.
        unsafe {
            // GET_CONTEXT | QUERY_INFORMATION
            while threads.len() < 4096 {
                let mut next = HANDLE::default();
                if win::NtGetNextThread(self.process.0, last, 0x8 | 0x40, 0, 0, &mut next) < 0 {
                    break;
                }
                last = next;
                let mut c = Aligned(CONTEXT { ContextFlags: CONTEXT_ALL_AMD64, ..Default::default() });
                let ok = GetThreadContext(next, &mut c.0).is_ok();
                let bytes = std::slice::from_raw_parts((&raw const c.0).cast::<u8>(), size_of::<CONTEXT>());
                threads.push((Handle(next), if ok { bytes.to_vec() } else { vec![] }));
            }
        }
        threads
    }

    /// The pause: freeze, registers, clone, go on.
    pub fn freeze(&self) -> Res<Frozen> {
        let (_, commit) = win::free_memory();
        let start = Instant::now();
        let mut threads = Vec::with_capacity(512);
        let status = self.set_frozen(true);
        if status < 0 {
            return Err(format!("freezing the game failed ({status:#x})"));
        }
        threads.extend(self.registers());
        let freeze_us = micros(start);
        let mut clone = HPSS::default();
        let before = Instant::now();
        // SAFETY: plain call; the result is freed by `Frozen`.
        let error = unsafe { PssCaptureSnapshot(self.process.0, PSS_CAPTURE_VA_CLONE, None, &mut clone) };
        let clone_us = micros(before);
        let resumed = self.set_frozen(false);
        let pause_us = micros(start);
        if error != 0 {
            return Err(format!("Windows could not clone the game's memory (error {error})"));
        }
        let mut info = PSS_VA_CLONE_INFORMATION::default();
        // SAFETY: the structure is ours and the class matches it.
        let error = unsafe { PssQuerySnapshot(clone, PSS_QUERY_VA_CLONE_INFORMATION, (&raw mut info).cast(), size_of_val(&info) as u32) };
        let frozen = Frozen {
            clone,
            memory: info.VaCloneHandle,
            threads,
            freeze_us,
            clone_us,
            pause_us,
            commit: commit.saturating_sub(win::free_memory().1),
            qpc: crate::qpc(),
        };
        if error != 0 || resumed < 0 {
            return Err(format!("the clone is not usable (error {error}, resume {resumed:#x})"));
        }
        Ok(frozen)
    }

    /// Writes a frozen copy into a new folder. Returns the description and some numbers for the log.
    pub fn save(&self, frozen: &Frozen, dir: &Path, frame: u64, tag: u32, main_thread: u32) -> Res<Saved> {
        let start = Instant::now();
        std::fs::create_dir(dir).doing("creating the snapshot folder")?;
        std::fs::write(dir.join(NOTE), README).doing("writing the note")?;

        // Everything that needs the living game comes first: it may be closed while the copy is still being written.
        let modules = win::modules(self.process.0);
        let exe =
            modules.iter().find(|m| m.name.eq_ignore_ascii_case(&self.exe_name)).cloned().ok_or("the exe is not in the module list")?;
        let threads = describe_threads(&frozen.threads);

        let mut regions: Vec<Region> = win::walk(frozen.memory).iter().filter(|r| r.committed).map(classify).collect();
        let cloned = regions.len();
        // What the clone lacks: shared memory that is not inherited, and memory of devices.
        let mut late_total = 0;
        let mut extra = vec![];
        for r in win::walk(self.process.0).iter().filter(|r| r.committed && r.at < 0x7fff_ffff_0000) {
            let mut at = r.at;
            let first = regions.partition_point(|c| c.end() <= r.at);
            for c in
                regions[first..].iter().take_while(|c| c.at < r.at + r.size).map(|c| (c.at, c.end())).chain([(r.at + r.size, u64::MAX)])
            {
                if c.0 > at {
                    let mut e = classify(&win::Raw { at, size: c.0 - at, ..*r });
                    if e.state == State::Stored {
                        // New private memory since the pause does not belong to the moment.
                        if r.kind == PRIVATE {
                            at = c.1;
                            continue;
                        }
                        late_total += e.size;
                        e.state = if late_total > MAX_LATE { State::Unreadable } else { State::Late };
                    }
                    extra.push(e);
                }
                at = c.1;
            }
        }
        regions.extend(extra);
        regions.sort_by_key(|r| r.at);

        // Pages that cannot be read are found while writing, so the places in the file are given first.
        let file_size = lay_out(&mut regions);
        let file = sparse_file(&dir.join("memory.bin"), false)?;
        set_size(&file, file_size)?;
        let written = write_memory(frozen.memory, self.process.0, &file, &mut regions, None)?;
        drop(file);

        let meta = Meta {
            exe_name: self.exe_name.clone(),
            exe_sha256: self.exe_sha256.clone(),
            exe_base: exe.base,
            exe_size: exe.size,
            frame,
            tag,
            qpc: frozen.qpc,
            qpc_frequency: crate::qpc_frequency(),
            pause_us: frozen.pause_us,
            main_thread,
            file_size,
            modules,
            threads,
            regions,
        };
        // Written last: a folder without it is an unfinished snapshot.
        std::fs::write(dir.join("snapshot.txt"), meta.encode()).doing("writing snapshot.txt")?;
        Ok(Saved { meta, cloned_regions: cloned, written, seconds: start.elapsed().as_secs_f64() })
    }

    /// The way without a clone: the process stands still until its memory is on disk. `staging`: a folder on a faster disk
    /// for the time of the pause; the file is moved into `dir` afterwards and never stays there, not even when this program
    /// is killed. `before_going_on` runs once, before the process goes on, and gets whether the memory was copied.
    pub fn copy_held(&self, dir: &Path, staging: Option<&Path>, moment: Moment, before_going_on: impl FnOnce(bool)) -> Res<Saved> {
        std::fs::create_dir(dir).doing("creating the snapshot folder")?;
        let result = self.copy_held_into(dir, staging, moment, before_going_on);
        if let Some(s) = staging {
            // Only when nothing is in it.
            let _ = std::fs::remove_dir(s);
        }
        if result.is_err() {
            // Half a copy is of no use and private all the same. Only files made here.
            for f in ["memory.bin", "snapshot.txt", NOTE] {
                let _ = std::fs::remove_file(dir.join(f));
            }
            let _ = std::fs::remove_dir(dir);
        }
        result
    }

    fn copy_held_into(&self, dir: &Path, staging: Option<&Path>, moment: Moment, before_going_on: impl FnOnce(bool)) -> Res<Saved> {
        let mut answer = Answer(Some(before_going_on));
        if self.change.is_none() {
            return Err("this Windows cannot let the game go on by itself if the copying program dies: no direct copy".into());
        }
        std::fs::write(dir.join(NOTE), README).doing("writing the note")?;
        // Everything that can fail beforehand does so before the process stands still.
        let room = self.private_bytes() + MAX_LATE + SPARE_STAGING;
        let staging = staging.filter(|s| std::fs::create_dir_all(s).is_ok() && win::free_disk(s).is_ok_and(|f| f > room));
        let last = dir.join("memory.bin");
        let first = staging.map(|s| s.join(format!("snapshot-{}.part", std::process::id())));
        let file = sparse_file(first.as_deref().unwrap_or(&last), first.is_some())?;

        let (done, waits) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            // It holds nothing but the two handles, and runs even when this thread is stuck in the disk driver.
            scope.spawn(move || {
                if waits.recv_timeout(LONGEST_HOLD + WATCHDOG_AFTER) == Err(mpsc::RecvTimeoutError::Timeout) {
                    self.set_frozen(false);
                    eprintln!("snapshot: the copy hangs; the game goes on, this program ends");
                    std::process::exit(3);
                }
            });
            let held = self.hold();
            // Dropped on every way out of here, which ends the watchdog.
            let armed = done;
            let (mut meta, written, held) = self.copy_while_held(held?, &file, moment)?;
            answer.give(true);
            meta.pause_us = held.release()?;
            let (hold_seconds, start) = (meta.pause_us as f64 / 1e6, Instant::now());
            drop(armed);
            if first.is_some() {
                move_file(&file, &last, meta.file_size)?;
            }
            // A staging file deletes itself here.
            drop(file);
            std::fs::write(dir.join("snapshot.txt"), meta.encode()).doing("writing snapshot.txt")?;
            let cloned_regions = meta.regions.len();
            Ok(Saved { meta, cloned_regions, written, seconds: hold_seconds + start.elapsed().as_secs_f64() })
        })
    }

    fn copy_while_held<'a>(&self, held: Held<'a>, file: &Handle, moment: Moment) -> Res<(Meta, u64, Held<'a>)> {
        let threads = self.registers();
        let before: Vec<u64> = threads.iter().map(|t| win::cycles(t.0.0)).collect();
        // A thread that is just ending may have none; the one at the frame boundary must.
        // SAFETY: queries on our handles.
        let main = threads.iter().find(|t| moment.thread == 0 || unsafe { GetThreadId(t.0.0) } == moment.thread);
        if main.is_none_or(|t| t.1.is_empty()) {
            return Err("the main thread's registers could not be read".into());
        }
        let qpc = crate::qpc();
        let modules = win::modules(self.process.0);
        let exe =
            modules.iter().find(|m| m.name.eq_ignore_ascii_case(&self.exe_name)).cloned().ok_or("the exe is not in the module list")?;
        let mut shared = 0;
        let mut regions: Vec<Region> = win::walk(self.process.0)
            .iter()
            .filter(|r| r.committed && r.at < 0x7fff_ffff_0000)
            .map(|r| {
                let mut e = classify(r);
                if r.kind == MAPPED && e.state == State::Stored {
                    shared += r.size;
                    if shared > MAX_LATE {
                        e.state = State::Unreadable;
                    }
                }
                e
            })
            .collect();
        let file_size = lay_out(&mut regions);
        set_size(file, file_size)?;
        let written = write_memory(self.process.0, self.process.0, file, &mut regions, Some(held.since + LONGEST_HOLD))?;
        // Nothing may have run meanwhile, or the copy is not one moment.
        let ran = threads.iter().zip(&before).filter(|(t, b)| win::cycles(t.0.0) != **b).count();
        let now = self.registers().len();
        if ran > 0 || now != threads.len() {
            return Err(format!("the game did not stand still ({ran} threads ran, {} before and {now} after)", threads.len()));
        }
        let meta = Meta {
            exe_name: self.exe_name.clone(),
            exe_sha256: self.exe_sha256.clone(),
            exe_base: exe.base,
            exe_size: exe.size,
            frame: moment.frame,
            tag: moment.tag,
            qpc,
            qpc_frequency: crate::qpc_frequency(),
            pause_us: 0,
            main_thread: moment.thread,
            file_size,
            modules,
            threads: describe_threads(&threads),
            regions,
        };
        Ok((meta, written, held))
    }

    fn hold(&self) -> Res<Held<'_>> {
        let since = Instant::now();
        let status = self.set_frozen(true);
        if status < 0 {
            return Err(format!("freezing the game failed ({status:#x})"));
        }
        Ok(Held { target: self, since, over: false })
    }
}

/// Which moment a snapshot belongs to: the game's frame number, the caller's number for it, the thread at the boundary.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moment {
    pub frame: u64,
    pub tag: u32,
    pub thread: u32,
}

/// Calls back exactly once: with false when nobody did before the end.
struct Answer<F: FnOnce(bool)>(Option<F>);
impl<F: FnOnce(bool)> Answer<F> {
    fn give(&mut self, taken: bool) {
        if let Some(f) = self.0.take() {
            f(taken);
        }
    }
}
impl<F: FnOnce(bool)> Drop for Answer<F> {
    fn drop(&mut self) {
        self.give(false);
    }
}

/// A process that stands still, for as long as this lives.
struct Held<'a> {
    target: &'a Target,
    since: Instant,
    over: bool,
}
impl Held<'_> {
    /// Lets it go on. Returns how long it stood still, in microseconds.
    fn release(mut self) -> Res<u64> {
        self.over = true;
        let status = self.target.set_frozen(false);
        let us = micros(self.since);
        if status < 0 { Err(format!("letting the game go on failed ({status:#x}); it goes on when this program ends")) } else { Ok(us) }
    }
}
impl Drop for Held<'_> {
    fn drop(&mut self) {
        if !self.over {
            self.target.set_frozen(false);
        }
    }
}

fn describe_threads(threads: &[(Handle, Vec<u8>)]) -> Vec<Thread> {
    let describe = |(h, context): &(Handle, Vec<u8>)| {
        let mut info = [0u64; 6];
        // SAFETY: THREAD_BASIC_INFORMATION is 48 bytes; its second field is the TEB.
        let status = unsafe { win::NtQueryInformationThread(h.0, 0, info.as_mut_ptr().cast(), 48, std::ptr::null_mut()) };
        Thread {
            // SAFETY: a query on our handle.
            id: unsafe { GetThreadId(h.0) },
            teb: if status >= 0 { info[1] } else { 0 },
            name: win::thread_name(h.0),
            context: context.clone(),
        }
    };
    threads.iter().map(describe).collect()
}

/// Writes every region with bytes into its place. Late regions are read from the living process. Gives up at the deadline.
fn write_memory(memory: HANDLE, living: HANDLE, file: &Handle, regions: &mut Vec<Region>, deadline: Option<Instant>) -> Res<u64> {
    const CHUNK: usize = 4 << 20;
    let (free_tx, free_rx) = mpsc::sync_channel::<Buffer>(6);
    let (full_tx, full_rx) = mpsc::sync_channel::<(u64, usize, Buffer)>(6);
    for _ in 0..6 {
        free_tx.send(Buffer::new(CHUNK)).unwrap();
    }
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || -> Res<u64> {
            let mut written = 0;
            for (at, len, buffer) in full_rx {
                written += write_used(file, at, &buffer.bytes()[..len])?;
                let _ = free_tx.send(buffer);
            }
            Ok(written)
        });
        let mut split = vec![];
        let mut fill: Option<(u64, usize, Buffer)> = None;
        let mut dead = false;
        let mut late = false;
        'all: for r in regions.iter().filter(|r| r.state.has_bytes()) {
            let source = if r.state == State::Late { living } else { memory };
            let mut done = 0;
            while done < r.size {
                // A buffer covers a run of the file that begins on a 64 KB border and has no gap in it.
                let place = r.file + done;
                let fits = fill.as_ref().is_some_and(|(at, _, _)| place >= *at && place < *at + CHUNK as u64);
                if !fits {
                    if deadline.is_some_and(|d| Instant::now() > d) {
                        late = true;
                        break 'all;
                    }
                    if let Some(f) = fill.take()
                        && full_tx.send(f).is_err()
                    {
                        dead = true;
                        break 'all;
                    }
                    let Ok(mut b) = free_rx.recv() else {
                        dead = true;
                        break 'all;
                    };
                    b.bytes_mut().fill(0);
                    fill = Some((place / SLOT * SLOT, 0, b));
                }
                let (at, len, buffer) = fill.as_mut().unwrap();
                let from = (place - *at) as usize;
                let n = (r.size - done).min((CHUNK - from) as u64) as usize;
                let out = &mut buffer.bytes_mut()[from..from + n];
                if !win::read(source, r.at + done, out) {
                    for (i, page) in out.chunks_mut(4096).enumerate() {
                        if !win::read(source, r.at + done + i as u64 * 4096, page) {
                            page.fill(0);
                            split.push(r.at + done + i as u64 * 4096);
                        }
                    }
                }
                *len = (*len).max((from + n).next_multiple_of(SLOT as usize));
                done += n as u64;
            }
        }
        if let Some(f) = fill.take()
            && !dead
            && !late
        {
            let _ = full_tx.send(f);
        }
        drop(full_tx);
        drop(free_rx);
        let written = writer.join().map_err(|_| "the writer stopped")??;
        if late {
            return Err(format!("the copy was given up after {} s", LONGEST_HOLD.as_secs()));
        }
        mark_unreadable(regions, &split);
        Ok(written)
    })
}

/// What [`Target::save`] did.
pub struct Saved {
    pub meta: Meta,
    pub cloned_regions: usize,
    /// Bytes really on disk; the rest of the file is holes.
    pub written: u64,
    pub seconds: f64,
}

#[repr(C, align(16))]
struct Aligned(CONTEXT);

fn classify(r: &win::Raw) -> Region {
    let state = if r.protect & (PAGE_WRITECOMBINE.0 | PAGE_NOCACHE.0) != 0 {
        State::WriteCombined
    } else if r.protect & PAGE_GUARD.0 != 0 || r.protect & 0xff == PAGE_NOACCESS.0 || r.protect == 0 {
        State::Guard
    } else {
        State::Stored
    };
    Region { at: r.at, size: r.size, protect: r.protect & 0xff, kind: r.kind, state, file: 0 }
}

/// Cuts pages that could not be read out of their regions.
fn mark_unreadable(regions: &mut Vec<Region>, pages: &[u64]) {
    for &p in pages {
        let i = regions.partition_point(|r| r.end() <= p);
        let r = regions[i];
        let bad = Region { at: p, size: 4096, state: State::Unreadable, file: 0, ..r };
        let before = Region { size: p - r.at, ..r };
        let after = Region { at: p + 4096, size: r.end() - p - 4096, file: r.file + (p + 4096 - r.at), ..r };
        regions.splice(i..=i, [before, bad, after].into_iter().filter(|r| r.size > 0));
    }
}

fn is_zero(block: &[u8]) -> bool {
    // SAFETY: any bytes are valid as u64.
    let (a, b, c) = unsafe { block.align_to::<u64>() };
    b.iter().all(|v| *v == 0) && a.iter().chain(c).all(|v| *v == 0)
}

/// Page-aligned memory, as unbuffered writing needs it.
struct Buffer {
    at: *mut u8,
    len: usize,
}
// SAFETY: plain memory with one owner.
unsafe impl Send for Buffer {}
impl Buffer {
    fn new(len: usize) -> Buffer {
        let layout = std::alloc::Layout::from_size_align(len, 4096).unwrap();
        // SAFETY: the size is not zero.
        let at = unsafe { std::alloc::alloc_zeroed(layout) };
        assert!(!at.is_null());
        Buffer { at, len }
    }
    fn bytes(&self) -> &[u8] {
        // SAFETY: our own memory.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.at, self.len) }
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with the same layout.
        unsafe { std::alloc::dealloc(self.at, std::alloc::Layout::from_size_align(self.len, 4096).unwrap()) }
    }
}

/// A new sparse file, written past the file cache so that the cache does not push the game's memory out.
/// `passing`: it is read back once and deletes itself when it is closed, by us or by the end of this program.
fn sparse_file(path: &Path, passing: bool) -> Res<Handle> {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::*;
    // SAFETY: plain calls on our own new file.
    unsafe {
        let h = Handle(
            CreateFileW(
                &windows::core::HSTRING::from(path),
                if passing { GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0 } else { GENERIC_WRITE.0 },
                FILE_SHARE_NONE,
                None,
                CREATE_NEW,
                if passing { FILE_FLAG_NO_BUFFERING | FILE_FLAG_DELETE_ON_CLOSE } else { FILE_FLAG_NO_BUFFERING },
                None,
            )
            .doing("creating memory.bin")?,
        );
        windows::Win32::System::IO::DeviceIoControl(h.0, windows::Win32::System::Ioctl::FSCTL_SET_SPARSE, None, 0, None, 0, None, None)
            .doing("making memory.bin sparse")?;
        Ok(h)
    }
}

fn set_size(file: &Handle, size: u64) -> Res<()> {
    use windows::Win32::Storage::FileSystem::*;
    let info = FILE_END_OF_FILE_INFO { EndOfFile: size as i64 };
    // SAFETY: our own file and structure.
    unsafe { SetFileInformationByHandle(file.0, FileEndOfFileInfo, (&raw const info).cast(), size_of_val(&info) as u32) }
        .doing("sizing memory.bin")
}

/// Copies the finished memory file to its last place, holes left out.
fn move_file(from: &Handle, to: &Path, size: u64) -> Res<()> {
    let out = sparse_file(to, false)?;
    set_size(&out, size)?;
    let mut b = Buffer::new(4 << 20);
    let mut at = 0;
    while at < size {
        // Sizes are whole 64 KB blocks.
        let n = (size - at).min(4 << 20) as usize;
        read_at(from, at, &mut b.bytes_mut()[..n])?;
        write_used(&out, at, &b.bytes()[..n])?;
        at += n as u64;
    }
    Ok(())
}

/// Writes the runs of 64 KB blocks that hold anything; the rest stays a hole in the file. Returns the bytes written.
fn write_used(file: &Handle, at: u64, data: &[u8]) -> Res<u64> {
    let used: Vec<bool> = data.chunks(SLOT as usize).map(|c| !is_zero(c)).collect();
    let (mut i, mut written) = (0, 0);
    while i < used.len() {
        let n = used[i..].iter().take_while(|u| **u).count();
        if n > 0 {
            let from = i * SLOT as usize;
            let to = (from + n * SLOT as usize).min(data.len());
            write_at(file, at + from as u64, &data[from..to])?;
            written += (to - from) as u64;
        }
        i += n.max(1);
    }
    Ok(written)
}

fn read_at(file: &Handle, at: u64, out: &mut [u8]) -> Res<()> {
    use windows::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
    let mut o = OVERLAPPED {
        Anonymous: OVERLAPPED_0 { Anonymous: OVERLAPPED_0_0 { Offset: at as u32, OffsetHigh: (at >> 32) as u32 } },
        ..Default::default()
    };
    let (mut n, len) = (0, out.len());
    // SAFETY: a synchronous read into our own slice.
    unsafe { windows::Win32::Storage::FileSystem::ReadFile(file.0, Some(out), Some(&mut n), Some(&mut o)) }.doing("reading the copy back")?;
    if n as usize == len { Ok(()) } else { Err("the copy could not be read back whole".into()) }
}

fn write_at(file: &Handle, at: u64, data: &[u8]) -> Res<()> {
    use windows::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
    let mut o = OVERLAPPED {
        Anonymous: OVERLAPPED_0 { Anonymous: OVERLAPPED_0_0 { Offset: at as u32, OffsetHigh: (at >> 32) as u32 } },
        ..Default::default()
    };
    let mut n = 0;
    // SAFETY: a synchronous write from our own slice.
    unsafe { windows::Win32::Storage::FileSystem::WriteFile(file.0, Some(data), Some(&mut n), Some(&mut o)) }
        .doing("writing memory.bin")?;
    if n as usize == data.len() { Ok(()) } else { Err("the disk took only part of a write".into()) }
}

/// The classic way, only to compare: a full minidump holds the process still until the file is written.
pub fn minidump(target: &Target, pid: u32, path: &Path) -> Res<f64> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::Diagnostics::Debug::*;
    let mut file = std::fs::File::create_new(path).doing("creating the dump")?;
    let start = Instant::now();
    let kind = MiniDumpWithFullMemory | MiniDumpWithFullMemoryInfo | MiniDumpWithThreadInfo | MiniDumpWithHandleData;
    // SAFETY: valid handles; no callbacks.
    unsafe { MiniDumpWriteDump(target.process.0, pid, HANDLE(file.as_raw_handle()), kind, None, None, None) }.doing("MiniDumpWriteDump")?;
    let t = start.elapsed().as_secs_f64();
    file.flush().doing("flushing the dump")?;
    Ok(t)
}

/// Process ids by exe name.
pub fn find(name: &str) -> Vec<u32> {
    let mut ids = vec![0u32; 4096];
    let mut n = 0;
    // SAFETY: the buffers are ours.
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::K32EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut n);
        ids.truncate(n as usize / 4);
        ids.retain(|id| {
            let Ok(p) = OpenProcess(windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, *id) else { return false };
            let p = Handle(p);
            let mut path = [0u16; 1024];
            let mut n = path.len() as u32;
            QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut n).is_ok()
                && String::from_utf16_lossy(&path[..n as usize]).rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(name))
        });
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two ways out of a held copy that fails: the process goes on, the caller hears it once, nothing is left on disk.
    #[test]
    fn a_direct_copy_that_fails_lets_the_process_go_and_leaves_nothing() {
        let mut child = std::process::Command::new("cmd").args(["/c", "ping -n 3 127.0.0.1 >nul"]).spawn().unwrap();
        let mut target = Target::open(child.id()).unwrap();
        let dir = std::env::temp_dir().join(format!("offline-kit-fail-{}", std::process::id()));
        let staging = dir.with_extension("staging");
        let mut heard = vec![];
        // No such module: it fails after the process was stopped and the staging file made.
        let real = std::mem::replace(&mut target.exe_name, "not-there.exe".into());
        assert!(target.copy_held(&dir, Some(&staging), Moment::default(), |t| heard.push(t)).is_err());
        assert_eq!(heard, [false]);
        assert!(!dir.exists() && !staging.exists());
        // And once right: the file has left the staging folder.
        target.exe_name = real;
        let saved = target.copy_held(&dir, Some(&staging), Moment::default(), |t| heard.push(t)).unwrap();
        assert_eq!(heard, [false, true]);
        assert!(!staging.exists() && saved.meta.pause_us > 0 && saved.written > 1 << 20);
        let read = Meta::parse(&std::fs::read_to_string(dir.join("snapshot.txt")).unwrap()).unwrap();
        assert_eq!(read, saved.meta);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn a_frozen_process_goes_on_when_the_snapshot_program_is_gone() {
        let mut child = std::process::Command::new("cmd").args(["/c", "ping -n 2 127.0.0.1 >nul"]).spawn().unwrap();
        let target = Target::open(child.id()).unwrap();
        assert!(target.change.is_some());
        assert!(target.set_frozen(true) >= 0);
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert!(child.try_wait().unwrap().is_none(), "it was not frozen");
        // As if we had been killed: the handles close, nobody resumes it.
        drop(target);
        for _ in 0..50 {
            if child.try_wait().unwrap().is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = child.kill();
        panic!("it stayed frozen");
    }

    #[test]
    fn unreadable_pages_are_cut_out_of_their_region() {
        let mut r = vec![Region { at: 0x10000, size: 0x4000, protect: 4, kind: PRIVATE, state: State::Stored, file: 0x20000 }];
        mark_unreadable(&mut r, &[0x10000, 0x12000]);
        let got: Vec<_> = r.iter().map(|r| (r.at, r.size, r.state, r.file)).collect();
        assert_eq!(
            got,
            [
                (0x10000, 0x1000, State::Unreadable, 0),
                (0x11000, 0x1000, State::Stored, 0x21000),
                (0x12000, 0x1000, State::Unreadable, 0),
                (0x13000, 0x1000, State::Stored, 0x23000)
            ]
        );
    }
}
