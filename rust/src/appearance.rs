//! A background and a typeface of your own (app/web/routes/appearance_routes.py): what there is, and the files themselves.
//! Taking new ones in is still Python's, which can read a phone's pictures.
use crate::{paths::Paths, reply::{self, Answer, no}};
use axum::{http::{StatusCode, header}, response::{IntoResponse, Response}};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn files(p: &Paths, kind: &str) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(p.config("appearance")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|f| f.file_name().and_then(|n| n.to_str()?.strip_prefix(kind)).is_some_and(|n| n.starts_with('.')) && f.is_file()).collect();
    all.sort();
    all
}

/// Its type, and what a page calls it in `format()`.
fn kind_of(ext: &str) -> (&'static str, &'static str) {
    match ext {
        "woff2" => ("font/woff2", "woff2"), "woff" => ("font/woff", "woff"), "ttf" => ("font/ttf", "truetype"), "otf" => ("font/otf", "opentype"),
        "png" => ("image/png", ""), "jpg" | "jpeg" => ("image/jpeg", ""), "webp" => ("image/webp", ""), "gif" => ("image/gif", ""), "avif" => ("image/avif", ""),
        _ => ("application/octet-stream", ""),
    }
}
fn ext(f: &std::path::Path) -> String { f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }

fn info(p: &Paths, kind: &str) -> Value {
    let Some(f) = files(p, kind).into_iter().next() else { return json!({ "present": false }) };
    let mut out = json!({ "present": true, "name": f.file_name().map(|n| n.to_string_lossy()), "size": fs::metadata(&f).map_or(0, |m| m.len()) });
    if kind == "font" { out["format"] = kind_of(&ext(&f)).1.into() }
    out
}

pub fn get(p: &Paths) -> Answer { Ok(json!({ "background": info(p, "background"), "font": info(p, "font") }).into()) }

pub fn remove(p: &Paths, kind: &str) -> Answer {
    for f in files(p, kind) { let _ = fs::remove_file(f); }
    Ok(json!({ "ok": true, kind: info(p, kind) }).into())
}

/// The page puts the file's time in the address, so it can be kept for long.
pub fn file(p: &Paths, kind: &str) -> Response {
    match files(p, kind).into_iter().next().and_then(|f| Some((kind_of(&ext(&f)).0, fs::read(f).ok()?))) {
        Some((t, body)) => (StatusCode::OK, [(header::CONTENT_TYPE, t), (header::CACHE_CONTROL, "public, max-age=604800")], body).into_response(),
        None => reply::answer(no(404, format!("no {kind} uploaded")), false),
    }
}
