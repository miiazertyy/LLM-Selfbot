//! What the AI may add to a picture as it sends it, the way people do on Snapchat: a caption, big text, the time, the day,
//! an emoji or two, a filter (the second half of app/utils/looks.py). A model says what, and it is drawn on a copy.
use crate::{ai::{Ai, Fail, For}, clock, config::{self, get}, db::{self, open}, engine::refuses, gallery::{self, WORK, away, ending, stem}, hours, http, looks::{self, LOOKS, chance, number, texts}, manner, paths::{Paths, write_whole}, personas, pictures::{self, WHOLE, flat, quick, shrink}, py, reply::{Answer, no}};
use ab_glyph_rasterizer::{Point, Rasterizer, point};
use chrono::{Datelike, NaiveDateTime, Timelike};
use image::{DynamicImage, Rgba, RgbaImage};
use regex_lite::Regex;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, f64::consts::PI, fs, io::{Cursor, Read}, path::{Path, PathBuf}, sync::{Arc, LazyLock}, time::Duration};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

pub const KINDS: [&str; 6] = ["caption", "big_text", "time", "day", "emoji", "look"];
const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];
/// How far down a picture each of them goes.
const CAPTION: [(&str, f64); 3] = [("upper", 0.3), ("middle", 0.55), ("lower", 0.74)];
const BIG: [(&str, f64); 3] = [("top", 0.07), ("middle", 0.4), ("bottom", 0.7)];

/// What Settings says about it: on which accounts, how often, and which kinds.
pub struct Set { pub accounts: Vec<String>, pub chance: f64, pub kinds: Vec<&'static str> }
pub fn set(cfg: &Value) -> Set {
    let t = &cfg["bot"]["pictures"]["touches"];
    Set { accounts: texts(&t["accounts"]), chance: number(&t["chance"], 0.5, 0.0, 1.0), kinds: t["kinds"].as_array().map_or_else(|| KINDS.to_vec(), |k| kinds(k)) }
}
fn kinds(of: &[Value]) -> Vec<&'static str> { of.iter().filter_map(|k| KINDS.into_iter().find(|t| k == t)).collect() }

// ── What the model says ──

/// Words for a picture: one line, no links or @names, and cut between two words when there are too many.
fn words(v: &Value, most: usize, cfg: &Value) -> Option<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)https?://\S+|www\.\S+").expect("a pattern"));
    let (said, mut out, mut was) = (LINK.replace_all(v.as_str()?, ""), String::new(), ' ');
    let in_a_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut all = said.chars().peekable();
    while let Some(c) = all.next() {
        if c == '@' && !in_a_word(was) && all.peek().is_some_and(|c| in_a_word(*c)) { while let Some(c) = all.next_if(|c| in_a_word(*c)) { was = c } continue }
        out.push(c);
        was = c;
    }
    let mut out = py::one_spaced(&out).trim_matches(|c| "\"'\u{201c}\u{201d}\u{2018}\u{2019}".contains(c)).to_string();
    if out.chars().count() > most {
        let cut: String = out.chars().take(most).collect();
        out = cut.rsplit_once(' ').map_or(&cut[..], |(all, _)| all).trim_end_matches([',', '.', ';', ':', '-']).into();
    }
    (!out.is_empty() && !refuses(cfg, &out)).then_some(out)
}

/// What the model asked for, kept to what is allowed and what can be drawn.
pub fn clean(said: &Map<String, Value>, allowed: &[&str], cfg: &Value) -> Map<String, Value> {
    let (mut to, has) = (Map::new(), |k: &str| allowed.contains(&k));
    let said = |k: &str| said.get(k).cloned().unwrap_or_default();
    for (kind, most, places, usual) in [("caption", 60, CAPTION, "middle"), ("big_text", 40, BIG, "top")] {
        let Some(text) = has(kind).then(|| words(&said(kind), most, cfg)).flatten() else { continue };
        let at = py::text_or_empty(&said(&format!("{kind}_pos")));
        to.insert(kind.into(), text.into());
        to.insert(format!("{kind}_pos"), if places.iter().any(|p| p.0 == at) { at } else { usual.into() }.into());
    }
    for kind in ["time", "day"] { if has(kind) && said(kind) == true { to.insert(kind.into(), true.into()); } }
    let corner = |k: &str| Some(py::text_or_empty(&said(k))).filter(|c| CORNERS.contains(&&c[..]));
    let sticker = (to.contains_key("time") || to.contains_key("day")).then(|| corner("sticker_pos").unwrap_or("top-right".into()));
    if let Some(at) = &sticker { to.insert("sticker_pos".into(), at[..].into()); }
    if has("emoji") {
        let all = match said("emoji") { Value::Array(all) => all, one @ Value::String(_) => vec![one], _ => Vec::new() };
        let all: Vec<Value> = all.iter().map(|e| py::text(e).chars().filter(|c| emoji(*c)).take(8).collect::<String>()).filter(|e| e.chars().any(begins)).map(Into::into).take(3).collect();
        if !all.is_empty() {
            to.insert("emoji".into(), all.into());
            let at = corner("emoji_pos").filter(|at| Some(at) != sticker.as_ref()).unwrap_or_else(|| sticker.as_deref().map_or("bottom-right", across).into());
            to.insert("emoji_pos".into(), at.into());
        }
    }
    if has("look") && let Some(look) = looks::meant(&py::text_or_empty(&said("look"))) { to.insert("look".into(), look.into()); }
    to
}
fn across(corner: &str) -> &'static str { match corner { "top-left" => "bottom-right", "top-right" => "bottom-left", "bottom-left" => "top-right", _ => "top-left" } }

/// The picture, and what is said around it.
#[derive(Default)]
pub struct About<'a> { pub shows: &'a str, pub recent: &'a [String], pub reply: &'a str, pub language: &'a str, pub name: &'a str, pub on: &'a str }

/// What the model would add this time: often nothing.
async fn plan(ai: &Ai, cfg: &Value, f: &For<'_>, about: &About<'_>, allowed: &[&str]) -> Result<Map<String, Value>, Fail> {
    let allowed: Vec<&str> = KINDS.into_iter().filter(|k| allowed.contains(k)).collect();
    if allowed.is_empty() { return Ok(Map::new()) }
    let (paths, who) = (ai.paths.clone(), f.persona.to_string());
    let persona: String = tokio::task::spawn_blocking(move || personas::text(&paths, &who)).await.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(600).collect();
    let look = format!("\"look\": one of {}, or null", LOOKS.map(|l| l.0).join(", "));
    let lines: Vec<&str> = allowed.iter().flat_map(|k| match *k {
        "caption" => ["\"caption\": a few words for the caption bar across the photo, or null", "\"caption_pos\": \"upper\" | \"middle\" | \"lower\""],
        "big_text" => ["\"big_text\": a word or a few in big letters, or null", "\"big_text_pos\": \"top\" | \"middle\" | \"bottom\""],
        "time" => ["\"time\": true to put the time on it, else false", "\"sticker_pos\": \"top-left\" | \"top-right\" | \"bottom-left\" | \"bottom-right\""],
        "day" => ["\"day\": true to put the day of the week on it, else false", ""],
        "emoji" => ["\"emoji\": a list of 1 to 3 emoji to stick on it, or []", "\"emoji_pos\": a corner, as for sticker_pos"],
        _ => [&look, ""],
    }).filter(|l| !l.is_empty()).collect();
    let some = |s: &str, f: &dyn Fn(&str) -> String| if s.is_empty() { String::new() } else { f(s) };
    let chat = about.recent[about.recent.len().saturating_sub(8)..].iter().filter(|l| !l.is_empty()).map(String::as_str).collect::<Vec<_>>().join("\n");
    let ask = format!("You are the person in this photo, about to send it{}{}.\nThe photo: {}\n{}The chat, latest last:\n{}\n{}\nReal people usually add one thing, sometimes two, and often nothing: a short caption; or the time, maybe \
        with the day; or an emoji or two; big text for a strong reaction; a filter now and then. Choose what you would add this time, if anything. Few words, casual, in {}, the way you text. Never repeat your \
        message, never describe the photo, no hashtags, no links.\nAnswer with one JSON object using only these keys:\n{}",
        some(about.name, &|n| format!(" to {n}")), some(about.on, &|o| format!(" on {o}")), if about.shows.is_empty() { "a selfie" } else { about.shows }, some(&persona, &|p| format!("Who you are: {p}\n")),
        if chat.is_empty() { "(nothing yet)" } else { &chat }, some(about.reply, &|r| format!("Your message going with it: \"{r}\"\n")), manner::language(if about.language.is_empty() { "en" } else { about.language }), lines.join("\n"));
    let ask = [json!({ "role": "system", "content": "You decide how someone decorates a photo before sending it, the way people do on Snapchat. You answer with one JSON object and nothing else." }), json!({ "role": "user", "content": ask })];
    let said = ai.chat(f, &ask, Some(220), Map::from_iter([("temperature".into(), 0.8.into())])).await?;
    Ok(py::object_in(&said.text).map(|o| clean(&o, &allowed, cfg)).unwrap_or_default())
}

/// What was added, for the log: "a caption, the time and an emoji".
pub fn told(what: &Map<String, Value>) -> String {
    let mut all: Vec<String> = Vec::new();
    if let Some(look) = what.get("look").and_then(Value::as_str).and_then(looks::name) { all.push(format!("the {look} filter")) }
    for (kind, said) in [("caption", "a caption"), ("big_text", "big text"), ("time", "the time"), ("day", "the day")] { if what.contains_key(kind) { all.push(said.into()) } }
    if let Some(e) = what.get("emoji").and_then(Value::as_array) { all.push(if e.len() == 1 { "an emoji" } else { "emoji" }.into()) }
    match &all[..] { [] => "nothing".into(), [one] => one.clone(), [all @ .., last] => format!("{} and {last}", all.join(", ")) }
}

// ── Emoji ──

const TIED: char = '\u{200d}';
fn changes(c: char) -> bool { matches!(c, '\u{fe0e}' | '\u{fe0f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}') }
fn emoji(c: char) -> bool { c == TIED || changes(c) || matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{2300}'..='\u{23ff}' | '\u{3030}' | '\u{303d}' | '\u{3297}'..='\u{3299}' | '\u{a9}' | '\u{ae}' | '\u{2122}') }
fn begins(c: char) -> bool { emoji(c) && c != TIED && !changes(c) }

/// Letters, or one emoji with all that belongs to it: a skin tone, what is tied to it, a flag's second letter.
#[derive(Debug, PartialEq)]
enum Piece { Letters(String), Emoji(String) }
fn pieces(text: &str) -> Vec<Piece> {
    let (all, mut out, mut i) = (text.chars().collect::<Vec<_>>(), Vec::new(), 0);
    let flag = |c: Option<&char>| c.is_some_and(|c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}'));
    while i < all.len() {
        let from = i;
        i += 1;
        if begins(all[from]) {
            if flag(all.get(from)) && flag(all.get(i)) { i += 1 }
            loop { match all.get(i) { Some(c) if changes(*c) => i += 1, Some(&TIED) if i + 1 < all.len() => i += 2, _ => break } }
            out.push(Piece::Emoji(all[from..i].iter().collect()));
            continue;
        }
        while i < all.len() && !begins(all[i]) { i += 1 }
        let letters: String = all[from..i].iter().filter(|c| **c != TIED && !changes(**c)).collect();
        if letters.is_empty() { continue }
        if let Some(Piece::Letters(before)) = out.last_mut() { before.push_str(&letters) } else { out.push(Piece::Letters(letters)) }
    }
    out
}

/// The names its picture may have: as it is written, with the mark that asks for a picture (a heart is 2764-fe0f), and without.
fn names(one: &str) -> Vec<String> {
    let all: Vec<char> = one.chars().collect();
    let name = |of: &[char]| of.iter().map(|c| format!("{:x}", *c as u32)).collect::<Vec<_>>().join("-");
    let mut out = vec![name(&all)];
    if !all.contains(&'\u{fe0f}') { out.push(name(&[&all[..1], &['\u{fe0f}'], &all[1..]].concat())) }
    out.push(name(&all.into_iter().filter(|c| *c != '\u{fe0f}').collect::<Vec<_>>()));
    let mut had = Vec::new();
    out.retain(|n| !n.is_empty() && !had.contains(n) && { had.push(n.clone()); true });
    out
}

/// Every emoji that is to be drawn, as an iPhone shows it. The pictures are Apple's, from the emoji-data project
/// (github.com/iamcal/emoji-data, v15.1.2), and not free to give away: the app has none of them in it. This computer fetches
/// those it uses, once each, into cache/emoji_apple. One that can't be had is drawn by Windows' own font.
pub async fn drawn(p: &Paths, what: &Map<String, Value>) -> HashMap<String, RgbaImage> {
    let words = ["caption", "big_text"].iter().filter_map(|k| what.get(*k)?.as_str()).chain(what.get("emoji").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str));
    let mut all: Vec<String> = words.flat_map(pieces).filter_map(|p| match p { Piece::Emoji(e) => Some(e), _ => None }).collect();
    all.sort();
    all.dedup();
    let mut out = HashMap::new();
    for one in all { if let Some(im) = apples(p, &one).await { out.insert(one, im); } }
    out
}
async fn apples(p: &Paths, one: &str) -> Option<RgbaImage> {
    let folder = p.data.join("cache").join("emoji_apple");
    for name in names(one) {
        let path = folder.join(format!("{name}.png"));
        let data = match tokio::fs::read(&path).await { Ok(d) => d, Err(_) => match fetched(&name).await {
            Ok(Some(data)) => { let (to, data2) = (path.clone(), data.clone()); let _ = tokio::task::spawn_blocking(move || write_whole(&to, data2)).await; data }
            Ok(None) => continue,
            // Nobody answers: Windows' own this time, and asked again the next.
            Err(()) => return None,
        } };
        if let Ok(im) = image::load_from_memory(&data) { return Some(im.into_rgba8()) }
    }
    None
}
/// Its picture, nothing when there is none by that name, and an error when nobody could be asked.
async fn fetched(name: &str) -> Result<Option<Vec<u8>>, ()> {
    let mut none = false;
    for from in ["https://cdn.jsdelivr.net/gh/iamcal/emoji-data@v15.1.2", "https://raw.githubusercontent.com/iamcal/emoji-data/v15.1.2"] {
        let Ok(got) = http::ask(&format!("{from}/img-apple-160/{name}.png"), &[("User-Agent".into(), "Mozilla/5.0".into())], None, Duration::from_secs(8)).await else { continue };
        if got.status == 200 && got.body.starts_with(b"\x89PNG\r\n\x1a\n") { return Ok(Some(got.body)) }
        none |= got.status == 404;
    }
    if none { Ok(None) } else { Err(()) }
}

// ── Letters ──

/// Inter, the free face that is closest to the one an iPhone writes these in. It is unpacked when a picture needs it.
fn inter() -> Vec<u8> {
    let mut out = Vec::new();
    let _ = brotli::Decompressor::new(&include_bytes!(concat!(env!("OUT_DIR"), "/inter"))[..], 1 << 16).read_to_end(&mut out);
    out
}
fn windows(name: &str) -> Option<Vec<u8>> {
    let at = std::env::var_os("WINDIR").or_else(|| cfg!(windows).then(|| "C:\\Windows".into()))?;
    fs::read(Path::new(&at).join("Fonts").join(name)).ok()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind { Caption, Big, Time, Day }

/// The files of the letters that these words need.
pub struct Files { inter: Vec<u8>, windows: Vec<(&'static str, Vec<u8>)>, emoji: Option<Vec<u8>>, apple: HashMap<String, RgbaImage> }
impl Files {
    pub fn new(what: &Map<String, Value>, apple: HashMap<String, RgbaImage>) -> Self {
        let has = |k: &str| what.contains_key(k);
        // The time and the day are in Windows' own letters, as they always were, and so are words Inter has no letters for.
        let mut names = Vec::new();
        if has("time") { names.push("segoeuib.ttf") }
        if has("day") { names.push("seguisb.ttf") }
        let inter = inter();
        let known = Face::parse(&inter, 0).ok();
        let lacks = |k: &str| what.get(k).and_then(Value::as_str).is_some_and(|t| pieces(t).iter().any(|p| matches!(p, Piece::Letters(l) if known.as_ref().is_none_or(|f| l.chars().any(|c| f.glyph_index(c).is_none())))));
        if lacks("caption") { names.push("segoeui.ttf") }
        if lacks("big_text") && !has("time") { names.push("segoeuib.ttf") }
        let all = ["caption", "big_text"].iter().filter_map(|k| what.get(*k)?.as_str()).chain(what.get("emoji").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str));
        let missing = all.flat_map(pieces).any(|p| matches!(p, Piece::Emoji(e) if !apple.contains_key(&e)));
        Files { inter, windows: names.into_iter().filter_map(|n| Some((n, windows(n)?))).collect(), emoji: missing.then(|| windows("seguiemj.ttf")).flatten(), apple }
    }
    fn font(&self, kind: Kind, size: f64, words: &str) -> Option<Font<'_>> {
        let own = |name: &str| self.windows.iter().find(|w| w.0 == name).and_then(|w| Face::parse(&w.1, 0).ok());
        let inter = |weight: f32, optical: f32| Face::parse(&self.inter, 0).ok().map(|mut f| { f.set_variation(Tag::from_bytes(b"wght"), weight); f.set_variation(Tag::from_bytes(b"opsz"), optical); f });
        let whole = |f: &Face| pieces(words).iter().all(|p| match p { Piece::Letters(l) => l.chars().all(|c| f.glyph_index(c).is_some()), _ => true });
        let face = match kind {
            Kind::Caption => inter(460.0, 18.0).filter(whole).or_else(|| own("segoeui.ttf")).or_else(|| inter(460.0, 18.0)),
            Kind::Big => inter(720.0, 28.0).filter(whole).or_else(|| own("segoeuib.ttf")).or_else(|| inter(720.0, 28.0)),
            Kind::Time => own("segoeuib.ttf").or_else(|| inter(700.0, 28.0)),
            Kind::Day => own("seguisb.ttf").or_else(|| inter(600.0, 28.0)),
        }?;
        let size = size.round_ties_even().max(8.0);
        Some(Font { files: self, by: size as f32 / face.units_per_em() as f32, size, face })
    }
    /// One emoji this high.
    fn tile(&self, one: &str, size: u32) -> Option<RgbaImage> {
        if let Some(im) = self.apple.get(one) { return Some(shrink(&im.clone().into(), size, size).into_rgba8()) }
        let face = Face::parse(self.emoji.as_ref()?, 0).ok()?;
        let side = size * 2;
        let mut on = Layer::new(0, 0, side, side);
        let by = size as f32 / face.units_per_em() as f32;
        for (glyph, ink) in coloured(&face, face.glyph_index(one.chars().next()?)?)? {
            let mut shape = Layer::new(0, 0, side, side);
            // Where a shape begins is written beside it, and is not always where its lines say.
            let begins = face.glyph_hor_side_bearing(glyph).zip(face.glyph_bounding_box(glyph)).map_or(0, |(a, b)| a as i32 - b.x_min as i32);
            shape.fill(&face, glyph, by, size as f32 / 2.0 + begins as f32 * by, size as f32 * 1.4, ink);
            // Its edge has its own colour, only less of it.
            for p in shape.im.pixels_mut().filter(|p| p.0[3] > 0) { p.0[..3].copy_from_slice(&ink[..3]) }
            on.lay(&shape.im, 0.0, 0.0);
        }
        // Only as much of it as has something on it.
        let (left, top, right, foot) = on.im.enumerate_pixels().filter(|p| p.2.0[3] > 0).map(|(x, y, _)| (x, y, x, y)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))?;
        let (w, h) = (right - left + 1, foot - top + 1);
        Some(shrink(&image::imageops::crop_imm(&on.im, left, top, w, h).to_image().into(), (w * size + h / 2) / h, size).into_rgba8())
    }
}

/// Letters of one kind and size.
struct Font<'a> { files: &'a Files, face: Face<'a>, by: f32, size: f64 }
impl Font<'_> {
    /// How far the letters go up from their line, and down.
    fn up(&self) -> f64 { (self.face.ascender() as f64 * self.by as f64).ceil() }
    fn down(&self) -> f64 { (-self.face.descender() as f64 * self.by as f64).ceil() }
    /// An emoji among them is a little taller than their capitals, as on a phone.
    fn emoji(&self) -> f64 { (self.size * 1.08).round_ties_even().max(8.0) }
    fn wide(&self, letters: &str) -> f64 { letters.chars().map(|c| self.face.glyph_hor_advance(self.face.glyph_index(c).unwrap_or_default()).unwrap_or(0) as f64 * self.by as f64).sum() }
    fn width(&self, text: &str) -> f64 {
        let em = self.emoji();
        pieces(text).iter().map(|p| match p { Piece::Letters(l) => self.wide(l), Piece::Emoji(e) => self.files.tile(e, em as u32).map_or(0.0, |t| t.width() as f64 + em * 0.08) }).sum()
    }
    /// One line of letters and emoji.
    fn write(&self, on: &mut Layer, mut x: f64, line: f64, text: &str, ink: [u8; 4]) {
        let em = self.emoji();
        for p in pieces(text) {
            match p {
                Piece::Letters(l) => for c in l.chars() {
                    let glyph = self.face.glyph_index(c).unwrap_or_default();
                    on.fill(&self.face, glyph, self.by, x as f32, line as f32, ink);
                    x += self.face.glyph_hor_advance(glyph).unwrap_or(0) as f64 * self.by as f64;
                },
                // Its foot is a little under the line, as a letter's is.
                Piece::Emoji(e) => if let Some(t) = self.files.tile(&e, em as u32) { on.lay(&t, x + em * 0.04, line - em * 0.86); x += t.width() as f64 + em * 0.08 },
            }
        }
    }
    fn lines(&self, text: &str, most: f64) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            match out.last_mut() { Some(l) if self.width(&format!("{l} {word}")) <= most => { l.push(' '); l.push_str(word) } _ => out.push(word.into()) }
        }
        out
    }
}
/// Letters and the lines for these words, smaller until they fit in three.
fn fit<'a>(files: &'a Files, kind: Kind, text: &str, size: f64, most: f64) -> Option<(Font<'a>, Vec<String>)> {
    let least = (size * 0.55).floor().max(10.0);
    let mut size = size;
    loop {
        let f = files.font(kind, size, text)?;
        let mut lines = f.lines(text, most);
        if size <= least || lines.len() <= 3 && lines.iter().all(|l| f.width(l) <= most) { lines.truncate(3); return Some((f, lines)) }
        size = (size * 0.9).floor().max(least);
    }
}

// ── Drawing ──

/// The outline of a letter, on its way to be filled.
struct Pen { to: Rasterizer, by: f32, x: f32, y: f32, began: Point, at: Point }
impl Pen { fn p(&self, x: f32, y: f32) -> Point { point(self.x + x * self.by, self.y - y * self.by) } }
impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) { self.at = self.p(x, y); self.began = self.at }
    fn line_to(&mut self, x: f32, y: f32) { let p = self.p(x, y); self.to.draw_line(self.at, p); self.at = p }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) { let (c, p) = (self.p(a, b), self.p(x, y)); self.to.draw_quad(self.at, c, p); self.at = p }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { let (c1, c2, p) = (self.p(a, b), self.p(c, d), self.p(x, y)); self.to.draw_cubic(self.at, c1, c2, p); self.at = p }
    fn close(&mut self) { self.to.draw_line(self.at, self.began); self.at = self.began }
}

/// One picture laid on another, both of them see-through: Pillow's alpha_composite, to the last bit.
fn over(under: [u8; 4], top: [u8; 4]) -> [u8; 4] {
    let (a, b) = (top[3] as u32, under[3] as u32);
    if a == 0 { return under }
    let by_255 = |n: u32| ((n >> 8) + n) >> 8;
    let whole = a * 255 + b * (255 - a);
    let part = a * 255 * 255 * 128 / whole;
    let mix = |c: usize| (by_255(top[c] as u32 * part + under[c] as u32 * (255 * 128 - part) + (0x80 << 7)) >> 7) as u8;
    [mix(0), mix(1), mix(2), by_255(whole + 0x80) as u8]
}

/// What is drawn before it is laid on the picture: only as big as it has to be, and where it goes.
struct Layer { x: i64, y: i64, im: RgbaImage }
impl Layer {
    fn new(x: i64, y: i64, w: u32, h: u32) -> Self { Layer { x, y, im: RgbaImage::new(w, h) } }
    /// One letter, its line at `y`.
    fn fill(&mut self, face: &Face, glyph: GlyphId, by: f32, x: f32, y: f32, ink: [u8; 4]) {
        let Some(b) = face.glyph_bounding_box(glyph) else { return };
        let (left, top) = ((x + b.x_min as f32 * by).floor() - 1.0, (y - b.y_max as f32 * by).floor() - 1.0);
        // The box is the font's word for how big it is: a broken one is not to take all the memory.
        let room = |n: f32| (n.ceil() as usize + 3).min(8192);
        let (w, h) = (room((b.x_max - b.x_min) as f32 * by), room((b.y_max - b.y_min) as f32 * by));
        let mut pen = Pen { to: Rasterizer::new(w, h), by, x: x - left, y: y - top, began: point(0.0, 0.0), at: point(0.0, 0.0) };
        if face.outline_glyph(glyph, &mut pen).is_none() { return }
        let (left, top) = (left as i64 - self.x, top as i64 - self.y);
        let (wide, high) = (self.im.width() as i64, self.im.height() as i64);
        pen.to.for_each_pixel_2d(|x, y, c| {
            let (x, y) = (left + x as i64, top + y as i64);
            if c <= 0.0 || x < 0 || y < 0 || x >= wide || y >= high { return }
            let p = self.im.get_pixel_mut(x as u32, y as u32);
            for (p, ink) in p.0.iter_mut().zip(ink) { *p = (*p as f32 + (ink as f32 - *p as f32) * c.min(1.0)).round() as u8 }
        });
    }
    fn lay(&mut self, t: &RgbaImage, x: f64, y: f64) {
        let (x, y) = (x.round_ties_even() as i64 - self.x, y.round_ties_even() as i64 - self.y);
        for (a, b, p) in t.enumerate_pixels() {
            let (a, b) = (x + a as i64, y + b as i64);
            if a >= 0 && b >= 0 && a < self.im.width() as i64 && b < self.im.height() as i64 { let to = self.im.get_pixel_mut(a as u32, b as u32); to.0 = over(to.0, p.0) }
        }
    }
    fn onto(&self, im: &mut DynamicImage) {
        let (w, h) = (im.width() as i64, im.height() as i64);
        for (x, y, p) in self.im.enumerate_pixels().filter(|p| p.2.0[3] > 0) {
            let (x, y) = (self.x + x as i64, self.y + y as i64);
            if x < 0 || y < 0 || x >= w || y >= h { continue }
            match im {
                DynamicImage::ImageRgb8(im) => { let to = im.get_pixel_mut(x as u32, y as u32); let [r, g, b] = to.0; to.0.copy_from_slice(&over([r, g, b, 255], p.0)[..3]) }
                DynamicImage::ImageRgba8(im) => { let to = im.get_pixel_mut(x as u32, y as u32); to.0 = over(to.0, p.0) }
                _ => {}
            }
        }
    }
    /// What is under white letters: their own shape in black, softened, this much of it.
    fn shadow(&self, by: f32, how_much: f32) -> Self {
        let (w, h) = (self.im.width() as usize, self.im.height() as usize);
        let mut a: Vec<f32> = self.im.pixels().map(|p| p.0[3] as f32).collect();
        for (w, h) in [(w, h), (h, w)] {
            for _ in 0..3 { a = softened(&a, w, by) }
            a = (0..w).flat_map(|x| (0..h).map(move |y| (x, y))).map(|(x, y)| a[y * w + x]).collect();
        }
        Layer { x: self.x, y: self.y, im: RgbaImage::from_raw(w as u32, h as u32, a.iter().flat_map(|a| [0, 0, 0, (a * how_much) as u8]).collect()).expect("as big as it was") }
    }
}

/// How far each of Pillow's three box blurs looks, for all of them to come close to a real one this wide.
fn reach(by: f32) -> f32 {
    let two = by * by / 3.0;
    let l = (((12.0 * two + 1.0).sqrt() - 1.0) / 2.0).floor();
    l + (2.0 * l + 1.0) * (l * (l + 1.0) - 3.0 * two) / (6.0 * (two - (l + 1.0) * (l + 1.0)))
}
/// Its rows, each the mean of those around it.
fn softened(a: &[f32], w: usize, by: f32) -> Vec<f32> {
    let r = reach(by);
    let (n, rest, whole) = (r as usize, r - r.floor(), 2.0 * r + 1.0);
    let mut out = Vec::with_capacity(a.len());
    for row in a.chunks_exact(w) {
        let at = |i: i64| row[i.clamp(0, w as i64 - 1) as usize];
        let mut sum: f32 = (-(n as i64)..=n as i64).map(at).sum();
        for i in 0..w as i64 {
            out.push((sum + rest * (at(i - n as i64 - 1) + at(i + n as i64 + 1))) / whole);
            sum += at(i + n as i64 + 1) - at(i - n as i64);
        }
    }
    out
}

/// Windows' emoji: one shape on another, each with its own colour. Newer ones have a second kind in the same file, with soft
/// shades, which not every reader of fonts knows: these are the plain ones, as the app always drew them.
fn coloured(face: &Face, glyph: GlyphId) -> Option<Vec<(GlyphId, [u8; 4])>> {
    let table = |name: &[u8; 4]| face.raw_face().table(Tag::from_bytes(name));
    let (shapes, inks) = (table(b"COLR")?, table(b"CPAL")?);
    let two = |t: &[u8], at: usize| Some(u16::from_be_bytes(t.get(at..at + 2)?.try_into().ok()?) as usize);
    let four = |t: &[u8], at: usize| Some(u32::from_be_bytes(t.get(at..at + 4)?.try_into().ok()?) as usize);
    let (all, layers) = (four(shapes, 4)?, four(shapes, 8)?);
    let one = (0..two(shapes, 2)?).map(|n| all + n * 6).find(|at| two(shapes, *at) == Some(glyph.0 as usize))?;
    let first = two(shapes, one + 2)?;
    let colours = four(inks, 8)? + two(inks, 12)? * 4;
    (first..first + two(shapes, one + 4)?).map(|n| {
        let ink = two(shapes, layers + n * 4 + 2)?;
        // The colour of the words around it, which is black here.
        let ink = if ink == 0xffff { [0, 0, 0, 255] } else { let c = inks.get(colours + ink * 4..colours + ink * 4 + 4)?; [c[2], c[1], c[0], c[3]] };
        Some((GlyphId(two(shapes, layers + n * 4)? as u16), ink))
    }).collect()
}

/// Snapchat's caption, as an iPhone draws it: a band of half see-through black across the picture, and white words on it. Its
/// size is the phone's: letters of 17 on a band of 37, across a screen of 390.
fn caption(im: &mut DynamicImage, files: &Files, text: &str, at: &str) {
    let (w, h) = (im.width() as f64, im.height() as f64);
    let Some((f, lines)) = fit(files, Kind::Caption, text, (w * 0.0436).round_ties_even(), w * 0.92) else { return };
    let (each, pad) = (((f.up() + f.down()) * 1.08).round_ties_even(), (f.size * 0.44).round_ties_even());
    let high = each * lines.len() as f64 + pad * 2.0;
    let top = place(&CAPTION, at, 0.55) * h - high / 2.0;
    let top = top.min(h - high).max(0.0).floor();
    // A letter may reach over the band.
    let mut on = Layer::new(0, top as i64, w as u32, high as u32 + 1);
    for p in on.im.pixels_mut() { *p = Rgba([0, 0, 0, 128]) }
    for (i, line) in lines.iter().enumerate() { f.write(&mut on, (w - f.width(line)) / 2.0, top + pad + f.up() + each * i as f64, line, [255; 4]) }
    on.onto(im);
}
fn place(all: &[(&str, f64)], at: &str, usual: f64) -> f64 { all.iter().find(|p| p.0 == at).map_or(usual, |p| p.1) }

/// Snapchat's big text: white and bold, with a soft shadow under it.
fn big_text(im: &mut DynamicImage, files: &Files, text: &str, at: &str) {
    let (w, h) = (im.width() as f64, im.height() as f64);
    let Some((f, lines)) = fit(files, Kind::Big, text, (w * 0.085).round_ties_even(), w * 0.88) else { return };
    let each = ((f.up() + f.down()) * 1.02).round_ties_even();
    let block = each * lines.len() as f64;
    let top = (place(&BIG, at, 0.07) * h).min(h - block).max(0.0).floor();
    let soft = (f.size * 0.07).max(1.5);
    let more = (soft * 4.0).ceil();
    let mut on = Layer::new(0, (top - more) as i64, w as u32, (block + more * 2.0) as u32);
    for (i, line) in lines.iter().enumerate() { f.write(&mut on, (w - f.width(line)) / 2.0, top + f.up() + each * i as f64, line, [255; 4]) }
    let mut under = on.shadow(soft as f32, 0.5);
    under.y += (f.size * 0.035).round_ties_even().max(1.0) as i64;
    under.onto(im);
    on.onto(im);
}

/// Where something this big goes in a corner.
fn in_corner((w, h): (f64, f64), (bw, bh): (f64, f64), at: &str) -> (f64, f64) {
    let (side, top, foot) = ((w * 0.055).round_ties_even(), (h * 0.06).round_ties_even(), (h * 0.08).round_ties_even());
    (if at.ends_with("left") { side } else { w - side - bw }.max(0.0), if at.starts_with("top") { top } else { h - foot - bh }.max(0.0))
}

/// The time and the day, white with a soft shadow.
fn clock(im: &mut DynamicImage, files: &Files, lines: &[(String, Kind, f64)], at: &str) {
    let (w, h) = (im.width() as f64, im.height() as f64);
    let lines: Vec<(Font, &str, f64, f64)> = lines.iter().filter_map(|(t, k, size)| { let f = files.font(*k, *size, t)?; let (w, h) = (f.wide(t).round_ties_even(), ((f.up() + f.down()) * 0.95).round_ties_even()); Some((f, &t[..], w, h)) }).collect();
    let (bw, bh) = (lines.iter().map(|l| l.2).fold(0.0, f64::max), lines.iter().map(|l| l.3).sum::<f64>());
    let (x0, y0) = in_corner((w, h), (bw, bh), at);
    let (off, soft) = ((w * 0.004).round_ties_even().max(1.0), (w * 0.006).round_ties_even().max(1.0));
    let more = (soft * 4.0 + off * 2.0 + bh * 0.2).ceil();
    let mut on = Layer::new((x0 - more) as i64, (y0 - more) as i64, (bw + more * 2.0) as u32, (bh + more * 2.0) as u32);
    let mut y = y0;
    for (f, t, wide, high) in &lines { f.write(&mut on, if at.ends_with("left") { x0 } else { x0 + bw - wide }, y + f.up(), t, [255; 4]); y += high }
    let mut under = on.shadow(soft as f32, 140.0 / 255.0);
    (under.x, under.y) = (under.x + off as i64, under.y + off as i64 * 2);
    under.onto(im);
    on.onto(im);
}

/// Turned a little, on a picture as big as that takes.
fn tilted(t: &RgbaImage, by: f64) -> RgbaImage {
    let (sin, cos) = (by * PI / 180.0).sin_cos();
    let (w, h) = (t.width() as f64, t.height() as f64);
    // As wide as it is from one corner's dot to another's.
    let span = |all: [f64; 4]| all.iter().fold(0.0, |a: f64, b| a.max(*b)).ceil() - all.iter().fold(0.0, |a: f64, b| a.min(*b)).floor();
    let corners = [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| (x / 2.0, y / 2.0));
    let (to_w, to_h) = (span(corners.map(|(x, y)| x * cos - y * sin + w / 2.0)), span(corners.map(|(x, y)| x * sin + y * cos + h / 2.0)));
    // How much each of the four places around it counts.
    let near = |x: f64| { let x = x.abs(); if x < 1.0 { (1.5 * x - 2.5) * x * x + 1.0 } else if x < 2.0 { ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0 } else { 0.0 } };
    RgbaImage::from_fn(to_w as u32, to_h as u32, |x, y| {
        let (dx, dy) = (x as f64 + 0.5 - to_w / 2.0, y as f64 + 0.5 - to_h / 2.0);
        let (x, y) = (dx * cos - dy * sin + w / 2.0, dx * sin + dy * cos + h / 2.0);
        if x < 0.0 || y < 0.0 || x >= w || y >= h { return Rgba([0; 4]) }
        let (x, y) = (x - 0.5, y - 0.5);
        let mut all = [0.0; 4];
        for j in y.floor() as i64 - 1..=y.floor() as i64 + 2 { for i in x.floor() as i64 - 1..=x.floor() as i64 + 2 {
            let (p, k) = (t.get_pixel(i.clamp(0, w as i64 - 1) as u32, j.clamp(0, h as i64 - 1) as u32).0, near(x - i as f64) * near(y - j as f64));
            let a = p[3] as f64 / 255.0;
            for c in 0..3 { all[c] += p[c] as f64 * a * k }
            all[3] += a * k;
        } }
        let a = all[3].clamp(0.0, 1.0);
        Rgba([0, 1, 2, 3].map(|c| if a <= 0.0 { 0 } else if c == 3 { (a * 255.0).round() as u8 } else { (all[c] / a).round().clamp(0.0, 255.0) as u8 }))
    })
}

/// One to three emoji, large and a little askew, from a corner inwards.
fn stickers(im: &mut DynamicImage, files: &Files, all: &[Value], at: &str, askew: impl Fn() -> f64) {
    let (w, h) = (im.width() as f64, im.height() as f64);
    let size = (w * 0.15).round_ties_even().max(1.0);
    let each = (size * 0.9).round_ties_even();
    let all = all.iter().filter_map(Value::as_str).flat_map(pieces).filter_map(|p| match p { Piece::Emoji(e) => Some(e), _ => None }).take(3);
    for (i, one) in all.enumerate() {
        let Some(t) = files.tile(&one, size as u32) else { continue };
        let t = tilted(&t, askew() * 28.0 - 14.0);
        let (tw, th) = (t.width() as f64, t.height() as f64);
        let (x, y) = in_corner((w, h), (tw, th), at);
        let x = if at.ends_with("left") { x + i as f64 * each } else { x - i as f64 * each };
        Layer { x: x.min(w - tw).max(0.0) as i64, y: y as i64, im: t }.onto(im);
    }
}

/// The corner that is wanted, or the nearest that nothing else is in: the same side further down or up, then across.
fn free<'a>(want: &'a str, taken: Option<&str>, big: Option<&str>) -> &'a str {
    let want = if CORNERS.contains(&want) { want } else { "bottom-right" };
    let (v, h) = want.split_once('-').unwrap_or(("bottom", "right"));
    let (other_v, other_h) = (if v == "top" { "bottom" } else { "top" }, if h == "left" { "right" } else { "left" });
    [(v, h), (other_v, h), (v, other_h), (other_v, other_h)].into_iter().filter_map(|(v, h)| CORNERS.into_iter().find(|c| *c == format!("{v}-{h}")))
        .find(|c| Some(*c) != taken && !big.is_some_and(|b| matches!(b, "top" | "bottom") && c.starts_with(b))).unwrap_or(want)
}

/// The picture with all of it drawn on, each where nothing else is: a filter first, then words, then stickers.
pub fn draw(mut im: DynamicImage, what: &Map<String, Value>, files: &Files, language: &str, now: NaiveDateTime, askew: impl Fn() -> f64) -> DynamicImage {
    let s = |k: &str| what.get(k).and_then(Value::as_str);
    if let Some(look) = s("look") { im = looks::apply(im, look, 0.75) }
    if !matches!(im, DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_)) { im = if im.color().has_alpha() { im.into_rgba8().into() } else { im.into_rgb8().into() } }
    let big = s("big_text").map(|_| s("big_text_pos").unwrap_or("top"));
    let (time, day) = (what.contains_key("time"), what.contains_key("day"));
    let corner = (time || day).then(|| free(s("sticker_pos").unwrap_or("top-right"), None, big));
    if let Some(text) = s("big_text") { big_text(&mut im, files, text, big.unwrap_or("top")) }
    if let Some(text) = s("caption") {
        let at = s("caption_pos").unwrap_or("middle");
        caption(&mut im, files, text, match (big, at) { (Some("bottom"), "lower") => "upper", (Some("middle"), "middle") => "lower", (Some("top"), "upper") => "middle", _ => at });
    }
    if let Some(at) = corner {
        let w = im.width() as f64;
        let mut lines = Vec::new();
        if time { lines.push((time_there(now, language), Kind::Time, w * 0.13)) }
        if day { lines.push((day_there(now, language).into(), Kind::Day, w * 0.065)) }
        clock(&mut im, files, &lines, at);
    }
    if let Some(all) = what.get("emoji").and_then(Value::as_array) {
        let want = s("emoji_pos").unwrap_or_else(|| corner.map_or("bottom-right", across));
        stickers(&mut im, files, all, free(want, corner, big), askew);
    }
    im
}

/// 10:42 in English, without saying which half of the day, as the sticker does, and 22:42 everywhere else.
fn time_there(now: NaiveDateTime, language: &str) -> String {
    if language.to_lowercase().starts_with("en") || language.is_empty() { format!("{}:{:02}", match now.hour() % 12 { 0 => 12, h => h }, now.minute()) } else { now.format("%H:%M").to_string() }
}
fn day_there(now: NaiveDateTime, language: &str) -> &'static str {
    let all = match &language.to_lowercase().chars().take(2).collect::<String>()[..] {
        "fr" => ["Lundi", "Mardi", "Mercredi", "Jeudi", "Vendredi", "Samedi", "Dimanche"],
        "es" => ["Lunes", "Martes", "Mi\u{e9}rcoles", "Jueves", "Viernes", "S\u{e1}bado", "Domingo"],
        "de" => ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"],
        "it" => ["Luned\u{ec}", "Marted\u{ec}", "Mercoled\u{ec}", "Gioved\u{ec}", "Venerd\u{ec}", "Sabato", "Domenica"],
        "pt" => ["Segunda", "Ter\u{e7}a", "Quarta", "Quinta", "Sexta", "S\u{e1}bado", "Domingo"],
        "nl" => ["Maandag", "Dinsdag", "Woensdag", "Donderdag", "Vrijdag", "Zaterdag", "Zondag"],
        _ => ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
    };
    all[now.weekday().num_days_from_monday() as usize]
}

/// What it is drawn on: the picture, or its original when a filter comes with it, for two are never on each other.
fn beneath(p: &Paths, who: &str, path: &Path, what: &Map<String, Value>) -> Result<Vec<u8>, String> {
    let original = what.contains_key("look").then(|| looks::original(p, &db::pictures(&open(p), who).remove(&*path.file_name()?.to_string_lossy())?.original)).flatten();
    fs::read(original.as_deref().unwrap_or(path)).map_err(|e| py::os_error(&e))
}
fn now_there(cfg: &Value) -> NaiveDateTime { hours::there(&get(cfg, "bot.timezone").map(py::text_or_empty).unwrap_or_default(), clock::secs() as i64) }

/// Copies that were left behind, once none can still be waiting to go: Snapchat's wait out its quiet hours.
fn sweep(folder: &Path) {
    let old = |e: &fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m.elapsed().is_ok_and(|a| a > Duration::from_secs(12 * 3600)));
    for e in fs::read_dir(folder).into_iter().flatten().flatten().filter(old) {
        if e.path().is_dir() { for inner in fs::read_dir(e.path()).into_iter().flatten().flatten() { let _ = fs::remove_file(inner.path()); } let _ = fs::remove_dir(e.path()); }
        else { let _ = fs::remove_file(e.path()); }
    }
}

/// The picture to send: a copy with what the model added, or itself when it adds nothing. Whatever goes wrong, a picture goes.
pub async fn copy(ai: &Ai, cfg: &Value, f: &For<'_>, path: &Path, about: &About<'_>, say: impl Fn(&str)) -> PathBuf {
    let (set, name) = (set(cfg), path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    if set.kinds.is_empty() || ending(&name) == "mp4" { return path.into() }
    let what = plan(ai, cfg, f, about, &set.kinds).await.unwrap_or_default();
    if what.is_empty() { say(&format!("[PIC] It sent {name} as it is")); return path.into() }
    let apple = drawn(&ai.paths, &what).await;
    let _turn = WORK.acquire().await;
    let (p, who, from, language, now, added) = (ai.paths.clone(), f.persona.to_string(), path.to_path_buf(), about.language.to_string(), now_there(cfg), told(&what));
    let made = tokio::task::spawn_blocking(move || -> Result<Option<PathBuf>, String> {
        let data = beneath(&p, &who, &from, &what)?;
        if pictures::moves(Cursor::new(&data)) { return Ok(None) }
        let im = draw(pictures::open(&data, WHOLE)?, &what, &Files::new(&what, apple), &language, now, chance);
        let clear = im.as_rgba8().is_some_and(|p| p.pixels().any(|p| p.0[3] < 255));
        let (data, kind) = pictures::save(im, if clear { "png" } else { "jpg" }, pictures::colours(&data).as_deref())?;
        let folder = p.config("temp").join("touched");
        sweep(&folder);
        let to = folder.join(format!("{}_{:010x}.{kind}", stem(&from.file_name().unwrap_or_default().to_string_lossy()), getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
        write_whole(&to, data).map_err(|e| py::os_error(&e))?;
        Ok(Some(to))
    }).await.unwrap_or_else(|e| Err(e.to_string()));
    match made {
        Ok(Some(to)) => { say(&format!("[PIC] Added {added} to {name}")); to }
        Ok(None) => path.into(),
        Err(e) => { say(&format!("[PIC] Sent {name} as it is: {e}")); path.into() }
    }
}

// ── To see it first ──

/// All of it at once, to see how each is drawn.
fn sample(kinds: &[&str], language: &str) -> Map<String, Value> {
    let (said, big) = match &language.to_lowercase().chars().take(2).collect::<String>()[..] { "fr" => ("j'arrive", "coucou"), "es" => ("ya voy", "holaa"), "de" => ("bin unterwegs", "hallo"), "it" => ("sto arrivando", "ciaoo"), "pt" => ("t\u{f4} chegando", "oii"), "nl" => ("onderweg", "hoii"), _ => ("on my way", "hiii") };
    let (mut to, has) = (Map::new(), |k: &str| kinds.contains(&k));
    let mut put = |all: &[(&str, Value)]| to.extend(all.iter().map(|(k, v)| (k.to_string(), v.clone())));
    if has("caption") { put(&[("caption", format!("{said} \u{2728}").into()), ("caption_pos", "lower".into())]) }
    if has("big_text") { put(&[("big_text", format!("{big} \u{1f618}").into()), ("big_text_pos", "top".into())]) }
    if has("time") { put(&[("time", true.into())]) }
    if has("day") { put(&[("day", true.into())]) }
    if has("time") || has("day") { put(&[("sticker_pos", "top-left".into())]) }
    if has("emoji") { put(&[("emoji", json!(["\u{1f60d}", "\u{1f525}"])), ("emoji_pos", "bottom-right".into())]) }
    if has("look") { put(&[("look", "warm".into())]) }
    to
}

/// What the AI would add to this one, drawn, or all it may add at once.
pub async fn preview(p: Paths, ai: Arc<Ai>, who: String, b: Value) -> Answer {
    let (q, of, id) = (p.clone(), py::text_or_empty(&b["name"]), py::text_or_empty(&b["id"]));
    let (who, path, cfg, shows) = away(move || {
        let who = gallery::whose(&q, &who)?;
        let folder = personas::pictures(&q, &who);
        let Some(file) = gallery::find(&folder, &of, &id) else { return no(404, "picture not found") };
        let shows = db::pictures(&open(&q), &who).remove(&file).unwrap_or_default().description;
        let cfg = config::scoped(&q, &who).map(|c| (*c.1).clone()).unwrap_or_default();
        Ok((who, folder.join(file), cfg, shows))
    }).await?;
    let nothing = |said: &str| Ok(json!({ "ok": true, "spec": {}, "image": "", "said": said, "note": said }).into());
    if gallery::is_video(&path.to_string_lossy()) { return nothing("A video is sent as it is.") }
    let kinds = b["kinds"].as_array().map_or_else(|| set(&cfg).kinds, |k| kinds(k));
    if kinds.is_empty() { return no(400, "nothing is allowed on the pictures") }
    let language = get(&cfg, "bot.default_language").map(py::text_or_empty).filter(|l| !l.is_empty()).unwrap_or("en".into());
    let all = py::truthy(&b["all"]);
    let what = if all { sample(&kinds, &language) } else {
        let f = For { job: "small", persona: &who, account: "pictures", chat: "", hurry: false, first: None, turn: 0 };
        let about = About { shows: &shows, recent: &["them: send a pic".into()], language: &language, ..About::default() };
        match plan(&ai, &cfg, &f, &about, &kinds).await { Ok(what) => what, Err(e) => return no(502, format!("the AI could not be asked: {e}")) }
    };
    if what.is_empty() { return nothing("It would send this one as it is.") }
    let (apple, now, said, spec) = (drawn(&p, &what).await, now_there(&cfg), told(&what), Value::from(what.clone()));
    let _turn = WORK.acquire().await;
    let image = away(move || {
        let data = beneath(&p, &who, &path, &what).or_else(|e| no(500, e))?;
        if pictures::moves(Cursor::new(&data)) { return Ok(None) }
        let im = pictures::open(&data, WHOLE).or_else(|e| no(500, e))?;
        let im = flat(looks::fit(draw(im, &what, &Files::new(&what, apple), &language, now, chance), 720)).into_rgb8();
        quick(&im, 86).map(Some).or_else(|e| no(500, e))
    }).await?;
    let Some(image) = image else { return nothing("An animated picture is sent as it is.") };
    Ok(json!({ "ok": true, "spec": spec, "said": said, "sample": all, "note": if all { "Everything it can add, all at once.".into() } else { format!("It added {said}.") }, "image": pictures::url("jpeg", &image) }).into())
}
