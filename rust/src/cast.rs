//! The personas' pages (app/web/routes/persona_routes.py): making them, giving them to accounts, and their text, face and settings.
//! An account keeps one persona for as long as it runs, so one that is given another starts again.
use crate::{accounts, apptools::TOOLS, appearance, clock, config, db::{self, Db}, paths::{Paths, write_whole}, personas::{self, DEFAULT, New}, pictures, proxy, py, reply::{self, Answer, Done, No, no}, web::{App, sent}, workers::Workers};
use axum::{body::Body, extract::Request, http::{HeaderValue, StatusCode, header}, response::{IntoResponse, Response}};
use serde_json::{Map, Value, json};
use std::{fs, io, net::IpAddr, sync::Arc, time::UNIX_EPOCH};
use tokio::task::{JoinSet, spawn_blocking};

fn need(p: &Paths, id: &str) -> Result<(), No> { if personas::exists(p, id) { Ok(()) } else { no(404, "There is no such persona.") } }
fn broke(e: io::Error) -> No { No(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into()) }

/// Every account there is, in their order, and whom each speaks as.
fn everyone(p: &Paths) -> Vec<(String, String)> {
    let given = personas::assigned(p);
    accounts::all(p).into_iter().flat_map(|(on, n)| (1..=n).map(move |i| format!("{}_{i}", on.id))).map(|a| { let of = given.get(&a).cloned().unwrap_or(DEFAULT.into()); (a, of) }).collect()
}
/// Those of a social that is switched off are shown nowhere.
fn shown(p: &Paths) -> Vec<(String, String)> {
    let off = config::socials_off(p);
    everyone(p).into_iter().filter(|(a, _)| !off.iter().any(|o| accounts::account(a).is_some_and(|(on, _)| on.id == *o))).collect()
}

/// Where its face is, with the file's time in it, so it can be kept for long.
fn face_at(p: &Paths, id: &str) -> String {
    let Ok(m) = fs::metadata(personas::avatar(p, id)) else { return String::new() };
    if !m.is_file() { return String::new() }
    format!("/api/personas/{id}/avatar?v={}", m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis()))
}

fn summary(p: &Paths, d: &Db, id: &str, who: &[(String, String)]) -> Value {
    let (meta, text, (name, color)) = (personas::meta(p, id), personas::text(p, id), personas::named(p, id));
    // Where it came from in the community, and what it was shared as.
    let note = |k: &str| { let n = &meta[k]; if py::truthy(&n["slug"]) { json!({ "slug": py::text(&n["slug"]), "version": n["version"].as_f64().unwrap_or(0.0) as i64 }) } else { Value::Null } };
    json!({
        "id": id, "name": name, "color": color, "color2": personas::hex(&meta["color2"]), "created": meta["created"].as_f64().unwrap_or(0.0), "is_default": id == DEFAULT,
        "avatar": face_at(p, id), "line": personas::vibe(&text), "words": text.split_whitespace().count(), "pictures": personas::picture_files(p, id).len(),
        // Whom it remembers something about.
        "people": d.number("SELECT COUNT(DISTINCT user_id) FROM user_memory WHERE persona = ? AND key NOT LIKE '\\_\\_%' ESCAPE '\\'", [id]),
        "changed": personas::overrides(p, id).len(), "accounts": who.iter().filter(|(_, of)| of == id).map(|(a, _)| a).collect::<Vec<_>>(),
        "community": note("community"), "shared": note("shared"),
    })
}

pub fn list(p: &Paths) -> Answer {
    let (who, d) = (shown(p), db::open(p));
    let all: Vec<Value> = personas::ids(p).iter().map(|id| summary(p, &d, id, &who)).collect();
    Ok(json!({ "personas": all, "accounts": who.into_iter().map(|(a, of)| (a, of.into())).collect::<Map<_, _>>(), "palette": TOOLS["palette"], "themes": TOOLS["themes"] }).into())
}

/// One, with what it changes from everyone's settings and everyone's value beside each.
pub fn one(p: &Paths, id: &str) -> Answer {
    need(p, id)?;
    let (mut own, base): (Vec<_>, _) = (personas::overrides(p, id).into_iter().collect(), config::base(p)?);
    own.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = summary(p, &db::open(p), id, &shown(p));
    out["settings"] = own.into_iter().map(|(k, v)| json!({ "key": k, "label": config::label(&k), "value": v, "base": config::get(&base, &k) })).collect();
    Ok(out.into())
}

fn made(p: &Paths, id: &str) -> Answer { Ok(json!({ "ok": true, "persona": summary(p, &db::open(p), id, &shown(p)) }).into()) }

pub fn create(p: &Paths, b: &Value) -> Answer {
    let (s, from) = (|k: &str| py::text_or_empty(&b[k]), py::text_or_empty(&b["copy_from"]));
    if !from.is_empty() { need(p, &from)? }
    let id = personas::create(p, &New { name: &s("name"), color: &s("color"), color2: &s("color2"), from: Some(&from[..]).filter(|f| !f.is_empty()), memory: py::truthy(&b["copy_memory"]) }).map_err(broke)?;
    made(p, &id)
}

pub fn update(p: &Paths, id: &str, b: &Value) -> Answer {
    need(p, id)?;
    personas::update(p, id, b).map_err(broke)?;
    made(p, id)
}

/// These accounts started again, those of them that run.
async fn restart(w: &Arc<Workers>, which: &[String]) -> Vec<String> {
    let running = w.running();
    let these: Vec<String> = which.iter().filter(|a| running.as_array().is_some_and(|r| r.iter().any(|x| x == a.as_str()))).cloned().collect();
    let mut all = JoinSet::new();
    for id in these.clone() { let w = w.clone(); all.spawn(async move { w.restart(id).await }); }
    all.join_all().await;
    these
}

pub async fn delete(p: &Paths, w: &Arc<Workers>, id: &str) -> Answer {
    let (at, one) = (p.clone(), id.to_string());
    let moved = spawn_blocking(move || {
        need(&at, &one)?;
        if one == DEFAULT { return no(400, "Default can't be deleted.") }
        let moved: Vec<String> = everyone(&at).into_iter().filter(|(_, of)| *of == one).map(|(a, _)| a).collect();
        personas::delete(&at, &one).map_err(broke)?;
        sweep(&at);
        Ok(moved)
    }).await.unwrap_or_else(|e| no(500, e.to_string()))?;
    let again = restart(w, &moved).await;
    Ok(json!({ "ok": true, "moved": moved, "restarted": again }).into())
}

/// The originals no persona's picture was made from any more. One written in the last ten minutes stays: its picture may not
/// be written down yet.
fn sweep(p: &Paths) {
    let Some(used) = db::originals(p) else { return };
    for f in fs::read_dir(p.config("pictures_originals")).into_iter().flatten().flatten() {
        let old = f.metadata().is_ok_and(|m| m.is_file() && m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).is_some_and(|t| clock::now() - t.as_secs_f64() > 600.0));
        if old && f.file_name().to_str().is_some_and(|n| !used.iter().any(|u| u == n)) { let _ = fs::remove_file(f.path()); }
    }
}

pub async fn assign(p: &Paths, w: &Arc<Workers>, id: &str, b: &Value) -> Answer {
    let (at, of, to) = (p.clone(), id.to_string(), py::text_or_empty(&b["account"]));
    let who = to.clone();
    let changed = spawn_blocking(move || {
        need(&at, &of)?;
        if accounts::account(&who).is_none() { return no(400, "That is not an account.") }
        if personas::assigned(&at).get(&who).map_or(DEFAULT, |x| x) == of { return Ok(false) }
        personas::assign(&at, &who, &of).map_err(broke).map(|_| true)
    }).await.unwrap_or_else(|e| no(500, e.to_string()))?;
    let again = if changed { restart(w, &[to]).await } else { Vec::new() };
    Ok(json!({ "ok": true, "changed": changed, "restarted": again }).into())
}

pub fn text(p: &Paths, id: &str) -> Answer { need(p, id)?; Ok(json!({ "text": personas::text(p, id) }).into()) }

/// Its text. Every account reads it again on its next reply; Discord's also hold on to it, so those that run are told.
pub fn set_text(p: &Paths, w: &Workers, id: &str, b: &Value) -> Answer {
    need(p, id)?;
    let Some(text) = b["text"].as_str() else { return no(400, "text required") };
    personas::save_text(p, id, text).map_err(broke)?;
    let (given, running) = (personas::assigned(p), w.running());
    let mut told: Vec<&str> = running.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|a| a.starts_with("discord_") && given.get(*a).map_or(DEFAULT, |x| x) == id).collect();
    told.sort();
    Ok(Done(json!({ "ok": true, "told": told }), Some(json!({ "what": "instructions", "persona": id }))))
}

pub fn face(p: &Paths, id: &str) -> Response {
    let got = need(p, id).and_then(|_| fs::read(personas::avatar(p, id)).or_else(|_| no(404, "no avatar")));
    match got {
        Ok(b) => (StatusCode::OK, [(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "public, max-age=31536000")], b).into_response(),
        Err(e) => reply::answer(Err(e), false),
    }
}

/// The biggest picture a face is made from.
const MOST: usize = 30 << 20;

/// Its face on the app's own pages: one of its pictures, by name, or a file that was sent. A kind of picture that can't be read
/// here goes on to Python's half, which knows a phone's as well.
pub async fn set_face(app: &Arc<App>, from: IpAddr, id: &str, r: Request) -> Response {
    let (mut head, body) = r.into_parts();
    let (p, one) = (app.paths.clone(), id.to_string());
    let json = head.headers.get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    let r = Request::from_parts(head.clone(), body);
    let picture = if json {
        match sent(r).await { Ok(b) => Ok(py::text_or_empty(&b["picture"])), Err(e) => return reply::answer(Err(e), false) }
    } else {
        match appearance::sent(r).await {
            Ok((_, data)) => Err(data),
            Err(No(StatusCode::UNPROCESSABLE_ENTITY, _)) => return reply::answer(no(400, "file required"), false),
            Err(e) => return reply::answer(Err(e), false),
        }
    };
    let done = spawn_blocking(move || {
        need(&p, &one)?;
        let unusable = || no(400, "That is not a picture that can be used.");
        let data = match picture {
            Ok(name) if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) => return no(400, "picture required"),
            Ok(name) => match fs::read(personas::pictures(&p, &one).join(name)) { Ok(d) => Some(d), Err(_) => return no(404, "That picture is not this persona's.") },
            Err(data) => data,
        };
        let Some(data) = data.filter(|d| !d.is_empty() && d.len() <= MOST) else { return unusable() };
        let Ok(jpeg) = pictures::face(&data) else { return Ok(Err(data)) };
        write_whole(&personas::avatar(&p, &one), jpeg).map_err(broke)?;
        Ok(Ok(json!({ "ok": true, "avatar": face_at(&p, &one) })))
    }).await.unwrap_or_else(|e| no(500, e.to_string()));
    match done {
        Ok(Ok(v)) => reply::answer(Ok(v.into()), false),
        Ok(Err(data)) => {
            const EDGE: &str = "a-picture-goes-on";
            let form = [format!("--{EDGE}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"picture\"\r\n\r\n").as_bytes(), &data, format!("\r\n--{EDGE}--\r\n").as_bytes()].concat();
            head.headers.remove(header::CONTENT_LENGTH);
            head.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("multipart/form-data; boundary=a-picture-goes-on"));
            proxy::pass(&app.backend, from, Request::from_parts(head, Body::from(form))).await
        }
        Err(e) => reply::answer(Err(e), false),
    }
}

pub fn remove_face(p: &Paths, id: &str) -> Answer {
    need(p, id)?;
    let _ = fs::remove_file(personas::avatar(p, id));
    Ok(json!({ "ok": true }).into())
}

/// Back to everyone's value for one setting.
pub fn reset(p: &Paths, id: &str, key: &str) -> Answer {
    need(p, id)?;
    let _one = config::hold();
    let gone = personas::clear_override(p, id, key).map_err(broke)?;
    Ok(Done(json!({ "ok": true, "reset": gone }), gone.then(|| json!({ "what": "config", "key": key, "persona": id }))))
}
