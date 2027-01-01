//! WhatsApp's side of the bridge (app/platforms/snapchat/whatsapp_runner.js). The account is a device linked to a phone, and its line to
//! WhatsApp is held in here (src/whatsapp/), so there is no runner: what comes in goes into the file a runner would write, and what
//! goes out is taken from the ones it would read. WhatsApp says what happens the moment it does; nothing is asked for in between.
use super::{Bridge, SIGN_IN};
use crate::{accounts::real, address, careful::Careful, clock, gallery::lock, http::Way, pace::Pace, paths::write_whole, pictures, py, whatsapp::{self, Over, Pipe, Told, what::{self, Did, Me, Message}}};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use tokio::{sync::{Notify, mpsc}, time::{Instant, sleep_until, timeout}};
use whatsapp_rust::{Client, Jid, SendOptions, SendRequest, download::DownloadLimits, media, types::events::Event, upload::UploadOptions, wacore::{download::MediaType, proto_helpers::build_quote_context, types::call::CallAction}, waproto::{protobuf::MessageField, whatsapp as wa}};

/// Its settings: whatsapp:, and what .env says over them.
struct Set {
    dry: bool, strangers: bool, online: bool, types: bool, reads: bool, groups: bool, named: bool, leaves: bool, statuses: bool, posts: bool, declines: bool, says_why: bool, voice: bool, pictures: bool, watches: bool,
    /// What it says after a call it couldn't take. Empty: in its own words.
    call: String,
    /// Several messages in a row are answered once: how long after the last. How many groups are looked up at once, and how many statuses go up in a day.
    burst: Duration, looks_up: usize, per_day: i64,
    /// What it answers to in a group.
    names: Vec<String>, about: String,
}

/// Something that was said, for the page to answer it or react to it.
struct Row { id: String, mine: bool, group: bool, name: String, by: String, text: String, kind: &'static str, at: f64, quote: String, key: wa::MessageKey, taps: IndexMap<String, String> }

#[derive(Default)]
struct Kept {
    /// Who it knows (cache/whatsapp_people), and whether that changed since it was written down.
    chats: Map<String, Value>, new: bool,
    /// The newest 60 messages in each of the newest 100 chats, and the newest files.
    said: IndexMap<String, Vec<Row>>, files: IndexMap<String, Arc<wa::Message>>,
    /// What was dealt with, for one that comes twice.
    seen: IndexSet<String>,
    /// How long messages last in a chat where they disappear.
    fade: HashMap<String, u32>,
    called: Option<Instant>, looked: Option<Instant>,
}

pub(super) struct There { set: Set, number: String, me: Mutex<Me>, live: AtomicBool, since: Mutex<f64>, client: Mutex<Option<Arc<Client>>>, kept: Mutex<Kept>, pace: Mutex<Pace>, back: Notify }

/// Several messages in a row.
struct Burst { chat: String, until: Instant, latest: Instant, all: Vec<Message> }

/// The account and its line. On a type of its own, so that what it does can be called what it is.
#[derive(Clone)]
struct Line { b: Arc<Bridge>, t: Arc<There> }

/// Longer ago than this it isn't answered any more: what waited at WhatsApp while the account was away.
const OLD: f64 = 86_400_000.0;
fn no(why: impl ToString) -> Value { json!({ "ok": false, "reason": why.to_string() }) }

/// Why something didn't go. `never`: it wouldn't the next time either.
struct No { why: String, never: bool }
impl From<whatsapp_rust::SendError> for No {
    fn from(e: whatsapp_rust::SendError) -> Self {
        use whatsapp_rust::SendError::*;
        No { never: matches!(e, NoRecipientDevice(_) | InvalidRequest(_) | PrimaryDeviceRejected(_) | StatusRecipients(_)), why: match &e { NoRecipientDevice(_) => "they are not on WhatsApp".into(), e => e.to_string() } }
    }
}
fn never(why: impl ToString) -> No { No { why: why.to_string(), never: true } }

impl Kept {
    fn of(&self, chat: &str, what: &str) -> String { self.chats.get(chat).map(|c| py::text_or_empty(&c[what])).unwrap_or_default() }
    fn name(&self, chat: &str) -> String { Some(self.of(chat, "name")).filter(|n| !n.is_empty()).unwrap_or(chat.into()) }
    fn remember(&mut self, chat: &str, name: &str, more: Value) {
        let mut one = self.chats.get(chat).and_then(Value::as_object).cloned().unwrap_or_default();
        if !name.is_empty() && name != chat { one.insert("name".into(), what::name(name).into()); }
        if let Value::Object(more) = more { one.extend(more) }
        self.chats.insert(chat.into(), one.into());
        self.new = true;
    }
    fn keep(&mut self, chat: &str, row: Row) {
        let mut all = self.said.shift_remove(chat).unwrap_or_default();
        if !row.id.is_empty() && !all.iter().any(|r| r.id == row.id) { all.push(row) }
        if all.len() > 60 { all.remove(0); }
        self.said.insert(chat.into(), all);
        if self.said.len() > 100 { self.said.shift_remove_index(0); }
    }
    fn find(&mut self, chat: &str, id: &str) -> Option<&mut Row> { self.said.get_mut(chat)?.iter_mut().find(|r| r.id == id) }
    fn by_key(&mut self, chat: &str, key: &str) -> Option<&mut Row> { self.said.get_mut(chat)?.iter_mut().find(|r| what::key(chat, &r.id) == key) }
    /// One from each person on a message; an empty one takes theirs back.
    fn react(&mut self, chat: &str, id: &str, who: &str, emoji: &str) -> Option<Value> {
        let row = self.find(chat, id)?;
        if emoji.is_empty() { row.taps.shift_remove(who); } else { row.taps.insert(who.into(), emoji.into()); }
        Some(row.shown(chat))
    }
    fn all(&self, chat: &str) -> Vec<Value> { self.said.get(chat).into_iter().flatten().map(|r| r.shown(chat)).collect() }
}

impl Row {
    fn of(m: &Message) -> Self {
        let key = key(&m.whole_chat(), &m.id, m.mine, m.group.then(|| m.from.to_non_ad().to_string()));
        Row { id: m.id.clone(), mine: m.mine, group: m.group, name: m.name.clone(), by: m.by.clone(), text: m.text.clone(), kind: m.kind, at: m.at, quote: m.quote.as_ref().map(|q| q.text.clone()).unwrap_or_default(), key, taps: IndexMap::new() }
    }
    fn reactions(&self) -> Value {
        let mut all: IndexMap<&str, (usize, bool)> = IndexMap::new();
        for (who, emoji) in &self.taps { let one = all.entry(emoji).or_default(); *one = (one.0 + 1, one.1 || who == "me") }
        all.into_iter().map(|(name, (count, mine))| json!({ "name": name, "count": count, "mine": mine })).collect()
    }
    /// As the chat log takes it.
    fn shown(&self, chat: &str) -> Value {
        let mut out = json!({ "key": what::key(chat, &self.id), "mine": self.mine, "text": what::described(&self.text, self.kind), "kind": self.kind, "at": self.at, "links": [], "reactions": self.reactions() });
        if self.group && !self.mine { out["author"] = json!({ "name": if self.name.is_empty() { &self.by } else { &self.name } }) }
        if !self.quote.is_empty() { out["quote"] = self.quote.clone().into() }
        out
    }
}

fn key(chat: &str, id: &str, mine: bool, by: Option<String>) -> wa::MessageKey {
    let mut k = wa::MessageKey::default();
    (k.remote_jid, k.id, k.from_me, k.participant) = (Some(chat.into()), Some(id.into()), Some(mine), by);
    k
}
fn words(text: &str) -> wa::Message { let mut m = wa::Message::default(); m.conversation = Some(text.into()); m }

impl Bridge {
    /// Whether WhatsApp's line is held in here. With WHATSAPP_SPAWN_NODE=false somebody runs a runner of their own.
    pub(super) fn by_itself(&self) -> bool { self.on.id == "whatsapp" && !self.var("WHATSAPP_SPAWN_NODE").is_some_and(|v| v.eq_ignore_ascii_case("false")) }

    fn whatsapp_set(&self, cfg: &Value) -> Result<(There, Way), (&'static str, String)> {
        let careful = Careful::of(cfg);
        let all = self.environment(cfg, &careful);
        if let Some(how) = careful.told() { self.say(&format!("[WhatsApp] {how}")) }
        let said = |k: &str| all.get(&format!("WHATSAPP_{k}")).cloned().or_else(|| std::env::var(format!("WHATSAPP_{k}")).ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let on = |k: &str, or| said(k).map_or(or, |v| matches!(&*v.to_lowercase(), "1" | "true" | "yes" | "on"));
        let n = |k: &str, or: f64| said(k).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite()).unwrap_or(or);
        let (least, most, hourly, quiet) = (n("MIN_SEND_GAP_MS", 4000.0) / 1000.0, n("MAX_SEND_GAP_MS", 20000.0) / 1000.0, n("MAX_SENDS_PER_HOUR", 60.0).max(1.0), said("QUIET_HOURS").unwrap_or_default());
        let most = most.max(least);
        let set = Set {
            dry: on("DRY_RUN", false), strangers: on("ACCEPT_UNKNOWN", false), online: on("ONLINE", false), types: on("TYPING", true), reads: on("READ_RECEIPTS", false), groups: on("GROUPS", true), named: on("ONLY_WHEN_NAMED", true), leaves: on("LEAVE_ON_REQUEST", false),
            statuses: on("STATUS_WATCH", true) && on("WATCH", true) && on("THEIR_STATUS", true), posts: on("STATUS_POST", false), declines: on("DECLINE_CALLS", true), says_why: on("CALL_SAY_WHY", true), voice: on("VOICE_NOTES", true), pictures: on("PICTURES", true), watches: on("WATCH", true),
            call: said("CALL_TEXT").unwrap_or_default(), burst: Duration::from_millis(n("BURST_MS", 4000.0).clamp(0.0, 60000.0) as u64), looks_up: n("GROUPS_PER_PASS", 4.0).clamp(1.0, 50.0) as usize, per_day: n("STATUS_PER_DAY", 1.0) as i64,
            names: said("TRIGGER").unwrap_or_default().split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect(),
            about: format!("{least}-{most}s between sends, at most {hourly} an hour{}", if quiet.is_empty() { String::new() } else { format!(", quiet {quiet}") }),
        };
        let env = crate::env::read(&self.paths);
        let own = |k: &str| real(&env, &format!("WHATSAPP_{k}_{}", self.n)).or_else(|| (self.n == 1).then(|| real(&env, &format!("WHATSAPP_{k}"))).flatten());
        let number: String = own("NUMBER").unwrap_or_default().chars().filter(char::is_ascii_digit).collect();
        if number.is_empty() { return Err(("No number is saved for it. Link it on the Accounts page.", format!("No WhatsApp account {}: add one on the Accounts page.", self.n))) }
        if !whatsapp::is_linked(&self.paths, &number) { return Err(("It has not been linked to a phone yet. Link it on the Accounts page.", format!("Account {} (+{number}) has not been linked. Link it on the Accounts page.", self.n))) }
        // Never without its proxy: then WhatsApp would see where it is.
        let by = match own("PROXY") { None => None, Some(p) => Some(address::proxy(&p).ok_or(("The proxy of this account can't be read. Correct it on the Accounts page.", "Its proxy can't be read, so it doesn't connect.".to_string()))?) };
        let way = Way::out(by.as_ref()).map_err(|e| ("The proxy of this account doesn't work. Correct it on the Accounts page.", e.why()))?;
        let chats = match fs::read(self.known_in("contacts")).ok().and_then(|b| serde_json::from_slice(&b).ok()) { Some(Value::Object(all)) => all, _ => Map::new() };
        let pace = Pace::new(least, most, hourly as usize, quiet);
        Ok((There { set, me: Mutex::new(Me { number: number.clone(), ..Me::default() }), number, live: false.into(), since: Mutex::default(), client: Mutex::default(), kept: Mutex::new(Kept { chats, ..Kept::default() }), pace: pace.into(), back: Notify::new() }, way))
    }

    pub(super) async fn whatsapp(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (t, way) = match self.aside(move |b| b.whatsapp_set(&cfg)).await {
            Ok(got) => got,
            // Started again it would only find the same.
            Err((card, log)) => { self.at("needs-you", card).await; self.wrong(self.on.name, &log); let _ = self.leave.send(SIGN_IN); return }
        };
        let t = Arc::new(t);
        let _ = self.wa.set(t.clone());
        self.at("starting", "connecting to WhatsApp").await;
        self.say(&format!("[WhatsApp] Starting +{} (account #{}){}.", t.number, self.n, if t.set.dry { ", DRY RUN: nothing is sent" } else { "" }));
        let l = Line { b: self, t };
        let (to, from) = mpsc::unbounded_channel();
        tokio::join!(l.stays(way, to), l.hears(from), l.writes());
    }

    /// What the page asks of it.
    pub(super) async fn on_whatsapp(self: &Arc<Self>, op: &str, with: Value) -> Value {
        let Some(t) = self.wa.get().filter(|t| t.live() || op == "state") else { return no("WhatsApp is not ready yet; try again in a moment") };
        let l = Line { b: self.clone(), t: t.clone() };
        let got = l.asked_for(op, &with).await.unwrap_or_else(|e| no(e.why));
        l.saves().await;
        got
    }
}

impl There {
    pub(super) fn live(&self) -> bool { self.live.load(Relaxed) }
    fn client(&self) -> Result<Arc<Client>, No> { lock(&self.client).clone().filter(|_| self.live()).ok_or(No { why: "WhatsApp is not connected right now".into(), never: false }) }
    fn knows(&self, chat: &str) -> bool { lock(&self.kept).chats.contains_key(chat) }
    /// The line is closed as a device closes it, not cut.
    pub(super) async fn ends(&self) {
        let client = lock(&self.client).take();
        if let Some(c) = client { let _ = timeout(Duration::from_secs(3), c.shutdown()).await; }
    }
}

impl Line {
    fn say(&self, what: &str) { self.b.say(&format!("[WhatsApp] {what}")) }
    fn warn(&self, what: &str) { self.b.logs.add(&self.b.id, &format!("⚠ [WhatsApp] {what}"), None) }

    // ── The line ───────────────────────────────────────────────────────────────────────────────────────────────

    /// Open for as long as the phone keeps it linked. It comes back by itself when it drops; what ends it for good is said on its card.
    async fn stays(&self, way: Way, to: mpsc::UnboundedSender<Told>) {
        let pipe = Pipe(way);
        loop {
            let (number, by) = (self.t.number.clone(), pipe.clone());
            let store = self.b.aside(move |b| whatsapp::keys(&b.paths, &number)).await;
            let opened = match store { Ok(s) => whatsapp::line(s, by, None).await, Err(e) => Err(format!("its keys can't be read ({e})")) };
            let over = match opened {
                Ok((bot, told)) => {
                    *lock(&self.t.client) = Some(bot.client());
                    let _ = to.send(told);
                    whatsapp::over(&bot.run().await)
                }
                Err(why) => { self.b.wrong("WhatsApp", &why); Over::Later("It could not be started; see the log.", 60.0) }
            };
            self.t.live.store(false, Relaxed);
            lock(&self.t.client).take();
            match over {
                Over::Unlinked(why) => { self.b.at("needs-you", why).await; self.b.wrong("WhatsApp", why); let _ = self.b.leave.send(SIGN_IN); return }
                Over::Later(why, wait) => { self.b.at("logged-out", why).await; self.warn(why); self.b.rest(wait).await }
            }
        }
    }

    async fn is_there(&self) {
        let Ok(client) = self.t.client().or_else(|_| lock(&self.t.client).clone().ok_or(())) else { return };
        let me = Me { number: client.pn().map_or(self.t.number.clone(), |j| j.user.to_string()), hidden: client.lid().map(|j| j.user.to_string()).unwrap_or_default(), name: client.push_name().to_string() };
        *lock(&self.t.me) = me.clone();
        let first = { let mut s = lock(&self.t.since); std::mem::replace(&mut *s, clock::now()) == 0.0 };
        self.t.live.store(true, Relaxed);
        self.b.at("ready", "").await;
        self.say(&if first { format!("Ready as +{}. {}.", me.number, self.t.set.about) } else { "Connected again.".into() });
        let known = json!({ "username": me.number, "name": if me.name.is_empty() { format!("+{}", me.number) } else { me.name }, "at": clock::secs() });
        self.b.aside(move |b| { let _ = write_whole(&b.paths.config(&format!("identity_whatsapp_{}.json", b.n)), known.to_string()); }).await;
        let _ = if self.t.set.online { client.presence().set_available().await } else { client.presence().set_unavailable().await };
        self.t.back.notify_one();
        // The groups it is in, now and then: so that one has a name before somebody in it says something.
        let due = { let mut k = lock(&self.t.kept); let due = self.t.set.groups && k.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(900)); if due { k.looked = Some(Instant::now()) } due };
        if due { let l = self.clone(); self.b.meanwhile(async move { l.looks_at_groups().await }) }
    }

    // ── What comes in ──────────────────────────────────────────────────────────────────────────────────────────

    async fn hears(&self, mut lines: mpsc::UnboundedReceiver<Told>) {
        let Some(mut told) = lines.recv().await else { return };
        let mut rows: Vec<Burst> = Vec::new();
        let mut next = Instant::now() + Duration::from_secs(900);
        loop {
            let due = rows.iter().map(|r| r.until).min();
            tokio::select! {
                e = told.recv() => match e {
                    Some(e) => self.happened(&e, &mut rows).await,
                    // The line it was on is gone: the next one.
                    None => match lines.recv().await { Some(t) => told = t, None => return },
                },
                _ = sleep_until(due.unwrap_or(next)), if due.is_some() => {}
                _ = sleep_until(next) => {
                    next = Instant::now() + Duration::from_secs(900);
                    if self.t.set.groups && self.t.live() { let l = self.clone(); self.b.meanwhile(async move { l.looks_at_groups().await }) }
                }
            }
            let now = Instant::now();
            while let Some(i) = rows.iter().position(|r| r.until <= now) { let row = rows.remove(i); self.hands_over(row).await }
            self.saves().await;
        }
    }

    async fn happened(&self, e: &Event, rows: &mut Vec<Burst>) {
        match e {
            Event::Connected(_) => self.is_there().await,
            Event::Disconnected(_) if self.t.live.swap(false, Relaxed) => self.b.at("logged-out", "The connection dropped; it comes back by itself.").await,
            Event::TemporaryBan(b) => self.warn(&format!("WhatsApp has locked this account for {} minutes.", b.expire.as_secs() / 60)),
            Event::Messages(all) => for m in all.iter() {
                let (with, from) = self.people(&m.info.source).await;
                let one = Message::read(&m.message, &m.info, with, from, &lock(&self.t.me));
                if !one.chat.is_empty() { let mut k = lock(&self.t.kept); match m.ephemeral_expiration { Some(n) if n > 0 => { k.fade.insert(one.chat.clone(), n); } _ => { k.fade.remove(&one.chat); } } }
                self.comes(one, rows).await;
            },
            Event::ChatPresence(p) if !p.source.is_group && format!("{:?}", p.state).contains("Composing") => { let chat = what::chat(&self.known_as(&p.source.chat, p.source.sender_alt.as_ref()).await); if !chat.is_empty() { self.b.tell(json!({ "t": "typing", "uid": chat })) } }
            // Somebody in the phone's address book: a person it knows.
            Event::ContactUpdate(c) => {
                let named = c.action.full_name.as_deref().or(c.action.first_name.as_deref()).unwrap_or("").trim();
                let chat = what::chat(&self.known_as(&c.jid, c.action.pn_jid.as_ref().and_then(|j| j.parse().ok()).as_ref()).await);
                if !named.is_empty() && chat.starts_with("wa_") { lock(&self.t.kept).remember(&chat, named, json!({ "saved": true })) }
            }
            Event::IncomingCall(c) => if let CallAction::Offer { caller_pn, group_jid: None, .. } = &c.action && !c.offline && !c.call_ended {
                let who = self.known_as(&c.from, caller_pn.as_ref()).await;
                self.rings(c, &what::chat(&who)).await;
            },
            _ => {}
        }
    }

    /// Whom a message is with, and who wrote it: by their number, when WhatsApp says it with the message or said it before.
    async fn people(&self, s: &whatsapp_rust::types::message::MessageSource) -> (Jid, Jid) {
        let me = lock(&self.t.me).number.clone();
        let from = if s.is_from_me { Jid::pn(&*me) } else { self.known_as(&s.sender, s.sender_alt.as_ref()).await };
        // On one of its own, written on the phone, the number beside it can be its own and not the other person's.
        let theirs = if s.is_from_me { s.recipient_alt.as_ref().filter(|j| *j.user != *me) } else { s.sender_alt.as_ref() };
        let with = if s.chat.is_pn() || s.chat.is_lid() { self.known_as(&s.chat, theirs).await } else { s.chat.clone() };
        (with, from)
    }
    async fn known_as(&self, j: &Jid, beside: Option<&Jid>) -> Jid {
        if !j.is_lid() { return j.to_non_ad() }
        if let Some(n) = beside.filter(|n| n.is_pn()) { return n.to_non_ad() }
        let client = lock(&self.t.client).clone();
        match client { Some(c) => match c.get_lid_pn_entry(&j.to_non_ad()).await { Ok(Some(e)) => Jid::pn(&*e.phone_number), _ => j.to_non_ad() }, None => j.to_non_ad() }
    }

    /// Kept in the chat log, and told to the page.
    async fn shares(&self, chat: &str, name: &str, rows: Vec<Value>) {
        if rows.is_empty() { return }
        let (chat, name) = (chat.to_string(), if name.is_empty() { lock(&self.t.kept).of(chat, "name") } else { name.to_string() });
        self.b.aside(move |b| for m in &rows { b.live(&chat, &name, m, true) }).await;
    }
    /// Who reacted to one that is there already.
    async fn taps(&self, chat: &str, row: Option<Value>) {
        let Some(row) = row else { return };
        let chat = chat.to_string();
        self.b.aside(move |b| drop(b.store(&chat, "", &json!([row])))).await;
    }

    /// Something was written, by whoever it was. Nothing is answered here: it is once they have stopped for a moment.
    async fn comes(&self, m: Message, rows: &mut Vec<Burst>) {
        let set = &self.t.set;
        if matches!(m.did, Did::Nothing) || m.id.is_empty() || !lock(&self.t.kept).seen.insert(format!("{}|{}", m.chat, m.id)) { return }
        { let mut k = lock(&self.t.kept); if k.seen.len() > 3000 { k.seen.drain(..300); } }
        if m.status {
            if set.statuses && !m.mine && matches!(m.did, Did::Said) { self.b.has_posted(&json!({ "chat": format!("wa_{}", m.by), "newest": m.id, "fresh": true })).await }
            return
        }
        if m.chat.is_empty() || m.by == "0" || m.name.eq_ignore_ascii_case("whatsapp") && !m.group { return }
        match &m.did {
            Did::Reacted { to, emoji } => {
                let row = lock(&self.t.kept).react(&m.chat, to, if m.mine { "me" } else { &m.by }, emoji);
                return self.taps(&m.chat, row).await
            }
            Did::TookBack(id) => {
                rows.iter_mut().for_each(|r| if r.chat == m.chat { r.all.retain(|x| x.id != *id) });
                let key = what::key(&m.chat, id);
                return self.b.aside(move |b| b.deleted(&key)).await
            }
            Did::Changed { id, text } => {
                rows.iter_mut().filter(|r| r.chat == m.chat).flat_map(|r| &mut r.all).filter(|x| x.id == *id).for_each(|x| x.text = text.clone());
                if let Some(r) = lock(&self.t.kept).find(&m.chat, id) { r.text = text.clone() }
                let (key, new) = (what::key(&m.chat, id), text.clone());
                return self.b.aside(move |b| b.edited(&key, &new)).await
            }
            _ => {}
        }
        let row = Row::of(&m);
        let shown = row.shown(&m.chat);
        if m.mine {
            // Written on the phone itself. Whom its person writes to, it knows.
            { let mut k = lock(&self.t.kept); if !k.chats.contains_key(&m.chat) { k.remember(&m.chat, "", json!({ "seen": clock::secs() })) } k.keep(&m.chat, row); }
            return self.shares(&m.chat, "", vec![shown]).await
        }
        if m.group && !set.groups { return }
        if !m.group && !set.strangers && !self.t.knows(&m.chat) { return self.say(&format!("Not answering {}: not a number it knows.", m.by)) }
        if m.group && set.named && !m.for_it(&set.names) { return }
        if m.group && set.leaves && what::sent_away(&m.text) && m.for_it(&set.names) {
            self.say(&format!("Asked to leave {}, so leaving.", lock(&self.t.kept).name(&m.chat)));
            if let (Ok(c), Some(j)) = (self.t.client(), what::jid(&m.chat)) { let _ = c.groups().leave(j).await; }
            return
        }
        {
            let mut k = lock(&self.t.kept);
            let mut more = json!({ "seen": clock::secs() });
            if m.group { more["group"] = true.into() }
            // One the phone has a name for keeps that.
            let named = m.group || k.chats.get(&m.chat).is_some_and(|c| c["saved"] == true);
            k.remember(&m.chat, if named { "" } else { &m.name }, more);
            k.keep(&m.chat, row);
            if what::file(&m.whole).is_some() { k.files.insert(what::key(&m.chat, &m.id), m.whole.clone()); if k.files.len() > 300 { k.files.drain(..30); } }
        }
        // It waited at WhatsApp while the account was away, too long to come back to it now.
        if m.late && clock::now() * 1000.0 - m.at > OLD { return self.shares(&m.chat, if m.group { "" } else { &m.name }, vec![shown]).await }
        let now = Instant::now();
        let i = rows.iter().position(|r| r.chat == m.chat).unwrap_or_else(|| { rows.push(Burst { chat: m.chat.clone(), until: now, latest: now + Duration::from_secs(20).max(set.burst), all: Vec::new() }); rows.len() - 1 });
        rows[i].until = (now + set.burst).min(rows[i].latest);
        rows[i].all.push(m);
    }

    /// What somebody wrote in a row, to be answered: one thought, once.
    async fn hands_over(&self, r: Burst) {
        let Some(last) = r.all.last() else { return };
        let several = last.group && r.all.iter().any(|m| m.by != last.by);
        let said = r.all.iter().map(|m| if several { format!("{}: {}", if m.name.is_empty() { &m.by } else { &m.name }, m.words()) } else { m.words() }).collect::<Vec<_>>().join("\n");
        let said = py::cut(&said, 4000).to_string();
        let (of_chat, shown) = { let k = lock(&self.t.kept); (k.of(&r.chat, "name"), r.all.iter().filter_map(|m| Some(k.said.get(&r.chat)?.iter().find(|x| x.id == m.id)?.shown(&r.chat))).collect()) };
        let name = [&last.name, &of_chat, &r.chat].into_iter().find(|n| !n.is_empty()).cloned().unwrap_or_default();
        let mut one = json!({ "id": format!("{}:{}", r.chat, last.id), "user_id": r.chat, "user_name": name, "channel_id": r.chat, "ts": clock::now(), "content": said, "photo": self.t.set.pictures });
        if last.group { one["group"] = true.into() }
        if self.t.set.voice { one["voice"] = true.into() }
        // Only the last picture, voice message and video of them.
        if self.t.set.watches {
            for (what, all, end) in [("image", &["photo", "sticker"][..], "jpg"), ("audio", &["voice"], "ogg"), ("video", &["video", "gif"], "mp4")] {
                let Some(m) = r.all.iter().rev().find(|m| all.contains(&m.kind)) else { continue };
                match self.fetches(&m.whole, if m.kind == "sticker" { "webp" } else { end }).await {
                    Ok(f) => one[format!("{what}_url")] = format!("file://{}", f.display()).into(),
                    Err(e) => self.warn(&format!("Could not fetch a {}: {}", m.kind, e.why)),
                }
            }
        }
        self.b.takes(one).await;
        self.shares(&r.chat, if last.group { &of_chat } else { &name }, shown).await;
        self.b.logs.add(&self.b.id, &format!("  {name}: {}", py::cut(&said, 80).replace('\n', " ")), None);
        if self.t.set.reads && let (Ok(c), Some(to)) = (self.t.client(), what::jid(&r.chat)) {
            let ids: Vec<&str> = r.all.iter().filter(|m| m.by == last.by).map(|m| &*m.id).collect();
            let _ = c.mark_as_read(&to, last.group.then_some(&last.from), &ids).await;
        }
    }

    /// A file of theirs, to look at or listen to.
    async fn fetches(&self, m: &wa::Message, end: &str) -> Result<PathBuf, No> {
        const MOST: u64 = 40 << 20;
        let file = what::file(m).ok_or_else(|| never("there is no file on it"))?;
        let data = self.t.client()?.download(file, DownloadLimits::new(MOST, MOST)).await.map_err(|e| never(e.to_string()))?;
        if data.is_empty() { return Err(never("nothing came back")) }
        let to = self.b.paths.config("temp").join(format!("wa_{}_{:010x}.{end}", self.b.n, getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
        let at = to.clone();
        self.b.aside(move |_| write_whole(&at, data)).await.map_err(|e| never(py::os_error(&e)))?;
        Ok(to)
    }

    /// A call it can't take. It is declined: a phone that rings out is what a dead account looks like.
    async fn rings(&self, c: &whatsapp_rust::types::call::IncomingCall, chat: &str) {
        if !self.t.set.declines { return }
        // WhatsApp offers the same call again and again.
        if lock(&self.t.kept).called.replace(Instant::now()).is_some_and(|t| t.elapsed() < Duration::from_secs(20)) { return }
        if let Ok(client) = self.t.client() { let _ = client.voip().reject(c).await; }
        if chat.is_empty() { return }
        let of = chat.to_string();
        self.b.aside(move |b| b.call(&of, "declined")).await;
        // Nothing is written to a stranger who rings.
        if !self.t.set.says_why || !self.t.set.strangers && !self.t.knows(chat) { return }
        let name = lock(&self.t.kept).name(chat);
        if self.t.set.call.is_empty() {
            let one = json!({ "id": format!("call:{}", c.action.call_id()), "user_id": chat, "user_name": name, "channel_id": chat, "ts": clock::now(), "content": "[they tried to call, and you could not pick up]" });
            return self.b.takes(one).await
        }
        self.leaves_words(chat, &self.t.set.call).await
    }
    /// To go out in its turn, as what the page sends does.
    async fn leaves_words(&self, chat: &str, words: &str) {
        let one = json!({ "chat": chat, "message": words });
        self.b.aside(move |b| b.change("outgoing", json!([]), |all| { all.as_array_mut()?.push(one); Some(()) })).await;
        self.b.go.notify_one();
    }

    /// The groups it is in, and of the ones it knows least about: who is in them.
    async fn looks_at_groups(&self) {
        let Ok(c) = self.t.client() else { return };
        let Ok(all) = c.groups().list_participating().await else { return };
        if all.is_empty() { return }
        let mut some: Vec<(f64, Jid)> = {
            let mut k = lock(&self.t.kept);
            let here: Vec<String> = all.iter().map(|g| what::chat(&g.id)).collect();
            let gone = k.chats.keys().filter(|c| what::is_group(c) && !here.contains(c)).count();
            if gone > 0 { self.say(&format!("No longer in {gone} group(s).")) }
            for (g, chat) in all.iter().zip(&here) { k.remember(chat, g.subject.as_deref().unwrap_or(""), json!({ "group": true, "people": g.participant_count.unwrap_or(0) })) }
            all.iter().zip(&here).map(|(g, chat)| (k.chats.get(chat).and_then(|c| py::float(&c["read"])).unwrap_or(0.0), g.id.clone())).collect()
        };
        some.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, j) in some.into_iter().take(self.t.set.looks_up) {
            let Ok(g) = c.groups().fetch_metadata(&j).await else { continue };
            let (people, admin) = self.in_group(&g);
            lock(&self.t.kept).remember(&what::chat(&j), g.subject.as_deref().unwrap_or(""), json!({ "people": people, "admin": admin, "read": clock::secs() }));
        }
        self.saves().await;
    }
    fn in_group(&self, g: &whatsapp_rust::features::GroupMetadata) -> (usize, bool) {
        let me = lock(&self.t.me);
        (g.participants.len(), g.participants.iter().any(|p| p.is_admin() && [Some(&p.jid), p.phone_number.as_ref(), p.lid.as_ref()].into_iter().flatten().any(|j| me.is(j))))
    }

    async fn saves(&self) {
        let all = { let mut k = lock(&self.t.kept); std::mem::take(&mut k.new).then(|| Value::from(k.chats.clone())) };
        if let Some(all) = all { self.b.aside(move |b| { let _ = write_whole(&b.known_in("contacts"), all.to_string()); }).await }
    }

    // ── What goes out ──────────────────────────────────────────────────────────────────────────────────────────

    async fn writes(&self) {
        loop {
            // Kept until the line is back, rather than tried and given up on.
            if !self.t.live() { self.t.back.notified().await; continue }
            let some = self.b.aside(|b| ["responses", "outgoing"].iter().any(|f| py::truthy(&b.read(f)))).await;
            if !some { let _ = timeout(Duration::from_secs(10), self.b.go.notified()).await; continue }
            // It is only taken once it may go, so that it can still be stopped until then.
            let wait = lock(&self.t.pace).wait(clock::now());
            if wait > 0.0 { tokio::time::sleep(Duration::from_secs_f64(wait.min(60.0))).await; continue }
            let next = self.b.aside(|b| {
                b.change("responses", json!({}), |all| { let all = all.as_object_mut()?; let id = all.keys().next()?.clone(); all.shift_remove(&id).map(|one| (id, one)) })
                    .or_else(|| b.change("outgoing", json!([]), |all| { let all = all.as_array_mut()?; (!all.is_empty()).then(|| (String::new(), all.remove(0))) }))
            }).await;
            match next { Some((id, one)) if id.is_empty() => self.writes_first(&one).await, Some((id, one)) => self.answers(id, one).await, None => {} }
        }
    }
    fn went(&self) { lock(&self.t.pace).sent(clock::now(), &mut lock(&self.b.dice)) }

    /// An answer to somebody.
    async fn answers(&self, id: String, mut one: Value) {
        let text = |k: &str| py::text_or_empty(if one.is_object() { &one[k] } else if k == "text" { &one } else { &Value::Null });
        // The chat is in its id too: wa_33612345678:3EB0…
        let (chat, words) = (Some(text("chat")).filter(|c| !c.is_empty()).unwrap_or_else(|| id.split(':').next().unwrap_or("").into()), text("text"));
        if what::jid(&chat).is_none() || words.trim().is_empty() { return }
        let name = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| lock(&self.t.kept).name(&chat));
        if self.t.set.dry { self.b.no_state(&chat); return self.say(&format!("DRY RUN, not sent to {name}: {}", py::cut(&words, 80))) }
        match self.types_and_sends(&chat, &words, 1.0).await {
            Ok(()) => { self.went(); self.b.say(&format!("sent to {name}")) }
            Err(e) => {
                let tries = py::int(&one["_attempts"]).unwrap_or(0) + 1;
                if e.never || tries >= 5 { self.warn(&format!("Not sent to {name}: {}", e.why)); return self.b.state(&chat, "failed", None, &e.why) }
                if !one.is_object() { one = json!({ "text": words }) }
                for (k, v) in [("chat", chat.into()), ("name", name.into())] { one[k] = v }
                // One that only had no line to go on wasn't tried.
                if self.t.live() { one["_attempts"] = tries.into() }
                self.b.aside(move |b| b.change("responses", json!({}), |all| { all[id] = one; Some(()) })).await;
                self.b.rest(5.0).await;
            }
        }
    }

    /// Something it sends by itself: what a person wrote on the page, a nudge, a picture, a voice message.
    async fn writes_first(&self, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (chat, words, image, voice) = (text("chat"), text("message"), text("image"), text("voice"));
        if what::jid(&chat).is_none() || [&words, &image, &voice].iter().all(|s| s.is_empty()) { return }
        let name = lock(&self.t.kept).name(&chat);
        if self.t.set.dry { return self.say(&format!("DRY RUN, not sent to {name}: {}", if words.is_empty() { "a file" } else { py::cut(&words, 80) })) }
        let got = async {
            if !image.is_empty() && self.t.set.pictures { self.sends_picture(&chat, Path::new(&image)).await?; }
            if !voice.is_empty() && self.t.set.voice { self.sends_voice(&chat, Path::new(&voice), py::float(&one["seconds"]).unwrap_or(0.0)).await? }
            if !words.is_empty() { self.types_and_sends(&chat, &words, 0.25).await? }
            Ok::<_, No>(())
        }.await;
        match got { Ok(()) => self.went(), Err(e) => { self.warn(&format!("Not sent to {name}: {}", e.why)); self.b.state(&chat, "failed", None, &e.why) } }
    }

    /// As somebody does who types it.
    async fn types_and_sends(&self, chat: &str, text: &str, as_long: f64) -> Result<(), No> {
        let (client, to) = (self.t.client()?, what::jid(chat).ok_or_else(|| never("not a chat id"))?);
        if self.t.set.types { let _ = client.chatstate().send_composing(&to).await; }
        self.b.rest((text.chars().count() as f64 / self.b.between(3.5, 7.0)).max(1.2) * as_long).await;
        let sent = self.sends(chat, words(text), text, "").await;
        if self.t.set.types { let _ = client.chatstate().send_paused(&to).await; }
        sent.map(drop)
    }

    /// What the page knows it by, once it has gone.
    async fn sends(&self, chat: &str, m: wa::Message, text: &str, kind: &'static str) -> Result<String, No> {
        let (client, to) = (self.t.client()?, what::jid(chat).ok_or_else(|| never("not a chat id"))?);
        let fade = lock(&self.t.kept).fade.get(chat).copied();
        let how = fade.map_or_else(SendOptions::default, |n| SendOptions::default().with_ephemeral_expiration(n));
        let got = client.send(SendRequest::new(&to, m).with_options(how)).await?;
        let row = Row { id: got.message_id.to_string(), mine: true, group: what::is_group(chat), name: String::new(), by: String::new(), text: text.into(), kind, at: clock::now() * 1000.0, quote: String::new(), key: got.message_key(), taps: IndexMap::new() };
        let (id, shown) = (what::key(chat, &row.id), row.shown(chat));
        lock(&self.t.kept).keep(chat, row);
        self.shares(chat, "", vec![shown]).await;
        Ok(id)
    }

    /// As a phone sends one: a JPEG, with a small one in the message to see before it is loaded.
    async fn sends_picture(&self, chat: &str, file: &Path) -> Result<String, No> {
        let (data, small, w, h) = self.picture(file).await?;
        let up = self.t.client()?.upload(data, MediaType::Image, UploadOptions::default()).await.map_err(|e| No { why: e.to_string(), never: false })?;
        let mut m = media::image_message(up, media::ImageOptions::default().with_jpeg_thumbnail(small));
        if let Some(i) = m.image_message.as_option_mut() { (i.width, i.height) = (Some(w), Some(h)) }
        self.sends(chat, m, "", "photo").await
    }
    async fn picture(&self, file: &Path) -> Result<(Vec<u8>, Vec<u8>, u32, u32), No> {
        let file = file.to_path_buf();
        self.b.aside(move |_| {
            let data = fs::read(&file).map_err(|e| py::os_error(&e))?;
            let whole = pictures::open(&data, 0)?;
            let small = pictures::quick(&pictures::within(&whole, 100).to_rgb8(), 60)?;
            let (w, h) = (whole.width(), whole.height());
            // One that is a JPEG goes as it is.
            if data.starts_with(b"\xff\xd8") && w.max(h) <= 2560 { return Ok((data, small, w, h)) }
            let fits = pictures::within(&pictures::flat(whole), 2560);
            Ok((pictures::photo(&fits.to_rgb8(), 88, None)?, small, fits.width(), fits.height()))
        }).await.map_err(|e: String| never(e))
    }

    async fn sends_voice(&self, chat: &str, file: &Path, secs: f64) -> Result<(), No> {
        let data = tokio::fs::read(file).await.map_err(|e| never(py::os_error(&e)))?;
        let up = self.t.client()?.upload(data, MediaType::Ptt, UploadOptions::default()).await.map_err(|e| No { why: e.to_string(), never: false })?;
        let mut m = media::audio_message(up, media::AudioOptions::default());
        if let Some(a) = m.audio_message.as_option_mut() { (a.mimetype, a.ptt, a.seconds) = (Some("audio/ogg; codecs=opus".into()), Some(true), (secs > 0.0).then_some(secs.round().max(1.0) as u32)) }
        self.sends(chat, m, "", "voice").await.map(drop)
    }

    // ── What the page asks for ─────────────────────────────────────────────────────────────────────────────────

    async fn asked_for(&self, op: &str, with: &Value) -> Result<Value, No> {
        let (t, set) = (&self.t, &self.t.set);
        let text = |k: &str| py::text_or_empty(&with[k]);
        let chat = text("chat");
        if matches!(op, "history" | "send" | "react") && what::jid(&chat).is_none() { return Err(never("not a chat id")) }
        Ok(match op {
            "state" => { let me = lock(&t.me).clone(); json!({ "ok": true, "linked": true, "number": me.number, "name": me.name, "live": t.live(), "since": (*lock(&t.since) * 1000.0).round() }) }
            // WhatsApp keeps nothing a linked device could ask for: what there is, is what was seen.
            "history" => json!({ "ok": true, "messages": lock(&t.kept).all(&chat) }),
            "send" => {
                if set.dry { return Err(never("it is on a dry run, so nothing is sent")) }
                let (on, mut key) = (text("reply_to"), String::new());
                let quote = lock(&t.kept).by_key(&chat, &on).map(|r| (r.id.clone(), r.key.participant.clone().unwrap_or_default(), r.mine, what::described(&r.text, r.kind)));
                for f in with["images"].as_array().into_iter().flatten().take(4) { key = self.sends_picture(&chat, Path::new(&py::text(f))).await? }
                let new = text("text");
                if !new.is_empty() {
                    let m = match &quote {
                        None => words(&new),
                        Some((id, by, mine, said)) => {
                            let by = if *mine { Jid::pn(&*lock(&t.me).number).to_string() } else if by.is_empty() { what::jid(&chat).map(|j| j.to_string()).unwrap_or_default() } else { by.clone() };
                            let mut m = wa::Message::default();
                            let mut x = wa::message::ExtendedTextMessage::default();
                            (x.text, x.context_info) = (Some(new.clone()), MessageField::some(build_quote_context(id.clone(), by, &words(said))));
                            m.extended_text_message = MessageField::some(x);
                            m
                        }
                    };
                    key = self.sends(&chat, m, &new, "").await?;
                }
                self.went();
                let mut out = json!({ "ok": true, "messages": lock(&t.kept).all(&chat), "sent": key });
                if !on.is_empty() { out["replied"] = quote.is_some().into() }
                out
            }
            "react" => {
                let Some((id, key)) = lock(&t.kept).by_key(&chat, &text("key")).map(|r| (r.id.clone(), r.key.clone())) else { return Err(never("that message is from before it was started, so it can't react to it")) };
                let emoji = if py::truthy(&with["remove"]) { String::new() } else { text("emoji") };
                t.client()?.send_reaction_raw(what::jid(&chat).ok_or_else(|| never("not a chat id"))?, key, &emoji).await?;
                let row = lock(&t.kept).react(&chat, &id, "me", &emoji);
                json!({ "ok": true, "reactions": row.map(|r| r["reactions"].clone()).unwrap_or_default() })
            }
            // Nobody asks to be a friend on WhatsApp.
            "friends" => json!({ "ok": true, "requests": [] }),
            "groups" => json!({ "ok": true, "groups": self.groups().await? }),
            "group" => {
                if !what::is_group(&chat) { return Err(never("not a group")) }
                if !py::truthy(&with["leave"]) { return Ok(json!({ "ok": true, "group": self.groups().await?.into_iter().find(|g| g["chat"] == *chat) })) }
                if !set.leaves { return Err(never("leaving groups is switched off")) }
                t.client()?.groups().leave(what::jid(&chat).ok_or_else(|| never("not a group"))?).await.map_err(|e| never(e.to_string()))?;
                json!({ "ok": true })
            }
            "status" => json!({ "ok": true, "statuses": [] }),
            "post_status" => self.puts_up(&text("text"), &text("picture"), py::truthy(&with["dry_run"])).await?,
            "presence" => { let c = t.client()?; let _ = if py::truthy(&with["online"]) { c.presence().set_available().await } else { c.presence().set_unavailable().await }; json!({ "ok": true }) }
            "fetch" => {
                let Some(m) = lock(&t.kept).files.get(&text("key")).cloned() else { return Err(never("that message is not here any more")) };
                let end = match what::kind(&m) { "photo" => "jpg", "sticker" => "webp", "video" | "gif" => "mp4", "voice" | "audio" => "ogg", _ => "bin" };
                json!({ "ok": true, "file": self.fetches(&m, end).await?.to_string_lossy() })
            }
            "out" => { let used = self.b.aside(|b| b.put_up_today()).await; json!({ "ok": true, "left": { "statuses": (set.per_day - used).max(0) }, "used": { "statuses": used } }) }
            _ => return Err(never(format!("unknown request {op}"))),
        })
    }

    async fn groups(&self) -> Result<Vec<Value>, No> {
        let c = self.t.client()?;
        let all = c.groups().list_participating().await.map_err(|e| never(e.to_string()))?;
        let mut out = Vec::new();
        for g in all {
            let known = lock(&self.t.kept).chats.get(&what::chat(&g.id)).cloned().unwrap_or_default();
            // Who runs it is only asked for a few of them; the others say what was known.
            let (people, admin) = if out.len() < 20 { match c.groups().fetch_metadata(&g.id).await { Ok(m) => self.in_group(&m), Err(_) => (g.participant_count.unwrap_or(0) as usize, py::truthy(&known["admin"])) } } else { (g.participant_count.unwrap_or(0) as usize, py::truthy(&known["admin"])) };
            out.push(json!({ "chat": what::chat(&g.id), "name": g.subject.unwrap_or_default(), "people": people, "admin": admin }));
        }
        Ok(out)
    }

    /// A status, for the people it has talked to: WhatsApp has no "everybody" here. It is locked for the devices of who it is for.
    async fn puts_up(&self, text: &str, picture: &str, dry: bool) -> Result<Value, No> {
        if !self.t.set.posts && !dry { return Err(never("putting up statuses is switched off")) }
        if self.b.aside(|b| b.put_up_today()).await >= self.t.set.per_day { return Err(never("no statuses left today")) }
        if dry || self.t.set.dry { return Ok(json!({ "ok": true, "dry": true })) }
        let to: Vec<Jid> = {
            let k = lock(&self.t.kept);
            let mut all: Vec<(f64, Jid)> = k.chats.iter().filter_map(|(c, v)| { let j = what::jid(c).filter(|j| j.is_pn())?; Some((py::float(&v["seen"]).unwrap_or(0.0), j)) }).collect();
            // The ones it heard from last first: WhatsApp doesn't take any number of them.
            all.sort_by(|a, b| b.0.total_cmp(&a.0));
            all.into_iter().take(200).map(|(_, j)| j).collect()
        };
        if to.is_empty() { return Err(never("nobody to put it up for yet")) }
        let (c, how) = (self.t.client()?, whatsapp_rust::StatusSendOptions::default());
        if picture.is_empty() { c.status().send_text(text, 0xff1e_1e1e, wa::message::extended_text_message::FontType::default(), &to, how).await?; } else {
            let (data, small, ..) = self.picture(Path::new(picture)).await?;
            let up = c.upload(data, MediaType::Image, UploadOptions::default()).await.map_err(|e| never(e.to_string()))?;
            c.status().send_image(up, small, Some(text).filter(|t| !t.is_empty()), &to, how).await?;
        }
        self.b.aside(|b| b.put_one_up()).await;
        Ok(json!({ "ok": true, "to": to.len() }))
    }
}

impl Message {
    /// The chat as WhatsApp calls it.
    fn whole_chat(&self) -> String { what::jid(&self.chat).map(|j| j.to_string()).unwrap_or_default() }
}

impl Bridge {
    /// How many statuses went up today (cache/whatsapp_people/budget_1.json).
    fn put_up_today(&self) -> i64 {
        let b: Value = fs::read(self.known_in("budget")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if b["day"] == today() { py::int(&b["counts"]["statuses"]).unwrap_or(0) } else { 0 }
    }
    fn put_one_up(&self) { let n = self.put_up_today() + 1; let _ = write_whole(&self.known_in("budget"), json!({ "day": today(), "counts": { "statuses": n } }).to_string()); }
}
fn today() -> String { clock::local(clock::secs() as i64).format("%Y-%m-%d").to_string() }
