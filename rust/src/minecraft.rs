//! Minecraft from wherever a persona talks (app/platforms/minecraft/link.py): asked to come and play on a server, it can say yes,
//! and its Minecraft account goes there. It agrees by ending a reply with [MC JOIN <address>], which nobody gets to see.
use crate::{accounts::{self, real}, config::get, env::Env, ipc, paths::Paths, personas::{self, DEFAULT}, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

/// Worth the few lines about it: asked to play or to join something, or a server is named.
static ABOUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)minecraft|\bmc\b|\bserv(?:er|eur)\b|hypixel|2b2t|\bjoin\b|rejoin|hop on|come play|viens jouer|on joue|let'?s play|play with|jouer avec|\b[a-z0-9-]+\.(?:net|com|org|gg|fr|io|me|club)\b").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\[\s*MC\s+JOIN\s+([^\]\n]{1,80}?)\s*\]\s*").unwrap());
/// Servers people name without an address.
const KNOWN: [(&str, &str); 6] = [("hypixel", "mc.hypixel.net"), ("2b2t", "2b2t.org"), ("cubecraft", "play.cubecraft.net"), ("wynncraft", "play.wynncraft.com"), ("minemen", "minemen.club"), ("mineplex", "us.mineplex.com")];

/// The Minecraft accounts that speak as this persona.
fn theirs(p: &Paths, persona: &str) -> Vec<u32> {
    let (who, n) = (personas::assigned(p), accounts::all(p).iter().find(|(on, _)| on.id == "minecraft").map_or(0, |(_, n)| *n));
    (1..=n).filter(|i| who.get(&format!("minecraft_{i}")).map_or(DEFAULT, String::as_str) == persona).collect()
}

/// What a reply's instructions say about it, when this persona plays and the message is about playing somewhere.
pub fn rule(p: &Paths, cfg: &Value, env: &Env, persona: &str, said: &str) -> String {
    let on = |k: &str| get(cfg, "minecraft").and_then(|m| m.get(k)).filter(|v| !v.is_null()).is_none_or(py::truthy);
    if !ABOUT.is_match(said) || !on("enabled") || !on("join_when_asked") { return String::new() }
    let all = theirs(p, persona);
    if all.is_empty() { return String::new() }
    let everyones = get(cfg, "minecraft.auth").map(py::text_or_empty).unwrap_or_default();
    let bought = all.iter().any(|n| real(env, &format!("MINECRAFT_AUTH_{n}")).filter(|a| !a.is_empty()).unwrap_or(everyones.clone()).to_lowercase() == "microsoft");
    let mut rule = "\n\n[MINECRAFT: You also play Minecraft. If they ask you to come play on a Minecraft server and you want to go, end your reply with [MC JOIN address]: the server's \
        address as they wrote it (like play.example.net), or a big one by its name (like hypixel). Only an address or name they actually gave you; never make one up, and only when you are going.".to_string();
    if !bought { rule += " Your Minecraft account is a cracked (offline) one: Hypixel and the other big servers that need a real account will not let you in, so say no to those." }
    rule + "]"
}

/// The reply without its [MC JOIN ...], and the addresses there were.
pub fn taken(text: &str) -> (String, Vec<String>) {
    let all: Vec<String> = TAG.captures_iter(text).map(|c| {
        let named = c[1].trim().trim_matches(['"', '\'', '`', '<', '>']).to_lowercase();
        KNOWN.iter().find(|(name, _)| *name == named.replace(' ', "")).map_or(named, |(_, at)| at.to_string())
    }).collect();
    if all.is_empty() { (text.into(), all) } else { (TAG.replace_all(text, " ").trim().into(), all) }
}

/// Asks its account to go there, as the panel does: what Settings rules out is refused there.
pub fn go(p: &Paths, persona: &str, address: &str, by: &str, on: &str) -> bool {
    let Some(n) = theirs(p, persona).first().copied() else { return false };
    let target = accounts::platform("minecraft").map(|m| m.target(n)).unwrap_or_default();
    ipc::send(p, &target, "mc_join_server", json!({ "address": address, "asked_by": by, "platform": on })).is_some()
}
