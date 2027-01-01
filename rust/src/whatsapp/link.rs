//! Linking an account from the Accounts page (app/platforms/whatsapp/link.py): WhatsApp gives a code to type in on the phone, or one
//! for its camera, and the phone does the rest. One at a time. What it is linked with is only filed under its number once the phone
//! agreed, so a link nobody finishes leaves nothing behind.
use super::{Pipe, Store, Told, folder, line, what};
use crate::{address, clock, gallery::lock, http::Way, paths::Paths, py, reply::{Answer, Done, no}, slots, system, workers::Workers};
use serde_json::{Value, json};
use std::{fs, io, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
use tokio::{task::{JoinHandle, spawn_blocking}, time::{Instant, sleep, timeout, timeout_at}};
use whatsapp_rust::{Client, types::events::Event};

/// How long somebody has for it.
const GIVES_UP: f64 = 300.0;
/// How long WhatsApp itself has to say something.
const REACHES: f64 = 45.0;
const ASKING: &str = "Asking WhatsApp";

#[derive(Default)]
pub struct Linking { now: Mutex<Now>, going: Mutex<Option<JoinHandle<()>>>, client: Mutex<Option<Arc<Client>>> }

#[derive(Clone)]
struct Now { state: &'static str, way: &'static str, number: String, code: String, qr: String, detail: String, reason: String, at: f64, proxy: String, done: Option<(String, String)> }
impl Default for Now { fn default() -> Self { Now { state: "idle", way: "code", number: String::new(), code: String::new(), qr: String::new(), detail: String::new(), reason: String::new(), at: 0.0, proxy: String::new(), done: None } } }

/// A number as people type one: its digits.
fn number(typed: &str) -> Option<String> {
    let n: String = typed.chars().filter(char::is_ascii_digit).collect();
    let n = n.strip_prefix("00").unwrap_or(&n);
    matches!(n.len(), 7..=20).then(|| n.to_string())
}

impl Linking {
    fn change(&self, f: impl FnOnce(&mut Now)) { let mut now = lock(&self.now); f(&mut now); now.at = clock::now(); }
    fn failed(&self, why: impl Into<String>) { let why = why.into(); self.change(|n| { let way = n.way; *n = Now { state: "failed", way, reason: why, ..Now::default() } }) }

    fn status(&self) -> Value {
        let n = lock(&self.now);
        let going = matches!(n.state, "asking" | "code" | "qr");
        let late = going && clock::now() - n.at > GIVES_UP;
        let (state, reason) = if late { ("failed", "It took too long, so WhatsApp's code has expired. Start again.") } else { (n.state, &*n.reason) };
        json!({ "running": going && !late, "state": state, "way": n.way, "number": n.number, "code": n.code, "qr": n.qr, "detail": n.detail, "reason": reason, "at": n.at })
    }

    /// Where it has got to, with the code to show. Once it is linked the account is stored here, so it is there by the time the page sees it.
    pub fn how(&self, p: &Paths) -> Answer {
        let mut now = self.status();
        if let Some(qr) = now["qr"].as_str().filter(|q| !q.is_empty()) { now["qr_svg"] = system::code(qr).into() }
        let Some(((number, name), proxy)) = ({ let mut n = lock(&self.now); let proxy = n.proxy.clone(); n.done.take().map(|d| (d, proxy)) }) else { return Ok(now.into()) };
        let (n, rows) = match slots::signed_in(p, "whatsapp", "username", &[("username", number.clone())], &proxy) { Ok(got) => got, Err(e) => { lock(&self.now).done = Some((number, name)); return Err(e) } };
        *lock(&self.now) = Now::default();
        for (k, v) in [("index", json!(n)), ("slots", rows), ("name", json!(name))] { now[k] = v }
        Ok(Done(now, Some(json!({ "what": "env" }))))
    }

    pub async fn start(self: &Arc<Self>, p: &Paths, w: &Arc<Workers>, b: &Value) -> Answer {
        let proxy = py::text_or_empty(&b["proxy"]).trim().to_string();
        if let Some(why) = address::proxy_problem(&proxy, "whatsapp") { return no(400, why) }
        if self.status()["running"] == true { return Ok(self.status().into()) }
        let way = if py::text_or_empty(&b["way"]).eq_ignore_ascii_case("qr") { "qr" } else { "code" };
        let n = number(&Some(py::text_or_empty(&b["number"])).filter(|n| !n.is_empty()).unwrap_or_else(|| py::text_or_empty(&b["username"])));
        if way == "code" && n.is_none() { let mut now = self.status(); (now["state"], now["reason"]) = ("failed".into(), "That is not a phone number. It needs its country code and no symbols.".into()); return Ok(now.into()) }
        self.lets_go().await;
        let n = n.unwrap_or_default();
        self.change(|now| *now = Now { state: "asking", way, number: n.clone(), detail: if way == "code" { ASKING.into() } else { format!("{ASKING} for a QR code") }, proxy: proxy.clone(), ..Now::default() });
        let (me, p, w) = (self.clone(), p.clone(), w.clone());
        *lock(&self.going) = Some(tokio::spawn(async move {
            let scratch = p.config(&format!("whatsapp-link-{:08x}-auth", getrandom::u32().unwrap_or(0)));
            { let p = p.clone(); let _ = spawn_blocking(move || sweeps(&p)).await; }
            let went = timeout(Duration::from_secs_f64(GIVES_UP), me.goes(&p, &w, &scratch, (way == "code").then_some(&*n), &proxy)).await;
            me.closes().await;
            match went { Ok(Ok(())) => {} Ok(Err(why)) => me.failed(why), Err(_) => me.failed("It took too long, so WhatsApp's code has expired. Start again.") }
            let _ = spawn_blocking(move || patiently(|| gone(&scratch))).await;
        }));
        Ok(self.status().into())
    }

    async fn goes(&self, p: &Paths, w: &Arc<Workers>, scratch: &Path, phone: Option<&str>, proxy: &str) -> Result<(), String> {
        let way = Way::out(address::proxy(proxy).as_ref()).map_err(|e| e.why())?;
        let at = scratch.join("keys.db");
        let store = { let at = at.clone(); spawn_blocking(move || Store::at(&at)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())? };
        let (bot, told) = line(store, Pipe(way), phone).await?;
        let client = bot.client();
        *lock(&self.client) = Some(client.clone());
        let name = tokio::select! {
            got = self.waits(told, &client, phone.is_some()) => got?,
            _ = bot.run() => return Err("It stopped before the link was finished.".into()),
        };
        let number = client.pn().map(|j| what::who(&j)).filter(|n| !n.is_empty()).ok_or("WhatsApp linked it, but did not say which number it is.")?;
        // Closed first, so that all it knows is written down.
        self.closes().await;
        files(p, w, &at, &number).await.map_err(|_| "WhatsApp linked it, but its keys could not be kept.")?;
        self.change(|n| { let (way, proxy) = (n.way, n.proxy.clone()); *n = Now { state: "linked", way, proxy, detail: format!("Linked as {}.", if name.is_empty() { &number } else { &name }), done: Some((number.clone(), name)), number, ..Now::default() } });
        Ok(())
    }

    /// Until the phone agreed and WhatsApp let the new device in. The name on the account, if it said one.
    async fn waits(&self, mut told: Told, client: &Arc<Client>, by_code: bool) -> Result<String, String> {
        let (mut business, began) = (String::new(), Instant::now());
        loop {
            // Nothing at all from WhatsApp is said as that, and not after all the time there is to scan a code.
            let heard = if lock(&self.now).detail.starts_with(ASKING) { timeout_at(began + Duration::from_secs_f64(REACHES * clock::waits().max(0.1)), told.recv()).await } else { Ok(told.recv().await) };
            let Ok(e) = heard else { return Err("WhatsApp can't be reached. Check the internet connection, and this account's proxy if it has one, then start again.".into()) };
            let Some(e) = e else { break };
            match &*e {
                Event::PairingCode(c) if by_code => self.change(|n| (n.state, n.code, n.detail) = ("code", c.code.clone(), "Type this into WhatsApp on the phone: Linked devices, Link with phone number.".into())),
                // A new one every twenty seconds or so.
                Event::PairingQrCode(c) if !by_code => { let at = lock(&self.now).at; self.change(|n| (n.state, n.qr, n.detail) = ("qr", c.code.clone(), "Scan this with the phone: WhatsApp, Linked devices, Link a device.".into())); if at > 0.0 { lock(&self.now).at = at } }
                Event::PairingCodeError(e) if by_code => return Err(match (&e.rejection, e.backoff) {
                    (_, Some(wait)) => format!("WhatsApp wants you to wait {} minutes before asking for another code. A QR code works meanwhile.", wait.as_secs().div_ceil(60).max(1)),
                    (Some(_), _) => "WhatsApp did not give a code for that number. Check it, wait a few minutes, or use a QR code instead.".into(),
                    _ => format!("WhatsApp could not be asked for a code: {}", e.error),
                }),
                Event::PairError(e) => return Err(format!("The phone did not finish it: {}", e.error)),
                Event::PairingQrCodesExhausted(_) if !by_code => return Err("Nobody scanned the code in time. Start again.".into()),
                Event::QrScannedWithoutMultidevice(_) => self.change(|n| n.detail = "That phone's WhatsApp is too old to link devices. Update it, then scan again.".into()),
                Event::PairSuccess(s) => { business = s.business_name.clone(); self.change(|n| { (n.state, n.detail) = ("asking", "The phone agreed. Finishing up.".into()); n.code.clear(); n.qr.clear() }) }
                // Only a linked device gets this far. `PairSuccess` may never be told of: WhatsApp hangs up as soon as the phone agreed.
                Event::Connected(_) => {
                    // What the phone sends a new device right away: the name on the account, and keys it needs later.
                    let named = async { while client.push_name().is_empty() { sleep(Duration::from_millis(200)).await } sleep(Duration::from_secs(1)).await };
                    let _ = timeout(Duration::from_secs(6), named).await;
                    return Ok(what::name([&*client.push_name(), &*business].into_iter().find(|n| !n.is_empty()).unwrap_or("")).to_string())
                }
                _ => {}
            }
        }
        Err("It stopped before the link was finished.".into())
    }

    async fn closes(&self) {
        let client = lock(&self.client).take();
        if let Some(c) = client { let _ = timeout(Duration::from_secs(5), c.shutdown()).await; }
    }
    async fn lets_go(&self) {
        let going = lock(&self.going).take();
        if let Some(t) = going { t.abort(); let _ = t.await; }
        self.closes().await;
    }

    /// Stops waiting, and forgets the half of a link there is.
    pub async fn cancel(&self, p: &Paths) -> Value {
        self.lets_go().await;
        *lock(&self.now) = Now::default();
        let p = p.clone();
        let _ = spawn_blocking(move || sweeps(&p)).await;
        self.status()
    }
}

/// What links that never finished left behind.
fn sweeps(p: &Paths) {
    for e in fs::read_dir(p.config("")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("whatsapp-link-") && name.ends_with("-auth") { let _ = fs::remove_dir_all(e.path()); }
    }
}

/// Windows holds on to a file a moment longer than the one who had it open, so what it won't do is tried again for three seconds.
fn patiently(mut does: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..10 { if does().is_ok() { return Ok(()) } std::thread::sleep(Duration::from_millis(300)); }
    does()
}
fn gone(dir: &Path) -> io::Result<()> { match fs::remove_dir_all(dir) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e), _ => Ok(()) } }

/// Files it under the number it belongs to. Linking one again replaces what was there, and an account that runs on that starts over.
async fn files(p: &Paths, w: &Arc<Workers>, from: &Path, number: &str) -> Result<(), String> {
    let id = { let (p, number) = (p.clone(), number.to_string()); spawn_blocking(move || slots::whose(&p, "whatsapp", "username", &number)).await.ok().flatten() }.map(|n| format!("whatsapp_{n}"));
    let runs = id.filter(|id| w.running().as_array().is_some_and(|all| all.iter().any(|x| x == id.as_str())));
    if let Some(id) = &runs { w.stop(id).await; }
    let (from, to): (PathBuf, PathBuf) = (from.into(), folder(p, number));
    let done = spawn_blocking(move || -> Result<(), String> {
        let new = from.with_file_name("new");
        fs::create_dir_all(&new).map_err(|e| e.to_string())?;
        Store::copy(&from, &new.join("keys.db"))?;
        patiently(|| gone(&to).and_then(|()| fs::rename(&new, &to))).map_err(|e| e.to_string())
    }).await.map_err(|e| e.to_string()).and_then(|r| r);
    if let Some(id) = runs { w.start(id).await; }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_number_as_people_type_it() {
        for (typed, is) in [("+33 6 12 34 56 78", "33612345678"), ("0033612345678", "33612345678"), ("447700900123", "447700900123")] { assert_eq!(number(typed).as_deref(), Some(is)) }
        for bad in ["", "123456", "me"] { assert!(number(bad).is_none(), "{bad}") }
    }
}
