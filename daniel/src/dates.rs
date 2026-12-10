//! Dates as separate facts: the release (or upload) date and the original production date, each
//! stored with the source that stated it, only when a source states it. Sally's `{year}` uses
//! [`sort_year`]: the original year when known, else the release year.
use rusqlite::{Transaction, params};
use windups::handoff::Fields;

/// Handoff keys naming the original production date; the first present wins.
pub const ORIGINAL_KEYS: &[&str] = &["original_date", "production_date", "recorded_date"];
/// Handoff keys naming the release or upload date; the first present wins.
pub const RELEASE_KEYS: &[&str] = &["release_date", "upload_date", "date"];

fn first<'a>(m: &'a Fields, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|k| m.get(*k))
        .map(|v| v.trim())
        .find(|v| !v.is_empty())
}

/// Stores whichever dates the handoff states, with `source`. Missing dates are left alone.
pub fn store(tx: &Transaction, media_id: i64, m: &Fields, source: &str) -> rusqlite::Result<()> {
    if let Some(d) = first(m, ORIGINAL_KEYS) {
        tx.execute(
            "UPDATE media SET original_date = ?1, original_date_source = ?2 WHERE id = ?3",
            params![d, source, media_id],
        )?;
    }
    if let Some(d) = first(m, RELEASE_KEYS) {
        tx.execute(
            "UPDATE media SET date = COALESCE(NULLIF(date, ''), ?1), date_source = ?2 WHERE id = ?3",
            params![d, source, media_id],
        )?;
    }
    Ok(())
}

/// The year at the start of a date (`1999-05-01`, `1999`), if it has one.
pub fn year_of(date: &str) -> Option<i64> {
    let y = date.trim().get(..4)?;
    if y.bytes().all(|b| b.is_ascii_digit()) {
        y.parse().ok()
    } else {
        None
    }
}

/// The year to sort by: the original production year if known, else the release year (the
/// stored year, then the release date's year).
pub fn sort_year(original: &str, year: Option<i64>, release: &str) -> Option<i64> {
    year_of(original).or(year).or_else(|| year_of(release))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_original_year_wins_over_the_release_year() {
        assert_eq!(
            sort_year("1968-10-01", Some(2004), "2004-03-02"),
            Some(1968)
        );
        assert_eq!(sort_year("", Some(2004), "2001"), Some(2004));
        assert_eq!(sort_year("", None, "2001-07"), Some(2001));
        assert_eq!(sort_year("unknown", None, ""), None);
    }

    #[test]
    fn dates_are_stored_as_separate_facts_with_their_source() {
        let d = tempfile::tempdir().unwrap();
        let mut c = windups::db::open(&d.path().join("m.db")).unwrap();
        c.execute("INSERT INTO media(kind, title) VALUES ('movie', 'A')", [])
            .unwrap();
        let id = c.last_insert_rowid();
        let mut m = Fields::new();
        m.insert("upload_date".into(), "2012-01-02".into());
        m.insert("production_date".into(), "1971".into());
        let tx = c.transaction().unwrap();
        store(&tx, id, &m, "jack").unwrap();
        tx.commit().unwrap();
        let row: (String, String, String, String) = c
            .query_row(
                "SELECT date, date_source, original_date, original_date_source FROM media WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "2012-01-02".into(),
                "jack".into(),
                "1971".into(),
                "jack".into()
            )
        );
    }
}
