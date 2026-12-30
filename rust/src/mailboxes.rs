//! The mailboxes in Settings that sign-in codes are read from (app/web/routes/mail_routes.py; reading them is mail.rs). One is kept
//! only once it really opened, and its password never comes back out. Where a mailbox is reached is found from its address alone.
use crate::{env, http::{self, Got}, mail::{self, Imap, Mailbox}, paths::Paths, py, reply::{Answer, Done, no}};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{sync::LazyLock, time::Duration};
use tokio::task::spawn_blocking;

/// The mail services nearly everybody has, and whose mail servers are whose.
static KNOWN: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("mail.json")).expect("mail.json"));
const WAIT: Duration = Duration::from_secs(8);

/// How one is reached: its server (none when no mail app can), what it wants instead of the usual password, and how that was found.
struct Way { server: String, note: String, found: String }
impl Way {
    fn new(server: impl Into<String>, note: &str, found: &str) -> Way { Way { server: server.into(), note: note.into(), found: found.into() } }
    fn put(&self, into: Value) -> Value {
        let Value::Object(mut m) = into else { return into };
        m.extend([("server", &self.server), ("note", &self.note), ("found", &self.found)].map(|(k, v)| (k.into(), v.as_str().into())));
        Value::Object(m)
    }
}

pub fn list(p: &Paths) -> Answer {
    let last = mail::last(p);
    let all: Vec<_> = mail::boxes(p).iter().map(|b| json!({ "index": b.n, "address": b.address, "server": b.server, "has_password": !b.password.is_empty(), "last": last[b.address.to_lowercase()] })).collect();
    Ok(json!({ "mailboxes": all }).into())
}

pub async fn add(p: &Paths, body: &Value) -> Answer {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^@\s]+@[^@\s]+\.[^@\s]+$").unwrap());
    static SERVER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9.-]+(:\d{2,5})?$").unwrap());
    let of = |k: &str| py::text_or_empty(&body[k]);
    let (address, password, server) = (of("address").trim().to_string(), of("password"), of("server").trim().to_string());
    if !ADDRESS.is_match(&address) { return no(400, "That is not an email address.") }
    if password.is_empty() { return no(400, "Put in its password.") }
    if !server.is_empty() && !SERVER.is_match(&server) { return no(400, "A server looks like imap.example.com or imap.example.com:993.") }
    let here = |p: &Paths| mail::boxes(p).iter().any(|b| b.address.to_lowercase() == address.to_lowercase());
    if here(p) { return no(400, "That mailbox is here already.") }
    let way = if server.is_empty() { discover(&address).await } else { Way::new(server, "", "you") };
    if let Err(why) = opens(&way, &address, &password).await { return Ok(way.put(json!({ "ok": false, "reason": why })).into()) }
    let _one = env::hold();
    // Opening it took a while: it can have been put in meanwhile, from another page.
    if here(p) { return no(400, "That mailbox is here already.") }
    let taken: Vec<_> = mail::boxes(p).iter().map(|b| b.n).collect();
    let Some(n) = (1..100).find(|n| !taken.contains(n)) else { return no(400, "There are 99 mailboxes here already.") };
    let mut all = env::read(p);
    for (k, v) in [("MAIL", &address), ("MAIL_PASSWORD", &password), ("MAIL_SERVER", &way.server)] { all.insert(format!("{k}_{n}"), v.clone()); }
    if let Err(e) = env::write(p, &all) { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true, "index": n, "server": way.server, "found": way.found, "note": way.note }), Some(json!({ "what": "env" }))))
}

/// Opens one again, to see that it still lets the app in.
pub async fn test(p: &Paths, n: i64) -> Answer {
    let Some(b) = mail::boxes(p).into_iter().find(|b| b.n as i64 == n) else { return no(404, "There is no such mailbox.") };
    let way = if b.server.is_empty() { discover(&b.address).await } else { Way::new(b.server, "", "you") };
    Ok(way.put(match opens(&way, &b.address, &b.password).await { Ok(()) => json!({ "ok": true }), Err(why) => json!({ "ok": false, "reason": why }) }).into())
}

pub fn remove(p: &Paths, n: i64) -> Answer {
    let _one = env::hold();
    let mut all = env::read(p);
    let gone = ["MAIL", "MAIL_PASSWORD", "MAIL_SERVER"].map(|k| all.shift_remove(&format!("{k}_{n}")).is_some());
    if !gone.contains(&true) { return no(404, "There is no such mailbox.") }
    if let Err(e) = env::write(p, &all) { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true }), Some(json!({ "what": "env" }))))
}

/// Opens it once. Why not, in words.
async fn opens(way: &Way, address: &str, password: &str) -> Result<(), String> {
    if way.server.is_empty() { return Err(if way.note.is_empty() { "There is no way in to that mailbox for a mail app.".into() } else { way.note.clone() }) }
    let b = Mailbox { n: 0, address: address.into(), password: password.into(), server: way.server.clone() };
    spawn_blocking(move || Imap::open(&b).map(|mut c| { c.inbox(); c.close() })).await.unwrap_or_else(|_| Err("It could not be opened.".into()))
}

// Finding where it is

/// Its server, from the address: a service everybody knows, what its domain says itself, or where the domain's mail goes.
async fn discover(address: &str) -> Way {
    let domain = address.rsplit('@').next().unwrap_or("").trim().to_lowercase();
    if let Some(way) = known(&domain, "known") { return way }
    let q = py::quote(address, "/");
    for (url, how) in [(format!("https://autoconfig.thunderbird.net/v1.1/{domain}"), "Thunderbird's list"), (format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={q}"), "its own settings"),
                       (format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={q}"), "its own settings")] {
        if let Some(server) = settings(&url, &domain).await { return Way::new(server, "", how) }
    }
    for host in goes_to(&domain).await {
        for pair in KNOWN["goes_to"].as_array().into_iter().flatten() {
            if pair[0].as_str().is_some_and(|part| host.contains(part)) && let Some(way) = known(pair[1].as_str().unwrap_or(""), "where its mail goes") { return way }
        }
        let mut parts: Vec<_> = host.rsplit('.').take(2).collect();
        parts.reverse();
        if let Some(server) = settings(&format!("https://autoconfig.thunderbird.net/v1.1/{}", parts.join(".")), &domain).await { return Way::new(server, "", "where its mail goes") }
    }
    Way::new(format!("imap.{domain}:993"), "", "a guess")
}

fn known(domain: &str, how: &str) -> Option<Way> {
    let s = KNOWN["services"].as_array()?.iter().find(|s| s["domains"].as_array().is_some_and(|d| d.iter().any(|d| d == domain)))?;
    Some(Way::new(s["server"].as_str()?, s["note"].as_str()?, how))
}

async fn page(url: &str, headers: &[(String, String)]) -> Option<Got> { http::settings(url, headers, WAIT).await.ok().filter(|a| a.status == 200) }

/// The mail server a page of settings names, the way Thunderbird reads them.
async fn settings(url: &str, domain: &str) -> Option<String> { named(&String::from_utf8_lossy(&page(url, &[]).await?.body), domain) }

fn named(text: &str, domain: &str) -> Option<String> {
    static ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<incomingServer type="imap">(.*?)</incomingServer>"#).unwrap());
    static PARTS: LazyLock<[Regex; 3]> = LazyLock::new(|| [r"<hostname>\s*([^<\s]+)\s*</hostname>", r"<port>\s*(\d+)\s*</port>", r"<socketType>\s*(\w+)\s*</socketType>"].map(|r| Regex::new(r).unwrap()));
    let mut best = None;
    for block in ONE.captures_iter(text) {
        let [host, port, how] = [0, 1, 2].map(|i| PARTS[i].captures(&block[1]).map(|c| c[1].to_string()));
        let Some(host) = host else { continue };
        let server = format!("{}:{}", host.replace("%EMAILDOMAIN%", domain), port.as_deref().unwrap_or("993"));
        if how.is_some_and(|h| h.eq_ignore_ascii_case("ssl")) { return Some(server) }
        best = best.or(Some(server));
    }
    best
}

/// Who handles the domain's mail, the first to try first. DNS is asked over HTTPS.
async fn goes_to(domain: &str) -> Vec<String> {
    for url in [format!("https://cloudflare-dns.com/dns-query?name={domain}&type=MX"), format!("https://dns.google/resolve?name={domain}&type=MX")] {
        let Some(a) = page(&url, &[("accept".into(), "application/dns-json".into())]).await else { continue };
        let all: Map<String, Value> = serde_json::from_slice(&a.body).unwrap_or_default();
        let mut found: Vec<(u32, String)> = all.get("Answer").and_then(Value::as_array).into_iter().flatten().filter_map(|a| {
            let said = py::text_or_empty(&a["data"]);
            let [first, host] = said.split_whitespace().collect::<Vec<_>>()[..] else { return None };
            Some((first.parse().ok()?, host.trim_end_matches('.').to_lowercase()))
        }).collect();
        found.sort();
        if !found.is_empty() { return found.into_iter().map(|(_, h)| h).collect() }
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_settings() {
        let one = |inside: &str| format!("<clientConfig><incomingServer type=\"pop3\"><hostname>pop.a.example</hostname></incomingServer><incomingServer type=\"imap\">{inside}</incomingServer></clientConfig>");
        let said = |t: &str| named(t, "a.example");
        assert_eq!(said(&one("\n <hostname> imap.%EMAILDOMAIN% </hostname><port>143</port><socketType>STARTTLS</socketType>")).unwrap(), "imap.a.example:143");
        assert_eq!(said(&(one("<hostname>b</hostname><port>143</port><socketType>plain</socketType>") + &one("<hostname>c</hostname><port>993</port><socketType>SSL</socketType>"))).unwrap(), "c:993");
        assert_eq!(said(&one("<hostname>b</hostname>")).unwrap(), "b:993");
        assert_eq!([said(&one("<port>993</port>")), said("<html>")], [None, None]);
    }

    #[test]
    fn the_ones_everybody_has() {
        assert_eq!(known("gmail.com", "").unwrap().server, "imap.gmail.com:993");
        assert!(known("proton.me", "").unwrap().server.is_empty() && known("a.example", "").is_none());
    }
}
