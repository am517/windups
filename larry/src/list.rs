//! `larry list [-j]`: stored files with the hash kinds each has, and the open proposals (relation,
//! pair, score, offset). Read-only: larry.db is opened read-only and never created or migrated.
use rusqlite::{Connection, OpenFlags};
use std::fmt::Write as _;
use std::path::Path;

/// One stored file and the distinct hash kinds recorded for it.
#[derive(Debug, PartialEq)]
pub struct FileHashes {
    /// Path of the file.
    pub path: String,
    /// Hash kinds, e.g. `exact`, `perceptual`, sorted.
    pub kinds: Vec<String>,
}

/// One open proposal between two stored files.
#[derive(Debug, PartialEq)]
pub struct Proposal {
    /// Relation: `possible_same`, `near_dup` or `clip_of`.
    pub relation: String,
    /// First file of the pair.
    pub a: String,
    /// Second file of the pair.
    pub b: String,
    /// 1 = identical evidence, 0 = unrelated.
    pub score: f64,
    /// Where b starts inside a, for `clip_of`.
    pub offset_ms: Option<i64>,
}

/// Opens an existing larry.db read-only; None when it isn't there.
pub fn open_read_only(path: &Path) -> Result<Option<Connection>, String> {
    if !path.exists() {
        return Ok(None);
    }
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Stored files with their hash kinds, by path.
pub fn files(c: &Connection) -> Result<Vec<FileHashes>, String> {
    let mut st = c
        .prepare(
            "SELECT f.path, h.kind FROM files f
             LEFT JOIN hashes h ON h.file_id = f.id
             ORDER BY f.path, h.kind",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out: Vec<FileHashes> = Vec::new();
    for row in rows {
        let (path, kind) = row.map_err(|e| e.to_string())?;
        if out.last().is_none_or(|f| f.path != path) {
            out.push(FileHashes {
                path,
                kinds: Vec::new(),
            });
        }
        if let Some(k) = kind {
            let f = out.last_mut().expect("pushed above");
            if !f.kinds.contains(&k) {
                f.kinds.push(k);
            }
        }
    }
    Ok(out)
}

/// Open proposals. The schema has no closed state, so every stored proposal is open.
pub fn proposals(c: &Connection) -> Result<Vec<Proposal>, String> {
    let mut st = c
        .prepare(
            "SELECT p.relation, a.path, b.path, p.score, p.offset_ms
             FROM proposals p
             JOIN files a ON a.id = p.a_file
             JOIN files b ON b.id = p.b_file
             ORDER BY p.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok(Proposal {
                relation: r.get(0)?,
                a: r.get(1)?,
                b: r.get(2)?,
                score: r.get(3)?,
                offset_ms: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Plain text, same shape as the other windups' lists.
pub fn human(files: &[FileHashes], props: &[Proposal]) -> String {
    let mut out = format!("files: {}\n", files.len());
    for f in files {
        let kinds = if f.kinds.is_empty() {
            "-".to_string()
        } else {
            f.kinds.join(", ")
        };
        let _ = writeln!(out, "  path: {}", f.path);
        let _ = writeln!(out, "    hashes: {kinds}");
    }
    let _ = writeln!(out, "open proposals: {}", props.len());
    for p in props {
        let offset = p
            .offset_ms
            .map_or_else(|| "-".to_string(), |o| format!("{o} ms"));
        let _ = writeln!(out, "  kind: {}", p.relation);
        let _ = writeln!(out, "    pair: {}, {}", p.a, p.b);
        let _ = writeln!(out, "    score: {:.2}", p.score);
        let _ = writeln!(out, "    offset: {offset}");
    }
    out
}

/// JSON: `{"v":1,"ok":true,"files":[...],"open_proposals":[...]}`.
pub fn json(files: &[FileHashes], props: &[Proposal]) -> String {
    let files: Vec<_> = files
        .iter()
        .map(|f| serde_json::json!({"path": f.path, "hashes": f.kinds}))
        .collect();
    let props: Vec<_> = props
        .iter()
        .map(|p| {
            serde_json::json!({
                "kind": p.relation,
                "pair": [p.a, p.b],
                "score": p.score,
                "offset_ms": p.offset_ms,
            })
        })
        .collect();
    serde_json::json!({"v": 1, "ok": true, "files": files, "open_proposals": props}).to_string()
        + "\n"
}

/// `larry list [-j]`. `json` comes from the shared flags.
pub fn run(args: &[String], json_out: bool) -> Result<String, String> {
    if let Some(s) = args
        .iter()
        .find(|a| !matches!(a.as_str(), "-j" | "--json" | "--dry-run" | "-n"))
    {
        return Err(format!(
            "unexpected argument: {s}\nusage: larry list [-j]\nexample: larry list -j\n-h for help"
        ));
    }
    let cfg = crate::Config::load(Some(&windups::paths::windup_config("larry")))?;
    let path = cfg.store.path();
    let Some(c) = open_read_only(&path)? else {
        return Ok(if json_out {
            serde_json::json!({"v": 1, "ok": true, "files": [], "open_proposals": [], "note": format!("no larry.db yet ({})", path.display())}).to_string() + "\n"
        } else {
            format!(
                "no larry.db yet ({})\nfiles: 0\nopen proposals: 0\n",
                path.display()
            )
        });
    };
    let f = files(&c)?;
    let p = proposals(&c)?;
    Ok(if json_out {
        json(&f, &p)
    } else {
        human(&f, &p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(d: &tempfile::TempDir) -> std::path::PathBuf {
        let p = d.path().join("larry.db");
        let mut s = crate::store::Store::open(&p, 5).unwrap();
        s.conn()
            .execute_batch(
                "INSERT INTO files(id, path, kind, first_seen) VALUES (1, '/m/a.jpg', 'image', 1), (2, '/m/b.jpg', 'image', 1), (3, '/m/c.bin', 'other', 1);
                 INSERT INTO hashes(file_id, kind, algo, value, computed_at) VALUES
                   (1, 'exact', 'blake3', 'x', 1), (1, 'perceptual', 'dhash', 'y', 1), (2, 'perceptual', 'dhash', 'z', 1);
                 INSERT INTO proposals(a_file, b_file, relation, score, offset_ms, created_at) VALUES (1, 2, 'near_dup', 0.92, NULL, 1);",
            )
            .unwrap();
        p
    }

    #[test]
    fn lists_files_with_hash_kinds_and_open_proposals() {
        let d = tempfile::tempdir().unwrap();
        let p = fixture(&d);
        let c = open_read_only(&p).unwrap().unwrap();
        let f = files(&c).unwrap();
        let pr = proposals(&c).unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].kinds, vec!["exact", "perceptual"]);
        assert!(f[2].kinds.is_empty());
        let text = human(&f, &pr);
        assert!(
            text.contains("  path: /m/a.jpg\n    hashes: exact, perceptual\n"),
            "{text}"
        );
        assert!(text.contains("  path: /m/c.bin\n    hashes: -\n"), "{text}");
        assert!(
            text.contains("open proposals: 1\n  kind: near_dup\n    pair: /m/a.jpg, /m/b.jpg\n    score: 0.92\n    offset: -\n"),
            "{text}"
        );
        let j: serde_json::Value = serde_json::from_str(&json(&f, &pr)).unwrap();
        assert_eq!(j["open_proposals"][0]["kind"], "near_dup");
        assert!(j["open_proposals"][0]["offset_ms"].is_null());
    }

    #[test]
    fn listing_is_read_only() {
        let d = tempfile::tempdir().unwrap();
        let p = fixture(&d);
        let before = std::fs::read(&p).unwrap();
        let c = open_read_only(&p).unwrap().unwrap();
        assert!(c.execute("DELETE FROM files", []).is_err());
        drop(c);
        assert_eq!(std::fs::read(&p).unwrap(), before);
        assert!(
            open_read_only(&d.path().join("absent/larry.db"))
                .unwrap()
                .is_none()
        );
        assert!(!d.path().join("absent").exists());
    }
}
