//! Reddit's side of the bridge (app/platforms/snapchat/reddit_runner.js): its chats, its inbox, the comments it writes, its own posts,
//! and the upvotes, joins and follows it does there.
//!
//! Reddit doesn't lock an account it minds, it hides it, and says nothing. So everything public is off until it is switched on and
//! counted for the day, it only takes part where it was told to, and after it says something in public it looks whether anybody
//! else can see it (`is_hidden`). When not, everything public stops, and its card says so.
use super::{Bridge, desk::{Desk, Place, Start, Who}, web::{Set, Then, then}};
use crate::{clock, gallery::lock, paths::write_whole, py, sites::{reddit::{self, Post, Reddit, TABLE, chat_with, sub_in, user_of}}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, sync::Arc, time::Duration};
use tokio::time::Instant;

const DAY: f64 = 86400.0;

/// What it is to do: reddit:, and what .env says over it.
struct Want {
    looks_hidden: bool,
    /// Invitations to chat, and after how long they are taken.
    invites: bool, accept: (f64, f64),
    inbox: bool, replies: bool, mentions: bool, hourly: usize, per_pass: usize, steps: usize, no_strangers: bool,
    comments: bool, comment_chars: usize, fresh: bool, score: i64, no_locked: bool,
    posts: bool, to_subs: bool, gap: f64, post_chars: usize, flair: bool,
    /// What it does with what people send it, and with what they post.
    upvotes_sent: bool, saves: bool, upvotes_theirs: bool, reads_theirs: bool, joins: bool, follows: bool,
    /// Where it may take part at all.
    subs: Vec<String>,
}

impl Want {
    fn of(s: &Set) -> Self {
        let clean = |w: &str| Some(w.trim().trim_matches('/').to_lowercase()).map(|w| w.strip_prefix("r/").map(String::from).unwrap_or(w)).filter(|w| (1..=21).contains(&w.len()) && w.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'));
        let least = s.n("ACCEPT_DELAY_MIN", 120.0).max(0.0);
        Want {
            looks_hidden: s.on("CHECK_SHADOWBAN", true),
            invites: s.on("ACCEPT_CHAT_INVITES", false), accept: (least, s.n("ACCEPT_DELAY_MAX", 600.0).max(least)),
            inbox: s.on("INBOX", true), replies: s.on("INBOX_REPLIES", true), mentions: s.on("INBOX_MENTIONS", true), hourly: s.count("INBOX_PER_HOUR", 3.0), per_pass: s.count("INBOX_PER_PASS", 3.0), steps: s.count("INBOX_SCROLLS", 3.0).min(20), no_strangers: s.on("SKIP_STRANGERS", true),
            comments: s.on("COMMENTS", false), comment_chars: s.count("COMMENT_MAX_CHARS", 1200.0), fresh: s.on("COMMENT_FRESH_ONLY", true), score: s.n("COMMENT_MIN_SCORE", 5.0) as i64, no_locked: s.on("SKIP_LOCKED", true),
            posts: s.on("POSTING", false), to_subs: s.said("POST_WHERE").is_some_and(|w| w == "subreddits"), gap: s.n("POST_MIN_GAP_MIN", 240.0) * 60.0, post_chars: s.count("POST_MAX_CHARS", 1500.0), flair: s.on("POST_FLAIR", true),
            upvotes_sent: s.on("UPVOTE_SENT", false), saves: s.on("SAVE", false), upvotes_theirs: s.on("UPVOTE_THEIRS", false), reads_theirs: s.on("WATCH", true) && s.on("THEIR_POSTS", true), joins: s.on("JOIN_SUBS", false), follows: s.on("FOLLOW_USERS", false),
            subs: s.said("SUBREDDITS").unwrap_or_default().split([',', ';', '\n']).filter_map(clean).collect(),
        }
    }
}

/// What only Reddit has.
pub(super) struct OnReddit {
    w: Want,
    /// Nobody else can see what it says, and why it thinks so.
    hidden: Option<&'static str>,
    invited: HashMap<String, Option<Instant>>, joined: HashSet<String>,
}
type Here = Desk<OnReddit>;

impl Bridge {
    pub(super) async fn reddit(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (start, w) = self.aside(move |b| {
            let set = b.web_set(&cfg);
            let (want, pace) = super::desk::Want::of(&set, 25.0, 8.0, (30.0, 90.0, 12.0));
            let limit = |k: &str, or: f64| set.n(k, or) as i64;
            let limits = vec![("upvotes", limit("UPVOTES_PER_DAY", 15.0)), ("joins", limit("JOINS_PER_DAY", 2.0)), ("follows", limit("FOLLOWS_PER_DAY", 3.0)), ("replies", limit("REPLIES_PER_DAY", 10.0)), ("comments", limit("COMMENTS_PER_DAY", 6.0)), ("posts", limit("POSTS_PER_DAY", 1.0))];
            let (me, w) = (reddit::user(&set.own("USERNAME").unwrap_or_default()), Want::of(&set));
            (Start { habits: Default::default(), set, want, pace, me, limits }, w)
        }).await;
        self.sits_at(start, &TABLE, OnReddit { w, hidden: None, invited: HashMap::new(), joined: HashSet::new() }).await
    }
}

impl Place for OnReddit {
    type Site = Reddit;
    const PUBLIC: &'static [&'static str] = &["comment", "post_comment"];
    const OWN: &'static [&'static str] = &["post"];

    fn trouble(&self) -> Option<String> { self.hidden.map(|why| format!("Reddit is hiding this account. {why}")) }
    async fn begins(d: &mut Here) {
        if !d.p.w.looks_hidden { return }
        if let Ok(Some(why)) = d.r.is_hidden("").await { d.is_hiding(why, "stays off").await }
    }
    fn ready(d: &mut Here) -> String {
        // The public things wait until it has settled in.
        for (what, least, most) in [("comments", 300.0, 1200.0), ("meets", 600.0, 1800.0), ("theirs", 60.0, 300.0)] { d.turns.later(what, d.between(least, most)) }
        if d.p.w.subs.is_empty() { "Its own profile and the threads it is already in.".into() } else { format!("Taking part in r/{}.", d.p.w.subs.join(", r/")) }
    }
    async fn who(d: &mut Here) -> Result<Who, String> {
        let me = d.r.me.clone();
        let p = d.r.profile(&me).await?;
        Ok(Who { card: json!({ "username": me, "name": format!("u/{me}"), "karma": p["karma"], "years": p["years"] }), picture: py::text_or_empty(&p["avatar"]) })
    }
    async fn goes_out(d: &mut Here) {
        if d.p.w.invites && d.turns.due("invites", d.between(240.0, 420.0)) && let Err(why) = d.invites().await { d.b.warn(&format!("Invitations: {why}")) }
        if d.p.w.inbox && d.may_answer() && d.turns.due("inbox", d.between(120.0, 240.0)) && let Err(why) = d.inbox().await { d.b.warn(&format!("Its inbox: {why}")) }
        if d.p.hidden.is_some() { return }
        if d.p.w.comments && d.budget.allows("comments") && d.turns.due("comments", d.between(1200.0, 3600.0)) && let Err(why) = d.finds_a_post().await { d.b.warn(&format!("Looking for a post: {why}")) }
        if (d.p.w.follows || d.p.w.joins) && d.turns.due("meets", d.between(1800.0, 5400.0)) && let Err(why) = d.meets().await { d.b.warn(&format!("Following: {why}")) }
        if d.p.w.reads_theirs && d.turns.due("theirs", d.between(300.0, 900.0)) && let Err(why) = d.reads_theirs().await { d.b.warn(&format!("What they posted: {why}")) }
    }

    /// The posts among them, which it likes when it was told to.
    async fn was_sent(d: &mut Here, _: &str, links: Vec<String>) {
        for url in links.iter().filter(|l| !reddit::post_in(l).is_empty()) {
            if d.p.hidden.is_some() { return }
            if d.p.w.upvotes_sent && d.budget.allows("upvotes") && d.r.presses(url, "upvote").await.is_ok() { d.budget.spends("upvotes") }
            if d.p.w.saves && d.p.w.upvotes_sent { let _ = d.r.presses(url, "save").await; }
        }
    }

    fn may(d: &mut Here, kind: &str) -> bool {
        match kind { "comment" => d.may_answer(), "post_comment" => d.p.hidden.is_none() && d.budget.allows("comments") && !d.turns.waits("public"), _ => d.p.w.posts && d.p.hidden.is_none() && d.budget.allows("posts") && clock::now() - d.posted >= d.p.w.gap }
    }
    async fn answers(d: &mut Here, _: &str, url: &str, text: &str, _: &Value) -> Result<(), String> { let most = d.p.w.comment_chars; d.r.replies(url, py::cut(text, most)).await }
    async fn answered(d: &mut Here, kind: &str, url: &str, why: Option<&str>) {
        if let Some(why) = why { if kind == "post_comment" { d.refuses(&sub_in(url), why) } return }
        d.budget.spends(if kind == "post_comment" { "comments" } else { "replies" });
        if kind == "comment" { d.answered.push(clock::now()) }
        d.is_seen(url).await
    }
    /// A post of its own. The bridge writes one piece of text for every platform: here its first line is the title.
    async fn posts(d: &mut Here, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (title, body) = titled(&format!("{}\n{}", text("title"), text("text")), d.p.w.post_chars);
        let to = if d.p.w.to_subs { match d.a_sub() { Some(s) => s, None => return } } else { String::new() };
        if title.is_empty() { return }
        match d.r.posts(&Post { title, text: body, picture: text("image"), to: to.clone(), flair: d.p.w.flair, dry: d.w.dry, ..Post::default() }).await {
            Ok(url) => {
                d.say(&format!("Posted {}{}.", if to.is_empty() { "to its own profile".into() } else { format!("to r/{to}") }, if d.w.dry { " (dry run)" } else { "" }));
                if d.w.dry { return }
                d.budget.spends("posts");
                d.posted = clock::now();
                d.b.has_posted(&json!({ "chat": "", "newest": url, "fresh": true })).await;
            }
            Err(why) => { d.b.warn(&format!("Not posted: {why}")); d.refuses(&to, &why) }
        }
    }

    async fn does(d: &mut Here, op: &str, with: &Value) -> Result<Value, String> {
        let text = |k: &str| py::text_or_empty(&with[k]);
        let (chat, url, yes) = (text("chat"), text("url"), |k: &str| py::truthy(&with[k]));
        let dry = d.w.dry || yes("dry_run");
        Ok(match op {
            "friends" => json!({ "ok": true, "requests": d.r.invites().await?.iter().map(|r| json!({ "name": r["name"], "username": py::text_or_empty(&r["people"][0]), "avatar": r["avatar"] })).collect::<Vec<_>>() }),
            "friend" => {
                let room = d.r.invites().await?.iter().find(|r| r["name"] == with["name"]).map(|r| py::text_or_empty(&r["room"])).ok_or("that invitation is not there any more")?;
                d.r.answers_invite(&room, yes("accept")).await?;
                json!({ "ok": true })
            }
            "add_friend" | "follow" => { let new = d.r.follows(&text("username")).await?; if new { json!({ "ok": true }) } else { json!({ "ok": true, "already": true }) } }
            "posts" => {
                let who = [user_of(&chat).to_string(), text("username"), d.r.me.clone()].into_iter().find(|w| !w.is_empty()).unwrap_or_default();
                json!({ "ok": true, "posts": d.r.posts_of(&who, py::int(&with["n"]).unwrap_or(5).clamp(1, 50) as usize).await? })
            }
            "thread" => { let (post, comments) = d.r.thread(&url).await?; json!({ "ok": true, "post": post, "comments": comments }) }
            "inbox" => { let seen = d.seen(); json!({ "ok": true, "inbox": d.r.inbox(d.p.w.steps).await?.into_iter().filter(|r| !seen.contains_key(&py::text_or_empty(&r["id"]))).collect::<Vec<_>>() }) }
            // Where it may take part, and what each of them said the last time.
            "subs" => { let was = d.refused(); json!({ "ok": true, "subreddits": d.p.w.subs.iter().map(|s| json!({ "name": s, "refused": was.get(s) })).collect::<Vec<_>>() }) }
            "action" => {
                let what = Some(text("action")).filter(|a| !a.is_empty()).unwrap_or("upvote".into());
                if what == "upvote" && !d.budget.allows("upvotes") { return Err("no upvotes left today".into()) }
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                d.r.presses(&url, &what).await?;
                if what == "upvote" { d.budget.spends("upvotes") }
                json!({ "ok": true })
            }
            "comment" => {
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                d.r.replies(&url, py::cut(&text("text"), d.p.w.comment_chars)).await?;
                d.budget.spends("comments");
                d.is_seen(&url).await;
                json!({ "ok": true, "url": url })
            }
            "post" => {
                let to = if with["where"].is_null() { if d.p.w.to_subs { d.a_sub().unwrap_or_default() } else { String::new() } } else { text("where").trim().trim_start_matches("r/").to_lowercase() };
                if !to.is_empty() && !to.starts_with("u_") && !d.p.w.subs.contains(&to) { return Err(format!("r/{to} is not on its list")) }
                let url = d.r.posts(&Post { title: text("title"), text: text("text"), link: text("link"), picture: py::text_or_empty(&with["images"][0]), to, flair: d.p.w.flair, dry }).await?;
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                d.budget.spends("posts");
                d.posted = clock::now();
                json!({ "ok": true, "id": reddit::post_in(&url), "url": url })
            }
            "out" => { let mut all = d.out(); all["hidden"] = d.p.hidden.is_some().into(); all }
            _ => return Err(format!("unknown request {op}")),
        })
    }
}

impl Here {
    fn may_answer(&mut self) -> bool { self.p.hidden.is_none() && self.budget.allows("replies") && self.is_calm(self.p.w.hourly) }

    /// After anything public: whether it is there for everybody, or only for itself.
    async fn is_seen(&mut self, url: &str) {
        if !self.p.w.looks_hidden { return }
        self.r.hand.rest(4000.0, 8000.0).await;
        if let Ok(Some(why)) = self.r.is_hidden(url).await { self.is_hiding(why, "has stopped").await }
    }
    async fn is_hiding(&mut self, why: &'static str, what: &str) {
        self.p.hidden = Some(why);
        self.b.wrong("Reddit", &format!("Reddit is hiding this account: {why} Everything public {what}."));
        self.is_well().await;
        self.b.attention("shadowbanned").await;
    }

    // ── Where it takes part ────────────────────────────────────────────────────────────────────────────────────────────

    /// A subreddit that wouldn't have it is left alone for a week: to try again and again is how an account gets noticed.
    fn refuses(&self, sub: &str, why: &str) {
        if sub.is_empty() || then(why) != Then::Never { return }
        let mut all = self.refused();
        all.insert(sub.into(), json!({ "why": py::cut(why, 200), "at": clock::secs() }));
        let _ = write_whole(&self.b.known_in("refused"), Value::from(all).to_string());
        self.b.warn(&format!("r/{sub} would not take it: {why}"));
    }
    fn refused(&self) -> Map<String, Value> { fs::read(self.b.known_in("refused")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn open_subs(&self) -> Vec<&String> {
        let no = self.refused();
        self.p.w.subs.iter().filter(|s| no.get(*s).is_none_or(|r| clock::now() - py::float(&r["at"]).unwrap_or(0.0) > 7.0 * DAY)).collect()
    }
    fn a_sub(&self) -> Option<String> { lock(&self.b.dice).one(&self.open_subs()).map(|s| s.to_string()) }

    /// What it has dealt with in its inbox, and which posts it thought about (cache/reddit_people/inbox_<n>.json).
    fn seen(&self) -> Map<String, Value> { fs::read(self.b.known_in("inbox")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn has_seen(&self, all: &mut Map<String, Value>, id: String) {
        all.insert(id, clock::secs().into());
        while all.len() > 1000 { let Some(old) = all.keys().next().cloned() else { break }; all.shift_remove(&old); }
        let _ = write_whole(&self.b.known_in("inbox"), Value::from(all.clone()).to_string());
    }

    /// The answers and mentions it hasn't dealt with.
    async fn inbox(&mut self) -> Result<(), String> {
        let rows = self.r.inbox(self.p.w.steps).await?;
        let (mut seen, mut left) = (self.seen(), self.p.w.per_pass.min(self.p.w.hourly.saturating_sub(self.answered.len())));
        for row in rows {
            let text = |k: &str| py::text_or_empty(&row[k]);
            let (id, by, said, url, mention) = (text("id"), text("author"), text("text"), text("url"), row["kind"] == "mention");
            if left == 0 { break }
            if seen.contains_key(&id) || if mention { !self.p.w.mentions } else { !self.p.w.replies } || url.is_empty() || by.is_empty() || by == self.r.me || self.b.kind.system.contains(&&*by) { continue }
            if self.p.w.no_strangers && mention && !said.to_lowercase().contains(&self.r.me) { continue }
            self.has_seen(&mut seen, id.clone());
            // Nobody answers what was said two days ago: that is what was there before the account was added.
            let at = py::float(&row["at"]).unwrap_or(0.0) / 1000.0;
            if at > 0.0 && clock::now() - at > 2.0 * DAY { continue }
            let (chat, said) = (chat_with(&by), py::cut(&said, 2000));
            let mut one = json!({ "id": format!("inbox:{id}"), "kind": "comment", "user_id": chat, "user_name": format!("u/{by}"), "channel_id": format!("inbox_{id}"), "content": said, "video": url, "comment": { "username": by, "text": said } });
            if mention { one["mention"] = true.into() }
            self.b.takes(one).await;
            left -= 1;
            self.r.hand.rest(600.0, 1800.0).await;
        }
        Ok(())
    }

    /// Who would like to chat, after the same wait as a friend request on Discord.
    async fn invites(&mut self) -> Result<(), String> {
        let mut taken = 0;
        for row in self.r.invites().await? {
            let room = py::text_or_empty(&row["room"]);
            let wait = Duration::from_secs_f64(self.between(self.p.w.accept.0, self.p.w.accept.1) * self.b.pace);
            let Some(at) = *self.p.invited.entry(room.clone()).or_insert_with(|| Some(Instant::now() + wait)) else { continue };
            if Instant::now() < at || taken == 2 { continue }
            self.p.invited.insert(room.clone(), None);
            taken += 1;
            if self.w.dry { self.say("DRY RUN, a chat invitation is not taken."); continue }
            if self.r.answers_invite(&room, true).await.is_ok() { self.say("Took a chat invitation.") }
            self.r.hand.rest(1500.0, 3500.0).await;
        }
        Ok(())
    }

    /// A post to write something under that nobody asked for, in one of the subreddits it may take part in.
    async fn finds_a_post(&mut self) -> Result<(), String> {
        let Some(sub) = self.a_sub() else { return Ok(()) };
        let rows = self.r.newest_in(&sub).await?;
        let (mut seen, now) = (self.seen(), clock::now() * 1000.0);
        let is = |p: &Value, k: &str| py::truthy(&p[k]);
        let some: Vec<&Value> = rows.iter().filter(|p| !is(p, "mine") && !is(p, "promoted") && !is(p, "nsfw") && !(self.p.w.no_locked && is(p, "locked"))).filter(|p| !self.p.w.fresh || !is(p, "at") || now - py::float(&p["at"]).unwrap_or(0.0) < 36.0 * 3_600_000.0)
            .filter(|p| py::int(&p["score"]).unwrap_or(0) >= self.p.w.score && !seen.contains_key(&format!("comment:{}", py::text_or_empty(&p["id"])))).take(5).collect();
        let Some(p) = lock(&self.b.dice).one(&some).copied() else { return Ok(()) };
        let text = |k: &str| py::text_or_empty(&p[k]);
        let (id, by, url) = (text("id"), text("author"), text("url"));
        self.has_seen(&mut seen, format!("comment:{id}"));
        let url = if url.is_empty() { format!("https://www.reddit.com/r/{sub}/comments/{id}/") } else { url };
        self.b.takes(json!({ "id": format!("comment:{id}"), "kind": "post_comment", "user_id": Some(chat_with(&by)).filter(|c| !c.is_empty()).unwrap_or("rd_someone".into()), "user_name": format!("u/{by}"), "channel_id": format!("post_{id}"),
            "content": format!("{}\n{}", text("title"), py::cut(&text("text"), 1500)).trim(), "video": url, "why": "theirs" })).await;
        Ok(())
    }

    /// Follows somebody it talks to, or joins a subreddit it takes part in.
    async fn meets(&mut self) -> Result<(), String> {
        if self.w.dry { return Ok(()) }
        if self.p.w.follows && self.budget.allows("follows") && let Some(who) = self.contacts().into_iter().find(|(id, c)| self.is_somebody(id) && !py::truthy(&c["followed"])).map(|c| c.0) {
            if self.r.follows(user_of(&who)).await? { self.budget.spends("follows") }
            self.b.aside(move |b| b.contacts(|all| { all.get_mut(&who)?["followed"] = true.into(); Some(()) })).await;
        }
        if self.p.w.joins && self.budget.allows("joins") && let Some(sub) = self.open_subs().into_iter().find(|s| !self.p.joined.contains(*s)).cloned() {
            self.p.joined.insert(sub.clone());
            if self.r.joins(&sub).await? { self.budget.spends("joins") }
        }
        Ok(())
    }

    /// What somebody it talks to has posted.
    async fn reads_theirs(&mut self) -> Result<(), String> {
        let Some(newest) = self.looks_at_one().await? else { return Ok(()) };
        if self.p.w.upvotes_theirs && !self.w.dry && self.budget.allows("upvotes") { self.r.presses(&newest, "upvote").await?; self.budget.spends("upvotes") }
        Ok(())
    }
}

/// The first line is the title, without what a model writes before one. The rest is what is under it.
fn titled(said: &str, most: usize) -> (String, String) {
    let mut lines = said.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut title = lines.next().unwrap_or("").trim_start_matches('#').trim();
    for begin in ["title:", "post:"] { if title.get(..begin.len()).is_some_and(|b| b.eq_ignore_ascii_case(begin)) { title = title[begin.len()..].trim() } }
    (py::cut(title, 300).into(), py::cut(&lines.collect::<Vec<_>>().join("\n"), most).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::seat::Social;
    #[test]
    fn what_it_says() {
        assert_eq!(titled("\n## Title: Soup  \n\nis good\n  so good ", 99), ("Soup".into(), "is good\nso good".into()));
        assert_eq!(titled("é", 99), ("é".into(), String::new()));
        for (url, is) in [("https://i.redd.it/a.jpg", true), ("https://styles.redditmedia.com/t5/a.png", true), ("https://www.redditstatic.com/a.png", true), ("https://redditmedia.com.evil.example/a", false), ("http://i.redd.it/a", false), ("https://x.redd.it/a", false), ("about:blank", false)] { assert_eq!(Reddit::is_its(url), is, "{url}") }
    }
}
