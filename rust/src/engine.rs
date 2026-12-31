//! A message in, what to say to it out (app/core/engine.py): how the persona is, what it knows of whoever wrote and what was said
//! before. Every platform hands over its messages the same way, and sends what comes back its own way.
use crate::{clips::Eyes, accounts::{self, Platform}, ai::{Ai, Fail, For}, config::get, db::{self, Db}, dice::Dice, gallery, hours, manner::{self, Mood, folded}, memory, minecraft, online::{self, Online, journal, lookup::Whom}, paths::Paths, personas::{self, DEFAULT}, pictures::SEEN, py};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::PathBuf, sync::{Arc, LazyLock, Mutex}};
use tokio::task::{JoinSet, spawn_blocking};

/// The most of a conversation that goes along with a message, and from where on its beginning is put into a few words.
pub const MOST: usize = 30;
const LONG: usize = 20;
/// The conversations kept in mind: the ones longest without a word go first.
const TALKS: usize = 1000;

/// A message, whatever it came in on.
pub struct Message {
    pub on: &'static Platform,
    /// Who wrote it, by the platform's number for them, and what they are called.
    pub who: String, pub name: String,
    pub channel: String,
    pub text: String,
    pub picture: Option<String>,
    /// Between the two of them, not in a group.
    pub private: bool,
    /// Seconds since it came in.
    pub waited: f64,
    pub with: With,
}

/// Hears what is being looked up online for a reply.
pub type Looking = Arc<dyn Fn(&str) + Send + Sync>;

/// What a platform has to say about a message.
#[derive(Default)]
pub struct With {
    /// The persona in other words than its own text, and what this is when it is more than a message.
    pub persona: Option<String>, pub context: String,
    /// The persona that answers, when that isn't the account's.
    pub by: Option<String>,
    /// The language to answer in, whatever they write in.
    pub language: String,
    /// iMessage: the tapbacks there are, and its effects.
    pub tapbacks: Vec<String>, pub effects: bool,
    /// The reply can do things: Minecraft's commands.
    pub acts: bool,
    pub no_pictures: bool, pub no_memory: bool, pub no_stats: bool,
    /// The reply is no use later: a LIVE.
    pub hurry: bool,
    /// The picture is only the cover of a video they sent a link of: watched, that says nothing more.
    pub cover: bool,
    /// Nothing is looked up for it, and no link read: it can't wait for that.
    pub no_web: bool,
    /// Told what is being looked up as that begins, and "" once it is over.
    pub looking: Option<Looking>,
    pub account: Option<i64>,
}

/// What to send. A tapback can be all there is to it.
#[derive(Default, Debug, PartialEq)]
pub struct Reply { pub text: String, pub react: Option<String>, pub effect: Option<String>, pub picture: Option<PathBuf> }

/// One account's side of all its conversations.
pub struct Engine {
    pub ai: Arc<Ai>, online: Arc<Online>, paths: Paths, account: String,
    talks: Mutex<Recent<Vec<Value>>>, speaks: Mutex<Recent<(String, u64)>>, sent: Mutex<Recent<PathBuf>>,
    pub mood: Mutex<Mood>, dice: Mutex<Dice>, after: Mutex<JoinSet<()>>,
}

/// So many of something, the ones last used.
struct Recent<T> { all: HashMap<String, (u64, T)>, now: u64 }
impl<T> Default for Recent<T> { fn default() -> Self { Recent { all: HashMap::new(), now: 0 } } }
impl<T> Recent<T> {
    fn at(&mut self, key: &str, new: impl FnOnce() -> T) -> &mut T {
        self.now += 1;
        if self.all.len() >= TALKS && !self.all.contains_key(key) && let Some(old) = self.all.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) { self.all.remove(&old); }
        let now = self.now;
        let one = self.all.entry(key.into()).or_insert_with(|| (now, new()));
        one.0 = now;
        &mut one.1
    }
    fn get(&self, key: &str) -> Option<&T> { self.all.get(key).map(|(_, t)| t) }
}

struct Words { refuses: Vec<String>, says_what: Vec<String>, refusing: Vec<Regex>, refusal: Regex, picture: Vec<Regex>, video: Vec<Regex>, call: Regex }
static WORDS: LazyLock<Words> = LazyLock::new(|| {
    let list = |k: &str| crate::providers::strings(&manner::TABLES[k]);
    // Accents are off on both sides, so that a word ends where it ends. The one thing left out of these is "I can't help it".
    let like = |s: &str| Regex::new(&format!("(?i){}", folded(&s.replace(r"(?!\s+it\b)", "")))).expect("a pattern");
    let all = |k: &str| list(k).iter().map(|s| like(s)).collect();
    Words { refuses: list("refuses"), says_what: list("says_what"), refusing: all("refusing"), refusal: like(&py::text(&manner::TABLES["refusal"][0])), picture: all("picture"), video: all("video"), call: like(&py::text(&manner::TABLES["call"][0])) }
});

/// How text and phrases are both compared: small letters, straight quotes, single spaces.
fn plain(text: &str) -> String {
    let straight: String = text.chars().map(|c| match c { '\u{2019}' | '\u{2018}' | '\u{2bc}' | '\u{2032}' | '\u{b4}' | '`' => '\'', '\u{201c}' | '\u{201d}' => '"', c => c }).collect();
    py::one_spaced(&straight.to_lowercase())
}

/// It says that it is an AI. That is never taken back.
pub fn says_what_it_is(text: &str) -> bool {
    let said = plain(text);
    WORDS.says_what.iter().any(|w| said.contains(w)) || ["suis pas un humain", "suis pas une vraie personne"].iter().any(|w| said.contains(w))
}

/// What is known of somebody, as the persona is told it.
pub fn remembered(facts: &Map<String, Value>) -> String {
    let all: Vec<String> = facts.iter().filter(|(k, _)| !k.starts_with("__")).map(|(k, v)| format!("- {k}: {}", py::text(v))).collect();
    if all.is_empty() { return String::new() }
    format!("\nWhat you remember about this person (use it naturally when relevant, never list it out loud and never mention that you 'remember' or 'stored' anything):\n{}", all.join("\n"))
}

/// It says no the way a model does, not the way the persona would (bot.refusal).
pub fn refuses(cfg: &Value, text: &str) -> bool {
    let set = get(cfg, "bot.refusal").unwrap_or(&Value::Null);
    if !set.get("enabled").is_none_or(py::truthy) || says_what_it_is(text) { return false }
    let said = plain(text);
    let mut own = set["extra_phrases"].as_array().into_iter().flatten().map(|p| plain(&py::text(p))).filter(|p| !p.is_empty());
    if !py::truthy(&set["replace_phrases"]) && WORDS.refuses.iter().any(|w| said.contains(w)) || own.any(|w| said.contains(&w)) { return true }
    let said = folded(&said);
    // "I can't help it" is no refusal.
    let but = said.replace("can't help it", "can't. it").replace("cant help it", "cant. it");
    WORDS.refusing.iter().enumerate().any(|(i, r)| r.is_match(if i == 1 { &but } else { &said }))
        || WORDS.refusal.is_match(said.trim_matches(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '\'')))
}

/// They ask for a video of it, or for a photo.
pub fn wants_video(text: &str) -> bool { let t = folded(text); !WORDS.call.is_match(&t) && WORDS.video.iter().any(|r| r.is_match(&t)) }
pub fn wants_picture(text: &str) -> bool { let t = folded(text); WORDS.picture.iter().any(|r| r.is_match(&t)) }

/// The reply without its [[EFFECT:name]], and iMessage's own name for that effect.
pub fn effect(text: &str) -> (String, Option<String>) {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[\s*EFFECT\s*:\s*([^\]]{0,40})\]\]|\[\[\s*EFFECT[^\]]*$").unwrap());
    let found = TAG.captures_iter(text).find_map(|c| manner::TABLES["effects"][py::one_spaced(&c.get(1)?.as_str().to_lowercase())].as_str().map(String::from));
    (manner::closed_up(&TAG.replace_all(text, "")), found)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn turn(who: &str, text: &str) -> Value { json!({ "role": who, "content": text }) }

/// What a message is answered with, all that is in files and in the database.
struct Known { persona: String, cfg: Arc<Value>, text: String, facts: Map<String, Value>, playing: String, picture: Option<(PathBuf, String, bool)> }

impl Engine {
    pub fn new(online: Arc<Online>, account: &str) -> Self {
        Engine { paths: online.ai.paths.clone(), ai: online.ai.clone(), online, account: account.into(), talks: Mutex::default(), speaks: Mutex::default(), sent: Mutex::default(), mood: Mutex::default(), dice: Mutex::default(), after: Mutex::default() }
    }
    /// For a test: this is what comes up.
    pub fn lucky(self, rolls: Vec<f64>) -> Self { self.luck(rolls); self }
    pub fn luck(&self, rolls: Vec<f64>) { *lock(&self.dice) = Dice::told(rolls) }
    fn say(&self, text: &str) { self.ai.logs().add(&self.account, text, None) }
    fn one<T: Clone>(&self, of: &[T]) -> Option<T> { lock(&self.dice).one(of).cloned() }

    fn known(&self, by: Option<String>, who: &str, said: &str, own: bool, pictures: bool) -> Option<Known> {
        let p = &self.paths;
        let persona = by.or_else(|| personas::assigned(p).remove(&self.account)).unwrap_or(DEFAULT.into());
        let cfg = crate::config::scoped(p, &persona).ok()?.1;
        let d = db::open(p);
        let picture = if pictures && get(&cfg, "bot.pictures.enabled").is_none_or(py::truthy) { self.picture(&d, &persona, who, said) } else { None };
        Some(Known { facts: memory::all(&d, &persona, who), playing: minecraft::rule(p, &cfg, &crate::env::read(p), &persona, said), text: if own { String::new() } else { personas::text(p, &persona) }, picture, persona, cfg })
    }

    /// One of its own to send, when that is what they ask for, and never the same twice in a row: where it is, what is on it, and
    /// whether it is a video. No video there is a photo.
    fn picture(&self, d: &Db, persona: &str, who: &str, said: &str) -> Option<(PathBuf, String, bool)> {
        let video = wants_video(said);
        if !video && !wants_picture(said) { return None }
        let (folder, about) = (personas::pictures(&self.paths, persona), db::pictures(d, persona));
        let pick = |video: bool| {
            let all: Vec<(PathBuf, String)> = gallery::names(&folder).into_iter().filter(|n| gallery::is_video(n) == video)
                .filter_map(|n| Some((folder.join(&n), about.get(&n).map(|a| a.description.clone()).filter(|a| !a.is_empty())?))).collect();
            let last = lock(&self.sent).get(who).cloned();
            let others: Vec<_> = all.iter().filter(|(path, _)| Some(path) != last.as_ref()).cloned().collect();
            let (path, about) = self.one(if others.is_empty() { &all } else { &others })?;
            *lock(&self.sent).at(who, PathBuf::new) = path.clone();
            Some((path, about, video))
        };
        if video { pick(true) } else { None }.or_else(|| if !video && wants_picture(said) { pick(false) } else { None })
    }

    /// What to say to it, or nothing.
    pub async fn answer(self: &Arc<Self>, m: &Message) -> Option<Reply> { self.reply(m).await.ok().flatten() }

    /// The same, with why there is none when that is for the owner to put right: a model on this computer that won't load.
    pub async fn reply(self: &Arc<Self>, m: &Message) -> Result<Option<Reply>, String> {
        let mut why = None;
        let got = self.think(m, &mut why).await;
        match why { Some(why) if got.is_none() => Err(why), _ => Ok(got) }
    }

    async fn think(self: &Arc<Self>, m: &Message, why: &mut Option<String>) -> Option<Reply> {
        let (me, by, who, said, own, pictures) = (self.clone(), m.with.by.clone(), m.who.clone(), m.text.clone(), m.with.persona.is_some(), !m.with.no_pictures);
        let k = spawn_blocking(move || me.known(by, &who, &said, own, pictures)).await.ok()??;
        let (cfg, bot) = (&*k.cfg, &k.cfg["bot"]);
        let f = For { job: "replies", persona: &k.persona, account: &self.account, chat: &m.who, hurry: m.with.hurry, first: None, turn: 0 };
        let key = format!("{}-{}", m.who, m.channel);
        let mut talk = lock(&self.talks).get(&key).cloned().unwrap_or_default();
        let mut how = self.instructions(m, &k);

        // The language they write in. A few letters say nothing about it, so it is looked at now and then.
        let speaks = if m.with.language.is_empty() {
            let (mut tag, n) = { let mut all = lock(&self.speaks); let s = all.at(&m.who, || (bot["default_language"].as_str().unwrap_or("en").into(), 0)); s.1 += 1; s.clone() };
            if (n == 1 || n % 5 == 0) && m.text.chars().filter(|c| c.is_alphabetic()).count() >= 8 && let Some(now) = self.ai.language(&f, &talk, &m.text).await {
                lock(&self.speaks).at(&m.who, || (String::new(), n)).0 = now.clone();
                tag = now;
            }
            tag
        } else { m.with.language.clone() };
        let named = manner::language(&speaks);
        how += &if m.with.language.is_empty() { format!("\n\n[LANGUAGE: The user is writing in {named}. Reply in {named} only, matching their casual tone and register.]") }
            else { format!("\n\n[LANGUAGE: Reply in {named} only, whatever language they write in, in a casual tone and register.]") };
        how += &format!("\n\n[CURRENT TIME: It is currently {} in France (Paris time). Use this if someone asks what time or date it is, or if it's relevant.]", hours::in_paris());
        how += &self.late(bot, m.waited, &speaks);
        let web = (!m.with.no_web).then(|| online::set(cfg));
        let (mut text, mut picture) = (m.text.clone(), m.picture.clone());
        if text.contains("http") {
            // What they sent a link of is watched first, and any other link read.
            let say = |what: &str| self.say(what);
            let first = accounts::account(&self.account).filter(|(on, _)| on.id == "instagram").map_or(0, |(_, n)| n);
            let shown = Eyes { ai: &self.ai, f: &f, cfg, say: &say, first }.read(&text).await;
            for note in shown.notes { text += &format!("\n{note}") }
            if picture.is_none() { picture = shown.cover } else if shown.watched && m.with.cover { picture = None }
            if web.as_ref().is_some_and(|s| s.links) && !m.with.hurry { text = self.online.read_links(&f, &text).await }
        }

        talk.push(turn("user", &text));
        talk.drain(..talk.len().saturating_sub(MOST));
        if talk.len() > LONG { talk = self.ai.shorten(&f, talk, &how).await }
        lock(&self.talks).at(&key, Vec::new).clone_from(&talk);
        let mut failed = |e| { self.say(&format!("[Engine] AI error for {}: {e}", m.name)); if let Fail::WontLoad(said) = e { *why = Some(said) } };
        // It is looked at once, however often the reply is asked for: what is on it stays in the conversation.
        let seen = match &picture { Some(url) => self.ai.see(&f, &text, url).await.map_err(&mut failed).ok()?, None => None };
        if let Some(seen) = &seen { talk.pop(); talk.push(turn("user", seen)); self.now(&key, |t| if t.last().is_some_and(|l| l["role"] == "user") { t.pop(); t.push(turn("user", seen)) }) }

        if let Some(s) = &web { how += &journal::told(&self.paths, &k.persona, s) }
        // Asked seriously, it says what it is. This goes last, over everything above.
        how += HONEST;
        let seen = if seen.is_some() { SEEN } else { "" };
        let ask = |more: String| { let (f, how, talk) = (&f, format!("{how}{more}{seen}"), &talk); Box::pin(async move { self.ai.reply(f, &how, talk, None).await }) as _ };
        let said = match &web {
            Some(s) => { let quiet = |_: &str| {}; self.online.reply(&f, s, Whom { name: &m.name, talk: &key, about: &text, looking: m.with.looking.as_deref().unwrap_or(&quiet) }, &ask).await }
            None => ask(String::new()).await,
        };
        let mut said = said.map_err(failed).ok()?;
        if refuses(cfg, &said) {
            // Not that, and not nothing either: someone who gets an odd message says something short.
            self.say(&format!("[Engine] Refusal from {}, sending a short reaction instead", m.name));
            let mut own: Vec<String> = get(cfg, "bot.refusal.fallbacks").and_then(Value::as_array).into_iter().flatten().map(|s| py::text(s).trim().to_string()).filter(|s| !s.is_empty()).collect();
            if own.is_empty() { own = vec!["wtf".into(), "??".into()] }
            said = self.one(&own)?;
        }

        let mut out = Reply::default();
        // How often it reacts is this number's to say: told to do it rarely, a model still does it nearly every time.
        let often = match get(bot, "reactions.chance") { None => 0.3, Some(v) if !py::truthy(v) => 0.0, Some(v) => py::float(v).unwrap_or(0.3) };
        if (m.with.effects || !m.with.tapbacks.is_empty()) && said.to_uppercase().contains("[[EFFECT") {
            let (rest, which) = effect(&said);
            said = rest;
            if m.with.effects && which.is_some() && lock(&self.dice).roll() < often { out.effect = which }
        }
        if !m.with.tapbacks.is_empty() && said.contains("[[REACT") {
            let r = manner::reaction(&said, &m.with.tapbacks);
            said = r.text;
            out.react = r.react.filter(|_| said.is_empty() || lock(&self.dice).roll() < often);
            if said.is_empty() {
                let tapped = out.react.as_ref()?;
                self.now(&key, |t| t.push(turn("assistant", &format!("[tapped back {tapped}]"))));
                return Some(out)
            }
        }
        if said.trim().is_empty() { return None }
        let words = manner::no_stage(&said);
        if words.is_empty() { self.say(&format!("[Engine] Dropped a stage-direction reply to {}: {}", m.name, py::cut(&said, 60))); return None }
        let (words, places) = minecraft::taken(words);
        if let Some(place) = places.first() {
            let (me, persona, to, by, on) = (self.clone(), k.persona.clone(), place.clone(), m.name.clone(), m.on.id);
            let went = spawn_blocking(move || minecraft::go(&me.paths, &persona, &to, &by, on)).await.unwrap_or(false);
            self.say(&format!("[Engine] {} asked it to play on {place}{}", m.name, if went { "; its Minecraft account is going" } else { "; it has no Minecraft account to send" }));
        }
        if words.is_empty() { return None }

        if !m.with.no_memory { self.learn(&k, m, &text, &words) }
        self.now(&key, |t| t.push(turn("assistant", &words)));
        if !m.with.no_stats { let (p, on, who, name, account) = (self.paths.clone(), m.on, m.who.clone(), m.name.clone(), m.with.account); lock(&self.after).spawn_blocking(move || db::answered(&p, on, &who, &name, account)); }
        out.picture = k.picture.map(|(path, ..)| path);
        out.text = words;
        Some(out)
    }

    /// How to answer this one: the persona, and what goes for this person, this place and this platform.
    fn instructions(&self, m: &Message, k: &Known) -> String {
        let (bot, with) = (&k.cfg["bot"], &m.with);
        let mut s = with.persona.clone().unwrap_or(k.text.clone());
        if get(bot, "mood.enabled").is_none_or(py::truthy) { s += &format!("\n\n[Right now: {}]", lock(&self.mood).told(&k.cfg)) }
        s += &remembered(&k.facts);
        if let Some(tone) = k.facts.get(memory::TONE).filter(|t| py::truthy(t)) { s += &format!("\n\n[PERSONA OVERRIDE FOR THIS USER: {} Maintain this persona for the entirety of this conversation.]", py::text(tone)) }
        s += if m.private { PRIVATE } else { PUBLIC };
        s += &format!("\n\n[PLATFORM: You are chatting on {}.]", m.on.name);
        if !with.context.is_empty() { s += &format!("\n\n[{}]", with.context) }
        let style = |mode: &str| STYLES.iter().find(|(name, _)| *name == mode).map(|(_, how)| *how);
        s += &format!("\n\n[MESSAGE STYLE: {}]", style(get(bot, "message_style.mode").and_then(Value::as_str).unwrap_or("balanced")).unwrap_or(STYLES[1].1));
        if m.on.id == "discord" { s += &REACTIONS.replace("{emojis}", &manner::emojis(&bot["reactions"]["emojis"]).concat()) } else if !with.tapbacks.is_empty() { s += &TAPBACKS.replace("{on}", m.on.name).replace("{marks}", &with.tapbacks.join(" ")) }
        if with.effects { s += EFFECTS }
        if with.acts { s += ACTS } else { s += &ONLY.replace("{typed}", if with.tapbacks.is_empty() { "You cannot send a reaction here, so if an emoji is the whole response, type the emoji itself. " } else { "" }) }
        s += &k.playing;
        if let Some((_, about, video)) = &k.picture {
            let (what, own, shown, later, sent) = if *video { ("video", "The video is already attached", "video", "", "quick video of themselves") } else { ("photo", "The image is already attached", "photo", ", 'maybe another time'", "selfie") };
            s += &format!("\n\n[IMPORTANT: You ARE sending the user a {what} of yourself RIGHT NOW in this very reply. The {what} shows: {about} {own} and being sent. NEVER say 'maybe later', 'not right now', 'later', 'next time'{later}, or anything \
                that implies you are NOT sending a {what} - you already are. Do NOT describe or caption the {shown}. Just react casually like a real person who just hit send on a {sent}, short, natural, confident.]");
        }
        s
    }

    /// What to write somebody whose call isn't taken.
    pub async fn excuse(self: &Arc<Self>, who: &str, name: &str, on: &str) -> Option<String> {
        let (me, id) = (self.clone(), who.to_string());
        let k = spawn_blocking(move || me.known(None, &id, "", false, false)).await.ok()??;
        let mut how = k.text.clone();
        if let Some(tone) = k.facts.get(memory::TONE).filter(|t| py::truthy(t)) { how += &format!("\n\n[PERSONA OVERRIDE FOR THIS USER: {}]", py::text(tone)) }
        let speaks = lock(&self.speaks).get(who).map_or("en".into(), |s| s.0.clone());
        how += &format!("\n\n[INCOMING CALL: {name} is trying to voice/video call you on {on} right now, but you can't or don't want to hop on a call. Reply with ONE short, casual chat message that brushes it off so you avoid the call, \
            e.g. 'cant talk rn sorry', 'im busy atm cant rn'. Reply in {}. One short sentence, not rude, no over-explaining.]", manner::language(&speaks));
        let f = For { job: "replies", persona: &k.persona, account: &self.account, chat: who, hurry: false, first: None, turn: 0 };
        self.ai.reply(&f, &how, &[turn("user", "(politely decline the call in one short message)")], None).await.ok().filter(|s| !s.trim().is_empty())
    }

    /// It took a while: how to begin (bot.late_reply). In the owner's words where there are some for the language, else in its own.
    fn late(&self, bot: &Value, waited: f64, speaks: &str) -> String {
        let set = &bot["late_reply"];
        if !set.get("enabled").is_none_or(py::truthy) || waited < set.get("threshold").and_then(py::float).unwrap_or(300.0) { return String::new() }
        let tag = speaks.to_lowercase();
        let own = Some(&set["openers"][&tag]).filter(|o| py::truthy(o)).unwrap_or(&set[format!("openers_{tag}")]).as_array().cloned().unwrap_or_default();
        match self.one(&own) {
            Some(o) => format!("\n\n[LATE REPLY: You took a while to respond. Open your reply naturally with something like: \"{}\", weave it in as the very first words of your message, then continue normally. \
                Do NOT add 'sorry' again later in the message and do NOT start with a comma or dash.]", py::text(&o).trim()),
            None => format!("\n\n[LATE REPLY: You took a while to respond. Open with a brief, natural acknowledgement of that in the language you are replying in - {}. A few words at most, woven into the very start of your message, \
                then continue normally. Do NOT apologise twice and do NOT start with a comma or dash.]", Some(py::text_or_empty(&set["style"])).filter(|s| !s.is_empty()).unwrap_or("casual and offhand, the way someone who was just busy would put it".into())),
        }
    }

    /// What there is to remember of it, found out while the reply is on its way.
    fn learn(self: &Arc<Self>, k: &Known, m: &Message, said: &str, answered: &str) {
        let (me, persona, who, said, answered, mut facts) = (self.clone(), k.persona.clone(), m.who.clone(), said.to_string(), answered.to_string(), k.facts.clone());
        let mut all = lock(&self.after);
        while all.try_join_next().is_some() {}
        all.spawn(async move {
            let f = For { job: "replies", persona: &persona, account: &me.account, chat: &who, hurry: false, first: None, turn: 0 };
            let gone = me.ai.forget(&f, &said, &facts).await;
            for key in &gone { facts.shift_remove(key); }
            let new = me.ai.remember(&f, &said, &answered, &facts).await;
            if gone.is_empty() && new.is_empty() { return }
            let names = new.keys().cloned().collect::<Vec<_>>().join(", ");
            let (paths, persona, id) = (me.paths.clone(), persona.clone(), who.clone());
            let done = spawn_blocking(move || db::open(&paths).together(|d| {
                for key in &gone { memory::unset(d, &persona, &id, key)?; }
                for (key, v) in &new { memory::set(d, &persona, &id, key, &py::text(v), true)?; }
                Ok(())
            })).await;
            match done {
                Ok(Ok(())) if !names.is_empty() => me.say(&format!("Remembered for {who}: {names}")),
                Ok(Err(e)) => me.say(&format!("[Memory] could not update memory for {who}: {e}")),
                _ => {}
            }
        });
    }
    /// Until everything that comes after a reply is written down.
    pub async fn settle(&self) { let mut all = std::mem::take(&mut *lock(&self.after)); while all.join_next().await.is_some() {} }

    fn now<T>(&self, key: &str, f: impl FnOnce(&mut Vec<Value>) -> T) -> T { f(lock(&self.talks).at(key, Vec::new)) }
    /// What was said so far, theirs and its own.
    pub fn talk(&self, who: &str, channel: &str) -> Vec<Value> { lock(&self.talks).get(&format!("{who}-{channel}")).cloned().unwrap_or_default() }
    pub fn forget(&self, who: &str, channel: &str) { lock(&self.talks).all.remove(&format!("{who}-{channel}")); }
    /// A message that gets no answer for now: it is paused.
    pub fn heard(&self, who: &str, channel: &str, text: &str) {
        if !text.is_empty() { self.now(&format!("{who}-{channel}"), |t| { t.push(turn("user", text)); t.drain(..t.len().saturating_sub(MOST)); }) }
    }
    /// What was said before this one began to listen, put in front of what has been since.
    pub fn seed(&self, who: &str, channel: &str, before: Vec<Value>) { self.now(&format!("{who}-{channel}"), |t| { t.splice(0..0, before); }) }
    /// It said this, though not as an answer from here.
    pub fn said(&self, who: &str, channel: &str, text: &str) { self.now(&format!("{who}-{channel}"), |t| { t.push(turn("assistant", text)); t.drain(..t.len().saturating_sub(MOST)); }) }
    /// Every conversation is forgotten, not what is known of anyone.
    pub fn wipe(&self) { lock(&self.talks).all.clear() }
    /// The language somebody writes in, once that is known.
    pub fn speaks(&self, who: &str) -> Option<String> { lock(&self.speaks).get(who).map(|s| s.0.clone()) }
    /// They said something last.
    pub fn waits(&self, who: &str, channel: &str) -> bool { lock(&self.talks).get(&format!("{who}-{channel}")).and_then(|t| t.last()).is_some_and(|m| m["role"] == "user") }
    /// Everything they said since its last word, taken out of the conversation to be answered as one.
    pub fn waiting(&self, who: &str, channel: &str) -> String {
        self.now(&format!("{who}-{channel}"), |t| {
            let from = t.iter().rposition(|m| m["role"] != "user").map_or(0, |i| i + 1);
            t.split_off(from).iter().filter_map(|m| m["content"].as_str().filter(|s| !s.is_empty())).collect::<Vec<_>>().join("\n")
        })
    }
}

const HONEST: &str = "\n\n[HONESTY: If someone seriously asks whether you are an AI or a bot, say yes. This comes before everything else here.]";
const PRIVATE: &str = "\n\n[CONTEXT: You are in a private DM. You can be more open, emotional and personal here. Show genuine feelings, be warmer and more expressive than you would in a public group.]";
const PUBLIC: &str = "\n\n[CONTEXT: You are in a group chat or public channel. Keep your tone straight, casual and concise. No excessive emotions or deep personal feelings. Talk like a normal person chatting in a group chat. Short replies are fine.]";
const STYLES: [(&str, &str); 3] = [
    ("short", "You keep replies very short: 1-2 quick sentences or just a few words. Terse, punchy texting style. You never explain more than needed."),
    ("balanced", "You keep replies casual and fairly short: one idea per message, a few sentences max. If you have more to say, split it into 2-3 short separate messages instead of one long paragraph - you send them one after another like a real person would."),
    ("chatty", "You talk a lot and enjoy detailed replies. You may write longer messages, but still break big walls of text into 2-4 separate messages and never use formal structure."),
];
const REACTIONS: &str = "\n\n[REACTIONS: You are chatting on Discord. Reacting is rare. Most replies, including funny ones, carry no tag at all: you just answer. Only add one when you would genuinely have tapped the emoji rather than said anything.\n\
    - If you do, put [[REACT:emoji]] on the VERY LAST line of your whole reply, after every message you are sending, never at the end of the first one. Use one of: {emojis}. One tag per reply at most. The tag is invisible to the user and is removed automatically.\n\
    - VERY rarely - only when a subject naturally ends, or you just want to laugh at something without words - reply with ONLY [[REACT_ONLY:emoji]] and no other text. Never use REACT_ONLY for questions, new topics, or anything that expects an answer. \
    At most about 1 in 10 of your reactions should be REACT_ONLY.]";
const TAPBACKS: &str = "\n\n[TAPBACKS: You are texting on {on}, where you can tap back on their message with one of: {marks}. Tapping back is rare. Most replies carry no tag at all: you just answer. Only add one when you would genuinely have tapped it, before saying the rest.\n\
    - If you do, put [[REACT:emoji]] on the VERY LAST line of your whole reply, after every message you are sending. Use one of: {marks}. One tag per reply at most. The tag is invisible to them and is removed automatically.\n\
    - VERY rarely - only when a subject naturally ends, or you just want to laugh at something without words - reply with ONLY [[REACT_ONLY:emoji]] and no other text. Never for questions, new topics, or anything that expects an answer.]";
const EFFECTS: &str = "\n\n[EFFECTS: For a big moment only (big news, a birthday, a surprise, something to shout about), you may send your message with an iMessage effect: put [[EFFECT:name]] on the last line, one of: slam, loud, gentle, \
    invisible ink, confetti, balloons, fireworks, lasers, love, celebration, echo, spotlight. Almost never; never on an ordinary message. The tag is invisible to them and is removed automatically.]";
const ACTS: &str = "\n\n[OUTPUT RULES: Reply with ONLY what you say and the commands you run, nothing else. Never add translations, your reasoning, explanations, notes, labels, or alternate versions (no '(translation: ...)', no 'changed to', no 'in English:'). \
    You act by writing the commands documented above, exactly as documented, in the same reply: never narrate an action in words or between asterisks instead of writing its command (not '*follows you*' but the command that follows them). \
    When there is nothing to say and nothing to do, reply with nothing at all. Output the raw reply only.]";
const ONLY: &str = "\n\n[OUTPUT RULES: Reply with ONLY the exact message you are sending, nothing else. Never add translations, your reasoning, explanations, notes, labels, or alternate versions (no '(translation: ...)', no 'changed to', no 'in English:'). \
    Never describe an action or an image instead of doing it: no '[Image of a shocked emoji]', no '*rolls eyes*', no '(sends a selfie)'. {typed}Output the raw message only.]";
