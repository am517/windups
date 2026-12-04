//! Recording hashed files in Larry's own store (`--store`).
//!
//! Each file's exact hash (whole `b3:` or partial `b3p:`) becomes one row in `hashes`, under the
//! kind `exact` or `exact_partial`. Larry records here before anything is synced elsewhere.
use crate::kinds::HashKind;
use crate::media::media_of;
use crate::store::{HashRecord, Store};
use std::path::PathBuf;

/// What happened for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stored: how many hashes were new, and the old path if the file was recognised as moved.
    Stored {
        new_hashes: usize,
        moved_from: Option<String>,
    },
    /// Dry run: nothing was written.
    WouldStore,
    /// The file could not be hashed, so nothing was stored.
    NotHashed(String),
}

/// Records each successfully hashed file. With `dry_run`, the store is not opened at all.
pub fn record_all(
    results: &[(PathBuf, Result<String, String>)],
    store: &mut Option<Store>,
    dry_run: bool,
) -> Vec<Outcome> {
    results
        .iter()
        .map(|(path, h)| match h {
            Err(e) => Outcome::NotHashed(e.clone()),
            Ok(_) if dry_run => Outcome::WouldStore,
            Ok(h) => {
                let Some(s) = store.as_mut() else {
                    return Outcome::WouldStore;
                };
                let kind = HashKind::of_blake3(h);
                let rec = HashRecord::whole(kind, "blake3", h);
                match s.record_file(path, media_of(path).as_str(), Some(h), &[rec]) {
                    Ok(r) => Outcome::Stored {
                        new_hashes: r.new_hashes,
                        moved_from: r.moved_from,
                    },
                    Err(e) => Outcome::NotHashed(e),
                }
            }
        })
        .collect()
}

/// Plain lines saying what was stored, skipped, or would be stored.
pub fn lines(results: &[(PathBuf, Result<String, String>)], outcomes: &[Outcome]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for ((path, _), o) in results.iter().zip(outcomes) {
        let p = path.display();
        let _ = match o {
            Outcome::Stored {
                new_hashes,
                moved_from,
            } => {
                let moved = moved_from
                    .as_ref()
                    .map(|m| format!("; recognised as moved from {m}"))
                    .unwrap_or_default();
                let n = match new_hashes {
                    0 => "already stored".to_string(),
                    1 => "1 new hash".to_string(),
                    n => format!("{n} new hashes"),
                };
                writeln!(out, "stored  {p} ({n}{moved})")
            }
            Outcome::WouldStore => writeln!(out, "would store  {p} (dry run: nothing written)"),
            Outcome::NotHashed(e) => writeln!(out, "not stored  {p}: {e}"),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{HashCfg, file_hash};

    #[test]
    fn store_records_and_dry_run_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("clip.mkv");
        std::fs::write(&f, b"abc").unwrap();
        let h = file_hash(&f, &HashCfg::default()).unwrap();
        let results = vec![(f.clone(), Ok(h))];
        let db = d.path().join("larry.db");
        let mut none = None;
        let o = record_all(&results, &mut none, true);
        assert_eq!(o, [Outcome::WouldStore]);
        assert!(!db.exists(), "dry run never creates larry.db");
        let mut s = Some(Store::open(&db, 5).unwrap());
        let o = record_all(&results, &mut s, false);
        assert_eq!(
            o,
            [Outcome::Stored {
                new_hashes: 1,
                moved_from: None
            }]
        );
        assert!(lines(&results, &o).starts_with("stored"));
        let o = record_all(&results, &mut s, false);
        assert!(lines(&results, &o).contains("already stored"));
    }
}
