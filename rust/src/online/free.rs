//! Its free time (app/utils/web/freetime.py): a few times a day it browses for a while, like a person on their phone, and keeps
//! what it saw to bring up later. Every persona with an account running does, spread over the hours it is awake, one at a time.
//! "Browse now" on the Persona page starts one right away, and the page watches it.
use super::{Online, agent, browser::Tab, journal, set};
use crate::{accounts, ai::For, clock, config::{self, get}, dice::Dice, hours, personas, py, workers::Workers};
use chrono::{Local, TimeZone, Timelike};
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashMap}, sync::{Arc, Mutex, MutexGuard}, time::Duration};
use tokio::{task::spawn_blocking, time::sleep};

/// About how long it is awake: its times are spread over that.
const AWAKE: f64 = 16.0 * 3600.0;

#[derive(Default)]
struct Now { busy: bool, persona: String, name: String, step: String, steps: Vec<String>, url: String, since: f64, shot: String, shot_at: f64, last: Value, asked: f64 }

/// When each is next due, how often it was today, and the one that is browsing.
#[derive(Default)]
pub struct Free { next: Mutex<HashMap<String, f64>>, times: Mutex<HashMap<String, (String, i64)>>, now: Mutex<Now> }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn day() -> String { Local.timestamp_opt(clock::secs() as i64, 0).single().map_or(String::new(), |t| t.format("%Y-%m-%d").to_string()) }

/// Not its night: bot.night_invisible's hours, whether or not it is shown as offline in them.
pub fn awake(cfg: &Value) -> bool {
    let night = get(cfg, "bot.night_invisible").unwrap_or(&Value::Null);
    let given = |k: &str, usual: &str| Some(py::text_or_empty(&night[k])).filter(|t| !t.is_empty()).unwrap_or(usual.into());
    let (from, to) = given("hours", "2-8").split_once('-').and_then(|(a, b)| Some((a.trim().parse::<i64>().ok()?.rem_euclid(24), b.trim().parse::<i64>().ok()?.rem_euclid(24)))).unwrap_or((2, 8));
    let h = hours::there(&given("timezone", "Europe/Paris"), clock::secs() as i64).hour() as i64;
    !(if from <= to { (from..to).contains(&h) } else { h >= from || h < to })
}

impl Free {
    pub fn next_at(&self, persona: &str) -> Option<f64> { lock(&self.next).get(persona).copied() }
    pub fn busy(&self) -> bool { lock(&self.now).busy }

    /// The one that is browsing, for the page: a picture of what it looks at is only taken while somebody asks for this.
    pub fn now(&self) -> Value {
        let mut n = lock(&self.now);
        n.asked = clock::now();
        json!({ "busy": n.busy, "persona": n.persona, "name": n.name, "step": n.step, "steps": n.steps, "url": n.url, "since": n.since,
            "shot": if n.busy && !n.shot.is_empty() { format!("data:image/jpeg;base64,{}", n.shot) } else { String::new() }, "shot_at": n.shot_at, "last": n.last })
    }
}

/// It browses for as long as this lasts.
struct Busy<'a>(&'a Free);
impl Drop for Busy<'_> { fn drop(&mut self) { let mut n = lock(&self.0.now); n.busy = false; n.step.clear(); n.shot.clear() } }

impl Online {
    /// Once a minute, whoever is due browses.
    pub async fn free_time(self: Arc<Self>, w: Arc<Workers>) {
        sleep(Duration::from_secs(120)).await; // the accounts settle first
        loop { self.due(&w).await; sleep(Duration::from_secs(60)).await }
    }

    /// The personas with an account running: one that runs nowhere isn't on its phone either.
    fn there(&self, w: &Workers) -> Vec<String> {
        let (p, all) = (&self.ai.paths, w.running());
        let (on, whose) = (config::socials_on(p), personas::assigned(p));
        all.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|id| accounts::account(id).is_some_and(|(pl, _)| on.contains(&pl.id)))
            .map(|id| whose.get(id).cloned().unwrap_or(personas::DEFAULT.into())).collect::<BTreeSet<_>>().into_iter().collect()
    }

    async fn due(self: &Arc<Self>, w: &Arc<Workers>) {
        if self.free.busy() { return }
        let (me, workers) = (self.clone(), w.clone());
        let all = spawn_blocking(move || me.there(&workers).into_iter().filter_map(|id| { let cfg = config::scoped(&me.ai.paths, &id).ok()?.1; Some((set(&cfg), awake(&cfg), id)) }).collect::<Vec<_>>()).await.unwrap_or_default();
        let (now, today, mut dice) = (clock::now(), day(), Dice::default());
        for (s, awake, id) in all {
            if !s.free_time || s.a_day == 0 { lock(&self.free.next).remove(&id); continue }
            let Some(next) = self.free.next_at(&id) else {
                // The first comes a little after the app opens, not the moment it does.
                lock(&self.free.next).insert(id, now + dice.between(600.0, 2400.0));
                continue
            };
            if now < next { continue }
            let times = lock(&self.free.times).get(&id).filter(|(d, _)| *d == today).map_or(0, |(_, n)| *n);
            if !awake || times >= s.a_day { lock(&self.free.next).insert(id, now + dice.between(1500.0, 3000.0)); continue }
            let _ = self.browse(&id).await;
            lock(&self.free.times).insert(id.clone(), (today, times + 1));
            lock(&self.free.next).insert(id, clock::now() + AWAKE / s.a_day as f64 * dice.between(0.6, 1.4));
            return // whoever is due next waits a minute
        }
    }

    /// A while of it for this persona, now. What it kept, or why not.
    pub async fn browse(&self, persona: &str) -> Result<Vec<(agent::Source, String)>, String> {
        let p = &self.ai.paths;
        let (name, _) = personas::named(p, persona);
        let name = if name.is_empty() { persona.to_string() } else { name };
        {
            let mut n = lock(&self.free.now);
            if n.busy { return Err("it is already browsing".into()) }
            *n = Now { busy: true, persona: persona.into(), name: name.clone(), step: "Picking something to look at".into(), since: clock::now(), last: n.last.take(), asked: n.asked, ..Now::default() };
        }
        let _busy = Busy(&self.free);
        let f = For { job: "web", persona, account: "web", chat: "", hurry: false, first: None, turn: 0 };
        let say = |t: &str| self.ai.logs().add("web", t, None);
        say(&format!("{name} is browsing in its free time"));
        let (id, paths) = (persona.to_string(), p.clone());
        let got = spawn_blocking(move || (config::scoped(&paths, &id).map(|(_, c)| set(&c)), personas::text(&paths, &id), journal::all(&paths, &id))).await;
        let Ok((Ok(s), text, seen)) = got else { return Err("its settings could not be read".into()) };
        let lately: Vec<String> = seen.iter().take(8).map(|e| format!("{} ({})", py::text(&e["title"]), py::text(&e["site"]))).collect();
        let step = |t: &str| {
            { let mut n = lock(&self.free.now); n.step = t.into(); n.steps.push(t.into()); if n.steps.len() > 12 { n.steps.remove(0); } }
            say(&format!("{name}: {t}"));
        };
        let tab = self.browser.tab().await;
        let found = {
            let look = self.wander(&f, &s.with, agent::Who { name: &name, text: &text, lately: &lately }, tab.as_ref(), &step);
            match &tab { Some(t) => tokio::select! { got = look => got, _ = self.watch(t) => unreachable!() }, None => look.await }
        };
        if let Some(t) = tab { t.close().await }
        if found.saw.is_empty() { say(&format!("{name} browsed for {:.0}s and kept nothing", found.took.as_secs_f64())) } else {
            let (paths, id, saw) = (p.clone(), persona.to_string(), found.saw.clone());
            if let Ok(Err(e)) = spawn_blocking(move || journal::add(&paths, &id, &saw)).await { let why = py::os_error(&e); say(&format!("{name}'s browsing stopped: {why}")); return Err(why) }
            for (s, note) in &found.saw { say(&format!("{name} saw {} ({}): {}", s.title, s.site, py::cut(note, 120))) }
        }
        let saw: Value = found.saw.iter().map(|(s, note)| json!({ "title": s.title, "url": s.url, "site": s.site, "note": note })).collect();
        lock(&self.free.now).last = json!({ "persona": persona, "at": clock::now(), "saw": saw, "seconds": found.took.as_secs_f64() });
        Ok(found.saw)
    }

    /// Pictures of the page it is on, for as long as somebody is watching.
    async fn watch(&self, tab: &Tab) {
        loop {
            if clock::now() - lock(&self.free.now).asked < 10.0 && let Some(shot) = tab.shot().await { let mut n = lock(&self.free.now); (n.shot, n.shot_at, n.url) = (shot, clock::now(), tab.url()) }
            sleep(Duration::from_millis(2500)).await;
        }
    }
}
