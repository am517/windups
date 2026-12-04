
use super::*;

fn mk(kv: &[(&str, &str)]) -> Meta {
    kv.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
#[test]
fn rating_formats() {
    assert_eq!(rating("6.3/10"), Some((6.3, 10.0)));
    assert_eq!(rating("36%"), Some((36.0, 100.0)));
    assert_eq!(rating("41/100"), Some((41.0, 100.0)));
    assert_eq!(rating("8.4"), Some((8.4, 10.0)));
    assert_eq!(rating("N/A"), None);
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn online_video_channel_entity_show_parent_names_and_unresolved() {
    let d = tempfile::tempdir().unwrap();
    let mut c = windups::db::open(&d.path().join("m.db")).unwrap();
    let m: Meta = [
        ("kind", "online_video"),
        ("title", "Ep"),
        ("channel", "The Why Files"),
        ("channel_id", "UC1"),
        ("site", "youtube"),
        ("youtube_video_id", "abcdefghijk"),
        ("show", "The Why Files"),
        ("tmdb_series_id", "7"),
        ("resolution", "unresolved"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let f = vec![("tmdb".to_string(), m.clone())];
    record(&mut c, &d.path().join("a.mp4"), &m, &f).unwrap();
    record(
        &mut c,
        &d.path().join("b.mp4"),
        &[("youtube_video_id", "zzzzzzzzzzz")]
            .iter()
            .fold(m.clone(), |mut a, (k, v)| {
                a.insert(k.to_string(), v.to_string());
                a
            }),
        &f,
    )
    .unwrap();
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM entities WHERE kind='organization'"
        ),
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM media_entities WHERE role='channel'"
        ),
        2
    );
    // the show is its own parent row, holding the show ids; both videos hang off it
    assert_eq!(count(&c, "SELECT count(*) FROM media WHERE kind='show'"), 1);
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM media WHERE parent_id = (SELECT id FROM media WHERE kind='show' AND status='chosen' AND source='crossover')"
        ),
        2
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM external_ids WHERE source='tmdb' AND media_id = (SELECT id FROM media WHERE kind='show' AND source='crossover')"
        ),
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM unresolved WHERE reason='needs_llm_windup' AND status='open'"
        ),
        2
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM texts WHERE field='resolution'"),
        0
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM media WHERE status='candidate'"),
        2
    );
    // names: channel and show keep every source name; display names auto-filled, user-editable
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM source_names WHERE media_id IS NOT NULL"
        ),
        2
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM entities WHERE display_name = 'The Why Files' AND display_name_set_by = 'auto:youtube'"
        ),
        1
    );
    let sid = count(
        &c,
        "SELECT id FROM media WHERE kind='show' AND source='crossover'",
    );
    windups::names::set_display_name(&c, "media", sid, "Why Files").unwrap();
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM source_names WHERE name = 'The Why Files'"
        ),
        3
    );
    let mut m2 = m.clone();
    m2.remove("resolution");
    let vid = record(&mut c, &d.path().join("a.mp4"), &m2, &f).unwrap();
    assert_eq!(
        count(
            &c,
            &format!(
                "SELECT count(*) FROM unresolved WHERE media_id = {vid} AND status='resolved'"
            )
        ),
        1
    );
}

#[test]
fn records_the_conflicts_handed_over() {
    let d = tempfile::tempdir().unwrap();
    let mut c = windups::db::open(&d.path().join("m.db")).unwrap();
    let merged = mk(&[
        ("kind", "movie"),
        ("title", "The Matrix"),
        ("year", "1999"),
        ("tmdb_id", "603"),
    ]);
    let found = vec![
        (
            "tmdb".to_string(),
            mk(&[("title", "The Matrix"), ("year", "1999")]),
        ),
        (
            "embedded".to_string(),
            mk(&[("title", "The.Matrix"), ("year", "1998")]),
        ),
    ];
    let year = vec![(
        "year".to_string(),
        vec![
            ("tmdb".into(), "1999".into()),
            ("embedded".into(), "1998".into()),
        ],
    )];
    record_with(&mut c, Path::new("/m/a.mp4"), &merged, &found, &year).unwrap();
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM conflicts WHERE field='year' AND status='open'"
        ),
        1
    );
    assert_eq!(count(&c, "SELECT count(*) FROM conflicts"), 1);
    assert_eq!(
        count(&c, "SELECT year FROM media WHERE status='chosen'"),
        1999
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM media WHERE source='embedded'"),
        1
    );
}

#[test]
fn records_chosen_candidates_texts_art_genres_ids_and_rerun_updates() {
    let d = tempfile::tempdir().unwrap();
    let mut c = windups::db::open(&d.path().join("media.db")).unwrap();
    let merged = mk(&[
        ("kind", "movie"),
        ("title", "The Matrix"),
        ("year", "1999"),
        ("description", "Neo"),
        ("poster_url", "http://p"),
        ("genre", "action,sci-fi"),
        ("imdb_id", "tt0133093"),
        ("tmdb_id", "603"),
        ("wikidata_id", "Q83495"),
        ("franchise", "The Matrix"),
        ("rating_imdb", "8.7/10"),
        ("rating_imdb_votes", "2100000"),
        ("rating_rotten_tomatoes", "83%"),
        ("rating_tmdb", "8.2"),
    ]);
    let found = vec![
        (
            "tmdb".to_string(),
            mk(&[("title", "The Matrix"), ("poster_url", "http://p")]),
        ),
        (
            "omdb".to_string(),
            mk(&[("title", "Matrix"), ("year", "1999")]),
        ),
    ];
    let id = record(&mut c, Path::new("/m/a.mp4"), &merged, &found).unwrap();
    assert_eq!(
        count(&c, "SELECT count(*) FROM media WHERE status='candidate'"),
        2
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM media WHERE raw_json IS NULL"),
        0
    );
    assert_eq!(
        count(&c, "SELECT year FROM media WHERE status='chosen'"),
        1999
    );
    assert_eq!(count(&c, "SELECT count(*) FROM texts WHERE chosen=1"), 2);
    assert_eq!(count(&c, "SELECT count(*) FROM art"), 2);
    assert_eq!(count(&c, "SELECT count(*) FROM media_genres"), 2);
    assert_eq!(count(&c, "SELECT count(*) FROM external_ids"), 3);
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM media_groups JOIN groups ON groups.id = group_id WHERE kind = 'franchise'"
        ),
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM texts_fts WHERE texts_fts MATCH 'neo'"
        ),
        1
    );
    // re-run: same entry, no duplicates
    assert_eq!(
        record(&mut c, Path::new("/m/a.mp4"), &merged, &found).unwrap(),
        id
    );
    assert_eq!(count(&c, "SELECT count(*) FROM media"), 3);
    assert_eq!(count(&c, "SELECT count(*) FROM art"), 2);
    assert_eq!(count(&c, "SELECT count(*) FROM files"), 1);
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM ratings WHERE source = 'rotten_tomatoes' AND value = 83 AND scale = 100"
        ),
        1
    );
    assert_eq!(
        count(
            &c,
            "SELECT votes FROM ratings WHERE source = 'imdb' AND value = 8.7 AND scale = 10"
        ),
        2100000
    );
    assert_eq!(count(&c, "SELECT count(*) FROM ratings"), 3);
    assert_eq!(count(&c, "SELECT count(*) FROM media_groups"), 1);
}

#[test]
fn save_errors_when_database_unavailable() {
    let d = tempfile::tempdir().unwrap();
    let m = d.path().join("a.mp4");
    let meta = mk(&[("title", "T")]);
    let found = vec![("tmdb".to_string(), meta.clone())];
    let cfg = StoreCfg {
        enabled: true,
        database: d.path().join("db/media.db").to_string_lossy().into(),
        fallback_suffix: ".jack.json".into(),
        busy_timeout_secs: 1,
        ..Default::default()
    };
    assert!(
        save(
            &m,
            &meta,
            &found,
            &[],
            &cfg,
            &larry::fingerprint::NoFingerprint,
            &Default::default()
        )
        .unwrap()
        .starts_with("database: media #1")
    );
    assert!(!d.path().join("a.mp4.jack.json").exists());
    // unopenable database (its folder is a file): Jack writes the sidecar, save itself errors
    std::fs::write(d.path().join("blocker"), "").unwrap();
    let bad = StoreCfg {
        database: d.path().join("blocker/media.db").to_string_lossy().into(),
        ..cfg
    };
    let e = save(
        &m,
        &meta,
        &found,
        &[],
        &bad,
        &larry::fingerprint::NoFingerprint,
        &Default::default(),
    )
    .unwrap_err();
    assert!(e.contains("no database"), "{e}");
    assert!(!d.path().join("a.mp4.jack.json").exists());
}

#[test]
fn moved_file_is_refound_by_hash_and_versions_share_a_work() {
    let d = tempfile::tempdir().unwrap();
    let mut c = windups::db::open(&d.path().join("m.db")).unwrap();
    let movie = |extra: &[(&str, &str)]| {
        let mut m = mk(&[
            ("kind", "movie"),
            ("title", "Heat"),
            ("year", "1995"),
            ("lifecycle", "unverified"),
        ]);
        m.extend(mk(extra));
        m
    };
    let old = d.path().join("old.mkv");
    let a = record(&mut c, &old, &movie(&[("file_hash", "b3:aa")]), &[]).unwrap();
    // renamed: the old path is gone, same content -> same entry, path moves
    let new = d.path().join("new.mkv");
    std::fs::write(&new, b"x").unwrap();
    let b = record(&mut c, &new, &movie(&[("file_hash", "b3:aa")]), &[]).unwrap();
    assert_eq!(a, b);
    assert_eq!(count(&c, "SELECT count(*) FROM files"), 1);
    // a different encode of the same work: its own entry, same work key
    let other = record(
        &mut c,
        &d.path().join("heat-720p.mkv"),
        &movie(&[("file_hash", "b3:bb")]),
        &[],
    )
    .unwrap();
    assert_ne!(other, a);
    assert_eq!(
        count(
            &c,
            "SELECT count(DISTINCT work_id) FROM media WHERE work_id IS NOT NULL"
        ),
        1
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM media WHERE work_id IS NOT NULL"),
        2
    );
}

#[test]
fn an_episode_is_stored_when_its_show_is_not_in_the_catalog_yet() {
    let d = tempfile::tempdir().unwrap();
    let mut c = windups::db::open(&d.path().join("m.db")).unwrap();
    let ep = mk(&[
        ("kind", "episode"),
        ("title", "Pilot"),
        ("show", "The Office"),
        ("year", "2005"),
        ("season", "1"),
        ("episode", "1"),
        ("tmdb_series_id", "2316"),
        ("tmdb_episode_id", "62085"),
        ("lifecycle", "complete"),
    ]);
    let id = record(&mut c, Path::new("/m/pilot.mkv"), &ep, &[]).unwrap();
    let show: String = c
        .query_row(
            "SELECT title FROM media WHERE kind = 'show' AND status = 'chosen'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(show, "The Office");
    let (parent_kind, parent_title, season): (String, String, i64) = c
            .query_row(
                "SELECT p.kind, p.title, p.season FROM media e JOIN media p ON p.id = e.parent_id WHERE e.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
    assert_eq!(parent_kind, "season");
    assert_eq!(season, 1);
    assert!(parent_title.contains("The Office"), "{parent_title}");
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM external_ids WHERE source = 'tmdb' AND scope = 'tv' AND value = '2316'"
        ),
        1
    );
    // series id belongs to the show, not the episode
    assert_eq!(
        count(
            &c,
            &format!("SELECT count(*) FROM external_ids WHERE media_id = {id} AND scope = 'tv'")
        ),
        0
    );
}

#[test]
fn a_foreign_key_failure_names_the_insert_step() {
    let d = tempfile::tempdir().unwrap();
    let c = windups::db::open(&d.path().join("m.db")).unwrap();
    let e = at(
        "files",
        c.execute(
            "INSERT INTO files(path, media_id) VALUES ('/missing.mkv', 999)",
            [],
        ),
    )
    .unwrap_err();
    let s = e.to_string();
    assert!(s.contains("files"), "{s}");
    assert!(s.to_ascii_lowercase().contains("foreign key"), "{s}");
}
