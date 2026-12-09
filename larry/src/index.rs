//! The look-alike index: band keys in `hash_bands` (schema v3, integer spaces since v4) so a new file is compared only
//! with stored files that share a key, not with every stored file.
//!
//! - 64-bit hashes (image dhash/phash, video frame hashes) are cut into equal pieces
//!   (`[index] image_bands`, `video_bands`); two hashes within `bands - 1` bits always share a
//!   piece, and most pairs within the look-alike thresholds do (docs/larry_benchmarks.md, card 6).
//! - Minhash sketches are cut into bands of `[index] minhash_rows` values (locality-sensitive
//!   hashing): texts with a high overlap share a band with high probability.
//! - Sequences (video frames, audio items, subtitle cues) give many keys per file; a stored file
//!   is a candidate when it shares enough of them (`*_min_votes`).
//!
//! Files recorded before schema v3 have no keys until they are hashed again.
//!
//! The index is a shortlist only: candidates are still compared in full, so it never adds a
//! match the full comparison would not make.
use crate::textsim::stable_hash;
use rusqlite::{Connection, params};
use serde::Deserialize;

/// Settings for the look-alike index (`[index]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct IndexCfg {
    /// Use the index (off = compare with every stored file, as before).
    pub enabled: bool,
    /// Pieces per 64-bit image hash (1, 2, 4, 8 or 16).
    pub image_bands: u32,
    /// Minhash values per band (text).
    pub minhash_rows: usize,
    /// Find short excerpts of long texts too: index every minhash value on its own (one value
    /// per band) instead of `minhash_rows`. About four times the candidates and index rows for
    /// text. Off by default; after changing it run `larry full-pass --reindex`.
    pub excerpt_recovery: bool,
    /// Pieces per 64-bit video frame hash.
    pub video_bands: u32,
    /// Shared frame-hash pieces needed before a stored video is a candidate.
    pub video_min_votes: usize,
    /// Keep one audio item in this many (chosen by value, so copies keep the same ones).
    pub audio_sample: u32,
    /// Shared audio items needed before a stored file is a candidate.
    pub audio_min_votes: usize,
    /// Shared cue hashes needed before a stored subtitle file is a candidate.
    pub subtitle_min_votes: usize,
}

impl Default for IndexCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            image_bands: 8,
            minhash_rows: 2,
            excerpt_recovery: false,
            video_bands: 4,
            video_min_votes: 4,
            audio_sample: 4,
            audio_min_votes: 2,
            subtitle_min_votes: 2,
        }
    }
}

impl IndexCfg {
    /// Minhash values per band in effect.
    pub fn text_rows(&self) -> usize {
        if self.excerpt_recovery {
            1
        } else {
            self.minhash_rows.max(1)
        }
    }

    /// The text index space for sketches made with `params`; the band width is part of the name
    /// so keys cut differently are never mixed.
    pub fn text_space(&self, params: &str) -> String {
        format!("text_sim/minhash/{params}/rows={}", self.text_rows())
    }
}

/// One band key: (band number, key).
pub type Key = (i64, i64);

/// The first 16 hex digits of a hash value as a u64 (shorter values are zero-padded).
pub fn hex_u64(s: &str) -> Option<u64> {
    let s = s.get(..s.len().min(16))?;
    let v = u64::from_str_radix(s, 16).ok()?;
    Some(v << (4 * (16 - s.len())))
}

/// Cuts a 64-bit hash into `bands` equal pieces (rounded to 1, 2, 4, 8 or 16).
pub fn bit_keys(v: u64, bands: u32) -> Vec<Key> {
    let bands = bands.clamp(1, 16).next_power_of_two().min(16);
    let width = 64 / bands;
    let mask = if width == 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    };
    (0..bands)
        .map(|b| (i64::from(b), ((v >> (b * width)) & mask) as i64))
        .collect()
}

/// Locality-sensitive bands of a minhash sketch: band i = stable hash of `rows` values.
pub fn minhash_keys(mins: &[u32], rows: usize) -> Vec<Key> {
    mins.chunks_exact(rows.max(1))
        .enumerate()
        .map(|(i, c)| {
            let bytes: Vec<u8> = c.iter().flat_map(|v| v.to_le_bytes()).collect();
            (i as i64, stable_hash(&bytes) as i64)
        })
        .collect()
}

/// Distinct keys of a sequence of values, all in band 0 (one vote per distinct value).
pub fn sequence_keys(values: impl IntoIterator<Item = u64>) -> Vec<Key> {
    let mut v: Vec<Key> = values.into_iter().map(|x| (0, x as i64)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The integer id of an index space, created on first use.
pub fn space_id(c: &Connection, space: &str) -> Result<i64, String> {
    c.execute(
        "INSERT OR IGNORE INTO band_spaces(name) VALUES (?1)",
        [space],
    )
    .map_err(|e| format!("band_spaces insert: {e}"))?;
    c.query_row("SELECT id FROM band_spaces WHERE name = ?1", [space], |r| {
        r.get(0)
    })
    .map_err(|e| format!("band_spaces lookup: {e}"))
}

/// Replaces `file_id`'s keys in `space`.
pub fn set(c: &Connection, file_id: i64, space: &str, keys: &[Key]) -> Result<(), String> {
    let sid = space_id(c, space)?;
    c.execute(
        "DELETE FROM hash_bands WHERE file_id = ?1 AND space = ?2",
        params![file_id, sid],
    )
    .map_err(|e| format!("hash_bands clear: {e}"))?;
    let mut st = c
        .prepare_cached(
            "INSERT OR IGNORE INTO hash_bands(space, band, key, file_id) VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(|e| e.to_string())?;
    for (b, k) in keys {
        st.execute(params![sid, b, k, file_id])
            .map_err(|e| format!("hash_bands insert: {e}"))?;
    }
    Ok(())
}

/// Stored files (except `skip`) sharing at least `min_votes` of `keys` in `space`, with their
/// shared-key counts, most shared first.
pub fn candidates(
    c: &Connection,
    space: &str,
    keys: &[Key],
    skip: i64,
    min_votes: usize,
) -> Result<Vec<(i64, usize)>, String> {
    let sid = space_id(c, space)?;
    let mut votes: std::collections::HashMap<i64, usize> = Default::default();
    let mut st = c
        .prepare_cached(
            "SELECT file_id FROM hash_bands WHERE space = ?1 AND band = ?2 AND key = ?3 AND file_id <> ?4",
        )
        .map_err(|e| e.to_string())?;
    for (b, k) in keys {
        let rows = st
            .query_map(params![sid, b, k, skip], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        for id in rows {
            *votes.entry(id.map_err(|e| e.to_string())?).or_default() += 1;
        }
    }
    let mut out: Vec<(i64, usize)> = votes
        .into_iter()
        .filter(|(_, v)| *v >= min_votes.max(1))
        .collect();
    out.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(out)
}

/// Audio items kept for the index: one in `sample`, chosen by value.
pub fn audio_keys(items: &[u32], sample: u32) -> Vec<Key> {
    let s = sample.max(1);
    sequence_keys(
        items
            .iter()
            .filter(|x| (*x >> 16) % s == 0)
            .map(|x| u64::from(*x)),
    )
}

/// Index keys of a video: the pieces of every frame hash, band numbered per algorithm
/// (algorithm position * 16 + piece), each distinct piece once. `hashes` are (algo, hex value)
/// in frame order.
pub fn frame_keys<'a>(hashes: impl Iterator<Item = (&'a str, &'a str)>, bands: u32) -> Vec<Key> {
    let mut algos: Vec<&str> = Vec::new();
    let mut keys = Vec::new();
    for (a, value) in hashes {
        let pos = algos.iter().position(|x| *x == a).unwrap_or_else(|| {
            algos.push(a);
            algos.len() - 1
        });
        if let Some(v) = hex_u64(value) {
            keys.extend(
                bit_keys(v, bands)
                    .into_iter()
                    .map(|(b, k)| (pos as i64 * 16 + b, k)),
            );
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// Index spaces of a file rebuilt from its stored hashes: the same spaces and keys the look-alike
/// passes make when they record a file.
pub fn spaces_of(hashes: &[crate::store::HashRecord], cfg: &IndexCfg) -> Vec<(String, Vec<Key>)> {
    use crate::kinds::HashKind;
    use std::collections::BTreeMap;
    let mut still: BTreeMap<(String, String), Vec<Key>> = BTreeMap::new();
    let mut frames: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    let mut audio: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut cues: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut out = Vec::new();
    for h in hashes {
        match h.kind {
            HashKind::Perceptual if h.start_ms.is_some() => {
                frames
                    .entry(h.params.clone())
                    .or_default()
                    .push((&h.algo, &h.value));
            }
            HashKind::Perceptual => {
                if let Some(v) = hex_u64(&h.value) {
                    still.insert(
                        (h.algo.clone(), h.params.clone()),
                        bit_keys(v, cfg.image_bands),
                    );
                }
            }
            HashKind::Audio if h.algo == "chromaprint" => {
                if let Some(items) = crate::audio::from_hex(&h.value) {
                    audio.insert(h.params.clone(), items);
                }
            }
            HashKind::TextSim if h.algo == "minhash" => {
                if let Some(s) = h.blob.as_deref().and_then(crate::textsim::from_blob) {
                    out.push((
                        cfg.text_space(&h.params),
                        minhash_keys(&s.minhash, cfg.text_rows()),
                    ));
                }
            }
            HashKind::Subtitle if h.algo == "cue64" => {
                if let Ok(v) = u64::from_str_radix(&h.value, 16) {
                    cues.entry(h.params.clone()).or_default().push(v);
                }
            }
            _ => {}
        }
    }
    out.extend(
        still
            .into_iter()
            .map(|((a, p), k)| (format!("perceptual/{a}/{p}"), k)),
    );
    out.extend(frames.into_iter().map(|(p, v)| {
        (
            format!("video/{p}"),
            frame_keys(v.into_iter(), cfg.video_bands),
        )
    }));
    out.extend(audio.into_iter().map(|(p, v)| {
        (
            format!("audio/chromaprint/{p}"),
            audio_keys(&v, cfg.audio_sample),
        )
    }));
    out.extend(
        cues.into_iter()
            .map(|(p, v)| (format!("subtitle/cue64/{p}"), sequence_keys(v))),
    );
    out
}

/// Gives `file_id` its index keys from its stored hashes. Returns the number of spaces set.
pub fn index_file(
    store: &mut crate::store::Store,
    cfg: &IndexCfg,
    file_id: i64,
) -> Result<usize, String> {
    let spaces = spaces_of(&store.hashes_of(file_id)?, cfg);
    for (space, keys) in &spaces {
        set(store.conn(), file_id, space, keys)?;
    }
    Ok(spaces.len())
}

/// Files that have look-alike hashes but no index keys at all (recorded before the index
/// existed, or received from a peer), up to `limit`.
pub fn unindexed(c: &Connection, limit: usize) -> Result<Vec<i64>, String> {
    let mut st = c
        .prepare(
            "SELECT DISTINCT h.file_id FROM hashes h
             WHERE h.kind IN ('perceptual', 'audio', 'text_sim', 'subtitle')
               AND NOT EXISTS (SELECT 1 FROM hash_bands b WHERE b.file_id = h.file_id)
             ORDER BY h.file_id LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([limit as i64], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// One index space for a file: its name, its keys and the shared keys a candidate needs.
pub type Space = (String, Vec<Key>, usize);

/// Stores the file's keys in each space and returns the stored files sharing enough keys in any
/// of them, or None when the index is off (then the caller compares with every stored file).
pub fn shortlist(
    c: &Connection,
    cfg: &IndexCfg,
    file_id: i64,
    spaces: &[Space],
) -> Result<Option<Vec<i64>>, String> {
    if !cfg.enabled {
        return Ok(None);
    }
    let mut ids = Vec::new();
    for (space, keys, min_votes) in spaces {
        set(c, file_id, space, keys)?;
        ids.extend(
            candidates(c, space, keys, file_id, *min_votes)?
                .into_iter()
                .map(|(id, _)| id),
        );
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(Some(ids))
}

/// Like `shortlist`, but only reads: the file's own keys are left as they are. Used for the
/// mirrored lookup (mirror.rs), whose keys must not replace the file's real ones.
pub fn shortlist_read(
    c: &Connection,
    cfg: &IndexCfg,
    file_id: i64,
    spaces: &[Space],
) -> Result<Option<Vec<i64>>, String> {
    if !cfg.enabled {
        return Ok(None);
    }
    let mut ids = Vec::new();
    for (space, keys, min_votes) in spaces {
        ids.extend(
            candidates(c, space, keys, file_id, *min_votes)?
                .into_iter()
                .map(|(id, _)| id),
        );
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(Some(ids))
}

/// SQL condition limiting `h.file_id` to a shortlist (empty = no limit). Ids are integers.
pub fn file_filter(ids: Option<&[i64]>) -> String {
    ids.map_or_else(String::new, |ids| {
        let list: Vec<String> = ids.iter().map(i64::to_string).collect();
        format!(" AND h.file_id IN ({})", list.join(","))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_within_bands_minus_one_bits_always_share_a_band() {
        let v = 0x0123_4567_89ab_cdefu64;
        let flipped =
            v ^ (1 << 3) ^ (1 << 20) ^ (1 << 33) ^ (1 << 50) ^ (1 << 60) ^ (1 << 9) ^ (1 << 40);
        let (a, b) = (bit_keys(v, 8), bit_keys(flipped, 8));
        assert!(a.iter().zip(&b).any(|(x, y)| x == y));
        assert_eq!(bit_keys(v, 1), vec![(0, v as i64)]);
        assert_eq!(hex_u64("ff"), Some(0xff << 56));
        assert_eq!(minhash_keys(&[1, 2, 3, 4, 5], 2).len(), 2);
    }

    #[test]
    fn rebuilt_keys_equal_the_keys_made_when_recording() {
        use crate::tlookalike::{TextCfgs, record_text};
        let d = tempfile::tempdir().unwrap();
        let mut s = crate::store::Store::open(&d.path().join("larry.db"), 5).unwrap();
        let f = d.path().join("a.srt");
        let lines: String = (0..30)
            .map(|i| {
                format!(
                    "{}\n00:00:{:02},000 --> 00:00:{:02},500\nline number {i} of the story\n\n",
                    i + 1,
                    i,
                    i
                )
            })
            .collect();
        std::fs::write(&f, lines).unwrap();
        let cfg = TextCfgs::default();
        let (id, _, _) = record_text(&mut s, &f, None, &cfg).unwrap();
        let snapshot = |s: &mut crate::store::Store| -> Vec<(i64, i64, i64)> {
            let mut st = s
                .conn()
                .prepare(
                    "SELECT space, band, key FROM hash_bands WHERE file_id = ?1 ORDER BY 1, 2, 3",
                )
                .unwrap();
            st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        let before = snapshot(&mut s);
        assert!(before.len() > 30, "{}", before.len());
        s.conn().execute("DELETE FROM hash_bands", []).unwrap();
        assert_eq!(unindexed(s.conn(), 10).unwrap(), vec![id]);
        assert_eq!(index_file(&mut s, &cfg.index, id).unwrap(), 2);
        assert_eq!(snapshot(&mut s), before);
        assert!(unindexed(s.conn(), 10).unwrap().is_empty());
    }

    #[test]
    fn excerpt_recovery_is_off_by_default_and_changes_the_space() {
        let off = IndexCfg::default();
        let on = IndexCfg {
            excerpt_recovery: true,
            ..Default::default()
        };
        assert!(!off.excerpt_recovery);
        assert_eq!((off.text_rows(), on.text_rows()), (2, 1));
        assert_ne!(off.text_space("k=3"), on.text_space("k=3"));
        let sketch: Vec<u32> = (0..128).collect();
        assert_eq!(minhash_keys(&sketch, on.text_rows()).len(), 128);
    }

    #[test]
    fn candidates_need_enough_shared_keys_and_set_replaces() {
        let d = tempfile::tempdir().unwrap();
        let mut s = crate::store::Store::open(&d.path().join("larry.db"), 5).unwrap();
        let c = s.conn();
        for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
            c.execute(
                "INSERT INTO files(id, path, kind, first_seen) VALUES (?1, ?2, 'text', 0)",
                params![id, path],
            )
            .unwrap();
        }
        set(c, 1, "x", &sequence_keys([1, 2, 3])).unwrap();
        set(c, 2, "x", &sequence_keys([3, 9])).unwrap();
        set(c, 3, "y", &sequence_keys([1, 2, 3])).unwrap();
        let q = sequence_keys([1, 2, 3]);
        assert_eq!(candidates(c, "x", &q, 0, 2).unwrap(), vec![(1, 3)]);
        assert_eq!(candidates(c, "x", &q, 0, 1).unwrap(), vec![(1, 3), (2, 1)]);
        assert_eq!(candidates(c, "x", &q, 1, 1).unwrap(), vec![(2, 1)]);
        set(c, 1, "x", &sequence_keys([7])).unwrap();
        assert_eq!(candidates(c, "x", &q, 0, 1).unwrap(), vec![(2, 1)]);
    }
}
