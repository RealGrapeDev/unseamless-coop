//! The cryptography the launcher and the release tool share, all from Windows' own CNG (BCrypt):
//! ECDSA P-256 signatures (releases), AES-256-GCM with a PBKDF2-SHA256 key (settings that must not
//! be public: they ride in the public release encrypted with the group's co-op password), and
//! random bytes. Nothing here is home-made: these are the system's implementations.

use std::ffi::c_void;

use sha2::{Digest, Sha256};
use windows::Win32::Security::Cryptography::{
    BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_ALG_HANDLE_HMAC_FLAG, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
    BCRYPT_CHAIN_MODE_GCM, BCRYPT_CHAINING_MODE, BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECCPUBLIC_BLOB,
    BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_FLAGS, BCRYPT_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS,
    BCRYPT_SHA256_ALGORITHM, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptCloseAlgorithmProvider, BCryptDecrypt,
    BCryptDeriveKeyPBKDF2, BCryptDestroyKey, BCryptEncrypt, BCryptExportKey, BCryptFinalizeKeyPair,
    BCryptGenRandom, BCryptGenerateKeyPair, BCryptGenerateSymmetricKey, BCryptImportKeyPair,
    BCryptOpenAlgorithmProvider, BCryptSetProperty, BCryptSignHash, BCryptVerifySignature,
};
use windows::core::PCWSTR;

/// PBKDF2 rounds for the settings key (slow on purpose: the password is short).
pub const PBKDF2_ROUNDS: u64 = 300_000;

struct Alg(BCRYPT_ALG_HANDLE);
impl Drop for Alg {
    fn drop(&mut self) {
        // SAFETY: a provider handle we opened.
        unsafe {
            let _ = BCryptCloseAlgorithmProvider(self.0, 0);
        }
    }
}
struct Key(BCRYPT_KEY_HANDLE);
impl Drop for Key {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: a key handle we created.
            unsafe {
                let _ = BCryptDestroyKey(self.0);
            }
        }
    }
}

fn open(alg: PCWSTR, flags: BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS) -> Option<Alg> {
    let mut h = BCRYPT_ALG_HANDLE::default();
    // SAFETY: out-parameter handle, owned by `Alg`.
    unsafe { BCryptOpenAlgorithmProvider(&mut h, alg, PCWSTR::null(), flags) }.ok().ok()?;
    Some(Alg(h))
}

/// Verify an ECDSA P-256 signature (`r || s`, 64 bytes) over the SHA-256 of `data`.
pub fn verify(public_key: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let hash = Sha256::digest(data);
    let Some(alg) = open(BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)) else { return false };
    let mut key = Key(BCRYPT_KEY_HANDLE::default());
    // SAFETY: buffers outlive the calls; the key is released by `Key`.
    unsafe {
        BCryptImportKeyPair(alg.0, None, BCRYPT_ECCPUBLIC_BLOB, &mut key.0, public_key, 0).is_ok()
            && BCryptVerifySignature(key.0, None, &hash, signature, BCRYPT_FLAGS(0)).is_ok()
    }
}

/// A new exportable P-256 key pair: (public blob, private blob). For the backup release key, whose
/// private half the release owner keeps somewhere safe.
pub fn new_exportable_key() -> Result<(Vec<u8>, Vec<u8>), String> {
    let alg = open(BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok_or("no ECDSA provider")?;
    let mut key = Key(BCRYPT_KEY_HANDLE::default());
    // SAFETY: size query, then export into a buffer of that size.
    unsafe {
        BCryptGenerateKeyPair(alg.0, &mut key.0, 256, 0).ok().map_err(|e| e.to_string())?;
        BCryptFinalizeKeyPair(key.0, 0).ok().map_err(|e| e.to_string())?;
        let export = |kind: PCWSTR| -> Result<Vec<u8>, String> {
            let mut size = 0u32;
            BCryptExportKey(key.0, None, kind, None, &mut size, 0).ok().map_err(|e| e.to_string())?;
            let mut out = vec![0u8; size as usize];
            BCryptExportKey(key.0, None, kind, Some(&mut out), &mut size, 0).ok().map_err(|e| e.to_string())?;
            out.truncate(size as usize);
            Ok(out)
        };
        Ok((export(BCRYPT_ECCPUBLIC_BLOB)?, export(BCRYPT_ECCPRIVATE_BLOB)?))
    }
}

/// Sign the SHA-256 of `data` with a private P-256 blob (the backup key).
pub fn sign_with_private_blob(private_key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    let hash = Sha256::digest(data);
    let alg = open(BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0)).ok_or("no ECDSA provider")?;
    let mut key = Key(BCRYPT_KEY_HANDLE::default());
    // SAFETY: as above.
    unsafe {
        BCryptImportKeyPair(alg.0, None, BCRYPT_ECCPRIVATE_BLOB, &mut key.0, private_key, 0).ok().map_err(|e| format!("the backup key does not load: {e}"))?;
        let mut size = 0u32;
        BCryptSignHash(key.0, None, &hash, None, &mut size, BCRYPT_FLAGS(0)).ok().map_err(|e| e.to_string())?;
        let mut sig = vec![0u8; size as usize];
        BCryptSignHash(key.0, None, &hash, Some(&mut sig), &mut size, BCRYPT_FLAGS(0)).ok().map_err(|e| e.to_string())?;
        sig.truncate(size as usize);
        Ok(sig)
    }
}

/// `n` random bytes from the system RNG.
pub fn random(n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    // SAFETY: fills our buffer.
    let _ = unsafe { BCryptGenRandom(None, &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    out
}

/// A 32-byte key from a password: PBKDF2-HMAC-SHA256.
pub fn password_key(password: &str, salt: &[u8]) -> Option<[u8; 32]> {
    let prf = open(BCRYPT_SHA256_ALGORITHM, BCRYPT_ALG_HANDLE_HMAC_FLAG)?;
    let mut out = [0u8; 32];
    // SAFETY: input and output buffers outlive the call.
    unsafe { BCryptDeriveKeyPBKDF2(prf.0, Some(password.as_bytes()), Some(salt), PBKDF2_ROUNDS, &mut out, 0) }.ok().ok()?;
    Some(out)
}

fn gcm_key(key: &[u8; 32]) -> Option<(Alg, Key)> {
    let alg = open(BCRYPT_AES_ALGORITHM, BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0))?;
    // The chaining-mode property takes the mode's name as a NUL-terminated UTF-16 byte string.
    // SAFETY: BCRYPT_CHAIN_MODE_GCM is a static NUL-terminated wide string.
    let mode: Vec<u8> = unsafe { BCRYPT_CHAIN_MODE_GCM.as_wide() }.iter().chain([&0u16]).flat_map(|u| u.to_le_bytes()).collect();
    let mut k = Key(BCRYPT_KEY_HANDLE::default());
    // SAFETY: as above.
    unsafe {
        BCryptSetProperty(BCRYPT_HANDLE(alg.0.0), BCRYPT_CHAINING_MODE, &mode, 0).ok().ok()?;
        BCryptGenerateSymmetricKey(alg.0, &mut k.0, None, key, 0).ok().ok()?;
    }
    Some((alg, k))
}

fn cipher_info(nonce: &mut [u8; 12], tag: &mut [u8; 16]) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: 1,
        pbNonce: nonce.as_mut_ptr(),
        cbNonce: 12,
        pbTag: tag.as_mut_ptr(),
        cbTag: 16,
        ..Default::default()
    }
}

/// AES-256-GCM: `plaintext` -> `ciphertext || tag`.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], plaintext: &[u8]) -> Option<Vec<u8>> {
    let (_alg, k) = gcm_key(key)?;
    let mut nonce = *nonce;
    let mut tag = [0u8; 16];
    let info = cipher_info(&mut nonce, &mut tag);
    let mut out = vec![0u8; plaintext.len()];
    let mut size = 0u32;
    // SAFETY: `info` points at `nonce`/`tag`, which outlive the call.
    unsafe {
        BCryptEncrypt(k.0, Some(plaintext), Some((&raw const info).cast::<c_void>()), None, Some(&mut out), &mut size, BCRYPT_FLAGS(0)).ok().ok()?;
    }
    out.truncate(size as usize);
    out.extend_from_slice(&tag);
    Some(out)
}

/// AES-256-GCM: `ciphertext || tag` -> `plaintext`, or `None` when the key is wrong or the data
/// was changed.
pub fn open_sealed(key: &[u8; 32], nonce: &[u8; 12], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 16 {
        return None;
    }
    let (ciphertext, tag) = sealed.split_at(sealed.len() - 16);
    let (_alg, k) = gcm_key(key)?;
    let mut nonce = *nonce;
    let mut tag: [u8; 16] = tag.try_into().ok()?;
    let info = cipher_info(&mut nonce, &mut tag);
    let mut out = vec![0u8; ciphertext.len()];
    let mut size = 0u32;
    // SAFETY: as `seal`.
    unsafe {
        BCryptDecrypt(k.0, Some(ciphertext), Some((&raw const info).cast::<c_void>()), None, Some(&mut out), &mut size, BCRYPT_FLAGS(0)).ok().ok()?;
    }
    out.truncate(size as usize);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_key_signs_what_verify_accepts() {
        let (public, private) = new_exportable_key().unwrap();
        let sig = sign_with_private_blob(&private, b"release").unwrap();
        assert!(verify(&public, b"release", &sig));
        assert!(!verify(&public, b"releasf", &sig));
    }

    #[test]
    fn sealed_settings_open_only_with_the_right_password_and_unchanged() {
        let salt = random(16);
        let key = password_key("HUNTER2HUNTER2", &salt).unwrap();
        let nonce: [u8; 12] = random(12).try_into().unwrap();
        let sealed = seal(&key, &nonce, b"log_webhook = \"x\"").unwrap();
        assert_eq!(open_sealed(&key, &nonce, &sealed).unwrap(), b"log_webhook = \"x\"");
        let wrong = password_key("HUNTER3HUNTER3", &salt).unwrap();
        assert!(open_sealed(&wrong, &nonce, &sealed).is_none(), "wrong password");
        let mut changed = sealed.clone();
        changed[0] ^= 1;
        assert!(open_sealed(&key, &nonce, &changed).is_none(), "changed data");
    }
}
