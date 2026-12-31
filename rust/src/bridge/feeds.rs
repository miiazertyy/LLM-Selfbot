//! What an account does where everyone can read it: it reads or watches what somebody puts up, answers who writes under a post, and
//! does there what the page asks of it. X and Reddit are read, in the account's own browser; TikTok and Instagram are watched.
use super::Bridge;
use crate::{ai::For, captions, clips::{Eyes, known::{self, Clips}}, clock, engine::{Message, With}, feeds::Feed, gallery::ending, mail, py, videos, watching};
use serde_json::{Map, Value, json};
use std::{fs, path::PathBuf, sync::Arc, time::{Duration, Instant}};

fn no(why: impl Into<String>) -> Value { json!({ "ok": false, "reason": why.into() }) }

#[derive(Clone, Copy)]
pub(super) enum Out { Reads(Feed), Watches(Clips) }
use Out::{Reads, Watches};

impl Bridge {
    /// What it goes out with, on the platforms that have more than an inbox.
    pub(super) fn goes_out(&self) -> Option<Out> { Feed::of(self.on.id).map(Reads).or_else(|| Clips::of(self.on.id).map(Watches)) }
    pub(super) fn clips(&self) -> Option<Clips> { Clips::of(self.on.id) }

    /// What is known of somebody who wrote, to answer them with.
    pub(super) async fn known(self: &Arc<Self>, chat: &str) -> String {
        let Some(out) = self.goes_out() else { return String::new() };
        let chat = chat.to_string();
        self.aside(move |b| match out { Reads(feed) => feed.known(&b.paths, b.on, b.n, &chat), Watches(clips) => clips.known(&b.paths, b.on, b.n, &chat) }).await
    }

    /// A post, and on X and Reddit what is under it, or what was made of it before. Nothing: it isn't one, or it would not open.
    pub(super) async fn reads(self: &Arc<Self>, out: Out, url: &str) -> Option<Value> {
        let (url, (persona, cfg)) = (url.trim().to_string(), self.cfg().await);
        let feed = match out {
            Reads(feed) => feed,
            Watches(clips) => {
                let f = For { job: "vision", persona: &persona, account: &self.id, chat: "", hurry: false, first: None, turn: 0 };
                return clips.watch(&Eyes { ai: &self.engine.ai, f: &f, cfg: &cfg, say: &|what| self.say(what), first: self.n }, &url).await
            }
        };
        if !feed.reads(&cfg) || feed.post(&url).is_none() { return None }
        let at = url.clone();
        if let Some(had) = self.aside(move |b| feed.read_before(&b.paths, &at)).await { return Some(had) }
        let mut found = feed.found(&cfg, &url, &self.panel("thread", json!({ "url": url }), 60.0).await)?;
        if let Some(on_it) = Feed::shown_on_it(&found) { found["seen"] = self.looks(&persona, &cfg, &on_it).await.into() }
        let keep = found.clone();
        self.aside(move |b| feed.keep(&b.paths, &url, &keep)).await;
        Some(found)
    }

    /// The first picture or video on a post, in words.
    async fn looks(self: &Arc<Self>, persona: &str, cfg: &Value, url: &str) -> String {
        let r = self.panel("fetch", json!({ "url": url }), 85.0).await;
        let Some(file) = r["file"].as_str().filter(|f| r["ok"] == true && !f.is_empty()).map(String::from) else { return String::new() };
        let (still, most) = (matches!(&*ending(&file), "" | "jpg" | "jpeg" | "png" | "webp"), watching::most(cfg));
        let sheet = self.aside(move |b| {
            let file = PathBuf::from(file);
            let sheet = if still { fs::read(&file).ok().and_then(|f| videos::frames(&[f])) } else { videos::shown(&b.paths, &file, most, false).ok().map(|(sheet, ..)| sheet) };
            // It was only downloaded for this.
            let _ = fs::remove_file(file);
            sheet
        }).await;
        let Some(sheet) = sheet else { return String::new() };
        let f = For { job: "vision", persona, account: &self.id, chat: "", hurry: false, first: None, turn: 0 };
        watching::in_words(&self.engine.ai, &f, &if still { captions::PHOTOS.into() } else { captions::video("") }, &sheet).await
    }

    /// The runner came across somebody's newest post: read now, so that it is known when it comes up.
    pub(super) async fn has_posted(self: &Arc<Self>, v: &Value) {
        let (chat, url, fresh) = (py::text_or_empty(&v["chat"]), py::text_or_empty(&v["newest"]), py::truthy(&v["fresh"]));
        if url.is_empty() { return }
        if fresh { self.tell(json!({ "t": "posts", "uid": chat })) }
        let who = self.who_is(chat).await;
        self.came_across(url, fresh.then(|| format!("{who} posted a new {}", self.a_post())));
    }
    async fn who_is(self: &Arc<Self>, chat: String) -> String { self.aside(move |b| Some(b.name(&chat)).filter(|n| !n.is_empty()).unwrap_or(chat)).await }

    fn a_post(&self) -> &'static str { if self.on.id == "tiktok" { "TikTok" } else { "post" } }

    /// Somebody wrote to it under a post, or it has something to write there itself: under a post, about a story, or as its Note.
    pub(super) fn is_public(self: &Arc<Self>, e: &Value) -> bool {
        let (Some(out), Some(kind @ ("comment" | "post_comment" | "video_comment" | "story_reply" | "note"))) = (self.goes_out(), e["kind"].as_str()) else { return false };
        let who = py::text_or_empty(&e["user_id"]);
        let not = { let n = super::lock(&self.now); n.paused || kind != "note" && n.ignored.contains(&who) || kind == "story_reply" && n.quiet.contains(&who) };
        if not { return true }
        let (me, e, kind) = (self.clone(), e.clone(), kind.to_string());
        self.meanwhile(async move {
            match &*kind {
                "comment" => me.answers_under(out, &e).await,
                "story_reply" => me.answers_a_story(out, &e).await,
                "note" => me.writes_its_note(&e).await,
                _ => me.comments_on(out, &e).await,
            }
        });
        true
    }

    async fn answers_under(self: &Arc<Self>, out: Out, e: &Value) {
        let text = |k: &str| py::text_or_empty(&e[k]);
        let (who, said) = (text("user_id"), text("content").trim().to_string());
        if said.is_empty() { return }
        let (name, chat, post) = (Some(text("user_name")).filter(|n| !n.is_empty()).unwrap_or(who.clone()), Some(text("channel_id")).filter(|c| !c.is_empty()).unwrap_or("comment".into()), text("video"));
        let with = With { context: match out { Reads(feed) => feed.in_public(&post), Watches(clips) => clips.in_public() }, ..With::default() };
        let words = match self.words_for([&chat, &who, &name, &said], false, with).await { Ok(words) => words, Err(why) => return self.wrong(&format!("{} comment", self.on.name), &why) };
        let words = match out { Reads(feed) => feed.answer(&words), Watches(_) => first_line(&words, 150) };
        if words.is_empty() { return }
        let mut one = json!({ "text": words, "chat": chat, "name": name, "kind": "comment", "video": post, "comment": if py::truthy(&e["comment"]) { e["comment"].clone() } else { json!({}) } });
        if py::truthy(&e["mention"]) { one["mention"] = true.into() }
        self.goes_under(e, one).await;
        self.say(&format!("Comment from {name}: {} -> {words}", py::cut(&said, 80)));
    }

    /// A comment nobody asked for, about a post it has read or watched first.
    async fn comments_on(self: &Arc<Self>, out: Out, e: &Value) {
        let (url, why) = (py::text_or_empty(&e["video"]), Some(py::text_or_empty(&e["why"])).filter(|w| !w.is_empty()).unwrap_or("sent".into()));
        let (words, author, chat) = match self.comment_for(out, &url, &why).await {
            Ok(Some(c)) => c,
            Ok(None) => return self.say(&format!("Not commenting on {}: it could not be watched", if url.is_empty() { "a video" } else { &url })),
            Err(why) => return self.wrong(&format!("{} comment", self.on.name), &why),
        };
        if words.is_empty() { return }
        let kind = if e["kind"] == "post_comment" { "post_comment" } else { "video_comment" };
        self.goes_under(e, json!({ "text": words, "chat": chat, "name": format!("@{author}"), "kind": kind, "video": url })).await;
        self.say(&format!("Comment for @{author}'s {} ({why}): {words}", self.a_post()));
    }

    /// What it would write under a post, whose post that is, and what the conversation under it is called. None: it would not open.
    async fn comment_for(self: &Arc<Self>, out: Out, url: &str, why: &str) -> Result<Option<(String, String, String)>, String> {
        let Some(post) = self.reads(out, url).await else { return Ok(None) };
        let of = |k: &str, other: &str| Some(py::text_or_empty(&post[k])).filter(|v| !v.is_empty()).unwrap_or(other.into());
        let (author, chat) = (of("author", "someone"), format!("video_{}", of("id", "x")));
        let (context, about) = match out {
            Reads(feed) => (Feed::under_a_post(&post), feed.summary(&post, "the post")),
            Watches(clips) => (clips.under_a_post(why), clips.summary(&post, if clips == Clips::TikTok || post["kind"] == "reel" { "the video" } else { "the post" })),
        };
        let with = With { context, no_memory: true, no_stats: true, ..With::default() };
        let words = self.words_for([&chat, &format!("video_{author}"), &format!("@{author}"), &about], false, with).await?;
        Ok(Some((match out { Reads(feed) => feed.comment(&words), Watches(_) => known::comment(&words) }, author, chat)))
    }

    /// A word about a story of theirs that it saw. It lands in their messages with it.
    async fn answers_a_story(self: &Arc<Self>, out: Out, e: &Value) {
        let text = |k: &str| py::text_or_empty(&e[k]);
        let (Watches(clips), chat, url) = (out, text("user_id"), text("story")) else { return };
        let name = Some(text("user_name")).filter(|n| !n.is_empty()).unwrap_or(chat.clone());
        if chat.is_empty() || url.is_empty() { return }
        let Some(story) = self.reads(out, &url).await.filter(|w| ["seen", "said", "caption"].iter().any(|k| py::truthy(&w[*k]))) else { return self.say(&format!("Not answering {name}'s story: it could not be watched")) };
        let with = With { no_stats: true, context: "STORY REPLY: you just watched a story they put up, and you are answering it, the way people answer a story: one short, natural line about what is in it (a reaction, a question, a joke). It lands in your DMs with them, under their story. Do not describe the story back to them.".into(), ..With::default() };
        let about = format!("[they posted a story] {}", clips.summary(&story, "their story"));
        let words = match self.words_for([&chat, &chat, &name, &about], true, with).await { Ok(words) => first_line(&words, 300), Err(why) => return self.wrong("Instagram story reply", &why) };
        if words.is_empty() { return }
        self.goes_under(e, json!({ "text": words, "chat": chat, "name": name, "kind": "story_reply", "story": url })).await;
        self.say(&format!("Answer to {name}'s story: {words}"));
    }

    /// The line above its name on Instagram, from the mood it is in.
    async fn writes_its_note(self: &Arc<Self>, e: &Value) {
        let context = known::about_a_note(&super::lock(&self.engine.mood).0);
        let with = With { context, no_memory: true, no_stats: true, ..With::default() };
        let words = match self.words_for(["note", "note", "its Note", "[write your Instagram Note now]"], false, with).await { Ok(words) => known::note(&words), Err(why) => return self.wrong("Instagram Note", &why) };
        if words.is_empty() { return }
        self.goes_under(e, json!({ "text": words, "chat": "note", "name": "its Note", "kind": "note" })).await;
        self.say(&format!("Instagram Note: {words}"));
    }

    /// What it would say there. "" when the model said nothing.
    async fn words_for(self: &Arc<Self>, [chat, who, name, said]: [&str; 4], private: bool, with: With) -> Result<String, String> {
        let m = Message { on: self.on, who: who.into(), name: name.into(), channel: chat.into(), text: said.into(), picture: None, private, waited: 0.0, with: With { account: Some(self.n.into()), no_pictures: true, ..with } };
        let got = { let _turn = self.turn(chat).await; self.engine.reply(&m).await? };
        Ok(match got { Some(reply) => self.touched_up(&reply.text, &self.cfg().await.1), None => String::new() })
    }

    /// One to send to somebody who asks for it, and how the model is told that it goes out.
    pub(super) async fn to_send(self: &Arc<Self>, chat: &str, said: &str) -> Option<(Value, String)> {
        let clips = self.clips()?;
        let (persona, cfg) = self.cfg().await;
        if !clips.is_asked(&cfg, said) { return None }
        let to = format!("{}:{chat}", self.id);
        self.aside(move |b| { let one = clips.to_send(&b.paths, &persona, &to)?; let words = clips.sending(&b.paths, &one); Some((one, words)) }).await
    }

    /// It goes on its own, after the reply.
    pub(super) async fn sends_a_clip(self: &Arc<Self>, chat: &str, name: &str, one: &Value) {
        let (Some(clips), url, id, to) = (self.clips(), py::text_or_empty(&one["url"]), py::text_or_empty(&one["id"]), format!("{}:{chat}", self.id)) else { return };
        self.send_on_its_own(chat, &url, None).await;
        self.aside(move |b| clips.was_sent(&b.paths, &to, &id)).await;
        self.say(&format!("Sending {name} {}: {url}", if clips == Clips::Instagram { "a reel" } else { "a TikTok" }));
    }

    /// Something the runner came across, watched now so that it is known when it comes up. `said`: how the log puts it.
    pub(super) fn came_across(self: &Arc<Self>, url: String, said: Option<String>) {
        let (Some(out), me) = (self.goes_out(), self.clone()) else { return };
        self.meanwhile(async move {
            let (Some(w), Some(said)) = (me.reads(out, &url).await, said) else { return };
            let what = ["seen", "caption", "title", "text"].iter().map(|k| py::text_or_empty(&w[*k])).find(|t| !t.is_empty()).unwrap_or_default();
            me.say(py::cut(&format!("{said}: {what}"), 200));
        });
    }

    /// A story of theirs, which the runner just looked at.
    pub(super) async fn saw_a_story(self: &Arc<Self>, v: &Value) {
        let (chat, url) = (py::text_or_empty(&v["chat"]), py::text_or_empty(&v["url"]));
        if url.is_empty() { return }
        self.tell(json!({ "t": "story", "uid": chat }));
        let who = self.who_is(chat).await;
        self.came_across(url, Some(format!("Saw {who}'s story")));
    }

    /// Left for the runner, which posts it when it is its time.
    async fn goes_under(self: &Arc<Self>, e: &Value, one: Value) { self.leaves_an_answer(Some(py::text_or_empty(&e["id"])).filter(|i| !i.is_empty()).unwrap_or_else(some_id), one).await }
    pub(super) async fn leaves_an_answer(self: &Arc<Self>, id: String, one: Value) {
        self.aside(move |b| b.change("responses", json!({}), |all| { all[id] = one; Some(()) })).await;
        self.poke("response");
    }

    /// Something the page asks it to do there: read, post, like, follow. `cmd`: x_post, reddit_thread.
    pub(super) async fn out_there(self: &Arc<Self>, cmd: &str, with: &Value) -> Value {
        let (Some(out), id, name) = (self.goes_out(), self.on.id, self.on.name) else { return no("Only a TikTok, Instagram, X or Reddit account does that") };
        let Some(op) = cmd.strip_prefix(self.on.target).and_then(|c| c.strip_prefix('_')) else { return no(format!("That is not something a {name} account does")) };
        if op == "comment_text" && self.clips().is_some() { return self.would_comment(out, with).await }
        let Some(secs) = how_long(id, op) else { return no(format!("Unknown command: {cmd}")) };
        let text = |k: &str, most: usize| py::cut(&py::text_or_empty(&with[k]), most).to_string();
        let whole = |k: &str| py::text_or_empty(&with[k]);
        let list = |k: &str, most: usize| -> Vec<String> { with[k].as_array().into_iter().flatten().take(most).map(py::text).collect() };
        let or = |v: String, other: &str| if v.is_empty() { other.to_string() } else { v };
        let dry = py::truthy(&with["dry_run"]);
        let ask = match op {
            "posts" | "stories" => json!({ "chat": whole("user_id") }),
            "action" => json!({ "url": whole("url"), "action": whole("action"), "text": text("text", 150) }),
            "thread" | "fetch" => json!({ "url": whole("url") }),
            "mentions" | "inbox" => json!({ "since": whole("since") }),
            "comment" => json!({ "url": whole("url"), "text": text("text", 9000), "dry_run": dry }),
            "code" => json!({ "code": text("code", 12) }),
            "follow" => json!({ "username": whole("username") }),
            "story" => json!({ "chat": whole("user_id"), "action": or(whole("action"), "watch"), "text": text("text", 300), "emoji": whole("emoji") }),
            "visit" => json!({ "handle": whole("handle") }),
            "note" => json!({ "text": text("text", 60) }),
            "post" if self.clips().is_some() => {
                let mut one = json!({ "file": whole("file"), "caption": text("caption", 2000), "privacy": or(whole("privacy"), "everyone"), "dry_run": dry });
                // A post, a reel or a story.
                if id == "instagram" { one["as"] = or(whole("as"), "post").into() }
                one
            }
            "post" if id == "x" => json!({ "text": text("text", 2000), "images": list("images", 4), "thread": list("thread", 10).iter().map(|t| py::cut(t, 2000)).collect::<Vec<_>>(), "dry_run": dry }),
            "post" => json!({ "title": text("title", 300), "text": text("text", 20000), "link": whole("link"), "images": list("images", 1), "where": whole("where"), "flair": text("flair", 64), "dry_run": dry }),
            _ => json!({}),
        };
        // Their runners have a name of their own for it.
        let theirs = match (id, op) { ("tiktok", "action") => "video", ("instagram", "action") => "media", _ => op };
        let mut r = self.panel(theirs, ask.clone(), secs).await;
        if let Some(o) = r.as_object_mut() { o.shift_remove("kind"); o.shift_remove("id"); }
        let (done, dry) = (py::truthy(&r["ok"]), py::truthy(&r["dry"]));
        let of = |k: &str| py::text_or_empty(&ask[k]);
        match op {
            "action" if done && !dry => self.say(&format!("From the panel: {} on {}{}", of("action"), of("url"), Some(of("text")).filter(|t| !t.is_empty()).map(|t| format!(": {t}")).unwrap_or_default())),
            "post" if done => self.say(&format!("Posted a {} to {name}{}", match id { "tiktok" => "video".into(), "instagram" => of("as"), _ => "post".into() }, if dry { " (dry run)" } else { "" })),
            _ => {}
        }
        r
    }

    /// A comment for a post, for the page to show before it goes up.
    async fn would_comment(self: &Arc<Self>, out: Out, with: &Value) -> Value {
        let (url, why) = (py::text_or_empty(&with["url"]), Some(py::text_or_empty(&with["why"])).filter(|w| !w.is_empty()).unwrap_or("theirs".into()));
        match self.comment_for(out, &url, &why).await {
            Err(why) => no(py::cut(&why, 200)),
            Ok(None) => no("That video could not be watched"),
            Ok(Some((words, ..))) => json!({ "ok": !words.is_empty(), "text": words, "reason": if words.is_empty() { "The AI did not write one" } else { "" } }),
        }
    }

    /// Something only a person can do. But a code it was sent by email is looked for in the owner's mailboxes first, if there are any.
    pub(super) async fn wants_a_person(self: &Arc<Self>, what: &str) {
        if what != "code" || !matches!(self.on.id, "instagram" | "x" | "reddit") || !self.aside(|b| !mail::open_ones(&b.paths).is_empty()).await { return self.attention(what).await }
        if std::mem::replace(&mut super::lock(&self.now).hunting, true) { return }
        self.tell(json!({ "t": "attention", "what": "code_mail" }));
        let (me, asked) = (self.clone(), clock::now());
        self.meanwhile(async move {
            let typed = me.types_the_code(asked).await;
            super::lock(&me.now).hunting = false;
            if !typed { me.attention("code").await }
        });
    }

    /// Finds it, and types it where it is asked for. The code itself is never said.
    async fn types_the_code(self: &Arc<Self>, asked: f64) -> bool {
        let (name, persona) = (self.on.name, self.cfg().await.0);
        let f = For { job: "small", persona: &persona, account: &self.id, chat: "", hurry: false, first: None, turn: 0 };
        let until = Instant::now() + Duration::from_secs_f64(mail::WAIT * self.pace);
        while Instant::now() < until {
            let Some((code, address)) = mail::look(&self.engine.ai, &f, self.on.id, name, asked).await else { self.rest(mail::EVERY).await; continue };
            let r = self.panel("code", json!({ "code": code }), 20.0).await;
            if py::truthy(&r["ok"]) { self.say(&format!("Typed the code {name} emailed, found in {address}")); return true }
            let why = Some(py::text_or_empty(&r["reason"])).filter(|w| !w.is_empty()).unwrap_or("no reason given".into());
            self.say(&format!("Found {name}'s code in {address}, but it was not taken: {why}"));
            return false;
        }
        self.say(&format!("No code from {name} came to the mailboxes in time"));
        false
    }

    /// What its profile says of it, as its runner read it last.
    pub(super) fn counts(&self) -> Map<String, Value> {
        if self.goes_out().is_none() { return Map::new() }
        let said: Value = fs::read(self.paths.config(&format!("identity_{}.json", self.id))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        ["followers", "following", "likes", "videos", "posts"].iter().filter_map(|k| Some((k.to_string(), py::int(said.get(k).filter(|n| n.is_number())?)?.into()))).collect()
    }
}

/// What there is to be asked of one, and how long it may take: a post uploads first.
fn how_long(on: &str, op: &str) -> Option<f64> {
    let all: &[&str] = match on {
        "tiktok" => &["posts", "action", "visit", "leave", "foryou", "out", "post"],
        "instagram" => &["posts", "stories", "action", "story", "reels", "out", "post", "note", "code", "fetch", "follow"],
        "x" => &["posts", "post", "action", "out", "mentions", "thread", "follow", "fetch", "code"],
        _ => &["posts", "post", "action", "out", "inbox", "thread", "comment", "subs", "follow", "fetch", "code"],
    };
    all.contains(&op).then_some(match op { "post" => 900.0, "comment" => 180.0, "action" => 120.0, "story" => 90.0, "fetch" => 85.0, "out" | "code" | "leave" => 20.0, _ => 60.0 })
}

fn first_line(text: &str, most: usize) -> String { py::cut(text.trim().split('\n').next().unwrap_or(""), most).into() }

pub(super) fn some_id() -> String { format!("{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)) }
