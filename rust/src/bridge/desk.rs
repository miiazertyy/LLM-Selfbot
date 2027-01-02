//! What every account that is a website does alike (app/platforms/snapchat/runner_core.js and the loop of each runner): it looks at
//! its chats over and over, has what is new answered, sends what is to go when it may, and does what the page asks. What only
//! one of them has is in that one's `Place` (bridge/reddit.rs, bridge/x.rs, bridge/instagram.rs).
use super::{Bridge, STOPPED, habits::Habits, web::{Ask, Set, Then, Turns, Web, no, then}};
use crate::{clock, gallery::lock, pace::Pace, paths::write_whole, py, sites::{Budget, Known, Site, Watch, seat::{Login, Seat, Social}, when::keyed}};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, future::Future, path::Path, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::{Instant, sleep_until}};

/// Who an account is, for its card, and what it looks like.
pub(super) struct Who { pub card: Value, pub picture: String }

/// What is one site's own.
pub(super) trait Place: Sized + Send + Sync + 'static {
    type Site: Social;
    /// The answers that don't go in a chat. `OWN`: what is a post of its own.
    const PUBLIC: &'static [&'static str];
    const OWN: &'static [&'static str];
    /// Those that others of its parts say, and not in a chat.
    const ELSEWHERE: &'static [&'static str] = &[];
    /// What it fetches is in a post, which has to be opened for that.
    const OPENS: bool = false;

    /// What is wrong with the account, when something is that isn't on the screen.
    fn trouble(&self) -> Option<String> { None }
    /// Once it is signed in, before it goes to its chats; and what it says when it is ready.
    fn begins(_: &mut Desk<Self>) -> impl Future<Output = ()> + Send { async {} }
    fn ready(d: &mut Desk<Self>) -> String;
    fn who(d: &mut Desk<Self>) -> impl Future<Output = Result<Who, String>> + Send;
    /// Besides its chats. Each of these has its own time: nobody looks at their inbox every 25 seconds.
    fn goes_out(d: &mut Desk<Self>) -> impl Future<Output = ()> + Send;
    /// Links that somebody it talks to sent it.
    fn was_sent(_: &mut Desk<Self>, _chat: &str, _: Vec<String>) -> impl Future<Output = ()> + Send { async {} }
    /// The list of its chats, each time it is looked at.
    fn sees(_: &mut Desk<Self>, _: &[Value]) -> impl Future<Output = ()> + Send { async {} }
    /// What they said just now, before anything is done with it: which ones of all there is. Something can only be found out by opening it.
    fn looks_into(_: &mut Desk<Self>, _: &mut [Value], _new: &[usize]) -> impl Future<Output = ()> + Send { async {} }
    /// Somebody wrote, before that is answered.
    fn meets(_: &mut Desk<Self>, _chat: &str) -> impl Future<Output = ()> + Send { async {} }
    /// What may go in the chat that is open besides words.
    fn offers(_: &Desk<Self>) -> Value { json!({ "photo": true }) }
    /// Whether it is meant by what was said in a group.
    fn is_for_it(_: &Desk<Self>, _said: &str) -> bool { true }
    /// A message in words. "" for one that says nothing.
    fn in_words(m: &Value) -> String { described(m) }
    /// Whether one of those may go now.
    fn may(d: &mut Desk<Self>, kind: &str) -> bool;
    fn answers(d: &mut Desk<Self>, kind: &str, url: &str, text: &str, one: &Value) -> impl Future<Output = Result<(), String>> + Send;
    /// How that went: `why` it didn't, when it won't be tried again.
    fn answered(d: &mut Desk<Self>, kind: &str, url: &str, why: Option<&str>) -> impl Future<Output = ()> + Send;
    fn posts(d: &mut Desk<Self>, one: &Value) -> impl Future<Output = ()> + Send;
    /// What the page asks for that isn't every site's.
    fn does(d: &mut Desk<Self>, op: &str, with: &Value) -> impl Future<Output = Result<Value, String>> + Send;
}

/// What each of them is told in config.yaml, and by .env over it.
pub(super) struct Want { pub dry: bool, pub hidden: bool, most: usize, poll: f64, reload: f64, about: String, month_first: bool }

impl Want {
    /// `poll`: how often it looks, in seconds. `most`: how many chats each time. `pace`: how long it waits between two messages, from
    /// and to, and how many in an hour. All of it as long as nothing else is set.
    pub(super) fn of(s: &Set, poll: f64, most: f64, pace: (f64, f64, f64)) -> (Self, Pace) {
        let (pace, about) = s.pace(pace.0, pace.1, pace.2);
        let locale = s.said("LOCALE").unwrap_or_default().to_lowercase();
        (Want {
            dry: s.on("DRY_RUN", false), hidden: s.on("HEADLESS", false), most: s.count("MAX_RECIPIENTS", most).max(1), poll: s.n("POLL_INTERVAL_MS", poll * 1000.0).max(3000.0) / 1000.0, reload: s.n("RELOAD_INTERVAL_MS", 2_700_000.0).max(0.0) / 1000.0, about,
            month_first: !["en-gb", "fr", "de", "es", "it", "pt", "nl", "pl", "ru"].iter().any(|l| locale.starts_with(l)),
        }, pace)
    }
}

/// Why it can't go on: only a person can put it right, or it is worth another try.
pub(super) enum Stop { Person(String), Later(String) }
impl From<String> for Stop { fn from(why: String) -> Self { Stop::Later(why) } }

/// The account, its browser, and what it has in mind.
pub(super) struct Desk<P: Place> {
    pub b: Arc<Bridge>, pub r: P::Site, pub p: P, pub w: Want,
    web: Arc<Web>, asks: mpsc::UnboundedReceiver<Ask>, login: Login,
    pub pace: Pace, pub budget: Budget, known: Known, watch: Watch, pub turns: Turns,
    /// What was handed over and waits for its answer, and in which chat that was.
    waiting: HashMap<String, (Instant, String)>,
    /// What was said before it started is only answered when the site says it is new.
    since: f64,
    /// A check is on the screen that only a person can pass.
    asked: bool,
    /// Something came up while it was busy with itself: it looks again at once.
    hurries: bool,
    /// What it does by itself, where there are posts to scroll.
    pub h: Habits,
    /// When it last posted, and when it answered in public in the last hour.
    pub posted: f64, pub answered: Vec<f64>,
    failed: u32,
}

/// What an account is begun with.
pub(super) struct Start { pub set: Set, pub want: Want, pub pace: Pace, pub me: String, pub limits: Vec<(&'static str, i64)>, pub habits: Habits }

impl Bridge {
    /// For as long as the account runs: in the profile that is its login, as somebody made it by signing in, in a window.
    pub(super) async fn sits_at<P: Place>(self: Arc<Self>, s: Start, table: &'static Value, p: P) {
        let (name, n, me) = (self.on.name, self.n, format!("{}{}", P::Site::AT, s.me));
        if s.me.is_empty() { return self.needs_you("No username is saved for it. Sign it in on the Accounts page.", &format!("No {name} account {n}: add one on the Accounts page.")).await }
        let profile = self.paths.config(&format!("{}-{}-profile", self.on.id, s.me));
        if !profile.is_dir() { return self.needs_you("It has not been signed in yet. Sign it in on the Accounts page.", &format!("{name} account {n} ({me}) has not been signed in. Sign it in on the Accounts page.")).await }
        self.at("starting", "launching the browser").await;
        self.say(&format!("[{name}] Starting {me} (account #{n}){}{}.", if s.want.hidden { ", window hidden" } else { "" }, if s.want.dry { ", DRY RUN: nothing is sent" } else { "" }));
        let (web, chrome, asks) = match self.opens_chrome(&s.set, profile).await {
            Ok(got) => got,
            Err((true, why)) => return self.needs_you(&why, &why).await,
            Err((false, why)) => { self.wrong(name, &why); let _ = self.leave.send(STOPPED); return }
        };
        let site = Site::of(self.on.id, table, &self.paths, |l| self.say(&format!("[{name}] {l}")));
        let r = match Seat::at(chrome, site, &s.me, &s.set.said("LOCALE").unwrap_or_default(), s.want.month_first).await { Ok(at) => P::Site::sits(at), Err(why) => { self.wrong(name, &why); let _ = self.leave.send(STOPPED); return } };
        self.at("starting", "opening its chats").await;
        let own = |k: &str| s.set.own(k).unwrap_or_default();
        let mut d = Desk {
            web, r, p, asks, w: s.want, login: Login { password: own("PASSWORD"), key: own("TOTP"), email: own("EMAIL") }, pace: s.pace, budget: Budget::new(self.known_in("budget"), s.limits), known: Known::default(), watch: Watch::default(), turns: Turns::new(self.pace),
            waiting: HashMap::new(), since: clock::now(), asked: false, hurries: false, h: s.habits, posted: 0.0, answered: vec![], failed: 0, b: self,
        };
        let why = d.lives().await;
        d.web.is_ready(false);
        match why {
            Stop::Person(why) => d.b.needs_you(&why, &why).await,
            Stop::Later(why) => { d.b.at("logged-out", &why).await; d.b.wrong(name, &why); let _ = d.b.leave.send(STOPPED); }
        }
    }
}

impl<P: Place> Desk<P> {
    pub(super) fn say(&self, what: &str) { self.b.say(&format!("[{}] {what}", self.b.on.name)) }
    pub(super) fn between(&self, low: f64, high: f64) -> f64 { self.b.between(low, high) }
    pub(super) fn at(chat: &str) -> String { format!("{}{}", P::Site::AT, P::Site::user_of(chat)) }

    /// For as long as it can. Why it couldn't any more.
    async fn lives(&mut self) -> Stop {
        let mut tries = 0.0;
        while let Err(why) = self.begins().await {
            let Stop::Later(why) = why else { return why };
            tries += 1.0;
            if self.r.gone() || tries == 4.0 { return Stop::Later(why) }
            self.b.warn(&format!("Opening {} went wrong ({why}); trying again.", self.b.on.name));
            self.b.rest(2.5 * tries).await;
        }
        self.web.is_ready(true);
        self.is_well().await;
        let ready = P::ready(self);
        self.say(&format!("Ready. {ready}{}{}.", if ready.is_empty() { "" } else { " " }, self.w.about));
        self.turns.later("reload", self.w.reload * self.between(0.75, 1.25));
        loop {
            match self.looks_round().await { Ok(()) => {} Err(Stop::Later(why)) if !self.r.gone() => self.b.warn(&why), Err(why) => return if self.r.gone() { Stop::Later("Its browser was closed.".into()) } else { why } }
            self.r.rests().await;
            self.waits().await;
            if self.r.gone() { return Stop::Later("Its browser was closed.".into()) }
        }
    }

    async fn begins(&mut self) -> Result<(), Stop> {
        if !self.r.comes_home().await? { self.signs_in().await? }
        self.is_checked().await;
        self.turns.later("who", 4.0 * 3600.0);
        if let Err(why) = self.is_who().await { self.b.warn(&format!("Its own page can't be read: {why}")) }
        P::begins(self).await;
        if !self.r.to_chats(false).await? { self.b.warn("Its list of chats is not on the page.") }
        if self.w.hidden { self.r.hides().await }
        Ok(())
    }

    async fn signs_in(&mut self) -> Result<(), Stop> {
        let (b, web) = (self.b.clone(), self.web.clone());
        let (told, asked) = (b.clone(), b);
        let says = move |state: &'static str| -> BoxFuture<'static, ()> {
            let b = told.clone();
            Box::pin(async move { if state == "captcha" { b.attention(state).await; b.at("needs-you", &check(&b)).await } else { b.at(state, "").await } })
        };
        let code = move || -> BoxFuture<'static, String> { let (b, web) = (asked.clone(), web.clone()); Box::pin(async move { b.code_sent(&web).await }) };
        self.r.signs_in(&self.login, &says, &code).await.map_err(|o| if o.person { Stop::Person(o.why) } else { Stop::Later(o.why) })?;
        self.say("Signed itself back in.");
        self.is_well().await;
        Ok(())
    }

    /// How it is, on its card.
    pub(super) async fn is_well(&self) {
        if self.asked { return self.b.at("needs-you", &check(&self.b)).await }
        match self.p.trouble() { Some(why) => self.b.at("needs-you", &why).await, None => self.b.at("ready", "").await }
    }

    /// Whether a check is on the screen. Said once, and the window is brought out for it.
    async fn is_checked(&mut self) {
        let now = self.r.is_asked().await;
        if now == self.asked { return }
        self.asked = now;
        if now { self.b.attention("captcha").await; self.r.shows().await } else if self.w.hidden { self.r.hides().await }
        self.is_well().await;
    }

    // ── One look at everything ─────────────────────────────────────────────────────────────────────────────────────────

    async fn looks_round(&mut self) -> Result<(), Stop> {
        if self.watch.due() {
            for (what, there) in self.r.is_as_ever().await { self.watch.looked(what, there) }
            if let Some(gone) = self.watch.news() { self.b.says_more("site", (!gone.is_empty()).then(|| json!({ "missing": gone }))); self.is_well().await }
        }
        if self.turns.due("who", 4.0 * 3600.0) { let _ = self.is_who().await; }
        self.is_checked().await;
        if self.w.reload > 0.0 && self.waiting.is_empty() && self.turns.due("reload", self.w.reload * self.between(0.75, 1.25)) { self.r.to_chats(true).await?; }
        self.sends_all().await;
        let rows = match self.r.lists().await {
            Ok(rows) => { self.failed = 0; rows }
            Err(why) => {
                self.failed += 1;
                // Signed out meanwhile, or the page has gone wrong.
                if self.failed % 3 == 0 { self.b.warn(&format!("Its chats would not read three times over ({why}); reloading.")); if !self.r.comes_home().await? { self.signs_in().await? } self.r.to_chats(false).await?; }
                vec![]
            }
        };
        self.remembers(&rows).await;
        P::sees(self, &rows).await;
        for r in rows.iter().filter(|r| r["typing"] == true) { self.b.tell(json!({ "t": "typing", "uid": r["chat"] })) }
        let new: Vec<&Value> = rows.iter().filter(|r| py::truthy(&r["unread"]) && !self.b.kind.system.contains(&&*py::text_or_empty(&r["name"]).trim().to_lowercase())).take(self.w.most).collect();
        if !new.is_empty() { self.r.hand.rest(500.0, 3000.0).await }
        // One that is open on the page isn't marked as unread.
        if let Some(chat) = self.r.in_front().map(String::from) && !new.iter().any(|r| r["chat"] == *chat) { let _ = self.reads(&chat, rows.iter().find(|r| r["chat"] == *chat), false, 0).await; }
        for row in new {
            if let Err(why) = self.reads_new(row).await { self.b.warn(&format!("{} can't be read: {why}", py::text_or_empty(&row["name"]))) }
            self.answers_the_page().await;
            self.r.hand.rest(700.0, 1900.0).await;
        }
        P::goes_out(self).await;
        Ok(())
    }

    async fn reads_new(&mut self, row: &Value) -> Result<(), String> {
        let mut row = row.clone();
        if row["chat"] == "" { row = self.r.whose(&row).await?; self.remembers(std::slice::from_ref(&row)).await }
        self.reads(&py::text_or_empty(&row["chat"]), Some(&row), true, 2).await.map(drop)
    }

    /// Busy with itself for so many seconds. Whether nothing came up that goes first: somebody who wrote, or the page that asks.
    pub(super) async fn is_undisturbed(&mut self, secs: f64) -> bool {
        let end = Instant::now() + Duration::from_secs_f64((secs * self.b.pace).max(0.0));
        let (b, gone, changes) = (self.b.clone(), self.r.ended(), self.r.changes());
        let asked = async { while self.asks.is_empty() { tokio::time::sleep(Duration::from_millis(400)).await } };
        self.hurries = tokio::select! { _ = b.go.notified() => true, _ = changes => true, _ = gone => true, _ = asked => true, _ = sleep_until(end) => false };
        !self.hurries
    }

    /// Until the next look, or until something happens before that.
    async fn waits(&mut self) {
        if std::mem::take(&mut self.hurries) { return self.answers_the_page().await }
        let (begun, pace) = (Instant::now(), self.b.pace);
        let after = |secs: f64| begun + Duration::from_secs_f64((secs * pace).max(0.0));
        let mut end = after(self.w.poll * self.between(0.7, 1.3));
        let changes = self.r.changes();
        tokio::pin!(changes);
        loop {
            // What waits for its turn goes when that comes.
            let next = match self.sends_all().await { Some(secs) => end.min(Instant::now() + Duration::from_secs_f64((secs * pace).max(0.05))), None => end };
            if Instant::now() >= end || self.r.gone() { return }
            let (b, gone) = (self.b.clone(), self.r.ended());
            tokio::select! {
                _ = b.go.notified() => {}
                // Somebody wrote: they are given a moment for the rest of it.
                _ = &mut changes => { changes.set(self.r.changes()); end = end.min(after(4.0).max(Instant::now() + Duration::from_secs_f64(1.5 * pace))) }
                ask = self.asks.recv() => if let Some(ask) = ask { self.answers(ask).await; self.r.rests().await; changes.set(self.r.changes()) },
                _ = gone => return,
                _ = sleep_until(next) => {}
            }
        }
    }

    // ── Who it knows ───────────────────────────────────────────────────────────────────────────────────────────────────

    /// A person: no group, and nothing of the site's own.
    pub(super) fn is_somebody(&self, chat: &str) -> bool { let who = P::Site::user_of(chat); !who.is_empty() && !self.b.kind.system.contains(&&*who) }
    pub(super) fn contacts(&self) -> Map<String, Value> { crate::people::written(&self.b.known_in("contacts")).as_object().cloned().unwrap_or_default() }

    /// Everybody on the list, written down when something about them is new.
    async fn remembers(&self, rows: &[Value]) {
        let rows: Vec<Value> = rows.to_vec();
        self.b.aside(move |b| b.contacts(|all| {
            let mut new = false;
            for r in rows.iter().filter(|r| r["chat"] != "") {
                let (chat, text) = (py::text_or_empty(&r["chat"]), |k: &str, most: usize| py::cut(&py::text_or_empty(&r[k]), most).to_string());
                let (name, face, room) = (text("name", 80), text("avatar", 500), text("room", 200));
                let is = |k: &str, v: &str| v.is_empty() || all.get(&chat).is_some_and(|c| c[k] == v);
                if !py::truthy(&r["unread"]) && is("name", &name) && is("avatar", &face) && is("room", &room) { continue }
                Bridge::knows(all, &chat, &name, json!({ "avatar": face, "room": room }));
                new = true;
            }
            new.then_some(())
        })).await;
    }
    /// What somebody looks like, for the page. Looked at again after a week.
    async fn face(&self, chat: &str, url: &str) {
        if !P::Site::is_its(url) { return }
        let (file, of) = (format!("{}_{chat}.", self.b.n), chat.to_string());
        let old = self.b.aside(move |b| crate::people::picture_file(&b.paths, b.on, b.n, &of).and_then(|f| fs::metadata(f).ok()?.modified().ok()?.elapsed().ok()).is_none_or(|t| t.as_secs() > 7 * 86400)).await;
        if !old { return }
        let Ok((data, _)) = self.r.fetches(url).await else { return };
        let Some(end) = ending(&data) else { return };
        let of = chat.to_string();
        self.b.aside(move |b| {
            let name = format!("{file}{end}");
            if write_whole(&b.paths.data.join("cache").join(b.on.people).join(&name), data).is_ok() { b.contacts(|all| { all.get_mut(&of)?["file"] = name.into(); Some(()) }); }
        }).await;
    }

    /// Who the account is, for its card.
    async fn is_who(&mut self) -> Result<(), String> {
        let Who { card: mut now, picture: url } = P::who(self).await?;
        let (b, called) = (self.b.clone(), format!("identity_{}", self.b.id));
        let was: Value = fs::read(b.paths.config(&format!("{called}.json"))).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        for k in ["picture", "picture_url"] { now[k] = py::text_or_empty(&was[k]).into() }
        now["at"] = clock::secs().into();
        let new = if P::Site::is_its(&url) && now["picture_url"] != url { self.r.fetches(&url).await.ok() } else { None };
        b.aside(move |b| {
            let file = |end: &str| b.paths.config(&format!("{called}.{end}"));
            if let Some((data, _)) = new && let Some(end) = ending(&data) && write_whole(&file(end), data).is_ok() {
                for other in ["png", "jpg", "webp"].iter().filter(|e| **e != end) { let _ = fs::remove_file(file(other)); }
                (now["picture"], now["picture_url"]) = (format!("{called}.{end}").into(), url.into());
            }
            let _ = write_whole(&file("json"), now.to_string());
        }).await;
        Ok(())
    }

    /// What somebody it talks to has posted, so that it knows what they are up to: one of them now, who hasn't been looked at for
    /// six hours. The address of the newest, when that wasn't there the last time.
    pub(super) async fn looks_at_one(&mut self) -> Result<Option<String>, String> {
        let all = self.contacts();
        let some: Vec<&String> = all.iter().filter(|(id, c)| self.is_somebody(id) && clock::now() - py::float(&c["posts_at"]).unwrap_or(0.0) > 6.0 * 3600.0).map(|c| c.0).take(20).collect();
        let Some(who) = lock(&self.b.dice).one(&some).map(|w| w.to_string()) else { return Ok(None) };
        let url = self.r.newest_of(&P::Site::user_of(&who)).await?;
        let (chat, new) = (who.clone(), url.clone());
        self.b.aside(move |b| b.contacts(|all| { let c = all.get_mut(&chat)?; c["posts_at"] = clock::secs().into(); if !new.is_empty() { c["newest"] = new.into() } Some(()) })).await;
        if url.is_empty() || all[&who]["newest"] == url { return Ok(None) }
        self.b.has_posted(&json!({ "chat": who, "newest": url, "fresh": true })).await;
        Ok(Some(url))
    }

    // ── A chat ─────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Reads it, keeps it, and has what is new answered. `unread`: the site says that something is. All there is, with their keys.
    async fn reads(&mut self, chat: &str, row: Option<&Value>, unread: bool, up: usize) -> Result<Vec<Value>, String> {
        let mut all = keyed(chat, &self.r.reads(chat, up).await?, P::Site::BEGIN, self.w.month_first);
        let name = match row { Some(r) => py::text_or_empty(&r["name"]), None => String::new() };
        let of = chat.to_string();
        let name = if name.is_empty() { self.b.aside(move |b| b.name(&of)).await } else { name };
        // What they said after it last said something itself, and it hasn't dealt with.
        let from = all.iter().rposition(|m| m["mine"] == true).map_or(0, |i| i + 1);
        let at = |m: &Value| py::float(&m["at"]).unwrap_or(0.0) / 1000.0;
        let mark = |m: &Value| format!("{}|{}", py::text_or_empty(&m["key"]), m["at"]);
        // Where the page doesn't say when: what is further down than anything that was there before.
        let old = all.iter().rposition(|m| self.known.has(chat, &mark(m)));
        let mut new: Vec<usize> = Vec::new();
        for (i, m) in all.iter().enumerate().skip(from) { if self.known.is_new(chat, &mark(m)) && (unread || P::Site::TIMED && at(m) > self.since - 60.0 || (!P::Site::TIMED || at(m) == 0.0) && old.is_some_and(|o| i > o)) { new.push(i) } }
        if let Some(m) = all.last() { self.known.is_new(chat, &mark(m)); }
        if !new.is_empty() { P::looks_into(self, &mut all, &new).await }
        // A picture that only this page has is no use to another.
        let kept = all.iter().enumerate().skip(all.len().saturating_sub(120)).map(|(i, m)| {
            let mut m = m.clone();
            if new.contains(&i) { m["new"] = true.into() }
            let only_here = m["media"].as_array().is_some_and(|a| a.iter().any(|x| x["url"].as_str().is_some_and(|u| u.starts_with("blob:"))));
            if only_here { m["media"] = json!([]) }
            m
        }).collect();
        self.b.transcript(chat, &name, kept).await;
        // One that was taken back says nothing any more.
        let new: Vec<&Value> = new.iter().map(|i| &all[*i]).filter(|m| !P::in_words(m).is_empty()).collect();
        let new = &new[new.len().saturating_sub(6)..];
        let said = new.iter().map(|m| P::in_words(m)).collect::<Vec<_>>().join("\n");
        let group = P::Site::user_of(chat).is_empty();
        if let Some(last) = new.last() && (!group || P::is_for_it(self, &said)) {
            if !group { P::meets(self, chat).await }
            let name = if !name.is_empty() { name } else if group { chat.to_string() } else { Self::at(chat) };
            let id = format!("{chat}:{}", (clock::now() * 1000.0) as i64);
            let mut one = json!({ "id": id, "user_id": chat, "user_name": name, "channel_id": chat, "content": said, "ts": Some(at(last)).filter(|t| *t > 0.0 && P::Site::TIMED).unwrap_or_else(clock::now) });
            if let (Some(one), Value::Object(may)) = (one.as_object_mut(), P::offers(self)) { one.extend(may) }
            if group || row.is_some_and(|r| py::truthy(&r["group"])) { one["group"] = true.into() }
            // The last picture of them to look at, and the last they said or filmed. What a link looks like only where there is no picture.
            let mut got: Vec<&str> = Vec::new();
            for (kind, to) in [("photo", "image_url"), ("voice", "audio_url"), ("clip", "video_url"), ("cover", "image_url")] {
                let url = new.iter().rev().find_map(|m| m["media"].as_array()?.iter().find(|x| x["kind"] == kind)?["url"].as_str());
                if let Some(url) = url && one.get(to).is_none() && let Ok((data, of)) = self.r.fetches(url).await && let Ok(file) = self.b.keeps_file(data, &of).await {
                    one[to] = format!("file://{}", file.display()).into();
                    if kind == "cover" { one["cover"] = true.into() } else { got.push(kind) }
                }
            }
            // It sees it or hears it: nobody has to say that there is one.
            if !got.is_empty() { one["content"] = new.iter().filter(|m| !got.iter().any(|k| m["kind"] == *k) || py::truthy(&m["text"]) && m["text"] != "[photo]").map(|m| P::in_words(m)).collect::<Vec<_>>().join("\n").into() }
            self.waiting.insert(id, (Instant::now(), chat.into()));
            self.b.takes(one).await;
            if let Some(r) = row { self.face(chat, &py::text_or_empty(&r["avatar"])).await }
            let sent: Vec<String> = new.iter().flat_map(|m| m["links"].as_array().into_iter().flatten()).filter_map(|l| l.as_str().or(l["url"].as_str())).map(String::from).collect();
            if !sent.is_empty() && !self.w.dry { P::was_sent(self, chat, sent).await }
        }
        Ok(all)
    }

    // ── What goes out ──────────────────────────────────────────────────────────────────────────────────────────────────

    /// Whether it has said something in public less often than it may in an hour, and isn't to leave the site alone for a while.
    pub(super) fn is_calm(&mut self, hourly: usize) -> bool {
        let now = clock::now();
        self.answered.retain(|t| now - t < 3600.0);
        self.answered.len() < hourly && !self.turns.waits("public")
    }

    /// All that is to go and may. In how many seconds the next one may, when one waits for that.
    async fn sends_all(&mut self) -> Option<f64> {
        // One that nobody answered any more.
        self.waiting.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(270));
        loop {
            if self.r.gone() { return None }
            let wait = self.pace.wait(clock::now());
            let all = || P::PUBLIC.iter().chain(P::OWN).copied();
            let may: Vec<&str> = all().filter(|k| P::may(self, k)).collect();
            let next = self.b.aside(move |b| b.next_answer(|kind| if all().any(|k| k == kind) { may.contains(&kind) } else { wait <= 0.0 && !P::ELSEWHERE.contains(&kind) }).or_else(|| (wait <= 0.0).then(|| b.next_message().map(|one| (String::new(), one)))?)).await;
            match next {
                Some((id, one)) if id.is_empty() => self.writes_first(&one).await,
                Some((id, one)) => self.sends(id, one).await,
                None => return if wait > 0.0 && self.b.aside(|b| ["responses", "outgoing"].iter().any(|f| py::truthy(&b.read(f)))).await { Some(wait) } else { None },
            }
        }
    }
    fn went(&mut self) { self.pace.sent(clock::now(), &mut lock(&self.b.dice)) }

    /// An answer: in a chat or in public, or a post.
    async fn sends(&mut self, id: String, mut one: Value) {
        let text = |k: &str| py::text_or_empty(if one.is_object() { &one[k] } else if k == "text" { &one } else { &Value::Null });
        let (kind, words, url) = (text("kind"), text("text"), ["video", "url", "story"].map(text).into_iter().find(|u| !u.is_empty()).unwrap_or_default());
        let of = self.waiting.remove(&id).map(|w| w.1).unwrap_or_default();
        let chat = Some(text("chat")).filter(|c| !c.is_empty()).unwrap_or(of);
        if P::OWN.contains(&&*kind) { return P::posts(self, &one).await }
        let public = P::PUBLIC.contains(&&*kind);
        if words.trim().is_empty() || !public && !P::Site::is_chat(&chat) { return }
        let name = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or(chat.clone());
        if self.w.dry { self.b.no_state(&chat); return self.say(&format!("DRY RUN, not sent to {name}: {}", py::cut(&words, 80))) }
        let got = if public { P::answers(self, &kind, &url, &words, &one).await } else {
            // It reads it again before it answers.
            self.r.hand.rest(800.0, 3000.0).await;
            self.r.sends(&chat, &words).await
        };
        let Err(why) = got else {
            if public { return P::answered(self, &kind, &url, None).await }
            self.went();
            self.b.say(&format!("sent to {name}"));
            return self.shows(&chat, &words).await
        };
        let (tries, what) = (py::int(&one["_attempts"]).unwrap_or(0) + 1, then(&why));
        if what == Then::Never || tries >= 5 {
            self.b.warn(&format!("Not sent to {name}: {why}"));
            if public { P::answered(self, &kind, &url, Some(&why)).await } else { self.b.state(&chat, "failed", None, &why) }
            return
        }
        if !one.is_object() { one = json!({ "text": words }) }
        one["chat"] = chat.into();
        // One that only had no browser to go with wasn't tried.
        if !self.r.gone() { one["_attempts"] = tries.into() }
        self.b.aside(move |b| b.puts_back(id, one)).await;
        if what == Then::Waits { self.holds(public, &why).await } else { self.b.rest(5.0).await }
    }
    /// The site wants to be left alone for a while.
    async fn holds(&mut self, public: bool, why: &str) {
        // What was too much for today, or looked like a machine, isn't tried again in a few minutes.
        let secs = if ["may today", "as automated"].iter().any(|w| why.contains(w)) { self.between(3600.0, 7200.0) } else { self.between(300.0, 900.0) };
        if public { self.turns.later("public", secs) } else { self.pace.hold(clock::now() + secs * self.b.pace) }
        self.b.warn(&format!("{why} Nothing {}goes out for {} minutes.", if public { "public " } else { "" }, (secs / 60.0).round()));
    }

    /// The chat as it is after something was sent, which is how the page hears that it went.
    async fn shows(&mut self, chat: &str, words: &str) {
        let said = |all: &[Value]| all.iter().rev().take(6).any(|m| m["mine"] == true && py::one_spaced(&py::text_or_empty(&m["text"])) == py::one_spaced(words));
        for n in 0..3 {
            // It can take a moment to be on the page.
            if n > 0 { self.r.hand.rest(700.0, 1000.0).await }
            if self.reads(chat, None, false, 0).await.is_ok_and(|all| said(&all)) { return }
        }
        // Said all the same, for it was sent: in the words that were.
        self.b.no_state(chat);
    }

    /// Something it sends by itself: what a person wrote on the page, a nudge, a picture, a voice message.
    async fn writes_first(&mut self, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (chat, words, image, voice) = (text("chat"), text("message"), text("image"), text("voice"));
        if !P::Site::is_chat(&chat) || [&words, &image, &voice].iter().all(|s| s.is_empty()) { return }
        if self.w.dry { return self.say(&format!("DRY RUN, not sent to {chat}: {}", if !words.is_empty() { py::cut(&words, 80) } else if image.is_empty() { "a voice message" } else { "a picture" })) }
        let got = async {
            if !image.is_empty() { self.r.sends_picture(&chat, Path::new(&image)).await? }
            if !voice.is_empty() { self.r.sends_voice(&chat, Path::new(&voice)).await? }
            if words.is_empty() { return Ok(()) }
            self.b.rest((words.chars().count() as f64 / self.b.between(3.5, 7.0)).max(1.2) * 0.25).await;
            self.r.sends(&chat, &words).await
        }.await;
        // It was only made for this.
        if !voice.is_empty() { let _ = tokio::fs::remove_file(&voice).await; }
        match got {
            Ok(()) => { self.went(); self.shows(&chat, &words).await }
            Err(why) => { self.b.warn(&format!("Not sent to {chat}: {why}")); self.b.state(&chat, "failed", None, &why); if then(&why) == Then::Waits { self.holds(false, &why).await } }
        }
    }

    // ── What the page asks for ─────────────────────────────────────────────────────────────────────────────────────────

    async fn answers_the_page(&mut self) { while let Ok(ask) = self.asks.try_recv() { self.answers(ask).await } }
    async fn answers(&mut self, ask: Ask) {
        // Whoever asked has given up on it.
        if ask.to.is_closed() { return }
        let got = self.does(&ask.op, &ask.with).await.unwrap_or_else(no);
        let _ = ask.to.send(got);
    }

    async fn does(&mut self, op: &str, with: &Value) -> Result<Value, String> {
        let text = |k: &str| py::text_or_empty(&with[k]);
        let chat = text("chat");
        if matches!(op, "history" | "send" | "react" | "unsend") && !P::Site::is_chat(&chat) { return Err("not a chat id".into()) }
        Ok(match op {
            "history" => {
                // Once it is open nothing says any more that something in it is new.
                let row = if P::OPENS { self.r.lists().await.ok().and_then(|all| all.into_iter().find(|r| r["chat"] == *chat)) } else { None };
                let unread = row.as_ref().is_some_and(|r| py::truthy(&r["unread"]));
                json!({ "ok": true, "messages": self.reads(&chat, row.as_ref(), unread, 3).await? })
            }
            "send" => {
                if self.w.dry { return Err("it is on a dry run, so nothing is sent".into()) }
                let to = text("reply_to");
                let (new, mut quoted) = (text("text"), false);
                let got = async {
                    for f in with["images"].as_array().into_iter().flatten().take(4) {
                        if new.is_empty() && !quoted { quoted = self.quotes(&chat, &to).await }
                        self.r.sends_picture(&chat, Path::new(&py::text(f))).await?;
                    }
                    if new.is_empty() { return Ok(()) }
                    // The words are the answer, and not a picture that comes with them.
                    quoted = self.quotes(&chat, &to).await;
                    self.r.sends(&chat, &new).await
                }.await;
                if let Err(why) = got { if quoted { self.r.unquotes().await } return Err(why) }
                self.went();
                self.r.hand.rest(300.0, 500.0).await;
                let all = self.reads(&chat, None, false, 0).await?;
                let mut out = json!({ "ok": true, "sent": all.iter().rfind(|m| m["mine"] == true).map(|m| m["key"].clone()).unwrap_or("".into()), "messages": all });
                if !to.is_empty() { out["replied"] = quoted.into() }
                out
            }
            "react" => {
                let (emoji, off) = (text("emoji"), py::truthy(&with["remove"]));
                if off && !P::Site::TAKES_BACK { return Err(format!("taking a reaction back has to be done on {}", self.b.on.name)) }
                let n = self.place_of(&chat, &text("key")).await?;
                self.r.reacts(&chat, n, &emoji).await?;
                // Until the page has it: one that only shows up later would be taken for somebody else's.
                let (mut now, mut there) = (vec![], false);
                for _ in 0..8 {
                    let all = keyed(&chat, &self.r.reads(&chat, 0).await?, P::Site::BEGIN, self.w.month_first);
                    now = all.iter().find(|m| m["key"] == with["key"]).and_then(|m| m["reactions"].as_array().cloned()).unwrap_or_default();
                    there = now.iter().any(|r| r["name"] == *emoji);
                    if there != off { break }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                if !there && !off { now.push(json!({ "name": emoji, "count": 1 })) }
                for r in now.iter_mut().filter(|r| r["name"] == *emoji) { r["mine"] = (!off).into() }
                json!({ "ok": true, "reactions": now })
            }
            "unsend" => { let n = self.place_of(&chat, &text("key")).await?; self.r.unsends(&chat, n).await?; json!({ "ok": true }) }
            "fetch" if !P::OPENS || P::Site::is_its(&text("url")) => { let (data, kind) = self.r.fetches(&text("url")).await?; let file = self.b.keeps_file(data, &kind).await?; json!({ "ok": true, "file": file.to_string_lossy() }) }
            _ => return P::does(self, op, with).await,
        })
    }
    /// What is sent next answers this message.
    async fn quotes(&mut self, chat: &str, to: &str) -> bool {
        if to.is_empty() { return false }
        match self.place_of(chat, to).await { Ok(n) => self.r.quotes(chat, n).await.is_ok(), Err(_) => false }
    }
    /// Which one of those on the page a message is.
    async fn place_of(&mut self, chat: &str, key: &str) -> Result<i64, String> { self.reads(chat, None, false, 0).await?.iter().find(|m| m["key"] == *key).and_then(|m| m["idx"].as_i64()).ok_or_else(|| "that message is not on the page".into()) }

    /// What is left of today, and what was done of it.
    pub(super) fn out(&self) -> Value { json!({ "ok": true, "left": self.budget.table(Budget::left), "used": self.budget.table(Budget::used) }) }
}

fn check(b: &Bridge) -> String { format!("{} put up a check only a person can pass.", b.on.name) }

/// What a message is where there is only room for words.
pub(super) fn described(m: &Value) -> String {
    let text = py::text_or_empty(&m["text"]);
    if !text.is_empty() { return text }
    match m["kind"].as_str().unwrap_or("") { "photo" => "[photo]".into(), "video" => "[video]".into(), "link" => format!("[link: {}]", py::text_or_empty(&m["links"][0])), _ => "[message]".into() }
}

fn ending(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG") { Some("png") } else if data.starts_with(b"\xff\xd8") { Some("jpg") } else if data.get(8..12) == Some(b"WEBP") { Some("webp") } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_it_says() {
        for (m, is) in [(json!({ "text": "hi", "kind": "photo" }), "hi"), (json!({ "kind": "photo" }), "[photo]"), (json!({ "kind": "link", "links": ["https://a.b/"] }), "[link: https://a.b/]"), (json!({}), "[message]")] { assert_eq!(described(&m), is) }
        assert_eq!((ending(b"\x89PNG\r\n"), ending(b"\xff\xd8\xff"), ending(b"RIFF0000WEBP"), ending(b"<svg")), (Some("png"), Some("jpg"), Some("webp"), None));
    }
}
