//! What a file holds, as ffprobe measures it (facts only). Anything ffprobe does not say stays
//! unknown (`None`), never "no". If ffprobe is missing the qualities are skipped and the run says
//! so; it does not fail.
use std::path::Path;
use windups::handoff::Qualities;

/// Codecs that are one still picture, not video that moves.
const STILL_CODECS: [&str; 6] = ["mjpeg", "png", "bmp", "gif", "webp", "tiff"];

/// Reads the streams of `path`. `Err` is a short reason the qualities were skipped.
pub fn probe(path: &Path, ffprobe: &str) -> Result<Qualities, String> {
    let o = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("qualities skipped: {ffprobe} not found")
            } else {
                format!("qualities skipped: {e}")
            }
        })?;
    let v: serde_json::Value = serde_json::from_slice(&o.stdout)
        .map_err(|_| "qualities skipped: ffprobe could not read the file".to_string())?;
    Ok(from_json(&v))
}

/// Qualities from ffprobe's `-print_format json` output.
pub fn from_json(v: &serde_json::Value) -> Qualities {
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let (mut video, mut still, mut audio, mut subs) = (false, false, false, false);
    for s in &streams {
        let codec = s["codec_name"].as_str().unwrap_or("");
        match s["codec_type"].as_str() {
            Some("video") => {
                let cover = s["disposition"]["attached_pic"].as_i64() == Some(1)
                    || STILL_CODECS.contains(&codec)
                        && s["nb_frames"].as_str().is_none_or(|n| n == "1");
                if cover {
                    still = true;
                } else {
                    video = true;
                }
            }
            Some("audio") => audio = true,
            Some("subtitle") => subs = true,
            _ => {}
        }
    }
    let secs = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok());
    Qualities {
        has_moving_video: Some(video),
        has_still_image: Some(still),
        has_audio: Some(audio),
        has_subtitles: Some(subs),
        // ffprobe cannot say whether a file holds readable text
        has_text: None,
        duration_ms: secs.map(|s| (s * 1000.0).round() as i64),
        probed_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_become_facts_and_text_stays_unknown() {
        let v = serde_json::json!({
            "streams": [
                {"codec_type": "video", "codec_name": "h264"},
                {"codec_type": "video", "codec_name": "mjpeg", "disposition": {"attached_pic": 1}},
                {"codec_type": "audio", "codec_name": "aac"}
            ],
            "format": {"duration": "12.5"}
        });
        let q = from_json(&v);
        assert_eq!(
            (
                q.has_moving_video,
                q.has_still_image,
                q.has_audio,
                q.has_subtitles,
                q.has_text,
                q.duration_ms
            ),
            (
                Some(true),
                Some(true),
                Some(true),
                Some(false),
                None,
                Some(12500)
            )
        );
    }

    #[test]
    fn a_cover_only_audio_file_has_no_moving_video() {
        let v = serde_json::json!({"streams": [
            {"codec_type": "audio"},
            {"codec_type": "video", "codec_name": "png", "disposition": {"attached_pic": 1}}]});
        let q = from_json(&v);
        assert_eq!(
            (q.has_moving_video, q.has_still_image),
            (Some(false), Some(true))
        );
    }

    #[test]
    fn a_missing_ffprobe_is_skipped_with_a_message_not_an_error_run() {
        let e = probe(Path::new("/nope.mkv"), "/no/such/ffprobe").unwrap_err();
        assert!(e.contains("not found"), "{e}");
    }
}
