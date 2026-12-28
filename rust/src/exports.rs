//! The files the socials let you download of your own data, read for the messages their owner wrote (app/utils/chatexports.py).
//! Only the owner's come out, and the file itself says whose they are. A WhatsApp chat doesn't: its senders are handed back as
//! they are, and the owner is the name in every chat dropped in. There is no way here to ask for anyone else's side.
use crate::py::{float, text, text_or_empty as word, truthy};
use chrono::{Local, NaiveDate, TimeDelta, TimeZone};
use indexmap::IndexMap;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json as made};
use std::{borrow::Cow, collections::{BTreeSet, HashMap, HashSet}, fmt, fs, io::{BufReader, Read}, path::Path};
use zip::ZipArchive;

/// Bigger than any file of messages in an export: what is past this in a zip is media, or not an export.
const MOST: u64 = 300 << 20;
const READS: &str = "It reads Discord, Instagram, Snapchat, TikTok, X, Reddit, Telegram and WhatsApp ones.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message { pub ts: f64, pub text: String, pub chat: String }

/// Every sender of a chat, and what each wrote.
pub type Senders = IndexMap<String, Vec<Message>>;

#[derive(Debug, Default)]
pub struct Found { pub platform: &'static str, pub label: String, pub owner: String, pub messages: Vec<Message>, pub senders: Option<Senders> }

/// What the app knows of the owner from its own accounts: their names or ids on each platform.
pub type Known = HashMap<&'static str, HashSet<String>>;

/// Why it isn't one, in words for whoever dropped it in.
type Read_<T> = Result<T, String>;

fn broke(e: impl fmt::Display) -> String { format!("It could not be read ({e}).") }
fn stranger(name: &str) -> String { format!("{name} is not an export this knows. {READS}") }

/// Without the folders before it.
fn last(name: &str) -> &str { name.rsplit(['/', '\\']).next().unwrap_or("") }

// ── Small helpers ──

/// Hours, minutes and seconds, as far as they go, with or without a : between them.
fn clock(b: &[u8], at: &mut usize) -> Option<[u32; 3]> {
    let two = |at: usize| b.get(at..at + 2).filter(|d| d.iter().all(u8::is_ascii_digit)).map(|d| (d[0] - b'0') as u32 * 10 + (d[1] - b'0') as u32);
    let mut out = [two(*at)?, 0, 0];
    *at += 2;
    for n in &mut out[1..] {
        if b.get(*at) == Some(&b':') { *at += 1; *n = two(*at)? } else if let Some(d) = two(*at) { *n = d } else { break }
        *at += 2;
    }
    Some(out)
}

/// A date as an export writes it: 2024-03-01 18:02:11.123+00:00, or less of it. With no zone it is UTC.
fn date(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let n = |from: usize, len: usize| b.get(from..from + len).filter(|d| d.iter().all(u8::is_ascii_digit)).map(|d| d.iter().fold(0, |n, c| n * 10 + (c - b'0') as u32));
    let dash = (b.get(4) == Some(&b'-')) as usize;
    if dash == 1 && b.get(7) != Some(&b'-') { return None }
    let day = NaiveDate::from_ymd_opt(n(0, 4)? as i32, n(4 + dash, 2)?, n(6 + 2 * dash, 2)?)?;
    let (mut at, mut time, mut micro, mut zone) = (8 + 2 * dash, [0; 3], 0, 0);
    if at < b.len() {
        // Any one character between the two.
        at += s.get(at..)?.chars().next()?.len_utf8();
        time = clock(b, &mut at)?;
        if matches!(b.get(at), Some(b'.' | b',')) {
            let part: Vec<u8> = b[at + 1..].iter().copied().take_while(u8::is_ascii_digit).collect();
            if part.is_empty() { return None }
            at += 1 + part.len();
            micro = (0..6).fold(0, |n, i| n * 10 + part.get(i).map_or(0, |c| (c - b'0') as i64));
        }
        if b.get(at) == Some(&b' ') { at += 1 }
        if let Some(sign @ (b'+' | b'-')) = b.get(at) {
            at += 1;
            let [h, m, s] = clock(b, &mut at)?;
            zone = (h * 3600 + m * 60 + s) as i64 * if *sign == b'-' { -1 } else { 1 };
        }
        if at != b.len() { return None }
    }
    Some(((day.and_hms_opt(time[0], time[1], time[2])?.and_utc().timestamp() - zone) * 1_000_000 + micro) as f64 / 1e6)
}

/// Seconds since 1970 from whatever an export wrote: seconds or milliseconds, or a date in words.
fn when(v: &Value) -> f64 {
    let n = match v {
        Value::Number(_) | Value::Bool(_) => float(v),
        Value::String(s) => Some(s.trim()).filter(|s| (9..=16).contains(&s.bytes().take_while(u8::is_ascii_digit).count()) && s.bytes().all(|c| c.is_ascii_digit() || c == b'.') && !s.ends_with('.')).and_then(|s| s.parse().ok()),
        _ => None,
    };
    if let Some(n) = n { return if n > 1e12 { n / 1000.0 } else { n } }
    v.as_str().and_then(|s| date(&s.trim().replace(" UTC", "+00:00").replace('Z', "+00:00"))).unwrap_or(0.0)
}

/// Instagram writes its text as UTF-8 bytes read as Latin-1 ("cafÃ©" for "café"): undone, where it is that.
fn mended(s: String) -> String {
    if s.is_ascii() { return s }
    s.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<Vec<u8>>>().and_then(|b| String::from_utf8(b).ok()).unwrap_or(s)
}

fn message(ts: f64, said: &str, chat: &str) -> Option<Message> { let said = said.trim(); (!said.is_empty()).then(|| Message { ts, text: said.into(), chat: chat.into() }) }

/// `a or b`.
fn or<'a>(a: &'a Value, b: &'a Value) -> &'a Value { if truthy(a) { a } else { b } }
fn named<'a>(name: &'a str, otherwise: &'a str) -> &'a str { if name.is_empty() { otherwise } else { name } }
fn list(v: &Value) -> &[Value] { v.as_array().map_or(&[], Vec::as_slice) }

/// Only what is under these names, and anything when there are none: an export is mostly what nobody here asks for.
struct Only<'a>(&'a [&'a str]);
impl<'de> DeserializeSeed<'de> for Only<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> { d.deserialize_any(self) }
}
impl<'de> Visitor<'de> for Only<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("anything") }
    fn visit_unit<E>(self) -> Result<Value, E> { Ok(Value::Null) }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> { Ok(v.into()) }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> { Ok(v.into()) }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> { Ok(v.into()) }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> { Ok(v.into()) }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> { Ok(v.into()) }
    fn visit_string<E>(self, v: String) -> Result<Value, E> { Ok(v.into()) }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = a.next_element_seed(Only(self.0))? { out.push(small(v)) }
        Ok(out.into())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = a.next_key::<Cow<str>>()? {
            if self.0.is_empty() || self.0.contains(&&*k) { let v = a.next_value_seed(Only(self.0))?; out.insert(k.into_owned(), v); } else { a.next_value::<IgnoredAny>()?; }
        }
        Ok(out.into())
    }
}

/// One of Telegram's or Instagram's messages as [who, when, what], as soon as it is read: a file can have a million, and as
/// they come each takes twenty times what is said in it.
fn small(m: Value) -> Value {
    let of = |who: &Value, at: f64, said: String| made!([word(who), at, said]);
    if m["type"] == "message" {
        let said = match &m["text"] { Value::Array(all) => all.iter().map(|t| if let Some(s) = t.as_str() { s.into() } else { word(&t["text"]) }).collect(), t => word(t) };
        of(&m["from_id"], when(or(&m["date_unixtime"], &m["date"])), said)
    } else if m.get("sender_name").is_some() { of(&m["sender_name"], when(&m["timestamp_ms"]), word(&m["content"])) } else { m }
}
fn said(m: &Value) -> Option<(&str, f64, &str)> { Some((m[0].as_str()?, m[1].as_f64()?, m[2].as_str()?)) }

/// Half of an emoji, left where a message was cut: no text has those, and Python lets them in.
fn whole(s: &str) -> String {
    let unit = |at: usize| s.get(at..at + 6).filter(|u| u.starts_with("\\u")).and_then(|u| u16::from_str_radix(&u[2..], 16).ok());
    let (mut out, mut from, mut at) = (String::with_capacity(s.len()), 0, 0);
    while let Some(n) = s[at..].find('\\') {
        at += n;
        let (one, next) = (unit(at), unit(at + 6));
        match one {
            Some(0xd800..0xdc00) if next.is_some_and(|n| (0xdc00..0xe000).contains(&n)) => at += 12,
            Some(0xd800..0xe000) => { out += &s[from..at]; out += "\\ufffd"; at += 6; from = at }
            _ => at += 1 + s[at + 1..].chars().next().map_or(0, char::len_utf8),
        }
    }
    out + &s[from..]
}

fn json(s: &str, only: &[&str]) -> Read_<Value> {
    let read = |s: &str| { let mut d = serde_json::Deserializer::from_str(s); Only(only).deserialize(&mut d).and_then(|v| d.end().map(|_| v)) };
    read(s).or_else(|e| if e.to_string().contains("surrogate") || e.to_string().contains("hex escape") { read(&whole(s)) } else { Err(e) }).map_err(|_| "It is not the JSON it should be: it may be cut short, or changed.".into())
}

/// X's archive files are JavaScript: `window.YTD.direct_messages.part0 = [...]`.
fn ytd(s: &str, only: &[&str]) -> Read_<Value> { json(s.split_once('=').filter(|(a, _)| a.chars().count() < 200).map_or(s, |(_, b)| b), only) }

/// A CSV with a name over each column, one row at a time.
struct Csv<'a> { rest: &'a str, head: Vec<String> }
impl<'a> Csv<'a> {
    fn new(s: &'a str) -> Self { let mut c = Csv { rest: s, head: Vec::new() }; c.head = c.cells().unwrap_or_default(); c }
    fn cells(&mut self) -> Option<Vec<String>> {
        self.rest = self.rest.trim_start_matches(['\r', '\n']);
        if self.rest.is_empty() { return None }
        let mut row = Vec::new();
        loop {
            let mut cell = String::new();
            if let Some(mut inside) = self.rest.strip_prefix('"') {
                loop {
                    let Some(end) = inside.find('"') else { cell += inside; self.rest = ""; break };
                    cell += &inside[..end];
                    inside = &inside[end + 1..];
                    // Two in a row are one that is said.
                    match inside.strip_prefix('"') { Some(r) => { cell.push('"'); inside = r } None => { self.rest = inside; break } }
                }
            }
            let end = self.rest.find([',', '\r', '\n']).unwrap_or(self.rest.len());
            cell += &self.rest[..end];
            row.push(cell);
            self.rest = &self.rest[end..];
            match self.rest.strip_prefix(',') { Some(r) => self.rest = r, None => return Some(row) }
        }
    }
}
/// What is in one row, by the name over it.
struct Row(HashMap<String, String>);
impl Row { fn get(&self, name: &str) -> &str { self.0.get(name).map_or("", String::as_str) } }
impl Iterator for Csv<'_> {
    type Item = Row;
    fn next(&mut self) -> Option<Row> { let cells = self.cells()?; Some(Row(self.head.iter().cloned().zip(cells).collect())) }
}

// ── A zip ──

type Zip = ZipArchive<BufReader<fs::File>>;
/// Where it is, its name, and the name as it is looked for: small letters, and / between the folders.
struct Member(usize, String, String);

fn members(z: &mut Zip) -> Vec<Member> {
    let mut all: Vec<_> = (0..z.len()).filter_map(|i| { let f = z.by_index_raw(i).ok()?; let n = f.name().ok()?.into_owned(); (1..=MOST).contains(&f.size()).then(|| { let low = n.replace('\\', "/").to_ascii_lowercase(); Member(i, n, low) }) }).collect();
    all.sort_by(|a, b| a.1.cmp(&b.1));
    all
}

/// Whether a path ends in this one, from the start of a folder's or a file's name.
fn at(low: &str, end: &str) -> bool { low.strip_suffix(end).is_some_and(|r| r.is_empty() || r.ends_with('/')) }
fn any_at(low: &str, ends: &[&str]) -> bool { ends.iter().any(|e| at(low, e)) }
fn digits(s: &str) -> bool { !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) }
/// The last parts of a path, the last one first.
fn parts(low: &str) -> [&str; 4] { let mut p = low.rsplit('/'); std::array::from_fn(|_| p.next().unwrap_or("")) }

fn a_channel(low: &str) -> bool { matches!(parts(low), ["messages.json" | "messages.csv", id, "messages", _] if digits(id.strip_prefix('c').unwrap_or(id))) }
fn a_thread(low: &str) -> bool { matches!(parts(low), [file, with, "inbox" | "message_requests", "messages"] if !with.is_empty() && file.strip_prefix("message_").and_then(|f| f.strip_suffix(".json")).is_some_and(digits)) }
const X_TALKS: [&str; 2] = ["data/direct-messages.js", "data/direct-messages-group.js"];
const REDDIT: [&str; 5] = ["messages.csv", "messages_archive.csv", "comments.csv", "chat_history.csv", "statistics.csv"];

/// Text, without the mark some programs put before it, and one odd character for what isn't any.
fn decoded(raw: Vec<u8>) -> String {
    let s = String::from_utf8(raw).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    match s.strip_prefix('\u{feff}') { Some(r) => r.into(), None => s }
}
fn unpacked(z: &mut Zip, m: &Member) -> Read_<String> {
    let f = z.by_index(m.0).map_err(broke)?;
    let mut raw = Vec::with_capacity(f.size().min(MOST) as usize);
    f.take(MOST).read_to_end(&mut raw).map_err(broke)?;
    Ok(decoded(raw))
}

// ── Each of them ──

fn discord(z: &mut Zip, all: &[Member]) -> Read_<Found> {
    let mut names: HashMap<String, String> = HashMap::new();
    for m in all.iter().filter(|m| at(&m.2, "messages/index.json")) {
        let s = unpacked(z, m)?;
        if let Ok(Value::Object(o)) = json(&s, &[]) { names.extend(o.into_iter().map(|(k, v)| (k, word(&v)))) }
    }
    let mut found = Found { platform: "discord", label: "Discord data package".into(), ..Found::default() };
    for m in all.iter().filter(|m| at(&m.2, "account/user.json")) {
        let s = unpacked(z, m)?;
        if let Ok(v) = json(&s, &["username"]) { found.owner = word(&v["username"]) }
    }
    for m in all.iter().filter(|m| a_channel(&m.2)) {
        let id = parts(&m.2)[1].trim_start_matches('c');
        let chat = names.get(id).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("Channel {id}"));
        let s = unpacked(z, m)?;
        if m.2.ends_with(".json") {
            for r in list(&json(&s, &["Timestamp", "timestamp", "Contents", "contents"])?) { found.messages.extend(message(when(or(&r["Timestamp"], &r["timestamp"])), &word(or(&r["Contents"], &r["contents"])), &chat)) }
        } else {
            for r in Csv::new(&s) { found.messages.extend(message(when(&named(r.get("Timestamp"), r.get("timestamp")).into()), named(r.get("Contents"), r.get("contents")), &chat)) }
        }
    }
    Ok(found)
}

const THREAD: [&str; 7] = ["participants", "name", "title", "messages", "sender_name", "timestamp_ms", "content"];

/// What Instagram writes itself where something else than words was sent.
fn its_own(said: &str) -> bool {
    let s = said.to_lowercase();
    let short = |of: &str, most: usize| of.chars().count() <= most && !of.contains('\n');
    matches!(&s[..], "liked a message" | "you sent an attachment." | "this message was unsent.")
        || s.strip_prefix("reacted ").and_then(|r| r.strip_suffix(" to your message")).is_some_and(|r| !r.is_empty() && short(r, 8))
        || [" sent an attachment.", " shared a story."].iter().any(|e| s.strip_suffix(e).is_some_and(|r| short(r, 60)))
}

fn instagram_threads(threads: &[Value], profile: &str, known: &HashSet<String>) -> Read_<Found> {
    let everyone: Vec<BTreeSet<String>> = threads.iter().map(|t| list(&t["participants"]).iter().map(|p| mended(word(&p["name"]))).collect()).collect();
    let mut owner = mended(profile.into());
    if owner.is_empty() {
        let common: BTreeSet<&String> = everyone.first().into_iter().flatten().filter(|n| everyone.iter().all(|e| e.contains(*n))).collect();
        owner = if common.len() == 1 { common.first().map(|n| n.to_string()) } else {
            let of: BTreeSet<&String> = if common.is_empty() { everyone.iter().flatten().collect() } else { common };
            let mut hit = of.into_iter().filter(|n| known.contains(*n));
            hit.next().filter(|_| hit.next().is_none()).cloned()
        }.unwrap_or_default();
    }
    if owner.is_empty() { return Err("It can't tell which messages are yours from this file alone. Drop the whole Instagram export (the .zip), so it can.".into()) }
    let mut found = Found { platform: "instagram", label: "Instagram export".into(), ..Found::default() };
    for (t, people) in threads.iter().zip(&everyone) {
        let mut chat = mended(word(&t["title"]));
        if chat.is_empty() { chat = people.iter().filter(|p| **p != owner).cloned().collect::<Vec<_>>().join(", ") }
        for (who, at, said) in list(&t["messages"]).iter().filter_map(said) {
            if mended(who.into()) != owner { continue }
            let said = mended(said.into());
            if !its_own(said.trim()) { found.messages.extend(message(at, &said, named(&chat, "Instagram"))) }
        }
    }
    found.owner = owner;
    Ok(found)
}

fn instagram(z: &mut Zip, all: &[Member], known: &HashSet<String>) -> Read_<Found> {
    let (mut threads, mut profile) = (Vec::new(), String::new());
    for m in all.iter().filter(|m| a_thread(&m.2)) { let s = unpacked(z, m)?; threads.extend(json(&s, &THREAD)) }
    for m in all.iter().filter(|m| m.2.ends_with("personal_information.json")) {
        let s = unpacked(z, m)?;
        if let Ok(v) = json(&s, &[]) { let row = &v["profile_user"][0]["string_map_data"]; if row.is_object() { profile = word(&or(&row["Name"], &row["Username"])["value"]) } }
    }
    instagram_threads(&threads, &profile, known)
}

fn snapchat(v: &Value) -> Read_<Found> {
    let mut found = Found { platform: "snapchat", label: "Snapchat export".into(), ..Found::default() };
    let sent = "Sent Saved Chat History";
    match v.as_object() {
        // The older shape: what was sent is a list of its own.
        Some(o) if o.contains_key(sent) || o.contains_key("Received Saved Chat History") => for r in list(&v[sent]) { found.messages.extend(message(when(&r["Created"]), &word(or(&r["Text"], &r["Content"])), &word(&r["To"]))) },
        Some(o) if o.values().any(|rows| list(rows).iter().take(5).any(|r| r.get("IsSender").is_some())) => for (friend, rows) in o {
            for r in list(rows).iter().filter(|r| truthy(&r["IsSender"]) && matches!(&r["Media Type"], k if !truthy(k) || text(k).eq_ignore_ascii_case("text"))) {
                let ts = Some(&r["Created(microseconds)"]).filter(|m| truthy(m)).and_then(float).map_or_else(|| when(&r["Created"]), |m| when(&(m / 1e6).into()));
                found.messages.extend(message(ts, &word(&r["Content"]), named(&word(&r["Conversation Title"]), friend)));
            }
        },
        _ => return Err(format!("This is not an export this knows. {READS}")),
    }
    Ok(found)
}

/// The first of these anywhere in a nest of objects: TikTok has renamed its sections more than once.
fn find<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let o = v.as_object()?;
    if let Some(hit) = names.iter().find_map(|n| o.get(*n)) { return Some(hit).filter(|h| !h.is_null()) }
    o.values().find_map(|v| find(v, names))
}

const NO_PROFILE: &str = "This TikTok export has no profile in it, so it can't tell which messages are yours.";

fn tiktok(v: &Value) -> Read_<Found> {
    // From its profile: other sections have usernames too (who it follows), and none of them is the owner.
    let profile = Some(&v["Profile"]).filter(|p| p.is_object()).unwrap_or(v);
    let owner = find(profile, &["userName", "Username", "username"]).map(word).unwrap_or_default().trim().to_string();
    if owner.is_empty() { return Err(NO_PROFILE.into()) }
    let mut found = Found { platform: "tiktok", label: "TikTok export".into(), ..Found::default() };
    // "ChatHistory" sits inside a "Chat History" section: the inner one is the chats.
    for (title, rows) in find(v, &["ChatHistory"]).or_else(|| find(v, &["Chat History"])).and_then(Value::as_object).into_iter().flatten() {
        let chat = title.strip_prefix("Chat History with").map_or(&title[..], str::trim_start);
        let chat = chat.strip_suffix(':').unwrap_or(chat).trim();
        for r in list(rows) { if word(&r["From"]).trim().to_lowercase() == owner.to_lowercase() { found.messages.extend(message(when(&r["Date"]), &word(&r["Content"]), chat)) } }
    }
    found.owner = owner;
    Ok(found)
}

fn tiktok_text(s: &str) -> Read_<Found> {
    let after = |block: &str, name: &str| block.split_once(name).map(|(_, r)| r.trim_start().to_string());
    let line = |s: String| s.lines().next().unwrap_or("").trim().to_string();
    let owner = s.lines().filter_map(|l| l.strip_prefix("Username:")).find_map(|r| r.split_whitespace().next()).unwrap_or("").to_string();
    if owner.is_empty() { return Err(NO_PROFILE.into()) }
    let mut found = Found { platform: "tiktok", label: "TikTok export".into(), ..Found::default() };
    let (mut chat, mut block) = ("TikTok".to_string(), String::new());
    for l in s.lines().chain([""]) {
        if !l.trim().is_empty() { block += l; block.push('\n'); continue }
        let b = std::mem::take(&mut block);
        if let Some(head) = b.trim_start().strip_prefix("Chat History with").filter(|_| !b.lines().next().unwrap_or("").contains("Date:")) {
            let head = head.trim_start().lines().next().unwrap_or("").trim_end();
            if !head.is_empty() { chat = head.strip_suffix(':').filter(|h| !h.is_empty()).unwrap_or(head).into() }
        }
        if let (Some(date), Some(from), Some(said)) = (after(&b, "Date:"), after(&b, "From:"), after(&b, "Content:")) && line(from).to_lowercase() == owner.to_lowercase() {
            found.messages.extend(message(when(&line(date).into()), &said, &chat));
        }
    }
    found.owner = owner;
    Ok(found)
}

/// Without the link X puts at the end of one that has a picture.
fn unlinked(said: &str) -> &str {
    let said = said.trim_end();
    let word = said.rfind(char::is_whitespace).map_or(0, |i| i + said[i..].chars().next().map_or(1, char::len_utf8));
    match said[word..].find("https://t.co/") { Some(i) if word + i + 13 < said.len() => &said[..word + i], _ => said }
}

fn x(z: &mut Zip, all: &[Member]) -> Read_<Found> {
    let mut found = Found { platform: "x", label: "X archive".into(), ..Found::default() };
    let mut me = String::new();
    for m in all.iter().filter(|m| at(&m.2, "data/account.js")) {
        let v = ytd(&unpacked(z, m)?, &["account", "accountId", "username"])?;
        (me, found.owner) = (word(&v[0]["account"]["accountId"]), word(&v[0]["account"]["username"]));
    }
    if me.is_empty() { return Err("This X archive has no account.js, so it can't tell which messages are yours.".into()) }
    for m in all.iter().filter(|m| any_at(&m.2, &X_TALKS)) {
        let v = ytd(&unpacked(z, m)?, &["dmConversation", "name", "conversationId", "messages", "messageCreate", "senderId", "createdAt", "text"])?;
        for c in list(&v).iter().map(|c| &c["dmConversation"]) {
            let chat = word(or(&c["name"], &c["conversationId"]));
            for m in list(&c["messages"]).iter().map(|m| &m["messageCreate"]).filter(|m| word(&m["senderId"]) == me) { found.messages.extend(message(when(&m["createdAt"]), unlinked(&word(&m["text"])), named(&chat, "X"))) }
        }
    }
    Ok(found)
}

/// Its messages hold both sides, so the owner is the name in every one of them (the account's own, from its statistics, when
/// the export has them). Comments are all its own.
fn reddit(files: &HashMap<String, String>) -> Read_<Found> {
    let rows = |name: &str| Csv::new(files.get(name).map_or("", String::as_str));
    let messages = || rows("messages.csv").chain(rows("messages_archive.csv"));
    let mut owner = rows("statistics.csv").filter(|r| matches!(&r.get("statistic").to_lowercase()[..], "account name" | "username")).last().map(|r| r.get("value").to_string()).unwrap_or_default();
    let any = messages().next();
    if owner.is_empty() && let Some(first) = &any {
        let mut common: BTreeSet<String> = [first.get("from"), first.get("to")].iter().filter(|n| !n.is_empty()).map(|n| n.to_string()).collect();
        for r in messages() { common.retain(|n| n == r.get("from") || n == r.get("to")); }
        if common.len() == 1 { owner = common.pop_first().unwrap_or_default() }
    }
    let on = |r: &Row, date: &str| when(&r.get(date).into());
    let mut out = Vec::new();
    for r in messages().filter(|r| !owner.is_empty() && r.get("from") == owner) { out.extend(message(on(&r, "date"), r.get("body"), named(r.get("to"), named(r.get("subject"), "Reddit")))) }
    for r in rows("comments.csv") { let to = r.get("subreddit"); out.extend(message(on(&r, "date"), r.get("body"), &if to.is_empty() { "Reddit comments".into() } else { format!("r/{to}") })) }
    for r in rows("chat_history.csv").filter(|r| !owner.is_empty() && r.get("username") == owner) { out.extend(message(on(&r, "created_at"), r.get("message"), named(r.get("channel_url"), "Reddit chat"))) }
    if out.is_empty() && any.is_some() && owner.is_empty() { return Err("It can't tell which of these messages are yours. Drop the whole Reddit export (the .zip).".into()) }
    Ok(Found { platform: "reddit", label: "Reddit export".into(), owner, messages: out, senders: None })
}

const TELEGRAM: [&str; 13] = ["personal_information", "user_id", "first_name", "last_name", "chats", "list", "name", "messages", "type", "from_id", "date_unixtime", "date", "text"];

fn telegram(v: &Value, known: &HashSet<String>) -> Read_<Found> {
    let info = &v["personal_information"];
    let me = word(&info["user_id"]);
    let chats = match &v["chats"]["list"] { Value::Null if v.get("messages").is_some() => std::slice::from_ref(v), l => list(l) };       // one chat, exported on its own
    let ids: HashSet<String> = if me.is_empty() { known.iter().map(|i| format!("user{i}")).collect() } else { [format!("user{me}")].into() };
    if ids.is_empty() { return Err("This Telegram chat was exported on its own, so it can't tell which messages are yours. Export all your data from Telegram Desktop instead, or add your Telegram account first.".into()) }
    let mut out = Vec::new();
    for c in chats {
        let chat = word(&c["name"]);
        for (_, at, said) in list(&c["messages"]).iter().filter_map(said).filter(|m| ids.contains(m.0)) { out.extend(message(at, said, named(&chat, "Telegram"))) }
    }
    let shown = format!("{} {}", word(&info["first_name"]), word(&info["last_name"])).trim().to_string();
    Ok(Found { platform: "telegram", label: "Telegram export".into(), owner: if shown.is_empty() { me } else { shown }, messages: out, senders: None })
}

// ── WhatsApp ──

/// The mark that says which way text goes: some phones put it before a line.
const WAY: char = '\u{200e}';

/// How a message begins in a chat: 31/12/2023, 21:41 - , or [12/31/23, 9:41:05 PM] on an iPhone. The two first numbers, the
/// year, the hour and the minute, and where what comes after begins.
fn whatsapp_line(line: &str) -> Option<([u32; 5], usize)> {
    let whole = line;
    let line = line.strip_prefix(WAY).unwrap_or(line);
    let mut at = line.strip_prefix('[').unwrap_or(line);
    fn number(at: &mut &str, most: usize) -> Option<(u32, usize)> { let n = at.bytes().take(most).take_while(u8::is_ascii_digit).count(); let v = at[..n].parse().ok()?; *at = &at[n..]; Some((v, n)) }
    fn skip(at: &mut &str, any: &[char]) -> bool { match at.strip_prefix(any) { Some(r) => { *at = r; true } None => false } }
    let (a, _) = number(&mut at, 2)?;
    if !skip(&mut at, &['/', '.']) { return None }
    let (b, _) = number(&mut at, 2)?;
    if !skip(&mut at, &['/', '.']) { return None }
    let (y, long) = number(&mut at, 4).filter(|y| y.1 > 1)?;
    skip(&mut at, &[',']);
    if !skip(&mut at, &[' ']) { return None }
    let (hour, _) = number(&mut at, 2)?;
    if !skip(&mut at, &[':', '.']) { return None }
    let (minute, _) = number(&mut at, 2).filter(|m| m.1 == 2)?;
    // The seconds, when it says them.
    if at.starts_with([':', '.']) && at.as_bytes().get(1..3).is_some_and(|s| s.iter().all(u8::is_ascii_digit)) { at = &at[3..] }
    // What a message starts after: the bracket's end, a dash or a colon, and always a space.
    let begins = |at: &str| { let at = at.strip_prefix(']').unwrap_or(at); [" - ", ": ", " "].iter().find_map(|s| at.strip_prefix(s)).map(|r| whole.len() - r.len()) };
    let said = |hour, from| Some(([a, b, if long == 2 { y + 2000 } else { y }, hour, minute], from));
    // AM or PM, with dots and spaces in it or not.
    let spaced = |s: &'_ str| s.chars().next().filter(|c| c.is_whitespace()).map_or(0, char::len_utf8);
    let mut half = &at[spaced(at)..];
    let first = half.chars().next();
    if skip(&mut half, &['a', 'A', 'p', 'P']) {
        skip(&mut half, &['.']);
        half = &half[spaced(half)..];
        if skip(&mut half, &['m', 'M']) {
            skip(&mut half, &['.']);
            if let Some(from) = begins(half) { return said(hour % 12 + if matches!(first, Some('p' | 'P')) { 12 } else { 0 }, from) }
        }
    }
    said(hour, begins(at)?)
}

/// What stands there for something that isn't words.
fn left_out(said: &str) -> bool {
    let s = said.strip_prefix(WAY).unwrap_or(said).to_lowercase();
    matches!(&s[..], "<media omitted>" | "this message was deleted" | "you deleted this message" | "missed voice call" | "missed video call" | "null" | "<this message was edited>")
        || s.strip_suffix(" omitted").is_some_and(|w| matches!(w, "image" | "video" | "audio" | "sticker" | "gif" | "document"))
        || s.strip_prefix("<attached: ").is_some_and(|r| r.ends_with('>') && !r.contains('\n'))
}

/// A time as the clock of this computer shows it, in seconds since 1970. One the clocks skip in spring is an hour on, and of
/// the two it can be in autumn it is the first.
fn here(day: NaiveDate, hour: u32, minute: u32) -> Option<f64> {
    let t = day.and_hms_opt(hour, minute, 0)?;
    let to = |t| { let t = Local.from_local_datetime(&t); Some(t.earliest()?.timestamp().min(t.latest()?.timestamp()) as f64) };
    to(t).or_else(|| Some(to(t - TimeDelta::hours(3))? + 10800.0))
}

/// A chat, with every sender's messages: which of them is the owner, a chat cannot say.
pub fn whatsapp(s: &str, chat: &str) -> Read_<Found> {
    let s = s.replace(['\u{202f}', '\u{a0}'], " ").replace("\r\n", "\n");
    let mut all: Vec<([u32; 5], String)> = Vec::new();
    for line in s.split(['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}']) {
        // A message on several lines goes on until the next one begins.
        match (whatsapp_line(line), all.last_mut()) { (Some((at, from)), _) => all.push((at, line[from..].replace(WAY, ""))), (None, Some(last)) => { last.1.push('\n'); last.1 += line } _ => {} }
    }
    if all.is_empty() { return Err("This is not a WhatsApp chat export.".into()) }
    // 31/12 or 12/31: whichever of the two numbers goes past 12 somewhere is the day.
    let day_first = !all.iter().any(|(n, _)| n[1] > 12) || all.iter().any(|(n, _)| n[0] > 12);
    let mut senders = Senders::new();
    for ([a, b, year, hour, minute], said) in all {
        // The chat's own news says nobody's name: someone joined, the number changed.
        let (first, _) = said.split_once('\n').unwrap_or((&said, ""));
        let Some(i) = first.find(": ") else { continue };
        let (who, said) = (said[..i].trim(), said[i + 2..].trim());
        if said.is_empty() || left_out(said) { continue }
        let (day, month) = if day_first { (a, b) } else { (b, a) };
        let Some(ts) = NaiveDate::from_ymd_opt(year as i32, month, day).and_then(|d| here(d, hour, minute)) else { continue };
        senders.entry(who.into()).or_default().push(Message { ts, text: said.into(), chat: chat.into() });
    }
    Ok(Found { platform: "whatsapp", label: format!("WhatsApp chat: {chat}"), senders: Some(senders), ..Found::default() })
}

fn chat_name(file: &str) -> &str {
    let base = last(file);
    let base = base.rsplit_once('.').map_or(base, |(b, _)| if b.is_empty() { base } else { b });
    named(["WhatsApp Chat with ", "WhatsApp Chat - "].iter().find_map(|s| base.strip_prefix(s)).unwrap_or(base).trim(), "WhatsApp")
}

/// Which sender is the owner across WhatsApp chats: the one name in all of them, or a name the app knows is theirs. Nobody
/// when it can't tell, and none of them is used.
pub fn whatsapp_owner(chats: &[&[String]], known: &HashSet<String>) -> String {
    let Some(first) = chats.first() else { return String::new() };
    let mut common = first.iter().filter(|n| chats.iter().all(|c| c.contains(n)));
    if chats.len() > 1 && let Some(one) = common.next() && common.next().is_none() { return one.clone() }
    let mut hits: Vec<&String> = chats.iter().copied().flatten().filter(|n| known.contains(*n)).collect();
    hits.sort();
    hits.dedup();
    if hits.len() == 1 { hits[0].clone() } else { String::new() }
}

// ── Which it is ──

/// What is in a file dropped in: one, or several for a zip of WhatsApp chats.
pub fn read(path: &Path, name: &str, known: &Known) -> Read_<Vec<Found>> {
    let nobody = HashSet::new();
    let known = |on: &str| known.get(on).unwrap_or(&nobody);
    let mut f = fs::File::open(path).map_err(broke)?;
    let mut head = [0; 4];
    let n = f.read(&mut head).map_err(broke)?;
    match ZipArchive::new(BufReader::new(fs::File::open(path).map_err(broke)?)) {
        Ok(mut z) => return zipped(&mut z, name, &known).map(|all| all.into_iter().collect()),
        Err(_) if head[..n].starts_with(b"PK") => return Err("It is a .zip that is cut short or damaged. Download it again.".into()),
        Err(_) => {}
    }
    let mut raw = head[..n].to_vec();
    f.take(MOST - n as u64).read_to_end(&mut raw).map_err(broke)?;
    let s = decoded(raw);
    let low = name.to_lowercase();
    if low.ends_with(".json") {
        let v = json(&s, &[])?;
        if v.get("participants").is_some() && v.get("messages").is_some() { return Ok(vec![instagram_threads(&[v], "", known("instagram"))?]) }
        if v.get("personal_information").is_some() || v.get("chats").is_some() || matches!(v["type"].as_str(), Some("personal_chat" | "private_group" | "private_supergroup")) { return Ok(vec![telegram(&v, known("telegram"))?]) }
        if v[0].get("Contents").is_some() || v[0].get("ID").is_some() {
            return Ok(vec![Found { platform: "discord", label: "Discord messages".into(), messages: list(&v).iter().filter_map(|r| message(when(&r["Timestamp"]), &word(&r["Contents"]), "Discord")).collect(), ..Found::default() }]);
        }
        if find(&v, &["ChatHistory", "Chat History"]).is_some() { return Ok(vec![tiktok(&v)?]) }
        if v.is_object() { return Ok(vec![snapchat(&v)?]) }
    }
    if low.ends_with(".csv") { return Ok(vec![reddit(&HashMap::from([(last(&low).into(), s)]))?]) }
    if low.ends_with(".js") { return Err("Drop the whole X archive (the .zip): the account it is from is in another file in it.".into()) }
    if low.ends_with(".txt") { return Ok(vec![if s.contains("Chat History with") && s.contains("Content:") { tiktok_text(&s) } else { whatsapp(&s, chat_name(name)) }?]) }
    Err(stranger(name))
}

fn zipped<'a>(z: &mut Zip, name: &str, known: &impl Fn(&str) -> &'a HashSet<String>) -> Read_<Vec<Found>> {
    let all = members(z);
    let first = |is: &dyn Fn(&str) -> bool| all.iter().find(|m| is(&m.2));
    if first(&a_channel).is_some() { return Ok(vec![discord(z, &all)?]) }
    if first(&a_thread).is_some() { return Ok(vec![instagram(z, &all, known("instagram"))?]) }
    if first(&|l| any_at(l, &X_TALKS)).is_some() { return Ok(vec![x(z, &all)?]) }
    if let Some(m) = first(&|l| at(l, "chat_history.json")) { let s = unpacked(z, m)?; return Ok(vec![snapchat(&json(&s, &[])?)?]) }
    if let Some(m) = first(&|l| any_at(l, &["user_data.json", "user_data_tiktok.json"])) { let s = unpacked(z, m)?; return Ok(vec![tiktok(&json(&s, &[])?)?]) }
    if let Some(m) = first(&|l| any_at(l, &["user_data.txt", "user_data_tiktok.txt"])) { return Ok(vec![tiktok_text(&unpacked(z, m)?)?]) }
    if let Some(m) = first(&|l| at(l, "result.json")) { let s = unpacked(z, m)?; return Ok(vec![telegram(&json(&s, &TELEGRAM)?, known("telegram"))?]) }
    let tables: HashMap<String, String> = all.iter().filter(|m| any_at(&m.2, &REDDIT)).map(|m| Ok((last(&m.2).to_string(), unpacked(z, m)?))).collect::<Read_<_>>()?;
    if !tables.is_empty() { return Ok(vec![reddit(&tables)?]) }
    let mut chats = Vec::new();
    for m in all.iter().filter(|m| m.2.ends_with(".txt")) { chats.extend(whatsapp(&unpacked(z, m)?, chat_name(if m.1.ends_with("_chat.txt") { name } else { &m.1 }))) }
    if chats.is_empty() { Err(stranger(name)) } else { Ok(chats) }
}
