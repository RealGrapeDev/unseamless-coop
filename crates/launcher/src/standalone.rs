//! unseamless-coop **standalone** launcher (`unseamless_launcher.exe`).
//!
//! The drop-in launcher (`main.rs`, shipped as `start_protected_game.exe`) needs the mod's files
//! copied into the game folder, where it replaces the game's own bootstrapper. This one changes
//! nothing there: it lives in its own folder next to `unseamless_coop.dll`, finds the game where
//! Steam installed it, starts `eldenring.exe` directly (which skips EasyAntiCheat) and loads the
//! DLL into it before the game's own code runs. Other mods' launchers, and the plain game, keep
//! working because nothing of ours sits in the game folder.
//!
//! What it does, in order:
//! 1. finds the game: `--game <path to eldenring.exe>`, else the first line of
//!    `unseamless-coop/game_path.txt` next to this exe, else Steam's library folders;
//! 2. refuses a game version this build was not made for (the mod hooks version-specific
//!    addresses) and refuses to start a second copy of the game;
//! 3. starts the game suspended, with the same context the drop-in launcher sets (the launch
//!    marker our DLL insists on, and the Steam app id);
//! 4. loads `unseamless_coop.dll` into it with a remote `LoadLibraryW` call (through a small stub
//!    of ours that brings back the Windows error when the load fails), and only then lets
//!    the game run. If the DLL cannot be loaded the game is closed again, never left running
//!    unmodded behind a co-op launcher;
//! 5. waits for the game to exit, then sends the session's logs to the group's Discord channel
//!    when `unseamless-coop/log_webhook.txt` is there (`logsend.rs`; `--send-test-log` tests it).
//!
//! Before the game-version check it updates itself and the DLL from the latest signed release, when this
//! build carries a release key (`update.rs`; `--no-update` skips it, `--update-only` updates and exits). A failed or unreachable
//! update never stops the start: the installed build runs.
//!
//! `--check` stops after step 2: it finds the game, checks its version and that it is not running,
//! writes what it found to the log and exits without starting anything. Exit code 0 means a start
//! would go ahead; a failed check exits 1 with the reason in the log and shows no message box.
//!
//! Every step is appended to `unseamless-coop/launcher.log` next to this exe. The mod keeps its
//! config and logs in that same `unseamless-coop/` folder, because it anchors them to the DLL's
//! own directory.
//!
//! Windows-only; nothing here is host-testable beyond the two pure helpers at the bottom.
#![windows_subsystem = "windows"]

#[allow(dead_code)] // shared with the release tool, which uses the signing half
mod crypto;
mod logsend;
#[allow(dead_code)] // shared with the release tool
mod update;

use std::ffi::{OsStr, OsString, c_void};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use unseamless_core::LAUNCH_MARKER;
use unseamless_core::scrub::{self, Hits, Scrubber, Tags};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS, PAGE_READWRITE,
    VirtualAllocEx, VirtualFreeEx, VirtualProtectEx,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, CreateRemoteThread, GetExitCodeProcess, GetExitCodeThread, INFINITE,
    PROCESS_INFORMATION, ResumeThread, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, PCWSTR, PWSTR, s, w};

/// ELDEN RING's Steam app id.
const STEAM_APP_ID: &str = "1245620";
const GAME_EXE: &str = "eldenring.exe";
const MOD_DLL: &str = "unseamless_coop.dll";
/// The game version this build's addresses are for (docs/PORT-2.7.2.0.md). Any other executable
/// is refused: the mod's byte guards would stop most hooks anyway, but there is no reason to load
/// version-specific code into a game it was not made for.
const SUPPORTED_GAME_VERSION: [u16; 4] = update::GAME_VERSION;
/// How long the DLL load may take. It includes the game process's own start-up (its imports are
/// loaded on the thread that runs first, which is ours).
const LOAD_TIMEOUT_MS: u32 = 120_000;

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let (game_arg, forwarded) = split_args(&args);
    let check_only = forwarded.iter().any(|a| a == "--check");
    let no_update = forwarded.iter().any(|a| a == "--no-update");
    // Update, then exit without starting the game (tests, and a friend's "just update" shortcut).
    let update_only = forwarded.iter().any(|a| a == "--update-only");
    // Post the launcher log to the log channel as a test, then exit (no game).
    let send_test_log = forwarded.iter().any(|a| a == "--send-test-log");
    // Set by a launcher that has just replaced itself and started this one: no second check.
    let just_updated = forwarded.iter().any(|a| a == "--updated");
    // A second copy of the game on this PC (a local two-player test: the second Steam account runs
    // in a sandbox, so its game is separate from the first). Without it, a running game is refused.
    let second_copy = forwarded.iter().any(|a| a == "--second-copy");
    let forwarded: Vec<OsString> = forwarded
        .into_iter()
        .filter(|a| {
            a != "--check" && a != "--no-update" && a != "--updated" && a != "--update-only" && a != "--send-test-log"
                && a != "--second-copy"
        })
        .collect();
    // A check must never wait on a message box: its failures go to the log and the exit code.
    QUIET.store(check_only, Ordering::Relaxed);

    let dir = match std::env::current_exe().ok().and_then(|p| p.parent().map(ToOwned::to_owned)) {
        Some(d) => d,
        None => return fail(None, "Could not determine the launcher's own location."),
    };
    let log = Log::open(&dir);
    log.line(&format!(
        "launcher start{} (build for ELDEN RING {})",
        if check_only { ", check only" } else { "" },
        version_text(SUPPORTED_GAME_VERSION)
    ));

    let dll = dir.join(MOD_DLL);
    if !dll.is_file() {
        return fail(Some(&log), &format!("{MOD_DLL} was not found next to the launcher:\n{}", dll.display()));
    }
    let game = match game_arg.map(PathBuf::from).or_else(|| saved_game_path(&dir)).or_else(steam_game_path) {
        Some(g) if g.is_file() => g,
        Some(g) => return fail(Some(&log), &format!("The game was not found at:\n{}", g.display())),
        None => {
            return fail(
                Some(&log),
                "ELDEN RING was not found in your Steam libraries.\n\nStart this launcher with\n  \
                 --game \"<path>\\ELDEN RING\\Game\\eldenring.exe\"\nor put that path on the first line \
                 of unseamless-coop\\game_path.txt next to the launcher.",
            );
        }
    };
    log.line(&format!("game: {}", game.display()));

    if second_copy {
        log.line("second copy: a game already running on this PC is allowed (local two-player test)");
    } else if process_running(GAME_EXE) {
        return fail(Some(&log), "ELDEN RING is already running. Close it first, then start the launcher again.");
    }
    let game_version = file_version(&game);

    // Self-update (see update.rs), BEFORE the game-version check: after a game patch, this is how
    // the build made for the new version arrives. Never a reason not to play.
    let own_exe = std::env::current_exe().unwrap_or_else(|_| dir.join(update::LAUNCHER));
    update::clean_old(&own_exe);
    if !check_only && !no_update && !just_updated {
        match update::check_and_apply(&dir, &own_exe, game_version, &|line| log.line(line)) {
            Ok(update::Outcome::NotConfigured) => log.line("update: off (this build has no release key)"),
            Ok(update::Outcome::Unreachable(why)) => log.line(&format!("update: no release reachable ({why}); starting the installed build")),
            Ok(update::Outcome::UpToDate(label)) => log.line(&format!("update: up to date ({label})")),
            Ok(update::Outcome::WrongGame(why)) => log.line(&format!("update: not installed, {why}")),
            Ok(update::Outcome::Updated { label, relaunch, notes }) => {
                for note in &notes {
                    log.line(&format!("update: {note}"));
                }
                log.line(&format!("update: now on {label}"));
                if relaunch {
                    // The launcher itself was replaced: hand over to the new one, which starts the game.
                    let mut command = std::process::Command::new(&own_exe);
                    command.args(&args).arg("--updated");
                    match command.spawn() {
                        Ok(_) => {
                            log.line("update: started the new launcher");
                            return;
                        }
                        Err(e) => log.line(&format!("update: could not start the new launcher ({e}); this one carries on")),
                    }
                }
            }
            Err(why) => log.line(&format!("update FAILED: {why}; starting the installed build")),
        }
    }

    match game_version {
        Some(v) if v == SUPPORTED_GAME_VERSION => {}
        Some(v) => {
            return fail(
                Some(&log),
                &format!(
                    "This build of unseamless-coop is for ELDEN RING {}, but the game is version {}.

                     The game was not started. The launcher installs a build for your game version by                      itself as soon as one is published: start it again later.",
                    version_text(SUPPORTED_GAME_VERSION),
                    version_text(v)
                ),
            );
        }
        None => return fail(Some(&log), "Could not read the game's version. The game was not started."),
    }

    if check_only {
        log.line("check only: everything is in place; the game was not started");
        return;
    }
    if update_only {
        log.line("update only: the game was not started");
        return;
    }
    if send_test_log {
        let name = logsend::webhook(&dir).map(|(_, n)| n).unwrap_or_default();
        let test = logsend::Session { game_pid: 0, exit_code: 0, ran_for: std::time::Duration::ZERO, label: format!("{name} (test message, no game started)") };
        match logsend::send(&dir, &test, &|line| log.line(line)) {
            Ok(what) => log.line(&format!("log send test: {what}")),
            Err(why) => log.line(&format!("log send test FAILED: {why}")),
        }
        return;
    }

    // The same context the drop-in launcher sets; the game inherits our environment.
    // SAFETY: this process is single-threaded here (no other thread reads the environment).
    unsafe {
        std::env::set_var(LAUNCH_MARKER, "1");
        std::env::set_var("SteamAppId", STEAM_APP_ID);
        std::env::set_var("SteamGameId", STEAM_APP_ID);
    }

    let game_dir = game.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut command_line = wide(&command_line(&game, &forwarded));
    let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: all pointers outlive the call; `command_line` is a mutable NUL-terminated buffer as
    // CreateProcessW requires.
    let created = unsafe {
        CreateProcessW(
            &HSTRING::from(game.as_os_str()),
            Some(PWSTR(command_line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_SUSPENDED,
            None,
            &HSTRING::from(game_dir.as_os_str()),
            &startup,
            &mut process,
        )
    };
    if let Err(e) = created {
        return fail(Some(&log), &format!("Failed to start {GAME_EXE}:\n{e}"));
    }
    log.line(&format!("game process {} created suspended", process.dwProcessId));

    if let Err(why) = load_dll(&process, &dll, &log) {
        // SAFETY: the handle is the process we just created.
        unsafe {
            let _ = TerminateProcess(process.hProcess, 1);
        }
        close(process.hThread);
        close(process.hProcess);
        return fail(
            Some(&log),
            &format!("Could not load {MOD_DLL} into the game ({why}).\n\nThe game was closed again."),
        );
    }

    // SAFETY: the thread handle is the new process's main thread.
    unsafe {
        ResumeThread(process.hThread);
    }
    log.line("mod loaded; game running");
    let started = std::time::Instant::now();
    let mut exit_code = 0u32;
    // SAFETY: waiting on our own child's handle, then reading its exit code.
    unsafe {
        WaitForSingleObject(process.hProcess, INFINITE);
        let _ = GetExitCodeProcess(process.hProcess, &mut exit_code);
    }
    log.line(&format!("game exited (exit code {exit_code:#x}) after {} s", started.elapsed().as_secs()));
    close(process.hThread);
    close(process.hProcess);

    // Send this session's logs to the group's log channel, when one is set up (logsend.rs).
    if let Some((_, name)) = logsend::webhook(&dir) {
        let session = logsend::Session { game_pid: process.dwProcessId, exit_code, ran_for: started.elapsed(), label: name };
        match logsend::send(&dir, &session, &|line| log.line(line)) {
            Ok(what) => log.line(&format!("logs: {what} to the log channel")),
            Err(why) => log.line(&format!("logs: not sent ({why})")),
        }
    }
}

/// The loader stub copied into the game: `LoadLibraryW(path)`, returning 0 when the module loaded
/// and the Win32 error otherwise (`0xFFFF_FFFF` when the loader gave none). A bare `LoadLibraryW`
/// thread can only hand back the low half of the module address, which says nothing about why a
/// load failed. Our own code (not the game's): position-independent x64, both call targets patched
/// in at [`STUB_LOAD`] and [`STUB_ERROR`].
///
/// ```text
///  0  sub  rsp, 0x28            ; shadow space, stack aligned for the calls
///  4  mov  rax, <LoadLibraryW>  ; rcx already holds the thread parameter: the path
/// 14  call rax
/// 16  test rax, rax
/// 19  jz   28
/// 21  xor  eax, eax             ; loaded: return 0
/// 23  add  rsp, 0x28
/// 27  ret
/// 28  mov  rax, <GetLastError>
/// 38  call rax
/// 40  test eax, eax
/// 42  jnz  49
/// 44  mov  eax, 0xFFFFFFFF      ; failed without an error code
/// 49  add  rsp, 0x28
/// 53  ret
/// ```
const LOAD_STUB: [u8; 54] = [
    0x48, 0x83, 0xEC, 0x28, 0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xD0, 0x48, 0x85, 0xC0, 0x74, 0x07, 0x31,
    0xC0, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xD0, 0x85, 0xC0, 0x75, 0x05,
    0xB8, 0xFF, 0xFF, 0xFF, 0xFF, 0x48, 0x83, 0xC4, 0x28, 0xC3,
];
const STUB_LOAD: usize = 6;
const STUB_ERROR: usize = 30;
/// The path sits after the stub in the same remote block, at this offset.
const STUB_PATH: usize = 64;

/// Load `dll` into the suspended `process` by running [`LOAD_STUB`] on a thread of its own there.
/// `Ok` when `LoadLibraryW` returned a handle; an `Err` says why not, in plain words.
fn load_dll(process: &PROCESS_INFORMATION, dll: &Path, log: &Log) -> Result<(), String> {
    let path = wide(dll.as_os_str());
    // SAFETY: plain Win32 calls on the process we created; every result is checked, and the remote
    // block is freed again unless the process is already gone.
    unsafe {
        // kernel32 sits at the same address in every process of a boot session, so the addresses
        // of its functions here are their addresses there.
        let kernel32 = GetModuleHandleW(w!("kernel32.dll")).map_err(|e| format!("kernel32: {e}"))?;
        let load_library =
            GetProcAddress(kernel32, s!("LoadLibraryW")).ok_or_else(|| "LoadLibraryW not found".to_string())?;
        let get_last_error =
            GetProcAddress(kernel32, s!("GetLastError")).ok_or_else(|| "GetLastError not found".to_string())?;
        let mut block = vec![0u8; STUB_PATH + path.len() * size_of::<u16>()];
        block[..LOAD_STUB.len()].copy_from_slice(&LOAD_STUB);
        block[STUB_LOAD..STUB_LOAD + 8].copy_from_slice(&(load_library as usize).to_le_bytes());
        block[STUB_ERROR..STUB_ERROR + 8].copy_from_slice(&(get_last_error as usize).to_le_bytes());
        for (i, unit) in path.iter().enumerate() {
            block[STUB_PATH + i * 2..STUB_PATH + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let bytes = block.len();

        let remote = VirtualAllocEx(process.hProcess, None, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            return Err(format!("allocating in the game failed: {}", windows::core::Error::from_thread()));
        }
        let outcome = (|| {
            WriteProcessMemory(process.hProcess, remote, block.as_ptr().cast(), bytes, None)
                .map_err(|e| format!("writing the loader failed: {e}"))?;
            // Written while writable, run while not: never writable and executable at once.
            let mut old = PAGE_PROTECTION_FLAGS(0);
            VirtualProtectEx(process.hProcess, remote, bytes, PAGE_EXECUTE_READ, &mut old)
                .map_err(|e| format!("making the loader runnable failed: {e}"))?;
            let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(remote);
            let remote_path = (remote as usize + STUB_PATH) as *const c_void;
            let thread = CreateRemoteThread(process.hProcess, None, 0, Some(start), Some(remote_path), 0, None)
                .map_err(|e| format!("starting the load failed: {e}"))?;
            let waited = WaitForSingleObject(thread, LOAD_TIMEOUT_MS);
            let mut code = 0u32;
            let exited = GetExitCodeThread(thread, &mut code);
            close(thread);
            if waited != WAIT_OBJECT_0 {
                return Err("the load did not finish in time".to_string());
            }
            exited.map_err(|e| format!("reading the load result failed: {e}"))?;
            Ok(code)
        })();
        // Did the game process survive the attempt? A module that ends the process from its own
        // start-up code looks like a failed load otherwise.
        let mut exit_code = 0u32;
        if WaitForSingleObject(process.hProcess, 0) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(process.hProcess, &mut exit_code);
            log.line(&format!("the game process ended during the load, exit code {exit_code:#x}"));
            return Err(format!("the game process ended by itself during the load (exit code {exit_code:#x})"));
        }
        let _ = VirtualFreeEx(process.hProcess, remote, 0, MEM_RELEASE);
        let code = outcome?;
        log.line(&format!("loader returned {code}: {}", load_error_text(code)));
        if code != 0 {
            return Err(format!("Windows error {code}: {}", load_error_text(code)));
        }
        // The stub's 0 means `LoadLibraryW` returned a module handle: that is the proof. A module
        // listing of a process whose main thread has not run yet can miss modules (first live start,
        // 2026-11-30: the mod was loaded and logging, the listing did not show it), so it is only
        // logged, never a reason to stop.
        if !module_loaded(process.dwProcessId, MOD_DLL) {
            log.line("note: the module listing does not show the mod yet (normal before the game's main thread runs)");
        }
        Ok(())
    }
}

/// What a `LoadLibraryW` error usually means, in plain words.
fn load_error_text(code: u32) -> &'static str {
    match code {
        0 => "loaded",
        5 => "access denied (security software may have blocked it)",
        8 | 14 => "out of memory",
        126 => "a DLL it depends on was not found",
        127 => "a function it needs is missing from another DLL",
        193 => "not a valid 64-bit DLL",
        998 => "invalid access to memory while loading",
        1114 => "its start-up routine failed",
        1455 => "the paging file is too small",
        0xFFFF_FFFF => "failed without an error code",
        _ => "see the Windows system error codes",
    }
}

// ---- finding the game -------------------------------------------------------------------------

/// `--game <path>` (or `--game=<path>`) is ours; everything else is forwarded to the game (bar
/// `--check`, which `main` takes out).
fn split_args(args: &[OsString]) -> (Option<OsString>, Vec<OsString>) {
    let mut game = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let text = a.to_string_lossy();
        if text == "--game" {
            game = it.next().cloned();
        } else if let Some(p) = text.strip_prefix("--game=") {
            game = Some(OsString::from(p));
        } else {
            rest.push(a.clone());
        }
    }
    (game, rest)
}

/// The first non-empty line of `unseamless-coop/game_path.txt`, if the file exists.
fn saved_game_path(dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join("unseamless-coop").join("game_path.txt")).ok()?;
    let line = text.lines().map(|l| l.trim().trim_matches('"')).find(|l| !l.is_empty())?;
    Some(PathBuf::from(line))
}

/// The game in one of Steam's library folders (`libraryfolders.vdf`), Steam's own folder first.
fn steam_game_path() -> Option<PathBuf> {
    // Steam stores its own path with forward slashes ("c:/program files (x86)/steam").
    let steam = registry_string(w!("Software\\Valve\\Steam"), w!("SteamPath"))?;
    let steam = PathBuf::from(steam.to_string_lossy().replace('/', "\\"));
    let mut libraries = vec![steam.clone()];
    if let Ok(vdf) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
        libraries.extend(library_paths(&vdf).into_iter().map(PathBuf::from));
    }
    libraries
        .into_iter()
        .map(|l| l.join("steamapps").join("common").join("ELDEN RING").join("Game").join(GAME_EXE))
        .find(|p| p.is_file())
}

/// The `"path"` values of a `libraryfolders.vdf` (backslashes are doubled in the file).
fn library_paths(vdf: &str) -> Vec<String> {
    vdf.lines()
        .filter_map(|line| {
            let mut quoted = line.split('"').skip(1).step_by(2);
            (quoted.next()? == "path").then(|| quoted.next().map(|p| p.replace("\\\\", "\\")))?
        })
        .collect()
}

fn registry_string(key: PCWSTR, value: PCWSTR) -> Option<OsString> {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * size_of::<u16>()) as u32;
    // SAFETY: `buf`/`size` describe a valid writable buffer; RRF_RT_REG_SZ guarantees a
    // NUL-terminated string on success.
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    if status.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(OsString::from_wide(&buf[..len]))
}

// ---- checks -----------------------------------------------------------------------------------

/// The file version from the executable's version resource (`2.7.2.0` -> `[2, 7, 2, 0]`).
fn file_version(path: &Path) -> Option<[u16; 4]> {
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: the buffer is sized by the size call; VerQueryValueW returns a pointer into it that
    // is read before the buffer is dropped.
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut info: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut info, &mut len).as_bool()
            || info.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let fixed = &*(info as *const VS_FIXEDFILEINFO);
        Some([
            (fixed.dwFileVersionMS >> 16) as u16,
            fixed.dwFileVersionMS as u16,
            (fixed.dwFileVersionLS >> 16) as u16,
            fixed.dwFileVersionLS as u16,
        ])
    }
}

use update::version_text;

/// Is a process with this executable name running?
fn process_running(exe: &str) -> bool {
    // SAFETY: a ToolHelp snapshot walk with a correctly sized entry; the handle is closed.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if wide_name(&entry.szExeFile).eq_ignore_ascii_case(exe) {
                found = true;
                break;
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        close(snapshot);
        found
    }
}

/// Is a module with this file name loaded in process `pid`?
fn module_loaded(pid: u32, module: &str) -> bool {
    // SAFETY: as `process_running`.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) else {
            return false;
        };
        let mut entry = MODULEENTRY32W { dwSize: size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Module32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if wide_name(&entry.szModule).eq_ignore_ascii_case(module) {
                found = true;
                break;
            }
            more = Module32NextW(snapshot, &mut entry).is_ok();
        }
        close(snapshot);
        found
    }
}

// ---- small helpers ----------------------------------------------------------------------------

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_name(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The game's command line: its own path quoted, then the forwarded arguments (quoted when they
/// hold a space; game arguments carry no embedded quotes).
fn command_line(game: &Path, forwarded: &[OsString]) -> OsString {
    let mut line = OsString::from("\"");
    line.push(game.as_os_str());
    line.push("\"");
    for a in forwarded {
        line.push(" ");
        if a.to_string_lossy().contains(' ') {
            line.push("\"");
            line.push(a);
            line.push("\"");
        } else {
            line.push(a);
        }
    }
    line
}

fn close(handle: HANDLE) {
    // SAFETY: closing a handle we own; a failure here changes nothing we can act on.
    unsafe {
        let _ = CloseHandle(handle);
    }
}

/// Append-only step log in `unseamless-coop/launcher.log` (best effort: a launcher that cannot
/// write its log still launches).
///
/// Every line passes the privacy scrub before it is written (the file is sent to the group's log
/// channel): this PC's profile folders, any user folder shape, a secret-named value. The launcher has
/// no key for player tags here (the log opens before the update that can change the co-op password),
/// so it never prints one: an id becomes `<steam-id>`. A line the scrub cannot handle costs that line.
struct Log {
    path: Option<PathBuf>,
    scrub: Scrubber,
}

impl Log {
    fn open(dir: &Path) -> Self {
        let folder = dir.join("unseamless-coop");
        Self {
            path: std::fs::create_dir_all(&folder).ok().map(|()| folder.join("launcher.log")),
            scrub: Scrubber::from_env(Tags::Mask),
        }
    }

    fn line(&self, text: &str) {
        let Some(path) = &self.path else { return };
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let text = scrub::contained_text(&self.scrub, text, &mut Hits::default());
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "[{secs}] {text}");
        }
    }
}

/// Set for `--check`: failures are logged and returned as the exit code, with no message box.
static QUIET: AtomicBool = AtomicBool::new(false);

/// Surface an error to the user. The launcher has no console (windows subsystem), so use a message
/// box (and the log), then exit non-zero.
fn fail(log: Option<&Log>, message: &str) {
    if let Some(log) = log {
        log.line(&format!("FAILED: {}", message.replace('\n', " ")));
    }
    if !QUIET.load(Ordering::Relaxed) {
        let text = HSTRING::from(message);
        // SAFETY: a plain message box with owned strings.
        unsafe {
            let _ = MessageBoxW(None, &text, w!("unseamless-coop launcher"), MB_OK | MB_ICONERROR);
        }
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_paths_are_read_from_the_vdf() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"G:\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(library_paths(vdf), vec!["C:\\Program Files (x86)\\Steam", "G:\\SteamLibrary"]);
    }

    #[test]
    fn the_loader_stub_is_patched_at_its_two_address_slots() {
        // Each address slot is the 8-byte immediate of a `mov rax, imm64` (48 B8), followed by
        // `call rax` (FF D0); the two jumps land on the instructions the listing names.
        for slot in [STUB_LOAD, STUB_ERROR] {
            assert_eq!(LOAD_STUB[slot - 2..slot], [0x48, 0xB8]);
            assert_eq!(LOAD_STUB[slot..slot + 8], [0; 8]);
            assert_eq!(LOAD_STUB[slot + 8..slot + 10], [0xFF, 0xD0]);
        }
        assert_eq!(LOAD_STUB[19..21], [0x74, 28 - 21]);
        assert_eq!(LOAD_STUB[42..44], [0x75, 49 - 44]);
        assert_eq!(LOAD_STUB[27], 0xC3);
        assert_eq!(LOAD_STUB[53], 0xC3);
        assert!(STUB_PATH >= LOAD_STUB.len());
    }

    #[test]
    fn the_game_flag_is_ours_and_the_rest_is_forwarded() {
        let args: Vec<OsString> = ["-x", "--game", "C:\\g\\eldenring.exe", "--y=1"].iter().map(OsString::from).collect();
        let (game, rest) = split_args(&args);
        assert_eq!(game, Some(OsString::from("C:\\g\\eldenring.exe")));
        assert_eq!(rest, vec![OsString::from("-x"), OsString::from("--y=1")]);
        let (game, rest) = split_args(&[OsString::from("--game=D:\\e.exe")]);
        assert_eq!(game, Some(OsString::from("D:\\e.exe")));
        assert!(rest.is_empty());
    }

    #[test]
    fn the_command_line_quotes_the_game_and_spaced_arguments() {
        let line = command_line(Path::new("C:\\a b\\eldenring.exe"), &[OsString::from("-k"), OsString::from("a b")]);
        assert_eq!(line, OsString::from("\"C:\\a b\\eldenring.exe\" -k \"a b\""));
    }
}
