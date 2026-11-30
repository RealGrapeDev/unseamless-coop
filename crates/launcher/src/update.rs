//! Signed self-update for the standalone launcher (shared with the release tool).
//!
//! On every start the launcher fetches `update.toml` and `update.toml.sig` from the fork's `updates`
//! branch ([`SOURCE_HOST`], [`SOURCE_PATH`]; `scripts/win/publish.ps1` force-pushes each signed build
//! there as one commit). The signature is ECDSA P-256 over the SHA-256 of the manifest
//! bytes, made by the release tool with a key that lives in the release owner's Windows key store
//! and cannot be exported; the launcher carries only the public half ([`PUBLIC_KEY_HEX`]). A
//! manifest that does not verify is ignored. One that does lists each file with its size and
//! SHA-256, and a serial that must be higher than the installed one (an old signed release cannot
//! be served again to roll a friend back).
//!
//! Only [`UPDATABLE`] files are ever written, all into the launcher's own folder: the player's
//! config, saves and game folder are never touched. Everything is downloaded and checked first,
//! then swapped in. A launcher replacing itself renames its running exe to `.old` (Windows allows
//! renaming a running exe, not overwriting it) and starts the new one.
//!
//! No network, a missing release or a failed check never stops play: the installed build runs.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptImportKeyPair,
    BCryptOpenAlgorithmProvider, BCryptVerifySignature,
};
use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows::core::{HSTRING, PCWSTR, w};

/// Where releases come from: the fork's `updates` branch, served raw by GitHub (its CDN may lag a
/// push by a few minutes; a manifest and files out of step fail the hash check and retry next start).
pub const SOURCE_HOST: &str = "raw.githubusercontent.com";
pub const SOURCE_PATH: &str = "/RealGrapeDev/unseamless-coop/updates/";
pub const MANIFEST: &str = "update.toml";
pub const SIGNATURE: &str = "update.toml.sig";
/// The installed release, next to the config: `unseamless-coop/update-state.toml`.
pub const STATE: &str = "update-state.toml";
/// The only files an update may write.
pub const UPDATABLE: [&str; 2] = ["unseamless_coop.dll", "unseamless_launcher.exe"];
/// The game version this build's addresses are for (docs/PORT-2.7.2.0.md). A release made for
/// another version is not installed.
pub const GAME_VERSION: [u16; 4] = [2, 7, 2, 0];
/// The release public key: a `BCRYPT_ECCPUBLIC_BLOB` (P-256) in hex, written by
/// `unseamless_release key`. Anything else in the file (a `#` placeholder) switches updating off.
pub const PUBLIC_KEY_HEX: &str = include_str!("../release-key.pub");

const MAX_MANIFEST: usize = 64 * 1024;
const MAX_FILE: usize = 64 * 1024 * 1024;

/// The signed release description (`update.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Strictly increasing per release; the launcher installs only a higher one.
    pub serial: u64,
    /// Human label ("0.12.0 port.3"), shown in the log.
    pub label: String,
    /// The game version the build is for, as `2.7.2.0`.
    pub game_version: String,
    pub file: Vec<FileEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// What is installed (`update-state.toml`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub serial: u64,
    pub label: String,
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
    Updated { label: String, relaunch: bool },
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

/// The embedded public key, or `None` when this build has none.
pub fn public_key() -> Option<Vec<u8>> {
    let text = PUBLIC_KEY_HEX.trim();
    if text.is_empty() || text.starts_with('#') {
        return None;
    }
    unhex(text).filter(|k| k.len() == 72) // 8-byte header + 32-byte X + 32-byte Y
}

/// Verify an ECDSA P-256 signature (`r || s`, 64 bytes) over the SHA-256 of `data`.
pub fn verify(public_key: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let hash = Sha256::digest(data);
    // SAFETY: BCrypt calls on buffers that outlive them; both handles are released on every path.
    unsafe {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_ECDSA_P256_ALGORITHM, PCWSTR::null(), BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0))
            .is_err()
        {
            return false;
        }
        let mut key = BCRYPT_KEY_HANDLE::default();
        let ok = BCryptImportKeyPair(alg, None, BCRYPT_ECCPUBLIC_BLOB, &mut key, public_key, 0).is_ok()
            && BCryptVerifySignature(key, None, &hash, signature, BCRYPT_FLAGS(0)).is_ok();
        if !key.is_invalid() {
            let _ = BCryptDestroyKey(key);
        }
        let _ = BCryptCloseAlgorithmProvider(alg, 0);
        ok
    }
}

/// Check the parts of a verified manifest that do not need the network: what it may write and
/// whether it is new. `Err` names what is wrong.
pub fn check_manifest(m: &Manifest, installed: &State) -> Result<bool, String> {
    if m.file.is_empty() {
        return Err("the release lists no files".to_string());
    }
    for f in &m.file {
        if !UPDATABLE.contains(&f.name.as_str()) {
            return Err(format!("the release lists {:?}, which an update may not write", f.name));
        }
        if f.size as usize > MAX_FILE || f.sha256.len() != 64 || unhex(&f.sha256).is_none() {
            return Err(format!("the release entry for {} is malformed", f.name));
        }
    }
    Ok(m.serial > installed.serial)
}

/// Read the installed state (`serial 0` when there is none).
pub fn read_state(dir: &Path) -> State {
    std::fs::read_to_string(dir.join("unseamless-coop").join(STATE))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn write_state(dir: &Path, state: &State) -> Result<(), String> {
    let folder = dir.join("unseamless-coop");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let text = toml::to_string(state).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(STATE), text).map_err(|e| e.to_string())
}

/// Check for a newer release and install it into `dir` (the launcher's folder). `log` receives
/// one line per step. `own_exe` is the running launcher.
pub fn check_and_apply(dir: &Path, own_exe: &Path, log: &dyn Fn(&str)) -> Result<Outcome, String> {
    let Some(key) = public_key() else { return Ok(Outcome::NotConfigured) };
    let installed = read_state(dir);
    let manifest_bytes = match http_get(&format!("{SOURCE_PATH}{MANIFEST}"), MAX_MANIFEST) {
        Ok(b) => b,
        Err(e) => return Ok(Outcome::Unreachable(e)),
    };
    let signature = match http_get(&format!("{SOURCE_PATH}{SIGNATURE}"), 1024) {
        Ok(b) => b,
        Err(e) => return Ok(Outcome::Unreachable(e)),
    };
    let signature = unhex(&String::from_utf8_lossy(&signature)).ok_or("the release signature is not hex")?;
    if !verify(&key, &manifest_bytes, &signature) {
        return Err("the release is NOT signed with the release key; it was ignored".to_string());
    }
    let manifest: Manifest = toml::from_str(&String::from_utf8_lossy(&manifest_bytes))
        .map_err(|e| format!("the signed release description does not parse: {e}"))?;
    if !check_manifest(&manifest, &installed)? {
        return Ok(Outcome::UpToDate(installed.label));
    }
    if manifest.game_version != version_text(GAME_VERSION) {
        return Ok(Outcome::WrongGame(format!("{} is for game version {}", manifest.label, manifest.game_version)));
    }
    log(&format!("update: release {} (serial {}) is newer than {} (serial {})", manifest.label, manifest.serial, installed.label, installed.serial));

    // Download and check everything first.
    let staging = dir.join("unseamless-coop").join("update");
    std::fs::create_dir_all(&staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut relaunch = false;
    for f in &manifest.file {
        let target = dir.join(&f.name);
        if std::fs::read(&target).map(|b| sha256_hex(&b) == f.sha256).unwrap_or(false) {
            log(&format!("update: {} is already current", f.name));
            continue;
        }
        let bytes = http_get(&format!("{SOURCE_PATH}{}", f.name), MAX_FILE).map_err(|e| format!("downloading {}: {e}", f.name))?;
        if bytes.len() as u64 != f.size || sha256_hex(&bytes) != f.sha256 {
            return Err(format!("{} does not match the signed release description; nothing was installed", f.name));
        }
        let new = staging.join(format!("{}.new", f.name));
        std::fs::write(&new, &bytes).map_err(|e| format!("writing {}: {e}", new.display()))?;
        if f.name == "unseamless_launcher.exe" {
            relaunch = true;
        }
        staged.push((new, target));
    }

    // Swap in: the DLL first, the launcher last (renaming the running exe out of the way).
    staged.sort_by_key(|(_, target)| target.file_name().map(|n| n == "unseamless_launcher.exe"));
    for (new, target) in &staged {
        if target.file_name().map(|n| n == "unseamless_launcher.exe").unwrap_or(false) && target == own_exe {
            let old = target.with_extension("exe.old");
            let _ = std::fs::remove_file(&old);
            move_file(target, &old)?;
        }
        move_file(new, target)?;
        log(&format!("update: installed {}", target.file_name().unwrap_or_default().to_string_lossy()));
    }
    write_state(dir, &State { serial: manifest.serial, label: manifest.label.clone() })?;
    Ok(Outcome::Updated { label: manifest.label, relaunch })
}

/// Remove a `.old` launcher left by a self-update (best effort).
pub fn clean_old(own_exe: &Path) {
    let _ = std::fs::remove_file(own_exe.with_extension("exe.old"));
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    // SAFETY: two owned, NUL-terminated paths.
    unsafe {
        MoveFileExW(&HSTRING::from(from.as_os_str()), &HSTRING::from(to.as_os_str()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    }
    .map_err(|e| format!("moving {} to {}: {e}", from.display(), to.display()))
}

/// An HTTPS GET to [`SOURCE_HOST`] (redirects followed, as GitHub release downloads need), at
/// most `max` bytes.
fn http_get(path: &str, max: usize) -> Result<Vec<u8>, String> {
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
    let host = HSTRING::from(SOURCE_HOST);
    let object = HSTRING::from(path);
    // SAFETY: WinHTTP's synchronous API; every handle is closed by `Handle`, every buffer outlives
    // the call that uses it.
    unsafe {
        let session = Handle(WinHttpOpen(w!("unseamless-coop-updater"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(format!("cannot start WinHTTP: {}", windows::core::Error::from_thread()));
        }
        let connection = Handle(WinHttpConnect(session.0, &host, 443, 0));
        if connection.0.is_null() {
            return Err(format!("cannot reach {SOURCE_HOST}: {}", windows::core::Error::from_thread()));
        }
        let request = Handle(WinHttpOpenRequest(connection.0, w!("GET"), &object, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() {
            return Err(format!("cannot make the request: {}", windows::core::Error::from_thread()));
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|e| format!("request failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("no response: {e}"))?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("no status: {e}"))?;
        if status != 200 {
            return Err(format!("HTTP {status} for {path}"));
        }
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).map_err(|e| format!("download broke off: {e}"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > max {
                return Err(format!("{path} is larger than expected"));
            }
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::Cryptography::{BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptSignHash};

    /// A throwaway P-256 key: (public blob, sign function).
    fn throwaway_key() -> (Vec<u8>, impl Fn(&[u8]) -> Vec<u8>) {
        // SAFETY: test-only BCrypt calls; the handles are kept alive by the returned closure.
        unsafe {
            let mut alg = BCRYPT_ALG_HANDLE::default();
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_ECDSA_P256_ALGORITHM, PCWSTR::null(), BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok().unwrap();
            let mut key = BCRYPT_KEY_HANDLE::default();
            BCryptGenerateKeyPair(alg, &mut key, 256, 0).ok().unwrap();
            BCryptFinalizeKeyPair(key, 0).ok().unwrap();
            let mut size = 0u32;
            BCryptExportKey(key, None, BCRYPT_ECCPUBLIC_BLOB, None, &mut size, 0).ok().unwrap();
            let mut public = vec![0u8; size as usize];
            BCryptExportKey(key, None, BCRYPT_ECCPUBLIC_BLOB, Some(&mut public), &mut size, 0).ok().unwrap();
            let key = key.0 as usize;
            let sign = move |data: &[u8]| {
                let hash = Sha256::digest(data);
                let key = BCRYPT_KEY_HANDLE(key as *mut c_void);
                let mut size = 0u32;
                BCryptSignHash(key, None, &hash, None, &mut size, BCRYPT_FLAGS(0)).ok().unwrap();
                let mut sig = vec![0u8; size as usize];
                BCryptSignHash(key, None, &hash, Some(&mut sig), &mut size, BCRYPT_FLAGS(0)).ok().unwrap();
                sig
            };
            (public, sign)
        }
    }

    #[test]
    fn a_signed_manifest_verifies_and_a_changed_one_does_not() {
        let (public, sign) = throwaway_key();
        assert_eq!(public.len(), 72);
        let manifest = b"serial = 2\nlabel = \"x\"\ngame_version = \"2.7.2.0\"\n";
        let sig = sign(manifest);
        assert!(verify(&public, manifest, &sig));
        let mut changed = manifest.to_vec();
        changed[9] = b'9';
        assert!(!verify(&public, &changed, &sig), "a changed manifest must fail");
        let (other, _) = throwaway_key();
        assert!(!verify(&other, manifest, &sig), "another key must fail");
    }

    fn manifest(serial: u64, names: &[&str]) -> Manifest {
        Manifest {
            serial,
            label: "t".into(),
            game_version: "2.7.2.0".into(),
            file: names.iter().map(|n| FileEntry { name: (*n).into(), sha256: "ab".repeat(32), size: 10 }).collect(),
        }
    }

    #[test]
    fn only_newer_releases_of_the_two_files_are_accepted() {
        let installed = State { serial: 3, label: "old".into() };
        assert_eq!(check_manifest(&manifest(4, &["unseamless_coop.dll"]), &installed), Ok(true));
        assert_eq!(check_manifest(&manifest(3, &["unseamless_coop.dll"]), &installed), Ok(false));
        assert_eq!(check_manifest(&manifest(2, &["unseamless_launcher.exe"]), &installed), Ok(false));
        assert!(check_manifest(&manifest(9, &["unseamless_coop.toml"]), &installed).is_err());
        assert!(check_manifest(&manifest(9, &["..\\eldenring.exe"]), &installed).is_err());
        assert!(check_manifest(&manifest(9, &[]), &installed).is_err());
    }

    #[test]
    fn the_manifest_round_trips_through_toml() {
        let m = manifest(5, &["unseamless_coop.dll", "unseamless_launcher.exe"]);
        let text = toml::to_string(&m).unwrap();
        assert_eq!(toml::from_str::<Manifest>(&text).unwrap(), m);
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])).unwrap(), vec![0, 1, 254, 255]);
    }
}
