//! What you made or brought yourself: voices, ways to act, words. And the one file it all goes in, to keep or to share.
use crate::settings::{Settings, VOICES};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// A voice of yours. Either a mix of two natural ones, a Supertonic voice file, or a Piper voice.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Own { pub id: String, pub name: String, pub about: String, pub kind: Made }
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Made {
    Mix { a: i32, b: i32, share: f32 }, // two natural voices, and how much of the second one
    Style,                              // mine/<id>.json
    Piper { french: bool, speaker: i32, speakers: i32 }, // the folder <id>
}
impl Default for Made { fn default() -> Self { Made::Mix { a: 1, b: 1, share: 0.0 } } }
impl Own {
    pub fn natural(&self) -> bool { !matches!(self.kind, Made::Piper { .. }) }
    /// An id is also the name of a file, and it can come from someone else's file.
    pub fn sane(&self) -> bool {
        let id = self.id.strip_prefix("own-").unwrap_or("");
        !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && match self.kind { Made::Mix { a, b, share } => (0..NATURAL).contains(&a) && (0..NATURAL).contains(&b) && (0.0..=1.0).contains(&share), _ => true }
    }
    pub fn tidy(mut self) -> Self {
        self.name = short(&self.name, 30);
        self.about = short(&self.about, 60);
        if self.name.is_empty() { self.name = "Mine".into() }
        self
    }
}
pub fn short(t: &str, n: usize) -> String { t.trim().chars().filter(|c| !c.is_control()).take(n).collect::<String>().trim().into() }

/// A free id, made from the name.
pub fn new_id(name: &str, taken: &[Own]) -> String {
    let base = crate::settings::plain(name).split_whitespace().collect::<Vec<_>>().join("-").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(24).collect::<String>();
    let base = if base.trim_matches('-').is_empty() { "voice".to_string() } else { base.trim_matches('-').to_string() };
    (1..).map(|n| if n == 1 { format!("own-{base}") } else { format!("own-{base}-{n}") }).find(|id| !taken.iter().any(|o| o.id == *id)).unwrap_or_default()
}

// ---------- the natural voices ----------
pub const NATURAL: i32 = 10;
const STYLE: [usize; 2] = [50, 256]; // how it sounds
const PACE: [usize; 2] = [8, 16]; // how it times things
const A: usize = STYLE[0] * STYLE[1];
const B: usize = PACE[0] * PACE[1];
type Look = (Vec<f32>, Vec<f32>);

fn floats(x: &[u8]) -> Vec<f32> { x.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() }

/// The natural voices as they come: six numbers saying how many and how big, then every sound, then every timing.
fn looks(bin: &[u8]) -> Option<Vec<Look>> {
    let head: Vec<usize> = bin.get(..48)?.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c) as usize).collect();
    let n = head[0];
    if head != [n, STYLE[0], STYLE[1], n, PACE[0], PACE[1]] || n > 1000 || bin.len() != 48 + 4 * n * (A + B) { return None }
    let all = floats(&bin[48..]);
    Some((0..n).map(|i| (all[i * A..][..A].to_vec(), all[n * A + i * B..][..B].to_vec())).collect())
}
fn pack(l: &[Look]) -> Vec<u8> {
    let n = l.len();
    let head = [n, STYLE[0], STYLE[1], n, PACE[0], PACE[1]];
    head.iter().flat_map(|x| (*x as i64).to_le_bytes()).chain(l.iter().flat_map(|x| &x.0).chain(l.iter().flat_map(|x| &x.1)).flat_map(|v| v.to_le_bytes())).collect()
}

/// One voice of yours, as numbers. `mine` is where the brought ones are.
fn look(o: &Own, all: &[Look], mine: &Path) -> Option<Look> {
    match o.kind {
        Made::Mix { a, b, share } => {
            let (x, y) = (all.get(a as usize)?, all.get(b as usize)?);
            let mix = |p: &[f32], q: &[f32]| p.iter().zip(q).map(|(p, q)| p * (1.0 - share) + q * share).collect();
            Some((mix(&x.0, &y.0), mix(&x.1, &y.1)))
        }
        Made::Style => read_style(&serde_json::from_str(&fs::read_to_string(mine.join(format!("{}.json", o.id))).ok()?).ok()?).ok(),
        Made::Piper { .. } => None,
    }
}

/// The natural voices with yours after them, in order. One that's missing its file sounds like Jade, so the others keep their place.
pub fn with_mine(bin: &[u8], own: &[Own], mine: &Path) -> Option<Vec<u8>> {
    let mut all = looks(bin)?;
    let first = all.clone();
    all.extend(own.iter().filter(|o| o.natural()).map(|o| look(o, &first, mine).unwrap_or_else(|| first[1].clone())));
    Some(pack(&all))
}

/// Supertonic's own kind of voice file.
fn read_style(j: &Value) -> Result<Look, String> {
    let part = |name: &str, dims: [usize; 2]| -> Option<Vec<f32>> {
        let p = &j[name];
        let d: Vec<u64> = p["dims"].as_array()?.iter().filter_map(Value::as_u64).collect();
        if d != [1, dims[0] as u64, dims[1] as u64] { return None }
        let mut out = vec![];
        fn flat(v: &Value, out: &mut Vec<f32>) -> Option<()> { match v { Value::Array(a) => a.iter().try_for_each(|v| flat(v, out)), v => { out.push(v.as_f64()? as f32); Some(()) } } }
        flat(&p["data"], &mut out)?;
        (out.len() == dims[0] * dims[1] && out.iter().all(|v| v.is_finite() && v.abs() < 100.0)).then_some(out)
    };
    part("style_ttl", STYLE).zip(part("style_dp", PACE)).ok_or_else(|| "that isn't a voice for Supertonic 3".into())
}
fn write_style(l: &Look) -> Value {
    json!({ "style_ttl": { "dims": [1, STYLE[0], STYLE[1]], "type": "float32", "data": l.0 }, "style_dp": { "dims": [1, PACE[0], PACE[1]], "type": "float32", "data": l.1 } })
}

// ---------- the file you keep or share ----------
/// What goes in a whole setup. Not here: anything about this PC, its people, its calls, what it may look at, or which AI you're logged in to.
const SHARED: [&str; 14] = ["name", "aliases", "persona", "chatty", "voice", "speed", "greet", "greeting", "whole_call", "voices", "tune", "acts", "words", "never"];

fn styles<'a>(own: impl Iterator<Item = &'a Own>, home: &Path) -> Value {
    own.filter(|o| o.kind == Made::Style).filter_map(|o| Some((o.id.clone(), serde_json::from_str(&fs::read_to_string(mine(home).join(format!("{}.json", o.id))).ok()?).ok()?))).collect::<serde_json::Map<_, _>>().into()
}
pub fn mine(home: &Path) -> std::path::PathBuf { home.join("voices/mine") }

/// Everything of yours in one file. Piper voices are too big for it, so those have to be brought again.
pub fn pack_setup(s: &Settings, home: &Path) -> String {
    let all = serde_json::to_value(s).unwrap_or_default();
    let mut set: serde_json::Map<_, _> = SHARED.iter().map(|k| (k.to_string(), all[k].clone())).collect();
    set["voices"] = json!(s.voices.iter().filter(|o| o.natural()).collect::<Vec<_>>());
    if s.voices.iter().any(|o| o.id == s.voice && !o.natural()) { set.remove("voice"); }
    json!({ "callbot": 1, "setup": set, "styles": styles(s.voices.iter(), home) }).to_string()
}
pub fn pack_act(a: &Act) -> String { json!({ "callbot": 1, "act": a }).to_string() }
/// A voice by itself, in Supertonic's own format, so other apps can read it too.
pub fn pack_voice(o: &Own, home: &Path) -> Result<String, String> {
    let bin = fs::read(home.join("voices").join(crate::settings::SUPER).join("voice.bin")).map_err(|_| "Download the natural voices first")?;
    let mut j = write_style(&looks(&bin).and_then(|all| look(o, &all, &mine(home))).ok_or("That voice can't be saved as a file")?);
    (j["name"], j["about"]) = (json!(o.name), json!(o.about));
    Ok(j.to_string())
}

/// Puts a file's things into the settings. Says what it was.
pub fn unpack(text: &str, stem: &str, s: &mut Settings, home: &Path) -> Result<String, String> {
    let j: Value = serde_json::from_str(text).map_err(|_| "That file isn't one the app can read")?;
    let keep = |id: &str, v: &Value| -> Result<(), String> {
        let l = read_style(v)?;
        fs::create_dir_all(mine(home)).and_then(|_| fs::write(mine(home).join(format!("{id}.json")), write_style(&l).to_string())).map_err(|e| e.to_string())
    };
    if j["style_ttl"].is_object() {
        let name = short(j["name"].as_str().unwrap_or(stem), 30);
        let o = Own { id: new_id(&name, &s.voices), name, about: j["about"].as_str().unwrap_or("brought").into(), kind: Made::Style }.tidy();
        keep(&o.id, &j)?;
        s.voice = o.id.clone();
        s.voices.push(o.clone());
        return Ok(format!("{} is here, and it's the voice now", o.name))
    }
    if let Ok(a) = serde_json::from_value::<Act>(j["act"].clone()) && !a.text.trim().is_empty() {
        let a = a.tidy();
        s.act_like(&a);
        s.acts.retain(|x| x.name != a.name);
        s.acts.push(a.clone());
        return Ok(format!("It acts like {} now", a.name))
    }
    let Some(set) = j["setup"].as_object() else { return Err("That file isn't one the app can read".into()) };
    let mut all = serde_json::to_value(&*s).unwrap_or_default();
    for k in SHARED { if let Some(v) = set.get(k) { all[k] = v.clone() } }
    let mut new: Settings = serde_json::from_value(all).map_err(|_| "Something in that file doesn't fit")?;
    new.voices.retain(|o| o.sane() && o.natural());
    let mut all = s.voices.clone(); // what you had stays, so one of theirs with the same id gets another
    for mut o in std::mem::take(&mut new.voices) {
        let id = o.id.clone();
        let sound = || read_style(&j["styles"][&id]).ok();
        let had = |x: &Own| fs::read_to_string(mine(home).join(format!("{}.json", x.id))).ok().and_then(|t| read_style(&serde_json::from_str(&t).ok()?).ok());
        if let Some(x) = all.iter().find(|x| x.id == id) {
            if x.kind == o.kind && (o.kind != Made::Style || had(x) == sound()) { continue } // the very same one
            o.id = new_id(&o.name, &all);
            if new.voice == id { new.voice = o.id.clone() }
            if let Some(t) = new.tune.remove(&id) { new.tune.insert(o.id.clone(), t); }
        }
        if o.kind == Made::Style && keep(&o.id, &j["styles"][&id]).is_err() { continue }
        all.push(o);
    }
    new.voices = all;
    for a in s.acts.drain(..) { if !new.acts.iter().any(|n| n.name == a.name) { new.acts.push(a) } }
    *s = new.tidy();
    Ok("The setup is loaded".into())
}

// ---------- ways to act ----------
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Act { pub name: String, pub text: String, pub talks: Option<crate::settings::Chatty>, pub whole_call: bool }
impl Act { pub fn tidy(mut self) -> Self { self.name = short(&self.name, 30); self.text = self.text.chars().take(2000).collect(); if self.name.is_empty() { self.name = "Mine".into() } self } }

// ---------- words ----------
/// Swaps a word for another everywhere, whatever its capitals. "art" isn't found inside "party".
pub fn swap(text: &str, from: &str, to: &str) -> String {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let (t, f): (Vec<char>, Vec<char>) = (text.chars().collect(), from.trim().chars().collect());
    if f.is_empty() { return text.into() }
    let (mut out, mut i) = (String::new(), 0);
    while i < t.len() {
        let end = i + f.len();
        let edge = |a: Option<&char>, b: char| !(b.is_alphanumeric() && a.is_some_and(|a| a.is_alphanumeric()));
        if end <= t.len() && t[i..end].iter().zip(&f).all(|(a, b)| low(*a) == low(*b)) && edge(i.checked_sub(1).and_then(|p| t.get(p)), f[0]) && edge(t.get(end), f[f.len() - 1]) { out.push_str(to); i = end } else { out.push(t[i]); i += 1 }
    }
    out
}

/// The name of a natural voice by its number.
pub fn natural_name(n: i32) -> &'static str { VOICES.get(n as usize).map_or("?", |v| &*v.name) }

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(n: &str) -> std::path::PathBuf {
        let home = std::env::temp_dir().join(format!("callbot-own-{n}-{}", std::process::id()));
        fs::create_dir_all(home.join("voices").join(crate::settings::SUPER)).unwrap();
        let all: Vec<Look> = (0..NATURAL).map(|i| (vec![i as f32; A], vec![i as f32 / 10.0; B])).collect();
        fs::write(home.join("voices").join(crate::settings::SUPER).join("voice.bin"), pack(&all)).unwrap();
        home
    }
    #[test]
    fn mixes_voices() {
        let home = folder("mix");
        let bin = fs::read(home.join("voices/supertonic3/voice.bin")).unwrap();
        let own = [Own { id: "own-a".into(), kind: Made::Mix { a: 2, b: 6, share: 0.25 }, ..Default::default() }, Own { id: "own-p".into(), kind: Made::Piper { french: true, speaker: 0, speakers: 1 }, ..Default::default() }, Own { id: "own-gone".into(), kind: Made::Style, ..Default::default() }];
        let all = looks(&with_mine(&bin, &own, &mine(&home)).unwrap()).unwrap();
        assert_eq!((all.len(), all[10].0[0], all[10].1[5], all[11].0[9]), (12, 3.0, 0.3, 1.0)); // the Piper one isn't in there, the missing one is Jade
        assert!(with_mine(b"something else", &own, &mine(&home)).is_none());
        let _ = fs::remove_dir_all(home);
    }
    #[test]
    fn a_setup_travels() {
        let (from, to) = (folder("from"), folder("to"));
        let mut s = Settings { name: "Gigi".into(), never: "zut".into(), ears: "my secret speaker".into(), model: "x/y".into(), ..Default::default() };
        let deep = Own { id: "own-mix".into(), name: "Deep".into(), about: "half and half".into(), kind: Made::Mix { a: 1, b: 9, share: 0.5 } };
        // a mix saved as a voice file comes back as a voice of its own
        let file = pack_voice(&deep, &from).unwrap();
        assert_eq!(unpack(&file, "x", &mut s, &from).unwrap(), "Deep is here, and it's the voice now");
        s.voices.push(deep);
        s.acts.push(Act { name: "Pirate".into(), text: "You're a pirate.".into(), ..Default::default() });
        s.words.push(("GPT".into(), "gé pé té".into()));
        s.voices.push(Own { id: "own-big".into(), name: "Big".into(), kind: Made::Piper { french: true, speaker: 0, speakers: 1 }, ..Default::default() });
        let text = pack_setup(&s, &from);
        assert!(!text.contains("secret") && !text.contains("x/y") && !text.contains("own-big") && !text.contains("quiet_hours"));
        let mut other = Settings { ears: "theirs".into(), acts: vec![Act { name: "Robot".into(), text: "Beep.".into(), ..Default::default() }], ..Default::default() };
        unpack(&text, "x", &mut other, &to).unwrap();
        let once = other.clone();
        unpack(&text, "x", &mut other, &to).unwrap();
        assert_eq!(other, once); // opening it twice changes nothing
        // one of yours with the same id stays, and theirs still sounds right
        let mut had = Settings { voices: vec![Own { id: "own-deep".into(), name: "Not that one".into(), kind: Made::Mix { a: 0, b: 0, share: 0.0 }, ..Default::default() }], ..Default::default() };
        unpack(&text, "x", &mut had, &to).unwrap();
        assert_eq!((had.voices.len(), had.voices[0].name.as_str(), had.voice_of(&had.voice).name.to_string()), (3, "Not that one", other.voice_of(&other.voice).name.to_string()));
        assert_ne!(had.voice, "own-deep");
        assert_eq!((other.name.as_str(), other.ears.as_str(), other.never.as_str(), &other.voice), ("Gigi", "theirs", "zut", &s.voice));
        assert_eq!(other.acts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Pirate", "Robot"]);
        assert_eq!(other.voices.len(), 2);
        let bin = fs::read(to.join("voices/supertonic3/voice.bin")).unwrap();
        assert_eq!(looks(&with_mine(&bin, &other.voices, &mine(&to)).unwrap()).unwrap()[10].0[0], 5.0); // its sound came along
        let _ = (fs::remove_dir_all(from), fs::remove_dir_all(to));
    }
    #[test]
    fn strange_files_do_nothing() {
        let home = folder("bad");
        let mut s = Settings::default();
        for t in ["", "[]", "{}", "{\"callbot\":1}", "{\"act\":{\"name\":\"x\"}}", "{\"style_ttl\":{\"dims\":[1,2,3],\"data\":[1]}}", "{\"setup\":{\"speed\":\"fast\"}}"] { assert!(unpack(t, "x", &mut s, &home).is_err(), "{t}") }
        assert_eq!(s, Settings::default());
        // a file from someone else can't point anywhere but at its own voices
        unpack(r#"{"setup":{"voices":[{"id":"own-../../x","kind":"style"},{"id":"own-a","kind":{"mix":{"a":99,"b":1,"share":0.5}}},{"id":"own-p","kind":{"piper":{"french":true,"speaker":0,"speakers":1}}}],"voice":"own-a"}}"#, "x", &mut s, &home).unwrap();
        assert!(s.voices.is_empty() && s.voice == Settings::default().voice);
        assert!(!mine(&home).exists());
        let _ = fs::remove_dir_all(home);
    }
    #[test]
    fn swaps_whole_words() {
        assert_eq!(swap("GPT, gpt et EGPT!", "gpt", "jé pé té"), "jé pé té, jé pé té et EGPT!");
        assert_eq!(swap("L'Été arrive", "été", "hiver"), "L'hiver arrive");
        assert_eq!((swap("a b", "", "x"), swap("c++ c", "c++", "cpp")), ("a b".into(), "cpp c".into()));
        assert_eq!(new_id("Léa & Zoé !", &[Own { id: "own-lea-zoe".into(), ..Default::default() }]), "own-lea-zoe-2");
        assert_eq!(new_id("日本", &[]), "own-voice");
    }
}
