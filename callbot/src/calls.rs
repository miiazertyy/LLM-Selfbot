//! Whether to pick up when someone calls. The same rules, with the same names, as LLM-Selfbot's own call settings.
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Answer { Nobody, Known, Anyone }

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Rules {
    pub answer: Answer,
    pub quiet_hours: String, // "23-7", empty: any hour
    pub per_day: u32,
    pub ring_seconds: [f32; 2], // how long it lets it ring: shortest, longest
    pub max_minutes: u32,
}
impl Default for Rules { fn default() -> Self { Self { answer: Answer::Nobody, quiet_hours: String::new(), per_day: 10, ring_seconds: [2.0, 7.0], max_minutes: 10 } } }

impl Rules {
    pub fn tidy(mut self) -> Self {
        let [a, b] = self.ring_seconds.map(|x| if x.is_finite() { x.clamp(0.0, 25.0) } else { 3.0 });
        (self.ring_seconds, self.max_minutes) = ([a.min(b), a.max(b)], self.max_minutes.clamp(1, 600));
        self
    }
    /// Why it lets this one ring, if it does.
    pub fn refuse(&self, known: bool, today: u32, hour: u32) -> Option<&'static str> {
        match self.answer {
            Answer::Nobody => Some("it doesn't answer calls"),
            Answer::Known if !known => Some("it only answers people it has talked to"),
            _ if quiet(&self.quiet_hours, hour) => Some("quiet hours"),
            _ if today >= self.per_day => Some("enough calls today"),
            _ => None,
        }
    }
    /// `chance` goes from 0 to 1.
    pub fn ring_for(&self, chance: f32) -> f32 { self.ring_seconds[0] + (self.ring_seconds[1] - self.ring_seconds[0]) * chance }
}

/// Is this hour inside "23-7"? Anything that isn't two hours never is.
pub fn quiet(spec: &str, hour: u32) -> bool {
    let Some((a, b)) = spec.split_once('-') else { return false };
    let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) else { return false };
    let (a, b) = (a % 24, b % 24);
    if a <= b { hour >= a && hour < b } else { hour >= a || hour < b }
}

/// Calls picked up today. The file only ever holds one day.
pub fn today(file: &Path, day: &str) -> u32 { fs::read_to_string(file).ok().and_then(|t| t.split_once(' ').filter(|(d, _)| *d == day).and_then(|(_, n)| n.trim().parse().ok())).unwrap_or(0) }
pub fn count(file: &Path, day: &str) { let _ = fs::write(file, format!("{day} {}", today(file, day) + 1)); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn follows_the_rules() {
        let r = Rules { answer: Answer::Known, quiet_hours: "23-7".into(), per_day: 2, ..Default::default() };
        assert_eq!(r.refuse(true, 0, 12), None);
        assert!(r.refuse(false, 0, 12).is_some() && r.refuse(true, 2, 12).is_some() && r.refuse(true, 0, 3).is_some());
        assert_eq!(Rules { answer: Answer::Anyone, ..r }.refuse(false, 1, 7), None);
        assert!(Rules::default().refuse(true, 0, 12).is_some()); // off until switched on
    }
    #[test]
    fn quiet_hours_go_past_midnight() {
        for (spec, hour, is) in [("23-7", 23, true), ("23-7", 6, true), ("23-7", 7, false), ("9-17", 9, true), ("9-17", 17, false), ("", 3, false), ("soir", 22, false), ("24-6", 0, true)] { assert_eq!(quiet(spec, hour), is, "{spec} {hour}") }
    }
    #[test]
    fn rings_a_little_first() {
        let r = Rules { ring_seconds: [7.0, 2.0], max_minutes: 0, ..Default::default() }.tidy();
        assert_eq!((r.ring_for(0.0), r.ring_for(1.0), r.max_minutes), (2.0, 7.0, 1));
    }
    #[test]
    fn counts_only_today() {
        let f = std::env::temp_dir().join("callbot-calls-test.txt");
        let _ = fs::remove_file(&f);
        for _ in 0..3 { count(&f, "2026-12-27") }
        assert_eq!((today(&f, "2026-12-27"), today(&f, "2026-12-28")), (3, 0));
        count(&f, "2026-12-28");
        assert_eq!(today(&f, "2026-12-28"), 1);
        let _ = fs::remove_file(&f);
    }
}
