//! An account's sign-in, as Telethon wrote it down, and the way out to Telegram: straight, or through the account's proxy. That is a
//! door on this computer, one for each of Telegram's data centres, behind which everything goes through the proxy.
use crate::{address::Proxy, gallery::lock, way::through};
use base64::{Engine as _, prelude::BASE64_URL_SAFE};
use grammers_session::{BoxFuture, Session, SessionData, storages::MemorySession, types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState}};
use std::{collections::HashMap, io, net::{Ipv4Addr, SocketAddrV4}, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::copy_bidirectional, net::TcpListener, task::AbortHandle, time::timeout};

/// Longer than this for a way through the proxy is none.
const THROUGH: Duration = Duration::from_secs(20);

pub(super) struct Kept { all: MemorySession, proxy: Option<Arc<Way>>, doors: Mutex<HashMap<i32, Door>> }
struct Way { to: Proxy, trouble: Mutex<Option<String>> }
impl Way {
    /// An https:// one is an http one written wrong, as Telethon had it.
    fn by(mut to: Proxy) -> Arc<Self> { if to.scheme == "https" { to.scheme = "http".into() } Arc::new(Way { to, trouble: Mutex::default() }) }
}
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
        Some(Kept { all: all.into(), proxy: proxy.map(Way::by), doors: Mutex::default() })
    }

    /// One that has never signed in: Telegram's own addresses, and no key yet. The tests have theirs, with a key.
    pub fn new(proxy: Option<Proxy>) -> Self {
        let there = std::env::var("LLMSELFBOT_TELEGRAM").ok().and_then(|s| Kept::of(&s, proxy.clone()));
        there.unwrap_or_else(|| Kept { all: SessionData::default().into(), proxy: proxy.map(Way::by), doors: Mutex::default() })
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
                    let got = timeout(THROUGH, through(&way.to, &to.ip().to_string(), to.port())).await.unwrap_or_else(|_| Err(io::Error::other("it did not answer in time")));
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
