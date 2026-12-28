//! The settings: config.yaml, everyone's, with each persona's own on top (app/web/routes/config_routes.py, app/utils/configstore.py).
//! What there is to set, and how it reads, is settings.json: scripts/shared_tables.py writes it from the Python app's.
use crate::{clock, env, paths::{Paths, write_whole}, personas, py, reply::{Answer, Done, No, no}, yaml};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, sync::{Arc, LazyLock, Mutex, MutexGuard}};

pub struct Tables {
    pub schema: Vec<Value>, descriptions: Map<String, Value>, labels: Map<String, Value>, units: Map<String, Value>, sections: Vec<(String, String)>,
    common: HashSet<String>, pub restart: HashSet<String>, hidden: Vec<String>, generic: HashSet<String>, pub global_only: Vec<String>, socials: Vec<(String, String)>,
    /// For a file of settings (settings_io.rs): the tables that move whole, the ones that are yours or say where things go, and names.
    pub whole: Vec<String>, pub personal: Map<String, Value>, pub careful: Map<String, Value>, pub names: Map<String, Value>,
}

pub static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let mut t: Map<String, Value> = serde_json::from_str(include_str!("settings.json")).expect("settings.json");
    let mut take = |k: &str| t.remove(k).unwrap_or_default();
    let list = |v: Value| -> Vec<String> { v.as_array().into_iter().flatten().map(py::text).collect() };
    let table = |v: Value| match v { Value::Object(m) => m, _ => Map::new() };
    Tables {
        schema: match take("schema") { Value::Array(a) => a, _ => Vec::new() },
        descriptions: table(take("descriptions")), labels: table(take("labels")), units: table(take("units")),
        sections: take("sections").as_array().into_iter().flatten().map(|p| (py::text(&p[0]), py::text(&p[1]))).collect(),
        common: list(take("common")).into_iter().collect(), restart: list(take("restart")).into_iter().collect(), hidden: list(take("hidden")),
        generic: list(take("generic")).into_iter().collect(), global_only: list(take("global_only")),
        socials: table(take("socials")).into_iter().map(|(k, v)| (k, py::text(&v))).collect(),
        whole: list(take("whole")), personal: table(take("personal")), careful: table(take("careful")), names: table(take("names")),
    }
});

/// Reading, changing and writing is one step.
pub fn hold() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Everyone's settings.
pub fn base(p: &Paths) -> Result<Arc<Value>, No> {
    match yaml::read(&p.config("config.yaml")) {
        Some(Ok(v)) => Ok(v),
        Some(Err(e)) => no(500, format!("config.yaml can't be read: {e}")),
        None => no(500, "There is no config.yaml."),
    }
}

/// The settings an account with this persona runs with, or everyone's.
fn of(p: &Paths, persona: &str) -> Result<Arc<Value>, No> {
    let base = base(p)?;
    if persona.is_empty() { return Ok(base) }
    let own = personas::overrides(p, persona);
    if own.is_empty() { return Ok(base) }
    let mut all = if base.is_object() { (*base).clone() } else { json!({}) };
    for (k, v) in own { put(&mut all, &k, v, true).ok(); }
    Ok(Arc::new(all))
}

pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> { key.split('.').try_fold(v, |v, k| v.as_object()?.get(k)) }

/// `over`: what is in the way and not a table is replaced by one. Otherwise its name comes back.
pub fn put(v: &mut Value, key: &str, new: Value, over: bool) -> Result<(), String> {
    let (path, last) = key.rsplit_once('.').unwrap_or(("", key));
    let mut at = v;
    for k in path.split('.').filter(|_| !path.is_empty()) {
        at = at.as_object_mut().ok_or(k)?.entry(k).or_insert_with(|| json!({}));
        if !at.is_object() { if over { *at = json!({}) } else { return Err(k.into()) } }
    }
    at.as_object_mut().ok_or(last)?.insert(last.into(), new);
    Ok(())
}

/// Written whole, after a copy in backups. Only the newest forty of those are kept: every slider let go of makes one.
fn write(p: &Paths, v: &Value) -> Result<(), No> {
    let (path, backups) = (p.config("config.yaml"), p.data.join("backups"));
    let done = (|| {
        if path.is_file() {
            fs::create_dir_all(&backups)?;
            fs::copy(&path, backups.join(format!("config-{}.yaml", clock::secs())))?;
            let mut old: Vec<_> = fs::read_dir(&backups)?.flatten().filter(|e| { let n = e.file_name(); let n = n.to_string_lossy(); n.starts_with("config-") && n.ends_with(".yaml") })
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
            old.sort();
            for (_, f) in old.iter().rev().skip(40) { let _ = fs::remove_file(f); }
        }
        yaml::write(&path, v, false)
    })();
    done.or_else(|e: std::io::Error| no(500, format!("The settings could not be saved: {e}")))
}

/// Which socials are on, in the order they are shown: both of a social's switches, and one that isn't written down is on.
fn socials(v: &Value) -> Vec<bool> {
    let on = |s: Option<&Value>| s.and_then(|s| s.as_object()?.get("enabled")).is_none_or(py::truthy);
    TABLES.socials.iter().map(|(name, service)| on(v.get(name)) && on(get(v, &format!("services.{service}")))).collect()
}

/// The names of the ones these settings have on.
pub fn on(cfg: &Value) -> Vec<&'static str> { TABLES.socials.iter().zip(socials(cfg)).filter(|(_, on)| *on).map(|((n, _), _)| n.as_str()).collect() }

/// The names of the ones that are on. Settings that can't be read switch nothing off.
pub fn socials_on(p: &Paths) -> Vec<&'static str> {
    let on = base(p).map(|v| socials(&v)).unwrap_or(vec![true; TABLES.socials.len()]);
    TABLES.socials.iter().zip(on).filter(|(_, on)| *on).map(|((n, _), _)| n.as_str()).collect()
}

/// The ones that are off, which are shown nowhere.
pub fn socials_off(p: &Paths) -> Vec<&'static str> { let on = socials_on(p); TABLES.socials.iter().map(|(n, _)| n.as_str()).filter(|n| !on.contains(n)).collect() }

/// The settings that name accounts, after one was taken out.
pub fn account_gone(p: &Paths, platform: &str, gone: u32) {
    let moved = |v: &Value| -> Vec<(&str, Value)> { personas::LISTS.iter().filter_map(|k| Some((*k, personas::renumbered(get(v, k)?, platform, gone)?))).collect() };
    if base(p).is_ok_and(|v| moved(&v).is_empty()) { return }
    let _ = change(p, |now| { let mut new = now.clone(); for (k, v) in moved(now) { put(&mut new, k, v, false).ok(); } Ok((new, Value::Null)) });
}

pub fn socials_answer(p: &Paths) -> Answer {
    let on = socials_on(p);
    Ok(json!({ "on": TABLES.socials.iter().map(|(n, _)| (n.clone(), on.contains(&n.as_str()).into())).collect::<Map<_, _>>() }).into())
}

/// The persona the page names: one that exists, or none for everyone.
fn persona(p: &Paths, id: &str) -> Result<String, No> {
    let id = id.trim();
    if id.is_empty() || personas::exists(p, id) { Ok(id.into()) } else { no(404, "There is no such persona.") }
}

/// The persona the page names, and the settings it runs with: everyone's when it names none.
pub fn scoped(p: &Paths, id: &str) -> Result<(String, Arc<Value>), No> { let id = persona(p, id)?; let v = of(p, &id)?; Ok((id, v)) }

/// Several settings at once, for everyone or as a persona's own. `keys`: what of it a persona can have of its own; what is the
/// same as everyone's is not kept there.
pub fn change_for(p: &Paths, id: &str, keys: &[String], with: impl FnOnce(&mut Value)) -> Result<(), No> {
    let _one = hold();
    let (base, mut new) = (base(p)?, (*of(p, id)?).clone());
    with(&mut new);
    if id.is_empty() { return write(p, &new) }
    for k in keys {
        let done = match get(&new, k).filter(|v| !v.is_null()) { Some(v) => personas::set_override(p, id, k, v, &base), None => personas::clear_override(p, id, k).map(|_| ()) };
        if let Err(e) = done { return no(500, e.to_string()) }
    }
    Ok(())
}

pub fn all(p: &Paths, id: &str) -> Answer { Ok((*of(p, &persona(p, id)?)?).clone().into()) }

/// As text: a page that parsed the owner's ID and sent it back would round it.
pub fn raw(p: &Paths) -> Answer { Ok(json!({ "text": serde_json::to_string_pretty(&*base(p)?).unwrap_or_default() }).into()) }

fn replace(p: &Paths, new: &Value) -> Answer {
    if !new.is_object() { return no(400, "config must be an object") }
    // Everything that reads it needs this part: half a save must not wipe the file.
    if new.get("bot").is_none() { return no(400, "config is missing the required 'bot' section") }
    let _one = hold();
    let before = base(p).map(|v| socials(&v)).unwrap_or_default();
    write(p, new)?;
    Ok(Done(json!({ "ok": true }), Some(json!({ "what": "config", "socials": socials(new) != before }))))
}

/// Everyone's settings read, changed and written, with nobody else in between.
pub fn change(p: &Paths, with: impl FnOnce(&Value) -> Result<(Value, Value), No>) -> Answer {
    let _one = hold();
    let was = base(p)?;
    let (new, answer) = with(&was)?;
    if new.get("bot").is_none() { return no(400, "config is missing the required 'bot' section") }
    write(p, &new)?;
    Ok(Done(answer, Some(json!({ "what": "config", "socials": socials(&new) != socials(&was) }))))
}

/// Takes a setting back out of config.yaml, for one that was not written there.
pub fn unset(p: &Paths, key: &str) -> Result<(), No> {
    let _one = hold();
    let mut new = (*base(p)?).clone();
    let (path, last) = key.rsplit_once('.').unwrap_or(("", key));
    let table = path.split('.').filter(|k| !k.is_empty()).try_fold(&mut new, |v, k| v.get_mut(k)).and_then(Value::as_object_mut);
    if table.and_then(|t| t.shift_remove(last)).is_some() { write(p, &new) } else { Ok(()) }
}

/// JSON sent as text, so that the page has not rounded an ID in it.
pub fn parsed(body: &Value) -> Result<Value, No> {
    let Some(text) = body["text"].as_str().filter(|t| !t.trim().is_empty()) else { return no(400, "The file is empty.") };
    if text.len() > 2_000_000 && text.chars().count() > 2_000_000 { return no(400, "That file is too big to be a settings file.") }
    serde_json::from_str(text).or_else(|e| no(400, format!("That is not valid JSON: {e}")))
}

pub fn set_raw(p: &Paths, body: &Value) -> Answer { replace(p, &parsed(body)?) }

pub fn set_all(p: &Paths, body: &Value) -> Answer { replace(p, &body["config"]) }

pub fn set_field(p: &Paths, body: &Value) -> Answer {
    let id = persona(p, &py::text_or_empty(&body["persona"]))?;
    let Some(key) = body["key"].as_str().filter(|k| !k.is_empty()) else { return no(400, "key required") };
    let _one = hold();
    let now = of(p, &id)?;
    let mut value = body["value"].clone();
    // What it holds now says what the page's text stands for: an ID, or a list edited as JSON.
    if let (Some(was), Some(text)) = (get(&now, key), value.as_str()) {
        if was.is_i64() || was.is_u64() {
            let t = text.trim();
            match serde_json::from_str::<Value>(t).ok().filter(|v| v.is_i64() || v.is_u64()).or_else(|| t.parse::<i64>().ok().filter(|_| !t.starts_with('+')).map(Value::from)) {
                Some(n) => value = n,
                None if key.ends_with("_id") => return no(400, format!("{key} should be a number")),
                None => {}
            }
        } else if was.is_array() || was.is_object() {
            let Ok(v) = serde_json::from_str::<Value>(text) else { return no(400, format!("{key} expects a list, and that is not valid JSON")) };
            if v.is_array() != was.is_array() || v.is_object() != was.is_object() { return no(400, format!("{key} expects a {}", if was.is_array() { "list" } else { "dict" })) }
            value = v;
        }
    }
    let base = base(p)?;
    if !id.is_empty() && !personas::global_only(key) {
        if let Err(e) = personas::set_override(p, &id, key, &value, &base) { return no(500, e.to_string()) }
        return Ok(Done(json!({ "ok": true, "value": value, "scope": "persona" }), Some(json!({ "what": "config", "key": key, "persona": id }))));
    }
    let mut new = (*base).clone();
    if let Err(part) = put(&mut new, key, value.clone(), false) { return no(400, format!("{key}: {part} is not a mapping")) }
    write(p, &new)?;
    let switch = TABLES.socials.iter().any(|(name, service)| key == format!("{name}.enabled") || key == format!("services.{service}.enabled"));
    Ok(Done(json!({ "ok": true, "value": value, "scope": "everyone" }), Some(json!({ "what": "config", "key": key, "socials": switch }))))
}

/// The same words, whatever the case, the spaces and the kind of quotes.
fn phrase(s: &str) -> String {
    let straight: String = s.chars().map(|c| match c { '\u{2019}' | '\u{2018}' | '\u{2bc}' | '\u{2032}' | '\u{b4}' | '`' => '\'', '\u{201c}' | '\u{201d}' => '"', c => c }).collect();
    straight.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A reply that read like an assistant's, added to what counts as a refusal.
pub fn add_refusal(p: &Paths, body: &Value) -> Answer {
    const KEY: &str = "bot.refusal.extra_phrases";
    let new: String = py::text_or_empty(&body["phrase"]).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    if new.chars().count() < 3 { return no(400, "too short to be a phrase") }
    let _one = hold();
    let mut cfg = (*base(p)?).clone();
    let mut all: Vec<String> = get(&cfg, KEY).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let on = get(&cfg, "bot.refusal.enabled") != Some(&Value::Bool(false));
    if all.iter().any(|x| phrase(x) == phrase(&new)) { return Ok(json!({ "ok": true, "added": false, "phrases": all, "enabled": on }).into()) }
    all.push(new);
    if let Err(part) = put(&mut cfg, KEY, json!(all), false) { return no(400, format!("{KEY}: {part} is not a mapping")) }
    write(p, &cfg)?;
    Ok(Done(json!({ "ok": true, "added": true, "phrases": all, "enabled": on }), Some(json!({ "what": "config", "key": KEY }))))
}

fn hidden(key: &str) -> bool { TABLES.hidden.iter().any(|h| key == h || key.strip_prefix(h.as_str()).is_some_and(|r| r.starts_with('.'))) }

pub fn section(key: &str) -> &'static str { TABLES.sections.iter().find(|(s, _)| key == s || key.strip_prefix(s.as_str()).is_some_and(|r| r.starts_with('.'))).map_or("General", |(_, n)| n) }

pub fn label(key: &str) -> Value {
    if let Some(l) = TABLES.labels.get(key) { return l.clone() }
    let parts: Vec<&str> = key.split('.').collect();
    let leaf = parts[parts.len() - 1];
    // "services.discord.enabled" is "Discord enabled": a list of four called "Enabled" says nothing.
    if TABLES.generic.contains(leaf) && parts.len() >= 3 { return py::capitalize(format!("{} {}", parts[parts.len() - 2], leaf).replace('_', " ").trim()).into() }
    py::capitalize(&leaf.replace('_', " ")).into()
}

fn leaves<'a>(v: &'a Value, prefix: &str, out: &mut Vec<(String, &'a Value)>) {
    for (k, v) in v.as_object().into_iter().flatten() {
        let k = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        if v.is_object() { leaves(v, &k, out) } else { out.push((k, v)) }
    }
}

/// A value a page can hold: it rounds a whole number past 2^53, so that goes as text.
pub fn page_safe(v: &Value) -> Value {
    match v {
        Value::Number(n) if n.as_i64().map_or(n.is_u64(), |n| n.unsigned_abs() > (1 << 53) - 1) => n.to_string().into(),
        Value::Array(a) => a.iter().map(page_safe).collect(),
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), page_safe(v))).collect::<Map<_, _>>().into(),
        v => v.clone(),
    }
}

/// Every setting, described. One in the file that the list doesn't know is there too, named after its key.
pub fn schema(p: &Paths, id: &str) -> Answer {
    let t = &*TABLES;
    let id = persona(p, id)?;
    let (cfg, base) = (of(p, &id)?, base(p)?);
    let own = personas::overrides(p, &id);
    let about = |f: &mut Map<String, Value>, key: &str| {
        f.insert("description".into(), t.descriptions.get(key).cloned().unwrap_or("".into()));
        f.insert("unit".into(), t.units.get(key).cloned().unwrap_or("".into()));
        f.insert("requires_restart".into(), t.restart.contains(key).into());
        f.insert("common".into(), t.common.contains(key).into());
    };
    let mut out: Vec<Map<String, Value>> = Vec::with_capacity(t.schema.len() + 32);
    let mut seen: HashSet<&str> = HashSet::new();
    for f in &t.schema {
        let key = f["key"].as_str().unwrap_or("");
        if hidden(key) { continue }
        let mut f = f.as_object().cloned().unwrap_or_default();
        let mut now = get(&cfg, key).cloned().unwrap_or_default();
        // Not in this config.yaml yet is not off: what the app uses then.
        if now.is_null() { now = f.get("default").cloned().unwrap_or_default() }
        if key.ends_with("_id") && f["type"] == "int" {
            f.insert("type".into(), "str".into());
            now = if now.is_null() { "".into() } else { py::text(&now).into() };
        }
        f.insert("current".into(), now);
        about(&mut f, key);
        out.push(f);
        seen.insert(key);
    }
    let mut rest = Vec::new();
    leaves(&cfg, "", &mut rest);
    for (key, v) in &rest {
        if seen.contains(key.as_str()) || hidden(key) { continue }
        let kind = match v { Value::Bool(_) => "bool", Value::Number(n) if n.is_f64() => "float", Value::Number(_) => "int", Value::Array(_) => "json", _ => "str" };
        let mut f = Map::new();
        f.insert("key".into(), key.as_str().into());
        f.insert("type".into(), kind.into());
        f.insert("label".into(), label(key));
        f.insert("section".into(), section(key).into());
        about(&mut f, key);
        f.insert("current".into(), (*v).clone());
        out.push(f);
        seen.insert(key);
    }
    for f in &mut out {
        let key = f["key"].as_str().unwrap_or("").to_string();
        f.insert("global_only".into(), personas::global_only(&key).into());
        if id.is_empty() { continue }
        f.insert("overridden".into(), personas::overridden(&own, &key).into());
        f.insert("base".into(), get(&base, &key).map(page_safe).unwrap_or_default());
    }
    let who = if id.is_empty() { Value::Null } else { let (name, color) = personas::named(p, &id); json!({ "id": id, "name": name, "color": color }) };
    Ok(json!({ "fields": out, "persona": who }).into())
}

pub fn instructions(p: &Paths) -> Answer { Ok(json!({ "text": py::read(&p.config("instructions.txt")).unwrap_or_default() }).into()) }

/// Default's text, the one before it kept in backups.
pub fn set_instructions(p: &Paths, body: &Value) -> Answer {
    let text = match &body["text"] { Value::Null => "", Value::String(s) => s, _ => return no(400, "text must be text") };
    let _one = hold();
    let (path, backups) = (p.config("instructions.txt"), p.data.join("backups"));
    let done = fs::create_dir_all(&backups).and_then(|_| if path.exists() { fs::copy(&path, backups.join(format!("instructions-{}.txt", clock::secs()))).map(|_| ()) } else { Ok(()) }).and_then(|_| write_whole(&path, text));
    if let Err(e) = done { return no(500, e.to_string()) }
    Ok(Done(json!({ "ok": true }), Some(json!({ "what": "instructions" }))))
}

pub fn secrets(p: &Paths) -> Answer { Ok(json!({ "secrets": env::read(p).iter().map(|(k, v)| (k.clone(), if env::secret(k) { env::mask(v) } else { v.clone() }.into())).collect::<Map<String, Value>>() }).into()) }

pub fn set_secrets(p: &Paths, body: &Value) -> Answer {
    let _one = env::hold();
    let mut values = env::read(p);
    for (k, v) in body["secrets"].as_object().into_iter().flatten() {
        let Some(v) = v.as_str() else { continue };
        if !(env::secret(k) && v.matches('…').count() == 1) { values.insert(k.clone(), v.into()); }
    }
    if let Err(e) = env::write(p, &values) { return no(500, e.to_string()) }
    Ok(json!({ "ok": true }).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_setting_deep_down() {
        let mut v = json!({ "a": { "b": 1 }, "n": null });
        assert!(put(&mut v, "a.c.d", json!(2), false).is_ok() && put(&mut v, "top", json!([]), false).is_ok());
        assert_eq!((get(&v, "a.c.d"), get(&v, "a.b.x"), get(&v, "top")), (Some(&json!(2)), None, Some(&json!([]))));
        assert_eq!((put(&mut v, "a.b.x", json!(1), false), put(&mut v, "n.x", json!(1), false)), (Err("b".into()), Err("n".into())));
        assert!(put(&mut v, "a.b.x", json!(1), true).is_ok());
        assert_eq!(v["a"]["b"], json!({ "x": 1 }));
    }
    #[test]
    fn what_a_page_can_hold() {
        assert_eq!(page_safe(&json!([9007199254740991u64, 9007199254740992u64, -9007199254740992i64, 1.5, u64::MAX])), json!([9007199254740991u64, "9007199254740992", "-9007199254740992", 1.5, "18446744073709551615"]));
    }
    #[test]
    fn names() {
        assert_eq!((label("services.new_one.enabled"), label("bot.some_thing"), label("bot.calls.engine")), ("New one enabled".into(), "Some thing".into(), "How it talks".into()));
        assert_eq!(phrase("  I\u{2019}m  an \u{201c}AI\u{201d} "), "i'm an \"ai\"");
    }
}
