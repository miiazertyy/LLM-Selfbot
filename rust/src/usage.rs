//! What each model has been used for, and what is left of its limits (app/utils/usage.py). No provider lets an ordinary key ask
//! how much it has used, so the app counts each answer itself; what is left comes from the headers of the answers.
use crate::{clock, db::{self, Db}, paths::Paths, reply};
use indexmap::IndexMap;
use regex_lite::Regex;
use reqwest::header::HeaderMap;
use serde_json::{Map, Value, json};
use std::{sync::{LazyLock, Mutex}, time::Duration};

/// The day it is where this computer is.
fn day(at: f64) -> String { chrono::DateTime::from_timestamp_millis((at * 1000.0) as i64).unwrap_or_default().with_timezone(&chrono::Local).format("%Y-%m-%d").to_string() }

fn ready(d: &Db) {
    d.run("CREATE TABLE IF NOT EXISTS model_usage (day TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, job TEXT NOT NULL, requests INTEGER NOT NULL DEFAULT 0, errors INTEGER NOT NULL DEFAULT 0,
        limited INTEGER NOT NULL DEFAULT 0, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0, reasoning_tokens INTEGER NOT NULL DEFAULT 0, ms INTEGER NOT NULL DEFAULT 0,
        last_at REAL NOT NULL DEFAULT 0, PRIMARY KEY (day, provider, model, job))", ());
    d.run("CREATE TABLE IF NOT EXISTS model_limits (provider TEXT NOT NULL, model TEXT NOT NULL, key TEXT NOT NULL, data TEXT NOT NULL, at REAL NOT NULL, PRIMARY KEY (provider, model, key))", ());
}

/// An answer that came back, to be counted.
pub struct Answer { provider: String, model: String, job: String, status: u16, ms: i64, used: [i64; 3], limits: Vec<Value>, key: String, at: f64 }

impl Answer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(provider: &str, model: &str, job: &str, status: u16, took: Duration, h: &HeaderMap, said: Option<&Value>, key: String) -> Self {
        // One shape for chats, another for everything newer.
        let u = said.map_or(&Value::Null, |v| &v["usage"]);
        let n = |a: &Value, b: &Value| [a, b].iter().filter_map(|v| v.as_f64()).find(|n| *n != 0.0).unwrap_or(0.0) as i64;
        let used = [n(&u["prompt_tokens"], &u["input_tokens"]), n(&u["completion_tokens"], &u["output_tokens"]), n(&u["completion_tokens_details"]["reasoning_tokens"], &u["output_tokens_details"]["reasoning_tokens"])];
        Answer { provider: provider.into(), model: model.into(), job: job.into(), status, ms: took.as_millis() as i64, used, limits: parse_limits(provider, h), key, at: clock::now() }
    }
    fn ok(&self) -> bool { (200..300).contains(&self.status) }

    /// For the pages: the model's row lights up.
    pub fn event(&self) -> Value {
        let mut v = json!({ "provider": self.provider, "model": self.model, "job": self.job, "ok": self.ok(), "limited": self.status == 429, "in": self.used[0], "out": self.used[1], "ms": self.ms, "at": self.at });
        if !self.limits.is_empty() { v["limits"] = self.limits.clone().into() }
        v
    }
}

const KEEP_DAYS: f64 = 90.0;

/// Added to the day's counts, and the latest limits kept: written down once, together.
pub fn save(p: &Paths, a: &Answer) {
    static CLEANED: Mutex<String> = Mutex::new(String::new());
    let (today, limited, d) = (day(a.at), a.status == 429, db::open(p));
    let count = || d.try_run("INSERT INTO model_usage (day, provider, model, job, requests, errors, limited, input_tokens, output_tokens, reasoning_tokens, ms, last_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(day, provider, model, job) DO UPDATE SET requests = requests + excluded.requests, errors = errors + excluded.errors, limited = limited + excluded.limited, input_tokens = input_tokens + excluded.input_tokens,
        output_tokens = output_tokens + excluded.output_tokens, reasoning_tokens = reasoning_tokens + excluded.reasoning_tokens, ms = ms + excluded.ms, last_at = MAX(last_at, excluded.last_at)",
        (&today, &a.provider, &a.model, &a.job, a.ok(), !a.ok() && !limited, limited, a.used[0], a.used[1], a.used[2], if a.ok() { a.ms } else { 0 }, a.at));
    d.run("BEGIN IMMEDIATE", ());
    // The tables come with the first answer there ever was, or with a backup from before them.
    if count().is_err() { ready(&d); let _ = count(); }
    if !a.limits.is_empty() { put_limits(&d, &a.provider, &a.model, &a.key, &a.limits, a.at) }
    let mut cleaned = CLEANED.lock().unwrap_or_else(|e| e.into_inner());
    if *cleaned != today { d.run("DELETE FROM model_usage WHERE day < ?", [day(a.at - KEEP_DAYS * 86400.0)]); *cleaned = today }
    d.run("COMMIT", ());
}

struct Used { last: f64, jobs: Map<String, Value>, today: [i64; 7], days: Vec<[i64; 2]>, limits: Vec<Vec<Value>> }

/// Every model used in the last `days` days: today's counts, a bar for each day, what each job used, and the latest limits.
pub fn summary(p: &Paths, days: i64) -> reply::Answer {
    let (n, now) = (days.clamp(1, 60), clock::now());
    let span: Vec<String> = (0..n).rev().map(|i| day(now - i as f64 * 86400.0)).collect();
    let today = day(now);
    let d = db::open(p);
    let mut all: IndexMap<(String, String), Used> = IndexMap::new();
    let rows = d.rows("SELECT day, provider, model, job, requests, errors, limited, input_tokens, output_tokens, reasoning_tokens, ms, last_at FROM model_usage WHERE day >= ?", [&span[0]], |r| {
        let mut n = [0i64; 7];
        for (i, n) in n.iter_mut().enumerate() { *n = r.get(i + 4)? }
        Ok((r.get::<_, String>(0)?, (r.get::<_, String>(1)?, r.get::<_, String>(2)?), r.get::<_, String>(3)?, n, r.get::<_, Option<f64>>(11)?.unwrap_or(0.0)))
    });
    for (on, who, job, n, last) in rows {
        let m = all.entry(who).or_insert_with(|| Used { last: 0.0, jobs: Map::new(), today: [0; 7], days: vec![[0; 2]; span.len()], limits: Vec::new() });
        m.last = m.last.max(last);
        if let Some(i) = span.iter().position(|s| *s == on) { m.days[i][0] += n[0]; m.days[i][1] += n[3] + n[4] }
        if on == today {
            for (t, n) in m.today.iter_mut().zip(n) { *t += n }
            let had = m.jobs.get(&job).and_then(Value::as_i64).unwrap_or(0);
            m.jobs.insert(job, (had + n[0]).into());
        }
    }
    for (who, data) in d.rows("SELECT provider, model, data FROM model_limits", (), |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?))) {
        if let (Some(m), Some(l)) = (all.get_mut(&who), limits(&data)) { m.limits.push(l) }
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by(|(_, a), (_, b)| b.today[0].cmp(&a.today[0]).then(b.last.total_cmp(&a.last)));
    let models: Vec<Value> = all.into_iter().map(|((provider, model), m)| {
        let [requests, errors, limited, tin, tout, reasoning, ms] = m.today;
        json!({ "provider": provider, "model": model, "last_at": m.last, "jobs": m.jobs, "today": { "requests": requests, "errors": errors, "limited": limited, "in": tin, "out": tout, "reasoning": reasoning, "ms": ms },
            "days": span.iter().zip(&m.days).map(|(d, [n, t])| json!({ "day": d, "requests": n, "tokens": t })).collect::<Vec<_>>(), "limits": merged(&m.limits, now) })
    }).collect();
    Ok(json!({ "models": models, "today": today, "days": span }).into())
}

fn limits(data: &str) -> Option<Vec<Value>> { serde_json::from_str::<Value>(data).ok().map(|v| v.as_array().cloned().unwrap_or_default()) }

/// One gauge for each limit, adding up every key's: the app moves to the next key when one runs out, so together they are what
/// is left. A key whose time has started over since it last answered counts as full again.
fn merged(keys: &[Vec<Value>], now: f64) -> Value {
    struct Gauge { what: Value, window: Value, limit: i64, left: i64, keys: u32, reset: Option<f64> }
    let mut all: Vec<Gauge> = Vec::new();
    for l in keys.iter().flatten() {
        let n = |k: &str| l[k].as_f64().map(|n| n as i64);
        let i = all.iter().position(|g| g.what == l["what"] && g.window == l["window"]).unwrap_or_else(|| { all.push(Gauge { what: l["what"].clone(), window: l["window"].clone(), limit: 0, left: 0, keys: 0, reset: None }); all.len() - 1 });
        let g = &mut all[i];
        let (limit, mut left, mut reset) = (n("limit"), n("remaining"), l["reset_at"].as_f64().filter(|r| *r != 0.0));
        if limit.is_some() && reset.is_some_and(|r| r <= now) { (left, reset) = (limit, None) }
        g.limit += limit.unwrap_or(0);
        g.left += left.unwrap_or(0);
        if let Some(r) = reset && g.reset.is_none_or(|had| r < had) { g.reset = Some(r) }
        g.keys += 1;
    }
    all.retain(|g| g.limit > 0);
    all.sort_by_key(|g| (["day", "month", "hour", "minute", "second"].iter().position(|w| g.window == *w).unwrap_or(9), g.what != "requests"));
    all.iter().map(|g| json!({ "what": g.what, "window": g.window, "limit": g.limit, "remaining": g.left, "keys": g.keys, "reset_at": g.reset })).collect()
}

/// What an answer said about its limits, kept without counting it as a request.
pub fn keep_limits(p: &Paths, provider: &str, model: &str, key: &str, limits: &[Value]) {
    let d = db::open(p);
    ready(&d);
    put_limits(&d, provider, model, key, limits, clock::now());
}

fn put_limits(d: &Db, provider: &str, model: &str, key: &str, limits: &[Value], at: f64) {
    d.run("INSERT OR REPLACE INTO model_limits (provider, model, key, data, at) VALUES (?, ?, ?, ?, ?)", (provider, model, key, Value::from(limits).to_string(), at));
}

/// Forgets the limits kept under keys that are not set any more: added up with the rest, they would count a key that is gone.
pub fn drop_other_keys(p: &Paths, provider: &str, keys: &[&str]) {
    let marks = if keys.is_empty() { "''".into() } else { vec!["?"; keys.len()].join(",") };
    db::open(p).run(&format!("DELETE FROM model_limits WHERE provider = ? AND key NOT IN ({marks})"), rusqlite::params_from_iter(std::iter::once(&provider).chain(keys)));
}

/// A provider's limits by model, however long ago each was last used.
pub fn limits_of(p: &Paths, provider: &str) -> IndexMap<String, Value> {
    let mut held: IndexMap<String, Vec<Vec<Value>>> = IndexMap::new();
    for (m, data) in db::open(p).rows("SELECT model, data FROM model_limits WHERE provider = ?", [provider], |r| Ok((r.get(0)?, r.get::<_, String>(1)?))) { if let Some(l) = limits(&data) { held.entry(m).or_default().push(l) } }
    held.into_iter().map(|(m, l)| (m, merged(&l, clock::now()))).collect()
}

/// The models a provider has answered with in the last week, the most used first.
pub fn recent(p: &Paths, provider: &str) -> Vec<String> {
    db::open(p).rows("SELECT model, SUM(requests) AS n FROM model_usage WHERE provider = ? AND day >= ? GROUP BY model ORDER BY n DESC", (provider, day(clock::now() - 7.0 * 86400.0)), |r| r.get::<_, String>(0)).into_iter().filter(|m| !m.is_empty() && m != "?").collect()
}

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(PLAIN, r"^x-ratelimit-(limit|remaining|reset)-(requests|tokens)(?:-(minute|hour|day|month))?$");
re!(ANTHROPIC, r"^anthropic-ratelimit-(requests|tokens|input-tokens|output-tokens)-(limit|remaining|reset)$");
re!(BY_SIZE, r"^x-ratelimitbysize-(limit|remaining|reset)-(minute|hour|day|month)$");
re!(A_SECOND, r"^x-(ratelimit|tokenlimit)-(limit|remaining|reset)$");
re!(PIECE, r"(\d+(?:\.\d+)?)(ms|h|m|s)");

/// Every limit the headers of an answer describe. Each provider has names of its own for them.
pub fn parse_limits(provider: &str, h: &HeaderMap) -> Vec<Value> {
    let (now, mut found) = (clock::now(), Vec::<Map<String, Value>>::new());
    for (name, value) in h {
        let (n, value) = (name.as_str(), value.to_str().unwrap_or("").trim());
        let (field, what, window) = if let Some(m) = PLAIN.captures(n) {
            // These don't say how long they are for: Groq's requests are for a day, everything else for a minute.
            (m[1].to_string(), m[2].to_string(), m.get(3).map_or(if provider == "groq" && &m[2] == "requests" { "day" } else { "minute" }, |w| w.as_str()).to_string())
        } else if let Some(m) = ANTHROPIC.captures(n) { (m[2].into(), m[1].into(), "minute".into()) }
          else if let Some(m) = BY_SIZE.captures(n) { (m[1].into(), "tokens".into(), m[2].into()) }
          else if let Some(m) = A_SECOND.captures(n) { (m[2].into(), if &m[1] == "ratelimit" { "requests" } else { "tokens" }.into(), "second".into()) }
          else { continue };
        let i = found.iter().position(|f| f["what"] == what && f["window"] == window).unwrap_or_else(|| { found.push(Map::from_iter([("what".into(), what.into()), ("window".into(), window.into())])); found.len() - 1 });
        if field == "reset" { if let Some(s) = seconds(value) { found[i].insert("reset_at".into(), (((now + s) * 10.0).round_ties_even() / 10.0).into()); } }
        else if let Ok(n) = value.parse::<f64>() && n.is_finite() { found[i].insert(field, (n as i64).into()); }
    }
    found.into_iter().filter(|f| f.contains_key("limit") || f.contains_key("remaining")).map(Value::Object).collect()
}

/// Seconds from now, from "2m59.56s", "450ms", "1h2m", a plain number, or a time.
fn seconds(t: &str) -> Option<f64> {
    if let Ok(n) = t.parse::<f64>() { return n.is_finite().then_some(n.max(0.0)) }
    let (mut whole, mut sum) = (0, 0.0);
    for m in PIECE.captures_iter(t) { whole += m[0].len(); sum += m[1].parse::<f64>().ok()? * match &m[2] { "ms" => 0.001, "s" => 1.0, "m" => 60.0, _ => 3600.0 } }
    if whole > 0 && whole == t.replace(' ', "").len() { return Some(sum) }
    let at = chrono::DateTime::parse_from_rfc3339(t).ok()?;
    Some((at.timestamp_millis() as f64 / 1000.0 - clock::now()).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn said(provider: &str, h: &[(&'static str, &str)]) -> Vec<Value> { parse_limits(provider, &h.iter().map(|(k, v)| (reqwest::header::HeaderName::from_static(k), v.parse().unwrap())).collect()) }
    #[test]
    fn how_long() {
        for (t, s) in [("2m59.56s", 179.56), ("450ms", 0.45), ("1h2m", 3720.0), ("7", 7.0), ("-3", 0.0), ("2020-01-01T00:00:00Z", 0.0)] { assert!((seconds(t).unwrap() - s).abs() < 1e-6, "{t}") }
        for t in ["", "soon", "2m left"] { assert!(seconds(t).is_none(), "{t}") }
    }
    #[test]
    fn each_provider_s_names() {
        assert_eq!(said("groq", &[("x-ratelimit-limit-requests", "10"), ("x-ratelimit-remaining-requests", "9.0"), ("x-ratelimit-limit-tokens", "x"), ("x-ratelimit-reset-tokens", "1s")]), [json!({ "what": "requests", "window": "day", "limit": 10, "remaining": 9 })]);
        assert_eq!(said("openai", &[("x-ratelimit-limit-requests", "10")])[0]["window"], "minute");
        assert_eq!(said("x", &[("anthropic-ratelimit-input-tokens-limit", "5"), ("x-ratelimitbysize-remaining-month", "6"), ("x-tokenlimit-remaining", "7"), ("x-ratelimit-limit-tokens-hour", "8")]).iter().map(|l| format!("{} {}", l["what"], l["window"])).collect::<Vec<_>>(),
            [r#""input-tokens" "minute""#, r#""tokens" "month""#, r#""tokens" "second""#, r#""tokens" "hour""#]);
    }
    #[test]
    fn added_up() {
        let a = json!({ "what": "tokens", "window": "minute", "limit": 100, "remaining": 3, "reset_at": 5.0 });
        let b = json!({ "what": "tokens", "window": "minute", "limit": 100, "remaining": 40, "reset_at": 50.0 });
        let c = json!({ "what": "requests", "window": "minute", "limit": 7 });
        assert_eq!(merged(&[vec![a, c], vec![b], vec![json!({ "what": "x", "remaining": 4 })]], 10.0), json!([
            { "what": "requests", "window": "minute", "limit": 7, "remaining": 0, "keys": 1, "reset_at": null }, { "what": "tokens", "window": "minute", "limit": 200, "remaining": 140, "keys": 2, "reset_at": 50.0 }]));
    }
}
