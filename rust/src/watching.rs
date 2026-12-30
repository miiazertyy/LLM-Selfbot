//! A video somebody sends, watched before it is answered (app/utils/videowatch.py): frames from across it on one picture for the
//! model that sees, and its sound written down. What it saw is kept a month, so the same video is watched once.
use crate::{ai::{Ai, For}, captions, clock, config::get, gallery::lock, paths::write_whole, pictures::{url, with_picture}, py, videos};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, io, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};
use tokio::{sync::Semaphore, task::spawn_blocking, time::timeout};

const MOST: u64 = 40_000_000;
/// Past this the reply goes on without it.
const LONG: Duration = Duration::from_secs(75);
const KEPT: Duration = Duration::from_secs(30 * 86400);
const MANY: usize = 400;

/// Two at once in the whole program, and one at a time of the same video.
static GATE: Semaphore = Semaphore::const_new(2);
static ONE: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);
/// What is written down of music alone: the same few lines every time, never anything said in the video.
static NOT_SAID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)thanks? (?:you )?for watching|subtitles? by|amara\.org|transcri(?:bed|ption) by|please subscribe|like and subscribe").unwrap());

struct Set { listen: bool, most: f64 }

/// bot.videos, or nothing when they aren't watched.
fn set(cfg: &Value) -> Option<Set> {
    let v = get(cfg, "bot.videos").unwrap_or(&Value::Null);
    let on = |k: &str| v[k].is_null() || py::truthy(&v[k]);
    on("enabled").then(|| Set { listen: on("listen"), most: py::int(&v["max_seconds"]).unwrap_or(180).clamp(10, 600) as f64 })
}

/// Watches one, and gives back what the model is told of it and whether it was seen. Nothing: videos aren't watched. `f`: who is
/// asking.
pub async fn watched(ai: &Ai, f: &For<'_>, cfg: &Value, file: &Path, say: &(dyn Fn(&str) + Sync)) -> Option<(String, bool)> {
    let set = set(cfg)?;
    let seen = watch(ai, f, &set, file, say).await;
    Some((note(seen.as_ref()), seen.is_some()))
}

async fn watch(ai: &Ai, f: &For<'_>, set: &Set, file: &Path, say: &(dyn Fn(&str) + Sync)) -> Option<Value> {
    let (p, path) = (ai.paths.clone(), file.to_path_buf());
    let key = spawn_blocking(move || {
        videos::tools(&p).ok()?;
        let mut file = fs::File::open(path).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file() && (1..=MOST).contains(&m.len())))?;
        let mut sum = Sha1::new();
        io::copy(&mut file, &mut sum).ok()?;
        Some(sum.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>())
    }).await.ok()??;
    let door = { let mut all = lock(&ONE); all.retain(|_, d| Arc::strong_count(d) > 1); all.entry(key.clone()).or_default().clone() };
    let _one = door.lock().await;
    let at = ai.paths.data.join("cache").join("videos_watched").join(format!("{key}.json"));
    if let Some(had) = kept(&at) { return Some(had) }
    let _turn = GATE.acquire().await.ok()?;
    let began = Instant::now();
    let (seen, said, long) = timeout(LONG, look(ai, f, set, file)).await.ok()??;
    if seen.is_empty() && said.is_empty() { return None }
    let new = json!({ "seen": seen, "said": said, "duration": py::rounded(long, 1), "watched": clock::now() as i64 });
    say(&format!("Watched a video ({}s): {}", began.elapsed().as_secs_f64().round_ties_even(), py::cut(if seen.is_empty() { &said } else { &seen }, 90)));
    let keep = new.clone();
    let _ = spawn_blocking(move || keep_it(&at, &keep)).await;
    Some(new)
}

/// What happens in it, what is said in it, and how long it is.
async fn look(ai: &Ai, f: &For<'_>, set: &Set, file: &Path) -> Option<(String, String, f64)> {
    let (p, path, most, listen) = (ai.paths.clone(), file.to_path_buf(), set.most, set.listen);
    let (sheet, sound, long) = spawn_blocking(move || videos::shown(&p, &path, most, listen)).await.ok()?.ok()?;
    let said = match sound { Some(s) => videos::heard(&ai.hear(&For { job: "stt", ..*f }, s, "sound.mp3").await.unwrap_or_default()), None => String::new() };
    let said = if said.chars().count() < 90 && NOT_SAID.is_match(&said) { String::new() } else { said };
    let ask = with_picture(&captions::video(&said), &url("jpeg", &sheet));
    let seen = ai.chat(&For { job: "vision", ..*f }, &[ask], Some(captions::ROOM), Map::from_iter([("reasoning_effort".into(), "none".into())])).await.map(|s| captions::clean(&s.text)).unwrap_or_default();
    Some((seen, said, long))
}

fn kept(at: &Path) -> Option<Value> {
    let new = fs::metadata(at).ok()?.modified().ok()?.elapsed().is_ok_and(|t| t <= KEPT);
    serde_json::from_slice(&fs::read(at).ok()?).ok().filter(|v: &Value| new && v.is_object())
}

fn keep_it(at: &PathBuf, what: &Value) {
    let _ = write_whole(at, what.to_string());
    let mut all: Vec<_> = at.parent().and_then(|on| fs::read_dir(on).ok()).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).filter(|(_, p)| p != at && p.extension().is_some_and(|e| e == "json")).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    for (i, (t, old)) in all.iter().enumerate() { if i + 1 >= MANY || t.elapsed().is_ok_and(|t| t > KEPT) { let _ = fs::remove_file(old); } }
}

/// What the model is told of it. When it would not play, that: then it can say so rather than pretend.
fn note(w: Option<&Value>) -> String {
    let Some(w) = w else { return "[The video they sent you would not play for you, so you have not seen it.]".into() };
    let (seen, said, long) = (py::text_or_empty(&w["seen"]), py::text_or_empty(&w["said"]), py::float(&w["duration"]).unwrap_or(0.0) as i64);
    let long = match long { ..=0 => String::new(), 1..90 => format!(" ({long} seconds long)"), n => format!(" ({} minutes long)", (n as f64 / 60.0).round_ties_even()) };
    let seen = if seen.is_empty() { seen } else { format!(" What happens in it: {}.", seen.trim_end_matches('.')) };
    let said = if said.is_empty() { said } else { format!(" What is said in it: \"{said}\".") };
    format!("[You watched the video they sent you{long}.{seen}{said} React to it like someone who just watched it; do not describe it back to them.]")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_said_of_one() {
        assert_eq!(note(None), "[The video they sent you would not play for you, so you have not seen it.]");
        assert_eq!(note(Some(&json!({ "seen": "A cat falls..", "said": "oh no", "duration": 12.7 }))),
            "[You watched the video they sent you (12 seconds long). What happens in it: A cat falls. What is said in it: \"oh no\". React to it like someone who just watched it; do not describe it back to them.]");
        assert!(note(Some(&json!({ "seen": "x", "duration": 150 }))).starts_with("[You watched the video they sent you (2 minutes long). What happens in it: x. React"));
        assert!(note(Some(&json!({ "said": "x", "duration": 0 }))).starts_with("[You watched the video they sent you. What is said"));
        assert!(set(&json!({ "bot": { "videos": { "enabled": false } } })).is_none());
        let s = set(&json!({ "bot": { "videos": { "listen": false, "max_seconds": 5 } } })).unwrap();
        assert_eq!((s.listen, s.most, set(&json!({})).unwrap().most), (false, 10.0, 180.0));
    }
}
