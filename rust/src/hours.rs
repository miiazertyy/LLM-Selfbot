//! What time it is somewhere else: a persona has a time zone of its own, and sleeps by it. The zones and when their clocks
//! change are in zones.txt (scripts/time_zones.py): Windows has none under these names.
use crate::{clock, config::get, py};
use chrono::{DateTime, Datelike, NaiveDateTime, Timelike, Weekday};
use serde_json::Value;

/// How far ahead of London a zone is at this moment, in seconds.
pub fn offset(zone: &str, at: i64) -> Option<i64> {
    let rule = include_str!("zones.txt").lines().find_map(|l| { let (rule, places) = l.split_once(' ')?; places.split(' ').any(|p| p == zone).then_some(rule) })?;
    let (rule, besides) = rule.split_once(';').unwrap_or((rule, ""));
    // Once in a while a country does something else for a winter.
    for time in besides.split(';') { if let [from, to, ahead] = time.split('/').filter_map(|n| n.parse::<i64>().ok()).collect::<Vec<_>>()[..] && (from..to).contains(&at) { return Some(ahead) } }
    let mut parts = rule.split(',');
    let (_, rest) = name(parts.next()?);
    let (ahead, rest) = time(rest);
    let (std, Some(from), Some(to)) = (-ahead, parts.next(), parts.next()) else { return Some(-ahead) };
    // In summer an hour more, unless it says how much.
    let (_, rest) = name(rest);
    let dst = if rest.is_empty() { std + 3600 } else { -time(rest).0 };
    let year = DateTime::from_timestamp(at + std, 0)?.year();
    let (from, to) = (change(from, year)? - std, change(to, year)? - dst);
    Some(if if from < to { from <= at && at < to } else { at < to || from <= at } { dst } else { std })
}

/// The zone's own name, CET or <+08>, and what comes after.
fn name(s: &str) -> (&str, &str) { s.split_at(if s.starts_with('<') { s.find('>').map_or(s.len(), |i| i + 1) } else { s.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(s.len()) }) }

/// -5:30 in seconds, and what comes after.
fn time(s: &str) -> (i64, &str) {
    let (t, rest) = s.split_at(s.find(|c: char| !matches!(c, '0'..='9' | '+' | '-' | ':')).unwrap_or(s.len()));
    let far = t.trim_start_matches(['+', '-']).split(':').zip([3600, 60, 1]).map(|(n, each)| n.parse::<i64>().unwrap_or(0) * each).sum::<i64>();
    (if t.starts_with('-') { -far } else { far }, rest)
}

/// When the clocks change that year, by the clock before it: M3.5.0/3 is the last Sunday of March, at three.
fn change(rule: &str, year: i32) -> Option<i64> {
    let (day, at) = rule.strip_prefix('M')?.split_once('/').unwrap_or((rule.strip_prefix('M')?, "2"));
    let mut n = day.split('.').map(|n| n.parse::<u32>().ok());
    let (month, week, day) = (n.next()??, n.next()??, n.next()??);
    let day = Weekday::try_from(((day + 6) % 7) as u8).ok()?;
    let on = (1..=week).rev().find_map(|w| chrono::NaiveDate::from_weekday_of_month_opt(year, month, day, w as u8))?;
    Some(on.and_hms_opt(0, 0, 0)?.and_utc().timestamp() + time(at).0)
}

/// What a clock there shows. A zone nobody knows is this computer's own.
pub fn there(zone: &str, at: i64) -> NaiveDateTime {
    let ahead = offset(zone, at).unwrap_or_else(|| clock::local(at).offset().local_minus_utc() as i64);
    DateTime::from_timestamp(at + ahead, 0).unwrap_or_default().naive_utc()
}

/// The time in Paris, as the personas are told it: "Monday 28 December 2026, 08:15".
pub fn in_paris() -> String { there("Europe/Paris", clock::secs() as i64).format("%A %d %B %Y, %H:%M").to_string() }

/// "23-7" as two hours of the day.
fn hours(v: &Value) -> Option<(i64, i64)> {
    let of = |s: &str| s.trim().parse().ok().filter(|h| (0..24).contains(h));
    let t = py::text(v);
    let (from, to) = t.split_once('-')?;
    Some((of(from)?, of(to)?))
}

/// When quiet hours like "23-7" end, by this computer's clock. None: these are none.
pub fn quiet_until(set: &str, at: i64) -> Option<i64> {
    let hour = |s: &str| Some(s.trim()).filter(|s| (1..=2).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit())).and_then(|s| s.parse::<u32>().ok()).map(|h| h % 24);
    let (from, to) = set.split_once('-')?;
    let (from, to, now) = (hour(from)?, hour(to)?, clock::local(at).naive_local());
    if !if from <= to { (from..to).contains(&now.hour()) } else { now.hour() >= from || now.hour() < to } { return None }
    let end = now.date().and_hms_opt(to, 0, 0)?;
    clock::from_local(if end <= now { end + chrono::Duration::days(1) } else { end })
}

/// Whether it is asleep (bot.night_invisible), and for how many seconds that goes on. None: it never is.
pub fn night(set: &Value, at: i64) -> Option<(bool, i64)> {
    if !py::truthy(&set["enabled"]) { return None }
    let (from, to) = hours(get(set, "hours")?).filter(|(from, to)| from != to)?;
    let now = there(set["timezone"].as_str().unwrap_or(""), at);
    let hour = now.hour() as i64;
    let night = if from > to { hour >= from || hour < to } else { from <= hour && hour < to };
    let left = match ((if night { to } else { from }) - hour).rem_euclid(24) { 0 => 24, h => h };
    // To the minute: rounded to the hour, 07:59 was another whole hour of sleep.
    Some((night, (left * 3600 - now.num_seconds_from_midnight() as i64 % 3600).max(60)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clocks_change() {
        // Cuba left its clocks alone in the winter of 2026, and has older names as well.
        assert_eq!(["America/Havana", "Cuba", "US/Eastern", "Asia/Calcutta"].map(|z| offset(z, 1_800_000_000)), [Some(-4 * 3600), Some(-4 * 3600), Some(-5 * 3600), Some(19800)]);
        assert_eq!(offset("Cuba", 1_831_000_000), Some(-5 * 3600));
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap().and_utc().timestamp();
        for (zone, when, ahead) in [("Europe/Paris", "2026-03-29 00:59", 60), ("Europe/Paris", "2026-03-29 01:00", 120), ("Europe/Paris", "2026-10-25 00:59", 120), ("Europe/Paris", "2026-10-25 01:00", 60),
            ("Australia/Sydney", "2026-01-01 00:00", 660), ("Australia/Sydney", "2026-07-01 00:00", 600), ("Asia/Kathmandu", "2026-07-01 00:00", 345), ("America/St_Johns", "2026-07-01 00:00", -150)] {
            assert_eq!(offset(zone, at(when)), Some(ahead * 60), "{zone} {when}");
        }
        assert_eq!(offset("Nowhere/Land", 0), None);
        assert_eq!(there("Asia/Tokyo", at("2026-12-31 15:30")).to_string(), "2027-01-01 00:30:00");
    }
}
