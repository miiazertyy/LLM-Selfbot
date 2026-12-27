//! What is left with each provider, asked of the provider itself (app/utils/whatsleft.py). OpenRouter, DeepSeek and ElevenLabs
//! have a page for it that an ordinary key may read. The others only say it with an answer, so each model that is used is asked
//! for one word, at most every five minutes. Those answers are not counted as requests: they were not the app doing anything.
use crate::{clock, http::{Body, Got, Trouble, ask}, models, paths::Paths, providers::{self, Known, Provider, TABLES}, py, reply::Answer, usage};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{sync::{Mutex, Semaphore}, task::{JoinHandle, spawn_blocking}};

const EVERY: f64 = 300.0;
const MODELS: usize = 4;
const WAIT: Duration = Duration::from_secs(12);

/// Only one asking at a time, however many pages want it.
static LAST: Mutex<(f64, Value)> = Mutex::const_new((0.0, Value::Null));
static AT_ONCE: Semaphore = Semaphore::const_new(12);

pub async fn left(p: &Paths, again: bool) -> Answer {
    let mut last = LAST.lock().await;
    if again || clock::now() - last.0 > EVERY {
        let k = models::known(p).await?;
        // Side by side, and answered in the order of the list. This computer has no limits to ask about.
        let each: Vec<(Provider, JoinHandle<Value>)> = k.all.iter().filter(|w| w.id != "local" && !k.keys(w).is_empty()).map(|w| (w.clone(), tokio::spawn(one(p.clone(), k.clone(), w.clone())))).collect();
        let mut all = Vec::with_capacity(each.len());
        for (_, a) in each { if let Ok(v) = a.await { all.push(v) } }
        *last = (clock::now(), all.into());
    }
    Ok(json!({ "providers": last.1, "at": last.0 }).into())
}

async fn one(p: Paths, k: Arc<Known>, who: Provider) -> Value {
    let mut out = json!({ "id": who.id, "at": clock::now(), "keys": k.keys(&who).len(), "plan": "", "money": null, "meters": [], "models": [], "why": "", "link": TABLES["consoles"].get(&who.id).cloned().unwrap_or("".into()) });
    let got = match who.id.as_str() {
        // These tell an ordinary key nothing, and their answers carry no limits, so nothing is spent finding that out.
        id if TABLES["silent"].get(id).is_some() => Ok(json!({ "why": TABLES["silent"][id] })),
        "openrouter" | "deepseek" | "elevenlabs" => account(&k, &who).await,
        _ => answers(&p, &k, &who).await,
    };
    match got {
        Ok(more) => for (key, v) in more.as_object().into_iter().flatten() { out[key] = v.clone() },
        Err(why) => out["why"] = why.into(),
    }
    out
}

/// Its own page about the account.
async fn account(k: &Known, who: &Provider) -> Result<Value, String> {
    let key = k.keys(who).into_iter().next().unwrap_or_default();
    let (url, header) = match who.id.as_str() {
        "openrouter" => (format!("{}/key", k.base_url(who)), ("Authorization".into(), format!("Bearer {key}"))),
        "deepseek" => ("https://api.deepseek.com/user/balance".into(), ("Authorization".into(), format!("Bearer {key}"))),
        _ => (format!("{}/user/subscription", k.base_url(who)), ("xi-api-key".into(), key)),
    };
    let away = |e: Trouble| format!("Could not reach {} ({}).", who.name, e.name());
    let a = ask(&url, &[header], None, WAIT).await.map_err(away)?;
    if a.status >= 300 { return Err(if matches!(a.status, 401 | 403) { "The key was refused.".into() } else { format!("{} said {}.", who.name, a.status) }) }
    let d = a.json().map_err(away)?;
    Ok(match who.id.as_str() {
        "openrouter" => {
            let (d, free) = (&d["data"], &d["data"]["free_model_daily_requests"]);
            let n = |k: &str| if py::truthy(&free[k]) { free[k].clone() } else { 0.into() };
            let mut out = json!({ "plan": if py::truthy(&d["is_free_tier"]) { "Free" } else { "" }, "money": { "currency": "USD", "left": d["limit_remaining"], "limit": d["limit"], "today": d["usage_daily"], "month": d["usage_monthly"], "used": d["usage"] } });
            if py::truthy(free) { out["meters"] = json!([{ "what": "free-requests", "window": "day", "limit": n("limit"), "remaining": n("remaining"), "keys": 1, "reset_at": null }]) }
            out
        }
        "deepseek" => {
            let there = py::truthy(&d["is_available"]);
            let Some(b) = d["balance_infos"].get(0) else { return Ok(json!({ "why": if there { "" } else { "It says there is no balance." } })) };
            let n = |k: &str| b[k].as_f64().or_else(|| b[k].as_str()?.trim().parse().ok());
            json!({ "money": { "currency": b["currency"], "left": n("total_balance"), "granted": n("granted_balance"), "topped_up": n("topped_up_balance") }, "why": if there { "" } else { "It says the balance is too low to answer." } })
        }
        _ => {
            let n = |k: &str| d[k].as_i64().unwrap_or(0);
            let (most, used) = (n("character_limit"), n("character_count"));
            let again = &d["next_character_count_reset_unix"];
            let meters = if most == 0 { json!([]) } else { json!([{ "what": "characters", "window": "month", "limit": most, "remaining": (most - used).max(0), "keys": 1, "reset_at": if py::truthy(again) { again.clone() } else { Value::Null } }]) };
            json!({ "plan": py::capitalize(&py::text_or_empty(&d["tier"]).replace('_', " ")), "meters": meters })
        }
    })
}

/// The models that have been used, those it is set to use, and otherwise the first it lists. Only what can answer: a voice has no
/// answer to give one word of.
async fn to_ask(p: &Paths, k: &Known, who: &Provider) -> Vec<String> {
    let (paths, id) = (p.clone(), who.id.clone());
    let used = spawn_blocking(move || usage::recent(&paths, &id)).await.unwrap_or_default();
    let set = k.replies().into_iter().chain(providers::jobs().flat_map(|j| k.chain(j))).filter(|e| e.provider == who.id).map(|e| e.model);
    let answers = |can: &[String]| can.iter().any(|c| c == "chat");
    let mut out: Vec<String> = Vec::new();
    for m in used.into_iter().chain(set) { if out.len() < MODELS && !out.contains(&m) && answers(&providers::can(who, &m)) { out.push(m) } }
    if out.is_empty() { out.extend(models::list(p, k, who, false).await.models.into_iter().find(|m| answers(&m.can)).map(|m| m.id)) }
    out
}

/// The limits of what it is used for, from an answer for each model and each key.
async fn answers(p: &Paths, k: &Arc<Known>, who: &Provider) -> Result<Value, String> {
    // Groq's keys each have limits of their own, which add up. Every other provider's are kept under one name however many keys
    // it has, so one is asked.
    let all = k.keys(who);
    let mut keys = if who.id == "groq" { k.named_keys(who) } else { Vec::new() };
    if keys.is_empty() { keys.extend(all.into_iter().take(1).map(|x| (if who.id == "groq" { who.env.clone() } else { String::new() }, x))) }
    let names = to_ask(p, k, who).await;
    if names.is_empty() { return Err("It has no model to ask about yet.".into()) }
    let (paths, id, labels) = (p.clone(), who.id.clone(), keys.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>());
    let _ = spawn_blocking(move || usage::drop_other_keys(&paths, &id, &labels.iter().map(String::as_str).collect::<Vec<_>>())).await;
    let mut each = Vec::new();
    for m in &names { for (label, key) in &keys {
        let (p, k, who, m, label, key) = (p.clone(), k.clone(), who.clone(), m.clone(), label.clone(), key.clone());
        each.push(tokio::spawn(async move {
            let _turn = AT_ONCE.acquire().await;
            let a = word(&k, &who, &key, &m).await.ok()?;
            let limits = usage::parse_limits(&who.id, &a.headers);
            if !limits.is_empty() { let _ = spawn_blocking(move || usage::keep_limits(&p, &who.id, &m, &label, &limits)).await; }
            Some(a.status)
        }));
    } }
    let (asked, mut refused, mut trouble) = (each.len(), 0, String::new());
    for a in each {
        match a.await.ok().flatten() {
            None => trouble = format!("Could not reach {}.", who.name),
            Some(401 | 403) => refused += 1,
            Some(402) => trouble = "It says the account is out of credit.".into(),
            Some(500..) => trouble = format!("{} is having trouble.", who.name),
            _ => {}
        }
    }
    let (paths, id) = (p.clone(), who.id.clone());
    let held = spawn_blocking(move || usage::limits_of(&paths, &id)).await.unwrap_or_default();
    let rows: Vec<Value> = names.iter().filter_map(|m| held.get(m).filter(|l| py::truthy(l)).map(|l| json!({ "model": m, "limits": l }))).collect();
    let mut out = json!({});
    if refused == asked { out["why"] = "The key was refused.".into() } else if !trouble.is_empty() { out["why"] = trouble.into() } else if rows.is_empty() { out["why"] = format!("{} does not say how much is left.", who.name).into() }
    out["models"] = rows.into();
    Ok(out)
}

/// One word of an answer. An error comes with the same headers, so it is an answer too.
async fn word(k: &Known, who: &Provider, key: &str, model: &str) -> Result<Got, Trouble> {
    let url = format!("{}/chat/completions", k.base_url(who));
    let one = |field: &str| ask(url.clone(), k.who(who, key), json!({ "model": model, field: 1, "messages": [{ "role": "user", "content": "hi" }] }));
    let a = one("max_tokens").await?;
    // Some of OpenAI's newest take the limit under another name, and say so.
    if a.status == 400 && a.text().contains("max_completion_tokens") { return one("max_completion_tokens").await }
    return Ok(a);
    async fn ask(url: String, who: Vec<(String, String)>, body: Value) -> Result<Got, Trouble> { crate::http::ask(&url, &who, Some(Body::Json(body.to_string())), WAIT).await }
}
