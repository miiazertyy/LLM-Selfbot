//! A Spotlight (app/utils/videowatch.py): its page is public, says what it is and where its video is.
use super::{Eyes, REACT, Read, clip, count, links, long, meta};
use crate::{html, online::page::Visit, py, videos, watching::{self, VIDEOS, seen_or_heard}};
use regex_lite::Regex;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{sync::LazyLock, time::Duration};

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(LINK, r"(?i)https?://(?:www\.)?snapchat\.com/(?:spotlight/[\w-]{8,}|t/[\w-]{4,})|https?://(?:t|story)\.snapchat\.com/(?:spotlight/)?[\w-]{4,}");
re!(ID, r"/spotlight/([\w-]{8,120})");
re!(WHO, r"\s*\(@([\w.-]+)\)\s*");
re!(MANY, r"([\d.,]+)\s*([KkMm]?)\s+(likes|comment|share)");

/// What its page says of it: nothing for one that was removed.
fn facts(page: &str, url: &str) -> Option<Value> {
    let title = meta(page, "title");
    let video = ["video", "video:url", "video:secure_url"].iter().map(|k| meta(page, k)).find(|v| !v.is_empty()).unwrap_or_default();
    if title.is_empty() && video.is_empty() { return None }
    // "12K likes, 40 comments | What it is called | Zoé (@zoe) | ..."
    let parts: Vec<&str> = title.split('|').map(str::trim).collect();
    let numbers = parts.first().filter(|p| p.contains(|c: char| c.is_ascii_digit())).copied().unwrap_or("");
    let n = |of: &str| MANY.captures_iter(numbers).find(|m| &m[3] == of).and_then(|m| Some((m[1].replace(',', "").parse::<f64>().ok()? * match &m[2] { "K" | "k" => 1e3, "M" | "m" => 1e6, _ => 1.0 }) as i64)).unwrap_or(0);
    let by = parts.iter().find(|p| WHO.is_match(p)).copied().unwrap_or("");
    let words = parts.iter().skip(usize::from(!numbers.is_empty())).find(|p| !p.is_empty() && **p != by && !p.to_lowercase().split(|c: char| !c.is_alphanumeric()).next().is_some_and(|w| w == "date")).copied().unwrap_or("");
    let mut own = String::new();
    html::read(page, |b| if let html::Bit::Open(tag, with) = b && tag == "link" && own.is_empty() && html::of(&with, "rel") == "canonical" { own = html::of(&with, "href").into() });
    let at = if own.is_empty() { url.to_string() } else { own };
    Some(json!({
        "id": ID.captures(&at).or_else(|| ID.captures(url)).map(|m| m[1].to_string()).unwrap_or_default(), "url": at, "kind": "spotlight", "title": words,
        "creator": WHO.captures(by).map(|m| m[1].to_string()).unwrap_or_default(), "name": WHO.replace_all(by, "").trim(), "likes": n("likes"), "comments": n("comment"), "shares": n("share"),
        "about": meta(page, "description"), "video": if video.starts_with("https://") { video } else { String::new() }, "seen": "", "said": "", "duration": 0,
    }))
}

fn key(id: &str) -> String { py::cut(&format!("spot_{id}"), 140).into() }

/// One, watched. Only what its page says when the video won't come, and nothing when not even that.
pub async fn watch(eyes: &Eyes<'_>, url: &str) -> Option<Value> {
    let set = watching::set(eyes.cfg)?;
    if let Some(had) = ID.captures(url).and_then(|m| VIDEOS.had(&eyes.ai.paths, &key(&m[1]))) { return Some(had) }
    let mut visit = Visit::default();
    let (at, page) = visit.get(url, &[], 8 << 20, Duration::from_secs(20)).await?;
    let facts = facts(&String::from_utf8_lossy(&page), &at)?;
    drop(page);
    let under = match facts["id"].as_str() { Some(id) if !id.is_empty() => key(id), _ => Sha1::digest(url).iter().map(|b| format!("{b:02x}")).collect() };
    let work = async {
        let mut w = facts.clone();
        if videos::tools(&eyes.ai.paths).is_ok() && let Some((_, body)) = visit.get(facts["video"].as_str().filter(|v| !v.is_empty()).unwrap_or(""), &[], watching::MOST as usize, Duration::from_secs(30)).await && let Some((sheet, sound, secs)) = eyes.video(set, body, "mp4").await {
            eyes.made_of(&mut w, Some(sheet), sound, false).await;
            w["duration"] = py::rounded(secs, 1).into();
        }
        Some(w)
    };
    Some(VIDEOS.once(&eyes.ai.paths, &under, eyes.say, |_| "a video".into(), work).await.unwrap_or(facts))
}

fn summary(w: &Value) -> String {
    let of = |k: &str| py::text_or_empty(&w[k]);
    let by = [Some(of("creator")).filter(|c| !c.is_empty()).map(|c| format!("@{c}")), Some(of("name")).filter(|n| !n.is_empty()).map(|n| format!("({})", clip(&n, 40)))].into_iter().flatten().collect::<Vec<_>>().join(" ");
    let mut out = format!("[{} the Spotlight they shared", if seen_or_heard(w) { "You watched" } else { "About" });
    if !by.is_empty() { out += &format!(": by {by}") }
    for b in [long(&w["duration"])].into_iter().chain(["likes", "comments", "shares"].iter().filter(|k| py::truthy(&w[**k])).map(|k| format!("{} {k}", count(py::int(&w[*k]).unwrap_or(0))))).filter(|b| !b.is_empty()) { out += &format!(", {b}") }
    out += ".";
    if !of("title").is_empty() { out += &format!(" It is called \"{}\".", clip(&of("title"), 120)) }
    if of("seen").is_empty() { if !of("about").is_empty() { out += &format!(" Snapchat says of it: {}", clip(&of("about"), 220)) } } else { out += &format!(" What happens in it: {}.", of("seen").trim_end_matches('.')) }
    if !of("said").is_empty() { out += &format!(" What is said in it: \"{}\".", clip(&of("said"), 300)) }
    out + if seen_or_heard(w) { REACT } else { "" } + "]"
}

pub(super) async fn read(eyes: &Eyes<'_>, text: &str, out: &mut Read) {
    if eyes.f.hurry { return }
    for url in links(&LINK, text, 2) { if let Some(w) = watch(eyes, &url).await { out.watched |= seen_or_heard(&w); out.add(summary(&w), &Value::Null) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_a_page_says() {
        let page = r#"<head><meta property="og:title" content="1.2K likes, 40 comments, 3 shares | My cat | Zoé (@zoe.b) | Date 1/2/26"><meta property="og:video" content="https://v.example/1"><meta property="og:description" content="A cat."><link rel="canonical" href="https://www.snapchat.com/spotlight/W7_abcdefgh"></head>"#;
        let w = facts(page, "https://t.snapchat.com/abcd").unwrap();
        for (k, v) in [("id", json!("W7_abcdefgh")), ("title", json!("My cat")), ("creator", json!("zoe.b")), ("name", json!("Zoé")), ("likes", json!(1200)), ("comments", json!(40)), ("shares", json!(3)), ("video", json!("https://v.example/1"))] { assert_eq!(w[k], v, "{k}") }
        assert_eq!(summary(&w), "[About the Spotlight they shared: by @zoe.b (Zoé), 1200 likes, 40 comments, 3 shares. It is called \"My cat\". Snapchat says of it: A cat.]");
        assert!(facts("<html>", "").is_none());
    }
    #[test]
    fn links_to_one() { assert_eq!(links(&LINK, "https://www.snapchat.com/spotlight/W7_abcdefgh?x=1 https://t.snapchat.com/abcd. https://www.snapchat.com/add/zoe", 3), ["https://www.snapchat.com/spotlight/W7_abcdefgh", "https://t.snapchat.com/abcd"]) }
}
