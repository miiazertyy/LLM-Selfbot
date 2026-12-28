//! A model that will not load, or that this computer has no room for, and what is done about it.
//!
//! The usual way to end up with one: a repo on Hugging Face holds the model in several sizes beside helper files, and asked for by
//! its name alone it can hand over a helper as if it were the model. Every reply then fails the same way. Such a file is replaced by
//! the model itself in the best size there is room for, and every setting that named it names that one. With no room for any size of
//! it, that is said, with something smaller to switch to. One too big for the memory is not touched: it is said, and offered.
//!
//! A reply that finds a model won't load is written in an account's process (app/utils/localfix.py), which leaves a note.
use super::{Here, gguf::{self, Helper}, hub::{self, Alt, Fail}, lock, machine::{gb, nap, need}, pulls::machine_for_ollama, servers::{Gets, ollama, root}};
use crate::{clock, config, http::{self, Body}, models::aside, paths::Paths, personas, providers::wont_load, py, reply::{Done, No}};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::PathBuf, sync::{Arc, Mutex}, time::{Duration, SystemTime}};

/// How long a model that would not load is left alone: it won't a minute later either.
const REST: f64 = 600.0;
/// The settings of the server on this computer that name a model, and the job each is for.
const NAMES: [(&str, &str); 4] = [("model", "replies"), ("vision_model", "vision"), ("stt_model", "stt"), ("tts_model", "tts")];

/// Where it is with one, for the page: "" (nothing), "checking", "fixing" (the model itself is on its way), "fixed", or "stuck",
/// with why.
#[derive(Clone, Default)]
struct State { model: String, state: &'static str, why: String, to: String, at: f64, alt: Option<Alt> }

#[derive(Default)]
pub struct Fix { now: Mutex<State>, busy: Arc<tokio::sync::Mutex<()>> }

/// How far off a model is that this computer has no room to run at speed.
pub struct Big { size: i64, pub need: i64, pub room: i64 }

impl Big {
    pub fn why(&self) -> String { format!("it needs about {} of memory and this computer can give a model about {}, so it runs from the disk and a reply takes minutes", gb(self.need), gb(self.room)) }
    pub fn briefly(&self) -> String { format!("it needs about {} of memory, and this computer can give a model about {}", gb(self.need), gb(self.room)) }
}

/// What fits instead, for the log.
fn offer(alt: &Option<Alt>) -> String {
    let Some(a) = alt else { return String::new() };
    let who = if a.by.is_empty() { "A smaller one by the same maker".to_string() } else { format!("A smaller copy of it by {}", a.by) };
    format!(" {who} fits: {} ({}, {}). Switch to it on This computer, in Settings, Models.", a.label, a.tag, gb(a.size))
}

fn settings(n: usize) -> String { format!("{n} setting{}", if n == 1 { "" } else { "s" }) }

impl Here {
    pub fn fix_status(&self) -> Value { let s = lock(&self.fix.now); json!({ "model": s.model, "state": s.state, "why": s.why, "to": s.to, "at": s.at, "alt": s.alt.as_ref().map(Alt::json) }) }

    fn at(&self, state: &'static str, model: &str, why: impl Into<String>, to: &str, alt: Option<Alt>) { *lock(&self.fix.now) = State { model: model.into(), state, why: why.into(), to: to.into(), at: clock::now(), alt } }

    fn stuck(&self, model: &str, why: impl Into<String>, alt: Option<Alt>, log: String) { self.at("stuck", model, why, "", alt); self.say(&log, "warn") }

    /// What a model really is: Ollama's word for it, else what llama.cpp's file says about itself. None: neither has it.
    async fn inspect(self: &Arc<Self>, model: &str, base: &str) -> Option<Option<Helper>> {
        let ask = Body::Json(json!({ "model": model }).to_string());
        let said = http::ask(&format!("{}/api/show", root(base)), &[], Some(ask), Duration::from_secs(15)).await.ok().filter(|a| a.status < 300).and_then(|a| a.json().ok());
        let mut info = said.as_ref().map(|v| v["model_info"].as_object().cloned().unwrap_or_default());
        // llama.cpp answers that with a 404, and for a file it can't run says "failed to load" and nothing more.
        if !info.iter().flatten().any(|(k, _)| k.starts_with("general.")) && let Some(f) = self.file_model(model, base).await { info = aside(move || Ok(gguf::read(&f))).await.ok().flatten().or(info) }
        Some(gguf::is_helper(&info?, &said.map_or(String::new(), |v| py::text_or_empty(&v["details"]["parameter_size"]))))
    }

    /// None when it fits, or when its size is not known.
    pub async fn too_big(self: &Arc<Self>, model: &str, base: &str) -> Option<Big> {
        let size = match ollama(base).await { Some(all) => all.get(model).map_or(0, |d| d.size), None => tokio::fs::metadata(self.file_model(model, base).await?).await.ok()?.len() as i64 };
        if size == 0 { return None }
        let m = machine_for_ollama().await;
        (!m.runs(size)).then(|| Big { size, need: need(size), room: m.budget() })
    }

    /// Why a model on this computer would not load, when its file says. llama.cpp says only that it failed to.
    pub async fn why_not(self: &Arc<Self>, model: &str, base: &str, said: &str) -> Option<String> {
        wont_load(said)?;
        if let Some(Some(h)) = self.inspect(model, base).await { return Some(format!("The file is {}, not the model itself.", h.what())) }
        Some(format!("It would not load: {}.", self.too_big(model, base).await?.briefly()))
    }

    /// Something else that fits, once the room this one holds on the disk is given back. Ollama is handed a size by name, which
    /// Hugging Face has to know; llama.cpp is given the file itself.
    async fn instead(&self, repo: &str, held: i64, by_file: bool) -> Option<Alt> {
        let mut m = machine_for_ollama().await;
        m.free += held.max(0);
        for a in hub::alternatives(repo, &m).await { if by_file || hub::resolves(&a.repo, &a.tag, a.size).await { return Some(a) } }
        None
    }

    async fn repo_of(&self, model: &str, by_file: bool) -> Option<String> { match hub::repo(model) { Some((r, _)) => Some(r), None if by_file => self.source_of(model).await, None => None } }

    /// A model in use is too big for this computer: said, with something that fits one press away. Never switched to unasked.
    async fn offer_smaller(self: &Arc<Self>, model: &str, base: &str, big: Big) {
        let Ok(_busy) = self.fix.busy.try_lock() else { return };
        let by_file = self.gets(base).await == Gets::File;
        let alt = match self.repo_of(model, by_file).await { Some(r) => self.instead(&r, big.size, by_file).await, None => None };
        let log = format!("{model} is too big for this computer: {}.{}", big.why(), offer(&alt));
        self.stuck(model, format!("it is too big for this computer: {}", big.why()), alt, log);
    }

    /// Looks into a model that won't load, and puts right what can be. One at a time.
    async fn repair(self: &Arc<Self>, model: &str, base: &str, error: &str) {
        let Ok(_busy) = self.fix.busy.try_lock() else { return };
        self.at("checking", model, "", "", None);
        let by_file = self.gets(base).await == Gets::File;
        let Some(Some(kind)) = self.inspect(model, base).await else {
            let why = if error.is_empty() { "it would not load" } else { wont_load(error).unwrap_or("the server could not load it") };
            let tip = if why.contains("version") || why.contains("read") { format!(" Updating {} may fix it.", if by_file { "llama.cpp" } else { "Ollama" }) } else { String::new() };
            return self.stuck(model, why, None, format!("{model} will not load: {why}.{tip}"))
        };
        let part = kind.what();
        let Some(repo) = self.repo_of(model, by_file).await else {
            return self.stuck(model, format!("the file is {part}, not the model itself"), None, format!("{model} will not load: the file is {part}, not the model itself. Download the model itself."))
        };
        let files = match hub::files(&repo).await {
            Ok(f) => f,
            // Asked again shortly (watch).
            Err(e) => return self.stuck(model, format!("the file is {part}, and Hugging Face could not be asked for the model itself just now. It is asked again in a minute"), None,
                format!("{model} is {part}, not the model. Hugging Face did not answer ({}), trying again in a minute.", e.name())),
        };
        let pick = match hub::best(&repo, &files, by_file, &machine_for_ollama().await).await {
            Ok(f) => f,
            Err(why) => {
                let alt = self.instead(&repo, self.sizes(base, by_file).await.get(model).copied().unwrap_or(0), by_file).await;
                let log = format!("{model} will not load: it is {part}, not the model. The model itself does not fit on this computer: {why}.{}", offer(&alt));
                return self.stuck(model, format!("the file is {part}, and the model itself does not fit: {why}"), alt, log)
            }
        };
        let new = format!("hf.co/{repo}:{}", pick.tag);
        // llama.cpp calls a model what its file is called.
        let mut name = if by_file { pick.stem().to_string() } else { new.clone() };
        if !self.sizes(base, by_file).await.contains_key(&name) {
            self.at("fixing", model, format!("downloading the model itself, {}, {}", pick.tag, gb(pick.size)), &name, None);
            self.say(&format!("{model} will not load: it is {part}, not the model. Downloading the model itself ({}, {}), then replies use it.", pick.tag, gb(pick.size)), "warn");
            match self.fetched(&new, base).await {
                Ok(n) => if by_file { name = n },
                Err(why) => return self.stuck(model, format!("the model itself could not be downloaded: {why}"), None, format!("Could not download {new}: {why}.")),
            }
        }
        if let Some(Some(_)) = self.inspect(&name, base).await { return self.stuck(model, "that file is not the model either", None, format!("{name} is not the model itself either. Pick another size under Models.")) }
        let n = self.switch(model, &name).await;
        // Of no use on its own, and gigabytes of the disk.
        self.remove(model, base, by_file).await;
        self.at("fixed", model, "", &name, None);
        self.say(&format!("Fixed: {name} is the model itself, and the {} that named the broken one use it now.", settings(n)), "info");
    }

    async fn sizes(self: &Arc<Self>, base: &str, by_file: bool) -> HashMap<String, i64> {
        if !by_file { return ollama(base).await.unwrap_or_default().into_iter().map(|(n, d)| (n, d.size)).collect() }
        let h = self.clone();
        aside(move || Ok(h.file_sizes().into_iter().collect())).await.unwrap_or_default()
    }

    async fn remove(self: &Arc<Self>, model: &str, base: &str, by_file: bool) { let _ = if by_file { self.delete_file_model(model, base).await } else { self.delete_model(model, base).await }; }

    /// Fetched like any other, where the page shows it, behind any already on its way. What it is called once it is in.
    async fn fetched(self: &Arc<Self>, name: &str, base: &str) -> Result<String, String> {
        let began = clock::now();
        let asked = py::text(&self.start_pull(name, base, true).await?["model"]);
        loop {
            if let Some(l) = self.pull_ended(&asked, began) { return if l.cancelled { Err("the download was stopped".into()) } else if l.error.is_empty() { Ok(l.model) } else { Err(l.error) } }
            if clock::now() - began > 6.0 * 3600.0 { return Err("the download took too long".into()) }
            nap(3.0).await;
        }
    }

    /// The smaller one that was offered, asked for on the page: the useless file goes, since its room is part of what makes the other
    /// fit, the other is fetched, and every setting that named the old one names it.
    pub fn use_alt(self: &Arc<Self>, base: String) -> Result<(), &'static str> {
        let s = lock(&self.fix.now).clone();
        let Some(alt) = s.alt.filter(|_| s.state == "stuck" && !s.model.is_empty()) else { return Err("There is nothing to switch to.") };
        let Ok(busy) = self.fix.busy.clone().try_lock_owned() else { return Err("Already busy with it.") };
        let (h, model) = (self.clone(), s.model);
        tokio::spawn(async move {
            let by_file = h.gets(&base).await == Gets::File;
            h.remove(&model, &base, by_file).await;
            let what = format!("{} ({}, {})", alt.label, alt.tag, gb(alt.size));
            h.at("fixing", &model, format!("downloading {}, {}", alt.label, gb(alt.size)), &alt.model, Some(alt.clone()));
            h.say(&format!("Switching to {what}: {model} is removed, it is downloaded, then replies use it."), "info");
            match h.fetched(&alt.model, &base).await {
                Err(why) => { let log = format!("Could not download {}: {why}.", alt.model); h.stuck(&model, format!("{} could not be downloaded: {why}", alt.label), Some(alt), log) }
                Ok(new) => {
                    let n = h.switch(&model, &new).await;
                    h.at("fixed", &model, "", &new, None);
                    h.say(&format!("Switched: {} replies now, in the {} that named {model}.", alt.label, settings(n)), "info");
                }
            }
            drop(busy);
        });
        Ok(())
    }

    // ── The settings that name a model ──

    /// Every setting that names the old model names the new one: everyone's, and each persona's own. How many there were.
    async fn switch(&self, old: &str, new: &str) -> usize {
        let (old, new) = (old.to_string(), new.to_string());
        self.change(move |p| {
            let n = renamed(&*config::base(p)?, &old, &new).1;
            let what = if n > 0 { config::change(p, |now| Ok((renamed(now, &old, &new).0, Value::Null)))?.1 } else { None };
            Ok((n + in_personas(p, &old, Some(&new)), what))
        }).await.unwrap_or(0)
    }

    /// A model that is gone from the server is named by no setting any more. Kept there, every reply tried it and failed. The jobs it
    /// was taken out of.
    pub async fn drop_model(&self, model: &str) -> Result<Vec<String>, No> {
        {
            let mut s = lock(&self.fix.now);
            if s.model == model { *s = State { at: clock::now(), ..State::default() } }
        }
        let (note, model) = (self.note(), model.to_string());
        self.change(move |p| {
            // The note a failed reply left about it goes too: read later, it would say it all over again.
            if read_note(&note).is_some_and(|n| n.0 == model) { let _ = fs::remove_file(&note); }
            let jobs = without(&*config::base(p)?, &model).1;
            let what = if jobs.is_empty() { None } else { let Done(_, w) = config::change(p, |now| Ok((without(now, &model).0, Value::Null)))?; w };
            in_personas(p, &model, None);
            Ok((jobs, what))
        }).await
    }

    // ── Kept an eye on ──

    fn note(&self) -> PathBuf { self.paths.data.join("cache").join("local_wont_load.json") }

    /// The models on this computer the settings use: everyone's, and each persona's own.
    async fn configured(&self) -> Vec<String> { let p = self.paths.clone(); aside(move || Ok(configured(&p))).await.unwrap_or_default() }

    /// The models in use, looked at: a helper taken for a model is put right before a reply trips on it, and one too big for this
    /// computer is said.
    async fn check(self: &Arc<Self>, models: Vec<String>) {
        let Ok(l) = self.set().await else { return };
        for m in models {
            if let Some(Some(_)) = self.inspect(&m, &l.base_url).await { self.repair(&m, &l.base_url, "").await }
            else if let Some(big) = self.too_big(&m, &l.base_url).await { self.offer_smaller(&m, &l.base_url, big).await }
        }
    }

    /// The models in use once, and from then on whatever a reply reports.
    pub async fn watch(self: Arc<Self>) {
        let written = |p: PathBuf| async move { tokio::fs::metadata(p).await.and_then(|m| m.modified()).ok() };
        // A note from before this start is old news: what is in use is looked at right away anyhow.
        let mut seen: Option<SystemTime> = written(self.note()).await;
        let used = self.configured().await;
        self.check(used.clone()).await;
        let mut looked: HashMap<String, f64> = used.into_iter().map(|m| (m, clock::now())).collect();
        loop {
            nap(15.0).await;
            let used = self.configured().await;
            // One stuck with nothing smaller found for it yet is looked at again every few minutes, and after one when Hugging Face
            // did not answer at all: it drops connections now and then.
            let s = lock(&self.fix.now).clone();
            let unasked = s.why.contains("could not be asked");
            if s.state == "stuck" && s.alt.is_none() && (unasked || s.why.starts_with("it is too big") || s.why.contains("does not fit")) && clock::now() - s.at > if unasked { 60.0 } else { 300.0 } && used.contains(&s.model) { self.check(vec![s.model]).await }
            // One newly put to use is looked at too, once.
            let fresh: Vec<String> = used.iter().filter(|m| !looked.contains_key(*m)).cloned().collect();
            for m in &fresh { looked.insert(m.clone(), clock::now()); }
            if !fresh.is_empty() { self.check(fresh).await }
            let at = written(self.note()).await;
            if at.is_none() || at <= seen { continue }
            seen = at;
            let note = self.note();
            let Some((model, base, error)) = aside(move || Ok(read_note(&note))).await.ok().flatten() else { continue };
            // It has rested, and something still uses it.
            if base.is_empty() || clock::now() - looked.get(&model).copied().unwrap_or(0.0) < REST || !used.contains(&model) { continue }
            looked.insert(model.clone(), clock::now());
            self.repair(&model, &base, &error).await;
        }
    }
}

/// The model, the server and what it said.
fn read_note(at: &std::path::Path) -> Option<(String, String, String)> {
    let v: Value = serde_json::from_slice(&fs::read(at).ok()?).ok()?;
    let s = |k: &str| py::text_or_empty(&v[k]);
    Some((s("model"), s("base_url"), s("error"))).filter(|n| !n.0.is_empty())
}

fn is(e: &Value, model: &str) -> bool { e["provider"] == "local" && e["model"] == model }

fn configured(p: &Paths) -> Vec<String> {
    let Ok(base) = config::base(p) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    let mut add = |m: &Value| { let m = py::text_or_empty(m); if !m.is_empty() && !out.contains(&m) { out.push(m) } };
    for cfg in std::iter::once(base).chain(personas::ids(p).iter().filter_map(|id| Some(config::scoped(p, id).ok()?.1))) {
        for v in config::get(&cfg, "bot.models").and_then(Value::as_object).into_iter().flat_map(Map::values) {
            for e in match v { Value::Array(a) => &a[..], v => std::slice::from_ref(v) } { if e["provider"] == "local" { add(&e["model"]) } }
        }
        for k in ["bot.local.model", "bot.local.vision_model"] { if let Some(m) = config::get(&cfg, k) { add(m) } }
    }
    out
}

fn renamed(now: &Value, old: &str, new: &str) -> (Value, usize) {
    let (mut now, mut n) = (now.clone(), 0);
    if let Some(m) = now.pointer_mut("/bot/models").and_then(Value::as_object_mut) {
        for v in m.values_mut() { for e in match v { Value::Array(a) => a.iter_mut().collect::<Vec<_>>(), v => vec![v] } { if is(e, old) { e["model"] = new.into(); n += 1 } } }
    }
    if let Some(l) = now.pointer_mut("/bot/local").and_then(Value::as_object_mut) { for (k, _) in NAMES { if l.get(k).is_some_and(|v| *v == *old) { l.insert(k.into(), new.into()); n += 1 } } }
    (now, n)
}

/// Out of the reply chain and the list of every job, one left with nothing going back to its default. The jobs it was in.
fn without(now: &Value, model: &str) -> (Value, Vec<String>) {
    let table = |k: &str| config::get(now, k).and_then(Value::as_object).cloned().unwrap_or_default();
    let (mut models, mut local, mut jobs) = (table("bot.models"), table("bot.local"), Vec::<String>::new());
    models.retain(|job, v| {
        let all = match &*v { Value::Array(a) => &a[..], v => std::slice::from_ref(v) };
        let kept: Vec<Value> = all.iter().filter(|e| !is(e, model)).cloned().collect();
        if kept.len() == all.len() { return true }
        jobs.push(job.clone());
        let any = !kept.is_empty();
        if any { *v = kept.into() }
        any
    });
    for (k, job) in NAMES { if local.get(k).is_some_and(|v| *v == *model) { local.insert(k.into(), "".into()); if !jobs.iter().any(|j| j == job) { jobs.push(job.into()) } } }
    // Replies on this computer only while a model there still writes them.
    if !models.get("replies").and_then(Value::as_array).into_iter().flatten().any(|e| e["provider"] == "local") { local.insert("enabled".into(), false.into()); }
    let mut new = now.clone();
    config::put(&mut new, "bot.models", models.into(), true).ok();
    config::put(&mut new, "bot.local", local.into(), true).ok();
    (new, jobs)
}

/// What a job or all of them run on, with one model under its new name, or with none: taken out. Null: nothing is left of it.
fn swapped(v: &Value, old: &str, new: Option<&str>) -> Value {
    match v {
        Value::Object(m) if m.contains_key("provider") => if !is(v, old) { v.clone() } else { new.map_or(Value::Null, |n| { let mut v = v.clone(); v["model"] = n.into(); v }) },
        Value::Array(a) => a.iter().map(|v| swapped(v, old, new)).filter(|v| !v.is_null()).collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), swapped(v, old, new))).filter(|(_, v)| !v.is_null() && *v != json!([])).collect::<Map<_, _>>().into(),
        v => v.clone(),
    }
}

/// Every persona whose own settings name a model names the new one instead, or none. How many changed.
fn in_personas(p: &Paths, old: &str, new: Option<&str>) -> usize {
    personas::ids(p).iter().filter(|id| {
        let _one = config::hold();
        let mut own = personas::overrides(p, id);
        let mut any = false;
        for (k, v) in own.iter_mut() {
            let got = if k == "bot.models" || k.starts_with("bot.models.") { swapped(v, old, new) }
                else if k.strip_prefix("bot.local.").is_some_and(|k| NAMES.iter().any(|(n, _)| *n == k)) && *v == *old { new.unwrap_or("").into() }
                else { continue };
            if got != *v { *v = got; any = true }
        }
        any && personas::save(p, id, own).is_ok()
    }).count()
}

impl Fail { pub fn name(&self) -> &'static str { match self { Fail::Said(_) => "HTTPError", Fail::Net(e) => e.name(), Fail::Disk(_) => "OSError" } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_model_for_another() {
        let v = json!({ "replies": [{ "provider": "local", "model": "a" }, { "provider": "groq", "model": "a" }], "vision": { "provider": "local", "model": "a" }, "stt": [{ "provider": "local", "model": "a" }], "tts": { "provider": "local", "model": "b" } });
        assert_eq!(swapped(&v, "a", Some("c")), json!({ "replies": [{ "provider": "local", "model": "c" }, { "provider": "groq", "model": "a" }], "vision": { "provider": "local", "model": "c" }, "stt": [{ "provider": "local", "model": "c" }], "tts": { "provider": "local", "model": "b" } }));
        assert_eq!(swapped(&v, "a", None), json!({ "replies": [{ "provider": "groq", "model": "a" }], "tts": { "provider": "local", "model": "b" } }));
        assert_eq!((swapped(&v["vision"], "a", None), swapped(&v["stt"], "a", None), swapped(&json!("a"), "a", None)), (Value::Null, json!([]), json!("a")));
    }
    #[test]
    fn what_is_offered() {
        let a = |by: &str| Some(Alt { model: "hf.co/x/y:Q4_0".into(), repo: "x/y".into(), tag: "Q4_0".into(), size: 5 << 30, label: "y".into(), by: by.into() });
        assert_eq!(offer(&a("")), " A smaller one by the same maker fits: y (Q4_0, 5.0 GB). Switch to it on This computer, in Settings, Models.");
        assert!(offer(&a("me")).starts_with(" A smaller copy of it by me fits") && offer(&None).is_empty() && settings(1) == "1 setting" && settings(0) == "0 settings");
    }
}
