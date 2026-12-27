//! Everything you can change, saved to settings.json. What people say is never saved.
use crate::{acting::Fx, calls, own::{self, Act, Made, Own}};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap, fs, path::Path};

/// A way to act. Some only make sense if it also talks more or less, or remembers more of the call.
pub struct Preset { pub name: &'static str, pub text: &'static str, talks: Option<Chatty>, whole_call: bool }
const fn p(name: &'static str, text: &'static str) -> Preset { Preset { name, text, talks: None, whole_call: false } }
impl Preset { pub fn act(&self) -> Act { Act { name: self.name.into(), text: self.text.into(), talks: self.talks, whole_call: self.whole_call } } }
pub const PRESETS: [Preset; 7] = [
    p("Funny", "You're one of the people in this call, and the funny one. Short, direct and quick. You can tease people, but no hate and no threats."),
    p("Roaster", "You roast everyone, yourself included. One quick comeback at a time. Never about someone's origin, religion, body or family, and no threats."),
    p("Chill", "You're calm and easygoing. You talk little, you listen, and you say something nice or dry when it fits."),
    p("Hype", "You hype everyone up like it's a final. Big energy, short lines, you celebrate every small win."),
    p("Assistant", "You're an assistant. You answer questions clearly and correctly, you say so when you don't know, and you stay out of it when nobody needs you."),
    Preset { talks: Some(Chatty::Named), whole_call: true, ..p("Meeting notes", "You take the notes in this meeting. You listen and stay quiet. When someone asks for the notes or a summary, say what was decided, who does what and by when, and what is still open, with their names. You can use up to six sentences for that. Only what was really said, never a guess.") },
    Preset { talks: Some(Chatty::Lots), ..p("Translator", "You're the interpreter in this call, between French and English. Each time someone speaks one of them, say the same thing in the other one, as if you were them. Leave nothing out, add nothing, never answer for them and never comment.") },
];
const OLD_FUNNY: &str = "You're one of the friends in this call. Short, direct and funny. You can tease people, but no hate and no threats.";
const OLD_HELPER: &str = "You're here to help. You answer questions clearly in one or two sentences, and you say so when you don't know.";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Chatty { Named, Normal, Lots }

/// What you changed about one voice.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Tune { pub pitch: f32, pub fx: Fx } // pitch in semitones: 12 is an octave up

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub aliases: String,
    pub persona: String,
    pub model: String,
    pub chatty: Chatty,
    pub voice: String,
    pub speed: f32,
    pub volume: u32,
    pub ears: String,
    pub mouth: String,
    pub autostart: bool,
    pub greet: bool,
    pub greeting: String,
    pub latency: BTreeMap<String, f32>,
    pub effort: BTreeMap<String, String>, // per model, missing means the model decides
    pub look: bool,
    pub open_streams: bool,
    pub react: bool,
    pub people: bool, // tell people apart
    pub discord: String, // which Discord the bot's account is on
    pub whole_call: bool, // keeps the whole call in mind, not only the last few minutes
    pub calls: calls::Rules,
    pub voices: Vec<Own>, // the ones you made or brought
    pub tune: BTreeMap<String, Tune>, // per voice
    pub acts: Vec<Act>, // your own ways to act
    pub words: Vec<(String, String)>, // a word, and how to say it
    pub never: String, // words it never says, with commas
    pub ready: bool, // everything on the first-start list worked once
    pub version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: "ChatGPT".into(),
            aliases: "GPT".into(),
            persona: PRESETS[0].text.into(),
            model: "openai/gpt-6.2-sol-fast".into(),
            chatty: Chatty::Normal,
            voice: "super#1".into(),
            speed: 1.0,
            volume: 49,
            ears: "Speakers (Steam Streaming Speakers)".into(),
            mouth: "Speakers (Steam Streaming Microphone)".into(),
            autostart: true,
            greet: true,
            greeting: "Salut, c'est {name}. J'entends l'appel, parlez-moi.".into(),
            latency: BTreeMap::new(),
            effort: BTreeMap::new(),
            look: true,
            open_streams: true,
            react: false,
            people: true,
            discord: "Discord".into(),
            whole_call: false,
            calls: calls::Rules::default(),
            voices: vec![],
            tune: BTreeMap::new(),
            acts: vec![],
            words: vec![],
            never: String::new(),
            ready: false,
            version: 3,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str::<Self>(&text) {
            Ok(mut s) => {
                if !text.contains("\"version\"") && s.voice == "fr_FR-siwis-medium" { s.voice = Self::default().voice } // the old default sounded robotic
                s.tidy()
            }
            Err(_) => {
                let _ = fs::rename(path, path.with_extension("broken.json")); // keep it, start fresh
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        fs::rename(tmp, path)
    }

    pub fn tidy(mut self) -> Self {
        self.name = self.name.trim().chars().take(40).collect();
        if self.name.is_empty() { self.name = Self::default().name }
        self.volume = self.volume.min(100);
        self.version = 3;
        self.calls = self.calls.tidy();
        if self.persona == OLD_FUNNY { self.persona = PRESETS[0].text.into() }
        if self.persona == OLD_HELPER { self.persona = PRESETS[4].text.into() }
        if !DISCORDS.iter().any(|d| d.0 == self.discord) { self.discord = DISCORDS[0].0.into() }
        self.voices.retain(Own::sane);
        self.voices.truncate(50);
        self.voices = self.voices.into_iter().map(Own::tidy).collect();
        self.acts.truncate(50);
        self.acts = self.acts.into_iter().map(Act::tidy).collect();
        self.words.truncate(200);
        for (a, b) in &mut self.words { for t in [a, b] { if t.len() > 200 { *t = own::short(t, 100) } } }
        if self.persona.len() > 8000 { self.persona = self.persona.chars().take(2000).collect() }
        for t in self.tune.values_mut() { t.pitch = if t.pitch.is_finite() { t.pitch.clamp(-6.0, 6.0) } else { 0.0 } }
        self.tune.retain(|_, t| *t != Tune::default());
        if !self.every_voice().iter().any(|v| v.id == self.voice) { self.voice = Self::default().voice }
        self.speed = if self.speed.is_finite() { self.speed.clamp(0.6, 1.6) } else { 1.0 };
        self
    }

    pub fn act_like(&mut self, new: &Act) {
        let old = self.every_act().into_iter().find(|x| x.text == self.persona);
        if old.is_some_and(|o| o.talks == Some(self.chatty)) { self.chatty = Chatty::Normal } // the last one had set that
        if let Some(t) = new.talks { self.chatty = t }
        self.whole_call = new.whole_call;
        self.persona = new.text.clone();
    }
    /// The app's ways to act, then yours.
    pub fn every_act(&self) -> Vec<Act> { PRESETS.iter().map(Preset::act).chain(self.acts.iter().cloned()).collect() }
    /// The app's voices, then yours. Your natural ones come right after the app's ten in the engine, in this order.
    pub fn every_voice(&self) -> Vec<Voice> {
        let mut n = own::NATURAL;
        VOICES.iter().cloned().chain(self.voices.iter().map(|o| {
            let (file, speaker, lang) = match o.kind { Made::Piper { french, speaker, .. } => (o.id.clone().into(), speaker, if french { "French" } else { "English" }), _ => { n += 1; (SUPER.into(), n - 1, "Natural") } };
            Voice { id: o.id.clone().into(), file, speaker, name: o.name.clone().into(), lang, about: o.about.clone().into() }
        })).collect()
    }
    pub fn voice_of(&self, id: &str) -> Voice { self.every_voice().into_iter().find(|v| v.id == id).unwrap_or_else(|| VOICES[1].clone()) }
    pub fn tune_of(&self, id: &str) -> Tune { self.tune.get(id).copied().unwrap_or_default() }
    /// Your way to say your words.
    pub fn say_it(&self, text: &str) -> String { self.words.iter().fold(text.into(), |t, (a, b)| own::swap(&t, a, b)) }
    /// Without the words it never says.
    pub fn bleep(&self, text: &str) -> String { self.never.split(',').filter(|w| !w.trim().is_empty()).fold(text.into(), |t, w| own::swap(&t, w, "bip")) }

    /// How hard this model thinks: empty means the model decides.
    pub fn effort_of(&self, model: &str) -> String { self.effort.get(model).cloned().unwrap_or_default() }
    /// Answer times are kept per model and effort.
    pub fn speed_key(&self, model: &str) -> String { match self.effort_of(model) { e if e.is_empty() => model.into(), e => format!("{model}#{e}") } }

    /// Slider to loudness. 49 is the level the call liked.
    pub fn gain(&self) -> f32 { (self.volume as f32 / 100.0).powi(2) / 2.0 }

    /// Was the bot called by name? Speech gets misheard ("Cha Jepe"), so longer names also match by sound.
    pub fn named(&self, text: &str) -> bool {
        let line = plain(text);
        let words: Vec<&str> = line.split(' ').filter(|w| !w.is_empty()).collect();
        let sounds: Vec<String> = words.iter().map(|w| sound(w)).collect();
        std::iter::once(self.name.as_str()).chain(self.aliases.split(',')).any(|n| {
            let n = plain(n).replace(' ', "");
            let key = sound(&n);
            // the name can be split over a few words: "chat j'ai pété"
            !n.is_empty() && (0..words.len()).any(|i| (i + 1..=words.len().min(i + 5)).any(|j| words[i..j].concat() == n || (key.len() >= 3 && sounds[i..j].concat() == key)))
        })
    }
}

/// Roughly how a word sounds, French or English: only the consonants that survive being misheard.
fn sound(word: &str) -> String {
    let c: Vec<char> = word.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied().unwrap_or(' ');
        let s = match c[i] {
            't' if c[i..].starts_with(&['t', 'c', 'h']) => { i += 2; 'C' }
            'c' | 's' if next == 'h' => { i += 1; 'C' }
            'p' if next == 'h' => { i += 1; 'F' }
            'c' if matches!(next, 'e' | 'i' | 'y') => 'S',
            'g' if !matches!(next, 'a' | 'o' | 'u' | 'l' | 'r' | 'n') => 'J', // GPT is read "jé pé té"
            'c' | 'k' | 'q' | 'g' => 'K',
            'j' => 'J', 'p' | 'b' => 'P', 's' | 'z' | 'x' => 'S', 'f' | 'v' => 'F', 'm' | 'n' => 'N', 'l' => 'L', 'r' => 'R',
            _ => ' ', // vowels, and t/d, which get lost all the time
        };
        if s != ' ' && !(i > 0 && c[i] == c[i - 1]) { out.push(s) }
        i += 1;
    }
    out
}

pub fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        let c = match c {
            'à' | 'â' | 'ä' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o', 'ù' | 'û' | 'ü' => 'u', 'ç' => 'c', c => c,
        };
        if c.is_alphanumeric() { out.push(c) } else if !out.ends_with(' ') { out.push(' ') }
    }
    out.trim().to_string()
}

pub const DISCORDS: [(&str, &str); 3] = [("Discord", "Discord"), ("DiscordCanary", "Canary"), ("DiscordPTB", "PTB")];
pub fn discord_name(id: &str) -> &'static str { match DISCORDS.iter().find(|d| d.0 == id) { Some(d) if d.1 != "Discord" => if d.1 == "PTB" { "Discord PTB" } else { "Discord Canary" }, _ => "Discord" } }
pub const SUPER: &str = "supertonic3"; // the natural voices share one download

type Text = Cow<'static, str>;
#[derive(Clone, PartialEq, Debug)]
pub struct Voice { pub id: Text, pub file: Text, pub speaker: i32, pub name: Text, pub lang: &'static str, pub about: Text }
const fn v(id: &'static str, file: &'static str, speaker: i32, name: &'static str, lang: &'static str, about: &'static str) -> Voice { Voice { id: Cow::Borrowed(id), file: Cow::Borrowed(file), speaker, name: Cow::Borrowed(name), lang, about: Cow::Borrowed(about) } }
pub static VOICES: [Voice; 17] = [
    v("super#0", SUPER, 0, "Léa", "Natural", "woman, medium"),
    v("super#1", SUPER, 1, "Jade", "Natural", "girl, lively"),
    v("super#2", SUPER, 2, "Nora", "Natural", "woman, low"),
    v("super#3", SUPER, 3, "Zoé", "Natural", "woman, high and quick"),
    v("super#4", SUPER, 4, "Inès", "Natural", "woman, deep"),
    v("super#5", SUPER, 5, "Hugo", "Natural", "man, light"),
    v("super#6", SUPER, 6, "Marc", "Natural", "man, deep"),
    v("super#7", SUPER, 7, "Théo", "Natural", "man, quick"),
    v("super#8", SUPER, 8, "Sami", "Natural", "man, medium"),
    v("super#9", SUPER, 9, "Victor", "Natural", "man, very deep"),
    v("fr_FR-siwis-medium", "fr_FR-siwis-medium", 0, "Siwis", "French", "woman"),
    v("fr_FR-upmc-medium#jessica", "fr_FR-upmc-medium", 0, "Jessica", "French", "woman"),
    v("fr_FR-upmc-medium#pierre", "fr_FR-upmc-medium", 1, "Pierre", "French", "man"),
    v("fr_FR-tom-medium", "fr_FR-tom-medium", 0, "Tom", "French", "man"),
    v("fr_FR-gilles-medium", "fr_FR-gilles-medium", 0, "Gilles", "French", "man, reads like a book"),
    v("en_US-kristin-medium", "en_US-kristin-medium", 0, "Kristin", "English", "woman, American"),
    v("en_US-norman-medium", "en_US-norman-medium", 0, "Norman", "English", "man, American"),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hears_its_name() {
        let s = Settings { aliases: "GPT, Claude".into(), ..Default::default() };
        for t in ["Eh chat GPT, ça va ?", "ChatGPT !", "Claude, réponds", "hé Chat-GPT", "Cha Jepe, c'est quoi la capitale", "Chagipet, tu m'entends?", "Chat j'ai pété, t'es là", "Tchat gépété", "Chadjipiti what's up"] { assert!(s.named(t), "{t}") }
        for t in ["on mange quoi", "j'ai pété un câble", "", "le chat dort", "change pas de place", "je cherche un truc", "ça coûte cent euros", "la clé de la maison", "il a chargé son téléphone", "chez papa", "j'ai acheté du pain", "j'échappe à la police"] { assert!(!s.named(t), "{t}") }
    }
    #[test]
    fn acting_like_someone_else() {
        let mut s = Settings::default();
        let pick = |n: &str| PRESETS.iter().find(|p| p.name == n).unwrap().act();
        s.act_like(&pick("Meeting notes"));
        assert!(s.chatty == Chatty::Named && s.whole_call);
        s.act_like(&pick("Chill")); // back to how it was
        assert!(s.chatty == Chatty::Normal && !s.whole_call);
        s.chatty = Chatty::Lots; // your own choice stays
        s.act_like(&pick("Funny"));
        assert_eq!(s.chatty, Chatty::Lots);
        assert_eq!(Settings { persona: OLD_FUNNY.into(), ..Default::default() }.tidy().persona, PRESETS[0].text);
        assert!(!PRESETS.iter().any(|p| p.text.contains("friend")));
    }
    #[test]
    fn voices_have_a_download() { assert!(VOICES.iter().all(|v| v.file == SUPER || crate::piper::url(&v.file).is_some())) }
    #[test]
    fn your_own_voices_and_words() {
        let mix = |id: &str| Own { id: id.into(), name: id.to_uppercase(), about: String::new(), kind: Made::Mix { a: 1, b: 3, share: 0.5 } };
        let piper = Own { id: "own-p".into(), kind: Made::Piper { french: false, speaker: 4, speakers: 9 }, ..mix("own-p") };
        let mut s = Settings { voices: vec![mix("own-a"), piper, mix("own-b"), mix("../bad")], voice: "own-b".into(), ..Default::default() }.tidy();
        assert_eq!((s.voices.len(), s.voice.as_str()), (3, "own-b"));
        let find = |id: &str| { let v = s.voice_of(id); (v.file.to_string(), v.speaker, v.lang) };
        assert_eq!((find("own-a"), find("own-b"), find("own-p")), ((SUPER.into(), 10, "Natural"), (SUPER.into(), 11, "Natural"), ("own-p".into(), 4, "English")));
        s.words = vec![("GPT".into(), "gépété".into())];
        s.never = "zut, mince alors ,".into();
        assert_eq!(s.bleep("Zut ! Mince alors, minces."), "bip ! bip, minces.");
        assert_eq!(s.say_it("dis GPT"), "dis gépété");
        s.tune.insert("own-a".into(), Tune { pitch: 99.0, fx: Fx::Robot });
        s.tune.insert("super#1".into(), Tune::default());
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let back = back.tidy();
        assert_eq!((back.tune.len(), back.tune_of("own-a").pitch), (1, 6.0));
    }
    #[test]
    fn broken_file_gives_defaults() {
        let p = std::env::temp_dir().join("callbot-broken-test.json");
        fs::write(&p, "{\"name\": 5, \"vol").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        let _ = fs::remove_file(p.with_extension("broken.json"));
        fs::write(&p, "{\"volume\": 900, \"name\": \"  \"}").unwrap(); // half filled, silly values
        let s = Settings::load(&p);
        assert_eq!((s.volume, s.name.as_str()), (100, "ChatGPT"));
        let _ = fs::remove_file(&p);
    }
}
