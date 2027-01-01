//! The app's tools for an AI app, over MCP (app/utils/mcpserver.py): an AI app (Claude Desktop, Cursor and the like) starts this
//! as a small program and talks to it on its input and output, so nothing new listens on the network. It does no work itself:
//! each call is passed to the open app, which applies the limits (apptools.rs).
//!
//! Two generations of the protocol are in use, and an AI app may be on either. The current one (2026-07-28) has no handshake:
//! every request says its version in _meta. Older ones (2025-11-25 and before) open with initialize. Which it is comes from how
//! the client opens, as the spec's "dual-era" servers do.
use crate::{VERSION, apptools::TOOLS, paths::Paths, py};
use serde_json::{Map, Value, json};
use std::{fs, io::{self, BufRead, Read, Write}, net::{TcpStream, ToSocketAddrs}, process::ExitCode, time::Duration};

const MODERN: [&str; 1] = ["2026-07-28"];
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const SPEAKS: &str = "io.modelcontextprotocol/protocolVersion";
const CAN: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";

const NOT_JSON: i32 = -32700;
const INVALID: i32 = -32600;
const NO_METHOD: i32 = -32601;
const PARAMS: i32 = -32602;
const UNSUPPORTED: i32 = -32022;

const NOT_OPEN: &str = "LLMSelfbot is not open. Open it, then try again.";
const WAIT: Duration = Duration::from_secs(60);
/// The longest answer read from the app.
const MOST: u64 = 16 << 20;

/// Answers on its output until the AI app closes its input.
pub fn run() -> ExitCode {
    let p = Paths::find();
    let mut one = Connection::new(move |tool, args, who| call(&p, tool, args, who));
    let (mut from, mut out, mut line) = (io::stdin().lock(), io::stdout().lock(), Vec::new());
    loop {
        line.clear();
        if !matches!(from.read_until(b'\n', &mut line), Ok(n) if n > 0) { return ExitCode::SUCCESS }
        if line.trim_ascii().is_empty() { continue }
        let Some(answer) = one.hears(&line) else { continue };
        if writeln!(out, "{answer}").and_then(|_| out.flush()).is_err() { return ExitCode::SUCCESS }
    }
}

/// One tool run by the open app: {"ok": true, "result": …} or {"ok": false, "error": words}.
fn call(p: &Paths, tool: &str, args: &Value, who: &str) -> Value {
    let no = |why: &str| json!({ "ok": false, "error": why });
    // Where it said it is. Guessing the usual port could find another copy.
    let Some((host, port)) = fs::read(p.data.join("cache/panel.json")).ok().and_then(|t| serde_json::from_slice::<Value>(&t).ok())
        .and_then(|v| Some((v["host"].as_str().filter(|h| !h.is_empty()).unwrap_or("127.0.0.1").to_string(), u16::try_from(v["port"].as_u64()?).ok()?))) else { return no(NOT_OPEN) };
    match post(&host, port, &json!({ "tool": tool, "args": args, "who": who }).to_string()) {
        Ok((200..=299, body)) => serde_json::from_slice(&body).ok().filter(Value::is_object).unwrap_or_else(|| no("LLMSelfbot gave an answer that could not be read.")),
        // Something else has that port now, or a copy from before this existed.
        Err(_) | Ok((404, _)) => no(NOT_OPEN),
        Ok((code, _)) => no(&format!("LLMSelfbot could not do that (error {code}).")),
    }
}

/// Straight to this computer: a proxy set for the web must not be asked for it.
fn post(host: &str, port: u16, body: &str) -> io::Result<(u16, Vec<u8>)> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut s = None;
    for at in (host, port).to_socket_addrs()? { if let Ok(c) = TcpStream::connect_timeout(&at, WAIT) { s = Some(c); break } }
    let mut s = s.ok_or(io::ErrorKind::ConnectionRefused)?;
    s.set_read_timeout(Some(WAIT))?;
    s.set_write_timeout(Some(WAIT))?;
    let named = if host.contains(':') { format!("[{host}]") } else { host.into() };
    write!(s, "POST /api/apptools/call HTTP/1.1\r\nHost: {named}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nx-llmselfbot: 1\r\nConnection: close\r\n\r\n{body}", body.len())?;
    let mut s = io::BufReader::new(s.take(MOST));
    let mut line = String::new();
    s.read_line(&mut line)?;
    let code = line.split(' ').nth(1).and_then(|c| c.parse().ok()).ok_or_else(bad)?;
    let (mut long, mut chunks) = (None, false);
    loop {
        line.clear();
        if s.read_line(&mut line)? == 0 { return Err(bad()) }
        let Some((k, v)) = line.trim_end().split_once(':') else { break };
        if k.eq_ignore_ascii_case("content-length") { long = Some(v.trim().parse::<u64>().map_err(|_| bad())?) }
        chunks |= k.eq_ignore_ascii_case("transfer-encoding") && v.trim().eq_ignore_ascii_case("chunked");
    }
    let mut got = Vec::new();
    if chunks {
        loop {
            line.clear();
            s.read_line(&mut line)?;
            let n = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
            if n == 0 { return Ok((code, got)) }
            if s.by_ref().take(n).read_to_end(&mut got)? as u64 != n { return Err(bad()) }
            line.clear();
            s.read_line(&mut line)?;
        }
    }
    match long {
        Some(n) => if s.by_ref().take(n).read_to_end(&mut got)? as u64 != n { return Err(bad()) },
        None => { s.read_to_end(&mut got)?; }
    }
    Ok((code, got))
}

fn who_this_is() -> Value { json!({ "name": "llmselfbot", "title": "LLMSelfbot", "version": *VERSION }) }
fn error(id: &Value, code: i32, text: impl Into<String>) -> Value { json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text.into() } }) }
fn answer(id: &Value, result: Value) -> Value { json!({ "jsonrpc": "2.0", "id": id, "result": result }) }

/// What a line in gets as a line out.
struct Connection<F> { ask: F, legacy: bool, client: String }

impl<F: FnMut(&str, &Value, &str) -> Value> Connection<F> {
    fn new(ask: F) -> Self { Connection { ask, legacy: false, client: "An AI app".into() } }

    fn named(&mut self, info: &Value) {
        if !py::truthy(&info["name"]) { return }
        let name = py::text(if py::truthy(&info["title"]) { &info["title"] } else { &info["name"] });
        self.client = py::cut(&name, 40).into();
    }

    fn hears(&mut self, line: &[u8]) -> Option<Value> {
        let Ok(m) = serde_json::from_slice::<Value>(line) else { return Some(error(&Value::Null, NOT_JSON, "That was not JSON.")) };
        if m["jsonrpc"] != "2.0" { return Some(error(&m["id"], INVALID, "Not a JSON-RPC 2.0 message.")) }
        // An answer to something this never asked; and a notification (initialized, cancelled) needs nothing from this.
        let (Some(method), Some(id)) = (m.get("method"), m.get("id")) else { return None };
        Some(self.asked(id, method, &m["params"]))
    }

    fn asked(&mut self, id: &Value, method: &Value, params: &Value) -> Value {
        if !params.is_null() && !params.is_object() { return error(id, PARAMS, "params has to be an object.") }
        let method = match method.as_str() {
            Some("initialize") => return self.opens(id, params),
            Some("ping") => return answer(id, json!({})),
            Some(m @ ("server/discover" | "tools/list" | "tools/call")) => m,
            _ => return error(id, NO_METHOD, format!("There is no method called {}.", py::text(method))),
        };
        let meta = &params["_meta"];
        let modern = meta.get(SPEAKS);
        if let Some(asked) = modern {
            if !MODERN.iter().any(|v| asked == v) {
                let mut e = error(id, UNSUPPORTED, "Unsupported protocol version");
                e["error"]["data"] = json!({ "supported": MODERN.iter().chain(&LEGACY).collect::<Vec<_>>(), "requested": asked });
                return e;
            }
            if meta.get(CAN).is_none() { return error(id, PARAMS, format!("_meta is missing {CAN}.")) }
            self.named(&meta[CLIENT]);
        } else if !self.legacy { return error(id, PARAMS, format!("_meta is missing {SPEAKS}.")) }

        let mut result = match method {
            "server/discover" => json!({ "supportedVersions": MODERN, "capabilities": { "tools": {} }, "instructions": TOOLS["mcp"]["instructions"], "ttlMs": 3600000, "cacheScope": "public" }),
            "tools/list" if modern.is_some() => json!({ "tools": TOOLS["tools"], "ttlMs": 3600000, "cacheScope": "public" }),
            "tools/list" => json!({ "tools": TOOLS["tools"] }),
            _ => {
                let Some(name) = params["name"].as_str().filter(|n| TOOLS["tools"].as_array().is_some_and(|all| all.iter().any(|t| t["name"] == *n))) else {
                    return error(id, PARAMS, format!("Unknown tool: {}", py::text(&params["name"])));
                };
                let args = match &params["arguments"] {
                    Value::Null => json!({}),
                    a if a.is_object() => a.clone(),
                    _ => return error(id, PARAMS, format!("Invalid arguments for tool {name}: not an object.")),
                };
                self.runs(name, &args)
            }
        };
        if modern.is_some() {
            result["resultType"] = "complete".into();
            result["_meta"] = Value::Object(Map::from_iter([(SERVER.into(), who_this_is())]));
        }
        answer(id, result)
    }

    fn opens(&mut self, id: &Value, params: &Value) -> Value {
        self.legacy = true;
        self.named(&params["clientInfo"]);
        let version = LEGACY.iter().find(|v| params["protocolVersion"] == **v).unwrap_or(&LEGACY[0]);
        answer(id, json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": who_this_is(), "instructions": TOOLS["mcp"]["instructions"] }))
    }

    fn runs(&mut self, name: &str, args: &Value) -> Value {
        let got = (self.ask)(name, args, &self.client);
        let fine = py::truthy(&got["ok"]);
        let text = if fine { py::line(&got["result"]) } else if py::truthy(&got["error"]) { py::text(&got["error"]) } else { "That did not work.".into() };
        json!({ "content": [{ "type": "text", "text": text }], "isError": !fine })
    }
}
