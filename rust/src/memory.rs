//! What is remembered about each person (app/utils/memory.py, and the Memory page's part of app/web/routes/chat_routes.py):
//! every persona has its own, and someone linked to accounts on other platforms is one person. The tables are made by the
//! Python half as it starts.
use crate::{accounts::of_person, clock, db::{self, Db}, paths::Paths, people, personas::{self, DEFAULT}, py, reply::{Answer, No, no}, summary, workers::Workers};
use rusqlite::params_from_iter;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// How it talks to one person is kept among what it knows of them, under this name.
pub const TONE: &str = "__persona__";

/// Every id this person writes from, this one first.
fn ids(d: &Db, who: &str) -> Vec<String> {
    let linked = d.rows("SELECT user_id FROM person_links WHERE group_id = (SELECT group_id FROM person_links WHERE user_id = ?) ORDER BY linked_at, user_id", [who], |r| db::text(r, 0));
    std::iter::once(who.to_string()).chain(linked.into_iter().filter(|i| i != who)).collect()
}

/// All that is written down about them, the newest where two of their accounts say different things.
pub fn all(d: &Db, persona: &str, who: &str) -> Map<String, Value> {
    let ids = ids(d, who);
    let sql = format!("SELECT key, value FROM user_memory WHERE persona = ? AND user_id IN ({})", vec!["?"; ids.len()].join(","));
    let with = || params_from_iter(std::iter::once(persona).chain(ids.iter().map(String::as_str)));
    let row = |r: &rusqlite::Row| Ok((db::text(r, 0)?, db::value(r, 1)?));
    // A table from before the times were kept has none to go by.
    d.try_rows(&format!("{sql} ORDER BY COALESCE(learned_at, 0), rowid"), with(), row).unwrap_or_else(|_| d.rows(&sql, with(), row)).into_iter().collect()
}

/// What one persona knows about them.
pub fn facts(d: &Db, persona: &str, who: &str) -> Map<String, Value> { all(d, persona, who).into_iter().filter(|(k, _)| k != TONE).collect() }

pub fn tone(d: &Db, persona: &str, who: &str) -> Value {
    d.rows("SELECT value FROM user_memory WHERE persona = ? AND user_id = ? AND key = ?", (persona, who, TONE), |r| db::value(r, 0)).pop().unwrap_or_default()
}

/// Writes one thing down. What the bot found out has the time it did, unless it knew that already; what a person wrote keeps the time there was.
pub fn set(d: &Db, persona: &str, who: &str, key: &str, what: &str, learned: bool) -> rusqlite::Result<usize> {
    d.try_run("INSERT INTO user_memory (persona, user_id, key, value, learned_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(persona, user_id, key) DO UPDATE SET value = excluded.value, \
        learned_at = CASE WHEN excluded.learned_at > 0 AND user_memory.value IS NOT excluded.value THEN excluded.learned_at ELSE user_memory.learned_at END", (persona, who, key, what, if learned { clock::now() } else { 0.0 }))
        .or_else(|_| d.try_run("INSERT OR REPLACE INTO user_memory (persona, user_id, key, value) VALUES (?, ?, ?, ?)", (persona, who, key, what)))
}

pub fn unset(d: &Db, persona: &str, who: &str, key: &str) -> rusqlite::Result<usize> { d.try_run("DELETE FROM user_memory WHERE persona = ? AND user_id = ? AND key = ?", (persona, who, key)) }

/// The persona a question is about: Default when none is named.
pub fn whose(p: &Paths, persona: &str) -> Result<String, No> {
    let id = Some(persona.trim()).filter(|i| !i.is_empty()).unwrap_or(DEFAULT);
    if personas::exists(p, id) { Ok(id.into()) } else { no(404, "There is no such persona.") }
}

fn broke(e: rusqlite::Error) -> No { No(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()) }

/// The accounts that run hold on to what they know of someone: those speaking as this persona read it again.
fn changed(p: &Paths, w: &Workers, persona: Option<&str>, whole: &[String]) { for id in whole { w.tell(p, persona, "memory_changed", &json!({ "user_id": id })); } }

/// Someone on the page. `at` is when the last thing was learned about them, and `last` what it was.
#[derive(Default)]
struct Person { id: String, name: Value, facts: Map<String, Value>, tone: Value, at: f64, last: String }

/// Everyone one persona remembers something about, with enough to sort them by.
pub fn list(p: &Paths, persona: &str) -> Answer {
    let who = whose(p, persona)?;
    let d = db::open(p);
    let sql = |at: &str| format!("SELECT m.user_id, m.key, m.value, COALESCE(us.username, ''), {at} FROM user_memory m LEFT JOIN user_stats us ON us.user_id = m.user_id WHERE m.persona = ? ORDER BY m.user_id, m.key");
    let row = |r: &rusqlite::Row| Ok((db::text(r, 0)?, db::text(r, 1)?, db::value(r, 2)?, db::value(r, 3)?, r.get::<_, f64>(4)?));
    let rows = d.try_rows(&sql("COALESCE(m.learned_at, 0.0)"), [&who], row).unwrap_or_else(|_| d.rows(&sql("0.0"), [&who], row));
    let mut all: Vec<Person> = Vec::new();
    for (id, key, value, name, at) in rows {
        if all.last().is_none_or(|x| x.id != id) { all.push(Person { id, name, tone: "".into(), ..Person::default() }) }
        let Some(x) = all.last_mut() else { continue };
        if key == TONE { x.tone = value; continue }
        if at > x.at { (x.at, x.last) = (at, key.clone()) }
        x.facts.insert(key, value);
    }
    let counted: HashMap<String, (Value, Value)> = d.rows("SELECT user_id, message_count, first_seen FROM user_stats", (), |r| Ok((db::text(r, 0)?, (db::value(r, 1)?, db::value(r, 2)?)))).into_iter().collect();
    let seen: HashMap<String, Value> = d.rows("SELECT user_id, MAX(ts) FROM message_log GROUP BY user_id", (), |r| Ok((db::text(r, 0)?, db::value(r, 1)?))).into_iter().collect();
    let faces: HashMap<String, (String, String)> = d.rows("SELECT user_id, display_name, username, avatar FROM user_profiles", (), |r| {
        let name = db::text(r, 1)?;
        Ok((db::text(r, 0)?, (if name.is_empty() { db::text(r, 2)? } else { name }, db::text(r, 3)?)))
    }).into_iter().collect();
    let linked = linked(&d);
    let keys: HashMap<&str, HashSet<&str>> = all.iter().filter(|x| linked.contains_key(&x.id)).map(|x| (x.id.as_str(), x.facts.keys().map(String::as_str).collect())).collect();
    let mut out: Vec<(f64, usize, f64, Value)> = all.iter().map(|x| {
        let (mut name, mut avatar) = faces.get(&x.id).cloned().unwrap_or_default();
        let (mut messages, mut first) = counted.get(&x.id).cloned().unwrap_or((0.into(), 0.into()));
        let (mut last, mut on) = (seen.get(&x.id).cloned().unwrap_or(0.into()), None);
        // Whom a browser met has an id that is no number, and is named by what its runner read and the bot logged.
        if of_person(&x.id).id != "discord" {
            let mut more = people::described(p, &d, &x.id);
            if name.is_empty() { name = py::text_or_empty(&more["name"]) }
            if avatar.is_empty() { avatar = py::text_or_empty(&more["avatar"]) }
            for (have, k) in [(&mut messages, "messages"), (&mut first, "first_seen"), (&mut last, "last_seen")] { if !py::truthy(have) { *have = more[k].take() } }
            on = Some(more["platform"].take());
        }
        // Linked, what is known about them is the whole person's, and so is how much that is.
        let same = linked.get(&x.id);
        let count = same.map_or(x.facts.len(), |others| others.iter().chain([&x.id]).filter_map(|i| keys.get(i.as_str())).flatten().collect::<HashSet<_>>().len());
        let mut one = json!({ "user_id": x.id, "username": x.name, "facts": x.facts, "persona": x.tone, "learned_at": if x.at > 0.0 { x.at.into() } else { Value::from(0) }, "learned": x.last,
            "display_name": name, "avatar": avatar, "messages": messages, "first_seen": first, "last_seen": last, "fact_count": count });
        if let Some(on) = on { one["platform"] = on }
        one["same_as"] = json!(same.map_or(&[][..], Vec::as_slice));
        (last.as_f64().unwrap_or(0.0), count, x.at, one)
    }).collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    // The last thing it learned about anyone: what the brain at the top of the page opens.
    let newest = out.iter().reduce(|a, b| if b.2 > a.2 { b } else { a }).filter(|x| x.2 > 0.0).map(|(_, _, at, x)| {
        let key = x["learned"].as_str().unwrap_or("");
        json!({ "user_id": x["user_id"], "name": if py::truthy(&x["display_name"]) { &x["display_name"] } else { &x["username"] }, "key": key, "value": x["facts"][key], "at": at })
    });
    Ok(json!({ "users": out.into_iter().map(|x| x.3).collect::<Vec<_>>(), "latest": newest }).into())
}

/// Everyone who is linked, each to the other ids they write from.
fn linked(d: &Db) -> HashMap<String, Vec<String>> {
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for (id, group) in d.rows("SELECT user_id, group_id FROM person_links ORDER BY linked_at, user_id", (), |r| Ok((db::text(r, 0)?, db::text(r, 1)?))) { groups.entry(group).or_default().push(id) }
    groups.values().flat_map(|g| g.iter().map(|i| (i.clone(), g.iter().filter(|o| *o != i).cloned().collect()))).collect()
}

/// Two accounts are one person from now on, on every persona: who someone is doesn't change with who talks to them. One
/// that has others brings them along. Nothing is put together on the disk, so taking them apart gives each back what it had.
pub fn link(p: &Paths, w: &Workers, b: &Value) -> Answer {
    let [one, other] = ["user_id", "other_id"].map(|k| py::text_or_empty(&b[k]).trim().to_string());
    if one.is_empty() || other.is_empty() { return no(400, "which two?") }
    if one == other { return no(400, "that is the same account") }
    let whole = db::open(p).together(|d| {
        d.try_run("CREATE TABLE IF NOT EXISTS person_links (user_id TEXT PRIMARY KEY, group_id TEXT NOT NULL, linked_at REAL NOT NULL DEFAULT 0)", ())?;
        d.try_run("CREATE INDEX IF NOT EXISTS person_links_group ON person_links(group_id)", ())?;
        let group = |id: &str| d.rows("SELECT group_id FROM person_links WHERE user_id = ?", [id], |r| db::text(r, 0)).pop();
        let now = clock::now();
        let join = |id: &str, to: &str, at: f64| d.try_run("INSERT OR REPLACE INTO person_links (user_id, group_id, linked_at) VALUES (?, ?, ?)", (id, to, at));
        match (group(&one), group(&other)) {
            (Some(a), Some(b)) => d.try_run("UPDATE person_links SET group_id = ? WHERE group_id = ?", (a, b))?,
            (Some(a), None) => join(&other, &a, now)?,
            (None, Some(b)) => join(&one, &b, now)?,
            (None, None) => { let new = format!("grp_{:x}", (now * 1000.0) as u64); join(&one, &new, now)?; join(&other, &new, now + 0.001)? }
        };
        Ok(ids(d, &one))
    }).map_err(broke)?;
    changed(p, w, None, &whole);
    Ok(json!({ "ok": true, "group": whole }).into())
}

/// It wasn't them after all: this account keeps what is known about it, and the rest stay one person.
pub fn unlink(p: &Paths, w: &Workers, b: &Value) -> Answer {
    let id = py::text_or_empty(&b["user_id"]).trim().to_string();
    if id.is_empty() { return no(400, "which one?") }
    let whole = db::open(p).together(|d| {
        let whole = ids(d, &id);
        // Of two, neither is linked any more.
        for gone in if whole.len() < 3 { &whole[..] } else { &whole[..1] } { d.run("DELETE FROM person_links WHERE user_id = ?", [gone]) }
        Ok(whole)
    }).map_err(broke)?;
    changed(p, w, None, &whole);
    Ok(json!({ "ok": true }).into())
}

pub fn one(p: &Paths, id: &str, persona: &str) -> Answer {
    let who = whose(p, persona)?;
    let d = db::open(p);
    Ok(json!({ "facts": all(&d, &who, id), "persona": tone(&d, &who, id) }).into())
}

/// Something a person wrote about them, or how it talks to them ("persona").
pub fn write(p: &Paths, w: &Workers, id: &str, persona: &str, b: &Value) -> Answer {
    let who = whose(p, persona)?;
    let (key, said) = (py::text_or_empty(&b["key"]), b.get("value").map(py::text).unwrap_or_default());
    let whole = db::open(p).together(|d| {
        let whole = ids(d, id);
        if !key.is_empty() {
            set(d, &who, id, &key, &said, false)?;
            // Another account of theirs may have the same with a time on it, which would win and undo this.
            for other in &whole[1..] { unset(d, &who, other, &key)?; }
        }
        match &b["persona"] { Value::Null => 0, t if py::truthy(t) => set(d, &who, id, TONE, &py::text(t), true)?, _ => unset(d, &who, id, TONE)? };
        Ok(whole)
    }).map_err(broke)?;
    changed(p, w, Some(&who), &whole);
    Ok(json!({ "ok": true }).into())
}

/// Forgets one thing about them, or all of it and what they talked about. It may have been learned on any of their
/// accounts, so it goes from each: the next read would bring it back from the others.
pub fn forget(p: &Paths, w: &Workers, id: &str, persona: &str, b: &Value) -> Answer {
    let who = whose(p, persona)?;
    let key = py::text_or_empty(&b["key"]);
    let whole = db::open(p).together(|d| {
        let whole = ids(d, id);
        for one in &whole {
            if !key.is_empty() { unset(d, &who, one, &key)?; continue }
            d.try_run("DELETE FROM user_memory WHERE persona = ? AND user_id = ?", (&who, one))?;
            summary::forget(d, &who, one);
        }
        Ok(whole)
    }).map_err(broke)?;
    changed(p, w, Some(&who), &whole);
    Ok(json!({ "ok": true }).into())
}
