//! Het wachtwoord vergeten, uit routes/auth.js:
//!
//! - `POST /auth/reset-request`: bestaat het adres, dan krijgt dat account
//!   een resetlink, dertig minuten geldig. In de database staat alleen de
//!   SHA-256 van de token, zodat wie de database leest er niets mee kan. Met
//!   SMTP gaat de link per mail; zonder SMTP staat hij in ontwikkeling in het
//!   log en op de pagina, en in productie nergens (dan is er
//!   `npm run reset-admin`). Het antwoord is altijd hetzelfde, of het adres
//!   nu bestaat of niet. Achter de `registerLimiter`;
//! - `GET /auth/reset/:token`: het formulier, of de melding dat de link op is;
//! - `POST /auth/reset/:token`: het nieuwe wachtwoord, twee keer. Daarna is
//!   de link op, en gaat het naar het inlogformulier.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::auth::{REGISTER_LIMIT, behind, reset_request_data};
use super::{bad_param, guard, read_body, respond};
use crate::ap::is_truthy;
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::http::request::{client_key, host_header, protocol};
use crate::mail::{self, Mail, MailConfig};
use crate::page_data;
use crate::password::hash_sync;
use crate::render::{PageRequest, page_response, render_page};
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
pub async fn request(State(state): State<AppState>, req: Request) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let page = PageRequest::from_parts(&method, &headers, req.uri(), req.extensions());
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = guard::rest_of_app(&state, &page).await {
        return r;
    }
    let key = client_key(&state.cfg, &headers, peer);
    let limiter = state.register_limiter.clone();
    behind(&state, &limiter, &key, page.clone(), REGISTER_LIMIT, &body, async {
        match send_link(&state, &headers, &body).await {
            // Voor elk adres dezelfde pagina, tegen het raden van adressen.
            Ok((dev_url, mailer)) => {
                let data = reset_request_data(true, dev_url, mailer);
                page_response(&state, page, StatusCode::OK, "pages/auth-reset-request", data).await
            }
            Err(e) => respond(&state, Err(e), &method, &headers),
        }
    })
    .await
}

/// De route zelf. BEWUST ANDERS DAN NODE: deze route was async, en een fout
/// erin (een `email` die geen tekst is, de database) liet het verzoek in
/// Express 4 hangen. Hier is het de foutpagina.
/// Geeft de link voor op de pagina (alleen in ontwikkeling zonder SMTP) en of
/// er een mailer is.
async fn send_link(state: &AppState, headers: &HeaderMap, body: &Map<String, Value>) -> Result<(Option<String>, bool), DbError> {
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
            // Niet awaiten (shaer-brtc): anders verraadt de SMTP-responstijd wie
            // een account heeft.
            let mail_cfg = r.mail;
            tokio::spawn(async move {
                let text = format!("Reset je wachtwoord via deze link (30 min geldig):\n\n{url}\n\nNiet aangevraagd? Negeer deze mail.");
                let html = format!(
                    "<p>Reset je wachtwoord via deze link (30 min geldig):</p><p><a href=\"{url}\">{url}</a></p><p>Niet aangevraagd? Negeer deze mail.</p>"
                );
                let mail = Mail { to: &address, subject: "Wachtwoord resetten", text: &text, html: &html };
                if let Err(e) = mail::send(&mail_cfg, mail).await {
                    tracing::error!("[reset-request] mail faalde: {e}");
                }
            });
        } else if state.cfg.is_dev {
            // Zonder SMTP in ontwikkeling: de link in het log en op de pagina.
            println!("[password-reset] {address} -> {url}");
            dev_url = Some(url);
        } else {
            // In productie nooit de token loggen.
            println!("[password-reset] requested for {address} (no SMTP — use 'npm run reset-admin')");
        }
    }
    let smtp = state.cfg.smtp.clone();
    let mailer = state.db.run(move |conn| mail::config(conn, &smtp).map(|c| c.configured())).await?;
    Ok((dev_url, mailer))
}

// ── /auth/reset/:token ───────────────────────────────────────────────

/// `req.params.token`: het segment na /auth/reset/, gedecodeerd zoals de
/// router van Express het deed. Niet te decoderen: de 400 van de router.
fn token_param(state: &AppState, uri: &Uri) -> Result<String, Reply> {
    let raw = uri.path().strip_prefix("/auth/reset/").unwrap_or("");
    js::decode_uri_component(raw).ok_or_else(|| bad_param(&state.cfg, raw))
}

/// Het account bij een geldige token: id en gebruikersnaam.
fn token_owner(conn: &Connection, token: &str) -> rusqlite::Result<Option<(rusqlite::types::Value, Value)>> {
    conn.query_row(
        "SELECT id, username FROM users WHERE reset_token = ? AND datetime(reset_token_expires) > datetime('now')",
        [hash_token(token)],
        |r| Ok((r.get::<_, rusqlite::types::Value>(0)?, crate::ap::music::sql_json(&r.get::<_, rusqlite::types::Value>(1)?))),
    )
    .optional()
}

/// De gegevens van `pages/auth-reset`.
fn reset_data(error: Option<&str>, token: &str, owner: Option<&Value>) -> Map<String, Value> {
    page_data! {
        "pageTitle": "Wachtwoord resetten",
        "bodyClass": "on-special",
        "error": error,
        "token": owner.map(|_| token.to_owned()),
        "username": owner.cloned().unwrap_or(Value::Null),
    }
}

/// `GET /auth/reset/:token`.
pub async fn page(State(state): State<AppState>, page: PageRequest, uri: Uri) -> Response {
    let token = match token_param(&state, &uri) {
        Ok(t) => t,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    super::auth::page_or_redirect(state, page, move |conn| {
        let owner = token_owner(conn, &token)?.map(|(_, name)| name);
        let error = owner.is_none().then_some(INVALID);
        Ok(super::auth::Then::Page("pages/auth-reset", reset_data(error, &token, owner.as_ref())))
    })
    .await
}

/// `POST /auth/reset/:token`: achter `resetLimiter` (`shaer-brtc`), en na
/// succes gaan alle sessies en tokens van de gebruiker eruit (`shaer-az0y`).
pub async fn apply(State(state): State<AppState>, req: Request) -> Response {
    let (method, headers, uri) = (req.method().clone(), req.headers().clone(), req.uri().clone());
    let page = PageRequest::from_parts(&method, &headers, &uri, req.extensions());
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = guard::rest_of_app(&state, &page).await {
        return r;
    }
    let key = client_key(&state.cfg, &headers, peer);
    let hit = state.reset_limiter.hit(&key);
    let mut res = if hit.limited {
        let status = if page.header("hx-request").as_deref() == Some("true") {
            StatusCode::OK
        } else {
            StatusCode::TOO_MANY_REQUESTS
        };
        let data = page_data! {
            "pageTitle": "Wachtwoord resetten",
            "bodyClass": "on-special",
            "error": "Te veel pogingen. Probeer het over een paar minuten opnieuw.",
            "token": Value::Null,
            "username": Value::Null,
        };
        page_response(&state, page, status, "pages/auth-reset", data).await
    } else {
        let token = match token_param(&state, &uri) {
            Ok(t) => t,
            Err(r) => {
                let mut res = r.finish(&method, &headers);
                hit.apply(res.headers_mut());
                return res;
            }
        };
        let st = state.clone();
        let result = state
            .db
            .run(move |conn| match new_password(conn, &token, &body)? {
                Ok(Ok(())) => {
                    let to = format!("/auth/admin?success={}", js::encode_uri_component("Wachtwoord gereset — log nu in."));
                    Ok(Ok(Reply::redirect(StatusCode::FOUND, &to, &page.headers)))
                }
                // `renderError(msg)`: het formulier met de melding.
                Ok(Err((msg, owner))) => {
                    let data = reset_data(Some(msg), &token, owner.as_ref());
                    Ok(Ok(render_page(conn, &st, &page, StatusCode::OK, "pages/auth-reset", data)?))
                }
                Err(js) => Ok(Err(js)),
            })
            .await;
        let reply = match result {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(js)) => Err(DbError::Js(js)),
            Err(e) => Err(e),
        };
        respond(&state, reply, &method, &headers)
    };
    hit.apply(res.headers_mut());
    res
}

/// Een melding voor het formulier, met de gebruikersnaam als de token nog geldt.
type Refused = (&'static str, Option<Value>);

/// Het nieuwe wachtwoord zetten: `Ok(Ok(()))`, de melding voor het
/// formulier, of de fout die Node gooide.
fn new_password(conn: &Connection, token: &str, body: &Map<String, Value>) -> rusqlite::Result<Result<Result<(), Refused>, String>> {
    let Some((id, name)) = token_owner(conn, token)? else { return Ok(Ok(Err((INVALID, None)))) };
    let (password, confirm) = (body.get("new_password"), body.get("confirm"));
    if !password.is_some_and(is_truthy) || password.is_some_and(|p| js::length_below(p, 8.0)) {
        return Ok(Ok(Err(("Wachtwoord moet minstens 8 tekens zijn", Some(name)))));
    }
    if !js::strict_equals(password, confirm) {
        return Ok(Ok(Err(("Wachtwoorden komen niet overeen", Some(name)))));
    }
    let hash = match hash_sync(password.expect("gecontroleerd")) {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE users SET password_hash = ?, reset_token = NULL, reset_token_expires = NULL,
           updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        rusqlite::params![hash, id],
    )?;
    // Alle websessies, OAuth-tokens en -codes eruit (`AccountSessions.endSessionsOf`, shaer-az0y).
    tx.execute("DELETE FROM sessions WHERE json_valid(data) AND json_extract(data, '$.user.id') = ?", rusqlite::params![id])?;
    tx.execute("DELETE FROM oauth_tokens WHERE user_id = ?", rusqlite::params![id])?;
    tx.execute("DELETE FROM oauth_codes WHERE user_id = ?", rusqlite::params![id])?;
    tx.commit()?;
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
