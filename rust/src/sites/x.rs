//! X, as a person uses it in a browser (app/platforms/snapchat/xbot.js): its messages, what people say to it in public, its own
//! posts, and the likes, reposts and follows it does there. What to do and when is the bridge's (bridge/x.rs).
use super::{part, seat::{Code, Login, Out, Says, Seat, Social, WORDS, is_at, secs}, six_digits};
use crate::{chrome::{Element, Got, Tab}, clock, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::HashMap, ops::{Deref, DerefMut}, path::Path, sync::LazyLock, time::Duration};
use tokio::time::{Instant, sleep};

pub static TABLE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("x.json")).expect("the tables"));

const CHAT: &str = "https://x.com/messages";
const NONE: Value = Value::Null;
const DIALOG: &str = "div[role='dialog'] div[role='button'], div[role='dialog'] button";
/// Where it says what is wrong.
const SAYS: &[&str] = &["toast", "errorDetail"];

// ── What its links and names say ────────────────────────────────────────────────────────────────────────────────────────

re! {
    USER_IN = r"^(?:https?://)?(?:www\.|mobile\.)?(?:x|twitter)\.com/([a-z0-9_]{1,15})/?(?:\?.*)?$";
    POST_IN = r"/status/(\d{5,25})";
    CHAT_IN = r"/messages/([0-9-]{4,45})";
}

/// X's own pages, which are never somebody's name.
const PAGES: &[&str] = &["home", "explore", "notifications", "messages", "i", "settings", "compose", "intent", "search", "hashtag", "login", "logout", "signup", "about", "tos", "privacy", "download", "jobs", "status", "share", "account", "topics", "lists", "bookmarks", "communities", "premium", "following", "followers", "verified_followers", "personalization"];

/// A handle as its id has it, however it was written. Nothing when X gives no such name.
pub fn user(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let n = part(&USER_IN, &name).unwrap_or(name);
    let n = n.strip_prefix('@').unwrap_or(&n);
    if (1..=15).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_')) && !PAGES.contains(&n) { n.into() } else { String::new() }
}
/// The id of the chat with somebody.
pub fn chat_with(name: &str) -> String { Some(user(name)).filter(|n| !n.is_empty()).map(|n| format!("x_{n}")).unwrap_or_default() }
/// Of a group: the number of its conversation.
fn group(conversation: &str) -> String {
    let id: String = conversation.chars().filter(|c| c.is_ascii_digit() || *c == '-').collect();
    if (4..=41).contains(&id.len()) && !id.starts_with('-') { format!("xg_{}", id.replace('-', "")) } else { String::new() }
}
/// Who a chat is with. "" for a group.
pub fn user_of(chat: &str) -> &str { chat.strip_prefix("x_").unwrap_or("") }
pub fn is_chat(id: &str) -> bool {
    id.strip_prefix("xg_").is_some_and(|n| (4..=30).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
        || id.strip_prefix("x_").is_some_and(|n| (1..=15).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_')))
}
pub fn post_in(url: &str) -> String { part(&POST_IN, url).unwrap_or_default() }
/// A link of X's, and no other: what it is asked to open comes from messages too.
fn on_x(url: &str) -> bool { is_at(url, &["x.com", "twitter.com"]) }
fn in_chats(url: &str) -> bool { on_x(url) && url.contains(".com/messages") }

// ── What is done on a page that no table has ────────────────────────────────────────────────────────────────────────────

/// The chat in the list, to click on it as a person does.
const ROW: &str = r#"(id) => [...document.querySelectorAll('a[href*="/messages/"]')].find((a) => (a.getAttribute("href").match(/\/messages\/([0-9-]+)/) || [])[1] === id && a.getBoundingClientRect().width > 0) || null"#;
/// What is open of a chat scrolls by itself, or the page does. `by`: so many screens of it, and the end of it for 0. Whether that is the
/// top of it, and nothing when all of it can be seen.
const SCROLLS: &str = r#"(all, by) => {
  let pane = document.scrollingElement || document.documentElement;
  for (const q of all) { const e = document.querySelector(q); if (e && e.scrollHeight > e.clientHeight) { pane = e; break; } }
  if (by) pane.scrollBy(0, pane.clientHeight * by); else pane.scrollTop = pane.scrollHeight;
  return pane.scrollHeight <= pane.clientHeight + 1 ? null : pane.scrollTop <= 0;
}"#;
/// One of the emoji it offers.
const EMOJI: &str = r#"(all, want) => {
  for (const q of all) for (const e of document.querySelectorAll(q)) if (`${e.getAttribute("aria-label") || ""} ${e.textContent || ""}`.includes(want)) return e;
  return null;
}"#;

/// A post of its own. `more`: those that go under it, as one thread.
#[derive(Default)]
pub struct Post { pub text: String, pub pictures: Vec<String>, pub more: Vec<String> }

pub struct X {
    seat: Seat,
    /// Which conversation each chat is.
    rooms: HashMap<String, String>,
}
impl Deref for X { type Target = Seat; fn deref(&self) -> &Seat { &self.seat } }
impl DerefMut for X { fn deref_mut(&mut self) -> &mut Seat { &mut self.seat } }

impl X {
    async fn goes(&self, t: &Tab, url: &str) -> Got<()> {
        t.goto(url, secs(45)).await?;
        // It never stops loading: it is there when its own frame is. Without anybody signed in there is another, and none when it is shut.
        let all = self.any(&["primary", "loggedOut", "loginUser"]);
        soon!(20_000, t.there(&all, Duration::ZERO).await || self.is_shut(t).await.is_some());
        self.hand.rest(400.0, 1000.0).await;
        // What lies over the page.
        self.site.presses(t, "cookies", &NONE).await;
        self.takes_off(t, "toast").await;
        self.site.presses(t, "notNow", &DIALOG.into()).await;
        Ok(())
    }
    /// Where any of these are.
    fn any(&self, what: &[&str]) -> Value { what.iter().flat_map(|w| self.site.sel(w).as_array().into_iter().flatten().cloned()).collect() }

    // ── Who is signed in ───────────────────────────────────────────────────────────────────────────────────────────────

    async fn is_in(&self, t: &Tab) -> bool { !t.url().await.contains("/i/flow/") && self.site.has(t, "loggedIn").await && !self.site.has(t, "loggedOut").await }
    /// Why nobody can sign in to it.
    async fn is_shut(&self, t: &Tab) -> Option<&'static str> {
        let words = t.eval("() => document.body ? document.body.innerText.slice(0, 20000).toLowerCase() : ''", &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default();
        let says = |all: &[&str]| all.iter().any(|w| words.contains(w));
        if t.url().await.contains("/account/access") || says(&["your account has been locked", "temporarily limited"]) { Some("X has locked this account. Unlock it on x.com, then start it again.") }
        else if says(&["account is suspended", "account has been suspended"]) { Some("X has suspended this account.") } else { None }
    }
    async fn words(&self, t: &Tab, what: &str) -> String {
        match t.find(self.site.sel(what), Duration::ZERO).await { Some(e) => e.eval(WORDS, &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default(), None => String::new() }
    }
    /// Writes in a step of signing in, and goes on to the next one.
    async fn goes_on(&self, t: &Tab, at: &Element, words: &str) -> Got<()> {
        self.hand.writes(t, at, words).await?;
        self.hand.rest(300.0, 700.0).await;
        let clicked = match t.find(self.site.sel("loginNext"), Duration::ZERO).await { Some(b) => self.hand.clicks(&b).await.is_ok(), None => self.site.presses(t, "next", &NONE).await || self.site.presses(t, "logIn", &NONE).await };
        if !clicked { t.press("Enter").await? }
        // Not looked at again before it has been.
        soon!(6000, at.eval("(e) => e.isConnected", &[]).await.ok().is_none_or(|v| v == false) || !self.words(t, "loginError").await.is_empty() || self.is_in(t).await);
        Ok(())
    }

    // ── Its chats ──────────────────────────────────────────────────────────────────────────────────────────────────────

    /// The chats on the page now, each with the id the app knows it by.
    async fn rows(&mut self, t: &Tab, steps: usize) -> Vec<Value> {
        // What is new is at the top, and rows that were scrolled past are off the page.
        let rows = self.site.reads_down(&self.hand, t, "readConversations", &NONE, steps, 40).await;
        if steps > 0 { let _ = t.eval("() => window.scrollTo(0, 0)", &[]).await; }
        rows.into_iter().filter_map(|mut r| {
            let (room, one) = (py::text_or_empty(&r["conversation"]), if py::truthy(&r["group"]) || !r["handles"][1].is_null() { String::new() } else { chat_with(r["handles"][0].as_str().unwrap_or("")) });
            let chat = if one.is_empty() { group(&room) } else { one };
            if !is_chat(&chat) { return None }
            if !room.is_empty() { self.rooms.insert(chat.clone(), room.clone()); }
            (r["chat"], r["room"]) = (chat.into(), room.into());
            Some(r)
        }).collect()
    }

    /// Has a chat on the page. It stays there, so that one that is open already is only looked at.
    async fn opens(&mut self, chat: &str) -> Got<Tab> {
        if !is_chat(chat) { return Err("not a chat id".into()) }
        let t = self.chats().await?;
        let here = t.url().await;
        if self.open.as_ref().is_some_and(|(c, url)| c == chat && *url == here) && t.there(self.site.sel("dmComposer"), Duration::ZERO).await { return Ok(t) }
        self.open = None;
        if !self.rooms.contains_key(chat) { self.to_chats(false).await?; self.rows(&t, 3).await; }
        let room = self.rooms.get(chat).cloned().or_else(|| chat.strip_prefix("xg_").map(String::from));
        match room {
            Some(room) => {
                let clicked = match t.one(ROW, &[&room.as_str().into()]).await { Some(r) => self.hand.clicks(&r).await.is_ok() && soon!(4000, t.url().await.contains(&format!("/messages/{room}"))), None => false };
                if !clicked { self.goes(&t, &format!("{CHAT}/{room}")).await? }
            }
            // Somebody it never talked to is written to from their page.
            None => {
                self.goes(&t, &format!("https://x.com/{}", user_of(chat))).await?;
                let b = t.find(self.site.sel("dmFromProfile"), secs(6)).await.ok_or("X does not let this account message them")?;
                self.hand.clicks(&b).await?;
                if !soon!(8000, in_chats(&t.url().await)) { return Err("the chat would not open".into()) }
                if let Some(room) = part(&CHAT_IN, &t.url().await) { self.rooms.insert(chat.into(), room); }
            }
        }
        if !t.there(self.site.sel("dmComposer"), secs(12)).await { return Err("the chat would not open".into()) }
        // What was said comes a moment after the box to write in. In a new chat nothing does.
        t.there(self.site.sel("messageEntry"), secs(3)).await;
        self.hand.rest(300.0, 600.0).await;
        self.open = Some((chat.into(), t.url().await));
        Ok(t)
    }
    async fn scrolls(&self, t: &Tab, by: f64) -> Option<bool> { t.eval(SCROLLS, &[self.site.sel("dmScroller"), &by.into()]).await.ok()?.as_bool() }

    /// Who would like to write to it.
    pub async fn requests(&mut self) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{CHAT}/requests")).await?;
        t.there(&self.any(&["conversation", "emptyState"]), secs(4)).await;
        Ok(self.site.reads_down(&self.hand, &t, "readConversations", &NONE, 1, 20).await)
    }
    pub async fn answers_request(&mut self, room: &str, yes: bool) -> Got<()> {
        if part(&CHAT_IN, &format!("/messages/{room}")).as_deref() != Some(room) { return Err("that request is not there any more".into()) }
        let t = self.other().await?;
        self.goes(&t, &format!("{CHAT}/{room}")).await?;
        if !soon!(4000, self.site.presses(&t, if yes { "accept" } else { "leave" }, &NONE).await) { return Err("X offered no way to answer it".into()) }
        self.hand.rest(600.0, 1000.0).await;
        // To throw one away it asks once more.
        if !yes && let Some(b) = t.find(self.site.sel("confirm"), secs(1)).await { self.hand.clicks(&b).await?; self.hand.rest(600.0, 900.0).await }
        Ok(())
    }

    // ── What is said in public ─────────────────────────────────────────────────────────────────────────────────────────

    async fn list(&mut self, url: &str, what: &str, rows: &str, steps: usize, most: usize) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(&self.any(&[rows, "emptyState"]), secs(5)).await;
        Ok(self.site.reads_down(&self.hand, &t, what, &self.me(), steps, most).await)
    }
    /// What people said with its name in it.
    pub async fn mentions(&mut self, steps: usize) -> Got<Vec<Value>> {
        let mut all = self.list("https://x.com/notifications/mentions", "readTweets", "tweet", steps, 40).await?;
        all.retain(|t| !py::truthy(&t["mine"]) && py::truthy(&t["text"]));
        Ok(all)
    }
    /// A post, and what is said under it.
    pub async fn thread(&mut self, url: &str, steps: usize) -> Got<Vec<Value>> {
        if !on_x(url) { return Err("that is not on X".into()) }
        self.list(url, "readTweets", "tweet", steps, 40).await
    }
    /// What somebody posted, the newest first. What they said under others is left out.
    pub async fn posts_of(&mut self, who: &str, n: usize) -> Got<Vec<Value>> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not an X handle")?;
        let mut all = self.list(&format!("https://x.com/{who}"), "readTweets", "tweet", usize::from(n > 3), n.max(5)).await?;
        all.retain(|t| t["handle"] == *who && !py::truthy(&t["reply"]));
        // One that is pinned stands above those that are newer.
        all.sort_by_key(|t| std::cmp::Reverse(py::int(&t["at"]).unwrap_or(0)));
        all.truncate(n);
        Ok(all)
    }

    /// A button of that post, and of no other on its page.
    async fn button(&self, t: &Tab, url: &str, what: &str) -> Option<Element> { self.site.finds(t, "buttonOf", &[self.site.sel("tweet"), &post_in(url).into(), self.site.sel(what)]).await }

    /// The box that came up over the page, and not one that is in it.
    async fn composer(&self, t: &Tab) -> Got<Element> {
        let all = self.site.sel("composer");
        let over: Value = all.as_array().into_iter().flatten().filter_map(|q| Some(format!("div[role='dialog'] {}", q.as_str()?))).collect();
        match t.find(&over, secs(5)).await { Some(at) => Ok(at), None => t.find(all, secs(5)).await.ok_or_else(|| "no box to write in".into()) }
    }
    /// What is written goes up, and the box with it.
    async fn puts_up(&self, t: &Tab, at: &Element, before: &super::Said, patience: u64) -> Got<()> {
        self.submits(t, at, "postButton", before, SAYS, patience).await?;
        if soon!(patience.max(8000), is_through(at).await) { return self.minds(t, before, SAYS).await }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }

    /// Under a post.
    pub async fn replies(&mut self, url: &str, text: &str) -> Got<()> {
        if !on_x(url) || post_in(url).is_empty() { return Err("that is not on X".into()) }
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(self.site.sel("tweet"), secs(5)).await;
        let before = self.site.said(&t, SAYS).await;
        let b = self.button(&t, url, "reply").await.ok_or("that post is not on X any more")?;
        self.hand.clicks(&b).await?;
        self.hand.rest(600.0, 1200.0).await;
        let at = self.composer(&t).await?;
        self.hand.writes(&t, &at, text).await?;
        self.hand.rest(400.0, 1000.0).await;
        self.puts_up(&t, &at, &before, 3000).await
    }

    /// Where it is, once it is up, as far as its own page says.
    pub async fn posts(&mut self, p: &Post) -> Got<String> {
        let t = self.other().await?;
        self.goes(&t, "https://x.com/compose/post").await?;
        let mut at = match self.composer(&t).await {
            Ok(at) => at,
            Err(why) => {
                self.goes(&t, "https://x.com/home").await?;
                self.hand.clicks(&t.find(self.site.sel("composerOpen"), secs(5)).await.ok_or(why)?).await?;
                self.composer(&t).await?
            }
        };
        let before = self.site.said(&t, SAYS).await;
        self.hand.writes(&t, &at, &p.text).await?;
        for f in p.pictures.iter().take(4) {
            // The one of this box: there is another on the page behind it.
            self.site.beside(&at, "composerFile").await.ok_or("nowhere to put a picture")?.picks(&[Path::new(f)]).await?;
            self.hand.rest(1500.0, 3000.0).await;
        }
        // Every box of a thread, the last one of them.
        let boxes = json!([self.site.sel("composer").as_array().and_then(|a| a.last())]);
        for more in p.more.iter().take(9) {
            let Some(add) = self.site.beside(&at, "addToThread").await else { break };
            self.hand.clicks(&add).await?;
            self.hand.rest(500.0, 900.0).await;
            at = t.one(super::seat::NTH, &[&boxes, &(-1).into()]).await.ok_or("no box to write in")?;
            self.hand.writes(&t, &at, more).await?;
        }
        self.hand.rest(300.0, 800.0).await;
        self.puts_up(&t, &at, &before, if p.pictures.is_empty() { 3000 } else { 60_000 }).await?;
        let (me, words) = (self.me.clone(), py::one_spaced(&p.text));
        let all = self.posts_of(&me, 3).await.unwrap_or_default();
        let begin = py::cut(&words, 40);
        Ok(all.iter().find(|t| py::one_spaced(&py::text_or_empty(&t["text"])).starts_with(begin)).or(all.first()).map(|t| py::text_or_empty(&t["url"])).unwrap_or_default())
    }

    /// like, unlike, repost or unrepost. Whether that is new. `looks`: for how long it looks at the post first.
    pub async fn presses(&mut self, url: &str, which: &str, looks: (f64, f64)) -> Got<bool> {
        let (done, sure, words) = match which { "like" => ("unlike", "", ""), "unlike" => ("like", "", ""), "repost" => ("unrepost", "repostConfirm", "repost"), "unrepost" => ("repost", "unrepostConfirm", "undoRepost"), _ => return Err(format!("nothing called {which}")) };
        if !on_x(url) || post_in(url).is_empty() { return Err("that is not on X".into()) }
        let t = self.other().await?;
        self.goes(&t, url).await?;
        t.there(self.site.sel("tweet"), secs(5)).await;
        let before = self.site.said(&t, SAYS).await;
        let Some(b) = self.button(&t, url, which).await else { return if self.button(&t, url, done).await.is_some() { Ok(false) } else { Err("that post is not on X any more".into()) } };
        self.hand.rest(looks.0, looks.1).await;
        self.hand.clicks(&b).await?;
        self.hand.rest(400.0, 800.0).await;
        // A repost asks once more, in a little menu.
        if !sure.is_empty() { match t.find(self.site.sel(sure), secs(2)).await { Some(b) => self.hand.clicks(&b).await?, None => { self.site.presses(&t, words, &NONE).await; } } }
        let did = soon!(3000, self.button(&t, url, done).await.is_some());
        self.hand.rest(400.0, 600.0).await;
        self.minds(&t, &before, SAYS).await?;
        if did { Ok(true) } else { Err("X did not take it".into()) }
    }

    /// Whether it wasn't following them already.
    pub async fn follows(&mut self, who: &str) -> Got<bool> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not an X handle")?;
        let t = self.other().await?;
        self.goes(&t, &format!("https://x.com/{who}")).await?;
        t.there(&self.any(&["follow", "unfollow"]), secs(4)).await;
        let name = Value::from(who);
        let (here, of) = (self.site.sel("primary"), |what: &str| self.site.sel(what));
        if self.site.finds(&t, "followOf", &[here, of("unfollow"), &name]).await.is_some() { return Ok(false) }
        let b = self.site.finds(&t, "followOf", &[here, of("follow"), &name]).await.ok_or("X offered no way to follow them")?;
        let before = self.site.said(&t, SAYS).await;
        self.hand.clicks(&b).await?;
        self.hand.rest(900.0, 1500.0).await;
        self.minds(&t, &before, SAYS).await.map(|()| true)
    }
    /// Who follows it, the newest first.
    pub async fn followers(&mut self) -> Got<Vec<Value>> { let url = format!("https://x.com/{}/followers", self.me); self.list(&url, "readUserCells", "userCell", 1, 20).await }

    /// What its own page says of it, and how many posts there are to see on it.
    pub async fn profile(&mut self) -> Got<(Value, usize)> {
        let t = self.other().await?;
        self.goes(&t, &format!("https://x.com/{}", self.me)).await?;
        t.there(&self.any(&["tweet", "emptyState"]), secs(4)).await;
        let p = self.site.reads(&t, "profile", &NONE).await;
        if !py::truthy(&p["name"]) { return Err("it did not load".into()) }
        Ok((p, self.site.reads(&t, "readTweets", &self.me()).await.as_array().map_or(0, Vec::len)))
    }
}

/// Gone, or with nothing in it any more.
async fn is_through(at: &Element) -> bool { at.eval(r#"(e) => !e.isConnected || !(e.innerText || "").trim()"#, &[]).await.ok().is_none_or(|v| v == true) }

/// What was read further up, put before what there is: the end of the one is the beginning of the other. Whether there was more.
pub(super) fn joins(above: Vec<Value>, all: &mut Vec<Value>) -> bool {
    let same = |a: &Value, b: &Value| ["mine", "text", "kind"].iter().all(|k| a[k] == b[k]);
    let n = (1..=above.len().min(all.len())).rev().find(|k| above[above.len() - k..].iter().zip(&all[..*k]).all(|(a, b)| same(a, b))).unwrap_or(0);
    let more = above.len() - n;
    // Where it is on the page is only so for what is on it at the end.
    all.splice(0..0, above.into_iter().take(more).map(|mut m| { m["idx"] = NONE; m }));
    more > 0
}

impl Social for X {
    fn sits(at: Seat) -> Self { X { seat: at, rooms: HashMap::new() } }
    const BEGIN: &'static str = "x";
    const AT: &'static str = "@";
    fn is_chat(id: &str) -> bool { is_chat(id) }
    fn user_of(chat: &str) -> String { user_of(chat).into() }
    fn is_its(url: &str) -> bool { is_at(url, &["twimg.com"]) }

    async fn comes_home(&mut self) -> Got<bool> {
        let t = self.chats().await?;
        self.open = None;
        self.goes(&t, CHAT).await?;
        Ok(self.is_in(&t).await)
    }

    /// X locks an account that signs in over and over, and then it takes a person and a phone: nothing is tried twice here.
    async fn signs_in(&mut self, with: &Login, says: &Says, code: &Code) -> Result<(), Out> {
        let t = self.chats().await?;
        self.open = None;
        if let Some(why) = self.is_shut(&t).await { return Err(Out::person(why)) }
        if with.password.is_empty() { return Err(Out::person("Its session has run out and no password was saved. Sign it in again on Accounts.")) }
        says("signing-in").await;
        self.goes(&t, "https://x.com/i/flow/login").await?;
        let Some(name) = t.find(self.site.sel("loginUser"), secs(20)).await else { return if self.is_in(&t).await { Ok(()) } else { Err(Out::person("X's login page did not look as expected.")) } };
        let me = self.me.clone();
        self.goes_on(&t, &name, &me).await?;
        let (mut password, mut email, mut digits) = (false, false, 0);
        for _ in 0..8 {
            self.hand.rest(900.0, 1600.0).await;
            if self.is_in(&t).await { return Ok(()) }
            if let Some(why) = self.is_shut(&t).await { return Err(Out::person(why)) }
            if self.is_asked().await { if self.is_helped(says).await { continue } return Err(Out::person("X put up a check only a person can pass.")) }
            let wrong = self.words(&t, "loginError").await;
            if !wrong.is_empty() { return Err(Out::person(format!("X refused the login: {}", py::cut(&wrong, 120)))) }
            if let Some(at) = t.find(self.site.sel("loginPassword"), Duration::ZERO).await {
                if password { return Err(Out::person("X did not take the password.")) }
                password = true;
                self.goes_on(&t, &at, &with.password).await?;
                continue
            }
            let Some(at) = t.find(self.site.sel("challengeInput"), Duration::ZERO).await else { continue };
            // Still the box for the name, which is called the same.
            if at.eval(r#"(e) => e.autocomplete === "username""#, &[]).await? == true { continue }
            let words = t.eval("() => document.body.innerText.toLowerCase()", &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default();
            let about = |all: &[&str]| all.iter().any(|w| words.contains(w));
            if about(&["unusual login activity", "confirm it", "phone number or email", "email or phone"]) {
                if email || with.email.is_empty() { return Err(Out::person("X asked for the email or phone on the account. Add it on the Accounts page.")) }
                email = true;
                self.goes_on(&t, &at, &with.email).await?;
                continue
            }
            let own = !with.key.is_empty() && about(&["two-factor", "authentication app", "authentication code", "verification code", "security code", "6-digit", "backup code"]);
            let now = if digits == 2 { String::new() } else if own { says("two-factor").await; six_digits(&with.key, clock::secs()).unwrap_or_default() } else { code().await };
            if now.is_empty() { return Err(Out::person("X asked for a code and there was none to give it.")) }
            digits += 1;
            self.goes_on(&t, &at, &now).await?;
        }
        Err(Out::person("The sign-in did not finish."))
    }

    async fn to_chats(&mut self, anew: bool) -> Got<bool> {
        let t = self.chats().await?;
        // A window that is too narrow for both has no list beside an open chat.
        if anew || !in_chats(&t.url().await) || !t.there(&self.any(&["conversation", "emptyState"]), Duration::ZERO).await {
            self.open = None;
            self.goes(&t, CHAT).await?;
            t.there(&self.any(&["conversation", "emptyState"]), secs(6)).await;
        }
        if !self.site.has(&t, "primary").await { return Ok(false) }
        self.hears(&t, "primary").await
    }

    async fn lists(&mut self) -> Got<Vec<Value>> {
        if !self.to_chats(false).await? || !self.is_in(&self.front).await { return Err("its list of chats is not on the page".into()) }
        let t = self.front.clone();
        Ok(self.rows(&t, 0).await)
    }

    async fn reads(&mut self, chat: &str, up: usize) -> Got<Vec<Value>> {
        let t = self.opens(chat).await?;
        self.scrolls(&t, 0.0).await;
        let me = self.me();
        let Value::Array(mut all) = self.site.reads(&t, "readDm", &me).await else { return Err("the chat can't be read".into()) };
        for _ in 0..up {
            let Some(top) = self.scrolls(&t, -0.8).await else { break };
            self.hand.rest(600.0, 1100.0).await;
            // Further ones come a moment after it is at the top, if there are any.
            let more = soon!(if top { 1500 } else { 0 }, self.site.reads(&t, "readDm", &me).await.as_array().is_some_and(|above| joins(above.clone(), &mut all)));
            if !more && top { break }
        }
        if up > 0 { self.scrolls(&t, 0.0).await; self.hand.rest(400.0, 500.0).await }
        Ok(all)
    }

    async fn sends(&mut self, chat: &str, text: &str) -> Got<()> {
        let t = self.opens(chat).await?;
        self.says(&t, text, "dmComposer", "dmSend", SAYS).await
    }

    async fn sends_picture(&mut self, chat: &str, file: &Path) -> Got<()> {
        let t = self.opens(chat).await?;
        let at = self.box_in(&t, "dmComposer", 5).await?;
        let before = self.site.said(&t, SAYS).await;
        t.find(self.site.sel("dmFile"), secs(3)).await.ok_or("nowhere to put a picture")?.picks(&[file]).await?;
        self.hand.rest(1000.0, 2000.0).await;
        // The button wakes up once the picture is up, and sleeps again once it is sent.
        self.submits(&t, &at, "dmSend", &before, SAYS, 60_000).await
    }

    async fn reacts(&mut self, chat: &str, n: i64, emoji: &str) -> Got<()> {
        let t = self.opens(chat).await?;
        let row = self.nth(&t, "messageEntry", n).await.ok_or("that message is not on the page")?;
        // The button is there once the mouse is.
        row.hover().await?;
        self.hand.rest(300.0, 600.0).await;
        let b = self.site.beside(&row, "dmReact").await.ok_or("no way to react to that")?;
        self.hand.clicks(&b).await?;
        self.hand.rest(400.0, 700.0).await;
        if let Some(at) = t.find(self.site.sel("emojiSearch"), secs(1)).await { self.hand.writes(&t, &at, emoji).await?; self.hand.rest(400.0, 700.0).await }
        let end = Instant::now() + secs(3);
        loop {
            if let Some(one) = t.one(EMOJI, &[self.site.sel("emojiOption"), &emoji.into()]).await { return self.hand.clicks(&one).await }
            if Instant::now() > end { let _ = t.press("Escape").await; return Err("that reaction was not offered".into()) }
            sleep(Duration::from_millis(200)).await;
        }
    }

    async fn newest_of(&mut self, who: &str) -> Got<String> { Ok(self.posts_of(who, 1).await?.first().map(|p| py::text_or_empty(&p["url"])).unwrap_or_default()) }

    async fn is_as_ever(&self) -> Vec<(&'static str, bool)> {
        let here = self.front.url().await;
        if !on_x(&here) { return vec![] }
        let mut all = vec![("the page itself", self.front.there(self.site.sel("primary"), secs(2)).await)];
        if here.trim_end_matches('/') == CHAT { all.push(("the list of chats", self.front.there(&self.any(&["conversation", "emptyState"]), secs(2)).await)) }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_who() {
        for (said, is) in [("@Theo_Wav", "theo_wav"), (" https://x.com/Theo_Wav/ ", "theo_wav"), ("https://mobile.twitter.com/a?lang=en", "a"), ("x.com/b_1", "b_1"), ("home", ""), ("https://x.com/home", ""), ("way_too_long_for_one", ""), ("a b", ""), ("é", ""), ("", ""), ("https://evil.example/theo", "")] { assert_eq!(user(said), is, "{said}") }
        assert_eq!((chat_with("@A"), chat_with("home"), group("123-456"), group("1789012345678901234"), group("-12345"), group("12")), ("x_a".into(), String::new(), "xg_123456".into(), "xg_1789012345678901234".into(), String::new(), String::new()));
        for (id, is, who) in [("x_a", true, "a"), ("x__", true, "_"), ("xg_1234", true, ""), ("xg_123", false, ""), ("xg_12a4", false, ""), ("x_A", false, "A"), ("x_", false, ""), ("rd_a", false, "")] { assert_eq!((is_chat(id), user_of(id)), (is, who), "{id}") }
    }

    #[test]
    fn only_its_own_links() {
        for (url, is) in [("https://x.com/a/status/12345", true), ("https://www.twitter.com/a", true), ("http://x.com/a", false), ("https://fakex.com/a", false), ("https://x.com.evil.example/a", false), ("https://t.co/abc", false), ("javascript:alert(1)", false)] { assert_eq!(on_x(url), is, "{url}") }
        for (url, is) in [("https://pbs.twimg.com/a.jpg", true), ("https://ton.twimg.com/a", true), ("https://twimg.com.evil.example/a", false), ("http://pbs.twimg.com/a", false)] { assert_eq!(X::is_its(url), is, "{url}") }
        assert_eq!((post_in("https://x.com/a/status/12345?s=20"), post_in("https://x.com/a")), ("12345".into(), String::new()));
    }

    #[test]
    fn further_up() {
        let m = |t: &str, i: i64| json!({ "mine": false, "text": t, "kind": "", "idx": i });
        let words = |all: &[Value]| all.iter().map(|m| format!("{}{}", m["text"].as_str().unwrap(), m["idx"])).collect::<Vec<_>>().join(" ");
        let mut all = vec![m("c", 0), m("d", 1), m("e", 2)];
        assert!(joins(vec![m("a", 0), m("b", 1), m("c", 2), m("d", 3)], &mut all));
        assert_eq!(words(&all), "anull bnull c0 d1 e2");
        // The same ones again, and some that nothing joins.
        assert!(!joins(vec![m("a", 0), m("b", 1)], &mut all));
        assert!(joins(vec![m("x", 0)], &mut all) && !joins(vec![], &mut all));
        assert_eq!(words(&all), "xnull anull bnull c0 d1 e2");
    }
}
