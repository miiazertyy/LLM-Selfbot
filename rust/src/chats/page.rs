//! What the Chats page asks (app/web/routes/chat_routes.py): of the account itself while it runs, and of what is kept.
use super::{Chats, FRESH, log::{self, Chat, HAS, KEEP, Search, Sort}};
use crate::{accounts::{self, PLATFORMS, Platform, account}, clock, config, db, ipc, local::Here, models::aside, paths::Paths, people, personas, providers::Known, py, reply::{Answer, No, no}, workers::Workers};
use rusqlite::{params, params_from_iter};
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::sleep;

const SILENT: &str = "runner did not respond";
const STOPPED: &str = "the account did not answer, it may be stopped";
const RUNNING: &str = "the account did not answer; is it running?";

pub struct Page { pub paths: Paths, pub chats: Arc<Chats>, pub workers: Arc<Workers>, pub local: Arc<Here> }

/// One account.
#[derive(Clone, Copy)]
struct Who { on: &'static Platform, n: u32 }
impl Who {
    fn id(self) -> String { format!("{}_{}", self.on.id, self.n) }
    fn target(self) -> String { self.on.target(self.n) }
    /// The way the page has always been told: Discord's by their number.
    fn json(self) -> Value { if self.discord() { self.n.into() } else { self.target().into() } }
    /// All the others go through one program, which answers between what else it does: slower, and it knows people by a name.
    fn discord(self) -> bool { self.on.id == "discord" }

    /// The account that is meant, or the first there is.
    fn find(p: &Paths, named: &Value) -> Result<Who, No> {
        let all = accounts::all(p);
        if py::truthy(named) {
            let named = py::text(named);
            return account(&named).filter(|(on, n)| all.iter().any(|(p, most)| p.id == on.id && n <= most)).map(|(on, n)| Who { on, n }).map_or_else(|| no(404, format!("unknown target {named}")), Ok)
        }
        let on = config::socials_on(p);
        all.iter().find(|(p, n)| *n > 0 && on.contains(&p.id)).map(|(on, _)| Who { on, n: 1 }).map_or_else(|| no(503, "no accounts configured"), Ok)
    }
}

/// A channel on a server, "ch" and its number, and no person.
fn channel(with: &Value) -> bool { with.as_str().and_then(|s| s.strip_prefix("ch")).is_some_and(digits) }
fn digits(s: &str) -> bool { !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) }

/// Whom a question is about: Discord's people are numbers to the account.
fn person(who: Who, b: &Value, wrong: &str) -> Result<Value, No> {
    let with = &b["user_id"];
    if !who.discord() || channel(with) { return Ok(py::text(with).into()) }
    py::int(with).map_or_else(|| no(400, wrong), |n| Ok(n.into()))
}
const NO_NUMBER: &str = "user_id must be an integer for Discord";

fn needed(b: &Value) -> Result<(), No> { if b["user_id"].is_null() { no(400, "user_id required") } else { Ok(()) } }

fn between(b: &Value, key: &str, none: i64, low: i64, high: i64) -> i64 { if py::truthy(&b[key]) { py::int(&b[key]).map_or(none, |n| n.clamp(low, high)) } else { none.clamp(low, high) } }

/// What an account said no with, or what is said in its place.
fn why(got: &Value, none: &str) -> String { if py::truthy(&got["reason"]) { py::text(&got["reason"]) } else { none.into() } }

/// Its answer, when it did what it was asked.
fn done(got: Option<Value>, silent: &str, status: u16, none: &str) -> Result<Value, No> {
    let Some(got) = got else { return no(504, silent) };
    if py::truthy(&got["ok"]) { Ok(got) } else { no(status, why(&got, none)) }
}

/// Numbers that long don't survive a page: they go out as text.
fn as_text(mut rows: Value) -> Value {
    for r in rows.as_array_mut().into_iter().flatten() { if let Some(id) = r.get_mut("id").filter(|i| !i.is_null()) { *id = py::text(id).into() } }
    if rows.is_array() { rows } else { json!([]) }
}

/// What is known of these people on Discord.
fn profiles<'a>(p: &Paths, ids: impl Iterator<Item = &'a str>) -> Map<String, Value> {
    let mut all: Vec<i64> = ids.filter(|i| digits(i)).filter_map(|i| i.parse().ok()).collect();
    all.sort_unstable();
    all.dedup();
    if all.is_empty() { return Map::new() }
    let d = db::open(p);
    all.chunks(400).flat_map(|some| d.rows(&format!("SELECT user_id, display_name, username, avatar FROM user_profiles WHERE user_id IN ({})", vec!["?"; some.len()].join(",")), params_from_iter(some),
        |r| Ok((db::text(r, 0)?, json!({ "display_name": db::text(r, 1)?, "username": db::text(r, 2)?, "avatar": db::text(r, 3)? }))))).collect()
}

fn or(a: &Value, b: &Value) -> Value { if py::truthy(a) { a.clone() } else { b.clone() } }
fn or_none(a: &Value, b: &Value) -> Value { let v = or(a, b); if py::truthy(&v) { v } else { "".into() } }

/// What an account answered about who waits, with everybody's name and picture.
fn filled(p: &Paths, who: Who, got: &Value) -> Value {
    let mut rows = as_text(got["users"].clone());
    let list = rows.as_array_mut().unwrap();
    list.retain(Value::is_object);
    // An account that has lost sight of somebody calls them by their number.
    let nameless = |u: &Value| !py::truthy(&u["name"]) || py::text(&u["name"]) == py::text(&u["id"]);
    if !who.discord() {
        for u in &mut *list {
            let id = py::text_or_empty(&u["id"]);
            if !py::truthy(&u["avatar"]) { u["avatar"] = people::picture(p, who.on, who.n, &id).into() }
            if nameless(u) { let name = people::name(p, who.on, who.n, &id); if !name.is_empty() { u["name"] = name.into() } }
        }
    }
    let known = profiles(p, list.iter().filter_map(|u| u["id"].as_str()));
    for u in list {
        let of = u["id"].as_str().and_then(|i| known.get(i)).unwrap_or(&Value::Null);
        for k in ["avatar", "username"] { u[k] = or_none(&of[k], &u[k]) }
        if nameless(u) { u["name"] = or(&or(&of["display_name"], &of["username"]), &u["name"]) }
    }
    let has = |k: &str, none: Value| got.get(k).cloned().unwrap_or(none);
    json!({ "users": rows, "target": who.json(), "truncated": py::truthy(&got["truncated"]), "paused": has("paused", false.into()), "cooldown_until": has("cooldown_until", 0.into()), "cooldown_range": got["cooldown_range"] })
}

/// A search as the page sends it.
fn search(b: &Value) -> Result<Search, No> {
    let when = |k: &str| if b[k].is_null() { Ok(None) } else { py::float(&b[k]).map_or_else(|| no(400, format!("{k} must be a time in seconds")), |t| Ok(Some(t))) };
    let list = |k: &str| b[k].as_array().cloned().unwrap_or_default();
    Ok(Search {
        words: list("words").iter().map(py::text).filter(|w| !w.trim().is_empty()).map(|w| py::cut(&w, 100).to_string()).take(12).collect(),
        mine: (!b["mine"].is_null()).then(|| py::truthy(&b["mine"])),
        has: list("has").iter().filter_map(|h| HAS.into_iter().find(|w| h == w)).collect(),
        before: when("before")?, after: when("after")?, sort: Sort::of(&b["sort"]),
    })
}

impl Page {
    /// The account that is meant by what came with a question.
    async fn who(&self, named: &Value) -> Result<Who, No> { let (p, named) = (self.paths.clone(), named.clone()); aside(move || Who::find(&p, &named)).await }

    /// Asked at once, and not waited for when it is known not to run: what it would do once it does is not what somebody wants
    /// minutes later.
    async fn ask(&self, who: Who, cmd: &str, with: Value, wait: u64) -> Option<Value> {
        if !self.workers.runs(&who.id()) { return None }
        ipc::ask(&self.paths, &who.target(), cmd, with, Duration::from_secs(wait)).await
    }

    /// Something read from the disk, for one chat.
    async fn kept<T: Send + 'static>(&self, who: Who, with: &Value, f: impl FnOnce(&Chat) -> T + Send + 'static) -> Result<T, No> {
        let (p, with) = (self.paths.clone(), py::text(with));
        aside(move || Ok(f(&Chat { p: &p, account: log::account(who.on, who.n), with: &with }))).await
    }

    /// Who waits for an answer.
    pub async fn waiting(&self, named: String, fresh: bool) -> Answer {
        let who = self.who(&named.into()).await?;
        self.list(who, fresh).await.map(Into::into)
    }

    async fn list(&self, who: Who, fresh: bool) -> Result<Value, No> {
        let (id, now) = (who.id(), clock::now());
        let new = |asked: f64, got: f64| if fresh { asked >= now } else { clock::now() - got < FRESH };
        if let Some(l) = self.chats.list(&id, new) { return Ok(l) }
        // One at a time: whoever asked meanwhile gets the same.
        let asking = self.chats.asking(&id);
        let _one = asking.lock().await;
        if let Some(l) = self.chats.list(&id, new) { return Ok(l) }
        let began = clock::now();
        if let Some(got) = self.ask(who, "reply_check", json!({}), 10).await {
            let p = self.paths.clone();
            let list = aside(move || Ok(filled(&p, who, &got))).await?;
            self.chats.made(&id, list, began);
        }
        // One that is busy or starting: what it said before is better than nothing.
        self.chats.list(&id, |_, _| true).map_or_else(|| no(504, SILENT), Ok)
    }

    /// Every account asked once, as it comes up: whoever opens the page then doesn't wait for it.
    pub async fn warm(self: Arc<Self>) {
        let mut asked: Vec<String> = Vec::new();
        for _ in 0..12 {
            sleep(Duration::from_secs(5)).await;
            let up: Vec<String> = self.workers.running().as_array().into_iter().flatten().filter_map(|c| c.as_str()).filter(|c| account(c).is_some()).map(String::from).collect();
            for id in up.iter().filter(|c| !asked.contains(c)).cloned().collect::<Vec<_>>() {
                let Some((on, n)) = account(&id) else { continue };
                if self.list(Who { on, n }, true).await.is_ok() { asked.push(id) }
                // Each goes through all of its chats for it: not every one of them at the same moment.
                sleep(Duration::from_millis(1200)).await;
            }
            if !up.is_empty() && up.iter().all(|c| asked.contains(c)) { return }
        }
    }

    /// A TikTok account's LIVE as it goes, and how the page for OBS shows it.
    pub async fn live(&self, id: String) -> Answer {
        if account(&id).is_none_or(|(on, _)| on.id != "tiktok") { return no(404, "not a TikTok account") }
        let (p, me) = (self.paths.clone(), id.clone());
        let how = aside(move || Ok(overlay(&p, &me))).await?;
        let (on, said, visit) = self.chats.live(&id);
        Ok(json!({ "live": on, "feed": said, "overlay": how, "visit": visit }).into())
    }

    /// Those it has talked with, whether they wait or not.
    pub async fn archive(&self, named: String, most: i64) -> Answer {
        let p = self.paths.clone();
        aside(move || {
            if named.is_empty() && !config::socials_on(&p).contains(&"discord") { return Ok(json!({ "conversations": [] })) }
            let who = if named.is_empty() { None } else { Some(Who::find(&p, &named.into())?) };
            Ok(json!({ "conversations": talked(&p, who, most.clamp(1, 200)) }))
        }).await.map(Into::into)
    }

    pub async fn friends(&self, named: String) -> Answer {
        let who = self.who(&named.into()).await?;
        // Read off the platform's own page, for all but Discord's.
        let got = done(self.ask(who, "friends_pending", json!({}), if who.discord() { 15 } else { 60 }).await, SILENT, 502, "could not read them")?;
        let all = got.get("requests").cloned().unwrap_or_else(|| json!([]));
        Ok(json!({ "requests": if who.discord() { as_text(all) } else { all }, "supported": true, "target": who.json() }).into())
    }

    /// The servers it is on, with the channels it may read.
    pub async fn servers(&self, named: String) -> Answer {
        let who = self.who(&named.into()).await?;
        let got = done(self.ask(who, "guilds", json!({}), if who.discord() { 20 } else { 40 }).await, RUNNING, 502, "could not read them")?;
        Ok(json!({ "guilds": got.get("guilds").cloned().unwrap_or_else(|| json!([])), "supported": !py::truthy(&got["unsupported"]), "target": who.json() }).into())
    }

    /// Who is in each voice channel of a server. Only Discord has them.
    pub async fn voice(&self, named: String, server: String, first: String) -> Answer {
        let who = self.who(&named.into()).await?;
        if !who.discord() { return Ok(json!({ "channels": {}, "supported": false, "target": who.json() }).into()) }
        if !digits(&server) { return no(400, "which server?") }
        let first: Vec<&str> = first.split(',').filter(|c| digits(c)).take(50).collect();
        let got = done(self.ask(who, "voice_people", json!({ "guild": server, "first": first }), 12).await, RUNNING, 502, "could not read them")?;
        Ok(json!({ "channels": got.get("channels").cloned().unwrap_or_else(|| json!({})), "supported": true, "target": who.json() }).into())
    }

    /// Everybody it ignores.
    pub async fn ignored(&self, named: String) -> Answer {
        let p = self.paths.clone();
        aside(move || {
            let who = Who::find(&p, &named.into())?;
            let d = db::open(&p);
            let ids = d.rows(&format!("SELECT id FROM ignored_users{}", who.on.table), (), |r| db::text(r, 0));
            if !who.discord() {
                return Ok(json!({ "people": ids.iter().map(|i| {
                    let of = if digits(i) { Map::new() } else { people::described(&p, &d, i) };
                    json!({ "id": i, "name": or(of.get("name").unwrap_or(&Value::Null), &"Someone".into()), "username": "", "avatar": or_none(of.get("avatar").unwrap_or(&Value::Null), &Value::Null) })
                }).collect::<Vec<_>>() }))
            }
            let known = profiles(&p, ids.iter().map(String::as_str));
            Ok(json!({ "people": ids.iter().map(|i| { let of = known.get(i).unwrap_or(&Value::Null); json!({ "id": i, "name": or(&or(&of["display_name"], &of["username"]), &i.as_str().into()), "username": or_none(&of["username"], &Value::Null), "avatar": or_none(&of["avatar"], &Value::Null) }) }).collect::<Vec<_>>() }))
        }).await.map(Into::into)
    }

    /// The file with a chat's picture.
    pub async fn picture(&self, on: &str, n: u32, id: String) -> Result<PathBuf, No> {
        let Some(on) = PLATFORMS.iter().find(|p| p.id == on) else { return no(404, "no picture") };
        let p = self.paths.clone();
        aside(move || people::picture_file(&p, on, n, &id).map_or_else(|| no(404, "no picture"), Ok)).await
    }

    /// Something it said on its LIVE.
    pub fn audio(&self, id: &str, name: &str) -> Result<PathBuf, No> {
        let short = |s: &str| digits(s) && s.len() <= 2;
        let made = name.strip_suffix(".wav").and_then(|n| { let mut n = n.split('_'); Some((n.next()?, n.next()?, n.next()?, n.next())) })
            .is_some_and(|(n, key, i, more)| more.is_none() && short(n) && short(i) && key.len() == 32 && key.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) && id.strip_prefix("tiktok_") == Some(n));
        let f = self.paths.data.join("cache/live_audio").join(name);
        if made && f.is_file() { Ok(f) } else { no(404, "no such audio") }
    }

    /// What is done in a chat, or asked about one. `what` is the end of the address.
    pub async fn post(self: Arc<Self>, what: String, b: Value) -> Answer {
        match what.as_str() {
            "ignore/set" => return self.ignore(&b).await,
            "gifts/accept" => return self.gift(&b).await,
            "friends/accept" | "friends/decline" | "friends/add" => return self.friend(&what[8..], &b).await,
            "reply-all" => {
                let who = self.who(&b["target"]).await?;
                let got = self.ask(who, "reply_all", json!({}), 300).await;
                self.chats.forget(&who.id());
                let Some(mut got) = got else { return no(504, SILENT) };
                if got["results"].is_array() { got["results"] = as_text(got["results"].take()) }
                return Ok(got.into())
            }
            "search-all" => return self.search_all(&b).await,
            "send" => return self.send(&b).await,
            "react" => {
                let (mid, emoji) = (py::text_or_empty(&b["mid"]), py::text_or_empty(&b["emoji"]).trim().to_string());
                if b["user_id"].is_null() || mid.is_empty() || emoji.is_empty() { return no(400, "user_id, mid and emoji required") }
                if mid.starts_with("local-") { return no(400, "that message is still being sent") }
                let who = self.who(&b["target"]).await?;
                let with = json!({ "user_id": person(who, &b, NO_NUMBER)?, "mid": mid, "emoji": emoji, "remove": py::truthy(&b["remove"]) });
                return done(self.ask(who, "react", with, 70).await, "the account did not answer, it may be stopped or busy", 409, "it did not take").map(Into::into)
            }
            _ => {}
        }
        needed(&b)?;
        let who = self.who(&b["target"]).await?;
        // These look through one chat, and nobody has one with a channel.
        if matches!(&*what, "search" | "search-discord" | "shared" | "around" | "export") && channel(&b["user_id"]) { return no(400, "only one-to-one chats can be searched") }
        if what == "message" && !who.discord() { return no(400, format!("{} messages cannot be fetched again", if who.on.id == "x" { "X (Twitter)" } else if who.on.id == "telegram" { "Telegram accounts" } else { who.on.name })) }
        let with = person(who, &b, NO_NUMBER)?;
        match what.as_str() {
            "reply" => {
                let runs = self.workers.runs(&who.id());
                let got = self.ask(who, "reply_user", json!({ "user_id": with }), 120).await;
                // They wait no longer.
                self.chats.forget(&who.id());
                match got { Some(got) => Ok(got.into()), None if runs => no(504, self.slow().await), None => no(504, STOPPED) }
            }
            "cancel" => self.ask(who, "cancel_reply", json!({ "user_id": with }), 10).await.map_or_else(|| no(504, SILENT), |v| Ok(v.into())),
            "ignore" => self.ask(who, "ignore_toggle", json!({ "user_id": with }), 10).await.map_or_else(|| no(504, SILENT), |v| Ok(v.into())),
            "message" => done(self.ask(who, "chat_message", json!({ "user_id": with }), 25).await, STOPPED, 502, "could not fetch it").map(Into::into),
            "history" => {
                let n = if py::truthy(&b["limit"]) { py::int(&b["limit"]).unwrap_or(20) } else { 20 };
                match self.ask(who, "chat_history", json!({ "user_id": with, "limit": n }), if who.discord() { 25 } else { 60 }).await {
                    None => {
                        let all = self.kept(who, &with, move |c| c.last(n.clamp(5, 200))).await?;
                        if all.is_empty() { no(504, STOPPED) } else { Ok(json!({ "ok": true, "messages": all, "from_log": true, "offline": true }).into()) }
                    }
                    got => done(got, STOPPED, 502, "could not read it").map(Into::into),
                }
            }
            "search" => {
                let (q, n, from) = (search(&b)?, between(&b, "limit", 50, 1, 100), between(&b, "offset", 0, 0, 100_000));
                let ((found, all), (kept, since)) = self.kept(who, &with, move |c| (c.search(&q, from as usize, n as usize), c.span())).await?;
                Ok(json!({ "ok": true, "messages": found, "total": all, "kept": kept, "since": since }).into())
            }
            "search-discord" => {
                if !who.discord() { return no(400, "Only Discord has a search of its own: what is kept is searched") }
                let q = search(&b)?;
                if q.words.is_empty() && q.has.is_empty() && q.mine.is_none() && q.before.unwrap_or(0.0) == 0.0 && q.after.unwrap_or(0.0) == 0.0 { return no(400, "nothing to search for") }
                let from = py::text_or_empty(&b["cursor"]);
                let got = self.ask(who, "chat_search", json!({ "user_id": with, "words": q.words, "mine": q.mine, "has": q.has, "before": q.before, "after": q.after, "sort": q.sort.name(),
                    "cursor": digits(&from).then_some(from), "offset": between(&b, "offset", 0, 0, 5000) }), 40).await;
                let later = got.as_ref().is_some_and(|g| py::truthy(&g["retry"]));
                done(got, RUNNING, if later { 409 } else { 502 }, "could not search").map(Into::into)
            }
            "shared" => {
                let Some(kind) = ["media", "files", "links"].into_iter().find(|k| b["kind"] == *k) else { return no(400, "kind is media, files or links") };
                let (all, (kept, since)) = self.kept(who, &with, move |c| (c.shared(kind), c.span())).await?;
                Ok(json!({ "ok": true, "items": all, "kept": kept, "since": since }).into())
            }
            "around" => self.around(who, with, &b).await,
            "export" => {
                let called = |k: &str, none: String| py::cut(&if py::truthy(&b[k]) { py::text(&b[k]) } else { none }, 80).to_string();
                let (me, them) = (called("me", "Me".into()), called("name", py::text(&with)));
                self.kept(who, &with, move |c| { let all = c.last(KEEP + 100); json!({ "ok": true, "text": log::as_text(&all, &me, &them), "count": all.len() }) }).await.map(Into::into)
            }
            _ => no(404, "not found"),
        }
    }

    /// Two minutes and no reply: it is still being written, nearly always by a model that is slow on this computer.
    async fn slow(&self) -> String {
        let p = self.paths.clone();
        if let Ok(k) = aside(move || Known::read(&p)).await && let Some(e) = k.replies().into_iter().find(|e| e.provider == "local") && let Some(big) = self.local.too_big(&e.model, &k.local().base_url).await {
            return format!("Still writing after two minutes: {} is too big for this computer, {}. It sends when it's done.", e.model, big.why())
        }
        "Still writing after two minutes. It sends when it's done.".into()
    }

    /// Part of a chat, near one message or from its beginning: from Discord, which has all of it, and what is kept otherwise.
    async fn around(&self, who: Who, with: Value, b: &Value) -> Answer {
        let way = if py::truthy(&b["dir"]) { py::text(&b["dir"]) } else { "around".into() };
        if !matches!(&*way, "around" | "older" | "newer" | "first") { return no(400, "dir is around, older, newer or first") }
        let (mid, first, n) = (py::text_or_empty(&b["mid"]), way == "first", between(b, "limit", 50, 5, 100));
        if !first && mid.is_empty() { return no(400, "mid required") }
        let ours = |offline: bool| {
            let (mid, way, with) = (mid.clone(), way.clone(), with.clone());
            async move {
                let found = self.kept(who, &with, move |c| c.near(&mid, &way, n)).await?;
                let missing = found.is_none();
                let all = found.unwrap_or_default();
                let mut out = json!({ "ok": true, "messages": all, "more": all.len() as i64 >= n, "from_log": true, "missing": missing });
                if offline { out["offline"] = true.into() }
                Ok(out.into())
            }
        };
        if !who.discord() || !first && !digits(&mid) { return ours(false).await }
        let asked = json!({ "user_id": with, "mid": if mid.is_empty() { Value::Null } else { mid.clone().into() }, "dir": way, "limit": n });
        let Some(got) = self.ask(who, "chat_window", asked, 25).await else { return ours(true).await };
        let mut got = done(Some(got), "", 502, "could not read it")?;
        let mut found = match got["messages"].take() { Value::Array(a) => a, _ => Vec::new() };
        if let (Some(a), Some(z)) = (found.first(), found.last()) {
            let end = !py::truthy(&got["more"]);
            // As far as the chat goes, those deleted beyond its last one belong here too.
            let from = if first || way == "older" && end { 0.0 } else { py::float(&a["ts"]).unwrap_or(0.0) };
            let to = if way == "newer" && end { clock::now() } else { py::float(&z["ts"]).unwrap_or(0.0) };
            let there: Vec<String> = found.iter().map(|m| py::text(&m["mid"])).collect();
            let gone = self.kept(who, &with, move |c| c.deleted(from, to)).await?;
            let had = found.len();
            found.extend(gone.into_iter().filter(|m| m["mid"].as_str().is_none_or(|m| !there.iter().any(|t| t == m))));
            let at = |m: &Value| py::float(&m["ts"]).unwrap_or(0.0);
            if found.len() > had { found.sort_by(|a, b| at(a).total_cmp(&at(b))) }
        }
        got["messages"] = found.into();
        Ok(got.into())
    }

    /// Every chat of an account's at once, with whose they are.
    async fn search_all(&self, b: &Value) -> Answer {
        let who = self.who(&b["target"]).await?;
        let (q, n, p) = (search(b)?, between(b, "limit", 60, 1, 200), self.paths.clone());
        aside(move || {
            let found = log::search_all(&p, log::account(who.on, who.n), &q, n as usize);
            let mut ids: Vec<&str> = Vec::new();
            for m in &found { if let Some(id) = m["uid"].as_str().filter(|i| !ids.contains(i)) { ids.push(id) } }
            let people = if who.discord() { profiles(&p, ids.into_iter()) } else { ids.into_iter().map(|i| (i.to_string(), json!({ "display_name": people::name(&p, who.on, who.n, i), "username": "", "avatar": people::picture(&p, who.on, who.n, i) }))).collect() };
            Ok(json!({ "ok": true, "messages": found, "people": people }))
        }).await.map(Into::into)
    }

    /// Somebody writes it themselves, as the account.
    async fn send(&self, b: &Value) -> Answer {
        let text = py::text_or_empty(&b["text"]).trim().to_string();
        let none = Vec::new();
        let files = match &b["files"] { Value::Array(a) if a.len() <= 4 => a, v if !py::truthy(v) => &none, _ => return no(400, "up to 4 files in one message") };
        if b["user_id"].is_null() || text.is_empty() && files.is_empty() { return no(400, "user_id and something to send are required") }
        let who = self.who(&b["target"]).await?;
        let mut with = json!({ "user_id": py::text(&b["user_id"]), "text": text });
        if !files.is_empty() { with["files"] = files.clone().into() }
        let to = py::text_or_empty(&b["reply_to"]).trim().to_string();
        if !to.is_empty() {
            if to.chars().count() > 80 || !to.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) || to.chars().all(|c| matches!(c, '-' | '_')) { return no(400, "which message?") }
            with["reply_to"] = to.into();
        }
        // It is typed out, everywhere but on Discord.
        let wait = if !who.discord() { 160 } else if files.is_empty() { 30 } else { 90 };
        done(self.ask(who, "send_message", with, wait).await, RUNNING, 409, "could not send it").map(Into::into)
    }

    async fn gift(&self, b: &Value) -> Answer {
        let code = py::text_or_empty(&b["code"]).trim().to_string();
        if code.is_empty() || code.chars().count() > 64 || !code.chars().all(char::is_alphanumeric) { return no(400, "which gift?") }
        let who = self.who(&b["target"]).await?;
        if !who.discord() { return no(400, "Nitro gifts are a Discord thing") }
        self.ask(who, "gift_accept", json!({ "code": code, "mid": py::text_or_empty(&b["mid"]), "user_id": py::text_or_empty(&b["user_id"]) }), 30).await.map_or_else(|| no(504, SILENT), |v| Ok(v.into()))
    }

    /// A friend request taken or not, now and not when it would have been by itself, or one sent.
    async fn friend(&self, what: &str, b: &Value) -> Answer {
        let cmd = format!("friend_{what}");
        let (who, with, wait) = if what == "add" {
            let name = py::text_or_empty(&b["username"]).trim().trim_start_matches('@').to_string();
            if name.is_empty() || name.chars().count() > 64 || name.contains(char::is_whitespace) { return no(400, "a username, without spaces") }
            let who = self.who(&b["target"]).await?;
            let mut with = json!({ "username": name });
            // On iMessage a chat begins with something said in it.
            let text = py::cut(py::text_or_empty(&b["text"]).trim(), 2000).to_string();
            if !text.is_empty() { with["text"] = text.into() }
            (who, with, if who.discord() { 25 } else { 90 })
        } else {
            needed(b)?;
            let who = self.who(&b["target"]).await?;
            let with = if who.discord() { py::int(&b["user_id"]).map_or_else(|| no(400, "user_id must be a number"), |n| Ok(n.into()))? } else { Value::from(py::text(&b["user_id"])) };
            (who, json!({ "user_id": with }), if who.discord() { 20 } else { 60 })
        };
        self.ask(who, &cmd, with, wait).await.map_or_else(|| no(504, SILENT), |v| Ok(v.into()))
    }

    /// Ignored, or no longer. Written down first: it holds whether the account runs or not.
    async fn ignore(&self, b: &Value) -> Answer {
        needed(b)?;
        let on = b.get("ignored").is_none_or(py::truthy);
        let who = self.who(&b["target"]).await?;
        let with = person(who, b, NO_NUMBER)?;
        if who.discord() && channel(&with) { return no(400, NO_NUMBER) }
        let (p, id) = (self.paths.clone(), with.clone());
        aside(move || {
            let (d, t) = (db::open(&p), who.on.table);
            let sql = if on { format!("INSERT OR IGNORE INTO ignored_users{t} (id) VALUES (?)") } else { format!("DELETE FROM ignored_users{t} WHERE id = ?") };
            match id.as_i64() { Some(n) => d.try_run(&sql, params![n]), None => d.try_run(&sql, params![py::text(&id)]) }.map_or_else(|e| no(500, e.to_string()), Ok)
        }).await?;
        self.ask(who, if on { "ignore_add" } else { "ignore_remove" }, json!({ "user_id": with }), 6).await;
        if who.discord() && py::truthy(&b["target"]) { self.chats.happened(&who.id(), "ignored", json!({ "t": "ignored", "uid": py::text(&with), "ignored": on, "target": who.id() })) }
        Ok(json!({ "ok": true, "ignored": on }).into())
    }
}

/// Those an account has talked with, or all of Discord's, the last first.
fn talked(p: &Paths, who: Option<Who>, most: i64) -> Vec<Value> {
    let d = db::open(p);
    let row = |r: &rusqlite::Row| Ok((db::text(r, 0)?, db::value(r, 1)?, db::value(r, 2)?, db::value(r, 3)?));
    // A message from before there were several accounts is the first one's.
    let of = "account = ?1 OR (account IS NULL AND ?1 = 1)";
    if let Some(w) = who.filter(|w| !w.discord()) {
        let t = w.on.table;
        return d.rows(&format!("SELECT chat_id, (SELECT username FROM message_log{t} s WHERE s.chat_id = t.chat_id ORDER BY ts DESC LIMIT 1), n, last FROM (SELECT chat_id, COUNT(*) AS n, MAX(ts) AS last FROM message_log{t} WHERE {of} GROUP BY chat_id ORDER BY last DESC LIMIT ?2) t ORDER BY last DESC"), (w.n, most), row)
            .into_iter().map(|(id, name, n, last)| {
                let name = [py::text_or_empty(&name), people::name(p, w.on, w.n, &id)].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
                json!({ "id": id, "name": name, "username": "", "avatar": people::picture(p, w.on, w.n, &id), "messages": n, "last_ts": last })
            }).collect()
    }
    let sql = |of: &str| format!("SELECT m.user_id, COALESCE(us.username, m.username), n, last FROM (SELECT user_id, username, COUNT(*) AS n, MAX(ts) AS last FROM message_log {of} GROUP BY user_id ORDER BY last DESC LIMIT ?2) m LEFT JOIN user_stats us ON us.user_id = m.user_id ORDER BY last DESC");
    let rows = match who { Some(w) => d.rows(&sql(&format!("WHERE {of}")), (w.n, most), row), None => d.rows(&sql("WHERE ?1 = 0"), (0, most), row) };
    let known = profiles(p, rows.iter().map(|r| r.0.as_str()));
    rows.into_iter().map(|(id, name, n, last)| {
        let of = known.get(&id).unwrap_or(&Value::Null);
        json!({ "id": id, "name": or(&or(&of["display_name"], &name), &id.as_str().into()), "username": or_none(&of["username"], &Value::Null), "avatar": or_none(&of["avatar"], &Value::Null), "messages": n, "last_ts": last })
    }).collect()
}

/// How the answers are shown over a stream: the account's own settings, and the usual for what is none.
fn overlay(p: &Paths, id: &str) -> Value {
    let who = personas::assigned(p).remove(id).unwrap_or_default();
    let set = config::scoped(p, &who).map(|(_, v)| config::get(&v, "tiktok.live").cloned().unwrap_or_default()).unwrap_or_default();
    let one = |k: &str, of: [&'static str; 3], usual: &'static str| { let v = &set[format!("overlay_{k}")]; let v = if v.is_null() { usual.into() } else { py::text(v) }; of.into_iter().find(|o| *o == v).unwrap_or(usual) };
    json!({
        "seconds": if set["overlay_seconds"].is_null() { 8 } else { py::int(&set["overlay_seconds"]).map_or(8, |n| n.clamp(3, 30)) },
        "position": one("position", ["bottom", "middle", "top"], "bottom"),
        "comment": set["overlay_comment"].is_null() || py::truthy(&set["overlay_comment"]),
        "size": one("size", ["small", "medium", "large"], "medium"),
        "theme": one("theme", ["dark", "light", "tiktok"], "dark"),
    })
}
