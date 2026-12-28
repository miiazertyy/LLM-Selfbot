//! What a conversation with someone has been about (the Memory page's part of app/web/routes/chat_routes.py): written by an
//! account that has it, when they are opened, and kept until it is old.
use crate::{accounts::{self, of_person}, clock, config, db::{self, Db}, ipc, memory, paths::Paths, personas::{self, DEFAULT}, py, reply::{Answer, no}, workers::Workers};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}, time::Duration};
use tokio::{sync, task::spawn_blocking};

/// How one is laid out: with another layout every one kept is old.
const LAYOUT: &str = "v2";

/// bot.memory_summary, with what isn't there or makes no sense as it comes.
struct Settings { on: bool, messages: i64, length: String, language: Value, mine: bool, every: f64 }

fn settings(p: &Paths) -> Settings {
    let all = config::base(p).unwrap_or_default();
    let is = |k: &str, none: Value| all["bot"]["memory_summary"].get(k).filter(|v| !v.is_null()).cloned().unwrap_or(none);
    let whole = |k: &str, none: i64| match is(k, none.into()) { Value::String(s) => s.trim().parse().unwrap_or(none), v => py::float(&v).map_or(none, |f| f as i64) };
    let length = is("length", "medium".into()).as_str().filter(|l| ["short", "medium", "detailed"].contains(l)).unwrap_or("medium").to_string();
    Settings { on: py::truthy(&is("enabled", true.into())), messages: whole("messages", 20).clamp(5, 100), length, language: is("language", "auto".into()), mine: py::truthy(&is("include_my_messages", true.into())), every: whole("refresh_minutes", 30).max(0) as f64 * 60.0 }
}

impl Settings {
    /// What one was written under. It is old when that changed.
    fn sign(&self) -> String { format!("{LAYOUT}|{}|{}|{}|{}", self.messages, self.length, py::text(&self.language), self.mine as u8) }
}

struct Kept { text: Value, at: f64, count: Value, sign: String, source: Value, recent: Value }

impl Kept {
    fn old(&self, s: &Settings) -> bool { clock::now() - self.at >= s.every }
    fn shown(&self, cached: bool, stale: bool, why: &str) -> Answer {
        let mut out = json!({ "ok": true, "enabled": true, "summary": self.text, "generated_at": self.at, "count": self.count, "source": self.source, "recent": self.recent, "cached": cached, "stale": stale });
        if !why.is_empty() { out["reason"] = why.into() }
        Ok(out.into())
    }
}

/// The table is made when the first one is kept. One from before the last few lines were kept with it gets the room for them.
fn table(d: &Db) -> rusqlite::Result<()> {
    d.try_run("CREATE TABLE IF NOT EXISTS user_summaries (persona TEXT NOT NULL DEFAULT 'default', user_key TEXT NOT NULL, summary TEXT NOT NULL, generated_at REAL NOT NULL, message_count INTEGER NOT NULL DEFAULT 0, \
        settings_sig TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', recent TEXT NOT NULL DEFAULT '', PRIMARY KEY (persona, user_key))", ())?;
    if !d.has_column("user_summaries", "recent") { d.try_run("ALTER TABLE user_summaries ADD COLUMN recent TEXT NOT NULL DEFAULT ''", ())?; }
    Ok(())
}

/// The one a persona wrote, or the newest of anyone's.
fn kept(p: &Paths, persona: Option<&str>, who: &str) -> Option<Kept> {
    let d = db::open(p);
    let _ = table(&d);
    let sql = format!("SELECT summary, generated_at, message_count, settings_sig, source, recent FROM user_summaries WHERE user_key = ? {} ORDER BY generated_at DESC LIMIT 1", if persona.is_some() { "AND persona = ?" } else { "" });
    d.rows(&sql, rusqlite::params_from_iter(std::iter::once(who).chain(persona)), |r| {
        let recent = serde_json::from_str::<Value>(&db::text(r, 5)?).ok().filter(Value::is_array).unwrap_or_else(|| json!([]));
        Ok(Kept { text: db::value(r, 0)?, at: r.get(1)?, count: db::value(r, 2)?, sign: db::text(r, 3)?, source: db::value(r, 4)?, recent })
    }).pop()
}

fn keep(p: &Paths, persona: &str, who: &str, sign: &str, got: &Value) -> rusqlite::Result<()> {
    let said: Vec<Value> = got["recent"].as_array().into_iter().flatten().filter(|r| py::truthy(&r["text"])).map(|r| json!({ "mine": py::truthy(&r["mine"]), "text": py::cut(&py::text(&r["text"]), 300) })).collect();
    db::open(p).together(|d| {
        table(d)?;
        d.try_run("INSERT OR REPLACE INTO user_summaries (persona, user_key, summary, generated_at, message_count, settings_sig, source, recent) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            (persona, who, py::text(&got["summary"]), clock::now(), py::float(&got["count"]).unwrap_or(0.0) as i64, sign, py::text_or_empty(&got["source"]), py::json(&said[said.len().saturating_sub(4)..].into()))).map(|_| ())
    })
}

pub fn forget(d: &Db, persona: &str, who: &str) { d.run("DELETE FROM user_summaries WHERE persona = ? AND user_key = ?", (persona, who)) }

type Turn = Arc<sync::Mutex<()>>;
/// One is written at a time for a person: a second click waits for what the first brings.
static WRITING: LazyLock<Mutex<HashMap<(String, String), Turn>>> = LazyLock::new(Mutex::default);

/// `cached` only ever takes one that is there, however old, and of any persona when none is named: Big Picture asks that way
/// for everyone it might show. `force` writes a new one whatever there is.
pub async fn of(p: &Paths, w: &Workers, id: String, persona: String, force: bool, cached: bool) -> Answer {
    let (at, named) = (p.clone(), !persona.trim().is_empty());
    let read = |who: Option<String>| { let (at, id) = (p.clone(), id.clone()); async move { spawn_blocking(move || kept(&at, who.as_deref(), &id)).await.ok().flatten() } };
    let Ok((s, who)) = spawn_blocking(move || (settings(&at), memory::whose(&at, &persona))).await else { return no(500, "It stopped halfway.") };
    if !s.on { return Ok(json!({ "ok": false, "enabled": false }).into()) }
    let (who, sign) = (who?, s.sign());
    let have = read((named || !cached).then(|| who.clone())).await;
    let right = have.as_ref().filter(|k| k.sign == sign);
    if cached && !force { return right.map_or_else(|| Ok(json!({ "ok": false, "enabled": true, "missing": true, "reason": "No summary written yet." }).into()), |k| k.shown(true, k.old(&s), "")) }
    if let Some(k) = right.filter(|k| !force && !k.old(&s)) { return k.shown(true, false, "") }

    let turn = WRITING.lock().unwrap().entry((who.clone(), id.clone())).or_default().clone();
    let (held, waited) = match turn.try_lock() { Ok(g) => (g, false), Err(_) => (turn.lock().await, true) };
    let got = if waited && !force && let Some(k) = read(Some(who.clone())).await.filter(|k| k.sign == sign) { k.shown(true, false, "") }
    else {
        match fresh(p, w, &s, &who, &id, &sign).await {
            // Read again rather than handed on, so that it is what was kept.
            Ok(()) => match read(Some(who.clone())).await { Some(k) => k.shown(false, false, ""), None => no(500, "It could not be kept.") },
            Err(why) => match &have { Some(k) => k.shown(true, true, &why), None => Ok(json!({ "ok": false, "enabled": true, "reason": why }).into()) },
        }
    };
    drop(held);
    // Nobody else waits for it.
    WRITING.lock().unwrap().retain(|_, t| Arc::strong_count(t) > if Arc::ptr_eq(t, &turn) { 2 } else { 1 });
    got
}

/// Has an account write one, and keeps it. Only one that speaks as this persona: another's would be another's view of them.
async fn fresh(p: &Paths, w: &Workers, s: &Settings, who: &str, id: &str, sign: &str) -> Result<(), String> {
    let on = of_person(id);
    let (paths, of, up) = (p.clone(), who.to_string(), w.running());
    let (asked, none) = spawn_blocking(move || {
        let given = personas::assigned(&paths);
        let there: Vec<String> = accounts::all(&paths).into_iter().filter(|(a, _)| a.id == on.id).flat_map(|(a, n)| (1..=n).map(|i| format!("{}_{i}", a.id))).collect();
        let (mine, others): (Vec<_>, Vec<_>) = there.into_iter().partition(|a| given.get(a).map_or(DEFAULT, String::as_str) == of);
        let none = if others.is_empty() { "No account is running to read this conversation.".into() } else { format!("No account speaking as {} is running.", personas::named(&paths, &of).0) };
        (mine.into_iter().filter(|a| up.as_array().is_some_and(|u| u.iter().any(|x| x == a.as_str()))).collect::<Vec<_>>(), none)
    }).await.map_err(|e| e.to_string())?;
    let with = json!({ "user_id": if on.id == "discord" { id.parse::<u64>().map_or(id.into(), Value::from) } else { id.into() }, "count": s.messages, "length": s.length, "language": s.language, "include_mine": s.mine });
    let mut why = none;
    for a in asked {
        let Some((on, n)) = accounts::account(&a) else { continue };
        let got = ipc::ask(p, &on.target(n), "summarize_user", with.clone(), Duration::from_secs(90)).await;
        let Some(got) = got else { why = "The account did not answer in time.".into(); continue };
        if py::truthy(&got["ok"]) && py::truthy(&got["summary"]) {
            let (paths, who, id, sign) = (p.clone(), who.to_string(), id.to_string(), sign.to_string());
            return spawn_blocking(move || keep(&paths, &who, &id, &sign, &got)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string());
        }
        if py::truthy(&got["reason"]) { why = py::text(&got["reason"]) }
    }
    Err(why)
}
