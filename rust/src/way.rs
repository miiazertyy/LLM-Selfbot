//! A connection that goes out through an account's own proxy: an http one, an https one, or SOCKS 4 and 5, with a username and
//! password or without. For what brings its own protocol (Telegram, a browser); everything over HTTP has http.rs.
use crate::address::Proxy;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use rustls::{ClientConfig, pki_types::ServerName};
use rustls_platform_verifier::ConfigVerifierExt;
use std::{io, net::Ipv4Addr, sync::Arc};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt}, net::TcpStream};

pub trait Both: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Both for T {}

/// A connection to there. The proxy looks the name up itself.
pub async fn through(p: &Proxy, host: &str, port: u16) -> io::Result<Box<dyn Both>> {
    let no = |why: &str| io::Error::other(why.to_string());
    let s = TcpStream::connect((&*p.host, p.port)).await?;
    let _ = s.set_nodelay(true);
    let mut s: Box<dyn Both> = if p.scheme == "https" {
        let tls = Arc::new(ClientConfig::with_platform_verifier().map_err(io::Error::other)?);
        Box::new(tokio_rustls::TlsConnector::from(tls).connect(ServerName::try_from(p.host.clone()).map_err(io::Error::other)?, s).await?)
    } else { Box::new(s) };
    let (ip, at) = (host.parse::<Ipv4Addr>().ok(), port.to_be_bytes());
    match &*p.scheme {
        "socks4" => {
            // With a name in place of a number it is SOCKS 4a: 0.0.0.1, and the name after everything else.
            let name = if ip.is_some() { String::new() } else { format!("{host}\0") };
            s.write_all(&[&[4, 1], &at[..], &ip.unwrap_or(Ipv4Addr::new(0, 0, 0, 1)).octets(), p.user.as_bytes(), &[0], name.as_bytes()].concat()).await?;
            let mut said = [0; 8];
            s.read_exact(&mut said).await?;
            if said[1] != 0x5a { return Err(no("it refused")) }
        }
        "socks5" | "socks5h" => {
            s.write_all(if p.user.is_empty() { &[5, 1, 0] } else { &[5, 2, 0, 2] }).await?;
            let of = |t: &str| [&[t.len().min(255) as u8], &t.as_bytes()[..t.len().min(255)]].concat();
            let mut said = [0; 2];
            s.read_exact(&mut said).await?;
            if said == [5, 2] {
                s.write_all(&[&[1], &*of(&p.user), &*of(&p.password)].concat()).await?;
                s.read_exact(&mut said).await?;
                if said[1] != 0 { return Err(no("it did not take the username and password")) }
            } else if said != [5, 0] { return Err(no("it wants a username and password")) }
            let to = ip.map_or_else(|| [vec![3], of(host)].concat(), |ip| [&[1], &ip.octets()[..]].concat());
            s.write_all(&[&[5, 1, 0], &*to, &at[..]].concat()).await?;
            let mut head = [0; 5];
            s.read_exact(&mut head).await?;
            if head[1] != 0 { return Err(no("it refused")) }
            let rest = match head[3] { 1 => 3, 4 => 15, _ => head[4] as usize } + 2;
            s.read_exact(&mut vec![0; rest]).await?;
        }
        _ => {
            let who = if p.user.is_empty() { String::new() } else { format!("Proxy-Authorization: Basic {}\r\n", BASE64_STANDARD.encode(format!("{}:{}", p.user, p.password))) };
            let to = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
            s.write_all(format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n{who}\r\n").as_bytes()).await?;
            let mut said = Vec::new();
            while !said.ends_with(b"\r\n\r\n") { if said.len() > 8192 { return Err(no("it answered something odd")) } said.push(s.read_u8().await?) }
            let said = String::from_utf8_lossy(&said).into_owned();
            match said.split(' ').nth(1) { Some("200") => {} Some("407") => return Err(no("it did not take the username and password")), Some(n) => return Err(no(&format!("it answered {}", crate::py::cut(n.trim(), 20)))), None => return Err(no("it answered something odd")) }
        }
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::proxy;
    use tokio::net::TcpListener;

    /// What was said to a proxy that answers like this, and whether it let anything through.
    async fn said(url: &str, answers: &'static [&'static [u8]]) -> (Vec<Vec<u8>>, Result<Vec<u8>, String>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let p = proxy(&url.replace("HERE", &l.local_addr().unwrap().to_string())).unwrap();
        let there = tokio::spawn(async move {
            let ((mut s, _), mut heard) = (l.accept().await.unwrap(), vec![]);
            for a in answers { let mut b = vec![0; 4096]; let n = s.read(&mut b).await.unwrap(); b.truncate(n); heard.push(b); s.write_all(a).await.unwrap() }
            heard
        });
        let got = match through(&p, "1.2.3.4", 443).await { Ok(mut s) => { let mut b = vec![]; s.read_to_end(&mut b).await.unwrap(); Ok(b) } Err(e) => Err(e.to_string()) };
        (there.await.unwrap(), got)
    }

    #[tokio::test]
    async fn every_kind_of_proxy() {
        let ok = |b: &[u8]| Ok(b.to_vec());
        let to: &[u8] = &[5, 1, 0, 1, 1, 2, 3, 4, 1, 187];
        assert_eq!(said("socks5://HERE", &[&[5, 0], b"\x05\0\0\x01\0\0\0\0\0\0hi"]).await, (vec![vec![5, 1, 0], to.into()], ok(b"hi")));
        assert_eq!(said("socks5h://me:p%40ss@HERE", &[&[5, 2], &[1, 0], b"\x05\0\0\x03\x02ab\0\0hi"]).await, (vec![vec![5, 2, 0, 2], b"\x01\x02me\x04p@ss".into(), to.into()], ok(b"hi")));
        assert_eq!(said("socks5://me:no@HERE", &[&[5, 2], &[1, 1]]).await.1, Err("it did not take the username and password".into()));
        assert_eq!(said("socks5://HERE", &[&[5, 255]]).await.1, Err("it wants a username and password".into()));
        assert_eq!(said("socks4://me@HERE", &[b"\0\x5a\0\0\0\0\0\0hi"]).await, (vec![b"\x04\x01\x01\xbb\x01\x02\x03\x04me\0".into()], ok(b"hi")));
        assert_eq!(said("socks4://HERE", &[b"\0\x5b\0\0\0\0\0\0"]).await.1, Err("it refused".into()));
        let (heard, got) = said("http://me:pw@HERE", &[b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nhi"]).await;
        assert_eq!((String::from_utf8_lossy(&heard[0]).as_ref(), got), ("CONNECT 1.2.3.4:443 HTTP/1.1\r\nHost: 1.2.3.4:443\r\nProxy-Authorization: Basic bWU6cHc=\r\n\r\n", ok(b"hi")));
        assert_eq!(said("HERE", &[b"HTTP/1.1 407 No\r\n\r\n"]).await.1, Err("it did not take the username and password".into()));
        assert_eq!(said("http://HERE", &[b"HTTP/1.0 502 Bad\r\n\r\n"]).await.1, Err("it answered 502".into()));
    }
}
