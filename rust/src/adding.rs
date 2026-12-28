//! Adding pictures (app/web/routes/media_routes.py): one of any kind, a video, or a zip full of them. A model then looks at each
//! and says what it shows, right away for one, and one after another behind the page's back for many.
use crate::{ai::{Ai, For}, appearance, captions, convert::convert, db::{self, open}, gallery::{self, ONE, WORK, away, ending, find, is_video, lock}, health, logs::Logs, looks, paths::{Paths, write_whole}, personas, pictures::{still, with_picture}, py, reply::{Answer, No, no}, videos::{self, Aside}};
use axum::extract::Request;
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::{Map, Value, json};
use std::{collections::{HashSet, VecDeque}, fs, io::{self, BufReader, Read}, path::Path, sync::{Arc, Mutex, MutexGuard}, time::Duration};
use tokio::{io::AsyncWriteExt, sync::Semaphore, task::{JoinSet, spawn_blocking}, time::sleep};
use zip::ZipArchive;

/// The biggest picture, in bytes: a scan of a wall is less.
const MOST: usize = 200 << 20;
/// What a zip may have in it: a silly one should fail politely, and not fill the disk.
const FILES: usize = 500;
const IN_ALL: u64 = 1 << 30;
/// How many keys describe pictures at once: each has a limit of its own.
const AT_ONCE: usize = 4;
/// Any bigger is made smaller before a model gets it: it does that itself, after all of it went up.
const TO_LOOK_AT: usize = 2 << 20;

/// What was sent: a picture in the memory, and anything that can be big on the disk.
pub struct Sent { name: String, file: File }
enum File { Here(Vec<u8>), There(Aside, Vec<u8>), TooBig }

/// Without the folders before it, whichever way they are written.
fn plain(name: &str) -> &str { name.rsplit(['/', '\\']).next().unwrap_or("") }
fn is_zip(head: &[u8], name: &str) -> bool { [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"].iter().any(|s| head.starts_with(*s)) || ending(name) == "zip" && !head.starts_with(b"\xff\xd8") }
fn aside(p: &Paths, name: &str) -> io::Result<Aside> { let e = Path::new(name).extension().and_then(|e| e.to_str()).filter(|e| e.len() <= 8 && e.bytes().all(|c| c.is_ascii_alphanumeric())); Aside::new(p, e.unwrap_or("bin")) }

pub async fn receive(p: &Paths, r: Request) -> Result<Sent, No> {
    let (name, mut f, _form) = appearance::field(r).await?;
    let broken = |_| No(400.try_into().expect("a status"), "There was an error parsing the body".into());
    let mut here = Vec::new();
    while here.len() < 64 && let Some(piece) = f.chunk().await.map_err(broken)? { here.extend_from_slice(&piece) }
    let head = here[..here.len().min(64)].to_vec();
    if head.is_empty() { return no(400, "that file is empty") }
    if !videos::is_one(&name, &head) && !is_zip(&head, &name) {
        // One that is too big is read to its end: a browser that is still sending would never see the answer.
        let mut big = false;
        while let Some(piece) = f.chunk().await.map_err(broken)? { big |= here.len() + piece.len() > MOST; if big { here = Vec::new() } else { here.extend_from_slice(&piece) } }
        return Ok(Sent { name, file: if big { File::TooBig } else { File::Here(here) } })
    }
    let kept: io::Result<Aside> = async {
        let to = aside(p, &name)?;
        let mut out = tokio::io::BufWriter::with_capacity(1 << 20, tokio::fs::File::create(&to.0).await?);
        out.write_all(&here).await?;
        while let Some(piece) = f.chunk().await.map_err(io::Error::other)? { out.write_all(&piece).await? }
        out.flush().await.map(|_| to)
    }.await;
    match kept {
        Ok(to) => Ok(Sent { name, file: File::There(to, head) }),
        Err(e) => { while let Ok(Some(_)) = f.chunk().await {} no(500, format!("It could not be kept: {}", py::os_error(&e))) }
    }
}

/// A picture, by whose it is and its id: its name can be another one by the time its turn comes.
type One = (String, String);

struct Film { name: String, percent: u32, step: &'static str }

struct Now {
    /// The ones to describe, and the ones that are new: only those get the filter the AI picks, and never one that is described again.
    waiting: VecDeque<One>, new: HashSet<One>,
    running: bool, total: usize, done: usize, failed: usize, reason: String, workers: usize,
    /// Filters put on all of them: whether it goes on, of how many, and how many are done.
    looks: (bool, usize, usize),
    film: Option<Film>,
}

pub struct Adding { p: Paths, logs: Arc<Logs>, ai: Arc<Ai>, /** How long the waits are, as a part of what they say. */ pace: f64, now: Mutex<Now>, film: Semaphore }

/// Why there is no description, and whether it is only for now.
struct Why { said: String, limited: bool }
impl From<String> for Why { fn from(said: String) -> Self { Why { said, limited: false } } }

impl Adding {
    pub fn new(p: Paths, logs: Arc<Logs>, ai: Arc<Ai>) -> Self {
        let now = Now { waiting: VecDeque::new(), new: HashSet::new(), running: false, total: 0, done: 0, failed: 0, reason: String::new(), workers: 1, looks: (false, 0, 0), film: None };
        Adding { p, logs, ai, pace: std::env::var("LLMSELFBOT_WAITS").ok().and_then(|n| n.parse().ok()).unwrap_or(1.0), now: Mutex::new(now), film: Semaphore::new(1) }
    }

    fn now(&self) -> MutexGuard<'_, Now> { lock(&self.now) }
    fn say(&self, text: &str) { self.logs.add("pictures", text, None) }
    fn warn(&self, text: &str) { self.logs.add("pictures", text, Some("warn")) }
    async fn wait(&self, seconds: f64) { sleep(Duration::from_secs_f64(seconds * self.pace)).await }

    /// How far everything is that goes on behind the page's back.
    pub fn status(&self) -> Value {
        let n = self.now();
        let film = n.film.as_ref().map_or(("", 0, ""), |f| (&f.name[..], f.percent, f.step));
        json!({ "running": n.running, "total": n.total, "done": n.done, "failed": n.failed, "reason": n.reason, "workers": n.workers,
            "looks": { "running": n.looks.0, "total": n.looks.1, "done": n.looks.2 },
            "video": { "active": n.film.is_some(), "name": film.0, "percent": film.1, "step": film.2 } })
    }

    pub async fn add(self: Arc<Self>, who: String, sent: Result<Sent, No>) -> Answer {
        let Sent { name, file } = sent?;
        let p = self.p.clone();
        let who = away(move || gallery::whose(&p, &who)).await?;
        let (from, head) = match file {
            File::There(f, head) => (f, head),
            File::TooBig => return no(400, "that picture is over 200 MB"),
            File::Here(data) => {
                let (new, id) = self.picture(&who, data, &name).await.or_else(|e| no(400, e))?;
                let (said, why) = self.tell(&who, &id).await;
                let one = (who, id);
                let new = if said.is_empty() { self.now().new.remove(&one); new } else { self.dress(&one, &said).await.unwrap_or(new) };
                return Ok(json!({ "ok": true, "name": new, "description": said, "reason": why, "added": [new], "skipped": [] }).into())
            }
        };
        if !videos::is_one(&name, &head) { return self.zip(who, from, &name).await }
        let (new, id, size, smaller) = self.video(&who, &from.0, &name).await.or_else(|e| no(400, e))?;
        drop(from);
        self.now().film = Some(Film { name: Some(plain(&name)).filter(|n| !n.is_empty()).unwrap_or(&new).into(), percent: 100, step: "describe" });
        let (said, why) = self.tell(&who, &id).await;
        self.now().film = None;
        Ok(json!({ "ok": true, "name": new, "description": said, "reason": why, "added": [new], "skipped": [], "video": true, "smaller": smaller, "size": size }).into())
    }

    /// One picture as it can be sent, in its folder, with the filter that new ones get. Its name there and its id.
    async fn picture(&self, who: &str, data: Vec<u8>, name: &str) -> Result<One, String> {
        let _turn = WORK.acquire().await;
        let (p, logs, who, name) = (self.p.clone(), self.logs.clone(), who.to_string(), name.to_string());
        let (one, id) = spawn_blocking(move || {
            let made = convert(&p, data, &name)?;
            let (mut new, mut id) = place(&p, &who, made.ending, |to| write_whole(to, &made.data))?;
            if !made.note.is_empty() { logs.add("pictures", &format!("{}: {}", Some(plain(&name)).filter(|n| !n.is_empty()).unwrap_or(&new), made.note), None) }
            if let Some((look, strength)) = looks::auto(&p, &who).pick() && let Ok(d) = looks::dress(&p, &who, &new, look, strength) { (new, id) = (d.name, d.id) }
            Ok::<_, String>((new, (who, id)))
        }).await.map_err(|e| e.to_string())??;
        self.now().new.insert(id.clone());
        Ok((one, id.1))
    }

    /// One video, made into one that can be sent: its name, its id, how big it is and whether it had to be made smaller. One at a
    /// time: it takes all of the computer it can get.
    async fn video(self: &Arc<Self>, who: &str, from: &Path, name: &str) -> Result<(String, String, u64, bool), String> {
        let _one = self.film.acquire().await;
        let label = Some(plain(name)).filter(|n| !n.is_empty()).unwrap_or("a video").to_string();
        self.now().film = Some(Film { name: label.clone(), percent: 0, step: "convert" });
        let (me, who, from) = (self.clone(), who.to_string(), from.to_path_buf());
        let done = spawn_blocking(move || {
            let to = Aside::new(&me.p, "mp4").map_err(|e| py::os_error(&e))?;
            let (size, smaller) = videos::convert(&me.p, &from, &to.0, videos::most(&me.p, &who), &|n| if let Some(f) = &mut me.now().film { f.percent = n })?;
            let (new, id) = place(&me.p, &who, "mp4", |path| fs::rename(&to.0, path))?;
            Ok::<_, String>((new, id, size, smaller))
        }).await.map_err(|e| e.to_string()).and_then(|r| r);
        self.now().film = None;
        let done = done?;
        self.say(&format!("{label}: saved as {}{}.", done.0, if done.3 { format!(", made smaller to {:.1} MB to send", done.2 as f64 / 1e6) } else { String::new() }));
        Ok(done)
    }

    /// All that is in a zip, in the order of the names, in whichever folders it is.
    async fn zip(self: Arc<Self>, who: String, from: Aside, name: &str) -> Answer {
        let path = from.0.clone();
        let opened = away(move || Ok(fs::File::open(path).map_err(|e| py::os_error(&e)).and_then(|f| ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())).map(|mut z| { let all = members(&mut z); (z, all) }))).await?;
        let (mut z, all) = match opened { Ok(x) => x, Err(e) => return no(400, format!("could not read that zip: {e}")) };
        let (mut added, mut skipped) = (Vec::new(), Vec::new());
        for (i, name) in all {
            let (p, n) = (self.p.clone(), name.clone());
            let (back, got) = away(move || { let got = member(&p, &mut z, i, &n); Ok((z, got)) }).await?;
            z = back;
            let done = match got {
                // One that can't be read is as good as not there.
                Err(_) => continue,
                Ok(File::There(film, _)) => self.video(&who, &film.0, &name).await.map(|(new, id, ..)| (new, id)),
                Ok(File::Here(data)) => self.picture(&who, data, &name).await,
                Ok(File::TooBig) => continue,
            };
            match done { Ok(one) => added.push(one), Err(why) => skipped.push(json!({ "name": plain(&name), "reason": why })) }
        }
        drop((z, from));
        if added.is_empty() && skipped.is_empty() { return no(400, "no images in that zip") }
        self.say(&format!("Imported {} picture(s) from {}{}.", added.len(), Some(plain(name)).filter(|n| !n.is_empty()).unwrap_or("a zip"), if skipped.is_empty() { String::new() } else { format!(", skipped {}", skipped.len()) }));
        let (names, ids): (Vec<_>, Vec<_>) = added.into_iter().unzip();
        self.queue(ids.into_iter().map(|id| (who.clone(), id)).collect());
        let any = !names.is_empty();
        Ok(json!({ "ok": true, "zip": true, "added": names, "skipped": skipped, "describing": any }).into())
    }

    // ── What they show ──

    /// Has these described, with the ones that are being described already.
    fn queue(self: &Arc<Self>, all: Vec<One>) {
        if all.is_empty() { return }
        let mut n = self.now();
        if n.running { n.total += all.len() }
        n.waiting.extend(all);
        if n.running { return }
        (n.running, n.total, n.done, n.failed, n.reason) = (true, n.waiting.len(), 0, 0, String::new());
        drop(n);
        tokio::spawn(self.clone().work());
    }

    /// One for each key, so that a second key is worth something from the first picture on.
    async fn work(self: Arc<Self>) {
        let who = self.now().waiting.front().map(|(w, _)| w.clone()).unwrap_or_default();
        let keys = self.ai.known(&who).await.ok().and_then(|k| { let e = k.job("vision"); Some(k.to_ask(k.get(&e.provider)?).len()) }).unwrap_or(1).clamp(1, AT_ONCE);
        self.now().workers = keys;
        if keys > 1 { self.say(&format!("Describing with {keys} keys at once.")) }
        loop {
            let mut all = JoinSet::new();
            for n in 0..keys { let me = self.clone(); all.spawn(async move { while let Some(one) = me.next() { me.described(one, n).await; if !me.now().waiting.is_empty() { me.wait(3.0).await } } }); }
            while all.join_next().await.is_some() {}
            let mut n = self.now();
            // More that came as the last one ended.
            if !n.waiting.is_empty() { continue }
            n.running = false;
            let failed = n.failed;
            drop(n);
            return if failed == 0 { self.say("Finished describing the new pictures.") } else { self.warn(&format!("Finished, {failed} could not be described.")) }
        }
    }
    fn next(&self) -> Option<One> { self.now().waiting.pop_front() }

    async fn described(&self, one: One, turn: usize) {
        let mut got = self.describe(&one, turn).await;
        for wait in [20, 40] {
            if !matches!(&got, Err(w) if w.limited) { break }
            self.now().reason = format!("Waiting {wait}s for the rate limit to clear.");
            self.wait(wait as f64).await;
            // It was left alone for long enough.
            self.ai.rested();
            got = self.describe(&one, turn).await;
        }
        match got {
            Ok(Some((name, said))) => { self.now().reason.clear(); self.say(&format!("Described {name}.")); self.dress(&one, &said).await; }
            // Deleted while it waited.
            Ok(None) => { self.now().new.remove(&one); }
            Err(w) => {
                let name = self.name(&one).await.unwrap_or_default();
                self.warn(&format!("Could not describe {name}: {}", w.said));
                let mut n = self.now();
                n.failed += 1;
                n.reason = w.said;
            }
        }
        let mut n = self.now();
        n.done += 1;
        n.total = n.total.max(n.done);
    }

    /// What it is called now.
    async fn name(&self, (who, id): &One) -> Option<String> { let (p, who, id) = (self.p.clone(), who.clone(), id.clone()); spawn_blocking(move || find(&personas::pictures(&p, &who), "", &id)).await.ok()? }

    /// The same for one the page waits for: what it shows, or why nobody can say.
    async fn tell(&self, who: &str, id: &str) -> (String, String) {
        match self.describe(&(who.into(), id.into()), 0).await { Ok(Some((_, said))) => (said, String::new()), Ok(None) => (String::new(), "picture not found".into()), Err(w) => (String::new(), w.said) }
    }

    /// Has a model look at it, and keeps what it says. A video is shown as frames from all of it on one picture, with what is said
    /// in it.
    async fn describe(&self, one: &One, turn: usize) -> Result<Option<(String, String)>, Why> {
        let f = For { job: "vision", persona: &one.0, account: "pictures", chat: "", hurry: false, first: None, turn };
        let (p, (who, id), nobody) = (self.p.clone(), one.clone(), self.ai.nobody_for(&f).await);
        let asked = nobody.is_none();
        let shown = {
            let _turn = WORK.acquire().await;
            spawn_blocking(move || {
                let folder = personas::pictures(&p, &who);
                let Some(name) = find(&folder, "", &id) else { return Ok(None) };
                let path = folder.join(&name);
                // Made ready for nobody otherwise.
                if !asked { return Ok(Some((false, String::new(), None))) }
                if is_video(&name) { let (sheet, sound) = videos::shown(&p, &path)?; return Ok(Some((true, url("jpeg", &sheet), sound))) }
                let data = fs::read(&path).map_err(|e| py::os_error(&e))?;
                let kind = match &ending(&name)[..] { "jpg" | "jpeg" => "jpeg", "png" => "png", _ => "" };
                // One that moves is turned away as "invalid image data".
                Ok::<_, String>(Some((false, if kind.is_empty() || data.len() > TO_LOOK_AT { url("jpeg", &still(&data)?) } else { url(kind, &data) }, None)))
            }).await.map_err(|e| e.to_string())??
        };
        let Some((film, url, sound)) = shown else { return Ok(None) };
        if let Some(why) = nobody { return Err(self.nobody(&one.0, why.to_string()).await.into()) }
        let ask = if film {
            let said = match sound { Some(s) => self.ai.hear(&f, s, "sound.mp3").await.unwrap_or_default(), None => String::new() };
            captions::video(&videos::heard(&said))
        } else { captions::PICTURE.into() };
        let said = match self.ai.chat(&f, &[with_picture(&ask, &url)], Some(captions::ROOM), Map::from_iter([("reasoning_effort".into(), "none".into())])).await {
            Ok(s) => s,
            Err(e) if e.limited() => return Err(Why { said: health::words("rate_limit", "Its provider", &e), limited: true }),
            Err(crate::ai::Fail::Nobody(why)) => return Err(self.nobody(&one.0, why).await.into()),
            Err(e) => return Err(e.to_string().into()),
        };
        let text = captions::clean(&said.text);
        if text.is_empty() {
            return Err(if said.text.trim().is_empty() && said.thought.is_empty() { "The model answered with nothing.".to_string() } else { "The model spent its whole answer thinking and ran out of room. Pick another one for pictures under Settings > Models.".into() }.into())
        }
        let (p, (who, id), keep) = (self.p.clone(), one.clone(), text.clone());
        let name = spawn_blocking(move || {
            // Others may have gone meanwhile, and it has another number.
            let _one = lock(&ONE);
            let Some(name) = find(&personas::pictures(&p, &who), "", &id) else { return Ok(None) };
            db::describe_picture(&p, &who, &name, &keep).map(|_| Some(name))
        }).await.map_err(|e| e.to_string())?.map_err(|e| format!("It could not be saved: {e}"))?;
        Ok(name.map(|n| (n, text)))
    }

    /// Why there is nobody who can look at one.
    async fn nobody(&self, who: &str, why: String) -> String {
        let Ok(k) = self.ai.known(who).await else { return why };
        let what = if !k.can_reply() { "no model is set up yet.".into() }
            else if !k.chosen("vision").is_empty() { why }
            else { "no Groq key, and no other model picked for pictures under Settings > Models.".into() };
        format!("Nothing can look at the picture: {what}")
    }

    /// Describes one again.
    pub async fn again(self: Arc<Self>, who: String, name: String, id: String) -> Answer {
        let p = self.p.clone();
        let one = away(move || {
            let who = gallery::whose(&p, &who)?;
            let folder = personas::pictures(&p, &who);
            let Some(m) = find(&folder, &name, &id).map(|f| folder.join(f)).and_then(|f| Some((fs::metadata(&f).ok()?, f))) else { return no(404, "picture not found") };
            Ok((who, gallery::id(&m.1, &m.0)))
        }).await?;
        let (said, why) = self.tell(&one.0, &one.1).await;
        Ok(json!({ "ok": !said.is_empty(), "description": said, "reason": why }).into())
    }

    /// Everything of a persona's, with what is known of each: its name, its id, and what it shows.
    async fn all(&self, who: String) -> Result<(String, Vec<(String, String, String)>), No> {
        let p = self.p.clone();
        away(move || {
            let who = gallery::whose(&p, &who)?;
            let (folder, mut rows) = (personas::pictures(&p, &who), db::pictures(&open(&p), &who));
            let all = gallery::names(&folder).into_iter().filter_map(|f| { let path = folder.join(&f); let id = gallery::id(&path, &fs::metadata(&path).ok()?); let said = rows.remove(&f).unwrap_or_default().description; Some((f, id, said)) }).collect();
            Ok((who, all))
        }).await
    }

    /// Describes all that have no description, and with `long` the ones too that got a whole essay.
    pub async fn missing(self: Arc<Self>, who: String, long: bool) -> Answer {
        let (who, all) = self.all(who).await?;
        let wanted: Vec<One> = {
            let n = self.now();
            all.into_iter().filter(|(_, _, said)| said.trim().is_empty() || long && said.trim().chars().count() > captions::LONG).map(|(_, id, _)| (who.clone(), id)).filter(|one| !n.waiting.contains(one)).collect()
        };
        let many = wanted.len();
        self.queue(wanted);
        Ok(json!({ "ok": true, "queued": many, "running": many > 0 || self.now().running }).into())
    }

    // ── The filter new ones get ──

    /// The one the AI picks for a new picture, now that it knows what it shows: what it is called then.
    async fn dress(&self, one: &One, said: &str) -> Option<String> {
        if !self.now().new.remove(one) { return None }
        let (p, who) = (self.p.clone(), one.0.clone());
        let a = spawn_blocking(move || looks::auto(&p, &who)).await.ok()?;
        if a.mode != "ai" { return None }
        let look = looks::suits(&self.ai, &one.0, said).await?;
        let new = self.put_on(one, look, a.varied()).await?;
        self.say(&format!("{new}: the AI gave it the {} filter.", looks::name(look)?));
        Some(new)
    }

    async fn put_on(&self, one: &One, look: &'static str, strength: f64) -> Option<String> {
        let _turn = WORK.acquire().await;
        let (p, (who, id)) = (self.p.clone(), one.clone());
        spawn_blocking(move || Some(looks::dress(&p, &who, &find(&personas::pictures(&p, &who), "", &id)?, look, strength).ok()?.name)).await.ok()?
    }

    /// The filter Settings gives new pictures, on all there are.
    pub async fn dress_all(self: Arc<Self>, who: String) -> Answer {
        let (who, all) = self.all(who).await?;
        let (p, w) = (self.p.clone(), who.clone());
        let a = away(move || Ok(looks::auto(&p, &w))).await?;
        if a.mode == "off" { return no(400, "new pictures are set to no filter") }
        // A video keeps how it looks.
        let all: Vec<_> = all.into_iter().filter(|(f, ..)| !is_video(f)).collect();
        let many = all.len();
        { let mut n = self.now(); if n.looks.0 { return Ok(json!({ "ok": true, "queued": 0, "running": true }).into()) } n.looks = (true, many, 0); }
        tokio::spawn(async move {
            let mut done = 0;
            for (_, id, said) in all {
                let pick = if a.mode == "ai" { looks::suits(&self.ai, &who, &said).await.map(|l| (l, a.varied())) } else { a.pick() };
                if let Some((look, strength)) = pick && self.put_on(&(who.clone(), id), look, strength).await.is_some() { done += 1 }
                self.now().looks.2 += 1;
            }
            self.now().looks.0 = false;
            self.say(&format!("Added filters to {done} picture{}.", if done == 1 { "" } else { "s" }));
        });
        Ok(json!({ "ok": true, "queued": many, "running": true }).into())
    }
}

fn url(kind: &str, data: &[u8]) -> String { format!("data:image/{kind};base64,{}", BASE64_STANDARD.encode(data)) }

/// Gives a new one the first number that is free, and writes it there: its name and its id.
fn place(p: &Paths, who: &str, ending: &str, put: impl FnOnce(&Path) -> io::Result<()>) -> Result<One, String> {
    let (folder, why) = (personas::pictures(p, who), |e: io::Error| py::os_error(&e));
    fs::create_dir_all(&folder).map_err(why)?;
    let _one = lock(&ONE);
    let name = format!("IMG_{}.{ending}", gallery::next(&folder));
    let path = folder.join(&name);
    put(&path).map_err(why)?;
    let id = gallery::id(&path, &fs::metadata(&path).map_err(why)?);
    Ok((name, id))
}

type Zip = ZipArchive<BufReader<fs::File>>;

/// What is worth a look in a zip: no folders, nothing hidden and none of what a Mac adds, up to as much as fits.
fn members(z: &mut Zip) -> Vec<(usize, String)> {
    let mut all: Vec<_> = (0..z.len()).filter_map(|i| { let f = z.by_index_raw(i).ok()?; Some((i, f.name().ok()?.replace('\\', "/"), f.size())) })
        .filter(|(_, n, size)| { let file = plain(n); !file.is_empty() && !file.starts_with('.') && !n.split('/').rev().skip(1).any(|d| d == "__MACOSX") && *size <= MOST as u64 }).collect();
    all.sort_by_cached_key(|(_, n, _)| n.to_lowercase());
    let mut sum = 0;
    all.into_iter().take(FILES).take_while(|(_, _, size)| { sum += size; sum <= IN_ALL }).map(|(i, n, _)| (i, n)).collect()
}

/// One of them, a video on the disk. What it says of its size is not taken for granted.
fn member(p: &Paths, z: &mut Zip, i: usize, name: &str) -> io::Result<File> {
    let mut f = z.by_index(i).map_err(io::Error::other)?.take(MOST as u64 + 1);
    let mut head = Vec::new();
    f.by_ref().take(64).read_to_end(&mut head)?;
    if videos::is_one(name, &head) {
        let to = aside(p, name)?;
        io::copy(&mut head.chain(f), &mut fs::File::create(&to.0)?)?;
        return Ok(File::There(to, Vec::new()))
    }
    f.read_to_end(&mut head)?;
    Ok(if head.len() > MOST { File::TooBig } else { File::Here(head) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn folder(name: &str) -> Paths {
        let data = std::env::temp_dir().join(format!("adding-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        Paths { data }
    }

    #[test]
    fn what_is_in_a_zip() {
        let p = folder("zip");
        let path = p.data.join("a.zip");
        let mut z = ZipWriter::new(fs::File::create(&path).unwrap());
        for n in ["b/Two.png", "a\\one.png", "__MACOSX/a/one.png", "a/._one.png", ".hidden", "Zoe/x.mp4", "c.PNG"] { z.start_file(n, SimpleFileOptions::default()).unwrap(); z.write_all(&n.as_bytes().repeat(20)).unwrap(); }
        z.add_directory("a/", SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        let mut z = ZipArchive::new(BufReader::new(fs::File::open(&path).unwrap())).unwrap();
        let all = members(&mut z);
        assert_eq!(all.iter().map(|m| &m.1[..]).collect::<Vec<_>>(), ["a/one.png", "b/Two.png", "c.PNG", "Zoe/x.mp4"]);
        assert!(matches!(member(&p, &mut z, all[1].0, &all[1].1).unwrap(), File::Here(d) if d == b"b/Two.png".repeat(20)));
        // A video goes on the disk, and off it again when nobody needs it.
        let File::There(film, _) = member(&p, &mut z, all[3].0, &all[3].1).unwrap() else { panic!("a video") };
        let at = film.0.clone();
        assert!(fs::read(&at).unwrap() == b"Zoe/x.mp4".repeat(20) && at.extension().unwrap() == "mp4");
        drop(film);
        assert!(!at.exists());
        assert!(is_zip(b"PK\x03\x04", "x") && is_zip(b"anything", "a.ZIP") && !is_zip(b"\xff\xd8\xff", "a.zip") && !is_zip(b"PKZIP", "x.jpg"));
    }

    #[test]
    fn the_first_number_that_is_free() {
        let p = folder("place");
        let put = |ending: &str| place(&p, personas::DEFAULT, ending, |to| fs::write(to, ending)).unwrap();
        let all: Vec<_> = ["png", "jpg", "mp4"].map(put).into();
        assert_eq!(all.iter().map(|a| &a.0[..]).collect::<Vec<_>>(), ["IMG_1.png", "IMG_2.jpg", "IMG_3.mp4"]);
        assert_eq!(find(&personas::pictures(&p, personas::DEFAULT), "", &all[1].1), Some("IMG_2.jpg".into()));
        assert!(place(&p, personas::DEFAULT, "png", |_| Err(io::ErrorKind::StorageFull.into())).is_err());
    }
}
