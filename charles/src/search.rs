//! Charles's search method.
//!
//! Default (configurable): use a configured local SearXNG when it answers, otherwise open the
//! user's own browser. Only loopback SearXNG URLs are contacted, so this module does not phone
//! home. Planning and running are separate: a dry run plans and does not open anything.

use crate::config::Config;
use std::time::Duration;

/// Which way a search would go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Query the local SearXNG at this base URL.
    Searxng { base: String },
    /// Open the user's own browser. `url` is set only when `browser_search_url` is configured.
    Browser { url: Option<String> },
}

/// A planned search. Nothing has been opened yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub query: String,
    pub route: Route,
    /// Why this route was chosen.
    pub why: String,
}

/// Answers whether a local SearXNG is up. Tests supply a fake so they never use the network.
pub trait Instance {
    fn answers(&self, base: &str, timeout: Duration) -> bool;
}

/// Real probe: HTTP GET of the base URL, loopback only.
pub struct HttpInstance;

impl Instance for HttpInstance {
    fn answers(&self, base: &str, timeout: Duration) -> bool {
        if !is_loopback(base) {
            return false;
        }
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .new_agent();
        agent.get(base).call().is_ok()
    }
}

/// True when the URL's host is loopback.
pub fn is_loopback(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next().unwrap_or("")
    } else {
        host.split(':').next().unwrap_or(host)
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Percent-encode a query for a URL.
pub fn encode_query(q: &str) -> String {
    let mut out = String::new();
    for b in q.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Decide the route. Does not open a browser or send a search.
pub fn plan(cfg: &Config, query: &str, instance: &dyn Instance) -> Result<Plan, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("give a search query".into());
    }
    let prefer = cfg.search.prefer.trim();
    if prefer != "searxng" && prefer != "browser" {
        return Err(format!(
            "unknown search.prefer {prefer} (use searxng or browser)"
        ));
    }
    let timeout = Duration::from_millis(cfg.search.timeout_ms);
    let base = cfg.search.searxng_url.trim();
    if prefer == "searxng" && !base.is_empty() {
        if !is_loopback(base) {
            return Ok(browser_plan(
                cfg,
                query,
                "configured SearXNG URL is not local, so it was not contacted",
            ));
        }
        if instance.answers(base, timeout) {
            return Ok(Plan {
                query: query.to_string(),
                route: Route::Searxng {
                    base: base.trim_end_matches('/').to_string(),
                },
                why: "local SearXNG answered".into(),
            });
        }
        return Ok(browser_plan(cfg, query, "local SearXNG did not answer"));
    }
    let why = if prefer == "browser" {
        "search.prefer is browser"
    } else {
        "no local SearXNG is configured"
    };
    Ok(browser_plan(cfg, query, why))
}

fn browser_plan(cfg: &Config, query: &str, why: &str) -> Plan {
    let template = cfg.search.browser_search_url.trim();
    let url = if template.is_empty() {
        None
    } else {
        Some(template.replace("{query}", &encode_query(query)))
    };
    Plan {
        query: query.to_string(),
        route: Route::Browser { url },
        why: why.to_string(),
    }
}

/// Human report of a plan.
pub fn describe(plan: &Plan, dry_run: bool) -> String {
    let head = if dry_run { "dry run: " } else { "" };
    match &plan.route {
        Route::Searxng { base } => format!(
            "{head}search {:?} via local SearXNG at {base}/search?q={}\n  ({})\n",
            plan.query,
            encode_query(&plan.query),
            plan.why
        ),
        Route::Browser { url: Some(url) } => format!(
            "{head}search {:?} by opening the user's browser at {url}\n  ({})\n",
            plan.query, plan.why
        ),
        Route::Browser { url: None } => format!(
            "{head}search {:?} by opening the user's browser (no search engine chosen; set search.browser_search_url)\n  ({})\n",
            plan.query, plan.why
        ),
    }
}

/// Opens a URL in the user's browser, or starts the browser with no URL.
pub trait Browser {
    fn open(&self, url: Option<&str>) -> Result<(), String>;
}

/// The platform opener: `open` on macOS, `xdg-open` elsewhere.
pub struct SystemBrowser;

impl Browser for SystemBrowser {
    fn open(&self, url: Option<&str>) -> Result<(), String> {
        let bin = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let mut cmd = std::process::Command::new(bin);
        if let Some(u) = url {
            cmd.arg(u);
        }
        let status = cmd
            .status()
            .map_err(|_| format!("cannot start {bin} to open the browser"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{bin} could not open the browser"))
        }
    }
}

/// Carry out a plan. `dry_run` only describes it.
pub fn execute(
    plan: &Plan,
    dry_run: bool,
    browser: &dyn Browser,
    request_timeout: Duration,
) -> Result<String, String> {
    if dry_run {
        return Ok(describe(plan, true));
    }
    match &plan.route {
        Route::Searxng { base } => {
            let url = format!("{base}/search?q={}&format=json", encode_query(&plan.query));
            let agent = ureq::Agent::config_builder()
                .timeout_global(Some(request_timeout))
                .build()
                .new_agent();
            let mut resp = agent
                .get(&url)
                .call()
                .map_err(|e| format!("local SearXNG: {e}"))?;
            let body = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("local SearXNG body: {e}"))?;
            Ok(format_searxng_results(&plan.query, &body))
        }
        Route::Browser { url } => {
            browser.open(url.as_deref())?;
            Ok(describe(plan, false))
        }
    }
}

/// Pull result titles and URLs out of a SearXNG JSON body. Unknown shapes are reported, not guessed.
pub fn format_searxng_results(query: &str, body: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return format!("search {query:?}: local SearXNG did not return JSON\n");
    };
    let Some(results) = v.get("results").and_then(|r| r.as_array()) else {
        return format!("search {query:?}: local SearXNG JSON has no results list\n");
    };
    let mut out = format!(
        "search {query:?}: {} result(s) from local SearXNG\n",
        results.len()
    );
    for (i, r) in results.iter().take(10).enumerate() {
        let title = r
            .get("title")
            .and_then(|t| t.as_str())
            .unwrap_or("(no title)");
        let url = r.get("url").and_then(|t| t.as_str()).unwrap_or("");
        out.push_str(&format!("{}. {title}\n   {url}\n", i + 1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    struct Fake(bool);
    impl Instance for Fake {
        fn answers(&self, _base: &str, _timeout: Duration) -> bool {
            self.0
        }
    }

    fn cfg() -> Config {
        Config::load(None).unwrap()
    }

    #[test]
    fn local_searxng_that_answers_is_chosen() {
        let mut c = cfg();
        c.search.searxng_url = "http://127.0.0.1:8888".into();
        let p = plan(&c, "mountain film", &Fake(true)).unwrap();
        assert_eq!(
            p.route,
            Route::Searxng {
                base: "http://127.0.0.1:8888".into()
            }
        );
    }

    #[test]
    fn silent_or_missing_searxng_falls_back_to_the_browser() {
        let mut c = cfg();
        c.search.searxng_url = "http://localhost:8888".into();
        let p = plan(&c, "q", &Fake(false)).unwrap();
        assert!(matches!(p.route, Route::Browser { .. }));
        let c = cfg();
        let p = plan(&c, "q", &Fake(true)).unwrap();
        assert!(matches!(p.route, Route::Browser { .. }));
        assert!(p.why.contains("no local SearXNG"));
    }

    #[test]
    fn a_remote_searxng_url_is_not_contacted() {
        let mut c = cfg();
        c.search.searxng_url = "https://search.example.com".into();
        let p = plan(&c, "q", &Fake(true)).unwrap();
        assert!(matches!(p.route, Route::Browser { .. }));
        assert!(p.why.contains("not local"));
        assert!(!is_loopback("https://search.example.com"));
        assert!(is_loopback("http://[::1]:8080/"));
    }

    struct BrowserLog(std::cell::RefCell<Vec<Option<String>>>);
    impl Browser for BrowserLog {
        fn open(&self, url: Option<&str>) -> Result<(), String> {
            self.0.borrow_mut().push(url.map(str::to_string));
            Ok(())
        }
    }

    #[test]
    fn dry_run_does_not_open_the_browser() {
        let p = Plan {
            query: "q".into(),
            route: Route::Browser { url: None },
            why: "test".into(),
        };
        let log = BrowserLog(std::cell::RefCell::new(Vec::new()));
        let text = execute(&p, true, &log, Duration::from_secs(15)).unwrap();
        assert!(text.starts_with("dry run:"));
        assert!(log.0.borrow().is_empty());
    }

    #[test]
    fn searxng_json_lists_titles() {
        let body = r#"{"results":[{"title":"One","url":"https://example.test/1"}]}"#;
        let text = format_searxng_results("q", body);
        assert!(text.contains("1. One"));
        assert!(text.contains("https://example.test/1"));
    }

    #[test]
    fn browser_template_gets_the_encoded_query() {
        let mut c = cfg();
        c.search.prefer = "browser".into();
        c.search.browser_search_url = "https://example.test/?q={query}".into();
        let p = plan(&c, "a b", &Fake(false)).unwrap();
        assert_eq!(
            p.route,
            Route::Browser {
                url: Some("https://example.test/?q=a+b".into())
            }
        );
    }
}
