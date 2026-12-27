//! The pipe between this program and the Python app that started it: a line of JSON for each thing said (app/web/front.py).
//!
//! It says  {"log": [source, text, level]}, {"earlier": [lines]}, {"event": [kind, what]}, {"id": 1, "do": "start", "child": "discord_1"}
//! We say   {"id": 1, "got": ...}, {"chat": [child, what]}, {"down": [children]}
use crate::{logs::Logs, workers::Workers};
use serde_json::{Value, json};
use std::{io::{BufRead, Write, stdin, stdout}, sync::Arc};
use tokio::{runtime::Handle, sync::Notify, task::spawn_blocking};

pub fn say(what: &Value) {
    let mut out = stdout().lock();
    let _ = writeln!(out, "{what}").and_then(|_| out.flush());
}

/// Reads until it ends, which is the Python app ending, and then says so.
pub fn listen(logs: Arc<Logs>, workers: Arc<Workers>, over: Arc<Notify>) {
    let on = Handle::current();
    std::thread::spawn(move || {
        for line in stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            // Whatever goes wrong in one of them, the next is still heard.
            if let Some([source, text, level]) = v["log"].as_array().map(Vec::as_slice) { logs.add(source.as_str().unwrap_or_default(), text.as_str().unwrap_or_default(), level.as_str()) }
            else if let Some([kind, what]) = v["event"].as_array().map(Vec::as_slice) { logs.event(kind.as_str().unwrap_or_default(), what) }
            else if v["earlier"].is_array() { logs.earlier(&v["earlier"]) }
            else if v["do"].is_string() {
                let (logs, workers) = (logs.clone(), workers.clone());
                on.spawn(async move { let got = answer(&logs, &workers, &v).await; say(&json!({ "id": v["id"], "got": got })) });
            }
        }
        over.notify_one();
    });
}

async fn answer(logs: &Arc<Logs>, w: &Arc<Workers>, v: &Value) -> Value {
    let child = v["child"].as_str().unwrap_or_default().to_string();
    match v["do"].as_str().unwrap_or_default() {
        "start" => w.start(child).await,
        "stop" => w.stop(&child).await,
        "restart" => w.restart(child).await,
        "sweep" => { let w = w.clone(); let _ = spawn_blocking(move || w.sweep()).await; Value::Null }
        "start_all" => { w.start_all(&v["not"]).await; Value::Null }
        "stop_all" => { w.stop_all().await; Value::Null }
        "socials" => w.socials().await,
        "status" => w.status(),
        "running" => w.running(),
        "planned" => { let w = w.clone(); spawn_blocking(move || w.planned().into_iter().map(|c| c.id).collect()).await.unwrap_or_default() }
        "last" => logs.last(v["n"].as_i64().unwrap_or(100)).into(),
        _ => Value::Null,
    }
}
