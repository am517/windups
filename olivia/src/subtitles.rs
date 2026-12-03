//! Verify that existing subtitles are present and usable. Olivia never overwrites them.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub path: PathBuf,
    pub cues: usize,
    pub usable: bool,
    pub reason: Option<String>,
}

/// Companion subtitle paths next to a media file (`.srt`, `.vtt`).
pub fn companions(media: &Path) -> Vec<PathBuf> {
    let Some(stem) = media.file_stem() else {
        return Vec::new();
    };
    let dir = media.parent().unwrap_or(Path::new("."));
    [".srt", ".vtt"]
        .into_iter()
        .map(|ext| {
            let mut n = stem.to_os_string();
            n.push(ext);
            dir.join(n)
        })
        .collect()
}

/// The first existing companion, or `explicit` when given.
pub fn locate(media: Option<&Path>, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    media.and_then(|m| companions(m).into_iter().find(|p| p.exists()))
}

pub fn verify(path: &Path) -> Report {
    match std::fs::read_to_string(path) {
        Err(_) => Report {
            path: path.to_path_buf(),
            cues: 0,
            usable: false,
            reason: Some("missing_or_unreadable".into()),
        },
        Ok(text) => match cue_count(&text) {
            0 => Report {
                path: path.to_path_buf(),
                cues: 0,
                usable: false,
                reason: Some("no_cues".into()),
            },
            n => Report {
                path: path.to_path_buf(),
                cues: n,
                usable: true,
                reason: None,
            },
        },
    }
}

/// A cue is a timestamp line plus some following text (SRT or VTT).
fn cue_count(text: &str) -> usize {
    let lines: Vec<&str> = text.lines().collect();
    let mut n = 0;
    let mut i = 0;
    while i < lines.len() {
        if is_time(lines[i]) {
            let has_text = lines
                .get(i + 1..)
                .unwrap_or(&[])
                .iter()
                .take_while(|l| !l.trim().is_empty() && !is_time(l))
                .any(|l| !l.trim().is_empty() && !l.trim().parse::<u32>().is_ok());
            if has_text {
                n += 1;
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    n
}

fn is_time(line: &str) -> bool {
    let t = line.trim();
    t.contains("-->") && (t.contains(':') || t.contains('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usable_subtitles_are_accepted_and_empty_ones_are_not() {
        let d = tempfile::tempdir().unwrap();
        let srt = d.path().join("talk.srt");
        std::fs::write(
            &srt,
            "1\n00:00:01,000 --> 00:00:02,000\nHello there.\n\n2\n00:00:03,000 --> 00:00:04,000\nGoodbye.\n",
        )
        .unwrap();
        let r = verify(&srt);
        assert!(r.usable && r.cues == 2, "{r:?}");
        let empty = d.path().join("empty.vtt");
        std::fs::write(&empty, "WEBVTT\n\n").unwrap();
        let r = verify(&empty);
        assert!(!r.usable && r.reason.as_deref() == Some("no_cues"), "{r:?}");
        let missing = d.path().join("no.srt");
        assert!(!verify(&missing).usable);
        let media = d.path().join("talk.mp4");
        assert_eq!(locate(Some(&media), None).as_deref(), Some(srt.as_path()));
    }
}
