//! The interface, from inside the program (build.rs packs it).
use axum::{body::Body, http::{HeaderMap, HeaderValue, StatusCode, header}, response::{IntoResponse, Response}};
use std::io::Read;
use crate::reply::{gzip, takes};

pub struct File { pub name: &'static str, pub mime: &'static str, pub len: usize, pub packed: bool, pub bytes: &'static [u8] }
include!(concat!(env!("OUT_DIR"), "/ui.rs"));

// A built file's name changes when what is in it does, so it can be kept for good; the page itself, which names them, never.
const FOR_GOOD: &str = "public, max-age=31536000, immutable";
const NEVER: &str = "no-cache, no-store, must-revalidate";

fn find(name: &str) -> Option<&'static File> { FILES.binary_search_by(|f| f.name.cmp(name)).ok().map(|i| &FILES[i]) }

/// A checkout has none before it has been built.
pub fn is_built() -> bool { find("index.html").is_some() }

/// The file an address names, or the page: its own addresses are all the same file.
pub fn serve(path: &str, asked: &HeaderMap) -> Response {
    let name = path.trim_start_matches('/');
    let asset = name.starts_with("assets/");
    let Some(f) = find(name).or_else(|| if asset { None } else { find("index.html") }) else {
        if asset { return (StatusCode::NOT_FOUND, "Not Found").into_response() }
        return (StatusCode::OK, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], "<html><body style='font-family:sans-serif;background:#0b0b10;color:#eee;padding:2rem'><h1>Web UI not built</h1><p>Run <code>cd webui && npm install && npm run build</code>, then build again.</p></body></html>").into_response();
    };
    // A browser asks for Brotli only of this computer or over HTTPS: a phone on the same Wi-Fi gets gzip.
    let (body, how) = match f.packed {
        false => (Body::from(f.bytes), None),
        true if takes(asked, "br") => (Body::from(f.bytes), Some("br")),
        true => tokio::task::block_in_place(|| {
            let raw = unpack(f);
            if takes(asked, "gzip") { (Body::from(gzip(&raw)), Some("gzip")) } else { (Body::from(raw), None) }
        }),
    };
    let mut r = (StatusCode::OK, body).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(f.mime));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if asset { FOR_GOOD } else { NEVER }));
    if f.packed { h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding")); }
    if let Some(how) = how { h.insert(header::CONTENT_ENCODING, HeaderValue::from_static(how)); }
    if !asset { h.insert(header::PRAGMA, HeaderValue::from_static("no-cache")); }
    r
}

fn unpack(f: &File) -> Vec<u8> {
    let mut raw = Vec::with_capacity(f.len);
    let _ = brotli::Decompressor::new(f.bytes, 1 << 16).read_to_end(&mut raw);
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ask(path: &str, how: &'static str) -> Response { serve(path, &HeaderMap::from_iter([(header::ACCEPT_ENCODING, HeaderValue::from_static(how))])) }
    #[test]
    fn every_file_unpacks_to_what_it_was() {
        assert!(FILES.is_sorted_by(|a, b| a.name < b.name));
        for f in FILES { assert_eq!(if f.packed { unpack(f).len() } else { f.bytes.len() }, f.len, "{}", f.name) }
    }
    #[test]
    fn in_what_the_browser_takes() {
        if FILES.is_empty() { return }
        for (says, gets) in [("gzip, deflate, br, zstd", Some("br")), ("gzip, deflate", Some("gzip")), ("br;q=0, gzip", Some("gzip")), ("", None)] {
            let r = ask("/", says);
            assert_eq!(r.headers().get(header::CONTENT_ENCODING).map(|v| v.to_str().unwrap()), gets, "{says}");
            assert_eq!(r.headers()[header::CACHE_CONTROL], NEVER);
        }
    }
    #[test]
    fn any_address_is_the_page_but_a_missing_asset_is_missing() {
        if FILES.is_empty() { return }
        assert_eq!(ask("/some/page", "br").headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(ask("/assets/gone.js", "br").status(), StatusCode::NOT_FOUND);
        let js = FILES.iter().find(|f| f.name.starts_with("assets/") && f.name.ends_with(".js")).unwrap();
        assert_eq!(ask(&format!("/{}", js.name), "br").headers()[header::CACHE_CONTROL], FOR_GOOD);
    }
}
