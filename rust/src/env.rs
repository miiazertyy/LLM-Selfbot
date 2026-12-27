//! config/.env: read and written like app/web/envfile.py does, comments, blank lines and order kept, and the list of
//! everything that can be in it (app/web/routes/env_routes.py).
use crate::{paths::{Paths, write_whole}, py, reply::{Answer, Done, no}};
use indexmap::IndexMap;
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io, sync::{LazyLock, Mutex, MutexGuard}};

pub type Env = IndexMap<String, String>;

static SECRET: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(
    r"^(DISCORD_TOKEN(?:_\d+)?|(?:DISCORD|SNAP|TIKTOK|INSTAGRAM|X|REDDIT|WHATSAPP|TELEGRAM|MINECRAFT)_PROXY(?:_\d+)?|GROQ_API_KEY(?:_\d+)?|",
    r"[A-Z][A-Z0-9_]*_API_KEY(?:_\d+)?|",
    r"TELEGRAM_BOT_TOKEN|TELEGRAM_SESSION(?:_\d+)?|TELEGRAM_API_HASH(?:_\d+)?|SNAP_PASSWORD(?:_\d+)?|",
    r"[A-Z0-9_]*(?:PASSWORD|TOTP|SECRET|TOKEN)[A-Z0-9_]*)$")).unwrap());
static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(DISCORD_TOKEN|(?:DISCORD|SNAP|TIKTOK|INSTAGRAM|X|REDDIT|WHATSAPP|TELEGRAM|MINECRAFT)_PROXY|SNAP_USERNAME|SNAP_PASSWORD)(_\d+)?$").unwrap());
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap());

/// Reading, changing and writing is one step: two changes at once must not lose one.
pub fn hold() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn secret(k: &str) -> bool { SECRET.is_match(k) }

/// What the page may see of a secret.
pub fn mask(v: &str) -> String {
    let c: Vec<char> = v.chars().collect();
    if v.trim().is_empty() { return String::new() }
    if c.len() <= 8 { return "••••".into() }
    c[..4].iter().chain(&['…']).chain(&c[c.len() - 4..]).collect()
}

/// Lines as Python splits them.
fn lines(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = text.split(['\n', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}']).flat_map(|l| l.strip_suffix('\r').unwrap_or(l).split('\r')).collect();
    if out.last() == Some(&"") { out.pop(); }
    out
}

fn pair(line: &str) -> Option<(&str, &str)> {
    let l = line.trim();
    if l.starts_with('#') { return None }
    l.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
}

pub fn read(p: &Paths) -> Env {
    let text = fs::read_to_string(p.config(".env")).unwrap_or_default();
    let mut out = Env::new();
    for (k, v) in lines(&text).into_iter().filter_map(pair) { out.insert(k.into(), v.into()); }
    out
}

/// A copy in .env.bak first. A key that is not in `values` any more goes from the file.
pub fn write(p: &Paths, values: &Env) -> io::Result<()> {
    let path = p.config(".env");
    let old = fs::read_to_string(&path).ok();
    if old.is_some() { fs::copy(&path, p.config(".env.bak"))?; }
    let mut left = values.clone();
    let mut out: Vec<String> = Vec::new();
    for line in lines(old.as_deref().unwrap_or("")) {
        match pair(line) {
            None => out.push(line.into()),
            Some((k, _)) => if let Some(v) = left.shift_remove(k) { out.push(format!("{k}={v}")) }
        }
    }
    out.extend(left.iter().map(|(k, v)| format!("{k}={v}")));
    write_whole(&path, &(out.join("\n").trim_end_matches('\n').to_string() + "\n"))
}

#[derive(Default)]
struct Help { help: String, example: String, section: String }

/// The options resources/example.env documents: the comment above each is its help.
static TEMPLATE: LazyLock<IndexMap<String, Help>> = LazyLock::new(|| template(include_str!("../../resources/example.env")));

fn template(text: &str) -> IndexMap<String, Help> {
    const RULE: [char; 4] = ['-', '─', '═', ' '];
    let mut out = IndexMap::new();
    let (mut comment, mut section): (Vec<&str>, String) = (Vec::new(), "General".into());
    // An example's own comment, set off by a space, is not part of the value.
    let example = |v: &str| { let v = v.trim(); let cut = v.char_indices().zip(v.chars().skip(1)).find(|((_, a), b)| a.is_whitespace() && *b == '#').map_or(v.len(), |((i, _), _)| i); v[..cut].trim().to_string() };
    for line in lines(text).into_iter().map(str::trim) {
        if line.is_empty() { comment.clear(); continue }
        let Some(body) = line.starts_with('#').then(|| line.trim_start_matches('#').trim()) else {
            if let Some((k, v)) = line.split_once('=') {
                out.entry(k.trim().to_string()).or_insert_with(|| Help { help: comment.join(" ").trim().into(), example: example(v), section: section.clone() });
                comment.clear();
            }
            continue;
        };
        if body.is_empty() { continue }
        // A line of dashes names a section, or is there to look nice.
        let name = body.trim_matches(RULE);
        if name != body {
            if !name.trim().is_empty() && RULE[..3].iter().any(|c| body.matches(*c).count() >= 3) { section = name.trim().into() }
            comment.clear();
            continue;
        }
        match body.split_once('=') {
            Some((k, v)) if KEY.is_match(k.trim()) => { out.entry(k.trim().to_string()).or_insert_with(|| Help { help: comment.join(" ").trim().into(), example: example(v), section: section.clone() }); }
            _ => comment.push(body),
        }
    }
    out
}

fn rows(values: &Env) -> Value {
    let none = Help { section: "Other".into(), ..Default::default() };
    let keys: BTreeSet<&String> = values.keys().chain(TEMPLATE.keys()).collect();
    keys.into_iter().map(|k| {
        let raw = values.get(k).map_or("", String::as_str);
        let (secret, h) = (SECRET.is_match(k), TEMPLATE.get(k).unwrap_or(&none));
        json!({ "key": k, "value": if secret && !raw.is_empty() { mask(raw) } else { raw.into() }, "secret": secret, "set": !raw.trim().is_empty(),
                "managed": ACCOUNT.is_match(k), "help": h.help, "example": h.example, "section": h.section })
    }).collect()
}

pub fn get(p: &Paths) -> Answer { Ok(json!({ "vars": rows(&read(p)) }).into()) }

pub fn set(p: &Paths, body: &Value) -> Answer {
    let (new, gone) = (&body["updates"], &body["deletes"]);
    if py::truthy(new) && !new.is_object() || py::truthy(gone) && !gone.is_array() { return no(400, "updates must be an object, deletes a list") }
    let _one = hold();
    let mut values = read(p);
    for (k, v) in new.as_object().into_iter().flatten() {
        if !KEY.is_match(k) { return no(400, format!("invalid key: {k}")) }
        let v = if v.is_null() { String::new() } else { py::text(v) };
        // A masked value came back from the page as it was sent: writing it would lose the real one.
        if SECRET.is_match(k) && (v.contains('…') || (!v.trim().is_empty() && v.trim().chars().all(|c| c == '•'))) { continue }
        values.insert(k.clone(), v.trim().into());
    }
    for k in gone.as_array().into_iter().flatten() { values.shift_remove(&py::text(k)); }
    if let Err(e) = write(p, &values) { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true, "vars": rows(&values) }), Some(json!({ "what": "env" }))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_secret_is_never_shown_whole() {
        assert_eq!((mask(" "), mask("12345678"), mask("123456789"), mask("éééé-----üüüü")), ("".into(), "••••".into(), "1234…6789".into(), "éééé…üüüü".into()));
        for k in ["DISCORD_TOKEN", "X_PROXY_12", "OPENAI_API_KEY_3", "MINECRAFT_PASSWORD_BOB__HOME", "INSTAGRAM_TOTP", "TELEGRAM_SESSION_2"] { assert!(SECRET.is_match(k), "{k}") }
        for k in ["SNAP_USERNAME", "PANEL_PORT", "X_EMAIL"] { assert!(!SECRET.is_match(k), "{k}") }
    }
    #[test]
    fn lines_like_python() {
        assert_eq!(lines("a\r\nb\rc\n\nd"), ["a", "b", "c", "", "d"]);
        assert_eq!(lines("a\n"), ["a"]);
        assert!(lines("").is_empty());
    }
    #[test]
    fn the_template_is_the_help() {
        let t = template("# ── Snap ─────\n# How long.\n# Really.\n# WAIT=9000   # ms\n\nKEY=a#b\n# ------\n# about\nB=1 # two\n");
        assert_eq!((t["WAIT"].help.as_str(), t["WAIT"].example.as_str(), t["WAIT"].section.as_str()), ("How long. Really.", "9000", "Snap"));
        assert_eq!((t["KEY"].help.as_str(), t["KEY"].example.as_str()), ("", "a#b"));
        assert_eq!((t["B"].help.as_str(), t["B"].example.as_str()), ("about", "1"));
    }
    #[test]
    fn comments_and_order_stay() {
        let p = Paths { data: std::env::temp_dir().join(format!("env-{}", std::process::id())) };
        fs::create_dir_all(p.config("")).unwrap();
        fs::write(p.config(".env"), "# mine\nB=1\n\nA = x=y \nGONE=1\n").unwrap();
        let mut v = read(&p);
        assert_eq!(v["A"], "x=y");
        v.shift_remove("GONE");
        v.insert("NEW".into(), "é".into());
        write(&p, &v).unwrap();
        assert_eq!(fs::read_to_string(p.config(".env")).unwrap(), "# mine\nB=1\n\nA=x=y\nNEW=é\n");
        assert!(fs::read_to_string(p.config(".env.bak")).unwrap().contains("GONE"));
        fs::remove_dir_all(p.data).unwrap();
    }
}
