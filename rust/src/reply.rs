//! Answers in the form the page knows: JSON, or `{"detail": "why"}` with a status.
use axum::{body::Body, http::{HeaderMap, StatusCode, header}, response::{IntoResponse, Response}};
use serde_json::{Value, json};
use std::{fs::File, io::{self, Read, Seek, SeekFrom, Write}, path::PathBuf, time::UNIX_EPOCH};
use tokio::{io::AsyncReadExt, task::spawn_blocking};
use tokio_util::io::ReaderStream;

pub struct No(pub StatusCode, pub Value);
/// An answer, and what Python has to hear before it goes out.
pub struct Done(pub Value, pub Option<Value>);
impl From<Value> for Done { fn from(v: Value) -> Self { Done(v, None) } }
pub type Answer = Result<Done, No>;

pub fn no<T>(status: u16, why: impl Into<String>) -> Result<T, No> {
    Err(No(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), Value::String(why.into())))
}

pub fn send(status: StatusCode, body: &Value) -> Response {
    (status, [(header::CONTENT_TYPE, "application/json")], Body::from(body.to_string())).into_response()
}

pub fn answer(a: Answer, small: bool) -> Response {
    let (status, body) = match a { Ok(Done(v, _)) => (StatusCode::OK, v), Err(No(s, why)) => (s, json!({ "detail": why })) };
    if !small { return send(status, &body) }
    let text = body.to_string();
    if text.len() < 1024 { return send(status, &body) }
    (status, [(header::CONTENT_TYPE, "application/json"), (header::CONTENT_ENCODING, "gzip"), (header::VARY, "Accept-Encoding")], gzip(text.as_bytes())).into_response()
}

/// What goes with the question for a file: which part of it, and which one the page has already.
pub struct Part { range: String, only_if: String, has: String }
impl Part {
    pub fn of(h: &HeaderMap) -> Part { let of = |n| h.get(n).and_then(|v| v.to_str().ok()).unwrap_or("").trim().to_string(); Part { range: of(header::RANGE), only_if: of(header::IF_RANGE), has: of(header::IF_NONE_MATCH) } }
}

/// A file, or the part of it that was asked for: a video is played from the middle.
pub async fn file(path: PathBuf, part: Part, keep: &'static str) -> Response {
    /// What is no bigger goes out in one piece.
    const PIECE: u64 = 256 << 10;
    let kind = match &path.extension().unwrap_or_default().to_string_lossy().to_lowercase()[..] {
        "jpg" | "jpeg" => "image/jpeg", "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp", "avif" => "image/avif", "mp4" | "m4v" => "video/mp4", "webm" => "video/webm", "wav" => "audio/wav", "json" => "application/json", "zip" => "application/zip", _ => "application/octet-stream",
    };
    let read = spawn_blocking(move || -> io::Result<Response> {
        let mut f = File::open(path)?;
        let m = f.metadata()?;
        if !m.is_file() { return Err(io::ErrorKind::NotFound.into()) }
        let (size, at) = (m.len(), m.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos());
        let mark = format!("\"{at:x}-{size:x}\"");
        let head = |status, n: u64| Response::builder().status(status).header(header::CONTENT_TYPE, kind).header(header::CACHE_CONTROL, keep).header(header::ACCEPT_RANGES, "bytes").header(header::ETAG, &mark).header(header::CONTENT_LENGTH, n);
        let made = |r: Result<Response, axum::http::Error>| r.map_err(io::Error::other);
        if part.has.split(',').any(|h| h.trim() == mark) { return made(Response::builder().status(304).header(header::CACHE_CONTROL, keep).header(header::ETAG, &mark).body(Body::empty())) }
        let asked = if part.only_if.is_empty() || part.only_if == mark { range(&part.range, size) } else { None };
        let (from, n, out) = match asked {
            Some(None) => return made(Response::builder().status(416).header(header::CONTENT_TYPE, "text/plain; charset=utf-8").header(header::CONTENT_RANGE, format!("bytes */{size}")).body(Body::empty())),
            Some(Some((from, to))) => (from, to - from, head(206, to - from).header(header::CONTENT_RANGE, format!("bytes {from}-{}/{size}", to - 1))),
            None => (0, size, head(200, size)),
        };
        f.seek(SeekFrom::Start(from))?;
        if n > PIECE { return made(out.body(Body::from_stream(ReaderStream::with_capacity(tokio::fs::File::from_std(f).take(n), PIECE as usize)))) }
        let mut all = Vec::with_capacity(n as usize);
        f.take(n).read_to_end(&mut all)?;
        made(out.body(all.into()))
    }).await;
    match read { Ok(Ok(r)) => r, _ => answer(no(404, "It is not there any more."), false) }
}

/// "bytes=5-9", "bytes=5-" and "bytes=-5", from the first to after the last: `Some(None)` when it has no such part, and
/// nothing for anything else, which gets it whole.
fn range(asked: &str, size: u64) -> Option<Option<(u64, u64)>> {
    let (a, b) = asked.strip_prefix("bytes=")?.split_once('-')?;
    let (from, to) = match (a.trim(), b.trim()) {
        ("", b) => (size.saturating_sub(b.parse().ok()?), size),
        (a, "") => (a.parse().ok()?, size),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.saturating_add(1)),
    };
    if to <= from && from < size { return None }
    Some((from < size).then_some((from, to.min(size))))
}

pub fn gzip(raw: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::GzEncoder::new(Vec::with_capacity(raw.len() / 3), flate2::Compression::fast());
    let _ = z.write_all(raw);
    z.finish().unwrap_or_default()
}

/// Whether the asker takes this way of packing an answer.
pub fn takes(h: &HeaderMap, what: &str) -> bool {
    h.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|e| {
        let mut parts = e.split(';').map(str::trim);
        parts.next() == Some(what) && !parts.any(|q| q.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0))
    })
}

/// A number in an address that is not one, in FastAPI's own words.
pub fn not_a_number(place: &str, name: &str, got: &str) -> No { not_it("int_parsing", "Input should be a valid integer, unable to parse string as an integer", place, name, got) }
/// The same for one that may have a point in it.
pub fn not_a_float(place: &str, name: &str, got: &str) -> No { not_it("float_parsing", "Input should be a valid number, unable to parse string as a number", place, name, got) }
/// The same for a yes or a no.
pub fn not_a_flag(place: &str, name: &str, got: &str) -> No { not_it("bool_parsing", "Input should be a valid boolean, unable to interpret input", place, name, got) }
fn not_it(kind: &str, why: &str, place: &str, name: &str, got: &str) -> No {
    No(StatusCode::UNPROCESSABLE_ENTITY, json!([{ "type": kind, "loc": [place, name], "msg": why, "input": got }]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts_of_a_file() {
        let of = |r: &str| range(&format!("bytes={r}"), 100);
        assert_eq!([of("0-9"), of("90-"), of("-10"), of("95-200"), of("-500")], [Some(Some((0, 10))), Some(Some((90, 100))), Some(Some((90, 100))), Some(Some((95, 100))), Some(Some((0, 100)))]);
        assert_eq!([of("100-"), of("-0"), of("9-2"), of("0-1,5-6"), of("-"), range("lines=1-2", 100), range("", 100)], [Some(None), Some(None), None, None, None, None, None]);
    }
}
