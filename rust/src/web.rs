//! The panel's web server: the interface and the routes that are here, and Python behind it for the rest.
use crate::{appearance, config, env, keys, paths::Paths, prefs, proxy::{self, Backend}, reply::{self, Answer, Done, No, no, not_a_number, takes}, stats, ui};
use axum::{Router, body::to_bytes, extract::{ConnectInfo, Request, State}, http::{Method, StatusCode}, response::{IntoResponse, Response}, serve::ListenerExt};
use serde_json::Value;
use std::{io, net::{IpAddr, SocketAddr}, sync::Arc, time::{Duration, Instant}};
use tokio::{net::TcpListener, task::{JoinError, spawn_blocking}, time::sleep};

pub struct App { pub paths: Paths, pub backend: Backend }

/// The biggest body a route here reads: settings, never a file.
const BODY: usize = 8 << 20;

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

async fn route(State(app): State<Arc<App>>, ConnectInfo(from): ConnectInfo<SocketAddr>, r: Request) -> Response {
    let (m, path) = (r.method().clone(), r.uri().path().to_string());
    let Some(api) = path.strip_prefix("/api/") else {
        if m == Method::GET || m == Method::HEAD { return ui::serve(&path, r.headers()) }
        return proxy::pass(&app.backend, from.ip(), r).await;
    };
    let parts: Vec<&str> = api.split('/').collect();
    // Writes that Python has to hear about are its own as long as it can't be told.
    let told = app.backend.can_tell();
    let (get, post) = (m == Method::GET, m == Method::POST);
    // Packing is for the way to a phone: on this computer it only costs time.
    let ask = Ask { app: app.clone(), small: !from.ip().to_canonical().is_loopback() && takes(r.headers(), "gzip")};
    match parts[..] {
        ["prefs"] if get => ask.run(|a| prefs::get(&a.paths)).await,
        ["prefs"] if post => ask.body(r, |a, b| prefs::set(&a.paths, b)).await,
        ["env"] if get => ask.run(|a| env::get(&a.paths)).await,
        ["env"] if post && told => ask.body(r, |a, b| env::set(&a.paths, b)).await,
        ["env", "keys", name] if keys::known(name) && (get || post && told) => {
            let n = name.to_string();
            if get { ask.run(move |a| keys::list(&a.paths, &n)).await }
            else { ask.body(r, move |a, b| keys::add(&a.paths, &n, b)).await }
        }
        ["env", "keys", name, i] if keys::known(name) && told && (post || m == Method::DELETE) => {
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
        ["stats", "overview"] if get => ask.run(|a| stats::overview(&a.paths)).await,
        // An account that runs is asked itself, and that is Python's still.
        ["stats", "leaderboard"] if get && asked(&r, "target").is_empty() => { let f = asked(&r, "filter"); ask.run(move |a| stats::leaderboard(&a.paths, &f)).await }
        ["stats", "detail"] if get => match number(&r, "days", 30) { Ok(n) => ask.run(move |a| stats::detail(&a.paths, n)).await, Err(e) => reply::answer(Err(e), false) },
        ["accounts", "activity"] if get => match number(&r, "days", 7) { Ok(n) => ask.run(move |a| stats::activity(&a.paths, n)).await, Err(e) => reply::answer(Err(e), false) },
        _ => proxy::pass(&app.backend, from.ip(), r).await,
    }
}

/// A whole number after the ? of an address.
fn number(r: &Request, name: &str, none: i64) -> Result<i64, No> {
    if !r.uri().query().unwrap_or("").split('&').any(|p| p.split('=').next() == Some(name)) { return Ok(none) }
    let v = asked(r, name);
    let t = v.trim();
    let whole = t.split_once('.').filter(|(_, z)| z.bytes().all(|c| c == b'0')).map_or(t, |(n, _)| n);
    whole.parse().map_err(|_| not_a_number("query", name, &v))
}

/// A value after the ? of an address. The last one counts, as it does in the Python app.
fn asked(r: &Request, name: &str) -> String {
    let mut pairs = r.uri().query().unwrap_or("").split('&').filter_map(|p| p.split_once('='));
    pairs.rfind(|(k, _)| *k == name).map(|(_, v)| unescape(v)).unwrap_or_default()
}

fn unescape(v: &str) -> String {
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
        let Ok(raw) = to_bytes(r.into_body(), BODY).await else { return reply::answer(no(413, "That is too big."), false) };
        match serde_json::from_slice::<Value>(&raw) {
            Ok(body) if body.is_object() => self.run(move |a| f(a, &body)).await,
            Ok(_) => reply::answer(no(400, "That has to be an object."), false),
            Err(_) => reply::answer(no(400, "That is not valid JSON."), false),
        }
    }

    async fn finish(self, got: Result<Answer, JoinError>) -> Response {
        match got {
            Ok(a) => {
                // Before the answer goes out: the page asks the next thing right after it.
                if let Ok(Done(_, Some(what))) = &a { self.app.backend.changed(what).await }
                reply::answer(a, self.small)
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
