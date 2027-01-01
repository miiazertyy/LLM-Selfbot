//! What WhatsApp says, made plain: who somebody is, which chat it is, and what is in a message (app/platforms/snapchat/whatsappbot.js).
use crate::py;
use regex_lite::Regex;
use std::sync::{Arc, LazyLock};
use whatsapp_rust::{Jid, wacore_binary::JidExt, wacore::{download::Downloadable, types::message::MessageInfo}, waproto::whatsapp as wa};

/// Somebody, by their number. WhatsApp keeps some numbers to itself and has an id of its own for those: that, behind a 0, which no
/// number starts with.
pub fn who(j: &Jid) -> String { if j.is_pn() { j.user.to_string() } else if j.is_lid() { format!("0{}", j.user) } else { String::new() } }
/// The chat with them, or a group's. Nothing for a status: that is nobody's.
pub fn chat(j: &Jid) -> String {
    if j.is_group() { return format!("wag_{}", j.user.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>()) }
    match who(j) { w if w.is_empty() => w, w => format!("wa_{w}") }
}
/// And back: whom a chat is with.
pub fn jid(chat: &str) -> Option<Jid> {
    static CHAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:wa_(\d{5,20})|wag_([A-Za-z0-9-]{5,40}))$").unwrap());
    let c = CHAT.captures(chat)?;
    if let Some(g) = c.get(2) { return format!("{}@g.us", g.as_str()).parse().ok() }
    let n = c.get(1)?.as_str();
    Some(match n.strip_prefix('0') { Some(hidden) => Jid::lid(hidden), None => Jid::pn(n) })
}
pub fn is_group(chat: &str) -> bool { chat.starts_with("wag_") }

/// Its own number, and its own hidden id.
#[derive(Clone, Default)]
pub struct Me { pub number: String, pub hidden: String, pub name: String }
impl Me { pub fn is(&self, j: &Jid) -> bool { j.is_pn() && *j.user == *self.number || j.is_lid() && !self.hidden.is_empty() && *j.user == *self.hidden } }

/// What it answers: its id, whether that was something of the account's own, and what it said.
#[derive(Clone)]
pub struct Quote { pub id: String, pub mine: bool, pub text: String }

/// What a message did instead of saying something.
#[derive(Clone)]
pub enum Did { Said, Reacted { to: String, emoji: String }, TookBack(String), Changed { id: String, text: String }, Nothing }

#[derive(Clone)]
pub struct Message {
    pub id: String, pub chat: String, pub group: bool, pub status: bool, pub mine: bool,
    /// Who wrote it: what they are known by, WhatsApp's id for them, and what they call themselves.
    pub by: String, pub from: Jid, pub name: String,
    pub text: String, pub kind: &'static str, pub quote: Option<Quote>, pub named: bool, pub did: Did,
    /// When, in ms, and whether it waited at WhatsApp until the account was there.
    pub at: f64, pub late: bool,
    pub whole: Arc<wa::Message>,
}

/// What is inside of what it was wrapped in: a message that disappears, one to look at once, a file with words under it.
pub fn inside(m: &wa::Message) -> &wa::Message {
    let mut m = m;
    for _ in 0..5 {
        let inner = [&m.ephemeral_message, &m.view_once_message, &m.view_once_message_v2, &m.view_once_message_v2_extension, &m.document_with_caption_message, &m.edited_message, &m.lottie_sticker_message].into_iter().find_map(|w| w.as_option()?.message.as_option())
            .or_else(|| m.device_sent_message.as_option()?.message.as_option());
        match inner { Some(i) => m = i, None => break }
    }
    m
}

pub fn text(m: &wa::Message) -> String {
    let m = inside(m);
    let shown = |r: &wa::message::ButtonsResponseMessage| match &r.response { Some(wa::message::buttons_response_message::Response::SelectedDisplayText(t)) => Some(t.clone()), _ => None };
    [
        m.conversation.clone(), m.extended_text_message.as_option().and_then(|t| t.text.clone()), m.image_message.as_option().and_then(|t| t.caption.clone()), m.video_message.as_option().and_then(|t| t.caption.clone()), m.document_message.as_option().and_then(|t| t.caption.clone()),
        m.buttons_response_message.as_option().and_then(shown), m.list_response_message.as_option().and_then(|t| t.title.clone()), m.template_button_reply_message.as_option().and_then(|t| t.selected_display_text.clone()),
    ].into_iter().flatten().find(|t| !t.is_empty()).unwrap_or_default().trim().into()
}

pub fn kind(m: &wa::Message) -> &'static str {
    let m = inside(m);
    if m.image_message.is_set() { "photo" }
    else if let Some(v) = m.video_message.as_option().or(m.ptv_message.as_option()) { if v.gif_playback == Some(true) { "gif" } else { "video" } }
    else if let Some(a) = m.audio_message.as_option() { if a.ptt == Some(true) { "voice" } else { "audio" } }
    else if m.sticker_message.is_set() { "sticker" }
    else if m.document_message.is_set() { "file" }
    else if m.location_message.is_set() || m.live_location_message.is_set() { "location" }
    else if m.contact_message.is_set() || m.contacts_array_message.is_set() { "contact" }
    else if m.poll_creation_message.is_set() || m.poll_creation_message_v2.is_set() || m.poll_creation_message_v3.is_set() { "poll" }
    else { "" }
}

/// The file that came with it.
pub fn file(m: &wa::Message) -> Option<&dyn Downloadable> {
    let m = inside(m);
    let of: &dyn Downloadable = if let Some(f) = m.image_message.as_option() { f }
        else if let Some(f) = m.video_message.as_option().or(m.ptv_message.as_option()) { f }
        else if let Some(f) = m.audio_message.as_option() { f }
        else if let Some(f) = m.sticker_message.as_option() { f }
        else { m.document_message.as_option()? };
    // Without its key it is only said that there was one.
    of.media_key().is_some().then_some(of)
}

/// What it answers, and whom it is pointed at.
fn about(m: &wa::Message) -> Option<&wa::ContextInfo> {
    let m = inside(m);
    [
        m.extended_text_message.as_option().map(|t| &t.context_info), m.image_message.as_option().map(|t| &t.context_info), m.video_message.as_option().map(|t| &t.context_info), m.audio_message.as_option().map(|t| &t.context_info),
        m.document_message.as_option().map(|t| &t.context_info), m.sticker_message.as_option().map(|t| &t.context_info),
    ].into_iter().flatten().find_map(|c| c.as_option())
}

/// The words for something without any.
pub fn described(text: &str, kind: &str) -> String {
    if !text.is_empty() { return text.into() }
    match kind { "photo" => "[photo]", "video" => "[video]", "gif" => "[gif]", "voice" => "[voice note]", "audio" => "[audio]", "sticker" => "[sticker]", "file" => "[file]", "location" => "[location]", "contact" => "[contact]", "poll" => "[poll]", _ => "[message]" }.into()
}

impl Message {
    /// `chat` and `from` are whom it is with and who wrote it, with their number when that is known.
    pub fn read(whole: &Arc<wa::Message>, info: &MessageInfo, with: Jid, from: Jid, me: &Me) -> Self {
        let m = inside(whole);
        let id = |k: Option<&wa::MessageKey>| k.and_then(|k| k.id.clone()).unwrap_or_default();
        let did = if let Some(r) = m.reaction_message.as_option() { Did::Reacted { to: id(r.key.as_option()), emoji: r.text.clone().unwrap_or_default() } }
            else if let Some(p) = m.protocol_message.as_option() {
                match (p.r#type.unwrap_or_default(), p.edited_message.as_option()) {
                    (wa::message::protocol_message::Type::REVOKE, _) if p.key.is_set() => Did::TookBack(id(p.key.as_option())),
                    (wa::message::protocol_message::Type::MESSAGE_EDIT, Some(new)) => Did::Changed { id: id(p.key.as_option()), text: text(new) },
                    _ => Did::Nothing,
                }
            } else { Did::Said };
        let on = about(whole);
        let quote = on.and_then(|c| { let q = c.quoted_message.as_option()?; Some(Quote { id: c.stanza_id.clone().unwrap_or_default(), mine: c.participant.as_ref().and_then(|p| p.parse().ok()).is_some_and(|p: Jid| me.is(&p)), text: described(&text(q), kind(q)) }) });
        let status = info.source.chat.is_status_broadcast();
        let mut out = Message {
            id: info.id.to_string(), chat: if status { String::new() } else { chat(&with) }, group: with.is_group(), status, mine: info.source.is_from_me, by: who(&from), from, name: info.push_name.to_string(),
            text: text(whole), kind: kind(whole), quote, named: on.is_some_and(|c| c.mentioned_jid.iter().filter_map(|j| j.parse().ok()).any(|j: Jid| me.is(&j))), did,
            at: info.timestamp.as_millis() as f64, late: info.is_offline, whole: whole.clone(),
        };
        // Something WhatsApp only tells the devices of an account, like the keys of a group.
        if matches!(out.did, Did::Said) && out.text.is_empty() && out.kind.is_empty() && *m == wa::Message::default() { out.did = Did::Nothing }
        out
    }
    pub fn words(&self) -> String { described(&self.text, self.kind) }

    /// Whether something in a group is for it: an @ at it, an answer to it, or one of its names.
    pub fn for_it(&self, names: &[String]) -> bool { !self.group || self.named || self.quote.as_ref().is_some_and(|q| q.mine) || called(&self.text, names) }
}

/// One of the names, as a word of its own.
pub fn called(text: &str, names: &[String]) -> bool {
    let (said, in_word) = (text.to_lowercase(), |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_'));
    names.iter().any(|n| {
        let n = n.to_lowercase();
        !n.is_empty() && said.match_indices(&n).any(|(i, _)| !in_word(said[..i].chars().next_back()) && !in_word(said[i + n.len()..].chars().next()))
    })
}

/// Whether it was asked to go. Narrow on purpose: half of what is said about leaving is about somewhere else, and there is no way back.
pub fn sent_away(text: &str) -> bool {
    static GO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(leave (this|the) (group|chat)|get out of (this|the) (group|chat)|remove yourself)\b").unwrap());
    GO.is_match(text)
}

/// What the page knows a message by.
pub fn key(chat: &str, id: &str) -> String { use sha1::Digest; format!("w{}", &hex(&sha1::Sha1::digest(format!("{chat}|{id}")))[..24]) }
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

/// A name as it is kept.
pub fn name(n: &str) -> &str { py::cut(n, 80) }

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::waproto::protobuf::MessageField as Field;
    fn said(text: &str) -> wa::Message { let mut m = wa::Message::default(); m.conversation = Some(text.into()); m }

    #[test]
    fn who_a_chat_is_with_and_back() {
        for (is, name) in [("447700900123@s.whatsapp.net", "wa_447700900123"), ("447700900123:12@s.whatsapp.net", "wa_447700900123"), ("9001@lid", "wa_09001"), ("120363000000000001@g.us", "wag_120363000000000001"), ("447700900123-1500000000@g.us", "wag_447700900123-1500000000"), ("status@broadcast", "")] {
            assert_eq!(chat(&is.parse().unwrap()), name, "{is}");
        }
        for (name, is) in [("wa_447700900123", "447700900123@s.whatsapp.net"), ("wa_09001", "9001@lid"), ("wag_120363000000000001", "120363000000000001@g.us"), ("wag_447700900123-1500000000", "447700900123-1500000000@g.us")] { assert_eq!(jid(name).unwrap().to_string(), is) }
        for bad in ["", "wa_", "wa_12", "wa_abcdef", "tg_123456", "wa_447700900123@g.us", "wag_a b c d e"] { assert!(jid(bad).is_none(), "{bad}") }
    }

    #[test]
    fn what_is_inside_of_what_it_was_wrapped_in() {
        let mut photo = wa::message::ImageMessage::default();
        photo.caption = Some(" look ".into());
        let mut m = wa::Message::default();
        m.image_message = Field::some(photo);
        for _ in 0..2 {
            let mut w = wa::message::FutureProofMessage::default();
            w.message = Field::some(m);
            m = wa::Message::default();
            m.ephemeral_message = Field::some(w);
        }
        assert_eq!((&*text(&m), kind(&m)), ("look", "photo"));
        // One whose key never came can't be fetched.
        assert!(file(&m).is_none());
        let (mut voice, mut a) = (wa::Message::default(), wa::message::AudioMessage::default());
        (a.ptt, a.media_key) = (Some(true), Some(vec![1; 32]));
        voice.audio_message = Field::some(a);
        assert_eq!((kind(&voice), described(&text(&voice), kind(&voice)), file(&voice).is_some()), ("voice", "[voice note]".into(), true));
        assert_eq!((&*text(&said("hi")), kind(&said("hi")), &*described("", "")), ("hi", "", "[message]"));
    }

    #[test]
    fn its_name_as_a_word_of_its_own() {
        let names = ["Zoe".to_string(), String::new()];
        for yes in ["zoe?", "hey ZOE", "zoe", "(zoe)", "ask zoe, she knows"] { assert!(called(yes, &names), "{yes}") }
        for no in ["zoey", "azoe", "zoe_1", "hello", ""] { assert!(!called(no, &names), "{no}") }
    }

    #[test]
    fn asked_to_go_and_only_that() {
        for yes in ["leave this group", "please get out of this chat", "Remove yourself"] { assert!(sent_away(yes), "{yes}") }
        for no in ["when do you leave", "leave it", "leave me alone", "I left the group"] { assert!(!sent_away(no), "{no}") }
    }
}
