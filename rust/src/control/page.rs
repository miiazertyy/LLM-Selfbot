//! The Telegram page (app/web/routes/telegram_routes.py): connecting the control bot, and checking that it works. The token is
//! checked with Telegram before it is kept, and your own ID, which Telegram shows nowhere, is read off a message you send the
//! bot. Nothing here needs the bot to be running. Reading its messages is the one thing that can't be done while it does.
use super::api::{Bot, Refused};
use crate::{accounts::real, clock, config, env, gallery::lock, paths::Paths, py, reply::{Answer, Done, no}, workers::Workers};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};

const NO_TOKEN: &str = "That doesn't look like a bot token. It's a number, a colon, then letters.";
/// Whose a token is, is asked again after this.
const KEPT: f64 = 600.0;

/// Whose bot each token was found to be, and when.
#[derive(Default)]
pub struct Whose(Mutex<HashMap<String, (f64, Value)>>);

/// What Telegram says, in the page's words. The longer ones first: "chat not found" is not "not found".
fn plainly(e: &Refused) -> String {
    const READING: &str = "The controller is reading the bot's messages right now. Type your ID instead.";
    const UNKNOWN: &str = "Telegram doesn't know that token. Copy it again from @BotFather.";
    let said = [
        ("terminated by other getupdates", READING), ("bot was blocked", "You've blocked the bot. Unblock it in Telegram, then try again."),
        ("chat not found", "Telegram can't find you yet. Send your bot any message, then try again."), ("unauthorized", UNKNOWN), ("not found", UNKNOWN), ("conflict", READING),
    ];
    let low = e.why.to_lowercase();
    match e.status {
        0 => "Couldn't reach Telegram. Check the connection and try again.".into(),
        404 => UNKNOWN.into(),
        _ => said.iter().find(|(k, _)| low.contains(k)).map_or_else(|| e.why.clone(), |(_, s)| s.to_string()),
    }
}

fn looks_right(token: &str) -> bool { token.split_once(':').is_some_and(|(n, rest)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && rest.len() >= 20 && rest.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))) }
fn typed(b: &Value, key: &str) -> String { py::text_or_empty(&b[key]).trim().into() }
fn failed(why: impl Into<Value>) -> Done { json!({ "ok": false, "reason": why.into() }).into() }

/// The token and the owner that are set, where they are real ones.
pub fn set(p: &Paths) -> (Option<String>, Option<i64>) {
    let v = env::read(p);
    (real(&v, "TELEGRAM_BOT_TOKEN"), real(&v, "TELEGRAM_OWNER_ID").and_then(|i| i.parse().ok()).filter(|i| *i != 0))
}
fn enabled(p: &Paths) -> bool { config::base(p).ok().as_deref().and_then(|c| config::get(c, "services.telegram.enabled")).is_none_or(py::truthy) }
fn state(w: &Workers) -> (Value, Value) {
    let all = w.status();
    let it = all.as_array().into_iter().flatten().find(|c| c["id"] == "telegram");
    it.map_or(("stopped".into(), 0.into()), |c| (c["state"].clone(), c["uptime"].clone()))
}

impl Whose {
    fn known(&self, token: &str) -> Option<Value> { lock(&self.0).get(token).filter(|(at, _)| clock::now() - at < KEPT).map(|k| k.1.clone()) }

    async fn ask(&self, token: &str) -> Result<Value, String> {
        let me = Bot::new(token).call("getMe", &json!({}), None, Duration::from_secs(10)).await.map_err(|e| plainly(&e))?;
        let name = [&me["first_name"], &me["username"]].into_iter().find(|v| py::truthy(v)).cloned().unwrap_or("Your bot".into());
        let bot = json!({ "id": me["id"], "username": py::text_or_empty(&me["username"]), "name": name });
        let mut all = lock(&self.0);
        all.retain(|_, (at, _)| clock::now() - *at < KEPT);
        all.insert(token.into(), (clock::now(), bot.clone()));
        Ok(bot)
    }

    pub fn status(&self, p: &Paths, w: &Workers) -> Answer {
        let ((token, owner), (state, uptime)) = (set(p), state(w));
        let hint = token.as_deref().map(|t| format!("…{}", t.chars().skip(t.chars().count().saturating_sub(4)).collect::<String>())).unwrap_or_default();
        Ok(json!({ "token_set": token.is_some(), "token_hint": hint, "owner_id": owner.map(|o| o.to_string()).unwrap_or_default(), "enabled": enabled(p),
                   "bot": token.and_then(|t| self.known(&t)), "state": state, "uptime": uptime }).into())
    }

    /// Whose bot a token is: the one typed, or the one that is kept.
    pub async fn check(&self, p: &Paths, b: &Value) -> Done {
        let Some(token) = Some(typed(b, "token")).filter(|t| !t.is_empty()).or_else(|| set(p).0) else { return failed("No token yet.") };
        if !looks_right(&token) { return failed(NO_TOKEN) }
        match self.ask(&token).await { Ok(bot) => json!({ "ok": true, "bot": bot }).into(), Err(why) => failed(why) }
    }

    pub async fn token(&self, p: &Paths, w: &Arc<Workers>, b: &Value) -> Answer {
        let token = typed(b, "token");
        if !looks_right(&token) { return no(400, NO_TOKEN) }
        let bot = match self.ask(&token).await { Ok(bot) => bot, Err(why) => return no(400, why) };
        save(p, "TELEGRAM_BOT_TOKEN", token)?;
        apply(p, w).await;
        Ok(Done(json!({ "ok": true, "bot": bot }), Some(json!({ "what": "env" }))))
    }
}

pub async fn owner(p: &Paths, w: &Arc<Workers>, b: &Value) -> Answer {
    let id = typed(b, "id");
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|c| c.is_ascii_digit()) { return no(400, "Your Telegram ID is a number, like 123456789.") }
    save(p, "TELEGRAM_OWNER_ID", id)?;
    apply(p, w).await;
    Ok(Done(json!({ "ok": true }), Some(json!({ "what": "env" }))))
}

/// The people who wrote to the bot lately, the newest first: one of them is you.
pub async fn find_owner(p: &Paths) -> Done {
    let Some(token) = set(p).0 else { return failed("Add the bot's token first.") };
    // Without saying up to where, reading them doesn't use them up: the bot still gets them.
    let got = match Bot::new(&token).call("getUpdates", &json!({ "limit": 100, "timeout": 0, "allowed_updates": ["message"] }), None, Duration::from_secs(12)).await { Ok(v) => v, Err(e) => return failed(plainly(&e)) };
    let mut people: Vec<Value> = Vec::new();
    for m in got.as_array().into_iter().flatten().rev().map(|u| &u["message"]) {
        let who = &m["from"];
        let id = py::text_or_empty(&who["id"]);
        if id.is_empty() || py::truthy(&who["is_bot"]) || m["chat"]["type"] != "private" || people.iter().any(|p| p["id"] == *id) { continue }
        let full = [&who["first_name"], &who["last_name"]].map(py::text_or_empty).into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(" ");
        let user = py::text_or_empty(&who["username"]);
        let name = [&full, &user].into_iter().find(|n| !n.is_empty()).map_or("Someone", |n| n);
        people.push(json!({ "id": id, "name": name, "username": user, "said": py::cut(&py::text_or_empty(&m["text"]), 60), "at": m["date"].as_i64().unwrap_or(0) }));
        if people.len() == 6 { break }
    }
    json!({ "ok": true, "people": people }).into()
}

/// A message to the owner: the token and the ID fit together.
pub async fn test(p: &Paths) -> Done {
    let (Some(token), Some(owner)) = set(p) else { return failed("Add the token and your ID first.") };
    let text = "👋 Connected to LLMSelfbot. Send /help to see what you can do from here.";
    match Bot::new(&token).call("sendMessage", &json!({ "chat_id": owner, "text": text }), None, Duration::from_secs(10)).await { Ok(_) => json!({ "ok": true }).into(), Err(e) => failed(plainly(&e)) }
}

pub fn commands() -> Value { json!({ "groups": super::GROUPS["groups"] }) }

fn save(p: &Paths, key: &str, value: String) -> Result<(), crate::reply::No> {
    let _one = env::hold();
    let mut all = env::read(p);
    all.insert(key.into(), value);
    env::write(p, &all).or_else(|e| no(500, e.to_string()))
}

/// The bot reads them as it starts, so it starts again, or for the first time.
async fn apply(p: &Paths, w: &Arc<Workers>) {
    if !enabled(p) || !matches!(set(p), (Some(_), Some(_))) { return }
    if state(w).0 == "stopped" { w.start("telegram".into()).await } else { w.restart("telegram".into()).await };
}
