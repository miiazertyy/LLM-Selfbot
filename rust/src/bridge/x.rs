//! X's side of the bridge (app/platforms/snapchat/x_runner.js): its messages, the answers it gives in public, its own posts, and the
//! likes, reposts and follows it does there. All that is public is off until it is switched on, and counted for the day.
use super::{Bridge, desk::{self, Desk, Place, Start, Who}, web::Set};
use crate::{clock, paths::write_whole, py, sites::x::{self, Post, TABLE, X, chat_with, post_in, user_of}};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, sync::Arc, time::Duration};
use tokio::time::Instant;

/// What it is to do: x:, and what .env says over it.
struct Want {
    /// People it doesn't follow who would like to write to it, and after how long they may.
    requests: bool, accept: (f64, f64),
    mentions: bool, replies: bool, own: bool, own_posts: usize, hourly: usize, per_pass: usize, steps: usize, no_strangers: bool,
    /// What it does with what people send it, and with what they post.
    likes_sent: bool, reposts_sent: bool, likes_theirs: bool, reposts_theirs: bool, reads_theirs: bool, follows: bool,
    posts: bool, gap: f64, chars: usize, thread: usize,
}

impl Want {
    fn of(s: &Set) -> Self {
        let least = s.n("ACCEPT_DELAY_MIN", 120.0).max(0.0);
        Want {
            requests: s.on("ACCEPT_MESSAGE_REQUESTS", false), accept: (least, s.n("ACCEPT_DELAY_MAX", 600.0).max(least)),
            mentions: s.on("MENTIONS", false), replies: s.on("MENTION_REPLIES", true), own: s.on("OWN_REPLIES", true), own_posts: s.count("OWN_POSTS_WATCHED", 3.0).min(10), hourly: s.count("MENTIONS_PER_HOUR", 3.0), per_pass: s.count("MENTIONS_PER_PASS", 3.0), steps: s.count("MENTION_SCROLLS", 3.0).min(20), no_strangers: s.on("SKIP_STRANGERS", true),
            likes_sent: s.on("LIKE_SENT", false), reposts_sent: s.on("REPOST_SENT", false), likes_theirs: s.on("LIKE_THEIRS", false), reposts_theirs: s.on("REPOST_THEIRS", false), reads_theirs: s.on("WATCH", true) && s.on("THEIR_POSTS", true), follows: s.on("FOLLOW_BACK", false),
            posts: s.on("POSTING", false), gap: s.n("POST_MIN_GAP_MIN", 180.0) * 60.0, chars: s.count("POST_MAX_CHARS", 270.0), thread: s.count("THREAD_MAX", 1.0).clamp(1, 10),
        }
    }
}

/// What only X has.
pub(super) struct OnX {
    w: Want,
    /// Who asked to write to it, and when they may. Nothing for those that were answered.
    asked: HashMap<String, Option<Instant>>,
}
type Here = Desk<OnX>;

impl Bridge {
    pub(super) async fn x(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (start, w) = self.aside(move |b| {
            let set = b.web_set(&cfg);
            let (want, pace) = desk::Want::of(&set, 20.0, 8.0, (30.0, 90.0, 12.0));
            let limit = |k: &str, or: f64| set.n(k, or) as i64;
            let limits = vec![("likes", limit("LIKES_PER_DAY", 10.0)), ("reposts", limit("REPOSTS_PER_DAY", 2.0)), ("follows", limit("FOLLOWS_PER_DAY", 3.0)), ("replies", limit("REPLIES_PER_DAY", 10.0)), ("posts", limit("POSTS_PER_DAY", 2.0))];
            let (me, w) = (x::user(&set.own("USERNAME").unwrap_or_default()), Want::of(&set));
            (Start { habits: Default::default(), set, want, pace, me, limits }, w)
        }).await;
        self.sits_at(start, &TABLE, OnX { w, asked: HashMap::new() }).await
    }
}

impl Place for OnX {
    type Site = X;
    const PUBLIC: &'static [&'static str] = &["comment"];
    const OWN: &'static [&'static str] = &["post", "thread"];

    fn ready(d: &mut Here) -> String {
        for (what, least, most) in [("follows", 600.0, 1800.0), ("theirs", 60.0, 300.0)] { d.turns.later(what, d.between(least, most)) }
        String::new()
    }
    async fn who(d: &mut Here) -> Result<Who, String> {
        let (p, posts) = d.r.profile().await?;
        let card = json!({ "username": d.r.me, "display_name": p["name"], "bio": p["bio"], "followers": p["followers"], "following": p["following"], "posts": posts, "verified": p["verified"], "private": p["protected"] });
        Ok(Who { card, picture: big(&py::text_or_empty(&p["avatar"])) })
    }

    async fn goes_out(d: &mut Here) {
        if d.p.w.requests && d.turns.due("requests", 300.0) && let Err(why) = d.requests().await { d.b.warn(&format!("Message requests: {why}")) }
        if d.p.w.mentions && d.may_answer() && d.turns.due("mentions", d.between(600.0, 1200.0)) && let Err(why) = d.mentions().await { d.b.warn(&format!("What is said to it: {why}")) }
        if d.p.w.follows && d.budget.allows("follows") && d.turns.due("follows", d.between(2700.0, 5400.0)) && let Err(why) = d.follows_back().await { d.b.warn(&format!("Following back: {why}")) }
        if d.p.w.reads_theirs && d.turns.due("theirs", d.between(1200.0, 2400.0)) && let Err(why) = d.reads_theirs().await { d.b.warn(&format!("What they posted: {why}")) }
    }

    /// The posts among them, which it likes or passes on when it was told to.
    async fn was_sent(d: &mut Here, _: &str, links: Vec<String>) {
        let mut seen = HashSet::new();
        for url in links.iter().filter(|l| seen.insert(post_in(l)) && !post_in(l).is_empty()) { d.takes_to(url, d.p.w.likes_sent, d.p.w.reposts_sent).await }
    }

    fn may(d: &mut Here, kind: &str) -> bool { if kind == "comment" { d.may_answer() } else { d.p.w.posts && d.budget.allows("posts") && clock::now() - d.posted >= d.p.w.gap } }
    async fn answers(d: &mut Here, _: &str, url: &str, text: &str, _: &Value) -> Result<(), String> { let most = d.p.w.chars; d.r.replies(url, py::cut(text, most)).await }
    async fn answered(d: &mut Here, _: &str, _: &str, why: Option<&str>) { if why.is_none() { d.budget.spends("replies"); d.answered.push(clock::now()) } }

    async fn posts(d: &mut Here, one: &Value) {
        let post = d.post(one);
        if post.text.trim().is_empty() { return }
        if d.w.dry { return d.say(&format!("DRY RUN, not posted: {}", py::cut(&post.text, 70))) }
        match d.r.posts(&post).await {
            Ok(url) => { d.say(&format!("Posted: {}", py::cut(&post.text, 70))); d.has_gone_up(&url).await }
            Err(why) => d.b.warn(&format!("Not posted: {why}")),
        }
    }

    async fn does(d: &mut Here, op: &str, with: &Value) -> Result<Value, String> {
        let text = |k: &str| py::text_or_empty(&with[k]);
        let (chat, url) = (text("chat"), text("url"));
        let dry = d.w.dry || py::truthy(&with["dry_run"]);
        Ok(match op {
            "friends" => json!({ "ok": true, "requests": d.r.requests().await?.iter().map(|r| {
                let (name, who) = (py::text_or_empty(&r["name"]), py::text_or_empty(&r["handles"][0]));
                let id = [py::text_or_empty(&r["conversation"]), who.clone(), name.clone()].into_iter().find(|v| !v.is_empty());
                json!({ "name": name, "username": who, "avatar": r["avatar"], "preview": r["preview"], "id": id })
            }).collect::<Vec<_>>() }),
            "friend" => {
                let (name, who) = (text("name"), x::user(&text("name")));
                let room = d.r.requests().await?.iter().find(|r| r["name"] == *name || r["conversation"] == *name || !who.is_empty() && r["handles"].as_array().into_iter().flatten().any(|h| h.as_str().is_some_and(|h| h.eq_ignore_ascii_case(&who)))).map(|r| py::text_or_empty(&r["conversation"])).ok_or("that request is not there any more")?;
                d.r.answers_request(&room, py::truthy(&with["accept"])).await?;
                json!({ "ok": true })
            }
            "add_friend" | "follow" => if d.r.follows(&text("username")).await? { d.budget.spends("follows"); json!({ "ok": true }) } else { json!({ "ok": true, "already": true }) },
            "posts" => {
                let who = [user_of(&chat).to_string(), text("username")].into_iter().find(|w| !w.is_empty()).ok_or("nobody to look at")?;
                json!({ "ok": true, "posts": d.r.posts_of(&who, 12).await? })
            }
            "thread" => json!({ "ok": true, "posts": d.r.thread(&url, 2).await? }),
            "mentions" => json!({ "ok": true, "mentions": d.r.mentions(2).await?.iter().map(|t| json!({ "id": t["id"], "url": t["url"], "handle": t["handle"], "text": t["text"], "at": t["at"] })).collect::<Vec<_>>() }),
            "action" if text("action") == "quote" => {
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                let post = Post { text: format!("{}\n{url}", py::cut(&text("text"), d.p.w.chars)), ..Post::default() };
                let at = d.r.posts(&post).await?;
                d.budget.spends("posts");
                json!({ "ok": true, "url": at })
            }
            "action" => {
                let what = text("action");
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                if !d.r.presses(&url, &what, (400.0, 900.0)).await? { return Ok(json!({ "ok": true, "already": true })) }
                match &*what { "like" => d.budget.spends("likes"), "repost" => d.budget.spends("reposts"), _ => {} }
                json!({ "ok": true })
            }
            "post" => {
                let mut post = d.post(with);
                post.more = with["thread"].as_array().into_iter().flatten().take(9).map(|t| py::cut(&py::text(t), d.p.w.chars).to_string()).collect();
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                let url = d.r.posts(&post).await?;
                d.has_gone_up(&url).await;
                json!({ "ok": true, "url": url })
            }
            "out" => { let mut all = d.out(); all["busy"] = false.into(); all }
            _ => return Err(format!("unknown request {op}")),
        })
    }
}

impl Here {
    fn may_answer(&mut self) -> bool { self.budget.allows("replies") && self.is_calm(self.p.w.hourly) }

    /// What somebody, or it itself, would like to have up.
    fn post(&self, one: &Value) -> Post {
        let all = |k: &str, most: usize| one[k].as_array().into_iter().flatten().take(most).map(py::text).collect::<Vec<_>>();
        let pictures = Some(all("images", 4)).filter(|p| !p.is_empty()).unwrap_or_else(|| Some(py::text_or_empty(&one["image"])).filter(|p| !p.is_empty()).into_iter().collect());
        Post { text: py::cut(&py::text_or_empty(&one["text"]), self.p.w.chars).into(), pictures, more: all("thread", self.p.w.thread - 1).iter().map(|t| py::cut(t, self.p.w.chars).to_string()).collect() }
    }
    async fn has_gone_up(&mut self, url: &str) {
        self.budget.spends("posts");
        self.posted = clock::now();
        if !url.is_empty() { self.b.has_posted(&json!({ "chat": "", "newest": url, "fresh": true })).await }
    }

    /// Likes a post and passes it on, as far as it was told to and may today. It looks at it first.
    async fn takes_to(&mut self, url: &str, likes: bool, reposts: bool) {
        for (is, what, of) in [(likes, "like", "likes"), (reposts, "repost", "reposts")] {
            if !is || self.w.dry || !self.budget.allows(of) { continue }
            match self.r.presses(url, what, (2500.0, 6500.0)).await { Ok(true) => self.budget.spends(of), Ok(false) => {} Err(why) => self.b.warn(&format!("No {what}: {why}")) }
        }
    }

    /// What is said to it in public and it hasn't dealt with (cache/x_people/mentions_<n>.json). The first look only notes what is there
    /// already: nobody answers all that was ever said to them in one go.
    async fn mentions(&mut self) -> Result<(), String> {
        let mut all = if self.p.w.replies { self.r.mentions(self.p.w.steps).await? } else { vec![] };
        if self.p.w.own {
            let me = self.r.me.clone();
            for post in self.r.posts_of(&me, self.p.w.own_posts).await? {
                let url = py::text_or_empty(&post["url"]);
                all.extend(self.r.thread(&url, 2).await?.into_iter().filter(|t| !py::truthy(&t["mine"]) && t["id"] != post["id"] && py::truthy(&t["text"])));
            }
        }
        if all.is_empty() { return Ok(()) }
        let file = self.b.known_in("mentions");
        let was: Value = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut seen: Vec<String> = was["seen"].as_array().into_iter().flatten().map(py::text).collect();
        let (first, mut known): (bool, HashSet<String>) = (seen.is_empty(), seen.iter().cloned().collect());
        let mut new: Vec<&Value> = all.iter().filter(|t| known.insert(py::text_or_empty(&t["id"]))).collect();
        seen.extend(new.iter().map(|t| py::text_or_empty(&t["id"])));
        seen.drain(..seen.len().saturating_sub(500));
        let _ = write_whole(&file, json!({ "newest": all.iter().map(|t| py::text_or_empty(&t["id"])).max_by_key(|id| (id.len(), id.clone())), "seen": seen }).to_string());
        if first { self.say(&format!("{} already said to it: noted, not answered.", new.len())); return Ok(()) }
        new.sort_by_key(|t| py::int(&t["at"]).unwrap_or(0));
        let mut left = self.p.w.per_pass.min(self.p.w.hourly.saturating_sub(self.answered.len()));
        for t in new {
            if left == 0 { break }
            let (id, by, said, chat) = (py::text_or_empty(&t["id"]), py::text_or_empty(&t["handle"]), py::cut(&py::text_or_empty(&t["text"]), 2000).to_string(), chat_with(t["handle"].as_str().unwrap_or("")));
            let named = said.to_lowercase().contains(&self.r.me) || t["replyTo"].as_array().into_iter().flatten().any(|h| h.as_str().is_some_and(|h| h.eq_ignore_ascii_case(&self.r.me)));
            if chat.is_empty() || self.b.kind.system.contains(&&*by) || self.p.w.no_strangers && !named { continue }
            self.b.takes(json!({ "id": format!("mention:{id}"), "kind": "comment", "user_id": chat, "user_name": format!("@{by}"), "channel_id": format!("mention_{id}"), "content": said, "video": t["url"], "comment": { "username": by, "text": said } })).await;
            left -= 1;
        }
        Ok(())
    }

    /// People it doesn't follow who wrote to it, after the same wait as a friend request on Discord. One at a time.
    async fn requests(&mut self) -> Result<(), String> {
        for row in self.r.requests().await? {
            let (room, name) = (py::text_or_empty(&row["conversation"]), py::text_or_empty(&row["name"]));
            if room.is_empty() { continue }
            let wait = Duration::from_secs_f64(self.between(self.p.w.accept.0, self.p.w.accept.1) * self.b.pace);
            let Some(at) = *self.p.asked.entry(room.clone()).or_insert_with(|| Some(Instant::now() + wait)) else { continue };
            if Instant::now() < at { continue }
            self.p.asked.insert(room.clone(), None);
            if self.w.dry { self.say("DRY RUN, a message request is not taken."); continue }
            self.r.answers_request(&room, true).await?;
            self.say(&format!("Took the message request from {name}."));
            break
        }
        Ok(())
    }

    /// New followers, two at a time.
    async fn follows_back(&mut self) -> Result<(), String> {
        if self.w.dry { return Ok(()) }
        for who in self.r.followers().await?.iter().filter(|p| !py::truthy(&p["following"])).take(2) {
            if !self.budget.allows("follows") { break }
            let who = py::text_or_empty(&who["handle"]);
            if self.r.follows(&who).await? { self.budget.spends("follows"); self.say(&format!("Followed @{who} back.")) }
            self.r.hand.rest(4000.0, 12000.0).await;
        }
        Ok(())
    }

    /// What somebody it talks to has posted.
    async fn reads_theirs(&mut self) -> Result<(), String> {
        if let Some(url) = self.looks_at_one().await? { self.takes_to(&url, self.p.w.likes_theirs, self.p.w.reposts_theirs).await }
        Ok(())
    }
}

/// The same picture, big enough for the card. X has its size in its name.
fn big(url: &str) -> String {
    for size in ["_normal.", "_bigger.", "_mini.", "_x96.", "_200x200."] { if let Some((a, b)) = url.rsplit_once(size) { return format!("{a}_400x400.{b}") } }
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn its_picture() {
        for (url, is) in [("https://pbs.twimg.com/profile_images/1/a_normal.jpg", "https://pbs.twimg.com/profile_images/1/a_400x400.jpg"), ("https://pbs.twimg.com/a_x96.png", "https://pbs.twimg.com/a_400x400.png"), ("https://pbs.twimg.com/a_400x400.jpg", "https://pbs.twimg.com/a_400x400.jpg"), ("", "")] { assert_eq!(big(url), is) }
    }
}
