//! TikToks, Instagram's posts, reels and stories, and Snapchat's Spotlights that somebody sends a link of, watched before they are
//! answered (enrich_links() in app/utils/videowatch.py). What was seen goes along with the message in a note, so that the reply is
//! to the video and it stays in the conversation. Every platform comes here.
use crate::{ai::{Ai, For}, captions, clock, html, py, videos, watching::{self, Set, heard, seen}};
use regex_lite::Regex;
use serde_json::Value;
use std::path::Path;
use tokio::task::spawn_blocking;

pub mod instagram;
pub mod known;
pub mod spotlight;
pub mod tiktok;

/// Whoever is watching: who it is for, the settings, and where the log goes. `first`: the Instagram account to ask first, when one
/// has to be signed in.
#[derive(Clone, Copy)]
pub struct Eyes<'a> { pub ai: &'a Ai, pub f: &'a For<'a>, pub cfg: &'a Value, pub say: &'a (dyn Fn(&str) + Sync), pub first: u32 }

/// What came of the links in a message.
#[derive(Default)]
pub struct Read { pub notes: Vec<String>, /** A picture to look at, where nothing could be watched. */ pub cover: Option<String>, pub watched: bool }

impl Read {
    fn add(&mut self, note: String, cover: &Value) {
        if !note.is_empty() { self.notes.push(note) }
        if self.cover.is_none() { self.cover = cover.as_str().filter(|c| c.starts_with("https://")).map(String::from) }
    }
}

impl Eyes<'_> {
    /// Everything in a message that can be watched. In a hurry nothing is, and its page says what it is.
    pub async fn read(&self, text: &str) -> Read {
        let mut all = Read::default();
        if text.contains("tiktok.com") { tiktok::read(self, text, &mut all).await }
        if text.contains("instagram.com") { instagram::read(self, text, &mut all).await }
        if text.contains("snapchat.com") { spotlight::read(self, text, &mut all).await }
        all
    }

    /// A video's file on this computer for as long as it takes: what is in it, what is said in it, and how long it is.
    async fn video(&self, set: Set, body: Vec<u8>, ending: &'static str) -> Option<(Vec<u8>, Option<Vec<u8>>, f64)> {
        let p = self.ai.paths.clone();
        spawn_blocking(move || {
            let aside = videos::Aside::new(&p, ending).ok()?;
            std::fs::write(&aside.0, body).ok()?;
            videos::shown(&p, &aside.0, set.most, set.listen).ok()
        }).await.ok()?
    }
    /// The same for one that is there already.
    async fn file(&self, set: Set, at: &Path) -> Option<(Vec<u8>, Option<Vec<u8>>, f64)> {
        let (p, at) = (self.ai.paths.clone(), at.to_path_buf());
        spawn_blocking(move || videos::shown(&p, &at, set.most, set.listen).ok()).await.ok()?
    }
    async fn photos(all: Vec<Vec<u8>>) -> Option<Vec<u8>> { spawn_blocking(move || videos::frames(&all)).await.ok()? }

    /// Writes down what is said in it, and then what is seen.
    async fn made_of(&self, w: &mut Value, sheet: Option<Vec<u8>>, sound: Option<Vec<u8>>, photos: bool) {
        let said = match sound { Some(s) => heard(self.ai, self.f, s).await, None => String::new() };
        if let Some(sheet) = sheet { w["seen"] = if photos { watching::in_words(self.ai, self.f, captions::PHOTOS, &sheet).await } else { seen(self.ai, self.f, &said, &sheet).await }.into() }
        w["said"] = said.into();
    }
}

/// A link without what a sentence puts behind it.
fn bare(url: &str) -> &str { url.trim().trim_end_matches(['.', ',', ')', ';', '!', '?', '"', '\'']) }

/// The links of one kind in a message, each once. `most` of them.
fn links(of: &Regex, text: &str, most: usize) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for m in of.find_iter(text) {
        let url = bare(m.as_str());
        if !all.iter().any(|a| a == url) { all.push(url.into()) }
    }
    all.truncate(most);
    all
}

/// Up to so many letters, cut between two words.
pub fn clip(text: &str, n: usize) -> String {
    let s = py::one_spaced(text);
    if s.chars().count() <= n { return s }
    let cut = py::cut(&s, n - 3);
    format!("{}...", cut.rsplit_once(' ').map_or(cut, |(a, _)| a))
}

/// 2567 as it is, 458300 as 458.3K, 1250000 as 1.2M: cut and not rounded up, as they show it themselves.
pub fn count(n: i64) -> String {
    for (unit, size) in [("B", 1_000_000_000), ("M", 1_000_000), ("K", 1000)] {
        if n >= size.max(10_000) {
            let (whole, tenth) = (n / size, n / (size / 10) % 10);
            return if tenth > 0 { format!("{whole}.{tenth}{unit}") } else { format!("{whole}{unit}") }
        }
    }
    n.to_string()
}

/// How long ago, as a person says it.
fn ago(at: i64) -> String {
    let secs = (clock::now() - at as f64).max(0.0) as i64;
    let (hours, days) = (secs / 3600, secs / 86400);
    match (hours, days) {
        (0, _) => "within the hour".into(),
        (_, 0) => format!("{hours} hour{} ago", if hours == 1 { "" } else { "s" }),
        (_, 1) => "yesterday".into(),
        (_, 2..14) => format!("{days} days ago"),
        (_, 14..60) => format!("{} weeks ago", days / 7),
        (_, 60..730) => format!("{} months ago", days / 30),
        _ => format!("{} years ago", days / 365),
    }
}

/// How long it is, in words. "" when that isn't known.
fn long(secs: &Value) -> String {
    match py::float(secs).unwrap_or(0.0) as i64 { ..=0 => String::new(), n @ 1..90 => format!("{n} seconds long"), n => format!("{} minutes long", (n as f64 / 60.0).round_ties_even()) }
}

/// The first of these that is a number and not none at all. Instagram says -1 of likes that are hidden.
fn number(all: &[&Value]) -> i64 { all.iter().filter_map(|v| py::int(v)).find(|n| *n > 0).unwrap_or(0) }

/// What a page says of itself for others to show ("og:title").
fn meta(page: &str, name: &str) -> String {
    let (of, mut found) = (format!("og:{name}"), String::new());
    html::read(page, |b| if let html::Bit::Open(tag, with) = b && tag == "meta" && found.is_empty() && html::of(&with, "property") == of { found = html::of(&with, "content").trim().into() });
    found
}

/// Who somebody is: @name, and what they call themselves where that says more.
fn who(w: &Value) -> String {
    let (author, name) = (py::text_or_empty(&w["author"]), py::text_or_empty(&w["name"]));
    let mut who = if author.is_empty() { "someone".into() } else { format!("@{author}") };
    if !name.is_empty() && name.to_lowercase() != author.to_lowercase() { who += &format!(" ({})", clip(&name, 40)) }
    who
}

/// How it is doing.
fn numbers(w: &Value, of: &[&str]) -> Vec<String> { of.iter().filter(|k| py::truthy(&w[**k])).map(|k| format!("{} {k}", count(py::int(&w[*k]).unwrap_or(0)))).collect() }

const REACT: &str = " React to it like someone who just watched it; do not describe it back to them.";

/// What was seen and heard, for a note.
fn told(w: &Value, seen_as: &str) -> String {
    let (seen, said) = (py::text_or_empty(&w["seen"]), py::text_or_empty(&w["said"]));
    let seen = if seen.is_empty() { seen } else { format!(" {seen_as}: {}.", seen.trim_end_matches('.')) };
    seen + &if said.is_empty() { said } else { format!(" What is said in it: \"{}\".", clip(&said, 300)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn as_they_write_numbers() {
        for (n, s) in [(0, "0"), (2567, "2567"), (9999, "9999"), (10_000, "10K"), (458_300, "458.3K"), (999_999, "999.9K"), (1_250_000, "1.2M"), (12_000_000, "12M"), (3_000_000_000, "3B")] { assert_eq!(count(n), s) }
    }
    #[test]
    fn cut_between_words() {
        assert_eq!(clip("one  two\nthree", 20), "one two three");
        assert_eq!(clip("one two three four", 12), "one two...");
        assert_eq!(clip("onetwothreefour", 10), "onetwot...");
    }
    #[test]
    fn a_page_of_itself() {
        let p = r#"<head><meta property="og:title" content="a &amp; b "><meta content='x"y' data-a="1" property="og:image"></head>"#;
        assert_eq!((meta(p, "title"), meta(p, "image"), meta(p, "video")), ("a & b".into(), "x\"y".into(), String::new()));
    }
}
