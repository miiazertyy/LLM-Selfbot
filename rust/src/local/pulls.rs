//! Getting a model: Ollama fetches its own, and for llama.cpp the app fetches the file, into the folder it starts it with. One
//! at a time, the rest waiting their turn. A download is minutes long, so whoever asks has an answer at once and the page looks
//! at how it goes.
use super::{Here, files::Writer, hub::{self, Fail, RepoFile}, lock, machine::{self, GB, Machine, gb, nap, need}, servers::{Gets, root}};
use crate::{clock, http::{self, Body, Trouble}, models::aside, paths::write_whole, py};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, VecDeque}, fs, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::sync::watch;

/// How long nothing at all may come.
const WAIT: Duration = Duration::from_secs(60);
/// A connection that drops is made again this many times in a row, a little longer apart each time. Any progress starts the
/// count over. One computer had Hugging Face cut about every other connection as it opened.
const TRIES: u32 = 8;

/// The one under way, and how the one before ended, which a queue going straight on to the next must not swallow.
#[derive(Default)]
struct Now { active: bool, model: String, status: String, percent: i64, done: i64, total: i64, error: String, finished: f64, cancel: bool, last: Option<Last>, queue: VecDeque<Job> }

/// `asked` is what it was asked for by, `model` what it is called now that it is in: for llama.cpp, its file's name.
#[derive(Clone)]
pub struct Last { pub model: String, asked: String, pub error: String, pub cancelled: bool, at: f64 }

struct Job { model: String, base: String, files: Option<Files> }

/// What to fetch of a repo.
struct Files { repo: String, pick: RepoFile, vision: Option<RepoFile>, warning: String }
impl Files { fn total(&self) -> i64 { self.pick.size + self.vision.as_ref().map_or(0, |v| v.size) } }

pub struct Pulls { now: Mutex<Now>, stop: watch::Sender<bool> }
impl Default for Pulls { fn default() -> Self { Pulls { now: Mutex::default(), stop: watch::Sender::new(false) } } }

enum End { Ready, Stopped }

impl Here {
    pub fn pull_status(&self) -> Value {
        let n = lock(&self.pulls.now);
        json!({ "active": n.active, "model": n.model, "status": n.status, "percent": n.percent, "done": n.done, "total": n.total, "error": n.error, "finished_at": n.finished, "cancel": n.cancel,
            "last": n.last.as_ref().map(|l| json!({ "model": l.model, "asked": l.asked, "error": l.error, "cancelled": l.cancelled, "at": l.at })),
            "queue": n.queue.iter().map(|j| json!({ "model": j.model })).collect::<Vec<_>>() })
    }

    /// Starts one, or puts it in the queue. What to fetch and whether it fits is worked out as it is asked for, so that a mistake
    /// is said then, and not when its turn comes. `as_typed`: a name that has been worked out already.
    pub async fn start_pull(self: &Arc<Self>, model: &str, base: &str, as_typed: bool) -> Result<Value, String> {
        let job = match self.gets(base).await { Gets::File => self.plan_file(model, base).await?, _ => plan_ollama(model, base, as_typed).await? };
        let mut now = lock(&self.pulls.now);
        if now.active && now.model == job.model || now.queue.iter().any(|q| q.model == job.model) { return Err(format!("{} is already on its way.", job.model)) }
        let (name, warning) = (job.model.clone(), job.files.as_ref().map_or(String::new(), |f| f.warning.clone()));
        if now.active { now.queue.push_back(job); return Ok(json!({ "ok": true, "model": name, "queued": now.queue.len(), "warning": warning })) }
        self.run(&mut now, job);
        Ok(json!({ "ok": true, "model": name, "warning": warning }))
    }

    fn run(self: &Arc<Self>, now: &mut Now, job: Job) {
        let (last, queue) = (now.last.take(), std::mem::take(&mut now.queue));
        *now = Now { active: true, model: job.model.clone(), status: "starting".into(), total: job.files.as_ref().map_or(0, Files::total), last, queue, ..Now::default() };
        self.pulls.stop.send_replace(false);
        let h = self.clone();
        tokio::spawn(async move {
            let got = match &job.files { Some(f) => h.fetch_files(&job, f).await, None => h.fetch_ollama(&job).await };
            {
                let mut now = lock(&h.pulls.now);
                match &got { Ok(End::Stopped) => now.status = "cancelled".into(), Ok(End::Ready) => { now.status = "ready".into(); now.percent = 100 } Err(why) => now.error.clone_from(why) }
            }
            if let Err(why) = got { h.say(&format!("Download failed: {why}"), "error") }
            h.finish(job.model).await;
        });
    }

    /// One ended: said, kept as the last one, and the next in the queue started.
    async fn finish(self: &Arc<Self>, asked: String) {
        // The pickers have the new list by the time anyone hears of it.
        self.models_changed().await;
        let mut now = lock(&self.pulls.now);
        let at = clock::now();
        (now.active, now.finished) = (false, at);
        let last = Last { model: if now.model.is_empty() { asked.clone() } else { now.model.clone() }, asked, error: now.error.clone(), cancelled: now.cancel, at };
        now.last = Some(last.clone());
        if last.cancelled { self.logs.add("local", &format!("Stopped downloading {}", last.asked), None) } else if last.error.is_empty() { self.logs.add("local", &format!("{} is ready to use", last.model), None) }
        if let Some(next) = now.queue.pop_front() { self.run(&mut now, next) }
    }

    /// Takes one out of the queue before its turn.
    pub fn unqueue(&self, model: &str) -> bool { let mut n = lock(&self.pulls.now); let before = n.queue.len(); n.queue.retain(|j| j.model != model); n.queue.len() < before }

    /// Stops the one under way. The queue goes on to the next.
    pub fn cancel_pull(&self) -> Value {
        let mut n = lock(&self.pulls.now);
        if !n.active { return json!({ "ok": false, "reason": "Nothing is downloading." }) }
        (n.cancel, n.status) = (true, "stopping".into());
        self.pulls.stop.send_replace(true);
        json!({ "ok": true })
    }

    /// Done with its work, or stopped in the middle of it.
    async fn unless_stopped<T>(&self, work: impl Future<Output = Result<T, String>>) -> Result<Option<T>, String> {
        let mut stop = self.pulls.stop.subscribe();
        tokio::select! { biased; _ = stop.wait_for(|s| *s) => Ok(None), r = work => r.map(Some) }
    }

    fn shown(&self, status: &str, done: i64, total: i64) {
        let mut n = lock(&self.pulls.now);
        // Stopping stays said until it has stopped.
        if !n.cancel { n.status = status.into() }
        (n.done, n.total, n.percent) = (done, total, if total > 0 { (done as i128 * 100 / total as i128) as i64 } else { 0 });
    }

    /// Asked for once it runs: gone or done, by what it was asked for and since when.
    pub fn pull_ended(&self, asked: &str, since: f64) -> Option<Last> { lock(&self.pulls.now).last.clone().filter(|l| l.at >= since && l.asked == asked) }

    /// Ollama says a line of JSON every second or so for as long as it takes, and stops when nobody listens any more.
    async fn fetch_ollama(&self, job: &Job) -> Result<End, String> {
        let name = &job.model;
        let work = async {
            let ask = Body::Json(json!({ "model": name, "stream": true }).to_string());
            let mut a = http::begin(&format!("{}/api/pull", root(&job.base)), ask, WAIT).await.map_err(|e| e.why())?;
            self.logs.add("local", &format!("Downloading {name}"), None);
            if !a.status().is_success() { return Err(format!("Ollama answered {}.", a.status().as_u16())) }
            let (mut line, mut said) = (Vec::new(), Said::default());
            loop {
                let piece = http::piece(&mut a, WAIT).await.map_err(|e| e.why())?;
                line.extend_from_slice(piece.as_ref().map_or(b"\n", |p| p.as_ref()));
                while let Some(end) = line.iter().position(|c| *c == b'\n') {
                    let one: Vec<u8> = line.drain(..=end).collect();
                    let Ok(v) = serde_json::from_slice::<Value>(&one) else { continue };
                    if py::truthy(&v["error"]) { return Err(py::text(&v["error"])) }
                    let (status, n) = (py::text_or_empty(&v["status"]), |k: &str| v[k].as_i64().unwrap_or(0));
                    self.shown(&status, n("completed"), n("total"));
                    if said.now() { let much = if n("total") > 0 { format!(" {}%", n("completed") * 100 / n("total")) } else { String::new() }; self.logs.add("local", &format!("{name}: {status}{much}"), None) }
                }
                if piece.is_none() { return Ok(()) }
            }
        };
        Ok(if self.unless_stopped(work).await?.is_some() { End::Ready } else { End::Stopped })
    }

    /// Which files of a repo to fetch for llama.cpp: the model in the size this computer can run, unless one was named, and its
    /// vision part with it when it has one.
    async fn plan_file(&self, model: &str, base: &str) -> Result<Job, String> {
        let Some((repo, tag)) = hub::typed(model) else { return Err("Give it as a Hugging Face repo: user/model, or user/model:Q4_K_M.".into()) };
        let files = hub::files(&repo).await.map_err(|e| format!("Hugging Face did not answer about {repo}: {}", e.why()))?;
        let models = hub::models(&files);
        if models.is_empty() { return Err(format!("{repo} has no model file llama.cpp can run (a .gguf).")) }
        let vision = hub::vision(&files);
        let extra = vision.as_ref().map_or(0, |v| v.size);
        let folder = self.folder().map_err(|e| py::os_error(&e))?;
        let m = Machine::now(&folder).await;
        let with = Machine { free: m.free - extra, ..m };
        let mut warning = String::new();
        let pick = if tag.is_empty() {
            match hub::choices(&files, &with) {
                Ok(p) => p.into_iter().next().expect("one that fits"),
                Err(why) => {
                    // Named, so that it can be typed in: something that does fit, a smaller copy by someone else among them.
                    let fits = hub::alternatives(&repo, &with).await.into_iter().next().map_or(String::new(), |a| format!(" {}:{} fits ({}).", a.repo, a.tag, gb(a.size)));
                    return Err(format!("No size of {repo} fits this computer: {why}.{fits}"))
                }
            }
        } else {
            let Some(pick) = models.iter().find(|f| f.tag == tag).cloned() else { return Err(format!("{repo} has no {tag}. It has {}.", models.iter().map(|f| &*f.tag).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", "))) };
            if pick.size + extra > m.free - GB { return Err(format!("Not enough room on the disk: it is {} and the disk has {} free.", gb(pick.size + extra), gb(m.free.max(0)))) }
            // Asked for by name: fetched, but said plainly when this computer can't run it at speed.
            if !with.runs(pick.size) { warning = format!("{tag} needs about {} of memory and this computer can give a model about {}: it will be slow.", gb(need(pick.size)), gb(with.budget())) }
            pick
        };
        Ok(Job { model: format!("{repo}:{}", pick.tag), base: base.into(), files: Some(Files { repo, pick, vision, warning }) })
    }

    async fn fetch_files(self: &Arc<Self>, job: &Job, f: &Files) -> Result<End, String> {
        let folder = self.folder().map_err(|e| py::os_error(&e))?;
        let stem = f.pick.stem().to_string();
        // One that can see goes in a folder of its own with its vision part beside it: llama.cpp pairs the two only like that, and
        // names the model after the folder. Without it a picture is answered with "image input is not supported".
        let home = if f.vision.is_some() { folder.join(&stem) } else { folder.clone() };
        let target = home.join(f.pick.base());
        let total = f.total();
        self.logs.add("local", &format!("Downloading {} for llama.cpp{}", job.model, if f.vision.is_some() { ", with its vision part" } else { "" }), None);
        let work = async {
            tokio::fs::create_dir_all(&home).await.map_err(|e| Fail::Disk(e).why())?;
            let mut before = 0;
            for one in std::iter::once(&f.pick).chain(&f.vision) {
                let to = home.join(one.base());
                // Here already, whole.
                if one.size == 0 || tokio::fs::metadata(&to).await.ok().is_none_or(|m| !m.is_file() || m.len() as i64 != one.size) {
                    let part = part_of(&to);
                    // What came down so far stays when it fails: asked for again, it goes on from there.
                    self.fetch(&format!("{}/{}/resolve/main/{}", hub::SITE, f.repo, one.name), &part, one.size, before, total, &job.model).await.map_err(|e| e.why())?;
                    tokio::fs::rename(&part, &to).await.map_err(|e| Fail::Disk(e).why())?;
                }
                before += one.size;
            }
            Ok(())
        };
        if self.unless_stopped(work).await?.is_none() {
            for one in std::iter::once(&f.pick).chain(&f.vision) { let _ = tokio::fs::remove_file(part_of(&home.join(one.base()))).await; }
            return Ok(End::Stopped)
        }
        // The same model fetched before without its vision part lay loose in the folder: one model, one place.
        let loose = folder.join(f.pick.base());
        if loose != target { let _ = tokio::fs::remove_file(loose).await; }
        let row = json!({ "repo": f.repo, "tag": f.pick.tag, "file": f.pick.name, "vision": f.vision.as_ref().map_or("", |v| &v.name) });
        let _ = aside({ let stem = stem.clone(); move || { remember(&folder, &stem, row); Ok(()) } }).await;
        // Called from here on what llama.cpp lists it as, which is what is picked under Models.
        self.shown("starting llama.cpp", total, total);
        lock(&self.pulls.now).model = stem;
        // It reads its folder only as it starts.
        self.restart("llamacpp", &job.base).await;
        Ok(End::Ready)
    }

    /// A big file down into `part`, going on from where it stopped: after a dropped connection, and from what an earlier try left.
    /// `before` and `all` make it a piece of a download of several.
    async fn fetch(&self, url: &str, part: &Path, size: i64, before: i64, all: i64, label: &str) -> Result<(), Fail> {
        let mut done = tokio::fs::metadata(part).await.map_or(0, |m| m.len() as i64);
        if size > 0 && done > size { tokio::fs::remove_file(part).await?; done = 0 }
        let (mut misses, mut said) = (0, Said::default());
        loop {
            let had = done;
            let e = match self.fetch_on(url, part, size, &mut done, before, all, label, &mut said).await {
                Ok(()) => return Ok(()),
                // It has the whole file already.
                Err(Fail::Said(416)) if done > 0 => return Ok(()),
                Err(e @ (Fail::Said(408 | 429 | 500 | 502..=504) | Fail::Net(_))) => e,
                Err(e) => return Err(e),
            };
            misses = if done > had { 1 } else { misses + 1 };
            if misses > TRIES { return Err(e) }
            self.shown("reconnecting", before + done, if all > 0 { all } else { size });
            nap((1.5 * misses as f64).min(8.0)).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_on(&self, url: &str, part: &Path, size: i64, done: &mut i64, before: i64, all: i64, label: &str, said: &mut Said) -> Result<(), Fail> {
        let mut headers = hub::headers("*/*");
        headers.push(("accept-encoding".into(), "identity".into()));
        if *done > 0 { headers.push(("range".into(), format!("bytes={done}-"))) }
        let mut a = hub::follow(url, &headers, WAIT).await?;
        let status = a.status().as_u16();
        if status >= 300 { return Err(Fail::Said(status)) }
        // Asked to go on, it sent the whole file instead: the file starts over.
        if status != 206 { *done = 0 }
        let total = a.content_length().filter(|n| *n > 0).map_or(size, |n| *done + n as i64);
        let whole = if all > 0 { all } else { total };
        self.shown("downloading", before + *done, whole);
        let mut file = Writer::open(part, *done > 0, 1 << 20).await?;
        loop {
            let piece = match http::piece(&mut a, WAIT).await { Ok(p) => p, Err(e) => { file.done().await?; return Err(Fail::Net(e)) } };
            let Some(p) = piece else { break };
            file.add(p.as_ref()).await?;
            *done += p.as_ref().len() as i64;
            self.shown("downloading", before + *done, whole);
            if said.now() { self.logs.add("local", &format!("{label}: {}%", if whole > 0 { (before + *done) as i128 * 100 / whole as i128 } else { 0 }), None) }
        }
        file.done().await?;
        // It ended short of the whole file: asked again for the rest.
        if total > 0 && *done < total { return Err(Fail::Net(Trouble::Broke("the download stopped part way".into()))) }
        Ok(())
    }

    /// The repo a llama.cpp model came from: as it was written down when it was fetched, else found by its name.
    pub async fn source_of(&self, model: &str) -> Option<String> {
        if let Ok(f) = self.folder() && let Some(r) = sources(&f)[model]["repo"].as_str().filter(|r| !r.is_empty()) { return Some(r.into()) }
        hub::by_name(model).await
    }
}

/// How often a download is written about in the log: the first time, and then every twenty seconds.
#[derive(Default)]
struct Said(Option<Instant>);
impl Said { fn now(&mut self) -> bool { let due = self.0.is_none_or(|t| t.elapsed().as_secs() >= 20); if due { self.0 = Some(Instant::now()) } due } }

fn part_of(to: &Path) -> PathBuf { let mut n = to.file_name().unwrap_or_default().to_os_string(); n.push(".part"); to.with_file_name(n) }

/// Where each file came from, so that a model can be looked up on Hugging Face again.
fn sources(folder: &Path) -> Value { fs::read(folder.join("sources.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).filter(Value::is_object).unwrap_or_else(|| Map::new().into()) }
fn remember(folder: &Path, stem: &str, row: Value) { let mut all = sources(folder); all[stem] = row; let _ = write_whole(&folder.join("sources.json"), serde_json::to_string_pretty(&all).unwrap_or_default()); }

/// What Ollama should be asked for. Its own models are bare names with a tag; one with a slash in it is a repo on Hugging Face,
/// which it takes from there by the name hf.co/org/repo.
fn ollama_name(typed: &str) -> String {
    let name = typed.trim();
    let is = |p: &str| name.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    if !name.contains('/') || ["hf.co/", "registry.ollama.ai/", "ollama.com/"].iter().any(|p| is(p)) { return name.into() }
    format!("hf.co/{}", if is("huggingface.co/") { &name["huggingface.co/".len()..] } else { name })
}

async fn plan_ollama(model: &str, base: &str, as_typed: bool) -> Result<Job, String> {
    let name = ollama_name(model);
    if name.is_empty() { return Err("No model name given.".into()) }
    let model = if as_typed { name } else { hub::for_pull(&name, &machine_for_ollama().await).await? };
    Ok(Job { model, base: base.into(), files: None })
}

/// This computer, with the disk Ollama downloads to.
pub async fn machine_for_ollama() -> Machine { let d = super::servers::ollama_dir(); machine::Machine::now(&if d.is_dir() { d } else { super::servers::home() }).await }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_ollama_is_asked_for() {
        assert_eq!(["llama3.1:8b", " openai/x ", "HuggingFace.co/a/b:Q4", "hf.co/a/b", "Ollama.com/me/x", ""].map(ollama_name), ["llama3.1:8b", "hf.co/openai/x", "hf.co/a/b:Q4", "hf.co/a/b", "Ollama.com/me/x", ""]);
        assert_eq!(part_of(Path::new("/a/M.Q4.gguf")), Path::new("/a/M.Q4.gguf.part"));
    }
}
