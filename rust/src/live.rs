//! What the persona says on a TikTok LIVE, and whether it says anything (app/utils/livecohost.py). On its own it is the co-host: one
//! short line at a time, in the chat and out loud. On somebody else's it is one of those who watch. A real LIVE (bridge/live.rs) and
//! the one to practise on in Settings go by the same rules.
use crate::{accounts::platform, ai::For, clock, config::get, dice::Dice, engine::{Engine, Message, With}, gallery::lock, manner::touched_up, py};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock, Mutex};

/// The settings (tiktok.live), as they come. What a number may be, and what there is to choose from.
static DEFAULTS: LazyLock<Value> = LazyLock::new(|| json!({
    "enabled": false, "chat": true, "voice": true, "per_minute": 4, "reply_delay": 2, "max_words": 15, "use_names": true, "language": "viewer",
    "answer_comments": true, "answer_mode": "all", "thank_gifts": true, "gift_min_coins": 1, "welcome_follows": true, "greet_joins": false, "thank_shares": true, "thank_likes": false,
    "viewer_cooldown": 30, "max_per_viewer": 10, "skip_emoji_only": true, "blocked_words": [], "ignore_viewers": [],
    "tone": "persona", "topic": "", "emoji": true, "read_comment": false, "fill_silence": false, "silence_seconds": 60,
    "overlay_seconds": 8, "overlay_position": "bottom", "overlay_comment": true, "overlay_size": "medium", "overlay_theme": "dark",
}));
const RANGES: [(&str, i64, i64); 8] = [("per_minute", 1, 30), ("reply_delay", 0, 30), ("max_words", 4, 40), ("gift_min_coins", 1, 10000), ("viewer_cooldown", 0, 600), ("max_per_viewer", 1, 50), ("silence_seconds", 15, 600), ("overlay_seconds", 3, 30)];
const CHOICES: [(&str, &[&str]); 6] = [("language", &["viewer", "persona"]), ("answer_mode", &["all", "questions", "named"]), ("tone", &["persona", "hype", "chill", "funny", "sweet"]),
    ("overlay_position", &["bottom", "middle", "top"]), ("overlay_size", &["small", "medium", "large"]), ("overlay_theme", &["dark", "light", "tiktok"])];

/// What the commoner gifts cost, in coins. One that isn't here counts as the cheapest.
const GIFTS: &[(&str, i64)] = &[("rose", 1), ("tiktok", 1), ("gg", 1), ("ice cream cone", 1), ("heart me", 1), ("thumbs up", 1), ("heart", 1), ("cake slice", 1), ("glow stick", 1), ("love you", 1), ("finger heart", 5), ("rosa", 10), ("friendship necklace", 10),
    ("perfume", 20), ("doughnut", 30), ("paper crane", 99), ("cap", 99), ("hand hearts", 100), ("hand heart", 100), ("confetti", 100), ("corgi", 299), ("money gun", 500), ("swan", 699), ("train", 899), ("galaxy", 1000), ("fireworks", 1088), ("whale diving", 2150),
    ("motorcycle", 2988), ("private jet", 4888), ("drama queen", 5000), ("unicorn fantasy", 5000), ("rocket", 20000), ("lion", 29999), ("universe", 34999), ("tiktok universe", 44999)];

/// What a question begins with.
const ASKS: &[&str] = &["what", "why", "how", "where", "when", "who", "whose", "which", "can", "could", "do", "does", "did", "are", "is", "was", "will", "would", "should", "have", "has", "qui", "quoi", "pourquoi", "comment", "où", "ou", "quand", "quel", "quelle",
    "quels", "quelles", "est-ce", "tu peux", "vous pouvez"];

/// What a name can begin with that nobody is called by: The Rock isn't meant by "the".
const NOT_NAMES: [&str; 12] = ["the", "and", "you", "its", "her", "his", "not", "mrs", "miss", "official", "real", "just"];

fn word(c: char) -> bool { c.is_alphanumeric() || c == '_' }
fn cut(s: &str, n: usize) -> String { py::cut(s, n).into() }

/// The settings, all of them there and what they should be, whatever was written.
pub fn settings(raw: &Value) -> Value {
    let mut all = DEFAULTS.clone();
    for (key, v) in all.as_object_mut().expect("a table") {
        let new = &raw[&**key];
        if new.is_null() { continue }
        let to = match v {
            Value::Bool(_) => py::truthy(new).into(),
            Value::Number(_) => { let Some(n) = py::int(new) else { continue }; let (_, least, most) = RANGES.iter().find(|r| r.0 == key).expect("a range"); n.clamp(*least, *most).into() }
            Value::Array(_) => entries(new).iter().map(|w| py::one_spaced(w)).filter(|w| !w.is_empty()).map(|w| cut(&w, 60)).take(200).collect::<Vec<_>>().into(),
            _ => match CHOICES.iter().find(|c| c.0 == key) {
                Some((_, all)) => { let new = py::text(new); if !all.contains(&&*new) { continue } new.into() }
                None => cut(&py::one_spaced(&py::text(new)), 200).into(),
            }
        };
        *v = to;
    }
    all
}
/// A list, or what is written with commas between.
fn entries(v: &Value) -> Vec<String> { match v { Value::Array(a) => a.iter().map(py::text).collect(), v => py::text_or_empty(v).split([',', '\n']).map(String::from).collect() } }
/// The settings of an account's persona.
pub fn of(cfg: &Value) -> Value { settings(get(cfg, "tiktok.live").unwrap_or(&Value::Null)) }

fn on(live: &Value, key: &str) -> bool { live[key] == true }
fn n(live: &Value, key: &str) -> i64 { live[key].as_i64().unwrap_or(0) }

/// What a gift is worth: "Rose x5" is 5 coins, "sent a Galaxy" 1000.
pub fn worth(gift: &str) -> i64 {
    let low = gift.trim().to_lowercase();
    let mut what = &*low;
    for sent in ["sent", "a envoyé"] {
        let Some(rest) = what.strip_prefix(sent).filter(|r| r.starts_with(char::is_whitespace)) else { continue };
        what = rest.trim_start();
        if let Some(rest) = ["an", "a", "une", "un"].iter().find_map(|a| what.strip_prefix(a).filter(|r| r.starts_with(char::is_whitespace))) { what = rest.trim_start() }
        break
    }
    let digits = what.len() - what.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (name, many) = match what[..what.len() - digits].trim_end().strip_suffix(['x', '×']) { Some(name) if (1..=5).contains(&digits) => (name, what[what.len() - digits..].parse().unwrap_or(1)), _ => (what, 1) };
    let name = name.trim();
    GIFTS.iter().find(|g| g.0 == name).map_or(1, |g| g.1) * many.max(1)
}

pub fn is_question(text: &str) -> bool {
    let low = text.trim().to_lowercase();
    low.contains('?') || ASKS.iter().any(|a| low.strip_prefix(a).is_some_and(|r| !r.starts_with(word)))
}

/// Whether it is called by one of its names, or by the first word of one.
pub fn is_named(text: &str, names: &[String]) -> bool {
    let low = text.to_lowercase();
    names.iter().any(|name| {
        let name = name.trim().to_lowercase();
        let name = name.trim_start_matches('@');
        let first = name.split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-')).next().unwrap_or("");
        [name, first].iter().any(|call| call.chars().count() >= 3 && !NOT_NAMES.contains(call)
            && low.match_indices(call).any(|(at, _)| !low[..at].chars().next_back().is_some_and(|c| word(c) || c == '.') && !low[at + call.len()..].starts_with(word)))
    })
}

/// Why this isn't answered, in a few words. None: it is, if the pace allows it. `names`: what the persona is called.
pub fn passed_over(kind: &str, text: &str, live: &Value, who: [&str; 2], names: &[String]) -> Option<&'static str> {
    let listed = |key: &str| entries(&live[key]).iter().map(|w| w.trim().trim_start_matches('@').to_lowercase()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    if happened(kind, "", "").is_none() { return Some("Nothing to answer") }
    let who = [who[0].trim().to_lowercase(), who[1].trim().to_lowercase().trim_start_matches('@').to_string()];
    if kind != "quiet" && listed("ignore_viewers").iter().any(|w| who.contains(w)) { return Some("They are on the never-answer list") }
    let off = |key: &str, why| if on(live, key) { None } else { Some(why) };
    match kind {
        "comment" => {
            let t = text.trim();
            if t.is_empty() { return Some("Nothing to answer") }
            if let Some(why) = off("answer_comments", "Answering comments is off") { return Some(why) }
            if on(live, "skip_emoji_only") && !t.contains(char::is_alphabetic) { return Some("Only emoji") }
            let low = t.to_lowercase();
            if listed("blocked_words").iter().any(|w| low.contains(w)) { return Some("It has a word on the list") }
            match live["answer_mode"].as_str() {
                Some("questions") if !is_question(t) && !is_named(t, names) => Some("Not a question"),
                Some("named") if !is_named(t, names) => Some("It was not named"),
                _ => None,
            }
        }
        "gift" => off("thank_gifts", "Thanking gifts is off").or_else(|| (worth(text) < n(live, "gift_min_coins").max(1)).then_some("A smaller gift than it thanks")),
        "follow" => off("welcome_follows", "Welcoming followers is off"),
        "join" => off("greet_joins", "Greeting people who join is off"),
        "share" => off("thank_shares", "Thanking shares is off"),
        "like" => off("thank_likes", "Thanking hearts is off"),
        _ => off("fill_silence", "Talking when it is quiet is off"),
    }
}

/// Keeps one LIVE within its settings: one line at a time, so many a minute, and nobody too soon or too often.
#[derive(Default)]
pub struct Pace { said: Vec<f64>, to: IndexMap<String, Vec<f64>>, pub busy: bool }

impl Pace {
    pub fn why_not(&mut self, live: &Value, who: &str) -> Option<String> {
        let now = clock::now();
        self.said.retain(|t| now - t < 60.0);
        if self.busy { return Some("Still answering someone".into()) }
        if self.said.len() as i64 >= n(live, "per_minute") { return Some(format!("Already {} this minute", n(live, "per_minute"))) }
        let times = self.to.get(who).filter(|_| !who.is_empty())?;
        if times.last().is_some_and(|t| now - t < n(live, "viewer_cooldown") as f64) { return Some("Answered them a moment ago".into()) }
        (times.len() as i64 >= n(live, "max_per_viewer")).then(|| "Answered them enough this LIVE".into())
    }
    pub fn note(&mut self, who: &str) {
        self.said.push(clock::now());
        if who.is_empty() { return }
        let times = self.to.entry(who.into()).or_default();
        times.push(clock::now());
        times.drain(..times.len().saturating_sub(50));
        while self.to.len() > 2000 { self.to.shift_remove_index(0); }
    }
}

/// What happened, for the model. None: nothing it answers.
fn happened(kind: &str, name: &str, text: &str) -> Option<String> {
    Some(match kind {
        "comment" => format!("{name} said in the chat: \"{text}\". Answer them."),
        "gift" => format!("{name} just sent a gift ({text}). Thank them, warmly and briefly."),
        "follow" => format!("{name} just followed you. Welcome them."),
        "join" => format!("{name} just joined the LIVE. Greet them."),
        "share" => format!("{name} shared the LIVE. Thank them."),
        "like" => format!("{name} has been tapping hearts on your LIVE. Thank them, briefly."),
        "quiet" => "The chat has gone quiet for a while. Say one short line to everyone watching to keep it going: a question for them, or what you are up to right now.".into(),
        _ => return None,
    })
}

/// How to say it: live, out loud, to everyone who watches.
pub fn context(kind: &str, name: &str, text: &str, live: &Value) -> String {
    let mut out = format!("LIVE: you are live on TikTok right now, co-hosting your own stream, and what you say is read out loud to everyone watching and shown in the chat. {}", happened(kind, name, text).or_else(|| happened("comment", name, text)).unwrap_or_default());
    if let Some(topic) = live["topic"].as_str().filter(|t| !t.is_empty()) { out += &format!(" This LIVE is about: {topic}. Keep to it when it fits.") }
    out += match live["tone"].as_str().unwrap_or("") {
        "hype" => " Bring big hype energy: excited, loud and fun, like a streamer on a roll.",
        "chill" => " Keep it calm and laid back, easygoing, never loud.",
        "funny" => " Be playful and joke around; a quick bit of humour in every line.",
        "sweet" => " Be warm and sweet, a little bit soft with everyone.",
        _ => "",
    };
    out += &format!(" One short spoken line, under {} words", n(live, "max_words"));
    out += if kind == "quiet" { "." } else if on(live, "use_names") { ", naming them." } else { ". Do not say their name." };
    out + if on(live, "emoji") { " No emoji-only answers." } else { " No emoji at all." }
}

/// Who somebody watching is to the engine: the same person each time.
pub fn viewer(name: &str, handle: &str) -> String {
    if !handle.is_empty() { return format!("tt_{}", handle.trim().trim_start_matches('@').to_lowercase().chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '-' }).collect::<String>()) }
    format!("live_{}", name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).take(30).collect::<String>())
}

/// Whoever is on a LIVE: the engine that speaks, as which account, and with what settings.
/// `by`: the persona it is, when that isn't the account's.
pub struct Cohost<'a> { pub engine: &'a Arc<Engine>, pub cfg: &'a Value, pub dice: &'a Mutex<Dice>, pub account: Option<i64>, pub by: Option<&'a str> }

impl Cohost<'_> {
    /// Its line to somebody who watches, or to all of them when it is `quiet`. "" when the model said nothing.
    pub async fn says(&self, live: &Value, [kind, name, text]: [&str; 3], who: &str) -> Result<String, String> {
        let language = if live["language"] == "persona" { get(self.cfg, "bot.default_language").filter(|l| py::truthy(l)).map_or("en".into(), py::text) } else { String::new() };
        let with = With { context: context(kind, name, text, live), language, ..With::default() };
        self.line([who, if name.is_empty() { "everyone" } else { name }, "live", if text.is_empty() { kind } else { text }], with, n(live, "max_words") as usize).await
    }

    /// Its line in somebody else's.
    pub async fn says_there(&self, host: &str, [kind, name, text]: [&str; 3], chat: &[String]) -> Result<String, String> {
        let (visit, nothing) = (format!("visit_{host}"), format!("(@{host}'s LIVE)"));
        let with = With { context: context_there(host, kind, name, text, chat), ..With::default() };
        self.line([&visit, if name.is_empty() { host } else { name }, &visit, if text.is_empty() { &nothing } else { text }], with, 0).await
    }

    /// Written now or not at all, remembered nowhere, and without looking anything up. The first line of it, and short.
    async fn line(&self, [who, name, channel, text]: [&str; 4], with: With, most: usize) -> Result<String, String> {
        let with = With { account: self.account, by: self.by.map(String::from), no_pictures: true, no_stats: true, no_memory: true, no_web: true, hurry: true, ..with };
        let m = Message { on: platform("tiktok").expect("a platform"), who: who.into(), name: name.into(), channel: channel.into(), text: text.into(), picture: None, private: false, waited: 0.0, with };
        let Some(reply) = self.engine.reply(&m).await? else { return Ok(String::new()) };
        let said = touched_up(&reply.text, get(self.cfg, "bot.typo_chance").and_then(py::float).unwrap_or(0.03), &mut lock(self.dice));
        let said = cut(said.trim().split('\n').next().unwrap_or(""), 150).trim().to_string();
        let words: Vec<&str> = said.split_whitespace().collect();
        if most == 0 || words.len() <= most + 6 { return Ok(said) }
        Ok(format!("{}...", words[..most + 6].join(" ").trim_end_matches([',', ';', ':'])))
    }

    /// The line out loud, as WAVs, after what is read out first. Nothing when there is no voice.
    pub async fn aloud(&self, f: &For<'_>, line: &str, first: Option<String>) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        for what in first.iter().map(|f| &**f).chain([line]) { all.extend(self.engine.ai.note(f, what).await.unwrap_or_default()) }
        all
    }
}

/// What is read out before the answer: the comment, when that is wanted.
pub fn read_first(kind: &str, name: &str, text: &str, live: &Value) -> Option<String> { (kind == "comment" && on(live, "read_comment") && !text.trim().is_empty()).then(|| format!("{name} says: {}", py::cut(text.trim(), 150))) }

/// How the page for OBS shows its answers.
pub fn overlay(live: &Value) -> Value { json!({ "seconds": live["overlay_seconds"], "position": live["overlay_position"], "comment": live["overlay_comment"], "size": live["overlay_size"], "theme": live["overlay_theme"] }) }

/// How to write in somebody else's: "arrive" (its hello), "named" (they talk to it), or something of its own.
pub fn context_there(host: &str, kind: &str, name: &str, text: &str, chat: &[String]) -> String {
    let mut out = format!("LIVE: you are watching @{host}'s TikTok LIVE as a viewer, and what you type goes in its public chat, where the streamer and everyone watching read it. ");
    let chat: Vec<&str> = chat.iter().map(|l| &**l).filter(|l| !l.trim().is_empty()).collect();
    if !chat.is_empty() { out += &format!("The chat just now: {}. ", chat[chat.len().saturating_sub(6)..].join(" | ")) }
    out += &match kind {
        "arrive" => format!("You just came into @{host}'s LIVE. Say a short hello in the chat, as viewers do when they arrive."),
        "named" => format!("{name} said to you in the chat: \"{text}\". Answer them."),
        _ => format!("{name} said in the chat: \"{text}\". Add one short line to the chat, about the stream or what is said."),
    };
    out + " One short chat line, under 12 words, casual, no hashtags. You are a viewer, never the streamer."
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn its_settings() {
        let s = settings(&json!({ "enabled": 1, "per_minute": "99", "max_words": 7.9, "reply_delay": "soon", "tone": "hype", "language": "fr", "topic": " a  b ", "blocked_words": "Spam,  bad\n word ,", "ignore_viewers": ["@Kim ", 5, ""], "chat": null }));
        assert_eq!(["enabled", "per_minute", "max_words", "reply_delay", "tone", "language", "topic", "blocked_words", "ignore_viewers", "chat"].map(|k| s[k].clone()),
            [json!(true), json!(30), json!(7), json!(2), json!("hype"), json!("viewer"), json!("a b"), json!(["Spam", "bad", "word"]), json!(["@Kim", "5"]), json!(true)]);
        assert_eq!(settings(&Value::Null), *DEFAULTS);
    }
    #[test]
    fn what_a_gift_is_worth() {
        for (gift, coins) in [("Rose x5", 5), ("Galaxy", 1000), ("sent a Rosa ×3", 30), ("a envoyé une Galaxy", 1000), ("sent Hand Hearts x 2", 200), ("Fox x3", 3), ("Rose x0", 1), ("tax 12", 12), ("", 1)] { assert_eq!(worth(gift), coins, "{gift}") }
    }
    #[test]
    fn what_is_answered() {
        for (t, q) in [("where are you from", true), ("whats up", false), ("what's up", true), ("où es-tu", true), ("oui", false), ("nice?", true), ("tu peux chanter", true)] { assert_eq!(is_question(t), q, "{t}") }
        let names = ["zoe.r".to_string(), "@The Rock".into()];
        for (t, named) in [("hey Zoe!", true), ("zoey hi", false), ("x.zoe", false), ("@zoe.r hi", true), ("the end", false), ("i love the rock", true)] { assert_eq!(is_named(t, &names), named, "{t}") }
        let live = settings(&json!({ "answer_mode": "named", "ignore_viewers": ["kim"], "blocked_words": ["spam"], "gift_min_coins": 10 }));
        let why = |kind, text, who| passed_over(kind, text, &live, who, &names);
        assert_eq!(why("comment", "hi zoe", ["Sam", ""]), None);
        assert_eq!([why("comment", "hi", ["Sam", ""]), why("comment", "zoe SPAM", ["", ""]), why("comment", "❤️ 1", ["", ""]), why("comment", "zoe", ["", "@Kim"]), why("gift", "Rose x9", ["", ""]), why("join", "", ["", ""]), why("quiet", "", ["Kim", ""]), why("dance", "", ["", ""])].map(Option::unwrap),
            ["It was not named", "It has a word on the list", "Only emoji", "They are on the never-answer list", "A smaller gift than it thanks", "Greeting people who join is off", "Talking when it is quiet is off", "Nothing to answer"]);
        assert_eq!(why("gift", "Rosa", ["", ""]), None);
    }
    #[test]
    fn how_often() {
        let (live, mut pace) = (settings(&json!({ "per_minute": 3, "max_per_viewer": 1, "viewer_cooldown": 0 })), Pace::default());
        assert_eq!(pace.why_not(&live, "a"), None);
        pace.note("a");
        assert_eq!((pace.why_not(&live, "a").unwrap(), pace.why_not(&live, "b"), pace.why_not(&live, "")), ("Answered them enough this LIVE".into(), None, None));
        assert_eq!(pace.why_not(&settings(&Value::Null), "a").unwrap(), "Answered them a moment ago");
        pace.note(""); pace.note("b");
        assert_eq!(pace.why_not(&live, "c").unwrap(), "Already 3 this minute");
        pace.busy = true;
        assert_eq!(pace.why_not(&live, "c").unwrap(), "Still answering someone");
    }
    #[test]
    fn who_watches() { assert_eq!((viewer("Sam ❤️ B.", ""), viewer("x", " @Sam.R ")), ("live_samb".into(), "tt_sam-r".into())) }
}
