//! A proxy with a password, for a browser that has no way to be given one. Chrome asks a person for it, and answering in their place
//! means every single request of every page waits on this program. So it is given a door on this computer, which asks for nothing and
//! puts the password on what goes through; that also does for SOCKS, where Chrome knows no passwords at all.
use crate::{address::{Proxy, split}, way::{Both, through}};
use std::{io, net::Ipv4Addr, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional}, net::{TcpListener, TcpStream}, task::AbortHandle, time::timeout};

const THROUGH: Duration = Duration::from_secs(20);

/// Open until it is dropped.
pub(super) struct Door { pub port: u16, open: AbortHandle }
impl Drop for Door { fn drop(&mut self) { self.open.abort() } }

impl Door {
    pub(super) async fn to(p: Proxy) -> io::Result<Door> {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = l.local_addr()?.port();
        let open = tokio::spawn(async move {
            while let Ok((from, _)) = l.accept().await { let p = p.clone(); tokio::spawn(async move { let _ = passes(from, &p).await; }); }
        }).abort_handle();
        Ok(Door { port, open })
    }
}

async fn passes(mut from: TcpStream, p: &Proxy) -> io::Result<()> {
    let _ = from.set_nodelay(true);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") { if head.len() > 64 << 10 { return Ok(()) } head.push(from.read_u8().await?) }
    let head = String::from_utf8_lossy(&head).into_owned();
    let (first, rest) = head.split_once("\r\n").unwrap_or_default();
    let mut words = first.split(' ');
    let (how, to) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    // CONNECT example.org:443, or GET http://example.org/page for what has no HTTPS.
    let whole = if how == "CONNECT" { format!("https://{to}") } else { to.to_string() };
    let Some(u) = split(&whole).filter(|u| !u.host.is_empty()) else { return says(&mut from, "400 Bad Request").await };
    let port = u.port.unwrap_or(if u.scheme == "https" { 443 } else { 80 });
    let Ok(Ok(mut there)) = timeout(THROUGH, through(p, &u.host, port)).await else { return says(&mut from, "502 Bad Gateway").await };
    if how == "CONNECT" { from.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?; } else { there.write_all(plain(how, to, rest).as_bytes()).await?; }
    copy_bidirectional(&mut from, &mut there as &mut Box<dyn Both>).await.map(drop)
}

async fn says(to: &mut TcpStream, what: &str) -> io::Result<()> { to.write_all(format!("HTTP/1.1 {what}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await }

/// A request as the site itself is asked. One to a connection: the next may be for somewhere else.
fn plain(how: &str, to: &str, rest: &str) -> String {
    let path = to.split_once("://").and_then(|(_, r)| r.find(['/', '?']).map(|i| &r[i..])).unwrap_or("/");
    let kept = rest.split("\r\n").filter(|l| { let l = l.to_ascii_lowercase(); !l.is_empty() && !l.starts_with("proxy-") && !l.starts_with("connection:") }).map(|l| format!("{l}\r\n")).collect::<String>();
    format!("{how} {}{path} HTTP/1.1\r\n{kept}Connection: close\r\n\r\n", if path.starts_with('?') { "/" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::proxy;

    /// What a proxy with a password is told when a browser asks the door this, and what the browser hears.
    async fn told(ask: &str, answers: &'static str) -> (String, String) {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let p = proxy(&format!("http://me:pw@{}", l.local_addr().unwrap())).unwrap();
        let there = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let (mut all, mut b) = (String::new(), [0; 4096]);
            for a in [answers, "HTTP/1.1 200 OK\r\n\r\nhi"] { let n = s.read(&mut b).await.unwrap(); all += &String::from_utf8_lossy(&b[..n]); let _ = s.write_all(a.as_bytes()).await; if !a.contains("200") { break } }
            all
        });
        let door = Door::to(p).await.unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", door.port)).await.unwrap();
        s.write_all(ask.as_bytes()).await.unwrap();
        let (mut heard, mut b) = (String::new(), [0; 4096]);
        if ask.starts_with("CONNECT") && answers.contains("200") { let n = s.read(&mut b).await.unwrap(); heard += &String::from_utf8_lossy(&b[..n]); s.write_all(b"hello").await.unwrap() }
        let mut rest = vec![];
        s.read_to_end(&mut rest).await.unwrap();
        (there.await.unwrap(), heard + &String::from_utf8_lossy(&rest))
    }

    #[tokio::test]
    async fn the_password_goes_on_here() {
        const YES: &str = "HTTP/1.1 200 OK\r\n\r\n";
        assert_eq!(told("CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n", YES).await,
            ("CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\nProxy-Authorization: Basic bWU6cHc=\r\n\r\nhello".into(), "HTTP/1.1 200 OK\r\n\r\nHTTP/1.1 200 OK\r\n\r\nhi".into()));
        let (there, heard) = told("GET http://example.org/a?b HTTP/1.1\r\nHost: example.org\r\nProxy-Connection: keep-alive\r\nX: y\r\n\r\n", YES).await;
        assert!(there.starts_with("CONNECT example.org:80 ") && there.ends_with("GET /a?b HTTP/1.1\r\nHost: example.org\r\nX: y\r\nConnection: close\r\n\r\n") && heard.ends_with("hi"), "{there} {heard}");
        assert!(told("CONNECT example.org:443 HTTP/1.1\r\n\r\n", "HTTP/1.1 407 No\r\n\r\n").await.1.starts_with("HTTP/1.1 502 "));
        assert_eq!(plain("GET", "http://a?q", ""), "GET /?q HTTP/1.1\r\nConnection: close\r\n\r\n");
        assert_eq!(plain("GET", "http://a", ""), "GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    }
}
