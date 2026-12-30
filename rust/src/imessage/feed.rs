//! What the Mac says as it happens. BlueBubbles speaks socket.io 4 on the same port, over a WebSocket: "0{…}" as it opens, "2" to
//! ask whether somebody is there, which "3" answers, "1" as it closes. In it "40" is a yes, "41" and "44" a no, and
//! "42[name, data]" is something that happened.
use super::{Mac, headers, why};
use crate::http;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;
use tokio::{sync::mpsc::UnboundedSender, time::{Instant, sleep, sleep_until, timeout_at}};
use tokio_tungstenite::tungstenite::Message;

pub enum Said { Live, Lost(String), Refused(String), Happened(String, Value) }

/// How long until it is tried again, in seconds, each time it didn't work.
const AGAIN: [f64; 6] = [1.0, 2.0, 5.0, 10.0, 20.0, 30.0];
/// BlueBubbles takes everybody in and lets go of a wrong password right after: only then is it known to have been taken.
const HOLDS: f64 = 1.5;

/// For as long as the account runs. `pace`: the waits in a test are shorter.
pub async fn listen(mac: &Mac, to: UnboundedSender<Said>, pace: f64) {
    let mut tries = 0;
    loop {
        let (was, why) = once(mac, &to, pace).await;
        if was { tries = 0; let _ = to.send(Said::Lost(why)); }
        sleep(Duration::from_secs_f64(AGAIN[tries.min(AGAIN.len() - 1)] * pace)).await;
        tries += 1;
    }
}

/// One connection, to its end: whether it was one, and why it ended.
async fn once(mac: &Mac, to: &UnboundedSender<Said>, pace: f64) -> (bool, String) {
    let mut ws = match http::socket(&mac.place("socket.io/", &[("EIO", "4"), ("transport", "websocket")]), &headers(), Duration::from_secs(30)).await { Ok(ws) => ws, Err(t) => return (false, why(t)) };
    // Without a word for so long it is dead, even if nothing said so.
    let mut quiet = Duration::from_secs(240);
    let mut dead = Instant::now() + quiet;
    let (mut live, mut holds) = (false, None::<Instant>);
    loop {
        let next = tokio::select! {
            next = timeout_at(dead, ws.next()) => next,
            _ = sleep_until(holds.unwrap_or(dead)), if holds.is_some() => { holds = None; live = true; let _ = to.send(Said::Live); continue }
        };
        let words = match next {
            Err(_) => return (live, "it went quiet".into()),
            Ok(None) => return (live, "closed".into()),
            Ok(Some(Err(e))) => return (live, e.to_string()),
            Ok(Some(Ok(Message::Close(how)))) => return (live, how.map_or("closed".into(), |h| format!("closed ({})", u16::from(h.code)))),
            Ok(Some(Ok(Message::Text(words)))) => words,
            Ok(Some(Ok(_))) => continue,
        };
        let says = |s: &'static str| Message::Text(s.into());
        match (words.as_bytes().first(), words.as_bytes().get(1)) {
            (Some(b'0'), _) => {
                let how: Value = serde_json::from_str(&words[1..]).unwrap_or_default();
                let ms = |k: &str, or| how[k].as_u64().filter(|n| *n > 0).unwrap_or(or);
                quiet = Duration::from_millis(ms("pingInterval", 60_000) + ms("pingTimeout", 120_000) + 5_000);
                if ws.send(says("40")).await.is_err() { return (live, "closed".into()) }
            }
            (Some(b'2'), _) => if ws.send(says("3")).await.is_err() { return (live, "closed".into()) },
            (Some(b'1'), _) => { let _ = ws.close(None).await; return (live, "closed".into()) }
            (Some(b'4'), Some(b'0')) => holds = Some(Instant::now() + Duration::from_secs_f64(HOLDS * pace)),
            // Once it has held, it is let go of because the server goes or starts again.
            (Some(b'4'), Some(no @ (b'1' | b'4'))) => {
                if !live { let _ = to.send(Said::Refused(if *no == b'4' { words[2..].into() } else { "the server let go of the live feed at once".into() })); }
                let _ = ws.close(None).await;
                return (live, "closed".into())
            }
            (Some(b'4'), Some(b'2')) => {
                let Ok(Value::Array(mut all)) = serde_json::from_str(words[2..].trim_start_matches(|c: char| c.is_ascii_digit())) else { continue };
                let Some(name) = all.first().and_then(Value::as_str).map(String::from) else { continue };
                if holds.take().is_some() { live = true; let _ = to.send(Said::Live); }
                let _ = to.send(Said::Happened(name, all.get_mut(1).map(Value::take).unwrap_or_default()));
            }
            _ => continue,
        }
        dead = Instant::now() + quiet;
    }
}
