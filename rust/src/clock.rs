//! What time it is. tests/contract sets it, so that a week of made-up messages is always the same week.
use std::{sync::LazyLock, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

pub fn now() -> f64 {
    static SET: LazyLock<Option<(f64, Instant)>> = LazyLock::new(|| Some((std::env::var("LLMSELFBOT_NOW").ok()?.parse().ok()?, Instant::now())));
    match *SET {
        Some((t, since)) => t + since.elapsed().as_secs_f64(),
        None => SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs_f64(),
    }
}

pub fn secs() -> u64 { now() as u64 }
