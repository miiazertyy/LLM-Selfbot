//! Who's talking. Discord's green ring gives the name, and the bot learns that person's voice from it, so it still
//! knows them when the ring can't be seen. Voices are kept as a short list of numbers, on this PC only.
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

pub const MODEL: &str = "people"; // its download
const NEW: f32 = 0.34; // less alike than this to everyone: somebody new

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Person {
    pub id: u64,
    pub discord: String, // name on their call tile, empty if only known by voice
    pub nick: String,    // what the bot calls them, empty: the Discord name
    pub heard: u32,
    pub account: String, // their Discord user ID, when LLM-Selfbot knows it
    print: Vec<f32>,
    learned: f32, // seconds of clean speech behind `print`
}
impl Person {
    pub fn name(&self) -> String { if !self.nick.trim().is_empty() { self.nick.trim().into() } else if !self.discord.is_empty() { self.discord.clone() } else { format!("Voice {}", self.id) } }
    pub fn known(&self) -> bool { !self.discord.is_empty() || !self.nick.trim().is_empty() }
}

pub struct People { pub list: Vec<Person>, file: PathBuf, next: u64, accounts: Vec<(String, String)> }

impl People {
    pub fn load(file: PathBuf) -> Self {
        let list: Vec<Person> = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { next: list.iter().map(|p| p.id).max().unwrap_or(0) + 1, list, file, accounts: vec![] }
    }
    /// Only people with a name are kept for next time.
    pub fn save(&self) {
        let keep: Vec<&Person> = self.list.iter().filter(|p| p.known()).collect();
        let _ = serde_json::to_string(&keep).map(|t| fs::write(&self.file, t));
    }
    pub fn rename(&mut self, id: u64, nick: &str) { if let Some(p) = self.list.iter_mut().find(|p| p.id == id) { p.nick = nick.chars().take(40).collect() } self.save() }
    pub fn forget(&mut self, id: Option<u64>) { self.list.retain(|p| id.is_some_and(|i| p.id != i)); self.save() }

    /// Names one phrase and learns from it. `ring`: whose ring was lit, and whether theirs was the only one.
    pub fn hear(&mut self, ring: Option<(&str, bool)>, print: Option<&[f32]>, secs: f32) -> Option<String> {
        let mut score: Vec<(f32, usize)> = print.map(|e| self.list.iter().enumerate().filter(|(_, p)| p.learned >= 1.0 && p.print.len() == e.len()).map(|(i, p)| (dot(e, &p.print), i)).collect()).unwrap_or_default();
        score.sort_by(|a, b| b.0.total_cmp(&a.0));
        let best = score.first().copied();
        let at = if let Some((who, alone)) = ring {
            let i = match self.list.iter().position(|p| p.discord == who) {
                Some(i) => i,
                // a voice it had no name for turns out to be them
                None => match best.filter(|b| alone && b.0 > 0.55 && self.list[b.1].discord.is_empty()) { Some((_, i)) => { self.list[i].discord = who.into(); i } None => self.add(who) },
            };
            if let Some(e) = print && alone && secs >= 1.2 {
                let p = &mut self.list[i];
                // someone else on their mic: right name, but not their voice
                if p.learned < 6.0 || p.print.len() != e.len() || dot(e, &p.print) > 0.25 { p.learn(e, secs) }
            }
            i
        } else {
            let e = print?;
            let need = if secs < 1.2 { 0.44 } else if secs < 2.2 { 0.48 } else { 0.51 };
            let clear = score.get(1).is_none_or(|s| best.is_some_and(|b| b.0 - s.0 > 0.06));
            match best {
                Some((s, i)) if s >= need && clear => { if s > 0.62 && secs >= 1.5 { self.list[i].learn(e, secs * 0.5) } i }
                b if secs >= 2.0 && b.is_none_or(|b| b.0 < NEW) && self.list.iter().filter(|p| !p.known()).count() < 8 => { let i = self.add(""); self.list[i].learn(e, secs); i }
                _ => return None,
            }
        };
        let p = &mut self.list[at];
        p.heard += 1;
        let (name, save) = (p.name(), p.known() && (p.heard < 6 || p.heard % 10 == 0));
        if save { self.save() }
        Some(name)
    }
    /// Who's in the call, as the name on their tile and their Discord user ID. Someone who changed their name stays the same person.
    pub fn link(&mut self, mut who: Vec<(String, String)>) {
        let names: Vec<String> = who.iter().map(|w| w.0.clone()).collect();
        who.retain(|(n, id)| !n.is_empty() && !id.is_empty() && names.iter().filter(|x| *x == n).count() == 1); // two people with one name: no way to tell
        for (name, id) in &who {
            let by_name = self.list.iter().position(|p| p.discord == *name && (p.account.is_empty() || p.account == *id));
            match (self.list.iter().position(|p| p.account == *id), by_name) {
                (Some(a), Some(b)) if a != b => { let old = self.list[b].heard; self.list[a].heard += old; self.list[a].discord = name.clone(); self.list.remove(b); }
                (Some(a), _) => self.list[a].discord = name.clone(),
                (None, Some(b)) => self.list[b].account = id.clone(),
                (None, None) => {}
            }
        }
        self.accounts = who;
        self.save();
    }
    fn add(&mut self, discord: &str) -> usize {
        let account = self.accounts.iter().find(|a| a.0 == discord).map(|a| a.1.clone()).unwrap_or_default();
        self.list.push(Person { id: self.next, discord: discord.into(), account, ..Default::default() });
        self.next += 1;
        self.list.len() - 1
    }
}

impl Person {
    fn learn(&mut self, e: &[f32], secs: f32) {
        if self.print.len() != e.len() { self.print = vec![0.0; e.len()]; self.learned = 0.0 }
        let old = self.learned.min(60.0); // keeps adapting, slowly
        for (a, b) in self.print.iter_mut().zip(e) { *a = *a * old + b * secs }
        unit(&mut self.print);
        self.learned += secs;
    }
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() }
pub fn unit(v: &mut [f32]) { let n = dot(v, v).sqrt().max(1e-9); v.iter_mut().for_each(|x| *x /= n) }

/// One look at the rings: when, and who was lit.
pub type Look = (u64, Vec<String>);

/// Who had the ring during a phrase, in order: name, whether they were alone, and when their part starts.
/// Short flickers (a cough, an "ouais" over someone) don't count as a new part.
pub fn turns(looks: &[Look]) -> Vec<(String, bool, u64)> {
    let mut runs: Vec<(String, u64, u64, u32, u32)> = Vec::new(); // name, from, to, looks, looks with others lit too
    for (t, lit) in looks {
        let Some(first) = lit.first() else { continue };
        let who = runs.last().map(|r| r.0.clone()).filter(|w| lit.contains(w)).unwrap_or_else(|| first.clone());
        match runs.last_mut() {
            Some(r) if r.0 == who => { r.2 = *t; r.3 += 1; r.4 += (lit.len() > 1) as u32 }
            _ => runs.push((who, *t, *t, 1, (lit.len() > 1) as u32)),
        }
    }
    let longest = runs.iter().map(|r| r.2 - r.1).max().unwrap_or(0);
    runs.retain(|r| r.2 - r.1 >= 700.min(longest));
    let mut out: Vec<(String, bool, u64)> = Vec::new();
    for r in runs {
        let alone = r.4 * 6 <= r.3;
        match out.last_mut() { Some(o) if o.0 == r.0 => o.1 &= alone, _ => out.push((r.0, alone, r.1)) }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn looks(s: &str) -> Vec<Look> { s.split(' ').enumerate().map(|(i, w)| (i as u64 * 200, if w == "-" { vec![] } else { w.split('+').map(String::from).collect() })).collect() }
    fn voice(n: usize) -> Vec<f32> { let mut v = vec![0.1; 16]; v[n] = 1.0; unit(&mut v); v }
    fn new() -> People { People { list: vec![], file: std::env::temp_dir().join("callbot-people-test.json"), next: 1, accounts: vec![] } }

    #[test]
    fn follows_the_ring() {
        assert_eq!(turns(&looks("- a a a a a -")), [("a".to_string(), true, 200)]);
        assert_eq!(turns(&looks("a a a a a b a a a a")).len(), 1); // a flicker
        let two = turns(&looks("a a a a a a - b b b b b b"));
        assert_eq!((two.len(), two[1].0.as_str(), two[1].2), (2, "b", 1400));
        assert!(!turns(&looks("a a+b a+b a+b a"))[0].1);
        assert!(turns(&looks("- - -")).is_empty());
        assert_eq!(turns(&looks("- a -")).len(), 1); // a quick "oui"
    }
    #[test]
    fn learns_names_from_the_ring_then_knows_the_voice() {
        let mut p = new();
        assert_eq!(p.hear(None, Some(&voice(1)), 3.0).as_deref(), Some("Voice 1"));
        assert_eq!(p.hear(Some(("lucas", true)), Some(&voice(1)), 3.0).as_deref(), Some("lucas")); // same person, now with a name
        assert_eq!(p.list.len(), 1);
        assert_eq!(p.hear(Some(("sam", true)), Some(&voice(5)), 3.0).as_deref(), Some("sam"));
        assert_eq!(p.hear(None, Some(&voice(5)), 1.0).as_deref(), Some("sam"));
        assert_eq!(p.hear(None, Some(&voice(1)), 1.0).as_deref(), Some("lucas"));
        assert_eq!(p.hear(None, Some(&voice(9)), 1.0), None); // too short to be sure it's someone new
        p.rename(p.list[1].id, "Sammy");
        assert_eq!(p.hear(None, Some(&voice(5)), 1.0).as_deref(), Some("Sammy"));
        // LLM-Selfbot says who has which account. A new name on Discord is still the same person.
        p.link(vec![("lucas".into(), "11".into()), ("sam".into(), "22".into())]);
        p.link(vec![("Lulu".into(), "11".into()), ("two".into(), "33".into()), ("two".into(), "44".into())]);
        assert_eq!(p.hear(Some(("Lulu", true)), None, 1.0).as_deref(), Some("Lulu"));
        assert_eq!((p.list.len(), p.list[0].account.as_str(), p.list[0].heard > 2), (2, "11", true));
        p.hear(Some(("two", true)), None, 1.0);
        assert_eq!(p.list[2].account, ""); // two people called that
        p.forget(None);
        assert!(p.list.is_empty());
    }
}
