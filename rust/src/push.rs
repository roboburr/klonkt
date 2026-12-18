//! Web Push (VAPID RFC 8030 + Payload Encryption RFC 8291), uit `services/PushService.js`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::http::Method;
use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE_NO_PAD};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use url::Url;

use crate::ap::transport::safe_fetch;
use crate::config::Config;
use crate::render::row_object;
use crate::{js, settings};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VapidKeys {
    pub public_key: String,
    pub private_key: String,
}

static KEY_CACHE: Mutex<Option<(PathBuf, VapidKeys)>> = Mutex::new(None);
static LAST_PUSH: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

pub fn default_alerts() -> Value {
    json!({ "follow": 1, "reply": 1, "like": 0, "boost": 0, "dm": 1, "help": 1, "guardian": 1 })
}

fn key_file_path(cfg: &Config) -> PathBuf {
    let dir = if cfg.database_path == Path::new(":memory:") {
        PathBuf::from("storage")
    } else {
        match cfg.database_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        }
    };
    dir.join(".vapid")
}

/// Bouwt een P-256 PKCS#8 v1 DER voor `ring` vanuit een ruwe 32-byte privésleutel en
/// een 65-byte ongecomprimeerde publieke sleutel (formaat van `web-push`).
fn p256_raw_to_pkcs8(priv_raw: &[u8; 32], pub_uncompressed: &[u8; 65]) -> Vec<u8> {
    // PKCS#8 PrivateKeyInfo met ECPrivateKey (RFC 5915) voor P-256 (1.2.840.10045.3.1.7)
    let mut der = Vec::with_capacity(138);
    der.extend_from_slice(&[
        0x30, 0x81, 0x87, 0x02, 0x01, 0x00, // SEQUENCE { version 0
        0x30, 0x13, // AlgorithmIdentifier
        0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, // id-ecPublicKey
        0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07, // prime256v1
        0x04, 0x6D, // OCTET STRING (109 bytes)
        0x30, 0x6B, 0x02, 0x01, 0x01, // ECPrivateKey { version 1
        0x04, 0x20, // OCTET STRING (32 bytes private)
    ]);
    der.extend_from_slice(priv_raw);
    der.extend_from_slice(&[0xA1, 0x44, 0x03, 0x42, 0x00]); // [1] BIT STRING (65 bytes)
    der.extend_from_slice(pub_uncompressed);
    der
}

fn generate_vapid_keys() -> Result<VapidKeys, String> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).map_err(|_| "vapid gen")?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).map_err(|_| "vapid parse")?;
    let pub_bytes = pair.public_key().as_ref();
    // Zoek de 32-byte OCTET STRING (04 20 <32 bytes>) in de PKCS#8-uitvoer van ring.
    let doc = pkcs8.as_ref();
    let priv_raw = doc
        .windows(34)
        .find(|w| w[0] == 0x04 && w[1] == 0x20)
        .map(|w| &w[2..34])
        .ok_or_else(|| "vapid extract".to_owned())?;
    Ok(VapidKeys {
        public_key: URL_SAFE_NO_PAD.encode(pub_bytes),
        private_key: URL_SAFE_NO_PAD.encode(priv_raw),
    })
}

pub fn vapid_keys(cfg: &Config) -> Option<VapidKeys> {
    if let (Some(pub_k), Some(priv_k)) = (&cfg.vapid_public_key, &cfg.vapid_private_key) {
        return Some(VapidKeys { public_key: pub_k.clone(), private_key: priv_k.clone() });
    }
    let file = key_file_path(cfg);
    {
        let cache = KEY_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((p, k)) = cache.as_ref()
            && *p == file
        {
            return Some(k.clone());
        }
    }
    if let Ok(raw) = std::fs::read_to_string(&file)
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
        && let (Some(pk), Some(sk)) = (v.get("publicKey").and_then(Value::as_str), v.get("privateKey").and_then(Value::as_str))
        && !pk.is_empty()
        && !sk.is_empty()
    {
        let k = VapidKeys { public_key: pk.to_owned(), private_key: sk.to_owned() };
        *KEY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((file, k.clone()));
        return Some(k);
    }
    let fresh = generate_vapid_keys().ok()?;
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).ok()?;
    }
    let body = json!({ "publicKey": fresh.public_key, "privateKey": fresh.private_key }).to_string();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    use std::io::Write;
    opts.open(&file).ok()?.write_all(body.as_bytes()).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    *KEY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((file, fresh.clone()));
    Some(fresh)
}

pub fn public_key(cfg: &Config) -> Option<String> {
    vapid_keys(cfg).map(|k| k.public_key)
}

pub fn push_ready(cfg: &Config) -> bool {
    public_key(cfg).is_some()
}

pub fn save_subscription(
    conn: &Connection,
    endpoint: &str,
    user_id: &str,
    p256dh: &str,
    auth: &str,
    alert_types: Option<&Map<String, Value>>,
    ua_label: Option<&str>,
) -> rusqlite::Result<bool> {
    if endpoint.is_empty() || user_id.is_empty() || p256dh.is_empty() || auth.is_empty() {
        return Ok(false);
    }
    let mut alerts = default_alerts().as_object().cloned().unwrap_or_default();
    if let Some(a) = alert_types {
        for (k, v) in a {
            alerts.insert(k.clone(), v.clone());
        }
    }
    let alerts_json = Value::Object(alerts).to_string();
    let ua = ua_label.filter(|s| !s.is_empty());
    conn.execute(
        "INSERT INTO push_subscriptions (endpoint, user_id, p256dh, auth, alert_types, ua_label, created_at)
         VALUES (?,?,?,?,?,?,CURRENT_TIMESTAMP)
         ON CONFLICT(endpoint) DO UPDATE SET
           user_id=excluded.user_id, p256dh=excluded.p256dh, auth=excluded.auth,
           alert_types=excluded.alert_types, ua_label=excluded.ua_label",
        params![endpoint, user_id, p256dh, auth, alerts_json, ua],
    )?;
    Ok(true)
}

pub fn delete_subscription(conn: &Connection, endpoint: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute("DELETE FROM push_subscriptions WHERE endpoint = ?", [endpoint])? > 0)
}

pub fn list_subscriptions(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut st = conn.prepare("SELECT endpoint, alert_types, ua_label, created_at, last_ok_at FROM push_subscriptions WHERE user_id = ? ORDER BY created_at")?;
    let rows = st.query_map([user_id], row_object)?;
    rows.map(|r| r.map(Value::Object)).collect()
}

pub fn update_alerts(conn: &Connection, endpoint: &str, user_id: &str, alert_types: Option<&Map<String, Value>>) -> rusqlite::Result<bool> {
    let mut alerts = default_alerts().as_object().cloned().unwrap_or_default();
    if let Some(a) = alert_types {
        for (k, v) in a {
            alerts.insert(k.clone(), v.clone());
        }
    }
    let alerts_json = Value::Object(alerts).to_string();
    Ok(conn.execute(
        "UPDATE push_subscriptions SET alert_types = ? WHERE endpoint = ? AND user_id = ?",
        params![alerts_json, endpoint, user_id],
    )? > 0)
}

pub fn throttled(user_id: &str, kind: &str, now_seconds: i64) -> bool {
    let window = match kind {
        "follow" => 60,
        "reply" | "dm" | "guardian" => 30,
        "like" | "boost" => 300,
        "test" | "help" => 0,
        _ => 60,
    };
    if window == 0 {
        return false;
    }
    let key = format!("{user_id}:{kind}");
    let mut guard = LAST_PUSH.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&prev) = map.get(&key)
        && now_seconds - prev < window
    {
        return true;
    }
    map.insert(key, now_seconds);
    false
}

fn subject_for(cfg: &Config, conn: &Connection) -> String {
    if let Some(s) = &cfg.vapid_subject {
        return s.clone();
    }
    let base = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    if base.starts_with("https://") {
        return base.to_owned();
    }
    let from = settings::get(conn, "smtp_from", "").unwrap_or_default();
    let from = if from.is_empty() { cfg.smtp.from.clone() } else { from };
    let clean = from.rsplit_once('<').map(|(_, r)| r).unwrap_or(&from).split('>').next().unwrap_or("").trim();
    if clean.contains('@') { format!("mailto:{clean}") } else { "mailto:webpush@invalid.local".into() }
}

fn b64_dec_flex(s: &str) -> Option<Vec<u8>> {
    let norm = s.trim().trim_end_matches('=').replace('+', "-").replace('/', "_");
    URL_SAFE_NO_PAD.decode(norm).ok()
}

struct OutLen(usize);
impl KeyType for OutLen {
    fn len(&self) -> usize {
        self.0
    }
}

/// RFC 8291 (`aes128gcm`) payload-versleuteling voor Web Push.
pub fn encrypt_webpush_payload(ua_pub_b64: &str, auth_b64: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let ua_raw: [u8; 65] = b64_dec_flex(ua_pub_b64).and_then(|v| v.try_into().ok()).ok_or("bad p256dh")?;
    let auth_raw: [u8; 16] = b64_dec_flex(auth_b64).and_then(|v| v.try_into().ok()).ok_or("bad auth")?;

    let rng = SystemRandom::new();
    let eph = EphemeralPrivateKey::generate(&ECDH_P256, &rng).map_err(|_| "eph gen")?;
    let eph_pub_bytes = eph.compute_public_key().map_err(|_| "eph pub")?;
    let eph_pub: [u8; 65] = eph_pub_bytes.as_ref().try_into().map_err(|_| "eph len")?;
    let peer = UnparsedPublicKey::new(&ECDH_P256, &ua_raw);

    let salt_bytes = crate::random::bytes::<16>();
    let ikm = agree_ephemeral(eph, &peer, |shared| -> [u8; 32] {
        let prk = Salt::new(HKDF_SHA256, &auth_raw).extract(shared);
        let mut key_info = Vec::with_capacity(14 + 65 + 65);
        key_info.extend_from_slice(b"WebPush: info\x00");
        key_info.extend_from_slice(&ua_raw);
        key_info.extend_from_slice(&eph_pub);
        let info_slice = [key_info.as_slice()];
        let okm = prk.expand(&info_slice, OutLen(32)).expect("hkdf ikm");
        let mut out = [0u8; 32];
        okm.fill(&mut out).expect("hkdf fill");
        out
    })
    .map_err(|_| "ecdh")?;

    let prk = Salt::new(HKDF_SHA256, &salt_bytes).extract(&ikm);
    let mut cek = [0u8; 16];
    let cek_info = [b"Content-Encoding: aes128gcm\x00".as_slice()];
    prk.expand(&cek_info, OutLen(16)).map_err(|_| "cek")?.fill(&mut cek).map_err(|_| "cek fill")?;

    let mut nonce = [0u8; 12];
    let nonce_info = [b"Content-Encoding: nonce\x00".as_slice()];
    prk.expand(&nonce_info, OutLen(12)).map_err(|_| "nonce")?.fill(&mut nonce).map_err(|_| "nonce fill")?;

    let mut buf = Vec::with_capacity(plaintext.len() + 1 + 16);
    buf.extend_from_slice(plaintext);
    buf.push(0x02);
    let aead = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).map_err(|_| "aes128")?);
    aead.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut buf)
        .map_err(|_| "seal")?;

    let mut out = Vec::with_capacity(16 + 4 + 1 + 65 + buf.len());
    out.extend_from_slice(&salt_bytes);
    out.extend_from_slice(&4096u32.to_be_bytes());
    out.push(65);
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&buf);
    Ok(out)
}

fn sign_vapid_jwt(keys: &VapidKeys, aud: &str, sub: &str, exp: i64) -> Result<String, String> {
    let pub_raw: [u8; 65] = b64_dec_flex(&keys.public_key).and_then(|v| v.try_into().ok()).ok_or("bad vapid pub")?;
    let priv_raw: [u8; 32] = b64_dec_flex(&keys.private_key).and_then(|v| v.try_into().ok()).ok_or("bad vapid priv")?;
    let pkcs8 = p256_raw_to_pkcs8(&priv_raw, &pub_raw);
    let rng = SystemRandom::new();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, &rng).map_err(|_| "vapid keypair")?;
    let h = URL_SAFE_NO_PAD.encode(r#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = json!({ "aud": aud, "exp": exp, "sub": sub }).to_string();
    let b = URL_SAFE_NO_PAD.encode(claims.as_bytes());
    let input = format!("{h}.{b}");
    let sig = pair.sign(&rng, input.as_bytes()).map_err(|_| "vapid sign")?;
    Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref())))
}

/// `notifyUser(userId, { type, title, body, url })` uit `services/PushService.js`.
pub async fn notify_user(
    db: &crate::Db,
    cfg: &Config,
    user_id: &str,
    kind: &str,
    title: &str,
    body_text: &str,
    target_url: &str,
) -> usize {
    let Some(keys) = vapid_keys(cfg) else { return 0 };
    let now_s = jiff::Timestamp::now().as_second();
    if throttled(user_id, kind, now_s) {
        return 0;
    }
    let uid = user_id.to_owned();
    let cfg_c = cfg.clone();
    let Ok((sub_str, rows)) = db
        .run(move |conn| {
            let sub = subject_for(&cfg_c, conn);
            let mut st = conn.prepare("SELECT * FROM push_subscriptions WHERE user_id = ?")?;
            let list: Vec<(String, String, String, String)> = st
                .query_map([&uid], |r| {
                    Ok((
                        r.get::<_, String>("endpoint")?,
                        r.get::<_, String>("p256dh")?,
                        r.get::<_, String>("auth")?,
                        r.get::<_, Option<String>>("alert_types")?.unwrap_or_default(),
                    ))
                })?
                .filter_map(Result::ok)
                .collect();
            Ok((sub, list))
        })
        .await
    else {
        return 0;
    };

    let payload = json!({
        "type": kind,
        "title": js::slice_utf16(title, 120),
        "body": js::slice_utf16(body_text, 240),
        "url": if target_url.is_empty() { "/" } else { target_url },
    })
    .to_string();

    let mut sent = 0usize;
    for (endpoint, p256dh, auth, alerts_raw) in rows {
        if kind != "test" {
            let mut alerts = default_alerts().as_object().cloned().unwrap_or_default();
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&alerts_raw) {
                for (k, v) in m {
                    alerts.insert(k, v);
                }
            }
            if !alerts.get(kind).is_some_and(crate::ap::is_truthy) {
                continue;
            }
        }
        let Ok(ep_url) = Url::parse(&endpoint) else { continue };
        let aud = format!("{}://{}", ep_url.scheme(), ep_url.host_str().unwrap_or(""));
        let Ok(jwt) = sign_vapid_jwt(&keys, &aud, &sub_str, now_s + 12 * 3600) else { continue };
        let Ok(enc) = encrypt_webpush_payload(&p256dh, &auth, payload.as_bytes()) else { continue };
        let hdrs = vec![
            ("authorization".into(), format!("vapid t={jwt}, k={}", keys.public_key)),
            ("content-encoding".into(), "aes128gcm".into()),
            ("content-type".into(), "application/octet-stream".into()),
            ("ttl".into(), "3600".into()),
        ];
        match safe_fetch(cfg, Method::POST, &endpoint, hdrs, Some(enc)).await {
            Ok(r) if (200..300).contains(&r.status) => {
                sent += 1;
                let ep_c = endpoint.clone();
                let _ = db
                    .run(move |conn| conn.execute("UPDATE push_subscriptions SET last_ok_at = CURRENT_TIMESTAMP WHERE endpoint = ?", [ep_c]).map(|_| ()))
                    .await;
            }
            Ok(r) if r.status == 404 || r.status == 410 => {
                let ep_c = endpoint.clone();
                let _ = db.run(move |conn| delete_subscription(conn, &ep_c).map(|_| ())).await;
            }
            _ => {}
        }
    }
    sent
}

/// `notifySite(slug, event)` uit `services/PushService.js`.
pub async fn notify_site(
    db: &crate::Db,
    cfg: &Config,
    slug: &str,
    kind: &str,
    title: &str,
    body_text: &str,
    target_url: &str,
) -> usize {
    let sl = slug.to_owned();
    let owner: Option<String> = db
        .run(move |conn| {
            conn.query_row("SELECT owner_id FROM sites WHERE slug = ?", [sl], |r| r.get(0))
                .optional()
        })
        .await
        .ok()
        .flatten();
    let Some(uid) = owner.filter(|s| !s.is_empty()) else { return 0 };
    notify_user(db, cfg, &uid, kind, title, body_text, target_url).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vapid_en_rfc8291_werkt_met_ring() {
        let keys = generate_vapid_keys().unwrap();
        assert!(!keys.public_key.is_empty());
        assert!(!keys.private_key.is_empty());
        let jwt = sign_vapid_jwt(&keys, "https://push.example", "https://klonkt.test", 2_000_000_000).unwrap();
        assert_eq!(jwt.split('.').count(), 3);

        // Wepush subscriber keypair simulatie + RFC 8291 encrypt
        let sub_keys = generate_vapid_keys().unwrap();
        let auth = URL_SAFE_NO_PAD.encode(crate::random::bytes::<16>());
        let ct = encrypt_webpush_payload(&sub_keys.public_key, &auth, br#"{"type":"test"}"#).unwrap();
        assert!(ct.len() > 86);
        assert_eq!(ct[20], 65);
    }
}
