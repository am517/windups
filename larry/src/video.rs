//! Video look-alike sequences: sample about one frame per second with a local ffmpeg (optional,
//! found at runtime), and hash each sampled frame with the image perceptual hashes (image.rs).
//! The result is a timed sequence `(time_ms, hash)` per algorithm, stored one row per frame in
//! `hashes` (kind `perceptual`, with `start_ms`). Sequence alignment (align.rs) then decides
//! same, clip (with offset) or close.
//!
//! ffmpeg is never linked: Larry runs the `ffmpeg` binary if it is on PATH (or at `[video]
//! ffmpeg`). Without it, video look-alikes are skipped with a plain reason; exact hashes still
//! work. Frames are read from ffmpeg's stdout as small raw RGB images (one at a time), so memory
//! stays flat however long the video is.
use crate::image::{ImageCfg, PerceptualHash, hashes_of_image};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Settings for video look-alike sequences (`[video]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct VideoCfg {
    /// Compute video look-alike sequences at all.
    pub enabled: bool,
    /// The ffmpeg binary: a path, or a name found on PATH. Empty = `ffmpeg`.
    pub ffmpeg: String,
    /// Frames sampled per second.
    pub sample_fps: f64,
    /// Sampled frame size (square) before hashing; the hasher shrinks it further.
    pub frame_size: u32,
    /// Frame-hash algorithms: dhash, phash, ahash, blockhash.
    pub algos: Vec<String>,
    /// Bits differing (of 64) at or below which two frames count as the same picture (used when
    /// no per-algorithm value is set in `[video.frame_distance]`).
    pub frame_max_distance: u32,
    /// Per-algorithm frame thresholds (`[video.frame_distance]`).
    pub frame_distance: crate::lookalike::DistanceCfg,
    /// Share of the shorter video that must overlap at an offset before that offset is considered.
    pub min_overlap: f64,
    /// Unmatched query frames allowed inside one aligned run.
    pub max_gap_frames: u32,
    /// Share of the query's frames matched in one run for "same" or "clip".
    pub coverage_match: f64,
    /// Lower share for "close" (a recut, a different edit).
    pub coverage_close: f64,
    /// Duration ratio (shorter / longer) at or above which a full match is "same", else "clip".
    pub same_duration_ratio: f64,
    /// Also align the left-right mirror of each new video's frames with the stored videos.
    pub mirror: bool,
    /// A video whose sampled frames all stay within this many bits (of 64, every algorithm) of
    /// the first frame is a still picture: handled as audio with cover art (still.rs).
    pub still_max_distance: u32,
    /// Sampled frames needed before a video can count as a still picture.
    pub still_min_frames: usize,
    /// A sampled frame counts as changed when, for any algorithm, it differs from the frame
    /// before it by more than this many bits (of 64). The motion fraction is the share of
    /// changed frames.
    pub motion_change_distance: u32,
    /// Image settings for hashing a still picture once, copied from `[image]` at load.
    #[serde(skip)]
    pub image: crate::image::ImageCfg,
    /// The look-alike index settings, copied from `[index]` when the config loads.
    #[serde(skip)]
    pub index: crate::index::IndexCfg,
}

impl Default for VideoCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            ffmpeg: String::new(),
            sample_fps: 1.0,
            frame_size: 64,
            algos: vec!["dhash".into(), "phash".into()],
            frame_max_distance: 10,
            frame_distance: crate::lookalike::DistanceCfg {
                dhash: Some(10),
                phash: Some(20),
                ..Default::default()
            },
            min_overlap: 0.5,
            max_gap_frames: 2,
            coverage_match: 0.8,
            coverage_close: 0.4,
            same_duration_ratio: 0.9,
            mirror: true,
            still_max_distance: 4,
            still_min_frames: 3,
            motion_change_distance: 4,
            image: Default::default(),
            index: Default::default(),
        }
    }
}

/// Share of sampled frames that changed from the frame before (0 to 1); `None` with fewer than
/// two frames. A video that never changes gives 0 (still picture), one that always does gives 1.
pub fn motion_fraction(frames: &[FrameHashes], cfg: &VideoCfg) -> Option<f64> {
    if frames.len() < 2 {
        return None;
    }
    let changed = frames
        .windows(2)
        .filter(|w| {
            w[1].hashes.iter().any(|h| {
                w[0].hashes
                    .iter()
                    .find(|x| x.algo == h.algo)
                    .and_then(|x| crate::image::distance(&x.value, &h.value))
                    .is_some_and(|d| d > cfg.motion_change_distance)
            })
        })
        .count();
    Some(changed as f64 / (frames.len() - 1) as f64)
}

/// The motion fraction as a record to store with the file's hashes (`motion` / `fraction`; the
/// threshold that made it is kept in `params`).
pub fn motion_record(frames: &[FrameHashes], cfg: &VideoCfg) -> Option<crate::store::HashRecord> {
    let f = motion_fraction(frames, cfg)?;
    let mut r = crate::store::HashRecord::whole(
        crate::kinds::HashKind::Motion,
        "fraction",
        &format!("{f:.4}"),
    );
    r.params = format!("change_distance={}", cfg.motion_change_distance);
    Some(r)
}

/// One sampled frame's hashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameHashes {
    pub time_ms: i64,
    pub hashes: Vec<PerceptualHash>,
    /// Hashes of the frame's left-right mirror (empty unless `[video] mirror`). Not stored.
    pub mirrored: Vec<PerceptualHash>,
}

/// What sampling one video gives: frame hashes, and the first frame kept as a small picture
/// (`frame_size` square), so a still picture can be hashed once as an image.
pub struct Sampled {
    pub frames: Vec<FrameHashes>,
    pub first: Option<image::RgbImage>,
}

/// Why a video could not be sampled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoSkip {
    /// No ffmpeg binary found.
    NoFfmpeg,
    /// ffmpeg ran but failed (unreadable or unsupported file).
    Failed(String),
}

impl std::fmt::Display for VideoSkip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VideoSkip::NoFfmpeg => write!(
                f,
                "ffmpeg not found (video look-alikes skipped; set [video] ffmpeg or install ffmpeg)"
            ),
            VideoSkip::Failed(e) => write!(f, "ffmpeg failed: {e}"),
        }
    }
}

/// Finds the ffmpeg binary: the configured path, else `ffmpeg` on PATH.
pub fn find_ffmpeg(cfg: &VideoCfg) -> Option<PathBuf> {
    let name = if cfg.ffmpeg.is_empty() {
        "ffmpeg"
    } else {
        cfg.ffmpeg.as_str()
    };
    let p = Path::new(name);
    if p.components().count() > 1 {
        return p.is_file().then(|| p.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|c| c.is_file())
}

/// Samples frames at `sample_fps` and hashes each one. Streams frames; only the small hashes
/// are kept.
pub fn sample(path: &Path, cfg: &VideoCfg) -> Result<Vec<FrameHashes>, VideoSkip> {
    sample_with_first(path, cfg).map(|s| s.frames)
}

/// Like `sample`, and also keeps the first frame (a few KB) for the still-picture check.
pub fn sample_with_first(path: &Path, cfg: &VideoCfg) -> Result<Sampled, VideoSkip> {
    let ffmpeg = find_ffmpeg(cfg).ok_or(VideoSkip::NoFfmpeg)?;
    let size = cfg.frame_size.max(8);
    let fps = if cfg.sample_fps > 0.0 {
        cfg.sample_fps
    } else {
        1.0
    };
    let mut child = Command::new(&ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-an",
            "-sn",
            "-vf",
            &format!("fps={fps},scale={size}:{size}:flags=area"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| VideoSkip::Failed(e.to_string()))?;
    let mut out = child.stdout.take().expect("piped stdout");
    let frame_bytes = (size * size * 3) as usize;
    let mut buf = vec![0u8; frame_bytes];
    let icfg = ImageCfg {
        algos: cfg.algos.clone(),
        ..Default::default()
    };
    let mut frames = Vec::new();
    let mut first = None;
    let mut idx: i64 = 0;
    loop {
        let mut filled = 0;
        while filled < frame_bytes {
            match out.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) => return Err(VideoSkip::Failed(e.to_string())),
            }
        }
        if filled < frame_bytes {
            break;
        }
        let img = image::RgbImage::from_raw(size, size, buf.clone())
            .ok_or_else(|| VideoSkip::Failed("bad frame size".into()))?;
        let img = image::DynamicImage::ImageRgb8(img);
        let hashes = hashes_of_image(&img, &icfg).map_err(VideoSkip::Failed)?;
        let mirrored = if cfg.mirror {
            crate::mirror::hashes(&img, &icfg).map_err(VideoSkip::Failed)?
        } else {
            Vec::new()
        };
        if first.is_none() {
            first = Some(img.into_rgb8());
        }
        frames.push(FrameHashes {
            time_ms: (idx as f64 * 1000.0 / fps).round() as i64,
            hashes,
            mirrored,
        });
        idx += 1;
    }
    let status = child.wait().map_err(|e| VideoSkip::Failed(e.to_string()))?;
    if !status.success() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        let last = err.lines().last().unwrap_or("unknown error").to_string();
        return Err(VideoSkip::Failed(last));
    }
    Ok(Sampled { frames, first })
}
