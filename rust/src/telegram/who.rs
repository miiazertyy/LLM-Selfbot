//! Who a Telegram chat is, in the app's own terms (app/platforms/telegram/people.py): a person is "tg_" and their number, a group,
//! a supergroup or a channel "tgg_" and its own, because a bare number means Discord everywhere in here.
use super::tl::{enums::{Chat, ChatPhoto, InputPeer, Peer, User, UserProfilePhoto}, types};

/// A person, a group or a channel, as it was last seen.
#[derive(Clone, Default)]
pub struct Known {
    pub id: String, pub name: String, pub username: String, pub phone: String,
    pub bot: bool, pub premium: bool, pub group: bool,
    /// Everyone reads it, and only its own people write.
    pub channel: bool,
    /// Nothing for somebody only ever seen in a group: they can't be written to with that.
    pub(super) peer: Option<InputPeer>,
    /// The picture it has now, and where that is kept.
    pub face: Option<(i64, i32)>,
}

pub fn person(id: i64) -> String { format!("tg_{id}") }
pub fn group(id: i64) -> String { format!("tgg_{id}") }
/// Whether it is a group's, and its number on Telegram.
pub fn number(id: &str) -> Option<(bool, i64)> { let (group, n) = match id.strip_prefix("tgg_") { Some(n) => (true, n), None => (false, id.strip_prefix("tg_")?) }; Some((group, n.parse().ok()?)) }
pub fn of(p: &Peer) -> String { match p { Peer::User(u) => person(u.user_id), Peer::Chat(c) => group(c.chat_id), Peer::Channel(c) => group(c.channel_id) } }

/// What a message is kept under. Supergroups and channels count theirs themselves, so their own number is in it.
pub fn key(p: &Peer, mid: i32) -> String { match p { Peer::Channel(c) => format!("t{}_{mid}", c.channel_id), _ => format!("t{mid}") } }
/// The message behind it.
pub fn message(key: &str) -> Option<i32> { key.rsplit(['t', '_']).next()?.parse().ok() }

/// What to call someone: their name, else their @username, else their number, else their id, as Telegram itself does.
fn pretty(name: &str, username: &str, phone: &str, id: &str) -> String {
    let name = crate::py::one_spaced(name);
    if !name.is_empty() { return crate::py::cut(&name, 80).into() }
    if !username.is_empty() { return format!("@{}", crate::py::cut(username.trim_start_matches('@'), 70)) }
    let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() { id.into() } else { format!("+{digits}") }
}

/// The username, or the first of those somebody has several of.
fn handle(one: &Option<String>, more: &Option<Vec<super::tl::enums::Username>>) -> String {
    one.clone().or_else(|| more.as_ref()?.iter().find_map(|super::tl::enums::Username::Username(u)| u.active.then(|| u.username.clone()))).unwrap_or_default()
}

impl Known {
    pub fn user(u: &User) -> Option<Known> {
        let User::User(u) = u else { return None };
        let (id, username, phone) = (person(u.id), handle(&u.username, &u.usernames), u.phone.clone().unwrap_or_default());
        let name = pretty(&[&u.first_name, &u.last_name].map(|n| n.as_deref().unwrap_or("")).join(" "), &username, &phone, &id);
        let peer = if u.is_self { Some(InputPeer::PeerSelf) } else { u.access_hash.filter(|_| !u.min).map(|access_hash| types::InputPeerUser { user_id: u.id, access_hash }.into()) };
        let face = match &u.photo { Some(UserProfilePhoto::Photo(p)) => Some((p.photo_id, p.dc_id)), _ => None };
        Some(Known { id, name, username, phone, bot: u.bot, premium: u.premium, peer, face, ..Known::default() })
    }

    pub fn chat(c: &Chat) -> Option<Known> {
        let face = |p: &ChatPhoto| match p { ChatPhoto::Photo(p) => Some((p.photo_id, p.dc_id)), ChatPhoto::Empty => None };
        let there = |channel_id, access_hash| Some(types::InputPeerChannel { channel_id, access_hash }.into());
        let made = |id: i64, title: &str, username: String| Known { name: pretty(title, &username, "", &group(id)), id: group(id), username, group: true, ..Known::default() };
        Some(match c {
            Chat::Chat(c) => Known { peer: Some(types::InputPeerChat { chat_id: c.id }.into()), face: face(&c.photo), ..made(c.id, &c.title, String::new()) },
            Chat::Channel(c) => Known { peer: c.access_hash.filter(|_| !c.min).and_then(|h| there(c.id, h)), face: face(&c.photo), channel: c.broadcast, ..made(c.id, &c.title, handle(&c.username, &c.usernames)) },
            // It was thrown out of these: only what they are called is left.
            Chat::Forbidden(c) => made(c.id, &c.title, String::new()),
            Chat::ChannelForbidden(c) => Known { channel: c.broadcast, ..made(c.id, &c.title, String::new()) },
            _ => return None,
        })
    }

    pub fn key(&self, mid: i32) -> String { match &self.peer { Some(InputPeer::Channel(c)) => format!("t{}_{mid}", c.channel_id), _ => format!("t{mid}") } }
}

/// Whether a message in a group calls the account by name: one of the words it answers to, its @username or its first name, on its
/// own.
pub fn mentioned(text: &str, names: &[String]) -> bool {
    let text = text.to_lowercase();
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    names.iter().map(|n| n.trim().to_lowercase()).map(|n| n.trim_start_matches('@').to_string()).filter(|n| !n.is_empty())
        .any(|n| text.match_indices(&*n).any(|(i, _)| !word(text[..i].chars().next_back()) && !word(text[i + n.len()..].chars().next())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_and_names() {
        assert_eq!((number("tg_5"), number("tgg_12"), number("5"), number("tg_x")), (Some((false, 5)), Some((true, 12)), None, None));
        let channel = Peer::Channel(types::PeerChannel { channel_id: 1300 });
        assert_eq!((of(&channel), key(&channel, 7), key(&Peer::User(types::PeerUser { user_id: 5 }), 7)), ("tgg_1300".into(), "t1300_7".into(), "t7".into()));
        assert_eq!(["t7", "t1300_7", "7", "t", "x"].map(message), [Some(7), Some(7), Some(7), None, None]);
        assert_eq!(pretty(" Zoé   Ray ", "z", "", "tg_1"), "Zoé Ray");
        assert_eq!((pretty("", "@zed", "33", "tg_1"), pretty("", "", "33 6", "tg_1"), pretty(" ", "", "", "tg_1")), ("@zed".into(), "+336".into(), "tg_1".into()));
        let names = ["Zoé", "@zoe_r", " "].map(String::from);
        for t in ["zoé?", "hey ZOÉ", "ask @zoe_r now", "(zoe_r)"] { assert!(mentioned(t, &names), "{t}") }
        for t in ["zoé2", "azoé", "zoe_ray", "hi", ""] { assert!(!mentioned(t, &names), "{t}") }
    }
}
