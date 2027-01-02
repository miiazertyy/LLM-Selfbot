//! What every account that is a website in a Chrome of its own has (app/platforms/snapchat/runner_core.js): its settings, when it may
//! send, who it knows, and the way from the page's requests to whoever has the browser.
use super::{Bridge, SIGN_IN};
use crate::{accounts::real, address::{self, Proxy}, careful::Careful, chrome::{Chrome, Start}, clock, gallery::lock, pace::Pace, paths::write_whole, programs, py};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};
use tokio::{sync::{Notify, mpsc, oneshot}, time::{Instant, timeout}};

/// What the page wants done, and who waits for how that went.
pub(super) struct Ask { pub op: String, pub with: Value, pub to: oneshot::Sender<Value> }

/// The account's browser, for those who don't have it in hand.
pub(super) struct Web { ready: AtomicBool, asks: mpsc::UnboundedSender<Ask>, code: Mutex<Option<String>>, coded: Notify, chrome: Mutex<Option<Arc<Chrome>>> }

pub(super) fn no(why: impl ToString) -> Value { json!({ "ok": false, "reason": why.to_string() }) }

impl Web {
    pub(super) fn live(&self) -> bool { self.ready.load(Relaxed) }
    pub(super) fn is_ready(&self, so: bool) { self.ready.store(so, Relaxed) }
    /// Closed as a person closes it: that is when it writes down who is signed in.
    pub(super) async fn ends(&self) { self.is_ready(false); let c = lock(&self.chrome).take(); if let Some(c) = c { c.close().await } }
}

/// Its settings: its own part of config.yaml, and what .env says over it.
pub(super) struct Set { env: &'static str, n: u32, all: IndexMap<String, String>, own: IndexMap<String, String> }

impl Set {
    pub(super) fn said(&self, k: &str) -> Option<String> {
        let k = format!("{}_{k}", self.env);
        self.all.get(&k).cloned().or_else(|| std::env::var(&k).ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    }
    pub(super) fn on(&self, k: &str, or: bool) -> bool { self.said(k).map_or(or, |v| matches!(&*v.to_lowercase(), "1" | "true" | "yes" | "on")) }
    pub(super) fn n(&self, k: &str, or: f64) -> f64 { self.said(k).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite()).unwrap_or(or) }
    pub(super) fn count(&self, k: &str, or: f64) -> usize { self.n(k, or).clamp(0.0, 1e6) as usize }
    /// Of this account alone: its name, its password, its proxy.
    pub(super) fn own(&self, k: &str) -> Option<String> { real(&self.own, &format!("{}_{k}_{}", self.env, self.n)).or_else(|| (self.n == 1).then(|| real(&self.own, &format!("{}_{k}", self.env))).flatten()) }
    /// How fast it may send, and that in words.
    pub(super) fn pace(&self, least: f64, most: f64, hourly: f64) -> (Pace, String) {
        let (least, hourly, quiet) = (self.n("MIN_SEND_GAP_MS", least * 1000.0) / 1000.0, self.n("MAX_SENDS_PER_HOUR", hourly).max(1.0), self.said("QUIET_HOURS").unwrap_or_default());
        let most = (self.n("MAX_SEND_GAP_MS", most * 1000.0) / 1000.0).max(least);
        let about = format!("{least}-{most}s between sends, at most {hourly} an hour{}", if quiet.is_empty() { String::new() } else { format!(", quiet {quiet}") });
        (Pace::new(least, most, hourly as usize, quiet), about)
    }
}

/// Why something didn't go, and what comes of it: a while later, never, or soon again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Then { Waits, Never, Again }

pub(super) fn then(why: &str) -> Then {
    let w = why.to_lowercase();
    let says = |all: &[&str]| all.iter().any(|x| w.contains(x));
    if says(&["wait", "rate limit", "ratelimit", "too much", "too fast", "try again", "may today", "as automated", "for a while", "restricted", "limit for this chat"]) { Then::Waits }
    else if says(&["banned", "suspended", "not allowed", "locked", "archived", "removed", "no more comments", "more karma", "a new account", "verified first", "can't be answered", "not a chat id", "no such chat", "is not on ", "not on x any more", "does not let", "guidelines", "privacy settings", "only lets friends"]) { Then::Never }
    else { Then::Again }
}

/// What is done now and then, and when next.
pub(super) struct Turns { next: HashMap<&'static str, Instant>, pace: f64 }
impl Turns {
    pub(super) fn new(pace: f64) -> Self { Turns { next: HashMap::new(), pace } }
    /// Whether it is time again. `every`: the next time is that far off, in seconds.
    pub(super) fn due(&mut self, what: &'static str, every: f64) -> bool {
        let now = Instant::now();
        if self.next.get(what).is_some_and(|t| now < *t) { return false }
        self.later(what, every);
        true
    }
    /// Whether its time is still to come.
    pub(super) fn waits(&self, what: &str) -> bool { self.next.get(what).is_some_and(|t| Instant::now() < *t) }
    pub(super) fn later(&mut self, what: &'static str, secs: f64) { self.next.insert(what, Instant::now() + Duration::from_secs_f64((secs * self.pace).max(0.0))); }
}

impl Bridge {
    /// Whether the account runs without Node: WhatsApp on its own line, a website in a Chrome that this program drives.
    /// With <ENV>_SPAWN_NODE=false somebody runs a runner of their own.
    pub(super) fn by_itself(&self) -> bool { super::WITHOUT_NODE.contains(&self.on.id) && !self.var(&format!("{}_SPAWN_NODE", self.kind.env)).is_some_and(|v| v.eq_ignore_ascii_case("false")) }

    pub(super) fn web_set(&self, cfg: &Value) -> Set {
        let careful = Careful::of(cfg);
        if careful.on { self.say("Careful mode is on: this account runs slower, quieter, and does nothing public.") }
        Set { env: self.kind.env, n: self.n, all: self.environment(cfg, &careful), own: crate::env::read(&self.paths) }
    }

    /// Its browser, in the profile that is its login. What the page asks from now on comes out of the other end.
    /// Or why it can't be had, and whether only a person can put that right.
    pub(super) async fn opens_chrome(self: &Arc<Self>, set: &Set, profile: PathBuf) -> Result<(Arc<Web>, Arc<Chrome>, mpsc::UnboundedReceiver<Ask>), (bool, String)> {
        let person = |why: &str| (true, why.to_string());
        // Never without its proxy: then the site would see where it is.
        let proxy: Option<Proxy> = match set.own("PROXY").or_else(|| set.said("PROXY")) { None => None, Some(p) => Some(address::proxy(&p).ok_or_else(|| person("The proxy of this account can't be read. Correct it on the Accounts page."))?) };
        let (exe, what) = match programs::installed_browser() {
            Some((what, exe)) => (exe, what),
            None => (programs::browser(&self.paths, true).await.ok_or_else(|| person("There is no Chrome or Edge on this computer. Install one of them, and start the account again."))?, "the one that came with it"),
        };
        self.say(&format!("{} browser: {what} ({})", self.on.name, exe.display()));
        let s = Start { exe, profile, hidden: set.on("HEADLESS", false), locale: set.said("LOCALE").unwrap_or("en-US".into()), timezone: set.said("TIMEZONE").unwrap_or_default(), proxy, never: vec![] };
        let chrome = Arc::new(Chrome::launch(&s, |w| self.warn(w)).await.map_err(|why| (false, why))?);
        let (asks, from) = mpsc::unbounded_channel();
        let web = Arc::new(Web { ready: false.into(), asks, code: Mutex::default(), coded: Notify::new(), chrome: Mutex::new(Some(chrome.clone())) });
        let _ = self.web.set(web.clone());
        Ok((web, chrome, from))
    }
    pub(super) fn warn(&self, what: &str) { self.logs.add(&self.id, &format!("⚠ [{}] {what}", self.on.name), None) }
    /// It can't go on without somebody, and isn't started again until then.
    pub(super) async fn needs_you(self: &Arc<Self>, card: &str, log: &str) { self.at("needs-you", card).await; self.wrong(self.on.name, log); let _ = self.leave.send(SIGN_IN); }

    /// What the page asks of it.
    pub(super) async fn on_web(&self, op: &str, with: Value, secs: f64) -> Value {
        let name = self.on.name;
        let Some(web) = self.web.get() else { return no(format!("{name} is not ready yet; try again in a moment")) };
        // For a sign-in that is waiting for it, which is when nothing else is done.
        if op == "code" { *lock(&web.code) = Some(py::text_or_empty(&with["code"])).filter(|c| !c.is_empty()); web.coded.notify_one(); return json!({ "ok": true }) }
        if !web.live() { return no(format!("{name} is not ready yet; try again in a moment")) }
        let (to, answer) = oneshot::channel();
        let _ = web.asks.send(Ask { op: op.into(), with, to });
        match timeout(Duration::from_secs_f64(secs), answer).await { Ok(Ok(v)) => v, _ => no(format!("{name} did not answer in time; it may be busy, try again")) }
    }
    /// The code that was sent to the account's owner: out of their mailbox when they set one up, or typed on the page.
    pub(super) async fn code_sent(self: &Arc<Self>, web: &Web) -> String {
        lock(&web.code).take();
        self.at("needs-code", &format!("{} sent a code to the account.", self.on.name)).await;
        self.wants_a_person("code").await;
        let end = Instant::now() + Duration::from_secs(600);
        loop {
            if let Some(code) = lock(&web.code).take() { return code }
            if timeout(end.saturating_duration_since(Instant::now()), web.coded.notified()).await.is_err() { return String::new() }
        }
    }

    // ── Who it knows ───────────────────────────────────────────────────────────────────────────────────────────────────

    /// cache/<people>/contacts_<n>.json, read, changed and written in one go when `f` says that it did.
    pub(super) fn contacts<T>(&self, f: impl FnOnce(&mut Map<String, Value>) -> Option<T>) -> Option<T> {
        let _one = lock(&self.files);
        let mut all: Map<String, Value> = fs::read(self.known_in("contacts")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let got = f(&mut all)?;
        let _ = write_whole(&self.known_in("contacts"), Value::from(all).to_string());
        Some(got)
    }
    /// That it exists, and what is new about it.
    pub(super) fn knows(all: &mut Map<String, Value>, chat: &str, name: &str, more: Value) {
        let mut one = all.get(chat).and_then(Value::as_object).cloned().unwrap_or_default();
        if !name.is_empty() && name != chat { one.insert("name".into(), py::cut(name, 80).into()); }
        if let Value::Object(more) = more { one.extend(more.into_iter().filter(|(_, v)| py::truthy(v))) }
        one.insert("seen".into(), clock::secs().into());
        all.insert(chat.into(), one.into());
    }
    /// Kept in the chat log and told to the page, as its page has it now.
    pub(super) async fn transcript(self: &Arc<Self>, chat: &str, name: &str, rows: Vec<Value>) {
        let (chat, name) = (chat.to_string(), name.to_string());
        self.aside(move |b| { let name = if name.is_empty() { b.name(&chat) } else { name }; let new = b.store(&chat, &name, &rows.into()); b.announce(&chat, &name, new) }).await
    }
    /// A file off its page, to be looked at once.
    pub(super) async fn keeps_file(self: &Arc<Self>, data: Vec<u8>, kind: &str) -> Result<PathBuf, String> {
        let end = match kind.split(';').next().unwrap_or("").trim() { "image/png" => "png", "image/webp" => "webp", "image/gif" => "gif", k if k.starts_with("video/") => "mp4", k if k.starts_with("audio/") => "m4a", _ => "jpg" };
        let to = self.paths.config("temp").join(format!("{}_{}_{:010x}.{end}", self.on.target, self.n, getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
        let at = to.clone();
        self.aside(move |_| write_whole(&at, data)).await.map_err(|e| py::os_error(&e))?;
        Ok(to)
    }

    // ── What is to go out ──────────────────────────────────────────────────────────────────────────────────────────────

    /// The next answer `may` lets go, out of the file: until then somebody can still stop it.
    pub(super) fn next_answer(&self, may: impl Fn(&str) -> bool) -> Option<(String, Value)> {
        self.change("responses", json!({}), |all| {
            let all = all.as_object_mut()?;
            let id = all.iter().find(|(_, v)| may(v["kind"].as_str().unwrap_or("")))?.0.clone();
            all.shift_remove(&id).map(|one| (id, one))
        })
    }
    pub(super) fn next_message(&self) -> Option<Value> { self.change("outgoing", json!([]), |all| { let all = all.as_array_mut()?; (!all.is_empty()).then(|| all.remove(0)) }) }
    /// Back to where it was, for another try.
    pub(super) fn puts_back(&self, id: String, one: Value) { self.change("responses", json!({}), |all| { all[id] = one; Some(()) }); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_comes_of_a_no() {
        for why in ["Reddit says it is doing that too much. It waits.", "Reddit asked it to wait before trying again.", "Reddit is rate limiting it.", "X says this account has posted as much as it may today", "X asked it to wait before doing that again", "X has flagged this account as automated"] { assert_eq!(then(why), Then::Waits, "{why}") }
        for why in ["It is not allowed to post there.", "That thread takes no more comments.", "That subreddit wants more karma than it has.", "Reddit has suspended the account. A person has to sort that out.", "not a chat id"] { assert_eq!(then(why), Then::Never, "{why}") }
        for why in ["the chat would not open", "no box to write in", "Reddit said something went wrong."] { assert_eq!(then(why), Then::Again, "{why}") }
        let mut t = Turns::new(1.0);
        assert!(t.due("a", 60.0) && !t.due("a", 60.0) && t.due("b", 0.0) && t.due("b", 0.0));
    }
}
