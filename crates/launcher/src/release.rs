//! `unseamless_release`: sign builds for the launcher's self-update (run on the release owner's PC).
//!
//! ```text
//! unseamless_release key     create the release keys (once) and write their public halves to
//!                            crates/launcher/release-key.pub; rebuild afterwards
//! unseamless_release pack [--label TEXT] [--config FILE] [--out DIR] [--backup-key FILE]
//!                            sign the current release build: the files publish.ps1 pushes to the
//!                            fork's `updates` branch, and a first-install zip for a friend
//! unseamless_release scrub <in> (--out <dir> | --count) [--config FILE] [--no-tag-map]
//!                            make privacy-scrubbed copies of a folder of logs (`--out`), or only
//!                            count what the scrub would change (`--count`); see "Scrub" below
//! ```
//!
//! **Keys.** The main key is an ECDSA P-256 key persisted in the current user's Windows key store
//! (Microsoft Software Key Storage Provider, name [`KEY_NAME`]), created non-exportable: Windows signs
//! with it but never hands the private half out. The backup key is an ordinary P-256 key whose
//! private half `key` writes to `dist/release-backup-key.private.txt`: keep a copy somewhere safe
//! outside this PC (a password manager, a USB stick). Every launcher trusts both, so if the main key
//! is ever lost (a reinstalled Windows), `pack --backup-key <file>` still signs, and a release made
//! that way can hand friends a new key set (`trusted_keys`) without anyone sending a file.
//!
//! **Settings.** `dist/friend-settings.toml` (required, private) holds what friends' configs should
//! carry: `[set.<section>]` tables whose keys are set in their config (a key that holds a table, like
//! `debug.probes`, replaces the whole table), and a `[secret]` table (`session_password`,
//! `log_webhook`) sealed with the group's current co-op password (read from `--config`, the release
//! owner's own config) because releases are public. The log channel in `dist/discord-webhook.txt`
//! rides along sealed by default. Every release carries them; applying them again is a no-op. The
//! friend zip gets them applied directly. Its config starts as a copy of the owner's, so `pack`
//! refuses settings that would leave a friend with the owner's session-creating probes, with
//! anything but `auto_session = "join"`, or with a co-op password in the public plain settings
//! ([`check_friend_config`]).
//!
//! **The build's own stamp.** The DLL names the release it was built for (`build_info.rs` in the mod:
//! one literal, written by its build script from `UNSEAMLESS_RELEASE_SERIAL`). `pack` reads it out of the
//! built file and refuses a DLL stamped with another number, so a release description can never name a
//! build the file inside it does not say it is. The label's id comes from the same stamp, not from git.
//!
//! **Notices.** Every release and every friend folder carries `THIRD-PARTY-NOTICES.txt`, built here
//! from the cargo cache and the repo (`notices.rs`); a licence text that cannot be found stops `pack`.
//!
//! **The release gate.** `pack` refuses to sign a DLL or launcher that holds a user profile path (a
//! `<drive>:\Users\` shape, the builder's own profile folder, or the bare user name), in single-byte
//! text or UTF-16: such a file was built from the cargo home in the user profile, and every panic
//! message and C++ assert in it would name the builder. `publish.ps1` builds from a mirror of the
//! cargo registry outside the profile (docs/plans/2026-12-04/03-log-privacy.md). It also refuses a DLL with the
//! profiling session in it (cargo feature `profile-session`: [`no_profiling`]).
//!
//! **Scrub.** `scrub <in> --out <dir>` walks `<in>` and writes every `.log` and `.txt` file, passed
//! line by line through the privacy scrub (`unseamless_core::scrub`), to the same relative path under
//! `<dir>`, which must not exist; `.json` files are copied, everything else is left out and counted.
//! A file name that carries an old tag is renamed. Player tags are keyed with the co-op password of
//! `--config` (default: `run\unseamless-coop\unseamless_coop.toml`), so a player's tag in a scrubbed
//! old log equals that player's tag in every new log; without a password ids are masked. With a key,
//! and unless `--no-tag-map` is given, `<dir>.tag-map.txt` (beside the output, private) lists
//! `old tag -> new tag`. `<in>` is never modified and nothing is ever deleted. `scrub <in> --count`
//! writes nothing and prints what the scrub would change; exit code 0 when that is nothing, else 3.
//!
//! **Output** (in `dist/`, git-ignored): `release-<serial>/` (the files, `update.toml`,
//! `update.toml.sig`) and `friend-<serial>.zip` (the first install: it holds the co-op password and
//! the log channel, so it is private; after it, everything reaches friends through updates). Until
//! every check has passed, `pack` writes nothing.

#[allow(dead_code)] // the release tool uses only part of the launcher's modules
#[path = "crypto.rs"]
mod crypto;
#[path = "notices.rs"]
mod notices;
#[allow(dead_code)]
#[path = "update.rs"]
mod update;

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM, CERT_KEY_SPEC, MS_KEY_STORAGE_PROVIDER, NCRYPT_FLAGS,
    NCRYPT_HANDLE, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCryptCreatePersistedKey, NCryptExportKey,
    NCryptFinalizeKey, NCryptFreeObject, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSignHash,
};
use windows::core::w;

/// The main key's name in the current user's key store.
const KEY_NAME: windows::core::PCWSTR = w!("unseamless-coop-release");
const KEY_NAME_TEXT: &str = "unseamless-coop-release";
const BACKUP_FILE: &str = "release-backup-key.private.txt";

type Signer = Box<dyn Fn(&[u8]) -> Result<Vec<u8>, String>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("key") => cmd_key(),
        Some("pack") => cmd_pack(&args[1..]),
        Some("scrub") => match cmd_scrub(&args[1..]) {
            Ok(0) => Ok(()),
            // `scrub --count` found something: its own exit code, no error text.
            Ok(code) => std::process::exit(code),
            Err(e) => Err(e),
        },
        _ => Err(USAGE.to_string()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

const USAGE: &str = "usage: unseamless_release key | pack [--label TEXT] [--config FILE] [--out DIR] [--backup-key FILE] \
                     | scrub <in> (--out <dir> | --count) [--config FILE] [--no-tag-map]";

/// The repo, from where this tool is built: `<repo>/target/<triple>/release/`, or
/// `<repo>/target/publish/<triple>/release/` (the publish build has its own target folder).
fn repo_root() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let is_repo = |root: &Path| root.join("Cargo.toml").is_file() && root.join("crates").join("launcher").is_dir();
    repo_from(&exe, &is_repo).ok_or_else(|| {
        // The tool's own location is not printed: it lies under whoever built it.
        "cannot find the unseamless-coop repo from the tool's location (expected target\\<triple>\\release or \
         target\\publish\\<triple>\\release inside it)"
            .to_string()
    })
}

/// The first of the tool's fourth and fifth ancestors that is the repo (the pure path part of [`repo_root`]).
fn repo_from(exe: &Path, is_repo: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    [4, 5].into_iter().filter_map(|n| exe.ancestors().nth(n)).find(|root| is_repo(root)).map(Path::to_path_buf)
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

// ---- the main key (Windows key store) ----------------------------------------------------------

struct StoreKey(NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE);

impl Drop for StoreKey {
    fn drop(&mut self) {
        // SAFETY: handles we opened and own.
        unsafe {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.0.0));
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.1.0));
        }
    }
}

/// Open the persisted key; with `create`, make it first if there is none.
fn open_key(create: bool) -> Result<(StoreKey, bool), String> {
    // SAFETY: NCrypt calls with handles owned by `StoreKey`.
    unsafe {
        let mut provider = NCRYPT_PROV_HANDLE::default();
        NCryptOpenStorageProvider(&mut provider, MS_KEY_STORAGE_PROVIDER, 0).map_err(|e| format!("key store: {e}"))?;
        let mut key = NCRYPT_KEY_HANDLE::default();
        if NCryptOpenKey(provider, &mut key, KEY_NAME, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0)).is_ok() {
            return Ok((StoreKey(key, provider), false));
        }
        if !create {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(provider.0));
            return Err(format!("there is no release key {KEY_NAME_TEXT:?} on this PC: sign with --backup-key, or run `unseamless_release key`"));
        }
        NCryptCreatePersistedKey(provider, &mut key, BCRYPT_ECDSA_P256_ALGORITHM, KEY_NAME, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0))
            .map_err(|e| format!("creating the key: {e}"))?;
        // Not exportable: no export policy is set, and the provider's default is none.
        NCryptFinalizeKey(key, NCRYPT_FLAGS(0)).map_err(|e| format!("finishing the key: {e}"))?;
        Ok((StoreKey(key, provider), true))
    }
}

fn store_public_blob(key: &StoreKey) -> Result<Vec<u8>, String> {
    // SAFETY: size query, then export into a buffer of that size.
    unsafe {
        let mut size = 0u32;
        NCryptExportKey(key.0, None, BCRYPT_ECCPUBLIC_BLOB, None, None, &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        let mut blob = vec![0u8; size as usize];
        NCryptExportKey(key.0, None, BCRYPT_ECCPUBLIC_BLOB, None, Some(&mut blob), &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        blob.truncate(size as usize);
        Ok(blob)
    }
}

fn store_sign(key: &StoreKey, data: &[u8]) -> Result<Vec<u8>, String> {
    let hash = Sha256::digest(data);
    // SAFETY: as `store_public_blob`.
    unsafe {
        let mut size = 0u32;
        NCryptSignHash(key.0, None, &hash, None, &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        let mut sig = vec![0u8; size as usize];
        NCryptSignHash(key.0, None, &hash, Some(&mut sig), &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        sig.truncate(size as usize);
        Ok(sig)
    }
}

/// The backup key file: `public <hex>` and `private <hex>` lines.
fn read_backup(file: &Path) -> Result<(Vec<u8>, Vec<u8>), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(name).map(str::trim).and_then(update::unhex))
            .ok_or(format!("{} has no {name} line", file.display()))
    };
    Ok((field("public")?, field("private")?))
}

fn cmd_key() -> Result<(), String> {
    let root = repo_root()?;
    let (key, created) = open_key(true)?;
    let main = store_public_blob(&key)?;
    let backup_file = root.join("dist").join(BACKUP_FILE);
    let (backup, made_backup) = if backup_file.is_file() {
        (read_backup(&backup_file)?.0, false)
    } else {
        let (public, private) = crypto::new_exportable_key()?;
        std::fs::create_dir_all(backup_file.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(
            &backup_file,
            format!(
                "# unseamless-coop BACKUP release key. Keep a copy somewhere safe OFF this PC (a password\n\
                 # manager, a USB stick) and never publish it: whoever holds it can sign builds friends install.\n\
                 public {}\nprivate {}\n",
                update::hex(&public),
                update::hex(&private)
            ),
        )
        .map_err(|e| format!("writing {}: {e}", backup_file.display()))?;
        (public, true)
    };
    let file = root.join("crates").join("launcher").join("release-key.pub");
    std::fs::write(&file, format!("{}\n{}\n", update::hex(&main), update::hex(&backup))).map_err(|e| format!("writing {}: {e}", file.display()))?;
    println!("{} the main key {KEY_NAME_TEXT:?} (fingerprint {}).", if created { "Created" } else { "Found" }, &update::sha256_hex(&main)[..16]);
    println!("{} the backup key (fingerprint {}): {}", if made_backup { "Created" } else { "Found" }, &update::sha256_hex(&backup)[..16], backup_file.display());
    println!("Both public keys written to {}. Rebuild (cargo build --release).", file.display());
    Ok(())
}

// ---- settings ------------------------------------------------------------------------------------

/// `dist/friend-settings.toml`: `[set.<section>]` plain settings and a `[secret]` table.
#[derive(serde::Deserialize, Default)]
struct FriendSettings {
    #[serde(default)]
    set: toml::Table,
    #[serde(default)]
    secret: update::Secret,
}

/// What a friend's config must come out as. The friend zip's config is a copy of the release owner's
/// (`--config`) with the plain settings put in ([`update::merge_settings`]), and a friend's installed
/// config gets the same settings from every release, so the settings themselves must make it a
/// joiner's config: `base` is the owner's parsed config, `set` the `[set]` table of
/// `dist/friend-settings.toml`.
fn check_friend_config(base: &toml::Table, set: &toml::Table) -> Result<(), String> {
    const FILE: &str = "dist/friend-settings.toml";
    const NOTHING: &str = "nothing was written";
    // The probes are one key of `debug`: only a table here replaces the owner's.
    if !set.get("debug").and_then(|d| d.get("probes")).is_some_and(|p| p.is_table()) {
        return Err(format!(
            "{FILE} must carry a [set.debug.probes] table (without it the release owner's own probes are copied into a \
             friend's config); {NOTHING}"
        ));
    }
    if set.get("session").and_then(|s| s.get("password")).is_some() {
        return Err(format!(
            "{FILE} sets session.password as a plain setting: plain settings are public and logged; a new co-op password \
             goes in [secret] session_password; {NOTHING}"
        ));
    }
    let mut merged = base.clone();
    update::merge_settings(&mut merged, set).map_err(|e| format!("{FILE}: {e}; {NOTHING}"))?;
    let debug = merged.get("debug");
    let auto = debug.and_then(|d| d.get("auto_session")).and_then(|v| v.as_str());
    if auto != Some("join") {
        return Err(format!(
            "a friend's config would have debug.auto_session = {} instead of \"join\": set it in [set.debug] of {FILE}; {NOTHING}",
            auto.map(|a| format!("{a:?}")).unwrap_or_else(|| "nothing".to_string())
        ));
    }
    let probes = debug.and_then(|d| d.get("probes"));
    for key in ["drive_create", "drive_fire_solo", "fabricate_slot_array", "force_netsession_ready", "drive_add_peer", "drive_establish_handler"] {
        if probes.and_then(|p| p.get(key)).and_then(|v| v.as_bool()) == Some(true) {
            return Err(format!(
                "a friend's config would have debug.probes.{key} = true (a probe only the session's host may run): take it out \
                 of [set.debug.probes] in {FILE}; {NOTHING}"
            ));
        }
    }
    Ok(())
}

/// Takes `input.pad_glyphs` out of a config table (and `input` itself when that leaves it empty); true when
/// something was removed. The pad style belongs to each PC: the release owner's own choice must not travel to a
/// friend, neither in the copied config nor as a setting every release carries. `[set.input]` of
/// `dist/friend-settings.toml` has the same shape as `[input]` of a config, so one function serves both.
fn strip_pad_glyphs(table: &mut toml::Table) -> bool {
    let Some(input) = table.get_mut("input").and_then(|v| v.as_table_mut()) else {
        return false;
    };
    let removed = input.remove("pad_glyphs").is_some();
    if removed && input.is_empty() {
        table.remove("input");
    }
    removed
}

/// The build stamp inside a built DLL: (release, id). The mod's `build_info::STAMP` is one literal,
/// `USC-STAMP release=<release> id=<id>;`; the first one found is read, up to its `;` (at most 80 bytes).
fn stamp_of(dll: &[u8]) -> Option<(String, String)> {
    const MARK: &[u8] = b"USC-STAMP release=";
    let from = dll.windows(MARK.len()).position(|w| w == MARK)? + MARK.len();
    let rest = &dll[from..dll.len().min(from + 80)];
    let body = &rest[..rest.iter().position(|b| *b == b';')?];
    let body = std::str::from_utf8(body).ok().filter(|t| t.is_ascii())?;
    let (release, id) = body.split_once(" id=")?;
    (!release.is_empty() && !id.is_empty()).then(|| (release.to_string(), id.to_string()))
}

/// A release's label: always the build number; the build's id, or the owner's text for it.
fn label_for(serial: u64, id: &str, text: Option<&str>) -> String {
    match text {
        Some(text) => format!("build {serial}: {text}"),
        None => format!("build {serial} ({id})"),
    }
}

fn group_password(config: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    // Not the TOML error's own text: it prints the source line, and this console gets pasted into chats.
    let table: toml::Table = toml::from_str(&text)
        .map_err(|e| format!("{}: {}", config.display(), unseamless_core::scrub::toml_error(&e, &text)))?;
    table
        .get("session")
        .and_then(|s| s.get("password"))
        .and_then(|v| v.as_str())
        .filter(|p| p.len() >= 8)
        .map(str::to_string)
        .ok_or_else(|| format!("{} has no co-op password", config.display()))
}

// ---- the release gate ----------------------------------------------------------------------------

/// How many profile path strings a built file holds: (single-byte text, UTF-16LE). ASCII letters are
/// compared without case, `\` and `/` as equal. Counted are, each place once:
/// - `profile` (the builder's `USERPROFILE`), when it is not empty;
/// - a letter, `:`, a separator, `Users`, a separator;
/// - `user` (the builder's `USERNAME`) between two bytes that are no letter or digit: as single-byte
///   text when it has 5 or more bytes, as UTF-16 when it has 3 or more characters (a shorter name
///   would be found in ordinary code bytes).
fn profile_strings(bytes: &[u8], profile: &str, user: &str) -> (usize, usize) {
    let mut counts = [0usize; 2];
    for (which, width) in [1usize, 2].into_iter().enumerate() {
        // The needle in this encoding; a UTF-16 unit is its two bytes, low first.
        let encode = |text: &str| -> Vec<u8> {
            if width == 1 { text.as_bytes().to_vec() } else { text.encode_utf16().flat_map(u16::to_le_bytes).collect() }
        };
        // The ASCII character in the unit that starts at `at`, if it is one.
        let ascii_at = |at: usize| -> Option<u8> {
            let unit = bytes.get(at..at + width)?;
            (unit[0].is_ascii() && unit[1..].iter().all(|b| *b == 0)).then_some(unit[0])
        };
        let same = |text: u8, needle: u8| {
            if needle == b'\\' || needle == b'/' { text == b'\\' || text == b'/' } else { text.eq_ignore_ascii_case(&needle) }
        };
        let find_all = |needle: &[u8]| -> Vec<usize> {
            if needle.is_empty() || needle.len() > bytes.len() {
                return Vec::new();
            }
            (0..=bytes.len() - needle.len()).filter(|at| needle.iter().enumerate().all(|(i, n)| same(bytes[at + i], *n))).collect()
        };
        // Counted ranges, so one path is one string however many of the three kinds it matches.
        let mut taken: Vec<(usize, usize)> = Vec::new();
        let mut count = |start: usize, end: usize, taken: &mut Vec<(usize, usize)>| {
            if taken.iter().all(|(s, e)| end <= *s || start >= *e) {
                taken.push((start, end));
                counts[which] += 1;
            }
        };
        if !profile.is_empty() {
            let needle = encode(profile);
            for at in find_all(&needle) {
                count(at, at + needle.len(), &mut taken);
            }
        }
        // Put together from pieces: this tool's own file must not hold the shape either.
        let shape = encode(&[":", "\\", "users", "\\"].concat());
        for at in find_all(&shape) {
            if at >= width && ascii_at(at - width).is_some_and(|c| c.is_ascii_alphabetic()) {
                count(at - width, at + shape.len(), &mut taken);
            }
        }
        let long_enough = if width == 1 { user.len() >= 5 } else { user.chars().count() >= 3 };
        if long_enough {
            let needle = encode(user);
            for at in find_all(&needle) {
                let before = at >= width && ascii_at(at - width).is_some_and(|c| c.is_ascii_alphanumeric());
                let after = ascii_at(at + needle.len()).is_some_and(|c| c.is_ascii_alphanumeric());
                if !before && !after {
                    count(at, at + needle.len(), &mut taken);
                }
            }
        }
    }
    (counts[0], counts[1])
}

/// The release gate: refuse files that hold a profile path string ([`profile_strings`]). `Ok` is the
/// line to print. Fails closed: any count above 0 in any file stops the release before anything is
/// written. What could not be searched for is said (never the name itself).
fn release_gate(files: &[(&str, &[u8])]) -> Result<String, String> {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    let (mut total_utf8, mut total_utf16) = (0, 0);
    for (name, bytes) in files {
        let (utf8, utf16) = profile_strings(bytes, &profile, &user);
        if utf8 + utf16 > 0 {
            return Err(format!(
                "release gate: {name} holds {} profile path string(s) (utf-8 {utf8}, utf-16 {utf16}): it was not built from the \
                 neutral cargo home; publish with scripts\\win\\publish.ps1 (nothing was written)",
                utf8 + utf16
            ));
        }
        total_utf8 += utf8;
        total_utf16 += utf16;
    }
    let mut line = format!(
        "release gate: {} profile strings (utf-8 {total_utf8}, utf-16 {total_utf16}) in {} files",
        total_utf8 + total_utf16,
        files.len()
    );
    if profile.is_empty() {
        line.push_str("\nrelease gate: USERPROFILE is not set or not text; the builder's profile folder was not searched for");
    }
    if user.is_empty() {
        line.push_str("\nrelease gate: USERNAME is not set or not text; the bare user name was not searched for");
    } else if user.len() < 5 {
        line.push_str(if user.chars().count() >= 3 {
            "\nrelease gate: the user name has under 5 bytes; it was searched for as UTF-16 only"
        } else {
            "\nrelease gate: the user name has under 3 characters; the bare name was not searched for"
        });
    }
    Ok(line)
}

/// Refuse a DLL built with the profiling session (cargo feature `profile-session`, for the owner's own measurements only): it
/// can hold the game's threads and hand out its memory. Its environment variable is a literal that only such a build holds
/// (docs/plans/2026-12-28/17-render-fixes-in-the-co-op-dll.md).
fn no_profiling(dll: &[u8]) -> Result<(), String> {
    const SESSION: &[u8] = b"UNSEAMLESS_PROFILE_DIR";
    if dll.windows(SESSION.len()).any(|w| w == SESSION) {
        return Err("release gate: unseamless_coop.dll has the profiling session in it (feature profile-session): build it without; nothing was written".to_string());
    }
    Ok(())
}

// ---- scrubbing logs ------------------------------------------------------------------------------

/// What `scrub` adds up over the files it handles.
#[derive(Default)]
struct ScrubTotals {
    files: u64,
    lines: u64,
    hits: unseamless_core::scrub::Hits,
    withheld: u64,
    /// Files that are neither logs nor `.json` and were left out.
    skipped: u64,
    /// `--count`: lines the check objects to as they are, and after the scrub.
    before: u64,
    after: u64,
}

/// A log file to scrub (`.log`, `.txt`), a file to copy as it is (`.json`), or neither.
#[derive(PartialEq)]
enum Kind {
    Log,
    Copy,
    Other,
}

fn kind_of(name: &str) -> Kind {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("log" | "txt") => Kind::Log,
        Some("json") => Kind::Copy,
        _ => Kind::Other,
    }
}

/// Every file under `folder`, relative to it, folders and files in name order. A link or junction is
/// not followed (and not listed). `Err` names the path relative to the start.
fn walk(start: &Path, relative: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let shown = |p: &Path| if p.as_os_str().is_empty() { ".".to_string() } else { p.display().to_string() };
    let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(start.join(relative))
        .and_then(|entries| entries.collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("{}: {e}", shown(relative)))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = relative.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| format!("{}: {e}", shown(&path)))?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(start, &path, found)?;
        } else if kind.is_file() {
            found.push(path);
        }
    }
    Ok(())
}

/// The old-shape tags in a text (`peer-` and 8 lower-case hex digits, then no letter or digit), with
/// the value each printed.
fn old_tags_in(bytes: &[u8]) -> Vec<(String, u32)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 13 <= bytes.len() {
        let digits = &bytes[at + 5..at + 13];
        if &bytes[at..at + 5] == b"peer-"
            && digits.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && !bytes.get(at + 13).is_some_and(|b| b.is_ascii_alphanumeric())
        {
            let text = String::from_utf8_lossy(&bytes[at..at + 13]).into_owned();
            if let Ok(value) = u32::from_str_radix(&text[5..], 16) {
                found.push((text, value));
            }
            at += 13;
        } else {
            at += 1;
        }
    }
    found
}

/// `scrub <in> (--out <dir> | --count) [--config FILE] [--no-tag-map]`. `Ok` is the exit code: 0, or 3
/// when `--count` found something the scrub would change or the check objects to.
fn cmd_scrub(args: &[String]) -> Result<i32, String> {
    use unseamless_core::scrub::{self, Hits, Scrubber, Tags};

    let input = args.first().filter(|a| !a.starts_with("--")).map(PathBuf::from).ok_or(USAGE)?;
    let out = flag(args, "--out").map(PathBuf::from);
    let count_only = args.iter().any(|a| a == "--count");
    if out.is_some() == count_only {
        return Err(USAGE.to_string());
    }
    if !input.is_dir() {
        return Err(format!("{} is not a folder", input.display()));
    }
    if let Some(out) = &out
        && out.exists()
    {
        return Err(format!("{} already exists: scrub writes a new folder and never into an old one (nothing was written)", out.display()));
    }

    // The key: the group's co-op password, under the mod's own rule (characters, not bytes).
    let config = flag(args, "--config")
        .map(PathBuf::from)
        .or_else(|| repo_root().ok().map(|root| root.join("run").join("unseamless-coop").join("unseamless_coop.toml")));
    let password = config
        .and_then(|config| group_password(&config).ok())
        .filter(|p| p.chars().count() >= unseamless_core::config::MIN_PASSWORD_LEN);
    let key = password.as_deref().map(unseamless_core::crypto::peer_tag_key);
    let (tags, key_text) = match &key {
        Some(key) => (Tags::Key(*key), format!("kf={}", unseamless_core::crypto::key_fingerprint(key))),
        None => {
            println!("scrub: no co-op password found; ids are masked, not tagged");
            (Tags::Mask, "none".to_string())
        }
    };
    // This PC's own folders help with the owner's own logs.
    let scrubber = Scrubber::from_env(tags);

    let mut files = Vec::new();
    walk(&input, Path::new(""), &mut files)?;
    let mut totals = ScrubTotals::default();
    let mut tag_map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for relative in &files {
        let name = relative.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let kind = kind_of(&name);
        if kind == Kind::Other {
            totals.skipped += 1;
            continue;
        }
        let failed = |e: std::io::Error| format!("{}: {e}", relative.display());
        let bytes = std::fs::read(input.join(relative)).map_err(failed)?;
        if count_only {
            if kind != Kind::Log {
                continue;
            }
            let (mut hits, mut before, mut after) = (Hits::default(), 0u64, 0u64);
            let mut line = Vec::new();
            for raw in bytes.split(|b| *b == b'\n') {
                let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
                before += u64::from(scrub::objection(raw).is_some());
                line.clear();
                scrub::contained_line_bytes(&scrubber, raw, &mut line, &mut hits);
                after += u64::from(scrub::objection(&line).is_some());
            }
            if hits.total() > 0 || before + after > 0 {
                println!(
                    "count: {}: ids {}, old tags {}, user folders {}, secrets {}, objections before {before}, after {after}",
                    relative.display(),
                    hits.ids(),
                    hits.old_tags,
                    hits.paths,
                    hits.secrets
                );
            }
            totals.files += 1;
            totals.hits.add(&hits);
            totals.before += before;
            totals.after += after;
            continue;
        }
        let Some(out) = &out else { continue };
        // The folders keep their names; a file name can carry a tag (the host's forwarded files do).
        // Without a key the replacement is `<steam-id>`, which no Windows file name can hold: the
        // characters a name cannot have become `_`.
        let new_name = if kind == Kind::Log {
            scrub::contained_text(&scrubber, &name, &mut Hits::default()).replace(['<', '>', ':', '"', '|', '?', '*'], "_")
        } else {
            name.clone()
        };
        let target = out.join(relative).with_file_name(new_name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        if kind == Kind::Copy {
            std::fs::write(&target, &bytes).map_err(failed)?;
            continue;
        }
        let mut file = std::io::BufWriter::new(std::fs::File::create(&target).map_err(failed)?);
        let stats = scrub::copy_scrubbed(&scrubber, &mut bytes.as_slice(), &mut file, true).map_err(failed)?;
        std::io::Write::flush(&mut file).map_err(failed)?;
        totals.files += 1;
        totals.lines += stats.lines;
        totals.hits.add(&stats.hits);
        totals.withheld += stats.withheld;
        if let Some(key) = &key {
            for (old, value) in old_tags_in(&bytes).into_iter().chain(old_tags_in(name.as_bytes())) {
                tag_map.entry(old).or_insert_with(|| unseamless_core::diagnostics::tag_from_low32(key, value));
            }
        }
    }

    if count_only {
        println!(
            "count: {} file(s): ids {}, old tags {}, user folders {}, secrets {}, objections before {}, after {}",
            totals.files,
            totals.hits.ids(),
            totals.hits.old_tags,
            totals.hits.paths,
            totals.hits.secrets,
            totals.before,
            totals.after
        );
        return Ok(if totals.hits.total() == 0 && totals.before + totals.after == 0 { 0 } else { 3 });
    }
    let Some(out) = &out else { return Err(USAGE.to_string()) };
    // An input without a single file still leaves the folder the caller asked for.
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let no_tag_map = args.iter().any(|a| a == "--no-tag-map");
    if !no_tag_map && !tag_map.is_empty() {
        let mut name = out.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        name.push(".tag-map.txt");
        let beside = out.with_file_name(name);
        let text: String = tag_map.iter().map(|(old, new)| format!("{old} -> {new}\n")).collect();
        std::fs::write(&beside, text).map_err(|e| format!("{}: {e}", beside.display()))?;
        println!("{}", beside.display());
        println!("the tag map is private (an old tag can be turned back into a Steam ID)");
    }
    println!(
        "scrub: {} file(s), {} lines: ids {}, old tags {}, user folders {}, secrets {}, withheld {}; skipped {} other file(s); key {key_text}",
        totals.files,
        totals.lines,
        totals.hits.ids(),
        totals.hits.old_tags,
        totals.hits.paths,
        totals.hits.secrets,
        totals.withheld,
        totals.skipped
    );
    Ok(0)
}

// ---- packing -------------------------------------------------------------------------------------

fn cmd_pack(args: &[String]) -> Result<(), String> {
    let root = repo_root()?;
    let dist = root.join("dist");
    let bin = std::env::current_exe().map_err(|e| e.to_string())?.parent().unwrap().to_path_buf();
    let out = flag(args, "--out").map(PathBuf::from).unwrap_or_else(|| dist.clone());
    let config = flag(args, "--config").map(PathBuf::from).unwrap_or_else(|| root.join("run").join("unseamless-coop").join("unseamless_coop.toml"));

    // The signer: the main key, or the backup key file.
    let backup = flag(args, "--backup-key").map(PathBuf::from);
    let (signer_public, sign): (Vec<u8>, Signer) = match &backup {
        Some(file) => {
            let (public, private) = read_backup(file)?;
            (public, Box::new(move |data: &[u8]| crypto::sign_with_private_blob(&private, data)))
        }
        None => {
            let (key, _) = open_key(false)?;
            let public = store_public_blob(&key)?;
            (public, Box::new(move |data: &[u8]| store_sign(&key, data)))
        }
    };

    // The launcher being shipped must trust the signer, or friends could never take the next update.
    let launcher = std::fs::read(bin.join(update::LAUNCHER)).map_err(|e| format!("{}: {e}", update::LAUNCHER))?;
    let needle = update::hex(&signer_public);
    if !launcher.windows(needle.len()).any(|w| w == needle.as_bytes()) {
        return Err("the built launcher does not trust this key: run `unseamless_release key`, then `cargo build --release`".to_string());
    }
    let dll = std::fs::read(bin.join("unseamless_coop.dll")).map_err(|e| format!("unseamless_coop.dll: {e}"))?;
    // The release gate: neither shipped file may name the builder (before anything is written).
    println!("{}", release_gate(&[("unseamless_coop.dll", &dll), (update::LAUNCHER, &launcher)])?);
    no_profiling(&dll)?;
    let password = group_password(&config)?;

    // What every friend's config gets, checked against the config the friend zip starts from.
    let base: toml::Table = std::fs::read_to_string(&config)
        .map_err(|e| e.to_string())
        .and_then(|text| toml::from_str(&text).map_err(|e| unseamless_core::scrub::toml_error(&e, &text)))
        .map_err(|e| format!("{}: {e}", config.display()))?;
    let required = |why: String| format!("dist/friend-settings.toml is required (the settings every friend's config gets): {why}; nothing was written");
    let mut friend_settings: FriendSettings = std::fs::read_to_string(dist.join("friend-settings.toml"))
        .map_err(|e| required(e.kind().to_string()))
        .and_then(|text| toml::from_str(&text).map_err(|e| required(unseamless_core::scrub::toml_error(&e, &text))))?;
    // Before the settings are built, so the key never enters the signed release description either.
    let stripped_set = strip_pad_glyphs(&mut friend_settings.set);
    check_friend_config(&base, &friend_settings.set)?;
    let mut secret = friend_settings.secret.clone();
    // The log channel rides along sealed, so a changed link reaches friends by update.
    if secret.log_webhook.is_none()
        && let Ok(text) = std::fs::read_to_string(dist.join("discord-webhook.txt"))
    {
        secret.log_webhook = text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    }
    let settings = update::Settings {
        set: friend_settings.set.clone(),
        sealed: if secret == update::Secret::default() { None } else { Some(update::seal(&secret, &password)?) },
    };

    // The licence texts the two files must be accompanied by, from the cache that built them.
    let cargo_home = std::env::var_os("CARGO_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").filter(|p| !p.is_empty()).map(|p| PathBuf::from(p).join(".cargo")))
        .ok_or("neither CARGO_HOME nor USERPROFILE is set: the cargo cache with the licence texts cannot be found; nothing was written")?;
    let (notices_text, components, skipped) = notices::build(&root, &cargo_home)?;
    println!("notices: {components} components ({skipped} never built for this target, skipped)");
    let notices_bytes = notices_text.into_bytes();

    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let last_file = out.join("last-serial.txt");
    let last: u64 = std::fs::read_to_string(&last_file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let serial = last + 1;
    // The DLL must say itself that it is this release (its build script stamped it from
    // UNSEAMLESS_RELEASE_SERIAL): a file built for another number, or a plain local build, is not signed.
    let id = match stamp_of(&dll) {
        Some((release, id)) if release == serial.to_string() => id,
        other => {
            return Err(format!(
                "unseamless_coop.dll is stamped release={}, not {serial}: build it with UNSEAMLESS_RELEASE_SERIAL={serial} \
                 (publish.ps1 does this); nothing was written",
                other.map(|(release, _)| release).unwrap_or_else(|| "none".to_string())
            ));
        }
    };
    let label = label_for(serial, &id, flag(args, "--label").as_deref());

    // The release (public).
    let release = out.join(format!("release-{serial}"));
    if release.exists() {
        return Err(format!("{} already exists", release.display()));
    }
    std::fs::create_dir_all(&release).map_err(|e| e.to_string())?;
    let files: [(&str, &Vec<u8>); 3] = [("unseamless_coop.dll", &dll), (update::LAUNCHER, &launcher), (notices::FILE, &notices_bytes)];
    let manifest = update::Manifest {
        serial,
        label: label.clone(),
        game_version: update::version_text(update::GAME_VERSION),
        // Every release restates the trusted set, so a launcher that was handed a set keeps it.
        trusted_keys: update::built_in_keys().iter().map(|k| update::hex(k)).collect(),
        next_source: None,
        file: files
            .iter()
            .map(|(name, bytes)| update::FileEntry { name: (*name).into(), sha256: update::sha256_hex(bytes), size: bytes.len() as u64 })
            .collect(),
        settings: settings.clone(),
    };
    let manifest_text = toml::to_string(&manifest).map_err(|e| e.to_string())?;
    let signature = sign(manifest_text.as_bytes())?;
    if !crypto::verify(&signer_public, manifest_text.as_bytes(), &signature) {
        return Err("the new signature does not verify (nothing was written)".to_string());
    }
    for (name, bytes) in files {
        std::fs::write(release.join(name), bytes).map_err(|e| e.to_string())?;
    }
    std::fs::write(release.join(update::MANIFEST), &manifest_text).map_err(|e| e.to_string())?;
    std::fs::write(release.join(update::SIGNATURE), update::hex(&signature)).map_err(|e| e.to_string())?;

    // The first install for a friend (private: it holds the co-op password and the log channel).
    let friend_root = out.join(format!("friend-{serial}"));
    let friend = friend_root.join("Unseamless Co-op");
    std::fs::create_dir_all(friend.join("unseamless-coop")).map_err(|e| e.to_string())?;
    for (name, bytes) in files {
        std::fs::write(friend.join(name), bytes).map_err(|e| e.to_string())?;
    }
    let friend_config = friend.join("unseamless-coop").join("unseamless_coop.toml");
    std::fs::copy(&config, &friend_config).map_err(|e| e.to_string())?;
    // The owner's pad style stays with the owner: the copy (never the owner's own file) is rewritten without it,
    // and only when the key was really there.
    let mut copied: toml::Table = std::fs::read_to_string(&friend_config)
        .map_err(|e| e.to_string())
        .and_then(|text| toml::from_str(&text).map_err(|e| format!("the config does not parse: {}", unseamless_core::scrub::toml_error(&e, &text))))?;
    let stripped_config = strip_pad_glyphs(&mut copied);
    if stripped_config {
        std::fs::write(&friend_config, toml::to_string(&copied).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    std::fs::write(friend.join("unseamless-coop").join("log_webhook.txt"), "\nPartner\n").map_err(|e| e.to_string())?;
    // The same settings a release carries, applied now (the log channel arrives sealed).
    update::apply_settings(&friend, &settings)?;
    let logs_sent = std::fs::read_to_string(friend.join("unseamless-coop").join("log_webhook.txt")).map(|t| t.starts_with("https://")).unwrap_or(false);
    if !logs_sent {
        let _ = std::fs::remove_file(friend.join("unseamless-coop").join("log_webhook.txt"));
    }
    update::write_state(&friend, &update::State { serial, label: label.clone(), ..Default::default() })?;
    std::fs::write(friend.join("README.txt"), friend_readme(&label, logs_sent)).map_err(|e| e.to_string())?;
    let zip = out.join(format!("friend-{serial}.zip"));
    let tar = Command::new(r"C:\Windows\System32\tar.exe")
        .args(["-a", "-c", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(&friend_root)
        .arg("Unseamless Co-op")
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    if !tar.success() {
        return Err("making the zip failed".to_string());
    }
    std::fs::write(&last_file, serial.to_string()).map_err(|e| e.to_string())?;

    println!("Release {label} (serial {serial}) signed with the {} key.", if backup.is_some() { "backup" } else { "main" });
    if !settings.set.is_empty() {
        println!("Carries settings for friends: {}", toml::to_string(&settings.set).unwrap_or_default().replace('\n', " "));
    }
    if settings.sealed.is_some() {
        println!("Carries sealed settings (log channel{}).", if secret.session_password.is_some() { ", a new co-op password" } else { "" });
    }
    if stripped_set || stripped_config {
        println!("Left pad_glyphs out of the friend's files (each player picks it in the game's options).");
    }
    println!("Release files: {}", release.display());
    println!("First install for a friend (send privately, once): {}", zip.display());
    Ok(())
}

fn friend_readme(label: &str, logs_sent: bool) -> String {
    let logs = if logs_sent {
        "- After each session the launcher sends that session's logs to the group's
  private Discord log channel: nothing to collect or send by hand. Steam IDs
  and Windows user folder names are replaced before anything is sent. To
  stop it, delete unseamless-coop\\log_webhook.txt."
    } else {
        "- Something wrong? Close the game and send the unseamless-coop folder's
  launcher.log and logs\\ folder."
    };
    format!(
        "Unseamless Co-op ({label}) - test build, friends only
=====================================================

1. Unzip this folder anywhere (not into the game folder).
2. Start Steam.
3. Double-click unseamless_launcher.exe.

The launcher finds ELDEN RING through Steam, updates itself (new builds,
settings, and builds for new game versions all arrive this way: this zip is
the only thing you ever need to receive), and starts the game with the mod.
Nothing in your game folder is changed.

- Windows may warn the first time (\"Windows protected your PC\"): the
  program is not signed by a company. Click \"More info\", then \"Run anyway\".
- The mod plays on its own save file (ER0000.uco). Your normal save (.sl2)
  and a Seamless Co-op save (.co2) are not used.
- Updates come only from the RealGrapeDev/unseamless-coop updates branch,
  and only if they are signed with the release key; anything else is ignored.
- THIRD-PARTY-NOTICES.txt lists the open-source software in this build and its licences.
{logs}
- Do not share this zip: it holds your group's co-op password and log channel.
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> toml::Table {
        toml::from_str(text).unwrap()
    }

    /// A release owner's config: a host, with its own session-creating probes on.
    fn host_config() -> toml::Table {
        table(
            "[session]\npassword = \"GROUPPASSWORD\"\n\n[debug]\nenabled = true\nauto_session = \"host\"\n\n[debug.probes]\n\
             drive_create = true\ndrive_fire_solo = true\ndrive_establish_handler = true\nfabricate_slot_array = true\n\
             force_netsession_ready = true\nsnapshot_secs = 5\n",
        )
    }

    const JOIN_SETTINGS: &str = "[debug]\nauto_session = \"join\"\n\n[debug.probes]\ndrive_join = true\nsnapshot_secs = 30\n";

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn profile_strings_counts_both_encodings() {
        // The shape is put together from pieces here too (see the gate).
        let sep = '\\';
        let profile = format!("C:{sep}Users{sep}builder");
        assert_eq!(profile_strings(b"plain bytes \x00\x01 C:/Program Files/x and users and :", &profile, "builder"), (0, 0));

        // Single-byte text: the builder's profile path as it is and in mixed case with forward slashes
        // (one string each, though each also holds the shape and the name), another user's profile
        // path (the shape alone), and the bare name between two bytes that are no letter or digit.
        let mut file = vec![0u8, 1];
        file.extend_from_slice(format!("{profile}{sep}.cargo{sep}registry{sep}src{sep}x.rs").as_bytes());
        file.push(0);
        file.extend_from_slice(b"c:/USERS/Builder/.cargo/git/checkouts/y.cpp");
        file.push(0);
        file.extend_from_slice(format!("D:{sep}Users{sep}someone{sep}x").as_bytes());
        file.push(0);
        file.extend_from_slice(b"made by (BUILDER) today, not by a rebuilder or by builders");
        assert_eq!(profile_strings(&file, &profile, "builder"), (4, 0));
        // The shape needs a drive letter before it.
        assert_eq!(profile_strings(format!("1:{sep}Users{sep}x").as_bytes(), "", ""), (0, 0));
        assert_eq!(profile_strings(format!("z:{sep}users/x").as_bytes(), "", ""), (1, 0));

        // UTF-16, at an odd offset: the profile path (a C++ assert's file name) and the bare name.
        let mut wide = vec![0x90u8, 0x90, 0x90];
        wide.extend(utf16(&format!("{profile}{sep}.cargo{sep}registry{sep}imgui{sep}imgui.cpp")));
        wide.extend([0, 0]);
        wide.extend(utf16("Builder"));
        wide.extend([0, 0]);
        wide.extend(utf16("xbuilder"));
        assert_eq!(profile_strings(&wide, &profile, "builder"), (0, 2));

        // A short name: under 5 bytes it is searched for as UTF-16 only, under 3 characters not at all.
        assert_eq!(profile_strings(b" abcd ", "", "abcd"), (0, 0));
        assert_eq!(profile_strings(&utf16(" abcd "), "", "abcd"), (0, 1));
        assert_eq!(profile_strings(b" ab ", "", "ab"), (0, 0));
        assert_eq!(profile_strings(&utf16(" ab "), "", "ab"), (0, 0));
        // Nothing to look for but the shape.
        assert_eq!(profile_strings(b"anything at all", "", ""), (0, 0));
        assert_eq!(profile_strings(b"", &profile, "builder"), (0, 0));
    }

    #[test]
    fn the_gate_passes_clean_files_and_names_the_file_that_is_not() {
        let sep = '\\';
        let clean: &[u8] = b"a file with no path of anybody in it";
        let line = release_gate(&[("one.dll", clean), ("two.exe", clean)]).unwrap();
        assert!(line.starts_with("release gate: 0 profile strings (utf-8 0, utf-16 0) in 2 files"), "{line}");
        let dirty = format!("x{}", format_args!("E:{sep}Users{sep}somebody{sep}.cargo")).into_bytes();
        let refused = release_gate(&[("one.dll", clean), ("two.exe", &dirty)]).unwrap_err();
        assert!(refused.starts_with("release gate: two.exe holds 1 profile path string(s) (utf-8 1, utf-16 0): "), "{refused}");
        assert!(refused.ends_with("(nothing was written)"), "{refused}");
    }

    #[test]
    fn a_dll_with_the_profiling_session_is_refused() {
        assert!(no_profiling(b"USC-STAMP release=29 id=abc;").is_ok());
        let why = no_profiling(b"\0UNSEAMLESS_PROFILE_DIR\0").unwrap_err();
        assert!(why.contains("nothing was written"), "{why}");
    }

    #[test]
    fn the_repo_is_found_from_both_target_folders() {
        let repo = Path::new("R:\\work\\repo");
        let is_repo = |p: &Path| p == repo;
        let tail = Path::new("x86_64-pc-windows-msvc").join("release").join("unseamless_release.exe");
        assert_eq!(repo_from(&repo.join("target").join(&tail), &is_repo), Some(repo.to_path_buf()));
        assert_eq!(repo_from(&repo.join("target").join("publish").join(&tail), &is_repo), Some(repo.to_path_buf()));
        // Anywhere else: not found (one level short, one level deep, a bare file).
        assert_eq!(repo_from(&repo.join("target").join("release").join("unseamless_release.exe"), &is_repo), None);
        assert_eq!(repo_from(&repo.join("target").join("a").join("b").join(&tail), &is_repo), None);
        assert_eq!(repo_from(Path::new("unseamless_release.exe"), &is_repo), None);
        // The nearer one wins when both ancestors look like the repo.
        let nearer = repo.join("target");
        assert_eq!(repo_from(&repo.join("target").join("publish").join(&tail), &|p: &Path| p == repo || p == nearer), Some(nearer.clone()));
    }

    #[test]
    fn files_are_sorted_into_logs_copies_and_the_rest() {
        assert!(kind_of("unseamless_coop-1-2.log") == Kind::Log && kind_of("message.TXT") == Kind::Log);
        assert!(kind_of("fetched.json") == Kind::Copy);
        assert!(kind_of("session-1.zip") == Kind::Other && kind_of("unseamless_coop.toml") == Kind::Other && kind_of("noextension") == Kind::Other);
        assert_eq!(
            old_tags_in(b"peer-0123abcd and peer-0123abcde, peer-k1a2b3c4d, x-peer-ffffffff.log peer-FFFFFFFF"),
            [("peer-0123abcd".to_string(), 0x0123_abcd), ("peer-ffffffff".to_string(), 0xffff_ffff)]
        );
    }

    #[test]
    fn scrub_writes_a_new_folder_and_never_touches_the_input() {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("usc-release-scrub-{}-{nanos}", std::process::id()));
        let input = root.join("in");
        std::fs::create_dir_all(input.join("session-a").join("logs")).unwrap();
        let config = root.join("config.toml");
        let password = "a made-up password";
        std::fs::write(&config, format!("[session]\npassword = \"{password}\"\n")).unwrap();
        let key = unseamless_core::crypto::peer_tag_key(password);
        let kf = unseamless_core::crypto::key_fingerprint(&key);
        // A made-up id: the constant upper half of an individual account's id and an account number.
        let id = (0x0110_0001u64 << 32) | 0x0012_3456;
        let old = format!("peer-{:08x}", unseamless_core::diagnostics::fnv_low32(id));
        let new = unseamless_core::diagnostics::peer_tag_with(&key, id);
        let sep = '\\';
        let log = format!("one {id}\r\ntwo {old} in D:{sep}Users{sep}somebody{sep}x\nthree z{id:x}z\n");
        let forwarded = format!("unseamless_coop-forwarded-1-2-{old}.log");
        std::fs::write(input.join("session-a").join("logs").join(&forwarded), &log).unwrap();
        std::fs::write(input.join("session-a").join("message.txt"), "nothing to hide\n").unwrap();
        std::fs::write(input.join("fetched.json"), "[\"1_2\"]").unwrap();
        std::fs::write(input.join("session-a").join("session-1.zip"), [0u8, 1, 2]).unwrap();
        let text = |p: &Path| p.to_string_lossy().into_owned();
        let args = |rest: &[&str]| -> Vec<String> {
            [text(&input)].into_iter().chain(rest.iter().map(|a| a.to_string())).chain(["--config".to_string(), text(&config)]).collect()
        };

        // Counting: writes nothing, exit code 3 for a folder that holds something.
        assert_eq!(cmd_scrub(&args(&["--count"])), Ok(3));
        let out = root.join("out");
        assert!(!out.exists());

        assert_eq!(cmd_scrub(&args(&["--out", &text(&out)])), Ok(0));
        let scrubbed = std::fs::read_to_string(out.join("session-a").join("logs").join(format!("unseamless_coop-forwarded-1-2-{new}.log"))).unwrap();
        assert_eq!(
            scrubbed,
            format!("one {new}\r\ntwo {new} in D:{sep}Users{sep}<user>{sep}x\n<line 3 withheld by the privacy check: id-hex>\n")
        );
        assert_eq!(std::fs::read_to_string(out.join("session-a").join("message.txt")).unwrap(), "nothing to hide\n");
        assert_eq!(std::fs::read_to_string(out.join("fetched.json")).unwrap(), "[\"1_2\"]");
        assert!(!out.join("session-a").join("session-1.zip").exists(), "other files are left out");
        assert_eq!(std::fs::read_to_string(root.join("out.tag-map.txt")).unwrap(), format!("{old} -> {new}\n"));
        assert!(!kf.is_empty());
        // The input is as it was.
        assert_eq!(std::fs::read_to_string(input.join("session-a").join("logs").join(&forwarded)).unwrap(), log);
        // The scrubbed folder counts clean; an existing output folder is refused; so is a wrong call.
        let clean: Vec<String> = vec![text(&out), "--count".into(), "--config".into(), text(&config)];
        assert_eq!(cmd_scrub(&clean), Ok(0));
        assert!(cmd_scrub(&args(&["--out", &text(&out)])).unwrap_err().contains("already exists"));
        assert_eq!(cmd_scrub(&args(&[])).unwrap_err(), USAGE);
        assert_eq!(cmd_scrub(&args(&["--count", "--out", &text(&root.join("out2"))])).unwrap_err(), USAGE);
        assert_eq!(cmd_scrub(&["--count".to_string()]).unwrap_err(), USAGE);
        assert!(cmd_scrub(&[text(&root.join("missing")), "--count".to_string()]).unwrap_err().ends_with("is not a folder"));

        // No tag map when it is not wanted; without a password ids are masked and there is none either.
        assert_eq!(cmd_scrub(&args(&["--out", &text(&root.join("out3")), "--no-tag-map"])), Ok(0));
        assert!(!root.join("out3.tag-map.txt").exists());
        let no_key = root.join("no-key.toml");
        std::fs::write(&no_key, "[session]\npassword = \"short\"\n").unwrap();
        let masked: Vec<String> = vec![text(&input), "--out".into(), text(&root.join("out4")), "--config".into(), text(&no_key)];
        assert_eq!(cmd_scrub(&masked), Ok(0));
        assert!(!root.join("out4.tag-map.txt").exists());
        // `<` and `>` cannot be in a Windows file name: the masked name gets `_` for them.
        let scrubbed = std::fs::read_to_string(root.join("out4").join("session-a").join("logs").join("unseamless_coop-forwarded-1-2-_steam-id_.log")).unwrap();
        assert!(scrubbed.starts_with("one <steam-id>\r\ntwo <steam-id> in "), "{scrubbed}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_stamp_is_read_out_of_a_binary() {
        let mut dll = vec![0u8, 1, 2, 0xff, b'U', b'S', b'C', b'-'];
        dll.extend_from_slice(b"junk USC-STAMP release=18 id=b743c18-dirty-1a2b3c4d; dll_sha256=");
        dll.extend_from_slice(&[0, 0xfe, 7]);
        assert_eq!(stamp_of(&dll), Some(("18".to_string(), "b743c18-dirty-1a2b3c4d".to_string())));
        assert_eq!(stamp_of(b"USC-STAMP release=dev id=nogit-nohash00;"), Some(("dev".to_string(), "nogit-nohash00".to_string())));
        // The first one counts.
        assert_eq!(stamp_of(b"USC-STAMP release=1 id=a;USC-STAMP release=2 id=b;"), Some(("1".to_string(), "a".to_string())));
        // Exactly 80 bytes up to and with the `;` still read.
        let id = "x".repeat(80 - "18 id=".len() - 1);
        assert_eq!(stamp_of(format!("USC-STAMP release=18 id={id};").as_bytes()), Some(("18".to_string(), id)));
    }

    #[test]
    fn a_binary_without_a_stamp_has_none() {
        assert_eq!(stamp_of(b""), None);
        assert_eq!(stamp_of(&[0u8; 4096]), None);
        assert_eq!(stamp_of(b"USC-STAMP release"), None);
        assert_eq!(stamp_of(b"USC-STAMP release=18 id=abc"), None, "no closing ; at all");
        let long = format!("USC-STAMP release=18 id={};", "x".repeat(80));
        assert_eq!(stamp_of(long.as_bytes()), None, "no ; within 80 bytes");
        assert_eq!(stamp_of(b"USC-STAMP release=18;"), None, "no id");
        assert_eq!(stamp_of(b"USC-STAMP release= id=abc;"), None, "no release");
        assert_eq!(stamp_of(b"USC-STAMP release=18 id=;"), None, "an empty id");
        assert_eq!(stamp_of(b"USC-STAMP release=18 id=\xc3\xa9;"), None, "not ASCII");
    }

    /// `scripts/win/stage-run.ps1` and `publish.ps1` read the file list out of `update.toml` line by line
    /// (`[[file]]`, `name = "..."`, `sha256 = "<64 hex>"`): the text `pack` writes must keep that form.
    #[test]
    fn the_release_description_lists_files_the_way_the_scripts_read_them() {
        let manifest = update::Manifest {
            serial: 18,
            label: label_for(18, "b743c18-1a2b3c4d", None),
            game_version: update::version_text(update::GAME_VERSION),
            trusted_keys: vec!["ab".repeat(72)],
            next_source: None,
            file: [("unseamless_coop.dll", &b"dll"[..]), (notices::FILE, &b"text"[..])]
                .iter()
                .map(|(name, bytes)| update::FileEntry { name: (*name).into(), sha256: update::sha256_hex(bytes), size: bytes.len() as u64 })
                .collect(),
            settings: update::Settings { set: table("[debug]
auto_session = \"join\"

[debug.probes]
name = \"x\"
"), sealed: None },
        };
        let text = toml::to_string(&manifest).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (name, bytes) in [("unseamless_coop.dll", &b"dll"[..]), ("THIRD-PARTY-NOTICES.txt", &b"text"[..])] {
            let at = lines.iter().position(|l| *l == format!("name = \"{name}\"")).unwrap_or_else(|| panic!("{name} in {text}"));
            assert_eq!(lines[at - 1], "[[file]]", "{text}");
            assert_eq!(lines[at + 1], format!("sha256 = \"{}\"", update::sha256_hex(bytes)), "{text}");
        }
        assert_eq!(lines.iter().filter(|l| **l == "[[file]]").count(), 2);
        // The settings come after the files, each under a `[` line that ends the last file entry.
        let last_file = lines.iter().rposition(|l| *l == "[[file]]").unwrap();
        assert!(lines.iter().position(|l| l.starts_with("[settings")).unwrap() > last_file, "{text}");
        assert!(update::allowed_name(notices::FILE));
    }

    #[test]
    fn the_label_always_names_the_build_number() {
        assert_eq!(label_for(18, "b743c18-1a2b3c4d", None), "build 18 (b743c18-1a2b3c4d)");
        assert_eq!(label_for(18, "b743c18-1a2b3c4d", Some("fixes the join")), "build 18: fixes the join");
    }

    #[test]
    fn the_friend_config_check_passes_join_settings_with_a_probes_table() {
        assert_eq!(check_friend_config(&host_config(), &table(JOIN_SETTINGS)), Ok(()));
        // An empty probes table is enough to replace the host's.
        assert_eq!(check_friend_config(&host_config(), &table("[debug]\nauto_session = \"join\"\n\n[debug.probes]\n")), Ok(()));
        // A probe set false, and settings for other sections, are fine.
        let more = "[debug]\nauto_session = \"join\"\n\n[debug.probes]\ndrive_create = false\n\n[session]\nplayer_limit = 4\n";
        assert_eq!(check_friend_config(&host_config(), &table(more)), Ok(()));
    }

    #[test]
    fn the_friend_config_check_refuses_settings_without_a_probes_table() {
        for set in ["", "[debug]\nauto_session = \"join\"\n", "[debug]\nauto_session = \"join\"\nprobes = true\n"] {
            let err = check_friend_config(&host_config(), &table(set)).unwrap_err();
            assert!(err.contains("[set.debug.probes]") && err.ends_with("nothing was written"), "{err}");
        }
        // Also against a config with no probes of its own: the rule is about the settings.
        assert!(check_friend_config(&table("[debug]\nauto_session = \"join\"\n"), &table("[debug]\nauto_session = \"join\"\n")).is_err());
    }

    #[test]
    fn the_friend_config_check_refuses_a_host_probe() {
        for key in ["drive_create", "drive_fire_solo", "fabricate_slot_array", "force_netsession_ready", "drive_add_peer", "drive_establish_handler"] {
            let set = format!("[debug]\nauto_session = \"join\"\n\n[debug.probes]\n{key} = true\n");
            let err = check_friend_config(&host_config(), &table(&set)).unwrap_err();
            assert!(err.contains(&format!("debug.probes.{key}")) && err.ends_with("nothing was written"), "{err}");
        }
    }

    #[test]
    fn the_friend_config_check_refuses_auto_session_host() {
        let err = check_friend_config(&host_config(), &table("[debug]\nauto_session = \"host\"\n\n[debug.probes]\n")).unwrap_err();
        assert!(err.contains("debug.auto_session = \"host\"") && err.ends_with("nothing was written"), "{err}");
        // Not set by the settings: the host's own value would stay.
        let err = check_friend_config(&host_config(), &table("[debug.probes]\n")).unwrap_err();
        assert!(err.contains("debug.auto_session") && err.ends_with("nothing was written"), "{err}");
        // Not set anywhere.
        let err = check_friend_config(&table(""), &table("[debug.probes]\n")).unwrap_err();
        assert!(err.contains("debug.auto_session = nothing"), "{err}");
    }

    #[test]
    fn the_friend_config_check_refuses_a_plain_password() {
        let set = format!("{JOIN_SETTINGS}\n[session]\npassword = \"NEWPASSWORD1\"\n");
        let err = check_friend_config(&host_config(), &table(&set)).unwrap_err();
        assert!(err.contains("session.password") && err.contains("[secret]") && err.ends_with("nothing was written"), "{err}");
        assert!(!err.contains("NEWPASSWORD1"), "the value is never repeated: {err}");
    }

    /// The pad style is each PC's own (docs/plans/2026-12-04/06-playstation-button-icons.md).
    #[test]
    fn pad_glyphs_never_travels_to_a_friend() {
        // The key alone in [input]: the key and the emptied section go, everything else stays.
        let mut config = host_config();
        config.extend(table("[input]\npad_glyphs = \"dualsense\"\n"));
        assert!(strip_pad_glyphs(&mut config));
        assert_eq!(config, host_config());

        // Other [input] keys stay, and so does the section.
        let mut config = table("[input]\npad_glyphs = \"ps4\"\nother = 1\n\n[save]\nfile_extension = \"uco\"\n");
        assert!(strip_pad_glyphs(&mut config));
        assert_eq!(config, table("[input]\nother = 1\n\n[save]\nfile_extension = \"uco\"\n"));

        // Whatever the value's type.
        let mut config = table("[input]\npad_glyphs = 5\n");
        assert!(strip_pad_glyphs(&mut config));
        assert!(config.is_empty());

        // The same shape under [set] of dist/friend-settings.toml.
        let settings: FriendSettings = toml::from_str(&format!("[set.input]\npad_glyphs = \"dualsense\"\n\n{}", JOIN_SETTINGS.replace("[debug", "[set.debug"))).unwrap();
        let mut set = settings.set.clone();
        assert!(strip_pad_glyphs(&mut set));
        assert_eq!(set, table(JOIN_SETTINGS));
        assert!(check_friend_config(&host_config(), &set).is_ok());

        // Nothing to remove: false, and nothing changes.
        for text in ["", "[input]\n", "[input]\nother = 1\n", "input = 5\n", "[session]\npassword = \"GROUPPASSWORD\"\n", "pad_glyphs = \"ps5\"\n"] {
            let mut config = table(text);
            assert!(!strip_pad_glyphs(&mut config), "{text:?}");
            assert_eq!(config, table(text), "{text:?}");
        }
    }
}
