//! The programs the app can fetch: ffmpeg, the voice channels' opus, and the packages and the browser of the socials that run
//! in one (app/utils/binaries.py, app/web/routes/system_routes.py).
use crate::{clock, health::program, http, local::machine::{self, which}, logs::Logs, paths::Paths, py, reply::{Answer, no}};
use serde_json::{Value, json};
use std::{env::{self, consts::EXE_SUFFIX, current_dir}, fs::{self, File}, io::{self, BufRead, BufReader}, path::{Path, PathBuf}, process::Stdio, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering::SeqCst}}, time::{Duration, Instant}};
use tokio::{io::AsyncWriteExt, task::spawn_blocking};
use zip::ZipArchive;

/// The programs it looks for, as the Python half does (scripts/shared_tables.py).
static PROGRAMS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("programs.json")).expect("programs.json"));

/// One of each at a time, however often the button is pressed.
static FFMPEG: AtomicBool = AtomicBool::new(false);
static OPUS: AtomicBool = AtomicBool::new(false);
static PACKAGES: AtomicBool = AtomicBool::new(false);
/// Lets the next one have its turn, whatever becomes of this one.
struct Turn(&'static AtomicBool);
impl Turn {
    // Made only when it is this one's turn: one that is made and let go of ends the turn of whoever has it.
    fn of(of: &'static AtomicBool) -> Option<Turn> { (!of.swap(true, SeqCst)).then(|| Turn(of)) }
}
impl Drop for Turn { fn drop(&mut self) { self.0.store(false, SeqCst) } }

fn bin(p: &Paths) -> PathBuf { p.data.join("bin") }
fn said(p: Option<PathBuf>) -> Value { p.map_or(Value::Null, |p| p.to_string_lossy().into()) }
pub fn opus(p: &Paths) -> Option<PathBuf> { ["opus.dll", "libopus-0.x64.dll", "libopus-0.dll"].iter().map(|f| bin(p).join(f)).find(|f| f.is_file()) }

pub fn ffmpeg_status(p: &Paths) -> Answer {
    Ok(json!({ "ffmpeg": said(program(p, "ffmpeg")), "ffprobe": said(program(p, "ffprobe")), "bundled": bin(p).join(format!("ffmpeg{EXE_SUFFIX}")).is_file(), "bin_dir": bin(p).to_string_lossy(), "installable": cfg!(windows), "installing": FFMPEG.load(SeqCst) }).into())
}
pub fn opus_status(p: &Paths) -> Answer {
    let dll = opus(p);
    Ok(json!({ "dll": dll.as_ref().map_or("".into(), |d| d.to_string_lossy()), "bundled": dll.is_some(), "bin_dir": bin(p).to_string_lossy(), "installing": OPUS.load(SeqCst) }).into())
}

/// Fetches a file whole, and says how far it is.
async fn fetch(url: &str, to: &Path, mut far: impl FnMut(u64)) -> Result<(), String> {
    let wait = Duration::from_secs(60);
    let words = |e: http::Trouble| e.why();
    let mut a = http::get(url, wait).await.map_err(words)?;
    if !a.status().is_success() { return Err(format!("HTTP Error {}", a.status().as_u16())) }
    let (all, mut have, mut told) = (a.content_length().unwrap_or(0), 0, 0);
    let broke = |e: io::Error| py::os_error(&e);
    let mut f = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::create(to).await.map_err(broke)?);
    while let Some(piece) = http::piece(&mut a, wait).await.map_err(words)? {
        f.write_all(piece.as_ref()).await.map_err(broke)?;
        have += piece.as_ref().len() as u64;
        if let Some(part) = (have * 100).checked_div(all).filter(|part| *part >= told + 10) { told = part; far(part) }
    }
    f.flush().await.map_err(broke)?;
    if all > 0 && have != all { return Err(format!("the download stopped at {have} of {all} bytes")) }
    Ok(())
}

/// Takes these files out of an archive, wherever in it they are. How many there were.
fn take(from: &Path, wanted: &[String], to: &Path) -> io::Result<usize> {
    let mut z = ZipArchive::new(BufReader::new(File::open(from)?))?;
    let mut n = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let own = f.name()?.rsplit('/').next().unwrap_or("").to_string();
        let Some(name) = wanted.iter().find(|w| w.eq_ignore_ascii_case(&own)) else { continue };
        // Never half of one under its real name: it would be started.
        let part = to.join(format!("{name}.part"));
        io::copy(&mut f, &mut File::create(&part)?)?;
        fs::rename(part, to.join(name))?;
        n += 1;
    }
    Ok(n)
}

async fn taken(archive: PathBuf, wanted: Vec<String>, to: PathBuf) -> Result<usize, String> {
    spawn_blocking(move || take(&archive, &wanted, &to)).await.map_err(|e| e.to_string())?.map_err(|e| py::os_error(&e))
}

async fn get_ffmpeg(p: &Paths, say: impl Fn(&str)) -> Result<(), String> {
    if !cfg!(windows) { return Err("Auto-install is Windows-only - use your package manager (apt/brew install ffmpeg).".into()) }
    if program(p, "ffmpeg").is_some() && program(p, "ffprobe").is_some() { return Ok(()) }
    let (to, archive) = (bin(p), bin(p).join("ffmpeg-download.zip"));
    fs::create_dir_all(&to).map_err(|e| py::os_error(&e))?;
    say("Downloading ffmpeg (~80 MB)...");
    let got = async {
        fetch(crate::device::TABLES["fetched"]["ffmpeg"].as_str().unwrap_or(""), &archive, |part| say(&format!("Downloading ffmpeg... {part}%"))).await?;
        say("Extracting...");
        if taken(archive.clone(), ["ffmpeg", "ffprobe"].map(|n| format!("{n}{EXE_SUFFIX}")).into(), to.clone()).await? == 0 { return Err("archive did not contain ffmpeg".into()) }
        say(&format!("ffmpeg installed to {}", to.display()));
        Ok(())
    }.await;
    let _ = fs::remove_file(archive);
    got
}

/// The newest of PyOgg's packages for Windows: opus itself is in there.
fn wheel(v: &Value) -> Option<String> {
    v["releases"].as_object()?.values().rev().flat_map(|files| files.as_array().into_iter().flatten()).find(|f| f["filename"].as_str().is_some_and(|n| n.ends_with("win_amd64.whl")))?["url"].as_str().map(String::from)
}

async fn get_opus(p: &Paths, say: impl Fn(&str)) -> Result<(), String> {
    if !cfg!(windows) { return Err("Auto-install is Windows-only - use your package manager (apt/brew install libopus0).".into()) }
    if opus(p).is_some() { return Ok(()) }
    let (to, archive) = (bin(p), bin(p).join("opus-download.zip"));
    fs::create_dir_all(&to).map_err(|e| py::os_error(&e))?;
    say("Finding the opus library...");
    let list = http::ask(crate::device::TABLES["fetched"]["opus"].as_str().unwrap_or(""), &[], None, Duration::from_secs(30)).await.and_then(|a| a.json()).map_err(|e| e.why())?;
    let from = wheel(&list).ok_or("no Windows build of PyOgg was found")?;
    say("Downloading the opus library...");
    let got = async {
        fetch(&from, &archive, |_| ()).await?;
        say("Extracting...");
        if taken(archive.clone(), vec!["opus.dll".into()], to.clone()).await? == 0 { return Err("the wheel did not contain opus.dll".into()) }
        say(&format!("opus installed to {}", to.display()));
        Ok(())
    }.await;
    let _ = fs::remove_file(archive);
    got
}

/// Starts fetching ffmpeg or opus, which goes on in the log.
pub fn install(p: Paths, logs: Arc<Logs>, ffmpeg: bool) -> Value {
    let Some(turn) = Turn::of(if ffmpeg { &FFMPEG } else { &OPUS }) else { return json!({ "ok": false, "reason": "install already in progress" }) };
    tokio::spawn(async move {
        let _turn = turn;
        let (on, done) = if ffmpeg { ("ffmpeg-install", "ffmpeg ready - voice messages enabled.") } else { ("opus-install", "opus ready - voice calls enabled.") };
        let say = |text: &str| logs.add(on, text, None);
        match if ffmpeg { get_ffmpeg(&p, say).await } else { get_opus(&p, say).await } { Ok(()) => say(done), Err(e) => logs.add(on, &format!("Install failed: {e}"), Some("error")) }
    });
    json!({ "ok": true, "queued": true })
}

// ── The socials that run in a browser ──

/// A browser this computer already has, and what it is: about 400 MB less to fetch, and what a person really uses.
pub fn installed_browser() -> Option<(&'static str, PathBuf)> {
    let set = env::var("PUPPETEER_EXECUTABLE_PATH").ok().map(|v| PathBuf::from(v.trim())).filter(|f| f.is_file());
    let system = if machine::made_up() { "" } else if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "" };
    let own = env::var("LOCALAPPDATA").unwrap_or_default();
    let named = |v: &'static Value| v.as_array().into_iter().flatten().filter_map(|r| Some((r[0].as_str()?, r[1].as_str()?)));
    set.map(|f| ("Custom", f)).or_else(|| named(&PROGRAMS["browsers"][system]).map(|(n, f)| (n, PathBuf::from(f.replace("%LOCALAPPDATA%", &own)))).find(|(_, f)| f.is_file()))
        .or_else(|| named(&PROGRAMS["on_path"]).find_map(|(n, f)| Some((n, which(f)?))))
}

pub fn source() -> PathBuf { current_dir().unwrap_or_default().join("app").join("platforms").join("snapchat") }
/// Where Node's packages for them are: with the data, or in a source checkout.
pub fn packages(p: &Paths) -> Option<PathBuf> { [p.data.join("snapchat"), source()].into_iter().find(|d| d.join("node_modules").is_dir()) }

/// The browser they would run in, or nothing. Puppeteer takes Node over four seconds to say it, so what it said is kept.
pub async fn browser(p: &Paths, again: bool) -> Option<PathBuf> {
    static LAST: Mutex<Option<(Instant, Option<PathBuf>)>> = Mutex::new(None);
    let last = || LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, there)) = last().as_ref().filter(|(at, _)| !again && at.elapsed().as_secs() < 900) { return there.clone() }
    let p = p.clone();
    let (mut there, node, on) = spawn_blocking(move || (installed_browser().map(|b| b.1), which("node"), packages(&p))).await.unwrap_or_default();
    if there.is_none() && let (Some(node), Some(on)) = (node, on) {
        let ask = PROGRAMS["puppeteer"][0].as_str().unwrap_or_default();
        let said = machine::run(machine::quiet(node).args(["-e", ask]).current_dir(on), Duration::from_secs(45)).await;
        there = said.ok().map(|s| PathBuf::from(s.out.trim())).filter(|f| f.is_file());
    }
    *last() = Some((Instant::now(), there.clone()));
    there
}

/// What each account of a platform says it is doing, the latest first.
fn states(p: &Paths, on: &str) -> Vec<Value> {
    /// One that runs says so every minute. What the others said last is worth knowing still, but not as how it is now.
    const OLD: f64 = 180.0;
    let mut files: Vec<PathBuf> = fs::read_dir(p.data.join("ipc")).into_iter().flatten().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.strip_prefix(on).is_some_and(|n| n.starts_with("_state") && n.ends_with(".json")))).map(|e| e.path()).collect();
    files.sort();
    let mut out: Vec<(f64, Value)> = files.iter().filter_map(|f| {
        let v: Value = serde_json::from_slice(&fs::read(f).ok()?).ok().filter(Value::is_object)?;
        let at = py::float(&v["at"]).unwrap_or(0.0);
        let mut one = json!({ "account": v["account"], "state": py::text_or_empty(&v["state"]), "detail": py::text_or_empty(&v["detail"]), "at": at, "stale": at == 0.0 || clock::now() - at > OLD });
        // Minecraft's: what it does in the game. And what a social's account can't find on its site any more.
        for k in ["game", "site"] { if v[k].is_object() { one[k] = v[k].clone() } }
        Some((at, one))
    }).collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|o| o.1).collect()
}

pub async fn socials_status(p: &Paths) -> Value {
    // Before anything is looked for: an installer that ends meanwhile has left it by then.
    let installing = PACKAGES.load(SeqCst);
    let q = p.clone();
    let on = spawn_blocking(move || packages(&q).is_some()).await.unwrap_or(false);
    let there = if on { browser(p, false).await } else { None };
    let p = p.clone();
    spawn_blocking(move || json!({
        "node": said(which("node")), "npm": said(which("npm")), "modules_installed": on, "browser": there.as_ref().map_or("".into(), |b| b.to_string_lossy()),
        // One the computer had, or one that was fetched: "installed" means something else to whoever is about to fetch 180 MB.
        "browser_name": installed_browser().map_or("", |b| b.0), "deps_installed": there.is_some(), "installing": installing, "dir": p.data.join("snapchat").to_string_lossy(),
        "runners": states(&p, "snap"), "tiktok_runners": states(&p, "tiktok"), "instagram_runners": states(&p, "insta"), "x_runners": states(&p, "x"), "reddit_runners": states(&p, "reddit"), "whatsapp_runners": states(&p, "wa"),
    })).await.unwrap_or_default()
}

/// Where Puppeteer keeps the browsers it fetched.
fn fetched() -> Vec<PathBuf> { env::var_os("PUPPETEER_CACHE_DIR").map(PathBuf::from).into_iter().chain(env::home_dir().map(|h| h.join(".cache").join("puppeteer"))).filter(|d| d.is_dir()).collect() }

fn inside(dir: &Path) -> Vec<fs::DirEntry> { fs::read_dir(dir).into_iter().flatten().flatten().collect() }

/// Whether a browser's program is anywhere in there.
fn has_program(dir: &Path) -> bool {
    inside(dir).iter().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.file_type().is_ok_and(|t| t.is_dir()) { has_program(&e.path()) } else { name.ends_with(".exe") || matches!(&*name, "chrome" | "chrome-headless-shell" | "Google Chrome for Testing") }
    })
}

/// Takes away the browsers that were only half fetched: Puppeteer thinks it has them, and would never fetch them again.
fn clear_broken(on: &[PathBuf], say: impl Fn(&str)) {
    for dir in on.iter().flat_map(|r| ["chrome", "chrome-headless-shell"].map(|b| r.join(b))) {
        for e in inside(&dir) { if e.file_type().is_ok_and(|t| t.is_dir()) && !has_program(&e.path()) && fs::remove_dir_all(e.path()).is_ok() { say(&format!("Removed incomplete browser download: {}", e.file_name().to_string_lossy())) } }
    }
}

/// The archives they came in, which are never read again. How many megabytes that was.
fn drop_archives(on: &[PathBuf]) -> u64 {
    let archive = |f: &Path| f.extension().is_some_and(|x| ["zip", "gz", "bz2", "xz"].iter().any(|a| x.eq_ignore_ascii_case(a)));
    let there = on.iter().flat_map(|r| inside(r)).flat_map(|e| if e.file_type().is_ok_and(|t| t.is_dir()) { inside(&e.path()) } else { vec![e] });
    there.filter(|e| archive(&e.path())).filter_map(|e| { let n = e.metadata().ok().filter(|m| m.is_file())?.len(); fs::remove_file(e.path()).ok().map(|_| n) }).sum::<u64>() >> 20
}

/// Runs a program to its end, each line it prints in the log.
async fn follow(logs: &Arc<Logs>, with: &Path, args: &[&str], on: &Path, called: &str, own: bool) -> io::Result<i32> {
    logs.add("snapchat-install", &format!("$ {called}"), None);
    let (out, to) = io::pipe()?;
    let mut c = machine::quiet(with);
    // The browser without a window is 113 MB nobody here ever uses.
    c.args(args).current_dir(on).env("PUPPETEER_SKIP_CHROME_HEADLESS_SHELL_DOWNLOAD", "true").stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to).kill_on_drop(true);
    if own { c.env("PUPPETEER_SKIP_DOWNLOAD", "true"); }
    let mut run = c.spawn()?;
    // It has the other end of the pipe: without this, reading would never end.
    drop(c);
    let l = logs.clone();
    let _ = spawn_blocking(move || for line in BufReader::new(out).split(b'\n').map_while(Result::ok) { l.add("snapchat-install", &String::from_utf8_lossy(&line), None) }).await;
    Ok(run.wait().await?.code().unwrap_or(-1))
}

async fn get_packages(p: &Paths, logs: &Arc<Logs>, npm: &Path) -> io::Result<()> {
    let say = |text: &str, how| logs.add("snapchat-install", text, how);
    let to = p.data.join("snapchat");
    fs::create_dir_all(&to)?;
    let (list, from) = (to.join("package.json"), source().join("package.json"));
    if !list.exists() && from.exists() { fs::copy(from, list)?; }
    let (l, had) = (logs.clone(), spawn_blocking(installed_browser).await?);
    let _ = spawn_blocking(move || clear_broken(&fetched(), |t| l.add("snapchat-install", t, None))).await;
    if let Some((name, at)) = &had { say(&format!("Found {name} already installed, skipping the browser download: {}", at.display()), None) }
    let code = follow(logs, npm, &["install", "--no-fund", "--no-audit"], &to, "npm install", had.is_some()).await?;
    if code != 0 { say(&format!("npm install failed with code {code}"), Some("error")); return Ok(()) }
    // That fetches the browser too, and says nothing when it didn't work: looked for, and asked for by name when it isn't there.
    if browser(p, true).await.is_none() {
        say("No browser found, downloading one (~180 MB).", None);
        const GET: [&str; 4] = ["puppeteer", "browsers", "install", "chrome"];
        let (npx, first): (_, &[&str]) = match which("npx") { Some(x) => (x, &["--yes"]), None => (npm.into(), &["exec", "--yes", "--"]) };
        let code = follow(logs, &npx, &[first, &GET].concat(), &to, "puppeteer browsers install chrome", false).await?;
        if code != 0 { say(&format!("Browser download failed with code {code}"), Some("error")) }
    }
    let freed = spawn_blocking(|| drop_archives(&fetched())).await?;
    if freed > 0 { say(&format!("Removed {freed} MB of leftover download archives."), None) }
    match browser(p, true).await {
        Some(at) => say(&format!("Install complete, Chrome at {}. Start the Snapchat account to use it.", at.display()), None),
        None => say("Install finished but Chrome still cannot be found. Check the log above, then retry - a partial download is cleared automatically.", Some("error")),
    }
    Ok(())
}

pub fn install_packages(p: Paths, logs: Arc<Logs>) -> Answer {
    let Some(npm) = which("npm") else { return no(400, "npm not found - install Node.js first") };
    let Some(turn) = Turn::of(&PACKAGES) else { return Ok(json!({ "ok": false, "reason": "install already in progress" }).into()) };
    tokio::spawn(async move {
        let _turn = turn;
        if let Err(e) = get_packages(&p, &logs, &npm).await { logs.add("snapchat-install", &format!("Install error: {}", py::os_error(&e)), Some("error")) }
    });
    Ok(json!({ "ok": true, "queued": true }).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn one_at_a_time() {
        static ON: AtomicBool = AtomicBool::new(false);
        let first = Turn::of(&ON);
        assert!(first.is_some() && Turn::of(&ON).is_none() && Turn::of(&ON).is_none());
        drop(first);
        assert!(Turn::of(&ON).is_some());
    }
    /// The real ones, from where they really are. Asked for by name (.github/workflows/rust.yml): it is 80 MB.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "80 MB from the internet"]
    async fn fetches_both() {
        let p = Paths { data: env::temp_dir().join(format!("fetched-{}", std::process::id())) };
        let say = |t: &str| println!("{t}");
        get_opus(&p, say).await.unwrap();
        get_ffmpeg(&p, say).await.unwrap();
        for name in ["ffmpeg.exe", "ffprobe.exe"] { assert!(std::process::Command::new(bin(&p).join(name)).arg("-version").output().unwrap().stdout.starts_with(b"ff")) }
        assert!(opus(&p).unwrap().metadata().unwrap().len() > 100_000 && inside(&bin(&p)).len() == 3);
        fs::remove_dir_all(&p.data).unwrap();
    }
    #[test]
    fn half_fetched_browsers() {
        let d = env::temp_dir().join(format!("browsers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for f in ["chrome/linux-1/chrome-linux64/chrome", "chrome/mac-1/a.app/Contents/MacOS/Google Chrome for Testing", "chrome/win-1/x/chrome.exe", "chrome/half-1/x/readme", "chrome/1-chrome.zip", "chrome/linux-1/chrome-linux64/kept.zip"] {
            let f = d.join(f); fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(f, vec![b'x'; 2 << 20]).unwrap();
        }
        let gone = Mutex::new(vec![]);
        clear_broken(std::slice::from_ref(&d), |t| gone.lock().unwrap().push(t.to_string()));
        assert_eq!(*gone.lock().unwrap(), ["Removed incomplete browser download: half-1"]);
        assert_eq!((drop_archives(std::slice::from_ref(&d)), inside(&d.join("chrome")).len()), (2, 3));
        assert!(d.join("chrome/linux-1/chrome-linux64/kept.zip").is_file());
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn out_of_an_archive() {
        let d = env::temp_dir().join(format!("taken-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let mut z = zip::ZipWriter::new(File::create(d.join("x.zip")).unwrap());
        for n in ["a/bin/ffmpeg", "a/bin/ffplay", "a/OPUS.dll"] { z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(n.as_bytes()).unwrap(); }
        z.finish().unwrap();
        assert_eq!(take(&d.join("x.zip"), &["ffmpeg".into(), "opus.dll".into()], &d).unwrap(), 2);
        assert_eq!((fs::read_to_string(d.join("opus.dll")).unwrap(), d.join("ffplay").exists()), ("a/OPUS.dll".into(), false));
        fs::remove_dir_all(d).unwrap();
        let v = json!({ "releases": { "0.1": [{ "filename": "a-win_amd64.whl", "url": "old" }], "0.2": [{ "filename": "a-win32.whl", "url": "no" }, { "filename": "b-win_amd64.whl", "url": "new" }], "0.3": [] } });
        assert_eq!((wheel(&v), wheel(&json!({}))), (Some("new".into()), None));
    }
}
