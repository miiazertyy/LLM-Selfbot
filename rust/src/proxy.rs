//! Whatever is not here yet goes to the Python app, as it came: every method, big uploads in pieces, and WebSockets.
use axum::{body::Body, extract::Request, http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header}, response::Response};
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{io, net::{IpAddr, SocketAddr}, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};
use tokio::{io::copy_bidirectional, net::TcpStream, time::sleep};

use crate::reply;

// Between one hop and the next only: never passed on.
const HOP: [HeaderName; 7] = [header::CONNECTION, HeaderName::from_static("keep-alive"), header::PROXY_AUTHENTICATE, header::PROXY_AUTHORIZATION, header::TE, header::TRAILER, header::TRANSFER_ENCODING];

pub struct Backend { at: SocketAddr, secret: Option<String>, idle: Mutex<Vec<SendRequest<Body>>>, seen: AtomicBool }

impl Backend {
    /// `secret` is what the two halves know each other by; without one, Python can't be told that a file changed.
    pub fn new(url: &str, secret: Option<String>) -> Result<Self, String> {
        let at = url.trim_end_matches('/').strip_prefix("http://").unwrap_or(url).replace("localhost", "127.0.0.1");
        let at: SocketAddr = at.parse().map_err(|_| format!("{url} is not an address like http://127.0.0.1:8788"))?;
        if !at.ip().is_loopback() { return Err("the Python app has to be on this computer".into()) }
        Ok(Backend { at, secret: secret.filter(|s| !s.is_empty()), idle: Mutex::default(), seen: AtomicBool::new(false) })
    }

    pub fn can_tell(&self) -> bool { self.secret.is_some() }

    async fn connection(&self) -> io::Result<SendRequest<Body>> {
        loop {
            let Some(mut c) = self.idle.lock().unwrap().pop() else { break };
            if !c.is_closed() && c.ready().await.is_ok() { return Ok(c) }
        }
        // The page is there before Python is: what it asks first waits for it, rather than failing.
        let until = Instant::now() + Duration::from_secs(if self.seen.load(Relaxed) { 0 } else { 30 });
        let s = loop {
            match TcpStream::connect(self.at).await {
                Ok(s) => break s,
                Err(e) if Instant::now() >= until || self.seen.load(Relaxed) => return Err(e),
                Err(_) => sleep(Duration::from_millis(50)).await,
            }
        };
        self.seen.store(true, Relaxed);
        s.set_nodelay(true)?;
        let (send, conn) = handshake(TokioIo::new(s)).await.map_err(io::Error::other)?;
        tokio::spawn(conn.with_upgrades());
        Ok(send)
    }

    async fn ask(&self, r: Request) -> io::Result<Response> {
        let mut c = self.connection().await?;
        let got = c.send_request(r).await.map_err(io::Error::other)?;
        // Kept for the next one, which waits until this answer has been read to its end. An upgraded one is never ready again.
        if got.status() != StatusCode::SWITCHING_PROTOCOLS { let mut idle = self.idle.lock().unwrap(); if idle.len() < 32 { idle.push(c) } }
        Ok(got.map(Body::new))
    }

    /// Python keeps some of what these files hold in memory.
    pub async fn changed(&self, what: &Value) {
        let Some(secret) = &self.secret else { return };
        let r = Request::post("/api/_front/changed").header(header::HOST, self.at.to_string()).header(header::CONTENT_TYPE, "application/json").header("x-front", secret).body(Body::from(what.to_string())).unwrap();
        match self.ask(r).await {
            Ok(a) if a.status().is_success() => {}
            Ok(a) => eprintln!("the Python app was not told about {what}: {}", a.status()),
            Err(e) => eprintln!("the Python app was not told about {what}: {e}"),
        }
    }
}

fn clean(h: &mut HeaderMap) {
    // Those named in Connection go as well.
    let named: Vec<HeaderName> = h.get_all(header::CONNECTION).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).filter_map(|n| n.trim().parse().ok()).collect();
    for n in HOP.iter().chain(&named) { h.remove(n); }
}

pub async fn pass(b: &Backend, from: IpAddr, mut r: Request) -> Response {
    let switch = r.headers().get(header::UPGRADE).cloned().filter(|_| r.headers().get(header::CONNECTION).and_then(|v| v.to_str().ok()).is_some_and(|v| v.to_ascii_lowercase().contains("upgrade")));
    let ours = switch.is_some().then(|| hyper::upgrade::on(&mut r));
    let path = r.uri().path_and_query().map_or("/", |p| p.as_str()).to_string();
    *r.uri_mut() = path.parse::<Uri>().unwrap_or_default();
    *r.version_mut() = hyper::Version::HTTP_11;
    let h = r.headers_mut();
    clean(h);
    h.remove(header::UPGRADE);
    if let Some(to) = &switch { h.insert(header::CONNECTION, HeaderValue::from_static("upgrade")); h.insert(header::UPGRADE, to.clone()); }
    // Who is really asking: some routes answer only this computer. What the asker says about it doesn't count.
    for k in ["forwarded", "x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-real-ip", "x-front"] { h.remove(k); }
    h.insert("x-forwarded-for", from.to_string().parse().unwrap());

    let mut got = match b.ask(r).await {
        Ok(got) => got,
        Err(e) => {
            eprintln!("the Python app did not answer {path}: {e}");
            return reply::send(StatusCode::BAD_GATEWAY, &json!({ "detail": "The app is still starting, or it stopped. Try again in a moment." }));
        }
    };
    if got.status() != StatusCode::SWITCHING_PROTOCOLS { clean(got.headers_mut()); return got }
    let theirs = hyper::upgrade::on(&mut got);
    if let Some(ours) = ours {
        tokio::spawn(async move {
            if let (Ok(a), Ok(b)) = (ours.await, theirs.await) { let _ = copy_bidirectional(&mut TokioIo::new(a), &mut TokioIo::new(b)).await; }
        });
    }
    got
}
