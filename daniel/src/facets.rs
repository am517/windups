//! Search filters on qualities and labels (`daniel find --label L --has Q`). A work passes when it
//! carries every asked label (from any source) and one of its files has every asked quality.
use crate::find::Hit;
use rusqlite::{Connection, params_from_iter};

/// Qualities `--has` accepts, and their columns.
pub const QUALITIES: [(&str, &str); 5] = [
    ("moving_video", "has_moving_video"),
    ("still_image", "has_still_image"),
    ("audio", "has_audio"),
    ("subtitles", "has_subtitles"),
    ("text", "has_text"),
];

/// Asked labels and qualities; empty = no filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facets {
    /// Every one must be on the work.
    pub labels: Vec<String>,
    /// Column names from `QUALITIES`.
    pub has: Vec<&'static str>,
}

impl Facets {
    /// No filter asked.
    pub fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.has.is_empty()
    }

    /// Adds a `--has` value, checked against `QUALITIES`.
    pub fn add_has(&mut self, v: &str) -> Result<(), String> {
        let col = QUALITIES
            .iter()
            .find(|(n, _)| *n == v)
            .map(|(_, c)| *c)
            .ok_or_else(|| {
                let names: Vec<_> = QUALITIES.iter().map(|(n, _)| *n).collect();
                format!("unknown quality {v}: use {}", names.join(", "))
            })?;
        if !self.has.contains(&col) {
            self.has.push(col);
        }
        Ok(())
    }

    /// SQL condition on `m.id` (a media row) and its parameters.
    fn condition(&self) -> (String, Vec<String>) {
        let mut sql = String::from("1");
        let mut p = Vec::new();
        for l in &self.labels {
            sql += " AND EXISTS (SELECT 1 FROM media_labels l WHERE l.media_id = m.id AND l.label = ?)";
            p.push(l.trim().to_lowercase());
        }
        if !self.has.is_empty() {
            let cols: Vec<String> = self.has.iter().map(|c| format!("q.{c} = 1")).collect();
            sql += &format!(
                " AND EXISTS (SELECT 1 FROM media_qualities q JOIN files f ON f.id = q.file_id WHERE f.media_id = m.id AND {})",
                cols.join(" AND ")
            );
        }
        (sql, p)
    }

    /// Does media row `media_id` pass?
    pub fn matches(&self, c: &Connection, media_id: i64) -> Result<bool, String> {
        let (cond, mut p) = self.condition();
        p.push(media_id.to_string());
        c.query_row(
            &format!("SELECT count(*) > 0 FROM media m WHERE {cond} AND m.id = CAST(? AS INTEGER)"),
            params_from_iter(p),
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }

    /// Settled works that pass, newest first, at most `limit` (for a filter with no words).
    pub fn list(&self, c: &Connection, limit: usize) -> Result<Vec<Hit>, String> {
        let (cond, mut p) = self.condition();
        p.push(limit.to_string());
        let mut st = c
            .prepare(&format!(
                "SELECT m.id, coalesce(m.title, '') || coalesce(' (' || m.year || ')', '') FROM media m
                 WHERE m.status = 'chosen' AND {cond} ORDER BY m.id DESC LIMIT CAST(? AS INTEGER)"
            ))
            .map_err(|e| e.to_string())?;
        st.query_map(params_from_iter(p), |r| {
            Ok(Hit {
                catalog: "media",
                kind: "media",
                id: r.get(0)?,
                record_id: Some(r.get(0)?),
                locator: None,
                text: r.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{Label, Qualities, add_label, set_qualities};

    #[test]
    fn an_interview_show_is_found_under_either_sources_label_and_by_quality() {
        let d = tempfile::tempdir().unwrap();
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        c.execute_batch(
            "INSERT INTO media(id, kind, title, year) VALUES (1, 'show', 'Talk Hour', 2019), (2, 'movie', 'Mountain', 2017);
             INSERT INTO files(id, path, media_id) VALUES (1, '/m/talk.mp4', 1), (2, '/m/mountain.mkv', 2);",
        )
        .unwrap();
        // Rows added after the migration carry only labels a source stated.
        for (m, label, source) in [
            (1, "podcast", "itunes"),
            (1, "series", "thetvdb"),
            (2, "movie", "tmdb"),
        ] {
            let l = Label {
                label: label.into(),
                source: source.into(),
                source_id: Some("1".into()),
                url: None,
                fetched_at: None,
            };
            add_label(&c, m, &l).unwrap();
        }
        set_qualities(
            &c,
            1,
            &Qualities {
                has_audio: Some(true),
                has_moving_video: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        set_qualities(
            &c,
            2,
            &Qualities {
                has_audio: Some(true),
                has_moving_video: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        let ids = |f: &Facets| {
            f.list(&c, 10)
                .unwrap()
                .into_iter()
                .map(|h| h.id)
                .collect::<Vec<_>>()
        };
        for l in ["podcast", "series", "movie"] {
            let f = Facets {
                labels: vec![l.into()],
                ..Default::default()
            };
            let want: Vec<i64> = if l == "movie" { vec![2] } else { vec![1] };
            assert_eq!(ids(&f), want, "{l}");
        }
        let mut f = Facets::default();
        f.add_has("moving_video").unwrap();
        assert_eq!(ids(&f), [1]);
        f.add_has("audio").unwrap();
        assert!(f.matches(&c, 1).unwrap() && !f.matches(&c, 2).unwrap());
        assert!(f.add_has("smell").is_err());
    }
}
