//! Addresses people type or paste: an account's proxy (app/utils/proxies.py) and a BlueBubbles server (app/utils/bluebubbles.py).

/// `at`: the part between the scheme and the path, as it was written.
pub struct Url<'a> { pub scheme: String, pub at: &'a str, user: &'a str, pub password: &'a str, pub host: String, pub port: Option<u16>, pub path: &'a str }

impl Url<'_> { pub fn names_someone(&self) -> bool { !self.user.is_empty() || !self.password.is_empty() } }

/// As Python's urlsplit takes it apart. None: it is no address, or its port is no port.
pub fn split(s: &str) -> Option<Url<'_>> {
    let (scheme, rest) = s.split_once("://")?;
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')) { return None }
    let (whole, rest) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let path = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let (user, at) = whole.rsplit_once('@').unwrap_or(("", whole));
    let (user, password) = user.split_once(':').unwrap_or((user, ""));
    let (host, port) = match at.split_once('[') {
        Some((_, inside)) => { let (host, after) = inside.split_once(']')?; host.parse::<std::net::Ipv6Addr>().ok()?; (host, after.split_once(':').map_or("", |(_, p)| p)) }
        None => at.split_once(':').unwrap_or((at, "")),
    };
    let port = match port { "" => None, p if p.bytes().all(|c| c.is_ascii_digit()) => Some(p.parse().ok()?), _ => return None };
    Some(Url { scheme: scheme.to_lowercase(), at: whole, user, password, host: host.to_lowercase(), port, path })
}

/// A proxy, ready to be used.
#[derive(Clone)]
pub struct Proxy { pub scheme: String, pub host: String, pub port: u16, pub user: String, pub password: String }

/// None: it is no proxy. Without a scheme it is an http one.
pub fn proxy(given: &str) -> Option<Proxy> {
    let t = given.trim();
    let whole = if t.contains("://") { t.to_string() } else { format!("http://{t}") };
    let u = split(&whole).filter(|u| matches!(u.scheme.as_str(), "http" | "https" | "socks5" | "socks5h" | "socks4") && !u.host.is_empty())?;
    let plain = |s| crate::py::unquote(s);
    Some(Proxy { port: u.port.filter(|p| *p > 0)?, user: plain(u.user), password: plain(u.password), scheme: u.scheme, host: u.host })
}

/// Why an account can't go out through this one. Nothing at all is fine: no proxy.
pub fn proxy_problem(given: &str, platform: &str) -> Option<&'static str> {
    let t = given.trim();
    if t.is_empty() { return None }
    let Some(u) = proxy(t) else {
        return Some("That is not a proxy. Write it like http://user:pass@host:port or socks5://host:port.");
    };
    // What runs in a Chrome of its own: that takes a password for an http proxy, and has no way to take one for SOCKS.
    let chrome = matches!(platform, "snapchat" | "tiktok" | "instagram" | "x" | "reddit");
    (chrome && u.scheme.starts_with("socks") && !u.user.is_empty()).then_some("Chrome cannot use a password on a SOCKS proxy. Use an http:// one, or a SOCKS one with no password.")
}

/// A BlueBubbles address as its runner reads it: scheme, host and port. Typed bare, one on the network gets BlueBubbles'
/// own port and a domain gets https, as tunnels serve it (bluebubbles.js serverUrl()).
pub fn bluebubbles(given: &str) -> Option<String> {
    let s = given.trim();
    if s.is_empty() || s.contains(char::is_whitespace) { return None }
    let bare = s.split_once("://").is_none_or(|(p, _)| !p.starts_with(|c: char| c.is_ascii_alphabetic()) || !p.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')));
    let whole = if bare { format!("http://{s}") } else { s.to_string() };
    let u = split(&whole)?;
    let six = u.host.contains(':');
    if !matches!(u.scheme.as_str(), "http" | "https") || u.host.is_empty() || !six && (u.host.len() > 253 || !u.host.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))) { return None }
    let (mut scheme, mut port) = (u.scheme.as_str(), u.port.filter(|p| *p > 0));
    if bare && port.is_none() {
        let four = u.host.split('.').count() == 4 && u.host.split('.').all(|n| matches!(n.len(), 1..=3) && n.bytes().all(|c| c.is_ascii_digit()));
        if four || six || u.host.ends_with(".local") || !u.host.contains('.') { port = Some(1234) } else { scheme = "https" }
    }
    // The address of its API, copied whole.
    let path = u.path.to_ascii_lowercase().find("/api/v1").map_or(u.path, |i| &u.path[..i]).trim_end_matches('/');
    let host = if six { format!("[{}]", u.host) } else { u.host };
    Some(format!("{scheme}://{host}{}{path}", port.map_or(String::new(), |p| format!(":{p}"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_proxy() {
        for ok in ["", " ", "host:1", "http://u:p@h:80", "socks5://h:1080", "SOCKS5H://h:1", "u:p@1.2.3.4:8", "[::1]:80"] { assert!(proxy_problem(ok, "x").is_none(), "{ok}") }
        for no in ["host", "http://h", "ftp://h:1", "h:0", "h:99999", "h:80x", "://h:1", "http://:80", "a:b:c", "http://[::1:80"] { assert!(proxy_problem(no, "x").unwrap().starts_with("That is not"), "{no}") }
        assert!(proxy_problem("socks5://u:p@h:1", "x").unwrap().starts_with("Chrome"));
        assert!(proxy_problem("socks5://u:p@h:1", "discord").is_none());
        let p = proxy(" Socks5h://me:p%40s%s@[::1]:9/ ").unwrap();
        assert_eq!((&*p.scheme, &*p.host, p.port, &*p.user, &*p.password), ("socks5h", "::1", 9, "me", "p@s%s"));
    }
    #[test]
    fn a_mac() {
        let b = |s| bluebubbles(s).unwrap_or_default();
        assert_eq!([b("192.168.1.20"), b("mac:99"), b("Mac.local/"), b("abc.trycloudflare.com/")], ["http://192.168.1.20:1234", "http://mac:99", "http://mac.local:1234", "https://abc.trycloudflare.com"]);
        assert_eq!([b("https://a.b/x/API/v1/ping?q=1"), b("http://a.b:0/"), b("http://[::1]"), b("http://u:p@a.b:8/c//")], ["https://a.b/x", "http://a.b", "http://[::1]", "http://a.b:8/c"]);
        for no in ["", "a b", "ftp://a", "http://", "a_b", "a:b", "http://a:70000"] { assert_eq!(b(no), "", "{no}") }
    }
}
