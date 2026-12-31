//! A TikTok (app/utils/tiktokwatch.py, tiktoklinks.py). Its page says whose it is, its caption, its sound and how it is doing, and where
//! the video is: frames from across it go to the model that sees, and what is said in it is written down. A photo post is looked at photo by
//! photo. When it won't open, TikTok's own oEmbed still says whose it is and what it is called, and has its cover.
use super::{Eyes, REACT, Read, ago, bare, clip, links, long, number, numbers, told, who};
use crate::{clock, gallery::{away, lock}, http, online::page::Visit, paths::Paths, py, reply::{Answer, no}, videos, watching::{Set, Shelf, on, seen_or_heard}};
use futures_util::future::join_all;
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::{LazyLock, Mutex}, time::Duration};

pub static SHELF: LazyLock<Shelf> = LazyLock::new(|| Shelf::new("tiktok_watched", 500, 75));
/// In full, and the short ones the app shares.
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://(?:(?:www|m)\.)?tiktok\.com/@[\w.]+/(?:video|photo)/\d+\S*|https?://(?:vm|vt)\.tiktok\.com/\w+/?|https?://(?:www\.)?tiktok\.com/t/\w+/?").unwrap());
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)tiktok\.com/@[\w.]+/(?:video|photo)/(\d{6,25})").unwrap());
/// Which video a short link leads to, once that is known.
static SHORT: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

const VIDEO: usize = 40_000_000;
const PHOTO: usize = 8_000_000;
const SOUND: usize = 12_000_000;
const THEIRS: [(&str, &str); 1] = [("referer", "https://www.tiktok.com/")];

/// Its number, when the link says it or it was followed before.
pub fn id(url: &str) -> Option<String> { ID.captures(url).map(|m| m[1].to_string()).or_else(|| lock(&SHORT).get(url.trim()).cloned()) }

/// The post on a page: nothing when TikTok shows a check there instead, or the post is private or gone.
fn on_page(page: &str) -> Option<Value> {
    let from = page.find("id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\"")?;
    let from = from + page[from..].find('>')? + 1;
    let all: Value = serde_json::from_str(&page[from..from + page[from..].find("</script>")?]).ok()?;
    let all = all["__DEFAULT_SCOPE__"].as_object()?;
    ["webapp.video-detail", "webapp.photo-detail"].into_iter().filter_map(|k| all.get(k)).chain(all.values()).map(|v| &v["itemInfo"]["itemStruct"]).find(|i| py::truthy(&i["id"])).cloned()
}

fn https(all: &Value) -> impl Iterator<Item = String> + '_ { all.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|u| u.starts_with("https://")).map(String::from) }
fn urls(of: &Value) -> &Value { ["urlList", "UrlList", "url_list"].iter().map(|k| &of[*k]).find(|v| py::truthy(v)).unwrap_or(&Value::Null) }
fn images(post: &Value) -> impl Iterator<Item = &Value> { post["imagePost"]["images"].as_array().into_iter().flatten().filter(|i| i.is_object()) }

/// What it is, before anyone has watched it.
fn facts(post: &Value, url: &str) -> Value {
    let (author, music, video, more) = (&post["author"], &post["music"], &post["video"], &post["statsV2"]);
    let (who, id) = (py::text_or_empty(&author["uniqueId"]), py::text_or_empty(&post["id"]));
    let kind = if py::truthy(&post["imagePost"]["images"]) { "photo" } else { "video" };
    let cover = [&video["cover"], &video["originCover"]].into_iter().find(|c| py::truthy(c)).map(py::text)
        .or_else(|| https(urls(&post["imagePost"]["cover"]["imageURL"])).next()).or_else(|| https(urls(&images(post).next()?["imageURL"])).next()).filter(|c| c.starts_with("https://")).unwrap_or_default();
    let n = |k: &str| number(&[&post["stats"][k], &more[k]]);
    json!({
        "id": id, "url": if who.is_empty() || id.is_empty() { url.into() } else { format!("https://www.tiktok.com/@{who}/{kind}/{id}") }, "kind": kind,
        "author": who, "name": py::text_or_empty(&author["nickname"]), "verified": py::truthy(&author["verified"]), "caption": py::one_spaced(&py::text_or_empty(&post["desc"])),
        "music": py::text_or_empty(&music["title"]), "music_by": py::text_or_empty(&music["authorName"]),
        "views": n("playCount"), "likes": n("diggCount"), "comments": n("commentCount"), "shares": n("shareCount"), "saves": n("collectCount"),
        "duration": if kind == "video" { number(&[&video["duration"]]) } else { 0 }, "photos": images(post).count(), "created": number(&[&post["createTime"]]), "cover": cover, "seen": "", "said": "",
    })
}

fn small_first(mut all: Vec<(i64, String)>) -> Vec<String> { all.sort_by_key(|(size, _)| if *size == 0 { 1_000_000_000 } else { *size }); all.into_iter().map(|(_, u)| u).collect() }

/// Where the video is, the smallest first: frames for a model need no more.
fn videos_of(post: &Value) -> Vec<String> {
    let video = &post["video"];
    let sized = video["bitrateInfo"].as_array().into_iter().flatten().filter(|b| number(&[&b["PlayAddr"]["DataSize"]]) <= VIDEO as i64)
        .flat_map(|b| https(urls(&b["PlayAddr"])).map(|u| (number(&[&b["Bitrate"]]), u))).collect();
    let mut all = small_first(sized);
    for k in ["playAddr", "downloadAddr"] { if let Some(u) = video[k].as_str().filter(|u| u.starts_with("https://") && !all.iter().any(|a| a == u)) { all.push(u.into()) } }
    all
}

/// Where its sound is: the smallest videos carry none, it is a stream of its own beside them.
fn sounds_of(post: &Value) -> Vec<String> {
    small_first(post["video"]["bitrateAudioInfo"].as_array().into_iter().flatten().flat_map(|a| {
        let (all, size) = (&a["UrlList"], number(&[&a["Bitrate"]]));
        let all: Value = if all.is_object() { ["MainUrl", "BackupUrl", "FallbackUrl"].iter().map(|k| all[*k].clone()).collect() } else { all.clone() };
        https(&all).map(|u| (size, u)).collect::<Vec<_>>()
    }).collect())
}

fn photos_of(post: &Value) -> Vec<Vec<String>> {
    images(post).take(4).map(|i| https(urls(if py::truthy(&i["imageURL"]) { &i["imageURL"] } else { &i["displayImage"] })).collect()).filter(|u: &Vec<_>| !u.is_empty()).collect()
}

async fn opened(eyes: &Eyes<'_>, url: &str) -> Option<Value> {
    let (mut visit, set) = (Visit::default(), Set::of(eyes.cfg));
    let (at, page) = visit.get(url, &[], 8 << 20, Duration::from_secs(20)).await?;
    let post = on_page(&String::from_utf8_lossy(&page))?;
    drop(page);
    let mut w = facts(&post, &at);
    let number = w["id"].as_str().filter(|i| !i.is_empty())?.to_string();
    if !ID.is_match(url) {
        { let mut short = lock(&SHORT); if short.len() > 300 { short.clear() } short.insert(url.into(), number.clone()); }
        if let Some(had) = SHELF.had(&eyes.ai.paths, &number) { return Some(had) }
    }
    let (mut sheet, mut sound) = (None, None);
    if w["kind"] == "photo" {
        let mut all = Vec::new();
        for one in photos_of(&post) { all.extend(visit.first(&one, &THEIRS, PHOTO).await) }
        sheet = Eyes::photos(all).await;
    } else if videos::tools(&eyes.ai.paths).is_ok() && let Some(body) = visit.first(&videos_of(&post), &THEIRS, VIDEO).await {
        if let Some((s, heard, _)) = eyes.video(set, body, "mp4").await { (sheet, sound) = (Some(s), heard) }
        if set.listen && sound.is_none() && let Some(body) = visit.first(&sounds_of(&post), &THEIRS, SOUND).await {
            let p = eyes.ai.paths.clone();
            sound = tokio::task::spawn_blocking(move || {
                let aside = videos::Aside::new(&p, "m4a").ok()?;
                std::fs::write(&aside.0, body).ok()?;
                videos::sound(&p, &aside.0, set.most.min(90.0) as u32)
            }).await.ok()?;
        }
    }
    let photos = w["kind"] == "photo";
    eyes.made_of(&mut w, sheet, sound, photos).await;
    Some(w)
}

/// One TikTok, watched. Only what it is when it could be read and not watched, and nothing when not even that.
pub async fn watch(eyes: &Eyes<'_>, url: &str) -> Option<Value> {
    let url = url.trim();
    if url.is_empty() || !on(eyes.cfg, "tiktok.watch.enabled") { return None }
    SHELF.once(&eyes.ai.paths, &id(url).unwrap_or(url.into()), eyes.say, |w| format!("@{}'s TikTok", py::text(&w["author"])), opened(eyes, url)).await
}

/// One note for the model on a TikTok. `lead`: what it is to them. `react`: it was just sent, and is to be reacted to.
pub fn summary(w: &Value, lead: &str, react: bool) -> String {
    let (photo, seen) = (w["kind"] == "photo", seen_or_heard(w));
    let mut bits = Vec::new();
    if py::truthy(&w["created"]) { bits.push(format!("posted {}", ago(number(&[&w["created"]])))) }
    if photo && py::truthy(&w["photos"]) { let n = number(&[&w["photos"]]); bits.push(format!("{n} photo{}", if n == 1 { "" } else { "s" })) } else { bits.push(long(&w["duration"])) }
    bits.extend(numbers(w, &["views", "likes", "comments"]));
    let verb = match (seen, photo) { (false, _) => "About", (_, true) => "You looked at", _ => "You watched" };
    let mut out = format!("[{verb} {lead}{}: by {}", if photo { " (a photo post)" } else { "" }, who(w));
    for b in bits.iter().filter(|b| !b.is_empty()) { out += &format!(", {b}") }
    out += ".";
    let of = |k: &str| py::text_or_empty(&w[k]);
    if !of("caption").is_empty() { out += &format!(" Caption: \"{}\".", clip(&of("caption"), 220)) }
    if !of("music").is_empty() {
        let music = clip(&of("music"), 60);
        out += &if photo { format!(" Song: \"{music}\".") } else { format!(" Sound: \"{music}\"{}.", Some(of("music_by")).filter(|b| !b.is_empty()).map(|b| format!(" by {b}")).unwrap_or_default()) }
    }
    out += &told(w, if photo { "What is in the photos" } else { "What happens in it" });
    out + if seen && react { REACT } else { "" } + "]"
}

/// What TikTok tells anyone of a link: kept six hours, so that one sent twice is asked about once.
async fn embed(url: &str) -> Value {
    static ALL: LazyLock<Mutex<HashMap<String, (f64, Value)>>> = LazyLock::new(Mutex::default);
    if let Some((_, had)) = lock(&ALL).get(url).filter(|(at, _)| clock::now() - at < 6.0 * 3600.0) { return had.clone() }
    let browser: Vec<(String, String)> = vec![("user-agent".into(), crate::online::page::BROWSER.into())];
    let got = http::ask(&format!("https://www.tiktok.com/oembed?url={}", py::quote(url, "")), &browser, None, Duration::from_secs(6)).await.ok().filter(|a| a.status == 200).and_then(|a| a.json().ok());
    let got = match got { Some(Value::Object(o)) => o, _ => Map::new() };
    let mut all = lock(&ALL);
    if all.len() >= 300 { all.clear() }
    all.insert(url.into(), (clock::now(), got.clone().into()));
    got.into()
}

/// The same in a line.
fn named(e: &Value) -> String {
    let who = ["author_unique_id", "author_name"].iter().map(|k| py::text_or_empty(&e[*k])).find(|w| !w.is_empty()).unwrap_or_default();
    let title = py::one_spaced(&py::text_or_empty(&e["title"]));
    let title = if title.chars().count() > 220 { format!("{}...", py::cut(&title, 217).trim_end()) } else { title };
    match (who.is_empty(), title.is_empty()) {
        (false, false) => format!("[The TikTok they shared is by @{who}, captioned: \"{title}\"]"),
        (false, true) => format!("[The TikTok they shared is by @{who}]"),
        (true, false) => format!("[The TikTok they shared is captioned: \"{title}\"]"),
        _ => String::new(),
    }
}

/// What one in a chat is, for its card there, and what was made of it when it was watched.
pub async fn card(p: &Paths, text: &str) -> Answer {
    let Some(url) = links(&LINK, text, 1).pop().filter(|u| *u == bare(text)) else { return no(400, "not a TikTok link") };
    let e = embed(&url).await;
    let said = |k: &str| py::text_or_empty(&e[k]);
    if !e.as_object().is_some_and(|e| !e.is_empty()) { return no(404, "TikTok did not say") }
    let (id, p) = (id(&url).unwrap_or_else(|| said("embed_product_id")), p.clone());
    let w = away(move || Ok(SHELF.had(&p, &id).unwrap_or_default())).await?;
    let cover = Some(said("thumbnail_url")).filter(|c| c.starts_with("https://")).unwrap_or_default();
    Ok(json!({ "url": url, "title": said("title"), "author": said("author_unique_id"), "author_name": said("author_name"), "cover": cover, "seen": py::text_or_empty(&w["seen"]), "said": py::text_or_empty(&w["said"]) }).into())
}

pub(super) async fn read(eyes: &Eyes<'_>, text: &str, out: &mut Read) {
    let all = links(&LINK, text, 3);
    // Two of them at most, side by side.
    let watched = if eyes.f.hurry { Vec::new() } else { join_all(all.iter().take(2).map(|u| watch(eyes, u))).await };
    for (i, url) in all.iter().enumerate() {
        match watched.get(i).and_then(Option::as_ref) {
            Some(w) => { let seen = seen_or_heard(w); out.watched |= seen; out.add(summary(w, "the TikTok they shared", true), if seen { &Value::Null } else { &w["cover"] }) }
            None => { let e = embed(url).await; out.add(named(&e), &e["thumbnail_url"]) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_to_one() {
        let text = "look https://www.tiktok.com/@zoe.b/video/7412345678901234567?is_from=1! and https://vm.tiktok.com/ZMabc12/ and https://vm.tiktok.com/ZMabc12/ https://tiktok.com/@zoe https://www.tiktok.com/t/ZTx/";
        assert_eq!(links(&LINK, text, 3), ["https://www.tiktok.com/@zoe.b/video/7412345678901234567?is_from=1", "https://vm.tiktok.com/ZMabc12/", "https://www.tiktok.com/t/ZTx/"]);
        assert_eq!(id("https://m.tiktok.com/@a/photo/7412345678901234567").as_deref(), Some("7412345678901234567"));
        assert_eq!(id("https://vm.tiktok.com/ZMnever/"), None);
    }
    #[test]
    fn what_a_page_says() {
        let post = json!({ "id": "7412345678901234567", "desc": "my  cat\n#cat", "createTime": "1700000000", "author": { "uniqueId": "zoe", "nickname": "Zoé B" }, "music": { "title": "original sound", "authorName": "zoe" }, "stats": { "playCount": 0, "diggCount": 1200 }, "statsV2": { "playCount": "458300" },
            "video": { "duration": 14, "cover": "https://p.example/c.jpg", "playAddr": "https://v.example/full", "bitrateInfo": [{ "Bitrate": 900, "PlayAddr": { "DataSize": 5, "UrlList": ["https://v.example/big"] } }, { "Bitrate": 300, "PlayAddr": { "DataSize": "9", "UrlList": ["http://v.example/no", "https://v.example/small"] } }, { "Bitrate": 1, "PlayAddr": { "DataSize": 50_000_000, "UrlList": ["https://v.example/huge"] } }],
                "bitrateAudioInfo": [{ "Bitrate": 2, "UrlList": { "MainUrl": "https://a.example/2" } }, { "Bitrate": 1, "UrlList": { "MainUrl": "", "BackupUrl": "https://a.example/1" } }] } });
        let page = format!("<html><script id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\" type=\"application/json\">{}</script>", json!({ "__DEFAULT_SCOPE__": { "a": 1, "webapp.video-detail": { "itemInfo": { "itemStruct": post } } } }));
        assert_eq!(on_page(&page).as_ref(), Some(&post));
        assert!(on_page("<html>").is_none() && on_page("<script id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\">{}</script>").is_none());
        assert_eq!(videos_of(&post), ["https://v.example/small", "https://v.example/big", "https://v.example/full"]);
        assert_eq!(sounds_of(&post), ["https://a.example/1", "https://a.example/2"]);
        let w = facts(&post, "x");
        assert_eq!((w["url"].as_str(), w["views"].as_i64(), w["caption"].as_str(), w["kind"].as_str()), (Some("https://www.tiktok.com/@zoe/video/7412345678901234567"), Some(458300), Some("my cat #cat"), Some("video")));
    }
    #[test]
    fn a_note_on_one() {
        let w = json!({ "id": "1", "kind": "video", "author": "zoe", "name": "Zoé", "caption": "my cat", "music": "hop", "music_by": "Lou", "views": 458300, "likes": 0, "duration": 14, "seen": "A cat jumps.", "said": "oh no" });
        assert_eq!(summary(&w, "the TikTok they shared", true), "[You watched the TikTok they shared: by @zoe (Zoé), 14 seconds long, 458.3K views. Caption: \"my cat\". Sound: \"hop\" by Lou. What happens in it: A cat jumps. What is said in it: \"oh no\". React to it like someone who just watched it; do not describe it back to them.]");
        let w = json!({ "kind": "photo", "author": "", "photos": 1, "music": "hop" });
        assert_eq!(summary(&w, "it", false), "[About it (a photo post): by someone, 1 photo. Song: \"hop\".]");
        assert_eq!(named(&json!({ "author_name": "Zoé", "title": "" })), "[The TikTok they shared is by @Zoé]");
    }
}
