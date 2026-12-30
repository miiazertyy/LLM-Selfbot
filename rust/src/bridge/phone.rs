//! iMessage with no Mac. An iPhone's Shortcuts hands over each message it gets and waits for the answer, which it sends on: that
//! is all it can do, so nothing begins from here.
use super::Bridge;
use crate::{clock, config::get, gallery::lock, people, py};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};
use tokio::{sync::oneshot, time::{Instant, sleep, sleep_until, timeout}};

pub(super) const ONLY_ANSWERS: &str = "Through your iPhone it can only answer the messages it gets. Sending first needs the Mac way (BlueBubbles)";
/// Shortcuts gives up after a minute: the answer has to be back well before.
const WITHIN: f64 = 45.0;
/// How often it says that it is there. The page takes it for stopped after a minute and a half.
const HERE: u64 = 60;

#[derive(Default)]
pub(super) struct Phone {
    /// When it was last heard from.
    heard: Mutex<f64>,
    /// What each of them said while more may come, and until when that is.
    gathers: Mutex<HashMap<String, (Vec<String>, Instant)>>,
    /// The requests that wait, and what they are to be told once the reply is done with.
    waits: Mutex<HashMap<String, (oneshot::Sender<String>, String)>>,
}

impl Bridge {
    /// One message the phone passed on, and what it is to send back.
    pub(super) async fn passed_on(self: &Arc<Self>, phone: &Phone, with: &Value) -> Value {
        let nothing = |why: &str| json!({ "ok": true, "reply": "", "why": why });
        let who = py::text_or_empty(&with["from"]).split_whitespace().collect::<Vec<_>>().join(" ");
        let (name, text) = (py::cut(&who, 120).to_string(), py::text_or_empty(&with["text"]));
        let (chat, text) = (people::on_imessage(&name), py::cut(text.trim(), 4000).to_string());
        let first = std::mem::replace(&mut *lock(&phone.heard), clock::now()) == 0.0;
        if first { self.is_here(phone).await }
        if chat.is_empty() || text.is_empty() { return nothing("nothing to answer") }
        lock(&self.now).names.insert(chat.clone(), name.clone());
        let (c, n, t) = (chat.clone(), name.clone(), text.clone());
        self.aside(move |b| { people::remember(&b.paths, b.on, b.n, &c, &n); b.noted(&c, &n, false, &t) }).await;

        // Several in a row are answered together, with the first one's answer.
        let cfg = self.cfg().await.1;
        let until = Instant::now() + Duration::from_secs_f64(get(&cfg, "imessage.burst_ms").and_then(py::float).unwrap_or(4000.0).clamp(0.0, 10_000.0) / 1000.0);
        {
            let mut all = lock(&phone.gathers);
            if let Some((said, end)) = all.get_mut(&chat) { said.push(text); *end = until; return nothing("answered with the one before") }
            all.insert(chat.clone(), (vec![text], until));
        }
        let said = loop {
            let until = { let mut all = lock(&phone.gathers); let until = all[&chat].1; if until <= Instant::now() { break all.remove(&chat).map(|m| m.0).unwrap_or_default() } until };
            sleep_until(until).await
        };

        let (id, (to, answer)) = (format!("r{:032x}", u128::from(getrandom::u64().unwrap_or(0)) << 64 | u128::from(getrandom::u64().unwrap_or(0))), oneshot::channel());
        lock(&phone.waits).insert(id.clone(), (to, String::new()));
        let one = json!({ "id": id, "user_id": chat, "user_name": name, "channel_id": chat, "content": said.join("\n"), "ts": clock::now(), "photo": false, "relay": true });
        self.aside(move |b| b.change("incoming", json!([]), |all| { let all = all.as_array_mut()?; all.push(one); all.drain(..all.len().saturating_sub(200)); Some(()) })).await;
        self.came.notify_one();
        let reply = timeout(Duration::from_secs_f64(WITHIN), answer).await;
        lock(&phone.waits).remove(&id);
        if reply.is_err() { self.say(&format!("[iMessage] The answer to {name} took too long for the iPhone to wait; it was not sent")) }
        // It goes as one message, its parts a line each.
        let reply = reply.ok().and_then(Result::ok).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        if !reply.is_empty() {
            let r = reply.clone();
            self.say(&format!("sent to {name} (through your iPhone)"));
            self.aside(move |b| b.noted(&chat, &name, true, &r)).await;
        }
        json!({ "ok": true, "reply": reply })
    }

    /// Kept and shown, as what a runner reads is.
    fn noted(&self, chat: &str, name: &str, mine: bool, text: &str) {
        self.live(chat, name, &json!({ "key": format!("r{:016x}", getrandom::u64().unwrap_or(0)), "mine": mine, "at": clock::now() * 1000.0, "text": text }), true)
    }

    /// What its request is answered with, as soon as the reply is done with.
    pub(super) fn for_the_phone(&self, phone: &Phone, id: &str, words: &str) { if let Some((_, said)) = lock(&phone.waits).get_mut(id) { *said = words.into() } }
    /// It is: said on, or that there is nothing to say.
    pub(super) fn phone_can_go(&self, id: &str) {
        let Some(phone) = &self.phone else { return };
        let one = lock(&phone.waits).remove(id);
        if let Some((to, said)) = one { let _ = to.send(said); }
    }

    /// Its state, which no runner writes here.
    pub(super) async fn stays_here(self: Arc<Self>) {
        let Some(phone) = &self.phone else { return };
        loop { self.is_here(phone).await; sleep(Duration::from_secs(HERE)).await }
    }
    async fn is_here(self: &Arc<Self>, phone: &Phone) {
        let heard = *lock(&phone.heard);
        let mut now = json!({ "state": "ready", "detail": if heard > 0.0 { "" } else { "Waiting for your iPhone. Its shortcut is set up in Settings, iMessage, Setup." }, "at": clock::now(), "account": self.n, "phone": true });
        if heard > 0.0 { now["heard"] = heard.into() }
        self.aside(move |b| b.write("state", &now)).await;
    }
}
