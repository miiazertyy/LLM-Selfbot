//! What the page and the control bot ask of an account.
use super::{Bridge, LOOK, reactions};
use crate::{ai::For, captions, chats::keep, clock, config::get, db, gallery::{self, lock}, ipc::{self, Asked}, manner::Mood, memory, personas, pictures, py, stats};
use serde_json::{Map, Value, json};
use std::{fs, path::Path, sync::Arc};
use tokio::sync::{mpsc, oneshot};

/// Only Discord has these.
const DISCORD: [&str; 12] = ["toggle_dm", "toggle_gc", "toggle_server", "toggle_active", "voice_join", "voice_leave", "voice_autojoin", "set_status", "set_bio", "set_pfp", "set_banner", "add_friend"];
/// What the ones with posts can do (theirs come with them).
const FEEDS: [&str; 37] = [
    "tiktok_posts", "tiktok_action", "tiktok_visit", "tiktok_leave", "tiktok_foryou", "tiktok_out", "tiktok_post", "tiktok_comment_text",
    "insta_posts", "insta_stories", "insta_action", "insta_story", "insta_reels", "insta_out", "insta_post", "insta_note", "insta_code", "insta_fetch", "insta_follow", "insta_comment_text",
    "x_posts", "x_post", "x_action", "x_out", "x_mentions", "x_thread", "x_follow", "x_fetch", "x_code",
    "reddit_posts", "reddit_post", "reddit_action", "reddit_out", "reddit_inbox", "reddit_thread", "reddit_comment", "reddit_subs",
];
/// Longer than this for one file is refused.
const FILE: usize = 8 << 20;

fn no(why: impl Into<String>) -> Value { json!({ "ok": false, "reason": why.into() }) }
fn yes() -> Value { json!({ "ok": true }) }
/// What the runner said, or this when it gave no reason.
fn why(r: &Value, or: String) -> Value { no(Some(py::text_or_empty(&r["reason"])).filter(|w| !w.is_empty()).unwrap_or(or)) }
fn short(text: &str) -> String { let cut = py::cut(text, 60); if cut.len() < text.len() { format!("{cut}…") } else { text.into() } }

impl Bridge {
    /// The ones asked from in here. What is quick is done in the order it is asked; nothing waits for the rest.
    pub(super) async fn commands(self: Arc<Self>, mut asked: mpsc::UnboundedReceiver<Asked>) {
        while let Some(Asked { cmd, with, answer }) = asked.recv().await {
            let tell = move |v: Value| if let Some(to) = answer { let _ = to.send(v); };
            self.clone().command(cmd, with, Box::new(tell)).await;
        }
        std::future::pending().await
    }

    /// The ones the Python half and the control bot leave in a file.
    pub(super) async fn commands_left(self: Arc<Self>, here: ipc::Listening) {
        let (target, mut seen, mut had) = (self.on.target(self.n), None, Default::default());
        loop {
            here.left(&mut seen, LOOK).await;
            let (all, now) = { let t = target.clone(); self.aside(move |b| { let all = ipc::left_for(&b.paths, &t, &mut had); (all, had) }).await };
            had = now;
            for (id, cmd, with) in all {
                let (paths, t) = (self.paths.clone(), target.clone());
                self.clone().command(cmd, with, Box::new(move |v| ipc::answer(&paths, &t, &id, v))).await;
            }
        }
    }

    async fn command(self: Arc<Self>, cmd: String, with: Value, tell: Box<dyn FnOnce(Value) + Send>) {
        if let "shutdown" | "restart" = &*cmd {
            self.say(&format!("{} requested via Telegram ({})", py::capitalize(&cmd), self.on.name));
            tell(yes());
            let _ = self.leave.send(if cmd == "restart" { super::AGAIN } else { 0 });
            return
        }
        let (c, w) = (cmd.clone(), with.clone());
        if let Some(got) = self.aside(move |b| b.at_once(&c, &w)).await { return tell(got) }
        let me = self.clone();
        self.meanwhile(async move { tell(me.slowly(&cmd, &with).await) });
    }

    /// Whatever takes no time.
    fn at_once(&self, cmd: &str, with: &Value) -> Option<Value> {
        let who = py::text_or_empty(&with["user_id"]);
        let now = || lock(&self.now);
        let name = self.on.name;
        Some(match cmd {
            c if DISCORD.contains(&c) => json!({ "ok": false, "unsupported": true, "reason": format!("Not supported on {name}.") }),
            "pause" => {
                let paused = { let mut n = now(); n.paused = !n.paused; n.paused };
                self.tell(json!({ "t": "meta", "paused": paused, "cooldown_until": 0 }));
                json!({ "paused": paused })
            }
            "wipe" => { self.engine.wipe(); yes() }
            "pauseuser" => { now().quiet.insert(who); yes() }
            "unpauseuser" => { now().quiet.remove(&who); yes() }
            "ignore_toggle" => { let ignore = !self.is_ignored(&who); self.ignore(&who, ignore); json!({ "ok": true, "ignored": ignore }) }
            "ignore_add" | "ignore_remove" => { self.ignore(&who, cmd == "ignore_add"); yes() }
            "persona_set" | "persona_clear" | "persona_get" => {
                let (persona, d) = (self.cfg_now().0, db::open(&self.paths));
                let done = match cmd {
                    "persona_get" => return Some(json!({ "persona": memory::tone(&d, &persona, &who) })),
                    "persona_set" => memory::set(&d, &persona, &who, memory::TONE, &py::text_or_empty(&with["persona"]), false),
                    _ => memory::unset(&d, &persona, &who, memory::TONE),
                };
                match done { Ok(_) => yes(), Err(e) => no(e.to_string()) }
            }
            "mood_set" => { *lock(&self.engine.mood) = Mood(py::text_or_empty(&with["mood"])); yes() }
            "mood_get" => json!({ "mood": lock(&self.engine.mood).0 }),
            // It looks for itself, each time it answers.
            "instructions_update" | "memory_changed" | "config_update" | "send_error_notification" => yes(),
            "reload" => json!({ "ok": true, "errors": [] }),
            "get_leaderboard" => stats::leaders(&self.paths, self.on, with["filter"].as_str().unwrap_or(""), 20),
            "reply_check" => self.waiting_list(),
            "guilds" if self.on.id != "telegram" => json!({ "ok": true, "guilds": [], "unsupported": true }),
            "relay" if self.phone.is_none() => no("This iMessage account reads through a Mac, not a phone"),
            "cancel_reply" => self.cancel(&who),
            c if c.starts_with("image_") && c != "image_analyse" => return self.picture(c, with),
            _ => return None,
        })
    }

    /// Whatever asks the runner, or a model.
    async fn slowly(self: &Arc<Self>, cmd: &str, with: &Value) -> Value {
        let (name, who) = (self.on.name, py::text_or_empty(&with["user_id"]));
        let text = |k: &str| py::text_or_empty(&with[k]);
        match cmd {
            "get_status" => {
                let night = self.aside(|b| b.quiet_until(&b.cfg_now().1).is_some()).await;
                let mut s = { let (mood, n) = (lock(&self.engine.mood).0.clone(), lock(&self.now)); json!({ "paused": n.paused, "mood": mood, "active_channels": n.names.len(), "ignored_users": n.ignored.len(), "night": night }) };
                // How its connection is: the number it is linked as, or the Mac it reads through.
                let of: &[&str] = match self.on.id { "whatsapp" => &["linked", "number", "name", "live", "since"], "imessage" => &["server", "live", "private_api", "helper", "account", "macos", "bluebubbles"], _ => &[] };
                if self.connected() && !of.is_empty() {
                    let r = self.panel("state", json!({}), 4.0).await;
                    if r["ok"] == true { s[self.on.id] = of.iter().map(|k| (k.to_string(), r[*k].clone())).collect::<Map<_, _>>().into() }
                }
                s
            }
            "relay" => match &self.phone { Some(phone) => self.passed_on(phone, with).await, None => no("") },
            "chat_history" => self.history(&who, py::int(&with["limit"]).filter(|n| *n != 0).unwrap_or(25).clamp(5, 200)).await,
            "guilds" => self.panel("guilds", json!({ "limit": with["limit"] }), 50.0).await,
            "send_message" if self.phone.is_some() => no(super::phone::ONLY_ANSWERS),
            "send_message" => self.send_for(&who, with).await,
            "react" => self.react(&who, with).await,
            "friends_pending" => {
                let r = self.panel("friends", json!({}), 50.0).await;
                let fresh = r["ok"] == true;
                if fresh {
                    lock(&self.now).asking = r["requests"].as_array().into_iter().flatten().filter(|q| py::truthy(&q["name"])).map(|q| json!({
                        "id": py::text(&q["name"]), "username": py::text_or_empty(&q["username"]), "display_name": py::text(&q["name"]), "avatar": py::text_or_empty(&q["avatar"]), "incoming": true, "accept_at": null,
                    })).collect();
                }
                let mut out = json!({ "ok": true, "requests": lock(&self.now).asking });
                if !fresh { out["stale"] = true.into() }
                out
            }
            "friend_accept" | "friend_decline" => {
                if who.is_empty() { return no("which request?") }
                let accept = cmd == "friend_accept";
                let r = self.panel("friend", json!({ "name": who, "accept": accept }), 50.0).await;
                if r["ok"] == true {
                    lock(&self.now).asking.retain(|q| q["id"] != *who);
                    self.say(&format!("{} {who}'s friend request, from the panel", if accept { "Accepted" } else { "Turned down" }));
                }
                json!({ "ok": r["ok"] == true, "reason": py::text_or_empty(&r["reason"]) })
            }
            "friend_add" => {
                let new = text("username");
                let new = new.trim().trim_start_matches('@');
                let apple = self.on.id == "imessage";
                if new.is_empty() { return no(if apple { "Whose number or email?" } else { "Whose username?" }) }
                let r = self.panel("add_friend", json!({ "username": new, "text": text("text") }), 80.0).await;
                if r["ok"] == true { self.say(&if apple { format!("Started a conversation with {new}, from the panel") } else { format!("Added {new} as a friend, from the panel") }) }
                let mut out = json!({ "ok": r["ok"] == true, "reason": py::text_or_empty(&r["reason"]) });
                for k in ["chat", "service", "started"].iter().filter(|_| apple) { if let Some(v) = r.get(k) { out[k] = v.clone() } }
                out
            }
            "wa_state" | "wa_groups" | "wa_group" | "wa_status" | "wa_post_status" | "wa_presence" | "wa_fetch" => {
                if self.on.id != "whatsapp" { return json!({ "ok": false, "unsupported": true, "reason": format!("Not supported on {name}.") }) }
                let op = &cmd[3..];
                let say = match op {
                    "group" | "status" => json!({ "chat": Some(text("chat")).filter(|c| !c.is_empty()).unwrap_or(who) }),
                    "post_status" => json!({ "text": py::cut(&text("text"), 700), "picture": text("picture"), "dry_run": py::truthy(&with["dry_run"]) }),
                    "presence" => json!({ "online": py::truthy(&with["online"]) }),
                    "fetch" => json!({ "url": text("url"), "key": text("key") }),
                    _ => json!({}),
                };
                let mut r = self.panel(op, say, if op == "post_status" { 900.0 } else { 60.0 }).await;
                if op == "post_status" && r["ok"] == true && !py::truthy(&r["dry"]) { self.say("Put up a status on WhatsApp") }
                if let Some(o) = r.as_object_mut() { o.shift_remove("kind"); o.shift_remove("id"); }
                r
            }
            "mc_state" | "mc_tell" | "mc_leave" | "mc_join" | "mc_join_server" => json!({ "ok": false, "unsupported": true, "reason": format!("Not supported on {name}.") }),
            c if FEEDS.contains(&c) => no("Only a TikTok, Instagram, X or Reddit account does that"),
            "reply_user" => self.reply_asked(who).await,
            "reply_all" => {
                let all: Vec<String> = { let n = lock(&self.now); n.names.keys().filter(|c| !n.ignored.contains(*c)).cloned().collect() };
                let mut out = Vec::new();
                for chat in all.into_iter().filter(|c| self.engine.waits(c, c)) {
                    let done = self.reply_to(&chat).await;
                    let mut one = json!({ "id": chat, "name": self.name_now(&chat), "success": done.is_ok() });
                    if let Err(why) = done { one["reason"] = why.into() }
                    out.push(one);
                }
                json!({ "total": out.len(), "results": out })
            }
            "summarize_user" => self.summed_up(&who, with).await,
            "analyse_user" => self.sized_up(&who).await,
            "image_analyse" => self.look_at(with).await,
            _ => no(format!("Unknown command: {cmd}")),
        }
    }

    // ── Who is answered ─────────────────────────────────────────────────────────────────────────────────────────────────
    fn ignore(&self, who: &str, ignore: bool) {
        let (d, t) = (db::open(&self.paths), self.on.table);
        d.run(&if ignore { format!("INSERT OR IGNORE INTO ignored_users{t} (id) VALUES (?)") } else { format!("DELETE FROM ignored_users{t} WHERE id = ?") }, [who]);
        if ignore {
            let job = { let mut n = lock(&self.now); n.ignored.insert(who.into()); n.jobs.remove(who) };
            if !self.drop_replies(who) { self.drop_outgoing(who); }
            if let Some((_, stop)) = job { let _ = stop.send(()); }
            self.state(who, "skipped", None, "you are ignoring them");
        } else {
            let skipped = { let mut n = lock(&self.now); n.ignored.remove(who); n.replies.get(who).is_some_and(|s| s["state"] == "skipped") };
            if skipped { self.no_state(who) }
        }
        self.tell(json!({ "t": "ignored", "uid": who, "ignored": ignore }));
    }

    /// Takes back the replies to a chat that the runner has not sent.
    pub(super) fn drop_replies(&self, chat: &str) -> bool {
        self.change("responses", json!({}), |all| { let all = all.as_object_mut()?; let n = all.len(); all.retain(|_, r| py::text(&r["chat"]) != chat); (all.len() < n).then_some(()) }).is_some()
    }
    pub(super) fn drop_outgoing(&self, chat: &str) -> bool {
        self.change("outgoing", json!([]), |all| { let all = all.as_array_mut()?; let n = all.len(); all.retain(|r| py::text(&r["chat"]) != chat); (all.len() < n).then_some(()) }).is_some()
    }

    fn cancel(&self, who: &str) -> Value {
        let (job, busy) = {
            let mut n = lock(&self.now);
            n.cancelled.insert(who.into(), clock::now());
            (n.jobs.remove(who), n.replies.get(who).is_some_and(|s| s["state"] == "writing" || s["state"] == "cooldown"))
        };
        let stopped = job.is_some_and(|(_, stop)| stop.send(()).is_ok());
        let dropped = self.drop_replies(who) || self.drop_outgoing(who);
        let any = stopped || busy || dropped;
        if any { self.state(who, "skipped", None, "you cancelled the reply") }
        json!({ "ok": true, "stopped": any })
    }

    /// A reply a person asked for, until it is there or they cancel it.
    async fn reply_asked(self: &Arc<Self>, who: String) -> Value {
        let (stop, stopped) = oneshot::channel();
        let turn = { let mut n = lock(&self.now); n.count += 1; let turn = n.count; n.jobs.insert(who.clone(), (turn, stop)); turn };
        let got = tokio::select! { got = self.reply_to(&who) => Some(got), Ok(()) = stopped => None };
        { let mut n = lock(&self.now); if n.jobs.get(&who).is_some_and(|j| j.0 == turn) { n.jobs.remove(&who); } }
        match got {
            Some(Ok(())) => json!({ "success": true, "queued": true }),
            Some(Err(why)) => json!({ "success": false, "reason": why }),
            None => {
                if !self.is_ignored(&who) { self.state(&who, "skipped", None, "you cancelled the reply") }
                json!({ "success": false, "cancelled": true, "reason": "you cancelled the reply" })
            }
        }
    }

    /// Who waits for an answer, and how each reply is coming along.
    fn waiting_list(&self) -> Value {
        let (names, ignored, paused, states) = {
            let (mut n, now) = (lock(&self.now), clock::now());
            // One that has been about to be sent for a quarter of an hour won't be.
            n.replies.retain(|_, s| !(["writing", "cooldown", "sending"].iter().any(|w| s["state"] == *w) && now - s["since"].as_f64().unwrap_or(0.0) > 900.0 && s["eta"].as_f64().unwrap_or(0.0) < now));
            (n.names.clone(), n.ignored.clone(), n.paused, n.replies.clone())
        };
        let theirs = |chat: &str| self.chat(chat).last(12).into_iter().rev().find(|m| m["mine"] != true);
        let mut out: Vec<Value> = Vec::new();
        for (chat, name) in names.iter().filter(|(c, _)| !ignored.contains(*c) && self.engine.waits(c, c)) {
            let talk = self.engine.talk(chat, chat);
            let from = talk.iter().rposition(|t| t["role"] != "user").map_or(0, |i| i + 1);
            let said = short(&talk.last().map(|t| py::text_or_empty(&t["content"])).unwrap_or_default());
            let mut row = json!({ "id": chat, "name": name, "snippet": said, "count": talk.len() - from, "avatar": self.face(chat) });
            if let Some(m) = theirs(chat) { row["ts"] = m["ts"].clone(); row["mid"] = m["mid"].clone(); row["text"] = Some(py::text_or_empty(&m["text"])).filter(|t| !t.is_empty()).unwrap_or(said).into(); }
            if let Some(s) = states.get(chat) { row["state"] = s.clone(); }
            out.push(row);
        }
        for (chat, s) in &states {
            if ignored.contains(chat) || out.iter().any(|r| r["id"] == **chat) { continue }
            let last = theirs(chat);
            let words = last.as_ref().map(|m| py::text_or_empty(&m["text"])).unwrap_or_default();
            let name = Some(self.name(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.clone());
            let mut row = json!({ "id": chat, "name": name, "count": 1, "state": s, "snippet": short(&words), "avatar": self.face(chat) });
            if let Some(m) = last { row["ts"] = m["ts"].clone(); row["mid"] = m["mid"].clone(); row["text"] = words.into(); }
            out.push(row);
        }
        json!({ "users": out, "paused": paused })
    }

    // ── Through the runner ──────────────────────────────────────────────────────────────────────────────────────────────
    async fn history(self: &Arc<Self>, chat: &str, most: i64) -> Value {
        let with = chat.to_string();
        // Nothing to read back from a phone: all it passed on, and every answer, was kept as it went.
        if self.phone.is_some() { return self.aside(move |b| json!({ "ok": true, "messages": b.chat(&with).last(most) })).await }
        let name = self.aside(move |b| b.name(&with)).await;
        let mut r = self.panel("history", json!({ "chat": chat, "name": name }), 50.0).await;
        let with = chat.to_string();
        self.aside(move |b| {
            let ok = r["ok"] == true;
            if ok { let name = b.name_now(&with); let new = b.store(&with, &name, &r["messages"].take()); b.announce(&with, &name, new) }
            let kept = b.chat(&with).last(most);
            if ok { json!({ "ok": true, "messages": kept }) }
            else if kept.is_empty() { why(&r, "could not read it".into()) }
            else { json!({ "ok": true, "messages": kept, "from_log": true, "note": py::text_or_empty(&r["reason"]) }) }
        }).await
    }

    async fn react(self: &Arc<Self>, chat: &str, with: &Value) -> Value {
        let (key, emoji, kind) = (py::text_or_empty(&with["mid"]), py::text_or_empty(&with["emoji"]), self.kind);
        if kind.any && emoji.is_empty() { return no("which emoji?") }
        if !kind.any && !kind.reactions.contains(&&*emoji) { return no(format!("{} only has {}", self.on.name, kind.reactions.join(" "))) }
        let c = chat.to_string();
        let name = self.aside(move |b| b.name(&c)).await;
        let r = self.panel("react", json!({ "chat": chat, "name": name, "key": key, "emoji": emoji, "remove": py::truthy(&with["remove"]) }), 65.0).await;
        if r["ok"] != true { return why(&r, format!("{} did not take it", self.on.name)) }
        let (now, c) = (reactions(&r["reactions"]), chat.to_string());
        self.aside(move |b| {
            if keep::reactions(&b.paths, b.log, &key, &now).is_some() { b.tell(json!({ "t": "reactions", "uid": c, "mid": key, "reactions": now })) }
            json!({ "ok": true, "reactions": now })
        }).await
    }

    /// What a person writes from the panel. The bot's own reply to that chat isn't sent then.
    async fn send_for(self: &Arc<Self>, chat: &str, with: &Value) -> Value {
        let words = py::text_or_empty(&with["text"]);
        let words = py::cut(words.trim(), 2000).to_string();
        let (files, c) = (with["files"].clone(), chat.to_string());
        let put = self.aside(move |b| b.put_down(&files).map(|f| (f, b.name(&c)))).await;
        let (files, name) = match put { Ok(got) => got, Err(why) => return no(why) };
        if words.is_empty() && files.is_empty() { return no("nothing to send") }
        lock(&self.now).by_hand.insert(chat.into(), clock::now());
        let c = chat.to_string();
        let dropped = self.aside(move |b| b.drop_replies(&c)).await;
        let mut r = self.panel("send", json!({ "chat": chat, "text": words, "images": files, "name": name, "reply_to": py::cut(&py::text_or_empty(&with["reply_to"]), 80) }), 150.0).await;
        for f in files { let _ = tokio::fs::remove_file(f).await; }
        if r["ok"] != true { return why(&r, "could not send it".into()) }
        self.engine.said(chat, chat, if words.is_empty() { "[sent a picture]" } else { &words });
        self.say(&format!("You wrote to {} from the panel{}", if name.is_empty() { chat } else { &name }, if dropped { ", so the bot's reply was dropped" } else { "" }));
        let c = chat.to_string();
        self.aside(move |b| {
            let new = b.store(&c, &name, &r["messages"].take());
            b.announce(&c, &name, new);
            let mid = py::text_or_empty(&r["sent"]);
            let at = b.chat(&c).known([&*mid].into_iter()).get(&mid).copied().unwrap_or_else(clock::now);
            let mut out = json!({ "ok": true, "mid": mid, "ts": at, "text": words, "dropped_reply": dropped });
            if !r["replied"].is_null() { out["replied"] = py::truthy(&r["replied"]).into() }
            out
        }).await
    }

    /// The pictures that go with it, as files the runner can read.
    fn put_down(&self, files: &Value) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = Vec::new();
        let mut one = |f: &Value| {
            let name = Some(py::text_or_empty(&f["name"])).filter(|n| !n.is_empty()).unwrap_or("picture.png".into());
            let name = Path::new(&name).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let kind = gallery::ending(&name);
            if !["jpg", "jpeg", "png", "gif", "webp"].contains(&&*kind) { return Err(format!("{name}: {} takes pictures from here", self.on.name)) }
            let data = pictures::unbase64(&py::text_or_empty(&f["data"])).ok_or(format!("{name}: the file could not be read"))?;
            if data.is_empty() || data.len() > FILE { return Err(format!("{name}: empty, or bigger than 8MB")) }
            let to = self.paths.config("temp").join(format!("panel_{:010x}.{kind}", getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
            fs::create_dir_all(self.paths.config("temp")).and_then(|_| fs::write(&to, data)).map_err(|e| format!("{name}: {}", py::os_error(&e)))?;
            out.push(to.to_string_lossy().into());
            Ok(())
        };
        let done = files.as_array().into_iter().flatten().take(4).try_for_each(&mut one);
        if done.is_err() { for f in &out { let _ = fs::remove_file(f); } }
        done.map(|_| out)
    }

    // ── What a model makes of a chat ────────────────────────────────────────────────────────────────────────────────────
    async fn summed_up(self: &Arc<Self>, chat: &str, with: &Value) -> Value {
        let most = py::int(&with["count"]).filter(|n| *n != 0).unwrap_or(20).clamp(5, 100);
        let c = chat.to_string();
        let (persona, name, kept) = self.aside(move |b| (b.cfg_now().0, Some(b.name(&c)).filter(|n| !n.is_empty()).unwrap_or(c.clone()), b.chat(&c).last(most))).await;
        let line = |mine: bool, text: String| (if mine { "Me".to_string() } else { name.clone() }, text);
        let talk = self.engine.talk(chat, chat);
        let mut said: Vec<_> = talk[talk.len().saturating_sub(most as usize)..].iter().filter(|t| py::truthy(&t["content"])).map(|t| line(t["role"] != "user", py::text(&t["content"]))).collect();
        let kept: Vec<_> = kept.iter().filter(|m| !py::text_or_empty(&m["text"]).trim().is_empty()).map(|m| line(m["mine"] == true, py::text(&m["text"]))).collect();
        if kept.len() > said.len() { said = kept }
        if with.get("include_mine").is_some_and(|m| !py::truthy(m)) { said.retain(|(who, _)| who != "Me") }
        if said.is_empty() { return no("Nothing from this chat is kept yet, so there is nothing to read.") }
        let f = For { job: "replies", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        let set = |k: &str, or: &str| Some(py::text_or_empty(&with[k])).filter(|s| !s.is_empty()).unwrap_or(or.into());
        match self.engine.ai.summary(&f, &said, &name, &set("length", "medium"), &set("language", "auto")).await {
            Ok(s) if s.is_empty() => no("The model returned nothing."),
            Ok(s) => json!({ "ok": true, "summary": s, "count": said.len(), "source": "recent", "recent": said[said.len().saturating_sub(4)..].iter().map(|(who, t)| json!({ "mine": who == "Me", "text": py::cut(t, 300) })).collect::<Vec<_>>() }),
            Err(e) => no(py::cut(&e.to_string(), 200)),
        }
    }

    async fn sized_up(self: &Arc<Self>, chat: &str) -> Value {
        let c = chat.to_string();
        let (persona, text, name, kept) = self.aside(move |b| { let persona = b.cfg_now().0; (persona.clone(), personas::text(&b.paths, &persona), Some(b.name(&c)).filter(|n| !n.is_empty()).unwrap_or(c.clone()), b.chat(&c).last(400)) }).await;
        let mut said: Vec<String> = self.engine.talk(chat, chat).iter().filter(|t| t["role"] == "user" && py::truthy(&t["content"])).map(|t| py::text(&t["content"])).collect();
        let kept: Vec<String> = kept.iter().filter(|m| m["mine"] != true).map(|m| py::text_or_empty(&m["text"])).filter(|t| !t.trim().is_empty() && !t.starts_with('[')).collect();
        if kept.len() > said.len() { said = kept }
        if said.is_empty() { return no("Nothing they have written is kept yet.") }
        let how = format!("{text}\n\nSomeone asked you to give your honest read on {name} based on their messages. Stay in character. Give your real unfiltered opinion like you would to a friend. Be casual, funny, and direct. \
            Roast them a bit but also be real about what you actually see. Reference specific things they said to back up your points. Keep it conversational, no bullet points, no formal structure, just talk like yourself. \
            Don't be overly mean but don't sugarcoat either. Max 3-4 short paragraphs.");
        let ask = json!({ "role": "user", "content": format!("Here are their messages: {}", said[said.len().saturating_sub(200)..].join(" | ")) });
        let f = For { job: "replies", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        match self.engine.ai.reply(&f, &how, &[ask], None).await {
            Ok(s) if s.is_empty() => no("AI returned an empty response."),
            Ok(s) => json!({ "ok": true, "profile": s }),
            Err(e) => no(e.to_string()),
        }
    }

    // ── The persona's pictures, for the control bot ─────────────────────────────────────────────────────────────────────
    /// It calls them by their number.
    fn numbered(&self, persona: &str, name: &Value) -> Option<String> {
        let (folder, name) = (personas::pictures(&self.paths, persona), py::text_or_empty(name));
        let digits = !name.is_empty() && name.bytes().all(|c| c.is_ascii_digit());
        if digits && let Some(f) = gallery::names(&folder).into_iter().find(|f| gallery::stem(f) == format!("IMG_{name}")) { return Some(f) }
        gallery::find(&folder, &name, "")
    }

    fn picture(&self, cmd: &str, with: &Value) -> Option<Value> {
        let persona = self.cfg_now().0;
        let missing = || no(format!("Image `{}` not found.", py::text_or_empty(&with["name"])));
        let gone = |names: &[String]| gallery::remove(&self.paths, &persona, names).map_err(|e| py::os_error(&e));
        Some(match cmd {
            "image_setdesc" => {
                let said = py::text_or_empty(&with["description"]);
                if said.trim().is_empty() { return Some(no("Description can't be empty.")) }
                let Some(name) = self.numbered(&persona, &with["name"]) else { return Some(missing()) };
                if let Err(e) = db::describe_picture(&self.paths, &persona, &name, said.trim()) { return Some(no(e.to_string())) }
                self.say(&format!("Description manually set for {name}: {}", py::cut(said.trim(), 80)));
                json!({ "ok": true, "name": name, "description": said.trim() })
            }
            "image_delete" => match self.numbered(&persona, &with["name"]).map(|n| gone(&[n])) { None => missing(), Some(Ok(_)) => yes(), Some(Err(e)) => no(e) },
            "image_delete_multi" => {
                let asked = with["names"].as_array().cloned().unwrap_or_default();
                let found: Vec<(Value, Option<String>)> = asked.into_iter().map(|n| { let f = self.numbered(&persona, &n); (n, f) }).collect();
                let deleted = gone(&found.iter().filter_map(|(_, f)| f.clone()).collect::<Vec<_>>()).unwrap_or_default();
                let (done, failed): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, f)| f.as_ref().is_some_and(|f| deleted.contains(f)));
                let of = |all: Vec<(Value, Option<String>)>| all.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
                json!({ "ok": true, "deleted": of(done), "failed": of(failed) })
            }
            "image_delete_all" => { let all = gallery::names(&personas::pictures(&self.paths, &persona)); let n = all.len();
                match gone(&all).and_then(|_| db::open(&self.paths).try_run("DELETE FROM pictures WHERE persona = ?", [&persona]).map_err(|e| e.to_string())) { Ok(_) => json!({ "ok": true, "count": n }), Err(e) => no(e) } }
            _ => return None,
        })
    }

    async fn look_at(self: &Arc<Self>, with: &Value) -> Value {
        let (name, given) = (py::text_or_empty(&with["name"]), py::text_or_empty(&with["b64"]));
        if !gallery::plain(&name) { return no(format!("Image file not found: {name}")) }
        let n = name.clone();
        let read = self.aside(move |b| {
            let persona = b.cfg_now().0;
            let path = personas::pictures(&b.paths, &persona).join(&n);
            if !given.is_empty() && !path.exists() {
                let data = pictures::unbase64(&given).ok_or("the picture could not be read")?;
                fs::create_dir_all(personas::pictures(&b.paths, &persona)).and_then(|_| fs::write(&path, data)).map_err(|e| py::os_error(&e))?;
            }
            let data = fs::read(&path).map_err(|_| format!("Image file not found: {n}"))?;
            Ok::<_, String>((persona, pictures::to_look_at(&n, &data)?))
        }).await;
        let (persona, data) = match read { Ok(got) => got, Err(why) => return no(why) };
        self.say(&format!("Analysing image: {name}"));
        let f = For { job: "vision", persona: &persona, account: &self.id, chat: "", hurry: false, first: None, turn: 0 };
        let ask = pictures::with_picture(captions::PICTURE, &data);
        let said = match self.engine.ai.chat(&f, &[ask], Some(captions::ROOM), Map::from_iter([("reasoning_effort".into(), "none".into())])).await { Ok(s) => captions::clean(&s.text), Err(e) => { self.wrong("image_analyse", &e.to_string()); return no(e.to_string()) } };
        if said.is_empty() { return no("The model answered with nothing.") }
        let (n, s) = (name, said.clone());
        match self.aside(move |b| db::describe_picture(&b.paths, &persona, &n, &s)).await { Ok(()) => json!({ "ok": true, "description": said }), Err(e) => no(e.to_string()) }
    }

    /// Something only a person can do: a puzzle, or a code. Said where they will see it.
    pub(super) async fn attention(self: &Arc<Self>, what: &str) {
        let name = self.on.name;
        let (title, text) = match what {
            "captcha" => ("Needs you", format!("{name} put up a check (a puzzle). Solve it in the {name} window.")),
            "code" => ("Needs a code", format!("{name} sent a code to the account's email or phone. Type it on the Accounts page.")),
            "verify" => ("Needs you", format!("{name} wants its email check done. Finish it in the {name} window.")),
            _ => return,
        };
        self.tell(json!({ "t": "attention", "what": what }));
        self.aside(move |b| {
            if !get(&b.cfg_now().1, "notifications.telegram_error_notifications").is_some_and(py::truthy) { return }
            ipc::leave(&b.paths, &b.on.target(b.n), "send_error_notification", json!({ "title": format!("[{}] {title}", b.on.name), "detail": text }));
        }).await;
    }
}
