//! Models on Hugging Face: which files of a repo are the model itself, which size of it this computer can run, and what else
//! there is when none does.
use super::{machine::{self, GB, Machine, gb, need}, servers::TABLES, gguf::billions};
use crate::{http::{self, Trouble}, providers::strings, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{collections::BTreeSet, io, sync::LazyLock, time::Duration};
use tokio::sync::Mutex;

pub const SITE: &str = "https://huggingface.co";

macro_rules! re { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); } }
re!(TAG, r"(?i)[-_.]((?:I?Q\d(?:_[A-Z0-9]+)*)|BF16|F16|F32)\.gguf$");
// Never the model itself: the vision part, a draft, the data a quant was made with, one part of a split file. Nor the small
// speed-up file some repos keep beside it ("MTP/mtp-gemma-4-12b-it-Q8_0.gguf"), which is named as a draft is not. A model
// built with those heads in has MTP further along its name, and stays.
re!(NOT_MODEL, r"(?i)mmproj|projector|draft|imatrix|-of-\d{3,}|(?:^|/)(?:fast)?mtp[-_/]");
// Nor a LoRA, often in a folder of its own beside it, unless it says it is merged into the model.
re!(ADAPTER, r"(?i)(?:^|[^a-z])(?:q?lora|adapters?)(?:$|[^a-z])");
re!(NEXT, r#"<([^>]+)>\s*;\s*rel="?next"?"#);
re!(PACKED, r"(?i)(?:[-_.](?:gguf|i1|imatrix))+$");
re!(NOT_A_KIND, r"^(?:\d+|[a-z]?\d+[bm]|a\d+b|gguf|mtp|qat|draft|v\d+)$");

/// The sizes Hugging Face hands Ollama by name, the 4-bit ones in the order it prefers them.
static SIZES: LazyLock<Vec<String>> = LazyLock::new(|| strings(&TABLES["sizes"]));

/// Why Hugging Face gave nothing.
#[derive(Debug)]
pub enum Fail { Said(u16), Net(Trouble), Disk(io::Error) }

impl From<io::Error> for Fail { fn from(e: io::Error) -> Self { Fail::Disk(e) } }

impl Fail {
    /// In plain words.
    pub fn why(&self) -> String {
        match self {
            Fail::Said(401 | 403) => "Hugging Face won't hand that one out without signing in (it's gated).".into(),
            Fail::Said(404) => "Hugging Face doesn't have that file.".into(),
            Fail::Said(s) => format!("Hugging Face answered {s}."),
            Fail::Net(Trouble::Slow) => "Hugging Face stopped answering. Try again: it carries on from where it stopped.".into(),
            Fail::Net(Trouble::Broke(_)) => "The connection to Hugging Face kept dropping. Try again: it carries on from where it stopped.".into(),
            Fail::Net(Trouble::Unreachable(w)) if w.contains("lookup") || w.contains("dns") => "Couldn't reach Hugging Face. Is this computer online?".into(),
            Fail::Net(Trouble::Unreachable(w)) if ["Errno 104]", "Errno 54]", "10054", "10053", "eof"].iter().any(|n| w.contains(n)) => "The connection to Hugging Face kept dropping. Try again: it carries on from where it stopped.".into(),
            Fail::Net(e) => e.why(),
            Fail::Disk(e) if e.kind() == io::ErrorKind::StorageFull => "The disk is full.".into(),
            Fail::Disk(e) => py::os_error(e),
        }
    }
}

pub fn headers(accept: &str) -> Vec<(String, String)> { vec![("accept".into(), accept.into()), ("user-agent".into(), "LLMSelfbot".into())] }

/// Where an answer sends on to.
pub fn sent_on(a: &http::Response, from: &str) -> Option<String> {
    if !matches!(a.status().as_u16(), 301..=303 | 307 | 308) { return None }
    let to = a.headers().get("location")?.to_str().ok()?;
    // From the site itself to one of its own pages, or to a whole address.
    Some(if to.starts_with('/') { format!("{}{to}", &from[..from.find("://").and_then(|i| from[i + 3..].find('/').map(|n| i + 3 + n)).unwrap_or(from.len())]) } else { to.into() })
}

/// JSON, and where the next page of it is. The connection dropping is tried again after a moment; an answer it gives (a 400, a
/// 404) is not. A repo that was renamed answers with where it is now.
pub async fn get(url: &str, accept: &str, wait: u64, tries: u32) -> Result<(Value, String), Fail> {
    let wait = Duration::from_secs(wait);
    let mut n = 0;
    loop {
        n += 1;
        match once(url, accept, wait).await { Err(Fail::Net(e)) if n < tries && !matches!(e, Trouble::NotJson) => machine::nap(0.8 * n as f64).await, got => return got }
    }
}

async fn once(url: &str, accept: &str, wait: Duration) -> Result<(Value, String), Fail> {
    // One at a time, over the one connection that is kept open: from some computers about every other new one is cut as it
    // starts, worst on a few quick ones in a row. Once one is up, what goes over it is not.
    static ONE: Mutex<()> = Mutex::const_new(());
    let _one = ONE.lock().await;
    let mut at = url.to_string();
    for _ in 0..4 {
        let a = http::hub(&at, &headers(accept), wait).await.map_err(Fail::Net)?;
        match sent_on(&a, &at) { Some(to) if to.starts_with(&format!("{SITE}/")) => { let _ = http::whole(a, 1 << 20, wait).await; at = to; continue } _ => {} }
        if a.status().as_u16() != 200 { let s = a.status().as_u16(); let _ = http::whole(a, 1 << 20, wait).await; return Err(Fail::Said(s)) }
        let next = a.headers().get("link").and_then(|l| l.to_str().ok()).and_then(|l| NEXT.captures(l)).map_or(String::new(), |c| c[1].into());
        return Ok((http::whole(a, 32 << 20, wait).await.map_err(Fail::Net)?.json().map_err(Fail::Net)?, next));
    }
    Err(Fail::Said(307))
}

/// A file of a repo is on another host, which it is sent on to.
pub async fn follow(url: &str, headers: &[(String, String)], wait: Duration) -> Result<http::Response, Fail> {
    let mut at = url.to_string();
    for _ in 0..8 {
        let a = http::hub(&at, headers, wait).await.map_err(Fail::Net)?;
        match sent_on(&a, &at) { Some(to) => { let _ = http::whole(a, 1 << 20, wait).await; at = to } None => return Ok(a) }
    }
    Err(Fail::Said(310))
}

pub async fn api(path: &str, tries: u32) -> Result<Value, Fail> { Ok(get(&format!("{SITE}/{path}"), "application/json", 20, tries).await?.0) }

/// A file of a repo. `size` is in bytes, `tag` the size it is by name: "Q4_K_M".
#[derive(Clone, Debug, PartialEq)]
pub struct RepoFile { pub name: String, pub size: i64, pub tag: String }

impl RepoFile {
    /// Its name with no folder, whatever a system takes for one, and with no ending either.
    pub fn base(&self) -> &str { self.name.rsplit(['/', '\\', ':']).next().unwrap_or(&self.name) }
    pub fn stem(&self) -> &str { let b = self.base(); b.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or(b, |(s, _)| s) }
}

/// Tried six times: four in a row dropped as the app started, back when every connection went over IPv6.
pub async fn files(repo: &str) -> Result<Vec<RepoFile>, Fail> {
    let v = api(&format!("api/models/{repo}?blobs=true"), 6).await?;
    Ok(v["siblings"].as_array().into_iter().flatten().filter_map(|s| Some(RepoFile { name: s["rfilename"].as_str().filter(|n| !n.is_empty())?.into(), size: s["size"].as_i64().unwrap_or(0), tag: String::new() })).collect())
}

fn is_gguf(f: &RepoFile) -> bool { f.name.to_lowercase().ends_with(".gguf") }
/// The vision part of a model, by the name of its file.
pub fn is_vision(name: &str) -> bool { let n = name.to_lowercase(); n.contains("mmproj") || n.contains("projector") }
fn is_adapter(f: &RepoFile) -> bool { ADAPTER.is_match(&f.name) && !f.base().to_lowercase().contains("merge") }

/// The ones that are the model itself, in a size that can be asked for by name.
pub fn models(files: &[RepoFile]) -> Vec<RepoFile> {
    files.iter().filter(|f| is_gguf(f) && !NOT_MODEL.is_match(&f.name) && !is_adapter(f)).filter_map(|f| {
        let tag = TAG.captures(&f.name)?[1].to_uppercase();
        SIZES.contains(&tag).then(|| RepoFile { tag, ..f.clone() })
    }).collect()
}

/// Its vision part, when the repo has one: without it a model that can see answers a picture with an error. F16 first, which
/// every build reads, then the smallest.
pub fn vision(files: &[RepoFile]) -> Option<RepoFile> {
    files.iter().filter(|f| is_gguf(f) && is_vision(&f.name)).min_by_key(|f| {
        let n = f.name.to_lowercase();
        (["f16", "q8_0", "bf16", "f32"].iter().position(|p| ["-", "_", "."].iter().any(|c| n.ends_with(&format!("{c}{p}.gguf")))).unwrap_or(4), f.size)
    }).cloned()
}

/// The sizes of the model this computer can take, best first, or why it can take none. One fits when it goes on the disk with
/// 2 GB to spare and runs in the memory a model can have. Best is a 4-bit one, the usual balance of quality and speed; without
/// one that fits, the biggest that does.
pub fn choices(files: &[RepoFile], m: &Machine) -> Result<Vec<RepoFile>, String> {
    let all = models(files);
    let Some(small) = all.iter().min_by_key(|f| f.size) else { return Err("the repo has no file of it that Ollama can be given".into()) };
    let disk = m.free - 2 * GB;
    let four = |f: &RepoFile| f.tag.trim_start_matches('I').starts_with("Q4");
    let mut fits: Vec<RepoFile> = all.iter().filter(|f| f.size <= disk && m.runs(f.size)).cloned().collect();
    if fits.is_empty() {
        return Err(if small.size > disk { format!("its smallest size is {} and the disk has {} free", gb(small.size), gb(m.free.max(0))) }
            else { format!("its smallest size is {} and needs about {} of memory to run, more than the {} this computer can give it", gb(small.size), gb(need(small.size)), gb(m.budget())) })
    }
    fits.sort_by_key(|f| if four(f) { (0, SIZES.iter().position(|s| *s == f.tag).unwrap_or(99) as i64) } else { (1, -f.size) });
    Ok(fits)
}

fn model_layer(manifest: &Value) -> Option<i64> { manifest["layers"].as_array()?.iter().find(|l| l["mediaType"].as_str().is_some_and(|t| t.ends_with(".model"))).map(|l| l["size"].as_i64().unwrap_or(0)) }
fn close(a: i64, b: i64) -> bool { (a - b).abs() <= (b / 50).max(1) }
async fn manifest(repo: &str, tag: &str) -> Result<Value, Fail> { Ok(get(&format!("{SITE}/v2/{repo}/manifests/{tag}"), "application/vnd.docker.distribution.manifest.v2+json", 20, 4).await?.0) }

/// Whether Hugging Face hands Ollama that very file for that size.
pub async fn resolves(repo: &str, tag: &str, size: i64) -> bool { manifest(repo, tag).await.ok().and_then(|m| model_layer(&m)).is_some_and(|n| close(n, size)) }

/// The file to get, or why there is none. Ollama is handed a size by name, which Hugging Face has to resolve; llama.cpp
/// (`by_file`) is given the file itself.
pub async fn best(repo: &str, files: &[RepoFile], by_file: bool, m: &Machine) -> Result<RepoFile, String> {
    let picks = choices(files, m)?;
    if by_file { return Ok(picks.into_iter().next().expect("one that fits")) }
    for f in picks.into_iter().take(4) { if resolves(repo, &f.tag, f.size).await { return Ok(f) } }
    Err("HuggingFace would not hand over any size of it by name".into())
}

/// "org/repo" and "tag" of "hf.co/org/repo:tag", "latest" when it names none.
pub fn repo(model: &str) -> Option<(String, String)> {
    let name = model.trim();
    let cut = ["hf.co/", "huggingface.co/"].iter().find(|p| name.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)))?.len();
    let (repo, tag) = name[cut..].split_once(':').unwrap_or((&name[cut..], ""));
    (repo.matches('/').count() == 1).then(|| (repo.into(), if tag.is_empty() { "latest" } else { tag }.into()))
}

/// "org/repo" and "QUANT" from what was typed: org/repo, org/repo:Q4_K_M, hf.co/org/repo, a link.
pub fn typed(model: &str) -> Option<(String, String)> {
    let mut name = model.trim();
    for p in ["https://huggingface.co/", "http://huggingface.co/", "huggingface.co/", "hf.co/"] { if name.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)) { name = &name[p.len()..] } }
    let name = name.split('?').next().unwrap_or_default().trim_matches('/');
    let (repo, tag) = name.split_once(':').unwrap_or((name, ""));
    let mut parts = repo.split('/').filter(|p| !p.is_empty());
    let (org, name) = (parts.next()?, parts.next()?);
    Some((format!("{org}/{name}"), if tag.eq_ignore_ascii_case("latest") { String::new() } else { tag.to_uppercase() }))
}

/// What a download should ask Ollama for. A repo by its name alone is asked for as "latest", which is whatever Hugging Face
/// picks. When that is not one of the model's own files, the best size this computer has room for is asked for by name instead.
/// Anything else is left as typed.
pub async fn for_pull(name: &str, m: &Machine) -> Result<String, String> {
    let Some((repo, _)) = repo(name).filter(|(_, tag)| tag.eq_ignore_ascii_case("latest")) else { return Ok(name.into()) };
    // Not answering: Ollama will ask it itself.
    let Ok(files) = files(&repo).await else { return Ok(name.into()) };
    let Ok(said) = manifest(&repo, "latest").await else { return Ok(name.into()) };
    let size = model_layer(&said).unwrap_or(0);
    // Within a fiftieth of what it hands over.
    if models(&files).iter().any(|f| close(f.size, size)) { return Ok(name.into()) }
    match best(&repo, &files, false, m).await {
        Ok(f) => Ok(format!("hf.co/{repo}:{}", f.tag)),
        Err(why) => Err(format!("Its default file is not the model itself, and the model does not fit: {why}.")),
    }
}

/// The words of a repo's name that say what kind of model it is, with its size, version and packaging left out.
fn flavour(name: &str) -> BTreeSet<String> { name.to_lowercase().split(['-', '_', '.', ' ', '/']).filter(|w| !w.is_empty() && !NOT_A_KIND.is_match(w)).map(String::from).collect() }

/// Something else that fits. `by` is who put up a copy of the very same model, nobody for one of the same maker's.
#[derive(Clone, Debug, PartialEq)]
pub struct Alt { pub model: String, pub repo: String, pub tag: String, pub size: i64, pub label: String, pub by: String }

impl Alt { pub fn json(&self) -> Value { json!({ "model": self.model, "repo": self.repo, "tag": self.tag, "size": self.size, "label": self.label, "by": self.by }) } }

/// The maker's other models of the same kind that this computer has room for, and copies of this very model others put up in
/// sizes its maker has not, best first: the closest kind, then one in a 4-bit size, then the most parameters, then the one most
/// people use. The room on the disk of `m` counts what switching frees.
pub async fn alternatives(repo: &str, m: &Machine) -> Vec<Alt> {
    let Some((author, name)) = repo.split_once('/').filter(|(a, n)| !a.is_empty() && !n.is_empty()) else { return Vec::new() };
    let mut found: Vec<Value> = Vec::new();
    // Copies are named after the model, with "-GGUF" or the like on the end.
    for path in [format!("api/models?author={author}&limit=200"), format!("api/models?search={}&filter=gguf&limit=50", py::quote(&PACKED.replace(name, ""), "/"))] {
        // Tried longer than the files of one: one of these lost to a dropped connection loses every one of them.
        if let Ok(Value::Array(a)) = api(&path, 6).await { found.extend(a) }
    }
    let (mine, params) = (flavour(name), billions(name));
    let (mut near, mut seen) = (Vec::new(), BTreeSet::new());
    for v in &found {
        let id = Some(py::text_or_empty(&v["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| py::text_or_empty(&v["modelId"]));
        let Some((who, theirs)) = id.split_once('/').filter(|_| id != repo) else { continue };
        if !v.is_object() || !seen.insert(id.clone()) { continue }
        // Weights for other servers: nothing here runs them.
        if v["tags"].as_array().is_some_and(|t| !t.is_empty() && !t.contains(&"gguf".into())) { continue }
        let words = flavour(theirs);
        let (score, size, used) = (mine.intersection(&words).count(), billions(theirs), v["downloads"].as_i64().unwrap_or(0));
        if who == author { if score >= mine.len().saturating_sub(1).max(2) { near.push((score, size, id.clone(), String::new(), used)) } }
        // Someone else's: only this very model, every word of its name and its size, never one that looks like it.
        else if !mine.is_empty() && mine.is_subset(&words) && params != 0.0 && size == params { near.push((score, params, id.clone(), who.into(), used)) }
    }
    near.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
    let mut out = Vec::new();
    for (score, params, id, by, used) in near.into_iter().take(8) {
        let Some(f) = files(&id).await.ok().and_then(|f| choices(&f, m).ok()).and_then(|p| p.into_iter().next()) else { continue };
        let rank = (score, f.tag.trim_start_matches('I').starts_with("Q4"), params, used);
        out.push((rank, Alt { model: format!("hf.co/{id}:{}", f.tag), label: id.split_once('/').map_or(String::new(), |(_, n)| n.into()), repo: id, tag: f.tag, size: f.size, by }));
    }
    out.sort_by(|(a, _), (b, _)| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.total_cmp(&a.2)).then(b.3.cmp(&a.3)));
    out.into_iter().map(|(_, a)| a).collect()
}

/// The repo a llama.cpp model came from, found by its name.
pub async fn by_name(model: &str) -> Option<String> {
    static ENDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.*?)[-_.](?:(?:I?Q\d(?:_[A-Z0-9]+)*)|BF16|F16|F32)$").unwrap());
    let name = ENDS.captures(model).map_or(model.to_string(), |c| c[1].into());
    if name.is_empty() { return None }
    let (v, _) = get(&format!("{SITE}/api/models?search={}&limit=10", py::quote(&name, "/")), "application/json", 10, 4).await.ok()?;
    v.as_array()?.iter().map(|i| Some(py::text_or_empty(&i["id"])).filter(|i| !i.is_empty()).unwrap_or_else(|| py::text_or_empty(&i["modelId"])))
        .find(|id| { let n = id.split_once('/').map_or(&**id, |(_, n)| n).to_lowercase(); n.strip_suffix("-gguf").unwrap_or(&n) == name.to_lowercase() })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn of(all: &[(&str, i64)]) -> Vec<RepoFile> { all.iter().map(|(n, s)| RepoFile { name: n.to_string(), size: s * GB, tag: String::new() }).collect() }
    fn tags(f: &[RepoFile]) -> Vec<&str> { f.iter().map(|f| &*f.tag).collect() }

    #[test]
    fn only_the_model_itself() {
        let f = of(&[("M-Q4_K_M.gguf", 1), ("sub/M.iq4_xs.gguf", 1), ("M-f16.GGUF", 1), ("mmproj-M-f16.gguf", 1), ("M-draft-Q8_0.gguf", 1), ("M-Q4_K_P.gguf", 1), ("M.gguf", 1), ("M-Q8_0-00001-of-00002.gguf", 1),
            ("MTP/mtp-M-Q8_0.gguf", 1), ("Qwen-MTP-Q5_K_M.gguf", 1), ("lora/M-LoRA-r320-F16.gguf", 1), ("M-qlora-merged-Q6_K.gguf", 1), ("Florax-Q8_0.gguf", 1), ("readme.md", 1)]);
        assert_eq!(tags(&models(&f)), ["Q4_K_M", "IQ4_XS", "F16", "Q5_K_M", "Q6_K", "Q8_0"]);
        assert_eq!(vision(&f).unwrap().name, "mmproj-M-f16.gguf");
        assert_eq!(vision(&of(&[("a-mmproj-f32.gguf", 1), ("b-mmproj-x.gguf", 0), ("c-mmproj.Q8_0.gguf", 3)])).unwrap().name, "c-mmproj.Q8_0.gguf");
        assert_eq!((f[1].base(), f[1].stem()), ("M.iq4_xs.gguf", "M.iq4_xs"));
    }
    #[test]
    fn the_best_that_fits() {
        let m = Machine { ram: 16 * GB, vram: 0, free: 100 * GB };
        let f = of(&[("M-Q8_0.gguf", 30), ("M-Q5_K_M.gguf", 5), ("M-Q4_0.gguf", 4), ("M-Q4_K_S.gguf", 4), ("M-Q2_K.gguf", 2), ("M-IQ4_XS.gguf", 3)]);
        assert_eq!(tags(&choices(&f, &m).unwrap()), ["Q4_K_S", "IQ4_XS", "Q4_0", "Q5_K_M", "Q2_K"]);
        assert_eq!(choices(&f, &Machine { free: GB, ..m }).unwrap_err(), "its smallest size is 2.0 GB and the disk has 1.0 GB free");
        assert_eq!(choices(&f[..1], &m).unwrap_err(), "its smallest size is 30.0 GB and needs about 34.5 GB of memory to run, more than the 8.0 GB this computer can give it");
        assert_eq!(choices(&[], &m).unwrap_err(), "the repo has no file of it that Ollama can be given");
    }
    #[test]
    fn names() {
        let t = |s: &str| typed(s).map(|(a, b)| format!("{a}|{b}"));
        assert_eq!((t(" https://huggingface.co/a/b/tree/main?x=1 ").unwrap(), t("HF.co/a/b:q4_k_m").unwrap(), t("a/b:latest").unwrap(), t("llama3:8b"), t("é/")), ("a/b|".into(), "a/b|Q4_K_M".into(), "a/b|".into(), None, None));
        assert_eq!((repo("hf.co/a/b"), repo("HuggingFace.co/a/b:Q8_0"), repo("hf.co/a"), repo("a/b")), (Some(("a/b".into(), "latest".into())), Some(("a/b".into(), "Q8_0".into())), None, None));
        assert_eq!(flavour("Qwen3.6-27B-Uncensored_Aggressive-v2.1-GGUF").into_iter().collect::<Vec<_>>(), ["aggressive", "qwen3", "uncensored"]);
        assert_eq!(PACKED.replace("Humanlike-27B-i1-GGUF", ""), "Humanlike-27B");
    }
    #[test]
    fn why_there_was_nothing() {
        let w = |e| Fail::Net(e).why();
        assert!(w(Trouble::Unreachable("failed to lookup address information: x".into())).contains("online") && w(Trouble::Unreachable("[WinError 10054] x".into())).contains("dropping") && w(Trouble::Slow).contains("stopped"));
        assert_eq!((w(Trouble::Unreachable("[Errno 111] Connection refused".into())), Fail::Said(503).why(), Fail::Disk(io::ErrorKind::StorageFull.into()).why()), ("[Errno 111] Connection refused".into(), "Hugging Face answered 503.".into(), "The disk is full.".into()));
    }
}
