//! Who someone is: on the platforms whose runner writes down its chat list (app/utils/snappeople.py), and the card behind
//! a name (app/web/routes/people_routes.py). All of it is on this computer already; only a Discord account that runs is
//! asked, once, about someone nothing is known of.
use crate::{accounts::{Platform, of_person}, clock, config, db::{self, Db}, ipc, memory, paths::{Paths, write_whole}, personas, py, reply::{Answer, no}};
use regex_lite::{Captures, Regex};
use serde_json::{Map, Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{Duration, SystemTime, UNIX_EPOCH}};
use tokio::task::spawn_blocking;

type Kept = (SystemTime, Arc<Value>);
static KEPT: LazyLock<Mutex<HashMap<PathBuf, Kept>>> = LazyLock::new(Mutex::default);

/// A JSON file a runner writes, read again only when it did.
pub fn written(path: &Path) -> Arc<Value> {
    let Some(at) = fs::metadata(path).ok().and_then(|m| m.modified().ok()) else { return Arc::default() };
    if let Some((a, v)) = KEPT.lock().unwrap().get(path) && *a == at { return v.clone() }
    let v: Arc<Value> = Arc::new(fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
    KEPT.lock().unwrap().insert(path.into(), (at, v.clone()));
    v
}

/// Everyone on an account's chat list, by their id.
pub fn contacts(p: &Paths, on: &Platform, account: u32) -> Arc<Value> { written(&p.data.join("cache").join(on.people).join(format!("contacts_{account}.json"))) }

/// What a chat is called on its platform.
pub fn name(p: &Paths, on: &Platform, account: u32, id: &str) -> String { py::text_or_empty(&contacts(p, on, account)[id]["name"]) }

/// The file with a chat's picture: only ever one the runner named for that chat.
pub fn picture_file(p: &Paths, on: &Platform, account: u32, id: &str) -> Option<PathBuf> {
    if on.people.is_empty() || !(1..=80).contains(&id.len()) || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) { return None }
    let all = contacts(p, on, account);
    let file = all[id]["file"].as_str().filter(|f| f.strip_prefix(&format!("{account}_{id}.")).is_some_and(|e| matches!(e, "png" | "jpg" | "webp")))?;
    Some(p.data.join("cache").join(on.people).join(file)).filter(|f| f.is_file())
}

/// Where the page gets a chat's picture, or nothing. A new picture is a new address.
pub fn picture(p: &Paths, on: &Platform, account: u32, id: &str) -> String {
    let Some(at) = picture_file(p, on, account, id).and_then(|f| fs::metadata(f).ok()?.modified().ok()) else { return String::new() };
    let v = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if on.id == "snapchat" { format!("/api/chats/snap-picture/{account}/{id}?v={v}") } else { format!("/api/chats/web-picture/{}/{account}/{id}?v={v}", on.id) }
}

/// The accounts whose runner has written its chat list.
fn accounts(p: &Paths, on: &Platform) -> Vec<u32> {
    let mut all: Vec<u32> = fs::read_dir(p.data.join("cache").join(on.people)).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_prefix("contacts_")?.strip_suffix(".json")?.parse().ok()).collect();
    all.sort_unstable();
    all
}

/// The username in someone's id, on the platforms that have them. A group's has none.
pub fn handle(on: &Platform, id: &str) -> Option<String> {
    let after = |start: &str| id.strip_prefix(start).unwrap_or("").to_string();
    // A name with dots keeps them as dashes, where a dash can't be in one.
    Some(match on.id { "tiktok" => after("tt_").replace('-', "."), "instagram" => after("ig_").replace('-', "."), "minecraft" => after("mc_").replace('-', "."), "x" => after("x_"), "reddit" => after("rd_"), "whatsapp" => after("wa_"), _ => return None })
}

/// An Instagram person's id from their username: "theo.wav" is "ig_theo-wav".
pub fn on_instagram(who: &str) -> String {
    let who = who.trim().trim_start_matches('@').to_lowercase();
    format!("ig_{}", who.chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '-' }).collect::<String>())
}

/// Someone's id on iMessage, from their number, email, or what they are called on the phone. A long one is a checksum.
pub fn on_imessage(who: &str) -> String {
    let who = who.trim().to_lowercase();
    if who.is_empty() { return who }
    let number: String = who.chars().filter(|c| !c.is_whitespace() && !"().-".contains(*c)).collect();
    let digits = number.strip_prefix('+').unwrap_or(&number);
    if (3..=20).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) { return format!("im_{}{digits}", if number.len() > digits.len() { "p" } else { "" }) }
    let id = who.chars().fold("im_".to_string(), |id, c| if c.is_ascii_lowercase() || c.is_ascii_digit() { id + &c.to_string() } else { id + &format!("_{:x}_", c as u32) });
    if id.len() <= 80 { id } else { "im_h".to_string() + &Sha1::digest(&who).iter().take(12).map(|b| format!("{b:02x}")).collect::<String>() }
}

/// Keeps who somebody is where a runner would.
pub fn remember(p: &Paths, on: &Platform, account: u32, id: &str, name: &str) {
    let f = p.data.join("cache").join(on.people).join(format!("contacts_{account}.json"));
    let mut all = fs::read(&f).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut one = all[id].as_object().cloned().unwrap_or_default();
    one.extend([("name".to_string(), name.into()), ("seen".into(), clock::now().into())]);
    all[id] = one.into();
    let _ = fs::create_dir_all(p.data.join("cache").join(on.people)).and_then(|()| write_whole(&f, all.to_string()));
}

/// The number or email an iMessage id was made from: other characters are in it by their code. A long one can't be read back.
pub fn address(id: &str) -> String {
    static LONG: LazyLock<Regex> = LazyLock::new(|| Regex::new("^h[0-9a-f]{24}$").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(p?)([0-9]{3,20})$").unwrap());
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new("_([0-9a-f]{1,6})_").unwrap());
    let Some(rest) = id.strip_prefix("im_").filter(|r| !LONG.is_match(r)) else { return String::new() };
    if let Some(n) = NUMBER.captures(rest) { return format!("{}{}", if n[1].is_empty() { "" } else { "+" }, &n[2]) }
    let mut whole = true;
    let read = CODE.replace_all(rest, |c: &Captures| u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map_or_else(|| { whole = false; String::new() }, String::from)).into_owned();
    if whole { read } else { String::new() }
}

fn first(s: &str, n: usize) -> String { s.chars().take(n).collect() }

/// Someone who isn't on Discord, from the chat lists and the log, which knows people the platform no longer lists.
pub fn described(p: &Paths, d: &Db, id: &str) -> Map<String, Value> {
    let on = of_person(id);
    let (mut name, mut out) = (String::new(), Map::new());
    out.insert("avatar".into(), "".into());
    for n in accounts(p, on) {
        let all = contacts(p, on, n);
        let c = &all[id];
        if name.is_empty() { name = py::text_or_empty(&c["name"]) }
        if !py::truthy(&out["avatar"]) { out["avatar"] = picture(p, on, n, id).into() }
        // What their profile says, as it was read when they were met.
        if handle(on, id).is_none() { continue }
        if py::truthy(&c["bio"]) && !out.contains_key("bio") { out.insert("bio".into(), first(&py::text(&c["bio"]), 400).into()); }
        if !c["followers"].is_null() && !out.contains_key("followers") { out.insert("followers".into(), c["followers"].as_f64().map_or_else(|| py::text(&c["followers"]).trim().parse().unwrap_or(0), |f| f as i64).into()); }
        if py::truthy(&c["verified"]) { out.insert("verified".into(), true.into()); }
        if py::truthy(&c["posts"]) && !out.get("posts").is_some_and(py::truthy) {
            let link = |v: &Value| py::text_or_empty(v).starts_with("https://");
            out.insert("posts".into(), c["posts"].as_array().into_iter().flatten().take(3).filter(|x| x.is_object() && link(&x["url"])).map(|x| json!({
                "url": x["url"], "caption": first(&py::text_or_empty(&x["caption"]), 200), "views": first(&py::text_or_empty(&x["views"]), 12), "cover": if link(&x["cover"]) { x["cover"].clone() } else { "".into() } })).collect());
        }
    }
    let talk = d.rows(&format!("SELECT COUNT(*), MIN(ts), MAX(ts), SUM(CASE WHEN ts >= ? THEN 1 ELSE 0 END) FROM message_log{} WHERE chat_id = ? GROUP BY chat_id", on.table), (clock::now() - 7.0 * 86400.0, id),
        |r| Ok([db::value(r, 0)?, db::value(r, 1)?, db::value(r, 2)?, db::value(r, 3)?])).pop().unwrap_or([0.into(), 0.into(), 0.into(), 0.into()]);
    for (k, v) in ["messages", "first_seen", "last_seen", "messages_7d"].into_iter().zip(talk) { out.insert(k.into(), v); }
    if name.is_empty() { name = d.rows(&format!("SELECT username FROM user_stats{} WHERE chat_id = ?", on.table), [id], |r| db::text(r, 0)).pop().unwrap_or_default() }
    // Nobody's name yet: what the platform itself would show.
    if let Some(h) = handle(on, id) {
        if name.is_empty() { name = format!("@{h}") }
        out.insert("username".into(), h.into());
    } else if on.id == "imessage" && name.is_empty() {
        name = Some(address(id)).filter(|a| !a.is_empty()).unwrap_or_else(|| if id.starts_with("img_") { "a group".into() } else { id.into() });
    }
    out.insert("name".into(), name.into());
    out.insert("platform".into(), on.id.into());
    out
}

fn enabled(p: &Paths) -> bool { config::base(p).ok().and_then(|v| config::get(&v, "bot.profile_cache.enabled").map(py::truthy)).unwrap_or(true) }

pub fn settings(p: &Paths) -> Answer { Ok(json!({ "enabled": enabled(p), "cached": db::open(p).number("SELECT COUNT(*) FROM user_profiles", ()) }).into()) }

pub fn forget(p: &Paths) -> Answer { match db::forget_profiles(p) { Ok(n) => Ok(json!({ "ok": true, "removed": n }).into()), Err(e) => no(500, e.to_string()) } }

fn has(out: &Map<String, Value>, k: &str) -> bool { out.get(k).is_some_and(py::truthy) }

fn known(p: &Paths, id: &str, persona: &str) -> Map<String, Value> {
    let d = db::open(p);
    let on_discord = of_person(id).id == "discord";
    let mut out = Map::from_iter([("enabled".into(), true.into()), ("user_id".into(), id.into()), ("cached".into(), false.into())]);
    if on_discord {
        const KEPT: [&str; 5] = ["bio", "username", "display_name", "avatar", "fetched_at"];
        let row = d.rows(&format!("SELECT {} FROM user_profiles WHERE user_id = ?", KEPT.join(", ")), [id], |r| (0..KEPT.len()).map(|i| db::value(r, i)).collect::<Result<Vec<_>, _>>()).pop();
        if let Some(row) = row { out["cached"] = true.into(); out.extend(KEPT.iter().map(|k| k.to_string()).zip(row)); }
    }
    // One persona's, or with none named what any of them knows, Default's first.
    let one = !persona.is_empty() && personas::exists(p, persona);
    let (mut facts, mut tone) = (Map::new(), Value::Null);
    for who in if one { vec![persona.to_string()] } else { personas::ids(p) } {
        for (k, v) in memory::facts(&d, &who, id) { facts.entry(k).or_insert(v); }
        if !py::truthy(&tone) { tone = memory::tone(&d, &who, id) }
    }
    let called = facts.get("name").filter(|n| py::truthy(n)).cloned();
    out.insert("facts".into(), facts.into());
    out.insert("persona".into(), tone);
    if !on_discord {
        let mut more = described(p, &d, id);
        for (k, from) in [("display_name", "name"), ("avatar", "avatar")] { if !has(&out, k) { out.insert(k.into(), more[from].take()); } }
        for k in ["platform", "messages", "first_seen", "last_seen", "messages_7d"] { out.insert(k.into(), more[k].take()); }
        for k in ["username", "bio", "followers", "verified", "posts"] { if let Some(v) = more.shift_remove(k).filter(|v| *v != "") { out.insert(k.into(), v); } }
    }
    // It has written names down among what it knows since before there were cards.
    if !has(&out, "display_name") && let Some(name) = called { out.insert("display_name".into(), name); }
    out
}

/// How much they talk.
fn talk(p: &Paths, id: &str, out: &mut Map<String, Value>) {
    let d = db::open(p);
    let Some([n, first, last]) = d.rows("SELECT COUNT(*), MIN(ts), MAX(ts) FROM message_log WHERE user_id = ?", [id], |r| Ok([db::value(r, 0)?, db::value(r, 1)?, db::value(r, 2)?])).pop() else { return };
    if py::truthy(&n) { for (k, v) in [("messages", n), ("first_seen", first), ("last_seen", last)] { out.insert(k.into(), v); } }
    if !has(out, "username") && let Some(name) = d.rows("SELECT username FROM user_stats WHERE user_id = ?", [id], |r| db::text(r, 0)).pop().filter(|n| !n.is_empty()) { out.insert("username".into(), name.into()); }
    out.insert("messages_7d".into(), d.number("SELECT COUNT(*) FROM message_log WHERE user_id = ? AND ts >= ?", (id, clock::now() - 7.0 * 86400.0)).into());
}

/// Those nobody could say anything about, and when they were asked: not again at every click.
static ASKED: LazyLock<Mutex<HashMap<String, f64>>> = LazyLock::new(Mutex::default);
const AGAIN: f64 = 300.0;

/// One person's card. `running` are the Discord accounts there are to ask.
pub async fn card(p: &Paths, id: String, persona: String, running: Vec<String>) -> Answer {
    let (paths, who) = (p.clone(), id.clone());
    let known = spawn_blocking(move || enabled(&paths).then(|| known(&paths, &who, &persona))).await;
    let Ok(Some(mut out)) = known else { return Ok(json!({ "enabled": false }).into()) };
    let on_discord = of_person(&id).id == "discord";
    if on_discord && !has(&out, "avatar") && let Ok(n) = id.parse::<u64>() && ASKED.lock().unwrap().get(&id).is_none_or(|at| clock::now() - at >= AGAIN) {
        let mut found = false;
        for t in running {
            let Some(got) = ipc::ask(p, &t, "get_profile", json!({ "user_id": n }), Duration::from_secs(6)).await.filter(|v| py::truthy(&v["ok"])) else { continue };
            found = true;
            out["cached"] = true.into();
            for k in ["avatar", "username"] { if py::truthy(&got[k]) { out.insert(k.into(), got[k].clone()); } else { out.entry(k).or_insert(Value::Null); } }
            if !has(&out, "display_name") { out.insert("display_name".into(), got["display_name"].clone()); }
            break;
        }
        let mut asked = ASKED.lock().unwrap();
        if !found { asked.retain(|_, at| clock::now() - *at < AGAIN); asked.insert(id.clone(), clock::now()); }
    }
    // It is above the list already.
    if out["facts"].get("name").is_some_and(|n| Some(n) == out.get("display_name")) { out["facts"].as_object_mut().unwrap().shift_remove("name"); }
    if on_discord && id.parse::<i64>().is_ok() {
        let paths = p.clone();
        return Ok(spawn_blocking(move || { talk(&paths, &id, &mut out); Value::from(out) }).await.unwrap_or_default().into())
    }
    Ok(Value::from(out).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_id_on_imessage() {
        let long = "x".repeat(90);
        for (who, id) in [("+33 6 12 34 56 78", "im_p33612345678"), ("(555) 010-0001", "im_5550100001"), ("Theo@icloud.com", "im_theo_40_icloud_2e_com"), ("Theo Martin", "im_theo_20_martin"), ("Zoë ❤️", "im_zo_eb__20__2764__fe0f_"), (&long, "im_h5ab116c451787d23c3917d8a"), ("12", "im_12"), (" ", "")] {
            assert_eq!(on_imessage(who), id, "{who}");
            if id.len() > 6 && who != long { assert_eq!(on_imessage(&address(id)), id) }
        }
    }
    #[test]
    fn whose_an_id_is() {
        for (id, on) in [("42", "discord"), ("", "snapchat"), ("4-2", "snapchat"), ("tt_a", "tiktok"), ("ttg_1a", "tiktok"), ("igg_1", "instagram"), ("x_g_tom", "x"), ("xg_1", "x"), ("rd_g_tom", "reddit"), ("wag_1", "whatsapp"), ("mcs_a", "minecraft"), ("img_1", "imessage"), ("tgg_1", "telegram"), ("ttt_1", "snapchat")] { assert_eq!(of_person(id).id, on, "{id}") }
        let h = |id: &str| handle(of_person(id), id);
        assert_eq!([h("tt_theo-wav"), h("rd_theo-wav"), h("igg_9"), h("x_g_tom"), h("tg_1"), h("made-up")], [Some("theo.wav".into()), Some("theo-wav".into()), Some("".into()), Some("g_tom".into()), None, None]);
        assert_eq!([address("im_p33612345678"), address("im_12345"), address("im_made_2e_up_40_a_2e_b"), address("im_h0123456789abcdef01234567"), address("img_1"), address("im_a_d800_")], ["+33612345678", "12345", "made.up@a.b", "", "", ""]);
    }
}
