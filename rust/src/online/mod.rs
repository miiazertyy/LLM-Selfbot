//! The persona on the internet, the way a person with a phone is (app/utils/web): it looks something up when a message needs it,
//! reads the links people send, and browses a little in its own free time.
use crate::{ai::Ai, config::{self, get}, memory::whose, py, reply::{Answer, no}};
use serde_json::{Value, json};
use std::sync::Arc;

pub mod agent;
pub mod browser;
pub mod free;
pub mod guard;
pub mod journal;
pub mod links;
pub mod lookup;
pub mod page;
pub mod search;

/// bot.web, each setting there and of its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Set { pub enabled: bool, pub links: bool, pub free_time: bool, pub a_day: i64, pub with: String, pub share: bool, pub per_hour: usize }

pub fn set(cfg: &Value) -> Set {
    let raw = get(cfg, "bot.web").unwrap_or(&Value::Null);
    let on = |k: &str| match &raw[k] { Value::Null => true, v => py::truthy(v) };
    let count = |k: &str, usual: i64, most: i64| match &raw[k] { Value::Null => usual, Value::String(s) => s.trim().parse().unwrap_or(usual), v => py::float(v).map_or(usual, |n| n as i64) }.clamp(0, most);
    let with = py::text_or_empty(&raw["search_with"]).to_lowercase();
    Set { enabled: on("enabled"), links: on("links"), free_time: on("free_time"), a_day: count("sessions_per_day", 3, 24), share: on("share_links"), per_hour: count("per_hour", 12, 120) as usize,
        with: if search::ENGINES.iter().any(|(id, _)| *id == with) { with } else { "auto".into() } }
}

/// What everything here works with. One Chrome does for all the accounts, a tab for each time one looks something up.
pub struct Online { pub ai: Arc<Ai>, browser: browser::Browser, asked: lookup::Asked, seen: links::Seen, free: free::Free }

impl Online {
    pub fn new(ai: Arc<Ai>) -> Self { Online { browser: browser::Browser::new(ai.paths.clone(), ai.logs().clone()), ai, asked: Default::default(), seen: Default::default(), free: Default::default() } }

    /// A tab of its own browser, where there can be one.
    pub async fn browser_tab(&self) -> Option<browser::Tab> { self.browser.tab().await }

    /// The app is closing.
    pub async fn ends(&self) { self.browser.ends().await }

    /// What it saw online, for the Persona page, with how often it has free time and whether it has a real browser for it.
    pub async fn journal(&self, persona: String) -> Answer {
        let p = self.ai.paths.clone();
        let (id, s, all) = tokio::task::spawn_blocking(move || { let id = whose(&p, &persona)?; Ok((id.clone(), set(&config::scoped(&p, &id)?.1), journal::all(&p, &id))) }).await.unwrap_or_else(|_| no(500, "It could not be read."))?;
        Ok(json!({ "persona": id, "entries": all, "free_time": s.free_time, "sessions_per_day": s.a_day, "next_at": self.free.next_at(&id), "browser": self.browser.status().await, "busy": self.free.busy() }).into())
    }

    /// Some free time for it right now. The page follows along with now().
    pub fn browse_now(self: &Arc<Self>, body: &Value) -> Answer {
        let id = whose(&self.ai.paths, &py::text_or_empty(&body["persona"]))?;
        if self.free.busy() { return Ok(json!({ "ok": false, "reason": "It is already browsing." }).into()) }
        let me = self.clone();
        tokio::spawn(async move { let _ = me.browse(&id).await; });
        Ok(json!({ "ok": true }).into())
    }

    pub fn now(&self) -> Answer { Ok(self.free.now().into()) }

    /// One thing it saw, forgotten: it will not bring it up.
    pub fn forget(&self, persona: &str, at: f64) -> Answer {
        let p = &self.ai.paths;
        let id = whose(p, persona)?;
        match journal::remove(p, &id, at) { Ok(true) => Ok(json!({ "ok": true, "entries": journal::all(p, &id) }).into()), Ok(false) => no(404, "It does not remember that one."), Err(e) => no(500, py::os_error(&e)) }
    }
}
