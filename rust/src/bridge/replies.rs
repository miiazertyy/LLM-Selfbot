//! What came in, one after the other, and what is said to it.
use super::{Bridge, LOOK};
use crate::{ai::For, clock, config, db, engine::{Message, Reply, With}, gallery::{ending, lock}, health::program, manner::touched_up, pictures, py, sound::Sound, speech, touches, videos, watching};
use serde_json::{Map, Value, json};
use std::{ffi::OsStr, fs, path::{Path, PathBuf}, sync::Arc, time::{Duration, SystemTime}};
use tokio::time::timeout;

/// Older than this when it is seen first, it isn't answered any more.
const OLD: f64 = 300.0;

impl Bridge {
    pub(super) async fn replies(self: Arc<Self>) {
        self.say(&format!("{} bridge started, polling for messages", self.on.name));
        let mut seen = None;
        loop {
            // The runner says when it left something. The file is looked at as well, less often while the runner is there.
            let _ = timeout(Duration::from_secs_f64(if self.connected() || self.phone.is_some() { LOOK * 5.0 } else { LOOK }), self.came.notified()).await;
            let now = self.changed("incoming");
            if now == seen { continue }
            seen = now;
            let new = self.aside(|b| b.unanswered(b.read("incoming"))).await;
            if new.is_empty() { continue }
            for one in new {
                let id = py::text_or_empty(&one["id"]);
                self.about(&id, &one).await;
                self.phone_can_go(&id);
                self.aside(move |b| b.done(id)).await;
            }
            self.aside(|b| b.change("incoming", json!([]), |all| { *all = b.unanswered(all.take()).into(); Some(()) })).await;
        }
    }

    /// When a file was last written, and how long it is.
    fn changed(&self, what: &str) -> Option<(SystemTime, u64)> { fs::metadata(self.file(what)).ok().and_then(|m| Some((m.modified().ok()?, m.len()))) }

    fn unanswered(&self, all: Value) -> Vec<Value> {
        let Value::Array(all) = all else { return Vec::new() };
        let now = lock(&self.now);
        all.into_iter().filter(|m| m.is_object() && !now.done.contains(&py::text_or_empty(&m["id"]))).collect()
    }

    fn done(&self, id: String) {
        let all = {
            let mut now = lock(&self.now);
            if !now.done.contains(&id) { now.done.push_back(id) }
            while now.done.len() > 500 { now.done.pop_front(); }
            json!(now.done)
        };
        self.write("processed", &all);
    }

    /// One message, from what to make of it to what it is answered.
    async fn about(self: &Arc<Self>, id: &str, e: &Value) {
        if self.is_public(e) { return }
        let who = py::text_or_empty(&e["user_id"]);
        let name = e["user_name"].as_str().unwrap_or("unknown").to_string();
        let chat = e.get("channel_id").map_or(who.clone(), py::text);
        let at = py::float(&e["ts"]).unwrap_or_else(clock::now);
        let mut text = e["content"].as_str().unwrap_or("").trim().to_string();
        {
            let mut now = lock(&self.now);
            if !who.is_empty() { now.names.insert(who.clone(), name.clone()); }
            match e.get("photo").map(py::truthy) { Some(true) => { now.photos.insert(chat.clone()); } Some(false) => { now.photos.remove(&chat); } None => {} }
        }
        if self.kind.system.contains(&&*name.trim().to_lowercase()) { return }

        // The runner has turned the call down already.
        if py::truthy(&e["call"]) {
            let not = { let n = lock(&self.now); n.paused || n.ignored.contains(&who) || n.quiet.contains(&who) };
            if !not && let Some(words) = self.excuse_for(&chat, &name).await { self.answer(id, &chat, &name, [&words, ""], &Reply::default(), e).await }
            return
        }

        let mut picture = match e["image_url"].as_str() { Some(url) if url.starts_with("file://") => self.shown(url).await, url => url.filter(|u| !u.is_empty()).map(String::from) };
        if let Some(said) = match e["audio_url"].as_str() { Some(url) => self.heard(url, &chat, &name).await, None => None } { text = format!("{text} [voice message: {said}]").trim().into() }
        // The video itself, or what could be taken of it from the page. One that would not play has its still to go by.
        if let Some((note, seen)) = self.watched(e, &chat).await && (seen || picture.is_none()) {
            text = format!("{text}\n{note}").trim().into();
            picture = None;
        }
        if text.is_empty() && picture.is_none() { return }

        let age = clock::now() - at;
        if age > OLD {
            self.say(&format!("Skipping stale message from {name} ({}s old)", age as i64));
            return self.state(&chat, "skipped", None, "it was already old when the bot saw it")
        }
        let (ignored, paused, quiet) = { let n = lock(&self.now); (n.ignored.contains(&who), n.paused, n.quiet.contains(&who)) };
        if ignored { return }
        let kept = if text.is_empty() { self.kind.photo } else { &text };
        if paused || quiet {
            self.engine.heard(&who, &chat, kept);
            self.say(&format!("Paused - recorded message from {name} for later /reply"));
            if quiet { self.state(&chat, "skipped", None, "you paused replies to them") }
            return
        }
        let cfg = self.cfg().await.1;
        let skip = config::get(&cfg, "bot.ignore_chance").and_then(py::float).unwrap_or(0.0);
        if skip > 0.0 && self.roll() < skip {
            self.engine.heard(&who, &chat, kept);
            self.say(&format!("Ignored message from {name} (chance skip)"));
            return self.state(&chat, "skipped", None, "left unanswered on purpose (the ignore chance)")
        }

        self.seed(&chat, at).await;
        let (me, to) = (Arc::downgrade(self), chat.clone());
        let looking = move |what: &str| if let Some(b) = me.upgrade() { b.state(&to, if what.is_empty() { "writing" } else { "looking" }, None, what) };
        // What iMessage can do: everything through a Mac, only words through a phone.
        let apple = |what: &str| self.on.id == "imessage" && self.phone.is_none() && config::get(&cfg, &format!("imessage.{what}")).is_none_or(py::truthy);
        let taps = (apple("tapbacks") || py::truthy(&e["tapbacks"])) && py::truthy(&e["react_to"]);
        // What is known of them there, and something to send if they ask for that.
        let (known, send) = if py::truthy(&e["group"]) { (String::new(), None) } else { (self.known(&chat).await, self.to_send(&chat, &text).await) };
        let context = [&*known, send.as_ref().map_or("", |s| &s.1)].into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>().join("\n");
        let cover = py::truthy(&e["cover"]) && picture.is_some();
        let m = Message {
            on: self.on, who: who.clone(), name: name.clone(), channel: chat.clone(), text: text.clone(), picture, private: !py::truthy(&e["group"]), waited: age,
            with: With { account: Some(self.n.into()), context, looking: Some(Arc::new(looking)), tapbacks: self.kind.reactions.iter().filter(|_| taps).map(|r| r.to_string()).collect(), effects: apple("effects"), no_web: py::truthy(&e["relay"]), cover, no_pictures: self.no_pictures(&chat), ..With::default() },
        };
        self.quote(&format!("{name} in #{0} DM ({0})", self.on.name), &text);
        let began = clock::now();
        if !text.is_empty() { let (to, text) = (chat.clone(), text.clone()); self.aside(move |b| b.waits(&to, &text)).await }
        self.state(&chat, "writing", None, "");
        let got = { let _turn = self.turn(&chat).await; self.engine.reply(&m).await };
        let reply = match got {
            Ok(Some(reply)) => reply,
            // One that won't load is for its owner to put right, and said where they look.
            none => {
                if !self.is_ignored(&chat) { self.say(&format!("No response generated for {name}")); self.state(&chat, "failed", None, none.as_ref().err().map_or("no reply was generated, see the log", |why| why)) }
                return
            }
        };
        if self.held_back(&chat, &name, began) { return }
        if reply.text.is_empty() {
            let Some(react) = &reply.react else { return };
            self.rest(self.between(2.0, 6.0)).await;
            self.hands_over(&chat, &cfg).await;
            self.answer(id, &chat, &name, ["", ""], &reply, e).await;
            self.quote(&format!("Responding to {name}"), &format!("[tapback only] {react}"));
        } else {
            let words = self.touched_up(&reply.text, &cfg);
            // It sees the typo in half of them, and puts it right.
            let plain = if apple("fix_typos") || py::truthy(&e["typos"]) { touched_up(&reply.text, 0.0, &mut lock(&self.dice)) } else { words.clone() };
            let fixed = if plain != words && self.roll() < 0.5 { plain } else { String::new() };
            self.quote(&format!("Responding to {name}"), &words);
            // As long as somebody takes to get to it.
            let mut think = self.between(3.0, 10.0);
            if self.roll() < 0.12 { think += self.between(20.0, 90.0) }
            // Its request waits.
            if self.phone.is_some() { think = think.min(self.between(1.5, 4.5)) }
            self.state(&chat, "cooldown", Some(clock::now() + think * self.pace), "");
            self.rest(think).await;
            if self.held_back(&chat, &name, began) { return }
            self.hands_over(&chat, &cfg).await;
            match self.spoken(&chat, &words, &text, e).await {
                Some((file, secs)) => {
                    self.leave(&chat, "", json!({ "voice": file.to_string_lossy(), "seconds": secs })).await;
                    self.say(&format!("Sending {name} a voice note ({}s)", secs.round_ties_even()));
                }
                None => self.answer(id, &chat, &name, [&words, &fixed], &reply, e).await,
            }
            self.send_picture(&chat, &reply).await;
            if let Some((one, _)) = &send { self.sends_a_clip(&chat, &name, one).await }
        }
    }
    /// Said before it is left to be sent: where that is done at once, it would come after the end of it, and stay there.
    async fn hands_over(self: &Arc<Self>, chat: &str, cfg: &Arc<Value>) { let (with, cfg) = (chat.to_string(), cfg.clone()); self.aside(move |b| b.handed_over(&with, &cfg)).await }

    /// Its turn with this chat, when there is one of the three free.
    pub(super) async fn turn(&self, chat: &str) -> (tokio::sync::OwnedMutexGuard<()>, tokio::sync::SemaphorePermit<'_>) {
        let door = lock(&self.doors).entry(chat.into()).or_default().clone();
        (door.lock_owned().await, self.slots.acquire().await.expect("never closed"))
    }

    /// Whether none can be sent there.
    fn no_pictures(&self, chat: &str) -> bool { self.phone.is_some() || self.on.id == "tiktok" && !lock(&self.now).photos.contains(chat) }

    pub(super) fn is_ignored(&self, chat: &str) -> bool { lock(&self.now).ignored.contains(chat) }

    pub(super) fn touched_up(&self, text: &str, cfg: &Value) -> String {
        touched_up(text, config::get(cfg, "bot.typo_chance").and_then(py::float).unwrap_or(0.03), &mut lock(&self.dice))
    }

    /// A reply that isn't wanted any more: cancelled, answered by a person, or to someone it doesn't answer now.
    fn held_back(&self, chat: &str, name: &str, began: f64) -> bool {
        let (cancelled, ignored, by_hand) = { let n = lock(&self.now); (n.cancelled.get(chat).is_some_and(|t| *t >= began), n.ignored.contains(chat), n.by_hand.get(chat).is_some_and(|t| *t >= began)) };
        if cancelled {
            self.say(&format!("Reply to {name} cancelled from the panel, not sent"));
            self.state(chat, "skipped", None, "you cancelled the reply");
        } else if ignored {
            self.say(&format!("Not sending the reply to {name}: the bot was turned off for them"));
        } else if by_hand {
            self.say(&format!("Not sending the reply to {name}: you answered them yourself"));
            self.state(chat, "skipped", None, "you answered them yourself");
        }
        cancelled || ignored || by_hand
    }

    /// Left for the runner to send.
    async fn answer(self: &Arc<Self>, id: &str, chat: &str, name: &str, [words, fixed]: [&str; 2], reply: &Reply, e: &Value) {
        if let Some(phone) = &self.phone { return self.for_the_phone(phone, id, words) }
        let mut one = Map::from_iter([("text".into(), words.into()), ("chat".into(), chat.into()), ("name".into(), name.into())]);
        if let Some(r) = &reply.react { one.insert("react".into(), r.clone().into()); one.insert("react_to".into(), py::text_or_empty(&e["react_to"]).into()); }
        if let Some(how) = &reply.effect { one.insert("effect".into(), how.clone().into()); }
        if !fixed.is_empty() { one.insert("fixed".into(), fixed.into()); }
        let id = id.to_string();
        self.aside(move |b| b.change("responses", json!({}), |all| { all[id] = one.into(); Some(()) })).await;
        self.poke("response");
    }

    /// Something to say that answers no message in particular.
    pub(super) async fn send_on_its_own(self: &Arc<Self>, chat: &str, words: &str, picture: Option<&Path>) {
        self.leave(chat, words, picture.map_or(Value::Null, |f| json!({ "image": f.to_string_lossy() }))).await
    }

    async fn leave(self: &Arc<Self>, chat: &str, words: &str, with: Value) {
        if self.phone.is_some() { return self.say(&format!("[iMessage] Not sent to {}: through the iPhone it only answers", Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into()))) }
        let mut one = json!({ "id": format!("{:016x}{:016x}", getrandom::u64().unwrap_or(0), getrandom::u64().unwrap_or(0)), "chat": chat, "name": Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into()), "message": words, "ts": clock::now() });
        if let (Some(one), Value::Object(with)) = (one.as_object_mut(), with) { one.extend(with) }
        self.aside(move |b| b.change("outgoing", json!([]), |all| { all.as_array_mut()?.push(one); Some(()) })).await;
        self.go.notify_one();
    }

    pub(super) async fn send_picture(self: &Arc<Self>, chat: &str, reply: &Reply) {
        let Some(f) = &reply.picture else { return };
        let f = &self.touched(chat, reply, f).await;
        self.send_on_its_own(chat, "", Some(f)).await;
        let name = Some(self.name_now(chat)).filter(|n| !n.is_empty()).unwrap_or(chat.into());
        self.say(&format!("Queued picture send to {name}: {}", f.display()));
    }

    /// The picture with what the AI chooses to put on it, on the accounts that may (bot.pictures.touches).
    async fn touched(self: &Arc<Self>, chat: &str, reply: &Reply, picture: &Path) -> PathBuf {
        let (persona, cfg) = self.cfg().await;
        let set = touches::set(&cfg);
        if !set.accounts.contains(&self.id) || set.kinds.is_empty() || self.roll() >= set.chance { return picture.into() }
        let (file, who) = (picture.file_name().unwrap_or_default().to_string_lossy().into_owned(), persona.clone());
        let shows = self.aside(move |b| db::pictures(&db::open(&b.paths), &who).remove(&file).unwrap_or_default().description).await;
        let talk = self.engine.talk(chat, chat);
        let recent: Vec<String> = talk[talk.len().saturating_sub(8)..].iter().filter_map(|t| Some(format!("{}: {}", if t["role"] == "user" { "them" } else { "me" }, t["content"].as_str().filter(|c| !c.is_empty())?))).collect();
        let (name, language) = (self.name_now(chat), self.engine.speaks(chat).unwrap_or("en".into()));
        let f = For { job: "small", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        let about = touches::About { shows: &shows, recent: &recent, reply: &reply.text, language: &language, name: &name, on: self.on.name };
        touches::copy(&self.engine.ai, &cfg, &f, picture, &about, |line| self.say(line)).await
    }

    /// What was said before it began to listen, the first time somebody writes.
    pub(super) async fn seed(self: &Arc<Self>, chat: &str, before: f64) {
        if !self.engine.talk(chat, chat).is_empty() { return }
        let with = chat.to_string();
        let mut said = self.aside(move |b| b.chat(&with).talk(before + 1.0, crate::engine::MOST as i64)).await;
        while said.last().is_some_and(|t| t["role"] == "user") { said.pop(); }
        if said.is_empty() { return }
        self.say(&format!("Picked up {} earlier turns of the conversation before replying", said.len()));
        self.engine.seed(chat, chat, said);
    }

    /// A picture they sent, as models take it.
    async fn shown(&self, url: &str) -> Option<String> {
        let path = url["file://".len()..].to_string();
        let kind = match &*ending(&path) { "png" => "png", "gif" => "gif", "webp" => "webp", _ => "jpeg" };
        match tokio::fs::read(&path).await {
            Ok(data) => Some(pictures::url(kind, &data)),
            Err(e) => { self.wrong(&format!("{} image read error", self.on.name), &format!("{}: {}", py::os_error(&e), py::repr(&path.into()))); None }
        }
    }

    /// What they say in a voice message.
    async fn heard(self: &Arc<Self>, url: &str, chat: &str, name: &str) -> Option<String> {
        let path = url.strip_prefix("file://")?;
        let data = match tokio::fs::read(path).await { Ok(d) => d, Err(e) => { self.wrong(&format!("{} voice read error", self.on.name), &format!("{}: {}", py::os_error(&e), py::repr(&path.into()))); return None } };
        let persona = self.cfg().await.0;
        let f = For { job: "stt", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        let said = self.engine.ai.transcribe(&f, data, &Path::new(path).file_name()?.to_string_lossy()).await;
        if said.is_empty() { return None }
        self.say(&format!("Transcribed voice from {name}: {said}"));
        Some(said)
    }

    /// What happens in a video they sent, for the model, and whether it was seen.
    async fn watched(self: &Arc<Self>, e: &Value, chat: &str) -> Option<(String, bool)> {
        let there = |v: &Value| v.as_str().and_then(|url| url.strip_prefix("file://")).map(PathBuf::from);
        let (file, frames) = (there(&e["video_url"]), e["frames"].as_array().into_iter().flatten().filter_map(there).collect::<Vec<_>>());
        if file.is_none() && frames.is_empty() { return None }
        let (persona, cfg) = self.cfg().await;
        let f = For { job: "vision", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        watching::watched(&self.engine.ai, &f, &cfg, file.as_deref(), frames, &|what| self.say(what)).await
    }

    /// Why a call isn't taken, in its words.
    pub(super) async fn excuse_for(self: &Arc<Self>, chat: &str, name: &str) -> Option<String> {
        let words = { let _turn = self.turn(chat).await; self.engine.excuse(chat, name, self.on.name).await }?;
        let words = self.touched_up(&words, &self.cfg().await.1);
        self.say(&format!("Declined call from {name} → {words}"));
        Some(words)
    }

    /// Its answer as a voice message, where there are some and they asked for one: the file, and how long it is.
    async fn spoken(self: &Arc<Self>, chat: &str, words: &str, asked: &str, e: &Value) -> Option<(PathBuf, f64)> {
        if !py::truthy(&e["voice"]) || !speech::wants_a_voice(asked) { return None }
        let persona = self.cfg().await.0;
        let f = For { job: "tts", persona: &persona, account: &self.id, chat, hurry: false, first: None, turn: 0 };
        let all = self.engine.ai.note(&f, &words.replace(['\u{2014}', '\u{2013}'], "")).await?;
        self.aside(move |b| {
            let name = |end: &str| b.paths.config("temp").join(format!("{}_{}_voice_{:010x}.{end}", b.on.target, b.n, getrandom::u64().unwrap_or(0) & 0xff_ffff_ffff));
            let said = all.iter().filter_map(|w| Sound::from_wav(w).ok()).reduce(Sound::then)?;
            let secs = (said.pcm.len() as f64 / 0.2 / said.rate.max(1) as f64).round_ties_even() / 10.0;
            fs::create_dir_all(b.paths.config("temp")).ok()?;
            // Instagram's page gets it through a microphone that isn't one.
            if b.on.id == "instagram" { let to = name("wav"); return fs::write(&to, said.wav()).is_ok().then_some((to, secs)) }
            // On iMessage an MP3, which BlueBubbles makes Apple's own on the Mac.
            let apple = b.on.id == "imessage";
            let Some(ffmpeg) = program(&b.paths, "ffmpeg") else {
                if apple { b.say("No ffmpeg on this computer (System page), so the reply goes as words, not a voice message") }
                else { b.wrong(&format!("{} voice note", b.on.name), "ffmpeg not found, install it from the System page or add it to PATH") }
                return None
            };
            let (end, how): (_, &[&str]) = if apple { ("mp3", &["-codec:a", "libmp3lame", "-b:a", "64k", "-ac", "1"]) } else { ("ogg", &["-c:a", "libopus", "-b:a", "64k", "-f", "ogg"]) };
            let (wav, to) = (videos::Aside::new(&b.paths, "wav").ok()?, name(end));
            fs::write(&wav.0, said.wav()).ok()?;
            let args = ["-y", "-i"].map(OsStr::new).into_iter().chain([wav.0.as_os_str()]).chain(how.iter().map(OsStr::new)).chain([to.as_os_str()]);
            let made = videos::run(&ffmpeg, args, 60).is_some_and(|(fine, _)| fine);
            if !made { b.wrong(&format!("{} voice note", b.on.name), "ffmpeg could not make it") }
            made.then_some((to, secs))
        }).await
    }

    /// Writes one to a chat that waits for it: what they said since, or what is kept of that. Err: why not.
    pub(super) async fn reply_to(self: &Arc<Self>, chat: &str) -> Result<(), String> {
        if self.phone.is_some() { return Err(super::phone::ONLY_ANSWERS.into()) }
        let with = chat.to_string();
        let (name, cfg) = self.aside(move |b| (Some(b.name(&with)).filter(|n| !n.is_empty()).unwrap_or(with), b.cfg_now().1)).await;
        let got = {
            let _turn = self.turn(chat).await;
            let mut said = self.engine.waiting(chat, chat);
            if said.is_empty() {
                let with = chat.to_string();
                said = self.aside(move |b| b.kept_unanswered(&with)).await;
                if !said.is_empty() { self.seed(chat, clock::now()).await }
            }
            if said.is_empty() { return Err("no unanswered message found".into()) }
            self.state(chat, "writing", None, "");
            let m = Message { on: self.on, who: chat.into(), name: name.clone(), channel: chat.into(), text: said, picture: None, private: true, waited: 0.0, with: With { account: Some(self.n.into()), no_pictures: self.no_pictures(chat), ..With::default() } };
            self.engine.reply(&m).await
        };
        let reply = match got {
            Ok(Some(r)) if !r.text.is_empty() => r,
            Ok(_) => { self.state(chat, "failed", None, "no reply was generated, see the log"); return Err("couldn't generate response".into()) }
            Err(why) => { self.state(chat, "failed", None, &why); return Err(why) }
        };
        self.hands_over(chat, &cfg).await;
        self.send_on_its_own(chat, &self.touched_up(&reply.text, &cfg), None).await;
        self.send_picture(chat, &reply).await;
        self.say(&format!("Queued /reply to {name}"));
        Ok(())
    }

    /// What they wrote since the account's last word, of what is kept.
    fn kept_unanswered(&self, chat: &str) -> String {
        let all = self.chat(chat).last(30);
        let from = all.iter().rposition(|m| m["mine"] == true).map_or(0, |i| i + 1);
        let said: Vec<&str> = all[from..].iter().filter(|m| !py::truthy(&m["deleted"])).filter_map(|m| m["text"].as_str().map(str::trim).filter(|t| !t.is_empty())).collect();
        said[said.len().saturating_sub(8)..].join("\n")
    }
}
