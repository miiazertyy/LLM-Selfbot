//! Community profiles (app/utils/community.py and app/web/routes/community_routes.py): browsing them, looking inside, adding them,
//! and sharing your own.
//!
//! Everything lives on GitHub, in the app's own repo, with no server of ours. Its site lists every live profile with its stats;
//! adding one downloads its file from the community's release, which is what GitHub counts as a download. Sharing opens a request
//! in the repo with the signed-in person's token, and the repo's workflow checks it with the same rules as here and publishes it,
//! or says why not. Pictures and videos travel in the person's own private gist.
mod github;
pub mod rules;

use crate::{VERSION, cast, clock, config, convert, env, gallery::{away, ending, is_video, lock}, http::Method, logs::Logs, paths::{Paths, write_whole}, personas, pictures, py, reply::{Answer, Done, No, no}, settings_io, system, videos, workers::Workers};
use axum::{body::Body, http::header, response::{IntoResponse, Response}};
use github::{ANSWER, GitHub, Oops, WAIT};
use serde_json::{Map, Value, json};
use std::{collections::HashSet, fs, path::PathBuf, sync::{Arc, Mutex}, time::Duration};
use tokio::{sync::Mutex as Turn, time::sleep};

/// The community as the app ships it. The environment can point a copy that is worked on elsewhere; the settings can't, so a
/// settings file from somebody can never send anyone to another catalog.
const REPO: &str = "miiazertyy/LLM-Selfbot";
const SITE: &str = "https://miiazertyy.github.io/LLM-Selfbot";
/// The app's name at GitHub. Public by design: signing in with a code needs no secret.
const APP: &str = "Iv23lixnkoFP4wTqwn27";

/// The files of the site, and for how long each is good, in seconds.
#[derive(Clone, Copy)]
enum File { Index, Meta, Stats }
impl File {
    fn name(self) -> &'static str { match self { File::Index => "index.json", File::Meta => "meta.json", File::Stats => "stats.json" } }
    fn good(self) -> f64 { match self { File::Index => 600.0, File::Meta => 3600.0, File::Stats => 900.0 } }
}
/// When it was fetched, and what was in it.
type Kept = Option<(f64, Arc<Value>)>;

pub struct Community { p: Paths, logs: Arc<Logs>, pub hub: Arc<GitHub>, repo: String, site: String, app: String, kept: [Turn<Kept>; 3], /** One is added or updated at a time. */ adding: Turn<()>, /** What was sent is read, changed and written in one step. */ book: Mutex<()> }

impl From<Oops> for No { fn from(e: Oops) -> No { bad(e.why) } }
fn bad(why: impl Into<String>) -> No { No(axum::http::StatusCode::BAD_GATEWAY, Value::String(why.into())) }
fn broke(e: impl ToString) -> No { No(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()) }

fn whole(v: &Value) -> i64 { py::int(v).unwrap_or(0) }
/// Which version it is: the first when it doesn't say.
fn version(v: &Value) -> i64 { Some(whole(v)).filter(|n| *n != 0).unwrap_or(1) }
fn list(v: &Value) -> &[Value] { v.as_array().map_or(&[], |a| a) }
fn or_empty(v: &Value) -> Value { if py::truthy(v) { v.clone() } else { json!([]) } }
fn sha_text(text: &str) -> String { rules::sha256(rules::plain(text).as_bytes()) }

/// Its short name and a persona's id, as an address or a page gives them.
pub fn known(slug: &str) -> Result<String, No> { if rules::slug(slug) { Ok(slug.into()) } else { no(404, "No such profile.") } }
pub fn mine_is(p: &Paths, id: &str) -> Result<(), No> { if personas::exists(p, id) { Ok(()) } else { no(404, "There's no such profile.") } }

/// Everyone's settings, or a persona's, each by its whole name.
fn effective(p: &Paths, id: &str) -> Map<String, Value> {
    let all = config::scoped(p, id).map(|(_, v)| v).unwrap_or_default();
    settings_io::flatten(&all).into_iter().map(|(k, v)| (k, v.clone())).collect()
}
fn own(p: &Paths, id: &str) -> Map<String, Value> { personas::overrides(p, id) }
fn sha_settings(p: &Paths, id: &str) -> String { rules::sha256(rules::json_kept(&Value::Object(own(p, id).into_iter().filter(|(k, _)| rules::allowed(k)).collect())).as_bytes()) }
fn sha_face(p: &Paths, id: &str) -> String { fs::read(personas::avatar(p, id)).map_or(String::new(), |b| rules::sha256(&b)) }

/// Its settings as a persona's own: what differs from everyone's, and the name it answers to.
fn as_own(p: &Paths, name: &str, settings: &Map<String, Value>) -> Map<String, Value> {
    let base = effective(p, "");
    let mut out = Map::from_iter([("bot.trigger".to_string(), Value::from(name))]);
    out.extend(settings.clone());
    out.retain(|k, v| base.get(k).unwrap_or(&Value::Null) != v);
    out
}

/// Every profile that was added from the community, or your own that are live, by short name: which persona, and which version.
fn noted(p: &Paths, kind: &str) -> Map<String, Value> {
    personas::ids(p).into_iter().filter_map(|id| {
        let note = personas::extra(p, &id, kind)?;
        let slug = py::text_or_empty(&note["slug"]);
        rules::slug(&slug).then(|| (slug, json!({ "pid": id, "version": whole(&note["version"]) })))
    }).collect()
}

/// A profile's file, taken apart and checked.
struct Got { name: String, color: String, author: String, text: String, settings: Map<String, Value>, face: Option<Vec<u8>>, media: Vec<(String, Vec<u8>)>, version: i64 }

fn checked(slug: &str, version: i64, data: Vec<u8>) -> Result<Got, No> {
    let damaged = |why: String| bad(format!("The profile's file is damaged: {why}"));
    let mut files = rules::read_zip(&data).map_err(damaged)?;
    drop(data);
    let mut take = |name: &str| files.remove(name);
    let read = |b: Vec<u8>| serde_json::from_slice::<Value>(&b).map_err(|e| damaged(e.to_string()));
    let manifest = read(take("profile.json").unwrap_or_default())?;
    let text = String::from_utf8(take("persona.txt").unwrap_or_default()).map_err(|e| damaged(e.to_string()))?;
    let settings = read(take("settings.json").unwrap_or(b"{}".into()))?;
    let (meta, mut wrong) = rules::check_meta(&manifest, &[]);
    let (text, more) = rules::check_text(&text);
    wrong.extend(more);
    // A setting this version doesn't take is left behind, as the page that shows what is inside says. A bad value of one it
    // does take is not.
    let (settings, more) = rules::check_settings(&settings.as_object().into_iter().flatten().filter(|(k, _)| rules::allowed(k)).map(|(k, v)| (k.clone(), v.clone())).collect());
    wrong.extend(more);
    if meta["slug"] != slug { wrong.push("It isn't the profile that was asked for.".into()) }
    let face = take("avatar.jpg").filter(|b| !b.is_empty()).and_then(|b| rules::check_face(&b).map_err(|why| wrong.push(why)).ok());
    let listed = list(&manifest["media"]);
    let mut media = Vec::new();
    for (name, mut data) in files {
        let Some(short) = name.strip_prefix("media/") else { continue };
        if !listed.iter().rev().find(|m| m["name"] == short).is_some_and(|m| m["sha256"] == rules::sha256(&data)) { wrong.push(format!("{short} isn't what the profile lists.")); continue }
        if ending(short) == "jpg" {
            let Ok(clean) = rules::remade(&data, rules::PICTURE_SIDE, false, None) else { wrong.push(format!("{short} isn't a picture.")); continue };
            data = clean;
        }
        media.push((short.to_string(), data));
    }
    if let Some(why) = wrong.first() { return no(422, format!("It didn't pass the checks: {why}")) }
    let s = |k: &str| py::text_or_empty(&meta[k]);
    Ok(Got { name: s("name"), color: s("color"), author: s("author"), text, settings, face, media, version })
}

/// Its face, unless `keep`, and its pictures and videos in the place of those it had from an older version.
fn put(p: &Paths, id: &str, got: &Got, keep: bool) -> Result<(), No> {
    if let Some(f) = got.face.as_ref().filter(|_| !keep) { write_whole(&personas::avatar(p, id), convert::read(p, f, 256).and_then(pictures::face).map_err(broke)?).map_err(broke)? }
    let folder = personas::pictures(p, id);
    for f in fs::read_dir(&folder).into_iter().flatten().flatten() { if f.file_name().to_string_lossy().starts_with("community-") { let _ = fs::remove_file(f.path()); } }
    for (name, data) in &got.media { if let Some((n, ending)) = rules::media(name) { write_whole(&folder.join(format!("community-{n}.{ending}")), data).map_err(broke)? } }
    Ok(())
}

/// What it was when it came, to tell later whether it was changed here.
fn stamp(p: &Paths, id: &str, got: &Got) -> [(&'static str, Value); 4] {
    [("version", got.version.into()), ("text_sha", sha_text(&got.text).into()), ("settings_sha", sha_settings(p, id).into()), ("avatar_sha", sha_face(p, id).into())]
}

/// The pictures and videos a profile has, for the page to pick from.
fn media_of(p: &Paths, id: &str) -> Vec<Value> {
    let mut all = personas::picture_files(p, id);
    all.sort();
    all.iter().filter_map(|f| { let name = f.file_name()?.to_str()?; Some(json!({ "name": name, "video": is_video(name), "bytes": f.metadata().ok()?.len() })) }).collect()
}
/// The ones that were picked, from this profile's own folder only.
fn picked(p: &Paths, id: &str, form: &Value) -> Vec<Value> {
    let (all, mut seen) = (media_of(p, id), HashSet::new());
    list(&form["media"]).iter().map(py::text).filter(|n| seen.insert(n.clone())).filter_map(|n| all.iter().find(|m| m["name"] == *n).cloned()).collect()
}
/// The settings that were ticked, at this profile's values. Only what may be shared ever leaves.
fn ticked(p: &Paths, id: &str, form: &Value) -> Map<String, Value> {
    let (all, own) = (effective(p, id), own(p, id));
    list(&form["settings"]).iter().map(py::text).filter(|k| rules::allowed(k)).filter_map(|k| {
        let v = own.get(&k).or_else(|| all.get(&k)).cloned().unwrap_or_default();
        (!v.is_null() || k.starts_with("bot.sampling.")).then_some((k, v))
    }).collect()
}
fn details(p: &Paths, id: &str, form: &Value) -> Value {
    let (name, color) = personas::named(p, id);
    let s = |k: &str| py::text_or_empty(&form[k]);
    let or = |k: &str, usual: String| Some(s(k)).filter(|v| !v.is_empty()).unwrap_or(usual);
    json!({
        "slug": s("slug"), "name": or("name", name), "tagline": s("tagline"), "description": s("description"), "tags": list(&form["tags"]).iter().take(10).map(py::text).collect::<Vec<_>>(),
        "color": or("color", color), "author": s("author"), "adult": py::truthy(&form["adult"]), "language": s("language"), "note": s("note"),
    })
}

/// The part of a request that goes in the issue itself, the face made smaller until it fits.
fn core(p: &Paths, id: &str, meta: &Value, text: &str, settings: &Map<String, Value>) -> Result<Vec<u8>, No> {
    let (meta, settings) = (rules::json_kept(meta), rules::json_kept(&settings.clone().into()));
    let files = [("profile.json", meta.as_bytes()), ("persona.txt", text.as_bytes()), ("settings.json", settings.as_bytes())];
    let small = |files: &[(&str, &[u8])]| rules::build_zip(files).map(|z| Some(z).filter(|z| z.len() <= rules::CORE)).map_err(broke);
    if let Ok(face) = fs::read(personas::avatar(p, id)) {
        let face = pictures::open(&face, 256).map_err(broke)?;
        for (side, quality) in [(256, 85), (256, 72), (224, 70), (192, 64), (160, 60), (128, 56)] {
            let jpeg = pictures::jpeg(&pictures::shrink(&face, side, side).into_rgb8(), quality).map_err(broke)?;
            if let Some(z) = small(&[files[0], files[1], files[2], ("avatar.jpg", &jpeg)])? { return Ok(z) }
        }
    }
    small(&files)?.map_or_else(|| no(422, "The text is too long to send."), Ok)
}

/// Something that goes in the gist: under which name, and how long when it is a video.
struct Sent { name: String, data: Vec<u8>, seconds: Option<f64> }

/// The picked pictures and videos made clean for sending: pictures from what is seen of them, so no place or camera goes along,
/// and videos converted with nothing written in them.
fn cleaned(p: &Paths, id: &str, picked: &[Value]) -> Result<Vec<Sent>, No> {
    let folder = personas::pictures(p, id);
    picked.iter().enumerate().map(|(i, m)| {
        let was = py::text(&m["name"]);
        let from = folder.join(&was);
        let why = |e: String| No(axum::http::StatusCode::UNPROCESSABLE_ENTITY, format!("{was}: {e}").into());
        if !py::truthy(&m["video"]) {
            let data = fs::read(&from).map_err(|e| why(py::os_error(&e)))?;
            return Ok(Sent { name: format!("m{:02}.jpg", i + 1), data: rules::remade(&data, rules::PICTURE_SIDE, false, Some(p)).map_err(why)?, seconds: None })
        }
        let long = videos::probe(p, &from).map_err(why)?.duration;
        if long > rules::VIDEO_SECONDS { return no(422, format!("{was} is longer than {} seconds.", rules::VIDEO_SECONDS as u32)) }
        let to = videos::Aside::new(p, "mp4").map_err(broke)?;
        videos::convert(p, &from, &to.0, rules::VIDEO as u64, &|_| {}).map_err(why)?;
        Ok(Sent { name: format!("m{:02}.mp4", i + 1), data: fs::read(&to.0).map_err(broke)?, seconds: Some(py::rounded(long, 1)).map(|s| if s == 0.0 { 0.1 } else { s }) })
    }).collect()
}

/// Your own usernames and ids, so that the page can point them out when the text has them.
fn yours(p: &Paths, login: &str) -> Vec<String> {
    let number = |k: &str, of: &str| k.strip_prefix(of).is_some_and(|n| n.is_empty() || n.strip_prefix('_').is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())));
    let mut out: Vec<String> = env::read(p).into_iter().filter(|(k, _)| number(k, "SNAP_USERNAME") || number(k, "TIKTOK_USERNAME")).map(|(_, v)| v).collect();
    if let Ok(base) = config::base(p) { out.push(config::get(&base, "bot.owner_id").map_or(String::new(), py::text_or_empty)) }
    out.push(login.into());
    out.retain(|x| x.chars().count() >= 3);
    out
}

const REASONS: [&str; 7] = ["A scam or a trick", "Someone's private info", "A real person without their consent", "Hate or harassment", "Sexual content involving minors", "Copied from someone else", "Something else"];

impl Community {
    pub fn new(p: Paths, logs: Arc<Logs>) -> Self {
        let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let part = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c));
        let repo = set("LLMSELFBOT_COMMUNITY_REPO").filter(|r| r.split_once('/').is_some_and(|(a, b)| part(a) && !a.contains(['.', '_']) && part(b))).unwrap_or(REPO.into());
        let site = set("LLMSELFBOT_COMMUNITY_SITE").map(|s| s.trim_end_matches('/').to_string()).filter(|s| github::allowed(s)).unwrap_or(SITE.into());
        let app = set("LLMSELFBOT_COMMUNITY_CLIENT_ID").map_or(APP.into(), |c| if part(&c) && c.len() <= 64 { c } else { String::new() });
        Community { hub: Arc::new(GitHub::new(p.clone())), p, logs, repo, site, app, kept: Default::default(), adding: Turn::default(), book: Mutex::default() }
    }

    fn cache(&self, name: &str) -> PathBuf { self.p.data.join("cache").join("community").join(name) }
    fn say(&self, text: &str) { self.logs.add("community", text, Some("info")) }

    // ── The catalog ──

    /// A file of the site from memory, the disk or GitHub, and how it was had: "fresh", "cached", "offline" when GitHub is out
    /// of reach (the last copy then) or "closed" while there is no site. Only one fetch of a file at a time.
    async fn file(self: &Arc<Self>, which: File, force: bool) -> (Arc<Value>, &'static str) {
        let mut kept = self.kept[which as usize].lock().await;
        if let Some((at, v)) = kept.as_ref().filter(|(at, v)| !force && !v.is_null() && clock::now() - at < which.good()) { let _ = at; return (v.clone(), "cached") }
        let (path, tag) = (self.cache(which.name()), self.cache(&format!("{}.etag", which.name())));
        let (at, tag_at) = (path.clone(), tag.clone());
        let (had, known) = away(move || Ok((fs::read(at).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(|v| !v.is_null()), fs::read_to_string(tag_at).unwrap_or_default()))).await.unwrap_or_default();
        let had = Arc::new(had.unwrap_or_default());
        let headers = [("if-none-match", known.trim())];
        let asked = github::send(Method::GET, &format!("{}/{}", self.site, which.name()), if had.is_null() || headers[0].1.is_empty() { &[] } else { &headers }, None, 16_000_000, WAIT).await;
        let new = match asked {
            Err(_) => {
                // Asked again in a minute.
                if !had.is_null() { *kept = Some((clock::now() - which.good() + 60.0, had.clone())) }
                return (had, "offline")
            }
            Ok(a) if a.status == 304 => had,
            Ok(a) if a.status == 200 => {
                let Some(new) = a.json().ok().filter(|v| !v.is_null()) else { return (had, "offline") };
                let etag = a.headers.get("etag").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                let _ = away(move || { let done = write_whole(&path, &a.body); if done.is_ok() && !etag.is_empty() { let _ = write_whole(&tag, etag); } Ok(()) }).await;
                Arc::new(new)
            }
            Ok(a) => return (had, if a.status == 404 { "closed" } else { "offline" }),
        };
        *kept = Some((clock::now(), new.clone()));
        drop(kept);
        // The list of every profile there is: not kept for a page nobody is on.
        let me = self.clone();
        tokio::spawn(async move {
            sleep(Duration::from_secs_f64(which.good())).await;
            let mut k = me.kept[which as usize].lock().await;
            if k.as_ref().is_some_and(|(at, _)| clock::now() - at >= which.good() - 1.0) { *k = None }
        });
        (new, "fresh")
    }

    async fn index(self: &Arc<Self>, force: bool) -> (Arc<Value>, &'static str) {
        let (v, how) = self.file(File::Index, force).await;
        (if v.is_object() { v } else { Arc::new(json!({ "profiles": [], "totals": { "profiles": 0, "downloads": 0, "week": 0 } })) }, how)
    }
    async fn meta(self: &Arc<Self>, force: bool) -> Arc<Value> { self.file(File::Meta, force).await.0 }
    async fn tags(self: &Arc<Self>) -> Vec<String> {
        let meta = self.meta(false).await;
        if py::truthy(&meta["tags"]) { list(&meta["tags"]).iter().map(py::text).collect() } else { rules::TAGS.iter().map(|t| t.to_string()).collect() }
    }
    async fn moderates(self: &Arc<Self>, meta: &Value) -> bool {
        let me = self.hub.me();
        py::truthy(&me["signed_in"]) && list(&meta["moderators"]).iter().any(|m| py::text(m).parse::<i64>().is_ok_and(|m| me["id"] == m))
    }

    async fn entry(self: &Arc<Self>, slug: &str, force: bool) -> Option<Value> {
        if !rules::slug(slug) { return None }
        list(&self.index(force).await.0["profiles"]).iter().find(|e| e["slug"] == slug).cloned()
    }
    /// As it is now, or as it was when GitHub can't be asked.
    async fn latest(self: &Arc<Self>, slug: &str) -> Result<Value, No> {
        let e = match self.entry(slug, true).await { None => self.entry(slug, false).await, e => e };
        e.map_or_else(|| no(404, "That profile isn't in the catalog anymore."), Ok)
    }

    /// Everything the page opens with.
    pub async fn home(self: &Arc<Self>, force: bool) -> Answer {
        let (index, how) = self.index(force).await;
        let meta = self.meta(force && how == "fresh").await;
        let fetched = self.kept[File::Index as usize].lock().await.as_ref().map_or(Value::from(0), |k| k.0.into());
        let (moderator, p) = (self.moderates(&meta).await, self.p.clone());
        let (added, shared) = away(move || Ok((noted(&p, "community"), noted(&p, "shared")))).await?;
        let about: Map<String, Value> = ["tags", "submissions_open", "limits", "settings", "min_app"].into_iter().map(|k| (k.to_string(), meta[k].clone())).collect();
        Ok(json!({
            "state": if matches!(how, "fresh" | "cached") { "ok" } else { how }, "fetched": fetched, "index": *index,
            "meta": about,
            "me": self.hub.me(), "moderator": moderator, "installed": added, "shared": shared,
            "sharing": !self.app.is_empty() && meta["submissions_open"] != false, "repo": self.repo,
            // To say beside each profile whether it was made for this app.
            "app": rules::app_version(&VERSION),
        }).into())
    }

    pub async fn stats(self: &Arc<Self>, force: bool) -> Answer {
        let (v, how) = self.file(File::Stats, force).await;
        let mut out = json!({ "state": how, "days": [], "total": {}, "profiles": {} });
        if let (Some(m), Some(out)) = (v.as_object(), out.as_object_mut()) { out.retain(|k, _| k == "state"); out.extend(m.clone()) }
        Ok(out.into())
    }

    /// One of a live profile's files, kept by version, so that each is fetched once.
    async fn site_file(&self, slug: &str, name: &str, version: i64) -> Result<Vec<u8>, No> {
        let thumb = name.strip_prefix("thumbs/").and_then(rules::media).is_some_and(|(_, e)| e == "jpg");
        if !rules::slug(slug) || !thumb && !matches!(name, "profile.json" | "persona.txt" | "settings.json" | "avatar.jpg") { return no(404, "No such file.") }
        let files = self.cache("files");
        let path = files.join(format!("{slug}-v{version}")).join(name);
        let at = path.clone();
        if let Some(b) = away(move || Ok(fs::read(at).ok())).await? { return Ok(b) }
        let a = github::send(Method::GET, &format!("{}/profiles/{slug}/{name}", self.site), &[], None, ANSWER, WAIT).await?;
        if a.status != 200 { return no(404, "That file isn't there.") }
        away(move || {
            write_whole(&path, &a.body).map_err(broke)?;
            // The oldest go once there are very many.
            let mut all: Vec<_> = fs::read_dir(files).into_iter().flatten().flatten().filter_map(|f| { let m = f.metadata().ok()?; m.is_dir().then(|| Some((m.modified().ok()?, f.path())))? }).collect();
            if all.len() > 400 { all.sort(); for (_, old) in &all[..all.len() - 400] { let _ = fs::remove_dir_all(old); } }
            Ok(a.body)
        }).await
    }
    pub async fn show(&self, slug: &str, name: &str, version: i64) -> Result<Response, No> {
        let data = self.site_file(&known(slug)?, name, version).await?;
        let kind = match &ending(name)[..] { "jpg" => "image/jpeg", "json" => "application/json", _ => "text/plain; charset=utf-8" };
        Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=31536000, immutable"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], Body::from(data)).into_response())
    }

    /// What the site says is in a profile: what is written about it, its text and its settings.
    async fn inside(&self, slug: &str, v: i64) -> Result<(Value, String, Map<String, Value>), No> {
        let unread = || bad("That profile's files couldn't be read.");
        let about = serde_json::from_slice(&self.site_file(slug, "profile.json", v).await?).map_err(|_| unread())?;
        let text = String::from_utf8(self.site_file(slug, "persona.txt", v).await?).map_err(|_| unread())?;
        let settings = serde_json::from_slice::<Value>(&self.site_file(slug, "settings.json", v).await?).map_err(|_| unread())?;
        Ok((about, rules::plain(&text), settings.as_object().cloned().unwrap_or_default()))
    }

    /// Everything that would come with a profile, before it is added.
    pub async fn inspect(self: &Arc<Self>, slug: &str) -> Answer {
        let slug = known(slug)?;
        let Some(e) = self.entry(&slug, false).await else { return no(404, "That profile isn't in the catalog.") };
        let v = version(&e["version"]);
        let (about, text, settings) = self.inside(&slug, v).await?;
        let p = self.p.clone();
        away(move || {
            let found = rules::scan(&[("text".into(), text.clone())], &[]);
            let (now, have) = (effective(&p, ""), noted(&p, "community").remove(&slug).unwrap_or_default());
            let rows: Vec<Value> = settings.iter().map(|(k, v)| {
                let (ok, yours) = (rules::allowed(k), now.get(k).unwrap_or(&Value::Null));
                json!({ "key": k, "label": settings_io::label(k), "value": v, "yours": yours, "same": ok && yours == v, "ok": ok, "why": if ok { "" } else { rules::never(k) } })
            }).collect();
            Ok(json!({
                "profile": e, "changelog": or_empty(&about["changelog"]), "media": or_empty(&about["media"]), "text": text, "segments": rules::pieces(&text, &found),
                "flags": found.iter().map(|f| json!({ "kind": f.kind, "match": f.what })).collect::<Vec<_>>(), "settings": rows, "installed": have,
                "update": whole(&have["version"]) < v && !have.is_null(),
            }).into())
        }).await
    }

    // ── Adding one ──

    /// A profile's file as the catalog lists it: its size and checksum, then everything inside by the rules.
    async fn download(&self, e: &Value) -> Result<Got, No> {
        let (slug, v, file) = (py::text(&e["slug"]), version(&e["version"]), &e["package"]);
        let (name, sum) = (rules::asset(&slug, v), py::text_or_empty(&file["sha256"]));
        if file["name"] != name || !rules::hash(&sum, 64..=64) { return Err(bad("That profile's file isn't listed right.")) }
        let a = github::send(Method::GET, &format!("https://github.com/{}/releases/download/{}/{name}", self.repo, rules::RELEASE), &[], None, rules::PACKAGE + 2_000_000, Duration::from_secs(180)).await?;
        if a.status != 200 { return Err(bad(github::plainly(a.status, "", false))) }
        let long = whole(&file["bytes"]);
        away(move || if a.body.len() as i64 != long || rules::sha256(&a.body) != sum { Err(bad("The download doesn't match the catalog. Try again later.")) } else { checked(&slug, v, a.body) }).await
    }

    /// The profile as one of yours: a new one with its text, its settings as its own, its face, pictures and videos. Accounts,
    /// models, keys and limits stay as they are.
    pub async fn install(self: &Arc<Self>, b: Value) -> Answer {
        let slug = known(&py::text_or_empty(&b["slug"]))?;
        let _one = self.adding.lock().await;
        let e = self.latest(&slug).await?;
        let (p, of) = (self.p.clone(), slug.clone());
        if !py::truthy(&b["copy"]) && away(move || Ok(noted(&p, "community").contains_key(&of))).await? { return no(409, "It's already in your profiles.") }
        let (got, me) = (self.download(&e).await?, self.clone());
        away(move || {
            let p = &me.p;
            let id = personas::create(p, &personas::New { name: &got.name, color: &got.color, color2: "", from: None, memory: false }).map_err(broke)?;
            let fill = || {
                personas::write_text(p, &id, &got.text).map_err(broke)?;
                personas::save(p, &id, as_own(p, &got.name, &got.settings)).map_err(broke)?;
                put(p, &id, &got, false)?;
                let mut note = json!({ "slug": slug, "version": 0, "author": got.author, "installed": clock::now() });
                for (k, v) in stamp(p, &id, &got) { note[k] = v }
                personas::set_extra(p, &id, "community", Some(note)).map_err(broke)
            };
            // Half of one is worse than none.
            if let Err(e) = fill() { let _ = personas::delete(p, &id); return Err(e) }
            me.say(&format!("Added the community profile {} ({slug} v{}).", got.name, got.version));
            cast::made(p, &id)
        }).await
    }

    fn source(&self, id: &str) -> Result<Value, No> { mine_is(&self.p, id)?; personas::extra(&self.p, id, "community").map_or_else(|| no(404, "That profile isn't from the community."), Ok) }

    /// What a newer version changes, read from the site, which is not a download.
    async fn newer(self: &Arc<Self>, id: &str) -> Result<Value, No> {
        let note = self.source(id)?;
        let slug = py::text(&note["slug"]);
        let to = version(&self.latest(&slug).await?["version"]);
        let (about, text, settings) = self.inside(&slug, to).await?;
        let (p, id) = (self.p.clone(), id.to_string());
        away(move || {
            let (old, from) = (rules::plain(&personas::text(&p, &id)), whole(&note["version"]));
            let lines = |t: &str| t.split('\n').map(str::to_string).collect::<HashSet<_>>();
            let (was, is, now, all) = (lines(&old), lines(&text), effective(&p, &id), effective(&p, ""));
            let mut keys: Vec<String> = settings.keys().cloned().chain(own(&p, &id).into_iter().map(|(k, _)| k)).filter(|k| rules::allowed(k) && k != "bot.trigger").collect();
            keys.sort();
            keys.dedup();
            let changes: Vec<Value> = keys.iter().filter_map(|k| {
                let (old, new) = (now.get(k).unwrap_or(&Value::Null), settings.get(k).or_else(|| all.get(k)).unwrap_or(&Value::Null));
                (old != new).then(|| json!({ "key": k, "label": settings_io::label(k), "old": old, "new": new }))
            }).collect();
            Ok(json!({
                "slug": slug, "from": from, "to": to, "notes": list(&about["changelog"]).iter().filter(|c| whole(&c["version"]) > from).collect::<Vec<_>>(),
                "text": { "changed": old != text, "added": is.difference(&was).count(), "removed": was.difference(&is).count() }, "settings": changes, "media": list(&about["media"]).len(),
                "edited": note["text_sha"] != sha_text(&old) || note["settings_sha"] != sha_settings(&p, &id), "face_kept": note["avatar_sha"] != sha_face(&p, &id),
            }))
        }).await
    }
    pub async fn update_preview(self: &Arc<Self>, id: &str) -> Answer { self.newer(id).await.map(Done::from) }

    /// The newer version in place. Its name, colour, memory and accounts stay, and so do its other settings, and its face when
    /// that was changed here.
    pub async fn update(self: &Arc<Self>, id: String, b: Value, w: Arc<Workers>) -> Answer {
        let note = self.source(&id)?;
        let new = self.newer(&id).await?;
        if whole(&new["to"]) <= whole(&new["from"]) { return no(409, "It's up to date.") }
        if new["edited"] == true && !py::truthy(&b["confirm"]) { return no(409, "You changed this profile since you added it. Updating replaces those changes.") }
        let _one = self.adding.lock().await;
        let Some(e) = self.entry(&py::text(&note["slug"]), false).await else { return no(404, "That profile isn't in the catalog anymore.") };
        let (got, me) = (self.download(&e).await?, self.clone());
        away(move || {
            let p = &me.p;
            let (at, backups) = (personas::settings(p, &id), p.data.join("backups"));
            if at.is_file() { fs::create_dir_all(&backups).and_then(|_| fs::copy(&at, backups.join(format!("persona-{id}-settings-{}.yaml", clock::secs())))).map_err(broke)?; }
            personas::save_text(p, &id, &got.text).map_err(broke)?;
            let mut settings = own(p, &id);
            settings.retain(|k, _| !rules::allowed(k) || k == "bot.trigger");
            settings.extend(as_own(p, &got.name, &got.settings).into_iter().filter(|(k, _)| k != "bot.trigger"));
            personas::save(p, &id, settings).map_err(broke)?;
            put(p, &id, &got, new["face_kept"] == true)?;
            let mut note = note;
            note["updated"] = clock::now().into();
            for (k, v) in stamp(p, &id, &got) { note[k] = v }
            personas::set_extra(p, &id, "community", Some(note)).map_err(broke)?;
            me.say(&format!("Updated the community profile {} to version {}.", got.name, got.version));
            // Accounts that speak as it read their text and settings again: Discord's hold on to them.
            Ok(Done(json!({ "ok": true, "version": got.version, "told": cast::listening(p, &w, &id) }), Some(json!({ "what": "instructions", "persona": id, "settings": true }))))
        }).await
    }

    // ── Sharing your own ──

    fn mine_at(&self) -> PathBuf { self.p.config("community_mine.json") }
    /// What was sent, and what is kept for the next time.
    fn sent(&self) -> Value {
        let mut m = github::table(&self.mine_at());
        if !m.is_object() { m = json!({}) }
        if !m["requests"].is_array() { m["requests"] = json!([]) }
        if !m["gists"].is_object() { m["gists"] = json!({}) }
        m
    }
    fn write_down(&self, change: impl FnOnce(&mut Value)) -> Result<(), No> {
        let _one = lock(&self.book);
        let mut m = self.sent();
        change(&mut m);
        if let Some(r) = m["requests"].as_array_mut() { let more = r.len().saturating_sub(60); r.drain(..more); }
        write_whole(&self.mine_at(), serde_json::to_string_pretty(&m).unwrap_or_default()).map_err(broke)
    }
    fn asked(&self, issue: &Value, slug: &str, action: &str, id: &str, sum: &str, author: Option<&str>) -> Answer {
        self.write_down(|m| {
            if let Some(a) = author { m["author"] = a.into() }
            if let Some(r) = m["requests"].as_array_mut() { r.push(json!({ "number": issue["number"], "slug": slug, "action": action, "pid": id, "sent": clock::now(), "sha": sum, "state": "checking" })) }
        })?;
        Self::opened(issue)
    }
    fn opened(issue: &Value) -> Answer { Ok(json!({ "ok": true, "number": issue["number"], "url": py::text_or_empty(&issue["html_url"]) }).into()) }

    /// What the form for sharing opens with.
    pub async fn share_form(self: &Arc<Self>, id: String) -> Answer {
        mine_is(&self.p, &id)?;
        let (tags, me) = (self.tags().await, self.clone());
        away(move || {
            let p = &me.p;
            let ((name, color), text, own, now) = (personas::named(p, &id), personas::text(p, &id), own(p, &id), effective(p, &id));
            let was = personas::extra(p, &id, "shared").unwrap_or_default();
            let mut keys: Vec<&str> = rules::keys().filter(|k| now.contains_key(*k) || own.contains_key(*k)).collect();
            keys.sort();
            let rows: Vec<Value> = keys.into_iter().map(|k| json!({ "key": k, "label": settings_io::label(k), "value": own.get(k).or_else(|| now.get(k)), "own": own.contains_key(k) && k != "bot.trigger", "trigger": k == "bot.trigger" })).collect();
            let never: Vec<Value> = rules::NEVER.iter().map(|(why, area)| (why, now.keys().filter(|k| rules::in_area(k, area)).count())).filter(|n| n.1 > 0).map(|(why, n)| json!({ "label": why, "count": n })).collect();
            let slug = py::text_or_empty(&was["slug"]);
            Ok(json!({
                "pid": id, "action": if slug.is_empty() { "publish" } else { "update" }, "slug": if slug.is_empty() { rules::slug_from(&name) } else { slug }, "name": name, "tagline": py::cut(&personas::vibe(&text), 90), "color": color,
                "author": py::text_or_empty(&me.sent()["author"]), "language": now.get("bot.default_language").map_or(String::new(), py::text_or_empty), "tags": [], "adult": false, "settings": rows, "never": never,
                "media": media_of(p, &id), "has_avatar": personas::avatar(p, &id).is_file(), "shared": was, "limits": rules::limits(), "tags_allowed": tags,
            }).into())
        }).await
    }

    /// Exactly what would go public, what stays out, and what would stop it. Nothing is sent.
    async fn ready(self: &Arc<Self>, id: &str, form: &Value) -> Result<Value, No> {
        mine_is(&self.p, id)?;
        let tags = self.tags().await;
        let taken = self.entry(&rules::line(&py::text_or_empty(&form["slug"]), 0), false).await.is_some();
        let (p, id, form, login) = (self.p.clone(), id.to_string(), form.clone(), py::text(&self.hub.me()["login"]));
        away(move || {
            let (p, id) = (&p, &id[..]);
            let (meta, mut wrong) = rules::check_meta(&details(p, id, &form), &tags);
            let (text, more) = rules::check_text(&personas::text(p, id));
            wrong.extend(more);
            let (settings, more) = rules::check_settings(&ticked(p, id, &form));
            wrong.extend(more);
            let media = picked(p, id, &form);
            let films = media.iter().filter(|m| m["video"] == true).count();
            for (what, n, most) in [("pictures", media.len() - films, rules::PICTURES), ("videos", films, rules::VIDEOS)] { if n > most { wrong.push(format!("At most {most} {what}.")) } }
            let mut fields = vec![("text".to_string(), text.clone())];
            fields.extend(rules::text_values(&settings));
            let found = rules::scan(&fields, &yours(p, &login));
            let same = personas::extra(p, id, "shared").is_some_and(|w| w["slug"] == meta["slug"]);
            if taken && !same { wrong.push("That short name is taken. Pick another one.".into()) }
            Ok(json!({
                "ready": wrong.is_empty(), "problems": wrong,
                "warnings": found.iter().filter(|f| rules::warns(f.kind)).map(|f| format!("{} has {} ({}).", rules::field_word(&f.field), rules::words_for(f.kind), f.what)).collect::<Vec<_>>(),
                "needs_check": found.iter().any(|f| f.kind == "yours"), "segments": rules::pieces(&text, &found), "action": if same { "update" } else { "publish" },
                "slug_state": match (taken, same) { (false, _) => "free", (_, true) => "yours", _ => "taken" },
                "public": {
                    "meta": meta, "words": rules::words(&text), "settings": settings.iter().map(|(k, v)| json!({ "key": k, "label": settings_io::label(k), "value": v })).collect::<Vec<_>>(),
                    "media": media, "avatar": personas::avatar(p, id).is_file(),
                },
                "left_out": own(p, id).keys().filter(|k| !rules::allowed(k)).map(|k| json!({ "label": settings_io::label(k), "why": rules::never(k) })).collect::<Vec<_>>(),
            }))
        }).await
    }
    pub async fn preview(self: &Arc<Self>, id: &str, form: &Value) -> Answer { self.ready(id, form).await.map(Done::from) }

    async fn token(&self) -> Result<String, No> { let t = self.hub.token().await; if t.is_empty() { no(401, "Sign in with GitHub first.") } else { Ok(t) } }
    fn issues(&self, more: &str) -> String { format!("/repos/{}/issues{more}", self.repo) }
    async fn open_issue(&self, token: &str, title: &str, body: &str) -> Result<Value, No> {
        let ask = json!({ "title": py::cut(title, 200), "body": body });
        let got = github::api(Method::POST, &self.issues(""), token, Some(&ask), ANSWER, Duration::from_secs(60)).await;
        self.told(got).await
    }
    /// What GitHub said. When it doesn't take the token any more, a new one is asked for once.
    async fn told<T>(&self, got: Result<T, Oops>) -> Result<T, No> {
        if got.as_ref().is_err_and(|e| e.status == 401) { self.hub.refused().await }
        Ok(got?)
    }

    /// The pictures and videos in your own private gist, one for each shared profile and used again for its updates.
    async fn gist(&self, token: &str, slug: &str, media: Vec<Sent>) -> Result<Value, No> {
        const LONG: Duration = Duration::from_secs(120);
        /// How much goes at once.
        const MOST: usize = 8_000_000;
        let listed: Vec<Value> = media.iter().map(|m| {
            let mut one = json!({ "name": m.name, "kind": if m.seconds.is_some() { "video" } else { "picture" }, "sha256": rules::sha256(&m.data), "bytes": m.data.len() });
            if let Some(s) = m.seconds { one["seconds"] = s.into() }
            one
        }).collect();
        let files: Vec<(String, String)> = media.into_iter().flat_map(|m| rules::parts(&m.name, &m.data)).collect();
        let patch = |id: &str| format!("/gists/{id}");
        let readme = json!({ "content": format!("Pictures and videos for the LLMSelfbot profile {slug}, sent from the app.\n") });
        let mut id = py::text_or_empty(&self.sent()["gists"][slug]);
        if !id.is_empty() {
            let again = async {
                let old = github::get(&patch(&id), token).await?;
                let mut now = json!({ "README.md": readme });
                for (name, _) in old["files"].as_object().into_iter().flatten().filter(|(n, _)| *n != "README.md" && !files.iter().any(|f| f.0 == **n)) { now[name] = Value::Null }
                github::api(Method::PATCH, &patch(&id), token, Some(&json!({ "files": now })), ANSWER, LONG).await
            }.await;
            if again.is_err() { id.clear() }
        }
        if id.is_empty() {
            let made = github::api(Method::POST, "/gists", token, Some(&json!({ "description": format!("LLMSelfbot profile: {slug}"), "public": false, "files": { "README.md": readme } })), ANSWER, LONG).await;
            let made = self.told(made).await?;
            id = py::text_or_empty(&made["id"]);
            if !rules::hash(&id, 20..=40) { return Err(bad("GitHub didn't make the gist.")) }
            self.write_down(|m| m["gists"][slug] = (*id).into())?;
        }
        let (mut last, mut now, mut size) = (Value::Null, Map::new(), 0);
        let mut left = files.into_iter().peekable();
        while let Some((name, part)) = left.next() {
            size += part.len();
            now.insert(name, json!({ "content": part }));
            if left.peek().is_some_and(|(_, next)| size + next.len() <= MOST) { continue }
            let last_said = github::api(Method::PATCH, &patch(&id), token, Some(&json!({ "files": std::mem::take(&mut now) })), 16_000_000, Duration::from_secs(300)).await;
            last = self.told(last_said).await?;
            size = 0;
        }
        let revision = py::text_or_empty(&last["history"][0]["version"]);
        if !rules::hash(&revision, 40..=40) { return Err(bad("GitHub didn't keep the pictures and videos.")) }
        Ok(json!({ "gist": id, "revision": revision, "files": listed }))
    }

    /// Shared: the pictures and videos cleaned and put in your gist, and the request opened in the repo, whose workflow takes it
    /// from there.
    pub async fn send(self: &Arc<Self>, id: String, form: Value) -> Answer {
        let about = self.ready(&id, &form).await?;
        if let Some(why) = about["problems"][0].as_str() { return no(422, why) }
        if about["needs_check"] == true && !py::truthy(&form["checked"]) { return no(422, "Check the highlighted parts first.") }
        let token = self.token().await?;
        let (meta, action, me, of, wants) = (about["public"]["meta"].clone(), py::text(&about["action"]), self.clone(), id.clone(), form.clone());
        let slug = py::text(&meta["slug"]);
        let about = meta.clone();
        let (core, media, text, settings) = away(move || {
            let p = &me.p;
            let (text, settings) = (rules::check_text(&personas::text(p, &of)).0, rules::check_settings(&ticked(p, &of, &wants)).0);
            let core = core(p, &of, &about, &text, &settings)?;
            Ok((core, cleaned(p, &of, &picked(p, &of, &wants))?, rules::words(&text), settings.len()))
        }).await?;
        if media.iter().map(|m| m.data.len()).sum::<usize>() > rules::PACKAGE { return no(422, "The pictures and videos are too big together.") }
        let films = media.iter().filter(|m| m.seconds.is_some()).count();
        let (stills, sum) = (media.len() - films, rules::sha256(&core));
        let mut ask = json!({ "v": 1, "action": action, "slug": slug, "sha256": sum, "bytes": core.len(), "app": *VERSION });
        if !media.is_empty() { ask["media"] = self.gist(&token, &slug, media).await? }
        let (name, tagline, new) = (py::text(&meta["name"]), rules::inert(&py::text(&meta["tagline"]), 90), action != "update");
        let summary = format!("**{}**, {}  \n{}{text} words · {settings} settings · {stills} pictures · {films} videos\n\nSent from LLMSelfbot. The checks run in a moment.",
            rules::inert(&name, 40), if new { "new" } else { "an update" }, if tagline.is_empty() { String::new() } else { format!("{tagline}  \n") });
        let body = rules::request(&ask, &core, &summary);
        if body.chars().count() > rules::BODY { return no(422, "It's too big to send. Shorten the text.") }
        // The app's own issues are in the same repo: a title that says it is a profile.
        let issue = self.open_issue(&token, &format!("{}: {name} ({slug})", if new { "Profile" } else { "Profile update" }), &body).await?;
        let done = self.asked(&issue, &slug, &action, &id, &sum, Some(&py::text(&meta["author"])))?;
        self.say(&format!("Sent {name} to the community ({action})."));
        Ok(done)
    }

    /// Your own profile out of the catalog: a request like any other.
    pub async fn remove(&self, b: Value) -> Answer {
        let slug = known(&py::text_or_empty(&b["slug"]))?;
        let token = self.token().await?;
        let ask = json!({ "v": 1, "action": "remove", "slug": slug, "sha256": "", "bytes": 0, "app": *VERSION });
        let issue = self.open_issue(&token, &format!("Profile removal: {slug}"), &rules::request(&ask, b"", &format!("Remove **{slug}** from the catalog. Sent from LLMSelfbot."))).await?;
        self.asked(&issue, &slug, "remove", noted(&self.p, "shared").get(&slug).and_then(|s| s["pid"].as_str()).unwrap_or(""), "", None)
    }

    /// How one that was sent is doing: what the repo's workflow wrote under it.
    async fn followed(&self, token: &str, r: &Value) -> Option<Value> {
        let at = format!("/{}", whole(&r["number"]));
        let issue = github::get(&self.issues(&at), token).await.ok()?;
        let said = github::get(&self.issues(&format!("{at}/comments?per_page=100")), token).await.ok()?;
        let now = list(&said).iter().rev().filter(|c| c["user"]["type"] == "Bot").find_map(|c| rules::status(&py::text_or_empty(&c["body"])));
        match now {
            Some(s) if s["state"] == r["state"] => None,
            None => (issue["state"] == "closed" && r["state"] == "checking").then(|| json!({ "state": "error" })),
            Some(s) => {
                let mut new = json!({ "state": s["state"], "reasons": list(&s["reasons"]).iter().take(20).collect::<Vec<_>>() });
                if py::truthy(&s["version"]) { new["version"] = whole(&s["version"]).into() }
                Some(new)
            }
        }
    }

    /// Your requests and how each went, and your shared profiles with their downloads.
    pub async fn mine(self: &Arc<Self>, force: bool) -> Answer {
        let token = self.hub.token().await;
        let mut news = Vec::new();
        for r in list(&self.sent()["requests"]) {
            let over = matches!(r["state"].as_str(), Some("published" | "refused" | "removed"));
            if over && !force || token.is_empty() || !py::truthy(&r["number"]) { continue }
            if let Some(new) = self.followed(&token, r).await { news.push((r.clone(), new)) }
        }
        let ((index, _), me) = (self.index(false).await, self.clone());
        away(move || {
            let p = &me.p;
            for (r, new) in &news {
                let id = py::text_or_empty(&r["pid"]);
                if id.is_empty() || !personas::exists(p, &id) { continue }
                let note = match new["state"].as_str() {
                    Some("published") => Some(json!({ "slug": r["slug"], "version": version(&new["version"]), "shas": { "text": sha_text(&personas::text(p, &id)), "settings": sha_settings(p, &id) } })),
                    Some("removed") => None,
                    _ => continue,
                };
                personas::set_extra(p, &id, "shared", note).map_err(broke)?;
            }
            if !news.is_empty() {
                me.write_down(|m| for r in m["requests"].as_array_mut().into_iter().flatten() {
                    let Some((_, new)) = news.iter().find(|(was, _)| was["number"] == r["number"]) else { continue };
                    for (k, v) in new.as_object().into_iter().flatten() { r[k] = v.clone() }
                })?;
            }
            let profiles: Vec<Value> = noted(p, "shared").into_iter().map(|(slug, s)| {
                let (id, e) = (py::text(&s["pid"]), list(&index["profiles"]).iter().rev().find(|e| e["slug"] == slug).unwrap_or(&Value::Null));
                let was = personas::extra(p, &id, "shared").unwrap_or_default()["shas"].clone();
                let changed = py::truthy(&was) && (was["text"] != sha_text(&personas::text(p, &id)) || was["settings"] != sha_settings(p, &id));
                json!({ "slug": slug, "pid": id, "version": s["version"], "live": py::truthy(e), "app": rules::app_version(&py::text_or_empty(&e["app"])), "downloads": whole(&e["downloads"]), "week": whole(&e["week"]), "changed": changed })
            }).collect();
            let sent = me.sent();
            Ok(json!({ "requests": list(&sent["requests"]).iter().rev().take(30).collect::<Vec<_>>(), "profiles": profiles, "author": sent.get("author").cloned().unwrap_or("".into()), "signed_in": !token.is_empty() }).into())
        }).await
    }

    // ── Reports and moderators ──

    pub async fn report(&self, b: Value) -> Answer {
        let (slug, why) = (known(&py::text_or_empty(&b["slug"]))?, py::text_or_empty(&b["reason"]));
        let why = if REASONS.contains(&&*why) { &why } else { "Something else" };
        let token = self.token().await?;
        let more = rules::plain(&py::text_or_empty(&b["details"]));
        let more = py::cut(&more, 1000);
        let body = format!("<!-- llmselfbot:report {} -->\n**{slug}**: {}\n\n{}", py::line(&json!({ "slug": slug, "reason": why })), rules::inert(why, 60), if more.is_empty() { String::new() } else { rules::fence(more) });
        Self::opened(&self.open_issue(&token, &format!("Profile report: {slug}"), &body).await?)
    }

    async fn as_moderator(self: &Arc<Self>) -> Result<String, No> {
        let token = self.token().await?;
        let meta = self.meta(false).await;
        if self.moderates(&meta).await { Ok(token) } else { no(403, "Only moderators can do that.") }
    }

    /// For moderators: the open reports, and the latest requests with who sent them.
    pub async fn queue(self: &Arc<Self>) -> Answer {
        let token = self.as_moderator().await?;
        let ask = async |kind: &str, state: &str, n: u32| github::get(&self.issues(&format!("?labels={}&state={state}&per_page={n}", rules::label(kind))), &token).await;
        let (reports, recent) = (ask("report", "open", 50).await?, ask("request", "all", 30).await?);
        let rows = |all: &Value| list(all).iter().filter(|i| i.get("pull_request").is_none()).map(|i| json!({
            "number": i["number"], "title": rules::line(&py::text_or_empty(&i["title"]), 120), "by": i["user"].get("login").cloned().unwrap_or("".into()), "state": i["state"],
            // "published" of "profile-published": the page reads the kind, not how the repo spells it.
            "labels": list(&i["labels"]).iter().map(|l| py::text_or_empty(&l["name"])).map(|l| l.strip_prefix(&rules::label("")).unwrap_or(&l).to_string()).collect::<Vec<_>>(),
            "created": i["created_at"], "url": i["html_url"],
        })).collect::<Vec<_>>();
        Ok(json!({ "reports": rows(&reports), "requests": rows(&recent) }).into())
    }

    /// A moderator's command, as a comment for the repo's workflow to carry out: on the issue that is given, or on the log.
    pub async fn moderate(self: &Arc<Self>, b: Value) -> Answer {
        let (what, on, why) = (py::text_or_empty(&b["command"]), py::text_or_empty(&b["target"]), py::text_or_empty(&b["reason"]));
        let login = |s: &str| { let s = s.strip_prefix('@').unwrap_or(s); matches!(s.len(), 1..=39) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') };
        match &*what {
            "takedown" | "restore" if !rules::slug(&on) => return no(400, "That isn't a profile's short name."),
            "ban" | "unban" if !login(&on) => return no(400, "Ban by a profile's short name or an @login."),
            "takedown" | "restore" | "ban" | "unban" | "close" | "open" => {}
            _ => return no(400, "Not a command."),
        }
        let token = self.as_moderator().await?;
        let mut n = Some(whole(&b["number"])).filter(|n| *n != 0).unwrap_or_else(|| whole(&self.sent()["modlog"]));
        if n == 0 {
            // Its mark is what lets the workflow hear commands here. Closed at once: comments still count, and the app's open
            // issues stay the app's.
            let issue = self.open_issue(&token, "Community moderation log", "<!-- llmselfbot:modlog -->\nModeration commands for community profiles, sent from the app.").await?;
            n = whole(&issue["number"]);
            let _ = github::api(Method::PATCH, &self.issues(&format!("/{n}")), &token, Some(&json!({ "state": "closed" })), ANSWER, WAIT).await;
            self.write_down(|m| m["modlog"] = n.into())?;
        }
        let mut line = format!("/{what}");
        for more in [on, rules::line(&why, 200)] { if !more.is_empty() { line += " "; line += &more } }
        github::api(Method::POST, &self.issues(&format!("/{n}/comments")), &token, Some(&json!({ "body": line })), ANSWER, WAIT).await?;
        self.say(&format!("Moderation: {line}"));
        Ok(json!({ "ok": true, "issue": n }).into())
    }

    pub async fn sign_in(&self) -> Answer { Ok(self.hub.start(&self.app).await.into()) }

    /// An address at GitHub made of known parts only, opened here when the question came from this computer.
    pub fn link(&self, b: &Value, near: bool) -> Answer {
        let (at, slug, n) = (format!("https://github.com/{}", self.repo), py::text_or_empty(&b["slug"]), whole(&b["number"]));
        let url = match &*py::text_or_empty(&b["what"]) {
            "repo" => at,
            "site" => format!("{}/", self.site),
            "device" => github::DEVICE.into(),
            "apps" => "https://github.com/settings/applications".into(),
            "profile" if rules::slug(&slug) => format!("{at}/tree/{}/profiles/{slug}", rules::BRANCH),
            "report" if rules::slug(&slug) => format!("{at}/issues/new?template=profile-report.yml&slug={slug}"),
            "issue" if n > 0 => format!("{at}/issues/{n}"),
            _ => return no(400, "Not a link the app makes."),
        };
        let open = near && py::truthy(&b["open"]);
        if open { system::show(&url); }
        Ok(json!({ "url": url, "opened": open }).into())
    }
}
