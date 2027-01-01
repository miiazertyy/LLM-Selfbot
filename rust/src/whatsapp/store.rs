//! What WhatsApp hands a linked device, and what it learns: its keys, a session with each device it talks to, which hidden id is
//! whose number. One table in one file, in the folder of the number it belongs to. Whoever has that file is that device.
use crate::{clock, gallery::lock};
use bytes::Bytes;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};
use whatsapp_rust::{async_trait, wacore::{appstate::{hash::HashState, processor::AppStateMutationMAC}, store::{Device, error::{Result, StoreError}, traits::*}, types::labels::LabelCommit}};

pub struct Store { db: Mutex<Connection> }

/// What a row is about.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(super) enum Of { Device = 1, Identity, Session, Prekey, Signed, SenderKey, SyncKey, LastSyncKey, Version, Mac, SentKeyTo, Hidden, Phone, BaseKey, Devices, Group, Retired, Token, Sent, Secret }

fn broke(e: rusqlite::Error) -> StoreError { StoreError::Database(Box::new(e)) }
fn json<T: Serialize>(v: &T) -> Result<Vec<u8>> { serde_json::to_vec(v).map_err(|e| StoreError::Serialization(Box::new(e))) }
fn read<T: DeserializeOwned>(v: Option<Vec<u8>>) -> Result<Option<T>> { v.map(|v| serde_json::from_slice(&v).map_err(|e| StoreError::Serialization(Box::new(e)))).transpose() }
/// Names that go together, one after the other.
fn key(parts: &[&str]) -> Vec<u8> { parts.join("\0").into_bytes() }
/// Everything whose key begins with this name, and what comes right after that.
fn all_of(name: &str) -> (Vec<u8>, Vec<u8>) { let begin = |edge| [name.as_bytes(), &[edge]].concat(); (begin(0), begin(1)) }

/// The table, for one thing or in the middle of several.
pub(super) struct Kept<'a>(&'a Connection);
impl Kept<'_> {
    fn get(&self, of: Of, key: &[u8]) -> Result<Option<Vec<u8>>> { Ok(self.dated(of, key)?.map(|r| r.0)) }
    fn dated(&self, of: Of, key: &[u8]) -> Result<Option<(Vec<u8>, i64)>> {
        self.0.prepare_cached("SELECT value, at FROM kept WHERE kind = ? AND key = ?").and_then(|mut q| q.query_row(params![of as u8, key], |r| Ok((r.get(0)?, r.get(1)?))).optional()).map_err(broke)
    }
    pub(super) fn put(&self, of: Of, key: &[u8], value: &[u8]) -> Result<()> { self.put_at(of, key, value, 0) }
    fn put_at(&self, of: Of, key: &[u8], value: &[u8], at: i64) -> Result<()> {
        self.0.prepare_cached("INSERT INTO kept (kind, key, value, at) VALUES (?, ?, ?, ?) ON CONFLICT DO UPDATE SET value = excluded.value, at = excluded.at").and_then(|mut q| q.execute(params![of as u8, key, value, at])).map(drop).map_err(broke)
    }
    fn drop(&self, of: Of, key: &[u8]) -> Result<bool> { self.0.prepare_cached("DELETE FROM kept WHERE kind = ? AND key = ?").and_then(|mut q| q.execute(params![of as u8, key])).map(|n| n > 0).map_err(broke) }
    fn all(&self, of: Of) -> Result<Vec<(Vec<u8>, Vec<u8>)>> { self.between(of, (vec![], vec![255; 9])) }
    fn between(&self, of: Of, (from, to): (Vec<u8>, Vec<u8>)) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        self.0.prepare_cached("SELECT key, value FROM kept WHERE kind = ? AND key >= ? AND key < ? ORDER BY key").and_then(|mut q| q.query_map(params![of as u8, from, to], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).map_err(broke)
    }
    fn drop_between(&self, of: Of, (from, to): (Vec<u8>, Vec<u8>)) -> Result<()> { self.0.prepare_cached("DELETE FROM kept WHERE kind = ? AND key >= ? AND key < ?").and_then(|mut q| q.execute(params![of as u8, from, to])).map(drop).map_err(broke) }
    fn drop_before(&self, of: Of, at: i64) -> Result<u32> { self.0.prepare_cached("DELETE FROM kept WHERE kind = ? AND at < ?").and_then(|mut q| q.execute(params![of as u8, at])).map(|n| n as u32).map_err(broke) }
    fn macs(&self, name: &str, all: &[AppStateMutationMAC]) -> Result<()> { all.iter().try_for_each(|m| self.put(Of::Mac, &mac(name, &m.index_mac), &m.value_mac)) }
    pub(super) fn device(&self, d: &Device) -> Result<()> { self.put(Of::Device, b"", &json(d)?) }
    pub(super) fn hidden(&self, e: &LidPnMappingEntry) -> Result<()> {
        let was: Option<LidPnMappingEntry> = read(self.get(Of::Hidden, e.lid.as_bytes())?)?;
        if let Some(was) = was.filter(|w| w.phone_number != e.phone_number) { self.drop(Of::Phone, was.phone_number.as_bytes())?; }
        self.put(Of::Phone, e.phone_number.as_bytes(), e.lid.as_bytes())?;
        self.put(Of::Hidden, e.lid.as_bytes(), &json(e)?)
    }
}

fn mac(name: &str, index: &[u8]) -> Vec<u8> { [name.as_bytes(), &[0], index].concat() }

impl Store {
    /// Made when it isn't there yet.
    pub fn at(file: &Path) -> rusqlite::Result<Self> {
        if let Some(folder) = file.parent() { let _ = std::fs::create_dir_all(folder); }
        Self::of(Connection::open(file)?)
    }
    fn of(db: Connection) -> rusqlite::Result<Self> {
        db.busy_timeout(Duration::from_secs(5))?;
        // A message or two may be lost with the power: WhatsApp sends again what was never said to have arrived.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA cache_size = -512;
            CREATE TABLE IF NOT EXISTS kept (kind INTEGER NOT NULL, key BLOB NOT NULL, value BLOB NOT NULL, at INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (kind, key)) WITHOUT ROWID;")?;
        Ok(Store { db: Mutex::new(db) })
    }

    /// One of its own, as it is now, while somebody else may still have the old one open.
    pub fn copy(from: &Path, to: &Path) -> std::result::Result<(), String> {
        let _ = std::fs::remove_file(to);
        Connection::open(from).and_then(|db| db.execute("VACUUM INTO ?1", [to.to_string_lossy()])).map(drop).map_err(|e| e.to_string())
    }

    fn with<T>(&self, does: impl FnOnce(Kept) -> Result<T>) -> Result<T> { does(Kept(&lock(&self.db))) }
    /// All of it, or none.
    fn at_once<T>(&self, does: impl FnOnce(Kept) -> Result<T>) -> Result<T> {
        let mut db = lock(&self.db);
        let all = db.transaction().map_err(broke)?;
        let done = does(Kept(&all))?;
        all.commit().map_err(broke)?;
        Ok(done)
    }
    /// What it knew elsewhere.
    pub(super) fn fills(&self, does: impl FnOnce(Kept) -> Result<()>) -> Result<()> { self.at_once(does) }
}

#[async_trait]
impl SignalStore for Store {
    async fn put_identity(&self, address: &str, key: [u8; 32]) -> Result<()> { self.with(|k| k.put(Of::Identity, address.as_bytes(), &key)) }
    async fn put_identities_batch(&self, all: &[(Arc<str>, [u8; 32])]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|(a, key)| k.put(Of::Identity, a.as_bytes(), key))) }
    async fn load_identity(&self, address: &str) -> Result<Option<[u8; 32]>> { Ok(self.with(|k| k.get(Of::Identity, address.as_bytes()))?.and_then(|v| v.try_into().ok())) }
    async fn delete_identity(&self, address: &str) -> Result<()> { self.with(|k| k.drop(Of::Identity, address.as_bytes()).map(drop)) }

    async fn get_session(&self, address: &str) -> Result<Option<Bytes>> { Ok(self.with(|k| k.get(Of::Session, address.as_bytes()))?.map(Bytes::from)) }
    async fn get_sessions_batch(&self, all: &[Arc<str>]) -> Result<Vec<(Arc<str>, Bytes)>> { self.with(|k| all.iter().filter_map(|a| k.get(Of::Session, a.as_bytes()).transpose().map(|v| Ok((a.clone(), v?.into())))).collect()) }
    async fn put_session(&self, address: &str, session: &[u8]) -> Result<()> { self.with(|k| k.put(Of::Session, address.as_bytes(), session)) }
    async fn put_sessions_batch(&self, all: &[(Arc<str>, Bytes)]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|(a, s)| k.put(Of::Session, a.as_bytes(), s))) }
    async fn delete_session(&self, address: &str) -> Result<()> { self.with(|k| k.drop(Of::Session, address.as_bytes()).map(drop)) }

    async fn store_prekey(&self, id: u32, record: &[u8], _uploaded: bool) -> Result<()> { self.with(|k| k.put(Of::Prekey, &id.to_be_bytes(), record)) }
    async fn store_prekeys_batch(&self, all: &[(u32, Bytes)], _uploaded: bool) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|(id, r)| k.put(Of::Prekey, &id.to_be_bytes(), r))) }
    async fn load_prekey(&self, id: u32) -> Result<Option<Bytes>> { Ok(self.with(|k| k.get(Of::Prekey, &id.to_be_bytes()))?.map(Bytes::from)) }
    async fn load_prekeys_batch(&self, ids: &[u32]) -> Result<Vec<(u32, Bytes)>> { self.with(|k| ids.iter().filter_map(|id| k.get(Of::Prekey, &id.to_be_bytes()).transpose().map(|v| Ok((*id, v?.into())))).collect()) }
    async fn mark_prekeys_uploaded(&self, _ids: &[u32]) -> Result<()> { Ok(()) }
    async fn remove_prekey(&self, id: u32) -> Result<()> { self.with(|k| k.drop(Of::Prekey, &id.to_be_bytes()).map(drop)) }
    async fn remove_prekeys_batch(&self, ids: &[u32]) -> Result<()> { self.at_once(|k| ids.iter().try_for_each(|id| k.drop(Of::Prekey, &id.to_be_bytes()).map(drop))) }
    async fn get_max_prekey_id(&self) -> Result<u32> {
        self.with(|k| k.0.query_row("SELECT key FROM kept WHERE kind = ? ORDER BY key DESC LIMIT 1", [Of::Prekey as u8], |r| r.get::<_, Vec<u8>>(0)).optional().map_err(broke)).map(|v| v.and_then(|v| v.try_into().ok()).map_or(0, u32::from_be_bytes))
    }
    async fn store_signed_prekey(&self, id: u32, record: &[u8]) -> Result<()> { self.with(|k| k.put(Of::Signed, &id.to_be_bytes(), record)) }
    async fn load_signed_prekey(&self, id: u32) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::Signed, &id.to_be_bytes())) }
    async fn load_all_signed_prekeys(&self) -> Result<Vec<(u32, Vec<u8>)>> { Ok(self.with(|k| k.all(Of::Signed))?.into_iter().filter_map(|(id, r)| Some((u32::from_be_bytes(id.try_into().ok()?), r))).collect()) }
    async fn remove_signed_prekey(&self, id: u32) -> Result<()> { self.with(|k| k.drop(Of::Signed, &id.to_be_bytes()).map(drop)) }

    async fn put_sender_key(&self, address: &str, record: &[u8]) -> Result<()> { self.with(|k| k.put(Of::SenderKey, address.as_bytes(), record)) }
    async fn put_sender_keys_batch(&self, all: &[(Arc<str>, Bytes)]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|(a, r)| k.put(Of::SenderKey, a.as_bytes(), r))) }
    async fn get_sender_key(&self, address: &str) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::SenderKey, address.as_bytes())) }
    async fn delete_sender_key(&self, address: &str) -> Result<()> { self.with(|k| k.drop(Of::SenderKey, address.as_bytes()).map(drop)) }
}

#[async_trait]
impl AppSyncStore for Store {
    async fn get_sync_key(&self, id: &[u8]) -> Result<Option<AppStateSyncKey>> { self.with(|k| read(k.get(Of::SyncKey, id)?)) }
    async fn set_sync_key(&self, id: &[u8], key: AppStateSyncKey) -> Result<()> { self.at_once(|k| { k.put(Of::SyncKey, id, &json(&key)?)?; k.put(Of::LastSyncKey, b"", id) }) }
    async fn get_latest_sync_key_id(&self) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::LastSyncKey, b"")) }
    async fn get_version(&self, name: &str) -> Result<Option<HashState>> { self.with(|k| read(k.get(Of::Version, name.as_bytes())?)) }
    async fn delete_version(&self, name: &str) -> Result<()> { self.with(|k| k.drop(Of::Version, name.as_bytes()).map(drop)) }
    async fn set_version(&self, name: &str, state: HashState) -> Result<()> { self.with(|k| k.put(Of::Version, name.as_bytes(), &json(&state)?)) }
    async fn put_mutation_macs(&self, name: &str, _version: u64, all: &[AppStateMutationMAC]) -> Result<()> { self.at_once(|k| k.macs(name, all)) }
    async fn get_mutation_mac(&self, name: &str, index: &[u8]) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::Mac, &mac(name, index))) }
    async fn delete_mutation_macs(&self, name: &str, all: &[Vec<u8>]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|i| k.drop(Of::Mac, &mac(name, i)).map(drop))) }
    async fn clear_mutation_macs(&self, name: &str) -> Result<()> { self.with(|k| k.drop_between(Of::Mac, all_of(name))) }
    async fn commit_patch(&self, name: &str, state: HashState, removed: &[Vec<u8>], added: &[AppStateMutationMAC]) -> Result<()> {
        self.at_once(|k| {
            k.put(Of::Version, name.as_bytes(), &json(&state)?)?;
            removed.iter().try_for_each(|i| k.drop(Of::Mac, &mac(name, i)).map(drop))?;
            k.macs(name, added)
        })
    }
    // Which labels a chat has is of no use here.
    async fn commit_snapshot_with_labels(&self, name: &str, state: HashState, all: &[AppStateMutationMAC], _labels: Option<LabelCommit<'_>>) -> Result<()> {
        self.at_once(|k| {
            k.drop_between(Of::Mac, all_of(name))?;
            k.macs(name, all)?;
            k.put(Of::Version, name.as_bytes(), &json(&state)?)
        })
    }
}

#[async_trait]
impl ProtocolStore for Store {
    async fn get_sender_key_devices(&self, group: &str) -> Result<Vec<(String, bool)>> {
        Ok(self.with(|k| k.between(Of::SentKeyTo, all_of(group)))?.into_iter().map(|(key, has)| (String::from_utf8_lossy(&key[group.len() + 1..]).into(), has == [1])).collect())
    }
    async fn set_sender_key_status(&self, group: &str, all: &[(&str, bool)]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|(device, has)| k.put(Of::SentKeyTo, &key(&[group, device]), &[*has as u8]))) }
    async fn clear_sender_key_devices(&self, group: &str) -> Result<()> { self.with(|k| k.drop_between(Of::SentKeyTo, all_of(group))) }
    async fn delete_sender_key_device_rows(&self, devices: &[&str]) -> Result<()> {
        self.at_once(|k| k.all(Of::SentKeyTo)?.iter().filter(|(key, _)| devices.iter().any(|d| key.strip_suffix(d.as_bytes()).is_some_and(|k| k.ends_with(&[0])))).try_for_each(|(key, _)| k.drop(Of::SentKeyTo, key).map(drop)))
    }
    async fn clear_all_sender_key_devices(&self) -> Result<()> { self.with(|k| k.drop_between(Of::SentKeyTo, (vec![], vec![255; 9]))) }

    async fn get_lid_mapping(&self, lid: &str) -> Result<Option<LidPnMappingEntry>> { self.with(|k| read(k.get(Of::Hidden, lid.as_bytes())?)) }
    async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> { self.with(|k| match k.get(Of::Phone, phone.as_bytes())? { Some(lid) => read(k.get(Of::Hidden, &lid)?), None => Ok(None) }) }
    async fn put_lid_mapping(&self, e: &LidPnMappingEntry) -> Result<()> { self.at_once(|k| k.hidden(e)) }
    async fn put_lid_mappings(&self, all: &[LidPnMappingEntry]) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|e| k.hidden(e))) }
    async fn get_all_lid_mappings(&self) -> Result<Vec<LidPnMappingEntry>> { self.with(|k| k.all(Of::Hidden))?.into_iter().filter_map(|(_, v)| read(Some(v)).transpose()).collect() }

    async fn save_base_key(&self, address: &str, id: &str, base: &[u8]) -> Result<()> { self.with(|k| k.put_at(Of::BaseKey, &key(&[address, id]), base, clock::secs() as i64)) }
    async fn has_same_base_key(&self, address: &str, id: &str, base: &[u8]) -> Result<bool> { Ok(self.with(|k| k.get(Of::BaseKey, &key(&[address, id])))?.is_some_and(|b| b == base)) }
    async fn delete_base_key(&self, address: &str, id: &str) -> Result<()> { self.with(|k| k.drop(Of::BaseKey, &key(&[address, id])).map(drop)) }
    async fn delete_expired_base_keys(&self, before: i64) -> Result<u32> { self.with(|k| k.drop_before(Of::BaseKey, before)) }

    async fn update_device_list(&self, r: DeviceListRecord) -> Result<()> { self.with(|k| k.put(Of::Devices, r.user.as_bytes(), &json(&r)?)) }
    async fn update_device_lists(&self, all: Vec<DeviceListRecord>) -> Result<()> { self.at_once(|k| all.iter().try_for_each(|r| k.put(Of::Devices, r.user.as_bytes(), &json(r)?))) }
    async fn get_devices(&self, user: &str) -> Result<Option<DeviceListRecord>> { self.with(|k| read(k.get(Of::Devices, user.as_bytes())?)) }
    async fn delete_devices(&self, user: &str) -> Result<()> { self.with(|k| k.drop(Of::Devices, user.as_bytes()).map(drop)) }

    async fn get_group_metadata(&self, group: &str) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::Group, group.as_bytes())) }
    async fn put_group_metadata(&self, group: &str, all: &[u8]) -> Result<()> { self.with(|k| k.put(Of::Group, group.as_bytes(), all)) }
    async fn delete_group_metadata(&self, group: &str) -> Result<()> { self.with(|k| k.drop(Of::Group, group.as_bytes()).map(drop)) }
    async fn put_group_retirement_intent(&self, group: &str, token: &[u8; 16]) -> Result<()> { self.with(|k| k.put(Of::Retired, group.as_bytes(), token)) }
    async fn group_retirement_intent(&self, group: &str) -> Result<Option<[u8; 16]>> { Ok(self.with(|k| k.get(Of::Retired, group.as_bytes()))?.and_then(|t| t.try_into().ok())) }
    async fn clear_group_retirement_intent(&self, group: &str, token: &[u8; 16]) -> Result<bool> { self.at_once(|k| if k.get(Of::Retired, group.as_bytes())?.is_some_and(|t| t == token) { k.drop(Of::Retired, group.as_bytes()) } else { Ok(false) }) }

    async fn get_tc_token(&self, jid: &str) -> Result<Option<TcTokenEntry>> { self.with(|k| read(k.get(Of::Token, jid.as_bytes())?)) }
    async fn put_tc_token(&self, jid: &str, e: &TcTokenEntry) -> Result<()> { self.with(|k| k.put(Of::Token, jid.as_bytes(), &json(e)?)) }
    async fn delete_tc_token(&self, jid: &str) -> Result<()> { self.with(|k| k.drop(Of::Token, jid.as_bytes()).map(drop)) }
    async fn get_all_tc_token_jids(&self) -> Result<Vec<String>> { Ok(self.with(|k| k.all(Of::Token))?.into_iter().map(|(jid, _)| String::from_utf8_lossy(&jid).into()).collect()) }
    async fn delete_expired_tc_tokens(&self, token: i64, sender: i64) -> Result<u32> {
        self.at_once(|k| {
            let mut gone = 0;
            for (jid, v) in k.all(Of::Token)? {
                let Some(e) = read::<TcTokenEntry>(Some(v))? else { continue };
                if (e.token.is_empty() || e.token_timestamp < token) && e.sender_timestamp.is_none_or(|t| t < sender) { gone += k.drop(Of::Token, &jid)? as u32 }
            }
            Ok(gone)
        })
    }
    async fn touch_tc_token_sender_timestamp(&self, jid: &str, at: i64) -> Result<()> {
        self.at_once(|k| {
            let was = read(k.get(Of::Token, jid.as_bytes())?)?;
            let e = was.map_or(TcTokenEntry { token: vec![], token_timestamp: at, sender_timestamp: Some(at) }, |e: TcTokenEntry| TcTokenEntry { sender_timestamp: Some(e.sender_timestamp.map_or(at, |t| t.max(at))), ..e });
            k.put(Of::Token, jid.as_bytes(), &json(&e)?)
        })
    }
    async fn store_received_tc_token(&self, jid: &str, token: &[u8], at: i64) -> Result<()> {
        self.at_once(|k| {
            let was: Option<TcTokenEntry> = read(k.get(Of::Token, jid.as_bytes())?)?;
            if was.as_ref().is_some_and(|e| !e.token.is_empty() && at < e.token_timestamp) { return Ok(()) }
            k.put(Of::Token, jid.as_bytes(), &json(&TcTokenEntry { token: token.into(), token_timestamp: at, sender_timestamp: was.and_then(|e| e.sender_timestamp) })?)
        })
    }

    async fn store_sent_message(&self, chat: &str, id: &str, message: &[u8]) -> Result<()> { self.with(|k| k.put_at(Of::Sent, &key(&[chat, id]), message, clock::secs() as i64)) }
    async fn get_sent_message(&self, chat: &str, id: &str) -> Result<Option<Vec<u8>>> { self.with(|k| k.get(Of::Sent, &key(&[chat, id]))) }
    async fn take_sent_message(&self, chat: &str, id: &str) -> Result<Option<Vec<u8>>> { self.at_once(|k| { let was = k.get(Of::Sent, &key(&[chat, id]))?; k.drop(Of::Sent, &key(&[chat, id]))?; Ok(was) }) }
    async fn delete_expired_sent_messages(&self, before: i64) -> Result<u32> { self.with(|k| k.drop_before(Of::Sent, before)) }
}

/// What an answer to a message is locked with: a key, and when the message was sent. Kept until `at`, or for good with a 0 there.
#[async_trait]
impl MsgSecretStore for Store {
    async fn put_msg_secrets(&self, all: Vec<MsgSecretEntry>) -> Result<usize> {
        self.at_once(|k| {
            for e in &all {
                let name = key(&[&e.chat, &e.sender, &e.msg_id]);
                let (until, sent) = match k.dated(Of::Secret, &name)? { Some((was, until)) => (merge_msg_secret_expiry(until, e.expires_at), merge_msg_secret_message_ts(when(&was), e.message_ts)), None => (e.expires_at, e.message_ts) };
                k.put_at(Of::Secret, &name, &[&e.secret[..], &sent.to_be_bytes()].concat(), until)?;
            }
            Ok(all.len())
        })
    }
    async fn get_stored_msg_secret(&self, chat: &str, sender: &str, id: &str) -> Result<Option<StoredMessageSecret>> {
        self.with(|k| k.get(Of::Secret, &key(&[chat, sender, id])))?.filter(|v| v.len() == 40).map(|v| StoredMessageSecret::from_stored_bytes(&v[..32], when(&v))).transpose()
    }
    async fn delete_expired_msg_secrets(&self, before: i64) -> Result<u32> { self.with(|k| k.0.execute("DELETE FROM kept WHERE kind = ? AND at != 0 AND at <= ?", params![Of::Secret as u8, before]).map(|n| n as u32).map_err(broke)) }
}

fn when(secret: &[u8]) -> i64 { secret.get(32..40).and_then(|b| b.try_into().ok()).map_or(0, i64::from_be_bytes) }

#[async_trait]
impl DeviceStore for Store {
    async fn save(&self, device: &Device) -> Result<()> { self.with(|k| k.device(device)) }
    async fn load(&self) -> Result<Option<Device>> { self.with(|k| read(k.get(Of::Device, b"")?)) }
    async fn exists(&self) -> Result<bool> { Ok(self.with(|k| k.get(Of::Device, b""))?.is_some()) }
    async fn create(&self) -> Result<i32> { Ok(1) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn new() -> Store { Store::of(Connection::open_in_memory().unwrap()).unwrap() }
    fn person(lid: &str, phone: &str) -> LidPnMappingEntry { LidPnMappingEntry { lid: lid.into(), phone_number: phone.into(), created_at: 1, updated_at: 1, learning_source: "other".into() } }

    #[tokio::test]
    async fn one_kind_or_name_never_takes_another_with_it() {
        let s = new();
        s.set_sender_key_status("1@g.us", &[("a:1", true), ("b", false)]).await.unwrap();
        s.set_sender_key_status("1@g.us2", &[("a:1", true), ("xa:1", true)]).await.unwrap();
        s.clear_sender_key_devices("1@g.us").await.unwrap();
        assert!(s.get_sender_key_devices("1@g.us").await.unwrap().is_empty());
        assert_eq!(s.get_sender_key_devices("1@g.us2").await.unwrap(), [("a:1".into(), true), ("xa:1".into(), true)]);
        s.delete_sender_key_device_rows(&["a:1"]).await.unwrap();
        assert_eq!(s.get_sender_key_devices("1@g.us2").await.unwrap(), [("xa:1".into(), true)]);
        let macs = |n: u8| [AppStateMutationMAC { index_mac: vec![n; 32], value_mac: vec![n; 3] }];
        for (name, n) in [("regular", 1), ("regular_high", 255)] { s.put_mutation_macs(name, 1, &macs(n)).await.unwrap() }
        s.clear_mutation_macs("regular").await.unwrap();
        assert_eq!((s.get_mutation_mac("regular", &[1; 32]).await.unwrap(), s.get_mutation_mac("regular_high", &[255; 32]).await.unwrap()), (None, Some(vec![255; 3])));
    }

    #[tokio::test]
    async fn somebody_who_has_a_new_number() {
        let s = new();
        s.put_lid_mappings(&[person("9001", "447700900123"), person("9002", "447700900124")]).await.unwrap();
        s.put_lid_mapping(&person("9001", "447700900199")).await.unwrap();
        assert!(s.get_pn_mapping("447700900123").await.unwrap().is_none());
        assert_eq!((s.get_pn_mapping("447700900199").await.unwrap().unwrap().lid.to_string(), s.get_all_lid_mappings().await.unwrap().len()), ("9001".into(), 2));
    }

    #[tokio::test]
    async fn keys_by_their_number() {
        let s = new();
        assert_eq!(s.get_max_prekey_id().await.unwrap(), 0);
        let all: Vec<(u32, Bytes)> = [9, 300, 70_000].map(|id| (id, Bytes::from(id.to_string()))).into();
        s.store_prekeys_batch(&all, false).await.unwrap();
        assert_eq!((s.get_max_prekey_id().await.unwrap(), s.load_prekeys_batch(&[300, 5, 9]).await.unwrap()), (70_000, vec![all[1].clone(), all[0].clone()]));
        s.remove_prekeys_batch(&[70_000, 5]).await.unwrap();
        assert_eq!(s.get_max_prekey_id().await.unwrap(), 300);
    }

    #[tokio::test]
    async fn what_is_only_kept_for_a_while() {
        let s = new();
        s.store_sent_message("c", "1", b"hi").await.unwrap();
        assert_eq!((s.delete_expired_sent_messages(clock::secs() as i64 - 9).await.unwrap(), s.take_sent_message("c", "1").await.unwrap().as_deref(), s.get_sent_message("c", "1").await.unwrap()), (0, Some(&b"hi"[..]), None));
        // A newer token stays when an older one comes late, and one somebody still uses is not thrown away.
        s.store_received_tc_token("a", b"new", 50).await.unwrap();
        s.store_received_tc_token("a", b"old", 40).await.unwrap();
        s.touch_tc_token_sender_timestamp("a", 70).await.unwrap();
        s.touch_tc_token_sender_timestamp("b", 10).await.unwrap();
        let a = s.get_tc_token("a").await.unwrap().unwrap();
        assert_eq!((&a.token[..], a.token_timestamp, a.sender_timestamp), (&b"new"[..], 50, Some(70)));
        assert_eq!((s.delete_expired_tc_tokens(60, 60).await.unwrap(), s.get_all_tc_token_jids().await.unwrap()), (1, vec!["a".to_string()]));
    }

    #[tokio::test]
    async fn half_of_it_is_never_kept() {
        let s = new();
        assert!(s.fills(|k| { k.put(Of::Session, b"a", b"1")?; Err(StoreError::Serialization("no".into())) }).is_err());
        assert!(s.get_session("a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn copied_while_it_is_open() {
        let folder = std::env::temp_dir().join(format!("llmselfbot-keys-{}", std::process::id()));
        let (here, there) = (folder.join("keys.db"), folder.join("copy.db"));
        let s = Store::at(&here).unwrap();
        s.put_session("a", b"1").await.unwrap();
        for _ in 0..2 { Store::copy(&here, &there).unwrap() }
        s.put_session("a", b"2").await.unwrap();
        let t = Store::at(&there).unwrap();
        assert_eq!((t.get_session("a").await.unwrap().as_deref(), s.get_session("a").await.unwrap().as_deref()), (Some(&b"1"[..]), Some(&b"2"[..])));
        drop((s, t));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
