//! An account's sign-in, as Telethon wrote it down, and the way out to Telegram: straight, or through the account's proxy. That is a
//! door on this computer, one for each of Telegram's data centres, behind which everything goes through the proxy.
use crate::{address::Proxy, gallery::lock};
use base64::{Engine as _, prelude::{BASE64_STANDARD, BASE64_URL_SAFE}};
use grammers_session::{BoxFuture, Session, SessionData, storages::MemorySession, types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState}};
use std::{collections::HashMap, io, net::{Ipv4Addr, SocketAddrV4}, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional}, net::{TcpListener, TcpStream}, task::AbortHandle, time::timeout};

/// Longer than this for a way through the proxy is none.
const THROUGH: Duration = Duration::from_secs(20);

pub(super) struct Kept { all: MemorySession, proxy: Option<Arc<Way>>, doors: Mutex<HashMap<i32, Door>> }
struct Way { to: Proxy, trouble: Mutex<Option<String>> }
struct Door { port: u16, real: Arc<Mutex<SocketAddrV4>>, open: AbortHandle }

impl Drop for Door { fn drop(&mut self) { self.open.abort() } }

/// The data centre an account is at, its address, and the key the two share: "1" and then base64 of those.
fn unpacked(s: &str) -> Option<(i32, Option<SocketAddrV4>, [u8; 256])> {
    let b = BASE64_URL_SAFE.decode(s.trim().strip_prefix('1')?).ok()?;
    let ip = match b.len() { 263 => Some(Ipv4Addr::new(b[1], b[2], b[3], b[4])), 275 => None, _ => return None };
    let from = b.len() - 258;
    Some((b[0].into(), ip.map(|ip| SocketAddrV4::new(ip, u16::from_be_bytes([b[from], b[from + 1]]))), b[from + 2..].try_into().ok()?))
}

fn io<T, E: std::fmt::Display>(r: Result<T, E>) -> io::Result<T> { r.map_err(|e| io::Error::other(e.to_string())) }

impl Kept {
    /// Nothing for a sign-in that is no sign-in.
    pub fn of(session: &str, proxy: Option<Proxy>) -> Option<Self> {
        let (dc, at, key) = unpacked(session)?;
        let mut all = SessionData { home_dc: dc, ..SessionData::default() };
        let one = all.dc_options.get_mut(&dc)?;
        if let Some(at) = at { one.ipv4 = at }
        one.auth_key = Some(key);
        Some(Kept { all: all.into(), proxy: proxy.map(|to| Arc::new(Way { to, trouble: Mutex::default() })), doors: Mutex::default() })
    }

    /// One that has never signed in: Telegram's own addresses, and no key yet. The tests have theirs, with a key.
    pub fn new(proxy: Option<Proxy>) -> Self {
        let there = std::env::var("LLMSELFBOT_TELEGRAM").ok().and_then(|s| Kept::of(&s, proxy.clone()));
        there.unwrap_or_else(|| Kept { all: SessionData::default().into(), proxy: proxy.map(|to| Arc::new(Way { to, trouble: Mutex::default() })), doors: Mutex::default() })
    }

    /// What there is to keep of a sign-in, the way Telethon writes it down.
    pub fn text(&self) -> Option<String> {
        let dc = self.all.home_dc_id().ok()?;
        let at = self.all.dc_option(dc).ok()??;
        Some(format!("1{}", BASE64_URL_SAFE.encode([&[u8::try_from(dc).ok()?][..], &at.ipv4.ip().octets(), &at.ipv4.port().to_be_bytes(), &at.auth_key?].concat())))
    }

    /// Why the proxy let nothing through, the last time it didn't.
    pub fn trouble(&self) -> Option<String> { lock(&self.proxy.as_ref()?.trouble).clone() }

    /// The door that leads to a data centre, opened when it is first asked for.
    fn door(&self, dc: i32, real: SocketAddrV4, way: &Arc<Way>) -> io::Result<u16> {
        let mut doors = lock(&self.doors);
        if let Some(d) = doors.get(&dc) { *lock(&d.real) = real; return Ok(d.port) }
        let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        l.set_nonblocking(true)?;
        let (port, l, real, way) = (l.local_addr()?.port(), TcpListener::from_std(l)?, Arc::new(Mutex::new(real)), way.clone());
        let to = real.clone();
        let open = tokio::spawn(async move {
            while let Ok((mut from, _)) = l.accept().await {
                let (to, way) = (*lock(&to), way.clone());
                tokio::spawn(async move {
                    let got = timeout(THROUGH, through(&way.to, to)).await.unwrap_or_else(|_| Err(io::Error::other("it did not answer in time")));
                    *lock(&way.trouble) = got.as_ref().err().map(crate::py::os_error);
                    if let Ok(mut there) = got { let _ = copy_bidirectional(&mut from, &mut there).await; }
                });
            }
        }).abort_handle();
        doors.insert(dc, Door { port, real, open });
        Ok(port)
    }
}

impl Session for Kept {
    type Error = io::Error;
    fn home_dc_id(&self) -> io::Result<i32> { io(self.all.home_dc_id()) }
    fn set_home_dc_id(&self, dc: i32) -> BoxFuture<'_, io::Result<()>> { Box::pin(async move { io(self.all.set_home_dc_id(dc).await) }) }
    fn dc_option(&self, dc: i32) -> io::Result<Option<DcOption>> {
        let mut one = io(self.all.dc_option(dc))?;
        if let (Some(way), Some(o)) = (&self.proxy, &mut one) { o.ipv4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.door(dc, o.ipv4, way)?) }
        Ok(one)
    }
    fn set_dc_option(&self, new: &DcOption) -> BoxFuture<'_, io::Result<()>> {
        let mut new = new.clone();
        // Its door is not where it is.
        if let Some(d) = lock(&self.doors).get(&new.id) && new.ipv4.ip().is_loopback() && new.ipv4.port() == d.port { new.ipv4 = *lock(&d.real) }
        Box::pin(async move { io(self.all.set_dc_option(&new).await) })
    }
    fn peer(&self, id: PeerId) -> BoxFuture<'_, io::Result<Option<PeerInfo>>> { Box::pin(async move { io(self.all.peer(id).await) }) }
    fn cache_peer(&self, one: PeerInfo) -> BoxFuture<'_, io::Result<()>> { Box::pin(async move { io(self.all.cache_peer(one).await) }) }
    fn updates_state(&self) -> BoxFuture<'_, io::Result<UpdatesState>> { Box::pin(async move { io(self.all.updates_state().await) }) }
    fn set_update_state(&self, new: UpdateState) -> BoxFuture<'_, io::Result<()>> { Box::pin(async move { io(self.all.set_update_state(new).await) }) }
}

/// A connection to there that goes through a proxy.
async fn through(p: &Proxy, to: SocketAddrV4) -> io::Result<TcpStream> {
    let no = |why: &str| io::Error::other(why.to_string());
    let mut s = TcpStream::connect((&*p.host, p.port)).await?;
    let _ = s.set_nodelay(true);
    let (ip, port) = (to.ip().octets(), to.port().to_be_bytes());
    match &*p.scheme {
        "socks4" => {
            s.write_all(&[&[4, 1], &port[..], &ip[..], p.user.as_bytes(), &[0]].concat()).await?;
            let mut said = [0; 8];
            s.read_exact(&mut said).await?;
            if said[1] != 0x5a { return Err(no("it refused")) }
        }
        "socks5" | "socks5h" => {
            s.write_all(if p.user.is_empty() { &[5, 1, 0] } else { &[5, 2, 0, 2] }).await?;
            let mut said = [0; 2];
            s.read_exact(&mut said).await?;
            if said == [5, 2] {
                let of = |t: &str| [&[t.len().min(255) as u8], &t.as_bytes()[..t.len().min(255)]].concat();
                s.write_all(&[&[1], &*of(&p.user), &*of(&p.password)].concat()).await?;
                s.read_exact(&mut said).await?;
                if said[1] != 0 { return Err(no("it did not take the username and password")) }
            } else if said != [5, 0] { return Err(no("it wants a username and password")) }
            s.write_all(&[&[5, 1, 0, 1], &ip[..], &port[..]].concat()).await?;
            let mut head = [0; 5];
            s.read_exact(&mut head).await?;
            if head[1] != 0 { return Err(no("it refused")) }
            let rest = match head[3] { 1 => 3, 4 => 15, _ => head[4] as usize } + 2;
            s.read_exact(&mut vec![0; rest]).await?;
        }
        _ => {
            let who = if p.user.is_empty() { String::new() } else { format!("Proxy-Authorization: Basic {}\r\n", BASE64_STANDARD.encode(format!("{}:{}", p.user, p.password))) };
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

    #[test]
    fn a_sign_in_as_telethon_wrote_it() {
        let six = [0; 16];
        let packed = |ip: &[u8]| format!("1{}", BASE64_URL_SAFE.encode([&[2], ip, &443u16.to_be_bytes(), &[7; 256]].concat()));
        assert_eq!(unpacked(&packed(&[149, 154, 167, 51])), Some((2, Some("149.154.167.51:443".parse().unwrap()), [7; 256])));
        assert_eq!(unpacked(&packed(&six)).unwrap().1, None);
        for bad in ["", "1", "2AAAA", "1not base64!", &packed(&[1])] { assert!(unpacked(bad).is_none(), "{bad}") }
        assert!(Kept::of(&packed(&six), None).is_some());
        let one = packed(&[149, 154, 167, 51]);
        assert_eq!(Kept::of(&one, None).unwrap().text(), Some(one));
    }

    /// What was said to a proxy that answers like this, and whether it let anything through.
    async fn said(url: &str, answers: &'static [&'static [u8]]) -> (Vec<Vec<u8>>, Result<Vec<u8>, String>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let p = proxy(&url.replace("HERE", &l.local_addr().unwrap().to_string())).unwrap();
        let there = tokio::spawn(async move {
            let ((mut s, _), mut heard) = (l.accept().await.unwrap(), vec![]);
            for a in answers { let mut b = vec![0; 4096]; let n = s.read(&mut b).await.unwrap(); b.truncate(n); heard.push(b); s.write_all(a).await.unwrap() }
            heard
        });
        let got = match through(&p, "1.2.3.4:443".parse().unwrap()).await { Ok(mut s) => { let mut b = vec![]; s.read_to_end(&mut b).await.unwrap(); Ok(b) } Err(e) => Err(e.to_string()) };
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
        assert_eq!(said("https://HERE", &[b"HTTP/1.0 502 Bad\r\n\r\n"]).await.1, Err("it answered 502".into()));
    }
}
