//! Runs slash commands, for the app's window and for LLM-Selfbot's panel.
use crate::{commands, engine::{Engine, Tab}, settings::{Chatty, Settings}};
use std::sync::Arc;

pub fn effort_name(e: &str) -> String { match e { "" => "Auto".into(), "xhigh" => "Very high".into(), e => e.chars().take(1).flat_map(char::to_uppercase).chain(e.chars().skip(1)).collect() } }

impl Engine {
    /// Does it, and says in the chat what it did. Gives back the page to open, for a command that needs one.
    pub fn command(self: &Arc<Self>, line: &str) -> Option<Tab> {
        let (name, arg) = commands::parse(line)?;
        let s = self.settings();
        let set = |f: &dyn Fn(&mut Settings)| self.update(|s| f(s));
        let models = || match &self.shared().models { Some(Ok(l)) => l.clone(), _ => vec![] };
        let done: String = match (name.as_str(), arg) {
            ("stop", _) => { self.hush(); "Stopped talking".into() }
            ("ask" | "say", "") => format!("Type something after /{name}"),
            ("ask", t) => { self.ask(t); return None }
            ("say", t) => { self.say(t); return None }
            ("mute", _) => { self.mute(true); "Muted, still hearing".into() }
            ("unmute", _) => { self.mute(false); "Unmuted".into() }
            ("on", _) => { self.start(); return None }
            ("off", _) => { self.stop(); "Turned off".into() }
            ("clear", _) => { self.clear(); return None }
            ("reload", _) => { self.load_models(true); "Getting your models again".into() }
            ("model", "") => return Some(Tab::Model),
            ("model", q) => {
                let list = models();
                match list.iter().find(|m| m.id == q).or_else(|| commands::find(&list, q, |m| format!("{} {}", m.name, m.id)).into_iter().find(|m| m.chat)) {
                    Some(m) => { self.try_model(m.id.clone()); format!("Trying {}", m.name) }
                    None => format!("No model like “{q}”"),
                }
            }
            ("effort", q) => {
                let m = models().into_iter().find(|m| m.id == s.model);
                let (have, called) = m.map(|m| (m.efforts, m.name)).unwrap_or((vec![], s.model.clone()));
                let q = q.to_lowercase();
                if q.is_empty() || q == "auto" { set(&|x| { x.effort.remove(&s.model); }); "Effort: Auto".into() }
                else if have.contains(&q) { set(&|x| { x.effort.insert(s.model.clone(), q.clone()); }); format!("Effort: {}", effort_name(&q)) }
                else if have.is_empty() { format!("{called} has only one level") }
                else { format!("{called} has: auto, {}", have.join(", ")) }
            }
            ("voice", "") => return Some(Tab::Voice),
            ("voice", q) => match commands::find(&s.every_voice(), q, |v| format!("{} {} {}", v.name, v.about, v.lang)).first() {
                Some(v) => { set(&|x| x.voice = v.id.to_string()); if !self.has_voice(&v.file) { self.get_voice(&v.file); format!("Voice: {}, downloading it", v.name) } else { format!("Voice: {}", v.name) } }
                None => format!("No voice like “{q}”"),
            },
            ("volume", q) => match q.trim_end_matches('%').parse::<u32>() { Ok(v) if v <= 100 => { set(&|x| x.volume = v); format!("Volume: {v}") } _ => "Volume goes from 0 to 100".into() },
            ("speed", q) => match q.replace(',', ".").trim_end_matches('x').parse::<f32>() { Ok(v) if (0.6..=1.6).contains(&v) => { set(&|x| x.speed = v); format!("Speed: {v}x") } _ => "Speed goes from 0.6 to 1.6".into() },
            ("talk", q) => match q.to_lowercase().as_str() {
                "called" => { set(&|x| x.chatty = Chatty::Named); "Talks only if called".into() }
                "normal" => { set(&|x| x.chatty = Chatty::Normal); "Talks normally".into() }
                "lots" | "a lot" => { set(&|x| x.chatty = Chatty::Lots); "Talks a lot".into() }
                _ => "Pick called, normal or lots".into(),
            },
            ("act", "") => return Some(Tab::Personality),
            ("act", q) => {
                let act = s.every_act().into_iter().find(|p| p.name.eq_ignore_ascii_case(q));
                set(&|x| match &act { Some(p) => x.act_like(p), None => x.persona = q.into() });
                format!("Acts like: {}", act.as_ref().map_or(q, |p| &p.name))
            }
            ("name", "") => "Type a name after /name".into(),
            ("name", q) => { set(&|x| x.name = q.into()); format!("It's called {} now", self.settings().name) }
            ("look", _) => {
                if !self.shared().screen.streams.iter().any(|s| s.watched) { "It isn't watching a stream right now".into() }
                else if !self.sees(&s.model) { "This model can't see pictures".into() }
                else { self.ask("What do you see on the stream right now?"); return None }
            }
            ("watch", q) => {
                let l: Vec<String> = self.shared().screen.streams.iter().map(|s| s.who.clone()).collect();
                match commands::find(&l, q, |s| s.clone()).first() { Some(w) => { self.watch(w, true); format!("Opening {w}'s stream") } None => "Nobody like that is sharing".into() }
            }
            ("unwatch", _) => { let w = self.shared().screen.streams.iter().find(|s| s.watched).map(|s| s.who.clone()); match w { Some(w) => { self.watch(&w, false); format!("Closing {w}'s stream") } None => "It isn't watching a stream".into() } }
            ("call", q) => {
                let (who, nick) = q.split_once('=').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((q, ""));
                let id = self.people().list.iter().find(|p| p.name().eq_ignore_ascii_case(who) || p.discord.eq_ignore_ascii_case(who)).map(|p| p.id);
                match id { _ if who.is_empty() || nick.is_empty() => "Like this: /call lucas = Lulu".into(), Some(id) => { self.people().rename(id, nick); format!("It calls {who} {nick} now") } None => format!("It hasn't heard anyone called {who} yet") }
            }
            _ => format!("There's no /{name}. Type / to see them all."),
        };
        self.tell(done);
        None
    }
}
