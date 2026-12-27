//! The log (app/web/logbus.py): the last lines in memory, all of them in logs/app.jsonl, and each to the pages that are open.
use crate::clock;
use axum::extract::ws::Utf8Bytes;
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::VecDeque, fs::{self, File, OpenOptions}, io::Write, path::PathBuf, sync::{LazyLock, Mutex, MutexGuard}};
use tokio::sync::broadcast;

const KEEP: usize = 2000;
const FILE: u64 = 5 << 20;

pub struct Line { pub ts: f64, time: String, pub source: String, pub level: String, pub text: String }
impl Line {
    fn new(ts: f64, source: &str, level: &str, text: String) -> Self {
        let time = chrono::DateTime::from_timestamp_millis((ts * 1000.0) as i64).map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
        Line { ts, time, source: source.into(), level: level.into(), text }
    }
    pub fn json(&self) -> Value { json!({ "ts": self.ts, "time": self.time, "source": self.source, "level": self.level, "text": self.text }) }
}

#[derive(Default)]
struct Kept { lines: VecDeque<Line>, file: Option<(File, u64)> }
pub struct Logs { path: PathBuf, kept: Mutex<Kept>, out: broadcast::Sender<Utf8Bytes> }

/// What a line is about, for its colour: the runners print them without saying.
fn level(text: &str) -> &'static str {
    const SIGNS: [(&str, &[&str]); 5] = [
        ("error", &["✗", "Traceback", "Exception", "error:", "Error:", "failed", "Failed"]),
        ("warn", &["⚠", "⟳", "⏱", "RATE LIMITED", "rate limit", "warning", "Warning", "cooldown"]),
        ("reply", &["↳", "Replied", "sent voice", "Queued picture"]),
        ("recv", &["←", "in #", "waiting"]),
        ("system", &["⚙"]),
    ];
    SIGNS.iter().find(|(_, s)| s.iter().any(|s| text.contains(s))).map_or("info", |(l, _)| l)
}

fn plain(text: &str) -> String {
    static COLOURS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap());
    if text.contains('\x1b') { COLOURS.replace_all(text, "").trim_end().into() } else { text.trim_end().into() }
}

impl Logs {
    pub fn new(data: &std::path::Path) -> Self { Logs { path: data.join("logs").join("app.jsonl"), kept: Mutex::default(), out: broadcast::channel(500).0 } }

    fn kept(&self) -> MutexGuard<'_, Kept> { self.kept.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn add(&self, source: &str, text: &str, said: Option<&str>) {
        let text = plain(text);
        if text.is_empty() { return }
        let kind = said.unwrap_or_else(|| level(&text));
        let mut k = self.kept();
        // Its time once it is its turn: two that come at once would be the wrong way around otherwise.
        let line = Line::new(clock::now(), source, kind, text);
        let json = line.json().to_string();
        // A line lost on the disk is not lost for whoever is looking.
        if self.write(&mut k.file, &json).is_err() { k.file = None }
        k.push(line);
        // With the lines still held: a page that opens now gets this one once.
        let _ = self.out.send(json.into());
    }

    fn write(&self, file: &mut Option<(File, u64)>, json: &str) -> std::io::Result<()> {
        // Somebody reading the old one can keep it from moving: it goes on a while longer then.
        let full = file.as_ref().is_some_and(|(_, n)| *n > FILE);
        let stuck = full && { *file = None; fs::rename(&self.path, self.path.with_extension("jsonl.1")).is_err() };
        if file.is_none() {
            if let Some(dir) = self.path.parent() { fs::create_dir_all(dir)? }
            let f = OpenOptions::new().append(true).create(true).open(&self.path)?;
            let n = if stuck { 0 } else { f.metadata()?.len() };
            *file = Some((f, n));
        }
        let Some((f, n)) = file else { return Ok(()) };
        f.write_all(format!("{json}\n").as_bytes())?;
        *n += json.len() as u64 + 1;
        Ok(())
    }

    /// Lines from before this program ran, which are in the file already.
    pub fn earlier(&self, lines: &Value) {
        let mut k = self.kept();
        for l in lines.as_array().into_iter().flatten() {
            let s = |n: &str| l[n].as_str().unwrap_or_default();
            k.push(Line::new(l["ts"].as_f64().unwrap_or_default(), s("source"), s("level"), s("text").into()));
        }
    }

    /// Something that happened, for the pages alone: never a line of the log.
    pub fn event(&self, kind: &str, what: &Value) {
        if self.out.receiver_count() == 0 { return }
        let _ = self.out.send(json!({ "ts": clock::now(), "source": "_event", "level": "event", "text": "", "kind": kind, "event": what }).to_string().into());
    }

    pub fn last(&self, n: i64) -> Vec<Value> {
        let k = self.kept();
        k.lines.iter().skip(k.lines.len() - usize::try_from(n).unwrap_or(0).min(k.lines.len())).map(Line::json).collect()
    }

    /// From the newest back, until it has seen enough.
    pub fn back(&self, mut f: impl FnMut(&Line) -> bool) { for l in self.kept().lines.iter().rev() { if !f(l) { break } } }

    /// The last lines, and every one after them.
    pub fn follow(&self, n: usize) -> (Vec<Value>, broadcast::Receiver<Utf8Bytes>) {
        let k = self.kept();
        (k.lines.iter().skip(k.lines.len().saturating_sub(n)).map(Line::json).collect(), self.out.subscribe())
    }
}

impl Kept {
    fn push(&mut self, l: Line) { if self.lines.len() == KEEP { self.lines.pop_front(); } self.lines.push_back(l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_line_of_the_log() {
        let dir = std::env::temp_dir().join(format!("logs-{}", std::process::id()));
        let l = Logs::new(&dir);
        l.add("discord_1", "\x1b[31m  ← hé\x1b[0m \r\n", None);
        l.add("discord_1", " \x1b[0m ", None);
        let (last, mut then) = l.follow(50);
        l.add("panel", "it failed", Some("info"));
        assert_eq!((last.len(), last[0]["text"].as_str(), last[0]["level"].as_str()), (1, Some("  ← hé"), Some("recv")));
        assert!(then.try_recv().unwrap().contains("it failed") && then.try_recv().is_err());
        l.event("chat", &json!({ "a": 1 }));
        assert!(then.try_recv().unwrap().contains("_event"));
        assert_eq!((l.last(1).len(), l.last(-3).len(), l.last(9).len()), (1, 0, 2));
        assert_eq!(fs::read_to_string(&l.path).unwrap().lines().count(), 2);
        // Too big: it moves aside, and a new one begins.
        l.kept().file.as_mut().unwrap().1 = FILE + 1;
        l.add("panel", "three", None);
        assert_eq!(fs::read_to_string(&l.path).unwrap().lines().count(), 1);
        assert!(l.path.with_extension("jsonl.1").exists());
        for i in 0..KEEP { l.add("panel", &format!("n{i}"), None) }
        let last = l.last(9000);
        assert_eq!((last.len(), last[0]["text"].as_str()), (KEEP, Some("n0")));
        fs::remove_dir_all(dir).unwrap();
    }
}
