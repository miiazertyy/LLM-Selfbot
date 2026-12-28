//! Model files in and out of the folders they are kept in.
use super::{Here, gguf, machine, servers::{self, root}};
use crate::{http::{self, Body, Method, Trouble}, models::aside, providers::local_url, py};
use regex_lite::Regex;
use serde_json::{Value, json};
use std::{fs::{self, File, OpenOptions}, io::{self, Write}, path::{Path, PathBuf}, sync::{Arc, LazyLock}, time::Duration};
use tokio::task::spawn_blocking;

/// A file written a big piece at a time, away from the threads everything else runs on.
pub struct Writer { file: Option<File>, held: Vec<u8>, most: usize }

impl Writer {
    pub async fn open(path: &Path, on: bool, most: usize) -> io::Result<Self> {
        let path = path.to_path_buf();
        let file = off(move || OpenOptions::new().create(true).write(true).append(on).truncate(!on).open(path)).await?;
        Ok(Writer { file: Some(file), held: Vec::new(), most })
    }
    pub async fn add(&mut self, b: &[u8]) -> io::Result<()> { self.held.extend_from_slice(b); if self.held.len() >= self.most { self.out().await } else { Ok(()) } }
    async fn out(&mut self) -> io::Result<()> {
        if self.held.is_empty() { return Ok(()) }
        // Not there: a piece of it was lost.
        let mut f = self.file.take().ok_or_else(|| io::Error::other("it could not be written"))?;
        let mut b = std::mem::take(&mut self.held);
        let (f, b) = off(move || { f.write_all(&b)?; b.clear(); Ok((f, b)) }).await?;
        (self.file, self.held) = (Some(f), b);
        Ok(())
    }
    /// What is still held goes out, and the file is let go of.
    pub async fn done(mut self) -> io::Result<()> { self.out().await }
}

async fn off<T: Send + 'static>(f: impl FnOnce() -> io::Result<T> + Send + 'static) -> io::Result<T> { spawn_blocking(f).await.map_err(io::Error::other)? }

/// A file that is gone again unless it was moved to where it belongs.
pub struct Part(pub PathBuf);
impl Drop for Part { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

/// Left free on the disk after a file was brought in.
const ROOM: i64 = 200 << 20;

fn stem(name: &str) -> &str { &name[..name.len() - ".gguf".len()] }

impl Here {
    /// Why a file can't be brought in, before any of it is copied, which can take minutes.
    pub fn import_problem(&self, name: &str, size: i64, base: &str) -> Result<(), String> {
        static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^[^\\/:*?"<>|]{1,200}\.gguf$"#).unwrap());
        if !NAME.is_match(name) || name.starts_with('.') { return Err(format!("{} is not a model file. Models end in .gguf.", if name.is_empty() { "That file" } else { name })) }
        let folder = self.folder().map_err(|e| py::os_error(&e))?;
        if !matches!(self.server_for(base), "ollama" | "lmstudio") && folder.join(name).exists() { return Err(format!("{} is already in the models folder.", stem(name))) }
        match machine::free(&folder) {
            Some(free) if size > 0 && size + ROOM > free => Err(format!("Not enough room: it is {:.1} GB, and there is {:.1} GB free.", size as f64 / 1e9, free as f64 / 1e9)),
            _ => Ok(()),
        }
    }

    /// A model file now on the disk as `part`, looked over and put where the server in use reads from.
    pub async fn finish_import(self: &Arc<Self>, part: Part, name: &str, base: &str) -> Result<Value, String> {
        let (at, name) = (part.0.clone(), name.to_string());
        let info = aside(move || Ok(gguf::read(&at))).await.ok().flatten().ok_or_else(|| format!("{name} is not a model file this can read."))?;
        // The words the Models tab has for a helper downloaded by mistake: a file that is not a model on its own.
        if let Some(kind) = gguf::helper(&info, 0.0, 0.0) { return Err(format!("{name} is {}, not a model on its own.", kind.what())) }
        let (one, server) = (stem(&name).to_string(), self.server_for(base));
        if server == "ollama" && let Some(exe) = servers::installed("ollama").await {
            let model = to_ollama(&exe, &part.0, &one, base).await.map_err(|why| format!("Ollama would not take it: {why}"))?;
            self.models_changed().await;
            return Ok(json!({ "ok": true, "model": model, "path": "", "note": "" }))
        }
        let odd = |e: io::Error| py::os_error(&e);
        if server == "lmstudio" && let Some(home) = servers::lmstudio_folder() {
            let to = home.join("imported").join(&one).join(format!("{one}.gguf"));
            move_to(&part.0, &to).await.map_err(odd)?;
            self.models_changed().await;
            return Ok(json!({ "ok": true, "model": one, "path": to.to_string_lossy(), "note": "LM Studio finds it on its My Models page." }))
        }
        // One part of a split model goes in a folder with the rest of them, named for the model: the one way llama.cpp keeps them
        // together.
        static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-\d{5}-of-\d{5}$").unwrap());
        let whole = if gguf::parts(&info) > 1 { PART.replace(&one, "").into_owned() } else { String::new() };
        let folder = self.folder().map_err(odd)?;
        let to = if whole.is_empty() { folder.join(&name) } else { folder.join(&whole).join(&name) };
        if to.exists() { return Err(format!("{one} is already in the models folder.")) }
        move_to(&part.0, &to).await.map_err(odd)?;
        self.models_changed().await;
        let mut note = String::new();
        // It lists its folder as it starts.
        if server != "llamacpp" { note = format!("It is in the app's models folder. {} keeps its own.", Some(servers::name(server)).filter(|n| !n.is_empty()).unwrap_or("This server")) }
        else if servers::installed("llamacpp").await.is_some() { self.restart_llama_soon(base) }
        let model = if whole.is_empty() { one } else { whole };
        self.logs.add("local", &format!("Added {model}"), None);
        Ok(json!({ "ok": true, "model": model, "path": to.to_string_lossy(), "note": note }))
    }

    /// Takes a model off Ollama, and the gigabytes it holds.
    pub async fn delete_model(&self, model: &str, base: &str) -> Result<(), String> {
        let ask = Body::Json(json!({ "model": model, "name": model }).to_string());
        let a = http::ask_as(Method::DELETE, &format!("{}/api/delete", root(base)), &[], Some(ask), Duration::from_secs(20)).await.map_err(|e: Trouble| format!("Could not reach Ollama: {}", e.why()))?;
        if a.status == 404 { return Err("Ollama does not have that model.".into()) }
        if a.status >= 300 { return Err(format!("Ollama would not remove it ({}).", a.status)) }
        self.removed_one(model, base).await;
        Ok(())
    }

    /// Takes one the app downloaded for llama.cpp off the disk, its vision part with it, and starts llama.cpp again without it.
    pub async fn delete_file_model(self: &Arc<Self>, model: &str, base: &str) -> Result<(), String> {
        const NOT_HERE: &str = "That model is not in the app's models folder.";
        if model.is_empty() || model.starts_with('.') || model.contains(['/', '\\', ':']) { return Err(NOT_HERE.into()) }
        let folder = self.folder().map_err(|e| py::os_error(&e))?;
        let name = model.to_string();
        let any = off(move || {
            let hits: Vec<PathBuf> = fs::read_dir(&folder)?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "gguf") && (p.file_stem().is_some_and(|s| *s == *name) || p.file_name().is_some_and(|n| *n == *name))).collect();
            for f in &hits { fs::remove_file(f)? }
            let own = folder.join(&name);
            if own.is_dir() { let _ = fs::remove_dir_all(&own); return Ok(true) }
            Ok(!hits.is_empty())
        }).await.map_err(|e| format!("Could not remove it: {}", py::os_error(&e)))?;
        if !any { return Err(NOT_HERE.into()) }
        self.removed_one(model, base).await;
        self.restart_llama_soon(base);
        Ok(())
    }

    async fn removed_one(&self, model: &str, base: &str) {
        self.note_removed(base, model);
        self.models_changed().await;
        self.logs.add("local", &format!("Removed {model}"), None);
    }

    /// Where the server in use keeps its model files, whether it has any yet or not: the app's own folder for llama.cpp, and for one
    /// whose folder can't be found.
    pub fn models_folder(&self, base: &str) -> io::Result<PathBuf> { servers::folder_of(self.server_for(&local_url(base))).map_or_else(|| self.folder(), Ok) }
}

/// On another disk it has to be copied.
async fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    off(move || { if let Some(d) = to.parent() { fs::create_dir_all(d)? } fs::rename(&from, &to).or_else(|_| fs::copy(&from, &to).map(|_| ()).inspect_err(|_| { let _ = fs::remove_file(&to); })) }).await
}

/// Ollama keeps models its own way, so it is asked to make one from the file. It takes a copy, so the file can go afterwards.
async fn to_ollama(exe: &Path, part: &Path, stem: &str, base: &str) -> Result<String, String> {
    static ODD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9._-]+").unwrap());
    let model = Some(ODD.replace_all(&stem.to_lowercase(), "-").trim_matches(['-', '.']).to_string()).filter(|m| !m.is_empty()).unwrap_or_else(|| "imported".into());
    // By a name beside the Modelfile: it tells a model file by its ending, and a path with a space in it wants quoting.
    let (named, says) = (Part(part.with_extension("gguf")), Part(part.with_extension("Modelfile")));
    let name = named.0.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (from, to, file) = (part.to_path_buf(), named.0.clone(), says.0.clone());
    off(move || { fs::rename(from, to)?; fs::write(file, format!("FROM ./{name}\n")) }).await.map_err(|e| py::os_error(&e))?;
    let mut cmd = machine::quiet(exe);
    cmd.args(["create", &model, "-f"]).arg(says.0.file_name().unwrap_or_default()).env("OLLAMA_HOST", root(base).split_once("://").map_or(root(base), |(_, r)| r)).current_dir(part.parent().unwrap_or(part));
    let got = machine::run(&mut cmd, Duration::from_secs(3600)).await.map_err(|e| py::os_error(&e))?;
    if got.ok { return Ok(model) }
    let said = if got.err.is_empty() { &got.out } else { &got.err };
    Err(said.trim().lines().last().map_or_else(|| got.code.to_string(), String::from))
}
