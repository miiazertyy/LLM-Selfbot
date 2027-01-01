//! Telegram's side of the bridge (the _telegram parts of app/platforms/snapchat_bridge.py). The account is open in this program, so
//! it has no runner: what comes in goes into the file a runner would write, and what goes out is taken from the ones it would read.
use super::{Bridge, reactions};
use crate::{accounts::real, address::{self, Proxy}, careful::Careful, chats::keep, clock, config::get, gallery::lock, ipc, pace::Pace, paths::write_whole, py, telegram::{Came, OUT, Telegram, Trouble, what, who}};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, path::{Path, PathBuf}, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::{Instant, sleep, sleep_until, timeout}};

/// How it is with Telegram, as the account's card shows it, and the account while it is signed in.
#[derive(Default)]
pub(super) struct Line { state: String, there: Option<Arc<There>>, more: serde_json::Map<String, Value> }
pub(super) struct There { tg: Telegram, set: Set }

/// Its settings: telegram:, and what .env says over them.
#[derive(Clone, Default)]
struct Set {
    reads: bool, types: bool, reacts: bool, keeps: bool, groups: bool, channels: bool, voice: bool, excuses: bool, typos: bool, nights: bool, dry: bool,
    /// Several messages in a row are answered once: how long after the last.
    burst: Duration, hourly: i64,
    /// What it answers to in a group.
    names: Vec<String>,
}

/// How to sign in: the application's number, what is kept of the sign-in, and through what.
type Keys = (i32, String, Option<Proxy>);

/// Longer than this a message doesn't wait for what Telegram asked: it is dropped.
const PATIENCE: i64 = 300;

enum One<'a> { Line(&'a str, Option<i32>), File(&'a Path, &'a str, bool) }

/// What to say: words, files, or a voice message.
#[derive(Default)]
struct Say { words: String, files: Vec<PathBuf>, voice: Option<PathBuf>, answers: Option<i32>, by_hand: bool }

fn no(why: impl ToString) -> Value { json!({ "ok": false, "reason": why.to_string() }) }
fn lines(words: &str) -> impl Iterator<Item = &str> { words.split('\n').filter(|l| !l.trim().is_empty()) }

impl Bridge {
    pub(super) async fn telegram(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (mut set, pace, keys) = self.aside(move |b| b.telegram_set(&cfg)).await;
        let (api, session, proxy) = match keys {
            Ok(keys) => keys,
            Err((state, log)) => { self.at("needs-you", state).await; return self.wrong(self.on.name, log) }
        };
        let mut wait = 5.0;
        let mut told = String::new();
        loop {
            if told.is_empty() { self.at("starting", "Connecting to Telegram").await }
            match Telegram::connect(&session, api, proxy.clone(), pace.clone()).await {
                Ok((tg, updates)) => {
                    (wait, told) = (5.0, String::new());
                    set.names = self.answers_to(&tg).await;
                    if self.signed_in(Arc::new(There { tg, set: set.clone() }), updates).await { return self.out().await }
                }
                Err(Trouble::Out) => return self.out().await,
                Err(Trouble::Lost(why)) => {
                    let why = format!("Telegram could not be reached: {why}. It keeps trying.");
                    if why != told { self.at("starting", &why).await; self.wrong(self.on.name, &why); told = why }
                }
                Err(e) => { self.at("logged-out", &format!("Telegram would not let it in: {e}")).await; return self.wrong(self.on.name, &format!("Could not connect: {e}")) }
            }
            self.rest(wait).await;
            wait = (wait * 2.0).min(60.0);
        }
    }

    async fn out(self: &Arc<Self>) { self.at("logged-out", OUT).await; self.wrong(self.on.name, OUT) }

    fn telegram_set(&self, cfg: &Value) -> (Set, Pace, Result<Keys, (&'static str, &'static str)>) {
        let env = crate::env::read(&self.paths);
        let said = |name: &str| env.get(&format!("TELEGRAM_{name}")).cloned().or_else(|| std::env::var(format!("TELEGRAM_{name}")).ok()).filter(|v| !v.is_empty());
        let set = |key: &str| get(cfg, &format!("telegram.{key}")).filter(|v| !v.is_null());
        let on = |name, key, or| said(name).map_or_else(|| set(key).map_or(or, py::truthy), |v| matches!(&*v.trim().to_lowercase(), "1" | "true" | "yes" | "on"));
        let n = |name, key, or| said(name).map(Value::from).or(set(key).cloned()).and_then(|v| py::int(&v)).unwrap_or(or);
        let careful = Careful::of(cfg);
        if let Some(how) = careful.told() { self.say(&format!("[Telegram] {how}")) }
        let hourly = n("MAX_SENDS_PER_HOUR", "max_sends_per_hour", 30);
        let pace = {
            let mut dice = lock(&self.dice);
            let least = careful.pace(n("MIN_SEND_GAP_MS", "min_send_gap_ms", 8000), &mut dice);
            let most = careful.pace(n("MAX_SEND_GAP_MS", "max_send_gap_ms", 30000), &mut dice).max(least);
            Pace::new(least as f64 / 1000.0, most as f64 / 1000.0, careful.rate(hourly).max(1) as usize, said("QUIET_HOURS").or(set("quiet_hours").map(py::text_or_empty)).unwrap_or_default())
        };
        let set = Set {
            reads: on("READ_RECEIPTS", "read_receipts", true), types: on("TYPING", "typing_indicator", true), reacts: on("REACTIONS", "reactions", true), keeps: on("KEEP_MEDIA", "keep_media", true),
            groups: on("GROUPS", "groups", false), channels: on("CHANNELS", "channels", false), voice: on("VOICE_NOTES", "voice_notes", true), excuses: on("CALL_TEXT", "call_text", true), typos: on("FIX_TYPOS", "fix_typos", true),
            nights: on("NIGHT_OFFLINE", "night_offline", true), dry: on("DRY_RUN", "dry_run", false), burst: Duration::from_millis(n("BURST_MS", "burst_ms", 4000).clamp(0, 60000) as u64), hourly, names: Vec::new(),
        };
        let key = |name: &str| real(&env, &format!("TELEGRAM_{name}_{}", self.n));
        let keys = match (key("API_ID").and_then(|v| v.parse().ok()), key("API_HASH"), key("SESSION")) {
            (Some(api), Some(_), Some(session)) => match key("PROXY") {
                None => Ok((api, session, None)),
                // Never without it: then Telegram would see where it is.
                Some(p) => address::proxy(&p).map(|p| (api, session, Some(p))).ok_or(("The proxy of this account can't be read. Correct it on the Accounts page.", "Its proxy can't be read, so it doesn't connect.")),
            },
            _ => Err(("This Telegram account is not signed in yet. Sign it in on the Accounts page.", "No sign-in saved for this account.")),
        };
        (set, pace, keys)
    }

    /// The words its persona answers to, its @username and its first name.
    async fn answers_to(self: &Arc<Self>, tg: &Telegram) -> Vec<String> {
        let cfg = self.cfg().await.1;
        let words = get(&cfg, "bot.trigger").map(py::text_or_empty).unwrap_or_default();
        words.split(',').chain([&*tg.me.username, tg.me.name.split(' ').next().unwrap_or("")]).map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()
    }

    /// How it is, for the account's card.
    pub(super) async fn at(self: &Arc<Self>, state: &str, detail: &str) {
        let who = { let mut line = lock(&self.line); line.state = state.into(); line.there.as_ref().map(|t| t.tg.who()) };
        let mut all = json!({ "state": state, "detail": detail, "at": clock::now(), "account": self.n });
        if let Some(Value::Object(who)) = who { all.as_object_mut().expect("one").extend(who) }
        all.as_object_mut().expect("one").extend(lock(&self.line).more.clone());
        self.aside(move |b| b.write("state", &all)).await;
    }
    /// Said with its state from now on, until it isn't so any more.
    pub(super) fn says_more(&self, what: &str, v: Option<Value>) { let more = &mut lock(&self.line).more; match v { Some(v) => { more.insert(what.into(), v); } None => { more.shift_remove(what); } } }
    fn is_at(&self, state: &str) -> bool { lock(&self.line).state == state }
    pub(super) fn there(&self) -> Option<Arc<There>> { lock(&self.line).there.clone() }
    pub(super) fn leaves(&self) { lock(&self.line).there = None }

    /// For as long as it is signed in. Whether the sign-in is gone; its connection is, otherwise.
    async fn signed_in(self: &Arc<Self>, there: Arc<There>, updates: grammers_client::sender::UpdatesReceiver) -> bool {
        let (me, set) = (&there.tg.me, &there.set);
        lock(&self.line).there = Some(there.clone());
        let own = [me.username.clone(), me.phone.clone(), who::number(&me.id).map(|n| n.1.to_string()).unwrap_or_default()].into_iter().find(|s| !s.is_empty());
        let known = json!({ "username": own, "display_name": me.name, "at": clock::now() });
        self.aside(move |b| { let _ = write_whole(&b.paths.config(&format!("identity_telegram_{}.json", b.n)), known.to_string()); }).await;
        let named = if me.username.is_empty() { String::new() } else { format!(" (@{})", me.username) };
        self.say(&format!("[Telegram] Signed in as {}{named}. Groups {}, {} sends an hour at most.", me.name, if set.groups { "on" } else { "off" }, set.hourly));
        self.at("ready", "").await;
        let (to, from) = mpsc::unbounded_channel();
        let gone = tokio::select! {
            gone = self.listens(&there, updates, to) => gone,
            _ = self.takes_in(&there, from) => false,
            _ = self.sends(&there) => false,
            _ = self.people(&there) => false,
        };
        self.leaves();
        gone
    }

    /// What Telegram says, as it says it: it is read elsewhere, so nothing waits for a video to be there.
    async fn listens(self: &Arc<Self>, there: &There, mut updates: grammers_client::sender::UpdatesReceiver, to: mpsc::UnboundedSender<Came>) -> bool {
        loop {
            let why = match there.tg.next(&mut updates).await {
                Ok(all) => { for c in all { let _ = to.send(c); } continue }
                Err(Trouble::Out) => return true,
                Err(e) => e,
            };
            self.at("starting", &format!("Lost its connection to Telegram: {why}")).await;
            self.wrong(self.on.name, &format!("Lost its connection to Telegram: {why}"));
            let mut wait = 2.0;
            loop {
                self.rest(wait).await;
                match there.tg.there_again().await { Ok(()) => break, Err(Trouble::Out) => return true, Err(_) if there.tg.over() => return false, Err(_) => wait = (wait * 2.0).min(60.0) }
            }
            self.say("[Telegram] Connected again.");
            self.at("ready", "").await;
        }
    }

    // ── What comes in ───────────────────────────────────────────────────────────────────────────────────────────────────
    async fn takes_in(self: &Arc<Self>, there: &Arc<There>, mut from: mpsc::UnboundedReceiver<Came>) {
        let mut waiting: Vec<(Instant, Value)> = Vec::new();
        loop {
            let next = waiting.iter().map(|w| w.0).min();
            let came = tokio::select! {
                c = from.recv() => match c { Some(c) => Some(c), None => return },
                _ = sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => None,
            };
            let new = match came { Some(c) => self.came_in(there, c).await, None => None };
            if let Some(new) = new {
                let until = Instant::now() + there.set.burst;
                match waiting.iter().position(|(_, w)| w["channel_id"] == new["channel_id"]) {
                    // Only one picture, and one video, is looked at for an answer.
                    Some(i) if ["image_url", "video_url", "audio_url"].iter().any(|k| waiting[i].1.get(k).is_some() && new.get(k).is_some()) => { let one = std::mem::replace(&mut waiting[i], (until, new)).1; self.takes(one).await }
                    Some(i) => { let old = std::mem::take(&mut waiting[i].1); waiting[i] = (until, together(old, new)) }
                    None => waiting.push((until, new)),
                }
            }
            let now = Instant::now();
            while let Some(i) = waiting.iter().position(|(until, _)| *until <= now) { let one = waiting.remove(i).1; self.takes(one).await }
        }
    }

    /// Something to answer.
    pub(super) async fn takes(self: &Arc<Self>, one: Value) {
        self.aside(move |b| b.change("incoming", json!([]), |all| { let all = all.as_array_mut()?; all.push(one); let old = all.len().saturating_sub(300); all.drain(..old); Some(()) })).await;
        self.came.notify_one();
    }

    /// One thing that happened, and what there is to answer in it.
    async fn came_in(self: &Arc<Self>, there: &There, c: Came) -> Option<Value> {
        match c {
            Came::Message(m) if m.out => {
                let (chat, key) = (who::of(&m.peer_id), who::key(&m.peer_id, m.id));
                if there.tg.its_own(&key).await { return None }
                let (row, name) = (what::row(&m, None), there.tg.about(&m).await.0.name);
                // You wrote it, on your phone or elsewhere.
                lock(&self.now).by_hand.insert(chat.clone(), clock::now());
                self.aside(move |b| {
                    b.live(&chat, &name, &row, true);
                    if b.drop_replies(&chat) | b.drop_outgoing(&chat) { b.say(&format!("You answered {name} on Telegram, so its reply was dropped")) }
                }).await;
            }
            Came::Message(m) => return self.message(there, &m).await,
            // Only what is on it changed, not its words.
            Came::Edited(m) => {
                let key = who::key(&m.peer_id, m.id);
                if let Some(r) = &m.reactions { self.reacted(who::of(&m.peer_id), key.clone(), what::reactions(r)).await }
                if !m.out && !m.edit_hide { let new = m.message.trim().to_string(); self.aside(move |b| b.edited(&key, &new)).await }
            }
            Came::Deleted(big, all) => self.aside(move |b| for id in all { b.deleted(&big.map_or(format!("t{id}"), |c| format!("t{c}_{id}"))) }).await,
            Came::Typing(chat) => self.tell(json!({ "t": "typing", "uid": chat })),
            Came::Reacted(peer, id, r) => self.reacted(who::of(&peer), who::key(&peer, id), what::reactions(&r)).await,
            Came::Calling(id, call) => {
                let chat = who::person(id);
                // Whoever it doesn't answer calls you, not it.
                let not = { let n = lock(&self.now); n.paused || n.quiet.contains(&chat) || n.ignored.contains(&chat) };
                if not { return None }
                let name = there.tg.known(&chat).map_or("Someone".into(), |k| k.name);
                self.say(&format!("[Telegram] {name} is calling."));
                let to = chat.clone();
                self.aside(move |b| b.call(&to, "ringing")).await;
                if let Err(e) = there.tg.hang_up(call).await { self.say(&format!("[Telegram] The call could not be declined: {e}")) }
                self.call(&chat, "");
                if there.set.excuses { let me = self.clone(); self.meanwhile(async move { me.excuse(&chat, &name).await }) }
            }
        }
        None
    }

    async fn message(self: &Arc<Self>, there: &There, m: &grammers_client::tl::types::Message) -> Option<Value> {
        let (tg, set) = (&there.tg, &there.set);
        let (chat, by) = tg.about(m).await;
        if chat.channel && !set.channels { return None }
        let (kind, mut text) = (what::kind(m), m.message.trim().to_string());
        if text.is_empty() && kind.is_none() { return None }
        // In a group it answers when it is called by its name, or when somebody answers it.
        let called = !chat.group || who::mentioned(&text, &set.names) || tg.answers_me(m).await;
        let (row, to, name) = (what::row(m, chat.group.then_some(&*by.name)), chat.id.clone(), chat.name.clone());
        self.aside(move |b| b.live(&to, &name, &row, called)).await;
        if !called { return None }
        if text.is_empty() { text = what::words(m).into() }
        let (id, mid) = (format!("tg{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)), who::key(&m.peer_id, m.id));
        let mut e = Map::from_iter([("id", json!(id)), ("user_id", json!(chat.id)), ("user_name", json!(chat.name)), ("channel_id", json!(chat.id)), ("ts", json!(m.date as f64)), ("mid", json!(mid)), ("react_to", json!(mid)), ("photo", json!(true)), ("voice", json!(set.voice)), ("tapbacks", json!(set.reacts)), ("typos", json!(set.typos))]
            .map(|(k, v)| (k.to_string(), v)));
        if chat.group { e.insert("group".into(), true.into()); e.insert("speaker".into(), by.name.into()); }
        if let Some(k) = kind { e.insert("kind".into(), k.into()); }
        if set.keeps {
            if kind == Some("sticker") { let is = what::sticker(m); text = if is.is_empty() { "[sticker]".into() } else { format!("[sticker: {is}]") } }
            match tg.fetch(m, &self.paths.config("temp")).await {
                Ok(Some((which, file))) => { e.insert(which.into(), format!("file://{}", file.display()).into()); }
                Ok(None) => {}
                Err(why) => self.say(&format!("[Telegram] Could not fetch what they sent: {why}")),
            }
        }
        e.insert("content".into(), text.into());
        Some(e.into())
    }

    async fn reacted(self: &Arc<Self>, chat: String, key: String, now: Value) {
        self.aside(move |b| { let now = reactions(&now); if keep::reactions(&b.paths, b.log, &key, &now).is_some() { b.tell(json!({ "t": "reactions", "uid": chat, "mid": key, "reactions": now })) } }).await;
    }

    /// Says in words why the call wasn't taken.
    pub(super) async fn excuse(self: &Arc<Self>, chat: &str, name: &str) {
        if let Some(words) = self.excuse_for(chat, name).await { self.send_on_its_own(chat, &words, None).await }
    }

    // ── What goes out ───────────────────────────────────────────────────────────────────────────────────────────────────
    /// One after the other, the answers first.
    async fn sends(self: &Arc<Self>, there: &There) {
        loop {
            let next = self.aside(|b| {
                b.change("responses", json!({}), |all| { let all = all.as_object_mut()?; let id = all.keys().next()?.clone(); all.shift_remove(&id) }).map(|one| (true, one))
                    .or_else(|| b.change("outgoing", json!([]), |all| { let all = all.as_array_mut()?; (!all.is_empty()).then(|| all.remove(0)) }).map(|one| (false, one)))
            }).await;
            let Some((answer, one)) = next else { let _ = timeout(Duration::from_secs(10), self.go.notified()).await; continue };
            let chat = py::text_or_empty(&one["chat"]);
            match self.sends_one(there, &chat, answer, &one).await {
                Ok(()) => {}
                Err(Trouble::Flood(n, doing)) => { self.flooded(n, doing).await; self.state(&chat, "failed", None, "Telegram asked it to wait") }
                Err(e) => { self.wrong(self.on.name, &format!("Could not send: {e}")); self.state(&chat, "failed", None, &e.to_string()); self.rest(5.0).await }
            }
        }
    }

    async fn sends_one(self: &Arc<Self>, there: &There, chat: &str, answer: bool, one: &Value) -> Result<(), Trouble> {
        let (tg, text) = (&there.tg, |k: &str| py::text_or_empty(&one[k]));
        while self.is_at("starting") { sleep(Duration::from_secs(1)).await }
        if answer && there.set.reads && !there.set.dry { tg.read(chat).await }
        if let (Some(mid), false, false) = (who::message(&text("react_to")), text("react").is_empty(), there.set.dry) {
            match tg.react(chat, mid, Some(&text("react"))).await {
                Ok(now) => self.reacted(chat.into(), text("react_to"), now.unwrap_or_else(|| json!([{ "name": text("react"), "count": 1, "mine": true }]))).await,
                Err(e) => self.say(&format!("[Telegram] The reaction did not go: {e}")),
            }
        }
        let words = [text("text"), text("message")].into_iter().find(|w| !w.is_empty()).unwrap_or_default();
        let file = |k: &str| Some(PathBuf::from(text(k))).filter(|f| !f.as_os_str().is_empty());
        let (files, voice) = (Vec::from_iter(file("image")), file("voice"));
        if words.is_empty() && files.is_empty() && voice.is_none() { self.no_state(chat); return Ok(()) }
        let keys = self.says(there, chat, Say { words: words.clone(), files, voice, ..Say::default() }).await?;
        let right = text("fixed");
        if right.is_empty() || keys.is_empty() { return Ok(()) }
        // It saw what it wrote.
        self.rest(self.between(2.5, 9.5)).await;
        for ((key, was), new) in keys.iter().zip(lines(&words)).zip(lines(&right)) {
            if was == new || tg.edit(chat, who::message(key).unwrap_or(0), new).await.is_err() { continue }
            let (key, new) = (key.clone(), new.to_string());
            self.aside(move |b| b.edited(&key, &new)).await;
            self.say(&format!("[Telegram] Fixed a typo in what it sent {}", self.called(chat)));
        }
        Ok(())
    }

    fn called(&self, chat: &str) -> String { Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into()) }

    /// Says something, a line at a time as a person does, and gives back what each is kept under.
    async fn says(self: &Arc<Self>, there: &There, chat: &str, say: Say) -> Result<Vec<String>, Trouble> {
        if there.set.dry { self.say(&format!("Dry run, not sent to {}: {}", self.called(chat), py::cut(&say.words, 120))); self.no_state(chat); return Ok(Vec::new()) }
        let mut all = Vec::new();
        for (i, f) in say.files.iter().take(4).enumerate() { all.push((One::File(f, if i == 0 { &say.words } else { "" }, false), "photo")) }
        if let Some(v) = &say.voice { all.push((One::File(v, "", true), "voice")) } else if say.files.is_empty() { all.extend(lines(&say.words).enumerate().map(|(i, line)| (One::Line(line, say.answers.filter(|_| i == 0)), ""))) }
        let mut keys = Vec::new();
        for (one, kind) in all {
            let key = self.says_one(there, chat, &one, say.by_hand).await?;
            let words = match one { One::File(_, "", true) => "[voice message]", One::File(_, "", _) => "[image]", One::Line(w, _) | One::File(_, w, _) => w }.to_string();
            let (to, k) = (chat.to_string(), key.clone());
            self.aside(move |b| b.live(&to, "", &json!({ "key": k, "mine": true, "at": clock::now() * 1000.0, "text": words, "kind": kind }), true)).await;
            keys.push(key);
        }
        self.say(&format!("sent to {}", self.called(chat)));
        Ok(keys)
    }

    async fn says_one(self: &Arc<Self>, there: &There, chat: &str, one: &One<'_>, by_hand: bool) -> Result<String, Trouble> {
        let (tg, dice) = (&there.tg, &self.dice);
        loop {
            // When the last ones are far enough back. A person who writes here doesn't wait for that, only what Telegram says goes.
            let held = lock(&tg.pace).held(clock::now());
            if by_hand && held > 0.0 { return Err(Trouble::Flood(held.ceil() as i64, "sending")) }
            if !by_hand { self.may_send(tg).await }
            if self.is_at("needs-you") { self.at("ready", "").await }
            let got = match one {
                One::Line(line, answers) => {
                    if there.set.types && !by_hand { self.types(tg, chat, line).await }
                    tg.say(chat, line, *answers, dice).await
                }
                One::File(file, words, voice) => tg.send_file(chat, file, words, *voice, None, dice).await,
            };
            match got { Err(Trouble::Flood(n, doing)) if !by_hand && n <= PATIENCE => self.flooded(n, doing).await, got => return got }
        }
    }

    /// Until it may send again by itself.
    async fn may_send(&self, tg: &Telegram) {
        loop { let wait = lock(&tg.pace).wait(clock::now()); if wait <= 0.0 { return } sleep(Duration::from_secs_f64(wait.min(60.0))).await }
    }

    /// The dots, for as long as the words take to write.
    async fn types(&self, tg: &Telegram, chat: &str, line: &str) {
        let mut left = (line.chars().count() as f64 / self.between(3.5, 7.0)).clamp(1.2, 8.0);
        while left > 0.0 {
            if tg.types(chat).await.is_err() { return }
            let some = left.clamp(0.5, 4.0);
            self.rest(some).await;
            left -= some;
        }
    }

    /// Telegram asked it to wait: said on its card, in the log and to its owner.
    async fn flooded(self: &Arc<Self>, n: i64, doing: &str) {
        let what = format!("Telegram asked it to wait {} min before {} again. It carries on by itself afterwards.", (n / 60).max(1), if doing.is_empty() { "sending" } else { doing });
        self.wrong(self.on.name, &what);
        self.at("needs-you", &what).await;
        self.aside(move |b| ipc::leave(&b.paths, &b.on.target(b.n), "send_error_notification", json!({ "title": "[Telegram] Telegram asked it to wait", "detail": what, "kind": "info" }))).await;
    }

    // ── Who it knows ────────────────────────────────────────────────────────────────────────────────────────────────────
    /// Its chats, their names and their pictures, every five minutes; and whether it shows as there.
    async fn people(self: &Arc<Self>, there: &There) {
        let mut day = None;
        loop {
            if !self.is_at("starting") {
                match self.faces(there).await { Ok(()) | Err(Trouble::Out | Trouble::Lost(_)) => {} Err(Trouble::Flood(n, doing)) => self.flooded(n, doing).await, Err(e) => self.say(&format!("[Telegram] Could not read its chats: {e}")) }
                let cfg = self.cfg().await.1;
                let now = Some(self.aside(move |b| b.quiet_until(&cfg).is_none()).await);
                if there.set.nights && now != day { day = now; there.tg.online(now == Some(true)).await }
                if self.is_at("needs-you") && lock(&there.tg.pace).held(clock::now()) <= 0.0 { self.at("ready", "").await }
            }
            self.rest(300.0).await;
        }
    }

    async fn faces(self: &Arc<Self>, there: &There) -> Result<(), Trouble> {
        let all = there.tg.chats(60, there.set.channels).await?;
        let on = self.paths.data.join("cache").join(self.on.people);
        let list = on.join(format!("contacts_{}.json", self.n));
        let had: Value = tokio::fs::read(&list).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let mut new = had.clone();
        for k in &all {
            lock(&self.now).names.insert(k.id.clone(), k.name.clone());
            let (file, face) = (format!("{}_{}.jpg", self.n, k.id), k.face.map(|f| f.0.to_string()));
            let at = on.join(&file);
            let mut one = new[&k.id].as_object().cloned().unwrap_or_default();
            one.insert("name".into(), k.name.clone().into());
            if k.group { one.insert("group".into(), true.into()); }
            match face {
                None => if one.shift_remove("file").is_some() { one.shift_remove("face"); let _ = tokio::fs::remove_file(&at).await; },
                Some(face) if one.get("face") != Some(&face.clone().into()) || !at.exists() => match there.tg.face(k, &at).await {
                    Ok(()) => { one.insert("file".into(), file.into()); one.insert("face".into(), face.into()); }
                    Err(e @ (Trouble::Flood(..) | Trouble::Lost(_) | Trouble::Out)) => return Err(e),
                    Err(_) => {}
                },
                _ => {}
            }
            if new[&k.id].as_object().is_none_or(|old| old != &one) { one.insert("seen".into(), clock::now().into()); new[&k.id] = one.into() }
        }
        if new != had { self.aside(move |_| { let _ = fs::create_dir_all(on).and_then(|_| write_whole(&list, new.to_string())); }).await }
        Ok(())
    }

    // ── What the panel asks ─────────────────────────────────────────────────────────────────────────────────────────────
    pub(super) async fn on_telegram(self: &Arc<Self>, op: &str, with: Value) -> Value {
        let Some(there) = self.there() else { return no("Telegram is not connected yet; try again in a moment") };
        match self.does(&there, op, &with).await {
            Ok(got) => got,
            Err(e) => { if let Trouble::Flood(n, doing) = &e { self.flooded(*n, doing).await } no(e) }
        }
    }

    async fn does(self: &Arc<Self>, there: &There, op: &str, with: &Value) -> Result<Value, Trouble> {
        let (tg, text) = (&there.tg, |k: &str| py::text_or_empty(&with[k]));
        let (chat, message) = (text("chat"), |k: &str| who::message(&text(k)));
        let most = |or: i64| py::int(&with["limit"]).filter(|n| *n > 0).unwrap_or(or).min(100) as i32;
        Ok(match op {
            "history" => json!({ "ok": true, "messages": tg.history(&chat, most(25)).await? }),
            "send" => {
                let files = with["images"].as_array().into_iter().flatten().map(|f| py::text(f).into()).collect();
                let keys = self.says(there, &chat, Say { words: text("text"), files, voice: None, answers: message("reply_to"), by_hand: true }).await?;
                let mut out = json!({ "ok": true, "sent": keys.last() });
                if !text("reply_to").is_empty() { out["replied"] = message("reply_to").is_some().into() }
                out
            }
            "react" => {
                let (emoji, Some(mid)) = (text("emoji"), message("key")) else { return Ok(no("That message isn't one of Telegram's.")) };
                if emoji.is_empty() { return Ok(no("Which reaction?")) }
                let off = py::truthy(&with["remove"]);
                let now = tg.react(&chat, mid, (!off).then_some(&*emoji)).await?;
                json!({ "ok": true, "reactions": now.unwrap_or_else(|| if off { json!([]) } else { json!([{ "name": emoji, "count": 1, "mine": true }]) }) })
            }
            "add_friend" => {
                let k = tg.find(&text("username")).await?;
                lock(&self.now).names.insert(k.id.clone(), k.name.clone());
                if !text("text").is_empty() { self.says(there, &k.id, Say { words: text("text"), by_hand: true, ..Say::default() }).await?; }
                json!({ "ok": true, "chat": k.id, "name": k.name, "username": k.username })
            }
            "friends" => json!({ "ok": true, "requests": [] }),
            "guilds" => {
                let waiting: HashSet<String> = self.aside(|b| b.read("incoming").as_array().into_iter().flatten().map(|e| py::text_or_empty(&e["channel_id"])).collect()).await;
                let rows: Vec<Value> = tg.chats(most(100), true).await?.into_iter().filter(|k| k.group).map(|k| json!({
                    "id": k.id, "name": k.name, "category": if k.channel { "Channels" } else { "Groups" }, "category_at": k.channel as u8, "at": 0, "topic": "", "nsfw": false, "voice": false, "can_send": !k.channel, "waiting": waiting.contains(&k.id),
                })).collect();
                let name = if tg.me.name.is_empty() { "Telegram" } else { &tg.me.name };
                if rows.is_empty() { json!({ "ok": true, "guilds": [] }) } else { json!({ "ok": true, "guilds": [{ "id": "telegram", "name": name, "icon": "", "members": 0, "channels": rows }] }) }
            }
            "state" => { let mut out = tg.who(); out["ok"] = true.into(); out["state"] = lock(&self.line).state.clone().into(); out }
            _ => json!({ "ok": false, "unsupported": true, "reason": format!("Not something Telegram has ({op}).") }),
        })
    }
}

/// Two messages answered as one: what both say, and the rest as the later one has it.
fn together(old: Value, new: Value) -> Value {
    let (Value::Object(mut one), Value::Object(new)) = (old, new) else { return Value::Null };
    let words = [&one["content"], &new["content"]].map(py::text_or_empty).join("\n");
    one.extend(new);
    one.insert("content".into(), words.into());
    one.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_in_a_row_are_one() {
        assert_eq!(together(json!({ "id": "a", "content": "hey", "image_url": "file:///x", "ts": 1.0 }), json!({ "id": "b", "content": "you there?", "ts": 2.0 })),
            json!({ "id": "b", "content": "hey\nyou there?", "image_url": "file:///x", "ts": 2.0 }));
        assert_eq!(lines("a\n\n b \n  \nc").collect::<Vec<_>>(), ["a", " b ", "c"]);
    }
}
