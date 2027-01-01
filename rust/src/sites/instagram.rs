//! Instagram, as a person uses it in a browser (app/platforms/snapchat/instagrambot.js): its messages, the stories, Reels and posts of
//! others, and its own. What to do and when is the bridge's (bridge/instagram.rs).
use super::{part, seat::{Code, Login, Out, Says, Seat, Social, WORDS, is_at, secs}, six_digits, x::joins};
use crate::{chrome::{Element, Got, Tab}, clock, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::HashMap, ops::{Deref, DerefMut}, path::Path, sync::LazyLock, time::Duration};
use tokio::time::{Instant, sleep};

pub static TABLE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("instagram.json")).expect("the tables"));

const HOME: &str = "https://www.instagram.com/";
const INBOX: &str = "https://www.instagram.com/direct/inbox/";
const NONE: Value = Value::Null;
/// What is over the page.
const OVER: &str = r#"div[role="dialog"], div[role="alertdialog"]"#;
/// Where it says what is wrong.
const SAYS: &[&str] = &["warning"];
const SUSPENDED: &str = "Instagram has suspended this account. Nothing here can undo that.";
/// What its own page names itself by when it asks for somebody's profile.
const WEB: &str = "936619743392459";
/// Its website only takes a story from a phone.
const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";

// ── What its links and names say ────────────────────────────────────────────────────────────────────────────────────────

re! {
    USER_IN = r"^(?:https?://)?(?:www\.)?instagram\.com/([a-z0-9._]{1,30})/?(?:\?.*)?$";
    POST_IN = r"/(?:p|reel|reels|tv)/([A-Za-z0-9_-]{5,24})(?:[/?#]|$)";
    ROOM_IN = r"/direct/t/(\d{5,40})";
    SPLIT_ROWS = r"(?i)^(hidden requests|message requests|requests|general|primary)(\s*\(\d+\))?$";
    SHUT = r"(?i)we suspended your account|your account has been disabled|account was disabled";
    ITS_APP = r"(?i)two-?factor|authentication app|security code|6-digit|enter the code";
    SENT_ONE = r"(?i)we sent (a|an) (code|email|security code)|enter the (confirmation|security) code|check your email|sent you a (code|text)";
    WHICH_WAY = r"(?i)how do you want|choose a way|send (a )?(security )?code";
    A_CHECK = r"(?i)confirm it.s you|solve this puzzle|help us confirm|unusual (login )?activity";
    WRONG = r"(?i)incorrect|wasn.t correct|didn.t match|wrong|try again|couldn.t log you in";
    LATER = r"(?i)try again later|wait a few minutes";
    NOBODY = r"(?i)sorry, this page isn.t available|page not found";
    IS_UP = r"(?i)your (post|reel) has been shared|post shared|reel shared";
    STORY_UP = r"(?i)shared to your story|your story was shared|posted";
}

/// Instagram's own pages, which are never somebody's name.
const PAGES: &[&str] = &["direct", "explore", "reels", "reel", "p", "stories", "accounts", "about", "legal", "developer", "emails", "challenge", "session", "web", "api", "tv", "igtv", "lite", "privacy", "terms", "create"];

/// A username as its id has it, however it was written. Nothing when Instagram gives no such name.
pub fn user(name: &str) -> String {
    let name = name.trim().to_lowercase();
    let n = part(&USER_IN, &name).unwrap_or(name);
    let n = n.strip_prefix('@').unwrap_or(&n);
    if (1..=30).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_')) && !n.starts_with('.') && !n.ends_with('.') && !PAGES.contains(&n) { n.into() } else { String::new() }
}
/// The id of the chat with somebody: the dots in a name are dashes in it.
pub fn chat_with(name: &str) -> String { Some(user(name)).filter(|n| !n.is_empty()).map(|n| format!("ig_{}", n.replace('.', "-"))).unwrap_or_default() }
fn group(room: &str) -> String { if (5..=40).contains(&room.len()) && room.bytes().all(|c| c.is_ascii_digit()) { format!("igg_{room}") } else { String::new() } }
/// Who a chat is with. "" for a group.
pub fn user_of(chat: &str) -> String { chat.strip_prefix("ig_").map(|n| n.replace('-', ".")).unwrap_or_default() }
pub fn is_chat(id: &str) -> bool {
    id.strip_prefix("igg_").is_some_and(|n| !group(n).is_empty()) || id.strip_prefix("ig_").is_some_and(|n| (1..=40).contains(&n.len()) && n.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')))
}
/// The name of a post or a reel in its address. The Reels page's own pages are none.
pub fn post_in(url: &str) -> String { part(&POST_IN, url).filter(|c| !matches!(&*c.to_lowercase(), "audio" | "explore")).unwrap_or_default() }
/// A link of Instagram's, and no other: what it is asked to open comes from messages too.
pub fn on_instagram(url: &str) -> bool { is_at(url, &["instagram.com"]) }
pub fn is_story(url: &str) -> bool { on_instagram(url) && url.contains(".com/stories/") }
fn room_in(url: &str) -> String { part(&ROOM_IN, url).unwrap_or_default() }

// ── What is done on a page that no table has ────────────────────────────────────────────────────────────────────────────

/// What is open of a chat, scrolled: `by` so many screens of it, and to the end of it for 0. Whether it didn't move, and nothing when
/// all of it can be seen.
const SCROLLS: &str = r#"(pane, by) => {
  const was = pane.scrollTop;
  if (by) pane.scrollBy(0, pane.clientHeight * by); else pane.scrollTop = pane.scrollHeight;
  return pane.scrollTop === was;
}"#;
/// One of the emoji it offers: what came up last is on top.
const EMOJI: &str = r#"(want, named) => [...document.querySelectorAll('[role="option"], [role="button"], button')].filter((b) => b.getClientRects().length && !b.querySelector('[role="button"], button') && !/reaction|reacted/i.test(b.getAttribute("aria-label") || "")
  && ((b.innerText || "").trim() === want || named && (b.getAttribute("aria-label") || "").includes(want))).pop() || null"#;
/// The only box there is to write in: some of its windows name theirs nothing at all.
const ONLY: &str = r#"(all) => { const some = [...document.querySelectorAll(all)].filter((e) => e.getClientRects().length && !e.disabled && !e.readOnly && ["", "text", "tel", "number", "textarea"].includes((e.type || "").toLowerCase())); return some.length === 1 ? some[0] : null; }"#;
const LINK: &str = r#"(room) => [...document.querySelectorAll('a[href*="/direct/t/"]')].find((a) => a.getAttribute("href").includes(`/direct/t/${room}`) && a.getClientRects().length) || null"#;
/// What is there and can be seen, of these.
const SEEN: &str = r#"(all) => { for (const q of all) for (const e of document.querySelectorAll(q)) if (e.getClientRects().length) return e.closest('div[role="button"], button') || e; return null; }"#;
const TRUSTS: &str = r#"(all) => { for (const q of all) { const b = [...document.querySelectorAll(q)].find((e) => e.getClientRects().length); if (b) { if (!b.checked) (b.closest("label") || b).click(); return true; } } return false; }"#;
const BY_EMAIL: &str = r#"() => { const r = [...document.querySelectorAll('input[type="radio"], label')].find((e) => /email/i.test((e.closest("label") || e).innerText || "")); if (r) (r.closest("label") || r).click(); return !!r; }"#;
/// Whose row a button is in.
const ROW_OF: &str = r#"(b) => { let row = b; for (let i = 0; i < 6 && row.parentElement; i++) { row = row.parentElement; if (row.querySelector('a[href^="/"]')) break; } return row.querySelector('a[href^="/"]')?.getAttribute("href") || ""; }"#;
const ACTIVITY: &str = r#"(on) => { const s = document.querySelector('input[type="checkbox"], [role="switch"]'); if (!s) return null; if ((s.getAttribute("aria-checked") === "true" || s.checked === true) !== on) (s.closest("label") || s).click(); return true; }"#;
const TEXT: &str = "() => document.body ? document.body.innerText.slice(0, 20000) : ''";

/// What a post, a reel or a story is made of.
pub struct Media { pub data: Vec<u8>, pub kind: String, pub video: bool, pub facts: Value }

pub struct Instagram {
    seat: Seat,
    /// Which conversation each chat is, and whose chats go by a name in its list. The list names nobody otherwise: only an open
    /// conversation says whose it is.
    rooms: HashMap<String, String>,
    names: HashMap<String, Vec<String>>,
    /// Whether the chat that is open takes pictures, and voice messages.
    pub takes: (bool, bool),
}
impl Deref for Instagram { type Target = Seat; fn deref(&self) -> &Seat { &self.seat } }
impl DerefMut for Instagram { fn deref_mut(&mut self) -> &mut Seat { &mut self.seat } }

impl Instagram {
    /// What was found out about a chat, now or the last time it ran.
    pub fn learns(&mut self, chat: &str, name: &str, room: &str) {
        if !is_chat(chat) { return }
        if !room.is_empty() { self.rooms.insert(chat.into(), room.into()); }
        if !name.is_empty() { let all = self.names.entry(name.into()).or_default(); if !all.iter().any(|c| c == chat) { all.push(chat.into()) } }
    }

    async fn goes(&self, t: &Tab, url: &str) -> Got<()> {
        t.goto(url, secs(45)).await?;
        let all = self.any(&["threadList", "composer", "loginUser"], &["main", "article", "div[role='dialog']", "video", "header"]);
        t.there(&all, secs(15)).await;
        self.hand.rest(500.0, 1200.0).await;
        self.clears(t).await;
        Ok(())
    }
    /// What lies over the page. Only in what is over it: a button of the page itself can be called the same.
    async fn clears(&self, t: &Tab) {
        self.site.presses(t, "cookies", &NONE).await;
        self.site.presses(t, "notNow", &OVER.into()).await;
    }
    fn any(&self, what: &[&str], more: &[&str]) -> Value { what.iter().flat_map(|w| self.site.sel(w).as_array().into_iter().flatten().cloned()).chain(more.iter().map(|m| Value::from(*m))).collect() }
    async fn words(&self, t: &Tab) -> String { t.eval(TEXT, &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default() }

    /// The button with these words on it.
    async fn called(&self, t: &Tab, say: &str, within: &Value) -> Option<Element> { let w = &self.site.all["say"][say]; self.site.finds(t, "said", &[&w[0], &w[1], within]).await }
    async fn clicks_on(&self, t: &Tab, say: &str, within: &Value, wait: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(wait);
        loop {
            if let Some(b) = self.called(t, say, within).await { return self.hand.clicks(&b).await.is_ok() }
            if Instant::now() >= end { return false }
            sleep(Duration::from_millis(200)).await;
        }
    }
    async fn seen(&self, t: &Tab, what: &str) -> Option<Element> { t.one(SEEN, &[self.site.sel(what)]).await }

    // ── Who is signed in ───────────────────────────────────────────────────────────────────────────────────────────────

    async fn is_in(&self, t: &Tab) -> bool {
        let at = t.url().await;
        if ["/accounts/login", "/challenge", "/accounts/suspended"].iter().any(|p| at.contains(p)) { return false }
        let all = t.ask("Network.getCookies", json!({ "urls": [HOME] })).await.unwrap_or_default();
        all["cookies"].as_array().is_some_and(|a| a.iter().any(|c| c["name"] == "sessionid" && c["value"].as_str().is_some_and(|v| v.len() > 10)))
    }
    async fn is_shut(&self, t: &Tab) -> bool { let at = t.url().await; at.contains("/accounts/suspended") || at.contains("/accounts/disabled") || SHUT.is_match(py::cut(&self.words(t).await, 3000)) }
    async fn complaint(&self, t: &Tab) -> String {
        for q in self.site.sel("loginError").as_array().into_iter().flatten() {
            let Some(e) = t.find(&json!([q]), Duration::ZERO).await else { continue };
            let said = e.eval(WORDS, &[]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default();
            if !said.is_empty() && said.chars().count() < 300 { return said }
        }
        String::new()
    }
    async fn code_box(&self, t: &Tab) -> Option<Element> {
        match t.find(&self.any(&["twoFactor", "challengeCode"], &[]), Duration::ZERO).await { Some(e) => Some(e), None => t.one(ONLY, &[&"input".into()]).await }
    }
    /// Writes a code it was asked for, and has this computer remembered so that it isn't asked every time.
    async fn gives(&self, t: &Tab, at: &Element, digits: &str) -> Got<()> {
        self.hand.writes(t, at, digits).await?;
        self.hand.rest(300.0, 700.0).await;
        let _ = t.eval(TRUSTS, &[self.site.sel("trustDevice")]).await;
        if !self.clicks_on(t, "confirm", &NONE, 0).await { t.press("Enter").await? }
        // Not asked for again before it has been looked at.
        soon!(6000, self.is_in(t).await || at.eval("(e) => e.isConnected", &[]).await.ok().is_none_or(|v| v == false) || !self.complaint(t).await.is_empty());
        Ok(())
    }

    /// What comes after the password. None: it is in.
    async fn is_let_in(&self, t: &Tab, with: &Login, says: &Says, code: &Code) -> Option<Out> {
        let (end, mut own, mut sent, mut chose) = (Instant::now() + secs(300), 0, 0, false);
        while Instant::now() < end {
            self.hand.rest(1200.0, 2500.0).await;
            self.clears(t).await;
            if self.is_in(t).await {
                // "Save your login info?"
                if self.clicks_on(t, "saveLogin", &NONE, 0).await { self.hand.rest(800.0, 1200.0).await }
                self.clears(t).await;
                return None
            }
            if self.is_shut(t).await { return Some(Out::person(SUSPENDED)) }
            let (at, words) = (t.url().await, py::cut(&self.words(t).await, 3000).to_string());
            let app = ITS_APP.is_match(&words) && !SENT_ONE.is_match(&words) || at.contains("/accounts/login/two_");
            let bad = self.complaint(t).await;
            if app && !with.key.is_empty() && let Some(b) = self.code_box(t).await {
                if own == 2 { return Some(Out::person("Instagram did not take the code made from its 2FA key.")) }
                own += 1;
                // One in its last seconds is over when it gets there, and one that was wrong isn't right the second time.
                let left = 30 - clock::secs() % 30;
                if left < 5 || own == 2 { sleep(Duration::from_secs_f64((left as f64 + 1.0) * self.hand.pace)).await }
                let Some(digits) = six_digits(&with.key, clock::secs()) else { return Some(Out::person("That 2FA key is not one Instagram could have given.")) };
                says("two-factor").await;
                if let Err(why) = self.gives(t, &b, &digits).await { return Some(why.into()) }
                continue
            }
            if app || at.contains("/challenge") || SENT_ONE.is_match(&words) {
                // Of the ways it offers, email is the one that can be read from here.
                if WHICH_WAY.is_match(&words) && !chose && t.eval(BY_EMAIL, &[]).await == Ok(true.into()) {
                    chose = true;
                    self.hand.rest(600.0, 1000.0).await;
                    self.clicks_on(t, "confirm", &NONE, 1000).await;
                    continue
                }
                if let Some(b) = self.code_box(t).await {
                    let digits = if sent == 2 { String::new() } else { code().await };
                    if digits.is_empty() { return Some(Out::person("Instagram asked for a code and there was none to give it.")) }
                    sent += 1;
                    if let Err(why) = self.gives(t, &b, &digits).await { return Some(why.into()) }
                    continue
                }
            }
            if self.is_asked().await || A_CHECK.is_match(&words) {
                if self.is_helped(says).await { continue }
                return Some(Out::person("Instagram put up a check only a person can pass."))
            }
            if LATER.is_match(&bad) { return Some(bad.into()) }
            if WRONG.is_match(&bad) { return Some(Out::person(format!("Instagram did not take the login: {} Check the password on the Accounts page.", py::cut(&bad, 160)))) }
        }
        Some(String::from("Instagram did not finish the sign-in.").into())
    }

    // ── Its chats ──────────────────────────────────────────────────────────────────────────────────────────────────────

    /// The chats on the page now, those it knows with the id the app knows them by.
    async fn rows(&self, t: &Tab) -> Vec<Value> {
        let Value::Array(all) = self.site.reads(t, "readList", &NONE).await else { return vec![] };
        all.into_iter().filter(|r| !SPLIT_ROWS.is_match(py::text_or_empty(&r["name"]).trim())).map(|mut r| {
            let (room, name) = (py::text_or_empty(&r["id"]), py::text_or_empty(&r["name"]));
            let chat = if room.is_empty() { self.names.get(&name).filter(|c| c.len() == 1).map(|c| c[0].clone()) } else { self.rooms.iter().find(|(_, n)| **n == room).map(|(c, _)| c.clone()) };
            (r["chat"], r["room"]) = (chat.unwrap_or_default().into(), room.into());
            r
        }).collect()
    }
    /// Opens a row of the list, and waits until the address says which it is: nowhere else does.
    async fn opens_row(&self, t: &Tab, row: &Value) -> Got<String> {
        let (was, name) = (room_in(&t.url().await), py::text_or_empty(&row["name"]));
        let r = self.site.finds(t, "readList", &[&self.site.sel, &json!({ "name": name, "index": row["index"] })]).await.ok_or("that chat is not on the list any more")?;
        self.hand.clicks(&r).await?;
        if !soon!(6000, { let now = room_in(&t.url().await); !now.is_empty() && now != was }) {
            // It was open already, if it is theirs.
            let now = self.chat_on(t).await;
            if was.is_empty() || now["name"] != *name { return Err("the chat would not open".into()) }
        }
        Ok(room_in(&t.url().await))
    }
    async fn chat_on(&self, t: &Tab) -> Value { self.site.reads(t, "readChat", &self.me()).await }
    async fn goes_in(&self, t: &Tab, room: &str) -> Got<()> {
        if room_in(&t.url().await) == room { return Ok(()) }
        let clicked = match t.one(LINK, &[&room.into()]).await { Some(a) => self.hand.clicks(&a).await.is_ok() && soon!(4000, room_in(&t.url().await) == room), None => false };
        if !clicked { self.goes(t, &format!("{HOME}direct/t/{room}/")).await? }
        Ok(())
    }
    /// What was said comes a moment after the box to write in. Whether the chat that is open is with them.
    async fn is_with(&self, t: &Tab, who: &str) -> Got<bool> {
        if !t.there(self.site.sel("composer"), secs(12)).await { return Err("the chat would not open".into()) }
        // Its head can be that of the one before for a moment.
        Ok(soon!(4000, { let now = self.chat_on(t).await; let u = py::text_or_empty(&now["username"]); who.is_empty() || u == who || u.is_empty() && !now["messages"][0].is_null() }))
    }

    /// Has a chat on the page. It stays there, so that one that is open already is only looked at.
    async fn opens(&mut self, chat: &str) -> Got<Tab> {
        if !is_chat(chat) { return Err("not a chat id".into()) }
        let t = self.chats().await?;
        let here = t.url().await;
        if self.open.as_ref().is_some_and(|(c, url)| c == chat && *url == here) && t.there(self.site.sel("composer"), Duration::ZERO).await { return Ok(t) }
        self.open = None;
        let who = user_of(chat);
        let mut is = false;
        if let Some(room) = self.rooms.get(chat).cloned().or_else(|| chat.strip_prefix("igg_").map(String::from)) {
            self.goes_in(&t, &room).await?;
            is = self.is_with(&t, &who).await?;
            if !is { self.rooms.remove(chat); }
        }
        if who.is_empty() && !is { return Err("the chat would not open".into()) }
        if !is {
            self.to_chats(false).await?;
            let row = self.rows(&t).await.into_iter().find(|r| r["chat"] == *chat);
            if let Some(r) = row && self.opens_row(&t, &r).await.is_ok() { is = self.is_with(&t, &who).await? }
        }
        if !is {
            // Somebody it never talked to is written to from their page.
            self.goes(&t, &format!("{HOME}{who}/")).await?;
            let head = self.head(&t).await;
            if !self.clicks_on(&t, "message", &head, 5000).await { return Err("Instagram does not let this account message them".into()) }
            if !self.is_with(&t, &who).await? { return Err("the chat that opened is somebody else's".into()) }
        }
        self.hand.rest(300.0, 600.0).await;
        let url = t.url().await;
        self.learns(chat, "", &room_in(&url));
        self.open = Some((chat.into(), url));
        Ok(t)
    }
    /// The top of somebody's page. Further down are people it suggests, with the same buttons.
    async fn head(&self, t: &Tab) -> Value { if t.there(&json!(["header"]), secs(4)).await { "header".into() } else { NONE } }

    async fn scrolls(&self, t: &Tab, by: f64) -> Option<bool> { self.site.finds(t, "readChat", &[&self.site.sel, &self.me(), &"box".into()]).await?.eval(SCROLLS, &[&by.into()]).await.ok()?.as_bool() }
    async fn what_is_said(&mut self, t: &Tab) -> Option<Vec<Value>> {
        let now = self.chat_on(t).await;
        self.takes = (now["photoButton"] == true, self.site.has(t, "audioInput").await);
        now["messages"].as_array().map(|a| a.iter().map(told).collect())
    }

    /// One message with the mouse on it: what can be done with it only shows then.
    async fn points_at(&mut self, chat: &str, n: i64) -> Got<(Tab, Element)> {
        let t = self.opens(chat).await?;
        let row = self.site.finds(&t, "readChat", &[&self.site.sel, &self.me(), &n.into()]).await.ok_or("that message is not on the page")?;
        row.hover().await?;
        self.hand.rest(300.0, 700.0).await;
        Ok((t, row))
    }
    /// One of its buttons, by what it is or by what it says.
    async fn of_it(&self, t: &Tab, row: &Element, what: &str, say: &str) -> bool {
        match self.site.under(row, what).await { Some(b) => self.hand.clicks(&b).await.is_ok(), None => self.clicks_on(t, say, &NONE, 500).await }
    }

    /// Some builds send a file as soon as it is picked, and others show it first.
    async fn puts_in(&self, t: &Tab, at: &Element, file: &Path) -> Got<()> {
        let last = |now: Value| now["messages"].as_array().and_then(|a| a.last().cloned()).unwrap_or(NONE);
        let (before, was) = (self.site.said(t, SAYS).await, last(self.chat_on(t).await));
        at.picks(&[file]).await?;
        self.hand.rest(1200.0, 2200.0).await;
        if let Some(b) = self.seen(t, "sendButton").await { self.hand.clicks(&b).await?; } else { self.clicks_on(t, "send", &NONE, 800).await; }
        self.hand.rest(1500.0, 2500.0).await;
        as_sent(self.minds(t, &before, SAYS).await)?;
        // A big one takes a while to go up, and what is done there meanwhile would be lost.
        soon!(8000, { let now = last(self.chat_on(t).await); now["mine"] == true && now["text"] == "" && (&now["idx"], &now["media"]) != (&was["idx"], &was["media"]) });
        Ok(())
    }

    // ── People ─────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Who would like to write to it.
    pub async fn requests(&mut self) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}direct/requests/")).await?;
        soon!(4000, !self.rows(&t).await.is_empty());
        Ok(self.rows(&t).await)
    }
    /// `who`: as `requests` has them.
    pub async fn answers_request(&mut self, who: &str, yes: bool) -> Got<()> {
        let all = self.requests().await?;
        let row = all.iter().find(|r| !who.is_empty() && (r["name"] == *who || r["id"] == *who)).ok_or("that request is not there any more")?;
        let t = self.other().await?;
        if row["id"] == "" { self.opens_row(&t, row).await?; } else { self.goes_in(&t, &py::text_or_empty(&row["id"])).await? }
        if !self.clicks_on(&t, if yes { "accept" } else { "remove" }, &NONE, 5000).await { return Err("Instagram offered no way to answer it".into()) }
        self.hand.rest(800.0, 1400.0).await;
        // To throw one away it asks once more.
        if !yes { self.clicks_on(&t, "remove", &OVER.into(), 1500).await; self.hand.rest(600.0, 900.0).await }
        Ok(())
    }

    /// Whether it wasn't following them already.
    pub async fn follows(&mut self, who: &str) -> Got<bool> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not an Instagram username")?;
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}{who}/")).await?;
        let head = self.head(&t).await;
        if head.is_null() && NOBODY.is_match(&self.words(&t).await) { return Err("nobody on Instagram is called that".into()) }
        soon!(4000, self.called(&t, "follow", &head).await.is_some() || self.called(&t, "followed", &head).await.is_some());
        if self.called(&t, "followed", &head).await.is_some() { return Ok(false) }
        let before = self.site.said(&t, SAYS).await;
        if !self.clicks_on(&t, "follow", &head, 0).await { return Err("Instagram offered no way to follow them".into()) }
        let did = soon!(5000, self.called(&t, "followed", &head).await.is_some());
        self.minds(&t, &before, SAYS).await?;
        if did { Ok(true) } else { Err("Instagram did not take it".into()) }
    }
    /// Who follows it, and whether it follows them too.
    pub async fn followers(&mut self) -> Got<Vec<Value>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}{}/followers/", self.me)).await?;
        soon!(5000, self.site.reads(&t, "followers", &NONE).await.as_array().is_some_and(|a| !a.is_empty()));
        Ok(self.site.reads(&t, "followers", &NONE).await.as_array().cloned().unwrap_or_default())
    }
    /// Of those who wait to follow a private account, so many let in.
    pub async fn lets_in(&mut self, most: usize) -> Got<Vec<String>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}accounts/activity/?followRequests=true")).await?;
        let (mut done, mut last) = (Vec::new(), None);
        for _ in 0..most {
            // The one before can still be on the list for a moment.
            let mut next = None;
            soon!(3000, {
                if let Some(b) = self.called(&t, "letIn", &NONE).await && let Ok(who) = b.eval(ROW_OF, &[]).await && last.as_ref() != Some(&who) { next = Some((b, who)) }
                next.is_some()
            });
            let Some((b, row)) = next else { break };
            if self.hand.clicks(&b).await.is_err() { continue }
            let who = py::text_or_empty(&row);
            last = Some(row);
            done.push(Some(user(who.trim_matches('/'))).filter(|w| !w.is_empty()).map_or("somebody".into(), |w| format!("@{w}")));
            self.hand.rest(3000.0, 7000.0).await;
        }
        Ok(done)
    }

    /// Somebody's page, without going to it: as its own asks for it, or else what is written in theirs.
    pub async fn profile(&self, who: &str) -> Got<Value> {
        let run = |what: &str| self.site.all["run"][what].as_str().unwrap_or("").to_string();
        let t = &self.front;
        for (f, with) in [("profile", vec![Value::from(who), WEB.into()]), ("profileFrom", vec![who.into()])] {
            let p = t.eval(&run(f), &with.iter().collect::<Vec<_>>()).await.unwrap_or_default();
            if p.is_object() { return Ok(p) }
        }
        Err("Instagram would not say who that is".into())
    }

    // ── Stories ────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// Somebody's stories, each looked at for a few seconds: they see that it did. `one`: only that one, with something said to it.
    pub async fn stories(&mut self, who: &str, most: usize, one: Option<(&str, &str, &str)>) -> Got<Vec<Value>> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not an Instagram username")?;
        let t = self.other().await?;
        let (at, text, emoji) = one.unwrap_or_default();
        let own = format!("{HOME}stories/{who}/");
        self.goes(&t, if at.starts_with(&own) { at } else { &own }).await?;
        // It asks before it plays them, because they will see it.
        let now = || async { self.site.reads(&t, "storyNow", &NONE).await };
        soon!(5000, { let s = now().await; py::truthy(&s["id"]) && (py::truthy(&s["video"]) || py::truthy(&s["reply"])) || self.clicks_on(&t, "seeStory", &NONE, 0).await });
        soon!(3000, py::truthy(&now().await["id"]));
        let mut seen: Vec<Value> = Vec::new();
        for _ in 0..most {
            let s = now().await;
            if !py::truthy(&s["id"]) || s["username"] != *who || seen.iter().any(|o| o["id"] == s["id"]) { break }
            if s["video"] == true { self.hand.rest(6000.0, 12_000.0).await } else { self.hand.rest(3000.0, 6000.0).await }
            let id = s["id"].clone();
            seen.push(s);
            if one.is_some() { self.answers_it(&t, text, emoji).await?; break }
            match self.seen(&t, "storyNext").await { Some(b) => { let _ = self.hand.clicks(&b).await; } None => t.press("ArrowRight").await? }
            if !soon!(3000, now().await["id"] != id) { break }
        }
        if seen.is_empty() { Err("they have no story up".into()) } else { Ok(seen) }
    }
    async fn answers_it(&self, t: &Tab, text: &str, emoji: &str) -> Got<()> {
        if text.is_empty() && !emoji.is_empty() && let Some(b) = self.seen(t, "storyLike").await { self.hand.clicks(&b).await?; self.hand.rest(700.0, 1100.0).await; return Ok(()) }
        self.says(t, if text.is_empty() { emoji } else { text }, "storyReply", "sendButton", SAYS).await
    }

    // ── Reels ──────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// The one that plays, or the nearest to being seen. Its place on the page is its `index`.
    pub async fn reel(&mut self) -> Got<Option<Value>> {
        let t = self.other().await?;
        if !t.url().await.contains(".com/reel") { self.goes(&t, &format!("{HOME}reels/")).await?; t.there(&json!(["video"]), secs(8)).await; }
        let mut all = self.site.reads(&t, "reels", &NONE).await.as_array().cloned().unwrap_or_default();
        for (i, r) in all.iter_mut().enumerate() { r["index"] = i.into() }
        let far = |r: &Value| r["top"].as_i64().unwrap_or(0).abs();
        let best = all.iter().filter(|r| r["playing"] == true).min_by_key(|r| far(r)).or_else(|| all.iter().filter(|r| r["top"].as_i64() > r["height"].as_i64().map(|h| -h / 2)).min_by_key(|r| far(r))).cloned();
        Ok(best)
    }
    pub async fn next_reel(&mut self) -> Got<()> { let t = self.other().await?; t.press("ArrowDown").await?; self.hand.rest(1400.0, 2300.0).await; Ok(()) }
    pub async fn likes_reel(&mut self, index: &Value) -> Got<()> {
        let t = self.other().await?;
        let b = self.site.finds(&t, "reels", &[&self.site.sel, index]).await.ok_or("there is no way to like it")?;
        self.hand.clicks(&b).await?;
        self.hand.rest(900.0, 1500.0).await;
        Ok(())
    }

    // ── Posts ──────────────────────────────────────────────────────────────────────────────────────────────────────────

    /// What somebody posted, as their page shows it: what is pinned first, then the newest.
    pub async fn posts_of(&mut self, who: &str, n: usize) -> Got<Vec<Value>> {
        let who = Some(user(who)).filter(|w| !w.is_empty()).ok_or("not an Instagram username")?;
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}{who}/")).await?;
        let n = Value::from(n);
        soon!(7000, self.site.reads(&t, "posts", &n).await.as_array().is_some_and(|a| !a.is_empty()) || NOBODY.is_match(&self.words(&t).await));
        Ok(self.site.reads(&t, "posts", &n).await.as_array().cloned().unwrap_or_default())
    }
    async fn opens_post(&mut self, url: &str) -> Got<Tab> {
        let code = post_in(url);
        if !on_instagram(url) || code.is_empty() { return Err("that is not on Instagram".into()) }
        let t = self.other().await?;
        if !t.url().await.contains(&code) { self.goes(&t, url.split(['?', '#']).next().unwrap_or(url)).await? }
        if t.there(&json!(["article", "main img", "main video"]), secs(8)).await { Ok(t) } else { Err("that post is not on Instagram any more".into()) }
    }
    /// like or save. Whether that is new. `looks`: for how long it looks at the post first.
    pub async fn presses(&mut self, url: &str, which: &str, looks: (f64, f64)) -> Got<bool> {
        let t = self.opens_post(url).await?;
        let (which, yes) = (Value::from(which), Value::from(true));
        let run = self.site.all["run"]["mark"].as_str().unwrap_or("");
        let is_on = || async { t.eval(run, &[&which]).await.unwrap_or_default()["on"] == true };
        self.hand.rest(looks.0, looks.1).await;
        if is_on().await { return Ok(false) }
        let before = self.site.said(&t, SAYS).await;
        let b = t.one(run, &[&which, &yes]).await.ok_or("there is no way to do that here")?;
        self.hand.clicks(&b).await?;
        let did = soon!(3000, is_on().await);
        self.minds(&t, &before, SAYS).await?;
        if did { Ok(true) } else { Err("Instagram did not take it".into()) }
    }

    /// What people say under a post.
    pub async fn comments(&mut self, url: &str) -> Got<Vec<Value>> {
        let t = self.opens_post(url).await?;
        t.there(&json!(["ul li"]), secs(4)).await;
        if self.clicks_on(&t, "moreComments", &NONE, 0).await { self.hand.rest(1200.0, 1900.0).await }
        Ok(self.site.reads(&t, "comments", &self.me()).await.as_array().cloned().unwrap_or_default())
    }
    /// Under a post: to somebody's comment there, or to the post itself.
    pub async fn comments_on(&mut self, url: &str, to: Option<&Value>, text: &str) -> Got<()> {
        let t = match to {
            Some(c) => {
                self.comments(url).await?;
                let t = self.other().await?;
                let b = self.site.finds(&t, "comments", &[&self.site.sel, &self.me(), c]).await.ok_or("the comment is not on Instagram any more")?;
                self.hand.clicks(&b).await?;
                self.hand.rest(600.0, 1200.0).await;
                t
            }
            None => self.opens_post(url).await?,
        };
        let at = t.find(self.site.sel("commentBox"), secs(4)).await.ok_or("Instagram does not let anybody comment there")?;
        let before = self.site.said(&t, SAYS).await;
        // To a comment it begins with their name, which stays.
        if to.is_some() { self.hand.adds(&t, &at, text).await? } else { self.hand.rest(1000.0, 3000.0).await; self.hand.writes(&t, &at, text).await? }
        self.hand.rest(500.0, 1100.0).await;
        if !self.clicks_on(&t, "post", &NONE, 1500).await { t.press("Enter").await? }
        let gone = soon!(8000, at.eval(r#"(e) => !e.isConnected || !(e.value ?? e.innerText ?? "").trim()"#, &[]).await.ok().is_none_or(|v| v == true));
        self.minds(&t, &before, SAYS).await?;
        if gone { return Ok(()) }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }

    /// A picture or a video of its own. Where it is, once it is up, as far as its own page says.
    pub async fn posts(&mut self, file: &Path, caption: &str) -> Got<String> {
        let t = self.other().await?;
        self.goes(&t, HOME).await?;
        let before = self.site.said(&t, SAYS).await;
        if !self.clicks_on(&t, "create", &NONE, 5000).await && let Some(b) = self.seen(&t, "createButton").await { self.hand.clicks(&b).await? }
        self.hand.rest(900.0, 1500.0).await;
        self.clicks_on(&t, "createWhat", &NONE, 800).await;
        let at = match t.find(self.site.sel("createInput"), secs(5)).await { Some(at) => at, None => { self.clicks_on(&t, "fromComputer", &NONE, 1000).await; t.find(self.site.sel("createInput"), secs(3)).await.ok_or("Instagram's window for a new post did not open")? } };
        at.picks(&[file]).await?;
        // How it is cut, and how it is coloured, come before its words.
        let mut words = None;
        for _ in 0..4 {
            self.hand.rest(1200.0, 2200.0).await;
            words = t.find(self.site.sel("createCaption"), secs(1)).await;
            if words.is_some() || !self.clicks_on(&t, "next", &OVER.into(), 15_000).await { break }
        }
        let got = async {
            let at = words.ok_or("Instagram's window for a new post stayed shut")?;
            if !caption.is_empty() { self.hand.writes(&t, &at, caption).await?; self.hand.rest(500.0, 1000.0).await }
            if !self.clicks_on(&t, "share", &OVER.into(), 3000).await { return Err(String::from("there is no way to share it")) }
            let up = soon!(120_000, IS_UP.is_match(&self.words(&t).await) || self.minds(&t, &before, SAYS).await.is_err());
            self.minds(&t, &before, SAYS).await?;
            if up { Ok(()) } else { Err("Instagram did not say that it is up: look on the phone".into()) }
        }.await;
        if let Err(why) = got { self.clicks_on(&t, "close", &NONE, 0).await; self.clicks_on(&t, "discard", &NONE, 2000).await; return Err(why) }
        self.clicks_on(&t, "close", &NONE, 1000).await;
        let me = self.me.clone();
        Ok(newest(&self.posts_of(&me, 6).await.unwrap_or_default()))
    }
    /// A story of its own. Only the phone's version of the website takes one.
    pub async fn puts_up_a_story(&mut self, file: &Path, caption: &str) -> Got<()> {
        self.rests().await;
        let t = self.other().await?;
        t.ask("Emulation.setUserAgentOverride", json!({ "userAgent": PHONE, "platform": "iPhone" })).await?;
        t.ask("Emulation.setDeviceMetricsOverride", json!({ "width": 414, "height": 896, "deviceScaleFactor": 2, "mobile": true })).await?;
        t.ask("Emulation.setTouchEmulationEnabled", json!({ "enabled": true })).await?;
        let got = self.story_from(&t, file, caption).await;
        // The next page is a computer's again.
        self.rests().await;
        got
    }
    async fn story_from(&self, t: &Tab, file: &Path, caption: &str) -> Got<()> {
        self.goes(t, HOME).await?;
        let input = json!(["input[type='file']"]);
        if !t.there(&input, Duration::ZERO).await { self.clicks_on(t, "addStory", &NONE, 4000).await; }
        let at = t.find(&input, secs(3)).await.ok_or("Instagram's website takes no stories from this account. It can post a picture or a reel instead.")?;
        at.picks(&[file]).await?;
        self.hand.rest(3000.0, 4500.0).await;
        if !caption.is_empty() && let Some(b) = t.find(self.site.sel("createCaption"), Duration::ZERO).await { self.hand.writes(t, &b, caption).await?; self.hand.rest(400.0, 800.0).await }
        if !self.clicks_on(t, "shareStory", &NONE, 8000).await { return Err("there is no way to share it".into()) }
        if soon!(80_000, STORY_UP.is_match(&self.words(t).await)) { Ok(()) } else { Err("Instagram did not say that it is up: look on the phone".into()) }
    }

    /// The picture or the video of a post or a story, whose it is, and its words.
    pub async fn media(&mut self, url: &str) -> Got<Media> {
        if !is_story(url) { self.opens_post(url).await?; }
        let t = self.other().await?;
        if is_story(url) { self.goes(&t, url.split(['?', '#']).next().unwrap_or(url)).await?; self.clicks_on(&t, "seeStory", &NONE, 2500).await; }
        soon!(8000, py::truthy(&self.site.reads(&t, "media", &self.me()).await["src"]));
        let m = self.site.reads(&t, "media", &self.me()).await;
        let src = m["src"].as_str().filter(|s| !s.is_empty()).ok_or("Instagram would not give what is in it")?;
        let (data, kind) = self.site.fetches(&t, src).await?;
        Ok(Media { data, kind, video: m["video"] == true, facts: json!({ "author": m["author"], "caption": m["caption"] }) })
    }

    // ── Its Note, and who sees that it is there ────────────────────────────────────────────────────────────────────────

    /// The line above its name in everybody's list of chats.
    pub async fn notes(&mut self, text: &str) -> Got<()> {
        let t = self.other().await?;
        self.goes(&t, INBOX).await?;
        if !self.clicks_on(&t, "note", &NONE, 5000).await { return Err("Instagram has no Notes for this account".into()) }
        self.hand.rest(900.0, 1600.0).await;
        let at = match t.find(self.site.sel("noteBox"), secs(3)).await { Some(at) => at, None => t.one(ONLY, &[&"textarea, div[role=textbox], input".into()]).await.ok_or("there is no box to write its Note in")? };
        let before = self.site.said(&t, SAYS).await;
        self.hand.writes(&t, &at, text).await?;
        self.hand.rest(400.0, 800.0).await;
        if !self.clicks_on(&t, "noteDone", &NONE, 1500).await { t.press("Enter").await? }
        let gone = soon!(5000, at.eval("(e) => !e.isConnected || !e.getClientRects().length", &[]).await.ok().is_none_or(|v| v == true));
        self.minds(&t, &before, SAYS).await?;
        if gone { Ok(()) } else { Err("the window for its Note stayed open".into()) }
    }
    /// Whether others see when it is there. None: this account has no such switch.
    pub async fn shows_when(&mut self, on: bool) -> Got<Option<()>> {
        let t = self.other().await?;
        self.goes(&t, &format!("{HOME}accounts/activity_status/")).await?;
        t.there(self.site.sel("activityStatus"), secs(4)).await;
        let got = t.eval(ACTIVITY, &[&on.into()]).await?;
        self.hand.rest(600.0, 1000.0).await;
        Ok((got == true).then_some(()))
    }
}

/// The newest of somebody's posts: what they pinned is before it.
pub fn newest(all: &[Value]) -> String { all.iter().find(|p| !py::truthy(&p["pinned"])).or(all.first()).map(|p| py::text_or_empty(&p["url"])).unwrap_or_default() }

/// Somebody who doesn't know it gets it as a request, which is no reason to send it again.
fn as_sent(got: Got<()>) -> Got<()> { got.or_else(|why| if why.contains("message request") { Ok(()) } else { Err(why) }) }

/// A message as every site's are: what is in it as a list, with where it is.
fn told(m: &Value) -> Value {
    let (mut one, kind, media) = (m.clone(), m["kind"].as_str().unwrap_or(""), &m["media"]);
    let at = |k: &str| media[k].as_str().filter(|u| !u.is_empty());
    let what = match kind { "photo" | "gif" | "clip" | "voice" => at("src").map(|u| (kind, u)), _ => at("cover").map(|u| ("cover", u)) };
    one["media"] = what.map_or(json!([]), |(kind, url)| json!([{ "kind": kind, "url": url }]));
    // The page says whose a reaction is only where it is its own.
    if let Some(all) = one["reactions"].as_array_mut() { for r in all.iter_mut().filter(|r| r["mine"] == false) { r["mine"] = NONE } }
    one["author"] = m["author"].as_str().filter(|a| !a.is_empty()).map_or(NONE, |a| json!({ "name": a }));
    one
}

impl Social for Instagram {
    fn sits(at: Seat) -> Self { Instagram { seat: at, rooms: HashMap::new(), names: HashMap::new(), takes: (true, false) } }
    const BEGIN: &'static str = "i";
    const AT: &'static str = "@";
    const TAKES_BACK: bool = true;
    fn is_chat(id: &str) -> bool { is_chat(id) }
    fn user_of(chat: &str) -> String { user_of(chat) }
    fn is_its(url: &str) -> bool { is_at(url, &["cdninstagram.com", "fbcdn.net"]) }

    async fn comes_home(&mut self) -> Got<bool> {
        let t = self.chats().await?;
        self.open = None;
        self.goes(&t, INBOX).await?;
        Ok(self.is_in(&t).await)
    }

    async fn signs_in(&mut self, with: &Login, says: &Says, code: &Code) -> Result<(), Out> {
        let t = self.chats().await?;
        self.open = None;
        if self.is_shut(&t).await { return Err(Out::person(SUSPENDED)) }
        if with.password.is_empty() { return Err(Out::person("Its session has run out and no password was saved. Sign it in again on Accounts.")) }
        says("signing-in").await;
        if !t.url().await.contains("/accounts/login") { self.goes(&t, &format!("{HOME}accounts/login/")).await? }
        if self.is_in(&t).await { return Ok(()) }
        let (Some(name), Some(pass)) = (t.find(self.site.sel("loginUser"), secs(15)).await, t.find(self.site.sel("loginPassword"), secs(5)).await) else { return Err(Out::person("Instagram's login page did not look as expected.")) };
        for (at, words) in [(&name, &*self.me), (&pass, &*with.password)] {
            self.hand.writes(&t, at, words).await?;
            self.hand.rest(400.0, 1000.0).await;
        }
        if !self.clicks_on(&t, "logIn", &NONE, 1000).await { t.press("Enter").await? }
        self.is_let_in(&t, with, says, code).await.map_or(Ok(()), Err)
    }

    async fn to_chats(&mut self, anew: bool) -> Got<bool> {
        let t = self.chats().await?;
        if anew || !t.url().await.contains("instagram.com/direct/") || !self.site.has(&t, "threadList").await {
            self.open = None;
            self.goes(&t, INBOX).await?;
            t.there(self.site.sel("threadList"), secs(8)).await;
        }
        if !self.site.has(&t, "threadList").await { return Ok(false) }
        self.hears(&t, "threadList").await
    }

    async fn lists(&mut self) -> Got<Vec<Value>> {
        if !self.to_chats(false).await? || !self.is_in(&self.front).await { return Err("its list of chats is not on the page".into()) }
        Ok(self.rows(&self.front).await)
    }

    /// Opens one that says that something in it is new, and has a look at whose it is.
    async fn whose(&mut self, row: &Value) -> Got<Value> {
        let t = self.chats().await?;
        self.open = None;
        let (mut row, mut room) = (row.clone(), py::text_or_empty(&row["id"]));
        if room.is_empty() { room = self.opens_row(&t, &row).await? } else { self.goes_in(&t, &room).await? }
        self.is_with(&t, "").await?;
        self.hand.rest(400.0, 800.0).await;
        let now = self.chat_on(&t).await;
        let who = py::text_or_empty(&now["username"]);
        let chat = if py::truthy(&row["group"]) || who.is_empty() { group(&room) } else { chat_with(&who) };
        if !is_chat(&chat) { return Err("it doesn't say whose it is".into()) }
        let name = [py::text_or_empty(&row["name"]), py::text_or_empty(&now["name"])].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| format!("@{who}"));
        self.learns(&chat, &name, &room);
        (row["chat"], row["room"], row["group"], row["name"]) = (chat.as_str().into(), room.into(), chat.starts_with("igg_").into(), name.into());
        self.open = Some((chat, t.url().await));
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
        as_sent(self.says(&t, text, "composer", "sendButton", SAYS).await)
    }

    async fn sends_picture(&mut self, chat: &str, file: &Path) -> Got<()> {
        let t = self.opens(chat).await?;
        let input = json!(["input[type='file']"]);
        // On some builds it is only there once its button was pressed.
        if !t.there(&input, Duration::ZERO).await { self.clicks_on(&t, "addPhoto", &NONE, 1000).await; }
        let at = t.find(&input, secs(3)).await.ok_or("nowhere to put a picture")?;
        self.puts_in(&t, &at, file).await
    }

    /// The same one once more takes it back.
    async fn reacts(&mut self, chat: &str, n: i64, emoji: &str) -> Got<()> {
        let (t, row) = self.points_at(chat, n).await?;
        if !self.of_it(&t, &row, "reactButton", "react").await { return Err("no way to react to that".into()) }
        self.hand.rest(600.0, 1000.0).await;
        // The six it offers at once, and any other by looking for it.
        let (want, no, yes) = (Value::from(emoji), Value::from(false), Value::from(true));
        let mut one = t.one(EMOJI, &[&want, &no]).await;
        if one.is_none() && let Some(at) = t.find(self.site.sel("emojiSearch"), secs(1)).await {
            self.hand.writes(&t, &at, emoji).await?;
            soon!(3000, { one = t.one(EMOJI, &[&want, &yes]).await; one.is_some() });
        }
        let Some(one) = one else { let _ = t.press("Escape").await; return Err("that reaction was not offered".into()) };
        self.hand.clicks(&one).await?;
        self.hand.rest(600.0, 1000.0).await;
        Ok(())
    }

    async fn sends_voice(&mut self, chat: &str, file: &Path) -> Got<()> {
        let t = self.opens(chat).await?;
        let at = t.find(self.site.sel("audioInput"), secs(2)).await.ok_or("Instagram does not let voice notes into this chat")?;
        self.puts_in(&t, &at, file).await
    }
    /// The next thing written there is an answer to that message.
    async fn quotes(&mut self, chat: &str, n: i64) -> Got<()> {
        let (t, row) = self.points_at(chat, n).await?;
        if !self.of_it(&t, &row, "replyButton", "reply").await { return Err("Instagram has no reply on that message".into()) }
        if soon!(2500, t.eval("() => /replying to/i.test(document.body.innerText)", &[]).await == Ok(true.into())) { Ok(()) } else { Err("the reply would not open".into()) }
    }
    async fn unquotes(&mut self) { let t = self.front.clone(); let _ = t.press("Escape").await; self.clicks_on(&t, "cancel", &NONE, 0).await; }

    /// Takes a message of its own back.
    async fn unsends(&mut self, chat: &str, n: i64) -> Got<()> {
        let (t, row) = self.points_at(chat, n).await?;
        if !self.of_it(&t, &row, "moreButton", "more").await { return Err("Instagram has no menu on that message".into()) }
        if !self.clicks_on(&t, "unsend", &NONE, 2500).await { let _ = t.press("Escape").await; return Err("Instagram does not let that one be taken back".into()) }
        // It asks once more, over the page.
        self.hand.rest(500.0, 900.0).await;
        self.clicks_on(&t, "unsend", &OVER.into(), 2000).await;
        self.hand.rest(800.0, 1200.0).await;
        Ok(())
    }

    async fn newest_of(&mut self, who: &str) -> Got<String> { Ok(newest(&self.posts_of(who, 6).await?)) }

    async fn is_as_ever(&self) -> Vec<(&'static str, bool)> {
        let here = self.front.url().await;
        if !here.contains("instagram.com/direct/") { return vec![] }
        let mut all = vec![("the list of chats", self.front.there(self.site.sel("threadList"), secs(2)).await)];
        if !room_in(&here).is_empty() { all.push(("the box to write in", self.front.there(self.site.sel("composer"), secs(2)).await)) }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_who() {
        for (said, is) in [("@Theo.Wav", "theo.wav"), (" https://www.instagram.com/Theo.Wav/ ", "theo.wav"), ("instagram.com/b_1?hl=en", "b_1"), (".a", ""), ("a.", ""), ("direct", ""), ("https://www.instagram.com/p/", ""), ("a b", ""), ("é", ""), ("", ""), ("https://evil.example/theo", ""), (&*"a".repeat(31), "")] { assert_eq!(user(said), is, "{said}") }
        assert_eq!((chat_with("@Theo.Wav"), chat_with("reels"), user_of("ig_theo-wav"), user_of("igg_12345")), ("ig_theo-wav".into(), String::new(), "theo.wav".into(), String::new()));
        for (id, is) in [("ig_a", true), ("ig_theo-wav", true), ("igg_12345", true), ("igg_1234", false), ("igg_12a45", false), ("ig_A", false), ("ig_", false), ("x_a", false)] { assert_eq!(is_chat(id), is, "{id}") }
    }

    #[test]
    fn only_its_own_links() {
        for (url, is) in [("https://www.instagram.com/p/DMabc12345/", true), ("http://www.instagram.com/p/DMabc12345/", false), ("https://instagram.com.evil.example/p/DMabc12345/", false), ("https://notinstagram.com/p/DMabc12345/", false)] { assert_eq!(on_instagram(url), is, "{url}") }
        for (url, is) in [("https://www.instagram.com/p/DMabc12345/?x=1", "DMabc12345"), ("https://www.instagram.com/theo.wav/reel/DMabc12345/", "DMabc12345"), ("https://www.instagram.com/reels/audio/123456789/", ""), ("https://www.instagram.com/theo/", "")] { assert_eq!(post_in(url), is, "{url}") }
        for (url, is) in [("https://scontent-cdg4-1.cdninstagram.com/v/a.jpg", true), ("https://scontent.xx.fbcdn.net/a.jpg", true), ("https://www.instagram.com/a.jpg", false), ("https://fbcdn.net.evil.example/a", false)] { assert_eq!(Instagram::is_its(url), is, "{url}") }
        assert!(is_story("https://www.instagram.com/stories/theo/1234567/") && !is_story("https://evil.example/stories/theo/1234567/"));
    }

    #[test]
    fn a_message() {
        let of = |kind: &str, media: Value| told(&json!({ "kind": kind, "media": media, "author": "theo" }));
        assert_eq!(of("photo", json!({ "img": true, "src": "https://a/b" }))["media"], json!([{ "kind": "photo", "url": "https://a/b" }]));
        assert_eq!(of("reel", json!({ "url": "https://www.instagram.com/reel/abcde/", "cover": "https://a/c" }))["media"], json!([{ "kind": "cover", "url": "https://a/c" }]));
        assert_eq!((of("voice", json!({ "audio": true }))["media"].clone(), of("", NONE)["author"].clone()), (json!([]), json!({ "name": "theo" })));
        assert_eq!(newest(&[json!({ "url": "a", "pinned": true }), json!({ "url": "b" })]), "b");
        assert_eq!((as_sent(Err("It is a message request until they accept it".into())), as_sent(Err("no".into()))), (Ok(()), Err("no".into())));
    }
}
