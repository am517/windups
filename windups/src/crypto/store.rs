//! Whole-database-file encryption with a vetted codec. The default is SQLCipher (AES-256).
//! `PRAGMA key` is applied first and the key is never included in an error or log line.
use super::keys::Secret;
use rusqlite::Connection;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCipher {
    Aes256,
    ChaCha20,
}

impl FileCipher {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "aes-256" | "aes256" | "sqlcipher" => Ok(Self::Aes256),
            "chacha20" => Ok(Self::ChaCha20),
            _ => Err(format!("unknown file_cipher: {name}")),
        }
    }
}

/// Open a database, applying the file key before any other pragma, then the usual
/// foreign_keys / WAL setup. The caller runs migrations.
pub fn open(path: &Path, key: &Secret, cipher: FileCipher) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let c = Connection::open(path).map_err(|_| "db_open_failed".to_string())?;
    apply_key(&c, key, cipher)?;
    c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(|_| "db_open_failed".to_string())?;
    Ok(c)
}

fn apply_key(c: &Connection, key: &Secret, cipher: FileCipher) -> Result<(), String> {
    if cipher == FileCipher::ChaCha20 {
        // SQLite Multiple Ciphers uses this pragma; SQLCipher does not.
        match c.execute_batch("PRAGMA cipher = 'chacha20'") {
            Ok(()) => {}
            Err(_) => {
                return Err(
                    "file_cipher chacha20 needs a ChaCha20 page codec (SQLite Multiple Ciphers); this build uses SQLCipher (aes-256)"
                        .into(),
                );
            }
        }
    }
    let hex = key.to_hex();
    // SQLCipher: the key must be the first pragma on a connection.
    let sql = format!("PRAGMA key = \"x'{}'\"", hex.as_str());
    c.execute_batch(&sql)
        .map_err(|_| "db_key_rejected".to_string())?;
    // Force a page read so a wrong key fails now, not later.
    c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })
    .map_err(|_| "db_key_rejected".to_string())?;
    Ok(())
}

/// Whether this rusqlite build includes a file-encryption codec (SQLCipher reports a version).
pub fn file_codec_available(c: &Connection) -> bool {
    c.query_row("PRAGMA cipher_version", [], |r| r.get::<_, String>(0))
        .ok()
        .is_some_and(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::{Memory, Store};

    #[test]
    fn an_encrypted_file_opens_with_the_key_and_refuses_a_wrong_one() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("media.db");
        let mem = Memory::default();
        let key = Secret::random().unwrap();
        mem.put("db", &key).unwrap();
        {
            let c = open(&path, &key, FileCipher::Aes256).unwrap();
            assert!(
                file_codec_available(&c),
                "SQLCipher should be linked in this build"
            );
            c.execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (7);")
                .unwrap();
        }
        let c = open(&path, &key, FileCipher::Aes256).unwrap();
        let n: i64 = c.query_row("SELECT n FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 7);
        let other = Secret::random().unwrap();
        assert!(open(&path, &other, FileCipher::Aes256).is_err());
        // A wrong key must not appear in the error.
        let err = open(&path, &other, FileCipher::Aes256).unwrap_err();
        assert_eq!(err, "db_key_rejected");
        assert!(!format!("{other:?}").contains("00")); // Debug is redacted
    }
}
