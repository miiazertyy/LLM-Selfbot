//! The panel's web server: the interface and the routes that are here, and Python behind it for the rest.
use crate::{apple, accounts::{PLATFORMS, account}, adding::{self, Adding}, ai::Ai, appearance, apptools, ask::{self, Asked}, bridge, calls, cards, cast, chats::page::Page, clock, community::{self, Community}, config, control::page as control, device::{self, Device}, env, from_chats::FromChats, gallery::{self, Shown}, health, ipc, kept, keys, left, local::{self, Here, machine}, logs::Logs, looks, mailboxes, memory, models, onboard, online::Online, paths::Paths, people, practice::{self, Practice}, prefs, programs, py, proxy::{self, Backend}, reply::{self, Answer, Done, No, Part, no, not_a_flag, not_a_float, not_a_number, takes}, settings_io, signin::{self, SignIns}, slots, socials, speech, stats, summary, system, touches, telegram::signin::SigningIn, whatsapp::link::Linking, ui, usage, workers::Workers};
use axum::{Router, body::{HttpBody, to_bytes}, extract::{ConnectInfo, FromRequestParts, Request, State, ws::{Message, WebSocket, WebSocketUpgrade}}, http::{Method, StatusCode}, response::{IntoResponse, Response}, serve::ListenerExt};
use serde_json::{Value, json};
use std::{io, net::{IpAddr, SocketAddr}, sync::Arc, time::{Duration, Instant}};
use tokio::{net::TcpListener, sync::broadcast::error::RecvError, task::{JoinError, JoinSet, spawn_blocking}, time::{sleep, timeout}};

pub struct App { pub paths: Paths, pub backend: Arc<Backend>, pub port: u16, pub began: f64, pub own: Option<Own> }
/// The accounts and the log, when they are this program's to look after (link.rs).
pub struct Own { pub logs: Arc<Logs>, pub workers: Arc<Workers>, pub chats: Arc<Page>, pub ai: Arc<Ai>, pub adding: Arc<Adding>, pub from_chats: Arc<FromChats>, pub asked: Arc<Asked>, pub local: Arc<Here>, pub online: Arc<Online>, pub telegram: Arc<SigningIn>, pub whatsapp: Arc<Linking>, pub sign_ins: Arc<SignIns>, pub health: health::Last, pub practice: Arc<Practice>, pub community: Arc<Community>, pub control: Arc<control::Whose> }

/// The biggest body a route here reads: settings, never a file.
const BODY: usize = 8 << 20;
/// What is sent with nearly every question fits in this.
const SMALL: u64 = 64 << 10;

/// `ready` is called once the port is ours.
pub async fn serve(app: App, bind: IpAddr, port: u16, ready: impl FnOnce()) -> io::Result<()> {
    // After a restart the one before may need a moment to let go of it.
    let until = Instant::now() + Duration::from_secs(3);
    let l = loop {
        match TcpListener::bind((bind, port)).await {
            Ok(l) => break l,
            Err(e) if e.kind() != io::ErrorKind::AddrInUse || Instant::now() >= until => return Err(e),
            Err(_) => sleep(Duration::from_millis(100)).await,
        }
    };
    ready();
    axum::serve(l.tap_io(|s| { let _ = s.set_nodelay(true); }), router(Arc::new(app)).into_make_service_with_connect_info::<SocketAddr>()).await
}

pub fn router(app: Arc<App>) -> Router { Router::new().fallback(route).with_state(app) }

/// One question, and how its answer goes out.
struct Ask { app: Arc<App>, small: bool }

async fn route(State(app): State<Arc<App>>, ConnectInfo(from): ConnectInfo<SocketAddr>, mut r: Request) -> Response {
    // Read before anything is answered, by a route that has no use for it as well: with some of it still on its way when the
    // connection closes, Windows throws the answer away.
    if r.body().size_hint().upper().is_some_and(|n| (1..=SMALL).contains(&n)) {
        let (head, body) = r.into_parts();
        let Ok(body) = to_bytes(body, SMALL as usize).await else { return StatusCode::BAD_REQUEST.into_response() };
        r = Request::from_parts(head, body.into());
    }
    let (m, path) = (r.method().clone(), r.uri().path().to_string());
    // Its own secret is what lets one in: the panel may be open to the network.
    if let Some(token) = path.strip_prefix("/relay/imessage/").filter(|t| !t.is_empty() && !t.contains('/')) {
        if m == Method::GET { let (app, t) = (app.clone(), token.to_string()); return spawn_blocking(move || apple::tried(&app.paths, &t)).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()) }
        if m == Method::POST {
            let (head, body) = r.into_parts();
            let Ok(body) = to_bytes(body, BODY).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
            return apple::passed_on(&app.paths, token, head.uri.query().unwrap_or(""), &head.headers, &body).await
        }
    }
    let Some(api) = path.strip_prefix("/api/") else {
        if m == Method::GET || m == Method::HEAD { return ui::serve(&path, r.headers()) }
        return proxy::pass(&app.backend, from.ip(), r).await;
    };
    let parts: Vec<&str> = api.split('/').collect();
    // Writes that Python has to hear about are its own as long as it can't be told.
    let told = app.backend.can_tell();
    let (get, post) = (m == Method::GET, m == Method::POST);
    // Another website's page can make a browser ask, and not with this on it.
    let panel = r.headers().get("x-llmselfbot").is_some_and(|v| v == "1");
    // Packing is for the way to a phone: on this computer it only costs time.
    let ask = Ask { app: app.clone(), small: !from.ip().to_canonical().is_loopback() && takes(r.headers(), "gzip")};
    match parts[..] {
        ["prefs"] if get => ask.run(|a| prefs::get(&a.paths)).await,
        ["prefs"] if post => ask.body(r, |a, b| prefs::set(&a.paths, b)).await,
        ["env"] if get => ask.run(|a| env::get(&a.paths)).await,
        ["env"] if post && told => ask.body(r, |a, b| env::set(&a.paths, b)).await,
        ["env", "keys", name] if get || post && told => {
            let n = name.to_string();
            if get { ask.run(move |a| keys::list(&a.paths, &n)).await }
            else { ask.body(r, move |a, b| keys::add(&a.paths, &n, b)).await }
        }
        ["env", "keys", name, i] if told && (post || m == Method::DELETE) => {
            let Ok(i) = i.parse::<i64>() else { return reply::answer(Err(not_a_number("path", "index", i)), false) };
            let n = name.to_string();
            if post { ask.body(r, move |a, b| keys::replace(&a.paths, &n, i, b)).await } else { ask.run(move |a| keys::remove(&a.paths, &n, i)).await }
        }
        ["config"] if get => { let who = asked(&r, "persona"); ask.run(move |a| config::all(&a.paths, &who)).await }
        ["config"] if post && told => ask.body(r, |a, b| config::set_all(&a.paths, b)).await,
        ["config", "raw"] if get => ask.run(|a| config::raw(&a.paths)).await,
        ["config", "raw"] if post && told => ask.body(r, |a, b| config::set_raw(&a.paths, b)).await,
        ["config", "schema"] if get => { let who = asked(&r, "persona"); ask.run(move |a| config::schema(&a.paths, &who)).await }
        ["config", "field"] if post && told => ask.body(r, |a, b| config::set_field(&a.paths, b)).await,
        ["config", "refusal-phrase"] if post && told => ask.body(r, |a, b| config::add_refusal(&a.paths, b)).await,
        ["config", "export"] if get => match flag(&r, "personal") { Ok(all) => ask.run(move |a| settings_io::export(&a.paths, all)).await, Err(e) => reply::answer(Err(e), false) },
        ["config", "import", "preview"] if post => ask.body(r, |a, b| settings_io::preview(&a.paths, b)).await,
        ["instructions"] if get => ask.run(|a| config::instructions(&a.paths)).await,
        ["instructions"] if post && told => ask.body(r, |a, b| config::set_instructions(&a.paths, b)).await,
        ["secrets"] if get => ask.run(|a| config::secrets(&a.paths)).await,
        ["secrets"] if post => ask.body(r, |a, b| config::set_secrets(&a.paths, b)).await,
        ["socials"] if get => ask.run(|a| config::socials_answer(&a.paths)).await,
        ["appearance"] if get => ask.run(|a| appearance::get(&a.paths)).await,
        ["appearance", kind @ ("background" | "font")] if get => {
            let k = kind.to_string();
            spawn_blocking(move || appearance::file(&app.paths, &k)).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        ["appearance", kind @ ("background" | "font")] if m == Method::DELETE => { let k = kind.to_string(); ask.run(move |a| appearance::remove(&a.paths, &k)).await }
        ["appearance", kind @ ("background" | "font")] if post => match appearance::sent(r).await {
            Ok((name, data)) => { let font = kind == "font"; ask.run(move |a| if font { appearance::set_font(&a.paths, &name, data.as_deref()) } else { appearance::set_background(&a.paths, &name, data) }).await }
            Err(e) => reply::answer(Err(e), false),
        },
        ["providers"] if get => { let who = asked(&r, "persona"); ask.run(move |a| models::page(&a.paths, &who)).await }
        ["providers", "own"] if post && told => match sent(r).await { Ok(b) => ask.finish(Ok(models::save_own(&app.paths, b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["providers", "own", id] if told && m == Method::DELETE => { let id = id.to_string(); ask.run(move |a| models::remove_own(&a.paths, &id)).await }
        ["providers", id, "key"] if post && told => { let id = id.to_string(); ask.body(r, move |a, b| models::set_key(&a.paths, &id, b)).await }
        // This computer's own are further down.
        ["providers", id, "models"] if get && id != "local" => match flag(&r, "refresh") { Ok(again) => ask.finish(Ok(models::listed(&app.paths, id, again).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["providers", id, "try"] if post && id != "local" => match sent(r).await { Ok(b) => ask.finish(Ok(models::attempt(&app.paths, id, &b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["models", "plan"] if post && told => { let who = asked(&r, "persona"); ask.body(r, move |a, b| models::save_plan(&a.paths, &who, b)).await }
        ["models", "usage"] if get => match number(&r, "days", 7) { Ok(n) => ask.run(move |a| usage::summary(&a.paths, n)).await, Err(e) => reply::answer(Err(e), false) },
        ["models", "left"] if get => match flag(&r, "refresh") { Ok(again) => ask.finish(Ok(left::left(&app.paths, again).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["people", "settings"] if get => ask.run(|a| people::settings(&a.paths)).await,
        ["people", "cache"] if m == Method::DELETE => ask.run(|a| people::forget(&a.paths)).await,
        ["imessage", "relay", "status"] if get => { let port = port(&r); ask.run(move |a| apple::status(&a.paths, port)).await }
        ["imessage", "relay", n] if get => match n.parse::<i64>() {
            Ok(n) => { let (base, port) = (asked(&r, "base"), port(&r)); ask.run(move |a| apple::given(&a.paths, n, &base, port)).await }
            Err(_) => reply::answer(Err(not_a_number("path", "index", n)), false),
        },
        ["mail"] if !panel && (get || post) => reply::answer(no(403, "Only the panel itself can do that."), false),
        ["mail"] if get => ask.run(|a| mailboxes::list(&a.paths)).await,
        ["mail"] if post && told => match sent(r).await { Ok(b) => ask.finish(Ok(mailboxes::add(&app.paths, &b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["mail", n] | ["mail", n, "test"] if told && if parts.len() == 3 { post } else { m == Method::DELETE } => {
            let Ok(n) = n.parse::<i64>() else { return reply::answer(Err(not_a_number("path", "index", n)), false) };
            if !panel { return reply::answer(no(403, "Only the panel itself can do that."), false) }
            if post { ask.finish(Ok(mailboxes::test(&app.paths, n).await)).await } else { ask.run(move |a| mailboxes::remove(&a.paths, n)).await }
        }
        ["accounts", "imessage", "connection", "test"] if post => match sent(r).await { Ok(b) => ask.done(apple::connection(&app.paths, &b).await), Err(e) => reply::answer(Err(e), false) },
        ["stats", "overview"] if get => ask.run(|a| stats::overview(&a.paths)).await,
        ["stats", "leaderboard"] if get => {
            let (who, f) = (asked(&r, "target"), asked(&r, "filter"));
            // An account that runs knows of more than the ones it wrote down.
            if let Some(t) = target(&app, &who).await {
                let only = if f.is_empty() { Value::Null } else { f.as_str().into() };
                if let Some(got) = ipc::ask(&app.paths, &t, "get_leaderboard", json!({ "filter": only }), Duration::from_secs(10)).await.filter(py::truthy) { return ask.done(got) }
            }
            ask.run(move |a| stats::leaderboard(&a.paths, &f)).await
        }
        ["stats", "detail"] if get => match number(&r, "days", 30) { Ok(n) => ask.run(move |a| stats::detail(&a.paths, n)).await, Err(e) => reply::answer(Err(e), false) },
        ["accounts", "activity"] if get => match number(&r, "days", 7) { Ok(n) => ask.run(move |a| stats::activity(&a.paths, n)).await, Err(e) => reply::answer(Err(e), false) },
        _ => match &app.own { Some(own) => accounts(&app, own, ask, from.ip(), r, &parts).await, None => proxy::pass(&app.backend, from.ip(), r).await },
    }
}

/// The routes of the accounts that run, and of the log.
async fn accounts(app: &Arc<App>, own: &Own, ask: Ask, from: IpAddr, r: Request, parts: &[&str]) -> Response {
    let (get, post) = (r.method() == Method::GET, r.method() == Method::POST);
    let (w, logs) = (own.workers.clone(), own.logs.clone());
    match *parts {
        ["status"] if get => { let up = (clock::now() - app.began).round_ties_even() as u64; ask.run(move |a| cards::status(&a.paths, &w, up, a.port)).await }
        ["health"] if get => { let app = app.clone(); ask.finish(tokio::spawn(async move { Ok(health::page(&app, false).await.into()) }).await).await }
        ["health", "blocking"] if get => { let app = app.clone(); ask.finish(tokio::spawn(async move { Ok(health::page(&app, true).await.into()) }).await).await }
        ["accounts"] if get => ask.run(move |a| cards::all(&a.paths, &w, &logs)).await,
        ["accounts", "slots"] if get => ask.run(|a| slots::list(&a.paths)).await,
        ["accounts", "slots", platform] if post && app.backend.can_tell() => { let on = platform.to_string(); ask.body(r, move |a, b| slots::add(&a.paths, &on, b)).await }
        ["accounts", "slots", platform, i] if (post || r.method() == Method::DELETE) && app.backend.can_tell() => {
            let Ok(i) = i.parse::<i64>() else { return reply::answer(Err(not_a_number("path", "index", i)), false) };
            let on = platform.to_string();
            if post { ask.body(r, move |a, b| slots::change(&a.paths, &w, &on, i, b)).await } else { ask.run(move |a| slots::remove(&a.paths, &w, &on, i)).await }
        }
        ["accounts", "telegram", "sign-in", "status"] if get && app.backend.can_tell() => { let t = own.telegram.clone(); ask.run(move |a| t.how(&a.paths)).await }
        ["accounts", "telegram", "sign-in", "cancel"] if post => ask.done(own.telegram.cancel().await),
        ["accounts", "telegram", "sign-in", step @ ("start" | "code" | "password")] if post && app.backend.can_tell() => {
            let (t, app, step) = (own.telegram.clone(), app.clone(), step.to_string());
            let b = match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) };
            // Its own task: a page that goes away in between leaves nothing half done.
            ask.finish(tokio::spawn(async move { match &*step { "start" => t.start(&app.paths, &b).await, "code" => Ok(t.code(&b).await.into()), _ => Ok(t.password(&b).await.into()) } }).await).await
        }
        ["accounts", "whatsapp", "link", "status"] if get && app.backend.can_tell() && bridge::ours("whatsapp").is_some() => { let l = own.whatsapp.clone(); ask.run(move |a| l.how(&a.paths)).await }
        ["accounts", "whatsapp", "link", "cancel"] if post && bridge::ours("whatsapp").is_some() => ask.done(own.whatsapp.cancel(&app.paths).await),
        ["accounts", "whatsapp", "link", "start"] if post && app.backend.can_tell() && bridge::ours("whatsapp").is_some() => match sent(r).await { Ok(b) => ask.finish(Ok(own.whatsapp.start(&app.paths, &own.workers, &b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["accounts", on, "sign-in" | "browser-login", step @ ("start" | "status" | "cancel")] if signin::there(on) && bridge::ours(on).is_some() && app.backend.can_tell() && if step == "status" { get } else { post } => {
            let (s, app, on, step) = (own.sign_ins.clone(), app.clone(), on.to_string(), step.to_string());
            if step == "status" { return ask.run(move |a| s.how(&a.paths, &on)).await }
            let b = if step == "start" { sent(r).await.unwrap_or_default() } else { Value::Null };
            ask.finish(tokio::spawn(async move { if step == "start" { s.start(&app.paths, &w, &on, &b).await } else { s.cancel(&app.paths, &on).await } }).await).await
        }
        ["accounts", on @ ("x" | "instagram" | "reddit"), "sign-in", "code"] if post && bridge::ours(on).is_some() => match sent(r).await {
            Ok(b) => { let (app, here, on) = (app.clone(), own.sign_ins.running(on), on.to_string()); ask.finish(tokio::spawn(async move { code(&app, &on, here, &b).await }).await).await }
            Err(e) => reply::answer(Err(e), false),
        },
        ["accounts", id, kind @ ("picture" | "banner")] if get && account(id).is_some() => {
            let (app, id, kind) = (app.clone(), id.to_string(), kind.to_string());
            spawn_blocking(move || cards::file(&app.paths, &id, &kind)).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        ["accounts", id, what @ ("start" | "stop" | "restart")] if post && (account(id).is_some() || id == "telegram") => ask.done(own.act(id, what).await),
        ["personas"] if get => ask.run(|a| cast::list(&a.paths)).await,
        ["personas"] if post => ask.body(r, |a, b| cast::create(&a.paths, b)).await,
        ["personas", id] if get => { let id = id.to_string(); ask.run(move |a| cast::one(&a.paths, &id)).await }
        ["personas", id] if r.method() == Method::PATCH => { let id = id.to_string(); ask.body(r, move |a, b| cast::update(&a.paths, &id, b)).await }
        ["personas", id] if r.method() == Method::DELETE => ask.finish(Ok(cast::delete(&app.paths, &w, id).await)).await,
        ["personas", id, "assign"] if post => match sent(r).await { Ok(b) => ask.finish(Ok(cast::assign(&app.paths, &w, id, &b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["personas", id, "text"] if get => { let id = id.to_string(); ask.run(move |a| cast::text(&a.paths, &id)).await }
        ["personas", id, "text"] if post && app.backend.can_tell() => { let id = id.to_string(); ask.body(r, move |a, b| cast::set_text(&a.paths, &w, &id, b)).await }
        ["personas", id, "avatar"] if get => { let (app, id) = (app.clone(), id.to_string()); spawn_blocking(move || cast::face(&app.paths, &id)).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()) }
        ["personas", id, "avatar"] if post => ask.finish(Ok(cast::set_face(app.paths.clone(), id.to_string(), r).await)).await,
        ["personas", id, "avatar"] if r.method() == Method::DELETE => { let id = id.to_string(); ask.run(move |a| cast::remove_face(&a.paths, &id)).await }
        ["personas", id, "settings", ref key @ ..] if r.method() == Method::DELETE && !key.is_empty() && app.backend.can_tell() => {
            let (id, key) = (id.to_string(), named(&key.join("/")));
            ask.run(move |a| cast::reset(&a.paths, &id, &key)).await
        }
        // Another website's page can make a browser ask, and not with this on it.
        ["apptools", "call" | "changes" | "undo" | "ask", ..] if app.backend.can_tell() && r.headers().get("x-llmselfbot").is_none_or(|v| v != "1") => reply::answer(no(403, "Only the panel itself can do that."), false),
        ["apptools", "call"] if post && app.backend.can_tell() => ask.body(r, ask::call).await,
        ["apptools", "changes"] if get => ask.run(|a| Ok(json!({ "changes": apptools::recent(&a.paths, 40) }).into())).await,
        ["apptools", "undo"] if post && app.backend.can_tell() => ask.body(r, ask::undo).await,
        ["apptools", "ask"] if post && app.backend.can_tell() => match sent(r).await { Ok(b) => ask.finish(Ok(ask::start(app, &own.asked, &own.ai, &b))).await, Err(e) => reply::answer(Err(e), false) },
        ["apptools", "ask", id] if get => ask.finish(Ok(own.asked.how(id))).await,
        // What is asked here reads what somebody wrote: nothing but the panel gets to.
        ["from-chats", "status" | "upload" | "remove" | "write" | "create" | "reset"] if (get || post) && r.headers().get("x-llmselfbot").is_none_or(|v| v != "1") => reply::answer(no(403, "Only the panel itself can do that."), false),
        ["from-chats", "status"] if get => ask.finish(Ok(own.from_chats.clone().status().await)).await,
        ["from-chats", "upload"] if post => { let name = asked(&r, "name"); ask.finish(Ok(own.from_chats.clone().upload(name, r).await)).await }
        ["from-chats", "write"] if post => ask.finish(Ok(own.from_chats.clone().write().await)).await,
        ["from-chats", "reset"] if post => ask.finish(Ok(own.from_chats.clone().reset().await)).await,
        ["from-chats", what @ ("remove" | "create")] if post => match sent(r).await {
            Ok(b) => { let to = own.from_chats.clone(); ask.finish(Ok(if what == "remove" { to.remove(b).await } else { to.create(b).await })).await }
            Err(e) => reply::answer(Err(e), false),
        },
        ["services", id, what] if post && id != "kill_switch" => match what {
            "stop" if id == "webui" => ask.done(json!({ "ok": false, "reason": "cannot stop the server you are connected to" })),
            "start" | "stop" | "restart" => ask.done(own.act(id, what).await),
            _ => reply::answer(no(400, format!("unknown action {what}")), false),
        },
        // Pressed in a hurry: every account at once.
        ["services", "kill_switch", _] if post => {
            let mut each = JoinSet::new();
            for t in targets(app).await { let app = app.clone(); each.spawn(async move { ipc::ask(&app.paths, &t, "pause", json!({}), Duration::from_secs(5)).await }); }
            ask.done(json!({ "ok": true, "results": each.join_all().await.into_iter().flatten().filter(Value::is_object).collect::<Vec<_>>() }))
        }
        ["accounts", id, what @ ("pause" | "wipe" | "reload")] if post && account(id).is_some() => {
            let Some(t) = target(app, id).await else { return reply::answer(no(404, "unknown account"), false) };
            ask.done(told(ipc::ask(&app.paths, &t, what, json!({}), Duration::from_secs(15)).await))
        }
        ["accounts", id, "details"] if get && account(id).is_some() => {
            let Some(t) = target(app, id).await else { return reply::answer(no(404, "unknown account"), false) };
            ask.done(match ipc::ask(&app.paths, &t, "get_status", json!({}), Duration::from_secs(8)).await {
                Some(Value::Object(m)) => { let mut all = json!({ "live": true }); for (k, v) in m { all[k] = v } all }
                _ => json!({ "live": false, "reason": "the account is not running" }),
            })
        }
        ["accounts", id, "mood"] if post && account(id).is_some() => {
            let mood = match sent(r).await { Ok(b) => py::text_or_empty(&b["mood"]).trim().to_string(), Err(e) => return reply::answer(Err(e), false) };
            if mood.is_empty() { return reply::answer(no(400, "mood required"), false) }
            let Some(t) = target(app, id).await else { return reply::answer(no(404, "unknown account"), false) };
            ask.done(told(ipc::ask(&app.paths, &t, "mood_set", json!({ "mood": mood }), Duration::from_secs(8)).await))
        }
        ["command"] if post => match sent(r).await { Ok(b) => ask.finish(Ok(command(app, &b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["system", ref what @ ..] if device::known() => system_page(app, own, ask, from, r, what).await,
        ["snapchat", "status"] if get => ask.done(programs::socials_status(&app.paths).await),
        ["snapchat", "install"] if post => ask.finish(Ok(programs::install_packages(app.paths.clone(), logs))).await,
        ["calls", "speaker-voices"] if get => match calls::who(&own.ai, &asked(&r, "persona")).await {
            Ok((_, k)) => ask.done(speech::voices(&k, &asked(&r, "provider"), &asked(&r, "model")).await),
            Err(e) => reply::answer(Err(e), false),
        },
        ["calls", what @ ("preview" | "speed")] if post => {
            let (head, body) = r.into_parts();
            let Ok(raw) = to_bytes(body, BODY).await else { return reply::answer(no(413, "That is too big."), false) };
            let b = match sent(Request::new(raw.clone().into())).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) };
            let (id, k) = match calls::who(&own.ai, &py::text_or_empty(&b["persona"])).await { Ok(x) => x, Err(e) => return reply::answer(Err(e), false) };
            let there = if what == "speed" { calls::times_there(&k, &b) } else { calls::hears_there(&k, &b) };
            if there { return proxy::pass(&app.backend, from, Request::from_parts(head, raw.into())).await }
            if what == "speed" { return ask.done(calls::speed(&own.ai, &id, &k, &b).await) }
            calls::preview(&own.ai, &id, &k, &b).await.unwrap_or_else(|e| reply::answer(Err(e), false))
        }
        // Its files are let go of first: Windows deletes nothing that is in use.
        ["calls", "local", "remove"] if post => { onboard::let_go().await; proxy::pass(&app.backend, from, r).await }
        ["providers", "local", "models"] if get => match flag(&r, "refresh") { Ok(again) => ask.finish(Ok(own.local.listed(again).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["providers", "local", "try"] if post => match sent(r).await { Ok(b) => ask.finish(Ok(own.local.attempt(&b).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["local", "import"] if post && app.backend.can_tell() => {
            let name = asked(&r, "name");
            let (head, body) = r.into_parts();
            ask.finish(Ok(own.local.clone().import(name, &head.headers, body).await)).await
        }
        ["local", "hf", "picture"] if get => { let who = asked(&r, "author"); local::picture(own.local.clone(), who).await },
        ["local", ref what @ ..] if app.backend.can_tell() && (get || post) && local::has(post, what) => {
            let query = r.uri().query().unwrap_or("").to_string();
            let body = if post { match sent(r).await { Ok(b) => b, Err(_) if local::bare(what) => json!({}), Err(e) => return reply::answer(Err(e), false) } } else { json!({}) };
            let what: Vec<String> = what.iter().map(|s| s.to_string()).collect();
            // On its own, so that one begun goes to its end when the page that asked goes away: half a restart is no server at all.
            let got = tokio::spawn(local::route(own.local.clone(), what, local::Asked { body, query })).await;
            ask.finish(got).await
        }
        ["pictures"] if get => { let who = asked(&r, "persona"); ask.run(move |a| gallery::list(&a.paths, &gallery::whose(&a.paths, &who)?)).await }
        // Spawned, as below: a page that is closed in the middle of it leaves nothing half done.
        ["pictures"] if post => { let (who, got) = (asked(&r, "persona"), adding::receive(&app.paths, r).await); ask.finish(tokio::spawn(own.adding.clone().add(who, got)).await).await }
        ["pictures", "status"] if get => { let (who, on) = (asked(&r, "persona"), own.adding.clone()); ask.run(move |a| gallery::whose(&a.paths, &who).map(|_| on.status().into())).await }
        ["pictures", "describe-missing"] if post => { let who = asked(&r, "persona"); let b = sent(r).await.unwrap_or_default(); ask.finish(Ok(own.adding.clone().missing(who, py::truthy(&b["long"])).await)).await }
        ["pictures", "auto-look"] if post => ask.finish(Ok(own.adding.clone().dress_all(asked(&r, "persona")).await)).await,
        ["pictures", name, "analyse"] if post => { let (who, name, id) = (asked(&r, "persona"), named(name), asked(&r, "id")); ask.finish(tokio::spawn(own.adding.clone().again(who, name, id)).await).await }
        ["pictures", "id", id] if get => gallery::show(app.paths.clone(), asked(&r, "persona"), named(id), Shown::Whole, Part::of(r.headers())).await,
        ["pictures", "id", id, "poster"] if get => gallery::show(app.paths.clone(), asked(&r, "persona"), named(id), Shown::Still, Part::of(r.headers())).await,
        ["pictures", "id", id, "thumb"] if get => match number(&r, "w", 160) { Ok(w) => gallery::show(app.paths.clone(), asked(&r, "persona"), named(id), Shown::Small(w), Part::of(r.headers())).await, Err(e) => reply::answer(Err(e), false) },
        ["pictures", "delete"] if post => { let who = asked(&r, "persona"); ask.body(r, move |a, b| gallery::delete_many(&a.paths, &logs, &gallery::whose(&a.paths, &who)?, b)).await }
        ["pictures", name, "desc"] if post => { let (who, name) = (asked(&r, "persona"), named(name)); ask.body(r, move |a, b| gallery::describe(&a.paths, &gallery::whose(&a.paths, &who)?, &name, b)).await }
        ["pictures", "looks"] if get => { let who = asked(&r, "persona"); ask.run(move |a| looks::list(&a.paths, &gallery::whose(&a.paths, &who)?)).await }
        ["pictures", "id", _, "preview"] | ["pictures", "sample-preview"] if get => {
            let (look, strength, w) = (asked(&r, "look"), fraction(&r, "strength", 0.7), number(&r, "w", 360));
            let (strength, w) = match (strength, w) { (Ok(s), Ok(w)) => (s, w), (Err(e), _) | (_, Err(e)) => return reply::answer(Err(e), false) };
            let (got, keep) = match *parts { [_, _, id, _] => (looks::on_one(app.paths.clone(), asked(&r, "persona"), named(id), look, strength, w).await, 600), _ => (looks::on_none(look, strength, w).await, 3600) };
            match got { Ok(jpeg) => ([("content-type", "image/jpeg".to_string()), ("cache-control", format!("private, max-age={keep}"))], jpeg).into_response(), Err(e) => reply::answer(Err(e), false) }
        }
        ["pictures", which @ ("look" | "ai-look")] if post => {
            let (who, b) = (asked(&r, "persona"), match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) });
            // Spawned: a page that is closed meanwhile leaves none of them half done.
            ask.finish(if which == "look" { tokio::spawn(looks::put_on_these(app.paths.clone(), logs, who, b)).await } else { tokio::spawn(looks::suggested(app.paths.clone(), own.ai.clone(), who, b)).await }).await
        }
        ["pictures", "touch-preview"] if post => {
            let (who, b) = (asked(&r, "persona"), match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) });
            ask.finish(Ok(touches::preview(app.paths.clone(), own.ai.clone(), who, b).await)).await
        }
        // The others by these names are no pictures.
        ["pictures", name] if get && !matches!(name, "status" | "looks" | "sample-preview") => gallery::show_named(app.paths.clone(), asked(&r, "persona"), named(name), Part::of(r.headers())).await,
        ["pictures", name] if r.method() == Method::DELETE => {
            let (who, name, id) = (asked(&r, "persona"), named(name), asked(&r, "id"));
            ask.run(move |a| gallery::delete(&a.paths, &gallery::whose(&a.paths, &who)?, &name, &id)).await
        }
        ["media", "chat", name] if get => gallery::from_chat(&app.paths, &named(name), Part::of(r.headers())).await,
        ["media", "sticker", id] if get && id.ends_with(".json") => gallery::sticker(&app.paths, id.trim_end_matches(".json"), Part::of(r.headers())).await,
        ["live-demo"] if get => ask.finish(Ok(own.practice.clone().about(asked(&r, "persona")).await)).await,
        ["live-demo", "start"] if post => ask.done(own.practice.start()),
        ["live-demo", what @ ("answer" | "voice")] if post => {
            let (on, line, b) = (own.practice.clone(), what == "answer", match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) });
            // Spawned: a page that is closed meanwhile leaves it no busier than it was.
            ask.finish(tokio::spawn(async move { if line { on.answer(b).await } else { on.voice(b).await } }).await).await
        }
        ["live-demo", "audio", name] if get => practice::audio(&app.paths, &named(name), Part::of(r.headers())).await,
        ["live-demo", "screen"] if get => { let who = asked(&r, "persona"); ask.run(move |a| practice::has(&a.paths, &who)).await }
        ["live-demo", "screen", "file"] if get => match flag(&r, "still") { Ok(still) => practice::show(app.paths.clone(), asked(&r, "persona"), still, Part::of(r.headers())).await, Err(e) => reply::answer(Err(e), false) },
        ["community", ref at @ ..] => return community(app, own, ask, from, r, at).await,
        ["telegram"] if get => { let c = own.control.clone(); ask.run(move |a| c.status(&a.paths, &w)).await }
        ["telegram", "commands"] if get => ask.done(control::commands()),
        ["telegram", what @ ("check" | "token" | "owner" | "find-owner" | "test")] if post && app.backend.can_tell() => {
            let (app, c, what) = (app.clone(), own.control.clone(), what.to_string());
            let b = sent(r).await.unwrap_or(json!({}));
            // Its own task: a page that goes away in between leaves nothing half saved.
            ask.finish(tokio::spawn(async move {
                match &*what {
                    "check" => Ok(c.check(&app.paths, &b).await), "token" => c.token(&app.paths, &w, &b).await, "owner" => control::owner(&app.paths, &w, &b).await,
                    "find-owner" => Ok(control::find_owner(&app.paths).await), _ => Ok(control::test(&app.paths).await),
                }
            }).await).await
        }
        // A form on any page there is can send a file here.
        ["live-demo", "screen"] if (post || r.method() == Method::DELETE) && !from_here(&r) => reply::answer(no(403, "Refused."), false),
        ["live-demo", "screen"] if post => { let (who, got) = (asked(&r, "persona"), adding::receive(&app.paths, r).await); ask.finish(tokio::spawn(own.practice.clone().put_up(who, got)).await).await }
        ["live-demo", "screen"] if r.method() == Method::DELETE => { let (who, on) = (asked(&r, "persona"), own.practice.clone()); ask.run(move |_| on.take_down(&who)).await }
        ["web", "journal"] if get => ask.finish(Ok(own.online.journal(asked(&r, "persona")).await)).await,
        ["web", "now"] if get => ask.finish(Ok(own.online.now())).await,
        ["web", "browse-now"] if post => { let online = own.online.clone(); ask.body(r, move |_, b| online.browse_now(b)).await }
        ["web", "journal", persona, at] if r.method() == Method::DELETE => {
            let (online, persona, at) = (own.online.clone(), named(persona), named(at));
            ask.run(move |_| match at.trim().parse::<f64>() { Ok(t) => online.forget(&persona, t), Err(_) => Err(not_a_float("path", "ts", &at)) }).await
        }
        // The cards for a link to another social are Python's still.
        ["chats", what @ ("tiktok-card" | "reddit-card" | "x-card" | "instagram-card")] if get => { let url = asked(&r, "url"); ask.finish(Ok(socials::card(&app.paths, &own.ai, &w, what.trim_end_matches("-card"), &url).await)).await }
        [on @ ("tiktok" | "instagram" | "x" | "reddit" | "whatsapp"), ref what @ ..] if (get || post) && socials::has(on, &what.join("/"), post) => {
            let on = PLATFORMS.iter().find(|p| p.id == on).map_or("", |p| p.id);
            let b = if post { match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) } } else { ["target", "user_id", "since", "url"].into_iter().map(|k| (k.to_string(), Value::from(asked(&r, k)))).collect() };
            // On its own: a page that is closed meanwhile stops nothing that was begun.
            ask.finish(tokio::spawn(socials::route(app.paths.clone(), own.ai.clone(), on, what.join("/"), b)).await).await
        }
        ["chats", ..] | ["friends", ..] | ["gifts", ..] | ["live", ..] if get || post => chats(app, own.chats.clone(), ask, from, r, parts).await,
        ["memory"] if get => { let who = asked(&r, "persona"); ask.run(move |a| memory::list(&a.paths, &who)).await }
        ["memory", what @ ("link" | "unlink")] if post => { let link = what == "link"; ask.body(r, move |a, b| if link { memory::link(&a.paths, &w, b) } else { memory::unlink(&a.paths, &w, b) }).await }
        ["memory", id] if get => { let (id, who) = (named(id), asked(&r, "persona")); ask.run(move |a| memory::one(&a.paths, &id, &who)).await }
        ["memory", id] if r.method() == Method::PUT => { let (id, who) = (named(id), asked(&r, "persona")); ask.body(r, move |a, b| memory::write(&a.paths, &w, &id, &who, b)).await }
        ["memory", id] if r.method() == Method::DELETE => { let (id, who) = (named(id), asked(&r, "persona")); ask.body(r, move |a, b| memory::forget(&a.paths, &w, &id, &who, b)).await }
        ["memory", id, "summary"] if get => match (flag(&r, "force"), flag(&r, "cached")) {
            (Ok(force), Ok(cached)) => ask.finish(Ok(summary::of(&app.paths, &w, named(id), asked(&r, "persona"), force, cached).await)).await,
            (Err(e), _) | (_, Err(e)) => reply::answer(Err(e), false),
        },
        ["people", id] if get => {
            let (id, persona) = (named(id), asked(&r, "persona"));
            let on: Vec<String> = w.running().as_array().into_iter().flatten().filter_map(|c| account(c.as_str()?)).filter(|(p, _)| p.id == "discord").map(|(p, n)| p.target(n)).collect();
            ask.finish(Ok(people::card(&app.paths, id, persona, on).await)).await
        }
        ["config", "import"] if post && app.backend.can_tell() => ask.body(r, move |a, b| {
            let done = settings_io::import(&a.paths, b)?;
            logs.add("system", &settings_io::said(&done), Some("system"));
            Ok(done)
        }).await,
        ["logs"] if get => {
            let n = match number(&r, "n", 200) { Ok(n) => n, Err(e) => return reply::answer(Err(e), false) };
            let source = asked(&r, "source");
            ask.done(json!({ "lines": logs.last(n).into_iter().filter(|l| source.is_empty() || l["source"] == source).collect::<Vec<_>>() }))
        }
        ["ws"] if get => match WebSocketUpgrade::from_request_parts(&mut r.into_parts().0, &()).await {
            Ok(ws) => ws.on_upgrade(move |ws| follow(ws, logs)),
            Err(e) => e.into_response(),
        },
        _ => proxy::pass(&app.backend, from, r).await,
    }
}

/// The System page. Starting the app again and putting a new version in place are Python's still: they are whoever's who
/// started this program.
async fn system_page(app: &Arc<App>, own: &Own, ask: Ask, from: IpAddr, r: Request, what: &[&str]) -> Response {
    let (get, post) = (r.method() == Method::GET, r.method() == Method::POST);
    let (p, logs) = (app.paths.clone(), own.logs.clone());
    match *what {
        ["info"] if get => ask.run(|a| system::info(&a.paths)).await,
        ["device"] if get => ask.run(|a| Ok(Device::here().report(&a.paths).into())).await,
        ["network"] if get => ask.run(|a| system::network(&a.paths, a.port)).await,
        ["doctor"] if get => ask.done(system::doctor(app, own).await),
        ["storage"] if get => ask.run(|a| kept::storage(&a.paths)).await,
        ["backup"] if get => kept::backup(p, Part::of(r.headers())).await,
        // A page that chose nothing sends nothing.
        ["export"] if post => { let b = sent(r).await.unwrap_or_default(); ask.run(move |a| kept::export(&a.paths, &logs, &b)).await }
        ["import"] if post => ask.body(r, move |a, b| kept::import(&a.paths, &logs, b)).await,
        ["restore"] if post => match kept::receive(&p, r).await { Ok(f) => ask.run(move |a| kept::restore(&a.paths, &logs, f)).await, Err(e) => reply::answer(Err(e), false) },
        ["open"] if post => ask.body(r, |a, b| system::open_folder(&a.paths, b)).await,
        ["link"] if post => ask.body(r, |_, b| system::open_link(b)).await,
        // The phones' own: anywhere else a link opens in a tab.
        ["open-url"] if post && !device::alone() => reply::answer(no(404, "not here"), false),
        ["update", "check"] if get => ask.done(system::update_check(&p).await),
        ["update", "ignore"] if post => ask.body(r, move |a, b| system::ignore_update(&a.paths, &logs, b)).await,
        ["ffmpeg"] if get => ask.run(|a| programs::ffmpeg_status(&a.paths)).await,
        ["opus"] if get => ask.run(|a| programs::opus_status(&a.paths)).await,
        [what @ ("ffmpeg" | "opus"), "install"] if post => ask.done(programs::install(p, logs, what == "ffmpeg")),
        _ => proxy::pass(&app.backend, from, r).await,
    }
}

/// A command for an account, by its name here or by that of its file.
async fn command(app: &Arc<App>, b: &Value) -> Answer {
    let (to, what) = (py::text_or_empty(&b["target"]), py::text_or_empty(&b["cmd"]));
    if to.is_empty() || what.is_empty() { return no(400, "target and cmd required") }
    let to = target(app, &to).await.unwrap_or(to);
    // It becomes the name of a file: nothing but an account's own.
    let (own, n) = to.split_at(to.trim_end_matches(|c: char| c.is_ascii_digit()).len());
    let n = if n.is_empty() { 1 } else { n.parse().unwrap_or(0) };
    if !(1..1000).contains(&n) || !PLATFORMS.iter().any(|p| p.target == own && p.target(n) == to) { return no(404, "unknown account") }
    let wait = py::float(&b["timeout"]).unwrap_or(15.0).clamp(0.0, 600.0);
    match ipc::ask(&app.paths, &to, &what, b.get("payload").cloned().unwrap_or(json!({})), Duration::from_secs_f64(wait)).await { Some(got) => Ok(got.into()), None => no(504, "runner did not respond") }
}

/// What the Chats page asks.
async fn chats(app: &Arc<App>, on: Arc<Page>, ask: Ask, from: IpAddr, r: Request, parts: &[&str]) -> Response {
    /// Pictures that are kept for a day by whoever shows them, and what was said on a LIVE for an hour.
    const DAY: &str = "public, max-age=604800";
    if r.method() == Method::POST {
        let what = match *parts {
            ["chats", "ignore", "set"] => "ignore/set".into(),
            ["chats", what @ ("reply" | "cancel" | "react" | "message" | "history" | "search" | "search-discord" | "search-all" | "shared" | "around" | "export" | "send" | "ignore" | "reply-all")] => what.to_string(),
            ["friends", "accept" | "decline" | "add"] | ["gifts", "accept"] => parts.join("/"),
            _ => return proxy::pass(&app.backend, from, r).await,
        };
        // Four files of eight megabytes, written as text.
        let most = if what == "send" { 48 << 20 } else { BODY };
        // Spawned: what an account was told to do is done, and the list made afresh, also when the page goes away meanwhile.
        return match sent_up_to(r, most).await { Ok(b) => ask.finish(tokio::spawn(on.post(what, b)).await).await, Err(e) => reply::answer(Err(e), false) }
    }
    let target = asked(&r, "target");
    match *parts {
        ["chats"] => match flag(&r, "fresh") { Ok(fresh) => ask.finish(tokio::spawn(async move { on.waiting(target, fresh).await }).await).await, Err(e) => reply::answer(Err(e), false) },
        ["chats", "archive"] => match number(&r, "limit", 40) { Ok(n) => ask.finish(Ok(on.archive(target, n).await)).await, Err(e) => reply::answer(Err(e), false) },
        ["chats", "servers"] => ask.finish(Ok(on.servers(target).await)).await,
        ["chats", "voice"] => ask.finish(Ok(on.voice(target, asked(&r, "guild"), asked(&r, "first")).await)).await,
        ["chats", "ignored"] => ask.finish(Ok(on.ignored(target).await)).await,
        ["friends"] => ask.finish(Ok(on.friends(target).await)).await,
        ["live", id] => ask.finish(Ok(on.live(named(id)).await)).await,
        ["live", id, "audio", name] => match on.audio(&named(id), &named(name)) { Ok(f) => reply::file(f, Part::of(r.headers()), "private, max-age=3600").await, Err(e) => reply::answer(Err(e), false) },
        ["chats", "snap-picture", n, id] | ["chats", "web-picture", _, n, id] => {
            let platform = match *parts { [_, "web-picture", p, ..] => named(p), _ => "snapchat".into() };
            let Ok(n) = n.trim().parse::<u32>() else { return reply::answer(Err(not_a_number("path", "account", n)), false) };
            match on.picture(&platform, n, named(id)).await { Ok(f) => reply::file(f, Part::of(r.headers()), DAY).await, Err(e) => reply::answer(Err(e), false) }
        }
        _ => proxy::pass(&app.backend, from, r).await,
    }
}

/// The names of the command files of the accounts there are, by the platform and the number.
async fn targets(app: &Arc<App>) -> Vec<String> {
    let app = app.clone();
    spawn_blocking(move || crate::accounts::all(&app.paths).into_iter().flat_map(|(p, n)| (1..=n).map(|i| p.target(i))).collect()).await.unwrap_or_default()
}
async fn target(app: &Arc<App>, id: &str) -> Option<String> { let t = account(id).map(|(p, n)| p.target(n))?; targets(app).await.contains(&t).then_some(t) }
fn told(got: Option<Value>) -> Value { got.filter(|v| v.as_object().is_none_or(|m| !m.is_empty()) && !v.is_null()).unwrap_or_else(|| json!({ "ok": false, "reason": "no response (runner not running?)" })) }

/// A code that was sent to an account's owner, for the account that waits for it. A window is signed in to in the window.
async fn code(app: &Arc<App>, on: &str, window: bool, b: &Value) -> Answer {
    let typed = py::text_or_empty(&b["code"]);
    // X's can be letters and digits.
    let code: String = typed.chars().filter(|c| if on == "x" { c.is_alphanumeric() } else { c.is_ascii_digit() }).take(12).collect();
    if code.is_empty() { return reply::no(400, "That is not a code.") }
    if window { return Ok(json!({ "ok": false, "reason": "Nothing is waiting for a code." }).into()) }
    let Some((p, n)) = py::int(&b["index"]).filter(|n| *n > 0).and_then(|n| account(&format!("{on}_{n}"))) else { return reply::no(400, "Nothing is waiting for a code.") };
    let (cmd, wait) = (match on { "instagram" => "insta", _ => on }, Duration::from_secs(25));
    Ok(ipc::ask(&app.paths, &p.target(n), &format!("{cmd}_code"), json!({ "code": code }), wait).await.filter(py::truthy).unwrap_or_else(|| json!({ "ok": false, "reason": "That account did not answer." })).into())
}

impl Own {
    async fn act(&self, id: &str, what: &str) -> Value {
        match what { "start" => self.workers.start(id.into()).await, "stop" => self.workers.stop(id).await, _ => self.workers.restart(id.into()).await }
    }
}

/// The log as it is written, for a page that is open.
async fn follow(mut ws: WebSocket, logs: Arc<Logs>) {
    let (last, mut then) = logs.follow(50);
    for l in last { if ws.send(Message::Text(l.to_string().into())).await.is_err() { return } }
    loop {
        let line = tokio::select! {
            got = timeout(Duration::from_secs(25), then.recv()) => match got {
                Ok(Ok(l)) => l,
                // A page too slow for it misses the oldest.
                Ok(Err(RecvError::Lagged(_))) => continue,
                Ok(Err(RecvError::Closed)) => return,
                Err(_) => r#"{"ts": 0, "source": "_ping", "level": "ping", "text": "", "time": ""}"#.into(),
            },
            got = ws.recv() => match got { Some(Ok(_)) => continue, _ => return },
        };
        if ws.send(Message::Text(line)).await.is_err() { return }
    }
}

/// What came with a question: an object, as every page sends.
pub async fn sent(r: Request) -> Result<Value, No> { sent_up_to(r, BODY).await }
async fn sent_up_to(r: Request, most: usize) -> Result<Value, No> {
    let Ok(raw) = to_bytes(r.into_body(), most).await else { return no(413, "That is too big.") };
    match serde_json::from_slice::<Value>(&raw) { Ok(b) if b.is_object() => Ok(b), Ok(_) => no(400, "That has to be an object."), Err(_) => no(400, "That is not valid JSON.") }
}

/// The one it was asked at.
fn port(r: &Request) -> Option<u16> { r.headers().get("host")?.to_str().ok()?.rsplit_once(':')?.1.parse().ok() }

/// A whole number after the ? of an address.
/// Community profiles. Every change has to come from the panel's own page: some of them act as the person on GitHub.
async fn community(app: &Arc<App>, own: &Own, ask: Ask, from: IpAddr, r: Request, parts: &[&str]) -> Response {
    let (c, p) = (own.community.clone(), app.paths.clone());
    // A slash inside a name is one of the address for the other half, but in a file's.
    if parts.iter().enumerate().any(|(i, part)| (parts[0] != "files" || i < 2) && part.to_ascii_lowercase().contains("%2f")) { return proxy::pass(&app.backend, from, r).await }
    // Looked at before anything is waited for.
    let (force, v) = (flag(&r, "force"), number(&r, "v", 1));
    if r.method() == Method::GET {
        let a = match *parts {
            [] => match force { Ok(f) => c.home(f).await, Err(e) => Err(e) },
            ["stats"] => match force { Ok(f) => c.stats(f).await, Err(e) => Err(e) },
            ["mine"] => match force { Ok(f) => tokio::spawn(async move { c.mine(f).await }).await.unwrap_or_else(|_| no(500, "That did not work.")), Err(e) => Err(e) },
            ["profiles", slug] => c.inspect(&named(slug)).await,
            ["files", slug, ref name @ ..] if !name.is_empty() => match v {
                Ok(v) => return c.show(&named(slug), &named(&name.join("/")), v).await.unwrap_or_else(|e| reply::answer(Err(e), false)),
                Err(e) => Err(e),
            },
            ["installed", id, "update"] => c.update_preview(id).await,
            ["share", id] => c.share_form(id.to_string()).await,
            ["queue"] => c.queue().await,
            ["signin"] => Ok(c.hub.status().into()),
            _ => return proxy::pass(&app.backend, from, r).await,
        };
        return ask.finish(Ok(a)).await
    }
    let post = r.method() == Method::POST;
    let known = match *parts {
        ["install" | "remove" | "report" | "moderate" | "signout" | "link"] | ["share", _] | ["share", _, "preview"] => post,
        ["installed", _, "update"] => post && app.backend.can_tell(),
        ["signin"] => post || r.method() == Method::DELETE,
        _ => false,
    };
    if !known { return proxy::pass(&app.backend, from, r).await }
    if !from_here(&r) { return reply::answer(no(403, "Refused."), false) }
    match *parts {
        ["signin"] if post => return ask.finish(Ok(c.sign_in().await)).await,
        ["signin"] => return ask.done(c.hub.cancel()),
        ["signout"] => return ask.done(c.hub.sign_out()),
        // Asked before what was sent is looked at.
        ["share" | "installed", id, ..] if let Err(e) = community::mine_is(&p, id) => return reply::answer(Err(e), false),
        _ => {}
    }
    let b = match sent(r).await { Ok(b) => b, Err(e) => return reply::answer(Err(e), false) };
    let (what, id, last, w) = (parts[0].to_string(), parts.get(1).map_or(String::new(), |s| s.to_string()), parts.len(), own.workers.clone());
    // To its end even when the page is closed meanwhile: a request that went out is to be written down.
    ask.finish(tokio::spawn(async move {
        match (&*what, last) {
            ("install", _) => c.install(b).await,
            ("installed", _) => c.update(id, b, w).await,
            ("share", 3) => c.preview(&id, &b).await,
            ("share", _) => c.send(id, b).await,
            ("remove", _) => c.remove(b).await,
            ("report", _) => c.report(b).await,
            ("moderate", _) => c.moderate(b).await,
            _ => c.link(&b, from.is_loopback()),
        }
    }).await).await
}

fn number(r: &Request, name: &str, none: i64) -> Result<i64, No> {
    if !r.uri().query().unwrap_or("").split('&').any(|p| p.split('=').next() == Some(name)) { return Ok(none) }
    let v = asked(r, name);
    let t = v.trim();
    let whole = t.split_once('.').filter(|(_, z)| z.bytes().all(|c| c == b'0')).map_or(t, |(n, _)| n);
    whole.parse().map_err(|_| not_a_number("query", name, &v))
}

/// The same with a point in it.
fn fraction(r: &Request, name: &str, none: f64) -> Result<f64, No> {
    if !r.uri().query().unwrap_or("").split('&').any(|p| p.split('=').next() == Some(name)) { return Ok(none) }
    let v = asked(r, name);
    v.trim().parse().map_err(|_| not_a_float("query", name, &v))
}

/// Whether it is the panel that asks, and no other site's page.
fn from_here(r: &Request) -> bool {
    let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok());
    h("x-llmselfbot") == Some("1") && h("origin").is_none_or(|o| o.is_empty() || o.split_once("://").is_some_and(|(_, at)| Some(at.split('/').next().unwrap_or("")) == h("host")))
}
/// A yes or a no after the ? of an address: no when it isn't there.
fn flag(r: &Request, name: &str) -> Result<bool, No> {
    if !r.uri().query().unwrap_or("").split('&').any(|p| p.split('=').next() == Some(name)) { return Ok(false) }
    let v = asked(r, name);
    match v.trim().to_lowercase().as_str() { "1" | "true" | "t" | "yes" | "y" | "on" => Ok(true), "0" | "false" | "f" | "no" | "n" | "off" => Ok(false), _ => Err(not_a_flag("query", name, &v)) }
}

/// A value after the ? of an address. The last one counts, as it does in the Python app.
fn asked(r: &Request, name: &str) -> String { value(r.uri().query().unwrap_or(""), name).unwrap_or_default() }
pub fn value(query: &str, name: &str) -> Option<String> { query.split('&').filter_map(|p| p.split_once('=')).rfind(|(k, _)| *k == name).map(|(_, v)| unescape(v)) }

/// A name in the path of an address: a plus there is one.
fn named(v: &str) -> String { unescape(&v.replace('+', "%2B")) }

pub fn unescape(v: &str) -> String {
    let (mut out, b) = (Vec::with_capacity(v.len()), v.as_bytes());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) { (b'%', Some(c)) => { out.push(c); i += 2 } (b'+', _) => out.push(b' '), (c, _) => out.push(c) }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Ask {
    /// A route that reads a disk, away from the threads everything else runs on.
    async fn run(self, f: impl FnOnce(&App) -> Answer + Send + 'static) -> Response {
        let a = self.app.clone();
        self.finish(spawn_blocking(move || f(&a)).await).await
    }

    async fn body(self, r: Request, f: impl FnOnce(&App, &Value) -> Answer + Send + 'static) -> Response {
        match sent(r).await { Ok(body) => self.run(move |a| f(a, &body)).await, Err(e) => reply::answer(Err(e), false) }
    }

    fn done(self, v: Value) -> Response { reply::answer(Ok(v.into()), self.small) }

    async fn finish(self, got: Result<Answer, JoinError>) -> Response {
        match got {
            Ok(a) => {
                // Before the answer goes out: the page asks the next thing right after it.
                if let Ok(Done(_, Some(what))) = &a { self.app.backend.changed(what).await }
                let r = reply::answer(a, self.small);
                // A list with thousands on it: what it was made of goes back once it is out.
                if r.body().size_hint().lower() > 1 << 20 { tokio::spawn(async { tokio::time::sleep(Duration::from_secs(2)).await; let _ = spawn_blocking(machine::give_back).await; }); }
                r
            }
            Err(e) => { eprintln!("a route broke: {e}"); (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn after_the_question_mark() {
        let r = Request::get("/x?a=1&b=a%20b+c%C3%A9%2&a=2&c").body(Default::default()).unwrap();
        assert_eq!((asked(&r, "a"), asked(&r, "b"), asked(&r, "c")), ("2".into(), "a b cé%2".into(), String::new()));
    }
}
