//! A number that was linked before this was in Rust (Baileys' folder of JSON files) stays linked: the same device goes on. What it
//! had agreed on with each other device is agreed on anew by itself, the first time they write.
use super::store::{Of, Store};
use crate::{clock, py};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{fs, path::Path, sync::Arc};
use whatsapp_rust::{wacore::{libsignal::{protocol::{KeyPair, PrivateKey, PublicKey}, store::record_helpers::new_pre_key_record}, store::{Device, traits::LidPnMappingEntry}}, waproto::{codec::pre_key_record_to_vec, whatsapp::ADVSignedDeviceIdentity}};

/// Bytes as it writes them: in base64, on their own or in `{"type": "Buffer", "data": …}`.
fn bytes(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::String(s) => STANDARD.decode(s).ok(),
        Value::Array(all) => all.iter().map(|n| n.as_u64()?.try_into().ok()).collect(),
        Value::Object(o) => bytes(o.get("data")?),
        _ => None,
    }
}
fn exactly<const N: usize>(v: &Value) -> Option<[u8; N]> { bytes(v)?.try_into().ok() }
fn pair(v: &Value) -> Option<KeyPair> {
    let (public, private) = (bytes(&v["public"])?, bytes(&v["private"])?);
    // Some have the byte before it that says which kind of key it is.
    Some(KeyPair::new(PublicKey::from_djb_public_key_bytes(public.strip_prefix(&[5]).filter(|k| k.len() == 32).unwrap_or(&public)).ok()?, PrivateKey::deserialize(&private).ok()?))
}

fn read(file: &Path) -> Option<Value> { serde_json::from_slice(&fs::read(file).ok()?).ok() }
fn number(v: &Value) -> Option<u32> { v.as_u64()?.try_into().ok() }

/// The device it is, once the phone had agreed.
fn device(creds: &Value) -> Option<Device> {
    let (me, signed, account) = (&creds["me"], &creds["signedPreKey"], &creds["account"]);
    let mut d = Device::new();
    (d.pn, d.lid) = (Some(me["id"].as_str()?.parse().ok()?), me["lid"].as_str().and_then(|j| j.parse().ok()));
    d.push_name = py::text_or_empty(&me["name"]);
    d.registration_id = number(&creds["registrationId"])?;
    (d.noise_key, d.identity_key) = (pair(&creds["noiseKey"])?, pair(&creds["signedIdentityKey"])?);
    (d.signed_pre_key, d.signed_pre_key_id, d.signed_pre_key_signature) = (pair(&signed["keyPair"])?, number(&signed["keyId"])?, exactly(&signed["signature"])?);
    d.adv_secret_key = exactly(&creds["advSecretKey"])?;
    let mut a = ADVSignedDeviceIdentity::default();
    (a.details, a.account_signature, a.device_signature) = (Some(bytes(&account["details"])?), Some(bytes(&account["accountSignature"])?), Some(bytes(&account["deviceSignature"])?));
    a.account_signature_key = bytes(&account["accountSignatureKey"]);
    d.account = Some(Arc::new(a));
    (d.next_pre_key_id, d.first_unupload_pre_key_id) = (number(&creds["nextPreKeyId"]).unwrap_or(1), number(&creds["firstUnuploadedPreKeyId"]).unwrap_or(1));
    (d.server_has_prekeys, d.edge_routing_info) = (d.first_unupload_pre_key_id > 1, bytes(&creds["routingInfo"]));
    Some(d)
}

/// Whether there is one in this folder. A link nobody finished has no account in it yet.
pub fn is_there(folder: &Path) -> bool { read(&folder.join("creds.json")).is_some_and(|c| c["me"]["id"].is_string() && c["account"].is_object()) }

/// Makes its keys anew in `to`, and leaves the old ones where they are.
pub fn takes_over(folder: &Path, to: &Path) -> Result<(), String> {
    let d = read(&folder.join("creds.json")).as_ref().and_then(device).ok_or("the link made by an older version can't be read")?;
    let new = to.with_extension("new");
    let _ = fs::remove_file(&new);
    let store = Store::at(&new).map_err(|e| e.to_string())?;
    let now = clock::secs() as i64;
    store.fills(|k| {
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(name) = name.strip_suffix(".json") else { continue };
            if let Some(id) = name.strip_prefix("pre-key-").and_then(|n| n.parse::<u32>().ok()) {
                let Some(keys) = read(&e.path()).as_ref().and_then(pair) else { continue };
                k.put(Of::Prekey, &id.to_be_bytes(), &pre_key_record_to_vec(&new_pre_key_record(id, &keys)))?;
            } else if let Some(lid) = name.strip_prefix("lid-mapping-").and_then(|n| n.strip_suffix("_reverse")) {
                let Some(Value::String(phone)) = read(&e.path()) else { continue };
                k.hidden(&LidPnMappingEntry { lid: lid.into(), phone_number: phone, created_at: now, updated_at: now, learning_source: "other".into() })?;
            }
        }
        k.device(&d)
    }).map_err(|e| e.to_string())?;
    drop(store);
    // In one file, so that it is there whole or not at all.
    Store::copy(&new, &to.with_extension("whole"))?;
    fs::rename(to.with_extension("whole"), to).map_err(|e| e.to_string())?;
    for left in ["new", "new-wal", "new-shm"] { let _ = fs::remove_file(to.with_extension(left)); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use whatsapp_rust::{wacore::store::traits::*, waproto::codec::pre_key_record_decode};

    #[tokio::test]
    async fn a_link_made_before_goes_on() {
        let folder = std::env::temp_dir().join(format!("llmselfbot-old-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, v: Value| fs::write(folder.join(format!("{name}.json")), v.to_string()).unwrap();
        let buffer = |b: &[u8]| json!({ "type": "Buffer", "data": STANDARD.encode(b) });
        let new = || KeyPair::generate(&mut rand::make_rng::<rand::rngs::StdRng>());
        let shown = |k: &KeyPair| json!({ "public": buffer(k.public_key.public_key_bytes()), "private": buffer(k.private_key.serialize()) });
        let (noise, me, signed, once) = (new(), new(), new(), new());
        // One that nobody finished is none.
        write("creds", json!({ "registrationId": 77 }));
        assert!(!is_there(&folder) && takes_over(&folder, &folder.join("keys.db")).is_err() && !folder.join("keys.db").exists());
        write("creds", json!({
            "me": { "id": "447711111111:9@s.whatsapp.net", "lid": "9000:9@lid", "name": "Zoe" }, "registrationId": 77, "noiseKey": shown(&noise), "signedIdentityKey": shown(&me),
            "signedPreKey": { "keyPair": shown(&signed), "keyId": 3, "signature": buffer(&[8; 64]) }, "advSecretKey": STANDARD.encode([5; 32]), "nextPreKeyId": 31, "firstUnuploadedPreKeyId": 31,
            "account": { "details": STANDARD.encode(b"details"), "accountSignature": STANDARD.encode([6; 64]), "accountSignatureKey": STANDARD.encode([7; 32]), "deviceSignature": STANDARD.encode([9; 64]) },
        }));
        write("pre-key-30", shown(&once));
        write("lid-mapping-9001_reverse", json!("447700900123"));
        write("lid-mapping-447700900123", json!("9001"));
        write("pre-key-31", json!("not a key"));
        assert!(is_there(&folder));
        takes_over(&folder, &folder.join("keys.db")).unwrap();
        let store = Store::at(&folder.join("keys.db")).unwrap();
        let d = store.load().await.unwrap().unwrap();
        assert_eq!((d.pn.unwrap().to_string(), d.lid.unwrap().to_string(), &*d.push_name, d.registration_id), ("447711111111:9@s.whatsapp.net".into(), "9000:9@lid".into(), "Zoe", 77));
        assert_eq!((d.signed_pre_key_id, d.signed_pre_key_signature, d.adv_secret_key, d.next_pre_key_id, d.server_has_prekeys), (3, [8; 64], [5; 32], 31, true));
        assert_eq!([&d.noise_key, &d.identity_key, &d.signed_pre_key].map(|k| k.private_key.serialize()), [&noise, &me, &signed].map(|k| k.private_key.serialize()));
        assert_eq!(d.account.unwrap().account_signature_key.as_deref(), Some(&[7; 32][..]));
        let kept = pre_key_record_decode(&store.load_prekey(30).await.unwrap().unwrap()).unwrap();
        assert!(kept.id == Some(30) && kept.private_key.as_deref() == Some(&once.private_key.serialize()[..]) && store.load_prekey(31).await.unwrap().is_none());
        assert_eq!(store.get_lid_mapping("9001").await.unwrap().unwrap().phone_number, "447700900123");
        // What it came from stays: whoever goes back to the version before this one still has it.
        drop(store);
        assert!(folder.join("creds.json").exists() && !folder.join("keys.new").exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
