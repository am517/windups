//! The mirrored-hash pass: hashes of the left-right mirror of a picture, computed when a file is
//! recorded and compared with the stored (unmirrored) hashes of the other files. A mirrored copy
//! of A, hashed mirrored, gives A's hash, so mirrors are found without storing a second set of
//! hashes. Whole-image dHash and pHash miss mirrors (docs/larry_benchmarks.md).
//!
//! On for images with `[image] mirror` and for video frames with `[video] mirror`.
use crate::image::{ImageCfg, PerceptualHash, hashes_of_image};

/// The configured image hashes of the left-right mirror of `img`.
pub fn hashes(img: &image::DynamicImage, cfg: &ImageCfg) -> Result<Vec<PerceptualHash>, String> {
    hashes_of_image(&img.fliph(), cfg)
}

/// Evidence text for a match found through the mirrored hashes.
pub fn evidence(distances: &str) -> String {
    format!("mirrored (left-right); {distances}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::picture;
    use std::path::Path;

    #[test]
    fn the_mirror_of_a_mirror_hashes_like_the_original() {
        let cfg = ImageCfg::default();
        let a = image::DynamicImage::ImageRgb8(picture(3, 320, 240));
        let m = a.fliph();
        assert_eq!(
            hashes(&m, &cfg).unwrap(),
            hashes_of_image(&a, &cfg).unwrap()
        );
        assert_ne!(
            hashes(&a, &cfg).unwrap(),
            hashes_of_image(&a, &cfg).unwrap()
        );
    }

    /// Benchmark of the mirror pass (docs/larry_benchmarks.md): records 12 bases and 7 variants
    /// each, with the pass off and on, and prints time, mirror recall and false matches.
    /// `cargo test -p larry --release mirror_pass_benchmark -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn mirror_pass_benchmark() {
        use crate::lookalike::record_image;
        use crate::store::Store;
        let d = tempfile::tempdir().unwrap();
        let variants = [
            "resize", "jpeg", "bright", "m", "m_resize", "m_jpeg", "m_bright",
        ];
        let mut files = Vec::new();
        for seed in 1..=12u32 {
            let base = image::DynamicImage::ImageRgb8(picture(seed, 1024, 768));
            let p = d.path().join(format!("s{seed}_base.png"));
            base.save(&p).unwrap();
            files.push((seed, "base", p));
            for v in variants {
                let img = if v.starts_with('m') {
                    base.fliph()
                } else {
                    base.clone()
                };
                let img = match v.trim_start_matches("m_") {
                    "resize" => img.resize_exact(512, 384, image::imageops::FilterType::Triangle),
                    "bright" => img.brighten(40),
                    _ => img,
                };
                let ext = if v.ends_with("jpeg") { "jpg" } else { "png" };
                let p = d.path().join(format!("s{seed}_{v}.{ext}"));
                img.to_rgb8().save(&p).unwrap();
                files.push((seed, v, p));
            }
        }
        for mirror in [false, true] {
            let mut s = Store::open(&d.path().join(format!("b{mirror}.db")), 5).unwrap();
            let cfg = ImageCfg {
                mirror,
                ..Default::default()
            };
            let t0 = std::time::Instant::now();
            let (mut found_mirror, mut found_core, mut false_matches) = (0, 0, 0);
            for (seed, v, p) in &files {
                let (_, _, m) = record_image(&mut s, p, None, &cfg, &cfg.distance, false).unwrap();
                let base_name = format!("s{seed}_base.png");
                let hit = m.iter().any(|m| m.path.ends_with(&base_name));
                false_matches += m
                    .iter()
                    .filter(|m| {
                        !Path::new(&m.path)
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .starts_with(&format!("s{seed}_"))
                    })
                    .count();
                match *v {
                    "base" => {}
                    v if v.starts_with('m') => found_mirror += usize::from(hit),
                    _ => found_core += usize::from(hit),
                }
            }
            let ms = t0.elapsed().as_secs_f64() * 1000.0 / files.len() as f64;
            println!(
                "mirror={mirror}: {ms:.1} ms/image incl. decode and store; core {found_core}/36; mirrored {found_mirror}/48; false matches {false_matches}"
            );
        }
    }
}
