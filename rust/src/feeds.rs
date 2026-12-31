//! X and Reddit: a post, read and kept so that it is read once, and what is known of whoever writes to an account there
//! (app/utils/xwatch.py, xsocial.py, redditwatch.py, redditsocial.py). A signed-out visitor is shown next to nothing, so a post is
//! opened in the account's own browser, by its runner.
use crate::{accounts::Platform, ai::{Ai, For}, captions, clock, config::get, gallery::ending, paths::{Paths, write_whole}, people, py, videos, watching};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{fs, path::PathBuf, sync::{LazyLock, Mutex}};
use tokio::task::spawn_blocking;

#[derive(Clone, Copy, PartialEq)]
pub enum Feed { X, Reddit }
use Feed::{Reddit, X};

/// Whoever has a browser that is signed in: it opens a post ("thread"), and saves what is on one ("fetch").
pub trait Browser { fn asked(&self, what: &'static str, url: &str) -> impl Future<Output = Value> + Send; }

/// How many posts are kept.
const MANY: usize = 400;
static X_POST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://(?:www\.|mobile\.)?(?:x|twitter)\.com/[A-Za-z0-9_]{1,15}/status/(\d{1,25})").unwrap());
/// Written in full, down to one comment under it, short, or as redd.it.
static REDDIT_POST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://(?:(?:(?:www|old|new|np|i|m)\.)?reddit\.com/(?:r/[A-Za-z0-9_]{2,21}/)?comments|redd\.it)/([a-z0-9]{2,12})").unwrap());
static SUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)reddit\.com/r/([A-Za-z0-9_]{2,21})").unwrap());
/// Two accounts in here can have read something at once.
static KEEPS: Mutex<()> = Mutex::new(());

fn clip(text: &str, n: usize) -> String {
    let s = py::one_spaced(text);
    if s.chars().count() <= n { s } else { format!("{}…", py::cut(&s, n - 1).trim_end()) }
}
fn all(v: &Value) -> impl Iterator<Item = &Value> { v.as_array().into_iter().flatten().filter(|m| m.is_object()) }
/// Without a leading r/ or u/.
fn bare<'a>(name: &'a str, start: &str) -> &'a str { name.strip_prefix(start).unwrap_or(name) }

impl Feed {
    pub fn of(id: &str) -> Option<Feed> { match id { "x" => Some(X), "reddit" => Some(Reddit), _ => None } }
    fn id(self) -> &'static str { match self { X => "x", Reddit => "reddit" } }

    /// A post's own number, the same however a link to it was written.
    pub fn post(self, url: &str) -> Option<String> { match self { X => &X_POST, Reddit => &REDDIT_POST }.captures(url).map(|m| m[1].to_lowercase()) }

    /// The first link to one in a message, without what comes after it.
    pub fn link(self, text: &str) -> Option<String> { match self { X => &X_POST, Reddit => &REDDIT_POST }.find(text).map(|m| m.as_str().to_string()) }

    fn kept(self, p: &Paths) -> PathBuf { p.data.join("cache").join(format!("{}_people", self.id())).join("watched.json") }

    /// One that was read before.
    pub fn read_before(self, p: &Paths, url: &str) -> Option<Value> { people::written(&self.kept(p)).get(self.post(url)?).filter(|v| py::truthy(v)).cloned() }

    /// Whether posts are read at all.
    pub fn reads(self, cfg: &Value) -> bool { get(cfg, &format!("{}.watch.enabled", self.id())).is_none_or(py::truthy) }

    /// What the runner found at a link: the post, and what is said under it.
    pub fn found(self, cfg: &Value, url: &str, r: &Value) -> Option<Value> {
        let or = |v: &Value, other: Value| if py::truthy(v) { v.clone() } else { other };
        let under = get(cfg, &format!("{}.watch.threads", self.id())).is_none_or(py::truthy);
        let mut out;
        match self {
            X => {
                // The first is the post itself.
                let posts = r["posts"].as_array().filter(|a| !a.is_empty())?;
                let head = &posts[0];
                out = json!({ "url": url, "handle": or(&head["handle"], "".into()), "name": or(&head["name"], "".into()), "text": or(&head["text"], "".into()), "media": or(&head["media"], json!([])), "counts": or(&head["counts"], json!({})), "at": or(&head["at"], 0.into()) });
                if under { out["replies"] = posts[1..].iter().take(5).filter(|p| py::truthy(&p["text"])).map(|p| json!({ "handle": p["handle"], "text": p["text"] })).collect() }
            }
            Reddit => {
                let post = Some(&r["post"]).filter(|p| py::truthy(&p["title"]) || py::truthy(&p["text"]))?;
                let sub = SUB.captures(url).map_or("", |m| m.get(1).expect("its name").as_str());
                out = json!({ "url": url, "id": or(&post["id"], self.post(url).into()), "author": or(&post["author"], "".into()), "subreddit": or(&post["subreddit"], sub.into()), "title": or(&post["title"], "".into()), "text": or(&post["text"], "".into()),
                    "media": or(&post["media"], json!([])), "score": or(&post["score"], 0.into()), "comments": or(&post["comments"], 0.into()), "at": or(&post["at"], 0.into()) });
                if under { out["comments_said"] = r["comments"].as_array().into_iter().flatten().take(6).filter(|c| py::truthy(&c["text"])).map(|c| json!({ "author": c["author"], "text": c["text"], "score": c["score"] })).collect() }
            }
        }
        Some(out)
    }

    /// What is on it, when there is something to look at.
    pub fn shown_on_it(found: &Value) -> Option<String> { all(&found["media"]).map(|m| py::text_or_empty(&m["url"])).find(|u| !u.is_empty()) }

    /// Opened and read now, with the first picture or video on it in words, and kept. Nothing: it isn't one, or it would not open.
    pub async fn open(self, by: &(impl Browser + Sync), ai: &Ai, f: &For<'_>, cfg: &Value, url: &str) -> Option<Value> {
        if !self.reads(cfg) || self.post(url).is_none() { return None }
        let mut found = self.found(cfg, url, &by.asked("thread", url).await)?;
        if let Some(on_it) = Feed::shown_on_it(&found) { found["seen"] = Feed::looks(&by.asked("fetch", &on_it).await, ai, f, cfg).await.into() }
        let (p, url, keep) = (ai.paths.clone(), url.to_string(), found.clone());
        let _ = spawn_blocking(move || self.keep(&p, &url, &keep)).await;
        Some(found)
    }

    /// What was saved of a post, in words. "" when nothing was, or nothing can look at it.
    async fn looks(saved: &Value, ai: &Ai, f: &For<'_>, cfg: &Value) -> String {
        let Some(file) = saved["file"].as_str().filter(|f| saved["ok"] == true && !f.is_empty()).map(PathBuf::from) else { return String::new() };
        let (still, most, p) = (matches!(&*ending(&file.to_string_lossy()), "" | "jpg" | "jpeg" | "png" | "webp"), watching::most(cfg), ai.paths.clone());
        let sheet = spawn_blocking(move || {
            let sheet = if still { fs::read(&file).ok().and_then(|f| videos::frames(&[f])) } else { videos::shown(&p, &file, most, false).ok().map(|(sheet, ..)| sheet) };
            // It was only downloaded for this.
            let _ = fs::remove_file(file);
            sheet
        }).await.ok().flatten();
        let Some(sheet) = sheet else { return String::new() };
        watching::in_words(ai, f, &if still { captions::PHOTOS.into() } else { captions::video("") }, &sheet).await
    }

    pub fn keep(self, p: &Paths, url: &str, found: &Value) {
        let (Some(post), _one) = (self.post(url), KEEPS.lock().unwrap_or_else(|e| e.into_inner())) else { return };
        let path = self.kept(p);
        let mut all = match &*people::written(&path) { Value::Object(o) => o.clone(), _ => Map::new() };
        let mut new = found.clone();
        new["at"] = clock::now().into();
        all.insert(post, new);
        if all.len() > MANY {
            let mut old: Vec<(f64, String)> = all.iter().map(|(k, v)| (py::float(&v["at"]).unwrap_or(0.0), k.clone())).collect();
            old.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, k) in &old[..old.len() - MANY] { all.shift_remove(k); }
        }
        let _ = write_whole(&path, Value::from(all).to_string());
    }

    /// 40200 as "40.2K", as X writes it. Reddit writes a small k.
    fn count(self, n: &Value) -> String {
        let n = py::int(n).unwrap_or(0);
        let (small, by, end) = match n.abs() { ..1000 => return n.to_string(), 1000..1_000_000 => ("k", 1e3, "K"), _ => ("m", 1e6, "M") };
        let s = format!("{:.1}", n as f64 / by);
        format!("{}{}", s.strip_suffix(".0").unwrap_or(&s), if self == X { end } else { small })
    }

    /// A post in one line, for the model to read. `lead`: what it is to them.
    pub fn summary(self, found: &Value, lead: &str) -> String {
        let text = |k: &str| py::text_or_empty(&found[k]);
        let some = |k: &str, what: &str| Some(&found[k]).filter(|n| py::truthy(n)).map(|n| format!("{} {what}", self.count(n)));
        let mut of = Vec::new();
        match self {
            X => {
                let who = text("handle");
                of.push(match who.trim_start_matches('@') { "" => "someone".into(), who => format!("@{who}") });
                if py::truthy(&found["counts"]["likes"]) { of.push(format!("{} likes", self.count(&found["counts"]["likes"]))) }
            }
            Reddit => {
                let (who, sub) = (text("author"), text("subreddit"));
                of.push(match bare(&who, "u/") { "" => "someone".into(), who => format!("u/{who}") });
                if !bare(&sub, "r/").is_empty() { of.push(format!("in r/{}", bare(&sub, "r/"))) }
                of.extend(some("score", "upvotes").into_iter().chain(some("comments", "comments")));
            }
        }
        if py::truthy(&found["media"]) { of.push(if all(&found["media"]).any(|m| m["kind"] == "video") { "with a video" } else { "with a picture" }.into()) }
        let mut out = format!("[{lead}, by {}]", of.join(", "));
        let mut add = |before: &str, what: &str, after: &str| if !what.is_empty() { out += &format!(" {before}{what}{after}") };
        if self == Reddit { add("It is titled: \"", py::cut(&py::one_spaced(&text("title")), 300), "\".") }
        add("It says: \"", py::cut(&py::one_spaced(&text("text")), if self == X { 280 } else { 600 }), "\".");
        add("What is in it: ", py::cut(text("seen").trim(), 400), ".");
        // On Reddit what is said under a post is mostly the point of it: it gets more room.
        let under: Vec<String> = match self {
            X => all(&found["replies"]).take(3).map(|r| py::one_spaced(&py::text_or_empty(&r["text"]))).filter(|t| !t.is_empty()).map(|t| format!("\"{}\"", py::cut(&t, 120))).collect(),
            Reddit => all(&found["comments_said"]).map(|c| (py::text_or_empty(&c["author"]), py::one_spaced(&py::text_or_empty(&c["text"])))).filter(|(_, t)| !t.is_empty()).take(4)
                .map(|(who, t)| format!("u/{}: \"{}\"", bare(if who.is_empty() { "someone" } else { &who }, "u/"), py::cut(&t, 160))).collect(),
        };
        add("Underneath, people are saying: ", &under.join("; "), ".");
        out
    }

    /// What is known of somebody, for a message from them. A new post of theirs is news once.
    pub fn known(self, p: &Paths, on: &Platform, account: u32, chat: &str) -> String {
        let all = people::contacts(p, on, account);
        let (them, who) = (&all[chat], people::handle(on, chat).unwrap_or_default());
        if !py::truthy(them) && who.is_empty() { return String::new() }
        let url = py::text_or_empty(&them["newest"]);
        let newest = Some(&url).filter(|u| !u.is_empty()).and_then(|u| self.read_before(p, u));
        let path = p.data.join("cache").join(on.people).join(format!("told_{account}.json"));
        let told = people::written(&path);
        let new = !url.is_empty() && told[chat] != *url;
        if new {
            let mut told = told.as_object().cloned().unwrap_or_default();
            told.insert(chat.into(), url.into());
            let _ = write_whole(&path, Value::from(told).to_string());
        }
        self.who_they_are(them, &who, newest.as_ref(), new && py::truthy(&them["posts_at"]))
    }

    fn who_they_are(self, them: &Value, who: &str, newest: Option<&Value>, news: bool) -> String {
        let text = |k: &str| py::text_or_empty(&them[k]);
        let who = if self == X { who.trim_start_matches('@') } else { bare(who.trim_start_matches('@'), "u/") };
        if who.is_empty() { return String::new() }
        let has = |k: &str| py::truthy(&them[k]);
        let mut of = Vec::new();
        match self {
            X => {
                let name = text("name").trim().to_string();
                of.push(if name.is_empty() || name.to_lowercase().trim_start_matches('@') == who { format!("@{who}") } else { format!("@{who} ({})", clip(&name, 40)) });
                if has("followers") { of.push(format!("{} followers", self.count(&them["followers"]))) }
                if has("verified") { of.push("verified".into()) }
                if has("private") { of.push("a private account".into()) }
            }
            Reddit => {
                of.push(format!("u/{who}"));
                if has("karma") { of.push(format!("{} karma", self.count(&them["karma"]))) }
                if has("years") { of.push(format!("on Reddit {} years", text("years"))) }
                if has("moderates") { of.push("a moderator".into()) }
            }
        }
        let (head, bio) = match self { X => ("THEIR X", "Their bio"), Reddit => ("THEIR REDDIT", "Their about") };
        let mut out = format!("{head}: {}.", of.join(", "));
        let about = clip(&text("bio"), 200);
        if !about.is_empty() { out += &format!(" {bio}: \"{about}\".") }
        if let Some(post) = newest.filter(|n| ["text", "seen"].iter().any(|k| py::truthy(&n[*k])) || self == Reddit && py::truthy(&n["title"])) {
            out += &format!(" {}", self.summary(post, "their newest post").trim_matches(['[', ']']));
            if news { out += " They posted it since you last talked: you can bring it up if it fits, the way somebody who saw it would, without making a thing of it." }
        }
        out + " Only use any of this if it fits; never recite it."
    }

    /// How somebody is answered where everyone can read it. `url`: the post it is under.
    pub fn in_public(self, url: &str) -> String {
        match self {
            X => "You are answering in public on X, under a post. Anyone can read it. Keep it to a line or two, in your own voice, and answer the person rather than the room. No hashtags, no thread of your own, nothing that reads like a brand.".into(),
            Reddit => {
                let sub = SUB.captures(url).map_or(String::new(), |m| format!(" in r/{}", &m[1]));
                format!("You are answering in public on Reddit{sub}, under a post. Anyone can read it, and it stays there. Keep it to a line or two, in your own voice, and answer the person rather than the room. No hashtags, no sign-off, nothing that reads like a brand or like an assistant.")
            }
        }
    }

    /// How to write under a post nobody asked it about: only when there is something to add.
    pub fn under_a_post(found: &Value) -> String {
        let (title, sub) = (clip(&py::text_or_empty(&found["title"]), 200), py::text_or_empty(&found["subreddit"]));
        let sub = if sub.is_empty() { "a subreddit".into() } else { format!("r/{}", bare(&sub, "r/")) };
        let title = if title.is_empty() { title } else { format!(" The post is titled: \"{title}\".") };
        format!("You are writing one comment under somebody's post in {sub}. Say something you would actually say: answer what they asked, or add the one thing you know that the thread does not have yet. If you have nothing to add, say nothing. No sign-off, no 'hope this helps', no hashtags, no emoji.{title}")
    }

    fn most(self) -> usize { if self == X { 270 } else { 1200 } }

    /// An answer as it goes up: in one piece, without the name in front, which the site puts there itself.
    pub fn answer(self, text: &str) -> String {
        let s = py::one_spaced(text);
        let mut s = &s[..];
        let named = |s: &str| s.starts_with('@') || self == Reddit && ["u/", "/u/"].iter().any(|n| s.get(..n.len()).is_some_and(|h| h.eq_ignore_ascii_case(n)));
        while named(s) { s = s.split_once(' ').map_or("", |(_, rest)| rest) }
        clip(s.trim().trim_matches('"'), self.most())
    }

    /// A comment as it goes up: no hashtags at its end, and none of the ways a model says goodbye.
    pub fn comment(self, text: &str) -> String {
        const BYE: [&str; 8] = ["hope this helps", "hope that helps", "let me know if", "feel free to ask", "good luck!", "happy to help", "tl;dr:", "edit:"];
        let s = py::one_spaced(text);
        let mut s = s.trim_matches('"').to_string();
        while s.ends_with('#') || s.rsplit_once(' ').is_some_and(|(_, last)| last.starts_with('#')) { s = s.rsplit_once(' ').map_or(String::new(), |(rest, _)| rest.trim_end().into()) }
        for bye in BYE {
            let Some(at) = s.to_ascii_lowercase().rfind(bye) else { continue };
            // Only where it is the last thing said, and the sentence before it keeps its stop.
            if s[at..].chars().count() < 120 { s.truncate(at); s.truncate(s.trim_end_matches([' ', ',', '-', '\u{2014}']).len()) }
        }
        clip(&s, self.most())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_a_post() {
        assert_eq!(X.post("see https://mobile.twitter.com/sam_r/status/20?s=1").as_deref(), Some("20"));
        assert_eq!(X.post("https://x.com/sam"), None);
        for url in ["https://www.reddit.com/r/cooking/comments/1ABc2de/my_soup/", "https://old.reddit.com/comments/1abc2de", "https://redd.it/1abc2de"] { assert_eq!(Reddit.post(url).as_deref(), Some("1abc2de")) }
        assert_eq!(Reddit.post("https://www.reddit.com/r/cooking/"), None);
    }

    #[test]
    fn a_post_in_a_line() {
        let x = json!({ "handle": "@sam", "counts": { "likes": 40200 }, "media": [{ "kind": "photo", "url": "u" }], "text": "look  at\nthis", "seen": "A cat.", "replies": [{ "text": "aw" }, { "text": "" }, { "text": "nice one" }] });
        assert_eq!(X.summary(&x, "the post"), "[the post, by @sam, 40.2K likes, with a picture] It says: \"look at this\". What is in it: A cat.. Underneath, people are saying: \"aw\"; \"nice one\".");
        let r = json!({ "author": "u/ursula", "subreddit": "running", "score": 1000, "comments": 2_500_000, "title": "shoes", "comments_said": [{ "author": "", "text": "same" }] });
        assert_eq!(Reddit.summary(&r, "the post"), "[the post, by u/ursula, in r/running, 1k upvotes, 2.5m comments] It is titled: \"shoes\". Underneath, people are saying: u/someone: \"same\".");
        assert_eq!(Feed::shown_on_it(&x).as_deref(), Some("u"));
    }

    #[test]
    fn who_somebody_is() {
        let them = json!({ "name": "Sam R", "followers": 999, "verified": true, "bio": "runs  a lot", "karma": 40200, "years": 3 });
        assert_eq!(X.who_they_are(&them, "sam_r", None, false), "THEIR X: @sam_r (Sam R), 999 followers, verified. Their bio: \"runs a lot\". Only use any of this if it fits; never recite it.");
        assert_eq!(Reddit.who_they_are(&them, "u/ursula", Some(&json!({ "title": "t", "author": "ursula" })), true), "THEIR REDDIT: u/ursula, 40.2k karma, on Reddit 3 years. Their about: \"runs a lot\". their newest post, by u/ursula] It is titled: \"t\". They posted it since you last talked: you can bring it up if it fits, the way somebody who saw it would, without making a thing of it. Only use any of this if it fits; never recite it.");
        assert_eq!(X.who_they_are(&them, "", None, false), "");
    }

    #[test]
    fn what_goes_up() {
        assert_eq!(X.answer("@sam @lou  \"that is fair\""), "that is fair");
        assert_eq!(X.answer("@sam"), "");
        assert_eq!(X.answer(&"a".repeat(300)).chars().count(), 270);
        assert_eq!(Reddit.answer("/U/sam ok u/lou"), "ok u/lou");
        assert_eq!(Reddit.comment("Try salting it first. Hope this helps! #cooking #soup"), "Try salting it first.");
        assert_eq!(Reddit.comment("\"Just salt it.\""), "Just salt it.");
        assert_eq!(Reddit.comment("#"), "");
        assert!(Reddit.in_public("https://www.reddit.com/r/running/comments/1a/").starts_with("You are answering in public on Reddit in r/running, under"));
        assert!(Feed::under_a_post(&json!({ "title": "shoes", "subreddit": "r/running" })).contains("post in r/running. Say") );
    }
}
