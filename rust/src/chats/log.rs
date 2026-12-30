//! What was said, kept (app/utils/chatlog.py): the newest 500 messages of every chat, deleted ones as well. It is what a chat
//! is read from when the account is stopped, and what is searched as somebody types.
use crate::{accounts::Platform, clock, db::{self, Db}, paths::Paths, py};
use icu_normalizer::{DecomposingNormalizerBorrowed, properties::CanonicalCombiningClassMapBorrowed};
use rusqlite::{Params, Row, params};
use serde_json::{Map, Value, json};
use std::{borrow::Cow, cmp::Ordering};

/// How many a chat keeps.
pub const KEEP: i64 = 500;
/// How far back a search through every chat goes.
const FAR: i64 = 60_000;
/// What a message can have, in the words of Discord's own search.
pub const HAS: [&str; 7] = ["link", "image", "video", "file", "sound", "sticker", "embed"];
const COLUMNS: &str = "mid, mine, ts, body, deleted, edited";

/// One chat, by the account it is kept under and who it is with.
pub struct Chat<'a> { pub p: &'a Paths, pub account: i64, pub with: &'a str }

/// Every platform's accounts have their own thousand: TikTok's second is 2002, and Discord's is 2.
pub fn account(on: &Platform, n: u32) -> i64 { on.log + n as i64 }

/// What is looked for: words, from whom, with what, and between when.
#[derive(Default)]
pub struct Search { pub words: Vec<String>, pub mine: Option<bool>, pub has: Vec<&'static str>, pub before: Option<f64>, pub after: Option<f64>, pub sort: Sort }
#[derive(Default, Clone, Copy, PartialEq)]
pub enum Sort { #[default] Newest, Oldest, Relevant }
impl Sort {
    pub fn of(v: &Value) -> Sort { match v.as_str() { Some("oldest") => Sort::Oldest, Some("relevant") => Sort::Relevant, _ => Sort::Newest } }
    pub fn name(self) -> &'static str { match self { Sort::Newest => "newest", Sort::Oldest => "oldest", Sort::Relevant => "relevant" } }
}

/// A row, before anything of it is read.
struct Kept { mid: String, mine: bool, ts: f64, body: String, deleted: Value, edited: Value }

/// `from`: the first of the columns.
fn kept(r: &Row, from: usize) -> rusqlite::Result<Kept> {
    Ok(Kept { mid: db::text(r, from)?, mine: r.get::<_, i64>(from + 1)? != 0, ts: r.get(from + 2)?, body: db::text(r, from + 3)?, deleted: db::value(r, from + 4)?, edited: db::value(r, from + 5)? })
}

impl Kept {
    /// As the page shows it.
    fn message(self) -> Value {
        let mut m = Map::from_iter([("mid".into(), self.mid.into()), ("mine".into(), self.mine.into()), ("ts".into(), self.ts.into())]);
        if let Ok(Value::Object(said)) = serde_json::from_str(&self.body) { m.extend(said) }
        for (k, v) in [("deleted", self.deleted), ("edited", self.edited)] { if py::truthy(&v) { m.insert(k.into(), v); } }
        m.into()
    }
}

fn list<'a>(m: &'a Value, what: &str) -> impl Iterator<Item = &'a Value> + use<'a> { m[what].as_array().into_iter().flatten() }

/// The name a message's picture is kept under, and nothing for what is not kept.
fn picture_name(mid: &str, i: usize, kind: &Value) -> Option<String> {
    let kind = py::text_or_empty(kind).to_lowercase();
    let end = match kind.split(';').next().unwrap_or("") { "image/jpeg" => "jpg", "image/png" => "png", "image/gif" => "gif", "image/webp" => "webp", "image/avif" => "avif", _ => return None };
    Some(format!("{mid}_{i}.{end}"))
}

/// Its pictures from this computer, where they are kept: Discord's own links stop working after a day.
fn at_home(p: &Paths, mut m: Value) -> Value {
    let mid = m["mid"].as_str().unwrap_or("").to_string();
    for (i, a) in m.get_mut("attachments").and_then(Value::as_array_mut).into_iter().flatten().enumerate().filter(|(_, a)| a.is_object()) {
        let Some(name) = picture_name(&mid, i, &a["type"]).filter(|n| p.data.join("cache/chat_media").join(n).is_file()) else { continue };
        a["remote"] = a.get("url").cloned().unwrap_or_else(|| "".into());
        a["url"] = format!("/api/media/chat/{name}").into();
    }
    m
}

/// Lower case and without accents: "Café" and "cafe" are the same word to a search.
pub fn fold(s: &str) -> Cow<'_, str> {
    if s.is_ascii() { return if s.bytes().any(|c| c.is_ascii_uppercase()) { s.to_ascii_lowercase().into() } else { s.into() } }
    let marks = CanonicalCombiningClassMapBorrowed::new();
    let mut out = String::with_capacity(s.len());
    for c in DecomposingNormalizerBorrowed::new_nfkd().normalize(s).chars() {
        match c {
            c if c.is_ascii() => out.push(c.to_ascii_lowercase()),
            c if (c as u32) < 0x10000 && marks.get_u8(c) != 0 => {}
            'ß' | 'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            // Old shapes of Cyrillic letters.
            '\u{1c80}'..='\u{1c88}' => out.push(['в', 'д', 'о', 'с', 'т', 'т', 'ъ', 'ѣ', 'ꙋ'][c as usize - 0x1c80]),
            c => out.extend(c.to_lowercase()),
        }
    }
    out.into()
}

/// Python's idea of a space has these four in it as well.
fn space(c: char) -> bool { c.is_whitespace() || ('\x1c'..='\x1f').contains(&c) }

/// The addresses in what somebody wrote, as they stand there.
fn links(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || loop {
        let at = rest.find("://")?;
        let (before, after) = (&rest[..at], &rest[at + 3..]);
        let start = [5, 4].iter().find_map(|n| { let i = at.checked_sub(*n)?; before.get(i..).filter(|s| s.eq_ignore_ascii_case(if *n == 5 { "https" } else { "http" })).map(|_| i) });
        let n = after.find(|c: char| space(c) || matches!(c, '<' | '>' | '"' | '\'' | '`' | ')' | ']')).unwrap_or(after.len());
        let found = start.filter(|_| n > 0).map(|i| &rest[i..at + 3 + n]);
        rest = if found.is_some() { &after[n..] } else { after };
        if found.is_some() { return found }
    })
}

/// Whether something attached is a picture, a film, a sound or any other file: by its kind, or its name where it has none.
fn attached(a: &Value) -> &'static str {
    let kind = py::text_or_empty(&a["type"]).to_lowercase();
    let name = py::text_or_empty(if py::truthy(&a["name"]) { &a["name"] } else { &a["url"] }).to_lowercase();
    let name = name.split('?').next().unwrap_or("");
    let ends = |with: &[&str]| with.iter().any(|e| name.ends_with(e));
    if kind.starts_with("image/") || ends(&[".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".heic"]) { "image" }
    else if kind.starts_with("video/") || ends(&[".mp4", ".webm", ".mov", ".mkv", ".m4v"]) { "video" }
    else if kind.starts_with("audio/") || ends(&[".ogg", ".mp3", ".wav", ".m4a", ".opus", ".flac", ".aac"]) { "sound" }
    else { "file" }
}

/// Whether a message has this. Anything attached is a file too, as on Discord.
fn has(m: &Value, what: &str) -> bool {
    match what {
        "link" => links(m["text"].as_str().unwrap_or("")).next().is_some(),
        "embed" => py::truthy(&m["embeds"]),
        "sticker" => py::truthy(&m["stickers"]),
        "file" => list(m, "attachments").next().is_some(),
        kind => list(m, "attachments").any(|a| attached(a) == kind),
    }
}

impl Search {
    /// The words as they are compared.
    fn folded(&self) -> Vec<String> { self.words.iter().filter(|w| !w.trim().is_empty()).map(|w| fold(w).into_owned()).collect() }

    /// Whose it is and when is known before any of it is read. So is that a word is nowhere in it: one with a quote or a
    /// backslash is stored differently, and left for the proper look.
    fn could(&self, words: &[String], k: &Kept) -> bool {
        if self.before.is_some_and(|t| k.ts >= t) || self.after.is_some_and(|t| k.ts < t) || self.mine.is_some_and(|m| m != k.mine) { return false }
        if words.is_empty() { return true }
        let hay = fold(&k.body);
        words.iter().filter(|w| !w.contains(['"', '\\'])).all(|w| hay.contains(w.as_str()))
    }

    /// How often the words are in it, 1 when there are none to look for, and 0 when it is not what is looked for.
    fn matches(&self, words: &[String], m: &Value) -> usize {
        if !self.has.is_empty() && !self.has.iter().any(|h| has(m, h)) { return 0 }
        if words.is_empty() { return 1 }
        let mut all = m["text"].as_str().unwrap_or("").to_string();
        for (what, key) in [("attachments", "name"), ("embeds", "title"), ("stickers", "name")] { for x in list(m, what) { all.push('\n'); all.push_str(&py::text_or_empty(&x[key])) } }
        let hay = fold(&all);
        let each: Vec<usize> = words.iter().map(|w| hay.matches(w.as_str()).count()).collect();
        if each.contains(&0) { 0 } else { each.iter().sum() }
    }
}

impl Chat<'_> {
    fn some(&self, d: &Db, more: &str, with: impl Params) -> Vec<Kept> { d.rows(&format!("SELECT {COLUMNS} FROM chat_log WHERE account = ? AND uid = ? {more}"), with, |r| kept(r, 0)) }

    fn shown(&self, all: impl IntoIterator<Item = Kept>) -> Vec<Value> { all.into_iter().map(|k| at_home(self.p, k.message())).collect() }

    /// The newest ones, the oldest of them first.
    pub fn last(&self, n: i64) -> Vec<Value> {
        let mut all = self.some(&db::open(self.p), "ORDER BY ts DESC LIMIT ?", params![self.account, self.with, n]);
        all.reverse();
        self.shown(all)
    }

    /// The last ones before a moment, the oldest of them first.
    pub fn before(&self, ts: f64, n: i64) -> Vec<Value> {
        let mut all = self.some(&db::open(self.p), "AND ts < ? ORDER BY ts DESC LIMIT ?", params![self.account, self.with, ts, n]);
        all.reverse();
        self.shown(all)
    }

    /// How many there are, and when the oldest was sent: that far back a search of them goes.
    pub fn span(&self) -> (Value, Value) {
        db::open(self.p).rows("SELECT COUNT(*), MIN(ts) FROM chat_log WHERE account = ? AND uid = ?", (self.account, self.with), |r| Ok((db::value(r, 0)?, db::value(r, 1)?))).pop().unwrap_or((0.into(), Value::Null))
    }

    /// A page of the messages that are looked for, and how many there are in all.
    pub fn search(&self, q: &Search, from: usize, n: usize) -> (Vec<Value>, usize) {
        let words = q.folded();
        let mut hits: Vec<(usize, f64, Value)> = self.some(&db::open(self.p), "ORDER BY ts DESC", (self.account, self.with)).into_iter().filter(|k| q.could(&words, k))
            .filter_map(|k| { let (ts, m) = (k.ts, k.message()); let n = q.matches(&words, &m); (n > 0).then_some((n, ts, m)) }).collect();
        let later = |a: f64, b: f64| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
        match q.sort { Sort::Newest => {} Sort::Oldest => hits.sort_by(|a, b| later(a.1, b.1)), Sort::Relevant => hits.sort_by(|a, b| b.0.cmp(&a.0).then(later(b.1, a.1))) }
        let all = hits.len();
        (hits.into_iter().skip(from).take(n).map(|(_, _, m)| at_home(self.p, m)).collect(), all)
    }

    /// What was shared, newest first: "media" for pictures and films, "files" for whatever else was attached, and "links".
    pub fn shared(&self, kind: &str) -> Vec<Value> {
        const MOST: usize = 500;
        let mut out = Vec::new();
        for k in self.some(&db::open(self.p), "ORDER BY ts DESC", (self.account, self.with)) {
            if kind != "links" && !k.body.contains("\"attachments\"") { continue }
            let m = if kind == "media" { at_home(self.p, k.message()) } else { k.message() };
            // Which message it came with: the page goes there.
            let from: Map<String, Value> = ["mid", "ts", "mine", "deleted", "author"].into_iter().filter(|k| matches!(*k, "mid" | "ts" | "mine") || py::truthy(&m[*k])).map(|k| (k.to_string(), m[k].clone())).collect();
            let mut add = |more: Value| { let mut one = from.clone(); if let Value::Object(o) = more { one.extend(o) } out.push(Value::from(one)) };
            if kind == "links" {
                let text = m["text"].as_str().unwrap_or("");
                let mut seen: Vec<String> = Vec::new();
                for url in links(text).map(|u| u.trim_end_matches(['.', ',', ';', ':', '!', '?'])) {
                    if seen.iter().any(|s| s == url) { continue }
                    seen.push(url.into());
                    add(json!({ "url": url, "text": text }));
                }
                for e in list(&m, "embeds") {
                    let url = py::text_or_empty(&e["url"]);
                    if !url.starts_with("http://") && !url.starts_with("https://") || seen.contains(&url) { continue }
                    let or_none = |k: &str| if py::truthy(&e[k]) { e[k].clone() } else { "".into() };
                    add(json!({ "url": url, "title": or_none("title"), "image": or_none("image"), "text": text }));
                    seen.push(url);
                }
            } else {
                for a in list(&m, "attachments") {
                    let what = attached(a);
                    if (kind == "media") != matches!(what, "image" | "video") { continue }
                    let mut a = a.clone();
                    a["kind"] = what.into();
                    add(a);
                }
            }
            if out.len() >= MOST { break }
        }
        out.truncate(MOST);
        out
    }

    /// Those near one: either side of it with it in the middle, the ones before it, or the ones after. "first" are the oldest
    /// there are. Nothing when that one isn't kept.
    pub fn near(&self, mid: &str, way: &str, n: i64) -> Option<Vec<Value>> {
        let d = db::open(self.p);
        let part = |more: &str, ts: f64, n: i64| self.some(&d, &format!("AND ts {more} LIMIT ?"), params![self.account, self.with, ts, n]);
        if way == "first" { return Some(self.shown(self.some(&d, "ORDER BY ts ASC LIMIT ?", params![self.account, self.with, n]))) }
        let ts = d.rows("SELECT ts FROM chat_log WHERE account = ? AND uid = ? AND mid = ?", (self.account, self.with, mid), |r| r.get::<_, f64>(0)).pop()?;
        let mut all = match way { "around" => part("< ? ORDER BY ts DESC", ts, n / 2), "older" => part("< ? ORDER BY ts DESC", ts, n), _ => Vec::new() };
        all.reverse();
        match way { "around" => all.extend(part(">= ? ORDER BY ts ASC", ts, n - all.len() as i64)), "newer" => all.extend(part("> ? ORDER BY ts ASC", ts, n)), _ => {} }
        Some(self.shown(all))
    }

    /// Those deleted since, from a stretch of it: the platform has them no longer.
    pub fn deleted(&self, from: f64, to: f64) -> Vec<Value> { self.shown(self.some(&db::open(self.p), "AND ts >= ? AND ts <= ? AND deleted IS NOT NULL ORDER BY ts ASC", params![self.account, self.with, from, to])) }
}

/// The newest messages that are looked for, whoever they are with, each with who that is.
pub fn search_all(p: &Paths, account: i64, q: &Search, most: usize) -> Vec<Value> {
    let words = q.folded();
    let mut out = Vec::new();
    if words.is_empty() && q.has.is_empty() { return out }
    db::open(p).each(&format!("SELECT rowid FROM chat_log WHERE account = ? ORDER BY ts DESC LIMIT {FAR}"), [account], &format!("SELECT uid, {COLUMNS} FROM chat_log WHERE rowid = ?"), |r| {
        let k = kept(r, 1)?;
        if q.could(&words, &k) {
            let m = k.message();
            if q.matches(&words, &m) > 0 {
                let mut m = at_home(p, m);
                m["uid"] = db::text(r, 0)?.into();
                out.push(m);
            }
        }
        Ok(out.len() < most)
    });
    out
}

/// A chat to keep as a file: a line for each message, with when, who, what, and what came with it.
pub fn as_text(all: &[Value], me: &str, them: &str) -> String {
    let mut out = String::new();
    for m in all {
        let when = clock::local(m["ts"].as_f64().unwrap_or(0.0).floor() as i64).format("%Y-%m-%d %H:%M");
        let name = py::text_or_empty(&m["author"]["name"]);
        let who = if m["mine"] == true { me } else if name.is_empty() { them } else { &name };
        let said = m["text"].as_str().unwrap_or("").trim();
        let mut parts = vec![said.to_string()];
        parts.extend(list(m, "attachments").map(|a| format!("[{}: {}]", attached(a), if py::truthy(&a["name"]) { py::text(&a["name"]) } else { "file".into() })));
        parts.extend(list(m, "stickers").map(|s| format!("[sticker: {}]", py::text_or_empty(&s["name"]))));
        parts.extend(list(m, "embeds").filter(|e| py::truthy(&e["url"])).map(|e| py::text(&e["url"])).filter(|u| !said.contains(u.as_str())));
        parts.retain(|p| !p.is_empty());
        let note = if py::truthy(&m["deleted"]) { " (deleted)" } else if py::truthy(&m["edited"]) { " (edited)" } else { "" };
        out.push_str(&format!("[{when}] {who}: {}{note}\n", parts.join(" ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_word() {
        for (a, b) in [("Café", "cafe"), ("STRASSE", "straße"), ("ΣΊΣΥΦΟΣ", "σισυφος"), ("ﬁn", "FIN"), ("Ⅷ", "viii"), ("İstanbul", "istanbul"), ("Ёлка", "елка"), ("ｆｕｌｌ", "full"), ("already", "already"), ("🙂É", "🙂e")] { assert_eq!(fold(a), fold(b), "{a} {b}") }
        assert_ne!(fold("ø"), fold("o"));
    }
    #[test]
    fn addresses_in_a_text() {
        let of = |t: &'static str| links(t).collect::<Vec<_>>();
        assert_eq!(of("see https://a.b/c?d=1. and (HTTP://X.y) or <http://z>!"), ["https://a.b/c?d=1.", "HTTP://X.y", "http://z"]);
        assert_eq!(of("xhttps://a ://b http:// c ftp://d https://é\u{a0}f"), ["https://a", "https://é"]);
        assert!(of("nothing: //here").is_empty());
    }
    #[test]
    fn what_came_with_it() {
        let of = |t: &str, n: &str| attached(&json!({ "type": t, "name": n }));
        assert_eq!([of("image/png", ""), of("", "A.JPEG?x=1"), of("", "clip.MOV"), of("audio/ogg", "v"), of("", "plan.pdf"), attached(&json!({ "url": "https://x/y.webp?z" }))], ["image", "image", "video", "sound", "file", "image"]);
    }
}
