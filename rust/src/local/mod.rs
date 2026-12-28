//! Models on this computer. The app runs none itself: it finds the servers people run them with, starts and stops those, gets
//! models for them, and looks after the ones that won't load (docs/RUST_PORT.md: localai.py, localfix.py and hfsearch.py).
mod files;
mod fix;
mod gguf;
pub mod hub;
pub mod machine;
mod pulls;
mod routes;
mod search;
pub(crate) mod servers;

pub use {routes::{Asked, bare, has, picture, route}, servers::{can_start, known as server, root}};

use crate::{config, logs::Logs, models::{Listed, Model, aside, known}, paths::Paths, providers::{Known, Local, can, jobs}, proxy::Backend, reply::{Answer, Done, No}};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex, MutexGuard, atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}}, time::Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A server being started: its name, and why the last one didn't come up.
#[derive(Default)]
struct Start { active: String, error: String, at: f64 }

/// Everything there is to know about the models on this computer while the app runs.
pub struct Here {
    paths: Paths, logs: Arc<Logs>, backend: Arc<Backend>,
    /// Which server was last found at an address.
    seen: Mutex<HashMap<String, &'static str>>,
    /// Models just taken off a server that goes on listing them, and when.
    removed: Mutex<HashMap<(String, String), f64>>,
    start: Mutex<Start>, restarts: AtomicUsize, one_restart: tokio::sync::Mutex<()>,
    pulls: pulls::Pulls, fix: fix::Fix, search: search::Search,
    /// What it has, for the pickers: when that was asked, of which address.
    list: Mutex<Option<(Instant, String, Listed)>>,
    begun: AtomicBool,
}

impl Here {
    pub fn new(paths: Paths, logs: Arc<Logs>, backend: Arc<Backend>) -> Self {
        Here { paths, logs, backend, seen: Mutex::default(), removed: Mutex::default(), start: Mutex::default(), restarts: AtomicUsize::new(0), one_restart: tokio::sync::Mutex::default(),
            pulls: Default::default(), fix: Default::default(), search: Default::default(), list: Mutex::default(), begun: AtomicBool::new(false) }
    }

    /// bot.local.
    async fn set(&self) -> Result<Local, No> { Ok(known(&self.paths).await?.local()) }

    fn say(&self, text: &str, level: &str) { self.logs.add("local", text, Some(level)) }

    /// Settings changed away from the threads everything else runs on, and Python told, which keeps them in memory.
    async fn change<T: Send + 'static>(&self, with: impl FnOnce(&Paths) -> Result<(T, Option<Value>), No> + Send + 'static) -> Result<T, No> {
        let p = self.paths.clone();
        let (got, what) = aside(move || with(&p)).await?;
        if let Some(w) = what { self.backend.changed(&w).await }
        Ok(got)
    }

    /// The pickers were told of another list.
    async fn models_changed(&self) {
        *lock(&self.list) = None;
        self.backend.changed(&json!({ "what": "models", "id": "local" })).await;
    }

    /// Once the app is up: the server started, and from then on the models in use looked after.
    pub fn begin(self: &Arc<Self>) {
        if self.begun.swap(true, SeqCst) { return }
        self.tell();
        let h = self.clone();
        tokio::spawn(async move { h.autostart().await; h.watch().await });
    }

    /// The server started as the app does, so the first reply finds it up: any that a command starts, hidden, and one that is an
    /// app opened. Off with bot.local.autostart. Ollama's address is the one every config starts with, so it is started there
    /// only when something runs on it; any other address was picked. Left at Ollama's with no Ollama here, the app moves to the
    /// first server it can start, rather than leaving that one idle.
    async fn autostart(&self) {
        let Ok(k) = known(&self.paths).await else { return };
        let l = k.local();
        if !l.autostart || !servers::on_this_computer(&l.base_url) { return }
        let (id, first) = (self.server_for(&l.base_url), l.base_url == servers::first());
        if servers::can_start(id).await {
            if !first || uses_local(&k) { self.start_server(id, &l.base_url).await; }
            return
        }
        if !first { return }
        // Not an app: opening a window nobody asked for is no way to start.
        for s in servers::KNOWN.iter().filter(|s| s.start == "command") {
            if servers::installed(&s.id).await.is_none() { continue }
            let at = s.base();
            let _ = self.change({ let at = at.clone(); move |p| set_address(p, &at) }).await;
            self.say(&format!("{} isn't installed: using {}", servers::name(id), s.name), "system");
            self.start_server(&s.id, &at).await;
            return
        }
    }

    /// Its models for the pickers, asked for again once a quarter of a minute has passed.
    async fn list(&self, k: &Known, again: bool) -> Listed {
        let l = k.local();
        if let Some((at, of, kept)) = &*lock(&self.list) && !again && at.elapsed().as_secs() < 15 && *of == l.base_url { return kept.clone() }
        let p = self.probe(&l.base_url, 4.0, "").await;
        // Ollama's word for what a model is ("omnivoice-lm") is read along with its name, which can hide it.
        let of = if p.models.is_empty() { None } else { servers::ollama(&l.base_url).await }.unwrap_or_default();
        let mut models: Vec<Model> = k.get("local").into_iter().flat_map(|who| p.models.iter().map(|m| {
            let can = can(who, &format!("{m} {}", of.get(m).map_or("", |d| &d.family)));
            // Its name says little about it, so every job is offered and the person decides.
            Model { id: m.clone(), can: if can.is_empty() { vec!["chat".into()] } else { can } }
        })).collect();
        let data = self.paths.data.clone();
        models.extend(aside(move || Ok(on_board(&data))).await.unwrap_or_default());
        models.sort_by(|a, b| a.id.cmp(&b.id));
        let got = Listed { models, error: p.error, ..Default::default() };
        *lock(&self.list) = Some((Instant::now(), l.base_url, got.clone()));
        got
    }

    pub async fn listed(&self, again: bool) -> Answer { Ok(self.list(&*known(&self.paths).await?, again).await.json().into()) }
}

fn set_address(p: &Paths, at: &str) -> Result<((), Option<Value>), No> {
    let Done(_, what) = config::change(p, |now| { let mut new = now.clone(); config::put(&mut new, "bot.local.base_url", at.into(), true).ok(); Ok((new, Value::Null)) })?;
    Ok(((), what))
}

fn uses_local(k: &Known) -> bool { k.replies().iter().any(|e| e.provider == "local") || jobs().any(|j| k.job(j).provider == "local") }

/// Whether a model is the app's own, which needs no server.
pub fn own_model(id: &str) -> bool { servers::TABLES["on_board"].as_array().into_iter().flatten().any(|m| m["id"] == id) }

/// Those of them that are here (app/voice/onboard.py).
fn on_board(data: &std::path::Path) -> Vec<Model> {
    let home = data.join("voice");
    let engine = home.join("engine");
    let there = |f: &str| engine.join(f).exists();
    if !there("sherpa_onnx/__init__.py") || !there("sherpa_onnx/lib") || cfg!(target_os = "linux") && !there("sherpa_onnx.libs") { return Vec::new() }
    servers::TABLES["on_board"].as_array().into_iter().flatten().filter(|m| m["folder"].as_str().is_some_and(|f| home.join("models").join(f).join(".ready").is_file()))
        .filter_map(|m| Some(Model { id: m["id"].as_str()?.into(), can: vec![m["job"].as_str()?.into()] })).collect()
}
