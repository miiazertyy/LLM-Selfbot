//! The pictures and videos a persona can send (app/web/routes/media_routes.py): what the page lists, their small copies, and
//! taking them away. A file's name moves up when one before it goes, so everything goes by an id made from the file itself.
use crate::{clock, db::{self, open}, http, logs::Logs, paths::{Paths, write_whole}, personas, pictures::{self, jpeg, shrink}, py, reply::{Answer, No, Part, answer, file, no}, videos};
use axum::response::Response;
use image::{AnimationDecoder, DynamicImage, codecs::{gif::GifDecoder, webp::WebPDecoder}, imageops::FilterType};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, fs::{self, Metadata}, io::{self, BufReader}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, MutexGuard, atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed}}, thread, time::{Duration, SystemTime}};
use tokio::{sync::Semaphore, task::spawn_blocking};

const KINDS: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "mp4"];
/// How wide the small copies are.
const WIDTHS: [u32; 6] = [96, 160, 240, 360, 480, 640];

/// How many pictures are worked on at once: a page asks for a hundred small copies in one go, and a game has the rest.
static WORK: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(hands()));
fn hands() -> usize { thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4)) }

fn ending(f: &str) -> String { Path::new(f).extension().unwrap_or_default().to_string_lossy().to_lowercase() }
fn stem(f: &str) -> &str { Path::new(f).file_stem().and_then(|s| s.to_str()).unwrap_or("") }
pub fn is_video(f: &str) -> bool { ending(f) == "mp4" }
fn numbered(f: &str) -> Option<u32> { stem(f).strip_prefix("IMG_").filter(|n| n.bytes().all(|c| c.is_ascii_digit())).and_then(|n| n.parse().ok()) }
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// The persona a picture route works as: Default when the page names none.
pub fn whose(p: &Paths, id: &str) -> Result<String, No> {
    let id = id.trim();
    if id.is_empty() { Ok(personas::DEFAULT.into()) } else if personas::exists(p, id) { Ok(id.into()) } else { no(404, "There is no such persona.") }
}

/// The names in their order: by number, and what has none after those.
fn names(folder: &Path) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|f| KINDS.contains(&&ending(f)[..])).collect();
    all.sort_by(|a, b| (numbered(a).unwrap_or(99999), a).cmp(&(numbered(b).unwrap_or(99999), b)));
    all
}

/// A picture's id: which file it is on the disk, when it was written and its size, none of which renaming changes. Python
/// makes the same one.
fn id(path: &Path, m: &Metadata) -> String {
    #[cfg(unix)]
    let (file, at) = { use std::os::unix::fs::MetadataExt; let _ = path; (m.ino() as u128, m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128) };
    #[cfg(windows)]
    let (file, at) = { use std::os::windows::fs::MetadataExt; (file_number(path), (m.last_write_time() as i128 - 116_444_736_000_000_000) * 100) };
    Sha1::digest(format!("{file}:{at}:{}", m.len())).iter().take(6).map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
fn file_number(path: &Path) -> u128 {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx};
    let Ok(f) = fs::OpenOptions::new().access_mode(0).open(path) else { return 0 };
    unsafe {
        let mut i: FILE_ID_INFO = std::mem::zeroed();
        if GetFileInformationByHandleEx(f.as_raw_handle(), FileIdInfo, (&raw mut i).cast(), size_of::<FILE_ID_INFO>() as u32) != 0 { return u128::from_le_bytes(i.FileId.Identifier) }
        // A disk that has no such long ones.
        let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(f.as_raw_handle(), &mut i) != 0 { (i.nFileIndexHigh as u128) << 32 | i.nFileIndexLow as u128 } else { 0 }
    }
}

type Ids = Arc<HashMap<String, String>>;
/// Each folder's pictures by their ids, and when it last changed.
static IDS: LazyLock<Mutex<HashMap<PathBuf, (SystemTime, Ids)>>> = LazyLock::new(Default::default);

fn by_id(folder: &Path, again: bool) -> Ids {
    let Ok(changed) = fs::metadata(folder).and_then(|m| m.modified()) else { return Ids::default() };
    if let Some((_, all)) = lock(&IDS).get(folder).filter(|(at, _)| !again && *at == changed) { return all.clone() }
    let all: Ids = Arc::new(names(folder).into_iter().filter_map(|f| { let path = folder.join(&f); Some((id(&path, &fs::metadata(&path).ok()?), f)) }).collect());
    lock(&IDS).insert(folder.into(), (changed, all.clone()));
    all
}

/// The file a request means: the one with this id, whatever it is called by now, or by its name when it has no id.
fn find(folder: &Path, name: &str, id: &str) -> Option<String> {
    // The folder can change within one tick of its clock: then it is looked at again.
    if !id.is_empty() { return by_id(folder, false).get(id).cloned().or_else(|| by_id(folder, true).get(id).cloned()) }
    (plain(name) && folder.join(name).is_file()).then(|| name.into())
}
fn plain(name: &str) -> bool { !name.is_empty() && Path::new(name).file_name().is_some_and(|n| n == name) }

/// What only the file itself can say: read once, and kept by its id.
#[derive(Clone, Default)]
struct Facts { moving: bool, seconds: f64, look: Option<Look> }
/// A picture boiled down: which side of each neighbour is lighter at 9 by 8, its shape, and its colour.
#[derive(Clone)]
struct Look { bits: u64, shape: f64, colour: [u8; 3] }

impl Look {
    fn of(data: &[u8]) -> Option<Look> {
        let p = pictures::open(data, 128).ok()?;
        let (shape, p) = (p.width() as f64 / p.height().max(1) as f64, DynamicImage::from(p.into_rgb8()));
        let grey = shrink(&p, 9, 8).into_rgb8();
        let light = |x, y| { let [r, g, b] = grey.get_pixel(x, y).0.map(u32::from); r * 299 + g * 587 + b * 114 };
        let bits = (0..64).fold(0, |bits, i| bits << 1 | (light(i % 8, i / 8) > light(i % 8 + 1, i / 8)) as u64);
        Some(Look { bits, shape, colour: p.resize_exact(1, 1, FilterType::Lanczos3).into_rgb8().get_pixel(0, 0).0 })
    }
    /// One picture, saved again smaller or as something else: that moves a few of them at most. A black one and a white one
    /// have the same bits.
    fn same(&self, o: &Look) -> bool {
        (self.bits ^ o.bits).count_ones() <= 5 && (self.shape - o.shape).abs() <= 0.03 * self.shape.max(o.shape) && self.colour.iter().zip(o.colour).all(|(a, b)| a.abs_diff(b) <= 28)
    }
}

impl Facts {
    /// Without ffmpeg nobody here can read a video's length: that is asked again once there is one.
    fn read(p: &Paths, path: &Path) -> (Facts, bool) {
        let kind = ending(&path.to_string_lossy());
        if kind == "mp4" {
            let seconds = videos::probe(p, path).map_or(0.0, |i| py::rounded(i.duration, 1));
            return (Facts { moving: true, seconds, look: None }, videos::tools(p).is_ok());
        }
        let file = || Some(BufReader::new(fs::File::open(path).ok()?));
        let moving = match &kind[..] {
            "gif" => file().and_then(|f| GifDecoder::new(f).ok()).is_some_and(|d| d.into_frames().take(2).filter(Result::is_ok).count() > 1),
            "webp" => file().and_then(|f| WebPDecoder::new(f).ok()).is_some_and(|d| d.has_animation()),
            _ => false,
        };
        (Facts { moving, seconds: 0.0, look: fs::read(path).ok().and_then(|d| Look::of(&d)) }, true)
    }
    fn write(&self) -> Value { json!([self.moving, self.seconds, self.look.as_ref().map(|l| json!([l.bits, l.shape, l.colour]))]) }
    fn kept(v: &Value) -> Option<Facts> {
        let l = &v[2];
        let look = if l.is_null() { None } else { Some(Look { bits: l[0].as_u64()?, shape: l[1].as_f64()?, colour: [0, 1, 2].map(|i| l[2][i].as_u64().unwrap_or(0) as u8) }) };
        Some(Facts { moving: v[0].as_bool()?, seconds: v[1].as_f64()?, look })
    }
}

static FACTS: Mutex<Option<HashMap<String, Facts>>> = Mutex::new(None);

/// The facts of all of these. A photo takes a moment to read, so what was found out stays on the disk.
fn facts(p: &Paths, all: &[(String, PathBuf)]) -> Vec<Facts> {
    let on = p.data.join("cache").join("pictures.json");
    let missing: Vec<_> = {
        let mut known = lock(&FACTS);
        let known = known.get_or_insert_with(|| fs::read(&on).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).and_then(|v| Some(v.as_object()?.iter().filter_map(|(k, v)| Some((k.clone(), Facts::kept(v)?))).collect())).unwrap_or_default());
        all.iter().filter(|(id, _)| !known.contains_key(id)).collect()
    };
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    thread::scope(|s| for _ in 0..hands().min(missing.len()) {
        s.spawn(|| while let Some((id, path)) = missing.get(next.fetch_add(1, Relaxed)) { let f = Facts::read(p, path); lock(&found).push((id.clone(), f)); });
    });
    let found: HashMap<_, _> = found.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().collect();
    let mut known = lock(&FACTS);
    let known = known.get_or_insert_default();
    let new = found.values().any(|(_, keep)| *keep);
    // Those of pictures that are gone would pile up.
    if known.len() > 5000 { known.retain(|k, _| all.iter().any(|(id, _)| id == k)) }
    known.extend(found.iter().filter(|(_, (_, keep))| *keep).map(|(k, (f, _))| (k.clone(), f.clone())));
    if new { let _ = write_whole(&on, Value::Object(known.iter().map(|(k, f)| (k.clone(), f.write())).collect()).to_string()); }
    all.iter().map(|(id, _)| known.get(id).or_else(|| found.get(id).map(|(f, _)| f)).cloned().unwrap_or_default()).collect()
}

pub fn list(p: &Paths, who: &str) -> Answer {
    let folder = personas::pictures(p, who);
    let rows = db::pictures(&open(p), who);
    let all: Vec<_> = names(&folder).into_iter().map(|f| {
        let path = folder.join(&f);
        let m = fs::metadata(&path).ok();
        (f, m.as_ref().map(|m| id(&path, m)).unwrap_or_default(), m.map_or(0, |m| m.len()))
    }).collect();
    let facts = facts(p, &all.iter().map(|(f, id, _)| (id.clone(), folder.join(f))).collect::<Vec<_>>());
    let mut same = vec![Vec::new(); all.len()];
    for (i, a) in facts.iter().enumerate() {
        for (j, b) in facts.iter().enumerate().skip(i + 1) {
            if let (Some(a), Some(b)) = (&a.look, &b.look) && a.same(b) { same[i].push(&all[j].1); same[j].push(&all[i].1) }
        }
    }
    let shown: Vec<_> = all.iter().zip(&facts).zip(&same).map(|(((name, id, size), f), same)| {
        let row = rows.get(name).cloned().unwrap_or_default();
        let video = is_video(name);
        json!({ "name": name, "id": id, "description": row.description, "size": size, "look": row.look, "strength": if rows.contains_key(name) { json!(row.strength) } else { json!(0) },
            "moving": f.moving, "video": video, "duration": if f.seconds > 0.0 { json!(f.seconds) } else { json!(0) }, "dupes": same })
    }).collect();
    sweep(p);
    Ok(json!({ "pictures": shown }).into())
}

/// What filters were made from goes with the last picture made from it: looked at every ten minutes at most, and never one
/// from the last ten, whose picture may not say so yet.
fn sweep(p: &Paths) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let (now, on) = (clock::now(), p.config("pictures_originals"));
    if now as u64 - LAST.load(Relaxed) < 600 || !on.is_dir() { return }
    LAST.store(now as u64, Relaxed);
    let Some(used) = db::originals(p) else { return };
    for e in fs::read_dir(on).into_iter().flatten().flatten() {
        let old = e.metadata().ok().filter(Metadata::is_file).and_then(|m| m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()).is_some_and(|t| now - t.as_secs_f64() > 600.0);
        if old && !used.iter().any(|u| e.file_name() == u.as_str()) { let _ = fs::remove_file(e.path()); }
    }
}

/// The picture with this id: one of this persona's, or of any when the page named nobody.
fn by_its_id(p: &Paths, who: &str, id: &str) -> Result<PathBuf, No> {
    let first = whose(p, who)?;
    if !id.is_empty() && id.chars().count() <= 40 && id.chars().all(char::is_alphanumeric) {
        let others = if who.is_empty() { personas::ids(p) } else { Vec::new() };
        for who in std::iter::once(&first).chain(others.iter().filter(|o| **o != first)) {
            let folder = personas::pictures(p, who);
            if let Some(f) = find(&folder, "", id) { return Ok(folder.join(f)) }
        }
    }
    no(404, "picture not found")
}

/// What of a picture the page wants: a small copy says how wide.
#[derive(Clone, Copy)]
pub enum Shown { Whole, Still, Small(i64) }

/// What never comes to be another picture is kept for good.
const FOR_GOOD: &str = "private, max-age=31536000, immutable";

/// A picture by its id, or the small copy or the still of it. Those are made the first time they are asked for.
pub async fn show(p: Paths, who: String, id: String, what: Shown, part: Part) -> Response {
    let cache = p.data.join("cache");
    let still = cache.join("posters").join(format!("{id}.jpg"));
    let side = if let Shown::Small(w) = what { WIDTHS.into_iter().find(|x| *x as i64 >= w).unwrap_or(WIDTHS[5]) } else { 0 };
    let small = cache.join("thumbs").join(format!("{id}_{side}.jpg"));
    let q = p.clone();
    let path = match away(move || by_its_id(&q, &who, &id)).await { Ok(f) => f, Err(e) => return answer(Err(e), false) };
    let video = is_video(&path.to_string_lossy());
    let out = match what { Shown::Whole => return file(path, part, FOR_GOOD).await, Shown::Still if !video => return answer(no(404, "not a video"), false), Shown::Still => still.clone(), Shown::Small(_) => small.clone() };
    if out.is_file() { return file(out, part, FOR_GOOD).await }
    let _turn = WORK.acquire().await;
    let made = away(move || {
        if out.is_file() { return Ok(out) }
        if video && !still.is_file() && videos::poster(&p, &path, &still).is_err() { return no(404, "no still could be taken from it") }
        if let Shown::Still = what { return Ok(still) }
        // What can't be read as a picture is shown as it is.
        Ok(if smaller(if video { &still } else { &path }, &small, side).is_ok() { small } else { path })
    }).await;
    match made { Ok(f) => { let keep = if f.starts_with(&cache) { FOR_GOOD } else { "private, max-age=600" }; file(f, part, keep).await } Err(e) => answer(Err(e), false) }
}

fn smaller(from: &Path, to: &Path, side: u32) -> Result<(), String> {
    let why = |e: io::Error| e.to_string();
    let im = pictures::open(&fs::read(from).map_err(why)?, side)?;
    let scale = side as f64 / im.width().min(im.height()).max(1) as f64;
    let by = |n: u32| (n as f64 * scale).round_ties_even().max(1.0) as u32;
    let im = if scale < 1.0 { shrink(&im, by(im.width()), by(im.height())) } else { im };
    write_whole(to, jpeg(&im.into_rgb8(), 82)?).map_err(why)
}

/// By its name it is another picture once one before it went: the page has to ask again.
pub async fn show_named(p: Paths, who: String, name: String, part: Part) -> Response {
    let found = away(move || { let folder = personas::pictures(&p, &whose(&p, &who)?); match find(&folder, &name, "") { Some(f) => Ok(folder.join(f)), None => no(404, "picture not found") } }).await;
    match found { Ok(f) => file(f, part, "no-cache").await, Err(e) => answer(Err(e), false) }
}

/// Something that reads a disk, away from the threads everything else runs on.
async fn away<T: Send + 'static>(f: impl FnOnce() -> Result<T, No> + Send + 'static) -> Result<T, No> { spawn_blocking(f).await.unwrap_or_else(|_| no(500, "That did not work.")) }

/// A picture from a chat, kept when it was seen: Discord's own address for it runs out.
pub async fn from_chat(p: &Paths, name: &str, part: Part) -> Response {
    let word = |s: &str, most, ok: fn(u8) -> bool| (1..=most).contains(&s.len()) && s.bytes().all(ok);
    let fine = name.rsplit_once('.').filter(|(_, e)| ["png", "jpg", "jpeg", "gif", "webp", "avif"].contains(e)).and_then(|(n, _)| n.rsplit_once('_'))
        .is_some_and(|(who, n)| word(n, 2, |c| c.is_ascii_digit()) && word(who, 40, |c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'));
    let path = p.data.join("cache").join("chat_media").join(name);
    if fine && path.is_file() { file(path, part, FOR_GOOD).await } else { answer(no(404, "not kept"), false) }
}

/// One of Discord's own stickers that move: a file of shapes, fetched once.
pub async fn sticker(p: &Paths, id: &str, part: Part) -> Response {
    match animation(p, id).await { Ok(f) => file(f, part, "public, max-age=31536000, immutable").await, Err(e) => answer(Err(e), false) }
}

async fn animation(p: &Paths, id: &str) -> Result<PathBuf, No> {
    if id.is_empty() || id.len() > 24 || !id.bytes().all(|c| c.is_ascii_digit()) { return no(404, "not a sticker") }
    let path = p.data.join("cache").join("stickers").join(format!("{id}.json"));
    if path.is_file() { return Ok(path) }
    let mut url = format!("https://discord.com/stickers/{id}.json");
    for _ in 0..4 {
        let got = match http::ask(&url, &[("User-Agent".into(), "Mozilla/5.0".into())], None, Duration::from_secs(10)).await { Ok(g) => g, Err(t) => return no(502, format!("could not reach Discord: {}", t.why())) };
        // There is no key in this question: it may go wherever it is sent on to.
        if let (300..400, Some(on)) = (got.status, got.headers.get("location").and_then(|v| v.to_str().ok()).filter(|l| l.starts_with("https://"))) { url = on.into(); continue }
        if got.status != 200 || got.body.len() > 2_000_000 { break }
        if serde_json::from_slice::<serde::de::IgnoredAny>(&got.body).is_err() { return no(404, "not an animation") }
        return write_whole(&path, &got.body).map(|_| path).or_else(|e| no(500, e.to_string()));
    }
    no(404, "Discord has no animation for it")
}

pub fn describe(p: &Paths, who: &str, name: &str, b: &Value) -> Answer {
    let Some(name) = find(&personas::pictures(p, who), name, &py::text_or_empty(&b["id"])) else { return no(404, "picture not found") };
    let said = py::text_or_empty(&b["description"]);
    if said.trim().is_empty() { return no(400, "description required") }
    match db::describe_picture(p, who, &name, said.trim()) { Ok(()) => Ok(json!({ "ok": true }).into()), Err(e) => no(500, format!("It could not be saved: {e}")) }
}

/// Takes them away, with their small copies, and closes the gaps: the files are always IMG_1 to IMG_n.
fn remove(p: &Paths, who: &str, gone: &[String]) -> io::Result<Vec<String>> {
    // One at a time: two of these at once would give one number twice.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let folder = personas::pictures(p, who);
    let mut deleted: Vec<String> = Vec::new();
    for name in gone {
        let path = folder.join(name);
        let Ok(m) = fs::metadata(&path) else { continue };
        let (id, cache) = (id(&path, &m), p.data.join("cache"));
        if let Err(e) = fs::remove_file(&path) { if deleted.is_empty() { return Err(e) } break }
        let _ = fs::remove_file(cache.join("posters").join(format!("{id}.jpg")));
        for w in WIDTHS { let _ = fs::remove_file(cache.join("thumbs").join(format!("{id}_{w}.jpg"))); }
        deleted.push(name.clone());
    }
    let mut moved = Vec::new();
    for (i, old) in names(&folder).into_iter().enumerate() {
        if numbered(&old).is_none_or(|n| n as usize == i + 1) { continue }
        let new = format!("IMG_{}{}", i + 1, &old[stem(&old).len()..]);
        // Two that were put there by hand can have one number.
        if !folder.join(&new).exists() && fs::rename(folder.join(&old), folder.join(&new)).is_ok() { moved.push((old, new)) }
    }
    db::pictures_moved(p, who, &deleted, &moved).map_err(io::Error::other)?;
    Ok(deleted)
}

pub fn delete(p: &Paths, who: &str, name: &str, id: &str) -> Answer {
    let gone = find(&personas::pictures(p, who), name, id).into_iter().collect::<Vec<_>>();
    match remove(p, who, &gone) { Ok(d) if d.is_empty() => no(404, "picture not found"), Ok(d) => Ok(json!({ "ok": true, "deleted": d[0] }).into()), Err(e) => no(500, format!("It could not be deleted: {e}")) }
}

pub fn delete_many(p: &Paths, logs: &Logs, who: &str, b: &Value) -> Answer {
    let folder = personas::pictures(p, who);
    let (mut gone, mut missing): (Vec<String>, Vec<String>) = Default::default();
    match (b["items"].as_array().filter(|a| !a.is_empty()), b["names"].as_array().filter(|a| !a.is_empty())) {
        (Some(items), _) => for it in items {
            if !it.is_object() { return no(400, "items must be objects") }
            let (name, id) = (py::text_or_empty(&it["name"]), py::text_or_empty(&it["id"]));
            match find(&folder, &name, &id) { Some(f) => gone.push(f), None => missing.push(if name.is_empty() { id } else { name }) }
        },
        (None, Some(names)) => for n in names {
            match n.as_str().filter(|n| plain(n)) { Some(n) => gone.push(n.into()), None => return no(400, format!("bad picture name: {}", py::repr(n))) }
        },
        _ => return no(400, "names must be a non-empty list"),
    }
    if gone.is_empty() { return Ok(json!({ "ok": true, "deleted": 0, "missing": missing }).into()) }
    let mut once = Vec::new();
    for g in gone { if !once.contains(&g) { once.push(g) } }
    let deleted = match remove(p, who, &once) { Ok(d) => d, Err(e) => return no(500, format!("They could not be deleted: {e}")) };
    if !deleted.is_empty() { logs.add("pictures", &format!("Deleted {} picture{}.", deleted.len(), if deleted.len() == 1 { "" } else { "s" }), None) }
    let mut left: Vec<_> = once.into_iter().filter(|n| !deleted.contains(n)).collect();
    left.append(&mut missing);
    Ok(json!({ "ok": true, "deleted": deleted.len(), "missing": left }).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbImage;

    fn folder(name: &str) -> Paths {
        let data = std::env::temp_dir().join(format!("gallery-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(data.join("config/pictures")).unwrap();
        Paths { data }
    }
    fn photo(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> { jpeg(&RgbImage::from_fn(w, h, |x, y| image::Rgb(f(x * 100 / w, y * 100 / h))), 90).unwrap() }

    #[test]
    fn names_in_their_order() {
        assert_eq!(["IMG_7.jpg", "IMG_007.PNG", "IMG_x.jpg", "IMG_.jpg", "img_3.jpg", "a.jpg", "IMG_-2.jpg"].map(numbered), [Some(7), Some(7), None, None, None, None, None]);
        let on = folder("order").data;
        for f in ["IMG_10.jpg", "IMG_2.GIF", "b.webp", "a.mp4", "IMG_1.txt", "IMG_1", ".jpg"] { fs::write(on.join(f), "x").unwrap(); }
        assert_eq!(names(&on), ["IMG_2.GIF", "IMG_10.jpg", "a.mp4", "b.webp"]);
        assert_eq!(["a.jpg", "", "..", ".", "../a.jpg", "a/b.jpg"].map(plain), [true, false, false, false, false, false]);
    }

    #[test]
    fn the_same_picture() {
        let slope = |x: u32, y: u32| [(x * 2) as u8, (y * 2) as u8, ((x * y) % 97 * 2) as u8];
        let of = |d: Vec<u8>| Look::of(&d).unwrap();
        let (a, small, other) = (of(photo(1600, 1200, slope)), of(photo(320, 240, slope)), of(photo(1600, 1200, |x, y| slope(100 - x, y))));
        assert!(a.same(&small) && small.same(&a) && !a.same(&other));
        assert!(!of(photo(80, 80, |_, _| [0; 3])).same(&of(photo(80, 80, |_, _| [255; 3]))), "both are flat");
        assert!(!a.same(&of(photo(1200, 1200, slope))), "another shape");
        assert!(Look::of(b"GIF says so").is_none());
        let kept = Facts::kept(&Facts { moving: true, seconds: 2.5, look: Some(a.clone()) }.write()).unwrap();
        assert!(kept.moving && kept.seconds == 2.5 && kept.look.unwrap().bits == a.bits);
    }

    #[test]
    fn an_id_stays_when_the_name_goes() {
        let p = folder("ids");
        let on = personas::pictures(&p, personas::DEFAULT);
        fs::create_dir_all(&on).unwrap();
        for i in 1..=4 { fs::write(on.join(format!("IMG_{i}.jpg")), format!("picture {i}")).unwrap(); }
        let ids = |again| { let mut v: Vec<_> = by_id(&on, again).iter().map(|(k, v)| (v.clone(), k.clone())).collect(); v.sort(); v };
        let before = ids(false);
        assert_eq!(remove(&p, personas::DEFAULT, &["IMG_2.jpg".into(), "gone.jpg".into()]).unwrap(), ["IMG_2.jpg"]);
        let after = ids(true);
        assert_eq!(after.iter().map(|a| &a.0[..]).collect::<Vec<_>>(), ["IMG_1.jpg", "IMG_2.jpg", "IMG_3.jpg"]);
        assert_eq!([&after[1].1, &after[2].1], [&before[2].1, &before[3].1]);
        assert_eq!(find(&on, "IMG_9.jpg", &before[3].1).as_deref(), Some("IMG_3.jpg"));
    }
}
