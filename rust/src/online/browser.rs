//! A Chrome of its own, for what a page only shows once its JavaScript ran: Google asked the way a person asks it, and a look at
//! the screen (app/utils/web/browser.py). It is app/platforms/snapchat/webbrowser.js, run by Node beside the Puppeteer that is
//! installed there. It starts when it is first needed and ends after a few minutes with nothing to do. Its window is off the
//! screen, and its profile is its own: never an account's, which is signed in to something.
//!
//! Without Node, the packages, or a Chrome that starts, there is no tab to be had, and pages are read plainly.
use super::{guard, page::{self, Link, Page}, search::Found};
use crate::{health, local::machine, logs::Logs, paths::Paths, programs, py};
use serde_json::{Value, json};
use std::{collections::{HashMap, VecDeque}, env, fs, io, path::{Path, PathBuf}, process::Stdio, sync::{Arc, Mutex, MutexGuard, atomic::{AtomicU64, Ordering::Relaxed}}, time::{Duration, Instant}};
use tokio::{io::{AsyncBufReadExt, AsyncWriteExt, BufReader}, process::{Child, ChildStdin}, sync::{Mutex as Turn, oneshot}, task::spawn_blocking, time::timeout};

const SCRIPT: &str = "webbrowser.js";
/// After a Chrome that would not start: pages are read plainly for so long.
const REST: Duration = Duration::from_secs(600);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// The scripts of this build beside the packages they need: only what is new is written.
fn scripts(p: &Paths) -> io::Result<PathBuf> {
    let (from, to) = (env::current_dir()?.join("app").join("platforms").join("snapchat"), p.data.join("snapchat"));
    fs::create_dir_all(&to)?;
    // A copy of the code with its own packages is run where it is.
    if !from.join("snapchat_runner.js").is_file() || from.join("node_modules").is_dir() && !to.join("node_modules").is_dir() { return Ok(from) }
    for f in fs::read_dir(&from)?.flatten() {
        let (name, path) = (f.file_name(), f.path());
        if !(name == "package.json" || path.extension().is_some_and(|e| e == "js" || e == "mjs")) { continue }
        let Ok(new) = fs::read(&path) else { continue };
        if fs::read(to.join(&name)).ok().as_ref() != Some(&new) { let _ = fs::write(to.join(&name), new); }
    }
    Ok(to)
}

/// Node and the folder its script is in, or why it can't run here.
fn needs(p: &Paths) -> Result<(PathBuf, PathBuf), String> {
    let node = health::program(p, "node").ok_or("Node.js is not installed")?;
    let folder = scripts(p).map_err(|e| format!("the browser files could not be set up ({})", py::os_error(&e)))?;
    if !folder.join("node_modules").join("puppeteer-extra").is_dir() { return Err("the browser packages are not installed (Settings, Snapchat, Install)".into()) }
    if !folder.join(SCRIPT).is_file() { return Err(format!("{SCRIPT} is missing")) }
    Ok((node, folder))
}

/// Who waits for which answer. None: it has ended, and nobody gets one.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>>;

struct Helper { input: Turn<ChildStdin>, waiting: Waiting, next: AtomicU64, child: Mutex<Child>, said: Arc<Mutex<VecDeque<String>>> }

impl Helper {
    fn start(p: &Paths, node: &Path, folder: &Path) -> io::Result<Self> {
        let profile = p.data.join("web").join("profile-app");
        fs::create_dir_all(&profile)?;
        let mut c = machine::quiet(node);
        c.arg(folder.join(SCRIPT)).current_dir(folder).env("LLMSELFBOT_WEB_PROFILE", &profile).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // The one this computer has already: about 400 MB less to fetch.
        if env::var_os("PUPPETEER_EXECUTABLE_PATH").is_none() && let Some((_, there)) = programs::installed_browser() { c.env("PUPPETEER_EXECUTABLE_PATH", there); }
        let mut child = c.spawn()?;
        let (Some(input), Some(out), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else { return Err(io::ErrorKind::BrokenPipe.into()) };
        let (waiting, said): (Waiting, Arc<Mutex<VecDeque<String>>>) = (Arc::new(Mutex::new(Some(HashMap::new()))), Arc::default());
        let (w, s) = (waiting.clone(), said.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).split(b'\n');
            while let Ok(Some(l)) = lines.next_segment().await {
                let Ok(v) = serde_json::from_slice::<Value>(&l) else { continue };
                if let Some(who) = v["id"].as_u64().and_then(|n| lock(&w).as_mut()?.remove(&n)) { let _ = who.send(v); }
            }
            lock(&w).take();
        });
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).split(b'\n');
            while let Ok(Some(l)) = lines.next_segment().await {
                let l = String::from_utf8_lossy(&l).trim_end().to_string();
                if !l.is_empty() { let mut s = lock(&s); s.push_back(l); if s.len() > 12 { s.pop_front(); } }
            }
        });
        Ok(Helper { input: Turn::new(input), waiting, next: AtomicU64::new(1), child: Mutex::new(child), said })
    }

    fn alive(&self) -> bool { lock(&self.waiting).is_some() }

    async fn ask(&self, cmd: &str, mut with: Value, secs: u64) -> Result<Value, String> {
        let (n, (tell, hear)) = (self.next.fetch_add(1, Relaxed), oneshot::channel());
        with["id"] = n.into();
        with["cmd"] = cmd.into();
        match &mut *lock(&self.waiting) { Some(w) => { w.insert(n, tell); } None => return Err("the browser closed".into()) }
        let sent = self.input.lock().await.write_all(format!("{with}\n").as_bytes()).await;
        let got = match sent { Ok(()) => timeout(Duration::from_secs(secs), hear).await, Err(e) => { if let Some(w) = &mut *lock(&self.waiting) { w.remove(&n); } return Err(format!("the browser could not be asked ({})", py::os_error(&e))) } };
        match got {
            Ok(Ok(v)) if v["ok"] == true => Ok(v),
            Ok(Ok(v)) => Err(Some(py::text_or_empty(&v["error"])).filter(|e| !e.is_empty()).unwrap_or("it did not work".into())),
            Ok(Err(_)) => Err("the browser closed".into()),
            Err(_) => { if let Some(w) = &mut *lock(&self.waiting) { w.remove(&n); } Err("the browser took too long".into()) }
        }
    }
}

pub struct Browser { paths: Paths, logs: Arc<Logs>, now: Turn<Option<Arc<Helper>>>, broke: Mutex<Option<Instant>> }

impl Browser {
    pub fn new(paths: Paths, logs: Arc<Logs>) -> Self { Browser { paths, logs, now: Turn::default(), broke: Mutex::default() } }

    fn rests(&self) -> bool { lock(&self.broke).is_some_and(|at| at.elapsed() < REST) }

    async fn helper(&self) -> Option<Arc<Helper>> {
        if self.rests() { return None }
        let mut now = self.now.lock().await;
        if let Some(h) = now.as_ref().filter(|h| h.alive()) { return Some(h.clone()) }
        // Whoever waited while another tried and failed needn't try again.
        if self.rests() { return None }
        let p = self.paths.clone();
        let (node, folder) = spawn_blocking(move || needs(&p)).await.ok()?.ok()?;
        let why = match Helper::start(&self.paths, &node, &folder) {
            Ok(h) => match h.ask("start", json!({}), 45).await {
                Ok(_) => { let h = Arc::new(h); *now = Some(h.clone()); return Some(h) }
                Err(e) => { let _ = lock(&h.child).start_kill(); let last = lock(&h.said).iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join(" "); if e == "the browser closed" && !last.is_empty() { last } else { e } }
            },
            Err(e) => py::os_error(&e),
        };
        *lock(&self.broke) = Some(Instant::now());
        self.logs.add("web", &format!("The web browser did not start ({}): reading pages plainly for a while", py::cut(&why, 160)), None);
        None
    }

    /// A tab of its own, for one time something is looked at. None: pages are read plainly.
    pub async fn tab(&self) -> Option<Tab> {
        let helper = self.helper().await?;
        let id = helper.ask("tab", json!({}), 20).await.ok()?["tab"].as_i64()?;
        Some(Tab { helper, id, url: Mutex::default() })
    }

    /// For the Persona page: whether it can run here, and why not.
    pub async fn status(&self) -> Value {
        let p = self.paths.clone();
        let why = spawn_blocking(move || needs(&p)).await.map_or_else(|e| e.to_string(), |r| r.err().unwrap_or_default());
        json!({ "ready": why.is_empty(), "why": why, "running": self.now.try_lock().is_ok_and(|n| n.as_ref().is_some_and(|h| h.alive())), "resting": self.rests() })
    }
}

pub struct Tab { helper: Arc<Helper>, id: i64, url: Mutex<String> }

impl Tab {
    async fn ask(&self, cmd: &str, mut with: Value, secs: u64) -> Result<Value, String> { with["tab"] = self.id.into(); self.helper.ask(cmd, with, secs).await }

    /// The page it is on now.
    pub fn url(&self) -> String { lock(&self.url).clone() }

    fn page(&self, v: &Value, url: &str) -> Page {
        let p = &v["page"];
        let of = |k: &str, n: usize| py::cut(&py::text_or_empty(&p[k]), n).to_string();
        let url = Some(py::text_or_empty(&p["url"])).filter(|u| !u.is_empty()).unwrap_or(url.into());
        let links = p["links"].as_array().into_iter().flatten().map(|l| Link { text: py::cut(&py::text_or_empty(&l["text"]), 90).into(), url: py::text_or_empty(&l["url"]) }).filter(|l| l.url.starts_with("http://") || l.url.starts_with("https://")).take(80).collect();
        lock(&self.url).clone_from(&url);
        Page { site: page::site(&url), title: of("title", 200), about: of("description", 400), text: of("text", page::WORDS), links, url, ..Page::default() }
    }

    pub async fn open(&self, url: &str) -> Page {
        let to = match guard::check(url).await { Ok(u) => u, Err(why) => return Page { blocked: true, ..Page::no(url, why) } };
        match self.ask("open", json!({ "url": to.as_str() }), 30).await {
            Ok(v) => self.page(&v, to.as_str()),
            // Read plainly it often has enough.
            Err(why) => Some(page::fetch(url).await).filter(Page::ok).unwrap_or_else(|| Page::no(to.as_str(), why)),
        }
    }

    /// Google's results. Err(true): it asked whether this is a robot.
    pub async fn google(&self, q: &str, n: usize) -> Result<Vec<Found>, bool> {
        let v = self.ask("google", json!({ "q": q, "n": n }), 30).await.map_err(|e| e == "captcha")?;
        Ok(v["results"].as_array().into_iter().flatten().map(|r| Found::of(&r["title"], &r["url"], &r["snippet"])).filter(|r| r.url.starts_with("http://") || r.url.starts_with("https://")).collect())
    }

    /// The open site's own search box.
    pub async fn find(&self, q: &str) -> Page {
        match self.ask("find", json!({ "q": q }), 30).await { Ok(v) => { let url = self.url(); self.page(&v, &url) } Err(why) => Page::no(&self.url(), why) }
    }

    /// What it shows, as a JPEG in base64.
    pub async fn shot(&self) -> Option<String> { self.ask("shot", json!({}), 30).await.ok()?["jpeg"].as_str().filter(|j| !j.is_empty()).map(String::from) }

    pub async fn close(self) { let _ = self.ask("close", json!({}), 10).await; }
}
