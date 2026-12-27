//! Without a window, for LLM-Selfbot: it starts this program, writes to it and reads from it, one JSON object per line.
//! Nothing else on the PC can talk to it, and it ends when LLM-Selfbot does.
//!
//! To it, by `t`:
//!   on {hello}, off, cmd {line}            turn it on or off, run a slash command
//!   set {settings}                         change some settings, the rest stay
//!   about {text}, models {list}            who it is and who's there, and the models LLM-Selfbot asks itself
//!   answer {id, text or error}             to a question from here
//!   people {list: [[name, account]]}       who's in the call, by Discord account
//!   person {id, nick}, forget {id}         forget without an id forgets everyone
//!   pick_up {who, minutes}, hang_up
//!   look {on, picture}                     someone has the page open, so send levels, and what it sees
//!   try_model {id}, load_models {opencode}, devices
//!   preview {voice, settings}, get_voice {file}, drop_voice {id}, bring {path}, put_back, export {what, id}
//!
//! From it: hello, state, settings, people, models, event, level, ringed, picture, ask, never_mind, open, file, brought, error.
use crate::{acting::FX, brain::{Ask, Model, RULES, base64}, commands, credits, engine::{Engine, Event, Fix, Kind, Tab, Trial}, own::{self, Act}, people::Person, screen::Picture, settings::{DISCORDS, Settings, VOICES}};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::{BufRead, Write}, path::Path, sync::{Arc, atomic::{AtomicBool, AtomicU8, Ordering::SeqCst}, mpsc::{RecvTimeoutError, Sender, channel}}, time::{Duration, Instant}};

enum Out { Line(Value), Changed }
const OFTEN: Duration = Duration::from_millis(80); // the page never needs more than this many updates

/// Runs until LLM-Selfbot closes its side.
pub fn run(e: Arc<Engine>) {
    let (tx, rx) = channel::<Out>();
    let looking = Arc::new(AtomicU8::new(0)); // 1: levels, 2: and pictures
    let told = Arc::new(AtomicBool::new(false));
    let (t, to) = (told.clone(), tx.clone());
    e.on_change(move || if !t.swap(true, SeqCst) { let _ = to.send(Out::Changed); });
    let to = tx.clone();
    e.brain.ask_through(Box::new(move |a| { let _ = to.send(Out::Line(match a {
        Ask::Question(id, q) => json!({ "t": "ask", "id": id, "model": q.model, "about": q.about, "text": q.text, "picture": q.picture.as_ref().map(|p| base64(p)) }),
        Ask::NeverMind(id) => json!({ "t": "never_mind", "id": id }),
    })); }));
    let _ = tx.send(Out::Line(hello()));
    let _ = tx.send(Out::Changed);

    let (me, seen) = (e.clone(), looking.clone());
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        let mut say = |v: &Value| { if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() { std::process::exit(0) } };
        let (mut last, mut waiting, mut sent, mut quiet) = (Sent::default(), false, Instant::now(), true);
        loop {
            let look = seen.load(SeqCst);
            let wait = if waiting { OFTEN.saturating_sub(sent.elapsed()) } else if look > 0 { Duration::from_millis(100) } else { Duration::MAX };
            match if wait == Duration::MAX { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(wait) } {
                Ok(Out::Line(v)) => say(&v),
                Ok(Out::Changed) => { told.store(false, SeqCst); waiting = true }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if waiting && sent.elapsed() >= OFTEN { (waiting, sent) = (false, Instant::now()); for v in last.news(&me, look) { say(&v) } }
            if look > 0 {
                if look > 1 { me.peek() }
                let (call, bot) = me.levels();
                let none = call < 0.0005 && bot < 0.0005;
                if !(none && quiet) { say(&json!({ "t": "level", "call": call, "bot": bot })) }
                quiet = none;
                let ringed = me.talking_now(); // whose green ring is lit
                if ringed != last.ringed { say(&json!({ "t": "ringed", "who": ringed })); last.ringed = ringed }
            }
        }
    });

    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if let Err(why) = take(&e, &v, &tx, &looking) { let _ = tx.send(Out::Line(json!({ "t": "error", "of": v["t"], "text": why }))); }
    }
    e.stop();
}

/// What the page needs to know once.
fn hello() -> Value {
    json!({ "t": "hello", "version": env!("CARGO_PKG_VERSION"), "rules": RULES,
        "commands": commands::LIST.iter().map(|(name, arg, about)| json!({ "name": name, "arg": arg, "about": about })).collect::<Vec<_>>(),
        "talk": commands::TALK, "discords": DISCORDS, "effects": FX.iter().map(|f| json!([f.0, f.1])).collect::<Vec<_>>(),
        "acts": Settings::default().every_act(),
        "credits": credits::CREDITS.iter().map(|c| json!([c.name, c.does, c.by, c.licence, c.url])).collect::<Vec<_>>(),
        "voices": VOICES.iter().map(|v| json!({ "id": v.id, "file": v.file, "name": v.name, "lang": v.lang, "about": v.about, "speaker": v.speaker })).collect::<Vec<_>>() })
}

/// What was sent last, so only what's new goes out.
#[derive(Default)]
struct Sent { event: u64, state: Value, settings: Option<Settings>, people: Value, models: Option<Result<Vec<Model>, String>>, picture: Option<Arc<Picture>>, ringed: Vec<String> }

impl Sent {
    fn news(&mut self, e: &Arc<Engine>, look: u8) -> Vec<Value> {
        let mut out = vec![];
        let settings = e.settings();
        let fresh: Vec<Event> = { let s = e.shared(); let from = s.events.iter().rposition(|x| x.id <= self.event).map_or(0, |i| i + 1); s.events.range(from..).cloned().collect() };
        let people = e.people().list.clone();
        for x in fresh { self.event = x.id; out.push(event(&x, &people)) }
        let p = json!({ "t": "people", "list": people.iter().map(person).collect::<Vec<_>>() });
        if p != self.people { self.people = p.clone(); out.push(p) }
        let state = state(e, &settings);
        if state != self.state { self.state = state.clone(); out.push(state) }
        if self.settings.as_ref() != Some(&settings) { out.push(json!({ "t": "settings", "settings": settings, "voices": settings.every_voice().iter().skip(VOICES.len()).map(|v| json!({ "id": v.id, "file": v.file, "name": v.name, "lang": v.lang, "about": v.about })).collect::<Vec<_>>() })); self.settings = Some(settings) }
        let models = e.shared().models.clone();
        if models != self.models {
            out.push(match &models { Some(Ok(l)) => json!({ "t": "models", "opencode": *e.brain.why_not.lock().unwrap_or_else(|e| e.into_inner()), "list": l.iter().filter(|m| m.chat).map(|m| json!({ "id": m.id, "name": m.name, "provider": m.provider, "sees": m.sees, "efforts": m.efforts })).collect::<Vec<_>>() }), Some(Err(w)) => json!({ "t": "models", "error": w }), None => json!({ "t": "models" }) });
            self.models = models;
        }
        let shot = e.shared().preview.clone();
        let same = match (&shot, &self.picture) { (Some(a), Some(b)) => Arc::ptr_eq(a, b), (None, None) => true, _ => false };
        if look > 1 && !same { out.push(match &shot { Some(p) => json!({ "t": "picture", "who": p.who, "jpeg": base64(&p.jpeg) }), None => json!({ "t": "picture" }) }); self.picture = shot }
        out
    }
}

fn person(p: &Person) -> Value { json!({ "id": p.id, "name": p.name(), "discord": p.discord, "nick": p.nick, "account": p.account, "heard": p.heard, "known": p.known() }) }
fn page(t: Tab) -> String { format!("{t:?}").to_lowercase() }

fn event(x: &Event, people: &[Person]) -> Value {
    let mut v = json!({ "t": "event", "id": x.id, "time": x.time, "text": x.text });
    match &x.kind {
        Kind::Heard { who } => { v["kind"] = json!("heard"); v["who"] = json!(who); if let Some(p) = people.iter().find(|p| !who.is_empty() && p.name() == *who) { (v["person"], v["account"]) = (json!(p.id), json!(p.account)) } }
        Kind::Said { by_you, secs, saw } => (v["kind"], v["by_you"], v["secs"], v["saw"]) = (json!("said"), json!(by_you), json!(secs), json!(saw)),
        Kind::Asked => v["kind"] = json!("asked"),
        Kind::Quiet => v["kind"] = json!("quiet"),
        Kind::Note { go } => (v["kind"], v["go"]) = (json!("note"), json!(go.map(page))),
    }
    v
}

fn state(e: &Arc<Engine>, set: &Settings) -> Value {
    let steps: Vec<Value> = e.steps().into_iter().map(|s| json!({ "name": s.name, "ok": s.ok, "help": s.help, "fix": match s.fix { Fix::None => Value::Null, Fix::Open(t) => json!(page(t)), Fix::TryModel => json!("try_model"), Fix::TurnOn => json!("on"), Fix::TestLine => json!("test_line") } })).collect();
    let have: BTreeSet<String> = set.every_voice().iter().map(|v| v.file.to_string()).collect::<BTreeSet<_>>().into_iter().filter(|f| e.has_voice(f)).collect();
    let s = e.shared();
    json!({ "t": "state", "state": format!("{:?}", s.state).to_lowercase(), "detail": s.detail, "muted": s.muted, "thinking": s.thinking, "talking": s.talking, "saying": s.saying,
        "on_for": if s.state == crate::engine::State::On { json!(s.on_since.elapsed().as_secs() / 60) } else { Value::Null }, "steps": steps, "ready": set.ready,
        "outputs": s.outputs, "rang": s.rang, "on_call": s.on_call,
        "screen": { "open": s.screen.open, "minimised": s.screen.minimised, "in_call": s.screen.in_call, "streams": s.screen.streams.iter().map(|x| json!({ "who": x.who, "watched": x.watched })).collect::<Vec<_>>(), "people": s.screen.people.iter().map(|p| &p.who).collect::<Vec<_>>() },
        "have": have, "downloads": s.downloads.iter().map(|(f, d)| (f.clone(), match d { Ok(p) => json!(p), Err(w) => json!(w) })).collect::<serde_json::Map<_, _>>(),
        "trials": s.trials.iter().map(|(m, t)| (m.clone(), match t { Trial::Trying(_) => json!(true), Trial::Failed(w) => json!(w) })).collect::<serde_json::Map<_, _>>(),
        "reloading": s.reloading, "reloaded": s.reloaded, "bringing": s.bringing, "can_put_back": s.before.is_some() })
}

/// One line from LLM-Selfbot.
fn take(e: &Arc<Engine>, v: &Value, tx: &Sender<Out>, looking: &AtomicU8) -> Result<(), String> {
    let text = |k: &str| v[k].as_str().unwrap_or_default();
    let yes = |k: &str| v[k].as_bool().unwrap_or(false);
    let say = |v: Value| { let _ = tx.send(Out::Line(v)); };
    match text("t") {
        "on" => e.start_for(v["hello"].as_bool().unwrap_or(true)),
        "off" => e.stop(),
        "cmd" => if let Some(t) = e.command(text("line")) { say(json!({ "t": "open", "page": page(t) })) },
        "set" => { let mut bad = None; e.update(|s| match changed(s, &v["settings"]) { Ok(new) => *s = new, Err(w) => bad = Some(w) }); if let Some(w) = bad { return Err(w) } }
        "about" => e.about(text("text").into()),
        "models" => {
            let list = v["list"].as_array().into_iter().flatten().filter_map(|m| Some(Model { id: m["id"].as_str()?.into(), provider: m["provider"].as_str().unwrap_or("LLM-Selfbot").into(), name: m["name"].as_str()?.into(), chat: true, sees: m["sees"] == true, efforts: vec![] })).collect();
            e.brain.their_models(list);
            let e = e.clone(); // one that's still going has the old list
            std::thread::spawn(move || { for _ in 0..600 { if !e.shared().reloading { break } std::thread::sleep(Duration::from_millis(100)) } e.load_models(false) });
        }
        "load_models" => { e.brain.opencode.store(yes("opencode"), SeqCst); e.load_models(true) }
        "try_model" => e.try_model(text("id").into()),
        "answer" => e.brain.answered(v["id"].as_u64().unwrap_or(0), match v["error"].as_str() { Some(w) => Err(w.into()), None => Ok(text("text").into()) }),
        "people" => e.people().link(v["list"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.into(), p[1].as_str()?.into()))).collect()),
        "person" => e.people().rename(v["id"].as_u64().ok_or("who?")?, text("nick")),
        "forget" => e.people().forget(v["id"].as_u64()),
        "pick_up" => e.pick_up(text("who"), v["minutes"].as_u64().unwrap_or(10) as u32),
        "hang_up" => e.hang_up(),
        "look" => looking.store(yes("on") as u8 + (yes("on") && yes("picture")) as u8, SeqCst),
        "devices" => e.find_devices(),
        "preview" => { let s = changed(&e.settings(), &v["settings"])?; e.preview(s, text("voice")) }
        "get_voice" => e.get_voice(text("file")),
        "drop_voice" => e.forget_voice(text("id")),
        "put_back" => e.put_back(),
        "bring" => {
            let (e, tx, path) = (e.clone(), tx.clone(), text("path").to_string());
            std::thread::spawn(move || {
                let done = e.bring(Path::new(&path));
                let _ = tx.send(Out::Line(json!({ "t": "brought", "path": path, "ok": done.is_ok(), "text": done.unwrap_or_else(|w| w) })));
            });
        }
        "export" => {
            let s = e.settings();
            let (name, made) = match text("what") {
                "setup" => (format!("{} setup", s.name), e.setup_file()),
                "voice" => { let v = s.voice_of(text("id")); (format!("{} voice", v.name), e.voice_file(&v.id)?) }
                "act" => { let a: Act = s.every_act().into_iter().find(|a| a.name == text("id")).ok_or("that one is gone")?; (a.name.clone(), own::pack_act(&a)) }
                w => return Err(format!("there's nothing called {w} to save")),
            };
            say(json!({ "t": "file", "name": format!("{name}.json"), "text": made }))
        }
        w => return Err(format!("“{w}” means nothing here")),
    }
    e.poke();
    Ok(())
}

/// The settings with some of them changed. What this app learned by itself can't be overwritten.
fn changed(s: &Settings, new: &Value) -> Result<Settings, String> {
    let mut v = serde_json::to_value(s).map_err(|e| e.to_string())?;
    for (k, x) in new.as_object().into_iter().flatten().filter(|(k, _)| !["version", "latency"].contains(&k.as_str())) {
        if v.get(k).is_none() { return Err(format!("there's no setting called {k}")) }
        v[k] = x.clone();
    }
    serde_json::from_value(v).map_err(|e| format!("that setting can't be that: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_only_what_it_is_told() {
        let s = Settings::default();
        let new = changed(&s, &json!({ "volume": 20, "latency": { "x": 1.0 } })).unwrap();
        assert_eq!(new, Settings { volume: 20, ..s.clone() });
        assert!(changed(&s, &json!({ "volume": "loud" })).is_err() && changed(&s, &json!({ "colour": 1 })).is_err());
    }
}
