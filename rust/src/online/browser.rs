//! A Chrome of its own, for what a page only shows once its JavaScript ran: Google asked the way a person asks it, and a look at
//! the screen (app/utils/web/browser.py, which has Node and webbrowser.js for it). It starts when it is first needed and is closed
//! after a few minutes with nothing to do. Its window is off the screen, and its profile is its own: never an account's, which is
//! signed in to something.
//!
//! It only reads. Whatever a page wants to load is asked about first (guard.rs), each step a link sends on to as well, so nothing
//! on this computer or the network at home is ever reached. Nothing is downloaded, and the only thing typed into is a search box.
//! Without a Chrome that starts there is no tab to be had, and pages are read plainly.
use super::{guard, page::{self, Link, Page}, search::Found};
use crate::{chrome::{self, Chrome, Got, Start}, clock, dice::Dice, gallery::lock, http, logs::Logs, paths::Paths, programs, py};
use reqwest::Url;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::PathBuf, sync::{Arc, LazyLock, Mutex, atomic::{AtomicUsize, Ordering::Relaxed}}, time::{Duration, Instant}};
use tokio::{sync::Mutex as Turn, time::{sleep, timeout}};

/// After a Chrome that would not start: pages are read plainly for so long.
const REST: Duration = Duration::from_secs(600);
/// With nothing to do for so many seconds it is closed.
const IDLE: f64 = 180.0;
/// For a page to be there, and for all that is done on one at a time.
const PAGE: Duration = Duration::from_secs(20);
const ALL: Duration = Duration::from_secs(30);
const NONE: &str = "There is no Chrome or Edge on this computer";

/// What it does in a page (browser.js).
fn does(what: &str) -> String { format!("(...a) => (\n{}\n).{what}(...a)", include_str!("browser.js")) }
fn ms(n: f64) -> Duration { Duration::from_secs_f64(n / 1000.0) }
fn roll() -> f64 { Dice::default().roll() }

/// Whether it may load this: http and https, to public addresses. What a name stands for is kept a minute.
async fn may(url: String) -> bool {
    static KNOWN: LazyLock<Mutex<HashMap<String, (Instant, bool)>>> = LazyLock::new(Mutex::default);
    if url.starts_with("data:") || url.starts_with("blob:") { return true }
    let Some(host) = Url::parse(&url).ok().and_then(|u| u.host_str().map(String::from)) else { return false };
    if guard::link(&url).is_err() { return false }
    if let Some((_, ok)) = lock(&KNOWN).get(&host).filter(|(at, _)| at.elapsed() < Duration::from_secs(60)) { return *ok }
    let ok = guard::check(&url).await.is_ok();
    let mut all = lock(&KNOWN);
    all.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(60));
    all.insert(host, (Instant::now(), ok));
    ok
}

/// A Chrome that is open, with how many look at something in it and since when nobody does.
struct Open { chrome: Chrome, looks: AtomicUsize, last: Mutex<Instant>, front: Turn<()> }

pub struct Browser { paths: Paths, logs: Arc<Logs>, now: Turn<Option<Arc<Open>>>, broke: Mutex<Option<Instant>> }

impl Browser {
    pub fn new(paths: Paths, logs: Arc<Logs>) -> Self { Browser { paths, logs, now: Turn::default(), broke: Mutex::default() } }

    fn rests(&self) -> bool { lock(&self.broke).is_some_and(|at| at.elapsed() < REST) }

    async fn starts(&self, exe: PathBuf) -> Got<Chrome> {
        let profile = self.paths.data.join("web").join("profile-app");
        fs::create_dir_all(&profile).map_err(|e| py::os_error(&e))?;
        let c = Chrome::launch(&Start { exe, profile, hidden: true, locale: "en-US".into(), timezone: String::new(), proxy: None, never: guard::near() }, |_| {}).await?;
        c.only(Box::new(|url| Box::pin(may(url)))).await?;
        Ok(c)
    }

    async fn open(&self) -> Option<Arc<Open>> {
        // On a made-up internet, only one that is sent to it.
        if self.rests() || http::made_up() && std::env::var_os("LLMSELFBOT_CHROME_ARGS").is_none() { return None }
        let mut now = self.now.lock().await;
        if let Some(o) = now.as_ref().filter(|o| !o.chrome.gone()) { return Some(o.clone()) }
        // Whoever waited while another tried and failed needn't try again.
        if self.rests() { return None }
        let exe = programs::browser(&self.paths, false).await?;
        match timeout(Duration::from_secs(45), self.starts(exe)).await.unwrap_or_else(|_| Err("it took too long".into())) {
            Ok(chrome) => {
                let o = Arc::new(Open { chrome, looks: AtomicUsize::new(0), last: Mutex::new(Instant::now()), front: Turn::default() });
                *now = Some(o.clone());
                let (me, idle) = (Arc::downgrade(&o), Duration::from_secs_f64(IDLE * clock::waits()));
                tokio::spawn(async move {
                    while let Some(o) = me.upgrade().filter(|o| !o.chrome.gone()) {
                        let left = idle.saturating_sub(lock(&o.last).elapsed());
                        if left.is_zero() && o.looks.load(Relaxed) == 0 { return o.chrome.close().await }
                        drop(o);
                        sleep(left.max(Duration::from_secs(1))).await;
                    }
                });
                Some(o)
            }
            Err(why) => {
                *lock(&self.broke) = Some(Instant::now());
                self.logs.add("web", &format!("The web browser did not start ({}): reading pages plainly for a while", py::cut(&why, 160)), None);
                None
            }
        }
    }

    /// A tab of its own, for one time something is looked at. None: pages are read plainly.
    pub async fn tab(&self) -> Option<Tab> {
        let open = self.open().await?;
        open.looks.fetch_add(1, Relaxed);
        let t = open.chrome.new_tab().await;
        let Ok(t) = t else { open.looks.fetch_sub(1, Relaxed); return None };
        let me = Tab { open, t, url: Mutex::default() };
        me.t.watches().await.ok()?;
        me.t.ask("Emulation.setDeviceMetricsOverride", json!({ "width": 1280, "height": 900, "deviceScaleFactor": 1, "mobile": false })).await.ok()?;
        Some(me)
    }

    /// For the Persona page: whether it can run here, and why not.
    pub async fn status(&self) -> Value {
        let ready = programs::browser(&self.paths, false).await.is_some();
        json!({ "ready": ready, "why": if ready { "" } else { NONE }, "running": self.now.try_lock().is_ok_and(|n| n.as_ref().is_some_and(|o| !o.chrome.gone())), "resting": self.rests() })
    }

    /// The app is closing, and this goes with it.
    pub async fn ends(&self) { if let Some(o) = self.now.lock().await.take() { o.chrome.close().await } }
}

pub struct Tab { open: Arc<Open>, t: chrome::Tab, url: Mutex<String> }

impl Drop for Tab {
    fn drop(&mut self) { self.t.leave(); *lock(&self.open.last) = Instant::now(); self.open.looks.fetch_sub(1, Relaxed); }
}

impl Tab {
    /// The page it is on now.
    pub fn url(&self) -> String { lock(&self.url).clone() }

    /// All of something, or none of it after half a minute.
    async fn soon<T>(&self, what: impl Future<Output = Got<T>>) -> Got<T> { timeout(ALL, what).await.unwrap_or_else(|_| Err("the browser took too long".into())) }

    async fn is(&self, what: &str) -> bool { self.t.eval(&does(what), &[]).await.is_ok_and(|v| v == true) }
    async fn rests(&self) { self.t.still(Duration::from_millis(3500)).await; }

    /// What is on it, in words.
    async fn reads(&self) -> Got<Page> {
        let p = self.t.eval(&does("read"), &[&json!(page::WORDS)]).await?;
        let of = |k: &str, n: usize| py::cut(&py::text_or_empty(&p[k]), n).to_string();
        let url = py::text_or_empty(&p["url"]);
        // Where a page went by itself is asked about too, and was never loaded when it may not be.
        if guard::link(&url).is_err() { return Err("it went somewhere private".into()) }
        let links = p["links"].as_array().into_iter().flatten().map(|l| Link { text: py::text_or_empty(&l["text"]), url: py::text_or_empty(&l["url"]) }).take(80).collect();
        lock(&self.url).clone_from(&url);
        Ok(Page { site: page::site(&url), title: of("title", 200), about: of("description", 400), text: of("text", page::WORDS), links, url, ..Page::default() })
    }

    pub async fn open(&self, url: &str) -> Page {
        let to = match guard::check(url).await { Ok(u) => u, Err(why) => return Page { blocked: true, ..Page::no(url, why) } };
        let goes = async {
            self.t.goto(to.as_str(), PAGE).await.map_err(|why| if why.contains("BLOCKED_BY_CLIENT") { "it went somewhere private".into() } else { why })?;
            self.rests().await;
            // A cookie banner in the way, answered: reading the page is all that is wanted.
            if self.is("banner").await { sleep(Duration::from_millis(300)).await }
            match self.t.eval(&does("status"), &[]).await?.as_u64() { Some(n) if n >= 400 => Err(format!("the site answered {n}")), _ => self.reads().await }
        };
        match self.soon(goes).await {
            Ok(p) => p,
            // Read plainly it often has enough.
            Err(why) => Some(page::fetch(url).await).filter(Page::ok).unwrap_or_else(|| Page::no(to.as_str(), why)),
        }
    }

    /// Words into a box, as somebody types them, and Enter. Until what comes of it is there: another page, or more of this one.
    async fn types(&self, into: &chrome::Element, words: &str, pause: impl Fn() -> f64) -> Got<()> {
        into.click(Duration::from_millis(40)).await?;
        self.t.empties().await?;
        for c in words.chars() { self.t.types(c, Duration::from_millis(8)).await?; sleep(ms(pause())).await }
        sleep(ms(250.0 + roll() * 400.0)).await;
        let was = self.t.at();
        self.t.press("Enter").await?;
        // A site that is slow to answer is still on its old page.
        if !self.t.leaves(&was, Duration::from_secs(8)).await && self.t.at() != was { self.t.leaves(&was, PAGE).await; }
        // One that stays on its page fetches what it shows next by itself.
        if self.t.at().0 == was.0 { sleep(Duration::from_millis(1500)).await }
        Ok(())
    }

    /// What Google asks the first time on a profile, answered once: its cookies know it after that.
    async fn consents(&self) {
        let was = self.t.at();
        match self.t.eval(&does("consent"), &[]).await.unwrap_or_default().as_str() {
            Some("page") => { self.t.leaves(&was, Duration::from_secs(10)).await; }
            Some("over") => sleep(Duration::from_millis(800)).await,
            _ => {}
        }
    }

    /// Google's results. Err(true): it asked whether this is a robot.
    pub async fn google(&self, q: &str, n: usize) -> Result<Vec<Found>, bool> {
        const HOME: &str = "https://www.google.com/?hl=en";
        let asks = async {
            // As a person searches: its own page, and the words typed into its box.
            let _mine = self.front().await;
            if !self.t.url().await.starts_with("https://www.google.") {
                self.t.goto(HOME, PAGE).await?;
                self.consents().await;
                if !self.t.url().await.starts_with("https://www.google.") { self.t.goto(HOME, PAGE).await? }
                sleep(ms(600.0 + roll() * 900.0)).await;
            }
            match self.t.one(&does("googles"), &[]).await {
                Some(box_) => self.types(&box_, py::cut(q, 200), || 55.0 + roll() * 60.0).await?,
                None => self.t.goto(Url::parse_with_params("https://www.google.com/search", [("q", q), ("hl", "en")]).map_err(|e| e.to_string())?.as_str(), PAGE).await?,
            }
            self.consents().await;
            self.rests().await;
            if self.is("robot").await { return Ok(None) }
            self.t.eval(&does("results"), &[&json!(n)]).await.map(Some)
        };
        let all = self.soon(asks).await.map_err(|_| false)?.ok_or(true)?;
        Ok(all.as_array().into_iter().flatten().map(|r| Found::of(&r["title"], &r["url"], &r["snippet"])).filter(|r| r.url.starts_with("http://") || r.url.starts_with("https://")).collect())
    }

    /// The open site's own search box.
    pub async fn find(&self, q: &str) -> Page {
        let looks = async {
            let _mine = self.front().await;
            let b = self.t.one(&does("searches"), &[]).await.ok_or("this page has no search box")?;
            self.types(&b, py::cut(q, 120), || 40.0).await?;
            self.rests().await;
            self.reads().await
        };
        self.soon(looks).await.unwrap_or_else(|why| Page::no(&self.url(), why))
    }

    /// What it shows, as a JPEG in base64.
    pub async fn shot(&self) -> Option<String> {
        self.soon(async { let _mine = self.front().await; self.t.picture(json!({ "format": "jpeg", "quality": 60 })).await }).await.ok().filter(|j| !j.is_empty())
    }

    /// The one in front, for as long as this is kept: Chrome draws nothing in the tabs behind it, and a click there waits for ever.
    async fn front(&self) -> tokio::sync::MutexGuard<'_, ()> {
        let mine = self.open.front.lock().await;
        let _ = self.t.ask("Page.bringToFront", json!({})).await;
        mine
    }

    pub async fn close(self) { self.t.close().await }
}
