//! A person's own Telegram account, through the protocol Telegram publishes for its apps (app/platforms/telegram/client.py): being
//! connected, what comes in, and doing things. What to answer, and when, is the bridge's (bridge/telegram.rs) and the engine's.
mod door;
pub mod signin;
pub mod pace;
pub mod what;
mod wire;
pub mod who;

use crate::{address::Proxy, clock, dice::Dice, gallery::lock, pictures, py};
use door::Kept;
use grammers_client::{Client, InvocationError, SenderPool, client::ClientConfiguration, sender::{ConnectionParams, NoRetries, SenderPoolFatHandle, UpdatesConfiguration, UpdatesReceiver}, tl::{self, RemoteCall, enums::{self, InputPeer, Peer, Update}, functions as f, types as t}};
use pace::Pace;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet, VecDeque}, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Duration};
use tokio::{fs::File, io::AsyncWriteExt, time::sleep};
use who::Known;

/// What went wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// Telegram asked it to wait so many seconds before it does that again.
    Flood(i64, &'static str),
    /// The sign-in is no good any more: a person has to sign it in again.
    Out,
    /// It wasn't there, or not reached.
    Lost(String),
    No(String),
}

pub const OUT: &str = "Telegram no longer takes this sign-in. Sign the account in again.";

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Trouble::Flood(n, _) => write!(f, "Telegram asked to wait {n} s before doing that again."), Trouble::Out => f.write_str(OUT), Trouble::Lost(why) | Trouble::No(why) => f.write_str(why) }
    }
}

type Got<T> = Result<T, Trouble>;
fn no<T>(why: impl Into<String>) -> Got<T> { Err(Trouble::No(why.into())) }

/// What comes in.
pub enum Came {
    Message(Box<t::Message>), Edited(Box<t::Message>),
    /// In which supergroup or channel, if in one.
    Deleted(Option<i64>, Vec<i32>),
    Typing(String), Reacted(Peer, i32, enums::MessageReactions),
    /// Somebody calls: who, and which call.
    Calling(i64, enums::InputPhoneCall),
}

pub struct Telegram {
    client: Client, handle: SenderPoolFatHandle, session: Arc<Kept>,
    pub me: Known,
    pub pace: Mutex<Pace>,
    known: Mutex<HashMap<String, Known>>,
    /// What it wrote itself comes in like everything else. Not known yet while it is still being sent.
    sending: tokio::sync::Mutex<()>, sent: Mutex<VecDeque<String>>,
    /// When it last asked for all its chats to find one.
    looked: Mutex<f64>,
    runner: tokio::task::JoinHandle<()>,
}

/// Its connection ends with it.
impl Drop for Telegram { fn drop(&mut self) { self.handle.quit(); self.runner.abort() } }

fn trouble(e: InvocationError, doing: &'static str) -> Trouble {
    match e {
        InvocationError::Rpc(e) => match &*e.name {
            "FLOOD_WAIT" | "FLOOD_PREMIUM_WAIT" | "SLOWMODE_WAIT" => Trouble::Flood(e.value.unwrap_or(0).into(), doing),
            "PEER_FLOOD" => Trouble::Flood(3600, doing),
            "USER_IS_BLOCKED" => Trouble::No("They blocked this account.".into()),
            "INPUT_USER_DEACTIVATED" => Trouble::No("Their Telegram account is gone.".into()),
            "CHAT_WRITE_FORBIDDEN" | "USER_BANNED_IN_CHANNEL" => Trouble::No("It is not allowed to write there.".into()),
            "USER_PRIVACY_RESTRICTED" => Trouble::No("Their settings do not let it write to them.".into()),
            _ if e.code == 401 => Trouble::Out,
            _ if e.code >= 500 || e.code < 0 => Trouble::Lost(e.name),
            _ => Trouble::No(e.name),
        },
        InvocationError::Io(e) => Trouble::Lost(py::os_error(&e)),
        InvocationError::Dropped(why) => Trouble::Lost(why.into()),
        // Only a number (wire.rs): it doesn't know the key of the session, or wants no more of this for now.
        e => match e.to_string() { why if why.contains("bad status") => if why.contains("-404)") { Trouble::Out } else { Trouble::Lost(why) }, why if matches!(e, InvocationError::Transport(_)) => Trouble::Lost(why), why => Trouble::No(why) },
    }
}

fn by_chance() -> i64 { getrandom::u64().unwrap_or(1) as i64 }

/// The reactions Telegram has, written as it writes them, and the nearest it has to the one it lacks that is used the most.
fn reaction(emoji: &str) -> String { let plain = emoji.replace('\u{fe0f}', ""); if plain == "😂" { "🤣".into() } else { plain } }

impl Telegram {
    /// Signs in with what is kept of an earlier time.
    pub async fn connect(session: &str, api_id: i32, proxy: Option<Proxy>, pace: Pace) -> Got<(Self, UpdatesReceiver)> {
        let (mut new, updates) = Self::line(Kept::of(session, proxy).ok_or(Trouble::Out)?, api_id, pace);
        let got = new.once(&f::users::GetUsers { id: vec![enums::InputUser::UserSelf] }, "signing in").await?;
        let Some(me) = got.first().and_then(Known::user) else { return Err(Trouble::Out) };
        new.learn(&got, &[]).await;
        new.me = me;
        let updates = UpdatesReceiver::create(new.handle.thin.clone(), new.handle.session.clone(), updates, UpdatesConfiguration { catch_up: false }).await.map_err(|e| Trouble::Lost(e.to_string()))?;
        Ok((new, updates))
    }

    /// The way to Telegram. It connects when something is first asked.
    fn line(session: Kept, api_id: i32, pace: Pace) -> (Self, tokio::sync::mpsc::Receiver<grammers_session::updates::UpdatesLike>) {
        let session = Arc::new(session);
        let how = ConnectionParams { device_model: "Desktop".into(), system_version: "Windows".into(), app_version: "1.0".into(), system_lang_code: "en".into(), lang_code: "en".into(), retry_policy: Box::new(NoRetries), transport: Box::new(wire::wire), ..ConnectionParams::default() };
        let SenderPool { runner, handle, updates } = SenderPool::with_configuration(session.clone(), api_id, how);
        let client = Client::with_configuration(handle.clone(), ClientConfiguration { auto_cache_peers: false });
        (Telegram { client, handle, session, me: Known::default(), pace: Mutex::new(pace), known: Mutex::default(), sending: Default::default(), sent: Mutex::default(), looked: Mutex::default(), runner: tokio::spawn(runner.run()) }, updates)
    }

    /// Asks Telegram for something, and why it wasn't had. What the proxy says goes before what is seen from here.
    async fn once<R: RemoteCall>(&self, ask: &R, doing: &'static str) -> Got<R::Return> {
        self.client.invoke(ask).await.map_err(|e| match trouble(e, doing) { Trouble::Lost(why) => Trouble::Lost(self.by_proxy(why)), t => t })
    }
    fn by_proxy(&self, why: String) -> String { self.session.trouble().map_or(why, |w| format!("the proxy: {w}")) }

    /// The same, and again when the connection broke meanwhile: the same thing isn't done twice, Telegram sees that it is one.
    async fn ask<R: RemoteCall>(&self, ask: &R, doing: &'static str) -> Got<R::Return> {
        for wait in [500, 1500, 4000] {
            match self.once(ask, doing).await { Err(Trouble::Lost(_)) => sleep(Duration::from_millis(wait)).await, got => return self.held(got) }
        }
        self.held(self.once(ask, doing).await)
    }
    fn held<T>(&self, got: Got<T>) -> Got<T> { if let Err(Trouble::Flood(n, _)) = &got { lock(&self.pace).hold(clock::now() + *n as f64) } got }

    // ── Who is who ──────────────────────────────────────────────────────────────────────────────────────────────────────
    /// Whether it is there, asked again after it wasn't.
    pub async fn there_again(&self) -> Got<()> { self.once(&f::updates::GetState {}, "listening").await.map(|_| ()) }
    /// Its connection is over for good: another one has to be made.
    pub fn over(&self) -> bool { self.runner.is_finished() }

    /// Whoever comes with an answer. Without the number that is needed to write to them, what was known of them stays.
    async fn learn(&self, users: &[enums::User], chats: &[enums::Chat]) {
        for u in users { let _ = self.handle.session.cache_peer(u.into()).await; }
        for c in chats { let _ = self.handle.session.cache_peer(c.into()).await; }
        let mut known = lock(&self.known);
        for k in users.iter().filter_map(Known::user).chain(chats.iter().filter_map(Known::chat)) {
            match known.get_mut(&k.id) { Some(old) if k.peer.is_none() && old.peer.is_some() => {} _ => { known.insert(k.id.clone(), k); } }
        }
    }

    pub fn known(&self, id: &str) -> Option<Known> { lock(&self.known).get(id).cloned() }

    async fn there(&self, id: &str) -> Got<Known> {
        let had = || self.known(id).filter(|k| k.peer.is_some());
        if let Some(k) = had() { return Ok(k) }
        let Some((group, n)) = who::number(id) else { return no(format!("{id} is not a Telegram chat")) };
        // Not since it started. Its chats say, but not every time it is asked.
        let now = clock::now();
        if now - std::mem::replace(&mut *lock(&self.looked), now) > 60.0 || self.known(id).is_none() { self.chats(100, true).await?; }
        if let Some(k) = had() { return Ok(k) }
        if group && let Ok(enums::messages::Chats::Chats(t::messages::Chats { chats })) = self.ask(&f::messages::GetChats { id: vec![n] }, "looking for a chat").await { self.learn(&[], &chats).await }
        had().ok_or_else(|| Trouble::No(format!("Telegram does not know {id}")))
    }

    async fn peer(&self, id: &str) -> Got<InputPeer> { Ok(self.there(id).await?.peer.expect("looked for")) }

    /// Who wrote a message, and where. Of the shortest ones Telegram only says the numbers.
    pub async fn about(&self, m: &t::Message) -> (Known, Known) {
        let chat = who::of(&m.peer_id);
        let by = m.from_id.as_ref().map_or(chat.clone(), who::of);
        let missing = |id: &str| self.known(id).is_none_or(|k| k.peer.is_none());
        if !matches!(m.peer_id, Peer::Channel(_)) && (missing(&chat) || missing(&by)) {
            let ask = f::messages::GetMessages { id: vec![t::InputMessageId { id: m.id }.into()] };
            if let Ok(got) = self.ask(&ask, "reading").await { self.page(got).await; }
        }
        let named = |id: String| self.known(&id).unwrap_or(Known { name: id.clone(), group: id.starts_with("tgg_"), id, ..Known::default() });
        (named(chat), named(by))
    }

    /// The messages of an answer, and everyone in it learned.
    async fn page(&self, got: enums::messages::Messages) -> Vec<t::Message> {
        use enums::messages::Messages as M;
        let (all, users, chats) = match got {
            M::Messages(m) => (m.messages, m.users, m.chats), M::Slice(m) => (m.messages, m.users, m.chats), M::ChannelMessages(m) => (m.messages, m.users, m.chats), M::NotModified(_) => return Vec::new(),
        };
        self.learn(&users, &chats).await;
        all.into_iter().filter_map(|m| match m { enums::Message::Message(m) => Some(m), _ => None }).collect()
    }

    // ── What comes in ───────────────────────────────────────────────────────────────────────────────────────────────────
    pub async fn next(&self, from: &mut UpdatesReceiver) -> Got<Vec<Came>> {
        let (all, users, chats) = from.next().await.map_err(|e| trouble(e, "listening"))?;
        self.learn(&users, &chats).await;
        let words = |m| match m { enums::Message::Message(m) => Some(Box::new(m)), _ => None };
        Ok(all.into_iter().filter_map(|(u, _)| Some(match u {
            Update::NewMessage(u) => Came::Message(words(u.message)?),
            Update::NewChannelMessage(u) => Came::Message(words(u.message)?),
            Update::EditMessage(u) => Came::Edited(words(u.message)?),
            Update::EditChannelMessage(u) => Came::Edited(words(u.message)?),
            Update::DeleteMessages(u) => Came::Deleted(None, u.messages),
            Update::DeleteChannelMessages(u) => Came::Deleted(Some(u.channel_id), u.messages),
            Update::UserTyping(u) => Came::Typing(who::person(u.user_id)),
            Update::ChatUserTyping(u) => Came::Typing(who::group(u.chat_id)),
            Update::ChannelUserTyping(u) => Came::Typing(who::group(u.channel_id)),
            Update::MessageReactions(u) => Came::Reacted(u.peer, u.msg_id, u.reactions),
            Update::PhoneCall(u) => match u.phone_call { enums::PhoneCall::Requested(c) => Came::Calling(c.admin_id, t::InputPhoneCall { id: c.id, access_hash: c.access_hash }.into()), _ => return None },
            _ => return None,
        })).collect())
    }

    /// Whether this program sent it, not a person on their phone.
    pub async fn its_own(&self, key: &str) -> bool {
        let _until_sent = self.sending.lock().await;
        lock(&self.sent).iter().any(|k| k == key)
    }

    /// Whether what a message answers was said by the account.
    pub async fn answers_me(&self, m: &t::Message) -> bool {
        let Some(enums::MessageReplyHeader::Header(t::MessageReplyHeader { reply_to_msg_id: Some(id), .. })) = m.reply_to else { return false };
        let id = vec![t::InputMessageId { id }.into()];
        let got = match (&m.peer_id, self.known(&who::of(&m.peer_id)).and_then(|k| k.peer)) {
            (Peer::Channel(_), Some(InputPeer::Channel(c))) => self.ask(&f::channels::GetMessages { channel: t::InputChannel { channel_id: c.channel_id, access_hash: c.access_hash }.into(), id }, "reading").await,
            (Peer::Channel(_), _) => return false,
            _ => self.ask(&f::messages::GetMessages { id }, "reading").await,
        };
        match got { Ok(got) => self.page(got).await.iter().any(|m| m.out), Err(_) => false }
    }

    /// Brings what is in a message here, for the account to see or hear: which of those it is, and the file.
    pub async fn fetch(&self, m: &t::Message, folder: &Path) -> Got<Option<(&'static str, PathBuf)>> {
        let Some((what, ending, part)) = what::part(m) else { return Ok(None) };
        let to = folder.join(format!("tg_{:012x}{ending}", getrandom::u64().unwrap_or(0) >> 16));
        self.download(&part, &to).await?;
        Ok(Some((what, to)))
    }

    async fn download(&self, part: &what::Part, to: &Path) -> Got<()> {
        let disk = |e: std::io::Error| Trouble::No(py::os_error(&e));
        if let Some(folder) = to.parent() { tokio::fs::create_dir_all(folder).await.map_err(disk)? }
        let (half, mut from) = (to.with_extension("part"), self.client.iter_download(part));
        let mut file = File::create(&half).await.map_err(disk)?;
        let got = async {
            while let Some(some) = from.next().await.map_err(|e| trouble(e, "fetching a file"))? { file.write_all(&some).await.map_err(disk)? }
            file.flush().await.map_err(disk)
        }.await;
        drop(file);
        let got = match got { Ok(()) => tokio::fs::rename(&half, to).await.map_err(disk), no => no };
        if got.is_err() { let _ = tokio::fs::remove_file(&half).await; }
        got
    }

    // ── What it does ────────────────────────────────────────────────────────────────────────────────────────────────────
    /// The dots, for five seconds or so.
    pub async fn types(&self, chat: &str) -> Got<()> {
        self.once(&f::messages::SetTyping { peer: self.peer(chat).await?, top_msg_id: None, action: enums::SendMessageAction::SendMessageTypingAction }, "typing").await.map(|_| ())
    }

    /// Everything in a chat is read, as when somebody opens it.
    pub async fn read(&self, chat: &str) {
        let _ = match self.peer(chat).await {
            Ok(InputPeer::Channel(c)) => self.ask(&f::channels::ReadHistory { channel: t::InputChannel { channel_id: c.channel_id, access_hash: c.access_hash }.into(), max_id: 0 }, "reading").await.map(|_| ()),
            Ok(peer) => self.ask(&f::messages::ReadHistory { peer, max_id: 0 }, "reading").await.map(|_| ()),
            Err(e) => Err(e),
        };
    }

    /// Sends one message, and gives back what it is kept under.
    async fn sends<R: RemoteCall<Return = enums::Updates>>(&self, to: &Known, ask: &R, words: &str, dice: &Mutex<Dice>, doing: &'static str) -> Got<String> {
        let _until_sent = self.sending.lock().await;
        let mid = match self.ask(ask, doing).await {
            Ok(got) => self.which(got).await,
            // It had gone, and only the answer was lost.
            Err(Trouble::No(why)) if why == "RANDOM_ID_DUPLICATE" => None,
            Err(e) => return Err(e),
        };
        let mid = match mid { Some(mid) => mid, None => self.some(to, 5, "", 0).await?.iter().find(|m| m.out && m.message == words).map_or(0, |m| m.id) };
        lock(&self.pace).sent(clock::now(), &mut lock(dice));
        let key = to.key(mid);
        let mut sent = lock(&self.sent);
        sent.push_back(key.clone());
        while sent.len() > 200 { sent.pop_front(); }
        Ok(key)
    }

    /// What changed with something it did.
    async fn all(&self, got: enums::Updates) -> Vec<Update> {
        match got {
            enums::Updates::UpdateShort(u) => vec![u.update],
            enums::Updates::Updates(u) => { self.learn(&u.users, &u.chats).await; u.updates }
            enums::Updates::Combined(u) => { self.learn(&u.users, &u.chats).await; u.updates }
            _ => Vec::new(),
        }
    }

    /// The number of the message an answer says was sent.
    async fn which(&self, got: enums::Updates) -> Option<i32> {
        if let enums::Updates::UpdateShortSentMessage(u) = got { return Some(u.id) }
        self.all(got).await.iter().find_map(|u| match u { Update::MessageId(u) => Some(u.id), Update::NewMessage(t::UpdateNewMessage { message: enums::Message::Message(m), .. }) | Update::NewChannelMessage(t::UpdateNewChannelMessage { message: enums::Message::Message(m), .. }) if m.out => Some(m.id), _ => None })
    }

    pub async fn say(&self, chat: &str, words: &str, answers: Option<i32>, dice: &Mutex<Dice>) -> Got<String> {
        let to = self.there(chat).await?;
        let ask = f::messages::SendMessage {
            no_webpage: true, silent: false, background: false, clear_draft: false, noforwards: false, update_stickersets_order: false, invert_media: false, allow_paid_floodskip: false, peer: to.peer.clone().expect("looked for"), reply_to: answers.map(answering), message: words.into(),
            random_id: by_chance(), reply_markup: None, entities: None, schedule_date: None, schedule_repeat_period: None, send_as: None, quick_reply_shortcut: None, effect: None, allow_paid_stars: None, suggested_post: None, rich_message: None,
        };
        self.sends(&to, &ask, words, dice, "sending").await
    }

    /// A picture, a voice message, or any other file.
    pub async fn send_file(&self, chat: &str, file: &Path, words: &str, voice: bool, answers: Option<i32>, dice: &Mutex<Dice>) -> Got<String> {
        let to = self.there(chat).await?;
        let mut data = tokio::fs::read(file).await.map_err(|e| Trouble::No(py::os_error(&e)))?;
        let mut name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
        let mut kind = crate::gallery::ending(&name);
        if matches!(&*kind, "png" | "jpg" | "jpeg" | "webp") {
            let (as_it_is, ready) = (kind != "webp", tokio::task::spawn_blocking(move || photo(data)).await.map_err(|e| Trouble::No(e.to_string()))?);
            let (made, new) = ready.map_err(Trouble::No)?;
            data = made;
            if new || !as_it_is { (kind, name) = ("jpg".into(), format!("{}.jpg", crate::gallery::stem(&name))) }
        }
        let size = data.len();
        let up = self.client.upload_stream(&mut &*data, size, name.clone()).await.map_err(|e| Trouble::Lost(py::os_error(&e)))?;
        let media = if matches!(&*kind, "png" | "jpg" | "jpeg") { t::InputMediaUploadedPhoto { spoiler: false, live_photo: false, file: up.raw, stickers: None, ttl_seconds: None, video: None }.into() } else {
            let mut about = vec![t::DocumentAttributeFilename { file_name: name }.into()];
            if voice { about.push(t::DocumentAttributeAudio { voice: true, duration: 0, title: None, performer: None, waveform: None }.into()) }
            t::InputMediaUploadedDocument { nosound_video: false, force_file: false, spoiler: false, file: up.raw, thumb: None, mime_type: if kind == "ogg" { "audio/ogg".into() } else { format!("image/{kind}") }, attributes: about, stickers: None, video_cover: None, video_timestamp: None, ttl_seconds: None }.into()
        };
        let ask = f::messages::SendMedia {
            silent: false, background: false, clear_draft: false, noforwards: false, update_stickersets_order: false, invert_media: false, allow_paid_floodskip: false, peer: to.peer.clone().expect("looked for"), reply_to: answers.map(answering), media, message: words.into(),
            random_id: by_chance(), reply_markup: None, entities: None, schedule_date: None, schedule_repeat_period: None, send_as: None, quick_reply_shortcut: None, effect: None, allow_paid_stars: None, suggested_post: None,
        };
        self.sends(&to, &ask, words, dice, "sending a file").await
    }

    /// Reacts to a message, or takes that back. What is on it then, when Telegram says.
    pub async fn react(&self, chat: &str, mid: i32, emoji: Option<&str>) -> Got<Option<Value>> {
        let with = emoji.map(|e| t::ReactionEmoji { emoticon: reaction(e) }.into()).into_iter().collect();
        let got = self.ask(&f::messages::SendReaction { big: false, add_to_recent: false, peer: self.peer(chat).await?, msg_id: mid, reaction: Some(with) }, "reacting").await?;
        Ok(self.all(got).await.iter().find_map(|u| match u { Update::MessageReactions(u) => Some(what::reactions(&u.reactions)), _ => None }))
    }

    /// Says something it wrote in other words.
    pub async fn edit(&self, chat: &str, mid: i32, words: &str) -> Got<()> {
        let ask = f::messages::EditMessage { no_webpage: true, invert_media: false, peer: self.peer(chat).await?, id: mid, message: Some(words.into()), media: None, reply_markup: None, entities: None, schedule_date: None, schedule_repeat_period: None, quick_reply_shortcut_id: None, rich_message: None };
        self.ask(&ask, "editing").await.map(|_| ())
    }

    /// The call somebody tries is not taken.
    pub async fn hang_up(&self, call: enums::InputPhoneCall) -> Got<()> {
        self.ask(&f::phone::DiscardCall { video: false, peer: call, duration: 0, reason: enums::PhoneCallDiscardReason::Busy, connection_id: 0 }, "declining a call").await.map(|_| ())
    }

    pub async fn online(&self, on: bool) { let _ = self.ask(&f::account::UpdateStatus { offline: !on }, "saying it is there").await; }

    // ── What there is ───────────────────────────────────────────────────────────────────────────────────────────────────
    /// Some messages of a chat, the newest first.
    async fn some(&self, chat: &Known, most: i32, words: &str, before: i32) -> Got<Vec<t::Message>> {
        let peer = chat.peer.clone().expect("looked for");
        let got = if words.is_empty() { self.ask(&f::messages::GetHistory { peer, offset_id: before, offset_date: 0, add_offset: 0, limit: most, max_id: 0, min_id: 0, hash: 0 }, "reading").await? } else {
            self.ask(&f::messages::Search { peer, q: words.into(), from_id: None, saved_peer_id: None, saved_reaction: None, top_msg_id: None, filter: enums::MessagesFilter::InputMessagesFilterEmpty, min_date: 0, max_date: 0, offset_id: before, add_offset: 0, limit: most, max_id: 0, min_id: 0, hash: 0 }, "searching").await?
        };
        Ok(self.page(got).await)
    }

    /// What was said in a chat, the oldest first, as it is kept.
    pub async fn history(&self, chat: &str, most: i32) -> Got<Vec<Value>> {
        let chat = self.there(chat).await?;
        let mut all = self.some(&chat, most.clamp(1, 100), "", 0).await?;
        all.reverse();
        Ok(all.iter().map(|m| what::row(m, m.from_id.as_ref().filter(|_| chat.group).and_then(|p| self.known(&who::of(p))).map(|k| k.name).as_deref())).collect())
    }

    /// Its chats, the newest first. `every`: the channels it follows too.
    pub async fn chats(&self, most: i32, every: bool) -> Got<Vec<Known>> {
        let ask = f::messages::GetDialogs { exclude_pinned: false, folder_id: None, offset_date: 0, offset_id: 0, offset_peer: InputPeer::Empty, limit: most.clamp(1, 100), hash: 0 };
        use enums::messages::Dialogs as D;
        let (all, users, chats) = match self.ask(&ask, "reading its chats").await? { D::Dialogs(d) => (d.dialogs, d.users, d.chats), D::Slice(d) => (d.dialogs, d.users, d.chats), D::NotModified(_) => return Ok(Vec::new()) };
        self.learn(&users, &chats).await;
        let mut had = HashSet::new();
        Ok(all.iter().filter_map(|d| match d { enums::Dialog::Dialog(d) => Some(who::of(&d.peer)), _ => None }).filter(|id| had.insert(id.clone())).filter_map(|id| self.known(&id)).filter(|k| every || !k.channel).collect())
    }

    /// The picture somebody has, into a file. Which one it is, so it is fetched once.
    pub async fn face(&self, k: &Known, to: &Path) -> Got<()> {
        let (Some(peer), Some((photo_id, dc))) = (k.peer.clone(), k.face) else { return no("no picture") };
        self.download(&what::Part { at: t::InputPeerPhotoFileLocation { big: true, peer, photo_id }.into(), size: 0, dc }, to).await
    }

    /// Finds somebody by their @username or their number, which puts them in the account's contacts too.
    pub async fn find(&self, new: &str) -> Got<Known> {
        let name = new.trim().trim_start_matches('@');
        let named = new.trim().starts_with('@') || (4..=32).contains(&name.len()) && name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
        let (users, chats) = if named {
            let enums::contacts::ResolvedPeer::Peer(got) = self.ask(&f::contacts::ResolveUsername { username: name.into(), referer: None }, "looking somebody up").await.map_err(|e| match e { Trouble::No(w) if w.starts_with("USERNAME_") => Trouble::No(format!("Nobody on Telegram is called @{name}.")), e => e })?;
            (got.users, got.chats)
        } else {
            let digits: String = new.chars().filter(char::is_ascii_digit).collect();
            if !(6..=20).contains(&digits.len()) { return no("That is not a @username or a phone number.") }
            let one = t::InputPhoneContact { client_id: 0, phone: format!("+{digits}"), first_name: format!("+{digits}"), last_name: String::new(), note: None };
            let enums::contacts::ImportedContacts::Contacts(got) = self.ask(&f::contacts::ImportContacts { contacts: vec![one.into()] }, "adding a contact").await?;
            if got.users.is_empty() { return no("Nobody on Telegram has that number.") }
            (got.users, Vec::new())
        };
        self.learn(&users, &chats).await;
        users.iter().find_map(Known::user).or_else(|| chats.iter().find_map(Known::chat)).ok_or_else(|| Trouble::No("Nobody on Telegram is called that.".into()))
    }

    /// Who it is, as the pages are told.
    pub fn who(&self) -> Value {
        let k = &self.me;
        json!({ "id": who::number(&k.id).map_or(0, |(_, n)| n), "username": k.username, "name": k.name, "phone": k.phone, "premium": k.premium })
    }
}

fn answering(id: i32) -> enums::InputReplyTo {
    t::InputReplyToMessage { reply_to_msg_id: id, top_msg_id: None, reply_to_peer_id: None, quote_text: None, quote_entities: None, quote_offset: None, monoforum_peer_id: None, todo_item_id: None, poll_option: None, quote_rich: None }.into()
}

/// A picture as Telegram takes photos: neither too big nor too heavy. Whether it had to be made anew for that.
fn photo(data: Vec<u8>) -> Result<(Vec<u8>, bool), String> {
    const SIDE: u32 = 2560;
    let (w, h) = pictures::size(&data)?;
    let plain = data.starts_with(b"\xff\xd8") || data.starts_with(b"\x89PNG");
    if plain && w.max(h) <= SIDE && data.len() <= 10_000_000 { return Ok((data, false)) }
    let p = pictures::flat(pictures::within(&pictures::open(&data, SIDE)?, SIDE));
    Ok((pictures::photo(&p.into_rgb8(), 87, None)?, true))
}
