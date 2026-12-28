//! Calls, for the panel (app/web/routes/call_routes.py, app/voice/voices.py): a speaker's voices, hearing one, and how quick a turn
//! is. The call itself is Python's still, and so is this computer's own voice: what needs it goes there.
use crate::{ai::{Ai, Fail, For}, personas, providers::{Entry, Known}, py, reply::{No, no}, sound::Sound, speech};
use axum::{body::Body, http::{StatusCode, header}, response::Response};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use tokio::time::timeout;

const SAMPLE: &str = "Hey, it's me. How's your day going?";
/// A turn is hearing them, thinking, and the first words out. Under this it lands inside a normal pause; over it, they have
/// started wondering whether the line dropped.
const TURN_OK_MS: i64 = 2500;
/// What the page may set for a try, on top of what is saved.
const ON_SCREEN: [&str; 9] = ["engine", "realtime_provider", "realtime_model", "realtime_voice", "speaker", "voice", "hear", "think", "speak"];

fn on(persona: &str) -> For<'_> { For { job: "tts", persona, account: "system", chat: "", hurry: false, first: None } }

/// The persona a page is about, when there is one of that name.
pub async fn who(ai: &Ai, raw: &str) -> Result<(String, Known), No> {
    let id = if personas::exists(&ai.paths, raw) { raw.to_string() } else { String::new() };
    match ai.known(&id).await { Ok(k) => Ok((id, k)), Err(e) => no(500, e.to_string()) }
}

/// A call's settings: what is saved, and over it what is on the screen.
fn settings(k: &Known, body: &Value) -> Value {
    let mut all: Map<String, Value> = k.bot("calls").as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    for key in ON_SCREEN { if let Some(v) = body.get(key) { all.insert(key.into(), v.clone()); } }
    all.into()
}

/// Whether any of these would be heard or said by this computer's own.
fn here(k: &Known, jobs: &[&str], picked: &[Option<Entry>]) -> bool {
    let mine = |e: &Entry| e.provider == "local" && crate::local::own_model(&e.model);
    picked.iter().flatten().any(mine) || jobs.iter().any(|j| k.chain(j).iter().any(mine))
}

/// Whether hearing this one is for Python.
pub fn hears_there(k: &Known, b: &Value) -> bool {
    let s = |k: &str| py::text_or_empty(&b[k]);
    b["engine"] == "realtime" || match &s("provider")[..] { "" | "same" => here(k, &["tts"], &[]), p => here(k, &[], &[Some(Entry::new(p, &s("model")))]) }
}

pub async fn preview(ai: &Ai, who: &str, k: &Known, b: &Value) -> Result<Response, No> {
    let s = |k: &str| py::text_or_empty(&b[k]);
    let (f, provider, voice) = (on(who), s("provider"), s("voice"));
    let say = async {
        if matches!(&provider[..], "" | "same") { return ai.line(k, &f, &json!({ "voice": voice }), SAMPLE).await.map(|(s, _)| s) }
        ai.hear_it(k, &f, &Entry::new(&provider, &s("model")), &voice, SAMPLE).await
    };
    match timeout(Duration::from_secs(45), say).await {
        Ok(Ok(s)) => Ok(Response::builder().header(header::CONTENT_TYPE, "audio/wav").header(header::CACHE_CONTROL, "no-store").body(Body::from(s.wav())).unwrap()),
        Ok(Err(e)) => no(409, short(&e, 300)),
        Err(_) => Err(No(StatusCode::GATEWAY_TIMEOUT, "The voice took too long to answer.".into())),
    }
}

fn short(e: &Fail, most: usize) -> String { e.to_string().chars().take(most).collect() }

pub fn times_there(k: &Known, b: &Value) -> bool {
    let c = settings(k, b);
    here(k, &["tts", "stt"], &[speech::picked(k, &c["speak"]), speech::picked(k, &c["hear"])])
}

/// How long one turn takes, leg by leg. Each is done twice and the second one counts, because the first warms a model up. What it
/// hears is its own voice saying a line: silence is answered quicker than anyone talking.
pub async fn speed(ai: &Ai, who: &str, k: &Known, b: &Value) -> Value {
    let (c, f) = (settings(k, b), on(who));
    let failed = |ms: i64, e: &Fail| json!({ "ms": ms, "reason": short(e, 200), "failed": true });
    let since = |t: Instant| t.elapsed().as_millis() as i64;
    let (mut said, mut ms) = (None, 0);
    for _ in 0..2 {
        let t = Instant::now();
        said = Some(ai.line(k, &f, &c, "Yeah, that sounds good to me.").await);
        ms = since(t);
        if matches!(said, Some(Err(_))) { break }
    }
    // Whoever was picked for calls could not, and another said it instead: timed, but not it.
    let speak = match &said { Some(Ok((_, None))) => json!({ "ms": ms, "reason": "" }), Some(Ok((_, Some(e)))) => failed(ms, e), Some(Err(e)) => failed(0, e), None => Value::Null };
    let sound = said.and_then(Result::ok).map(|(s, _)| s);
    let why = if sound.is_some() { "" } else { "Timed on silence: its voice could not be heard." };
    let wav = sound.unwrap_or(Sound { pcm: vec![0; 32000], rate: 16000 }).wav();
    let first = speech::picked(k, &c["hear"]);
    for _ in 0..2 {
        let t = Instant::now();
        ai.transcribe(&For { job: "stt", first: first.as_ref(), ..f }, wav.clone(), "call.wav").await;
        ms = since(t);
    }
    let hear = json!({ "ms": ms, "reason": why });
    let first = speech::picked(k, &c["think"]);
    let mut think = Value::Null;
    for _ in 0..2 {
        let t = Instant::now();
        let got = ai.reply(&For { job: "replies", first: first.as_ref(), ..f }, "You are on a phone call. Answer in a few words, as you would out loud.", &[json!({ "role": "user", "content": "say hey back, two words" })], None).await;
        think = match &got { Ok(_) => json!({ "ms": since(t), "reason": "" }), Err(e) => failed(0, e) };
        if got.is_err() { break }
    }
    let all = [&hear, &think, &speak];
    let (broke, ms) = (all.iter().find(|l| l["failed"] == true), all.iter().filter_map(|l| l["ms"].as_i64()).sum::<i64>());
    let reason = match broke { Some(l) => l["reason"].clone(), None if ms > TURN_OK_MS => "Slow for a call: they will hear a long gap before it answers.".into(), None => "".into() };
    json!({ "legs": { "speak": speak, "hear": hear, "think": think }, "ms": ms, "ok": broke.is_none() && ms <= TURN_OK_MS, "reason": reason })
}
