//! Careful mode (bot.conservative), for a new account or one that must not be lost: fewer replies, longer waits, and nothing in
//! public, until a day of its own. And what the Health page says of how much the accounts do.
use crate::{apptools::TOOLS, config::{self, get}, dice::Dice, hours, py};
use chrono::{Local, NaiveDate};
use serde_json::{Value, json};

pub struct Careful { pub on: bool, replies: f64, waits: f64, until: Option<NaiveDate> }

impl Careful {
    pub fn of(cfg: &Value) -> Self {
        let set = get(cfg, "bot.conservative").unwrap_or(&Value::Null);
        let until = NaiveDate::parse_from_str(py::text_or_empty(&set["until"]).trim(), "%Y-%m-%d").ok();
        let n = |key: &str, or| if set[key].is_null() { Some(or) } else { py::float(&set[key]) };
        // One that is no number, and neither counts.
        let (replies, waits) = n("reply_scale", 0.4).zip(n("wait_scale", 1.5)).map_or((0.4, 1.5), |(r, w)| (r.clamp(0.05, 1.0), w.clamp(1.0, 4.0)));
        let on = py::truthy(&set["enabled"]) && until.and_then(|d| d.and_hms_opt(0, 0, 0)).is_none_or(|d| Local::now().naive_local() <= d);
        Careful { on, replies, waits, until: until.filter(|_| on) }
    }
    /// So many an hour, as many as that is now.
    pub fn rate(&self, n: i64) -> i64 { if self.on { ((n as f64 * self.replies) as i64).max(1) } else { n } }
    /// A wait in milliseconds, longer now.
    pub fn longer(&self, ms: i64) -> i64 { if self.on { ((ms as f64 * self.waits) as i64).max(1000) } else { ms } }
    /// The same, and never the same twice.
    pub fn pace(&self, ms: i64, dice: &mut Dice) -> i64 { varied(self.longer(ms), dice) }

    /// The same in a line, while it is on.
    pub fn told(&self) -> Option<String> { self.on.then(|| format!("Careful mode: {}% of the usual replies, waits {}\u{d7} longer.", (self.replies * 100.0).round_ties_even(), short(self.waits))) }

    /// How the Health page puts it: what is on, whether that is the careful thing to do, and where to change it.
    pub fn report(&self, cfg: &Value) -> Vec<Value> {
        const WINDOWS: [(&str, &str); 5] = [("snapchat", "Snapchat"), ("tiktok", "TikTok"), ("instagram", "Instagram"), ("x", "X"), ("reddit", "Reddit")];
        let row = |on: &str, name: &str, ok: bool, detail: String, at: Vec<String>, why: &str| json!({ "platform": on, "name": name, "ok": ok, "detail": detail, "where": at, "why": why });
        let shown = config::on(cfg);
        let sites: Vec<(&str, &str)> = WINDOWS.into_iter().filter(|(id, _)| shown.contains(id)).collect();
        let mut out = vec![];
        if self.on {
            let until = self.until.map_or("until you switch it off".into(), |d| format!("until {}", d.format("%b %-d, %Y")));
            out.push(row("all", "Careful mode", true, format!("on {until}: {}% of the usual replies, waits {}\u{d7} longer", (self.replies * 100.0).round_ties_even(), short(self.waits)), vec!["ai/careful".into()], "Slower, quieter, and nothing public."));
        }
        let hidden: Vec<_> = sites.iter().filter(|(id, _)| cfg[id]["headless"] == true).collect();
        out.push(row("all", "Hidden browser windows", hidden.is_empty(), if hidden.is_empty() { "off everywhere".into() } else { format!("on for {}", hidden.iter().map(|h| h.1).collect::<Vec<_>>().join(", ")) },
            hidden.iter().map(|h| format!("{}/browser", h.0)).collect(), "Sites spot a browser with no window more easily."));
        const DOES: [&str; 7] = ["like_sent", "comment_sent", "like_theirs", "comment_theirs", "upvote_sent", "repost_sent", "follow_back"];
        let public: Vec<String> = if self.on { vec![] } else {
            sites.iter().flat_map(|&(id, _)| TOOLS["public_parts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(move |part| { let b = &cfg[id][*part]; py::truthy(&b["enabled"]) || DOES.iter().any(|k| b[k] == true) }).map(move |part| format!("{id}/{part}"))).collect()
        };
        out.push(row("all", "Public actions", public.is_empty(), match public.len() { 0 => "all off".into(), 1 => "1 is on".into(), n => format!("{n} are on") }, public, "What it does in public by itself. Platforms watch these the most."));
        let calls = &cfg["bot"]["calls"];
        let voice = py::truthy(&calls["enabled"]) && py::truthy(&calls["vc"]);
        out.push(row("discord", "Voice channels", !voice || self.on, if !voice { "off" } else if self.on { "off (careful mode)" } else { "on - the most visible thing it does" }.into(), vec!["calls/voice".into()], ""));
        out
    }
}

/// `f"{x:g}"`, for what fits in it.
fn short(x: f64) -> String { py::rounded(x, 5).to_string() }

/// A time in milliseconds, up to an eighth more or less: several accounts must not all look at the same moment.
pub fn varied(ms: i64, dice: &mut Dice) -> i64 { ((ms as f64 * (1.0 + dice.between(-0.12, 0.12))) as i64).max(500) }

/// Whether it is asleep right now, and for how long (bot.night_invisible).
pub fn asleep(cfg: &Value, at: i64) -> Option<(bool, i64)> { hours::night(get(cfg, "bot.night_invisible")?, at) }
