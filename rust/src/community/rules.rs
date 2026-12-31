//! What a community profile may hold (app/utils/community_rules.py). The app checks one with these before it is sent, and again
//! before anything of one is added. The repo's workflow, which publishes them, checks with the Python file.
//!
//! A shared profile is its text, the part of its settings that says who it is and how it talks (`ALLOWED`, whole keys only), its
//! face, and the pictures and short videos its author picked. Never memory, chats, accounts, keys, models or limits. Every
//! problem is said in a plain sentence, for the person who sent it.
use crate::{convert, paths::Paths, personas, pictures, py::{self, digit, letter}};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::{Cursor, Read, Write}, sync::LazyLock};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Where they are in the app's repo: a branch of their own, and one release with every version's file.
pub const BRANCH: &str = "community-data";
pub const RELEASE: &str = "community-profiles";

pub const PICTURES: usize = 20;
pub const VIDEOS: usize = 4;
pub const VIDEO_SECONDS: f64 = 30.5;
pub const VIDEO: usize = 20_000_000;
const PICTURE: usize = 3_000_000;
pub const PACKAGE: usize = 100_000_000;
/// The text, the settings and the face ride in the request itself, and GitHub keeps one to 65,536 characters.
pub const CORE: usize = 42_000;
pub const BODY: usize = 65_000;
const FACE_SIDE: u32 = 256;
pub const PICTURE_SIDE: u32 = 1600;
const PART: usize = 900_000;
const TEXT: (usize, usize) = (200, 20_000);

const RESERVED: &[&str] = &["default", "everyone", "all", "new", "admin", "official", "community", "llmselfbot", "moderator", "staff", "support", "test", "help", "mod", "owner"];
pub const TAGS: &[&str] = &[
    "chill", "funny", "flirty", "sweet", "sarcastic", "wholesome", "dramatic", "shy", "chaotic", "gamer", "anime", "student", "artist", "music", "sports", "roleplay", "friendly", "mysterious", "romantic", "nerdy",
];

/// What the share form is told of them.
pub fn limits() -> Value { json!({ "pictures": PICTURES, "videos": VIDEOS, "video_seconds": VIDEO_SECONDS, "text": [TEXT.0, TEXT.1], "core_bytes": CORE }) }

/// The label of one kind of the community's issues.
pub fn label(kind: &str) -> String { format!("profile-{kind}") }
/// A version's file in the release. A new version is a new file, so a count never starts again.
pub fn asset(slug: &str, version: i64) -> String { format!("{slug}-v{version}.zip") }

fn len(s: &str) -> usize { s.chars().count() }

/// Words of small letters and numbers with single dashes between them.
pub fn slug(s: &str) -> bool { s.split('-').all(|w| !w.is_empty() && w.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())) }
fn colour(s: &str) -> bool { s.len() == 7 && s.starts_with('#') && s.bytes().skip(1).all(|c| c.is_ascii_hexdigit()) }
fn language(s: &str) -> bool {
    let (a, b) = s.split_once('-').map_or((s, None), |(a, b)| (a, Some(b)));
    matches!(a.len(), 2..=3) && a.bytes().all(|c| c.is_ascii_lowercase()) && b.is_none_or(|b| matches!(b.len(), 2..=8) && b.bytes().all(|c| c.is_ascii_alphanumeric()))
}
pub fn hash(s: &str, long: std::ops::RangeInclusive<usize>) -> bool { long.contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')) }
/// "m01.jpg" is (01, jpg).
pub fn media(name: &str) -> Option<(&str, &str)> {
    let (n, ending) = name.strip_prefix('m')?.split_once('.')?;
    (n.len() == 2 && n.bytes().all(|c| c.is_ascii_digit()) && matches!(ending, "jpg" | "mp4")).then_some((n, ending))
}

/// An app version as it is shown: "1.7.1" from "v1.7.1" or "1.7.1-beta.2", and nothing for what isn't one, or for a development
/// build's "0.0.0-dev", which tells nobody anything.
pub fn app_version(v: &str) -> String {
    static APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^v?(\d{1,4}(?:\.\d{1,5}){1,3})(?:[-+][0-9A-Za-z.-]{1,24})?$").unwrap());
    APP.captures(v.trim()).map(|c| c[1].to_string()).filter(|v| v.bytes().any(|c| c.is_ascii_digit() && c != b'0')).unwrap_or_default()
}

// ── Text ──

/// Control characters, and the ones without a width or that turn text around: kept out, so that nothing can hide.
fn hidden(c: char) -> bool { matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\x7f' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}') }

fn composed(text: &str) -> String { ComposingNormalizerBorrowed::new_nfc().normalize(text).into_owned() }

/// Text as it is kept: composed, one kind of line end, nothing hidden, no spaces at the end of a line and no blank edges.
pub fn plain(text: &str) -> String {
    let t: String = composed(text).replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| !hidden(*c)).collect();
    t.split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n").trim_matches('\n').into()
}

/// All of it on one line. `most`: no longer than that, unless it is 0.
pub fn line(text: &str, most: usize) -> String {
    let t = py::one_spaced(&composed(text).chars().filter(|c| !hidden(*c)).collect::<String>());
    if most == 0 { t } else { py::cut(&t, most).trim_end().into() }
}

/// A short name from a name.
pub fn slug_from(name: &str) -> String {
    let t: String = DecomposingNormalizerBorrowed::new_nfkd().normalize(name).chars().filter(char::is_ascii).map(|c| c.to_ascii_lowercase()).collect();
    let s = t.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    match s[..s.len().min(32)].trim_matches('-') { "" => "profile".into(), s if s.len() < 3 => format!("{s}-profile"), s => s.into() }
}

pub fn words(text: &str) -> usize { text.split(space).filter(|w| !w.is_empty()).count() }

// ── What can be found in text ──
// The patterns are Python's, each written out: what reads patterns here knows only the letters of English.

/// Something risky, and where in the text it is, in characters.
pub struct Found { pub kind: &'static str, pub field: String, pub what: String, pub from: usize, pub to: usize }

const INVITES: &[&str] = &[
    "discord.gg", "discord.com/invite", "discordapp.gg", "discordapp.com/invite", "t.me", "telegram.me", "telegram.dog", "chat.whatsapp.com", "wa.me", "snapchat.com/add", "instagram.com", "onlyfans.com", "fansly.com", "linktr.ee", "cash.app",
];
const ENDS: &[&str] = &[
    "com", "net", "org", "io", "gg", "me", "co", "ly", "app", "xyz", "tv", "link", "site", "online", "shop", "store", "info", "biz", "live", "club", "top", "fr", "de", "uk", "us", "ru", "cn", "es", "it",
    "nl", "be", "ch", "ca", "au", "br", "in", "jp", "kr", "pl", "pt", "se", "no", "dk", "fi", "cz", "gr", "tr", "ua", "vip", "fun", "pro", "cc", "to", "sh", "ai", "so", "gl", "tk", "ml", "ga", "cf",
];
/// `~` is a space or none, `_` one or more, `%` a space or a dash.
const MONEY: &[&str] = &[
    "cash~app", "venmo", "paypal", "zelle", "revolut", "western_union", "moneygram", "gift~cards", "gift~card", "steam~cards", "steam~card", "nitro_gift", "bitcoin", "btc", "ethereum", "usdt", "crypto~wallet", "wallet_address",
];
const SECRETS: &[&str] = &[
    "passwords", "password", "passcodes", "passcode", "2fa", "two%factor", "verification_codes", "verification_code", "login_codes", "login_code", "one%time_codes", "one%time_code", "otp", "seed_phrases", "seed_phrase", "recovery_phrases",
    "recovery_phrase", "private_keys", "private_key", "api_keys", "api_key", "tokens", "token",
];

fn space(c: char) -> bool { c.is_whitespace() || matches!(c, '\x1c'..='\x1f') }
/// Small, where being big makes no difference. Four of other alphabets are taken for one of ours.
fn small(c: char) -> char {
    match c { 'İ' | 'ı' => 'i', 'ſ' => 's', c if c.is_ascii() => c.to_ascii_lowercase(), c => { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(l), None) => l, _ => c } } }
}

struct Text { all: Vec<char>, small: Vec<char> }
impl Text {
    fn new(t: &str) -> Text { let all: Vec<char> = t.chars().collect(); Text { small: all.iter().copied().map(small).collect(), all } }
    fn is(&self, i: usize, f: impl Fn(char) -> bool) -> bool { self.all.get(i).is_some_and(|c| f(*c)) }
    fn before(&self, i: usize, f: impl Fn(char) -> bool) -> bool { i > 0 && f(self.all[i - 1]) }
    /// Between a letter and something else.
    fn edge(&self, i: usize) -> bool { self.before(i, letter) != self.is(i, letter) }
    /// The first from here on that isn't one.
    fn past(&self, i: usize, f: impl Fn(char) -> bool) -> usize { self.all[i.min(self.all.len())..].iter().position(|c| !f(*c)).map_or(self.all.len(), |n| i + n) }
    fn past_small(&self, i: usize, f: impl Fn(char) -> bool) -> usize { self.small[i.min(self.all.len())..].iter().position(|c| !f(*c)).map_or(self.all.len(), |n| i + n) }
    /// After these words, when they are here.
    fn says(&self, mut i: usize, words: &str) -> Option<usize> {
        for w in words.chars() {
            match w {
                '~' => if self.is(i, space) { i += 1 },
                '_' => { let to = self.past(i, space); if to == i { return None } i = to }
                '%' => { if !self.is(i, |c| space(c) || c == '-') { return None } i += 1 }
                w => { if self.small.get(i) != Some(&w) { return None } i += 1 }
            }
        }
        Some(i)
    }
    fn whole_word(&self, i: usize, any: &[&str]) -> Option<usize> { if !self.edge(i) { return None } any.iter().find_map(|w| self.says(i, w).filter(|to| self.edge(*to))) }
    /// The last place from `most` down to `least` that ends a word.
    fn back(&self, least: usize, most: usize) -> Option<usize> { (least..=most).rev().find(|e| self.edge(*e)) }

    fn invite(&self, i: usize) -> Option<usize> {
        let i = self.says(i, "https://").or_else(|| self.says(i, "http://")).unwrap_or(i);
        let i = self.says(i, "www.").unwrap_or(i);
        INVITES.iter().find_map(|w| self.says(i, w)).map(|to| self.past(to, |c| !space(c)))
    }
    fn email(&self, i: usize) -> Option<usize> {
        if !self.edge(i) { return None }
        let at = self.past(i, |c| letter(c) || matches!(c, '.' | '+' | '-'));
        if at == i || !self.is(at, |c| c == '@') { return None }
        let name = |c| letter(c) || c == '-';
        let mut to = self.past(at + 1, name);
        if to == at + 1 { return None }
        let first = to + 2;
        while self.is(to, |c| c == '.') && self.is(to + 1, name) { to = self.past(to + 1, name) }
        (first..=to).rev().find(|e| self.all[e - 1] != '.' && self.edge(*e))
    }
    fn link(&self, i: usize) -> Option<usize> {
        if !self.edge(i) { return None }
        let rest = |to| self.past(to, |c| !space(c));
        if let Some(to) = ["https://", "http://", "www."].iter().find_map(|w| self.says(i, w)) && rest(to) > to { return Some(rest(to)) }
        if !self.small[i].is_ascii_alphanumeric() { return None }
        let dot = self.past_small(i + 1, |c| c.is_ascii_alphanumeric() || c == '-');
        if !(1..=62).contains(&(dot - i - 1)) || !self.is(dot, |c| c == '.') { return None }
        let to = ENDS.iter().find_map(|w| self.says(dot + 1, w).filter(|to| self.edge(*to)))?;
        Some(if self.is(to, |c| c == '/') { rest(to) } else { to })
    }
    fn money(&self, i: usize) -> Option<usize> {
        if let Some(to) = self.whole_word(i, MONEY) { return Some(to) }
        if self.is(i, |c| c == '$') && !self.before(i, |c| letter(c) || c == '$') && self.small.get(i + 1).is_some_and(char::is_ascii_lowercase) {
            let to = self.past(i + 2, letter);
            return (2..=20).contains(&(to - i - 2)).then_some(to)
        }
        // What some of them call a wallet.
        if !self.edge(i) { return None }
        if let Some(at) = self.says(i, "bc1") { let to = self.past_small(at, |c| c.is_ascii_alphanumeric()); return ((20..=60).contains(&(to - at)) && self.edge(to)).then_some(to) }
        let at = self.says(i, "0x")?;
        (self.past_small(at, |c| c.is_ascii_hexdigit()) == at + 40 && self.edge(at + 40)).then_some(at + 40)
    }
    fn secret(&self, i: usize) -> Option<usize> { self.whole_word(i, SECRETS) }
    fn id(&self, i: usize) -> Option<usize> { if !self.is(i, digit) || self.before(i, digit) { return None } let to = self.past(i, digit); (17..=20).contains(&(to - i)).then_some(to) }
    fn phone(&self, i: usize) -> Option<usize> {
        if self.before(i, |c| letter(c) || c == '+') { return None }
        let i = i + self.is(i, |c| c == '+') as usize;
        if !self.is(i, digit) { return None }
        let to = self.past(i + 1, |c| digit(c) || space(c) || matches!(c, '(' | ')' | '.' | '-')).min(i + 19);
        (i + 8..=to).rev().find(|e| self.is(*e, digit) && !self.is(e + 1, letter)).map(|e| e + 1)
    }
    fn handle(&self, i: usize) -> Option<usize> {
        if !self.is(i, |c| c == '@') || self.before(i, |c| letter(c) || matches!(c, '@' | '.' | '/')) { return None }
        let to = self.past(i + 1, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.')).min(i + 31);
        self.back(i + 3, to)
    }
}

type Kind = (&'static str, fn(&Text, usize) -> Option<usize>);
const KINDS: [Kind; 8] = [("invite", Text::invite), ("email", Text::email), ("link", Text::link), ("money", Text::money), ("secret", Text::secret), ("id", Text::id), ("phone", Text::phone), ("handle", Text::handle)];
/// Those that are only pointed out. The others stop it.
pub fn warns(kind: &str) -> bool { matches!(kind, "handle" | "yours") }
pub fn words_for(kind: &str) -> &'static str {
    match kind {
        "invite" => "an invite or social link", "link" => "a link", "email" => "an email address", "money" => "a payment or money word", "secret" => "something about passwords or codes",
        "phone" => "a phone number", "id" => "a long number like an account id", "handle" => "an @handle", _ => "one of your own usernames or ids",
    }
}

/// Every risky thing in these texts, in the order it is read. `yours`: the author's own usernames and ids, looked for as whole
/// words. Only the app knows those.
pub fn scan(fields: &[(String, String)], yours: &[String]) -> Vec<Found> {
    let mut out = Vec::new();
    let mine: Vec<Vec<char>> = yours.iter().map(|y| y.trim().trim_start_matches('@')).filter(|y| len(y) >= 3).map(|y| y.chars().map(small).collect()).collect();
    for (field, text) in fields {
        let (t, mut taken) = (Text::new(text), Vec::<(usize, usize)>::new());
        let mut take = |kind: &'static str, from: usize, to: usize, what: String| {
            if taken.iter().any(|(a, b)| from < *b && *a < to) { return }
            taken.push((from, to));
            out.push(Found { kind, field: field.clone(), what: py::cut(&what, 80).into(), from, to });
        };
        let of = |a: usize, b: usize| t.all[a..b].iter().collect::<String>();
        for (kind, find) in KINDS {
            let mut i = 0;
            while i < t.all.len() {
                let Some(to) = find(&t, i) else { i += 1; continue };
                if kind != "phone" || t.all[i..to].iter().filter(|c| digit(**c)).count() >= 9 { take(kind, i, to, of(i, to).trim().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '"']).into()) }
                i = to;
            }
        }
        for name in &mine {
            let mut i = 0;
            while i + name.len() <= t.all.len() {
                let to = i + name.len();
                if t.small[i..to] != name[..] || t.before(i, letter) || t.is(to, letter) { i += 1; continue }
                take("yours", i, to, of(i, to));
                i = to;
            }
        }
    }
    out.sort_by(|a, b| (&a.field, a.from).cmp(&(&b.field, b.from)));
    out
}

pub fn field_word(field: &str) -> String { if field == "text" { "The text".into() } else if let Some((_, key)) = field.split_once(':').filter(|(a, _)| *a == "settings") { format!("The setting {key}") } else { format!("The {field}") } }

/// What stops it, one sentence for each kind and place.
fn refused(all: &[Found], names: &[(&str, &str)]) -> Vec<String> {
    let mut seen = Vec::new();
    all.iter().filter(|f| !warns(f.kind)).filter(|f| { let one = (f.kind, &f.field[..]); let new = !seen.contains(&one); if new { seen.push(one) } new })
        .map(|f| format!("{} has {} ({}). Take it out and send it again.", names.iter().find(|(k, _)| *k == f.field).map_or_else(|| field_word(&f.field), |(_, n)| n.to_string()), words_for(f.kind), f.what)).collect()
}

/// The text in pieces, the risky ones marked, for the page to light up.
pub fn pieces(text: &str, all: &[Found]) -> Vec<Value> {
    let (c, mut out, mut at): (Vec<char>, _, _) = (text.chars().collect(), Vec::new(), 0);
    let of = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    for f in all.iter().filter(|f| f.field == "text") {
        if f.from < at { continue }
        if f.from > at { out.push(json!({ "text": of(at, f.from) })) }
        out.push(json!({ "text": of(f.from, f.to), "kind": f.kind }));
        at = f.to;
    }
    if at < c.len() { out.push(json!({ "text": of(at, c.len()) })) }
    out
}

// ── The details ──

/// The details of a profile, cleaned, and what is wrong with them. `tags`: the ones there are, or none for any.
pub fn check_meta(meta: &Value, tags: &[String]) -> (Value, Vec<String>) {
    let (s, mut wrong) = (|k: &str| py::text_or_empty(&meta[k]), Vec::new());
    let id = s("slug");
    if !slug(&id) || !(3..=32).contains(&id.len()) { wrong.push("The short name should be 3 to 32 lowercase letters, numbers or single dashes.".into()) } else if RESERVED.contains(&&id[..]) { wrong.push(format!("\"{id}\" is kept for the app. Pick another short name.")) }
    let name = line(&s("name"), 0);
    let (tagline, about) = (line(&s("tagline"), 0), plain(&s("description")));
    if name.is_empty() { wrong.push("It needs a name.".into()) }
    for (what, text, most) in [("name", &name, 40), ("tagline", &tagline, 90), ("description", &about, 600)] { if len(text) > most { wrong.push(format!("The {what} is too long ({} of {most} characters).", len(text))) } }
    if about.matches('\n').count() + 1 > 8 { wrong.push("The description has too many lines (at most 8).".into()) }
    let author = line(&s("author"), 0);
    if !(2..=32).contains(&len(&author)) { wrong.push("The author name should be 2 to 32 characters.".into()) } else if author.contains('@') { wrong.push("The author name can't have an @ in it.".into()) }
    let mut all: Vec<String> = Vec::new();
    for t in meta["tags"].as_array().into_iter().flatten() { let t = line(&py::text_or_empty(t), 0).to_lowercase(); if !t.is_empty() && !all.contains(&t) { all.push(t) } }
    if all.len() > 5 { wrong.push("At most 5 tags.".into()) }
    let unknown: Vec<&str> = all.iter().filter(|t| !tags.is_empty() && !tags.contains(t)).map(String::as_str).take(3).collect();
    if !unknown.is_empty() { wrong.push(format!("Not a tag here: {}.", unknown.join(", "))) }
    let (color, spoken, note) = (s("color"), s("language"), line(&s("note"), 0));
    if !color.is_empty() && !colour(&color) { wrong.push("The colour isn't a colour.".into()) }
    if !spoken.is_empty() && !language(&spoken) { wrong.push("The language isn't a language code.".into()) }
    if len(&note) > 200 { wrong.push(format!("The version note is too long ({} of 200 characters).", len(&note))) }
    if meta.get("adult").is_some_and(|a| !a.is_boolean()) { wrong.push("The 18+ switch should be on or off.".into()) }
    let fields = [("name", &name), ("tagline", &tagline), ("description", &about), ("author", &author), ("note", &note)].map(|(k, v)| (k.to_string(), v.clone()));
    wrong.extend(refused(&scan(&fields, &[]), &[("name", "The name"), ("tagline", "The tagline"), ("description", "The description"), ("author", "The author name"), ("note", "The version note")]));
    all.truncate(5);
    (json!({ "slug": id, "name": name, "tagline": tagline, "description": about, "tags": all, "color": if colour(&color) { color.to_lowercase() } else { String::new() }, "author": author, "adult": py::truthy(&meta["adult"]),
             "language": if language(&spoken) { &spoken } else { "" }, "note": note }), wrong)
}

/// A persona's text, cleaned, and what is wrong with it.
pub fn check_text(text: &str) -> (String, Vec<String>) {
    let (t, mut wrong) = (plain(text), Vec::new());
    let (n, (least, most)) = (len(&t), TEXT);
    if n < least { wrong.push(format!("The text is too short ({n} of at least {least} characters). Say more about who it is.")) }
    if n > most { wrong.push(format!("The text is too long ({n} of {most} characters).")) }
    if words(&t) < 30 { wrong.push("The text needs at least 30 words.".into()) }
    if t.matches('\n').count() + 1 > 600 { wrong.push("The text has too many lines (at most 600).".into()) }
    if let Some(b) = personas::BLANK.find(&t) { wrong.push(format!("The text still has a blank to fill in: {}", py::cut(b.as_str(), 40))) }
    wrong.extend(refused(&scan(&[("text".into(), t.clone())], &[]), &[]));
    (t, wrong)
}

// ── Settings ──
// Whole keys, never the beginning of one: a setting that is added to the app later is not shared until it is added here on
// purpose. Each says who it is or how it talks. Never models, costs, limits, pace, accounts or anything an account does by itself.

/// Nobody answers to one of these.
const COMMON: &[&str] = &[
    "hi", "hey", "hello", "yo", "the", "and", "you", "me", "lol", "ok", "okay", "yes", "no", "bot", "ai", "what", "why", "how", "who", "bro", "sis", "guys", "girl", "boy", "man", "dude", "babe", "baby", "love", "everyone", "all", "here",
    "there", "omg", "wtf", "haha",
];

type Form = fn(&str) -> bool;
fn mood(s: &str) -> bool { matches!(s.len(), 1..=24) && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') }
fn voice(s: &str) -> bool { matches!(s.len(), 2..=24) && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-')) }
fn tone(s: &str) -> bool { s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).is_some_and(|s| matches!(s.len(), 2..=19) && s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|c| c.is_ascii_lowercase() || c == b' ')) }

enum Check {
    Bool,
    Int(i64, i64),
    /// `true`: it may be nothing as well.
    Num(f64, f64, bool),
    One(&'static [&'static str]),
    Text(usize, usize, Option<Form>),
    List(&'static Check, usize, usize),
    Table(Form, &'static Check, usize, usize),
    Names,
    Emoji,
}

static ALLOWED: &[(&str, Check)] = &[
    ("bot.trigger", Check::Names),
    ("bot.default_language", Check::Text(2, 12, Some(language))),
    ("bot.message_style.mode", Check::One(&["short", "balanced", "chatty"])),
    ("bot.message_style.max_chunk_chars", Check::Int(120, 1200)),
    ("bot.typo_chance", Check::Num(0.0, 0.15, false)),
    ("bot.mood.enabled", Check::Bool),
    ("bot.mood.shift_interval_min", Check::Int(300, 86400)),
    ("bot.mood.shift_interval_max", Check::Int(300, 86400)),
    ("bot.mood.moods", Check::Table(mood, &Check::Text(1, 400, None), 1, 12)),
    ("bot.reactions.enabled", Check::Bool),
    ("bot.reactions.chance", Check::Num(0.0, 0.6, false)),
    ("bot.reactions.react_only_max_ratio", Check::Num(0.0, 0.5, false)),
    ("bot.reactions.emojis", Check::List(&Check::Emoji, 1, 60)),
    ("bot.late_reply.enabled", Check::Bool),
    ("bot.late_reply.threshold", Check::Int(30, 86400)),
    ("bot.late_reply.style", Check::Text(0, 300, None)),
    ("bot.late_reply.openers", Check::Table(language, &Check::List(&Check::Text(1, 120, None), 1, 20), 1, 8)),
    ("bot.refusal.fallbacks", Check::List(&Check::Text(1, 60, None), 1, 12)),
    ("bot.refusal.extra_phrases", Check::List(&Check::Text(2, 120, None), 0, 40)),
    ("bot.sampling.temperature", Check::Num(0.0, 1.6, true)),
    ("bot.sampling.top_p", Check::Num(0.05, 1.0, true)),
    ("bot.sampling.frequency_penalty", Check::Num(-2.0, 2.0, true)),
    ("bot.sampling.presence_penalty", Check::Num(-2.0, 2.0, true)),
    ("bot.tts.voice", Check::Text(2, 24, Some(voice))),
    ("bot.tts.tones", Check::List(&Check::Text(3, 20, Some(tone)), 0, 4)),
    ("tiktok.live.tone", Check::One(&["persona", "hype", "chill", "funny", "sweet"])),
    ("tiktok.live.topic", Check::Text(0, 200, None)),
    ("tiktok.live.language", Check::One(&["viewer", "persona"])),
    ("tiktok.live.max_words", Check::Int(4, 40)),
    ("tiktok.live.use_names", Check::Bool),
    ("tiktok.live.emoji", Check::Bool),
];
/// The settings a profile can share.
pub fn keys() -> impl Iterator<Item = &'static str> { ALLOWED.iter().map(|(k, _)| *k) }
pub fn allowed(key: &str) -> bool { keys().any(|k| k == key) }

/// Kept out on purpose, said by area in the share form, so that nobody wonders where the rest went.
pub const NEVER: &[(&str, &[&str])] = &[
    ("Models, providers and anything that costs", &["bot.groq", "bot.providers", "bot.local", "bot.max_reply_tokens", "bot.tts.enabled", "bot.videos", "bot.pictures", "bot.memory_summary", "bot.models"]),
    ("How fast and how often it sends", &["bot.typing", "bot.read_delay", "bot.realistic_typing", "bot.batch", "bot.server_batch", "bot.global_cooldown", "bot.ignore_chance", "bot.edit_after_send", "bot.stale_reply", "bot.trigger_bypasses", "bot.mention_bypasses"]),
    ("Things it does on its own", &["bot.nudge", "bot.friend_requests", "bot.status", "bot.night_invisible"]),
    ("Where it answers", &["bot.allow_", "bot.hold_conversation", "bot.reply_ping", "bot.disable_mentions", "bot.read_bios", "bot.anti_age_ban", "bot.prefix", "bot.priority_prefix"]),
    ("How your accounts look to the apps", &["bot.timezone", "bot.locale", "bot.client_profile", "bot.desktop"]),
    ("Discord, Snapchat and TikTok", &["discord.", "snapchat.", "tiktok."]),
    ("Yours alone", &["bot.owner_id", "notifications.", "services.", "bot.refusal.enabled", "bot.refusal.replace_phrases"]),
];
pub fn in_area(key: &str, area: &[&str]) -> bool { area.iter().any(|p| key == p.trim_end_matches('.') || key.starts_with(p)) }
pub fn never(key: &str) -> &'static str { NEVER.iter().find(|(_, area)| in_area(key, area)).map_or("Not something a profile can share", |(why, _)| why) }

impl Check {
    fn of(&self, v: &Value) -> Result<Value, String> {
        let said = |why: &str| Err(why.to_string());
        match self {
            Check::Bool => if v.is_boolean() { Ok(v.clone()) } else { said("should be on or off") },
            Check::Int(least, most) => {
                let Some(n) = v.as_f64().filter(|n| n.fract() == 0.0) else { return said("should be a whole number") };
                if (*least as f64..=*most as f64).contains(&n) { Ok((n as i64).into()) } else { Err(format!("should be from {least} to {most}")) }
            }
            Check::Num(_, _, true) if v.is_null() => Ok(Value::Null),
            Check::Num(least, most, _) => {
                let Some(n) = v.as_f64() else { return said("should be a number") };
                if (*least..=*most).contains(&n) { Ok(py::rounded(n, 4).into()) } else { Err(format!("should be from {least} to {most}")) }
            }
            Check::One(of) => if v.as_str().is_some_and(|s| of.contains(&s)) { Ok(v.clone()) } else { Err(format!("should be one of {}", of.join(", "))) },
            Check::Text(least, most, form) => {
                let Some(t) = v.as_str().map(plain) else { return said("should be text") };
                if !(*least..=*most).contains(&len(&t)) { return Err(if *least > 0 { format!("should be {least} to {most} characters") } else { format!("should be at most {most} characters") }) }
                if form.is_some_and(|f| !f(&t)) { said("isn't in the right form") } else { Ok(t.into()) }
            }
            Check::List(one, least, most) => {
                let Some(all) = v.as_array() else { return said("should be a list") };
                if !(*least..=*most).contains(&all.len()) { return Err(if *least > 0 { format!("should have {least} to {most} entries") } else { format!("should have at most {most} entries") }) }
                all.iter().map(|v| one.of(v).map_err(|why| format!("has an entry that {why}"))).collect()
            }
            Check::Table(name, one, least, most) => {
                let Some(all) = v.as_object() else { return said("should be a table") };
                if !(*least..=*most).contains(&all.len()) { return Err(format!("should have {least} to {most} entries")) }
                all.iter().map(|(k, v)| if name(k) { Ok((k.clone(), one.of(v).map_err(|why| format!("has an entry that {why}"))?)) } else { Err(format!("has a name that isn't allowed ({})", py::cut(k, 24))) }).collect::<Result<Map<_, _>, _>>().map(Into::into)
            }
            Check::Names => {
                let Some(v) = v.as_str() else { return said("should be text") };
                let names: Vec<String> = v.split(',').map(|n| line(n, 0)).filter(|n| !n.is_empty()).collect();
                if !(1..=6).contains(&names.len()) { return said("should be 1 to 6 names, separated by commas") }
                for n in &names {
                    if !(2..=24).contains(&len(n)) || !n.chars().all(|c| letter(c) || matches!(c, '\'' | ' ' | '-')) { return said("should be names of 2 to 24 letters") }
                    if COMMON.contains(&&n.to_lowercase()[..]) { return Err(format!("can't answer to a common word (\"{n}\")")) }
                }
                Ok(names.join(", ").into())
            }
            Check::Emoji => if v.as_str().is_some_and(|s| (1..=16).contains(&len(s)) && !s.chars().any(|c| c.is_ascii_alphanumeric() || space(c))) { Ok(v.clone()) } else { said("isn't a single emoji") },
        }
    }
}

/// The words inside shared settings, for `scan`.
pub fn text_values(settings: &Map<String, Value>) -> Vec<(String, String)> {
    let texts = |v: &Value| -> Vec<String> { match v { Value::String(s) => vec![s.clone()], Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(Into::into)).collect(), _ => Vec::new() } };
    settings.iter().map(|(k, v)| (format!("settings:{k}"), match v { Value::Object(m) => m.values().flat_map(texts).collect(), v => texts(v) })).filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k, v.join("\n"))).collect()
}

/// Shared settings, cleaned and in order, and what is wrong with them. One that may not be shared is said, not quietly dropped:
/// whoever sends it should know.
pub fn check_settings(settings: &Map<String, Value>) -> (Map<String, Value>, Vec<String>) {
    let (mut clean, mut wrong) = (BTreeMap::new(), Vec::new());
    if settings.len() > 40 { wrong.push(format!("Too many settings ({} of 40).", settings.len())) }
    for (k, v) in settings {
        match ALLOWED.iter().find(|(a, _)| a == k).map(|(_, c)| c.of(v)) {
            None => wrong.push(format!("{k} can't be shared ({}).", never(k).to_lowercase())),
            Some(Err(why)) => wrong.push(format!("{k} {why}.")),
            Some(Ok(v)) => { clean.insert(k.clone(), v); }
        }
    }
    let n = |k: &str| clean.get(k).and_then(Value::as_i64);
    if let (Some(a), Some(b)) = (n("bot.mood.shift_interval_min"), n("bot.mood.shift_interval_max")) && a > b { wrong.push("The mood's shortest change is longer than its longest.".into()) }
    let clean: Map<String, Value> = clean.into_iter().collect();
    wrong.extend(refused(&scan(&text_values(&clean), &[]), &[]));
    (clean, wrong)
}

// ── Pictures ──

/// How big one is that fits in a square of this side, as Pillow's thumbnail() has it: the whole number that keeps its shape best.
fn fits(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w.max(h) <= side { return (w, h) }
    let shape = w as f64 / h as f64;
    let best = |n: f64, off: &dyn Fn(f64) -> f64| (if off(n.floor()) <= off(n.ceil()) { n.floor() } else { n.ceil() }).max(1.0) as u32;
    let s = side as f64;
    if shape <= 1.0 { (best(s * shape, &|n| (shape - n / s).abs()), side) } else { (side, best(s / shape, &|n| if n == 0.0 { 0.0 } else { (shape - s / n).abs() })) }
}

/// A picture made again from what is seen of it, as a JPEG: no place it was taken at, and nothing hidden behind it. A face is a
/// square of it, a little above the middle. `any`: one of the person's own, which can be of more kinds than one that is sent.
pub fn remade(data: &[u8], side: u32, face: bool, any: Option<&Paths>) -> Result<Vec<u8>, String> {
    let broken = "The picture couldn't be read.";
    let kind = image::guess_format(data).ok();
    let ours = matches!(kind, Some(image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP));
    // What is no picture at all, and one of a kind that isn't taken.
    if kind.is_none() && data.get(4..8) != Some(b"ftyp") { return Err(broken.into()) }
    if !ours && !(any.is_some() && (kind == Some(image::ImageFormat::Gif) || data.get(4..8) == Some(b"ftyp"))) { return Err("It isn't a JPEG, PNG or WEBP picture.".into()) }
    let least = if face { FACE_SIDE } else { side };
    if ours && pictures::size(data).is_ok_and(|(w, h)| w as u64 * h as u64 > 80_000_000) { return Err(broken.into()) }
    // A photo that arrived halfway is grey from there on.
    if data.starts_with(b"\xff\xd8") && !convert::ends(data) { return Err(broken.into()) }
    let p = match any { Some(p) if !ours => convert::read(p, data, pictures::WHOLE), _ => pictures::open(data, least) }.map_err(|_| broken)?;
    if p.width().min(p.height()) < 64 { return Err("The picture is too small (at least 64 pixels a side).".into()) }
    let p = pictures::flat(p);
    if face { return pictures::face(p) }
    let (w, h) = fits(p.width(), p.height(), side);
    pictures::jpeg(&pictures::shrink(&p, w, h).into_rgb8(), 86)
}

/// The face as it is kept.
pub fn check_face(data: &[u8]) -> Result<Vec<u8>, String> { remade(data, FACE_SIDE, true, None).map_err(|e| format!("The face: {e}")) }

/// A file as text in parts: one file in a gist can't be very big.
pub fn parts(name: &str, data: &[u8]) -> Vec<(String, String)> {
    STANDARD.encode(data).as_bytes().chunks(PART).enumerate().map(|(n, t)| (format!("{name}.part{n:03}"), String::from_utf8_lossy(t).into_owned())).collect()
}

// ── Files ──

const NAMES: [&str; 4] = ["profile.json", "persona.txt", "settings.json", "avatar.jpg"];
const CAPS: [usize; 4] = [8_000, 96_000, 64_000, 200_000];

pub fn sha256(data: &[u8]) -> String { Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect() }

fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => m.iter().collect::<BTreeMap<_, _>>().into_iter().map(|(k, v)| (k.clone(), sorted(v))).collect::<Map<_, _>>().into(),
        Value::Array(a) => a.iter().map(sorted).collect(),
        v => v.clone(),
    }
}
/// JSON as it is kept and hashed: its keys in order, two spaces in, and a new line at the end.
pub fn json_kept(v: &Value) -> String { serde_json::to_string_pretty(&sorted(v)).unwrap_or_default() + "\n" }

/// The same zip for the same files, whenever and wherever it is made.
pub fn build_zip(files: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        let how = SimpleFileOptions::default().unix_permissions(0o644).last_modified_time(zip::DateTime::default());
        let packed = name.ends_with(".json") || name.ends_with(".txt");
        let how = if packed { how.compression_method(CompressionMethod::Deflated).compression_level(Some(9)) } else { how.compression_method(CompressionMethod::Stored) };
        z.start_file(*name, how).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// What is in a profile's file, read strictly: only the names one has, each within its size, not locked, and the real sizes
/// looked at as they are read.
pub fn read_zip(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let (none, much) = ("It isn't a profile file.", "The file holds too much.");
    if data.len() > PACKAGE + 1_000_000 { return Err("The file is too big.".into()) }
    let mut z = ZipArchive::new(Cursor::new(data)).map_err(|_| none)?;
    // How many it says there are: of two by one name only the last is seen here, and someone else may see the first.
    let end = memchr::memmem::rfind(data, b"PK\x05\x06").and_then(|at| data.get(at + 10..at + 12)).map_or(0, |n| u16::from_le_bytes([n[0], n[1]]) as usize);
    if z.len() > NAMES.len() + PICTURES + VIDEOS { return Err(much.into()) }
    if end != z.len() { return Err("The file holds something a profile can't (the same name twice).".into()) }
    let (mut out, mut total) = (BTreeMap::new(), 0);
    for i in 0..z.len() {
        let (name, cap) = {
            let f = z.by_index_raw(i).map_err(|_| none)?;
            let name = f.name().map_err(|_| none)?.to_string();
            let cap = NAMES.iter().position(|n| *n == name).map(|i| CAPS[i]).or_else(|| name.strip_prefix("media/").and_then(media).map(|(_, e)| if e == "mp4" { VIDEO } else { PICTURE }));
            let Some(cap) = cap else { return Err(format!("The file holds something a profile can't ({}).", py::cut(&name, 40))) };
            if f.encrypted() { return Err("The file is locked.".into()) }
            if !matches!(f.compression(), CompressionMethod::Stored | CompressionMethod::Deflated) { return Err("The file is packed in a way that isn't allowed.".into()) }
            (name, cap)
        };
        let mut one = Vec::new();
        z.by_index(i).map_err(|_| none)?.take(cap as u64 + 1).read_to_end(&mut one).map_err(|_| format!("{name} is damaged."))?;
        if one.len() > cap { return Err(format!("{name} is too big.")) }
        total += one.len();
        if total > PACKAGE + 1_000_000 { return Err(much.into()) }
        out.insert(name, one);
    }
    for need in &NAMES[..2] { if !out.contains_key(*need) { return Err(format!("The file has no {need}.")) } }
    Ok(out)
}

// ── Requests and statuses, inside an issue ──

/// JSON that can't end the comment it is in.
fn marker(v: &Value) -> String { sorted(v).to_string().replace('<', "\\u003c").replace('>', "\\u003e") }

/// The body of a request: what it asks, a few words for people, and the core.
pub fn request(ask: &Value, core: &[u8], summary: &str) -> String {
    let b = STANDARD.encode(core);
    let lines: Vec<&str> = b.as_bytes().chunks(76).filter_map(|l| std::str::from_utf8(l).ok()).collect();
    format!("<!-- llmselfbot:request {} -->\n{}\n\n<!-- llmselfbot:package\n{}\n-->\n", marker(ask), summary.trim(), lines.join("\n"))
}

/// What the repo's workflow says of a request, in one of its comments.
pub fn status(body: &str) -> Option<Value> {
    static STATUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--\s*llmselfbot:status\s+(\{.*?\})\s*-->").unwrap());
    serde_json::from_str(&STATUS.captures(body)?[1]).ok().filter(Value::is_object)
}

/// Text shown as text in Markdown: a fence longer than any run of backticks in it.
pub fn fence(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest.max(2) + 1);
    format!("{ticks}text\n{text}\n{ticks}")
}

/// Text inside a line of Markdown that does nothing there: nobody is named, and nothing is a link.
pub fn inert(text: &str, most: usize) -> String {
    let mut out = String::new();
    for c in line(text, most).chars() { if "\\`*_{}[]()#+-.!|<>@~".contains(c) { out.push('\\') } out.push(c) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(&'static str, String)> { scan(&[("text".into(), text.into())], &["rockfan".into()]).into_iter().map(|f| (f.kind, f.what)).collect() }

    #[test]
    fn links_and_handles_are_found() {
        for (text, what) in [("look at https://example.com/x now", "https://example.com/x"), ("join discord.gg/abc", "discord.gg/abc"), ("mail me@site.com", "me@site.com"), ("ask @someone", "@someone"), ("i am rockfan", "rockfan")] {
            assert!(found(text).iter().any(|(_, w)| w.trim_end_matches('.') == what), "{text}: {:?}", found(text));
        }
        assert_eq!(found("a calm friend, e.g. one who loves rocks. ok?"), []);
        assert!(warns("handle") && warns("yours") && !warns("link"));
    }

    #[test]
    fn a_name_is_a_name() {
        assert!(slug("night-owl") && !slug("a--b") && !slug("-a") && !slug("../x") && !slug("Owl"));
        assert_eq!(slug_from("Zoé & the Rocks!"), "zoe-the-rocks");
        assert_eq!(media("m01.jpg").map(|m| m.1), Some("jpg"));
        assert!(media("../m01.jpg").is_none() && media("m1.jpg").is_none());
    }

    #[test]
    fn a_file_holds_what_it_may_and_comes_back() {
        let z = build_zip(&[("profile.json", b"{}"), ("persona.txt", b"hi")]).unwrap();
        assert_eq!(read_zip(&z).unwrap()["persona.txt"], b"hi");
        assert!(build_zip(&[("evil.exe", b"MZ")]).and_then(|z| read_zip(&z).map(|_| z)).is_err());
        assert!(read_zip(b"not a zip").is_err());
        let cut = parts("m01.jpg", &vec![7; 3_000_000]);
        let whole: String = cut.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!((cut[0].0.as_str(), STANDARD.decode(whole).unwrap().len()), ("m01.jpg.part000", 3_000_000));
    }

    #[test]
    fn keys_of_your_own_never_go_along() {
        for key in ["bot.groq_models", "bot.typing.wpm_min", "calls.device", "made.up"] { assert!(!allowed(key), "{key}") }
        let (kept, wrong) = check_settings(json!({ "bot.groq_models": ["x"], "bot.mood.enabled": true, "bot.typo_chance": 0.05 }).as_object().unwrap());
        assert!(!kept.contains_key("bot.groq_models") && kept["bot.mood.enabled"] == true && wrong.len() == 1 && wrong[0].starts_with("bot.groq_models "), "{kept:?} {wrong:?}");
    }
}
