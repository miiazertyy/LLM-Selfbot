//! The socket the runner and this talk over: a line of JSON for each thing said. The runner finds its port in a file.
use super::Bridge;
use crate::{chats::keep, clock, gallery::lock, py};
use serde_json::{Map, Value, json};
use std::{fs, sync::Arc, time::Duration};
use tokio::{io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader}, net::{TcpListener, TcpStream}, sync::{mpsc, oneshot}, task::JoinSet, time::timeout};

/// The longest line: a chat's history with all that is in it.
const LINE: u64 = 8 << 20;

impl Bridge {
    pub(super) async fn wake(self: Arc<Self>) {
        let name = self.on.name;
        let server = match TcpListener::bind(("127.0.0.1", 0)).await { Ok(s) => s, Err(e) => return self.say(&format!("{name} wake channel unavailable ({e}); polling only")) };
        let port = server.local_addr().map_or(0, |a| a.port());
        let written = self.aside(move |b| { fs::create_dir_all(b.paths.data.join("ipc"))?; fs::write(b.file("port"), port.to_string()) }).await;
        if let Err(e) = written { return self.say(&format!("Could not publish the wake port ({e}); polling only")) }
        self.say(&format!("{name} wake channel listening on 127.0.0.1:{port}"));
        let (mut open, mut n) = (JoinSet::new(), 0);
        loop {
            while open.try_join_next().is_some() {}
            match server.accept().await {
                Ok((s, _)) => { n += 1; open.spawn(self.clone().talk_with(s, n)); }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }

    async fn talk_with(self: Arc<Self>, s: TcpStream, n: u64) {
        let _ = s.set_nodelay(true);
        let (from, mut to) = s.into_split();
        let (say, mut said) = mpsc::unbounded_channel::<String>();
        lock(&self.links).push((n, say));
        // It may have left something while nobody listened.
        self.came.notify_one();
        let hear = async {
            let (mut from, mut line) = (BufReader::new(from), Vec::new());
            loop {
                line.clear();
                match (&mut from).take(LINE).read_until(b'\n', &mut line).await { Ok(1..) if line.ends_with(b"\n") => {} _ => return }
                if let Ok(v) = serde_json::from_slice::<Value>(&line) { self.runner_said(v).await }
            }
        };
        let speak = async { while let Some(line) = said.recv().await { if to.write_all(line.as_bytes()).await.is_err() { return } } };
        tokio::select! { _ = hear => {} _ = speak => {} }
        lock(&self.links).retain(|(i, _)| *i != n);
    }

    pub(super) fn connected(&self) -> bool { !lock(&self.links).is_empty() || self.there().is_some() || self.mac.get().is_some_and(|m| m.ready()) || self.wa.get().is_some_and(|w| w.live()) || self.web.get().is_some_and(|w| w.live()) }
    /// Said to the runner, if it is there.
    fn send(&self, v: &Value) { let line = format!("{v}\n"); lock(&self.links).retain(|(_, to)| to.send(line.clone()).is_ok()) }
    pub(super) fn poke(&self, kind: &str) { self.send(&json!({ "kind": kind })); self.go.notify_one() }

    /// Has the runner do something for the panel, and waits for how that went.
    pub(super) async fn panel(self: &Arc<Self>, op: &str, with: Value, secs: f64) -> Value {
        let no = |why: String| json!({ "ok": false, "reason": why });
        if self.phone.is_some() { return no("Through your iPhone it can only answer: sending from here needs a Mac".into()) }
        match self.on.id { "telegram" => return self.on_telegram(op, with).await, "imessage" => return self.on_imessage(op, with).await, "whatsapp" if self.by_itself() => return self.on_whatsapp(op, with).await, _ if self.by_itself() => return self.on_web(op, with, secs).await, _ => {} }
        if !self.connected() { return no(format!("{} is not ready yet; try again in a moment", self.on.name)) }
        let (id, (to, answer)) = (format!("{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)), oneshot::channel());
        lock(&self.asked).insert(id.clone(), to);
        let mut ask = Map::from_iter([("kind".into(), "panel".into()), ("id".into(), id.clone().into()), ("op".into(), op.into())]);
        if let Value::Object(o) = with { ask.extend(o) }
        self.send(&ask.into());
        let got = timeout(Duration::from_secs_f64(secs), answer).await;
        lock(&self.asked).remove(&id);
        match got { Ok(Ok(v)) => v, _ => no(format!("{} did not answer in time; it may be busy, try again", self.on.name)) }
    }

    async fn runner_said(self: &Arc<Self>, v: Value) {
        let text = |k: &str| py::text_or_empty(&v[k]);
        let chat = text("chat");
        match v["kind"].as_str().unwrap_or("") {
            "incoming" => self.came.notify_one(),
            "panel_result" => { let to = lock(&self.asked).remove(&text("id")); if let Some(to) = to { let _ = to.send(v); } }
            "transcript" => self.aside(move |b| { let name = py::text_or_empty(&v["name"]); let new = b.store(&chat, &name, &v["messages"]); b.announce(&chat, &name, new) }).await,
            "typing" if !chat.is_empty() => self.tell(json!({ "t": "typing", "uid": chat })),
            "unsent" if !text("key").is_empty() => self.aside(move |b| b.deleted(&py::text(&v["key"]))).await,
            "edited" if !text("key").is_empty() => self.aside(move |b| b.edited(&py::text(&v["key"]), &py::text_or_empty(&v["text"]))).await,
            "call" if !chat.is_empty() => { let state = text("state"); self.aside(move |b| b.call(&chat, &state)).await }
            // Or a status: the page shows that there is one.
            "posts" => self.has_posted(&v).await,
            "seen_video" if !text("url").is_empty() => self.came_across(text("url"), None),
            "story" => self.saw_a_story(&v).await,
            "live_state" => self.is_live(py::truthy(&v["live"])).await,
            "live" => self.on_live(&v),
            "visit_state" => self.visits(&v).await,
            "visit" => self.on_visit(&v).await,
            "visit_said" => self.tell(json!({ "t": "visit_said", "host": text("host"), "text": text("text") })),
            "attention" => self.wants_a_person(&text("what")).await,
            _ => {}
        }
    }

    /// Somebody took back a message.
    pub(super) fn deleted(&self, key: &str) {
        let _one = lock(&self.keeps);
        if let Some(with) = keep::deleted(&self.paths, self.log, key) { self.tell(json!({ "t": "deleted", "uid": with, "mid": key, "at": clock::now() })) }
    }
    /// Or wrote it anew.
    pub(super) fn edited(&self, key: &str, new: &str) {
        // It wrote it anew itself, and the platform says that somebody did: told once.
        let (new, _one) = (py::cut(new, 2000), lock(&self.keeps));
        if let Some(with) = keep::edited(&self.paths, self.log, key, &Map::from_iter([("text".into(), new.into())])) { self.tell(json!({ "t": "edited", "uid": with, "mid": key, "text": new, "at": clock::now() })) }
    }

    pub(super) fn call(&self, chat: &str, state: &str) {
        if !matches!(state, "ringing" | "in_call") {
            lock(&self.now).calls.remove(chat);
            return self.tell(json!({ "t": "call", "uid": chat, "call": null }))
        }
        let since = *lock(&self.now).calls.entry(chat.into()).or_insert_with(clock::now);
        let name = Some(self.name(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into());
        self.tell(json!({ "t": "call", "uid": chat, "call": { "state": state, "name": name, "since": since, "avatar": self.face(chat) } }));
    }
}
