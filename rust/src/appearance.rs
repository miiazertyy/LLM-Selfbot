//! A background and a typeface of your own (app/web/routes/appearance_routes.py): what there is, and the files themselves.
use crate::{convert::convert, paths::{Paths, write_whole}, reply::{self, Answer, No, no}};
use axum::{extract::Request, http::{StatusCode, header}, response::{IntoResponse, Response}};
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

const MOST: usize = 40 << 20;

fn broken(_: multer::Error) -> No { No(StatusCode::BAD_REQUEST, "There was an error parsing the body".into()) }

/// The file of a form that was sent, to be read, with its name, and the form it is read from.
pub async fn field(r: Request) -> Result<(String, multer::Field<'static>, multer::Multipart<'static>), No> {
    let missing = || No(StatusCode::UNPROCESSABLE_ENTITY, json!([{ "type": "missing", "loc": ["body", "file"], "msg": "Field required", "input": null }]));
    let edge = r.headers().get(header::CONTENT_TYPE).and_then(|v| multer::parse_boundary(v.to_str().ok()?).ok()).ok_or_else(missing)?;
    let mut form = multer::Multipart::new(r.into_body().into_data_stream(), edge);
    while let Some(f) = form.next_field().await.map_err(broken)? {
        let Some(name) = f.file_name().filter(|_| f.name() == Some("file")).map(String::from) else { continue };
        return Ok((name, f, form))
    }
    Err(missing())
}

/// All of it. One that is too big is read to its end and not kept: a browser that is still sending would never see the answer.
pub async fn sent(r: Request) -> Result<(String, Option<Vec<u8>>), No> {
    let (name, mut f, _form) = field(r).await?;
    let mut all = Some(Vec::new());
    while let Some(piece) = f.chunk().await.map_err(broken)? {
        if all.as_ref().is_some_and(|a| a.len() + piece.len() > MOST) { all = None }
        if let Some(a) = &mut all { a.extend_from_slice(&piece) }
    }
    Ok((name, all))
}

pub fn set_background(p: &Paths, name: &str, data: Option<Vec<u8>>) -> Answer {
    let Some(data) = data else { return no(400, "that image is over 40 MB") };
    if data.is_empty() { return no(400, "that file is empty") }
    let made = convert(p, data, name).or_else(|e| no(400, format!("could not read that image: {e}")))?;
    put(p, "background", made.ending, &made.data)
}

fn put(p: &Paths, kind: &str, ending: &str, data: &[u8]) -> Answer {
    let new = p.config("appearance").join(format!("{kind}.{ending}"));
    if let Err(e) = write_whole(&new, data) { return no(500, e.to_string()) }
    for old in files(p, kind).into_iter().filter(|f| *f != new) { let _ = fs::remove_file(old); }
    Ok(info(p, kind).into())
}

pub fn set_font(p: &Paths, name: &str, data: Option<&[u8]>) -> Answer {
    let ext = ext(name.as_ref());
    if !kind_of(&ext).0.starts_with("font/") { return no(400, "that is not a font file - use .woff2, .woff, .ttf or .otf") }
    let Some(data) = data else { return no(400, "that font is over 40 MB") };
    if data.is_empty() { return no(400, "that file is empty") }
    put(p, "font", &ext, data)
}
