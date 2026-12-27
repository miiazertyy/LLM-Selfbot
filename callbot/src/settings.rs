//! Everything you can change, saved to settings.json. What people say is never saved.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

pub const PRESETS: [(&str, &str); 5] = [
    ("Funny friend", "You're one of the friends in this call. Short, direct and funny. You can tease people, but no hate and no threats."),
    ("Roaster", "You roast everyone, yourself included. One quick comeback at a time. Never about someone's origin, religion, body or family, and no threats."),
    ("Chill", "You're calm and easygoing. You talk little, you listen, and you say something nice or dry when it fits."),
    ("Hype", "You hype everyone up like it's a final. Big energy, short lines, you celebrate every small win."),
    ("Helper", "You're here to help. You answer questions clearly in one or two sentences, and you say so when you don't know."),
];

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Chatty { Named, Normal, Lots }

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
    pub version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: "ChatGPT".into(),
            aliases: "GPT".into(),
            persona: PRESETS[0].1.into(),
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
            version: 2,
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
        self.version = 2;
        if !DISCORDS.iter().any(|d| d.0 == self.discord) { self.discord = DISCORDS[0].0.into() }
        if !VOICES.iter().any(|v| v.id == self.voice) { self.voice = Self::default().voice }
        self.speed = if self.speed.is_finite() { self.speed.clamp(0.6, 1.6) } else { 1.0 };
        self
    }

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
pub const SUPER: &str = "supertonic3"; // the natural voices share one download

pub struct Voice { pub id: &'static str, pub file: &'static str, pub speaker: i32, pub name: &'static str, pub lang: &'static str, pub about: &'static str }
const fn v(id: &'static str, file: &'static str, speaker: i32, name: &'static str, lang: &'static str, about: &'static str) -> Voice { Voice { id, file, speaker, name, lang, about } }
pub const VOICES: [Voice; 20] = [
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
    v("fr_FR-gilles-low", "fr_FR-gilles-low", 0, "Gilles", "French", "man"),
    v("en_US-hfc_female-medium", "en_US-hfc_female-medium", 0, "Hazel", "English", "woman, American"),
    v("en_US-hfc_male-medium", "en_US-hfc_male-medium", 0, "Hank", "English", "man, American"),
    v("en_US-ryan-high", "en_US-ryan-high", 0, "Ryan", "English", "man, American"),
    v("en_GB-jenny_dioco-medium", "en_GB-jenny_dioco-medium", 0, "Jenny", "English", "woman, British"),
    v("en_GB-alan-medium", "en_GB-alan-medium", 0, "Alan", "English", "man, British"),
];
pub fn voice(id: &str) -> &'static Voice { VOICES.iter().find(|v| v.id == id).unwrap_or(&VOICES[0]) }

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
