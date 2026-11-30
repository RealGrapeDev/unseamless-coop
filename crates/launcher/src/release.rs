//! `unseamless_release`: sign builds for the launcher's self-update (run on the release owner's PC).
//!
//! ```text
//! unseamless_release key                     create the release key (once) and write its public half
//!                                            to crates/launcher/release-key.pub; rebuild afterwards
//! unseamless_release pack [--label TEXT] [--config FILE] [--out DIR]
//!                                            sign the current release build: the files to upload as a
//!                                            GitHub release, and a first-install zip for a friend
//! ```
//!
//! The key is an ECDSA P-256 key **persisted in the Windows key store of the current user** (the
//! Microsoft Software Key Storage Provider, name [`KEY_NAME`]), created non-exportable: Windows signs
//! with it but never hands the private half out, so it cannot be copied off this PC by accident.
//! Only the public half goes into the repo and into every launcher. Losing it (a reinstalled
//! Windows) means making a new key and sending friends a new first-install zip once.
//!
//! `pack` (from `dist/` in the repo, git-ignored) writes:
//! - `release-<serial>/`: `unseamless_coop.dll`, `unseamless_launcher.exe`, `update.toml` (files,
//!   sizes, SHA-256, a serial one higher than the last), `update.toml.sig`. `scripts/win/publish.ps1`
//!   pushes them to the fork's `updates` branch; every friend's launcher picks them up at its next
//!   start.
//! - `friend-<serial>.zip`: the first install (the launcher, the DLL, the config with the co-op
//!   password, the update state, a README). Send it privately once; never publish it (the password).

#[allow(dead_code)] // the release tool uses only part of the launcher's update module
#[path = "update.rs"]
mod update;

use std::path::PathBuf;
use std::process::Command;

use sha2::{Digest, Sha256};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM, CERT_KEY_SPEC, MS_KEY_STORAGE_PROVIDER, NCRYPT_FLAGS,
    NCRYPT_HANDLE, NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE, NCryptCreatePersistedKey, NCryptExportKey,
    NCryptFinalizeKey, NCryptFreeObject, NCryptOpenKey, NCryptOpenStorageProvider, NCryptSignHash,
};
use windows::core::w;

/// The key's name in the current user's key store.
const KEY_NAME: windows::core::PCWSTR = w!("unseamless-coop-release");
const KEY_NAME_TEXT: &str = "unseamless-coop-release";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("key") => cmd_key(),
        Some("pack") => cmd_pack(&args[1..]),
        _ => Err("usage: unseamless_release key | pack [--label TEXT] [--config FILE] [--out DIR]".to_string()),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// The repo, from where this tool is built (`<repo>/target/<triple>/release/`).
fn repo_root() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.ancestors().nth(4).ok_or("cannot find the repo from the tool's location")?.to_path_buf();
    if root.join("Cargo.toml").is_file() && root.join("crates").join("launcher").is_dir() {
        Ok(root)
    } else {
        Err(format!("{} does not look like the unseamless-coop repo", root.display()))
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

// ---- the key ------------------------------------------------------------------------------------

struct Key(NCRYPT_KEY_HANDLE, NCRYPT_PROV_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: handles we opened and own.
        unsafe {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.0.0));
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.1.0));
        }
    }
}

/// Open the persisted key; with `create`, make it first if there is none.
fn open_key(create: bool) -> Result<(Key, bool), String> {
    // SAFETY: NCrypt calls with handles owned by `Key`.
    unsafe {
        let mut provider = NCRYPT_PROV_HANDLE::default();
        NCryptOpenStorageProvider(&mut provider, MS_KEY_STORAGE_PROVIDER, 0).map_err(|e| format!("key store: {e}"))?;
        let mut key = NCRYPT_KEY_HANDLE::default();
        if NCryptOpenKey(provider, &mut key, KEY_NAME, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0)).is_ok() {
            return Ok((Key(key, provider), false));
        }
        if !create {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(provider.0));
            return Err(format!("there is no release key {KEY_NAME_TEXT:?} on this PC; run `unseamless_release key` first"));
        }
        NCryptCreatePersistedKey(provider, &mut key, BCRYPT_ECDSA_P256_ALGORITHM, KEY_NAME, CERT_KEY_SPEC(0), NCRYPT_FLAGS(0))
            .map_err(|e| format!("creating the key: {e}"))?;
        // Not exportable: no export policy is set, and the provider's default is none.
        NCryptFinalizeKey(key, NCRYPT_FLAGS(0)).map_err(|e| format!("finishing the key: {e}"))?;
        Ok((Key(key, provider), true))
    }
}

fn public_blob(key: &Key) -> Result<Vec<u8>, String> {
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

fn sign(key: &Key, data: &[u8]) -> Result<Vec<u8>, String> {
    let hash = Sha256::digest(data);
    // SAFETY: as `public_blob`.
    unsafe {
        let mut size = 0u32;
        NCryptSignHash(key.0, None, &hash, None, &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        let mut sig = vec![0u8; size as usize];
        NCryptSignHash(key.0, None, &hash, Some(&mut sig), &mut size, NCRYPT_FLAGS(0)).map_err(|e| e.to_string())?;
        sig.truncate(size as usize);
        Ok(sig)
    }
}

fn cmd_key() -> Result<(), String> {
    let root = repo_root()?;
    let (key, created) = open_key(true)?;
    let blob = public_blob(&key)?;
    let file = root.join("crates").join("launcher").join("release-key.pub");
    std::fs::write(&file, format!("{}\n", update::hex(&blob))).map_err(|e| format!("writing {}: {e}", file.display()))?;
    println!(
        "{} the release key {KEY_NAME_TEXT:?} (fingerprint {}).",
        if created { "Created" } else { "Found" },
        &update::sha256_hex(&blob)[..16]
    );
    println!("Public key written to {}.", file.display());
    println!("Rebuild (cargo build --release) so the launcher carries it.");
    Ok(())
}

// ---- packing ------------------------------------------------------------------------------------

fn cmd_pack(args: &[String]) -> Result<(), String> {
    let root = repo_root()?;
    let bin = std::env::current_exe().map_err(|e| e.to_string())?.parent().unwrap().to_path_buf();
    let out = flag(args, "--out").map(PathBuf::from).unwrap_or_else(|| root.join("dist"));
    let config = flag(args, "--config").map(PathBuf::from).unwrap_or_else(|| root.join("run").join("unseamless-coop").join("unseamless_coop.toml"));
    let (key, _) = open_key(false)?;
    let blob = public_blob(&key)?;

    // The launcher being shipped must trust this key, or friends could never take the next update.
    let launcher = std::fs::read(bin.join("unseamless_launcher.exe")).map_err(|e| format!("unseamless_launcher.exe: {e}"))?;
    let needle = update::hex(&blob);
    if !launcher.windows(needle.len()).any(|w| w == needle.as_bytes()) {
        return Err("the built launcher does not carry this release key: run `unseamless_release key`, then `cargo build --release`".to_string());
    }
    let dll = std::fs::read(bin.join("unseamless_coop.dll")).map_err(|e| format!("unseamless_coop.dll: {e}"))?;
    if !config.is_file() {
        return Err(format!("no config to give the friend at {}", config.display()));
    }

    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let last_file = out.join("last-serial.txt");
    let last: u64 = std::fs::read_to_string(&last_file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    let serial = last + 1;
    let commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(&root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "nogit".into());
    let label = flag(args, "--label").unwrap_or_else(|| format!("build {serial} ({commit})"));

    // The release (public).
    let release = out.join(format!("release-{serial}"));
    if release.exists() {
        return Err(format!("{} already exists", release.display()));
    }
    std::fs::create_dir_all(&release).map_err(|e| e.to_string())?;
    let files = [("unseamless_coop.dll", &dll), ("unseamless_launcher.exe", &launcher)];
    let manifest = update::Manifest {
        serial,
        label: label.clone(),
        game_version: update::version_text(update::GAME_VERSION),
        file: files
            .iter()
            .map(|(name, bytes)| update::FileEntry { name: (*name).into(), sha256: update::sha256_hex(bytes), size: bytes.len() as u64 })
            .collect(),
    };
    let manifest_text = toml::to_string(&manifest).map_err(|e| e.to_string())?;
    let signature = sign(&key, manifest_text.as_bytes())?;
    if !update::verify(&blob, manifest_text.as_bytes(), &signature) {
        return Err("the new signature does not verify (nothing was written)".to_string());
    }
    for (name, bytes) in files {
        std::fs::write(release.join(name), bytes).map_err(|e| e.to_string())?;
    }
    std::fs::write(release.join(update::MANIFEST), &manifest_text).map_err(|e| e.to_string())?;
    std::fs::write(release.join(update::SIGNATURE), update::hex(&signature)).map_err(|e| e.to_string())?;

    // The first install for a friend (private: it holds the co-op password).
    let friend_root = out.join(format!("friend-{serial}"));
    let friend = friend_root.join("Unseamless Co-op");
    std::fs::create_dir_all(friend.join("unseamless-coop")).map_err(|e| e.to_string())?;
    for (name, bytes) in files {
        std::fs::write(friend.join(name), bytes).map_err(|e| e.to_string())?;
    }
    std::fs::copy(&config, friend.join("unseamless-coop").join("unseamless_coop.toml")).map_err(|e| e.to_string())?;
    update::write_state(&friend, &update::State { serial, label: label.clone() })?;
    std::fs::write(friend.join("README.txt"), friend_readme(&label)).map_err(|e| e.to_string())?;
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

    println!("Release {label} (serial {serial}) signed.");
    println!();
    println!("Release files (publish.ps1 pushes these to the updates branch):");
    for name in ["unseamless_coop.dll", "unseamless_launcher.exe", update::MANIFEST, update::SIGNATURE] {
        println!("  {}", release.join(name).display());
    }
    println!();
    println!("First install for a friend (send privately, once; it holds the co-op password):");
    println!("  {}", zip.display());
    Ok(())
}

fn friend_readme(label: &str) -> String {
    format!(
        "Unseamless Co-op ({label}) - test build, friends only
=====================================================

1. Unzip this folder anywhere (not into the game folder).
2. Start Steam.
3. Double-click unseamless_launcher.exe.

The launcher finds ELDEN RING through Steam (version 2.7.2.0 is needed),
updates itself when a newer test build is out, and starts the game with the
mod. Nothing in your game folder is changed.

- Windows may warn the first time (\"Windows protected your PC\"): the
  program is not signed by a company. Click \"More info\", then \"Run anyway\".
- The mod plays on its own save file (ER0000.uco). Your normal save (.sl2)
  and a Seamless Co-op save (.co2) are not used.
- Updates come only from the RealGrapeDev/unseamless-coop updates branch,
  and only if they are signed with the release key; anything else is ignored.
- Something wrong? Close the game and send the unseamless-coop folder's
  launcher.log and logs\\ folder.
- Do not share this zip: the config inside holds your group's co-op password.
"
    )
}
