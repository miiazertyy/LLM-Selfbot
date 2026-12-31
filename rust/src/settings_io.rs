//! The settings as a file to keep or share (app/web/settings_io.py). One from anywhere is read setting by setting, checked
//! against what each holds here, and shown as a list to pick from before anything is written. Yours (who owns the bot, the
//! key of the local server) stay out of an export unless asked for, and are taken from a file only when ticked.
use crate::{VERSION, clock, config::{self, TABLES}, paths::Paths, py, reply::{Answer, Done, No, no}, yaml};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, sync::LazyLock};

static FIELDS: LazyLock<HashMap<&str, &Value>> = LazyLock::new(|| TABLES.schema.iter().filter_map(|f| Some((f["key"].as_str()?, f))).collect());
/// What the app ships with: what a setting holds when there is none here yet.
static SHIPPED: LazyLock<Value> = LazyLock::new(|| yaml::parse(include_str!("../../resources/config.yaml")).unwrap_or_default());

/// Yours, not a preference. Anything added later that is a secret by its name is too.
pub fn personal(key: &str) -> bool {
    let last = key.rsplit('.').next().unwrap_or("").to_lowercase();
    TABLES.personal.contains_key(key) || ["token", "secret", "password", "webhook", "apikey", "api_key"].iter().any(|w| last.contains(w))
}

pub fn label(key: &str) -> Value {
    let given = TABLES.names.get(key).or_else(|| FIELDS.get(key).map(|f| &f["label"])).filter(|l| py::truthy(l));
    given.cloned().unwrap_or_else(|| config::label(key))
}

/// Every setting by its dotted key. The tables whose own keys are names someone chose stay whole.
fn flat<'a>(v: &'a Value, prefix: &str, out: &mut IndexMap<String, &'a Value>) {
    for (k, v) in v.as_object().into_iter().flatten() {
        let k = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        if v.is_object() && !TABLES.whole.contains(&k) { flat(v, &k, out) } else { out.insert(k, v); }
    }
}
pub fn flatten(v: &Value) -> IndexMap<String, &Value> { let mut out = IndexMap::new(); flat(v, "", &mut out); out }

pub fn export(p: &Paths, all: bool) -> Answer {
    let cfg = config::base(p)?;
    let mut settings = json!({});
    for (k, v) in flatten(&cfg) { if all || !personal(&k) { config::put(&mut settings, &k, v.clone(), false).ok(); } }
    let count = flatten(&settings).len();
    let at = chrono::DateTime::from_timestamp_secs(clock::secs() as i64).unwrap_or_default();
    let file = json!({ "app": "LLMSelfbot", "kind": "settings", "format": 1, "version": *VERSION, "exported_at": at.format("%Y-%m-%dT%H:%M:%SZ").to_string(), "personal": all, "settings": settings });
    // As text: a page that parsed the owner's ID and wrote it back would round it.
    Ok(json!({ "filename": format!("llmselfbot-settings-{}.json", clock::local(at.timestamp()).format("%Y-%m-%d")), "text": serde_json::to_string_pretty(&file).unwrap_or_default() + "\n", "count": count }).into())
}

/// The settings in a file and what its header says. config.yaml saved as JSON will do as well.
fn unwrap(file: &Value) -> Result<(&Value, Value), No> {
    if file["settings"].is_object() && (file["kind"] == "settings" || file["app"] == "LLMSelfbot") {
        return Ok((&file["settings"], ["version", "exported_at", "personal", "format"].iter().map(|k| (k.to_string(), file[k].clone())).collect::<Map<_, _>>().into()));
    }
    if ["bot", "services", "discord", "snapchat", "notifications"].iter().any(|k| file[k].is_object()) { return Ok((file, json!({}))) }
    no(400, "That is not a settings file from this app.")
}

fn kind(v: &Value) -> &'static str {
    match v { Value::Null => "none", Value::Bool(_) => "bool", Value::Number(_) => "number", Value::String(_) => "text", Value::Array(_) => "list", Value::Object(_) => "table" }
}
fn inside(v: &Value) -> Vec<&Value> { match v { Value::Array(a) => a.iter().collect(), Value::Object(m) => m.values().collect(), _ => Vec::new() } }

/// What to write for a setting, or why not. `here` is what it holds now, `base` what the app ships with.
pub fn check(key: &str, v: &Value, here: Option<&Value>, base: Option<&Value>) -> Result<Value, &'static str> {
    let field = FIELDS.get(key);
    let default = field.and_then(|f| f.get("default"));
    let known: Vec<&Value> = [here, base, default].into_iter().flatten().filter(|v| !v.is_null()).collect();
    let want = match field.map(|f| f["type"].as_str().unwrap_or("")) { Some("bool") => Some("bool"), Some("int" | "float") => Some("number"), Some("str") => Some("text"), _ => known.first().map(|v| kind(v)) };
    if v.is_null() {
        // Empty is a value for some ("whatever the provider does"), not for the rest.
        let may = |v: Option<&Value>| v.is_none_or(Value::is_null);
        return if may(here) || may(base) || default.is_some_and(Value::is_null) { Ok(Value::Null) } else { Err("cannot be left empty") };
    }
    let Some(want) = want else { return if matches!(kind(v), "bool" | "number" | "text") { Ok(v.clone()) } else { Err("is not a plain value") } };
    if kind(v) != want {
        return Err(match want { "bool" => "should be on or off", "number" => "should be a number", "text" => "should be text", "list" => "should be a list", _ => "should be a table" });
    }
    match want {
        "number" if v.is_f64() && field.map_or_else(|| known.iter().all(|v| v.is_i64() || v.is_u64()), |f| f["type"] == "int") => {
            let n = v.as_f64().unwrap_or(0.5);
            return if n.fract() == 0.0 { Ok(if n.abs() < 9e18 { (n as i64).into() } else { v.clone() }) } else { Err("should be a whole number") };
        }
        "text" if v.as_str().is_some_and(|t| t.len() > 20_000 && t.chars().count() > 20_000) => return Err("is too long"),
        // Each entry of a kind this one's entries are, here or as shipped: text where it keeps text, rows where it keeps rows.
        "list" | "table" => {
            let kinds: HashSet<&str> = known.iter().filter(|v| kind(v) == want).flat_map(|v| inside(v)).map(kind).collect();
            if !kinds.is_empty() && inside(v).into_iter().any(|x| !kinds.contains(kind(x))) { return Err("holds entries of the wrong kind") }
        }
        _ => {}
    }
    Ok(v.clone())
}

/// What taking in this file would change, setting by setting.
fn plan(now: &Value, file: &Value) -> Result<Value, No> {
    let (settings, meta) = unwrap(file)?;
    let (here, base) = (flatten(now), flatten(&SHIPPED));
    let (mut changes, mut skipped, mut same) = (Vec::new(), Vec::new(), 0);
    for (key, v) in flatten(settings) {
        let (k, h, b) = (key.as_str(), here.get(&key).copied(), base.get(&key).copied());
        if h.is_none() && b.is_none() && !FIELDS.contains_key(k) { skipped.push(json!({ "key": k, "label": label(k), "reason": "Not a setting in this version" })); continue }
        let new = match check(k, v, h, b) { Ok(v) => v, Err(why) => { skipped.push(json!({ "key": k, "label": label(k), "reason": format!("It {why}") })); continue } };
        let old = h.or_else(|| FIELDS.get(k).and_then(|f| f.get("default"))).or(b).cloned().unwrap_or_default();
        if kind(&new) == kind(&old) && py::same(&new, &old) { same += 1; continue }
        let (mine, careful) = (personal(k), TABLES.careful.get(k));
        let why = TABLES.personal.get(k).or(careful).cloned().unwrap_or_else(|| if mine { "A secret" } else { "" }.into());
        changes.push(json!({ "key": k, "label": label(k), "section": config::section(k), "old": old, "new": new, "guarded": mine || careful.is_some(), "why": why, "restart": TABLES.restart.contains(k) }));
    }
    Ok(json!({ "meta": meta, "changes": changes, "same": same, "skipped": skipped }))
}

pub fn preview(p: &Paths, body: &Value) -> Answer { let file = config::parsed(body)?; Ok(config::page_safe(&plan(&*config::base(p)?, &file)?).into()) }

/// Writes the ones that were picked. The page names them; what they hold comes from the file, checked again here.
pub fn import(p: &Paths, body: &Value) -> Answer {
    let picked: HashSet<String> = body["keys"].as_array().into_iter().flatten().map(py::text).collect();
    if picked.is_empty() { return no(400, "Pick at least one setting to import.") }
    let file = config::parsed(body)?;
    config::change(p, |now| {
        let (mut new, mut done, mut restart) = (now.clone(), 0, Vec::new());
        for c in plan(now, &file)?["changes"].as_array().into_iter().flatten() {
            let key = c["key"].as_str().unwrap_or("");
            if !picked.contains(key) || config::put(&mut new, key, c["new"].clone(), false).is_err() { continue }
            done += 1;
            if c["restart"] == true { restart.push(c["label"].clone()) }
        }
        if done == 0 { return no(400, "None of those settings could be imported.") }
        Ok((new, json!({ "ok": true, "applied": done, "restart": restart })))
    })
}

/// What the log says about it.
pub fn said(done: &Done) -> String { let n = done.0["applied"].as_u64().unwrap_or(0); format!("Imported {n} setting{} from a file", if n == 1 { "" } else { "s" }) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_a_setting_takes() {
        let c = |key: &str, v: Value, here: Value| check(key, &v, Some(&here), None);
        assert_eq!(c("mine.n", json!(2.0), json!(1)), Ok(json!(2)));
        assert_eq!(c("mine.n", json!(2.0), json!(1.5)), Ok(json!(2.0)));
        assert_eq!(c("mine.n", json!(2.5), json!(1)), Err("should be a whole number"));
        assert_eq!(c("mine.n", json!(true), json!(1)), Err("should be a number"));
        assert_eq!(c("mine.l", json!([1]), json!(["a"])), Err("holds entries of the wrong kind"));
        assert_eq!(c("mine.l", json!([1]), json!([])), Ok(json!([1])));
        assert_eq!(check("mine.new", &json!({}), None, None), Err("is not a plain value"));
    }
    #[test]
    fn whose_it_is() {
        for k in ["bot.owner_id", "a.my_Token", "x.apikey", "x.api_key"] { assert!(personal(k), "{k}") }
        for k in ["bot.trigger", "token.limit", "x.api__key"] { assert!(!personal(k), "{k}") }
    }
}
