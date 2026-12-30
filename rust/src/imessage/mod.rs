//! iMessage through a Mac that is signed in to it (app/platforms/snapchat/bluebubbles.js). iMessage only runs on Apple's own
//! machines, so the Mac runs BlueBubbles Server, which gives what is in its Messages over HTTP, and says what comes in over a
//! WebSocket (feed.rs).
pub mod feed;
pub mod what;

use crate::{address, ai::edged, http::{self, Body, Method, Response, Trouble}, py};
use serde_json::{Value, json};
use std::time::Duration;

pub struct Mac { pub base: String, password: String }

/// Why it wouldn't, or wasn't there. `password`: that is what was refused.
#[derive(Clone, Debug)]
pub struct No { pub why: String, pub password: bool }
type Got = Result<Value, No>;

/// Why nothing answered, in words.
pub fn why(t: Trouble) -> String {
    let said = t.why();
    let has = |all: &[&str]| all.iter().any(|w| said.to_lowercase().contains(w));
    if matches!(t, Trouble::Slow) { "it did not answer in time".into() }
    else if has(&["certificate", "ssl", "tls"]) { "its HTTPS certificate was refused".into() }
    else if has(&["name or service not known", "failed to lookup", "no such host", "nodename", "dns"]) { "that address does not exist".into() }
    else if has(&["refused", "10061"]) { "nothing is listening there (is BlueBubbles Server running on the Mac?)".into() }
    else if has(&["reset", "10054", "connection closed", "broken pipe"]) { "the connection was cut".into() }
    else { said }
}

/// A tunnel of ngrok's puts a page of its own before a browser. This isn't one.
pub fn headers() -> [(String, String); 1] { [("ngrok-skip-browser-warning".into(), "1".into())] }

/// How something is sent: by Apple's own means, or by the Private API, which more can be done with.
#[derive(Clone, Copy, PartialEq)]
pub enum By { Script, Private }
impl By { fn name(self) -> &'static str { if self == By::Script { "apple-script" } else { "private-api" } } }

/// A line to send. `temp`: what the Mac calls it until it has gone.
pub struct Line<'a> { pub chat: &'a str, pub words: &'a str, pub by: By, pub temp: &'a str, pub answers: &'a str, pub effect: &'a str }

fn refused(status: u16, said: &Value) -> No {
    let why = [&said["error"]["error"], &said["error"]["message"], &said["message"]].into_iter().find(|v| py::truthy(v)).map_or_else(|| format!("it answered {status}"), py::text);
    No { why, password: status == 401 }
}

impl Mac {
    pub fn new(server: &str, password: &str) -> Option<Mac> { Some(Mac { base: address::bluebubbles(server)?, password: password.into() }) }

    /// What it is called on its card. Its password is never in it.
    pub fn host(&self) -> &str {
        let (secure, rest) = self.base.strip_prefix("https://").map_or((false, self.base.strip_prefix("http://").unwrap_or(&self.base)), |r| (true, r));
        let host = rest.split('/').next().unwrap_or(rest);
        host.strip_suffix(if secure { ":443" } else { ":80" }).unwrap_or(host)
    }

    /// The password goes in the address, which is how BlueBubbles takes it.
    fn place(&self, path: &str, with: &[(&str, &str)]) -> String {
        let more: String = with.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("&{k}={}", py::quote(v, ""))).collect();
        format!("{}/{path}?password={}{more}", self.base, py::quote(&self.password, ""))
    }
    fn gone(&self, t: Trouble) -> No { No { why: format!("{} did not answer: {}", self.host(), why(t)), password: false } }

    async fn call(&self, how: Method, path: &str, with: &[(&str, &str)], body: Option<Body>, secs: u64) -> Got {
        let got = http::ask_as(how, &self.place(&format!("api/v1/{path}"), with), &headers(), body, Duration::from_secs(secs)).await.map_err(|t| self.gone(t))?;
        let mut said = got.json().unwrap_or_default();
        if got.status < 400 && py::int(&said["status"]).unwrap_or(0) < 400 { Ok(said["data"].take()) } else { Err(refused(got.status, &said)) }
    }
    async fn get(&self, path: &str, with: &[(&str, &str)], secs: u64) -> Got { self.call(Method::GET, path, with, None, secs).await }
    async fn post(&self, path: &str, body: Value, secs: u64) -> Got { self.call(Method::POST, path, &[], Some(Body::Json(body.to_string())), secs).await }

    pub async fn ping(&self) -> Got { self.get("ping", &[], 15).await }
    /// os_version, server_version, private_api, helper_connected, detected_imessage…
    pub async fn info(&self) -> Got { self.get("server/info", &[], 20).await }
    pub async fn chat(&self, guid: &str) -> Got { self.get(&format!("chat/{}", py::quote(guid, "")), &[("with", "participants")], 30).await }
    pub async fn message(&self, guid: &str) -> Got { self.get(&format!("message/{}", py::quote(guid, "")), &[("with", "chats,attachment,handle")], 30).await }
    /// The last ones of a chat, the newest first.
    pub async fn last(&self, chat: &str, most: usize) -> Got { self.get(&format!("chat/{}/message", py::quote(chat, "")), &[("limit", &most.to_string()), ("sort", "DESC"), ("with", "attachment,handle")], 30).await }
    /// Those of every chat since then (ms), the oldest first.
    pub async fn since(&self, at: f64) -> Got { self.post("message/query", json!({ "after": at.max(0.0) as i64, "limit": 200, "sort": "ASC", "with": ["chat", "chat.participants", "attachment", "handle"] }), 30).await }

    pub async fn say(&self, l: &Line<'_>) -> Got {
        let mut body = json!({ "chatGuid": l.chat, "message": l.words, "method": l.by.name(), "tempGuid": l.temp });
        if !l.answers.is_empty() { body["selectedMessageGuid"] = l.answers.into(); body["partIndex"] = 0.into(); }
        if !l.effect.is_empty() { body["effectId"] = l.effect.into() }
        self.post("message/text", body, 120).await
    }
    /// A picture, or an MP3 as a voice message, which BlueBubbles makes Apple's own.
    pub async fn send(&self, l: &Line<'_>, kind: &str, voice: bool, file: &[u8]) -> Got {
        let mut with = vec![("chatGuid", l.chat), ("name", l.words), ("method", l.by.name()), ("tempGuid", l.temp)];
        if voice { with.push(("isAudioMessage", "true")) }
        self.call(Method::POST, "message/attachment", &[], Some(edged(&with, "attachment", l.words, kind, file)), 180).await
    }
    /// "love", or "-love" to take it back.
    pub async fn react(&self, chat: &str, on: &str, what: &str) -> Got { self.post("message/react", json!({ "chatGuid": chat, "selectedMessageGuid": on, "reaction": what, "partIndex": 0 }), 90).await }
    pub async fn edit(&self, guid: &str, new: &str) -> Got { self.post(&format!("message/{}/edit", py::quote(guid, "")), json!({ "editedMessage": new, "backwardsCompatibilityMessage": format!("Edited to “{new}”"), "partIndex": 0 }), 90).await }
    pub async fn unsend(&self, guid: &str) -> Got { self.post(&format!("message/{}/unsend", py::quote(guid, "")), json!({ "partIndex": 0 }), 90).await }
    /// The dots.
    pub async fn typing(&self, chat: &str, on: bool) -> Got { self.call(if on { Method::POST } else { Method::DELETE }, &format!("chat/{}/typing", py::quote(chat, "")), &[], None, 15).await }
    pub async fn seen(&self, chat: &str) -> Got { self.call(Method::POST, &format!("chat/{}/read", py::quote(chat, "")), &[], None, 20).await }
    /// A conversation with somebody new.
    pub async fn begin(&self, who: &str, words: &str, by: By, temp: &str, service: &str) -> Got {
        self.post("chat/new", json!({ "addresses": [who], "method": by.name(), "tempGuid": temp, "service": service, "message": words }), 120).await
    }
    /// Whether somebody has iMessage. Only an SMS reaches them otherwise.
    pub async fn has_it(&self, who: &str) -> Option<bool> { self.get("handle/availability/imessage", &[("address", who)], 30).await.ok()?["available"].as_bool() }

    /// A photo, voice message or video, for this computer to open (a HEIC as a JPEG), still to be read.
    pub async fn file(&self, guid: &str, width: &str) -> Result<Response, No> {
        let a = http::start(&self.place(&format!("api/v1/attachment/{}/download", py::quote(guid, "")), &[("original", "false"), ("width", width)]), &headers(), Duration::from_secs(120)).await.map_err(|t| self.gone(t))?;
        if a.status().is_success() { return Ok(a) }
        let status = a.status().as_u16();
        let said = http::whole(a, 64 << 10, Duration::from_secs(15)).await.ok().and_then(|got| got.json().ok()).unwrap_or_default();
        Err(refused(status, &said))
    }
    /// The address book, each person's picture with it.
    pub async fn people(&self) -> Got { self.get("contact", &[("extraProperties", "contactImageThumbnail")], 60).await }
    /// The account's own name and picture.
    pub async fn own_card(&self) -> Got { self.get("icloud/contact", &[], 30).await }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn where_it_is() {
        let m = |s: &str| Mac::new(s, "a b&c").unwrap();
        assert_eq!(["192.168.1.20", "https://x.trycloudflare.com/", "http://mac.local:80/api/v1", "https://a.example:8443/bb/"].map(|s| m(s).host().to_string()), ["192.168.1.20:1234", "x.trycloudflare.com", "mac.local", "a.example:8443"]);
        assert_eq!(m("https://a.example/bb").place("api/v1/ping", &[("q", "+1;-"), ("none", "")]), "https://a.example/bb/api/v1/ping?password=a%20b%26c&q=%2B1%3B-");
        assert!(Mac::new("ftp://x", "").is_none());
    }
}
