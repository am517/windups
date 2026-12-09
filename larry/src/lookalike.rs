//! Look-alike matching for whole images: store an image's perceptual hashes, then compare them
//! with the other stored images of the same algorithm and settings. A close match opens a
//! `possible_same` proposal (propose.rs); nothing is merged.
//!
//! Two images are proposed when, for every algorithm both have, the Hamming distance is at or
//! below that algorithm's threshold, and they share at least one algorithm. Requiring agreement
//! across algorithms cuts false matches; the per-algorithm thresholds are in `[image.distance]`.
use crate::image::{self, ImageCfg, PerceptualHash};
use crate::index;
use crate::kinds::HashKind;
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Per-algorithm proposal thresholds in bits (`[image.distance]`). An algorithm not listed uses
/// `[image] max_distance`.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct DistanceCfg {
    pub dhash: Option<u32>,
    pub phash: Option<u32>,
    pub ahash: Option<u32>,
    pub blockhash: Option<u32>,
}

impl DistanceCfg {
    pub fn for_algo(&self, algo: &str, fallback: u32) -> u32 {
        let v = match algo {
            "dhash" => self.dhash,
            "phash" => self.phash,
            "ahash" => self.ahash,
            "blockhash" => self.blockhash,
            _ => None,
        };
        v.unwrap_or(fallback)
    }
}

/// Another stored image that looks like the one just recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub file_id: i64,
    pub path: String,
    /// Bits differing, per algorithm.
    pub distances: BTreeMap<String, u32>,
    /// 1 = all shared hashes identical, 0 = at the threshold.
    pub score: f64,
    /// Found by comparing the left-right mirror of the new image.
    pub mirrored: bool,
}

pub(crate) fn to_records(hs: &[PerceptualHash]) -> Vec<HashRecord> {
    hs.iter()
        .map(|h| {
            let mut r = HashRecord::whole(HashKind::Perceptual, h.algo.as_str(), &h.value);
            r.params = h.params.clone();
            r
        })
        .collect()
}

/// What recording one image produced: its file id (None on a dry run), its hashes, its matches.
pub type ImageOutcome = (Option<i64>, Vec<PerceptualHash>, Vec<Match>);

/// Computes the configured image hashes for `path`, records them (after any exact hash already
/// given in `exact`), and finds stored images that look alike. Returns the file id, its hashes
/// and the matches. Proposals are stored unless `dry_run`.
pub fn record_image(
    store: &mut Store,
    path: &Path,
    exact: Option<&str>,
    cfg: &ImageCfg,
    dist: &DistanceCfg,
    dry_run: bool,
) -> Result<ImageOutcome, String> {
    let img = image::decode(path)?;
    let hs = image::hashes_of_image(&img, cfg)?;
    if dry_run {
        return Ok((None, hs, Vec::new()));
    }
    let mirrored = if cfg.mirror {
        crate::mirror::hashes(&img, cfg)?
    } else {
        Vec::new()
    };
    drop(img);
    let mut recs = Vec::new();
    if let Some(h) = exact {
        recs.push(HashRecord::whole(HashKind::of_blake3(h), "blake3", h));
    }
    recs.extend(to_records(&hs));
    let rec = store.record_file(path, "image", exact, &recs)?;
    let matches = matches_with_mirror(store, rec.file_id, &hs, &mirrored, cfg, dist)?;
    for m in &matches {
        let evidence = evidence_of(m);
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: rec.file_id,
                b_file: m.file_id,
                relation: propose::POSSIBLE_SAME.into(),
                score: m.score,
                offset_ms: None,
                length_ms: None,
                evidence,
            },
        )?;
    }
    Ok((Some(rec.file_id), hs, matches))
}

/// Plain evidence text: bits differing per algorithm, marked when found through the mirror.
pub fn evidence_of(m: &Match) -> String {
    let d = m
        .distances
        .iter()
        .map(|(a, d)| format!("{a} {d} bits"))
        .collect::<Vec<_>>()
        .join(", ");
    if m.mirrored {
        crate::mirror::evidence(&d)
    } else {
        d
    }
}

/// Matches of `hs`, then of the mirrored hashes for files not already matched.
pub fn matches_with_mirror(
    store: &mut Store,
    file_id: i64,
    hs: &[PerceptualHash],
    mirrored: &[PerceptualHash],
    cfg: &ImageCfg,
    dist: &DistanceCfg,
) -> Result<Vec<Match>, String> {
    let mut matches = find_matches(store, file_id, hs, cfg, dist)?;
    if !mirrored.is_empty() && mirrored != hs {
        for mut m in lookup(store, file_id, mirrored, cfg, dist, false)? {
            if matches.iter().all(|x| x.file_id != m.file_id) {
                m.mirrored = true;
                matches.push(m);
            }
        }
    }
    Ok(matches)
}

/// Stored images whose perceptual hashes are all within their thresholds of `hs`. Also writes
/// `hs` as the file's index keys.
pub fn find_matches(
    store: &mut Store,
    file_id: i64,
    hs: &[PerceptualHash],
    cfg: &ImageCfg,
    dist: &DistanceCfg,
) -> Result<Vec<Match>, String> {
    lookup(store, file_id, hs, cfg, dist, true)
}

/// `find_matches`; with `write_keys` false the index is only read.
fn lookup(
    store: &mut Store,
    file_id: i64,
    hs: &[PerceptualHash],
    cfg: &ImageCfg,
    dist: &DistanceCfg,
    write_keys: bool,
) -> Result<Vec<Match>, String> {
    let params = image::params(cfg);
    // Shortlist from the index (files sharing a piece of any hash), then compare in full.
    let spaces: Vec<index::Space> = hs
        .iter()
        .filter_map(|h| {
            let v = index::hex_u64(&h.value)?;
            let keys = index::bit_keys(v, cfg.index.image_bands);
            Some((
                format!("perceptual/{}/{}", h.algo.as_str(), h.params),
                keys,
                1,
            ))
        })
        .collect();
    let ids = if write_keys {
        index::shortlist(store.conn(), &cfg.index, file_id, &spaces)?
    } else {
        index::shortlist_read(store.conn(), &cfg.index, file_id, &spaces)?
    };
    if ids.as_ref().is_some_and(Vec::is_empty) {
        return Ok(Vec::new());
    }
    let mut st = store
        .conn()
        .prepare(&format!(
            "SELECT h.file_id, f.path, h.algo, h.value FROM hashes h JOIN files f ON f.id = h.file_id
             WHERE h.kind = 'perceptual' AND h.params = ?1 AND h.file_id <> ?2{} ORDER BY h.file_id",
            index::file_filter(ids.as_deref())
        ))
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(rusqlite::params![params, file_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut by_file: BTreeMap<i64, (String, Vec<(String, String)>)> = BTreeMap::new();
    for row in rows {
        let (id, path, algo, value) = row.map_err(|e| e.to_string())?;
        by_file
            .entry(id)
            .or_insert_with(|| (path, Vec::new()))
            .1
            .push((algo, value));
    }
    let mut out = Vec::new();
    for (id, (path, theirs)) in by_file {
        if let Some((distances, score)) = compare(hs, &theirs, cfg, dist) {
            out.push(Match {
                file_id: id,
                path,
                distances,
                score,
                mirrored: false,
            });
        }
    }
    Ok(out)
}

/// Compares two sets of hashes. `Some` when they share an algorithm and every shared algorithm
/// is within its threshold.
pub fn compare(
    ours: &[PerceptualHash],
    theirs: &[(String, String)],
    cfg: &ImageCfg,
    dist: &DistanceCfg,
) -> Option<(BTreeMap<String, u32>, f64)> {
    let mut distances = BTreeMap::new();
    let mut closeness = Vec::new();
    for h in ours {
        let algo = h.algo.as_str();
        let Some((_, tv)) = theirs.iter().find(|(a, _)| a == algo) else {
            continue;
        };
        let d = image::distance(&h.value, tv)?;
        let limit = dist.for_algo(algo, cfg.max_distance);
        if d > limit {
            return None;
        }
        distances.insert(algo.to_string(), d);
        // 1 when identical, 0 at the threshold.
        closeness.push((1.0 - d as f64 / (limit as f64).max(1.0)).clamp(0.0, 1.0));
    }
    if distances.is_empty() {
        return None;
    }
    let score = closeness.iter().sum::<f64>() / closeness.len() as f64;
    Some((distances, score))
}

/// Look-alike hashes for each image in `results`, recorded and compared unless `dry_run`.
/// Non-image files are skipped with a reason. Returns plain lines for the report.
pub fn run(
    results: &[(std::path::PathBuf, Result<String, String>)],
    store: &mut Option<Store>,
    cfg: &ImageCfg,
    dry_run: bool,
) -> String {
    use crate::media::{Media, media_of};
    use std::fmt::Write;
    let mut out = String::new();
    if !cfg.enabled {
        return "look-alike: off ([image] enabled = false)\n".into();
    }
    for (path, exact) in results {
        let p = path.display();
        if matches!(media_of(path), Media::Video | Media::Audio | Media::Text) {
            continue; // reported by the video, audio and text look-alike passes
        }
        if media_of(path) != Media::Image {
            let _ = writeln!(out, "look-alike skipped  {p}: not an image (by extension)");
            continue;
        }
        let exact = exact.as_ref().ok().map(String::as_str);
        let mut none = None;
        let target = if dry_run { &mut none } else { &mut *store };
        let Some(s) = target.as_mut() else {
            match image::hashes_of_file(path, cfg) {
                Ok(hs) => {
                    let list = hs
                        .iter()
                        .map(|h| format!("{} {}", h.algo.as_str(), h.value))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = writeln!(out, "look-alike  {p}: {list} (dry run: nothing stored)");
                }
                Err(e) => {
                    let _ = writeln!(out, "look-alike skipped  {p}: {e}");
                }
            }
            continue;
        };
        match record_image(s, path, exact, cfg, &cfg.distance, false) {
            Ok((_, hs, matches)) => {
                let list = hs
                    .iter()
                    .map(|h| format!("{} {}", h.algo.as_str(), h.value))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(out, "look-alike  {p}: {list}");
                if matches.is_empty() {
                    let _ = writeln!(out, "   no similar image stored");
                }
                for m in &matches {
                    let ev = evidence_of(m);
                    let _ = writeln!(
                        out,
                        "   possible_same: {} (score {:.2}; {ev}); a proposal only, nothing merged",
                        m.path, m.score
                    );
                }
            }
            Err(e) => {
                let _ = writeln!(out, "look-alike skipped  {p}: {e}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::picture;

    fn save(d: &Path, name: &str, img: ::image::RgbImage) -> std::path::PathBuf {
        let p = d.join(name);
        img.save(&p).unwrap();
        p
    }

    #[test]
    fn a_mirrored_copy_is_found_only_with_the_mirror_pass_on() {
        let d = tempfile::tempdir().unwrap();
        let a = save(d.path(), "a.png", picture(1, 640, 480));
        let flipped = ::image::imageops::flip_horizontal(&picture(1, 640, 480));
        let b = save(d.path(), "b.png", flipped);
        for mirror in [false, true] {
            let mut s = Store::open(&d.path().join(format!("m{mirror}.db")), 5).unwrap();
            let cfg = ImageCfg {
                mirror,
                ..Default::default()
            };
            record_image(&mut s, &a, None, &cfg, &cfg.distance, false).unwrap();
            let (_, _, m) = record_image(&mut s, &b, None, &cfg, &cfg.distance, false).unwrap();
            assert_eq!(m.len(), usize::from(mirror), "mirror={mirror}: {m:?}");
            assert!(m.iter().all(|m| m.mirrored));
            // The mirrored lookup must not replace b's own index keys: a later plain copy of b
            // still finds b.
            if mirror {
                let c = save(
                    d.path(),
                    "c.png",
                    ::image::imageops::flip_horizontal(&picture(1, 320, 240)),
                );
                let (_, _, m) = record_image(&mut s, &c, None, &cfg, &cfg.distance, false).unwrap();
                assert!(
                    m.iter().any(|m| m.path.ends_with("b.png") && !m.mirrored),
                    "{m:?}"
                );
            }
        }
    }

    #[test]
    fn a_resized_copy_opens_one_proposal_and_a_different_picture_none() {
        let d = tempfile::tempdir().unwrap();
        let a = save(d.path(), "a.png", picture(1, 640, 480));
        let a_small = d.path().join("a_small.jpg");
        ::image::DynamicImage::ImageRgb8(picture(1, 640, 480))
            .resize_exact(320, 240, ::image::imageops::FilterType::Triangle)
            .save(&a_small)
            .unwrap();
        let b = save(d.path(), "b.png", picture(5, 640, 480));
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = ImageCfg::default();
        record_image(&mut s, &a, None, &cfg, &cfg.distance, false).unwrap();
        let (_, _, m) = record_image(&mut s, &a_small, None, &cfg, &cfg.distance, false).unwrap();
        assert_eq!(m.len(), 1, "{m:?}");
        let (_, _, m) = record_image(&mut s, &b, None, &cfg, &cfg.distance, false).unwrap();
        assert!(m.is_empty(), "{m:?}");
        let props = propose::list(s.conn()).unwrap();
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].2, "possible_same");
    }

    #[test]
    fn dry_run_stores_nothing() {
        let d = tempfile::tempdir().unwrap();
        let a = save(d.path(), "a.png", picture(1, 64, 48));
        let db = d.path().join("larry.db");
        let mut none = None;
        let out = run(
            &[(a, Ok("b3:00".into()))],
            &mut none,
            &ImageCfg::default(),
            true,
        );
        assert!(out.contains("dry run"), "{out}");
        assert!(!db.exists());
    }
}
