//! MinGW builds (`x86_64-pc-windows-gnu`, upstream's cross-compile from Linux): statically link the
//! mingw C++/GCC runtime, so the cdylib is self-contained — no `libstdc++-6.dll` dependency that the
//! game's Wine prefix lacks (LoadLibrary would fail). hudhook's imgui-sys is C++ and is always
//! compiled in, so this applies to every MinGW build. Requires `CXXSTDLIB=""` (set in
//! `.cargo/config.toml`) so imgui-sys doesn't emit a competing *dynamic* `stdc++` link that rustc
//! would force `-Bdynamic`, defeating a static one.
//!
//! MSVC builds (`x86_64-pc-windows-msvc`, this fork's Windows build) need none of it: the static
//! C/C++ runtime comes from `-C target-feature=+crt-static` in `.cargo/config.toml`.

use std::path::{Path, PathBuf};

fn main() {
    // The link recipe below depends only on this file (and the mingw toolchain, which Cargo can't
    // track). The build id is different: `emit_build_id` names every source the DLL is built from as
    // a re-run trigger, on purpose, so an edit re-stamps the id (such an edit recompiles the crate
    // anyway, so this costs nothing extra).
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

/// The folders whose every file is built into the DLL, relative to the repo root.
const INPUT_DIRS: [&str; 6] = [
    "crates/unseamless-coop/src",
    "crates/unseamless-coop/assets",
    "crates/unseamless-core/src",
    "crates/render-tune/src",
    "crates/cpu-sampler/src",
    "crates/offline-kit/src",
];
/// The single files that decide what is built, relative to the repo root.
const INPUT_FILES: [&str; 10] = [
    "crates/unseamless-coop/build.rs",
    "crates/unseamless-coop/Cargo.toml",
    "crates/unseamless-core/Cargo.toml",
    "crates/render-tune/Cargo.toml",
    "crates/cpu-sampler/Cargo.toml",
    "crates/offline-kit/Cargo.toml",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo/config.toml",
];

/// Bake the build's identity into the cdylib as two compile-time env values:
///
/// - `UNSEAMLESS_BUILD_ID` = `<sha7>[-dirty]-<src8>` (read via `env!` in `logger.rs`, `overlay.rs`,
///   `diag.rs` and `build_info.rs`): the checked-out commit, whether the build inputs differ from it,
///   and a hash of the build inputs themselves. It lands in every log header, so a friend's log names
///   the sources its DLL was built from; two builds from different sources never print the same id.
/// - `UNSEAMLESS_RELEASE` = the release number `scripts/win/publish.ps1` hands over in
///   `UNSEAMLESS_RELEASE_SERIAL` for the one build it signs, else `dev`. `unseamless_release pack` reads it
///   back out of the built DLL and refuses a DLL stamped with another number.
///
/// The exact-bytes identity is not here: the DLL hashes its own file when it loads (`build_info.rs`).
///
/// `<src8>` is FNV-1a 64 over every build input (`INPUT_DIRS`, walked, and `INPUT_FILES`), folded to
/// 32 bits. The same inputs are the re-run triggers and the scope of the `-dirty` check, so every change
/// that can alter the id also re-runs this script. The feature `profile-session` changes `<src8>` too. Falls back to `nogit` / `nohash00` (with a warning)
/// when git or an input is unavailable, so `env!` always resolves and the build goes on.
fn emit_build_id() {
    // Not canonicalized: that gives a `\\?\` path on Windows, which git and cargo's change tracking
    // handle badly.
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("..").join("..");

    let src8 = match hash_inputs(&root) {
        Ok(h) => format!("{:08x}", (h >> 32) ^ (h & 0xffff_ffff)),
        Err(what) => {
            println!("cargo:warning=build id: {what} cannot be read; the source hash is nohash00");
            "nohash00".to_string()
        }
    };

    // Re-run when a build input changes (cargo watches every file under a folder named here).
    for path in INPUT_DIRS.iter().chain(INPUT_FILES.iter()) {
        let full = root.join(path);
        if full.exists() {
            println!("cargo:rerun-if-changed={}", full.display());
        }
    }
    // Re-run when the checked-out commit moves. Only paths that exist: cargo re-runs a script on every
    // build for a trigger it cannot find. The index is not one of them (`git status` itself rewrites it).
    for path in git_triggers(&root) {
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    let sha = run_git(&root, &["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "nogit".into());
    let mut status = vec!["status", "--porcelain", "--untracked-files=all", "--"];
    status.extend(INPUT_DIRS);
    status.extend(INPUT_FILES);
    let dirty = run_git(&root, &status).map(|s| !s.trim().is_empty()).unwrap_or(false);
    let build_id = if dirty { format!("{sha}-dirty-{src8}") } else { format!("{sha}-{src8}") };
    println!("cargo:rustc-env=UNSEAMLESS_BUILD_ID={build_id}");

    println!("cargo:rerun-if-env-changed=UNSEAMLESS_RELEASE_SERIAL");
    let release = std::env::var("UNSEAMLESS_RELEASE_SERIAL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| (1..=18).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse::<u64>().ok())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "dev".into());
    println!("cargo:rustc-env=UNSEAMLESS_RELEASE={release}");
}

/// FNV-1a 64 over the build inputs: for each file, in byte order of its repo-relative `/` path, the
/// path, a 0 byte, the length (u64, little-endian) and the bytes as they are on disk. `Err` names the
/// first input that could not be read.
fn hash_inputs(root: &Path) -> Result<u64, String> {
    let mut files: Vec<String> = Vec::new();
    for dir in INPUT_DIRS {
        walk(root, dir, &mut files)?;
    }
    files.extend(INPUT_FILES.iter().map(|f| f.to_string()));
    files.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for rel in &files {
        let bytes = std::fs::read(root.join(rel)).map_err(|_| rel.clone())?;
        feed(rel.as_bytes());
        feed(&[0]);
        feed(&(bytes.len() as u64).to_le_bytes());
        feed(&bytes);
    }
    // The same sources with the profiling session in them are another build (cargo re-runs a script when features change).
    if std::env::var_os("CARGO_FEATURE_PROFILE_SESSION").is_some() {
        feed(b"profile-session");
    }
    Ok(h)
}

/// Every regular file under `root/dir`, as repo-relative `/` paths.
fn walk(root: &Path, dir: &str, out: &mut Vec<String>) -> Result<(), String> {
    for entry in std::fs::read_dir(root.join(dir)).map_err(|_| dir.to_string())? {
        let entry = entry.map_err(|_| dir.to_string())?;
        let rel = format!("{dir}/{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type().map_err(|_| rel.clone())?;
        if kind.is_dir() {
            walk(root, &rel, out)?;
        } else if kind.is_file() {
            out.push(rel);
        }
    }
    Ok(())
}

/// The git files that change when the checked-out commit does: `HEAD` and its log in this work tree's
/// git dir, and in the common dir `packed-refs` and the branch `HEAD` names. Empty when git is not there.
fn git_triggers(root: &Path) -> Vec<PathBuf> {
    let (Some(git_dir), Some(common)) =
        (run_git(root, &["rev-parse", "--absolute-git-dir"]), run_git(root, &["rev-parse", "--git-common-dir"]))
    else {
        return Vec::new();
    };
    if git_dir.is_empty() || common.is_empty() {
        return Vec::new();
    }
    let git_dir = PathBuf::from(git_dir);
    // The common dir may come back relative to where git ran (the repo root).
    let common = if Path::new(&common).is_absolute() { PathBuf::from(common) } else { root.join(common) };
    let mut out = vec![git_dir.join("HEAD"), git_dir.join("logs").join("HEAD"), common.join("packed-refs")];
    if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD"))
        && let Some(name) = head.lines().next().and_then(|l| l.strip_prefix("ref: "))
        && !name.trim().is_empty()
    {
        out.push(common.join(name.trim()));
    }
    out
}

/// Run a git subcommand in the repo root, returning trimmed stdout on success, `None` on any failure
/// (git missing, not a repo, non-zero exit) so callers degrade to a sentinel instead of failing the build.
fn run_git(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").args(args).current_dir(root).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
