//! `unseamless_release`: sign builds for the launcher's self-update (run on the release owner's PC).
//!
//! ```text
//! unseamless_release key     create the release keys (once) and write their public halves to
//!                            crates/launcher/release-key.pub; rebuild afterwards
//! unseamless_release pack [--label TEXT] [--config FILE] [--out DIR] [--backup-key FILE]
//!                            sign the current release build: the files publish.ps1 pushes to the
//!                            fork's `updates` branch, and a first-install zip for a friend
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
//! **Settings.** `dist/friend-settings.toml` (optional, private) holds what friends' configs should
//! carry: `[set.<section>]` tables merged into their config, and a `[secret]` table
//! (`session_password`, `log_webhook`) sealed with the group's current co-op password (read from
//! `--config`, the release owner's own config) because releases are public. The log channel in
//! `dist/discord-webhook.txt` rides along sealed by default. Every release carries them; applying
//! them again is a no-op. The friend zip gets them applied directly.
//!
//! **Output** (in `dist/`, git-ignored): `release-<serial>/` (the files, `update.toml`,
//! `update.toml.sig`) and `friend-<serial>.zip` (the first install: it holds the co-op password and
//! the log channel, so it is private; after it, everything reaches friends through updates).

#[allow(dead_code)] // the release tool uses only part of the launcher's modules
#[path = "crypto.rs"]
mod crypto;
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
        _ => Err("usage: unseamless_release key | pack [--label TEXT] [--config FILE] [--out DIR] [--backup-key FILE]".to_string()),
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

fn group_password(config: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let table: toml::Table = toml::from_str(&text).map_err(|e| format!("{}: {e}", config.display()))?;
    table
        .get("session")
        .and_then(|s| s.get("password"))
        .and_then(|v| v.as_str())
        .filter(|p| p.len() >= 8)
        .map(str::to_string)
        .ok_or_else(|| format!("{} has no co-op password", config.display()))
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
    let password = group_password(&config)?;

    let friend_settings: FriendSettings = match std::fs::read_to_string(dist.join("friend-settings.toml")) {
        Ok(text) => toml::from_str(&text).map_err(|e| format!("dist/friend-settings.toml: {e}"))?,
        Err(_) => FriendSettings::default(),
    };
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
    let files = [("unseamless_coop.dll", &dll), (update::LAUNCHER, &launcher)];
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
    std::fs::copy(&config, friend.join("unseamless-coop").join("unseamless_coop.toml")).map_err(|e| e.to_string())?;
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
    println!("Release files: {}", release.display());
    println!("First install for a friend (send privately, once): {}", zip.display());
    Ok(())
}

fn friend_readme(label: &str, logs_sent: bool) -> String {
    let logs = if logs_sent {
        "- After each session the launcher sends that session's logs to the group's
  private Discord log channel: nothing to collect or send by hand. They show
  your Steam ID and your Windows user name (in file paths). To stop it,
  delete unseamless-coop\\log_webhook.txt."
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
{logs}
- Do not share this zip: it holds your group's co-op password and log channel.
"
    )
}
