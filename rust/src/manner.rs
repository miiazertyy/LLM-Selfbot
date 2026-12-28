//! How it writes, so that it reads like someone texting: how fast it types, when it stops to think, what it taps on a message,
//! a slip now and then, a long answer in a few messages. The numbers are Settings', AI behaviour.
use crate::{config::get, dice::Dice, py};
use icu_normalizer::DecomposingNormalizerBorrowed;
use serde_json::Value;
use std::sync::LazyLock;

pub static TABLES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("manner.json")).expect("manner.json"));
/// Letters without what is on them: "tete" and "tête" are the same to look for.
pub fn folded(text: &str) -> String { if text.is_ascii() { text.into() } else { DecomposingNormalizerBorrowed::new_nfd().normalize(text).chars().filter(|c| !matches!(c, '\u{300}'..='\u{36f}')).collect() } }
/// The ones a persona comes with.
fn usual() -> Vec<String> { TABLES["emoji"].as_array().into_iter().flatten().map(py::text).collect() }

/// bot.typing, each number kept to something a person could do.
pub struct Typing { wpm: (f64, f64), most: f64, think: (f64, f64), pauses: f64 }

impl Typing {
    pub fn of(cfg: &Value) -> Self {
        let set = get(cfg, "bot.typing").unwrap_or(&Value::Null);
        let n = |key: &str, or: f64, low: f64, high: f64| set.get(key).and_then(py::float).unwrap_or(or).min(high).max(low);
        let pair = |a: f64, b: f64| (a.min(b), a.max(b));
        Typing { wpm: pair(n("wpm_min", 30.0, 5.0, 300.0), n("wpm_max", 72.0, 5.0, 300.0)), most: n("max_seconds", 45.0, 1.0, 600.0),
            think: pair(n("think_min", 2.0, 0.0, 120.0), n("think_max", 8.0, 0.0, 120.0)), pauses: n("pause_chance", 0.35, 0.0, 1.0) }
    }
    /// Letters a second, for one message. A word is five of them. A quick answer goes faster.
    fn speed(&self, fast: bool, dice: &mut Dice) -> f64 {
        let (low, high) = (self.wpm.0 * 5.0 / 60.0, self.wpm.1 * 5.0 / 60.0);
        if fast { dice.between(low * 1.6, high * (8.0 / 6.0)) } else { dice.between(low, high) }
    }
    /// How long it takes to write this, up to what anyone would spend on one message.
    pub fn takes(&self, text: &str, fast: bool, dice: &mut Dice) -> f64 { (text.chars().count() as f64 / self.speed(fast, dice)).min(self.most) }
    /// From having read a message to starting on the answer.
    pub fn think(&self, dice: &mut Dice) -> f64 { dice.between(self.think.0, self.think.1) }
    /// Nobody types a long message in one go: (typing, then not) in seconds, all of it with "typing" showing.
    pub fn bursts(&self, all: f64, fast: bool, dice: &mut Dice) -> Vec<(f64, f64)> {
        let (longest, pauses) = if fast { (5.0, self.pauses * (0.20 / 0.35)) } else { (6.0, self.pauses) };
        let (mut left, mut out) = (all, vec![]);
        while left > 0.01 {
            let burst = dice.between(2.0, longest).min(left);
            left -= burst;
            out.push((burst, if left > 2.5 && dice.roll() < pauses { dice.between(1.2, 3.5) } else { 0.0 }));
        }
        out
    }
}

/// How long to wait for the rest of what they are writing: one of the settings' waits, the heavier the likelier. One with a "to"
/// is anything from its time up to that.
pub fn wait(of: &Value, dice: &mut Dice) -> f64 {
    let rows: Vec<&Value> = of.as_array().into_iter().flatten().filter(|r| r.get("time").is_some_and(|t| !t.is_null())).collect();
    let weights: Vec<f64> = rows.iter().map(|r| py::float(&r["weight"]).unwrap_or(0.0).max(0.0)).collect();
    let all: f64 = weights.iter().sum();
    let one = if all > 0.0 {
        let (mark, mut sum) = (dice.roll() * all, 0.0);
        weights.iter().position(|w| { sum += w; mark < sum }).and_then(|i| rows.get(i)).or(rows.last())
    } else { dice.one(&rows) };
    let Some(one) = one else { return 0.0 };
    let from = py::float(&one["time"]).unwrap_or(0.0);
    match one["to"].as_f64() { Some(to) if to > from => dice.between(from, to).round_ties_even(), _ => from }
}

/// The emojis a persona may react with, from whatever is in the settings: a list, or one line of them. None that can be used is
/// the ones it comes with, as reacting has a switch of its own.
pub fn emojis(set: &Value) -> Vec<String> {
    let all: Vec<String> = match set {
        Value::String(s) => s.replace(',', " ").split_whitespace().map(String::from).collect(),
        Value::Array(all) => all.iter().map(|e| py::text(e).trim().to_string()).collect(),
        _ => vec![],
    };
    let mut out: Vec<String> = vec![];
    // A pasted sentence is no emoji, and Discord turns it down each time.
    for e in all { if !e.is_empty() && e.chars().count() <= 8 && !out.contains(&e) && out.len() < 40 { out.push(e) } }
    if out.is_empty() { usual() } else { out }
}

/// Of a reply: the words, the emoji to tap, and whether that is all there is to it.
#[derive(Debug, PartialEq)]
pub struct Reply { pub text: String, pub react: Option<String>, pub only: bool }

/// Takes every [[REACT:emoji]] and [[REACT_ONLY:emoji]] out of a reply, wherever it is and however it was closed: one must never be
/// sent as words. The first with an emoji of its own is the one it taps.
pub fn reaction(text: &str, allowed: &[String]) -> Reply {
    let (mut react, mut only) = (None, false);
    if !text.contains(TAG) { return Reply { text: text.into(), react, only } }
    let usual = if allowed.is_empty() { usual() } else { vec![] };
    let allowed = if allowed.is_empty() { &usual[..] } else { allowed };
    let (mut kept, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(i) = rest.find(TAG) {
        let (alone, inside) = tag(&rest[i..]);
        let said = inside.strip_prefix(':').and_then(|s| Some((s, s.find([']', '\n'])?))).filter(|(s, end)| s[*end..].starts_with(']') && (1..=40).contains(&s[..*end].chars().count()));
        let Some((s, end)) = said else { kept += &rest[..i + 1]; rest = &rest[i + 1..]; continue };
        if react.is_none() && allowed.iter().any(|e| *e == s[..end].trim()) { (react, only) = (Some(s[..end].trim().into()), alone) }
        kept += &rest[..i];
        rest = s[end + 1..].strip_prefix(']').unwrap_or(&s[end + 1..]);
    }
    kept += rest;
    // One that was cut off at the very end: "[[REACT:" and nothing more once went out like that.
    let line = kept.strip_suffix('\n').unwrap_or(&kept);
    let cut = line.match_indices(TAG).map(|(i, _)| i).find(|i| { let (_, s) = tag(&line[*i..]); let s = s.strip_prefix(':').unwrap_or(s); !s.contains([']', '\n']) && s.chars().count() <= 40 });
    if let Some(i) = cut {
        let last = line[i..].split_once(':').map_or("", |(_, e)| e.trim());
        if react.is_none() && allowed.iter().any(|e| e == last) { (react, only) = (Some(last.into()), line[i..].to_uppercase().contains("REACT_ONLY")) }
        kept.replace_range(i..line.len(), "");
    }
    Reply { text: closed_up(&kept), react, only }
}
const TAG: &str = "[[REACT";
fn tag(s: &str) -> (bool, &str) { let s = &s[TAG.len()..]; s.strip_prefix("_ONLY").map_or((false, s), |s| (true, s)) }

/// Without the hole a tag leaves: two spaces, or a space at the end of a line.
pub fn closed_up(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.split_inclusive('\n') {
        let (said, end) = line.strip_suffix('\n').map_or((line, ""), |l| (l, "\n"));
        let mut gap = String::new();
        for c in said.chars() {
            if matches!(c, ' ' | '\t') { gap.push(c); continue }
            if gap.len() > 1 { out.push(' ') } else { out += &gap }
            gap.clear();
            out.push(c);
        }
        out += end;
    }
    out.trim().into()
}

/// A word that could have a slip in it: no number, link or name of someone.
fn plain(w: &str) -> bool { (4..=30).contains(&w.chars().count()) && !w.chars().any(|c| c.is_numeric() || matches!(c, ':' | '/' | '@' | '_')) }
fn swapped(w: &str, at: usize) -> String { let mut c: Vec<char> = w.chars().collect(); c.swap(at, at + 1); c.into_iter().collect() }

/// What someone changes right after sending: a full stop off, two letters turned round, a capital made small.
pub fn slip_fixed(text: &str, dice: &mut Dice) -> String {
    if text.chars().count() < 6 { return text.into() }
    let what = dice.whole(0, 2);
    if what == 0 && text.trim_end().ends_with('.') { return text.trim_end().trim_end_matches('.').into() }
    let mut words: Vec<String> = text.split_whitespace().map(String::from).collect();
    let at = |ok: &dyn Fn(&str) -> bool| words.iter().enumerate().filter(|(_, w)| plain(w) && ok(w)).map(|(i, _)| i).collect::<Vec<_>>();
    let (big, all) = (at(&|w| w.starts_with(char::is_uppercase)), at(&|_| true));
    if what == 2 && let Some(&i) = dice.one(&big) {
        let mut c = words[i].chars();
        words[i] = c.next().into_iter().flat_map(char::to_lowercase).chain(c).collect();
        return words.join(" ")
    }
    let Some(&i) = dice.one(&all) else { return text.into() };
    words[i] = swapped(&words[i], dice.whole(1, words[i].chars().count() - 2));
    words.join(" ")
}

/// Now and then one word typed wrong: two letters turned round, one twice, or one missing. The lines stay as they are.
pub fn typo(text: &str, chance: f64, dice: &mut Dice) -> String {
    if text.chars().count() < 5 || dice.roll() > chance { return text.into() }
    let what = dice.whole(0, 2);
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(word) = dice.one(&words) else { return text.into() };
    let n = word.chars().count();
    if n < 3 { return text.into() }
    let at = dice.whole(1, n - 2);
    let mut c: Vec<char> = word.chars().collect();
    match what { 0 => c.swap(at, at + 1), 1 => c.insert(at, c[at]), _ => { c.remove(at); } }
    let from = word.as_ptr() as usize - text.as_ptr() as usize;
    format!("{}{}{}", &text[..from], c.into_iter().collect::<String>(), &text[from + word.len()..])
}

/// Whether what follows is this word and nothing more of it.
fn word_first(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| s.get(..w.len()).is_some_and(|b| b.eq_ignore_ascii_case(w)) && !s[w.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

/// Without what a model says about its own message: a translation, how it got there, another try at it.
pub fn no_asides(text: &str) -> String {
    const ASIDE: [&str; 14] = ["changed to", "change to", "translation", "translated", "in english", "english version", "original", "note to self", "as an ai", "thinking", "reasoning", "analysis", "here's the translation", "heres the translation"];
    let aside = |l: &str| word_first(l.trim_start().trim_start_matches(['(', '[', '*', '-']).trim_start(), &ASIDE);
    let kept = text.split('\n').take_while(|l| !aside(l)).collect::<Vec<_>>().join("\n");
    let kept = if kept.trim().is_empty() { text } else { kept.trim() };
    // And one in brackets inside it: "(translation: ...)".
    let (mut out, mut rest) = (String::new(), kept);
    while let Some(i) = rest.find(['(', '[']) {
        let inside = rest[i + 1..].trim_start();
        let end = ["translation", "translated", "english"].iter().find(|w| inside.get(..w.len()).is_some_and(|b| b.eq_ignore_ascii_case(w)))
            .and_then(|w| inside[w.len()..].trim_start().strip_prefix([':', '-', '\u{2013}'])).and_then(|s| Some(&s[s.find([')', ']'])? + 1..]));
        out += &rest[..i];
        if end.is_none() { out.push_str(&rest[i..i + 1]) }
        rest = end.unwrap_or(&rest[i + 1..]);
    }
    out += rest;
    if out.trim().is_empty() { text.trim() } else { out.trim() }.into()
}

/// A reply that only says what it does, "*rolls eyes*" or "[Image of a shocked emoji]", comes back empty. Better nothing than that.
pub fn no_stage(text: &str) -> &str {
    const DOES: [&str; 25] = ["image", "pic", "photo", "gif", "video", "selfie", "snap", "emoji", "sticker", "react", "send", "sent", "replies", "laugh", "smile", "smiling", "shrug", "nod", "sigh", "roll", "wink", "grin", "wave", "stare", "blink"];
    let all = text.trim();
    let bracket = || {
        let s = all.strip_prefix(['(', '[', '*'])?.strip_suffix([')', ']', '*'])?;
        let s = s.trim_start();
        (!s.contains([')', ']', '*']) && DOES.iter().any(|w| s.get(..w.len()).is_some_and(|b| b.eq_ignore_ascii_case(w)))).then_some(())
    };
    let stars = || { let s = all.strip_prefix('*')?.strip_suffix('*')?; (!s.contains('*') && (1..=80).contains(&s.chars().count())).then_some(()) };
    if bracket().or_else(stars).is_some() { "" } else { all }
}

/// The last touches on a reply for anywhere that has no reactions.
pub fn touched_up(text: &str, typos: f64, dice: &mut Dice) -> String {
    typo(&no_asides(&reaction(text, &[]).text).replace(['\u{2014}', '\u{2013}'], ""), typos, dice)
}

/// One reply as the messages to send: a line is a message, and one longer than this is broken up between words.
pub fn messages(reply: &str, longest: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for line in reply.split(['\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}']).map(str::trim).filter(|l| !l.is_empty()) {
        if line.chars().count() <= longest { out.push(line.into()); continue }
        let (mut now, mut n) = (String::new(), 0);
        for mut word in line.split(' ') {
            // A link can be longer than all of it.
            while word.chars().count() > longest {
                if !now.is_empty() { out.push(std::mem::take(&mut now)) }
                let piece = py::cut(word, longest);
                out.push(piece.into());
                word = &word[piece.len()..];
                n = 0;
            }
            let more = word.chars().count();
            if now.is_empty() { now = word.into(); n = more } else if n + 1 + more <= longest { now.push(' '); now += word; n += 1 + more } else { out.push(std::mem::replace(&mut now, word.into())); n = more }
        }
        if !now.is_empty() { out.push(now) }
    }
    out
}

/// Pieces of at most this many letters, broken after a sentence where it can.
pub fn pieces(text: &str, most: usize) -> Vec<String> {
    let most = most.max(20);
    let (mut sentences, mut from) = (vec![], 0);
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !matches!(c, '.' | '!' | '?' | '…') || !it.peek().is_some_and(|n| n.1.is_whitespace()) { continue }
        sentences.push(&text[from..i + c.len_utf8()]);
        while it.next_if(|n| n.1.is_whitespace()).is_some() {}
        from = it.peek().map_or(text.len(), |n| n.0);
    }
    sentences.push(&text[from..]);
    let (mut out, mut now): (Vec<String>, String) = (vec![], String::new());
    for mut s in sentences {
        while s.chars().count() > most {
            if !now.is_empty() { out.push(now.trim_end().into()); now.clear() }
            let piece = py::cut(s, most);
            out.push(piece.trim_end().into());
            s = s[piece.len()..].trim_start();
        }
        if now.is_empty() { now = s.into() } else if now.chars().count() + 1 + s.chars().count() <= most { now.push(' '); now += s } else { out.push(std::mem::replace(&mut now, s.into()).trim_end().into()) }
    }
    out.push(now.trim_end().into());
    out.retain(|p| !p.is_empty());
    out
}

/// "fr" and "fr-CA" are both French. One nobody knows is its own code, in capitals.
pub fn language(tag: &str) -> String {
    let code = tag.trim().replace('_', "-").split('-').next().unwrap_or("").to_lowercase();
    TABLES["languages"][code].as_str().map_or_else(|| if tag.trim().is_empty() { "English".into() } else { tag.trim().to_uppercase() }, String::from)
}

/// What it feels like right now (bot.mood). It shifts by itself.
pub struct Mood(pub String);
impl Default for Mood { fn default() -> Self { Mood("chill".into()) } }
impl Mood {
    pub fn told(&self, cfg: &Value) -> String { get(cfg, "bot.mood.moods").and_then(|m| m.get(&self.0)).map_or("You are in a normal mood.".into(), py::text) }
    pub fn shift(&mut self, cfg: &Value, dice: &mut Dice) {
        let all: Vec<&String> = get(cfg, "bot.mood.moods").and_then(Value::as_object).into_iter().flat_map(|m| m.keys()).collect();
        if let Some(one) = dice.one(&all) { self.0 = one.to_string() }
    }
    /// Seconds to the next one.
    pub fn lasts(cfg: &Value, dice: &mut Dice) -> usize {
        let n = |key: &str, or| get(cfg, key).and_then(Value::as_u64).map_or(or, |n| n as usize);
        dice.whole(n("bot.mood.shift_interval_min", 1800), n("bot.mood.shift_interval_max", 7200))
    }
}
