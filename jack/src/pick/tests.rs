use super::*;
fn m(pairs: &[(&str, &str)]) -> Meta {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn found() -> Vec<(String, Meta)> {
    vec![
        (
            "thetvdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("thetvdb_id", "27498"),
            ]),
        ),
        (
            "tmdb".into(),
            m(&[
                ("title", "Brokeback Mountain"),
                ("year", "2005"),
                ("tmdb_id", "142"),
            ]),
        ),
        (
            "tmdb:search".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("tmdb_id", "462145"),
            ]),
        ),
        (
            "tmdb:search".into(),
            m(&[
                ("title", "Brokeback Mountain"),
                ("year", "2005"),
                ("tmdb_id", "142"),
            ]),
        ),
        ("wikidata".into(), m(&[])),
        ("itunes".into(), m(&[("title", "")])),
        ("embedded".into(), m(&[("title", "Brokeback Mountain")])),
    ]
}

#[test]
fn one_combined_list_is_sorted_by_score_and_empty_rows_are_not_found() {
    let l = list("Mountain", &found());
    let text = l.lines().join("\n");
    assert!(text.starts_with("1. Mountain (2017) - score "), "{text}");
    assert!(text.contains("2. Mountain (2017) - score "), "{text}");
    assert!(
        text.contains("3. Brokeback Mountain (2005) - score "),
        "{text}"
    );
    assert!(text.contains("ids: thetvdb 27498"), "{text}");
    assert!(text.contains("ids: tmdb 462145"), "{text}");
    assert!(text.contains("no data: wikidata, itunes"), "{text}");
    assert!(
        l.rows[0].score > l.rows[2].score,
        "{:?}",
        l.rows.iter().map(|r| r.score).collect::<Vec<_>>()
    );
    assert!((l.rows[0].score - l.rows[1].score).abs() < 1e-9);
}

#[test]
fn picks_name_merged_entries_with_spaces_or_commas() {
    let l = list("Mountain", &found());
    // entry 1 is thetvdb Mountain (index 0); entry 2 is tmdb search Mountain (index 2)
    assert_eq!(l.parse("1 2"), Ok(vec![0, 2]));
    assert_eq!(l.parse(""), Ok(vec![]));
    assert_eq!(l.parse("0"), Ok(vec![]));
    assert_eq!(l.parse("2,1"), l.parse("2 1"));
    assert!(l.parse("9").unwrap_err().contains("not in the list"));
    assert!(l.parse("x").unwrap_err().contains("not a number"));
}

#[test]
fn ids_link_candidates_across_rounds_but_never_against_a_contradiction() {
    let f = vec![
        (
            "omdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("imdb_id", "tt6203570"),
            ]),
        ),
        (
            "tmdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2018"),
                ("imdb_id", "tt6203570"),
                ("tmdb_id", "462145"),
            ]),
        ),
        (
            "thetvdb:search".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("tmdb_id", "462145"),
                ("thetvdb_id", "27498"),
            ]),
        ),
        (
            "wikidata".into(),
            m(&[
                ("title", "Mountain"),
                ("thetvdb_id", "27498"),
                ("wikidata_id", "Q48672740"),
            ]),
        ),
        // same tmdb id as Mountain, but a different imdb id: must stay separate
        (
            "tmdb:search".into(),
            m(&[
                ("title", "Other Mountain"),
                ("imdb_id", "tt0000001"),
                ("tmdb_id", "462145"),
            ]),
        ),
    ];
    let l = list("Mountain", &f);
    let merged = l.rows.iter().find(|r| r.members.contains(&0)).unwrap();
    let mut members = merged.members.clone();
    members.sort();
    assert_eq!(
        members,
        vec![0, 1, 2, 3],
        "linked through imdb, then tmdb, then thetvdb"
    );
    assert!(
        l.rows.iter().any(|r| r.members == vec![4]),
        "contradicting imdb stays its own entry: {:?}",
        l.rows
    );
    let text = l.lines().join("\n");
    assert!(text.contains("1. Mountain (2017) - score "), "{text}");
    assert_eq!(l.rows[0].n, 1, "the merged film is first");
    assert!(
        l.rows[0].score > l.rows[1].score,
        "merged film outranks the contradicted entry"
    );
    assert!(
        text.contains("note: also dated 2018; earliest year kept"),
        "{text}"
    );
    assert!(
        text.contains("ids: imdb tt6203570, tmdb 462145, thetvdb 27498, wikidata Q48672740"),
        "{text}"
    );
}

#[test]
fn exactly_one_entry_above_the_threshold_is_noted_but_still_asks() {
    let f = vec![
        ("tmdb".into(), m(&[("title", "Mountain"), ("year", "2017")])),
        (
            "omdb".into(),
            m(&[("title", "Brokeback Mountain"), ("year", "2005")]),
        ),
    ];
    let l = list("Mountain", &f);
    assert!(l.rows[0].text.contains("Mountain (2017)"));
    assert!(l.rows[0].score > l.rows[1].score);
    let note = l.confidence_note(l.rows[1].score);
    assert!(note.unwrap().contains("more confident about 1."));
    let tie = vec![
        ("tmdb".into(), m(&[("title", "Mountain"), ("tmdb_id", "1")])),
        (
            "omdb".into(),
            m(&[("title", "Mountain"), ("imdb_id", "tt2")]),
        ),
    ];
    assert!(list("Mountain", &tie).confidence_note(0.90).is_none());
}

#[test]
fn unpickable_sources_are_left_out_only_when_configured_and_chosen_rows_are_marked() {
    let mut f = found();
    f.push((
        "tvmaze:search".into(),
        m(&[("title", "Mountain"), ("year", "2017"), ("tvmaze_id", "3")]),
    ));
    let skip = vec!["tvmaze".to_string(), "itunes".to_string()];
    let l = list_without("Mountain", &f, &skip);
    let text = l.lines().join("\n");
    assert!(!text.contains("tvmaze"), "{text}");
    let chosen = m(&[
        ("title", "Mountain"),
        ("year", "2017"),
        ("tmdb_id", "462145"),
    ]);
    let marked = l.marked(&f, &chosen);
    let text = marked.join("\n");
    assert!(
        marked
            .iter()
            .any(|x| x.contains("Mountain (2017)") && x.contains("*")),
        "{text}"
    );
    assert!(text.contains("ids: tmdb 462145"), "{text}");
}

#[test]
fn a_candidate_lists_ids_director_and_a_one_line_description() {
    let f = vec![(
        "thetvdb".into(),
        m(&[
            ("title", "Mountain"),
            ("year", "2017"),
            ("imdb_id", "tt6203570"),
            ("tmdb_id", "462145"),
            ("thetvdb_id", "27498"),
            ("director", "Jennifer  Peedom"),
            ("description", "A  journey\nthrough mountains."),
        ]),
    )];
    let text = list("Mountain", &f).lines().join("\n");
    assert!(text.contains("1. Mountain (2017) - score "), "{text}");
    assert!(
        text.contains("   ids: imdb tt6203570, tmdb 462145, thetvdb 27498"),
        "{text}"
    );
    assert!(text.contains("   director: Jennifer Peedom"), "{text}");
    assert!(!text.contains("1. ids:"), "{text}");
    assert!(
        text.contains("   description: A journey through mountains."),
        "{text}"
    );
    let emptyish = vec![("wikidata".into(), m(&[("imdb_id", "tt6203570")]))];
    let text = list("Mountain", &emptyish).lines().join("\n");
    assert!(text.contains("1. no title or year"), "{text}");
    assert!(text.contains("   ids: imdb tt6203570"), "{text}");
    assert!(!text.contains("? (?)"), "{text}");
}

#[test]
fn a_merged_three_source_2017_film_ranks_strictly_first() {
    let f = vec![
        (
            "tmdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("kind", "movie"),
                ("tmdb_id", "462145"),
                ("imdb_id", "tt6203570"),
            ]),
        ),
        (
            "thetvdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("kind", "movie"),
                ("thetvdb_id", "27498"),
                ("imdb_id", "tt6203570"),
            ]),
        ),
        (
            "omdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("kind", "movie"),
                ("imdb_id", "tt6203570"),
            ]),
        ),
        (
            "wikidata".into(),
            m(&[("title", "Mountain"), ("wikidata_id", "Q8502")]),
        ),
        (
            "tmdb:search".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2014"),
                ("kind", "movie"),
                ("tmdb_id", "1"),
            ]),
        ),
        (
            "omdb:search".into(),
            m(&[("title", "Mountain"), ("imdb_id", "tt9999999")]),
        ),
    ];
    let anchor = crate::score::Anchor {
        title: "Mountain".into(),
        year: Some("2017".into()),
        kind: Some("movie".into()),
    };
    let l = list_scored(&anchor, &f, &[], &crate::score::ScoreWeights::default());
    assert_eq!(
        l.rows[0].members.len(),
        3,
        "the 2017 film is the merged 3-source entry"
    );
    let mut members = l.rows[0].members.clone();
    members.sort();
    assert_eq!(members, vec![0, 1, 2]);
    assert!(
        l.rows[0].text.contains("Mountain (2017)"),
        "{}",
        l.rows[0].text
    );
    for other in &l.rows[1..] {
        assert!(
            l.rows[0].score > other.score,
            "merged 2017 film {:.3} must outrank {} {:.3}",
            l.rows[0].score,
            other.text,
            other.score
        );
    }
}

#[test]
fn a_tvmaze_or_itunes_pick_is_fetched_by_its_own_id() {
    use crate::providers::fake::FakeHttp;
    use serde_json::json;
    let h = FakeHttp::new(vec![
        (
            "/shows/82",
            json!({"id":82,"name":"Saiki K","premiered":"2016-07-04","externals":{"imdb":"tt1"}}),
        ),
        (
            "/lookup?id=6",
            json!({"results":[{"collectionId":6,"artworkUrl100":"http://a/s/100x100bb.jpg"}]}),
        ),
    ]);
    let mut cfg = crate::config::load(None).unwrap();
    cfg.providers.tvmaze.base_url = "http://tm".into();
    cfg.providers.itunes.base_url = "http://it/search".into();
    let tv = details(
        "tvmaze",
        &m(&[("kind", "show"), ("title", "Saiki K"), ("tvmaze_id", "82")]),
        &cfg,
        &h,
    )
    .unwrap();
    assert_eq!(tv.get("imdb_id").map(String::as_str), Some("tt1"));
    let it = details(
        "itunes",
        &m(&[("kind", "show"), ("title", "Saiki K"), ("itunes_id", "6")]),
        &cfg,
        &h,
    )
    .unwrap();
    assert_eq!(it.get("itunes_id").map(String::as_str), Some("6"));
    assert!(details("tvmaze", &m(&[("title", "x")]), &cfg, &h).is_err());
}
