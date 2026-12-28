//! A search (app/utils/web/search.py): Google in a browser of its own when there is one, then DuckDuckGo, which needs neither a
//! browser nor a key. Brave and Tavily when there is a key for them. bot.web.search_with says which comes first.
use super::{Online, browser::Tab, page};
use crate::{accounts::real, clock, env, html::{self, Bit}, http::{self, Body}, paths::{Paths, write_whole}, py};
use reqwest::Url;
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};

pub const ENGINES: [(&str, &str); 4] = [("google", "Google"), ("duckduckgo", "DuckDuckGo"), ("brave", "Brave"), ("tavily", "Tavily")];
const WAIT: Duration = Duration::from_secs(12);
/// Google after it asked whether this is a robot: left alone so long, twice as long each time in a row, a day at the most.
const REST: f64 = 3600.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found { pub title: String, pub url: String, pub about: String }

impl Found {
    pub fn of(title: &Value, url: &Value, about: &Value) -> Self { Found { title: py::cut(&py::text_or_empty(title), 160).into(), url: py::text_or_empty(url), about: py::cut(&py::one_spaced(&py::text_or_empty(about)), 300).into() } }
}

/// Whether Google is left alone for now. In a file, so that every account knows.
pub fn resting(p: &Paths) -> bool { clock::now() < rest(p)["until"].as_f64().unwrap_or(0.0) }
fn rest(p: &Paths) -> Value { py::read(&p.data.join("web").join("google.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() }
fn keep(p: &Paths, until: f64, times: i64) { let _ = write_whole(&p.data.join("web").join("google.json"), py::json(&json!({ "until": until, "strikes": times }))); }
/// It asked: alone from now on. For how long.
pub fn leave_alone(p: &Paths) -> f64 {
    let times = rest(p)["strikes"].as_i64().unwrap_or(0).clamp(0, 30);
    let secs = (REST * (1u64 << times) as f64).min(86400.0);
    keep(p, clock::now() + secs, times + 1);
    secs
}
fn answered(p: &Paths) { if rest(p)["strikes"].as_i64().unwrap_or(0) != 0 { keep(p, 0.0, 0) } }

/// Who to ask, one after the other: each that can answer at all.
pub fn order(p: &Paths, first: &str, browser: bool) -> Vec<&'static str> {
    let keys = env::read(p);
    let mut all: Vec<_> = ENGINES.iter().map(|(id, _)| *id).collect();
    all.sort_by_key(|id| *id != first);
    all.retain(|id| match *id { "google" => browser && !resting(p), "brave" => real(&keys, "BRAVE_API_KEY").is_some(), "tavily" => real(&keys, "TAVILY_API_KEY").is_some(), _ => true });
    all
}

/// Where one of DuckDuckGo's own links goes: "" for an ad.
fn target(href: &str) -> String {
    let href = href.trim();
    let href = if href.starts_with("//") { format!("https:{href}") } else { href.to_string() };
    match Url::parse(&href) {
        Ok(u) if u.host_str().is_some_and(|h| h.ends_with("duckduckgo.com")) => if u.path().starts_with("/y.js") { String::new() } else { u.query_pairs().find(|(k, v)| k == "uddg" && !v.is_empty()).map_or(String::new(), |(_, v)| v.into_owned()) },
        _ => href,
    }
}

/// What html.duckduckgo.com found, without its ads.
pub fn duck(page: &str) -> Vec<Found> {
    #[derive(Default)]
    struct One { title: String, url: String, about: String, ad: bool }
    let (mut all, mut now, mut depth, mut ad): (Vec<One>, Option<One>, i32, bool) = (Vec::new(), None, 0, false);
    // Which part of it is being read: its title, or what is said of it.
    let mut part = 0;
    html::read(page, |b| match b {
        Bit::Open(tag, with) => {
            let class = html::of(&with, "class");
            if tag == "div" && class.split_whitespace().any(|c| c == "result") || class.contains("result--ad") { ad = class.contains("result--ad") }
            if tag == "a" && class.contains("result__a") {
                all.extend(now.take().filter(|n: &One| !n.url.is_empty()));
                now = Some(One { url: target(html::of(&with, "href")), ad, ..One::default() });
                part = 1;
            } else if class.contains("result__snippet") && now.is_some() { (part, depth) = (2, 1); return }
            if part == 2 { depth += 1 }
        }
        Bit::Close(tag) => if part == 1 && tag == "a" { part = 0 } else if part == 2 { depth -= 1; if depth <= 0 { part = 0 } },
        Bit::Words(w) => if let Some(n) = &mut now { match part { 1 => n.title += &w, 2 => n.about += &w, _ => {} } },
    });
    all.extend(now.filter(|n| !n.url.is_empty()));
    let mut seen = HashSet::new();
    all.into_iter().filter(|n| !n.ad && (n.url.starts_with("http://") || n.url.starts_with("https://")) && seen.insert(n.url.clone()))
        .map(|n| Found { title: py::cut(&py::one_spaced(&n.title), 160).into(), url: n.url, about: py::cut(&py::one_spaced(&n.about), 300).into() }).collect()
}

async fn duckduckgo(q: &str, n: usize) -> Option<Vec<Found>> {
    let mut h = page::headers(page::BROWSER, "");
    h.push(("referer".into(), "https://html.duckduckgo.com/".into()));
    let form = format!("q={}", py::quote(q, "").replace("%20", "+"));
    let got = http::ask("https://html.duckduckgo.com/html/", &h, Some(Body::Raw("application/x-www-form-urlencoded", form.into())), WAIT).await.ok().filter(|a| a.status < 400)?;
    let mut all = duck(&got.text());
    all.truncate(n);
    Some(all)
}

async fn brave(key: &str, q: &str, n: usize) -> Option<Vec<Found>> {
    let h = [("accept".into(), "application/json".into()), ("x-subscription-token".into(), key.into())];
    let got = http::ask(&format!("https://api.search.brave.com/res/v1/web/search?q={}&count={n}", py::quote(q, "").replace("%20", "+")), &h, None, WAIT).await.ok().filter(|a| a.status < 400)?.json().ok()?;
    Some(listed(&got["web"]["results"], "description", n))
}

async fn tavily(key: &str, q: &str, n: usize) -> Option<Vec<Found>> {
    let ask = json!({ "query": q, "max_results": n, "search_depth": "basic" });
    let got = http::ask("https://api.tavily.com/search", &[("authorization".into(), format!("Bearer {key}"))], Some(Body::Json(ask.to_string())), WAIT + Duration::from_secs(8)).await.ok().filter(|a| a.status < 400)?.json().ok()?;
    Some(listed(&got["results"], "content", n))
}

fn listed(all: &Value, about: &str, n: usize) -> Vec<Found> { all.as_array().into_iter().flatten().filter(|i| py::truthy(&i["url"])).map(|i| Found::of(&i["title"], &i["url"], &i[about])).take(n).collect() }

impl Online {
    /// What is found, and by whom: nothing, by nobody, when none of them could answer.
    pub async fn search(&self, first: &str, q: &str, n: usize, tab: Option<&Tab>) -> (Vec<Found>, &'static str) {
        let p = &self.ai.paths;
        let keys = env::read(p);
        for who in order(p, first, tab.is_some()) {
            let all = match who {
                "google" => match tab.expect("a browser").google(q, n).await {
                    Ok(all) => Some(all),
                    Err(true) => {
                        let hours = leave_alone(p) / 3600.0;
                        self.ai.logs().add("web", &format!("Google asked if it is a robot: searching elsewhere for the next {}", if hours >= 2.0 { format!("{hours:.0} hours") } else { "hour".into() }), None);
                        None
                    }
                    Err(false) => None,
                },
                "brave" => brave(&real(&keys, "BRAVE_API_KEY").unwrap_or_default(), q, n).await,
                "tavily" => tavily(&real(&keys, "TAVILY_API_KEY").unwrap_or_default(), q, n).await,
                _ => duckduckgo(q, n).await,
            };
            if let Some(all) = all.filter(|a| !a.is_empty()) {
                if who == "google" { answered(p) }
                return (all, who)
            }
        }
        (Vec::new(), "")
    }
}
