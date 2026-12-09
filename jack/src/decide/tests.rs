use super::*;
fn d0(q: &Query, s: &Settings, f: &[(String, Meta)]) -> Decision {
    decide(q, s, f, 0, 0.90)
}
fn sure(d: &Decision) -> bool {
    d.is_sure()
}
fn m(src: &str, t: &str, y: &str) -> (String, Meta) {
    (
        src.into(),
        [
            ("title".to_string(), t.to_string()),
            ("year".to_string(), y.to_string()),
        ]
        .into(),
    )
}
fn q(t: &str, y: Option<&str>) -> Query {
    Query {
        title: t.into(),
        year: y.map(String::from),
        ..Default::default()
    }
}
#[test]
fn acts_only_on_sure_information() {
    let none = Settings::default();
    let one = d0(
        &q("The Matrix", Some("1999")),
        &none,
        &[m("tmdb", "The Matrix", "1999")],
    );
    assert!(sure(&one), "one result at 1.0 is enough: {one:?}");
    assert!((one.score() - 1.0).abs() < 1e-9);
    assert!(sure(&d0(
        &q("The Matrix", Some("1999")),
        &none,
        &[
            m("tmdb", "The Matrix", "1999"),
            m("thetvdb", "The Matrix", "1999"),
        ]
    )));
    assert_eq!(
        d0(
            &q("The Matrix", Some("1999")),
            &none,
            &[m("tmdb", "The Matrix Reloaded", "2003")]
        )
        .reason(),
        Some("no_match")
    );
    let normalized = d0(
        &q("breaking.bad", None),
        &none,
        &[
            m("tmdb", "Breaking Bad", "2008"),
            m("thetvdb", "Breaking Bad", "2008"),
        ],
    );
    assert!(sure(&normalized));
    assert!((normalized.score() - 1.0).abs() < 1e-9);
    assert_eq!(
        d0(
            &q("Breaking Bad", None),
            &none,
            &[m("tmdb", "Breaking Bad: Original Minisodes", "2009")]
        )
        .reason(),
        Some("no_match")
    );
    let named = Settings {
        name: Some("Breaking Bad".into()),
        year: Some("2008".into()),
        ..Default::default()
    };
    // --name/--year only filter the search; they are not a trusted match
    assert_eq!(
        d0(&q("Breaking Bad", Some("2008")), &named, &[]).reason(),
        Some("no_match"),
        "--name/--year do not invent a match"
    );
    let named99 = Settings {
        name: Some("The Matrix".into()),
        year: Some("1999".into()),
        ..Default::default()
    };
    assert!(
        sure(&d0(
            &q("The Matrix", Some("1999")),
            &named99,
            &[m("tmdb", "The Matrix", "1999")]
        )),
        "one result above the threshold is enough; --name/--year only filtered"
    );
    assert!(sure(&d0(
        &q("The Matrix", Some("1999")),
        &named99,
        &[
            m("tmdb", "The Matrix", "1999"),
            m("thetvdb", "The Matrix", "1999"),
        ]
    )));
    // an id flag is enough even with no (or one) source; other sources are still queried
    let trusted = d0(
        &Query {
            imdb: Some("tt1".into()),
            ..q("x", None)
        },
        &none,
        &[],
    );
    assert!(trusted.is_sure() && (trusted.score() - 1.0).abs() < 1e-9);
    assert!(
        d0(
            &Query {
                tmdb: Some("603".into()),
                ..q("The Matrix", Some("1999"))
            },
            &none,
            &[m("tmdb", "The Matrix", "1999")]
        )
        .is_sure()
    );
    assert!(
        d0(
            &Query {
                wikidata: Some("Q83495".into()),
                ..q("The Matrix", Some("1999"))
            },
            &none,
            &[]
        )
        .is_sure(),
        "a wikidata id is trusted alone"
    );
    assert!(
        d0(
            &Query {
                wikipedia: Some("The Matrix".into()),
                ..q("", None)
            },
            &none,
            &[]
        )
        .is_sure(),
        "a wikipedia title is trusted alone"
    );
}
#[test]
fn whole_lists_decide_uniqueness() {
    let none = Settings::default();
    // one search list with two exact names: ambiguous, even if the top one was fetched
    let f = [
        m("tmdb", "The Office", "2005"),
        m("tmdb:search", "The Office", "2005"),
        m("tmdb:search", "The Office", "2001"),
        m("tmdb:search", "The Office Mixup", "2020"),
    ];
    let d = d0(&q("The Office", None), &none, &f);
    assert_eq!(d.reason(), Some("ambiguous"), "{d:?}");
    // the year leaves a single result, so that result is accepted
    assert!(
        d0(&q("The Office", Some("2005")), &none, &f).is_sure(),
        "one result at or above the threshold"
    );
    let f2 = [
        m("tmdb", "The Office", "2005"),
        m("tmdb:search", "The Office", "2005"),
        m("thetvdb:search", "The Office", "2005"),
    ];
    let agreed = d0(&q("The Office", Some("2005")), &none, &f2);
    assert!(agreed.is_sure(), "{agreed:?}");
    assert!((agreed.score() - 1.0).abs() < 1e-9);
    // each list has one, but the sources disagree
    let f = [
        m("tmdb:search", "Dune", "2021"),
        m("thetvdb:search", "Dune", "1984"),
    ];
    assert_eq!(
        d0(&q("Dune", None), &none, &f).reason(),
        Some("needs_flags")
    );
    // exactly one match across all lists
    let f = [
        m("tmdb", "The Why Files", "2021"),
        m("tmdb:search", "The Why Files", "2021"),
        m("tmdb:search", "Why Women Kill", "2019"),
        m("thetvdb:search", "The Why Files", "2021"),
    ];
    assert!(d0(&q("The Why Files", None), &none, &f).is_sure());
    // the exact match was listed but the details fetched are another work's
    let f = [
        m("tmdb", "Why Women Kill", "2019"),
        m("tmdb:search", "Why Women Kill", "2019"),
        m("tmdb:search", "The Why Files", "2021"),
    ];
    assert_eq!(
        d0(&q("The Why Files", None), &none, &f).reason(),
        Some("needs_flags")
    );
}
#[test]
fn year_tolerance_is_a_hint_for_agreement() {
    let none = Settings::default();
    let f = [
        m("tmdb:search", "Amelie", "2001"),
        m("tvmaze:search", "Amelie", "2002"),
    ];
    assert!(decide(&q("Amelie", None), &none, &f, 1, 0.90).is_sure());
    assert_eq!(
        decide(&q("Amelie", None), &none, &f, 0, 0.90).reason(),
        Some("needs_flags"),
        "years beyond tolerance with no shared id are different works"
    );
}
#[test]
fn a_year_only_disagreement_with_agreeing_ids_is_not_a_prompt() {
    let none = Settings::default();
    let row = |src: &str, year: &str| {
        (
            src.into(),
            [
                ("title".to_string(), "Mountain".into()),
                ("year".to_string(), year.into()),
                ("imdb_id".to_string(), "tt6203570".into()),
            ]
            .into(),
        )
    };
    let f = [row("thetvdb", "2017"), row("omdb", "2018")];
    let d = d0(&q("Mountain", Some("2017")), &none, &f);
    assert!(
        d.is_sure(),
        "year-only + shared id should not need judgment: {d:?}"
    );
}
#[test]
fn same_identity_name_variations_need_judgment() {
    let none = Settings::default();
    let f = [
        (
            "tmdb".into(),
            [
                ("title".to_string(), "The Matrix".into()),
                ("year".to_string(), "1999".into()),
                ("imdb_id".to_string(), "tt0133093".into()),
            ]
            .into(),
        ),
        (
            "omdb".into(),
            [
                ("title".to_string(), "Matrix, The".into()),
                ("year".to_string(), "1999".into()),
                ("imdb_id".to_string(), "tt0133093".into()),
            ]
            .into(),
        ),
    ];
    assert_eq!(
        d0(&q("The Matrix", Some("1999")), &none, &f).reason(),
        Some("needs_judgment")
    );
}

fn ids(src: &str, t: &str, y: &str, pairs: &[(&str, &str)]) -> (String, Meta) {
    let (s, mut meta) = m(src, t, y);
    for (k, v) in pairs {
        meta.insert(k.to_string(), v.to_string());
    }
    (s, meta)
}

fn mountain_flags() -> Settings {
    Settings {
        thetvdb: Some("27498".into()),
        year: Some("2017".into()),
        ..Default::default()
    }
}

fn mountain_q() -> Query {
    Query {
        title: "Mountain".into(),
        year: Some("2017".into()),
        thetvdb: Some("27498".into()),
        ..Default::default()
    }
}

/// Ground truth: Mountain (2017 documentary), TMDB 462145, IMDb tt6203570, TheTVDB
/// movies id 27498. The file's own year (2018) is not a source.
fn mountain_found() -> Vec<(String, Meta)> {
    vec![
        ids(
            "thetvdb",
            "Mountain",
            "2017",
            &[
                ("thetvdb_id", "27498"),
                ("imdb_id", "tt6203570"),
                ("tmdb_id", "462145"),
            ],
        ),
        ids(
            "tmdb",
            "Mountain",
            "2017",
            &[("tmdb_id", "462145"), ("imdb_id", "tt6203570")],
        ),
        ids("embedded", "Mountain", "2018", &[]),
    ]
}

#[test]
fn consensus_accepts_confirmed_work_and_ignores_sources_that_found_nothing() {
    // TVmaze found nothing, so it is not in the list and counts neither way
    let d = d0(&mountain_q(), &mountain_flags(), &mountain_found());
    assert!(sure(&d), "{d:?}");
}

#[test]
fn a_user_year_blocks_a_record_from_another_year() {
    let mut f = mountain_found();
    f.push(ids(
        "omdb",
        "Brokeback Mountain",
        "2005",
        &[("imdb_id", "tt0388795"), ("tmdb_id", "142")],
    ));
    let d = d0(&mountain_q(), &mountain_flags(), &f);
    assert_eq!(d.reason(), Some("year_mismatch"), "{d:?}");
    // a search list entry from another year is only a candidate, not a dissent
    let mut f = mountain_found();
    f.push(m("tmdb:search", "Brokeback Mountain", "2005"));
    assert!(sure(&d0(&mountain_q(), &mountain_flags(), &f)));
    // the tolerance comes from [matching] user_year_tolerance
    let mut f = mountain_found();
    f[1].1.insert("year".into(), "2018".into());
    let strict = Rules {
        year_tolerance: 1,
        threshold: 0.90,
        user_year_tolerance: 0,
        min_confirming: 1,
    };
    let s = mountain_flags();
    assert_eq!(
        decide_by(&mountain_q(), &s, &f, &strict).reason(),
        Some("year_mismatch")
    );
    assert!(
        decide_by(
            &mountain_q(),
            &s,
            &f,
            &Rules {
                user_year_tolerance: 1,
                ..strict
            }
        )
        .is_sure()
    );
}

#[test]
fn a_found_source_naming_another_work_dissents_even_with_a_user_id() {
    let mut f = mountain_found();
    f.push(ids(
        "omdb",
        "Brokeback Mountain",
        "2017",
        &[("imdb_id", "tt0388795")],
    ));
    let no_year = Settings {
        thetvdb: Some("27498".into()),
        ..Default::default()
    };
    let d = d0(&mountain_q(), &no_year, &f);
    assert_eq!(d.reason(), Some("sources_disagree"), "{d:?}");
    // without an id: one confirming source and a dissenting one is not a match
    let q = q("Mountain", Some("2017"));
    let f = vec![
        m("tmdb", "Mountain", "2017"),
        ids("thetvdb", "Mountain", "2005", &[("thetvdb_id", "9")]),
    ];
    assert!(!sure(&d0(&q, &Settings::default(), &f)));
}

#[test]
fn min_confirming_is_read_from_config() {
    let r = Rules {
        year_tolerance: 1,
        threshold: 0.90,
        user_year_tolerance: 1,
        min_confirming: 2,
    };
    let one = vec![mountain_found()[0].clone()];
    assert_eq!(
        decide_by(&mountain_q(), &mountain_flags(), &one, &r).reason(),
        Some("too_few_sources")
    );
    assert!(decide_by(&mountain_q(), &mountain_flags(), &mountain_found(), &r).is_sure());
    let c = crate::matcher::MatchCfg {
        min_confirming: 0,
        ..Default::default()
    };
    assert_eq!(
        Rules::from(&c).min_confirming,
        1,
        "at least one source confirms"
    );
}

#[test]
fn picks_confirm_one_work_and_picks_of_different_works_settle_nothing() {
    let r = Rules {
        year_tolerance: 1,
        threshold: 0.90,
        user_year_tolerance: 1,
        min_confirming: 1,
    };
    let one = vec![ids("tmdb", "Mountain", "2017", &[("tmdb_id", "462145")])];
    assert!(picked(&one, &r).is_sure());
    let two = vec![
        one[0].clone(),
        ids("thetvdb", "Mountain", "2005", &[("thetvdb_id", "555")]),
    ];
    assert_eq!(picked(&two, &r).reason(), Some("sources_disagree"));
    assert_eq!(picked(&[], &r).reason(), Some("no_match"));
}

#[test]
fn a_bare_word_filename_is_not_settled_on_a_longer_title_from_one_source() {
    let none = Settings::default();
    for found in [
        vec![m("tmdb", "Brokeback Mountain", "2005")],
        vec![
            m("tmdb", "Brokeback Mountain", "2005"),
            m("tmdb:search", "Brokeback Mountain", "2005"),
        ],
    ] {
        let d = d0(&q("Mountain", None), &none, &found);
        assert!(!sure(&d), "{d:?}");
    }
}
