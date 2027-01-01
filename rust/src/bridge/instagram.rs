//! Instagram's side of the bridge (app/platforms/snapchat/instagram_runner.js): its messages, the stories, Reels and posts it looks
//! at, and what it says in public. All that others see of it is off until it is switched on, and counted for the day.
use super::{Bridge, desk::{self, Desk, Place, Start, Who, described}, feeds::some_id, web::Set};
use crate::{clock, hours, paths::write_whole, py, sites::instagram::{self, Instagram, TABLE, chat_with, is_story, newest, on_instagram, post_in, user_of}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, path::{Path, PathBuf}, sync::Arc, time::Duration};
use tokio::time::Instant;

/// What it is to do: instagram:, and what .env says over it.
struct Want {
    /// People who would like to write to it, and after how long they may; who it follows, and who may follow it.
    requests: bool, accept: (f64, f64), follows: bool, lets_in: bool,
    /// In a group it only answers when one of these is said.
    names: Vec<String>,
    voice: bool,
    /// What people have up: whether it looks, and what it does with it then.
    posts: bool, stories: bool, answers_stories: bool, likes_sent: bool, comments_sent: bool, likes_theirs: bool, comments_theirs: bool,
    /// What is said under its own posts.
    comments: bool, hourly: usize, own_posts: usize,
    reels: bool, minutes: f64, likes_reels: f64,
    notes: bool, note_hours: f64,
    /// When nobody is to see that it is there.
    night: Option<String>,
}

impl Want {
    fn of(s: &Set) -> Self {
        let (least, looks) = (s.n("ACCEPT_DELAY_MIN", 300.0).max(0.0), s.on("WATCH", true));
        Want {
            requests: s.on("ACCEPT_MESSAGE_REQUESTS", false), accept: (least, s.n("ACCEPT_DELAY_MAX", 3600.0).max(least)), follows: s.on("FOLLOW_BACK", false), lets_in: s.on("ACCEPT_FOLLOW_REQUESTS", false),
            names: s.said("TRIGGER").unwrap_or_default().split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect(),
            voice: s.on("VOICE_NOTES", false),
            posts: looks && s.on("THEIR_POSTS", true), stories: s.on("STORIES_WATCH", true), answers_stories: s.on("STORIES_REPLY", false),
            likes_sent: s.on("LIKE_SENT", false), comments_sent: s.on("COMMENT_SENT", false), likes_theirs: s.on("LIKE_THEIRS", false), comments_theirs: s.on("COMMENT_THEIRS", false),
            comments: s.on("COMMENTS", false), hourly: s.count("COMMENTS_PER_HOUR", 8.0), own_posts: s.count("COMMENTS_POSTS", 3.0).clamp(1, 9),
            reels: s.on("REELS", false), minutes: s.n("REELS_MINUTES", 5.0).clamp(0.5, 60.0), likes_reels: s.n("REELS_LIKE_PERCENT", 10.0) / 100.0,
            notes: s.on("NOTES", false), note_hours: s.n("NOTES_HOURS", 12.0).max(1.0),
            night: s.on("NIGHT_ACTIVITY_STATUS", false).then(|| s.said("NIGHT_HOURS").unwrap_or_default()).filter(|h| !h.is_empty()),
        }
    }
}

/// A post it was sent, or that somebody just put up: looked at a little later, as a person does.
struct Later { at: Instant, url: String, chat: String, likes: bool, comments: bool, why: &'static str }

/// A few minutes on Reels. Its messages come first, and it goes on after.
struct Scrolls { until: Instant, pool: Vec<Value>, known: HashSet<String>, seen: usize, liked: usize, told: usize }

/// What only Instagram has.
pub(super) struct OnInstagram {
    w: Want,
    /// Who asked to write to it, and when they may. Nothing for those that were answered.
    asked: HashMap<String, Option<Instant>>,
    /// The same ones as the page was last told.
    shown: Option<(Instant, Vec<Value>)>,
    later: VecDeque<Later>,
    scrolls: Option<Scrolls>,
    ringing: HashSet<String>,
    /// Whether others see that it is there, as it was last set.
    active: Option<bool>,
}
type Here = Desk<OnInstagram>;

const DAYS: f64 = 86400.0;

impl Bridge {
    pub(super) async fn instagram(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (start, w) = self.aside(move |b| {
            let set = b.web_set(&cfg);
            let (want, pace) = desk::Want::of(&set, 12.0, 10.0, (20.0, 60.0, 20.0));
            let limit = |k: &str, or: f64| set.n(k, or) as i64;
            let limits = vec![("likes", limit("LIKES_PER_DAY", 20.0)), ("comments", limit("COMMENTS_PER_DAY", 3.0)), ("reels", limit("REELS_SESSIONS", 3.0)), ("posts", limit("POSTS_PER_DAY", 3.0)), ("stories", limit("STORIES_PER_DAY", 2.0)), ("story_replies", limit("STORY_REPLIES_PER_DAY", 3.0))];
            let (me, w) = (instagram::user(&set.own("USERNAME").unwrap_or_default()), Want::of(&set));
            (Start { set, want, pace, me, limits }, w)
        }).await;
        self.sits_at(start, &TABLE, OnInstagram { w, asked: HashMap::new(), shown: None, later: VecDeque::new(), scrolls: None, ringing: HashSet::new(), active: None }).await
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
    fn is_for_it(d: &Here, text: &str) -> bool { d.p.w.names.is_empty() || names(text, &d.p.w.names) }
    fn in_words(m: &Value) -> String { in_words(m) }

    async fn sees(d: &mut Here, rows: &[Value]) {
        let now: HashSet<String> = rows.iter().filter(|r| r["calling"] == true).map(|r| py::text_or_empty(&r["chat"])).filter(|c| !c.is_empty()).collect();
        let was = std::mem::replace(&mut d.p.ringing, now.clone());
        if was == now { return }
        d.b.aside(move |b| { for c in now.difference(&was) { b.call(c, "ringing") } for c in was.difference(&now) { b.call(c, "ended") } }).await
    }
    /// Who they are, once a week, before they are answered; and when they last wrote.
    async fn meets(d: &mut Here, chat: &str) {
        let old = py::float(&d.contacts().get(chat).cloned().unwrap_or_default()["profiled"]).unwrap_or(0.0);
        let p = if clock::now() - old > 7.0 * DAYS { d.r.profile(&user_of(chat)).await.ok() } else { None };
        d.keeps(chat, move |c| {
            c.insert("wrote".into(), clock::now().into());
            let Some(p) = p else { return };
            c.insert("bio".into(), py::cut(&py::text_or_empty(&p["bio"]), 400).into());
            for k in ["followers", "verified", "private"] { c.insert(k.into(), p[k].clone()); }
            c.insert("profiled".into(), clock::now().into());
        }).await
    }

    async fn goes_out(d: &mut Here) {
        let quiet = d.is_quiet().await;
        if d.p.w.requests && d.turns.due("requests", 300.0) && let Err(why) = d.requests().await { d.b.warn(&format!("Message requests: {why}")) }
        if (d.p.w.follows || d.p.w.lets_in) && !d.w.dry && d.turns.due("follows", d.between(1800.0, 4200.0)) && let Err(why) = d.follows_back().await { d.b.warn(&format!("Followers: {why}")) }
        if d.p.w.comments && d.is_calm(d.p.w.hourly) && d.turns.due("comments", d.between(480.0, 960.0)) && let Err(why) = d.comments().await { d.b.warn(&format!("Comments: {why}")) }
        if d.p.w.posts && d.turns.due("theirs", d.between(240.0, 480.0)) && let Err(why) = d.reads_theirs().await { d.b.warn(&format!("What they posted: {why}")) }
        if d.p.w.stories && !quiet && !d.w.dry && d.turns.due("stories", d.between(360.0, 720.0)) && let Err(why) = d.watches_theirs().await { d.b.warn(&format!("Their stories: {why}")) }
        d.takes_to_one().await;
        if d.p.w.notes && !quiet && d.turns.due("note", d.p.w.note_hours * 3600.0 * d.between(0.8, 1.2)) { d.asks_for_a_note().await }
        if let Some(hours) = d.p.w.night.clone() && d.turns.due("active", 600.0) { d.is_seen(hours::quiet_until(&hours, clock::now() as i64).is_none()).await }
        if d.p.w.reels && !quiet && d.p.scrolls.is_none() && d.budget.allows("reels") && d.turns.due("reels", d.between(5400.0, 14_400.0)) { d.begins_to_scroll() }
        if let Err(why) = d.scrolls().await { d.p.scrolls = None; d.b.warn(&format!("Reels: {why}")) }
    }

    async fn was_sent(d: &mut Here, chat: &str, links: Vec<String>) {
        for url in links.iter().filter(|l| on_instagram(l)) { d.keeps_for_later(url, chat, 40.0, 240.0, (d.p.w.likes_sent, d.p.w.comments_sent), "sent") }
    }

    fn may(d: &mut Here, kind: &str) -> bool {
        match kind { "comment" => d.is_calm(d.p.w.hourly), "post_comment" => d.budget.allows("comments") && !d.turns.waits("public"), "story_reply" => d.budget.allows("story_replies") && !d.turns.waits("public"), _ => !d.turns.waits("public") }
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
            "friends" => {
                if d.p.shown.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(180)) {
                    let all = d.r.requests().await?.iter().map(|r| json!({ "name": r["name"], "username": instagram::user(&py::text_or_empty(&r["name"])), "avatar": r["avatar"], "preview": r["preview"], "id": Some(py::text_or_empty(&r["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| py::text_or_empty(&r["name"])) })).collect();
                    d.p.shown = Some((Instant::now(), all));
                }
                json!({ "ok": true, "requests": d.p.shown.as_ref().map(|s| &s.1) })
            }
            "friend" => {
                let it = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| text("id"));
                d.p.shown = None;
                d.r.answers_request(&it, with["accept"] != false).await?;
                json!({ "ok": true })
            }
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
            "out" => { let mut all = d.out(); all["busy"] = if d.p.scrolls.is_some() { "scrolling Reels".into() } else { json!(false) }; all }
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
    async fn is_quiet(&self) -> bool { let cfg = self.b.cfg().await.1; self.b.aside(move |b| b.quiet_until(&cfg).is_some()).await }

    /// Something about one of those it knows, written down.
    async fn keeps(&self, chat: &str, f: impl FnOnce(&mut Map<String, Value>) + Send + 'static) {
        let chat = chat.to_string();
        self.b.aside(move |b| b.contacts(|all| { f(all.get_mut(&chat)?.as_object_mut()?); Some(()) })).await;
    }
    /// What was done already, of stories and of posts (cache/instagram_people/out_<n>.json): who and when.
    fn is_done(&self, what: &str, id: &str) -> f64 { py::float(&crate::people::written(&self.b.known_in("out"))[what][id]).unwrap_or(0.0) / 1000.0 }
    fn has_done(&self, what: &str, id: &str, at: f64) {
        let file = self.b.known_in("out");
        let mut all: Value = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        all[what][id] = ((at * 1000.0) as i64).into();
        let when = |v: &Value| py::float(v).unwrap_or(0.0);
        if let Some(s) = all["stories"].as_object_mut() { s.retain(|_, at| when(at) > (clock::now() - 7.0 * DAYS) * 1000.0) }
        if let Some(e) = all["engaged"].as_object_mut() && e.len() > 400 { let mut of: Vec<(String, Value)> = std::mem::take(e).into_iter().collect(); of.sort_by(|a, b| when(&b.1).total_cmp(&when(&a.1))); of.truncate(400); e.extend(of) }
        let _ = write_whole(&file, all.to_string());
    }

    /// Those who wrote in the last three days, the last one first.
    fn wrote_lately(&self) -> Vec<(String, Value)> {
        let when = |c: &Value| py::float(&c["wrote"]).unwrap_or(0.0);
        let mut all: Vec<(String, Value)> = self.contacts().into_iter().filter(|(id, c)| self.is_somebody(id) && clock::now() - when(c) < 3.0 * DAYS).collect();
        all.sort_by(|a, b| when(&b.1).total_cmp(&when(&a.1)));
        all
    }

    // ── What people have up ────────────────────────────────────────────────────────────────────────────────────────────

    /// Somebody's posts, for their card on the page. `only`: nobody has to hear of a new one.
    async fn has_these(&self, chat: &str, all: &[Value], only: bool) {
        let (posts, new): (Value, String) = (all.iter().map(|p| json!({ "id": p["id"], "kind": p["kind"], "url": p["url"], "caption": p["caption"], "pinned": p["pinned"], "cover": p["cover"] })).collect(), newest(all));
        self.keeps(chat, move |c| {
            // Nothing there is mostly a page that didn't come: looked at again in an hour.
            if new.is_empty() { c.insert("posts_at".into(), (clock::now() - 5.0 * 3600.0).into()); return }
            c.insert("posts".into(), posts);
            c.insert("posts_at".into(), clock::now().into());
            if !only || !c.get("newest").is_some_and(py::truthy) { c.insert("newest".into(), new.into()); }
        }).await
    }
    async fn reads_theirs(&mut self) -> Result<(), String> {
        let Some((chat, c)) = self.wrote_lately().into_iter().find(|(_, c)| clock::now() - py::float(&c["posts_at"]).unwrap_or(0.0) > 6.0 * 3600.0) else { return Ok(()) };
        let all = self.r.posts_of(&user_of(&chat), 6).await?;
        self.has_these(&chat, &all, false).await;
        let (was, url) = (py::text_or_empty(&c["newest"]), newest(&all));
        if url.is_empty() || url == was { return Ok(()) }
        self.b.has_posted(&json!({ "chat": chat, "newest": url, "fresh": !was.is_empty() })).await;
        // The first look only says what was there already.
        if !was.is_empty() { self.keeps_for_later(&url, &chat, 20.0, 80.0, (self.p.w.likes_theirs, self.p.w.comments_theirs), "theirs") }
        Ok(())
    }
    fn keeps_for_later(&mut self, url: &str, chat: &str, least: f64, most: f64, (likes, comments): (bool, bool), why: &'static str) {
        let code = post_in(url);
        if !(likes || comments) || self.w.dry || code.is_empty() || self.is_done("engaged", &code) > 0.0 || self.p.later.iter().any(|l| post_in(&l.url) == code) { return }
        let at = Instant::now() + Duration::from_secs_f64(self.between(least, most) * self.b.pace);
        self.p.later.push_back(Later { at, url: url.into(), chat: chat.into(), likes, comments, why });
        if self.p.later.len() > 20 { self.p.later.pop_front(); }
    }
    /// The next of those whose time has come: liked, and something said under it, as far as it may today.
    async fn takes_to_one(&mut self) {
        let Some(l) = self.p.later.iter().position(|l| l.at <= Instant::now()).and_then(|i| self.p.later.remove(i)) else { return };
        let code = post_in(&l.url);
        self.has_done("engaged", &code, clock::now());
        if l.likes && self.budget.allows("likes") {
            match self.r.presses(&l.url, "like", (2500.0, 7000.0)).await { Ok(true) => { self.budget.spends("likes"); self.say(&format!("Liked {}.", l.url)) } Ok(false) => {} Err(why) => self.b.warn(&format!("No like: {why}")) }
        }
        if l.comments && self.budget.allows("comments") {
            let name = self.called(&l.chat).await;
            self.b.takes(json!({ "id": some_id(), "kind": "post_comment", "user_id": l.chat, "user_name": name, "channel_id": format!("post_{code}"), "content": "", "video": l.url, "why": l.why })).await
        }
    }
    async fn called(&self, chat: &str) -> String { let of = chat.to_string(); Some(self.b.aside(move |b| b.name(&of)).await).filter(|n| !n.is_empty()).unwrap_or_else(|| Self::at(chat)) }

    /// The story of one of those who wrote lately. Nobody's is looked at again for five hours.
    async fn watches_theirs(&mut self) -> Result<(), String> {
        let due: Vec<String> = self.wrote_lately().into_iter().map(|(id, _)| id).filter(|id| clock::now() - self.is_done("stories", &user_of(id)) > 5.0 * 3600.0).take(5).collect();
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

    /// People it doesn't know who wrote to it, after the same wait as a friend request on Discord. One at a time.
    async fn requests(&mut self) -> Result<(), String> {
        for row in self.r.requests().await? {
            let name = py::text_or_empty(&row["name"]);
            if name.is_empty() { continue }
            let wait = Duration::from_secs_f64(self.between(self.p.w.accept.0, self.p.w.accept.1) * self.b.pace);
            let Some(at) = *self.p.asked.entry(name.clone()).or_insert_with(|| Some(Instant::now() + wait)) else { continue };
            if Instant::now() < at { continue }
            self.p.asked.insert(name.clone(), None);
            if self.w.dry { self.say("DRY RUN, a message request is not taken."); continue }
            self.r.answers_request(&name, true).await?;
            self.p.shown = None;
            self.say(&format!("Took the message request from {name}."));
            break
        }
        Ok(())
    }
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

    // ── What is said under its own posts ───────────────────────────────────────────────────────────────────────────────

    /// What is new under its posts (cache/instagram_people/comments_<n>.json). What was there when a post is first looked at is only
    /// noted: nobody answers all that was ever said in one go.
    async fn comments(&mut self) -> Result<(), String> {
        let (me, file) = (self.r.me.clone(), self.b.known_in("comments"));
        let mut all: Value = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let mut left = self.p.w.hourly.saturating_sub(self.answered.len());
        for post in self.r.posts_of(&me, self.p.w.own_posts).await? {
            let (id, url) = (py::text_or_empty(&post["id"]), py::text_or_empty(&post["url"]));
            let first = !all["posts"][&id].is_array();
            let mut seen: Vec<String> = all["posts"][&id].as_array().into_iter().flatten().map(py::text).collect();
            for c in self.r.comments(&url).await? {
                let (by, said) = (py::text_or_empty(&c["username"]), py::text_or_empty(&c["text"]));
                let key = py::cut(&format!("{by}|{said}"), 300).to_string();
                if seen.contains(&key) { continue }
                let chat = chat_with(&by);
                let answers = !first && c["mine"] != true && !chat.is_empty() && !self.b.kind.system.contains(&&*by);
                // What there is no room for in this hour is new the next time as well.
                if answers && left == 0 { continue }
                seen.push(key);
                if !answers { continue }
                left -= 1;
                self.b.takes(json!({ "id": some_id(), "kind": "comment", "user_id": chat, "user_name": format!("@{by}"), "channel_id": format!("comment_{id}"), "content": said, "video": url, "comment": { "username": by, "text": said } })).await;
            }
            seen.drain(..seen.len().saturating_sub(400));
            all["posts"][&id] = seen.into();
            let _ = write_whole(&file, all.to_string());
            self.r.hand.rest(2000.0, 5000.0).await;
        }
        Ok(())
    }

    // ── What it does for itself ────────────────────────────────────────────────────────────────────────────────────────

    async fn asks_for_a_note(&self) { self.b.takes(json!({ "id": some_id(), "kind": "note", "user_id": "note", "user_name": "its Note", "channel_id": "note", "content": "" })).await }
    async fn is_seen(&mut self, on: bool) {
        if self.p.active == Some(on) || self.w.dry { return }
        match self.r.shows_when(on).await {
            Ok(Some(())) => { self.p.active = Some(on); self.say(if on { "Others see when it is there." } else { "Nobody sees when it is there, for the night." }) }
            Ok(None) => { self.turns.later("active", 6.0 * 3600.0); self.b.warn("Instagram has no switch for who sees that it is there, so that stays as it is.") }
            Err(why) => self.b.warn(&format!("Who sees that it is there: {why}")),
        }
    }
    async fn puts_up(&mut self, file: &Path, words: &str, story: bool) -> Result<String, String> {
        if story { self.r.puts_up_a_story(file, py::cut(words, 300)).await?; return Ok(String::new()) }
        let at = self.r.posts(file, py::cut(words, 2200)).await?;
        if !at.is_empty() { self.b.has_posted(&json!({ "chat": "", "newest": at, "fresh": true })).await }
        Ok(at)
    }

    fn begins_to_scroll(&mut self) {
        if self.p.scrolls.is_some() { return }
        self.budget.spends("reels");
        let pool = crate::people::written(&self.b.known_in("seen")).as_array().cloned().unwrap_or_default();
        let known = pool.iter().map(|v| py::text_or_empty(&v["id"])).collect();
        let secs = self.p.w.minutes * 60.0 * self.between(0.7, 1.3);
        self.say(&format!("Scrolling Reels for about {} minutes.", self.p.w.minutes));
        self.p.scrolls = Some(Scrolls { until: Instant::now() + Duration::from_secs_f64(secs * self.b.pace), pool, known, seen: 0, liked: 0, told: 0 });
    }
    /// Each for a few seconds, some liked, and the best of them kept to talk about.
    async fn scrolls(&mut self) -> Result<(), String> {
        let Some(mut s) = self.p.scrolls.take() else { return Ok(()) };
        while Instant::now() < s.until {
            let Some(v) = self.r.reel().await? else { break };
            let (url, by, words) = (py::text_or_empty(&v["url"]), py::text_or_empty(&v["handle"]), py::text_or_empty(&v["caption"]));
            // One without an address is known by whose it is and its words.
            let id = Some(py::text_or_empty(&v["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| format!("{by}|{words}"));
            if id != "|" && !s.known.contains(&id) {
                let secs = if self.b.roll() < 0.25 { self.between(15.0, 35.0) } else { self.between(4.0, 13.0) };
                if !self.is_undisturbed(secs).await { self.p.scrolls = Some(s); return Ok(()) }
                s.known.insert(id.clone());
                s.seen += 1;
                let likes = v["liked"] != true && !self.w.dry && self.b.roll() < self.p.w.likes_reels && self.budget.allows("likes");
                let liked = likes && self.r.likes_reel(&v["index"]).await.is_ok();
                if liked { self.budget.spends("likes"); s.liked += 1 }
                s.pool.push(json!({ "id": id, "url": url, "handle": by, "caption": words, "liked": liked, "at": clock::now() }));
                // Two of them are looked at properly, to have something to talk about.
                if s.told < 2 && !url.is_empty() && (liked || self.b.roll() < 0.15) { s.told += 1; self.b.came_across(url, None) }
            } else if !self.is_undisturbed(0.5).await { self.p.scrolls = Some(s); return Ok(()) }
            self.r.next_reel().await?;
        }
        s.pool.drain(..s.pool.len().saturating_sub(50));
        let _ = write_whole(&self.b.known_in("seen"), Value::from(s.pool).to_string());
        self.say(&format!("Reels: {} watched, {} liked.", s.seen, s.liked));
        Ok(())
    }
}

fn room_of(c: &Value) -> String { ["room", "thread"].iter().map(|k| py::text_or_empty(&c[*k])).find(|r| !r.is_empty()).unwrap_or_default() }
/// Somebody who was never written to, and whose username is only the name on the list, written as one.
fn made_up(id: &str, c: &Value) -> bool { room_of(c).is_empty() && !py::truthy(&c["wrote"]) && !py::truthy(&c["profiled"]) && chat_with(&py::text_or_empty(&c["name"])) == id }

/// Whether one of these is said in it, as a word of its own.
fn names(text: &str, all: &[String]) -> bool {
    let text = text.to_lowercase();
    let is_end = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
    all.iter().any(|n| text.match_indices(&**n).any(|(i, _)| is_end(text[..i].chars().next_back()) && is_end(text[i + n.len()..].chars().next())))
}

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
    fn who_is_meant() {
        let all = ["alicia".to_string(), "ali".to_string()];
        for (text, is) in [("hey Alicia!", true), ("ali", true), ("alicias cat", false), ("malicia", false), ("", false), ("@ali_b hi", false)] { assert_eq!(names(text, &all), is, "{text}") }
    }

    #[test]
    fn who_was_made_up() {
        assert!(made_up("ig_theo", &json!({ "name": "Theo" })));
        for c in [json!({ "name": "Theo", "thread": "12345" }), json!({ "name": "Theo", "wrote": 1.0 }), json!({ "name": "Theo Wav" })] { assert!(!made_up("ig_theo", &c), "{c}") }
    }
}
