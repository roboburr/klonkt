//! Patreon-licentie (`services/PatreonService.js`): Klonkt Premium.

use std::sync::Mutex;

use axum::http::Method;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::ap::transport::safe_fetch;
use crate::config::Config;
use crate::render::is_premium;
use crate::{js, settings};

const ISSUER: &str = "klonkt-license";

static PUB_CACHE: Mutex<Option<(String, String)>> = Mutex::new(None);

pub fn premium_enabled(cfg: &Config) -> bool {
    cfg.premium_enabled
}

pub fn license_base(cfg: &Config) -> &str {
    &cfg.patreon_license_url
}

async fn license_public_key_pem(cfg: &Config) -> Result<String, String> {
    if let Some((base, pem)) = PUB_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clone()
        && base == cfg.patreon_license_url
    {
        return Ok(pem);
    }
    let url = format!("{}/pubkey", cfg.patreon_license_url);
    let res = safe_fetch(cfg, Method::GET, &url, vec![], None).await?;
    if res.status < 200 || res.status >= 300 {
        return Err(format!("pubkey fetch failed: {}", res.status));
    }
    let pem = String::from_utf8_lossy(&res.body).into_owned();
    *PUB_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((cfg.patreon_license_url.clone(), pem.clone()));
    Ok(pem)
}

/// `verifyEntitlementToken(token)` uit `services/PatreonService.js`.
pub async fn verify_entitlement_token(cfg: &Config, token: &str) -> Result<Value, String> {
    let pem = license_public_key_pem(cfg).await?;
    verify_entitlement_with_pem(&pem, token, jiff::Timestamp::now().as_second() as f64)
}

pub fn verify_entitlement_with_pem(pem: &str, token: &str, now_sec: f64) -> Result<Value, String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("malformed token".into());
    }
    let (h, p, s) = (parts[0], parts[1], parts[2]);
    let hdr_bytes = URL_SAFE_NO_PAD.decode(h.trim_end_matches('=')).map_err(|_| "malformed token")?;
    let hdr: Value = serde_json::from_slice(&hdr_bytes).map_err(|_| "malformed token")?;
    if hdr.get("alg").and_then(Value::as_str) != Some("EdDSA") {
        return Err("unexpected alg".into());
    }
    let sig_bytes = URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(|_| "invalid signature")?;
    let sig = Signature::from_slice(&sig_bytes).map_err(|_| "invalid signature")?;
    let b64: String = pem
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----"))
        .collect();
    let der = STANDARD.decode(b64).map_err(|e| format!("bad pubkey: {e}"))?;
    let raw: &[u8; 32] = der
        .strip_prefix(&[0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00])
        .and_then(|r| r.try_into().ok())
        .ok_or_else(|| "bad pubkey: expected Ed25519 SPKI".to_owned())?;
    let vk = VerifyingKey::from_bytes(raw).map_err(|e| format!("bad pubkey: {e}"))?;
    let msg = format!("{h}.{p}");
    vk.verify(msg.as_bytes(), &sig).map_err(|_| "invalid signature")?;

    let pay_bytes = URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).map_err(|_| "malformed token")?;
    let payload: Value = serde_json::from_slice(&pay_bytes).map_err(|_| "malformed token")?;
    if payload.get("iss").and_then(Value::as_str) != Some(ISSUER) {
        return Err("unexpected issuer".into());
    }
    if let Some(exp) = payload.get("exp").and_then(Value::as_f64)
        && exp != 0.0
        && exp < now_sec
    {
        return Err("expired token".into());
    }
    Ok(payload)
}

/// `storeEntitlement(payload, token)`.
pub fn store_entitlement(conn: &Connection, payload: &Value, token: &str) -> rusqlite::Result<()> {
    let entitled = if payload.get("entitled").is_some_and(crate::ap::is_truthy) { "1" } else { "0" };
    let sub = payload.get("sub").map(js::to_js_string).unwrap_or_default();
    let cents = payload.get("lifetime_support_cents").map(js::to_js_string).unwrap_or_else(|| "0".into());
    let exp = payload.get("exp").map(js::to_js_string).unwrap_or_else(|| "0".into());
    settings::set(conn, "patreon_entitled", entitled)?;
    settings::set(conn, "patreon_sub", &sub)?;
    settings::set(conn, "patreon_support_cents", &cents)?;
    settings::set(conn, "patreon_token_exp", &exp)?;
    settings::set(conn, "patreon_token", token)?;
    Ok(())
}

/// `clearEntitlement()`.
pub fn clear_entitlement(conn: &Connection) -> rusqlite::Result<()> {
    for k in ["patreon_entitled", "patreon_sub", "patreon_support_cents", "patreon_token_exp", "patreon_token"] {
        settings::set(conn, k, "")?;
    }
    Ok(())
}

/// `entitlementStatus()` uit `services/PatreonService.js`.
pub fn entitlement_status(conn: &Connection, cfg: &Config) -> rusqlite::Result<Value> {
    let sub = settings::get(conn, "patreon_sub", "")?;
    let exp_s = settings::get(conn, "patreon_token_exp", "0")?;
    let cents_s = settings::get(conn, "patreon_support_cents", "0")?;
    let exp = js::json_to_number(&Value::String(exp_s));
    let cents = js::json_to_number(&Value::String(cents_s));
    let entitled = settings::get(conn, "patreon_entitled", "")? == "1";
    Ok(json!({
        "enabled": cfg.premium_enabled,
        "premium": cfg.premium_enabled && is_premium(conn)?,
        "connected": entitled,
        "sub": if sub.is_empty() { Value::Null } else { json!(sub) },
        "supportCents": if cents.is_nan() { 0.0 } else { cents },
        "exp": if exp.is_nan() { 0.0 } else { exp },
    }))
}
