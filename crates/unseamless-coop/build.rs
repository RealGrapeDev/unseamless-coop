//! MinGW builds (`x86_64-pc-windows-gnu`, upstream's cross-compile from Linux): statically link the
//! mingw C++/GCC runtime, so the cdylib is self-contained — no `libstdc++-6.dll` dependency that the
//! game's Wine prefix lacks (LoadLibrary would fail). hudhook's imgui-sys is C++ and is always
//! compiled in, so this applies to every MinGW build. Requires `CXXSTDLIB=""` (set in
//! `.cargo/config.toml`) so imgui-sys doesn't emit a competing *dynamic* `stdc++` link that rustc
//! would force `-Bdynamic`, defeating a static one.
//!
//! MSVC builds (`x86_64-pc-windows-msvc`, this fork's Windows build) need none of it: the static
//! C/C++ runtime comes from `-C target-feature=+crt-static` in `.cargo/config.toml`.

fn main() {
    // This recipe depends only on this file (and the mingw toolchain, which Cargo can't track);
    // pin the rerun to it so an unrelated source change doesn't needlessly relink.
    println!("cargo:rerun-if-changed=build.rs");

    emit_build_id();

    match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("gnu") => link_mingw_runtime(),
        // MSVC's linker warns (LNK4104) that the COM entry points a `dinput8.dll` exports
        // (`DllCanUnloadNow`, `DllGetClassObject`, `DllRegisterServer`, `DllUnregisterServer`)
        // "should be PRIVATE", i.e. left out of an import library. Nothing links against our proxy,
        // and the real dinput8 exports them the same way, so the warning is noise.
        Ok("msvc") => {
            println!("cargo:rustc-link-arg-cdylib=/IGNORE:4104");
            delay_load_graphics();
        }
        _ => {}
    }
}

/// MSVC: bind the overlay's graphics imports on first use instead of at load.
///
/// hudhook imports a handful of functions from `dxgi.dll`, `d3d12.dll` and `d3dcompiler_47.dll`.
/// As ordinary imports they are bound when our DLL loads, by DLL *name*, inside the game process —
/// where another mod may already answer for one of those names (an upscaler or frame-generation
/// mod shipping a `dxgi.dll` in the game folder is the common case). If that binding fails, Windows
/// refuses to load our whole DLL (error 127, "procedure not found"): observed on the first
/// 2.7.2.0 start, with such a `DXGI.dll` present, although every function is exported on disk.
/// Delay-loaded, nothing graphics-related is bound until the overlay first calls it, so the mod
/// itself always loads; `overlay::graphics_imports_ready` checks the same functions by hand before
/// the overlay is started, because a delayed import that cannot be bound raises an exception at
/// the call instead of failing the load.
fn delay_load_graphics() {
    for dll in ["dxgi.dll", "d3d12.dll", "d3dcompiler_47.dll"] {
        println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:{dll}");
    }
    // The delay-load helper (`__delayLoadHelper2`) lives here.
    println!("cargo:rustc-link-arg-cdylib=delayimp.lib");
}

/// The MinGW static-runtime link recipe (see the module docs).
fn link_mingw_runtime() {
    // Link args land at the END of the command (after imgui-sys's `cimgui.a`), so the static runtime
    // archives that resolve its C++ symbols come after the objects that use them — the ld ordering
    // rule. `--start-group/--end-group` resolves the circular deps among the GCC runtime archives
    // (libstdc++ ↔ libgcc/libgcc_eh ↔ libwinpthread). `-l:libX.a` forces the static archive over the
    // shared import lib.
    for arg in [
        "-Wl,--start-group",
        "-l:libstdc++.a",
        "-l:libgcc.a",
        "-l:libgcc_eh.a",
        "-l:libwinpthread.a",
        // mingw runtime: defines `__mingwthr_key_dtor` (the TLS-key destructor), which libgcc's
        // *win32*-threads `gthr-win32.o` references. Local (posix-threads) mingw never pulls it, but
        // CI/Debian default to win32 threads — without this the static link fails there. Inside the
        // group because libgcc ↔ libmingw32 reference each other. Harmless under posix threads.
        "-lmingw32",
        "-Wl,--end-group",
        // System import libs the static C++/pthread runtime pulls (the CRT for sprintf et al., which
        // mingw maps onto the UCRT `api-ms-win-crt-*`; kernel32 for the semaphores/critical sections
        // libwinpthread uses). They must follow the group for ld's left-to-right resolution. rustc's
        // gnu target already links most of these, but repeating them here is what puts them *after*
        // the group. Extend this list if a mingw bump introduces a new unresolved external.
        "-lmsvcrt",
        "-lkernel32",
        "-ladvapi32",
        "-luser32",
    ] {
        println!("cargo:rustc-link-arg-cdylib={arg}");
    }
}

/// Bake a short build id — `<short-sha>` or `<short-sha>-dirty` — into the cdylib as the
/// `UNSEAMLESS_BUILD_ID` compile-time env (read via `env!` in `logger.rs` and `overlay.rs`). It
/// lands in every log header (always) and the overlay title/watermark (debug builds), so a
/// friend's log or screenshot names exactly which build they're running — the first thing to check
/// when "it didn't install right". This is *source* identity; the exact-bytes check is the
/// package-time sha256 in `scripts/rig.sh package`'s MANIFEST.
///
/// Re-derivation: `git rev-parse --short=7 HEAD` for the sha, `git status --porcelain` (non-empty
/// ⇒ uncommitted changes) for `-dirty`. Falls back to `nogit` when git/the repo is unavailable
/// (e.g. a source tarball build), so `env!` always resolves.
fn emit_build_id() {
    // Re-run when the checked-out commit moves. Unstaged edits don't touch these, so the dirty flag
    // can lag a plain rebuild; `rig.sh package` `touch`es build.rs to force a fresh stamp at package
    // time, which is the only build whose id we hand to someone else.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/index");

    let sha = run_git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "nogit".into());
    let dirty = run_git(&["status", "--porcelain"]).map(|s| !s.trim().is_empty()).unwrap_or(false);
    let build_id = if dirty { format!("{sha}-dirty") } else { sha };
    println!("cargo:rustc-env=UNSEAMLESS_BUILD_ID={build_id}");
}

/// Run a git subcommand, returning trimmed stdout on success, `None` on any failure (git missing,
/// not a repo, non-zero exit) so callers degrade to a sentinel instead of failing the build.
fn run_git(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
