//! `kate list [--config PATH] [-j]`: the archived `.jxl` files in Kate's archive folder, each with
//! its source and size. Read-only: the folder is only read, never created.
//!
//! Kate does not record which source produced an archived copy, so `source` is `not recorded`.
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One archived JPEG XL file.
#[derive(Debug, PartialEq)]
pub struct Archived {
    /// File name inside the archive folder.
    pub file: String,
    /// Size in bytes.
    pub size: u64,
}

/// `.jxl` files directly in `dir`, by name. A missing folder lists nothing.
pub fn archived(dir: &Path) -> Result<Vec<Archived>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let p = e.path();
        let is_jxl = p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("jxl"));
        if !is_jxl || !p.is_file() {
            continue;
        }
        let size = e
            .metadata()
            .map_err(|e| format!("{}: {e}", p.display()))?
            .len();
        out.push(Archived {
            file: e.file_name().to_string_lossy().into_owned(),
            size,
        });
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(out)
}

/// Plain text, same shape as the other windups' lists.
pub fn human(dir: &Path, items: &[Archived]) -> String {
    let mut out = format!("archive: {}\narchived: {}\n", dir.display(), items.len());
    for a in items {
        let _ = writeln!(out, "  file: {}", a.file);
        let _ = writeln!(out, "    source: not recorded");
        let _ = writeln!(out, "    size: {} bytes", a.size);
    }
    out
}

/// JSON: `{"v":1,"ok":true,"archive":DIR,"archived":[{"file","source":null,"size"}]}`.
pub fn json(dir: &Path, items: &[Archived]) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|a| {
            format!(
                "{{\"file\":\"{}\",\"source\":null,\"size\":{}}}",
                escape(&a.file),
                a.size
            )
        })
        .collect();
    format!(
        "{{\"v\":1,\"ok\":true,\"archive\":\"{}\",\"archived\":[{}]}}\n",
        escape(&dir.display().to_string()),
        items.join(",")
    )
}

/// Minimal JSON string escaping.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Parse `[--config PATH] [-j]` and list.
pub fn run(args: &[String], json_flag: bool) -> Result<String, String> {
    let mut config = None;
    let mut json_out = json_flag;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let v = args.get(i + 1).ok_or("--config needs a path")?;
                config = Some(PathBuf::from(v));
                i += 1;
            }
            "-j" | "--json" => json_out = true,
            // Listing only reads, so a dry run is the same run.
            "--dry-run" | "-n" => {}
            s => {
                return Err(format!(
                    "unexpected argument: {s}\nusage: kate list [--config PATH] [-j]\nexample: kate list\n-h for help"
                ));
            }
        }
        i += 1;
    }
    let cfg = crate::config::Config::load(config.as_deref())?;
    let dir = cfg.archive_dir();
    let items = archived(&dir)?;
    Ok(if json_out {
        json(&dir, &items)
    } else {
        human(&dir, &items)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_jxl_files_with_size_and_ignores_others() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("archive");
        std::fs::create_dir(&a).unwrap();
        std::fs::write(a.join("poster.jxl"), vec![0u8; 1234]).unwrap();
        std::fs::write(a.join("notes.txt"), b"x").unwrap();
        let items = archived(&a).unwrap();
        assert_eq!(
            items,
            vec![Archived {
                file: "poster.jxl".into(),
                size: 1234
            }]
        );
        let text = human(&a, &items);
        assert!(
            text.contains(
                "archived: 1\n  file: poster.jxl\n    source: not recorded\n    size: 1234 bytes\n"
            ),
            "{text}"
        );
        let j = json(&a, &items);
        assert!(
            j.contains("\"file\":\"poster.jxl\",\"source\":null,\"size\":1234"),
            "{j}"
        );
    }

    #[test]
    fn a_missing_archive_folder_is_not_created() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("archive");
        assert!(archived(&missing).unwrap().is_empty());
        assert!(!missing.exists());
    }
}
