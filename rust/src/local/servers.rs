//! The servers people run models with on their own computer: which one answers where, what each has, and starting, stopping and
//! opening them. They are in local.json, which scripts/shared_tables.py writes from the Python app's.
use super::{Here, hub, lock, machine::{self, nap, said}};
use crate::{address, clock, link, http::{self, Got, Method, Trouble}, models::aside, providers::{local_url as normal, strings}, py};
use indexmap::IndexMap;
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, env, ffi::OsStr, fs, path::{Path, PathBuf}, process::Stdio, sync::{Arc, LazyLock, atomic::Ordering::SeqCst}, time::Duration};
use tokio::task::JoinSet;

pub static TABLES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../local.json")).expect("local.json"));

/// `start`: "command" runs hidden, "app" opens a window (its server is a setting inside), and nothing at all needs a model and
/// flags only whoever runs it knows. `owner` is what its list of models says in owned_by, and `mark` a page only it answers: two
/// pairs of them share a port, and those say which one is there.
pub struct Server { pub id: String, pub name: String, root: String, path: String, site: String, hint: String, pub start: String, owner: Vec<String>, mark: String, row: Map<String, Value> }

pub static KNOWN: LazyLock<Vec<Server>> = LazyLock::new(|| TABLES["servers"].as_array().into_iter().flatten().map(|r| {
    let s = |k: &str| py::text_or_empty(&r[k]);
    Server { id: s("id"), name: s("name"), root: s("root"), path: s("path"), site: s("site"), hint: s("hint"), start: s("start"), owner: strings(&r["owner"]), mark: s("mark"), row: r.as_object().cloned().unwrap_or_default() }
}).collect());

/// The address every config starts with: Ollama's.
pub fn first() -> String { KNOWN[0].base() }
pub fn known(id: &str) -> Option<&'static Server> { KNOWN.iter().find(|s| s.id == id) }
pub fn name(id: &str) -> &'static str { known(id).map_or("", |s| &s.name) }

impl Server {
    /// Where its API is, at its usual address.
    pub fn base(&self) -> String { normal(&format!("{}{}", self.root, self.path)) }
    /// What the button that brings it up says: an app is opened, a server started.
    pub fn word(&self) -> &'static str { if self.start == "app" { "Open" } else { "Start" } }
}

/// The server itself, with the path of its API taken back off.
pub fn root(base: &str) -> &str { let u = base.trim().trim_end_matches('/'); u.strip_suffix("/v1").map_or(u, |u| u.trim_end_matches('/')) }

fn port(url: &str) -> Option<u16> { let u = address::split(url)?; Some(u.port.filter(|p| *p > 0).unwrap_or(if u.scheme == "https" { 443 } else { 80 })) }

pub fn on_this_computer(base: &str) -> bool { address::split(&normal(base)).is_some_and(|u| matches!(&*u.host, "127.0.0.1" | "localhost" | "::1" | "0.0.0.0")) }

/// What a server said about itself. `locked`: it answered, and wants a key the app does not have.
#[derive(Clone, Debug, Default)]
pub struct Probe { pub ok: bool, pub models: Vec<String>, owners: Vec<String>, pub locked: bool, pub error: String }

impl Probe {
    pub fn answered(&self) -> bool { self.ok || self.locked }
    pub fn json(&self) -> Value { json!({ "ok": self.ok, "models": self.models, "owners": self.owners, "locked": self.locked, "error": self.error }) }
}

/// What a model of Ollama's is, by its own word.
#[derive(Clone)]
pub struct Details { pub size: i64, params: String, quant: String, pub family: String }
impl Details { pub fn json(&self) -> Value { json!({ "size": self.size, "params": self.params, "quant": self.quant, "family": self.family }) } }

async fn get(url: &str, wait: f64, key: &str) -> Result<Got, Trouble> {
    let who = if key.is_empty() { Vec::new() } else { vec![("authorization".into(), format!("Bearer {key}"))] };
    http::ask(url, &who, None, Duration::from_secs_f64(wait)).await
}
async fn get_json(url: &str, wait: f64, key: &str) -> Option<Value> { get(url, wait, key).await.ok().filter(|a| a.status < 300)?.json().ok() }

/// Every model Ollama has. None: what is there is not Ollama.
pub async fn ollama(base: &str) -> Option<IndexMap<String, Details>> {
    let v = get_json(&format!("{}/api/tags", root(base)), 1.5, "").await?;
    Some(v["models"].as_array().into_iter().flatten().filter_map(|m| {
        let d = |k: &str| py::text_or_empty(&m["details"][k]);
        Some((named(m)?, Details { size: m["size"].as_i64().unwrap_or(0), params: d("parameter_size"), quant: d("quantization_level"), family: d("family") }))
    }).collect())
}
fn named(m: &Value) -> Option<String> { [&m["name"], &m["model"]].into_iter().map(py::text_or_empty).find(|n| !n.is_empty()) }

/// The ones it holds in memory now, and how much of it. The first message to any other waits while it is read off the disk.
pub async fn loaded(base: &str) -> Map<String, Value> {
    let v = get_json(&format!("{}/api/ps", root(base)), 1.0, "").await.unwrap_or_default();
    v["models"].as_array().into_iter().flatten().filter_map(|m| Some((named(m)?, [&m["size_vram"], &m["size"]].iter().find_map(|n| n.as_i64().filter(|n| *n != 0)).unwrap_or(0).into()))).collect()
}

/// How a server is given a model: Ollama downloads it itself, for llama.cpp the app downloads the file, and the rest are given
/// theirs in their own app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gets { Ollama, File, ByHand }
impl Gets { pub fn text(self) -> &'static str { match self { Gets::Ollama => "ollama", Gets::File => "file", Gets::ByHand => "" } } }

/// The program that starts this server.
pub async fn installed(id: &str) -> Option<PathBuf> { let id = id.to_string(); aside(move || Ok(find(&id))).await.ok().flatten() }
pub async fn can_start(id: &str) -> bool { known(id).is_some_and(|s| !s.start.is_empty()) && installed(id).await.is_some() }

/// The address of a server, as a program is told it: "127.0.0.1:11434".
fn listens(base: &str) -> &str { let r = root(base); r.split_once("://").map_or(r, |(_, r)| r) }

fn answer(ok: bool, id: &str, name: &str, reason: impl Into<String>) -> Value { json!({ "ok": ok, "server": id, "name": name, "reason": reason.into() }) }

impl Here {
    /// Is something answering there, and what has it got? A 403 only counts as wanting a key when it comes with JSON: on a Mac
    /// port 5000 is AirPlay, which answers everything with an empty one.
    pub async fn probe(&self, base: &str, wait: f64, key: &str) -> Probe {
        let none = |error: String| Probe { error, ..Probe::default() };
        let a = match get(&format!("{}/models", normal(base)), wait, key).await {
            Ok(a) => a,
            Err(e @ Trouble::Unreachable(_)) => return none(format!("Nothing answered ({})", e.why())),
            Err(e) => return none(e.why()),
        };
        if a.status == 401 || a.status == 403 && a.json().is_ok() { return Probe { locked: true, ..none("It answered, but wants an API key.".into()) } }
        if a.status >= 300 { return none(format!("HTTP {} from the server", a.status)) }
        let Some(v) = a.json().ok().filter(Value::is_object) else { return none("That is not a model server".into()) };
        let rows = || v["data"].as_array().into_iter().flatten().filter(|m| m.is_object());
        let mut models: Vec<String> = rows().map(|m| py::text_or_empty(&m["id"])).filter(|m| !m.is_empty()).collect();
        models.sort();
        self.without_removed(base, &mut models);
        Probe { ok: true, models, owners: rows().map(|m| py::text_or_empty(&m["owned_by"])).collect(), ..Probe::default() }
    }

    /// llama.cpp reads its folder as it starts and not again, so until it has been started again it goes on listing a file that
    /// is gone. Kept by server, because the look round all of them reaches ones that never had it.
    pub fn note_removed(&self, base: &str, model: &str) { lock(&self.removed).insert((root(&normal(base)).into(), model.into()), clock::now()); }

    fn without_removed(&self, base: &str, models: &mut Vec<String>) {
        let (base, now) = (normal(base), clock::now());
        // Let go of by the server, or long enough ago: from here on, one by that name is a real one.
        lock(&self.removed).retain(|(at, name), when| {
            if at != root(&base) { return true }
            let still = now - *when <= 120.0 && models.contains(name);
            if still { models.retain(|m| m != name) }
            still
        });
    }

    /// The known server at this address: the one last found there, else the one whose port it is.
    fn known_at(&self, base: &str) -> Option<&'static Server> {
        let url = normal(base);
        if let Some(id) = lock(&self.seen).get(&url) { return known(id) }
        let p = port(&url);
        KNOWN.iter().find(|s| port(&s.root) == p)
    }

    /// Ollama, when it can't be told.
    pub fn server_for(&self, base: &str) -> &'static str { self.known_at(base).map_or("ollama", |s| &s.id) }

    /// Which known server answered here: whose its models say they are, then which of two sharing this port answers its own
    /// page, then whose address it is.
    pub async fn identify(&self, base: &str, got: &Probe, wait: f64, key: &str) -> Option<&'static str> {
        let url = normal(base);
        let here: Vec<&'static Server> = KNOWN.iter().filter(|s| s.base() == url).collect();
        let owners: HashSet<&String> = got.owners.iter().filter(|o| !o.is_empty()).collect();
        let mut who = here.iter().copied().chain(KNOWN.iter()).find(|s| s.owner.iter().any(|o| owners.contains(o)));
        if who.is_none() && here.len() > 1 { for s in here.iter().filter(|s| !s.mark.is_empty()) { if get_json(&format!("{}{}", root(&url), s.mark), wait, key).await.is_some() { who = Some(s); break } } }
        let id = &*who.or(here.first().copied())?.id;
        if lock(&self.seen).insert(url, id) != Some(id) { self.tell() }
        Some(id)
    }

    /// Which of them run right now. A short wait for each, all at once: this is behind a page, and one that is not installed must
    /// not cost a second. Two that share an address are asked once, and told apart by what answered.
    pub async fn detect(self: &Arc<Self>) -> Vec<Value> {
        let key = self.set().await.map(|s| s.api_key).unwrap_or_default();
        let mut urls: Vec<String> = Vec::new();
        for s in KNOWN.iter() { let b = s.base(); if !urls.contains(&b) { urls.push(b) } }
        let mut all = JoinSet::new();
        for (i, u) in urls.into_iter().enumerate() {
            let (h, key) = (self.clone(), key.clone());
            all.spawn(async move { let p = h.probe(&u, 0.6, &key).await; let who = if p.answered() { h.identify(&u, &p, 0.6, &key).await } else { None }; (i, u, p, who) });
        }
        let mut found = all.join_all().await;
        found.sort_by_key(|f| f.0);
        let there = aside(|| Ok(KNOWN.iter().map(|s| find(&s.id).is_some()).collect::<Vec<_>>())).await.unwrap_or_default();
        KNOWN.iter().zip(there).map(|(s, installed)| {
            // At its own address, unless that turned out to be another server's, or wherever its models say it is this one.
            let at = found.iter().find(|f| f.3 == Some(&*s.id));
            let own = s.base();
            let mut v = s.row.clone();
            if let Some((_, u, ..)) = at && *u != own { v["root"] = root(u).into() }
            let (none, base) = (Probe::default(), at.map_or(own, |f| f.1.clone()));
            let p = at.map_or(&none, |f| &f.2);
            v.extend([("running", p.ok.into()), ("locked", p.locked.into()), ("models", p.models.clone().into()), ("base_url", base.into()), ("installed", installed.into()), ("can_start", (installed && !s.start.is_empty()).into())].map(|(k, x)| (k.to_string(), x)));
            v.into()
        }).collect()
    }

    pub async fn gets(&self, base: &str) -> Gets {
        if get_json(&format!("{}/api/tags", root(base)), 1.5, "").await.is_some() { Gets::Ollama }
        else if self.server_for(base) == "llamacpp" && installed("llamacpp").await.is_some() { Gets::File } else { Gets::ByHand }
    }

    // ── Starting and stopping ──

    pub fn starting(&self) -> Value { let s = lock(&self.start); json!({ "active": s.active, "error": s.error, "at": s.at }) }
    /// The pages that are Python's still speak of the servers too.
    pub fn tell(&self) { link::say(&json!({ "local": { "start": self.starting(), "seen": *lock(&self.seen) } })) }
    pub fn is_starting(&self) -> bool { !lock(&self.start).active.is_empty() }
    pub fn restarting(&self) -> bool { self.restarts.load(SeqCst) > 0 }

    /// Starts a server the app knows how to start, and waits until it answers. One that is a command runs hidden and goes on
    /// without the app, so closing the app does not take the models down mid-reply. One that is an app is opened, window and
    /// all: its API is a setting inside, so this waits a little for it and otherwise says where that setting is.
    pub async fn start_server(&self, id: &str, base: &str) -> Value {
        let mut base = normal(base);
        let id = if id.is_empty() { self.server_for(&base) } else { id };
        let Some(s) = known(id) else { return json!({ "ok": false, "reason": "That server cannot be started from here." }) };
        // A button for one of them, pressed while the app is set to use another: started where it lives, not where that one does.
        if self.server_for(&base) != id { base = s.base() }
        if self.probe(&base, 1.5, "").await.ok { return json!({ "ok": true, "already": true, "server": id, "name": s.name }) }
        let exe = installed(id).await;
        if s.start.is_empty() { return answer(false, id, &s.name, format!("{} needs a model and settings to start, so start it yourself.", s.name)) }
        let Some(exe) = exe else {
            return json!({ "ok": false, "server": id, "name": s.name, "not_installed": true, "site": s.site, "reason": format!("{} is not installed on this computer.", s.name) })
        };
        {
            let mut now = lock(&self.start);
            if !now.active.is_empty() { return answer(false, id, &s.name, format!("Already starting {}.", now.active)) }
            *now = super::Start { active: s.name.clone(), error: String::new(), at: clock::now() };
        }
        self.tell();
        let got = self.bring_up(s, &exe, &base).await;
        { let mut now = lock(&self.start); now.active.clear(); if let Err(why) = &got { now.error.clone_from(why) } }
        self.tell();
        match got {
            Ok(v) => v,
            Err(why) => { self.logs.add("local", &why, Some("warn")); answer(false, id, &s.name, why) }
        }
    }

    async fn bring_up(&self, s: &'static Server, exe: &Path, base: &str) -> Result<Value, String> {
        let failed = |e: std::io::Error| format!("Could not start {}: {}", s.name, py::os_error(&e));
        let mut cmd = machine::quiet(exe);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).env_remove("LLMSELFBOT_FRONT").env_remove("LLMSELFBOT_ARGV");
        self.told(s, exe, base, &mut cmd).await?;
        // A hidden console rather than none: every program it starts to load a model would open one of its own, in your face. And
        // out of the reach of the app's Ctrl+C.
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000 | 0x0000_0200);
        #[cfg(unix)]
        unsafe { cmd.pre_exec(|| { libc::setsid(); Ok(()) }) };
        let mut p = cmd.spawn().map_err(failed)?;
        let app = s.start == "app";
        let wait = if app { 15.0 } else { 25.0 };
        let until = clock::now() + wait;
        while clock::now() < until {
            nap(0.6).await;
            if self.probe(base, 1.0, "").await.ok {
                self.logs.add("local", &format!("{} {}", if app { "Opened" } else { "Started" }, s.name), Some("system"));
                return Ok(json!({ "ok": true, "server": s.id, "name": s.name }))
            }
            // Gone with an error: it is not coming up. A clean end is fine: `lms server start` hands the server to LM Studio, and
            // an app that is open already passes the click on.
            if let Ok(Some(end)) = p.try_wait() && !end.success() {
                let older = if s.id == "llamacpp" { " An older llama-server needs a model: llama-server -m <model.gguf>." } else { "" };
                return Err(format!("{} stopped as it started (exit code {}).{older}", s.name, code(&end)))
            }
        }
        if app {
            let mut v = answer(false, &s.id, &s.name, format!("{} is open. {}, then look again.", s.name, s.hint.replace('`', "").trim_end_matches('.')));
            v["opened"] = true.into();
            return Ok(v)
        }
        Err(format!("{} was started but did not answer within {wait} seconds.", s.name))
    }

    /// What it is told as it starts: where to listen, and how much room to give a conversation.
    async fn told(&self, s: &Server, exe: &Path, base: &str, cmd: &mut tokio::process::Command) -> Result<(), String> {
        let at = listens(base);
        let (host, port) = at.rsplit_once(':').unwrap_or(("", at));
        let room = self.set().await.map_or(16384, |s| s.context_length).to_string();
        match &*s.id {
            "ollama" => {
                cmd.arg("serve").env("OLLAMA_HOST", at);
                // Its own is 4096 tokens, which a persona of a few pages fills before a single message. Whoever set it keeps theirs.
                if env::var_os("OLLAMA_CONTEXT_LENGTH").is_none_or(|v| v.is_empty()) { cmd.env("OLLAMA_CONTEXT_LENGTH", room); }
            }
            "lmstudio" => { cmd.args(["server", "start"]); }
            "llamacpp" => {
                // The all-in-one `llama` reads the app's own folder of models, as it starts. An older llama-server can't be given one.
                let whole = is_llama(exe);
                if whole { cmd.arg("serve"); }
                cmd.args(["--host", if host.is_empty() { "127.0.0.1" } else { host }, "--port", if port.is_empty() { "8080" } else { port }, "--ctx-size", &room]);
                if whole { cmd.arg("--models-dir").arg(self.folder().map_err(|e| py::os_error(&e))?); }
            }
            "localai" => { cmd.args(["run", "--address", &format!("{host}:{port}")]); }
            _ => {}
        }
        Ok(())
    }

    async fn quiet_within(&self, base: &str, secs: f64) -> bool {
        let until = clock::now() + secs;
        while clock::now() < until { if !self.probe(base, 0.8, "").await.ok { return true } nap(0.4).await }
        false
    }

    async fn stop_server(&self, s: &Server, base: &str) {
        if s.id == "lmstudio" {
            // Its window stays open and only its server stops: `lms` is the one way it has of being asked.
            if let Some(exe) = installed(&s.id).await { said(&exe, &["server", "stop"], Duration::from_secs(30)).await; }
            self.quiet_within(base, 10.0).await;
            return
        }
        let all = running(&s.id).await;
        // An app has a window someone may be in the middle of something in: asked to close, and only then told.
        if s.start == "app" { for p in &all { end(*p, false).await } if self.quiet_within(base, 6.0).await { return } }
        for p in all { end(p, true).await }
        self.quiet_within(base, 10.0).await;
    }

    /// Stops a server and starts it again the app's way: for a new context length, a folder read afresh, or one that has wedged.
    pub async fn restart(&self, id: &str, base: &str) -> Value {
        let base = normal(base);
        let id = if id.is_empty() { self.server_for(&base) } else { id };
        let by_hand = |name: &str, why: String| { let mut v = answer(false, id, name, why); v["manual"] = true.into(); v };
        let Some(s) = known(id).filter(|s| !s.start.is_empty()) else { let n = known(id).map_or("That server", |s| &s.name); return by_hand(n, format!("{n} runs with settings only you know, so restart it yourself.")) };
        // Answering, and not from anywhere the app knows of: there is nothing here to stop or start it with.
        if installed(id).await.is_none() { return by_hand(&s.name, format!("{} was started some other way, so restart it yourself.", s.name)) }
        let _counted = Restarting::new(self);
        // One at a time: a second would stop the server the first has just started.
        let _one = self.one_restart.lock().await;
        self.stop_server(s, &base).await;
        let mut v = self.start_server(id, &base).await;
        if v["already"] == true {
            v["came_back"] = true.into();
            v["reason"] = if id == "ollama" { "Ollama came straight back on its own, probably from its tray app, so the new context length could not be applied. Quit Ollama from the tray, then start it here.".into() } else { format!("{} came straight back on its own.", s.name).into() };
        }
        v
    }

    /// llama.cpp, behind whatever asked for it. Counted before this returns, so the page's next look already knows.
    pub fn restart_llama_soon(self: &Arc<Self>, base: &str) {
        let (h, base) = (self.clone(), base.to_string());
        self.restarts.fetch_add(1, SeqCst);
        tokio::spawn(async move { h.restart("llamacpp", &base).await; h.restarts.fetch_sub(1, SeqCst); });
    }

    /// Every one that runs, started again, and the one the app is set to use even if it does not.
    pub async fn restart_all(self: &Arc<Self>, base: &str) -> Value {
        let chosen = self.server_for(base);
        let all: Vec<Value> = self.detect().await.into_iter().filter(|s| s["running"] == true || s["locked"] == true || s["id"] == chosen && s["can_start"] == true).collect();
        if all.is_empty() { let why = "No local server is running, and none can be started from here."; return json!({ "ok": false, "results": [], "said": why, "reason": why }) }
        let mut results = Vec::new();
        for s in all {
            let r = self.restart(s["id"].as_str().unwrap_or_default(), s["base_url"].as_str().unwrap_or_default()).await;
            results.push(json!({ "id": s["id"], "name": s["name"], "ok": r["ok"] == true, "manual": r["manual"] == true, "came_back": r["came_back"] == true, "reason": py::text_or_empty(&r["reason"]) }));
        }
        let (done, left): (Vec<&Value>, Vec<&Value>) = results.iter().partition(|r| r["ok"] == true && r["came_back"] == false);
        let names: Vec<&str> = done.iter().filter_map(|r| r["name"].as_str()).collect();
        let mut said = match names.split_last() { None => String::new(), Some((n, [])) => format!("Restarted {n}."), Some((n, rest)) => format!("Restarted {} and {n}.", rest.join(", ")) };
        for r in &left {
            let why = r["reason"].as_str().filter(|w| !w.is_empty()).map_or_else(|| format!("{} could not be restarted.", r["name"].as_str().unwrap_or_default()), String::from);
            said = format!("{said} {why}").trim().into();
        }
        json!({ "ok": !done.is_empty() && left.is_empty(), "results": results, "said": said, "reason": said })
    }
}

/// Counts for as long as it is held.
struct Restarting<'a>(&'a Here);
impl<'a> Restarting<'a> { fn new(h: &'a Here) -> Self { h.restarts.fetch_add(1, SeqCst); Restarting(h) } }
impl Drop for Restarting<'_> { fn drop(&mut self) { self.0.restarts.fetch_sub(1, SeqCst); } }

fn code(end: &std::process::ExitStatus) -> i64 {
    #[cfg(unix)]
    if let Some(n) = std::os::unix::process::ExitStatusExt::signal(end) { return -(n as i64) }
    end.code().unwrap_or(-1) as i64
}

// ── The programs ──

pub fn home() -> PathBuf { env::home_dir().unwrap_or_default() }
fn dir(name: &str, none: &str) -> PathBuf { env::var_os(name).filter(|v| !v.is_empty()).map_or_else(|| none.split('/').fold(home(), |p, x| p.join(x)), PathBuf::from) }
fn local() -> PathBuf { dir("LOCALAPPDATA", "AppData/Local") }

/// The all-in-one `llama`, not the older `llama-server`.
fn is_llama(exe: &Path) -> bool { exe.to_string_lossy().rsplit(['/', '\\']).next().is_some_and(|n| n.rsplit_once('.').map_or(n, |(n, _)| n).eq_ignore_ascii_case("llama")) }

/// A file, and on Windows one of the Store's own too: opening those says the system can't.
fn is_file(p: &Path) -> bool { p.is_file() || cfg!(windows) && fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) }

#[cfg(unix)]
fn runs(p: &Path) -> bool { use std::os::unix::fs::PermissionsExt; p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) }
#[cfg(not(unix))]
fn runs(p: &Path) -> bool { is_file(p) }

/// A program by its name, where the system looks for one.
fn which(name: &str) -> Option<PathBuf> {
    let ends: Vec<String> = if cfg!(windows) { env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').filter(|e| !e.is_empty()).map(String::from).collect() } else { vec![String::new()] };
    env::split_paths(&env::var_os("PATH")?).filter(|d| d.is_absolute()).flat_map(|d| ends.iter().map(move |e| d.join(format!("{name}{e}"))).collect::<Vec<_>>()).find(|p| runs(p))
}

/// Where the program of a server is, when it is installed.
fn find(id: &str) -> Option<PathBuf> {
    let (home, local) = (home(), local());
    let programs = env::var_os("ProgramFiles").filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
    let on = |d: &Path, rest: &[&str]| Some(rest.iter().fold(d.to_path_buf(), |p, x| p.join(x)));
    let at = |p: &str| Some(PathBuf::from(p));
    let places = match id {
        "ollama" => vec![which("ollama"), on(&local, &["Programs", "Ollama", "ollama.exe"]), at("/usr/local/bin/ollama"), at("/opt/homebrew/bin/ollama"), at("/Applications/Ollama.app/Contents/Resources/ollama")],
        "lmstudio" => vec![which("lms"), on(&home, &[".lmstudio", "bin", "lms.exe"]), on(&home, &[".lmstudio", "bin", "lms"]), on(&home, &[".cache", "lm-studio", "bin", "lms.exe"]), on(&home, &[".cache", "lm-studio", "bin", "lms"])],
        // winget puts it on the PATH in a folder of its own, which a program started before that does not see yet. The all-in-one
        // `llama` comes first: from the Store it is in WindowsApps, and looking only for llama-server said "not installed".
        "llamacpp" => vec![which("llama"), on(&local, &["Microsoft", "WindowsApps", "llama.exe"]), on(&local, &["Microsoft", "WinGet", "Links", "llama.exe"]), which("llama-server"), on(&local, &["Microsoft", "WinGet", "Links", "llama-server.exe"]), at("/opt/homebrew/bin/llama-server"), at("/usr/local/bin/llama-server")],
        "localai" => vec![which("local-ai"), at("/usr/local/bin/local-ai"), at("/opt/homebrew/bin/local-ai")],
        "jan" => vec![on(&local, &["Jan", "Jan.exe"]), on(&local, &["Programs", "Jan", "Jan.exe"]), on(&programs, &["Jan", "Jan.exe"]), at("/Applications/Jan.app/Contents/MacOS/Jan"), which("jan")],
        "gpt4all" => vec![on(&home, &["gpt4all", "bin", "chat.exe"]), on(&programs, &["gpt4all", "bin", "chat.exe"]), at("/Applications/gpt4all/bin/gpt4all.app/Contents/MacOS/gpt4all"), on(&home, &["gpt4all", "bin", "chat"])],
        "koboldcpp" => std::iter::once(which("koboldcpp")).chain(kobold(&home).into_iter().map(Some)).collect(),
        "vllm" => vec![which("vllm")],
        _ => Vec::new(),
    };
    places.into_iter().flatten().find(|p| is_file(p))
}

/// KoboldCpp is one file, run from wherever it was downloaded to: the newest.
fn kobold(home: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = [home.join("Downloads"), home.join("Desktop"), home.to_path_buf()].iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().filter(|f| {
        let n = f.file_name().to_string_lossy().to_lowercase();
        // Its saved settings sit beside it, named the same way.
        n.starts_with("koboldcpp") && (!cfg!(windows) || n.ends_with(".exe")) && ![".kcpps", ".kcppt", ".json", ".txt", ".zip"].iter().any(|e| n.ends_with(e)) && runs(&f.path())
    }).map(|f| (std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok()), f.path())).collect();
    all.sort();
    all.into_iter().map(|(_, p)| p).collect()
}

/// What runs of a server and has to stop for it to start again: Ollama's `serve` and not its tray, and for the ones the app has
/// no pattern for, whatever runs from the program it would start.
async fn running(id: &str) -> Vec<u32> {
    let numbers = |s: Option<machine::Said>| s.map(|s| s.out.split_whitespace().filter_map(|n| n.parse().ok()).collect()).unwrap_or_default();
    if !cfg!(windows) {
        let like = match id { "ollama" => "ollama serve", "llamacpp" => "llama(-server| serve)", "localai" => "local-ai", _ => return Vec::new() };
        return numbers(said("pgrep", &["-f", like], Duration::from_secs(10)).await)
    }
    let which = match id {
        "llamacpp" => "($_.Name -eq 'llama.exe' -and $_.CommandLine -match ' serve') -or $_.Name -eq 'llama-server.exe'".into(),
        "ollama" => "$_.Name -eq 'ollama.exe' -and $_.CommandLine -match ' serve'".into(),
        _ => match installed(id).await { Some(exe) => format!("$_.ExecutablePath -eq '{}'", exe.to_string_lossy().replace('\'', "''")), None => return Vec::new() },
    };
    numbers(said("powershell", &["-NoProfile", "-Command", &format!("Get-CimInstance Win32_Process | Where-Object {{ {which} }} | ForEach-Object {{ $_.ProcessId }}")], Duration::from_secs(20)).await)
}

async fn end(pid: u32, now: bool) {
    #[cfg(windows)]
    { let id = pid.to_string(); said("taskkill", &["/PID", &id, "/T", "/F"][..if now { 4 } else { 3 }], Duration::from_secs(15)).await; }
    #[cfg(unix)]
    unsafe { libc::kill(pid as i32, if now { libc::SIGKILL } else { libc::SIGTERM }); }
}

// ── Where a model is: on the web, and on this computer ──

fn segment(s: &str) -> bool { s.len() <= 96 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) }
fn is_path(n: &str) -> bool { n.contains('\\') || n.starts_with(['/', '~', '.']) || n.as_bytes().get(1) == Some(&b':') && n.as_bytes()[0].is_ascii_alphabetic() || n.to_lowercase().ends_with(".gguf") }
fn no_gguf(n: &str) -> &str { if n.to_lowercase().ends_with(".gguf") { &n[..n.len() - 5] } else { n } }

/// The page of a model on the web, from its name alone: the repo it came from, or its page in Ollama's library. A name that says
/// no more than a file does gets a search for it. Only ever these few sites, so a name can't point anywhere else.
pub fn page(model: &str, server: &str) -> Value {
    let to = |url: String, site: &str| json!({ "url": url, "site": site });
    let search = |s: &str| if s.is_empty() { json!({}) } else { to(format!("{}/models?search={}", hub::SITE, py::quote(py::cut(s, 120), "")), "Hugging Face") };
    let two = |s: &str| { let p: Vec<&str> = s.split('/').collect(); (p.len() >= 2 && segment(p[0]) && segment(p[1])).then(|| to(format!("{}/{}/{}", hub::SITE, p[0], p[1]), "Hugging Face")) };
    let just = |s: &str| { let p: Vec<&str> = s.split('/').collect(); (p.len() == 2 && p.iter().all(|x| segment(x))).then(|| s.to_string()) };
    let after = |s: &str, p: &str| s.get(..p.len()).filter(|x| x.eq_ignore_ascii_case(p)).map(|_| s[p.len()..].to_string());
    let name = model.trim();
    if name.is_empty() { return json!({}) }
    let bare = |s: &str| s.split(':').next().unwrap_or_default().to_string();
    if let Some(rest) = after(name, "hf.co/").or_else(|| after(name, "huggingface.co/")) { return two(&bare(&rest)).unwrap_or_else(|| search(&rest)) }
    if is_path(name) { return search(no_gguf(name.rsplit(['/', '\\']).next().unwrap_or_default())) }
    let base = bare(name);
    match server {
        // It names a model after its file.
        "koboldcpp" if after(name, "koboldcpp/").is_some() => search(no_gguf(&after(name, "koboldcpp/").unwrap_or_default())),
        "docker" => just(&after(&base, "docker.io/").unwrap_or(base)).map_or(json!({}), |r| to(format!("https://hub.docker.com/r/{r}"), "Docker Hub")),
        // Named for people ("Llama 3 8B Instruct"), which a search finds.
        "gpt4all" => if base.trim().is_empty() { json!({}) } else { search(&base) },
        "ollama" => {
            let base = after(&base, "registry.ollama.ai/").unwrap_or(base);
            let base = after(&base, "ollama.com/").unwrap_or(base);
            let base = base.strip_prefix("library/").filter(|b| !b.contains('/')).unwrap_or(&base);
            if segment(base) { to(format!("https://ollama.com/library/{base}"), "Ollama") } else { just(base).map_or(json!({}), |r| to(format!("https://ollama.com/{r}"), "Ollama")) }
        }
        // vLLM serves a model by its Hugging Face name, and llama.cpp does with a size after a colon. LM Studio's are close to one.
        _ => two(&base).unwrap_or_else(|| if segment(&base) { search(&base) } else { json!({}) }),
    }
}

/// A name reduced to letters and digits, without the words that only say it is a GGUF or which size.
fn plain(s: &str) -> String {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:i?q\d(?:k[sml]|k|0|1|xs|xxs|s|m|l|nl)*|f16|bf16|f32)$").unwrap());
    let t: String = s.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    SIZE.replace(t.strip_suffix("gguf").unwrap_or(&t), "").into_owned()
}

fn biggest(all: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> { all.into_iter().filter_map(|p| Some((p.metadata().ok()?.len(), p))).reduce(|a, b| if b.0 > a.0 { b } else { a }).map(|(_, p)| p) }

/// The file under one of these folders whose name matches the model's, or whose folder does.
pub fn search_in(dirs: &[PathBuf], model: &str, depth: usize) -> Option<PathBuf> {
    let name = model.split(':').next().and_then(|m| m.split('@').next()).unwrap_or_default();
    let want = plain(name.rsplit(['/', '\\']).next().unwrap_or_default());
    if want.len() < 3 { return None }
    fn walk(at: &Path, left: usize, want: &str, second: &mut Option<PathBuf>) -> Option<PathBuf> {
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        for f in fs::read_dir(at).ok()?.flatten() {
            let (p, n) = (f.path(), f.file_name().to_string_lossy().to_lowercase());
            let Ok(kind) = f.file_type() else { continue };
            if kind.is_dir() { dirs.push(p) }
            // A link to a folder is not gone into.
            else if (n.ends_with(".gguf") || n.ends_with(".safetensors")) && !n.starts_with("mmproj") && !(kind.is_symlink() && p.is_dir()) { files.push(p) }
        }
        if let Some(f) = files.iter().find(|f| f.file_stem().is_some_and(|s| plain(&s.to_string_lossy()) == want)) { return Some(f.clone()) }
        if second.is_none() && !files.is_empty() && at.file_name().is_some_and(|n| plain(&n.to_string_lossy()) == want) { *second = biggest(files) }
        if left == 0 { return None }
        dirs.iter().find_map(|d| walk(d, left - 1, want, second))
    }
    let mut second = None;
    dirs.iter().find_map(|d| walk(d, depth, &want, &mut second)).or(second)
}

fn lmstudio_dirs() -> Vec<PathBuf> {
    let own = py::read(&home().join(".lmstudio").join("settings.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["downloadsFolder"].as_str().filter(|f| !f.is_empty()).map(PathBuf::from));
    own.into_iter().chain([dir("", ".lmstudio/models"), dir("", ".cache/lm-studio/models")]).collect()
}
fn jan_dirs() -> Vec<PathBuf> {
    [dir("APPDATA", "AppData/Roaming").join("Jan").join("data"), dir("", "Library/Application Support/Jan/data"), dir("", ".local/share/Jan/data")].into_iter().map(|d| d.join("llamacpp").join("models")).chain([dir("", "jan/models")]).collect()
}
fn gpt4all_dir() -> Option<PathBuf> { [local().join("nomic.ai").join("GPT4All"), dir("", "Library/Application Support/nomic.ai/GPT4All"), dir("", ".local/share/nomic.ai/GPT4All")].into_iter().find(|d| d.is_dir()) }
fn hub_dirs() -> Vec<PathBuf> { vec![dir("HF_HOME", ".cache/huggingface").join("hub"), local().join("llama.cpp"), dir("", ".cache/llama.cpp")] }
/// Where Ollama keeps what it downloads.
pub fn ollama_dir() -> PathBuf { dir("OLLAMA_MODELS", ".ollama/models") }

/// The app's own folder of models for a server that reads one.
pub fn folder_of(server: &str) -> Option<PathBuf> {
    match server { "ollama" => vec![ollama_dir()], "lmstudio" => lmstudio_dirs(), "jan" => jan_dirs(), "gpt4all" => gpt4all_dir().into_iter().collect(), "llamacpp" => Vec::new(), _ => hub_dirs() }.into_iter().find(|d| d.is_dir())
}
pub fn lmstudio_folder() -> Option<PathBuf> { lmstudio_dirs().into_iter().find(|d| d.is_dir()) }

/// Where a model of one of the servers that keep files of their own is.
fn file_of(server: &str, name: &str) -> Option<PathBuf> {
    match server {
        "lmstudio" => return search_in(&lmstudio_dirs(), name, 3),
        "jan" => return search_in(&jan_dirs(), name, 3),
        // Its names are for people, not files: the folder they are all in is the best answer.
        "gpt4all" => return gpt4all_dir().map(|d| search_in(std::slice::from_ref(&d), name, 3).unwrap_or(d)),
        "koboldcpp" => {
            let stem = if name.to_lowercase().starts_with("koboldcpp/") { &name[10..] } else { name };
            return search_in(&["Downloads", "Desktop", "Documents", "models"].map(|d| home().join(d)), stem, 3)
        }
        "vllm" => if let [org, repo] = name.split(':').next().unwrap_or_default().split('/').collect::<Vec<_>>()[..] { let d = hub_dirs()[0].join(format!("models--{org}--{repo}")); if d.is_dir() { return Some(d) } },
        _ => {}
    }
    search_in(&hub_dirs(), name, 4)
}

impl Here {
    /// Where the app keeps the model files it downloads.
    pub fn folder(&self) -> std::io::Result<PathBuf> { let d = self.paths.data.join("models"); fs::create_dir_all(&d)?; Ok(d) }

    /// The file of a model llama.cpp runs, in the app's folder: loose, or in a folder of its own with its vision part.
    fn own_file(&self, model: &str) -> Option<PathBuf> {
        if model.is_empty() || model.starts_with('.') || model.contains(['/', '\\', ':']) { return None }
        let d = self.folder().ok()?;
        let loose = d.join(format!("{model}.gguf"));
        if loose.is_file() { return Some(loose) }
        biggest(fs::read_dir(d.join(model)).ok()?.flatten().map(|f| f.path()).filter(|p| p.extension() == Some(OsStr::new("gguf")) && !p.file_name().is_some_and(|n| hub::is_vision(&n.to_string_lossy()))))
    }

    /// The same, else wherever the server itself says it is, else whatever in the app's folder has its name.
    pub async fn file_model(self: &Arc<Self>, model: &str, base: &str) -> Option<PathBuf> {
        if model.is_empty() || model.starts_with('.') { return None }
        let (h, m) = (self.clone(), model.to_string());
        if let Some(p) = aside(move || Ok(h.own_file(&m))).await.ok()? { return Some(p) }
        if !base.is_empty() && let Some(v) = get_json(&format!("{}/models", normal(base)), 2.0, "").await {
            let args = v["data"].as_array().into_iter().flatten().filter(|m| m["id"] == model).find_map(|m| { let a = m["status"]["args"].as_array()?; a.get(a.iter().position(|x| x == "--model")? + 1)?.as_str().map(PathBuf::from) });
            if args.is_some() { return args }
        }
        let (h, m) = (self.clone(), model.to_string());
        aside(move || Ok(h.folder().ok().and_then(|d| search_in(&[d], &m, 3)))).await.ok()?
    }

    /// How big each model in the app's folder is, its vision part counted with it.
    pub fn file_sizes(&self) -> IndexMap<String, i64> {
        let mut all: Vec<PathBuf> = self.folder().and_then(fs::read_dir).into_iter().flatten().flatten().map(|f| f.path()).collect();
        all.sort();
        let size = |p: &Path| p.metadata().map_or(0, |m| m.len() as i64);
        let text = |p: Option<&OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
        all.iter().filter_map(|p| {
            if p.is_file() { return (text(p.extension()).eq_ignore_ascii_case("gguf") && !hub::is_vision(&text(p.file_name()))).then(|| (text(p.file_stem()), size(p))) }
            let files: Vec<PathBuf> = fs::read_dir(p).ok()?.flatten().map(|f| f.path()).filter(|f| f.extension() == Some(OsStr::new("gguf"))).collect();
            (!files.is_empty() && !text(p.file_name()).starts_with('.')).then(|| (text(p.file_name()), files.iter().map(|f| size(f)).sum()))
        }).collect()
    }

    /// Where the weights of a model are on this computer, when that can be known. Ollama says so itself, and a server started on
    /// a file by its path names it outright; the rest keep files in folders of their own, which are searched by name.
    pub async fn model_file(self: &Arc<Self>, model: &str, base: &str) -> Option<PathBuf> {
        let (name, server) = (model.trim().to_string(), self.server_for(base));
        if name.is_empty() { return None }
        if server == "ollama" { return ollama_file(&name, base).await }
        if is_path(&name) { let p = name.strip_prefix("~/").map_or_else(|| PathBuf::from(&name), |r| home().join(r)); return p.exists().then_some(p) }
        if server == "llamacpp" && let Some(p) = self.file_model(&name, base).await { return Some(p) }
        aside(move || Ok(file_of(server, &name))).await.ok()?
    }
}

/// Ollama keeps the weights in a file named by what is in it, and says which. One that can see has two, and the weights are the
/// big one.
async fn ollama_file(model: &str, base: &str) -> Option<PathBuf> {
    let ask = http::Body::Json(json!({ "model": model, "name": model }).to_string());
    let v = http::ask_as(Method::POST, &format!("{}/api/show", root(base)), &[], Some(ask), Duration::from_secs(5)).await.ok().filter(|a| a.status < 300)?.json().ok()?;
    biggest(v["modelfile"].as_str()?.lines().filter_map(|l| l.strip_prefix("FROM ")).map(|p| PathBuf::from(p.trim().trim_matches('"'))).filter(|p| p.is_file()))
}

/// Opens the file manager on this file, or on this folder.
pub async fn show(path: &Path) -> Result<(), String> {
    let p = path.to_string_lossy().into_owned();
    if p.is_empty() || p.contains('"') || !path.exists() { return Err(p) }
    let what = if path.is_dir() || !cfg!(target_os = "linux") { path } else { path.parent().unwrap_or(path) };
    #[cfg(windows)]
    let mut cmd = { let mut c = machine::quiet("explorer"); c.raw_arg(if path.is_dir() { format!("\"{p}\"") } else { format!("/select,\"{p}\"") }); let _ = what; c };
    #[cfg(not(windows))]
    let mut cmd = { let mut c = machine::quiet(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }); if cfg!(target_os = "macos") { c.arg("-R"); } c.arg(what); c };
    // Waited for behind this, so that nothing of it is left once it has ended.
    let mut run = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| py::os_error(&e))?;
    tokio::spawn(async move { let _ = run.wait().await; });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        assert_eq!((normal(" localhost:11434/ "), normal(""), root("http://x/v1/"), root("http://x/engines/v1")), ("http://localhost:11434/v1".into(), "http://127.0.0.1:11434/v1".into(), "http://x", "http://x/engines"));
        assert!(on_this_computer("localhost:1") && on_this_computer("http://[::1]:5/v1") && !on_this_computer("192.168.1.5:11434") && !on_this_computer("https://localhost.example"));
        assert_eq!((port("https://x"), port("http://x:0"), port("http://x:99999")), (Some(443), Some(80), None));
        assert_eq!((listens("http://127.0.0.1:8080/v1"), KNOWN.len()), ("127.0.0.1:8080", 12));
    }
    #[test]
    fn pages_on_the_web() {
        let p = |m: &str, s: &str| page(m, s)["url"].as_str().unwrap_or("").trim_start_matches("https://").to_string();
        assert_eq!(p("hf.co/a/b:Q4", "ollama"), "huggingface.co/a/b");
        assert_eq!(p("HF.co/only one", "ollama"), "huggingface.co/models?search=only%20one");
        assert_eq!((p("llama3:8b", "ollama"), p("library/llama3", "ollama"), p("me/mine", "ollama"), p("registry.ollama.ai/library/x", "ollama"), p("a/b/c", "ollama")), ("ollama.com/library/llama3".into(), "ollama.com/library/llama3".into(), "ollama.com/me/mine".into(), "ollama.com/library/x".into(), "".into()));
        assert_eq!((p(r"C:\m\a b.GGUF", "lmstudio"), p("koboldcpp/x-é.gguf", "koboldcpp"), p("koboldcpp/x y", "koboldcpp")), ("huggingface.co/models?search=a%20b".into(), "huggingface.co/models?search=x-%C3%A9".into(), "huggingface.co/models?search=x%20y".into()));
        assert_eq!((p("docker.io/ai/q", "docker"), p("ai", "docker"), p("Llama 3 8B", "gpt4all"), p("org/m:Q4", "vllm"), p("just-this", "llamacpp"), p("two words", "llamacpp"), p(".gguf", "ollama")),
            ("hub.docker.com/r/ai/q".into(), "".into(), "huggingface.co/models?search=Llama%203%208B".into(), "huggingface.co/org/m".into(), "huggingface.co/models?search=just-this".into(), "".into(), "".into()));
    }
    #[test]
    fn a_file_by_its_name() {
        assert_eq!((plain("Qwen3-8B-Q4_K_M.gguf"), plain("Llama_3.1-IQ4_XS"), plain("x-BF16-GGUF")), ("qwen38b".into(), "llama31".into(), "x".into()));
        let d = env::temp_dir().join(format!("find-{}", std::process::id()));
        for f in ["org/Thing-7B-GGUF/thing.part.gguf", "org/Thing-7B-GGUF/big.gguf", "a/b/c/d/Deep-Q8_0.gguf", "org/Other-Q4_0.gguf", "org/mmproj-Alone.gguf"] { let f = d.join(f); fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(&f, if f.ends_with("big.gguf") { "xx" } else { "x" }).unwrap(); }
        let got = |m: &str, n| search_in(std::slice::from_ref(&d), m, n).map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!((got("org/other:latest", 3), got("Thing-7B", 3), got("deep", 3), got("deep", 4), got("mmproj-alone", 3), got("ab", 3)), (Some("Other-Q4_0.gguf".into()), Some("big.gguf".into()), None, Some("Deep-Q8_0.gguf".into()), None, None));
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn which_llama() { assert!(is_llama(Path::new(r"C:\x\Llama.exe")) && is_llama(Path::new("/x/llama")) && !is_llama(Path::new("/x/llama-server")) && !is_llama(Path::new("/llama/x"))) }
}
