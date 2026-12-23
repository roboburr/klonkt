//! OAuth-bearertokens en autorisaties voor C2S, uit services/OAuthService.js:
//! publieke clients (RFC 7591), autorisatiecodes met PKCE S256, tokens
//! opzoeken en de scope nalopen.
//!
//! Tokens staan gehasht in de database (sha256, base64url); het token zelf
//! komt nooit in een tabel.

use std::sync::LazyLock;

use axum::http::header::{CACHE_CONTROL, WWW_AUTHENTICATE};
use axum::http::{Method, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::http::reply::Reply;
use crate::http::request::url_host;
use crate::js;
use crate::row::JsRow;

/// Geldigheidsduur van een autorisatiecode (`CODE_TTL_MS`, 10 minuten).
pub const CODE_TTL_MS: i64 = 10 * 60 * 1000;

/// Wat een client mag vragen (`SCOPES_SUPPORTED`, RFC 8414).
pub const SCOPES_SUPPORTED: &[&str] = &["read", "write", "c2s", "write:door"];

/// Wat een route vraagt: `read`, `write` of `write:door`.
pub type Need = &'static str;

/// Wat een route vraagt als hij niets noemt (`FULL`): lezen en schrijven.
pub const FULL: &[Need] = &["read", "write"];

/// `GRANTS`: wat een scope toestaat.
fn grants(part: &str) -> &'static [&'static str] {
    match part {
        "c2s" => &["read", "write", "write:door"],
        "read" => &["read"],
        "write" => &["write", "write:door"],
        "write:door" => &["write:door"],
        _ => &[],
    }
}

/// De rechten achter een opgeslagen scope (`grantsOf`). Een leeg veld is `c2s`.
pub fn grants_of(scope: Option<&str>) -> Vec<&'static str> {
    let parts: Vec<&str> = scope
        .unwrap_or("")
        .split(js::is_js_whitespace)
        .filter(|p| !p.is_empty())
        .collect();
    let parts = if parts.is_empty() { vec!["c2s"] } else { parts };
    let mut out = Vec::new();
    for p in parts {
        for g in grants(p) {
            if !out.contains(g) {
                out.push(*g);
            }
        }
    }
    out
}

/// `parseScope(scope)`: onbekende scope wordt geweigerd (RFC 6749 §4.1.2.1),
/// leeg wordt `c2s`.
pub fn parse_scope(scope: Option<&str>) -> Result<(String, Vec<String>), (&'static str, String)> {
    let raw = scope.unwrap_or("");
    let mut parts: Vec<String> = Vec::new();
    for p in raw.split(js::is_js_whitespace).filter(|p| !p.is_empty()) {
        if !parts.iter().any(|x| x == p) {
            parts.push(p.to_owned());
        }
    }
    if parts.is_empty() {
        return Ok(("c2s".to_owned(), vec!["c2s".to_owned()]));
    }
    let unknown: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !SCOPES_SUPPORTED.contains(p))
        .collect();
    if !unknown.is_empty() {
        return Err(("invalid_scope", format!("unsupported scope: {}", unknown.join(" "))));
    }
    Ok((parts.join(" "), parts))
}

/// `validRedirectUri(uri)` (RFC 8252 §7.1).
pub fn valid_redirect_uri(uri: &str) -> bool {
    static REVERSE_DNS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[a-z0-9-]+(\.[a-z0-9-]+)+$").unwrap());
    let Ok(u) = Url::parse(uri) else { return false };
    match u.scheme() {
        "https" => true,
        "http" => {
            matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
                || url_host(&u).starts_with("127.0.0.1:")
                || url_host(&u).starts_with("localhost:")
                || url_host(&u).starts_with("[::1]:")
        }
        other => REVERSE_DNS.is_match(other),
    }
}

/// Geregistreerde OAuth-client.
#[derive(Clone, Debug)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

/// `registerClient({ client_name, redirect_uris })` (RFC 7591).
pub fn register_client(conn: &Connection, client_name: Option<&Value>, redirect_uris: Option<&Value>) -> rusqlite::Result<Result<Value, Value>> {
    let raw_name = client_name.filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
    let trimmed = js::trim(&raw_name);
    let name: String = trimmed.chars().take(120).collect();
    if name.is_empty() {
        return Ok(Err(json!({
            "error": "invalid_client_metadata",
            "error_description": "client_name is required",
        })));
    }
    let uris: Vec<String> = match redirect_uris {
        Some(Value::Array(arr)) => arr.iter().filter(|v| crate::ap::is_truthy(v)).map(js::to_js_string).collect(),
        Some(v) if crate::ap::is_truthy(v) => vec![js::to_js_string(v)],
        _ => Vec::new(),
    };
    if uris.is_empty() || !uris.iter().all(|u| valid_redirect_uri(u)) {
        return Ok(Err(json!({
            "error": "invalid_redirect_uri",
            "error_description": "redirect_uris must be https, loopback http, or a reverse-DNS custom scheme",
        })));
    }
    let client_id = URL_SAFE_NO_PAD.encode(crate::random::bytes::<18>());
    let uris_json = js::stringify(&json!(uris));
    conn.execute(
        "INSERT INTO oauth_clients (client_id, client_name, redirect_uris) VALUES (?,?,?)",
        params![client_id, name, uris_json],
    )?;
    Ok(Ok(json!({
        "client_id": client_id,
        "client_name": name,
        "redirect_uris": uris,
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
    })))
}

/// `getClient(clientId)`.
pub fn get_client(conn: &Connection, client_id: &str) -> rusqlite::Result<Option<OAuthClient>> {
    let Some(row) = conn
        .query_row("SELECT * FROM oauth_clients WHERE client_id = ?", [client_id], JsRow::from_row)
        .optional()?
    else {
        return Ok(None);
    };
    let redirect_uris: Vec<String> = row
        .str("redirect_uris")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    Ok(Some(OAuthClient {
        client_id: row.str("client_id").unwrap_or_default(),
        client_name: row.str("client_name").unwrap_or_default(),
        redirect_uris,
    }))
}

/// `createCode(...)`: eenmalige autorisatiecode met PKCE S256 uitgeven (10 min geldig).
pub fn create_code(
    conn: &Connection,
    client_id: &str,
    user_id: &str,
    site_slug: &str,
    redirect_uri: &str,
    code_challenge: &str,
    scope: Option<&str>,
) -> rusqlite::Result<Result<String, (&'static str, String)>> {
    static PKCE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{43}$").unwrap());
    if !PKCE_RE.is_match(code_challenge) {
        return Ok(Err(("invalid_request", "PKCE S256 code_challenge is required".to_owned())));
    }
    let (norm_scope, _) = match parse_scope(scope) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    let code = URL_SAFE_NO_PAD.encode(crate::random::bytes::<24>());
    let expires_ms = jiff::Timestamp::now().as_millisecond() + CODE_TTL_MS;
    let expires_at = jiff::Timestamp::from_millisecond(expires_ms)
        .ok()
        .and_then(js::iso)
        .unwrap_or_default();
    conn.execute(
        "INSERT INTO oauth_codes (code, client_id, user_id, site_slug, redirect_uri, code_challenge, scope, expires_at)
         VALUES (?,?,?,?,?,?,?,?)",
        params![code, client_id, user_id, site_slug, redirect_uri, code_challenge, norm_scope, expires_at],
    )?;
    Ok(Ok(code))
}

/// `exchangeCode(...)`: autorisatiecode + PKCE-verifier inwisselen voor een bearertoken.
pub fn exchange_code(
    conn: &Connection,
    code: &str,
    client_id: &str,
    redirect_uri: &str,
    code_verifier: &str,
) -> rusqlite::Result<Result<Value, Value>> {
    let row = conn
        .query_row("SELECT * FROM oauth_codes WHERE code = ?", [code], JsRow::from_row)
        .optional()?;
    if let Some(ref r) = row {
        let _ = conn.execute("DELETE FROM oauth_codes WHERE code = ?", params![r.value("code")]);
    }
    let Some(row) = row else {
        return Ok(Err(json!({ "error": "invalid_grant" })));
    };
    let now_ms = jiff::Timestamp::now().as_millisecond();
    if row
        .str("expires_at")
        .as_deref()
        .and_then(js::date_parse)
        .is_some_and(|ts| ts.as_millisecond() < now_ms)
    {
        return Ok(Err(json!({ "error": "invalid_grant", "error_description": "code expired" })));
    }
    if row.str("client_id").as_deref() != Some(client_id) {
        return Ok(Err(json!({ "error": "invalid_grant", "error_description": "client mismatch" })));
    }
    if row.str("redirect_uri").as_deref() != Some(redirect_uri) {
        return Ok(Err(json!({ "error": "invalid_grant", "error_description": "redirect_uri mismatch" })));
    }
    let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
    if row.str("code_challenge").as_deref() != Some(expected.as_str()) {
        return Ok(Err(json!({ "error": "invalid_grant", "error_description": "PKCE verification failed" })));
    }
    let token = URL_SAFE_NO_PAD.encode(crate::random::bytes::<32>());
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()));
    let scope = row.str("scope").unwrap_or_else(|| "c2s".to_owned());
    conn.execute(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, row.value("client_id"), row.value("user_id"), row.value("site_slug"), scope],
    )?;
    Ok(Ok(json!({
        "access_token": token,
        "token_type": "Bearer",
        "scope": scope,
    })))
}

/// `revokeToken(token)`.
pub fn revoke_token(conn: &Connection, token: &str) {
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()));
    let _ = conn.execute("DELETE FROM oauth_tokens WHERE token_hash = ?", [hash]);
}

/// `listAuthorizations(userId)` uit `OAuthService.js`.
pub fn list_authorizations(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut st = conn.prepare(
        "SELECT t.token_hash, t.site_slug, t.scope, t.created_at, t.last_used_at, c.client_name
           FROM oauth_tokens t
           LEFT JOIN oauth_clients c ON c.client_id = t.client_id
          WHERE t.user_id = ?
          ORDER BY t.created_at DESC",
    )?;
    let rows = st.query_map([user_id], crate::render::row_object)?;
    rows.map(|r| r.map(Value::Object)).collect()
}

/// `revokeAuthorization(userId, tokenHash)` uit `OAuthService.js`.
pub fn revoke_authorization(conn: &Connection, user_id: &str, token_hash: &str) -> bool {
    conn.execute("DELETE FROM oauth_tokens WHERE token_hash = ? AND user_id = ?", rusqlite::params![token_hash, user_id])
        .is_ok_and(|n| n > 0)
}

/// `scopeAllows(scope, need)`: dekt de scope van dit token alles wat gevraagd
/// wordt? Een leeg scopeveld is een oud c2s-token.
pub fn scope_allows(scope: Option<&str>, need: &[Need]) -> bool {
    let parts: Vec<&str> = scope.unwrap_or("").split(js::is_js_whitespace).filter(|p| !p.is_empty()).collect();
    let parts = if parts.is_empty() { vec!["c2s"] } else { parts };
    need.iter().all(|n| parts.iter().any(|p| grants(p).contains(n)))
}

/// `needFor(req)`: wat een C2S-verzoek vraagt, op de methode. Lezen is `read`,
/// al het andere `write`, met de drie paden van Playtime als uitzondering.
/// `path` is wat Express `req.path` noemde: in de poort het stuk na de slug.
pub fn need_for(method: &Method, path: &str) -> Option<Need> {
    let pad = path.trim_end_matches('/');
    let lezen = *method == Method::GET || *method == Method::HEAD;
    if pad.ends_with("/door") {
        return if lezen { None } else { Some("write:door") };
    }
    if pad.ends_with("/identityProofs") {
        return Some("write:door");
    }
    if pad.ends_with("/openDoors") {
        return Some(if lezen { "read" } else { "write:door" });
    }
    if pad.ends_with("/actors/refresh") {
        return Some("read");
    }
    Some(if lezen { "read" } else { "write" })
}

static BEARER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Bearer\s+([A-Za-z0-9_-]{20,})$").unwrap());

/// `/^Bearer(?:\s|$)/i`: zegt de header dat er een bearer-token in hoort?
pub fn looks_like_bearer(authorization: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^Bearer(?:\s|$)").unwrap());
    RE.is_match(authorization)
}

fn token_hash(authorization: Option<&str>) -> Option<String> {
    let header = js::trim(authorization?);
    let token = BEARER.captures(header)?.get(1)?.as_str();
    Some(URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes())))
}

/// Wat `inspectBearer` over een token weet.
#[derive(Clone, Debug, Default)]
pub struct TokenInfo {
    pub scope: Option<String>,
    pub client_id: Option<String>,
    /// Alleen in PAP gelezen.
    pub pap_status: Option<String>,
    pub pap_suspended: bool,
}

/// `inspectBearer(authHeader)`: het token achter een header, zonder iets te
/// controleren of bij te werken.
pub fn inspect_bearer(conn: &Connection, pap: bool, authorization: Option<&str>) -> rusqlite::Result<Option<TokenInfo>> {
    let Some(hash) = token_hash(authorization) else { return Ok(None) };
    if pap {
        conn.query_row(
            "SELECT t.scope, t.client_id, u.pap_status, u.pap_suspended_at FROM oauth_tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ?",
            params![hash],
            |r| {
                let row = JsRow::from_row(r)?;
                Ok(TokenInfo {
                    scope: row.str("scope"),
                    client_id: row.str("client_id"),
                    pap_status: row.str("pap_status"),
                    pap_suspended: row.truthy("pap_suspended_at"),
                })
            },
        )
        .optional()
    } else {
        conn.query_row("SELECT scope, client_id FROM oauth_tokens WHERE token_hash = ?", params![hash], |r| {
            let row = JsRow::from_row(r)?;
            Ok(TokenInfo { scope: row.str("scope"), client_id: row.str("client_id"), ..Default::default() })
        })
        .optional()
    }
}

/// Wat `verifyBearer` teruggeeft: de gebruiker en de site van het token.
#[derive(Clone, Debug)]
pub struct Bearer {
    pub user: JsRow,
    pub site: JsRow,
    pub scope: Option<String>,
    pub client_id: Option<String>,
}

/// `canFederate(user)` uit services/PapAccounts.js.
fn can_federate(pap: bool, user: &JsRow) -> bool {
    !pap || (user.str("pap_status").as_deref() == Some("approved")
        && !user.truthy("pap_suspended_at")
        && !user.truthy("pap_closing_at"))
}

/// `verifyBearer(authHeader, need)`: het token, zijn gebruiker en zijn site, als
/// de scope dekt wat de route vraagt. Werkt `last_used_at` bij, zoals Node.
pub fn verify_bearer(
    conn: &Connection,
    pap: bool,
    authorization: Option<&str>,
    need: &[Need],
) -> rusqlite::Result<Option<Bearer>> {
    verify_bearer_opts(conn, pap, authorization, need, false)
}

/// `verifyBearer(authHeader, need, { pendingOutbox })`.
pub fn verify_bearer_opts(
    conn: &Connection,
    pap: bool,
    authorization: Option<&str>,
    need: &[Need],
    pending_outbox: bool,
) -> rusqlite::Result<Option<Bearer>> {
    let Some(hash) = token_hash(authorization) else { return Ok(None) };
    let Some(token) = conn
        .query_row("SELECT * FROM oauth_tokens WHERE token_hash = ?", params![hash], JsRow::from_row)
        .optional()?
    else {
        return Ok(None);
    };
    let scope = token.str("scope");
    if !scope_allows(scope.as_deref(), need) {
        return Ok(None);
    }
    // Niet fataal in Node (een try zonder catch-inhoud), dus hier ook niet.
    let _ = conn.execute("UPDATE oauth_tokens SET last_used_at = CURRENT_TIMESTAMP WHERE token_hash = ?", params![hash]);
    let user = conn
        .query_row("SELECT * FROM users WHERE id = ?", params![token.value("user_id")], JsRow::from_row)
        .optional()?;
    let site = conn
        .query_row("SELECT * FROM sites WHERE slug = ?", params![token.value("site_slug")], JsRow::from_row)
        .optional()?;
    let (Some(user), Some(site)) = (user, site) else { return Ok(None) };
    if pap {
        let wants_write = need.iter().any(|n| n.starts_with("write"));
        if site.value("owner_id") != user.value("id")
            || user.str("pap_status").as_deref() == Some("rejected")
            || user.truthy("pap_suspended_at")
            || user.truthy("pap_closing_at")
            || (!pending_outbox && wants_write && !can_federate(pap, &user))
        {
            return Ok(None);
        }
    }
    mark_app_use(conn, user.value("id"));
    Ok(Some(Bearer { user, site, scope, client_id: token.str("client_id") }))
}

/// `markAppUse(userId)`: het laatste app-gebruik van het account (beheer:
/// laatste activiteit, shaer-yomp). Hoogstens een keer per minuut geschreven,
/// en alleen voor een verzoek dat ook doorgaat. Niet fataal, zoals in Node.
fn mark_app_use(conn: &Connection, user_id: &rusqlite::types::Value) {
    let _ = conn.execute(
        "INSERT INTO account_app_use (user_id, used_at) VALUES (?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))
      ON CONFLICT(user_id) DO UPDATE SET used_at = excluded.used_at
      WHERE used_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-60 seconds')",
        params![user_id],
    );
}

/// `invalidBearer(res)` uit routes/activitypub.js: een token dat we niet
/// kennen, met de reden erbij (RFC 6750).
pub fn invalid_bearer() -> Reply {
    Reply::new()
        .cache_control("no-store")
        .set(WWW_AUTHENTICATE, "Bearer error=\"invalid_token\"")
        .status(StatusCode::UNAUTHORIZED)
        .json(&json!({ "error": "invalid_token" }))
}

/// `clientNotAuthorized(res, { clientId, need })`: FEP-c180, de scope van deze
/// client dekt het verzoek niet.
pub fn client_not_authorized(client_id: Option<&str>, need: Option<Need>) -> Reply {
    let detail = match need {
        Some(n) => format!("This token's scope does not include {n}."),
        None => "This token's scope does not cover this request.".into(),
    };
    let body = json!({
        "type": "https://w3id.org/fep/c180#client-not-authorized",
        "title": "Client not authorized",
        "status": 403,
        "detail": detail,
        "client": client_id.filter(|c| !c.is_empty()),
    });
    Reply::new().status(StatusCode::FORBIDDEN).content_type("application/problem+json").send(js::stringify(&body))
}

/// Een JSON-fout met `no-store`, zoals de poort ze geeft.
pub fn json_error(status: StatusCode, error: &str, no_store: bool) -> Reply {
    let r = Reply::new();
    let r = if no_store { r.set(CACHE_CONTROL, "no-store") } else { r };
    r.status(status).json(&json!({ "error": error }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn need_for_volgt_de_methode() {
        // Uit test/scopes.test.js.
        let n = |m: &str, p: &str| need_for(&Method::from_bytes(m.as_bytes()).unwrap(), p);
        assert_eq!(n("GET", "/ap/users/x/inbox"), Some("read"));
        assert_eq!(n("HEAD", "/ap/users/x/following"), Some("read"));
        assert_eq!(n("POST", "/ap/users/x/outbox"), Some("write"));
        assert_eq!(n("DELETE", "/ap/users/x/anything-new"), Some("write"));
        assert_eq!(n("GET", "/ap/users/x/door"), None);
        assert_eq!(n("PUT", "/ap/users/x/door/"), Some("write:door"));
        assert_eq!(n("POST", "/ap/users/x/identityProofs"), Some("write:door"));
        assert_eq!(n("GET", "/ap/users/x/openDoors"), Some("read"));
        assert_eq!(n("PUT", "/ap/users/x/openDoors"), Some("write:door"));
        assert_eq!(n("POST", "/ap/users/x/actors/refresh"), Some("read"));
        assert_eq!(n("GET", "/"), Some("read"));
    }

    #[test]
    fn de_scope_bepaalt_wat_mag() {
        assert!(scope_allows(None, FULL), "een leeg veld is c2s");
        assert!(scope_allows(Some("c2s"), &["write:door"]));
        assert!(scope_allows(Some("read"), &["read"]));
        assert!(!scope_allows(Some("read"), FULL));
        assert!(scope_allows(Some("read write:door"), &["read", "write:door"]));
        assert!(!scope_allows(Some("write:door"), &["read"]));
        assert!(!scope_allows(Some("onzin"), &["read"]));
    }

    #[test]
    fn de_token_hash_is_die_van_node() {
        // createHash('sha256').update(t).digest('base64url') in Node.
        let h = token_hash(Some("  Bearer abcdefghijklmnopqrstuvwxyz ")).unwrap();
        assert_eq!(h, "ccSA35PWri8e-tFEfGbJUl4xYhjPUfyNntgy8trxi3M");
        assert_eq!(token_hash(Some("Bearer kort")), None);
        assert_eq!(token_hash(Some("Basic abcdefghijklmnopqrstuvwxyz")), None);
    }
}
