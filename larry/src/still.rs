//! Still-picture videos: a video whose picture never changes (a still image plus audio, such as
//! an album upload) is handled as audio with cover art. Its audio is matched by the audio
//! fingerprint pass (alookalike.rs) as for any video; its picture is hashed once as an image and
//! compared with stored images, so the cover art finds the picture file it came from. No
//! per-frame sequence is stored and no frame-based clip offset is guessed (a still picture has
//! none to give).
//!
//! A video counts as still when it has at least `[video] still_min_frames` sampled frames and
//! every frame is within `[video] still_max_distance` bits of the first, for every algorithm.
use crate::image::{distance, hashes_of_image};
use crate::kinds::HashKind;
use crate::lookalike::{self, Match};
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use crate::video::{FrameHashes, VideoCfg};
use std::path::Path;

/// True when every sampled frame looks like the first one.
pub fn is_still(frames: &[FrameHashes], cfg: &VideoCfg) -> bool {
    let Some((first, rest)) = frames.split_first() else {
        return false;
    };
    if frames.len() < cfg.still_min_frames.max(2) || first.hashes.is_empty() {
        return false;
    }
    rest.iter().all(|f| {
        f.hashes.iter().all(|h| {
            first
                .hashes
                .iter()
                .find(|x| x.algo == h.algo)
                .and_then(|x| distance(&x.value, &h.value))
                .is_some_and(|d| d <= cfg.still_max_distance)
        })
    })
}

/// Records a still-picture video: its exact hash and its picture's image hashes (whole-image
/// settings, no time), then proposes stored images that look like the picture. Returns the
/// file id and the matches.
pub fn record(
    store: &mut Store,
    path: &Path,
    exact: Option<&str>,
    picture: image::RgbImage,
    motion: Option<HashRecord>,
    cfg: &VideoCfg,
) -> Result<(i64, Vec<Match>), String> {
    let icfg = &cfg.image;
    let img = image::DynamicImage::ImageRgb8(picture);
    let hs = hashes_of_image(&img, icfg)?;
    let mirrored = if icfg.mirror {
        crate::mirror::hashes(&img, icfg)?
    } else {
        Vec::new()
    };
    drop(img);
    let mut recs = Vec::new();
    if let Some(h) = exact {
        recs.push(HashRecord::whole(HashKind::of_blake3(h), "blake3", h));
    }
    recs.extend(lookalike::to_records(&hs));
    recs.extend(motion);
    let rec = store.record_file(path, "video", exact, &recs)?;
    let matches =
        lookalike::matches_with_mirror(store, rec.file_id, &hs, &mirrored, icfg, &icfg.distance)?;
    for m in &matches {
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: rec.file_id,
                b_file: m.file_id,
                relation: propose::POSSIBLE_SAME.into(),
                score: m.score,
                offset_ms: None,
                length_ms: None,
                evidence: format!(
                    "still-picture video, picture hashed as an image; {}",
                    lookalike::evidence_of(m)
                ),
            },
        )?;
    }
    Ok((rec.file_id, matches))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::PerceptualHash;
    use crate::image::tests::picture;

    fn frames(pics: &[image::RgbImage], cfg: &VideoCfg) -> Vec<FrameHashes> {
        let icfg = crate::image::ImageCfg {
            algos: cfg.algos.clone(),
            ..Default::default()
        };
        pics.iter()
            .enumerate()
            .map(|(i, p)| FrameHashes {
                time_ms: i as i64 * 1000,
                hashes: hashes_of_image(&image::DynamicImage::ImageRgb8(p.clone()), &icfg).unwrap(),
                mirrored: Vec::<PerceptualHash>::new(),
            })
            .collect()
    }

    #[test]
    fn a_picture_that_never_changes_is_still_and_a_changing_one_is_not() {
        let cfg = VideoCfg::default();
        let same = vec![picture(2, 64, 64); 5];
        assert!(is_still(&frames(&same, &cfg), &cfg));
        let moving: Vec<_> = (0..5).map(|i| picture(i, 64, 64)).collect();
        assert!(!is_still(&frames(&moving, &cfg), &cfg));
        // Too few frames to tell.
        assert!(!is_still(&frames(&same[..2], &cfg), &cfg));
    }

    #[test]
    fn the_motion_fraction_is_the_share_of_frames_that_change_and_is_stored_with_the_hashes() {
        use crate::video::{motion_fraction, motion_record};
        let cfg = VideoCfg::default();
        let same = vec![picture(2, 64, 64); 5];
        assert_eq!(motion_fraction(&frames(&same, &cfg), &cfg), Some(0.0));
        let moving: Vec<_> = (0..5).map(|i| picture(i, 64, 64)).collect();
        let f = motion_fraction(&frames(&moving, &cfg), &cfg).unwrap();
        assert!(f > 0.0 && f <= 1.0, "{f}");
        // two still halves and a cut between them: 1 of 3 steps changes
        let cut = [
            picture(2, 64, 64),
            picture(2, 64, 64),
            picture(9, 64, 64),
            picture(9, 64, 64),
        ];
        let f = motion_fraction(&frames(&cut, &cfg), &cfg).unwrap();
        assert!((f - 1.0 / 3.0).abs() < 1e-9, "{f}");
        assert_eq!(motion_fraction(&frames(&same[..1], &cfg), &cfg), None);
        let r = motion_record(&frames(&cut, &cfg), &cfg).unwrap();
        assert_eq!(
            (r.kind.as_str(), r.algo.as_str(), r.value.as_str()),
            ("motion", "fraction", "0.3333")
        );
        assert_eq!(r.params, "change_distance=4");
    }

    #[test]
    fn the_still_picture_finds_its_cover_image_and_stores_no_frame_sequence() {
        let d = tempfile::tempdir().unwrap();
        let cover = d.path().join("cover.png");
        picture(6, 640, 640).save(&cover).unwrap();
        let video = d.path().join("song.mp4");
        std::fs::write(&video, b"not really a video").unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = VideoCfg::default();
        let icfg = &cfg.image;
        lookalike::record_image(&mut s, &cover, None, icfg, &icfg.distance, false).unwrap();
        let small = image::DynamicImage::ImageRgb8(picture(6, 640, 640))
            .resize_exact(64, 64, image::imageops::FilterType::Triangle)
            .into_rgb8();
        let (id, m) = record(&mut s, &video, None, small, None, &cfg).unwrap();
        assert_eq!(m.len(), 1, "{m:?}");
        let timed: i64 = s
            .conn()
            .query_row(
                "SELECT count(*) FROM hashes WHERE file_id = ?1 AND start_ms IS NOT NULL AND start_ms >= 0",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(timed, 0);
        let props = propose::list(s.conn()).unwrap();
        assert_eq!(props.len(), 1);
    }
}
