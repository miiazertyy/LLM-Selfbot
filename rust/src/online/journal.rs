//! What a persona saw online in its free time and thought of it, the newest first (app/utils/web/journal.py): in its own folder, and
//! the freshest few along with its replies, for when one fits.
use super::{Set, agent::Source};
use crate::{clock, paths::{Paths, write_whole}, personas, py};
use serde::Serialize;
use serde_json::{Value, json, ser::{PrettyFormatter, Serializer}};
use std::{io, path::PathBuf, sync::{Mutex, MutexGuard}};

const KEEP: usize = 40;
const SHOWN: usize = 3;
const FRESH: f64 = 2.0 * 86400.0;

fn file(p: &Paths, persona: &str) -> PathBuf { personas::folder(p, persona).join("web_journal.json") }
fn hold() -> MutexGuard<'static, ()> { static ONE: Mutex<()> = Mutex::new(()); ONE.lock().unwrap_or_else(|e| e.into_inner()) }
fn when(e: &Value) -> f64 { py::float(&e["ts"]).unwrap_or(0.0) }

pub fn all(p: &Paths, persona: &str) -> Vec<Value> {
    let got = py::read(&file(p, persona)).and_then(|t| serde_json::from_str(&t).ok());
    let mut all: Vec<Value> = match got { Some(Value::Array(a)) => a, _ => Vec::new() };
    all.retain(|e| py::truthy(&e["url"]));
    all.sort_by(|a, b| when(b).total_cmp(&when(a)));
    all
}

fn save(p: &Paths, persona: &str, all: &[Value]) -> io::Result<()> {
    let mut out = Vec::new();
    all.serialize(&mut Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(b" ")))?;
    write_whole(&file(p, persona), out)
}

pub fn add(p: &Paths, persona: &str, saw: &[(Source, String)]) -> io::Result<()> {
    let _one = hold();
    let (mut rows, now) = (all(p, persona), clock::now());
    for (s, note) in saw {
        rows.retain(|r| r["url"] != s.url.as_str());
        rows.insert(0, json!({ "ts": now, "title": py::cut(&s.title, 200), "url": s.url, "site": py::cut(&s.site, 80), "note": note }));
    }
    rows.truncate(KEEP);
    save(p, persona, &rows)
}

/// False: there is none from then.
pub fn remove(p: &Paths, persona: &str, at: f64) -> io::Result<bool> {
    let _one = hold();
    let (mut rows, before) = (all(p, persona), all(p, persona).len());
    if at.is_nan() { return Ok(false) }
    rows.retain(|r| (when(r) - at).abs() > 0.001);
    if rows.len() == before { return Ok(false) }
    save(p, persona, &rows).map(|()| true)
}

/// The freshest, for a reply: "" when there are none, or when it has no free time.
pub fn told(p: &Paths, persona: &str, s: &Set) -> String {
    if !s.free_time { return String::new() }
    let now = clock::now();
    let ago = |at: f64| match ((now - at) / 60.0).floor().max(1.0) as i64 { m @ ..60 => format!("{m} min ago"), m @ 60..1440 => format!("{}h ago", m / 60), _ => "yesterday".into() };
    let fresh: Vec<String> = all(p, persona).iter().filter(|e| now - when(e) < FRESH).take(SHOWN).map(|e| {
        let of = |k: &str| py::text_or_empty(&e[k]);
        let title = Some(of("title")).filter(|t| !t.is_empty()).unwrap_or_else(|| of("site"));
        format!("\"{title}\" on {} ({}{}): {}", of("site"), ago(when(e)), if s.share { format!(", {}", of("url")) } else { String::new() }, of("note"))
    }).collect();
    if fresh.is_empty() { return String::new() }
    format!("\n\n[THINGS YOU SAW ONLINE LATELY, in your free time: {}. Bring one up only when it fits the conversation naturally, never out of nowhere{}.]", fresh.join("; "), if s.share { ", and paste its link only if they want to see it" } else { "" })
}
