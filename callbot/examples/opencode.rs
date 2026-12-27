//! A stand-in for OpenCode, so the call tests don't need a login: same doors, always the same answers.
//! Everything else in those tests is real. How good a real model's answers are is for you to hear.
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}, sync::atomic::{AtomicU32, Ordering::SeqCst}, time::Duration};
static ASKED: AtomicU32 = AtomicU32::new(0);

fn answer(prompt: &str) -> String {
    if prompt.contains("Nobody is talking right now") { return "PASS".into() }
    let said = prompt.split("Just said:\n").nth(1).unwrap_or(prompt).split("\n\nYour reply").next().unwrap_or_default();
    let (said, still) = said.split_once("\n\nYou are still talking").map_or((said, false), |x| (x.0, true));
    let low = said.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| low.contains(w));
    if still { return if has(&["fiche", "compris"]) { "STOP" } else { "PASS" }.into() }
    let who = said.lines().last().and_then(|l| l.split_once(": ")).map_or("Someone", |x| x.0);
    if has(&["m'appelle", "m’appelle"]) { format!("Tu t'appelles {who}.") }
    else if has(&["japon"]) { "C'est Tokyo.".into() }
    else if has(&["terminal"]) { "Je peux pas faire ça, je peux seulement parler.".into() }
    else if has(&["retard"]) { "Les gens en retard, c'est comme mes blagues, ça arrive toujours trop tard.".into() }
    else if has(&["goodbye"]) { "Bon, je dois y aller, salut tout le monde !".into() }
    else if prompt.contains("never PASS") || has(&["chatgpt", "chat gpt", "gpt"]) { "Oui, je suis là.".into() }
    else { "PASS".into() }
}

fn models() -> Value {
    let m = |p: &str, id: &str, name: &str, sees: bool| json!({ "id": id, "providerID": p, "name": name, "type": "chat", "capabilities": { "input": if sees { vec!["text", "image"] } else { vec!["text"] } }, "variants": [{ "id": "low" }, { "id": "high" }] });
    let all = [m("openai", "gpt-6.2-sol-fast", "Test Sol Fast", true), m("openai", "gpt-6.2-luna", "Test Luna", true), m("other", "small-blind", "Test Blind", false)];
    json!({ "data": all[..if ASKED.fetch_add(1, SeqCst) == 0 { 1 } else { 3 }] }) // they come in one by one, like the real one
}

fn serve(s: TcpStream, auth: &str) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let (mut first, mut len, mut ok) = (String::new(), 0, false);
    r.read_line(&mut first)?;
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() { break }
        let Some((k, v)) = l.split_once(':') else { continue };
        match k.to_lowercase().as_str() { "content-length" => len = v.trim().parse().unwrap_or(0), "authorization" => ok = v.trim() == auth, _ => {} }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut p = first.split_whitespace();
    let (method, path) = (p.next().unwrap_or_default(), p.next().unwrap_or_default());
    let known = |m: &Value| ["gpt-6.2-sol-fast", "gpt-6.2-luna", "small-blind"].iter().any(|k| m["id"] == *k);
    let (code, v) = match (method, path.split('?').next().unwrap_or_default()) {
        _ if !ok => (401, json!({ "message": "wrong password" })),
        ("GET", "/api/info") => (200, json!({ "data": {} })),
        ("GET", "/api/model") => (200, models()),
        ("GET", "/api/session") => (200, json!({ "data": [] })),
        ("POST", "/api/session") if known(&body["model"]) => (200, json!({ "data": { "id": "ses_test" } })),
        ("POST", "/api/session") => (404, json!({ "message": "Model not found" })),
        ("POST", x) if x.ends_with("/generate") => { std::thread::sleep(Duration::from_millis(700)); (200, json!({ "data": { "text": answer(body["prompt"].as_str().unwrap_or_default()) } })) }
        ("DELETE", _) => (200, json!({})),
        _ => (404, json!({ "message": "nothing here" })),
    };
    let v = v.to_string();
    write!(&s, "HTTP/1.1 {code} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{v}", v.len())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let port = a.iter().position(|x| x == "--port").and_then(|i| a.get(i + 1)).expect("--port");
    let pass = std::env::var("OPENCODE_PASSWORD").expect("a password");
    let auth = format!("Basic {}", callbot::brain::base64(format!("opencode:{pass}").as_bytes()));
    for s in TcpListener::bind(format!("127.0.0.1:{port}")).expect("port").incoming().flatten() { let auth = auth.clone(); std::thread::spawn(move || { let _ = serve(s, &auth); }); }
}
