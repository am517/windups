//! Content-defined chunks (FastCDC, pure Rust) with a BLAKE3 hash per chunk, so a later version
//! of a file shows which byte ranges were kept, added or removed. Cut points depend on the
//! content, so an insertion only changes the chunks around it, not every chunk after it.
//!
//! Chunks are stored as `hashes` rows of kind `chunk`, algo `fastcdc`, with `start_byte` and
//! `end_byte`. Files are read in a stream (memory is about `max_bytes` per file).
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;

/// Settings for content-defined chunks (`[chunk]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ChunkCfg {
    /// Compute chunk hashes for text and subtitle files.
    pub enabled: bool,
    /// Smallest chunk (bytes).
    pub min_bytes: u32,
    /// Typical chunk (bytes).
    pub avg_bytes: u32,
    /// Largest chunk (bytes).
    pub max_bytes: u32,
}

impl Default for ChunkCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            min_bytes: 256,
            avg_bytes: 1024,
            max_bytes: 4096,
        }
    }
}

/// One chunk: where it is and its BLAKE3 hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub start: u64,
    pub len: u64,
    /// `b3:` + hex.
    pub hash: String,
}

/// Settings string stored with chunk rows, so only chunks cut the same way are compared.
pub fn params(cfg: &ChunkCfg) -> String {
    format!(
        "min={};avg={};max={}",
        cfg.min_bytes, cfg.avg_bytes, cfg.max_bytes
    )
}

/// Chunks a file.
pub fn chunk_file(path: &Path, cfg: &ChunkCfg) -> Result<Vec<Chunk>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    chunk_reader(f, cfg)
}

/// Chunks any reader.
pub fn chunk_reader<R: std::io::Read>(r: R, cfg: &ChunkCfg) -> Result<Vec<Chunk>, String> {
    let min = cfg.min_bytes.max(64) as usize;
    let avg = (cfg.avg_bytes as usize).max(min);
    let max = (cfg.max_bytes as usize).max(avg);
    fastcdc::v2020::StreamCDC::new(r, min, avg, max)
        .map(|c| {
            let c = c.map_err(|e| e.to_string())?;
            Ok(Chunk {
                start: c.offset,
                len: c.length as u64,
                hash: format!("b3:{}", blake3::hash(&c.data).to_hex()),
            })
        })
        .collect()
}

/// What changed between an old and a new version, by chunk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChunkDiff {
    /// New-version byte ranges `(start, len)` whose chunks are not in the old version.
    pub added: Vec<(u64, u64)>,
    /// Old-version byte ranges whose chunks are not in the new version.
    pub removed: Vec<(u64, u64)>,
    /// Bytes of the new version found unchanged in the old one.
    pub kept_bytes: u64,
}

/// Compares chunk lists; adjacent changed chunks are merged into one range.
pub fn diff(old: &[Chunk], new: &[Chunk]) -> ChunkDiff {
    let old_set: HashSet<&str> = old.iter().map(|c| c.hash.as_str()).collect();
    let new_set: HashSet<&str> = new.iter().map(|c| c.hash.as_str()).collect();
    let ranges = |cs: &[Chunk], other: &HashSet<&str>| {
        let mut out: Vec<(u64, u64)> = Vec::new();
        for c in cs.iter().filter(|c| !other.contains(c.hash.as_str())) {
            match out.last_mut() {
                Some((s, l)) if *s + *l == c.start => *l += c.len,
                _ => out.push((c.start, c.len)),
            }
        }
        out
    };
    ChunkDiff {
        added: ranges(new, &old_set),
        removed: ranges(old, &new_set),
        kept_bytes: new
            .iter()
            .filter(|c| old_set.contains(c.hash.as_str()))
            .map(|c| c.len)
            .sum(),
    }
}

/// Largest changed range read back to narrow a diff (bytes). Bigger ranges stay as chunk ranges.
const REFINE_MAX: u64 = 1 << 20;

fn read_range(path: &Path, start: u64, len: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    if len > REFINE_MAX {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Narrows a chunk diff to the bytes that really differ. A chunk is at least `min_bytes` long,
/// so a file shorter than a chunk or two is one chunk and any edit marks all of it changed (an
/// appended line reported the whole old text as dropped). Where the diff has as many added as
/// removed ranges, each pair is read back and its common start and common end are counted as
/// unchanged. A file that cannot be read leaves the diff as it was.
pub fn refine(d: &mut ChunkDiff, old: &Path, new: &Path) {
    if d.added.len() != d.removed.len() {
        return;
    }
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    let mut kept = d.kept_bytes;
    for (&(ns, nl), &(os, ol)) in d.added.iter().zip(&d.removed) {
        let (Some(n), Some(o)) = (read_range(new, ns, nl), read_range(old, os, ol)) else {
            added.push((ns, nl));
            removed.push((os, ol));
            continue;
        };
        let prefix = n.iter().zip(&o).take_while(|(a, b)| a == b).count();
        let suffix = n[prefix..]
            .iter()
            .rev()
            .zip(o[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        kept += (prefix + suffix) as u64;
        let (nrest, orest) = (nl - (prefix + suffix) as u64, ol - (prefix + suffix) as u64);
        if nrest > 0 {
            added.push((ns + prefix as u64, nrest));
        }
        if orest > 0 {
            removed.push((os + prefix as u64, orest));
        }
    }
    *d = ChunkDiff {
        added,
        removed,
        kept_bytes: kept,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(n: usize, seed: u64) -> String {
        let words = [
            "alpha", "beta", "gamma", "delta", "echo", "fox", "golf", "hotel", "india",
        ];
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                words[(x >> 33) as usize % words.len()]
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn an_insertion_changes_only_nearby_chunks() {
        let cfg = ChunkCfg::default();
        let old = text(20_000, 1);
        let cut = old.len() / 2;
        let new = format!("{} INSERTED PARAGRAPH {}", &old[..cut], &old[cut..]);
        let a = chunk_reader(old.as_bytes(), &cfg).unwrap();
        let b = chunk_reader(new.as_bytes(), &cfg).unwrap();
        let d = diff(&a, &b);
        assert!(a.len() > 20, "{}", a.len());
        assert_eq!(d.added.len(), 1, "{d:?}");
        assert_eq!(d.removed.len(), 1, "{d:?}");
        let (s, l) = d.added[0];
        assert!(s <= cut as u64 && cut as u64 <= s + l, "{d:?}");
        assert!(d.kept_bytes as f64 > 0.8 * new.len() as f64, "{d:?}");
    }

    #[test]
    fn identical_input_has_no_changes() {
        let cfg = ChunkCfg::default();
        let t = text(5000, 2);
        let a = chunk_reader(t.as_bytes(), &cfg).unwrap();
        let d = diff(&a, &a);
        assert!(d.added.is_empty() && d.removed.is_empty());
        assert_eq!(d.kept_bytes, t.len() as u64);
    }

    fn refined(old: &str, new: &str) -> ChunkDiff {
        let d = tempfile::tempdir().unwrap();
        let (po, pn) = (d.path().join("t1.txt"), d.path().join("t2.txt"));
        std::fs::write(&po, old).unwrap();
        std::fs::write(&pn, new).unwrap();
        let cfg = ChunkCfg::default();
        let mut diff = diff(
            &chunk_file(&po, &cfg).unwrap(),
            &chunk_file(&pn, &cfg).unwrap(),
        );
        refine(&mut diff, &po, &pn);
        diff
    }

    #[test]
    fn appending_one_line_to_a_small_file_keeps_the_old_bytes_and_adds_only_the_tail() {
        let old = text(80, 3);
        let line = "\nan extra last line";
        let d = refined(&old, &format!("{old}{line}"));
        assert_eq!(d.kept_bytes, old.len() as u64, "{d:?}");
        assert_eq!(d.added, vec![(old.len() as u64, line.len() as u64)]);
        assert!(d.removed.is_empty(), "{d:?}");
    }

    #[test]
    fn a_change_in_the_middle_of_a_small_file_is_narrowed_to_the_changed_bytes() {
        let old = text(80, 4);
        let new = format!("{}XYZ{}", &old[..100], &old[103..]);
        let d = refined(&old, &new);
        assert_eq!(d.added, vec![(100, 3)], "{d:?}");
        assert_eq!(d.removed, vec![(100, 3)], "{d:?}");
        assert_eq!(d.kept_bytes, old.len() as u64 - 3);
    }
}
