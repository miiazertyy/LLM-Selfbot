//! What is stopping the bot from working (app/web/routes/health_routes.py), and remembering when a provider says no
//! (app/utils/apihealth.py). A limit is the likeliest reason for the bot to go quiet, so each refusal is said in words, in the
//! log and on the page. In memory only: one from yesterday means nothing today.
use crate::{accounts::{self, real}, ai::Fail, clock, config, env, http, local::{self, Here, machine::{self, which}}, logs::Logs, models::{self, Listed}, paths::Paths, providers::{Entry, Known, can, jobs}, py, web::{App, Own}, workers::Workers};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::{HashMap, VecDeque}, env::current_dir, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};
use tokio::{sync::Mutex as Turn, task::spawn_blocking};

const KEEP: usize = 40;
static LIMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([A-Z]{3,6})\).{0,40}?Limit\s+([\d,]*\d).{0,20}?Requested\s+([\d,]*\d)").unwrap());

struct Event { kind: &'static str, by: String, model: String, message: String, raw: String, at: f64 }
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

pub fn words(kind: &str, by: &str, fail: &Fail) -> String {
    let text = fail.to_string().split_whitespace().collect::<Vec<_>>().join(" ");
    let low = text.to_lowercase();
    if kind == "rate_limit" {
        if let Some(m) = LIMIT.captures(&text) {
            let what = match &m[1] { "OTPM" => "output tokens per minute", "ITPM" => "input tokens per minute", "TPM" => "tokens per minute", "RPM" => "requests per minute", "TPD" => "tokens per day", "RPD" => "requests per day", x => x };
            return format!("{by} allows {} {what} on this plan and the request needed {}.", &m[2], &m[3]);
        }
        if low.contains("quota") || low.contains("credit") { return format!("The {by} account is out of quota.") }
    }
    if matches!(fail, Fail::Refused { status: 401, .. }) { return format!("{by} rejected the API key.") }
    text.chars().take(240).collect()
}

pub fn record(logs: &Logs, kind: &'static str, by: &str, fail: &Fail, model: &str) {
    let message = words(kind, by, fail);
    let (limited, now) = (kind == "rate_limit", clock::now());
    let mut all = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    // One that keeps on failing the same way is said once a minute.
    if !all.iter().any(|e| e.at > now - 60.0 && e.message == message && e.model == model) { logs.add("ai", &format!("{}: {message} [{model}]", if limited { "Rate limited" } else { "AI error" }), Some(if limited { "warn" } else { "error" })) }
    if all.len() == KEEP { all.pop_front(); }
    all.push_back(Event { kind, by: by.into(), model: model.into(), message, raw: fail.to_string().chars().take(600).collect(), at: now });
}

/// The ones new enough to still be true, oldest first.
pub fn recent(within: f64) -> Vec<Value> {
    let since = clock::now() - within;
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|e| e.at >= since).map(|e| json!({ "kind": e.kind, "by": e.by, "model": e.model, "message": e.message, "raw": e.raw, "ts": e.at })).collect()
}

/// One the Python half was given, which is in the log already. Only its pages that make pictures of words ask anyone, and that is Groq.
pub fn heard(v: &Value) {
    let text = |k: &str| py::text_or_empty(&v[k]);
    let mut all = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() == KEEP { all.pop_front(); }
    all.push_back(Event { kind: if v["kind"] == "rate_limit" { "rate_limit" } else { "error" }, by: "Groq".into(), model: text("model"), message: text("message"), raw: text("raw"), at: v["ts"].as_f64().unwrap_or_else(clock::now) });
}

// ── What is stopping the bot from working ──

/// Each problem names the page that puts it right, which gets a dot, and the spot on it, which is a link. `error` stops the bot
/// working, `warn` makes it worse, `info` is only worth knowing.
#[derive(Default)]
struct Wrong(Vec<Value>);
impl Wrong {
    fn add(&mut self, page: &str, level: &str, title: impl Into<String>, detail: impl Into<String>, spot: &str, section: &str) -> &mut Value {
        self.0.push(json!({ "route": page, "level": level, "title": title.into(), "detail": detail.into(), "where": spot, "section": section }));
        self.0.last_mut().unwrap()
    }
}

/// "a, b and c".
fn list(all: &[&str]) -> String { match all { [] => String::new(), [one] => (*one).into(), [first @ .., last] => format!("{} and {last}", first.join(", ")) } }

/// The programs it looks for, as the Python half does (scripts/shared_tables.py).
static PROGRAMS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("programs.json")).expect("programs.json"));

/// A program of the app's own in the data folder, else the computer's.
pub(crate) fn program(p: &Paths, name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut own = vec![p.data.join("bin").join(&file)];
    if let Ok(here) = current_dir() { own.push(here.join("resources").join("bin").join(&file)) }
    own.into_iter().find(|f| f.is_file()).or_else(|| which(name))
}

/// A browser this computer already has: about 400 MB less to fetch, and what a person really uses.
pub(crate) fn installed_browser() -> Option<PathBuf> {
    let set = std::env::var("PUPPETEER_EXECUTABLE_PATH").ok().map(|v| PathBuf::from(v.trim())).filter(|f| f.is_file());
    let system = if crate::local::machine::made_up() { "" } else if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "" };
    let own = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let named = |v: &'static Value| v.as_array().into_iter().flatten().filter_map(|r| r[1].as_str());
    set.or_else(|| named(&PROGRAMS["browsers"][system]).map(|f| PathBuf::from(f.replace("%LOCALAPPDATA%", &own))).find(|f| f.is_file()))
        .or_else(|| named(&PROGRAMS["on_path"]).find_map(which))
}

/// Where the browser is, and when that was found out: Puppeteer takes Node over four seconds to say it.
static BROWSER: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
/// The Python half looked again, after fetching one.
pub fn browser_is(there: bool) { *BROWSER.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), there)) }

async fn has_browser(node: &Path, packages: &Path) -> bool {
    if let Some((_, there)) = BROWSER.lock().unwrap_or_else(|e| e.into_inner()).filter(|(at, _)| at.elapsed().as_secs() < 900) { return there }
    let there = spawn_blocking(|| installed_browser().is_some()).await.unwrap_or(false) || {
        let ask = PROGRAMS["puppeteer"][0].as_str().unwrap_or_default();
        machine::run(machine::quiet(node).args(["-e", ask]).current_dir(packages), Duration::from_secs(45)).await.is_ok_and(|s| { let at = s.out.trim(); !at.is_empty() && Path::new(at).is_file() })
    };
    browser_is(there);
    there
}

fn parts(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("");
    let mut n: Vec<u64> = v.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).take(4).collect();
    n.resize(4, 0);
    n
}
/// "v1.6.0" and "1.6" are the same release, and so is a beta of it: close enough that being told would be noise.
pub fn is_newer(a: &str, b: &str) -> bool { parts(a) > parts(b) }

/// The release after this one. Asked once an hour; being offline is no problem worth telling.
async fn newer() -> Option<String> {
    static LAST: Turn<Option<(Instant, Option<String>)>> = Turn::const_new(None);
    let mut last = LAST.lock().await;
    if let Some((_, tag)) = last.as_ref().filter(|(at, _)| at.elapsed().as_secs() < 3600) { return tag.clone() }
    let got = http::ask("https://api.github.com/repos/miiazertyy/LLM-Selfbot/releases/latest", &[], None, Duration::from_secs(6)).await;
    let tag = got.ok().filter(|a| a.status == 200).and_then(|a| a.json().ok()).map(|v| py::text_or_empty(&v["tag_name"])).filter(|t| is_newer(t, &crate::VERSION));
    *last = Some((Instant::now(), tag.clone()));
    tag
}

/// All that a disk or a list in memory says, read in one go.
struct Seen { k: Known, off: Vec<&'static str>, count: HashMap<&'static str, u32>, by_mac: bool, children: Vec<Value>, limited: bool, nobody: bool, node: Option<PathBuf>, packages: Option<PathBuf>, mindcraft: bool, ffmpeg: bool, opus: bool, token: bool, owner: bool, left_alone: String }

/// Whether a line of the log is about a rate limit. 429 counts by itself: a person's id or an account's process number can
/// have it in it too.
fn rate_limit(line: &str) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    ["rate_limit_exceeded", "RateLimitError", "rate limited", "RATE LIMITED", "tokens per minute"].iter().any(|m| line.contains(m))
        || line.match_indices("429").any(|(i, _)| !digit(line[..i].chars().next_back()) && !digit(line[i + 3..].chars().next()) && !line[..i].ends_with("pid "))
}

fn seen(p: &Paths, w: &Workers, logs: &Logs) -> Result<Seen, String> {
    let k = Known::read(p).map_err(|e| py::text_or_empty(&e.1["detail"]))?;
    let (off, v) = (config::socials_off(p), env::read(p));
    let count: HashMap<_, _> = accounts::all(p).into_iter().map(|(p, n)| (p.id, if off.contains(&p.id) { 0 } else { n })).collect();
    // The accounts are programs of their own: what they are refused is only heard of in what they print.
    let (mut lines, since) = (300, clock::now() - 300.0);
    let mut limited = false;
    logs.back(|l| {
        lines -= 1;
        limited = l.ts >= since && rate_limit(&l.text);
        lines > 0 && !limited && l.ts >= since
    });
    let snap = p.data.join("snapchat");
    let source = current_dir().unwrap_or_default().join("app").join("platforms").join("snapchat");
    let mc = p.data.join("mindcraft");
    Ok(Seen {
        by_mac: (1..=count.get("imessage").copied().unwrap_or(0)).any(|i| !v.get(&format!("IMESSAGE_SERVER_{i}")).is_some_and(|s| s.trim().eq_ignore_ascii_case("phone"))),
        children: w.status().as_array().cloned().unwrap_or_default(),
        nobody: py::read(&p.config("instructions.txt")).is_none_or(|t| t.trim().is_empty()),
        node: program(p, "node"), ffmpeg: program(p, "ffmpeg").is_some(), opus: p.data.join("bin").join("opus.dll").is_file(),
        packages: [snap, source].into_iter().find(|d| d.join("node_modules").is_dir()),
        mindcraft: mc.join("main.js").is_file() && ["mineflayer", "socket.io-client"].iter().all(|m| mc.join("node_modules").join(m).is_dir()),
        token: real(&v, "TELEGRAM_BOT_TOKEN").is_some(), owner: real(&v, "TELEGRAM_OWNER_ID").and_then(|i| i.parse::<i64>().ok()).is_some_and(|i| i != 0),
        // A release someone doesn't want to hear about.
        left_alone: py::read(&p.config("update_ignored.json")).and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| py::text_or_empty(&v["version"])).unwrap_or_default(),
        k, off, count, limited,
    })
}

/// Models Groq no longer has, or that can't do what they are set to. It retires them without a word, and every request with one
/// then fails, which looks just like a bot that is broken. A list that could not be had says nothing.
fn groq(k: &Known, l: &Listed, w: &mut Wrong) {
    let Some(who) = k.get("groq").filter(|_| !l.models.is_empty() || !l.gone.is_empty()) else { return };
    let bot = |key: &str| config::get(&k.cfg, &format!("bot.{key}")).unwrap_or(&Value::Null);
    let more = [("groq_small_model", "chat", ""), ("groq_image_model", "vision", "read images"), ("groq_whisper_model", "stt", "transcribe speech"), ("groq_tts_model", "tts", "speak out loud")];
    let all = bot("groq_models").as_array().into_iter().flatten().filter_map(Value::as_str).map(|m| ("groq_models", "chat", "", m)).chain(more.into_iter().filter_map(|(key, need, job)| Some((key, need, job, bot(key).as_str().filter(|m| !m.is_empty())?))));
    for (key, need, job, m) in all {
        let spot = format!("Groq, Models, {key}");
        let retired = l.gone.iter().any(|g| g == m);
        if !retired && l.models.iter().any(|x| x.id == m) {
            if can(who, m).iter().any(|c| c == need) { continue }
            w.add("settings", "warn", format!("{m} cannot {}", if job.is_empty() { "write replies" } else { job }), "It is a real model, but not the sort this setting needs, so every request using it fails. The picker only lists models that can do the job.", &spot, "Groq models");
            continue;
        }
        w.add("settings", "warn", format!("{m} is not available"), format!("{} Requests using it will fail. Pick another from the list.", if retired { "Groq has retired this model." } else { "Groq does not offer this model on your account." }), &spot, "Groq models");
    }
}

/// The jobs of a model by what a person calls them: for a server that is down, and for a model it hasn't got.
const JOBS: [(&str, &str, &str); 4] = [("small", "background work", "background work"), ("vision", "pictures", "reading pictures"), ("stt", "voice messages", "hearing voice messages"), ("tts", "speaking", "speaking")];

/// Who writes replies. Any provider in the list is a whole answer to that, so what matters is whether the ones in it work.
async fn brain(k: &Known, h: &Arc<Here>) -> Wrong {
    let mut w = Wrong::default();
    let chain = k.replies();
    let usable = |e: &Entry| k.get(&e.provider).is_some_and(|p| if p.id == "local" { !k.base_url(p).is_empty() } else { !k.keys(p).is_empty() });
    let ready: Vec<&Entry> = chain.iter().filter(|e| usable(e)).collect();
    if ready.is_empty() {
        w.add("settings", "error", "Nothing can write replies", "No model for replies has a key or a server. Connect a provider, or pick another model, under Models.", "Models", "models");
        return w;
    }
    for e in chain.iter().filter(|e| !usable(e)) {
        let name = k.get(&e.provider).map_or("", |p| &p.name);
        w.add("settings", "warn", format!("{name} is in the reply list but not connected"), format!("It has no key, so {} is skipped and the next model writes instead. Add the key under Providers, or take it out of the list.", e.model), "Models, Providers", "providers");
    }
    let plan: HashMap<&str, Entry> = jobs().map(|j| (j.as_str(), k.job(j))).collect();
    let here = |e: &&Entry| e.provider == "local";
    let mut models: Vec<&str> = chain.iter().filter(here).chain(jobs().map(|j| &plan[j.as_str()]).filter(here)).map(|e| &*e.model).collect();
    if !models.is_empty() { this_computer(k, h, &chain, &plan, &mut models, if ready.iter().all(|e| e.provider == "local") { "error" } else { "warn" }, &mut w).await }
    if k.get("groq").is_some_and(|p| k.keys(p).is_empty()) {
        let off: Vec<&str> = JOBS[1..].iter().filter(|(j, ..)| plan.get(j).is_some_and(|e| e.provider == "groq")).map(|j| j.2).collect();
        if let [first, ..] = off[..] {
            w.add("settings", "info", if off.len() == 1 { format!("{} is off", py::big_first(first)) } else { "Some things need a Groq key".into() }, format!("With no Groq key, {} cannot happen until another provider is picked for it under Models.", off.join(" and ")), "Models", "models");
        }
    }
    w
}

async fn this_computer(k: &Known, h: &Arc<Here>, chain: &[Entry], plan: &HashMap<&str, Entry>, models: &mut Vec<&str>, level: &str, w: &mut Wrong) {
    const SPOT: &str = "Models, This computer";
    let set = k.local();
    let (base, got) = (&set.base_url, h.probe(&set.base_url, 2.0, &set.api_key).await);
    let name = h.called(base);
    // Which jobs run on it, in words.
    let used = |with: &dyn Fn(&Entry) -> bool, long: bool| -> Vec<&str> {
        let replies = chain.iter().any(|e| e.provider == "local" && with(e)).then_some("replies");
        replies.into_iter().chain(JOBS.iter().filter(|(j, ..)| plan.get(j).is_some_and(|e| e.provider == "local" && with(e))).map(|j| if long { j.2 } else { j.1 })).collect()
    };
    // The app is bringing it up right now: saying it is down would be wrong in a second.
    if !got.ok && h.is_starting() { return }
    if got.locked {
        // Running, and turning every request away: that reads as "down" everywhere else.
        w.add("settings", level, format!("{} wants an API key", if name.is_empty() { "The local AI server" } else { name }), "It is running, but the key set under This computer is not the one it wants, so it turns every request away. Put its key in there.", SPOT, "local ai");
        return;
    }
    if !got.ok {
        let (jobs, id) = (used(&|_| true, false), h.server_for(base));
        let one = jobs.len() == 1;
        let at = local::root(base).split_once("://").map_or(local::root(base), |(_, r)| r);
        let then = if level == "error" { format!("Start {} and this clears by itself, or move {} to another model under Models.", if name.is_empty() { "it" } else { name }, if one { "it" } else { "them" }) } else { "Until it is back, the next model in line does the work.".into() };
        let v = w.add("settings", level, if name.is_empty() { "The local AI server is not answering".into() } else { format!("{name} is not running") }, format!("{} {} set to run on it, at {at}. {then}", py::big_first(&list(&jobs)), if one { "is" } else { "are" }), SPOT, "local ai");
        if local::can_start(id).await { v["fix"] = json!({ "label": format!("{} {name}", local::server(id).map_or("Start", |s| s.word())), "call": "local_start" }) }
        return;
    }
    models.sort();
    models.dedup();
    let (there, missing): (Vec<&str>, Vec<&str>) = models.iter().partition(|m| got.models.iter().any(|x| x == **m));
    if !missing.is_empty() {
        // A model taken off this computer stayed in Reading pictures, and could only be dug out by hand: hence the button.
        let uses = used(&|e| missing.contains(&&*e.model), true);
        let what = if uses.is_empty() { "a job".into() } else { list(&uses) };
        let (one, it) = (missing.len() == 1, if missing.len() == 1 { "it" } else { "them" });
        w.add("settings", level, if one { format!("{} is not on that server", missing[0]) } else { "Some local models are not on that server".into() },
            format!("{} {} {it}, but this computer does not have {it}, so every request using {it} fails. Download {it} again, or stop using {it}.", py::big_first(&what), if uses.len() <= 1 { "uses" } else { "use" }), SPOT, "local ai")["fix"] = json!({ "label": format!("Stop using {it}"), "call": "local_forget", "models": missing });
    }
    // There, but bigger than the memory: it runs from the disk, and whoever asked has given up before it answers.
    for m in there {
        let Some(big) = h.too_big(m, base).await else { continue };
        w.add("settings", level, format!("{m} is too big for this computer"), format!("It needs about {} of memory and this computer can give a model about {}, so it runs from the disk and a reply takes minutes. A smaller one answers in seconds: This computer offers one when it can find it.", machine::gb(big.need), machine::gb(big.room)), SPOT, "local ai");
    }
}

async fn look(app: &App, own: &Own) -> Value {
    let (p, workers, logs) = (app.paths.clone(), own.workers.clone(), own.logs.clone());
    let mut w = Wrong::default();
    match spawn_blocking(move || seen(&p, &workers, &logs)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Err(e) => { w.add("settings", "error", "config.yaml could not be read", e, "", ""); }
        Ok(s) => all(app, own, &s, &mut w).await,
    }
    let mut pages = serde_json::Map::new();
    for i in &w.0 { let page = i["route"].as_str().unwrap_or_default(); if pages.get(page).is_none_or(|l| l != "error") { pages.insert(page.into(), i["level"].clone()); } }
    let of = |level: &str| w.0.iter().filter(|i| i["level"] == level).count();
    let (errors, warnings) = (of("error"), of("warn"));
    json!({ "issues": w.0, "routes": pages, "errors": errors, "warnings": warnings })
}

async fn all(app: &App, own: &Own, s: &Seen, w: &mut Wrong) {
    let count = |id: &str| s.count.get(id).copied().unwrap_or(0);
    let snap = count("snapchat") > 0;
    // The rest drive the same browser with the same packages: said once, and not when Snapchat says it already.
    let browser = ["tiktok", "instagram", "x", "reddit"].into_iter().find(|id| !snap && count(id) > 0).and_then(accounts::platform);
    let who = s.k.get("groq");
    let (newer, listed, brain, chrome) = tokio::join!(newer(),
        async { match who { Some(g) => models::list(&app.paths, &s.k, g, false).await, None => Listed::default() } },
        brain(&s.k, &own.local),
        async { match (&s.node, &s.packages) { (Some(n), Some(d)) if snap || browser.is_some() => has_browser(n, d).await, _ => true } });

    // ── What the providers have been saying ──
    let said = recent(300.0);
    if let Some(last) = said.last() {
        let (message, times) = (py::text_or_empty(&last["message"]), said.len());
        if last["kind"] == "rate_limit" { w.add("logs", "warn", format!("{} is rate limiting the bot", py::text_or_empty(&last["by"])), message + &if times > 1 { format!(" Seen {times} times in the last few minutes.") } else { String::new() }, "the ai source in the log", "") }
        else { w.add("logs", "error", "The AI provider returned an error", message, "the ai source in the log", "") };
    } else if s.limited {
        w.add("logs", "warn", "Groq is rate limiting an account", "An account reported a rate limit in the last few minutes. The free tier caps tokens per minute, so replies are being delayed or dropped until it clears.", "the log below", "");
    }
    if let Some(tag) = newer.filter(|t| *t != s.left_alone) {
        w.add("system", "info", format!("Version {tag} is available"), format!("You are running {}. Update from the System page, or ignore this release and you will not be told about it again.", *crate::VERSION), "the Updates card", "");
    }
    groq(&s.k, &listed, w);
    w.0.extend(brain.0);

    // ── Accounts ──
    if s.count.values().all(|n| *n == 0) { w.add("accounts", "error", "No accounts configured", "Nothing can run until one is configured.", "Add Discord account", ""); }
    for c in s.children.iter().filter(|c| c["account"].is_null() || c["role"].as_str().is_none_or(|r| !s.off.contains(&r))) {
        let (label, times, spot) = (py::text_or_empty(&c["label"]), c["restarts"].as_i64().unwrap_or(0), format!("Logs → filter by {}", py::text_or_empty(&c["id"])));
        if c["state"] == "crashing" { w.add("accounts", "error", format!("{label} keeps crashing"), format!("It has restarted {times} time(s)."), &spot, ""); }
        else if times >= 3 { w.add("accounts", "warn", format!("{label} has restarted {times} times"), "Something is making it exit.", &spot, ""); }
    }

    // ── What the platforms run on ──
    let mut missing = |title: &str, detail: &str, spot: &str, section: &str| { w.add("settings", "error", title, detail, spot, section); };
    const NODE: &str = "Node.js is not installed";
    if let Some(on) = browser {
        let (name, section) = (on.name, format!("{} setup", on.name));
        if s.node.is_none() { missing(NODE, &format!("{name} drives a real browser through Node. Install it from nodejs.org first."), &format!("{name}, Install, Node.js"), &section) }
        else if s.packages.is_none() { missing("The browser packages are not installed", &format!("{name} needs them before it can run."), &format!("{name}, Install"), &section) }
        else if !chrome { missing("The browser is missing", "Its download did not finish. Repairing fetches it again.", &format!("{name}, Install, Repair install"), &section) }
    }
    if count("minecraft") > 0 {
        if s.node.is_none() { missing(NODE, "Minecraft plays through mindcraft, which runs on Node. Install version 22 or newer from nodejs.org.", "Minecraft, Install", "Minecraft setup") }
        else if !s.mindcraft { missing("Minecraft support is not installed", "Its accounts cannot join a world until it is.", "Minecraft, Install", "Minecraft setup") }
    }
    // Only the ones through a Mac: an iPhone's has no program of its own.
    if s.by_mac && s.node.is_none() { missing(NODE, "iMessage reads and sends through Node. Install version 22 or newer from nodejs.org.", "nodejs.org", "iMessage setup") }
    if snap {
        if s.node.is_none() { missing(NODE, "Snapchat drives a real browser through Node. Install it from nodejs.org first.", "Snapchat, Install, Node.js", "Snapchat setup") }
        else if s.packages.is_none() { missing("Snapchat packages are not installed", "The Node packages have not been installed yet.", "Snapchat, Install", "Snapchat setup") }
        else if !chrome { missing("Snapchat's Chrome is missing", "The browser download did not finish. Repairing clears the partial download and fetches it again.", "Snapchat, Install, Repair install", "Snapchat setup") }
    }

    // ── The rest ──
    let set = |key: &str| config::get(&s.k.cfg, key);
    if s.token != s.owner && set("services.telegram.enabled").is_none_or(py::truthy) {
        let (has, not) = if s.token { ("TELEGRAM_BOT_TOKEN", "TELEGRAM_OWNER_ID") } else { ("TELEGRAM_OWNER_ID", "TELEGRAM_BOT_TOKEN") };
        w.add("settings", "warn", "Telegram is half configured", format!("{has} is set but {not} is not, so the control bot will not start."), &format!("App, Telegram, {not}"), "telegram bot");
    }
    if s.nobody { w.add("persona", "warn", "No persona instructions", "The bot has no character to play.", "the instructions editor", ""); }
    if !s.ffmpeg { w.add("system", "warn", "ffmpeg not found", "Voice messages fall back to a lower-quality path.", "Dependency doctor → ffmpeg", ""); }
    if !s.opus && set("bot.calls.vc").is_some_and(py::truthy) { w.add("system", "warn", "opus library not found", "Voice channels (Discord) need it to hear and be heard. It downloads itself on first use.", "Dependency doctor → opus", ""); }
}

/// The last answer, and when that was. Looking takes a few questions over the network, so the page gets what is known and the
/// next look goes on behind it.
#[derive(Default)]
pub struct Last { got: Mutex<Option<(Instant, Value)>>, turn: Arc<Turn<()>> }
impl Last {
    fn held(&self) -> Option<(Instant, Value)> { self.got.lock().unwrap_or_else(|e| e.into_inner()).clone() }
    async fn again(&self, app: &App, own: &Own) -> Value {
        let v = look(app, own).await;
        *self.got.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), v.clone()));
        v
    }
}

/// `now`: worked out for this question, for whoever just changed something.
pub async fn page(app: &Arc<App>, now: bool) -> Value {
    let Some(own) = &app.own else { return Value::Null };
    if now { return own.health.again(app, own).await }
    let Some((at, v)) = own.health.held() else {
        // Several pages open at once wait for the same look.
        let _turn = own.health.turn.lock().await;
        return match own.health.held() { Some((_, v)) => v, None => own.health.again(app, own).await }
    };
    if at.elapsed().as_secs() >= 12 && let Ok(turn) = own.health.turn.clone().try_lock_owned() {
        let app = app.clone();
        tokio::spawn(async move { if let Some(own) = &app.own { own.health.again(&app, own).await; } drop(turn) });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rate_limit_in_the_log() {
        for l in ["Error code: 429 - {'error': {}}", "HTTP 429", "429", "Groq said RateLimitError", "Rate limit reached on tokens per minute (TPM)"] { assert!(rate_limit(l), "{l}"); }
        for l in ["Discord #1 started (pid 429)", "Discord #1 started (pid 14293)", "a message from 123429567890123456", "port 4290", "all fine", "é429é4290"] { assert_eq!(rate_limit(l), l.starts_with('é'), "{l}"); }
    }
    #[test]
    fn newer_ones() {
        assert!(is_newer("v1.8.2", "1.8.1") && is_newer("1.9", "v1.8.9") && is_newer("v0.1", "0.0.0-dev"));
        assert!(!is_newer("v1.6.0", "1.6") && !is_newer("1.8.1-beta.2", "1.8.1") && !is_newer("", "0.0.0-dev") && !is_newer("latest", "1.0"));
    }
    #[test]
    fn listed() { assert_eq!([list(&["a"]), list(&["a", "b"]), list(&["a", "b", "c"])], ["a", "a and b", "a, b and c"]) }
    #[test]
    fn in_words() {
        let no = |status, said: &str| Fail::Refused { by: "Groq · m".into(), status, said: said.into(), raw: String::new(), wait: None };
        assert_eq!(words("rate_limit", "Groq", &no(429, "Rate limit reached on output tokens per minute (OTPM): Limit 1,000, Used 3, Requested 1751.")), "Groq allows 1,000 output tokens per minute on this plan and the request needed 1751.");
        assert_eq!(words("error", "OpenAI", &no(401, "x")), "OpenAI rejected the API key.");
        assert_eq!(words("error", "OpenAI", &no(500, "a\n b")), "Groq · m answered 500: a b");
    }
}
