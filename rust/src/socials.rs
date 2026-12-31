//! What the page shows of a social besides its chats, and does there (app/web/routes/{tiktok,instagram,x,reddit,whatsapp}_routes.py):
//! what somebody posts, a like, a comment or a look around now, what is left of today, and putting something up. The account does all
//! of it, in its own browser: here it is only checked and asked. And the card of a link in a chat (the …-card ones in chat_routes.py).
use crate::{accounts::{self, Platform}, ai::{Ai, For}, clips::{instagram, tiktok}, config::{self, get}, db, feeds::{Browser, Feed}, gallery::{away, ending, plain}, ipc, paths::Paths, people, personas, py, reply::{Answer, No, no}, workers::Workers};
use axum::http::StatusCode;
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::{Arc, LazyLock}, time::Duration};

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(TIKTOK, r"^https://(?:www\.)?tiktok\.com/@[\w.]{1,24}/(?:video|photo)/\d{6,25}$");
re!(INSTAGRAM, r"^https://(?:www\.)?instagram\.com/(?:p|reel|reels|tv)/[A-Za-z0-9_-]{5,24}/?$");
re!(X, r"^https://(?:(?:www|mobile)\.)?(?:x|twitter)\.com/[A-Za-z0-9_]{1,15}/status/\d{1,25}");
re!(REDDIT, r"^(?:https://(?:(?:www|old|new|np|m)\.)?reddit\.com/(?:r/[A-Za-z0-9_]{2,21}/)?comments/[a-z0-9]{2,12}|https://redd\.it/[a-z0-9]{2,12})");

const PRIVACY: [&str; 3] = ["everyone", "friends", "only_me"];
const AS: [&str; 3] = ["post", "reel", "story"];

/// Whether this is one of its pages.
pub fn has(on: &str, what: &str, post: bool) -> bool {
    match (on, post) {
        ("tiktok", false) => matches!(what, "theirs" | "out" | "posting"),
        ("tiktok", true) => matches!(what, "theirs/refresh" | "action" | "comment-text" | "visit" | "leave" | "foryou" | "caption" | "post"),
        ("instagram", false) => matches!(what, "theirs" | "stories" | "out" | "posting"),
        ("instagram", true) => matches!(what, "theirs/refresh" | "story" | "action" | "comment-text" | "reels" | "follow" | "note" | "caption" | "post"),
        ("x", false) => matches!(what, "theirs" | "mentions" | "thread" | "out" | "posting"),
        ("x", true) => matches!(what, "theirs/refresh" | "action" | "follow" | "post"),
        ("reddit", false) => matches!(what, "theirs" | "inbox" | "thread" | "subs" | "out" | "posting"),
        ("reddit", true) => matches!(what, "theirs/refresh" | "action" | "comment" | "follow" | "post"),
        ("whatsapp", false) => matches!(what, "state" | "groups" | "statuses" | "posting"),
        ("whatsapp", true) => matches!(what, "group/leave" | "status"),
        _ => false,
    }
}

/// So many of these letters and no others.
fn made_of(s: &str, long: std::ops::RangeInclusive<usize>, more: &str) -> bool { long.contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || more.contains(c)) }

/// What the page asked, and of which social. `b`: what it sent, or what came after the ? of the address.
struct Asked { p: Paths, ai: Arc<Ai>, on: &'static Platform, b: Value }

pub async fn route(p: Paths, ai: Arc<Ai>, on: &'static str, what: String, b: Value) -> Answer {
    let Some(on) = accounts::platform(on) else { return no(404, "Not Found") };
    Asked { p, ai, on, b }.answer(&what).await
}

impl Asked {
    fn said(&self, k: &str) -> String { py::text_or_empty(&self.b[k]) }
    fn yes(&self, k: &str) -> bool { py::truthy(&self.b[k]) }
    /// Words for one line, cut to so many letters.
    fn line(&self, most: usize) -> String { py::cut(&py::one_spaced(&self.said("text")), most).into() }

    /// The account the page named: which one it is, and what it is asked by.
    async fn account(&self) -> Result<(u32, String), No> {
        let (p, on, id) = (self.p.clone(), self.on, self.said("target"));
        away(move || {
            let n = accounts::account(&id).filter(|(of, n)| of.id == on.id && accounts::all(&p).iter().any(|(a, many)| a.id == on.id && n <= many)).map(|(_, n)| n);
            match n { Some(n) => Ok((n, on.target(n))), None => no(404, format!("not a{} {} account", if matches!(on.id, "instagram" | "x") { "n" } else { "" }, on.name)) }
        }).await
    }
    /// Asks it. Whatever it won't do, it says why.
    async fn to(&self, to: &str, cmd: &str, with: Value, secs: u64) -> Result<Value, No> {
        let Some(got) = ipc::ask(&self.p, to, cmd, with, Duration::from_secs(secs)).await else { return no(504, format!("{} did not answer; is the account running?", self.on.name)) };
        if py::truthy(&got["ok"]) { return Ok(got) }
        Err(No(StatusCode::CONFLICT, if py::truthy(&got["reason"]) { got["reason"].clone() } else { format!("{} would not do it", self.on.name).into() }))
    }
    async fn plainly(&self, cmd: &str, secs: u64) -> Answer { let (_, to) = self.account().await?; Ok(self.to(&to, cmd, json!({}), secs).await?.into()) }

    /// The chat the page means, which is one with somebody.
    fn chat(&self) -> Result<String, No> {
        let id = self.said("user_id");
        let (start, long, more) = match self.on.id { "tiktok" => ("tt_", 2..=40, "_-"), "instagram" => ("ig_", 1..=40, "_-"), "x" => ("x_", 1..=15, "_"), _ => ("rd_", 3..=20, "_-") };
        if id.strip_prefix(start).is_some_and(|n| made_of(n, long, more)) { Ok(id) } else { no(400, "which chat?") }
    }
    /// The post the page means.
    fn post(&self) -> Result<String, No> {
        let url = self.said("url");
        let (ok, url, what) = match self.on.id {
            "tiktok" | "instagram" => { let u = url.trim().split('?').next().unwrap_or_default().to_string(); if self.on.id == "tiktok" { (TIKTOK.is_match(&u), u, "That is not a TikTok video link") } else { (INSTAGRAM.is_match(&u), u, "That is not an Instagram post link") } }
            "x" => (X.is_match(&url), url, "not an X post"),
            _ => (REDDIT.is_match(&url), url, "not a Reddit post"),
        };
        if ok { Ok(url) } else { no(400, what) }
    }
    /// Somebody's name there, however it was typed.
    fn name(&self, k: &str) -> Result<String, No> {
        let who = self.said(k);
        let who = who.trim().trim_start_matches('@');
        let who = if self.on.id == "reddit" { who.strip_prefix("u/").unwrap_or(who) } else { who }.to_lowercase();
        let (ok, what) = match self.on.id {
            "tiktok" => (made_of(&who, 2..=24, "._"), "That is not a TikTok username"),
            "instagram" => (made_of(&who, 1..=30, "._"), "That is not an Instagram username"),
            "x" => (made_of(&who, 1..=15, "_"), "not an X handle"),
            _ => (made_of(&who, 3..=20, "_-"), "not a Reddit username"),
        };
        if ok { Ok(who) } else { no(400, what) }
    }

    async fn cfg(&self) -> Arc<Value> { let p = self.p.clone(); away(move || config::base(&p)).await.unwrap_or_default() }

    async fn answer(&self, what: &str) -> Answer {
        match (self.on.id, what) {
            (_, "theirs") => { let ((n, _), chat) = (self.account().await?, self.chat()?); self.theirs(n, chat).await }
            (id, "theirs/refresh") => {
                let ((n, to), chat) = (self.account().await?, self.chat()?);
                self.to(&to, match id { "tiktok" => "tiktok_posts", "instagram" => "insta_posts", "x" => "x_posts", _ => "reddit_posts" }, json!({ "user_id": chat }), 80).await?;
                self.theirs(n, chat).await
            }
            (_, "posting") => self.posting().await,
            (_, "caption") => self.caption().await,
            (id @ ("tiktok" | "instagram"), "action") => {
                let ((_, to), url, action, text) = (self.account().await?, self.post()?, self.said("action"), self.line(150));
                if !matches!(&*action, "like" | "save" | "comment") { return no(400, "like, save or comment") }
                if action == "comment" && text.is_empty() { return no(400, "Write the comment first") }
                Ok(self.to(&to, if id == "tiktok" { "tiktok_action" } else { "insta_action" }, json!({ "url": url, "action": action, "text": text }), 150).await?.into())
            }
            (id @ ("tiktok" | "instagram"), "comment-text") => {
                let ((_, to), url) = (self.account().await?, self.post()?);
                Ok(self.to(&to, if id == "tiktok" { "tiktok_comment_text" } else { "insta_comment_text" }, json!({ "url": url, "why": "theirs" }), 150).await?.into())
            }
            ("tiktok", "out") => self.plainly("tiktok_out", 25).await,
            ("tiktok", "visit") => { let ((_, to), who) = (self.account().await?, self.name("handle")?); Ok(self.to(&to, "tiktok_visit", json!({ "handle": who }), 80).await?.into()) }
            ("tiktok", "leave") => self.plainly("tiktok_leave", 30).await,
            ("tiktok", "foryou") => self.plainly("tiktok_foryou", 80).await,
            ("tiktok", "post") => {
                if !self.may_post().await { return no(409, "Posting is off in Settings, TikTok, Posting") }
                let ((_, to), (_, file, _), who) = (self.account().await?, self.file().await?, self.said("privacy"));
                let who = if who.is_empty() { PRIVACY[0] } else { &who };
                if !PRIVACY.contains(&who) { return no(400, "everyone, friends or only_me") }
                self.up(&to, "tiktok_post", json!({ "file": file, "caption": py::cut(self.said("caption").trim(), 2000), "privacy": who, "dry_run": self.yes("dry_run") }), 960).await
            }
            ("instagram", "stories") => { let ((_, to), chat) = (self.account().await?, self.chat()?); Ok(self.to(&to, "insta_stories", json!({ "user_id": chat }), 60).await?.into()) }
            ("instagram", "story") => {
                let ((_, to), chat, action, text, emoji) = (self.account().await?, self.chat()?, self.said("action"), self.line(300), self.said("emoji"));
                let (action, emoji) = (if action.is_empty() { "watch" } else { &action }, py::cut(&emoji, 8));
                if !matches!(action, "watch" | "reply") { return no(400, "watch or reply") }
                if action == "reply" && text.is_empty() && emoji.is_empty() { return no(400, "Write the reply first") }
                Ok(self.to(&to, "insta_story", json!({ "user_id": chat, "action": action, "text": text, "emoji": emoji }), 120).await?.into())
            }
            ("instagram", "out") => self.plainly("insta_out", 25).await,
            ("instagram", "reels") => self.plainly("insta_reels", 80).await,
            ("instagram", "note") => { let (_, to) = self.account().await?; Ok(self.to(&to, "insta_note", json!({ "text": self.line(60) }), 80).await?.into()) }
            ("instagram", "post") => {
                if !self.may_post().await { return no(409, "Posting is off in Settings, Instagram, Posting") }
                let ((_, to), (_, file, video), what) = (self.account().await?, self.file().await?, self.said("as"));
                let what = if what.is_empty() { AS[0] } else { &what };
                if !AS.contains(&what) { return no(400, "post, reel or story") }
                if what == "reel" && !video { return no(400, "A reel has to be a video") }
                self.up(&to, "insta_post", json!({ "file": file, "caption": py::cut(self.said("caption").trim(), 2200), "as": what, "dry_run": self.yes("dry_run") }), 960).await
            }
            (id @ ("instagram" | "x" | "reddit"), "follow") => {
                let ((_, to), who) = (self.account().await?, self.name("username")?);
                let (cmd, secs) = match id { "instagram" => ("insta_follow", 80), "x" => ("x_follow", 70), _ => ("reddit_follow", 70) };
                Ok(self.to(&to, cmd, json!({ "username": who }), secs).await?.into())
            }
            ("x", "mentions") => { let (_, to) = self.account().await?; Ok(self.to(&to, "x_mentions", json!({ "since": self.said("since") }), 80).await?.into()) }
            (id @ ("x" | "reddit"), "thread") => { let (url, (_, to)) = (self.post()?, self.account().await?); Ok(self.to(&to, if id == "x" { "x_thread" } else { "reddit_thread" }, json!({ "url": url }), 80).await?.into()) }
            ("x", "out") => self.plainly("x_out", 25).await,
            (id @ ("x" | "reddit"), "action") => {
                let ((_, to), url, action) = (self.account().await?, self.post()?, self.said("action"));
                let can: &[&str] = if id == "x" { &["like", "repost", "quote"] } else { &["upvote", "downvote", "save"] };
                if !can.contains(&&*action) { return no(400, format!("{} is not something it does to a post", if action.is_empty() { "that" } else { &action })) }
                let mut with = json!({ "url": url, "action": action });
                if id == "x" { with["text"] = py::cut(&self.said("text"), 150).into() }
                Ok(self.to(&to, if id == "x" { "x_action" } else { "reddit_action" }, with, 130).await?.into())
            }
            ("x", "post") => {
                let ((_, to), text) = (self.account().await?, self.said("text"));
                if text.trim().is_empty() { return no(400, "a post needs words") }
                let images = self.picture().await?;
                self.up(&to, "x_post", json!({ "text": py::cut(text.trim(), 2000), "images": images, "thread": [], "dry_run": self.yes("dry_run") }), 920).await
            }
            ("reddit", "inbox") => self.plainly("reddit_inbox", 80).await,
            ("reddit", "subs") => self.plainly("reddit_subs", 70).await,
            ("reddit", "out") => self.plainly("reddit_out", 25).await,
            ("reddit", "comment") => {
                let ((_, to), url, text) = (self.account().await?, self.post()?, self.said("text"));
                if text.trim().is_empty() { return no(400, "nothing to say") }
                self.up(&to, "reddit_comment", json!({ "url": url, "text": py::cut(text.trim(), 9000), "dry_run": self.yes("dry_run") }), 190).await
            }
            ("reddit", "post") => {
                let ((_, to), title, sub) = (self.account().await?, self.said("title"), self.said("where"));
                if title.trim().is_empty() { return no(400, "a post needs a title") }
                let sub = sub.trim();
                let sub = sub.strip_prefix("r/").unwrap_or(sub);
                if !sub.is_empty() && !made_of(&sub.to_ascii_lowercase(), 2..=21, "_") { return no(400, "not a subreddit") }
                // The one list that says where it may speak at all. The page is not a way around it. Its own profile always takes one.
                let low = sub.to_ascii_lowercase();
                if !low.is_empty() && !low.starts_with("u_") && !subreddits(&*self.cfg().await).contains(&low) { return no(403, format!("r/{sub} is not on its list. Add it in Settings, Reddit, Comments.")) }
                let images = self.picture().await?;
                self.up(&to, "reddit_post", json!({ "title": py::cut(title.trim(), 300), "text": py::cut(&self.said("text"), 20000), "link": self.said("link"), "images": images, "where": sub, "flair": self.said("flair"), "dry_run": self.yes("dry_run") }), 920).await
            }
            ("whatsapp", "state") => self.plainly("wa_state", 30).await,
            ("whatsapp", "groups") => self.plainly("wa_groups", 70).await,
            ("whatsapp", "statuses") => self.plainly("wa_status", 40).await,
            ("whatsapp", "group/leave") => {
                let ((_, to), chat) = (self.account().await?, self.said("chat"));
                if !chat.strip_prefix("wag_").is_some_and(|n| made_of(&n.to_ascii_lowercase(), 5..=40, "-")) { return no(400, "not a group") }
                Ok(self.to(&to, "wa_group", json!({ "chat": chat, "leave": true }), 70).await?.into())
            }
            ("whatsapp", "status") => {
                let ((_, to), text) = (self.account().await?, self.said("text"));
                if text.trim().is_empty() && self.said("picture").trim().is_empty() { return no(400, "a status needs words or a picture") }
                let picture = self.picture().await?.pop().unwrap_or_default();
                self.up(&to, "wa_post_status", json!({ "text": py::cut(text.trim(), 700), "picture": picture, "dry_run": self.yes("dry_run") }), 920).await
            }
            _ => no(404, "Not Found"),
        }
    }
    /// Something that is put up: it takes as long as it takes there.
    async fn up(&self, to: &str, cmd: &str, with: Value, secs: u64) -> Answer { Ok(self.to(to, cmd, with, secs).await?.into()) }

    /// What somebody posts, as the runner last read their profile, and what was made of what was watched. No browser is needed for it.
    async fn theirs(&self, n: u32, chat: String) -> Answer {
        let (p, on) = (self.p.clone(), self.on);
        away(move || {
            let all = people::contacts(&p, on, n);
            let (c, who) = (&all[&*chat], people::handle(on, &chat).unwrap_or_default());
            let (text, or) = (|v: &Value, most| py::cut(&py::text_or_empty(v), most).to_string(), |v: &Value| if py::truthy(v) { v.clone() } else { 0.into() });
            let at = |k: &str| py::float(&c[k]).unwrap_or(0.0);
            if let Some(feed) = Feed::of(on.id) {
                let newest = py::text_or_empty(&c["newest"]);
                let post = feed.read_before(&p, &newest);
                return Ok(if feed == Feed::X { json!({ "handle": who, "followers": or(&c["followers"]), "looked_at": or(&c["posts_at"]), "newest": newest, "post": post }) }
                    else { json!({ "username": who, "karma": or(&c["karma"]), "looked_at": or(&c["posts_at"]), "newest": newest, "post": post }) }.into())
            }
            let tt = on.id == "tiktok";
            let shelf = if tt { &tiktok::SHELF } else { &instagram::SHELF };
            let posts: Vec<Value> = c["posts"].as_array().into_iter().flatten().take(9).filter_map(|v| {
                let id = py::text_or_empty(&v["id"]);
                if !if tt { (6..=25).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit()) } else { made_of(&id.to_ascii_lowercase(), 5..=24, "_-") } { return None }
                let (w, cover) = (shelf.had(&p, &id).unwrap_or_default(), py::text_or_empty(&v["cover"]));
                let mut post = json!({ "id": id, "url": text(&v["url"], usize::MAX), "caption": text(&v["caption"], 300) });
                if tt { post["views"] = text(&v["views"], 12).into() } else { post["kind"] = if v["kind"] == "reel" { "reel" } else { "post" }.into() }
                post["pinned"] = py::truthy(&v["pinned"]).into();
                post["cover"] = if cover.starts_with("https://") { cover } else { String::new() }.into();
                if tt { post["photo"] = (v["kind"] == "photo").into() }
                for k in ["seen", "said"] { post[k] = text(&w[k], usize::MAX).into() }
                for k in ["likes", "created"] { post[k] = py::int(&w[k]).unwrap_or(0).into() }
                Some(post)
            }).collect();
            let mut out = json!({ (if tt { "handle" } else { "username" }): who, "name": text(&c["name"], usize::MAX), "bio": text(&c["bio"], 400), "followers": c["followers"], "verified": py::truthy(&c["verified"]) });
            if !tt { out["private"] = py::truthy(&c["private"]).into() }
            out["posts"] = posts.into();
            out["posts_at"] = at("posts_at").into();
            out["newest"] = text(&c["newest"], usize::MAX).into();
            if !tt {
                let story = py::text_or_empty(&c["story_seen"]);
                let s = shelf.had(&p, &story).unwrap_or_default();
                out["story"] = if story.is_empty() { Value::Null } else { json!({ "at": at("story_at"), "seen": text(&s["seen"], usize::MAX), "url": text(&s["url"], usize::MAX) }) };
            }
            Ok(out.into())
        }).await
    }

    // ── Putting something up ──

    async fn may_post(&self) -> bool { get(&*self.cfg().await, &format!("{}.posting.enabled", self.on.id)).is_none_or(py::truthy) }

    /// Which accounts there are to post with, and what a post may be.
    async fn posting(&self) -> Answer {
        let (p, on) = (self.p.clone(), self.on);
        away(move || {
            let cfg = config::base(&p).unwrap_or_default();
            let set = |k: &str| get(&cfg, &format!("{}.{k}", on.id)).filter(|v| py::truthy(v));
            let whole = |k: &str, none: i64| set(k).and_then(py::int).unwrap_or(none);
            let all: Vec<String> = accounts::all(&p).into_iter().filter(|(a, _)| a.id == on.id).flat_map(|(_, n)| 1..=n).map(|n| format!("{}_{n}", on.id)).collect();
            let may = get(&cfg, &format!("{}.posting.enabled", on.id)).is_none_or(py::truthy);
            let there = config::socials_on(&p).contains(&on.id);
            Ok(match on.id {
                "tiktok" => { let who = set("posting.privacy").map(py::text).unwrap_or_default(); json!({ "enabled": may, "accounts": all, "privacy": if PRIVACY.contains(&&*who) { &who } else { PRIVACY[0] } }) }
                "instagram" => json!({ "enabled": may, "accounts": all, "as": AS }),
                "x" => json!({ "ok": true, "enabled": there, "accounts": all, "subreddits": [], "where": "", "max_chars": whole("posting.max_chars", 270) }),
                "reddit" => json!({ "ok": true, "enabled": there, "accounts": all, "subreddits": subreddits(&cfg), "where": set("posting.where").map(py::text).unwrap_or("profile".into()), "max_chars": whole("posting.max_chars", 1500) }),
                // WhatsApp's own limit on the words of a status.
                _ => json!({ "ok": true, "enabled": there, "accounts": all, "subreddits": [], "where": "", "posts": set("status.post").is_some(), "per_day": whole("status.per_day", 1), "max_chars": 700 }),
            }.into())
        }).await
    }

    /// The persona's picture that goes with it, when one was picked.
    async fn picture(&self) -> Result<Vec<PathBuf>, No> {
        let (p, who, name) = (self.p.clone(), self.said("persona"), self.said("picture").trim().to_string());
        if name.is_empty() { return Ok(Vec::new()) }
        let who = if who.trim().is_empty() { personas::DEFAULT.into() } else { who.trim().to_string() };
        away(move || Some(personas::pictures(&p, &who).join(&name)).filter(|f| personas::exists(&p, &who) && plain(&name) && f.is_file()).map(|f| vec![f]).ok_or(()).or_else(|_| no(404, "no such picture"))).await
    }

    /// One of a persona's pictures or videos, by its name in the Pictures page: whose it is, where it is, and whether it is a video.
    async fn file(&self) -> Result<(String, PathBuf, bool), No> {
        let (p, tt, who, name) = (self.p.clone(), self.on.id == "tiktok", self.said("persona"), self.said("name"));
        let who = if who.trim().is_empty() { personas::DEFAULT.into() } else { who.trim().to_string() };
        away(move || {
            if !personas::exists(&p, &who) { return no(404, "There is no such persona.") }
            let end = ending(&name);
            if tt && !(plain(&name) && end == "mp4") { return no(400, "Only a video can be posted") }
            if !name.is_empty() && !plain(&name) { return no(400, "That is not a file in the Pictures page") }
            if !matches!(&*end, "mp4" | "png" | "jpg" | "jpeg" | "webp") { return no(400, "Only a picture or a video can be posted") }
            let file = personas::pictures(&p, &who).join(&name);
            if file.is_file() { Ok((who, file, end == "mp4")) } else { no(404, format!("That {} is not there any more", if tt { "video" } else { "file" })) }
        }).await
    }

    /// A caption for one, in the persona's voice, from what is in it.
    async fn caption(&self) -> Answer {
        let ((who, ..), p, name, tt) = (self.file().await?, self.p.clone(), self.said("name"), self.on.id == "tiktok");
        let f = For { job: "replies", persona: &who, account: "pictures", chat: "", hurry: false, first: None, turn: 0 };
        if self.ai.nobody_for(&f).await.is_some() { return no(409, "No model is set up to write replies. Add one under Settings, Models.") }
        let id = who.clone();
        let (shows, called, text) = away(move || Ok((db::pictures(&db::open(&p), &id).remove(&name).unwrap_or_default().description, personas::named(&p, &id).0, personas::text(&p, &id)))).await?;
        let what = self.said("as");
        let (thing, shown) = if tt { ("a TikTok you are posting".to_string(), "video") } else { (format!("an Instagram {} you are putting up", if AS.contains(&&*what) { &what } else { AS[0] }), "picture") };
        let shows = if shows.is_empty() { shows } else { format!("The {shown}: {shows}. ") };
        let ask = format!("Write the caption for {thing} of yourself. {shows}One short line in your own voice, casual, at most two hashtags at the end. No quotes, no emoji spam.");
        match self.ai.reply(&f, &format!("{text}\n\n[You are {called}, posting on {}.]", self.on.name), &[json!({ "role": "user", "content": ask })], None).await {
            Ok(said) => match py::cut(&py::one_spaced(&said.replace('"', "")), 300) { "" => no(409, "The AI did not write one"), said => Ok(json!({ "caption": said }).into()) },
            Err(e) => no(502, format!("The AI could not write one: {e}")),
        }
    }
}

/// Where on Reddit it may take part, besides its own profile.
fn subreddits(cfg: &Value) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for one in get(cfg, "reddit.subreddits").map(py::text_or_empty).unwrap_or_default().split([';', '\n', ',']) {
        let one = one.trim().trim_start_matches('/');
        let one = one.strip_prefix("r/").unwrap_or(one).trim_matches(['/', ' ']).to_lowercase();
        if !one.is_empty() && one.chars().count() <= 21 && !all.contains(&one) { all.push(one) }
    }
    all
}

// ── The card of a link ──

/// An account that runs, asked through what the page asks it by.
struct Theirs<'a> { p: &'a Paths, to: String, cmd: &'static str }
impl Browser for Theirs<'_> {
    async fn asked(&self, what: &'static str, url: &str) -> Value { ipc::ask(self.p, &self.to, &format!("{}_{what}", self.cmd), json!({ "url": url }), Duration::from_secs(if what == "fetch" { 90 } else { 70 })).await.unwrap_or_default() }
}

/// What a link in a chat is, for its card there.
pub async fn card(p: &Paths, ai: &Ai, workers: &Workers, on: &str, url: &str) -> Answer {
    match on {
        "tiktok" => return tiktok::card(p, url).await,
        "instagram" => return instagram::card(p, url).await,
        _ => {}
    }
    let (Some(feed), Some(on)) = (Feed::of(on), accounts::platform(on)) else { return no(404, "Not Found") };
    let Some(url) = feed.link(url) else { return no(400, if feed == Feed::X { "not an X link" } else { "not a Reddit link" }) };
    let (q, at) = (p.clone(), url.clone());
    let had = away(move || Ok((feed.read_before(&q, &at), config::base(&q).unwrap_or_default()))).await?;
    let found = match had {
        (Some(had), _) => Some(had),
        // Nobody can read one without being signed in: with no account up there is nothing to wait for.
        (None, cfg) => match workers.running().as_array().into_iter().flatten().filter_map(|id| accounts::account(id.as_str()?)).filter(|(a, _)| a.id == on.id).map(|(_, n)| n).min() {
            Some(n) => feed.open(&Theirs { p, to: on.target(n), cmd: on.id }, ai, &For { job: "vision", persona: "", account: "chats", chat: "", hurry: false, first: None, turn: 0 }, &cfg, &url).await,
            None => None,
        },
    };
    let Some(found) = found else { return no(404, "nothing could read it") };
    let (text, or) = (|k: &str| py::text_or_empty(&found[k]), |a: &Value, b: &Value| py::int(if py::truthy(a) { a } else { b }).unwrap_or(0));
    let (cover, x) = (Feed::shown_on_it(&found).filter(|c| c.starts_with("https://")).unwrap_or_default(), feed == Feed::X);
    let (who, sub) = (text(if x { "handle" } else { "author" }), if x { String::new() } else { text("subreddit") });
    let who = who.trim_start_matches('@');
    Ok(json!({
        "url": url, "author": who.strip_prefix("u/").unwrap_or(who), "title": py::cut(&text("title"), 300), "text": py::cut(&py::one_spaced(&text("text")), 600), "where": sub.strip_prefix("r/").unwrap_or(&sub),
        "score": or(&found["score"], &found["counts"]["likes"]), "comments": or(&found["comments"], &found["counts"]["replies"]), "cover": cover, "seen": text("seen"), "at": if py::truthy(&found["at"]) { found["at"].clone() } else { 0.into() },
    }).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn asked(on: &str, b: Value) -> Asked {
        let p = Paths { data: std::env::temp_dir() };
        Asked { ai: Arc::new(Ai::new(p.clone(), Arc::new(crate::logs::Logs::new(&p.data)))), p, on: accounts::platform(on).unwrap(), b }
    }
    #[test]
    fn what_is_one() {
        for (on, url, yes) in [("tiktok", "https://www.tiktok.com/@zoe.b/video/7412345678901234567?a=1", true), ("tiktok", "https://www.tiktok.com/@zoe.b/video/7412345678901234567/x", false), ("instagram", "https://www.instagram.com/reel/DBx1y2zAbc", true), ("instagram", "https://www.instagram.com/zoe.b/", false),
            ("x", "https://x.com/bea_b/status/20?s=1", true), ("x", "http://x.com/bea_b/status/20", false), ("reddit", "https://www.reddit.com/r/cooking/comments/1abc/a_soup/", true), ("reddit", "https://redd.it/1abc", true), ("reddit", "https://www.reddit.com/r/cooking/", false)] {
            assert_eq!(asked(on, json!({ "url": url })).post().is_ok(), yes, "{url}");
        }
        for (on, id, yes) in [("tiktok", "tt_zoe-b", true), ("tiktok", "ig_zoe", false), ("x", "x_bea_b", true), ("x", "x_bea-b", false), ("reddit", "rd_ma", false), ("reddit", "rd_Max", false)] { assert_eq!(asked(on, json!({ "user_id": id })).chat().is_ok(), yes, "{id}") }
        for (on, name, is) in [("reddit", " @u/Max_M ", Some("max_m")), ("x", "@Bea_B", Some("bea_b")), ("instagram", "zoe b", None), ("tiktok", "z", None)] { assert_eq!(asked(on, json!({ "u": name })).name("u").ok().as_deref(), is, "{name}") }
    }
    #[test]
    fn where_it_may_speak() {
        assert_eq!(subreddits(&json!({ "reddit": { "subreddits": "r/Cooking, /r/soup/;soup\n , a_name_that_is_far_too_long" } })), ["cooking", "soup"]);
        assert!(subreddits(&json!({})).is_empty());
    }
}
