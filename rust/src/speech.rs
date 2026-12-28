//! Hearing and speaking (app/voice/speech.py, app/voice/speak.py, app/utils/tts.py). Most providers do both the way OpenAI does,
//! which ai.rs asks for. These do it in words of their own, each after its own documentation. Voice messages and calls both come
//! through here, and like every job they have a chain: one that can't say it hands over to the next.
use crate::{ai::{Ai, Ask, Fail, For, form}, http::{self, Body, Got}, providers::{Entry, Known, Provider}, py, sound::Sound};
use base64::{Engine, prelude::BASE64_STANDARD};
use regex_lite::Regex;
use reqwest::Url;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

/// Everyone's addresses, models and voices, from the Python app's lists (scripts/shared_tables.py).
static TABLES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("speech.json")).expect("speech.json"));

/// What is sent to a provider, and where. `model`: what it is counted as, when that isn't the model's own name.
pub struct Question { pub url: String, pub headers: Vec<(String, String)>, pub body: Body, pub model: Option<String> }
/// What came back.
pub enum Heard { Said(Sound), Words(String) }

impl Known {
    /// Something asked the way OpenAI has it, as nearly everyone does.
    pub fn question(&self, p: &Provider, key: &str, path: &str, body: Body) -> Question { Question { url: format!("{}/{path}", self.base_url(p)), headers: self.who(p, key), body, model: None } }
}

/// Whether this provider does this job in its own way.
pub fn native(job: &str, provider: &str) -> bool { let t = match job { "stt" => "hears", "tts" => "speaks", _ => return false }; !TABLES[t][provider].is_null() }

/// The model that does a job there when none was picked.
fn first_model(job: &str, provider: &str) -> String { py::text_or_empty(&TABLES["models"][job][provider]) }

/// What a call picked ("provider:model"), or nothing.
pub fn picked(k: &Known, raw: &Value) -> Option<Entry> {
    let raw = py::text_or_empty(raw);
    let (p, model) = raw.trim().split_once(':')?;
    (!model.is_empty() && k.get(p).is_some()).then(|| Entry::new(p, model))
}

/// How each wants its key.
fn who(provider: &str, key: &str) -> Vec<(String, String)> {
    let h = |k: &str, v: String| (k.to_string(), v);
    match provider {
        "deepgram" => vec![h("Authorization", format!("Token {key}"))],
        "cartesia" => vec![h("Authorization", format!("Bearer {key}")), h("Cartesia-Version", "2026-08-14".into())],
        "elevenlabs" => vec![h("xi-api-key", key.into())],
        "gemini" => vec![h("x-goog-api-key", key.into())],
        _ => vec![h("Authorization", format!("Bearer {key}"))],
    }
}

fn place(provider: &str, path: &[&str], query: &[(&str, &str)]) -> String {
    let mut u = Url::parse(TABLES["urls"][provider].as_str().unwrap_or("https://nowhere.invalid")).expect("an address");
    // A voice someone typed is one step of the way, whatever is in it.
    if !path.is_empty() && let Ok(mut p) = u.path_segments_mut() { p.pop_if_empty().extend(path); }
    if !query.is_empty() { u.query_pairs_mut().extend_pairs(query); }
    u.into()
}

fn kind(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
        "wav" => "audio/wav", "ogg" | "oga" | "opus" => "audio/ogg", "mp3" => "audio/mpeg", "m4a" | "mp4" => "audio/mp4", "webm" => "audio/webm", "flac" => "audio/flac", _ => "application/octet-stream",
    }
}

/// How this one is asked to hear or to say something. `Err`: it can't be, yet.
pub fn question(k: &Known, p: &Provider, key: &str, model: &str, ask: &Ask) -> Result<Question, Fail> {
    let (id, mut headers) = (&p.id[..], who(&p.id, key));
    let q = |url: String, headers, body| Ok(Question { url, headers, body, model: None });
    let or = |job: &str| if model.is_empty() { first_model(job, id) } else { model.to_string() };
    if let Ask::Hear { sound, name } = ask {
        let model = or("stt");
        let file = |field: &str| form(field, &model, name, kind(name), sound);
        return match id {
            "deepgram" => {
                // Nova 3 hears several languages in one go when told to; the older ones work out which one it is.
                let lang = if model.starts_with("nova-3") { ("language", "multi") } else { ("detect_language", "true") };
                q(place(id, &["listen"], &[("model", &model), ("smart_format", "true"), lang]), headers, Body::Raw(kind(name), sound.clone()))
            }
            "elevenlabs" => q(place(id, &["speech-to-text"], &[]), headers, file("model_id")),
            _ => q(place(id, &["stt"], &[]), headers, file("model")),
        }
    }
    let Ask::Piece { text, voice } = ask else { return Err(Fail::Nobody(format!("{} neither hears nor speaks here.", p.name))) };
    let model = or("tts");
    let voice = if voice.is_empty() { TABLES["voice"][id].as_str().unwrap_or("") } else { voice };
    let mut also = |k: &str, v: &str| headers.push((k.into(), v.into()));
    let (url, body) = match id {
        "elevenlabs" => {
            if voice.is_empty() { return Err(Fail::Nobody("Pick an ElevenLabs voice first.".into())) }
            also("accept", "audio/pcm");
            (place(id, &["text-to-speech", voice], &[("output_format", "pcm_24000")]), json!({ "text": text, "model_id": model }))
        }
        "deepgram" => (place(id, &["speak"], &[("model", voice), ("encoding", "linear16"), ("sample_rate", "24000"), ("container", "none")]), json!({ "text": text })),
        "cartesia" => (place(id, &["tts", "bytes"], &[]), json!({ "model_id": model, "transcript": text, "voice": { "mode": "id", "id": voice }, "output_format": { "container": "raw", "encoding": "pcm_s16le", "sample_rate": 24000 } })),
        "gemini" => (place(id, &["interactions"], &[]), json!({ "model": model, "input": [{ "type": "user_input", "content": [{ "type": "text", "text": text }] }], "response_format": { "type": "audio" }, "generation_config": { "speech_config": [{ "voice": voice }] } })),
        "mistral" => (place(id, &["audio", "speech"], &[]), json!({ "model": model, "input": text, "voice_id": voice, "response_format": "wav" })),
        "xai" => (place(id, &["tts"], &[]), json!({ "text": text, "voice_id": voice, "language": "auto", "output_format": { "codec": "wav", "sample_rate": 24000 } })),
        "fish" => {
            also("model", &model);
            let mut b = json!({ "text": text, "format": "wav", "sample_rate": 24000, "latency": "balanced", "normalize": true });
            if !voice.is_empty() { b["reference_id"] = voice.into() }
            (place(id, &["v1", "tts"], &[]), b)
        }
        "rime" => { also("accept", "audio/wav"); (format!("{}/", place(id, &[], &[]).trim_end_matches('/')), json!({ "text": text, "speaker": voice, "samplingRate": 24000 })) }
        "minimax" => (place(id, &["t2a_v2"], &[]), json!({ "model": model, "text": text, "stream": false, "voice_setting": { "voice_id": voice, "speed": 1, "vol": 1, "pitch": 0 }, "audio_setting": { "sample_rate": 24000, "format": "wav", "channel": 1 }, "output_format": "hex" })),
        _ => return Ok(k.question(p, key, "audio/speech", Body::Json(json!({ "model": model, "voice": voice, "input": text, "response_format": "wav" }).to_string()))),
    };
    Ok(Question { url, headers, body: Body::Json(body.to_string()), model: (id == "deepgram").then(|| voice.to_string()) })
}

/// MiniMax answers 200 and says what went wrong inside: a refused key and its limits are what matter.
pub fn status(provider: &str, own: bool, a: &Got) -> u16 {
    if provider != "minimax" || !own || a.status != 200 { return a.status }
    let Ok(v) = a.json() else { return 502 };
    match v["base_resp"]["status_code"].as_i64().unwrap_or(0) { 0 => 200, 1004 => 401, 1002 | 1039 => 429, _ => 400 }
}

/// What a refusal said, in a line.
pub fn said(raw: &str) -> String {
    let v: Value = serde_json::from_str(raw).unwrap_or_default();
    let found = ["message", "detail", "error", "err_msg", "reason"].iter().find_map(|k| {
        let v = &v[*k];
        let v = if v.is_object() { if py::truthy(&v["message"]) { &v["message"] } else { &v["status"] } } else { v };
        py::truthy(v).then(|| py::text(v))
    });
    found.unwrap_or_else(|| raw.into()).chars().take(160).collect()
}

/// What this one's answer has in it. `v`: the same as JSON, of one that heard something.
pub fn answer(provider: &str, own: bool, speaks: bool, a: Got, v: Option<Value>) -> Result<Heard, String> {
    if !speaks {
        let v = v.ok_or("sent back something else than words.")?;
        let words = if provider == "deepgram" { &v["results"]["channels"][0]["alternatives"][0]["transcript"] } else { &v["text"] };
        return Ok(Heard::Words(py::text_or_empty(words)))
    }
    let nothing = || "sent back no audio.".to_string();
    let coded = |v: &Value| BASE64_STANDARD.decode(v.as_str().unwrap_or("")).ok().filter(|b| !b.is_empty()).ok_or_else(nothing);
    let json = |a: &Got| a.json().map_err(|_| nothing());
    let data = match provider {
        "gemini" if own => gemini(&json(&a)?).ok_or_else(nothing)?,
        "mistral" if own => coded(&json(&a)?["audio_data"])?,
        // Its reference says the audio comes back in JSON; its own examples save the body as it is.
        "xai" if own && a.headers.get("content-type").is_some_and(|h| h.to_str().is_ok_and(|h| h.contains("json"))) => coded(&json(&a)?["audio"])?,
        "minimax" if own => {
            let v = json(&a)?;
            let hex = v["data"]["audio"].as_str().unwrap_or("").as_bytes();
            hex.as_chunks::<2>().0.iter().map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).collect::<Option<Vec<u8>>>().ok_or_else(nothing)?
        }
        _ => a.body,
    };
    let s = Sound::of(data, 24000).map_err(|e| format!("sent back sound that can't be read: {e}."))?;
    if s.pcm.is_empty() { Err(nothing()) } else { Ok(Heard::Said(s)) }
}

/// The last audio in what Gemini put out, or in the shape it had before.
fn gemini(v: &Value) -> Option<Vec<u8>> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let new = list(&v["steps"]).iter().filter(|s| s["type"] == "model_output").flat_map(|s| list(&s["content"])).filter(|p| p["type"] == "audio").filter_map(|p| p["data"].as_str().map(String::from)).rfind(|d| !d.is_empty());
    let old = || list(&v["candidates"]).iter().flat_map(|c| list(&c["content"]["parts"])).filter_map(|p| p["inlineData"]["data"].as_str().map(String::from)).rfind(|d| !d.is_empty());
    BASE64_STANDARD.decode(new.or_else(old)?).ok()
}

// ── Saying something ──

/// A text to say out loud. `voice`: one picked for a call, which only the first speaker knows. `note`: a voice message, which can
/// be long; on a call it is one sentence.
pub struct Say { pub text: String, pub voice: String, pub first: Option<Entry>, pub note: bool }

/// The most of a text that is sent in one go: Orpheus takes 200 characters.
const PIECE: usize = 180;

impl Say {
    /// For this speaker: its voice, the pieces, and whether they become one recording.
    pub(crate) fn by(&self, k: &Known, e: &Entry) -> (String, Vec<String>, bool) {
        let (own, groq) = (native("tts", &e.provider) || here(e), e.provider == "groq");
        let mine = if self.voice.is_empty() || !self.first.as_ref().is_some_and(|f| f.same(e)) { e.voice.clone().unwrap_or_default() } else { self.voice.clone() };
        // One that has a list of its own knows which of them to take.
        let voice = match () {
            _ if !mine.is_empty() || own => mine,
            _ if self.note || groq => Some(k.text("tts.voice")).filter(|v| !v.is_empty()).unwrap_or("autumn".into()),
            _ => usual(&e.model).into(),
        };
        // What stands in brackets is how to say it, for Orpheus. Anyone else would read it out.
        let tones = if groq && e.model.contains("orpheus") { tones(k) } else { String::new() };
        let most = if !self.note { usize::MAX } else if own { 900 } else { PIECE.saturating_sub(tones.chars().count() + 1).max(40) };
        let pieces = pieces(&self.text, most).into_iter().map(|t| if tones.is_empty() { t } else { format!("{tones} {t}") }).collect();
        (voice, pieces, own)
    }
}

fn usual(model: &str) -> &'static str { if model.contains("gpt-4o") { "marin" } else if model.contains("orpheus") { "autumn" } else { "alloy" } }

fn tones(k: &Known) -> String {
    let set = k.bot("tts.tones");
    let list: Vec<String> = set.as_array().into_iter().flatten().map(py::text).collect();
    if set.is_null() { "[casual] [warm]".into() } else { list.join(" ") }
}

static WHO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<@!?\d+>").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());

/// What of a message can be read out: no marks, pictures, names in numbers or links.
pub fn clean(text: &str) -> String {
    let t = WHO.replace_all(text, "").replace(['*', '_', '`'], "");
    LINK.replace_all(&t, "").chars().filter(|c| !matches!(c, '\u{2600}'..='\u{27bf}' | '\u{10000}'.. | '\u{2013}' | '\u{2014}')).collect::<String>().trim().into()
}

/// In pieces of at most so many letters, whole sentences where they fit.
pub fn pieces(text: &str, most: usize) -> Vec<String> {
    let long = |s: &str| s.chars().count();
    if long(text) <= most { return vec![text.into()] }
    let mut sentences: Vec<&str> = Vec::new();
    let (mut from, mut ended) = (0, false);
    for (i, c) in text.char_indices() {
        if ended && c.is_whitespace() && i > from { sentences.push(&text[from..i]); from = i }
        // The space between two belongs to neither.
        if c.is_whitespace() && text[from..i].trim().is_empty() { from = i + c.len_utf8() }
        ended = matches!(c, '.' | '!' | '?');
    }
    sentences.push(&text[from..]);
    let (mut out, mut now): (Vec<String>, String) = Default::default();
    let mut add = |part: &str| {
        if long(&now) + long(part) + 1 > most { out.push(std::mem::replace(&mut now, part.into())) } else { now = format!("{now} {part}").trim().into() }
    };
    for s in sentences { if long(s) > most { s.split_whitespace().for_each(&mut add) } else { add(s) } }
    out.push(now);
    out.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

static ASKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(concat!(r"(?i)\bhear your voice\b|\bsend.{0,10}voice( message)?\b|\bvoice message\b|\bprove.{0,20}(not an? ai|human|real)\b|\bare you (an? ai|a bot|real)\b",
    r"|\bsay something\b|\btalk to me\b|\bcan (i|we) hear (you|ur)\b|\bspeak\b|\blet me hear (you|ur voice)\b|\byou('re| are) (a )?bot\b|\bnot (a )?real (person|human)\b|\bprove (ur|you'?re) (human|real|not a bot)\b")).unwrap());

/// Whether a message asks to hear its voice.
pub fn wants_a_voice(text: &str) -> bool { ASKS.is_match(text) }

impl Ai {
    /// A voice message, as the files to send. None: they are off, or nobody could say it.
    pub async fn note(&self, f: &For<'_>, text: &str) -> Option<Vec<Vec<u8>>> {
        let k = self.known(f.persona).await.ok()?;
        let (text, on) = (clean(text), k.bot("tts.enabled"));
        if text.is_empty() || !(on.is_null() || py::truthy(on)) { return None }
        let say = Ask::Say(Say { text, voice: String::new(), first: None, note: true });
        match self.go(&k, &For { job: "tts", ..*f }, 0, &say).await {
            Ok((_, out)) => Some(out.sound.iter().map(Sound::wav).collect()),
            Err(e) => { self.say(f, &format!("No voice could say it: {e}")); None }
        }
    }

    /// A line of a call, and why whoever was picked for it didn't say it, when somebody else had to: a voice that changes is better
    /// than one that goes quiet. `calls`: the settings it is on.
    pub async fn line(&self, k: &Known, f: &For<'_>, calls: &Value, text: &str) -> Result<(Sound, Option<Fail>), Fail> {
        let f = For { job: "tts", ..*f };
        let set = |k: &str| py::text_or_empty(&calls[k]).trim().to_string();
        let one = picked(k, &calls["speak"]).or_else(|| (set("speaker") == "elevenlabs").then(|| Entry::new("elevenlabs", &Some(set("elevenlabs_model")).filter(|m| !m.is_empty()).unwrap_or(first_model("tts", "elevenlabs")))));
        let say = |voice: String, first: Option<Entry>| Ask::Say(Say { text: text.into(), voice, first, note: false });
        let mut why = None;
        if let Some(e) = &one {
            match self.one(k, &f, e, &say(set("voice"), one.clone())).await { Ok(out) => return whole(out.sound).map(|s| (s, None)), Err(x) => why = Some(x) }
        }
        let first = if one.is_some() { None } else { k.chain("tts").into_iter().find(|e| k.get(&e.provider).is_some_and(|p| !k.to_ask(p).is_empty())) };
        let (_, out) = self.go(k, &f, 0, &say(set("voice"), first)).await?;
        Ok((whole(out.sound)?, why))
    }

    /// Only the one that was picked, so that a voice that can't be heard says why.
    pub async fn hear_it(&self, k: &Known, f: &For<'_>, e: &Entry, voice: &str, text: &str) -> Result<Sound, Fail> {
        let e = Entry { model: if e.model.is_empty() { first_model("tts", &e.provider) } else { e.model.clone() }, ..e.clone() };
        whole(self.one(k, &For { job: "tts", ..*f }, &e, &Ask::Say(Say { text: text.into(), voice: voice.into(), first: Some(e.clone()), note: false })).await?.sound)
    }
}

fn whole(all: Vec<Sound>) -> Result<Sound, Fail> { all.into_iter().reduce(Sound::then).ok_or_else(|| Fail::Nobody("Nothing was said.".into())) }

// ── Whose voices there are ──

/// Lists that were fetched, for a while.
static FETCHED: LazyLock<Mutex<HashMap<String, Fetched>>> = LazyLock::new(Mutex::default);
/// When, and who there is.
type Fetched = (Instant, Vec<Value>);

/// The lists are fetched again: other keys may have others.
pub fn forget() { FETCHED.lock().unwrap_or_else(|e| e.into_inner()).clear() }

/// Whether this is the computer's own voice, which nobody is asked for (onboard.rs).
pub fn here(e: &Entry) -> bool { e.provider == "local" && crate::local::own_model(&e.model) }

/// The number one of its voices goes by.
pub fn near(voice: &str) -> i64 { TABLES["near"].as_array().into_iter().flatten().find(|v| v["id"] == voice).and_then(|v| v["sid"].as_i64()).unwrap_or(0) }

/// Which language a line is in, near enough for that voice to pronounce it: by its script, then by its small words.
pub fn language(text: &str) -> &'static str {
    let has = |from: char, to: char| text.chars().any(|c| (from..=to).contains(&c));
    if has('\u{ac00}', '\u{d7a3}') { return "ko" }
    if has('\u{3040}', '\u{30ff}') { return "ja" }
    if has('\u{4e00}', '\u{9fff}') { return "zh" }
    if has('\u{400}', '\u{4ff}') { return "ru" }
    let low = text.to_lowercase();
    let words: Vec<&str> = low.split(|c| !matches!(c, 'a'..='z' | '\u{e0}'..='\u{ff}' | '\'')).filter(|w| !w.is_empty()).collect();
    let mut best = ("en", 0);
    for (lang, known) in TABLES["words"].as_object().into_iter().flatten() {
        let hits = words.iter().filter(|w| known.as_str().unwrap_or("").split(' ').any(|k| k == **w)).count();
        if hits > best.1 { best = (lang, hits) }
    }
    best.0
}

/// The voices a speaker has. `typed`: they are its own names, and nobody can list them.
pub async fn voices(k: &Known, provider: &str, model: &str) -> Value {
    let list = |v: Value| json!({ "voices": v, "typed": false, "error": "" });
    if TABLES["voices"][provider].is_array() { return list(TABLES["voices"][provider].clone()) }
    if here(&Entry::new(provider, model)) {
        return list(TABLES["near"].as_array().into_iter().flatten().map(|v| json!({ "id": v["id"], "name": v["id"], "about": v["about"] })).collect())
    }
    let typed = |why: String| json!({ "voices": [], "typed": true, "error": why });
    let Some(p) = k.get(provider).filter(|_| matches!(provider, "cartesia" | "fish" | "elevenlabs")) else { return typed(String::new()) };
    if let Some((at, all)) = FETCHED.lock().unwrap_or_else(|e| e.into_inner()).get(provider) && at.elapsed() < Duration::from_secs(600) { return list(all.clone().into()) }
    match fetch(k, p).await {
        Ok(all) => { FETCHED.lock().unwrap_or_else(|e| e.into_inner()).insert(provider.into(), (Instant::now(), all.clone())); list(all.into()) }
        Err(why) => typed(why.chars().take(200).collect()),
    }
}

/// The first voice of someone who has no usual one.
pub async fn first_voice(k: &Known, provider: &str) -> Option<String> { voices(k, provider, "").await["voices"][0]["id"].as_str().map(String::from) }

async fn fetch(k: &Known, p: &Provider) -> Result<Vec<Value>, String> {
    let text = |v: &Value| py::text_or_empty(v);
    let cut = |s: String, n: usize| s.chars().take(n).collect::<String>();
    let some = |all: Vec<String>| all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    let (mut out, mut seen) = (Vec::new(), Vec::new());
    let at = |path: &str, query: &[(&str, &str)]| place(&p.id, &[path], query);
    let pages = match &p.id[..] {
        "cartesia" => vec![at("voices", &[("limit", "100")])],
        // Your own first, then the ones most used there.
        "fish" => vec![at("model", &[("self", "true"), ("page_size", "50")]), at("model", &[("page_size", "40"), ("sort_by", "task_count")])],
        _ => vec![at("voices", &[])],
    };
    for (i, url) in pages.iter().enumerate() {
        let v = list_of(k, p, url).await?;
        for v in ["data", "items", "voices"].iter().find_map(|k| v[*k].as_array()).into_iter().flatten() {
            let (id, name, about) = match &p.id[..] {
                "cartesia" => (text(&v["id"]), text(&v["name"]), some(vec![text(&v["gender"]).replace("masculine", "man").replace("feminine", "woman"), cut(text(&v["description"]), 60)])),
                "fish" => (text(&v["_id"]), cut(Some(text(&v["title"])).filter(|t| !t.is_empty()).unwrap_or(text(&v["_id"])), 40), if i == 0 { "yours".into() } else { cut(some(v["languages"].as_array().into_iter().flatten().map(py::text).collect()), 40) }),
                _ => (text(&v["voice_id"]), text(&v["name"]), some(["gender", "age", "accent", "description"].iter().map(|l| text(&v["labels"][*l])).collect())),
            };
            if !id.is_empty() && !seen.contains(&id) { out.push(json!({ "id": id, "name": name, "about": about })); seen.push(id) }
        }
    }
    Ok(out)
}

/// A list, with each of its keys while they are refused. It is no question to a model, and isn't counted as one.
async fn list_of(k: &Known, p: &Provider, url: &str) -> Result<Value, String> {
    let mut why = format!("{} needs a key: add one under Settings > Models > Providers.", p.name);
    for key in k.in_order(p) {
        let a = http::ask(url, &who(&p.id, &key), None, Duration::from_secs(45)).await.map_err(|t| format!("Could not reach {} ({}).", p.name, t.why()))?;
        if a.status < 300 { return Ok(a.json().unwrap_or_default()) }
        why = format!("{} said {}: {}", p.name, a.status, said(&a.text()));
        if !crate::providers::at_fault(p, &key, a.status) { break }
    }
    Err(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn languages() {
        for (text, lang) in [("Hola, ¿qué tal? Muy bien, gracias", "es"), ("Hallo, wie geht es dir? Sehr gut, danke", "de"), ("Ciao, come stai? Molto bene, grazie", "it"), ("Salut, ça va ? Je suis contente de te voir.", "fr"),
            ("안녕하세요", "ko"), ("こんにちは", "ja"), ("Привет, как дела", "ru"), ("你好", "zh"), ("ok", "en"), ("", "en")] { assert_eq!(language(text), lang, "{text}") }
        assert_eq!([near("F1"), near("M2"), near("Nobody")], [0, 6, 0]);
    }
    #[test]
    fn what_can_be_read_out() {
        assert_eq!(clean(" <@!12> **hey** __you__ 😀☀ look https://a.b/c_d — `x` "), "hey you  look   x");
        assert_eq!(pieces("One. Two!  Three? four five", 9), ["One. Two!", "Three?", "four five"]);
        assert_eq!(pieces("aaaa bbbb cccc dddd", 9), ["aaaa bbbb", "cccc dddd"]);
        assert_eq!(pieces("short", 9), ["short"]);
    }
    #[test]
    fn a_wish_to_hear_it() {
        for t in ["Send me a voice message", "are you a bot?", "SPEAK to me", "prove you're real"] { assert!(wants_a_voice(t), "{t}") }
        for t in ["hi", "speaker", "a robot"] { assert!(!wants_a_voice(t), "{t}") }
    }
    #[test]
    fn what_a_refusal_says() {
        for (raw, is) in [(r#"{"message":"","error":{"message":"no such voice"}}"#, "no such voice"), (r#"{"detail":{"status":"gone"}}"#, "gone"), ("<html>", "<html>"), ("", "")] { assert_eq!(said(raw), is) }
    }
}
