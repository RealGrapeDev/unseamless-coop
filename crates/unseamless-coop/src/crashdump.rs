//! Crash diagnostics for the native-Windows overlay crash that vkd3d/WARP don't trigger (see
//! [`docs/OVERLAY-RENDERING.md`](../../../docs/OVERLAY-RENDERING.md) > "Native-Windows Crash").
//!
//! Installs a process-global unhandled-exception filter that, on a hard SEH fault (e.g. the access
//! violation at the first hooked `Present` on native NVIDIA), logs the **decisive datum** the
//! breadcrumb trail can't give: the *faulting module+offset* — i.e. *which* module the instruction
//! pointer is in when it dies. That alone discriminates the live hypotheses:
//! `nvwgf2umx.dll`/`nvd3dumx.dll` ⇒ inside the NVIDIA driver (hyp #1 trigger — its present threading);
//! a streamline/overlay interposer DLL ⇒ hyp #2; `hudhook`/our own module ⇒ something in the detour
//! glue. It also logs the exception code, access-violation read/write target, and the faulting
//! registers (`Rip`/`Rsp`/`Rbp`).
//!
//! Unsymbolicated by design — mingw builds ship no PDB. The logged `+offset` is **module-relative**
//! (an RVA), so to resolve our *own* frames give addr2line the PE virtual address = the module's
//! `ImageBase` + the logged offset, against a `--diag` build (which keeps symbols):
//! `x86_64-w64-mingw32-addr2line -f -C -e <diag exe/dll> $((ImageBase + offset))` — the exe links at
//! `0x140000000`; read a DLL's ImageBase from `objdump -p`. Driver/interposer frames are read by module
//! name. This is the artifact a real-NVIDIA run produces that the VM/WARP cannot, so it's staged now and
//! fires the moment any NVIDIA box runs it. (Verified on WARP via the self-test, 2026-06-29.)
//!
//! Self-contained (only `std` + `windows` + `log`) so it is shared verbatim by the cdylib (the player
//! build / a full ER friend run) and the `dx12-harness` (a friend's lightweight, ER-free repro) via a
//! `#[path]` include — keep it free of `crate::` references.
//!
//! **Displacement guard:** the top-level filter is a single process-global slot, and anything else in
//! the process (Steam's overlay, the CRT, another mod) can silently overwrite it. That happened in the
//! 2026-07-01 friend crash: the access violation reached WER, yet this handler — installed at t+0.03s —
//! logged nothing (see OVERLAY-RENDERING.md > "WER Verdict"). So [`install`] also spawns a detached
//! guard thread that re-asserts the filter every few seconds; `SetUnhandledExceptionFilter` returns the
//! *previous* filter, so each re-assert doubles as detection, and the guard warns (once per displacement
//! episode, not per tick) naming the module that took the slot — or that the slot was cleared to null.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::core::PCWSTR;

static INSTALLED: AtomicBool = AtomicBool::new(false);

// --- docs/plans/2026-12-07c/01-session-end-never-crashes.md: a crash names itself ---------------------------------
//
// Build 23's four guest crashes logged only rip/rsp/rbp and the exe's return addresses, so which object the faulting
// call went through could only be inferred. The block now also prints every general register (as a module offset, an
// object of ours or raw), the caller of an execute fault (`[rsp]`), the thread (the game's main thread or another),
// the stack values in our DLL and Steam's two modules, and our last call into the game (a breadcrumb the session
// probe sets around its game calls) with its frame. Everything here stays free of `crate::` (the dx12 harness
// includes this file): the session probe fills the tables through the `pub` functions below.

/// Objects of this mod's own that a register or stack value may point into, filled by the session probe's standup:
/// a value inside one prints as `{name}+{offset}`.
#[allow(dead_code)] // The dx12 harness includes this file and names none of them.
pub mod obj {
    pub const MANAGER: usize = 0;
    pub const CONNECTION: usize = 1;
    pub const SOCKET_MANAGER: usize = 2;
    pub const WRAPPER: usize = 3;
    pub const HOLDER: usize = 4;
    pub const STEAM_NETWORKING: usize = 5;
}
const OBJ_NAMES: [&str; 6] =
    ["the standup manager", "the standup connection", "the socket manager", "the socket-manager wrapper", "the socket holder", "ISteamNetworking"];
/// Each object's size (the manager 0x1B8, a connection slot 0x140, the socket manager 0x150, the wrapper 0x10, the
/// holder 0x18; the interface is named only at its first qword).
const OBJ_SIZES: [usize; 6] = [0x1b8, 0x140, 0x150, 0x10, 0x18, 0x8];
static OBJECTS: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

/// Our calls into the game the breadcrumb names (`call::*` index this table; 0 = none yet).
const CALL_NAMES: [&str; 15] = [
    "none",
    "SteamInternal_ContextInit",
    "the service constructor",
    "the heap creator",
    "the game allocator",
    "the manager constructor",
    "the connection creator",
    "the socket-manager constructor",
    "the wrapper init",
    "ISteamNetworking AcceptP2PSessionWithUser",
    "ISteamNetworking SendP2PPacket",
    "ISteamNetworking IsP2PPacketAvailable/ReadP2PPacket",
    "ISteamNetworking CloseP2PChannelWithUser",
    "ISteamNetworking GetP2PSessionState",
    "the add-peer drive 0x142401c30",
];
#[allow(dead_code)] // As `obj`.
pub mod call {
    pub const CONTEXT_INIT: u32 = 1;
    pub const SERVICE_CTOR: u32 = 2;
    pub const HEAP_CREATE: u32 = 3;
    pub const ALLOC: u32 = 4;
    pub const MANAGER_CTOR: u32 = 5;
    pub const CONN_CREATOR: u32 = 6;
    pub const SOCKMGR_CTOR: u32 = 7;
    pub const WRAPPER_INIT: u32 = 8;
    pub const STEAM_ACCEPT: u32 = 9;
    pub const STEAM_SEND: u32 = 10;
    pub const STEAM_READ: u32 = 11;
    pub const STEAM_CLOSE: u32 = 12;
    pub const STEAM_STATE: u32 = 13;
    pub const ADD_PEER: u32 = 14;
}
static LAST_CALL: AtomicU32 = AtomicU32::new(0);
static LAST_CALL_FRAME: AtomicU64 = AtomicU64::new(0);
static CALL_RUNNING: AtomicBool = AtomicBool::new(false);
/// The game frame the session probe's frame task last saw, and the thread it runs on (the game's main thread).
static FRAME: AtomicU64 = AtomicU64::new(0);
static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);

/// An object of ours, for the crash block's labels (`which` = an `obj::*`; address 0 forgets it).
#[allow(dead_code)] // The dx12 harness includes this file and has no such objects.
pub fn note_object(which: usize, addr: usize) {
    if let Some(slot) = OBJECTS.get(which) {
        slot.store(addr, Ordering::Relaxed);
    }
}

/// The frame task's tick: the frame number, and the thread (recorded the first time: the game's main thread).
#[allow(dead_code)]
pub fn note_frame(frame: u64) {
    FRAME.store(frame, Ordering::Relaxed);
    if MAIN_THREAD.load(Ordering::Relaxed) == 0 {
        // SAFETY: a plain query of the calling thread's id.
        MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
    }
}

/// Our call `id` (a `call::*`) into the game starts now (atomics only: callable from any thread or hook).
#[allow(dead_code)]
pub fn call_begin(id: u32) {
    LAST_CALL.store(id, Ordering::Relaxed);
    LAST_CALL_FRAME.store(FRAME.load(Ordering::Relaxed), Ordering::Relaxed);
    CALL_RUNNING.store(true, Ordering::Relaxed);
}

/// The call [`call_begin`] named returned.
#[allow(dead_code)]
pub fn call_end() {
    CALL_RUNNING.store(false, Ordering::Relaxed);
}

/// Frames since the breadcrumb's frame (pure; 0 when the frame counter is behind it).
fn breadcrumb_age(at: u64, now: u64) -> u64 {
    now.saturating_sub(at)
}

/// The breadcrumb's line (pure).
fn breadcrumb_text(id: u32, at: u64, now: u64, running: bool) -> String {
    let name = CALL_NAMES.get(id as usize).copied().unwrap_or("an unknown call");
    if id == 0 {
        return "crashdump: our last game call none (no call into the game was made by the session probe)".to_string();
    }
    format!(
        "crashdump: our last game call {name} at frame {at} ({} frames ago; {})",
        breadcrumb_age(at, now),
        if running { "it had not returned" } else { "it had returned" }
    )
}

/// The objects of ours as (start, size, name), those set only.
fn known_objects() -> Vec<(usize, usize, &'static str)> {
    (0..OBJECTS.len())
        .filter_map(|i| {
            let at = OBJECTS[i].load(Ordering::Relaxed);
            (at != 0).then_some((at, OBJ_SIZES[i], OBJ_NAMES[i]))
        })
        .collect()
}

/// A value inside one of `objects` as `{name}+{offset}` (pure).
fn known_label(v: usize, objects: &[(usize, usize, &str)]) -> Option<String> {
    objects
        .iter()
        .find(|(at, size, _)| v >= *at && v < at.saturating_add((*size).max(1)))
        .map(|(at, _, name)| if v == *at { (*name).to_string() } else { format!("{name}+{:#x}", v - at) })
}

/// A register or stack value's label (pure): an object of ours first, then its module (`module` answers
/// `module+offset` or nothing), else the raw value.
fn value_label(v: usize, objects: &[(usize, usize, &str)], module: impl Fn(usize) -> Option<String>) -> String {
    if let Some(known) = known_label(v, objects) {
        return format!("{v:#x} ({known})");
    }
    match module(v) {
        Some(m) => format!("{v:#x} ({m})"),
        None => format!("{v:#x}"),
    }
}

/// Spec 2026-12-08/14 decision 4: `module+offset` of the module that owns `addr` (one OS question), if any.
#[allow(dead_code)] // The dx12 harness names no caller.
pub fn owning_module(addr: usize) -> Option<String> {
    module_of(addr)
}

/// `module+offset` of the module that owns `addr`, if any (small values are never asked).
fn module_of(addr: usize) -> Option<String> {
    if addr < 0x10000 {
        return None;
    }
    let s = module_at(addr);
    (!s.ends_with("(no owning module)")).then_some(s)
}

/// How often the guard thread re-asserts the filter. A sleeping thread at this cadence is free, and a
/// few seconds caps how long a set-and-hold displacer keeps the slot unlogged (the 2026-07-01 crash
/// landed ~16s after install; a displacer that re-hooks between ticks still gets detected and warned,
/// though it keeps winning the slot).
const REASSERT_PERIOD: Duration = Duration::from_secs(3);
/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 5 (research R2): while a session is on the guard
/// re-checks every second. The check is one `SetUnhandledExceptionFilter` call on the guard's own thread (no game frame
/// waits on it: 0 ms a frame), so the shorter interval costs nothing the game sees.
const REASSERT_PERIOD_SESSION: Duration = Duration::from_secs(1);

/// Whether a session is on (set from the game's frame by the cdylib; the dx12 harness never sets it).
static IN_SESSION: AtomicBool = AtomicBool::new(false);
/// Milliseconds since the guard's clock origin when the slot was last found ours (or installed).
static LAST_INTACT_MS: AtomicU64 = AtomicU64::new(0);
/// The open displacement episode: when it was first seen and how many re-asserts it took.
static EPISODE_FIRST_MS: AtomicU64 = AtomicU64::new(0);
static EPISODE_REASSERTS: AtomicU32 = AtomicU32::new(0);
static CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// The guard's clock in ms (its origin is the first call).
fn clock_ms() -> u64 {
    CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

/// A session started or ended (decision 5: the guard's interval follows it).
#[allow(dead_code)] // The dx12 harness includes this file and has no session.
pub fn note_session(on: bool) {
    IN_SESSION.store(on, Ordering::Relaxed);
}

/// The guard's sleep before its next check (pure).
fn reassert_period(in_session: bool) -> Duration {
    if in_session { REASSERT_PERIOD_SESSION } else { REASSERT_PERIOD }
}

/// The displacement line (pure): who took the slot and how long it can have held it (since the last check that found
/// the slot ours, so at most that long).
fn displaced_text(who: &str, ms: u64) -> String {
    format!("crashdump: our crash filter was displaced by {who} for {ms} ms - restored (at most: the last check that found it ours was {ms} ms before)")
}

/// The end of a displacement episode a displacer kept re-taking (pure): None for a one-check episode.
fn episode_end_text(reasserts: u32, ms: u64) -> Option<String> {
    (reasserts > 1).then(|| format!("crashdump: a displacement of our crash filter ended after {reasserts} re-asserts in {ms} ms"))
}

/// `LAST_DISPLACER` sentinel: no displacement episode is currently being reported. (`0` can't serve as
/// the sentinel — it means the slot was found cleared to null.)
const NO_DISPLACER: usize = usize::MAX;

/// The foreign filter value already warned about for the current displacement episode, so a displacer
/// that re-hooks between ticks logs once per episode, not per tick. Reset to [`NO_DISPLACER`] whenever
/// the slot is observed intact, so a later, fresh displacement — same actor or not — warns again.
static LAST_DISPLACER: AtomicUsize = AtomicUsize::new(NO_DISPLACER);

/// Install the unhandled-exception filter once. Idempotent; safe to call before logging is up (the
/// handler logs via `log`, which no-ops until a logger is set). Call as early as possible so it covers
/// later hook installs (the overlay's DX12 present-hook in particular).
///
/// Also spawns the detached displacement-guard thread (module docs) — the DLL stays resident for the
/// process lifetime, so a thread looping over its code is safe; it dies with the process.
pub fn install() {
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    // SAFETY: registering a process-global top-level filter; `handler` is a valid `extern "system"` fn.
    unsafe { SetUnhandledExceptionFilter(Some(handler)) };
    LAST_INTACT_MS.store(clock_ms(), Ordering::Relaxed);
    log::info!("crashdump: unhandled-exception handler installed (logs the faulting module on a hard crash; re-asserted every {}s against displacement)", REASSERT_PERIOD.as_secs());

    let guard = std::thread::Builder::new()
        .name("usc-crashdump-guard".into())
        .spawn(|| {
            loop {
                std::thread::sleep(reassert_period(IN_SESSION.load(Ordering::Relaxed)));
                reassert_filter();
            }
        });
    if let Err(e) = guard {
        // Best-effort: the handler is still installed, just unguarded against displacement.
        log::warn!("crashdump: couldn't spawn the filter guard thread ({e}); the handler can be silently displaced");
    }

    force_test_displacement_if("UNSEAMLESS_TEST_FILTER_DISPLACEMENT");
}

/// Guard self-test (inert by default): if `env_var` is set to `1`, hand the slot to a dummy foreign
/// filter right away — the guard's first tick must then log the DISPLACED warning (naming our own
/// module, since the dummy lives in it) and re-assert ours. Validates the detect/warn/re-assert cycle
/// on any box, WARP/VM included, without waiting for a real displacer (same idea as
/// [`force_test_crash_if`]).
fn force_test_displacement_if(env_var: &str) {
    if std::env::var(env_var).as_deref() != Ok("1") {
        return;
    }
    log::warn!("crashdump: {env_var}=1 — installing a dummy top-level filter to validate the displacement guard");
    // SAFETY: registering a valid `extern "system"` filter fn; displaces ours on purpose.
    unsafe { SetUnhandledExceptionFilter(Some(test_displacer)) };
}

/// The self-test's stand-in "foreign" filter (see [`force_test_displacement_if`]). Well-behaved: if a
/// real crash lands inside the ≤one-tick test window, it defers to the OS default (WER) rather than
/// swallowing it. Trivial body — nothing here can panic across the FFI boundary.
unsafe extern "system" fn test_displacer(_info: *const EXCEPTION_POINTERS) -> i32 {
    0 // EXCEPTION_CONTINUE_SEARCH
}

/// One guard tick: re-assert our filter and inspect what held the slot. The return value of
/// `SetUnhandledExceptionFilter` is the *previous* top-level filter, so re-asserting is also the
/// detection: ours back means intact; anything else means we were displaced — warn loudly (once per
/// displacement episode) with the owning module, because a hard crash during that window would have
/// bypassed our logging entirely (exactly the 2026-07-01 silence).
fn reassert_filter() {
    // SAFETY: same process-global registration as `install`.
    let prev = unsafe { SetUnhandledExceptionFilter(Some(handler)) };
    let prev_addr = prev.map_or(0usize, |f| f as *const () as usize);
    let now = clock_ms();
    if prev_addr == handler as *const () as usize {
        // Intact — close any open episode so a fresh displacement warns again.
        if LAST_DISPLACER.swap(NO_DISPLACER, Ordering::Relaxed) != NO_DISPLACER {
            // Spec 2026-12-08/14 decision 5: an episode a displacer kept re-taking says how long it lasted.
            let first = EPISODE_FIRST_MS.load(Ordering::Relaxed);
            if let Some(line) = episode_end_text(EPISODE_REASSERTS.swap(0, Ordering::Relaxed), now.saturating_sub(first)) {
                log::warn!("{line}");
            }
        }
        LAST_INTACT_MS.store(now, Ordering::Relaxed);
        return;
    }
    let since_intact = now.saturating_sub(LAST_INTACT_MS.load(Ordering::Relaxed));
    if LAST_DISPLACER.swap(prev_addr, Ordering::Relaxed) == prev_addr {
        EPISODE_REASSERTS.fetch_add(1, Ordering::Relaxed);
        return; // same episode — the displacer re-hooks between ticks; don't spam
    }
    EPISODE_FIRST_MS.store(now.saturating_sub(since_intact), Ordering::Relaxed);
    EPISODE_REASSERTS.store(1, Ordering::Relaxed);
    // Spec 2026-12-08/14 decision 5: who displaced it and for how long (at most), then restored.
    let who = if prev_addr == 0 { "nothing (the slot was cleared to null)".to_string() } else { module_at(prev_addr) };
    log::warn!("{} (a crash while displaced logs nothing here; check WER)", displaced_text(&who, since_intact));
}

/// Deliberately crash (null write) if `env_var` is set to `1`, to validate the handler + its log format
/// on a machine where the *real* crash won't fire (e.g. WARP). Diagnostic self-test only.
// Used by the `dx12-harness` `#[path]` include; unreferenced in the cdylib build (which only installs).
#[allow(dead_code)]
pub fn force_test_crash_if(env_var: &str) {
    if std::env::var(env_var).as_deref() == Ok("1") {
        log::warn!("crashdump: {env_var}=1 — forcing a test access violation to validate the handler");
        // SAFETY: intentional null write to provoke a 0xC0000005 the filter will report.
        unsafe { std::ptr::write_volatile(std::ptr::null_mut::<u8>(), 1) };
    }
}

/// Resolve a code address to `module.name+0xoffset` (or a raw-address note if no module owns it).
fn module_at(addr: usize) -> String {
    if addr == 0 {
        return "0x0 (null)".to_string();
    }
    unsafe {
        let mut hmod = HMODULE::default();
        let got = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            // With FROM_ADDRESS, lpModuleName is reinterpreted as an address inside the module.
            PCWSTR(addr as *const u16),
            &mut hmod,
        );
        if got.is_err() || hmod.0.is_null() {
            return format!("{addr:#018x} (no owning module)");
        }
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(Some(hmod), &mut buf) as usize;
        let path = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let name = path.rsplit(['\\', '/']).next().unwrap_or(path.as_str());
        format!("{name}+{:#x}", addr.wrapping_sub(hmod.0 as usize))
    }
}

/// Scan the stack from `rsp` for values that fall inside the main `eldenring.exe` image and log them
/// as `eldenring.exe+offset` — a best-effort backtrace (return addresses left on the stack) that
/// recovers the call chain that reached the fault. Heuristic (no unwind info): it prints any stack
/// slot pointing into the exe, so a reader disassembles each to confirm it's a real return site (the
/// byte before a return address is a `call`). Bounded to a small window so it can't fault on unmapped
/// stack. The decisive datum for chasing a null-deref: which create/session function called in.
///
/// docs/plans/2026-12-09b/01 (PORT item 170): returns the stack slots whose value is a verified return site (the bytes
/// before it are a `call`), for [`log_stack_modules`]'s stale marks.
fn log_stack_backtrace(rsp: usize) -> Vec<usize> {
    let mut sites = Vec::new();
    let base = unsafe { GetModuleHandleW(None) }
        .map(|h| h.0 as usize)
        .unwrap_or(0);
    if base == 0 {
        return sites;
    }
    // The exe image spans a few tens of MB from its base; return addresses live in its two `.text`
    // sections. Filter to [base+0x1000, base+0x7000000) — wide enough to cover both, tight enough to
    // drop obvious non-image values. Read at most 256 qwords (2 KiB) above rsp: current frame + callers,
    // safely within mapped stack.
    let hi = base + 0x0700_0000;
    let mut printed = 0u32;
    for i in 0..256usize {
        let v = unsafe { ((rsp + i * 8) as *const usize).read_volatile() };
        if v >= base + 0x1000 && v < hi {
            // SAFETY: the six bytes before an address inside the exe image (at least 0x1000 past its base).
            let before: [u8; 6] = unsafe { ((v - 6) as *const [u8; 6]).read_unaligned() };
            if follows_call(before) {
                sites.push(rsp + i * 8);
            }
            log::error!(
                "crashdump:   bt[{printed}] eldenring.exe+{:#x}  (stack {:#018x})",
                v - base,
                rsp + i * 8,
            );
            printed += 1;
            if printed >= 24 {
                break;
            }
        }
    }
    if printed == 0 {
        log::error!("crashdump:   bt: no in-image return addresses found in the scanned window");
    }
    sites
}

/// Whether the six bytes before an address end in a `call` (pure): `E8 rel32`, `FF /2` with a disp32 (rip or reg), a
/// disp8, or a register.
fn follows_call(b: [u8; 6]) -> bool {
    let ff2 = |op: u8, modrm: u8| op == 0xFF && (modrm >> 3) & 7 == 2;
    b[1] == 0xE8 || (ff2(b[0], b[1]) && (b[1] >> 6 == 2 || b[1] & 0xC7 == 0x05)) || (ff2(b[3], b[4]) && b[4] >> 6 == 1) || (ff2(b[4], b[5]) && b[5] >> 6 == 3)
}

/// Whether a stack slot lies inside a game frame's locals (pure): a verified game return site sits below it and another
/// above it, so a value there is residue of an earlier call on this thread, not a live frame (build 26's crash: our
/// MEMBER-RESET hook's Steam call had returned 130 ms before, its values still in the game frames' locals).
fn inside_game_frame(slot: usize, game_sites: &[usize]) -> bool {
    game_sites.iter().any(|&s| s < slot) && game_sites.iter().any(|&s| s > slot)
}

/// The handle of the module that owns `addr` (0 = none).
fn module_handle_of(addr: usize) -> usize {
    let mut hmod = HMODULE::default();
    // SAFETY: with FROM_ADDRESS the name argument is an address inside the module; nothing is dereferenced by us.
    let got = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(addr as *const u16),
            &mut hmod,
        )
    };
    if got.is_err() { 0 } else { hmod.0 as usize }
}

/// Spec 2026-12-07c/01: the same stack window as [`log_stack_backtrace`], for the values that fall in this mod's own
/// module, `steam_api64.dll` or `steamclient64.dll` (the exe's are the `bt` lines), each labelled `st[n]`.
fn log_stack_modules(rsp: usize, game_sites: &[usize]) {
    let ours = module_handle_of(handler as *const () as usize);
    // SAFETY: plain lookups of already-loaded modules by name (0 when not loaded).
    let api = unsafe { GetModuleHandleW(windows::core::w!("steam_api64.dll")) }.map_or(0, |h| h.0 as usize);
    let client = unsafe { GetModuleHandleW(windows::core::w!("steamclient64.dll")) }.map_or(0, |h| h.0 as usize);
    let mut printed = 0u32;
    for i in 0..256usize {
        // SAFETY: the faulting thread's stack, the same bounded window the exe scan reads.
        let v = unsafe { ((rsp + i * 8) as *const usize).read_volatile() };
        if v < 0x10000 {
            continue;
        }
        let owner = module_handle_of(v);
        if owner == 0 || !(owner == ours || owner == api || owner == client) {
            continue;
        }
        let label = if owner == ours { format!("ours ({})", module_at(v)) } else { module_at(v) };
        let stale = if inside_game_frame(rsp + i * 8, game_sites) { " - stale (inside a game frame's locals)" } else { "" };
        log::error!("crashdump:   st[{printed}] {label}  (stack {:#018x}){stale}", rsp + i * 8);
        printed += 1;
        if printed >= 24 {
            break;
        }
    }
    if printed == 0 {
        log::error!("crashdump:   st: no values of our module or Steam's in the scanned window");
    }
}

/// Human label for the common SEH exception codes (so a log reader doesn't decode hex).
fn code_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "ACCESS_VIOLATION",
        0xC000_001D => "ILLEGAL_INSTRUCTION",
        0xC000_0025 => "NONCONTINUABLE_EXCEPTION",
        0xC000_008C => "ARRAY_BOUNDS_EXCEEDED",
        0xC000_0094 => "INT_DIVIDE_BY_ZERO",
        0xC000_00FD => "STACK_OVERFLOW",
        0x8000_0003 => "BREAKPOINT",
        0xC000_0096 => "PRIV_INSTRUCTION",
        _ => "UNKNOWN",
    }
}

/// The top-level filter. Logs the fault, then returns `EXCEPTION_EXECUTE_HANDLER` (1) so the process
/// terminates after we've recorded it (rather than hang on a WER dialog). Best-effort and panic-safe.
unsafe extern "system" fn handler(info: *const EXCEPTION_POINTERS) -> i32 {
    const EXECUTE_HANDLER: i32 = 1; // EXCEPTION_EXECUTE_HANDLER
    let _ = std::panic::catch_unwind(|| {
        let Some(p) = (unsafe { info.as_ref() }) else {
            log::error!("crashdump: unhandled exception (no EXCEPTION_POINTERS)");
            return;
        };
        let Some(rec) = (unsafe { p.ExceptionRecord.as_ref() }) else {
            log::error!("crashdump: unhandled exception (no EXCEPTION_RECORD)");
            return;
        };
        let code = rec.ExceptionCode.0 as u32;
        let fault = rec.ExceptionAddress as usize;
        log::error!(
            "crashdump: ==== UNHANDLED EXCEPTION ==== code={code:#010x} ({}) at {} [raw {fault:#018x}]",
            code_name(code),
            module_at(fault),
        );
        if code == 0xC000_0005 && rec.NumberParameters >= 2 {
            let op = match rec.ExceptionInformation[0] {
                0 => "read",
                1 => "write",
                8 => "execute (DEP)",
                other => return log::error!("crashdump:   access violation (op code {other})"),
            };
            log::error!(
                "crashdump:   access violation: tried to {op} {:#018x}",
                rec.ExceptionInformation[1],
            );
        }
        // Faulting registers from the captured context (Rip is the faulting instruction; Rsp/Rbp frame
        // it). Resolving Rip's module corroborates ExceptionAddress and is the decisive datum.
        if let Some(ctx) = unsafe { p.ContextRecord.as_ref() } {
            log::error!(
                "crashdump:   regs: rip={:#018x} ({}) rsp={:#018x} rbp={:#018x}",
                ctx.Rip,
                module_at(ctx.Rip as usize),
                ctx.Rsp,
                ctx.Rbp,
            );
            // Spec 2026-12-07c/01: every general register, labelled.
            let objects = known_objects();
            let regs: [(&str, u64); 16] = [
                ("rax", ctx.Rax),
                ("rbx", ctx.Rbx),
                ("rcx", ctx.Rcx),
                ("rdx", ctx.Rdx),
                ("rsi", ctx.Rsi),
                ("rdi", ctx.Rdi),
                ("rbp", ctx.Rbp),
                ("rsp", ctx.Rsp),
                ("r8", ctx.R8),
                ("r9", ctx.R9),
                ("r10", ctx.R10),
                ("r11", ctx.R11),
                ("r12", ctx.R12),
                ("r13", ctx.R13),
                ("r14", ctx.R14),
                ("r15", ctx.R15),
            ];
            let text: Vec<String> =
                regs.iter().map(|(name, v)| format!("{name} {}", value_label(*v as usize, &objects, module_of))).collect();
            log::error!("crashdump: registers {}", text.join(" "));
            // An execute fault jumped or called through a bad pointer: the return address on top of the stack names
            // the call (build 23's crashes: a call to address 1).
            if code == 0xC000_0005 && rec.NumberParameters >= 2 && rec.ExceptionInformation[0] == 8 && ctx.Rsp != 0 {
                // SAFETY: the faulting thread's own stack pointer; one aligned qword at it.
                let ret = unsafe { (ctx.Rsp as *const usize).read_volatile() };
                log::error!("crashdump: called from {}", value_label(ret, &objects, module_of));
            }
            let sites = log_stack_backtrace(ctx.Rsp as usize);
            log_stack_modules(ctx.Rsp as usize, &sites);
        }
        // SAFETY: a plain query of the calling (faulting) thread's id.
        let thread = unsafe { GetCurrentThreadId() };
        let main = MAIN_THREAD.load(Ordering::Relaxed);
        log::error!(
            "crashdump: thread {thread} ({})",
            if main == 0 { "the main thread was not recorded" } else if main == thread { "main" } else { "other" }
        );
        log::error!(
            "{}",
            breadcrumb_text(
                LAST_CALL.load(Ordering::Relaxed),
                LAST_CALL_FRAME.load(Ordering::Relaxed),
                FRAME.load(Ordering::Relaxed),
                CALL_RUNNING.load(Ordering::Relaxed)
            )
        );
        log::error!("crashdump: ==== end ==== (symbolicate our frames: addr2line on a --diag build at ImageBase+offset; see the /windows-test skill)");
        log::logger().flush();
    });
    EXECUTE_HANDLER
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-08/14 decision 5: a second between checks in a session, three outside; the line names who took the
    /// slot and for how long at most; an episode re-taken more than once says when it ended.
    #[test]
    fn a_displacement_is_named_and_timed() {
        assert_eq!(reassert_period(true), Duration::from_secs(1));
        assert_eq!(reassert_period(false), Duration::from_secs(3));
        assert_eq!(
            displaced_text("crashhandler64.dll+0x1234", 2500),
            "crashdump: our crash filter was displaced by crashhandler64.dll+0x1234 for 2500 ms - restored (at most: the last check that found it ours was 2500 ms before)"
        );
        assert_eq!(episode_end_text(1, 900), None);
        assert_eq!(
            episode_end_text(4, 3900).as_deref(),
            Some("crashdump: a displacement of our crash filter ended after 4 re-asserts in 3900 ms")
        );
    }

    /// A register reads as an object of ours (with its offset), else as its module, else raw.
    #[test]
    fn register_labels() {
        let objects = [(0x5000_0000usize, 0x1b8usize, "the standup manager"), (0x6000_0000, 0x8, "ISteamNetworking")];
        let module = |v: usize| (0x1_4000_0000..0x1_4800_0000).contains(&v).then(|| format!("eldenring.exe+{:#x}", v - 0x1_4000_0000));
        assert_eq!(value_label(0x5000_0040, &objects, module), "0x50000040 (the standup manager+0x40)");
        assert_eq!(value_label(0x5000_0000, &objects, module), "0x50000000 (the standup manager)");
        assert_eq!(value_label(0x6000_0000, &objects, module), "0x60000000 (ISteamNetworking)");
        assert_eq!(value_label(0x5000_01b8, &objects, module), "0x500001b8", "one past the object is not it");
        assert_eq!(value_label(0x1_4264_493e, &objects, module), "0x14264493e (eldenring.exe+0x264493e)");
        assert_eq!(value_label(0x1, &objects, module), "0x1");
        assert_eq!(known_label(0x6000_0008, &objects), None, "the interface is named at its first qword only");
    }

    /// The breadcrumb names the call, its frame and how long ago, and whether it returned.
    #[test]
    fn stale_slots_lie_between_game_return_sites() {
        assert!(super::follows_call([0, 0xE8, 1, 2, 3, 4]), "call rel32");
        assert!(super::follows_call([0xFF, 0x15, 1, 2, 3, 4]), "call [rip+disp32]");
        assert!(super::follows_call([0, 0, 0, 0xFF, 0x50, 0x10]), "call [rax+disp8]");
        assert!(super::follows_call([0, 0, 0, 0, 0xFF, 0xD0]), "call rax");
        assert!(!super::follows_call([0, 0, 0, 0, 0x90, 0xC3]));
        let sites = [0x100, 0x400];
        assert!(super::inside_game_frame(0x200, &sites));
        assert!(!super::inside_game_frame(0x80, &sites), "below every game frame: a live frame of ours");
        assert!(!super::inside_game_frame(0x500, &sites));
        assert!(!super::inside_game_frame(0x200, &[]));
    }

    #[test]
    fn breadcrumb_age() {
        assert_eq!(super::breadcrumb_age(100, 130), 30);
        assert_eq!(super::breadcrumb_age(130, 100), 0, "a frame counter behind the call reads 0");
        assert_eq!(
            breadcrumb_text(call::CONN_CREATOR, 7, 9, true),
            "crashdump: our last game call the connection creator at frame 7 (2 frames ago; it had not returned)"
        );
        assert!(breadcrumb_text(call::STEAM_SEND, 7, 7, false).ends_with("(0 frames ago; it had returned)"));
        assert!(breadcrumb_text(0, 0, 50, false).contains("none"));
        assert!(breadcrumb_text(99, 1, 2, false).contains("an unknown call"));
        assert_eq!(CALL_NAMES.len(), call::ADD_PEER as usize + 1);
    }
}
