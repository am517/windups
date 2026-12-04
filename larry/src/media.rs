//! Which kind of media a file is (image, video, audio, text), from its extension.
//! The kind decides which hash kinds Larry computes for it; it is a hint, not a decision about
//! what the file is.

use std::path::Path;

/// Media kinds Larry hashes differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Image,
    Video,
    Audio,
    Text,
    Other,
}

impl Media {
    pub fn as_str(self) -> &'static str {
        match self {
            Media::Image => "image",
            Media::Video => "video",
            Media::Audio => "audio",
            Media::Text => "text",
            Media::Other => "other",
        }
    }
}

const IMAGE: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "webp", "tif", "tiff", "heic", "heif", "jxl",
];
const VIDEO: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "mpg", "mpeg", "wmv", "ts", "flv",
];
const AUDIO: &[&str] = &[
    "mp3", "flac", "wav", "m4a", "aac", "ogg", "oga", "opus", "wma", "aiff", "aif",
];
const TEXT: &[&str] = &[
    "txt", "md", "markdown", "rst", "srt", "vtt", "ass", "html", "htm", "json", "csv", "xml",
];

/// The media kind of `path` by extension (case-insensitive).
pub fn media_of(path: &Path) -> Media {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let e = ext.as_str();
    if IMAGE.contains(&e) {
        Media::Image
    } else if VIDEO.contains(&e) {
        Media::Video
    } else if AUDIO.contains(&e) {
        Media::Audio
    } else if TEXT.contains(&e) {
        Media::Text
    } else {
        Media::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_map_to_media_kinds() {
        assert_eq!(media_of(Path::new("a.JPG")), Media::Image);
        assert_eq!(media_of(Path::new("a.mkv")), Media::Video);
        assert_eq!(media_of(Path::new("a.flac")), Media::Audio);
        assert_eq!(media_of(Path::new("a.md")), Media::Text);
        assert_eq!(media_of(Path::new("a")), Media::Other);
    }
}
