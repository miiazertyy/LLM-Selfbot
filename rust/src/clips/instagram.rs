//! An Instagram post, reel or story (app/utils/instagramwatch.py, instagramlinks.py). Every public one has an embed page that anyone can
//! read: whose it is, its caption, its pictures, and sometimes the video itself. A story has none, and Instagram hides much of the rest
//! from who isn't signed in: then an Instagram account that runs opens it in its own browser and saves it for as long as it takes to
//! look at it. With none running the caption and the picture are all there is, and the note says so.
use super::{Eyes, REACT, Read, ago, bare, clip, links, long, meta, number, numbers, told, who};
use crate::{accounts, bridge, gallery::away, html, ipc, online::page::Visit, paths::Paths, py, reply::{Answer, no}, videos, watching::{Set, Shelf, on, seen_or_heard}};
use futures_util::future::join_all;
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}, sync::LazyLock, time::Duration};

pub static SHELF: LazyLock<Shelf> = LazyLock::new(|| Shelf::new("instagram_watched", 500, 90));
macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(LINK, r"(?i)https?://(?:(?:www|m)\.)?instagram\.com/(?:[A-Za-z0-9._]{1,30}/)?(?:p|reel|reels|tv)/[A-Za-z0-9_-]{5,24}/?(?:\?\S*)?|https?://(?:(?:www|m)\.)?instagram\.com/share/(?:p/|reel/)?[A-Za-z0-9_-]{5,40}/?|https?://(?:(?:www|m)\.)?instagram\.com/stories/[A-Za-z0-9._]{1,30}/\d{6,25}/?(?:\?\S*)?");
re!(CODE, r"(?i)instagram\.com/(?:[A-Za-z0-9._]{1,30}/)?(p|reel|reels|tv)/([A-Za-z0-9_-]{5,24})");
re!(STORY, r"(?i)instagram\.com/stories/([A-Za-z0-9._]{1,30})/(\d{6,25})");
re!(SHOWN, r#"class="EmbeddedMediaImage"[^>]+src="([^"]+)""#);
re!(WHOSE, r#"class="(?:UsernameText|Username)"[^>]*>([^<]{1,40})<"#);
re!(WORDS, r#"(?s)class="Caption"[^>]*>(.*?)</div>"#);
re!(MOVES, r#"class="EmbeddedMediaVideo"|is_video"#);
re!(TAG, r"<[^>]+>");
re!(FIRST, r"^\s*[A-Za-z0-9._]{1,30}\s*");
re!(TITLED, r"([A-Za-z0-9._]{1,30})\s+on Instagram");

const VIDEO: usize = 40_000_000;
const PHOTO: usize = 8_000_000;
const THEIRS: [(&str, &str); 1] = [("referer", "https://www.instagram.com/")];
/// How long an account gets to open one and save it.
const FETCHED: Duration = Duration::from_secs(85);

/// A post's own code. "" for a story, or for anything else.
pub fn code(url: &str) -> String { CODE.captures(url).map(|m| m[2].to_string()).unwrap_or_default() }
/// "reel", "post" or "story", as the link itself says. "" for a shared one, which doesn't.
fn kind(url: &str) -> &'static str {
    match CODE.captures(url) { Some(m) if m[1].to_lowercase().starts_with("reel") => "reel", Some(_) => "post", None if STORY.is_match(url) => "story", None => "" }
}
/// What it is kept under. "" for a link that isn't one.
pub fn key(url: &str) -> String {
    match (code(url), STORY.captures(url)) { (c, _) if !c.is_empty() => c, (_, Some(m)) => format!("story_{}_{}", m[1].to_lowercase().replace('.', "-"), &m[2]), _ => String::new() }
}

/// The post in the page's own data, whichever of its shapes it came in.
fn on_page(page: &str) -> Option<Value> {
    let mut rest = page;
    while let Some(at) = rest.find("window.__additionalDataLoaded") {
        rest = &rest[at + 29..];
        let Some(data) = rest.split_once(',').filter(|(name, _)| name.trim_start().starts_with('(')) else { continue };
        let Some(Ok(all)) = serde_json::Deserializer::from_str(data.1).into_iter::<Value>().next() else { continue };
        let found = [&all, &all["graphql"], &all["gql_data"], &all["data"]].into_iter().map(|v| &v["shortcode_media"]).chain([&all["context"]["media"]]).find(|m| py::truthy(&m["shortcode"]) || py::truthy(&m["id"]));
        if let Some(found) = found { return Some(found.clone()) }
    }
    None
}

/// What a page says of a post, and where its pictures and its video are.
#[derive(Default)]
struct Post { facts: Value, moves: bool, video: String, photos: Vec<String> }

fn https(v: &Value) -> Option<String> { v.as_str().filter(|u| u.starts_with("https://")).map(String::from) }

fn read_page(page: &str, url: &str) -> Option<Post> {
    let code = code(url);
    let Some(m) = on_page(page) else { return by_looks(page, url, &code) };
    let kids: Vec<&Value> = m["edge_sidecar_to_children"]["edges"].as_array().into_iter().flatten().map(|e| &e["node"]).filter(|n| n.is_object()).collect();
    let moves = py::truthy(&m["is_video"]) || kids.iter().any(|k| py::truthy(&k["is_video"]));
    let first = |of: &[&Value]| of.iter().find(|v| py::truthy(v)).map(|v| py::text(v)).unwrap_or_default();
    let id = Some(first(&[&m["shortcode"]])).filter(|i| !i.is_empty()).or(Some(code).filter(|c| !c.is_empty())).unwrap_or_else(|| first(&[&m["id"]]));
    let caption = [&m["edge_media_to_caption"]["edges"][0]["node"]["text"], &m["caption"], &m["accessibility_caption"]].into_iter().find_map(Value::as_str).map(py::one_spaced).unwrap_or_default();
    let mut photos: Vec<String> = kids.iter().filter_map(|k| https(&k["display_url"])).take(4).collect();
    let thumbnail = first(&[&m["display_url"], &m["thumbnail_src"], &photos.first().cloned().into()]);
    if photos.is_empty() { photos.extend(https(&m["display_url"])) }
    if id.is_empty() && caption.is_empty() && thumbnail.is_empty() { return None }
    let kind = if matches!(m["product_type"].as_str(), Some("clips" | "igtv")) || moves && kids.is_empty() { "reel" } else { "post" };
    let video = Some(first(&[&m["video_url"]])).filter(|v| !v.is_empty()).or_else(|| kids.iter().map(|k| first(&[&k["video_url"]])).find(|v| !v.is_empty())).unwrap_or_default();
    Some(Post { facts: json!({
        "id": id, "kind": kind, "author": py::text_or_empty(&m["owner"]["username"]).to_lowercase(), "name": py::text_or_empty(&m["owner"]["full_name"]), "verified": py::truthy(&m["owner"]["is_verified"]), "caption": caption, "thumbnail": thumbnail,
        "likes": number(&[&m["edge_media_preview_like"]["count"], &m["like_count"]]), "comments": number(&[&m["edge_media_to_comment"]["count"], &m["comment_count"]]), "views": number(&[&m["video_view_count"], &m["play_count"]]),
        "duration": py::float(&m["video_duration"]).unwrap_or(0.0) as i64, "created": number(&[&m["taken_at_timestamp"]]),
    }), moves, video, photos })
}

/// The same by what the page shows, when it has no data on it.
fn by_looks(page: &str, url: &str, code: &str) -> Option<Post> {
    let one = |r: &Regex, inside| r.captures(page).map(|m| html::plain(&m[1], inside).into_owned());
    let title = meta(page, "title");
    let image = Some(meta(page, "image")).filter(|i| !i.is_empty()).or_else(|| one(&SHOWN, true)).unwrap_or_default();
    // Who it is comes first in there, and after that what they wrote.
    let caption = WORDS.captures(page).map(|m| py::one_spaced(&html::plain(&TAG.replace_all(&m[1], " "), false))).map(|c| FIRST.replace(&c, "").into_owned()).unwrap_or_default();
    if image.is_empty() && caption.is_empty() && title.is_empty() { return None }
    let author = one(&WHOSE, false).map(|w| w.trim().trim_start_matches('@').to_lowercase()).filter(|w| !w.is_empty()).or_else(|| TITLED.captures(&title).map(|m| m[1].to_lowercase())).unwrap_or_default();
    let photos: Vec<String> = Some(image).filter(|i| i.starts_with("https://")).into_iter().collect();
    Some(Post { facts: json!({
        "id": code, "kind": Some(kind(url)).filter(|k| !k.is_empty()).unwrap_or("post"), "author": author, "caption": if caption.is_empty() { title } else { caption }, "thumbnail": photos.first().cloned().unwrap_or_default(),
    }), moves: MOVES.is_match(page), video: String::new(), photos })
}

async fn look_up(visit: &mut Visit, url: &str) -> Option<Post> {
    let code = code(url);
    if code.is_empty() { return None }
    let (_, page) = visit.get(&format!("https://www.instagram.com/p/{code}/embed/captioned/"), &[("accept", "text/html,application/xhtml+xml")], 8 << 20, Duration::from_secs(20)).await?;
    read_page(&String::from_utf8_lossy(&page), url)
}

/// What an account saved, gone again after it was looked at.
struct Saved(PathBuf);
impl Drop for Saved { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

/// An account that is signed in opens it and saves what is in it: the file, and what it could read of the post.
async fn signed_in(eyes: &Eyes<'_>, url: &str) -> Option<(Saved, Value)> {
    let p = &eyes.ai.paths;
    let ig = accounts::platform("instagram")?;
    let mut all: Vec<u32> = accounts::all(p).into_iter().filter(|(on, _)| on.id == ig.id).flat_map(|(_, n)| 1..=n).collect();
    all.sort_by_key(|n| *n != eyes.first);
    // One that doesn't run wouldn't answer, and the reply waits.
    if bridge::ours(ig.id).is_some() { all.retain(|n| ipc::listens(p, &ig.target(*n))) }
    for n in all.into_iter().take(3) {
        let got = ipc::ask(p, &ig.target(n), "insta_fetch", json!({ "url": url }), FETCHED).await.unwrap_or_default();
        if py::truthy(&got["ok"]) && let Some(file) = got["file"].as_str().filter(|f| !f.is_empty()) { return Some((Saved(file.into()), got["facts"].clone())) }
    }
    None
}

async fn opened(eyes: &Eyes<'_>, url: &str, key: &str) -> Option<Value> {
    let (mut visit, set) = (Visit::default(), Set::of(eyes.cfg));
    let post = look_up(&mut visit, url).await.unwrap_or_default();
    let f = |k: &str| post.facts[k].clone();
    let (text, n) = (|k: &str| py::text_or_empty(&f(k)), |k: &str| py::int(&f(k)).unwrap_or(0));
    let or = |v: String, other: String| if v.is_empty() { other } else { v };
    let mut w = json!({
        "key": key, "url": url, "id": or(text("id"), code(url)), "kind": or(or(text("kind"), kind(url).into()), "post".into()), "author": text("author"), "name": text("name"), "verified": py::truthy(&f("verified")),
        "caption": text("caption"), "thumbnail": text("thumbnail"), "likes": n("likes"), "comments": n("comments"), "views": n("views"), "duration": n("duration"), "created": n("created"),
        "photos": post.photos.len(), "signed_in": false, "seen": "", "said": "",
    });
    let (tools, mut sheet, mut sound, mut moved) = (videos::tools(&eyes.ai.paths).is_ok(), None, None, false);
    let mut took = |w: &mut Value, got: Option<(Vec<u8>, Option<Vec<u8>>, f64)>| {
        let (s, heard, secs) = got?;
        if n_of(w, "duration") == 0 { w["duration"] = (secs as i64).into() }
        (sound, moved) = (heard, true);
        Some(s)
    };
    if !post.video.is_empty() {
        if tools && let Some(body) = visit.get(&post.video, &THEIRS, VIDEO, Duration::from_secs(30)).await { sheet = took(&mut w, eyes.video(set, body.1, "mp4").await) }
    } else if !post.moves {
        let mut all = Vec::new();
        for one in &post.photos { all.extend(visit.get(one, &THEIRS, PHOTO, Duration::from_secs(30)).await.map(|(_, b)| b)) }
        sheet = Eyes::photos(all).await;
    }
    if sheet.is_none() && let Some((saved, facts)) = signed_in(eyes, url).await {
        w["signed_in"] = true.into();
        let small = |most: usize| fs::metadata(&saved.0).is_ok_and(|m| m.is_file() && m.len() <= most as u64);
        if saved.0.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "png", "webp"].iter().any(|p| p.eq_ignore_ascii_case(e))) {
            if small(PHOTO) { sheet = Eyes::photos(fs::read(&saved.0).into_iter().collect()).await }
        } else if tools && small(VIDEO) { sheet = took(&mut w, eyes.file(set, Path::new(&saved.0)).await) }
        for k in ["author", "caption", "kind"] { if !py::truthy(&w[k]) && py::truthy(&facts[k]) { w[k] = py::text(&facts[k]).into() } }
    }
    let photos = !moved && w["kind"] != "reel";
    eyes.made_of(&mut w, sheet, sound, photos).await;
    ["seen", "said", "caption", "author"].iter().any(|k| py::truthy(&w[*k])).then_some(w)
}
fn n_of(w: &Value, k: &str) -> i64 { py::int(&w[k]).unwrap_or(0) }

/// One of them, watched. Only what it is when it could be read and not watched, and nothing when not even that.
pub async fn watch(eyes: &Eyes<'_>, url: &str) -> Option<Value> {
    let (url, key) = (url.trim(), key(url));
    if key.is_empty() || !on(eyes.cfg, "instagram.watch.enabled") { return None }
    let named = |w: &Value| format!("@{}'s Instagram {}", w["author"].as_str().filter(|a| !a.is_empty()).unwrap_or("someone"), py::text(&w["kind"]));
    SHELF.once(&eyes.ai.paths, &key, eyes.say, named, opened(eyes, url, &key)).await
}

/// One note for the model on one of them. `lead`: what it is to them ("their newest post"). `react`: it was just sent, and is to be
/// reacted to.
pub fn summary(w: &Value, lead: &str, react: bool) -> String {
    let (seen, reel, photos) = (seen_or_heard(w), w["kind"] == "reel", n_of(w, "photos"));
    let still = !reel && n_of(w, "duration") == 0;
    let mut bits = Vec::new();
    if n_of(w, "created") > 0 { bits.push(format!("posted {}", ago(n_of(w, "created")))) }
    bits.push(if !reel && photos > 1 { format!("{photos} photos") } else { long(&w["duration"]) });
    bits.extend(numbers(w, &["views", "likes", "comments"]));
    let mut out = format!("[{} {lead}: by {}", match (seen, still) { (false, _) => "About", (_, true) => "You looked at", _ => "You watched" }, who(w));
    for b in bits.iter().filter(|b| !b.is_empty()) { out += &format!(", {b}") }
    out += ".";
    let caption = py::text_or_empty(&w["caption"]);
    if !caption.is_empty() { out += &format!(" Caption: \"{}\".", clip(&caption, 220)) }
    out += &told(w, if still { "What is in it" } else { "What happens in it" });
    out + match (seen, react) { (false, _) => " Instagram would not let it be watched without being signed in, so this is all there is about it: do not pretend to have seen it.", (_, true) => REACT, _ => "" } + "]"
}

/// The same in a line, for one nobody has tried to watch.
fn named(f: &Value) -> String {
    let caption = py::text_or_empty(&f["caption"]);
    let caption = if caption.is_empty() { caption } else { format!(". Caption: \"{}\"", clip(&caption, 220)) };
    format!("[About the Instagram {} they shared: by {}{caption}.]", if f["kind"] == "reel" { "reel" } else { "post" }, who(f))
}

/// What one in a chat is, for its card there: what was made of it when it was watched, or what its page says.
pub async fn card(p: &Paths, text: &str) -> Answer {
    let Some(url) = links(&LINK, text, 1).pop().filter(|u| *u == bare(text)) else { return no(400, "not an Instagram link") };
    let (key, q) = (key(&url), p.clone());
    let had = away(move || Ok(SHELF.had(&q, &key))).await?;
    let f = match had { Some(w) => w, None => match look_up(&mut Visit::default(), &url).await {
        Some(post) => post.facts,
        // A story, or one that isn't shown to who isn't signed in: the card says what the link is and no more.
        None => return match kind(&url) {
            "" => no(404, "Instagram did not say"),
            kind => Ok(json!({ "url": url, "kind": kind, "title": "", "author": STORY.captures(&url).map(|m| m[1].to_lowercase()).unwrap_or_default(), "author_name": "", "cover": "", "seen": "", "said": "", "private": true }).into()),
        }
    } };
    let said = |k: &str| py::text_or_empty(&f[k]);
    let what = [said("kind"), kind(&url).into()].into_iter().find(|k| !k.is_empty()).unwrap_or("post".into());
    let cover = Some(said("thumbnail")).filter(|c| c.starts_with("https://")).unwrap_or_default();
    Ok(json!({ "url": url, "kind": what, "title": said("caption"), "author": said("author"), "author_name": said("name"), "cover": cover, "seen": said("seen"), "said": said("said"), "likes": n_of(&f, "likes"), "views": n_of(&f, "views") }).into())
}

pub(super) async fn read(eyes: &Eyes<'_>, text: &str, out: &mut Read) {
    let mut all = links(&LINK, text, 3);
    let watching = !eyes.f.hurry && on(eyes.cfg, "instagram.watch.enabled");
    if !watching { all.truncate(2) }
    let watched = if watching { join_all(all.iter().take(2).map(|u| watch(eyes, u))).await } else { Vec::new() };
    for (i, url) in all.iter().enumerate() {
        if let Some(w) = watched.get(i).and_then(Option::as_ref) {
            let (seen, lead) = (seen_or_heard(w), match w["kind"].as_str() { Some("reel") => "the reel they shared", Some("story") => "the story they shared", _ => "the post they shared" });
            out.watched |= seen;
            out.add(summary(w, lead, true), if seen { &Value::Null } else { &w["thumbnail"] });
        } else if let Some(p) = look_up(&mut Visit::default(), url).await { out.add(named(&p.facts), &p.facts["thumbnail"]) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_to_one() {
        let text = "https://www.instagram.com/reel/DBx1y2zAbc/?igsh=1, https://instagram.com/zoe.b/p/CabcdefGhi and https://www.instagram.com/stories/Zoe.B/3412345678901234567/ https://www.instagram.com/zoe.b/";
        let all = links(&LINK, text, 3);
        assert_eq!(all, ["https://www.instagram.com/reel/DBx1y2zAbc/?igsh=1", "https://instagram.com/zoe.b/p/CabcdefGhi", "https://www.instagram.com/stories/Zoe.B/3412345678901234567/"]);
        assert_eq!(all.iter().map(|u| (key(u), kind(u))).collect::<Vec<_>>(), [("DBx1y2zAbc".to_string(), "reel"), ("CabcdefGhi".into(), "post"), ("story_zoe-b_3412345678901234567".into(), "story")]);
        assert_eq!((key("https://www.instagram.com/share/reel/BAxyzxyz").as_str(), key("https://www.instagram.com/share/BAxyzxyz").as_str()), ("BAxyzxyz", ""));
    }
    #[test]
    fn what_a_page_says() {
        let post = json!({ "shortcode": "DBx1y2zAbc", "is_video": true, "video_url": "https://v.example/1", "display_url": "https://p.example/1", "video_duration": 14.6, "video_view_count": 458300, "edge_media_preview_like": { "count": -1 }, "owner": { "username": "Zoe.B", "full_name": "Zoé" }, "edge_media_to_caption": { "edges": [{ "node": { "text": "my  cat\n:)" } }] } });
        let page = format!("<script>window.__additionalDataLoaded('extra',{{\"no\":1}});window.__additionalDataLoaded( 'x' , {} ) ;</script>", json!({ "graphql": { "shortcode_media": post } }));
        let p = read_page(&page, "https://www.instagram.com/reel/DBx1y2zAbc/").unwrap();
        assert_eq!((p.moves, p.video.as_str(), p.photos.len()), (true, "https://v.example/1", 1));
        for (k, v) in [("id", json!("DBx1y2zAbc")), ("kind", json!("reel")), ("author", json!("zoe.b")), ("caption", json!("my cat :)")), ("likes", json!(0)), ("views", json!(458300)), ("duration", json!(14))] { assert_eq!(p.facts[k], v, "{k}") }
        let page = r#"<img class="EmbeddedMediaImage" alt="" src="https://p.example/1?a=1&amp;b=2"><a class="UsernameText">@Zoe</a><div class="Caption"><a>zoe</a><br>my &amp; cat</div>"#;
        let p = read_page(page, "https://www.instagram.com/p/DBx1y2zAbc/").unwrap();
        assert_eq!((p.photos[0].as_str(), p.moves, &p.facts["author"], &p.facts["caption"], &p.facts["kind"]), ("https://p.example/1?a=1&b=2", false, &json!("zoe"), &json!("my & cat"), &json!("post")));
        assert!(read_page("<html>", "https://www.instagram.com/p/DBx1y2zAbc/").is_none());
    }
    #[test]
    fn a_note_on_one() {
        let w = json!({ "kind": "post", "author": "zoe", "name": "Zoe", "photos": 3, "likes": 12000, "caption": "us", "seen": "Two friends." });
        assert_eq!(summary(&w, "the post they shared", true), "[You looked at the post they shared: by @zoe, 3 photos, 12K likes. Caption: \"us\". What is in it: Two friends. React to it like someone who just watched it; do not describe it back to them.]");
        assert_eq!(summary(&json!({ "kind": "reel", "author": "zoe" }), "their reel", false), "[About their reel: by @zoe. Instagram would not let it be watched without being signed in, so this is all there is about it: do not pretend to have seen it.]");
        assert_eq!(named(&json!({ "kind": "reel", "author": "zoe", "caption": "us" })), "[About the Instagram reel they shared: by @zoe. Caption: \"us\".]");
    }
}
