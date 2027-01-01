//! What time it is. tests/contract sets it, so that a week of made-up messages is always the same week.
use chrono::{DateTime, FixedOffset, Local, NaiveDateTime, Offset, TimeZone, Utc};
use std::{cell::RefCell, collections::HashMap, sync::LazyLock, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

fn real() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs_f64() }

pub fn now() -> f64 {
    // That it is now, or that it was then: whoever else is in the test goes by the same clock.
    static SET: LazyLock<Option<(f64, Instant)>> = LazyLock::new(|| {
        let of = |k: &str| std::env::var(k).ok()?.parse::<f64>().ok();
        Some((of("LLMSELFBOT_NOW")? + of("LLMSELFBOT_SINCE").map_or(0.0, |s| real() - s), Instant::now()))
    });
    match *SET { Some((t, since)) => t + since.elapsed().as_secs_f64(), None => real() }
}

pub fn secs() -> u64 { now() as u64 }

/// How much of a wait is waited for: the tests have less time.
pub fn waits() -> f64 { std::env::var("LLMSELFBOT_WAITS").ok().and_then(|n| n.parse().ok()).unwrap_or(1.0) }

/// How far ahead of UTC this computer's clock is at a moment, asked of the system. The tests say it on Windows, which has only
/// the zone it is set to.
fn asked(at: i64) -> Option<i32> {
    static SET: LazyLock<Option<i32>> = LazyLock::new(|| std::env::var("LLMSELFBOT_AHEAD").ok()?.parse().ok());
    SET.or_else(|| Some(Local.timestamp_opt(at, 0).single()?.offset().fix().local_minus_utc()))
}

/// The same for a whole UTC day, or None on one where the clocks change. Kept for a minute: Windows reads its rules from the
/// registry each time it is asked, and a long chat asks for every message in it.
fn ahead(day: i64) -> Option<i32> {
    type Days = (Option<Instant>, HashMap<i64, Option<i32>>);
    thread_local!(static DAYS: RefCell<Days> = RefCell::default());
    DAYS.with_borrow_mut(|(since, days)| {
        if since.is_none_or(|s| s.elapsed().as_secs() >= 60) { days.clear(); *since = Some(Instant::now()) }
        *days.entry(day).or_insert_with(|| asked(day * 86400).filter(|a| asked(day * 86400 + 86399) == Some(*a)))
    })
}

/// A moment as this computer's clock shows it.
pub fn local(at: i64) -> DateTime<FixedOffset> {
    let ahead = ahead(at.div_euclid(86400)).or_else(|| asked(at)).unwrap_or(0);
    DateTime::from_timestamp(at, 0).unwrap_or_default().with_timezone(&FixedOffset::east_opt(ahead).unwrap_or(Utc.fix()))
}

/// When this computer's clock shows that, in seconds since 1970. None for a time the clocks skip in spring, and of the two it
/// can be in autumn the first.
pub fn from_local(t: NaiveDateTime) -> Option<i64> {
    let at = t.and_utc().timestamp();
    let day = at.div_euclid(86400);
    if let Some(a) = ahead(day) && ahead(day - 1) == Some(a) && ahead(day + 1) == Some(a) { return Some(at - i64::from(a)) }
    let t = Local.from_local_datetime(&t);
    Some(t.earliest()?.timestamp().min(t.latest()?.timestamp()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn as_the_system_says() {
        // Every seven hours and a bit over three years, whatever zone this computer is in.
        for i in 0..3700 {
            let at = 1_700_000_000 + i * 25_321;
            assert_eq!(local(at).naive_local(), Local.timestamp_opt(at, 0).unwrap().naive_local());
            let shown = local(at).naive_local();
            assert_eq!(from_local(shown), Local.from_local_datetime(&shown).earliest().map(|t| t.timestamp()));
        }
    }
}
