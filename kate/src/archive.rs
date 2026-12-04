//! Archive artwork as JPEG XL, lossless from a JPEG source, using a local `cjxl`.
//! The source file is read, never written. PNG and WebP are archived as lossless JPEG XL from pixels
//! only when `[archive] pixel_lossless` is true (default off).
use crate::config::Config;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Image kind Kate recognizes from the file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Other,
}

/// Read the header and classify the file.
pub fn kind(path: &Path) -> Result<Kind, String> {
    let mut buf = [0u8; 12];
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    use std::io::Read;
    let n = f
        .read(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let b = &buf[..n];
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok(Kind::Jpeg);
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Ok(Kind::Png);
    }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return Ok(Kind::Webp);
    }
    Ok(Kind::Other)
}

/// True when the file starts with the JPEG SOI marker.
pub fn is_jpeg(path: &Path) -> Result<bool, String> {
    let mut buf = [0u8; 3];
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    use std::io::Read;
    let n = f
        .read(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(n == 3 && buf == [0xFF, 0xD8, 0xFF])
}

/// Where the archive copy would be written: `<archive dir>/<stem>.jxl`.
pub fn output_path(archive_dir: &Path, src: &Path) -> PathBuf {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    archive_dir.join(format!("{stem}.jxl"))
}

/// The `cjxl` arguments for lossless JPEG XL from pixels (PNG, WebP). Distance 0 is lossless.
pub fn pixel_args(src: &Path, dest: &Path) -> Vec<String> {
    vec![
        src.display().to_string(),
        dest.display().to_string(),
        "--distance=0".into(),
    ]
}

/// The `cjxl` arguments for a lossless JPEG recompression.
pub fn args(src: &Path, dest: &Path, lossless_jpeg: bool) -> Vec<String> {
    let mut a = vec![src.display().to_string(), dest.display().to_string()];
    if lossless_jpeg {
        a.push("--lossless_jpeg=1".into());
    }
    a
}

/// Plan or run one archive conversion.
pub fn archive(cfg: &Config, src: &Path, dry_run: bool) -> Result<String, String> {
    if !src.is_file() {
        return Err(format!("{}: not a file", src.display()));
    }
    let k = kind(src)?;
    let pixel = matches!(k, Kind::Png | Kind::Webp);
    if k == Kind::Other || (pixel && !cfg.archive.pixel_lossless) {
        return Err(format!(
            "{}: not archived. JPEG is archived losslessly. PNG and WebP need [archive] pixel_lossless = true",
            src.display()
        ));
    }
    let dir = cfg.archive_dir();
    let dest = output_path(&dir, src);
    let enc = cfg.encoder();
    let a = if pixel {
        pixel_args(src, &dest)
    } else {
        args(src, &dest, cfg.archive.lossless_jpeg)
    };
    let shown = format!("{enc} {}", a.join(" "));
    if dry_run {
        return Ok(format!(
            "dry run: would archive {} as {}\n  {shown}\n  source left unchanged\n",
            src.display(),
            dest.display()
        ));
    }
    if dest.exists() {
        return Err(format!(
            "{} already exists; Kate does not overwrite an archived copy",
            dest.display()
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let out = Command::new(enc).args(&a).output().map_err(|_| {
        format!("{enc} is not installed (optional; install jpeg-xl to archive artwork)")
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{enc} failed: {}", err.trim()));
    }
    Ok(format!(
        "archived {} -> {}\n",
        src.display(),
        dest.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_magic_is_detected_and_png_is_not() {
        let d = tempfile::tempdir().unwrap();
        let jpg = d.path().join("a.jpg");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        let png = d.path().join("a.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G']).unwrap();
        assert!(is_jpeg(&jpg).unwrap());
        assert!(!is_jpeg(&png).unwrap());
    }

    #[test]
    fn dry_run_names_the_encoder_and_does_not_write() {
        let d = tempfile::tempdir().unwrap();
        let jpg = d.path().join("poster.jpg");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0, 0x00]).unwrap();
        let mut cfg = Config::load(None).unwrap();
        cfg.archive.dir = d.path().join("archive").display().to_string();
        let msg = archive(&cfg, &jpg, true).unwrap();
        assert!(msg.contains("dry run"));
        assert!(msg.contains("--lossless_jpeg=1"));
        assert!(!d.path().join("archive").exists());
    }

    #[test]
    fn png_is_archived_only_when_pixel_lossless_is_on() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("art.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0, 0, 0, 0]).unwrap();
        let mut cfg = Config::load(None).unwrap();
        cfg.archive.dir = d.path().join("archive").display().to_string();
        assert!(!cfg.archive.pixel_lossless);
        let err = archive(&cfg, &png, true).unwrap_err();
        assert!(err.contains("pixel_lossless"), "{err}");
        cfg.archive.pixel_lossless = true;
        let msg = archive(&cfg, &png, true).unwrap();
        assert!(msg.contains("--distance=0"), "{msg}");
        assert!(!d.path().join("archive").exists());
    }

    #[test]
    fn a_png_is_refused_without_writing() {
        let d = tempfile::tempdir().unwrap();
        let png = d.path().join("art.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G']).unwrap();
        let err = archive(&Config::load(None).unwrap(), &png, true).unwrap_err();
        assert!(err.contains("pixel_lossless"));
    }
}
