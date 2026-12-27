//! The personas, as far as the settings need them (app/utils/personas.py): which there are, and what each has of its own.
use crate::{accounts::account, config::TABLES, paths::{Paths, write_whole}, py, yaml};
use serde_json::{Map, Value};
use std::{collections::HashMap, fs, io, path::PathBuf, sync::Arc};

pub const DEFAULT: &str = "default";

fn valid(id: &str) -> bool {
    let b = id.as_bytes();
    matches!(b.len(), 1..=32) && b[0] != b'-' && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn folder(p: &Paths, id: &str) -> PathBuf { p.config("personas").join(id) }
fn settings(p: &Paths, id: &str) -> PathBuf { folder(p, id).join("settings.yaml") }

pub fn exists(p: &Paths, id: &str) -> bool { valid(id) && (id == DEFAULT || folder(p, id).join("persona.yaml").is_file()) }

/// All there are: Default first, then in the order they were made.
pub fn ids(p: &Paths) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(p.config("personas")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|id| id != DEFAULT && exists(p, id))
        .map(|id| (table(folder(p, &id).join("persona.yaml"))["created"].as_f64().unwrap_or(0.0), id)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    std::iter::once(DEFAULT.into()).chain(all.into_iter().map(|(_, id)| id)).collect()
}

/// A table that may be missing or broken: then nothing.
fn table(path: PathBuf) -> Arc<Value> { yaml::read(&path).and_then(Result::ok).filter(|v| v.is_object()).unwrap_or_else(|| Arc::new(Map::new().into())) }

fn hex(v: &Value) -> &str { v.as_str().filter(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())).unwrap_or("") }

/// Which persona an account speaks as, for each that has another than Default.
pub fn assigned(p: &Paths) -> HashMap<String, String> {
    let kept = crate::people::written(&p.config("personas.json"));
    kept["accounts"].as_object().into_iter().flatten().map(|(a, id)| (a.clone(), py::text(id))).filter(|(a, id)| account(a).is_some() && exists(p, id)).collect()
}

/// Its name and colour.
pub fn named(p: &Paths, id: &str) -> (String, String) {
    let meta = table(folder(p, id).join("persona.yaml"));
    let mut name = py::text_or_empty(&meta["name"]).trim().to_string();
    if name.is_empty() { name = if id == DEFAULT { name_in(&py::read(&p.config("instructions.txt")).unwrap_or_default()).unwrap_or("Default".into()) } else { id.into() } }
    (name, hex(&meta["color"]).into())
}

/// The name a persona's text gives it: "your name is Mia", or "You are Mia." as it opens.
fn name_in(text: &str) -> Option<String> {
    let after = |s: &str, words: &[&str]| -> Option<usize> {
        let mut at = 0;
        for (i, w) in words.iter().enumerate() {
            if i > 0 { let n = s[at..].len() - s[at..].trim_start().len(); if n == 0 { return None } at += n }
            if !s.get(at..at + w.len()).is_some_and(|x| x.eq_ignore_ascii_case(w)) { return None }
            at += w.len();
        }
        let n = s[at..].len() - s[at..].trim_start().len();
        (n > 0).then_some(at + n)
    };
    for (i, _) in text.char_indices() {
        // One space inside "your name is", any after it.
        let Some(n) = text.get(i..i + 12).filter(|x| x.eq_ignore_ascii_case("your name is")).and_then(|_| after(&text[i + 12..], &[])) else { continue };
        let name: String = text[i + 12 + n..].chars().take_while(|c| !c.is_whitespace() && !",.;:!?".contains(*c)).collect();
        if name.is_empty() { continue }
        if !name.starts_with('[') { return Some(name) }
        break;
    }
    let start = text.char_indices().nth(600).map_or(text, |(i, _)| &text[..i]);
    let letter = |c: char| c.is_alphanumeric() || c == '_';
    for (i, _) in start.char_indices() {
        if start[..i].chars().next_back().is_some_and(letter) { continue }
        let Some(n) = start.get(i..i + 7).filter(|x| x.eq_ignore_ascii_case("you are")).and_then(|_| after(&start[i + 7..], &[])) else { continue };
        let rest = &start[i + 7 + n..];
        let name: Vec<char> = rest.chars().take_while(|c| letter(*c) || matches!(c, '\'' | '\u{2019}' | '-')).collect();
        let ends = rest.chars().nth(name.len()).is_none_or(|c| c.is_whitespace() || ".,;:!?".contains(c));
        // Capitalised and then lower case: "You are NOT an AI" and "You are a student" are not names.
        if ends && (2..=31).contains(&name.len()) && name[0].is_uppercase() && name[1].is_lowercase() { return Some(name.into_iter().collect()) }
    }
    None
}

fn in_or_over(a: &str, b: &str) -> bool { a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('.')) || b.strip_prefix(a).is_some_and(|r| r.starts_with('.')) }

/// The app's own, the same for every persona.
pub fn global_only(key: &str) -> bool { TABLES.global_only.iter().any(|g| key == g || key.strip_prefix(g.as_str()).is_some_and(|r| r.starts_with('.'))) }

/// What it changes from everyone's settings.
pub fn overrides(p: &Paths, id: &str) -> Map<String, Value> {
    if !exists(p, id) { return Map::new() }
    table(settings(p, id)).as_object().into_iter().flatten().filter(|(k, _)| !global_only(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub fn overridden(own: &Map<String, Value>, key: &str) -> bool { own.keys().any(|k| in_or_over(k, key)) }

fn flat(prefix: String, v: &Value, out: &mut Vec<(String, Value)>) {
    match v { Value::Object(m) => for (k, v) in m { flat(format!("{prefix}.{k}"), v, out) }, v => out.push((prefix, v.clone())) }
}

/// Its own value for a setting. One the same as everyone's is not kept, and the app's own inside it are left out.
pub fn set_override(p: &Paths, id: &str, key: &str, value: &Value, base: &Value) -> io::Result<()> {
    let mut own = overrides(p, id);
    let mut items = Vec::new();
    if value.is_object() && TABLES.global_only.iter().any(|g| g.strip_prefix(key).is_some_and(|r| r.starts_with('.'))) { flat(key.into(), value, &mut items) } else { items.push((key.into(), value.clone())) }
    own.retain(|k, _| !in_or_over(k, key));
    for (k, v) in items {
        if global_only(&k) || crate::config::get(base, &k).is_some_and(|b| py::same(b, &v)) { continue }
        own.insert(k, v);
    }
    save(p, id, own)
}

/// It goes by everyone's again.
pub fn clear_override(p: &Paths, id: &str, key: &str) -> io::Result<()> {
    let mut own = overrides(p, id);
    let had = own.len();
    own.retain(|k, _| k != key && !k.strip_prefix(key).is_some_and(|r| r.starts_with('.')));
    if own.len() == had { Ok(()) } else { save(p, id, own) }
}

fn save(p: &Paths, id: &str, own: Map<String, Value>) -> io::Result<()> {
    let path = settings(p, id);
    if own.is_empty() { return match fs::remove_file(path) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e), _ => Ok(()) } }
    yaml::write(&path, &own.into(), true)
}

/// The settings that name accounts.
pub const LISTS: [&str; 2] = ["bot.pictures.touches.accounts", "bot.calls.through_app"];

/// What an account is called after another of its platform was taken out. None: it is that one.
fn after(id: &str, platform: &str, gone: u32) -> Option<String> {
    match account(id) { Some((p, n)) if p.id == platform && n >= gone => (n > gone).then(|| format!("{platform}_{}", n - 1)), _ => Some(id.into()) }
}

/// A list of accounts after one was taken out, or None when that changes nothing.
pub fn renumbered(list: &Value, platform: &str, gone: u32) -> Option<Value> {
    let new: Value = list.as_array()?.iter().filter_map(|v| match v.as_str() { Some(id) => after(id, platform, gone).map(Value::from), None => Some(v.clone()) }).collect();
    (new != *list).then_some(new)
}

/// An account was taken out: the ones after it keep their personas, and stay in the lists that name them.
pub fn account_gone(p: &Paths, platform: &str, gone: u32) {
    let path = p.config("personas.json");
    let kept = crate::people::written(&path);
    let mut all: Vec<(String, Value)> = kept["accounts"].as_object().into_iter().flatten().map(|(a, id)| (a, py::text(id))).filter(|(a, id)| account(a).is_some() && valid(id))
        .filter_map(|(a, id)| Some((after(a, platform, gone)?, id.into()))).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    if path.exists() { let _ = write_whole(&path, serde_json::to_string_pretty(&serde_json::json!({ "accounts": all.into_iter().collect::<Map<_, _>>() })).unwrap_or_default()); }
    for id in fs::read_dir(p.config("personas")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|id| exists(p, id)) {
        let mut own = overrides(p, &id);
        let new: Vec<_> = LISTS.iter().filter_map(|k| Some((*k, renumbered(own.get(*k)?, platform, gone)?))).collect();
        if new.is_empty() { continue }
        for (k, v) in new { own.insert(k.into(), v); }
        let _ = yaml::write(&settings(p, &id), &own.into(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_name_from_its_text() {
        let n = |t: &str| name_in(t).unwrap_or_default();
        assert_eq!(n("Hello.\nYour Name Is  Zoé, 19."), "Zoé");
        assert_eq!(n("You are Alicia. You are a student."), "Alicia");
        assert_eq!(n("You are NOT an AI. You are a student. you are  Jean-Luc!"), "Jean-Luc");
        assert_eq!(n("your name is [NAME].\nYou are Mia"), "Mia");
        assert_eq!(n(&format!("{} You are Mia.", "x".repeat(600))), "");
        assert_eq!(n("Thank you are Mia(x). éyou are Mia"), "");
        assert_eq!(n("👋 You are Mía, ok"), "Mía");
    }
    #[test]
    fn ids() {
        for ok in ["a", "zoe-2", "0"] { assert!(valid(ok)) }
        for no in ["", "-a", "A", "a/b", "..", "é", &"a".repeat(33)] { assert!(!valid(no), "{no}") }
    }
}
