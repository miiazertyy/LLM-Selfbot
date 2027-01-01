//! Reddit, as a person uses it in a browser (app/platforms/snapchat/redditbot.js): its chats, its inbox, what is said under posts, and
//! what it does there itself. What to do and when is the bridge's (bridge/reddit.rs).
//!
//! Its chats are in a tab that stays open. Everything else is done in a second one, which is closed again after: an open page of
//! Reddit's takes a hundred megabytes and never comes to rest.
use super::{Hand, Site, six_digits};
use crate::{chrome::{Chrome, Element, Got, Tab}, clock, py};
use regex_lite::Regex;
use futures_util::future::BoxFuture;
use serde_json::Value;
use tokio::time::{Instant, sleep};
use std::{collections::HashMap, path::Path, sync::{Arc, LazyLock}, time::Duration};

pub static TABLE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("reddit.json")).expect("the tables"));

pub const HOME: &str = "https://www.reddit.com/";
const CHAT: &str = "https://www.reddit.com/chat/";
const NONE: Value = Value::Null;
const DIALOG: &str = "faceplate-dialog[open] button, dialog[open] button, div[role='dialog'] button";
/// Where each part of Reddit says what is wrong.
const OF_A_POST: &[&str] = &["postError", "blocked"];

const fn secs(n: u64) -> Duration { Duration::from_secs(n) }

// ── What its links and names say ────────────────────────────────────────────────────────────────────────────────────────

/// One part of something that matches.
fn part(re: &LazyLock<Regex>, s: &str) -> Option<String> { re.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str().to_string()) }
macro_rules! re { ($($name:ident = $re:literal;)*) => { $(static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("a pattern"));)* } }
re! {
    USER_IN = r"(?i)/u(?:ser)?/([a-z0-9_-]{3,20})";
    POST_IN = r"(?i)(?:/comments/|redd\.it/)([a-z0-9]{2,12})";
    COMMENT_IN = r"(?i)/comments/[a-z0-9]{2,12}/[^/]*/([a-z0-9]{2,12})";
    SUB_IN = r"/r/([A-Za-z0-9_]{2,21})";
}

/// Reddit's own pages, which are never somebody's name.
const PAGES: &[&str] = &["r", "u", "user", "settings", "notifications", "message", "submit", "login", "logout", "search", "best", "hot", "new", "top", "rising", "all", "popular", "coins", "premium", "subreddits", "about", "help", "wiki", "media", "gallery", "chat", "appeal"];
fn is_name(n: &str) -> bool { (3..=20).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')) && !PAGES.contains(&n) }

/// A username as its id has it, however it was written. Nothing when Reddit gives no such name.
pub fn user(name: &str) -> String {
    let name = name.trim();
    let linked = name.to_lowercase().contains("reddit.com/u").then(|| part(&USER_IN, name)).flatten();
    let mut n = linked.unwrap_or_else(|| name.trim_matches('/').into()).to_lowercase();
    for begin in ["u/", "user/", "@"] { if let Some(rest) = n.strip_prefix(begin) { n = rest.into() } }
    if is_name(&n) { n } else { String::new() }
}
/// The id of the chat with somebody.
pub fn chat_with(name: &str) -> String { Some(user(name)).filter(|n| !n.is_empty()).map(|n| format!("rd_{n}")).unwrap_or_default() }
/// Of a group: its room, without what Matrix writes around it.
fn group(room: &str) -> String {
    let r: String = room.trim().trim_start_matches('!').split(':').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect();
    if r.is_empty() { r } else { format!("rdg_{r}") }
}
/// Who a chat is with. "" for a group.
pub fn user_of(chat: &str) -> &str { chat.strip_prefix("rd_").unwrap_or("") }
pub fn is_chat(id: &str) -> bool {
    let one = |s: &str, most: usize, caps: bool| (2..=most).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-') || caps && c.is_ascii_uppercase());
    id.strip_prefix("rdg_").is_some_and(|r| one(r, 60, true)) || id.strip_prefix("rd_").is_some_and(|n| n.len() > 2 && one(n, 20, false))
}
pub fn post_in(url: &str) -> String { part(&POST_IN, url).unwrap_or_default().to_lowercase() }
fn comment_in(url: &str) -> String { part(&COMMENT_IN, url).unwrap_or_default().to_lowercase() }
pub fn sub_in(url: &str) -> String { part(&SUB_IN, url).unwrap_or_default().to_lowercase() }
/// A link of Reddit's, and no other: what it is asked to open comes from messages too.
fn on_reddit(url: &str) -> bool { crate::address::split(url).is_some_and(|u| u.scheme == "https" && (u.host == "redd.it" || u.host == "reddit.com" || u.host.ends_with(".reddit.com"))) }
fn in_chat(url: &str) -> bool { url.contains("chat.reddit.com") || url.contains("reddit.com/chat") }

// ── What is done on a page that no table has ────────────────────────────────────────────────────────────────────────────

/// The chat in the list, to click on it as a person does. Loading the whole page anew for every chat is what takes so long.
const ROW: &str = r#"(room) => {
  const roots = [document];
  for (let i = 0; i < roots.length && roots.length < 3000; i++) {
    for (const a of roots[i].querySelectorAll('a[href*="/room/"]')) if ((a.getAttribute("href").match(/\/room\/([^/?#]+)/) || [])[1] === room && a.getBoundingClientRect().width > 0) return a;
    for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot);
  }
  return null;
}"#;
/// A message, by its place among them.
const NTH: &str = r#"(all, n) => {
  for (const q of all) {
    const out = [], roots = [document];
    for (let i = 0; i < roots.length && roots.length < 3000; i++) {
      try { out.push(...roots[i].querySelectorAll(q)); } catch { break; }
      for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot);
    }
    if (out.length) return out[n] || null;
  }
  return null;
}"#;
/// A list says when it changes, at most every two seconds. It is in shadow roots, and a watcher doesn't look into those by itself.
const WATCH: &str = r#"(all, name) => {
  if (window.__watched) return true;
  const deep = (from, f) => { const roots = [from]; for (let i = 0; i < roots.length && roots.length < 3000; i++) { f(roots[i]); for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot); } };
  let list = null;
  deep(document, (r) => { for (const q of all) { if (list) return; try { list = r.querySelector(q); } catch { /* not one it reads */ } } });
  if (!list) return false;
  window.__watched = true;
  const known = new WeakSet();
  let waits = 0;
  const on = new MutationObserver(() => { if (!waits) waits = setTimeout(() => { waits = 0; look(); window[name]?.(""); }, 300 + Math.max(0, last + 2000 - Date.now())); });
  let last = 0;
  const look = () => { last = Date.now(); const add = (r) => { if (!known.has(r)) { known.add(r); on.observe(r, { childList: true, subtree: true, characterData: true }); } }; add(list); if (list.shadowRoot) deep(list.shadowRoot, add); deep(list, (r) => { if (r !== list) add(r); }); };
  look();
  return true;
}"#;
const CALLED: &str = "__changed";
const OFF: &str = r#"(e) => !!e.disabled || e.getAttribute("aria-disabled") === "true""#;
const WORDS: &str = r#"(e) => (e.innerText || e.value || e.textContent || "").trim()"#;
const GONE: &str = "(all) => { for (const q of all) for (const e of document.querySelectorAll(q)) e.remove(); }";
/// What a stranger sees: whether there are comments, and whether one is by this account.
const MINE: &str = r#"(all, me) => {
  for (const q of all) {
    const c = [...document.querySelectorAll(q)].map((e) => (e.getAttribute("author") || "").replace(/^u\//, "").toLowerCase());
    if (c.length) return c.includes(me);
  }
  return null;
}"#;

/// A post of its own. `to`: a subreddit, or nothing for its own profile, which takes one whatever its karma is.
#[derive(Default)]
pub struct Post { pub title: String, pub text: String, pub link: String, pub picture: String, pub to: String, pub flair: bool, pub dry: bool }

/// Why nobody is signed in. `person`: only somebody can put it right.
pub struct Out { pub why: String, pub person: bool, pub suspended: bool }

pub struct Reddit {
    pub site: Site, pub hand: Hand, pub me: String,
    chrome: Arc<Chrome>, chats: Tab, second: Option<Tab>,
    /// Which room each chat is, and which of them is on the page, where.
    rooms: HashMap<String, String>, open: Option<(String, String)>,
}

async fn is_empty(at: &Element) -> bool { at.eval(WORDS, &[]).await.ok().is_none_or(|v| !py::truthy(&v)) }

impl Reddit {
    pub async fn on(chrome: Arc<Chrome>, site: Site, me: &str) -> Got<Self> { Ok(Reddit { chats: chrome.tab().await?, chrome, site, hand: Hand::default(), me: me.into(), second: None, rooms: HashMap::new(), open: None }) }

    fn me(&self) -> Value { self.me.as_str().into() }
    pub fn knows(&mut self, chat: &str, room: &str) { if !room.is_empty() { self.rooms.insert(chat.into(), room.into()); } }
    /// Which chat is on the page.
    pub fn gone(&self) -> bool { self.chrome.gone() }
    pub fn ended(&self) -> impl Future<Output = ()> + use<> { let c = self.chrome.clone(); async move { c.ended().await } }
    pub fn in_front(&self) -> Option<&str> { self.open.as_ref().map(|o| &*o.0) }

    // ── Its two tabs ───────────────────────────────────────────────────────────────────────────────────────────────────

    /// The chats. The other one is closed first, so that they are in front: a page behind another is told that nobody sees it.
    async fn chats(&mut self) -> Got<Tab> {
        self.rests().await;
        if self.chats.closed() { (self.chats, self.open) = (self.chrome.new_tab().await?, None) }
        Ok(self.chats.clone())
    }
    async fn other(&mut self) -> Got<Tab> {
        if let Some(t) = self.second.as_ref().filter(|t| !t.closed()) { return Ok(t.clone()) }
        let t = self.chrome.new_tab().await?;
        self.second = Some(t.clone());
        Ok(t)
    }
    /// Through with everything but the chats.
    pub async fn rests(&mut self) { if let Some(t) = self.second.take() && !t.closed() { t.close().await } }

    async fn goes(&self, t: &Tab, url: &str) -> Got<()> {
        t.goto(url, secs(45)).await?;
        // Its chats are an app of their own.
        t.there(self.site.sel(if in_chat(url) { "chatRoomList" } else { "appShell" }), secs(20)).await;
        self.hand.rest(400.0, 1000.0).await;
        self.clears(t).await;
        Ok(())
    }
    /// What lies over the page.
    async fn clears(&self, t: &Tab) {
        // On its chats "Accept" is the button of an invitation.
        self.site.presses(t, if in_chat(&t.url().await) { "chatCookies" } else { "cookies" }, &NONE).await;
        let _ = t.eval(GONE, &[self.site.sel("toast")]).await;
        self.site.presses(t, "notNow", &DIALOG.into()).await;
    }

    async fn box_in(&self, t: &Tab, what: &str, wait: u64) -> Got<Element> { t.find(self.site.sel(what), secs(wait)).await.ok_or_else(|| "no box to write in".into()) }

    // ── Who is signed in ───────────────────────────────────────────────────────────────────────────────────────────────

    /// Goes to its front page, and says whether anybody is signed in there.
    pub async fn comes_home(&mut self) -> Got<bool> {
        let t = self.chats().await?;
        self.open = None;
        self.goes(&t, HOME).await?;
        Ok(self.is_in(&t).await)
    }
    async fn is_in(&self, t: &Tab) -> bool { self.site.has(t, "loggedIn").await }
    pub async fn is_asked(&self) -> bool { self.site.checks(&self.chats).await }
    pub async fn shows(&self) { self.chrome.shows(&self.chats).await }
    pub async fn hides(&self) { self.chrome.hides(&self.chats).await }

    /// Signs itself back in, when its session has run out and a password was saved for that. Somebody who adds an account signs in
    /// themselves, in a window.
    pub async fn signs_in(&mut self, password: &str, key: &str, says: &(dyn Fn(&'static str) -> BoxFuture<'static, ()> + Sync), code: &(dyn Fn() -> BoxFuture<'static, String> + Sync)) -> Result<(), Out> {
        let person = |why: &str| Out { why: why.into(), person: true, suspended: false };
        if password.is_empty() { return Err(person("Its session has run out and no password was saved. Sign it in again on Accounts.")) }
        says("signing-in").await;
        let no = |why: String| Out { why, person: false, suspended: false };
        let t = self.chats().await.map_err(no)?;
        self.open = None;
        self.goes(&t, "https://www.reddit.com/login/").await.map_err(no)?;
        if self.is_in(&t).await { return Ok(()) }
        let looks = "Reddit's login page did not look as expected.";
        let (Some(name), Some(pass)) = (t.find(self.site.sel("loginUser"), secs(15)).await, t.find(self.site.sel("loginPassword"), secs(5)).await) else { return Err(person(looks)) };
        for (at, words) in [(&name, &*self.me), (&pass, password)] {
            self.hand.writes(&t, at, words).await.map_err(no)?;
            self.hand.rest(300.0, 700.0).await;
        }
        match t.find(self.site.sel("loginSubmit"), Duration::ZERO).await { Some(b) => self.hand.clicks(&b).await, None => t.press("Enter").await }.map_err(no)?;
        for _ in 0..8 {
            self.hand.rest(900.0, 1600.0).await;
            if self.is_in(&t).await { return Ok(()) }
            if self.site.checks(&t).await { return Err(person("Reddit put up a check only a person can pass.")) }
            if let Some(why) = self.site.complains(&Default::default(), &self.site.said(&t, &["loginError", "blocked"]).await) && why.contains("suspended") { return Err(Out { suspended: true, ..person("Reddit has suspended the account.") }) }
            if let Some(at) = t.find(self.site.sel("otpInput"), secs(1)).await {
                let digits = if key.is_empty() { code().await } else { says("two-factor").await; six_digits(key, clock::secs()).unwrap_or_default() };
                if digits.is_empty() { return Err(person("Reddit asked for a code and there was none to give it.")) }
                self.hand.writes(&t, &at, &digits).await.map_err(no)?;
                t.press("Enter").await.map_err(no)?;
                // Not asked for again before it has been looked at.
                soon!(6000, self.is_in(&t).await || at.eval("(e) => e.isConnected", &[]).await.is_ok_and(|v| v == false) || t.there(self.site.sel("loginError"), Duration::ZERO).await);
                continue
            }
            if let Some(e) = t.find(self.site.sel("loginError"), Duration::ZERO).await {
                let words = e.eval(WORDS, &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default();
                if !words.is_empty() { return Err(person(&words)) }
            }
        }
        Err(person("The sign-in did not finish."))
    }

    /// Whether others don't see what it says. Reddit doesn't lock an account it takes for a bot: what it writes stays there for
    /// itself and for nobody else, and nothing says so. Only somebody who isn't signed in sees the difference. Why it is, when it is.
    pub async fn is_hidden(&self, after: &str) -> Got<Option<&'static str>> {
        let (me, url) = (self.me.clone(), format!("https://www.reddit.com/user/{}/about.json", self.me));
        let t = self.chrome.stranger().await?;
        t.goto(&url, secs(30)).await?;
        let said = t.eval("() => document.body ? document.body.innerText.slice(0, 2000) : ''", &[]).await?;
        let said = said.as_str().unwrap_or("").to_lowercase();
        if ["\"error\": 404", "\"error\":404", "not found", "nobody on reddit goes by"].iter().any(|w| said.contains(w)) { return Ok(Some("Its profile is not there when signed out.")) }
        if !on_reddit(after) { return Ok(None) }
        // It can take a moment to be there for everybody: seen only once, it isn't said.
        for turn in 0..2 {
            if turn > 0 { self.hand.rest(6000.0, 9000.0).await }
            t.goto(after, secs(35)).await?;
            self.hand.rest(1200.0, 2000.0).await;
            // A page without any comment says nothing: Reddit shows strangers a wall at times.
            if t.eval(MINE, &[self.site.sel("comment"), &me.as_str().into()]).await? != false { return Ok(None) }
        }
        Ok(Some("What it just said is not there when signed out."))
    }

    // ── Its chats ──────────────────────────────────────────────────────────────────────────────────────────────────────

    /// The page with its chats, loaded anew when `anew`. Whether they are there.
    pub async fn to_chats(&mut self, anew: bool) -> Got<bool> {
        let t = self.chats().await?;
        if anew || !in_chat(&t.url().await) { self.open = None; self.goes(&t, CHAT).await? }
        if !t.there(self.site.sel("chatRoomList"), secs(8)).await { return Ok(false) }
        // It says so when one of them changes. Every page that is loaded has to be told.
        t.can_call(CALLED).await?;
        Ok(t.eval(WATCH, &[self.site.sel("chatRoomList"), &CALLED.into()]).await? == true)
    }
    /// Until something changes in the list of its chats.
    pub fn changes(&self) -> impl Future<Output = ()> + use<> { let t = self.chats.clone(); async move { t.happens().await; if t.closed() { std::future::pending().await } } }

    /// Its chats as the page lists them, each with the id the app knows it by.
    pub async fn lists(&mut self) -> Got<Vec<Value>> {
        if !self.to_chats(false).await? { return Err("its list of chats is not on the page".into()) }
        let rows = self.site.reads(&self.chats, "readRooms", &NONE).await;
        Ok(self.rows(rows))
    }
    fn rows(&mut self, rows: Value) -> Vec<Value> {
        let Value::Array(rows) = rows else { return vec![] };
        rows.into_iter().filter_map(|mut r| {
            let (room, one) = (py::text_or_empty(&r["room"]), chat_with(r["people"][0].as_str().unwrap_or("")));
            let chat = if py::truthy(&r["group"]) || one.is_empty() { group(&room) } else { one };
            if !is_chat(&chat) { return None }
            self.knows(&chat, &room);
            r["chat"] = chat.into();
            Some(r)
        }).collect()
    }

    /// Has a chat on the page. It stays there, so that one that is open already is only looked at.
    async fn opens(&mut self, chat: &str) -> Got<Tab> {
        if !is_chat(chat) { return Err("not a chat id".into()) }
        let t = self.chats().await?;
        let here = t.url().await;
        if self.open.as_ref().is_some_and(|(c, url)| c == chat && *url == here) && t.there(self.site.sel("chatComposer"), Duration::ZERO).await { return Ok(t) }
        self.open = None;
        if !self.rooms.contains_key(chat) { let _ = self.lists().await; }
        match self.rooms.get(chat) {
            Some(room) => {
                let row = if in_chat(&here) { t.one(ROW, &[&room.as_str().into()]).await } else { None };
                let clicked = match row { Some(r) => self.hand.clicks(&r).await.is_ok() && soon!(4000, t.url().await.contains(&format!("/room/{room}"))), None => false };
                if !clicked { self.goes(&t, &format!("{CHAT}room/{room}")).await? }
            }
            // Somebody it never talked to is opened by their name.
            None if !user_of(chat).is_empty() => self.goes(&t, &format!("{CHAT}user/{}", user_of(chat))).await?,
            None => return Err("no such chat".into()),
        }
        if !t.there(self.site.sel("chatComposer"), secs(10)).await { return Err("the chat would not open".into()) }
        // What was said comes a moment after the box to write in. In a new chat nothing does.
        t.there(self.site.sel("chatMessage"), secs(3)).await;
        self.hand.rest(300.0, 600.0).await;
        self.open = Some((chat.into(), t.url().await));
        Ok(t)
    }

    /// What is said in a chat. `up`: how many screens further back it looks.
    pub async fn reads(&mut self, chat: &str, up: usize) -> Got<Vec<Value>> {
        let t = self.opens(chat).await?;
        if let Some(pane) = t.find(self.site.sel("chatTimeline"), Duration::ZERO).await {
            for _ in 0..up { pane.eval("(e) => e.scrollBy(0, -e.clientHeight * 0.8)", &[]).await?; self.hand.rest(600.0, 1100.0).await }
            pane.eval("(e) => { e.scrollTop = e.scrollHeight; }", &[]).await?;
            if up > 0 { self.hand.rest(400.0, 500.0).await }
        }
        match self.site.reads(&t, "readChat", &self.me()).await { Value::Array(all) => Ok(all), _ => Err("the chat can't be read".into()) }
    }

    pub async fn sends(&mut self, chat: &str, text: &str) -> Got<()> {
        let t = self.opens(chat).await?;
        let at = self.box_in(&t, "chatComposer", 8).await?;
        let before = self.site.said(&t, &["blocked"]).await;
        self.hand.writes(&t, &at, text).await?;
        self.hand.rest(200.0, 500.0).await;
        // A box that is gone was sent from as well: some chats draw a new one.
        t.press("Enter").await?;
        let mut gone = soon!(1500, is_empty(&at).await);
        if !gone && let Some(b) = self.site.beside(&at, "chatSend").await { let _ = self.hand.clicks(&b).await; gone = soon!(2000, is_empty(&at).await) }
        self.hand.rest(300.0, 500.0).await;
        if let Some(why) = self.site.complains(&before, &self.site.said(&t, &["blocked"]).await) { if !gone { let _ = at.empties().await; } return Err(why.into()) }
        if gone { return Ok(()) }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }

    pub async fn sends_picture(&mut self, chat: &str, file: &Path) -> Got<()> {
        let t = self.opens(chat).await?;
        let at = t.find(self.site.sel("chatFile"), secs(5)).await.ok_or("nowhere to put a picture")?;
        let before = self.site.said(&t, &["blocked"]).await;
        at.picks(&[file]).await?;
        self.hand.rest(1500.0, 3000.0).await;
        if let Some(b) = t.find(self.site.sel("chatSend"), Duration::ZERO).await { let _ = self.hand.clicks(&b).await; }
        self.hand.rest(1000.0, 1500.0).await;
        self.site.complains(&before, &self.site.said(&t, &["blocked"]).await).map_or(Ok(()), |why| Err(why.into()))
    }

    /// `n`: which one of those on the page.
    pub async fn reacts(&mut self, chat: &str, n: i64, emoji: &str) -> Got<()> {
        let t = self.opens(chat).await?;
        let row = t.one(NTH, &[self.site.sel("chatMessage"), &n.into()]).await.ok_or("that message is not on the page")?;
        // The button is there once the mouse is.
        row.hover().await?;
        self.hand.rest(200.0, 400.0).await;
        let b = self.site.under(&row, "chatReact").await.ok_or("no way to react to that")?;
        self.hand.clicks(&b).await?;
        let words: String = emoji.chars().flat_map(|c| (c.is_ascii() && !c.is_ascii_alphanumeric()).then_some('\\').into_iter().chain([c])).collect();
        if soon!(1500, self.site.presses_called(&t, &format!("^{words}$").into(), &"".into(), &"[role='option'], button".into()).await) { Ok(()) } else { Err("that reaction was not offered".into()) }
    }

    /// Who would like to chat.
    pub async fn invites(&mut self) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{CHAT}invites")).await?;
        t.there(self.site.sel("chatRoom"), secs(4)).await;
        let rows = self.site.reads(&t, "readRooms", &NONE).await;
        Ok(rows.as_array().cloned().unwrap_or_default())
    }
    pub async fn answers_invite(&mut self, room: &str, yes: bool) -> Got<()> {
        let t = self.other().await?;
        self.goes(&t, &format!("{CHAT}room/{room}")).await?;
        if !soon!(4000, self.site.presses(&t, if yes { "accept" } else { "ignore" }, &NONE).await) { return Err(if yes { "nothing to accept" } else { "Reddit offered no way to turn it down" }.into()) }
        self.hand.rest(800.0, 1200.0).await;
        Ok(())
    }

    // ── What is said in public ─────────────────────────────────────────────────────────────────────────────────────────

    /// What people said to it: under what it wrote, or with its name.
    pub async fn inbox(&mut self, steps: usize) -> Got<Vec<Value>> { self.list("https://www.reddit.com/notifications/", "readInbox", "notification", steps, 40).await }

    async fn list(&mut self, url: &str, what: &str, rows: &str, steps: usize, most: usize) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(self.site.sel(rows), secs(4)).await;
        Ok(self.site.reads_down(&self.hand, &t, what, &self.me(), steps, most).await)
    }
    /// The newest in a subreddit, or what somebody posted.
    pub async fn newest_in(&mut self, sub: &str) -> Got<Vec<Value>> { self.list(&format!("https://www.reddit.com/r/{sub}/new/"), "readPosts", "post", 1, 20).await }
    pub async fn posts_of(&mut self, who: &str, n: usize) -> Got<Vec<Value>> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not a username")?;
        let steps = usize::from(who == self.me);
        self.list(&format!("https://www.reddit.com/user/{who}/submitted/"), "readPosts", "post", steps, n.max(3)).await
    }

    /// A post, and what is said under it.
    pub async fn thread(&mut self, url: &str) -> Got<(Value, Vec<Value>)> {
        if !on_reddit(url) { return Err("that is not on Reddit".into()) }
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(self.site.sel("post"), secs(5)).await;
        let post = self.site.reads(&t, "readPosts", &self.me()).await[0].take();
        if post.is_null() { return Err("nothing there to read".into()) }
        let all = self.site.reads_down(&self.hand, &t, "readComments", &self.me(), 2, 60).await;
        Ok((post, all))
    }

    /// Under a post, or under a comment when the link is one's: an answer in its inbox, a mention and a comment of its own are all one thing.
    pub async fn replies(&mut self, url: &str, text: &str) -> Got<()> {
        if !on_reddit(url) { return Err("that is not on Reddit".into()) }
        let t = self.other().await?;
        self.goes(&t, url).await?;
        let before = self.site.said(&t, OF_A_POST).await;
        if let Some(why) = self.site.complains(&Default::default(), &before) { return Err(why.into()) }
        let under = comment_in(url);
        if !under.is_empty() {
            t.there(self.site.sel("comment"), secs(8)).await;
            self.site.presses_on(&t, &self.site.sel("comment")[0], &format!("t1_{under}"), "commentReply").await.map_err(|_| "that comment can't be answered any more")?;
            self.hand.rest(600.0, 1200.0).await;
        }
        let at = if under.is_empty() { self.box_in(&t, "composer", 10).await? } else {
            let own = format!("t1_{under}").into();
            let end = Instant::now() + secs(5);
            loop {
                if let Some(at) = self.site.finds(&t, "boxUnder", &[&self.site.sel("comment")[0], &own, self.site.sel("composer")]).await { break at }
                if Instant::now() > end { return Err("no box to write in".into()) }
                sleep(Duration::from_millis(200)).await;
            }
        };
        self.hand.writes(&t, &at, text).await?;
        self.hand.rest(400.0, 1000.0).await;
        self.submits(&t, &at, "composerSubmit", &before, (1500.0, 2500.0)).await
    }
    /// The button beside what was written. What is written is taken out again when it doesn't go.
    async fn submits(&self, t: &Tab, at: &Element, what: &str, before: &super::Said, wait: (f64, f64)) -> Got<()> {
        let button = self.site.beside(at, what).await;
        let why = match &button {
            None => "no way to send it",
            Some(b) if !soon!(3000, b.eval(OFF, &[]).await.is_ok_and(|v| v == false)) => "the button never woke up",
            Some(b) => {
                self.hand.clicks(b).await?;
                self.hand.rest(wait.0, wait.1).await;
                return self.site.complains(before, &self.site.said(t, OF_A_POST).await).map_or(Ok(()), |why| Err(why.into()))
            }
        };
        let _ = at.empties().await;
        Err(why.into())
    }

    /// Where it is, once it is up.
    pub async fn posts(&mut self, p: &Post) -> Got<String> {
        let t = self.other().await?;
        self.goes(&t, &if p.to.is_empty() { "https://www.reddit.com/submit/?type=TEXT".into() } else { format!("https://www.reddit.com/r/{}/submit/", p.to) }).await?;
        let before = self.site.said(&t, OF_A_POST).await;
        if let Some(why) = self.site.complains(&Default::default(), &before) { return Err(why.into()) }
        let title = t.find(self.site.sel("postTitleBox"), secs(10)).await.ok_or("no title box")?;
        self.hand.writes(&t, &title, py::cut(&p.title, 300)).await?;
        let more = if p.link.is_empty() { ("postBodyBox", &p.text) } else { ("postLinkBox", &p.link) };
        if !more.1.is_empty() { let at = self.box_in(&t, more.0, 5).await?; self.hand.writes(&t, &at, more.1).await? }
        if !p.picture.is_empty() {
            t.find(self.site.sel("postFile"), secs(3)).await.ok_or("nowhere to put a picture")?.picks(&[Path::new(&p.picture)]).await?;
            self.hand.rest(2500.0, 4500.0).await;
        }
        // Many subreddits take no post without one.
        if p.flair && !p.to.is_empty() { self.flair(&t).await }
        if p.dry { return Ok(String::new()) }
        let at = t.url().await;
        self.submits(&t, &title, "postSubmit", &before, (1000.0, 1500.0)).await?;
        // A picture is still going up.
        soon!(if p.picture.is_empty() { 8000 } else { 60000 }, t.url().await != at);
        if let Some(why) = self.site.complains(&before, &self.site.said(&t, OF_A_POST).await) { return Err(why.into()) }
        let now = t.url().await;
        if now == at { Err("Reddit did not take it".into()) } else { Ok(now) }
    }
    async fn flair(&self, t: &Tab) {
        let Some(b) = t.find(self.site.sel("flairButton"), Duration::ZERO).await else { return };
        if self.hand.clicks(&b).await.is_err() { return }
        let Some(one) = t.find(self.site.sel("flairOption"), secs(2)).await else { let _ = t.press("Escape").await; return };
        let _ = self.hand.clicks(&one).await;
        self.hand.rest(400.0, 600.0).await;
        if let Some(b) = t.find(self.site.sel("flairApply"), Duration::ZERO).await { let _ = self.hand.clicks(&b).await; }
        self.hand.rest(600.0, 800.0).await;
    }

    /// upvote, downvote or save.
    pub async fn presses(&mut self, url: &str, which: &str) -> Got<()> {
        let what = match which { "upvote" => "upvote", "downvote" => "downvote", "save" => "saveItem", _ => return Err(format!("nothing called {which}")) };
        if !on_reddit(url) { return Err("that is not on Reddit".into()) }
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(self.site.sel("post"), secs(5)).await;
        let before = self.site.said(&t, OF_A_POST).await;
        self.site.presses_on(&t, &self.site.sel("post")[0], &format!("t3_{}", post_in(url)), what).await?;
        self.hand.rest(700.0, 1300.0).await;
        self.site.complains(&before, &self.site.said(&t, OF_A_POST).await).map_or(Ok(()), |why| Err(why.into()))
    }

    /// Whether it wasn't in it already.
    pub async fn joins(&mut self, sub: &str) -> Got<bool> { self.takes_part(&format!("https://www.reddit.com/r/{sub}/"), "joinButton", &["joined", "leave"], "no way to join it").await }
    pub async fn follows(&mut self, who: &str) -> Got<bool> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not a username")?;
        self.takes_part(&format!("https://www.reddit.com/user/{who}/"), "followButton", &["following", "unfollow"], "no way to follow them").await
    }
    async fn takes_part(&mut self, url: &str, what: &str, done: &[&str], no: &str) -> Got<bool> {
        let t = self.other().await?;
        self.goes(&t, url).await?;
        let b = t.find(self.site.sel(what), secs(4)).await.ok_or(no)?;
        // What it says, or what it is called when it only has a picture.
        let words = b.eval(r#"(e) => `${e.textContent || ""} ${e.getAttribute("aria-label") || ""}`.toLowerCase()"#, &[]).await?;
        if done.iter().any(|w| words.as_str().unwrap_or("").contains(w)) { return Ok(false) }
        let before = self.site.said(&t, OF_A_POST).await;
        self.hand.clicks(&b).await?;
        self.hand.rest(1000.0, 1500.0).await;
        self.site.complains(&before, &self.site.said(&t, OF_A_POST).await).map_or(Ok(true), |why| Err(why.into()))
    }

    /// What somebody's page says of them.
    pub async fn profile(&mut self, who: &str) -> Got<Value> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not a username")?;
        let t = self.other().await?;
        self.goes(&t, &format!("https://www.reddit.com/user/{who}/")).await?;
        t.there(self.site.sel("profileAvatar"), secs(4)).await;
        Some(self.site.reads(&t, "profile", &who.into()).await).filter(Value::is_object).ok_or_else(|| "its page can't be read".into())
    }

    /// A file of Reddit's: a picture somebody sent, or what somebody looks like. From wherever it is open.
    pub async fn fetches(&self, url: &str) -> Got<(Vec<u8>, String)> { self.site.fetches(self.second.as_ref().filter(|t| !t.closed()).unwrap_or(&self.chats), url).await }

    /// What should be on the page that is open, by name: what isn't there any more has been changed by Reddit.
    pub async fn is_as_ever(&self) -> Vec<(&'static str, bool)> {
        let here = self.chats.url().await;
        let (what, name) = if in_chat(&here) { ("chatRoomList", "the list of chats") } else if here.contains("reddit.com/") { ("appShell", "the page itself") } else { return vec![] };
        vec![(name, self.chats.there(self.site.sel(what), secs(2)).await)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn its_names_and_links() {
        for (given, is) in [("u/Max_M", "max_m"), ("https://www.reddit.com/user/Max-M/comments/", "max-m"), ("@eve", "eve"), ("/u/eve/", "eve"), ("settings", ""), ("no", ""), ("a b c", ""), ("", ""), ("é_ve", "")] { assert_eq!(user(given), is, "{given}") }
        assert_eq!((chat_with("Max"), &*group("!aB-1:reddit.com"), &*group("!:x")), ("rd_max".into(), "rdg_aB-1", ""));
        for id in ["rd_max", "rd_g_tom", "rdg_aB-1"] { assert!(is_chat(id), "{id}") }
        for id in ["rd_ab", "rd_Max", "rdg_a", "x_max", "rd_", "rd_a b c"] { assert!(!is_chat(id), "{id}") }
        assert_eq!((user_of("rd_max"), user_of("rdg_aB")), ("max", ""));
        let url = "https://www.reddit.com/r/Soup/comments/1AB2cd/hot_soup/KK1/";
        assert_eq!((&*post_in(url), &*comment_in(url), &*sub_in(url), &*post_in("https://redd.it/1ab"), &*comment_in("https://www.reddit.com/r/soup/comments/1ab/soup/")), ("1ab2cd", "kk1", "soup", "1ab", ""));
        for no in ["http://www.reddit.com/", "https://reddit.com.evil.example/", "https://evil.example/reddit.com/", "javascript:alert(1)", ""] { assert!(!on_reddit(no), "{no}") }
        assert!(on_reddit(url) && on_reddit("https://old.reddit.com/") && in_chat("https://www.reddit.com/chat/room/x"));
    }
}
