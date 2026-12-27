//! The Ask box in Settings (app/utils/appchat.py, app/web/routes/apptools_routes.py): someone says what they want in words, the
//! model that writes their replies works out which settings that means, and apptools.rs does it, under its limits.
//! Most models take tools the official way, and those get them that way: described in words instead, some say a thing was done
//! without doing it. One that won't take them writes a JSON object a turn, which all of them can.
use crate::{ai::{Ai, For}, apptools::{self, TOOLS}, clock, py, reply::{Answer, Done, No, no}, web::App};
use serde_json::{Map, Value, json};
use std::{sync::{Arc, LazyLock, Mutex, MutexGuard}, time::Duration};
use tokio::{task::spawn_blocking, time::sleep};

const WHO: &str = "Ask box";
/// Turns one question can take, and tools in one turn.
const ROUNDS: usize = 8;
const CALLS: usize = 6;
/// How much of a tool's answer goes back to the model.
const ROOM: usize = 12_000;
/// How long a turn may be, and the second try's when a model spent it all on thinking.
const LENGTH: i64 = 2000;
const LONGER: i64 = 5000;
/// What it is reminded of from before.
const TURNS: usize = 8;
/// A limit that was hit is usually gone after this.
const PAUSE: Duration = Duration::from_secs(2);
/// Questions kept for the page to read back.
const KEEP: usize = 8;
const LONGEST: usize = 2000;
/// One still going after this long is stuck, and holds nobody up.
const STUCK: f64 = 600.0;

/// The questions, oldest first, as the page gets them.
#[derive(Default)]
pub struct Asked(Mutex<Vec<Value>>);
impl Asked {
    fn all(&self) -> MutexGuard<'_, Vec<Value>> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    fn with(&self, id: &str, f: impl FnOnce(&mut Value)) { if let Some(j) = self.all().iter_mut().find(|j| j["id"] == id) { f(j) } }
    pub fn how(&self, id: &str) -> Answer { self.all().iter().find(|j| j["id"] == id).map(|j| j.clone().into()).ok_or(()).or_else(|_| no(404, "That question is gone.")) }
}

/// Starts on what someone typed. The page asks how it is going.
pub fn start(app: &Arc<App>, asked: &Arc<Asked>, ai: &Arc<Ai>, b: &Value) -> Answer {
    let text = py::text_or_empty(&b["text"]).trim().to_string();
    if text.is_empty() { return no(400, "Say what to change.") }
    if text.chars().count() > LONGEST { return no(400, "That is too long.") }
    let id = format!("{:016x}", getrandom::u64().unwrap_or(clock::now().to_bits()))[..12].to_string();
    {
        let mut all = asked.all();
        if all.iter().any(|j| j["done"] == false && clock::now() - j["started"].as_f64().unwrap_or(0.0) < STUCK) { return no(409, "Still working on the last one.") }
        all.push(json!({ "id": id, "started": clock::now(), "done": false, "say": "", "error": "", "steps": [] }));
        let gone = all.len().saturating_sub(KEEP);
        all.drain(..gone);
    }
    let (history, persona) = (b["history"].clone(), py::text_or_empty(&b["persona"]).trim().to_string());
    let one = Box { app: app.clone(), ai: ai.clone(), asked: asked.clone(), id: id.clone(), persona };
    let (asked, job) = (asked.clone(), id.clone());
    tokio::spawn(async move {
        let got = tokio::spawn(async move { one.ask(&text, &history).await }).await;
        asked.with(&job, |j| {
            match got {
                Ok(Ok(say)) => j["say"] = say.into(),
                Ok(Err(why)) => { j["error"] = py::cut(&format!("No model answered. {why}"), 400).into(); j["where"] = "groq/providers".into() }
                Err(_) => j["error"] = "That did not work.".into(),
            }
            j["done"] = true.into();
        });
    });
    Ok(json!({ "id": id }).into())
}

struct Box { app: Arc<App>, ai: Arc<Ai>, asked: Arc<Asked>, id: String, persona: String }
/// A tool the model asked for.
struct Call { id: Value, tool: String, args: Value }
struct Turn { text: String, calls: Vec<Call> }

/// The tools as a model is told of them.
static SPECS: LazyLock<Value> = LazyLock::new(|| TOOLS["tools"].as_array().into_iter().flatten().map(|t| json!({ "type": "function", "function": { "name": t["name"], "description": t["description"], "parameters": t["inputSchema"] } })).collect());

impl Box {
    /// Works through what they asked, and says what to tell them. An error is no model that answers.
    async fn ask(&self, text: &str, history: &Value) -> Result<String, String> {
        let name = if self.persona.is_empty() { String::new() } else { let (p, id) = (self.app.paths.clone(), self.persona.clone()); spawn_blocking(move || apptools::name_of(&p, &id)).await.unwrap_or_default() };
        let turns: Vec<(&str, &str)> = history.as_array().into_iter().flatten().filter_map(|t| Some((t["role"].as_str().filter(|r| matches!(*r, "user" | "assistant"))?, py::cut(t["text"].as_str()?, 2000)))).collect();
        let turns = &turns[turns.len().saturating_sub(TURNS)..];
        let start = |native: bool| {
            let told = &TOOLS["ask"];
            let mut system = told[if native { "native" } else { "written" }].as_str().unwrap_or("").to_string();
            if !name.is_empty() { system += &told["persona"].as_str().unwrap_or("").replace("{NAME}", &name) }
            let mut all = vec![json!({ "role": "system", "content": system })];
            all.extend(turns.iter().map(|(who, said)| json!({ "role": who, "content": if native || *who == "user" { said.to_string() } else { py::line(&json!({ "say": said })) } })));
            all.push(json!({ "role": "user", "content": text }));
            all
        };
        let mut native = true;
        let (mut messages, mut rounds, mut again, mut nudged, mut ran) = (start(true), 0, false, false, false);
        while rounds < ROUNDS {
            let turn = match self.turn(&messages, native).await {
                Ok(t) => t,
                Err(_) if !again => { again = true; sleep(PAUSE).await; continue }
                // Nothing is done yet: this one may just not take tools.
                Err(_) if native && !ran => { (native, again, messages) = (false, false, start(false)); continue }
                Err(why) => return Err(why),
            };
            rounds += 1;
            again = false;
            let Turn { text: said, mut calls } = turn;
            let mut written = false;
            if calls.is_empty() {
                match parse(&said) {
                    Some(Said::Say(say)) => return Ok(py::cut(&say, 1500).into()),
                    Some(Said::Do(all)) => { calls = all; written = true }
                    None if !said.is_empty() => return Ok(py::cut(&said, 1500).into()),
                    None if native && !ran => { (native, messages) = (false, start(false)); continue }
                    None if !nudged => { nudged = true; messages.push(json!({ "role": "user", "content": TOOLS["ask"]["nudge"] })); continue }
                    None => return Err("The model gave no answer.".into()),
                }
            }
            ran = true;
            let mut answers = Vec::new();
            for (i, c) in calls.iter().enumerate() { answers.push(if i < CALLS { self.run(c).await } else { r#"{"error": "Too many at once. Send that one again."}"#.into() }) }
            if written {
                let shown: Vec<_> = calls.iter().zip(answers).map(|(c, a)| json!({ "tool": c.tool, "answer": a })).collect();
                messages.push(json!({ "role": "assistant", "content": said }));
                messages.push(json!({ "role": "user", "content": format!("Results:\n{}", py::line(&shown.into())) }));
            } else {
                messages.push(json!({ "role": "assistant", "content": said, "tool_calls": calls.iter().map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.tool, "arguments": py::line(&c.args) } })).collect::<Vec<_>>() }));
                messages.extend(calls.iter().zip(answers).map(|(c, a)| json!({ "role": "tool", "tool_call_id": c.id, "content": a })));
            }
        }
        Ok(py::text(&TOOLS["ask"]["too_long"]))
    }

    /// One turn, from the model that writes the replies or the next in line.
    async fn turn(&self, messages: &[Value], native: bool) -> Result<Turn, String> {
        let first = self.ai.known("").await.map_err(|e| e.to_string())?.replies().into_iter().next();
        let mut extra = Map::from_iter([("temperature".to_string(), json!(0.2))]);
        if native { extra.extend([("tools".to_string(), SPECS.clone()), ("tool_choice".to_string(), "auto".into())]) }
        // Someone is waiting: a limit hands over to the next key or model.
        let f = For { job: "small", persona: "", account: "system", chat: "", hurry: true, first: first.as_ref() };
        let ask = async |most| self.ai.chat(&f, messages, Some(most), extra.clone()).await.map_err(|e| e.to_string());
        let wants = |m: &Value| m["tool_calls"].as_array().is_some_and(|c| !c.is_empty());
        let mut got = ask(LENGTH).await?;
        if got.cut && !wants(&got.message) { got = ask(LONGER).await? }
        let calls = got.message["tool_calls"].as_array().into_iter().flatten().map(|c| {
            let f = &c["function"];
            let args = match &f["arguments"] { Value::String(t) => serde_json::from_str(t).unwrap_or_default(), v => v.clone() };
            Call { id: c["id"].clone(), tool: py::text_or_empty(&f["name"]), args: if args.is_object() { args } else { json!({}) } }
        }).collect();
        Ok(Turn { text: got.text.trim().into(), calls })
    }

    async fn run(&self, c: &Call) -> String {
        let (p, tool, args, on) = (self.app.paths.clone(), c.tool.clone(), c.args.clone(), self.persona.clone());
        let got = spawn_blocking(move || apptools::call(&p, &tool, &args, WHO, &on)).await.unwrap_or_else(|_| Err("That did not work.".into()));
        let (step, answer) = match got {
            Ok(Done(out, tell)) => {
                if let Some(what) = tell { self.app.backend.changed(&what).await }
                (step(&c.tool, &c.args, &out), py::cut(&py::line(&out), ROOM).to_string())
            }
            Err(why) => { let said = py::line(&json!({ "error": why })); (json!({ "kind": "blocked", "text": why }), said) }
        };
        self.asked.with(&self.id, |j| if let Some(s) = j["steps"].as_array_mut() { s.push(step) });
        answer
    }
}

/// A line for the person, for a tool that ran.
fn step(tool: &str, args: &Value, out: &Value) -> Value {
    let or = |v: &Value, w: &str| if py::truthy(v) { py::text(v) } else { w.into() };
    if out["changed"] == true {
        return json!({ "kind": "change", "text": or(&out["label"], tool), "change": { "id": out["change_id"], "label": out["label"], "for": out["for"], "from": out["from"], "to": out["to"] }, "restart": out["needs_restart"] == true });
    }
    let text = match tool {
        _ if out["undone"] == true => format!("Undid: {}", py::text(&out["label"])),
        "search_settings" => format!("Looked up: {}", py::cut(&py::text_or_empty(&args["query"]), 60)),
        "get_setting" => format!("Read: {}", or(&out["label"], &py::text(&args["key"]))),
        "list_personas" | "read_persona" => "Read the personas".into(),
        "recent_changes" => "Read the recent changes".into(),
        _ => or(&out["note"], tool),
    };
    json!({ "kind": "look", "text": text })
}

enum Said { Do(Vec<Call>), Say(String) }

/// The one object a turn is, from what a model really writes: fenced, with words around it, or one bare call. None when there
/// is no object in it, which from a model means it just answered.
fn parse(text: &str) -> Option<Said> {
    let (from, to) = (text.find('{')?, text.rfind('}')?);
    let Value::Object(mut data) = serde_json::from_str(text.get(from..=to)?).ok()? else { return None };
    if data.contains_key("tool") || data.contains_key("name") { data = Map::from_iter([("do".to_string(), Value::Array(vec![data.into()]))]) }
    let calls = match data.remove("do") { Some(v @ Value::Object(_)) => vec![v], Some(Value::Array(a)) => a, _ => Vec::new() };
    if calls.is_empty() { return data["say"].as_str().map(|s| Said::Say(s.into())).filter(|_| data.contains_key("say")) }
    let tidy: Vec<Call> = calls.iter().filter_map(|c| {
        let tool = [&c["tool"], &c["name"]].into_iter().find(|v| py::truthy(v))?;
        let args = [&c["args"], &c["arguments"]].into_iter().find(|v| v.is_object()).cloned().unwrap_or(json!({}));
        Some(Call { id: Value::Null, tool: py::text(tool), args })
    }).collect();
    (!tidy.is_empty()).then_some(Said::Do(tidy))
}

/// One tool for the program an AI app starts. A refusal is an answer, for the AI to read.
pub fn call(app: &App, b: &Value) -> Answer {
    Ok(match apptools::call(&app.paths, &py::text_or_empty(&b["tool"]), &b["args"], &py::text_or_empty(&b["who"]), "") {
        Ok(Done(out, tell)) => Done(json!({ "ok": true, "result": out }), tell),
        Err(why) => json!({ "ok": false, "error": why }).into(),
    })
}

pub fn undo(app: &App, b: &Value) -> Answer {
    apptools::call(&app.paths, "undo_change", &json!({ "id": py::text_or_empty(&b["id"]) }), "You", "").map_err(|why| No(axum::http::StatusCode::BAD_REQUEST, why.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn said(t: &str) -> String {
        match parse(t) { None => "-".into(), Some(Said::Say(s)) => format!("say {s}"), Some(Said::Do(c)) => c.iter().map(|c| format!("{} {}", c.tool, py::line(&c.args))).collect::<Vec<_>>().join("; ") }
    }
    #[test]
    fn what_a_model_writes() {
        for (t, is) in [("Hello!", "-"), ("```json\n{\"say\":\"done {x}\"}\n```", "say done {x}"), (r#"{"do":[{"tool":"a","args":{"q":1}},{"name":"b","arguments":{"z":2}},5,{}]}"#, r#"a {"q": 1}; b {"z": 2}"#),
                         (r#"Sure: {"tool":"a"} ok"#, "a {}"), (r#"{"do":{"tool":"a","args":"x"}}"#, "a {}"), (r#"{"do":[],"say":"hi"}"#, "say hi"), (r#"{"do":[5],"say":"hi"}"#, "-"), ("{broken}", "-"), ("} {", "-"), (r#"{"say":5}"#, "-"), ("[1]", "-")] {
            assert_eq!(said(t), is, "{t}");
        }
    }
}
