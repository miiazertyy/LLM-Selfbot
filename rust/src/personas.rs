//! The personas (app/utils/personas.py): which there are, who each is, what it has of its own, and which account speaks as whom.
//! Everything of one is in its folder, but for Default's text and pictures, which stay where they were before there were others.
use crate::{accounts::account, clock, config::{self, TABLES}, db, paths::{Paths, write_whole}, py, yaml};
use icu_normalizer::DecomposingNormalizerBorrowed;
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, io, path::{Path, PathBuf}, sync::{Arc, LazyLock}};

pub const DEFAULT: &str = "default";
/// Names of its own that would read as something else.
const RESERVED: [&str; 4] = ["default", "everyone", "all", "new"];

/// What a new one's text starts from.
pub static TEMPLATE: LazyLock<String> = LazyLock::new(|| include_str!("../../resources/instructions.txt").replace("\r\n", "\n"));
/// A blank in it: a word in capitals, then whatever hint follows it. A note in brackets starts as a sentence does, and is not one.
pub static BLANK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[A-Z]{2,}[^\]\n]{0,80}\]").unwrap());
/// Its lines with the name in, whatever name was put there.
static NAMED: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| lines(&TEMPLATE).filter_map(|l| l.split_once("[NAME]")).collect());
static UNTOUCHED: LazyLock<HashSet<&str>> = LazyLock::new(|| lines(&TEMPLATE).collect());

fn valid(id: &str) -> bool {
    let b = id.as_bytes();
    matches!(b.len(), 1..=32) && b[0] != b'-' && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn folder(p: &Paths, id: &str) -> PathBuf { p.config("personas").join(id) }
pub fn text_path(p: &Paths, id: &str) -> PathBuf { if id == DEFAULT { p.config("instructions.txt") } else { folder(p, id).join("instructions.txt") } }
pub fn pictures(p: &Paths, id: &str) -> PathBuf { if id == DEFAULT { p.config("pictures") } else { folder(p, id).join("pictures") } }
pub fn avatar(p: &Paths, id: &str) -> PathBuf { folder(p, id).join("avatar.jpg") }
/// What is written down about it: its name, its colours, when it was made, and where it came from.
pub fn meta(p: &Paths, id: &str) -> Arc<Value> { table(folder(p, id).join("persona.yaml")) }
pub fn settings(p: &Paths, id: &str) -> PathBuf { folder(p, id).join("settings.yaml") }

pub fn exists(p: &Paths, id: &str) -> bool { valid(id) && (id == DEFAULT || folder(p, id).join("persona.yaml").is_file()) }

/// All there are: Default first, then in the order they were made.
pub fn ids(p: &Paths) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(p.config("personas")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|id| id != DEFAULT && exists(p, id))
        .map(|id| (meta(p, &id)["created"].as_f64().unwrap_or(0.0), id)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    std::iter::once(DEFAULT.into()).chain(all.into_iter().map(|(_, id)| id)).collect()
}

/// A table that may be missing or broken: then nothing.
fn table(path: PathBuf) -> Arc<Value> { yaml::read(&path).and_then(Result::ok).filter(|v| v.is_object()).unwrap_or_else(|| Arc::new(Map::new().into())) }

pub fn hex(v: &Value) -> &str { v.as_str().filter(|s| s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())).unwrap_or("") }

/// Which persona an account was given, as it is written down: one of them may be gone.
fn given(p: &Paths) -> BTreeMap<String, String> {
    let kept = crate::people::written(&p.config("personas.json"));
    kept["accounts"].as_object().into_iter().flatten().map(|(a, id)| (a.clone(), py::text(id))).filter(|(a, id)| account(a).is_some() && valid(id)).collect()
}
fn give(p: &Paths, all: BTreeMap<String, String>) -> io::Result<()> { write_whole(&p.config("personas.json"), serde_json::to_string_pretty(&json!({ "accounts": all })).unwrap_or_default()) }

/// Which persona an account speaks as, for each that has another than Default.
pub fn assigned(p: &Paths) -> HashMap<String, String> { given(p).into_iter().filter(|(_, id)| exists(p, id)).collect() }

pub fn assign(p: &Paths, to: &str, id: &str) -> io::Result<()> {
    let _one = config::hold();
    let mut all = given(p);
    if id == DEFAULT { all.remove(to); } else { all.insert(to.into(), id.into()); }
    give(p, all)
}

/// Its name and colour.
pub fn named(p: &Paths, id: &str) -> (String, String) {
    let meta = meta(p, id);
    let mut name = py::text_or_empty(&meta["name"]).trim().to_string();
    if name.is_empty() { name = if id == DEFAULT { name_in(&text(p, DEFAULT)).unwrap_or("Default".into()) } else { id.into() } }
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

pub fn text(p: &Paths, id: &str) -> String { py::read(&text_path(p, id)).unwrap_or_default() }

/// Its text, the one before it kept in backups: nothing else in the app has as much in it.
pub fn save_text(p: &Paths, id: &str, text: &str) -> io::Result<()> {
    let _one = config::hold();
    let (path, backups) = (text_path(p, id), p.data.join("backups"));
    if path.is_file() {
        let of = if id == DEFAULT { String::new() } else { format!("-{id}") };
        let _ = fs::create_dir_all(&backups).and_then(|_| fs::copy(&path, backups.join(format!("instructions{of}-{}.txt", clock::secs()))));
    }
    write_text(p, id, text)
}

pub fn write_text(p: &Paths, id: &str, text: &str) -> io::Result<()> { write_whole(&text_path(p, id), text.replace("\r\n", "\n")) }

fn lines(text: &str) -> impl Iterator<Item = &str> { text.split(['\n', '\r', '\x0b', '\x0c', '\u{85}', '\u{2028}', '\u{2029}']).map(str::trim).filter(|l| !l.is_empty()) }

/// Who it is in a line: the first of its text that isn't a heading, a note, a blank to fill in or a line of the template.
/// One just made says nothing yet.
pub fn vibe(text: &str) -> String {
    let mut note = false;
    for l in lines(text) {
        if l.starts_with('#') { continue }
        if note { note = !l.ends_with(']'); continue }
        let blank = l.contains('[').then(|| BLANK.find(l)).flatten();
        if l.starts_with('[') && blank.is_none_or(|b| b.start() > 0) { note = !l.ends_with(']'); continue }
        if blank.is_some() || UNTOUCHED.contains(l) || NAMED.iter().any(|(a, b)| l.len() > a.len() + b.len() && l.starts_with(a) && l.ends_with(b)) { continue }
        let l: String = l.chars().filter(|c| !"*_`>".contains(*c)).collect();
        let l = l.trim();
        if l.is_empty() { continue }
        return if l.chars().count() <= 90 { l.into() } else { format!("{}…", py::cut(l, 89).trim_end()) };
    }
    String::new()
}

const PICTURES: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "mp4"];
pub fn picture_files(p: &Paths, id: &str) -> Vec<PathBuf> {
    fs::read_dir(pictures(p, id)).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| PICTURES.contains(&&e.to_string_lossy().to_lowercase()[..])) && f.is_file()).collect()
}

/// What a new one is made of. `from`: a copy of that one, with the people it knows when `memory` is set.
pub struct New<'a> { pub name: &'a str, pub color: &'a str, pub color2: &'a str, pub from: Option<&'a str>, pub memory: bool }

/// An id from a name: plain small letters, numbers and dashes, and never one that was there.
fn slug(p: &Paths, name: &str) -> String {
    let plain: String = DecomposingNormalizerBorrowed::new_nfkd().normalize(name).chars().filter(char::is_ascii).map(|c| c.to_ascii_lowercase()).collect();
    let dashed = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let base = Some(py::cut(&dashed, 28).trim_matches('-')).filter(|b| !b.is_empty()).unwrap_or("persona");
    let free = |id: &String| !RESERVED.contains(&&id[..]) && !folder(p, id).exists();
    std::iter::once(base.to_string()).chain((2..).map(|n| format!("{base}-{n}"))).find(free).unwrap_or_default()
}

/// The first of these colours that none has.
fn next_color(p: &Paths) -> String {
    let used: std::collections::HashSet<String> = ids(p).iter().map(|id| named(p, id).1).collect();
    let all: Vec<&str> = crate::apptools::TOOLS["palette"].as_array().into_iter().flatten().filter_map(|c| c["hex"].as_str()).collect();
    all.iter().find(|c| !used.contains(**c)).unwrap_or(&all[used.len() % all.len()]).to_string()
}

/// A copy that is as old as what it was made from.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    fs::File::options().write(true).open(to)?.set_modified(fs::metadata(from)?.modified()?)
}

/// Makes one, and says which it is.
pub fn create(p: &Paths, new: &New) -> io::Result<String> {
    let _one = config::hold();
    let name = py::one_spaced(new.name);
    let name = if name.is_empty() { "New persona" } else { py::cut(&name, 40) };
    let hex = |c: &str| hex(&c.into()).to_string();
    let color = Some(hex(new.color)).filter(|c| !c.is_empty()).unwrap_or_else(|| next_color(p));
    let id = slug(p, name);
    fs::create_dir_all(p.config("personas"))?;
    fs::create_dir(folder(p, &id))?;
    fs::create_dir_all(pictures(p, &id))?;
    match new.from {
        None => {
            write_whole(&text_path(p, &id), TEMPLATE.replace("[NAME]", name))?;
            save(p, &id, Map::from_iter([("bot.trigger".into(), name.into())]))?;
        }
        Some(from) => {
            write_whole(&text_path(p, &id), text(p, from))?;
            save(p, &id, overrides(p, from))?;
            if avatar(p, from).is_file() { copy(&avatar(p, from), &avatar(p, &id))? }
            for f in picture_files(p, from) { copy(&f, &pictures(p, &id).join(f.file_name().unwrap_or_default()))? }
            db::copy_persona(p, from, &id, new.memory).map_err(io::Error::other)?;
        }
    }
    // Last: until this is written, it isn't there.
    let mut meta = json!({ "name": name, "color": color, "created": clock::now() });
    if !hex(new.color2).is_empty() { meta["color2"] = new.color2.into() }
    yaml::write(&folder(p, &id).join("persona.yaml"), &meta, true)?;
    Ok(id)
}

/// Its name and its colours, those of them that are given.
pub fn update(p: &Paths, id: &str, new: &Value) -> io::Result<()> {
    let _one = config::hold();
    let mut m = (*meta(p, id)).clone();
    let name = py::one_spaced(&py::text(&new["name"]));
    if !new["name"].is_null() && !name.is_empty() { m["name"] = py::cut(&name, 40).into() }
    // The two go together: a plain colour leaves no second one behind from the theme it had.
    if !new["color"].is_null() { for k in ["color", "color2"] { m[k] = hex(&new[k]).into() } }
    if m.get("created").is_none() { m["created"] = if id == DEFAULT { 0.into() } else { clock::now().into() } }
    yaml::write(&folder(p, id).join("persona.yaml"), &m, true)
}

/// What is noted about it: where it came from in the community, or what it was shared as.
pub fn extra(p: &Paths, id: &str, key: &str) -> Option<Value> { if !exists(p, id) { return None } Some(meta(p, id)[key].clone()).filter(|v| v.as_object().is_some_and(|m| !m.is_empty())) }
/// Notes that, or that there is nothing any more.
pub fn set_extra(p: &Paths, id: &str, key: &str, what: Option<Value>) -> io::Result<()> {
    let _one = config::hold();
    let mut m = (*meta(p, id)).clone();
    match (what, m.as_object_mut()) { (Some(v), _) => m[key] = v, (None, Some(m)) => { m.remove(key); } _ => {} }
    if m.get("created").is_none() { m["created"] = if id == DEFAULT { 0.into() } else { clock::now().into() } }
    yaml::write(&folder(p, id).join("persona.yaml"), &m, true)
}

/// Gone: its text, its pictures, its settings and what it remembers. Its accounts are Default again.
pub fn delete(p: &Paths, id: &str) -> io::Result<()> {
    let _one = config::hold();
    db::forget_persona(p, id);
    let mut all = given(p);
    all.retain(|_, of| of != id);
    give(p, all)?;
    // Out of the way in one step and then taken apart: Windows keeps hold of a picture that is just being sent, and half a
    // persona would be left. What stays is swept up at the next start.
    let (from, away) = (folder(p, id), p.config("personas").join(format!(".trash-{id}-{}", (clock::now() * 1000.0) as u64)));
    let _ = fs::remove_dir_all(if fs::rename(&from, &away).is_ok() { away } else { from });
    Ok(())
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

/// It goes by everyone's again. Whether it had one of its own.
pub fn clear_override(p: &Paths, id: &str, key: &str) -> io::Result<bool> {
    let mut own = overrides(p, id);
    let had = own.len();
    own.retain(|k, _| k != key && !k.strip_prefix(key).is_some_and(|r| r.starts_with('.')));
    if own.len() == had { Ok(false) } else { save(p, id, own).map(|_| true) }
}

pub fn save(p: &Paths, id: &str, own: Map<String, Value>) -> io::Result<()> {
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
    if p.config("personas.json").exists() { let _ = give(p, given(p).into_iter().filter_map(|(a, id)| Some((after(&a, platform, gone)?, id))).collect()); }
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
    fn who_it_is_in_a_line() {
        assert_eq!(vibe(&TEMPLATE.replace("[NAME]", "Mia")), "");
        assert_eq!(vibe("# Me\n[A note that\ngoes on]\n[NAME], 19\n\n**Loves** `tea`.  \nmore"), "Loves tea.");
        assert_eq!(vibe(&format!("{} b", "a".repeat(88))), format!("{} b", "a".repeat(88)));
        assert_eq!(vibe(&format!("{}  b", "a".repeat(88))), format!("{}…", "a".repeat(88)));
    }
    #[test]
    fn an_id_from_a_name() {
        let p = Paths { data: std::env::temp_dir().join(format!("slug-{}", std::process::id())) };
        fs::create_dir_all(folder(&p, "zoe")).unwrap();
        let s = |n: &str| slug(&p, n);
        assert_eq!([s("Zoé"), s("ﬁne ½ Åse"), s("  --  "), s("日本"), s("All"), s(&"ab ".repeat(20))], ["zoe-2", "fine-12-ase", "persona", "persona", "all-2", "ab-ab-ab-ab-ab-ab-ab-ab-ab-a"]);
        fs::remove_dir_all(&p.data).unwrap();
    }
    #[test]
    fn ids() {
        for ok in ["a", "zoe-2", "0"] { assert!(valid(ok)) }
        for no in ["", "-a", "A", "a/b", "..", "é", &"a".repeat(33)] { assert!(!valid(no), "{no}") }
    }
}
