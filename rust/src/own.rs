//! Providers someone added themselves, next to the built-in ones (app/utils/ownproviders.py): anything that speaks OpenAI's
//! API. Each is a row in bot.providers; its key and its headers are secrets, and in .env.
use crate::{address::split, env::Env, py};
use indexmap::IndexMap;
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{net::IpAddr, sync::LazyLock};

pub const JOBS: [&str; 4] = ["chat", "vision", "stt", "tts"];
pub const MOST: usize = 30;

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(COLOR, r"^#[0-9a-fA-F]{6}$");
re!(HEADER, r"^[A-Za-z0-9!#$%&'*+.^_`|~-]{1,64}$");
re!(ID, r"^own-[a-z0-9]+(?:-[a-z0-9]+)*$");
re!(VERSION, r"/v\d+[a-z0-9]*(/|$)");

/// Ends people paste along with the address, straight from a provider's own example.
const TAILS: [&str; 7] = ["/chat/completions", "/completions", "/responses", "/embeddings", "/models", "/audio/speech", "/audio/transcriptions"];
/// Headers that are not a person's to set: they would break the request, or say it is somebody else's.
const TAKEN: [&str; 5] = ["host", "content-length", "content-type", "transfer-encoding", "connection"];

#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub id: String, pub name: String, pub base_url: String, pub jobs: Vec<String>, pub key_header: String, pub no_key: bool, pub models: Vec<String>, pub color: String }

impl Row {
    /// As it is kept in config.yaml.
    pub fn json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "base_url": self.base_url, "jobs": self.jobs, "key_header": self.key_header, "no_key": self.no_key, "models": self.models, "color": self.color })
    }
}

fn words(s: &str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ") }
fn cut(s: &str, n: usize) -> String { s.chars().take(n).collect() }

/// OWNMYSERVER for own-my-server: the name its lines in .env start with.
pub fn stem(id: &str) -> String { id.to_uppercase().chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).collect() }
pub fn key_line(id: &str) -> String { format!("{}_API_KEY", stem(id)) }
pub fn headers_line(id: &str) -> String { format!("{}_SECRET_HEADERS", stem(id)) }

/// own-my-server for "My server", never one in use, nor one whose lines in .env would be another's.
pub fn new_id<'a>(name: &str, taken: impl Iterator<Item = &'a str>) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() { if c.is_ascii_alphanumeric() { slug.push(c) } else if !slug.ends_with('-') { slug.push('-') } }
    let slug = cut(slug.trim_matches('-'), 32);
    let slug = match slug.trim_matches('-') { "" => "provider", s => s };
    let stems: Vec<String> = taken.map(stem).collect();
    // "-x2": a bare number would make own-ai2 and own-ai-2 the same name in .env.
    std::iter::once(format!("own-{slug}")).chain((2..).map(|n| format!("own-{slug}-x{n}"))).find(|id| !stems.contains(&stem(id))).unwrap_or_default()
}

/// This computer or one next to it, where a server rarely has a certificate.
pub fn on_this_network(host: &str) -> bool {
    let h = host.to_lowercase();
    if [".local", ".lan", ".home", ".internal"].iter().any(|e| h.ends_with(e)) || !h.contains(['.', ':']) { return true }
    match h.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        // 100.64.0.0/10 is Tailscale's, which encrypts everything itself.
        Ok(IpAddr::V4(ip)) => { let [a, b, ..] = ip.octets(); ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation() || a == 0 || a >= 240 || a == 100 && (64..128).contains(&b) || a == 198 && matches!(b, 18 | 19) }
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => false,
    }
}

/// Whether the key and every message would cross the internet unencrypted.
pub fn in_the_open(url: &str) -> bool { split(url).is_some_and(|u| u.scheme == "http" && !on_this_network(&u.host)) }

/// The address as it is kept, or what is wrong with it.
pub fn clean_url(raw: &str) -> Result<String, String> {
    let mut url = raw.trim().to_string();
    if url.is_empty() { return Err("The address is missing.".into()) }
    if url.contains(char::is_whitespace) { return Err("An address has no spaces in it.".into()) }
    if !url.contains("://") {
        let near = split(&format!("http://{url}")).is_none_or(|u| on_this_network(&u.host));
        url = format!("{}{url}", if near { "http://" } else { "https://" });
    }
    let Some(u) = split(&url) else { return Err("That is not an address.".into()) };
    if !matches!(u.scheme.as_str(), "http" | "https") { return Err("The address has to start with http:// or https://.".into()) }
    if u.host.is_empty() { return Err("That is not an address.".into()) }
    if u.names_someone() { return Err("Leave the key out of the address: it has its own box.".into()) }
    let path = u.path.trim_end_matches('/');
    let low = path.to_ascii_lowercase();
    let path = TAILS.iter().find(|t| low.ends_with(**t)).map_or(path, |t| &path[..path.len() - t.len()]);
    Ok(format!("{}://{}{}", u.scheme, u.at, path.trim_end_matches('/')))
}

pub type Headers = IndexMap<String, String>;

/// The headers out of what the form sent, or of their line in .env.
pub fn clean_headers<'a>(raw: impl Iterator<Item = (&'a String, String)>) -> Result<Headers, String> {
    let mut out = Headers::new();
    for (name, value) in raw {
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() { continue }
        if !HEADER.is_match(name) { return Err(format!("\"{}\" cannot be a header's name.", cut(name, 40))) }
        if TAKEN.contains(&name.to_lowercase().as_str()) { return Err(format!("{name} is set by the app itself.")) }
        if value.len() > 2000 || !value.bytes().all(|c| (32..127).contains(&c)) { return Err(format!("The value of {name} has something in it a header cannot hold.")) }
        out.insert(name.into(), value.into());
    }
    if out.len() > 20 { return Err("Twenty headers at most.".into()) }
    Ok(out)
}

/// The extra headers out of their line in .env. Broken by hand, there are none rather than an error per reply.
pub fn headers(env: &Env, id: &str) -> Headers {
    let kept: Map<String, Value> = env.get(&headers_line(id)).and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
    clean_headers(kept.iter().map(|(k, v)| (k, py::text(v)))).unwrap_or_default()
}

/// One provider as it is kept in config.yaml, or what is wrong, in words for the form.
pub fn clean(raw: &Value, id: &str) -> Result<Row, String> {
    let said = |k: &str| py::text_or_empty(&raw[k]);
    let name = cut(&words(&said("name")), 40);
    if name.is_empty() { return Err("Give it a name.".into()) }
    let wants = raw["jobs"].as_array().map_or(&[][..], Vec::as_slice);
    let jobs: Vec<String> = JOBS.iter().filter(|j| wants.iter().any(|w| w == *j)).map(|j| j.to_string()).collect();
    if jobs.is_empty() { return Err("Pick at least one thing it can do.".into()) }
    let mut header = said("key_header").trim().to_string();
    if !header.is_empty() && (!HEADER.is_match(&header) || TAKEN.contains(&header.to_lowercase().as_str())) { return Err(format!("\"{}\" cannot be a header's name.", cut(&header, 40))) }
    // Written out or not, the usual way is the usual way.
    if header.eq_ignore_ascii_case("authorization") { header.clear() }
    let typed: Vec<String> = match &raw["models"] { Value::String(s) => s.split(['\n', ',']).map(String::from).collect(), Value::Array(a) => a.iter().map(py::text).collect(), _ => Vec::new() };
    let mut models: Vec<String> = Vec::new();
    for m in typed.iter().map(|m| cut(&words(m), 200)).filter(|m| !m.is_empty()) { if models.len() < 200 && !models.contains(&m) { models.push(m) } }
    let color = said("color").trim().to_string();
    Ok(Row { id: id.into(), name, base_url: clean_url(&said("base_url"))?, jobs, key_header: header, no_key: py::truthy(&raw["no_key"]), models, color: if COLOR.is_match(&color) { color } else { String::new() } })
}

/// The ones in the settings. One written wrong by hand is left out, and does not take the others with it.
pub fn rows(raw: &Value) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for item in raw.as_array().into_iter().flatten() {
        let id = py::text_or_empty(&item["id"]);
        if out.len() >= MOST || !ID.is_match(&id) || out.iter().any(|r| stem(&r.id) == stem(&id)) { continue }
        if let Ok(r) = clean(item, &id) { out.push(r) }
    }
    out
}

/// Where its API may start: people paste the front page as often as the API's own address, so with no version in it /v1 is
/// tried too.
pub fn places(url: &str) -> Vec<String> {
    let versioned = split(url).is_some_and(|u| VERSION.is_match(u.path));
    std::iter::once(url.to_string()).chain((!versioned).then(|| format!("{url}/v1"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        for (raw, kept) in [("ai.example.com/v1/", "https://ai.example.com/v1"), ("localhost:8000", "http://localhost:8000"), ("192.168.1.4:1/v1/Chat/Completions?a=1#b", "http://192.168.1.4:1/v1"), ("HTTPS://Ai.example/x//", "https://Ai.example/x"),
                            ("100.100.1.1", "http://100.100.1.1"), ("8.8.8.8", "https://8.8.8.8"), ("[::1]:5/", "http://[::1]:5"), ("nas", "http://nas")] { assert_eq!(clean_url(raw).unwrap(), kept, "{raw}") }
        for (raw, why) in [("http://:p@h", "Leave the key"), ("http://h:x", "That is not"), ("ws://h", "The address has to"), (" ", "The address is")] { assert!(clean_url(raw).unwrap_err().starts_with(why), "{raw}") }
        assert!(in_the_open("http://ai.example.com/v1") && !in_the_open("https://ai.example.com") && !in_the_open("http://10.0.0.2") && in_the_open("http://100.128.0.1"));
        assert_eq!((places("https://a/b"), places("https://a/v1beta/x").len(), places("https://a/v1").len()), (vec!["https://a/b".to_string(), "https://a/b/v1".into()], 1, 1));
    }
    #[test]
    fn ids() {
        assert_eq!(new_id("  My --Server é!", [].into_iter()), "own-my-server");
        assert_eq!(new_id("AI 2", ["own-ai2", "own-ai-2-x2"].into_iter()), "own-ai-2-x3");
        assert_eq!(new_id("é", [].into_iter()), "own-provider");
    }
    #[test]
    fn by_hand() {
        let ok = json!({ "id": "own-a", "name": "A", "base_url": "h", "jobs": ["tts", "chat"] });
        let r = rows(&json!([{ "id": "own-A", "name": "x" }, 5, ok, { "id": "own-a", "name": "again" }, { "id": "own-b", "name": "no address", "jobs": ["chat"] }]));
        assert_eq!((r.len(), &r[0].jobs[..]), (1, &["chat".to_string(), "tts".into()][..]));
        let mut e = Env::new();
        e.insert("OWNA_SECRET_HEADERS".into(), r#"{"X-A": "1"}"#.into());
        assert_eq!(headers(&e, "own-a")["X-A"], "1");
        e.insert("OWNA_SECRET_HEADERS".into(), r#"{"Host": "1"}"#.into());
        assert!(headers(&e, "own-a").is_empty());
    }
}
