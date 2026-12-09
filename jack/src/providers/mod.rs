//! Metadata providers (TMDB, TheTVDB) behind a common trait; HTTP behind a trait for testing.
mod omdb;
mod tmdb;
mod tvdb;
pub use omdb::Omdb;
pub use tmdb::{Tmdb, WARNING};
pub use tvdb::Tvdb;

use crate::meta::Meta;
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// HTTP access behind a trait so tests can answer without the network.
/// `Send + Sync`: sources are queried on scoped threads, sharing one client.
pub trait Http: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, String)]) -> Result<Value, String>;
    fn post(&self, url: &str, body: &Value) -> Result<Value, String>;
}

thread_local! {
    /// Deadline for the source being queried on this thread ([providers] source_timeout_secs).
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Runs `f` with a per-source deadline on this thread; restores the previous one after.
pub fn with_deadline<T>(budget: Option<Duration>, f: impl FnOnce() -> T) -> T {
    let prev = DEADLINE.with(|d| d.get());
    DEADLINE.with(|d| d.set(budget.map(|b| Instant::now() + b)));
    let out = f();
    DEADLINE.with(|d| d.set(prev));
    out
}

/// Time left before this thread's source deadline. `Err` once it has passed.
fn time_left() -> Result<Option<Duration>, String> {
    match DEADLINE.with(|d| d.get()) {
        None => Ok(None),
        Some(end) => {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                Err("timed out (source timeout)".into())
            } else {
                Ok(Some(left))
            }
        }
    }
}

pub struct Ureq;

/// One shared HTTP agent; HTTP error statuses come back as responses so their body can be reported.
fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// Turns a response into JSON, or a one-line error naming the URL without its query (keys stay out).
fn read_json(
    url: &str,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, String> {
    let u = url.split('?').next().unwrap_or(url);
    let mut response = response.map_err(|e| format!("{u}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.body_mut().read_to_string().unwrap_or_default();
        return Err(format!(
            "{u}: HTTP {} {}",
            status.as_u16(),
            body.chars().take(200).collect::<String>()
        ));
    }
    response.body_mut().read_json().map_err(|e| e.to_string())
}

impl Http for Ureq {
    fn get(&self, url: &str, headers: &[(&str, String)]) -> Result<Value, String> {
        let left = time_left()?;
        let mut r = agent().get(url);
        for (k, v) in headers {
            r = r.header(*k, v);
        }
        let r = match left {
            Some(t) => r.config().timeout_global(Some(t)).build(),
            None => r,
        };
        read_json(url, r.call())
    }
    fn post(&self, url: &str, body: &Value) -> Result<Value, String> {
        let left = time_left()?;
        let r = agent().post(url);
        let r = match left {
            Some(t) => r.config().timeout_global(Some(t)).build(),
            None => r,
        };
        read_json(url, r.send_json(body))
    }
}

/// Caches successful responses for one run, keyed by URL (and request body for POST).
/// Sources often ask for the same record twice (a lookup, then a candidate's details).
pub struct CachedHttp<'a> {
    inner: &'a dyn Http,
    cache: Mutex<std::collections::HashMap<String, Value>>,
}

impl<'a> CachedHttp<'a> {
    pub fn new(inner: &'a dyn Http) -> Self {
        CachedHttp {
            inner,
            cache: Mutex::new(std::collections::HashMap::new()),
        }
    }
    fn cached(
        &self,
        key: String,
        fetch: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, String> {
        if let Some(v) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Ok(v.clone());
        }
        let v = fetch()?;
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, v.clone());
        Ok(v)
    }
}

impl Http for CachedHttp<'_> {
    fn get(&self, url: &str, headers: &[(&str, String)]) -> Result<Value, String> {
        let key = format!("GET {url} {headers:?}");
        self.cached(key, || self.inner.get(url, headers))
    }
    fn post(&self, url: &str, body: &Value) -> Result<Value, String> {
        let key = format!("POST {url} {body}");
        self.cached(key, || self.inner.post(url, body))
    }
}

/// What we know about a file before lookup.
#[derive(Debug, Default, Clone)]
pub struct Query {
    pub title: String,
    pub year: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub imdb: Option<String>,
    pub tmdb: Option<String>,
    pub thetvdb: Option<String>,
    pub wikidata: Option<String>,
    pub wikipedia: Option<String>,
    /// TVmaze show id (from a picked candidate). Looked up by id, never searched by title.
    pub tvmaze: Option<String>,
    /// iTunes track or collection id (from a picked candidate).
    pub itunes: Option<String>,
    /// Episode title guessed from the filename (text after SxxExx), a last-resort fallback.
    pub episode_title: Option<String>,
    /// Forced type: Some("tv") / Some("movie"); None = guess.
    pub kind: Option<String>,
}

impl Query {
    pub fn is_tv(&self) -> bool {
        if let Some(k) = &self.kind {
            return k == "tv";
        }
        self.season.is_some()
            || self.tvmaze.is_some()
            || self.tmdb.as_deref().is_some_and(|t| t.contains("/tv/"))
            || self
                .thetvdb
                .as_deref()
                .is_some_and(|t| t.contains("/series/"))
    }
    /// A TheTVDB id or URL was given: TheTVDB looks that up and never searches by title.
    pub fn has_tvdb_id(&self) -> bool {
        self.thetvdb.as_deref().is_some_and(|x| !x.is_empty())
    }
    /// A kind the user or the filename made clear (forced type, or a season/episode).
    pub fn kind_hint(&self) -> Option<IdKind> {
        match self.kind.as_deref() {
            Some("tv") => Some(IdKind::Tv),
            Some("movie") => Some(IdKind::Movie),
            _ if self.season.is_some() || self.episode.is_some() => Some(IdKind::Tv),
            _ if self
                .thetvdb
                .as_deref()
                .is_some_and(|t| t.contains("/movies/")) =>
            {
                Some(IdKind::Movie)
            }
            _ => None,
        }
    }
}

/// The kinds of record a source keeps under separate lookups (TMDB `/movie` and `/tv`,
/// TheTVDB `/movies` and `/series`). Each source lists the kinds it has in its definition
/// ([`Provider::id_kinds`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdKind {
    Movie,
    Tv,
}

impl IdKind {
    pub fn word(self) -> &'static str {
        match self {
            IdKind::Movie => "a movie",
            IdKind::Tv => "a TV series",
        }
    }
}

/// Start of the error when a user-supplied id is missing under every kind its source has.
/// `fetch` stops on it: a given id anchors identity and is never swapped for a title search.
pub const ID_NOT_FOUND: &str = "id not found";

/// True when a source error means the record does not exist (HTTP 404).
pub fn is_not_found(e: &str) -> bool {
    e.contains("HTTP 404")
}

/// The kinds to try for a user-supplied id: a forced type alone; otherwise the hinted kind
/// first, then every other kind the source has.
pub fn kinds_to_try(q: &Query, supported: &[IdKind]) -> Vec<IdKind> {
    if let Some(k) = q.kind.as_deref().and_then(|k| match k {
        "tv" => Some(IdKind::Tv),
        "movie" => Some(IdKind::Movie),
        _ => None,
    }) {
        return supported.iter().copied().filter(|x| *x == k).collect();
    }
    let mut v: Vec<IdKind> = supported.to_vec();
    if let Some(h) = q.kind_hint() {
        v.sort_by_key(|k| *k != h);
    }
    v
}

/// Looks a user-supplied id up under each kind in `kinds`, in order, moving on only when a
/// kind answers 404. The first record found wins. A clear [`ID_NOT_FOUND`] error comes back
/// only when every kind is a 404; any other error is returned as it is.
pub fn lookup_id_kinds<T>(
    source: &str,
    id: &str,
    kinds: &[IdKind],
    mut fetch: impl FnMut(IdKind) -> Result<T, String>,
) -> Result<(IdKind, T), String> {
    let mut hits: Vec<(IdKind, T)> = vec![];
    for &k in kinds {
        match fetch(k) {
            Ok(v) => {
                hits.push((k, v));
                break;
            }
            Err(e) if is_not_found(&e) => {}
            Err(e) => return Err(e),
        }
    }
    match hits.pop() {
        Some(x) => Ok(x),
        None => {
            let list: Vec<&str> = kinds.iter().map(|k| k.word()).collect();
            Err(format!(
                "{ID_NOT_FOUND}: {source} has no id {id} as {} (HTTP 404 for each); a given id is not replaced by a title search",
                list.join(" or ")
            ))
        }
    }
}

pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    fn lookup(&self, q: &Query) -> Result<Option<Meta>, String> {
        self.lookup_all(q).map(|(m, _)| m)
    }
    /// The answer plus every hit its search returned (same single call; empty without a search).
    fn lookup_all(&self, q: &Query) -> Result<(Option<Meta>, Vec<Meta>), String> {
        Ok((self.lookup(q)?, vec![]))
    }
    /// False: this provider does not cover this kind of query (e.g. TV-only for a movie); skipped silently.
    fn handles(&self, _q: &Query) -> bool {
        true
    }
    /// The kinds this source looks ids up under separately (empty: one lookup for every kind).
    /// A user-supplied id is tried under each before it counts as not found.
    fn id_kinds(&self) -> &'static [IdKind] {
        &[]
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct TmdbCfg {
    pub read_token: String,
    pub api_key: String,
    /// Env vars read when read_token / api_key are both empty.
    pub read_token_env: String,
    pub api_key_env: String,
    pub base_url: String,
    pub image_base: String,
    /// TMDB image size segment, e.g. "w780" or "original" (empty: none).
    pub poster_size: String,
    pub backdrop_size: String,
    pub still_size: String,
    /// Preferred language for landscape art (ISO 639-1, e.g. "en"); null-language art is the fallback.
    pub image_language: String,
    pub language: String,
    /// Filled from [providers] keep_original.
    #[serde(skip)]
    pub keep_original: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct TvdbCfg {
    /// Preferred language for background art (ISO 639-2, e.g. "eng"); untagged is the fallback.
    pub image_language: String,
    /// "full" or "thumbnail" (TheTVDB's "_t" variant).
    pub poster_size: String,
    pub api_key: String,
    /// Env var read when api_key is empty (e.g. THETVDB_API_KEY).
    pub api_key_env: String,
    pub pin: String,
    pub base_url: String,
    /// Translation language (ISO 639-2, e.g. "eng"); empty: from [providers] language via language_codes.
    pub language: String,
    #[serde(skip)]
    pub keep_original: bool,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct OmdbCfg {
    pub api_key: String,
    /// Env var read when api_key is empty.
    pub api_key_env: String,
    pub base_url: String,
    /// "short" or "full".
    pub plot: String,
}

/// No Debug on the provider configs: they hold keys. This one prints only the order.
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct ProvidersCfg {
    pub order: Vec<String>,
    /// Seconds allowed for one source's lookups in total (all its requests share the budget).
    /// 0 = no limit. Sources are queried concurrently, so a run waits for the slowest source.
    pub source_timeout_secs: u64,
    /// Per-source overrides of `source_timeout_secs`, e.g. `wikidata = 20`.
    pub source_timeouts: std::collections::BTreeMap<String, u64>,
    /// Primary display language (ISO 639-1, e.g. "en").
    pub language: String,
    /// Also keep original-language names (original_title / original_show / original_episode_title).
    pub keep_original: bool,
    /// ISO 639-1 -> ISO 639-2 (TheTVDB translations).
    pub language_codes: std::collections::BTreeMap<String, String>,
    /// Append " (year)" to TV show names.
    pub tv_show_year: bool,
    /// Append "Original title: ..." to the description.
    pub original_in_description: bool,
    /// Genres from all providers: "lower", "title" or "asis"; joined with genre_separator.
    pub genre_case: String,
    pub genre_separator: String,
    /// Normalized genre (lowercase, '-'/'_' as spaces) -> the name to use, e.g. "sci fi" = "science fiction".
    pub genre_aliases: std::collections::BTreeMap<String, String>,
    pub tmdb: TmdbCfg,
    pub thetvdb: TvdbCfg,
    pub omdb: OmdbCfg,
    pub wikidata: crate::sources::wikidata::WikidataCfg,
    pub wikipedia: crate::sources::wikipedia::WikipediaCfg,
    pub tvmaze: crate::sources::tvmaze::TvmazeCfg,
    pub itunes: crate::sources::itunes::ItunesCfg,
    pub youtube: crate::sources::youtube::YoutubeCfg,
}

impl std::fmt::Debug for ProvidersCfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvidersCfg")
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}

/// "a, b" from `[{"name": "a"}, {"name": "b"}]`.
fn join_names(v: &Value) -> Option<String> {
    let n: Vec<String> = v.as_array()?.iter().filter_map(|g| s(&g["name"])).collect();
    (!n.is_empty()).then(|| n.join(", "))
}

/// "Science-Fiction" -> "science fiction": the form genres are compared in.
pub fn genre_key(g: &str) -> String {
    g.to_lowercase()
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// All genres (comma lists) merged: deduped case-insensitively, cased, sorted, joined.
pub fn merge_genres<'a>(
    lists: impl Iterator<Item = &'a str>,
    case: &str,
    sep: &str,
    aliases: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let mut out: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    // an alias may name several genres: "sci fi & fantasy" = "science fiction, fantasy"
    let names: Vec<String> = lists
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|g| !g.is_empty() && *g != "N/A")
        .flat_map(|g| match aliases.get(&genre_key(g)) {
            Some(a) => a.split(',').map(|x| x.trim().to_string()).collect(),
            None => vec![g.to_string()],
        })
        .collect();
    for g in names.iter().map(String::as_str) {
        let key = genre_key(g);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let g = match case {
            "lower" => g.to_lowercase(),
            "title" => g
                .split(' ')
                .map(|w| {
                    let mut c = w.chars();
                    c.next().map_or(String::new(), |f| {
                        f.to_uppercase()
                            .chain(c.flat_map(char::to_lowercase))
                            .collect()
                    })
                })
                .collect::<Vec<_>>()
                .join(" "),
            _ => g.to_string(),
        };
        if !out.iter().any(|o| o.to_lowercase() == g.to_lowercase()) {
            out.push(g);
        }
    }
    out.sort_by_key(|g| g.to_lowercase());
    (!out.is_empty()).then(|| out.join(sep))
}

pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) fn s(v: &Value) -> Option<String> {
    match v {
        Value::String(x) if !x.is_empty() => Some(x.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// rating_<src> (0-10) and rating_<src>_votes; 0 votes means unrated.
pub(crate) fn put_rating(m: &mut Meta, src: &str, avg: &Value, votes: &Value) {
    if avg.as_f64().is_some_and(|a| a > 0.0) && votes.as_u64() != Some(0) {
        put(m, &format!("rating_{src}"), s(avg));
        put(m, &format!("rating_{src}_votes"), s(votes));
    }
}

pub(crate) fn put(m: &mut Meta, k: &str, v: Option<String>) {
    if let Some(v) = v {
        m.insert(k.into(), v);
    }
}

/// IMDb / TMDB ids carried on a TheTVDB record, so the other sources can be asked about the same work.
fn remote_ids(m: &mut Meta, v: &Value) {
    let Some(ids) = v.get("remoteIds").and_then(|x| x.as_array()) else {
        return;
    };
    for r in ids {
        let src = s(&r["sourceName"]).unwrap_or_default().to_ascii_lowercase();
        let id = s(&r["id"]);
        if src.contains("imdb") {
            put(m, "imdb_id", id);
        } else if src.contains("tmdb") || src.contains("themoviedb") {
            let series = id.clone();
            put(m, "tmdb_id", id);
            put(m, "tmdb_series_id", series);
        }
    }
}

/// First run of digits after `marker` (or anywhere if marker is empty).
fn digits_after(x: &str, marker: &str) -> Option<String> {
    let i = if marker.is_empty() {
        0
    } else {
        x.find(marker)? + marker.len()
    };
    let d: String = x[i..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    (!d.is_empty()).then_some(d)
}

/// "The Office (US)" -> "The Office": a 2-3 letter uppercase country tag in parentheses.
pub fn strip_country_suffix(n: &str) -> String {
    let t = n.trim_end();
    if let Some(i) = t.rfind(" (") {
        let tag = &t[i + 2..t.len().saturating_sub(1)];
        if t.ends_with(')')
            && (2..=3).contains(&tag.len())
            && tag.chars().all(|c| c.is_ascii_uppercase())
        {
            return t[..i].to_string();
        }
    }
    t.to_string()
}

/// TheTVDB disambiguates duplicate names with a trailing " (YYYY)"; strip it.
pub fn strip_year_suffix(n: &str) -> String {
    let t = n.trim_end();
    match t.strip_suffix(')').and_then(|x| x.rsplit_once(" (")) {
        Some((head, y)) if y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()) => {
            head.trim_end().to_string()
        }
        _ => t.to_string(),
    }
}

fn norm(x: &str) -> String {
    strip_year_suffix(x)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Strips a size segment ("/original", "/w780", "/h632") and trailing slashes; true if changed.
pub fn normalize_image_base(b: &str) -> (String, bool) {
    let t = b.trim_end_matches('/');
    let t = match t.rsplit_once('/') {
        Some((head, seg))
            if seg == "original"
                || (seg.len() > 1
                    && seg[1..].chars().all(|c| c.is_ascii_digit())
                    && matches!(&seg[..1], "w" | "h")) =>
        {
            head
        }
        _ => t,
    };
    (t.to_string(), t != b)
}

/// Original-language name, when kept and different from the display name.
fn put_original(m: &mut Meta, keep: bool, key: &str, orig: Option<String>, shown: Option<&String>) {
    if keep {
        put(m, key, orig.filter(|o| Some(o) != shown));
    }
}

pub fn imdb_id(x: &str) -> Option<String> {
    digits_after(x, "tt").map(|d| format!("tt{d}"))
}

#[cfg(test)]
pub mod fake;
#[cfg(test)]
mod tests;
