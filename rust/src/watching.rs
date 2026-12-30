//! A video somebody sends, watched before it is answered (app/utils/videowatch.py): frames from across it on one picture for the
//! model that sees, and its sound written down. What it saw is kept a month, so the same video is watched once.
use crate::{ai::{Ai, For}, captions, clock, config::get, gallery::lock, paths::{Paths, write_whole}, pictures::{url, with_picture}, py, videos};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, io, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};
use tokio::{sync::Semaphore, task::spawn_blocking, time::timeout};

pub const MOST: u64 = 40_000_000;
const KEPT: Duration = Duration::from_secs(30 * 86400);

/// Where what was seen of one kind of video is kept: each is watched once, two at once in the whole program, and one at a time of
/// the same.
pub struct Shelf { on: &'static str, many: usize, long: Duration, gate: Semaphore, doors: Mutex<Doors>, missed: Mutex<HashMap<String, Instant>> }
type Doors = HashMap<String, Arc<tokio::sync::Mutex<()>>>;
pub static VIDEOS: LazyLock<Shelf> = LazyLock::new(|| Shelf::new("videos_watched", 400, 75));
/// One that would not open isn't tried again for every message it is in.
const AGAIN: Duration = Duration::from_secs(600);

/// One that can be a file's name: some come off a page.
fn plain(key: &str) -> bool { (5..=140).contains(&key.len()) && key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) }

impl Shelf {
    /// `long`: past so many seconds the reply goes on without it.
    pub fn new(on: &'static str, many: usize, long: u64) -> Self { Shelf { on, many, long: Duration::from_secs(long), gate: Semaphore::new(2), doors: Mutex::default(), missed: Mutex::default() } }

    fn at(&self, p: &Paths, key: &str) -> PathBuf { p.data.join("cache").join(self.on).join(format!("{key}.json")) }

    /// What was made of one in the last month. `key`: what it is kept under.
    pub fn had(&self, p: &Paths, key: &str) -> Option<Value> { if plain(key) { kept(&self.at(p, key)) } else { None } }

    /// The same, or what `work` makes of it now. `named`: how the log calls it. Nothing: it would not open.
    pub async fn once(&self, p: &Paths, key: &str, say: &(dyn Fn(&str) + Sync), named: impl Fn(&Value) -> String, work: impl Future<Output = Option<Value>>) -> Option<Value> {
        let had = || { lock(&self.missed).retain(|_, at| at.elapsed() < AGAIN); if lock(&self.missed).contains_key(key) { Some(None) } else { self.had(p, key).map(Some) } };
        if let Some(had) = had() { return had }
        let door = { let mut all = lock(&self.doors); all.retain(|_, d| Arc::strong_count(d) > 1); all.entry(key.into()).or_default().clone() };
        let _one = door.lock().await;
        if let Some(had) = had() { return had }
        let _turn = self.gate.acquire().await.ok()?;
        let began = Instant::now();
        let Some(mut new) = timeout(self.long, work).await.ok().flatten() else { lock(&self.missed).insert(key.into(), Instant::now()); return None };
        // A short link led to one that was seen before.
        if py::truthy(&new["watched"]) { return Some(new) }
        let Some(what) = ["seen", "said"].map(|k| py::text_or_empty(&new[k])).into_iter().find(|t| !t.is_empty()) else { return Some(new) };
        new["watched"] = (clock::now() as i64).into();
        say(&format!("Watched {} ({}s): {}", named(&new), began.elapsed().as_secs_f64().round_ties_even(), py::cut(&what, 90)));
        // Kept under what it turned out to be: a short link doesn't say.
        let under = new["key"].as_str().or(new["id"].as_str()).filter(|_| self.on != VIDEOS.on).unwrap_or(key);
        if plain(under) {
            let (keep, at, many) = (new.clone(), self.at(p, under), self.many);
            let _ = spawn_blocking(move || keep_it(&at, &keep, many)).await;
        }
        Some(new)
    }
}
/// What is written down of music alone: the same few lines every time, never anything said in the video.
static NOT_SAID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)thanks? (?:you )?for watching|subtitles? by|amara\.org|transcri(?:bed|ption) by|please subscribe|like and subscribe").unwrap());

/// How they are watched (bot.videos).
#[derive(Clone, Copy)]
pub struct Set { pub listen: bool, pub most: f64 }
impl Set {
    pub fn of(cfg: &Value) -> Set { Set { listen: on(cfg, "bot.videos.listen"), most: most(cfg) } }
}
/// A setting that is on until it is turned off.
pub fn on(cfg: &Value, key: &str) -> bool { get(cfg, key).is_none_or(|v| v.is_null() || py::truthy(v)) }

/// bot.videos, or nothing when they aren't watched.
pub fn set(cfg: &Value) -> Option<Set> { on(cfg, "bot.videos.enabled").then(|| Set::of(cfg)) }

/// How many seconds of one are looked at.
pub fn most(cfg: &Value) -> f64 { py::int(get(cfg, "bot.videos.max_seconds").unwrap_or(&Value::Null)).unwrap_or(180).clamp(10, 600) as f64 }

/// Watches one, and gives back what the model is told of it and whether it was seen. Nothing: videos aren't watched. `f`: who is
/// asking. `frames`: pictures of it, for when the page it was on would not give the video itself, or it won't play.
pub async fn watched(ai: &Ai, f: &For<'_>, cfg: &Value, file: Option<&Path>, frames: Vec<PathBuf>, say: &(dyn Fn(&str) + Sync)) -> Option<(String, bool)> {
    let set = set(cfg)?;
    let mut seen = match file { Some(file) => watch(ai, f, &set, file, say).await, None => None };
    if seen.is_none() && !frames.is_empty() { seen = watch_frames(ai, f, frames, say).await }
    Some((note(seen.as_ref()), seen.is_some()))
}

async fn watch(ai: &Ai, f: &For<'_>, set: &Set, file: &Path, say: &(dyn Fn(&str) + Sync)) -> Option<Value> {
    let (p, path) = (ai.paths.clone(), file.to_path_buf());
    let key = spawn_blocking(move || {
        videos::tools(&p).ok()?;
        let mut file = fs::File::open(path).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file() && (1..=MOST).contains(&m.len())))?;
        let mut sum = Sha1::new();
        io::copy(&mut file, &mut sum).ok()?;
        Some(named(sum))
    }).await.ok()??;
    once(ai, key, say, async { let (seen, said, long) = look(ai, f, *set, file).await?; Some(json!({ "seen": seen, "said": said, "duration": py::rounded(long, 1) })) }).await
}

/// Only seen, there being nothing to hear.
async fn watch_frames(ai: &Ai, f: &For<'_>, frames: Vec<PathBuf>, say: &(dyn Fn(&str) + Sync)) -> Option<Value> {
    let (key, n, sheet) = spawn_blocking(move || {
        let all: Vec<Vec<u8>> = frames.iter().filter_map(|f| fs::read(f).ok()).filter(|f| !f.is_empty()).take(6).collect();
        let mut sum = Sha1::new();
        for f in &all { sum.update(f) }
        Some((named(sum), all.len(), videos::frames(&all)?))
    }).await.ok()??;
    once(ai, key, say, async { Some(json!({ "seen": seen(ai, f, "", &sheet).await, "said": "", "duration": 0, "frames": n })) }).await
}

fn named(sum: Sha1) -> String { sum.finalize().iter().map(|b| format!("{b:02x}")).collect() }

/// What was made of one before, or what `work` makes of it now. Nothing when nothing was seen in it.
async fn once(ai: &Ai, key: String, say: &(dyn Fn(&str) + Sync), work: impl Future<Output = Option<Value>>) -> Option<Value> {
    VIDEOS.once(&ai.paths, &key, say, |_| "a video".into(), work).await.filter(seen_or_heard)
}

pub fn seen_or_heard(w: &Value) -> bool { py::truthy(&w["seen"]) || py::truthy(&w["said"]) }

/// What happens in it, what is said in it, and how long it is.
async fn look(ai: &Ai, f: &For<'_>, set: Set, file: &Path) -> Option<(String, String, f64)> {
    let (p, path) = (ai.paths.clone(), file.to_path_buf());
    let (sheet, sound, long) = spawn_blocking(move || videos::shown(&p, &path, set.most, set.listen)).await.ok()?.ok()?;
    let said = match sound { Some(s) => heard(ai, f, s).await, None => String::new() };
    Some((seen(ai, f, &said, &sheet).await, said, long))
}

/// What is said in it, if anything is.
pub async fn heard(ai: &Ai, f: &For<'_>, sound: Vec<u8>) -> String {
    let said = videos::heard(&ai.hear(&For { job: "stt", ..*f }, sound, "sound.mp3").await.unwrap_or_default());
    if said.chars().count() < 90 && NOT_SAID.is_match(&said) { String::new() } else { said }
}

/// What the model that sees makes of the frames.
pub async fn seen(ai: &Ai, f: &For<'_>, said: &str, sheet: &[u8]) -> String { in_words(ai, f, &captions::video(said), sheet).await }

/// What it makes of a picture, asked like this.
pub async fn in_words(ai: &Ai, f: &For<'_>, how: &str, sheet: &[u8]) -> String {
    let ask = with_picture(how, &url("jpeg", sheet));
    ai.chat(&For { job: "vision", ..*f }, &[ask], Some(captions::ROOM), Map::from_iter([("reasoning_effort".into(), "none".into())])).await.map(|s| captions::clean(&s.text)).unwrap_or_default()
}

fn kept(at: &Path) -> Option<Value> {
    let new = fs::metadata(at).ok()?.modified().ok()?.elapsed().is_ok_and(|t| t <= KEPT);
    serde_json::from_slice(&fs::read(at).ok()?).ok().filter(|v: &Value| new && v.is_object())
}

fn keep_it(at: &PathBuf, what: &Value, many: usize) {
    let _ = write_whole(at, what.to_string());
    let mut all: Vec<_> = at.parent().and_then(|on| fs::read_dir(on).ok()).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).filter(|(_, p)| p != at && p.extension().is_some_and(|e| e == "json")).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    for (i, (t, old)) in all.iter().enumerate() { if i + 1 >= many || t.elapsed().is_ok_and(|t| t > KEPT) { let _ = fs::remove_file(old); } }
}

/// What the model is told of it. When it would not play, that: then it can say so rather than pretend.
fn note(w: Option<&Value>) -> String {
    let Some(w) = w else { return "[The video they sent you would not play for you, so you have not seen it.]".into() };
    let (seen, said, long) = (py::text_or_empty(&w["seen"]), py::text_or_empty(&w["said"]), py::float(&w["duration"]).unwrap_or(0.0) as i64);
    let long = match long { ..=0 => None, 1..90 => Some(format!("{long} seconds long")), n => Some(format!("{} minutes long", (n as f64 / 60.0).round_ties_even())) };
    let how: Vec<String> = long.into_iter().chain(py::truthy(&w["frames"]).then(|| "no sound".into())).collect();
    let how = if how.is_empty() { String::new() } else { format!(" ({})", how.join(", ")) };
    let seen = if seen.is_empty() { seen } else { format!(" What happens in it: {}.", seen.trim_end_matches('.')) };
    let said = if said.is_empty() { said } else { format!(" What is said in it: \"{said}\".") };
    format!("[You watched the video they sent you{how}.{seen}{said} React to it like someone who just watched it; do not describe it back to them.]")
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
        assert!(note(Some(&json!({ "seen": "x", "said": "", "duration": 0, "frames": 2 }))).starts_with("[You watched the video they sent you (no sound). What happens in it: x. React"));
        assert!(note(Some(&json!({ "said": "x", "duration": 0 }))).starts_with("[You watched the video they sent you. What is said"));
        assert!(set(&json!({ "bot": { "videos": { "enabled": false } } })).is_none());
        let s = set(&json!({ "bot": { "videos": { "listen": false, "max_seconds": 5 } } })).unwrap();
        assert_eq!((s.listen, s.most, set(&json!({})).unwrap().most), (false, 10.0, 180.0));
    }
}
