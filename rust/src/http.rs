//! Asking other computers for something, over HTTPS. The certificates and the proxy are the ones this computer has set.
use reqwest::{Client, Method, header::{HeaderMap, HeaderName, HeaderValue}, redirect::Policy};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{error::Error, fmt, sync::LazyLock, time::Duration};
use tokio::time::timeout;

pub struct Got { pub status: u16, pub headers: HeaderMap, pub body: Vec<u8> }

/// Why there was no answer.
#[derive(Debug)]
pub enum Trouble { Unreachable(String), Slow, Broke(String), NotJson }

impl Trouble {
    /// What the pages have always called it: the name Python has for the same thing.
    pub fn name(&self) -> &'static str {
        match self { Trouble::Unreachable(_) => "URLError", Trouble::Slow => "TimeoutError", Trouble::Broke(_) => "RemoteDisconnected", Trouble::NotJson => "JSONDecodeError" }
    }
    pub fn why(&self) -> String {
        match self { Trouble::Unreachable(w) | Trouble::Broke(w) => w.clone(), Trouble::Slow => "timed out".into(), Trouble::NotJson => "that is not JSON".into() }
    }
}

/// The biggest answer that is read.
const MOST: usize = 32 << 20;

/// Made the first time something is asked: reading this computer's certificates takes a moment.
static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    // Marked old for having no post-quantum keys. The one that has them, aws-lc, needs CMake to build and is much bigger.
    #[cfg(feature = "tls")]
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // A key goes along with most questions, so an answer that points to another computer is not followed there.
    let same = Policy::custom(|a| {
        let last = a.previous().last();
        if a.previous().len() < 10 && last.is_some_and(|u| u.host_str() == a.url().host_str() && !(u.scheme() == "https" && a.url().scheme() == "http")) { a.follow() } else { a.stop() }
    });
    Client::builder().redirect(same).pool_max_idle_per_host(4).pool_idle_timeout(Duration::from_secs(60)).build().expect("a client")
});

/// Where tests/contract/internet.py stands in for the internet: on this computer only.
static WEB_AT: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("LLMSELFBOT_WEB_AT").ok().filter(|a| a.starts_with("http://127.0.0.1:")));

pub fn user_agent() -> String { format!("LLMSelfbot/{}", crate::VERSION) }

/// What goes along with a question. A form has its edge first, and then all of it.
pub enum Body { Json(String), Form(String, Vec<u8>) }

/// Any status is an answer. `wait` is for it to begin, and again for each piece of it.
pub async fn ask(url: &str, headers: &[(String, String)], body: Option<Body>, wait: Duration) -> Result<Got, Trouble> {
    let broke = |e: &dyn Error| Trouble::Broke(e.to_string());
    let mut h = HeaderMap::new();
    for (k, v) in headers { h.insert(HeaderName::try_from(k.as_str()).map_err(|e| broke(&e))?, HeaderValue::from_str(v).map_err(|e| broke(&e))?); }
    h.entry("accept").or_insert(HeaderValue::from_static("application/json"));
    h.entry("user-agent").or_insert(HeaderValue::from_str(&user_agent()).map_err(|e| broke(&e))?);
    let url = match (&*WEB_AT, url.strip_prefix("https://")) { (Some(at), Some(rest)) => format!("{at}/{rest}"), _ => url.into() };
    let mut r = CLIENT.request(if body.is_some() { Method::POST } else { Method::GET }, url).headers(h);
    match body {
        Some(Body::Json(b)) => r = r.header("content-type", "application/json").body(b),
        Some(Body::Form(edge, b)) => r = r.header("content-type", format!("multipart/form-data; boundary={edge}")).body(b),
        None => {}
    }
    let mut a = timeout(wait, r.send()).await.map_err(|_| Trouble::Slow)?.map_err(trouble)?;
    let (status, headers, mut all) = (a.status().as_u16(), std::mem::take(a.headers_mut()), Vec::new());
    while let Some(piece) = timeout(wait, a.chunk()).await.map_err(|_| Trouble::Slow)?.map_err(trouble)? {
        if all.len() + piece.len() > MOST { return Err(Trouble::Broke("the answer is too big".into())) }
        all.extend_from_slice(&piece);
    }
    Ok(Got { status, headers, body: all })
}

fn trouble(e: reqwest::Error) -> Trouble {
    if e.is_timeout() { return Trouble::Slow }
    // The one it all came from says it plainest: "Connection refused", not "error sending request".
    let mut why: &dyn Error = &e;
    while let Some(w) = why.source() { why = w }
    if e.is_connect() { Trouble::Unreachable(why.to_string()) } else { Trouble::Broke(why.to_string()) }
}

impl Got {
    pub fn text(&self) -> String { String::from_utf8_lossy(&self.body).into_owned() }
    pub fn json(&self) -> Result<Value, Trouble> { serde_json::from_str(&self.text()).map_err(|_| Trouble::NotJson) }

    /// Only these fields of it, wherever they are. OpenRouter's list of models is a megabyte, of which the names are 15 kB.
    pub fn json_of(&self, fields: &[&str]) -> Result<Value, Trouble> {
        let text = self.text();
        let mut from = serde_json::Deserializer::from_str(&text);
        Only(fields).deserialize(&mut from).and_then(|v| from.end().map(|()| v)).map_err(|_| Trouble::NotJson)
    }
}

#[derive(Clone, Copy)]
struct Only<'a>(&'a [&'a str]);

impl<'de> DeserializeSeed<'de> for Only<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> { d.deserialize_any(self) }
}

impl<'de> Visitor<'de> for Only<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("JSON") }
    fn visit_unit<E>(self) -> Result<Value, E> { Ok(Value::Null) }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> { Ok(v.into()) }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> { Ok(v.into()) }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> { Ok(v.into()) }
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> { serde_json::Number::from_f64(v).map(Value::Number).ok_or_else(|| E::custom("not a number")) }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> { Ok(v.into()) }
    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = all.next_element_seed(self)? { out.push(v) }
        Ok(out.into())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = all.next_key::<std::borrow::Cow<str>>()? { if self.0.contains(&&*k) { let v = all.next_value_seed(self)?; out.insert(k.into_owned(), v); } else { all.next_value::<IgnoredAny>()?; } }
        Ok(out.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_what_is_asked_for() {
        let of = |t: &str| Got { status: 200, headers: HeaderMap::new(), body: t.into() }.json_of(&["data", "id"]);
        assert_eq!(of(r#" {"object":"list","data":[{"id":"a\u00e9","x":{"id":1}},{"id":null},7,"s",-1.5,true],"id":[]} "#).unwrap().to_string(), r#"{"data":[{"id":"aé"},{"id":null},7,"s",-1.5,true],"id":[]}"#);
        for t in ["", "<html>", "{\"data\":[", "[] x", "{\"x\":}"] { assert!(of(t).is_err(), "{t}") }
    }
}
