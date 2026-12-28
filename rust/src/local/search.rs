//! Finding a model on Hugging Face, for the search under Settings, Models: what its own search gives, with how each would do on
//! this computer, the sizes one comes in, and the picture of whoever made it. Only what these servers can run and talk with is
//! shown: the voices, images and music that also come as GGUF would download fine and then answer nothing.
//!
//! A list is kept on the disk, so the page has one at once, even the first time after a restart, with a new look behind it. The
//! pictures come a few side by side, and the page asks which are in: a request for each that waited its turn would hold one of the
//! six connections a browser has.
use super::{Here, gguf::billions, hub::{self, Fail, SITE}, lock, machine::{self, Machine, nap}, pulls::machine_for_ollama};
use crate::{clock, http, models::aside, paths::write_whole, py, web::unescape};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashMap, HashSet, VecDeque}, fs::{self, File}, io::Write, path::PathBuf, sync::{Arc, LazyLock, Mutex}, time::{Duration, SystemTime, UNIX_EPOCH}};

const SORTS: [(&str, &str); 3] = [("popular", "downloads"), ("trending", "trendingScore"), ("new", "createdAt")];
/// What a model is, by its tags there.
const KINDS: [(&str, (&str, &str)); 5] = [("sees", ("pipeline_tag", "image-text-to-text")), ("code", ("filter", "code")), ("reasoning", ("filter", "reasoning")), ("roleplay", ("filter", "roleplay")), ("uncensored", ("filter", "uncensored"))];
/// The fewest weights and the most, and Hugging Face's own range. That lets in repos it has no count for, so the size each one's
/// name says decides too.
const SIZES: [(&str, (i64, i64, &str)); 4] = [("small", (0, 4_000_000_000, "min:0,max:4B")), ("medium", (4_000_000_000, 14_000_000_000, "min:4B,max:14B")), ("large", (14_000_000_000, 40_000_000_000, "min:14B,max:40B")), ("huge", (40_000_000_000, i64::MAX, "min:40B"))];
const FIELDS: [&str; 7] = ["author", "downloads", "likes", "lastModified", "gguf", "pipeline_tag", "gated"];
/// A page's worth and more: it can narrow them to what fits, which on a small computer is about one in four.
const LOOK_AT: usize = 60;
const KEEP: f64 = 600.0;
const KEEP_PICTURE: f64 = 14.0 * 86400.0;
const BIGGEST_PICTURE: usize = 2 << 20;
/// How many pictures are fetched at once, and how often one is tried before it is left for ten minutes.
const FETCHERS: usize = 6;
const TRIES: u32 = 5;
const WAIT: Duration = Duration::from_secs(12);

/// When it was asked, the rows, and where the next batch is.
#[derive(Clone)]
struct List { at: f64, rows: Arc<Vec<Value>>, next: String }
/// What was typed, the order, the kind, the size and the batch.
type Key = (String, &'static str, String, String, String);

#[derive(Default)]
pub struct Search { lists: Mutex<HashMap<Key, List>>, looking: Mutex<HashSet<&'static str>>, faces: Mutex<Faces> }
#[derive(Default)]
struct Faces { wanted: VecDeque<String>, coming: HashSet<String>, failed: HashMap<String, u32>, left: HashMap<String, f64>, fetchers: usize }

fn pick<T: Copy>(all: &[(&'static str, T)], name: &str) -> Option<T> { all.iter().find(|(n, _)| *n == name).map(|(_, v)| *v) }
fn author(a: &str) -> bool { a.len() <= 96 && a.starts_with(|c: char| c.is_ascii_alphanumeric()) && a.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) }

/// How many weights it has: what its name says before what its first file says, which can be its vision part or a sliver of it.
fn weights(name: &str, gguf: &Value) -> i64 {
    let said = billions(name);
    if said > 0.0 { (said * 1e9) as i64 } else if gguf["architecture"] == "clip" { 0 } else { gguf["total"].as_f64().map_or(0, |n| n as i64).max(0) }
}

/// "fits" in the usual size, "tight" only in the smallest, "big" in none, "" when either is not known.
fn fit(weights: i64, m: &Machine) -> &'static str {
    if weights == 0 || m.budget() == 0 { return "" }
    // Bytes a weight, about: in the usual size, and in the smallest.
    let of = |bytes: f64| m.runs((weights as f64 * bytes) as i64);
    if of(0.63) { "fits" } else if of(0.42) { "tight" } else { "big" }
}

/// One found, as the page draws it. None: gated, or not something that writes.
fn row(v: &Value) -> Option<Value> {
    // With no word on what it does, its architecture says.
    static WRITES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(llama|qwen|gemma|phi|mistral|mixtral|deepseek|gpt|granite|command|cohere|falcon|olmo|exaone|hunyuan|lfm|minimax|smol|glm|chatglm|kimi|yi|baichuan|internlm|starcoder|stablelm|rwkv|mpt|jais|nemotron|ernie|solar|aya|laguna|orion|bloom)").unwrap());
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[-_. ]?gguf$").unwrap());
    let repo = v["id"].as_str()?;
    let (who, name) = repo.split_once('/').filter(|(who, n)| author(who) && !n.contains('/'))?;
    if ["gated", "private", "disabled"].iter().any(|k| py::truthy(&v[*k])) { return None }
    let (tag, gguf) = (py::text_or_empty(&v["pipeline_tag"]), &v["gguf"]);
    let sees = matches!(&*tag, "image-text-to-text" | "any-to-any");
    if !sees && !matches!(&*tag, "text-generation" | "conversational" | "text2text-generation") && (!tag.is_empty() || !WRITES.is_match(gguf["architecture"].as_str().unwrap_or_default())) { return None }
    let short = END.replace(name, "");
    Some(json!({ "repo": repo, "name": if short.is_empty() { name } else { &short }, "author": who, "downloads": v["downloads"].as_i64().unwrap_or(0), "likes": v["likes"].as_i64().unwrap_or(0),
        "updated": v["lastModified"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map_or(0.0, |t| t.timestamp_millis() as f64 / 1000.0), "weights": weights(name, gguf), "sees": sees }))
}

/// A name and a value as they go in an address.
fn pair((k, v): (&str, &str)) -> String { let q = |s: &str| py::quote(s, "").replace("%20", "+"); format!("{}={}", q(k), q(v)) }

/// What Hugging Face's own words for an address say the next batch is.
fn cursor(next: &str) -> String { next.split_once('?').and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("cursor="))).map(|c| unescape(c.split('#').next().unwrap_or(c))).unwrap_or_default() }

impl Here {
    fn list_file(&self, order: &str) -> PathBuf { self.paths.data.join("cache").join("hf_lists").join(format!("{order}.json")) }

    /// What was popular (or trending, or new) when it was last asked.
    async fn kept_list(&self, order: &'static str) -> Option<List> {
        let key = (String::new(), order, String::new(), String::new(), String::new());
        if let Some(l) = lock(&self.search.lists).get(&key) { return Some(l.clone()) }
        let f = self.list_file(order);
        let v: Value = aside(move || Ok(fs::read(f).ok().and_then(|t| serde_json::from_slice(&t).ok()))).await.ok()??;
        let l = List { at: v["at"].as_f64()?, rows: Arc::new(v["rows"].as_array()?.iter().filter(|r| py::truthy(&r["repo"])).cloned().collect()), next: py::text_or_empty(&v["next"]) };
        Some(lock(&self.search.lists).entry(key).or_insert(l).clone())
    }

    /// Hugging Face asked, and what it said kept.
    async fn look(&self, text: &str, key: Key) -> Result<List, Fail> {
        let (_, order, kind, size, after) = &key;
        let limit = LOOK_AT.to_string();
        let mut ask = vec![("filter", "gguf"), ("sort", order), ("direction", "-1"), ("limit", &*limit)];
        ask.extend(pick(&KINDS, kind));
        let range = pick(&SIZES, size);
        ask.extend(range.map(|r| ("num_parameters", r.2)));
        ask.extend(FIELDS.map(|f| ("expand[]", f)));
        if !text.is_empty() { ask.push(("search", text)) }
        if !after.is_empty() { ask.push(("cursor", after)) }
        let (found, next) = hub::get(&format!("{SITE}/api/models?{}", ask.into_iter().map(pair).collect::<Vec<_>>().join("&")), "application/json", 15, 6).await?;
        let rows: Vec<Value> = found.as_array().into_iter().flatten().filter_map(row).filter(|r| range.is_none_or(|(low, high, _)| r["weights"].as_i64().is_some_and(|w| w > 0 && w >= low && w <= high))).collect();
        let l = List { at: clock::now(), rows: Arc::new(rows), next: cursor(&next) };
        let plain = [text, kind, size, after].iter().all(|s| s.is_empty());
        if plain {
            // Only a head start for next time.
            let (f, v) = (self.list_file(order), json!({ "at": l.at, "rows": *l.rows, "next": l.next }));
            let _ = aside(move || { let _ = write_whole(&f, v.to_string()); Ok(()) }).await;
        }
        let mut lists = lock(&self.search.lists);
        if lists.len() >= 64 && let Some(old) = lists.iter().min_by(|a, b| a.1.at.total_cmp(&b.1.at)).map(|(k, _)| k.clone()) { lists.remove(&old); }
        lists.insert(key, l.clone());
        Ok(l)
    }

    /// New looks at these lists behind what was just answered, and at the pictures of what would be shown of them: the other orders
    /// are one press away.
    fn look_behind(self: &Arc<Self>, orders: Vec<&'static str>) {
        let orders: Vec<_> = { let mut on = lock(&self.search.looking); orders.into_iter().filter(|o| on.insert(o)).collect() };
        if orders.is_empty() { return }
        let h = self.clone();
        tokio::spawn(async move {
            for o in orders {
                if let Ok(l) = h.look("", (String::new(), o, String::new(), String::new(), String::new())).await {
                    let m = this_one().await;
                    let first: Vec<String> = l.rows.iter().filter(|r| fit(r["weights"].as_i64().unwrap_or(0), &m) != "big").take(12).filter_map(|r| r["author"].as_str().map(String::from)).collect();
                    h.pictures(first, true).await;
                }
                lock(&h.search.looking).remove(o);
            }
        });
    }

    /// What Hugging Face has for that, the most downloaded first unless asked otherwise, and with nothing typed what is popular.
    /// Stale: it is what was found last time, with a new look behind it, so the page has something and asks again in a moment.
    pub async fn search(self: &Arc<Self>, typed: &str, sort: &str, kind: &str, size: &str, after: &str) -> Value {
        let text = py::one_spaced(typed);
        let text = py::cut(&text, 80);
        // A link or a repo's whole name is searched for as that name.
        let text = hub::typed(text).map_or_else(|| text.to_string(), |(r, _)| r);
        let order = pick(&SORTS, sort).unwrap_or(SORTS[0].1);
        let known = |all: bool, s: &str| if all { s.to_string() } else { String::new() };
        let after: String = after.chars().filter(|c| c.is_alphanumeric() || "_=+/-".contains(*c)).take(2000).collect();
        let (kind, size) = (known(pick(&KINDS, kind).is_some(), kind), known(pick(&SIZES, size).is_some(), size));
        let plain = text.is_empty() && kind.is_empty() && size.is_empty() && after.is_empty();
        let key: Key = (text.to_lowercase(), order, kind, size, after);
        let held = if plain { self.kept_list(order).await } else { lock(&self.search.lists).get(&key).cloned() };
        let new = |l: &List| clock::now() - l.at < KEEP;
        let stale = plain && held.as_ref().is_some_and(|l| !new(l));
        let l = match held {
            Some(l) if stale || new(&l) => l,
            // Kept from before is better than nothing while it won't answer.
            held => match self.look(&text, key).await { Ok(l) => l, Err(_) => match held { Some(l) => l, None => return json!({ "ok": false, "reason": "Hugging Face did not answer. Try again." }) } },
        };
        if plain {
            let mut behind = Vec::new();
            for (_, o) in SORTS { if if o == order { stale } else { self.kept_list(o).await.is_none_or(|l| !new(&l)) } { behind.push(o) } }
            self.look_behind(behind);
        }
        let m = this_one().await;
        let rows: Vec<Value> = l.rows.iter().map(|r| { let mut r = r.clone(); r["fit"] = fit(r["weights"].as_i64().unwrap_or(0), &m).into(); r }).collect();
        json!({ "ok": true, "results": rows, "room": m.budget(), "stale": stale, "next": l.next })
    }

    /// The sizes a repo comes in, the smallest first: whether each fits, whether it is here, and which would be picked.
    pub async fn repo_sizes(&self, typed: &str, kind: &str) -> Value {
        let not = |why: String| json!({ "ok": false, "reason": why });
        let Some((repo, _)) = hub::typed(typed) else { return not("That is not a Hugging Face repo.".into()) };
        let files = match hub::files(&repo).await { Ok(f) => f, Err(e @ Fail::Said(_)) => return not(e.why()), Err(_) => return not("Hugging Face did not answer. Try again.".into()) };
        let (file, Ok(folder)) = (kind == "file", self.folder()) else { return not("The app's models folder can't be opened.".into()) };
        let vision = hub::vision(&files);
        let mut m = if file { Machine::now(&folder).await } else { machine_for_ollama().await };
        m.free -= vision.as_ref().map_or(0, |v| v.size);
        let (picks, why) = match hub::choices(&files, &m) { Ok(p) => (p, String::new()), Err(why) => (Vec::new(), why) };
        let mut all = hub::models(&files);
        all.sort_by_key(|f| f.size);
        let mut seen = BTreeSet::new();
        let rows = all.into_iter().filter(|f| seen.insert(f.tag.clone())).map(|f| json!({ "tag": f.tag, "size": f.size, "fits": picks.iter().any(|p| p.tag == f.tag), "best": picks.first().is_some_and(|p| p.tag == f.tag),
            "have": file && (folder.join(f.base()).is_file() || folder.join(f.stem()).join(f.base()).is_file()) })).collect::<Vec<_>>();
        json!({ "ok": true, "repo": repo, "sizes": rows, "sees": vision.is_some(), "why": why })
    }

    // ── The pictures of whoever made them ──

    fn faces(&self) -> PathBuf { self.paths.data.join("cache").join("hf_pictures") }

    /// Every maker on the disk, with one look at the folder: the ending of the file, which is "none" for one written down as having
    /// no picture, and whether it is recent. A letter goes in front: "CON" and "NUL" are makers' names too, and Windows will not have
    /// those as files.
    fn on_disk(&self) -> HashMap<String, (String, bool)> {
        let now = clock::now();
        fs::read_dir(self.faces()).into_iter().flatten().flatten().filter_map(|f| {
            let n = f.file_name().into_string().ok()?;
            let (who, end) = n.strip_prefix("a_")?.rsplit_once('.')?;
            let at = f.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
            (end != "tmp").then(|| (who.to_string(), (end.to_string(), now - at < KEEP_PICTURE)))
        }).collect()
    }

    /// Which of these are in, and how many the page is waiting for. The rest are fetched behind this, what a page waits for ahead of
    /// what is only fetched in case (`later`).
    pub async fn pictures(self: &Arc<Self>, who: Vec<String>, later: bool) -> Value {
        let h = self.clone();
        let kept = aside(move || Ok(h.on_disk())).await.unwrap_or_default();
        let (mut ready, mut waiting) = (Vec::new(), 0);
        let mut f = lock(&self.search.faces);
        for a in who.into_iter().filter(|a| author(a)).collect::<BTreeSet<_>>() {
            let had = kept.get(&a);
            if had.is_some_and(|(end, _)| end != "none") { ready.push(a.clone()) }
            if had.is_some_and(|(_, recent)| *recent) { continue }
            if f.failed.get(&a).is_some_and(|n| *n >= TRIES) {
                if f.left.get(&a).is_some_and(|at| clock::now() - at < KEEP) { continue }
                f.failed.remove(&a);
            }
            waiting += usize::from(had.is_none());
            if f.coming.contains(&a) { continue }
            if !later { f.wanted.retain(|w| *w != a); f.wanted.push_front(a) } else if !f.wanted.contains(&a) { f.wanted.push_back(a) }
        }
        for _ in 0..FETCHERS.saturating_sub(f.fetchers).min(f.wanted.len()) { f.fetchers += 1; let h = self.clone(); tokio::spawn(async move { h.fetch_faces().await }); }
        json!({ "ready": ready, "waiting": waiting })
    }

    /// Until none are left. One that failed goes to the back of the line, a few times.
    async fn fetch_faces(self: Arc<Self>) {
        loop {
            let who = { let mut f = lock(&self.search.faces); let Some(a) = f.wanted.pop_front() else { f.fetchers -= 1; return }; f.coming.insert(a.clone()); a };
            let done = self.fetch_face(&who).await.is_ok();
            {
                let mut f = lock(&self.search.faces);
                f.coming.remove(&who);
                if !done {
                    let n = f.failed.entry(who.clone()).or_insert(0);
                    *n += 1;
                    if *n < TRIES { f.wanted.push_back(who) } else { f.left.insert(who, clock::now()); }
                }
            }
            if !done { nap(0.4).await }
        }
    }

    /// Fetched and kept, or written down as having none.
    async fn fetch_face(self: &Arc<Self>, who: &str) -> Result<(), Fail> {
        let (data, end) = match face_at(who).await? { Some(url) => face(&url).await?.unwrap_or_default(), None => Default::default() };
        let (h, who) = (self.clone(), who.to_string());
        aside(move || {
            let end = if end.is_empty() { "none" } else { end };
            let old = h.on_disk().remove(&who).map(|(e, _)| e);
            let (to, new) = (h.faces().join(format!("a_{who}.{end}")), h.faces().join(format!("a_{who}.{end}.tmp")));
            let done = fs::create_dir_all(h.faces()).and_then(|_| File::create(&new)).and_then(|mut f| { f.write_all(&data)?; f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs_f64(clock::now())) }).and_then(|_| fs::rename(&new, to));
            if done.is_ok() && let Some(o) = old.filter(|o| o != end) { let _ = fs::remove_file(h.faces().join(format!("a_{who}.{o}"))); }
            Ok(done.map_err(Fail::Disk))
        }).await.unwrap_or(Err(Fail::Said(0)))
    }

    /// The picture of a maker, when it is in, and what kind of picture it is.
    pub fn picture(&self, who: &str) -> Option<(&'static str, Vec<u8>)> {
        if !author(who) { return None }
        PICTURES.iter().find_map(|(kind, end)| Some((*kind, fs::read(self.faces().join(format!("a_{who}.{end}"))).ok()?)))
    }
}

/// No SVG: it can carry a script, and these are served from the panel's own address.
const PICTURES: [(&str, &str); 4] = [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif")];

/// The memory a model can run in here.
async fn this_one() -> Machine { let (ram, vram) = machine::memory().await; Machine { ram, vram, free: 0 } }

/// Where a maker's picture is, or nowhere. Only "there is no such one" goes on to the other kind of maker: a busy server says nothing
/// about them, and taking that for no picture would keep the letter for two weeks.
async fn face_at(who: &str) -> Result<Option<String>, Fail> {
    for kind in ["organizations", "users"] {
        let mut at = format!("{SITE}/api/{kind}/{who}/avatar");
        let mut a = http::hub(&at, &hub::headers("application/json"), WAIT).await.map_err(Fail::Net)?;
        for _ in 0..2 {
            let Some(to) = hub::sent_on(&a, &at).filter(|t| t.starts_with(&format!("{SITE}/"))) else { break };
            let _ = http::whole(a, 1 << 20, WAIT).await;
            at = to;
            a = http::hub(&at, &hub::headers("application/json"), WAIT).await.map_err(Fail::Net)?;
        }
        let got = http::whole(a, 1 << 20, WAIT).await.map_err(Fail::Net)?;
        if matches!(got.status, 401 | 404) { continue }
        if got.status != 200 { return Err(Fail::Said(got.status)) }
        let url = py::text_or_empty(&got.json().map_err(Fail::Net)?["avatarUrl"]);
        if !url.is_empty() { return Ok(Some(if url.starts_with('/') { format!("{SITE}{url}") } else { url })) }
    }
    Ok(None)
}

/// A picture of a sensible size and its ending, from Hugging Face and nowhere else.
async fn face(url: &str) -> Result<Option<(Vec<u8>, &'static str)>, Fail> {
    let host = url.strip_prefix("https://").and_then(|u| u.split(['/', '?', '#']).next()).unwrap_or_default();
    if !["huggingface.co", "cdn-avatars.huggingface.co", "aeiljuispo.cloudimg.io"].contains(&host) { return Ok(None) }
    let mut a = http::hub(url, &hub::headers("image/*"), WAIT).await.map_err(Fail::Net)?;
    let kind = a.headers().get("content-type").and_then(|t| t.to_str().ok()).and_then(|t| t.split(';').next()).unwrap_or_default().trim().to_lowercase();
    let Some((_, end)) = PICTURES.iter().find(|(k, _)| *k == kind).filter(|_| a.status().as_u16() == 200) else { return Ok(None) };
    let mut data = Vec::new();
    while let Some(p) = http::piece(&mut a, WAIT).await.map_err(Fail::Net)? { data.extend_from_slice(p.as_ref()); if data.len() > BIGGEST_PICTURE { return Ok(None) } }
    Ok(Some((data, end)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_shown() {
        let r = row(&json!({ "id": "me/Tiny-4B-it-GGUF", "pipeline_tag": "text-generation", "downloads": 5, "gguf": { "total": 9 }, "lastModified": "2026-12-01T10:00:00.500Z" })).unwrap();
        assert_eq!((&r["name"], &r["weights"], &r["updated"], &r["sees"]), (&json!("Tiny-4B-it"), &json!(4_000_000_000i64), &json!(1796119200.5), &json!(false)));
        let no = |v: Value| row(&v).is_none();
        assert!(no(json!({ "id": "a/b", "pipeline_tag": "text-to-speech" })) && no(json!({ "id": "a/b/c", "pipeline_tag": "text-generation" })) && no(json!({ "id": "a/b", "pipeline_tag": "text-generation", "gated": "auto" })) && no(json!({ "id": ".a/b", "pipeline_tag": "text-generation" })));
        assert!(no(json!({ "id": "a/b", "gguf": { "architecture": "clip" } })) && !no(json!({ "id": "a/GGUF", "gguf": { "architecture": "Qwen3" } })));
        assert_eq!(row(&json!({ "id": "a/GGUF", "gguf": { "architecture": "Qwen3" } })).unwrap()["name"], "GGUF");
    }
    #[test]
    fn how_it_would_do() {
        let m = Machine { ram: 16 << 30, vram: 0, free: 0 };
        assert_eq!([4, 12, 27, 0].map(|b| fit(b * 1_000_000_000, &m)), ["fits", "tight", "big", ""]);
        assert_eq!(fit(1, &Machine { ram: 0, ..m }), "");
    }
    #[test]
    fn addresses() {
        assert_eq!((pair(("expand[]", "a b:é")), cursor("https://x/y?a=1&cursor=ab%3D%3D&b=2"), cursor("")), ("expand%5B%5D=a+b%3A%C3%A9".into(), "ab==".into(), String::new()));
    }
}
