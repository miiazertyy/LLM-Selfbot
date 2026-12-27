//! The accounts there are: every platform's are numbered in .env, up to the first number that has none (app/core/ipc.py).
use crate::{env::{self, Env}, keys, paths::Paths};

/// Its name, what names one of its accounts in .env, and what a chat's messages are kept under.
pub struct Platform { pub id: &'static str, name: &'static str, pub table: &'static str, pub people: &'static str }

const fn p(id: &'static str, name: &'static str, table: &'static str, people: &'static str) -> Platform { Platform { id, name, table, people } }

/// In the order they are shown (app/platforms/registry.py).
pub const PLATFORMS: [Platform; 10] = [
    p("discord", "DISCORD_TOKEN", "", ""),
    p("snapchat", "SNAP_USERNAME", "_snap", "snap_people"),
    p("tiktok", "TIKTOK_USERNAME", "_tiktok", "tiktok_people"),
    p("instagram", "INSTAGRAM_USERNAME", "_instagram", "instagram_people"),
    p("x", "X_USERNAME", "_x", "x_people"),
    p("reddit", "REDDIT_USERNAME", "_reddit", "reddit_people"),
    p("whatsapp", "WHATSAPP_NUMBER", "_whatsapp", "whatsapp_people"),
    p("minecraft", "MINECRAFT_USERNAME", "_minecraft", "minecraft_people"),
    p("imessage", "IMESSAGE_SERVER", "_imessage", "imessage_people"),
    p("telegram", "TELEGRAM_SESSION", "_telegram", "telegram_people"),
];

pub fn platform(id: &str) -> Option<&'static Platform> { PLATFORMS.iter().find(|p| p.id == id) }

fn count(real: impl Fn(&str) -> bool, p: &Platform) -> u32 {
    let n = (1..).take_while(|i| real(&format!("{}_{i}", p.name))).count() as u32;
    // The first two had a name without a number before they had numbers.
    match p.id {
        "discord" if n == 0 => real(p.name) as u32,
        "snapchat" if n == 0 && real(p.name) => 1 + (2..).take_while(|i| real(&format!("{}_{i}", p.name))).count() as u32,
        _ => n,
    }
}

fn counts(v: &Env) -> Vec<(&'static Platform, u32)> {
    // What the shipped .env has where a real one goes is no account. One set outside of the file counts as well.
    let real = |k: &str| match v.get(k) { Some(v) => !keys::example(v), None => std::env::var(k).is_ok_and(|v| !keys::example(&v)) };
    PLATFORMS.iter().map(|p| (p, count(real, p))).collect()
}

/// How many accounts each platform has.
pub fn all(p: &Paths) -> Vec<(&'static Platform, u32)> { counts(&env::read(p)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbered_up_to_the_first_gap() {
        let v: Env = [("DISCORD_TOKEN", "a"), ("SNAP_USERNAME", "s"), ("SNAP_USERNAME_2", "t"), ("SNAP_USERNAME_4", "u"), ("TIKTOK_USERNAME", "no number, no account"),
            ("X_USERNAME_1", "x"), ("X_USERNAME_2", "your_x_name_here"), ("X_USERNAME_3", "z"), ("REDDIT_USERNAME_2", "r")].map(|(k, v)| (k.to_string(), v.to_string())).into_iter().collect();
        let n: Vec<_> = counts(&v).into_iter().map(|(p, n)| (p.id, n)).filter(|(_, n)| *n > 0).collect();
        assert_eq!(n, [("discord", 1), ("snapchat", 2), ("x", 1)]);
    }
}
