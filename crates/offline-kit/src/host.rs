//! The replay host: maps a snapshot into a fresh process at the original addresses and calls functions in it.
//!
//! The child ([`crate::agent`]) is created suspended, so its address space is still empty when the snapshot's ranges
//! are mapped. This side is its debugger. Every snapshot page starts closed; the first touch faults, is noted and
//! opened (copy on write), which gives the exact pages a call reads and writes. Later runs fault no more and run at
//! full speed, after the written pages were copied back.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED, HANDLE, NTSTATUS};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::*;

use crate::agent::{self, CTL, Control, Copy3};
use crate::calls::{Call, RAX, RSP, Regs};
use crate::meta::{Region, SLOT, State, spans};
use crate::snap::Snap;
use crate::win::{self, Doing, Handle, Res};
use crate::{PAGE, pe};

/// The replay's own stack, at a fixed address no game process uses, so that recorded pointers into it stay valid.
pub const STAGE: u64 = 0x5A00_0000_0000;
pub const STAGE_SIZE: u64 = 4 << 20;
/// rsp at a function's entry when the call does not say: 8 below a multiple of 16, with room above for arguments.
pub const STAGE_RSP: u64 = STAGE + STAGE_SIZE - 0x1_0000 - 8;
/// Stack below rsp that is cleared before a compared run.
const STAGE_CLEAR: u64 = 256 << 10;
/// Memory for Windows heap calls made during a replay, also at a fixed address.
pub const HEAP: u64 = 0x5A10_0000_0000;
const HEAP_SIZE: u64 = 64 << 20;
/// Most pages one call may write.
const MAX_WRITTEN: usize = 256 << 10;

const READ: u8 = 1;
const WRITE: u8 = 2;
const EXEC: u8 = 4;

type PageBytes = Box<[u8; PAGE as usize]>;

/// How much of the snapshot is usable at its original address.
#[derive(Clone, Debug, Default)]
pub struct Coverage {
    /// Committed bytes of the game process, and those mapped with their content.
    pub committed: u64,
    pub mapped: u64,
    /// Windows' own DLLs that sit at the same address in this process and are used as they are here.
    pub system: u64,
    /// Content that is in the file but whose address was taken.
    pub taken: u64,
    /// Not in the file, by state.
    pub missing: Vec<(State, u64)>,
    pub spans: usize,
    /// Graphics memory that is there as empty pages.
    pub blank: u64,
}

/// What one run did.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub out: Regs,
    /// Pages read (or executed) and written, in address order; the content after the run for the written ones.
    pub touched: Vec<u64>,
    pub written: BTreeMap<u64, PageBytes>,
    /// Pages in `written` only because the recorded call brought other content for them.
    pub brought: usize,
    /// Pages of graphics memory the call read, whose content is not known.
    pub guessed: usize,
    /// Bytes of the snapshot that have another value than before.
    pub changed: u64,
    /// The caller's part of the stack, from the first stack argument up, and its address.
    pub stack: Vec<u8>,
    pub stack_at: u64,
    pub ticks: u64,
    /// Calls to system functions that were emulated.
    pub emulated: u64,
    /// The system function that opened the system DLLs, if exceptions were passed on.
    pub opened_by: Option<String>,
}

enum Stop {
    Ready,
    Fault(String),
    Breakpoint,
}

struct Live {
    at: u64,
    size: u64,
    protect: PAGE_PROTECTION_FLAGS,
}

pub struct Host {
    pub snap: Snap,
    pub coverage: Coverage,
    process: Handle,
    threads: HashMap<u32, HANDLE>,
    main: u32,
    /// The debug event the child stands at.
    pending: Option<(u32, u32, NTSTATUS)>,
    /// Exports by address, per module, read when first needed.
    exports: HashMap<u64, HashMap<u64, String>>,
    /// Modules really loaded in the child, by base.
    live: HashMap<u64, crate::meta::Module>,
    /// Those of them that are ours: the host's exe and a replacement.
    own: HashSet<u64>,
    /// Executable ranges of the child's system DLLs while they are locked.
    locked: Vec<Live>,
    /// Pages with entry points of emulated functions: original content, for undoing.
    patched: HashMap<u64, Option<PageBytes>>,
    open_by: Option<String>,

    /// Rights given so far for the current call.
    rights: HashMap<u64, u8>,
    /// Written pages in the order of the restore list.
    written: Vec<u64>,
    /// Pages of graphics memory, whose content the snapshot lacks: they begin as zeros. True once the call read one.
    blank: HashMap<u64, bool>,
    /// The state every run starts from, where it differs from the snapshot.
    base: HashMap<u64, PageBytes>,
    call: Option<Call>,
    snapshot_teb: u64,

    backup: u64,
    backup_used: u64,
    list: u64,
    touched_at: u64,
    touched_room: usize,
    stack_copy: u64,
    times: u64,
    times_room: usize,

    /// Pass faults on to the game's own exception handlers.
    pub seh: bool,
    /// Let the call signal other threads; nobody wakes up. For harvesting from code that shares work out.
    pub no_wake: bool,
    /// Other modules of the snapshot whose code may run (for example a mod that hooks the function).
    pub allow: Vec<String>,
    pub timeout: Duration,
    breakpoint: Option<(u64, u8)>,
}

fn check(status: windows::core::Result<()>, what: &str) -> Res<()> {
    status.doing(what)
}

impl Host {
    /// Maps a snapshot into a new child process. Tries again when the child's own few pages were in the way.
    pub fn start(dir: &std::path::Path) -> Res<Host> {
        let mut last = String::new();
        for _ in 0..8 {
            match Host::try_start(dir) {
                Ok(h) if h.coverage.taken == 0 => return Ok(h),
                Ok(h) => {
                    // Only what a new process can move is worth another try; the last one is taken as it is.
                    last = format!("{} bytes of the snapshot's addresses are taken", h.coverage.taken);
                    if h.coverage.taken < 64 << 20 {
                        return Ok(h);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    fn try_start(dir: &std::path::Path) -> Res<Host> {
        let snap = Snap::open(dir)?;
        let section = {
            use std::os::windows::fs::OpenOptionsExt;
            use std::os::windows::io::AsRawHandle;
            // GENERIC_READ | GENERIC_EXECUTE: enough for copy-on-write views, so the file itself can never change.
            let file =
                std::fs::OpenOptions::new().access_mode(0x8000_0000 | 0x2000_0000).open(dir.join("memory.bin")).doing("memory.bin")?;
            // SAFETY: a plain call; the handle is ours.
            Handle(
                unsafe { CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_EXECUTE_WRITECOPY, 0, 0, None) }
                    .doing("mapping memory.bin")?,
            )
        };
        let exe = std::env::current_exe().doing("own path")?;
        let mut line: Vec<u16> = "replay __agent\0".encode_utf16().collect();
        let info = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut child = PROCESS_INFORMATION::default();
        // SAFETY: plain calls with our own buffers.
        unsafe {
            CreateProcessW(
                &windows::core::HSTRING::from(exe.as_path()),
                Some(windows::core::PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                DEBUG_ONLY_THIS_PROCESS | CREATE_SUSPENDED,
                None,
                None,
                &info,
                &mut child,
            )
            .doing("starting the child process")?;
            let _ = DebugSetProcessKillOnExit(true);
        }
        let process = Handle(child.hProcess);
        let main = Handle(child.hThread);
        let mut h = Host {
            coverage: Coverage::default(),
            process,
            threads: HashMap::new(),
            main: child.dwThreadId,
            pending: None,
            own: HashSet::new(),
            exports: HashMap::new(),
            live: HashMap::new(),
            locked: vec![],
            patched: HashMap::new(),
            open_by: None,
            rights: HashMap::new(),
            written: vec![],
            blank: HashMap::new(),
            base: HashMap::new(),
            call: None,
            snapshot_teb: 0,
            backup: 0,
            backup_used: 0,
            list: 0,
            touched_at: 0,
            touched_room: 0,
            stack_copy: 0,
            times: 0,
            times_room: 0,
            seh: false,
            no_wake: false,
            allow: vec![],
            timeout: Duration::from_secs(10),
            breakpoint: None,
            snap,
        };
        h.map(&section)?;
        // The stage and the replay's own tables.
        let stage = h.reserve(Some(STAGE), STAGE_SIZE, true)?;
        debug_assert_eq!(stage, STAGE);
        // SAFETY: the main thread is ours; one core keeps the time stamps comparable.
        unsafe {
            ResumeThread(main.0);
            let me = win::modules(HANDLE(-1isize as *mut _));
            h.own.extend(me.iter().filter(|m| m.name.to_lowercase().ends_with(".exe")).map(|m| m.base));
            h.live = me.into_iter().map(|m| (m.base, m)).collect();
        }
        match h.go()? {
            Stop::Ready => {}
            _ => return Err("the child process did not start".into()),
        }
        h.backup = h.reserve(None, MAX_WRITTEN as u64 * PAGE, false)?;
        h.list = h.reserve(None, (MAX_WRITTEN as u64 + 1) * size_of::<Copy3>() as u64, false)?;
        h.stack_copy = h.reserve(None, STAGE_SIZE, true)?;
        h.reserve(Some(HEAP), HEAP_SIZE, true)?;
        let (exe_base, exe_size, qpc, freq) = (h.snap.meta.exe_base, h.snap.meta.exe_size, h.snap.meta.qpc, h.snap.meta.qpc_frequency);
        let list = h.list;
        h.control(|c| {
            (c.exe_base, c.exe_size) = (exe_base, exe_size);
            (c.qpc, c.qpc_frequency) = (qpc as u64, freq as u64);
            (c.heap, c.heap_end) = (HEAP, HEAP + HEAP_SIZE);
            c.restore = list;
        })?;
        Ok(h)
    }

    fn reserve(&self, at: Option<u64>, size: u64, commit: bool) -> Res<u64> {
        let kind = if commit { MEM_RESERVE | MEM_COMMIT } else { MEM_RESERVE };
        // SAFETY: an allocation in our own child.
        let p = unsafe { VirtualAllocEx(self.process.0, at.map(|a| a as *const _), size as usize, kind, PAGE_READWRITE) };
        if p.is_null() { Err(format!("memory in the child: {}", windows::core::Error::from_thread())) } else { Ok(p as u64) }
    }
    fn commit(&self, at: u64, size: u64) -> Res<()> {
        // SAFETY: inside a range reserved above.
        let p = unsafe { VirtualAllocEx(self.process.0, Some(at as *const _), size as usize, MEM_COMMIT, PAGE_READWRITE) };
        if p.is_null() { Err(format!("memory in the child: {}", windows::core::Error::from_thread())) } else { Ok(()) }
    }

    /// Maps everything that has content, closed, around what the child already has and will load at fixed places.
    fn map(&mut self, section: &Handle) -> Res<()> {
        // Windows loads its DLLs at the same place in every process until the next restart, and refuses to run
        // without the most basic ones there. The child is the same program as we are, so our list is its list.
        let ours = win::modules(HANDLE(-1isize as *mut _));
        let mut busy: Vec<(u64, u64, bool)> = ours
            .iter()
            .map(|m| {
                let same =
                    self.snap.meta.modules.iter().any(|s| s.base == m.base && s.size == m.size && s.name.eq_ignore_ascii_case(&m.name));
                (m.base, m.base + m.size.next_multiple_of(SLOT), same)
            })
            .collect();
        busy.extend(win::walk(self.process.0).iter().map(|r| (r.at, r.at + r.size, false)));
        busy.push((STAGE, STAGE + STAGE_SIZE, false));
        busy.push((HEAP, HEAP + HEAP_SIZE, false));
        let hit = |a: u64, b: u64| busy.iter().filter(move |x| x.0 < b && x.1 > a);

        let mut c = Coverage::default();
        for r in &self.snap.meta.regions {
            c.committed += r.size;
            if !r.state.has_bytes() {
                match c.missing.iter_mut().find(|m| m.0 == r.state) {
                    Some(m) => m.1 += r.size,
                    None => c.missing.push((r.state, r.size)),
                }
            } else {
                for at in (r.at / SLOT * SLOT..r.end()).step_by(SLOT as usize) {
                    let part = (at + SLOT).min(r.end()) - at.max(r.at);
                    let mut hits = hit(at, at + SLOT).peekable();
                    if hits.peek().is_none() {
                        c.mapped += part;
                    } else if hits.any(|x| x.2) {
                        c.system += part;
                    } else {
                        c.taken += part;
                    }
                }
            }
        }
        for s in spans(&self.snap.meta.regions) {
            // Free runs of the span.
            let mut at = s.at;
            while at < s.at + s.size {
                if hit(at, at + SLOT).next().is_some() {
                    at += SLOT;
                    continue;
                }
                let end = busy.iter().map(|x| x.0 / SLOT * SLOT).filter(|x| *x > at).min().unwrap_or(u64::MAX).min(s.at + s.size);
                // SAFETY: a view of our section in our child, at an address that is free there.
                let v = unsafe {
                    MapViewOfFile3(
                        section.0,
                        Some(self.process.0),
                        Some(at as *const _),
                        s.file + (at - s.at),
                        (end - at) as usize,
                        VIRTUAL_ALLOCATION_TYPE(0),
                        // A view keeps the rights it was made with. Copy on write counts as promised memory for its whole
                        // size, so only code gets that from the start.
                        if s.code { PAGE_EXECUTE_WRITECOPY.0 } else { PAGE_READONLY.0 },
                        None,
                    )
                };
                if v.Value.is_null() {
                    let e = windows::core::Error::from_thread();
                    return Err(format!("mapping {:#x}..{end:#x}: {e}", at));
                }
                self.protect(at, end - at, PAGE_NOACCESS)?;
                c.spans += 1;
                at = end;
            }
        }
        // Graphics memory is not in the file, but game code writes into it: its addresses are kept for empty pages.
        for r in self.snap.meta.regions.iter().filter(|r| r.state == State::WriteCombined) {
            let (from, to) = (r.at.next_multiple_of(SLOT), (r.end() / SLOT * SLOT).max(r.at.next_multiple_of(SLOT)));
            if to > from && hit(from, to).next().is_none() && self.reserve(Some(from), to - from, false).is_ok() {
                c.blank += to - from;
            }
        }
        self.coverage = c;
        Ok(())
    }

    /// Changes the child's control block.
    fn control(&self, f: impl FnOnce(&mut Control)) -> Res<()> {
        let mut c: Box<Control> = self.control_block()?;
        f(&mut c);
        // SAFETY: a plain structure seen as bytes.
        let bytes = unsafe { std::slice::from_raw_parts((&raw const *c).cast::<u8>(), size_of::<Control>()) };
        if win::write(self.process.0, &raw const CTL as u64, bytes) { Ok(()) } else { Err("the child's control block".into()) }
    }
    fn control_block(&self) -> Res<Box<Control>> {
        // SAFETY: every bit pattern is a valid Control.
        let mut c: Box<Control> = unsafe { Box::new_zeroed().assume_init() };
        // SAFETY: as above.
        let bytes = unsafe { std::slice::from_raw_parts_mut((&raw mut *c).cast::<u8>(), size_of::<Control>()) };
        if win::read(self.process.0, &raw const CTL as u64, bytes) { Ok(c) } else { Err("the child's control block".into()) }
    }

    fn protect(&self, at: u64, size: u64, p: PAGE_PROTECTION_FLAGS) -> Res<PAGE_PROTECTION_FLAGS> {
        let mut old = PAGE_PROTECTION_FLAGS::default();
        // SAFETY: pages of our own child.
        check(unsafe { VirtualProtectEx(self.process.0, at as *const _, size as usize, p, &mut old) }, "page protection")
            .map_err(|e| format!("{e} at {at:#x}"))?;
        Ok(old)
    }

    fn context(&self) -> Res<Box<Context>> {
        let mut c = Box::new(Context(CONTEXT { ContextFlags: CONTEXT_ALL_AMD64, ..Default::default() }));
        // SAFETY: the child's thread stands at a debug event; the buffer is aligned.
        check(unsafe { GetThreadContext(self.threads[&self.main], &mut c.0) }, "registers")?;
        Ok(c)
    }
    fn set_context(&self, c: &Context) -> Res<()> {
        // SAFETY: as above.
        check(unsafe { SetThreadContext(self.threads[&self.main], &c.0) }, "registers")
    }

    // ---- pages ----

    fn region(&self, page: u64) -> Option<&Region> {
        self.snap.meta.region(page)
    }

    /// A page as every run finds it.
    fn page_before(&self, page: u64) -> PageBytes {
        if let Some(b) = self.base.get(&page) {
            return b.clone();
        }
        let mut b = Box::new([0; PAGE as usize]);
        self.snap.read(page, &mut b[..]);
        b
    }

    /// Gives the running call one more right on a page. Err: the reason why it may not have it.
    fn open_page(&mut self, page: u64, right: u8) -> Result<(), String> {
        let Some(r) = self.region(page).copied() else {
            return Err("this address was free or only reserved in the game".into());
        };
        if r.state == State::WriteCombined {
            return self.open_blank(page, right);
        }
        if !r.state.has_bytes() {
            return Err(format!("this memory is not in the snapshot ({})", r.state.text()));
        }
        if self.live_module(page).is_some() {
            return Err("this is inside a Windows DLL".into());
        }
        let p = r.protect;
        let allowed = READ | if p & 0xCC != 0 { WRITE } else { 0 } | if p & 0xF0 != 0 { EXEC } else { 0 };
        if allowed & right == 0 {
            return Err(format!("the game itself had no such right there (protection {p:#x})"));
        }
        let had = self.rights.get(&page).copied().unwrap_or(0);
        let now = had | right | READ;
        let flags = match (now & WRITE != 0, now & EXEC != 0) {
            (false, false) => PAGE_READONLY,
            (true, false) => PAGE_WRITECOPY,
            (false, true) => PAGE_EXECUTE_READ,
            (true, true) => PAGE_EXECUTE_WRITECOPY,
        };
        if right == WRITE {
            self.track(page)?;
        }
        self.protect(page, PAGE, flags)?;
        self.rights.insert(page, now);
        Ok(())
    }

    /// An empty page in place of graphics memory. A page the call reads first is remembered: its result is a guess.
    fn open_blank(&mut self, page: u64, right: u8) -> Result<(), String> {
        const GONE: &str = "graphics memory that is not in the snapshot";
        if right == EXEC {
            return Err(GONE.into());
        }
        self.commit(page, PAGE).map_err(|_| GONE)?;
        let had = self.rights.get(&page).copied().unwrap_or(0);
        *self.blank.entry(page).or_default() |= right == READ;
        if right == WRITE {
            self.track(page)?;
        }
        let write = (had | right) & WRITE != 0;
        self.protect(page, PAGE, if write { PAGE_READWRITE } else { PAGE_READONLY })?;
        self.rights.insert(page, had | right | READ);
        Ok(())
    }

    /// Puts a page on the list of blocks that are copied back before every run.
    fn track(&mut self, page: u64) -> Res<()> {
        if self.written.len() == MAX_WRITTEN {
            return Err("the call writes too many pages".into());
        }
        let before = self.page_before(page);
        let i = self.written.len() as u64;
        if self.backup_used <= i {
            // 1 MB at a time.
            self.commit(self.backup + i * PAGE, 256 * PAGE)?;
            self.backup_used = i + 256;
        }
        let from = self.backup + i * PAGE;
        win::write(self.process.0, from, &before[..]);
        self.add_copy(i + 1, Copy3 { to: page, from, len: PAGE })?;
        self.written.push(page);
        Ok(())
    }

    /// Entry 0 of the list is the stack.
    fn add_copy(&self, i: u64, c: Copy3) -> Res<()> {
        let at = self.list + i * size_of::<Copy3>() as u64;
        self.commit(at, size_of::<Copy3>() as u64)?;
        let bytes: Vec<u8> = [c.to, c.from, c.len].iter().flat_map(|v| v.to_le_bytes()).collect();
        if win::write(self.process.0, at, &bytes) { Ok(()) } else { Err("the restore list".into()) }
    }

    /// Closes everything the last call opened and undoes what it wrote.
    fn close_pages(&mut self) -> Res<()> {
        for page in std::mem::take(&mut self.blank).into_keys() {
            // SAFETY: a page of a range reserved in `map`; decommitted, it closes and forgets its content.
            unsafe { VirtualFreeEx(self.process.0, page as *mut _, PAGE as usize, MEM_DECOMMIT) }.doing("closing graphics memory")?;
            self.rights.remove(&page);
            self.written.retain(|p| *p != page);
        }
        for page in std::mem::take(&mut self.written) {
            let mut b = [0; PAGE as usize];
            self.snap.read(page, &mut b);
            self.protect(page, PAGE, PAGE_WRITECOPY)?;
            win::write(self.process.0, page, &b);
        }
        for page in std::mem::take(&mut self.rights).into_keys() {
            if !self.patched.contains_key(&page) {
                self.protect(page, PAGE, PAGE_NOACCESS)?;
            }
        }
        self.base.clear();
        Ok(())
    }

    // ---- system DLLs ----

    fn live_module(&self, at: u64) -> Option<&crate::meta::Module> {
        self.live.values().find(|m| at >= m.base && at < m.base + m.size)
    }

    /// What stands at an address outside the game's exe: `kernel32.dll!Sleep`.
    fn describe(&mut self, at: u64) -> String {
        let base = match self.live_module(at).or_else(|| self.snap.meta.module_at(at)) {
            Some(m) if m.base != self.snap.meta.exe_base => m.base,
            _ => return self.snap.meta.name(at),
        };
        let name = self.live.get(&base).or_else(|| self.snap.meta.module_at(at)).map(|m| m.name.clone()).unwrap_or_default();
        match self.exports_of(base).get(&at) {
            Some(e) => format!("{name}!{e}"),
            None => format!("{name}+{:#x}", at - base),
        }
    }

    fn exports_of(&mut self, base: u64) -> &HashMap<u64, String> {
        if !self.exports.contains_key(&base) {
            let live = self.live.contains_key(&base);
            let list = {
                let (snap, child) = (&self.snap, self.process.0);
                let read = |at: u64, out: &mut [u8]| if live { win::read(child, at, out) } else { snap.read(at, out) };
                pe::exports(&read, base)
            };
            self.exports.insert(base, list.into_iter().filter(|e| !e.forwarded).map(|e| (e.at, e.name)).collect());
        }
        &self.exports[&base]
    }

    /// Locks every system DLL and puts the emulated functions in place. From here on the agent may not load anything.
    fn lock_system(&mut self) -> Res<()> {
        self.open_by = None;
        if self.locked.is_empty() {
            for (id, t) in &self.threads {
                if *id != self.main {
                    // SAFETY: loader threads of our own child; nobody misses them.
                    unsafe { SuspendThread(*t) };
                }
            }
            for r in win::walk(self.process.0) {
                let exec = r.committed && r.protect & 0xF0 != 0 && r.kind == MEM_IMAGE.0;
                if exec && self.live.values().any(|m| r.at >= m.base && r.at < m.base + m.size && !self.own.contains(&m.base)) {
                    self.locked.push(Live { at: r.at, size: r.size, protect: PAGE_PROTECTION_FLAGS(r.protect) });
                }
            }
        }
        for l in &self.locked {
            self.protect(l.at, l.size, PAGE_READONLY)?;
        }

        // Entry points of the emulated functions, wherever the game can have their address from.
        let mut jumps: BTreeMap<u64, u64> = BTreeMap::new();
        const HOMES: [&str; 6] =
            ["kernel32.dll", "kernelbase.dll", "ntdll.dll", "winmm.dll", "api-ms-win-core-synch-l1-1-0.dll", "winmmbase.dll"];
        let mut bases: HashSet<u64> =
            self.live.values().filter(|m| HOMES.contains(&m.name.to_lowercase().as_str())).map(|m| m.base).collect();
        bases.extend(self.snap.meta.modules.iter().filter(|m| HOMES.contains(&m.name.to_lowercase().as_str())).map(|m| m.base));
        for base in bases {
            let names = agent::emulated(self.no_wake);
            let found: Vec<(u64, u64)> =
                self.exports_of(base).iter().filter_map(|(at, n)| names.iter().find(|e| e.0 == n).map(|e| (*at, e.1))).collect();
            jumps.extend(found);
        }
        let mut pages: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
        let mut free = 0;
        for (at, to) in jumps {
            // Two entries closer than a jump's 14 bytes, or one across a page end: the later one just stays loud.
            if at >= free && at % PAGE <= PAGE - 14 {
                pages.entry(at / PAGE * PAGE).or_default().push((at, to));
                free = at + 14;
            }
        }
        for (page, jumps) in pages {
            let live = self.live_module(page).is_some();
            if !live && !self.region(page).is_some_and(|r| r.state.has_bytes()) {
                continue;
            }
            let mut old = Box::new([0; PAGE as usize]);
            let keep = (live && win::read(self.process.0, page, &mut old[..])).then_some(old);
            let mut new = [0xCCu8; PAGE as usize];
            for (at, to) in jumps {
                let i = (at % PAGE) as usize;
                new[i..i + 6].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
                new[i + 6..i + 14].copy_from_slice(&to.to_le_bytes());
            }
            self.protect(page, PAGE, PAGE_EXECUTE_WRITECOPY)?;
            win::write(self.process.0, page, &new);
            self.protect(page, PAGE, PAGE_EXECUTE_READ)?;
            self.patched.entry(page).or_insert(keep);
        }
        Ok(())
    }

    /// Gives the system DLLs back, for Windows' own exception handling.
    fn open_system(&mut self, by: String) -> Res<()> {
        if self.open_by.is_some() {
            return Ok(());
        }
        for l in &self.locked {
            self.protect(l.at, l.size, PAGE_EXECUTE_WRITECOPY)?;
        }
        for (page, old) in &self.patched {
            if let Some(old) = old {
                win::write(self.process.0, *page, &old[..]);
            }
        }
        for l in &self.locked {
            self.protect(l.at, l.size, l.protect)?;
        }
        self.open_by = Some(by);
        Ok(())
    }

    // ---- the debugger ----

    /// Lets the child run until it is ready for the next command, or something ends the call. The child then stands
    /// still until the next `go`.
    fn go(&mut self) -> Res<Stop> {
        // Why the call was given up; reported once the agent is back at its breakpoint.
        let mut fault: Option<String> = None;
        let mut last_progress = Instant::now();
        loop {
            if let Some((process, thread, answer)) = self.pending.take() {
                // SAFETY: the event we were given last.
                check(unsafe { ContinueDebugEvent(process, thread, answer) }, "continuing the child")?;
            }
            let mut e = DEBUG_EVENT::default();
            // SAFETY: we are the debugger of this child and no other.
            if unsafe { WaitForDebugEvent(&mut e, 200) }.is_err() {
                if last_progress.elapsed() > self.timeout {
                    if let Some(why) = fault {
                        return Err(format!("{why}; and the child could not be brought back"));
                    }
                    fault = Some(self.interrupt()?);
                    last_progress = Instant::now();
                }
                continue;
            }
            last_progress = Instant::now();
            let mut answer = DBG_CONTINUE;
            let mut stop = None;
            // SAFETY: the union member belongs to the event code.
            unsafe {
                match e.dwDebugEventCode {
                    CREATE_PROCESS_DEBUG_EVENT => {
                        let i = e.u.CreateProcessInfo;
                        drop(Handle(i.hFile));
                        self.threads.insert(e.dwThreadId, i.hThread);
                        // One core, so that the time stamps of all runs compare; high priority against other programs.
                        SetThreadAffinityMask(i.hThread, 1 << 6);
                        let _ = SetThreadPriority(i.hThread, THREAD_PRIORITY_HIGHEST);
                    }
                    CREATE_THREAD_DEBUG_EVENT => {
                        self.threads.insert(e.dwThreadId, e.u.CreateThread.hThread);
                    }
                    EXIT_THREAD_DEBUG_EVENT => {
                        self.threads.remove(&e.dwThreadId);
                    }
                    LOAD_DLL_DEBUG_EVENT => drop(Handle(e.u.LoadDll.hFile)),
                    EXIT_PROCESS_DEBUG_EVENT => return Err(format!("the child process ended (code {:#x})", e.u.ExitProcess.dwExitCode)),
                    EXCEPTION_DEBUG_EVENT => (answer, stop) = self.exception(&e.u.Exception, e.dwThreadId)?,
                    _ => {}
                }
            }
            self.pending = Some((e.dwProcessId, e.dwThreadId, answer));
            match stop {
                Some(Stop::Fault(why)) => {
                    if let Some(first) = fault {
                        return Err(format!("{first}; then {why}"));
                    }
                    self.give_up()?;
                    fault = Some(why);
                }
                Some(Stop::Ready) if fault.is_some() => return Ok(Stop::Fault(fault.unwrap())),
                Some(s) => return Ok(s),
                None => {}
            }
        }
    }

    /// Sends the thread out of the call, to the agent's return label, and ends the batch.
    fn give_up(&self) -> Res<()> {
        let mut c = self.context()?;
        c.0.Rip = agent::returned();
        c.0.EFlags &= !0x100;
        self.set_context(&c)?;
        self.control(|c| c.runs = 0)
    }

    /// The call takes too long: gives it up and says where it was.
    fn interrupt(&mut self) -> Res<String> {
        let t = self.threads[&self.main];
        // SAFETY: our own child's thread.
        unsafe { SuspendThread(t) };
        let at = self.context()?.0.Rip;
        let why = format!(
            "still running after {:.0} s, at {}: it probably waits for another thread",
            self.timeout.as_secs_f64(),
            self.describe(at)
        );
        self.give_up()?;
        // SAFETY: as above.
        unsafe { ResumeThread(t) };
        Ok(why)
    }

    fn exception(&mut self, info: &EXCEPTION_DEBUG_INFO, thread: u32) -> Res<(NTSTATUS, Option<Stop>)> {
        let r = &info.ExceptionRecord;
        let at = r.ExceptionAddress as u64;
        let handled = |s| Ok((DBG_CONTINUE, s));
        let calling = self.call.is_some();
        const AV: i32 = 0xC000_0005u32 as i32;
        const BREAKPOINT: i32 = 0x8000_0003u32 as i32;
        const SINGLE_STEP: i32 = 0x8000_0004u32 as i32;
        if thread != self.main {
            return Ok((DBG_EXCEPTION_NOT_HANDLED, None));
        }
        match r.ExceptionCode.0 {
            BREAKPOINT => {
                let c = self.context()?;
                if c.0.Rax == agent::READY {
                    return handled(Some(Stop::Ready));
                }
                if c.0.Rax == agent::GAVE_UP && (at < self.snap.meta.exe_base || at >= self.snap.meta.exe_base + self.snap.meta.exe_size) {
                    let object = self.describe(c.0.Rdx);
                    return handled(Some(Stop::Fault(format!("the game code {} ({object})", agent::REASONS[c.0.Rcx as usize % 6]))));
                }
                if self.breakpoint.is_some_and(|b| b.0 == at) {
                    return handled(Some(Stop::Breakpoint));
                }
                if calling && self.patched.contains_key(&(at / PAGE * PAGE)) {
                    return self.system_call(at);
                }
                // The loader's own breakpoint at process start.
                if !calling {
                    return handled(None);
                }
            }
            SINGLE_STEP if self.breakpoint.is_some() => {
                // Over the replaced instruction: put the breakpoint back.
                let (b, _) = self.breakpoint.unwrap();
                self.poke(b, 0xCC)?;
                return handled(None);
            }
            AV => {
                let (kind, to) = (r.ExceptionInformation[0], r.ExceptionInformation[1] as u64);
                let right = match kind {
                    1 => WRITE,
                    8 => EXEC,
                    _ if to == at => EXEC,
                    _ => READ,
                };
                if right == EXEC && !self.may_run(to) {
                    return self.system_call(to);
                }
                match self.open_page(to / PAGE * PAGE, right) {
                    Ok(()) => return handled(None),
                    Err(why) => {
                        if !self.seh || info.dwFirstChance == 0 {
                            let verb = match right {
                                WRITE => "writes",
                                EXEC => "runs",
                                _ => "reads",
                            };
                            let (from, to) = (self.describe(at), self.describe(to));
                            return handled(Some(Stop::Fault(format!("code at {from} {verb} {to}: {why}"))));
                        }
                    }
                }
            }
            _ => {}
        }
        // A fault of the game code itself.
        if self.seh && info.dwFirstChance != 0 {
            let by = format!("exception {:#x} at {}", r.ExceptionCode.0, self.describe(at));
            self.open_system(by)?;
            return Ok((DBG_EXCEPTION_NOT_HANDLED, None));
        }
        if !calling {
            return Ok((DBG_EXCEPTION_NOT_HANDLED, None));
        }
        let why = format!("exception {:#x} at {}", r.ExceptionCode.0, self.describe(at));
        handled(Some(Stop::Fault(why)))
    }

    /// Whether snapshot code at an address may run: the exe, code outside any module (hook trampolines), allowed mods.
    fn may_run(&self, at: u64) -> bool {
        if self.live_module(at).is_some() {
            return false;
        }
        match self.snap.meta.module_at(at) {
            Some(m) => m.base == self.snap.meta.exe_base || self.allow.iter().any(|a| a.eq_ignore_ascii_case(&m.name)),
            None => true,
        }
    }

    /// The call reached code of a DLL.
    fn system_call(&mut self, at: u64) -> Res<(NTSTATUS, Option<Stop>)> {
        let name = self.describe(at);
        let short = name.rsplit('!').next().unwrap_or("");
        if self.seh && agent::EXCEPTION_FUNCTIONS.contains(&short) {
            let real = self
                .live
                .keys()
                .copied()
                .collect::<Vec<_>>()
                .into_iter()
                .find_map(|b| self.exports_of(b).iter().find(|e| e.1 == short).map(|e| *e.0));
            if let Some(real) = real {
                self.open_system(name)?;
                let mut c = self.context()?;
                c.0.Rip = real;
                self.set_context(&c)?;
                return Ok((DBG_CONTINUE, None));
            }
        }
        let mut c = self.context()?;
        let mut from = [0u8; 8];
        win::read(self.process.0, c.0.Rsp, &mut from);
        let from = self.describe(u64::from_le_bytes(from));
        c.0.EFlags &= !0x100;
        Ok((DBG_CONTINUE, Some(Stop::Fault(format!("calls {name} (return address {from}), which the replay does not have")))))
    }

    /// Writes one byte of code.
    fn poke(&mut self, at: u64, byte: u8) -> Res<u8> {
        let page = at / PAGE * PAGE;
        if self.rights.get(&page).copied().unwrap_or(0) & EXEC == 0 {
            self.open_page(page, EXEC)?;
        }
        let mut old = [0];
        win::read(self.process.0, at, &mut old);
        let was = self.protect(page, PAGE, PAGE_EXECUTE_WRITECOPY)?;
        let ok = win::write(self.process.0, at, &[byte]);
        // Back to what the page may do for the call: the poke does not count as a write of the game.
        self.protect(page, PAGE, if was == PAGE_EXECUTE_READWRITE { PAGE_EXECUTE_WRITECOPY } else { was })?;
        if ok { Ok(old[0]) } else { Err(format!("code at {at:#x} cannot be changed")) }
    }

    // ---- calls ----

    /// Sets up the state for a call: the snapshot plus the call's own memory, its stack and its thread.
    pub fn prepare(&mut self, call: &Call) -> Res<()> {
        let first = self.locked.is_empty();
        if first {
            self.unwind_table()?;
        }
        self.close_pages()?;
        if first {
            self.lock_system()?;
        }
        let meta = &self.snap.meta;
        let thread = [call.thread, meta.main_thread]
            .iter()
            .filter(|t| **t != 0)
            .find_map(|id| meta.threads.iter().find(|t| t.id == *id))
            .or(meta.threads.first())
            .ok_or("the snapshot has no threads")?
            .clone();
        self.snapshot_teb = thread.teb;
        let field = |o: u64| self.snap.u64(thread.teb + o).unwrap_or(0);
        let teb = agent::TebFields {
            stack_base: STAGE + STAGE_SIZE,
            stack_limit: STAGE,
            deallocation: STAGE,
            thread_id: field(0x48),
            tls: field(0x58),
            fls: field(0x17C8),
        };
        let mut regs = call.regs;
        if regs.mxcsr == 0 {
            regs.mxcsr = thread.mxcsr().unwrap_or(0x1F80);
        }
        // Without the sticky flags; exceptions stay masked as they were.
        regs.mxcsr &= !0x3F;
        let rsp = regs.int[RSP];
        let on_stage = (STAGE + STAGE_CLEAR..STAGE + STAGE_SIZE - 64).contains(&rsp);
        if !on_stage {
            regs.int[RSP] = STAGE_RSP;
        }
        let rsp_now = regs.int[RSP];

        // Recorded memory, page by page, on top of the snapshot.
        let mut memory: Vec<(u64, &[u8])> = call.memory.iter().map(|m| (m.0, &m.1[..])).collect();
        if !on_stage && rsp != 0 {
            // Pointers into the caller's stack find the recorded bytes at the old place as well.
            memory.push((rsp, &call.stack));
        }
        let mut stage_memory = vec![];
        let mut heap_floor = 0;
        for (at, bytes) in memory {
            if (STAGE..STAGE + STAGE_SIZE).contains(&at) {
                stage_memory.push((at, bytes));
                continue;
            }
            if at >= HEAP && at + bytes.len() as u64 <= HEAP + HEAP_SIZE {
                // Blocks from the replay's own heap that a harvested call uses. (Not copied back between runs.)
                win::write(self.process.0, at, bytes);
                heap_floor = heap_floor.max(at + bytes.len() as u64 - HEAP).next_multiple_of(16);
                continue;
            }
            let mut done = 0;
            while done < bytes.len() {
                let a = at + done as u64;
                let page = a / PAGE * PAGE;
                let n = (bytes.len() - done).min((page + PAGE - a) as usize);
                if self.region(page).is_some_and(|r| r.state.has_bytes()) && self.live_module(page).is_none() {
                    let mut b = self.page_before(page);
                    b[(a - page) as usize..][..n].copy_from_slice(&bytes[done..done + n]);
                    self.base.insert(page, b);
                }
                done += n;
            }
        }
        for page in self.base.keys().copied().collect::<Vec<_>>() {
            // Differs from the file, so it has to be copied in before every run, whether the call writes it or not.
            let Some(r) = self.region(page).copied() else { continue };
            self.track(page)?;
            self.protect(page, PAGE, PAGE_WRITECOPY)?;
            let right = if r.protect & 0xF0 != 0 { EXEC } else { 0 };
            if right != 0 {
                self.protect(page, PAGE, PAGE_EXECUTE_WRITECOPY)?;
            }
            self.rights.insert(page, READ | WRITE | right);
        }

        // The stage from below rsp up to its top.
        let mut stack = vec![0u8; (STAGE + STAGE_SIZE - (rsp_now - STAGE_CLEAR)) as usize];
        let zero = rsp_now - STAGE_CLEAR;
        let n = call.stack.len().min((STAGE + STAGE_SIZE - rsp_now) as usize);
        stack[STAGE_CLEAR as usize..][..n].copy_from_slice(&call.stack[..n]);
        for (at, bytes) in stage_memory {
            let Some(from) = at.checked_sub(zero) else { continue };
            let n = bytes.len().min(stack.len() - from as usize);
            stack[from as usize..][..n].copy_from_slice(&bytes[..n]);
        }
        win::write(self.process.0, zero, &stack);
        // Only the caller's part comes back before every run: what lies above rsp, at most 64 KB.
        let top = &stack[STAGE_CLEAR as usize..];
        let used = top.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1).max(48).next_multiple_of(16).min(0x1_0000);
        win::write(self.process.0, self.stack_copy, &top[..used]);
        self.add_copy(0, Copy3 { to: rsp_now, from: self.stack_copy, len: used as u64 })?;

        let teb_at = thread.teb;
        self.control(|c| {
            c.regs = regs;
            c.teb = teb;
            c.snapshot_teb = teb_at;
            c.heap_floor = heap_floor;
        })?;
        self.call = Some(Call { regs, ..call.clone() });
        Ok(())
    }

    /// Tells Windows where the exe's unwind table is, so that exceptions find their way through it.
    fn unwind_table(&mut self) -> Res<()> {
        let base = self.snap.meta.exe_base;
        let table = pe::unwind_table(&|at, out| self.snap.read(at, out), base);
        if let Some((at, size)) = table {
            self.control(|c| {
                (c.command, c.target) = (agent::UNWIND_TABLE, base);
                (c.answer, c.answer2) = (at, u64::from(size / 12));
            })?;
            match self.go()? {
                Stop::Ready => {}
                _ => return Err("registering the unwind table failed".into()),
            }
        }
        Ok(())
    }

    /// Loads a replacement DLL into the child. Must come before the first [`prepare`](Self::prepare).
    pub fn load(&mut self, dll: &std::path::Path, function: &str) -> Res<u64> {
        if !self.locked.is_empty() {
            return Err("load the replacement before the first call".into());
        }
        let path = std::path::absolute(dll).doing("the replacement's path")?;
        let path: Vec<u16> = path.to_string_lossy().encode_utf16().chain([0]).collect();
        self.control(|c| {
            c.command = agent::LOAD;
            c.path[..path.len()].copy_from_slice(&path);
            c.symbol = [0; 256];
            c.symbol[..function.len()].copy_from_slice(function.as_bytes());
        })?;
        match self.go()? {
            Stop::Ready => {}
            _ => return Err("the replacement DLL failed while loading".into()),
        }
        let c = self.control_block()?;
        self.live.extend(win::modules(self.process.0).into_iter().map(|m| (m.base, m)));
        self.own.insert(c.answer2);
        if c.answer != 0 {
            Ok(c.answer)
        } else if c.answer2 >> 63 != 0 {
            Err(format!("{} could not be loaded ({:#x})", dll.display(), c.answer2 as u32))
        } else {
            Err(format!("{} has no function {function}", dll.display()))
        }
    }

    fn run_batch(&mut self, target: u64, runs: u32, cold: bool, times: u64) -> Res<Result<(), String>> {
        self.set_batch(target, runs, cold, times)?;
        Ok(match self.go()? {
            Stop::Ready => Ok(()),
            Stop::Fault(why) => Err(why),
            Stop::Breakpoint => Err("an unexpected breakpoint".into()),
        })
    }

    fn set_batch(&mut self, target: u64, runs: u32, cold: bool, times: u64) -> Res<()> {
        let touched: Vec<u64> = self.rights.keys().copied().collect();
        if cold {
            if self.touched_room < touched.len() {
                self.touched_room = touched.len() + 4096;
                self.touched_at = self.reserve(None, self.touched_room as u64 * 8, true)?;
            }
            let bytes: Vec<u8> = touched.iter().flat_map(|p| p.to_le_bytes()).collect();
            win::write(self.process.0, self.touched_at, &bytes);
        }
        let (list, at) = (self.written.len() as u64 + 1, self.touched_at);
        self.control(|c| {
            c.command = agent::RUN;
            c.target = target;
            c.runs = runs;
            c.cold = cold.into();
            c.restore_len = list;
            c.touched = at;
            c.touched_len = if cold { touched.len() as u64 } else { 0 };
            c.times = times;
            c.emulated = 0;
        })
    }

    /// Runs the prepared call once and collects everything it did. Inner Err: why it could not be replayed.
    pub fn run_once(&mut self, target: Option<u64>) -> Res<Result<Outcome, String>> {
        let call = self.call.clone().ok_or("no call is prepared")?;
        if self.open_by.is_some() {
            self.lock_system()?;
        }
        // The same stack garbage for every compared run.
        let rsp = call.regs.int[RSP];
        win::write(self.process.0, rsp - STAGE_CLEAR, &vec![0; STAGE_CLEAR as usize]);
        if let Err(why) = self.run_batch(target.unwrap_or(call.function), 1, false, 0)? {
            return Ok(Err(why));
        }
        let c = self.control_block()?;
        let mut o = Outcome {
            out: c.out,
            touched: self.rights.keys().copied().collect(),
            written: BTreeMap::new(),
            changed: 0,
            brought: 0,
            guessed: self.blank.values().filter(|r| **r).count(),
            stack: vec![0; (STAGE + STAGE_SIZE - rsp).saturating_sub(40).min(0x1_0000 - 40) as usize],
            stack_at: rsp + 40,
            ticks: c.ticks,
            emulated: c.emulated,
            opened_by: self.open_by.clone(),
        };
        o.touched.sort_unstable();
        win::read(self.process.0, rsp + 40, &mut o.stack);
        for page in &self.written {
            let mut b: PageBytes = Box::new([0; PAGE as usize]);
            win::read(self.process.0, *page, &mut b[..]);
            let before = self.page_before(*page);
            let changed = b.iter().zip(before.iter()).filter(|(a, b)| a != b).count() as u64;
            o.changed += changed;
            o.brought += usize::from(changed == 0 && self.base.contains_key(page));
            o.written.insert(*page, b);
        }
        Ok(Ok(o))
    }

    /// Times the prepared call: ticks of each run, the empty call's cost already taken off.
    /// Run it once with [`run_once`](Self::run_once) before, so that every page is open.
    pub fn time(&mut self, target: Option<u64>, runs: u32, cold: bool) -> Res<Result<Vec<u64>, String>> {
        let call = self.call.clone().ok_or("no call is prepared")?;
        if self.times_room < runs as usize {
            self.times_room = runs as usize;
            self.times = self.reserve(None, u64::from(runs) * 8, true)?;
        }
        let read = |h: &Host| {
            let mut b = vec![0u8; runs as usize * 8];
            win::read(h.process.0, h.times, &mut b);
            b.as_chunks::<8>().0.iter().map(|w| u64::from_le_bytes(*w)).collect::<Vec<_>>()
        };
        if let Err(why) = self.run_batch(agent::nothing(), runs, false, self.times)? {
            return Ok(Err(why));
        }
        let empty = median(&read(self));
        // A few rounds first, so that the code and the page tables are warm.
        for n in [3.min(runs), runs] {
            if let Err(why) = self.run_batch(target.unwrap_or(call.function), n, cold, self.times)? {
                return Ok(Err(why));
            }
        }
        Ok(Ok(read(self).into_iter().map(|t| t.saturating_sub(empty)).collect()))
    }

    /// Runs the prepared call and stops at every entry into another function: returns those inner calls with the exact
    /// memory they saw. The outer call may fail later; the inner calls up to there are good.
    pub fn harvest(&mut self, inner: u64, max: usize) -> Res<(Vec<Call>, Result<(), String>)> {
        let outer = self.call.clone().ok_or("no call is prepared")?;
        if self.open_by.is_some() {
            self.lock_system()?;
        }
        let old = self.poke(inner, 0xCC)?;
        self.breakpoint = Some((inner, old));
        let mut found = vec![];
        self.set_batch(outer.function, 1, false, 0)?;
        let end = loop {
            match self.go()? {
                Stop::Ready => break Ok(()),
                Stop::Fault(why) => break Err(why),
                Stop::Breakpoint => {}
            }
            found.push(self.call_at_breakpoint(&outer, inner)?);
            if found.len() >= max {
                self.give_up()?;
                match self.go()? {
                    Stop::Ready => break Ok(()),
                    _ => return Err("the child could not be brought back".into()),
                }
            }
            // Over the original instruction; the single step then puts the breakpoint back.
            self.poke(inner, old)?;
            let mut c = self.context()?;
            c.0.Rip = inner;
            c.0.EFlags |= 0x100;
            self.set_context(&c)?;
        };
        self.poke(inner, old)?;
        self.breakpoint = None;
        Ok((found, end))
    }

    fn call_at_breakpoint(&mut self, outer: &Call, inner: u64) -> Res<Call> {
        let c = self.context()?;
        let c = &c.0;
        // SAFETY: the legacy SSE registers are always present in the context.
        let xmm = unsafe {
            let x = &c.Anonymous.Anonymous;
            [x.Xmm0, x.Xmm1, x.Xmm2, x.Xmm3, x.Xmm4, x.Xmm5].map(|m| u128::from(m.Low) | (m.High as u64 as u128) << 64)
        };
        let int = [c.Rax, c.Rcx, c.Rdx, c.Rbx, c.Rsp, c.Rbp, c.Rsi, c.Rdi, c.R8, c.R9, c.R10, c.R11, c.R12, c.R13, c.R14, c.R15];
        let mut call = Call {
            name: format!("{:#x} in {}", self.snap.meta.to_notes(inner), outer.name),
            function: inner,
            regs: Regs { int, xmm, mxcsr: c.MxCsr },
            stack: vec![0; (STAGE + STAGE_SIZE - c.Rsp).min(0x2_0000) as usize],
            thread: outer.thread,
            frame: outer.frame,
            ..Default::default()
        };
        win::read(self.process.0, c.Rsp, &mut call.stack);
        for page in &self.written {
            let (mut now, mut then) = ([0; PAGE as usize], [0; PAGE as usize]);
            win::read(self.process.0, *page, &mut now);
            self.snap.read(*page, &mut then);
            // Changed stretches; gaps under 32 bytes are taken along.
            let mut from: Option<usize> = None;
            let mut last = 0;
            for i in 0..=now.len() {
                let changed = i < now.len() && now[i] != then[i];
                if let Some(f) = from
                    && (i == now.len() || (changed && i - last > 32))
                {
                    call.memory.push((page + f as u64, now[f..=last].to_vec()));
                    from = None;
                }
                if changed {
                    from.get_or_insert(i);
                    last = i;
                }
            }
        }
        let used = self.control_block()?.heap_used;
        if used > 0 {
            let mut heap = vec![0; used as usize];
            win::read(self.process.0, HEAP, &mut heap);
            call.memory.push((HEAP, heap));
        }
        Ok(call)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: our own child; it holds nothing worth saving.
        unsafe {
            let _ = TerminateProcess(self.process.0, 0);
        }
    }
}

pub fn median(v: &[u64]) -> u64 {
    let mut v = v.to_vec();
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

#[repr(C, align(16))]
struct Context(CONTEXT);

/// Return value parts that count in a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returns {
    Nothing,
    /// rax: 1, 4 or 8 bytes.
    Integer(u32),
    /// xmm0: 4, 8 or 16 bytes.
    Float(u32),
}

impl Returns {
    pub fn parse(s: &str) -> Option<Returns> {
        Some(match s {
            "none" => Returns::Nothing,
            "bool" => Returns::Integer(1),
            "i32" => Returns::Integer(4),
            "i64" => Returns::Integer(8),
            "f32" => Returns::Float(4),
            "f64" => Returns::Float(8),
            "vec" => Returns::Float(16),
            _ => return None,
        })
    }
    pub fn of(self, r: &Regs) -> u128 {
        let (v, bytes) = match self {
            Returns::Nothing => return 0,
            Returns::Integer(n) => (u128::from(r.int[RAX]), n),
            Returns::Float(n) => (r.xmm[0], n),
        };
        if bytes == 16 { v } else { v & ((1 << (8 * bytes)) - 1) }
    }
}

/// One aligned 32-bit word that came out differently.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    pub at: u64,
    pub original: u32,
    pub replacement: u32,
}

impl Difference {
    /// Distance in representable floats; None when a value is not a usable float.
    pub fn steps(&self) -> Option<u32> {
        let order = |b: u32| {
            let f = f32::from_bits(b);
            (f == 0.0 || f.is_normal()).then_some(if b >> 31 != 0 { -((b & 0x7FFF_FFFF) as i64) } else { b as i64 })
        };
        Some((order(self.original)? - order(self.replacement)?).unsigned_abs().min(u32::MAX.into()) as u32)
    }
}

/// Words that differ between two runs from the same state, without those that differ between two runs of the original.
pub fn differences(
    original: &Outcome,
    again: &Outcome,
    replacement: &Outcome,
    before: impl Fn(u64) -> PageBytes,
) -> (Vec<Difference>, usize) {
    let mut out = vec![];
    let mut unstable = 0;
    let pages: std::collections::BTreeSet<u64> =
        original.written.keys().chain(again.written.keys()).chain(replacement.written.keys()).copied().collect();
    let mut words = |at: u64, a: &[u8], b: &[u8], c: &[u8]| {
        let w = |s: &[u8], i: usize| u32::from_le_bytes(s[i..i + 4].try_into().unwrap());
        for i in (0..a.len() / 4 * 4).step_by(4) {
            let (x, y, z) = (w(a, i), w(b, i), w(c, i));
            if x != y {
                unstable += 1;
            } else if x != z {
                out.push(Difference { at: at + i as u64, original: x, replacement: z });
            }
        }
    };
    for p in pages {
        let of = |o: &Outcome| o.written.get(&p).cloned().unwrap_or_else(|| before(p));
        words(p, &of(original)[..], &of(again)[..], &of(replacement)[..]);
    }
    words(original.stack_at, &original.stack, &again.stack, &replacement.stack);
    (out, unstable)
}

impl Host {
    /// Runs the original twice and the replacement once from the same state and lists every difference.
    pub fn compare(&mut self, replacement: u64) -> Res<Result<Comparison, String>> {
        let mut run = |target: Option<u64>, who: &str| -> Res<Result<Outcome, String>> {
            Ok(self.run_once(target)?.map_err(|e| format!("{who}: {e}")))
        };
        let (a, b, c) = (run(None, "the original")?, run(None, "the original, second run")?, run(Some(replacement), "the replacement")?);
        let (a, b, c) = match (a, b, c) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => return Ok(Err(e)),
        };
        let (list, unstable) = differences(&a, &b, &c, |p| self.page_before(p));
        // Registers a function must leave as they were.
        let kept = [3, 5, 6, 7, 12, 13, 14, 15].iter().all(|r| c.out.int[*r] == a.out.int[*r]) && c.out.int[RSP] == a.out.int[RSP];
        Ok(Ok(Comparison { original: a, again: b, replacement: c, differences: list, unstable, registers_kept: kept }))
    }
}

pub struct Comparison {
    pub original: Outcome,
    pub again: Outcome,
    pub replacement: Outcome,
    pub differences: Vec<Difference>,
    /// Words the original itself does not repeat (clocks, addresses).
    pub unstable: usize,
    pub registers_kept: bool,
}
