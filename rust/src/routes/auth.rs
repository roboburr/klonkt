//! Inloggen en uitloggen, uit routes/auth.js en middleware/auth.js.
//!
//! - `POST /auth/login`: gebruikersnaam (of e-mail) en wachtwoord tegen de
//!   bcrypt-hash in `users`; goed, dan de gebruiker in de sessie en door naar
//!   `next` (of `/`). Met de `loginLimiter`: vijf mislukte pogingen per
//!   kwartier per IP. In PAP eerst een nieuwe sessie (tegen fixatie), en een
//!   geschorst account komt er niet in;
//! - `GET` en `POST /auth/logout`: de sessie weg, door naar `/`;
//! - `GET /auth/login`, `/auth/admin`, `/auth/register` en
//!   `/auth/reset-request`: wie al ingelogd is, gaat door; op een verse
//!   installatie zonder gebruikers gaat inloggen naar het eerste account.
//!
//! Een account aanmaken staat in `signup.rs`, het wachtwoord herstellen in
//! `reset.rs`.
//!
//! WAT NOG NIET MEEKOMT: de pagina's zelf (het formulier, en de foutmelding
//! erop). Die komen met de shell in stap 4. Tot dan geeft een GET die een
//! pagina zou tonen de 404, en een mislukte inlog de juiste status met alleen
//! de melding als body.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Extension, RawQuery, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use super::{pages, read_body, respond};
use crate::ap::is_truthy;
use crate::ap::music::{sql_json, sql_truthy};
use crate::app::AppState;
use crate::db::{DbError, bind_js};
use crate::http::rate_limit::RateLimiter;
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::js;
use crate::password::{self, DUMMY_HASH};
use crate::row::JsRow;
use crate::session::Session;

/// `safeNext(raw)`: een pad op deze site om na het inloggen naartoe te gaan, of
/// niets. Geen `//` of `/\` (dan is het een andere site), niet terug naar
/// /auth (dan blijf je inloggen), en niet langer dan 256 tekens; in PAP mag een
/// OAuth-verzoek 2048 lang zijn.
pub fn safe_next(raw: Option<&str>, pap: bool) -> Option<String> {
    let raw = raw.filter(|r| !r.is_empty())?;
    let max = if pap && raw.starts_with("/oauth/authorize?") { 2048 } else { 256 };
    if raw.encode_utf16().count() > max {
        return None;
    }
    let mut chars = raw.chars();
    if chars.next() != Some('/') || matches!(chars.next(), Some('/' | '\\')) {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    if lower == "/auth" || lower.starts_with("/auth/") {
        return None;
    }
    Some(raw.to_owned())
}

/// `req.query[name]` als het één tekst is, zoals qs hem gaf. Herhaald
/// (`?a=1&a=2`) of met haken (`?a[]=1`) wordt het een array of object, en dat
/// is voor de routes hier geen tekst.
pub fn query_string(raw: Option<&str>, name: &str) -> Option<String> {
    let mut found = None;
    let mut count = 0;
    for (k, v) in url::form_urlencoded::parse(raw?.as_bytes()) {
        if k == name {
            count += 1;
            found = Some(v.into_owned());
        } else if k.strip_prefix(name).is_some_and(|rest| rest.starts_with('[') && rest.contains(']')) {
            count += 2;
        }
    }
    (count == 1).then_some(found).flatten()
}

/// `next || '/'`.
pub(crate) fn or_root(next: &str) -> &str {
    if next.is_empty() { "/" } else { next }
}

/// `isSetupMode()`: nog geen enkele gebruiker, dus de eerste installatie.
pub(crate) fn setup_mode(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0)).map(|c| c == 0)
}

/// Wat een GET op een inlogpagina doet: doorsturen, of de pagina (stap 4).
enum Then {
    Redirect(String),
    Page,
}

async fn page_or_redirect(
    state: AppState,
    session: Session,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    decide: impl FnOnce(&Connection) -> rusqlite::Result<Then> + Send + 'static,
) -> Response {
    match state.db.run(decide).await {
        Ok(Then::Redirect(to)) => Reply::redirect(StatusCode::FOUND, &to, &headers).finish(&method, &headers),
        // STAP 4: hier rendert Node het formulier.
        Ok(Then::Page) => pages::page_reply(&state, method, headers, uri, Some(session)).await,
        Err(e) => respond(&state, Err(e), &method, &headers),
    }
}

/// `GET /auth/login`. In PAP kan `?switch=1` een ander account kiezen, ook als
/// er al iemand is ingelogd.
pub async fn login_page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let pap = state.cfg.pap;
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), pap).unwrap_or_default();
    let switch = pap && query_string(query.as_deref(), "switch").as_deref() == Some("1");
    let user = session.user().is_some();
    page_or_redirect(state, session, method, headers, uri, move |conn| {
        if user && !switch {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/register", &next)));
        }
        Ok(Then::Page)
    })
    .await
}

/// `GET /auth/admin`: hetzelfde formulier, voor de beheerder.
pub async fn admin_page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), state.cfg.pap).unwrap_or_default();
    let user = session.user().is_some();
    page_or_redirect(state, session, method, headers, uri, move |conn| {
        if user {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/register", &next)));
        }
        Ok(Then::Page)
    })
    .await
}

/// `GET /auth/register`: alleen zolang er nog geen gebruiker is.
pub async fn register_page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), state.cfg.pap).unwrap_or_default();
    let user = session.user().is_some();
    page_or_redirect(state, session, method, headers, uri, move |conn| {
        if user {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if !setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/login", &next)));
        }
        Ok(Then::Page)
    })
    .await
}

/// `GET /auth/reset-request`.
pub async fn reset_request_page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let user = session.user().is_some();
    page_or_redirect(state, session, method, headers, uri, move |_| {
        Ok(if user { Then::Redirect("/".into()) } else { Then::Page })
    })
    .await
}

/// `'/auth/x' + (next ? '?next=' + encodeURIComponent(next) : '')`.
pub(crate) fn with_next(path: &str, next: &str) -> String {
    if next.is_empty() { path.to_owned() } else { format!("{path}?next={}", js::encode_uri_component(next)) }
}

/// `GET` en `POST /auth/logout`. Een POST gaat eerst langs de poorten: ook een
/// kijker kan zo alleen met een GET uitloggen, zoals in Node.
pub async fn logout(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if let Some(r) = super::guard::rest_of_app(&state.cfg, &method, &headers, Some(&session)) {
        return r.finish(&method, &headers);
    }
    session.destroy();
    Reply::redirect(StatusCode::FOUND, "/", &headers).finish(&method, &headers)
}

// ── POST /auth/login ─────────────────────────────────────────────────

/// Hoe een inlogpoging afloopt.
enum Outcome {
    /// Ingelogd: de gebruiker voor de sessie, en waarheen.
    In(Value, String),
    /// Mislukt, met status en melding (de pagina komt in stap 4).
    Fail(StatusCode, &'static str),
}

fn attempt(conn: &Connection, pap: bool, body: &Map<String, Value>) -> rusqlite::Result<Result<Outcome, String>> {
    let username = body.get("username").cloned().unwrap_or(Value::Null);
    let password = body.get("password").cloned().unwrap_or(Value::Null);
    let next = safe_next(body.get("next").and_then(Value::as_str), pap).unwrap_or_default();
    if !is_truthy(&username) || !is_truthy(&password) {
        return Ok(Ok(Outcome::Fail(StatusCode::BAD_REQUEST, "Gebruikersnaam en wachtwoord vereist")));
    }
    let who = match bind_js(&username) {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let user = conn
        .query_row("SELECT * FROM users WHERE username = ? OR email = ?", [&who, &who], JsRow::from_row)
        .optional()?;
    let hash = user.as_ref().map(|u| u.value("password_hash").clone());
    let usable = hash.as_ref().is_some_and(|h| sql_truthy(h) && !matches!(h, rusqlite::types::Value::Text(t) if t == "!google-oauth"));
    let Value::String(password) = password else {
        return Ok(Err(format!("Error: Illegal arguments: {}, string", js::type_of(&password))));
    };
    let hash = match (usable, hash) {
        (true, Some(rusqlite::types::Value::Text(h))) => h,
        (true, _) => return Ok(Err("Error: Illegal arguments: string, number".into())),
        (false, _) => DUMMY_HASH.clone(),
    };
    let ok = match password::compare(&password, &hash) {
        Ok(ok) => ok,
        Err(e) => return Ok(Err(e)),
    };
    let Some(user) = user.filter(|_| usable && ok) else {
        return Ok(Ok(Outcome::Fail(StatusCode::UNAUTHORIZED, "Ongeldige inloggegevens")));
    };
    if pap && user.truthy("pap_suspended_at") {
        return Ok(Ok(Outcome::Fail(StatusCode::FORBIDDEN, "This account is suspended.")));
    }
    let mut me = Map::new();
    for col in ["id", "username", "email", "role", "avatar_url", "palette", "theme"] {
        me.insert(col.into(), sql_json(user.value(col)));
    }
    me.insert("readonly".into(), Value::Bool(user.truthy("readonly")));
    Ok(Ok(Outcome::In(Value::Object(me), or_root(&next).to_owned())))
}

/// `blockedHandler(view, bodyClass, friendlyMsg)` uit middleware/rate-limit.js:
/// een gewoon verzoek krijgt een 429 met een kale pagina; voor htmx rendert
/// Node het formulier met de melding erop (stap 4), zonder de status te
/// zetten, dus een 200.
pub(crate) fn blocked(headers: &HeaderMap, friendly: &str) -> Reply {
    let message = format!("{friendly} Try again in a few minutes.");
    if headers.get("hx-request").and_then(|v| v.to_str().ok()) == Some("true") {
        // STAP 4: het formulier met de melding.
        return Reply::new().send(message);
    }
    Reply::new().status(StatusCode::TOO_MANY_REQUESTS).content_type("text/html").send(format!(
        "\n      <div style=\"font-family:system-ui;max-width:520px;margin:4rem auto;padding:2rem;text-align:center;\">\n        <h1 style=\"font-size:2rem;margin:0 0 0.5rem;\">Too many attempts</h1>\n        <p>{message}</p>\n        <p><a href=\"/\" style=\"color:#c2410c;\">&larr; Home</a></p>\n      </div>\n    "
    ))
}

/// Een route achter een limiter uit middleware/rate-limit.js: de teller eerst,
/// dan de route, of de 429. Met `skipSuccessfulRequests` telt een antwoord
/// onder de 400 achteraf niet mee.
pub(crate) async fn behind(
    limiter: &RateLimiter,
    key: &str,
    method: &Method,
    headers: &HeaderMap,
    friendly: &str,
    route: impl Future<Output = Response>,
) -> Response {
    let hit = limiter.hit(key);
    let mut res = if hit.limited { blocked(headers, friendly).finish(method, headers) } else { route.await };
    if limiter.skips_successful() && res.status().as_u16() < 400 {
        limiter.decrement(key);
    }
    hit.apply(res.headers_mut());
    res
}

/// `POST /auth/login`.
pub async fn login(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    // De body eerst: in Node las bodyParser hem voor alles, en een fout erin
    // werd meteen de foutpagina.
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = super::guard::rest_of_app(&state.cfg, &method, &headers, Some(&session)) {
        return r.finish(&method, &headers);
    }
    let key = client_key(&state.cfg, &headers, peer);
    let limiter = state.login_limiter.clone();
    behind(&limiter, &key, &method, &headers, "Too many login attempts.", async {
        let pap = state.cfg.pap;
        let result = state.db.run(move |conn| attempt(conn, pap, &body)).await;
        let reply = match result {
            Ok(Ok(Outcome::In(user, to))) => {
                if pap {
                    session.regenerate();
                }
                session.set("user", user);
                Ok(Reply::redirect(StatusCode::FOUND, &to, &headers))
            }
            // STAP 4: Node rendert hier het formulier met de melding.
            Ok(Ok(Outcome::Fail(status, msg))) => Ok(Reply::new().status(status).send(msg)),
            Ok(Err(js)) => Err(DbError::Js(js)),
            Err(e) => Err(e),
        };
        respond(&state, reply, &method, &headers)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alleen_een_pad_op_deze_site() {
        assert_eq!(safe_next(Some("/a?b=1"), false).as_deref(), Some("/a?b=1"));
        for bad in ["", "//kwaad.test", "/\\kwaad.test", "https://kwaad.test", "/auth", "/AUTH/login", "a"] {
            assert_eq!(safe_next(Some(bad), false), None, "{bad}");
        }
        assert_eq!(safe_next(Some("/authors"), false).as_deref(), Some("/authors"));
        let long = format!("/oauth/authorize?{}", "x".repeat(300));
        assert_eq!(safe_next(Some(&long), false), None);
        assert!(safe_next(Some(&long), true).is_some());
    }

    #[test]
    fn een_queryparameter_is_alleen_tekst_als_hij_er_een_keer_staat() {
        assert_eq!(query_string(Some("next=%2Fa"), "next").as_deref(), Some("/a"));
        assert_eq!(query_string(Some("next=a&next=b"), "next"), None);
        assert_eq!(query_string(Some("next[]=a"), "next"), None);
        assert_eq!(query_string(Some("nexty=a"), "next"), None);
        assert_eq!(query_string(None, "next"), None);
    }

    #[test]
    fn de_429_noemt_wat_er_te_vaak_gebeurde() {
        let page = blocked(&HeaderMap::new(), "Too many signup attempts.");
        assert_eq!(page.status_code(), StatusCode::TOO_MANY_REQUESTS);
        let mut hx = HeaderMap::new();
        hx.insert("hx-request", "true".parse().unwrap());
        assert_eq!(blocked(&hx, "Too many signup attempts.").status_code(), StatusCode::OK);
    }
}
