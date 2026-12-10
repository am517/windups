//! Cover art for one file: a poster Daniel saved locally, or one downloaded from the URL in his
//! record into a temporary file that is removed afterwards. Only JPEG and PNG are embedded
//! (MP4 covr allows only those).
use crate::config::Art;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// An image ready to embed. A downloaded one is deleted when this is dropped.
pub struct Image {
    /// Where the image is.
    pub path: PathBuf,
    temp: bool,
}

impl Drop for Image {
    fn drop(&mut self) {
        if self.temp {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// True for JPEG or PNG bytes.
pub fn is_jpeg_or_png(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(&[0x89, b'P', b'N', b'G'])
}

/// The poster as an image file, `Ok(None)` when there is none to embed (none recorded, or
/// downloads are off). `Err` says why a poster that exists could not be had.
pub fn obtain(poster: &str, cfg: &Art) -> Result<Option<Image>, String> {
    if poster.is_empty() || !cfg.embed {
        return Ok(None);
    }
    if poster.starts_with("http://") || poster.starts_with("https://") {
        if !cfg.fetch {
            return Ok(None);
        }
        return download(poster, cfg).map(Some);
    }
    let p = windups::paths::expand(poster);
    let head = read_head(&p).map_err(|e| format!("the saved poster could not be read ({e})"))?;
    if !is_jpeg_or_png(&head) {
        return Err("the saved poster is not JPEG or PNG".into());
    }
    Ok(Some(Image {
        path: p,
        temp: false,
    }))
}

fn read_head(p: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut b = vec![0u8; 8];
    let n = std::fs::File::open(p)?.read(&mut b)?;
    b.truncate(n);
    Ok(b)
}

fn download(url: &str, cfg: &Art) -> Result<Image, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(cfg.timeout_secs.max(1))))
        .http_status_as_error(false)
        .build()
        .into();
    let mut r = agent
        .get(url)
        .call()
        .map_err(|e| format!("the download failed ({e})"))?;
    if !r.status().is_success() {
        return Err(format!(
            "the download failed (HTTP {})",
            r.status().as_u16()
        ));
    }
    let bytes = r
        .body_mut()
        .with_config()
        .limit(cfg.max_bytes)
        .read_to_vec()
        .map_err(|e| format!("the download failed ({e})"))?;
    if !is_jpeg_or_png(&bytes) {
        return Err("the downloaded poster is not JPEG or PNG".into());
    }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("lauren-art-{}-{n}.img", std::process::id()));
    std::fs::write(&path, &bytes).map_err(|e| format!("the poster could not be saved ({e})"))?;
    Ok(Image { path, temp: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Art {
        crate::config::Config::load(Some(Path::new("/nonexistent")))
            .unwrap()
            .art
    }

    #[test]
    fn no_poster_or_a_bad_local_one() {
        assert!(obtain("", &cfg()).unwrap().is_none());
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("p.jpg");
        std::fs::write(&p, b"GIF89a").unwrap();
        let e = obtain(&p.to_string_lossy(), &cfg()).err().unwrap();
        assert!(e.contains("not JPEG or PNG"), "{e}");
        std::fs::write(&p, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        let img = obtain(&p.to_string_lossy(), &cfg()).unwrap().unwrap();
        drop(img);
        assert!(p.exists(), "a saved poster is never deleted");
    }

    #[test]
    fn a_failed_download_says_why() {
        let e = obtain("http://127.0.0.1:9/p.jpg", &cfg()).err().unwrap();
        assert!(e.starts_with("the download failed"), "{e}");
    }
}
