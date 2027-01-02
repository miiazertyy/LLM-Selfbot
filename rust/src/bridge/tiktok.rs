//! TikTok's side of the bridge (app/platforms/snapchat/tiktok_runner.js): its messages, what is said under videos, For You, and
//! LIVEs. A LIVE goes on beside the rest in a tab of its own, so somebody who writes meanwhile is answered as ever. All that others
//! see of it is off until it is switched on, and counted for the day.
use super::{Bridge, desk::{self, Desk, Place, Start, Who}, feeds::some_id, habits::{DAYS, Habits}, web::Set};
use crate::{clock, gallery::lock, paths::write_whole, py, sites::{seat::Feed, tiktok::{self, Stream, TABLE, TikTok, chat_with, live_of, on_tiktok, user_of, video_in}}};
use serde_json::{Map, Value, json};
use std::{collections::{HashSet, VecDeque}, fs, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
use tokio::{sync::Notify, time::Instant};

/// How long nobody's LIVE is gone to again.
const AGAIN: f64 = 6.0 * 3600.0;

/// What it is to do beside its habits: tiktok:, and what .env says over it.
#[derive(Clone, Copy)]
struct Want {
    dry: bool, follows: bool, mentions: bool, watches: bool,
    /// Its own LIVE: whether it answers in the chat of it, and how often in a minute.
    live: bool, live_chat: bool, live_most: usize,
    /// Other people's: whose, for how many minutes, and how much it says there in five minutes.
    visits: bool, of_chats: bool, of_shared: bool, of_followed: bool, minutes: f64, lines: usize, follows_host: bool,
}

impl Want {
    fn of(s: &Set, dry: bool) -> Self {
        Want {
            dry, follows: s.on("FOLLOW_BACK", false), mentions: s.on("MENTIONS", false), watches: s.on("WATCH", true),
            live: s.on("LIVE", false), live_chat: s.on("LIVE_CHAT", true), live_most: s.count("LIVE_PER_MINUTE", 4.0),
            visits: s.on("VISITS", false), of_chats: s.on("VISITS_CHATS", true), of_shared: s.on("VISITS_SHARED", true), of_followed: s.on("VISITS_FOLLOWING", false),
            minutes: s.n("VISIT_MINUTES", 10.0).max(1.0), lines: s.count("VISIT_LINES", 3.0), follows_host: s.on("VISIT_FOLLOW_HOST", false),
        }
    }
}

/// A LIVE that it is on, which goes on by itself: whose, or nothing when there is none. And to be told that it is to go.
#[derive(Default)]
struct There { on: Mutex<String>, leave: Notify }
impl There {
    fn whose(&self) -> String { lock(&self.on).clone() }
    /// For as long as this is kept, it is there.
    fn is_at(self: &Arc<Self>, who: &str) -> At { *lock(&self.on) = who.into(); At(self.clone()) }
}
struct At(Arc<There>);
impl Drop for At { fn drop(&mut self) { lock(&self.0.on).clear() } }

/// What only TikTok has: its own LIVE, the one it visits, and those it was told of.
pub(super) struct OnTikTok { w: Want, own: Arc<There>, other: Arc<There>, shared: VecDeque<String> }
type Here = Desk<OnTikTok>;

impl Bridge {
    pub(super) async fn tiktok(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (start, w) = self.aside(move |b| {
            let set = b.web_set(&cfg);
            let (want, pace) = desk::Want::of(&set, 10.0, 15.0, (15.0, 45.0, 20.0));
            let limit = |k: &str, or: f64| set.n(k, or) as i64;
            let limits = vec![("likes", limit("LIKES_PER_DAY", 30.0)), ("comments", limit("COMMENTS_PER_DAY", 5.0)), ("visits", limit("VISITS_PER_DAY", 4.0)), ("foryou", limit("FORYOU_SESSIONS", 3.0)), ("posts", limit("POSTS_PER_DAY", 3.0))];
            let (me, w) = (tiktok::user(&set.own("USERNAME").unwrap_or_default()), Want::of(&set, want.dry));
            (Start { habits: Habits::of(&set, ("FORYOU", 15.0), 10.0, "COMMENTS_VIDEOS"), set, want, pace, me, limits }, w)
        }).await;
        self.sits_at(start, &TABLE, OnTikTok { w, own: Arc::default(), other: Arc::default(), shared: VecDeque::new() }).await
    }
}

impl Place for OnTikTok {
    type Site = TikTok;
    const PUBLIC: &'static [&'static str] = &["comment", "video_comment"];
    const OWN: &'static [&'static str] = &[];
    const ELSEWHERE: &'static [&'static str] = &["live", "visit_say"];

    /// Whose chats are whose, from the last time. What it was to say on a LIVE then is too late.
    async fn begins(d: &mut Here) {
        let all = d.b.aside(|b| { b.drops("live"); b.drops("visit_say"); crate::people::written(&b.known_in("contacts")).as_object().cloned().unwrap_or_default() }).await;
        for (id, c) in &all { d.r.learns(id, &py::text_or_empty(&c["name"])) }
    }
    fn ready(d: &mut Here) -> String {
        for (what, least, most) in [("follows", 600.0, 600.0), ("comments", 180.0, 180.0), ("theirs", 120.0, 120.0), ("mentions", 240.0, 240.0), ("visits", 300.0, 300.0), ("foryou", 1200.0, 3600.0), ("active", 60.0, 60.0), ("live", 30.0, 30.0)] { d.turns.later(what, d.between(least, most)) }
        String::new()
    }
    async fn who(d: &mut Here) -> Result<Who, String> {
        let who = d.r.who_is_in().await.ok_or("TikTok does not say who is signed in")?;
        let me = py::text_or_empty(&who["handle"]);
        if me != d.r.me { d.b.warn(&format!("This profile is signed in as @{me}, not @{}.", d.r.me)) }
        let Some(p) = d.r.profile(&me).await else {
            // What its own page said before is better than what the login has, which can be another account's name and picture.
            let was: Value = fs::read(d.b.paths.config(&format!("identity_{}.json", d.b.id))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            if was["username"] == *me && py::truthy(&was["display_name"]) { d.turns.later("who", 1800.0); return Err("its page did not open".into()) }
            return Ok(Who { card: json!({ "username": me, "display_name": who["name"] }), picture: py::text_or_empty(&who["avatar"]) })
        };
        let mut card = json!({ "username": me, "display_name": Some(&p["name"]).filter(|n| py::truthy(n)).unwrap_or(&who["name"]) });
        for k in ["bio", "followers", "following", "likes", "videos", "verified", "private"] { card[k] = p[k].clone() }
        Ok(Who { card, picture: py::text_or_empty(if py::truthy(&p["avatar"]) { &p["avatar"] } else { &who["avatar"] }) })
    }

    fn offers(d: &Here) -> Value { json!({ "photo": d.r.takes }) }
    fn is_for_it(d: &Here, text: &str) -> bool { d.h.is_named(text) }
    fn in_words(m: &Value) -> String { in_words(m) }

    /// A shared video's card mostly doesn't say where it is. It is looked up when somebody is going to watch it.
    async fn looks_into(d: &mut Here, all: &mut [Value], new: &[usize]) {
        if !d.p.w.watches { return }
        let Some(chat) = d.r.in_front().map(String::from) else { return };
        for i in new.iter().rev().filter(|i| all[**i]["kind"] == "video" && shared(&all[**i]).is_empty()).take(2).copied().collect::<Vec<_>>() {
            let Some(n) = all[i]["idx"].as_i64() else { continue };
            let Ok(url) = d.r.where_is(&chat, n).await else { continue };
            let title = all[i]["title"].clone();
            if let Some(links) = all[i]["links"].as_array_mut() { links.insert(0, json!({ "url": url, "title": title })) }
            // Who can watch it needn't look at its cover.
            for m in all[i]["media"].as_array_mut().into_iter().flatten() { m["kind"] = "card".into() }
        }
    }
    /// Who they are, once a week, before they are answered; and when they last wrote.
    async fn meets(d: &mut Here, chat: &str) {
        let p = if d.is_known(chat) { None } else { d.r.profile(&user_of(chat)).await };
        d.has_met(chat, p).await
    }

    async fn goes_out(d: &mut Here) {
        let quiet = d.is_quiet().await;
        if d.p.w.live && d.p.own.whose().is_empty() && d.turns.due("live", 120.0) { d.looks_for_its_live().await }
        if d.h.requests && d.turns.due("requests", 300.0) && d.r.asking().await > 0 && let Err(why) = d.requests().await { d.b.warn(&format!("Message requests: {why}")) }
        if d.p.w.follows && !d.w.dry && d.turns.due("follows", d.between(1800.0, 4200.0)) && let Err(why) = d.follows_back().await { d.b.warn(&format!("Followers: {why}")) }
        if d.h.comments && d.is_calm(d.h.hourly) && d.turns.due("comments", d.between(480.0, 960.0)) && let Err(why) = d.comments().await { d.b.warn(&format!("Comments: {why}")) }
        if d.h.posts && d.turns.due("theirs", d.between(180.0, 360.0)) && let Err(why) = d.reads_theirs().await { d.b.warn(&format!("What they posted: {why}")) }
        d.takes_to_one().await;
        if d.p.w.mentions && d.turns.due("mentions", d.between(600.0, 1080.0)) && let Err(why) = d.mentions().await { d.b.warn(&format!("Mentions: {why}")) }
        if d.p.w.visits && !quiet && d.p.other.whose().is_empty() && d.budget.allows("visits") && d.turns.due("visits", d.between(300.0, 600.0)) && let Err(why) = d.looks_for_lives().await { d.b.warn(&format!("LIVEs: {why}")) }
        if d.h.night.is_some() && d.turns.due("active", 600.0) { d.is_seen().await }
        if d.h.feed && !quiet && !d.h.is_scrolling() && d.budget.allows("foryou") && d.turns.due("foryou", d.between(5400.0, 14_400.0)) { d.begins_to_scroll() }
        d.scrolls_on().await
    }

    async fn was_sent(d: &mut Here, chat: &str, links: Vec<String>) {
        for url in links.iter().filter(|l| on_tiktok(l)) {
            let host = live_of(url);
            if host.is_empty() { d.was_shown(url, chat); continue }
            if d.p.w.visits && d.p.w.of_shared && host != d.r.me && !d.p.shared.contains(&host) { d.p.shared.push_back(host) }
            if d.p.shared.len() > 10 { d.p.shared.pop_front(); }
        }
    }

    fn may(d: &mut Here, kind: &str) -> bool { if kind == "comment" { d.is_calm(d.h.hourly) } else { d.budget.allows("comments") && !d.turns.waits("public") } }
    async fn answers(d: &mut Here, kind: &str, url: &str, text: &str, one: &Value) -> Result<(), String> {
        let (words, c) = (py::one_spaced(text), &one["comment"]);
        let to = (kind == "comment").then(|| json!({ "handle": c["handle"], "text": c["text"] }));
        d.r.comments_on(url, to.as_ref(), py::cut(&words, 150)).await
    }
    async fn answered(d: &mut Here, kind: &str, _: &str, why: Option<&str>) {
        if why.is_some() { return }
        if kind == "comment" { d.answered.push(clock::now()) } else { d.budget.spends("comments") }
    }
    async fn posts(_: &mut Here, _: &Value) {}

    async fn does(d: &mut Here, op: &str, with: &Value) -> Result<Value, String> {
        let text = |k: &str| py::text_or_empty(&with[k]);
        let (chat, url) = (text("chat"), text("url"));
        let dry = d.w.dry || py::truthy(&with["dry_run"]);
        let done = || json!({ "ok": true, "dry": true });
        Ok(match op {
            "friends" => d.who_asks().await?,
            "friend" => d.answers_one(with).await?,
            "add_friend" | "follow" => {
                let who = Some(text("username")).filter(|u| !u.is_empty()).unwrap_or_else(|| text("name"));
                if dry { return Ok(done()) }
                if d.r.follows(&who).await? { json!({ "ok": true }) } else { json!({ "ok": true, "already": true }) }
            }
            "posts" => {
                let who = Some(user_of(&chat)).filter(|w| !w.is_empty()).ok_or("which chat?")?;
                let all = d.r.posts_of(&who, 9).await?;
                d.has_these(&chat, &all, true).await;
                json!({ "ok": true, "posts": all })
            }
            // What the owner asks for counts for the day, and is never too much.
            "video" => {
                if !on_tiktok(&url) || video_in(&url).is_empty() { return Err("That is not a TikTok video".into()) }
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
            "visit" => {
                let who = Some(tiktok::user(&text("handle"))).filter(|w| !w.is_empty()).ok_or("That is not a TikTok username")?;
                let now = d.p.other.whose();
                if now == who { return Ok(json!({ "ok": true, "started": true, "already": true })) }
                if !now.is_empty() { d.p.leaves().await }
                if !d.visits(&who, "asked").await? { return Err(format!("@{who} is not live right now")) }
                json!({ "ok": true, "started": true })
            }
            "leave" => { if d.p.other.whose().is_empty() { return Err("It is not in a LIVE".into()) } d.p.leaves().await; json!({ "ok": true }) }
            "foryou" => { d.begins_to_scroll(); json!({ "ok": true, "started": true }) }
            "out" => {
                let (mut all, host) = (d.out(), d.p.other.whose());
                all["busy"] = if !host.is_empty() { format!("in @{host}'s LIVE").into() } else if d.h.is_scrolling() { "scrolling For You".into() } else { json!(false) };
                all["visiting"] = host.into();
                all
            }
            "post" => {
                let (file, who) = (PathBuf::from(text("file")), Some(text("privacy")).filter(|p| ["friends", "only_me"].contains(&&**p)).unwrap_or_else(|| "everyone".into()));
                if !d.budget.allows("posts") { return Err(format!("Already {} posted today, the most Settings allows", d.budget.used("posts"))) }
                if !file.is_file() { return Err("That file is not on this computer any more".into()) }
                d.puts_up(&file, &text("caption"), &who, dry).await?;
                if dry { done() } else { d.budget.spends("posts"); json!({ "ok": true }) }
            }
            _ => return Err(format!("unknown request {op}")),
        })
    }
}

impl OnTikTok {
    /// Out of the LIVE it is visiting, and there until it is.
    async fn leaves(&self) {
        self.other.leave.notify_one();
        let end = Instant::now() + Duration::from_secs(10);
        while !self.other.whose().is_empty() && Instant::now() < end { tokio::time::sleep(Duration::from_millis(50)).await }
    }
}

impl Here {
    async fn puts_up(&mut self, file: &Path, words: &str, who: &str, dry: bool) -> Result<(), String> { self.r.posts(file, words, who, dry).await }

    /// Those who follow it, two or three at a time. Who TikTok would not take isn't tried again that day.
    async fn follows_back(&mut self) -> Result<(), String> {
        let (file, now) = (self.b.paths.data.join("cache").join(format!("tiktok_followback_{}.json", self.b.n)), clock::now() * 1000.0);
        let mut tried: Map<String, Value> = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        tried.retain(|_, at| py::float(at).is_some_and(|at| now - at < DAYS * 1000.0));
        let not: Vec<String> = tried.keys().cloned().collect();
        let all = self.r.follows_back(&not, 2 + usize::from(self.b.roll() < 0.5)).await?;
        if all.is_empty() { return Ok(()) }
        for (who, _) in &all { tried.insert(who.clone(), (now as i64).into()); }
        let _ = write_whole(&file, Value::from(tried).to_string());
        let list = |took: bool| all.iter().filter(|a| a.1 == took).map(|a| format!("@{}", a.0)).collect::<Vec<_>>().join(", ");
        if all.iter().any(|a| a.1) { self.say(&format!("Followed back {}.", list(true))) }
        if all.iter().any(|a| !a.1) { self.say(&format!("TikTok did not take following back {}; not trying them again today.", list(false))) }
        Ok(())
    }

    /// Comments anywhere that name it. Those that were there when it first looks are only noted.
    async fn mentions(&mut self) -> Result<(), String> {
        let all = self.r.mentions().await?;
        let mut known = self.ledger();
        let first = known["mentions_started"] != true;
        known["mentions_started"] = true.into();
        let mut seen: Vec<String> = known["mentions"].as_array().into_iter().flatten().map(py::text).collect();
        for r in &all {
            let (by, said, url) = (py::text_or_empty(&r["handle"]), py::text_or_empty(&r["text"]), py::text_or_empty(&r["video"]));
            let key = py::cut(&format!("{by}|{said}"), 300).to_string();
            if seen.contains(&key) { continue }
            seen.push(key);
            let chat = chat_with(&by);
            if first || chat.is_empty() { continue }
            let name = Some(py::text_or_empty(&r["name"])).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("@{by}"));
            self.b.takes(json!({ "id": some_id(), "kind": "comment", "user_id": chat, "user_name": name, "channel_id": format!("comment_{}", video_in(&url)), "content": said, "video": url, "comment": { "handle": by, "text": said }, "mention": true })).await;
        }
        seen.drain(..seen.len().saturating_sub(400));
        known["mentions"] = seen.into();
        let _ = write_whole(&self.b.known_in("out"), known.to_string());
        Ok(())
    }

    // ── LIVEs ──────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Whether it is on a LIVE itself. Its page says so, which is asked for without opening anything.
    async fn looks_for_its_live(&mut self) {
        let me = self.r.me.clone();
        if self.r.profile(&me).await.is_some_and(|p| p["live"] == false) { return }
        match self.r.tunes_in(&me, false).await {
            Ok(Some(s)) => { let (b, w, at) = (self.b.clone(), self.p.w, self.p.own.is_at(&me)); self.b.meanwhile(async move { b.co_hosts(s, w, at).await }) }
            Ok(None) => {}
            Err(why) => self.b.warn(&format!("Its own LIVE: {why}")),
        }
    }

    fn was_there(&self, who: &str) -> bool { clock::now() - self.is_done("visited", who) < AGAIN }
    /// One to drop in on: that somebody sent it, of those it talks to, or of those it follows.
    async fn looks_for_lives(&mut self) -> Result<(), String> {
        while let Some(host) = self.p.shared.pop_front() { if !self.was_there(&host) && self.visits(&host, "shared").await? { return Ok(()) } }
        if self.p.w.of_chats {
            let some: Vec<String> = self.wrote_lately(7.0).into_iter().map(|(id, _)| user_of(&id)).filter(|w| !self.was_there(w)).take(6).collect();
            for who in some {
                if self.r.profile(&who).await.is_some_and(|p| p["live"] == true) && self.visits(&who, "chats").await? { return Ok(()) }
                self.r.hand.rest(800.0, 2000.0).await;
            }
        }
        if !self.p.w.of_followed { return Ok(()) }
        let live: Vec<String> = self.r.live_now().await?.into_iter().filter(|w| !self.was_there(w)).collect();
        let Some(host) = lock(&self.b.dice).one(&live).cloned() else { return Ok(()) };
        self.visits(&host, "following").await.map(drop)
    }
    /// Whether it is there now. It stays by itself, for as long as Settings has it.
    async fn visits(&mut self, host: &str, why: &'static str) -> Result<bool, String> {
        let Some(s) = self.r.tunes_in(host, true).await? else { return Ok(false) };
        self.has_done("visited", host, clock::now());
        self.budget.spends("visits");
        let (b, w, at, me) = (self.b.clone(), self.p.w, self.p.other.is_at(host), self.r.me.clone());
        let secs = w.minutes * 60.0 * self.between(0.6, 1.4);
        self.say(&format!("Visiting @{host}'s LIVE for {} minutes{}.", (secs / 60.0).round(), if w.dry { ", on a dry run" } else { "" }));
        self.b.meanwhile(async move { b.drops_in(s, w, at, me, secs, why).await });
        Ok(true)
    }
}

/// What was said on a LIVE, each once. Its page only ever has the last of it.
#[derive(Default)]
struct Heard { all: HashSet<String>, order: VecDeque<String> }
impl Heard {
    fn is_new(&mut self, r: &Value) -> bool {
        let key = ["kind", "name", "text"].map(|k| py::text_or_empty(&r[k])).join("|");
        if !self.all.insert(key.clone()) { return false }
        self.order.push_back(key);
        if self.order.len() > 2000 && let Some(old) = self.order.pop_front() { self.all.remove(&old); }
        true
    }
}

/// How often something may be said.
struct Often { said: Vec<f64>, most: usize, within: f64 }
impl Often {
    fn may(&mut self) -> bool { let now = clock::now(); self.said.retain(|t| now - t < self.within); self.said.len() < self.most }
    fn went(&mut self) { self.said.push(clock::now()) }
}

impl Bridge {
    /// Answers of a kind that nobody can say any more.
    fn drops(&self, what: &str) { while self.next_answer(|k| k == what).is_some() {} }

    /// Whether a LIVE is over: it says so twice, as it can also be gone for a moment.
    async fn is_over(&self, s: &Stream) -> bool { s.is_on().await.is_none() && { self.rest(3.0).await; s.is_on().await.is_none() } }

    /// On its own LIVE until that ends: what is said there is passed on, and the answers go in the chat.
    async fn co_hosts(self: Arc<Self>, s: Stream, w: Want, at: At) {
        let (me, mut heard, mut often) = (at.0.whose(), Heard::default(), Often { said: vec![], most: w.live_most, within: 60.0 });
        // What was said before it looked isn't answered.
        for r in s.chat().await.unwrap_or_default() { heard.is_new(&r); }
        self.is_live(true).await;
        let mut looked = Instant::now();
        while let Some(all) = s.chat().await {
            if all.is_empty() || looked.elapsed().as_secs_f64() > 30.0 * self.pace { looked = Instant::now(); if self.is_over(&s).await { break } }
            for r in all.iter().filter(|r| heard.is_new(r)) { if r["handle"] != *me { self.on_live(&json!({ "event": r["kind"], "name": r["name"], "handle": r["handle"], "text": r["text"] })) } }
            while often.may() && let Some((_, one)) = self.aside(|b| b.next_answer(|k| k == "live")).await {
                if !w.live_chat || one["chat"] == "voice" { continue }
                if self.goes_in(&s, &one, w.dry).await { often.went() }
            }
            self.rest(self.between(2.5, 3.5)).await;
        }
        s.leaves().await;
        self.aside(|b| b.drops("live")).await;
        self.is_live(false).await;
    }
    async fn goes_in(&self, s: &Stream, one: &Value, dry: bool) -> bool {
        let words = py::one_spaced(&py::text_or_empty(&one["text"]));
        let words = py::cut(&words, 150);
        if words.is_empty() { return false }
        if dry { self.say(&format!("[{}] DRY RUN, not said on the LIVE: {words}", self.on.name)); return true }
        match s.says(words).await { Ok(()) => true, Err(why) => { self.warn(&format!("Not said on the LIVE: {why}")); false } }
    }

    /// On somebody else's, as one of those who watch: it is greeted, it answers when it is meant, and it taps a few hearts.
    async fn drops_in(self: Arc<Self>, s: Stream, w: Want, at: At, me: String, secs: f64, why: &str) {
        let (host, end) = (at.0.whose(), Instant::now() + Duration::from_secs_f64(secs * self.pace));
        let called = s.is_on().await.filter(|n| !n.is_empty()).unwrap_or_else(|| host.clone());
        self.visits(&json!({ "host": host, "name": called, "on": true, "why": why })).await;
        if w.follows_host && !w.dry { s.follows().await; }
        let (mut heard, mut often) = (Heard::default(), Often { said: vec![], most: w.lines, within: 300.0 });
        for r in s.chat().await.unwrap_or_default() { heard.is_new(&r); }
        // What it says itself comes back with its username, or only with its name.
        let id = self.id.clone();
        let name = self.aside(move |b| py::text_or_empty(&crate::people::written(&b.paths.config(&format!("identity_{id}.json")))["display_name"])).await;
        let is_own = |r: &Value| r["handle"] == *me || !name.trim().is_empty() && r["name"] == *name.trim();
        self.on_visit(&json!({ "host": host, "event": "arrive", "name": called, "text": "" })).await;
        let soon = |low: f64, high: f64| Instant::now() + Duration::from_secs_f64(self.between(low, high) * self.pace);
        let (mut hearts, mut looks) = (soon(20.0, 80.0), soon(30.0, 30.0));
        while Instant::now() < end && let Some(all) = s.chat().await {
            for r in all.iter().filter(|r| heard.is_new(r)) {
                if !is_own(r) && ["comment", "join", "gift"].iter().any(|k| r["kind"] == *k) { self.on_visit(&json!({ "host": host, "event": r["kind"], "name": r["name"], "handle": r["handle"], "text": r["text"] })).await }
            }
            while let Some((_, one)) = self.aside(|b| b.next_answer(|k| k == "visit_say")).await {
                // What was meant for the one before is not said here, and what is too much isn't said later.
                if one["host"] != *host || !often.may() { continue }
                if self.goes_in(&s, &one, w.dry).await { often.went(); self.tell(json!({ "t": "visit_said", "host": host, "text": one["text"] })) }
            }
            if Instant::now() > hearts { hearts = soon(40.0, 130.0); if !w.dry { s.hearts(2 + (self.roll() * 4.0) as usize).await; } }
            if Instant::now() > looks { looks = soon(30.0, 30.0); if self.is_over(&s).await { self.say(&format!("[{}] @{host}'s LIVE ended.", self.on.name)); break } }
            tokio::select! { _ = at.0.leave.notified() => break, _ = self.rest(self.between(2.5, 4.0)) => {} }
        }
        s.leaves().await;
        self.visits(&json!({ "host": host, "on": false })).await;
        self.aside(|b| b.drops("visit_say")).await;
    }
}

/// Where a video is that somebody sent. "" when nothing says.
fn shared(m: &Value) -> String { m["links"].as_array().into_iter().flatten().map(|l| py::text_or_empty(&l["url"])).find(|u| on_tiktok(u) && !video_in(u).is_empty()).map(|u| u.split('?').next().unwrap_or("").to_string()).unwrap_or_default() }

/// What a message is where there is only room for words.
fn in_words(m: &Value) -> String {
    let (text, title, url) = (py::text_or_empty(&m["text"]), py::text_or_empty(&m["title"]), shared(m));
    let (at, called) = (if url.is_empty() { String::new() } else { format!(": {url}") }, if title.is_empty() { String::new() } else { format!(" ({title})") });
    let or = |what: &str| if text.is_empty() { what.to_string() } else { text.clone() };
    let said = match m["kind"].as_str().unwrap_or("") {
        "video" => format!("[shared a TikTok{at}{called}]{}{text}", if text.is_empty() { "" } else { " " }), "live" => format!("[shared a LIVE{called}]"),
        "unsupported" => "[sent something TikTok's website can't show: a sticker, a voice note or a post, maybe]".into(),
        "sticker" => or("[sent a sticker]"), "clip" => or("[sent a video]"), "photo" => or("[sent a photo]"), "voice" => or("[sent a voice note]"),
        _ => text.clone(),
    };
    let quote = py::text_or_empty(&m["quote"]);
    if said.is_empty() || quote.is_empty() { said } else { format!("[replying to: \"{}\"] {said}", py::cut(&quote, 160)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_says() {
        let video = json!([{ "url": "https://www.tiktok.com/@theo/video/7412345678901234567?x=1", "title": "" }]);
        for (m, is) in [
            (json!({ "kind": "video", "title": "Soup", "links": video, "text": "look" }), "[shared a TikTok: https://www.tiktok.com/@theo/video/7412345678901234567 (Soup)] look"),
            (json!({ "kind": "video", "title": "Soup", "text": "" }), "[shared a TikTok (Soup)]"), (json!({ "kind": "live", "title": "Cooking", "text": "x" }), "[shared a LIVE (Cooking)]"),
            (json!({ "kind": "clip", "text": "me" }), "me"), (json!({ "kind": "", "text": "yes", "quote": "you there?" }), "[replying to: \"you there?\"] yes"), (json!({ "kind": "", "text": "", "quote": "x" }), ""),
        ] { assert_eq!(in_words(&m), is) }
    }

    #[test]
    fn what_was_heard() {
        let mut h = Heard::default();
        let line = |n: usize| json!({ "kind": "comment", "name": "theo", "text": n.to_string() });
        assert!(h.is_new(&line(0)) && !h.is_new(&line(0)));
        for n in 1..=2000 { h.is_new(&line(n)); }
        // The first one is long gone by then.
        assert!(h.is_new(&line(0)) && !h.is_new(&line(2000)) && h.all.len() == 2000);
        let mut o = Often { said: vec![], most: 1, within: 60.0 };
        assert!(o.may());
        o.went();
        assert!(!o.may());
    }

    #[test]
    fn where_it_is() {
        let there = Arc::new(There::default());
        let at = there.is_at("theo");
        assert_eq!(there.whose(), "theo");
        drop(at);
        assert_eq!(there.whose(), "");
    }
}
