//! Adding an account by signing in (app/utils/browser_signin.py, and its scripts for Node): a window of the computer's own browser
//! opens on the site's own page for it, and a person signs in there however the site lets them: a password, a code, a passkey,
//! Google. The app never sees a password, and types nothing. What the site gives that window stays in its folder, and the account
//! runs in that same folder from then on: once it is known who signed in, it is filed as config/<platform>-<name>-profile.
use crate::{address, chrome::{Chrome, Start, Tab}, clock, config, gallery::lock, paths::{Paths, gone, patiently}, programs, py, reply::{Answer, Done, no}, slots, workers::Workers};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::{Arc, Mutex}, time::Duration};
use tokio::{task::{JoinHandle, spawn_blocking}, time::{sleep, timeout}};

/// How long somebody has for it.
const GIVES_UP: Duration = Duration::from_secs(900);
const SLOW: Duration = Duration::from_secs(60);
const WHO: &str = include_str!("signin.js");
const SHUT: &str = "The browser was closed before the sign-in finished.";

/// `cookies`: what the site only gives to somebody who signed in; `maybe`: what a visitor may have as well. `home`: a page that says who that is, `knows` those that do as well.
struct Site { id: &'static str, name: &'static str, at: &'static str, page: &'static str, cookies: &'static [&'static str], maybe: &'static [&'static str], home: &'static str, knows: &'static [&'static str] }
const SITES: [Site; 4] = [
    Site { id: "x", name: "X", at: "@", page: "https://x.com/i/flow/login", cookies: &["auth_token"], maybe: &[], home: "https://x.com/home", knows: &["/home"] },
    Site { id: "reddit", name: "Reddit", at: "", page: "https://www.reddit.com/login/", cookies: &["reddit_session"], maybe: &["token_v2"], home: "https://www.reddit.com/", knows: &["/"] },
    Site { id: "instagram", name: "Instagram", at: "", page: "https://www.instagram.com/accounts/login/", cookies: &["sessionid"], maybe: &[], home: "https://www.instagram.com/", knows: &["/"] },
    Site { id: "tiktok", name: "TikTok", at: "@", page: "https://www.tiktok.com/login", cookies: &["sessionid"], maybe: &[], home: "https://www.tiktok.com/", knows: &["/", "/foryou"] },
];

/// The windows there are, one of each site at a time.
#[derive(Default)]
pub struct SignIns([Window; 4]);

#[derive(Default)]
pub struct Window { now: Mutex<Now>, going: Mutex<Option<JoinHandle<()>>>, chrome: Mutex<Option<Arc<Chrome>>> }

#[derive(Clone, Default)]
struct Now { running: bool, state: &'static str, detail: String, reason: String, proxy: String, who: Option<String> }

/// The one of a site, when it is one that is signed in to like this.
pub fn there(platform: &str) -> bool { SITES.iter().any(|s| s.id == platform) }

impl SignIns {
    fn of(&self, platform: &str) -> Option<(&'static Site, &Window)> { SITES.iter().zip(&self.0).find(|(s, _)| s.id == platform) }

    pub fn running(&self, platform: &str) -> bool { self.of(platform).is_some_and(|(_, w)| lock(&w.now).running) }

    /// Where it has got to. Once somebody signed in the account is stored here, so it is there by the time the page sees it.
    pub fn how(&self, p: &Paths, platform: &str) -> Answer {
        let Some((site, w)) = self.of(platform) else { return no(404, "no such platform") };
        let mut now = w.status();
        let Some((who, proxy)) = ({ let mut n = lock(&w.now); let proxy = n.proxy.clone(); n.who.take().map(|who| (who, proxy)) }) else { return Ok(now.into()) };
        let (n, rows) = match slots::signed_in(p, site.id, "username", &[("username", who.clone())], &proxy) { Ok(got) => got, Err(e) => { lock(&w.now).who = Some(who); return Err(e) } };
        (now["index"], now["slots"]) = (n.into(), rows);
        Ok(Done(now, Some(json!({ "what": "env" }))))
    }

    pub async fn start(self: &Arc<Self>, p: &Paths, workers: &Arc<Workers>, platform: &str, b: &Value) -> Answer {
        let Some((site, w)) = self.of(platform) else { return no(404, "no such platform") };
        let proxy = py::text_or_empty(&b["proxy"]).trim().to_string();
        if let Some(why) = address::proxy_problem(&proxy, site.id) { return no(400, why) }
        if lock(&w.now).running { return Ok(w.status().into()) }
        w.lets_go().await;
        *lock(&w.now) = Now { running: true, state: "opening", detail: "Starting the browser".into(), proxy: proxy.clone(), ..Now::default() };
        let (me, p, workers) = (self.clone(), p.clone(), workers.clone());
        *lock(&w.going) = Some(tokio::spawn(async move {
            let Some((site, w)) = me.of(site.id) else { return };
            let folder = p.config(&format!("{}-signin-{:08x}-profile", site.id, getrandom::u32().unwrap_or(0)));
            { let p = p.clone(); let _ = spawn_blocking(move || sweeps(&p, site)).await; }
            let went = w.goes(&p, &workers, site, &folder, &proxy).await;
            w.closes().await;
            let proxy = lock(&w.now).proxy.clone();
            *lock(&w.now) = match went {
                Ok(who) => Now { state: "done", detail: format!("Signed in as {}{who}", site.at), proxy, who: Some(who), ..Now::default() },
                Err(reason) => Now { state: "failed", reason, ..Now::default() },
            };
            let _ = spawn_blocking(move || patiently(|| gone(&folder))).await;
        }));
        Ok(w.status().into())
    }

    /// Closes the window, and forgets the half of a sign-in there is.
    pub async fn cancel(&self, p: &Paths, platform: &str) -> Answer {
        let Some((site, w)) = self.of(platform) else { return no(404, "no such platform") };
        w.lets_go().await;
        *lock(&w.now) = Now::default();
        let p = p.clone();
        let _ = spawn_blocking(move || sweeps(&p, site)).await;
        Ok(w.status().into())
    }
}

impl Window {
    fn status(&self) -> Value { let n = lock(&self.now); json!({ "running": n.running, "state": if n.state.is_empty() { "idle" } else { n.state }, "detail": n.detail, "reason": n.reason }) }
    fn at(&self, state: &'static str, detail: String) { let mut n = lock(&self.now); (n.state, n.detail) = (state, detail) }

    async fn closes(&self) { let chrome = lock(&self.chrome).take(); if let Some(c) = chrome { c.close().await } }
    async fn lets_go(&self) {
        let going = lock(&self.going).take();
        if let Some(t) = going { t.abort(); let _ = t.await; }
        self.closes().await;
    }

    /// Who signed in, with everything filed under that name; or why nobody did.
    async fn goes(&self, p: &Paths, workers: &Arc<Workers>, site: &'static Site, folder: &Path, proxy: &str) -> Result<String, String> {
        let name = site.name;
        let exe = match programs::installed_browser() {
            Some((_, exe)) => exe,
            None => programs::browser(p, true).await.ok_or("There is no Chrome or Edge on this computer. Install one of them, and try again.")?,
        };
        let proxy = if proxy.is_empty() { None } else { Some(address::proxy(proxy).ok_or("That proxy can't be read.")?) };
        let locale = { let p = p.clone(); spawn_blocking(move || config::base(&p).ok().map(|c| py::text_or_empty(&c["bot"]["locale"]))).await.ok().flatten() };
        fs::create_dir_all(folder).map_err(|e| py::os_error(&e))?;
        let locale = locale.filter(|l| !l.trim().is_empty()).unwrap_or("en-US".into());
        let s = Start { exe, profile: folder.into(), hidden: false, locale: locale.clone(), timezone: String::new(), proxy, never: vec![] };
        let chrome = Arc::new(Chrome::launch(&s, |_| {}).await.map_err(|why| format!("Could not start the browser: {why}"))?);
        *lock(&self.chrome) = Some(chrome.clone());
        let who = tokio::select! {
            got = timeout(GIVES_UP, self.waits(&chrome, site, &locale)) => got.unwrap_or_else(|_| Err("Timed out waiting for the sign-in. Nothing was saved.".into()))?,
            () = chrome.ended() => return Err(SHUT.into()),
        };
        let who = Some(slots::clean(site.id, &who)).filter(|w| !w.is_empty()).ok_or_else(|| says_nothing(name))?;
        // Closed first, as a person closes it: that is when it writes down who is signed in.
        drop(chrome);
        self.closes().await;
        // The same account again: what it had is replaced, and it starts over on the new one when it runs.
        let (from, to) = (folder.to_path_buf(), slots::profile(p, site.id, &who));
        let (p, workers, me) = (p.clone(), workers.clone(), who.clone());
        // Its own task: somebody who cancels just now leaves nothing half done.
        let kept = tokio::spawn(async move {
            slots::at_rest(&p, &workers, site.id, &me, async { spawn_blocking(move || patiently(|| gone(&to).and_then(|()| fs::rename(&from, &to))).is_ok()).await.unwrap_or(false) }).await
        }).await;
        if kept.unwrap_or(false) { Ok(who) } else { Err("Signed in, but the browser profile could not be kept.".into()) }
    }

    async fn waits(&self, chrome: &Chrome, site: &'static Site, locale: &str) -> Result<String, String> {
        let name = site.name;
        let t = chrome.tab().await?;
        let page = if site.id == "tiktok" { format!("{}?lang={}", site.page, locale.split('-').next().unwrap_or("en")) } else { site.page.into() };
        t.goto(&page, SLOW).await.map_err(|why| format!("{name}'s page to sign in did not open: {why}"))?;
        self.at("waiting", format!("Sign in to {name} in the window that opened"));
        for n in 0u32.. {
            let has = cookies(&t, site).await;
            // One a visitor may have as well counts once the page says who it is, which isn't asked as often.
            if has.iter().any(|c| site.cookies.contains(&&**c)) || n % 5 == 4 && has.iter().any(|c| site.maybe.contains(&&**c)) && who(&t, site).await.is_some() { break }
            if t.closed() { return Err(SHUT.into()) }
            rest(2.0).await;
        }
        self.at("checking", "Signed in, finding out which account it is".into());
        // Wherever it sent them: the one page that says who it is. One that is still on its way there is let be.
        rest(1.5).await;
        if !address::split(&t.url().await).is_some_and(|u| site.home.contains(&u.host) && site.knows.contains(&u.path.split(['?', '#']).next().unwrap_or(""))) { let _ = t.goto(site.home, SLOW).await; }
        for _ in 0..10 {
            if let Some(who) = who(&t, site).await { rest(2.5).await; return Ok(who) }
            if t.closed() { return Err(SHUT.into()) }
            rest(1.5).await;
        }
        // Reddit sends its own "me" on to whoever it is.
        if site.id == "reddit" && t.goto("https://www.reddit.com/user/me/", SLOW).await.is_ok() {
            let at = t.url().await;
            if let Some(who) = at.split_once("/user/").map(|(_, w)| w.split(['/', '?']).next().unwrap_or("")).filter(|w| !matches!(*w, "" | "me")) { rest(2.5).await; return Ok(who.into()) }
        }
        Err(says_nothing(name))
    }
}

fn says_nothing(name: &str) -> String { format!("Signed in, but {name} would not say which account it is. Try again.") }
async fn rest(secs: f64) { sleep(Duration::from_secs_f64(secs * clock::waits())).await }

async fn who(t: &Tab, site: &Site) -> Option<String> { t.eval(&format!("(on) => {WHO}[on]()"), &[&site.id.into()]).await.ok()?.as_str().map(String::from) }

/// What the site gave this window to keep: the names of it.
async fn cookies(t: &Tab, site: &Site) -> Vec<String> {
    let all = t.ask("Network.getCookies", json!({ "urls": [site.home] })).await.unwrap_or_default();
    all["cookies"].as_array().into_iter().flatten().filter(|c| c["value"] != "").filter_map(|c| c["name"].as_str().map(String::from)).collect()
}

/// What sign-ins that never finished left behind.
fn sweeps(p: &Paths, site: &Site) {
    for e in fs::read_dir(p.config("")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(&format!("{}-signin-", site.id)) && name.ends_with("-profile") { let _ = patiently(|| gone(&e.path())); }
    }
}
