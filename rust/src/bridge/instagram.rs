//! Instagram's side of the bridge (app/platforms/snapchat/instagram_runner.js): its messages, the stories, Reels and posts it looks
//! at, and what it says in public. All that others see of it is off until it is switched on, and counted for the day.
use super::{Bridge, desk::{self, Desk, Place, Start, Who, described}, feeds::some_id, habits::Habits, web::Set};
use crate::{clock, py, sites::{instagram::{self, Instagram, TABLE, chat_with, is_story, on_instagram, post_in, user_of}, seat::Feed}};
use serde_json::{Value, json};
use std::{collections::HashSet, path::{Path, PathBuf}, sync::Arc};

/// What it is to do beside its habits: instagram:, and what .env says over it.
struct Want {
    /// Who it follows, and who may follow it.
    follows: bool, lets_in: bool,
    voice: bool,
    stories: bool, answers_stories: bool,
    notes: bool, note_hours: f64,
}

impl Want {
    fn of(s: &Set) -> Self {
        Want {
            follows: s.on("FOLLOW_BACK", false), lets_in: s.on("ACCEPT_FOLLOW_REQUESTS", false), voice: s.on("VOICE_NOTES", false),
            stories: s.on("STORIES_WATCH", true), answers_stories: s.on("STORIES_REPLY", false),
            notes: s.on("NOTES", false), note_hours: s.n("NOTES_HOURS", 12.0).max(1.0),
        }
    }
}

/// What only Instagram has.
pub(super) struct OnInstagram { w: Want, ringing: HashSet<String> }
type Here = Desk<OnInstagram>;

impl Bridge {
    pub(super) async fn instagram(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (start, w) = self.aside(move |b| {
            let set = b.web_set(&cfg);
            let (want, pace) = desk::Want::of(&set, 12.0, 10.0, (20.0, 60.0, 20.0));
            let limit = |k: &str, or: f64| set.n(k, or) as i64;
            let limits = vec![("likes", limit("LIKES_PER_DAY", 20.0)), ("comments", limit("COMMENTS_PER_DAY", 3.0)), ("reels", limit("REELS_SESSIONS", 3.0)), ("posts", limit("POSTS_PER_DAY", 3.0)), ("stories", limit("STORIES_PER_DAY", 2.0)), ("story_replies", limit("STORY_REPLIES_PER_DAY", 3.0))];
            let (me, w) = (instagram::user(&set.own("USERNAME").unwrap_or_default()), Want::of(&set));
            (Start { habits: Habits::of(&set, ("REELS", 10.0), 8.0, "COMMENTS_POSTS"), set, want, pace, me, limits }, w)
        }).await;
        self.sits_at(start, &TABLE, OnInstagram { w, ringing: HashSet::new() }).await
    }
}

impl Place for OnInstagram {
    type Site = Instagram;
    const PUBLIC: &'static [&'static str] = &["comment", "post_comment", "story_reply", "note"];
    const OWN: &'static [&'static str] = &[];
    const OPENS: bool = true;

    /// Whose chats are whose, from the last time. Some were once only made up from a name on the list: those go.
    async fn begins(d: &mut Here) {
        let all = d.b.aside(|b| { b.contacts(|all| { let n = all.len(); all.retain(|id, c| !made_up(id, c)); (all.len() != n).then_some(()) }); crate::people::written(&b.known_in("contacts")).as_object().cloned().unwrap_or_default() }).await;
        for (id, c) in &all { d.r.learns(id, &py::text_or_empty(&c["name"]), &room_of(c)) }
    }
    fn ready(d: &mut Here) -> String {
        for (what, least, most) in [("follows", 600.0, 600.0), ("comments", 180.0, 180.0), ("theirs", 120.0, 120.0), ("stories", 240.0, 240.0), ("note", 300.0, 300.0), ("reels", 1200.0, 3600.0), ("active", 60.0, 60.0)] { d.turns.later(what, d.between(least, most)) }
        String::new()
    }
    async fn who(d: &mut Here) -> Result<Who, String> {
        let me = d.r.me.clone();
        let p = d.r.profile(&me).await?;
        let card = json!({ "username": p["username"], "display_name": p["name"], "bio": p["bio"], "followers": p["followers"], "following": p["following"], "posts": p["posts"], "verified": p["verified"], "private": p["private"] });
        Ok(Who { card, picture: py::text_or_empty(&p["avatar"]) })
    }

    fn offers(d: &Here) -> Value { json!({ "photo": d.r.takes.0, "voice": d.r.takes.1 && d.p.w.voice }) }
    fn is_for_it(d: &Here, text: &str) -> bool { d.h.is_named(text) }
    fn in_words(m: &Value) -> String { in_words(m) }

    async fn sees(d: &mut Here, rows: &[Value]) {
        let now: HashSet<String> = rows.iter().filter(|r| r["calling"] == true).map(|r| py::text_or_empty(&r["chat"])).filter(|c| !c.is_empty()).collect();
        let was = std::mem::replace(&mut d.p.ringing, now.clone());
        if was == now { return }
        d.b.aside(move |b| { for c in now.difference(&was) { b.call(c, "ringing") } for c in was.difference(&now) { b.call(c, "ended") } }).await
    }
    /// Who they are, once a week, before they are answered; and when they last wrote.
    async fn meets(d: &mut Here, chat: &str) {
        let p = if d.is_known(chat) { None } else { d.r.profile(&user_of(chat)).await.ok() };
        d.has_met(chat, p).await
    }

    async fn goes_out(d: &mut Here) {
        let quiet = d.is_quiet().await;
        if d.h.requests && d.turns.due("requests", 300.0) && let Err(why) = d.requests().await { d.b.warn(&format!("Message requests: {why}")) }
        if (d.p.w.follows || d.p.w.lets_in) && !d.w.dry && d.turns.due("follows", d.between(1800.0, 4200.0)) && let Err(why) = d.follows_back().await { d.b.warn(&format!("Followers: {why}")) }
        if d.h.comments && d.is_calm(d.h.hourly) && d.turns.due("comments", d.between(480.0, 960.0)) && let Err(why) = d.comments().await { d.b.warn(&format!("Comments: {why}")) }
        if d.h.posts && d.turns.due("theirs", d.between(240.0, 480.0)) && let Err(why) = d.reads_theirs().await { d.b.warn(&format!("What they posted: {why}")) }
        if d.p.w.stories && !quiet && !d.w.dry && d.turns.due("stories", d.between(360.0, 720.0)) && let Err(why) = d.watches_theirs().await { d.b.warn(&format!("Their stories: {why}")) }
        d.takes_to_one().await;
        if d.p.w.notes && !quiet && d.turns.due("note", d.p.w.note_hours * 3600.0 * d.between(0.8, 1.2)) { d.asks_for_a_note().await }
        if d.h.night.is_some() && d.turns.due("active", 600.0) { d.is_seen().await }
        if d.h.feed && !quiet && !d.h.is_scrolling() && d.budget.allows("reels") && d.turns.due("reels", d.between(5400.0, 14_400.0)) { d.begins_to_scroll() }
        d.scrolls_on().await
    }

    async fn was_sent(d: &mut Here, chat: &str, links: Vec<String>) {
        for url in links.iter().filter(|l| on_instagram(l)) { d.was_shown(url, chat) }
    }

    fn may(d: &mut Here, kind: &str) -> bool {
        match kind { "comment" => d.is_calm(d.h.hourly), "post_comment" => d.budget.allows("comments") && !d.turns.waits("public"), "story_reply" => d.budget.allows("story_replies") && !d.turns.waits("public"), _ => !d.turns.waits("public") }
    }
    async fn answers(d: &mut Here, kind: &str, url: &str, text: &str, one: &Value) -> Result<(), String> {
        let words = py::one_spaced(text);
        match kind {
            "comment" => d.r.comments_on(url, Some(&json!({ "username": one["comment"]["username"], "text": one["comment"]["text"] })), py::cut(&words, 150)).await,
            "post_comment" => d.r.comments_on(url, None, py::cut(&words, 150)).await,
            "story_reply" => d.r.stories(&user_of(&py::text_or_empty(&one["chat"])), 1, Some((url, py::cut(&words, 300), ""))).await.map(drop),
            _ => d.r.notes(py::cut(&words, 60)).await,
        }
    }
    async fn answered(d: &mut Here, kind: &str, _: &str, why: Option<&str>) {
        if why.is_some() { return }
        match kind { "comment" => d.answered.push(clock::now()), "post_comment" => d.budget.spends("comments"), "story_reply" => d.budget.spends("story_replies"), _ => {} }
    }
    async fn posts(_: &mut Here, _: &Value) {}

    async fn does(d: &mut Here, op: &str, with: &Value) -> Result<Value, String> {
        let text = |k: &str| py::text_or_empty(&with[k]);
        let (chat, url, who) = (text("chat"), text("url"), user_of(&text("chat")));
        let dry = d.w.dry || py::truthy(&with["dry_run"]);
        let done = || json!({ "ok": true, "dry": true });
        Ok(match op {
            "friends" => d.who_asks().await?,
            "friend" => d.answers_one(with).await?,
            "add_friend" | "follow" => { let new = d.r.follows(&Some(text("username")).filter(|u| !u.is_empty()).unwrap_or_else(|| text("name"))).await?; if new { json!({ "ok": true }) } else { json!({ "ok": true, "already": true }) } }
            "note" => match text("text").trim() {
                "" => { d.asks_for_a_note().await; json!({ "ok": true, "asked": true }) }
                _ if dry => done(),
                words => { d.r.notes(py::cut(words, 60)).await?; json!({ "ok": true, "note": py::cut(words, 60) }) }
            },
            // Any account may be asked for what is in a post, to have it watched.
            "fetch" => {
                if !is_story(&url) && (post_in(&url).is_empty() || !on_instagram(&url)) { return Err("not an Instagram link".into()) }
                let m = d.r.media(&url).await?;
                let file = d.b.keeps_file(m.data, &m.kind).await?;
                json!({ "ok": true, "file": file.to_string_lossy(), "kind": if m.video { "video" } else { "photo" }, "facts": m.facts })
            }
            "posts" => { let all = d.r.posts_of(&who, 9).await?; d.has_these(&chat, &all, true).await; json!({ "ok": true, "posts": all }) }
            "stories" => { let p = d.r.profile(&who).await?; json!({ "ok": true, "story": p["has_story"], "username": who, "private": p["private"] }) }
            "story" => {
                let (words, emoji) = (text("text"), text("emoji"));
                let answers = text("action") != "watch" && !(words.is_empty() && emoji.is_empty());
                if answers && !d.budget.allows("story_replies") { return Err(format!("Already {} story replies today, the most Settings allows", d.budget.used("story_replies"))) }
                if dry { return Ok(done()) }
                let seen = d.r.stories(&who, if answers { 1 } else { 5 }, answers.then_some(("", &*words, &*emoji))).await?;
                if answers { d.budget.spends("story_replies") }
                d.saw_theirs(&chat, &seen).await;
                json!({ "ok": true, "seen": seen })
            }
            "media" => {
                if !on_instagram(&url) || post_in(&url).is_empty() { return Err("That is not an Instagram post".into()) }
                if dry { return Ok(done()) }
                match &*text("action") {
                    what @ ("like" | "save") => {
                        if !d.r.presses(&url, what, (800.0, 1200.0)).await? { return Ok(json!({ "ok": true, "already": true })) }
                        if what == "like" { d.budget.spends("likes") }
                    }
                    "comment" => { d.r.comments_on(&url, None, py::cut(&py::one_spaced(&text("text")), 150)).await?; d.budget.spends("comments") }
                    what => return Err(format!("unknown action {what}")),
                }
                json!({ "ok": true })
            }
            "reels" => { d.begins_to_scroll(); json!({ "ok": true, "started": true }) }
            "out" => { let mut all = d.out(); all["busy"] = if d.h.is_scrolling() { "scrolling Reels".into() } else { json!(false) }; all }
            "post" => {
                let (file, words, story) = (PathBuf::from(text("file")), text("caption"), text("as") == "story");
                let of = if story { "stories" } else { "posts" };
                if !d.budget.allows(of) { return Err(format!("Already {} {of} today, the most Settings allows", d.budget.used(of))) }
                if !file.is_file() { return Err("That file is not on this computer any more".into()) }
                if dry { return Ok(done()) }
                let at = d.puts_up(&file, &words, story).await?;
                d.budget.spends(of);
                json!({ "ok": true, "url": at })
            }
            _ => return Err(format!("unknown request {op}")),
        })
    }
}

impl Here {
    /// The story of one of those who wrote lately. Nobody's is looked at again for five hours.
    async fn watches_theirs(&mut self) -> Result<(), String> {
        let due: Vec<String> = self.wrote_lately(3.0).into_iter().map(|(id, _)| id).filter(|id| clock::now() - self.is_done("stories", &user_of(id)) > 5.0 * 3600.0).take(5).collect();
        for chat in due {
            let who = user_of(&chat);
            if !self.r.profile(&who).await.is_ok_and(|p| p["has_story"] == true) {
                // There may be one in half an hour.
                self.has_done("stories", &who, clock::now() - 4.5 * 3600.0);
                self.r.hand.rest(900.0, 2100.0).await;
                continue
            }
            let seen = self.r.stories(&who, 5, None).await?;
            self.saw_theirs(&chat, &seen).await;
            self.say(&format!("Watched @{who}'s story ({}).", seen.len()));
            if self.p.w.answers_stories && self.budget.allows("story_replies") && self.b.roll() < 0.4 {
                let name = self.called(&chat).await;
                self.b.takes(json!({ "id": some_id(), "kind": "story_reply", "user_id": chat, "user_name": name, "channel_id": chat, "content": "", "story": seen.last().map(|s| s["url"].clone()) })).await
            }
            return Ok(())
        }
        Ok(())
    }
    /// So that one can come up in what they talk about.
    async fn saw_theirs(&self, chat: &str, seen: &[Value]) {
        let (Some(last), who) = (seen.last(), user_of(chat)) else { return };
        let id = format!("story_{}_{}", who.replace('.', "-"), py::text_or_empty(&last["id"]));
        self.keeps(chat, move |c| { c.insert("story_seen".into(), id.into()); c.insert("story_at".into(), clock::now().into()); }).await;
        self.has_done("stories", &who, clock::now());
        for s in &seen[seen.len().saturating_sub(2)..] { self.b.saw_a_story(&json!({ "chat": chat, "url": s["url"] })).await }
    }

    // ── Who writes to it, and who follows it ───────────────────────────────────────────────────────────────────────────

    async fn follows_back(&mut self) -> Result<(), String> {
        if self.p.w.lets_in {
            let all = self.r.lets_in(2 + usize::from(self.b.roll() < 0.5)).await?;
            if !all.is_empty() { self.say(&format!("Let {} follow it.", all.join(", "))) }
        }
        if !self.p.w.follows { return Ok(()) }
        let most = 1 + usize::from(self.b.roll() < 0.5);
        for who in self.r.followers().await?.iter().filter(|p| p["follows"] == false).take(most) {
            let who = py::text_or_empty(&who["handle"]);
            if self.r.follows(&who).await? { self.say(&format!("Followed @{who} back.")) }
            self.r.hand.rest(5000.0, 12_000.0).await;
        }
        Ok(())
    }

    // ── What it does for itself ────────────────────────────────────────────────────────────────────────────────────────

    async fn asks_for_a_note(&self) { self.b.takes(json!({ "id": some_id(), "kind": "note", "user_id": "note", "user_name": "its Note", "channel_id": "note", "content": "" })).await }
    async fn puts_up(&mut self, file: &Path, words: &str, story: bool) -> Result<String, String> {
        if story { self.r.puts_up_a_story(file, py::cut(words, 300)).await?; return Ok(String::new()) }
        let at = self.r.posts(file, py::cut(words, 2200)).await?;
        if !at.is_empty() { self.b.has_posted(&json!({ "chat": "", "newest": at, "fresh": true })).await }
        Ok(at)
    }
}

fn room_of(c: &Value) -> String { ["room", "thread"].iter().map(|k| py::text_or_empty(&c[*k])).find(|r| !r.is_empty()).unwrap_or_default() }
/// Somebody who was never written to, and whose username is only the name on the list, written as one.
fn made_up(id: &str, c: &Value) -> bool { room_of(c).is_empty() && !py::truthy(&c["wrote"]) && !py::truthy(&c["profiled"]) && chat_with(&py::text_or_empty(&c["name"])) == id }

/// What a message is where there is only room for words.
fn in_words(m: &Value) -> String {
    let (text, title) = (py::text_or_empty(&m["text"]), py::text_or_empty(&m["title"]));
    let kind = m["kind"].as_str().unwrap_or("");
    let url = m["links"].as_array().into_iter().flatten().map(|l| py::text_or_empty(&l["url"])).find(|u| on_instagram(u)).map(|u| u.split('?').next().unwrap_or("").to_string()).unwrap_or_default();
    let (at, called) = (if url.is_empty() { String::new() } else { format!(": {url}") }, if title.is_empty() { String::new() } else { format!(" ({title})") });
    let with = |what: String| if text.is_empty() { what } else { format!("{what} {text}") };
    let or = |what: &str| if text.is_empty() { what.to_string() } else { text.clone() };
    let said = match kind {
        "reel" => with(format!("[shared a reel{at}{called}]")), "post" => with(format!("[shared a post{at}{called}]")), "story" => with(format!("[shared a story{at}]")), "storyreply" => with("[answering your story]".into()),
        "heart" => "[tapped the heart]".into(), "viewonce" => "[sent a photo that can only be looked at once]".into(), "unsent" => return String::new(),
        "gif" => or("[sent a GIF]"), "sticker" => or("[sent a sticker]"), "clip" => or("[sent a video]"), "photo" => or("[sent a photo]"), "voice" => or("[sent a voice note]"),
        _ => described(m),
    };
    let quote = py::text_or_empty(&m["quote"]);
    if quote.is_empty() { said } else { format!("[replying to: \"{}\"] {said}", py::cut(&quote, 160)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_says() {
        let reel = json!([{ "url": "https://www.instagram.com/reel/DMabc12345/?x=1", "title": "" }]);
        for (m, is) in [
            (json!({ "kind": "reel", "title": "Soup", "links": reel, "text": "look" }), "[shared a reel: https://www.instagram.com/reel/DMabc12345/ (Soup)] look"),
            (json!({ "kind": "photo", "text": "" }), "[sent a photo]"), (json!({ "kind": "clip", "text": "me" }), "me"), (json!({ "kind": "unsent", "text": "", "quote": "x" }), ""),
            (json!({ "kind": "", "text": "yes", "quote": "you there?" }), "[replying to: \"you there?\"] yes"), (json!({ "kind": "heart", "text": "❤️" }), "[tapped the heart]"),
        ] { assert_eq!(in_words(&m), is) }
    }

    #[test]
    fn who_was_made_up() {
        assert!(made_up("ig_theo", &json!({ "name": "Theo" })));
        for c in [json!({ "name": "Theo", "thread": "12345" }), json!({ "name": "Theo", "wrote": 1.0 }), json!({ "name": "Theo Wav" })] { assert!(!made_up("ig_theo", &c), "{c}") }
    }
}
