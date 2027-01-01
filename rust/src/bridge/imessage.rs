//! iMessage's side of the bridge, through a Mac (app/platforms/snapchat/imessage_runner.js). The Mac is asked and listened to from in
//! here (src/imessage/), so there is no runner: what comes in goes into the file a runner would write, and what goes out is taken
//! from the ones it would read. It writes as a person on an iPhone does: it reads what they sent, types, sometimes taps back, and
//! sends each line as a bubble of its own.
use super::Bridge;
use crate::{careful::Careful, clock, gallery::lock, http, imessage::{By, Line, Mac, No, feed::{self, Said}, what::{self, Message, News, Sort, bubbles}}, pace::Pace, paths::write_whole, people, py};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use indexmap::{IndexMap, IndexSet};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, hash::Hash, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use tokio::{io::AsyncWriteExt, sync::mpsc, time::{Instant, sleep, sleep_until, timeout}};

/// Its settings: imessage:, and what .env says over them.
struct Set {
    reads: bool, types: bool, taps: bool, effects: bool, typos: bool, voice: bool, groups: bool, sms: bool, excuses: bool, dry: bool,
    /// "auto", "private-api" or "apple-script"; and when it answers in a thread: "never", "late" or "always".
    how: String, threads: String,
    /// What it answers to in a group.
    names: Vec<String>,
    /// Several messages in a row are answered once: how long after the last. And how often it looks while the Mac says nothing.
    burst: Duration, looks: f64, about: String,
}

/// What the Mac is. `private`: its Private API is on, and `helper`: it works, which the dots, tapbacks and threads need.
#[derive(Clone, Default)]
struct Info { private: bool, helper: bool, account: String, macos: String, version: String }

/// Somebody in the Mac's address book. Their picture, until it is kept.
struct Person { name: String, at: Vec<String>, mark: String, face: Vec<u8> }

#[derive(Default)]
struct Kept {
    /// What was dealt with, and how far that is (ms): where it goes on after a restart.
    done: IndexSet<String>, upto: f64, new: bool,
    /// The last messages, to quote them; the tapbacks on them, by whom; and the chats whose past is known.
    recent: IndexMap<String, Message>, taps: IndexMap<String, IndexMap<String, (String, bool)>>, read: IndexSet<String>,
    /// What it sent itself: by what the Mac calls it, and the words to each chat with when that was.
    own: IndexSet<String>, sent: HashMap<String, Vec<(String, f64)>>,
    /// When a person answered a chat from the Mac or the iPhone, and when anybody last wrote there.
    by_hand: HashMap<String, f64>, last: HashMap<String, f64>,
    /// What each answer is to: the message and its time.
    asked: IndexMap<String, (String, f64)>,
    book: Vec<Person>, chats: Map<String, Value>, trouble: String,
}

pub(super) struct There { mac: Mac, set: Set, live: AtomicBool, ready: AtomicBool, info: Mutex<Info>, kept: Mutex<Kept>, pace: Mutex<Pace> }

/// Whom to write to.
#[derive(Clone, Copy)]
struct To<'a> { guid: &'a str, chat: &'a str, name: &'a str }
/// How: with which tapback on what, in a thread of which message, with which effect, and what it meant to write.
#[derive(Default)]
struct How { react: String, on: String, answers: String, effect: String, fixed: String }

/// Several messages in a row.
struct Burst { chat: String, name: String, until: Instant, latest: Instant, all: Vec<Message> }

const NO_CHAT: &str = "no conversation with them yet";
fn no(why: impl ToString) -> Value { json!({ "ok": false, "reason": why.to_string() }) }
fn own_id() -> String { format!("temp-{}", id()) }
fn id() -> String {
    let (a, b) = (getrandom::u64().unwrap_or(1), getrandom::u64().unwrap_or(2));
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", a >> 32, a >> 16 & 0xffff, a & 0xfff, b >> 48 & 0x3fff | 0x8000, b & 0xffff_ffff_ffff)
}
/// Only so many are remembered. A few at once are forgotten, so that it isn't done for every one.
fn keep<K: Hash + Eq, V>(all: &mut IndexMap<K, V>, k: K, v: V, most: usize) { all.insert(k, v); if all.len() > most { all.drain(..most / 10 + 1); } }
fn note(all: &mut IndexSet<String>, one: String, most: usize) { all.insert(one); if all.len() > most { all.drain(..most / 10 + 1); } }

impl Kept {
    fn is_done(&mut self, guid: &str, at: f64) { note(&mut self.done, guid.into(), 1000); self.upto = self.upto.max(at); self.new = true }
    fn person(&self, address: &str) -> Option<&Person> { self.book.iter().find(|p| p.at.iter().any(|a| what::same(a, address))) }
    fn called(&self, address: &str) -> String { self.person(address).map_or(address.into(), |p| p.name.clone()) }
    fn of(&self, chat: &str, what: &str) -> String { self.chats.get(chat).map(|c| py::text_or_empty(&c[what])).unwrap_or_default() }
    fn name(&self, chat: &str) -> String { [self.of(chat, "name"), people::address(chat)].into_iter().find(|n| !n.is_empty()).unwrap_or(chat.into()) }

    /// A group's name: its own, or its people's.
    fn group(&self, chat: &Value, was: &str) -> String {
        let own = py::text_or_empty(&chat["displayName"]).trim().to_string();
        if !own.is_empty() { return own }
        let all: Vec<String> = chat["participants"].as_array().into_iter().flatten().filter_map(|p| self.called(&py::text_or_empty(&p["address"])).split(' ').next().map(String::from)).filter(|n| !n.is_empty()).collect();
        match &all[..] {
            [] if was.is_empty() => "a group".into(), [] => was.into(), [one] => one.clone(),
            [first @ .., last] if all.len() <= 3 => format!("{} and {last}", first.join(", ")),
            [a, b, rest @ ..] => format!("{a}, {b} and {} others", rest.len()),
        }
    }

    /// The words of a message it knows.
    fn quote(&self, guid: &str) -> String { self.recent.get(guid).map_or(String::new(), |m| if m.text.is_empty() { m.logged().0 } else { m.text.clone() }) }
    fn reactions(&self, guid: &str) -> Value {
        let mut all: IndexMap<&str, (usize, bool)> = IndexMap::new();
        for (emoji, mine) in self.taps.get(guid).into_iter().flat_map(|t| t.values()) { let one = all.entry(emoji).or_default(); *one = (one.0 + 1, one.1 || *mine) }
        all.into_iter().map(|(name, (count, mine))| json!({ "name": name, "count": count, "mine": mine })).collect()
    }
    /// The message it is on.
    fn tapped(&mut self, m: &Message) -> String {
        let Some(t) = m.tapback.as_ref().filter(|t| !t.on.is_empty()) else { return String::new() };
        self.tap(&t.on, if m.mine { "me" } else if m.by.is_empty() { "someone" } else { &m.by }, (!t.removed).then_some(&t.emoji));
        t.on.clone()
    }
    fn tap(&mut self, on: &str, who: &str, emoji: Option<&str>) {
        let mut all = self.taps.shift_remove(on).unwrap_or_default();
        match emoji { Some(e) => { all.insert(who.into(), (e.into(), who == "me")); } None => { all.shift_remove(who); } }
        keep(&mut self.taps, on.into(), all, 2000);
    }
    /// A message as the chat log takes it.
    fn row(&self, m: &Message) -> Value {
        static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>"']+"#).unwrap());
        let ((words, kind), quote) = (m.logged(), self.quote(&m.answers));
        let mut out = json!({ "key": key(&m.guid), "mine": m.mine, "text": words, "kind": kind, "at": if m.at > 0.0 { m.at } else { clock::now() * 1000.0 }, "reactions": self.reactions(&m.guid),
            "links": LINK.find_iter(&m.text).take(3).map(|l| json!({ "url": l.as_str(), "title": "" })).collect::<Value>() });
        if m.group && !m.mine && !m.by.is_empty() { out["author"] = json!({ "name": self.called(&m.by) }) }
        if !quote.is_empty() { out["quote"] = py::cut(&quote, 200).into() }
        out
    }
    /// Whether it sent this one, and not a person on the Mac or the iPhone.
    fn its_own(&self, m: &Message) -> bool {
        self.own.contains(&m.guid) || !m.sent_as.is_empty() && self.own.contains(&m.sent_as) || self.sent.get(&m.chat_guid).is_some_and(|all| all.iter().any(|(words, at)| *words == m.text && (at - m.at).abs() < 180_000.0))
    }
    /// It went: what the Mac made of it.
    fn went(&mut self, got: &Value) -> Option<Message> {
        let m = Message::read(got);
        if m.guid.is_empty() { return None }
        note(&mut self.own, m.guid.clone(), 500);
        self.is_done(&m.guid, m.at);
        keep(&mut self.recent, m.guid.clone(), m.clone(), 3000);
        Some(m)
    }
}

fn key(guid: &str) -> String { format!("b{guid}") }
fn guid(key: &str) -> &str { key.strip_prefix('b').unwrap_or("") }

impl There {
    pub(super) fn ready(&self) -> bool { self.ready.load(Relaxed) }
    fn private(&self) -> bool { let i = lock(&self.info); i.private && i.helper }
    fn by(&self, private: bool) -> By {
        match &*self.set.how { "apple-script" if !private => By::Script, "private-api" => By::Private, _ if private || self.private() => By::Private, _ => By::Script }
    }
    /// What it does without, for its card.
    fn without(&self) -> &'static str {
        let i = lock(&self.info);
        if !i.private { "BlueBubbles' Private API is off on the Mac: no typing dots, read receipts or tapbacks." }
        else if !i.helper { "BlueBubbles' Private API helper is not connected on the Mac: no typing dots, read receipts or tapbacks." }
        else if i.account.is_empty() { "The Mac does not seem to be signed in to iMessage." }
        else { "" }
    }
    /// The last messages of a chat, the oldest first.
    async fn past(&self, chat: &str, most: usize) -> Result<Vec<Message>, No> {
        let got = self.mac.last(chat, most).await?;
        let mut k = lock(&self.kept);
        let mut all = Vec::new();
        for mut m in got.as_array().into_iter().flatten().rev().map(Message::read) {
            // It was asked for one chat, so it doesn't say which.
            if m.chat_guid.is_empty() { m.chat_guid = chat.into(); m.group = what::parts(chat).1 }
            if m.tapback.is_some() { k.tapped(&m); continue }
            if m.guid.is_empty() { continue }
            keep(&mut k.recent, m.guid.clone(), m.clone(), 3000);
            if m.news.is_none() { all.push(m) }
        }
        Ok(all)
    }
}

impl Bridge {
    /// "auto", or what is set, as the runner's environment would have it.
    fn on_the_mac(&self, cfg: &Value) -> Result<There, (&'static str, &'static str)> {
        let careful = Careful::of(cfg);
        let all = self.environment(cfg, &careful);
        if let Some(how) = careful.told() { self.say(&format!("[iMessage] {how}")) }
        let said = |k: &str| all.get(&format!("IMESSAGE_{k}")).cloned().or_else(|| std::env::var(format!("IMESSAGE_{k}")).ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let on = |k: &str, or| said(k).map_or(or, |v| matches!(&*v.to_lowercase(), "1" | "true" | "yes" | "on"));
        let n = |k: &str, or: f64| said(k).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite()).unwrap_or(or);
        let word = |k: &str, or: &str| said(k).unwrap_or(or.into()).to_lowercase();
        let (least, most, hourly, quiet) = (n("MIN_SEND_GAP_MS", 4000.0) / 1000.0, n("MAX_SEND_GAP_MS", 20000.0) / 1000.0, n("MAX_SENDS_PER_HOUR", 60.0), said("QUIET_HOURS").unwrap_or_default());
        let set = Set {
            reads: on("READ_RECEIPTS", true), types: on("TYPING", true), taps: on("TAPBACKS", true), effects: on("EFFECTS", true), typos: on("FIX_TYPOS", true), voice: on("VOICE_NOTES", true), groups: on("GROUPS", true), sms: on("ANSWER_SMS", true),
            excuses: on("CALL_TEXT", true), dry: on("DRY_RUN", false), how: word("SEND_METHOD", "auto"), threads: word("THREAD_REPLIES", "late"),
            names: word("TRIGGER", "").split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect(),
            burst: Duration::from_millis(n("BURST_MS", 4000.0).clamp(0.0, 20000.0) as u64), looks: n("POLL_INTERVAL_MS", 15000.0).max(1000.0) / 1000.0,
            about: format!("{} to {}s between sends, at most {hourly} an hour{}", least.round(), most.round(), if quiet.is_empty() { String::new() } else { format!(", quiet {quiet}") }),
        };
        let server = said(&format!("SERVER_{}", self.n)).unwrap_or_default();
        let password = said(&format!("PASSWORD_{}", self.n)).unwrap_or_default();
        let mac = Mac::new(&server, &password).ok_or(("No BlueBubbles server is saved for it. Add one on the Accounts page.", "has no BlueBubbles server saved. Add it on the Accounts page."))?;
        if password.is_empty() { return Err(("Its BlueBubbles password is not saved. Add it on the Accounts page.", "has no BlueBubbles password saved. Add it on the Accounts page.")) }
        let read = |f: &str| fs::read(self.known_in(f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
        let seen = read("seen");
        let kept = Kept { done: seen["guids"].as_array().into_iter().flatten().map(py::text).collect(), upto: py::float(&seen["at"]).unwrap_or(0.0), chats: match read("contacts") { Value::Object(all) => all, _ => Map::new() }, ..Kept::default() };
        Ok(There { mac, set, live: false.into(), ready: false.into(), info: Mutex::default(), kept: kept.into(), pace: Pace::new(least, most.max(least), hourly.max(1.0) as usize, quiet).into() })
    }
    pub(super) fn known_in(&self, what: &str) -> PathBuf { self.paths.data.join("cache").join(self.on.people).join(format!("{what}_{}.json", self.n)) }

    fn iwarn(&self, why: &str) { self.logs.add(&self.id, &format!("⚠ [iMessage] {why}"), None) }
    /// The same trouble is said once, however long it lasts.
    fn troubled(&self, t: &There, why: &str) { let mut k = lock(&t.kept); if k.trouble != why { k.trouble = why.into(); drop(k); self.iwarn(why) } }

    pub(super) async fn imessage(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let t = match self.aside(move |b| b.on_the_mac(&cfg)).await {
            Ok(t) => Arc::new(t),
            Err((card, log)) => { self.at("needs-you", card).await; return self.wrong(self.on.name, &format!("Account {} {log}", self.n)) }
        };
        let _ = self.mac.set(t.clone());
        let host = t.mac.host();
        self.at("starting", &format!("connecting to {host}")).await;
        self.say(&format!("[iMessage] Starting account #{} through BlueBubbles on {host}{}.", self.n, if t.set.dry { ", DRY RUN: nothing is sent" } else { "" }));
        self.reaches(&t).await;
        let i = lock(&t.info).clone();
        let or = |s: &str| if s.is_empty() { "?".to_string() } else { s.into() };
        self.say(&format!("[iMessage] Connected: macOS {}, BlueBubbles {}, Private API {}.", or(&i.macos), or(&i.version), if i.private && i.helper { "on" } else if i.private { "on, helper not connected" } else { "off" }));
        if let Err(e) = self.reads_book(&t).await { self.iwarn(&format!("The Mac's address book could not be read ({}): people are shown by their number.", e.why)) }
        self.knows_itself(&t).await;
        t.ready.store(true, Relaxed);
        let (to, from) = mpsc::unbounded_channel();
        tokio::join!(feed::listen(&t.mac, to, self.pace), self.hears(&t, from), self.writes(&t), self.minds(&t));
    }

    // ── The Mac, and how it is ──────────────────────────────────────────────────────────────────────

    /// Until it answers, and takes the password. Its card says why, meanwhile.
    async fn reaches(self: &Arc<Self>, t: &There) {
        for tries in 0.. {
            let got = match t.mac.ping().await { Ok(_) => t.looks_at_it().await, Err(e) => Err(e) };
            let Err(e) = got else { return lock(&t.kept).trouble.clear() };
            let wait = if e.password { self.refused(t).await; 60.0 } else {
                let wait = [10.0, 20.0, 30.0, 60.0, 120.0][tries.min(4)];
                self.at("logged-out", &format!("{}. It tries again in {wait} s.", e.why)).await;
                self.troubled(t, &e.why);
                wait
            };
            self.rest(wait).await;
        }
    }
    async fn refused(self: &Arc<Self>, t: &There) {
        self.at("needs-you", &format!("BlueBubbles on {} refused its password. Change it on the Accounts page.", t.mac.host())).await;
        self.troubled(t, &format!("BlueBubbles on {} refused the password.", t.mac.host()));
    }

    async fn reads_book(self: &Arc<Self>, t: &Arc<There>) -> Result<(), No> {
        let got = t.mac.people().await?;
        let there = t.clone();
        let n = self.aside(move |_| {
            let mut k = lock(&there.kept);
            // Whose picture is kept already.
            let known: IndexSet<String> = k.chats.values().map(|c| py::text_or_empty(&c["picture_mark"])).filter(|m| !m.is_empty()).collect();
            k.book = got.as_array().into_iter().flatten().filter_map(|c| {
                let of = |key: &str| py::text_or_empty(&c[key]).trim().to_string();
                let name = [of("displayName"), format!("{} {}", of("firstName"), of("lastName")).trim().into(), of("nickname")].into_iter().find(|n| !n.is_empty())?;
                let at: Vec<String> = ["phoneNumbers", "emails"].iter().filter_map(|k| c[*k].as_array()).flatten().map(|a| py::text_or_empty(if a.is_object() { &a["address"] } else { a }).trim().to_string()).filter(|a| !a.is_empty()).collect();
                let face = of("avatar");
                let mark = if face.is_empty() { face.clone() } else { what::mark(&face, 12) };
                (!at.is_empty()).then(|| Person { name, at, face: if known.contains(&mark) { Vec::new() } else { STANDARD.decode(&face).unwrap_or_default() }, mark })
            }).collect();
            k.book.len()
        }).await;
        self.say(&format!("[iMessage] {n} people in the Mac's address book."));
        Ok(())
    }

    /// Who the Mac is signed in as, for the account's card.
    async fn knows_itself(self: &Arc<Self>, t: &Arc<There>) {
        let i = lock(&t.info).clone();
        let card = if t.private() { t.mac.own_card().await.unwrap_or_default() } else { Value::Null };
        let (t, host) = (t.clone(), t.mac.host().to_string());
        self.aside(move |b| {
            let file = b.paths.config(&format!("identity_imessage_{}.json", b.n));
            let before: Value = fs::read(&file).ok().and_then(|f| serde_json::from_slice(&f).ok()).unwrap_or_default();
            let of = |all: &[&str]| all.iter().map(|k| py::text_or_empty(&card[*k])).find(|v| !v.is_empty()).unwrap_or_default();
            let mut name = of(&["name", "displayName"]).trim().to_string();
            if name.is_empty() { name = format!("{} {}", of(&["first_name", "firstName"]), of(&["last_name", "lastName"])).trim().into() }
            if name.is_empty() { name = lock(&t.kept).called(&i.account) }
            let mut picture = py::text_or_empty(&before["picture"]);
            if let Ok(face) = STANDARD.decode(of(&["avatar"])) && !face.is_empty() {
                let new = format!("identity_imessage_{}.{}", b.n, if face[0] == 0x89 { "png" } else { "jpg" });
                if write_whole(&b.paths.config(&new), face).is_ok() { picture = new }
            }
            let now = json!({ "username": i.account, "display_name": name, "picture": picture, "server": host, "macos": i.macos, "bluebubbles": i.version, "private_api": i.private, "helper": i.helper, "at": clock::now() });
            let _ = write_whole(&file, now.to_string());
            if !i.account.is_empty() && before["username"] != now["username"] { b.say(&format!("[iMessage] The Mac is signed in to iMessage as {}.", i.account)) }
        }).await;
    }

    /// Every ten minutes how the Mac is, and every six hours who is in its address book.
    async fn minds(self: &Arc<Self>, t: &Arc<There>) {
        let mut n = 0;
        loop {
            self.rest(600.0).await;
            n = (n + 1) % 36;
            let was = { let i = lock(&t.info); (i.private && i.helper, i.account.clone()) };
            match t.looks_at_it().await {
                Ok(()) => {
                    lock(&t.kept).trouble.clear();
                    let now = { let i = lock(&t.info); (i.private && i.helper, i.account.clone()) };
                    if now != was { self.knows_itself(t).await }
                    self.at("ready", t.without()).await;
                }
                Err(e) if e.password => self.refused(t).await,
                Err(e) => { self.troubled(t, &e.why); self.at("logged-out", &format!("{}. It keeps trying.", e.why)).await }
            }
            if n == 0 && self.reads_book(t).await.is_ok() { self.knows_itself(t).await }
        }
    }

    // ── What comes in ──────────────────────────────────────────────────────────────────────────────────────────

    async fn hears(self: &Arc<Self>, t: &Arc<There>, mut from: mpsc::UnboundedReceiver<Said>) {
        let mut rows: Vec<Burst> = Vec::new();
        self.catches_up(t, &mut rows).await;
        self.at("ready", t.without()).await;
        self.say(&format!("[iMessage] Ready. {}.", t.set.about));
        let mut looked = Instant::now();
        // While the Mac says what comes in it is looked at now and then, so that nothing is ever missed.
        let next = |live: bool| Duration::from_secs_f64(if live { 120.0 } else { self.between(0.7, 1.3) * t.set.looks } * self.pace.max(0.001));
        let mut every = next(false);
        loop {
            let due = rows.iter().map(|r| r.until).min();
            let mut look = false;
            tokio::select! {
                said = from.recv() => match said {
                    None => return,
                    Some(Said::Live) => { t.live.store(true, Relaxed); self.say("[iMessage] Live: new messages arrive the moment the Mac has them."); look = true }
                    Some(Said::Lost(why)) => {
                        t.live.store(false, Relaxed);
                        every = next(false);
                        self.iwarn(&format!("The live feed dropped ({why}); looking every {} s until it is back.", t.set.looks.round()));
                    }
                    Some(Said::Refused(why)) => self.troubled(t, &format!("The live feed was refused ({why}).")),
                    Some(Said::Happened(name, what)) => self.happened(t, &name, what, &mut rows).await,
                },
                _ = sleep_until(due.unwrap_or(looked)), if due.is_some() => {}
                _ = sleep_until(looked + every) => look = true,
            }
            if look {
                self.catches_up(t, &mut rows).await;
                (looked, every) = (Instant::now(), next(t.live.load(Relaxed)));
            }
            let now = Instant::now();
            while let Some(i) = rows.iter().position(|r| r.until <= now) { let row = rows.remove(i); self.takes_all(t, row).await }
            self.saves(t).await;
        }
    }

    /// Where it goes on after a restart. Only as much as it could be given again.
    async fn saves(self: &Arc<Self>, t: &There) {
        let now = { let mut k = lock(&t.kept); std::mem::take(&mut k.new).then(|| json!({ "at": k.upto, "guids": k.done.iter().skip(k.done.len().saturating_sub(300)).collect::<Vec<_>>() })) };
        if let Some(now) = now { self.aside(move |b| { let _ = write_whole(&b.known_in("seen"), now.to_string()); }).await }
    }

    /// What came while it wasn't listening: a day back at most, and two minutes the first time.
    async fn catches_up(self: &Arc<Self>, t: &Arc<There>, rows: &mut Vec<Burst>) {
        let (now, upto) = (clock::now() * 1000.0, lock(&t.kept).upto);
        match t.mac.since(if upto > 0.0 { (upto - 15_000.0).max(now - 86_400_000.0) } else { now - 120_000.0 }).await {
            Ok(Value::Array(all)) => for m in all { self.comes(t, m, rows).await },
            Ok(_) => {}
            Err(e) => self.troubled(t, &e.why),
        }
    }

    async fn happened(self: &Arc<Self>, t: &Arc<There>, name: &str, v: Value, rows: &mut Vec<Burst>) {
        match name {
            "new-message" | "group-name-change" => self.comes(t, v, rows).await,
            n if n.starts_with("participant-") => self.comes(t, v, rows).await,
            "updated-message" => self.changes(t, &v).await,
            "typing-indicator" if py::truthy(&v["display"]) => { let chat = what::id(&json!({ "guid": v["guid"] })); if !chat.is_empty() { self.tell(json!({ "t": "typing", "uid": chat })) } }
            "incoming-facetime" => self.facetime(t, v, "incoming").await,
            "ft-call-status-changed" => self.facetime(t, v, "").await,
            "message-send-error" => { let m = Message::read(&v); self.iwarn(&format!("The Mac could not send a message{} (error {}).", if m.chat.is_empty() { String::new() } else { format!(" to {}", lock(&t.kept).name(&m.chat)) }, m.error)) }
            _ => {}
        }
    }

    /// What is known of a chat, kept for the page and to write to it again. What it is called.
    fn remembers(&self, t: &There, m: &Message, chat: &Value) -> String {
        let mut k = lock(&t.kept);
        let was = k.chats.get(&m.chat).and_then(Value::as_object).cloned().unwrap_or_default();
        let had = |key: &str| was.get(key).map(py::text_or_empty).unwrap_or_default();
        let mut now = was.clone();
        let (service, _, who) = what::parts(&m.chat_guid);
        if !m.chat_guid.is_empty() { now.insert("guid".into(), m.chat_guid.clone().into()); }
        if !service.is_empty() { now.insert("service".into(), service.into()); }
        let name = if m.group {
            now.insert("group".into(), true.into());
            let all: Vec<String> = chat["participants"].as_array().into_iter().flatten().map(|p| py::text_or_empty(&p["address"])).filter(|a| !a.is_empty()).take(40).collect();
            if !all.is_empty() { now.insert("participants".into(), json!(all)); }
            k.group(chat, &had("name"))
        } else {
            let address = [who.to_string(), m.by.clone(), had("address"), people::address(&m.chat)].into_iter().find(|a| !a.is_empty()).unwrap_or_default();
            now.insert("address".into(), address.clone().into());
            let at = k.book.iter().position(|p| p.at.iter().any(|a| what::same(a, &address)));
            if let Some(p) = at.map(|i| &mut k.book[i]).filter(|p| !p.mark.is_empty() && p.mark != had("picture_mark")) && let Some(file) = self.face_of(&m.chat, &std::mem::take(&mut p.face)) {
                now.insert("file".into(), file.into());
                now.insert("picture_mark".into(), p.mark.clone().into());
            }
            [at.map_or(String::new(), |i| k.book[i].name.clone()), had("name"), address].into_iter().find(|n| !n.is_empty()).unwrap_or(m.chat.clone())
        };
        now.insert("name".into(), name.clone().into());
        now.insert("seen".into(), was.get("seen").cloned().unwrap_or_default());
        let new = now != was;
        now.insert("seen".into(), clock::now().into());
        k.chats.insert(m.chat.clone(), now.into());
        if new { self.saves_chats(&k) }
        name
    }
    fn saves_chats(&self, k: &Kept) { let _ = write_whole(&self.known_in("contacts"), Value::from(k.chats.clone()).to_string()); }

    fn face_of(&self, chat: &str, face: &[u8]) -> Option<String> {
        if !(100..=3_000_000).contains(&face.len()) { return None }
        let end = if face.starts_with(b"\x89P") { "png" } else if face.starts_with(b"\xff\xd8") { "jpg" } else if face[8..12] == *b"WEBP" { "webp" } else { return None };
        let file = format!("{}_{chat}.{end}", self.n);
        write_whole(&self.known_in("contacts").with_file_name(&file), face).ok().map(|()| file)
    }

    /// Kept in the chat log, and told to the page.
    async fn shares(self: &Arc<Self>, chat: &str, name: &str, rows: Vec<Value>) {
        if rows.is_empty() { return }
        let (chat, name) = (chat.to_string(), name.to_string());
        self.aside(move |b| { let new = b.store(&chat, &name, &rows.into()); b.announce(&chat, &name, new) }).await;
    }

    /// Something was written, by whoever it was.
    async fn comes(self: &Arc<Self>, t: &Arc<There>, mut raw: Value, rows: &mut Vec<Burst>) {
        let mut m = Message::read(&raw);
        if m.guid.is_empty() || lock(&t.kept).done.contains(&m.guid) { return }
        if m.chat_guid.is_empty() {
            // It didn't say in which chat.
            let Ok(whole) = t.mac.message(&m.guid).await else { return };
            (m, raw) = (Message::read(&whole), whole);
            if m.chat_guid.is_empty() { return }
        }
        if m.at <= 0.0 { m.at = clock::now() * 1000.0 }
        let known = { let mut k = lock(&t.kept); k.is_done(&m.guid, m.at); k.chats.get(&m.chat).is_some_and(|c| py::truthy(&c["participants"])) };
        if m.chat.is_empty() { return }
        let mut chat = raw["chats"][0].take();
        // As it is said, a group comes without its people.
        if m.group && !py::truthy(&chat["participants"]) && (!known || matches!(m.news, Some(News::Added(_) | News::Removed(_) | News::Left))) && let Ok(Value::Object(whole)) = t.mac.chat(&m.chat_guid).await && let Some(chat) = chat.as_object_mut() { chat.extend(whole) }
        if let Some(News::Named(new)) = &m.news { chat["displayName"] = new.clone().into() }
        let name = { let (t, m) = (t.clone(), m.clone()); self.aside(move |b| b.remembers(&t, &m, &chat)).await };
        lock(&t.kept).last.insert(m.chat.clone(), m.at);
        if let Some(tap) = &m.tapback {
            let (row, who) = { let mut k = lock(&t.kept); let on = k.tapped(&m); (k.recent.get(&on).map(|on| k.row(on)), if m.group { format!("{} in {name}", k.called(&m.by)) } else { name.clone() }) };
            self.shares(&m.chat, &name, row.into_iter().collect()).await;
            if !m.mine { self.say(&format!("[iMessage] {who} {} {}", if tap.removed { "took back their" } else { "tapped back" }, tap.emoji)) }
            return
        }
        if let Some(news) = &m.news {
            let k = lock(&t.kept);
            let what = match news { News::Named(new) => format!("named the group \"{new}\""), News::Added(who) => format!("added {}", k.called(who)), News::Removed(who) => format!("removed {}", k.called(who)), News::Left => "left the group".into(), News::Picture => "changed the group's picture".into() };
            return self.say(&format!("[iMessage] {name}: {} {what}.", if m.mine { "You".into() } else { k.called(&m.by) }))
        }
        keep(&mut lock(&t.kept).recent, m.guid.clone(), m.clone(), 3000);
        self.keeps(t, &m, &name).await;
        if m.mine { let mut k = lock(&t.kept); if !k.its_own(&m) { k.by_hand.insert(m.chat.clone(), m.at); } return }
        if m.service.eq_ignore_ascii_case("sms") && !t.set.sms || m.group && !t.set.groups { return }
        let now = Instant::now();
        let i = rows.iter().position(|r| r.chat == m.chat).unwrap_or_else(|| { rows.push(Burst { chat: m.chat.clone(), name: String::new(), until: now, latest: now + Duration::from_secs(20), all: Vec::new() }); rows.len() - 1 });
        let r = &mut rows[i];
        (r.name, r.until) = (name, (now + t.set.burst).min(r.latest));
        r.all.push(m);
    }

    /// With what was said there before, the first time.
    async fn keeps(self: &Arc<Self>, t: &There, m: &Message, name: &str) {
        if lock(&t.kept).read.insert(m.chat.clone()) && let Ok(past) = t.past(&m.chat_guid, 30).await {
            let rows = { let k = lock(&t.kept); past.iter().map(|p| k.row(p)).collect() };
            self.shares(&m.chat, name, rows).await;
            if past.iter().any(|p| p.guid == m.guid) { return }
        }
        let row = lock(&t.kept).row(m);
        self.shares(&m.chat, name, vec![row]).await;
    }

    /// What somebody wrote in a row, to be answered.
    async fn takes_all(self: &Arc<Self>, t: &There, r: Burst) {
        let Some(newest) = r.all.last() else { return };
        let mut words = {
            let k = lock(&t.kept);
            // In a group it answers when it is called by its name, or when somebody answers it.
            let to_it = r.all.iter().any(|m| k.recent.get(&m.answers).is_some_and(|on| on.mine));
            if newest.group && !to_it && !what::called(&r.all.iter().map(|m| &*m.text).collect::<Vec<_>>().join("\n"), &t.set.names) { return }
            r.all.iter().map(|m| (m, m.described(&k.quote(&m.answers)))).filter(|(_, said)| !said.is_empty()).map(|(m, said)| if m.group { format!("{}: {said}", k.called(&m.by)) } else { said }).collect::<Vec<_>>().join("\n")
        };
        let mut one = json!({ "id": id(), "user_id": r.chat, "user_name": r.name, "channel_id": r.chat, "ts": newest.at / 1000.0, "photo": true, "react_to": newest.guid });
        // Only the last picture, voice message and video of them.
        let last = |all: &[Sort]| r.all.iter().rev().flat_map(|m| m.media.iter().rev()).find(|m| all.contains(&m.sort));
        for (what, name, media, width) in [("image", "photo", last(&[Sort::Photo, Sort::Sticker, Sort::Gif]), "1600"), ("audio", "voice", last(&[Sort::Voice]), ""), ("video", "video", last(&[Sort::Video]), "")] {
            let Some(m) = media else { continue };
            match self.fetches(t, &m.guid, &m.name, name, if m.sort == Sort::Photo { width } else { "" }).await {
                Ok(file) => one[format!("{what}_url")] = format!("file://{}", file.display()).into(),
                Err(why) => self.iwarn(&format!("Could not fetch a {} from the Mac: {why}", m.sort.name())),
            }
        }
        if words.is_empty() && ["image_url", "audio_url", "video_url"].iter().all(|k| one.get(k).is_none()) {
            if r.all.iter().all(|m| m.media.is_empty()) { return }
            words = "[sent a photo]".into();
        }
        one["content"] = words.into();
        if newest.group { one["group"] = true.into() }
        if t.set.voice { one["voice"] = true.into() }
        keep(&mut lock(&t.kept).asked, py::text(&one["id"]), (newest.guid.clone(), newest.at), 500);
        self.takes(one).await;
    }

    /// A file of theirs, as it comes, to look at or listen to.
    async fn fetches(&self, t: &There, guid: &str, name: &str, what: &str, width: &str) -> Result<PathBuf, String> {
        const MOST: usize = 40 << 20;
        let wait = Duration::from_secs(120);
        let mut a = t.mac.file(guid, width).await.map_err(|e| e.why)?;
        let kind = a.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
        let end = match &*kind {
            "image/jpeg" | "image/jpg" => "jpg", "image/png" => "png", "image/gif" => "gif", "image/webp" => "webp", "image/heic" => "heic", "audio/mpeg" | "audio/mp3" => "mp3", "audio/mp4" | "audio/x-m4a" => "m4a",
            "audio/aac" => "aac", "audio/x-caf" => "caf", "audio/wav" => "wav", "video/mp4" => "mp4", "video/quicktime" => "mov", _ => "",
        };
        let end = if end.is_empty() { Path::new(name).extension().and_then(|e| e.to_str()).filter(|e| e.len() <= 5 && e.bytes().all(|b| b.is_ascii_alphanumeric())).map_or("bin".into(), str::to_lowercase) } else { end.into() };
        let folder = self.paths.config("temp");
        let to = folder.join(format!("imsg_{}_{what}_{:010x}.{end}", self.n, getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
        let got = async {
            tokio::fs::create_dir_all(&folder).await.map_err(|e| py::os_error(&e))?;
            let mut f = tokio::fs::File::create(&to).await.map_err(|e| py::os_error(&e))?;
            let mut all = 0;
            while let Some(p) = http::piece(&mut a, wait).await.map_err(crate::imessage::why)? {
                all += p.as_ref().len();
                if all > MOST { return Err("it is too big".to_string()) }
                f.write_all(p.as_ref()).await.map_err(|e| py::os_error(&e))?;
            }
            f.flush().await.map_err(|e| py::os_error(&e))?;
            if all == 0 { Err("it is empty".into()) } else { Ok(()) }
        }.await;
        match got { Ok(()) => Ok(to), Err(why) => { let _ = tokio::fs::remove_file(&to).await; Err(why) } }
    }

    /// Something was written anew, or taken back.
    async fn changes(self: &Arc<Self>, t: &There, v: &Value) {
        let mut m = Message::read(v);
        if m.guid.is_empty() { return }
        let was = lock(&t.kept).recent.get(&m.guid).cloned();
        if m.chat.is_empty() { m.chat = was.as_ref().map(|w| w.chat.clone()).unwrap_or_default() }
        if m.chat.is_empty() { return }
        let (key, mine, mut now) = (key(&m.guid), m.mine, was.clone().unwrap_or_else(|| m.clone()));
        if m.unsent && !was.as_ref().is_some_and(|w| w.unsent) {
            (now.unsent, now.text) = (true, String::new());
            let name = { let mut k = lock(&t.kept); keep(&mut k.recent, m.guid.clone(), now, 3000); k.name(&m.chat) };
            self.aside(move |b| b.deleted(&key)).await;
            self.say(&format!("[iMessage] {} {name} was unsent.", if mine { "A message to" } else { "A message from" }));
        } else if m.edited && !m.text.is_empty() && was.is_none_or(|w| w.text != m.text) {
            let new = m.logged().0;
            (now.edited, now.text) = (true, m.text);
            keep(&mut lock(&t.kept).recent, m.guid, now, 3000);
            self.aside(move |b| b.edited(&key, &new)).await;
        }
    }

    /// A FaceTime call: on the page while it rings, and words to say why it wasn't taken.
    async fn facetime(self: &Arc<Self>, t: &There, v: Value, state: &str) {
        let v = match &v { Value::String(s) => serde_json::from_str(s).unwrap_or_default(), _ => v };
        let who = [&v["caller"], &v["address"], &v["handle"]["address"]].into_iter().map(py::text_or_empty).find(|a| !a.is_empty()).unwrap_or_default();
        let chat = people::on_imessage(&who);
        if chat.is_empty() || py::truthy(&v["is_outgoing"]) { return }
        let state = if state.is_empty() { Some(py::text_or_empty(&v["status"])).filter(|s| !s.is_empty()).unwrap_or("incoming".into()) } else { state.into() };
        let of = chat.clone();
        match &*state {
            "incoming" => {
                self.aside(move |b| b.call(&of, "ringing")).await;
                let (name, known) = { let k = lock(&t.kept); (k.called(&who), !k.of(&chat, "guid").is_empty()) };
                self.say(&format!("[iMessage] {name} is calling on FaceTime."));
                let quiet = { let n = lock(&self.now); n.paused || n.quiet.contains(&chat) || n.ignored.contains(&chat) };
                if t.set.excuses && known && !quiet { let me = self.clone(); self.meanwhile(async move { me.excuse(&chat, &name).await }) }
            }
            "disconnected" | "ended" => self.aside(move |b| b.call(&of, "ended")).await,
            _ => {}
        }
    }

    // ── What goes out ──────────────────────────────────────────────────────────────────────────────────────────

    async fn writes(self: &Arc<Self>, t: &Arc<There>) {
        loop {
            let some = self.aside(|b| ["responses", "outgoing"].iter().any(|f| py::truthy(&b.read(f)))).await;
            if !some { let _ = timeout(Duration::from_secs(10), self.go.notified()).await; continue }
            // It is only taken once it may go, so that it can still be stopped until then.
            let wait = lock(&t.pace).wait(clock::now());
            if wait > 0.0 { sleep(Duration::from_secs_f64(wait.min(60.0))).await; continue }
            let next = self.aside(|b| {
                b.change("responses", json!({}), |all| { let all = all.as_object_mut()?; let id = all.keys().next()?.clone(); all.shift_remove(&id).map(|one| (id, one)) })
                    .or_else(|| b.change("outgoing", json!([]), |all| { let all = all.as_array_mut()?; (!all.is_empty()).then(|| (String::new(), all.remove(0))) }))
            }).await;
            match next { Some((id, one)) if id.is_empty() => self.writes_first(t, &one).await, Some((id, one)) => self.answers(t, id, one).await, None => {} }
            self.saves(t).await;
        }
    }
    fn went(&self, t: &There) { lock(&t.pace).sent(clock::now(), &mut lock(&self.dice)) }

    /// An answer to somebody.
    async fn answers(self: &Arc<Self>, t: &Arc<There>, id: String, mut one: Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (chat, words, react) = (text("chat"), text("text"), text("react"));
        if chat.is_empty() || words.is_empty() && react.is_empty() { return }
        let (name, on, at, by_hand, last) = {
            let mut k = lock(&t.kept);
            let (on, at) = k.asked.shift_remove(&id).unwrap_or_else(|| (String::new(), py::float(&one["at"]).unwrap_or(0.0)));
            (Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| k.name(&chat)), on, at, k.by_hand.get(&chat).copied().unwrap_or(0.0), k.last.get(&chat).copied().unwrap_or(0.0))
        };
        if at > 0.0 && by_hand > at { return self.say(&format!("[iMessage] Not sending the reply to {name}: someone answered from the Mac or the iPhone.")) }
        // In a thread when others wrote since what it answers, or as it is set.
        let thread = t.set.threads == "always" || t.set.threads != "never" && last > at + 1.0;
        let how = How { react, on: Some(text("react_to")).filter(|r| !r.is_empty()).unwrap_or(on.clone()), answers: if thread { on } else { String::new() }, effect: text("effect"), fixed: text("fixed") };
        match self.writes_to(t, &chat, &name, &words, &how).await {
            Ok(()) => {
                self.went(t);
                if t.set.dry { self.no_state(&chat) }
                if !words.is_empty() { self.say(&format!("sent to {name}{}", if t.set.dry { " (dry run)" } else { "" })) }
            }
            Err((e, left)) => {
                let tries = py::int(&one["_attempts"]).unwrap_or(0) + 1;
                if e.password || tries >= 3 {
                    self.iwarn(&format!("Not sent to {name}: {}.", e.why));
                    return self.state(&chat, "failed", None, &e.why)
                }
                // Only what hasn't gone yet is tried again.
                if left != words { one["fixed"] = "".into(); one["react"] = "".into(); one["effect"] = "".into() }
                for (k, v) in [("text", left.into()), ("chat", chat.into()), ("name", name.into()), ("at", at.into()), ("_attempts", tries.into())] { one[k] = v }
                self.aside(move |b| b.change("responses", json!({}), |all| { all[id] = one; Some(()) })).await;
                self.rest(1.5).await;
            }
        }
    }

    /// Something it sends by itself: what a person wrote on the page, a nudge, a picture, a voice message.
    async fn writes_first(self: &Arc<Self>, t: &Arc<There>, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (chat, words, image, voice) = (text("chat"), text("message"), text("image"), text("voice"));
        if chat.is_empty() || [&words, &image, &voice].iter().all(|s| s.is_empty()) { return }
        let (name, guid) = { let k = lock(&t.kept); (Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| k.name(&chat)), k.of(&chat, "guid")) };
        let to = To { guid: &guid, chat: &chat, name: &name };
        let got = async {
            if guid.is_empty() {
                if words.is_empty() { self.iwarn(&format!("No conversation with {name} to send that to.")); return Ok(false) }
                return self.writes_to(t, &chat, &name, &words, &How::default()).await.map(|()| true).map_err(|e| e.0)
            }
            if !image.is_empty() && Path::new(&image).exists() { self.sends_file(t, to, Path::new(&image), false).await?; }
            if !voice.is_empty() {
                if !t.set.voice { self.iwarn("Voice messages are off for this account (Settings, iMessage).") } else if Path::new(&voice).exists() { self.sends_file(t, to, Path::new(&voice), true).await?; }
                let _ = tokio::fs::remove_file(&voice).await;
            }
            if !words.is_empty() { self.bubbles_to(t, to, &words, &How::default()).await.map_err(|e| e.0)? }
            Ok(true)
        }.await;
        match got { Ok(true) => self.went(t), Ok(false) => {} Err(e) => { self.iwarn(&format!("Not sent to {name}: {}", e.why)); self.state(&chat, "failed", None, &e.why) } }
    }

    /// In their chat, or in a new one. Err: why not, and what is left to say.
    async fn writes_to(self: &Arc<Self>, t: &Arc<There>, chat: &str, name: &str, words: &str, how: &How) -> Result<(), (No, String)> {
        let of = |what: &str| lock(&t.kept).of(chat, what);
        let guid = of("guid");
        if !guid.is_empty() { return self.bubbles_to(t, To { guid: &guid, chat, name }, words, how).await }
        let all = |why: No| (why, words.to_string());
        let address = [of("address"), people::address(chat)].into_iter().find(|a| !a.is_empty()).ok_or_else(|| all(No { why: NO_CHAT.into(), password: false }))?;
        let lines = bubbles(words);
        self.begins(t, &address, lines.first().map_or("", |l| l)).await.map_err(all)?;
        let (rest, guid) = (lines.get(1..).unwrap_or_default().join("\n"), of("guid"));
        if rest.is_empty() || guid.is_empty() { Ok(()) } else { self.bubbles_to(t, To { guid: &guid, chat, name }, &rest, &How::default()).await }
    }

    /// A conversation with somebody it hasn't one with, begun with the first thing it says.
    async fn begins(self: &Arc<Self>, t: &Arc<There>, address: &str, words: &str) -> Result<Value, No> {
        static MAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[^@\s]+@[^@\s]+\.[a-z]{2,}$").unwrap());
        let clean = address.trim();
        let bare: String = clean.chars().filter(|c| !c.is_whitespace() && !"().-".contains(*c)).collect();
        let number = bare.strip_prefix('+').unwrap_or(&bare);
        let number = (6..=20).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
        if !number && !MAIL.is_match(clean) { return Err(No { why: "a phone number (with its country code) or an email address".into(), password: false }) }
        let to = if number { bare } else { clean.to_string() };
        let chat = people::on_imessage(&to);
        let service = if t.private() && t.mac.has_it(&to).await == Some(false) { "SMS" } else { "iMessage" };
        let put = |new: Vec<(&'static str, Value)>| {
            let (t, chat) = (t.clone(), chat.clone());
            self.aside(move |b| { let mut k = lock(&t.kept); let mut one = k.chats.get(&chat).and_then(Value::as_object).cloned().unwrap_or_default(); one.extend(new.into_iter().map(|(k, v)| (k.to_string(), v))); k.chats.insert(chat, one.into()); b.saves_chats(&k) })
        };
        let name = lock(&t.kept).called(&to);
        put(vec![("address", to.clone().into()), ("name", name.clone().into()), ("seen", clock::now().into()), ("service", service.into())]).await;
        let mut out = json!({ "ok": true, "chat": chat, "service": service, "started": false });
        if words.is_empty() { return Ok(out) }
        if t.set.dry { out["dry"] = true.into(); return Ok(out) }
        let temp = own_id();
        note(&mut lock(&t.kept).own, temp.clone(), 500);
        let new = t.mac.begin(&to, words, t.by(false), &temp, service).await?;
        if let Some(guid) = new["guid"].as_str().filter(|g| !g.is_empty()) {
            put(vec![("guid", guid.into())]).await;
            // Its feed can say so after this, or before: whichever is first writes it down.
            for m in new["messages"].as_array().into_iter().flatten() { let m = lock(&t.kept).went(m); self.shows(t, To { guid, chat: &chat, name: &name }, &m).await }
        }
        out["started"] = true.into();
        Ok(out)
    }

    /// As a person does: it reads what they wrote, taps back if it wants to, and then types and sends one line after the other.
    /// Err: why not, and what is left to say.
    async fn bubbles_to(self: &Arc<Self>, t: &There, to: To<'_>, words: &str, how: &How) -> Result<(), (No, String)> {
        let (private, dry) = (t.private(), t.set.dry);
        if t.set.reads && private && !dry { let _ = t.mac.seen(to.guid).await; }
        self.rest(self.between(0.7, 2.5)).await;
        if let Some((what, emoji)) = what::tapback(&how.react).filter(|_| !how.on.is_empty() && t.set.taps) {
            self.taps(t, to, &how.on, what, emoji).await;
            if !words.is_empty() { self.rest(self.between(0.6, 2.0)).await }
        }
        let (lines, mut gone) = (bubbles(words), Vec::new());
        let dots = private && !dry && t.set.types;
        let mut stopped = None;
        for (i, line) in lines.iter().enumerate() {
            if dots { let _ = t.mac.typing(to.guid, true).await; }
            self.rest((line.chars().count() as f64 / self.between(3.5, 7.0)).clamp(1.2, 14.0)).await;
            let (answers, effect) = if i == 0 { (&*how.answers, &*how.effect) } else { ("", "") };
            if dry { self.say(&format!("(dry run) to {}: {line}{}", to.name, if effect.is_empty() { "" } else { " (with an effect)" })) }
            else { match self.says_line(t, to.guid, line, answers, effect).await { Ok(m) => { self.shows(t, to, &m).await; gone.push(m) } Err(e) => { stopped = Some((e, lines[i..].join("\n"))); break } } }
            if i + 1 < lines.len() { self.rest(self.between(0.5, 2.0)).await }
        }
        if dots && !lines.is_empty() { let _ = t.mac.typing(to.guid, false).await; }
        if let Some(stopped) = stopped { return Err(stopped) }
        if !how.fixed.is_empty() && t.set.typos && private && !dry { self.fixes(t, to, &lines, &bubbles(&how.fixed), &gone).await }
        Ok(())
    }

    /// What went, on the page as soon as it has.
    async fn shows(self: &Arc<Self>, t: &There, to: To<'_>, m: &Option<Message>) {
        let row = { let k = lock(&t.kept); m.iter().map(|m| k.row(m)).collect() };
        self.shares(to.chat, to.name, row).await
    }

    async fn taps(self: &Arc<Self>, t: &There, to: To<'_>, on: &str, what: &str, emoji: &str) {
        if !t.private() { return self.say(&format!("[iMessage] Would have tapped back {emoji} for {}: tapbacks need BlueBubbles' Private API.", to.name)) }
        if t.set.dry { return self.say(&format!("(dry run) tapback {emoji} for {}", to.name)) }
        if let Err(e) = t.mac.react(to.guid, on, what).await { return self.iwarn(&format!("The tapback for {} did not take: {}", to.name, e.why)) }
        let row = { let mut k = lock(&t.kept); k.tap(on, "me", Some(emoji)); k.recent.get(on).map(|m| k.row(m)) };
        self.shares(to.chat, to.name, row.into_iter().collect()).await;
        self.say(&format!("[iMessage] Tapped back {emoji} for {}", to.name));
    }

    async fn says_line(&self, t: &There, chat: &str, words: &str, answers: &str, effect: &str) -> Result<Option<Message>, No> {
        let private = t.private();
        let (answers, effect, temp) = (if private { answers } else { "" }, if private && t.set.effects { effect } else { "" }, own_id());
        {
            let (mut k, now) = (lock(&t.kept), clock::now() * 1000.0);
            note(&mut k.own, temp.clone(), 500);
            // It comes back as said by the account. By these words it is known to be its own.
            let all = k.sent.entry(chat.into()).or_default();
            all.retain(|(_, at)| now - at < 300_000.0);
            all.push((words.trim().into(), now));
        }
        let got = t.mac.say(&Line { chat, words, by: t.by(!answers.is_empty() || !effect.is_empty()), temp: &temp, answers, effect }).await?;
        Ok(lock(&t.kept).went(&got))
    }

    async fn sends_file(self: &Arc<Self>, t: &There, to: To<'_>, file: &Path, voice: bool) -> Result<(), No> {
        let end = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        let kind = match &*end { "jpg" | "jpeg" => "image/jpeg", "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp", "heic" => "image/heic", "mp4" => "video/mp4", "mov" => "video/quicktime", "mp3" => "audio/mpeg", "m4a" => "audio/mp4", "wav" => "audio/wav", _ => "application/octet-stream" };
        let data = tokio::fs::read(file).await.map_err(|e| No { why: py::os_error(&e), password: false })?;
        if t.set.dry { self.say(&format!("(dry run) {} for {}", if voice { "a voice message" } else { "a picture" }, to.name)); return Ok(()) }
        // What a phone would call it.
        let name = if voice { "Audio Message.mp3".into() } else { format!("IMG_{}.{}", 1000 + (self.roll() * 8999.0) as u32, if end == "jpeg" { "jpg" } else { &end }) };
        let temp = own_id();
        note(&mut lock(&t.kept).own, temp.clone(), 500);
        let got = t.mac.send(&Line { chat: to.guid, words: &name, by: t.by(false), temp: &temp, answers: "", effect: "" }, kind, voice && end == "mp3", &data).await?;
        let m = lock(&t.kept).went(&got);
        self.shows(t, to, &m).await;
        self.say(&format!("[iMessage] {} sent to {}", if voice { "Voice message" } else { "Picture" }, to.name));
        Ok(())
    }

    /// It saw what it wrote: a slip in a bubble is put right a moment later. Never more than a slip.
    async fn fixes(self: &Arc<Self>, t: &There, to: To<'_>, said: &[String], meant: &[String], gone: &[Option<Message>]) {
        if said.len() != meant.len() { return }
        for ((said, meant), m) in said.iter().zip(meant).zip(gone) {
            let Some(m) = m.as_ref().filter(|_| said != meant && said.chars().count().abs_diff(meant.chars().count()) <= 3) else { continue };
            self.rest(self.between(2.5, 9.5)).await;
            if let Err(e) = t.mac.edit(&m.guid, meant).await { self.iwarn(&format!("Could not fix the typo for {}: {}", to.name, e.why)); continue }
            if let Some(m) = lock(&t.kept).recent.get_mut(&m.guid) { m.text = meant.clone() }
            let (key, new) = (key(&m.guid), meant.clone());
            self.aside(move |b| b.edited(&key, &new)).await;
            self.say(&format!("[iMessage] Fixed a typo in what it sent {}", to.name));
        }
    }

    // ── What the panel asks ──────────────────────────────────────────────────────────────────────────────────────

    pub(super) async fn on_imessage(self: &Arc<Self>, op: &str, with: Value) -> Value {
        let Some(t) = self.mac.get().filter(|t| t.ready()) else { return no("iMessage is not ready yet; try again in a moment") };
        let got = self.asked_for(t, op, &with).await.unwrap_or_else(|e| no(e.why));
        self.saves(t).await;
        got
    }

    async fn asked_for(self: &Arc<Self>, t: &Arc<There>, op: &str, with: &Value) -> Result<Value, No> {
        static CHAT: LazyLock<Regex> = LazyLock::new(|| Regex::new("^(im_[a-z0-9_]{1,77}|img_[a-z0-9]{4,40})$").unwrap());
        let text = |k: &str| py::text_or_empty(&with[k]);
        let needs = |what: &str| no(format!("{what} need BlueBubbles' Private API, which is off on the Mac"));
        match op {
            "state" => { let i = lock(&t.info); return Ok(json!({ "ok": true, "server": t.mac.host(), "live": t.live.load(Relaxed), "private_api": i.private, "helper": i.helper, "account": i.account, "macos": i.macos, "bluebubbles": i.version })) }
            // Anybody can write to anybody.
            "friends" => return Ok(json!({ "ok": true, "requests": [] })),
            "friend" => return Ok(no("iMessage has no requests to answer")),
            "add_friend" => return self.begins(t, &Some(text("username")).filter(|u| !u.is_empty()).unwrap_or(text("address")), &text("text")).await,
            _ => {}
        }
        let chat = text("chat");
        if !CHAT.is_match(&chat) { return Ok(no("which chat?")) }
        let (name, at, address) = { let k = lock(&t.kept); (Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| k.name(&chat)), k.of(&chat, "guid"), [k.of(&chat, "address"), people::address(&chat)].into_iter().find(|a| !a.is_empty()).unwrap_or_default()) };
        let to = To { guid: &at, chat: &chat, name: &name };
        let on = guid(&text("key")).to_string();
        Ok(match op {
            "history" if at.is_empty() => json!({ "ok": true, "messages": [] }),
            "history" => {
                let past = t.past(&at, py::int(&with["limit"]).filter(|n| *n != 0).unwrap_or(60).clamp(10, 200) as usize).await?;
                let k = lock(&t.kept);
                json!({ "ok": true, "messages": past.iter().map(|m| k.row(m)).collect::<Vec<_>>() })
            }
            "send" => {
                let words = py::cut(&text("text"), 4000).to_string();
                let files: Vec<PathBuf> = with["images"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).filter(|f| f.exists()).collect();
                if words.is_empty() && files.is_empty() { return Ok(no("nothing to send")) }
                if at.is_empty() {
                    if words.is_empty() { return Ok(no("no conversation with them yet: write to them first")) }
                    self.begins(t, &address, &words).await?;
                    self.went(t);
                    return Ok(json!({ "ok": true, "messages": [], "sent": "" }))
                }
                for f in &files { self.sends_file(t, to, f, false).await? }
                let (answers, mut rows) = (text("reply_to"), Vec::new());
                if !words.is_empty() {
                    if t.set.dry { self.say(&format!("(dry run) to {name}: {words}")) }
                    else if let Some(m) = self.says_line(t, &at, &words, guid(&answers), "").await? { rows.push(lock(&t.kept).row(&m)) }
                }
                self.went(t);
                let mut out = json!({ "ok": true, "sent": rows.last().map_or("".into(), |m| m["key"].clone()), "messages": rows });
                if !answers.is_empty() { out["replied"] = (!words.is_empty() && !guid(&answers).is_empty() && t.private()).into() }
                out
            }
            "react" if !t.private() => needs("Tapbacks"),
            "edit" if !t.private() => needs("Edits"),
            "unsend" if !t.private() => needs("Unsending"),
            "react" | "edit" | "unsend" if on.is_empty() => no("which message?"),
            "react" => {
                let Some((what, emoji)) = what::tapback(&text("emoji")) else { return Ok(no(format!("iMessage only has {}", what::TAPBACKS.map(|t| t.1).join(" ")))) };
                let off = py::truthy(&with["remove"]);
                t.mac.react(&at, &on, &format!("{}{what}", if off { "-" } else { "" })).await?;
                let mut k = lock(&t.kept);
                k.tap(&on, "me", (!off).then_some(emoji));
                json!({ "ok": true, "reactions": k.reactions(&on) })
            }
            "unsend" => { t.mac.unsend(&on).await?; json!({ "ok": true }) }
            "edit" => { t.mac.edit(&on, py::cut(&text("text"), 4000)).await?; json!({ "ok": true }) }
            _ => no(format!("unknown request {op}")),
        })
    }
}

impl There {
    async fn looks_at_it(&self) -> Result<(), No> {
        let got = self.mac.info().await?;
        let of = |k: &str| py::text_or_empty(&got[k]);
        *lock(&self.info) = Info { private: py::truthy(&got["private_api"]), helper: py::truthy(&got["helper_connected"]), account: Some(of("detected_imessage")).filter(|a| !a.is_empty()).unwrap_or_else(|| of("detected_icloud")), macos: of("os_version"), version: of("server_version") };
        Ok(())
    }
}
