//! Answers in the form the page knows: JSON, or `{"detail": "why"}` with a status.
use axum::{body::Body, http::{HeaderMap, StatusCode, header}, response::{IntoResponse, Response}};
use serde_json::{Value, json};
use std::io::Write;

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
/// The same for a yes or a no.
pub fn not_a_flag(place: &str, name: &str, got: &str) -> No { not_it("bool_parsing", "Input should be a valid boolean, unable to interpret input", place, name, got) }
fn not_it(kind: &str, why: &str, place: &str, name: &str, got: &str) -> No {
    No(StatusCode::UNPROCESSABLE_ENTITY, json!([{ "type": kind, "loc": [place, name], "msg": why, "input": got }]))
}
