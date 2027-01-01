//! An account's place at its site, which is the same at all of them: a tab with its chats that stays open, and a second one for
//! everything else, which is closed again after. An open page of theirs takes a hundred megabytes and never comes to rest, and
//! Chrome draws nothing in a tab behind another one: a click there would wait for ever.
use super::{Hand, Said, Site};
use crate::{chrome::{Chrome, Element, Got, Stranger, Tab}, py};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::{future::Future, ops::DerefMut, path::Path, sync::Arc, time::Duration};

pub const fn secs(n: u64) -> Duration { Duration::from_secs(n) }

/// A list says when it changes, at most every two seconds. It can be in shadow roots, and a watcher doesn't look into those by itself.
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
/// One of those that are alike, by its place among them.
pub const NTH: &str = r#"(all, n) => {
  for (const q of all) {
    const out = [], roots = [document];
    for (let i = 0; i < roots.length && roots.length < 3000; i++) {
      try { out.push(...roots[i].querySelectorAll(q)); } catch { break; }
      for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot);
    }
    if (out.length) return out[n < 0 ? out.length + n : n] || null;
  }
  return null;
}"#;
const OFF: &str = r#"(e) => !!e.disabled || e.getAttribute("aria-disabled") === "true""#;
pub const WORDS: &str = r#"(e) => (e.innerText || e.value || e.textContent || "").trim()"#;
const GONE: &str = "(all) => { for (const q of all) for (const e of document.querySelectorAll(q)) e.remove(); }";

/// What an account signs itself back in with, where that was saved.
#[derive(Default)]
pub struct Login { pub password: String, pub key: String, pub email: String }

/// Why nobody is signed in. `person`: only somebody can put it right.
pub struct Out { pub why: String, pub person: bool }
impl Out { pub fn person(why: impl Into<String>) -> Self { Out { why: why.into(), person: true } } }
impl From<String> for Out { fn from(why: String) -> Self { Out { why, person: false } } }

/// Whoever is told how signing in is coming along ("captcha": somebody has to come and look), and who has the code that was sent.
pub type Says = dyn Fn(&'static str) -> BoxFuture<'static, ()> + Sync;
pub type Code = dyn Fn() -> BoxFuture<'static, String> + Sync;

/// What an account's round (bridge/desk.rs) asks of its site.
pub trait Social: DerefMut<Target = Seat> + Send + Sync + 'static {
    fn sits(at: Seat) -> Self;
    /// What the key of a message begins with, and a name.
    const BEGIN: &'static str;
    const AT: &'static str;
    fn is_chat(id: &str) -> bool;
    /// Who a chat is with. "" for a group.
    fn user_of(chat: &str) -> String;
    /// A picture from where the site keeps its own.
    fn is_its(url: &str) -> bool;

    /// Goes to its front page, and says whether anybody is signed in there.
    fn comes_home(&mut self) -> impl Future<Output = Got<bool>> + Send;
    /// Signs itself back in, when its session has run out and a password was saved for that. Somebody who adds an account signs in
    /// themselves, in a window.
    fn signs_in(&mut self, with: &Login, says: &Says, code: &Code) -> impl Future<Output = Result<(), Out>> + Send;
    /// The page with its chats, loaded anew when `anew`. Whether they are there.
    fn to_chats(&mut self, anew: bool) -> impl Future<Output = Got<bool>> + Send;
    /// Its chats as the page lists them, each with the id the app knows it by.
    fn lists(&mut self) -> impl Future<Output = Got<Vec<Value>>> + Send;
    /// What is said in a chat. `up`: how many screens further back it looks.
    fn reads(&mut self, chat: &str, up: usize) -> impl Future<Output = Got<Vec<Value>>> + Send;
    fn sends(&mut self, chat: &str, text: &str) -> impl Future<Output = Got<()>> + Send;
    fn sends_picture(&mut self, chat: &str, file: &Path) -> impl Future<Output = Got<()>> + Send;
    /// `n`: which one of those on the page.
    fn reacts(&mut self, chat: &str, n: i64, emoji: &str) -> impl Future<Output = Got<()>> + Send;
    /// Whether the same reaction once more takes it back.
    const TAKES_BACK: bool = false;
    /// What not every site has: a voice message, an answer to one message (what is written next is one), and taking one back.
    fn sends_voice(&mut self, _: &str, _: &Path) -> impl Future<Output = Got<()>> + Send { async { Err("no voice messages there".into()) } }
    fn quotes(&mut self, _: &str, _: i64) -> impl Future<Output = Got<()>> + Send { async { Err("no answers to one message there".into()) } }
    fn unquotes(&mut self) -> impl Future<Output = ()> + Send { async {} }
    fn unsends(&mut self, _: &str, _: i64) -> impl Future<Output = Got<()>> + Send { async { Err("that has to be done on the site".into()) } }
    /// Whose a row of its list is, where only the open chat says so. It is opened for that.
    fn whose(&mut self, row: &Value) -> impl Future<Output = Got<Value>> + Send { let row = row.clone(); async { Ok(row) } }
    /// The address of the newest thing somebody posted. "" when there is none.
    fn newest_of(&mut self, who: &str) -> impl Future<Output = Got<String>> + Send;
    /// What should be on the page that is open, by name: what isn't there any more has been changed by the site.
    fn is_as_ever(&self) -> impl Future<Output = Vec<(&'static str, bool)>> + Send;
}

pub struct Seat {
    pub site: Site, pub hand: Hand, pub me: String,
    chrome: Arc<Chrome>, pub(super) front: Tab, second: Option<Tab>,
    /// Which of its chats is on the page, and where that is.
    pub(super) open: Option<(String, String)>,
}

impl Seat {
    pub async fn at(chrome: Arc<Chrome>, site: Site, me: &str) -> Got<Self> { Ok(Seat { front: chrome.tab().await?, chrome, site, hand: Hand::default(), me: me.into(), second: None, open: None }) }

    pub fn gone(&self) -> bool { self.chrome.gone() }
    pub fn ended(&self) -> impl Future<Output = ()> + use<> { let c = self.chrome.clone(); async move { c.ended().await } }
    /// Which chat is on the page.
    pub fn in_front(&self) -> Option<&str> { self.open.as_ref().map(|o| &*o.0) }
    pub async fn is_asked(&self) -> bool { self.site.checks(&self.front).await }
    pub async fn shows(&self) { self.chrome.shows(&self.front).await }
    pub async fn hides(&self) { self.chrome.hides(&self.front).await }
    /// Somebody who isn't signed in.
    pub async fn stranger(&self) -> Got<Stranger> { self.chrome.stranger().await }
    /// A file of the site's: a picture somebody sent, or what somebody looks like. From wherever it is open.
    pub async fn fetches(&self, url: &str) -> Got<(Vec<u8>, String)> { self.site.fetches(self.second.as_ref().filter(|t| !t.closed()).unwrap_or(&self.front), url).await }

    /// The chats. The other one is closed first, so that they are in front.
    pub(super) async fn chats(&mut self) -> Got<Tab> {
        self.rests().await;
        if self.front.closed() { (self.front, self.open) = (self.chrome.new_tab().await?, None) }
        Ok(self.front.clone())
    }
    pub(super) async fn other(&mut self) -> Got<Tab> {
        if let Some(t) = self.second.as_ref().filter(|t| !t.closed()) { return Ok(t.clone()) }
        let t = self.chrome.new_tab().await?;
        self.second = Some(t.clone());
        Ok(t)
    }
    /// Through with everything but the chats.
    pub async fn rests(&mut self) { if let Some(t) = self.second.take() && !t.closed() { t.close().await } }

    /// It says so when the list of chats changes. Every page that is loaded has to be told. Whether there is a list.
    pub(super) async fn hears(&self, t: &Tab, list: &str) -> Got<bool> {
        t.can_call(CALLED).await?;
        Ok(t.eval(WATCH, &[self.site.sel(list), &CALLED.into()]).await? == true)
    }
    /// Until something changes in the list of its chats.
    pub fn changes(&self) -> impl Future<Output = ()> + use<> { let t = self.front.clone(); async move { t.happens().await; if t.closed() { std::future::pending().await } } }

    pub(super) fn me(&self) -> Value { self.me.as_str().into() }
    pub(super) async fn box_in(&self, t: &Tab, what: &str, wait: u64) -> Got<Element> { t.find(self.site.sel(what), secs(wait)).await.ok_or_else(|| "no box to write in".into()) }
    pub(super) async fn nth(&self, t: &Tab, what: &str, n: i64) -> Option<Element> { t.one(NTH, &[self.site.sel(what), &n.into()]).await }
    /// Takes what the site pops up off the page.
    pub(super) async fn takes_off(&self, t: &Tab, what: &str) { let _ = t.eval(GONE, &[self.site.sel(what)]).await; }
    /// Whether the site minds what was just done.
    pub(super) async fn minds(&self, t: &Tab, before: &Said, own: &[&str]) -> Got<()> { self.site.complains(before, &self.site.said(t, own).await).map_or(Ok(()), |why| Err(why.into())) }

    /// Writes in a box of a chat, and sends it with Enter: the button only where that did nothing. Taken out again when it doesn't go.
    pub(super) async fn says(&self, t: &Tab, text: &str, at: &str, send: &str, own: &[&str]) -> Got<()> {
        let at = self.box_in(t, at, 8).await?;
        let before = self.site.said(t, own).await;
        self.hand.writes(t, &at, text).await?;
        self.hand.rest(200.0, 500.0).await;
        // A box that is gone was sent from as well: some chats draw a new one.
        t.press("Enter").await?;
        // Refused, it stays in the box: once more would send it after all.
        let mut gone;
        soon!(1500, { gone = is_empty(&at).await; gone || self.minds(t, &before, own).await.is_err() });
        if !gone && self.minds(t, &before, own).await.is_ok() && let Some(b) = self.site.beside(&at, send).await { let _ = self.hand.clicks(&b).await; gone = soon!(2000, is_empty(&at).await) }
        self.hand.rest(300.0, 500.0).await;
        if let Err(why) = self.minds(t, &before, own).await { if !gone { let _ = at.empties().await; } return Err(why) }
        if gone { return Ok(()) }
        let _ = at.empties().await;
        Err("it stayed in the box".into())
    }

    /// The button beside what was written, which may take as long as `patience` to wake up. What is written is taken out again when it
    /// doesn't go.
    pub(super) async fn submits(&self, t: &Tab, at: &Element, what: &str, before: &Said, own: &[&str], patience: u64) -> Got<()> {
        let button = self.site.beside(at, what).await;
        let why = match &button {
            None => "no way to send it",
            Some(b) if !soon!(patience, b.eval(OFF, &[]).await.is_ok_and(|v| v == false)) => "the button never woke up",
            Some(b) => {
                self.hand.clicks(b).await?;
                self.hand.rest(1200.0, 2200.0).await;
                return self.minds(t, before, own).await
            }
        };
        let _ = at.empties().await;
        Err(why.into())
    }

    /// A check is on the screen that only a person can pass, while it signs in: somebody is called, and given three minutes.
    pub(super) async fn is_helped(&self, says: &Says) -> bool {
        says("captcha").await;
        self.shows().await;
        let done = soon!((180_000.0 * self.hand.pace) as u64, !self.is_asked().await);
        self.hides().await;
        done
    }
}

async fn is_empty(at: &Element) -> bool { at.eval(WORDS, &[]).await.ok().is_none_or(|v| !py::truthy(&v)) }

/// An address on one of these, and nowhere else: what it is asked to open comes from messages too.
pub fn is_at(url: &str, hosts: &[&str]) -> bool { crate::address::split(url).is_some_and(|u| u.scheme == "https" && hosts.iter().any(|h| u.host == *h || u.host.strip_suffix(h).is_some_and(|sub| sub.ends_with('.')))) }
