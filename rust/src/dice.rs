//! Chance: how long to wait, which word to get wrong. A test says what comes up (tests/contract/manner_check.py).
#[derive(Default)]
pub struct Dice(Option<(Vec<f64>, usize)>);

impl Dice {
    /// These come up, one after the other and round again.
    pub fn told(rolls: Vec<f64>) -> Self { Dice(Some((rolls, 0))) }
    /// From 0 up to 1.
    pub fn roll(&mut self) -> f64 {
        let Some((rolls, at)) = &mut self.0 else { return (getrandom::u64().unwrap_or(1 << 63) >> 11) as f64 / (1u64 << 53) as f64 };
        *at += 1;
        rolls[(*at - 1) % rolls.len()]
    }
    pub fn between(&mut self, low: f64, high: f64) -> f64 { low + (high - low) * self.roll() }
    /// A whole number, both ends included.
    pub fn whole(&mut self, low: usize, high: usize) -> usize { low + (self.roll() * (high.saturating_sub(low) + 1) as f64) as usize }
    pub fn one<'a, T>(&mut self, of: &'a [T]) -> Option<&'a T> { if of.is_empty() { None } else { of.get(self.whole(0, of.len() - 1)) } }
}
