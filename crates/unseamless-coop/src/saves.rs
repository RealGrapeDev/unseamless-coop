//! Co-op save isolation: redirect the game's save file from vanilla `ER0000.sl2` to `ER0000.<ext>`
//! (default `uco`; ERSC's own is `co2`) by detouring `kernel32!CreateFileW` and rewriting the path argument. ERSC does
//! the same so a character's co-op progress and single-player progress live in two independent
//! files; for us it is **safety-critical** — the failure mode is corrupting the player's vanilla
//! save. The decision/transform is the host-tested [`unseamless_core::saves`]; this file is the thin,
//! unavoidably-`unsafe` binding. Design + the re-derivation trail: `docs/COOP-SAVES.md`.
//!
//! ## Why a `CreateFileW` detour (not an SDK field, not a game hook)
//! The save path is built and opened deep in the game's IO, with no typed SDK field to point
//! elsewhere. The robust, version-stable interception is the Win32 call every save open funnels
//! through — `kernel32!CreateFileW` — exactly the lever the MIT `vswarte/alt-saves` mod uses
//! (mechanism re-derived here per AGENTS.md > Clean-room; we do **not** port its `regulation.bin`
//! patch). Because it's a *system* DLL export, this is **not** Arxan-protected game `.text`, so it's
//! safe the way the `input.rs` user32/dinput8 hooks are.
//!
//! ## Mechanism (jmp-back, one register edit)
//! We install a `jmp-back` hook: our callback runs at `CreateFileW` entry, may edit the saved
//! registers, and the original then continues with them. The first arg (`lpFileName`) is in `rcx`
//! (win64). If the path is a vanilla save we point `rcx` at a rewritten copy and return; the original
//! `CreateFileW` opens our co-op path instead. Editing one register avoids forwarding `CreateFileW`'s
//! 7 args (3 on the stack) and the inline-detour recursion trap (we never call `CreateFileW` ourselves).
//! Fork (2026-11-30): the same detour now sits on every path-taking `kernel32` export the game
//! imports ([`PATH_EXPORTS`]: existence/attribute checks, find, delete, copy, move), so no call sees
//! the vanilla save while the opens go to the co-op one.
//!
//! ## Lifetime & threading (mirrors input.rs)
//! Installed once on the init thread, **forgotten** (resident for the process lifetime — unhooking a
//! live IO path is a use-after-free). The rewritten path lives in a **thread-local** buffer: the
//! detour runs on whatever thread opens the file, and `CreateFileW` reads `lpFileName` synchronously
//! before returning, so the buffer only needs to outlive this one call on this one thread — the next
//! open on the same thread reuses it. The hot path is allocation-free for non-save opens (every file
//! the process opens passes through here): we scan for the path length and pre-filter the suffix on
//! the borrowed wide slice, only converting/rewriting on a `*.sl2` / `*.sl2.bak` hit.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::saves::{coop_save_path, isolates_saves, settings_copy_path, wide_has_vanilla_suffix, wide_is_settings_file};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::core::s;

use crate::hook::HookError;

/// Scan ceiling for `lpFileName`: the Windows extended-length (`\\?\`) path range is ~32K units, so a
/// real save path hits its NUL well before this. A string with no NUL in range is treated as
/// unparseable and passed through untouched.
const MAX_PATH_SCAN: usize = 32_768;

thread_local! {
    /// Holds the rewritten, NUL-terminated wide path while the original export reads it. One per
    /// thread and argument slot (the first path argument in `rcx`, the second in `rdx`); reused each
    /// call. The register points into this, so it must not be reallocated between the detour
    /// returning and the export reading it — which holds, since the read is synchronous and the next
    /// rewrite on this thread is a later, separate call.
    static REWRITE_BUF: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    static REWRITE_BUF_2: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

/// The `kernel32` exports the game imports that take a file path, and so could reach a vanilla save:
/// `(name, path arguments, required)`. Path arguments: 1 = `rcx`, 2 = `rcx` and `rdx`.
///
/// Fork, 2026-11-30: upstream redirected `CreateFileW` alone. The game also imports the others below
/// (read from the 2.7.2.0 import table), so on a first start (a vanilla `ER0000.sl2`, no co-op save
/// yet) an existence or attribute check could see the vanilla save while every open went to the
/// missing co-op one: the three first-start runs that ended in heap corruption (0xc0000374) were
/// exactly that case, every later start was clean. And a delete, copy or move of `*.sl2` would have
/// reached the vanilla save. Every one now sees the same co-op path. `required`: an export that can
/// change a file must be redirected or the mod refuses to run (as for `CreateFileW` before); the
/// read-only lookups are best-effort.
const PATH_EXPORTS: [(&str, u8, bool); 10] = [
    ("CreateFileW", 1, true),
    ("DeleteFileW", 1, true),
    ("SetFileAttributesW", 1, true),
    ("CopyFileW", 2, true),
    ("MoveFileW", 2, true),
    ("MoveFileExW", 2, true),
    ("GetFileAttributesW", 1, false),
    ("GetFileAttributesExW", 1, false),
    ("FindFirstFileW", 1, false),
    ("FindFirstFileExW", 1, false),
];

/// Distinct save paths we've already announced a redirect for, so each mapping is logged **once** (at
/// `info`, visible even with hot-path logging off) rather than on every file open. Elden Ring reopens
/// `ER0000.sl2` constantly during a session — dozens of identical lines per save — which otherwise
/// drowns the diag/shared log. The set stays tiny (a couple of paths: the save + its `.bak`). Locked
/// only on a save-suffix hit (already rare — the non-save hot path returns at the suffix pre-filter)
/// and never while logging, so it can't deadlock against a re-entrant open.
static LOGGED_REDIRECTS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Install the co-op-save redirect for extension `ext` (the validated `save.file_extension`). No-op
/// (returns `Ok`) when isolation is off (`ext` empty or `sl2`) — the user opted back into the vanilla
/// save, so we leave `CreateFileW` untouched. Returns `Err` only if the hook itself can't be placed.
///
/// # Safety
/// Patches executable memory in `kernel32`. Call once, on the init thread, before the game first
/// opens its save (well before the title/load screen, which is the first save read). The `ext` is
/// captured into the resident detour.
pub unsafe fn install(ext: &str) -> Result<(), HookError> {
    // SAFETY: the caller's contract.
    unsafe { install_with(ext, false) }
}

/// [`install`] for a profiling session: the graphics settings file goes to a copy too (`GraphicsConfig.<ext>.xml`), so
/// what is changed in the menu for the session stays in it.
///
/// # Safety
/// As [`install`].
#[cfg(feature = "profile-session")]
pub unsafe fn install_for_session(ext: &str) -> Result<(), HookError> {
    // SAFETY: the caller's contract.
    unsafe { install_with(ext, true) }
}

/// The settings file is redirected as well (only in a profiling session). Written before the hooks are placed.
static SETTINGS_TOO: AtomicBool = AtomicBool::new(false);

unsafe fn install_with(ext: &str, settings: bool) -> Result<(), HookError> {
    SETTINGS_TOO.store(settings, Ordering::Relaxed);
    if !isolates_saves(ext) {
        log::info!("co-op saves: isolation off (save.file_extension = {ext:?}); using vanilla .sl2");
        return Ok(());
    }
    // Use the validated extension verbatim (config guarantees 1..=120 ASCII alphanumerics) — don't
    // silently case-fold it, so the on-disk extension matches what the user configured.
    let ext = ext.to_string();

    let kernel32 = unsafe { GetModuleHandleA(s!("kernel32.dll")) }
        .map_err(|e| HookError::ModuleNotLoaded { module: "kernel32.dll", err: e })?;
    let mut hooked = Vec::new();
    for (name, path_args, required) in PATH_EXPORTS {
        match unsafe { install_one(kernel32, name, path_args, &ext) } {
            Ok(addr) => hooked.push(format!("{name}@{addr:#x}")),
            Err(e) if required => return Err(e),
            Err(e) => log::warn!("co-op saves: {name} not redirected ({e}); a read-only lookup, so continuing"),
        }
    }
    log::info!("co-op saves: redirecting *.sl2 -> *.{ext} (hooked {})", hooked.join(", "));
    Ok(())
}

/// Hook one `kernel32` export so its path argument(s) are redirected; returns its address.
///
/// # Safety
/// As [`install`]: patches executable memory; call once per export, on the init thread.
unsafe fn install_one(
    kernel32: windows::Win32::Foundation::HMODULE,
    name: &'static str,
    path_args: u8,
    ext: &str,
) -> Result<usize, HookError> {
    let cname = std::ffi::CString::new(name).expect("export names have no NUL");
    let proc = unsafe { GetProcAddress(kernel32, windows::core::PCSTR(cname.as_ptr().cast())) }
        .ok_or(HookError::ExportNotFound(name))?;
    let addr = proc as usize;

    // Residual install-time race (accepted, matches input.rs convention): ilhook patches CreateFileW's
    // first bytes without suspending other threads (CallbackOption::None), so a thread calling
    // CreateFileW concurrently during this write could fetch a torn instruction. We install very early
    // (our init thread, before the title screen) to shrink the window, and it's held up in practice on
    // the rig. If intermittent startup crashes ever appear here, the fix is a thread-suspending
    // ThreadCallback around the patch.
    let ext_for_hook = ext.to_string();
    // FFI firewall: ilhook invokes this detour from an `extern "win64"` trampoline (no catch of its
    // own), so a panic would unwind across that boundary into whatever thread opened the file — UB
    // under `panic = "unwind"` (every shipped profile now; see docs/FFI-UNWIND-AUDIT.md). Contain it:
    // log once and return. The detour stages its `rcx` rewrite *before* its one remaining fallible
    // step (the redirect log), so on a (believed-unreachable) panic the registers are either untouched
    // (panic before staging → original opens the path as given) or already pointing at the co-op
    // buffer (panic during the log → original opens the co-op save) — never a half-written redirect,
    // and the safety-critical isolation is preserved on the reachable branch. Logged loudly so the
    // rare path is never silent.
    let logged_panic = AtomicBool::new(false);
    let hook = unsafe {
        crate::hook::place_jmp_back(
            name,
            addr,
            move |regs: *mut Registers| {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // SAFETY: `regs` is the saved register block of a call to this export, whose
                    // first (and, for path_args == 2, second) argument is null or an LPCWSTR path.
                    // (The closure sits inside the `unsafe` block around the hook install.)
                    redirect_arg(regs, false, name, &ext_for_hook);
                    if path_args == 2 {
                        redirect_arg(regs, true, name, &ext_for_hook);
                    }
                }))
                .is_err()
                    && !logged_panic.swap(true, Ordering::Relaxed)
                {
                    // Contained log: in the recovery arm, a logging panic would unwind across ilhook's
                    // trampoline — the boundary we just caught for.
                    crate::logger::error_contained(format_args!(
                        "co-op saves: {name} detour panicked; suppressed at the FFI boundary (path left as-is)"
                    ));
                }
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    }
    .map_err(|e| HookError::Install { what: name.to_string(), detail: format!("{e:?}") })?;
    std::mem::forget(hook); // resident for the process lifetime — never unhook a live IO path
    Ok(addr)
}

/// The detour body for one path argument: `rcx` (`second == false`) or `rdx` (`second == true`). If
/// it names a vanilla save, repoint that register at a rewritten co-op path held in the slot's
/// thread-local buffer; otherwise leave the registers untouched and the original uses the path as
/// given.
///
/// # Safety
/// `regs` must point at the saved registers for a call to `api` (ilhook's hook-site contract): the
/// chosen register is null or a valid, NUL-terminated `LPCWSTR`. Invoked only from an installed detour.
unsafe fn redirect_arg(regs: *mut Registers, second: bool, api: &str, ext: &str) {
    let ptr = unsafe { if second { (*regs).rdx } else { (*regs).rcx } } as *const u16;
    if ptr.is_null() {
        return;
    }
    // Length-scan first (no allocation), then pre-filter the suffix on the borrowed slice, so the
    // overwhelming majority of opens (non-saves) cost only a NUL scan + a few byte compares.
    let Some(len) = (unsafe { wide_len(ptr, MAX_PATH_SCAN) }) else {
        return; // no NUL in range — don't touch a path we can't bound
    };
    let wide = unsafe { std::slice::from_raw_parts(ptr, len) };
    let settings = cfg!(feature = "profile-session") && SETTINGS_TOO.load(Ordering::Relaxed) && wide_is_settings_file(wide);
    if !settings && !wide_has_vanilla_suffix(wide) {
        return;
    }
    // Suffix hit: now it's worth converting and asking the tested core for the exact rewrite. A
    // save-suffixed path that isn't valid UTF-16 is never a real save path, but it's an anomaly worth
    // surfacing — and passing it through would open the vanilla file, the one thing we must avoid — so
    // log it loudly rather than dropping it silently.
    let Ok(path) = String::from_utf16(wide) else {
        log::warn!("co-op saves: a .sl2-suffixed path wasn't valid UTF-16; left untouched");
        return;
    };
    let Some(coop) = (if settings { settings_copy_path(&path, ext) } else { coop_save_path(&path, ext) }) else {
        return;
    };

    // Stage the rewritten path in the thread-local buffer and repoint rcx at it — done **before** the
    // redirect log below, deliberately. The redirect is the safety-critical effect (open the co-op
    // save, never the vanilla one), and logging is the one remaining fallible step on this path; under
    // `panic = "unwind"` a logging panic would unwind out of this detour with rcx already pointing at
    // the co-op buffer, so we still fail toward isolation rather than the vanilla save. (The FFI
    // firewall in `install` contains that unwind; this ordering decides *which* file the original
    // `CreateFileW` then opens if it ever happens.) The buffer is safe from re-entrant clobbering: the
    // only re-entry source on this thread is the logger, which never opens a *.sl2 path (a re-entrant
    // call returns at the suffix pre-filter, never reaching here).
    let stage = |buf: &RefCell<Vec<u16>>| {
        let mut buf = buf.borrow_mut();
        buf.clear();
        buf.extend(coop.encode_utf16());
        buf.push(0); // NUL-terminate for the export
        let p = buf.as_ptr() as u64;
        unsafe {
            if second {
                (*regs).rdx = p;
            } else {
                (*regs).rcx = p;
            }
        }
    };
    if second {
        REWRITE_BUF_2.with(stage);
    } else {
        REWRITE_BUF.with(stage);
    }

    // Announce each distinct redirect once (at info, so it shows even with hot-path logging off), then
    // stay silent on the game's constant reopens of the same save — otherwise one save load logs the
    // same line dozens of times and buries the rest of the diag log. Insert under the lock, then log
    // *after* the guard drops (end of the let statement), so a re-entrant open from the logger can't
    // deadlock on this mutex.
    let first_time = LOGGED_REDIRECTS.lock().unwrap_or_else(|p| p.into_inner()).insert(format!("{api} {path}"));
    if first_time {
        // The save folder lies under the player's profile and is named after the Steam ID: both are
        // masked in what is printed (text only; the redirect above is already staged).
        log::info!(
            "co-op saves: redirecting {} -> {} ({api})",
            crate::privacy::path(&path),
            crate::privacy::path(&coop)
        );
    }
}

/// Scan a wide (UTF-16) C string for its NUL terminator, up to `cap` units. Returns the length in
/// units (excluding the NUL), or `None` if no NUL is found within `cap`. Assumes `ptr` is a valid,
/// 2-byte-aligned, NUL-terminated wide string (the contract of any real `LPCWSTR` `CreateFileW`
/// caller); the `cap` bound keeps even a malformed pointer from running away.
unsafe fn wide_len(ptr: *const u16, cap: usize) -> Option<usize> {
    (0..cap).find(|&i| unsafe { *ptr.add(i) } == 0)
}
