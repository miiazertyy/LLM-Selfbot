//! The settings and personas as tools for an AI (app/utils/apptools.py): the Ask box here (ask.rs), and an AI app that is
//! connected. What an AI can't do is decided here, so the limits are the same however it got in: no key or login is handed
//! over, nothing here reads a chat or sends one, and what an account does in public can only be switched off.
//! Every change is written down with what it replaced (config/ai_changes.json), so each can be undone.
use crate::{clock, config::{self, TABLES}, env, paths::{Paths, write_whole}, personas, py, reply::{Done, No}, settings_io};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{fs, sync::{LazyLock, Mutex, MutexGuard}};

/// The tools and the limits in words: scripts/shared_tables.py writes them from the Python app's.
pub static TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("tools.json")).expect("tools.json"));
/// Each dropdown's choices: the file the page draws them from.
static CHOICES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../resources/setting_choices.json")).expect("setting_choices.json"));

/// The most changes kept, and the longest a persona's text may be.
const KEEP: usize = 60;
const LONGEST: usize = 60_000;
/// What went wrong is said in words the AI can pass on.
type Did = Result<Done, String>;

fn why(No(_, v): No) -> String { py::text(&v) }
fn no<T>(why: impl Into<String>) -> Result<T, String> { Err(why.into()) }
fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn said(v: &Value, k: &str) -> String { py::text_or_empty(&v[k]).trim().into() }

/// What an AI may do with a setting.
#[derive(Clone, Copy, PartialEq, Debug)]
enum May { Any, Off, On, Nothing }

fn secret(key: &str) -> bool { settings_io::personal(key) && !key.ends_with("_tokens") }

/// What it may do with one, and why not more.
fn limit(key: &str) -> (May, &'static str) {
    static LIKE: LazyLock<[Regex; 3]> = LazyLock::new(|| ["public", "where", "narrowing"].map(|k| Regex::new(TOOLS["like"][k].as_str().unwrap_or("")).unwrap()));
    let [public, place, narrowing] = &*LIKE;
    let (why, among) = (|k: &str| TOOLS["why"][k].as_str().unwrap_or(""), |list: &str, k: &str| TOOLS[list].as_array().is_some_and(|a| a.iter().any(|v| v == k)));
    let parts: Vec<&str> = key.split('.').collect();
    if secret(key) { return (May::Nothing, why("SECRET")) }
    if TABLES.careful.contains_key(key) || place.is_match(key) { return (May::Nothing, why("WHERE")) }
    if key.starts_with("services.") || among("switches", key) { return (May::Nothing, why("SERVICE")) }
    if key == "bot.conservative.enabled" { return (May::On, why("CAREFUL")) }
    if key.starts_with("bot.conservative.") { return (May::Nothing, why("CAREFUL")) }
    if key.ends_with(".dry_run") { return (May::On, why("DRY_RUN")) }
    if among("reach", key) { return (May::Off, why("REACH")) }
    // Off, it talks in groups with nobody speaking to it.
    if key == "whatsapp.groups.only_when_named" { return (May::On, why("REACH")) }
    if parts.len() >= 3 && among("public_parts", parts[1]) || public.is_match(key) {
        // Turning off what narrows it lets it reach more people.
        return (if narrowing.is_match(parts[parts.len() - 1]) { May::Nothing } else { May::Off }, why("PUBLIC"));
    }
    (May::Any, "")
}

/// A value in a few words, for a person to read.
fn short(v: &Value) -> String {
    if let Value::Bool(b) = v { return if *b { "on" } else { "off" }.into() }
    if v.is_null() || !v.is_number() && !py::truthy(v) { return "not set".into() }
    let t = v.as_str().map_or_else(|| py::line(v), String::from);
    if t.chars().count() <= 160 { t } else { format!("{}…", py::cut(&t, 159).trim_end()) }
}

/// Every setting there is right now: those of a social that is switched off are shown nowhere.
fn fields(p: &Paths, persona: &str) -> Result<Vec<Value>, String> {
    let mut all = config::schema(p, persona).map_err(why)?.0;
    let (Value::Array(all), off) = (all["fields"].take(), config::socials_off(p)) else { return Ok(Vec::new()) };
    let of = |key: &str| { let mut parts = key.split('.'); let first = parts.next().unwrap_or("").to_string(); if first == "services" { parts.next().map_or(first, String::from) } else { first } };
    Ok(all.into_iter().filter(|f| !off.contains(&&of(s(f, "key"))[..])).collect())
}

fn field(p: &Paths, key: &str, persona: &str) -> Result<Value, String> {
    fields(p, persona)?.into_iter().find(|f| f["key"] == key).ok_or_else(|| format!("There is no setting called {key}. search_settings finds the right key."))
}

/// One setting as an AI gets it. A secret comes with no value at all, only that it is there.
fn view(f: &Value, whole: bool) -> Value {
    let key = s(f, "key");
    let kind = match s(f, "type") { "bool" => "on or off", "int" => "a whole number", "float" => "a number", "json" => "a list or table, as JSON", _ => "text" };
    let mut out = json!({ "key": key, "label": if py::truthy(&f["label"]) { &f["label"] } else { &f["key"] }, "section": s(f, "section"), "kind": kind });
    if py::truthy(&f["description"]) { out["what_it_does"] = f["description"].clone() }
    if py::truthy(&f["unit"]) { out["unit"] = f["unit"].clone() }
    for k in ["min", "max", "step"] { if !f[k].is_null() { out[k] = f[k].clone() } }
    if let Some(all) = CHOICES[key].as_array() { out["choices"] = all.iter().map(|c| json!({ "value": c["value"], "means": if py::truthy(&c["hint"]) { &c["hint"] } else { &c["label"] } })).collect() }
    if f["requires_restart"] == true { out["needs_restart"] = true.into() }
    if f["global_only"] == true { out["same_for_every_persona"] = true.into() }
    let (may, why) = limit(key);
    match may {
        May::Any => {}
        May::Off | May::On if f["type"] == "bool" => out["locked"] = format!("Can only be switched {} from here. {why}", if may == May::On { "on" } else { "off" }).into(),
        _ => out["locked"] = why.into(),
    }
    if !secret(key) { let v = &f["current"]; out["value"] = if whole || matches!(v, Value::Null | Value::Bool(_) | Value::Number(_)) { v.clone() } else { short(v).into() } }
    out
}

/// The words of a text, without the s of several.
fn words(t: &str) -> Vec<String> {
    t.to_lowercase().split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|w| !w.is_empty()).map(|w| if w.len() > 3 { w.strip_suffix('s').unwrap_or(w) } else { w }.into()).collect()
}

/// The settings that fit the words best: one in the name counts most, then in the key, then in what it does.
fn search(all: Vec<Value>, query: &str, most: usize) -> Vec<Value> {
    let wanted = words(query);
    let phrase = query.to_lowercase().split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let mut found: Vec<(i32, Value)> = all.into_iter().filter_map(|f| {
        let [label, key, about, section] = ["label", "key", "description", "section"].map(|k| words(s(&f, k)));
        let mut n: i32 = wanted.iter().map(|w| [(&label, 6), (&key, 3), (&about, 2), (&section, 1)].iter().map(|(of, n)| if of.contains(w) { *n } else { 0 }).sum::<i32>()).sum();
        if n == 0 { return None }
        if !phrase.is_empty() && (label.join(" ").contains(&phrase) || about.join(" ").contains(&phrase)) { n += 5 }
        Some((n + (f["common"] == true) as i32, f))
    }).collect();
    found.sort_by_key(|(n, _)| -n);
    found.into_iter().take(most).map(|(_, f)| f).collect()
}

/// The value to save from what the AI sent, or what this setting takes.
fn value(f: &Value, raw: &Value) -> Result<Value, String> {
    let label = py::text(&f["label"]);
    let kind = s(f, "type");
    match kind {
        "bool" => match (raw, py::text(raw).trim().to_lowercase().as_str()) {
            (Value::Bool(b), _) => Ok((*b).into()),
            (_, "true" | "on" | "yes" | "1") => Ok(true.into()),
            (_, "false" | "off" | "no" | "0") => Ok(false.into()),
            _ => no(format!("{label} is on or off: send true or false.")),
        },
        "int" | "float" => {
            let n = py::text(raw).trim().parse::<f64>().ok().filter(|n| n.is_finite() && !raw.is_boolean()).ok_or_else(|| format!("{label} takes a number."))?;
            if kind == "int" && (n.fract() != 0.0 || n.abs() >= 9e18) { return no(format!("{label} takes a whole number.")) }
            if f["min"].as_f64().is_some_and(|least| n < least) { return no(format!("{label} cannot go below {}.", f["min"])) }
            if f["max"].as_f64().is_some_and(|most| n > most) { return no(format!("{label} cannot go above {}.", f["max"])) }
            Ok(if kind == "int" { (n as i64).into() } else { n.into() })
        }
        "json" => {
            let v = match raw { Value::String(t) => serde_json::from_str(t).map_err(|_| format!("{label} takes JSON."))?, v => v.clone() };
            settings_io::check(s(f, "key"), &v, Some(&f["current"]), None).map_err(|e| format!("{label} {e}."))
        }
        _ => {
            if raw.is_array() || raw.is_object() { return no(format!("{label} takes text.")) }
            let t = if raw.is_null() { String::new() } else { py::text(raw) };
            if t.chars().count() > 20_000 { return no(format!("{label} is too long.")) }
            let all: Vec<String> = CHOICES[s(f, "key")].as_array().into_iter().flatten().map(|c| py::text(&c["value"])).collect();
            if !all.is_empty() && !all.contains(&t) { return no(format!("{label} has to be one of: {}.", all.join(", "))) }
            Ok(t.into())
        }
    }
}

// What was changed

fn hold() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn load(p: &Paths) -> Vec<Value> { fs::read(p.config("ai_changes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
fn keep(p: &Paths, all: &[Value]) -> Result<(), String> { write_whole(&p.config("ai_changes.json"), py::line(&all[all.len().saturating_sub(KEEP)..].into())).map_err(|e| e.to_string()) }

/// Written down, and its number.
fn record(p: &Paths, mut one: Value) -> Result<String, String> {
    let id = format!("{:016x}", getrandom::u64().unwrap_or(clock::now().to_bits()))[..10].to_string();
    (one["id"], one["ts"], one["undone"]) = (id.as_str().into(), clock::now().into(), false.into());
    let _one = hold();
    let mut all = load(p);
    all.push(one);
    keep(p, &all).map(|_| id)
}

/// The changes, newest first, in words. What a persona's text was is kept for undoing, and never handed back here.
pub fn recent(p: &Paths, most: usize) -> Value {
    load(p).iter().rev().take(most).map(|e| ["id", "ts", "who", "kind", "label", "scope", "before", "after", "undone"].iter().map(|k| (k.to_string(), e[*k].clone())).collect::<Map<_, _>>()).collect()
}

fn undo(p: &Paths, id: &str) -> Did {
    let mut all = load(p);
    let e = if id.is_empty() { all.iter().rev().find(|e| !py::truthy(&e["undone"])).ok_or("There is nothing to undo.")? } else { all.iter().find(|e| e["id"] == id).ok_or("There is no change with that id. recent_changes shows them.")? }.clone();
    if py::truthy(&e["undone"]) { return no("That one is undone already.") }
    let (of, broke) = (s(&e, "persona"), |x: std::io::Error| format!("It could not be put back: {x}"));
    let tell = match s(&e, "kind") {
        "setting" => {
            let key = s(&e, "key");
            let now = field(p, key, of).map(|mut f| f["current"].take()).unwrap_or_default();
            if !py::same(&now, &e["value"]) { return no(format!("{} has changed again since, so it was left as it is.", s(&e, "label"))) }
            if e["had"] == true { config::set_field(p, &json!({ "key": key, "value": e["raw"], "persona": of })).map_err(why)?.1 }
            else {
                if of.is_empty() { config::unset(p, key).map_err(why)? } else { let _one = config::hold(); personas::clear_override(p, of, key).map_err(broke)?; }
                Some(json!({ "what": "config", "key": key, "persona": of }))
            }
        }
        "persona_text" => {
            if !personas::exists(p, of) { return no("That persona is gone.") }
            if personas::text(p, of) != s(&e, "text_after") { return no("Its text has changed again since, so it was left as it is.") }
            personas::save_text(p, of, s(&e, "text_before")).map_err(broke)?;
            Some(json!({ "what": "instructions", "persona": of }))
        }
        "persona_new" => {
            if !personas::exists(p, of) { return no("That persona is gone already.") }
            if personas::assigned(p).values().any(|id| id == of) { return no("An account uses that persona now, so it was left.") }
            personas::delete(p, of).map_err(broke)?;
            None
        }
        _ => return no("That one can't be undone."),
    };
    let _one = hold();
    all = load(p);
    for x in all.iter_mut().filter(|x| x["id"] == e["id"]) { x["undone"] = true.into() }
    keep(p, &all)?;
    Ok(Done(json!({ "undone": true, "change_id": e["id"], "label": e["label"], "back_to": e["before"] }), tell))
}

// The personas

pub fn name_of(p: &Paths, persona: &str) -> String { if personas::exists(p, persona) { personas::named(p, persona).0 } else { "everyone".into() } }

/// The one that is meant: by its id, or by its name, which a model is as likely to send.
fn persona(p: &Paths, said: &str) -> Result<String, String> {
    if personas::exists(p, said) { return Ok(said.into()) }
    personas::ids(p).into_iter().find(|id| personas::named(p, id).0.trim().to_lowercase() == said.to_lowercase()).ok_or_else(|| "There is no persona with that id. list_personas shows them.".into())
}

fn text<'a>(v: &'a Value, what: &str) -> Result<&'a str, String> {
    let Some(t) = v.as_str().filter(|t| !t.trim().is_empty()) else { return no(format!("{what} is empty.")) };
    if t.chars().count() > LONGEST { no(format!("{what} is too long.")) } else { Ok(t) }
}

fn save_text(p: &Paths, id: &str, new: &str, who: &str) -> Did {
    let (name, before) = (name_of(p, id), personas::text(p, id));
    if new == before { return Ok(json!({ "changed": false, "label": name, "note": "Its text is already that." }).into()) }
    personas::save_text(p, id, new).map_err(|e| format!("It could not be saved: {e}"))?;
    let label = format!("{name}'s text");
    // As it reads from now on, to see later whether it was changed since.
    let change = record(p, json!({ "kind": "persona_text", "who": who, "label": label, "scope": name, "persona": id, "text_before": before, "text_after": personas::text(p, id), "before": "", "after": "" }))?;
    Ok(Done(json!({ "changed": true, "change_id": change, "label": label, "for": name, "from": "", "to": "" }), Some(json!({ "what": "instructions", "persona": id }))))
}

fn edited(p: &Paths, id: &str, edits: &Value) -> Result<String, String> {
    let Some(edits) = edits.as_array().filter(|e| !e.is_empty()) else { return no("Say what to replace, and what with.") };
    let mut t = personas::text(p, id);
    // All of them or none: half a persona filled in is worse than either.
    for e in edits {
        let (Some(find), Some(with)) = (e["find"].as_str().filter(|f| !f.is_empty()), e["replace"].as_str()) else { return no("Each edit says what to find and what to replace it with.") };
        match t.matches(find).count() {
            1 => t = t.replacen(find, with, 1),
            0 => return no(format!("'{}' is not in the persona, so nothing was changed. read_persona shows what is.", py::cut(find, 60))),
            n => return no(format!("'{}' is there {n} times, so nothing was changed. Give more of it, so it is there once.", py::cut(find, 60))),
        }
    }
    text(&t.into(), "The text").map(String::from)
}

// The tools

fn change(p: &Paths, a: &Value, on: &str, who: &str) -> Did {
    let key = said(a, "key");
    let f = field(p, &key, on)?;
    let label = &f["label"];
    let Some(raw) = a.get("value") else { return no("Say what to change it to.") };
    // Before anything is made of the value: what a locked one can hold is none of an AI's business.
    let (may, reason) = limit(&key);
    if may == May::Nothing || may != May::Any && f["type"] != "bool" { return no(format!("{} is locked. {reason}", py::text(label))) }
    let new = value(&f, raw)?;
    match may {
        May::Off if new != false => return no(format!("{} can only be switched off from here. {reason}", py::text(label))),
        May::On if new != true => return no(format!("{} can only be switched on from here. {reason}", py::text(label))),
        _ => {}
    }
    let current = &f["current"];
    if new == *current { return Ok(json!({ "changed": false, "label": label, "note": "It is already set to that." }).into()) }
    // How it is written now, to put back exactly: a value of its own or none, in the persona's file or in everyone's.
    let of = if personas::global_only(&key) { "" } else { on };
    let had = of.is_empty() || personas::overridden(&personas::overrides(p, of), &key);
    let raw = config::scoped(p, of).map_err(why)?.1;
    let raw = config::get(&raw, &key).filter(|_| had);
    let Done(saved, tell) = config::set_field(p, &json!({ "key": key, "value": new, "persona": of })).map_err(why)?;
    let (scope, from, to) = (name_of(p, of), short(current), short(&new));
    let id = record(p, json!({ "kind": "setting", "who": who, "key": key, "label": label, "scope": scope, "persona": of, "had": raw.is_some(), "raw": raw, "value": saved["value"], "previous": current, "before": from, "after": to }))?;
    let mut out = json!({ "changed": true, "change_id": id, "key": key, "label": label, "for": scope, "from": from, "to": to });
    if f["requires_restart"] == true { out["needs_restart"] = true.into() }
    Ok(Done(out, tell))
}

/// Runs one. `on`: the persona whose page it is asked from. What the Python half has to hear of it comes with the answer.
pub fn call(p: &Paths, tool: &str, args: &Value, who: &str, on: &str) -> Did {
    let a = if args.is_object() { args } else { &Value::Null };
    let who = py::one_spaced(who);
    let who = if who.is_empty() { "An AI" } else { py::cut(&who, 40) };
    let whose = || { let id = Some(said(a, "persona")).filter(|i| !i.is_empty()).unwrap_or(on.trim().into()); if id.is_empty() { Ok(id) } else { persona(p, &id) } };
    let one = || persona(p, &said(a, "id"));
    // A key that turned up in an answer anyway, pasted into a persona, is taken out on the way back.
    let secrets: Vec<String> = env::read(p).into_iter().filter(|(k, v)| env::secret(k) && v.chars().count() >= 8).map(|(_, v)| v).collect();
    let Done(mut out, tell) = match tool {
        "search_settings" => {
            let query = said(a, "query");
            if query.is_empty() { return no("Say what to look for.") }
            let most = match &a["limit"] { Value::String(t) => t.trim().parse().ok(), v => v.as_f64() }.filter(|n| *n != 0.0).unwrap_or(10.0).clamp(1.0, 30.0) as usize;
            let found = search(fields(p, &whose()?)?, &query, most);
            if found.is_empty() { json!({ "results": [], "note": "Nothing matches those words. Try others." }) } else { json!({ "results": found.iter().map(|f| view(f, false)).collect::<Vec<_>>() }) }.into()
        }
        "get_setting" => view(&field(p, &said(a, "key"), &whose()?)?, true).into(),
        "change_setting" => change(p, a, &whose()?, who)?,
        "undo_change" => undo(p, &said(a, "id"))?,
        "recent_changes" => json!({ "changes": recent(p, 30) }).into(),
        "list_personas" => {
            let given = personas::assigned(p);
            let all: Vec<_> = personas::ids(p).iter().map(|id| {
                // A key in it is taken out before the line is made: that drops characters, and the key would not be known by then.
                let text = clean(personas::text(p, id), &secrets);
                json!({ "id": id, "name": personas::named(p, id).0, "about": personas::vibe(&text), "words": text.split_whitespace().count(), "accounts": given.values().filter(|x| *x == id).count(), "is_default": id == personas::DEFAULT })
            }).collect();
            json!({ "personas": all }).into()
        }
        "read_persona" => { let id = one()?; json!({ "id": id, "name": name_of(p, &id), "text": personas::text(p, &id) }).into() }
        "write_persona" => { let id = one()?; save_text(p, &id, text(&a["text"], "The text")?, who)? }
        "edit_persona" => { let id = one()?; save_text(p, &id, &edited(p, &id, &a["edits"])?, who)? }
        "create_persona" => {
            let name = text(&a["name"], "The name")?.trim();
            let id = personas::create(p, &personas::New { name, color: "", color2: "", from: None, memory: false }).map_err(|e| format!("It could not be made: {e}"))?;
            let name = name_of(p, &id);
            let label = format!("New persona: {name}");
            let change = record(p, json!({ "kind": "persona_new", "who": who, "label": label, "scope": name, "persona": id, "before": "", "after": "" }))?;
            json!({ "changed": true, "change_id": change, "persona_id": id, "label": label, "from": "", "to": "", "text": personas::text(p, &id), "note": "No account uses it until the person gives it to one in the panel." }).into()
        }
        _ => return no(format!("There is no tool called {tool}.")),
    };
    scrub(&mut out, &secrets);
    Ok(Done(out, tell))
}

fn clean(t: String, secrets: &[String]) -> String { secrets.iter().fold(t, |t, x| if t.contains(x.as_str()) { t.replace(x.as_str(), "[hidden]") } else { t }) }
fn scrub(v: &mut Value, secrets: &[String]) {
    match v {
        Value::String(t) => *t = clean(std::mem::take(t), secrets),
        Value::Array(a) => a.iter_mut().for_each(|v| scrub(v, secrets)),
        Value::Object(m) => m.values_mut().for_each(|v| scrub(v, secrets)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every setting the app ships with, against what tests/test_apptools.py asks of the Python half.
    #[test]
    fn what_an_ai_may_change() {
        let may = |k: &str| limit(k).0;
        for k in ["bot.owner_id", "notifications.error_webhook", "bot.local.api_key", "bot.local.base_url", "services.webui.bind", "minecraft.port", "tiktok.enabled", "bot.conservative.until", "x.mentions.skip_strangers", "a.b.token"] { assert_eq!(may(k), May::Nothing, "{k}") }
        for k in ["tiktok.posting.enabled", "bot.allow_dm", "bot.nudge.enabled", "bot.calls.vc", "snapchat.stories", "instagram.accept_requests", "tiktok.posting.per_day"] { assert_eq!(may(k), May::Off, "{k}") }
        for k in ["telegram.dry_run", "bot.conservative.enabled", "whatsapp.groups.only_when_named"] { assert_eq!(may(k), May::On, "{k}") }
        for k in ["bot.typing.wpm_min", "bot.max_reply_tokens", "bot.typo_chance", "bot.message_style.mode"] { assert_eq!(may(k), May::Any, "{k}") }
    }
    #[test]
    fn what_a_value_becomes() {
        let f = |kind: &str| json!({ "key": "bot.x", "label": "It", "type": kind, "min": 5, "max": 90.5, "current": null });
        let v = |kind: &str, raw: Value| value(&f(kind), &raw);
        assert_eq!((v("int", json!("25")), v("int", json!(7.0)), v("float", json!(" 7 "))), (Ok(json!(25)), Ok(json!(7)), Ok(json!(7.0))));
        assert_eq!(v("int", json!("7.5")).unwrap_err(), "It takes a whole number.");
        assert_eq!(v("float", json!(4)).unwrap_err(), "It cannot go below 5.");
        assert_eq!(v("float", json!(91)).unwrap_err(), "It cannot go above 90.5.");
        for no in [json!("inf"), json!("nan"), json!("fast"), json!(true), json!(null), json!([7])] { assert_eq!(v("int", no).unwrap_err(), "It takes a number.") }
        assert_eq!((v("bool", json!("Off ")), v("bool", json!(1)), v("bool", json!("maybe")).is_err()), (Ok(json!(false)), Ok(json!(true)), true));
        assert_eq!((v("str", json!(null)), v("str", json!(5)), v("str", json!({})).unwrap_err()), (Ok(json!("")), Ok(json!("5")), "It takes text.".into()));
    }
    #[test]
    fn in_a_few_words() {
        assert_eq!([json!(true), json!(null), json!([]), json!(0), json!(""), json!(["a", 1]), json!("x")].map(|v| short(&v)), ["on", "not set", "not set", "0", "not set", r#"["a", 1]"#, "x"]);
        assert_eq!(short(&"é".repeat(161).into()).chars().count(), 160);
        assert_eq!(words("Quiet hours, was 2x"), ["quiet", "hour", "was", "2x"]);
    }
}
