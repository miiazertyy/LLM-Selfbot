//! One account of a platform that isn't Discord (app/platforms/snapchat_bridge.py): it stands between the runner, which has the
//! platform open, and the engine, which knows what to say. The runner leaves what came in in a file and says so over a socket,
//! and what goes out goes the same way. A task in this program, where it was a program of its own for every account.
mod commands;
mod desk;
mod feeds;
mod habits;
mod imessage;
mod instagram;
mod live;
mod nudges;
mod phone;
mod reddit;
mod replies;
mod runner;
mod said;
mod telegram;
mod tiktok;
mod wake;
mod web;
mod whatsapp;
mod x;

use crate::{accounts::{self, Platform}, chats::{keep, log}, clock, config, db, dice::Dice, engine::Engine, gallery::lock, hours, ipc, logs::Logs, online::Online, paths::{Paths, write_whole}, people, personas, py};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, future::Future, path::PathBuf, sync::{Arc, Mutex, OnceLock}, time::Duration};
use tokio::{sync::{Notify, Semaphore, mpsc, oneshot}, task::{JoinSet, spawn_blocking}, time::{sleep, timeout}};

/// What a platform's runner is, and what the platform has.
pub struct Kind {
    pub id: &'static str,
    /// What its settings begin with in the environment, and its program. None: this one has the platform open itself.
    env: &'static str, runner: &'static str,
    /// The platform's own chats, which are never answered.
    system: &'static [&'static str],
    /// The reactions it has. `any`: every other emoji too.
    reactions: &'static [&'static str], any: bool,
    /// What a picture is called where there is only room for words.
    photo: &'static str,
    /// It is a website, in a browser of its own.
    browser: bool,
}

/// What X's and Reddit's pickers open with.
const PICKER: &[&str] = &["❤️", "😂", "😮", "😢", "🔥", "👍", "👎"];

/// The platforms whose accounts run in here.
const KINDS: [Kind; 8] = [
    Kind { id: "snapchat", env: "SNAP", runner: "snapchat_runner.js", system: &["my ai", "team snapchat"], reactions: &["❤️", "😂", "🔥", "👍", "👎", "😰", "🤯", "❓"], any: false, photo: "📸 sent a snap", browser: true },
    // TikTok's twelve, and Instagram's six at a glance.
    Kind { id: "tiktok", env: "TIKTOK", runner: "tiktok_runner.js", system: &["tiktok", "system notifications", "notifications système"], reactions: &["❤️", "😂", "😡", "😭", "👍", "🤔", "🎉", "🤗", "😳", "😱", "🤪", "🙈"], any: false, photo: "📸 sent a photo", browser: true },
    Kind { id: "instagram", env: "INSTAGRAM", runner: "instagram_runner.js", system: &["instagram", "meta ai", "instagram user"], reactions: &["❤️", "😂", "😮", "😢", "😡", "👍"], any: true, photo: "📷 sent a photo", browser: true },
    Kind { id: "x", env: "X", runner: "x_runner.js", system: &["x", "twitter", "x support", "grok"], reactions: PICKER, any: true, photo: "🖼️ sent a photo", browser: true },
    // Its two bots write to everybody.
    Kind { id: "reddit", env: "REDDIT", runner: "reddit_runner.js", system: &["reddit", "reddit support", "redditcareresources", "automoderator", "u/reddit"], reactions: PICKER, any: true, photo: "🖼️ sent a photo", browser: true },
    Kind { id: "whatsapp", env: "WHATSAPP", runner: "whatsapp_runner.js", system: &["whatsapp", "0", "status"], reactions: &["👍", "❤️", "😂", "😮", "😢", "🙏"], any: true, photo: "📷 sent a photo", browser: false },
    // Its six tapbacks, and no other.
    Kind { id: "imessage", env: "IMESSAGE", runner: "", system: &[], reactions: &["❤️", "👍", "👎", "😂", "‼️", "❓"], any: false, photo: "📷 sent a photo", browser: false },
    Kind { id: "telegram", env: "TELEGRAM", runner: "", system: &["telegram"], reactions: &["👍", "👎", "❤️", "🔥", "🥰", "😁", "🤔", "😢"], any: true, photo: "📷 sent a photo", browser: false },
];

/// How an account of this platform runs in here, or nothing: it is the Python app's then. LLMSELFBOT_OURS says otherwise.
pub fn ours(id: &str) -> Option<&'static Kind> { KINDS.iter().find(|k| k.id == id).filter(|_| here(id)) }
/// The same of one that is no platform: "control", the bot that controls the app (control/).
pub fn here(id: &str) -> bool { std::env::var("LLMSELFBOT_OURS").map_or(true, |set| set.split(',').any(|s| s.trim() == id)) }

/// Whether that platform still goes through Node: a browser is driven by it, and so is what isn't in here yet.
pub fn on_node(id: &str) -> bool { ours(id).is_none_or(|k| k.browser && !WITHOUT_NODE.contains(&id)) }
/// These had a runner, and do without now.
const WITHOUT_NODE: [&str; 5] = ["whatsapp", "reddit", "x", "instagram", "tiktok"];

/// How it ends: its login was refused (started again it would only log in again and again, which gets accounts locked), its
/// runner stopped, or it was asked to start again.
pub const SIGN_IN: i32 = 4;
const STOPPED: i32 = 3;
pub const AGAIN: i32 = -1000;

/// How often files are looked at that others write without saying so.
const LOOK: f64 = 2.0;

pub type Tell = Box<dyn Fn(Value) + Send + Sync>;

#[derive(Default)]
struct Now {
    paused: bool, hunting: bool, quiet: HashSet<String>, ignored: HashSet<String>,
    /// Everyone who wrote since it started, by what they are called.
    names: IndexMap<String, String>,
    /// How the reply to each chat is coming along.
    replies: IndexMap<String, Value>,
    /// When a person last answered a chat themselves, and when they cancelled what the bot was going to say.
    by_hand: HashMap<String, f64>, cancelled: HashMap<String, f64>,
    calls: HashMap<String, f64>, asking: Vec<Value>,
    /// Where a picture can be sent: TikTok lets only some people do that, and the runner sees whether it is there.
    photos: HashSet<String>,
    /// The messages that are done with, the last 500.
    done: VecDeque<String>,
    /// The replies a person asked for, and how to stop them.
    jobs: HashMap<String, (u64, oneshot::Sender<()>)>, count: u64,
}

pub struct Bridge {
    on: &'static Platform, kind: &'static Kind, n: u32, id: String, log: i64,
    paths: Paths, logs: Arc<Logs>, engine: Arc<Engine>, tell: Tell,
    /// iMessage's iPhone, or its Mac once that is known.
    phone: Option<phone::Phone>, mac: OnceLock<Arc<imessage::There>>,
    /// WhatsApp's line.
    wa: OnceLock<Arc<whatsapp::There>>,
    /// The Chrome of one that is a website.
    web: OnceLock<Arc<web::Web>>,
    /// Held while something said goes into the chat log.
    keeps: Mutex<()>,
    /// The waits in a test are shorter.
    pace: f64,
    now: Mutex<Now>, dice: Mutex<Dice>, live: Mutex<live::Live>, visit: Mutex<live::Visit>,
    /// One reply at a time to a chat, and three at a time to all of them.
    doors: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>, slots: Semaphore,
    /// Something came in, and something has to go out (a runner looks for itself).
    came: Notify, go: Notify, line: Mutex<telegram::Line>, links: Mutex<Vec<(u64, mpsc::UnboundedSender<String>)>>, asked: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    /// Reading a file and writing it again is one step.
    files: Mutex<()>,
    jobs: Mutex<JoinSet<()>>, leave: mpsc::UnboundedSender<i32>, left: Mutex<Option<mpsc::UnboundedReceiver<i32>>>,
}

impl Bridge {
    pub fn new(kind: &'static Kind, n: u32, online: Arc<Online>, logs: Arc<Logs>, tell: Tell) -> Arc<Self> {
        let on = accounts::platform(kind.id).expect("a platform");
        let (id, (leave, left)) = (format!("{}_{n}", on.id), mpsc::unbounded_channel());
        let pace = crate::clock::waits();
        let phone = (on.id == "imessage" && crate::env::read(&online.ai.paths).get(&format!("IMESSAGE_SERVER_{n}")).cloned().or_else(|| std::env::var(format!("IMESSAGE_SERVER_{n}")).ok()).is_some_and(|s| s.trim().eq_ignore_ascii_case("phone"))).then(phone::Phone::default);
        Arc::new(Bridge {
            phone, mac: OnceLock::new(), wa: OnceLock::new(), web: OnceLock::new(), keeps: Mutex::default(), on, kind, n, log: log::account(on, n), paths: online.ai.paths.clone(), logs, engine: Arc::new(Engine::new(online, &id)), tell, pace, id,
            now: Mutex::default(), dice: Mutex::default(), live: Mutex::default(), visit: Mutex::default(), doors: Mutex::default(), slots: Semaphore::new(3), came: Notify::new(), go: Notify::new(), line: Mutex::default(), links: Mutex::default(), asked: Mutex::default(),
            files: Mutex::default(), jobs: Mutex::default(), leave, left: Mutex::new(Some(left)),
        })
    }

    /// What comes up, in the tests.
    pub fn lucky(&self, rolls: Vec<f64>) { self.engine.luck(rolls.clone()); *lock(&self.dice) = Dice::told(rolls) }

    /// Until it ends, by itself or because `stop` says so. How it ended, as a program would say it.
    pub async fn run(self: Arc<Self>, stop: impl Future<Output = ()>) -> i32 {
        let mut left = lock(&self.left).take().expect("run once");
        let target = self.on.target(self.n);
        self.say("Initialising…");
        // Of the one before, if it was ended on the spot: the runner would knock there.
        self.aside(|b| { let _ = fs::remove_file(b.file("port")); b.begin() }).await;
        let (here, asked) = ipc::listen(&self.paths, &target);
        let mut parts: JoinSet<()> = JoinSet::new();
        parts.spawn(self.clone().commands(asked));
        parts.spawn(self.clone().commands_left(here));
        let mut runner = None;
        if self.phone.is_some() {
            self.say(&format!("[iMessage] Account #{} reads through your iPhone: its Shortcuts automation sends each message here, and takes the answer back.", self.n));
            parts.spawn(self.clone().stays_here());
        } else if self.on.id == "telegram" {
            self.say("[Telegram] Signing in to its Telegram account.");
            parts.spawn(self.clone().telegram());
        } else if self.on.id == "imessage" {
            parts.spawn(self.clone().imessage());
        } else if self.by_itself() {
            match self.on.id { "whatsapp" => { parts.spawn(self.clone().whatsapp()); } "x" => { parts.spawn(self.clone().x()); } "instagram" => { parts.spawn(self.clone().instagram()); } "tiktok" => { parts.spawn(self.clone().tiktok()); } _ => { parts.spawn(self.clone().reddit()); } }
        } else {
            parts.spawn(self.clone().wake());
            runner = self.clone().start_runner().await;
        }
        self.say(&format!("Bridge ready, waiting for messages from {}", if self.kind.runner.is_empty() || self.by_itself() { self.on.name.into() } else { format!("the {} runner", self.on.name) }));
        let cfg = self.cfg().await.1;
        if config::get(&cfg, "bot.mood.enabled").is_none_or(py::truthy) {
            self.shift_mood(&cfg);
            self.say(&format!("Mood system active (current: {})", lock(&self.engine.mood).0));
            parts.spawn(self.clone().moods());
        }
        parts.spawn(self.clone().replies());
        parts.spawn(self.clone().clean_up());
        if self.phone.is_none() { parts.spawn(self.clone().nudges()); }
        tokio::pin!(stop);
        let code = tokio::select! {
            code = async { match &mut runner { Some(r) => r.ended().await, None => std::future::pending().await } } => {
                let name = self.on.name;
                if code == SIGN_IN { self.wrong(name, &format!("{name} needs you to sign it in again; it is not tried again by itself.")); SIGN_IN }
                else { self.wrong(name, &format!("The {name} runner stopped (code {code}); the account restarts.")); STOPPED }
            }
            code = left.recv() => code.unwrap_or(0),
            // None of them ever ends by itself, but for the socket when there can't be one.
            _ = async { while let Some(r) = parts.join_next().await { if r.is_err() { return } } } => { self.wrong(self.on.name, "The bridge hit an error it could not carry on from; it restarts."); 1 }
            _ = &mut stop => 0,
        };
        parts.abort_all();
        if let Some(r) = &mut runner { r.stop().await }
        self.leaves();
        lock(&self.jobs).abort_all();
        if let Some(wa) = self.wa.get() { wa.ends().await }
        if let Some(web) = self.web.get() { web.ends().await }
        let _ = fs::remove_file(self.file("port"));
        // What it was still writing down about someone.
        let _ = timeout(Duration::from_secs(2), self.engine.settle()).await;
        code
    }

    /// What it needs in the database, and whom it doesn't answer.
    fn begin(&self) {
        db::ready(&self.paths, &|line| self.logs.add(&self.id, line, None));
        let (d, t) = (db::open(&self.paths), self.on.table);
        keep::begin(&self.paths);
        let mut now = lock(&self.now);
        now.ignored = d.rows(&format!("SELECT id FROM ignored_users{t}"), (), |r| db::text(r, 0)).into_iter().collect();
        now.done = self.read("processed").as_array().into_iter().flatten().map(py::text).collect();
    }

    // ── What everything here uses ───────────────────────────────────────────────────────────────────────────────────────
    fn say(&self, text: &str) { for (i, line) in text.lines().enumerate() { self.logs.add(&self.id, &if i == 0 { format!("⚙ {line}") } else { line.to_string() }, None) } }
    fn wrong(&self, what: &str, why: &str) { self.logs.add(&self.id, &format!("✗ {what}: {why}"), Some("error")) }
    /// Somebody's words under a heading, a line of the log for each of theirs.
    fn quote(&self, heading: &str, words: &str) {
        self.logs.add(&self.id, heading, None);
        for (i, line) in words.lines().enumerate() { self.logs.add(&self.id, &if i == 0 { format!("  ▸ {line}") } else { line.to_string() }, None) }
    }
    fn tell(&self, what: Value) { (self.tell)(what) }

    /// With the disk or the database, away from where the others wait.
    async fn aside<T: Send + 'static>(self: &Arc<Self>, f: impl FnOnce(&Self) -> T + Send + 'static) -> T {
        let me = self.clone();
        match spawn_blocking(move || f(&me)).await { Ok(got) => got, Err(e) => std::panic::resume_unwind(e.into_panic()) }
    }
    /// Done meanwhile, and dropped when the account stops.
    fn meanwhile(&self, job: impl Future<Output = ()> + Send + 'static) {
        let mut all = lock(&self.jobs);
        while all.try_join_next().is_some() {}
        all.spawn(job);
    }
    async fn rest(&self, secs: f64) { sleep(Duration::from_secs_f64((secs * self.pace).max(0.0))).await }
    fn between(&self, low: f64, high: f64) -> f64 { lock(&self.dice).between(low, high) }
    fn roll(&self) -> f64 { lock(&self.dice).roll() }

    /// Whose settings go for it, and what they are.
    fn cfg_now(&self) -> (String, Arc<Value>) {
        let persona = personas::assigned(&self.paths).remove(&self.id).unwrap_or(personas::DEFAULT.into());
        match config::scoped(&self.paths, &persona) { Ok(got) => got, Err(_) => (persona, Arc::default()) }
    }
    async fn cfg(self: &Arc<Self>) -> (String, Arc<Value>) { self.aside(|b| b.cfg_now()).await }

    fn chat<'a>(&'a self, with: &'a str) -> log::Chat<'a> { log::Chat { p: &self.paths, account: self.log, with } }

    /// ipc/wa_incoming.json, and ipc/wa_incoming_2.json for the second account.
    fn file(&self, what: &str) -> PathBuf {
        let (n, end) = (if self.n == 1 { String::new() } else { format!("_{}", self.n) }, if what == "port" { "" } else { ".json" });
        self.paths.data.join("ipc").join(format!("{}_{what}{n}{end}", self.on.target))
    }
    fn read(&self, what: &str) -> Value { fs::read(self.file(what)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn write(&self, what: &str, v: &Value) { if let Err(e) = write_whole(&self.file(what), v.to_string()) { self.wrong(self.on.name, &format!("{what}: {e}")) } }
    /// Reads it, has it changed, and writes it when `f` says that it did.
    fn change<T: Default>(&self, what: &str, new: Value, f: impl FnOnce(&mut Value) -> Option<T>) -> Option<T> {
        let _one = lock(&self.files);
        let mut v = self.read(what);
        if std::mem::discriminant(&v) != std::mem::discriminant(&new) { v = new }
        let got = f(&mut v)?;
        self.write(what, &v);
        Some(got)
    }

    fn name_now(&self, chat: &str) -> String { lock(&self.now).names.get(chat).cloned().unwrap_or_default() }
    /// What a chat is called: as it wrote, on the runner's list, or as it was once.
    fn name(&self, chat: &str) -> String {
        let known = Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or_else(|| people::name(&self.paths, self.on, self.n, chat));
        if !known.is_empty() { return known }
        let old = db::open(&self.paths).rows(&format!("SELECT username FROM message_log{} WHERE chat_id = ? ORDER BY ts DESC LIMIT 1", self.on.table), [chat], |r| db::text(r, 0)).pop().unwrap_or_default();
        if !old.is_empty() { lock(&self.now).names.insert(chat.into(), old.clone()); }
        old
    }
    fn face(&self, chat: &str) -> String { people::picture(&self.paths, self.on, self.n, chat) }

    // ── How a reply is coming along, as the page shows it ───────────────────────────────────────────────────────────────
    fn state(&self, chat: &str, state: &str, eta: Option<f64>, reason: &str) {
        let s = json!({ "state": state, "since": clock::now(), "eta": eta, "reason": reason });
        lock(&self.now).replies.insert(chat.into(), s.clone());
        self.tell(json!({ "t": "state", "uid": chat, "state": s }));
    }
    fn no_state(&self, chat: &str) { if lock(&self.now).replies.shift_remove(chat).is_some() { self.tell(json!({ "t": "state", "uid": chat, "state": null })) } }
    /// It is with the runner now, which sends it when its quiet hours are over.
    fn handed_over(&self, chat: &str, cfg: &Value) {
        match self.quiet_until(cfg) { Some(end) => self.state(chat, "cooldown", Some(end), ""), None => self.state(chat, "sending", None, "") }
    }

    /// What the environment or .env says, over the settings.
    fn var(&self, key: &str) -> Option<String> { crate::env::read(&self.paths).get(key).cloned().or_else(|| std::env::var(key).ok()) }

    /// When its quiet hours end, if these are some.
    fn quiet_until(&self, cfg: &Value) -> Option<f64> {
        let set = self.var(&format!("{}_QUIET_HOURS", self.kind.env)).filter(|v| !v.is_empty()).unwrap_or_else(|| config::get(cfg, &format!("{}.quiet_hours", self.on.id)).map(py::text_or_empty).unwrap_or_default());
        hours::quiet_until(&set, clock::now() as i64).map(|t| t as f64)
    }

    async fn moods(self: Arc<Self>) {
        loop {
            let cfg = self.cfg().await.1;
            let wait = crate::manner::Mood::lasts(&cfg, &mut lock(&self.dice));
            self.rest(wait as f64).await;
            self.shift_mood(&self.cfg().await.1);
        }
    }
    fn shift_mood(&self, cfg: &Value) {
        let mut mood = lock(&self.engine.mood);
        mood.shift(cfg, &mut lock(&self.dice));
        self.say(&format!("Mood shifted to: {}", mood.0));
    }

    /// Every hour: what was downloaded to be looked at once.
    async fn clean_up(self: Arc<Self>) {
        const OLD: Duration = Duration::from_secs(6 * 3600);
        loop {
            sleep(Duration::from_secs(3600)).await;
            let gone = self.aside(|b| {
                let old = |e: &fs::DirEntry| e.metadata().is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|t| t > OLD)));
                [b.paths.config("temp"), b.paths.data.join("cache").join("live_audio")].iter().filter_map(|f| fs::read_dir(f).ok()).flatten().flatten().filter(old).filter(|e| fs::remove_file(e.path()).is_ok()).count()
            }).await;
            if gone > 0 { self.say(&format!("Hourly cleanup: removed {gone} old temp file(s).")) }
            lock(&self.doors).retain(|_, door| Arc::strong_count(door) > 1);
        }
    }
}

/// The reactions on a message, as they are kept: eight, each with a name or a picture.
fn reactions(raw: &Value) -> Value {
    raw.as_array().into_iter().flatten().filter(|r| r.is_object()).filter_map(|r| {
        let (name, url) = (py::cut(&py::text_or_empty(&r["name"]), 16).to_string(), py::text_or_empty(&r["url"]));
        let url = Some(py::cut(&url, 400)).filter(|u| name.is_empty() && u.starts_with("https://"));
        if name.is_empty() && url.is_none() { return None }
        let mut one = Map::from_iter([("name".into(), name.clone().into())]);
        if let Some(u) = url { one.insert("url".into(), u.into()); }
        one.insert("count".into(), py::int(&r["count"]).filter(|n| *n != 0).unwrap_or(1).clamp(1, 99).into());
        // Not every page says which are its own.
        one.insert("mine".into(), if r.get("mine").is_some_and(Value::is_null) { Value::Null } else { py::truthy(&r["mine"]).into() });
        Some(Value::from(one))
    }).take(8).collect()
}
