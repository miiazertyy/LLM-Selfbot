//! How a running account is asked something: a file of commands it reads, and one of answers (app/core/ipc.py).
use crate::{clock, paths::{Paths, write_whole}};
use serde_json::{Map, Value, json};
use std::{fs, hash::{BuildHasher, RandomState}, path::{Path, PathBuf}, sync::{LazyLock, Mutex, MutexGuard}, time::{Duration, Instant}};
use tokio::{task::spawn_blocking, time::sleep};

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

fn hold() -> MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Leaves it a command. Its number, or nothing when the file can't be written.
pub fn send(p: &Paths, target: &str, cmd: &str, with: Value) -> Option<String> {
    let id = format!("{:016x}{:016x}", RandomState::new().hash_one(cmd), RandomState::new().hash_one(target));
    let path = file(p, "commands", target);
    let _one = hold();
    let mut all = match read(&path) { Value::Array(a) => a, _ => Vec::new() };
    all.push(json!({ "id": id, "cmd": cmd, "payload": with, "ts": clock::now() }));
    write_whole(&path, Value::from(all).to_string()).ok().map(|_| id)
}

/// Its answer, taken out of the file.
fn take(path: &Path, id: &str) -> Option<Value> {
    let _one = hold();
    let Value::Object(mut all) = read(path) else { return None };
    let got = all.shift_remove(id)?;
    let skip = all.len().saturating_sub(ANSWERS);
    let _ = write_whole(path, Value::from(all.into_iter().skip(skip).collect::<Map<_, _>>()).to_string());
    Some(got)
}

/// Asks it, and waits for the answer: nothing when it isn't running or takes longer.
pub async fn ask(p: &Paths, target: &str, cmd: &str, with: Value, wait: Duration) -> Option<Value> {
    let until = Instant::now() + wait.min(*PATIENCE);
    let (paths, t, c) = (p.clone(), target.to_string(), cmd.to_string());
    let Some(id) = spawn_blocking(move || send(&paths, &t, &c, with)).await.ok()? else { return Some(json!({ "ok": false, "reason": "could not write IPC command file" })) };
    let path = file(p, "results", target);
    let mut seen = None;
    while Instant::now() < until {
        // Read again only when it was written again.
        let now = fs::metadata(&path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if now.is_some() && now != seen {
            seen = now;
            let (path, id) = (path.clone(), id.clone());
            if let Ok(Some(v)) = spawn_blocking(move || take(&path, &id)).await { return Some(v) }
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
        assert_eq!((take(&path, "no"), take(&path, &id), take(&path, &id)), (None, Some(json!("yes")), None));
        let left = read(&path);
        assert_eq!((left.as_object().unwrap().len(), &left["old20"], left.get("old19")), (ANSWERS, &json!(20), None));
        fs::remove_dir_all(&p.data).unwrap();
    }
}
