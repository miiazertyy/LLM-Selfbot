//! The socials that only have a website (app/platforms/snapchat/*bot.js, runner_core.js, sitewatch.js), in an account's own Chrome
//! (chrome/): what their pages are read with, and what a person does on one. The functions that run inside a page, and the words
//! and places they look for, are the Node runners' own (scripts/page_tables.mjs writes the .json files here).
/// Whether something is so before that many milliseconds are over.
macro_rules! soon {
    ($ms:expr, $so:expr) => {{
        let end = tokio::time::Instant::now() + std::time::Duration::from_millis($ms);
        loop { if $so { break true } if tokio::time::Instant::now() >= end { break false } tokio::time::sleep(std::time::Duration::from_millis(100)).await }
    }};
}

/// Patterns, each made once.
macro_rules! re { ($($name:ident = $re:literal;)*) => { $(static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("a pattern"));)* } }

pub mod instagram;
pub mod reddit;
pub mod seat;
pub mod tiktok;
pub mod when;
pub mod x;

use crate::{chrome::{Element, Got, Tab}, clock, dice::Dice, gallery::lock, paths::{Paths, write_whole}, py};
use base64::{Engine, prelude::BASE64_STANDARD};
use indexmap::IndexMap;
use regex_lite::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashSet, fs, path::PathBuf, sync::{LazyLock, Mutex}, time::Duration};
use tokio::time::{Instant, sleep};

static SHARED: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("shared.json")).expect("the tables"));

/// A site: where things are on its pages, the functions to read them, and what it says when it won't do something.
pub struct Site { all: &'static Value, sel: Value, warnings: Vec<(Regex, String)> }

/// What a page says right now: in the places where it complains, and the whole of a page with hardly anything on it, as one of an error is.
#[derive(Default)]
pub struct Said(String);

/// The places where sites say what went wrong, beside their own.
const WRONG: [&str; 4] = ["[role='alert']", "[slot='error']", "[slot='error-message']", "dialog[open]"];

/// Everything there, and in the shadow roots under it.
const SAID: &str = r#"(all) => {
  const roots = [document], out = [];
  for (let i = 0; i < roots.length && roots.length < 3000; i++) {
    for (const q of all) try { for (const e of roots[i].querySelectorAll(q)) out.push(e.innerText || e.textContent || ""); } catch { /* not one this page reads */ }
    for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot);
  }
  const page = document.body ? document.body.innerText : "";
  return [...out, page.length < 1500 ? page : ""].join("\n").slice(0, 6000);
}"#;

/// The first of these in something, and with `out` going outwards from it: the button beside a box, and not one further up the page.
const NEAR: &str = r#"(e, all, out) => {
  const under = (host, q) => {
    const roots = host.shadowRoot ? [host.shadowRoot, host] : [host];
    for (let i = 0; i < roots.length && roots.length < 300; i++) {
      try { const f = roots[i].querySelector(q); if (f) return f; } catch { return null; }
      for (const x of roots[i].querySelectorAll("*")) if (x.shadowRoot) roots.push(x.shadowRoot);
    }
    return null;
  };
  for (let at = e; at; at = !out ? null : at.parentElement || at.parentNode?.host || (at === document ? null : document)) for (const q of all) { const f = under(at, q); if (f) return f; }
  return null;
}"#;

const SEEN: &str = r#"(all) => { for (const q of all) for (const e of document.querySelectorAll(q)) if (e.getClientRects().length && !e.disabled) return e.closest('div[role="button"], button') || e; return null; }"#;

/// A file from the page's own site or from where it has its pictures. With its cookies only to itself: the others answer everybody, and
/// a browser takes no such answer to a question that carries them.
const FETCH: &str = r#"async (u) => {
  const r = await fetch(u, { credentials: new URL(u, location.href).origin === location.origin ? "include" : "omit" });
  if (!r.ok) throw new Error("it answered " + r.status);
  const b = await r.blob();
  if (b.size > 40 << 20) throw new Error("it is too big");
  return [b.type, await new Promise((ok, no) => { const f = new FileReader(); f.onload = () => ok(f.result.slice(f.result.indexOf(",") + 1)); f.onerror = no; f.readAsDataURL(b); })];
}"#;

impl Site {
    /// With this computer's own corrections in front: config/sitefixes/<platform>.json, for a page that was changed.
    pub fn of(id: &str, all: &'static Value, p: &Paths, say: impl Fn(&str)) -> Self {
        let mut sel = all["sel"].clone();
        let file = p.config("sitefixes").join(format!("{id}.json"));
        let fixes: Map<String, Value> = match fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| { say(&format!("{} could not be read, so it is left out: {e}", file.display())); Map::new() }),
            Err(_) => Map::new(),
        };
        let list = |v: &Value| -> Vec<Value> { let one = [v.clone()]; v.as_array().map_or(&one[..], |a| a).iter().filter(|v| v.as_str().is_some_and(|s| !s.is_empty())).cloned().collect() };
        let mut done = Vec::new();
        for (key, v) in &fixes {
            let mut fix = list(v);
            if fix.is_empty() || sel.get(key).is_none() { say(&format!("{id}.json: nothing is called {key}")); continue }
            for old in list(&sel[key]) { if !fix.contains(&old) { fix.push(old) } }
            sel[key] = fix.into();
            done.push(&**key);
        }
        if !done.is_empty() { say(&format!("Using this computer's fixes for: {}", done.join(", "))) }
        let warnings = all["warnings"].as_array().into_iter().flatten().filter_map(|w| Some((regex(&w[0], &w[1])?, py::text(&w[2])))).collect();
        Site { all, sel, warnings }
    }

    pub fn sel(&self, what: &str) -> &Value { &self.sel[what] }
    /// All of these places, and some more.
    pub fn any(&self, what: &[&str], more: &[&str]) -> Value { what.iter().flat_map(|w| self.sel(w).as_array().into_iter().flatten().cloned()).chain(more.iter().map(|m| Value::from(*m))).collect() }

    /// What is on the page, by one of the functions for it.
    pub async fn reads(&self, t: &Tab, what: &str, me: &Value) -> Value { t.eval(self.all["run"][what].as_str().unwrap_or(""), &[&self.sel, me]).await.unwrap_or_default() }

    /// The same, for one that has to be told something else.
    pub async fn told(&self, t: &Tab, what: &str, with: &[&Value]) -> Value { t.eval(self.all["run"][what].as_str().unwrap_or(""), with).await.unwrap_or_default() }

    /// What one of them finds on the page.
    pub async fn finds(&self, t: &Tab, what: &str, with: &[&Value]) -> Option<Element> { t.one(self.all["run"][what].as_str().unwrap_or(""), with).await }

    /// A list, a screenful at a time and each row once: a site takes rows off the page as they go by.
    pub async fn reads_down(&self, hand: &Hand, t: &Tab, what: &str, me: &Value, steps: usize, most: usize) -> Vec<Value> {
        let mut all: IndexMap<String, Value> = IndexMap::new();
        for step in 0..=steps {
            let before = all.len();
            if let Value::Array(rows) = self.reads(t, what, me).await { for r in rows { let id = ["id", "conversation", "handle", "name"].iter().map(|k| py::text_or_empty(&r[k])).find(|v| !v.is_empty()).unwrap_or_default(); if !id.is_empty() { all.entry(id).or_insert(r); } } }
            if step > 0 && all.len() == before || step == steps || all.len() >= most { break }
            let _ = t.eval("() => { const e = document.scrollingElement || document.documentElement; e.scrollBy(0, e.clientHeight * 0.8); }", &[]).await;
            hand.rest(700.0, 1300.0).await;
        }
        all.into_values().take(most).collect()
    }

    /// Whether one of these is on the page itself.
    pub async fn has(&self, t: &Tab, what: &str) -> bool { t.eval("(all) => all.some((q) => !!document.querySelector(q))", &[self.sel(what)]).await == Ok(true.into()) }

    /// What is there and can be seen, or the button around it.
    pub async fn seen(&self, t: &Tab, what: &str) -> Option<Element> { self.seen_of(t, self.sel(what)).await }
    pub async fn seen_of(&self, t: &Tab, all: &Value) -> Option<Element> { t.one(SEEN, &[all]).await }

    /// The first thing with these words on it. `within`: where to look for it.
    pub async fn presses(&self, t: &Tab, say: &str, within: &Value) -> bool {
        let words = &self.all["say"][say];
        self.presses_called(t, &words[0], &words[1], within).await
    }
    pub async fn presses_called(&self, t: &Tab, words: &Value, flags: &Value, within: &Value) -> bool {
        t.eval(self.all["run"]["clickSaid"].as_str().unwrap_or(""), &[words, flags, within]).await.is_ok_and(|v| py::truthy(&v))
    }
    /// A button of one post, or of one comment.
    pub async fn presses_on(&self, t: &Tab, host: &Value, id: &str, what: &str) -> Got<()> {
        let got = t.eval(self.all["run"]["clickDeep"].as_str().unwrap_or(""), &[host, &id.into(), self.sel(what)]).await?;
        if got["ok"] == true { Ok(()) } else { Err(Some(py::text_or_empty(&got["reason"])).filter(|w| !w.is_empty()).unwrap_or("not on the page".into())) }
    }
    pub async fn beside(&self, e: &Element, what: &str) -> Option<Element> { e.one(NEAR, &[self.sel(what), &true.into()]).await }
    pub async fn under(&self, e: &Element, what: &str) -> Option<Element> { e.one(NEAR, &[self.sel(what), &false.into()]).await }

    /// A check is on the screen now that only a person can pass. One that is loaded out of sight is on most pages.
    pub async fn checks(&self, t: &Tab) -> bool {
        // Some say so in words as well, where nothing marks it.
        t.eval(SHARED["checkShown"].as_str().unwrap_or(""), &[self.sel("captcha")]).await == Ok(true.into()) || self.all["run"]["asked"].is_string() && self.told(t, "asked", &[]).await == true
    }

    /// `own`: the places of its own where this site says what is wrong.
    pub async fn said(&self, t: &Tab, own: &[&str]) -> Said {
        let all: Vec<Value> = own.iter().flat_map(|k| self.sel(k).as_array().into_iter().flatten().cloned()).chain(WRONG.map(Value::from)).collect();
        Said(t.eval(SAID, &[&all.into()]).await.map(|v| py::text_or_empty(&v)).unwrap_or_default())
    }
    /// What it complains of now that it didn't before, in a line for the card.
    pub fn complains(&self, before: &Said, now: &Said) -> Option<&str> {
        self.warnings.iter().find(|(re, _)| re.find_iter(&now.0).count() > re.find_iter(&before.0).count()).map(|(_, line)| &**line)
    }

    /// A file, and what kind it is.
    pub async fn fetches(&self, t: &Tab, url: &str) -> Got<(Vec<u8>, String)> {
        if !url.starts_with("https://") && !url.starts_with("blob:https://") { return Err("it has no address".into()) }
        let v = t.eval(FETCH, &[&url.into()]).await?;
        let data = BASE64_STANDARD.decode(v[1].as_str().unwrap_or("")).map_err(|_| "nothing came back")?;
        if data.is_empty() { Err("nothing came back".into()) } else { Ok((data, py::text_or_empty(&v[0]))) }
    }
}

/// One part of something that matches.
fn part(re: &LazyLock<Regex>, s: &str) -> Option<String> { re.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str().to_string()) }

fn regex(source: &Value, flags: &Value) -> Option<Regex> { RegexBuilder::new(source.as_str()?).case_insensitive(flags.as_str()?.contains('i')).build().ok() }

/// How a person does it: with pauses, and a letter at a time.
pub struct Hand { pub pace: f64, dice: Mutex<Dice> }
impl Default for Hand { fn default() -> Self { Hand { pace: clock::waits(), dice: Mutex::default() } } }

impl Hand {
    pub fn between(&self, low: f64, high: f64) -> f64 { lock(&self.dice).between(low, high) }
    fn ms(&self, ms: f64) -> Duration { Duration::from_secs_f64((ms * self.pace / 1000.0).max(0.0)) }
    /// In thousandths of a second.
    pub async fn rest(&self, low: f64, high: f64) { sleep(self.ms(self.between(low, high))).await }

    pub async fn clicks(&self, e: &Element) -> Got<()> { e.click(self.ms(self.between(40.0, 100.0))).await }

    /// Typed, as the editors on these sites only hear keys. A line goes on with Shift and Enter, because Enter alone sends.
    pub async fn writes(&self, t: &Tab, e: &Element, text: &str) -> Got<()> {
        self.clicks(e).await?;
        self.rest(120.0, 320.0).await;
        // What was left in it isn't sent along.
        if e.eval("(e) => (e.value ?? e.innerText ?? '').trim()", &[]).await.is_ok_and(|v| v != "") { e.empties().await? }
        self.types(t, text).await
    }
    /// After what the site has put in the box.
    pub async fn adds(&self, t: &Tab, e: &Element, text: &str) -> Got<()> {
        self.clicks(e).await?;
        self.rest(120.0, 320.0).await;
        t.press("End").await?;
        self.types(t, text).await
    }
    async fn types(&self, t: &Tab, text: &str) -> Got<()> {
        let sign = |c: char| c > '\u{ffff}' || matches!(c, '\u{2190}'..='\u{2bff}' | '\u{fe0f}' | '\u{200d}');
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            // An emoji is often several letters, which belong together.
            let signs = &rest[..rest.find(|c| !sign(c)).unwrap_or(rest.len())];
            let held = self.ms(self.between(80.0, 220.0));
            match c {
                _ if !signs.is_empty() => { sleep(held).await; t.puts(signs).await?; rest = &rest[signs.len()..]; continue }
                '\n' => { t.down("Shift").await?; t.press("Enter").await?; t.up("Shift").await? }
                '\r' => {}
                c => t.types(c, held).await?,
            }
            rest = &rest[c.len_utf8()..];
        }
        Ok(())
    }
}

/// What may still be done today, in a file so that starting again is no new day. The day turns when it does here.
pub struct Budget { file: PathBuf, limits: Vec<(&'static str, i64)> }

impl Budget {
    pub fn new(file: PathBuf, limits: Vec<(&'static str, i64)>) -> Self { Budget { file, limits } }
    fn load(&self) -> Map<String, Value> {
        let all: Value = fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if all["day"] == when::day(clock::now()) { all["counts"].as_object().cloned().unwrap_or_default() } else { Map::new() }
    }
    pub fn used(&self, what: &str) -> i64 { self.load().get(what).and_then(py::int).unwrap_or(0) }
    pub fn left(&self, what: &str) -> i64 { (self.limits.iter().find(|(k, _)| *k == what).map_or(0, |(_, n)| *n) - self.used(what)).max(0) }
    pub fn allows(&self, what: &str) -> bool { self.left(what) > 0 }
    pub fn spends(&self, what: &str) {
        let mut all = self.load();
        all.insert(what.into(), (all.get(what).and_then(py::int).unwrap_or(0) + 1).into());
        let _ = write_whole(&self.file, json!({ "day": when::day(clock::now()), "counts": all }).to_string());
    }
    pub fn table(&self, of: impl Fn(&Self, &str) -> i64) -> Value { self.limits.iter().map(|(k, _)| (k.to_string(), of(self, k).into())).collect::<Map<_, _>>().into() }
}

/// What was answered already, so that nothing is twice: the last 300 in each of the last 200 chats.
#[derive(Default)]
pub struct Known(IndexMap<String, IndexMap<String, ()>>);

impl Known {
    pub fn has(&self, chat: &str, key: &str) -> bool { self.0.get(chat).is_some_and(|all| all.contains_key(key)) }
    /// Whether it is new. From now on it isn't.
    pub fn is_new(&mut self, chat: &str, key: &str) -> bool {
        if self.0.len() >= 200 && !self.0.contains_key(chat) { self.0.shift_remove_index(0); }
        let all = self.0.entry(chat.into()).or_default();
        if all.insert(key.into(), ()).is_some() { return false }
        if all.len() > 300 { all.shift_remove_index(0); }
        true
    }
}

/// For when a page is changed: what should always be on it is looked for now and then, on what is open already. Looks for nothing more.
pub struct Watch { next: Instant, missed: IndexMap<&'static str, u32>, said: HashSet<&'static str> }
impl Default for Watch { fn default() -> Self { Watch { next: Instant::now() + Self::every(), missed: IndexMap::new(), said: HashSet::new() } } }

impl Watch {
    fn every() -> Duration { Duration::from_secs_f64(600.0 * clock::waits()) }
    pub fn due(&mut self) -> bool { let due = Instant::now() >= self.next; if due { self.next = Instant::now() + Self::every() } due }
    pub fn looked(&mut self, what: &'static str, there: bool) { let n = self.missed.entry(what).or_default(); *n = if there { 0 } else { *n + 1 } }
    /// What hasn't been there three times running, when that isn't what it was the last time.
    pub fn news(&mut self) -> Option<Vec<&'static str>> {
        let all: Vec<_> = self.missed.iter().filter(|(_, n)| **n >= 3).map(|(k, _)| *k).collect();
        let now = all.iter().copied().collect();
        if now == self.said { return None }
        self.said = now;
        Some(all)
    }
}

/// The six digits an authenticator app would show for this key (RFC 6238).
pub fn six_digits(key: &str, at: u64) -> Option<String> {
    let (mut secret, mut bits, mut n) = (Vec::new(), 0u32, 0);
    for c in key.bytes().filter(|c| !matches!(c, b' ' | b'-' | b'=')) {
        let v = match c.to_ascii_uppercase() { c @ b'A'..=b'Z' => c - b'A', c @ b'2'..=b'7' => c - b'2' + 26, _ => return None };
        (bits, n) = (bits << 5 | u32::from(v), n + 5);
        if n >= 8 { n -= 8; secret.push((bits >> n) as u8); bits &= (1 << n) - 1 }
    }
    if secret.is_empty() { return None }
    if secret.len() > 64 { secret = Sha1::digest(&secret).to_vec() }
    secret.resize(64, 0);
    let pad = |with: u8| -> Vec<u8> { secret.iter().map(|b| b ^ with).collect() };
    let inner = Sha1::new().chain_update(pad(0x36)).chain_update((at / 30).to_be_bytes()).finalize();
    let mac = Sha1::new().chain_update(pad(0x5c)).chain_update(inner).finalize();
    let from = (mac[19] & 15) as usize;
    Some(format!("{:06}", (u32::from_be_bytes([mac[from], mac[from + 1], mac[from + 2], mac[from + 3]]) & 0x7fff_ffff) % 1_000_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("llm-sites-{name}-{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn its_digits() {
        // RFC 6238's own, the last six of each.
        let key = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        for (at, code) in [(59, "287082"), (1111111109, "081804"), (1111111111, "050471"), (1234567890, "005924"), (2000000000, "279037"), (20000000000, "353130")] { assert_eq!(six_digits(key, at).as_deref(), Some(code)) }
        assert_eq!(six_digits("gezd gnbv-gy3t qojq GEZDGNBVGY3TQOJQ==", 59).as_deref(), Some("287082"));
        assert_eq!((six_digits("", 59), six_digits("no 0189", 59)), (None, None));
    }

    #[test]
    fn a_page_that_was_changed() {
        let d = folder("fixes");
        let (p, said) = (Paths { data: d.clone() }, Mutex::new(Vec::new()));
        let say = |l: &str| lock(&said).push(l.to_string());
        fs::create_dir_all(p.config("sitefixes")).unwrap();
        fs::write(p.config("sitefixes").join("reddit.json"), r#"{ "feed": ["div.new", "shreddit-feed"], "post": "a.post", "nothing": ["x"], "toast": [3] }"#).unwrap();
        let s = Site::of("reddit", &reddit::TABLE, &p, say);
        assert_eq!((s.sel("feed"), &s.sel("post")[0], &s.sel("post")[1]), (&json!(["div.new", "shreddit-feed", "main [data-testid=\"posts-list\"]"]), &json!("a.post"), &json!("shreddit-post")));
        assert_eq!(*lock(&said), ["reddit.json: nothing is called nothing", "reddit.json: nothing is called toast", "Using this computer's fixes for: feed, post"]);
        let said = |t: &str| Said(t.into());
        // What people write on a page is there before, and doesn't count.
        assert_eq!(s.complains(&said("they got suspended"), &said("they got suspended")), None);
        assert_eq!(s.complains(&said("they got suspended"), &said("they got suspended\nYour account is Suspended")), Some("Reddit has suspended the account. A person has to sort that out."));
        assert_eq!(s.complains(&said(""), &said("You're doing that too much. Try again in 9 minutes.")), Some("Reddit says it is doing that too much. It waits."));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn so_much_a_day() {
        let d = folder("day");
        let b = Budget::new(d.join("b.json"), vec![("likes", 2), ("posts", 0)]);
        assert!(b.allows("likes") && !b.allows("posts") && !b.allows("anything"));
        b.spends("likes");
        b.spends("likes");
        assert_eq!((b.used("likes"), b.left("likes"), b.table(Budget::left)), (2, 0, json!({ "likes": 0, "posts": 0 })));
        fs::write(d.join("b.json"), r#"{ "day": "2001-01-01", "counts": { "likes": 2 } }"#).unwrap();
        assert_eq!(b.left("likes"), 2);
        fs::remove_dir_all(d).unwrap();
        let mut k = Known::default();
        assert!(k.is_new("a", "1") && !k.is_new("a", "1") && k.is_new("b", "1"));
        let mut w = Watch::default();
        assert!(!w.due());
        for _ in 0..3 { assert_eq!(w.news(), None); w.looked("the list", false); w.looked("the page", true) }
        assert_eq!((w.news(), w.news()), (Some(vec!["the list"]), None));
        w.looked("the list", true);
        assert_eq!(w.news(), Some(vec![]));
    }
}
