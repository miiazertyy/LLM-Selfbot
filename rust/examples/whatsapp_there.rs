//! A made-up WhatsApp for the tests, on this computer: it speaks the real protocol to the app, with made-up people on the other side who
//! really lock and unlock what is written. Told what to do in lines of JSON, and says in lines of JSON what the app did.
//!
//! {"people": [["447700900123", "Theo", "9001"]]}, {"groups": [..]}, {"say": <as in tests/fixtures/whatsapp_events.json>}, {"call": ..},
//! {"typing": "447.."}, {"agree": "<the QR code>"}, {"drop": true}, {"unlink": true}, {"replace": true}, {"keep": true}: what is said from
//! here on waits until the app is back.
use axum::{Router, body::Bytes, extract::{Path, State, WebSocketUpgrade, ws::{Message as Frame, WebSocket}}, http::StatusCode, response::{IntoResponse, Response}, routing::get, serve::ListenerExt};
use base64::{Engine, prelude::BASE64_STANDARD};
use bytes::BytesMut;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::{Arc, Mutex, MutexGuard}};
use tokio::sync::{Notify, mpsc};
use whatsapp_rust::{Jid, async_trait, wacore::{download::MediaType, handshake::{NoiseCipher, NoiseHandshake}, libsignal::protocol::*, messages::MessageUtils, upload::encrypt_media}, wacore_binary::{Node, NodeContent, OwnedNodeRef, builder::NodeBuilder as N, consts::{NOISE_PATTERN_XX, WA_CONN_HEADER}, marshal, util::unpack}, waproto::{codec, protobuf::{Message as _, MessageField as Field}, whatsapp as wa}};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn rng() -> rand::rngs::StdRng { rand::make_rng() }
fn says(v: Value) { println!("{v}") }
fn text(v: &Value) -> Option<String> { v.as_str().map(String::from) }
fn hmac(key: &[u8], what: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |with: u8| block.map(|b| b ^ with);
    Sha256::digest([&pad(0x5c)[..], &Sha256::digest([&pad(0x36)[..], what].concat())].concat()).to_vec()
}

/// What one of the people's phones holds.
struct Held { me: IdentityKeyPair, signed: KeyPair, sign: Vec<u8>, once: KeyPair, sessions: HashMap<String, SessionRecord>, known: HashMap<String, IdentityKey>, groups: HashMap<String, SenderKeyRecord> }
#[derive(Clone)]
struct Phone(Arc<Mutex<Held>>);
impl Phone {
    fn new() -> Self {
        let (me, signed, once) = (IdentityKeyPair::generate(&mut rng()), KeyPair::generate(&mut rng()), KeyPair::generate(&mut rng()));
        let sign = me.private_key().calculate_signature(&signed.public_key.serialize(), &mut rng()).unwrap().to_vec();
        Phone(Arc::new(Mutex::new(Held { me, signed, sign, once, sessions: HashMap::new(), known: HashMap::new(), groups: HashMap::new() })))
    }
}
type Kept<T> = Result<T, SignalProtocolError>;
#[async_trait]
impl SessionStore for Phone {
    async fn load_session(&self, a: &ProtocolAddress) -> Kept<Option<SessionRecord>> { Ok(lock(&self.0).sessions.get(&a.to_string()).cloned()) }
    async fn store_session(&mut self, a: &ProtocolAddress, r: SessionRecord) -> Kept<()> { lock(&self.0).sessions.insert(a.to_string(), r); Ok(()) }
}
#[async_trait]
impl IdentityKeyStore for Phone {
    async fn get_identity_key_pair(&self) -> Kept<IdentityKeyPair> { Ok(lock(&self.0).me.clone()) }
    async fn get_local_registration_id(&self) -> Kept<u32> { Ok(7) }
    async fn save_identity(&mut self, a: &ProtocolAddress, k: &IdentityKey) -> Kept<IdentityChange> { lock(&self.0).known.insert(a.to_string(), *k); Ok(IdentityChange::NewOrUnchanged) }
    async fn is_trusted_identity(&self, _: &ProtocolAddress, _: &IdentityKey, _: Direction) -> Kept<bool> { Ok(true) }
    async fn get_identity(&self, a: &ProtocolAddress) -> Kept<Option<IdentityKey>> { Ok(lock(&self.0).known.get(&a.to_string()).copied()) }
}
#[async_trait]
impl PreKeyStore for Phone {
    async fn get_pre_key(&self, id: PreKeyId) -> Kept<PreKeyRecord> { Ok(PreKeyRecord::new(id, &lock(&self.0).once)) }
    async fn save_pre_key(&mut self, _: PreKeyId, _: &PreKeyRecord) -> Kept<()> { Ok(()) }
    async fn remove_pre_key(&mut self, _: PreKeyId) -> Kept<()> { Ok(()) }
}
#[async_trait]
impl SignedPreKeyStore for Phone {
    async fn get_signed_pre_key(&self, id: SignedPreKeyId) -> Kept<SignedPreKeyRecord> { let h = lock(&self.0); SignedPreKeyRecord::new(id, Timestamp::from_epoch_millis(0), &h.signed, &h.sign) }
    async fn save_signed_pre_key(&mut self, _: SignedPreKeyId, _: &SignedPreKeyRecord) -> Kept<()> { Ok(()) }
}
#[async_trait]
impl SenderKeyStore for Phone {
    async fn store_sender_key(&mut self, n: &SenderKeyName, r: SenderKeyRecord) -> Kept<()> { lock(&self.0).groups.insert(format!("{n:?}"), r); Ok(()) }
    async fn load_sender_key(&self, n: &SenderKeyName) -> Kept<Option<SenderKeyRecord>> { Ok(lock(&self.0).groups.get(&format!("{n:?}")).cloned()) }
}

struct Person { number: String, name: String, hidden: String, phone: Phone }
#[derive(Clone, Default)]
struct Account { ident: Vec<u8>, reg: u32, signed: (u32, Vec<u8>, Vec<u8>), once: Vec<(u32, Vec<u8>)> }

/// One link of the app: each has keys and a number of its own, and the phone can end one without the others.
#[derive(Default)]
struct Device { keys: Account, line: Option<Line>, on: bool, waits: Vec<Node>, unlinked: bool, new: bool }
type Line = mpsc::UnboundedSender<Option<Node>>;
/// The number of the first one. The phone itself is 0.
const FIRST: u16 = 9;
tokio::task_local! { static ON: u16; }

#[derive(Default)]
struct There {
    people: Mutex<Vec<Arc<Person>>>, groups: Mutex<Vec<Value>>, files: Mutex<HashMap<String, Vec<u8>>>,
    /// The links, the one that was made last, and the one that is being made.
    devices: Mutex<HashMap<u16, Device>>, newest: Mutex<u16>, linking: Mutex<u16>,
    /// The number and the hidden id of the account the tests are about.
    number: Mutex<String>, hidden: Mutex<String>,
    /// Whether what is said has to wait, as if the app were away.
    keeps: Mutex<bool>, count: Mutex<u32>, news: Notify,
}

const SERVER: &str = "s.whatsapp.net";
/// A file as it lies at WhatsApp: where, its key, the two hashes of it, and how long it is.
type Put = (String, Vec<u8>, Vec<u8>, Vec<u8>, u64);
fn pn(n: &str) -> Jid { Jid::pn(n) }
fn from_server() -> Jid { SERVER.parse().unwrap_or_else(|_| "@s.whatsapp.net".parse().expect("the server")) }
fn all(n: &Node) -> &[Node] { n.children().unwrap_or_default() }
fn at(n: &Node, key: &str) -> String { n.attrs.get(key).map(|v| v.as_str().into_owned()).unwrap_or_default() }
fn jid_at(n: &Node, key: &str) -> Option<Jid> { n.attrs.get(key).and_then(|v| v.to_jid()) }
fn raw(n: Option<&Node>) -> Vec<u8> { match n.and_then(|n| n.content.as_ref()) { Some(NodeContent::Bytes(b)) => b.to_vec(), Some(NodeContent::String(s)) => s.as_bytes().to_vec(), _ => Vec::new() } }
fn number(b: &[u8]) -> u32 { b.iter().fold(0, |n, b| n << 8 | u32::from(*b)) }
fn id3(n: u32) -> Vec<u8> { n.to_be_bytes()[1..].to_vec() }

impl There {
    fn next(&self) -> u32 { let mut n = lock(&self.count); *n += 1; *n }
    fn find(&self, j: &Jid) -> Option<Arc<Person>> { lock(&self.people).iter().find(|p| if j.is_lid() { *j.user == *p.hidden } else { *j.user == *p.number }).cloned() }
    /// The link this is about: that of the connection it is done for, or the last one that was made.
    fn of(&self) -> u16 { ON.try_with(|n| *n).unwrap_or_else(|_| *lock(&self.newest)) }
    fn with<T>(&self, n: u16, does: impl FnOnce(&mut Device) -> T) -> T { does(lock(&self.devices).entry(n).or_default()) }
    fn send(&self, n: Node) { self.with(self.of(), |d| match &d.line { Some(l) if d.on => { let _ = l.send(Some(n)); } _ => d.waits.push(n) }) }
    fn send_now(&self, n: Node) { self.send_to(self.of(), n) }
    fn send_to(&self, to: u16, n: Node) { self.with(to, |d| if let Some(l) = &d.line { let _ = l.send(Some(n)); }) }
    fn device(&self, n: u16, hidden: bool) -> Jid { if hidden { Jid::lid(&*lock(&self.hidden).clone()).with_device(n) } else { pn(&lock(&self.number).clone()).with_device(n) } }

    /// Writes something down for the app as this person's phone does: only the app can read it.
    async fn locked(&self, p: &Phone, m: &wa::Message) -> Res<(String, Vec<u8>)> {
        let on = self.of();
        let to = ProtocolAddress::new("the app", u32::from(on).into());
        let (mut a, mut b) = (p.clone(), p.clone());
        if a.load_session(&to).await?.is_none() {
            let acc = self.with(on, |d| d.keys.clone());
            let key = |k: &[u8]| -> Res<PublicKey> { Ok(PublicKey::from_djb_public_key_bytes(k)?) };
            let once = self.with(on, |d| d.keys.once.pop());
            let once = once.map(|(id, k)| Ok::<_, Box<dyn std::error::Error + Send + Sync>>((id.into(), key(&k)?))).transpose()?;
            let sign: [u8; 64] = acc.signed.2.as_slice().try_into().map_err(|_| "no keys of the app's yet")?;
            let bundle = PreKeyBundle::new(acc.reg, u32::from(on).into(), once, acc.signed.0.into(), key(&acc.signed.1)?, sign, IdentityKey::new(key(&acc.ident)?))?;
            process_prekey_bundle(&to, &mut a, &mut b, &bundle, &mut rng(), UsePQRatchet::No).await?;
        }
        let c = message_encrypt(&MessageUtils::encode_and_pad(m), &to, &mut a, &mut b).await?;
        Ok((if matches!(c, CiphertextMessage::PreKeySignalMessage(_)) { "pkmsg" } else { "msg" }.into(), c.serialize().to_vec()))
    }

    /// What the app wrote to somebody, as they read it.
    async fn read(&self, p: &Phone, e: &Node, group: &str) -> Res<wa::Message> {
        let (from, body) = (ProtocolAddress::new("the app", u32::from(self.of()).into()), raw(Some(e)));
        let name = SenderKeyName::from_parts(group, &format!("the app {}", self.of()));
        let (mut a, mut b, mut c, d) = (p.clone(), p.clone(), p.clone(), p.clone());
        let got = match &*at(e, "type") {
            "skmsg" => group_decrypt(&body, &mut a, &name).await?.to_vec(),
            how => {
                let m = if how == "pkmsg" { CiphertextMessage::PreKeySignalMessage(PreKeySignalMessage::try_from(&*body)?) } else { CiphertextMessage::SignalMessage(SignalMessage::try_from(&*body)?) };
                message_decrypt(&m, &from, &mut a, &mut b, &mut c, &d, &mut rng(), UsePQRatchet::No).await?.plaintext.to_vec()
            }
        };
        let m = codec::message_decode(MessageUtils::unpad_message_ref(&got, 2)?)?;
        if let Some(k) = m.sender_key_distribution_message.as_option().and_then(|s| s.axolotl_sender_key_distribution_message.as_ref()) { process_sender_key_distribution_message(&name, &SenderKeyDistributionMessage::try_from(&**k)?, &mut a).await? }
        Ok(m)
    }

    // ── What the app asks ──

    async fn asked(&self, n: &Node) -> Res<()> {
        let id = at(n, "id");
        let done = |c: Vec<Node>| N::new("iq").attr("id", id.clone()).attr("from", from_server()).attr("type", "result").children(c).build();
        let (what, set) = (at(n, "xmlns"), at(n, "type") == "set");
        let first = all(n).first();
        let is = |t: &str| first.is_some_and(|f| f.tag == t);
        match &*what {
            _ if at(n, "type") == "result" || at(n, "type") == "error" => {
                // The app agrees to being linked: it is told to come back as itself.
                if is("pair-device-sign") { self.send_now(N::new("stream:error").attr("code", "515").build()); let n = self.of(); self.with(n, |d| d.new = true); *lock(&self.newest) = n; says(json!({ "did": "linked" })) }
            }
            "encrypt" if set => {
                self.with(self.of(), |d| {
                    let acc = &mut d.keys;
                    if let Some(l) = n.get_optional_child("list") { acc.once = all(l).iter().map(|k| (number(&raw(k.get_optional_child("id"))), raw(k.get_optional_child("value")))).collect(); }
                    if let Some(r) = n.get_optional_child("registration") { acc.reg = number(&raw(Some(r))) }
                    if let Some(i) = n.get_optional_child("identity") { acc.ident = raw(Some(i)) }
                    if let Some(s) = n.get_optional_child("skey").or_else(|| n.get_optional_child("rotate").and_then(|r| r.get_optional_child("skey"))) { acc.signed = (number(&raw(s.get_optional_child("id"))), raw(s.get_optional_child("value")), raw(s.get_optional_child("signature"))) }
                });
                self.send_now(done(vec![]));
                if self.with(self.of(), |d| std::mem::take(&mut d.new)) { self.welcomes().await? }
                self.news.notify_waiters();
            }
            "encrypt" if is("count") => { let n = self.with(self.of(), |d| d.keys.once.len()); self.send_now(done(vec![N::new("count").attr("value", n.to_string()).build()])) }
            "encrypt" if is("key") || is("identity") => {
                let only = is("identity");
                let users = all(first.ok_or("nobody")?).iter().filter_map(|u| {
                    let j = jid_at(u, "jid")?;
                    let p = self.find(&j)?;
                    let h = lock(&p.phone.0);
                    let ident = N::new("identity").bytes(h.me.identity_key().public_key().public_key_bytes().to_vec()).build();
                    let k = |tag, id, k: &KeyPair| { let mut c = vec![N::new("id").bytes(id3(id)).build(), N::new("value").bytes(k.public_key.public_key_bytes().to_vec()).build()]; if tag == "skey" { c.push(N::new("signature").bytes(h.sign.clone()).build()) } N::new(tag).children(c).build() };
                    Some(N::new("user").attr("jid", j).children(if only { vec![ident] } else { vec![N::new("registration").bytes(7u32.to_be_bytes().to_vec()).build(), N::new("type").bytes(vec![5]).build(), ident, k("skey", 1, &h.signed), k("key", 2, &h.once)] }).build())
                }).collect::<Vec<_>>();
                self.send_now(done(vec![N::new("list").children(users).build()]));
            }
            "usync" => {
                let u = first.ok_or("no usync")?;
                let wants = |t: &str| u.get_optional_child("query").is_some_and(|q| q.get_optional_child(t).is_some());
                let users = u.get_optional_child("list").map(all).unwrap_or_default().iter().filter_map(|x| {
                    let j = jid_at(x, "jid").or_else(|| Some(pn(String::from_utf8_lossy(&raw(x.get_optional_child("contact"))).trim_start_matches('+'))))?;
                    let own = *j.user == *lock(&self.number) || *j.user == *lock(&self.hidden);
                    let p = self.find(&j);
                    if p.is_none() && !own { return Some(N::new("user").attr("jid", j).children([N::new("contact").attr("type", "out").build()]).build()) }
                    let mut c = vec![];
                    if wants("contact") { c.push(N::new("contact").attr("type", "in").build()) }
                    if let Some(p) = p.as_ref().filter(|p| wants("lid") && !p.hidden.is_empty()) { c.push(N::new("lid").attr("val", Jid::lid(&*p.hidden)).build()) }
                    if wants("devices") { c.push(N::new("devices").children([N::new("device-list").children([N::new("device").attr("id", "0").build()]).build()]).build()) }
                    Some(N::new("user").attr("jid", j).children(c).build())
                }).collect::<Vec<_>>();
                self.send_now(done(vec![N::new("usync").attr("sid", at(u, "sid")).attr("mode", at(u, "mode")).children([N::new("result").build(), N::new("list").children(users).build()]).build()]));
            }
            "w:m" => self.send_now(done(vec![N::new("media_conn").attr("auth", "made-up").attr("ttl", "3600").attr("auth_ttl", "3600").attr("max_buckets", "12").children([N::new("host").attr("hostname", "media.example").attr("type", "primary").build()]).build()])),
            "w:g2" if set => { says(json!({ "did": "group", "to": at(n, "to"), "what": first.map(|f| f.tag.to_string()) })); self.send_now(done(vec![N::new("leave").children(first.map(all).unwrap_or_default().iter().map(|g| N::new("group").attr("id", at(g, "id")).build())).build()])) }
            "w:g2" => {
                let shown = |g: &Value| {
                    let who = |k: &str| g[k].as_array().into_iter().flatten().filter_map(text).collect::<Vec<_>>();
                    let (people, admins) = (who("people"), who("admins"));
                    N::new("group").attr("id", text(&g["id"]).unwrap_or_default()).attr("subject", text(&g["subject"]).unwrap_or_default()).attr("creation", "1700000000").attr("s_t", "1700000000").attr("size", people.len().to_string()).attr("addressing_mode", "pn")
                        .children(people.iter().map(|p| { let mut n = N::new("participant").attr("jid", pn(p)); if admins.contains(p) { n = n.attr("type", "admin") }
                            if let Some(h) = self.find(&pn(p)).filter(|p| !p.hidden.is_empty()) { n = n.attr("lid", Jid::lid(&*h.hidden)) } n.build() })).build()
                };
                let groups = lock(&self.groups).clone();
                let got = if is("participating") { Some(N::new("groups").children(groups.iter().map(shown)).build()) } else { groups.iter().find(|g| at(n, "to").starts_with(g["id"].as_str().unwrap_or("?"))).map(shown) };
                self.send_now(match got { Some(g) => done(vec![g]), None => N::new("iq").attr("id", id.clone()).attr("from", from_server()).attr("type", "error").children([N::new("error").attr("code", "404").attr("text", "item-not-found").build()]).build() })
            }
            "passive" => { self.send_now(done(first.cloned().into_iter().collect())); self.catches_up() }
            "md" if set && is("link_code_companion_reg") => { says(json!({ "did": "asked for a code", "number": at(first.ok_or("")?, "jid") })); self.send_now(done(vec![N::new("link_code_companion_reg").children([N::new("link_code_pairing_ref").bytes(b"a made-up ref".to_vec()).build()]).build()])) }
            "abt" => self.send_now(done(vec![N::new("props").build()])),
            // Nothing was ever set on the phone.
            "w:sync:app:state" => self.send_now(done(vec![N::new("sync").children(first.map(all).unwrap_or_default().iter().map(|c| N::new("collection").attr("name", at(c, "name")).attr("version", "0").build())).build()])),
            "privacy" | "blocklist" | "w:stats" | "tos" => self.send_now(N::new("iq").attr("id", id.clone()).attr("from", from_server()).attr("type", "error").children([N::new("error").attr("code", "404").attr("text", "item-not-found").build()]).build()),
            _ => self.send_now(done(vec![])),
        }
        Ok(())
    }

    /// What the phone sends a device it just linked: the key to what is the same on all of them.
    async fn welcomes(&self) -> Res<()> {
        let own = lock(&self.number).clone();
        let Some(p) = self.find(&pn(&own)) else { return Ok(()) };
        let (mut id, mut data, mut key) = (wa::message::AppStateSyncKeyId::default(), wa::message::AppStateSyncKeyData::default(), wa::message::AppStateSyncKey::default());
        id.key_id = Some(vec![0, 0, 0, 0, 1, 1]);
        (data.key_data, data.timestamp, data.fingerprint) = (Some(vec![7; 32]), Some(1_800_000_000_000), Field::some(Default::default()));
        (key.key_id, key.key_data) = (Field::some(id), Field::some(data));
        let (mut share, mut about, mut m) = (wa::message::AppStateSyncKeyShare::default(), wa::message::ProtocolMessage::default(), wa::Message::default());
        share.keys = vec![key];
        (about.r#type, about.app_state_sync_key_share) = (Some(wa::message::protocol_message::Type::APP_STATE_SYNC_KEY_SHARE), Field::some(share));
        m.protocol_message = Field::some(about);
        let (how, body) = self.locked(&p.phone, &m).await?;
        self.send(N::new("message").attr("id", format!("KEYS{}", self.next())).attr("t", now()).attr("type", "text").attr("category", "peer").attr("from", pn(&own)).children([N::new("enc").attr("v", "2").attr("type", how).bytes(body).build()]).build());
        Ok(())
    }

    /// What was said while the app was away.
    fn catches_up(&self) {
        let on = !*lock(&self.keeps);
        let waited = self.with(self.of(), |d| { d.on = on; if on { std::mem::take(&mut d.waits) } else { vec![] } });
        let n = waited.len();
        for mut w in waited { w.attrs.insert("offline", "0"); self.send_now(w) }
        self.send_now(N::new("ib").children([N::new("offline").attr("count", n.to_string()).build()]).build());
    }

    async fn wrote(&self, n: &Node) -> Res<()> {
        let (to, id) = (jid_at(n, "to").ok_or("to nobody")?, at(n, "id"));
        self.send_now(N::new("ack").attr("class", "message").attr("id", id.clone()).attr("from", to.clone()).attr("t", "1800000000").build());
        let group = to.to_string();
        let mut read: Vec<(String, wa::Message)> = Vec::new();
        let each: Vec<(Option<Jid>, &Node)> = n.get_optional_child("participants").map(all).unwrap_or_default().iter().filter_map(|t| Some((jid_at(t, "jid"), t.get_optional_child("enc")?))).collect();
        let whole = all(n).iter().filter(|e| e.tag == "enc");
        for (j, e) in each.into_iter().chain(whole.map(|e| (None, e))) {
            // Its own phone gets a copy; for a group, whoever got the key can read the rest.
            let who = match &j { Some(j) => self.find(j), None => match self.find(&to) { Some(p) => Some(p), None => { let own = lock(&self.number).clone(); lock(&self.people).iter().find(|p| p.number != own && !lock(&p.phone.0).groups.is_empty()).cloned() } } };
            let Some(p) = who else { continue };
            match self.read(&p.phone, e, &group).await { Ok(m) => read.push((p.number.clone(), m)), Err(e) => says(json!({ "did": "unreadable", "to": p.number, "why": e.to_string() })) }
        }
        // What the others read. Its own phone gets it wrapped in whom it was for, and a group's first one comes with a key beside it.
        let own = lock(&self.number).clone();
        let mut shown: Vec<(String, wa::Message)> = read.into_iter().map(|(by, m)| match m.device_sent_message.as_option().and_then(|d| d.message.as_option()) { Some(inner) => (by, inner.clone()), None => (by, m) }).collect();
        shown.iter_mut().for_each(|(_, m)| { m.sender_key_distribution_message = Field::default(); m.message_context_info = Field::default() });
        shown.retain(|(_, m)| *m != wa::Message::default());
        let Some((by, m)) = shown.iter().find(|(by, _)| *by != own).or(shown.first()) else { says(json!({ "did": "sent nothing", "to": to.to_string() })); return Ok(()) };
        let mut out = json!({ "did": "sent", "to": to.to_string(), "read_by": by, "id": id });
        let quoted = |c: &Field<wa::ContextInfo>| c.as_option().and_then(|c| c.stanza_id.clone());
        if let Some(t) = &m.conversation { out["text"] = t.clone().into() }
        if let Some(t) = m.extended_text_message.as_option() { out["text"] = t.text.clone().into(); out["quotes"] = quoted(&t.context_info).into(); if let Some(q) = t.context_info.as_option().and_then(|c| c.quoted_message.as_option()) { out["quoted"] = q.conversation.clone().into() } }
        if let Some(r) = m.reaction_message.as_option() { (out["did"], out["reacts"]) = ("reacted".into(), json!([r.key.as_option().and_then(|k| k.id.clone()), r.text])) }
        let file = |path: &Option<String>, key: &Option<Vec<u8>>, what: MediaType| -> Value {
            let got = path.as_ref().and_then(|p| lock(&self.files).get(p.split('?').next()?).cloned());
            let (Some(b), Some(k)) = (got, key) else { return "nothing there".into() };
            match whatsapp_rust::wacore::download::DownloadUtils::decrypt_stream(&b[..], k, what) { Ok(b) => json!({ "bytes": b.len(), "sha1": format!("{:x?}", Sha256::digest(&b)[..4].to_vec()), "begins": b.iter().take(4).map(|b| format!("{b:02x}")).collect::<String>() }), Err(e) => e.to_string().into() }
        };
        if let Some(i) = m.image_message.as_option() { out["picture"] = json!({ "caption": i.caption, "size": [i.width, i.height], "type": i.mimetype, "small": i.jpeg_thumbnail.as_ref().is_some_and(|t| t.starts_with(b"\xff\xd8")), "file": file(&i.direct_path, &i.media_key, MediaType::Image) }) }
        if let Some(a) = m.audio_message.as_option() { out["voice"] = json!({ "ptt": a.ptt, "seconds": a.seconds, "type": a.mimetype, "file": file(&a.direct_path, &a.media_key, MediaType::Ptt) }) }
        says(out);
        Ok(())
    }

    async fn got(&self, n: Node) -> Res<()> {
        match &*n.tag {
            "iq" => return self.asked(&n).await,
            "message" => return self.wrote(&n).await,
            "receipt" if at(&n, "type") == "read" => { let mut ids = vec![at(&n, "id")]; if let Some(l) = n.get_optional_child("list") { ids.extend(all(l).iter().map(|i| at(i, "id"))) } ids.sort(); says(json!({ "did": "read", "to": at(&n, "to"), "ids": ids })) }
            "chatstate" => says(json!({ "did": all(&n).first().map(|c| c.tag.to_string()), "to": at(&n, "to") })),
            "presence" => says(json!({ "did": at(&n, "type") })),
            "call" => says(json!({ "did": all(&n).first().map(|c| c.tag.to_string()), "to": at(&n, "to"), "call": all(&n).first().map(|c| at(c, "call-id")) })),
            "receipt" if at(&n, "type") == "retry" => says(json!({ "did": "couldn't read", "id": at(&n, "id") })),
            _ => {}
        }
        Ok(())
    }

    // ── What the test has happen ──

    async fn told(self: &Arc<Self>, v: Value) -> Res<()> {
        for p in v["people"].as_array().into_iter().flatten() { let s = |i: usize| text(&p[i]).unwrap_or_default(); lock(&self.people).push(Arc::new(Person { number: s(0), name: s(1), hidden: s(2), phone: Phone::new() })) }
        if let Some(g) = v["groups"].as_array() { *lock(&self.groups) = g.clone() }
        if let Some(n) = text(&v["number"]) { *lock(&self.number) = n }
        if let Some(n) = text(&v["hidden"]) { *lock(&self.hidden) = n }
        if let Some(keep) = v["keep"].as_bool() { *lock(&self.keeps) = keep; if self.with(self.of(), |d| { d.on &= !keep; d.line.is_some() }) && !keep { self.catches_up() } }
        if v["drop"] == true { self.with(self.of(), |d| { d.on = false; if let Some(l) = d.line.take() { let _ = l.send(None); } }) }
        if v["unlink"] == true { self.with(self.of(), |d| d.unlinked = true); self.send_now(N::new("stream:error").attr("code", "401").children([N::new("conflict").attr("type", "device_removed").build()]).build()) }
        if v["replace"] == true { self.send_now(N::new("stream:error").children([N::new("conflict").attr("type", "replaced").build()]).build()) }
        if let Some(n) = text(&v["typing"]) { self.send_now(N::new("chatstate").attr("from", pn(&n)).children([N::new("composing").build()]).build()) }
        if let Some(qr) = text(&v["agree"]) { self.agrees(&qr)? }
        if v["call"].is_object() {
            let (c, from) = (&v["call"], text(&v["call"]["from"]).unwrap_or_default());
            let from = pn(from.split('@').next().unwrap_or(""));
            let id = text(&c["id"]).unwrap_or_default();
            self.send(N::new("call").attr("from", from.clone()).attr("id", format!("stanza{}", self.next())).attr("t", now()).children([N::new("offer").attr("call-id", id).attr("call-creator", from).children([N::new("audio").attr("enc", "opus").attr("rate", "16000").build(), N::new("net").attr("medium", "3").build()]).build()]).build());
        }
        if v["say"].is_object() { self.says_something(&v["say"]).await? }
        Ok(())
    }

    /// The phone scanned the code, and its person agreed.
    fn agrees(&self, qr: &str) -> Res<()> {
        let parts: Vec<&str> = qr.trim_start_matches("https://wa.me/settings/linked_devices#").split(',').collect();
        let secret = BASE64_STANDARD.decode(parts.get(3).ok_or("not a code")?)?;
        let new = *lock(&self.linking);
        let acc = self.with(new, |d| d.keys.clone());
        let own = KeyPair::generate(&mut rng());
        let mut d = wa::ADVDeviceIdentity::default();
        (d.raw_id, d.timestamp, d.key_index) = (Some(1), Some(1_800_000_000), Some(1));
        let details = codec::adv_device_identity_to_vec(&d);
        let sign = own.private_key.calculate_signature(&[&[6, 0][..], &details, &acc.ident].concat(), &mut rng())?;
        let mut s = wa::ADVSignedDeviceIdentity::default();
        (s.details, s.account_signature_key, s.account_signature) = (Some(details), Some(own.public_key.public_key_bytes().to_vec()), Some(sign.to_vec()));
        let mut h = wa::ADVSignedDeviceIdentityHMAC::default();
        let details = codec::adv_signed_device_identity_to_vec(&s);
        (h.hmac, h.details) = (Some(hmac(&secret, &details)), Some(details));
        self.send_to(new, N::new("iq").attr("id", "pair2").attr("type", "set").attr("xmlns", "md").attr("from", from_server()).children([N::new("pair-success").children([
            N::new("device-identity").bytes(codec::adv_signed_device_identity_hmac_to_vec(&h)).build(), N::new("biz").attr("name", "Zoe on WhatsApp").build(), N::new("platform").attr("name", "iphone").build(), N::new("device").attr("jid", self.device(new, false)).attr("lid", self.device(new, true)).build(),
        ]).build()]).build());
        Ok(())
    }

    async fn says_something(&self, v: &Value) -> Res<()> {
        let (key, own) = (&v["key"], v["key"]["fromMe"] == true);
        let (chat, by) = (text(&key["remoteJid"]).unwrap_or_default(), text(&key["participant"]));
        let chat: Jid = chat.parse()?;
        let by: Option<Jid> = by.map(|b| b.parse()).transpose()?;
        let m = self.message(&v["message"], &chat)?;
        // Written on the account's own phone, which tells the app what it wrote and to whom.
        let (who, m) = if own {
            let mut out = wa::Message::default();
            let mut d = wa::message::DeviceSentMessage::default();
            (d.destination_jid, d.message) = (Some(chat.to_string()), Field::some(m));
            out.device_sent_message = Field::some(d);
            (self.find(&pn(&lock(&self.number).clone())).ok_or("the account's own phone isn't one of the people")?, out)
        } else { (self.find(by.as_ref().unwrap_or(&chat)).ok_or_else(|| format!("nobody is {}", by.as_ref().unwrap_or(&chat)))?, m) };
        while self.with(self.of(), |d| d.keys.ident.is_empty()) { self.news.notified().await }
        let (how, body) = self.locked(&who.phone, &m).await?;
        let mut n = N::new("message").attr("id", text(&key["id"]).unwrap_or_default()).attr("t", v["messageTimestamp"].as_i64().map_or_else(now, |t| t.to_string())).attr("type", "text").attr("notify", text(&v["pushName"]).unwrap_or(who.name.clone()));
        if own { n = n.attr("from", pn(&who.number)).attr("recipient", chat) }
        else if let Some(by) = by {
            n = n.attr("from", chat).attr("participant", by.clone());
            n = if by.is_lid() { n.attr("addressing_mode", "lid").attr("participant_pn", pn(&who.number)) } else { n.attr("addressing_mode", "pn") };
        } else { if chat.is_lid() && v["quiet"] != true { n = n.attr("sender_pn", pn(&who.number)) } n = n.attr("from", chat) }
        self.send(n.children([N::new("enc").attr("v", "2").attr("type", how).bytes(body).build()]).build());
        Ok(())
    }

    /// A message as baileys shows one, made into WhatsApp's own.
    fn message(&self, v: &Value, chat: &Jid) -> Res<wa::Message> {
        let mut m = wa::Message::default();
        let about = |v: &Value| -> Res<Field<wa::ContextInfo>> {
            if !v.is_object() { return Ok(Field::default()) }
            let mut c = wa::ContextInfo::default();
            (c.stanza_id, c.participant, c.mentioned_jid) = (text(&v["stanzaId"]), text(&v["participant"]), v["mentionedJid"].as_array().into_iter().flatten().filter_map(text).collect());
            if v["quotedMessage"].is_object() { c.quoted_message = Field::some(self.message(&v["quotedMessage"], chat)?) }
            Ok(Field::some(c))
        };
        // {"file": …} is a file on this computer: it is locked and left where WhatsApp keeps them.
        let put = |v: &Value, what: MediaType| -> Res<Option<Put>> {
            let Some(f) = text(&v["file"]) else { return Ok(None) };
            let data = std::fs::read(f)?;
            let e = encrypt_media(&data, what)?;
            let at = format!("/v/made-up/{}", self.next());
            lock(&self.files).insert(at.clone(), e.data_to_upload);
            Ok(Some((at, e.media_key.to_vec(), e.file_sha256.to_vec(), e.file_enc_sha256.to_vec(), data.len() as u64)))
        };
        m.conversation = text(&v["conversation"]);
        let x = &v["extendedTextMessage"];
        if x.is_object() { let mut t = wa::message::ExtendedTextMessage::default(); (t.text, t.context_info) = (text(&x["text"]), about(&x["contextInfo"])?); m.extended_text_message = Field::some(t) }
        macro_rules! file { ($name:literal, $field:ident, $type:ident, $what:expr, |$t:ident, $x:ident| $more:block) => {
            let $x = &v[$name];
            if $x.is_object() {
                let mut $t = wa::message::$type::default();
                $t.mimetype = text(&$x["mimetype"]);
                $t.context_info = about(&$x["contextInfo"])?;
                if let Some((at, key, sha, enc, long)) = put($x, $what)? { ($t.direct_path, $t.media_key, $t.file_sha256, $t.file_enc_sha256, $t.file_length) = (Some(at), Some(key), Some(sha), Some(enc), Some(long)) }
                $more
                m.$field = Field::some($t)
            }
        } }
        file!("imageMessage", image_message, ImageMessage, MediaType::Image, |t, x| { t.caption = text(&x["caption"]); });
        file!("videoMessage", video_message, VideoMessage, MediaType::Video, |t, x| { t.caption = text(&x["caption"]); t.gif_playback = x["gifPlayback"].as_bool(); });
        file!("audioMessage", audio_message, AudioMessage, if x["ptt"] == true { MediaType::Ptt } else { MediaType::Audio }, |t, x| { t.ptt = x["ptt"].as_bool(); t.seconds = x["seconds"].as_u64().map(|n| n as u32); });
        file!("stickerMessage", sticker_message, StickerMessage, MediaType::Sticker, |t, x| { let _ = (&mut t, x); });
        file!("documentMessage", document_message, DocumentMessage, MediaType::Document, |t, x| { t.caption = text(&x["caption"]); });
        let on = |k: &Value| { let mut key = wa::MessageKey::default(); (key.remote_jid, key.id, key.from_me) = (text(&k["remoteJid"]).or(Some(chat.to_string())), text(&k["id"]), Some(k["fromMe"] == true)); Field::some(key) };
        let x = &v["reactionMessage"];
        if x.is_object() { let mut r = wa::message::ReactionMessage::default(); (r.key, r.text) = (on(&x["key"]), text(&x["text"])); m.reaction_message = Field::some(r) }
        let x = &v["protocolMessage"];
        if x.is_object() {
            let mut p = wa::message::ProtocolMessage::default();
            p.key = on(&x["key"]);
            p.r#type = Some(if x["editedMessage"].is_object() { wa::message::protocol_message::Type::MESSAGE_EDIT } else { wa::message::protocol_message::Type::REVOKE });
            if x["editedMessage"].is_object() { p.edited_message = Field::some(self.message(&x["editedMessage"], chat)?) }
            m.protocol_message = Field::some(p)
        }
        if v["locationMessage"].is_object() { m.location_message = Field::some(wa::message::LocationMessage::default()) }
        for wrap in ["ephemeralMessage", "viewOnceMessage"] {
            if v[wrap].is_object() { let mut f = wa::message::FutureProofMessage::default(); f.message = Field::some(self.message(&v[wrap]["message"], chat)?); if wrap == "ephemeralMessage" { m.ephemeral_message = Field::some(f) } else { m.view_once_message = Field::some(f) } }
        }
        Ok(m)
    }
}
fn now() -> String { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs().to_string() }

fn framed(body: &[u8]) -> Frame { let n = body.len() as u32; Frame::Binary([&n.to_be_bytes()[1..], body].concat().into()) }
/// The next whole frame, and whatever of the one after it came along.
async fn frame(ws: &mut WebSocket, had: &mut BytesMut) -> Option<Bytes> {
    loop {
        if had.len() >= 3 { let n = number(&had[..3]) as usize; if had.len() >= 3 + n { let f = had.split_to(3 + n); return Some(f.freeze().slice(3..)) } }
        match ws.recv().await?.ok()? { Frame::Binary(b) => had.extend_from_slice(&b), Frame::Close(_) => return None, _ => {} }
    }
}

/// One line of the app's, from shaking hands to its end.
async fn line(t: Arc<There>, mut ws: WebSocket) -> Res<()> {
    let mut had = BytesMut::new();
    while had.len() < WA_CONN_HEADER.len() { match ws.recv().await.ok_or("gone")?? { Frame::Binary(b) => had.extend_from_slice(&b), _ => return Ok(()) } }
    let _ = had.split_to(WA_CONN_HEADER.len());
    let key = |k: Option<Vec<u8>>| -> Res<[u8; 32]> { k.and_then(|k| k.try_into().ok()).ok_or_else(|| "no key".into()) };
    let theirs = key(codec::handshake_message_decode(&frame(&mut ws, &mut had).await.ok_or("gone")?)?.client_hello.into_option().and_then(|h| h.ephemeral))?;
    let (own, once) = (KeyPair::generate(&mut rng()), KeyPair::generate(&mut rng()));
    let mut noise = NoiseHandshake::new(NOISE_PATTERN_XX, &WA_CONN_HEADER)?;
    noise.authenticate(&theirs);
    noise.authenticate(once.public_key.public_key_bytes());
    noise.mix_shared_secret(once.private_key.serialize(), &theirs)?;
    let mut h = wa::handshake_message::ServerHello::default();
    h.ephemeral = Some(once.public_key.public_key_bytes().to_vec());
    h.r#static = Some(noise.encrypt(own.public_key.public_key_bytes())?);
    noise.mix_shared_secret(own.private_key.serialize(), &theirs)?;
    h.payload = Some(noise.encrypt(&papers(own.public_key.public_key_bytes()))?);
    let mut hello = wa::HandshakeMessage::default();
    hello.server_hello = Field::some(h);
    ws.send(framed(&codec::handshake_message_to_vec(&hello))).await?;
    let end = codec::handshake_message_decode(&frame(&mut ws, &mut had).await.ok_or("gone")?)?.client_finish.into_option().ok_or("no finish")?;
    let theirs = key(Some(noise.decrypt(&end.r#static.ok_or("no key")?)?.to_vec()))?;
    noise.mix_shared_secret(once.private_key.serialize(), &theirs)?;
    let who = codec::client_payload_decode(&noise.decrypt(&end.payload.ok_or("nobody")?)?)?;
    let (read, write) = noise.finish()?;

    let (to, mut out) = mpsc::unbounded_channel::<Option<Node>>();
    let new = who.device_pairing_data.is_set();
    let n = if new { let mut last = lock(&t.linking); *last = FIRST.max(*last + 1); *last } else { who.device.and_then(|d| d.try_into().ok()).unwrap_or(FIRST) };
    t.with(n, |d| d.line = Some(to.clone()));
    let went = ON.scope(n, talks(&t, ws, had, who, (read, write), &mut out)).await;
    // It may be back on another one already.
    t.with(n, |d| if d.line.as_ref().is_some_and(|l| l.same_channel(&to)) { (d.line, d.on) = (None, false) });
    went
}

async fn talks(t: &Arc<There>, mut ws: WebSocket, mut had: BytesMut, who: wa::ClientPayload, (read, write): (NoiseCipher, NoiseCipher), out: &mut mpsc::UnboundedReceiver<Option<Node>>) -> Res<()> {
    let n = t.of();
    if let Some(d) = who.device_pairing_data.as_option() {
        let keys = Account { ident: d.e_ident.clone().unwrap_or_default(), reg: number(d.e_regid.as_deref().unwrap_or_default()), signed: (number(d.e_skey_id.as_deref().unwrap_or_default()), d.e_skey_val.clone().unwrap_or_default(), d.e_skey_sig.clone().unwrap_or_default()), once: vec![] };
        t.with(n, |d| d.keys = keys);
        let named = d.device_props.as_ref().and_then(|p| wa::DeviceProps::decode_from_slice(p).ok()).and_then(|p| p.os);
        says(json!({ "did": "wants to be linked", "as": named }));
        t.send_now(N::new("iq").attr("id", "pair1").attr("type", "set").attr("xmlns", "md").attr("from", from_server()).children([N::new("pair-device").children((1..=6).map(|i| N::new("ref").bytes(format!("ref{i}").into_bytes()).build())).build()]).build());
    } else if t.with(n, |d| d.unlinked) {
        t.send_now(N::new("failure").attr("reason", "401").attr("location", "odn").build());
    } else {
        says(json!({ "did": "came in", "as": who.username.map(|n| n.to_string()) }));
        t.send_now(N::new("success").attr("t", now()).attr("lid", t.device(n, true)).attr("display_name", "Zoe").build());
    }
    let (mut sent, mut heard) = (0u32, 0u32);
    loop {
        tokio::select! {
            n = out.recv() => match n {
                Some(Some(n)) => { let b = write.encrypt_with_counter(sent, &marshal(&n)?)?; sent += 1; ws.send(framed(&b)).await? }
                Some(None) => { let _ = ws.send(Frame::Close(None)).await; return Ok(()) }
                None => return Ok(()),
            },
            f = frame(&mut ws, &mut had) => {
                let Some(f) = f else { return Ok(()) };
                let mut plain = BytesMut::from(&f[..]);
                read.decrypt_in_place_with_counter(heard, &mut plain)?;
                heard += 1;
                let n = OwnedNodeRef::new(unpack(&plain)?.into_owned())?.to_owned_node();
                if std::env::var_os("SHOWS_ALL").is_some() { eprintln!("< {n:?}") }
                t.got(n).await?;
            }
        }
    }
}

/// Papers for the server's key that nobody signed: only an app that is told not to look takes them.
fn papers(key: &[u8; 32]) -> Vec<u8> {
    let one = |serial, by, key: Vec<u8>| {
        let mut d = wa::cert_chain::noise_certificate::Details::default();
        (d.serial, d.issuer_serial, d.key, d.not_before, d.not_after) = (Some(serial), Some(by), Some(key), Some(1_700_000_000), Some(4_000_000_000));
        let mut c = wa::cert_chain::NoiseCertificate::default();
        (c.details, c.signature) = (Some(d.encode_to_vec()), Some(vec![0; 64]));
        Field::some(c)
    };
    let mut all = wa::CertChain::default();
    (all.leaf, all.intermediate) = (one(2, 1, key.to_vec()), one(1, 0, vec![0xcc; 32]));
    all.encode_to_vec()
}

/// Files, both ways.
async fn file(State(t): State<Arc<There>>, Path((_, path)): Path<(String, String)>, body: Bytes) -> Response {
    if path == "sw.js" { return "client_revision\\\":1012345678,".into_response() }
    if body.is_empty() { return match lock(&t.files).get(&format!("/{path}")) { Some(b) => b.clone().into_response(), None => StatusCode::NOT_FOUND.into_response() } }
    let at = format!("/v/made-up/{}", t.next());
    lock(&t.files).insert(at.clone(), body.to_vec());
    json!({ "url": format!("https://media.example{at}"), "direct_path": at }).to_string().into_response()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let t = Arc::new(There::default());
    *lock(&t.newest) = FIRST;
    *lock(&t.number) = "447711111111".into();
    *lock(&t.hidden) = "9000".into();
    let all = Router::new()
        .route("/ws/chat", get(|State(t): State<Arc<There>>, up: WebSocketUpgrade| async move { up.on_upgrade(move |ws| async move { if let Err(e) = line(t.clone(), ws).await { says(json!({ "did": "broke", "why": e.to_string() })) } says(json!({ "did": "left" })) }) }))
        .route("/{host}/{*path}", get(file).post(file))
        .layer(axum::extract::DefaultBodyLimit::disable()).with_state(t.clone());
    let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
    says(json!({ "at": door.local_addr().expect("an address").to_string() }));
    tokio::spawn(async move { axum::serve(door.tap_io(|_| says(json!({ "did": "at the door" }))), all).await });
    let (to, mut lines) = mpsc::unbounded_channel();
    std::thread::spawn(move || for l in std::io::stdin().lines().map_while(Result::ok) { if to.send(l).is_err() { return } });
    while let Some(l) = lines.recv().await {
        match serde_json::from_str(&l) { Ok(v) => if let Err(e) = t.told(v).await { says(json!({ "did": "nothing", "why": e.to_string(), "told": l })) }, Err(e) => says(json!({ "did": "nothing", "why": e.to_string() })) }
    }
}
