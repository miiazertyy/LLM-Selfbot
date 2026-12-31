//! The LIVE to practise on (app/web/routes/livedemo_routes.py): a pretend TikTok LIVE in the panel, to try the co-host without going
//! live. Who watches is made up by the page, and the persona answers them as on a real one, with the settings on the screen, saved or
//! not (live.rs). Nothing goes to TikTok, nobody is remembered and nothing is counted. What it shows can be a picture or a video of
//! one's own: one file in the persona's folder, so it goes where that goes, and never one of those it sends.
use crate::{accounts, adding::{File, Sent}, ai::{Fail, For}, cards, cast, config, convert::convert, dice::Dice, engine::Engine, gallery::{away, ending, lock}, live::{self, Cohost, Pace}, online::Online, paths::{Paths, write_whole}, personas, py, reply::{self, Answer, No, Part, no}, videos};
use axum::response::Response;
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::{Duration, Instant, UNIX_EPOCH}};
use tokio::time::sleep;

/// Everyone who watches is somebody of their own to the engine, and nobody real.
const WHO: &str = "livedemo_";
const ON: &str = "livedemo";
/// How many lines can still be said out loud, and how many files of that are kept.
const LINES: usize = 60;
const SOUNDS: usize = 48;

/// A line it said: whose, and what is read out before it.
#[derive(Clone)]
struct Line { text: String, persona: String, first: Option<String> }

#[derive(Default)]
struct Now { pace: Arc<Mutex<Pace>>, said: IndexMap<String, Line>, engine: Option<Arc<Engine>> }

pub struct Practice { online: Arc<Online>, now: Mutex<Now>, dice: Mutex<Dice>, screen: Mutex<()> }

/// The first TikTok account, "" when there is none.
fn account(p: &Paths) -> String { accounts::all(p).into_iter().find(|(on, n)| on.id == "tiktok" && *n > 0).map_or(String::new(), |_| "tiktok_1".into()) }
fn speaks_as(p: &Paths, account: &str) -> String { personas::assigned(p).remove(account).unwrap_or(personas::DEFAULT.into()) }

/// Who speaks: the persona asked for, which is the one being edited, else that of the TikTok account.
fn whose(p: &Paths, asked: &str) -> String { if personas::exists(p, asked) { asked.into() } else { speaks_as(p, &account(p)) } }

/// Who is live: the account as TikTok shows it when it speaks as this persona, else the persona by its own name and face.
fn host(p: &Paths, id: &str) -> Value {
    let on = account(p);
    if !on.is_empty() && speaks_as(p, &on) == id {
        let me = cards::identity(p, accounts::platform("tiktok").expect("a platform"), 1);
        let text = |k: &str| me.get(k).map_or(String::new(), py::text_or_empty);
        let (name, handle) = (text("display_name"), text("username"));
        if !handle.is_empty() { return json!({ "name": if name.is_empty() { &handle } else { &name }, "handle": handle, "avatar": text("avatar") }) }
    }
    json!({ "name": personas::named(p, id).0, "handle": "", "avatar": cast::face_at(p, id) })
}

fn for_it<'a>(job: &'static str, persona: &'a str) -> For<'a> { For { job, persona, account: ON, chat: "live", hurry: false, first: None, turn: 0 } }

impl Practice {
    pub fn new(online: Arc<Online>) -> Self { Practice { online, now: Mutex::default(), dice: Mutex::default(), screen: Mutex::default() } }
    fn paths(&self) -> Paths { self.online.ai.paths.clone() }

    /// Why no model can write its lines, "" when one can.
    async fn why_not(&self, persona: &str) -> String {
        match self.online.ai.nobody_for(&for_it("replies", persona)).await {
            None => String::new(),
            Some(Fail::Nobody(_)) => "No model is set up to write replies. Add one under Settings, Models.".into(),
            Some(x) => py::cut(&format!("The AI could not start: {x}"), 200).into(),
        }
    }

    /// Whether anything can say it out loud.
    async fn has_a_voice(&self, persona: &str) -> bool {
        let Ok(k) = self.online.ai.known(persona).await else { return false };
        let (on, can) = (k.bot("tts.enabled"), |id: &str| k.get(id).is_some_and(|p| !k.to_ask(p).is_empty()));
        (on.is_null() || py::truthy(on)) && (can("groq") || k.chain("tts").iter().any(|e| can(&e.provider)))
    }

    /// Who goes live, how, and whether it can.
    pub async fn about(self: Arc<Self>, asked: String) -> Answer {
        let p = self.paths();
        let (id, mut all) = away(move || {
            let id = whose(&p, &asked);
            let live = live::of(&config::scoped(&p, &id)?.1);
            let all = json!({ "persona": { "id": id, "name": personas::named(&p, &id).0 }, "host": host(&p, &id), "live": live, "voice": false, "account": account(&p), "not_ready": "" });
            Ok((id, all))
        }).await?;
        let why = self.why_not(&id).await;
        all["voice"] = (why.is_empty() && self.has_a_voice(&id).await).into();
        all["not_ready"] = why.into();
        Ok(all.into())
    }

    /// A new one: nobody in it was answered yet, and what they said in the last is forgotten.
    pub fn start(&self) -> Value { *lock(&self.now) = Now::default(); json!({ "ok": true }) }

    /// Something in its chat ("quiet" when nothing is), and the line to it: what the settings say is answered, as often as they say.
    pub async fn answer(self: Arc<Self>, b: Value) -> Answer {
        let part = |k: &str, most| py::cut(py::text_or_empty(&b[k]).trim(), most).to_string();
        let (kind, text, live) = (py::text_or_empty(&b["event"]), part("text", 300), live::settings(&b["live"]));
        let name = Some(part("name", 40)).filter(|n| !n.is_empty()).unwrap_or("someone".into());
        let not = |why: &str| Ok(json!({ "answered": false, "why": why }).into());
        let (p, asked) = (self.paths(), py::text_or_empty(&b["persona"]));
        let (id, cfg, names) = away(move || {
            let id = whose(&p, &asked);
            let host = host(&p, &id);
            let names: BTreeSet<String> = [py::text_or_empty(&host["name"]), py::text_or_empty(&host["handle"]), personas::named(&p, &id).0].into_iter().filter(|n| !n.is_empty()).collect();
            let cfg = config::scoped(&p, &id)?.1;
            Ok((id, cfg, names.into_iter().collect::<Vec<_>>()))
        }).await?;
        if let Some(why) = live::passed_over(&kind, &text, &live, [&name, ""], &names) { return not(why) }
        let why = self.why_not(&id).await;
        if !why.is_empty() { return not(&why) }
        let who = if kind == "quiet" { String::new() } else { live::viewer(&name, "").replacen("live_", WHO, 1) };
        let (pace, engine) = {
            let mut now = lock(&self.now);
            (now.pace.clone(), now.engine.get_or_insert_with(|| Arc::new(Engine::new(self.online.clone(), ON))).clone())
        };
        {
            let mut pace = lock(&pace);
            if let Some(why) = pace.why_not(&live, &who) { return not(&why) }
            pace.busy = true;
        }
        let (on, began) = (Cohost { engine: &engine, cfg: &cfg, dice: &self.dice, account: None, by: Some(&id) }, Instant::now());
        let everyone = format!("{WHO}everyone");
        let said = on.says(&live, [&kind, &name, &text], if who.is_empty() { &everyone } else { &who }).await;
        // A moment before it shows, as on a real one. The time the model took counts.
        if said.as_ref().is_ok_and(|s| !s.is_empty()) { sleep(Duration::from_secs(live["reply_delay"].as_u64().unwrap_or(0)).saturating_sub(began.elapsed())).await }
        lock(&pace).busy = false;
        let line = match said {
            Ok(s) if !s.is_empty() => s,
            Ok(_) => return not("The AI did not answer"),
            Err(e) => return Ok(json!({ "answered": false, "why": "The AI did not answer", "error": py::cut(&e, 200) }).into()),
        };
        lock(&pace).note(&who);
        let (key, first) = (format!("{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)), live::read_first(&kind, &name, &text, &live));
        let mut now = lock(&self.now);
        now.said.insert(key.clone(), Line { text: line.clone(), persona: id, first });
        while now.said.len() > LINES { now.said.shift_remove_index(0); }
        Ok(json!({ "answered": true, "id": key, "text": line }).into())
    }

    /// One of its lines out loud, as files for the page to play.
    pub async fn voice(self: Arc<Self>, b: Value) -> Answer {
        let key = py::text_or_empty(&b["id"]);
        let Some(l) = lock(&self.now).said.get(&key).cloned() else { return no(404, "no such line") };
        let mut all = Vec::new();
        for what in l.first.iter().chain([&l.text]) { all.extend(self.online.ai.note(&for_it("tts", &l.persona), what).await.unwrap_or_default()) }
        if all.is_empty() { return Ok(json!({ "audio": [], "why": "No voice is set up" }).into()) }
        let p = self.paths();
        away(move || keep(&p, &key, &all).map(|names| json!({ "audio": names }).into()).or_else(|e| no(500, py::os_error(&e)))).await
    }

    /// One file as what this persona's shows, instead of what it showed.
    pub async fn put_up(self: Arc<Self>, who: String, got: Result<Sent, No>) -> Answer {
        let sent = got.map_err(|e| if e.1 == "that file is empty" { No(e.0, "That file is empty.".into()) } else { e })?;
        away(move || self.put(&who, sent)).await
    }
    fn put(&self, who: &str, sent: Sent) -> Answer {
        let (p, name) = (&self.paths(), sent.name);
        let folder = folder(p, who)?;
        let wrong = |e: io::Error| No(500.try_into().expect("a status"), format!("It could not be kept: {}", py::os_error(&e)).into());
        let (from, head) = match sent.file {
            File::Here(data) if data.len() <= PICTURE => {
                let Ok(made) = convert(p, data, if name.is_empty() { "screen" } else { &name }) else { return no(400, NEITHER) };
                let _one = lock(&self.screen);
                clear(&folder);
                write_whole(&folder.join(format!("{SCREEN}.{}", made.ending)), &made.data).map_err(wrong)?;
                return Ok(about(&folder).into())
            }
            File::Here(_) | File::TooBig => return no(400, "That picture is over 40 MB."),
            File::There(from, head) => (from, head),
        };
        if fs::metadata(&from.0).map_err(wrong)?.len() > MOST { return no(400, "That file is over 400 MB.") }
        if !videos::is_one(&name, &head) { return no(400, NEITHER) }
        let (can, own) = (videos::tools(p).is_ok(), ending(&name));
        let (from, to) = if can {
            let made = videos::Aside::new(p, "mp4").map_err(wrong)?;
            // Room for a long one: it is sent nowhere, only shown here.
            videos::convert(p, &from.0, &made.0, 1 << 30, &|_| ()).or_else(|e| no(400, e))?;
            (made, "mp4")
        } else if PLAYS.contains(&&*own) { (from, &*own) } else { return no(400, "Videos need ffmpeg: get it on the System page, or use an MP4.") };
        let to = folder.join(format!("{SCREEN}.{to}"));
        {
            let _one = lock(&self.screen);
            clear(&folder);
            fs::create_dir_all(&folder).and_then(|()| fs::rename(&from.0, &to)).map_err(wrong)?;
        }
        // Without one its tile shows that it is a video, and no more.
        if can { let _ = videos::still(p, &to, &folder.join(STILL), 360); }
        Ok(about(&folder).into())
    }

    /// It shows what is picked for it again.
    pub fn take_down(&self, who: &str) -> Answer {
        let folder = folder(&self.paths(), who)?;
        let _one = lock(&self.screen);
        clear(&folder);
        Ok(json!({ "present": false }).into())
    }
}

/// The WAVs of one line, and only the newest of all: those of now before any other, as files of one moment have one time.
fn keep(p: &Paths, key: &str, all: &[Vec<u8>]) -> io::Result<Vec<String>> {
    let on = sounds(p);
    fs::create_dir_all(&on)?;
    let names = all.iter().take(8).enumerate().map(|(i, wav)| { let name = format!("demo_{key}_{i}.wav"); fs::write(on.join(&name), wav).map(|()| name) }).collect::<io::Result<Vec<_>>>()?;
    let mut old: Vec<_> = fs::read_dir(&on)?.flatten().filter_map(|e| { let name = e.file_name().into_string().ok()?; (name.starts_with("demo_") && name.ends_with(".wav") && !names.contains(&name)).then_some((e.metadata().ok()?.modified().ok()?, name)) }).collect();
    old.sort_by(|a, b| b.cmp(a));
    for (_, name) in old.iter().skip(SOUNDS - names.len()) { let _ = fs::remove_file(on.join(name)); }
    Ok(names)
}
fn sounds(p: &Paths) -> PathBuf { p.data.join("cache").join("live_audio") }

/// One of those files, by its name only.
pub async fn audio(p: &Paths, name: &str, part: Part) -> Response {
    let ours = name.strip_prefix("demo_").and_then(|n| n.strip_suffix(".wav")?.split_once('_'))
        .is_some_and(|(key, i)| key.len() == 32 && key.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) && matches!(i.len(), 1 | 2) && i.bytes().all(|c| c.is_ascii_digit()));
    let f = sounds(p).join(name);
    if ours && f.is_file() { reply::file(f, part, "private, max-age=3600").await } else { reply::answer(no(404, "no such audio"), false) }
}

// ── What it shows ──

const SCREEN: &str = "live_screen";
const STILL: &str = "live_screen.still.jpg";
const MOST: u64 = 400 << 20;
const PICTURE: usize = 40 << 20;
const NEITHER: &str = "That isn't a picture or a video.";
/// What a browser plays as it is.
const PLAYS: [&str; 3] = ["mp4", "m4v", "webm"];

fn folder(p: &Paths, who: &str) -> Result<PathBuf, No> { if personas::exists(p, who) { Ok(personas::folder(p, who)) } else { no(404, "There's no such profile.") } }
/// All there is of it: itself, a video's still, and what a stop in the middle of writing one left.
fn all(folder: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.strip_prefix(SCREEN).is_some_and(|r| r.starts_with('.'))).collect();
    all.sort();
    all
}
fn clear(folder: &Path) { for n in all(folder) { let _ = fs::remove_file(folder.join(n)); } }
fn itself(folder: &Path) -> Option<PathBuf> { all(folder).into_iter().find(|n| !n.starts_with(STILL) && !n.ends_with(".tmp")).map(|n| folder.join(n)).filter(|f| f.is_file()) }

fn about(folder: &Path) -> Value {
    let Some((f, m)) = itself(folder).and_then(|f| { let m = fs::metadata(&f).ok()?; Some((f, m)) }) else { return json!({ "present": false }) };
    let at = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis() as u64);
    json!({ "present": true, "kind": if PLAYS.contains(&&*ending(&f.to_string_lossy())) { "video" } else { "image" }, "size": m.len(), "still": folder.join(STILL).is_file(), "version": at })
}

/// Whether this persona's has one of its own, and what kind.
pub fn has(p: &Paths, who: &str) -> Answer { Ok(about(&folder(p, who)?).into()) }

/// It, or a video's still. Its address changes with the file, so it is kept for good.
pub async fn show(p: Paths, who: String, still: bool, part: Part) -> Response {
    let found = away(move || { let on = folder(&p, &who)?; if still { Some(on.join(STILL)).filter(|f| f.is_file()) } else { itself(&on) }.map_or_else(|| no(404, "It has no screen of its own."), Ok) }).await;
    let mut r = match found { Ok(f) => reply::file(f, part, "private, max-age=31536000, immutable").await, Err(e) => return reply::answer(Err(e), false) };
    r.headers_mut().insert("x-content-type-options", "nosniff".parse().expect("a header"));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str) -> Paths {
        let data = std::env::temp_dir().join(format!("practice-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        Paths { data }
    }

    #[test]
    fn only_the_newest_are_kept() {
        let p = at("sounds");
        fs::create_dir_all(sounds(&p)).unwrap();
        for i in 0..60 { fs::write(sounds(&p).join(format!("demo_old_{i}.wav")), "x").unwrap() }
        fs::write(sounds(&p).join("1_real_0.wav"), "x").unwrap();
        let names = keep(&p, "k", &vec![b"wav".to_vec(); 10]).unwrap();
        assert_eq!((names.len(), &*names[7]), (8, "demo_k_7.wav"));
        assert!(names.iter().all(|n| sounds(&p).join(n).is_file()) && sounds(&p).join("1_real_0.wav").is_file());
        assert_eq!(fs::read_dir(sounds(&p)).unwrap().count(), SOUNDS + 1);
    }

    #[test]
    fn what_it_shows() {
        let p = at("screen");
        let on = personas::folder(&p, personas::DEFAULT);
        assert!(folder(&p, "").is_err() && folder(&p, "../x").is_err());
        assert_eq!(about(&on), json!({ "present": false }));
        fs::create_dir_all(&on).unwrap();
        for n in ["live_screen.still.jpg", "live_screen.png.9-1.tmp", "live_screens.png", "avatar.jpg"] { fs::write(on.join(n), "x").unwrap() }
        assert_eq!(itself(&on), None);
        fs::write(on.join("live_screen.webm"), "four").unwrap();
        let now = about(&on);
        assert_eq!((&now["kind"], &now["size"], &now["still"]), (&json!("video"), &json!(4), &json!(true)));
        clear(&on);
        assert_eq!(fs::read_dir(&on).unwrap().count(), 2);
    }
}
