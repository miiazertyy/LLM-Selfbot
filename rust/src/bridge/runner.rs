//! The program that has the platform open: Node, with one of app/platforms/snapchat's runners.
use super::{Bridge, Kind};
use crate::{careful::{Careful, varied}, config::get, dice::Dice, env, gallery::lock, local::machine, programs, py, workers};
use indexmap::IndexMap;
use serde_json::Value;
use std::{fs, io::{self, BufRead, BufReader}, path::{Path, PathBuf}, process::Stdio, sync::Arc, time::Duration};
use tokio::{process::{Child, ChildStdin}, runtime::Handle, time::timeout};

pub(super) struct Runner { node: Child, held: Option<ChildStdin> }

impl Runner {
    pub(super) async fn ended(&mut self) -> i32 { self.node.wait().await.map_or(-1, workers::code) }
    /// It ends when it is let go of, and so it does when this program is no more, however that came about.
    pub(super) async fn stop(&mut self) {
        self.held.take();
        if timeout(Duration::from_secs(5), self.node.wait()).await.is_ok() { return }
        // With the browser it opened.
        #[cfg(windows)]
        if let Some(pid) = self.node.id() { let _ = machine::quiet("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output().await; }
        let _ = self.node.kill().await;
    }
}

/// What of a platform's settings its runner reads, and as what.
fn settings(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "snapchat" => &[
            ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("max_recipients", "MAX_RECIPIENTS"), ("headless", "HEADLESS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"),
            ("auto_add_friends", "AUTO_ADD_FRIENDS"), ("verify_wait_ms", "VERIFY_WAIT_MS"), ("reload_interval_ms", "RELOAD_INTERVAL_MS"), ("pictures.as_chat_picture", "AS_CHAT_PICTURE"),
        ],
        "tiktok" => &[
            ("headless", "HEADLESS"), ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("max_recipients", "MAX_RECIPIENTS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("reload_interval_ms", "RELOAD_INTERVAL_MS"),
            ("accept_message_requests", "ACCEPT_MESSAGE_REQUESTS"), ("follow_back", "FOLLOW_BACK"), ("night_activity_status", "NIGHT_ACTIVITY_STATUS"), ("dry_run", "DRY_RUN"), ("proxy", "PROXY"),
            ("comments.enabled", "COMMENTS"), ("comments.per_hour", "COMMENTS_PER_HOUR"), ("comments.videos", "COMMENTS_VIDEOS"), ("live.enabled", "LIVE"), ("live.chat", "LIVE_CHAT"), ("live.per_minute", "LIVE_PER_MINUTE"),
            ("watch.enabled", "WATCH"), ("watch.their_posts", "THEIR_POSTS"),
            ("engage.like_sent", "LIKE_SENT"), ("engage.like_theirs", "LIKE_THEIRS"), ("engage.comment_sent", "COMMENT_SENT"), ("engage.comment_theirs", "COMMENT_THEIRS"), ("engage.mentions", "MENTIONS"), ("engage.likes_per_day", "LIKES_PER_DAY"), ("engage.comments_per_day", "COMMENTS_PER_DAY"),
            ("visits.enabled", "VISITS"), ("visits.chats", "VISITS_CHATS"), ("visits.shared", "VISITS_SHARED"), ("visits.following", "VISITS_FOLLOWING"), ("visits.stay_minutes", "VISIT_MINUTES"), ("visits.lines_per_5min", "VISIT_LINES"), ("visits.per_day", "VISITS_PER_DAY"), ("visits.follow_host", "VISIT_FOLLOW_HOST"),
            ("foryou.enabled", "FORYOU"), ("foryou.sessions_per_day", "FORYOU_SESSIONS"), ("foryou.minutes", "FORYOU_MINUTES"), ("foryou.like_percent", "FORYOU_LIKE_PERCENT"), ("posting.per_day", "POSTS_PER_DAY"),
        ],
        "instagram" => &[
            ("headless", "HEADLESS"), ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("max_recipients", "MAX_RECIPIENTS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("reload_interval_ms", "RELOAD_INTERVAL_MS"),
            ("accept_message_requests", "ACCEPT_MESSAGE_REQUESTS"), ("follow_back", "FOLLOW_BACK"), ("accept_follow_requests", "ACCEPT_FOLLOW_REQUESTS"), ("night_activity_status", "NIGHT_ACTIVITY_STATUS"), ("dry_run", "DRY_RUN"), ("proxy", "PROXY"),
            ("watch.enabled", "WATCH"), ("watch.their_posts", "THEIR_POSTS"), ("watch.voice_notes", "VOICE_NOTES"),
            ("stories.watch", "STORIES_WATCH"), ("stories.reply", "STORIES_REPLY"), ("stories.replies_per_day", "STORY_REPLIES_PER_DAY"), ("stories.post", "STORIES_POST"), ("stories.post_per_day", "STORIES_PER_DAY"),
            ("reels.enabled", "REELS"), ("reels.sessions_per_day", "REELS_SESSIONS"), ("reels.minutes", "REELS_MINUTES"), ("reels.like_percent", "REELS_LIKE_PERCENT"),
            ("engage.like_sent", "LIKE_SENT"), ("engage.like_theirs", "LIKE_THEIRS"), ("engage.comment_sent", "COMMENT_SENT"), ("engage.comment_theirs", "COMMENT_THEIRS"), ("engage.likes_per_day", "LIKES_PER_DAY"), ("engage.comments_per_day", "COMMENTS_PER_DAY"),
            ("comments.enabled", "COMMENTS"), ("comments.per_hour", "COMMENTS_PER_HOUR"), ("comments.posts", "COMMENTS_POSTS"), ("notes.enabled", "NOTES"), ("notes.every_hours", "NOTES_HOURS"), ("posting.per_day", "POSTS_PER_DAY"),
        ],
        "x" => &[
            ("headless", "HEADLESS"), ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("max_recipients", "MAX_RECIPIENTS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("reload_interval_ms", "RELOAD_INTERVAL_MS"),
            ("accept_message_requests", "ACCEPT_MESSAGE_REQUESTS"), ("dry_run", "DRY_RUN"), ("proxy", "PROXY"),
            ("mentions.enabled", "MENTIONS"), ("mentions.replies", "MENTION_REPLIES"), ("mentions.own_posts", "OWN_REPLIES"), ("mentions.own_posts_watched", "OWN_POSTS_WATCHED"),
            ("mentions.per_hour", "MENTIONS_PER_HOUR"), ("mentions.per_pass", "MENTIONS_PER_PASS"), ("mentions.scrolls", "MENTION_SCROLLS"), ("mentions.skip_strangers", "SKIP_STRANGERS"),
            ("engage.like_sent", "LIKE_SENT"), ("engage.repost_sent", "REPOST_SENT"), ("engage.like_theirs", "LIKE_THEIRS"), ("engage.repost_theirs", "REPOST_THEIRS"), ("engage.follow_back", "FOLLOW_BACK"),
            ("engage.likes_per_day", "LIKES_PER_DAY"), ("engage.reposts_per_day", "REPOSTS_PER_DAY"), ("engage.follows_per_day", "FOLLOWS_PER_DAY"), ("engage.replies_per_day", "REPLIES_PER_DAY"),
            ("posting.enabled", "POSTING"), ("posting.per_day", "POSTS_PER_DAY"), ("posting.min_gap_minutes", "POST_MIN_GAP_MIN"), ("posting.max_chars", "POST_MAX_CHARS"), ("posting.thread_max", "THREAD_MAX"), ("posting.with_image", "POST_WITH_IMAGE"),
            ("watch.enabled", "WATCH"), ("watch.their_posts", "THEIR_POSTS"), ("watch.threads", "THREADS"),
            ("posting.from.saw_online", "POST_FROM_WEB"), ("posting.from.on_its_mind", "POST_FROM_MIND"),
        ],
        "reddit" => &[
            ("headless", "HEADLESS"), ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("max_recipients", "MAX_RECIPIENTS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("reload_interval_ms", "RELOAD_INTERVAL_MS"),
            ("accept_chat_invites", "ACCEPT_CHAT_INVITES"), ("subreddits", "SUBREDDITS"), ("check_shadowban", "CHECK_SHADOWBAN"), ("dry_run", "DRY_RUN"), ("proxy", "PROXY"),
            ("inbox.enabled", "INBOX"), ("inbox.replies", "INBOX_REPLIES"), ("inbox.mentions", "INBOX_MENTIONS"), ("inbox.per_hour", "INBOX_PER_HOUR"), ("inbox.per_pass", "INBOX_PER_PASS"), ("inbox.scrolls", "INBOX_SCROLLS"), ("inbox.skip_strangers", "SKIP_STRANGERS"),
            ("comments.enabled", "COMMENTS"), ("comments.per_day", "COMMENTS_PER_DAY"), ("comments.max_chars", "COMMENT_MAX_CHARS"), ("comments.fresh_only", "COMMENT_FRESH_ONLY"), ("comments.min_score", "COMMENT_MIN_SCORE"), ("comments.skip_locked", "SKIP_LOCKED"),
            ("posting.enabled", "POSTING"), ("posting.where", "POST_WHERE"), ("posting.per_day", "POSTS_PER_DAY"), ("posting.min_gap_minutes", "POST_MIN_GAP_MIN"), ("posting.max_chars", "POST_MAX_CHARS"), ("posting.with_image", "POST_WITH_IMAGE"), ("posting.flair", "POST_FLAIR"),
            ("engage.upvote_sent", "UPVOTE_SENT"), ("engage.upvote_theirs", "UPVOTE_THEIRS"), ("engage.save", "SAVE"), ("engage.join_subs", "JOIN_SUBS"), ("engage.follow_users", "FOLLOW_USERS"),
            ("engage.upvotes_per_day", "UPVOTES_PER_DAY"), ("engage.joins_per_day", "JOINS_PER_DAY"), ("engage.follows_per_day", "FOLLOWS_PER_DAY"), ("engage.replies_per_day", "REPLIES_PER_DAY"),
            ("watch.enabled", "WATCH"), ("watch.their_posts", "THEIR_POSTS"), ("watch.threads", "THREADS"), ("watch.links", "LINKS"),
            ("posting.from.saw_online", "POST_FROM_WEB"), ("posting.from.on_its_mind", "POST_FROM_MIND"),
        ],
        "whatsapp" => &[
            ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("burst_ms", "BURST_MS"), ("accept_unknown", "ACCEPT_UNKNOWN"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("dry_run", "DRY_RUN"),
            ("presence.online", "ONLINE"), ("presence.typing", "TYPING"), ("presence.read_receipts", "READ_RECEIPTS"),
            ("groups.enabled", "GROUPS"), ("groups.only_when_named", "ONLY_WHEN_NAMED"), ("groups.max_per_pass", "GROUPS_PER_PASS"), ("groups.leave_on_request", "LEAVE_ON_REQUEST"),
            ("status.watch", "STATUS_WATCH"), ("status.post", "STATUS_POST"), ("status.per_day", "STATUS_PER_DAY"),
            ("calls.decline", "DECLINE_CALLS"), ("calls.say_why", "CALL_SAY_WHY"), ("calls.text", "CALL_TEXT"),
            ("media.voice_notes", "VOICE_NOTES"), ("media.pictures", "PICTURES"), ("watch.enabled", "WATCH"), ("watch.their_status", "THEIR_STATUS"),
        ],
        "imessage" => &[
            ("poll_interval_ms", "POLL_INTERVAL_MS"), ("response_timeout_ms", "RESPONSE_TIMEOUT_MS"), ("burst_ms", "BURST_MS"),
            ("min_send_gap_ms", "MIN_SEND_GAP_MS"), ("max_send_gap_ms", "MAX_SEND_GAP_MS"), ("max_sends_per_hour", "MAX_SENDS_PER_HOUR"), ("quiet_hours", "QUIET_HOURS"), ("dry_run", "DRY_RUN"),
            ("read_receipts", "READ_RECEIPTS"), ("typing_indicator", "TYPING"), ("tapbacks", "TAPBACKS"), ("effects", "EFFECTS"), ("fix_typos", "FIX_TYPOS"), ("voice_notes", "VOICE_NOTES"),
            ("groups", "GROUPS"), ("answer_sms", "ANSWER_SMS"), ("facetime_text", "CALL_TEXT"), ("send_method", "SEND_METHOD"), ("thread_replies", "THREAD_REPLIES"),
        ],
        _ => &[],
    }
}

/// The settings, as its environment. What is written there or in .env already goes before them.
fn from_settings(kind: &Kind, cfg: &Value, set: impl Fn(&str) -> bool) -> IndexMap<String, String> {
    let own = |key: &str| get(cfg, &format!("{}.{key}", kind.id)).filter(|v| py::truthy(v));
    let bot = |key: &str| get(cfg, &format!("bot.{key}")).filter(|v| py::truthy(v));
    let written = settings(kind.id).iter().filter_map(|(key, name)| Some((*name, get(cfg, &format!("{}.{key}", kind.id)).filter(|v| !v.is_null() && *v != "")?)));
    // It accepts a request after a while, as Discord does.
    let accepts = [("ACCEPT_DELAY_MIN", "min"), ("ACCEPT_DELAY_MAX", "max")].into_iter().filter(|_| kind.browser).map(|(name, end)| (name, get(cfg, &format!("bot.friend_requests.accept_delay_{end}")).filter(|v| !v.is_null())));
    let named = [("TRIGGER", bot("trigger")), ("NIGHT_HOURS", bot("night_invisible.hours"))].into_iter().filter(|_| kind.id != "snapchat");
    let besides = [("LOCALE", own("locale").or(bot("locale"))), ("TIMEZONE", own("timezone").or(bot("timezone")))].into_iter().chain(accepts).chain(named);
    written.chain(besides.filter_map(|(name, v)| Some((name, v?)))).map(|(name, v)| (format!("{}_{name}", kind.env), v))
        .filter(|(name, _)| !set(name)).map(|(name, v)| {
            let v = match v { Value::Bool(b) => b.to_string(), v if name.contains("_ACCEPT_DELAY_") => py::int(v).map(|n| n.to_string()).unwrap_or_default(), v => py::text(v) };
            (name, v)
        }).collect()
}

/// Paced like a person, and in careful mode slower and with nothing public.
fn toned_down(all: &mut IndexMap<String, String>, careful: &Careful, dice: &mut Dice) {
    const PUBLIC: [&str; 21] = ["ACCEPT_MESSAGE_REQUESTS", "ACCEPT_FOLLOW_REQUESTS", "ACCEPT_CHAT_INVITES", "AUTO_ADD_FRIENDS", "COMMENT", "MENTION", "INBOX", "LIKE_", "UPVOTE_", "REPOST_", "FOLLOW_", "JOIN_SUBS", "SAVE", "NOTES", "VISITS", "FORYOU",
        "REELS", "POSTING", "POSTS_PER_DAY", "STATUS_POST", "STORIES_POST"];
    const MORE: [&str; 4] = ["STORY_POST", "LIVE", "VOICE_NOTES", "FOLLOW_HOST"];
    for (name, v) in all.iter_mut() {
        let (key, n) = (name.to_uppercase(), v.trim().parse::<i64>().ok());
        let ends = |with: &[&str]| with.iter().any(|w| key.ends_with(w));
        // Never reloading is a 0, and stays one.
        if ends(&["_POLL_INTERVAL_MS", "_RELOAD_INTERVAL_MS"]) { if let Some(n) = n && (n > 0 || !key.contains("_RELOAD_")) { *v = varied(n, dice).to_string() } continue }
        if !careful.on { continue }
        if ends(&["_MAX_SENDS_PER_HOUR"]) { if let Some(n) = n { *v = careful.rate(n).to_string() } }
        else if ends(&["_MIN_SEND_GAP_MS", "_MAX_SEND_GAP_MS", "_VERIFY_WAIT_MS"]) { if let Some(n) = n { *v = careful.longer(n).to_string() } }
        else if PUBLIC.iter().chain(&MORE).any(|p| key.contains(p)) { *v = "false".into() }
    }
}

/// The runners as this build has them, beside the packages they need. Where they are run from, and which of them are new.
fn in_place(data: &Path) -> (PathBuf, Vec<String>) {
    let (from, to) = (programs::source(), data.join("snapchat"));
    let has = |d: &Path| d.join("node_modules").is_dir();
    // A source checkout with its own packages is run as it is.
    if !from.join("snapchat_runner.js").exists() || has(&from) && !has(&to) { return (from, Vec::new()) }
    let _ = fs::create_dir_all(&to);
    let mut names: Vec<String> = fs::read_dir(&from).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.ends_with(".js") || n.ends_with(".mjs") || n == "package.json").collect();
    names.sort();
    names.retain(|n| fs::read(from.join(n)).is_ok_and(|new| fs::read(to.join(n)).ok().as_ref() != Some(&new) && fs::write(to.join(n), new).is_ok()));
    (to, names)
}

impl Bridge {
    /// What is in .env, and with it the settings.
    pub(super) fn environment(&self, cfg: &Value, careful: &Careful) -> IndexMap<String, String> {
        let mut all = env::read(&self.paths);
        let own = from_settings(self.kind, cfg, |k| all.contains_key(k) || std::env::var_os(k).is_some());
        all.extend(own);
        toned_down(&mut all, careful, &mut lock(&self.dice));
        all
    }

    pub(super) async fn start_runner(self: Arc<Self>) -> Option<Runner> { self.aside(|b| b.started()).await }

    fn started(&self) -> Option<Runner> {
        let (name, kind) = (self.on.name, self.kind);
        let key = |k: &str| format!("{}_{k}", kind.env);
        if self.var(&key("SPAWN_NODE")).is_some_and(|v| v.eq_ignore_ascii_case("false")) {
            self.say(&format!("Node runner auto-start disabled ({}=false), start it yourself.", key("SPAWN_NODE")));
            return None
        }
        let Some(node) = machine::which("node") else { self.wrong(name, &format!("Node.js not found in PATH - install it from nodejs.org or use the {name} page in the web UI.")); return None };
        let (folder, new) = in_place(&self.paths.data);
        if !new.is_empty() { self.say(&format!("Snapchat runner updated from this build: {}", new.join(", "))) }
        let program = folder.join(kind.runner);
        if !program.exists() { self.wrong(name, &format!("Runner not found: {}", program.display())); return None }
        if !folder.join("node_modules").is_dir() {
            self.wrong(name, &format!("Node deps not installed - use the {name} page in the web UI, or: cd platforms/snapchat && npm install"));
            return None
        }

        // Without a browser every one of its starts would end the same way.
        let found = |again| Handle::current().block_on(programs::browser(&self.paths, again)).is_some();
        if kind.browser && programs::installed_browser().is_none() && !found(false) && !found(true) {
            self.wrong(name, &format!("Puppeteer's Chrome is missing or was only partly downloaded. Open the {name} page in the app and run the installer again, it clears the partial download and refetches it."));
            return None
        }

        let cfg = self.cfg_now().1;
        let careful = Careful::of(&cfg);
        // What is in .env is in the environment of everything the app starts.
        let mut all = self.environment(&cfg, &careful);
        // The one people use on this computer, when there is one.
        const BROWSER: &str = "PUPPETEER_EXECUTABLE_PATH";
        if kind.browser && !all.contains_key(BROWSER) && std::env::var_os(BROWSER).is_none() && let Some((what, path)) = programs::installed_browser() {
            self.say(&format!("{name} browser: {what} ({})", path.display()));
            all.insert(BROWSER.into(), path.to_string_lossy().into());
        }
        if careful.on { self.say("[Stealth] Careful mode is on: this account runs slower, quieter, and does nothing public.") }
        if let Some(proxy) = all.get(&key(&format!("PROXY_{}", self.n))).map(|p| p.trim().to_string()).filter(|p| !p.is_empty()) { all.insert(key("PROXY"), proxy); }
        let data = self.paths.data.to_string_lossy().to_string();
        if self.goes_out().is_some() { all.insert(key("DOTENV_PATH"), self.paths.config(".env").to_string_lossy().into()); }
        all.extend([(key("ACCOUNT_INDEX"), self.n.to_string()), (key("DATA_DIR"), data.clone()), ("SNAP_DATA_DIR".into(), data), ("SNAP_DOTENV_PATH".into(), self.paths.config(".env").to_string_lossy().into()), ("LLMSELFBOT_HELD".into(), "1".into())]);
        match self.spawn(&node, &program, &folder, &all) {
            Ok(r) => { self.say(&format!("Node runner started (PID {}, account #{})", r.node.id().unwrap_or_default(), self.n)); Some(r) }
            Err(e) => { self.wrong(name, &format!("Could not start Node runner: {}", py::os_error(&e))); None }
        }
    }

    fn spawn(&self, node: &Path, program: &Path, folder: &Path, env: &IndexMap<String, String>) -> io::Result<Runner> {
        // What it prints and its errors are one thing, in the order they came.
        let (out, to) = io::pipe()?;
        let mut cmd = machine::quiet(node);
        cmd.arg(program).current_dir(folder).envs(env).stdin(Stdio::piped()).stdout(to.try_clone()?).stderr(to).kill_on_drop(true);
        for own in ["LLMSELFBOT_FRONT", "LLMSELFBOT_ARGV", "LLMSELFBOT_TOLD"] { cmd.env_remove(own); }
        let mut node = cmd.spawn()?;
        // The command has the other end of the pipe until it is gone: without this, reading would never end.
        drop(cmd);
        let (logs, id) = (self.logs.clone(), self.id.clone());
        std::thread::Builder::new().name(format!("log-{id}")).stack_size(256 << 10).spawn(move || {
            let (mut out, mut line) = (BufReader::new(out), Vec::new());
            while out.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let said = String::from_utf8_lossy(&line);
                if !said.trim().is_empty() { logs.add(&id, said.trim_end_matches(['\r', '\n']), None) }
                line.clear();
            }
        })?;
        Ok(Runner { held: node.stdin.take(), node })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn its_settings() {
        let kind = super::super::KINDS.iter().find(|k| k.id == "whatsapp").unwrap();
        let cfg = json!({ "whatsapp": { "poll_interval_ms": 10000, "accept_unknown": true, "quiet_hours": "", "max_sends_per_hour": 20, "min_send_gap_ms": 500, "status": { "post": true }, "calls": { "text": null }, "locale": "" },
            "bot": { "trigger": "Alicia, Ali", "locale": "fr-FR", "night_invisible": { "hours": "1-7" } } });
        let mut all = from_settings(kind, &cfg, |k| k == "WHATSAPP_TRIGGER");
        let was: Vec<(&str, &str)> = all.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(was, [("WHATSAPP_POLL_INTERVAL_MS", "10000"), ("WHATSAPP_ACCEPT_UNKNOWN", "true"), ("WHATSAPP_MIN_SEND_GAP_MS", "500"), ("WHATSAPP_MAX_SENDS_PER_HOUR", "20"), ("WHATSAPP_STATUS_POST", "true"), ("WHATSAPP_LOCALE", "fr-FR"), ("WHATSAPP_NIGHT_HOURS", "1-7")]);
        toned_down(&mut all, &Careful::of(&json!({ "bot": { "conservative": { "enabled": true } } })), &mut Dice::told(vec![0.5]));
        assert_eq!(["POLL_INTERVAL_MS", "MIN_SEND_GAP_MS", "MAX_SENDS_PER_HOUR", "STATUS_POST", "ACCEPT_UNKNOWN"].map(|k| &*all[&format!("WHATSAPP_{k}")]), ["10000", "1000", "8", "false", "true"]);
        let mut never = IndexMap::from([("X_RELOAD_INTERVAL_MS".to_string(), "0".to_string())]);
        toned_down(&mut never, &Careful::of(&json!({})), &mut Dice::told(vec![0.9]));
        assert_eq!(never["X_RELOAD_INTERVAL_MS"], "0");
    }
}
