//! Asking other computers for something, over HTTPS. The certificates and the proxy are the ones this computer has set.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Client, ClientBuilder, Proxy, dns::{Addrs, Name, Resolve, Resolving}, header::{HeaderMap, HeaderName, HeaderValue}, redirect::Policy};
pub use reqwest::{Method, Response, Upgraded};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, error::Error, fmt, io, net::{IpAddr, SocketAddr}, sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};
use tokio::time::timeout;
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::{Role, WebSocketConfig}};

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

/// What the secure connections are made with, set once for the whole program.
pub fn secure() {
    // Marked old for having no post-quantum keys. The one that has them, aws-lc, needs CMake to build and is much bigger.
    #[cfg(feature = "tls")]
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn client() -> ClientBuilder {
    secure();
    Client::builder().pool_max_idle_per_host(4).pool_idle_timeout(Duration::from_secs(60))
}

/// Made the first time something is asked: reading this computer's certificates takes a moment.
static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    // A key goes along with most questions, so an answer that points to another computer is not followed there.
    let same = Policy::custom(|a| {
        let last = a.previous().last();
        if a.previous().len() < 10 && last.is_some_and(|u| u.host_str() == a.url().host_str() && !(u.scheme() == "https" && a.url().scheme() == "http")) { a.follow() } else { a.stop() }
    });
    client().redirect(same).build().expect("a client")
});

/// For Hugging Face, over IPv4, and the other way. On some home connections IPv6 reaches its servers and is then cut as the
/// connection is made: three tries in four on the computer this was found on, and none in 44 over IPv4. Nothing falls back by
/// itself, because the connection did open.
static HUB: [LazyLock<Client>; 2] = [LazyLock::new(|| client().redirect(Policy::none()).local_address(Some([0, 0, 0, 0].into())).build().expect("a client")), LazyLock::new(|| client().redirect(Policy::none()).build().expect("a client"))];
static OTHER_WAY: AtomicBool = AtomicBool::new(false);

/// Where a name was found to be, all of it public (online/guard.rs). A page is read from there and from nowhere else: asked
/// again, the name could be the router's by now.
static FOUND: LazyLock<Mutex<There>> = LazyLock::new(Mutex::default);
type There = HashMap<String, (Instant, Vec<IpAddr>)>;
pub fn found(host: &str, all: Vec<IpAddr>) {
    let mut f = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    f.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(300));
    f.insert(host.into(), (Instant::now(), all));
}

struct Checked;
impl Resolve for Checked {
    fn resolve(&self, name: Name) -> Resolving {
        let there = FOUND.lock().unwrap_or_else(|e| e.into_inner()).get(name.as_str()).map(|(_, all)| all.clone());
        // One that nobody checked is no page's: it is the proxy this computer goes out by.
        Box::pin(async move { let all = match there { Some(all) => all, None => addresses(name.as_str()).await }; Ok(Box::new(all.into_iter().map(|a| SocketAddr::new(a, 0))) as Addrs) })
    }
}

/// Every address a name has. None at all when it can't be found.
pub async fn addresses(host: &str) -> Vec<IpAddr> {
    if WEB_AT.is_some() {
        // The made-up internet's names, as tests/contract/elsewhere.py has them.
        let all: &[[u8; 4]] = match host.split('.').next() { Some("nowhere") => &[], Some("inside") => &[[10, 0, 0, 7]], Some("half") => &[[93, 184, 216, 34], [192, 168, 1, 1]], _ => &[[93, 184, 216, 34]] };
        return all.iter().map(|a| (*a).into()).collect()
    }
    match timeout(Duration::from_secs(8), tokio::net::lookup_host((host, 0))).await { Ok(Ok(all)) => all.map(|a| a.ip()).collect(), _ => Vec::new() }
}

/// For pages anyone sends a link to: over IPv4, and any way there is.
static PAGES: [LazyLock<Client>; 2] = [LazyLock::new(|| client().redirect(Policy::none()).dns_resolver(Checked).local_address(Some([0, 0, 0, 0].into())).build().expect("a client")), LazyLock::new(|| client().redirect(Policy::none()).dns_resolver(Checked).build().expect("a client"))];

/// A page whose address was checked. Where it sends on to is not followed.
pub async fn page(url: &str, headers: &[(String, String)], four: bool, wait: Duration) -> Result<Response, Trouble> { open(&PAGES[!four as usize], Method::GET, url, headers, None, wait).await }

/// Where tests/contract/internet.py stands in for the internet: on this computer only.
static WEB_AT: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("LLMSELFBOT_WEB_AT").ok().filter(|a| a.starts_with("http://127.0.0.1:")));

/// Whether the internet is a made-up one, in the tests.
pub fn made_up() -> bool { WEB_AT.is_some() }

/// Where a question really goes: a made-up computer's own servers are in the made-up internet too.
fn place(url: &str) -> String {
    let Some(at) = &*WEB_AT else { return url.into() };
    let near = |u: &&str| crate::local::machine::made_up() && !url.starts_with(at.as_str()) && (u.starts_with("127.0.0.1:") || u.starts_with("localhost:"));
    match url.strip_prefix("https://").or_else(|| url.strip_prefix("http://").filter(near)) { Some(rest) => format!("{at}/{rest}"), None => url.into() }
}

pub fn user_agent() -> String { format!("LLMSelfbot/{}", *crate::VERSION) }

/// What goes along with a question. A form has its edge first, and then all of it; anything else what kind of thing it is.
pub enum Body { Json(String), Form(String, Vec<u8>), Raw(&'static str, Vec<u8>) }

/// Any status is an answer. `wait` is for it to begin, and again for each piece of it.
pub async fn ask(url: &str, headers: &[(String, String)], body: Option<Body>, wait: Duration) -> Result<Got, Trouble> {
    ask_as(if body.is_some() { Method::POST } else { Method::GET }, url, headers, body, wait).await
}

pub async fn ask_as(how: Method, url: &str, headers: &[(String, String)], body: Option<Body>, wait: Duration) -> Result<Got, Trouble> {
    whole(open(&CLIENT, how, url, headers, body, wait).await?, MOST, wait).await
}

/// The same, its answer still to be read: a piece at a time, for one that goes on for as long as a download does.
pub async fn begin(url: &str, body: Body, wait: Duration) -> Result<Response, Trouble> { open(&CLIENT, Method::POST, url, &[], Some(body), wait).await }

/// The same for something that is asked for.
pub async fn start(url: &str, headers: &[(String, String)], wait: Duration) -> Result<Response, Trouble> { open(&CLIENT, Method::GET, url, headers, None, wait).await }

/// One question of any kind, its answer as it comes, also when that sends on to somewhere else: whoever asks looks at where
/// before it goes there.
pub async fn once(how: Method, url: &str, headers: &[(String, String)], body: Option<Body>, wait: Duration) -> Result<Response, Trouble> { open(&HUB[1], how, url, headers, body, wait).await }

/// A way out for one account: through its own proxy, or as this computer goes out. Nothing is followed to somewhere else.
#[derive(Clone)]
pub struct Way(Client);
impl Way {
    pub fn out(by: Option<&crate::address::Proxy>) -> Result<Self, Trouble> {
        let Some(p) = by else { return Ok(Way(HUB[1].clone())) };
        let host = if p.host.contains(':') { format!("[{}]", p.host) } else { p.host.clone() };
        let mut proxy = Proxy::all(format!("{}://{host}:{}", p.scheme, p.port)).map_err(trouble)?;
        if !p.user.is_empty() { proxy = proxy.basic_auth(&p.user, &p.password) }
        client().redirect(Policy::none()).proxy(proxy).build().map(Way).map_err(trouble)
    }
    pub async fn ask(&self, how: Method, url: &str, headers: &[(String, String)], body: Option<Body>, most: usize, wait: Duration) -> Result<Got, Trouble> { whole(open(&self.0, how, url, headers, body, wait).await?, most, wait).await }
    /// Its answer as it comes (`piece`).
    pub async fn start(&self, url: &str, headers: &[(String, String)], wait: Duration) -> Result<Response, Trouble> { open(&self.0, Method::GET, url, headers, None, wait).await }
    pub async fn socket(&self, url: &str, headers: &[(String, String)], wait: Duration) -> Result<Socket, Trouble> { shaken(&self.0, url, headers, wait).await }
}

pub type Socket = WebSocketStream<Upgraded>;

/// A WebSocket, the certificates and the proxy as for anything else.
pub async fn socket(url: &str, headers: &[(String, String)], wait: Duration) -> Result<Socket, Trouble> { shaken(&CLIENT, url, headers, wait).await }

async fn shaken(with: &Client, url: &str, headers: &[(String, String)], wait: Duration) -> Result<Socket, Trouble> {
    let key = STANDARD.encode(std::array::from_fn::<u8, 16, _>(|_| getrandom::u32().unwrap_or(1) as u8));
    let mut all = headers.to_vec();
    all.extend([("connection", "Upgrade"), ("upgrade", "websocket"), ("sec-websocket-version", "13"), ("sec-websocket-key", &*key)].map(|(k, v)| (k.into(), v.into())));
    let a = open(with, Method::GET, url, &all, None, wait).await?;
    if a.status().as_u16() != 101 { return Err(Trouble::Broke(format!("it answered {}", a.status().as_u16()))) }
    let yes = STANDARD.encode(Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11")));
    if a.headers().get("sec-websocket-accept").and_then(|v| v.to_str().ok()) != Some(&yes) { return Err(Trouble::Broke("it is no WebSocket".into())) }
    let over = timeout(wait, a.upgrade()).await.map_err(|_| Trouble::Slow)?.map_err(trouble)?;
    Ok(WebSocketStream::from_raw_socket(over, Role::Client, Some(WebSocketConfig::default().read_buffer_size(16 << 10).max_message_size(Some(MOST)))).await)
}

/// Something of Hugging Face's, or of where it keeps its files. Where it sends on to is not followed.
pub async fn hub(url: &str, headers: &[(String, String)], wait: Duration) -> Result<Response, Trouble> {
    let way = OTHER_WAY.load(Relaxed);
    let got = open(&HUB[way as usize], Method::GET, url, headers, None, wait).await;
    // Tried the other way from here on, which is all a network with no IPv4 needs.
    if matches!(got, Err(Trouble::Unreachable(_) | Trouble::Broke(_))) { OTHER_WAY.store(!way, Relaxed) }
    got
}

/// A small page of settings, over IPv4 as for the hub, wherever it has moved to. What it says is trusted with a password, so
/// it is never followed to an address without HTTPS.
pub async fn settings(url: &str, headers: &[(String, String)], wait: Duration) -> Result<Got, Trouble> {
    let mut at = url.to_string();
    for _ in 0..8 {
        let a = open(&HUB[0], Method::GET, &at, headers, None, wait).await?;
        match on_to(&a)? { Some(to) => at = to, None => return whole(a, 1 << 20, wait).await }
    }
    Err(Trouble::Broke("it is sent on too many times".into()))
}

/// Where an answer sends on to, if it does.
fn on_to(a: &Response) -> Result<Option<String>, Trouble> {
    let to = a.headers().get("location").and_then(|v| a.url().join(v.to_str().ok()?).ok()).filter(|_| a.status().is_redirection());
    match to { Some(to) if to.scheme() != "https" => Err(Trouble::Broke("it is sent on to an address without HTTPS".into())), to => Ok(to.map(String::from)) }
}

/// A file to fetch, wherever it has moved to: no key goes along with this. It is read as it comes.
pub async fn get(url: &str, wait: Duration) -> Result<Response, Trouble> {
    let mut at = url.to_string();
    for _ in 0..8 {
        let a = open(&CLIENT, Method::GET, &at, &[], None, wait).await?;
        match on_to(&a)? { Some(to) => at = to, None => return Ok(a) }
    }
    Err(Trouble::Broke("it is sent on too many times".into()))
}

/// The next piece of an answer. None: that was all of it.
pub async fn piece(a: &mut Response, wait: Duration) -> Result<Option<impl AsRef<[u8]> + use<>>, Trouble> { timeout(wait, a.chunk()).await.map_err(|_| Trouble::Slow)?.map_err(trouble) }

/// All that is left of an answer, up to so much.
pub async fn whole(mut a: Response, most: usize, wait: Duration) -> Result<Got, Trouble> {
    let (status, headers, mut all) = (a.status().as_u16(), std::mem::take(a.headers_mut()), Vec::new());
    while let Some(piece) = piece(&mut a, wait).await? {
        if all.len() + piece.as_ref().len() > most { return Err(Trouble::Broke("the answer is too big".into())) }
        all.extend_from_slice(piece.as_ref());
    }
    Ok(Got { status, headers, body: all })
}

async fn open(with: &Client, how: Method, url: &str, headers: &[(String, String)], body: Option<Body>, wait: Duration) -> Result<Response, Trouble> {
    let broke = |e: &dyn Error| Trouble::Broke(e.to_string());
    let mut h = HeaderMap::new();
    for (k, v) in headers { h.insert(HeaderName::try_from(k.as_str()).map_err(|e| broke(&e))?, HeaderValue::from_str(v).map_err(|e| broke(&e))?); }
    h.entry("accept").or_insert(HeaderValue::from_static("application/json"));
    h.entry("user-agent").or_insert(HeaderValue::from_str(&user_agent()).map_err(|e| broke(&e))?);
    // One near by gets a new connection each time. Many of them send an answer in two parts, and on a connection that stays
    // open the second waits 40 ms and more for word that the first arrived. A new one costs a tenth of a millisecond.
    if url.starts_with("http://") { h.entry("connection").or_insert(HeaderValue::from_static("close")); }
    let mut r = with.request(how, place(url)).headers(h);
    match body {
        Some(Body::Json(b)) => r = r.header("content-type", "application/json").body(b),
        Some(Body::Form(edge, b)) => r = r.header("content-type", format!("multipart/form-data; boundary={edge}")).body(b),
        Some(Body::Raw(kind, b)) => r = r.header("content-type", kind).body(b),
        None => {}
    }
    timeout(wait, r.send()).await.map_err(|_| Trouble::Slow)?.map_err(trouble)
}

fn trouble(e: reqwest::Error) -> Trouble {
    if e.is_timeout() { return Trouble::Slow }
    // The one it all came from says it plainest: "Connection refused", not "error sending request". Never the address: a
    // key or a password can be in it.
    let e = e.without_url();
    let mut why: &(dyn Error + 'static) = &e;
    while let Some(w) = why.source() { why = w }
    let said = why.downcast_ref::<io::Error>().map_or_else(|| why.to_string(), crate::py::os_error);
    if e.is_connect() { Trouble::Unreachable(said) } else { Trouble::Broke(said) }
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
