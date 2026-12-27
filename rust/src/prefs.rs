//! How the panel looks, kept with the app (app/web/routes/prefs_routes.py). Nothing the bot reads.
use crate::{paths::{Paths, write_whole}, py, reply::{Answer, no}};
use serde_json::{Map, Value, json};
use std::{fs, sync::Mutex};

/// Only these are kept: an open list would let a stray page write what it liked in a file read at every start.
const ALLOWED: [&str; 20] = [
    "theme", "font", "snow", "motion", "dashOrder", "rail", "customBgOn", "customBgDim", "backdrop", "surface", "dashLayout",
    "picturesBlur", "uiSound", "bigPictureSound", "chatDrafts", "smoothScroll", "liveScreen", "hiddenChecks", "memoryView", "keptDupes",
];

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn read(p: &Paths) -> Map<String, Value> {
    let Ok(text) = fs::read_to_string(p.config("panel.json")) else { return Map::new() };
    let Ok(Value::Object(mut all)) = serde_json::from_str(&text) else { return Map::new() };
    all.retain(|k, _| known(k));
    all
}

fn known(k: &str) -> bool { ALLOWED.contains(&k) }

pub fn get(p: &Paths) -> Answer { Ok(json!({ "prefs": read(p) }).into()) }

pub fn set(p: &Paths, body: &Value) -> Answer {
    let Some(new) = body["prefs"].as_object() else { return no(400, "prefs must be an object") };
    let mut odd: Vec<&str> = new.keys().map(String::as_str).filter(|k| !known(k)).collect();
    if !odd.is_empty() {
        odd.sort();
        return no(400, format!("not a panel preference: {}", odd.join(", ")));
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut now = read(p);
    for (k, v) in new { now.insert(k.clone(), v.clone()); }
    let now = Value::Object(now);
    if let Err(e) = write_whole(&p.config("panel.json"), &py::json(&now)) { return no(500, e.to_string()) }
    Ok(json!({ "ok": true, "prefs": now }).into())
}
