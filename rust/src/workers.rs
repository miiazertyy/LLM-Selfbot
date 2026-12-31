//! The accounts' processes (app/web/supervisor.py): started, asked to log out before they are ended, and started again when
//! they crash, later each time. Nothing here looks around every second: a task waits for each one to end.
use crate::{accounts::{self, real}, bridge::{self, Bridge}, chats::Chats, clock, config, control::Control, env, ipc, link, logs::Logs, online::Online, paths::{Paths, write_whole}, personas, py};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashSet}, fs, io::{self, Read}, path::PathBuf, process::{ExitStatus, Stdio}, sync::{Arc, Mutex, MutexGuard, OnceLock}, time::Duration};
use tokio::{process::{Child as Process, Command}, sync::{mpsc, oneshot, watch}, task::{JoinHandle, JoinSet, spawn_blocking}, time::{sleep, timeout}};

/// More than these is a mistake: it gives up instead of starting them forever.
const RESTARTS: u32 = 10;
const CHILDREN: usize = 32;
/// A line longer than this is cut: something that never ends one must not fill the memory.
const LINE: usize = 16 << 20;

/// In seconds: the first wait after a crash is twice `first`. Shorter in the tests.
#[derive(Clone, Copy)]
struct Pace { first: f64, most: f64, stable: f64, log_out: f64, end: f64 }

/// What starts this same app as something else: `argv --role discord --account 1`.
pub struct How { pub argv: Vec<String>, pub cwd: PathBuf }

/// One there should be.
pub struct Planned { pub id: String, role: &'static str, account: Option<u32>, label: String }

#[derive(Clone, Copy, PartialEq)]
enum State { Stopped, Starting, Running, Crashing }
enum End { Ask, Now }

/// An account: a process of its own, or a task in this one (bridge/), which costs a hundredth of the memory.
enum Runs { Process(Box<Process>), Here(JoinHandle<i32>, Option<oneshot::Sender<()>>) }

impl Runs {
    async fn over(&mut self) -> i32 { match self { Runs::Process(p) => p.wait().await.map_or(-1, code), Runs::Here(run, _) => run.await.unwrap_or(-1) } }
    fn end(&mut self, how: End) {
        match (self, how) {
            (Runs::Process(p), how) => end(p, how),
            (Runs::Here(_, stop), End::Ask) => if let Some(stop) = stop.take() { let _ = stop.send(()); },
            (Runs::Here(run, _), End::Now) => run.abort(),
        }
    }
}

struct Child {
    role: &'static str, account: Option<u32>, label: String,
    state: State, restarts: u32, wait: f64, started: f64, retry: f64,
    /// Stopped on purpose.
    stop: bool,
    /// Which start this is: what waits for an older one is over.
    turn: u64,
    pid: Option<u32>,
    alive: Option<(mpsc::UnboundedSender<End>, watch::Receiver<bool>)>,
}

#[derive(Default)]
struct All {
    children: IndexMap<String, Child>,
    running: bool,
    /// The socials that were on when last looked at: as the app opened, then at each switch.
    seen: Option<Vec<&'static str>>,
    /// Stopped because their social was switched off: they start again with it.
    off: HashSet<String>,
}

pub struct Workers { paths: Paths, logs: Arc<Logs>, chats: Arc<Chats>, how: How, pace: Pace, all: Mutex<All>,
    /// What the accounts in here answer with. It is made after this.
    pub online: OnceLock<Arc<Online>>,
}

impl Workers {
    pub fn new(paths: Paths, logs: Arc<Logs>, chats: Arc<Chats>, how: How) -> Self {
        let set: Vec<f64> = std::env::var("LLMSELFBOT_PACE").unwrap_or_default().split(',').filter_map(|n| n.parse().ok()).collect();
        let pace = match set[..] { [first, most, stable, log_out, end] => Pace { first, most, stable, log_out, end }, _ => Pace { first: 5.0, most: 300.0, stable: 60.0, log_out: 6.0, end: 5.0 } };
        Workers { paths, logs, chats, how, pace, all: Mutex::default(), online: OnceLock::new() }
    }

    fn all(&self) -> MutexGuard<'_, All> { self.all.lock().unwrap_or_else(|e| e.into_inner()) }
    fn say(&self, text: &str, level: Option<&str>) { self.logs.add("supervisor", text, level) }

    /// The ones the settings and the keys say there should be.
    pub fn planned(&self) -> Vec<Planned> {
        let on = config::socials_on(&self.paths);
        let mut out: Vec<Planned> = accounts::all(&self.paths).into_iter().filter(|(p, _)| on.contains(&p.id))
            .flat_map(|(p, n)| (1..=n).map(move |i| Planned { id: format!("{}_{i}", p.id), role: p.id, account: Some(i), label: format!("{} #{i}", p.name) })).collect();
        // The bot that controls the app: both halves of it have to be real.
        let (v, set) = (env::read(&self.paths), config::base(&self.paths).ok());
        let wanted = set.as_deref().and_then(|s| config::get(s, "services.telegram.enabled")).is_none_or(py::truthy);
        if wanted && real(&v, "TELEGRAM_BOT_TOKEN").is_some() && real(&v, "TELEGRAM_OWNER_ID").and_then(|i| i.parse::<i64>().ok()).is_some_and(|i| i != 0) {
            out.push(Planned { id: "telegram".into(), role: "telegram", account: None, label: "Telegram".into() });
        }
        out
    }

    // ── The ones that wait for a person to sign them in: on the disk, or the app opened again would start them ──────────
    fn waiting(&self) -> BTreeSet<String> { fs::read(self.paths.data.join("needs_sign_in.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

    fn mark(&self, id: &str, waits: bool) {
        let mut all = self.waiting();
        if if waits { all.insert(id.into()) } else { all.remove(id) } { let _ = write_whole(&self.paths.data.join("needs_sign_in.json"), json!(all).to_string()); }
    }

    fn pid_file(&self, role: &str, account: Option<u32>) -> PathBuf { self.paths.data.join("ipc").join(format!("pid_{role}_{}", account.map_or("x".into(), |n| n.to_string()))) }

    /// Started by a person, so it doesn't wait for one any more and its crashes are counted afresh.
    pub async fn start(self: &Arc<Self>, id: String) -> Value {
        let me = self.clone();
        let got = spawn_blocking(move || me.start_now(&id)).await.unwrap_or_default();
        self.tell_down();
        got
    }

    fn start_now(self: &Arc<Self>, id: &str) -> Value {
        self.mark(id, false);
        let known = self.all().children.contains_key(id);
        let new = if known { None } else { self.planned().into_iter().find(|p| p.id == id) };
        let mut all = self.all();
        if let Some(p) = new { all.add(p) }
        let Some(c) = all.children.get_mut(id) else { return json!({ "ok": false, "reason": format!("unknown child {id}") }) };
        if c.alive.is_some() { return json!({ "ok": true, "state": "running" }) }
        (c.stop, c.restarts, c.wait) = (false, 0, self.pace.first);
        self.launch(&mut all, id);
        json!({ "ok": true, "state": all.children[id].state.word() })
    }

    fn launch(self: &Arc<Self>, all: &mut All, id: &str) {
        let alive = all.children.values().filter(|c| c.alive.is_some()).count();
        let c = &mut all.children[id];
        c.turn += 1;
        if alive >= CHILDREN {
            c.state = State::Stopped;
            return self.say(&format!("Refusing to start {}: {alive} workers already running (limit {CHILDREN})", c.label), Some("error"));
        }
        let (turn, first) = (c.turn, self.pace.stable);
        match self.one(id, c.role, c.account) {
            Ok(one) => {
                let pid = if let Runs::Process(p) = &one { p.id() } else { None };
                let (end, ends) = mpsc::unbounded_channel();
                let (over, ended) = watch::channel(false);
                (c.state, c.started, c.pid, c.alive) = (State::Starting, clock::now(), pid, Some((end, ended)));
                self.say(&format!("{} started{}", c.label, pid.map(|n| format!(" (pid {n})")).unwrap_or_default()), None);
                let (me, id) = (self.clone(), id.to_string());
                tokio::spawn(async move { let code = me.wait(&id, turn, first, one, ends).await; me.ended(&id, turn, code); let _ = over.send(true); me.tell_down(); });
            }
            Err(e) => {
                self.say(&format!("{} failed to start: {e}", c.label), Some("error"));
                self.crashed(id, c, None);
            }
        }
    }

    fn one(self: &Arc<Self>, id: &str, role: &str, account: Option<u32>) -> io::Result<Runs> {
        if account.is_none() && bridge::here("control") {
            let (paths, logs, (stop, stopped)) = (self.paths.clone(), self.logs.clone(), oneshot::channel::<()>());
            return Ok(Runs::Here(tokio::spawn(async move {
                let Ok(Some(bot)) = spawn_blocking(move || Control::new(paths, logs)).await else { return 0 };
                bot.run(async { if stopped.await.is_err() { std::future::pending().await } }).await
            }), Some(stop)));
        }
        let Some(((kind, n), online)) = bridge::ours(role).zip(account).zip(self.online.get()) else { return self.process(id, role, account).map(|p| Runs::Process(Box::new(p))) };
        let (chats, child, (stop, stopped)) = (self.chats.clone(), id.to_string(), oneshot::channel::<()>());
        let bridge = Bridge::new(kind, n, online.clone(), self.logs.clone(), Box::new(move |v| chats.heard(&child, v)));
        // Never told to stop is not the same as told to.
        Ok(Runs::Here(tokio::spawn(bridge.run(async { if stopped.await.is_err() { std::future::pending().await } })), Some(stop)))
    }

    fn process(self: &Arc<Self>, id: &str, role: &str, account: Option<u32>) -> io::Result<Process> {
        // What it prints and its errors are one thing, in the order they came.
        let (out, to) = io::pipe()?;
        let mut cmd = Command::new(&self.how.argv[0]);
        cmd.args(&self.how.argv[1..]).args(["--role", role]).current_dir(&self.how.cwd).env("LLMSELFBOT_CHILD", "1").env_remove("LLMSELFBOT_FRONT").env_remove("LLMSELFBOT_ARGV").env_remove("LLMSELFBOT_TOLD")
            .stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to);
        if let Some(n) = account { cmd.args(["--account", &n.to_string()]); }
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // no console window
        let p = cmd.spawn()?;
        // The command has the other end of the pipe until it is gone: without this, reading would never end.
        drop(cmd);
        if let Some(pid) = p.id() { let f = self.pid_file(role, account); let _ = fs::create_dir_all(self.paths.data.join("ipc")).and_then(|_| fs::write(f, pid.to_string())); }
        let (me, id) = (self.clone(), id.to_string());
        std::thread::Builder::new().name(format!("log-{id}")).stack_size(256 << 10).spawn(move || me.listen(&id, out))?;
        Ok(p)
    }

    /// Everything it prints: a line of the log, or something it says to the app.
    fn listen(&self, id: &str, mut out: impl Read) {
        let (mut line, mut piece) = (Vec::new(), [0; 8192]);
        while let Ok(n @ 1..) = out.read(&mut piece) {
            let mut rest = &piece[..n];
            while let Some(i) = rest.iter().position(|c| matches!(c, b'\n' | b'\r')) {
                line.extend_from_slice(&rest[..i]);
                self.heard(id, &String::from_utf8_lossy(&line));
                line.clear();
                rest = &rest[i + 1..];
            }
            if line.len() < LINE { line.extend_from_slice(rest) }
        }
        self.heard(id, &String::from_utf8_lossy(&line));
    }

    fn heard(&self, id: &str, line: &str) {
        let Some((what, said)) = line.strip_prefix('\x1e').and_then(|l| l.split_once(' ')) else { return self.logs.add(id, line, None) };
        let v: Value = serde_json::from_str(said).unwrap_or_default();
        match what {
            "THINK" => if let Some(text) = v.as_object().map(|t| py::text_or_empty(t.get("text").unwrap_or(&Value::Null))) {
                let model = py::text_or_empty(&v["model"]);
                self.logs.add(id, &format!("Thinking{}\n{text}", if model.is_empty() { String::new() } else { format!(" ({model})") }), Some("think"));
            },
            "CHAT" => self.chats.heard(id, v),
            "MODEL" | "WORK" | "USE" => if let Value::Object(mut e) = v { e.insert("target".into(), id.into()); self.logs.event(&what.to_lowercase(), &e.into()) },
            _ => self.logs.add(id, line, None),
        }
    }

    /// Until it ends, by itself or because it is told to.
    async fn wait(&self, id: &str, turn: u64, stable: f64, mut one: Runs, mut ends: mpsc::UnboundedReceiver<End>) -> i32 {
        let settled = sleep(Duration::from_secs_f64(stable));
        tokio::pin!(settled);
        let mut new = true;
        loop {
            tokio::select! {
                code = one.over() => return code,
                Some(how) = ends.recv() => one.end(how),
                _ = &mut settled, if new => {
                    new = false;
                    if let Some(c) = self.all().children.get_mut(id).filter(|c| c.turn == turn && c.state == State::Starting) { (c.state, c.wait, c.restarts) = (State::Running, self.pace.first, 0) }
                }
            }
        }
    }

    fn ended(self: &Arc<Self>, id: &str, turn: u64, code: i32) {
        let mut all = self.all();
        let running = all.running;
        let Some(c) = all.children.get_mut(id).filter(|c| c.turn == turn) else { return };
        c.alive = None;
        // Its number may be another program's by the next time the app opens.
        let _ = fs::remove_file(self.pid_file(c.role, c.account));
        if c.stop || !running { c.state = State::Stopped; return }
        // The control bot said why it can't, and would only say it again.
        if code == 0 && c.account.is_none() { (c.stop, c.state) = (true, State::Stopped); return }
        // It was asked to start again (/restart), and did what it had to first.
        if code == bridge::AGAIN { return self.launch(&mut all, id) }
        if code == bridge::SIGN_IN {
            (c.stop, c.state) = (true, State::Stopped);
            self.mark(id, true);
            self.say(&format!("{} needs you to sign it in again. It was left stopped: trying again by itself would only log in again and again.", c.label), Some("error"));
            return self.alert(c, &format!("{} needs you", c.label), "Its login was refused. Sign it in again from Accounts, then start it.");
        }
        self.crashed(id, c, Some(code));
    }

    fn crashed(self: &Arc<Self>, id: &str, c: &mut Child, code: Option<i32>) {
        c.restarts += 1;
        if c.restarts > RESTARTS {
            (c.stop, c.state) = (true, State::Stopped);
            self.say(&format!("{} crashed {} times, giving up. Check the logs and start it again from the UI.", c.label, c.restarts), Some("error"));
            return self.alert(c, &format!("{} stopped", c.label), &format!("It crashed {} times in a row, so it was left stopped. Start it again from the panel.", c.restarts));
        }
        c.wait = (c.wait * 2.0).min(self.pace.most);
        (c.state, c.retry) = (State::Crashing, clock::now() + c.wait);
        if let Some(code) = code {
            self.say(&format!("{} exited (code {code}), restart #{}/{RESTARTS} in {}s", c.label, c.restarts, c.wait as u64), Some("error"));
            // Once in a row of them: one can be a blip, two are not.
            if c.restarts == 2 { self.alert(c, &format!("{} keeps restarting", c.label), &format!("It stopped twice (exit code {code}). It is being restarted; the logs say why.")) }
        }
        let (me, id, turn, wait) = (self.clone(), id.to_string(), c.turn, c.wait);
        tokio::spawn(async move {
            sleep(Duration::from_secs_f64(wait)).await;
            let _ = spawn_blocking(move || {
                let mut all = me.all();
                if all.running && all.children.get(&id).is_some_and(|c| c.turn == turn && c.state == State::Crashing && !c.stop) { me.launch(&mut all, &id) }
            }).await;
        });
    }

    /// For the control bot, which looks in each account's commands for these.
    fn alert(&self, c: &Child, title: &str, detail: &str) {
        let Some((p, n)) = accounts::platform(c.role).zip(c.account) else { return };
        let wanted = config::base(&self.paths).ok().as_deref().and_then(|s| config::get(s, "notifications.telegram_crash_alerts")).is_none_or(py::truthy);
        if wanted { ipc::send(&self.paths, &p.target(n), "send_error_notification", json!({ "title": title, "detail": detail, "kind": "crash" })); }
    }

    /// It is asked to log out first: ended on the spot, an account goes on showing as online for a minute.
    pub async fn stop(self: &Arc<Self>, id: &str) -> Value {
        let got = self.stop_now(id).await;
        self.tell_down();
        got
    }

    async fn stop_now(&self, id: &str) -> Value {
        let (role, account, label, alive) = {
            let mut all = self.all();
            let Some(c) = all.children.get_mut(id) else { return json!({ "ok": false, "reason": format!("unknown child {id}") }) };
            c.stop = true;
            // One that waits to be started again doesn't any more.
            if c.alive.is_none() { (c.turn, c.state) = (c.turn + 1, State::Stopped) }
            (c.role, c.account, c.label.clone(), c.alive.clone())
        };
        let mut clean = false;
        if let Some((end, mut ended)) = alive {
            let mut gone = async |secs: f64| timeout(Duration::from_secs_f64(secs), ended.wait_for(|e| *e)).await.is_ok();
            if let Some((p, n)) = accounts::platform(role).zip(account) {
                let paths = self.paths.clone();
                clean = spawn_blocking(move || ipc::send(&paths, &p.target(n), "shutdown", json!({}))).await.is_ok_and(|s| s.is_some()) && gone(self.pace.log_out).await;
            }
            if !clean {
                let _ = end.send(End::Ask);
                if !gone(self.pace.end).await {
                    let _ = end.send(End::Now);
                    if !gone(self.pace.end).await { self.say(&format!("{label} would not exit"), Some("error")) }
                }
            }
        }
        let _ = fs::remove_file(self.pid_file(role, account));
        if let Some(c) = self.all().children.get_mut(id) { c.state = State::Stopped }
        self.say(&format!("{label} stopped {}", if clean { "(logged out cleanly)" } else { "(forced)" }), None);
        json!({ "ok": true, "clean": clean })
    }

    pub async fn restart(self: &Arc<Self>, id: String) -> Value { self.stop_now(&id).await; self.start(id).await }

    /// Ends what a run of the app that was killed left behind: they keep their accounts online, answering from an app that is gone.
    pub fn sweep(&self) {
        let ours: Vec<u32> = self.all().children.values().filter(|c| c.alive.is_some()).filter_map(|c| c.pid).collect();
        for f in fs::read_dir(self.paths.data.join("ipc")).into_iter().flatten().flatten().map(|e| e.path()) {
            if !f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("pid_")) { continue }
            let Some(pid) = fs::read_to_string(&f).ok().and_then(|t| t.trim().parse::<u32>().ok()).filter(|p| *p > 0 && !ours.contains(p)) else { continue };
            if left_over(pid, &self.how.argv[0]) { self.say(&format!("Killed stale worker from a previous run (pid {pid})"), None) }
            let _ = fs::remove_file(f);
        }
    }

    /// As the app opens. The ones waiting for a sign-in stay stopped, and those in `not`.
    pub async fn start_all(self: &Arc<Self>, not: &Value) {
        let (me, not) = (self.clone(), not.clone());
        let _ = spawn_blocking(move || {
            { let mut all = me.all(); all.running = true; all.seen = Some(config::socials_on(&me.paths)); }
            let waiting = me.waiting();
            for p in me.planned() {
                let (id, label) = (p.id.clone(), p.label.clone());
                { let mut all = me.all(); if !all.children.contains_key(&id) { all.add(p) } }
                if waiting.contains(&id) { me.say(&format!("{label} was left stopped: it needs you to sign it in again on Accounts, then start it."), Some("warn")) }
                else if !not.as_array().is_some_and(|n| n.contains(&json!(id))) { me.start_now(&id); }
            }
        }).await;
        self.tell_down();
    }

    /// All at once: each takes seconds to log out.
    pub async fn stop_all(self: &Arc<Self>) {
        let ids: Vec<String> = { let mut all = self.all(); all.running = false; all.children.iter().filter(|(_, c)| c.state != State::Stopped).map(|(id, _)| id.clone()).collect() };
        self.stop_these(ids).await;
    }

    async fn stop_these(self: &Arc<Self>, ids: Vec<String>) {
        let mut each = JoinSet::new();
        for id in ids { let me = self.clone(); each.spawn(async move { me.stop_now(&id).await }); }
        while each.join_next().await.is_some() {}
    }

    /// A social was switched on or off: its accounts stop or start now. Back on, one that a person had stopped stays stopped, and
    /// so does one that was added and never started.
    pub async fn socials(self: &Arc<Self>) -> Value {
        let me = self.clone();
        let (on, planned, waiting) = spawn_blocking(move || (config::socials_on(&me.paths), me.planned(), me.waiting())).await.unwrap_or_default();
        let (mut stopping, mut starting, mut bot) = (Vec::new(), Vec::new(), false);
        {
            let mut all = self.all();
            let before = all.seen.take();
            for (id, c) in &all.children {
                if c.account.is_some() && !on.contains(&c.role) && (c.alive.is_some() || c.state == State::Crashing) { stopping.push(id.clone()) }
            }
            for p in planned {
                let back = before.as_ref().is_some_and(|b| !b.contains(&p.role)) && on.contains(&p.role);
                if p.account.is_none() || !back || waiting.contains(&p.id) { continue }
                match all.children.get(&p.id) {
                    None => { starting.push(p.id.clone()); all.add(p) }
                    Some(c) => if all.off.contains(&p.id) && c.alive.is_none() { starting.push(p.id) },
                }
            }
            // The control bot counts the accounts it can command as it starts.
            if before.is_some_and(|b| b != on) && all.running && all.children.get("telegram").is_some_and(|c| c.alive.is_some()) { bot = true }
            all.seen = Some(on);
        }
        self.stop_these(stopping.clone()).await;
        let running = { let mut all = self.all(); all.off.extend(stopping.iter().cloned()); for id in &starting { all.off.remove(id); } all.running };
        if running { for id in &starting { self.start(id.clone()).await; } }
        if bot { let me = self.clone(); tokio::spawn(async move { me.restart("telegram".into()).await }); }
        if !stopping.is_empty() || !starting.is_empty() {
            let what: Vec<String> = stopping.iter().map(|c| format!("stopped {c}")).chain(starting.iter().map(|c| format!("started {c}"))).collect();
            self.say(&format!("Socials switched: {}", what.join(", ")), None);
        }
        json!({ "stopped": stopping, "started": if running { starting } else { Vec::new() } })
    }

    /// Which were stopped on purpose: should this program ever have to be started again, they stay so.
    fn tell_down(&self) {
        let down: Vec<String> = self.all().children.iter().filter(|(_, c)| c.stop).map(|(id, _)| id.clone()).collect();
        link::say(&json!({ "down": down }));
    }

    /// Up, or on their way up.
    pub fn running(&self) -> Value { self.all().children.iter().filter(|(_, c)| c.state != State::Stopped).map(|(id, _)| id.clone()).collect() }

    pub fn runs(&self, id: &str) -> bool { self.all().children.get(id).is_some_and(|c| c.state != State::Stopped) }

    /// Says something to the accounts that run and speak as this persona, or to all of them. What they answer to it is nobody's.
    pub fn tell(&self, p: &Paths, persona: Option<&str>, cmd: &'static str, with: &Value) {
        let given = personas::assigned(p);
        for id in self.running().as_array().into_iter().flatten().filter_map(Value::as_str) {
            let Some((on, n)) = accounts::account(id) else { continue };
            if persona.is_some_and(|who| given.get(id).map_or(personas::DEFAULT, String::as_str) != who) { continue }
            let (p, t, with) = (p.clone(), on.target(n), with.clone());
            tokio::spawn(async move { ipc::ask(&p, &t, cmd, with, Duration::from_secs(6)).await });
        }
    }

    pub fn status(&self) -> Value {
        let now = clock::now();
        self.all().children.iter().map(|(id, c)| json!({
            "id": id, "role": c.role, "account": c.account, "label": c.label, "state": c.state.word(), "pid": c.pid, "restarts": c.restarts,
            "uptime": if c.state != State::Stopped && c.started > 0.0 { (now - c.started).round_ties_even() as i64 } else { 0 },
            // The page says "back in 40s" rather than just "crashing".
            "retry_in": (c.state == State::Crashing).then(|| (c.retry - now).round_ties_even().max(0.0) as i64),
            // Stopped because it crashed too often: the one that needs looking at.
            "gave_up": c.state == State::Stopped && c.restarts > RESTARTS,
        })).collect()
    }
}

impl All {
    fn add(&mut self, p: Planned) {
        self.children.insert(p.id, Child { role: p.role, account: p.account, label: p.label, state: State::Stopped, restarts: 0, wait: 0.0, started: 0.0, retry: 0.0, stop: false, turn: 0, pid: None, alive: None });
    }
}

impl State { fn word(self) -> &'static str { match self { State::Stopped => "stopped", State::Starting => "starting", State::Running => "running", State::Crashing => "crashing" } } }

/// As Python says it: one ended by a signal is that signal, below nothing.
pub fn code(s: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(n) = std::os::unix::process::ExitStatusExt::signal(&s) { return -n }
    s.code().unwrap_or(-1)
}

fn end(p: &mut Process, how: End) {
    #[cfg(unix)]
    if let (End::Ask, Some(pid)) = (&how, p.id()) { unsafe { libc::kill(pid as i32, libc::SIGTERM); } return }
    let _ = how;
    let _ = p.start_kill();
}

/// Ends it if it is one of the app's: a number of a run from before may be any program's by now.
#[cfg(unix)]
fn left_over(pid: u32, _exe: &str) -> bool {
    let ours = std::process::Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(" --role "));
    ours && unsafe { libc::kill(pid as i32, libc::SIGKILL) } == 0
}
#[cfg(windows)]
fn left_over(pid: u32, exe: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let run = |what: &str, args: &[&str]| std::process::Command::new(what).args(args).creation_flags(0x0800_0000).output();
    let (pid, exe) = (pid.to_string(), std::path::Path::new(exe).file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    let ours = run("tasklist", &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]).is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(&format!("\"{exe}\"")));
    // And what it started: its browser.
    ours && run("taskkill", &["/PID", &pid, "/F", "/T"]).is_ok_and(|o| o.status.success())
}
