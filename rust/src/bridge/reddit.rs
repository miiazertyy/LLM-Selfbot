//! Reddit's side of the bridge (app/platforms/snapchat/reddit_runner.js): its chats, its inbox, the comments it writes, its own posts,
//! and the upvotes, joins and follows it does there.
//!
//! Reddit doesn't lock an account it minds, it hides it, and says nothing. So everything public is off until it is switched on and
//! counted for the day, it only takes part where it was told to, and after it says something in public it looks whether anybody
//! else can see it (`is_hidden`). When not, everything public stops, and its card says so.
use super::{Bridge, STOPPED, web::{Ask, Set, Then, Turns, Web, no, then}};
use crate::{clock, gallery::lock, pace::Pace, paths::write_whole, py, sites::{Budget, Known, Site, Watch, reddit::{self, Post, Reddit, TABLE, chat_with, is_chat, sub_in, user_of}, when::keyed}};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::{Instant, sleep_until}};

const DAY: f64 = 86400.0;

/// What it is to do: reddit:, and what .env says over it.
struct Want {
    dry: bool, hidden: bool, most: usize, poll: f64, reload: f64, about: String, month_first: bool, looks_hidden: bool,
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
    fn of(s: &Set) -> (Self, Pace) {
        let (pace, about) = s.pace(30.0, 90.0, 12.0);
        let count = |k: &str, or: f64| s.n(k, or).clamp(0.0, 1e6) as usize;
        let locale = s.said("LOCALE").unwrap_or_default().to_lowercase();
        let clean = |w: &str| Some(w.trim().trim_matches('/').to_lowercase()).map(|w| w.strip_prefix("r/").map(String::from).unwrap_or(w)).filter(|w| (1..=21).contains(&w.len()) && w.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'));
        let least = s.n("ACCEPT_DELAY_MIN", 120.0).max(0.0);
        (Want {
            dry: s.on("DRY_RUN", false), hidden: s.on("HEADLESS", false), most: count("MAX_RECIPIENTS", 8.0).max(1), poll: s.n("POLL_INTERVAL_MS", 25000.0).max(3000.0) / 1000.0, reload: s.n("RELOAD_INTERVAL_MS", 2_700_000.0).max(0.0) / 1000.0, about,
            month_first: !["en-gb", "fr", "de", "es", "it", "pt", "nl", "pl", "ru"].iter().any(|l| locale.starts_with(l)), looks_hidden: s.on("CHECK_SHADOWBAN", true),
            invites: s.on("ACCEPT_CHAT_INVITES", false), accept: (least, s.n("ACCEPT_DELAY_MAX", 600.0).max(least)),
            inbox: s.on("INBOX", true), replies: s.on("INBOX_REPLIES", true), mentions: s.on("INBOX_MENTIONS", true), hourly: count("INBOX_PER_HOUR", 3.0), per_pass: count("INBOX_PER_PASS", 3.0), steps: count("INBOX_SCROLLS", 3.0).min(20), no_strangers: s.on("SKIP_STRANGERS", true),
            comments: s.on("COMMENTS", false), comment_chars: count("COMMENT_MAX_CHARS", 1200.0), fresh: s.on("COMMENT_FRESH_ONLY", true), score: s.n("COMMENT_MIN_SCORE", 5.0) as i64, no_locked: s.on("SKIP_LOCKED", true),
            posts: s.on("POSTING", false), to_subs: s.said("POST_WHERE").is_some_and(|w| w == "subreddits"), gap: s.n("POST_MIN_GAP_MIN", 240.0) * 60.0, post_chars: count("POST_MAX_CHARS", 1500.0), flair: s.on("POST_FLAIR", true),
            upvotes_sent: s.on("UPVOTE_SENT", false), saves: s.on("SAVE", false), upvotes_theirs: s.on("UPVOTE_THEIRS", false), reads_theirs: s.on("WATCH", true) && s.on("THEIR_POSTS", true), joins: s.on("JOIN_SUBS", false), follows: s.on("FOLLOW_USERS", false),
            subs: s.said("SUBREDDITS").unwrap_or_default().split([',', ';', '\n']).filter_map(clean).collect(),
        }, pace)
    }
}

/// Why it can't go on: only a person can put it right, or it is worth another try.
enum Stop { Person(String), Later(String) }
impl From<String> for Stop { fn from(why: String) -> Self { Stop::Later(why) } }

/// The account, its browser, and what it has in mind.
struct Here {
    b: Arc<Bridge>, web: Arc<Web>, r: Reddit, asks: mpsc::UnboundedReceiver<Ask>, w: Want, password: String, key: String,
    pace: Pace, budget: Budget, known: Known, watch: Watch, turns: Turns,
    /// What was handed over and waits for its answer, and in which chat that was.
    waiting: HashMap<String, (Instant, String)>,
    /// What was said before it started is only answered when Reddit says it is new.
    since: f64,
    /// Nobody else can see what it says, and why it thinks so. A check is on the screen that only a person can pass.
    hidden: Option<&'static str>, asked: bool,
    /// When it last posted, and when it answered in its inbox in the last hour.
    posted: f64, answered: Vec<f64>,
    invited: HashMap<String, Option<Instant>>, joined: HashSet<String>, failed: u32,
}

impl Bridge {
    pub(super) async fn reddit(self: Arc<Self>) {
        let cfg = self.cfg().await.1;
        let (set, (w, pace)) = self.aside(move |b| { let s = b.web_set(&cfg); let w = Want::of(&s); (s, w) }).await;
        let n = self.n;
        let me = reddit::user(&set.own("USERNAME").unwrap_or_default());
        if me.is_empty() { return self.needs_you("No username is saved for it. Sign it in on the Accounts page.", &format!("No Reddit account {n}: add one on the Accounts page.")).await }
        let profile = self.paths.config(&format!("reddit-{me}-profile"));
        // Its profile is its login: somebody made it by signing in, in a window.
        if !profile.is_dir() { return self.needs_you("It has not been signed in yet. Sign it in on the Accounts page.", &format!("Reddit account {n} (u/{me}) has not been signed in. Sign it in on the Accounts page.")).await }
        self.at("starting", "launching the browser").await;
        self.say(&format!("[Reddit] Starting u/{me} (account #{n}){}{}.", if w.hidden { ", window hidden" } else { "" }, if w.dry { ", DRY RUN: nothing is sent" } else { "" }));
        let (web, chrome, asks) = match self.opens_chrome(&set, profile).await {
            Ok(got) => got,
            Err((true, why)) => return self.needs_you(&why, &why).await,
            Err((false, why)) => { self.wrong(self.on.name, &why); let _ = self.leave.send(STOPPED); return }
        };
        let site = Site::of("reddit", &TABLE, &self.paths, |l| self.say(&format!("[Reddit] {l}")));
        let r = match Reddit::on(chrome, site, &me).await { Ok(r) => r, Err(why) => { self.wrong(self.on.name, &why); let _ = self.leave.send(STOPPED); return } };
        let limit = |k: &str, or: f64| set.n(k, or) as i64;
        let budget = Budget::new(self.known_in("budget"), vec![("upvotes", limit("UPVOTES_PER_DAY", 15.0)), ("joins", limit("JOINS_PER_DAY", 2.0)), ("follows", limit("FOLLOWS_PER_DAY", 3.0)), ("replies", limit("REPLIES_PER_DAY", 10.0)), ("comments", limit("COMMENTS_PER_DAY", 6.0)), ("posts", limit("POSTS_PER_DAY", 1.0))]);
        self.at("starting", "opening its chats").await;
        let mut here = Here {
            web, r, asks, w, password: set.own("PASSWORD").unwrap_or_default(), key: set.own("TOTP").unwrap_or_default(), pace, budget, known: Known::default(), watch: Watch::default(), turns: Turns::new(self.pace),
            waiting: HashMap::new(), since: clock::now(), hidden: None, asked: false, posted: 0.0, answered: vec![], invited: HashMap::new(), joined: HashSet::new(), failed: 0, b: self,
        };
        let why = here.lives().await;
        here.web.is_ready(false);
        match why {
            Stop::Person(why) => here.b.needs_you(&why, &why).await,
            Stop::Later(why) => { here.b.at("logged-out", &why).await; here.b.wrong("Reddit", &why); let _ = here.b.leave.send(STOPPED); }
        }
    }
}

impl Here {
    fn say(&self, what: &str) { self.b.say(&format!("[Reddit] {what}")) }
    fn between(&self, low: f64, high: f64) -> f64 { self.b.between(low, high) }

    /// For as long as it can. Why it couldn't any more.
    async fn lives(&mut self) -> Stop {
        let mut tries = 0.0;
        while let Err(why) = self.begins().await {
            let Stop::Later(why) = why else { return why };
            tries += 1.0;
            if self.r.gone() || tries == 4.0 { return Stop::Later(why) }
            self.b.warn(&format!("Opening Reddit went wrong ({why}); trying again."));
            self.b.rest(2.5 * tries).await;
        }
        self.web.is_ready(true);
        self.is_well().await;
        self.say(&format!("Ready. {} {}.", if self.w.subs.is_empty() { "Its own profile and the threads it is already in.".into() } else { format!("Taking part in r/{}.", self.w.subs.join(", r/")) }, self.w.about));
        // The public things wait until it has settled in.
        self.turns.later("comments", self.between(300.0, 1200.0));
        self.turns.later("meets", self.between(600.0, 1800.0));
        self.turns.later("theirs", self.between(60.0, 300.0));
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
        if self.w.looks_hidden && let Ok(Some(why)) = self.r.is_hidden("").await {
            self.hidden = Some(why);
            self.b.wrong("Reddit", &format!("Reddit is hiding this account: {why} Everything public stays off."));
            self.b.attention("shadowbanned").await;
        }
        if !self.r.to_chats(false).await? { self.b.warn("Its list of chats is not on the page.") }
        if self.w.hidden { self.r.hides().await }
        Ok(())
    }

    async fn signs_in(&mut self) -> Result<(), Stop> {
        let (b, web) = (self.b.clone(), self.web.clone());
        let says = |state| -> BoxFuture<'static, ()> { let b = b.clone(); Box::pin(async move { b.at(state, "").await }) };
        let code = || -> BoxFuture<'static, String> { let (b, web) = (b.clone(), web.clone()); Box::pin(async move { b.code_sent(&web).await }) };
        self.r.signs_in(&self.password, &self.key, &says, &code).await
            .map_err(|o| if o.suspended || o.person { Stop::Person(o.why) } else { Stop::Later(o.why) })?;
        self.say("Signed itself back in.");
        self.is_well().await;
        Ok(())
    }

    /// How it is, on its card.
    async fn is_well(&self) {
        if self.asked { return self.b.at("needs-you", "Reddit put up a check only a person can pass.").await }
        match self.hidden { Some(why) => self.b.at("needs-you", &format!("Reddit is hiding this account. {why}")).await, None => self.b.at("ready", "").await }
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
        let new: Vec<&Value> = rows.iter().filter(|r| py::truthy(&r["unread"]) && !self.b.kind.system.contains(&&*py::text_or_empty(&r["name"]).trim().to_lowercase())).take(self.w.most).collect();
        if !new.is_empty() { self.r.hand.rest(500.0, 3000.0).await }
        // One that is open on the page isn't marked as unread.
        if let Some(chat) = self.r.in_front().map(String::from) && !new.iter().any(|r| r["chat"] == *chat) { let _ = self.reads(&chat, rows.iter().find(|r| r["chat"] == *chat), false, 0).await; }
        for row in new {
            let chat = py::text_or_empty(&row["chat"]);
            if let Err(why) = self.reads(&chat, Some(row), true, 2).await { self.b.warn(&format!("{} can't be read: {why}", py::text_or_empty(&row["name"]))) }
            self.answers_the_page().await;
            self.r.hand.rest(700.0, 1900.0).await;
        }
        self.goes_out().await;
        Ok(())
    }

    /// What it does besides its chats. Each has its own time: nobody looks at their inbox every 25 seconds.
    async fn goes_out(&mut self) {
        if self.w.invites && self.turns.due("invites", self.between(240.0, 420.0)) && let Err(why) = self.invites().await { self.b.warn(&format!("Invitations: {why}")) }
        if self.w.inbox && self.may_answer() && self.turns.due("inbox", self.between(120.0, 240.0)) && let Err(why) = self.inbox().await { self.b.warn(&format!("Its inbox: {why}")) }
        if self.hidden.is_some() { return }
        if self.w.comments && self.budget.allows("comments") && self.turns.due("comments", self.between(1200.0, 3600.0)) && let Err(why) = self.finds_a_post().await { self.b.warn(&format!("Looking for a post: {why}")) }
        if (self.w.follows || self.w.joins) && self.turns.due("meets", self.between(1800.0, 5400.0)) && let Err(why) = self.meets().await { self.b.warn(&format!("Following: {why}")) }
        if self.w.reads_theirs && self.turns.due("theirs", self.between(300.0, 900.0)) && let Err(why) = self.reads_theirs().await { self.b.warn(&format!("What they posted: {why}")) }
    }

    /// Until the next look, or until something happens before that.
    async fn waits(&mut self) {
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

    /// Everybody on the list, written down when something about them is new.
    async fn remembers(&self, rows: &[Value]) {
        let rows: Vec<Value> = rows.to_vec();
        self.b.aside(move |b| b.contacts(|all| {
            let mut new = false;
            for r in &rows {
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
    fn is_reddits(url: &str) -> bool {
        crate::address::split(url).is_some_and(|u| u.scheme == "https" && (["redditmedia.com", "redditstatic.com"].iter().any(|h| u.host == *h || u.host.ends_with(&format!(".{h}")))
            || ["i", "preview", "external-preview", "a", "styles", "b"].iter().any(|h| u.host == format!("{h}.redd.it"))))
    }
    /// What somebody looks like, for the page. Looked at again after a week.
    async fn face(&self, chat: &str, url: &str) {
        if !Self::is_reddits(url) { return }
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
        let me = self.r.me.clone();
        let p = self.r.profile(&me).await?;
        let (b, file) = (self.b.clone(), self.b.paths.config(&format!("identity_reddit_{}.json", self.b.n)));
        let was: Value = fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let mut now = json!({ "username": me, "name": format!("u/{me}"), "karma": p["karma"], "years": p["years"], "picture": py::text_or_empty(&was["picture"]), "picture_url": py::text_or_empty(&was["picture_url"]), "at": clock::secs() });
        let url = py::text_or_empty(&p["avatar"]);
        let new = if Self::is_reddits(&url) && now["picture_url"] != url { self.r.fetches(&url).await.ok() } else { None };
        b.aside(move |b| {
            if let Some((data, _)) = new && let Some(end) = ending(&data) {
                let called = |end: &str| b.paths.config(&format!("identity_reddit_{}.{end}", b.n));
                if write_whole(&called(end), data).is_ok() {
                    for other in ["png", "jpg", "webp"].iter().filter(|e| **e != end) { let _ = fs::remove_file(called(other)); }
                    (now["picture"], now["picture_url"]) = (format!("identity_reddit_{}.{end}", b.n).into(), url.into());
                }
            }
            let _ = write_whole(&file, now.to_string());
        }).await;
        Ok(())
    }

    // ── A chat ─────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Reads it, keeps it, and has what is new answered. `unread`: Reddit says that something is. All there is, with their keys.
    async fn reads(&mut self, chat: &str, row: Option<&Value>, unread: bool, up: usize) -> Result<Vec<Value>, String> {
        let all = keyed(chat, &self.r.reads(chat, up).await?, "r", self.w.month_first);
        let name = match row { Some(r) => py::text_or_empty(&r["name"]), None => String::new() };
        let of = chat.to_string();
        let name = if name.is_empty() { self.b.aside(move |b| b.name(&of)).await } else { name };
        self.b.transcript(chat, &name, all[all.len().saturating_sub(120)..].to_vec()).await;
        // What they said after it last said something itself, and it hasn't dealt with.
        let from = all.iter().rposition(|m| m["mine"] == true).map_or(0, |i| i + 1);
        let at = |m: &Value| py::float(&m["at"]).unwrap_or(0.0) / 1000.0;
        let mut new: Vec<&Value> = Vec::new();
        for m in &all[from..] { if self.known.is_new(chat, &format!("{}|{}", py::text_or_empty(&m["key"]), m["at"])) && (unread || at(m) > self.since - 60.0) { new.push(m) } }
        let new = &new[new.len().saturating_sub(6)..];
        if let Some(last) = new.last() {
            let name = if !name.is_empty() { name } else if user_of(chat).is_empty() { chat.to_string() } else { format!("u/{}", user_of(chat)) };
            let id = format!("{chat}:{}", (clock::now() * 1000.0) as i64);
            let mut one = json!({ "id": id, "user_id": chat, "user_name": name, "channel_id": chat, "content": new.iter().map(|m| described(m)).collect::<Vec<_>>().join("\n"), "photo": true, "ts": Some(at(last)).filter(|t| *t > 0.0).unwrap_or_else(clock::now) });
            if row.is_some_and(|r| py::truthy(&r["group"])) || user_of(chat).is_empty() { one["group"] = true.into() }
            // The last picture of them, to look at.
            let picture = new.iter().rev().find_map(|m| m["media"].as_array()?.iter().find(|x| x["kind"] == "photo")?["url"].as_str());
            if let Some(url) = picture && let Ok((data, kind)) = self.r.fetches(url).await && let Ok(file) = self.b.keeps_file(data, &kind).await {
                one["image_url"] = format!("file://{}", file.display()).into();
                // It sees it: nobody has to say that there is one.
                one["content"] = new.iter().filter(|m| m["kind"] != "photo" || py::truthy(&m["text"]) && m["text"] != "[photo]").map(|m| described(m)).collect::<Vec<_>>().join("\n").into();
            }
            self.waiting.insert(id, (Instant::now(), chat.into()));
            self.b.takes(one).await;
            if let Some(r) = row { self.face(chat, &py::text_or_empty(&r["avatar"])).await }
            let sent: Vec<String> = new.iter().flat_map(|m| m["links"].as_array().into_iter().flatten()).filter_map(Value::as_str).filter(|l| !reddit::post_in(l).is_empty()).map(String::from).collect();
            for url in sent { self.likes_what_was_sent(&url).await }
        }
        Ok(all)
    }

    /// A post that somebody sent it.
    async fn likes_what_was_sent(&mut self, url: &str) {
        if self.w.dry || self.hidden.is_some() { return }
        if self.w.upvotes_sent && self.budget.allows("upvotes") && self.r.presses(url, "upvote").await.is_ok() { self.budget.spends("upvotes") }
        if self.w.saves && self.w.upvotes_sent { let _ = self.r.presses(url, "save").await; }
    }

    // ── What goes out ──────────────────────────────────────────────────────────────────────────────────────────────────

    fn may_answer(&mut self) -> bool {
        let now = clock::now();
        self.answered.retain(|t| now - t < 3600.0);
        self.hidden.is_none() && self.answered.len() < self.w.hourly && self.budget.allows("replies") && !self.turns.waits("public")
    }
    fn may_post(&self) -> bool { self.w.posts && self.hidden.is_none() && self.budget.allows("posts") && clock::now() - self.posted >= self.w.gap }

    /// All that is to go and may. In how many seconds the next one may, when one waits for that.
    async fn sends_all(&mut self) -> Option<f64> {
        // One that nobody answered any more.
        self.waiting.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(270));
        loop {
            if self.r.gone() { return None }
            let wait = self.pace.wait(clock::now());
            let (under, own, post) = (self.may_answer(), self.hidden.is_none() && self.budget.allows("comments") && !self.turns.waits("public"), self.may_post());
            let next = self.b.aside(move |b| b.next_answer(|kind| match kind { "comment" => under, "post_comment" => own, "post" => post, _ => wait <= 0.0 }).or_else(|| (wait <= 0.0).then(|| b.next_message().map(|one| (String::new(), one)))?)).await;
            match next {
                Some((id, one)) if id.is_empty() => self.writes_first(&one).await,
                Some((id, one)) => self.sends(id, one).await,
                None => return if wait > 0.0 && self.b.aside(|b| ["responses", "outgoing"].iter().any(|f| py::truthy(&b.read(f)))).await { Some(wait) } else { None },
            }
        }
    }
    fn went(&mut self) { self.pace.sent(clock::now(), &mut lock(&self.b.dice)) }

    /// An answer: in a chat, under a comment, or a post.
    async fn sends(&mut self, id: String, mut one: Value) {
        let text = |k: &str| py::text_or_empty(if one.is_object() { &one[k] } else if k == "text" { &one } else { &Value::Null });
        let (kind, words, url) = (text("kind"), text("text"), Some(text("video")).filter(|u| !u.is_empty()).unwrap_or_else(|| text("url")));
        let of = self.waiting.remove(&id).map(|w| w.1).unwrap_or_default();
        let chat = Some(text("chat")).filter(|c| !c.is_empty()).unwrap_or(of);
        if kind == "post" { return self.puts_up(&one).await }
        let public = matches!(&*kind, "comment" | "post_comment");
        if words.trim().is_empty() || !public && !is_chat(&chat) { return }
        let name = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or(chat.clone());
        if self.w.dry { self.b.no_state(&chat); return self.say(&format!("DRY RUN, not sent to {name}: {}", py::cut(&words, 80))) }
        let got = if public { self.r.replies(&url, py::cut(&words, self.w.comment_chars)).await } else {
            // It reads it again before it answers.
            self.r.hand.rest(800.0, 3000.0).await;
            self.r.sends(&chat, &words).await
        };
        let Err(why) = got else {
            if public {
                self.budget.spends(if kind == "post_comment" { "comments" } else { "replies" });
                if kind == "comment" { self.answered.push(clock::now()) }
                return self.is_seen(&url).await
            }
            self.went();
            self.b.say(&format!("sent to {name}"));
            return self.shows(&chat, &words).await
        };
        let (tries, what) = (py::int(&one["_attempts"]).unwrap_or(0) + 1, then(&why));
        if what == Then::Never || tries >= 5 {
            self.b.warn(&format!("Not sent to {name}: {why}"));
            if kind == "post_comment" { self.refuses(&sub_in(&url), &why) }
            if !public { self.b.state(&chat, "failed", None, &why) }
            return
        }
        if !one.is_object() { one = json!({ "text": words }) }
        one["chat"] = chat.into();
        // One that only had no browser to go with wasn't tried.
        if !self.r.gone() { one["_attempts"] = tries.into() }
        self.b.aside(move |b| b.puts_back(id, one)).await;
        if what == Then::Waits { self.holds(public, &why).await } else { self.b.rest(5.0).await }
    }
    /// Reddit wants to be left alone for a while.
    async fn holds(&mut self, public: bool, why: &str) {
        let secs = self.between(300.0, 900.0);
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

    /// Something it sends by itself: what a person wrote on the page, a nudge, a picture.
    async fn writes_first(&mut self, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (chat, words, image) = (text("chat"), text("message"), text("image"));
        if !is_chat(&chat) || words.is_empty() && image.is_empty() { return }
        if self.w.dry { return self.say(&format!("DRY RUN, not sent to {chat}: {}", if words.is_empty() { "a picture" } else { py::cut(&words, 80) })) }
        let got = async {
            if !image.is_empty() { self.r.sends_picture(&chat, Path::new(&image)).await? }
            if words.is_empty() { return Ok(()) }
            self.b.rest((words.chars().count() as f64 / self.b.between(3.5, 7.0)).max(1.2) * 0.25).await;
            self.r.sends(&chat, &words).await
        }.await;
        match got {
            Ok(()) => { self.went(); self.shows(&chat, &words).await }
            Err(why) => { self.b.warn(&format!("Not sent to {chat}: {why}")); self.b.state(&chat, "failed", None, &why); if then(&why) == Then::Waits { self.holds(false, &why).await } }
        }
    }

    /// After anything public: whether it is there for everybody, or only for itself.
    async fn is_seen(&mut self, url: &str) {
        if !self.w.looks_hidden { return }
        self.r.hand.rest(4000.0, 8000.0).await;
        let Ok(Some(why)) = self.r.is_hidden(url).await else { return };
        self.hidden = Some(why);
        self.b.wrong("Reddit", &format!("Reddit is hiding this account: {why} Everything public has stopped."));
        self.is_well().await;
        self.b.attention("shadowbanned").await;
    }

    /// A post of its own. The bridge writes one piece of text for every platform: here its first line is the title.
    async fn puts_up(&mut self, one: &Value) {
        let text = |k: &str| py::text_or_empty(&one[k]);
        let (title, body) = titled(&format!("{}\n{}", text("title"), text("text")), self.w.post_chars);
        let to = if self.w.to_subs { match self.a_sub() { Some(s) => s, None => return } } else { String::new() };
        if title.is_empty() { return }
        match self.r.posts(&Post { title, text: body, picture: text("image"), to: to.clone(), flair: self.w.flair, dry: self.w.dry, ..Post::default() }).await {
            Ok(url) => {
                self.say(&format!("Posted {}{}.", if to.is_empty() { "to its own profile".into() } else { format!("to r/{to}") }, if self.w.dry { " (dry run)" } else { "" }));
                if self.w.dry { return }
                self.budget.spends("posts");
                self.posted = clock::now();
                self.b.has_posted(&json!({ "chat": "", "newest": url, "fresh": true })).await;
            }
            Err(why) => { self.b.warn(&format!("Not posted: {why}")); self.refuses(&to, &why) }
        }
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
        self.w.subs.iter().filter(|s| no.get(*s).is_none_or(|r| clock::now() - py::float(&r["at"]).unwrap_or(0.0) > 7.0 * DAY)).collect()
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
        let rows = self.r.inbox(self.w.steps).await?;
        let (mut seen, mut left) = (self.seen(), self.w.per_pass.min(self.w.hourly.saturating_sub(self.answered.len())));
        for row in rows {
            let text = |k: &str| py::text_or_empty(&row[k]);
            let (id, by, said, url, mention) = (text("id"), text("author"), text("text"), text("url"), row["kind"] == "mention");
            if left == 0 { break }
            if seen.contains_key(&id) || if mention { !self.w.mentions } else { !self.w.replies } || url.is_empty() || by.is_empty() || by == self.r.me || self.b.kind.system.contains(&&*by) { continue }
            if self.w.no_strangers && mention && !said.to_lowercase().contains(&self.r.me) { continue }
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
            let wait = Duration::from_secs_f64(self.between(self.w.accept.0, self.w.accept.1) * self.b.pace);
            let Some(at) = *self.invited.entry(room.clone()).or_insert_with(|| Some(Instant::now() + wait)) else { continue };
            if Instant::now() < at || taken == 2 { continue }
            self.invited.insert(room.clone(), None);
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
        let some: Vec<&Value> = rows.iter().filter(|p| !is(p, "mine") && !is(p, "promoted") && !is(p, "nsfw") && !(self.w.no_locked && is(p, "locked"))).filter(|p| !self.w.fresh || !is(p, "at") || now - py::float(&p["at"]).unwrap_or(0.0) < 36.0 * 3_600_000.0)
            .filter(|p| py::int(&p["score"]).unwrap_or(0) >= self.w.score && !seen.contains_key(&format!("comment:{}", py::text_or_empty(&p["id"])))).take(5).collect();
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
        if self.w.follows && self.budget.allows("follows") && let Some(who) = self.contacts().into_iter().find(|(id, c)| self.is_somebody(id) && !py::truthy(&c["followed"])).map(|c| c.0) {
            if self.r.follows(user_of(&who)).await? { self.budget.spends("follows") }
            self.b.aside(move |b| b.contacts(|all| { all.get_mut(&who)?["followed"] = true.into(); Some(()) })).await;
        }
        if self.w.joins && self.budget.allows("joins") && let Some(sub) = self.open_subs().into_iter().find(|s| !self.joined.contains(*s)).cloned() {
            self.joined.insert(sub.clone());
            if self.r.joins(&sub).await? { self.budget.spends("joins") }
        }
        Ok(())
    }

    /// A person: no group, and nothing of Reddit's own.
    fn is_somebody(&self, chat: &str) -> bool { !user_of(chat).is_empty() && !self.b.kind.system.contains(&user_of(chat)) }
    fn contacts(&self) -> Map<String, Value> { crate::people::written(&self.b.known_in("contacts")).as_object().cloned().unwrap_or_default() }

    /// What somebody it talks to has posted, so that it knows what they are up to. Each of them every six hours at most.
    async fn reads_theirs(&mut self) -> Result<(), String> {
        let all = self.contacts();
        let some: Vec<&String> = all.iter().filter(|(id, c)| self.is_somebody(id) && clock::now() - py::float(&c["posts_at"]).unwrap_or(0.0) > 6.0 * 3600.0).map(|c| c.0).take(20).collect();
        let Some(who) = lock(&self.b.dice).one(&some).map(|w| w.to_string()) else { return Ok(()) };
        let posts = self.r.posts_of(user_of(&who), 3).await?;
        let newest = posts.first().map(|p| py::text_or_empty(&p["url"])).unwrap_or_default();
        let (chat, new) = (who.clone(), newest.clone());
        self.b.aside(move |b| b.contacts(|all| { let c = all.get_mut(&chat)?; c["posts_at"] = clock::secs().into(); if !new.is_empty() { c["newest"] = new.into() } Some(()) })).await;
        if newest.is_empty() { return Ok(()) }
        self.b.has_posted(&json!({ "chat": who, "newest": newest, "fresh": true })).await;
        if self.w.upvotes_theirs && !self.w.dry && self.budget.allows("upvotes") { self.r.presses(&newest, "upvote").await?; self.budget.spends("upvotes") }
        Ok(())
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
        let (chat, url, yes) = (text("chat"), text("url"), |k: &str| py::truthy(&with[k]));
        if matches!(op, "history" | "send" | "react") && !is_chat(&chat) { return Err("not a chat id".into()) }
        let dry = self.w.dry || yes("dry_run");
        Ok(match op {
            "history" => json!({ "ok": true, "messages": self.reads(&chat, None, false, 3).await? }),
            "send" => {
                if self.w.dry { return Err("it is on a dry run, so nothing is sent".into()) }
                for f in with["images"].as_array().into_iter().flatten().take(4) { self.r.sends_picture(&chat, Path::new(&py::text(f))).await? }
                let new = text("text");
                if !new.is_empty() { self.r.sends(&chat, &new).await? }
                self.went();
                self.r.hand.rest(300.0, 500.0).await;
                let all = self.reads(&chat, None, false, 0).await?;
                json!({ "ok": true, "sent": all.iter().rfind(|m| m["mine"] == true).map(|m| m["key"].clone()).unwrap_or("".into()), "messages": all })
            }
            "react" => {
                if yes("remove") { return Err("taking a reaction back has to be done on Reddit".into()) }
                let n = self.reads(&chat, None, false, 0).await?.iter().find(|m| m["key"] == with["key"]).and_then(|m| m["idx"].as_i64()).ok_or("that message is not on the page")?;
                self.r.reacts(&chat, n, &text("emoji")).await?;
                json!({ "ok": true, "reactions": [{ "name": text("emoji"), "count": 1, "mine": true }] })
            }
            "friends" => json!({ "ok": true, "requests": self.r.invites().await?.iter().map(|r| json!({ "name": r["name"], "username": py::text_or_empty(&r["people"][0]), "avatar": r["avatar"] })).collect::<Vec<_>>() }),
            "friend" => {
                let room = self.r.invites().await?.iter().find(|r| r["name"] == with["name"]).map(|r| py::text_or_empty(&r["room"])).ok_or("that invitation is not there any more")?;
                self.r.answers_invite(&room, yes("accept")).await?;
                json!({ "ok": true })
            }
            "add_friend" | "follow" => { let new = self.r.follows(&text("username")).await?; if new { json!({ "ok": true }) } else { json!({ "ok": true, "already": true }) } }
            "posts" => {
                let who = [user_of(&chat).to_string(), text("username"), self.r.me.clone()].into_iter().find(|w| !w.is_empty()).unwrap_or_default();
                json!({ "ok": true, "posts": self.r.posts_of(&who, py::int(&with["n"]).unwrap_or(5).clamp(1, 50) as usize).await? })
            }
            "thread" => { let (post, comments) = self.r.thread(&url).await?; json!({ "ok": true, "post": post, "comments": comments }) }
            "inbox" => { let seen = self.seen(); json!({ "ok": true, "inbox": self.r.inbox(self.w.steps).await?.into_iter().filter(|r| !seen.contains_key(&py::text_or_empty(&r["id"]))).collect::<Vec<_>>() }) }
            // Where it may take part, and what each of them said the last time.
            "subs" => { let was = self.refused(); json!({ "ok": true, "subreddits": self.w.subs.iter().map(|s| json!({ "name": s, "refused": was.get(s) })).collect::<Vec<_>>() }) }
            "action" => {
                let what = Some(text("action")).filter(|a| !a.is_empty()).unwrap_or("upvote".into());
                if what == "upvote" && !self.budget.allows("upvotes") { return Err("no upvotes left today".into()) }
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                self.r.presses(&url, &what).await?;
                if what == "upvote" { self.budget.spends("upvotes") }
                json!({ "ok": true })
            }
            "comment" => {
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                self.r.replies(&url, py::cut(&text("text"), self.w.comment_chars)).await?;
                self.budget.spends("comments");
                self.is_seen(&url).await;
                json!({ "ok": true, "url": url })
            }
            "post" => {
                let to = if with["where"].is_null() { if self.w.to_subs { self.a_sub().unwrap_or_default() } else { String::new() } } else { text("where").trim().trim_start_matches("r/").to_lowercase() };
                if !to.is_empty() && !to.starts_with("u_") && !self.w.subs.contains(&to) { return Err(format!("r/{to} is not on its list")) }
                let url = self.r.posts(&Post { title: text("title"), text: text("text"), link: text("link"), picture: py::text_or_empty(&with["images"][0]), to, flair: self.w.flair, dry }).await?;
                if dry { return Ok(json!({ "ok": true, "dry": true })) }
                self.budget.spends("posts");
                self.posted = clock::now();
                json!({ "ok": true, "id": reddit::post_in(&url), "url": url })
            }
            "out" => json!({ "ok": true, "left": self.budget.table(Budget::left), "used": self.budget.table(Budget::used), "hidden": self.hidden.is_some() }),
            "fetch" => { let (data, kind) = self.r.fetches(&url).await?; let file: PathBuf = self.b.keeps_file(data, &kind).await?; json!({ "ok": true, "file": file.to_string_lossy() }) }
            _ => return Err(format!("unknown request {op}")),
        })
    }
}

/// What a message is where there is only room for words.
fn described(m: &Value) -> String {
    let text = py::text_or_empty(&m["text"]);
    if !text.is_empty() { return text }
    match m["kind"].as_str().unwrap_or("") { "photo" => "[photo]".into(), "video" => "[video]".into(), "link" => format!("[link: {}]", py::text_or_empty(&m["links"][0])), _ => "[message]".into() }
}

fn ending(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG") { Some("png") } else if data.starts_with(b"\xff\xd8") { Some("jpg") } else if data.get(8..12) == Some(b"WEBP") { Some("webp") } else { None }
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
    #[test]
    fn what_it_says() {
        assert_eq!(titled("\n## Title: Soup  \n\nis good\n  so good ", 99), ("Soup".into(), "is good\nso good".into()));
        assert_eq!(titled("é", 99), ("é".into(), String::new()));
        for (m, is) in [(json!({ "text": "hi", "kind": "photo" }), "hi"), (json!({ "kind": "photo" }), "[photo]"), (json!({ "kind": "link", "links": ["https://a.b/"] }), "[link: https://a.b/]"), (json!({}), "[message]")] { assert_eq!(described(&m), is) }
        for (url, is) in [("https://i.redd.it/a.jpg", true), ("https://styles.redditmedia.com/t5/a.png", true), ("https://www.redditstatic.com/a.png", true), ("https://redditmedia.com.evil.example/a", false), ("http://i.redd.it/a", false), ("https://x.redd.it/a", false), ("about:blank", false)] { assert_eq!(Here::is_reddits(url), is, "{url}") }
    }
}
