//! GitHub, for community profiles: everything that is asked of it (app/utils/ghhttp.py), and who is signed in there
//! (app/utils/github_signin.py).
//!
//! Only GitHub's own computers are ever asked, and one that sends on to anywhere else is not followed. Signing in is with a code
//! instead of a password: the app asks for a short one, the person types it at github.com/login/device in their own browser, and
//! the app is handed a token, which can open requests in the profiles' repo and keep the person's own gists, and nothing else.
//! It is kept in config/github_auth.json: never in the environment, an answer, the log or a backup.
use crate::{clock, gallery::lock, http::{self, Body, Got, Method, Trouble}, paths::{Paths, write_whole}, py};
use reqwest::Url;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::{Arc, Mutex}, time::Duration};
use tokio::{sync::Mutex as Turn, task::{AbortHandle, spawn}, time::sleep};

pub const WAIT: Duration = Duration::from_secs(20);
/// The most of an answer that isn't a file.
pub const ANSWER: usize = 4_000_000;
const CODE: &str = "https://github.com/login/device/code";
const TOKEN: &str = "https://github.com/login/oauth/access_token";
pub const DEVICE: &str = "https://github.com/login/device";

/// Why it didn't work, for the person, and what GitHub answered when it did answer.
#[derive(Debug)]
pub struct Oops { pub why: String, pub status: u16 }
fn oops<T>(why: impl Into<String>, status: u16) -> Result<T, Oops> { Err(Oops { why: why.into(), status }) }

pub fn allowed(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("");
    let one = |end: &str| host.strip_suffix(end).is_some_and(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'));
    u.scheme() == "https" && (matches!(host, "api.github.com" | "github.com" | "uploads.github.com" | "gist.github.com" | "codeload.github.com") || one(".githubusercontent.com") || one(".github.io"))
}

/// One question, followed only as long as it stays with GitHub, and no more of the answer than `most`.
pub async fn send(mut how: Method, url: &str, headers: &[(&str, &str)], mut body: Option<(&'static str, Vec<u8>)>, most: usize, wait: Duration) -> Result<Got, Oops> {
    let said = |t: Trouble| Oops { why: if matches!(t, Trouble::Slow) { "GitHub took too long to answer." } else { "Couldn't reach GitHub." }.into(), status: 0 };
    if !allowed(url) { return oops("That isn't a GitHub address.", 0) }
    let mut headers: Vec<(String, String)> = [("accept", "*/*")].iter().filter(|_| !headers.iter().any(|h| h.0 == "accept")).chain(headers).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let mut at = url.to_string();
    for _ in 0..6 {
        let mut a = http::once(how.clone(), &at, &headers, body.clone().map(|(kind, b)| Body::Raw(kind, b)), wait).await.map_err(said)?;
        let status = a.status().as_u16();
        if let Some(to) = a.headers().get("location").and_then(|v| v.to_str().ok()).filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308)) {
            let next = Url::parse(&at).and_then(|u| u.join(to)).map(String::from).unwrap_or_default();
            if !allowed(&next) { return oops("GitHub sent the download somewhere else.", 0) }
            at = next;
            if status == 303 { (how, body) = (Method::GET, None) }
            // Where a file is kept needs no token, and must not be handed one.
            headers.retain(|(k, _)| k != "authorization");
            continue
        }
        let mut all = Vec::new();
        while let Some(p) = http::piece(&mut a, wait).await.map_err(said)? {
            if all.len() + p.as_ref().len() > most { return oops("GitHub's answer was bigger than expected.", 0) }
            all.extend_from_slice(p.as_ref());
        }
        return Ok(Got { status, headers: std::mem::take(a.headers_mut()), body: all })
    }
    oops("GitHub kept redirecting.", 0)
}

/// What a status means, for the person.
pub fn plainly(status: u16, said: &str, later: bool) -> String {
    let m = said.to_lowercase();
    match status {
        401 => "Sign in to GitHub again.",
        403 | 429 if later || m.contains("rate limit") => "GitHub asked to wait a minute. Try again shortly.",
        403 if m.contains("not accessible by integration") => "Sharing isn't set up on GitHub yet.",
        403 => "GitHub said no to that.",
        404 => "GitHub couldn't find it.",
        410 => "That's gone from GitHub.",
        422 => "GitHub didn't accept it. It may be too big.",
        500.. => "GitHub is having trouble. Try again in a bit.",
        _ => return format!("GitHub answered {status}."),
    }.into()
}

/// GitHub's own API. `path` has what is asked for in it already.
pub async fn api(how: Method, path: &str, token: &str, body: Option<&Value>, most: usize, wait: Duration) -> Result<Value, Oops> {
    let by = format!("Bearer {token}");
    let mut headers = vec![("accept", "application/vnd.github+json"), ("x-github-api-version", "2022-11-28")];
    if !token.is_empty() { headers.push(("authorization", &by)) }
    let a = send(how, &format!("https://api.github.com{path}"), &headers, body.map(|b| ("application/json", b.to_string().into_bytes())), most, wait).await?;
    let v = serde_json::from_slice::<Value>(&a.body).unwrap_or_default();
    if a.status >= 400 { return oops(plainly(a.status, &py::text_or_empty(&v["message"]), a.headers.contains_key("retry-after")), a.status) }
    Ok(v)
}
pub async fn get(path: &str, token: &str) -> Result<Value, Oops> { api(Method::GET, path, token, None, ANSWER, WAIT).await }

// ── Who is signed in ──

struct Now { state: &'static str, code: String, uri: String, until: f64, why: String, asking: Option<AbortHandle> }

pub struct GitHub { paths: Paths, now: Mutex<Now>, /** One at a time gets a new token: the old one is good once. */ turn: Turn<()>, /** How long a second is, which is less in the tests. */ pace: f64 }

async fn form(url: &str, fields: &[(&str, &str)]) -> Result<Value, Oops> {
    let body = fields.iter().map(|(k, v)| format!("{k}={}", py::quote(v, ""))).collect::<Vec<_>>().join("&");
    let a = send(Method::POST, url, &[("accept", "application/json")], Some(("application/x-www-form-urlencoded", body.into_bytes())), 64_000, WAIT).await?;
    match serde_json::from_slice::<Value>(&a.body) { Ok(v) if v.is_object() => Ok(v), _ => oops("GitHub's answer couldn't be read.", a.status) }
}

/// A file of the app's own, or nothing when it isn't there. Always read again: it may just have been written.
pub fn table(at: &Path) -> Value { fs::read(at).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
fn whole(v: &Value) -> i64 { py::int(v).unwrap_or(0) }

impl GitHub {
    pub fn new(paths: Paths) -> Self {
        let now = Now { state: "idle", code: String::new(), uri: String::new(), until: 0.0, why: String::new(), asking: None };
        GitHub { paths, now: Mutex::new(now), turn: Turn::default(), pace: std::env::var("LLMSELFBOT_WAITS").ok().and_then(|n| n.parse().ok()).unwrap_or(1.0) }
    }

    fn kept(&self) -> Value { table(&self.paths.config("github_auth.json")) }

    /// Who is signed in, as it can be shown: never the token.
    pub fn me(&self) -> Value {
        let k = self.kept();
        if !py::truthy(&k["token"]) { return json!({ "signed_in": false, "login": "", "id": 0, "avatar": "" }) }
        json!({ "signed_in": true, "login": py::text_or_empty(&k["login"]), "id": whole(&k["id"]), "avatar": py::text_or_empty(&k["avatar"]) })
    }

    pub fn status(&self) -> Value {
        let me = self.me();
        let n = lock(&self.now);
        json!({ "state": n.state, "user_code": n.code, "uri": n.uri, "expires_at": n.until, "reason": n.why, "me": me, "left": if n.state == "waiting" { (n.until - clock::now()).max(0.0) as i64 } else { 0 } })
    }

    fn set(&self, state: &'static str, why: &str) {
        let mut n = lock(&self.now);
        (n.state, n.why) = (state, why.into());
        n.code.clear();
        if matches!(state, "idle" | "asking") { n.uri.clear(); n.until = 0.0 }
    }

    /// A new code to type on GitHub, or the one that is still waiting.
    pub async fn start(self: &Arc<Self>, app: &str) -> Value {
        { let n = lock(&self.now); if n.state == "waiting" && n.until - clock::now() > 30.0 { drop(n); return self.status() } }
        self.set("asking", "");
        if app.is_empty() { self.set("failed", "Sharing isn't set up yet."); return self.status() }
        let got = match form(CODE, &[("client_id", app)]).await { Ok(v) => v, Err(e) => { self.set("failed", &e.why); return self.status() } };
        let (code, device) = (py::text_or_empty(&got["user_code"]), py::text_or_empty(&got["device_code"]));
        if got["error"] == "device_flow_disabled" { self.set("failed", "Sign-in with a code isn't turned on for this app yet."); return self.status() }
        if py::truthy(&got["error"]) || code.is_empty() || device.is_empty() { self.set("failed", "GitHub didn't give a code. Try again."); return self.status() }
        let or = |k: &str, n: i64| Some(whole(&got[k])).filter(|n| *n != 0).unwrap_or(n);
        let (every, until) = (or("interval", 5).max(5), clock::now() + or("expires_in", 900).max(60) as f64);
        let uri = Some(py::text_or_empty(&got["verification_uri"])).filter(|u| !u.is_empty()).unwrap_or(DEVICE.into());
        let mut n = lock(&self.now);
        if let Some(a) = n.asking.take() { a.abort() }
        // Held until it is written down: the first question is later than that.
        let (me, app) = (self.clone(), app.to_string());
        let asking = Some(spawn(async move { me.wait(&app, &device, every, until).await }).abort_handle());
        *n = Now { state: "waiting", code, uri, until, why: String::new(), asking };
        drop(n);
        self.status()
    }

    /// Asks whether the code was typed yet, as often as GitHub wants to be asked.
    async fn wait(&self, app: &str, device: &str, mut every: i64, until: f64) {
        while clock::now() < until {
            sleep(Duration::from_secs_f64(every as f64 * self.pace)).await;
            let ask = [("client_id", app), ("device_code", device), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
            let Ok(got) = form(TOKEN, &ask).await else { every = (every + 5).min(30); continue };
            match got["error"].as_str().unwrap_or("") {
                "" => {}
                "authorization_pending" => continue,
                "slow_down" => { every = Some(whole(&got["interval"])).filter(|n| *n > 0).unwrap_or(every + 5); continue }
                "expired_token" => break,
                "access_denied" => return self.set("denied", "It was turned down on GitHub."),
                _ => return self.set("failed", "GitHub didn't sign you in. Try again."),
            }
            let token = py::text_or_empty(&got["access_token"]);
            if token.is_empty() { continue }
            return match get("/user", &token).await {
                Ok(user) => { let kept = self.keep(app, &got, &user); if kept { self.set("done", "") } else { self.set("failed", "It couldn't be saved on this computer.") } }
                Err(e) => self.set("failed", &e.why),
            }
        }
        self.set("expired", "The code ran out. Get a new one.");
    }

    fn keep(&self, app: &str, got: &Value, user: &Value) -> bool {
        let (now, old) = (clock::now(), self.kept());
        let or = |a: &Value, b: &Value| if py::truthy(a) { a.clone() } else { b.clone() };
        let ends = |k: &str| Some(whole(&got[k])).filter(|n| *n != 0).map(|n| Value::from(now + n as f64));
        let kept = json!({
            "client_id": app, "token": py::text_or_empty(&got["access_token"]), "token_expires": ends("expires_in").unwrap_or(0.into()),
            "refresh": py::text_or_empty(&or(&got["refresh_token"], &old["refresh"])),
            "refresh_expires": ends("refresh_token_expires_in").unwrap_or_else(|| or(&old["refresh_expires"], &0.into())),
            "login": py::text_or_empty(&or(&user["login"], &old["login"])), "id": whole(&or(&user["id"], &old["id"])), "avatar": py::text_or_empty(&or(&user["avatar_url"], &old["avatar"])), "saved": now,
        });
        write_whole(&self.paths.config("github_auth.json"), serde_json::to_string_pretty(&kept).unwrap_or_default()).is_ok()
    }

    pub fn cancel(&self) -> Value {
        if let Some(a) = lock(&self.now).asking.take() { a.abort() }
        self.set("idle", "");
        self.status()
    }

    pub fn sign_out(&self) -> Value {
        self.cancel();
        let _ = fs::remove_file(self.paths.config("github_auth.json"));
        self.status()
    }

    /// A token that works now, "" when nobody is signed in. A new one is got first when it is about to run out.
    pub async fn token(&self) -> String {
        let _one = self.turn.lock().await;
        let k = self.kept();
        let (token, ends) = (py::text_or_empty(&k["token"]), py::float(&k["token_expires"]).unwrap_or(0.0));
        if token.is_empty() || ends == 0.0 || ends - clock::now() >= 60.0 { return token }
        self.renew(&k).await
    }

    /// GitHub said that this one is no good: a new one once, or else signed out.
    pub async fn refused(&self) {
        let _one = self.turn.lock().await;
        let k = self.kept();
        if py::truthy(&k["token"]) { self.renew(&k).await; }
    }

    async fn renew(&self, k: &Value) -> String {
        let (with, ends, app) = (py::text_or_empty(&k["refresh"]), py::float(&k["refresh_expires"]).unwrap_or(0.0), py::text_or_empty(&k["client_id"]));
        if with.is_empty() || ends != 0.0 && ends < clock::now() { self.sign_out(); return String::new() }
        // Not reached: still signed in, and tried again the next time.
        let Ok(got) = form(TOKEN, &[("client_id", &app), ("grant_type", "refresh_token"), ("refresh_token", &with)]).await else { return String::new() };
        let new = py::text_or_empty(&got["access_token"]);
        if py::truthy(&got["error"]) || new.is_empty() { self.sign_out(); return String::new() }
        self.keep(&app, &got, &json!({}));
        new
    }
}
