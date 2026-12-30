//! How often it may send: a random gap between two, so many an hour, and not at night. A new account is what Telegram limits, so
//! these begin gentler than anywhere else.
use crate::{dice::Dice, hours};
use std::collections::VecDeque;

#[derive(Default, Clone)]
pub struct Pace {
    /// The gap, in seconds, how many an hour, and when it is quiet ("1-8").
    least: f64, most: f64, hourly: usize, quiet: String,
    sent: VecDeque<f64>, last: f64, gap: f64, held: f64,
}

impl Pace {
    pub fn new(least: f64, most: f64, hourly: usize, quiet: String) -> Self { Pace { least, most, hourly, quiet, ..Pace::default() } }
    /// How long Telegram still wants it to wait.
    pub fn held(&self, now: f64) -> f64 { (self.held - now).max(0.0) }
    /// How long until the next one may go, in seconds.
    pub fn wait(&mut self, now: f64) -> f64 {
        if now < self.held { return self.held(now) }
        if let Some(end) = hours::quiet_until(&self.quiet, now as i64) { return (end as f64 - now).max(1.0) }
        while self.sent.front().is_some_and(|t| now - t >= 3600.0) { self.sent.pop_front(); }
        // Not before the oldest of the last so many is an hour ago.
        if self.sent.len() >= self.hourly.max(1) { return (3600.0 - (now - self.sent[self.sent.len() - self.hourly.max(1)])).max(1.0) }
        (self.gap - (now - self.last)).max(0.0)
    }
    /// One went.
    pub fn sent(&mut self, now: f64, dice: &mut Dice) {
        self.last = now;
        self.sent.push_back(now);
        self.gap = dice.between(self.least, self.most.max(self.least));
        // Now and then somebody puts their phone away for a few minutes.
        if dice.roll() < 0.08 { self.gap += dice.between(120.0, 300.0) }
    }
    /// Telegram asked it to wait.
    pub fn hold(&mut self, until: f64) { self.held = self.held.max(until) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn when_the_next_one_goes() {
        let mut p = Pace::new(8.0, 30.0, 3, String::new());
        let mut d = Dice::told(vec![0.5]);
        assert_eq!(p.wait(1000.0), 0.0);
        p.sent(1000.0, &mut d);
        assert_eq!((p.wait(1000.0), p.wait(1010.0), p.wait(1020.0)), (19.0, 9.0, 0.0));
        p.sent(1100.0, &mut d);
        p.sent(1200.0, &mut d);
        assert_eq!((p.wait(1300.0), p.wait(4599.5), p.wait(4600.0)), (3300.0, 1.0, 0.0));
        p.hold(5000.0);
        p.hold(4000.0);
        assert_eq!((p.wait(4600.0), p.wait(5000.0)), (400.0, 0.0));
        p.sent(5000.0, &mut Dice::told(vec![0.05]));
        assert_eq!(p.wait(5000.0).round(), (8.0 + 22.0 * 0.05 + 120.0 + 180.0 * 0.05_f64).round());
        p.quiet = "0-23".into();
        assert!(p.wait(6000.0) > 0.0);
    }
}
