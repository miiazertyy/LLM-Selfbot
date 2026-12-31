//! Telegram's Bot API, asked directly: the messages the control bot is sent and those it answers with (mod.rs), and what the
//! Telegram page asks (page.rs). The bot's token is in every address, so no address is ever in what is said of a failure.
use crate::{ai::edged, http::{self, Body, Trouble}};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio::time::sleep;

const API: &str = "https://api.telegram.org";
/// The biggest file a bot is let have, and the biggest it may send.
pub const MOST: u64 = 50_000_000;

/// Telegram said no, or never answered (0). `later`: how long it asked to wait.
#[derive(Debug, Clone)]
pub struct Refused { pub status: u16, pub why: String, later: u64 }

impl Refused {
    /// The connection, and not something about what was asked.
    pub fn away(&self) -> bool { self.status == 0 || self.status >= 500 }
    fn unread(&self) -> bool { self.status == 400 && self.why.to_lowercase().contains("can't parse entities") }
}

fn trouble(t: Trouble) -> Refused { Refused { status: 0, why: if matches!(t, Trouble::Slow) { "Timed out".into() } else { t.why() }, later: 0 } }

/// A file that goes along: the field it is, its name, and what is in it.
pub type File = (&'static str, String, Arc<Vec<u8>>);

pub struct Bot { token: String }

impl Bot {
    pub fn new(token: &str) -> Self { Bot { token: token.into() } }

    async fn once(&self, method: &str, with: &Value, file: Option<&File>, wait: Duration) -> Result<Value, Refused> {
        let body = match file {
            None => Body::Json(with.to_string()),
            Some((field, name, data)) => {
                let fields: Vec<(&str, String)> = with.as_object().into_iter().flatten().map(|(k, v)| (&**k, v.as_str().map_or_else(|| v.to_string(), String::from))).collect();
                edged(&fields.iter().map(|(k, v)| (*k, &**v)).collect::<Vec<_>>(), field, name, "application/octet-stream", data)
            }
        };
        let got = http::ask(&format!("{API}/bot{}/{method}", self.token), &[], Some(body), wait).await.map_err(trouble)?;
        let mut v = got.json().unwrap_or_default();
        if v["ok"] == true { return Ok(v["result"].take()) }
        let status = v["error_code"].as_u64().map_or(got.status, |s| s as u16);
        Err(Refused { status, why: v["description"].as_str().map_or_else(|| format!("HTTP {}", got.status), String::from), later: v["parameters"]["retry_after"].as_u64().unwrap_or(0) })
    }

    /// One question. What it asks to wait for is waited for, once.
    pub async fn call(&self, method: &str, with: &Value, file: Option<&File>, wait: Duration) -> Result<Value, Refused> {
        match self.once(method, with, file, wait).await {
            Err(e) if e.status == 429 && (1..=60).contains(&e.later) => { sleep(Duration::from_secs(e.later)).await; self.once(method, with, file, wait).await }
            got => got,
        }
    }

    /// Something for a person to read. What Telegram can't read as Markdown, as a name with one _ in it, goes once more as it is.
    pub async fn say(&self, method: &str, mut with: Value, file: Option<&File>) -> Result<Value, Refused> {
        let wait = Duration::from_secs(if file.is_some() { 120 } else { 20 });
        match self.call(method, &with, file, wait).await {
            Err(e) if e.unread() => {
                let m = with.as_object_mut().expect("what is said has a name for each part");
                let mode = m.remove("parse_mode");
                if mode.is_some_and(|m| m == "MarkdownV2") { for k in ["text", "caption"] { if let Some(Value::String(t)) = m.get_mut(k) { *t = unescaped(t) } } }
                self.call(method, &with, file, wait).await
            }
            got => got,
        }
    }

    /// A file somebody sent.
    pub async fn file(&self, id: &str) -> Result<Vec<u8>, String> {
        let at = self.call("getFile", &json!({ "file_id": id }), None, Duration::from_secs(15)).await.map_err(|e| e.why)?;
        let path = at["file_path"].as_str().filter(|p| !p.contains("..")).ok_or("Telegram didn't say where the file is")?;
        let got = http::ask(&format!("{API}/file/bot{}/{path}", self.token), &[], None, Duration::from_secs(60)).await.map_err(|t| trouble(t).why)?;
        if got.status == 200 { Ok(got.body) } else { Err(format!("Telegram answered {}", got.status)) }
    }
}

const SPECIAL: &str = r"\_*[]()~`>#+-=|{}.!";

/// For MarkdownV2, where any of these means something.
pub fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() { if SPECIAL.contains(c) { out.push('\\') } out.push(c) }
    out
}
fn unescaped(text: &str) -> String {
    let (mut out, mut all) = (String::with_capacity(text.len()), text.chars().peekable());
    while let Some(c) = all.next() { if c != '\\' || !all.peek().is_some_and(|n| SPECIAL.contains(*n)) { out.push(c) } }
    out
}
/// For the older Markdown, which has only these.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() { if "_*`[".contains(c) { out.push('\\') } out.push(c) }
    out
}

/// Bold, code and so on, unless the mark is in it: Telegram has no way to write that.
pub fn marked(mark: char, text: &str) -> String { if text.is_empty() || text.contains(mark) { plain(text) } else { format!("{mark}{text}{mark}") } }

/// Buttons under a message: what each says, and what comes back when it is pressed.
pub fn buttons(all: Vec<(String, String)>) -> Value {
    json!({ "inline_keyboard": [all.into_iter().map(|(text, data)| json!({ "text": text, "callback_data": data })).collect::<Vec<_>>()] })
}

/// The parts of a message, those that are nothing left out.
pub fn parts<const N: usize>(all: [(&str, Value); N]) -> Value { all.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.to_string(), v)).collect::<Map<_, _>>().into() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown() {
        assert_eq!(escaped("a_b (1.5) \\ é"), "a\\_b \\(1\\.5\\) \\\\ é");
        assert_eq!(unescaped(&escaped("a_b (1.5) \\ é!")), "a_b (1.5) \\ é!");
        assert_eq!(unescaped("C:\\new"), "C:\\new");
        assert_eq!(plain("my_[best]*"), "my\\_\\[best]\\*");
    }
}
