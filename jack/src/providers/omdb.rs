//! OMDB metadata provider.
use super::*;

/// OMDb (https://www.omdbapi.com): ratings, rated, awards, plot, poster.
pub struct Omdb<'a> {
    pub cfg: OmdbCfg,
    pub http: &'a dyn Http,
}

impl Provider for Omdb<'_> {
    fn name(&self) -> &'static str {
        "omdb"
    }
    /// Title search (`s=`) lists several hits. A known imdb id still looks up that one work.
    fn lookup_all(&self, q: &Query) -> Result<(Option<Meta>, Vec<Meta>), String> {
        let one = self.lookup(q)?;
        if q.title.is_empty() {
            return Ok((one, vec![]));
        }
        if self.cfg.api_key.is_empty() {
            return Ok((one, vec![]));
        }
        let url = format!(
            "{}?apikey={}&s={}&type={}",
            self.cfg.base_url,
            enc(&self.cfg.api_key),
            enc(&strip_year_suffix(&strip_country_suffix(&q.title))),
            if q.is_tv() { "series" } else { "movie" }
        );
        let d = match self.http.get(&url, &[]) {
            Ok(d) => d,
            Err(_) => return Ok((one, vec![])),
        };
        let mut cands = Vec::new();
        for x in d["Search"].as_array().into_iter().flatten() {
            let mut m = Meta::new();
            put(&mut m, "title", s(&x["Title"]));
            put(
                &mut m,
                "year",
                s(&x["Year"]).map(|y| y.chars().take(4).collect()),
            );
            put(&mut m, "imdb_id", s(&x["imdbID"]));
            m.insert(
                "kind".into(),
                if q.is_tv() { "show" } else { "movie" }.into(),
            );
            cands.push(m);
        }
        Ok((one, cands))
    }
    fn lookup(&self, q: &Query) -> Result<Option<Meta>, String> {
        if self.cfg.api_key.is_empty() {
            return Err("no api key ([providers.omdb] api_key or --omdb-key); skipped".into());
        }
        let mut url = format!(
            "{}?apikey={}&plot={}",
            self.cfg.base_url,
            enc(&self.cfg.api_key),
            enc(&self.cfg.plot)
        );
        match q.imdb.as_deref().and_then(imdb_id) {
            Some(i) => url += &format!("&i={i}"),
            None => {
                url += &format!(
                    "&t={}&type={}",
                    enc(&strip_year_suffix(&strip_country_suffix(&q.title))),
                    if q.is_tv() { "series" } else { "movie" }
                );
                if let Some(y) = &q.year {
                    url += &format!("&y={}", enc(y));
                }
            }
        }
        // never let the key reach an error message
        let d = self
            .http
            .get(&url, &[])
            .map_err(|e| e.replace(&self.cfg.api_key, "****"))?;
        if d["Response"].as_str() == Some("False") {
            return Ok(None);
        }
        let g = |k: &str| s(&d[k]).filter(|v| v != "N/A");
        let mut m = Meta::new();
        put(&mut m, "title", g("Title"));
        put(
            &mut m,
            "year",
            g("Year").map(|y| y.chars().take(4).collect()),
        );
        put(&mut m, "imdb_id", g("imdbID"));
        // OMDb states the type itself (movie, series, episode)
        put(
            &mut m,
            crate::labels::KEY,
            g("Type").map(|t| t.to_lowercase()),
        );
        put(&mut m, "rated", g("Rated"));
        put(&mut m, "genre", g("Genre"));
        put(&mut m, "awards", g("Awards"));
        put(&mut m, "director", g("Director"));
        put(&mut m, "description", g("Plot"));
        put(&mut m, "poster_url", g("Poster"));
        put(&mut m, "rating_imdb", g("imdbRating"));
        put(
            &mut m,
            "rating_imdb_votes",
            g("imdbVotes").map(|v| v.replace(',', "")),
        );
        for r in d["Ratings"].as_array().into_iter().flatten() {
            let k = match r["Source"].as_str() {
                Some("Internet Movie Database") => "rating_imdb",
                Some("Rotten Tomatoes") => "rating_rotten_tomatoes",
                Some("Metacritic") => "rating_metacritic",
                _ => continue,
            };
            put(&mut m, k, s(&r["Value"]).filter(|v| v != "N/A"));
        }
        Ok(Some(m))
    }
}
