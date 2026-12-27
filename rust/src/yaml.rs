//! config.yaml and the personas' files, read and written so that the Python app reads the same: its YAML is the older 1.1,
//! where `yes`, `on`, `010` and `1:30` are not text. Comments don't survive a write there, and don't here.
use saphyr_parser::{Event, Parser, ScalarStyle};
use regex_lite::Regex;
use serde_json::{Map, Number, Value};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::SystemTime};

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(INT, r"^(?:[-+]?0b[0-1_]+|[-+]?0[0-7_]+|[-+]?(?:0|[1-9][0-9_]*)|[-+]?0x[0-9a-fA-F_]+|[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+)$");
re!(FLOAT, r"^(?:[-+]?(?:[0-9][0-9_]*)\.[0-9_]*(?:[eE][-+][0-9]+)?|\.[0-9][0-9_]*(?:[eE][-+][0-9]+)?|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$");
re!(DATE, r"^\d\d\d\d-\d\d?-\d\d?(?:(?:[Tt]|[ \t]+)\d.*)?$");

/// A plain word as Python takes it. None: it is text.
fn plain(s: &str) -> Option<Value> {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Some(Value::Null),
        "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => return Some(true.into()),
        "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => return Some(false.into()),
        _ => {}
    }
    if !s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.')) { return None }
    let bare = s.replace('_', "");
    let (minus, digits) = match bare.strip_prefix('-') { Some(d) => (true, d), None => (false, bare.strip_prefix('+').unwrap_or(&bare)) };
    if INT.is_match(s) {
        let n = if let Some(b) = digits.strip_prefix("0b") { i128::from_str_radix(b, 2).ok() }
            else if let Some(x) = digits.strip_prefix("0x") { i128::from_str_radix(x, 16).ok() }
            else if digits.contains(':') { digits.split(':').try_fold(0i128, |n, p| n.checked_mul(60)?.checked_add(p.parse().ok()?)) }
            else if digits.len() > 1 && digits.starts_with('0') { i128::from_str_radix(digits, 8).ok() }
            else { digits.parse().ok() };
        // A number too long to hold stays as it is written.
        return n.map(|n| if minus { -n } else { n }).and_then(Number::from_i128).map(Value::Number);
    }
    if !FLOAT.is_match(s) || digits.starts_with(".i") || digits.starts_with(".I") || digits.starts_with(".n") || digits.starts_with(".N") { return None }
    let f = digits.split(':').try_fold(0f64, |n, p| Some(n * 60.0 + format!("0{p}").parse::<f64>().ok()?))?;
    Number::from_f64(if minus { -f } else { f }).map(Value::Number)
}

enum Open { List(Vec<Value>, usize), Map { map: Map<String, Value>, under: Vec<Value>, key: Option<(String, bool)>, anchor: usize } }

/// The three other ends of a line YAML 1.1 has, as the Python app reads them: what is around one is only layout.
fn old_breaks(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains(['\u{85}', '\u{2028}', '\u{2029}']) { return text.into() }
    let mut out = String::with_capacity(text.len());
    let mut after = false;
    for c in text.chars() {
        let end = matches!(c, '\u{2028}' | '\u{2029}');
        if end {
            out.truncate(out.trim_end_matches([' ', '\t']).len());
            // At the very start of a line the parser would take it for the end of the text it is in.
            if out.ends_with('\n') { out.push_str(&" ".repeat(40)) }
        } else if after && matches!(c, ' ' | '\t') { continue }
        out.push(if c == '\u{85}' { '\n' } else { c });
        after = end;
    }
    out.into()
}

pub fn parse(text: &str) -> Result<Value, String> {
    let text = old_breaks(text);
    let mut stack: Vec<Open> = Vec::new();
    let mut anchors: HashMap<usize, Value> = HashMap::new();
    for e in Parser::new_from_str(text.trim_start_matches('\u{feff}')) {
        let (e, at) = e.map_err(|e| e.to_string())?;
        let (v, anchor, key) = match e {
            Event::Scalar(s, style, anchor, tag) => {
                let word = style == ScalarStyle::Plain && tag.is_none_or(|t| t.suffix != "str");
                let v = if word { plain(&s) } else { None };
                (v.unwrap_or_else(|| s.to_string().into()), anchor, Some((s.to_string(), word && s == "<<")))
            }
            Event::Alias(a) => (anchors.get(&a).cloned().ok_or("an alias to nothing")?, 0, None),
            Event::SequenceStart(a, _) => { stack.push(Open::List(Vec::new(), a)); continue }
            Event::MappingStart(a, _) => { stack.push(Open::Map { map: Map::new(), under: Vec::new(), key: None, anchor: a }); continue }
            Event::SequenceEnd => { let Some(Open::List(l, a)) = stack.pop() else { return Err("a list that never began".into()) }; (Value::Array(l), a, None) }
            Event::MappingEnd => {
                let Some(Open::Map { map, under, anchor, .. }) = stack.pop() else { return Err("a table that never began".into()) };
                if under.is_empty() { (Value::Object(map), anchor, None) } else {
                    let mut all = Map::new();
                    for m in under.iter().rev() { for (k, v) in m.as_object().into_iter().flatten() { all.insert(k.clone(), v.clone()); } }
                    for (k, v) in map { all.insert(k, v); }
                    (Value::Object(all), anchor, None)
                }
            }
            _ => continue,
        };
        if anchor > 0 { anchors.insert(anchor, v.clone()); }
        match stack.last_mut() {
            None => return Ok(v),
            Some(Open::List(l, _)) => l.push(v),
            Some(Open::Map { map, under, key: k, .. }) => match k.take() {
                None => *k = Some(key.or_else(|| v.as_str().map(|s| (s.to_string(), false))).ok_or_else(|| format!("line {}: a name can't be a list or a table", at.start.line()))?),
                Some((_, true)) => match v { Value::Array(l) => under.extend(l), v => under.push(v) },
                Some((k, _)) => { map.insert(k, v); }
            },
        }
    }
    Ok(Value::Null)
}

/// Text that needs no quotes to be read as itself.
fn bare(s: &str) -> bool {
    let first = s.chars().next();
    first.is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '(' | '_' | '$' | '^' | '+' | ';') || !c.is_ascii())
        && !s.ends_with([' ', ':']) && !s.contains(": ") && !s.contains(" #") && s != "=" && s != "<<"
        && s.chars().all(shows) && plain(s).is_none() && !INT.is_match(s) && !FLOAT.is_match(s) && !DATE.is_match(s)
}

/// A character that can stand in the file as it is.
fn shows(c: char) -> bool { !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}' | '\u{a0}') }

fn word(s: &str, out: &mut String) {
    if bare(s) { return out.push_str(s) }
    if s.chars().all(shows) { *out += "'"; *out += &s.replace('\'', "''"); return out.push('\'') }
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => *out += "\\\"", '\\' => *out += "\\\\", '\n' => *out += "\\n", '\t' => *out += "\\t", '\r' => *out += "\\r",
            c if shows(c) => out.push(c),
            c if (c as u32) < 0x100 => *out += &format!("\\x{:02x}", c as u32),
            c if (c as u32) < 0x10000 => *out += &format!("\\u{:04x}", c as u32),
            c => *out += &format!("\\U{:08x}", c as u32),
        }
    }
    out.push('"');
}

fn float(f: f64) -> String {
    let s = format!("{f:?}");
    let Some((m, e)) = s.split_once('e') else { return s };
    let (sign, e) = e.strip_prefix('-').map_or(('+', e), |e| ('-', e));
    format!("{m}{}e{sign}{e:0>2}", if m.contains('.') { "" } else { ".0" })
}

fn put(v: &Value, deep: usize, sorted: bool, out: &mut String) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            let mut all: Vec<_> = m.iter().collect();
            if sorted { all.sort_by_key(|(k, _)| *k) }
            for (i, (k, v)) in all.into_iter().enumerate() {
                if i > 0 { *out += &" ".repeat(deep) }
                word(k, out);
                out.push(':');
                let (list, table) = (v.as_array().is_some_and(|a| !a.is_empty()), v.as_object().is_some_and(|m| !m.is_empty()));
                if list || table {
                    let deep = if table { deep + 2 } else { deep };
                    out.push('\n');
                    *out += &" ".repeat(deep);
                    put(v, deep, sorted, out);
                } else { out.push(' '); put(v, deep, sorted, out) }
            }
        }
        Value::Array(l) if !l.is_empty() => for (i, v) in l.iter().enumerate() {
            if i > 0 { *out += &" ".repeat(deep) }
            *out += "- ";
            put(v, deep + 2, sorted, out);
        },
        v => {
            match v {
                Value::String(s) => word(s, out),
                Value::Number(n) if n.is_f64() => *out += &float(n.as_f64().unwrap_or(0.0)),
                Value::Object(_) => *out += "{}",
                Value::Array(_) => *out += "[]",
                v => *out += &v.to_string(),
            }
            out.push('\n');
        }
    }
}

pub fn dump(v: &Value, sorted: bool) -> String { let mut out = String::new(); put(v, 0, sorted, &mut out); out }

type Kept = (SystemTime, u64, Arc<Value>);
static KEPT: LazyLock<Mutex<HashMap<PathBuf, Kept>>> = LazyLock::new(Mutex::default);

/// A file's contents, parsed again only when it changed. None: there is no such file.
pub fn read(path: &Path) -> Option<Result<Arc<Value>, String>> {
    let m = fs::metadata(path).ok()?;
    let (at, len) = (m.modified().ok()?, m.len());
    if let Some((a, l, v)) = KEPT.lock().unwrap().get(path) && (*a, *l) == (at, len) { return Some(Ok(v.clone())) }
    let v = match parse(&crate::py::read(path)?) { Ok(v) => Arc::new(v), Err(e) => return Some(Err(e)) };
    KEPT.lock().unwrap().insert(path.into(), (at, len, v.clone()));
    Some(Ok(v))
}

pub fn write(path: &Path, v: &Value, sorted: bool) -> std::io::Result<()> {
    let done = crate::paths::write_whole(path, &dump(v, sorted));
    KEPT.lock().unwrap().remove(path);
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn words_of_yaml_1_1() {
        let v = parse("a: yes\nb: 'yes'\nc: 010\nd: 1:30\ne: 0x1F\nf: 1_000\ng: .5\nh: 1e3\ni: 1.0e+3\nj: ~\nk:\nl: 2026-12-27\nm: -7\nn: on call\no: 123456789012345678\np: +1.5\n").unwrap();
        assert_eq!(v, json!({ "a": true, "b": "yes", "c": 8, "d": 90, "e": 31, "f": 1000, "g": 0.5, "h": "1e3", "i": 1000.0, "j": null, "k": null, "l": "2026-12-27", "m": -7, "n": "on call", "o": 123456789012345678u64, "p": 1.5 }));
    }
    #[test]
    fn anchors_and_merges() {
        assert_eq!(parse("a: &x {k: 1, l: 2}\nb: *x\nc:\n  <<: *x\n  l: 3\n").unwrap(), json!({ "a": { "k": 1, "l": 2 }, "b": { "k": 1, "l": 2 }, "c": { "k": 1, "l": 3 } }));
        assert!(parse("a: [1, 2").is_err() && parse("? [a]\n: 1").is_err());
        assert_eq!(parse("").unwrap(), Value::Null);
    }
    #[test]
    fn written_like_python_does() {
        let v = json!({ "bot": { "on": true, "none": null, "list": ["a", { "b": 1, "c": [2, []] }, ["x", "y"]], "empty": {}, "f": 1e-5 }, "z": "it's: x" });
        assert_eq!(dump(&v, false), "bot:\n  'on': true\n  none: null\n  list:\n  - a\n  - b: 1\n    c:\n    - 2\n    - []\n  - - x\n    - y\n  empty: {}\n  f: 1.0e-05\nz: 'it''s: x'\n");
    }
    #[test]
    fn anything_comes_back_the_same() {
        let odd = ["", " ", "yes", "Off", "null", "~", "1", "-1.5", "0x1F", "1:30", "2026-12-27", "=", "<<", "- a", "-a", "a: b", "a:", ":a", "a #b", "#a", "'", "\"", "'q'", "a\nb", "\ta", "a ", "é🙂", "\u{85}", "\u{feff}x", "{a}", "[b", "&a", "*b", "!c", "|", ">", "%d", "@e", "`f", "?", "? a", "---", "...", "a\\b", "\u{0}", "1e3", "1.0e+3", ".inf", ".5", "+1", "a\u{2028}b", "\u{a0}a", "null ", "0", "00", "09", "1_0", "http://x.y:80/#z"];
        let mut all = Map::new();
        for (i, s) in odd.iter().enumerate() { all.insert(s.to_string(), json!([s, { *s: s, "n": i, "f": i as f64 / 7.0 }])); }
        let v = Value::Object(all);
        assert_eq!(parse(&dump(&v, false)).unwrap(), v);
        assert!(crate::py::same(&parse(&dump(&v, true)).unwrap(), &v));
    }
}
