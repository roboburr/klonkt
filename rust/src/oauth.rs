//! OAuth-bearertokens voor C2S, uit services/OAuthService.js: tokens opzoeken
//! en de scope nalopen. Het uitgeven van tokens (de /oauth-routes) komt met de
//! sessies.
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
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::http::reply::Reply;
use crate::js;
use crate::row::JsRow;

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
            || (wants_write && !can_federate(pap, &user))
        {
            return Ok(None);
        }
    }
    Ok(Some(Bearer { user, site, scope, client_id: token.str("client_id") }))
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
