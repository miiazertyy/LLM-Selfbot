//! What Python does with values and files, where an answer or a file depends on it.
use icu_properties::{CodePointMapData, props::GeneralCategory};
use serde::Serialize;
use serde_json::{Map, Value, ser::{Formatter, Serializer}};
use std::io;

/// `str(value)`.
pub fn text(v: &Value) -> String {
    match v { Value::Null => "None".into(), Value::String(s) => s.clone(), Value::Bool(b) => if *b { "True".into() } else { "False".into() }, v => v.to_string() }
}

/// `str(value or "")`, and nothing for None.
pub fn text_or_empty(v: &Value) -> String { if truthy(v) { text(v) } else { String::new() } }

/// `bool(value)`.
pub fn truthy(v: &Value) -> bool {
    match v { Value::Null => false, Value::Bool(b) => *b, Value::String(s) => !s.is_empty(), Value::Array(a) => !a.is_empty(), Value::Object(o) => !o.is_empty(), Value::Number(n) => n.as_f64() != Some(0.0) }
}

fn number(v: &Value) -> Option<f64> { match v { Value::Bool(b) => Some(*b as u8 as f64), v => v.as_f64() } }

/// `a == b`: 1, 1.0 and True are the same there.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, a)| b.get(k).is_some_and(|b| same(a, b))),
        // IDs are too long for a float to tell two of them apart.
        (Value::Number(x), Value::Number(y)) if x == y => true,
        (Value::Number(x), Value::Number(y)) if !x.is_f64() && !y.is_f64() => false,
        _ => match (number(a), number(b)) { (Some(x), Some(y)) => x == y, _ => a == b },
    }
}

/// Only its first letter made big.
pub fn big_first(s: &str) -> String { let mut c = s.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) }

/// `s.capitalize()`.
pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c.as_str().to_lowercase().chars()).collect())
}

/// `json.dumps(value, ensure_ascii=False)`, with its spaces: what a model reads, and what is written down for undoing.
pub fn line(v: &Value) -> String {
    struct Spaced;
    impl Formatter for Spaced {
        fn begin_array_value<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> { if first { Ok(()) } else { w.write_all(b", ") } }
        fn begin_object_key<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> { if first { Ok(()) } else { w.write_all(b", ") } }
        fn begin_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> { w.write_all(b": ") }
    }
    let mut out = Vec::new();
    let _ = v.serialize(&mut Serializer::with_formatter(&mut out, Spaced));
    String::from_utf8(out).unwrap_or_default()
}

/// The object in what a model wrote, whatever it wrote around it.
pub fn object_in(text: &str) -> Option<Map<String, Value>> { serde_json::from_str(text.get(text.find('{')?..=text.rfind('}')?)?).ok() }

/// Anything as a number, the way float() takes it.
pub fn float(v: &Value) -> Option<f64> { match v { Value::Bool(b) => Some(*b as u8 as f64), Value::String(s) => s.trim().parse().ok(), v => v.as_f64() } }

/// `int(value)`, of one that fits.
pub fn int(v: &Value) -> Option<i64> {
    match v {
        Value::String(s) => s.trim().parse().ok(),
        v => v.as_i64().or_else(|| float(v).filter(|f| f.abs() < 9e18).map(|f| f as i64)),
    }
}

/// `round(x, n)`.
pub fn rounded(x: f64, n: usize) -> f64 { format!("{x:.n$}").parse().unwrap_or(x) }

/// `repr(value)`.
pub fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
            let inside: String = s.chars().map(|c| match c {
                '\\' => "\\\\".into(), '\n' => "\\n".into(), '\r' => "\\r".into(), '\t' => "\\t".into(),
                c if c == q => format!("\\{c}"), c if c.is_control() => format!("\\x{:02x}", c as u32), c => c.to_string(),
            }).collect();
            format!("{q}{inside}{q}")
        }
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", repr(&k.as_str().into()), repr(v))).collect::<Vec<_>>().join(", ")),
        v => text(v),
    }
}

/// What the system said, as Python tells it: "[Errno 111] Connection refused".
pub fn os_error(e: &io::Error) -> String {
    let (Some(n), text) = (e.raw_os_error(), e.to_string()) else { return e.to_string() };
    let text = text.rsplit_once(" (os error").map_or(&*text, |(t, _)| t).trim_end().trim_end_matches('.');
    format!("[{} {n}] {text}", if cfg!(windows) { "WinError" } else { "Errno" })
}

/// `urllib.parse.quote(s, safe)`.
pub fn quote(s: &str, safe: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() { if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) { out.push(b as char) } else { out += &format!("%{b:02X}") } }
    out
}

/// `urllib.parse.unquote(s)`.
pub fn unquote(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        let two = b.get(i + 1..i + 3).filter(|t| b[i] == b'%' && t.iter().all(u8::is_ascii_hexdigit)).and_then(|t| u8::from_str_radix(std::str::from_utf8(t).ok()?, 16).ok());
        out.push(two.unwrap_or(b[i]));
        i += if two.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `s[:n]`.
pub fn cut(s: &str, n: usize) -> &str { s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i]) }

/// `re.sub(r"\s+", " ", s).strip()`.
pub fn one_spaced(s: &str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ") }

/// `json.dumps(value, indent=2)`: anything past ASCII as \u, so a file stays the same whichever app wrote it.
pub fn json(v: &Value) -> String {
    let mut out = String::new();
    for c in serde_json::to_string_pretty(v).unwrap_or_default().chars() {
        if c.is_ascii() { out.push(c) } else { for u in c.encode_utf16(&mut [0; 2]) { out += &format!("\\u{u:04x}") } }
    }
    out
}

/// A text file as Python reads it: any end of line is \n, and a byte that is not text is one odd character.
pub fn read(path: &std::path::Path) -> Option<String> {
    let s = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    Some(if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n") } else { s })
}

/// What Python's `\w` takes: letters and numbers of any alphabet, and `_`. Rust also calls a vowel written as a mark a letter.
pub fn letter(c: char) -> bool {
    if c.is_ascii() { return c.is_ascii_alphanumeric() || c == '_' }
    c.is_alphanumeric() && !matches!(kind(c), GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::OtherSymbol)
}
/// And its `\d`: 0 to 9, in any script.
pub fn digit(c: char) -> bool { if c.is_ascii() { c.is_ascii_digit() } else { kind(c) == GeneralCategory::DecimalNumber } }
fn kind(c: char) -> GeneralCategory { CodePointMapData::<GeneralCategory>::new().get(c) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn values() {
        assert!(same(&json!({ "a": [1, true], "b": 2 }), &json!({ "b": 2.0, "a": [1.0, 1] })));
        assert!(!same(&json!(123456789012345678u64), &json!(123456789012345679u64)));
        assert!(!same(&json!("1"), &json!(1)) && !same(&json!(null), &json!(0)));
        assert_eq!((capitalize("max DM words"), capitalize("")), ("Max dm words".into(), String::new()));
        assert_eq!((text(&json!(true)), text_or_empty(&json!(null)), text_or_empty(&json!(0))), ("True".into(), String::new(), String::new()));
    }
    #[test]
    fn as_python_writes_it() {
        for (v, want) in [(json!("a"), "'a'"), (json!("it's"), "\"it's\""), (json!("'\""), r#"'\'"'"#), (json!("a\\b\n\u{1}é"), r"'a\\b\n\x01é'"), (json!([5, null, true]), "[5, None, True]"), (json!({ "a": 1.0 }), "{'a': 1.0}")] { assert_eq!(repr(&v), want); }
        assert_eq!([rounded(12.349, 1), rounded(0.25, 1), rounded(0.35, 1), rounded(-1.05, 1)], [12.3, 0.2, 0.3, -1.1]);
    }
    #[test]
    fn in_a_line() {
        assert_eq!(line(&json!({ "b": "é\"", "a": [1, 0.5, null, []], "c": {} })), r#"{"b": "é\"", "a": [1, 0.5, null, []], "c": {}}"#);
        assert_eq!((cut("é🙂a", 2), cut("é", 2), one_spaced(" a \n b ")), ("é🙂", "é", "a b".into()));
    }
    #[test]
    fn dumps() {
        assert_eq!(super::json(&json!({ "b": "é🙂", "a": [1, 0.35, null], "c": {} })), "{\n  \"b\": \"\\u00e9\\ud83d\\ude42\",\n  \"a\": [\n    1,\n    0.35,\n    null\n  ],\n  \"c\": {}\n}");
    }
}
