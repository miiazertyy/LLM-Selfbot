//! What an account does by itself where there are posts to scroll through, which is the same on Instagram and on TikTok: it sees what
//! those it talks to put up, likes some of it and says something under it, answers what is said under its own, takes in who would
//! like to write to it, and goes through the feed for a while now and then. All that others see of it is counted for the day.
use super::{desk::{Desk, Place}, feeds::some_id, web::Set};
use crate::{clock, hours, paths::write_whole, py, sites::seat::{Feed, Social}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, time::Duration};
use tokio::time::Instant;

pub(super) const DAYS: f64 = 86400.0;

/// What of that it is to do, as Settings has it, and what it has in mind.
#[derive(Default)]
pub(super) struct Habits {
    /// People who would like to write to it, and after how long they may.
    pub requests: bool, accept: (f64, f64),
    /// In a group it only answers when one of these is said.
    names: Vec<String>,
    /// What people post: whether it looks, and what it does with it then.
    pub posts: bool, likes_sent: bool, comments_sent: bool, likes_theirs: bool, comments_theirs: bool,
    /// What is said under its own posts.
    pub comments: bool, pub hourly: usize, pub own_posts: usize,
    pub feed: bool, minutes: f64, likes_feed: f64,
    /// When nobody is to see that it is there, and whether others do, as it was last set.
    pub night: Option<String>, active: Option<bool>,
    /// Who asked to write to it, and when they may. Nothing for those that were answered. And the same ones as the page was last told.
    asked: HashMap<String, Option<Instant>>, shown: Option<(Instant, Vec<Value>)>,
    later: VecDeque<Later>,
    scrolls: Option<Scrolls>,
}

/// A post it was sent, or that somebody just put up: looked at a little later, as a person does.
struct Later { at: Instant, url: String, chat: String, likes: bool, comments: bool, why: &'static str }

/// A few minutes of the feed. Its messages come first, and it goes on after.
struct Scrolls { until: Instant, pool: Vec<Value>, known: HashSet<String>, seen: usize, liked: usize, told: usize }

impl Habits {
    /// `feed`: what .env calls its feed, and how many of a hundred it likes. `hourly`: how many answers under its own posts.
    pub(super) fn of(s: &Set, (feed, liked): (&str, f64), hourly: f64, own: &str) -> Self {
        let (least, looks) = (s.n("ACCEPT_DELAY_MIN", 300.0).max(0.0), s.on("WATCH", true));
        Habits {
            requests: s.on("ACCEPT_MESSAGE_REQUESTS", false), accept: (least, s.n("ACCEPT_DELAY_MAX", 3600.0).max(least)),
            names: s.said("TRIGGER").unwrap_or_default().split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect(),
            posts: looks && s.on("THEIR_POSTS", true), likes_sent: s.on("LIKE_SENT", false), comments_sent: s.on("COMMENT_SENT", false), likes_theirs: s.on("LIKE_THEIRS", false), comments_theirs: s.on("COMMENT_THEIRS", false),
            comments: s.on("COMMENTS", false), hourly: s.count("COMMENTS_PER_HOUR", hourly), own_posts: s.count(own, 3.0).clamp(1, 9),
            feed: s.on(feed, false), minutes: s.n(&format!("{feed}_MINUTES"), 5.0).clamp(0.5, 60.0), likes_feed: s.n(&format!("{feed}_LIKE_PERCENT"), liked) / 100.0,
            night: s.on("NIGHT_ACTIVITY_STATUS", false).then(|| s.said("NIGHT_HOURS").unwrap_or_default()).filter(|h| !h.is_empty()),
            ..Habits::default()
        }
    }
    /// Whether it is meant by what was said in a group.
    pub(super) fn is_named(&self, text: &str) -> bool { self.names.is_empty() || names(text, &self.names) }
    pub(super) fn is_scrolling(&self) -> bool { self.scrolls.is_some() }
}

/// What was done already, of stories, LIVEs and posts: who and when, for as long as it matters.
fn when(v: &Value) -> f64 { py::float(v).unwrap_or(0.0) }

impl<P: Place> Desk<P> {
    pub(super) async fn is_quiet(&self) -> bool { let cfg = self.b.cfg().await.1; self.b.aside(move |b| b.quiet_until(&cfg).is_some()).await }
    /// What somebody is called, or else their username.
    pub(super) async fn called(&self, chat: &str) -> String { let of = chat.to_string(); Some(self.b.aside(move |b| b.name(&of)).await).filter(|n| !n.is_empty()).unwrap_or_else(|| Self::at(chat)) }

    /// Something about one of those it knows, written down.
    pub(super) async fn keeps(&self, chat: &str, f: impl FnOnce(&mut Map<String, Value>) + Send + 'static) {
        let chat = chat.to_string();
        self.b.aside(move |b| b.contacts(|all| { f(all.get_mut(&chat)?.as_object_mut()?); Some(()) })).await;
    }
    /// They wrote, and that is when. With who they are, which is looked up once a week.
    pub(super) async fn has_met(&self, chat: &str, p: Option<Value>) {
        self.keeps(chat, move |c| {
            c.insert("wrote".into(), clock::now().into());
            let Some(p) = p else { return };
            c.insert("bio".into(), py::cut(&py::text_or_empty(&p["bio"]), 400).into());
            for k in ["followers", "verified", "private"] { c.insert(k.into(), p[k].clone()); }
            c.insert("profiled".into(), clock::now().into());
        }).await
    }
    pub(super) fn is_known(&self, chat: &str) -> bool { clock::now() - when(&self.contacts().get(chat).cloned().unwrap_or_default()["profiled"]) < 7.0 * DAYS }

    /// What was done already, of stories, LIVEs and posts (cache/<people>/out_<n>.json): who and when.
    pub(super) fn ledger(&self) -> Value { fs::read(self.b.known_in("out")).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({})) }
    pub(super) fn is_done(&self, what: &str, id: &str) -> f64 { when(&crate::people::written(&self.b.known_in("out"))[what][id]) / 1000.0 }
    pub(super) fn has_done(&self, what: &str, id: &str, at: f64) {
        let mut all = self.ledger();
        all[what][id] = ((at * 1000.0) as i64).into();
        for k in ["stories", "visited"] { if let Some(s) = all[k].as_object_mut() { s.retain(|_, at| when(at) > (clock::now() - 7.0 * DAYS) * 1000.0) } }
        if let Some(e) = all["engaged"].as_object_mut() && e.len() > 400 { let mut of: Vec<(String, Value)> = std::mem::take(e).into_iter().collect(); of.sort_by(|a, b| when(&b.1).total_cmp(&when(&a.1))); of.truncate(400); e.extend(of) }
        let _ = write_whole(&self.b.known_in("out"), all.to_string());
    }

    /// Those who wrote in so many days, the last one first.
    pub(super) fn wrote_lately(&self, days: f64) -> Vec<(String, Value)> {
        let mut all: Vec<(String, Value)> = self.contacts().into_iter().filter(|(id, c)| self.is_somebody(id) && clock::now() - when(&c["wrote"]) < days * DAYS).collect();
        all.sort_by(|a, b| when(&b.1["wrote"]).total_cmp(&when(&a.1["wrote"])));
        all
    }
}

impl<P: Place> Desk<P> where P::Site: Feed {
    // ── Who writes to it ───────────────────────────────────────────────────────────────────────────────────────────────

    /// People it doesn't know who wrote to it, after the same wait as a friend request on Discord. One at a time.
    pub(super) async fn requests(&mut self) -> Result<(), String> {
        for row in self.r.requests().await? {
            let name = py::text_or_empty(&row["name"]);
            if name.is_empty() { continue }
            let wait = Duration::from_secs_f64(self.between(self.h.accept.0, self.h.accept.1) * self.b.pace);
            let Some(at) = *self.h.asked.entry(name.clone()).or_insert_with(|| Some(Instant::now() + wait)) else { continue };
            if Instant::now() < at { continue }
            self.h.asked.insert(name.clone(), None);
            if self.w.dry { self.say("DRY RUN, a message request is not taken."); continue }
            self.r.answers_request(&name, true).await?;
            self.h.shown = None;
            self.say(&format!("Took the message request from {name}."));
            break
        }
        Ok(())
    }
    /// The same for the page, which asks often: looked at again after three minutes.
    pub(super) async fn who_asks(&mut self) -> Result<Value, String> {
        if self.h.shown.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(180)) {
            let all = self.r.requests().await?.iter().map(|r| json!({ "name": r["name"], "username": P::Site::asker(r), "avatar": r["avatar"], "preview": r["preview"], "id": Some(py::text_or_empty(&r["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| py::text_or_empty(&r["name"])) })).collect();
            self.h.shown = Some((Instant::now(), all));
        }
        Ok(json!({ "ok": true, "requests": self.h.shown.as_ref().map(|s| &s.1) }))
    }
    pub(super) async fn answers_one(&mut self, with: &Value) -> Result<Value, String> {
        let who = ["name", "id"].iter().map(|k| py::text_or_empty(&with[*k])).find(|n| !n.is_empty()).unwrap_or_default();
        self.h.shown = None;
        self.r.answers_request(&who, with["accept"] != false).await?;
        Ok(json!({ "ok": true }))
    }

    // ── What people have up ────────────────────────────────────────────────────────────────────────────────────────────

    /// Somebody's posts, for their card on the page. `only`: nobody has to hear of a new one.
    pub(super) async fn has_these(&self, chat: &str, all: &[Value], only: bool) {
        let new = P::Site::newest(all).map(P::Site::known_by).unwrap_or_default();
        let posts: Value = all.iter().map(|p| { let mut one = json!({ "id": p["id"], "kind": p["kind"], "url": p["url"], "caption": p["caption"], "pinned": p["pinned"], "cover": p["cover"] }); if p["views"].is_string() { one["views"] = p["views"].clone() } one }).collect();
        self.keeps(chat, move |c| {
            // Nothing there is mostly a page that didn't come: looked at again in an hour.
            if new.is_empty() { c.insert("posts_at".into(), (clock::now() - 5.0 * 3600.0).into()); return }
            c.insert("posts".into(), posts);
            c.insert("posts_at".into(), clock::now().into());
            if !only || !c.get("newest").is_some_and(py::truthy) { c.insert("newest".into(), new.into()); }
        }).await
    }
    pub(super) async fn reads_theirs(&mut self) -> Result<(), String> {
        let Some((chat, c)) = self.wrote_lately(3.0).into_iter().find(|(_, c)| clock::now() - when(&c["posts_at"]) > 6.0 * 3600.0) else { return Ok(()) };
        let all = self.r.posts_of(&P::Site::user_of(&chat), 6).await?;
        self.has_these(&chat, &all, false).await;
        let was = py::text_or_empty(&c["newest"]);
        let Some(new) = P::Site::newest(&all).filter(|p| P::Site::known_by(p) != was) else { return Ok(()) };
        let url = py::text_or_empty(&new["url"]);
        self.b.has_posted(&json!({ "chat": chat, "newest": url, "fresh": !was.is_empty() })).await;
        // The first look only says what was there already.
        if !was.is_empty() { self.keeps_for_later(&url, &chat, 20.0, 80.0, (self.h.likes_theirs, self.h.comments_theirs), "theirs") }
        Ok(())
    }
    pub(super) fn was_shown(&mut self, url: &str, chat: &str) { self.keeps_for_later(url, chat, 40.0, 240.0, (self.h.likes_sent, self.h.comments_sent), "sent") }
    fn keeps_for_later(&mut self, url: &str, chat: &str, least: f64, most: f64, (likes, comments): (bool, bool), why: &'static str) {
        let id = P::Site::post_in(url);
        if !(likes || comments) || self.w.dry || id.is_empty() || self.is_done("engaged", &id) > 0.0 || self.h.later.iter().any(|l| P::Site::post_in(&l.url) == id) { return }
        let at = Instant::now() + Duration::from_secs_f64(self.between(least, most) * self.b.pace);
        self.h.later.push_back(Later { at, url: url.into(), chat: chat.into(), likes, comments, why });
        if self.h.later.len() > 20 { self.h.later.pop_front(); }
    }
    /// The next of those whose time has come: liked, and something said under it, as far as it may today.
    pub(super) async fn takes_to_one(&mut self) {
        let Some(l) = self.h.later.iter().position(|l| l.at <= Instant::now()).and_then(|i| self.h.later.remove(i)) else { return };
        let (id, (kind, place)) = (P::Site::post_in(&l.url), P::Site::UNDER);
        self.has_done("engaged", &id, clock::now());
        if l.likes && self.budget.allows("likes") {
            match self.r.presses(&l.url, "like", (2500.0, 7000.0)).await { Ok(true) => { self.budget.spends("likes"); self.say(&format!("Liked {}.", l.url)) } Ok(false) => {} Err(why) => self.b.warn(&format!("No like: {why}")) }
        }
        if l.comments && self.budget.allows("comments") {
            let name = self.called(&l.chat).await;
            self.b.takes(json!({ "id": some_id(), "kind": kind, "user_id": l.chat, "user_name": name, "channel_id": format!("{place}{id}"), "content": "", "video": l.url, "why": l.why })).await
        }
    }

    // ── What is said under its own posts ───────────────────────────────────────────────────────────────────────────────

    /// What is new under its posts (cache/<people>/comments_<n>.json). What was there when a post is first looked at is only noted:
    /// nobody answers all that was ever said in one go.
    pub(super) async fn comments(&mut self) -> Result<(), String> {
        let (me, file, (kept, whose)) = (self.r.me.clone(), self.b.known_in("comments"), P::Site::KEPT);
        let mut all: Value = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let mut left = self.h.hourly.saturating_sub(self.answered.len());
        for post in self.r.posts_of(&me, self.h.own_posts).await? {
            let (id, url) = (py::text_or_empty(&post["id"]), py::text_or_empty(&post["url"]));
            let first = !all[kept][&id].is_array();
            let mut seen: Vec<String> = all[kept][&id].as_array().into_iter().flatten().map(py::text).collect();
            for c in self.r.comments(&url).await? {
                let (by, said) = (py::text_or_empty(&c[whose]), py::text_or_empty(&c["text"]));
                let key = py::cut(&format!("{by}|{said}"), 300).to_string();
                if seen.contains(&key) { continue }
                let chat = P::Site::chat_with(&by);
                let answers = !first && c["mine"] != true && by != me && !chat.is_empty() && !self.b.kind.system.contains(&&*by);
                // What there is no room for in this hour is new the next time as well.
                if answers && left == 0 { continue }
                seen.push(key);
                if !answers { continue }
                left -= 1;
                self.b.takes(json!({ "id": some_id(), "kind": "comment", "user_id": chat, "user_name": format!("@{by}"), "channel_id": format!("comment_{id}"), "content": said, "video": url, "comment": { whose: by, "text": said } })).await;
            }
            seen.drain(..seen.len().saturating_sub(400));
            all[kept][&id] = seen.into();
            let _ = write_whole(&file, all.to_string());
            self.r.hand.rest(2000.0, 5000.0).await;
        }
        Ok(())
    }

    // ── What it does for itself ────────────────────────────────────────────────────────────────────────────────────────

    /// Whether others see that it is there: not in its night, where it has hours for that.
    pub(super) async fn is_seen(&mut self) {
        let Some(hours) = self.h.night.as_ref().filter(|_| !self.w.dry) else { return };
        let on = hours::quiet_until(hours, clock::now() as i64).is_none();
        if self.h.active == Some(on) { return }
        match self.r.shows_when(on).await {
            Ok(Some(())) => { self.h.active = Some(on); self.say(if on { "Others see when it is there." } else { "Nobody sees when it is there, for the night." }) }
            Ok(None) => { self.turns.later("active", 6.0 * 3600.0); self.b.warn(&format!("{} has no switch for who sees that it is there, so that stays as it is.", self.b.on.name)) }
            Err(why) => self.b.warn(&format!("Who sees that it is there: {why}")),
        }
    }

    pub(super) fn begins_to_scroll(&mut self) {
        if self.h.scrolls.is_some() { return }
        let (key, name) = P::Site::FEED;
        self.budget.spends(key);
        let pool = crate::people::written(&self.b.known_in("seen")).as_array().cloned().unwrap_or_default();
        let known = pool.iter().map(|v| py::text_or_empty(&v["id"])).collect();
        let secs = self.h.minutes * 60.0 * self.between(0.7, 1.3);
        self.say(&format!("Scrolling {name} for about {} minutes.", self.h.minutes));
        self.h.scrolls = Some(Scrolls { until: Instant::now() + Duration::from_secs_f64(secs * self.b.pace), pool, known, seen: 0, liked: 0, told: 0 });
    }
    pub(super) async fn scrolls_on(&mut self) { if let Err(why) = self.scrolls().await { self.h.scrolls = None; self.b.warn(&format!("{}: {why}", P::Site::FEED.1)) } }
    /// Each for a few seconds, some liked, and the best of them kept to talk about.
    async fn scrolls(&mut self) -> Result<(), String> {
        let Some(mut s) = self.h.scrolls.take() else { return Ok(()) };
        while Instant::now() < s.until {
            let Some(v) = self.r.in_view().await? else { break };
            let (url, by, words) = (py::text_or_empty(&v["url"]), py::text_or_empty(&v["handle"]), py::text_or_empty(&v["caption"]));
            // One without an address is known by whose it is and its words.
            let id = Some(py::text_or_empty(&v["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| format!("{by}|{words}"));
            if id != "|" && !s.known.contains(&id) {
                let secs = if self.b.roll() < 0.25 { self.between(15.0, 35.0) } else { self.between(4.0, 13.0) };
                if !self.is_undisturbed(secs).await { self.h.scrolls = Some(s); return Ok(()) }
                s.known.insert(id.clone());
                s.seen += 1;
                let likes = v["liked"] != true && !self.w.dry && self.b.roll() < self.h.likes_feed && self.budget.allows("likes");
                let liked = likes && self.r.likes_it(&v).await.is_ok();
                if liked { self.budget.spends("likes"); s.liked += 1 }
                s.pool.push(json!({ "id": id, "url": url, "handle": by, "caption": words, "liked": liked, "at": clock::now() }));
                // Two of them are looked at properly, to have something to talk about.
                if s.told < 2 && !url.is_empty() && (liked || self.b.roll() < 0.15) { s.told += 1; self.b.came_across(url, None) }
            } else if !self.is_undisturbed(0.5).await { self.h.scrolls = Some(s); return Ok(()) }
            self.r.goes_on().await?;
        }
        s.pool.drain(..s.pool.len().saturating_sub(50));
        let _ = write_whole(&self.b.known_in("seen"), Value::from(s.pool).to_string());
        self.say(&format!("{}: {} watched, {} liked.", P::Site::FEED.1, s.seen, s.liked));
        Ok(())
    }
}

/// Whether one of these is said in it, as a word of its own.
fn names(text: &str, all: &[String]) -> bool {
    let text = text.to_lowercase();
    let is_end = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
    all.iter().any(|n| text.match_indices(&**n).any(|(i, _)| is_end(text[..i].chars().next_back()) && is_end(text[i + n.len()..].chars().next())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_meant() {
        let all = ["alicia".to_string(), "ali".to_string()];
        for (text, is) in [("hey Alicia!", true), ("ali", true), ("alicias cat", false), ("malicia", false), ("", false), ("@ali_b hi", false)] { assert_eq!(names(text, &all), is, "{text}") }
        assert!(Habits::default().is_named("anything"));
    }
}
