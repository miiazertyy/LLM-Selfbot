//! Asking a model for something (app/utils/ai.py). Every job has a chain of models: one that is out of its limit, down, or
//! refuses, hands over to the next and rests a while. A provider's other keys come before that, as it was only the key.
//! Groq is a provider like the others here. What the small jobs ask is in tasks.rs.
use crate::{clock, config, env, health, http::{self, Body, Trouble}, logs::Logs, models, onboard, paths::{Paths, write_whole}, providers::{self, Entry, Known, Provider, explain, wont_load}, py, reply::No, sound::Sound, speech::{self, Heard, Question, Say}, usage};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fmt, sync::{Arc, LazyLock, Mutex, MutexGuard, atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed}}, time::{Duration, Instant}};
use tokio::{task::JoinSet, time::sleep};

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(THOUGHT, r"(?s)<think>(.*?)(?:</think>\s*|$)");
re!(AGAIN, r"try again in (?:(\d+)m\s*)?(?:(\d+(?:\.\d+)?)s)?");
re!(NO_ROOM, r"request \((\d+) tokens\) exceeds the available context size \((\d+) tokens\)");
re!(MAX_ROOM, r"(?s)maximum context length is (\d+) tokens.*?(\d+) tokens");

/// The least a reply may be: less, and a sentence is cut in half.
const LEAST: i64 = 96;
/// How long a model that would not load is left alone, while Python's half looks into it (app/utils/localfix.py).
const LEFT_ALONE: Duration = Duration::from_secs(600);

/// Who something is asked for, and which job it is.
#[derive(Clone, Copy)]
pub struct For<'a> {
    pub job: &'static str,
    /// Whose settings go for it: "" for everyone's.
    pub persona: &'a str,
    /// The account, for the log, and the person it is talking to, for the page that shows who is being written to.
    pub account: &'a str,
    pub chat: &'a str,
    /// The answer is no use later: nothing is asked twice, the next model gets it.
    pub hurry: bool,
    /// Asked before the job's own chain.
    pub first: Option<&'a Entry>,
    /// Which of a provider's keys to begin with: several that work on the same thing at once each have their own.
    pub turn: usize,
}

/// What a model said.
#[derive(Clone, Debug, Default)]
pub struct Said { pub text: String, pub thought: String, pub by: String, pub cut: bool, pub message: Value }

#[derive(Clone, Debug)]
pub enum Fail {
    /// More than the model has room for. `reply`: what it was allowed to write, not what it was sent.
    TooLarge { said: String, reply: bool },
    /// A model on this computer that won't load.
    WontLoad(String),
    Refused { by: String, status: u16, said: String, raw: String, wait: Option<f64> },
    Away { by: String, slow: bool, why: String },
    /// Nobody could be asked at all.
    Nobody(String),
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Fail::TooLarge { said, .. } | Fail::WontLoad(said) | Fail::Nobody(said) => f.write_str(said),
            // One asked in its own words, or that sent back nothing, is written out where that happened.
            Fail::Refused { by, said, .. } | Fail::Away { by, why: said, .. } if by.is_empty() => f.write_str(said),
            Fail::Refused { by, status, said, .. } => write!(f, "{by} answered {status}{}{said}", if said.is_empty() { "" } else { ": " }),
            Fail::Away { by, why, .. } => write!(f, "{by}: {why}"),
        }
    }
}

impl Fail {
    /// Asked too often: it passes by itself.
    pub fn limited(&self) -> bool { matches!(self, Fail::Refused { status, raw, .. } if *status == 429 || { let r = raw.to_lowercase(); r.contains("rate limit") || r.contains("rate_limit") }) }

    /// How long to leave whoever said it alone, going by what it says itself.
    pub fn wait(&self) -> f64 {
        let Fail::Refused { raw, wait, .. } = self else { return 20.0 };
        let said = AGAIN.captures(raw).and_then(|m| { let n = |i: usize| m.get(i).and_then(|x| x.as_str().parse::<f64>().ok()); (n(1).is_some() || n(2).is_some()).then(|| n(1).unwrap_or(0.0) * 60.0 + n(2).unwrap_or(0.0)) });
        said.or(*wait).map_or(20.0, |s| (s + 1.0).clamp(5.0, 600.0))
    }

    /// In a few words, for the line that says the next one is asked.
    fn short(&self) -> String {
        match self {
            Fail::WontLoad(_) => "it will not load".into(),
            Fail::TooLarge { .. } => "the conversation was too long for it".into(),
            _ if self.limited() => "rate limited".into(),
            Fail::Away { slow: true, .. } => "it took too long to answer".into(),
            Fail::Away { .. } => "it could not be reached".into(),
            Fail::Refused { status: 200, .. } => "it answered with nothing".into(),
            Fail::Refused { status, .. } => format!("it answered {status}"),
            Fail::Nobody(why) => why.clone(),
        }
    }

    /// What to tell a person about a request the model had no room for.
    pub fn no_room(&self) -> String {
        let text = self.to_string();
        let n = |m: regex_lite::Captures, need: usize, have: usize| (m[need].to_string(), m[have].to_string());
        match NO_ROOM.captures(&text).map(|m| n(m, 1, 2)).or_else(|| MAX_ROOM.captures(&text).map(|m| n(m, 2, 1))) {
            Some((need, have)) => format!("The model only has room for {have} tokens and this reply needs {need}: your persona, memory and the conversation. On this computer, Models > This computer sets how much room Ollama gives it (the app starts it with 16,384); a shorter persona helps too."),
            None => "The request was too big for the model. Older messages are trimmed and it is tried again.".into(),
        }
    }

    /// The tool a model reached for and its provider refused, as text: Groq's, when one trained with a browser is told it can
    /// look things up.
    pub fn tool_tried(&self) -> Option<String> {
        let Fail::Refused { raw, .. } = self else { return None };
        if !raw.contains("tool_use_failed") { return None }
        let v: Value = serde_json::from_str(raw).ok()?;
        let e = if v["error"].is_object() { &v["error"] } else { &v };
        Some(py::text_or_empty(&e["failed_generation"])).filter(|t| !t.is_empty())
    }
}

/// The two ways a request is more than a model takes. Older messages left out help with one, a shorter reply with the other.
fn too_large(raw: &str) -> Option<bool> {
    let low = raw.to_lowercase();
    let says = |any: &[&str]| any.iter().any(|w| low.contains(w));
    if says(&["output tokens per minute", "otpm", "reduce max_tokens", "expected output"]) { return Some(true) }
    says(&["request too large", "reduce your message size", "please reduce the length", "exceeds the available context size", "exceed_context_size", "context_length_exceeded", "maximum context length", "prompt is too long", "context window"]).then_some(false)
}

/// Whether it is one of the extra settings that was refused.
fn picky(status: u16, raw: &str) -> bool {
    let low = raw.to_lowercase();
    matches!(status, 400 | 422) && ["frequency_penalty", "presence_penalty", "top_p", "temperature", "unknown", "unsupported", "unrecognized", "does not support", "extra fields not permitted", "unexpected keyword"].iter().any(|w| low.contains(w))
}

/// What is asked of a model.
pub enum Ask {
    /// `messages` as JSON, ready to go out: a picture in it is megabytes. `extra`: what it can do without.
    Chat { messages: String, most: Option<i64>, extra: Map<String, Value> },
    /// A recording, and the name of its file.
    Hear { sound: Vec<u8>, name: String },
    /// A text out loud, in pieces whoever says it takes.
    Say(Say),
    /// One such piece.
    Piece { text: String, voice: String },
}

/// What came of it: an answer, or what was said out loud.
#[derive(Default)]
pub struct Out { said: Value, pub sound: Vec<Sound> }

type Who = (String, String);
fn who(e: &Entry) -> Who { (e.provider.clone(), e.model.clone()) }

/// What was found out about models since the start.
#[derive(Default)]
struct Learnt {
    resting: HashMap<Who, Instant>,
    wont_load: HashMap<Who, (Instant, String)>,
    /// Take a reply's limit only by its newer name, and no settings.
    newer: HashSet<Who>,
    plain: HashSet<Who>,
    said: HashMap<String, Instant>,
}

pub struct Ai { pub paths: Paths, logs: Arc<Logs>, learnt: Mutex<Learnt>, writing: AtomicUsize, count: AtomicU64, counting: Mutex<JoinSet<()>> }

/// One more reply being written, for as long as it is.
struct Writing<'a>(&'a AtomicUsize);
impl Drop for Writing<'_> { fn drop(&mut self) { self.0.fetch_sub(1, Relaxed); } }

/// Said when there is no one to ask for this.
fn nobody(k: &Known, f: &For) -> Fail {
    Fail::Nobody(match f.job {
        "replies" => "No model is set up to write replies. Add one under Settings > Models.".into(),
        "small" => "No model is set up for background work.".into(),
        "web" => "No model is set up for looking things up.".into(),
        _ if !k.can_reply() => "No model is set up yet. Add one under Settings > Models.".into(),
        j => {
            let mut names: Vec<String> = k.chain(j).iter().filter_map(|e| Some(k.get(&e.provider)?.name.clone())).collect();
            names.sort();
            names.dedup();
            format!("{} cannot be asked (no key), and there is no Groq key to fall back to.", names.join(", "))
        }
    })
}

impl Ai {
    pub fn new(paths: Paths, logs: Arc<Logs>) -> Self { Ai { paths, logs, learnt: Mutex::default(), writing: AtomicUsize::new(0), count: AtomicU64::new(0), counting: Mutex::default() } }

    fn learnt(&self) -> MutexGuard<'_, Learnt> { self.learnt.lock().unwrap_or_else(|e| e.into_inner()) }

    /// After waiting on purpose: everyone gets asked again.
    pub fn rested(&self) { self.learnt().resting.clear(); providers::rested() }

    pub fn logs(&self) -> &Arc<Logs> { &self.logs }

    /// Until everything that was asked is counted, before the end.
    pub async fn settle(&self) {
        let all = std::mem::take(&mut *self.counting.lock().unwrap_or_else(|e| e.into_inner()));
        all.join_all().await;
    }

    pub(crate) fn say(&self, f: &For, text: &str) { self.logs.add(f.account, &format!("⚙ {text}"), None) }

    /// True the first time in a while, for a line that would otherwise come with every message.
    pub fn first_time(&self, text: &str, within: Duration) -> bool {
        let mut l = self.learnt();
        l.said.retain(|_, at| at.elapsed() < LEFT_ALONE);
        if l.said.get(text).is_some_and(|at| at.elapsed() < within) { return false }
        l.said.insert(text.into(), Instant::now());
        true
    }

    /// What is known, as the persona's settings have it.
    pub async fn known(&self, persona: &str) -> Result<Known, Fail> {
        let (p, persona) = (self.paths.clone(), persona.to_string());
        models::aside(move || Ok(Known::of(config::scoped(&p, &persona)?.1, env::read(&p)))).await.map_err(|No(_, why)| Fail::Nobody(py::text(&why)))
    }

    fn left_alone(&self, k: &Known, e: &Entry) -> Option<Fail> {
        let l = self.learnt();
        let (until, why) = l.wont_load.get(&who(e))?;
        (*until > Instant::now()).then(|| Fail::WontLoad(format!("{} will not load: {why}", k.label(e))))
    }

    /// Why nobody can write a reply right now, when every one that is set to would not load a moment ago.
    pub fn nobody_now(&self, k: &Known) -> Option<String> {
        let all: Vec<Option<Fail>> = k.replies().iter().map(|e| self.left_alone(k, e)).collect();
        if all.iter().any(Option::is_none) { return None }
        all.into_iter().flatten().next().map(|f| f.to_string())
    }

    /// Everyone to ask, in order, of those that can be asked.
    fn chain(&self, k: &Known, f: &For) -> Vec<Entry> {
        let mut all = if f.job == "replies" { k.replies() } else { k.chain(f.job) };
        if let Some(first) = f.first { all.retain(|e| !e.same(first)); all.insert(0, first.clone()) }
        // Behind a job's own chain comes Groq's model for it, and behind that, for the small ones, the one that writes replies there.
        if f.job != "replies" { all.push(k.fallback(f.job)) }
        if f.job == "small" { all.extend(k.replies().into_iter().find(|e| e.provider == "groq")) }
        let can = |e: &Entry| k.get(&e.provider).is_some_and(|p| !k.to_ask(p).is_empty());
        all.retain(can);
        // With no key for any of them, whatever writes the replies does the small ones too.
        if all.is_empty() && matches!(f.job, "small" | "web") { all.extend(k.replies().into_iter().find(can)) }
        let mut out: Vec<Entry> = Vec::new();
        for e in all { if !out.iter().any(|o| o.same(&e)) { out.push(e) } }
        // The ones resting last, not away: when they all are, the first is still worth a try.
        let l = self.learnt();
        out.sort_by_key(|e| l.resting.get(&who(e)).is_some_and(|until| *until > Instant::now()));
        out
    }

    /// The first of the chain that answers, and its answer.
    pub(crate) async fn go(&self, k: &Known, f: &For<'_>, others: usize, ask: &Ask) -> Result<(Entry, Out), Fail> {
        let mut chain = self.chain(k, f);
        // Replies written at the same time each start one further along: starting on the same one, they would run it into its
        // limit together, and the next, and the next.
        if chain.len() > 1 { let n = others % chain.len(); chain.rotate_left(n) }
        let (mut room, mut last, mut before) = (None, None, None::<(String, String)>);
        for e in &chain {
            if let Some(why) = self.left_alone(k, e) { last.get_or_insert(why); continue }
            let label = k.label(e);
            if let Some((b, why)) = before.take() { self.logs.add(f.account, &format!("⟳ Model fallback: {b} → {label} ({why})"), None) }
            let fail = match self.one(k, f, e, ask).await {
                Ok(v) => { self.learnt().resting.remove(&who(e)); return Ok((e.clone(), v)) }
                Err(x) => self.wont_load(k, f, e, x),
            };
            before = Some((label.clone(), fail.short()));
            health::record(&self.logs, if fail.limited() || matches!(fail, Fail::TooLarge { .. }) { "rate_limit" } else { "error" }, k.get(&e.provider).map_or("", |p| &p.name), &fail, &e.model);
            match fail {
                Fail::TooLarge { .. } => room = Some(fail),
                Fail::WontLoad(_) => last = Some(fail),
                _ => {
                    self.learnt().resting.insert(who(e), Instant::now() + Duration::from_secs_f64(if fail.limited() { fail.wait() } else { 60.0 }));
                    last = Some(fail);
                }
            }
        }
        // Too much for one of them comes first: that one can still be helped, by asking for less.
        Err(room.or(last).unwrap_or_else(|| nobody(k, f)))
    }

    /// Why nobody can be asked at all, before anything is made ready for them.
    pub async fn nobody_for(&self, f: &For<'_>) -> Option<Fail> {
        match self.known(f.persona).await { Ok(k) => self.chain(&k, f).is_empty().then(|| nobody(&k, f)), Err(x) => Some(x) }
    }

    /// A model on this computer that failed to load: left alone, handed to Python's half to look into, and said once.
    fn wont_load(&self, k: &Known, f: &For, e: &Entry, x: Fail) -> Fail {
        let Fail::Refused { raw, .. } = &x else { return x };
        let Some(why) = wont_load(raw).filter(|_| e.provider == "local") else { return x };
        self.learnt().wont_load.insert(who(e), (Instant::now() + LEFT_ALONE, why.into()));
        let url = k.get("local").map(|p| k.base_url(p)).unwrap_or_default();
        let _ = write_whole(&self.paths.data.join("cache").join("local_wont_load.json"), json!({ "model": e.model, "base_url": url, "error": raw.chars().take(600).collect::<String>(), "at": clock::now() }).to_string());
        let label = k.label(e);
        if self.first_time(&format!("wont-load {}", e.model), LEFT_ALONE) { self.say(f, &format!("{label} will not load: {why}. Left alone for ten minutes while the panel looks into it.")) }
        Fail::WontLoad(format!("{label} will not load: {why}"))
    }

    /// One model, and all that is asked of it.
    pub(crate) async fn one(&self, k: &Known, f: &For<'_>, e: &Entry, ask: &Ask) -> Result<Out, Fail> {
        let Ask::Say(say) = ask else { return self.of(k, f, e, ask).await };
        let (mut voice, pieces, whole) = say.by(k, e);
        if voice.is_empty() && e.provider == "cartesia" { voice = speech::first_voice(k, &e.provider).await.ok_or_else(|| Fail::Nobody("Pick a Cartesia voice first.".into()))? }
        let mut sound = Vec::new();
        for text in pieces {
            match self.of(k, f, e, &Ask::Piece { text, voice: voice.clone() }).await {
                Ok(o) => sound.extend(o.sound),
                // Said up to there: that much is better than another voice beginning again.
                Err(_) if !whole && !sound.is_empty() => break,
                Err(x) => return Err(x),
            }
        }
        if whole { sound = sound.into_iter().reduce(Sound::then).into_iter().collect() }
        Ok(Out { sound, ..Out::default() })
    }

    /// One model, with each key of its provider while they run out or are refused.
    async fn of(&self, k: &Known, f: &For<'_>, e: &Entry, ask: &Ask) -> Result<Out, Fail> {
        // This computer's own voice has no key, and nobody counts it.
        if speech::here(e) {
            return match ask {
                Ask::Hear { sound, .. } => onboard::hear(&self.paths, &e.model, sound).await.map(|t| Out { said: json!({ "text": t }), ..Out::default() }),
                Ask::Piece { text, voice } => onboard::say(&self.paths, &e.model, voice, text).await.map(|s| Out { sound: vec![s], ..Out::default() }),
                _ => Err(Fail::Nobody("It only hears and speaks.".into())),
            }
        }
        let Some(p) = k.get(&e.provider) else { return Err(Fail::Nobody("unknown provider".into())) };
        let mut keys = k.to_ask(p);
        let fresh = keys.iter().filter(|key| !providers::resting(p, key)).count();
        if fresh > 1 { keys[..fresh].rotate_left(f.turn % fresh) }
        let mut last = None;
        for (i, key) in keys.iter().enumerate() {
            let fail = match self.with_key(k, f, p, e, key, ask).await { Ok(v) => return Ok(v), Err(x) => x };
            let limited = fail.limited();
            let Fail::Refused { status, .. } = fail else { return Err(fail) };
            if limited { providers::rest(p, key, fail.wait()) } else if !providers::at_fault(p, key, status) { return Err(fail) }
            if i + 1 < keys.len() { self.say(f, &format!("{}: key {} of {} {}, trying the next", p.name, i + 1, keys.len(), if limited { "hit its limit" } else { "was refused" })) }
            last = Some(fail);
        }
        Err(last.unwrap_or_else(|| Fail::Nobody(format!("{} needs a key: add one under Settings > Models > Providers.", p.name))))
    }

    /// One model with one key. What it turns out not to take is left out from then on.
    async fn with_key(&self, k: &Known, f: &For<'_>, p: &Provider, e: &Entry, key: &str, ask: &Ask) -> Result<Out, Fail> {
        let mut tries = match &p.id[..] { _ if f.hurry => 0, "groq" => 2, "local" => 1, _ => 0 };
        let mut pause = 0.5;
        loop {
            let (newer, plain) = { let l = self.learnt(); (l.newer.contains(&who(e)), l.plain.contains(&who(e))) };
            let sampling = if f.job == "replies" && !plain { k.sampling(p) } else { Map::new() };
            let own = speech::native(f.job, &e.provider);
            let (q, more) = match ask {
                Ask::Hear { .. } | Ask::Piece { .. } if own => (speech::question(k, p, key, &e.model, ask)?, false),
                Ask::Chat { messages, most, extra } => {
                    let mut b = Map::from_iter([("model".into(), e.model.as_str().into())]);
                    if let Some(n) = most { b.insert(if newer { "max_completion_tokens" } else { "max_tokens" }.into(), (*n).into()); }
                    // The tools always go: without them it would say it did what it can't have done.
                    b.extend(extra.iter().filter(|(k, _)| k.starts_with("tool")).map(|(k, v)| (k.clone(), v.clone())));
                    let had = b.len();
                    if !plain { b.extend(extra.clone()); b.extend(sampling) }
                    let more = b.len() > had;
                    let b = Value::Object(b).to_string();
                    (k.question(p, key, "chat/completions", Body::Json(format!("{},\"messages\":{messages}}}", &b[..b.len() - 1]))), more)
                }
                Ask::Hear { sound, name } => (k.question(p, key, "audio/transcriptions", form("model", &e.model, name, "application/octet-stream", sound)), false),
                Ask::Piece { text, voice } => (k.question(p, key, "audio/speech", Body::Json(json!({ "model": e.model, "voice": voice, "input": text, "response_format": "wav" }).to_string())), false),
                Ask::Say(_) => return Err(Fail::Nobody("that comes in pieces".into())),
            };
            let fail = match self.once(k, f, p, e, key, q, matches!(ask, Ask::Piece { .. }), own).await { Ok(v) => return Ok(v), Err(x) => x };
            if let Fail::Refused { status, raw, .. } = &fail {
                if !newer && raw.contains("max_completion_tokens") && matches!(ask, Ask::Chat { most: Some(_), .. }) { self.learnt().newer.insert(who(e)); continue }
                let tools = matches!(ask, Ask::Chat { extra, .. } if extra.contains_key("tools")) && raw.to_lowercase().contains("tool");
                if more && !tools && too_large(raw).is_none() && picky(*status, raw) {
                    self.learnt().plain.insert(who(e));
                    if f.job == "replies" { self.say(f, &format!("{} does not take those sampling settings; sending without them", k.label(e))) }
                    continue;
                }
                if let Some(reply) = too_large(raw) { return Err(Fail::TooLarge { said: fail.to_string(), reply }) }
                // A hiccup of its own, not an answer about what was asked.
                if !(matches!(status, 408 | 409) || *status >= 500 && explain(raw).is_none()) { return Err(fail) }
            }
            if tries == 0 || matches!(fail, Fail::Away { slow: true, .. }) { return Err(fail) }
            tries -= 1;
            sleep(Duration::from_secs_f64(pause)).await;
            pause *= 2.0;
        }
    }

    /// One request. It is counted, and the pages see it begin and end.
    #[allow(clippy::too_many_arguments)]
    async fn once(&self, k: &Known, f: &For<'_>, p: &Provider, e: &Entry, key: &str, q: Question, speaks: bool, own: bool) -> Result<Out, Fail> {
        let wait = Duration::from_secs(match &p.id[..] { _ if own => 45, "groq" if f.hurry => 30, "groq" => 60, "local" => 240, _ => 90 });
        let id = format!("rust-{}", self.count.fetch_add(1, Relaxed));
        let work = |state: &str| self.logs.event("work", &json!({ "provider": p.id, "model": e.model, "job": f.job, "rid": id, "state": state, "at": clock::now(), "target": f.account }));
        work("start");
        let began = Instant::now();
        let got = http::ask(&q.url, &q.headers, Some(q.body), wait).await;
        work("end");
        let a = got.map_err(|t| Fail::Away { by: if own { String::new() } else { k.label(e) }, slow: matches!(t, Trouble::Slow), why: if own { format!("Could not reach {} ({}).", p.name, t.why()) } else { t.why() } })?;
        let status = speech::status(&p.id, own && speaks, &a);
        let v = if status < 300 && !speaks { a.json().ok() } else { None };
        // Deepgram's voice is its model.
        let one = usage::Answer::new(&p.id, q.model.as_deref().unwrap_or(&e.model), f.job, status, began.elapsed(), &a.headers, v.as_ref(), k.key_name(p, key));
        let mut event = one.event();
        event["target"] = f.account.into();
        if !f.chat.is_empty() { event["uid"] = f.chat.into() }
        self.logs.event("model", &event);
        let paths = self.paths.clone();
        {
            let mut all = self.counting.lock().unwrap_or_else(|e| e.into_inner());
            while all.try_join_next().is_some() {}
            all.spawn_blocking(move || usage::save(&paths, &one));
        }
        if status < 300 && (speaks || own) {
            return match speech::answer(&p.id, own, speaks, a, v) {
                Ok(Heard::Said(sound)) => Ok(Out { sound: vec![sound], ..Out::default() }),
                Ok(Heard::Words(t)) => Ok(Out { said: json!({ "text": t }), ..Out::default() }),
                Err(why) => Err(Fail::Refused { by: String::new(), status, said: format!("{} {why}", p.name), raw: String::new(), wait: None }),
            }
        }
        match v {
            Some(v) if v["choices"][0]["message"].is_object() || v["text"].is_string() => Ok(Out { said: v, ..Out::default() }),
            v => {
                let raw = a.text();
                let said = if own { format!("{} said {status}: {}", p.name, speech::said(&raw)) } else if v.is_some() { String::new() } else { providers::refusal(&p.name, a.status, &raw).1 };
                Err(Fail::Refused { by: if own { String::new() } else { k.label(e) }, status, said, wait: a.headers.get("retry-after").and_then(|h| h.to_str().ok()?.parse().ok()), raw })
            }
        }
    }

    /// A job done by the first model that can: `messages` as they go out.
    pub async fn chat(&self, f: &For<'_>, messages: &[Value], most: Option<i64>, extra: Map<String, Value>) -> Result<Said, Fail> {
        let k = self.known(f.persona).await?;
        let mut others = 0;
        let _one = (f.job == "replies").then(|| { others = self.writing.fetch_add(1, Relaxed); Writing(&self.writing) });
        let messages = serde_json::to_string(messages).unwrap_or_default();
        let (e, mut out) = self.go(&k, f, others, &Ask::Chat { messages, most, extra }).await?;
        Ok(Said::new(out.said["choices"][0].take(), k.label(&e)))
    }

    /// One step of looking something up. A model that was trained with a browser and reaches for it is turned away by Groq:
    /// what it wanted to look up is its answer then.
    pub async fn look_up(&self, f: &For<'_>, messages: &[Value]) -> Result<String, Fail> {
        match self.chat(&For { job: "web", ..*f }, messages, Some(600), Map::from_iter([("temperature".into(), 0.2.into())])).await {
            Ok(s) => Ok(s.text.trim().into()),
            Err(e) => e.tool_tried().ok_or(e),
        }
    }

    /// Like hear, for a voice message: with nothing heard there is nothing to answer.
    pub async fn transcribe(&self, f: &For<'_>, sound: Vec<u8>, name: &str) -> String {
        self.hear(f, sound, name).await.unwrap_or_else(|e| { self.say(f, &format!("Whisper Error: {e}")); String::new() })
    }

    /// What is said in a recording.
    pub async fn hear(&self, f: &For<'_>, sound: Vec<u8>, name: &str) -> Result<String, Fail> {
        let k = self.known(f.persona).await?;
        let (_, out) = self.go(&k, &For { job: "stt", ..*f }, 0, &Ask::Hear { sound, name: name.into() }).await?;
        Ok(py::text_or_empty(&out.said["text"]).trim().into())
    }

    /// A reply. `most`: for one that needs more room than a chat line, else bot.max_reply_tokens.
    pub async fn reply(&self, f: &For<'_>, instructions: &str, talk: &[Value], most: Option<i64>) -> Result<String, Fail> {
        let r = self.write(f, instructions, talk, most).await;
        // A limit is the business of whoever asked, who waits and comes back; too long a talk is explained there.
        if let Err(e) = &r && !e.limited() && !matches!(e, Fail::TooLarge { .. }) && (!matches!(e, Fail::WontLoad(_)) || self.first_time(&format!("error {e}"), LEFT_ALONE)) {
            self.logs.add(f.account, &format!("AI Error: {e}"), Some("error"));
            self.tell(f, &e.to_string()).await;
        }
        r
    }

    /// An error, on the owner's own Discord webhook when there is one.
    async fn tell(&self, f: &For<'_>, error: &str) {
        let url = self.known(f.persona).await.map(|k| k.other("notifications", "error_webhook").trim().to_string()).unwrap_or_default();
        if !url.starts_with("https://") { return }
        let at = chrono::DateTime::from_timestamp(clock::now() as i64, 0).unwrap_or_default().to_rfc3339();
        let say = json!({ "username": "LLMSelfbot", "embeds": [{ "title": "LLMSelfbot Error", "description": format!("Error: `{}`", error.chars().take(3900).collect::<String>()), "color": 0xe74c3c, "timestamp": at }] });
        match http::ask(&url, &[], Some(Body::Json(say.to_string())), Duration::from_secs(15)).await {
            Ok(a) if a.status < 300 => {}
            Ok(a) => self.say(f, &format!("Webhook Error: Status: {}", a.status)),
            Err(t) => self.say(f, &format!("Webhook Error: {}", t.why())),
        }
    }

    async fn write(&self, f: &For<'_>, instructions: &str, talk: &[Value], most: Option<i64>) -> Result<String, Fail> {
        let mut all = vec![json!({ "role": "system", "content": instructions })];
        all.extend_from_slice(talk);
        let mut cap = match most { Some(n) => n, None => self.known(f.persona).await?.most_tokens() };
        let mut left = 3;
        let said = loop {
            let e = match self.chat(f, &all, Some(cap), Map::new()).await { Ok(s) => break s, Err(e) => e };
            let Fail::TooLarge { reply, .. } = e else { return Err(e) };
            if left == 0 { return Err(e) }
            left -= 1;
            if reply {
                if cap <= LEAST { return Err(e) }
                cap = (cap / 2).max(LEAST);
                self.say(f, &format!("Reply allowance exceeded, retrying with max_tokens={cap}"));
            } else {
                // The limit is for all of its keys and models together: sending less is all there is. The oldest go first.
                let (mut head, rest): (Vec<Value>, Vec<Value>) = all.iter().cloned().partition(|m| m["role"] == "system");
                if rest.len() <= 2 { return Err(e) }
                let keep = &rest[rest.len() / 2..];
                self.say(f, &format!("Request too large, retrying with the last {} messages", keep.len()));
                head.extend_from_slice(keep);
                all = head;
            }
        };
        self.think(f, &said);
        if !said.text.trim().is_empty() || !said.cut { return Ok(said.text) }
        // It thought through all it was allowed to write and stopped before the first word. Once more, with room for both.
        let room = (cap * 3).clamp(960, 2400);
        self.say(f, &format!("{} spent all {cap} tokens thinking and wrote nothing; asking again with {room}", said.by));
        let Ok(more) = self.chat(f, &all, Some(room), Map::new()).await else { return Ok(said.text) };
        self.think(f, &more);
        Ok(more.text)
    }

    /// What it thought before it answered, for the Logs page.
    pub(crate) fn think(&self, f: &For, s: &Said) {
        if !s.thought.is_empty() { self.logs.add(f.account, &format!("Thinking ({})\n{}", s.by, s.thought.chars().take(12000).collect::<String>()), Some("think")) }
    }
}

impl Said {
    fn new(mut choice: Value, by: String) -> Self {
        let cut = choice["finish_reason"] == "length";
        let message = choice["message"].take();
        let content = match &message["content"] { Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(), v => v.as_str().unwrap_or("").to_string() };
        // Some send their thinking next to the answer, under one of two names, and some in it.
        let beside = ["reasoning", "reasoning_content"].iter().filter_map(|k| message[*k].as_str()).find(|t| !t.is_empty());
        let thought = beside.map(String::from).or_else(|| THOUGHT.captures(&content).map(|m| m[1].to_string())).unwrap_or_default().trim().to_string();
        let text = if content.contains("<think>") { THOUGHT.replace_all(&content, "").into_owned() } else { content };
        Said { text, thought, by, cut, message }
    }
}

/// A recording, as a form with a file in it.
pub(crate) fn form(field: &str, model: &str, name: &str, kind: &str, sound: &[u8]) -> Body { edged(&[(field, model)], "file", name, kind, sound) }

/// A form with a file in it, which is the last of it.
pub(crate) fn edged(with: &[(&str, &str)], field: &str, name: &str, kind: &str, file: &[u8]) -> Body {
    let edge = format!("llmselfbot-{:016x}", getrandom::u64().unwrap_or(7));
    let name: String = name.chars().filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\')).collect();
    let mut b: Vec<u8> = with.iter().map(|(k, v)| format!("--{edge}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")).collect::<String>().into_bytes();
    b.reserve(file.len() + 400);
    b.extend_from_slice(format!("--{edge}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n").as_bytes());
    b.extend_from_slice(file);
    b.extend_from_slice(format!("\r\n--{edge}--\r\n").as_bytes());
    Body::Form(edge, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn no(status: u16, raw: &str) -> Fail { Fail::Refused { by: "X · m".into(), status, said: String::new(), raw: raw.into(), wait: None } }
    #[test]
    fn how_long_to_wait() {
        for (raw, s) in [("Please try again in 1m2.5s.", 63.5), ("try again in 7m", 421.0), ("try again in 0.2s", 5.0), ("try again in 50m", 600.0), ("try again later", 20.0), ("", 20.0)] { assert_eq!(no(429, raw).wait(), s, "{raw}") }
        assert!(no(400, "Rate limit reached").limited() && !no(500, "x").limited());
    }
    #[test]
    fn what_was_too_much() {
        assert_eq!((too_large("Request too large for model"), too_large("on output tokens per minute (OTPM): Limit 1000"), too_large("Rate limit")), (Some(false), Some(true), None));
        assert!(no(400, "").to_string() == "X · m answered 400" && picky(400, "Unsupported value: 'temperature'") && !picky(500, "temperature"));
        assert!(Fail::TooLarge { said: "request (9000 tokens) exceeds the available context size (4096 tokens)".into(), reply: false }.no_room().contains("room for 4096 tokens and this reply needs 9000"));
        assert!(Fail::TooLarge { said: "maximum context length is 8192 tokens. However, you requested 9001 tokens".into(), reply: false }.no_room().contains("room for 8192 tokens and this reply needs 9001"));
    }
    #[test]
    fn thinking_is_not_the_answer() {
        let s = |m: Value| { let s = Said::new(json!({ "message": m, "finish_reason": "length" }), String::new()); (s.text, s.thought) };
        assert_eq!(s(json!({ "content": "<think> a\nb </think>\n hi" })), ("hi".into(), "a\nb".into()));
        assert_eq!(s(json!({ "content": "<think>never done" })), (String::new(), "never done".into()));
        assert_eq!(s(json!({ "content": "hi", "reasoning": "", "reasoning_content": "hm" })), ("hi".into(), "hm".into()));
        assert_eq!(s(json!({ "content": null })), (String::new(), String::new()));
        assert_eq!(no(400, r#"{"error":{"code":"tool_use_failed","failed_generation":"{\"name\": \"browser.search\"}"}}"#).tool_tried().unwrap(), r#"{"name": "browser.search"}"#);
    }
}
