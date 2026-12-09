//! Perceptual (look-alike) hashes of images: the same picture after resizing, recompression,
//! mild colour change or a small crop gives a close hash. A close match only opens a
//! `possible_same` proposal (propose.rs); Larry never merges entries.
//!
//! Algorithms (all from `image_hasher`, pure Rust):
//! - `dhash`: gradient hash (compare neighbouring pixels);
//! - `phash`: DCT preprocessing followed by the median hash (the classic pHash);
//! - `ahash`: mean hash (compare pixels with the average);
//! - `blockhash`: block-mean hash (Blockhash.io).
//!
//! Which ones run, and the proposal thresholds, are in `[image]` in larry.toml. The benchmark
//! (docs/larry_benchmarks.md) records which ones earn their cost.
//!
//! Images are decoded by the `image` crate (JPEG, PNG, GIF, BMP, WebP, TIFF; pure Rust). Other
//! formats are reported as "not decoded" and skipped; nothing is guessed.
use serde::Deserialize;
use std::path::Path;

/// Settings for image look-alike hashes (`[image]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ImageCfg {
    /// Compute image look-alike hashes at all.
    pub enabled: bool,
    /// Algorithms to compute, in order: dhash, phash, ahash, blockhash.
    pub algos: Vec<String>,
    /// Hash side in bits; 8 gives a 64-bit hash.
    pub hash_size: u32,
    /// Hamming distance (bits) at or below which two hashes open a proposal.
    pub max_distance: u32,
    /// Per-algorithm thresholds (`[image.distance]`).
    pub distance: crate::lookalike::DistanceCfg,
    /// Also compare the left-right mirror of each new image with the stored images (mirror.rs).
    pub mirror: bool,
    /// The look-alike index settings, copied from `[index]` when the config loads.
    #[serde(skip)]
    pub index: crate::index::IndexCfg,
}

impl Default for ImageCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            algos: vec!["dhash".into(), "phash".into()],
            hash_size: 8,
            max_distance: 10,
            distance: crate::lookalike::DistanceCfg::default(),
            mirror: true,
            index: Default::default(),
        }
    }
}

/// The image look-alike algorithms Larry knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    Dhash,
    Phash,
    Ahash,
    Blockhash,
}

impl Algo {
    pub const ALL: &'static [Algo] = &[Algo::Dhash, Algo::Phash, Algo::Ahash, Algo::Blockhash];

    /// The stored algorithm name.
    pub fn as_str(self) -> &'static str {
        match self {
            Algo::Dhash => "dhash",
            Algo::Phash => "phash",
            Algo::Ahash => "ahash",
            Algo::Blockhash => "blockhash",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|a| a.as_str() == s)
    }
}

/// One perceptual hash: algorithm, settings and hex value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerceptualHash {
    pub algo: Algo,
    pub params: String,
    pub value: String,
}

/// Settings string stored with a hash, so only hashes made the same way are compared.
pub fn params(cfg: &ImageCfg) -> String {
    format!("size={}x{}", cfg.hash_size, cfg.hash_size)
}

fn hasher(algo: Algo, size: u32) -> image_hasher::Hasher {
    use image_hasher::{HashAlg, HasherConfig};
    let cfg = HasherConfig::new().hash_size(size, size);
    let cfg = match algo {
        Algo::Dhash => cfg.hash_alg(HashAlg::Gradient),
        Algo::Phash => cfg.hash_alg(HashAlg::Median).preproc_dct(),
        Algo::Ahash => cfg.hash_alg(HashAlg::Mean),
        Algo::Blockhash => cfg.hash_alg(HashAlg::Blockhash),
    };
    cfg.to_hasher()
}

/// Decode an image file.
pub fn decode(path: &Path) -> Result<image::DynamicImage, String> {
    image::ImageReader::open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .decode()
        .map_err(|e| format!("{}: not decoded: {e}", path.display()))
}

/// The configured algorithms for an already decoded image.
pub fn hashes_of_image(
    img: &image::DynamicImage,
    cfg: &ImageCfg,
) -> Result<Vec<PerceptualHash>, String> {
    let mut out = Vec::new();
    for name in &cfg.algos {
        let algo =
            Algo::parse(name).ok_or_else(|| format!("[image] algos: unknown algorithm {name}"))?;
        let h = hasher(algo, cfg.hash_size).hash_image(img);
        out.push(PerceptualHash {
            algo,
            params: params(cfg),
            value: hex(h.as_bytes()),
        });
    }
    Ok(out)
}

/// The configured algorithms for an image file.
pub fn hashes_of_file(path: &Path, cfg: &ImageCfg) -> Result<Vec<PerceptualHash>, String> {
    let img = decode(path)?;
    hashes_of_image(&img, cfg)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Hamming distance in bits between two hex hashes of the same length; `None` if not comparable.
pub fn distance(a: &str, b: &str) -> Option<u32> {
    let (a, b) = (unhex(a)?, unhex(b)?);
    (a.len() == b.len()).then(|| a.iter().zip(&b).map(|(x, y)| (x ^ y).count_ones()).sum())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A deterministic picture: smooth gradients plus a few shapes, so hashes have structure.
    pub fn picture(seed: u32, w: u32, h: u32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let s = seed as f32;
            let r = 128.0 + 100.0 * ((fx * (3.0 + s) + s).sin());
            let g = 128.0 + 100.0 * ((fy * (2.0 + s * 0.7) - s).cos());
            let b = 255.0 * ((fx + fy) * 0.5);
            let in_box = (fx - 0.3 - 0.1 * s).abs() < 0.12 && (fy - 0.6).abs() < 0.15;
            if in_box {
                image::Rgb([20, 20, 30])
            } else {
                image::Rgb([r as u8, g as u8, b as u8])
            }
        })
    }

    #[test]
    fn resized_and_recompressed_images_stay_close_and_different_ones_do_not() {
        let d = tempfile::tempdir().unwrap();
        let base = picture(1, 640, 480);
        let p0 = d.path().join("base.png");
        base.save(&p0).unwrap();
        let p1 = d.path().join("small.jpg");
        image::DynamicImage::ImageRgb8(base.clone())
            .resize_exact(320, 240, image::imageops::FilterType::Triangle)
            .save(&p1)
            .unwrap();
        let other = d.path().join("other.png");
        picture(4, 640, 480).save(&other).unwrap();
        let cfg = ImageCfg {
            algos: vec![
                "dhash".into(),
                "phash".into(),
                "ahash".into(),
                "blockhash".into(),
            ],
            ..Default::default()
        };
        let (h0, h1, ho) = (
            hashes_of_file(&p0, &cfg).unwrap(),
            hashes_of_file(&p1, &cfg).unwrap(),
            hashes_of_file(&other, &cfg).unwrap(),
        );
        for i in 0..h0.len() {
            let same = distance(&h0[i].value, &h1[i].value).unwrap();
            let diff = distance(&h0[i].value, &ho[i].value).unwrap();
            assert!(
                same <= 10,
                "{}: resized copy distance {same}",
                h0[i].algo.as_str()
            );
            assert!(
                diff > same,
                "{}: different picture {diff} vs copy {same}",
                h0[i].algo.as_str()
            );
        }
    }

    #[test]
    fn unknown_algorithm_is_an_error_and_bad_files_are_reported() {
        let cfg = ImageCfg {
            algos: vec!["wavelet".into()],
            ..Default::default()
        };
        let img = image::DynamicImage::ImageRgb8(picture(1, 32, 32));
        assert!(
            hashes_of_image(&img, &cfg)
                .unwrap_err()
                .contains("unknown algorithm")
        );
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x.png");
        std::fs::write(&f, b"not an image").unwrap();
        assert!(decode(&f).unwrap_err().contains("not decoded"));
    }

    #[test]
    fn distance_counts_differing_bits() {
        assert_eq!(distance("00ff", "00fe"), Some(1));
        assert_eq!(distance("00", "0000"), None);
        assert_eq!(distance("zz", "00"), None);
    }
}
