
use super::fake::FakeHttp;
use super::*;

fn tmdb(h: &FakeHttp) -> Tmdb<'_> {
    let cfg = TmdbCfg {
        read_token: "tok".into(),
        base_url: "http://t".into(),
        image_base: "http://img".into(),
        language: "en-US".into(),
        ..Default::default()
    };
    Tmdb { cfg, http: h }
}

#[test]
fn tmdb_episode_group_and_absolute_fallbacks() {
    let q = Query {
        title: "Show".into(),
        season: Some(2),
        episode: Some(3),
        ..Default::default()
    };
    let det = json!({"name":"Show","seasons":[{"season_number":0,"episode_count":5},{"season_number":1,"episode_count":10},{"season_number":2,"episode_count":4}]});
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":7}]})),
        ("/tv/7/episode_groups", json!({"results":[{"id":"g1"}]})),
        (
            "/tv/episode_group/g1",
            json!({"groups":[{"order":2,"episodes":[{"name":"x"},{"order":2,"name":"Grouped"}]}]}),
        ),
        ("/tv/7?", det.clone()),
    ]);
    assert_eq!(
        tmdb(&h).lookup(&q).unwrap().unwrap()["episode_title"],
        "Grouped"
    );
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":7}]})),
        ("/tv/7/season/1/episode/13", json!({"name":"Absolute"})),
        ("/tv/7?", det),
    ]);
    let m = tmdb(&h).lookup(&q).unwrap().unwrap();
    assert_eq!(
        (m["episode_title"].as_str(), m.contains_key(WARNING)),
        ("Absolute", false)
    );
}

#[test]
fn country_suffix_stripped() {
    assert_eq!(strip_country_suffix("The Office (US)"), "The Office");
    assert_eq!(
        strip_country_suffix("Doctor Who (2005)"),
        "Doctor Who (2005)"
    );
    assert_eq!(
        strip_year_suffix(&strip_country_suffix("Doctor Who (2005)")),
        "Doctor Who"
    );
    assert_eq!(strip_country_suffix("Friends"), "Friends");
}

#[test]
fn genres_merged() {
    let l = [
        "Animation, Comedy",
        "comedy, Family",
        "N/A",
        "Sci-Fi & Fantasy",
    ];
    assert_eq!(
        merge_genres(l.iter().copied(), "lower", ",", &Default::default()).unwrap(),
        "animation,comedy,family,sci-fi & fantasy"
    );
    assert_eq!(
        merge_genres(
            ["action ADVENTURE"].into_iter(),
            "title",
            ", ",
            &Default::default()
        )
        .unwrap(),
        "Action Adventure"
    );
    let al = [
        ("sci fi", "science fiction"),
        ("sci fi & fantasy", "science fiction, fantasy"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .into();
    assert_eq!(
        merge_genres(
            [
                "Science Fiction, drama",
                "science-fiction,Sci-Fi",
                "DRAMA",
                "Sci-Fi & Fantasy"
            ]
            .into_iter(),
            "lower",
            ",",
            &al
        )
        .unwrap(),
        "drama,fantasy,science fiction"
    );
    assert!(merge_genres([""].into_iter(), "lower", ",", &Default::default()).is_none());
}

#[test]
fn helpers() {
    assert_eq!(
        strip_year_suffix("薬屋のひとりごと (2027)"),
        "薬屋のひとりごと"
    );
    assert_eq!(
        normalize_image_base("https://i/t/p/w500/"),
        ("https://i/t/p".into(), true)
    );
    assert_eq!(
        normalize_image_base("https://i/t/p"),
        ("https://i/t/p".into(), false)
    );
}

#[test]
fn tmdb_movie_via_imdb_find() {
    let h = FakeHttp::new(vec![
        (
            "/find/tt0133093",
            json!({"movie_results":[{"id":603}],"tv_results":[]}),
        ),
        (
            "/movie/603",
            json!({"title":"The Matrix","release_date":"1999-03-30","overview":"Neo","genres":[{"name":"Action"}],"poster_path":"/p.jpg"}),
        ),
    ]);
    let m = tmdb(&h)
        .lookup(&Query {
            imdb: Some("https://www.imdb.com/title/tt0133093/".into()),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        (m["kind"].as_str(), m["title"].as_str(), m["year"].as_str()),
        ("movie", "The Matrix", "1999")
    );
    assert_eq!(m["poster_url"], "http://img/p.jpg");
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("Bearer tok"))
    );
}

#[test]
fn tmdb_tv_search_and_episode() {
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":42}]})),
        ("/tv/42/season/1?", json!({"poster_path":"/s1.jpg"})),
        (
            "/tv/42/season/1/episode/2",
            json!({"id":4202,"name":"Ep Two","air_date":"2016-07-11","overview":"o"}),
        ),
        (
            "/tv/42",
            json!({"name":"Saiki K","first_air_date":"2016-07-04","external_ids":{"imdb_id":"tt5"}}),
        ),
    ]);
    let q = Query {
        title: "Saiki K".into(),
        season: Some(1),
        episode: Some(2),
        ..Default::default()
    };
    let m = tmdb(&h).lookup(&q).unwrap().unwrap();
    assert_eq!(
        (
            m["show"].as_str(),
            m["episode_title"].as_str(),
            m["season"].as_str()
        ),
        ("Saiki K", "Ep Two", "1")
    );
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("query=Saiki%20K"))
    );
    assert_eq!(m["season_poster_url"], "http://img/s1.jpg");
    let mut t = tmdb(&h);
    t.cfg.poster_size = "w780".into();
    assert_eq!(t.img(&json!("/x.jpg")).unwrap(), "http://img/w780/x.jpg");
    assert_eq!(
        (
            m["tmdb_series_id"].as_str(),
            m["tmdb_episode_id"].as_str(),
            m["imdb_id"].as_str()
        ),
        ("42", "4202", "tt5")
    );
}

#[test]
fn omdb_lookup_and_missing_key() {
    let body = json!({"Response":"True","Title":"Dune","Year":"1984","imdbID":"tt0087182","Rated":"PG-13","Awards":"Nominated for 1 Oscar.","Plot":"A plot.","Poster":"N/A",
            "Ratings":[{"Source":"Internet Movie Database","Value":"6.3/10"},{"Source":"Rotten Tomatoes","Value":"36%"},{"Source":"Metacritic","Value":"41/100"}]});
    let h = FakeHttp::new(vec![("http://o/", body)]);
    let o = Omdb {
        cfg: OmdbCfg {
            api_key: "SECRETKEY".into(),
            base_url: "http://o/".into(),
            plot: "short".into(),
            ..Default::default()
        },
        http: &h,
    };
    let m = o
        .lookup(&Query {
            title: "Dune".into(),
            year: Some("1984".into()),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            m["rating_imdb"].as_str(),
            m["rating_rotten_tomatoes"].as_str(),
            m["rating_metacritic"].as_str()
        ),
        ("6.3/10", "36%", "41/100")
    );
    assert_eq!(
        (m["rated"].as_str(), m["imdb_id"].as_str()),
        ("PG-13", "tt0087182")
    );
    assert!(!m.contains_key("poster_url"), "N/A skipped");
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("&t=Dune&type=movie&y=1984"))
    );
    o.lookup(&Query {
        title: "x".into(),
        imdb: Some("tt0087182".into()),
        season: Some(1),
        ..Default::default()
    })
    .unwrap();
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last()
            .unwrap()
            .ends_with("&i=tt0087182")
    );
    let h = FakeHttp::new(vec![(
        "http://o/",
        json!({"Response":"False","Error":"Movie not found!"}),
    )]);
    let o = Omdb {
        cfg: OmdbCfg {
            api_key: "k".into(),
            base_url: "http://o/".into(),
            ..Default::default()
        },
        http: &h,
    };
    assert!(
        o.lookup(&Query {
            title: "zz".into(),
            ..Default::default()
        })
        .unwrap()
        .is_none()
    );
    let o = Omdb {
        cfg: OmdbCfg::default(),
        http: &h,
    };
    assert!(o.lookup(&Query::default()).unwrap_err().contains("skipped"));
    // errors never leak the key
    let o = Omdb {
        cfg: OmdbCfg {
            api_key: "SECRETKEY".into(),
            base_url: "http://none/".into(),
            ..Default::default()
        },
        http: &h,
    };
    assert!(
        !o.lookup(&Query::default())
            .unwrap_err()
            .contains("SECRETKEY")
    );
}

#[test]
fn landscape_art_urls() {
    let h = FakeHttp::new(vec![
        ("/search/movie", json!({"results":[{"id":1}]})),
        (
            "/movie/1",
            json!({"title":"Dune","backdrop_path":"/def.jpg","images":{"backdrops":[{"iso_639_1":null,"file_path":"/null.jpg"},{"iso_639_1":"fr","file_path":"/fr.jpg"},{"iso_639_1":"en","file_path":"/en.jpg"}]}}),
        ),
    ]);
    let mut t = tmdb(&h);
    (t.cfg.image_language, t.cfg.backdrop_size, t.cfg.still_size) =
        ("en".into(), "w1280".into(), "w300".into());
    let m = t
        .lookup(&Query {
            title: "Dune".into(),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(m["backdrop_url"], "http://img/w1280/en.jpg");
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("include_image_language=en%2Cnull")
                || c.contains("include_image_language=en,null")),
        "{:?}",
        h.calls.lock().unwrap_or_else(|e| e.into_inner())
    );
    t.cfg.image_language = "de".into();
    assert_eq!(
        t.lookup(&Query {
            title: "Dune".into(),
            ..Default::default()
        })
        .unwrap()
        .unwrap()["backdrop_url"],
        "http://img/w1280/null.jpg"
    );
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":2}]})),
        (
            "/tv/2/season/1/episode/1",
            json!({"still_path":"/still.jpg"}),
        ),
        ("/tv/2?", json!({"name":"S","backdrop_path":"/bd.jpg"})),
    ]);
    let mut t = tmdb(&h);
    t.cfg.still_size = "w300".into();
    let m = t
        .lookup(&Query {
            title: "S".into(),
            season: Some(1),
            episode: Some(1),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        (m["still_url"].as_str(), m["backdrop_url"].as_str()),
        ("http://img/w300/still.jpg", "http://img/bd.jpg")
    );
    let h = FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        ("/search", json!({"data":[{"tvdb_id":"9"}]})),
        (
            "/series/9/extended",
            json!({"data":{"artworks":[{"type":2,"image":"http://a/poster.jpg"},{"type":3,"language":null,"image":"http://a/bg0.jpg"},{"type":3,"language":"eng","image":"http://a/bg.jpg"}]}}),
        ),
        (
            "/series/9/episodes",
            json!({"data":{"episodes":[{"image":"http://a/ep.jpg"}]}}),
        ),
        ("/series/9", json!({"data":{"id":9,"name":"S"}})),
    ]);
    let tv = Tvdb::new(
        TvdbCfg {
            api_key: "k".into(),
            base_url: "http://v".into(),
            image_language: "eng".into(),
            ..Default::default()
        },
        &h,
    );
    let m = tv
        .lookup(&Query {
            title: "S".into(),
            season: Some(1),
            episode: Some(1),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        (m["backdrop_url"].as_str(), m["still_url"].as_str()),
        ("http://a/bg.jpg", "http://a/ep.jpg")
    );
}

#[test]
fn forced_type_picks_endpoints() {
    // tv forced without SxxExx: TMDB /search/tv, OMDb type=series
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":2}]})),
        ("/tv/2", json!({"name":"Cosmos"})),
    ]);
    let tvq = Query {
        title: "Cosmos".into(),
        kind: Some("tv".into()),
        ..Default::default()
    };
    tmdb(&h).lookup(&tvq).unwrap().unwrap();
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search/tv?"))
    );
    let o = Omdb {
        cfg: OmdbCfg {
            api_key: "k".into(),
            base_url: "http://o/".into(),
            ..Default::default()
        },
        http: &h,
    };
    let _ = o.lookup(&tvq);
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("type=series"))
    );
    // movie forced despite a thetvdb id: TMDB movie, find ignores tv_results, TheTVDB movie search
    let h = FakeHttp::new(vec![
        (
            "/find/tt1",
            json!({"movie_results":[{"id":7}],"tv_results":[{"id":8}]}),
        ),
        ("/movie/7", json!({"title":"M"})),
        ("/login", json!({"data":{"token":"T"}})),
        ("/search", json!({"data":[{"tvdb_id":"5"}]})),
        (
            "/movies/5",
            json!({"data":{"name":"M","year":"2001","image":"http://a/m.jpg"}}),
        ),
    ]);
    let mq = Query {
        title: "M".into(),
        imdb: Some("tt1".into()),
        kind: Some("movie".into()),
        ..Default::default()
    };
    assert_eq!(tmdb(&h).lookup(&mq).unwrap().unwrap()["kind"], "movie");
    let m = Tvdb::new(
        TvdbCfg {
            api_key: "k".into(),
            base_url: "http://v".into(),
            ..Default::default()
        },
        &h,
    )
    .lookup(&mq)
    .unwrap()
    .unwrap();
    assert_eq!(
        (
            m["kind"].as_str(),
            m["year"].as_str(),
            m["thetvdb_id"].as_str()
        ),
        ("movie", "2001", "5")
    );
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search?type=movie&query=M"))
    );
}

#[test]
fn year_filters_in_search_queries() {
    let h = FakeHttp::new(vec![
        ("/search/movie", json!({"results":[{"id":1}]})),
        ("/movie/1", json!({"title":"Dune"})),
    ]);
    tmdb(&h)
        .lookup(&Query {
            title: "Dune".into(),
            year: Some("1984".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search/movie?") && c.contains("query=Dune&year=1984")),
        "{:?}",
        h.calls.lock().unwrap_or_else(|e| e.into_inner())
    );
    let h = FakeHttp::new(vec![
        ("/search/tv", json!({"results":[{"id":2}]})),
        ("/tv/2", json!({"name":"Cosmos"})),
    ]);
    let q = Query {
        title: "Cosmos".into(),
        year: Some("1980".into()),
        season: Some(1),
        ..Default::default()
    };
    tmdb(&h).lookup(&q).unwrap();
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("first_air_date_year=1980"))
    );
    let h = FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        ("/search", json!({"data":[{"tvdb_id":"9"}]})),
        ("/series/9", json!({"data":{"id":9,"name":"Cosmos"}})),
    ]);
    Tvdb::new(
        TvdbCfg {
            api_key: "k".into(),
            base_url: "http://v".into(),
            ..Default::default()
        },
        &h,
    )
    .lookup(&q)
    .unwrap();
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("type=series&query=Cosmos&year=1980")),
        "{:?}",
        h.calls.lock().unwrap_or_else(|e| e.into_inner())
    );
}

#[test]
fn tvdb_login_slug_episode_and_missing_keys() {
    let h = FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        (
            "/series/slug/the-disastrous-life",
            json!({"data":{"id":7,"name":"Saiki K","year":"2016"}}),
        ),
        (
            "/series/7/episodes",
            json!({"data":{"episodes":[{"name":"E","aired":"2016-07-04"}]}}),
        ),
        (
            "/series/7/extended",
            json!({"data":{"seasons":[{"number":1,"type":{"type":"dvd"},"image":"http://a/dvd.jpg"},{"number":1,"type":{"type":"official"},"image":"http://a/s1.jpg"}]}}),
        ),
    ]);
    let t = Tvdb::new(
        TvdbCfg {
            api_key: "k".into(),
            pin: "1234".into(),
            base_url: "http://v".into(),
            poster_size: "thumbnail".into(),
            ..Default::default()
        },
        &h,
    );
    let q = Query {
        thetvdb: Some("https://www.thetvdb.com/series/the-disastrous-life".into()),
        season: Some(1),
        episode: Some(1),
        ..Default::default()
    };
    let m = t.lookup(&q).unwrap().unwrap();
    assert_eq!(
        (m["show"].as_str(), m["episode_title"].as_str()),
        ("Saiki K", "E")
    );
    assert_eq!(m["season_poster_url"], "http://a/s1_t.jpg");
    assert_eq!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|c| c.contains("/login"))
            .count(),
        1
    );
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("\"pin\":\"1234\""))
    );
    // a title with no kind searches TheTVDB movies; an empty search is no match
    let h2 = FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        ("/search?type=movie", json!({"data":[]})),
    ]);
    let t2 = Tvdb::new(
        TvdbCfg {
            api_key: "k".into(),
            base_url: "http://v".into(),
            ..Default::default()
        },
        &h2,
    );
    assert!(
        t2.lookup(&Query {
            title: "X".into(),
            ..Default::default()
        })
        .unwrap()
        .is_none()
    );
    let e = Tvdb::new(TvdbCfg::default(), &h).lookup(&q).unwrap_err();
    assert!(e.contains("[providers.thetvdb] api_key"));
    let mut tm = tmdb(&h);
    tm.cfg.read_token.clear();
    assert!(
        tm.lookup(&Query {
            title: "X".into(),
            ..Default::default()
        })
        .unwrap_err()
        .contains("[providers.tmdb]")
    );
}

#[test]
fn a_thetvdb_id_is_looked_up_on_tmdb_instead_of_a_title_guess() {
    let h = FakeHttp::new(vec![
        (
            "/find/27498",
            json!({"tv_results":[{"id":55,"name":"Mountain"}],"movie_results":[]}),
        ),
        (
            "/tv/55",
            json!({"name":"Mountain","first_air_date":"2019-01-01","external_ids":{"imdb_id":"tt9"}}),
        ),
    ]);
    let m = tmdb(&h)
        .lookup(&Query {
            title: "Mountain".into(),
            thetvdb: Some("27498".into()),
            ..Default::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(m["tmdb_series_id"], "55");
    assert!(
        h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("external_source=tvdb_id")),
        "{:?}",
        h.calls.lock().unwrap_or_else(|e| e.into_inner())
    );
    assert!(
        !h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search/")),
        "a trusted id is not a title search: {:?}",
        h.calls.lock().unwrap_or_else(|e| e.into_inner())
    );
}

/// Mountain (2017 documentary): TheTVDB movies id 27498, TMDB 462145, IMDb tt6203570.
fn mountain_tvdb() -> FakeHttp {
    FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        ("/series/27498", json!({"__status": 404})),
        (
            "/movies/27498/extended",
            json!({"data":{"remoteIds":[{"sourceName":"IMDB","id":"tt6203570"},{"sourceName":"TheMovieDB.com","id":"462145"}],"genres":[{"name":"Documentary"}]}}),
        ),
        (
            "/movies/27498",
            json!({"data":{"id":27498,"name":"Mountain","year":"2017","overview":"A film about mountains"}}),
        ),
    ])
}

fn tvdb_cfg() -> TvdbCfg {
    TvdbCfg {
        api_key: "k".into(),
        base_url: "http://v".into(),
        ..Default::default()
    }
}

#[test]
fn sources_with_separate_movie_and_tv_lookups_list_both_kinds() {
    let h = FakeHttp::new(vec![]);
    let both = [IdKind::Movie, IdKind::Tv];
    for p in [&tmdb(&h) as &dyn Provider, &Tvdb::new(tvdb_cfg(), &h)] {
        let mut k = p.id_kinds().to_vec();
        k.sort_by_key(|k| *k == IdKind::Tv);
        assert_eq!(k, both, "{}", p.name());
    }
    // a forced type is the only kind tried; a season puts TV first
    let mut q = Query {
        kind: Some("movie".into()),
        ..Default::default()
    };
    assert_eq!(
        kinds_to_try(&q, &[IdKind::Tv, IdKind::Movie]),
        [IdKind::Movie]
    );
    q.kind = None;
    q.season = Some(1);
    assert_eq!(
        kinds_to_try(&q, &[IdKind::Movie, IdKind::Tv]),
        [IdKind::Tv, IdKind::Movie]
    );
}

#[test]
fn a_user_id_is_tried_under_every_kind_and_fails_only_when_all_404() {
    let mut asked = vec![];
    let r = lookup_id_kinds("X", "7", &[IdKind::Tv, IdKind::Movie], |k| {
        asked.push(k);
        if k == IdKind::Tv {
            Err("u: HTTP 404 ".to_string())
        } else {
            Ok(1)
        }
    });
    assert_eq!(r, Ok((IdKind::Movie, 1)));
    assert_eq!(asked, [IdKind::Tv, IdKind::Movie]);
    let e = lookup_id_kinds::<u8>("X", "7", &[IdKind::Tv, IdKind::Movie], |_| {
        Err("u: HTTP 404 ".into())
    })
    .unwrap_err();
    assert!(e.starts_with(ID_NOT_FOUND), "{e}");
    assert!(
        e.contains("a TV series or a movie") && e.contains("7"),
        "{e}"
    );
    // any other failure is not "not found": it is reported as it is, without trying on
    let e = lookup_id_kinds::<u8>("X", "7", &[IdKind::Tv, IdKind::Movie], |_| {
        Err("u: HTTP 500 ".into())
    })
    .unwrap_err();
    assert!(
        e.contains("HTTP 500") && !e.starts_with(ID_NOT_FOUND),
        "{e}"
    );
}

#[test]
fn thetvdb_movie_id_uses_the_movies_endpoint_after_a_series_404() {
    let h = mountain_tvdb();
    let t = Tvdb::new(tvdb_cfg(), &h);
    let q = Query {
        title: "Mountain".into(),
        thetvdb: Some("27498".into()),
        year: Some("2017".into()),
        ..Default::default()
    };
    let m = t.lookup(&q).unwrap().unwrap();
    assert_eq!(m["kind"], "movie");
    assert_eq!(m["title"], "Mountain");
    assert_eq!(m["year"], "2017");
    assert_eq!(m["thetvdb_id"], "27498");
    assert_eq!(m["imdb_id"], "tt6203570");
    assert_eq!(m["tmdb_id"], "462145");
    assert!(!m.contains_key("tmdb_series_id"));
    assert!(
        !h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search"))
    );
}

#[test]
fn a_thetvdb_id_missing_as_movie_and_series_is_reported_not_searched() {
    let h = FakeHttp::new(vec![
        ("/login", json!({"data":{"token":"T"}})),
        ("/series/27498", json!({"__status": 404})),
        ("/movies/27498", json!({"__status": 404})),
        (
            "/search",
            json!({"data":[{"tvdb_id":"1","name":"Brokeback Mountain","year":"2005"}]}),
        ),
    ]);
    let t = Tvdb::new(tvdb_cfg(), &h);
    let q = Query {
        title: "Mountain".into(),
        thetvdb: Some("27498".into()),
        ..Default::default()
    };
    let e = t.lookup(&q).unwrap_err();
    assert!(e.starts_with(ID_NOT_FOUND) && e.contains("TheTVDB"), "{e}");
    assert!(
        !h.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|c| c.contains("/search"))
    );
}

#[test]
fn a_bare_tmdb_id_falls_back_to_the_other_kind_on_404() {
    let h = FakeHttp::new(vec![
        ("/tv/462145", json!({"__status": 404})),
        (
            "/movie/462145",
            json!({"id":462145,"title":"Mountain","release_date":"2017-09-28","imdb_id":"tt6203570"}),
        ),
    ]);
    // a season hint puts TV first; the 404 there moves on to the movie
    let q = Query {
        title: "Mountain".into(),
        tmdb: Some("462145".into()),
        season: Some(1),
        ..Default::default()
    };
    let m = tmdb(&h).lookup(&q).unwrap().unwrap();
    assert_eq!((m["kind"].as_str(), m["year"].as_str()), ("movie", "2017"));
    assert_eq!(m["imdb_id"], "tt6203570");
}
