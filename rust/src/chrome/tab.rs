//! A tab: what a page says, and what a person does on it.
use super::{Dress, Got, Life, SLOW, Seen, Wire, keys};
use crate::gallery::lock;
use futures_util::FutureExt;
use serde_json::{Value, json};
use std::{path::Path, sync::{Arc, atomic::{AtomicU32, Ordering::Relaxed}}, time::Duration};
use tokio::time::{Instant, sleep, timeout};

/// Looks for the first of these that is there. `deep`: in the shadow roots under the page too, where some sites keep their buttons.
const FIND: &str = r#"(all, deep, top) => {
  const roots = [document];
  const reach = () => { for (let i = 0; i < roots.length && roots.length < 4000; i++) for (const e of roots[i].querySelectorAll("*")) if (e.shadowRoot) roots.push(e.shadowRoot); };
  let reached = false;
  for (const q of all) {
    if (top) try { const e = document.querySelector(q); if (e) return e; } catch { continue; }
    if (!deep) continue;
    if (!reached) { reached = true; reach(); }
    for (const r of roots) try { const e = r.querySelector(q); if (e) return e; } catch { break; }
  }
  return null;
}"#;

#[derive(Clone)]
pub struct Tab { w: Arc<Wire>, pub(super) target: String, session: String, seen: Arc<Seen>, held: Arc<AtomicU32> }

/// Something on a page. It is let go of with this.
pub struct Element { tab: Tab, id: String }
impl Drop for Element { fn drop(&mut self) { self.tab.w.tell(&self.tab.session, "Runtime.releaseObject", json!({ "objectId": self.id })) } }

fn thrown(v: &Value) -> Option<String> {
    let e = v.get("exceptionDetails")?;
    let why = e["exception"]["description"].as_str().or(e["exception"]["value"].as_str()).or(e["text"].as_str()).unwrap_or("it threw");
    Some(why.lines().next().unwrap_or("").into())
}

impl Tab {
    pub(super) async fn on(w: &Arc<Wire>, target: &str, d: &Dress) -> Got<Tab> {
        let session = w.ask("", "Target.attachToTarget", json!({ "targetId": target, "flatten": true })).await?["sessionId"].as_str().unwrap_or("").to_string();
        let t = Tab { w: w.clone(), target: target.into(), session: session.clone(), seen: Arc::new(Seen { target: target.into(), ..Seen::default() }), held: Arc::default() };
        lock(&w.tabs).insert(session, t.seen.clone());
        // For its questions (Wire::hears); there is little else that this tells of.
        t.ask("Page.enable", json!({})).await?;
        // An empty name for the browser leaves it its own.
        let _ = t.ask("Emulation.setUserAgentOverride", json!({ "userAgent": "", "acceptLanguage": d.languages })).await;
        // One it doesn't know leaves it the computer's.
        if !d.timezone.is_empty() { let _ = t.ask("Emulation.setTimezoneOverride", json!({ "timezoneId": d.timezone })).await; }
        Ok(t)
    }

    pub fn closed(&self) -> bool { self.seen.closed.load(Relaxed) }
    pub async fn ask(&self, method: &str, with: Value) -> Got<Value> { self.w.ask(&self.session, method, with).await }
    pub async fn close(&self) { let _ = self.w.ask("", "Target.closeTarget", json!({ "targetId": self.target })).await; }
    /// The same for whoever can't wait for it.
    pub fn leave(&self) { if !self.closed() { self.w.tell("", "Target.closeTarget", json!({ "targetId": self.target })) } }

    /// Goes on as if it were in front when it isn't.
    pub async fn stays_awake(&self) -> Got<()> { self.ask("Emulation.setFocusEmulationEnabled", json!({ "enabled": true })).await.map(drop) }

    // ── What the page says ─────────────────────────────────────────────────────────────────────────────────────────────

    async fn runs(&self, js: &str, whole: bool) -> Got<Value> {
        let mut v = self.ask("Runtime.evaluate", json!({ "expression": js, "awaitPromise": true, "returnByValue": whole, "userGesture": true })).await?;
        match thrown(&v) { Some(why) => Err(why), None => Ok(v["result"].take()) }
    }
    /// What a function of JavaScript gives for these.
    pub async fn eval(&self, f: &str, with: &[&Value]) -> Got<Value> {
        let with = with.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
        self.runs(&format!("({f})({with})"), true).await.map(|mut v| v["value"].take())
    }
    pub async fn url(&self) -> String { self.runs("location.href", true).await.ok().and_then(|v| v["value"].as_str().map(String::from)).unwrap_or_default() }

    /// Goes there, until the page is read in. Not until nothing more is loaded: these sites never stop.
    pub async fn goto(&self, url: &str, wait: Duration) -> Got<()> {
        let go = async {
            let v = self.ask("Page.navigate", json!({ "url": url })).await?;
            if let Some(why) = v["errorText"].as_str().filter(|w| !w.is_empty()) { return Err(why.into()) }
            if let Some(page) = v["loaderId"].as_str() { let mut l = lock(&self.seen.life); if l.page != page { *l = Life { page: page.into(), ..Life::default() } } }
            // It is there, as far as it has come. One that sends on to another has to be asked again.
            while self.runs("new Promise((r) => document.readyState === 'loading' ? document.addEventListener('DOMContentLoaded', () => r(1), { once: true }) : r(1))", true).await.is_err() {
                if self.closed() { return Err("the page was closed".into()) }
                sleep(Duration::from_millis(100)).await;
            }
            Ok(())
        };
        timeout(wait, go).await.unwrap_or_else(|_| Err("the page took too long".into()))
    }

    /// Has the browser tell how far its pages have come, for the next three.
    pub async fn watches(&self) -> Got<()> { self.ask("Page.setLifecycleEventsEnabled", json!({ "enabled": true })).await.map(drop) }
    /// Where it is. Another page is another one of these, and so is one that only calls itself another.
    pub fn at(&self) -> (String, u32) { let l = lock(&self.seen.life); (l.page.clone(), l.within) }
    /// Until nothing more was loaded on it for half a second, or `most`.
    pub async fn still(&self, most: Duration) -> bool { self.comes(|l| l.still, most).await }
    /// Until it is somewhere else and that is read in, or `most`.
    pub async fn leaves(&self, was: &(String, u32), most: Duration) -> bool { self.comes(|l| l.read && (l.page != was.0 || l.within != was.1), most).await }
    /// Which box it asked for files in.
    async fn comes_to_ask(&self, most: Duration) -> Option<u64> {
        timeout(most, async {
            loop {
                let more = self.seen.lives.notified();
                if let Some(id) = lock(&self.seen.asks).take() { return Some(id) }
                if self.closed() { return None }
                more.await;
            }
        }).await.ok().flatten()
    }
    async fn comes(&self, so: impl Fn(&Life) -> bool, most: Duration) -> bool {
        timeout(most, async {
            loop {
                let more = self.seen.lives.notified();
                if so(&lock(&self.seen.life)) { return true }
                if self.closed() { return false }
                more.await;
            }
        }).await.unwrap_or(false)
    }

    /// The first of these that is on the page. `top`: in the page itself, `deep`: under it in shadow roots, or in both.
    async fn looks(&self, all: &Value, deep: bool, top: bool) -> Option<Element> {
        self.one(FIND, &[all, &deep.into(), &top.into()]).await
    }
    /// What a function of JavaScript finds on the page, if it finds something.
    pub async fn one(&self, f: &str, with: &[&Value]) -> Option<Element> {
        let with = with.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",");
        let v = self.runs(&format!("({f})({with})"), false).await.ok()?;
        Some(Element { tab: self.clone(), id: v["objectId"].as_str()?.into() })
    }
    /// The first of these, wherever it is, and again until then.
    pub async fn find(&self, all: &Value, wait: Duration) -> Option<Element> {
        let until = Instant::now() + wait;
        loop {
            if let Some(e) = self.looks(all, true, true).await { return Some(e) }
            if Instant::now() >= until || self.closed() { return None }
            sleep(Duration::from_millis(250)).await;
        }
    }
    pub async fn there(&self, all: &Value, wait: Duration) -> bool { self.find(all, wait).await.is_some() }

    /// Has the page call this when something happens in it. Every page that is loaded has to be told anew.
    pub async fn can_call(&self, name: &str) -> Got<()> { self.ask("Runtime.addBinding", json!({ "name": name })).await.map(drop) }
    /// Until it does, or the tab is gone.
    pub async fn happens(&self) { if !self.closed() { self.seen.happened.notified().await } }
    /// What happened until now is known.
    pub fn calm(&self) { let _ = self.seen.happened.notified().now_or_never(); }

    /// What is on it, as a picture.
    pub async fn picture(&self, how: Value) -> Got<String> { self.ask("Page.captureScreenshot", how).await.map(|v| v["data"].as_str().unwrap_or("").into()) }

    // ── What a person does ─────────────────────────────────────────────────────────────────────────────────────────────

    async fn mouse(&self, what: &str, at: (f64, f64), button: &str) -> Got<()> {
        self.ask("Input.dispatchMouseEvent", json!({ "type": what, "x": at.0, "y": at.1, "button": button, "buttons": i32::from(what == "mousePressed"), "clickCount": i32::from(button == "left") })).await.map(drop)
    }
    /// `held`: how long the button stays down.
    pub async fn click(&self, at: (f64, f64), held: Duration) -> Got<()> {
        self.mouse("mouseMoved", at, "none").await?;
        self.mouse("mousePressed", at, "left").await?;
        sleep(held).await;
        self.mouse("mouseReleased", at, "left").await
    }

    async fn key(&self, k: &keys::Key, down: bool) -> Got<()> {
        let (held, bit) = (self.held.load(Relaxed), match &*k.key { "Control" => 2, "Shift" => 8, _ => 0 });
        if bit != 0 { self.held.store(if down { held | bit } else { held & !bit }, Relaxed) }
        let held = self.held.load(Relaxed);
        // With Control it writes nothing, it does something.
        let text = if held & !8 == 0 && down { &*k.text } else { "" };
        let mut with = json!({ "type": if !down { "keyUp" } else if text.is_empty() { "rawKeyDown" } else { "keyDown" }, "modifiers": held, "windowsVirtualKeyCode": k.number, "code": k.code, "key": k.key });
        if !text.is_empty() { with["text"] = text.into(); with["unmodifiedText"] = text.into() }
        // All of it is another key on a Mac.
        if down && held & 2 != 0 && k.code == "KeyA" { with["commands"] = json!(["selectAll"]) }
        self.ask("Input.dispatchKeyEvent", with).await.map(drop)
    }
    pub async fn down(&self, name: &str) -> Got<()> { self.key(&keys::named(name).ok_or("no such key")?, true).await }
    pub async fn up(&self, name: &str) -> Got<()> { self.key(&keys::named(name).ok_or("no such key")?, false).await }
    pub async fn press(&self, name: &str) -> Got<()> { self.down(name).await?; self.up(name).await }
    /// A letter: with its key, or put in when no key has it. `held`: how long the key stays down.
    pub async fn types(&self, c: char, held: Duration) -> Got<()> {
        let Some(k) = keys::writes(c) else { return self.puts(&c.to_string()).await };
        self.key(&k, true).await?;
        sleep(held).await;
        self.key(&k, false).await
    }
    pub async fn puts(&self, text: &str) -> Got<()> { self.ask("Input.insertText", json!({ "text": text })).await.map(drop) }
    /// What is in the box it is writing in, taken out again.
    pub async fn empties(&self) -> Got<()> { self.down("Control").await?; self.press("a").await?; self.up("Control").await?; self.press("Backspace").await }
}

/// Where they are, in full. Chrome takes one that isn't there without a word, and nothing is picked.
fn whole(files: &[&Path]) -> Got<Vec<String>> {
    if files.iter().any(|f| !f.is_file()) { return Err("that file is not there any more".into()) }
    Ok(files.iter().map(|f| std::path::absolute(f).unwrap_or_else(|_| f.to_path_buf()).to_string_lossy().into_owned()).collect())
}

impl Element {
    async fn call(&self, f: &str, with: &[&Value], whole: bool) -> Got<Value> {
        let with: Vec<Value> = with.iter().map(|v| json!({ "value": v })).collect();
        let mut v = self.tab.ask("Runtime.callFunctionOn", json!({ "objectId": self.id, "functionDeclaration": format!("function (...a) {{ return ({f})(this, ...a); }}"), "arguments": with, "awaitPromise": true, "returnByValue": whole, "userGesture": true })).await?;
        match thrown(&v) { Some(why) => Err(why), None => Ok(v["result"].take()) }
    }
    /// What a function of JavaScript gives for it, and for these.
    pub async fn eval(&self, f: &str, with: &[&Value]) -> Got<Value> { self.call(f, with, true).await.map(|mut v| v["value"].take()) }
    /// Something else on the page, found from it.
    pub async fn one(&self, f: &str, with: &[&Value]) -> Option<Element> { Some(Element { tab: self.tab.clone(), id: self.call(f, with, false).await.ok()?["objectId"].as_str()?.into() }) }

    /// What is written in it, taken out again. Something else may have been clicked since.
    pub async fn empties(&self) -> Got<()> { self.eval("(e) => e.focus()", &[]).await?; self.tab.empties().await }

    /// The middle of what can be seen of it. It is brought into view when it isn't all there.
    pub async fn place(&self) -> Got<(f64, f64)> {
        self.eval("(e) => { const r = e.getBoundingClientRect(); if (r.top < 0 || r.left < 0 || r.bottom > innerHeight || r.right > innerWidth) e.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' }); }", &[]).await?;
        let (at, view) = (self.tab.ask("DOM.getContentQuads", json!({ "objectId": self.id })).await.map_err(|_| "it can't be seen")?, self.tab.ask("Page.getLayoutMetrics", json!({})).await?);
        let (w, h) = (view["cssLayoutViewport"]["clientWidth"].as_f64().unwrap_or(0.0), view["cssLayoutViewport"]["clientHeight"].as_f64().unwrap_or(0.0));
        let seen = at["quads"].as_array().into_iter().flatten().find_map(|q| {
            let n: Vec<f64> = q.as_array()?.iter().filter_map(Value::as_f64).collect();
            let of = |from: usize, most: f64| { let all = n.iter().skip(from).step_by(2); (all.clone().fold(f64::MAX, |a, b| a.min(*b)).clamp(0.0, most), all.fold(f64::MIN, |a, b| a.max(*b)).clamp(0.0, most)) };
            let ((left, right), (top, bottom)) = (of(0, w), of(1, h));
            (right - left >= 1.0 && bottom - top >= 1.0).then_some(((left + right) / 2.0, (top + bottom) / 2.0))
        });
        seen.ok_or_else(|| "it can't be seen".into())
    }
    pub async fn click(&self, held: Duration) -> Got<()> { let at = self.place().await?; self.tab.click(at, held).await }
    pub async fn hover(&self) -> Got<()> { let at = self.place().await?; self.tab.mouse("mouseMoved", at, "none").await }
    /// The files a person picks where a page asks for some.
    pub async fn picks(&self, files: &[&Path]) -> Got<()> { self.tab.ask("DOM.setFileInputFiles", json!({ "objectId": self.id, "files": whole(files)? })).await.map(drop) }
    /// The same where the page has no box for them, and only a window opens once this button was clicked. That window never shows.
    pub async fn picks_after(&self, held: Duration, files: &[&Path]) -> Got<()> {
        let (files, t) = (whole(files)?, &self.tab);
        lock(&t.seen.asks).take();
        t.ask("Page.setInterceptFileChooserDialog", json!({ "enabled": true })).await?;
        let got = async { self.click(held).await?; t.comes_to_ask(Duration::from_secs(6)).await.ok_or_else(|| String::from("nothing asked for a file")) }.await;
        let _ = t.ask("Page.setInterceptFileChooserDialog", json!({ "enabled": false })).await;
        t.ask("DOM.setFileInputFiles", json!({ "backendNodeId": got?, "files": files })).await.map(drop)
    }
}

const _: () = assert!(SLOW.as_secs() > 45, "a page may take 45 seconds");
