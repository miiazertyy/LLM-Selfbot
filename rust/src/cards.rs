//! What the Accounts page shows (app/web/routes/status_routes.py): who each account is, what its runner says of itself, and what
//! went wrong last.
use crate::{accounts::{self, Platform, account}, clock, config, logs::Logs, paths::Paths, people::written, personas, py, reply::{self, Answer, no}, workers::Workers};
use axum::{http::{StatusCode, header}, response::{IntoResponse, Response}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, path::PathBuf, time::UNIX_EPOCH};

/// What the files about who it is begin with. Discord was there before the others.
fn stem(p: &Platform) -> String { match p.id { "discord" => "identity".into(), "snapchat" => "identity_snap".into(), id => format!("identity_{id}") } }

/// A picture its runner saved, and when: only ever a file of its own.
fn picture(p: &Paths, on: &Platform, n: u32, key: &str) -> Option<(PathBuf, u64)> {
    let stem = format!("{}_{n}", stem(on));
    let kept = written(&p.config(&format!("{stem}.json")));
    let name = py::text_or_empty(&kept[key]);
    let rest = name.strip_prefix(&stem)?;
    if !matches!(rest.strip_prefix("_bg").unwrap_or(rest), ".webp" | ".png" | ".jpg") { return None }
    let path = p.config(&name);
    let at = fs::metadata(&path).ok().filter(|m| m.is_file())?.modified().ok()?;
    Some((path, at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())))
}

/// Its name and its face, as its runner found them once signed in: from a file, so a stopped account has them too.
fn identity(p: &Paths, on: &Platform, n: u32) -> Map<String, Value> {
    let kept = written(&p.config(&format!("{}_{n}.json", stem(on))));
    let Some(who) = kept.as_object() else { return Map::new() };
    let or_empty = |k: &str| who.get(k).cloned().unwrap_or("".into());
    let out = if on.id == "discord" {
        // Both end up in a style: only Discord's own address and a plain colour do.
        let (banner, accent) = (py::text_or_empty(&or_empty("banner")), py::text_or_empty(&or_empty("accent")).to_lowercase());
        json!({
            "username": or_empty("username"), "display_name": or_empty("display_name"), "user_id": py::text_or_empty(&or_empty("id")), "avatar": or_empty("avatar"),
            "banner": if banner.starts_with("https://cdn.discordapp.com/banners/") && !banner.contains('"') { banner } else { String::new() },
            "accent": if accent.len() == 7 && accent.starts_with('#') && accent[1..].bytes().all(|c| c.is_ascii_hexdigit()) { accent } else { String::new() },
        })
    } else {
        if !py::truthy(&or_empty("username")) { return Map::new() }
        let served = |key: &str, kind: &str| picture(p, on, n, key).map_or(String::new(), |(_, v)| format!("/api/accounts/{}_{n}/{kind}?v={v}", on.id));
        let (avatar, banner) = (served("picture", "picture"), if on.id == "snapchat" { served("background", "banner") } else { String::new() });
        let mut m = json!({ "username": py::text_or_empty(&or_empty("username")), "display_name": py::text_or_empty(&or_empty("display_name")), "avatar": avatar });
        if on.id == "snapchat" { m["picture_kind"] = py::text_or_empty(&or_empty("picture_kind")).into() }
        // With a picture the card blurs it into its banner.
        m["accent"] = if avatar.is_empty() && banner.is_empty() { on.tone } else { "" }.into();
        m["banner"] = banner.into();
        if let Some(a) = m.as_object_mut().and_then(|m| m.shift_remove("accent")) { m["accent"] = a }
        m
    };
    match out { Value::Object(m) => m, _ => Map::new() }
}

/// What each runner of a platform says it is doing, by account. One is started, and may be waiting for a code all the same.
fn says(p: &Paths, on: &Platform) -> HashMap<i64, Value> {
    let start = format!("{}_state", on.target);
    let mut files: Vec<_> = fs::read_dir(p.data.join("ipc")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|f| f.extension().is_some_and(|e| e == "json") && f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&start))).collect();
    files.sort();
    let mut rows: Vec<(f64, Value)> = files.iter().filter_map(|f| {
        let v = written(f);
        let v = v.as_object()?;
        let (text, at) = (|k: &str| py::text_or_empty(v.get(k).unwrap_or(&Value::Null)), v.get("at").and_then(Value::as_f64).unwrap_or(0.0));
        // It writes this every minute: quiet for longer, it is what it said last and not what it does now.
        let mut row = json!({ "account": v.get("account"), "state": text("state"), "detail": text("detail"), "at": at, "stale": at == 0.0 || clock::now() - at > 180.0 });
        for k in ["game", "site"] { if let Some(x) = v.get(k).filter(|x| x.is_object()) { row[k] = x.clone() } }
        Some((at, row))
    }).collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out = HashMap::new();
    for (_, r) in rows {
        let n = match &r["account"] { Value::String(s) if !s.is_empty() => s.trim().parse().ok(), v if py::truthy(v) => v.as_f64().map(|n| n as i64), _ => Some(1) };
        if let Some(n) = n { out.entry(n).or_insert(r); }
    }
    out
}

/// The last error each one printed. Of a traceback, the line after it: the error itself.
fn errors(logs: &Logs, ids: &HashSet<String>) -> HashMap<String, Value> {
    let (mut found, mut plain) = (HashMap::new(), HashMap::new());
    logs.back(|l| {
        if !ids.contains(&l.source) || found.contains_key(&l.source) { return true }
        if l.level == "error" {
            let text = if l.text.trim_start().starts_with("Traceback") { plain.get(&l.source).unwrap_or(&l.text) } else { &l.text };
            found.insert(l.source.clone(), json!({ "text": text.chars().take(300).collect::<String>(), "ts": l.ts }));
        } else if !l.text.starts_with(char::is_whitespace) { plain.insert(l.source.clone(), l.text.clone()); }
        found.len() < ids.len()
    });
    found
}

pub fn all(p: &Paths, w: &Workers, logs: &Logs) -> Answer {
    let on = config::socials_on(p);
    let shown: Vec<_> = accounts::all(p).into_iter().filter(|(p, n)| *n > 0 && on.contains(&p.id)).collect();
    let ids: HashSet<String> = shown.iter().flat_map(|(p, n)| (1..=*n).map(move |n| format!("{}_{n}", p.id))).collect();
    let children: HashMap<String, Value> = w.status().as_array().into_iter().flatten().map(|c| (c["id"].as_str().unwrap_or_default().into(), c.clone())).collect();
    let (planned, errors, speaks): (HashSet<String>, _, _) = (w.planned().into_iter().map(|c| c.id).collect(), errors(logs, &ids), personas::assigned(p));
    let or = |c: Option<&Value>, k: &str, none: Value| c.map(|c| c[k].clone()).unwrap_or(none);
    let mut out = Vec::new();
    for (platform, n) in shown {
        let says = if platform.id == "discord" { HashMap::new() } else { says(p, platform) };
        for n in 1..=n {
            let id = format!("{}_{n}", platform.id);
            let c = children.get(&id);
            let mut row = identity(p, platform, n);
            let target = platform.target(n);
            row.extend(match json!({
                "id": id, "platform": platform.id, "account": n, "target": target.parse::<u32>().map_or(json!(target), Value::from),
                "state": or(c, "state", "stopped".into()), "pid": or(c, "pid", Value::Null), "restarts": or(c, "restarts", 0.into()), "uptime": or(c, "uptime", 0.into()),
                "retry_in": or(c, "retry_in", Value::Null), "gave_up": or(c, "gave_up", false.into()),
                // Its whole platform can be switched off: Start can't work then, and the page says so.
                "enabled": planned.is_empty() || planned.contains(&id),
                "last_error": errors.get(&id), "persona": speaks.get(&id).map_or(personas::DEFAULT, String::as_str),
            }) { Value::Object(m) => m, _ => Map::new() });
            if platform.id == "snapchat" { row.insert("snap".into(), says.get(&n.into()).cloned().into()); }
            if platform.id != "discord" { row.insert("web".into(), says.get(&n.into()).cloned().into()); }
            out.push(Value::Object(row));
        }
    }
    if let Some(c) = children.get("telegram") {
        // Not one of them: the bot that controls the app.
        out.push(json!({ "id": "telegram", "platform": "controller", "account": null, "target": "telegram", "state": c["state"], "pid": c["pid"], "restarts": c["restarts"], "uptime": c["uptime"] }));
    }
    Ok(json!({ "accounts": out }).into())
}

/// The accounts' processes, without those of a social that is switched off.
pub fn status(p: &Paths, w: &Workers, up: u64, port: u16) -> Answer {
    let on = config::socials_on(p);
    let children: Vec<Value> = w.status().as_array().into_iter().flatten().filter(|c| c["account"].is_null() || c["role"].as_str().is_some_and(|r| on.contains(&r))).cloned().collect();
    Ok(json!({ "uptime": up, "children": children, "port": port }).into())
}

/// The picture of an account, or what is behind it. A new one has a new address.
pub fn file(p: &Paths, id: &str, kind: &str) -> Response {
    let found = account(id).filter(|(on, _)| on.id != "discord").and_then(|(on, n)| picture(p, on, n, if kind == "banner" { "background" } else { "picture" }));
    match found.and_then(|(f, _)| Some((match f.extension()?.to_str()? { "png" => "image/png", "jpg" => "image/jpeg", _ => "image/webp" }, fs::read(f).ok()?))) {
        Some((t, body)) => (StatusCode::OK, [(header::CONTENT_TYPE, t), (header::CACHE_CONTROL, "private, max-age=86400")], body).into_response(),
        None => reply::answer(no(404, "no picture"), false),
    }
}
