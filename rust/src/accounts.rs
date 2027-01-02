//! The accounts there are: every platform's are numbered in .env, up to the first number that has none (app/core/ipc.py).
use crate::{env::{self, Env}, keys, paths::Paths};

/// `key` names one of its accounts in .env, `target` starts the names of its command files, `table` is what a chat's
/// messages are kept under, `log` what its accounts are counted from in the chat log, and `tone` is its own colour, for a card
/// with no picture.
pub struct Platform { pub id: &'static str, pub name: &'static str, pub tone: &'static str, pub target: &'static str, key: &'static str, pub table: &'static str, pub people: &'static str, pub log: i64 }

const fn p([id, name, tone, target]: [&'static str; 4], key: &'static str, [table, people]: [&'static str; 2], log: i64) -> Platform { Platform { id, name, tone, target, key, table, people, log } }

/// In the order they are shown (app/platforms/registry.py; tests/test_front.py compares them).
pub const PLATFORMS: [Platform; 10] = [
    p(["discord", "Discord", "#5865f2", ""], "DISCORD_TOKEN", ["", ""], 0),
    p(["snapchat", "Snapchat", "#fffc00", "snap"], "SNAP_USERNAME", ["_snap", "snap_people"], 1000),
    p(["tiktok", "TikTok", "#fe2c55", "tiktok"], "TIKTOK_USERNAME", ["_tiktok", "tiktok_people"], 2000),
    p(["instagram", "Instagram", "#e1306c", "insta"], "INSTAGRAM_USERNAME", ["_instagram", "instagram_people"], 3000),
    p(["x", "X", "#e7e9ea", "x"], "X_USERNAME", ["_x", "x_people"], 7000),
    p(["reddit", "Reddit", "#ff4500", "reddit"], "REDDIT_USERNAME", ["_reddit", "reddit_people"], 8000),
    p(["whatsapp", "WhatsApp", "#25d366", "wa"], "WHATSAPP_NUMBER", ["_whatsapp", "whatsapp_people"], 9000),
    p(["minecraft", "Minecraft", "#5b8731", "mc"], "MINECRAFT_USERNAME", ["_minecraft", "minecraft_people"], 4000),
    p(["imessage", "iMessage", "#0a84ff", "imsg"], "IMESSAGE_SERVER", ["_imessage", "imessage_people"], 5000),
    p(["telegram", "Telegram", "#2aabee", "tg"], "TELEGRAM_SESSION", ["_telegram", "telegram_people"], 6000),
];

impl Platform {
    /// What its command files call an account: "2", "snap", "snap2".
    pub fn target(&self, n: u32) -> String { if n == 1 && !self.target.is_empty() { self.target.into() } else { format!("{}{n}", self.target) } }

    /// What the files about who an account is begin with. Discord was there before the others.
    pub fn stem(&self) -> String { match self.id { "discord" => "identity".into(), "snapchat" => "identity_snap".into(), id => format!("identity_{id}") } }
}

/// Which platform a person's id is of. Discord's are numbers alone, and a group's begin a little differently from a person's.
pub fn of_person(id: &str) -> &'static Platform {
    let on = match id.split_once('_').map_or("", |(start, _)| start) {
        _ if !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()) => "discord",
        "tt" | "ttg" => "tiktok", "ig" | "igg" => "instagram", "x" | "xg" => "x", "rd" | "rdg" => "reddit", "wa" | "wag" => "whatsapp",
        "mc" | "mcs" => "minecraft", "im" | "img" => "imessage", "tg" | "tgg" => "telegram", _ => "snapchat",
    };
    platform(on).unwrap()
}

/// "tiktok_12" is TikTok's twelfth.
pub fn account(id: &str) -> Option<(&'static Platform, u32)> {
    let (p, n) = id.split_once('_')?;
    if n.len() > 3 || n.starts_with('0') || !n.bytes().all(|c| c.is_ascii_digit()) { return None }
    Some((platform(p)?, n.parse().ok()?))
}

pub fn platform(id: &str) -> Option<&'static Platform> { PLATFORMS.iter().find(|p| p.id == id) }

fn count(real: impl Fn(&str) -> bool, p: &Platform) -> u32 {
    let n = (1..).take_while(|i| real(&format!("{}_{i}", p.key))).count() as u32;
    // The first two had a name without a number before they had numbers.
    match p.id {
        "discord" if n == 0 => real(p.key) as u32,
        "snapchat" if n == 0 && real(p.key) => 1 + (2..).take_while(|i| real(&format!("{}_{i}", p.key))).count() as u32,
        _ => n,
    }
}

fn counts(v: &Env) -> Vec<(&'static Platform, u32)> {
    PLATFORMS.iter().map(|p| (p, count(|k| real(v, k).is_some(), p))).collect()
}

/// A value of .env. What the shipped file has where a real one goes is none. One set outside of the file counts as well.
pub fn real(v: &Env, k: &str) -> Option<String> {
    v.get(k).cloned().or_else(|| std::env::var(k).ok()).filter(|v| !keys::example(v)).map(|v| v.trim().to_string())
}

/// How many accounts each platform has.
pub fn all(p: &Paths) -> Vec<(&'static Platform, u32)> { counts(&env::read(p)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_an_account_is_called() {
        let t = |id| account(id).map(|(p, n)| p.target(n)).unwrap_or_default();
        assert_eq!([t("discord_1"), t("discord_2"), t("snapchat_1"), t("tiktok_12"), t("x_1")], ["1", "2", "snap", "tiktok12", "x"]);
        for no in ["discord", "discord_0", "discord_01", "discord_1000", "discord_+1", "slots_1", "x_", "telegram", ""] { assert!(account(no).is_none(), "{no}") }
    }
    #[test]
    fn numbered_up_to_the_first_gap() {
        let v: Env = [("DISCORD_TOKEN", "a"), ("SNAP_USERNAME", "s"), ("SNAP_USERNAME_2", "t"), ("SNAP_USERNAME_4", "u"), ("TIKTOK_USERNAME", "no number, no account"),
            ("X_USERNAME_1", "x"), ("X_USERNAME_2", "your_x_name_here"), ("X_USERNAME_3", "z"), ("REDDIT_USERNAME_2", "r")].map(|(k, v)| (k.to_string(), v.to_string())).into_iter().collect();
        let n: Vec<_> = counts(&v).into_iter().map(|(p, n)| (p.id, n)).filter(|(_, n)| *n > 0).collect();
        assert_eq!(n, [("discord", 1), ("snapchat", 2), ("x", 1)]);
    }
}
