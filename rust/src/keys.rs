//! Numbered keys: NAME_1, NAME_2 and so on, read in order up to the first gap, each with what belongs to it (a token's
//! proxy, a name's password). Taking one out moves the ones after it down, extras along with them.
//! The list of families is families.json, which scripts/shared_tables.py writes from env_routes.py's.
use crate::{env::{self, Env, mask}, paths::Paths, providers::Known, py, reply::{Answer, Done, No, no}};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{borrow::Cow, sync::LazyLock};

pub static LISTS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("families.json")).expect("families.json"));
static EXAMPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(your[_-].*|.*[_-]goes[_-]here|.*[_-]here|changeme|xxx+|<.*>)$").unwrap());

struct Slot { value: String, extras: Vec<(String, String)> }

/// One the app has built in, or that of a provider someone added.
fn family(p: &Paths, name: &str) -> Result<Cow<'static, Value>, No> {
    if let Some(f) = LISTS["families"].get(name) { return Ok(Cow::Borrowed(f)) }
    match Known::read(p)?.get(name).filter(|p| p.own.is_some()) { Some(p) => Ok(Cow::Owned(p.family())), None => no(404, format!("unknown key family: {name}")) }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn extras(f: &Value) -> impl Iterator<Item = &Value> { f["extras"].as_array().into_iter().flatten() }
fn of_a_provider(f: &Value) -> bool { f["provider"] == true }

/// The value the shipped .env has where a real one goes.
pub fn example(v: &str) -> bool { let v = v.trim(); v.is_empty() || LISTS["examples"].as_array().unwrap().iter().any(|k| k == &v.to_lowercase()) || EXAMPLE.is_match(v) }

fn set<'a>(v: &'a Env, k: &str) -> Option<&'a str> { v.get(k).map(|v| v.trim()).filter(|v| !v.is_empty()) }

fn values(v: &Env, f: &Value) -> Vec<String> {
    let p = f["prefix"].as_str().unwrap_or("");
    let mut out: Vec<String> = Vec::new();
    if of_a_provider(f) {
        // Past a gap, and the one without a number too: all of them are used.
        for k in std::iter::once(p.to_string()).chain((1..=50).map(|i| format!("{p}_{i}"))) {
            if let Some(x) = set(v, &k) && !example(x) && !out.iter().any(|o| o == x) { out.push(x.into()) }
        }
        return out;
    }
    if let (Some(x), None) = (set(v, p), set(v, &format!("{p}_1"))) { out.push(x.into()) }
    out.extend((1..).map_while(|i| set(v, &format!("{p}_{i}")).map(String::from)));
    out
}

fn read(v: &Env, f: &Value) -> Vec<Slot> {
    values(v, f).into_iter().enumerate().map(|(i, value)| Slot {
        value,
        extras: extras(f).map(|e| {
            let p = s(e, "prefix");
            let mut x = v.get(&format!("{p}_{}", i + 1)).map_or("", String::as_str);
            if x.is_empty() && i == 0 { x = v.get(p).map_or("", String::as_str) }
            (p.to_string(), x.trim().to_string())
        }).collect(),
    }).collect()
}

fn numbered(k: &str, p: &str) -> bool { k.strip_prefix(p).and_then(|r| r.strip_prefix('_')).is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) }

fn clear(v: &mut Env, p: &str, all: bool, slots: usize) {
    // An extra belongs to a slot by its number, and not every slot has one: a gap there is not the end.
    for i in 1..=slots { v.shift_remove(&format!("{p}_{i}")); }
    let mut i = 1;
    while v.shift_remove(&format!("{p}_{i}")).is_some() { i += 1 }
    v.shift_remove(p);
    if all { v.retain(|k, _| !numbered(k, p)) }
}

fn write(v: &mut Env, f: &Value, slots: &[Slot]) {
    let p = s(f, "prefix");
    let before: Vec<String> = v.keys().cloned().collect();
    let had = values(v, f).len();
    clear(v, p, of_a_provider(f), 0);
    for (i, x) in slots.iter().enumerate() { v.insert(format!("{p}_{}", i + 1), x.value.clone()); }
    if of_a_provider(f) {
        // Left empty rather than taken out: an account that is running looks for it by name, and would go on using the old one.
        for k in before { if (k == p || numbered(&k, p)) && !v.contains_key(&k) { v.insert(k, String::new()); } }
    }
    for e in extras(f) {
        let p = s(e, "prefix");
        clear(v, p, false, had);
        for (i, x) in slots.iter().enumerate() {
            if let Some((_, x)) = x.extras.iter().find(|(k, x)| k == p && !x.trim().is_empty()) { v.insert(format!("{p}_{}", i + 1), x.trim().into()); }
        }
    }
}

fn rows(v: &Env, f: &Value) -> Value {
    let show = |x: &str, secret: bool| if secret && !x.is_empty() { mask(x) } else { x.into() };
    read(v, f).iter().enumerate().map(|(i, x)| {
        let more: Map<String, Value> = extras(f).zip(&x.extras).map(|(e, (p, x))| (p.clone(), json!({ "preview": show(x, e["secret"] == true), "set": !x.is_empty() }))).collect();
        json!({ "index": i + 1, "preview": show(&x.value, f["secret"] == true), "set": true, "extras": more })
    }).collect()
}

pub fn list(p: &Paths, name: &str) -> Answer {
    let f = family(p, name)?;
    Ok(json!({ "prefix": f["prefix"], "label": f["label"], "secret": f["secret"], "extras": f["extras"], "keys": rows(&env::read(p), &f) }).into())
}

/// Reads the slots, lets `with` change them, writes them back.
fn change(p: &Paths, name: &str, with: impl FnOnce(&mut Vec<Slot>, &Value) -> Result<(), No>) -> Answer {
    let f = &*family(p, name)?;
    let _one = env::hold();
    let mut v = env::read(p);
    let mut slots = read(&v, f);
    with(&mut slots, f)?;
    write(&mut v, f, &slots);
    if let Err(e) = env::write(p, &v) { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true, "keys": rows(&v, f) }), Some(json!({ "what": "env", "keys": name }))))
}

/// The keys of a provider, as they are in .env.
pub fn of_provider(v: &Env, f: &Value) -> Vec<String> { values(v, f) }

/// Its keys, written anew: numbered from one, whatever they were called before.
pub fn write_provider(v: &mut Env, f: &Value, keys: impl IntoIterator<Item = String>) { write(v, f, &keys.into_iter().map(|value| Slot { value, extras: Vec::new() }).collect::<Vec<_>>()) }

fn field(body: &Value, k: &str) -> String { body.get(k).map(py::text).unwrap_or_default().trim().to_string() }

pub fn add(p: &Paths, name: &str, body: &Value) -> Answer {
    let value = field(body, "value");
    if value.is_empty() { return no(400, "a value is required") }
    change(p, name, |slots, f| {
        if slots.len() >= 50 { return no(400, "too many keys") }
        slots.push(Slot { value, extras: extras(f).map(|e| (s(e, "prefix").to_string(), field(body, s(e, "prefix")))).collect() });
        Ok(())
    })
}

pub fn replace(p: &Paths, name: &str, i: i64, body: &Value) -> Answer {
    let value = field(body, "value");
    change(p, name, |slots, _| {
        let Some(slot) = usize::try_from(i - 1).ok().and_then(|i| slots.get_mut(i)) else { return no(404, "no such key") };
        // Only its proxy or password changes: the token above it is masked and can't be typed back.
        let keep = value.is_empty() && body["keep"] == true;
        if value.is_empty() && !keep { return no(400, "a value is required") }
        if !keep { slot.value = value }
        for (k, x) in &mut slot.extras { if body.get(&*k).is_some() { *x = field(body, k) } }
        Ok(())
    })
}

pub fn remove(p: &Paths, name: &str, i: i64) -> Answer {
    change(p, name, |slots, _| match usize::try_from(i - 1).ok().filter(|i| *i < slots.len()) { Some(i) => { slots.remove(i); Ok(()) } None => no(404, "no such key") })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn env(pairs: &[(&str, &str)]) -> Env { pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    #[test]
    fn a_proxy_stays_with_its_token() {
        let f = &LISTS["families"]["discord"];
        let mut v = env(&[("DISCORD_TOKEN", "one"), ("DISCORD_PROXY", "p1"), ("DISCORD_TOKEN_2", "two"), ("DISCORD_TOKEN_3", "three"), ("DISCORD_PROXY_3", "p3")]);
        let mut slots = read(&v, f);
        assert_eq!(slots.len(), 1, "an old unnumbered one is the first, and _1 is missing");
        v.insert("DISCORD_TOKEN_1".into(), "one".into());
        slots = read(&v, f);
        assert_eq!(slots.iter().map(|x| (x.value.as_str(), x.extras[0].1.as_str())).collect::<Vec<_>>(), [("one", "p1"), ("two", ""), ("three", "p3")]);
        slots.remove(1);
        write(&mut v, f, &slots);
        assert_eq!(v, env(&[("DISCORD_TOKEN_1", "one"), ("DISCORD_TOKEN_2", "three"), ("DISCORD_PROXY_1", "p1"), ("DISCORD_PROXY_2", "p3")]));
    }
    #[test]
    fn a_provider_s_keys_count_past_a_gap_and_examples_don_t() {
        let f = &LISTS["families"]["groq"];
        let mut v = env(&[("GROQ_API_KEY", "a"), ("GROQ_API_KEY_2", "your_groq_key"), ("GROQ_API_KEY_5", "b"), ("GROQ_API_KEY_6", "a")]);
        let slots = read(&v, f);
        assert_eq!(slots.iter().map(|x| x.value.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        write(&mut v, f, &slots[..1]);
        assert_eq!(v, env(&[("GROQ_API_KEY_1", "a"), ("GROQ_API_KEY", ""), ("GROQ_API_KEY_2", ""), ("GROQ_API_KEY_5", ""), ("GROQ_API_KEY_6", "")]));
    }
}
