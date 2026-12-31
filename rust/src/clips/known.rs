//! What the persona knows of TikTok or Instagram beyond its messages there (app/utils/tiktoksocial.py, instagramsocial.py): who
//! somebody is and what they put up, whose story it saw, what it came across today, what it writes where everyone can read it, and
//! something to send to whoever asks for one. It is read from what the runner wrote down and from what was watched.
use super::{Eyes, clip, count, instagram, tiktok};
use crate::{accounts::Platform, clock, config::get, paths::{Paths, write_whole}, people, personas, py};
use regex_lite::Regex;
use serde_json::{Map, Value};
use std::{path::PathBuf, sync::{Arc, LazyLock, Mutex}};

#[derive(Clone, Copy, PartialEq)]
pub enum Clips { TikTok, Instagram }
use Clips::{Instagram, TikTok};

/// Somebody asks for one: "send me a tiktok", "got any good reels?", "envoie moi un reel".
static WANTS_TIKTOK: LazyLock<Regex> = LazyLock::new(|| wants(r"tik\s?toks?"));
static WANTS_REEL: LazyLock<Regex> = LazyLock::new(|| wants(r"(?:reels?|insta(?:gram)?s?)"));
fn wants(what: &str) -> Regex {
    Regex::new(&format!(r"(?i)\b(?:send|show|share|drop|give|got|have|any|envoie|envoies|envoyer|montre|montres|partage|balance|t['’]?as|tu as)\b[^.?!\n]{{0,30}}\b{what}\b")).unwrap()
}
/// One account sends something while another does.
static SENDS: Mutex<()> = Mutex::new(());
const DAY: f64 = 86400.0;

fn text(v: &Value, k: &str) -> String { py::text_or_empty(&v[k]) }
fn at(v: &Value) -> f64 { py::float(&v["at"]).unwrap_or(0.0) }
fn or(v: String, other: impl Into<String>) -> String { if v.is_empty() { other.into() } else { v } }
fn watched(w: &Value) -> bool { ["seen", "said"].iter().any(|k| py::truthy(&w[*k])) }

impl Clips {
    pub fn of(id: &str) -> Option<Clips> { match id { "tiktok" => Some(TikTok), "instagram" => Some(Instagram), _ => None } }
    fn id(self) -> &'static str { match self { TikTok => "tiktok", Instagram => "instagram" } }

    pub async fn watch(self, eyes: &Eyes<'_>, url: &str) -> Option<Value> { match self { TikTok => tiktok::watch(eyes, url).await, Instagram => instagram::watch(eyes, url).await } }
    pub fn summary(self, w: &Value, lead: &str) -> String { match self { TikTok => tiktok::summary(w, lead, false), Instagram => instagram::summary(w, lead, false) } }
    /// One that was watched, by its number.
    fn had(self, p: &Paths, id: &str) -> Option<Value> { match self { TikTok => &tiktok::SHELF, Instagram => &instagram::SHELF }.had(p, id) }

    fn file(self, p: &Paths, name: &str) -> PathBuf { p.data.join("cache").join(format!("{}_people", self.id())).join(name) }

    /// Somebody who writes to it: who they are there, and what it saw there today itself.
    pub fn known(self, p: &Paths, on: &Platform, account: u32, chat: &str) -> String {
        let all = people::contacts(p, on, account);
        let (them, who) = (&all[chat], people::handle(on, chat).unwrap_or_default());
        let them = if who.is_empty() { String::new() } else {
            // TikTok's is a number, Instagram's a link.
            let newest = text(them, "newest");
            let seen = if self == Instagram { instagram::key(&newest) } else { newest.clone() };
            let (seen, story) = (self.had(p, &seen), if self == Instagram { self.had(p, &text(them, "story_seen")) } else { None });
            let path = self.file(p, &format!("told_{account}.json"));
            let told = people::written(&path);
            let new = !newest.is_empty() && told[chat] != *newest;
            if new {
                let mut told = told.as_object().cloned().unwrap_or_default();
                told.insert(chat.into(), newest.into());
                let _ = write_whole(&path, Value::from(told).to_string());
            }
            self.who_they_are(them, &who, seen.as_ref(), new && py::truthy(&them["posts_at"]), story.as_ref())
        };
        [them, self.saw_today(p, account)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// `news`: they put up their newest since they were last talked to.
    fn who_they_are(self, them: &Value, who: &str, newest: Option<&Value>, news: bool, story: Option<&Value>) -> String {
        let (name, has) = (text(them, "name").trim().to_string(), |k: &str| py::truthy(&them[k]));
        let mut of = vec![if name.is_empty() || name.to_lowercase().trim_start_matches('@') == who { format!("@{who}") } else { format!("@{who} ({})", clip(&name, 40)) }];
        if has("followers") { of.push(format!("{} followers", count(py::int(&them["followers"]).unwrap_or(0)))) }
        if has("verified") { of.push("verified".into()) }
        if self == Instagram && has("private") { of.push("a private account".into()) }
        let mut out = format!("THEIR {}: {}.", self.id().to_uppercase(), of.join(", "));
        let bio = clip(&text(them, "bio"), 200);
        if !bio.is_empty() { out += &format!(" Their bio: \"{bio}\".") }
        let posts: Vec<String> = them["posts"].as_array().into_iter().flatten().filter(|p| p.is_object()).take(3).map(|p| {
            let mut one = Some(text(p, "caption")).filter(|c| !c.is_empty()).map_or("one with no caption".into(), |c| format!("\"{}\"", clip(&c, 90)));
            match self {
                TikTok => {
                    if py::truthy(&p["views"]) { one += &format!(" ({} views)", py::text(&p["views"])) }
                    if py::truthy(&p["pinned"]) { one += " (pinned)" }
                }
                Instagram => if p["kind"] == "reel" { one += " (a reel)" },
            }
            one
        }).collect();
        if !posts.is_empty() { out += &format!(" Their latest posts: {}.", posts.join("; ")) }
        if let Some(post) = newest.filter(|n| watched(n)) {
            out += &format!(" {}", self.summary(post, if self == TikTok { "their newest TikTok" } else { "their newest post" }).trim_matches(['[', ']']));
            if news { out += " They posted it since you last talked: you can bring it up if it fits, the way a friend who saw it would, without making a thing of it." }
        }
        if let Some(seen) = story.and_then(|s| ["seen", "caption"].iter().map(|k| text(s, k)).find(|t| !t.is_empty())) {
            out += &format!(" YOU SAW THEIR STORY today: {}. They can see that you watched it, so bringing it up is natural; only do it if the conversation goes there.", clip(&seen, 180))
        }
        out + " Only use any of this if it fits; never recite it."
    }

    /// What the account came across, on For You or in Reels: { id, url, handle, caption, liked, at }, the newest last.
    fn seen(self, p: &Paths, account: u32) -> Arc<Value> { people::written(&self.file(p, &format!("seen_{account}.json"))) }

    /// Some of what it really watched today, so that it has something to talk about.
    fn saw_today(self, p: &Paths, account: u32) -> String {
        let (all, now) = (self.seen(p, account), clock::now());
        let some: Vec<String> = all.as_array().into_iter().flatten().rev().filter(|v| py::truthy(&v["id"]) && now - at(v) <= DAY).filter_map(|v| {
            let w = self.had(p, &text(v, "id")).filter(|w| py::truthy(&w["seen"]))?;
            let who = or(or(text(&w, "author"), text(v, "handle")), "someone");
            Some(format!("@{who}'s {}: {}{}", if self == TikTok { "video" } else { "reel" }, clip(&text(&w, "seen"), 160), if py::truthy(&v["liked"]) { " (you liked it)" } else { "" }))
        }).take(3).collect();
        if some.is_empty() { return String::new() }
        let (on, by) = match self { TikTok => ("TIKTOK", "For You"), Instagram => ("INSTAGRAM", "Reels") };
        format!("THINGS YOU SAW ON {on} TODAY, scrolling {by}: {}. Bring one up only if the conversation goes there.", some.join(" | "))
    }

    /// How to write under somebody's post. `why` it does.
    pub fn under_a_post(self, why: &str) -> String {
        let (what, theirs, tags) = match (self, why) {
            (TikTok, "sent") => ("a TikTok someone sent you", "video", ""), (TikTok, "theirs") => ("the newest TikTok of someone you talk to", "video", ""), (TikTok, "foryou") => ("a TikTok on your For You", "video", ""), (TikTok, _) => ("a TikTok", "video", ""),
            (_, "sent") => ("a reel someone sent you", "post", " else"), (_, "theirs") => ("the newest post of someone you talk to", "post", " else"), (_, "reels") => ("a reel on your Reels", "post", " else"), (_, "mine") => ("one of your own posts", "post", " else"), _ => ("an Instagram post", "post", " else"),
        };
        let everyone = if tags.is_empty() { "everyone watching" } else { "everyone else" };
        format!("PUBLIC COMMENT: you are writing a comment under {what}, in public, where the person who posted it and {everyone} can read it. The message is what the {theirs} is, as you watched it. Write one short, natural comment about the {theirs} itself, the kind people leave under {theirs}s. No hashtags, no @mentions, nothing private, nothing from your DMs.")
    }

    /// How somebody is answered who wrote under a post of its own.
    pub fn in_public(self) -> String {
        let (name, what) = match self { TikTok => ("TikTok", "videos"), Instagram => ("Instagram", "posts") };
        format!("PUBLIC COMMENT: this is a comment under one of your own {name} {what}, and your answer goes under it in public, where everyone can read it. Answer the way a creator answers their comments: one short, natural line. Nothing private, nothing you would only say in a DM.")
    }

    /// Whether it sends one to whoever asks, and this asks.
    pub fn is_asked(self, cfg: &Value, said: &str) -> bool {
        get(cfg, &format!("{}.share.enabled", self.id())).is_some_and(py::truthy) && match self { TikTok => &WANTS_TIKTOK, Instagram => &WANTS_REEL }.is_match(said)
    }

    /// One to send somebody (`to`): out of what the accounts with this persona came across in the last three days and it didn't send
    /// them yet. One it liked before others, then the newest.
    pub fn to_send(self, p: &Paths, persona: &str, to: &str) -> Option<Value> {
        let (given, now) = (personas::assigned(p), clock::now());
        let mut from: Vec<u32> = std::fs::read_dir(self.file(p, "")).ok()?.flatten().filter_map(|e| e.file_name().to_str()?.strip_prefix("seen_")?.strip_suffix(".json")?.parse().ok()).collect();
        from.retain(|n| given.get(&format!("{}_{n}", self.id())).map_or(personas::DEFAULT, |id| id) == persona);
        from.sort_unstable();
        let sent = people::written(&self.file(p, "shared.json"));
        let sent: Vec<&str> = sent[to].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mut best: Option<Value> = None;
        for n in from {
            for v in self.seen(p, n).as_array().into_iter().flatten() {
                if !py::truthy(&v["id"]) || !py::truthy(&v["url"]) || now - at(v) >= 3.0 * DAY || sent.contains(&&*text(v, "id")) { continue }
                let rank = |v: &Value| (py::truthy(&v["liked"]), at(v));
                if best.as_ref().is_none_or(|b| rank(v) > rank(b)) { best = Some(v.clone()) }
            }
        }
        best
    }

    /// Tells the model that this goes out right after what it says.
    pub fn sending(self, p: &Paths, one: &Value) -> String {
        let what = match self.had(p, &text(one, "id")).filter(watched) {
            Some(w) => self.summary(&w, "it").trim_matches(['[', ']']).to_string(),
            None => format!("it is by @{}{}", or(text(one, "handle"), "someone"), Some(text(one, "caption")).filter(|c| !c.is_empty()).map(|c| format!(", captioned \"{}\"", clip(&c, 120))).unwrap_or_default()),
        };
        let (big, name, small) = match self { TikTok => ("TIKTOK", "TikTok", "video"), Instagram => ("REEL", "Instagram", "reel") };
        format!("YOU ARE SENDING THEM A {big}: they asked for one, and right after this reply you send them one you saw on {name}: {what} Say something short to go with it, as you would when sending a friend a {small}. Do not paste a link: it goes on its own.")
    }

    pub fn was_sent(self, p: &Paths, to: &str, id: &str) {
        let _one = SENDS.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.file(p, "shared.json");
        let mut all: Map<String, Value> = people::written(&path).as_object().cloned().unwrap_or_default();
        let mut theirs = all.get(to).and_then(Value::as_array).cloned().unwrap_or_default();
        theirs.push(id.into());
        theirs.drain(..theirs.len().saturating_sub(50));
        all.insert(to.into(), theirs.into());
        while all.len() > 500 { let Some(first) = all.keys().next().cloned() else { break }; all.shift_remove(&first); }
        let _ = write_whole(&path, Value::from(all).to_string());
    }
}

/// A comment as it goes up: its first line, short, and without the #s and @s that would become links there.
pub fn comment(said: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let line = said.trim().split('\n').next().unwrap_or("");
    let (mut out, mut before, mut left) = (String::new(), ' ', line.chars().peekable());
    while let Some(c) = left.next() {
        let tag = matches!(c, '#' | '@') && !word(before) && left.peek().is_some_and(|n| word(*n) || *n == '.');
        before = c;
        if !tag { out.push(c); continue }
        while let Some(n) = left.next_if(|n| word(*n) || *n == '.') { before = n }
    }
    py::cut(closed_up(&out).trim_matches([' ', '-']), 150).trim().into()
}

/// Several blanks in a row are one.
fn closed_up(s: &str) -> String {
    let (mut out, mut blanks) = (String::new(), String::new());
    for c in s.chars() {
        if c.is_whitespace() { blanks.push(c); continue }
        if blanks.chars().nth(1).is_some() { out.push(' ') } else { out += &blanks }
        blanks.clear();
        out.push(c);
    }
    out + if blanks.chars().nth(1).is_some() { " " } else { &blanks }
}

/// How to write its Note, the line above its name on Instagram.
pub fn about_a_note(mood: &str) -> String {
    let mood = if mood.is_empty() { ".".into() } else { format!(". Your mood right now is {mood}.") };
    format!("YOUR INSTAGRAM NOTE: you are writing the little note that sits above your name in everyone's inbox for the next day. At most 60 characters, one line, no quotes and no hashtags: a thought, a mood, a lyric, something you would actually put there{mood}")
}
/// One as it goes up.
pub fn note(said: &str) -> String {
    let line = said.trim().split('\n').next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
    py::cut(&closed_up(line), 60).trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn who_asks_for_one() {
        for (said, tiktok, reel) in [("send me a tiktok", true, false), ("got any good reels?", false, true), ("t’as un tik tok pour moi", true, false), ("envoie moi un reel stp", false, true), ("i saw that tiktok", false, false),
            ("send it. nice tiktok", false, false), ("show me your instagram", false, true), ("have you ever thought about what comes after a tiktok", false, false), ("resend a tiktok", false, false)] {
            assert_eq!((WANTS_TIKTOK.is_match(said), WANTS_REEL.is_match(said)), (tiktok, reel), "{said}");
        }
    }
    #[test]
    fn as_it_goes_up() {
        for (said, up) in [("so good #fyp #cats  lol", "so good lol"), (" @sam.r you win\nand more", "you win"), ("me@home c#a # @", "me@home c#a # @"), ("- wow -", "wow"), ("#a#b", "#b"), ("", "")] { assert_eq!(comment(said), up, "{said}") }
        assert_eq!(comment(&"ha ".repeat(90)).chars().count(), 149);
        for (said, up) in [("\"sleepy  today\"\nx", "sleepy today"), ("'ok'", "ok")] { assert_eq!(note(said), up) }
    }
}
