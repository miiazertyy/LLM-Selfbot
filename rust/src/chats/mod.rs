//! What goes on in the accounts' chats: who waits for an answer, and every change to that as the accounts say it, so that a page
//! never has to ask twice (app/web/routes/chat_routes.py). `log` is what was said, `page` what is asked from the Chats page.
pub mod keep;
pub mod log;
pub mod page;

use crate::{clock, link, logs::Logs, py};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, VecDeque}, sync::{Arc, Mutex, MutexGuard}};

/// How long a list is good for: an account goes through all of its chats to make one.
const FRESH: f64 = 20.0;
/// What a message brings to its row in the list. The ones after the text are taken back when the next has none.
const BROUGHT: [&str; 6] = ["text", "attachments", "stickers", "embeds", "mid", "gift"];
/// What the row of a channel on a server has more than a person's.
const WHERE: [&str; 4] = ["kind", "channel_id", "author_id", "where"];

/// One account's.
#[derive(Default)]
struct One {
    /// Who waits, as it was last known, and when that was asked for and got.
    list: Option<(Value, f64, f64)>,
    /// What happened lately: a list that was on its way then doesn't have it.
    lately: VecDeque<(f64, Value)>,
    calls: Map<String, Value>,
    live: Feed,
    /// Somebody else's LIVE that it is a guest in.
    visit: Feed,
    host: [String; 3],
    since: f64,
    paused: bool,
    asking: Arc<tokio::sync::Mutex<()>>,
}

/// A LIVE as it goes: the last of what was said there.
#[derive(Default)]
struct Feed { on: bool, said: VecDeque<Value> }
impl Feed {
    fn add(&mut self, e: &Value, now: f64) {
        let mut e = e.clone();
        if let Some(e) = e.as_object_mut() { e.shift_remove("target"); e.insert("at".into(), now.into()); }
        if self.said.len() == 80 { self.said.pop_front(); }
        self.said.push_back(e);
    }
    fn all(&self) -> Value { self.said.iter().cloned().collect() }
}

pub struct Chats { logs: Arc<Logs>, all: Mutex<HashMap<String, One>> }

impl Chats {
    pub fn new(logs: Arc<Logs>) -> Self { Chats { logs, all: Mutex::default() } }

    fn all(&self) -> MutexGuard<'_, HashMap<String, One>> { self.all.lock().unwrap_or_else(|e| e.into_inner()) }

    /// Something an account said about its chats.
    pub fn heard(&self, id: &str, mut e: Value) {
        if !e.is_object() { return }
        e["target"] = id.into();
        let what = e["t"].as_str().unwrap_or("").to_string();
        // Calls through the Discord app are looked after by the Python half, and so is telling a person that one is needed.
        if matches!(&*what, "ring" | "call_room" | "call" | "attention") { link::say(&json!({ "chat": [id, e] })) }
        if !matches!(&*what, "ring" | "call_room") { self.happened(id, &what, e) }
    }

    fn happened(&self, id: &str, what: &str, e: Value) {
        let now = clock::now();
        let mut all = self.all();
        // Somebody typing is forgotten in seconds, and said every few.
        if !matches!(what, "typing" | "attention") {
            let one = all.entry(id.into()).or_default();
            let on = |k: &str| py::truthy(&e[k]);
            match what {
                "live_state" => one.live.on = on("live"),
                "live" | "live_say" => one.live.add(&e, now),
                "visit_state" => {
                    if on("on") { one.visit.said.clear(); one.since = now }
                    one.visit.on = on("on");
                    one.host = ["host", "name", "why"].map(|k| py::text_or_empty(&e[k]));
                }
                "visit" | "visit_say" => one.visit.add(&e, now),
                "visit_said" => {}
                "call" => {
                    let with = py::text_or_empty(&e["uid"]);
                    if let Value::Object(mut c) = e["call"].clone() { c.insert("uid".into(), with.clone().into()); one.calls.insert(with, c.into()); } else { one.calls.shift_remove(&with); }
                }
                _ => {
                    if one.lately.len() == 200 { one.lately.pop_front(); }
                    one.lately.push_back((now, e.clone()));
                    if let Some((list, ..)) = &mut one.list { apply(list, &e) }
                    one.tell(id);
                }
            }
        }
        drop(all);
        self.logs.event("chat", &e);
    }

    /// The list, when it is `new` enough. Calls are as they are now, whatever the list's age.
    fn list(&self, id: &str, new: impl Fn(f64, f64) -> bool) -> Option<Value> {
        let all = self.all();
        let one = all.get(id)?;
        let (list, asked, got) = one.list.as_ref()?;
        if !new(*asked, *got) { return None }
        let mut list = list.clone();
        list["calls"] = one.calls.values().cloned().collect();
        Some(list)
    }

    fn asking(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> { self.all().entry(id.into()).or_default().asking.clone() }

    /// A list just made, with what happened while it was.
    fn made(&self, id: &str, mut list: Value, asked: f64) {
        let mut all = self.all();
        let one = all.entry(id.into()).or_default();
        for (_, e) in one.lately.iter().filter(|(at, _)| *at >= asked) { apply(&mut list, e) }
        // So that a page can put back what it has heard since.
        list["swept_at"] = asked.into();
        one.list = Some((list, asked, clock::now()));
        one.tell(id);
    }

    /// The next to ask gets a new one.
    fn forget(&self, id: &str) { if let Some(one) = self.all().get_mut(id) { one.list = None } }

    /// A LIVE of the account's, and the one it is a guest in.
    fn live(&self, id: &str) -> (Value, Value, Value) {
        let mut all = self.all();
        let one = all.entry(id.into()).or_default();
        let [host, name, why] = &one.host;
        (one.live.on.into(), one.live.all(), json!({ "on": one.visit.on, "host": host, "name": name, "why": why, "since": one.since, "feed": one.visit.all() }))
    }
}

impl One {
    /// The tray icon is Python's, and shows which accounts are paused.
    fn tell(&mut self, id: &str) {
        let now = self.list.as_ref().is_some_and(|(l, ..)| py::truthy(&l["paused"]));
        if now != self.paused { self.paused = now; link::say(&json!({ "paused": [id, now] })) }
    }
}

/// One thing that happened, put into a list.
fn apply(list: &mut Value, e: &Value) {
    let (what, with) = (e["t"].as_str().unwrap_or(""), py::text_or_empty(&e["uid"]));
    if what == "meta" {
        list["paused"] = py::truthy(&e["paused"]).into();
        list["cooldown_until"] = if py::truthy(&e["cooldown_until"]) { e["cooldown_until"].clone() } else { 0.into() };
        return
    }
    let Some(rows) = list["users"].as_array_mut() else { return };
    let at = rows.iter().position(|u| py::text(&u["id"]) == with);
    let brought = |keys: &[&str]| -> Map<String, Value> { keys.iter().filter_map(|k| Some((k.to_string(), e.get(k)?.clone()))).collect() };
    match (what, at.map(|i| &mut rows[i])) {
        ("done", Some(_)) => { rows.remove(at.unwrap()); }
        ("state", Some(row)) => row["state"] = e["state"].clone(),
        // The channels they asked in as well: it answers them nowhere.
        ("ignored", _) => for u in rows.iter_mut().filter(|u| py::text(&u["id"]) == with || py::text_or_empty(&u["author_id"]) == with) { u["ignored"] = py::truthy(&e["ignored"]).into() },
        // The same message, with its pictures this time.
        ("payload", Some(row)) => if let Some(row) = row.as_object_mut() { row.extend(brought(&BROUGHT)) },
        ("msg", row) => {
            let mut new = brought(&BROUGHT);
            for k in &BROUGHT[1..4] { new.entry(*k).or_insert_with(|| json!([])); }
            new.entry("gift").or_insert(Value::Null);
            new.insert("snippet".into(), e.get("snippet").cloned().unwrap_or_else(|| "".into()));
            new.insert("ts".into(), if py::truthy(&e["ts"]) { e["ts"].clone() } else { 0.into() });
            new.insert("ignored".into(), py::truthy(&e["ignored"]).into());
            // In a channel somebody else may be the one who asks now.
            if e["kind"] == "server" { new.extend(brought(&WHERE)); new.extend(brought(&["name", "avatar"])) }
            if let Some(row) = row.and_then(Value::as_object_mut) {
                // Seen twice, it is still one.
                let again = py::truthy(&e["mid"]) && row.get("mid") == e.get("mid");
                let n = row.get("count").and_then(Value::as_i64).unwrap_or(0) + !again as i64;
                row.extend(new);
                row.insert("count".into(), n.into());
                // What became of the last one says nothing about this one.
                if matches!(row.get("state").and_then(|s| s["state"].as_str()), Some("skipped" | "failed")) { row.shift_remove("state"); }
            } else {
                let or = |k: &str, none: &str| if py::truthy(&e[k]) { e[k].clone() } else { none.into() };
                let mut row = Map::from_iter([("id".into(), with.clone().into()), ("name".into(), or("name", &with)), ("username".into(), or("username", "")), ("avatar".into(), or("avatar", "")), ("count".into(), 1.into()), ("reply_at".into(), Value::Null)]);
                row.extend(new);
                row.extend(brought(&WHERE));
                rows.push(row.into());
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_happens_goes_into_the_list() {
        let mut l = json!({ "users": [{ "id": "1", "name": "Ann", "count": 2, "mid": "a", "state": { "state": "failed" }, "attachments": [1], "gift": 1 }, { "id": "ch9", "author_id": 1 }], "paused": false });
        let mut on = |e: Value| { apply(&mut l, &e); l.clone() };
        let row = on(json!({ "t": "msg", "uid": 1, "mid": "a", "text": "hey", "ts": 5.5 }))["users"][0].clone();
        assert_eq!((&row["count"], &row["text"], &row["attachments"], &row["gift"], &row["snippet"], row.get("state")), (&json!(2), &json!("hey"), &json!([]), &Value::Null, &json!(""), None));
        assert_eq!(on(json!({ "t": "msg", "uid": "1", "mid": "b" }))["users"][0]["count"], 3);
        assert_eq!(on(json!({ "t": "ignored", "uid": "1", "ignored": true }))["users"].as_array().unwrap().iter().filter(|u| u["ignored"] == true).count(), 2);
        let new = on(json!({ "t": "msg", "uid": "2", "username": "bo", "kind": "x" }))["users"][2].clone();
        assert_eq!((&new["name"], &new["count"], &new["kind"], &new["reply_at"]), (&json!("2"), &json!(1), &json!("x"), &Value::Null));
        assert_eq!(on(json!({ "t": "done", "uid": "1" }))["users"].as_array().unwrap().len(), 2);
        assert_eq!(on(json!({ "t": "meta", "paused": 1 }))["paused"], true);
    }
}
