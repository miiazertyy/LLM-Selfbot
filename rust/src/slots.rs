//! Adding, changing and taking out accounts (app/web/routes/account_routes.py). One is a set of numbered lines in .env, from 1
//! with no gap: taking out the second of three makes the third the second, and what is kept by its number moves with it.
//! A password or a token never comes back out, only whether there is one.
use crate::{accounts, address, config, db, env::{self, Env}, keys, paths::{Paths, write_whole}, personas, py, reply::{Answer, Done, No, no}, workers::Workers};
use serde_json::{Map, Value, json};
use std::{fs, sync::Arc, time::Duration};
use tokio::{runtime::Handle, task::spawn_blocking};

const MOST: usize = 50;

/// What an account of a platform is made of, from families.json: scripts/shared_tables.py writes it from the Python app's.
struct Kind(&'static str, &'static Value);
impl Kind {
    fn all() -> impl Iterator<Item = Kind> { keys::LISTS["slots"].as_object().into_iter().flatten().map(|(k, v)| Kind(k, v)) }
    fn named(id: &str) -> Result<Kind, No> { Kind::all().find(|k| k.0 == id).map_or_else(|| no(404, format!("unknown platform: {id}")), Ok) }
    /// Each field and what it is called in .env.
    fn fields(&self) -> impl Iterator<Item = (&'static str, &'static str)> { self.1["fields"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))) }
    fn secret(&self, field: &str) -> bool { self.1["secret"].as_array().is_some_and(|a| a.iter().any(|x| x == field)) }
    fn required(&self) -> &'static str { self.1["required"].as_str().unwrap_or("") }
    fn line(&self, field: &str, n: usize) -> String { format!("{}_{n}", self.1["fields"][field].as_str().unwrap_or("")) }
    fn get<'a>(&self, v: &'a Env, field: &str, n: usize) -> &'a str { v.get(&self.line(field, n)).map_or("", |v| v.trim()) }
    /// The shipped file has examples where real ones go: those are no accounts, and a new one takes their place.
    fn count(&self, v: &Env) -> usize { (1..).take_while(|n| !keys::example(self.get(v, self.required(), *n))).count() }
}

/// .env, with the lines from before accounts had numbers as the first one's.
fn read(p: &Paths) -> Env {
    let mut v = env::read(p);
    for (_, line) in Kind::all().flat_map(|k| k.fields().collect::<Vec<_>>()) {
        let Some(old) = v.shift_remove(line).filter(|o| !o.is_empty()) else { continue };
        let first = v.entry(format!("{line}_1")).or_default();
        if first.is_empty() { *first = old }
    }
    v
}

fn rows(p: &Paths, v: &Env) -> Value {
    let off = config::socials_off(p);
    Kind::all().filter(|k| !off.contains(&k.0)).flat_map(|k| (1..=k.count(v)).map(|n| {
        let mut row = Map::from_iter([("id".into(), format!("{}_{n}", k.0).into()), ("platform".into(), k.0.into()), ("index".into(), n.into())]);
        for (field, _) in k.fields() {
            let x = Some(k.get(v, field, n)).filter(|x| !keys::example(x)).unwrap_or("");
            if k.secret(field) { row.insert(format!("{field}_set"), (!x.is_empty()).into()); } else { row.insert(field.into(), x.into()); }
        }
        Value::Object(row)
    }).collect::<Vec<_>>()).collect()
}

pub fn list(p: &Paths) -> Answer { Ok(json!({ "slots": rows(p, &read(p)), "platforms": Kind::all().map(|k| k.0).collect::<Vec<_>>() }).into()) }

fn save(p: &Paths, v: &Env, mut answer: Value) -> Answer {
    if let Err(e) = env::write(p, v) { return no(500, e.to_string()) }
    answer["slots"] = rows(p, v);
    Ok(Done(answer, Some(json!({ "what": "env" }))))
}

fn all_of(s: &str, ok: impl Fn(u8) -> bool) -> bool { s.bytes().all(ok) }

/// What comes after `site` in a link, as far as it can be a name.
fn in_link<'a>(s: &'a str, site: &str, most: usize, ok: impl Fn(u8) -> bool) -> Option<&'a str> {
    let at = s.to_ascii_lowercase().find(site)? + site.len();
    let rest = &s[at..];
    let rest = rest.strip_prefix("#!/").unwrap_or(rest);
    let rest = rest.strip_prefix('@').unwrap_or(rest);
    Some(&rest[..rest.bytes().take(most).take_while(|c| ok(*c)).count()]).filter(|n| !n.is_empty())
}

/// An account's name the way it is kept, or nothing when that platform could not have given it. It names the folder its
/// sign-in is kept in, so nothing else may ever get there.
pub fn clean(platform: &str, name: &str) -> String {
    let name = name.trim();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let (name, ok) = match platform {
        "tiktok" => { let n = name.trim_start_matches('@').to_lowercase(); let ok = matches!(n.len(), 2..=24) && all_of(&n, |c| word(c) || c == b'.') && !all_of(&n, |c| c == b'.'); (n, ok) }
        "instagram" => { let n = name.trim_start_matches('@').to_lowercase(); let ok = matches!(n.len(), 1..=30) && all_of(&n, |c| word(c) || c == b'.') && !n.starts_with('.') && !n.ends_with('.'); (n, ok) }
        "x" => {
            let n = ["x.com/", "twitter.com/"].iter().find_map(|s| in_link(name, s, 15, word)).unwrap_or(name).trim_start_matches('@').trim_matches('/').to_lowercase();
            let ok = matches!(n.len(), 1..=15) && all_of(&n, word);
            (n, ok)
        }
        "reddit" => {
            let part = |c: u8| word(c) || c == b'-';
            let mut n = ["reddit.com/user/", "reddit.com/u/"].iter().find_map(|s| in_link(name, s, 20, part).filter(|n| n.len() > 2)).unwrap_or(name).trim_start_matches('@').trim_matches('/').to_lowercase();
            for start in ["u/", "user/"] { if let Some(rest) = n.strip_prefix(start) { n = rest.into() } }
            let n = n.trim_matches('/').to_string();
            let ok = matches!(n.len(), 3..=20) && all_of(&n, part);
            (n, ok)
        }
        "whatsapp" => { let n: String = name.chars().filter(char::is_ascii_digit).collect(); let ok = matches!(n.len(), 7..=20); (n, ok) }
        _ => (name.into(), matches!(name.len(), 3..=16) && all_of(name, word)),
    };
    if ok { name } else { String::new() }
}

/// A two-step key as it is shown beside the QR code, without its spaces.
fn totp(key: &str) -> Option<String> {
    let k = key.trim().to_uppercase().replace([' ', '-'], "");
    let k = k.trim_end_matches('=');
    (matches!(k.len(), 16..=64) && all_of(k, |c| c.is_ascii_uppercase() || matches!(c, b'2'..=b'7'))).then(|| k.into())
}

fn said(body: &Map<String, Value>, k: &str) -> String { body.get(k).map(py::text_or_empty).unwrap_or_default().trim().to_string() }

/// What was typed, each part the way it is kept, or why it can't be.
fn checked(platform: &str, body: &mut Map<String, Value>) -> Result<(), No> {
    match platform {
        "telegram" => return no(400, "A Telegram account is added by signing in, not by typing its details. Use Sign in on the Accounts page."),
        "imessage" => {
            body.shift_remove("relay");
            let server = said(body, "server");
            // An iPhone carries the messages itself: what it posts them to gets a secret of its own, never one sent in.
            if server.to_lowercase() == "phone" {
                for (k, v) in [("server", "phone".to_string()), ("password", String::new()), ("relay", secret())] { body.insert(k.into(), v.into()); }
            } else if !server.is_empty() {
                let Some(url) = address::bluebubbles(&server) else { return no(400, "That is not a BlueBubbles address. It looks like https://xyz.trycloudflare.com or 192.168.1.20:1234.") };
                body.insert("server".into(), url.into());
            }
            return Ok(());
        }
        "minecraft" => {
            let mut host = said(body, "host");
            if !host.is_empty() {
                if let Some((s, rest)) = host.split_once("://") && !s.is_empty() && all_of(s, |c| c.is_ascii_alphabetic()) { host = rest.into() }
                host = host.trim_end_matches('/').into();
                // "host:port", the way addresses are passed around.
                if host.matches(':').count() == 1 && let Some((h, port)) = host.clone().split_once(':') {
                    host = h.into();
                    if !port.is_empty() && said(body, "port").is_empty() { body.insert("port".into(), port.into()); }
                }
                let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
                if host.len() > 253 || !edge(host.chars().next()) || !edge(host.chars().last()) || !all_of(&host, |c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-')) {
                    return no(400, "That is not a server address. It looks like play.example.net or 192.168.1.20.");
                }
            }
            let port = said(body, "port");
            let number = port.parse::<u16>().ok().filter(|n| *n > 0 && all_of(&port, |c| c.is_ascii_digit()));
            if !port.is_empty() && number.is_none() { return no(400, "A port is a number from 1 to 65535.") }
            if let Some(auth) = body.get("auth") {
                let auth = match py::text_or_empty(auth) { a if a.is_empty() => "offline".into(), a => a.trim().to_lowercase() };
                if !matches!(auth.as_str(), "offline" | "microsoft") { return no(400, "It signs in either offline or with a Microsoft account.") }
                body.insert("auth".into(), auth.into());
            }
            if !host.is_empty() { body.insert("host".into(), host.into()); }
            if let Some(n) = number { body.insert("port".into(), n.to_string().into()); }
        }
        "discord" | "snapchat" => return Ok(()),
        _ => {}
    }
    let (name, key) = (said(body, "username"), said(body, "totp"));
    if !name.is_empty() {
        let name = clean(platform, &name);
        if name.is_empty() {
            return no(400, match platform {
                "tiktok" => "That is not a TikTok username.",
                "instagram" => "That is not an Instagram username.",
                "x" => "That is not an X handle. It is the @name, letters, digits and underscores, fifteen at most.",
                "reddit" => "That is not a Reddit username. It is the u/ name, letters, digits, underscores and hyphens, three to twenty.",
                "whatsapp" => "That is not a phone number. It needs its country code and no symbols.",
                _ => "A Minecraft name is 3 to 16 letters, digits or underscores.",
            });
        }
        body.insert("username".into(), name.into());
    }
    if !key.is_empty() && matches!(platform, "instagram" | "x" | "reddit") {
        let Some(key) = totp(&key) else {
            let who = accounts::platform(platform).map_or("", |p| p.name);
            return no(400, format!("That is not a 2FA key. It is the letters and digits {who} shows beside the QR code, like G54M E4E3 T37W 6IXH."));
        };
        body.insert("totp".into(), key.into());
    }
    Ok(())
}

/// Thirty-two letters nobody can guess.
fn secret() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the system's own random numbers");
    b.iter().map(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"[*b as usize & 63] as char).collect()
}

fn proxy(platform: &str, body: &Map<String, Value>) -> Result<(), No> { address::proxy_problem(&said(body, "proxy"), platform).map_or(Ok(()), |why| no(400, why)) }

/// Two with one name would share one sign-in, and play as the same player.
fn name_free(v: &Env, name: &str, but: usize) -> Result<(), No> {
    let taken = (1..).map_while(|n| v.get(&format!("MINECRAFT_USERNAME_{n}")).filter(|x| !x.is_empty()).map(|x| (n, x))).find(|(n, x)| *n != but && x.trim().to_lowercase() == name.to_lowercase());
    taken.map_or(Ok(()), |(n, _)| no(400, format!("{name} is already Minecraft account #{n}.")))
}

pub fn add(p: &Paths, platform: &str, body: &Value) -> Answer {
    let k = Kind::named(platform)?;
    let mut body = body.as_object().cloned().unwrap_or_default();
    checked(platform, &mut body)?;
    proxy(platform, &body)?;
    if said(&body, k.required()).is_empty() { return no(400, format!("{} is required", k.required())) }
    let _one = env::hold();
    let mut v = read(p);
    if platform == "minecraft" { name_free(&v, &said(&body, "username"), 0)? }
    let n = k.count(&v) + 1;
    if n > MOST { return no(400, "too many accounts") }
    for (field, _) in k.fields() { v.insert(k.line(field, n), said(&body, field)); }
    save(p, &v, json!({ "ok": true, "index": n }))
}

/// What an account has in .env, by its number. The first one's for 0, when there is one.
pub fn stored(p: &Paths, platform: &str, i: i64) -> Result<Map<String, Value>, No> {
    let (k, v) = (Kind::named(platform)?, read(p));
    let n = if i != 0 { there(&k, &v, i)? } else if k.count(&v) > 0 { 1 } else { return Ok(Map::new()) };
    Ok(k.fields().map(|(field, _)| (field.to_string(), k.get(&v, field, n).into())).collect())
}

/// Which account has this in that field.
pub fn whose(p: &Paths, platform: &str, field: &str, is: &str) -> Option<usize> { let (k, v) = (Kind::named(platform).ok()?, read(p)); (1..=k.count(&v)).find(|n| k.get(&v, field, *n) == is) }

/// Something that is done to what an account keeps its sign-in in. One that runs is stopped for that, and starts over.
pub async fn at_rest<T>(p: &Paths, w: &Arc<Workers>, platform: &'static str, name: &str, does: impl Future<Output = T>) -> T {
    let id = { let (p, name) = (p.clone(), name.to_string()); spawn_blocking(move || whose(&p, platform, "username", &name)).await.ok().flatten() }.map(|n| format!("{platform}_{n}"));
    let runs = id.filter(|id| w.running().as_array().is_some_and(|all| all.iter().any(|x| x == id.as_str())));
    if let Some(id) = &runs { w.stop(id).await; }
    let done = does.await;
    if let Some(id) = runs { w.start(id).await; }
    done
}

/// An account that just signed in, and the proxy it did that through: the next one, or the same one again, which is told by `by`.
pub fn signed_in(p: &Paths, platform: &str, by: &str, all: &[(&str, String)], proxy: &str) -> Result<(usize, Value), No> {
    let k = Kind::named(platform)?;
    let _one = env::hold();
    let mut v = read(p);
    let (count, who) = (k.count(&v), all.iter().find(|(field, _)| *field == by).map_or("", |(_, x)| x));
    let n = (1..=count).find(|n| k.get(&v, by, *n) == who).unwrap_or(count + 1);
    if n > MOST { return no(400, "too many accounts") }
    for (field, x) in all { v.insert(k.line(field, n), x.clone()); }
    if !proxy.is_empty() { v.insert(k.line("proxy", n), proxy.into()); }
    if let Err(e) = env::write(p, &v) { return no(500, e.to_string()) }
    Ok((n, rows(p, &v)))
}

fn there(k: &Kind, v: &Env, i: i64) -> Result<usize, No> { usize::try_from(i).ok().filter(|n| (1..=k.count(v)).contains(n)).map_or_else(|| no(404, "no such account"), Ok) }

/// A field that isn't sent, or a secret one sent empty, stays as it is: the page can change a proxy without knowing the token.
pub fn change(p: &Paths, w: &Arc<Workers>, platform: &str, i: i64, body: &Value) -> Answer {
    let k = Kind::named(platform)?;
    let mut body = body.as_object().cloned().unwrap_or_default();
    let was = read(p);
    let old = |field: &str| usize::try_from(i).map_or(String::new(), |n| k.get(&was, field, n).to_string());
    // One kept since before these were checked must not be in the way of the rest.
    if said(&body, "proxy") != old("proxy") { proxy(platform, &body)? }
    let renew = body.shift_remove("renew_relay").is_some_and(|r| py::truthy(&r));
    checked(platform, &mut body)?;
    if platform == "imessage" && !renew && old("server").to_lowercase() == "phone" && body.get("server").is_some_and(|s| s == "phone") { body.shift_remove("relay"); }
    let n = there(&k, &was, i)?;
    let name = said(&body, "username");
    if platform == "minecraft" && !name.is_empty() { name_free(&was, &name, n)? }
    // Its name is the name of the folder its sign-in is in: a new one takes that along, with the account stopped meanwhile.
    let id = format!("{platform}_{n}");
    let before = clean(platform, &old("username"));
    let mut again = false;
    if matches!(platform, "tiktok" | "reddit") && !name.is_empty() && !before.is_empty() && before != name {
        again = w.running().as_array().is_some_and(|a| a.iter().any(|x| x == id.as_str()));
        Handle::current().block_on(w.stop(&id));
        if let Err(why) = move_profile(p, platform, &before, &name) {
            if again { Handle::current().block_on(w.start(id)); }
            return Err(why);
        }
    }
    let done = (|| {
        let _one = env::hold();
        let mut v = read(p);
        there(&k, &v, i)?;
        for (field, _) in k.fields() {
            if !body.contains_key(field) { continue }
            let new = said(&body, field);
            if new.is_empty() && (field == k.required() || k.secret(field)) { continue }
            v.insert(k.line(field, n), new);
        }
        save(p, &v, json!({ "ok": true }))
    })();
    if again { Handle::current().block_on(w.start(id)); }
    done
}

pub fn profile(p: &Paths, platform: &str, name: &str) -> std::path::PathBuf { p.config(&format!("{platform}-{name}-{}", if platform == "whatsapp" { "auth" } else { "profile" })) }

/// Nothing to move is fine. Chrome can hold on to its folder a few seconds longer than its account runs.
fn move_profile(p: &Paths, platform: &str, old: &str, new: &str) -> Result<(), No> {
    let (from, to) = (profile(p, platform, old), profile(p, platform, new));
    if !from.exists() { return Ok(()) }
    if to.exists() { return no(409, if platform == "reddit" { format!("There is already a Reddit profile for u/{new}, so neither was touched.") } else { format!("There is already a TikTok profile for @{new}, so neither was touched.") }) }
    let mut tries = 0;
    while let Err(e) = fs::rename(&from, &to) {
        tries += 1;
        if tries == 8 { return no(409, format!("Its browser profile is still in use ({}); stop the account and try again.", e.kind())) }
        std::thread::sleep(Duration::from_secs(2));
    }
    // Only a copy of what is in the profile.
    if platform == "tiktok" { let _ = fs::rename(p.config(&format!("tiktok-{old}-cookies.json")), p.config(&format!("tiktok-{new}-cookies.json"))); }
    Ok(())
}

pub fn remove(p: &Paths, w: &Arc<Workers>, platform: &str, i: i64) -> Answer {
    let k = Kind::named(platform)?;
    let v = read(p);
    let (n, total) = (there(&k, &v, i)?, k.count(&v));
    // This one and those that move up a number are stopped first, all at once: what one still running writes down would end up another's.
    Handle::current().block_on(async {
        let mut each = tokio::task::JoinSet::new();
        for id in (n..=total).map(|n| format!("{platform}_{n}")) { let w = w.clone(); each.spawn(async move { w.stop(&id).await }); }
        each.join_all().await;
    });
    let (name, done) = {
        let _one = env::hold();
        let mut v = read(p);
        there(&k, &v, i)?;
        let name = if k.required() == "username" { clean(platform, k.get(&v, "username", n)) } else { String::new() };
        let total = k.count(&v);
        for (field, _) in k.fields() {
            for n in n..total { let next = v.get(&k.line(field, n + 1)).cloned().unwrap_or_default(); v.insert(k.line(field, n), next); }
            v.shift_remove(&k.line(field, total));
        }
        (name, save(p, &v, json!({ "ok": true }))?)
    };
    moved_up(p, platform, n as u32, total as u32);
    // Its sign-in goes too: nothing should keep that once the account is gone.
    if !name.is_empty() && matches!(platform, "tiktok" | "instagram" | "x" | "reddit" | "whatsapp") {
        let _ = fs::remove_dir_all(profile(p, platform, &name));
        if platform == "tiktok" { let _ = fs::remove_file(p.config(&format!("tiktok-{name}-cookies.json"))); }
    }
    Ok(done)
}

/// What is kept by an account's number, after number `gone` of `total` went.
fn moved_up(p: &Paths, platform: &str, gone: u32, total: u32) {
    let Some(on) = accounts::platform(platform) else { return };
    db::account_gone(p, on.table, gone);
    personas::account_gone(p, platform, gone);
    config::account_gone(p, platform, gone);
    let stem = on.stem();
    const PARTS: [&str; 8] = [".json", ".webp", ".png", ".jpg", "_bg.json", "_bg.webp", "_bg.png", "_bg.jpg"];
    for part in PARTS { let _ = fs::remove_file(p.config(&format!("{stem}_{gone}{part}"))); }
    for n in gone + 1..=total {
        let (old, new) = (format!("{stem}_{n}"), format!("{stem}_{}", n - 1));
        for part in PARTS { let _ = fs::rename(p.config(&format!("{old}{part}")), p.config(&format!("{new}{part}"))); }
        // The names of its pictures are in it.
        let who = p.config(&format!("{new}.json"));
        let Some(mut kept) = (platform != "discord").then(|| fs::read(&who).ok()).flatten().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object) else { continue };
        for key in ["picture", "background"] {
            if let Some(rest) = kept[key].as_str().and_then(|f| f.strip_prefix(&old)).filter(|r| r.starts_with(['.', '_'])).map(String::from) { kept[key] = format!("{new}{rest}").into() }
        }
        let _ = write_whole(&who, py::json(&kept));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_the_way_they_are_kept() {
        for (on, given, want) in [
            ("tiktok", " @@Made.Up_1 ", "made.up_1"), ("tiktok", "..", ""), ("tiktok", "a", ""), ("tiktok", "a/b", ""), ("instagram", "@a.b", "a.b"), ("instagram", ".a", ""), ("instagram", "é", ""),
            ("x", "https://x.com/Theo_Wav/status/1", "theo_wav"), ("x", "https://Twitter.com/#!/@abc?s=1", "abc"), ("x", "@/ab/", "ab"), ("x", "@ab/", "ab"), ("x", "sixteen_letters_", ""), ("x", "../x", ""),
            ("reddit", "https://www.reddit.com/user/Theo-Wav/", "theo-wav"), ("reddit", "/u/abc", "abc"), ("reddit", "U/Abc", "abc"), ("reddit", "ab", ""), ("reddit", "a.b.c", ""),
            ("whatsapp", "+33 6 12 34 56 78", "33612345678"), ("whatsapp", "123", ""), ("minecraft", "Made_Up", "Made_Up"), ("minecraft", "made up", ""), ("minecraft", "ab", ""),
        ] { assert_eq!(clean(on, given), want, "{on} {given}") }
        assert_eq!(totp(" g54m e4e3-t37w 6ixh== ").as_deref(), Some("G54ME4E3T37W6IXH"));
        assert_eq!((totp("G54M"), totp("G54M E4E3 T37W 6IX1")), (None, None));
    }
    #[test]
    fn a_secret_of_its_own() { let (a, b) = (secret(), secret()); assert!(a != b && a.len() == 32 && !a.contains(['=', '+', '/'])) }
}
