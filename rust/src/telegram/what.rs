//! What a Telegram message is when it isn't only words, and where what is in it can be had.
use super::{tl::{enums::{Document, DocumentAttribute as About, InputFileLocation, MessageMedia as Media, MessageReactions, Photo, PhotoSize, Reaction, ReactionCount, WebPage}, types::{self, Message}}, who};
use grammers_client::media::Downloadable;
use serde_json::{Map, Value, json};

/// Bigger than this it stays there: nothing in here looks at one that big.
const MOST: usize = 40_000_000;

/// Something in a message that can be fetched.
pub(super) struct Part { pub at: InputFileLocation, pub size: usize, pub dc: i32 }

impl Downloadable for Part {
    fn to_raw_input_location(&self) -> Option<InputFileLocation> { Some(self.at.clone()) }
    fn size(&self) -> Option<usize> { (self.size > 0).then_some(self.size) }
    fn dc_id(&self) -> Option<i32> { Some(self.dc) }
}

fn document(m: &Message) -> Option<&types::Document> {
    let d = match m.media.as_ref()? { Media::Document(d) => d.document.as_ref(), Media::WebPage(w) => match &w.webpage { WebPage::Page(p) => p.document.as_ref(), _ => None }, _ => None };
    match d? { Document::Document(d) => Some(d), Document::Empty(_) => None }
}

fn photo(m: &Message) -> Option<&types::Photo> {
    let p = match m.media.as_ref()? { Media::Photo(p) => p.photo.as_ref(), Media::WebPage(w) => match &w.webpage { WebPage::Page(p) => p.photo.as_ref(), _ => None }, _ => None };
    match p? { Photo::Photo(p) => Some(p), Photo::Empty(_) => None }
}

/// What it is, and nothing for words.
pub fn kind(m: &Message) -> Option<&'static str> {
    match m.media.as_ref()? { Media::Poll(_) => return Some("poll"), Media::Geo(_) | Media::GeoLive(_) | Media::Venue(_) => return Some("location"), Media::Contact(_) => return Some("contact"), _ => {} }
    let has = |f: fn(&About) -> bool| document(m).is_some_and(|d| d.attributes.iter().any(f));
    Some(if has(|a| matches!(a, About::Sticker(_))) { "sticker" } else if has(|a| matches!(a, About::Animated)) { "gif" } else if has(|a| matches!(a, About::Audio(a) if a.voice)) { "voice" }
        else if has(|a| matches!(a, About::Video(v) if v.round_message)) { "round" } else if has(|a| matches!(a, About::Video(_))) { "video" }
        else if photo(m).is_some() { "photo" } else if document(m).is_some() { "file" } else { return None })
}

/// What stands for it where there is only room for words.
pub fn words(m: &Message) -> &'static str {
    match kind(m) { Some("photo") => "[image]", Some("video") => "[video]", Some("voice") => "[voice message]", Some("round") => "[video note]", Some("sticker") => "[sticker]", Some("gif") => "[gif]", Some("file") => "[file]",
        Some("poll") => "[poll]", Some("location") => "[location]", Some("contact") => "[contact]", _ => "" }
}

/// The emoji a sticker stands for.
pub fn sticker(m: &Message) -> &str { document(m).and_then(|d| d.attributes.iter().find_map(|a| match a { About::Sticker(s) => Some(&*s.alt), _ => None })).unwrap_or("") }

/// Which of what an account can look at or listen to is in it, what to call its file, and where it is. A sticker that moves is
/// nothing anything here can open: its emoji says more.
pub(super) fn part(m: &Message) -> Option<(&'static str, &'static str, Part)> {
    let to = match kind(m)? { "photo" => "image_url", "sticker" if document(m)?.mime_type.starts_with("image/") => "image_url", "video" | "round" | "gif" => "video_url", "voice" => "audio_url", _ => return None };
    let (ending, part) = match (kind(m), photo(m), document(m)) {
        (Some("photo"), Some(p), _) => {
            let (big, size) = p.sizes.iter().filter_map(|s| match s { PhotoSize::Size(s) => Some((s.w * s.h, &s.r#type, s.size)), PhotoSize::Progressive(s) => Some((s.w * s.h, &s.r#type, s.sizes.iter().copied().max().unwrap_or(0))), _ => None }).max_by_key(|(area, ..)| *area).map(|(_, t, size)| (t, size))?;
            (".jpg", Part { at: types::InputPhotoFileLocation { id: p.id, access_hash: p.access_hash, file_reference: p.file_reference.clone(), thumb_size: big.clone() }.into(), size: size as usize, dc: p.dc_id })
        }
        (_, _, Some(d)) => (ending(&d.mime_type), Part { at: types::InputDocumentFileLocation { id: d.id, access_hash: d.access_hash, file_reference: d.file_reference.clone(), thumb_size: String::new() }.into(), size: d.size as usize, dc: d.dc_id }),
        _ => return None,
    };
    (part.size <= MOST).then_some((to, ending, part))
}

fn ending(mime: &str) -> &'static str {
    match mime {
        "image/png" => ".png", "image/webp" => ".webp", "image/gif" => ".gif", "image/jpeg" => ".jpg", "video/quicktime" => ".mov", "video/x-msvideo" => ".avi", "video/webm" => ".webm", "video/x-matroska" => ".mkv",
        "audio/mpeg" | "audio/mp3" => ".mp3", "audio/mp4" | "audio/m4a" | "audio/x-m4a" => ".m4a", "audio/aac" => ".aac", "audio/flac" | "audio/x-flac" => ".flac", "audio/wav" | "audio/x-wav" => ".wav",
        m if m.starts_with("audio/") => ".ogg", m if m.starts_with("video/") => ".mp4", _ => "",
    }
}

/// The emojis on it, as they are kept.
pub fn reactions(MessageReactions::Reactions(r): &MessageReactions) -> Value {
    r.results.iter().filter_map(|ReactionCount::Count(c)| match &c.reaction { Reaction::Emoji(e) if !e.emoticon.is_empty() => Some(json!({ "name": e.emoticon, "count": c.count.max(1), "mine": c.chosen_order.is_some() })), _ => None }).take(8).collect()
}

/// What the chat log is given of it. `by`: who wrote it, where that isn't the chat itself.
pub fn row(m: &Message, by: Option<&str>) -> Value {
    let mut one = Map::from_iter([("key".into(), Value::from(who::key(&m.peer_id, m.id))), ("mine".into(), m.out.into()), ("at".into(), (m.date as i64 * 1000).into()),
        ("text".into(), if m.message.is_empty() { words(m).into() } else { m.message.clone().into() })]);
    if let Some(k) = kind(m) { one.insert("kind".into(), k.into()); }
    if let Some(r) = &m.reactions { one.insert("reactions".into(), reactions(r)); }
    if let Some(by) = by.filter(|b| !m.out && !b.is_empty()) { one.insert("author".into(), json!({ "name": by })); }
    one.into()
}
