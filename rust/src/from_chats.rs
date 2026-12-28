//! A persona made from someone's own messages: how they text, and who they are, as their chats show it (app/utils/chatpersona.py
//! and app/web/routes/fromchats_routes.py). What comes in is the owner's side of the exports they drop in (src/exports.rs), and
//! nothing here can be asked for anyone else's. The accounts the app runs are not read: most of what they sent is the bot's.
//!
//! One job at a time, in a folder of its own that is gone once the persona is made, or after a day. How they text is counted, a
//! model reads samples of it for notes, and the persona is written from both. Those samples are all that is sent to it.
use crate::{ai::{Ai, For}, cast, clock, config, exports::{self, Known, Message}, local::machine, models::aside, paths::Paths, personas::{self, New}, py, reply::{Answer, No, no}, videos::Aside};
use axum::{extract::Request, http::StatusCode};
use http_body_util::BodyExt;
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, io::{BufRead, BufReader, BufWriter, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex, MutexGuard}, time::Duration};
use tokio::{io::AsyncWriteExt, task::spawn_blocking};

/// Left free on the disk after an export is copied in: Instagram's, with its pictures, can be gigabytes.
const ROOM: i64 = 300 << 20;
/// How many of their messages a model reads, how many at once, and how few are too few to tell.
const SAMPLE: usize = 600;
const BATCH: usize = 150;
const ENOUGH: usize = 30;

const NOTES: &str = "You are reading messages one person wrote to friends on apps like Discord, Snapchat, Instagram and WhatsApp. Only their own messages are here, oldest first. They asked for a chat persona that texts like them, made from these. Describe them in short notes, in two parts.\n\
    \n\
    HOW THEY TEXT:\n\
    - how long their messages are, and whether they send one thought as several messages\n\
    - capitals and punctuation\n\
    - emoji: how often, and which\n\
    - slang, abbreviations, spellings and words they use a lot (quote them)\n\
    - how they laugh, greet, say bye, agree, disagree, and ask things\n\
    - which languages, and when they switch\n\
    - 6 to 10 of their lines that sound most like them, quoted exactly\n\
    \n\
    ABOUT THEM:\n\
    Only what they say about themselves: their age, gender, where they live, school or work, hobbies, games, music, pets, the first names of people around them, and what is going on in their life. Nothing about anyone else that is not about them. Nothing you would have to guess. Never an address, a phone number, an email, a password or anything about money.";

const FINAL: &str = "You write the persona a chat bot uses to text exactly like one real person: the person in these notes, who asked for it, made from their own messages. Write four parts, each starting with its marker on a line of its own, and nothing else.\n\
    \n\
    [NAME]\n\
    The name they go by, or nothing if the notes do not say it.\n\
    \n\
    [IDENTITY]\n\
    These seven lines, filled in from the notes. Where the notes say nothing, keep the part in square brackets as it is.\n\
    Your name is [NAME] and you are [AGE] years old, [GENDER].\n\
    You live in [CITY, COUNTRY].\n\
    Your job / studies: [JOB OR SCHOOL].\n\
    Your hobbies and interests: [HOBBIES].\n\
    Your personality in three words: [TRAIT], [TRAIT], [TRAIT].\n\
    Things you care about right now: [CURRENT INTERESTS / LIFE SITUATION].\n\
    People around you: [FRIENDS / FAMILY / PETS, first names only].\n\
    \n\
    [STYLE]\n\
    How they text, as 12 to 20 rules for the bot, one per line, each starting with \"- \" and speaking to it as \"you\". Be concrete and use the numbers given: their message length, capitals, punctuation, their own emoji, their slang and spellings with real examples in quotes, how they laugh, greet, agree and sign off, their languages. Do not mention AI, bots or assistants.\n\
    \n\
    [EXAMPLES]\n\
    Four short messages they might send, one per line, in their style.";

/// What the template says about not sounding like an assistant: still true of anyone, whatever their style.
const KEPT: [&str; 5] = [
    "- You are not a helpful assistant: no customer-service tone, no \"Sure!\", \"Of course!\", \"Great question!\".",
    "- No bullet points, no numbered lists, no greeting and closing like an email.",
    "- Never use em dashes or en dashes.",
    "- Don't repeat the other person's message back at them, and ask at most one question per message.",
    "- When the conversation naturally ends, let it end.",
];

const WHO: [&str; 7] = ["Your name is", "You live in", "Your job / studies:", "Your hobbies and interests:", "Your personality in three words:", "Things you care about right now:", "People around you:"];

/// An export that was dropped in: what it is, how many messages are the owner's, or why it can't be used.
struct Row { name: String, platform: &'static str, label: String, count: usize, why: String, owner: String, /** Who wrote in it, for a WhatsApp chat. */ senders: Option<Vec<String>> }
impl Row {
    fn shown(&self, key: &str) -> Value { json!({ "key": key, "name": self.name, "platform": self.platform, "label": self.label, "count": self.count, "why": self.why, "whatsapp": self.senders.is_some(), "owner": self.owner }) }
}

struct Written { name: String, identity: HashMap<&'static str, String>, style: Vec<String>, settings: Vec<(&'static str, Value)>, shown: Value }

struct Job { id: String, dir: PathBuf, files: IndexMap<String, Row>, n: usize, state: &'static str, step: &'static str, done: usize, total: usize, why: String, result: Option<Written> }

pub struct FromChats { p: Paths, ai: Arc<Ai>, job: Mutex<Option<Job>> }

fn small() -> For<'static> { For { job: "small", persona: "", account: "system", chat: "", hurry: false, first: None, turn: 0 } }
fn broke(e: impl std::fmt::Display) -> No { No(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()) }

impl FromChats {
    pub fn new(p: Paths, ai: Arc<Ai>) -> Self { FromChats { p, ai, job: Mutex::default() } }

    fn root(&self) -> PathBuf { self.p.data.join("cache").join("from_chats") }

    fn now(&self) -> MutexGuard<'_, Option<Job>> { self.job.lock().unwrap() }

    /// The job under way, made when it is first needed. Ones left behind (the app closed part way) go after a day.
    fn job<T>(&self, f: impl FnOnce(&mut Job) -> T) -> T {
        let mut now = self.now();
        if !now.as_ref().is_some_and(|j| j.dir.is_dir()) {
            for e in fs::read_dir(self.root()).into_iter().flatten().flatten() {
                if e.metadata().ok().filter(|m| m.is_dir()).and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(86400)) { let _ = fs::remove_dir_all(e.path()); }
            }
            let id = format!("{:016x}", getrandom::u64().unwrap_or(clock::now().to_bits()));
            let dir = self.root().join(&id);
            let _ = fs::create_dir_all(&dir);
            *now = Some(Job { id, dir, files: IndexMap::new(), n: 0, state: "", step: "", done: 0, total: 0, why: String::new(), result: None });
        }
        f(now.as_mut().expect("made above"))
    }

    /// Only while it is the same one: started over, what was being written is of no use.
    fn at<T>(&self, id: &str, f: impl FnOnce(&mut Job) -> T) -> Option<T> { self.now().as_mut().filter(|j| j.id == id).map(f) }

    pub async fn status(self: Arc<Self>) -> Answer {
        let me = self.clone();
        let mut out = aside(move || Ok(me.job(|j| {
            let files: Vec<Value> = j.files.iter().map(|(k, r)| r.shown(k)).collect();
            json!({ "id": j.id, "files": files, "total": j.files.values().filter(|r| r.why.is_empty()).map(|r| r.count).sum::<usize>(),
                "write": { "state": j.state, "step": j.step, "done": j.done, "total": j.total, "why": j.why }, "result": j.result.as_ref().map(|r| &r.shown) })
        }))).await?;
        // The model the samples go to: the one doing background work. This computer's never leave it.
        let first = self.ai.known("").await.ok().and_then(|k| k.chain("small").first().map(|e| (k.label(e), e.provider == "local"))).unwrap_or_default();
        out["model"] = json!({ "label": first.0, "local": first.1 });
        Ok(out.into())
    }

    /// An export dropped in: kept aside as it comes, read for its owner's messages, and gone.
    pub async fn upload(self: Arc<Self>, name: String, r: Request) -> Answer {
        let name = py::cut(name.rsplit('/').find(|n| !n.is_empty()).unwrap_or(""), 200).to_string();
        if !name.rsplit_once('.').is_some_and(|(_, e)| ["zip", "json", "csv", "txt", "js"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            return no(400, "Drop the file the social gave you: a .zip, or the .json, .csv or .txt from inside one.")
        }
        let size: i64 = r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0);
        let me = self.clone();
        let (part, free) = aside(move || { let dir = me.job(|j| j.dir.clone()); Ok((Aside::new(&me.p, "part").map_err(broke)?, machine::free(&dir).unwrap_or(0))) }).await?;
        if size > 0 && free > 0 && size + ROOM > free { return no(507, format!("Not enough room: it is {:.1} GB, and there is {:.1} GB free.", size as f64 / 1e9, free as f64 / 1e9)) }
        let full = |e: std::io::Error| No(StatusCode::INSUFFICIENT_STORAGE, format!("Could not write it: {}", py::os_error(&e)).into());
        let mut out = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::create(&part.0).await.map_err(full)?);
        let mut body = r.into_body();
        while let Some(f) = body.frame().await {
            let Ok(f) = f else { return no(499, "Stopped.") };
            if let Some(piece) = f.data_ref() { out.write_all(piece).await.map_err(full)? }
        }
        out.flush().await.map_err(full)?;
        drop(out);
        let me = self.clone();
        let added = aside(move || { let added = me.add(&part.0, &name); drop(part); machine::give_back(); Ok(added) }).await?;
        let Answer::Ok(mut done) = self.status().await else { return no(500, "It could not be read.") };
        done.0["added"] = added.into();
        Ok(done)
    }

    /// What the app knows of the owner from its own accounts: their names there, for an export that can't say.
    fn known(&self) -> Known {
        let mut out = Known::new();
        for e in fs::read_dir(self.p.data.join("config")).into_iter().flatten().flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Some(on) = ["instagram", "telegram", "whatsapp"].into_iter().find(|on| file.strip_prefix("identity_").and_then(|f| f.strip_prefix(on)).is_some_and(|f| f.starts_with('_') && f.ends_with(".json"))) else { continue };
            let Some(who) = fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
            out.entry(on).or_default().extend(["display_name", "username", "name", "id", "user_id", "push_name"].iter().map(|k| py::text_or_empty(&who[k])).filter(|n| !n.is_empty()));
        }
        out
    }

    fn add(&self, part: &Path, name: &str) -> Vec<Value> {
        let known = self.known();
        // Whatever is odd in a file somebody else's program made, it is that file that can't be read, and no more.
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| exports::read(part, name, &known))).unwrap_or_else(|_| Err("It could not be read (something in it is not as it should be).".into()));
        let all: Vec<(exports::Found, String)> = match read { Ok(all) => all.into_iter().map(|f| (f, String::new())).collect(), Err(why) => vec![(exports::Found { label: name.into(), ..Default::default() }, why)] };
        let mut added = Vec::new();
        for (found, mut why) in all {
            let (key, dir) = self.job(|j| { j.n += 1; (format!("file-{}", j.n), j.dir.clone()) });
            if let Some(s) = &found.senders { let _ = keep(&dir.join(format!("{key}.senders")), s.iter().flat_map(|(who, all)| all.iter().map(move |m| (&who[..], m)))); } else {
                let _ = keep(&dir.join(format!("{key}.jsonl")), found.messages.iter().map(|m| ("", m)));
                if found.messages.is_empty() && why.is_empty() { why = "There are no messages of yours in it.".into() }
            }
            let row = Row { name: name.into(), platform: found.platform, label: found.label, count: found.messages.len(), why, owner: found.owner, senders: found.senders.map(|s| s.into_keys().collect()) };
            self.job(|j| j.files.insert(key.clone(), row));
            added.push(key);
        }
        self.whose(&known);
        self.job(|j| added.iter().filter_map(|k| Some(j.files.get(k)?.shown(k))).collect())
    }

    /// Which sender is the owner across the WhatsApp chats dropped in, worked out again whenever one comes or goes.
    fn whose(&self, known: &Known) {
        let (dir, chats) = self.job(|j| (j.dir.clone(), j.files.iter().filter_map(|(k, r)| Some((k.clone(), r.senders.clone()?, (r.owner.clone(), r.why.is_empty())))).collect::<Vec<_>>()));
        let owner = exports::whatsapp_owner(&chats.iter().map(|c| &c.1[..]).collect::<Vec<_>>(), known.get("whatsapp").unwrap_or(&HashSet::new()));
        for (key, senders, before) in chats {
            if !owner.is_empty() && before == (owner.clone(), true) { continue }
            let mine = if owner.is_empty() || !senders.contains(&owner) { Vec::new() } else { kept(&dir.join(format!("{key}.senders"))).filter(|(who, _)| *who == owner).map(|(_, m)| m).collect() };
            let _ = keep(&dir.join(format!("{key}.jsonl")), mine.iter().map(|m| ("", m)));
            self.job(|j| if let Some(r) = j.files.get_mut(&key) {
                (r.count, r.owner) = (mine.len(), owner.clone());
                r.why = if owner.is_empty() { "Waiting for one more WhatsApp chat, to tell which messages are yours: the name in every chat is." } else if mine.is_empty() { "There are no messages of yours in it." } else { "" }.into();
            });
        }
    }

    pub async fn remove(self: Arc<Self>, b: Value) -> Answer {
        let me = self.clone();
        aside(move || {
            let key = py::text_or_empty(&b["key"]);
            let dir = me.job(|j| j.files.shift_remove(&key).map(|_| j.dir.clone()));
            if let Some(dir) = dir { for end in ["jsonl", "senders"] { let _ = fs::remove_file(dir.join(format!("{key}.{end}"))); } }
            me.whose(&me.known());
            Ok(())
        }).await?;
        self.status().await
    }

    /// Start over: everything gathered so far goes.
    fn clear(&self) { if let Some(j) = self.now().take() { let _ = fs::remove_dir_all(j.dir); } }

    pub async fn reset(self: Arc<Self>) -> Answer {
        let me = self.clone();
        aside(move || { me.clear(); Ok(()) }).await?;
        self.status().await
    }

    /// Writes it from what was dropped in. It takes a minute: the status says how far it has got.
    pub async fn write(self: Arc<Self>) -> Answer {
        let me = self.clone();
        let Some(id) = aside(move || Ok(me.job(|j| (j.state != "writing").then(|| { (j.state, j.step, j.done, j.total, j.result) = ("writing", "reading", 0, 0, None); j.why.clear(); j.id.clone() })))).await? else { return no(409, "It is writing it already.") };
        let me = self.clone();
        tokio::spawn(async move {
            let got = me.written(&id).await;
            let _ = spawn_blocking(machine::give_back).await;
            me.at(&id, |j| match got { Ok(w) => { (j.result, j.state, j.step) = (Some(w), "done", "") } Err(why) => { (j.state, j.why) = ("failed", why) } });
        });
        self.status().await
    }

    /// The model's answer, asked again with twice the room when it comes back empty: one that thinks before it answers can
    /// spend all of it thinking, and say nothing.
    async fn ask(&self, prompt: &str, instructions: &str, most: i64) -> String {
        let said = self.ai.condense(&small(), prompt, instructions, most).await;
        if said.trim().is_empty() { self.ai.condense(&small(), prompt, instructions, most * 2).await.trim().into() } else { said.trim().into() }
    }

    async fn written(&self, id: &str) -> Result<Written, String> {
        let dir = self.at(id, |j| j.dir.clone()).unwrap_or_default();
        let (count, stats, picked) = spawn_blocking(move || { let all = clean(everything(&dir)); (all.len(), measure(&all), sample(&all, SAMPLE)) }).await.map_err(|e| format!("It could not be written: {e}"))?;
        if count < ENOUGH { return Err(format!("Only {count} of your messages to go on, too few to know how you text. Add another export.")) }
        if self.ai.nobody_for(&small()).await.is_some() { return Err("No model is set up. Add one under Settings, Models.".into()) }
        let batches: Vec<&[Line]> = picked.chunks(BATCH).collect();
        let mut notes = Vec::new();
        for (i, batch) in batches.iter().enumerate() {
            self.at(id, |j| (j.step, j.done, j.total) = ("notes", i, batches.len())).ok_or_else(String::new)?;
            let lines: Vec<String> = batch.iter().map(|l| format!("[{}] {}", chrono::DateTime::from_timestamp(l.said.ts as i64, 0).unwrap_or_default().with_timezone(&chrono::Local).format("%Y-%m"), py::cut(&l.said.text, 300))).collect();
            let note = self.ask(&format!("Their messages:\n\n{}", lines.join("\n")), NOTES, 3000).await;
            if !note.is_empty() { notes.push(note) }
        }
        if notes.is_empty() { return Err("The model did not answer. Check Settings, Models, and try again.".into()) }
        self.at(id, |j| (j.step, j.done) = ("writing", batches.len())).ok_or_else(String::new)?;
        let part = |x: f64| (x * 100.0) as i64;
        let or_none = |all: &[String], with: &str| if all.is_empty() { "none".into() } else { all.join(with) };
        let numbers = format!("Measured over {} of their messages: a typical message is {} characters; {}% start in lowercase; {}% end with a full stop; {}% have an emoji ({}); laughs: {}; they send about {:?} messages in a row.",
            stats.messages, stats.length, part(stats.lowercase), part(stats.stops), part(stats.with_emoji), or_none(&stats.top(8), " "), or_none(&stats.laughs, ", "), stats.burst);
        let raw = self.ask(&format!("{numbers}\n\nThe notes:\n\n{}", notes.join("\n\n---\n\n")), FINAL, 4000).await;
        let mut said = parse(&raw);
        // Their messages never said their name: the one their export goes by.
        if said.name.is_empty() { said.name = self.at(id, |j| j.files.values().filter(|r| r.count > 0 && r.why.is_empty()).map(|r| r.owner.trim()).find(|n| !n.is_empty() && !n.chars().all(|c| c.is_ascii_digit())).map(|n| py::cut(n, 40).to_string())).flatten().unwrap_or_default() }
        if said.style.len() < 4 { return Err("The model's answer was not a persona. Try again, or pick another model for background work under Settings, Models.".into()) }
        let p = self.p.clone();
        let usual = aside(move || Ok(config::get(&*config::base(&p)?, "bot.reactions.emojis").and_then(Value::as_array).cloned().unwrap_or_default())).await.unwrap_or_default();
        let settings = settings(&stats, &said.name, &usual);
        let shown = json!({ "name": said.name, "text": assemble(&said.identity, &said.style, &said.name), "examples": said.examples, "settings": settings.iter().cloned().map(|(k, v)| (k.to_string(), v)).collect::<serde_json::Map<_, _>>(),
            "stats": { "messages": stats.messages, "median_length": stats.length, "lowercase": stats.lowercase, "with_emoji": stats.with_emoji, "top_emoji": stats.top(12), "laughs": stats.laughs, "burst": stats.burst }, "count": count });
        Ok(Written { name: said.name, identity: said.identity, style: said.style, settings, shown })
    }

    /// The persona, made from what was written. A new one: nothing that exists changes, and no account is given it.
    pub async fn create(self: Arc<Self>, b: Value) -> Answer {
        aside(move || {
            let s = |k: &str| py::text_or_empty(&b[k]);
            let given = py::one_spaced(&s("name"));
            let Some((name, text, set)) = self.job(|j| j.result.as_ref().map(|r| {
                let name = [py::cut(&given, 40).trim_end(), &r.name, "From my chats"].into_iter().find(|n| !n.is_empty()).unwrap_or_default().to_string();
                (name.clone(), assemble(&r.identity, &r.style, &name), r.settings.clone())
            })) else { return no(400, "Nothing has been written yet.") };
            let id = personas::create(&self.p, &New { name: &name, color: &s("color"), color2: &s("color2"), from: None, memory: false }).map_err(broke)?;
            personas::write_text(&self.p, &id, &text).map_err(broke)?;
            let mut own = personas::overrides(&self.p, &id);
            own.extend(set.into_iter().map(|(k, v)| (k.to_string(), v)));
            own.insert("bot.trigger".into(), name.into());
            personas::save(&self.p, &id, own).map_err(broke)?;
            self.clear();
            Ok(json!({ "ok": true, "persona": cast::short(&self.p, &id) }).into())
        }).await
    }
}

// ── What is kept while it goes on ──

/// One message a line, with who wrote it where that is not known to be the owner yet.
fn keep<'a>(path: &Path, all: impl Iterator<Item = (&'a str, &'a Message)>) -> std::io::Result<()> {
    let mut f = BufWriter::new(fs::File::create(path)?);
    for (who, m) in all { writeln!(f, "{}", json!([m.ts, m.text, m.chat, who]))? }
    f.flush()
}
fn kept(path: &Path) -> impl Iterator<Item = (String, Message)> + use<> {
    fs::File::open(path).into_iter().flat_map(|f| BufReader::new(f).lines().map_while(Result::ok)).filter_map(|l| {
        let mut l: Value = serde_json::from_str(&l).ok()?;
        let mut s = |i: usize| match l[i].take() { Value::String(s) => s, _ => String::new() };
        let (text, chat, who) = (s(1), s(2), s(3));
        Some((who, Message { ts: l[0].as_f64()?, text, chat }))
    })
}

/// One of their messages, and which export it is from.
#[derive(Clone)]
pub struct Line { pub from: usize, pub said: Message }

fn everything(dir: &Path) -> Vec<Line> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| e == "jsonl")).collect();
    files.sort();
    files.iter().enumerate().flat_map(|(from, f)| kept(f).map(move |(_, said)| Line { from, said })).collect()
}

// ── How they text, counted ──

fn starts(s: &str, with: &str) -> bool { s.as_bytes().get(..with.len()).is_some_and(|b| b.eq_ignore_ascii_case(with.as_bytes())) }

/// Whether there is more in it than links.
fn has_words(mut s: &str) -> bool {
    loop {
        s = s.trim_start();
        if s.is_empty() { return false }
        let Some(after) = ["http://", "https://", "www."].iter().find(|l| starts(s, l)).map(|l| &s[l.len()..]).filter(|r| r.chars().next().is_some_and(|c| !c.is_whitespace())) else { return true };
        s = &after[after.find(char::is_whitespace).unwrap_or(after.len())..];
    }
}

/// Their words, without what says nothing about how they text: a link on its own.
pub fn clean(all: Vec<Line>) -> Vec<Line> {
    all.into_iter().filter_map(|mut l| { let t = l.said.text.trim(); if !has_words(t) { return None } let t = py::cut(t, 1500); if t.len() != l.said.text.len() { l.said.text = t.into() } Some(l) }).collect()
}

const JOINED: char = '\u{200d}';
const DRAWN: char = '\u{fe0f}';

/// The emojis in it, each with what belongs to it.
fn emojis(s: &str) -> Vec<&str> {
    let flag = |c: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    let one = |c: char| matches!(c, '\u{1f300}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2b50}' | '\u{2b55}');
    let (mut out, mut at) = (Vec::new(), 0);
    if s.is_ascii() { return out }
    while let Some(c) = s[at..].chars().next() {
        let mut end = at + c.len_utf8();
        let next = |end: usize| s[end..].chars().next();
        if flag(c) && let Some(n) = next(end).filter(|n| flag(*n)) { end += n.len_utf8(); out.push(&s[at..end]) }
        else if one(c) {
            if next(end) == Some(DRAWN) { end += DRAWN.len_utf8() }
            while next(end) == Some(JOINED) && let Some(n) = next(end + JOINED.len_utf8()).filter(|n| one(*n) && !matches!(n, '\u{2b50}' | '\u{2b55}')) {
                end += JOINED.len_utf8() + n.len_utf8();
                if next(end) == Some(DRAWN) { end += DRAWN.len_utf8() }
            }
            out.push(&s[at..end]);
        }
        at = end;
    }
    out
}

/// A word that is a laugh: haha, lol, lmao, mdr, ptdr, xd, jaja, kkk, rsrs.
fn a_laugh(w: &str) -> bool {
    /// This, and then its last letter as often as they like.
    fn long(w: &str, start: &str) -> bool { w.strip_prefix(start).is_some_and(|r| r.bytes().all(|b| Some(&b) == start.as_bytes().last())) }
    fn again(w: &str, of: &str, least: usize) -> bool { w.len().is_multiple_of(of.len()) && w.len() / of.len() >= least && w.as_bytes().chunks(of.len()).all(|c| c == of.as_bytes()) }
    match w.as_bytes().first() {
        Some(b'a' | b'h') => again(w, "he", 2) || { let w = w.strip_prefix('a').unwrap_or(w); again(w.strip_suffix('h').unwrap_or(w), "ha", 2) },
        Some(b'l') => long(w, "lmao") || long(w, "lmfao") || w[1..].trim_start_matches('o').len() < w.len() - 1 && { let r = w[1..].trim_start_matches('o'); !r.is_empty() && r.bytes().all(|b| b == b'l') },
        Some(b'm') => long(w, "mdr"),
        Some(b'p') => long(w, "ptdr"),
        Some(b'x') => long(w, "xd"),
        Some(b'j') => again(w, "ja", 2),
        Some(b'k') => long(w, "kkk"),
        Some(b'r') => again(w, "rs", 2),
        _ => false,
    }
}

/// The same with no letter more than twice in a row: "lmaoooo" and "lmaoo" are one laugh.
fn shorter(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars() { if !(out.ends_with(c) && out[..out.len() - c.len_utf8()].ends_with(c)) { out.push(c) } }
    out
}

pub struct Counted { pub messages: usize, pub length: usize, pub lowercase: f64, pub stops: f64, pub with_emoji: f64, pub emojis: Vec<(String, usize)>, pub laughs: Vec<String>, pub burst: f64 }
impl Counted { fn top(&self, n: usize) -> Vec<String> { self.emojis.iter().take(n).map(|e| e.0.clone()).collect() } }

/// The most said first, and of two said as often the one that came first.
fn most(all: IndexMap<String, usize>, n: usize) -> Vec<(String, usize)> { let mut all: Vec<_> = all.into_iter().collect(); all.sort_by_key(|a| std::cmp::Reverse(a.1)); all.truncate(n); all }

pub fn measure(all: &[Line]) -> Counted {
    let (mut lengths, mut lettered, mut lower, mut stops, mut with) = (Vec::with_capacity(all.len()), 0, 0, 0, 0);
    let (mut drawn, mut laughs) = (IndexMap::new(), IndexMap::new());
    let mut chats: HashMap<(usize, &str), Vec<f64>> = HashMap::new();
    for l in all {
        let t = &l.said.text[..];
        lengths.push(t.chars().count());
        if let Some(c) = t.chars().next().filter(|c| c.is_alphabetic()) { lettered += 1; lower += c.is_lowercase() as usize }
        stops += (t.ends_with('.') && !t.ends_with("..")) as usize;
        let e = emojis(t);
        with += !e.is_empty() as usize;
        for e in e { if let Some(n) = drawn.get_mut(e) { *n += 1 } else { drawn.insert(e.to_string(), 1); } }
        for w in t.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| w.len() > 1 && w.is_ascii() && b"ahlmpxjkrAHLMPXJKR".contains(&w.as_bytes()[0])) {
            let w = w.to_ascii_lowercase();
            if a_laugh(&w) { *laughs.entry(shorter(&w)).or_insert(0) += 1 }
        }
        chats.entry((l.from, &l.said.chat)).or_default().push(l.said.ts);
    }
    lengths.sort_unstable();
    // Messages in a row in one chat, a minute and a half apart at most: one thought sent as several.
    let runs: usize = chats.values_mut().map(|at| { at.sort_by(f64::total_cmp); 1 + at.windows(2).filter(|w| w[1] - w[0] > 90.0).count() }).sum();
    let part = |n: usize, of: usize| py::rounded(n as f64 / of.max(1) as f64, 2);
    Counted { messages: all.len(), length: lengths.get(lengths.len() / 2).copied().unwrap_or(0), lowercase: part(lower, lettered), stops: part(stops, all.len()), with_emoji: part(with, all.len()),
        emojis: most(drawn, 40), laughs: most(laughs, 4).into_iter().map(|l| l.0).collect(), burst: py::rounded(all.len() as f64 / runs.max(1) as f64, 1) }
}

/// About this many of their messages, taken in turn from every chat, the newest of each first and no line twice: one long chat
/// must not be all the model hears. Oldest first, as they are read.
pub fn sample(all: &[Line], n: usize) -> Vec<Line> {
    let mut order: Vec<&Line> = all.iter().collect();
    order.sort_by(|a, b| b.said.ts.total_cmp(&a.said.ts));
    let mut chats: IndexMap<(usize, &str), VecDeque<&Line>> = IndexMap::new();
    for l in order { chats.entry((l.from, &l.said.chat)).or_default().push_back(l) }
    let mut queues: Vec<VecDeque<&Line>> = chats.into_values().collect();
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    while !queues.is_empty() && out.len() < n {
        for q in &mut queues {
            while let Some(l) = q.pop_front() { if seen.insert(py::one_spaced(&l.said.text.to_lowercase())) { out.push(l.clone()); break } }
            if out.len() >= n { break }
        }
        queues.retain(|q| !q.is_empty());
    }
    out.sort_by(|a, b| a.said.ts.total_cmp(&b.said.ts));
    out
}

// ── Writing it ──

fn letter(c: char) -> bool { c.is_alphanumeric() || c == '_' }

/// Where an email around this @ begins and ends.
fn email(s: &str, at: usize) -> Option<(usize, usize)> {
    let edge = |i: usize| s[..i].chars().next_back().is_some_and(letter) != s[i..].chars().next().is_some_and(letter);
    let begin = at - s[..at].chars().rev().take_while(|c| letter(*c) || ".+-".contains(*c)).map(char::len_utf8).sum::<usize>();
    let begin = s[begin..at].char_indices().map(|(i, _)| begin + i).find(|i| edge(*i))?;
    let host = s[at + 1..].find(|c| !letter(c) && c != '-').filter(|i| *i > 0).map(|i| at + 1 + i).filter(|i| s[*i..].starts_with('.'))? + 1;
    let end = host + s[host..].find(|c| !letter(c) && !".-".contains(c)).unwrap_or(s.len() - host);
    s[host..end].char_indices().map(|(i, c)| host + i + c.len_utf8()).rev().find(|i| edge(*i)).map(|e| (begin, e))
}

/// How long the phone number is that begins here: nine digits or more, since a span of years ("2019 - 2021") is not one.
fn phone(s: &str) -> Option<(usize, bool)> {
    let body = s.strip_prefix('+').unwrap_or(s);
    if !body.starts_with(|c: char| c.is_ascii_digit()) { return None }
    let run = body.bytes().take_while(|b| b.is_ascii_digit() || b" ()./-".contains(b)).count();
    let end = (9..=run).rev().find(|e| body.as_bytes()[e - 1].is_ascii_digit() && !body[*e..].starts_with(letter))?;
    Some((s.len() - body.len() + end, body.as_bytes()[..end].iter().filter(|b| b.is_ascii_digit()).count() >= 9))
}

/// No email or phone number gets into a persona, whatever the model put there.
fn scrub(s: &str) -> String {
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    while let Some(i) = s[at..].find('@').map(|i| at + i) {
        match email(s, i).filter(|(b, _)| *b >= from) { Some((b, e)) => { out += &s[from..b]; out += "[EMAIL]"; (from, at) = (e, e) } None => at = i + 1 }
    }
    let s = out + &s[from..];
    let (mut out, mut at, mut before) = (String::new(), 0, None);
    while let Some(c) = s[at..].chars().next() {
        match phone(&s[at..]).filter(|_| !before.is_some_and(letter)) {
            Some((n, real)) => { out += if real { "[NUMBER]" } else { &s[at..at + n] }; at += n; before = Some('0') }
            None => { out.push(c); at += c.len_utf8(); before = Some(c) }
        }
    }
    out
}

#[derive(Default)]
pub struct Parsed { pub name: String, pub identity: HashMap<&'static str, String>, pub style: Vec<String>, pub examples: Vec<String> }

pub fn parse(raw: &str) -> Parsed {
    let mut parts: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut now = "";
    for l in raw.lines() {
        match l.trim() { h @ ("[NAME]" | "[IDENTITY]" | "[STYLE]" | "[EXAMPLES]") => { now = h; parts.insert(h, Vec::new()); } l if !now.is_empty() && !l.is_empty() => parts.entry(now).or_default().push(l), _ => {} }
    }
    let part = |k: &str| parts.get(k).map_or(&[][..], Vec::as_slice);
    let mut out = Parsed::default();
    let name: String = part("[NAME]").first().filter(|n| !n.contains('[')).unwrap_or(&"").chars().filter(|c| letter(*c) || " '-.".contains(*c)).collect();
    out.name = py::cut(name.trim(), 40).to_string();
    if matches!(&out.name.to_lowercase()[..], "nothing" | "none" | "unknown" | "na") { out.name.clear() }
    for l in part("[IDENTITY]") { let l = scrub(l); for k in WHO { if l.starts_with(k) { out.identity.insert(k, l.clone()); } } }
    out.style = part("[STYLE]").iter().filter(|l| l.starts_with("- ")).map(|l| scrub(l)).take(24).collect();
    out.examples = part("[EXAMPLES]").iter().take(4).map(|l| scrub(l.trim_start_matches(['-', '\u{2022}', ' ']).trim_matches('"'))).collect();
    if out.name.is_empty() {
        let l = out.identity.get(WHO[0]).map_or("", String::as_str);
        out.name = named(l).map_or(String::new(), |(_, n, _)| if n.contains(['[', ']']) { String::new() } else { py::cut(n.trim(), 40).into() });
    }
    out
}

/// "Your name is ", the name, and the rest of the line: " and you are 19 years old.", or from the first dot or comma on.
fn named(l: &str) -> Option<(&str, &str, &str)> {
    let rest = l.strip_prefix(WHO[0])?;
    let from = l.len() - rest.trim_start().len();
    if from == WHO[0].len() || from == l.len() { return None }
    let first = from + l[from..].chars().next()?.len_utf8();
    let ends = l[first..].char_indices().map(|(i, c)| (first + i, c)).find(|(i, c)| ".,".contains(*c) || c.is_whitespace() && l[*i..].trim_start().starts_with("and you are")).map_or(l.len(), |e| e.0);
    Some((&l[..from], &l[from..ends], &l[ends..]))
}

/// The template, with who they are and how they text in it, and the rest of it as it is.
pub fn assemble(identity: &HashMap<&'static str, String>, style: &[String], name: &str) -> String {
    let text = personas::TEMPLATE.lines().map(|l| {
        let Some(k) = WHO.iter().find(|k| l.starts_with(**k)) else { return l.to_string() };
        let l = identity.get(k).map_or(l, String::as_str);
        match named(l) { Some((before, _, after)) if *k == WHO[0] && !name.is_empty() => format!("{before}{name}{}", if after.is_empty() { "." } else { after }), _ => l.into() }
    }).collect::<Vec<_>>().join("\n");
    let mark = "# \u{2500}\u{2500} ";
    let section = format!("{mark}HOW YOU TALK (learned from your own messages) \u{2500}\u{2500}\nThis is how you really text. Keep to it.\n{}\n{}\n\n", style.join("\n"), KEPT.join("\n"));
    let heads: Vec<usize> = text.match_indices(mark).map(|m| m.0).filter(|i| *i == 0 || text[..*i].ends_with('\n')).collect();
    let there = heads.iter().position(|i| text[i + mark.len()..].starts_with("HOW YOU TALK")).and_then(|n| Some((heads[n], *heads.get(n + 1)?)));
    let text = match there { Some((from, to)) => format!("{}{section}{}", &text[..from], &text[to..]), None => format!("{}\n\n{section}", text.trim_end()) };
    format!("{}\n", text.trim_end())
}

/// The settings its numbers call for: how long its messages are, and the emojis it reacts with.
pub fn settings(c: &Counted, name: &str, usual: &[Value]) -> Vec<(&'static str, Value)> {
    let mode = if c.length <= 28 && c.burst >= 1.3 || c.length <= 18 { "short" } else if c.length >= 80 { "chatty" } else { "balanced" };
    let mut out = vec![("bot.message_style.mode", Value::from(mode))];
    let mut theirs: Vec<Value> = c.emojis.iter().filter(|(e, n)| *n >= 2 && e.chars().filter(|c| *c != DRAWN).count() == 1).take(24).map(|e| e.0.clone().into()).collect();
    if !theirs.is_empty() {
        for e in usual { if theirs.len() < 12 && !theirs.contains(e) { theirs.push(e.clone()) } }
        out.push(("bot.reactions.emojis", theirs.into()));
    }
    if !name.is_empty() { out.push(("bot.trigger", name.into())) }
    out
}
