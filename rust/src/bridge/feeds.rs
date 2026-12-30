//! What an X or a Reddit account does where everyone can read it: it reads a post in its own browser, answers who writes under
//! one, and does there what the page asks of it.
use super::Bridge;
use crate::{ai::For, captions, clock, engine::{Message, With}, feeds::Feed, gallery::ending, mail, py, videos, watching};
use serde_json::{Map, Value, json};
use std::{fs, path::PathBuf, sync::Arc, time::{Duration, Instant}};

fn no(why: impl Into<String>) -> Value { json!({ "ok": false, "reason": why.into() }) }

impl Bridge {
    pub(super) fn feed(&self) -> Option<Feed> { Feed::of(self.on.id) }

    /// What is known of somebody who wrote, to answer them with.
    pub(super) async fn known(self: &Arc<Self>, chat: &str) -> String {
        let Some(feed) = self.feed() else { return String::new() };
        let chat = chat.to_string();
        self.aside(move |b| feed.known(&b.paths, b.on, b.n, &chat)).await
    }

    /// A post and what is under it, or what was read of it before. Nothing: it isn't one, or it could not be read.
    async fn reads(self: &Arc<Self>, feed: Feed, url: &str) -> Option<Value> {
        let (url, (persona, cfg)) = (url.trim().to_string(), self.cfg().await);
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
    pub(super) fn has_posted(self: &Arc<Self>, v: &Value) {
        let (chat, url, fresh) = (py::text_or_empty(&v["chat"]), py::text_or_empty(&v["newest"]), py::truthy(&v["fresh"]));
        if url.is_empty() { return }
        if fresh { self.tell(json!({ "t": "posts", "uid": chat })) }
        let (Some(feed), me) = (self.feed(), self.clone()) else { return };
        self.meanwhile(async move {
            let who = me.aside(move |b| Some(b.name(&chat)).filter(|n| !n.is_empty()).unwrap_or(chat)).await;
            let Some(post) = me.reads(feed, &url).await.filter(|_| fresh) else { return };
            let what = ["seen", "caption", "title", "text"].iter().map(|k| py::text_or_empty(&post[*k])).find(|t| !t.is_empty()).unwrap_or_default();
            me.say(py::cut(&format!("{who} posted a new post: {what}"), 200));
        });
    }

    /// Somebody wrote to it under a post, or it has something to write under one itself.
    pub(super) fn is_public(self: &Arc<Self>, e: &Value) -> bool {
        let (Some(feed), Some(kind @ ("comment" | "post_comment" | "video_comment"))) = (self.feed(), e["kind"].as_str()) else { return false };
        let (paused, who) = (super::lock(&self.now).paused, py::text_or_empty(&e["user_id"]));
        if paused || self.is_ignored(&who) { return true }
        let (me, e, answer) = (self.clone(), e.clone(), kind == "comment");
        self.meanwhile(async move { if answer { me.answers_under(feed, &e).await } else { me.comments_on(feed, &e).await } });
        true
    }

    async fn answers_under(self: &Arc<Self>, feed: Feed, e: &Value) {
        let text = |k: &str| py::text_or_empty(&e[k]);
        let (who, said) = (text("user_id"), text("content").trim().to_string());
        if said.is_empty() { return }
        let (name, chat, post) = (Some(text("user_name")).filter(|n| !n.is_empty()).unwrap_or(who.clone()), Some(text("channel_id")).filter(|c| !c.is_empty()).unwrap_or("comment".into()), text("video"));
        let with = With { context: feed.in_public(&post), ..With::default() };
        let words = feed.answer(&self.in_public(&chat, &who, &name, &said, with).await);
        if words.is_empty() { return }
        let mut one = json!({ "text": words, "chat": chat, "name": name, "kind": "comment", "video": post, "comment": if py::truthy(&e["comment"]) { e["comment"].clone() } else { json!({}) } });
        if py::truthy(&e["mention"]) { one["mention"] = true.into() }
        self.goes_under(e, one).await;
        self.say(&format!("Comment from {name}: {} -> {words}", py::cut(&said, 80)));
    }

    /// A comment nobody asked for, about a post it has read first.
    async fn comments_on(self: &Arc<Self>, feed: Feed, e: &Value) {
        let (url, why) = (py::text_or_empty(&e["video"]), Some(py::text_or_empty(&e["why"])).filter(|w| !w.is_empty()).unwrap_or("sent".into()));
        let Some(post) = self.reads(feed, &url).await else { return self.say(&format!("Not commenting on {}: it could not be watched", if url.is_empty() { "a video" } else { &url })) };
        let of = |k: &str, other: &str| Some(py::text_or_empty(&post[k])).filter(|v| !v.is_empty()).unwrap_or(other.into());
        let (author, chat) = (of("author", "someone"), format!("video_{}", of("id", "x")));
        let with = With { context: Feed::under_a_post(&post), no_memory: true, no_stats: true, ..With::default() };
        let words = feed.comment(&self.in_public(&chat, &format!("video_{author}"), &format!("@{author}"), &feed.summary(&post, "the post"), with).await);
        if words.is_empty() { return }
        let kind = if e["kind"] == "post_comment" { "post_comment" } else { "video_comment" };
        self.goes_under(e, json!({ "text": words, "chat": chat, "name": format!("@{author}"), "kind": kind, "video": url })).await;
        self.say(&format!("Comment for @{author}'s post ({why}): {words}"));
    }

    /// What it would say to that, where everyone can read it.
    async fn in_public(self: &Arc<Self>, chat: &str, who: &str, name: &str, said: &str, with: With) -> String {
        let m = Message { on: self.on, who: who.into(), name: name.into(), channel: chat.into(), text: said.into(), picture: None, private: false, waited: 0.0, with: With { account: Some(self.n.into()), no_pictures: true, ..with } };
        let got = { let _turn = self.turn(chat).await; self.engine.reply(&m).await };
        match got {
            Ok(Some(reply)) => self.touched_up(&reply.text, &self.cfg().await.1),
            Ok(None) => String::new(),
            Err(why) => { self.wrong(&format!("{} comment", self.on.name), &why); String::new() }
        }
    }

    /// Left for the runner, which posts it when it is its time.
    async fn goes_under(self: &Arc<Self>, e: &Value, one: Value) {
        let id = Some(py::text_or_empty(&e["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| format!("{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)));
        self.aside(move |b| b.change("responses", json!({}), |all| { all[id] = one; Some(()) })).await;
        self.poke("response");
    }

    /// Something the page asks it to do there: read, post, like, follow. `cmd`: x_post, reddit_thread.
    pub(super) async fn out_there(self: &Arc<Self>, cmd: &str, with: &Value) -> Value {
        let (Some(feed), name) = (self.feed(), self.on.name) else { return no("Only a TikTok, Instagram, X or Reddit account does that") };
        let Some((op, secs)) = cmd.strip_prefix(self.on.target).and_then(|c| c.strip_prefix('_')).and_then(|op| Some((op, how_long(feed, op)?))) else { return no(format!("That is not something a {name} account does")) };
        let text = |k: &str, most: usize| py::cut(&py::text_or_empty(&with[k]), most).to_string();
        let whole = |k: &str| py::text_or_empty(&with[k]);
        let list = |k: &str, most: usize| -> Vec<String> { with[k].as_array().into_iter().flatten().take(most).map(py::text).collect() };
        let dry = py::truthy(&with["dry_run"]);
        let ask = match op {
            "posts" => json!({ "chat": whole("user_id") }),
            "action" => json!({ "url": whole("url"), "action": whole("action"), "text": text("text", 150) }),
            "thread" | "fetch" => json!({ "url": whole("url") }),
            "mentions" | "inbox" => json!({ "since": whole("since") }),
            "comment" => json!({ "url": whole("url"), "text": text("text", 9000), "dry_run": dry }),
            "code" => json!({ "code": text("code", 12) }),
            "follow" => json!({ "username": whole("username") }),
            "post" if feed == Feed::X => json!({ "text": text("text", 2000), "images": list("images", 4), "thread": list("thread", 10).iter().map(|t| py::cut(t, 2000)).collect::<Vec<_>>(), "dry_run": dry }),
            "post" => json!({ "title": text("title", 300), "text": text("text", 20000), "link": whole("link"), "images": list("images", 1), "where": whole("where"), "flair": text("flair", 64), "dry_run": dry }),
            _ => json!({}),
        };
        let mut r = self.panel(op, ask.clone(), secs).await;
        if let Some(o) = r.as_object_mut() { o.shift_remove("kind"); o.shift_remove("id"); }
        let (done, dry) = (py::truthy(&r["ok"]), py::truthy(&r["dry"]));
        let of = |k: &str| py::text_or_empty(&ask[k]);
        match op {
            "action" if done && !dry => self.say(&format!("From the panel: {} on {}{}", of("action"), of("url"), Some(of("text")).filter(|t| !t.is_empty()).map(|t| format!(": {t}")).unwrap_or_default())),
            "post" if done => self.say(&format!("Posted a post to {name}{}", if dry { " (dry run)" } else { "" })),
            _ => {}
        }
        r
    }

    /// Something only a person can do. But a code it was sent by email is looked for in the owner's mailboxes first, if there are any.
    pub(super) async fn wants_a_person(self: &Arc<Self>, what: &str) {
        if what != "code" || self.feed().is_none() || !self.aside(|b| !mail::open_ones(&b.paths).is_empty()).await { return self.attention(what).await }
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
        if self.feed().is_none() { return Map::new() }
        let said: Value = fs::read(self.paths.config(&format!("identity_{}.json", self.id))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        ["followers", "following", "likes", "videos", "posts"].iter().filter_map(|k| Some((k.to_string(), py::int(said.get(k).filter(|n| n.is_number())?)?.into()))).collect()
    }
}

/// What there is to be asked of one, and how long it may take: a post uploads first.
fn how_long(feed: Feed, op: &str) -> Option<f64> {
    Some(match (feed, op) {
        (_, "posts" | "thread" | "follow") | (Feed::X, "mentions") | (Feed::Reddit, "inbox" | "subs") => 60.0,
        (_, "post") => 900.0,
        (_, "action") => 120.0,
        (_, "out" | "code") => 20.0,
        (_, "fetch") => 85.0,
        (Feed::Reddit, "comment") => 180.0,
        _ => return None,
    })
}
