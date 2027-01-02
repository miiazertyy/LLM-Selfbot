//! TikTok, as a person uses it in a browser (app/platforms/snapchat/tiktokbot.js): its messages, the videos of others and its own,
//! For You, and LIVEs, which have a tab of their own each. What to do and when is the bridge's (bridge/tiktok.rs).
use super::{Hand, Site, part, seat::{Code, Feed, Login, Out, Says, Seat, Social, WORDS, is_at, is_empty, secs}, when::moment, x::joins};
use crate::{address, chrome::{Element, Got, Tab}, clock, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, ops::{Deref, DerefMut}, path::Path, sync::{Arc, LazyLock}, time::Duration};
use tokio::time::{Instant, sleep};

pub static TABLE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("tiktok.json")).expect("the tables"));

const HOME: &str = "https://www.tiktok.com/";
const NONE: Value = Value::Null;
/// Where it says what is wrong. Every message has such a place, and there is only something in it when that one didn't go.
const SAYS: &[&str] = &["warning"];
const SIGNED_OUT: &str = "TikTok has signed it out. Sign it in again on the Accounts page.";

// ── What its links and names say ────────────────────────────────────────────────────────────────────────────────────────

re! {
    USER_IN = r"^(?:https?://)?(?:www\.)?tiktok\.com/@([a-z0-9._]{2,24})/?(?:\?.*)?$";
    WHOSE = r"/@([A-Za-z0-9._]{2,24})(?:[/?#]|$)";
    VIDEO_IN = r"/(?:video|photo)/(\d{6,25})";
    VIDEO = r"^https://www\.tiktok\.com/@[A-Za-z0-9._]+/(?:video|photo)/\d{6,25}";
    LIVE_OF = r"^https://www\.tiktok\.com/@([a-z0-9._]{2,24})/live";
}

/// A username as its id has it, however it was written. Nothing when TikTok gives no such name.
pub fn user(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let n = part(&USER_IN, &name).unwrap_or(name);
    let n = n.strip_prefix('@').unwrap_or(&n);
    if (2..=24).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_')) { n.into() } else { String::new() }
}
/// The id of the chat with somebody: the dots in a name are dashes in it.
pub fn chat_with(name: &str) -> String { Some(user(name)).filter(|n| !n.is_empty()).map(|n| format!("tt_{}", n.replace('.', "-"))).unwrap_or_default() }
/// A group only has its name, which is all its page says of it.
fn group(name: &str) -> String { if name.is_empty() { String::new() } else { format!("ttg_{}", &format!("{:x}", Sha1::digest(name))[..10]) } }
/// Who a chat is with. "" for a group.
pub fn user_of(chat: &str) -> String { chat.strip_prefix("tt_").map(|n| n.replace('-', ".")).unwrap_or_default() }
pub fn is_chat(id: &str) -> bool {
    id.strip_prefix("ttg_").is_some_and(|n| n.len() == 10 && n.bytes().all(|c| matches!(c, b'a'..=b'f' | b'0'..=b'9'))) || id.strip_prefix("tt_").is_some_and(|n| (2..=40).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')))
}
fn whose(link: &Value) -> String { link.as_str().and_then(|l| part(&WHOSE, l)).unwrap_or_default().to_lowercase() }
/// The number of a video or of a post with pictures, in its address.
pub fn video_in(url: &str) -> String { part(&VIDEO_IN, url).unwrap_or_default() }
/// Whose LIVE a link is to.
pub fn live_of(url: &str) -> String { part(&LIVE_OF, url).unwrap_or_default() }
/// A link of TikTok's, and no other: what it is asked to open comes from messages too.
pub fn on_tiktok(url: &str) -> bool { is_at(url, &["tiktok.com"]) }

// ── What is done on a page that no table has ────────────────────────────────────────────────────────────────────────────

/// What plays over the page that is open.
const PLAYER: &str = r#"() => (document.querySelector('[id^="xgwrapper-"]')?.id.match(/(\d{15,25})$/) || [])[1] || """#;
const MARKED: &str = r#"() => document.querySelector('[data-llm-fb="1"]')"#;
const FILES: &str = r#"(e) => e.matches('input[type="file"]') ? e : e.querySelector('input[type="file"]') || document.querySelector('input[type="file"][accept*="image"]')"#;
/// Nobody watches or hears it here. What the picture takes of the processor is saved where nothing has to play.
const HUSH: &str = "(stop) => { for (const v of document.querySelectorAll('video')) { v.muted = true; if (stop && !v.paused) v.pause(); } }";

pub struct TikTok {
    seat: Seat,
    /// Whose chats go by a name in its list, which mostly doesn't say more.
    names: HashMap<String, Vec<String>>,
    /// Whether the chat that is open takes pictures.
    pub takes: bool,
}
impl Deref for TikTok { type Target = Seat; fn deref(&self) -> &Seat { &self.seat } }
impl DerefMut for TikTok { fn deref_mut(&mut self) -> &mut Seat { &mut self.seat } }

impl TikTok {
    /// What was found out about a chat, now or the last time it ran.
    pub fn learns(&mut self, chat: &str, name: &str) {
        if !is_chat(chat) || name.is_empty() { return }
        let all = self.names.entry(name.into()).or_default();
        if !all.iter().any(|c| c == chat) { all.push(chat.into()) }
    }

    fn at(&self, path: &str) -> String { format!("{HOME}{path}{}lang={}", if path.contains('?') { '&' } else { '?' }, self.lang) }
    async fn goes(&self, t: &Tab, path: &str) -> Got<()> {
        t.goto(&self.at(path), secs(45)).await?;
        self.hand.rest(500.0, 1200.0).await;
        self.clears(t).await;
        Ok(())
    }
    /// What lies over the page.
    async fn clears(&self, t: &Tab) { self.site.told(t, "clears", &[]).await; }
    /// What one of the functions that only ask the page finds there, clicked.
    async fn clicks_what(&self, t: &Tab, what: &str, with: &[&Value], wait: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(wait);
        loop {
            if let Some(b) = self.site.finds(t, what, with).await { return self.hand.clicks(&b).await.is_ok() }
            if Instant::now() >= end { return false }
            sleep(Duration::from_millis(200)).await;
        }
    }
    async fn clicks_seen(&self, t: &Tab, all: &Value, wait: u64) -> bool {
        let mut b;
        soon!(wait, { b = self.site.seen_of(t, all).await; b.is_some() });
        match b { Some(b) => self.hand.clicks(&b).await.is_ok(), None => false }
    }

    async fn is_in(&self, t: &Tab) -> bool {
        if t.url().await.contains("/login") { return false }
        let all = t.ask("Network.getCookies", json!({ "urls": [HOME] })).await.unwrap_or_default();
        all["cookies"].as_array().is_some_and(|a| a.iter().any(|c| c["name"] == "sessionid" && c["value"] != ""))
    }

    // ── Its chats ──────────────────────────────────────────────────────────────────────────────────────────────────────

    /// The chats on the page now, those it knows with the id the app knows them by. Who would like to write to it isn't one of them.
    async fn rows(&self, t: &Tab) -> Vec<Value> {
        let Value::Array(all) = self.site.told(t, "readList", &[&self.site.sel]).await else { return vec![] };
        all.into_iter().filter(|r| r["request"] != true && r["name"] != "").map(|mut r| {
            let (name, who) = (py::text_or_empty(&r["name"]), whose(&r["href"]));
            r["chat"] = if r["group"] == true { group(&name) } else if !who.is_empty() { chat_with(&who) } else { self.names.get(&name).filter(|c| c.len() == 1).map(|c| c[0].clone()).unwrap_or_default() }.into();
            r
        }).collect()
    }
    async fn chat_on(&self, t: &Tab) -> Value { self.site.reads(t, "readChat", &self.me()).await }
    /// Opens a row of the list. What is open then.
    async fn opens_row(&self, t: &Tab, row: &Value) -> Got<Value> {
        let (was, name) = (self.chat_on(t).await, py::text_or_empty(&row["name"]));
        let r = self.site.finds(t, "readList", &[&self.site.sel, &json!({ "name": name, "index": row["index"] })]).await.ok_or("that chat is not on the list any more")?;
        self.hand.clicks(&r).await?;
        let mut now;
        // What was open before stays for a moment. Two people can be called the same.
        let other = |now: &Value| now["messages"].is_array() && (now["handle"] != was["handle"] || now["name"] != was["name"]);
        let is = soon!(1200, { now = self.chat_on(t).await; other(&now) }) || soon!(5000, { now = self.chat_on(t).await; now["messages"].is_array() && (now["name"] == *name || other(&now)) });
        if !is { return Err("the chat would not open".into()) }
        // What was said comes a moment after whose it is.
        soon!(2000, { now = self.chat_on(t).await; !now["messages"][0].is_null() });
        Ok(now)
    }
    /// Whose the open chat is. In a group more than one of them has said something, where its name isn't a list of them.
    fn chat_of(&self, now: &Value, grouped: bool) -> String {
        if grouped { return group(&py::text_or_empty(&now["name"])) }
        let who = py::text_or_empty(&now["handle"]);
        if !who.is_empty() { return chat_with(&who) }
        let mut said: Vec<&str> = now["messages"].as_array().into_iter().flatten().filter(|m| m["mine"] == false).filter_map(|m| m["author"].as_str()).filter(|a| !a.is_empty()).collect();
        said.sort_unstable();
        said.dedup();
        match said[..] { [] => String::new(), [one] => chat_with(one), _ => group(&py::text_or_empty(&now["name"])) }
    }
    fn is_it(&self, now: &Value, chat: &str) -> bool {
        let (who, name) = (user_of(chat), py::text_or_empty(&now["name"]));
        if who.is_empty() { return group(&name) == chat }
        match &*self.chat_of(now, false) { "" => self.names.get(&name).is_some_and(|all| all.len() == 1 && all[0] == chat), is => is == chat }
    }

    /// Has a chat on the page. It stays there, so that one that is open already is only looked at.
    async fn opens(&mut self, chat: &str) -> Got<Tab> {
        if !is_chat(chat) { return Err("not a chat id".into()) }
        if !self.to_chats(false).await? { return Err("its list of chats is not on the page".into()) }
        let t = self.front.clone();
        if self.is_it(&self.chat_on(&t).await, chat) { self.open = Some((chat.into(), String::new())); return Ok(t) }
        self.open = None;
        let (who, mut is) = (user_of(chat), false);
        if let Some(r) = self.rows(&t).await.into_iter().find(|r| r["chat"] == *chat) { is = self.opens_row(&t, &r).await.is_ok_and(|now| self.is_it(&now, chat)) }
        if who.is_empty() && !is { return Err("the chat would not open".into()) }
        if !is {
            // Somebody it never talked to is written to from their page.
            self.goes(&t, &format!("@{who}")).await?;
            let say = &self.site.all["say"]["message"];
            let mut b;
            soon!(8000, { b = self.site.seen(&t, "messageButton").await; if b.is_none() { b = t.one(CALLED, &[&say[0], &say[1]]).await } b.is_some() });
            let Some(b) = b else { return Err("TikTok does not let this account message them".into()) };
            self.hand.clicks(&b).await?;
            if !t.there(self.site.sel("composer"), secs(12)).await { return Err("the chat would not open".into()) }
            // Some say no username: then it has to be their name.
            let mut now;
            soon!(4000, { now = self.chat_on(&t).await; self.is_it(&now, chat) });
            if !self.is_it(&now, chat) && !(now["handle"] == "" && self.profile(&who).await.is_some_and(|p| p["name"] != "" && p["name"] == now["name"])) { return Err("the chat that opened is somebody else's".into()) }
            self.learns(chat, &py::text_or_empty(&now["name"]));
        }
        self.hand.rest(300.0, 600.0).await;
        self.open = Some((chat.into(), String::new()));
        Ok(t)
    }
    async fn what_is_said(&mut self, t: &Tab) -> Option<Vec<Value>> {
        let now = self.chat_on(t).await;
        self.takes = now["photoButton"] == true;
        let (here, first) = (clock::local(clock::now() as i64), self.month_first);
        now["messages"].as_array().map(|a| a.iter().map(|m| told(m, |day| moment(day, here, first))).collect())
    }
    /// One message with the mouse on it: what can be done with it only shows then.
    async fn points_at(&mut self, chat: &str, n: i64) -> Got<(Tab, Element)> {
        let t = self.opens(chat).await?;
        let row = self.site.finds(&t, "readChat", &[&self.site.sel, &self.me(), &n.into()]).await.ok_or("that message is not on the page")?;
        row.hover().await?;
        self.hand.rest(300.0, 700.0).await;
        Ok((t, row))
    }

    /// Where a video is that somebody shared, when its card doesn't say: it is opened, and wherever that shows, its address is there.
    pub async fn where_is(&mut self, chat: &str, n: i64) -> Got<String> {
        let t = self.opens(chat).await?;
        let row = self.site.finds(&t, "readChat", &[&self.site.sel, &self.me(), &n.into()]).await.ok_or("that message is not on the page")?;
        let card = self.site.under(&row, "sharedVideo").await.ok_or("there is no video in it")?;
        self.hand.clicks(&card).await?;
        let (mut url, mut over) = (String::new(), false);
        soon!(6000, {
            if let Some(at) = self.strays("/video/").await { url = at }
            else if VIDEO_IN.is_match(&t.url().await) { url = t.url().await; self.open = None }
            else if let Some(id) = t.eval(PLAYER, &[]).await.ok().map(|v| py::text_or_empty(&v)).filter(|i| !i.is_empty()) { url = format!("{HOME}@i/video/{id}"); over = true }
            !url.is_empty()
        });
        if over { t.press("Escape").await?; self.hand.rest(300.0, 600.0).await } else if self.open.is_none() { self.to_chats(true).await?; }
        VIDEO.find(&url).map(|m| m.as_str().to_string()).ok_or_else(|| "TikTok did not show where it is".into())
    }

    // ── People ─────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Somebody's page, without going to it.
    pub async fn profile(&self, who: &str) -> Option<Value> { Some(self.site.told(&self.front, "profile", &[&who.into()]).await).filter(Value::is_object) }
    /// Who is signed in, as the login has it: that can be another name and another picture than the account's.
    pub async fn who_is_in(&self) -> Option<Value> { Some(self.site.told(&self.front, "who", &[&self.site.sel]).await).filter(Value::is_object) }
    /// How many would like to write to it.
    pub async fn asking(&self) -> i64 { self.site.told(&self.front, "requests", &[&self.site.sel]).await.as_i64().unwrap_or(0) }
    async fn those_who_ask(&mut self) -> Got<(Tab, Vec<Value>)> {
        let t = self.other().await?;
        self.goes(&t, "messages").await?;
        t.there(self.site.sel("conversationList"), secs(8)).await;
        if !self.clicks_what(&t, "requests", &[&self.site.sel, &true.into()], 1500).await { return Ok((t, vec![])) }
        self.hand.rest(1200.0, 2000.0).await;
        let mut all = self.site.told(&t, "readList", &[&self.site.sel]).await.as_array().cloned().unwrap_or_default();
        for r in &mut all { r["handle"] = whose(&r["href"]).into() }
        Ok((t, all))
    }

    /// Whether it wasn't following them already.
    pub async fn follows(&mut self, who: &str) -> Got<bool> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not a TikTok username")?;
        let t = self.other().await?;
        self.goes(&t, &format!("@{who}")).await?;
        let yes = Value::from(true);
        let mut is;
        let now = || async { py::text_or_empty(&self.site.told(&t, "follow", &[&self.site.sel]).await) };
        soon!(5000, { is = now().await; is != "nobutton" && !is.is_empty() });
        match &*is { "none" => return Err("nobody on TikTok is called that".into()), "already" => return Ok(false), "follow" => {} _ => return Err("TikTok showed no way to follow them".into()) }
        if !self.clicks_what(&t, "follow", &[&self.site.sel, &yes], 0).await { return Err("TikTok showed no way to follow them".into()) }
        if soon!(5000, now().await != "follow") { Ok(true) } else { Err("TikTok did not take it".into()) }
    }
    /// So many of those who follow it followed back, and whether that was taken. `tried`: who was tried today.
    pub async fn follows_back(&mut self, tried: &[String], most: usize) -> Got<Vec<(String, bool)>> {
        let mut tried = tried.to_vec();
        let t = self.other().await?;
        self.goes(&t, "messages").await?;
        // What is new comes up in a panel, with a button for each. Where there is none of them, they are on its own page.
        if self.clicks_seen(&t, self.site.sel("activityButton"), 3000).await {
            self.hand.rest(1200.0, 2000.0).await;
            self.clicks_seen(&t, self.site.sel("activityFollowers"), 1500).await;
            self.hand.rest(1200.0, 2000.0).await;
            let all = self.presses_back(&t, &mut tried, most, false).await;
            if !all.is_empty() { return Ok(all) }
        }
        let me = self.me.clone();
        self.goes(&t, &format!("@{me}")).await?;
        if !self.clicks_seen(&t, self.site.sel("followersCount"), 5000).await { return Ok(vec![]) }
        self.hand.rest(1800.0, 2800.0).await;
        Ok(self.presses_back(&t, &mut tried, most, true).await)
    }
    async fn presses_back(&self, t: &Tab, tried: &mut Vec<String>, most: usize, list: bool) -> Vec<(String, bool)> {
        let mut all = Vec::new();
        for n in 0..most {
            if n > 0 { self.hand.rest(4000.0, 10_000.0).await }
            let link = self.site.told(t, "followBack", &[&self.site.sel, &json!(tried), &list.into()]).await;
            if !py::truthy(&link) { break }
            let Some(b) = t.one(MARKED, &[]).await else { break };
            let (who, took) = (whose(&link), self.hand.clicks(&b).await.is_ok());
            self.hand.rest(1500.0, 2500.0).await;
            let took = took && self.site.told(t, "followed", &[]).await == true;
            // One that doesn't say who it is would be the same one again.
            if who.is_empty() { all.push(("somebody".into(), took)); break }
            tried.push(who.clone());
            all.push((who, took));
        }
        all
    }

    // ── Videos ─────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// A video's own page, and what is there of it. A post with pictures may not say which one it is: then it is the first.
    async fn opens_video(&mut self, url: &str) -> Got<(Tab, String, Value)> {
        let id = video_in(url);
        if !on_tiktok(url) || id.is_empty() { return Err("that is not a TikTok video".into()) }
        let t = self.other().await?;
        if !t.url().await.contains(&id) { t.goto(url.split(['?', '#']).next().unwrap_or(url), secs(45)).await?; self.hand.rest(500.0, 1200.0).await; self.clears(&t).await }
        let mut one;
        soon!(8000, { one = self.video_now(&t, &id).await; one.is_some() });
        Ok((t, id, one.ok_or("that video is not on TikTok any more")?))
    }
    async fn video_now(&self, t: &Tab, id: &str) -> Option<Value> {
        let all = self.site.told(t, "feed", &[&self.site.sel]).await;
        let all = all.as_array()?;
        all.iter().find(|v| v["id"] == *id).or_else(|| all.first().filter(|v| v["id"] == "")).cloned()
    }
    /// Its like or its save, pressed. Whether that is new.
    async fn marks(&self, t: &Tab, id: &str, which: &str) -> Got<bool> {
        let (button, is) = if which == "save" { ("saveButton", "saved") } else { ("likeButton", "liked") };
        let now = || async { self.video_now(t, id).await.map_or(NONE, |v| v[is].clone()) };
        match now().await { Value::Bool(true) => return Ok(false), Value::Bool(false) => {} _ => return Err("there is no way to do that here".into()) }
        if !self.clicks_what(t, "press", &[&self.site.sel, &id.into(), &button.into(), &true.into()], 0).await { return Err("there is no way to do that here".into()) }
        if soon!(4000, now().await == true) { Ok(true) } else { Err("TikTok did not take it".into()) }
    }

    /// Under a video, for everybody to see: to somebody's comment there, or to the video itself.
    pub async fn comments_on(&mut self, url: &str, to: Option<&Value>, text: &str) -> Got<()> {
        let (t, id, _) = self.opens_video(url).await?;
        if let Some(c) = to {
            self.comments(url).await?;
            if !self.clicks_what(&t, "comments", &[&self.site.sel, c], 1500).await { return Err("the comment is not on TikTok any more".into()) }
            self.hand.rest(600.0, 1200.0).await;
        } else if !t.there(self.site.sel("commentInput"), Duration::ZERO).await { self.clicks_what(&t, "press", &[&self.site.sel, &id.into(), &"commentButton".into(), &true.into()], 0).await; }
        let at = t.find(self.site.sel("commentInput"), secs(5)).await.ok_or("TikTok does not let it comment there")?;
        let before = self.site.said(&t, SAYS).await;
        // To a comment it can begin with their name, which stays.
        if to.is_some() { self.hand.adds(&t, &at, text).await? } else { self.hand.rest(1500.0, 4500.0).await; self.hand.writes(&t, &at, text).await? }
        self.hand.rest(500.0, 1200.0).await;
        if !self.clicks_seen(&t, self.site.sel("commentPost"), 1000).await { t.press("Enter").await? }
        let (me, start) = (self.me(), Value::from(py::cut(text, 20)));
        let up = soon!(8000, is_empty(&at).await || self.site.told(&t, "commented", &[&self.site.sel, &me, &start]).await == true);
        self.minds(&t, &before, SAYS).await?;
        if up { return Ok(()) }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }

    /// Comments that mean it, wherever they are: who said what, and under which video.
    pub async fn mentions(&mut self) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, "foryou").await?;
        if !self.clicks_seen(&t, self.site.sel("activityButton"), 5000).await { return Err("TikTok has no list of what is new".into()) }
        self.hand.rest(1500.0, 2500.0).await;
        self.clicks_seen(&t, &self.site.sel("activityTab")["mentions"], 2000).await;
        self.hand.rest(1800.0, 2600.0).await;
        let all = self.site.told(&t, "mentions", &[&self.site.sel]).await;
        let me = &*self.me;
        Ok(all.as_array().into_iter().flatten().filter(|r| r["handle"] != "" && r["handle"] != *me && r["video"].as_str().is_some_and(on_tiktok)).cloned().collect())
    }

    /// A video of its own, through TikTok Studio's page. `who`: everyone, friends or only_me. `dry`: all but the last step.
    pub async fn posts(&mut self, file: &Path, caption: &str, who: &str, dry: bool) -> Got<()> {
        let t = self.other().await?;
        self.goes(&t, "tiktokstudio/upload?from=webapp").await?;
        let at = t.find(self.site.sel("uploadInput"), secs(12)).await.ok_or("TikTok Studio's page to put up a video did not open")?;
        at.picks(&[file]).await?;
        let got = self.fills_in(&t, caption, who).await;
        if dry || got.is_err() {
            // Thrown away, and not left half done.
            self.clicks_seen(&t, self.site.sel("uploadDiscard"), 0).await;
            self.hand.rest(1000.0, 1600.0).await;
            self.site.told(&t, "uploadDrop", &[]).await;
            self.hand.rest(1000.0, 1600.0).await;
            return got
        }
        if !self.clicks_seen(&t, self.site.sel("uploadPost"), 2000).await { return Err("TikTok Studio had no way to post it".into()) }
        if soon!(120_000, self.site.told(&t, "uploadDone", &[]).await == true) { Ok(()) } else { Err("TikTok Studio did not say that it is up: look there".into()) }
    }
    async fn fills_in(&self, t: &Tab, caption: &str, who: &str) -> Got<()> {
        let mut now;
        // As long as the whole video takes to go up, or until it is clear that nothing goes up.
        let up = soon!(300_000, { now = self.site.told(t, "upload", &[&self.site.sel]).await; now["form"] == true && now["uploaded"] == true && now["disabled"] == false });
        if !up { return Err(if now["form"] == true { "TikTok Studio was still taking the video" } else { "TikTok Studio did not take the video" }.into()) }
        self.site.told(t, "uploadTips", &[]).await;
        self.hand.rest(600.0, 1000.0).await;
        // The name of the file is in it already.
        let at = t.find(self.site.sel("uploadCaption"), secs(3)).await.ok_or("TikTok Studio had no box for its words")?;
        self.hand.writes(t, &at, py::cut(caption, 2000)).await?;
        self.hand.rest(600.0, 1000.0).await;
        if who != "everyone" {
            self.clicks_seen(t, self.site.sel("uploadPrivacy"), 1000).await;
            if !soon!(3000, self.site.told(t, "uploadWho", &[&who.into()]).await == true) { return Err("TikTok Studio did not offer who may see it, so it was not posted".into()) }
            self.hand.rest(600.0, 900.0).await;
        }
        Ok(())
    }

    // ── LIVEs ──────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Who of those it follows is on a LIVE now.
    pub async fn live_now(&mut self) -> Got<Vec<String>> {
        let t = self.other().await?;
        self.goes(&t, "live").await?;
        let mut all;
        soon!(5000, { all = self.site.told(&t, "liveChannels", &[&self.site.sel]).await; !all[0].is_null() });
        Ok(all.as_array().into_iter().flatten().map(py::text).filter(|w| *w != self.me).collect())
    }
    /// Somebody's LIVE, or its own, when there is one: open in a tab of its own, behind the chats. `plays`: as for somebody who watches.
    pub async fn tunes_in(&mut self, who: &str, plays: bool) -> Got<Option<Stream>> {
        let s = Stream { t: self.another().await?, site: self.site.clone(), hand: Hand::default(), plays };
        let got = async {
            s.t.goto(&self.at(&format!("@{who}/live")), secs(45)).await?;
            s.hand.rest(500.0, 1200.0).await;
            self.clears(&s.t).await;
            Got::Ok(soon!(8000, s.is_on().await.is_some()))
        }.await;
        if got == Ok(true) { s.hushes().await; return Ok(Some(s)) }
        s.leaves().await;
        got.map(|_| None)
    }
}

/// One of its buttons that only says what it is.
const CALLED: &str = r#"(words, flags) => { const re = new RegExp(words, flags); return [...document.querySelectorAll('button, a, [role="button"]')].find((e) => e.getClientRects().length && re.test((e.innerText || "").trim())) || null; }"#;

/// A LIVE that is open, for as long as somebody looks at it.
pub struct Stream { t: Tab, site: Arc<Site>, hand: Hand, plays: bool }

impl Stream {
    /// What its host is called, while it goes on.
    pub async fn is_on(&self) -> Option<String> { let now = self.site.told(&self.t, "liveThere", &[&self.site.sel]).await; (now["live"] == true).then(|| py::text_or_empty(&now["name"])) }
    async fn hushes(&self) { let _ = self.t.eval(HUSH, &[&(!self.plays).into()]).await; }
    /// Its chat as it is now, the last of it at the end. None: the page is gone.
    pub async fn chat(&self) -> Option<Vec<Value>> {
        if self.t.closed() { return None }
        // Its player turns itself on again now and then.
        self.hushes().await;
        Some(self.site.told(&self.t, "live", &[&self.site.sel]).await.as_array().cloned().unwrap_or_default())
    }
    pub async fn says(&self, text: &str) -> Got<()> {
        let at = self.t.find(self.site.sel("liveChatInput"), secs(3)).await.ok_or("the LIVE has no box to write in")?;
        self.hand.writes(&self.t, &at, text).await?;
        self.hand.rest(200.0, 500.0).await;
        self.t.press("Enter").await?;
        if soon!(1500, is_empty(&at).await) { return Ok(()) }
        if let Some(b) = self.site.seen(&self.t, "liveChatSend").await { self.hand.clicks(&b).await? }
        if soon!(1500, is_empty(&at).await) { return Ok(()) }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }
    /// A few hearts, as viewers tap them. How many there were.
    pub async fn hearts(&self, most: usize) -> usize {
        for n in 0..most {
            let Some(b) = self.site.seen(&self.t, "liveHeart").await else { return n };
            if self.hand.clicks(&b).await.is_err() { return n }
            self.hand.rest(250.0, 850.0).await;
        }
        most
    }
    pub async fn follows(&self) -> bool {
        let Some(b) = self.site.seen(&self.t, "liveFollow").await else { return false };
        let words = || async { b.eval(WORDS, &[]).await.map(|v| py::text_or_empty(&v).to_lowercase()).unwrap_or_default() };
        let asks = |w: &str| matches!(w, "follow" | "follow back" | "suivre" | "suivre en retour" | "+ follow" | "+ suivre");
        if !asks(&words().await) { return true }
        self.hand.clicks(&b).await.is_ok() && soon!(3000, !asks(&words().await))
    }
    pub async fn leaves(&self) { if !self.t.closed() { self.t.close().await } }
    pub async fn rests(&self, low: f64, high: f64) { self.hand.rest(low * 1000.0, high * 1000.0).await }
}
impl Drop for Stream { fn drop(&mut self) { self.t.leave() } }

/// A message as every site's are: what is in it as a list, with where it is, and when it was said as far as the label over it says.
fn told(m: &Value, at: impl Fn(&str) -> Option<i64>) -> Value {
    let (mut one, kind, media) = (m.clone(), m["kind"].as_str().unwrap_or(""), &m["media"]);
    let is = |k: &str| media[k].as_str().filter(|u| !u.is_empty());
    let mut links = m["links"].as_array().cloned().unwrap_or_default();
    // Where a shared one is comes from its card, which has no link.
    let card = match kind { "video" => is("url").map(String::from), "live" => is("host").map(|h| format!("{HOME}@{h}/live")), _ => None };
    if let Some(url) = card && !links.iter().any(|l| l["url"] == *url) { links.insert(0, json!({ "url": url, "title": m["title"].as_str().unwrap_or("") })) }
    let known = links.iter().any(|l| l["url"].as_str().is_some_and(|u| VIDEO_IN.is_match(u)));
    // What it looks like is only looked at when it can't be watched.
    let what = match kind { "photo" | "clip" | "voice" => is("src").map(|u| (kind, u)), "video" => is("cover").map(|u| (if known { "card" } else { "cover" }, u)), _ => None };
    one["media"] = what.map_or(json!([]), |(kind, url)| json!([{ "kind": kind, "url": url }]));
    one["links"] = links.into();
    if let Some(at) = m["day"].as_str().and_then(at) { one["at"] = at.into() }
    // The page doesn't say whose a reaction is.
    if let Some(all) = one["reactions"].as_array_mut() { for r in all { r["mine"] = NONE } }
    one["author"] = m["author"].as_str().filter(|a| !a.is_empty()).map_or(NONE, |a| json!({ "name": a }));
    one
}

impl Social for TikTok {
    fn sits(at: Seat) -> Self { TikTok { seat: at, names: HashMap::new(), takes: false } }
    const BEGIN: &'static str = "k";
    const AT: &'static str = "@";
    const TAKES_BACK: bool = true;
    const TIMED: bool = false;
    fn is_chat(id: &str) -> bool { is_chat(id) }
    fn user_of(chat: &str) -> String { user_of(chat) }
    fn is_its(url: &str) -> bool {
        is_at(url, &["tiktok.com", "tiktokcdn.com", "ibyteimg.com", "byteoversea.com", "tiktokv.com", "googleusercontent.com"])
            // One for each part of the world: tiktokcdn-us.com, tiktokcdn-eu.com.
            || address::split(url).is_some_and(|u| u.scheme == "https" && u.host.strip_suffix(".com").and_then(|h| h.rsplit('.').next()?.strip_prefix("tiktokcdn-")).is_some_and(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_lowercase())))
    }

    async fn comes_home(&mut self) -> Got<bool> {
        let t = self.chats().await?;
        self.open = None;
        self.goes(&t, "messages").await?;
        Ok(self.is_in(&t).await)
    }
    /// TikTok is signed in to by a person, in the window on the Accounts page: nothing else gets past its checks.
    async fn signs_in(&mut self, _: &Login, _: &Says, _: &Code) -> Result<(), Out> { Err(Out::person(SIGNED_OUT)) }

    async fn to_chats(&mut self, anew: bool) -> Got<bool> {
        let t = self.chats().await?;
        if anew || !t.url().await.contains("tiktok.com/messages") || !self.site.has(&t, "conversationList").await {
            self.open = None;
            self.goes(&t, "messages").await?;
            t.there(self.site.sel("conversationList"), secs(10)).await;
        }
        if !self.site.has(&t, "conversationList").await { return Ok(false) }
        self.hears(&t, "conversationList").await
    }

    async fn lists(&mut self) -> Got<Vec<Value>> {
        if !self.to_chats(false).await? || !self.is_in(&self.front).await { return Err("its list of chats is not on the page".into()) }
        Ok(self.rows(&self.front).await)
    }

    /// Opens one that says that something in it is new, and has a look at whose it is.
    async fn whose(&mut self, row: &Value) -> Got<Value> {
        let t = self.chats().await?;
        self.open = None;
        let now = self.opens_row(&t, row).await?;
        let chat = self.chat_of(&now, row["group"] == true);
        if !is_chat(&chat) { return Err("it doesn't say whose it is".into()) }
        let mut row = row.clone();
        let name = [py::text_or_empty(&row["name"]), py::text_or_empty(&now["name"])].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| format!("@{}", user_of(&chat)));
        self.learns(&chat, &name);
        (row["chat"], row["group"], row["name"]) = (chat.as_str().into(), chat.starts_with("ttg_").into(), name.into());
        self.open = Some((chat, String::new()));
        Ok(row)
    }

    async fn reads(&mut self, chat: &str, up: usize) -> Got<Vec<Value>> {
        let t = self.opens(chat).await?;
        self.scrolls(&t, 0.0).await;
        let mut all = self.what_is_said(&t).await.ok_or("the chat can't be read")?;
        for _ in 0..up {
            let Some(top) = self.scrolls(&t, -0.8).await else { break };
            self.hand.rest(600.0, 1100.0).await;
            // Further ones come a moment after it is at the top, if there are any.
            let more = soon!(if top { 1500 } else { 0 }, self.what_is_said(&t).await.is_some_and(|above| joins(above, &mut all)));
            if !more && top { break }
        }
        if up > 0 { self.scrolls(&t, 0.0).await; self.hand.rest(400.0, 500.0).await }
        Ok(all)
    }

    async fn sends(&mut self, chat: &str, text: &str) -> Got<()> {
        let t = self.opens(chat).await?;
        let before = self.site.said(&t, SAYS).await;
        self.says(&t, text, "composer", "sendButton", SAYS).await?;
        // Whether it was taken is said at the message itself, a moment after it is on the page.
        let words = py::one_spaced(text);
        soon!(4000, self.minds(&t, &before, SAYS).await.is_err() || self.chat_on(&t).await["messages"].as_array().is_some_and(|a| a.iter().rev().take(3).any(|m| m["mine"] == true && py::one_spaced(&py::text_or_empty(&m["text"])) == words)));
        self.hand.rest(600.0, 900.0).await;
        self.minds(&t, &before, SAYS).await
    }

    /// Where TikTok lets pictures into a chat, which isn't everywhere.
    async fn sends_picture(&mut self, chat: &str, file: &Path) -> Got<()> {
        let t = self.opens(chat).await?;
        let b = t.find(self.site.sel("mediaButton"), secs(1)).await.ok_or("TikTok does not let pictures into this chat")?;
        let last = |now: Value| now["messages"].as_array().and_then(|a| a.last().cloned()).unwrap_or(NONE);
        let (before, was) = (self.site.said(&t, SAYS).await, last(self.chat_on(&t).await));
        match b.one(FILES, &[]).await { Some(at) => at.picks(&[file]).await?, None => b.picks_after(Duration::from_millis(70), &[file]).await? }
        // It shows it first.
        if !self.clicks_seen(&t, self.site.sel("mediaSend"), 5000).await { t.press("Enter").await? }
        soon!(15_000, self.minds(&t, &before, SAYS).await.is_err() || { let now = last(self.chat_on(&t).await); now["mine"] == true && now["kind"] == "photo" && (&now["idx"], &now["media"]) != (&was["idx"], &was["media"]) });
        self.hand.rest(600.0, 900.0).await;
        self.minds(&t, &before, SAYS).await
    }

    /// The same one once more takes it back.
    async fn reacts(&mut self, chat: &str, n: i64, emoji: &str) -> Got<()> {
        let (t, row) = self.points_at(chat, n).await?;
        let b = self.site.under(&row, "reactionButton").await.ok_or("TikTok has no reactions on this message")?;
        let _ = b.hover().await;
        // Some show them when the mouse is on it, and others once it is clicked.
        let want = json!([format!("[data-emoji=\"{}\"]", emoji.replace(['"', '\\'], ""))]);
        let mut one;
        if !soon!(900, { one = self.site.seen_of(&t, &want).await; one.is_some() }) { self.hand.clicks(&b).await?; soon!(2000, { one = self.site.seen_of(&t, &want).await; one.is_some() }); }
        let Some(one) = one else { let _ = t.press("Escape").await; return Err("TikTok has no such reaction".into()) };
        self.hand.clicks(&one).await?;
        self.hand.rest(600.0, 1000.0).await;
        Ok(())
    }

    /// The next thing written there is an answer to that message.
    async fn quotes(&mut self, chat: &str, n: i64) -> Got<()> {
        let (t, row) = self.points_at(chat, n).await?;
        let b = self.site.under(&row, "replyButton").await.ok_or("TikTok has no reply on that message")?;
        self.hand.clicks(&b).await?;
        if t.there(self.site.sel("replyBar"), secs(3)).await { Ok(()) } else { Err("the reply would not open".into()) }
    }
    async fn unquotes(&mut self) { let t = self.front.clone(); self.clicks_seen(&t, self.site.sel("replyBar"), 0).await; }

    async fn newest_of(&mut self, who: &str) -> Got<String> { let all = self.posts_of(who, 6).await?; Ok(Self::newest(&all).map(|p| py::text_or_empty(&p["url"])).unwrap_or_default()) }

    async fn is_as_ever(&self) -> Vec<(&'static str, bool)> {
        if !self.front.url().await.contains("tiktok.com/messages") { return vec![] }
        let mut all = vec![("the list of chats", self.front.there(self.site.sel("conversationList"), secs(2)).await)];
        if self.open.is_some() { all.push(("the box to write in", self.front.there(self.site.sel("composer"), secs(2)).await)) }
        all
    }
}

impl Feed for TikTok {
    const FEED: (&'static str, &'static str) = ("foryou", "For You");
    const UNDER: (&'static str, &'static str) = ("video_comment", "video_");
    const KEPT: (&'static str, &'static str) = ("videos", "handle");
    fn chat_with(name: &str) -> String { chat_with(name) }
    fn post_in(url: &str) -> String { video_in(url) }
    fn known_by(post: &Value) -> String { py::text_or_empty(&post["id"]) }
    fn asker(row: &Value) -> String { py::text_or_empty(&row["handle"]) }

    async fn posts_of(&mut self, who: &str, n: usize) -> Got<Vec<Value>> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not a TikTok username")?;
        let t = self.other().await?;
        self.goes(&t, &format!("@{who}")).await?;
        // How often each was seen comes a moment after them.
        let (n, begun) = (Value::from(n), Instant::now());
        let mut all;
        soon!(8000, { all = self.site.told(&t, "posts", &[&self.site.sel, &n]).await.as_array().cloned().unwrap_or_default(); all.iter().any(|p| py::truthy(&p["views"])) || !all.is_empty() && begun.elapsed() > secs(5) });
        Ok(all)
    }
    async fn presses(&mut self, url: &str, which: &str, looks: (f64, f64)) -> Got<bool> {
        let (t, id, _) = self.opens_video(url).await?;
        self.hand.rest(looks.0, looks.1).await;
        self.marks(&t, &id, which).await
    }
    async fn comments(&mut self, url: &str) -> Got<Vec<Value>> {
        let (t, id, _) = self.opens_video(url).await?;
        let mut all = NONE;
        let mut reads = async |most: u64| soon!(most, { all = self.site.told(&t, "comments", &[&self.site.sel]).await; !all[0].is_null() });
        if !reads(1500).await { self.clicks_what(&t, "press", &[&self.site.sel, &id.into(), &"commentButton".into(), &true.into()], 0).await; reads(3000).await; }
        Ok(all.as_array().cloned().unwrap_or_default())
    }

    async fn in_view(&mut self) -> Got<Option<Value>> {
        let t = self.other().await?;
        if !t.url().await.contains("/foryou") { self.goes(&t, "foryou").await?; t.there(self.site.sel("feedItem"), secs(10)).await; }
        let all = self.site.told(&t, "feed", &[&self.site.sel]).await;
        let (all, top) = (all.as_array().cloned().unwrap_or_default(), |v: &Value| v["top"].as_i64().unwrap_or(0));
        let now = all.iter().find(|v| v["playing"] == true).or_else(|| all.iter().filter(|v| top(v) > -v["height"].as_i64().unwrap_or(0) / 2).min_by_key(|v| top(v).abs()));
        Ok(now.map(|v| { let (mut v, by) = (v.clone(), py::text_or_empty(&v["handle"])); v["url"] = if by.is_empty() || v["id"] == "" { String::new() } else { format!("{HOME}@{by}/video/{}", py::text_or_empty(&v["id"])) }.into(); v }))
    }
    async fn goes_on(&mut self) -> Got<()> {
        let t = self.other().await?;
        if !self.clicks_seen(&t, self.site.sel("feedNext"), 0).await { t.press("ArrowDown").await? }
        self.hand.rest(1200.0, 2000.0).await;
        Ok(())
    }
    async fn likes_it(&mut self, one: &Value) -> Got<()> { let t = self.other().await?; self.marks(&t, &py::text_or_empty(&one["id"]), "like").await.map(drop) }

    async fn requests(&mut self) -> Got<Vec<Value>> { self.those_who_ask().await.map(|(_, all)| all) }
    async fn answers_request(&mut self, who: &str, yes: bool) -> Got<()> {
        let (t, all) = self.those_who_ask().await?;
        let row = all.iter().find(|r| !who.is_empty() && r["name"] == *who).ok_or("that request is not there any more")?;
        self.opens_row(&t, row).await?;
        // Its own box has both, whatever language it is in.
        if !self.clicks_what(&t, "requestButton", &[&self.site.sel, &yes.into()], 5000).await { return Err("TikTok offered no way to answer it".into()) }
        self.hand.rest(1000.0, 1600.0).await;
        // To throw one away it asks once more.
        if !yes { self.clicks_what(&t, "sure", &[], 1500).await; self.hand.rest(600.0, 900.0).await }
        Ok(())
    }

    async fn shows_when(&mut self, on: bool) -> Got<Option<()>> {
        let t = self.other().await?;
        self.goes(&t, "setting").await?;
        let mut got;
        soon!(4000, { got = self.site.told(&t, "activity", &[&on.into()]).await; !got.is_null() });
        self.hand.rest(600.0, 1000.0).await;
        Ok((!got.is_null()).then_some(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_who() {
        for (said, is) in [("@Theo.Wav", "theo.wav"), (" https://www.tiktok.com/@Theo.Wav?lang=en ", "theo.wav"), ("tiktok.com/@b_1/", "b_1"), ("a", ""), ("a b", ""), ("é.", ""), ("", ""), ("https://evil.example/@theo", ""), (&*"a".repeat(25), "")] { assert_eq!(user(said), is, "{said}") }
        assert_eq!((chat_with("@Theo.Wav"), chat_with("x"), user_of("tt_theo-wav"), user_of("ttg_0123456789")), ("tt_theo-wav".into(), String::new(), "theo.wav".into(), String::new()));
        for (id, is) in [("tt_ab", true), ("tt_theo-wav", true), (&*group("Lou, Bea"), true), ("ttg_012345678g", false), ("tt_A", false), ("tt_", false), ("ig_ab", false)] { assert_eq!(is_chat(id), is, "{id}") }
        assert_eq!((whose(&json!("/@Theo.Wav?lang=en")), whose(&json!("/tag/a")), whose(&NONE)), ("theo.wav".into(), String::new(), String::new()));
    }

    #[test]
    fn only_its_own_links() {
        for (url, is) in [("https://www.tiktok.com/@a.b/video/7412345678901234567?x=1", "7412345678901234567"), ("https://www.tiktok.com/@a/photo/7412345678901234567", "7412345678901234567"), ("https://www.tiktok.com/@a.b", "")] { assert_eq!(video_in(url), is, "{url}") }
        for (url, is) in [("https://www.tiktok.com/@a/video/1", true), ("https://vm.tiktok.com/abc", true), ("http://www.tiktok.com/", false), ("https://tiktok.com.evil.example/@a/video/7412345678901234567", false), ("https://nottiktok.com/", false)] { assert_eq!(on_tiktok(url), is, "{url}") }
        assert_eq!((live_of("https://www.tiktok.com/@theo.wav/live"), live_of("https://evil.example/@theo/live")), ("theo.wav".into(), String::new()));
        for (url, is) in [("https://p16-sign-va.tiktokcdn.com/a.jpg", true), ("https://p16.tiktokcdn-us.com/a.jpg", true), ("https://p16.tiktokcdn-.com/a", false), ("https://tiktokcdn-us.com.evil.example/a", false), ("http://p16.tiktokcdn.com/a", false), ("https://example.com/tiktokcdn-us.com", false)] { assert_eq!(TikTok::is_its(url), is, "{url}") }
    }

    #[test]
    fn a_message() {
        let of = |kind: &str, media: Value| told(&json!({ "kind": kind, "media": media, "title": "Soup", "author": "theo", "day": "21:43", "reactions": [{ "name": "❤️", "count": 1, "mine": false }] }), |d| (d == "21:43").then_some(5));
        let (at, video) = ("https://www.tiktok.com/@theo/video/7412345678901234567", of("video", json!({ "cover": "https://a/c", "url": "https://www.tiktok.com/@theo/video/7412345678901234567" })));
        assert_eq!((&video["links"], &video["media"], &video["at"], &video["author"], &video["reactions"][0]["mine"]), (&json!([{ "url": at, "title": "Soup" }]), &json!([{ "kind": "card", "url": "https://a/c" }]), &json!(5), &json!({ "name": "theo" }), &NONE));
        assert_eq!(of("video", json!({ "cover": "https://a/c" }))["media"], json!([{ "kind": "cover", "url": "https://a/c" }]));
        assert_eq!(of("live", json!({ "host": "theo" }))["links"][0]["url"], "https://www.tiktok.com/@theo/live");
        assert_eq!((of("photo", json!({ "img": true, "src": "https://a/b" }))["media"].clone(), of("voice", json!({ "audio": true }))["media"].clone()), (json!([{ "kind": "photo", "url": "https://a/b" }]), json!([])));
    }
}
