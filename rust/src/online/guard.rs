//! Where it may go: http and https, to public addresses only (app/utils/web/guard.py). A link anyone sends is opened on this
//! computer, where http://127.0.0.1:8787 is the panel itself and http://192.168.1.1 the router, and what comes back goes into a
//! reply. So every address a name has must be a public one, for every step a link sends on to as well, and it is those very
//! addresses that are connected to: a name can't be somewhere else a moment later.
use crate::http;
use reqwest::Url;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Names that only ever mean a machine nearby.
const NEAR: [&str; 8] = [".localhost", ".local", ".internal", ".lan", ".home", ".home.arpa", ".corp", ".intranet"];

/// What is near, for a browser that is to find none of it, in its sockets and workers neither.
pub fn near() -> Vec<String> {
    let of = |before: &'static str, some: std::ops::Range<u8>| some.map(move |n| format!("{before}{n}.*"));
    NEAR.iter().map(|n| format!("*{n}")).chain(["localhost", "0.*", "10.*", "127.*", "169.254.*", "192.168.*", "[::1]"].map(String::from)).chain(of("172.", 16..32)).chain(of("100.", 64..128)).collect()
}

/// An address on the public internet, by the lists of who has which.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => four(ip),
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(|| six(ip), four),
    }
}

fn four(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    !(a == 0 || a == 10 || a == 127 || a >= 224 || (a, b) == (169, 254) || a == 172 && (16..32).contains(&b) || (a, b) == (192, 168) || a == 100 && (64..128).contains(&b)
        || (a, b, c) == (192, 0, 0) && !matches!(d, 9 | 10) || (a, b, c) == (192, 0, 2) || a == 198 && matches!(b, 18 | 19) || (a, b, c) == (198, 51, 100) || (a, b, c) == (203, 0, 113))
}

fn six(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // All of the public ones are in 2000::/3. In there are examples, and old ways to reach an IPv4 address.
    s[0] >> 13 == 1 && !(s[0] == 0x2002 || (s[0], s[1]) == (0x2001, 0xdb8) || s[0] == 0x3fff && s[1] < 0x1000
        || s[0] == 0x2001 && s[1] < 0x200 && !(matches!(ip.to_bits(), 0x2001_0001_0000_0000_0000_0000_0000_0001 | 0x2001_0001_0000_0000_0000_0000_0000_0002) || s[1] == 3 || (s[1], s[2]) == (4, 0x112) || (0x20..0x40).contains(&s[1])))
}

/// The link, when it may be opened as far as can be told without looking its name up, or why not.
pub fn link(url: &str) -> Result<Url, String> {
    let no = |why: &str| Err(why.to_string());
    let scheme = url.split(':').next().unwrap_or("").to_lowercase();
    if scheme != "http" && scheme != "https" { return no("only http and https links") }
    let u = match Url::parse(url) { Ok(u) => u, Err(e) if e.to_string() == "empty host" => return no("a link with no site"), Err(_) => return no("not a link") };
    let host = u.host_str().unwrap_or("").trim_end_matches('.').to_string();
    if host.is_empty() { return no("a link with no site") }
    if !u.username().is_empty() || u.password().is_some_and(|p| !p.is_empty()) { return no("a link with a login in it") }
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => if public(ip) { Ok(u) } else { no("an address inside this computer or network") },
        Err(_) if host == "localhost" || !host.contains('.') || NEAR.iter().any(|n| host.ends_with(n)) => no("a name that only means something on this network"),
        Err(_) => Ok(u),
    }
}

/// The same with its name looked up. Where it was found is kept for whoever connects to it (http::page).
pub async fn check(url: &str) -> Result<Url, String> {
    let u = link(url.trim())?;
    let host = u.host_str().unwrap_or("").to_string();
    if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() { return Ok(u) }
    let all = http::addresses(&host).await;
    if all.is_empty() { return Err(format!("{} could not be found", host.trim_end_matches('.'))) }
    if !all.iter().all(|a| public(*a)) { return Err(format!("{} points inside this computer or network", host.trim_end_matches('.'))) }
    http::found(&host, all);
    Ok(u)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nowhere_private() {
        for u in ["http://127.0.0.1:8787/api/accounts", "http://localhost:8787/", "http://192.168.1.1/admin", "http://10.0.0.7/", "http://[::1]/", "http://[fe80::1]/", "http://169.254.169.254/latest/meta-data", "file:///C:/Windows/win.ini", "javascript:alert(1)",
            "https://nas.local/", "https://intranet/", "https://me:secret@example.com/", "http://[::ffff:127.0.0.1]/", "http://2130706433/", "http://0x7f.1/", "http://127.1/", "http://example.com\\@127.0.0.1:80\\@x/../", "http://nas.local./", "http://LOCALHOST/", "http://", "https:///", "",
            "http://[fc00::1]/", "http://[64:ff9b::7f00:1]/", "http://[2002:7f00:1::]/", "http://100.64.0.1/", "http://0.0.0.0/", "http://224.0.0.1/", "http://[ff02::1]/", "http://[fec0::1]/", "http://[2001:db8::1]/"] {
            let to = link(u).map(|u| u.host_str().unwrap().to_string());
            assert!(to.is_err() || u.contains("example.com\\") && to == Ok("example.com".into()), "{u}: {to:?}");
        }
        for u in ["https://www.example.com/a?b=1", "http://93.184.216.34/", "http://[2606:2800:220:1:248:1893:25c8:1946]/", "http://192.0.0.9/", "http://[2001:20::1]/", "http://172.32.0.1/"] { assert!(link(u).is_ok(), "{u}") }
    }
}
