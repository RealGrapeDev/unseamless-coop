//! What Windows itself counts: processor time per group of threads, video memory against its budget and the graphics
//! card's time for this process. All from our own log thread, nothing hooked, no Direct3D or DXGI object made (ERSS
//! stands in for those): the graphics numbers come from the kernel's own interface.

use std::path::Path;

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTERINFO, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL, D3DKMT_MEMORY_SEGMENT_GROUP_NON_LOCAL,
    D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_PROCESS_NODE, D3DKMT_QUERYVIDEOMEMORYINFO, D3DKMTCloseAdapter,
    D3DKMTEnumAdapters2, D3DKMTQueryStatistics, D3DKMTQueryVideoMemoryInfo, D3DKMT_MEMORY_SEGMENT_GROUP,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LUID, LocalFree};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
    Thread32Next,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

/// The groups of threads the log sums up, by the start of the thread's name.
const POOLS: [(&str, &str); 5] =
    [("FD4JobWorker", "lanes"), ("GXWorker", "drawing helpers"), ("GXRender", "submit"), ("Havok", "physics"), ("render-tune", "our log")];
const MAIN: usize = POOLS.len();
const OTHER: usize = MAIN + 1;

struct Thread {
    id: u32,
    handle: HANDLE,
    pool: usize,
    cycles: u64,
}

/// Processor time per pool between two calls.
#[derive(Default)]
pub struct Threads {
    known: Vec<Thread>,
    counts: [u32; OTHER + 1],
}

impl Threads {
    /// Find the process's threads (about 4 ms on this PC, on our own thread; every half minute).
    pub fn scan(&mut self, main: u32) {
        let mut live = Vec::new();
        // SAFETY: a ToolHelp walk with a correctly sized entry; the snapshot is closed again.
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { return };
            let own = GetCurrentProcessId();
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut more = Thread32First(snapshot, &mut entry).is_ok();
            while more {
                if entry.th32OwnerProcessID == own {
                    live.push(entry.th32ThreadID);
                }
                more = Thread32Next(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        self.known.retain(|t| {
            let keep = live.contains(&t.id);
            if !keep {
                close(t.handle);
            }
            keep
        });
        for id in live {
            if self.known.iter().any(|t| t.id == id) {
                continue;
            }
            // SAFETY: a query-only handle to a thread of this process, closed when the thread is gone.
            let Ok(handle) = (unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) }) else { continue };
            let pool = if id == main {
                MAIN
            } else {
                let name = thread_name(handle);
                POOLS.iter().position(|(start, _)| name.starts_with(start)).unwrap_or(OTHER)
            };
            self.known.push(Thread { id, handle, pool, cycles: cycles(handle).unwrap_or(0) });
        }
        self.counts = [0; OTHER + 1];
        for t in &self.known {
            self.counts[t.pool] += 1;
        }
    }

    /// `main 91 %, lanes 210 % (5), ...`: percent of one core since the last call. `cycles_per_ms` is the time stamp
    /// counter's rate; `ms` the time since then.
    pub fn line(&mut self, cycles_per_ms: f64, ms: f64) -> String {
        let mut sums = [0u64; OTHER + 1];
        for t in &mut self.known {
            if let Some(now) = cycles(t.handle) {
                sums[t.pool] += now.saturating_sub(t.cycles);
                t.cycles = now;
            }
        }
        let share = |pool: usize| sums[pool] as f64 * 100.0 / (cycles_per_ms * ms).max(1.0);
        let mut out = format!("main {:.0} % (its limiter wait counts as busy)", share(MAIN));
        for (i, (_, name)) in POOLS.iter().enumerate().filter(|(i, _)| self.counts[*i] > 0) {
            out.push_str(&format!(", {name} {:.1} % ({})", share(i), self.counts[i]));
        }
        out.push_str(&format!(", all others {:.0} % ({})", share(OTHER), self.counts[OTHER]));
        out
    }
}

fn cycles(handle: HANDLE) -> Option<u64> {
    let mut n = 0u64;
    // SAFETY: a valid query handle and a valid out pointer.
    unsafe { QueryThreadCycleTime(handle, &mut n) }.ok().map(|()| n)
}

fn thread_name(handle: HANDLE) -> String {
    // SAFETY: the returned string is ours to free, and is copied before that.
    unsafe {
        let Ok(text) = GetThreadDescription(handle) else { return String::new() };
        let name = text.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(text.0.cast())));
        name
    }
}

fn close(handle: HANDLE) {
    // SAFETY: a handle this module opened.
    let _ = unsafe { CloseHandle(handle) };
}

/// The graphics card this process uses.
pub struct Card {
    adapter: u32,
    luid: LUID,
    nodes: Vec<i64>,
}

impl Card {
    /// The adapter on which this process holds the most video memory; `None` while it holds none.
    pub fn find() -> Option<Self> {
        let mut list = [D3DKMT_ADAPTERINFO::default(); 16];
        let mut all = D3DKMT_ENUMADAPTERS2 { NumAdapters: list.len() as u32, pAdapters: list.as_mut_ptr() };
        // SAFETY: the array outlives the call and its length is given.
        if unsafe { D3DKMTEnumAdapters2(&mut all) }.is_err() {
            return None;
        }
        let list = &list[..(all.NumAdapters as usize).min(list.len())];
        let best = list.iter().map(|a| (memory(a.hAdapter, D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL).map_or(0, |(used, _)| used), a)).max_by_key(|(n, _)| *n);
        let card = best.filter(|(used, _)| *used > 0).map(|(_, a)| {
            let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: a.AdapterLuid, ..Default::default() };
            // SAFETY: a query of the adapter's own totals; the result of this type is the one read.
            let nodes = unsafe {
                if D3DKMTQueryStatistics(&raw mut q).is_ok() { q.QueryResult.AdapterInformation.NodeCount } else { 0 }
            };
            Self { adapter: a.hAdapter, luid: a.AdapterLuid, nodes: vec![0; nodes.min(32) as usize] }
        });
        for a in list.iter().filter(|a| card.as_ref().is_none_or(|c| c.adapter != a.hAdapter)) {
            // SAFETY: a handle the call above handed out.
            let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter }) };
        }
        let mut card = card?;
        card.busy();
        Some(card)
    }

    /// Bytes used and allowed on the card, and used in system memory.
    pub fn memory(&self) -> Option<(u64, u64, u64)> {
        let (used, budget) = memory(self.adapter, D3DKMT_MEMORY_SEGMENT_GROUP_LOCAL)?;
        let (shared, _) = memory(self.adapter, D3DKMT_MEMORY_SEGMENT_GROUP_NON_LOCAL).unwrap_or_default();
        Some((used, budget, shared))
    }

    /// Milliseconds this process kept the card's busiest engine running since the last call (upscaling and generated
    /// frames included: they run in this process too).
    pub fn busy(&mut self) -> Option<f64> {
        let mut most = None;
        for (i, last) in self.nodes.iter_mut().enumerate() {
            let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_PROCESS_NODE, AdapterLuid: self.luid, ..Default::default() };
            q.Anonymous.QueryProcessNode.NodeId = i as u32;
            // SAFETY: a query about our own process; the result of this type is the one read.
            let now = unsafe {
                q.hProcess = GetCurrentProcess();
                if D3DKMTQueryStatistics(&raw mut q).is_err() {
                    continue;
                }
                q.QueryResult.ProcessNodeInformation.RunningTime
            };
            // 100 ns units.
            let ms = (now - *last).max(0) as f64 / 10_000.0;
            *last = now;
            most = Some(most.map_or(ms, |m: f64| m.max(ms)));
        }
        most
    }
}

fn memory(adapter: u32, group: D3DKMT_MEMORY_SEGMENT_GROUP) -> Option<(u64, u64)> {
    let mut q = D3DKMT_QUERYVIDEOMEMORYINFO { hAdapter: adapter, MemorySegmentGroup: group, ..Default::default() };
    // SAFETY: a null process handle means this process; the struct is valid for the call.
    unsafe { D3DKMTQueryVideoMemoryInfo(&mut q) }.is_ok().then_some((q.CurrentUsage, q.Budget))
}

/// The file names of the modules that do not come from Windows itself: which other mods share the process.
pub fn foreign_modules() -> Vec<String> {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let mut out = Vec::new();
    // SAFETY: a ToolHelp walk with a correctly sized entry; the snapshot is closed again.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, 0) else { return out };
        let mut entry = MODULEENTRY32W { dwSize: size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
        let mut more = Module32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let n = entry.szExePath.iter().position(|c| *c == 0).unwrap_or(entry.szExePath.len());
            let path = String::from_utf16_lossy(&entry.szExePath[..n]);
            if !path.to_lowercase().starts_with(&windows) {
                out.push(Path::new(&path).file_name().unwrap_or_default().to_string_lossy().into_owned());
            }
            more = Module32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

/// Is a module of this file name in the process?
pub fn loaded(name: windows::core::PCWSTR) -> bool {
    // SAFETY: a look-up by name; the handle is not kept.
    unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(name) }.is_ok()
}

/// The time stamp counter, the unit of `QueryThreadCycleTime` on this kind of processor.
pub fn time_stamp() -> u64 {
    // SAFETY: a plain register read.
    unsafe { core::arch::x86_64::_rdtsc() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_thread_shows_as_one_core() {
        let mut threads = Threads::default();
        // SAFETY: the caller's own id.
        threads.scan(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
        assert!(threads.counts[MAIN] == 1);
        let (from, start) = (time_stamp(), std::time::Instant::now());
        threads.line(1.0, 1.0);
        while start.elapsed().as_millis() < 200 {
            std::hint::spin_loop();
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let line = threads.line((time_stamp() - from) as f64 / ms, ms);
        let share: f64 = line["main ".len()..].split(' ').next().unwrap().parse().unwrap();
        // A loaded build PC can take the core away; it can never show more than one core.
        assert!(share > 30.0 && share < 105.0, "{line}");
    }

    #[test]
    fn our_own_test_program_is_a_foreign_module() {
        let all = foreign_modules();
        assert!(all.iter().any(|m| m.starts_with("render_tune")), "{all:?}");
        assert!(all.iter().all(|m| !m.contains('\\')));
    }

    /// The kernel's graphics numbers against 256 MB this test takes itself (`-- --ignored --nocapture card`).
    #[test]
    #[ignore = "needs a graphics card"]
    fn card() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
        use windows::Win32::Graphics::Direct3D12::*;
        const SIZE: u64 = 256 << 20;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device and heap creation in a test program; both are dropped at its end.
        let heap: ID3D12Heap = unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device).unwrap();
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: SIZE,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                ..Default::default()
            };
            let mut heap = None;
            device.as_ref().unwrap().CreateHeap(&desc, &mut heap).unwrap();
            heap.unwrap()
        };
        let mut c = Card::find().expect("the card this process holds memory on");
        let start = std::time::Instant::now();
        let (used, budget, shared) = c.memory().unwrap();
        let busy = c.busy();
        println!("used {} MB of {} MB, {} MB shared, {} nodes, busy {busy:?} ms, asked in {:?}", used >> 20, budget >> 20, shared >> 20, c.nodes.len(), start.elapsed());
        assert!(used >= SIZE && budget > used && busy.is_some());
        drop(heap);
    }
}
