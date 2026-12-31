//! How a running account is asked something: a file of commands it reads, and one of answers (app/core/ipc.py).
use crate::{clock, paths::{Paths, write_whole}, py};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, VecDeque}, fs::{self, File, TryLockError}, hash::{BuildHasher, RandomState}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, MutexGuard}, time::{Duration, Instant, SystemTime}};
use tokio::{sync::{Notify, mpsc, oneshot}, task::spawn_blocking, time::{sleep, timeout}};

/// A file of these is a few KB. One past this is damaged, and is begun again.
const BIG: u64 = 8 << 20;
/// Answers nobody came back for: the newest are kept.
const ANSWERS: usize = 40;
/// The longest an account is waited for, in the tests.
static PATIENCE: LazyLock<Duration> = LazyLock::new(|| std::env::var("LLMSELFBOT_PATIENCE").ok().and_then(|s| s.parse().ok()).map_or(Duration::MAX, Duration::from_secs_f64));

/// Discord's are beside the settings, where they were before there were others.
fn file(p: &Paths, what: &str, target: &str) -> PathBuf {
    let name = format!("tg_{what}_{target}.json");
    if target.starts_with(|c: char| c.is_ascii_digit()) { p.config(&name) } else { p.data.join("ipc").join(name) }
}

fn read(path: &Path) -> Value {
    if fs::metadata(path).map_or(0, |m| m.len()) > BIG { return Value::Null }
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Around reading one and writing it back: whoever else does that waits, here and in Python's programs (held() in
/// app/utils/atomic.py), or what they wrote in between is lost. After two seconds it goes on without: never stuck.
struct Held { _file: Option<File>, _one: MutexGuard<'static, ()> }
fn hold(p: &Paths, path: &Path) -> Held {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (dir, name) = (p.data.join("ipc"), path.file_name().unwrap_or_default().to_string_lossy());
    let _ = fs::create_dir_all(&dir);
    let _file = File::options().read(true).write(true).create(true).truncate(false).open(dir.join(format!("{name}.lock"))).ok();
    let until = Instant::now() + Duration::from_secs(2);
    while let Some(f) = &_file && matches!(f.try_lock(), Err(TryLockError::WouldBlock)) && Instant::now() < until { std::thread::sleep(Duration::from_millis(5)) }
    Held { _file, _one }
}

/// What an account in this same process is asked. Nobody waits for the answer to some of it.
pub struct Asked { pub cmd: String, pub with: Value, pub answer: Option<oneshot::Sender<Value>> }

/// The accounts that run in here: they are asked at once, with no file between. And how each is told to look in its file.
type Here = HashMap<PathBuf, (String, mpsc::UnboundedSender<Asked>, Arc<Notify>)>;
static HERE: LazyLock<Mutex<Here>> = LazyLock::new(Mutex::default);
fn here() -> MutexGuard<'static, Here> { HERE.lock().unwrap_or_else(|e| e.into_inner()) }

/// One account that listens in here, for as long as this is kept.
pub struct Listening { file: PathBuf, look: Arc<Notify> }
impl Drop for Listening { fn drop(&mut self) { here().remove(&self.file); } }
pub fn listen(p: &Paths, target: &str) -> (Listening, mpsc::UnboundedReceiver<Asked>) {
    let (file, look, (to, from)) = (file(p, "commands", target), Arc::<Notify>::default(), mpsc::unbounded_channel());
    here().insert(file.clone(), (target.into(), to, look.clone()));
    (Listening { file, look }, from)
}

impl Listening {
    /// Until its file has something new in it, by what it was when it was last looked at. Those that say so are heard at
    /// once; the control bot is a program of its own and says nothing, so it is looked at every `secs` too.
    pub async fn left(&self, seen: &mut Option<(SystemTime, u64)>, secs: f64) {
        loop {
            let _ = timeout(Duration::from_secs_f64(secs), self.look.notified()).await;
            let now = fs::metadata(&self.file).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
            if now != *seen { *seen = now; if now.is_some_and(|n| n.1 > 2) { return } }
        }
    }
}

/// It runs in here.
pub fn listens(p: &Paths, target: &str) -> bool { here().contains_key(&file(p, "commands", target)) }

/// Somebody left this one a command.
pub fn look(target: &str) { here().values().filter(|(t, ..)| t == target).for_each(|(_, _, look)| look.notify_one()) }

/// Something went wrong with an account in here, or with one this program looks after: the control bot looks for it at once.
pub static ALERTS: Notify = Notify::const_new();

/// What an account left the control bot of that, taken out.
pub fn alerts(p: &Paths, target: &str) -> Vec<Value> {
    let path = file(p, "commands", target);
    let of = |c: &Value| c["cmd"] == "send_error_notification";
    if !read(&path).as_array().is_some_and(|a| a.iter().any(of)) { return Vec::new() }
    let _one = hold(p, &path);
    let Value::Array(all) = read(&path) else { return Vec::new() };
    let (mine, keep): (Vec<_>, Vec<_>) = all.into_iter().partition(of);
    // What can't be taken out would be said again and again.
    if write_whole(&path, Value::from(keep).to_string()).is_err() { return Vec::new() }
    mine.into_iter().map(|mut c| c["payload"].take()).collect()
}

/// Said to it directly, when it runs in here. What is for the control bot stays in the file, where that one looks.
fn told(p: &Paths, target: &str, cmd: &str, with: &Value, answer: Option<oneshot::Sender<Value>>) -> bool {
    if cmd == "send_error_notification" { return false }
    here().get(&file(p, "commands", target)).is_some_and(|(_, to, _)| to.send(Asked { cmd: cmd.into(), with: with.clone(), answer }).is_ok())
}

/// The commands others left it in its file, taken out: all but those for the control bot, and those with a number it had before.
pub fn left_for(p: &Paths, target: &str, had: &mut VecDeque<String>) -> Vec<(String, String, Value)> {
    let path = file(p, "commands", target);
    if !path.exists() { return Vec::new() }
    let _one = hold(p, &path);
    let Value::Array(all) = read(&path) else { return Vec::new() };
    let (keep, mine): (Vec<_>, Vec<_>) = all.into_iter().filter(Value::is_object).partition(|c| c["cmd"] == "send_error_notification");
    if mine.is_empty() { return Vec::new() }
    let _ = write_whole(&path, Value::from(keep).to_string());
    let mut out = Vec::new();
    for c in mine {
        let id = py::text_or_empty(&c["id"]);
        if had.contains(&id) { continue }
        if had.len() == 500 { had.pop_front(); }
        had.push_back(id.clone());
        out.push((id, py::text_or_empty(&c["cmd"]), c["payload"].clone()));
    }
    out
}

/// The answer to one of those.
pub fn answer(p: &Paths, target: &str, id: &str, with: Value) {
    let path = file(p, "results", target);
    let _one = hold(p, &path);
    let mut all = match read(&path) { Value::Object(o) => o, _ => Map::new() };
    all.insert(id.into(), with);
    let _ = write_whole(&path, Value::from(all).to_string());
}

/// Leaves it a command. Its number, or nothing when the file can't be written.
pub fn send(p: &Paths, target: &str, cmd: &str, with: Value) -> Option<String> {
    if told(p, target, cmd, &with, None) { return Some(String::new()) }
    leave(p, target, cmd, with)
}

/// The same in its file, whoever reads that.
pub fn leave(p: &Paths, target: &str, cmd: &str, with: Value) -> Option<String> {
    let id = format!("{:016x}{:016x}", RandomState::new().hash_one(cmd), RandomState::new().hash_one(target));
    let path = file(p, "commands", target);
    let _one = hold(p, &path);
    let mut all = match read(&path) { Value::Array(a) => a, _ => Vec::new() };
    all.push(json!({ "id": id, "cmd": cmd, "payload": with, "ts": clock::now() }));
    let done = write_whole(&path, Value::from(all).to_string()).ok().map(|_| id);
    if cmd == "send_error_notification" { ALERTS.notify_one() }
    done
}

/// Its answer, taken out of the file.
fn take(p: &Paths, path: &Path, id: &str) -> Option<Value> {
    let _one = hold(p, path);
    let Value::Object(mut all) = read(path) else { return None };
    let got = all.shift_remove(id)?;
    let skip = all.len().saturating_sub(ANSWERS);
    let _ = write_whole(path, Value::from(all.into_iter().skip(skip).collect::<Map<_, _>>()).to_string());
    Some(got)
}

/// Asks it, and waits for the answer: nothing when it isn't running or takes longer.
pub async fn ask(p: &Paths, target: &str, cmd: &str, with: Value, wait: Duration) -> Option<Value> {
    let (to, answer) = oneshot::channel();
    // One that stops meanwhile says nothing more.
    if told(p, target, cmd, &with, Some(to)) { return timeout(wait.min(*PATIENCE), answer).await.ok()?.ok() }
    let until = Instant::now() + wait.min(*PATIENCE);
    let (paths, t, c) = (p.clone(), target.to_string(), cmd.to_string());
    let Some(id) = spawn_blocking(move || leave(&paths, &t, &c, with)).await.ok()? else { return Some(json!({ "ok": false, "reason": "could not write IPC command file" })) };
    let path = file(p, "results", target);
    let mut seen = None;
    while Instant::now() < until {
        // Read again only when it was written again.
        let now = fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if now.is_some() && now != seen {
            seen = now;
            let (p, path, id) = (p.clone(), path.clone(), id.clone());
            if let Ok(Some(v)) = spawn_blocking(move || take(&p, &path, &id)).await { return Some(v) }
        }
        sleep(Duration::from_millis(100)).await;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_question_and_its_answer() {
        let p = Paths { data: std::env::temp_dir().join(format!("ipc-{}", std::process::id())) };
        send(&p, "2", "pause", json!({})).unwrap();
        let id = send(&p, "2", "wipe", json!({ "a": 1 })).unwrap();
        let all = read(&p.config("tg_commands_2.json"));
        assert_eq!((all[0]["cmd"].as_str(), all[1]["id"].as_str(), &all[1]["payload"]["a"]), (Some("pause"), Some(id.as_str()), &json!(1)));
        assert!(send(&p, "snap2", "pause", json!({})).is_some() && p.data.join("ipc/tg_commands_snap2.json").exists());
        let old: Map<_, _> = (0..60).map(|i| (format!("old{i}"), json!(i))).chain([(id.clone(), json!("yes"))]).collect();
        let path = file(&p, "results", "2");
        fs::write(&path, Value::from(old).to_string()).unwrap();
        assert_eq!((take(&p, &path, "no"), take(&p, &path, &id), take(&p, &path, &id)), (None, Some(json!("yes")), None));
        let left = read(&path);
        assert_eq!((left.as_object().unwrap().len(), &left["old20"], left.get("old19")), (ANSWERS, &json!(20), None));
        fs::remove_dir_all(&p.data).unwrap();
    }

    #[tokio::test]
    async fn one_that_runs_in_here() {
        let p = Paths { data: std::env::temp_dir().join(format!("ipc-here-{}", std::process::id())) };
        let (listening, mut from) = listen(&p, "wa");
        tokio::spawn(async move { while let Some(a) = from.recv().await { if let Some(to) = a.answer { let _ = to.send(json!([a.cmd, a.with])); } } });
        let second = Duration::from_secs(1);
        assert_eq!(ask(&p, "wa", "pause", json!({ "a": 1 }), second).await, Some(json!(["pause", { "a": 1 }])));
        assert!(send(&p, "wa", "shutdown", json!({})).is_some() && !file(&p, "commands", "wa").exists());
        // The control bot looks in the file, and what others leave there is taken once.
        send(&p, "wa", "send_error_notification", json!({ "title": "x" })).unwrap();
        let id = leave(&p, "wa", "wipe", json!({})).unwrap();
        let mut had = VecDeque::new();
        assert_eq!(left_for(&p, "wa", &mut had), [(id.clone(), "wipe".to_string(), json!({}))]);
        assert!(left_for(&p, "wa", &mut had).is_empty() && read(&file(&p, "commands", "wa")).as_array().unwrap().len() == 1);
        answer(&p, "wa", &id, json!("done"));
        assert_eq!(take(&p, &file(&p, "results", "wa"), &id), Some(json!("done")));
        drop(listening);
        assert!(!told(&p, "wa", "pause", &json!({}), None));
        fs::remove_dir_all(&p.data).unwrap();
    }
}
