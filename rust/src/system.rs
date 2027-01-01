//! The System page: what is missing, where the panel can be reached, and new versions (app/web/routes/system_routes.py). Its
//! backups are in kept.rs, and the programs it fetches in programs.rs.
use crate::{accounts::{PLATFORMS, real}, bridge, careful::Careful, config::{self, get}, device::{Device, TABLES, TOLD, told}, env, health, http, local::{self, machine::which}, logs::Logs, online, paths::{Paths, write_whole}, personas, programs, providers::{Known, jobs}, py, reply::{Answer, no}, web::{App, Own}};
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io, net::{IpAddr, Ipv4Addr, UdpSocket}, path::PathBuf, time::Duration};
use tokio::{net::TcpStream, task::spawn_blocking, time::timeout};

pub fn info(p: &Paths) -> Answer { Ok(json!({ "version": *crate::VERSION, "python": told("python"), "os": told("os"), "frozen": TOLD["frozen"], "data_dir": p.data.to_string_lossy(), "boot": told("boot") }).into()) }

// ── Reaching it from another device ──

/// This computer's address on its own network: the one the system would leave by. Nothing is sent.
fn address() -> Option<String> { leaves_by("8.8.8.8:80").map(|ip| ip.to_string()) }
pub fn leaves_by(to: &str) -> Option<Ipv4Addr> { let s = UdpSocket::bind("0.0.0.0:0").ok()?; s.connect(to).ok()?; match s.local_addr().ok()?.ip() { IpAddr::V4(ip) => Some(ip), IpAddr::V6(_) => None } }

/// An address for a phone's camera, dark on nothing: the page puts it on white, since many can't read one that is light on dark.
pub fn code(text: &str) -> String {
    let Ok(q) = QrCode::encode_text(text, QrCodeEcc::Medium) else { return String::new() };
    let (n, mut path) = (q.size(), String::new());
    for y in 0..n {
        let mut x = 0;
        while x < n {
            let long = (x..n).take_while(|i| q.get_module(*i, y)).count() as i32;
            if long > 0 { path += &format!("M{} {}.5h{long}", x + 2, y + 2) }
            x += long + 1;
        }
    }
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {0} {0}\"><path stroke=\"#101018\" d=\"{path}\"/></svg>\n", n + 4)
}

pub fn network(p: &Paths, port: u16) -> Answer {
    let web = config::base(p).ok().and_then(|c| get(&c, "services.webui").cloned()).unwrap_or_default();
    let bind = Some(py::text_or_empty(&web["bind"])).filter(|b| !b.is_empty()).unwrap_or("127.0.0.1".into());
    let ip = address().unwrap_or_default();
    let (here, there) = (format!("http://127.0.0.1:{port}"), if ip.is_empty() { String::new() } else { format!("http://{ip}:{port}") });
    let reachable = !there.is_empty() && bind != "127.0.0.1";
    let to = if reachable { &there } else { &here };
    Ok(json!({ "port": port, "bind": bind, "enabled": web.get("enabled").is_none_or(py::truthy), "ip": ip, "local_url": here, "lan_url": there, "reachable": reachable, "qr": code(to), "qr_target": to }).into())
}

// ── Opening things on this computer ──

/// A folder or a web address, in what the system opens those with.
#[cfg(windows)]
fn open(what: &str) -> io::Result<()> {
    use std::ptr::{null, null_mut};
    let wide: Vec<u16> = what.encode_utf16().chain([0]).collect();
    // Above 32 is what it says when it worked.
    if unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(null_mut(), null(), wide.as_ptr(), null(), null(), 1) } as usize > 32 { Ok(()) } else { Err(io::Error::last_os_error()) }
}
#[cfg(not(windows))]
fn open(what: &str) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut run = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // Waited for behind this, so that nothing of it is left once it has ended.
    std::thread::spawn(move || run.wait());
    Ok(())
}

pub fn open_folder(p: &Paths, body: &Value) -> Answer {
    let what = Some(py::text_or_empty(&body["target"])).filter(|t| !t.is_empty()).unwrap_or("data".into());
    let who = py::text_or_empty(&body["persona"]);
    let mut at = match &*what { "data" => p.data.clone(), "app" => std::env::current_dir().unwrap_or_default(), "pictures" => p.config("pictures"), "logs" => p.data.join("logs"), _ => return no(404, "no such folder") };
    if what == "pictures" && !who.is_empty() {
        if !personas::exists(p, &who) { return no(404, "There is no such persona.") }
        at = personas::pictures(p, &who);
        let _ = fs::create_dir_all(&at);
    }
    if !at.exists() { return no(404, "no such folder") }
    if let Some((why, ..)) = Device::here().trouble(p, "folders") { return no(409, why) }
    match open(&at.to_string_lossy()) { Ok(()) => Ok(json!({ "ok": true, "path": at.to_string_lossy() }).into()), Err(e) => no(500, format!("{}: 'xdg-open'", py::os_error(&e))) }
}

/// A page in the browser of this computer. Whether there is one: on a Linux with no screen there is nothing to open it in.
pub fn show(url: &str) -> bool {
    let screen = !cfg!(target_os = "linux") || ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    screen && open(url).is_ok()
}

/// One of a few links, by its name, never an address the page sends: whoever reaches the panel could open anything here.
pub fn open_link(body: &Value) -> Answer {
    let Some(url) = TABLES["links"][py::text_or_empty(&body["name"])].as_str() else { return no(404, "no such link") };
    if show(url) { Ok(json!({ "ok": true, "url": url }).into()) } else { no(500, "could not open the browser") }
}

// ── New versions ──

fn ignored(p: &Paths) -> String { fs::read(p.config("update_ignored.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map_or(String::new(), |v| py::text(&v["version"])) }

pub fn ignore_update(p: &Paths, logs: &Logs, body: &Value) -> Answer {
    let version = py::text_or_empty(&body["version"]).trim().to_string();
    if version.is_empty() { return no(400, "which version?") }
    if let Err(e) = write_whole(&p.config("update_ignored.json"), format!("{{\"version\": {}}}", Value::from(&*version))) { return no(500, py::os_error(&e)) }
    logs.add("system", &format!("Ignoring update {version}."), None);
    Ok(json!({ "ok": true, "ignored": version }).into())
}

/// What updating to a release would do on this device: how, with which of its files, and why not.
fn plan(release: &Value, d: &Device, current: &str) -> (&'static str, Option<(String, i64)>, String) {
    let how = d.update();
    let files = || release["assets"].as_array().into_iter().flatten();
    let (file, why) = match how {
        "git" => (None, String::new()),
        "none" => (None, format!("No build for {} is published.", d.label)),
        // It says it is older than every release, and may well be newer.
        _ if current.starts_with("0.0.0") => (None, "This is a development build. Install a release to update from it.".into()),
        _ => match d.files().into_iter().find_map(|name| files().rfind(|a| a["name"] == name)) {
            Some(a) => (Some((py::text_or_empty(&a["name"]), py::int(&a["size"]).unwrap_or(0))), String::new()),
            None => (None, format!("This release has no {} build.", d.label)),
        },
    };
    (how, file, why)
}

pub async fn update_check(p: &Paths) -> Value {
    let v = match http::ask(health::LATEST, &[("accept".into(), "application/vnd.github+json".into())], None, Duration::from_secs(10)).await {
        Ok(a) if a.status >= 300 => return json!({ "ok": false, "reason": format!("GitHub API returned {}", a.status) }),
        Ok(a) => match a.json() { Ok(v) => v, Err(e) => return json!({ "ok": false, "reason": e.why() }) },
        Err(e) => return json!({ "ok": false, "reason": e.why() }),
    };
    let (tag, now) = (py::text_or_empty(&v["tag_name"]), &**crate::VERSION);
    health::release_is(&tag).await;
    let d = Device::here();
    let (how, file, why) = plan(&v, &d, now);
    let q = p.clone();
    let left = spawn_blocking(move || ignored(&q)).await.unwrap_or_default();
    json!({
        "ok": true, "current": now, "latest": if tag.is_empty() { "unknown" } else { &tag }, "update_available": health::is_newer(&tag, now), "ignored": left == tag,
        "url": Some(py::text_or_empty(&v["html_url"])).filter(|u| !u.is_empty()).unwrap_or("https://github.com/miiazertyy/LLM-Selfbot/releases/latest".into()),
        "notes": py::cut(&py::text_or_empty(&v["body"]), 4000), "published": v.get("published_at").unwrap_or(&json!("")), "device": d.label, "method": how, "ready": how == "git" || file.is_some(), "why": why,
        "asset": file.as_ref().map(|f| &f.0), "size": file.as_ref().map_or(0, |f| f.1),
    })
}

// ── What is missing ──

/// One that only says "not found" helps nobody: each says what it is for, and what to do: a button that fetches it, where to
/// get it, or the page that puts it right.
#[derive(Default)]
struct Rows(Vec<Value>);
impl Rows {
    fn add(&mut self, id: &str, name: &str, ok: bool, detail: impl Into<String>, why: &str, (fix, act): (&str, Value)) -> &mut Value {
        self.0.push(json!({ "id": id, "name": name, "ok": ok, "detail": detail.into(), "why": why, "fix": if ok { "" } else { fix }, "action": if ok { Value::Null } else { act }, "places": [] }));
        self.0.last_mut().unwrap()
    }
}

fn there(p: Option<PathBuf>) -> (bool, String) { p.map_or((false, "not found".into()), |p| (true, p.to_string_lossy().into_owned())) }

/// What can be read off this computer's disk. A phone has none of these programs and never will: nothing to put right there.
fn programs_there(p: &Paths, cfg: &Value, rows: &mut Rows) {
    let (d, on) = (Device::here(), config::on(cfg));
    let named = |of: &[&str]| -> Vec<&str> { PLATFORMS.iter().filter(|x| of.contains(&x.id) && on.contains(&x.id)).map(|x| x.name).collect() };
    let (sites, alone): (Vec<_>, Vec<_>) = ["snapchat", "tiktok", "instagram", "x", "reddit"].into_iter().partition(|id| bridge::on_node(id));
    let (sites, alone) = (named(&sites), named(&alone));
    let on_node = named(&["snapchat", "tiktok", "instagram", "x", "reddit", "whatsapp", "minecraft", "imessage"].into_iter().filter(|id| bridge::on_node(id)).collect::<Vec<_>>());
    let whatsapp = on.contains(&"whatsapp") && bridge::on_node("whatsapp");
    let get_node = json!({ "kind": "link", "label": "Get Node.js", "url": "https://nodejs.org/en/download" });
    if !on_node.is_empty() {
        let (ok, at) = there(which("node"));
        rows.add("node", "Node.js", ok, at, &format!("{} {} on it.", health::list(&on_node), if on_node.len() == 1 { "runs" } else { "run" }), ("Install Node.js, then reopen the app so it is found on PATH. Discord works fine without it.", get_node.clone()));
        let (ok, at) = there(which("npm"));
        rows.add("npm", "npm", ok, at, "Ships with Node.js and installs the packages they need.", ("npm comes with Node.js, so installing Node fixes this too.", get_node));
    }
    let packages: Vec<&str> = sites.iter().copied().chain(whatsapp.then_some("WhatsApp")).collect();
    if let [first, ..] = packages[..] {
        let (ok, web) = (programs::packages(p).is_some(), online::set(cfg));
        // The web a persona looks things up on is looked at with them too.
        let uses: Vec<&str> = sites.iter().copied().chain((!sites.is_empty() && (web.enabled || web.links || web.free_time)).then_some("browsing the web")).collect();
        let mut why = if sites.is_empty() { String::new() } else { format!("Puppeteer and its stealth plugins, for {}. Uses the browser you have, or downloads one.", health::list(&uses)) };
        if whatsapp { why = if why.is_empty() { "Baileys, which is how WhatsApp is spoken to.".into() } else { format!("{why} Baileys too, which is how WhatsApp is spoken to.") } }
        rows.add("snap", &if packages.len() == 1 { format!("{first} packages") } else { "Browser packages".into() }, ok, if ok { "installed" } else { "not installed" }, &why, (&format!("Install them from Settings, under {first}. Skip this if you only use Discord."),
            json!({ "kind": "goto", "label": format!("Open {first} setup"), "route": "settings", "section": format!("{first} setup") })));
    }
    if !alone.is_empty() {
        let (ok, at) = there(programs::installed_browser().map(|b| b.1));
        rows.add("browser", "Chrome or Edge", ok, at, &format!("{} {} in a window of its own.", health::list(&alone), if alone.len() == 1 { "runs" } else { "run" }), ("Install Chrome or Edge, then start the account again.", json!({ "kind": "link", "label": "Get Chrome", "url": "https://www.google.com/chrome/" })));
    }
    let windows = d.family == "windows";
    // One click is a build for Windows; anywhere else the system itself has it.
    let fetch = |what: &str| if windows { json!({ "kind": "install", "label": format!("Install {what}"), "target": what }) } else { Value::Null };
    let by_hand = |what: &str| format!("Install it with {}, then reopen the app.", d.get(what));
    let (ok, at) = there(health::program(p, "ffmpeg"));
    rows.add("ffmpeg", "ffmpeg", ok, at, "Encodes voice messages. Everything else works without it.", (&if windows { "One click downloads a copy into the app data folder. Nothing is installed system wide.".into() } else { by_hand("ffmpeg") }, fetch("ffmpeg")));
    let (ok, at) = there(health::program(p, "ffprobe"));
    rows.add("ffprobe", "ffprobe", ok, at, "Reads the length of a voice clip. Without it the length is estimated from the file header instead.", ("Comes with ffmpeg, so installing ffmpeg fixes this too.", fetch("ffmpeg")));
    let (ok, at) = there(programs::opus(p));
    rows.add("opus", "opus", ok, at, "Hears and speaks in voice channels. Live Discord calls need it; the app fetches it on its own the first time a call is answered.",
        (&if windows { "One click downloads it into the app data folder.".into() } else { by_hand(if d.family == "macos" { "opus" } else { "libopus0" }) }, fetch("opus")));
    for r in Careful::of(cfg).report(cfg) {
        let (name, ok) = (r["name"].as_str().unwrap_or(""), r["ok"] == true);
        // By its name, not by its place in the list: one that was put away stays away by it.
        let v = rows.add(&format!("stealth-{}", name.to_lowercase().replace(' ', "-")), name, ok, py::text(&r["detail"]), if ok { "" } else { r["why"].as_str().unwrap_or("") }, ("", Value::Null));
        if !ok { v["places"] = r["where"].clone() }
    }
}

fn can_write(p: &Paths) -> bool { let f = p.config(".write_test"); fs::write(&f, "ok").and_then(|_| fs::remove_file(f)).is_ok() }

/// The server on this computer that some of the jobs run on.
async fn own_server(own: &Own, k: &Known, rows: &mut Rows) {
    let set = k.local();
    let up = own.local.probe(&set.base_url, 1.5, &set.api_key).await;
    let (id, starting) = (own.local.server_for(&set.base_url), own.local.is_starting());
    let (name, word, can) = (local::servers::name(id), local::server(id).map_or("Start", |s| s.word()), local::can_start(id).await);
    let name = if name.is_empty() { "Local AI server" } else { name };
    let fix = if up.locked { "It is running, but turns requests away without its key. Put it in under This computer.".into() }
        else if can { format!("{word} it here, or leave it: with Start it with the app on, {name} is {} whenever the app opens.", if word == "Open" { "opened" } else { "started" }) }
        else { format!("Start it at {}, or move those jobs to another model under Models.", set.base_url) };
    let act = if can && !up.locked { json!({ "kind": "start_local", "label": format!("{word} {name}") }) } else { json!({ "kind": "goto", "label": "Open This computer", "route": "settings", "section": "local ai" }) };
    rows.add("brain", name, up.ok || starting, if up.ok { "running" } else if up.locked { "wants a key" } else if starting { "starting" } else { "not running" }, "The model server on this computer. Some jobs are set to run on it.", (&fix, act));
}

pub async fn doctor(app: &App, own: &Own) -> Value {
    let (p, port) = (app.paths.clone(), app.port);
    let mut rows = Rows::default();
    rows.add("web", "Web server", true, "running", "Serves this panel and talks to the running accounts.", ("", Value::Null));
    let q = p.clone();
    let (mut rows, cfg, writes) = spawn_blocking(move || {
        let cfg = config::base(&q).map(|c| (*c).clone()).unwrap_or(json!({}));
        if !Device::here().phone { programs_there(&q, &cfg, &mut rows) }
        (rows, cfg, can_write(&q))
    }).await.unwrap_or_default();
    let listening = timeout(Duration::from_secs(2), TcpStream::connect(("127.0.0.1", port))).await.unwrap_or_else(|_| Err(io::Error::other("timed out")));
    rows.add("port", &format!("Port {port}"), listening.is_ok(), listening.map_or_else(|e| py::os_error(&e), |_| "listening".into()), "The port this panel is served on.",
        ("Another program is likely using it. Pick a different port in Settings, then restart the app.", json!({ "kind": "goto", "label": "Change the port", "route": "settings", "section": "Services" })));
    rows.add("data", "Data folder writable", writes, p.data.to_string_lossy(), "Holds your config, keys, database and pictures.", ("Nothing can be saved. Give your user write access to that folder, or move the app out of a protected location like Program Files.",
        json!({ "kind": "open", "label": "Open the folder", "target": "data" })));
    let built = crate::ui::is_built();
    rows.add("webui", "Panel files", built, if built { "bundled" } else { "missing" }, "The panel you are looking at right now.", ("Running from source? Build it with npm run build inside webui.", Value::Null));
    let k = Known::of(std::sync::Arc::new(cfg), env::read(&p));
    let replies = k.replies();
    let here = replies.iter().any(|e| e.provider == "local") || jobs().any(|j| k.job(j).provider == "local");
    if here { own_server(own, &k, &mut rows).await }
    let with: BTreeSet<&str> = replies.iter().filter_map(|e| k.get(&e.provider)).filter(|p| !k.to_ask(p).is_empty()).map(|p| &*p.name).collect();
    const WRITES: &str = "The AI that writes the replies.";
    if with.is_empty() {
        rows.add("groq", "AI for replies", false, "none set up", &format!("{WRITES} Nothing answers without one."), ("Connect a provider under Models, Providers (Groq is free), or run a model on this machine instead.",
            json!({ "kind": "goto", "label": "Connect one", "route": "settings", "section": "providers" })));
    } else if !here || replies.iter().any(|e| e.provider != "local" && k.get(&e.provider).is_some_and(|p| !k.to_ask(p).is_empty())) {
        rows.add("groq", "AI for replies", true, with.into_iter().collect::<Vec<_>>().join(", "), WRITES, ("", Value::Null));
    }
    let v = env::read(&p);
    let token = std::iter::once("DISCORD_TOKEN".to_string()).chain((1..=20).map(|i| format!("DISCORD_TOKEN_{i}"))).any(|name| real(&v, &name).is_some());
    rows.add("token", "Discord token", token, if token { "set" } else { "not set" }, "Signs the bot in to your Discord account.", ("Add your account on the Accounts page, by pasting its token or by logging in.", json!({ "kind": "goto", "label": "Add an account", "route": "accounts" })));
    json!({ "checks": rows.0, "data_dir": p.data.to_string_lossy(), "app_dir": std::env::current_dir().unwrap_or_default().to_string_lossy(), "frozen": TOLD["frozen"] })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_code_to_scan() {
        let svg = code("http://192.168.1.20:8787");
        // Its size, and one of the three corners a camera finds it by.
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 29 29\"><path stroke=\"#101018\" d=\"M2 2.5h7"), "{svg}");
        assert_eq!(["M2 3.5h1M8 3.5h1", "M2 4.5h1M4 4.5h3M8 4.5h1", "M2 8.5h7", "M20 2.5h7", "M2 26.5h7"].map(|m| svg.contains(m)), [true; 5]);
    }
    #[test]
    fn which_file_of_a_release() {
        let release = json!({ "assets": [{ "name": "selfbot-linux-x86_64", "size": 5 }, { "name": "LLMSelfbot-linux-x86_64", "size": 7 }] });
        // Of a source checkout there is no file to take: the updater scripts do it.
        assert_eq!(plan(&release, &Device::here(), "1.0"), ("git", None, String::new()));
    }
}
