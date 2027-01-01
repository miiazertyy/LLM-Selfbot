//! Keeping what is said (app/utils/chatlog.py): what `log` reads. A message seen again gets its new words; one that was deleted
//! stays, and stays deleted.
use super::log::{Chat, KEEP};
use crate::{clock, db::{self, Db}, paths::Paths, py};
use rusqlite::params;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// What is kept of a message, whatever else a platform says of it.
const PARTS: [&str; 10] = ["text", "attachments", "stickers", "embeds", "reactions", "author", "reply_to", "kind", "approx", "gift"];

pub struct New { pub mid: String, pub mine: bool, pub ts: f64, pub body: Map<String, Value> }

fn body(m: &Map<String, Value>) -> String {
    let empty = |v: &Value| match v { Value::Null => true, Value::String(s) => s.is_empty(), Value::Array(a) => a.is_empty(), Value::Object(o) => o.is_empty(), _ => false };
    Value::from(PARTS.iter().filter_map(|k| Some((k.to_string(), m.get(*k).filter(|v| !empty(v))?.clone()))).collect::<Map<_, _>>()).to_string()
}

/// The table, for an account that starts on a computer where nothing was said yet.
pub fn begin(p: &Paths) {
    let d = db::open(p);
    d.run("CREATE TABLE IF NOT EXISTS chat_log (account INTEGER NOT NULL, uid TEXT NOT NULL, mid TEXT NOT NULL, mine INTEGER NOT NULL, ts REAL NOT NULL, body TEXT NOT NULL, deleted REAL, edited REAL, PRIMARY KEY (account, mid))", ());
    d.run("CREATE INDEX IF NOT EXISTS chat_log_conv ON chat_log (account, uid, ts)", ());
}

/// One message as it is kept, changed: who it is with, and what it is after.
fn change(p: &Paths, account: i64, mid: &str, how: impl FnOnce(&Db, &mut Map<String, Value>) -> bool) -> Option<(String, Map<String, Value>)> {
    let d = db::open(p);
    let (with, old) = d.rows("SELECT uid, body FROM chat_log WHERE account = ? AND mid = ?", (account, mid), |r| Ok((db::text(r, 0)?, db::text(r, 1)?))).pop()?;
    let mut m: Map<String, Value> = serde_json::from_str(&old).unwrap_or_default();
    if !how(&d, &mut m) { return None }
    d.run("UPDATE chat_log SET body = ? WHERE account = ? AND mid = ?", (body(&m), account, mid));
    Some((with, m))
}

/// It was deleted, now. Who it was with, when it is kept here.
pub fn deleted(p: &Paths, account: i64, mid: &str) -> Option<String> {
    let d = db::open(p);
    let with = d.rows("SELECT uid FROM chat_log WHERE account = ? AND mid = ?", (account, mid), |r| db::text(r, 0)).pop()?;
    d.run("UPDATE chat_log SET deleted = ? WHERE account = ? AND mid = ? AND deleted IS NULL", (clock::now(), account, mid));
    Some(with)
}

/// It has other words now. The same ones again, as when a link's preview comes, is no change, and its pictures stay.
pub fn edited(p: &Paths, account: i64, mid: &str, new: &Map<String, Value>) -> Option<String> {
    change(p, account, mid, |d, m| {
        let words = |m: &Map<String, Value>| m.get("text").map(py::text_or_empty).unwrap_or_default();
        if new.contains_key("text") && words(m) == words(new) { return false }
        let pictures = m.get("attachments").is_some_and(py::truthy);
        m.extend(new.iter().filter(|(k, _)| *k != "attachments" || !pictures).map(|(k, v)| (k.clone(), v.clone())));
        d.run("UPDATE chat_log SET edited = ? WHERE account = ? AND mid = ?", (clock::now(), account, mid));
        true
    }).map(|(with, _)| with)
}

/// The reactions on it, as they are now.
pub fn reactions(p: &Paths, account: i64, mid: &str, now: &Value) -> Option<String> {
    change(p, account, mid, |_, m| { let now = as_known(now, m.get("reactions").unwrap_or(&Value::Null)); m.insert("reactions".into(), now); true }).map(|(with, _)| with)
}

/// The reactions a page shows, where it doesn't say which are its own (`mine`: null): those that were before still are.
pub fn as_known(now: &Value, before: &Value) -> Value {
    let mut now = now.clone();
    for r in now.as_array_mut().into_iter().flatten().filter(|r| r["mine"].is_null()) { r["mine"] = before.as_array().into_iter().flatten().any(|b| b["name"] == r["name"] && b["mine"] == true).into(); }
    now
}

/// The same of many, by their numbers. Those that did change.
pub fn reactions_of(p: &Paths, account: i64, seen: &[(String, Value)]) -> Vec<(String, Value)> {
    if seen.is_empty() { return Vec::new() }
    let d = db::open(p);
    d.together(|d| {
        let mut out = Vec::new();
        for (mid, now) in seen {
            let Some(old) = d.rows("SELECT body FROM chat_log WHERE account = ? AND mid = ?", (account, mid), |r| db::text(r, 0)).pop() else { continue };
            let mut m: Map<String, Value> = serde_json::from_str(&old).unwrap_or_default();
            let before = m.get("reactions").cloned().unwrap_or(Value::Array(vec![]));
            let now = as_known(now, &before);
            if before == now { continue }
            m.insert("reactions".into(), now.clone());
            d.try_run("UPDATE chat_log SET body = ? WHERE account = ? AND mid = ?", (body(&m), account, mid))?;
            out.push((mid.clone(), now));
        }
        Ok(out)
    }).unwrap_or_default()
}

impl Chat<'_> {
    pub fn keep(&self, all: &[New]) {
        if all.is_empty() { return }
        let _ = db::open(self.p).together(|d| {
            for m in all.iter().filter(|m| !m.mid.is_empty()) {
                d.try_run("INSERT INTO chat_log (account, uid, mid, mine, ts, body) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(account, mid) DO UPDATE SET body = excluded.body",
                    params![self.account, self.with, m.mid, m.mine as i64, m.ts, body(&m.body)])?;
            }
            // Not at every message: fifty at once.
            if self.count_in(d) > KEEP + 50 {
                d.try_run("DELETE FROM chat_log WHERE account = ?1 AND uid = ?2 AND mid NOT IN (SELECT mid FROM chat_log WHERE account = ?1 AND uid = ?2 ORDER BY ts DESC LIMIT ?3)", params![self.account, self.with, KEEP])?;
            }
            Ok(())
        });
    }

    fn count_in(&self, d: &Db) -> i64 { d.number("SELECT COUNT(*) FROM chat_log WHERE account = ? AND uid = ?", (self.account, self.with)) }

    pub fn count(&self) -> i64 { self.count_in(&db::open(self.p)) }

    /// When those of these that are kept already were sent.
    pub fn known<'b>(&self, mids: impl Iterator<Item = &'b str>) -> HashMap<String, f64> {
        let d = db::open(self.p);
        mids.filter_map(|m| Some((m.to_string(), d.rows("SELECT ts FROM chat_log WHERE account = ? AND uid = ? AND mid = ?", (self.account, self.with, m), |r| r.get::<_, f64>(0)).pop()?))).collect()
    }

    /// What was said before then, as a model is told it: several in a row from the same one are one thing said.
    pub fn talk(&self, before: f64, n: i64) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        for m in self.before(before, n) {
            if py::truthy(&m["deleted"]) { continue }
            let mut said = py::text_or_empty(&m["text"]).trim().to_string();
            if said.is_empty() {
                let list = |k: &str| m[k].as_array().cloned().unwrap_or_default();
                let (files, stickers) = (list("attachments"), list("stickers"));
                said = if !files.is_empty() { if files.iter().any(|a| py::text_or_empty(&a["type"]).starts_with("image/")) { "[picture]".into() } else { "[attachment]".into() } }
                    else if let Some(s) = stickers.first() { format!("[sticker: {}]", py::text_or_empty(&s["name"])) } else { continue };
            }
            let who = if m["mine"] == true { "assistant" } else { "user" };
            match out.last_mut().filter(|l| l["role"] == who) {
                Some(l) => l["content"] = format!("{}\n{said}", l["content"].as_str().unwrap_or("")).into(),
                None => out.push(serde_json::json!({ "role": who, "content": said })),
            }
        }
        out
    }
}
