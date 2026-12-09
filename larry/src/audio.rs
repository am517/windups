//! Audio fingerprints (Chromaprint algorithm) for audio files and the audio track of videos.
//! Decoding is pure Rust (symphonia) for MP3, FLAC, WAV, Ogg Vorbis, AAC/M4A and PCM. For other
//! codecs (for example Opus), the optional local ffmpeg binary decodes to mono 11025 Hz PCM; when
//! it is missing too, the file is skipped with a plain reason. Nothing is linked to ffmpeg and
//! nothing phones home.
//!
//! A fingerprint is a sequence of 32-bit items, one about every 0.124 s. It is stored as one
//! `hashes` row (kind `audio`, algo `chromaprint`) with the raw items in hex. Two fingerprints are
//! aligned by `rusty_chromaprint::match_fingerprints`, which returns similar segments with their
//! positions in both files: that gives same, clip (with offset) or close.
use rusty_chromaprint::{Configuration, Fingerprinter};
use serde::Deserialize;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Settings for audio fingerprints (`[audio]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct AudioCfg {
    /// Compute audio fingerprints at all.
    pub enabled: bool,
    /// The ffmpeg binary used only when the pure-Rust decoder cannot read a file. Empty = `ffmpeg`.
    pub ffmpeg: String,
    /// Use ffmpeg as a fallback decoder for unsupported codecs.
    pub ffmpeg_fallback: bool,
    /// Segment score (0 = identical, 32 = unrelated; lower is better) at or below which a matched
    /// segment counts.
    pub max_segment_score: f64,
    /// Share of the shorter file covered by matched segments for "same" or "clip".
    pub coverage_match: f64,
    /// Lower share for "close".
    pub coverage_close: f64,
    /// Duration ratio (shorter / longer) at or above which a full match is "same", else "clip".
    pub same_duration_ratio: f64,
    /// The look-alike index settings, copied from `[index]` when the config loads.
    #[serde(skip)]
    pub index: crate::index::IndexCfg,
}

impl Default for AudioCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            ffmpeg: String::new(),
            ffmpeg_fallback: true,
            max_segment_score: 6.0,
            coverage_match: 0.8,
            coverage_close: 0.4,
            same_duration_ratio: 0.9,
            index: Default::default(),
        }
    }
}

/// Why an audio fingerprint could not be computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSkip {
    /// Neither the pure-Rust decoder nor ffmpeg could decode the file.
    Undecodable(String),
}

impl std::fmt::Display for AudioSkip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AudioSkip::Undecodable(e) => write!(f, "audio not decoded: {e}"),
        }
    }
}

/// Seconds per fingerprint item (about 0.124 s).
pub fn item_seconds() -> f64 {
    Configuration::default().item_duration_in_seconds() as f64
}

/// Feeds decoded PCM to a sink: interleaved 16-bit samples, sample rate, channels.
type Sink<'a> = &'a mut dyn FnMut(&[i16], u32, u32);

/// Decodes with symphonia, passing each packet's samples to `sink` (no whole-file buffer).
fn decode_symphonia(path: &Path, sink: Sink) -> Result<(), String> {
    let src = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension() {
        hint.with_extension(&ext.to_string_lossy());
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("no audio track")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("no audio codec parameters")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let track_id = track.id;
    let mut buf: Vec<i16> = Vec::new();
    let mut any = false;
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else {
            continue;
        };
        buf.resize(decoded.samples_interleaved(), 0);
        decoded.copy_to_slice_interleaved(&mut buf);
        if !buf.is_empty() {
            any = true;
            sink(
                &buf,
                decoded.spec().rate(),
                decoded.spec().channels().count() as u32,
            );
        }
    }
    if any {
        Ok(())
    } else {
        Err("no audio samples".into())
    }
}

/// Decodes with the optional local ffmpeg to mono 11025 Hz s16le on stdout, in chunks.
fn decode_ffmpeg(path: &Path, ffmpeg: &str, sink: Sink) -> Result<(), String> {
    let name = if ffmpeg.is_empty() { "ffmpeg" } else { ffmpeg };
    let mut child = Command::new(name)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "1", "-ar", "11025", "-f", "s16le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("ffmpeg not run: {e}"))?;
    let mut out = child.stdout.take().expect("piped stdout");
    let mut buf = vec![0u8; 16 * 1024];
    let mut pending: Option<u8> = None;
    let mut any = false;
    loop {
        let n = out.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        let mut bytes = Vec::with_capacity(n + 1);
        if let Some(b) = pending.take() {
            bytes.push(b);
        }
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() % 2 == 1 {
            pending = bytes.pop();
        }
        let samples: Vec<i16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        if !samples.is_empty() {
            any = true;
            sink(&samples, 11025, 1);
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("ffmpeg failed".into());
    }
    if any {
        Ok(())
    } else {
        Err("ffmpeg produced no audio".into())
    }
}

/// An audio fingerprint: the Chromaprint items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFingerprint {
    pub items: Vec<u32>,
    /// Which decoder produced the samples: `symphonia` or `ffmpeg`.
    pub decoder: &'static str,
}

/// Computes the Chromaprint fingerprint of the audio in `path`, streaming decoded packets.
pub fn fingerprint(path: &Path, cfg: &AudioCfg) -> Result<AudioFingerprint, AudioSkip> {
    let config = Configuration::default();
    let run = |decoder_pick: u8| -> Result<Vec<u32>, String> {
        let mut fp = Fingerprinter::new(&config);
        let mut started = false;
        let mut err: Option<String> = None;
        {
            let mut sink = |samples: &[i16], rate: u32, channels: u32| {
                if err.is_some() {
                    return;
                }
                if !started {
                    if let Err(e) = fp.start(rate, channels) {
                        err = Some(format!("{e:?}"));
                        return;
                    }
                    started = true;
                }
                fp.consume(samples);
            };
            if decoder_pick == 0 {
                decode_symphonia(path, &mut sink)?;
            } else {
                decode_ffmpeg(path, &cfg.ffmpeg, &mut sink)?;
            }
        }
        if let Some(e) = err {
            return Err(e);
        }
        fp.finish();
        Ok(fp.fingerprint().to_vec())
    };
    match run(0) {
        Ok(items) => Ok(AudioFingerprint {
            items,
            decoder: "symphonia",
        }),
        Err(e1) if cfg.ffmpeg_fallback => match run(1) {
            Ok(items) => Ok(AudioFingerprint {
                items,
                decoder: "ffmpeg",
            }),
            Err(e2) => Err(AudioSkip::Undecodable(format!("{e1}; {e2}"))),
        },
        Err(e1) => Err(AudioSkip::Undecodable(e1)),
    }
}

/// Hex encoding of fingerprint items (8 hex digits each).
pub fn to_hex(items: &[u32]) -> String {
    items.iter().map(|i| format!("{i:08x}")).collect()
}

/// Decodes the hex encoding of fingerprint items.
pub fn from_hex(s: &str) -> Option<Vec<u32>> {
    if !s.len().is_multiple_of(8) {
        return None;
    }
    (0..s.len())
        .step_by(8)
        .map(|i| u32::from_str_radix(&s[i..i + 8], 16).ok())
        .collect()
}
