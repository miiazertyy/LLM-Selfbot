//! iMessage's two ways in (app/web/routes/relay_routes.py, app/utils/bluebubbles.py): the address an iPhone's Shortcuts sends
//! its messages to, and whether a Mac's BlueBubbles Server answers.
use crate::{address, clock, config::{self, get}, env, gallery::lock, http::{self, Trouble}, ipc, paths::Paths, py, reply::Answer, system};
use axum::{http::{HeaderMap, StatusCode, header::CONTENT_TYPE}, response::{Html, IntoResponse, Response}};
use serde_json::{Map, Value, json};
use std::{sync::{LazyLock, Mutex}, time::Duration};

/// When each account last heard from its phone, and whether that was the test page: Setup says so.
static HEARD: LazyLock<Mutex<Map<String, Value>>> = LazyLock::new(Mutex::default);
/// Shortcuts gives up after a minute, and the account answers within 45 s.
const WAIT: Duration = Duration::from_secs(55);

// ── Through an iPhone ──

/// Whose secret an address carries. Every one is compared to its end, so that how long it took says nothing.
fn whose(p: &Paths, token: &str) -> Option<u32> {
    if token.len() < 16 { return None }
    let v = env::read(p);
    let same = |a: &str| a.len() == token.len() && a.bytes().zip(token.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0;
    (1..).map_while(|n| Some((n, v.get(&format!("IMESSAGE_SERVER_{n}")).filter(|s| !s.is_empty())?)))
        .filter(|(n, s)| s.trim().eq_ignore_ascii_case("phone") & v.get(&format!("IMESSAGE_RELAY_{n}")).is_some_and(|r| same(r))).map(|(n, _)| n).next()
}
fn heard(n: u32, test: bool) { lock(&HEARD).insert(n.to_string(), json!({ "at": clock::now(), "test": test })); }
fn target(n: u32) -> String { crate::accounts::platform("imessage").map(|p| p.target(n)).unwrap_or_default() }
/// It says that it is there every so often.
fn runs(p: &Paths, n: u32) -> bool {
    let state = std::fs::read(p.data.join("ipc").join(if n == 1 { "imsg_state.json".into() } else { format!("imsg_state_{n}.json") })).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    py::truthy(&state["phone"]) && clock::now() - py::float(&state["at"]).unwrap_or(0.0) < 90.0
}

/// Who wrote and what, however the shortcut sends them: JSON, a form, or in the address.
fn message(query: &str, kind: &str, body: &[u8]) -> (String, String) {
    let body = &body[..body.len().min(20_000)];
    let form = |s: &str, blank: bool| s.split('&').filter_map(|p| p.split_once('=')).filter(|(_, v)| blank || !v.is_empty()).map(|(k, v)| (crate::web::unescape(k), Value::from(crate::web::unescape(v)))).collect::<Vec<_>>();
    let mut sent: Vec<(String, Value)> = form(query, true);
    let read = if kind.contains("json") || matches!(body.first(), Some(b'{' | b'[')) { serde_json::from_slice::<Value>(body).ok().unwrap_or_default() } else { Value::Null };
    match read {
        Value::Object(m) if !m.is_empty() => sent.extend(m),
        // The first of each counts here, and the last of what is sent.
        v if !py::truthy(&v) && kind.contains("form") => { let mut all = form(&String::from_utf8_lossy(body), false); all.reverse(); sent.extend(all) }
        _ => {}
    }
    let sent: Map<String, Value> = sent.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect();
    let one = |names: &[&str], most| names.iter().filter_map(|k| sent.get(*k)).find(|v| py::truthy(v)).map_or(String::new(), |v| py::cut(&py::text(v), most).to_string());
    (one(&["from", "sender", "who", "name"], 200), one(&["text", "message", "content", "body"], 4000))
}

/// One message the phone passed on. What comes back is the answer, for the shortcut to send: nothing, when there is none.
pub async fn passed_on(p: &Paths, token: &str, query: &str, headers: &HeaderMap, body: &[u8]) -> Response {
    let Some(n) = whose(p, token) else { return (StatusCode::NOT_FOUND, "").into_response() };
    let kind = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (who, text) = message(query, kind, body);
    heard(n, false);
    if who.is_empty() || text.trim().is_empty() || !runs(p, n) { return "".into_response() }
    let got = ipc::ask(p, &target(n), "relay", json!({ "from": who, "text": text }), WAIT).await.unwrap_or_default();
    py::text_or_empty(&got["reply"]).into_response()
}

/// The same address opened on the phone: that it reaches this computer, before the shortcut is made.
pub fn tried(p: &Paths, token: &str) -> Response {
    let Some(n) = whose(p, token) else {
        return (StatusCode::NOT_FOUND, Html(page("Not this address", "This link is not one of your iMessage accounts' any more. Copy it again from the app, Settings, iMessage, Setup.", false))).into_response()
    };
    heard(n, true);
    Html(if runs(p, n) { page("Your iPhone reaches this PC", "Put this same address in the shortcut's Get Contents of URL. Then every message you get is answered from the PC.", true) }
        else { page("It reaches the PC, but the account is off", &format!("Start iMessage account #{n} in the app, then this works."), false) }).into_response()
}

fn page(title: &str, text: &str, ok: bool) -> String {
    let (colour, mark) = if ok { ("#34c759", "&#10003;") } else { ("#ff9f0a", "!") };
    format!(r#"<!doctype html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title>
<style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#0d0b14;color:#e9e6f2;
font-family:-apple-system,system-ui,sans-serif}}main{{max-width:340px;padding:28px;text-align:center}}
i{{display:inline-grid;place-items:center;width:64px;height:64px;border-radius:20px;font-style:normal;font-size:32px;
background:{colour}22;color:{colour};box-shadow:inset 0 0 0 1px {colour}66}}h1{{font-size:20px;margin:18px 0 8px}}
p{{margin:0;color:#a8a3b8;font-size:15px;line-height:1.45}}</style></head>
<body><main><i>{mark}</i><h1>{title}</h1><p>{text}</p></main></body></html>"#)
}

/// The addresses a phone could reach this computer at: Tailscale's first, which works away from home, then the Wi-Fi's.
fn addresses(port: u16) -> Vec<Value> {
    let mut out: Vec<(String, &str)> = Vec::new();
    // Where it would leave by for anywhere, and for Tailscale's own address, which is there on every computer that has it.
    for ip in ["192.0.2.1:9", "100.100.100.100:9"].into_iter().filter_map(system::leaves_by) {
        let kind = match ip.octets() { [100, 64..=127, ..] => "tailscale", [10, ..] | [172, 16..=31, ..] | [192, 168, ..] => "wifi", _ => continue };
        if !out.iter().any(|(_, k)| *k == kind) { out.insert(if kind == "tailscale" { 0 } else { out.len() }, (ip.to_string(), kind)) }
    }
    out.into_iter().map(|(ip, kind)| json!({ "url": format!("http://{ip}:{port}"), "kind": kind })).collect()
}

/// For Setup. `port`: the one it was asked at.
pub fn status(p: &Paths, port: Option<u16>) -> Answer {
    let web = config::base(p).ok().and_then(|c| get(&c, "services.webui").cloned()).unwrap_or_default();
    let bind = Some(py::text_or_empty(&web["bind"])).filter(|b| !b.is_empty()).unwrap_or("127.0.0.1".into());
    let port = port.or_else(|| u16::try_from(py::int(&web["port"])?).ok()).filter(|n| *n > 0).unwrap_or(8787);
    let open = !matches!(&*bind, "127.0.0.1" | "localhost" | "::1");
    Ok(json!({ "heard": *lock(&HEARD), "bind": bind, "open": open, "addresses": addresses(port) }).into())
}

/// All of one account's address, to paste into its shortcut, and a code of it for the phone's camera. `base`: where the page
/// was opened, which is how the phone gets here too when that is another device.
pub fn given(p: &Paths, n: i64, base: &str, port: Option<u16>) -> Answer {
    let v = env::read(p);
    let of = |k: &str| v.get(&format!("IMESSAGE_{k}_{n}")).map(|s| s.trim()).unwrap_or("");
    if !of("SERVER").eq_ignore_ascii_case("phone") || of("RELAY").is_empty() { return Ok(json!({ "ok": false, "reason": "That iMessage account does not go through an iPhone" }).into()) }
    let how = status(p, port)?.0;
    let base = base.trim().trim_end_matches('/');
    let here = !(base.starts_with("http://") || base.starts_with("https://")) || base.contains("127.0.0.1") || base.contains("localhost");
    let base = if here { how["addresses"][0]["url"].as_str().unwrap_or("") } else { base };
    let url = if base.is_empty() { String::new() } else { format!("{base}/relay/imessage/{}", of("RELAY")) };
    Ok(json!({ "ok": true, "url": url, "qr": if url.is_empty() { String::new() } else { system::code(&url) }, "open": how["open"], "bind": how["bind"], "addresses": how["addresses"], "heard": how["heard"].get(n.to_string()) }).into())
}

// ── Through a Mac ──

fn why(t: Trouble) -> String {
    let said = t.why();
    let has = |all: &[&str]| all.iter().any(|w| said.to_lowercase().contains(w));
    if matches!(t, Trouble::Slow) { "it did not answer in time".into() }
    else if has(&["certificate", "ssl", "tls"]) { "its HTTPS certificate was refused".into() }
    else if has(&["name or service not known", "failed to lookup", "no such host", "nodename", "dns"]) { "that address does not exist".into() }
    else if has(&["refused", "10061"]) { "nothing is listening there (is BlueBubbles Server running on the Mac?)".into() }
    else { said }
}

/// Whether BlueBubbles answers there with that password, and what it says of the Mac. Its password goes in the address, which
/// is how BlueBubbles takes it, and is never given back.
pub async fn connection(p: &Paths, body: &Value) -> Value {
    let no = |why: String| json!({ "ok": false, "reason": why });
    let mut password = py::text_or_empty(&body["password"]);
    // Editing one: left empty, it is the one it has.
    if password.is_empty() && let Ok(n) = py::text_or_empty(&body["index"]).parse::<u32>() { password = env::read(p).get(&format!("IMESSAGE_PASSWORD_{n}")).cloned().unwrap_or_default() }
    let Some(base) = address::bluebubbles(&py::text_or_empty(&body["server"])) else { return no("That is not a BlueBubbles address. It looks like https://xyz.trycloudflare.com or 192.168.1.20:1234.".into()) };
    if password.is_empty() { return no("Its password, as set in BlueBubbles Server on the Mac, is needed too.".into()) }
    let ask = async |what: &str| {
        let got = http::ask(&format!("{base}/api/v1/{what}?password={}", py::quote(&password, "")), &[("ngrok-skip-browser-warning".into(), "1".into())], None, Duration::from_secs(15)).await;
        got.map(|g| (g.status, serde_json::from_slice::<Value>(&g.body).ok()))
    };
    let nothing = |t| no(format!("Nothing answered at {base}: {}.", why(t)));
    match ask("ping").await {
        Err(t) => return nothing(t),
        Ok((401, _)) => return no("BlueBubbles answered, and refused that password.".into()),
        Ok((n @ 400.., _)) => return no(format!("Something answered there, but not BlueBubbles (HTTP {n}).")),
        Ok((_, pong)) => if !pong.is_some_and(|v| v.get("status").is_some()) { return no("Something answered there, but not BlueBubbles.".into()) },
    }
    let mac = match ask("server/info").await { Err(t) => return nothing(t), Ok((0..400, Some(mut v))) => v["data"].take(), Ok(_) => Value::Null };
    let of = |k: &str| py::text_or_empty(&mac[k]);
    let account = Some(of("detected_imessage")).filter(|a| !a.is_empty()).unwrap_or_else(|| of("detected_icloud"));
    let mut out = json!({ "ok": true, "server": base, "account": account, "macos": of("os_version"), "bluebubbles": of("server_version"), "private_api": py::truthy(&mac["private_api"]), "helper": py::truthy(&mac["helper_connected"]) });
    if account.is_empty() { out["warning"] = "The Mac does not seem to be signed in to iMessage.".into() }
    out
}
