//! Where each AI job runs (app/utils/providers.py): the providers there are, their keys, and the plan. Replies are a chain,
//! tried top to bottom; every other job has a chain of its own, and Groq's model behind it.
//! The built-in ones are providers.json, which scripts/shared_tables.py writes from the Python app's.
use crate::{config::{self, get}, env::{self, Env}, keys::example, own::{self, Row}, paths::Paths, py, reply::No};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

pub static TABLES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("providers.json")).expect("providers.json"));

#[derive(Clone)]
pub struct Provider { pub id: String, pub name: String, pub env: String, pub base_url: String, site: String, blurb: String, pub jobs: Vec<String>, cost: String, cost_note: String, pub own: Option<Row> }

static BUILT_IN: LazyLock<Vec<Provider>> = LazyLock::new(|| TABLES["providers"].as_array().into_iter().flatten().map(|p| {
    let s = |k: &str| py::text_or_empty(&p[k]);
    Provider { id: s("id"), name: s("name"), env: s("env"), base_url: s("base_url"), site: s("site"), blurb: s("blurb"), jobs: strings(&p["jobs"]), cost: s("cost"), cost_note: s("cost_note"), own: None }
}).collect());

pub fn strings(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect() }

impl From<Row> for Provider {
    fn from(r: Row) -> Self {
        let at = crate::address::split(&r.base_url).map_or("", |u| u.at).to_string();
        Provider { id: r.id.clone(), name: r.name.clone(), env: own::key_line(&r.id), base_url: r.base_url.clone(), site: r.base_url.clone(), blurb: format!("Yours, at {at}."), jobs: r.jobs.clone(), cost: String::new(), cost_note: String::new(), own: Some(r) }
    }
}

impl Provider {
    pub fn does(&self, job: &str) -> bool { self.jobs.iter().any(|j| j == job) }
    /// Its keys in .env, as keys.rs takes them.
    pub fn family(&self) -> Value { json!({ "prefix": self.env, "label": format!("{} API key", self.name), "secret": true, "extras": [], "provider": true }) }
}

/// The jobs besides replies.
pub fn jobs() -> impl Iterator<Item = &'static String> { TABLES["jobs"].as_object().into_iter().flatten().map(|(k, _)| k) }
pub fn spec(job: &str, k: &str) -> &'static str { TABLES["jobs"][job][k].as_str().unwrap_or("") }

/// A model for a job.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub provider: String, pub model: String, pub voice: Option<String> }

impl Entry {
    pub fn new(provider: &str, model: &str) -> Self { Entry { provider: provider.into(), model: model.into(), voice: None } }
    pub fn same(&self, o: &Entry) -> bool { self.provider == o.provider && self.model == o.model }
    pub fn json(&self) -> Value {
        let mut v = json!({ "provider": self.provider, "model": self.model });
        if let Some(x) = &self.voice { v["voice"] = x.as_str().into() }
        v
    }
}

/// bot.local, with what it holds when nothing is written there (app/utils/localai.py).
#[derive(Clone)]
pub struct Local {
    pub enabled: bool, pub base_url: String, pub model: String, pub api_key: String, pub vision: bool, pub vision_model: String, pub stt_model: String, pub tts_model: String, pub tts_voice: String,
    /// Whether its server starts with the app.
    pub autostart: bool,
    /// How many tokens a model is given room for, by a server the app starts.
    pub context_length: i64,
}

impl Local {
    pub fn json(&self) -> Value {
        json!({ "enabled": self.enabled, "base_url": self.base_url, "model": self.model, "api_key": self.api_key, "vision": self.vision, "vision_model": self.vision_model, "stt_model": self.stt_model, "tts_model": self.tts_model, "tts_voice": self.tts_voice,
            "autostart": self.autostart, "context_length": self.context_length })
    }
}

/// Whatever someone typed as the address of the server on this computer, as the address of its API.
pub fn local_url(typed: &str) -> String {
    let url = typed.trim().trim_end_matches('/');
    if url.is_empty() { return "http://127.0.0.1:11434/v1".into() }
    let url = if url.contains("://") { url.to_string() } else { format!("http://{url}") };
    if url.ends_with("/v1") { url } else { url + "/v1" }
}

/// What is known about providers right now: the settings, .env, and everyone in the list. Read once for each question.
pub struct Known { pub cfg: Arc<Value>, pub env: Env, pub all: Vec<Provider> }

impl Known {
    pub fn of(cfg: Arc<Value>, env: Env) -> Self {
        let own = get(&cfg, "bot.providers").map(own::rows).unwrap_or_default();
        Known { all: BUILT_IN.iter().cloned().chain(own.into_iter().map(Provider::from)).collect(), cfg, env }
    }
    pub fn read(p: &Paths) -> Result<Self, No> { Ok(Self::of(config::base(p)?, env::read(p))) }

    pub fn get(&self, id: &str) -> Option<&Provider> { self.all.iter().find(|p| p.id == id) }
    pub fn bot(&self, key: &str) -> &Value { self.cfg.get("bot").and_then(|b| get(b, key)).unwrap_or(&Value::Null) }
    pub fn text(&self, key: &str) -> String { py::text_or_empty(self.bot(key)) }
    /// A setting that is not about models, as text.
    pub fn other(&self, part: &str, key: &str) -> String { self.cfg.get(part).and_then(|b| get(b, key)).map(py::text_or_empty).unwrap_or_default() }

    /// A real value: from .env, which the panel edits, else what the app was started with.
    fn value(&self, name: &str) -> Option<String> {
        self.env.get(name).cloned().or_else(|| std::env::var(name).ok()).map(|v| v.trim().to_string()).filter(|v| !example(v))
    }

    /// Every key it has, in the order they are tried: NAME, then NAME_1, NAME_2 and so on.
    pub fn keys(&self, p: &Provider) -> Vec<String> {
        if p.env.is_empty() { return Vec::new() }
        let mut out: Vec<String> = Vec::new();
        for k in std::iter::once(p.env.clone()).chain((1..=50).map(|i| format!("{}_{i}", p.env))) { if let Some(v) = self.value(&k).filter(|v| !out.contains(v)) { out.push(v) } }
        // One that wants none still gets asked.
        if out.is_empty() && p.own.as_ref().is_some_and(|o| o.no_key) { out.push("none".into()) }
        out
    }

    /// Groq's keys by their names: each has limits of its own (left.rs).
    pub fn named_keys(&self, p: &Provider) -> Vec<(String, String)> { (1..=50).filter_map(|i| { let k = format!("{}_{i}", p.env); self.value(&k).map(|v| (k, v)) }).collect() }

    /// What a key's limits are kept under: for Groq the name it has in .env.
    pub fn key_name(&self, p: &Provider, key: &str) -> String {
        if p.id != "groq" { return String::new() }
        self.named_keys(p).into_iter().find(|(_, k)| k == key).map_or(p.env.clone(), |(name, _)| name)
    }

    /// "Groq · openai/gpt-oss-120b", for the log.
    pub fn label(&self, e: &Entry) -> String { format!("{} · {}", self.get(&e.provider).map_or(&e.provider, |p| &p.name), e.model) }

    /// The settings a reply is written with (bot.sampling), of those this provider takes. What isn't set is not sent.
    pub fn sampling(&self, p: &Provider) -> Map<String, Value> {
        let few = matches!(&p.id[..], "anthropic" | "gemini" | "local");
        [("temperature", 0.0, 2.0), ("top_p", 0.0, 1.0), ("frequency_penalty", -2.0, 2.0), ("presence_penalty", -2.0, 2.0)].iter().take(if few { 2 } else { 4 }).filter_map(|(k, low, high)| {
            let v = self.bot(&format!("sampling.{k}"));
            let n = v.as_f64().or_else(|| v.as_bool().map(|b| b as u8 as f64)).or_else(|| v.as_str()?.trim().parse().ok())?;
            Some((k.to_string(), n.clamp(*low, *high).into()))
        }).collect()
    }

    /// Its keys, the ones resting last: not gone, because when all of them are, one may have come back.
    pub fn in_order(&self, p: &Provider) -> Vec<String> {
        let resting = RESTING.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.keys(p);
        all.sort_by_key(|k| resting.get(&(p.id.clone(), k.clone())).is_some_and(|until| *until > Instant::now()));
        all
    }

    /// The same, to ask a model for something: this computer has one too then, and takes whatever it is given.
    pub fn to_ask(&self, p: &Provider) -> Vec<String> {
        if p.id != "local" { return self.in_order(p) }
        if self.base_url(p).is_empty() { return Vec::new() }
        vec![self.local().api_key]
    }

    /// What says who is asking.
    pub fn who(&self, p: &Provider, key: &str) -> Vec<(String, String)> {
        let mut out = match &p.own { Some(o) => own_who(o, key), None => vec![("Authorization".into(), format!("Bearer {key}"))] };
        if p.id == "anthropic" { out.extend([("x-api-key".into(), key.into()), ("anthropic-version".into(), "2023-06-01".into())]) }
        if p.own.is_some() { out.extend(own::headers(&self.env, &p.id)) }
        out
    }

    pub fn base_url(&self, p: &Provider) -> String { if p.id == "local" { self.local().base_url } else { p.base_url.trim_end_matches('/').into() } }

    pub fn local(&self) -> Local {
        let s = |k: &str| self.text(&format!("local.{k}")).trim().to_string();
        let on = |k: &str| py::truthy(self.bot(&format!("local.{k}")));
        let room = self.bot("local.context_length");
        Local { enabled: on("enabled"), base_url: local_url(&s("base_url")), model: s("model"), vision: on("vision"), vision_model: s("vision_model"), stt_model: s("stt_model"), tts_model: s("tts_model"), tts_voice: s("tts_voice"),
            // Some servers want one, whatever it is.
            api_key: Some(s("api_key")).filter(|k| !k.is_empty()).unwrap_or_else(|| "local".into()),
            autostart: get(&self.cfg, "bot.local.autostart").is_none_or(py::truthy),
            context_length: room.as_f64().map(|n| n as i64).or_else(|| room.as_str()?.trim().parse().ok()).filter(|n| *n != 0).unwrap_or(16384).clamp(2048, 262_144) }
    }

    fn entry(&self, raw: &Value) -> Option<Entry> {
        let s = |k: &str| py::text_or_empty(&raw[k]).trim().to_string();
        let e = Entry { provider: s("provider"), model: s("model"), voice: py::truthy(&raw["voice"]).then(|| s("voice")) };
        (raw.is_object() && !e.model.is_empty() && self.get(&e.provider).is_some()).then_some(e)
    }

    fn groq_models(&self) -> Vec<String> {
        match self.bot("groq_models") { Value::String(s) => s.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect(), v => strings(v).into_iter().filter(|m| !m.trim().is_empty()).collect() }
    }

    /// Who writes replies, in the order to try them.
    pub fn replies(&self) -> Vec<Entry> {
        let chain: Vec<Entry> = self.bot("models.replies").as_array().into_iter().flatten().filter_map(|r| self.entry(r)).collect();
        if !chain.is_empty() { return chain }
        // Before there was a plan: the server on this computer when it was switched on, and then nothing else, otherwise Groq's list.
        let local = self.local();
        if local.enabled && !local.model.is_empty() { return vec![Entry::new("local", &local.model)] }
        self.groq_models().iter().map(|m| Entry::new("groq", m)).collect()
    }

    /// Whether anyone at all can write a reply.
    pub fn can_reply(&self) -> bool { self.replies().iter().any(|e| self.get(&e.provider).is_some_and(|p| !self.to_ask(p).is_empty())) }

    /// What was picked for a job, in order.
    pub fn chosen(&self, job: &str) -> Vec<Entry> {
        let raw = self.bot(&format!("models.{job}"));
        let mut out: Vec<Entry> = Vec::new();
        for mut e in raw.as_array().map_or(std::slice::from_ref(raw), Vec::as_slice).iter().filter_map(|r| self.entry(r)) {
            if job == "tts" && e.voice.is_none() { e.voice = Some(if e.provider == "groq" { self.text("tts.voice") } else { self.local().tts_voice }).filter(|v| !v.is_empty()) }
            if !out.iter().any(|o| o.same(&e)) { out.push(e) }
        }
        out
    }

    /// Who does one of the smaller jobs, in the order to try them. Groq's model for it comes after them all, and is not in it.
    pub fn chain(&self, job: &str) -> Vec<Entry> { let c = self.chosen(job); if c.is_empty() { vec![self.job(job)] } else { c } }

    pub fn job(&self, job: &str) -> Entry {
        if let Some(e) = self.chosen(job).into_iter().next() { return e }
        // The old way: a model named for this on the server on this computer wins, wherever replies are written.
        let local = self.local();
        let there = match job { "vision" if local.vision_model.is_empty() && local.vision => &local.model, "vision" => &local.vision_model, "stt" => &local.stt_model, "tts" => &local.tts_model, _ => "" };
        if !there.is_empty() { return Entry { voice: Some(local.tts_voice.clone()).filter(|v| job == "tts" && !v.is_empty()), ..Entry::new("local", there) } }
        if job == "small" {
            // Replies on this computer used to mean background work there too.
            if local.enabled && !local.model.is_empty() && !py::truthy(self.bot("models.replies")) { return Entry::new("local", &local.model) }
            let small = Some(self.text("groq_small_model")).filter(|m| !m.is_empty()).or_else(|| self.groq_models().pop());
            return Entry::new("groq", small.as_deref().unwrap_or(spec(job, "default")));
        }
        Entry { voice: Some(self.text("tts.voice")).filter(|v| job == "tts" && !v.is_empty()), ..self.fallback(job) }
    }

    /// What a job falls back to when everything picked for it fails: its Groq model.
    pub fn fallback(&self, job: &str) -> Entry {
        let m = match spec(job, "groq_key") { "" => String::new(), k => self.text(k) };
        Entry::new("groq", if m.is_empty() { spec(job, "default") } else { &m })
    }

    /// Everything, for the page: each job's first, and the whole chain of each.
    pub fn plan(&self) -> Value {
        let list = |c: Vec<Entry>| -> Value { c.iter().map(Entry::json).collect() };
        let mut v = json!({ "replies": list(self.replies()) });
        for j in jobs() { v[j] = self.job(j).json() }
        v["chains"] = jobs().map(|j| (j.clone(), list(self.chain(j)))).collect::<Map<_, _>>().into();
        v
    }

    /// The list as the page shows it.
    pub fn page(&self) -> Value {
        let mut defaults: Map<String, Value> = jobs().map(|j| (j.clone(), self.fallback(j).json())).collect();
        if py::truthy(self.bot("tts.voice")) { defaults["tts"]["voice"] = self.bot("tts.voice").clone() }
        let most = self.bot("max_reply_tokens");
        let most = if most.is_null() && self.cfg.get("bot").and_then(|b| b.get("max_reply_tokens")).is_none() { json!(320) } else { most.clone() };
        json!({ "providers": self.all.iter().map(|p| self.row(p)).collect::<Vec<_>>(), "plan": self.plan(), "defaults": defaults, "explicit": py::truthy(self.bot("models.replies")), "max_reply_tokens": most })
    }

    fn row(&self, p: &Provider) -> Value {
        let keys = self.keys(p).len();
        let mut v = json!({ "id": p.id, "name": p.name, "site": p.site, "blurb": p.blurb, "cost": p.cost, "cost_note": p.cost_note, "jobs": p.jobs, "env": p.env, "keys": keys, "ready": p.id == "local" || keys > 0,
            "base_url": if p.id == "local" { self.local().base_url } else { p.base_url.clone() },
            // Whether there is a line for a key at all, so that "remove" knows there is something to remove.
            "stored": !p.env.is_empty() && self.env.keys().any(|k| k.strip_prefix(&p.env).is_some_and(|r| r.is_empty() || r.starts_with('_'))) });
        if let Some(o) = &p.own {
            // Its headers by name only: a value may be a secret, and those are never sent back.
            for (k, x) in [("own", true.into()), ("color", o.color.as_str().into()), ("key_header", o.key_header.as_str().into()), ("no_key", o.no_key.into()), ("models", o.models.clone().into()),
                           ("headers", own::headers(&self.env, &p.id).into_keys().collect()), ("in_the_open", own::in_the_open(&p.base_url).into())] { v[k] = x }
        }
        v
    }

    /// The most a reply may be, which is what a model is tried with too: one that thinks first spends fewer on thinking only.
    pub fn most_tokens(&self) -> i64 {
        let v = self.bot("max_reply_tokens");
        v.as_f64().map(|n| n as i64).or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| *n != 0).unwrap_or(320).max(96)
    }
}

/// The key of one of someone's own: in the header it wants it in, or nowhere.
pub fn own_who(o: &Row, key: &str) -> Vec<(String, String)> {
    if o.no_key { Vec::new() } else if o.key_header.is_empty() { vec![("Authorization".into(), format!("Bearer {key}"))] } else { vec![(o.key_header.clone(), key.into())] }
}

/// Keys that have just run out or been refused, and until when: the provider's next one takes over.
static RESTING: LazyLock<Mutex<HashMap<(String, String), Instant>>> = LazyLock::new(Mutex::default);

/// Leaves a key alone after this answer: rate limited, refused, or out of credit. False: it says nothing about the key, and
/// another would only be told the same.
pub fn at_fault(p: &Provider, key: &str, status: u16) -> bool {
    rest(p, key, match status { 429 => 20.0, 401..=403 => 600.0, _ => return false });
    true
}

pub fn rest(p: &Provider, key: &str, secs: f64) {
    if p.id == "local" { return }
    let mut all = RESTING.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, until| *until > Instant::now());
    all.insert((p.id.clone(), key.into()), Instant::now() + Duration::from_secs_f64(secs));
}

/// Every key is worth asking again.
/// Whether this key is left alone for now.
pub fn resting(p: &Provider, key: &str) -> bool { RESTING.lock().unwrap_or_else(|e| e.into_inner()).get(&(p.id.clone(), key.into())).is_some_and(|until| *until > Instant::now()) }
pub fn rested() { RESTING.lock().unwrap_or_else(|e| e.into_inner()).clear() }

/// What a model can be used for, as far as its name says: generously towards chat, because a text model wrongly hidden from
/// the list is worse than one wrongly offered.
pub fn can(p: &Provider, model: &str) -> Vec<String> {
    let low = model.to_lowercase();
    let named = |list: &Value| list.as_array().into_iter().flatten().filter_map(Value::as_str).any(|n| low.contains(n));
    if p.id == "groq" {
        if let Some(c) = TABLES["groq"].get(model) { return strings(c) }
        return TABLES["groq_names"].as_array().into_iter().flatten().find(|r| named(&r[0])).map_or(vec!["chat".into()], |r| strings(&r[1]));
    }
    let names = |k: &str| named(&TABLES["names"][k]);
    // "tts" says speaking even where a hearing name is in it too (voxtral-mini-tts).
    let caps: &[&str] = if names("stt") && !low.contains("tts") { &["stt"] } else if names("tts") { &["tts"] } else if names("not_chat") { &[] } else if names("vision") { &["chat", "vision"] } else { &["chat"] };
    let mut out: Vec<String> = caps.iter().filter(|c| p.own.is_none() || p.does(c)).map(|c| c.to_string()).collect();
    // Whoever added it said what it does. A name that says otherwise, or nothing, does not outrank them.
    if p.own.is_some() && out.is_empty() { out = p.jobs.clone(); out.sort() }
    out
}

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(NEEDS, r"(?i)requires more (system|gpu) memory \(([\d.]+)\s*([KMGT]i?B)\) than is available \(([\d.]+)\s*([KMGT]i?B)\)");
re!(NO_MEMORY, r"(?i)out of memory|unable to allocate|cudaMalloc failed|insufficient memory|not enough memory|failed to allocate|memory allocation");
re!(NOT_MEMORY, r"(?i)wrong shape|missing tensor|check_tensor_dims|unknown model architecture|version");
re!(DIED, r"(?i)runner process (has terminated|no longer running)");
re!(WONT_LOAD, r"(?i)error loading model|failed to load model|model name=.+? failed to load|check_tensor_dims|has wrong shape|missing tensor|unknown model architecture|unsupported model architecture|(llama-server|llama runner) process has terminated");

/// A server's error in words a person can act on, when it is one of the usual ones.
pub fn explain(detail: &str) -> Option<String> {
    if let Some(m) = NEEDS.captures(detail) {
        let kind = if m[1].eq_ignore_ascii_case("gpu") { "graphics memory" } else { "memory" };
        return Some(format!("Not enough {kind}: it needs {} {}, and this computer has {} {} free. A smaller model, or closing other apps, would fit.", &m[2], m[3].replace('i', ""), &m[4], m[5].replace('i', "")));
    }
    if NO_MEMORY.is_match(detail) { return Some("Not enough memory to load it on this computer. A smaller model, or closing other apps, would fit.".into()) }
    // One that simply died while loading, with nothing more, is almost always memory.
    if !NOT_MEMORY.is_match(detail) && DIED.is_match(detail) { return Some("It stopped while loading, which is usually not enough memory for it. A smaller model would fit.".into()) }
    wont_load(detail).map(|why| if why == COULD_NOT { "It would not load on this computer.".into() } else { format!("It would not load: {why}.") })
}

const COULD_NOT: &str = "the server could not load it";

/// What it means that a server on this computer can't load a model, when that is what it says.
pub fn wont_load(said: &str) -> Option<&'static str> {
    if !WONT_LOAD.is_match(said) { return None }
    let low = said.to_lowercase();
    let says = |any: &[&str]| any.iter().any(|w| low.contains(w));
    Some(if says(&["unknown model architecture", "unsupported model architecture"]) { "this version of Ollama does not know this kind of model yet" }
        else if says(&["out of memory", "cudamalloc", "failed to allocate", "more system memory"]) { "there is not enough memory for it" }
        else if says(&["wrong shape", "missing tensor", "check_tensor_dims"]) { "the file is not a whole model, or not one this server can read" }
        else { COULD_NOT })
}

/// What went wrong and the provider's own words for it. Only an answer from the provider itself, which is JSON, can say anything
/// about the key or the model: blaming the key for what something in front of it said sends people off to make new keys.
pub fn refusal(name: &str, status: u16, raw: &str) -> (String, String) {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let Some(data) = serde_json::from_str::<Value>(raw).ok().filter(Value::is_object) else {
        let said = cut(&raw.split_whitespace().collect::<Vec<_>>().join(" "), 80);
        return (format!("{name} turned the request away before checking the key ({}).", if said.is_empty() { status.to_string() } else { said }), cut(raw, 300));
    };
    let err = &data["error"];
    let mut detail = py::text_or_empty(if err.is_object() { &err["message"] } else { err });
    if detail.is_empty() { detail = py::text_or_empty(&data["message"]) }
    let why = match status {
        401 => "The key was refused.".into(),
        403 => "This key is not allowed to use this model.".into(),
        404 => format!("{name} does not have that model."),
        429 => "Rate limited right now.".into(),
        _ => explain(&detail).unwrap_or_else(|| format!("{name} answered {status}.")),
    };
    (why, cut(&detail, 300))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn known(cfg: Value) -> Known { Known::of(Arc::new(cfg), Env::new()) }
    #[test]
    fn what_a_name_says() {
        let k = known(json!({ "bot": { "providers": [{ "id": "own-a", "name": "A", "base_url": "h", "jobs": ["chat", "stt"] }] } }));
        let of = |id: &str, m: &str| can(k.get(id).unwrap(), m).join(",");
        assert_eq!((of("groq", "qwen/qwen3.8-27b"), of("groq", "x-vl"), of("groq", "new"), of("groq", "openai/gpt-oss-safeguard-20b")), ("chat,vision".into(), "chat,vision".into(), "chat".into(), "moderation".into()));
        assert_eq!((of("mistral", "Voxtral-mini-tts-3"), of("mistral", "voxtral-small"), of("openai", "text-embedding-3"), of("openai", "GPT-5.5")), ("tts".into(), "stt".into(), String::new(), "chat,vision".into()));
        assert_eq!((of("own-a", "gpt-5.5"), of("own-a", "whisper"), of("own-a", "tts-1"), of("own-a", "embed")), ("chat".into(), "stt".into(), "chat,stt".into(), "chat,stt".into()));
    }
    #[test]
    fn a_resting_key_is_last() {
        let mut k = known(json!({ "bot": {} }));
        for (n, v) in [("XAI_API_KEY", "a"), ("XAI_API_KEY_2", "b"), ("XAI_API_KEY_3", "your_key"), ("XAI_API_KEY_9", "a")] { k.env.insert(n.into(), v.into()); }
        let p = k.get("xai").unwrap().clone();
        assert_eq!(k.in_order(&p), ["a", "b"]);
        assert!(at_fault(&p, "a", 429) && !at_fault(&p, "b", 500));
        assert_eq!(k.in_order(&p), ["b", "a"]);
        assert!(at_fault(&p, "b", 401));
        assert_eq!(k.in_order(&p), ["a", "b"]);
    }
    #[test]
    fn why_it_would_not_load() {
        for (said, why) in [("llama runner process has terminated: exit status 2", "It stopped while loading"), ("error loading model: missing tensor 'x'", "It would not load: the file"), ("CUDA out of memory", "Not enough memory to load"),
                            ("model name=x.gguf failed to load", "It would not load on"), ("model requires more GPU memory (3 GiB) than is available (1.5 GiB)", "Not enough graphics memory: it needs 3 GB, and this computer has 1.5 GB")] { assert!(explain(said).unwrap().starts_with(why), "{said}") }
        assert!(explain("Failed to load image").is_none());
        assert_eq!(refusal("X", 502, "").0, "X turned the request away before checking the key (502).");
    }
}
