//! /api/local/..., and this computer's part of /api/providers (app/web/routes/local_routes.py).
use super::{Here, files::{Part, Writer}, servers::{self, Gets, can_start, known, name, page}};
use crate::{http::{self, Body, Trouble}, models::{aside, known as settings}, providers::{local_url, refusal}, py, reply::{Answer, Done, No, no}, web::value};
use axum::{body::Body as Sent, http::{HeaderMap, StatusCode, header}, response::{IntoResponse, Response}};
use http_body_util::BodyExt;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc, time::{Duration, Instant}};

/// What a page asked, once its body is read.
pub struct Asked { pub body: Value, pub query: String }

impl Asked {
    fn text(&self, k: &str) -> String { py::text_or_empty(&self.body[k]).trim().to_string() }
    fn model(&self) -> Result<String, No> { let m = self.text("model"); if m.is_empty() { no(400, "model required") } else { Ok(m) } }
    fn of(&self, k: &str, none: &str) -> String { value(&self.query, k).unwrap_or_else(|| none.into()) }
}

/// The routes that take a file in, or give one out, are not here: import() and picture().
pub fn has(post: bool, what: &[&str]) -> bool {
    match what {
        ["detect" | "status"] | ["pull", "status"] | ["start", "status"] | ["hf", "search" | "sizes" | "pictures"] => !post,
        ["probe" | "pull" | "delete" | "forget" | "start" | "restart" | "open-folder" | "reveal"] | ["pull", "cancel" | "unqueue"] | ["fix", "use-alt"] => post,
        _ => false,
    }
}

/// These may come with no body, or with one that is no JSON.
pub fn bare(what: &[&str]) -> bool { !matches!(what, ["probe" | "pull" | "delete" | "forget" | "reveal"] | ["pull", "unqueue"]) }

const NOT_THERE: &str = "That server does not have this model";

pub async fn route(h: Arc<Here>, what: Vec<String>, a: Asked) -> Answer {
    let what: Vec<&str> = what.iter().map(|s| &**s).collect();
    let l = h.set().await?;
    // The server that is meant: the one named, else the one the app is set to use.
    let base = || Some(a.text("base_url")).filter(|b| !b.is_empty()).unwrap_or_else(|| l.base_url.clone());
    Ok(match what[..] {
        ["detect"] => {
            let mut all = h.detect().await;
            for s in &mut all { let id = py::text(&s["id"]); s["pages"] = pages(s["models"].as_array().into_iter().flatten().filter_map(Value::as_str), &id) }
            json!({ "servers": all, "settings": l.json() })
        }
        ["status"] => h.status(&l).await?,
        ["fix", "use-alt"] => match h.use_alt(l.base_url) { Ok(()) => json!({ "ok": true }), Err(why) => return no(409, why) },
        ["probe"] => {
            let url = a.text("base_url");
            if url.is_empty() { return no(400, "base_url required") }
            // The key being typed beside it, when there is one, else the saved one.
            let key = a.body["api_key"].as_str().map_or(l.api_key, |k| k.trim().into());
            let p = h.probe(&url, 5.0, &key).await;
            let id = h.who(&url, &p, &key).await;
            let mut v = json!({ "base_url": local_url(&url) });
            if let Value::Object(m) = p.json() { for (k, x) in m { v[k] = x } }
            v["server"] = id.into();
            v["server_name"] = name(id).into();
            v["pages"] = pages(p.models.iter().map(|m| &**m), id);
            v
        }
        ["pull"] => {
            let (model, base) = (a.model()?, base());
            if h.gets(&base).await == Gets::ByHand { return no(400, "That server cannot be given models from here: load one in its own app.") }
            match h.start_pull(&model, &base, false).await { Ok(v) => v, Err(why) => return no(409, why) }
        }
        ["pull", "status"] => h.pull_status(),
        ["pull", "cancel"] => h.cancel_pull(),
        ["pull", "unqueue"] => json!({ "ok": h.unqueue(&a.model()?) }),
        ["delete"] => {
            let (model, base) = (a.model()?, base());
            match servers::ollama(&base).await {
                None if h.gets(&base).await != Gets::File => return no(400, "Only Ollama and llama.cpp can remove models from here."),
                // llama.cpp: a model the app downloaded is a file in its models folder.
                None => if let Err(why) = h.delete_file_model(&model, &base).await { return no(404, why) },
                Some(all) if !all.contains_key(&model) => return no(404, NOT_THERE),
                Some(_) => if let Err(why) = h.delete_model(&model, &base).await { return no(502, why) },
            }
            // Gone from the server, gone from the settings: the jobs that used it go back to what they had besides it.
            json!({ "ok": true, "unused": h.drop_model(&model).await? })
        }
        ["forget"] => {
            // Settings that name models this computer does not have, removed some other way. Only one the server really has not got.
            let names: Vec<String> = a.body["models"].as_array().into_iter().flatten().map(|m| py::text(m).trim().to_string()).filter(|m| !m.is_empty()).collect();
            if names.is_empty() { return no(400, "models required") }
            let p = h.probe(&l.base_url, 4.0, &l.api_key).await;
            if !p.ok { return no(409, "The local server is not answering, so it can't say what it has.") }
            let gone: Vec<String> = names.into_iter().filter(|m| !p.models.contains(m)).collect();
            let mut jobs: Vec<String> = Vec::new();
            for m in &gone { for j in h.drop_model(m).await? { if !jobs.contains(&j) { jobs.push(j) } } }
            json!({ "ok": true, "forgotten": gone, "unused": jobs })
        }
        ["start"] => h.start_server(&a.text("server"), &base()).await,
        ["start", "status"] => h.starting(),
        ["restart"] => h.restart_all(&l.base_url).await,
        ["open-folder"] => {
            let to = match h.models_folder(&base()) { Ok(d) => d, Err(e) => return no(500, format!("Could not open the folder: {}", py::os_error(&e))) };
            shown(&to).await?
        }
        ["reveal"] => {
            let (model, base) = (a.model()?, base());
            // A file in the app's own folder needs nobody's word: the name cannot walk out of it. llama.cpp is started again after
            // every download, and asked in those few seconds it said it did not have what was just installed.
            let at = match h.file_model(&model, "").await {
                Some(f) => Some(f),
                None => {
                    if !h.probe(&base, 4.0, &l.api_key).await.models.contains(&model) { return no(404, NOT_THERE) }
                    h.model_file(&model, &base).await
                }
            };
            let Some(at) = at else { return no(404, "Could not find where this model is stored") };
            shown(&at).await?
        }
        ["hf", "search"] => h.search(&a.of("q", ""), &a.of("sort", "popular"), &a.of("kind", ""), &a.of("size", ""), &a.of("cursor", "")).await,
        ["hf", "sizes"] => h.repo_sizes(&a.of("repo", ""), &a.of("kind", "file")).await,
        ["hf", "pictures"] => h.pictures(a.of("authors", "").split(',').take(80).map(String::from).collect(), false).await,
        _ => return no(404, "not found"),
    }.into())
}

fn pages<'a>(models: impl Iterator<Item = &'a str>, server: &str) -> Value { models.map(|m| (m.to_string(), page(m, server))).collect::<Map<_, _>>().into() }

async fn shown(at: &Path) -> Result<Value, No> {
    match servers::show(at).await { Ok(()) => Ok(json!({ "ok": true, "path": at.to_string_lossy() })), Err(why) => no(500, format!("Could not open the folder: {why}")) }
}

impl Here {
    /// Who lives at an address, told apart by what answered where two share a port.
    async fn who(&self, base: &str, p: &servers::Probe, key: &str) -> &'static str {
        let told = if p.answered() { self.identify(base, p, 1.0, key).await } else { None };
        told.unwrap_or_else(|| self.server_for(base))
    }

    async fn status(self: &Arc<Self>, l: &crate::providers::Local) -> Result<Value, No> {
        let base = &*l.base_url;
        // Ollama's own list says it can download, and how big each model is, in one request; another, which are loaded right now.
        let (p, info, loaded) = tokio::join!(self.probe(base, 4.0, &l.api_key), servers::ollama(base), servers::loaded(base));
        let gets = if info.is_some() { Gets::Ollama } else if self.server_for(base) == "llamacpp" && servers::installed("llamacpp").await.is_some() { Gets::File } else { Gets::ByHand };
        let sizes: Map<String, Value> = match &info {
            Some(all) => all.iter().map(|(n, d)| (n.clone(), d.size.into())).collect(),
            // llama.cpp's own list says nothing of size: the files in the app's folder do.
            None if gets == Gets::File => { let h = self.clone(); aside(move || Ok(h.file_sizes())).await?.into_iter().map(|(n, s)| (n, s.into())).collect() }
            None => Map::new(),
        };
        let id = self.who(base, &p, &l.api_key).await;
        Ok(json!({
            "settings": l.json(), "reachable": p.ok, "locked": p.locked, "server": id, "server_name": name(id), "can_start": can_start(id).await, "start_word": known(id).map_or("Start", |s| s.word()),
            // Being started again: for that long, its not answering is not news.
            "starting": self.is_starting(), "restarting": self.restarting(), "error": p.error, "models": p.models, "pages": pages(p.models.iter().map(|m| &**m), id), "sizes": sizes,
            "details": info.unwrap_or_default().iter().map(|(n, d)| (n.clone(), d.json())).collect::<Map<_, _>>(), "loaded": loaded, "can_pull": gets != Gets::ByHand, "pull_kind": gets.text(),
            // One set and not on the server answers every request with a 404 that reads like the app is broken, so it is said.
            "model_missing": !l.model.is_empty() && p.ok && !p.models.contains(&l.model), "pull": self.pull_status(), "fix": self.fix_status(),
        }))
    }

    /// One tiny request, to see that a model answers and how fast, and why one here doesn't.
    pub async fn attempt(self: &Arc<Self>, body: &Value) -> Answer {
        let model = py::text_or_empty(&body["model"]).trim().to_string();
        if model.is_empty() { return no(400, "model required") }
        let k = settings(&self.paths).await?;
        let (l, who) = (k.local(), k.get("local").map(|w| (w.name.clone(), k.who(w, &k.local().api_key))));
        let Some((title, headers)) = who else { return no(404, "unknown provider") };
        let ask = json!({ "model": model, "max_tokens": k.most_tokens(), "messages": [{ "role": "user", "content": "Reply with just the word: ok" }] }).to_string();
        let began = Instant::now();
        Ok(match http::ask(&format!("{}/chat/completions", l.base_url.trim_end_matches('/')), &headers, Some(Body::Json(ask)), Duration::from_secs(40)).await.and_then(|a| if a.status < 300 { a.json().map(Ok) } else { Ok(Err(a)) }) {
            Ok(Ok(v)) => json!({ "ok": true, "ms": began.elapsed().as_millis() as u64, "reply": v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().chars().take(80).collect::<String>() }),
            Ok(Err(a)) => {
                let (error, detail) = refusal(&title, a.status, &a.text());
                let error = self.why_not(&model, &l.base_url, &detail).await.unwrap_or(error);
                json!({ "ok": false, "error": error, "detail": detail, "status": a.status })
            }
            // Nothing for that long has been a model too big for its memory, paged to the disk as it works.
            Err(Trouble::Slow) => json!({ "ok": false, "error": self.too_big(&model, &l.base_url).await.map_or_else(|| "No answer in 40 seconds. It may still be loading: try again in a minute.".into(),
                |b| format!("No answer in 40 seconds: it is too big for this computer. {}.", py::big_first(&b.why()))) }),
            Err(e) => json!({ "ok": false, "error": format!("Could not reach it ({}).", e.name()) }),
        }.into())
    }

    /// A model file dropped on the Models tab: its bytes are the body, so nothing has to be read into memory however big it is, and
    /// leaving part way leaves nothing behind.
    pub async fn import(self: Arc<Self>, name: String, headers: &HeaderMap, mut body: Sent) -> Answer {
        let base = self.set().await?.base_url;
        let size = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        let (h, n, b) = (self.clone(), name.clone(), base.clone());
        if let Err(why) = aside(move || Ok(h.import_problem(&n, size, &b))).await? { return no(400, why) }
        let full = |e: std::io::Error| No(StatusCode::INSUFFICIENT_STORAGE, format!("Could not write it: {}", py::os_error(&e)).into());
        let mut id = [0u8; 16];
        let _ = getrandom::fill(&mut id);
        let part = Part(self.folder().map_err(full)?.join(format!(".adding-{}.part", id.iter().map(|b| format!("{b:02x}")).collect::<String>())));
        let mut file = Writer::open(&part.0, false, 8 << 20).await.map_err(full)?;
        while let Some(f) = body.frame().await {
            let Ok(f) = f else { return no(499, "Stopped.") };
            if let Ok(d) = f.into_data() { file.add(&d).await.map_err(full)? }
        }
        file.done().await.map_err(full)?;
        // From here on it goes to its end, whether the page is still there or not.
        match tokio::spawn(async move { self.finish_import(part, &name, &base).await }).await { Ok(Ok(v)) => Ok(Done(v, None)), Ok(Err(why)) => no(400, why), Err(e) => no(500, e.to_string()) }
    }
}

/// The picture of whoever made a model, once it is in.
pub async fn picture(h: Arc<Here>, who: String) -> Response {
    match aside(move || Ok(h.picture(&who))).await.ok().flatten() {
        Some((kind, data)) => (StatusCode::OK, [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=604800")], data).into_response(),
        None => crate::reply::answer(no(404, "no picture"), false),
    }
}
