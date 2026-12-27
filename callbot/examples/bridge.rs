//! The app without its window, the way LLM-Selfbot starts it: this test is LLM-Selfbot. Args: app folder.
mod help;
use help::*;
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader, Write}, process::{Child, ChildStdin, Command, Stdio}, sync::{Arc, Mutex}, thread::sleep, time::Instant};

struct Bot { child: Mutex<Child>, to: Arc<Mutex<Option<ChildStdin>>>, all: Arc<Mutex<Vec<Value>>> }
impl Bot {
    fn open(home: &std::path::Path, settings: &std::path::Path) -> Self {
        let exe = std::env::current_exe().unwrap().with_file_name("callbot.exe");
        let mut child = Command::new(exe).args(["--bridge", "--test", "--home"]).arg(home).arg("--settings").arg(settings).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let to = Arc::new(Mutex::new(child.stdin.take()));
        let (all, out, t2, t3) = (Arc::new(Mutex::new(vec![])), child.stdout.take().unwrap(), to.clone(), Arc::new(Mutex::new(0u32)));
        let a = all.clone();
        std::thread::spawn(move || for l in BufReader::new(out).lines().map_while(Result::ok) {
            let v: Value = serde_json::from_str(&l).unwrap_or_else(|e| panic!("not JSON: {e} {l}"));
            if v["t"] == "ask" { let (t, n) = (t2.clone(), t3.clone()); let v = v.clone(); std::thread::spawn(move || think(&v, &t, &n)); }
            a.lock().unwrap().push(v);
        });
        Self { child: Mutex::new(child), to, all }
    }
    fn tell(&self, v: Value) { send(&self.to, &v) }
    /// The last line of that kind.
    fn last(&self, t: &str) -> Value { self.all.lock().unwrap().iter().rev().find(|v| v["t"] == t).cloned().unwrap_or(Value::Null) }
    fn count(&self, f: impl Fn(&Value) -> bool) -> usize { self.all.lock().unwrap().iter().filter(|v| f(v)).count() }
    fn find(&self, f: impl Fn(&Value) -> bool) -> Option<Value> { self.all.lock().unwrap().iter().rev().find(|v| f(v)).cloned() }
    fn said(&self) -> usize { self.count(|v| v["kind"] == "said") }
    fn let_it_talk(&self) { until(8, || self.last("state")["talking"] == true); until(20, || self.last("state")["talking"] == false); }
}
fn send(to: &Mutex<Option<ChildStdin>>, v: &Value) { if let Some(i) = to.lock().unwrap().as_mut() { let _ = writeln!(i, "{v}").and_then(|_| i.flush()); } }

/// LLM-Selfbot's model.
fn think(v: &Value, to: &Mutex<Option<ChildStdin>>, n: &Mutex<u32>) {
    *n.lock().unwrap() += 1;
    sleep(ms(400));
    let text = v["text"].as_str().unwrap_or_default();
    let said = text.split("Just said:\n").nth(1).unwrap_or(text).to_lowercase();
    let a = if said.contains("japon") { "C'est Tokyo." } else if said.contains("you just picked up") { "Allô, salut !" } else if said.contains("just joined") { "Salut tout le monde." } else if text.contains("says hi to you") { "Salut." } else { "PASS" };
    send(to, &json!({ "t": "answer", "id": v["id"], "text": a }))
}

fn main() {
    let (home, file) = folders("bridge");
    let (ears, mouth) = devices();
    let cast = Cast::open(&home);
    let t = Instant::now();
    let b = Bot::open(&home, &file);
    check(until(15, || b.last("hello")["t"] == "hello" && b.last("state")["t"] == "state"), "says hello", format!("{} ms", t.elapsed().as_millis()));
    let h = b.last("hello");
    check(h["commands"].as_array().map_or(0, Vec::len) > 15 && h["voices"].as_array().map_or(0, Vec::len) == 17 && h["rules"].as_str().is_some_and(|r| r.len() > 100), "with its commands, voices and rules", "");

    b.tell(json!({ "t": "set", "settings": { "ears": ears, "mouth": mouth, "model": "app:test", "discord": "DiscordPTB", "persona": "", "greeting": "", "look": false, "name": "ChatGPT" } }));
    b.tell(json!({ "t": "about", "text": "You live by the sea and you love trains." }));
    b.tell(json!({ "t": "models", "list": [{ "id": "app:test", "name": "Test", "provider": "LLM-Selfbot", "sees": true }] }));
    check(until(8, || b.last("settings")["settings"]["model"] == "app:test"), "takes settings", "");
    check(until(8, || b.last("models")["list"][0]["id"] == "app:test"), "lists LLM-Selfbot's models", b.last("models"));
    b.tell(json!({ "t": "set", "settings": { "volume": "loud" } }));
    b.tell(json!({ "t": "set", "settings": { "colour": 1 } }));
    check(until(5, || b.count(|v| v["t"] == "error" && v["of"] == "set") == 2), "says no to settings that make no sense", b.last("error"));
    b.tell(json!({ "t": "try_model", "id": "app:test" }));
    check(until(8, || b.last("state")["steps"][0]["ok"] == true), "tries the model", b.last("state")["steps"][0].clone());
    b.tell(json!({ "t": "devices" }));
    check(until(8, || b.last("state")["steps"][1]["ok"] == true), "finds the speakers", b.last("state")["outputs"].clone());

    let mut discord = Fake::open();
    discord.tell("call the bot,Lucas");
    b.tell(json!({ "t": "look", "on": true, "picture": false }));
    b.tell(json!({ "t": "on" }));
    let t = Instant::now();
    check(until(60, || b.last("state")["state"] == "on"), "turns on", format!("{:.1}s {}", t.elapsed().as_secs_f32(), b.last("state")["detail"]));
    check(until(10, || b.said() == 1), "finds its own hello", format!("{:?}", b.find(|v| v["kind"] == "said")));
    b.let_it_talk();
    b.tell(json!({ "t": "people", "list": [["Lucas", "111"], ["the bot", "999"]] }));
    until(10, || b.last("state")["screen"]["people"].as_array().is_some_and(|l| l.iter().any(|p| p == "Lucas")));
    discord.tell("talk Lucas");
    cast.say(2, "ChatGPT, c'est quoi la capitale du Japon, s'il te plaît ?");
    check(until(15, || b.said() == 2), "answers with LLM-Selfbot's model", format!("{:?}", b.find(|v| v["kind"] == "said")));
    discord.tell("talk");
    let heard = b.find(|v| v["kind"] == "heard").unwrap_or_default();
    check(heard["who"] == "Lucas" && heard["account"] == "111", "says who it was, with their account", &heard);
    let q = b.find(|v| v["t"] == "ask" && v["text"].as_str().is_some_and(|t| t.to_lowercase().contains("japon"))).unwrap_or_default();
    check(q["about"].as_str().is_some_and(|a| a.contains("love trains") && a.contains("say so if someone seriously asks")), "sends who it is with the question", &q["about"]);
    check(b.count(|v| v["t"] == "level" && v["call"].as_f64() > Some(0.01)) > 5 && b.count(|v| v["t"] == "ringed" && v["who"][0] == "Lucas") > 0, "sends levels and rings while someone looks", "");
    b.let_it_talk();
    b.tell(json!({ "t": "look", "on": false }));
    sleep(ms(500));
    let n = b.all.lock().unwrap().len();
    sleep(ms(3000));
    let more = b.all.lock().unwrap().len() - n;
    check(more <= 2, "says nothing when nothing happens", format!("{more} lines in 3 s"));

    b.tell(json!({ "t": "cmd", "line": "/volume 20" }));
    b.tell(json!({ "t": "cmd", "line": "/model" }));
    check(until(5, || b.last("settings")["settings"]["volume"] == 20 && b.last("open")["page"] == "model"), "runs slash commands", "");
    b.tell(json!({ "t": "cmd", "line": "/volume 49" }));
    let pic = home.join("nothing.json");
    b.tell(json!({ "t": "bring", "path": pic }));
    check(until(8, || b.last("brought")["ok"] == false), "says why a file can't be used", b.last("brought"));
    b.tell(json!({ "t": "export", "what": "setup" }));
    check(until(5, || b.last("file")["text"].as_str().is_some_and(|t| t.contains("\"callbot\""))), "gives the setup as a file", b.last("file")["name"].clone());

    // someone calls, and LLM-Selfbot decides to take it
    b.tell(json!({ "t": "off" }));
    discord.tell("ring Lucas");
    let n = b.said();
    b.tell(json!({ "t": "on", "hello": false }));
    until(60, || b.last("state")["state"] == "on");
    b.tell(json!({ "t": "pick_up", "who": "Lucas", "minutes": 5 }));
    check(until(12, || discord.was_pressed("Join Call")), "picks up when told", "");
    check(until(12, || b.said() > n) && b.last("state")["on_call"] == "Lucas", "says hello once it's in", format!("{:?} {}", b.find(|v| v["kind"] == "said"), b.said() - n));
    b.let_it_talk();
    b.tell(json!({ "t": "hang_up" }));
    check(until(8, || discord.was_pressed("Disconnect")), "hangs up when told", "");

    *b.to.lock().unwrap() = None; // LLM-Selfbot closed
    let t = Instant::now();
    check(until(8, || matches!(b.child.lock().unwrap().try_wait(), Ok(Some(_)))), "ends with LLM-Selfbot", format!("{} ms", t.elapsed().as_millis()));
    let _ = b.child.lock().unwrap().kill();
    done()
}
