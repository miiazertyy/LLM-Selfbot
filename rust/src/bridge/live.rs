//! A TikTok account on a LIVE: its own, where it answers whoever watches, in the chat and out loud (the panel's LIVE view and the
//! page for OBS play it), and somebody else's, where it drops in for a while. What it says and how often is up to crate::live.
use super::{Bridge, feeds::some_id};
use crate::{ai::For, clock, config::get, gallery::lock, live::{self, Cohost, Pace}, py};
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Instant};

/// Its own. `count`: which one since the account started.
#[derive(Default)]
pub(super) struct Live { on: bool, count: u64, pace: Pace, names: Vec<String>, last: f64 }

/// Somebody else's: the last lines of the chat, and when it said something there.
#[derive(Default)]
pub(super) struct Visit { on: bool, host: String, name: String, why: String, chat: Vec<Option<String>>, said: Vec<f64>, busy: bool, since: f64, greeted: bool, names: Vec<String> }

/// Who said what in the chat, as the runner has it.
fn line(v: &Value) -> (String, String, String) {
    let text = |k: &str| py::text_or_empty(&v[k]);
    let name = py::cut(text("name").trim(), 40).to_string();
    (text("event"), if name.is_empty() { "someone".into() } else { name }, py::cut(text("text").trim(), 300).into())
}

impl Bridge {
    /// What it is called there, to know when somebody means it.
    fn own_names(&self) -> Vec<String> {
        let me: Value = fs::read(self.paths.config(&format!("identity_{}.json", self.id))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        [self.var(&format!("TIKTOK_USERNAME_{}", self.n)).unwrap_or_default(), py::text_or_empty(&me["username"]), py::text_or_empty(&me["display_name"])].into_iter().filter(|n| !n.is_empty()).collect()
    }

    /// It went on, or it is over.
    pub(super) async fn is_live(self: &Arc<Self>, on: bool) {
        let names = self.aside(|b| b.own_names()).await;
        let began = {
            let mut l = lock(&self.live);
            let new = on && !l.on;
            if new { *l = Live { on, count: l.count + 1, names, last: clock::now(), ..Live::default() } } else { l.on = on }
            new.then_some(l.count)
        };
        self.tell(json!({ "t": "live_state", "live": on }));
        self.say(if on { "The account went LIVE: co-hosting" } else { "The LIVE has ended" });
        if let Some(count) = began { self.meanwhile(self.clone().when_quiet(count)) }
    }

    /// A line of its own when nobody has written for a while, for as long as that LIVE goes on.
    async fn when_quiet(self: Arc<Self>, count: u64) {
        loop {
            self.rest(5.0).await;
            let last = { let l = lock(&self.live); if !l.on || l.count != count { return } l.last };
            let set = live::of(&self.cfg().await.1);
            if set["enabled"] != true || set["fill_silence"] != true || clock::now() - last < set["silence_seconds"].as_f64().unwrap_or(60.0) { continue }
            lock(&self.live).last = clock::now();
            self.answers_live("quiet", "", "", "").await;
        }
    }

    pub(super) fn on_live(self: &Arc<Self>, v: &Value) {
        let ((kind, name, text), handle, me) = (line(v), py::text_or_empty(&v["handle"]), self.clone());
        self.tell(json!({ "t": "live", "event": kind, "name": name, "text": text }));
        if kind == "comment" { lock(&self.live).last = clock::now() }
        self.meanwhile(async move { me.answers_live(&kind, &name, &text, &handle).await });
    }

    async fn answers_live(self: &Arc<Self>, kind: &str, name: &str, text: &str, handle: &str) {
        let (persona, cfg) = self.cfg().await;
        let set = live::of(&cfg);
        if set["enabled"] != true || lock(&self.now).paused { return }
        if lock(&self.live).names.is_empty() { let names = self.aside(|b| b.own_names()).await; lock(&self.live).names = names }
        let who = if kind == "quiet" { String::new() } else { live::viewer(name, handle) };
        {
            let mut l = lock(&self.live);
            if live::passed_over(kind, text, &set, [name, handle], &l.names).is_some() || l.pace.why_not(&set, &who).is_some() { return }
            l.pace.busy = true;
        }
        if let Err(why) = self.says_live(&persona, &cfg, &set, [kind, name, text], &who).await { self.wrong("TikTok LIVE", &why) }
        lock(&self.live).pace.busy = false;
    }

    async fn says_live(self: &Arc<Self>, persona: &str, cfg: &Value, set: &Value, [kind, name, text]: [&str; 3], who: &str) -> Result<(), String> {
        let (on, began) = (Cohost { engine: &self.engine, cfg, dice: &self.dice, account: Some(self.n.into()), by: None }, Instant::now());
        let everyone = live::viewer("everyone", "");
        let line = { let _one = self.slots.acquire().await; on.says(set, [kind, name, text], if who.is_empty() { &everyone } else { who }).await? };
        if line.is_empty() { return Ok(()) }
        // As long as a person takes. The model took some of that already.
        self.rest(set["reply_delay"].as_f64().unwrap_or(0.0) - began.elapsed().as_secs_f64()).await;
        { let mut l = lock(&self.live); l.pace.note(who); l.last = clock::now() }
        let id = some_id();
        if set["chat"] == true { self.leaves_an_answer(id.clone(), json!({ "text": line, "chat": "live", "name": name, "kind": "live" })).await }
        let mut audio = Vec::new();
        if set["voice"] == true {
            let f = For { job: "tts", persona, account: &self.id, chat: "live", hurry: false, first: None, turn: 0 };
            let (all, start) = (on.aloud(&f, &line, live::read_first(kind, name, text, set)).await, format!("{}_{id}", self.n));
            match self.aside(move |b| b.keeps_aloud(&start, all)).await { Ok(names) => audio = names, Err(e) => self.wrong("TikTok LIVE voice", &py::os_error(&e)) }
        }
        self.tell(json!({ "t": "live_say", "id": id, "to": name, "text": line, "audio": audio, "event": kind, "comment": if kind == "comment" { text } else { "" } }));
        self.say(&format!("LIVE: {} ({kind}) -> {line}", if kind == "quiet" { "everyone" } else { name }));
        Ok(())
    }

    /// For the pages to play.
    fn keeps_aloud(&self, start: &str, all: Vec<Vec<u8>>) -> std::io::Result<Vec<String>> {
        let to = self.paths.data.join("cache").join("live_audio");
        fs::create_dir_all(&to)?;
        all.into_iter().enumerate().map(|(i, wav)| { let name = format!("{start}_{i}.wav"); fs::write(to.join(&name), wav).map(|()| name) }).collect()
    }

    /// It dropped in on somebody's LIVE, or left it.
    pub(super) async fn visits(self: &Arc<Self>, v: &Value) {
        let text = |k: &str| py::text_or_empty(&v[k]);
        let (on, host, name) = (py::truthy(&v["on"]), py::cut(&text("host"), 40).to_string(), text("name"));
        let names = if on { self.aside(|b| b.own_names()).await } else { Vec::new() };
        let (name, why) = {
            let mut there = lock(&self.visit);
            if on { *there = Visit { on, name: py::cut(if name.is_empty() { &host } else { &name }, 60).into(), host: host.clone(), why: text("why"), since: clock::now(), names, busy: there.busy, ..Visit::default() } } else { there.on = false }
            (if there.name.is_empty() { host.clone() } else { there.name.clone() }, there.why.clone())
        };
        self.say(&format!("{} @{host}'s LIVE", if on { "Visiting" } else { "Left" }));
        self.tell(json!({ "t": "visit_state", "on": on, "host": host, "name": name, "why": why }));
    }

    /// Something in the chat there, or its own arrival.
    pub(super) async fn on_visit(self: &Arc<Self>, v: &Value) {
        let (kind, name, text) = line(v);
        let host = Some(py::text_or_empty(&v["host"])).filter(|h| !h.is_empty()).unwrap_or_else(|| lock(&self.visit).host.clone());
        let host = py::cut(&host, 40).to_string();
        if kind != "arrive" {
            let mut there = lock(&self.visit);
            there.chat.push((kind == "comment").then(|| format!("{name}: {text}")));
            let old = there.chat.len().saturating_sub(8);
            there.chat.drain(..old);
            self.tell(json!({ "t": "visit", "event": kind, "name": name, "text": text, "host": host }));
        }
        let cfg = self.cfg().await.1;
        let most = get(&cfg, "tiktok.visits.lines_per_5min").map_or(3, |n| py::int(n).unwrap_or(0)).max(0) as usize;
        let paused = lock(&self.now).paused;
        let (kind, chat) = {
            let mut there = lock(&self.visit);
            if paused || !there.on || host != there.host { return }
            let now = clock::now();
            there.said.retain(|t| now - t < 300.0);
            if there.busy || there.said.len() >= most { return }
            let kind = match &*kind {
                "arrive" if !there.greeted => { there.greeted = true; "arrive" }
                "comment" if live::is_named(&text, &there.names) => "named",
                // Now and then, when it hasn't said anything for a while.
                "comment" if now - there.said.last().unwrap_or(&there.since) > 90.0 && self.roll() < 0.07 => "chat",
                _ => return,
            };
            there.busy = true;
            (kind, there.chat.iter().flatten().cloned().collect::<Vec<_>>())
        };
        let me = self.clone();
        self.meanwhile(async move {
            let on = Cohost { engine: &me.engine, cfg: &cfg, dice: &me.dice, account: Some(me.n.into()), by: None };
            let line = { let _one = me.slots.acquire().await; on.says_there(&host, [kind, &name, &text], &chat).await };
            match line {
                Ok(line) if !line.is_empty() => {
                    lock(&me.visit).said.push(clock::now());
                    let id = some_id();
                    me.leaves_an_answer(id.clone(), json!({ "text": line, "chat": "visit", "name": host, "kind": "visit_say", "host": host })).await;
                    me.tell(json!({ "t": "visit_say", "id": id, "to": if kind == "named" { &*name } else { "" }, "text": line, "host": host }));
                    me.say(&format!("In @{host}'s LIVE ({kind}): {line}"));
                }
                Ok(_) => {}
                Err(why) => me.wrong("TikTok LIVE visit", &why),
            }
            lock(&me.visit).busy = false;
        });
    }
}
