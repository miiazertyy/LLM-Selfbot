//! Slash commands for the chat box: what they are, and what to suggest while you type.
use crate::{brain::Model, own::Act, settings::{Voice, plain}};

/// Name, what goes after it, what it does.
pub const LIST: [(&str, &str, &str); 21] = [
    ("stop", "", "Cuts off what it's saying"),
    ("ask", "question", "It answers this in the call"),
    ("say", "text", "It says exactly this in the call"),
    ("mute", "", "It hears but doesn't answer"),
    ("unmute", "", "It answers again"),
    ("model", "name", "Tries another model"),
    ("effort", "level", "How hard it thinks"),
    ("voice", "name", "Changes its voice"),
    ("volume", "0 to 100", "How loud it is in the call"),
    ("speed", "0.6 to 1.6", "How fast it talks"),
    ("talk", "called, normal or lots", "How much it talks"),
    ("act", "style or your own words", "How it acts"),
    ("name", "name", "What it's called"),
    ("look", "", "Says what it sees on the stream"),
    ("watch", "who", "Opens someone's stream"),
    ("unwatch", "", "Closes the stream"),
    ("call", "who = nickname", "What it calls someone"),
    ("reload", "", "Gets your models again"),
    ("clear", "", "Empties the chat and what it remembers"),
    ("on", "", "Turns it on"),
    ("off", "", "Turns it off"),
];
pub const TALK: [(&str, &str); 3] = [("called", "Only when someone says its name"), ("normal", "When it's spoken to, or has something to add"), ("lots", "Jumps in all the time")];

/// What the suggestions need to know.
#[derive(Default)]
pub struct Around { pub models: Vec<Model>, pub efforts: Vec<String>, pub people: Vec<String>, pub streams: Vec<String>, pub voices: Vec<Voice>, pub acts: Vec<Act> }

#[derive(Clone, PartialEq, Debug)]
pub struct Hint { pub fill: String, pub show: String, pub about: String, pub ready: bool } // ready: can run as it is

/// "/model gpt" → ("model", "gpt"). None if it isn't a command.
pub fn parse(line: &str) -> Option<(String, &str)> {
    let l = line.trim_start().strip_prefix('/')?;
    let (name, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
    Some((name.to_lowercase(), rest.trim()))
}
pub fn known(name: &str) -> bool { LIST.iter().any(|c| c.0 == name) }

/// Every word of `q` is somewhere in the name. Shorter names first, since they're the closer match.
pub fn find<'a, T>(list: &'a [T], q: &str, name: impl Fn(&T) -> String) -> Vec<&'a T> {
    let words: Vec<String> = plain(q).split_whitespace().map(String::from).collect();
    let mut out: Vec<(usize, &T)> = list.iter().filter_map(|t| { let n = plain(&name(t)); words.iter().all(|w| n.contains(w.as_str())).then_some((if n.trim().starts_with(plain(q).trim()) { 0 } else { n.len() }, t)) }).collect();
    if !words.is_empty() { out.sort_by_key(|x| x.0) }
    out.into_iter().map(|x| x.1).collect()
}

pub fn suggest(line: &str, a: &Around) -> Vec<Hint> {
    let Some((name, arg)) = parse(line) else { return vec![] };
    let typed_name = !line.trim_start().contains(char::is_whitespace);
    if typed_name {
        return LIST.iter().filter(|c| c.0.starts_with(&name)).map(|c| Hint { fill: if c.1.is_empty() { format!("/{}", c.0) } else { format!("/{} ", c.0) }, show: format!("/{} {}", c.0, c.1).trim().into(), about: c.2.into(), ready: c.1.is_empty() }).collect()
    }
    let some = |v: Vec<(String, String, String)>| v.into_iter().map(|(fill, show, about)| Hint { fill: format!("/{name} {fill}"), show, about, ready: true }).collect::<Vec<_>>();
    let simple = |l: Vec<(String, String)>| { let hit = find(&l, arg, |x| x.0.clone()); some(hit.into_iter().map(|(n, d)| (n.clone(), n.clone(), d.clone())).collect()) };
    match name.as_str() {
        "model" => some(find(&a.models, arg, |m| format!("{} {}", m.name, m.id)).into_iter().filter(|m| m.chat).map(|m| (m.id.clone(), m.name.clone(), format!("{}{}", m.provider, if m.sees { ", can see screens" } else { "" }))).collect()),
        "effort" => simple(std::iter::once("auto".to_string()).chain(a.efforts.iter().cloned()).map(|e| (e, String::new())).collect()),
        "voice" => some(find(&a.voices, arg, |v| format!("{} {} {}", v.name, v.about, v.lang)).into_iter().map(|v| (v.name.to_string(), v.name.to_string(), format!("{}, {}", v.lang, v.about))).collect()),
        "talk" => simple(TALK.iter().map(|t| (t.0.into(), t.1.into())).collect()),
        "act" => { let hit = find(&a.acts, arg, |p| p.name.clone()); some(hit.into_iter().map(|p| (p.name.to_string(), p.name.to_string(), String::new())).collect()) }
        "watch" => simple(a.streams.iter().map(|s| (s.clone(), "is sharing".into())).collect()),
        "call" if !arg.contains('=') => find(&a.people, arg, |p| p.clone()).into_iter().map(|p| Hint { fill: format!("/call {p} = "), show: p.clone(), about: "then what to call them".into(), ready: false }).collect(),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    fn around() -> Around {
        let m = |id: &str, name: &str| Model { id: id.into(), provider: id.split('/').next().unwrap().into(), name: name.into(), chat: true, sees: false, efforts: vec![] };
        Around { models: vec![m("openai/gpt-6.2-sol", "GPT-6.2 Sol"), m("openai/gpt-6.2-sol-fast", "GPT-6.2 Sol Fast"), m("x/deepseek-v4.1-flash-abliterated", "DeepSeek V4.1 Flash Abliterated")], efforts: vec!["low".into(), "high".into()], people: vec!["lucas".into()], streams: vec!["sam".into()], voices: Settings::default().every_voice(), acts: Settings::default().every_act() }
    }
    #[test]
    fn suggests_while_typing() {
        let a = around();
        assert_eq!(suggest("/", &a).len(), LIST.len());
        assert_eq!(suggest("/mo", &a)[0].fill, "/model ");
        assert_eq!(suggest("/model abli", &a)[0].fill, "/model x/deepseek-v4.1-flash-abliterated");
        assert_eq!(suggest("/model 6.2 fast", &a)[0].show, "GPT-6.2 Sol Fast");
        assert_eq!(suggest("/effort ", &a).iter().map(|h| h.show.as_str()).collect::<Vec<_>>(), ["auto", "low", "high"]);
        assert_eq!(suggest("/voice zoe", &a)[0].show, "Zoé");
        assert_eq!(suggest("/call lu", &a)[0].fill, "/call lucas = ");
        assert!(suggest("salut", &a).is_empty() && suggest("/say salut", &a).is_empty());
    }
    #[test]
    fn reads_commands() {
        assert_eq!(parse("/Model  gpt 6 "), Some(("model".into(), "gpt 6")));
        assert_eq!(parse("/stop"), Some(("stop".into(), "")));
        assert_eq!(parse("coucou / toi"), None);
        assert!(LIST.iter().all(|c| known(c.0)));
    }
}
