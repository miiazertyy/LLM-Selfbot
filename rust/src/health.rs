//! Remembering when a provider says no (app/utils/apihealth.py). A limit is the likeliest reason for the bot to go quiet, so
//! each refusal is said in words, in the log and on the Health page. In memory only: one from yesterday means nothing today.
use crate::{ai::Fail, clock, logs::Logs};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::{LazyLock, Mutex}};

const KEEP: usize = 40;
static LIMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([A-Z]{3,6})\).{0,40}?Limit\s+([\d,]*\d).{0,20}?Requested\s+([\d,]*\d)").unwrap());

struct Event { kind: &'static str, model: String, message: String, raw: String, at: f64 }
static EVENTS: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

fn words(kind: &str, by: &str, fail: &Fail) -> String {
    let text = fail.to_string().split_whitespace().collect::<Vec<_>>().join(" ");
    let low = text.to_lowercase();
    if kind == "rate_limit" {
        if let Some(m) = LIMIT.captures(&text) {
            let what = match &m[1] { "OTPM" => "output tokens per minute", "ITPM" => "input tokens per minute", "TPM" => "tokens per minute", "RPM" => "requests per minute", "TPD" => "tokens per day", "RPD" => "requests per day", x => x };
            return format!("{by} allows {} {what} on this plan and the request needed {}.", &m[2], &m[3]);
        }
        if low.contains("quota") || low.contains("credit") { return format!("The {by} account is out of quota.") }
    }
    if matches!(fail, Fail::Refused { status: 401, .. }) { return format!("{by} rejected the API key.") }
    text.chars().take(240).collect()
}

pub fn record(logs: &Logs, kind: &'static str, by: &str, fail: &Fail, model: &str) {
    let message = words(kind, by, fail);
    let (limited, now) = (kind == "rate_limit", clock::now());
    let mut all = EVENTS.lock().unwrap_or_else(|e| e.into_inner());
    // One that keeps on failing the same way is said once a minute.
    if !all.iter().any(|e| e.at > now - 60.0 && e.message == message && e.model == model) { logs.add("ai", &format!("{}: {message} [{model}]", if limited { "Rate limited" } else { "AI error" }), Some(if limited { "warn" } else { "error" })) }
    if all.len() == KEEP { all.pop_front(); }
    all.push_back(Event { kind, model: model.into(), message, raw: fail.to_string().chars().take(600).collect(), at: now });
}

/// The ones new enough to still be true, oldest first.
pub fn recent(within: f64) -> Vec<Value> {
    let since = clock::now() - within;
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|e| e.at >= since).map(|e| json!({ "kind": e.kind, "model": e.model, "message": e.message, "raw": e.raw, "ts": e.at })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn in_words() {
        let no = |status, said: &str| Fail::Refused { by: "Groq · m".into(), status, said: said.into(), raw: String::new(), wait: None };
        assert_eq!(words("rate_limit", "Groq", &no(429, "Rate limit reached on output tokens per minute (OTPM): Limit 1,000, Used 3, Requested 1751.")), "Groq allows 1,000 output tokens per minute on this plan and the request needed 1751.");
        assert_eq!(words("error", "OpenAI", &no(401, "x")), "OpenAI rejected the API key.");
        assert_eq!(words("error", "OpenAI", &no(500, "a\n b")), "Groq · m answered 500: a b");
    }
}
