//! TMDB metadata provider.
use super::*;

pub struct Tmdb<'a> {
    pub cfg: TmdbCfg,
    pub http: &'a dyn Http,
}

impl Tmdb<'_> {
    fn get(&self, path: &str, params: &[(&str, String)]) -> Result<Value, String> {
        let mut url = format!(
            "{}{path}?language={}",
            self.cfg.base_url,
            enc(&self.cfg.language)
        );
        let mut h = vec![];
        if !self.cfg.read_token.is_empty() {
            h.push(("Authorization", format!("Bearer {}", self.cfg.read_token)));
        } else if !self.cfg.api_key.is_empty() {
            url += &format!("&api_key={}", enc(&self.cfg.api_key));
        } else {
            return Err("no API key; set [providers.tmdb] with --tmdb-key KEY --set (a 32-character hex key or a read token)".into());
        }
        for (k, v) in params {
            url += &format!("&{k}={}", enc(v));
        }
        self.http.get(&url, &h)
    }
    pub(super) fn img(&self, v: &Value) -> Option<String> {
        self.img_sz(v, &self.cfg.poster_size)
    }
    pub(super) fn img_sz(&self, v: &Value, size: &str) -> Option<String> {
        let sz = if size.is_empty() {
            String::new()
        } else {
            format!("/{size}")
        };
        s(v).map(|p| format!("{}{sz}{p}", self.cfg.image_base.trim_end_matches('/')))
    }
}

/// Meta key a provider uses for a non-fatal warning (removed before merging).
pub const WARNING: &str = "_warning";

impl Tmdb<'_> {
    /// S/E as numbered, else via episode groups (season = group order), else absolute numbering in season 1.
    fn episode(&self, id: &str, d: &Value, se: u32, ep: u32) -> Option<Value> {
        if let Ok(e) = self.get(&format!("/tv/{id}/season/{se}/episode/{ep}"), &[]) {
            return Some(e);
        }
        if let Ok(g) = self.get(&format!("/tv/{id}/episode_groups"), &[]) {
            for gid in g["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| s(&r["id"]))
            {
                let Ok(x) = self.get(&format!("/tv/episode_group/{gid}"), &[]) else {
                    continue;
                };
                let grp = x["groups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|v| v["order"].as_u64() == Some(se as u64));
                if let Some(e) = grp.and_then(|v| {
                    v["episodes"]
                        .as_array()?
                        .iter()
                        .find(|e| e["order"].as_u64() == Some(ep as u64 - 1))
                        .cloned()
                }) {
                    return Some(e);
                }
            }
        }
        let before: u64 = d["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| {
                v["season_number"]
                    .as_u64()
                    .is_some_and(|n| n >= 1 && n < se as u64)
            })
            .filter_map(|v| v["episode_count"].as_u64())
            .sum();
        if se > 1 && before > 0 {
            return self
                .get(
                    &format!("/tv/{id}/season/1/episode/{}", before + ep as u64),
                    &[],
                )
                .ok();
        }
        None
    }
}

impl Provider for Tmdb<'_> {
    fn name(&self) -> &'static str {
        "tmdb"
    }
    fn id_kinds(&self) -> &'static [IdKind] {
        &[IdKind::Movie, IdKind::Tv]
    }
    fn lookup_all(&self, q: &Query) -> Result<(Option<Meta>, Vec<Meta>), String> {
        let mut c = vec![];
        Ok((self.find(q, &mut c)?, c))
    }
}

impl Tmdb<'_> {
    fn find(&self, q: &Query, cands: &mut Vec<Meta>) -> Result<Option<Meta>, String> {
        let mut tv = q.is_tv();
        let mut id = q.tmdb.as_deref().and_then(|t| {
            digits_after(t, if t.contains('/') { "/movie/" } else { "" })
                .or_else(|| digits_after(t, "/tv/"))
        });
        if id.is_none()
            && let Some(tt) = q.imdb.as_deref().and_then(imdb_id)
        {
            let r = self.get(
                &format!("/find/{tt}"),
                &[("external_source", "imdb_id".into())],
            )?;
            if let Some(x) = r["tv_results"][0]["id"]
                .as_u64()
                .filter(|_| q.kind.as_deref() != Some("movie"))
            {
                (tv, id) = (true, Some(x.to_string()));
            } else {
                id = r["movie_results"][0]["id"].as_u64().map(|x| x.to_string());
            }
        }
        // A trusted id from another source: look this work up, don't take a loose title hit.
        if id.is_none()
            && let Some(tvdb) = q
                .thetvdb
                .as_deref()
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        {
            let r = self.get(
                &format!("/find/{tvdb}"),
                &[("external_source", "tvdb_id".into())],
            )?;
            if let Some(x) = r["tv_results"][0]["id"]
                .as_u64()
                .filter(|_| q.kind.as_deref() != Some("movie"))
            {
                (tv, id) = (true, Some(x.to_string()));
            } else if q.kind.as_deref() != Some("tv")
                && let Some(x) = r["movie_results"][0]["id"].as_u64()
            {
                (tv, id) = (false, Some(x.to_string()));
            }
        }
        let trusted = [&q.imdb, &q.tmdb, &q.thetvdb, &q.wikidata, &q.wikipedia]
            .iter()
            .any(|v| v.as_ref().is_some_and(|s| !s.is_empty()));
        if id.is_none() && !q.title.is_empty() && !trusted {
            let mut p = vec![("query", q.title.clone())];
            if let Some(y) = &q.year {
                p.push((if tv { "first_air_date_year" } else { "year" }, y.clone()));
            }
            let r = self.get(if tv { "/search/tv" } else { "/search/movie" }, &p)?;
            id = r["results"][0]["id"].as_u64().map(|x| x.to_string());
            cands.extend(crate::candidates::tmdb(&r, tv));
        }
        let Some(id) = id else { return Ok(None) };
        let detail = |tv: bool| {
            self.get(
                &format!("/{}/{id}", if tv { "tv" } else { "movie" }),
                &[
                    ("append_to_response", "external_ids,credits,images".into()),
                    (
                        "include_image_language",
                        format!("{},null", self.cfg.image_language),
                    ),
                ],
            )
        };
        // a bare number from the user names no kind: try every kind TMDB has
        let bare = q
            .tmdb
            .as_deref()
            .is_some_and(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()));
        let d = if bare {
            let (k, d) = lookup_id_kinds("TMDB", &id, &kinds_to_try(q, self.id_kinds()), |k| {
                detail(k == IdKind::Tv)
            })?;
            tv = k == IdKind::Tv;
            d
        } else {
            detail(tv)?
        };
        let mut m = Meta::new();
        // TMDB files every record under one of its kinds ("movie" or "tv")
        m.insert(
            crate::labels::KEY.into(),
            if tv { "tv" } else { "movie" }.into(),
        );
        let name = s(&d[if tv { "name" } else { "title" }]);
        put_original(
            &mut m,
            self.cfg.keep_original,
            "original_title",
            s(&d[if tv {
                "original_name"
            } else {
                "original_title"
            }]),
            name.as_ref(),
        );
        let date = s(&d[if tv { "first_air_date" } else { "release_date" }]);
        put(
            &mut m,
            "year",
            date.as_ref().map(|x| x.chars().take(4).collect()),
        );
        put(&mut m, "description", s(&d["overview"]));
        put_rating(&mut m, "tmdb", &d["vote_average"], &d["vote_count"]);
        put(&mut m, "genre", join_names(&d["genres"]));
        put(&mut m, "poster_url", self.img(&d["poster_path"]));
        put(&mut m, "tmdb_id", Some(id.clone()));
        put(&mut m, "original_language", s(&d["original_language"]));
        let bd = d["images"]["backdrops"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let pick = bd
            .iter()
            .find(|b| b["iso_639_1"].as_str() == Some(self.cfg.image_language.as_str()))
            .or_else(|| bd.iter().find(|b| b["iso_639_1"].is_null()))
            .map(|b| b["file_path"].clone())
            .unwrap_or_else(|| d["backdrop_path"].clone());
        put(
            &mut m,
            "backdrop_url",
            self.img_sz(&pick, &self.cfg.backdrop_size),
        );
        put(
            &mut m,
            "imdb_id",
            s(&d["imdb_id"]).or_else(|| s(&d["external_ids"]["imdb_id"])),
        );
        let directors: Vec<String> = d["credits"]["crew"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["job"].as_str() == Some("Director"))
            .filter_map(|c| s(&c["name"]))
            .collect();
        if !directors.is_empty() {
            m.insert("director".into(), directors.join(", "));
        }
        if tv {
            put(&mut m, "tmdb_series_id", Some(id.clone()));
            m.insert("kind".into(), "episode".into());
            put(&mut m, "show", name.clone());
            put(&mut m, "title", name);
            if let Some(o) = m.get("original_title").cloned() {
                m.insert("original_show".into(), o);
            }
            if let Some(se) = q.season {
                // season poster is optional; ignore failures
                if let Ok(sd) = self.get(&format!("/tv/{id}/season/{se}"), &[]) {
                    put(&mut m, "season_poster_url", self.img(&sd["poster_path"]));
                }
            }
            if let (Some(se), Some(ep)) = (q.season, q.episode) {
                m.insert("season".into(), se.to_string());
                m.insert("episode".into(), ep.to_string());
                // a missing episode (other numbering) keeps the series data; other providers fill in
                let Some(e) = self.episode(&id, &d, se, ep) else {
                    m.insert(WARNING.into(), format!("no S{se:02}E{ep:02} in TMDB (tried episode groups and absolute numbering); series data only"));
                    return Ok(Some(m));
                };
                let name = s(&e["name"]);
                // original-language episode name: same episode in the show's original language
                let ol = s(&d["original_language"]).filter(|l| {
                    self.cfg.keep_original && !self.cfg.language.starts_with(l.as_str())
                });
                if let (Some(ol), Some(sn), Some(en)) =
                    (ol, s(&e["season_number"]), s(&e["episode_number"]))
                {
                    let t = Tmdb {
                        cfg: TmdbCfg {
                            language: ol,
                            ..self.cfg.clone()
                        },
                        http: self.http,
                    };
                    let o = t
                        .get(&format!("/tv/{id}/season/{sn}/episode/{en}"), &[])
                        .ok()
                        .and_then(|o| s(&o["name"]));
                    put_original(&mut m, true, "original_episode_title", o, name.as_ref());
                }
                put(&mut m, "episode_title", name);
                put(&mut m, "description", s(&e["overview"]));
                put_rating(&mut m, "tmdb", &e["vote_average"], &e["vote_count"]);
                put(&mut m, "date", s(&e["air_date"]));
                put(&mut m, "tmdb_episode_id", s(&e["id"]));
                put(
                    &mut m,
                    "still_url",
                    self.img_sz(&e["still_path"], &self.cfg.still_size),
                );
            }
        } else {
            m.insert("kind".into(), "movie".into());
            put(&mut m, "title", name);
            put(&mut m, "date", date);
        }
        Ok(Some(m))
    }
}
