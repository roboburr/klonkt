//! Pseudonieme passkeys voor betaalde posts (`src/services/PasskeyService.js`).
//!
//! Minimaal maar strikt: ondersteunt `attestationType: "none"` met ES256 (-7),
//! EdDSA (-8) en RS256 (-257) zonder extra WebAuthn-crate.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DEFAULT_TTL_DAYS: i64 = 32;

/// `(rpID, origin)` afgeleid uit `base`.
pub fn rp_for(base: &str) -> (String, String) {
    let origin = base.trim_end_matches('/').to_owned();
    // `hostOf(base).split(':')[0]` (shaer-21r2), met een IPv6-adres zonder
    // haken zoals hier al gebeurde.
    let full = klonkt_http::request::host_of(&origin);
    let host = match full.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or("").to_owned(),
        None => full.split(':').next().unwrap_or("").to_owned(),
    };
    (host, origin)
}

fn rand_b64u(len: usize) -> String {
    let mut buf = vec![0u8; len];
    getrandom::fill(&mut buf).expect("OS RNG unavailable");
    URL_SAFE_NO_PAD.encode(buf)
}

/// `registrationOptions(base, siteSlug)`.
pub fn registration_options(base: &str, site_slug: &str) -> Value {
    let (rp_id, _) = rp_for(base);
    json!({
        "rp": { "name": format!("Supporter of {site_slug}"), "id": rp_id },
        "user": {
            "id": rand_b64u(16),
            "name": "supporter",
            "displayName": "Supporter",
        },
        "challenge": rand_b64u(32),
        "pubKeyCredParams": [
            { "alg": -8, "type": "public-key" },
            { "alg": -7, "type": "public-key" },
            { "alg": -257, "type": "public-key" },
        ],
        "timeout": 120000,
        "excludeCredentials": [],
        "authenticatorSelection": {
            "residentKey": "required",
            "requireResidentKey": true,
            "userVerification": "preferred",
        },
        "attestation": "none",
    })
}

/// `authenticationOptions(base)`.
pub fn authentication_options(base: &str) -> Value {
    let (rp_id, _) = rp_for(base);
    json!({
        "challenge": rand_b64u(32),
        "timeout": 60000,
        "rpId": rp_id,
        "allowCredentials": [],
        "userVerification": "preferred",
    })
}

pub struct VerifiedCredential {
    pub credential_id: String,
    pub public_key_b64u: String,
    pub counter: i64,
    pub transports: Option<String>,
}

#[derive(Debug, Clone)]
enum Cbor {
    Uint(u64),
    Nint(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(#[allow(dead_code)] Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Bool(#[allow(dead_code)] bool),
    Null,
}

impl Cbor {
    fn map_get_int(&self, key: i128) -> Option<&Cbor> {
        let Cbor::Map(entries) = self else { return None };
        entries.iter().find_map(|(k, v)| match k {
            Cbor::Uint(u) if (*u as i128) == key => Some(v),
            Cbor::Nint(n) if *n == key => Some(v),
            _ => None,
        })
    }

    fn map_get_text(&self, key: &str) -> Option<&Cbor> {
        let Cbor::Map(entries) = self else { return None };
        entries.iter().find_map(|(k, v)| match k {
            Cbor::Text(s) if s == key => Some(v),
            _ => None,
        })
    }

    fn as_i128(&self) -> Option<i128> {
        match self {
            Cbor::Uint(u) => Some(*u as i128),
            Cbor::Nint(n) => Some(*n),
            _ => None,
        }
    }

    fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Cbor::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }
}

fn cbor_arg(data: &[u8], pos: &mut usize, addl: u8) -> Option<u64> {
    match addl {
        0..=23 => Some(addl as u64),
        24 => {
            let b = *data.get(*pos)?;
            *pos += 1;
            Some(b as u64)
        }
        25 => {
            let s = data.get(*pos..*pos + 2)?;
            *pos += 2;
            Some(u16::from_be_bytes([s[0], s[1]]) as u64)
        }
        26 => {
            let s = data.get(*pos..*pos + 4)?;
            *pos += 4;
            Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as u64)
        }
        27 => {
            let s = data.get(*pos..*pos + 8)?;
            *pos += 8;
            Some(u64::from_be_bytes(s.try_into().ok()?))
        }
        _ => None,
    }
}

fn decode_cbor(data: &[u8], pos: &mut usize, depth: usize) -> Option<Cbor> {
    if depth > 16 {
        return None;
    }
    let initial = *data.get(*pos)?;
    *pos += 1;
    let major = initial >> 5;
    let addl = initial & 0x1f;
    match major {
        0 => Some(Cbor::Uint(cbor_arg(data, pos, addl)?)),
        1 => Some(Cbor::Nint(-1 - (cbor_arg(data, pos, addl)? as i128))),
        2 => {
            let len = usize::try_from(cbor_arg(data, pos, addl)?).ok()?;
            let slice = data.get(*pos..*pos + len)?;
            *pos += len;
            Some(Cbor::Bytes(slice.to_vec()))
        }
        3 => {
            let len = usize::try_from(cbor_arg(data, pos, addl)?).ok()?;
            let slice = data.get(*pos..*pos + len)?;
            *pos += len;
            Some(Cbor::Text(std::str::from_utf8(slice).ok()?.to_owned()))
        }
        4 => {
            let len = usize::try_from(cbor_arg(data, pos, addl)?).ok()?;
            if len > 1024 {
                return None;
            }
            let mut items = Vec::with_capacity(len);
            for _ in 0..len {
                items.push(decode_cbor(data, pos, depth + 1)?);
            }
            Some(Cbor::Array(items))
        }
        5 => {
            let len = usize::try_from(cbor_arg(data, pos, addl)?).ok()?;
            if len > 1024 {
                return None;
            }
            let mut entries = Vec::with_capacity(len);
            for _ in 0..len {
                let k = decode_cbor(data, pos, depth + 1)?;
                let v = decode_cbor(data, pos, depth + 1)?;
                entries.push((k, v));
            }
            Some(Cbor::Map(entries))
        }
        6 => {
            let _tag = cbor_arg(data, pos, addl)?;
            decode_cbor(data, pos, depth + 1)
        }
        7 => match addl {
            20 => Some(Cbor::Bool(false)),
            21 => Some(Cbor::Bool(true)),
            22 | 23 => Some(Cbor::Null),
            _ => None,
        },
        _ => None,
    }
}

fn decode_client_data(response: &Value, expected_type: &str, expected_challenge: &str, expected_origin: &str) -> Option<Vec<u8>> {
    let b64 = response.pointer("/response/clientDataJSON").and_then(Value::as_str)?;
    let raw = URL_SAFE_NO_PAD.decode(b64).ok()?;
    let json: Value = serde_json::from_slice(&raw).ok()?;
    if json.get("type").and_then(Value::as_str)? != expected_type {
        return None;
    }
    if json.get("challenge").and_then(Value::as_str)? != expected_challenge {
        return None;
    }
    if json.get("origin").and_then(Value::as_str)? != expected_origin {
        return None;
    }
    Some(raw)
}

fn check_rp_and_flags(auth_data: &[u8], rp_id: &str) -> Option<(u8, u32)> {
    if auth_data.len() < 37 {
        return None;
    }
    let expected_hash = Sha256::digest(rp_id.as_bytes());
    if auth_data[..32] != expected_hash[..] {
        return None;
    }
    let flags = auth_data[32];
    if flags & 0x01 == 0 {
        // User Present (UP) vereist.
        return None;
    }
    let sign_count = u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    Some((flags, sign_count))
}

/// `verifyRegistration(base, response, expectedChallenge)`.
pub fn verify_registration(base: &str, response: &Value, expected_challenge: &str) -> Option<VerifiedCredential> {
    let (rp_id, origin) = rp_for(base);
    decode_client_data(response, "webauthn.create", expected_challenge, &origin)?;
    let att_b64 = response.pointer("/response/attestationObject").and_then(Value::as_str)?;
    let att_raw = URL_SAFE_NO_PAD.decode(att_b64).ok()?;
    let mut pos = 0;
    let att_obj = decode_cbor(&att_raw, &mut pos, 0)?;
    let auth_data = att_obj.map_get_text("authData")?.as_bytes()?;
    let (flags, sign_count) = check_rp_and_flags(auth_data, &rp_id)?;
    if flags & 0x40 == 0 || auth_data.len() < 55 {
        return None;
    }
    let cred_len = u16::from_be_bytes([auth_data[53], auth_data[54]]) as usize;
    let cred_end = 55 + cred_len;
    if auth_data.len() <= cred_end {
        return None;
    }
    let cred_id_bytes = &auth_data[55..cred_end];
    let cose_slice = &auth_data[cred_end..];
    let mut cpos = 0;
    let cose = decode_cbor(cose_slice, &mut cpos, 0)?;
    // Controleer dat de COSE-sleutel geldig en ondersteund is.
    let alg = cose.map_get_int(3)?.as_i128()?;
    if !matches!(alg, -7 | -8 | -257) {
        return None;
    }
    let cose_bytes = &cose_slice[..cpos];
    let transports = response
        .pointer("/response/transports")
        .filter(|v| v.is_array())
        .and_then(|v| serde_json::to_string(v).ok());
    Some(VerifiedCredential {
        credential_id: URL_SAFE_NO_PAD.encode(cred_id_bytes),
        public_key_b64u: URL_SAFE_NO_PAD.encode(cose_bytes),
        counter: sign_count as i64,
        transports,
    })
}

fn verify_cose_signature(cose_bytes: &[u8], signed_data: &[u8], sig: &[u8]) -> bool {
    let mut pos = 0;
    let Some(cose) = decode_cbor(cose_bytes, &mut pos, 0) else { return false };
    let Some(kty) = cose.map_get_int(1).and_then(Cbor::as_i128) else { return false };
    let Some(alg) = cose.map_get_int(3).and_then(Cbor::as_i128) else { return false };

    match (kty, alg) {
        // ES256 (EC2 / P-256)
        (2, -7) => {
            if cose.map_get_int(-1).and_then(Cbor::as_i128) != Some(1) {
                return false;
            }
            let (Some(x), Some(y)) = (cose.map_get_int(-2).and_then(Cbor::as_bytes), cose.map_get_int(-3).and_then(Cbor::as_bytes)) else {
                return false;
            };
            if x.len() != 32 || y.len() != 32 {
                return false;
            }
            let mut point = Vec::with_capacity(65);
            point.push(0x04);
            point.extend_from_slice(x);
            point.extend_from_slice(y);
            ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, &point)
                .verify(signed_data, sig)
                .is_ok()
        }
        // EdDSA (OKP / Ed25519)
        (1, -8) => {
            if cose.map_get_int(-1).and_then(Cbor::as_i128) != Some(6) {
                return false;
            }
            let Some(x) = cose.map_get_int(-2).and_then(Cbor::as_bytes) else { return false };
            let Ok(pk_bytes): Result<[u8; 32], _> = x.try_into() else { return false };
            let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&pk_bytes) else { return false };
            let Ok(s_bytes): Result<[u8; 64], _> = sig.try_into() else { return false };
            let signature = ed25519_dalek::Signature::from_bytes(&s_bytes);
            vk.verify_strict(signed_data, &signature).is_ok()
        }
        // RS256 (RSA / PKCS#1 v1.5)
        (3, -257) => {
            let (Some(n), Some(e)) = (cose.map_get_int(-1).and_then(Cbor::as_bytes), cose.map_get_int(-2).and_then(Cbor::as_bytes)) else {
                return false;
            };
            let Ok(pk) = rsa::RsaPublicKey::new(rsa::BigUint::from_bytes_be(n), rsa::BigUint::from_bytes_be(e)) else {
                return false;
            };
            let vk = rsa::pkcs1v15::VerifyingKey::<rsa::sha2::Sha256>::new(pk);
            let Ok(signature) = rsa::pkcs1v15::Signature::try_from(sig) else { return false };
            rsa::signature::Verifier::verify(&vk, signed_data, &signature).is_ok()
        }
        _ => false,
    }
}

pub struct Entitlement {
    pub public_key: String,
    pub counter: i64,
    pub min_cents: i64,
}

/// `verifyAssertion(base, response, expectedChallenge, ent)`.
pub fn verify_assertion(base: &str, response: &Value, expected_challenge: &str, ent: &Entitlement) -> Option<i64> {
    let (rp_id, origin) = rp_for(base);
    let client_data_raw = decode_client_data(response, "webauthn.get", expected_challenge, &origin)?;
    let auth_b64 = response.pointer("/response/authenticatorData").and_then(Value::as_str)?;
    let auth_data = URL_SAFE_NO_PAD.decode(auth_b64).ok()?;
    let (_, new_counter) = check_rp_and_flags(&auth_data, &rp_id)?;
    let sig_b64 = response.pointer("/response/signature").and_then(Value::as_str)?;
    let sig = URL_SAFE_NO_PAD.decode(sig_b64).ok()?;
    let cose_bytes = URL_SAFE_NO_PAD.decode(&ent.public_key).ok()?;

    let client_hash = Sha256::digest(&client_data_raw);
    let mut signed = Vec::with_capacity(auth_data.len() + 32);
    signed.extend_from_slice(&auth_data);
    signed.extend_from_slice(&client_hash);

    if !verify_cose_signature(&cose_bytes, &signed, &sig) {
        return None;
    }
    if (new_counter as i64) != 0 || ent.counter != 0 {
        if (new_counter as i64) <= ent.counter {
            return None;
        }
    }
    Some(new_counter as i64)
}

pub fn store_entitlement(conn: &Connection, site_id: &str, cred: &VerifiedCredential, min_cents: i64) -> rusqlite::Result<i64> {
    let now = jiff::Timestamp::now().as_second();
    let expires_at = now + DEFAULT_TTL_DAYS * 86400;
    conn.execute(
        "INSERT INTO paid_entitlements
            (credential_id, site_id, public_key, counter, transports, min_cents, expires_at, created_at)
         VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)
         ON CONFLICT(credential_id) DO UPDATE SET
            public_key=excluded.public_key, counter=excluded.counter, transports=excluded.transports,
            min_cents=excluded.min_cents, expires_at=excluded.expires_at",
        params![
            cred.credential_id,
            site_id,
            cred.public_key_b64u,
            cred.counter,
            cred.transports,
            min_cents.max(0),
            expires_at,
        ],
    )?;
    Ok(expires_at)
}

pub fn get_entitlement(conn: &Connection, credential_id: &str, site_id: &str) -> rusqlite::Result<Option<Entitlement>> {
    let now = jiff::Timestamp::now().as_second();
    let row: Option<(String, i64, i64, i64)> = conn
        .query_row(
            "SELECT public_key, COALESCE(counter, 0), COALESCE(min_cents, 0), COALESCE(expires_at, 0)
             FROM paid_entitlements WHERE credential_id = ? AND site_id = ?",
            params![credential_id, site_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok(row.and_then(|(public_key, counter, min_cents, expires_at)| {
        if expires_at < now {
            None
        } else {
            Some(Entitlement { public_key, counter, min_cents })
        }
    }))
}

pub fn bump_counter(conn: &Connection, credential_id: &str, new_counter: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE paid_entitlements SET counter = ? WHERE credential_id = ?", params![new_counter, credential_id])?;
    Ok(())
}
