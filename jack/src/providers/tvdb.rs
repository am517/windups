//! TVDB metadata provider.
use super::*;

pub struct Tvdb<'a> {
    pub cfg: TvdbCfg,
    pub http: &'a dyn Http,
    token: Mutex<Option<String>>,
}

impl<'a> Tvdb<'a> {
    pub fn new(cfg: TvdbCfg, http: &'a dyn Http) -> Self {
        Tvdb {
            cfg,
            http,
            token: Mutex::new(None),
        }
    }
    fn get(&self, path: &str) -> Result<Value, String> {
        if self
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
            if self.cfg.api_key.is_empty() {
                return Err("no API key; set [providers.thetvdb] api_key with --tvdb-key KEY --set (and --tvdb-pin PIN if required), or build with JACK_TVDB_KEY".into());
            }
            let mut b = json!({ "apikey": self.cfg.api_key });
            if !self.cfg.pin.is_empty() {
                b["pin"] = json!(self.cfg.pin);
            }
            let r = self
                .http
                .post(&format!("{}/login", self.cfg.base_url), &b)?;
            let t = s(&r["data"]["token"]).ok_or("TheTVDB: login returned no token")?;
            *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
        }
        let t = self
            .token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();
        Ok(self.http.get(
            &format!("{}{path}", self.cfg.base_url),
            &[("Authorization", format!("Bearer {t}"))],
        )?["data"]
            .clone())
    }
}

impl Tvdb<'_> {
    fn translation(&self, kind: &str, id: &str) -> Value {
        self.translation_in(kind, id, &self.cfg.language)
    }
    fn translation_in(&self, kind: &str, id: &str, lang: &str) -> Value {
        if lang.is_empty() {
            return Value::Null;
        }
        self.get(&format!("/{kind}/{id}/translations/{lang}"))
            .unwrap_or(Value::Null)
    }
    /// Best search hit: exact title (any name/translation/alias), the query year, not a future entry, then relevance.
    fn best(&self, r: &Value, q: &Query) -> Option<String> {
        let now: u64 = 1970
            + std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() / 31_556_952);
        let want = norm(&q.title);
        let hits = r.as_array()?;
        let key = |h: &Value| {
            let mut names: Vec<String> = [&h["name"], &h["name_translated"]]
                .iter()
                .filter_map(|v| s(v))
                .collect();
            for v in [&h["translations"], &h["aliases"]] {
                match v {
                    Value::Object(o) => names.extend(o.values().filter_map(s)),
                    Value::Array(a) => names.extend(a.iter().filter_map(s)),
                    _ => {}
                }
            }
            let year = s(&h["year"]).and_then(|y| y.parse::<u64>().ok());
            let exact = names.iter().any(|n| norm(n) == want);
            let year_ok = q
                .year
                .as_ref()
                .is_none_or(|y| year.map(|x| x.to_string()) == Some(y.clone()));
            (!exact, !year_ok, year.is_some_and(|y| y > now))
        };
        hits.iter()
            .enumerate()
            .min_by_key(|(i, h)| (key(h), *i))
            .and_then(|(_, h)| s(&h["tvdb_id"]))
    }
    /// Movie search (only when the type is forced to movie).
    fn movie(&self, q: &Query, cands: &mut Vec<Meta>) -> Result<Option<Meta>, String> {
        let id = match () {
            _ if !q.title.is_empty() && !q.has_tvdb_id() => {
                let yr = q
                    .year
                    .as_ref()
                    .map(|y| format!("&year={}", enc(y)))
                    .unwrap_or_default();
                let r = self.get(&format!("/search?type=movie&query={}{yr}", enc(&q.title)))?;
                cands.extend(crate::candidates::tvdb(&r, false));
                let Some(id) = self.best(&r, q) else {
                    return Ok(None);
                };
                id
            }
            _ => return Ok(None),
        };
        let d = self.get(&format!("/movies/{id}"))?;
        Ok(Some(self.movie_record(&id, &d)))
    }
    fn movie_record(&self, id: &str, d: &Value) -> Meta {
        let id = id.to_string();
        let mut m = Meta::new();
        m.insert("kind".into(), "movie".into());
        let orig = s(&d["name"]).map(|n| strip_year_suffix(&n));
        let tr = self.translation("movies", &id);
        let name = s(&tr["name"])
            .map(|n| strip_year_suffix(&n))
            .or(orig.clone());
        put_original(
            &mut m,
            self.cfg.keep_original,
            "original_title",
            orig,
            name.as_ref(),
        );
        put(&mut m, "title", name);
        put(
            &mut m,
            "description",
            s(&tr["overview"]).or(s(&d["overview"])),
        );
        put(&mut m, "year", s(&d["year"]));
        put(&mut m, "poster_url", s(&d["image"]));
        // the extended record carries the other sources' ids; optional
        if let Ok(x) = self.get(&format!("/movies/{id}/extended")) {
            remote_ids(&mut m, &x);
            put(&mut m, "genre", join_names(&x["genres"]));
        }
        remote_ids(&mut m, d);
        m.remove("tmdb_series_id");
        // a TheTVDB movies record
        m.insert(crate::labels::KEY.into(), "movie".into());
        put(&mut m, "thetvdb_id", Some(id));
        m
    }
}

impl Provider for Tvdb<'_> {
    fn name(&self) -> &'static str {
        "thetvdb"
    }
    fn id_kinds(&self) -> &'static [IdKind] {
        // without a hint a bare TheTVDB number is taken as a series first, as before
        &[IdKind::Tv, IdKind::Movie]
    }
    fn lookup_all(&self, q: &Query) -> Result<(Option<Meta>, Vec<Meta>), String> {
        let mut c = vec![];
        Ok((self.find(q, &mut c)?, c))
    }
}

impl Tvdb<'_> {
    fn find(&self, q: &Query, cands: &mut Vec<Meta>) -> Result<Option<Meta>, String> {
        // a user-supplied number: TheTVDB keeps movies and series apart, so ask both
        if let Some(x) = q
            .thetvdb
            .as_deref()
            .filter(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))
        {
            let (k, d) = lookup_id_kinds("TheTVDB", x, &kinds_to_try(q, self.id_kinds()), |k| {
                self.get(&format!(
                    "/{}/{x}",
                    if k == IdKind::Tv { "series" } else { "movies" }
                ))
            })?;
            return match k {
                IdKind::Movie => Ok(Some(self.movie_record(x, &d))),
                IdKind::Tv => self.series_record(q, d),
            };
        }
        if let Some(slug) = q
            .thetvdb
            .as_deref()
            .and_then(|x| x.split("/movies/").nth(1))
        {
            let slug = slug.split(['/', '?', '#']).next().unwrap_or("");
            let d = self
                .get(&format!("/movies/slug/{}", enc(slug)))
                .map_err(|e| {
                    if is_not_found(&e) {
                        format!("{ID_NOT_FOUND}: TheTVDB has no movie {slug} (HTTP 404); a given id is not replaced by a title search")
                    } else {
                        e
                    }
                })?;
            let Some(id) = s(&d["id"]) else {
                return Ok(None);
            };
            return Ok(Some(self.movie_record(&id, &d)));
        }
        // Movies, and files whose kind is not known to be TV: search TheTVDB movies by title.
        if q.kind.as_deref() == Some("movie") || !q.is_tv() {
            return self.movie(q, cands);
        }
        let series = match q.thetvdb.as_deref() {
            Some(x) if x.contains("/series/") => {
                let slug = x
                    .split("/series/")
                    .nth(1)
                    .unwrap_or("")
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("");
                self.get(&format!("/series/slug/{}", enc(slug)))?
            }
            _ if !q.title.is_empty() && !q.has_tvdb_id() => {
                let yr = q
                    .year
                    .as_ref()
                    .map(|y| format!("&year={}", enc(y)))
                    .unwrap_or_default();
                let r = self.get(&format!("/search?type=series&query={}{yr}", enc(&q.title)))?;
                cands.extend(crate::candidates::tvdb(&r, true));
                let Some(id) = self.best(&r, q) else {
                    return Ok(None);
                };
                self.get(&format!("/series/{id}"))?
            }
            _ => return Ok(None),
        };
        self.series_record(q, series)
    }
    fn series_record(&self, q: &Query, series: Value) -> Result<Option<Meta>, String> {
        let Some(id) = s(&series["id"]) else {
            return Ok(None);
        };
        let mut m = Meta::new();
        m.insert("kind".into(), "episode".into());
        // `name` is the original-language name (may carry a " (YYYY)" disambiguator); `year` can be off,
        // so the year comes from firstAired.
        let orig = s(&series["name"]).map(|n| strip_year_suffix(&n));
        let tr = self.translation("series", &id);
        let name = s(&tr["name"])
            .map(|n| strip_year_suffix(&n))
            .or(orig.clone());
        put_original(
            &mut m,
            self.cfg.keep_original,
            "original_show",
            orig.clone(),
            name.as_ref(),
        );
        put_original(
            &mut m,
            self.cfg.keep_original,
            "original_title",
            orig,
            name.as_ref(),
        );
        put(&mut m, "show", name.clone());
        put(&mut m, "title", name);
        put(
            &mut m,
            "year",
            s(&series["firstAired"])
                .map(|d| d.chars().take(4).collect())
                .or(s(&series["year"])),
        );
        put(
            &mut m,
            "description",
            s(&tr["overview"]).or(s(&series["overview"])),
        );
        let img = |u: Option<String>| match self.cfg.poster_size.as_str() {
            "thumbnail" => u.map(|u| match u.rfind('.') {
                Some(i) if !u[i..].contains('/') => format!("{}_t{}", &u[..i], &u[i..]),
                _ => u,
            }),
            _ => u,
        };
        put(&mut m, "poster_url", img(s(&series["image"])));
        // extended record: season posters + background (fanart) artwork; optional
        if let Ok(x) = self.get(&format!(
            "/series/{}/extended",
            s(&series["id"]).unwrap_or_default()
        )) {
            if let Some(se) = q.season {
                let ss = x["seasons"].as_array().cloned().unwrap_or_default();
                let hit = ss.iter().find(|v| {
                    v["number"].as_u64() == Some(se as u64)
                        && v["type"]["type"].as_str().is_none_or(|t| t == "official")
                });
                put(
                    &mut m,
                    "season_poster_url",
                    img(hit.and_then(|v| s(&v["image"]))),
                );
            }
            let art = x["artworks"].as_array().cloned().unwrap_or_default();
            let bg: Vec<_> = art
                .iter()
                .filter(|a| a["type"].as_u64() == Some(3))
                .collect();
            let pick = bg
                .iter()
                .find(|a| a["language"].as_str() == Some(self.cfg.image_language.as_str()))
                .or_else(|| bg.iter().find(|a| a["language"].is_null()))
                .or(bg.first());
            put(
                &mut m,
                "backdrop_url",
                img(pick.and_then(|a| s(&a["image"]))),
            );
            put(&mut m, "genre", join_names(&x["genres"]));
        }
        put(&mut m, "thetvdb_id", Some(id.clone()));
        put(&mut m, "thetvdb_series_id", Some(id.clone()));
        // a TheTVDB series record
        m.insert(crate::labels::KEY.into(), "series".into());
        remote_ids(&mut m, &series);
        if let (Some(se), Some(ep)) = (q.season, q.episode) {
            m.insert("season".into(), se.to_string());
            m.insert("episode".into(), ep.to_string());
            let r = self.get(&format!(
                "/series/{id}/episodes/default?page=0&season={se}&episodeNumber={ep}"
            ));
            let e = r.map(|r| r["episodes"][0].clone()).unwrap_or(Value::Null);
            if e.is_null() {
                m.insert(
                    WARNING.into(),
                    format!("no S{se:02}E{ep:02} in TheTVDB (default order); series data only"),
                );
                return Ok(Some(m));
            }
            let tr = s(&e["id"]).map_or(Value::Null, |eid| self.translation("episodes", &eid));
            // the episode list may already be translated; ask for the original language explicitly
            let ol = s(&series["originalLanguage"])
                .filter(|l| self.cfg.keep_original && *l != self.cfg.language);
            let otr = match (ol, s(&e["id"])) {
                (Some(l), Some(eid)) => self.translation_in("episodes", &eid, &l),
                _ => Value::Null,
            };
            let orig = s(&otr["name"]).or(s(&e["name"]));
            let name = s(&tr["name"]).or(s(&e["name"]));
            put_original(
                &mut m,
                self.cfg.keep_original,
                "original_episode_title",
                orig,
                name.as_ref(),
            );
            put(&mut m, "episode_title", name);
            put(
                &mut m,
                "description",
                s(&tr["overview"]).or(s(&e["overview"])),
            );
            put(&mut m, "date", s(&e["aired"]));
            put(&mut m, "thetvdb_episode_id", s(&e["id"]));
            put(&mut m, "still_url", s(&e["image"]));
        }
        Ok(Some(m))
    }
}
