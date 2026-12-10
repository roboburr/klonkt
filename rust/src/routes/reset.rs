//! Het wachtwoord vergeten, uit routes/auth.js:
//!
//! - `POST /auth/reset-request`: bestaat het adres, dan krijgt dat account
//!   een resetlink, dertig minuten geldig. In de database staat alleen de
//!   SHA-256 van de token, zodat wie de database leest er niets mee kan. Met
//!   SMTP gaat de link per mail; zonder SMTP staat hij in ontwikkeling in het
//!   log en op de pagina, en in productie nergens (dan is er
//!   `npm run reset-admin`). Het antwoord is altijd hetzelfde, of het adres
//!   nu bestaat of niet. Achter de `registerLimiter`;
//! - `GET /auth/reset/:token`: het formulier (stap 4);
//! - `POST /auth/reset/:token`: het nieuwe wachtwoord, twee keer. Daarna is
//!   de link op, en gaat het naar het inlogformulier.
//!
//! WAT NOG NIET MEEKOMT: de pagina's (stap 4). Tot dan de status van Node met
//! alleen de melding (en in ontwikkeling de link) als body.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Extension, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::auth::behind;
use super::{bad_param, guard, pages, read_body, respond};
use crate::ap::is_truthy;
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::http::request::{client_key, host_header, protocol};
use crate::mail::{self, Mail, MailConfig};
use crate::password::hash_sync;
use crate::session::Session;
use crate::{js, random};

/// Hoe lang een resetlink geldt.
const VALID_MS: i64 = 30 * 60 * 1000;

const INVALID: &str = "Deze reset-link is ongeldig of verlopen.";

/// `hashToken(raw)`.
pub fn hash_token(raw: &str) -> String {
    Sha256::digest(raw.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// `publicBaseUrl(req)`: PUBLIC_BASE_URL (zonder één slash aan het eind), of
/// in ontwikkeling protocol en Host. Niet X-Forwarded-Host: dat zou een
/// aanvaller een link naar zijn eigen site in de mail laten zetten.
fn public_base_url(state: &AppState, headers: &HeaderMap) -> String {
    match state.cfg.public_base_url.as_deref() {
        Some(b) if b.strip_suffix('/').unwrap_or(b) != "" => b.strip_suffix('/').unwrap_or(b).to_owned(),
        _ => format!("{}://{}", protocol(&state.cfg, headers), host_header(headers)),
    }
}

// ── POST /auth/reset-request ─────────────────────────────────────────

/// Wie een link krijgt: het adres, de token, en hoe de mail moet.
struct Requested {
    email: Option<String>,
    token: String,
    mail: MailConfig,
}

/// De database: het account zoeken en de token zetten.
fn issue(conn: &Connection, email: &str, smtp: &crate::config::SmtpEnv) -> rusqlite::Result<Option<Requested>> {
    if email.is_empty() {
        return Ok(None);
    }
    let user = conn
        .query_row("SELECT id, email FROM users WHERE LOWER(email) = ?", [email], |r| {
            Ok((r.get::<_, rusqlite::types::Value>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .optional()?;
    let Some((id, address)) = user else { return Ok(None) };
    let token = random::hex::<32>();
    let expires = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_millis(VALID_MS))
        .ok()
        .and_then(js::iso)
        .unwrap_or_default();
    conn.execute(
        "UPDATE users SET reset_token = ?, reset_token_expires = ? WHERE id = ?",
        rusqlite::params![hash_token(&token), expires, id],
    )?;
    Ok(Some(Requested { email: address, token, mail: mail::config(conn, smtp)? }))
}

/// `POST /auth/reset-request`.
pub async fn request(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = guard::rest_of_app(&state.cfg, &method, &headers, Some(&session)) {
        return r.finish(&method, &headers);
    }
    let key = client_key(&state.cfg, &headers, peer);
    let limiter = state.register_limiter.clone();
    behind(&limiter, &key, &method, &headers, "Too many signup attempts.", async {
        let reply = send_link(&state, &headers, &body).await;
        respond(&state, reply, &method, &headers)
    })
    .await
}

/// De route zelf. BEWUST ANDERS DAN NODE: deze route was async, en een fout
/// erin (een `email` die geen tekst is, de database) liet het verzoek in
/// Express 4 hangen. Hier is het de foutpagina.
async fn send_link(state: &AppState, headers: &HeaderMap, body: &Map<String, Value>) -> Result<Reply, DbError> {
    let email = match body.get("email").filter(|v| is_truthy(v)) {
        None => String::new(),
        Some(Value::String(s)) => js::trim(s).to_lowercase(),
        Some(_) => return Err(DbError::Js("TypeError: (req.body.email || \"\").trim is not a function".into())),
    };
    let smtp = state.cfg.smtp.clone();
    let requested = state.db.run(move |conn| issue(conn, &email, &smtp)).await?;
    let mut dev_url = None;
    if let Some(r) = requested {
        let url = format!("{}/auth/reset/{}", public_base_url(state, headers), r.token);
        let address = r.email.unwrap_or_default();
        if r.mail.configured() {
            let mail = Mail {
                to: &address,
                subject: "Wachtwoord resetten",
                text: &format!("Reset je wachtwoord via deze link (30 min geldig):\n\n{url}\n\nNiet aangevraagd? Negeer deze mail."),
                html: &format!(
                    "<p>Reset je wachtwoord via deze link (30 min geldig):</p><p><a href=\"{url}\">{url}</a></p><p>Niet aangevraagd? Negeer deze mail.</p>"
                ),
            };
            if let Err(e) = mail::send(&r.mail, mail).await {
                tracing::error!("[reset-request] mail faalde: {e}");
            }
        } else if state.cfg.is_dev {
            // Zonder SMTP in ontwikkeling: de link in het log en op de pagina.
            println!("[password-reset] {address} -> {url}");
            dev_url = Some(url);
        } else {
            // In productie nooit de token loggen.
            println!("[password-reset] requested for {address} (no SMTP — use 'npm run reset-admin')");
        }
    }
    // STAP 4: Node rendert pages/auth-reset-request, voor elk adres hetzelfde.
    let mut page = String::from("<p>Bestaat dit adres, dan is er een resetlink onderweg.</p>");
    if let Some(url) = dev_url {
        let url = js::escape_html(&url);
        page.push_str(&format!("<p><a href=\"{url}\">{url}</a></p>"));
    }
    Ok(Reply::new().send(page))
}

// ── /auth/reset/:token ───────────────────────────────────────────────

/// `req.params.token`: het segment na /auth/reset/, gedecodeerd zoals de
/// router van Express het deed. Niet te decoderen: de 400 van de router.
fn token_param(state: &AppState, uri: &Uri) -> Result<String, Reply> {
    let raw = uri.path().strip_prefix("/auth/reset/").unwrap_or("");
    js::decode_uri_component(raw).ok_or_else(|| bad_param(&state.cfg, raw))
}

/// `GET /auth/reset/:token`.
pub async fn page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Err(r) = token_param(&state, &uri) {
        return r.finish(&method, &headers);
    }
    // STAP 4: hier rendert Node het formulier (of de melding dat de link op is).
    pages::page_reply(&state, method, headers, uri, Some(session)).await
}

/// `POST /auth/reset/:token`. Zonder limiter, zoals in Node: de token zelf is
/// het geheim, 256 bits.
pub async fn apply(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (method, headers, uri) = (req.method().clone(), req.headers().clone(), req.uri().clone());
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = guard::rest_of_app(&state.cfg, &method, &headers, Some(&session)) {
        return r.finish(&method, &headers);
    }
    let token = match token_param(&state, &uri) {
        Ok(t) => t,
        Err(r) => return r.finish(&method, &headers),
    };
    let result = state.db.run(move |conn| new_password(conn, &token, &body)).await;
    let reply = match result {
        Ok(Ok(Ok(()))) => {
            let to = format!("/auth/admin?success={}", js::encode_uri_component("Wachtwoord gereset — log nu in."));
            Ok(Reply::redirect(StatusCode::FOUND, &to, &headers))
        }
        // STAP 4: Node rendert hier het formulier met de melding.
        Ok(Ok(Err(msg))) => Ok(Reply::new().send(msg)),
        Ok(Err(js)) => Err(DbError::Js(js)),
        Err(e) => Err(e),
    };
    respond(&state, reply, &method, &headers)
}

/// Het nieuwe wachtwoord zetten: `Ok(Ok(()))`, de melding voor het
/// formulier, of de fout die Node gooide.
fn new_password(conn: &Connection, token: &str, body: &Map<String, Value>) -> rusqlite::Result<Result<Result<(), &'static str>, String>> {
    let id = conn
        .query_row(
            "SELECT id, username FROM users WHERE reset_token = ? AND datetime(reset_token_expires) > datetime('now')",
            [hash_token(token)],
            |r| r.get::<_, rusqlite::types::Value>(0),
        )
        .optional()?;
    let Some(id) = id else { return Ok(Ok(Err(INVALID))) };
    let (password, confirm) = (body.get("new_password"), body.get("confirm"));
    if !password.is_some_and(is_truthy) || password.is_some_and(|p| js::length_below(p, 8.0)) {
        return Ok(Ok(Err("Wachtwoord moet minstens 8 tekens zijn")));
    }
    if !js::strict_equals(password, confirm) {
        return Ok(Ok(Err("Wachtwoorden komen niet overeen")));
    }
    let hash = match hash_sync(password.expect("gecontroleerd")) {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    conn.execute(
        "UPDATE users SET password_hash = ?, reset_token = NULL, reset_token_expires = NULL,
           updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        rusqlite::params![hash, id],
    )?;
    Ok(Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_token_staat_als_sha256_in_hex_in_de_database() {
        // Uit Node: crypto.createHash('sha256').update('abc').digest('hex').
        assert_eq!(hash_token("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
