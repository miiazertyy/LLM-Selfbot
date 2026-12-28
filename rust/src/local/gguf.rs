//! What a model file really is, by what it says about itself. A Hugging Face repo keeps helper files beside the model, and one
//! of those downloaded as the model answers every message with an error.
use crate::py;
use regex_lite::Regex;
use serde_json::{Map, Value};
use std::{fs::File, io::{self, BufReader, Read}, path::Path, sync::LazyLock};

pub type Info = Map<String, Value>;

/// The size of each kind of value, by its number. 8 is text and 9 a list.
fn width(kind: u32) -> Option<u64> { Some(match kind { 0 | 1 | 7 => 1, 2 | 3 => 2, 4..=6 => 4, 10..=12 => 8, _ => return None }) }

struct Header { from: BufReader<File>, len: u64 }

impl Header {
    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> { let mut b = [0; N]; self.from.read_exact(&mut b)?; Ok(b) }
    fn n32(&mut self) -> io::Result<u32> { self.bytes().map(u32::from_le_bytes) }
    fn n64(&mut self) -> io::Result<u64> { self.bytes().map(u64::from_le_bytes) }
    fn past(&mut self, n: u64) -> io::Result<()> { if n > self.len { Err(io::ErrorKind::UnexpectedEof.into()) } else { self.from.seek_relative(n as i64) } }
    fn text(&mut self, keep: bool) -> io::Result<String> {
        let n = self.n64()?;
        if !keep || n > 65536 { self.past(n)?; return Ok(String::new()) }
        let mut b = vec![0; n as usize];
        self.from.read_exact(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    fn value(&mut self, kind: u32) -> io::Result<Value> {
        Ok(match kind {
            0 => self.bytes::<1>()?[0].into(), 1 => i8::from_le_bytes(self.bytes()?).into(), 7 => (self.bytes::<1>()?[0] != 0).into(),
            2 => u16::from_le_bytes(self.bytes()?).into(), 3 => i16::from_le_bytes(self.bytes()?).into(),
            4 => self.n32()?.into(), 5 => i32::from_le_bytes(self.bytes()?).into(), 6 => f32::from_le_bytes(self.bytes()?).into(),
            10 => self.n64()?.into(), 11 => i64::from_le_bytes(self.bytes()?).into(), _ => f64::from_le_bytes(self.bytes()?).into(),
        })
    }
}

/// Its general, adapter and split settings, and how many parameters its tensors hold, as Ollama gives it (left out for one part
/// of a split file, which holds only some). None: it is no such file, or can't be read.
pub fn read(path: &Path) -> Option<Info> {
    let f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut h = Header { from: BufReader::with_capacity(64 << 10, f), len };
    if h.bytes().ok()? != *b"GGUF" || h.n32().ok()? < 2 { return None }
    let (tensors, count) = (h.n64().ok()?, h.n64().ok()?);
    let mut out = Info::new();
    for _ in 0..count {
        let (key, kind) = (h.text(true).ok()?, h.n32().ok()?);
        let keep = ["general.", "adapter.", "split."].iter().any(|p| key.starts_with(p));
        let value = match kind {
            8 => h.text(keep).ok()?.into(),
            9 => {
                // The words it knows: hundreds of thousands, gone past without being kept.
                let (item, n) = (h.n32().ok()?, h.n64().ok()?);
                if item == 8 { for _ in 0..n { h.text(false).ok()?; } } else { h.past(width(item)?.checked_mul(n)?).ok()? }
                continue
            }
            k => { width(k)?; h.value(k).ok()? }
        };
        if keep { out.insert(key, value); }
    }
    let mut params = 0u64;
    for _ in 0..tensors {
        h.text(false).ok()?;
        let dims = h.n32().ok()?;
        if dims > 8 { return None }
        let mut n = 1u64;
        for _ in 0..dims { n = n.saturating_mul(h.n64().ok()?) }
        params = params.saturating_add(n);
        h.past(12).ok()?; // its type, and where its data starts
    }
    if parts(&out) <= 1 { out.entry("general.parameter_count").or_insert(params.into()); }
    Some(out)
}

/// How many files a model is split into.
pub fn parts(info: &Info) -> u64 { info.get("split.count").and_then(Value::as_u64).filter(|n| *n > 0).unwrap_or(1) }

/// "27B" and "800M" in a text, in billions.
pub fn billions(text: &str) -> f64 {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(\d+(?:\.\d+)?)\s*([BM])\b").unwrap());
    SIZE.captures(text).map_or(0.0, |m| { let n: f64 = m[1].parse().unwrap_or(0.0); if m[2].eq_ignore_ascii_case("m") { n / 1000.0 } else { n } })
}

/// A file that is not a model on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Helper { Vision, Adapter, Draft }

impl Helper {
    pub fn what(self) -> &'static str {
        match self { Helper::Vision => "the vision part of a model", Helper::Adapter => "a LoRA add-on for a model", Helper::Draft => "a draft model, a small helper for a bigger one" }
    }
}

/// `has` and `said` are billions of parameters, when something else knows them better: what it holds, and what its name says.
pub fn helper(info: &Info, has: f64, said: f64) -> Option<Helper> {
    let s = |k: &str| info.get(k).map(py::text_or_empty).unwrap_or_default();
    let has = if has != 0.0 { has } else { info.get("general.parameter_count").and_then(Value::as_f64).unwrap_or(0.0) / 1e9 };
    let said = if said != 0.0 { said } else { billions(&s("general.size_label")) };
    let kind = s("general.type").to_lowercase();
    if kind == "adapter" || !s("adapter.type").is_empty() { return Some(Helper::Adapter) }
    if kind == "mmproj" || s("general.architecture") == "clip" { return Some(Helper::Vision) }
    static DRAFT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bdraft\b").unwrap());
    let small = has != 0.0 && said != 0.0 && has < said / 3.0;
    (small || said == 0.0 && DRAFT.is_match(&s("general.description").to_lowercase())).then_some(Helper::Draft)
}

/// The same, from Ollama's own word for a model or from what its file says.
pub fn is_helper(info: &Info, parameter_size: &str) -> Option<Helper> {
    let has = info.get("general.parameter_count").and_then(Value::as_f64).unwrap_or(0.0) / 1e9;
    helper(info, if has != 0.0 { has } else { billions(parameter_size) }, billions(&info.get("general.size_label").map(py::text_or_empty).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn text(s: &str) -> Vec<u8> { [&(s.len() as u64).to_le_bytes()[..], s.as_bytes()].concat() }
    /// One with these settings and one tensor of 3 by 5.
    fn file(name: &str, settings: &[(&str, u32, Vec<u8>)], cut: usize) -> Option<Info> {
        let mut b = [&b"GGUF"[..], &3u32.to_le_bytes(), &1u64.to_le_bytes(), &(settings.len() as u64).to_le_bytes()].concat();
        for (k, kind, v) in settings { b.extend([text(k), kind.to_le_bytes().to_vec(), v.clone()].concat()) }
        b.extend([text("t"), 2u32.to_le_bytes().to_vec(), 3u64.to_le_bytes().to_vec(), 5u64.to_le_bytes().to_vec(), vec![0; 12]].concat());
        let f = std::env::temp_dir().join(format!("{name}-{}.gguf", std::process::id()));
        fs::write(&f, &b[..b.len() - cut]).unwrap();
        let got = read(&f);
        fs::remove_file(f).unwrap();
        got
    }

    #[test]
    fn what_a_file_says() {
        let words = [&8u32.to_le_bytes()[..], &2u64.to_le_bytes(), &text("a"), &text("bc")].concat();
        let numbers = [&6u32.to_le_bytes()[..], &3u64.to_le_bytes(), &[0; 12]].concat();
        let all = [("general.name", 8, text("é")), ("tokenizer.words", 9, words), ("x.y", 9, numbers), ("split.count", 2, 1u16.to_le_bytes().to_vec()), ("general.yes", 7, vec![1]), ("other", 12, vec![0; 8])];
        assert_eq!(Value::Object(file("says", &all, 0).unwrap()), json!({ "general.name": "é", "split.count": 1, "general.yes": true, "general.parameter_count": 15 }));
        assert!(file("part", &[("split.count", 2, 3u16.to_le_bytes().to_vec())], 0).unwrap().get("general.parameter_count").is_none());
        for (n, kind, v) in [("odd", 99, vec![0; 4]), ("lists", 9, [&9u32.to_le_bytes()[..], &1u64.to_le_bytes()].concat()), ("long", 8, u64::MAX.to_le_bytes().to_vec())] { assert!(file(n, &[("a", kind, v)], 0).is_none(), "{n}") }
        assert!(file("cut", &[], 20).is_none() && read(Path::new("/nowhere")).is_none());
    }
    #[test]
    fn which_helper_it_is() {
        let of = |v: Value| helper(v.as_object().unwrap(), 0.0, 0.0);
        assert_eq!(of(json!({ "general.type": "model", "general.size_label": "27B", "general.parameter_count": 27_000_000_000u64, "general.description": "with a draft inside" })), None);
        assert_eq!(of(json!({ "general.size_label": "27B", "general.parameter_count": 1_900_000_000u64 })), Some(Helper::Draft));
        assert_eq!(of(json!({ "general.description": "A Draft for it" })), Some(Helper::Draft));
        assert_eq!((of(json!({ "general.type": "adapter" })), of(json!({ "adapter.type": "lora" })), of(json!({ "general.architecture": "clip" }))), (Some(Helper::Adapter), Some(Helper::Adapter), Some(Helper::Vision)));
        assert_eq!((billions("Tiny-800M-x"), billions("qwen-7.5b"), billions("v3 beta"), billions("4Bit")), (0.8, 7.5, 0.0, 0.0));
    }
}
