//! JPEG copies for embedding in media files.
//! Quality and longest side come from `[embed]` (defaults 90 and 1000). PNG sources become JPEG
//! when `[embed] png_to_jpeg` is true. The source file is never written.
use crate::archive::{Kind, kind};
use crate::config::Config;
use image::GenericImageView;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use std::path::{Path, PathBuf};

/// Output path: `<embed dir>/<stem>.jpg`.
pub fn output_path(dir: &Path, src: &Path) -> PathBuf {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    dir.join(format!("{stem}.jpg"))
}

/// Scale so the longest side is at most `max_side`. `max_side == 0` leaves the size.
pub fn fitted(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if max_side == 0 || (width <= max_side && height <= max_side) {
        return (width, height);
    }
    if width >= height {
        let h = ((height as u64 * max_side as u64) / width as u64).max(1) as u32;
        (max_side, h)
    } else {
        let w = ((width as u64 * max_side as u64) / height as u64).max(1) as u32;
        (w, max_side)
    }
}

/// Plan or write one embed JPEG.
pub fn embed(cfg: &Config, src: &Path, dry_run: bool) -> Result<String, String> {
    if !src.is_file() {
        return Err(format!("{}: not a file", src.display()));
    }
    let k = kind(src)?;
    if k == Kind::Other {
        return Err(format!("{}: not a JPEG, PNG or WebP", src.display()));
    }
    if k == Kind::Png && !cfg.embed.png_to_jpeg {
        return Err(format!(
            "{}: PNG to JPEG is off ([embed] png_to_jpeg)",
            src.display()
        ));
    }
    let dir = cfg.embed_dir();
    let dest = output_path(&dir, src);
    let q = cfg.embed.jpeg_quality;
    if !(1..=100).contains(&q) {
        return Err(format!("embed.jpeg_quality {q} is not 1-100"));
    }
    if dry_run {
        return Ok(format!(
            "dry run: would write embed JPEG {} from {}\n  quality {q}, longest side {}\n  source left unchanged\n",
            dest.display(),
            src.display(),
            cfg.embed.max_side
        ));
    }
    if dest.exists() {
        return Err(format!(
            "{} already exists; Kate does not overwrite an embed copy",
            dest.display()
        ));
    }
    let img = image::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let (w, h) = img.dimensions();
    let (nw, nh) = fitted(w, h, cfg.embed.max_side);
    let img = if (nw, nh) != (w, h) {
        img.resize_exact(nw, nh, FilterType::Lanczos3)
    } else {
        img
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = std::fs::File::create(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut enc = JpegEncoder::new_with_quality(file, q);
    enc.encode_image(&img)
        .map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(format!(
        "embed {} -> {} ({nw}x{nh}, quality {q})\n",
        src.display(),
        dest.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_side_is_capped_and_aspect_kept() {
        assert_eq!(fitted(2000, 1000, 1000), (1000, 500));
        assert_eq!(fitted(500, 2000, 1000), (250, 1000));
        assert_eq!(fitted(800, 600, 1000), (800, 600));
        assert_eq!(fitted(800, 600, 0), (800, 600));
    }

    #[test]
    fn png_embed_writes_jpeg_and_leaves_source() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("cover.png");
        let img = image::RgbImage::from_pixel(40, 20, image::Rgb([10, 20, 30]));
        img.save(&png).unwrap();
        let before = std::fs::read(&png).unwrap();
        let mut cfg = Config::load(None).unwrap();
        cfg.embed.dir = d.path().join("embed").display().to_string();
        assert_eq!(cfg.embed.jpeg_quality, 90);
        assert_eq!(cfg.embed.max_side, 1000);
        let msg = embed(&cfg, &png, false).unwrap();
        assert!(msg.contains("quality 90"), "{msg}");
        let dest = d.path().join("embed/cover.jpg");
        let bytes = std::fs::read(&dest).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(std::fs::read(&png).unwrap(), before);
    }
}
