//! The Models tab (app/web/routes/models_routes.py): what each provider has, trying a model, the providers and keys someone
//! adds, and which model does which job. This computer's own models are in `local`.
use crate::{clock, config, env::{self, Env}, http::{Body, Trouble, ask}, keys, own::{self, Row}, paths::{Paths, write_whole}, providers::{self, Entry, Known, Provider, TABLES, at_fault, can, refusal}, py, reply::{Answer, Done, No, no}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, hash_map::DefaultHasher}, hash::{Hash, Hasher}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};
use tokio::task::spawn_blocking;

/// Something that reads or writes a disk, away from the threads everything else runs on.
pub async fn aside<T: Send + 'static>(f: impl FnOnce() -> Result<T, No> + Send + 'static) -> Result<T, No> { spawn_blocking(f).await.unwrap_or_else(|e| no(500, e.to_string())) }

pub async fn known(p: &Paths) -> Result<Arc<Known>, No> { let p = p.clone(); aside(move || Known::read(&p).map(Arc::new)).await }

pub fn page(p: &Paths, persona: &str) -> Answer { Ok(Known::of(config::scoped(p, persona)?.1, env::read(p)).page().into()) }

// ── What each one has ──

#[derive(Clone, Debug, PartialEq)]
pub struct Model { pub id: String, pub can: Vec<String> }
#[derive(Clone, Default)]
/// `gone`: ones a provider still names and no longer runs.
pub struct Listed { pub models: Vec<Model>, pub gone: Vec<String>, pub error: String }
impl Listed { pub fn json(&self) -> Value { json!({ "models": self.models.iter().map(|m| json!({ "id": m.id, "capabilities": m.can })).collect::<Vec<_>>(), "error": self.error }) } }
impl Model { fn new(p: &Provider, id: &str) -> Self { Model { id: id.into(), can: can(p, id) } } }

/// When a list was asked for, and what with: another key or another address asks again.
type Kept = (Instant, u64, Listed);
static LISTS: LazyLock<Mutex<HashMap<String, Kept>>> = LazyLock::new(Mutex::default);
const WAIT: Duration = Duration::from_secs(8);
/// What is read of a list of models.
const FIELDS: &[&str] = &["data", "id", "model_id", "can_do_text_to_speech", "owned_by", "context_window", "max_completion_tokens", "active"];

/// Its models, asked for once in a while. A list that could not be had is asked for again much sooner.
pub async fn list(p: &Paths, k: &Known, who: &Provider, again: bool) -> Listed {
    let groq = who.id == "groq";
    let mut h = DefaultHasher::new();
    (&who.base_url, k.keys(who)).hash(&mut h);
    if let Some(o) = &who.own { (format!("{o:?}"), own::headers(&k.env, &who.id).into_iter().collect::<Vec<_>>()).hash(&mut h) }
    let with = h.finish();
    if let Some((at, asked, l)) = LISTS.lock().unwrap_or_else(|e| e.into_inner()).get(&who.id) {
        let keep = match (groq, l.models.is_empty() || groq && !l.error.is_empty()) { (true, false) => 6 * 3600, (true, true) => 120, (false, false) => 3600, _ => 60 };
        if !again && *asked == with && at.elapsed().as_secs() < keep { return l.clone() }
    }
    let mut l = if groq { of_groq(p, k, who).await } else { asked(k, who).await };
    l.models.sort_by(|a, b| a.id.cmp(&b.id));
    LISTS.lock().unwrap_or_else(|e| e.into_inner()).insert(who.id.clone(), (Instant::now(), with, l.clone()));
    l
}

async fn asked(k: &Known, who: &Provider) -> Listed {
    let mut l = Listed { error: "No key set.".into(), ..Listed::default() };
    for key in k.in_order(who) {
        let status;
        (l, status) = with_key(k, who, &key).await;
        if !at_fault(who, &key, status) { break }
    }
    // What it hears and speaks with in its own API is not always in its list of models.
    if !l.models.is_empty() && l.error.is_empty() { for m in speech(who) { if l.models.iter().all(|x| x.id != m.id) { l.models.push(m) } } }
    l
}

/// What this provider hears and speaks with through its own API (app/voice/speech.py).
fn speech(who: &Provider) -> Vec<Model> { TABLES["speech"][&who.id].as_array().into_iter().flatten().map(|m| Model { id: py::text(&m["id"]), can: providers::strings(&m["capabilities"]) }).collect() }

/// The list one key gets, and the status it came back with.
async fn with_key(k: &Known, who: &Provider, key: &str) -> (Listed, u16) {
    let eleven = who.id == "elevenlabs";
    // Hearing and speaking only, each in its own API: what they have is known, there is no list to ask for.
    if !eleven && !who.does("chat") && !who.does("vision") { return (Listed { models: speech(who), ..Listed::default() }, 0) }
    let headers = if eleven { vec![("xi-api-key".into(), key.to_string())] } else { k.who(who, key) };
    let got = ask(&format!("{}/models", k.base_url(who)), &headers, None, WAIT).await;
    let mut l = Listed::default();
    let mut status = 0;
    match got.and_then(|a| if a.status < 300 { a.json_of(FIELDS).map(Ok) } else { Ok(Err(a)) }) {
        Ok(Ok(v)) if eleven => l.models = v.as_array().into_iter().flatten().filter(|m| m.get("can_do_text_to_speech").is_none_or(py::truthy)).filter_map(|m| m["model_id"].as_str()).filter(|m| !m.is_empty())
            .map(|m| Model { id: m.into(), can: vec!["tts".into()] }).collect(),
        // Gemini lists them as "models/gemini-2.5-flash".
        Ok(Ok(v)) => l.models = names(&v).unwrap_or_default().iter().map(|m| Model::new(who, if who.id == "gemini" { m.strip_prefix("models/").unwrap_or(m) } else { m })).collect(),
        Ok(Err(a)) => {
            status = a.status;
            l.error = if eleven { if matches!(status, 401 | 403) { "The key was refused.".into() } else { format!("ElevenLabs said {status}.") } } else { refusal(&who.name, status, &a.text()).0 };
            if status == 403 && l.error.starts_with("This key") { l.error = "The key was refused.".into() }
        }
        Err(e) => l.error = format!("Could not reach {}: {}", who.name, e.name()),
    }
    // Typed in by whoever added it. One that lists none is not in trouble, when these are all there is to list.
    let typed: Vec<&String> = who.own.iter().flat_map(|o| &o.models).filter(|m| l.models.iter().all(|x| x.id != **m)).collect();
    if !typed.is_empty() {
        l.models.extend(typed.into_iter().map(|m| Model::new(who, m)));
        if matches!(status, 404 | 405 | 501) { (l.error, status) = (String::new(), 0) }
    }
    (l, status)
}

/// The names in a list of models, in either of the shapes there are. None: it is no such list.
fn names(v: &Value) -> Option<Vec<String>> { Some(if v.is_object() { &v["data"] } else { v }.as_array()?.iter().filter_map(|m| m["id"].as_str()).filter(|m| !m.is_empty()).map(String::from).collect()) }

/// Groq's, which says more about each. The last list is kept on disk as well: with the network down it still beats an empty one.
async fn of_groq(p: &Paths, k: &Known, who: &Provider) -> Listed {
    let path = p.config("groq_models.json");
    let got = match k.keys(who).first() {
        None => Err("No Groq API key, so the model list cannot be checked.".to_string()),
        Some(key) => match ask(&format!("{}/models", k.base_url(who)), &[("Authorization".into(), format!("Bearer {key}")), ("Content-Type".into(), "application/json".into())], None, WAIT).await {
            Ok(a) if a.status == 200 => a.json_of(FIELDS).map_err(|e| format!("Could not reach Groq: {}", e.name())),
            Ok(a) if a.status == 401 => Err("Groq rejected the API key.".into()),
            Ok(a) => Err(format!("Groq answered {} when asked for its models.", a.status)),
            Err(e) => Err(format!("Could not reach Groq: {}", e.name())),
        },
    };
    let mut error = String::new();
    let mut rows: Vec<Value> = match got { Err(e) => { error = e; Vec::new() } Ok(v) => v["data"].as_array().into_iter().flatten().filter_map(|m| {
        let id = m["id"].as_str().filter(|m| !m.is_empty())?;
        let c = can(who, id);
        let has = |x: &str| c.iter().any(|c| c == x);
        let kind = if has("stt") || has("tts") { "audio" } else { ["moderation", "vision"].into_iter().find(|x| has(x)).unwrap_or("chat") };
        Some(json!({ "id": id, "kind": kind, "capabilities": c, "owned_by": m.get("owned_by").cloned().unwrap_or("".into()), "context_window": m["context_window"], "max_completion_tokens": m["max_completion_tokens"],
            // Groq marks a retired model inactive before removing it entirely.
            "active": m.get("active").is_none_or(py::truthy) }))
    }).collect() };
    rows.sort_by_key(|m| (py::text(&m["kind"]), py::text(&m["id"])));
    let there = !rows.is_empty();
    let rows = spawn_blocking(move || {
        if there { let _ = write_whole(&path, py::json(&json!({ "at": clock::now(), "models": rows }))); return rows }
        py::read(&path).and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["models"].as_array().cloned()).unwrap_or_default()
    }).await.unwrap_or_default();
    let gone = rows.iter().filter(|m| m.get("active").is_some_and(|a| !py::truthy(a))).filter_map(|m| m["id"].as_str()).map(String::from).collect();
    Listed { gone, models: rows.iter().filter(|m| m.get("active").is_none_or(py::truthy)).filter_map(|m| { let id = m["id"].as_str()?; Some(Model { id: id.into(), can: Some(providers::strings(&m["capabilities"])).filter(|c| !c.is_empty()).unwrap_or_else(|| can(who, id)) }) }).collect(), error }
}

pub async fn listed(p: &Paths, id: &str, again: bool) -> Answer {
    let k = known(p).await?;
    let Some(who) = k.get(id) else { return no(404, "unknown provider") };
    Ok(list(p, &k, who, again).await.json().into())
}

// ── Trying one ──

/// One tiny request, to see that a model answers and how fast: with the key a reply would use, and so on to the next the way
/// a reply would.
pub async fn attempt(p: &Paths, id: &str, body: &Value) -> Answer {
    let k = known(p).await?;
    let Some(who) = k.get(id) else { return no(404, "unknown provider") };
    let model = py::text_or_empty(&body["model"]).trim().to_string();
    if model.is_empty() { return no(400, "model required") }
    // The same most a reply is sent with, so a model that passes here passes there too.
    let ask_it = json!({ "model": model, "max_tokens": k.most_tokens(), "messages": [{ "role": "user", "content": "Reply with just the word: ok" }] }).to_string();
    let mut out = json!({ "ok": false, "error": "No key set." });
    for key in k.in_order(who) {
        let began = Instant::now();
        let mut status = 0;
        out = match ask(&format!("{}/chat/completions", k.base_url(who)), &k.who(who, &key), Some(Body::Json(ask_it.clone())), Duration::from_secs(40)).await.and_then(|a| if a.status < 300 { a.json().map(Ok) } else { Ok(Err(a)) }) {
            Ok(Ok(v)) => json!({ "ok": true, "ms": began.elapsed().as_millis() as u64, "reply": v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().chars().take(80).collect::<String>() }),
            Ok(Err(a)) => { status = a.status; let (error, detail) = refusal(&who.name, status, &a.text()); json!({ "ok": false, "error": error, "detail": detail }) }
            Err(Trouble::Slow) => json!({ "ok": false, "error": "No answer in 40 seconds." }),
            Err(e) => json!({ "ok": false, "error": format!("Could not reach it ({}).", e.name()) }),
        };
        if !at_fault(who, &key, status) { break }
    }
    Ok(out.into())
}

// ── Keys, and providers of your own ──

fn told(id: &str) -> Option<Value> { Some(json!({ "what": "providers", "id": id })) }

/// Adds a key to the ones a provider has, or with none at all takes every one of them out.
pub fn set_key(p: &Paths, id: &str, body: &Value) -> Answer {
    let k = Known::read(p)?;
    let Some(who) = k.get(id).filter(|w| !w.env.is_empty()) else { return no(400, "that provider takes no key") };
    let key = py::text_or_empty(&body["key"]).trim().to_string();
    if key.contains(char::is_whitespace) { return no(400, "a key has no spaces in it") }
    let _one = env::hold();
    let mut v = env::read(p);
    let f = who.family();
    let mut all = keys::of_provider(&v, &f);
    if all.contains(&key) { return Ok(json!({ "ok": true, "keys": k.keys(who).len() }).into()) }
    if key.is_empty() { keys::write_provider(&mut v, &f, []) } else if all.is_empty() { v.insert(who.env.clone(), key); } else { all.push(key); keys::write_provider(&mut v, &f, all) }
    if let Err(e) = env::write(p, &v) { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true, "keys": Known::of(k.cfg.clone(), v).keys(who).len() }), Some(json!({ "what": "env", "keys": id }))))
}

const NOT_YOURS: &str = "That provider is not one of yours.";

/// Adds a provider of your own, or changes one (with its id). The address is tried first and put right where it can be; one
/// that does not answer is saved all the same, with what it said, because it may just be off.
pub async fn save_own(p: &Paths, body: Value) -> Answer {
    let k = known(p).await?;
    let mut id = py::text_or_empty(&body["id"]).trim().to_string();
    let old = k.get(&id).filter(|w| w.own.is_some());
    if !id.is_empty() && old.is_none() { return no(404, NOT_YOURS) }
    if id.is_empty() {
        let mine = || k.all.iter().filter(|w| w.own.is_some()).map(|w| w.id.as_str());
        if mine().count() >= own::MOST { return no(400, format!("{} of your own is the most it takes.", own::MOST)) }
        id = own::new_id(&py::text_or_empty(&body["name"]), mine());
    }
    let key = py::text_or_empty(&body["key"]).trim().to_string();
    if key.contains(char::is_whitespace) { return no(400, "A key has no spaces in it.") }
    let bad = |why: String| No(axum::http::StatusCode::BAD_REQUEST, why.into());
    let mut row = own::clean(&body, &id).map_err(bad)?;
    let had = if old.is_some() { own::headers(&k.env, &id) } else { own::Headers::new() };
    // A header sent with no value is one already here: its value never went to the page, so it cannot come back.
    let mut headers = match body["headers"].as_object() {
        Some(sent) => own::clean_headers(sent.iter().map(|(n, v)| (n, if py::truthy(v) { py::text(v) } else { had.get(n).cloned().unwrap_or_default() }))).map_err(bad)?,
        None => had,
    };
    headers.retain(|_, v| !v.is_empty());
    if k.all.iter().any(|w| w.id != id && w.name.to_lowercase() == row.name.to_lowercase()) { return no(400, format!("There is already a provider called {}.", row.name)) }
    let with = if key.is_empty() { old.and_then(|w| k.in_order(w).into_iter().next()).unwrap_or_default() } else { key.clone() };
    let mut who = own::places(&row.base_url).into_iter();
    let found = find(&row, &with, &headers, &mut who).await;
    row.base_url = found.at;
    let typed = row.models.iter().filter(|m| !found.models.contains(m)).count();
    let answer = json!({ "ok": true, "id": id, "base_url": row.base_url, "answered": !found.models.is_empty(), "models": found.models.len() + typed, "error": found.error, "in_the_open": own::in_the_open(&row.base_url) });
    let p = p.clone();
    aside(move || {
        change_env(&p, |v| {
            if !key.is_empty() {
                let f = Provider::from(row.clone()).family();
                let mut all = keys::of_provider(v, &f);
                if !all.contains(&key) { all.push(key); keys::write_provider(v, &f, all) }
            }
            let line = own::headers_line(&row.id);
            if !headers.is_empty() || v.contains_key(&line) { v.insert(line, if headers.is_empty() { String::new() } else { Value::from_iter(headers).to_string() }); }
        })?;
        change_rows(&p, |rows| match rows.iter().position(|r| r["id"] == row.id) { Some(i) => rows[i] = row.json(), None => rows.push(row.json()) })?;
        Ok(Done(answer, told(&row.id)))
    }).await
}

/// Takes one of your own away, its key and headers with it. Whatever used it goes on to the next model.
pub fn remove_own(p: &Paths, id: &str) -> Answer {
    if Known::read(p)?.get(id).is_none_or(|w| w.own.is_none()) { return no(404, NOT_YOURS) }
    let (key, headers) = (own::key_line(id), own::headers_line(id));
    // Left empty rather than taken out, for the accounts that are running (keys.rs).
    change_env(p, |v| for (k, x) in v.iter_mut() { if *k == headers || k.strip_prefix(&key).is_some_and(|r| r.is_empty() || r.starts_with('_')) { x.clear() } })?;
    change_rows(p, |rows| rows.retain(|r| r["id"] != id))?;
    Ok(Done(json!({ "ok": true }), told(id)))
}

fn change_env(p: &Paths, with: impl FnOnce(&mut Env)) -> Result<(), No> {
    let _one = env::hold();
    let mut v = env::read(p);
    with(&mut v);
    env::write(p, &v).or_else(|e| no(500, e.to_string()))
}

fn change_rows(p: &Paths, with: impl FnOnce(&mut Vec<Value>)) -> Result<(), No> {
    config::change(p, |now| {
        let mut new = now.clone();
        let mut rows: Vec<Value> = config::get(now, "bot.providers").and_then(Value::as_array).into_iter().flatten().filter(|r| r.is_object()).cloned().collect();
        with(&mut rows);
        config::put(&mut new, "bot.providers", rows.into(), true).ok();
        Ok((new, Value::Null))
    }).map(|_| ())
}

struct Found { at: String, models: Vec<String>, error: String }

/// Where its API really starts, and what it lists.
async fn find(row: &Row, key: &str, headers: &own::Headers, places: &mut impl Iterator<Item = String>) -> Found {
    let mut who = providers::own_who(row, key);
    who.extend(headers.iter().map(|(k, v)| (k.clone(), v.clone())));
    let mut seen: Vec<(Found, bool)> = Vec::new();
    for at in places {
        let (models, error, api) = match ask(&format!("{at}/models"), &who, None, WAIT).await {
            Ok(a) if a.status < 300 => match a.json_of(FIELDS).map(|v| names(&v)) {
                Ok(Some(m)) if m.is_empty() => (m, "It lists no models.".into(), true),
                Ok(Some(m)) => (m, String::new(), true),
                Ok(None) => (Vec::new(), "What answered there is not a list of models.".into(), false),
                Err(_) => (Vec::new(), "What answered there is a web page, not an API.".into(), false),
            },
            Ok(a) => (Vec::new(), match a.status { 401 | 403 => "It refused the key.".into(), 404 => "It has no list of models there.".into(), 429 => "It is rate limited right now.".into(), s => format!("It answered {s}.") }, matches!(a.status, 401 | 403 | 429)),
            Err(e) => (Vec::new(), format!("Could not reach it: {}", e.why().chars().take(120).collect::<String>()), false),
        };
        let done = !models.is_empty();
        seen.push((Found { at, models, error }, api || done));
        if done { return seen.pop().unwrap().0 }
    }
    // None listed any. One that asked for a key, or said it has none to list, is at least an API; a 404 is not.
    let best = seen.iter().position(|s| s.1).unwrap_or(0);
    seen.swap_remove(best).0
}

// ── Which does what ──

/// What the page sent for a job, looked over. None: nothing was picked there.
fn picked(k: &Known, raw: &Value, job: &str) -> Result<Option<Entry>, No> {
    if !raw.is_object() { return Ok(None) }
    let s = |key: &str| py::text_or_empty(&raw[key]).trim().to_string();
    let e = Entry { provider: s("provider"), model: s("model"), voice: (job == "tts" && py::truthy(&raw["voice"])).then(|| s("voice")) };
    if e.provider.is_empty() && e.model.is_empty() { return Ok(None) }
    let Some(who) = k.get(&e.provider).filter(|_| !e.model.is_empty()) else { return no(400, format!("{}: pick a provider and a model", if job.is_empty() { "reply" } else { job })) };
    if !who.does(if job.is_empty() { "chat" } else { providers::spec(job, "needs") }) { return no(400, format!("{} cannot do that job through this app", who.name)) }
    Ok(Some(e))
}

fn all_picked<'a>(k: &Known, raw: impl Iterator<Item = &'a Value>, job: &str) -> Result<Vec<Entry>, No> {
    let mut out: Vec<Entry> = Vec::new();
    for r in raw { if let Some(e) = picked(k, r, job)? && !out.iter().any(|o| o.same(&e)) { out.push(e) } }
    Ok(out)
}

/// Saves which model does which job, for everyone or as one persona's own. It is in bot.models, and in the older settings as
/// well, so that everything that still reads those agrees with it.
pub fn save_plan(p: &Paths, persona: &str, body: &Value) -> Answer {
    let (persona, cfg) = config::scoped(p, persona)?;
    let k = Known::of(cfg, env::read(p));
    let Some(raw) = body["replies"].as_array() else { return no(400, "replies: a list of models") };
    let replies = all_picked(&k, raw.iter(), "")?;
    // None at all is allowed: Groq's models, as before anything was picked.
    if !raw.is_empty() && replies.is_empty() { return no(400, "at least one model has to write replies") }
    let mut chains: Vec<(&String, Vec<Entry>)> = Vec::new();
    for j in providers::jobs() {
        let Some(raw) = body.get(j) else { continue };
        chains.push((j, all_picked(&k, raw.as_array().map_or(std::slice::from_ref(raw), Vec::as_slice).iter().filter(|x| py::truthy(x)), j)?));
    }
    // What of it may be a persona's own. The address of the server on this computer and the like are everyone's.
    let mut keys: Vec<String> = ["bot.models", "bot.groq_models", "bot.local", "bot.tts.voice"].map(String::from).to_vec();
    keys.extend(providers::jobs().map(|j| providers::spec(j, "groq_key")).filter(|k| !k.is_empty()).map(|k| format!("bot.{k}")));
    config::change_for(p, &persona, &keys, |cfg| {
        let table = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
        let mut models: Map<String, Value> = table(config::get(cfg, "bot.models"));
        let mut local = table(config::get(cfg, "bot.local"));
        let mut set = |k: &str, v: Value| { config::put(cfg, k, v, true).ok(); };
        let on = |id: &str| replies.iter().filter(|e| e.provider == id).map(|e| e.model.as_str()).collect::<Vec<_>>();
        if replies.is_empty() { models.shift_remove("replies"); } else { models.insert("replies".into(), replies.iter().map(Entry::json).collect()); }
        if !on("groq").is_empty() { set("bot.groq_models", on("groq").into()) }
        local.insert("enabled".into(), (!on("local").is_empty()).into());
        if let Some(m) = on("local").first() { local.insert("model".into(), (*m).into()); }
        for (j, chain) in &chains {
            let first = chain.first();
            match &chain[..] { [] => { models.shift_remove(*j); } [e] => { models.insert(j.to_string(), e.json()); } all => { models.insert(j.to_string(), all.iter().map(Entry::json).collect()); } }
            let (groq, here) = (first.filter(|e| e.provider == "groq"), first.filter(|e| e.provider == "local"));
            let (old, key) = (providers::spec(j, "groq_key"), providers::spec(j, "local_key"));
            if let Some(e) = groq.filter(|_| !old.is_empty()) { set(&format!("bot.{old}"), e.model.as_str().into()) }
            if !key.is_empty() { local.insert(key.into(), here.map_or("", |e| &e.model).into()); }
            if *j == "tts" {
                local.insert("tts_voice".into(), here.and_then(|e| e.voice.as_deref()).unwrap_or("").into());
                if let Some(v) = groq.and_then(|e| e.voice.as_deref()).filter(|v| !v.is_empty()) { set("bot.tts.voice", v.into()) }
            }
        }
        // vision_model says it now.
        local.insert("vision".into(), false.into());
        set("bot.local", local.into());
        set("bot.models", models.into());
        // A setting with no name, which picking Groq for the web used to leave behind.
        if let Some(bot) = cfg.get_mut("bot").and_then(Value::as_object_mut) { bot.shift_remove(""); }
    })?;
    let plan = Known::of(config::scoped(p, &persona)?.1, env::read(p)).plan();
    Ok(Done(json!({ "ok": true, "plan": plan }), Some(json!({ "what": "config", "key": "bot.models", "persona": persona }))))
}
