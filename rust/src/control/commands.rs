//! What each command of the control bot does. The words are app/telegram_bot/telegram_controller.py's.
use super::{As, Control, Did, GROUPS, Msg, On, Quiet, SOCIALS, api::{MOST, buttons, escaped, marked, plain}, named, social};
use crate::{config, db, gallery::lock, paths::write_whole, people, personas, py, yaml};
use serde_json::{Value, json};
use std::{fs, sync::{Arc, LazyLock}, time::{Duration, Instant}};
use regex_lite::Regex;

const LATE: &str = "⚠️ LLMSelfbot didn't respond in time.";
const SENT: &str = "⚠️ Command sent to selfbot.";
const NOBODY: &str = "❌ Invalid user ID.";
const RULE: &str = "`─────────────────────────────`";

fn on_off(v: &Value, yes: &'static str, no: &'static str) -> &'static str { if py::truthy(v) { yes } else { no } }
fn why(v: &Value, other: &str) -> String { v.get("reason").map_or(other.into(), py::text) }
/// A part of an answer, or something else when it isn't in there.
fn or(v: &Value, k: &str, other: &str) -> String { v.get(k).map_or(other.into(), py::text) }

impl Control {
    pub(super) async fn command(self: Arc<Self>, m: &Msg, cmd: &str, args: &[&str]) -> Did {
        const ALL: &[&str] = &["start", "account", "ping", "pause", "pauseuser", "unpauseuser", "wipe", "persona", "analyse", "analyze", "reply", "response", "config", "getconfig", "setconfig", "prompt",
            "instructions", "getinstructions", "getdb", "reload", "update", "mood", "ignore", "status", "setstatus", "bio", "pfp", "banner", "toggledm", "togglegc", "toggleserver", "toggleactive", "join", "leave",
            "autojoin", "call", "hangup", "imagels", "imagelist", "imagedownload", "imagedl", "imagedelete", "imagedesc", "imagedeleteall", "imageupload", "leaderboard", "addfriend", "visit", "foryou", "reels",
            "story", "note", "mc", "restart", "shutdown", "clear", "help"];
        if !ALL.contains(&cmd) { return Ok(()) }
        // A picture is nobody else's business at all.
        if cmd == "imageupload" { return if m.v["from"]["id"].as_i64() == Some(self.owner) { self.upload(m).await } else { Ok(()) } }
        if !self.owners(m).await? { return Ok(()) }
        let (on, rest) = (self.on(), args.join(" "));
        let label = self.label(on);
        match cmd {
            "start" | "help" => self.help(m, args.first().copied()).await,
            "account" => self.account(m, args.first().copied()).await,
            "ping" => {
                let began = Instant::now();
                let id = self.answer(m, "🟢 Controller is running, measuring latency...", As::Words).await?;
                self.edit(m, id, format!("🟢 Controller is running.\nLatency: `{} ms`", began.elapsed().as_millis()), As::Markdown, None).await
            }
            "status" => self.status(m, on, &label).await,
            "config" => self.config(m, on, &label, args).await,
            "getconfig" => self.hand_over(m, self.paths.config("config.yaml"), "config.yaml", "📄 config.yaml").await,
            "getinstructions" => { let path = self.away(|c| personas::text_path(&c.paths, &c.persona())).await; self.hand_over(m, path, "instructions.txt", "📝 instructions.txt").await }
            "getdb" => {
                // What is still beside it goes into the file first.
                self.away(|c| { let _ = db::open(&c.paths).try_rows("PRAGMA wal_checkpoint(PASSIVE)", (), |_| Ok(())); }).await;
                self.hand_over(m, self.paths.config("bot_data.db"), "bot_data.db", "🗄️ bot_data.db").await
            }
            "setconfig" => self.tell(m, "📎 Send the new config.yaml as a file, and it is put in place.").await,
            "instructions" => self.tell(m, "📎 Send the new instructions as a .txt file, and they are put in place.").await,
            "prompt" => self.prompt(m, on, args, &rest).await,
            "leaderboard" => self.leaderboard(m, on, &label, args.first().copied()).await,
            "clear" => self.clear(m).await,
            "imagels" | "imagelist" => self.browse(m).await,
            "imagedownload" | "imagedl" => self.download(m, args.first().copied()).await,
            "imagedelete" => self.delete(m, on, &label, args, &rest).await,
            "imagedesc" => self.describe(m, on, &label, args).await,
            "imagedeleteall" => match self.ask(on, "image_delete_all", json!({}), 10).await {
                Some(v) => self.tell(m, format!("{label}✅ Deleted all {} image(s).", or(&v, "count", "?"))).await,
                None => self.tell(m, format!("{label}⚠️ Command sent, selfbot did not respond in time.")).await,
            },
            "mood" => self.mood(m, on, &label, args.first().copied()).await,
            "pause" => match self.ask(on, "pause", json!({}), 10).await {
                Some(v) => self.tell(m, format!("{label}{} - AI responses are now {}.", on_off(&v["paused"], "⏸️ Paused", "▶️ Unpaused"), on_off(&v["paused"], "paused", "active"))).await,
                None => self.tell(m, format!("{label}⚠️ Command sent, but selfbot didn't respond.\nMake sure the account is running.")).await,
            },
            "wipe" => { let got = self.ask(on, "wipe", json!({}), 10).await; self.tell(m, format!("{label}{}", if got.is_some() { "🗑️ Conversation history wiped." } else { "⚠️ Command sent. LLMSelfbot will wipe on next poll." })).await }
            "ignore" | "pauseuser" | "unpauseuser" => self.leaves_alone(m, on, &label, cmd, args.first().copied()).await,
            "persona" => self.persona(m, on, &label, args).await,
            "analyse" | "analyze" => self.analyse(m, on, &label, args.first().copied()).await,
            "reply" | "response" => self.reply(m, on, &label, args.first().copied()).await,
            "toggledm" => self.toggle(m, on, &label, ("Toggling DMs (Snapchat is DM-only)", "toggle_dm", "allow_dm"), "DMs are now", ["✅ allowed", "❌ disallowed"]).await,
            "togglegc" => self.toggle(m, on, &label, ("Group chat toggle", "toggle_gc", "allow_gc"), "Group chats are now", ["✅ allowed", "❌ disallowed"]).await,
            "toggleserver" => self.toggle(m, on, &label, ("Server toggle", "toggle_server", "allow_server"), "Server responses are now", ["✅ enabled", "❌ disabled"]).await,
            "toggleactive" => {
                if self.only_discord(m, on, "Channel toggle").await? { return Ok(()) }
                let Some(id) = args.first() else { return self.tell(m, "Usage: /toggleactive <channel_id>").await };
                let Ok(id) = id.parse::<i64>() else { return self.tell(m, "❌ Invalid channel ID.").await };
                match self.ask(on, "toggle_active", json!({ "channel_id": id }), 10).await {
                    Some(v) => self.answer(m, format!("{label}Channel `{id}` is now {}.", on_off(&v["active"], "✅ active", "❌ inactive")), As::Markdown).await.map(|_| ()),
                    None => self.tell(m, format!("{label}{SENT}")).await,
                }
            }
            "join" | "leave" | "autojoin" | "call" | "hangup" => self.voice(m, on, &label, cmd, args, &rest).await,
            "setstatus" => self.set_status(m, on, &label, args, rest).await,
            "bio" => {
                if self.only_discord(m, on, "Profile bio").await? { return Ok(()) }
                let got = self.ask(on, "set_bio", json!({ "text": rest }), 10).await;
                self.outcome(m, &label, got, if rest.is_empty() { "Bio cleared." } else { "Bio updated." }).await
            }
            "pfp" | "banner" => self.face(m, on, &label, cmd, args.first().copied()).await,
            "addfriend" => {
                if self.only_discord(m, on, "Friend requests").await? { return Ok(()) }
                let Some(id) = args.first() else { return self.tell(m, "Usage: /addfriend <discord_user_id>").await };
                let Ok(id) = id.parse::<i64>() else { return self.tell(m, NOBODY).await };
                let id_ = json!({ "user_id": id });
                self.answer(m, format!("{label}⏳ Sending friend request to `{id}`..."), As::Markdown).await?;
                match self.ask(on, "add_friend", id_, 15).await {
                    Some(v) if v["ok"] == true => self.answer(m, format!("{label}✅ Friend request sent to `{id}`."), As::Markdown).await.map(|_| ()),
                    got => self.outcome(m, &label, got, "").await,
                }
            }
            "visit" => self.visit(m, on, &label, args.first().copied()).await,
            "foryou" => { if self.only(m, on, "tiktok", "For You").await? { return Ok(()) } self.does(m, on, "tiktok_foryou", json!({}), 80, "Scrolling For You for a few minutes.").await }
            "reels" => { if self.only(m, on, "instagram", "Reels").await? { return Ok(()) } self.does(m, on, "insta_reels", json!({}), 80, "Scrolling Reels for a few minutes.").await }
            "story" => self.story(m, on, args).await,
            "note" => {
                if self.only(m, on, "instagram", "Notes").await? { return Ok(()) }
                let text = py::cut(&rest, 60);
                self.does(m, on, "insta_note", json!({ "text": text }), 70, &if text.is_empty() { "Note set.".into() } else { format!("Note set: {text}") }).await
            }
            "mc" => self.minecraft(m, on, &label, args).await,
            "reload" => {
                self.tell(m, format!("{label}⏳ Reloading... (waiting up to 15s)")).await?;
                let got = self.ask(on, "reload", json!({}), 15).await;
                self.tell(m, format!("{label}{}", if got.is_some() { "✅ All cogs reloaded." } else { LATE })).await
            }
            "update" => {
                let main = args.first().is_some_and(|a| a.eq_ignore_ascii_case("main"));
                let done = self.away(move |c| write_whole(&c.paths.config("update.flag"), if main { "main" } else { "release" })).await;
                match done {
                    Ok(()) => self.tell(m, format!("{label}🔄 Update flag written, pulling {}. Bot will restart shortly.", if main { "latest commit (main)" } else { "latest release" })).await,
                    Err(e) => self.tell(m, format!("❌ Failed to write update flag: {}", py::os_error(&e))).await,
                }
            }
            _ => {
                let (doing, done, cmd) = if cmd == "restart" { ("🔄 Sending restart", "✅ Restart command sent. Bot will be back shortly.", "restart") } else { ("🛑 Sending shutdown", "✅ Shutdown command sent.", "shutdown") };
                self.tell(m, format!("{label}{doing} command to selfbot...")).await?;
                self.leave(on, cmd, json!({})).await;
                self.tell(m, format!("{label}{done}")).await
            }
        }
    }

    // ── What many of them do ──────────────────────────────────────────────────────────────────
    pub(super) async fn only_discord(&self, m: &Msg, on: On, what: &str) -> Did<bool> {
        if on.bridged() { self.tell(m, format!("⚠️ {what} isn't available on {}. Switch with /account <n> to control a Discord account.", on.platform.name)).await?; }
        Ok(on.bridged())
    }
    async fn only(&self, m: &Msg, on: On, id: &str, what: &str) -> Did<bool> {
        if on.platform.id == id { return Ok(false) }
        let (name, cmd) = match id { "tiktok" => ("TikTok", "tiktok"), "instagram" => ("Instagram", "insta"), _ => ("Minecraft", "mc") };
        self.tell(m, format!("⚠️ {what} is {name}'s. Switch with /account {cmd} first.")).await?;
        Ok(true)
    }
    /// How it went, in a word of its own when it went well.
    pub(super) async fn outcome(&self, m: &Msg, label: &str, got: Option<Value>, done: &str) -> Did {
        self.tell(m, match got { Some(v) if v["ok"] == true => format!("{label}✅ {done}"), Some(v) => format!("❌ {}", why(&v, "Unknown error")), None => format!("{label}{LATE}") }).await
    }
    async fn does(&self, m: &Msg, on: On, cmd: &str, with: Value, secs: u64, done: &str) -> Did {
        let label = self.label(on);
        match self.ask(on, cmd, with, secs).await { Some(v) if v["ok"] != true => self.tell(m, format!("{label}❌ {}", why(&v, "Unknown error"))).await, got => self.outcome(m, &label, got, done).await }
    }
    async fn toggle(&self, m: &Msg, on: On, label: &str, (what, cmd, key): (&str, &str, &str), is_now: &str, [yes, no]: [&'static str; 2]) -> Did {
        if self.only_discord(m, on, what).await? { return Ok(()) }
        self.tell(m, match self.ask(on, cmd, json!({}), 10).await { Some(v) => format!("{label}{is_now} {}.", on_off(&v[key], yes, no)), None => format!("{label}{SENT}") }).await
    }
    pub(super) async fn hand_over(&self, m: &Msg, path: std::path::PathBuf, name: &str, caption: &str) -> Did {
        let got = self.away(move |_| match fs::metadata(&path) { Ok(f) if f.len() > MOST => Err(f.len()), Ok(_) => Ok(fs::read(&path).ok()), Err(_) => Ok(None) }).await;
        match got {
            Ok(Some(b)) => self.sends(m, "sendDocument", ("caption", caption.into()), As::Words, None, Some(("document", name.into(), Arc::new(b)))).await.map(|_| ()),
            Ok(None) => self.tell(m, format!("❌ {name} not found.")).await,
            Err(size) => self.tell(m, format!("❌ {name} is {} MB, and Telegram takes 50 MB from a bot at most. The System page can make a backup of it.", size / 1_000_000)).await,
        }
    }

    // ── /account, /start and /help ────────────────────────────────────────────────────────────
    fn snapchat_on(&self) -> bool { config::base(&self.paths).ok().as_deref().and_then(|c| config::get(c, "snapchat.enabled")).is_some_and(py::truthy) }
    fn called(&self, on: On) -> String { if self.has(on.platform.id) <= 1 { on.platform.name.into() } else { format!("{} #{}", on.platform.name, on.n) } }

    async fn account(&self, m: &Msg, arg: Option<&str>) -> Did {
        let (now, discords, snap_on) = (self.on(), self.has("discord"), self.snapchat_on());
        let snaps = if snap_on { self.has("snapchat").max(1) } else { self.has("snapchat") };
        let Some(arg) = arg.map(str::to_lowercase) else {
            let it = if now.bridged() { format!("*{}*", self.called(now)) } else { format!("*account {}* of {discords}", now.n) };
            let there: Vec<String> = ["discord", "snapchat", "tiktok", "instagram", "minecraft", "x", "reddit", "whatsapp", "imessage", "telegram"].iter()
                .flat_map(|id| (1..=if *id == "snapchat" { snaps } else { self.has(id) }).map(move |n| format!("`{}`", crate::accounts::platform(id).unwrap().target(n)))).collect();
            return self.answer(m, format!("Currently targeting {it}.\nAvailable targets: {}\nSwitch with `/account <n>`, `/account snap`, `/account tiktok`, `/account insta`, `/account x`, `/account reddit`, \
                `/account wa`, `/account mc`, `/account imsg` or `/account tg`.", there.join(", ")), As::Markdown).await.map(|_| ());
        };
        if let Some((platform, n)) = named(&arg) {
            let (has, new) = (self.has(platform.id), On { platform, n });
            if platform.id == "snapchat" {
                *lock(&self.on) = On { platform, n: n.max(1) };
                let mut text = format!("✅ Switched to *{}*.", self.called(new));
                if !snap_on { text += "\n⚠️ Note: snapchat.enabled is false in config, start the Snapchat bridge for commands to take effect." }
                if n > has && has > 0 { text += &format!("\n⚠️ Only {has} Snapchat account(s) configured.") }
                return self.answer(m, text, As::Markdown).await.map(|_| ());
            }
            if n == 0 || n > has {
                return self.tell(m, format!("❌ {} {} account(s) {} from the panel's Accounts page.", if has == 0 { "No".into() } else { has.to_string() }, platform.name, social(platform.id).had)).await;
            }
            *lock(&self.on) = new;
            return self.answer(m, format!("✅ Switched to *{}*.{}", self.called(new), if platform.id == "minecraft" { " /mc says what it is doing." } else { "" }), As::Markdown).await.map(|_| ());
        }
        let platform = crate::accounts::platform("discord").unwrap();
        if arg == "discord" {
            *lock(&self.on) = On { platform, n: 1 };
            return self.answer(m, "✅ Switched to *account 1* (Discord).", As::Markdown).await.map(|_| ());
        }
        let Ok(n) = arg.parse::<i64>() else { return self.tell(m, "❌ Usage: /account <number> or /account snap").await };
        if n < 1 || n > discords as i64 { return self.tell(m, format!("❌ Invalid account. You have {discords} Discord account(s) configured (1–{discords}).")).await }
        *lock(&self.on) = On { platform, n: n as u32 };
        self.answer(m, format!("✅ Switched to *account {n}* of {discords}."), As::Markdown).await.map(|_| ())
    }

    /// The commands, those that work for the platform. One named after it is switched to, when it is there.
    async fn help(&self, m: &Msg, arg: Option<&str>) -> Did {
        let arg = arg.map(|a| a.trim().to_lowercase());
        let discord = crate::accounts::platform("discord").unwrap();
        let asked = arg.as_deref().and_then(|a| if matches!(a, "discord" | "dc" | "dis") { Some((discord, 1)) } else { named(a) });
        if let Some((platform, n)) = asked {
            let had = if platform.id == "snapchat" { self.has("snapchat").max(1) } else { self.has(platform.id) };
            if platform.id != "discord" { if (1..=had).contains(&n) { *lock(&self.on) = On { platform, n } } } else if self.on().bridged() { *lock(&self.on) = On { platform, n: 1 } }
        }
        let now = self.on();
        let platform = asked.map_or(now.platform, |a| a.0);
        let mut head = format!("📋 *Commands, {}*", platform.name);
        let snap_on = self.snapchat_on() || self.has("snapchat") > 0;
        if self.has("discord") > 1 || snap_on || SOCIALS.iter().any(|s| self.has(s.id) > 0) {
            let cur = if now.bridged() { escaped(&self.called(now).to_lowercase()) } else { format!("account {} of {}", now.n, self.has("discord")) };
            head += &format!("\n*🔀 Targets* \u{2014} currently {cur}\n/start discord · /start snapchat \u{2014} switch \\+ show that platform's commands\n/account \u{2014} show current target\n/account \\<n\\> \u{2014} switch to Discord account n\n");
            for id in ["snapchat", "tiktok", "instagram", "x", "reddit", "whatsapp", "minecraft", "imessage", "telegram"] {
                if if id == "snapchat" { snap_on } else { self.has(id) > 0 } {
                    let p = crate::accounts::platform(id).unwrap();
                    head += &format!("/account {} \u{2014} control the {} bot{}\n", p.target, p.name, if id == "minecraft" { " \\(then /mc\\)" } else { "" });
                }
            }
        }
        let body = GROUPS["help"][if platform.id == "discord" { "discord" } else { "others" }].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
        let mut tries = 0;
        loop {
            match self.answer(m, format!("{head}\n{body}"), As::Markdown2).await {
                Err(e) if e.away() && tries < 2 => { tries += 1; super::rest(2.0).await }
                got => return got.map(|_| ()),
            }
        }
    }

    // ── The settings and the text ─────────────────────────────────────────────────────────────
    async fn status(&self, m: &Msg, on: On, label: &str) -> Did {
        let Some(v) = self.ask(on, "get_status", json!({}), 10).await else { return self.tell(m, format!("{label}⚠️ LLMSelfbot didn't respond. Make sure the account is running.")).await };
        let set = self.away(Quiet::set).await;
        let is = |key: &str, other: bool| if config::get(&set, &format!("bot.{key}")).map_or(other, py::truthy) { "✅" } else { "❌" };
        self.answer(m, format!("📊 *{label}Bot Status*\n  paused: {}\n  allow\\_dm: {}\n  allow\\_gc: {}\n  allow\\_server: {}\n  mood: `{}`\n  active channels: {}\n  ignored users: {}",
            on_off(&v["paused"], "✅", "❌"), is("allow_dm", false), is("allow_gc", false), is("allow_server", true), or(&v, "mood", "?"), or(&v, "active_channels", "0"), or(&v, "ignored_users", "0")), As::Markdown).await.map(|_| ())
    }

    async fn config(&self, m: &Msg, on: On, label: &str, args: &[&str]) -> Did {
        if args.is_empty() { let set = self.away(Quiet::set).await; return self.answer(m, overview(&set, label), As::Markdown2).await.map(|_| ()) }
        if args.len() < 2 { return self.tell(m, "Usage: /config <key> <value>\nExample: /config tts.enabled true").await }
        let (key, said) = (args[0].to_string(), args[1..].join(" "));
        let k = key.clone();
        match self.away(move |c| c.change(&k, &said)).await {
            Ok(None) => self.answer(m, format!("❌ Key `{key}` not found in config."), As::Markdown).await.map(|_| ()),
            Ok(Some((whole, was, now))) => {
                self.leave(on, "config_update", json!({ "key": whole })).await;
                self.answer(m, format!("{label}✅ `{key}` updated: `{}` → `{}`", listed(&was), listed(&now)), As::Markdown).await.map(|_| ())
            }
            Err(e) => self.tell(m, format!("❌ {e}")).await,
        }
    }

    async fn prompt(&self, m: &Msg, on: On, args: &[&str], rest: &str) -> Did {
        let Some(first) = args.first() else {
            let text: Vec<char> = self.away(|c| personas::text(&c.paths, &c.persona())).await.chars().collect();
            if text.is_empty() { return self.tell(m, "No instructions currently set.").await }
            let head = if text.len() > 3800 { "" } else { "📝 Current instructions:\n" };
            for part in text.chunks(3800) { self.answer(m, format!("{head}```\n{}\n```", part.iter().collect::<String>()), As::Markdown).await?; }
            return Ok(());
        };
        let clear = first.eq_ignore_ascii_case("clear");
        self.instructed(m, on, if clear { String::new() } else { rest.into() }, if clear { "🗑️ Instructions cleared." } else { "✅ Instructions updated." }).await
    }
    pub(super) async fn instructed(&self, m: &Msg, on: On, text: String, done: &str) -> Did {
        let new = text.clone();
        if let Err(e) = self.away(move |c| personas::save_text(&c.paths, &c.persona(), &new)).await { return self.tell(m, format!("❌ It could not be saved: {}", py::os_error(&e))).await }
        self.leave(on, "instructions_update", json!({ "text": text })).await;
        self.tell(m, done).await
    }

    /// A config.yaml sent as a file.
    pub(super) async fn configured(&self, m: &Msg, on: On, data: Vec<u8>) -> Did {
        let Ok(text) = String::from_utf8(data) else { return self.tell(m, "❌ Could not read file, make sure it's valid UTF-8.").await };
        match yaml::parse(&text) {
            Err(e) => return self.tell(m, format!("❌ Invalid YAML: {e}")).await,
            Ok(v) if !v["bot"].is_object() => return self.tell(m, "❌ That isn't this app's config.yaml: it has no bot section.").await,
            Ok(_) => {}
        }
        if let Err(e) = self.away(move |c| { let _one = config::hold(); write_whole(&c.paths.config("config.yaml"), text) }).await { return self.tell(m, format!("❌ It could not be saved: {}", py::os_error(&e))).await }
        self.leave(on, "restart", json!({})).await;
        self.tell(m, "✅ Config updated. Restart command sent to selfbot.").await
    }

    async fn mood(&self, m: &Msg, on: On, label: &str, new: Option<&str>) -> Did {
        let set = self.away(Quiet::set).await;
        let all: Vec<&str> = config::get(&set, "bot.mood.moods").and_then(Value::as_object).into_iter().flat_map(|m| m.keys()).map(|k| &**k).collect();
        let Some(new) = new.map(str::to_lowercase) else {
            let now = self.ask(on, "mood_get", json!({}), 8).await.map_or("?".into(), |v| or(&v, "mood", "?"));
            return self.answer(m, format!("{label}Current mood: `{now}`\nAvailable: {}", all.iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join("  ")), As::Markdown).await.map(|_| ());
        };
        if !all.is_empty() && !all.contains(&&*new) { return self.tell(m, format!("❌ Unknown mood {new}. Available: {}", all.join(", "))).await }
        self.leave(on, "mood_set", json!({ "mood": new })).await;
        self.answer(m, format!("{label}✅ Mood set to `{new}`."), As::Markdown).await.map(|_| ())
    }

    // ── People ────────────────────────────────────────────────────────────────────────────────
    /// Discord's people are numbers, everybody else's are words.
    fn someone(&self, on: On, said: &str) -> Option<Value> { if on.bridged() { Some(said.trim().into()) } else { said.parse::<i64>().ok().map(Value::from) } }

    async fn leaves_alone(&self, m: &Msg, on: On, label: &str, cmd: &str, who: Option<&str>) -> Did {
        let Some(who) = who else { return self.tell(m, format!("Usage: /{cmd} <user_id>")).await };
        let Some(id) = self.someone(on, who) else { return self.tell(m, NOBODY).await };
        let (who, with) = (py::text(&id), json!({ "user_id": id }));
        if cmd == "ignore" {
            return match self.ask(on, "ignore_toggle", with, 8).await {
                Some(v) => self.answer(m, format!("{label}✅ {} `{who}`.", on_off(&v["ignored"], "Now ignoring", "Unignored")), As::Markdown).await.map(|_| ()),
                None => self.tell(m, format!("{label}⚠️ Command sent, selfbot didn't respond in time.")).await,
            };
        }
        let (cmd, what) = if cmd == "pauseuser" { ("pauseuser", "Pause") } else { ("unpauseuser", "Unpause") };
        self.leave(on, cmd, with).await;
        self.answer(m, format!("{label}✅ {what} command sent for user `{who}`."), As::Markdown).await.map(|_| ())
    }

    async fn persona(&self, m: &Msg, on: On, label: &str, args: &[&str]) -> Did {
        let Some(who) = args.first() else { return self.tell(m, "Usage:\n  /persona <user_id> <instructions>\n  /persona <user_id> off, clear persona\n  /persona <user_id> show, view current persona").await };
        let Some(id) = self.someone(on, who) else { return self.tell(m, NOBODY).await };
        if args.len() < 2 { return self.tell(m, "Usage: /persona <user_id> <text|off|show>").await }
        let (who, rest) = (py::text(&id), args[1..].join(" "));
        let text = match &*rest.to_lowercase() {
            "show" => match self.ask(on, "persona_get", json!({ "user_id": id }), 8).await {
                None => return self.tell(m, format!("{label}{LATE}")).await,
                Some(v) if py::truthy(&v["persona"]) => format!("{label}🎭 Persona for `{who}`:\n{}", plain(&py::text(&v["persona"]))),
                Some(_) => format!("{label}No custom persona set for `{who}`."),
            },
            "off" | "clear" | "remove" | "none" => { self.leave(on, "persona_clear", json!({ "user_id": id })).await; format!("{label}✅ Persona cleared for `{who}`.") }
            _ => { self.leave(on, "persona_set", json!({ "user_id": id, "persona": rest })).await; format!("{label}✅ Persona set for `{who}`:\n{}", marked('_', &rest)) }
        };
        self.answer(m, text, As::Markdown).await.map(|_| ())
    }

    async fn analyse(&self, m: &Msg, on: On, label: &str, who: Option<&str>) -> Did {
        let Some(who) = who else { return self.tell(m, "Usage: /analyse <user_id>\nDiscord: numeric ID. Snapchat: chat id from /reply check.").await };
        let Some(id) = self.someone(on, who) else { return self.tell(m, NOBODY).await };
        self.answer(m, format!("{label}🔍 Analysing user `{}`... (waiting up to 60s)", py::text(&id)), As::Markdown).await?;
        let Some(v) = self.ask(on, "analyse_user", json!({ "user_id": id }), 60).await else { return self.tell(m, format!("{label}{LATE}")).await };
        if v["ok"] != true { return self.tell(m, format!("❌ {}", why(&v, "Unknown error"))).await }
        let text: Vec<char> = py::text_or_empty(&v["profile"]).chars().collect();
        if text.is_empty() { return self.tell(m, "❌ No profile was generated.").await }
        for part in text.chunks(4000) { self.tell(m, part.iter().collect::<String>()).await?; }
        Ok(())
    }

    async fn reply(&self, m: &Msg, on: On, label: &str, what: Option<&str>) -> Did {
        let Some(what) = what else { return self.tell(m, "Usage:\n  /reply check, list unreplied conversations\n  /reply all, respond to all unreplied users\n  /reply <user_id>, respond to a specific user").await };
        match &*what.to_lowercase() {
            "check" => {
                self.tell(m, format!("{label}🔍 Checking... (waiting up to 15s)")).await?;
                let Some(v) = self.ask(on, "reply_check", json!({}), 15).await else { return self.tell(m, format!("{label}{LATE}")).await };
                let Some(all) = v["users"].as_array().filter(|a| !a.is_empty()) else { return self.tell(m, format!("{label}✅ No unreplied conversations.")).await };
                let mut text = format!("*{label}Unreplied conversations:*");
                for e in all {
                    let n = e["count"].as_i64().unwrap_or(0);
                    text += &format!("\n• {} (`{}`){}, {}", marked('*', &py::text(&e["name"])), py::text(&e["id"]), if n > 1 { format!(" ({n} msgs)") } else { String::new() }, marked('`', &py::text(&e["snippet"])));
                }
                self.answer(m, text, As::Markdown).await.map(|_| ())
            }
            "all" => {
                self.tell(m, format!("{label}⏳ Replying to all unreplied users... (waiting up to 120s)")).await?;
                let Some(v) = self.ask(on, "reply_all", json!({}), 120).await else { return self.tell(m, format!("{label}{LATE} It may still be replying.")).await };
                let total = v["total"].as_i64().unwrap_or(0);
                if total == 0 { return self.tell(m, format!("{label}✅ No unreplied users found.")).await }
                let mut text = format!("{label}✅ Done, replied to {total} user(s):");
                for r in v["results"].as_array().into_iter().flatten() {
                    let ok = py::truthy(&r["success"]);
                    text += &format!("\n{} {} (`{}`){}", if ok { "✅" } else { "❌" }, plain(&py::text(&r["name"])), py::text(&r["id"]), if ok { String::new() } else { format!(", {}", plain(&why(r, ""))) });
                }
                self.answer(m, text, As::Markdown).await.map(|_| ())
            }
            _ => {
                let Some(id) = self.someone(on, what) else { return self.tell(m, NOBODY).await };
                let who = py::text(&id);
                self.answer(m, format!("{label}⏳ Replying to `{who}`..."), As::Markdown).await?;
                match self.ask(on, "reply_user", json!({ "user_id": id }), 20).await {
                    Some(v) if py::truthy(&v["success"]) => self.answer(m, format!("{label}✅ Replied to `{who}`."), As::Markdown).await.map(|_| ()),
                    Some(v) => self.tell(m, format!("❌ Couldn't reply: {}", why(&v, "unknown error"))).await,
                    None => self.tell(m, format!("{label}{LATE}")).await,
                }
            }
        }
    }

    // ── Discord ───────────────────────────────────────────────────────────────────────────────
    async fn voice(&self, m: &Msg, on: On, label: &str, cmd: &str, args: &[&str], rest: &str) -> Did {
        if self.only_discord(m, on, match cmd { "autojoin" => "Voice auto-join", "call" | "hangup" => "Voice calls", _ => "Voice channels" }).await? { return Ok(()) }
        let (ask, with, secs) = match cmd {
            "join" => {
                if args.is_empty() { return self.tell(m, "Usage:\n  /join <channel_id>\n  /join <discord channel link>").await }
                self.tell(m, format!("{label}⏳ Sending join command... (waiting up to 15s)")).await?;
                ("voice_join", json!({ "args": rest }), 15)
            }
            "leave" => {
                let id = match args.first().map(|a| a.parse::<i64>()) { None => None, Some(Ok(id)) => Some(id), Some(Err(_)) => return self.tell(m, "❌ Invalid guild ID.").await };
                ("voice_leave", json!({ "guild_id": id }), 10)
            }
            "autojoin" => {
                if args.is_empty() { return self.tell(m, "Usage:\n  /autojoin <channel_id>, set auto-join channel\n  /autojoin <discord link>, set via channel link\n  /autojoin off, disable auto-join").await }
                ("voice_autojoin", json!({ "args": rest }), 10)
            }
            "call" => ("call_start", json!({ "args": rest }), 15),
            _ => ("call_hangup", json!({}), 15),
        };
        let Some(v) = self.ask(on, ask, with, secs).await else { return self.tell(m, format!("{label}{LATE}")).await };
        if v["ok"] != true { return self.tell(m, format!("❌ {}", why(&v, match cmd { "leave" => "Not in a voice channel.", "hangup" => "Not in a call.", _ => "Unknown error" }))).await }
        let place = format!("{} in {}", or(&v, "channel", "?"), or(&v, "guild", "?"));
        self.tell(m, match cmd {
            "join" => format!("{label}✅ Joined {place}."), "leave" => format!("{label}✅ Left {place}."), "hangup" => format!("{label}✅ Hung up."),
            "autojoin" if py::truthy(&v["disabled"]) => format!("{label}✅ Auto-join disabled."), "autojoin" => format!("{label}✅ Auto-join set to {place}."),
            _ => format!("{label}✅ In {place}, ready to answer when someone talks.{}", if v.get("hearing").is_none_or(py::truthy) { String::new() } else { format!("\n⚠️ {}", why(&v, "it cannot hear there")) }),
        }).await
    }

    async fn set_status(&self, m: &Msg, on: On, label: &str, args: &[&str], rest: String) -> Did {
        if self.only_discord(m, on, "Custom status").await? { return Ok(()) }
        // What is short and no word is the emoji of it.
        let long = args.first().map_or(0, |a| a.chars().count());
        let emoji = args.first().filter(|a| long <= 2 || long <= 4 && !a.chars().all(char::is_alphabetic));
        let text = Some(if emoji.is_some() { args[1..].join(" ") } else { rest }).filter(|t| !t.is_empty());
        let done = if emoji.is_some() || text.is_some() { "✅ Discord status updated." } else { "✅ Discord status cleared." };
        let got = self.ask(on, "set_status", json!({ "emoji": emoji, "text": text }), 10).await;
        self.tell(m, format!("{label}{}", if got.is_some() { done } else { LATE })).await
    }

    // ── The others' own ───────────────────────────────────────────────────────────────────────
    async fn visit(&self, m: &Msg, on: On, label: &str, who: Option<&str>) -> Did {
        if self.only(m, on, "tiktok", "Visiting a LIVE").await? { return Ok(()) }
        let Some(who) = who.map(str::to_lowercase) else { return self.tell(m, "Usage: /visit @username, or /visit leave").await };
        if who == "leave" { return self.does(m, on, "tiktok_leave", json!({}), 30, "Leaving the LIVE.").await }
        let who = who.trim_start_matches('@');
        if !(2..=24).contains(&who.len()) || !who.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_')) { return self.tell(m, "❌ That is not a TikTok username.").await }
        self.tell(m, format!("{label}⏳ Looking for @{who}'s LIVE...")).await?;
        self.does(m, on, "tiktok_visit", json!({ "handle": who }), 80, &format!("In @{who}'s LIVE. It says hello, answers who talks to it, and leaves after a while.")).await
    }

    async fn story(&self, m: &Msg, on: On, args: &[&str]) -> Did {
        if self.only(m, on, "instagram", "Stories").await? { return Ok(()) }
        let Some(who) = args.first() else { return self.tell(m, "Usage: /story <user>, watch their story\n/story <user> <text>, reply to it").await };
        let (who, text) = (if who.starts_with("ig_") { who.to_string() } else { people::on_instagram(who) }, args[1..].join(" "));
        let (what, done) = if text.is_empty() { ("watch", "Watched their story.") } else { ("reply", "Replied to their story.") };
        self.does(m, on, "insta_story", json!({ "user_id": who, "action": what, "text": text }), 95, done).await
    }

    async fn minecraft(&self, m: &Msg, on: On, label: &str, args: &[&str]) -> Did {
        if self.only(m, on, "minecraft", "/mc").await? { return Ok(()) }
        let (sub, rest) = (args.first().map(|a| a.to_lowercase()).unwrap_or_default(), args.get(1..).unwrap_or_default().join(" "));
        let (cmd, with, secs, done) = match &*sub {
            "" | "status" | "where" => {
                let text = match self.ask(on, "mc_state", json!({}), 15).await { None => LATE.into(), Some(v) if v["ok"] != true => format!("❌ {}", why(&v, "Unknown error")), Some(v) => in_the_world(&v) };
                return self.tell(m, format!("{label}{text}")).await;
            }
            "say" if rest.is_empty() => return self.tell(m, "Usage: /mc say <words>").await,
            "say" => ("send_message", json!({ "user_id": "", "text": rest }), 50, format!("Said: {rest}")),
            "do" | "goal" if rest.is_empty() => return self.tell(m, "Usage: /mc do <something to get done>, e.g. /mc do build a shelter").await,
            "do" | "goal" => ("mc_tell", json!({ "text": rest }), 50, format!("On it: {rest}")),
            "leave" => ("mc_leave", json!({}), 20, "It left the world.".into()),
            "join" | "back" => ("mc_join", json!({}), 20, "It is joining the world again.".into()),
            "go" | "server" | "play" if rest.is_empty() => return self.tell(m, "Usage: /mc go <server address>, e.g. /mc go play.example.net").await,
            "go" | "server" | "play" => ("mc_join_server", json!({ "address": rest, "by_owner": true }), 40, format!("Going to {rest}.")),
            "home" => ("mc_join_server", json!({ "address": "home", "by_owner": true }), 40, "Going back to its own server.".into()),
            _ => return self.tell(m, "Usage: /mc · /mc say <words> · /mc do <goal> · /mc go <server> · /mc home · /mc leave · /mc join").await,
        };
        self.does(m, on, cmd, with, secs, &done).await
    }

    // ── /leaderboard ──────────────────────────────────────────────────────────────────────────
    async fn leaderboard(&self, m: &Msg, on: On, label: &str, since: Option<&str>) -> Did {
        static SINCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(\.\d+)?[hdwm]$").unwrap());
        if since.is_some_and(|s| !SINCE.is_match(&s.to_lowercase())) { return self.tell(m, "Invalid filter. Examples: /leaderboard 24h · /leaderboard 7d · /leaderboard 1w").await }
        let id = self.answer(m, "📊 Fetching leaderboard...", As::Words).await?;
        self.board(m, id, on, label, 0, since.unwrap_or("")).await
    }

    async fn board(&self, m: &Msg, id: i64, on: On, label: &str, page: usize, since: &str) -> Did {
        let filter = if since.is_empty() { Value::Null } else { since.into() };
        let Some(v) = self.ask(on, "get_leaderboard", json!({ "filter": filter }), 15).await else { return self.edit(m, id, format!("{label}{LATE}"), As::Words, None).await };
        let (rows, of) = (v["rows"].as_array().cloned().unwrap_or_default(), or(&v, "filter_label", "all time"));
        if rows.is_empty() { return self.edit(m, id, format!("{label}No conversations recorded ({of})."), As::Words, None).await }
        let pages = rows.len().div_ceil(10);
        let mut text = escaped(&format!("📊 {label}Leaderboard, {of}  (page {}/{pages})", page + 1)) + "\n";
        for (i, r) in rows.iter().enumerate().skip(page * 10).take(10) {
            let n = r["message_count"].as_i64().unwrap_or(0);
            let place = ["🥇", "🥈", "🥉"].get(i).map_or_else(|| format!("\\#{}", i + 1), |p| p.to_string());
            text += &format!("\n{place} `{}`, {n} msg{} · since {}", escaped(&py::text(&r["username"])), if n == 1 { "" } else { "s" }, escaped(&py::text(&r["first_seen_fmt"])));
        }
        let mut keys = Vec::new();
        let mut key = |says: &str, page: usize| keys.push((says.to_string(), format!("lb:{page}:{since}:{}", on.target())));
        if page > 0 { key("◀ Prev", page - 1) }
        if page + 1 < pages { key("Next ▶", page + 1) }
        self.edit(m, id, text, As::Markdown2, (!keys.is_empty()).then(|| buttons(keys))).await
    }

    /// A button under one of its own messages.
    pub(super) async fn pressed(&self, q: Value) -> Did {
        let mine = q["from"]["id"].as_i64() == Some(self.owner);
        let with = if mine { json!({ "callback_query_id": q["id"] }) } else { json!({ "callback_query_id": q["id"], "text": "Not authorised." }) };
        // Too old to be answered is no reason not to do it.
        let _ = self.bot.call("answerCallbackQuery", &with, None, Duration::from_secs(20)).await;
        if !mine { return Ok(()) }
        let (data, m) = (py::text_or_empty(&q["data"]), Msg::of(q["message"].clone()));
        let parts: Vec<&str> = data.splitn(4, ':').collect();
        match *parts {
            ["lb", page, since, to] => {
                let discord = crate::accounts::platform("discord").unwrap();
                let Some((platform, n)) = named(to).or_else(|| Some((discord, to.parse().ok()?))) else { return Ok(()) };
                let on = On { platform, n };
                self.board(&m, m.id, on, &self.label(on), page.parse().unwrap_or(0), since).await
            }
            [what @ ("imgls" | "imgdel"), at] => self.turn(&m, what == "imgdel", at.parse().unwrap_or(usize::MAX)).await,
            _ => Ok(()),
        }
    }

    /// Everything recent in this chat, a hundred at a time. What is older than two days Telegram keeps.
    async fn clear(&self, m: &Msg) -> Did {
        let mut all: Vec<i64> = (1.max(m.id - 200)..=m.id).collect();
        all.append(&mut lock(&self.sent));
        all.sort_unstable();
        all.dedup();
        let wait = Duration::from_secs(30);
        for some in all.chunks(100) {
            // One that can't be deleted may keep the others: then each by itself.
            let Err(e) = self.bot.call("deleteMessages", &json!({ "chat_id": m.chat, "message_ids": some }), None, wait).await else { continue };
            if e.away() { continue }
            for one in some { let _ = self.bot.call("deleteMessage", &json!({ "chat_id": m.chat, "message_id": one }), None, wait).await; }
        }
        let note = self.answer(m, "🧹 Cleared. What is older than two days Telegram doesn't let a bot delete.", As::Words).await?;
        lock(&self.sent).push(note);
        Ok(())
    }
}

/// What the owner typed for a setting, as what it stands for.
fn meant(said: &str, key: &str, was: &Value) -> Value {
    match &*said.to_lowercase() { "true" => return true.into(), "false" => return false.into(), _ => {} }
    if let Ok(n) = said.parse::<i64>() { return n.into() }
    if let Some(n) = said.parse::<f64>().ok().filter(|n| n.is_finite()) { return n.into() }
    let last = key.rsplit('.').next().unwrap_or("");
    if was.is_array() || matches!(last, "groq_models" | "tones" | "statuses") { return said.split(',').map(str::trim).filter(|i| !i.is_empty()).collect::<Vec<_>>().into() }
    said.into()
}

impl Quiet {
    /// One setting, where it comes from: the persona's own when it has one of its own, and everyone's otherwise. The whole name of
    /// it, what it was and what it is, or nothing when there is no such one.
    fn change(&self, key: &str, said: &str) -> Result<Option<(String, Value, Value)>, String> {
        let (who, set) = (self.persona(), self.set());
        let Some((whole, was)) = ["bot", "notifications"].iter().map(|s| format!("{s}.{key}")).find_map(|k| config::get(&set, &k).cloned().map(|v| (k, v))) else { return Ok(None) };
        if was.is_object() || was.as_array().is_some_and(|a| a.iter().any(Value::is_object)) { return Err(format!("{key} is more than one value. Change it in the panel's settings, or one of those inside it from here.")) }
        let new = meant(said, key, &was);
        let own = !personas::global_only(&whole) && personas::overridden(&personas::overrides(&self.paths, &who), &whole);
        config::set_field(&self.paths, &json!({ "key": whole, "value": new, "persona": if own { &*who } else { "" } })).map_err(|e| py::text(&e.1["detail"]))?;
        Ok(Some((whole, was, new)))
    }
}

/// A setting as it is typed: a list with commas.
fn listed(v: &Value) -> String { v.as_array().map_or_else(|| py::text(v), |a| a.iter().map(py::text).collect::<Vec<_>>().join(", ")) }

/// All the settings that are looked at most, as /config shows them.
fn overview(set: &Value, label: &str) -> String {
    let get = |k: &str| config::get(set, k).cloned().unwrap_or_default();
    let list = |v: Value| match v { Value::Null => "".into(), v => listed(&v).into() };
    let or = |v: Value, other: Value| if v.is_null() { other } else { v };
    let mut out = format!("⚙️ *Bot Config{}*", if label.is_empty() { String::new() } else { format!(" \u{2014} {}", escaped(label.trim())) });
    let head = |out: &mut String, what: &str| *out += &format!("\n{RULE}\n  {what}");
    // A long one is cut: Telegram takes 4096 characters.
    let row = |out: &mut String, k: &str, v: Value| {
        let v = if v.is_null() { "not set".into() } else { py::text(&v) };
        let v = if v.chars().count() > 120 { format!("{}…", py::cut(&v, 119)) } else { v };
        *out += &format!("\n  `{k}` \u{2014} {}", escaped(&v));
    };
    let is = |out: &mut String, k: &str, v: Value| *out += &format!("\n  `{k}` \u{2014} {}", py::truthy(&v));
    head(&mut out, "🔧  *General*");
    for k in ["prefix", "trigger", "owner_id", "priority_prefix"] { row(&mut out, k, get(&format!("bot.{k}"))) }
    head(&mut out, "💬  *Responses*");
    for (k, other) in [("allow_dm", false), ("allow_gc", false), ("allow_server", true), ("discord_commands_enabled", true), ("hold_conversation", false), ("realistic_typing", false), ("reply_ping", false), ("disable_mentions", false), ("batch_messages", false)] {
        is(&mut out, k, or(get(&format!("bot.{k}")), other.into()));
    }
    let waits: Vec<String> = get("bot.batch_wait_times").as_array().into_iter().flatten()
        .map(|w| format!("{}s{}({})", py::text(&w["time"]), if py::truthy(&w["to"]) && w["to"].as_f64() > w["time"].as_f64() { format!("-{}s", py::text(&w["to"])) } else { String::new() }, py::text(&w["weight"]))).collect();
    row(&mut out, "batch_wait_times", if waits.is_empty() { Value::Null } else { waits.join("  ").into() });
    head(&mut out, "🎭  *Behaviour*");
    row(&mut out, "ignore_chance", get("bot.ignore_chance"));
    row(&mut out, "typo_chance", get("bot.typo_chance"));
    is(&mut out, "anti_age_ban", get("bot.anti_age_ban"));
    head(&mut out, "🤖  *Models*");
    row(&mut out, "groq_models", list(get("bot.groq_models")));
    row(&mut out, "groq_image_model", get("bot.groq_image_model"));
    row(&mut out, "groq_whisper_model", get("bot.groq_whisper_model"));
    head(&mut out, "🔊  *TTS*");
    is(&mut out, "tts.enabled", get("bot.tts.enabled"));
    row(&mut out, "tts.voice", get("bot.tts.voice"));
    row(&mut out, "tts.tones", list(get("bot.tts.tones")));
    head(&mut out, "😶  *Mood*");
    is(&mut out, "mood.enabled", get("bot.mood.enabled"));
    for k in ["mood.shift_interval_min", "mood.shift_interval_max"] { row(&mut out, k, get(&format!("bot.{k}"))) }
    let moods = get("bot.mood.moods").as_object().map(|m| m.keys().cloned().collect::<Vec<_>>().join(", ")).filter(|m| !m.is_empty());
    row(&mut out, "mood.moods", moods.unwrap_or("none".into()).into());
    head(&mut out, "🕐  *Status*");
    is(&mut out, "status.enabled", get("bot.status.enabled"));
    for k in ["status.change_interval_min", "status.change_interval_max"] { row(&mut out, k, get(&format!("bot.{k}"))) }
    row(&mut out, "status.statuses", list(get("bot.status.statuses")));
    head(&mut out, "💬  *Late Reply*");
    is(&mut out, "late_reply.enabled", get("bot.late_reply.enabled"));
    row(&mut out, "late_reply.threshold", get("bot.late_reply.threshold"));
    let with = |k: &str, other: i64, unit: &str| -> Value { let v = or(get(k), other.into()); if unit.is_empty() { v } else { format!("{}{unit}", py::text(&v)).into() } };
    head(&mut out, "🗑️  *Stale Reply* _\\(servers & GCs only\\)_");
    is(&mut out, "stale_reply.enabled", get("bot.stale_reply.enabled"));
    row(&mut out, "stale_reply.max_messages", with("bot.stale_reply.max_messages", 10, ""));
    row(&mut out, "stale_reply.min_age", with("bot.stale_reply.min_age", 120, "s"));
    head(&mut out, "💤  *Nudge*");
    is(&mut out, "nudge.enabled", get("bot.nudge.enabled"));
    row(&mut out, "nudge.threshold_days", with("bot.nudge.threshold_days", 2, ""));
    row(&mut out, "nudge.check_interval_hours", with("bot.nudge.check_interval_hours", 6, ""));
    let hours = or(get("bot.nudge.send_during_hours"), json!([10, 22]));
    row(&mut out, "nudge.send_during_hours", format!("{}:00–{}:00", py::text(&hours[0]), py::text(&hours[1])).into());
    head(&mut out, "👥  *Friend Requests*");
    is(&mut out, "friend_requests.enabled", or(get("bot.friend_requests.enabled"), true.into()));
    row(&mut out, "friend_requests.accept_delay_min", with("bot.friend_requests.accept_delay_min", 120, "s"));
    row(&mut out, "friend_requests.accept_delay_max", with("bot.friend_requests.accept_delay_max", 600, "s"));
    head(&mut out, "🔔  *Notifications*");
    row(&mut out, "error_webhook", if py::truthy(&get("notifications.error_webhook")) { "set".into() } else { Value::Null });
    for k in ["ratelimit_notifications", "telegram_error_notifications"] { is(&mut out, k, get(&format!("notifications.{k}"))) }
    out + &format!("\n{RULE}\n*✏️ To edit:* `/config key value`\n_e\\.g\\. /config tts\\.enabled true_")
}

/// Where a Minecraft account is and what it is doing.
fn in_the_world(v: &Value) -> String {
    if !py::truthy(&v["in_game"]) { let why = py::text_or_empty(&v["reason"]); return format!("Not in the world right now.{}{}", if why.trim().is_empty() { "" } else { "\n" }, why.trim()) }
    let (s, play) = (&v["state"], &v["state"]["gameplay"]);
    let doing = py::text_or_empty(&s["action"]["current"]);
    let mut out = format!("In the world. {}.", if doing.is_empty() { "Idle" } else { &doing });
    if py::truthy(play) {
        let weather = py::text_or_empty(&play["weather"]);
        let line = format!("❤️ {}/20 · 🍗 {}/20 · {} {}", or(play, "health", "?"), or(play, "hunger", "?"), or(play, "timeLabel", ""), if weather.is_empty() { String::new() } else { format!("· {weather}") });
        out += &format!("\n{}", line.trim_end());
    }
    let at = &play["position"];
    if py::truthy(at) {
        let [x, y, z] = ["x", "y", "z"].map(|k| at[k].as_f64().unwrap_or(0.0).round_ties_even() as i64);
        let biome = py::text_or_empty(&play["biome"]).replace('_', " ");
        out += &format!("\n📍 {x}, {y}, {z}{}", if biome.is_empty() { String::new() } else { format!(" in {biome}") });
    }
    let near: Vec<String> = s["nearby"]["humanPlayers"].as_array().into_iter().flatten().map(py::text_or_empty).filter(|p| !p.is_empty()).take(8).collect();
    if !near.is_empty() { out += &format!("\n👥 {}", near.join(", ")) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_a_setting_is_meant_to_be() {
        let of = |said: &str, was: Value| meant(said, "a.b", &was);
        assert_eq!((of("TRUE", json!(1)), of("5", json!(1)), of("0.5", json!(1)), of("inf", json!(1))), (json!(true), json!(5), json!(0.5), json!("inf")));
        assert_eq!((of("a, b,,", json!([])), of("a, b", json!("")), meant("x", "tts.tones", &Value::Null)), (json!(["a", "b"]), json!("a, b"), json!(["x"])));
    }
    #[test]
    fn who_is_meant() {
        let of = |a: &str| named(a).map(|(p, n)| (p.id, n));
        assert_eq!((of("insta2"), of("ig"), of("im3"), of("imsg"), of("x"), of("xbox"), of("tiktok0"), of("1")), (Some(("instagram", 2)), Some(("instagram", 1)), Some(("imessage", 3)), Some(("imessage", 1)), Some(("x", 1)), None, Some(("tiktok", 0)), None));
    }
}
