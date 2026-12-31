//! The control bot: the app from Telegram, by the messages its owner sends it (app/telegram_bot/telegram_controller.py). It is not
//! the persona's own Telegram account (bridge/telegram.rs), and it never talks to anybody but its owner: everyone else is told
//! that, and their own number. What it is asked to do goes to the account that is picked with /account, as from the panel.
pub mod api;
mod commands;
pub mod page;
mod pictures;

use crate::{accounts::{PLATFORMS, Platform, all, platform}, config, gallery::lock, ipc, logs::Logs, paths::Paths, personas, py};
use api::{Bot, File, Refused, escaped, parts};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}, time::Duration};
use tokio::{task::{JoinSet, spawn_blocking}, time::{sleep, timeout}};

/// Its commands in their groups, and its help: control.json, which scripts/shared_tables.py writes from app/telegram_bot/commands.py.
static GROUPS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../control.json")).expect("control.json"));

/// How long one question for new messages stays open. Nothing happens here until there are some.
const OPEN: u64 = 50;

/// A fraction of the waits, in the tests.
static PACE: LazyLock<f64> = LazyLock::new(|| std::env::var("LLMSELFBOT_WAITS").ok().and_then(|n| n.parse().ok()).unwrap_or(1.0));
async fn rest(secs: f64) { sleep(Duration::from_secs_f64(secs * *PACE)).await }

/// What the socials are called here: the mark in front of an answer, what /account and /start take for them, and how one is added.
struct Social { id: &'static str, mark: &'static str, names: &'static [&'static str], had: &'static str }
const SOCIALS: [Social; 9] = [
    Social { id: "snapchat", mark: "👻", names: &["snap", "snapchat"], had: "" },
    Social { id: "tiktok", mark: "🎵", names: &["tiktok", "tt"], had: "signed in. Add one" },
    Social { id: "instagram", mark: "📷", names: &["insta", "instagram", "ig"], had: "added. Add one" },
    Social { id: "minecraft", mark: "⛏️", names: &["mc", "minecraft"], had: "added. Add one" },
    Social { id: "x", mark: "✖️", names: &["x", "twitter"], had: "added. Add one" },
    Social { id: "reddit", mark: "👽", names: &["reddit", "rd"], had: "added. Add one" },
    Social { id: "whatsapp", mark: "📞", names: &["wa", "whatsapp"], had: "added. Link one" },
    Social { id: "imessage", mark: "💬", names: &["imsg", "imessage", "im"], had: "added. Add one" },
    Social { id: "telegram", mark: "✈️", names: &["tg", "telegram"], had: "added. Sign one in" },
];
fn social(id: &str) -> &'static Social { SOCIALS.iter().find(|s| s.id == id).expect("a social") }

/// "tiktok2" is TikTok's second, "ig" is Instagram's first.
fn named(arg: &str) -> Option<(&'static Platform, u32)> {
    SOCIALS.iter().find_map(|s| s.names.iter().find_map(|n| arg.strip_prefix(n).filter(|r| r.len() < 5 && r.bytes().all(|c| c.is_ascii_digit())))
        .map(|n| (platform(s.id).unwrap(), if n.is_empty() { 1 } else { n.parse().unwrap_or(0) })))
}

/// The account the commands go to.
#[derive(Clone, Copy)]
struct On { platform: &'static Platform, n: u32 }
impl On {
    fn target(&self) -> String { self.platform.target(self.n) }
    /// One the bridge runs: it has none of Discord's voice, profile edits, channel switches and friend requests.
    fn bridged(&self) -> bool { self.platform.id != "discord" }
}

#[derive(Clone, Copy, PartialEq)]
enum As { Words, Markdown, Markdown2 }

type Did<T = ()> = Result<T, Refused>;

/// A message somebody sent it.
struct Msg { chat: i64, id: i64, thread: Option<i64>, v: Value }
impl Msg {
    fn of(v: Value) -> Self {
        Msg { chat: v["chat"]["id"].as_i64().unwrap_or(0), id: v["message_id"].as_i64().unwrap_or(0), thread: v["message_thread_id"].as_i64().filter(|_| v["is_topic_message"] == true), v }
    }
}

pub struct Control {
    paths: Paths, logs: Arc<Logs>, bot: Bot, owner: i64,
    /// How many accounts each social had as it started. Discord has one even when it has none.
    has: Vec<(&'static str, u32)>,
    on: Mutex<On>,
    /// Up to where its messages are read.
    read: Mutex<i64>,
    /// Messages of its own that nobody asked for: /clear takes them away however old they are.
    sent: Mutex<Vec<i64>>,
    albums: Mutex<HashMap<String, Vec<(String, String)>>>,
    jobs: Mutex<JoinSet<()>>,
}

impl Control {
    /// Nothing when it isn't set up.
    pub fn new(paths: Paths, logs: Arc<Logs>) -> Option<Arc<Self>> {
        let (Some(token), Some(owner)) = page::set(&paths) else {
            logs.add("telegram", "[TG Controller] TELEGRAM_BOT_TOKEN / TELEGRAM_OWNER_ID are not set in config/.env, or still hold the template placeholders. Telegram control is off; everything else runs normally.", None);
            return None;
        };
        let shown = config::socials_on(&paths);
        let has = all(&paths).into_iter().map(|(p, n)| (p.id, if p.id == "discord" { n.max(1) } else if shown.contains(&p.id) { n } else { 0 })).collect();
        // Discord's first account, or Snapchat's when Discord is off and that is on.
        let set = config::base(&paths).ok();
        let on = |key: &str, other: bool| set.as_deref().and_then(|c| config::get(c, key)).map_or(other, py::truthy);
        let first = if !on("discord.enabled", true) && on("snapchat.enabled", false) { "snapchat" } else { "discord" };
        let on = Mutex::new(On { platform: platform(first).unwrap(), n: 1 });
        Some(Arc::new(Control { paths, logs, bot: Bot::new(&token), owner, has, on, read: Mutex::default(), sent: Mutex::default(), albums: Mutex::default(), jobs: Mutex::default() }))
    }

    fn log(&self, text: &str, level: Option<&str>) { self.logs.add("telegram", &format!("[TG Controller] {text}"), level) }
    fn has(&self, id: &str) -> u32 { self.has.iter().find(|(p, _)| *p == id).map_or(0, |(_, n)| *n) }
    fn on(&self) -> On { *lock(&self.on) }

    /// Listens until it is told to stop. How it ends is a process's exit code, as for an account.
    pub async fn run(self: Arc<Self>, stop: impl Future<Output = ()>) -> i32 {
        tokio::select! { _ = self.clone().listen() => {} _ = stop => {} }
        lock(&self.jobs).abort_all();
        // What it did is said to be read, or it would do it again as it starts the next time.
        let read = *lock(&self.read);
        if read > 0 { let _ = self.bot.call("getUpdates", &json!({ "offset": read, "limit": 1, "timeout": 0 }), None, Duration::from_secs(2)).await; }
        0
    }

    async fn listen(self: Arc<Self>) {
        let mut wait = Wait::default();
        let me = loop {
            match self.bot.call("getMe", &json!({}), None, Duration::from_secs(20)).await {
                Ok(me) => break me,
                Err(e) if matches!(e.status, 401 | 404) => return self.log("✗ INVALID TOKEN, TELEGRAM_BOT_TOKEN in config/.env is wrong. Get a fresh token from @BotFather and put it on the Telegram page.", Some("error")),
                Err(e) => self.waits(&mut wait, &e).await,
            }
        };
        let name = py::text_or_empty(&me["username"]);
        self.log(&format!("✓ CONNECTED as @{name}: message this bot in Telegram. Commands only work from your own ID, {}.", self.owner), None);
        let menu: Vec<Value> = GROUPS["groups"].as_array().into_iter().flatten().flat_map(|g| g["commands"].as_array().into_iter().flatten()).map(|c| json!({ "command": c["name"], "description": c["does"] })).collect();
        if let Err(e) = self.bot.call("setMyCommands", &json!({ "commands": menu }), None, Duration::from_secs(20)).await { self.log(&format!("Could not set command menu: {}", e.why), None) }
        // One that is set to be called instead can't ask.
        let _ = self.bot.call("deleteWebhook", &json!({}), None, Duration::from_secs(20)).await;
        lock(&self.jobs).spawn(self.clone().alerts());
        wait = Wait::default();
        loop {
            let with = json!({ "offset": *lock(&self.read), "timeout": OPEN, "allowed_updates": ["message", "callback_query"] });
            let got = match self.bot.call("getUpdates", &with, None, Duration::from_secs(OPEN + 15)).await {
                Ok(got) => { wait = Wait::default(); got }
                Err(e) if matches!(e.status, 401 | 404) => return self.log("✗ The bot's token was taken back. Get a fresh one from @BotFather and put it on the Telegram page.", Some("error")),
                Err(e) => { self.waits(&mut wait, &e).await; continue }
            };
            let Value::Array(all) = got else { continue };
            for mut u in all {
                *lock(&self.read) = u["update_id"].as_i64().unwrap_or(0) + 1;
                let did = if u["callback_query"].is_object() { self.pressed(u["callback_query"].take()).await } else if u["message"].is_object() { self.clone().came(Msg::of(u["message"].take()), &name).await } else { Ok(()) };
                if let Err(e) = did { self.log(&format!("An answer could not be sent: {}", e.why), Some(if e.away() { "warning" } else { "error" })) }
            }
        }
    }

    /// Not at once again, and said once: a computer that is offline stays so for a while.
    async fn waits(&self, w: &mut Wait, e: &Refused) {
        let why = if e.status == 409 { "409 CONFLICT, another program is already reading this bot's messages. Close it: only one can.".into() } else { format!("Telegram could not be reached: {}. It keeps trying.", e.why) };
        if w.said != why { self.log(&why, Some("warning")); w.said = why }
        w.secs = if e.status == 409 { 10 } else { (w.secs * 2).clamp(1, 30) };
        rest(w.secs as f64).await;
    }

    async fn came(self: Arc<Self>, m: Msg, me: &str) -> Did {
        let text = m.v["text"].as_str().unwrap_or("").to_string();
        let first = &m.v["entities"][0];
        // A command is what Telegram marks as one: "/ping", or "/ping@this_bot" in a group with several.
        if first["type"] == "bot_command" && first["offset"] == 0 {
            let mut words = text.split_whitespace();
            let word = words.next().unwrap_or("/");
            let (cmd, to) = word[1..].split_once('@').unwrap_or((&word[1..], me));
            if !to.eq_ignore_ascii_case(me) { return Ok(()) }
            let args: Vec<&str> = words.collect();
            return self.command(&m, &cmd.to_lowercase(), &args).await;
        }
        self.sent_something(m).await
    }

    /// It does what its owner says, and nobody else's: they are told who they are, which is how an owner finds their own number.
    async fn owners(&self, m: &Msg) -> Did<bool> {
        let who = m.v["from"]["id"].as_i64();
        if who == Some(self.owner) { return Ok(true) }
        let (who, owner) = (who.map_or("None".into(), |i| i.to_string()), self.owner);
        self.answer(m, format!("⛔ Not authorised.\n\nYour Telegram user ID is: `{who}`\nConfigured TELEGRAM\\_OWNER\\_ID is: `{owner}`\n\n\
            If these don't match, update `TELEGRAM_OWNER_ID={who}` in your `config/.env` and restart the controller."), As::Markdown).await?;
        Ok(false)
    }

    // ── Saying ────────────────────────────────────────────────────────────────────────────────
    /// The number of what it said.
    async fn answer(&self, m: &Msg, text: impl Into<String>, how: As) -> Did<i64> { self.sends(m, "sendMessage", ("text", text.into()), how, None, None).await }
    async fn tell(&self, m: &Msg, text: impl Into<String>) -> Did { self.answer(m, text, As::Words).await.map(|_| ()) }

    async fn sends(&self, m: &Msg, method: &str, (field, text): (&str, String), how: As, keys: Option<Value>, file: Option<File>) -> Did<i64> {
        let with = parts([("chat_id", m.chat.into()), ("message_thread_id", m.thread.into()), (field, text.into()), ("parse_mode", mode(how)), ("reply_markup", keys.unwrap_or_default())]);
        Ok(self.bot.say(method, with, file.as_ref()).await?["message_id"].as_i64().unwrap_or(0))
    }

    async fn edit(&self, m: &Msg, id: i64, text: impl Into<String>, how: As, keys: Option<Value>) -> Did {
        self.bot.say("editMessageText", parts([("chat_id", m.chat.into()), ("message_id", id.into()), ("text", text.into().into()), ("parse_mode", mode(how)), ("reply_markup", keys.unwrap_or_default())]), None).await.map(|_| ())
    }

    /// Whatever is in front of an answer: which account it is from, when there is a choice.
    fn label(&self, on: On) -> String {
        let one = self.has(on.platform.id) <= 1;
        match on.platform.id { "discord" if one => String::new(), "discord" => format!("🅓 #{} ", on.n), id if one => format!("{} ", social(id).mark), id => format!("{} #{} ", social(id).mark, on.n) }
    }

    // ── The account that is picked ────────────────────────────────────────────────────────────
    /// Asks it, and waits so many seconds for what it says. An empty answer is none.
    async fn ask(&self, on: On, cmd: &str, with: Value, secs: u64) -> Option<Value> { ipc::ask(&self.paths, &on.target(), cmd, with, Duration::from_secs(secs)).await.filter(py::truthy) }
    async fn leave(&self, on: On, cmd: &'static str, with: Value) { self.away(move |c| { ipc::send(&c.paths, &on.target(), cmd, with); }).await }

    /// With the disk, away from where the others wait.
    async fn away<T: Send + 'static>(&self, f: impl FnOnce(&Quiet) -> T + Send + 'static) -> T {
        let q = Quiet { paths: self.paths.clone(), on: self.on() };
        match spawn_blocking(move || f(&q)).await { Ok(got) => got, Err(e) => std::panic::resume_unwind(e.into_panic()) }
    }

    // ── What went wrong elsewhere ─────────────────────────────────────────────────────────────
    /// The accounts leave word of it among their commands, and so does whoever looks after them.
    async fn alerts(self: Arc<Self>) {
        let targets: Vec<String> = PLATFORMS.iter().flat_map(|p| (1..=self.has(p.id)).map(|n| p.target(n))).collect();
        loop {
            // Those that run in here say so. The others are programs of their own, whose files are looked at.
            let secs = if targets.iter().all(|t| ipc::listens(&self.paths, t)) { 60.0 } else { 3.0 };
            let _ = timeout(Duration::from_secs_f64(secs * *PACE), ipc::ALERTS.notified()).await;
            let t = targets.clone();
            for (what, quiet) in self.away(move |c| c.alerts(&t)).await {
                let mark = match what["kind"].as_str() { Some("info") => "ℹ️", Some("crash") => "⚠️", _ => "🚨" };
                let or = |k: &str, other: &str| if what[k].is_null() { other.into() } else { py::text(&what[k]) };
                let text = format!("{mark} *{}*\n\n{}", escaped(&or("title", "Error")), escaped(&or("detail", "")));
                let with = parts([("chat_id", self.owner.into()), ("text", text.into()), ("parse_mode", mode(As::Markdown2)), ("disable_notification", if quiet { true.into() } else { Value::Null })]);
                match self.bot.say("sendMessage", with, None).await {
                    Ok(v) => { let mut all = lock(&self.sent); all.extend(v["message_id"].as_i64()); if all.len() > 2000 { all.drain(..1000); } }
                    Err(e) => self.log(&format!("Failed to send error notification: {}", e.why), Some("error")),
                }
            }
        }
    }
}

fn mode(how: As) -> Value { match how { As::Words => Value::Null, As::Markdown => "Markdown".into(), As::Markdown2 => "MarkdownV2".into() } }

#[derive(Default)]
struct Wait { secs: u64, said: String }

/// What it needs for something with the disk.
struct Quiet { paths: Paths, on: On }
impl Quiet {
    /// Whose text, pictures and settings the commands are about: the persona the account speaks as.
    fn persona(&self) -> String { personas::assigned(&self.paths).remove(&format!("{}_{}", self.on.platform.id, self.on.n)).unwrap_or(personas::DEFAULT.into()) }
    /// The settings the account runs with.
    fn set(&self) -> Arc<Value> { config::scoped(&self.paths, &self.persona()).map(|s| s.1).unwrap_or_default() }

    /// What there is to say of what went wrong, and whether without a sound. What is switched off is dropped, not kept for later.
    fn alerts(&self, targets: &[String]) -> Vec<(Value, bool)> {
        let Ok(set) = config::base(&self.paths) else { return Vec::new() };
        let is = |key: &str, other: bool| config::get(&set, &format!("notifications.telegram_{key}")).map_or(other, py::truthy);
        let (errors, crashes, quiet) = (is("error_notifications", false), is("crash_alerts", true), is("quiet", false));
        if !errors && !crashes { return Vec::new() }
        targets.iter().flat_map(|t| ipc::alerts(&self.paths, t)).filter(|a| match a["kind"].as_str() { Some("info") => true, Some("crash") => crashes, _ => errors }).map(|a| (a, quiet)).collect()
    }
}
