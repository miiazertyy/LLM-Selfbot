//! A word to someone who was left without an answer for days (bot.nudge).
use super::Bridge;
use crate::{ai::For, clock, config::get, db, engine, gallery::lock, memory, personas, py};
use chrono::Timelike;
use serde_json::{Value, json};
use std::sync::Arc;

impl Bridge {
    /// They wrote and may never be answered.
    pub(super) fn waits(&self, chat: &str, said: &str) {
        if !get(&self.cfg_now().1, "bot.nudge.enabled").is_some_and(py::truthy) { return }
        let one = json!({ "content": py::cut(said, 1000), "received_at": clock::now(), "nudged": false });
        self.change("unanswered", json!({}), |all| { all[chat] = one; Some(()) });
    }
    pub(super) fn no_longer_waits(&self, chat: &str) {
        if self.file("unanswered").exists() { self.change("unanswered", json!({}), |all| all.as_object_mut()?.shift_remove(chat).map(|_| ())); }
    }

    pub(super) async fn nudges(self: Arc<Self>) {
        self.rest(self.between(300.0, 600.0)).await;
        loop {
            let (persona, cfg) = self.cfg().await;
            let set = get(&cfg, "bot.nudge").unwrap_or(&Value::Null);
            let n = |key: &str, or: f64| py::float(&set[key]).unwrap_or(or);
            let on = py::truthy(&set["enabled"]);
            if on {
                let (from, to) = (py::int(&set["send_during_hours"][0]).unwrap_or(10), py::int(&set["send_during_hours"][1]).unwrap_or(22));
                let hour = i64::from(clock::local(clock::now() as i64).hour());
                if if from <= to { (from..to).contains(&hour) } else { hour >= from || hour < to } { self.nudge(&persona, &cfg, n("threshold_days", 2.0) * 86400.0).await }
            }
            self.rest(if on { n("check_interval_hours", 6.0).max(0.25) * 3600.0 } else { 3600.0 }).await;
        }
    }

    async fn nudge(self: &Arc<Self>, persona: &str, cfg: &Value, after: f64) {
        let Value::Object(all) = self.aside(|b| b.read("unanswered")).await else { return };
        for (chat, one) in all {
            let since = clock::now() - py::float(&one["received_at"]).unwrap_or_else(clock::now);
            if !one.is_object() || py::truthy(&one["nudged"]) || since < after { continue }
            let (with, who) = (chat.clone(), persona.to_string());
            let (name, answered, facts, text) = self.aside(move |b| {
                let answered = b.chat(&with).last(1).last().is_some_and(|m| m["mine"] == true);
                if answered { b.no_longer_waits(&with) }
                (Some(b.name(&with)).filter(|n| !n.is_empty()).unwrap_or(with.clone()), answered, memory::all(&db::open(&b.paths), &who, &with), personas::text(&b.paths, &who))
            }).await;
            if answered { self.say(&format!("Nudge skipped for {name}: the conversation was already answered")); continue }
            let not = { let n = lock(&self.now); n.paused || n.ignored.contains(&chat) || n.quiet.contains(&chat) };
            if not { continue }

            let (mut how, days) = (text, since / 86400.0);
            if let Some(tone) = facts.get(memory::TONE).filter(|t| py::truthy(t)) { how += &format!("\n\n[PERSONA OVERRIDE FOR THIS USER: {}]", py::text(tone)) }
            if get(cfg, "bot.mood.enabled").is_none_or(py::truthy) { how += &format!("\n\n[Right now: {}]", lock(&self.engine.mood).told(cfg)) }
            how += &engine::remembered(&facts);
            let f = For { job: "replies", persona, account: &self.id, chat: &chat, hurry: false, first: None, turn: 0 };
            let said = self.engine.ai.nudge(&f, &py::text_or_empty(&one["content"]), days, &how).await;
            if said.is_empty() || engine::refuses(cfg, &said) { continue }
            let said = self.touched_up(&said, cfg);
            self.rest(self.between(30.0, 120.0)).await;
            self.send_on_its_own(&chat, &said, None).await;
            let with = chat.clone();
            self.aside(move |b| b.change("unanswered", json!({}), |all| { all.get_mut(&with)?.as_object_mut()?.insert("nudged".into(), true.into()); Some(()) })).await;
            self.engine.said(&chat, &chat, &said);
            self.say(&format!("Nudge sent to {name} ({days:.1}d elapsed)"));
        }
    }
}
