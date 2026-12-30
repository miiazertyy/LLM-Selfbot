//! What BlueBubbles says of a chat and a message, and what the app makes of it (app/platforms/snapchat/bluebubbles.js).
use crate::{people::on_imessage, py};
use regex_lite::Regex;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::sync::LazyLock;

fn text(v: &Value) -> String { py::text_or_empty(v) }
fn number(v: &Value) -> i64 { py::int(v).unwrap_or(0) }
pub fn mark(s: &str, letters: usize) -> String { Sha1::digest(s).iter().map(|b| format!("{b:02x}")).collect::<String>()[..letters].into() }

// ── Whose chat ──

/// "iMessage;-;+15551234567" is a person, "iMessage;+;chat123456789" a group: the service, whether it is a group, and who.
pub fn parts(guid: &str) -> (&str, bool, &str) {
    let mut p = guid.split(';');
    let (service, kind, who) = (p.next().unwrap_or(""), p.next().unwrap_or(""), p.next().unwrap_or(""));
    (service, kind == "+", who)
}
pub fn is_group(chat: &Value) -> bool { number(&chat["style"]) == 43 || parts(&text(&chat["guid"])).1 }

/// The app's name for a chat. A person's is the same on iMessage and by SMS.
pub fn id(chat: &Value) -> String {
    let (guid, named) = (text(&chat["guid"]), text(&chat["chatIdentifier"]));
    let who = parts(&guid).2;
    if !is_group(chat) { return on_imessage(if who.is_empty() { &named } else { who }) }
    let who = if named.is_empty() { who.to_string() } else { named }.to_lowercase();
    match who.strip_prefix("chat").filter(|n| (4..=40).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())) {
        Some(n) => format!("img_{n}"),
        None => format!("img_h{}", mark(if guid.is_empty() { &who } else { &guid }, 20)),
    }
}

/// Numbers as people write them: with the same last nine digits they are the same.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
    if a.is_empty() || b.is_empty() { return false }
    if a.contains('@') || b.contains('@') { return a == b }
    let [a, b] = [a, b].map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>());
    if a.len() < 6 || b.len() < 6 { a == b } else { a[a.len().saturating_sub(9)..] == b[b.len().saturating_sub(9)..] }
}

// ── Tapbacks ──

/// iMessage's six: what BlueBubbles calls them, what the app shows, and what else means the same.
pub const TAPBACKS: [(&str, &str, &[&str]); 6] = [
    ("love", "❤️", &["❤", "♥️", "♥", "😍", "🥰", "💕", "💖", "💗", "🧡", "💛", "💚", "💙", "💜", "🖤", "🤍"]), ("like", "👍", &["👍🏻", "👍🏼", "👍🏽", "👍🏾", "👍🏿", "👌"]),
    ("dislike", "👎", &["👎🏻", "👎🏼", "👎🏽", "👎🏾", "👎🏿"]), ("laugh", "😂", &["🤣", "😆", "😹", "haha", "lol"]), ("emphasize", "‼️", &["‼", "!!", "❗", "❕", "⁉️"]), ("question", "❓", &["?", "❔", "🤔"]),
];

/// The tapback an emoji is, and how it is shown. None: iMessage hasn't one for it.
pub fn tapback(emoji: &str) -> Option<(&'static str, &'static str)> {
    let e = emoji.trim();
    TAPBACKS.iter().find(|(name, mark, _)| e == *mark || e == *name).or_else(|| TAPBACKS.iter().find(|(_, _, more)| more.contains(&&*e.to_lowercase()))).map(|(name, mark, _)| (*name, *mark))
}

/// Whether an emoji can begin with this: what is a picture, of all that is written.
fn pictured(c: char) -> bool {
    matches!(c as u32, 0xa9 | 0xae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21aa | 0x231a..=0x2328 | 0x2388 | 0x23cf..=0x23fa | 0x24c2 | 0x25aa..=0x25fe | 0x2600..=0x27bf | 0x2934..=0x2935 | 0x2b05..=0x2b55
        | 0x3030 | 0x303d | 0x3297 | 0x3299 | 0x1f000..=0x1f0ff | 0x1f10d..=0x1f171 | 0x1f17e..=0x1f191 | 0x1f1ad..=0x1f1e5 | 0x1f201..=0x1f3fa | 0x1f400..=0x1faff)
}
/// The first emoji in some words, with what belongs to it.
fn first_emoji(s: &str) -> Option<String> {
    let mut left = s.chars().skip_while(|c| !pictured(*c)).peekable();
    let mut out = String::from(left.next()?);
    while let Some(c) = left.next_if(|c| matches!(*c as u32, 0xfe0f | 0x200d | 0x1f3fb..=0x1f3ff) || out.ends_with('\u{200d}') && pictured(*c)) { out.push(c) }
    Some(out.trim_end_matches('\u{200d}').into())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tapback { pub emoji: String, pub removed: bool, pub on: String }

/// Which tapback a message is. `kind`: "love", "-love" for one taken back, "2006" for one of iOS 18 with any emoji.
fn which(kind: &str, words: &str) -> Option<(String, bool)> {
    let old = |c: char| kind.len() == 4 && kind.starts_with(c) && kind.bytes().all(|b| b.is_ascii_digit());
    if matches!(kind, "" | "0" | "null") { return None }
    let (removed, name) = (kind.starts_with('-') || old('3'), kind.strip_prefix('-').unwrap_or(kind));
    if let Some((_, mark, _)) = TAPBACKS.iter().find(|(n, ..)| *n == name) { return Some((mark.to_string(), removed)) }
    if name == "sticker" || kind == "1000" { return Some(("🏷️".into(), false)) }
    if matches!(kind, "2006" | "3006") { return first_emoji(words).map(|e| (e, removed)) }
    (old('2') || old('3')).then(|| ("👍".into(), removed))
}
/// The message it is on: "p:0/<guid>" is that one's first part.
fn on(of: &str) -> &str {
    let of = of.strip_prefix("p:").and_then(|r| r.split_once('/')).filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map_or(of, |(_, id)| id);
    of.strip_prefix("bp:").unwrap_or(of)
}

// ── What a message is ──

/// How one can be sent, by what Messages calls it.
fn effect(id: &str) -> &'static str {
    match id.strip_prefix("com.apple.MobileSMS.expressivesend.").or(id.strip_prefix("com.apple.messages.effect.")).unwrap_or("") {
        "impact" => "Slam", "loud" => "Loud", "gentle" => "Gentle", "invisibleink" => "Invisible Ink", "CKEchoEffect" => "Echo", "CKSpotlightEffect" => "Spotlight", "CKHappyBirthdayEffect" => "Balloons",
        "CKConfettiEffect" => "Confetti", "CKHeartEffect" => "Love", "CKLasersEffect" => "Lasers", "CKFireworksEffect" => "Fireworks", "CKSparklesEffect" => "Celebration", "CKShootingStarEffect" => "Shooting Star", _ => "",
    }
}

/// What a message of one of iMessage's apps is. A link's preview is just the link.
fn app(id: &str) -> &'static str {
    let has = |all: &[&str]| { let id = id.to_lowercase(); all.iter().any(|w| id.contains(w)) };
    if id.is_empty() || id == "com.apple.messages.URLBalloonProvider" { "" }
    else if has(&["gamepigeon"]) { "a GamePigeon game" }
    else if has(&["peerpayment", "applepay"]) { "Apple Cash" }
    else if has(&["digitaltouch"]) { "a Digital Touch" }
    else if has(&["handwriting"]) { "a handwritten message" }
    else if has(&["findmy", "location"]) { "their location" }
    else if has(&["poll"]) { "a poll" }
    else { "something from an iMessage app" }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort { Photo, Gif, Sticker, Video, Voice, Contact, File }
impl Sort {
    fn of(a: &Value, voice: bool) -> Sort {
        let [mime, uti, name] = ["mimeType", "uti", "transferName"].map(|k| text(&a[k]).to_lowercase());
        let ends = |all: &[&str]| all.iter().any(|e| name.ends_with(e));
        if py::truthy(&a["isSticker"]) { Sort::Sticker }
        else if mime == "image/gif" || ends(&[".gif"]) { Sort::Gif }
        else if mime.starts_with("image/") || ends(&[".heic", ".heif", ".jpg", ".jpeg", ".png", ".webp"]) { Sort::Photo }
        else if mime.starts_with("video/") || ends(&[".mov", ".mp4", ".m4v"]) { Sort::Video }
        else if voice || mime.starts_with("audio/") || uti.contains("coreaudio") || ends(&[".caf", ".m4a", ".mp3", ".amr", ".aac"]) { Sort::Voice }
        else if mime.contains("vcard") || ends(&[".vcf"]) { Sort::Contact }
        else { Sort::File }
    }
    pub fn name(self) -> &'static str { match self { Sort::Photo => "photo", Sort::Gif => "gif", Sort::Sticker => "sticker", Sort::Video => "video", Sort::Voice => "voice", Sort::Contact => "contact", Sort::File => "file" } }
    fn words(self) -> &'static str { match self { Sort::Photo => "a photo", Sort::Gif => "a GIF", Sort::Sticker => "a sticker", Sort::Video => "a video", Sort::Voice => "a voice message", Sort::Contact => "a contact card", Sort::File => "a file" } }
}

#[derive(Clone, Debug)]
pub struct Media { pub guid: String, pub sort: Sort, pub name: String }

/// Something about the group itself.
#[derive(Clone, Debug, PartialEq)]
pub enum News { Added(String), Removed(String), Named(String), Left, Picture }

/// One message. `at`: in ms.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub guid: String, pub at: f64, pub mine: bool, pub by: String, pub service: String,
    pub chat: String, pub chat_guid: String, pub group: bool,
    pub text: String, pub subject: String, pub media: Vec<Media>, pub effect: &'static str, pub app: &'static str,
    pub tapback: Option<Tapback>, pub answers: String, pub news: Option<News>,
    pub edited: bool, pub unsent: bool, pub sent_as: String, pub error: i64,
}

impl Message {
    pub fn read(m: &Value) -> Message {
        // Where a picture sits in the words.
        static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]{2,}").unwrap());
        let (chat, words) = (&m["chats"][0], text(&m["text"]));
        let (of, group) = (text(&chat["guid"]), chat.is_object() && is_group(chat));
        let voice = py::truthy(&m["isAudioMessage"]);
        let how = &m["groupActionType"];
        Message {
            guid: text(&m["guid"]), at: py::float(&m["dateCreated"]).unwrap_or(0.0), mine: py::truthy(&m["isFromMe"]), by: text(&m["handle"]["address"]),
            service: Some(text(&m["handle"]["service"])).filter(|s| !s.is_empty()).unwrap_or_else(|| parts(&of).0.into()),
            chat: if chat.is_object() { id(chat) } else { String::new() }, chat_guid: of, group,
            text: SPACES.replace_all(&words.replace(['\u{fffc}', '\u{fffd}'], ""), " ").trim().into(), subject: text(&m["subject"]).trim().into(),
            media: m["attachments"].as_array().into_iter().flatten().filter(|a| a.is_object() && !py::truthy(&a["hideAttachment"]) && !text(&a["transferName"]).ends_with(".pluginPayloadAttachment"))
                .map(|a| Media { guid: text(&a["guid"]), sort: Sort::of(a, voice), name: text(&a["transferName"]) }).collect(),
            effect: effect(&text(&m["expressiveSendStyleId"])), app: app(&text(&m["balloonBundleId"])),
            tapback: which(text(&m["associatedMessageType"]).trim(), &words).map(|(emoji, removed)| Tapback { emoji, removed, on: on(&text(&m["associatedMessageGuid"])).into() }),
            answers: text(&m["threadOriginatorGuid"]),
            news: match number(&m["itemType"]) {
                1 => { let who = text(&m["otherHandle"]); Some(if number(how) == 1 { News::Removed(who) } else { News::Added(who) }) }
                2 => Some(News::Named(text(&m["groupTitle"]))),
                3 => Some(if number(how) == 0 { News::Left } else { News::Picture }),
                _ => None,
            },
            edited: number(&m["dateEdited"]) != 0, unsent: number(&m["dateRetracted"]) != 0, sent_as: text(&m["tempGuid"]), error: number(&m["error"]),
        }
    }

    /// For the AI: its words, and in brackets what it is besides. `quote`: what it answers.
    pub fn described(&self, quote: &str) -> String {
        let mut all = Vec::new();
        if !quote.is_empty() { all.push(format!("[replying to: \"{}\"]", py::cut(quote, 160))) }
        if !self.effect.is_empty() { all.push(format!("[sent with {}]", self.effect)) }
        all.extend([&self.subject, &self.text].into_iter().filter(|t| !t.is_empty()).cloned());
        // A photo is looked at and a voice message heard.
        all.extend(self.media.iter().filter(|m| !matches!(m.sort, Sort::Photo | Sort::Voice)).map(|m| if m.sort == Sort::File && !m.name.is_empty() { format!("[sent a file: {}]", m.name) } else { format!("[sent {}]", m.sort.words()) }));
        if !self.app.is_empty() { all.push(format!("[sent {}]", self.app)) }
        all.join(" ").trim().into()
    }

    /// For the chat log: its words, and what kind it is.
    pub fn logged(&self) -> (String, &'static str) {
        if self.unsent { return (String::new(), "unsent") }
        let kind = self.media.first().map_or(if self.app.is_empty() { "" } else { "app" }, |m| m.sort.name());
        let words = [&*self.subject, &self.text].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        if !words.is_empty() { return (words, kind) }
        (match self.media.first() { Some(m) => format!("[{}]", m.sort.words()), None if self.app.is_empty() => words, None => format!("[{}]", self.app) }, kind)
    }
}

/// A reply's lines, each a message of its own. After six, the rest is one.
pub fn bubbles(words: &str) -> Vec<String> {
    let all: Vec<&str> = words.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if all.len() <= 6 { return all.into_iter().map(String::from).collect() }
    all[..5].iter().map(|l| l.to_string()).chain([all[5..].join(" ")]).collect()
}

/// Whether it is called by one of its names, each on its own.
pub fn called(words: &str, names: &[String]) -> bool {
    let words = words.to_lowercase();
    let part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    names.iter().any(|n| words.match_indices(&**n).any(|(i, _)| !part(words[..i].chars().next_back()) && !part(words[i + n.len()..].chars().next())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const DM: &str = "iMessage;-;+15551234567";

    #[test]
    fn whose_chat() {
        assert_eq!(id(&json!({ "guid": DM })), "im_p15551234567");
        assert_eq!(id(&json!({ "guid": "SMS;-;+15551234567", "style": 45 })), id(&json!({ "chatIdentifier": "+1 (555) 123-4567" })));
        assert_eq!(id(&json!({ "guid": "iMessage;+;chat123456789012345678", "chatIdentifier": "chat123456789012345678" })), "img_123456789012345678");
        assert_eq!(id(&json!({ "guid": "x", "style": 43, "chatIdentifier": "chat4242" })), "img_4242");
        assert_eq!(id(&json!({ "guid": "iMessage;+;abc" })), format!("img_h{}", mark("iMessage;+;abc", 20)));
        assert!(same("+33 6 12 34 56 78", "0612345678") && !same("+33612345678", "+33612345679") && same("A@B.com", "a@b.com") && !same("", "") && !same("12345", "+12346"));
    }
    #[test]
    fn a_tapback() {
        let is = |e: &str| tapback(e).map_or("", |t| t.0);
        assert_eq!(["❤️", "😂", "‼️", "question", "🤣", "💕", "👍🏽", "LOL", "🔥", " "].map(is), ["love", "laugh", "emphasize", "question", "laugh", "love", "like", "laugh", "", ""]);
        let of = |k: &str, w: &str| which(k, w).unwrap_or_default();
        assert_eq!([of("love", ""), of("-laugh", ""), of("3001", ""), of("sticker", ""), of("0", ""), of("nonsense", "")], [("❤️".into(), false), ("😂".into(), true), ("👍".into(), true), ("🏷️".into(), false), (String::new(), false), (String::new(), false)]);
        assert_eq!([of("2006", "Reacted 🔥 to “hey”").0, of("3006", "Removed a 👩🏽‍💻 from “x”").0, of("2006", "no 1 #").0], ["🔥", "👩🏽‍💻", ""]);
        assert_eq!([on("p:0/ABC-123"), on("bp:XYZ"), on("Q"), on("p:x/Q")], ["ABC-123", "XYZ", "Q", "p:x/Q"]);
    }
    #[test]
    fn a_message() {
        let with = |more: Value| { let mut m = json!({ "guid": "G", "chats": [{ "guid": DM }], "handle": { "address": "+15551234567" } }); m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); Message::read(&m) };
        let m = with(json!({ "text": "hey \u{fffc} you", "dateCreated": 1700000000000u64 }));
        assert_eq!((&*m.text, &*m.chat, &*m.service, m.at, m.mine, m.group), ("hey you", "im_p15551234567", "iMessage", 1.7e12, false, false));
        let m = with(json!({ "text": "\u{fffc}", "attachments": [{ "guid": "A", "mimeType": "image/heic", "transferName": "IMG_0001.HEIC" }, { "transferName": "x.pluginPayloadAttachment" }] }));
        assert_eq!((m.media.len(), m.logged(), m.described("")), (1, ("[a photo]".into(), "photo"), String::new()));
        let sort = |a: Value| Sort::of(&a, false).name();
        assert_eq!([sort(json!({ "isSticker": true })), sort(json!({ "mimeType": "image/gif" })), sort(json!({ "transferName": "A.MOV" })), sort(json!({ "uti": "com.apple.coreaudio-format" })), sort(json!({ "transferName": "Kim.vcf" })), sort(json!({}))], ["sticker", "gif", "video", "voice", "contact", "file"]);
        let m = with(json!({ "text": "hey", "subject": "Hm", "expressiveSendStyleId": "com.apple.messages.effect.CKConfettiEffect", "attachments": [{ "transferName": "a.pdf" }, { "mimeType": "image/gif" }] }));
        assert_eq!((m.described("before"), m.logged()), ("[replying to: \"before\"] [sent with Confetti] Hm hey [sent a file: a.pdf] [sent a GIF]".into(), ("Hm\nhey".into(), "file")));
        let m = with(json!({ "balloonBundleId": "com.apple.messages.MSMessageExtensionBalloonPlugin:x:com.gamerdelights.gamepigeon.ext" }));
        assert_eq!((m.described(""), m.logged()), ("[sent a GamePigeon game]".into(), ("[a GamePigeon game]".into(), "app")));
        assert_eq!(with(json!({ "text": "x", "dateRetracted": 5 })).logged(), (String::new(), "unsent"));
        assert_eq!([with(json!({ "itemType": 1, "groupActionType": 1, "otherHandle": 7 })).news, with(json!({ "itemType": 2, "groupTitle": "Us" })).news, with(json!({ "itemType": 3 })).news, with(json!({})).news], [Some(News::Removed("7".into())), Some(News::Named("Us".into())), Some(News::Left), None]);
    }
    #[test]
    fn lines_and_names() {
        assert_eq!((bubbles(" a \r\n\n b"), bubbles("1\n2\n3\n4\n5\n6\n7")), (vec!["a".into(), "b".into()], ["1", "2", "3", "4", "5", "6 7"].map(String::from).to_vec()));
        let names = ["zoé".to_string(), "zo".into()];
        assert_eq!(["hey Zoé!", "zoéa", "ZO?", "azo", ""].map(|w| called(w, &names)), [true, false, true, false, false]);
    }
}
