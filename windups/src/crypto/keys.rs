//! Key storage: OS keychain first, then a 0600 key file, then an in-memory store for tests.
//! Key bytes are never logged.
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

/// 32-byte secret. Debug and Display are redacted. Drop zeroes the bytes.
pub struct Secret([u8; 32]);

impl Secret {
    pub fn random() -> Result<Self, String> {
        let mut b = [0u8; 32];
        rustls::crypto::aws_lc_rs::default_provider()
            .secure_random
            .fill(&mut b)
            .map_err(|_| "random_failed".to_string())?;
        Ok(Self(b))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Hex encoding for SQLCipher's `PRAGMA key = "x'…'"`. The String is zeroed on drop.
    pub fn to_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.iter().map(|b| format!("{b:02x}")).collect())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl Clone for Secret {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

pub trait Store: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<Secret>, String>;
    fn put(&self, name: &str, secret: &Secret) -> Result<(), String>;
}

/// In-memory store for tests. Never used to print a key.
#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, [u8; 32]>>);

impl Store for Memory {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        Ok(self
            .0
            .lock()
            .map_err(|_| "key_store_locked".to_string())?
            .get(name)
            .copied()
            .map(Secret::from_bytes))
    }
    fn put(&self, name: &str, secret: &Secret) -> Result<(), String> {
        self.0
            .lock()
            .map_err(|_| "key_store_locked".to_string())?
            .insert(name.to_string(), *secret.as_bytes());
        Ok(())
    }
}

/// 0600 key files, used when the OS keychain is missing (a headless box, or tests that ask for it).
pub struct KeyFiles {
    pub dir: PathBuf,
}

impl Store for KeyFiles {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        let path = safe_path(&self.dir, name)?;
        if !path.exists() {
            return Ok(None);
        }
        let mut f = fs::File::open(&path).map_err(|_| "key_read_failed".to_string())?;
        let mut b = [0u8; 32];
        f.read_exact(&mut b)
            .map_err(|_| "key_read_failed".to_string())?;
        Ok(Some(Secret::from_bytes(b)))
    }
    fn put(&self, name: &str, secret: &Secret) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|_| "key_write_failed".to_string())?;
        let path = safe_path(&self.dir, name)?;
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(|_| "key_write_failed".to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|_| "key_write_failed".to_string())?;
        }
        f.write_all(secret.as_bytes())
            .map_err(|_| "key_write_failed".to_string())?;
        Ok(())
    }
}

fn safe_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.starts_with('.')
    {
        return Err("key_name_invalid".into());
    }
    Ok(dir.join(name))
}

/// OS keychain (macOS Keychain, Linux Secret Service / keyutils), if the platform offers one.
pub struct Keychain {
    pub service: String,
}

impl Store for Keychain {
    fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        let entry =
            keyring::Entry::new(&self.service, name).map_err(|_| "keychain_failed".to_string())?;
        match entry.get_password() {
            Ok(s) => {
                let mut bytes = [0u8; 32];
                let raw = hex_decode(&s)?;
                if raw.len() != 32 {
                    return Err("keychain_failed".into());
                }
                bytes.copy_from_slice(&raw);
                Ok(Some(Secret::from_bytes(bytes)))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("keychain_failed".into()),
        }
    }
    fn put(&self, name: &str, secret: &Secret) -> Result<(), String> {
        let entry =
            keyring::Entry::new(&self.service, name).map_err(|_| "keychain_failed".to_string())?;
        entry
            .set_password(&secret.to_hex())
            .map_err(|_| "keychain_failed".to_string())
    }
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) {
        return Err("keychain_failed".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "keychain_failed".to_string()))
        .collect()
}

/// Keychain if it works, otherwise 0600 files under `dir`.
pub fn preferred(dir: PathBuf) -> Box<dyn Store> {
    let chain = Keychain {
        service: "windups".into(),
    };
    if chain.get("__probe__").is_ok() {
        Box::new(chain)
    } else {
        Box::new(KeyFiles { dir })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_redacted_and_the_memory_store_round_trips() {
        let s = Secret::random().unwrap();
        assert_eq!(format!("{s:?}"), "Secret([redacted])");
        let mem = Memory::default();
        mem.put("db", &s).unwrap();
        let got = mem.get("db").unwrap().unwrap();
        assert_eq!(got.as_bytes(), s.as_bytes());
        assert!(mem.get("missing").unwrap().is_none());
    }

    #[test]
    fn key_files_use_mode_0600_and_do_not_accept_a_path_name() {
        let d = tempfile::tempdir().unwrap();
        let store = KeyFiles {
            dir: d.path().to_path_buf(),
        };
        let s = Secret::random().unwrap();
        store.put("master", &s).unwrap();
        let got = store.get("master").unwrap().unwrap();
        assert_eq!(got.as_bytes(), s.as_bytes());
        assert!(store.put("../x", &s).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.path().join("master"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
