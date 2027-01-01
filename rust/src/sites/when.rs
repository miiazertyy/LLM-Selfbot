//! When something was said, as a page tells it, and what a message is known by: the same every time a chat is read, so that the
//! chat log never has one twice (runner_core.js has the same).
use crate::{clock, py};
use chrono::{DateTime, Datelike, Days, FixedOffset, NaiveDate, NaiveTime};
use icu_normalizer::DecomposingNormalizerBorrowed;
use regex_lite::Regex;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, sync::LazyLock};

type Here = DateTime<FixedOffset>;

/// The day it is here at that moment, as 2027-01-31.
pub fn day(at: f64) -> String { clock::local(at as i64).format("%Y-%m-%d").to_string() }

const MONTHS: [[&str; 2]; 12] = [["jan", "janv"], ["feb", "fevr"], ["mar", "mars"], ["apr", "avr"], ["may", "mai"], ["jun", "juin"], ["jul", "juil"], ["aug", "aout"], ["sep", "sept"], ["oct", "oct"], ["nov", "nov"], ["dec", "dec"]];
const WEEK: [[&str; 2]; 7] = [["sun", "dim"], ["mon", "lun"], ["tue", "mar"], ["wed", "mer"], ["thu", "jeu"], ["fri", "ven"], ["sat", "sam"]];

static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d{1,2})[:h](\d{2})(?:\s*([ap])\.?\s?m\.?)?").expect("a pattern"));
static TIME_IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{1,2}[:h]\d{2}(\s*[ap]m)?").expect("a pattern"));

/// The day a label over some messages names: "Today", "Monday", "Sep 28", "September 28, 2025", "28/09/2025", with a time in it
/// or not. `month_first`: as Americans write one.
pub fn day_of(label: &str, now: Here, month_first: bool) -> Option<NaiveDate> {
    let v: String = DecomposingNormalizerBorrowed::new_nfkd().normalize(&label.to_lowercase()).chars().filter(|c| !matches!(c, '\u{300}'..='\u{36f}')).map(|c| if matches!(c, '‘' | '’') { '\'' } else { c }).collect();
    let v = py::one_spaced(&TIME_IN.replace_all(&v, " ").replace([',', '.'], " "));
    let (today, ago) = (now.date_naive(), |n: u64| now.date_naive().checked_sub_days(Days::new(n)));
    match &*v { "" => return None, "today" | "aujourd'hui" | "aujourdhui" => return Some(today), "yesterday" | "hier" => return ago(1), _ => {} }
    if !v.contains(|c: char| c.is_ascii_digit()) {
        let i = (0..2).find_map(|lang| WEEK.iter().position(|w| v.starts_with(w[lang])))?;
        return (1..=7).filter_map(ago).find(|d| d.weekday().num_days_from_sunday() as usize == i)
    }
    let parts: Option<Vec<i32>> = v.split(['/', '-']).map(|p| p.parse().ok().filter(|_| matches!(p.len(), 1 | 2 | 4))).collect();
    let (mut y, mut m, mut d) = (0, 0, 0);
    match parts.as_deref() {
        Some([a, b, c]) if *a > 999 && v.contains('-') => (y, m, d) = (*a, *b, *c),
        Some([a, b, rest @ ..]) if rest.len() < 2 && v.contains('/') => {
            (m, d) = if month_first != (*(if month_first { a } else { b }) > 12) { (*a, *b) } else { (*b, *a) };
            y = rest.first().map_or(0, |y| if *y < 100 { 2000 + y } else { *y });
        }
        _ => for w in v.split(' ') {
            let number = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            if w.starts_with(|c: char| c.is_ascii_lowercase()) { if m == 0 && let Some(i) = MONTHS.iter().position(|n| n.iter().any(|n| w.starts_with(n))) { m = i as i32 + 1 } }
            else if w.len() == 4 && number == w { y = w.parse().unwrap_or(0) }
            else if matches!(number.len(), 1 | 2) && matches!(&w[number.len()..], "" | "st" | "nd" | "rd" | "th" | "er") { d = number.parse().unwrap_or(0) }
        },
    }
    if m == 0 || d == 0 { return None }
    let of = |y| NaiveDate::from_ymd_opt(y, m.try_into().ok()?, d.try_into().ok()?);
    if y != 0 { return of(y) }
    // Without a year it is the last one there was.
    of(today.year()).filter(|d| *d <= today).or_else(|| of(today.year() - 1))
}

/// The moment a label names, in thousandths of a second: "21:43" alone is today, "Yesterday 9:41 PM" the day before.
pub fn moment(label: &str, now: Here, month_first: bool) -> Option<i64> {
    let t = TIME.captures(label)?;
    let (mut h, min) = (t[1].parse::<u32>().ok()?, t[2].parse::<u32>().ok()?);
    if let Some(half) = t.get(3) { h = h % 12 + if half.as_str().eq_ignore_ascii_case("p") { 12 } else { 0 } }
    let time = NaiveTime::from_hms_opt(h, min, 0)?;
    let alone = label.replacen(&t[0], "", 1).chars().all(|c| matches!(c, ',' | '.') || c.is_whitespace());
    let day = if alone { now.date_naive() } else { day_of(label, now, month_first)? };
    let at = clock::from_local(day.and_time(time))?;
    // One that is still to come was yesterday's.
    Some((if alone && at > now.timestamp() + 60 { at - 86400 } else { at }) * 1000)
}

/// What was read of a chat, each with what it is known by: the chat, the day, whose it is, its words, and which of the same that day.
pub fn keyed(chat: &str, raw: &[Value], begin: &str, month_first: bool) -> Vec<Value> {
    let now = clock::local(clock::now() as i64);
    let named = |m: &Value| match py::int(&m["at"]).filter(|n| *n != 0) { Some(at) => Some(clock::local(at.div_euclid(1000)).date_naive()), None => day_of(m["day"].as_str().unwrap_or(""), now, month_first) };
    let mut day = raw.iter().find_map(|m| day_of(m["day"].as_str().unwrap_or(""), now, month_first)).unwrap_or(now.date_naive());
    let mut seen: HashMap<String, u32> = HashMap::new();
    raw.iter().map(|m| {
        day = named(m).unwrap_or(day);
        let (text, kind, mine) = (py::text_or_empty(&m["text"]), py::text_or_empty(&m["kind"]), py::truthy(&m["mine"]));
        let body = if text.is_empty() { format!("[{}]", if kind.is_empty() { "message" } else { &kind }) } else { text };
        let base = format!("{chat}|{day}|{}|{body}", i32::from(mine));
        let n = seen.entry(base.clone()).or_default();
        *n += 1;
        let list = |k: &str| if m[k].is_array() { m[k].clone() } else { json!([]) };
        let mut one = json!({ "key": format!("{begin}{}", &format!("{:x}", Sha1::digest(format!("{base}|{n}")))[..24]), "mine": mine, "text": py::text_or_empty(&m["text"]), "kind": kind, "day": day.to_string(), "at": py::int(&m["at"]).unwrap_or(0), "links": list("links") });
        // Left out where the page doesn't say: none is something else, and would take away the ones that are known.
        if m["reactions"].is_array() { one["reactions"] = m["reactions"].clone() }
        // Where it is on the page, who sent it in a group, and what it answers.
        for k in ["media", "idx", "author", "title", "quote"] { if py::truthy(&m[k]) || k == "idx" && m[k].is_number() { one[k] = m[k].clone() } }
        one
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(t: &str) -> Here { DateTime::parse_from_rfc3339(t).unwrap() }

    #[test]
    fn a_day() {
        let now = at("2026-10-15T10:00:00-05:00");       // a Thursday
        for (label, first, day) in [
            ("Today", true, "2026-10-15"), ("Aujourd’hui", true, "2026-10-15"), ("Yesterday 9:41 PM", true, "2026-10-14"), ("hier, 21h43", true, "2026-10-14"), ("Monday", true, "2026-10-12"), ("Thursday", true, "2026-10-08"), ("mardi", true, "2026-10-13"),
            ("Sep 28", true, "2026-09-28"), ("September 28, 2025", true, "2025-09-28"), ("28 sept. 2025", false, "2025-09-28"), ("Dec 3", true, "2025-12-03"), ("1er août", false, "2026-08-01"), ("3rd Feb", true, "2026-02-03"),
            ("28/09/2025", false, "2025-09-28"), ("28/09/2025", true, "2025-09-28"), ("09/08/25", true, "2025-09-08"), ("09/08/25", false, "2025-08-09"), ("2026-02-09", true, "2026-02-09"), ("9/8", true, "2026-09-08"),
        ] { assert_eq!(day_of(label, now, first).map(|d| d.to_string()).as_deref(), Some(day), "{label}") }
        for label in ["", "21:43", "hello", "30/02/2026", "32 Jan", "room 9"] { assert_eq!(day_of(label, now, true), None, "{label}") }
    }

    #[test]
    fn what_it_is_known_by() {
        let m = |text: &str, mine: bool, at: i64| json!({ "idx": 0, "text": text, "mine": mine, "at": at, "kind": "", "links": [], "media": [] });
        let day = 1_790_000_000_000;
        let all = [m("hey", false, day), m("hey", false, day + 9), m("hey", true, day + 99)];
        let (one, two) = (keyed("rd_max", &all, "r", true), keyed("rd_max", &all[..2], "r", true));
        assert_eq!((&one[0]["key"], &one[1]["key"]), (&two[0]["key"], &two[1]["key"]));
        assert!(one[0]["key"] != one[1]["key"] && one[1]["key"] != one[2]["key"]);
        let (key, d) = (one[0]["key"].as_str().unwrap(), when_day(day));
        assert_eq!(key, format!("r{}", &format!("{:x}", Sha1::digest(format!("rd_max|{d}|0|hey|1")))[..24]));
        assert_eq!(keyed("rd_max", &[json!({ "kind": "photo", "day": "Sep 28, 2025" })], "r", true)[0]["day"], "2025-09-28");
    }
    fn when_day(ms: i64) -> String { super::day(ms as f64 / 1000.0) }
}
