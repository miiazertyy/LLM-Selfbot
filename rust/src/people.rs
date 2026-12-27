//! Who a chat is with, on the platforms whose runner writes down its chat list (app/utils/snappeople.py).
use crate::{accounts::Platform, paths::Paths};
use serde_json::Value;
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{SystemTime, UNIX_EPOCH}};

type Kept = (SystemTime, Arc<Value>);
static KEPT: LazyLock<Mutex<HashMap<PathBuf, Kept>>> = LazyLock::new(Mutex::default);

/// A JSON file a runner writes, read again only when it did.
pub fn written(path: &Path) -> Arc<Value> {
    let Some(at) = fs::metadata(path).ok().and_then(|m| m.modified().ok()) else { return Arc::default() };
    if let Some((a, v)) = KEPT.lock().unwrap().get(path) && *a == at { return v.clone() }
    let v: Arc<Value> = Arc::new(fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
    KEPT.lock().unwrap().insert(path.into(), (at, v.clone()));
    v
}

/// Where the page gets a chat's picture, or nothing. A new picture is a new address.
pub fn picture(p: &Paths, on: &Platform, account: u32, id: &str) -> String {
    if on.people.is_empty() || !(1..=80).contains(&id.len()) || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) { return String::new() }
    let dir = p.data.join("cache").join(on.people);
    let contacts = written(&dir.join(format!("contacts_{account}.json")));
    // Only ever a file the runner named for that chat.
    let Some(file) = contacts[id]["file"].as_str().filter(|f| f.strip_prefix(&format!("{account}_{id}.")).is_some_and(|e| matches!(e, "png" | "jpg" | "webp"))) else { return String::new() };
    let Some(at) = fs::metadata(dir.join(file)).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()) else { return String::new() };
    let v = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if on.id == "snapchat" { format!("/api/chats/snap-picture/{account}/{id}?v={v}") } else { format!("/api/chats/web-picture/{}/{account}/{id}?v={v}", on.id) }
}
