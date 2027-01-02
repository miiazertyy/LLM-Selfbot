//! The computer's own Chrome, driven over its DevTools protocol, for the socials that only have a website (app/platforms/snapchat/
//! browser.js, which has Puppeteer and Node for it). Only what they need: a window on an account's profile, its tabs, what a page
//! says, and clicks and keys. Chrome isn't asked to tell of all it does, so a page nobody asks anything costs nothing in here.
mod keys;
mod relay;
mod tab;
#[cfg(test)]
mod tests;
mod window;
pub use tab::{Element, Tab};

use crate::{address::Proxy, gallery::lock, local::machine};
use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, process::Stdio, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}, time::Duration};
use tokio::{net::TcpStream, process::Child, sync::{Notify, mpsc, oneshot}, time::{Instant, sleep, timeout}};
use tokio_tungstenite::{WebSocketStream, client_async_with_config, tungstenite::{Message, protocol::WebSocketConfig}};

/// What was asked for, or why not.
pub type Got<T> = Result<T, String>;

/// Longer than this for an answer is none.
const SLOW: Duration = Duration::from_secs(60);

/// What it is started with. `hidden`: a real window, off the screen and out of the taskbar. These sites draw nothing in a browser without
/// one, and a check a person has to pass brings it back. `never`: names and addresses there are none of, for anything in it (`*.lan`).
pub struct Start { pub exe: PathBuf, pub profile: PathBuf, pub hidden: bool, pub locale: String, pub timezone: String, pub proxy: Option<Proxy>, pub never: Vec<String> }

/// A browser, and the line to it.
pub struct Chrome { w: Arc<Wire>, child: Mutex<Option<Child>>, hidden: bool, dress: Arc<Dress>, pid: u32, _door: Option<relay::Door> }

/// What every one of its tabs is told: whose language and clock it has.
pub(super) struct Dress { languages: String, timezone: String }

type Waits = HashMap<u64, (String, oneshot::Sender<Got<Value>>)>;

/// The one line to a browser: what goes out, who waits for an answer, and what its tabs say by themselves.
pub(super) struct Wire { to: mpsc::UnboundedSender<String>, n: AtomicU64, asked: Mutex<Waits>, tabs: Mutex<HashMap<String, Arc<Seen>>>, may: OnceLock<May>, over: AtomicBool, ended: Notify }

/// Whether something may be loaded, by its address.
pub type May = Box<dyn Fn(String) -> BoxFuture<'static, bool> + Send + Sync>;

/// What a tab said without being asked: that it is gone, and that something the program waits for happened in it.
#[derive(Default)]
pub(super) struct Seen { closed: AtomicBool, happened: Notify, target: String, life: Mutex<Life>, lives: Notify, asks: Mutex<Option<u64>> }

/// Which page a tab is on, how often that one called itself another since, and how far it has come: read in, and with nothing more
/// loaded for half a second.
#[derive(Default)]
pub(super) struct Life { page: String, within: u32, read: bool, still: bool }

impl Wire {
    fn on(line: WebSocketStream<TcpStream>) -> Arc<Self> {
        let (to, mut from) = mpsc::unbounded_channel::<String>();
        let w = Arc::new(Wire { to, n: AtomicU64::new(1), asked: Mutex::default(), tabs: Mutex::default(), may: OnceLock::new(), over: false.into(), ended: Notify::new() });
        let (me, (mut out, mut said)) = (Arc::downgrade(&w), line.split());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    m = from.recv() => match m { Some(m) => if out.send(Message::text(m)).await.is_err() { break }, None => break },
                    m = said.next() => match m {
                        Some(Ok(Message::Text(m))) => { let (Some(w), Ok(v)) = (me.upgrade(), serde_json::from_str(&m)) else { continue }; w.hears(v) }
                        Some(Ok(_)) => {}
                        _ => break,
                    },
                }
            }
            if let Some(w) = me.upgrade() { w.ends() }
        });
        w
    }

    fn ends(&self) {
        self.over.store(true, Relaxed);
        lock(&self.asked).clear();
        for t in lock(&self.tabs).drain() { t.1.gone() }
        self.ended.notify_waiters();
    }

    fn hears(self: &Arc<Self>, mut v: Value) {
        let whose = v["sessionId"].as_str().unwrap_or("").to_string();
        if let Some(id) = v["id"].as_u64() {
            let Some((_, to)) = lock(&self.asked).remove(&id) else { return };
            let _ = to.send(match v["error"]["message"].as_str() { Some(e) => Err(e.into()), None => Ok(v["result"].take()) });
            return
        }
        match v["method"].as_str().unwrap_or("") {
            // A question of the page's own would stop it until somebody answers. Leaving is fine, and everything else is no.
            "Page.javascriptDialogOpening" => self.tell(&whose, "Page.handleJavaScriptDialog", json!({ "accept": v["params"]["type"] == "beforeunload" })),
            "Runtime.bindingCalled" => if let Some(t) = lock(&self.tabs).get(&whose) { t.happened.notify_one() },
            "Page.lifecycleEvent" | "Page.navigatedWithinDocument" => if let Some(t) = lock(&self.tabs).get(&whose) { t.came(&v["params"]) },
            // Which box of the page wants files: see `picks_after`.
            "Page.fileChooserOpened" => if let Some(t) = lock(&self.tabs).get(&whose) { *lock(&t.asks) = v["params"]["backendNodeId"].as_u64(); t.lives.notify_waiters() },
            // Nothing is loaded before it was asked whether it may be: see `only`.
            "Fetch.requestPaused" => if let Some(may) = self.may.get() {
                let (me, id, may) = (self.clone(), v["params"]["requestId"].take(), may(v["params"]["request"]["url"].as_str().unwrap_or("").into()));
                tokio::spawn(async move { if may.await { me.tell(&whose, "Fetch.continueRequest", json!({ "requestId": id })) } else { me.tell(&whose, "Fetch.failRequest", json!({ "requestId": id, "errorReason": "BlockedByClient" })) } });
            },
            "Target.targetCreated" => {
                let t = &v["params"]["targetInfo"];
                if self.may.get().is_some() && t["type"] == "page" && (t["openerId"].is_string() || t["openerFrameId"].is_string() || !["", "about:blank"].contains(&t["url"].as_str().unwrap_or(""))) { self.tell("", "Target.closeTarget", json!({ "targetId": t["targetId"] })) }
            }
            "Target.detachedFromTarget" => {
                let gone = v["params"]["sessionId"].as_str().unwrap_or("").to_string();
                if let Some(t) = lock(&self.tabs).remove(&gone) { t.gone() }
                lock(&self.asked).retain(|_, (of, _)| *of != gone);
            }
            _ => {}
        }
    }

    fn send(&self, session: &str, id: u64, method: &str, with: Value) -> bool {
        let mut m = json!({ "id": id, "method": method, "params": with });
        if !session.is_empty() { m["sessionId"] = session.into() }
        !self.over.load(Relaxed) && self.to.send(m.to_string()).is_ok()
    }
    /// Said, without waiting for how it went.
    fn tell(&self, session: &str, method: &str, with: Value) { self.send(session, self.n.fetch_add(1, Relaxed), method, with); }

    async fn ask(&self, session: &str, method: &str, with: Value) -> Got<Value> {
        let (id, (to, answer)) = (self.n.fetch_add(1, Relaxed), oneshot::channel());
        lock(&self.asked).insert(id, (session.into(), to));
        if !self.send(session, id, method, with) { lock(&self.asked).remove(&id); return Err("the browser is closed".into()) }
        match timeout(SLOW, answer).await {
            Ok(Ok(got)) => got,
            Ok(Err(_)) => Err("the page was closed".into()),
            Err(_) => { lock(&self.asked).remove(&id); Err(format!("{method} took too long")) }
        }
    }
}

impl Seen {
    fn gone(&self) { self.closed.store(true, Relaxed); self.happened.notify_one(); self.lives.notify_waiters() }
    fn came(&self, p: &Value) {
        // What is in a frame of it is not the page.
        if p["frameId"] != self.target.as_str() { return }
        let mut l = lock(&self.life);
        if p.get("loaderId").is_some_and(|id| id != l.page.as_str()) { *l = Life { page: p["loaderId"].as_str().unwrap_or("").into(), ..Life::default() } }
        match p["name"].as_str() { Some("DOMContentLoaded") => l.read = true, Some("networkIdle") => l.still = true, None => l.within += 1, _ => return }
        drop(l);
        self.lives.notify_waiters();
    }
}

/// Ordinary laptops and desktops. One is picked for each profile and kept: the same account has the same screen.
const SIZES: [(u32, u32); 8] = [(1920, 1080), (1536, 864), (1600, 900), (1440, 900), (1366, 768), (1680, 1050), (1280, 800), (2560, 1440)];
fn size(profile: &Path) -> (u32, u32) { SIZES[profile.to_string_lossy().chars().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c.encode_utf16(&mut [0; 2])[0].into())) as usize % SIZES.len()] }

/// Where a hidden window waits: left of everything, where it is still drawn. Windows parks the minimised ones at -32000, and draws none.
const OFF: (i32, i32) = (-2400, 60);

/// What a browser set to this language says that it reads.
fn languages(locale: &str) -> String { match locale.split_once('-') { Some((base, _)) => format!("{locale},{base}"), None => locale.into() } }

fn arguments(s: &Start, sandbox: bool, proxy: Option<String>) -> Vec<String> {
    let (w, h) = size(&s.profile);
    let mut all: Vec<String> = [
        "--remote-debugging-port=0", "--disable-blink-features=AutomationControlled", "--autoplay-policy=no-user-gesture-required",
        // A page out of sight is still one in use.
        "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows",
        // Nor is there a process kept ready for a page that may come, or one for what Chrome adds by itself: 49 MB less.
        "--disable-features=CalculateNativeWinOcclusion,Translate,MediaRouter,OptimizationHints,SpareRendererForSitePerProcess", "--disable-component-extensions-with-background-pages",
        // Nothing to click away, and nothing that it does for itself.
        "--no-first-run", "--no-default-browser-check", "--disable-search-engine-choice-screen", "--disable-popup-blocking", "--disable-prompt-on-repost", "--disable-hang-monitor", "--disable-infobars",
        "--disable-background-networking", "--disable-client-side-phishing-detection", "--disable-breakpad", "--disable-sync", "--metrics-recording-only",
        // How the sign-in in a profile is locked up. With another way the accounts there are would all be signed out.
        "--password-store=basic", "--use-mock-keychain",
    ].map(String::from).into();
    all.extend([format!("--user-data-dir={}", s.profile.display()), format!("--lang={}", s.locale)]);
    // Silent too: what plays in a window nobody sees can't be muted by anyone.
    if s.hidden { all.extend([format!("--window-position={},{}", OFF.0, OFF.1), format!("--window-size={w},{h}"), "--mute-audio".into()]) } else { all.push("--start-maximized".into()) }
    all.extend(proxy.map(|p| format!("--proxy-server={p}")));
    if cfg!(target_os = "linux") { all.push("--disable-dev-shm-usage".into()); if !sandbox { all.push("--no-sandbox".into()) } }
    // The tests', whose sites are made up.
    let more = std::env::var("LLMSELFBOT_CHROME_ARGS").unwrap_or_else(|_| if cfg!(test) { "--headless=new".into() } else { String::new() });
    const WHERE: &str = "--host-resolver-rules=";
    let rules: Vec<String> = s.never.iter().map(|n| format!("MAP {n} ~NOTFOUND")).chain(more.lines().filter_map(|l| l.strip_prefix(WHERE)).map(String::from)).collect();
    if !rules.is_empty() { all.push(format!("{WHERE}{}", rules.join(","))) }
    all.extend(more.lines().filter(|l| !l.starts_with(WHERE)).map(String::from));
    all.push("about:blank".into());
    all
}

/// A window with nobody signed in, which is gone with everything it was told when this is.
pub struct Stranger { w: Arc<Wire>, who: Value, tab: Tab }
impl std::ops::Deref for Stranger { type Target = Tab; fn deref(&self) -> &Tab { &self.tab } }
impl Drop for Stranger { fn drop(&mut self) { self.w.tell("", "Target.disposeBrowserContext", json!({ "browserContextId": self.who })) } }

impl Chrome {
    /// Up to three times: what still holds the profile is this account's Chrome from before, and is closed first.
    pub async fn launch(s: &Start, warn: impl Fn(&str)) -> Got<Chrome> {
        #[cfg(unix)]
        let mut sandbox = unsafe { libc::geteuid() } != 0;
        #[cfg(not(unix))]
        let mut sandbox = true;
        for attempt in 1.. {
            match Self::starts(s, sandbox).await {
                Err(why) if attempt < 3 => {
                    warn(&format!("Chrome did not start ({why}); closing any Chrome left on this profile and trying again."));
                    window::close_on(&s.profile).await;
                    // Some Linuxes let only their own Chrome have a sandbox.
                    sandbox = sandbox && !cfg!(target_os = "linux");
                    sleep(Duration::from_secs(2 * attempt)).await;
                }
                got => return got,
            }
        }
        unreachable!()
    }

    async fn starts(s: &Start, sandbox: bool) -> Got<Chrome> {
        let door = match &s.proxy { Some(p) if !p.user.is_empty() => Some(relay::Door::to(p.clone()).await.map_err(|e| e.to_string())?), _ => None };
        let proxy = s.proxy.as_ref().map(|p| match &door {
            Some(d) => format!("http://127.0.0.1:{}", d.port),
            None => format!("{}://{}:{}", if p.scheme == "socks5h" { "socks5" } else { &p.scheme }, if p.host.contains(':') { format!("[{}]", p.host) } else { p.host.clone() }, p.port),
        });
        // It writes down where it listens. What is there is from the last time.
        let told = s.profile.join("DevToolsActivePort");
        let _ = fs::remove_file(&told);
        let mut cmd = machine::quiet(&s.exe);
        cmd.args(arguments(s, sandbox, proxy)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        for own in ["LLMSELFBOT_FRONT", "LLMSELFBOT_ARGV", "LLMSELFBOT_TOLD"] { cmd.env_remove(own); }
        let mut child = cmd.spawn().map_err(|e| crate::py::os_error(&e))?;
        let (mut until, mut ended) = (Instant::now() + Duration::from_secs(40), None);
        let (port, path) = loop {
            let said = fs::read_to_string(&told).unwrap_or_default();
            if let Some((port, path)) = said.split_once('\n') && let Ok(port) = port.trim().parse::<u16>() && !path.trim().is_empty() { break (port, path.trim().to_string()) }
            // One that starts itself again is another process from then on.
            if ended.is_none() && let Ok(Some(code)) = child.try_wait() { ended = Some(code); until = until.min(Instant::now() + Duration::from_secs(3)) }
            if Instant::now() > until { return Err(ended.map_or("it took too long".into(), |c| format!("it ended, {c}"))) }
            sleep(Duration::from_millis(50)).await;
        };
        let line = async {
            let s = TcpStream::connect(("127.0.0.1", port)).await.map_err(|e| crate::py::os_error(&e))?;
            let _ = s.set_nodelay(true);
            // A picture or a video comes in one message.
            let how = WebSocketConfig::default().read_buffer_size(16 << 10).max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20));
            client_async_with_config(format!("ws://127.0.0.1:{port}{path}"), s, Some(how)).await.map(|(l, _)| l).map_err(|e| e.to_string())
        };
        let w = Wire::on(timeout(Duration::from_secs(20), line).await.map_err(|_| "it does not talk")??);
        let pid = w.ask("", "SystemInfo.getProcessInfo", json!({})).await.ok().and_then(|v| v["processInfo"].as_array()?.iter().find(|p| p["type"] == "browser")?["id"].as_u64()).map_or(child.id().unwrap_or(0), |n| n as u32);
        let c = Chrome { w, child: Mutex::new(Some(child)), hidden: s.hidden, dress: Arc::new(Dress { languages: languages(&s.locale), timezone: s.timezone.clone() }), pid, _door: door };
        if s.hidden { c.out_of_the_taskbar(4).await }
        Ok(c)
    }

    /// The window turns up a moment after Chrome itself.
    async fn out_of_the_taskbar(&self, tries: u64) { for n in 1..=tries { if window::taskbar(self.pid, false).await || n == tries { return } sleep(Duration::from_millis(500 * n)).await } }

    pub fn gone(&self) -> bool { self.w.over.load(Relaxed) }
    /// Until it is closed, by a person or by itself.
    pub async fn ended(&self) { let over = self.w.ended.notified(); if !self.gone() { over.await } }

    /// The tab it has open already, or a new one.
    pub async fn tab(&self) -> Got<Tab> {
        for _ in 0..20 {
            let all = self.w.ask("", "Target.getTargets", json!({})).await?;
            if let Some(id) = all["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page" && t["attached"] != true).and_then(|t| t["targetId"].as_str()) { return Tab::on(&self.w, id, &self.dress).await }
            sleep(Duration::from_millis(50)).await;
        }
        self.new_tab().await
    }
    pub async fn new_tab(&self) -> Got<Tab> { self.opens(json!({ "url": "about:blank" })).await }
    /// One behind the others that stays as it is in front: drawn, playing, and there for the mouse. Chrome stops all that in a tab
    /// that can't be seen.
    pub async fn tab_behind(&self) -> Got<Tab> { let t = self.opens(json!({ "url": "about:blank", "background": true })).await?; t.stays_awake().await?; Ok(t) }
    /// Those that its pages opened by themselves, each with its address.
    pub async fn strays(&self) -> Got<Vec<(String, String)>> {
        let mut all = self.w.ask("", "Target.getTargets", json!({})).await?;
        let own: Vec<String> = lock(&self.w.tabs).values().map(|t| t.target.clone()).collect();
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        Ok(all["targetInfos"].as_array_mut().into_iter().flatten().filter(|t| t["type"] == "page").map(|t| (text(&t["targetId"]), text(&t["url"]))).filter(|(id, _)| !own.contains(id)).collect())
    }
    pub async fn shuts(&self, stray: &str) { let _ = self.w.ask("", "Target.closeTarget", json!({ "targetId": stray })).await; }
    async fn opens(&self, with: Value) -> Got<Tab> { let t = self.w.ask("", "Target.createTarget", with).await?; Tab::on(&self.w, t["targetId"].as_str().unwrap_or(""), &self.dress).await }

    /// A window that is nobody's: none of this browser's cookies, and none of its own are left once it is let go of.
    pub async fn stranger(&self) -> Got<Stranger> {
        let who = self.w.ask("", "Target.createBrowserContext", json!({})).await?["browserContextId"].take();
        match self.opens(json!({ "url": "about:blank", "browserContextId": who })).await {
            Ok(tab) => Ok(Stranger { w: self.w.clone(), who, tab }),
            Err(why) => { self.w.tell("", "Target.disposeBrowserContext", json!({ "browserContextId": who })); Err(why) }
        }
    }

    /// For a browser that reads what strangers wrote: from now on nothing is loaded in it, in any tab and whatever is in there, that
    /// `may` doesn't allow. Nothing is downloaded, and a window that a page opens is closed.
    pub async fn only(&self, may: May) -> Got<()> {
        let _ = self.w.may.set(may);
        self.w.ask("", "Browser.setDownloadBehavior", json!({ "behavior": "deny" })).await?;
        self.w.ask("", "Target.setDiscoverTargets", json!({ "discover": true })).await?;
        self.w.ask("", "Fetch.enable", json!({ "patterns": [{ "urlPattern": "*" }] })).await.map(drop)
    }

    async fn moves(&self, t: &Tab, at: (i32, i32)) -> Got<()> {
        let id = self.w.ask("", "Browser.getWindowForTarget", json!({ "targetId": t.target })).await?["windowId"].take();
        self.w.ask("", "Browser.setWindowBounds", json!({ "windowId": id, "bounds": { "windowState": "normal" } })).await?;
        self.w.ask("", "Browser.setWindowBounds", json!({ "windowId": id, "bounds": { "left": at.0, "top": at.1 } })).await.map(drop)
    }
    /// The window is brought onto the screen, for something only a person can do.
    pub async fn shows(&self, t: &Tab) { window::taskbar(self.pid, true).await; if self.moves(t, (80, 40)).await.is_ok() { let _ = t.ask("Page.bringToFront", json!({})).await; } }
    /// And off it again, for an account that runs hidden.
    pub async fn hides(&self, t: &Tab) { if self.hidden && self.moves(t, OFF).await.is_ok() { self.out_of_the_taskbar(2).await } }

    /// Closed as a person closes it: that is when it writes down who is signed in.
    pub async fn close(&self) {
        let child = lock(&self.child).take();
        let _ = timeout(Duration::from_secs(5), self.w.ask("", "Browser.close", json!({}))).await;
        let _ = timeout(Duration::from_secs(5), self.ended()).await;
        if let Some(mut c) = child && timeout(Duration::from_secs(8), c.wait()).await.is_err() { let _ = c.kill().await; }
    }
}
