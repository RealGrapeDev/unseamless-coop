//! Signed self-update for the standalone launcher (shared with the release tool).
//!
//! On every start the launcher fetches `update.toml` and `update.toml.sig` from the fork's `updates`
//! branch ([`SOURCE_HOST`], [`DEFAULT_SOURCE_PATH`]; `scripts/win/publish.ps1` force-pushes each
//! signed build there as one commit). The signature is ECDSA P-256 over the SHA-256 of the manifest
//! bytes. The launcher trusts the public keys in `release-key.pub` (the main key, which lives in the
//! release owner's Windows key store and cannot be exported, and a backup key whose private half the
//! owner keeps somewhere safe), or the set a signed release last handed it ([`Manifest::trusted_keys`]).
//! A manifest that does not verify is ignored. One that does has a serial that must be higher than
//! the installed one, so an old signed release cannot be served again to roll a friend back.
//!
//! A release can carry, and the launcher installs, everything a friend's copy could ever need, so
//! nothing has to be sent by hand after the first install:
//! - **files**: any file in the launcher's folder ([`allowed_name`]: never the config, logs or update
//!   state in `unseamless-coop/`), each checked against its size and SHA-256;
//! - **settings** set in the friend's `unseamless-coop/unseamless_coop.toml` (never a save
//!   extension that would touch the normal or the Seamless Co-op save): each key of a
//!   `[settings.set.<section>]` table replaces that key of the section. A key that holds a table
//!   (`debug.probes`) replaces the whole table, so a friend's probes are exactly what the release lists;
//! - **sealed settings** (a new co-op password, a new log channel): the release is public, so these
//!   are AES-256-GCM-encrypted with a key derived from the group's current co-op password;
//! - **a new key set** (key rotation) and **a new location** (the fork moved).
//!
//! Releases are made for one game version; the check runs before the launcher compares the game's
//! version, so a game patch is followed by the build made for it. Everything is downloaded and
//! checked first, then swapped in; a launcher replacing itself renames its running exe to `.old`
//! and starts the new one. No network, a missing release or a failed check never stops play.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows::core::{HSTRING, PCWSTR, w};

use crate::crypto;

/// Where releases come from: the fork's `updates` branch, served raw by GitHub (its CDN may lag a
/// push by a few minutes; a manifest and files out of step fail the hash check and retry next start).
pub const SOURCE_HOST: &str = "raw.githubusercontent.com";
pub const DEFAULT_SOURCE_PATH: &str = "/RealGrapeDev/unseamless-coop/updates/";
pub const MANIFEST: &str = "update.toml";
pub const SIGNATURE: &str = "update.toml.sig";
/// The installed release, next to the config: `unseamless-coop/update-state.toml`.
pub const STATE: &str = "update-state.toml";
/// The launcher's own file name (a release that replaces it makes the launcher restart itself).
pub const LAUNCHER: &str = "unseamless_launcher.exe";
/// The game version this build's addresses are for (docs/PORT-2.7.2.0.md).
pub const GAME_VERSION: [u16; 4] = [2, 7, 2, 0];
/// The trusted release public keys: `BCRYPT_ECCPUBLIC_BLOB`s (P-256) in hex, one per line, written
/// by `unseamless_release key`. A file with no key (a `#` placeholder) switches updating off.
pub const PUBLIC_KEY_HEX: &str = include_str!("../release-key.pub");

const MAX_MANIFEST: usize = 256 * 1024;
const MAX_FILE: usize = 128 * 1024 * 1024;

/// The signed release description (`update.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Strictly increasing per release; the launcher installs only a higher one.
    pub serial: u64,
    /// Human label ("build 3 (b743c18-1a2b3c4d)"), shown in the log.
    pub label: String,
    /// The game version the build is for, as `2.7.2.0`.
    pub game_version: String,
    /// When set, the keys the launcher trusts from now on (hex blobs; replaces the current set).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_keys: Vec<String>,
    /// When set, where to look from the next start on (a path on [`SOURCE_HOST`], like
    /// [`DEFAULT_SOURCE_PATH`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_source: Option<String>,
    pub file: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "Settings::is_empty")]
    pub settings: Settings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative to the launcher's folder, `/`-separated.
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// Settings a release applies to the friend's config.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Plain settings: each key of a `[settings.set.<section>]` table replaces that key of the config's
    /// section ([`merge_settings`]). A key that holds a table replaces the whole table.
    #[serde(default, skip_serializing_if = "toml::Table::is_empty")]
    pub set: toml::Table,
    /// Encrypted settings ([`Secret`]) for the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<Sealed>,
}

impl Settings {
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.sealed.is_none()
    }
}

/// AES-256-GCM over a TOML [`Secret`], key = PBKDF2-SHA256(the group's current co-op password, salt).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sealed {
    pub salt: String,
    pub nonce: String,
    pub data: String,
}

/// What a sealed setting may carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Secret {
    /// A new co-op password for the group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_password: Option<String>,
    /// A new log channel (a Discord webhook link).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_webhook: Option<String>,
}

/// What is installed (`update-state.toml`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub serial: u64,
    pub label: String,
    /// The trusted keys a release handed over (empty: the built-in ones).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_keys: Vec<String>,
    /// Where releases come from, when a release moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// The result of an update check.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// This build has no release key: updating is off.
    NotConfigured,
    /// Could not reach the release (offline, no release yet): the installed build runs.
    Unreachable(String),
    UpToDate(String),
    /// A valid release exists but is not for this game version.
    WrongGame(String),
    /// Installed; `relaunch` when the launcher itself was replaced.
    Updated { label: String, relaunch: bool, notes: Vec<String> },
}

pub fn version_text(v: [u16; 4]) -> String {
    format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3])
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !t.len().is_multiple_of(2) {
        return None;
    }
    (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect()
}

fn key_blob(text: &str) -> Option<Vec<u8>> {
    unhex(text).filter(|k| k.len() == 72) // 8-byte header + 32-byte X + 32-byte Y
}

/// The keys built into this launcher (`release-key.pub`, one hex blob per line).
pub fn built_in_keys() -> Vec<Vec<u8>> {
    PUBLIC_KEY_HEX.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(key_blob).collect()
}

/// The keys to check a release against: the set the last release handed over, else the built-in.
pub fn trusted_keys(state: &State) -> Vec<Vec<u8>> {
    let handed: Vec<Vec<u8>> = state.trusted_keys.iter().filter_map(|k| key_blob(k)).collect();
    if handed.is_empty() { built_in_keys() } else { handed }
}

/// A file name a release may write: inside the launcher's folder (`/`-separated plain segments),
/// never the private `unseamless-coop/` folder (config, logs, update state, log channel).
pub fn allowed_name(name: &str) -> bool {
    name.len() <= 120
        && !name.to_ascii_lowercase().starts_with("unseamless-coop/")
        && name.split('/').all(|seg| {
            !seg.is_empty() && seg != "." && seg != ".." && seg.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// A source path a release may move updates to: `/owner/repo/branch.../` on [`SOURCE_HOST`].
pub fn allowed_source(path: &str) -> bool {
    path.starts_with('/')
        && path.ends_with('/')
        && path.len() <= 200
        && path[1..path.len() - 1].split('/').count() >= 3
        && path[1..path.len() - 1].split('/').all(|s| !s.is_empty() && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
}

/// Check the parts of a verified manifest that do not need the network. `Ok(true)`: install it.
pub fn check_manifest(m: &Manifest, installed: &State) -> Result<bool, String> {
    for f in &m.file {
        if !allowed_name(&f.name) {
            return Err(format!("the release lists {:?}, which an update may not write", f.name));
        }
        if f.size as usize > MAX_FILE || f.sha256.len() != 64 || unhex(&f.sha256).is_none() {
            return Err(format!("the release entry for {} is malformed", f.name));
        }
    }
    if m.trusted_keys.iter().any(|k| key_blob(k).is_none()) {
        return Err("the release hands over a malformed key".to_string());
    }
    if let Some(s) = &m.next_source
        && !allowed_source(s)
    {
        return Err(format!("the release moves updates to {s:?}, which is not allowed"));
    }
    Ok(m.serial > installed.serial)
}

/// Read the installed state (`serial 0` when there is none).
pub fn read_state(dir: &Path) -> State {
    std::fs::read_to_string(dir.join("unseamless-coop").join(STATE)).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

pub fn write_state(dir: &Path, state: &State) -> Result<(), String> {
    let folder = dir.join("unseamless-coop");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(STATE), toml::to_string(state).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Seal `secret` for a group whose current co-op password is `password`.
pub fn seal(secret: &Secret, password: &str) -> Result<Sealed, String> {
    let salt = crypto::random(16);
    let nonce = crypto::random(12);
    let key = crypto::password_key(password, &salt).ok_or("deriving the key failed")?;
    let data = crypto::seal(&key, nonce.as_slice().try_into().unwrap(), toml::to_string(secret).map_err(|e| e.to_string())?.as_bytes())
        .ok_or("encrypting failed")?;
    Ok(Sealed { salt: hex(&salt), nonce: hex(&nonce), data: hex(&data) })
}

/// Open sealed settings with the group's current co-op password.
pub fn unseal(sealed: &Sealed, password: &str) -> Result<Secret, String> {
    let salt = unhex(&sealed.salt).ok_or("bad salt")?;
    let nonce: [u8; 12] = unhex(&sealed.nonce).and_then(|n| n.try_into().ok()).ok_or("bad nonce")?;
    let data = unhex(&sealed.data).ok_or("bad data")?;
    let key = crypto::password_key(password, &salt).ok_or("deriving the key failed")?;
    let plain = crypto::open_sealed(&key, &nonce, &data).ok_or("the sealed settings do not open with this co-op password")?;
    // Not the error's own text: it prints the source line, and the opened settings hold a password and
    // the log channel link (this message ends up in the launcher log, which is sent).
    let text = String::from_utf8_lossy(&plain);
    toml::from_str(&text).map_err(|e| unseamless_core::scrub::toml_error(&e, &text))
}

/// The co-op password in `dir/unseamless-coop/unseamless_coop.toml`, when the file parses and the
/// password is one the mod accepts (at least `MIN_PASSWORD_LEN` characters). Read when the logs are
/// sent (after the update, after the game exited), to key the player tags the way the mod does. Never
/// logged.
pub fn config_password(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("unseamless-coop").join("unseamless_coop.toml")).ok()?;
    let config: toml::Table = toml::from_str(&text).ok()?;
    let password = config.get("session")?.get("password")?.as_str()?;
    (password.chars().count() >= unseamless_core::config::MIN_PASSWORD_LEN).then(|| password.to_string())
}

/// Put a release's plain settings into a config: each key of a `[<section>]` table in `set` replaces
/// that key of the config's section (other keys of the section stay). One level only: a key that holds a
/// table (`debug.probes`) replaces the whole table, it is not merged into the one that was there, so a
/// friend's probes are exactly what the release lists. Returns one note per key set.
pub fn merge_settings(config: &mut toml::Table, set: &toml::Table) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    for (section, value) in set {
        match value {
            toml::Value::Table(keys) => {
                let entry = config.entry(section.clone()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
                let toml::Value::Table(target) = entry else {
                    return Err(format!("the config's {section} is not a section"));
                };
                for (k, v) in keys {
                    target.insert(k.clone(), v.clone());
                    // The notes go into the launcher log, which is sent: no value of a secret-named key.
                    if unseamless_core::scrub::secret_key_name(k) {
                        notes.push(format!("set {section}.{k} = <redacted>"));
                    } else {
                        notes.push(format!("set {section}.{k} = {v}"));
                    }
                }
            }
            other => {
                config.insert(section.clone(), other.clone());
                if unseamless_core::scrub::secret_key_name(section) {
                    notes.push(format!("set {section} = <redacted>"));
                } else {
                    notes.push(format!("set {section} = {other}"));
                }
            }
        }
    }
    Ok(notes)
}

/// Apply release settings to the config in `dir/unseamless-coop/`: the plain ones as [`merge_settings`]
/// does (a key replaces that key; a key that holds a table replaces the whole table), then the sealed
/// ones. Returns what changed (no values of sealed settings, which are private).
pub fn apply_settings(dir: &Path, settings: &Settings) -> Result<Vec<String>, String> {
    let folder = dir.join("unseamless-coop");
    let config_path = folder.join("unseamless_coop.toml");
    let mut config: toml::Table = match std::fs::read_to_string(&config_path) {
        Ok(text) => toml::from_str(&text)
            .map_err(|e| format!("the config does not parse: {}", unseamless_core::scrub::toml_error(&e, &text)))?,
        Err(_) => toml::Table::new(),
    };
    let mut notes = merge_settings(&mut config, &settings.set)?;
    let ext = config.get("save").and_then(|s| s.get("file_extension")).and_then(|v| v.as_str()).unwrap_or("uco").to_ascii_lowercase();
    if ext.is_empty() || ext == "sl2" || ext == "co2" {
        return Err(format!("the release would set the save extension to {ext:?} (the normal or the Seamless Co-op save); refused"));
    }
    let mut webhook = None;
    if let Some(sealed) = &settings.sealed {
        let password = config.get("session").and_then(|s| s.get("password")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let secret = unseal(sealed, &password)?;
        if let Some(p) = secret.session_password {
            let session = config.entry("session").or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let toml::Value::Table(t) = session {
                t.insert("password".into(), toml::Value::String(p));
                notes.push("set a new co-op password (sealed)".into());
            }
        }
        if let Some(link) = secret.log_webhook {
            if !link.starts_with("https://discord.com/api/webhooks/") && !link.starts_with("https://discordapp.com/api/webhooks/") {
                return Err("the sealed log channel is not a Discord webhook link".to_string());
            }
            webhook = Some(link);
        }
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::write(&config_path, toml::to_string(&config).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if let Some(link) = webhook {
        let file = folder.join("log_webhook.txt");
        let name = std::fs::read_to_string(&file).ok().and_then(|t| t.lines().nth(1).map(str::to_string)).unwrap_or_else(|| "Partner".into());
        std::fs::write(&file, format!("{link}\n{name}\n")).map_err(|e| e.to_string())?;
        notes.push("set a new log channel (sealed)".into());
    }
    Ok(notes)
}

/// Check for a newer release and install it into `dir` (the launcher's folder). `game_version` is
/// the installed game's (a release for another version is not installed). `log` gets one line per
/// step. `own_exe` is the running launcher.
pub fn check_and_apply(dir: &Path, own_exe: &Path, game_version: Option<[u16; 4]>, log: &dyn Fn(&str)) -> Result<Outcome, String> {
    let installed = read_state(dir);
    let keys = trusted_keys(&installed);
    if keys.is_empty() {
        return Ok(Outcome::NotConfigured);
    }
    let source = installed.source.clone().unwrap_or_else(|| DEFAULT_SOURCE_PATH.to_string());
    let manifest_bytes = match http_get(&format!("{source}{MANIFEST}"), MAX_MANIFEST) {
        Ok(b) => b,
        Err(e) => return Ok(Outcome::Unreachable(e)),
    };
    let signature = match http_get(&format!("{source}{SIGNATURE}"), 1024) {
        Ok(b) => b,
        Err(e) => return Ok(Outcome::Unreachable(e)),
    };
    let signature = unhex(&String::from_utf8_lossy(&signature)).ok_or("the release signature is not hex")?;
    if !keys.iter().any(|k| crypto::verify(k, &manifest_bytes, &signature)) {
        return Err("the release is NOT signed with a trusted release key; it was ignored".to_string());
    }
    let manifest: Manifest = toml::from_str(&String::from_utf8_lossy(&manifest_bytes)).map_err(|e| format!("the signed release description does not parse: {e}"))?;
    if !check_manifest(&manifest, &installed)? {
        return Ok(Outcome::UpToDate(installed.label));
    }
    let game = game_version.map(version_text).unwrap_or_else(|| "unknown".into());
    if manifest.game_version != game {
        return Ok(Outcome::WrongGame(format!("{} is for game version {}, the game is {game}", manifest.label, manifest.game_version)));
    }
    log(&format!("update: release {} (serial {}) is newer than {} (serial {})", manifest.label, manifest.serial, installed.label, installed.serial));

    // Download and check every file first.
    let staging = dir.join("unseamless-coop").join("update");
    std::fs::create_dir_all(&staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut relaunch = false;
    for (i, f) in manifest.file.iter().enumerate() {
        let target = f.name.split('/').fold(dir.to_path_buf(), |p, seg| p.join(seg));
        if std::fs::read(&target).map(|b| sha256_hex(&b) == f.sha256).unwrap_or(false) {
            log(&format!("update: {} is already current", f.name));
            continue;
        }
        let bytes = http_get(&format!("{source}{}", f.name), MAX_FILE).map_err(|e| format!("downloading {}: {e}", f.name))?;
        if bytes.len() as u64 != f.size || sha256_hex(&bytes) != f.sha256 {
            return Err(format!("{} does not match the signed release description; nothing was installed", f.name));
        }
        let new = staging.join(format!("{i}.new"));
        std::fs::write(&new, &bytes).map_err(|e| format!("writing {}: {e}", new.display()))?;
        if f.name == LAUNCHER {
            relaunch = true;
        }
        staged.push((new, target));
    }

    // Settings next (they can still fail and stop the install before any file is swapped).
    let mut notes = Vec::new();
    if !manifest.settings.is_empty() {
        notes = apply_settings(dir, &manifest.settings)?;
    }

    // Swap the files in, the launcher last (renaming the running exe out of the way).
    staged.sort_by_key(|(_, target)| target == own_exe);
    for (new, target) in &staged {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if target == own_exe {
            let old = target.with_extension("exe.old");
            let _ = std::fs::remove_file(&old);
            move_file(target, &old)?;
        }
        move_file(new, target)?;
        log(&format!("update: installed {}", target.strip_prefix(dir).unwrap_or(target).display()));
    }
    let mut state = State {
        serial: manifest.serial,
        label: manifest.label.clone(),
        trusted_keys: installed.trusted_keys,
        source: installed.source,
    };
    if !manifest.trusted_keys.is_empty() {
        state.trusted_keys = manifest.trusted_keys.clone();
        notes.push(format!("now trusting {} release key(s) from this release", manifest.trusted_keys.len()));
    }
    if let Some(s) = &manifest.next_source {
        state.source = Some(s.clone());
        notes.push(format!("updates now come from {s}"));
    }
    write_state(dir, &state)?;
    Ok(Outcome::Updated { label: manifest.label, relaunch, notes })
}

/// Remove a `.old` launcher left by a self-update (best effort).
pub fn clean_old(own_exe: &Path) {
    let _ = std::fs::remove_file(own_exe.with_extension("exe.old"));
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    // SAFETY: two owned, NUL-terminated paths.
    unsafe { MoveFileExW(&HSTRING::from(from.as_os_str()), &HSTRING::from(to.as_os_str()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) }
        .map_err(|e| format!("moving {} to {}: {e}", from.display(), to.display()))
}

/// An HTTPS GET to [`SOURCE_HOST`] (redirects followed), at most `max` bytes. Anything but HTTP 200
/// is an error.
fn http_get(path: &str, max: usize) -> Result<Vec<u8>, String> {
    let (status, body) = https_request(SOURCE_HOST, "GET", path, "", &[], max)?;
    if status != 200 {
        return Err(format!("HTTP {status} for {path}"));
    }
    Ok(body)
}

/// One HTTPS request: `method` to `host` + `path`, with extra `headers` (CRLF-separated, may be
/// empty) and `body`. Returns the status code and at most `max` bytes of the response body.
pub fn https_request(host: &str, method: &str, path: &str, headers: &str, body: &[u8], max: usize) -> Result<(u32, Vec<u8>), String> {
    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a WinHTTP handle we opened and own.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let host_w = HSTRING::from(host);
    let object = HSTRING::from(path);
    let verb = HSTRING::from(method);
    let headers_w: Vec<u16> = headers.encode_utf16().collect();
    // SAFETY: WinHTTP's synchronous API; every handle is closed by `Handle`, every buffer outlives
    // the call that uses it.
    unsafe {
        let session = Handle(WinHttpOpen(w!("unseamless-coop-launcher"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(format!("cannot start WinHTTP: {}", windows::core::Error::from_thread()));
        }
        let connection = Handle(WinHttpConnect(session.0, &host_w, 443, 0));
        if connection.0.is_null() {
            return Err(format!("cannot reach {host}: {}", windows::core::Error::from_thread()));
        }
        let request = Handle(WinHttpOpenRequest(connection.0, &verb, &object, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() {
            return Err(format!("cannot make the request: {}", windows::core::Error::from_thread()));
        }
        let headers_arg = (!headers_w.is_empty()).then_some(headers_w.as_slice());
        let body_arg = (!body.is_empty()).then_some(body.as_ptr().cast::<c_void>());
        WinHttpSendRequest(request.0, headers_arg, body_arg, body.len() as u32, body.len() as u32, 0).map_err(|e| format!("request failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("no response: {e}"))?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&raw mut status).cast()), &mut len, std::ptr::null_mut())
            .map_err(|e| format!("no status: {e}"))?;
        let mut response = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).map_err(|e| format!("download broke off: {e}"))?;
            if read == 0 {
                break;
            }
            response.extend_from_slice(&chunk[..read as usize]);
            if response.len() > max {
                return Err(format!("the response from {host} is larger than expected"));
            }
        }
        Ok((status, response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(serial: u64, names: &[&str]) -> Manifest {
        Manifest {
            serial,
            label: "t".into(),
            game_version: "2.7.2.0".into(),
            trusted_keys: Vec::new(),
            next_source: None,
            file: names.iter().map(|n| FileEntry { name: (*n).into(), sha256: "ab".repeat(32), size: 10 }).collect(),
            settings: Settings::default(),
        }
    }

    #[test]
    fn a_signed_manifest_verifies_and_a_changed_one_does_not() {
        let (public, private) = crypto::new_exportable_key().unwrap();
        let text = toml::to_string(&manifest(2, &["unseamless_coop.dll"])).unwrap();
        let sig = crypto::sign_with_private_blob(&private, text.as_bytes()).unwrap();
        assert!(crypto::verify(&public, text.as_bytes(), &sig));
        assert!(!crypto::verify(&public, text.replace("serial = 2", "serial = 9").as_bytes(), &sig), "a changed manifest must fail");
        let (other, _) = crypto::new_exportable_key().unwrap();
        assert!(!crypto::verify(&other, text.as_bytes(), &sig), "another key must fail");
    }

    #[test]
    fn only_newer_releases_of_allowed_files_are_accepted() {
        let installed = State { serial: 3, label: "old".into(), ..Default::default() };
        assert_eq!(check_manifest(&manifest(4, &["unseamless_coop.dll", "assets/font.otf"]), &installed), Ok(true));
        assert_eq!(check_manifest(&manifest(3, &["unseamless_coop.dll"]), &installed), Ok(false));
        assert_eq!(check_manifest(&manifest(2, &[LAUNCHER]), &installed), Ok(false));
        for bad in ["unseamless-coop/unseamless_coop.toml", "Unseamless-Coop/update-state.toml", "../eldenring.exe", "a/../b", "a\\b", "/abs", "", "a//b"] {
            assert!(check_manifest(&manifest(9, &[bad]), &installed).is_err(), "{bad:?} must be refused");
        }
        let mut moved = manifest(9, &[]);
        moved.next_source = Some("/Someone/elsewhere/updates/".into());
        assert_eq!(check_manifest(&moved, &installed), Ok(true));
        moved.next_source = Some("/../x/".into());
        assert!(check_manifest(&moved, &installed).is_err());
    }

    #[test]
    fn the_manifest_round_trips_through_toml_with_settings() {
        let mut m = manifest(5, &["unseamless_coop.dll", LAUNCHER]);
        let mut debug = toml::Table::new();
        debug.insert("auto_session".into(), toml::Value::String("join".into()));
        m.settings.set.insert("debug".into(), toml::Value::Table(debug));
        m.settings.sealed = Some(seal(&Secret { log_webhook: Some("https://discord.com/api/webhooks/1/a".into()), ..Default::default() }, "GROUPPASSWORD").unwrap());
        m.trusted_keys = vec!["ab".repeat(72)];
        let text = toml::to_string(&m).unwrap();
        assert_eq!(toml::from_str::<Manifest>(&text).unwrap(), m);
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), vec![0, 1, 254, 255]);
    }

    #[test]
    fn settings_merge_into_the_config_and_never_touch_real_saves() {
        let dir = std::env::temp_dir().join(format!("usc-settings-test-{}", std::process::id()));
        let folder = dir.join("unseamless-coop");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("unseamless_coop.toml"), "[session]\npassword = \"GROUPPASSWORD\"\n\n[debug]\nenabled = true\n").unwrap();
        std::fs::write(folder.join("log_webhook.txt"), "https://discord.com/api/webhooks/1/old\nPartner\n").unwrap();

        let mut settings = Settings::default();
        let mut debug = toml::Table::new();
        debug.insert("auto_session".into(), toml::Value::String("join".into()));
        settings.set.insert("debug".into(), toml::Value::Table(debug));
        settings.sealed = Some(
            seal(&Secret { session_password: Some("NEWPASSWORD1".into()), log_webhook: Some("https://discord.com/api/webhooks/2/new".into()) }, "GROUPPASSWORD").unwrap(),
        );
        let notes = apply_settings(&dir, &settings).unwrap();
        assert!(notes.iter().any(|n| n.contains("auto_session")));
        let config: toml::Table = toml::from_str(&std::fs::read_to_string(folder.join("unseamless_coop.toml")).unwrap()).unwrap();
        assert_eq!(config["debug"]["auto_session"].as_str(), Some("join"));
        assert_eq!(config["debug"]["enabled"].as_bool(), Some(true), "other keys stay");
        assert_eq!(config["session"]["password"].as_str(), Some("NEWPASSWORD1"));
        assert_eq!(std::fs::read_to_string(folder.join("log_webhook.txt")).unwrap(), "https://discord.com/api/webhooks/2/new\nPartner\n");

        // Sealed with the old password now fails; a release can never point saves at a real save.
        assert!(apply_settings(&dir, &settings).is_err(), "the next release must be sealed with the new password");
        let mut save = toml::Table::new();
        save.insert("file_extension".into(), toml::Value::String("co2".into()));
        let mut bad = Settings::default();
        bad.set.insert("save".into(), toml::Value::Table(save));
        assert!(apply_settings(&dir, &bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_nested_settings_table_replaces_the_whole_table() {
        // A host's config: its own session-creating probes are on.
        let mut config: toml::Table = toml::from_str(
            "[debug]
enabled = true

[debug.probes]
drive_create = true
drive_fire_solo = true
snapshot_secs = 5
",
        )
        .unwrap();
        let set: toml::Table =
            toml::from_str("[debug]
auto_session = \"join\"

[debug.probes]
drive_join = true
snapshot_secs = 30
").unwrap();
        let notes = merge_settings(&mut config, &set).unwrap();

        let probes = config["debug"]["probes"].as_table().unwrap();
        let mut keys: Vec<&str> = probes.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["drive_join", "snapshot_secs"], "the old probes are gone, not merged");
        assert_eq!(probes["drive_join"].as_bool(), Some(true));
        assert_eq!(probes["snapshot_secs"].as_integer(), Some(30));
        assert_eq!(config["debug"]["enabled"].as_bool(), Some(true), "other keys of the section stay");
        assert_eq!(config["debug"]["auto_session"].as_str(), Some("join"));
        assert_eq!(notes.iter().filter(|n| n.starts_with("set debug.probes = ")).count(), 1, "{notes:?}");
        assert_eq!(notes.len(), 2, "{notes:?}");
    }
}
