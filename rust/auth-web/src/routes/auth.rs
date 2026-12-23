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
//! De formulieren zelf rendert `render.rs` in de shell.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Extension, RawQuery, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use super::{read_body, respond};
use crate::ap::is_truthy;
use crate::ap::music::{sql_json, sql_truthy};
use crate::app::AppState;
use crate::db::{DbError, bind_js};
use crate::http::rate_limit::RateLimiter;
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::js;
use crate::page_data;
use crate::password::{self, DUMMY_HASH};
use crate::render::{PageRequest, render_page};
use crate::row::JsRow;
use crate::session::Session;
use crate::sites::enrollment_enabled;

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

/// Wat een GET op een inlogpagina doet: doorsturen, of een pagina met deze
/// gegevens.
pub(crate) enum Then {
    Redirect(String),
    Page(&'static str, Map<String, Value>),
}

/// Beslissen en renderen in één databasetaak.
pub(crate) async fn page_or_redirect(
    state: AppState,
    page: PageRequest,
    decide: impl FnOnce(&Connection) -> rusqlite::Result<Then> + Send + 'static,
) -> Response {
    let (method, headers, st) = (page.method.clone(), page.headers.clone(), state.clone());
    let result = state
        .db
        .run(move |conn| match decide(conn)? {
            Then::Redirect(to) => Ok(Reply::redirect(StatusCode::FOUND, &to, &page.headers)),
            Then::Page(view, data) => render_page(conn, &st, &page, StatusCode::OK, view, data),
        })
        .await;
    respond(&state, result, &method, &headers)
}

/// `getPapCommunity()` uit services/PapCommunity.js: wat de gemeenschap over
/// zichzelf zegt, voor het inlogformulier in PAP.
pub(crate) fn pap_community(conn: &Connection) -> rusqlite::Result<Value> {
    let stored: Option<Option<String>> = conn
        .query_row("SELECT value FROM app_settings WHERE key = 'pap_community'", [], |r| r.get(0))
        .optional()?;
    // `JSON.parse(getSetting('pap_community', '{}'))`; mislukt dat, dan niets.
    let parsed = match stored {
        None => Some(Value::Object(Map::new())),
        Some(None) => Some(Value::Null),
        Some(Some(s)) => serde_json::from_str::<Value>(&s).ok(),
    };
    let field = |k: &str, def: &str| match parsed.as_ref().and_then(|p| p.as_object()).and_then(|o| o.get(k)) {
        Some(v) => v.clone(),
        None => Value::from(def),
    };
    let graphic = parsed.as_ref().and_then(|p| p.get("graphic")).and_then(Value::as_str).filter(|g| image_name(g)).unwrap_or("");
    let url = if graphic.is_empty() { String::new() } else { format!("/media/community/{graphic}") };
    let mut out = Map::new();
    out.insert("graphic".into(), Value::from(graphic));
    out.insert("graphicUrl".into(), Value::from(url));
    out.insert("graphicAlt".into(), field("graphicAlt", ""));
    out.insert("description".into(), field("description", ""));
    out.insert("rules".into(), field("rules", ""));
    Ok(Value::Object(out))
}

/// `/^[a-f0-9-]{36}\.(?:jpg|png|webp)$/`.
fn image_name(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    stem.len() == 36 && stem.bytes().all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9' | b'-')) && ["jpg", "png", "webp"].contains(&ext)
}

/// `showPasswordLogin(req, res, data)`: het inlogformulier.
pub(crate) fn password_login(conn: &Connection, pap: bool, data: Map<String, Value>) -> rusqlite::Result<Map<String, Value>> {
    let mut out = page_data! {
        "bodyClass": "on-special on-auth",
        "adminLogin": true,
        "username": "",
        "community": if pap { pap_community(conn)? } else { Value::Null },
    };
    out.extend(data);
    Ok(out)
}

/// `req.query[k] || null`.
fn query_or_null(page: &PageRequest, k: &str) -> Value {
    page.query.get(k).filter(|v| is_truthy(v)).cloned().unwrap_or(Value::Null)
}

/// `GET /auth/login`. In PAP kan `?switch=1` een ander account kiezen, ook als
/// er al iemand is ingelogd.
pub async fn login_page(State(state): State<AppState>, page: PageRequest, RawQuery(query): RawQuery) -> Response {
    let cfg = state.cfg.clone();
    let pap = cfg.pap;
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), pap).unwrap_or_default();
    let switch = pap && query_string(query.as_deref(), "switch").as_deref() == Some("1");
    let user = page.user.is_some();
    let (error, success) = (query_or_null(&page, "error"), query_or_null(&page, "success"));
    page_or_redirect(state, page, move |conn| {
        if user && !switch {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/register", &next)));
        }
        let signup = enrollment_enabled(conn, pap, cfg.pap_enrollment)? && !super::signup::has_expected_oauth_actor(&next, pap);
        let data = page_data! { "pageTitle": "Inloggen", "signup": signup, "error": error, "success": success, "next": next };
        Ok(Then::Page("pages/auth-login", password_login(conn, pap, data)?))
    })
    .await
}

/// `GET /auth/admin`: hetzelfde formulier, voor de beheerder.
pub async fn admin_page(State(state): State<AppState>, page: PageRequest, RawQuery(query): RawQuery) -> Response {
    let pap = state.cfg.pap;
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), pap).unwrap_or_default();
    let user = page.user.is_some();
    let (error, success) = (query_or_null(&page, "error"), query_or_null(&page, "success"));
    page_or_redirect(state, page, move |conn| {
        if user {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/register", &next)));
        }
        let data = page_data! { "pageTitle": "Beheerder inloggen", "error": error, "success": success, "next": next };
        Ok(Then::Page("pages/auth-login", password_login(conn, pap, data)?))
    })
    .await
}

/// De gegevens van het formulier voor het eerste account. `setup_code` is de
/// instelcode als hij klopte (`setup_code::form_code`): dan gaat hij als
/// verborgen veld mee, anders vraagt de pagina erom.
pub(crate) fn register_data(lang: &str, error: Value, body: Option<&Map<String, Value>>, next: &str, setup_code: &str) -> Map<String, Value> {
    let field = |k: &str| body.and_then(|b| b.get(k)).filter(|v| is_truthy(v)).cloned().unwrap_or_else(|| Value::from(""));
    page_data! {
        "pageJs": "auth-register",
        "pageTitle": crate::i18n::t(lang, "setup.title", &[]),
        "bodyClass": "on-special",
        "error": error,
        "username": field("username"),
        "email": field("email"),
        "siteName": field("siteName"),
        "next": next,
        "setupCode": setup_code,
    }
}

/// `GET /auth/register`: alleen zolang er nog geen gebruiker is.
pub async fn register_page(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    page: PageRequest,
    RawQuery(query): RawQuery,
) -> Response {
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), state.cfg.pap).unwrap_or_default();
    let code = query_string(query.as_deref(), "code").map(Value::String);
    let user = page.user.is_some();
    let lang = crate::i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &page.headers);
    let cfg = state.cfg.clone();
    page_or_redirect(state, page, move |conn| {
        if user {
            return Ok(Then::Redirect(or_root(&next).to_owned()));
        }
        if !setup_mode(conn)? {
            return Ok(Then::Redirect(with_next("/auth/login", &next)));
        }
        let code = crate::setup_code::form_code(conn, &cfg, code.as_ref())?;
        Ok(Then::Page("pages/auth-register", register_data(lang, Value::Null, None, &next, &code)))
    })
    .await
}

/// De gegevens van `pages/auth-reset-request`.
pub(crate) fn reset_request_data(sent: bool, dev_reset_url: Option<String>, mailer: bool) -> Map<String, Value> {
    page_data! {
        "pageTitle": "Wachtwoord resetten",
        "bodyClass": "on-special",
        "error": Value::Null,
        "sent": sent,
        "devResetUrl": dev_reset_url,
        "mailer": mailer,
    }
}

/// `GET /auth/reset-request`.
pub async fn reset_request_page(State(state): State<AppState>, page: PageRequest) -> Response {
    let user = page.user.is_some();
    let smtp = state.cfg.smtp.clone();
    page_or_redirect(state, page, move |conn| {
        if user {
            return Ok(Then::Redirect("/".into()));
        }
        let mailer = crate::mail::config(conn, &smtp)?.configured();
        Ok(Then::Page("pages/auth-reset-request", reset_request_data(false, None, mailer)))
    })
    .await
}

/// `'/auth/x' + (next ? '?next=' + encodeURIComponent(next) : '')`.
pub(crate) fn with_next(path: &str, next: &str) -> String {
    if next.is_empty() { path.to_owned() } else { format!("{path}?next={}", js::encode_uri_component(next)) }
}

/// `GET` en `POST /auth/logout`. Een POST gaat eerst langs de poorten: ook een
/// kijker kan zo alleen met een GET uitloggen, zoals in Node.
pub async fn logout(State(state): State<AppState>, Extension(session): Extension<Session>, page: PageRequest) -> Response {
    if let Some(r) = super::guard::rest_of_app(&state, &page).await {
        return r;
    }
    session.destroy();
    Reply::redirect(StatusCode::FOUND, "/", &page.headers).finish(&page.method, &page.headers)
}

// ── POST /auth/login ─────────────────────────────────────────────────

/// Hoe een inlogpoging afloopt.
enum Outcome {
    /// Ingelogd: de gebruiker voor de sessie, en waarheen.
    In(Value, String),
    /// Mislukt, met status en melding (de pagina komt in stap 4).
    Fail(StatusCode, String),
}

fn attempt(conn: &Connection, pap: bool, lang: &str, body: &Map<String, Value>) -> rusqlite::Result<Result<Outcome, String>> {
    let username = body.get("username").cloned().unwrap_or(Value::Null);
    let password = body.get("password").cloned().unwrap_or(Value::Null);
    let next = safe_next(body.get("next").and_then(Value::as_str), pap).unwrap_or_default();
    if !is_truthy(&username) || !is_truthy(&password) {
        return Ok(Ok(Outcome::Fail(StatusCode::BAD_REQUEST, "Gebruikersnaam en wachtwoord vereist".into())));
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
    let missing_user = user.is_none();
    let Some(user) = user.filter(|_| usable && ok) else {
        if missing_user
            && let rusqlite::types::Value::Text(name) = &who
            && crate::sites::pap_departed(conn, pap, name)?
        {
            return Ok(Ok(Outcome::Fail(StatusCode::GONE, crate::i18n::t(lang, "del.login_gone", &[]))));
        }
        return Ok(Ok(Outcome::Fail(StatusCode::UNAUTHORIZED, "Ongeldige inloggegevens".into())));
    };
    if pap && user.truthy("pap_suspended_at") {
        return Ok(Ok(Outcome::Fail(StatusCode::FORBIDDEN, "This account is suspended.".into())));
    }
    let mut me = Map::new();
    for col in ["id", "username", "email", "role", "avatar_url", "palette", "theme"] {
        me.insert(col.into(), sql_json(user.value(col)));
    }
    me.insert("readonly".into(), Value::Bool(user.truthy("readonly")));
    Ok(Ok(Outcome::In(Value::Object(me), or_root(&next).to_owned())))
}

/// Het `blockedHandler(view, bodyClass, friendlyMsg)` van een limiter.
#[derive(Clone, Copy)]
pub(crate) struct Limited {
    view: &'static str,
    body_class: &'static str,
    friendly: &'static str,
}

/// `loginLimiter`.
pub(crate) const LOGIN_LIMIT: Limited =
    Limited { view: "pages/auth-login", body_class: "on-special", friendly: "Too many login attempts." };
/// `registerLimiter`, ook voor aanmelden en een resetlink: dan dus ook het
/// registratieformulier, zoals in Node.
pub(crate) const REGISTER_LIMIT: Limited =
    Limited { view: "pages/auth-register", body_class: "on-special", friendly: "Too many signup attempts." };

/// De 429 van een limiter, uit middleware/rate-limit.js: een gewoon verzoek
/// krijgt een kale pagina; voor htmx rendert Node het formulier met de melding
/// erop, zonder de status te zetten, dus een 200.
pub(crate) fn blocked_plain(friendly: &str) -> Reply {
    let message = format!("{friendly} Try again in a few minutes.");
    Reply::new().status(StatusCode::TOO_MANY_REQUESTS).content_type("text/html").send(format!(
        "\n      <div style=\"font-family:system-ui;max-width:520px;margin:4rem auto;padding:2rem;text-align:center;\">\n        <h1 style=\"font-size:2rem;margin:0 0 0.5rem;\">Too many attempts</h1>\n        <p>{message}</p>\n        <p><a href=\"/\" style=\"color:#c2410c;\">&larr; Home</a></p>\n      </div>\n    "
    ))
}

async fn blocked(state: &AppState, page: PageRequest, limited: Limited, body: &Map<String, Value>) -> Response {
    if page.header("hx-request").as_deref() != Some("true") {
        return blocked_plain(limited.friendly).finish(&page.method, &page.headers);
    }
    let field = |k: &str| body.get(k).filter(|v| is_truthy(v)).cloned().unwrap_or_else(|| Value::from(""));
    let data = page_data! {
        "pageTitle": "Too many attempts",
        "bodyClass": limited.body_class,
        "error": format!("{} Try again in a few minutes.", limited.friendly),
        "username": field("username"),
        "email": field("email"),
    };
    crate::render::page_response(state, page, StatusCode::OK, limited.view, data).await
}

/// Een route achter een limiter uit middleware/rate-limit.js: de teller eerst,
/// dan de route, of de 429. Met `skipSuccessfulRequests` telt een antwoord
/// onder de 400 achteraf niet mee. `body` is de body die bodyParser al las.
pub(crate) async fn behind(
    state: &AppState,
    limiter: &RateLimiter,
    key: &str,
    page: PageRequest,
    limited: Limited,
    body: &Map<String, Value>,
    route: impl Future<Output = Response>,
) -> Response {
    let hit = limiter.hit(key);
    let mut res = if hit.limited { blocked(state, page, limited, body).await } else { route.await };
    if limiter.skips_successful() && res.status().as_u16() < 400 {
        limiter.decrement(key);
    }
    hit.apply(res.headers_mut());
    res
}

/// `POST /auth/login`.
pub async fn login(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let page = PageRequest::from_parts(&method, &headers, req.uri(), req.extensions());
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    // De body eerst: in Node las bodyParser hem voor alles, en een fout erin
    // werd meteen de foutpagina.
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = super::guard::rest_of_app(&state, &page).await {
        return r;
    }
    let key = client_key(&state.cfg, &headers, peer);
    let limiter = state.login_limiter.clone();
    let seen = body.clone();
    let lang = crate::i18n::resolve_lang(page.session.as_ref(), &state.cfg.default_lang, &page.headers).to_owned();
    behind(&state, &limiter, &key, page.clone(), LOGIN_LIMIT, &seen, async {
        let (cfg, st) = (state.cfg.clone(), state.clone());
        let result = state
            .db
            .run(move |conn| {
                let outcome = attempt(conn, cfg.pap, &lang, &body)?;
                let Ok(Outcome::Fail(status, error)) = outcome else { return Ok(outcome.map(Ok)) };
                // `renderErr(error, status)`: het formulier met de melding.
                let next = safe_next(body.get("next").and_then(Value::as_str), cfg.pap).unwrap_or_default();
                let signup = enrollment_enabled(conn, cfg.pap, cfg.pap_enrollment)?
                    && !super::signup::has_expected_oauth_actor(&next, cfg.pap);
                let username = body.get("username").filter(|v| is_truthy(v)).cloned().unwrap_or_else(|| Value::from(""));
                let data = page_data! { "pageTitle": "Beheerder inloggen", "signup": signup, "error": error, "username": username, "next": next };
                let data = password_login(conn, cfg.pap, data)?;
                Ok(Ok(Err(render_page(conn, &st, &page, status, "pages/auth-login", data)?)))
            })
            .await;
        let pap = state.cfg.pap;
        let reply = match result {
            Ok(Ok(Ok(Outcome::In(user, to)))) => {
                if pap {
                    session.regenerate();
                }
                session.set("user", user);
                Ok(Reply::redirect(StatusCode::FOUND, &to, &headers))
            }
            Ok(Ok(Ok(Outcome::Fail(..)))) => unreachable!("hierboven al gerenderd"),
            Ok(Ok(Err(page))) => Ok(page),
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
        let page = blocked_plain("Too many signup attempts.");
        assert_eq!(page.status_code(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[test]
    fn een_gemeenschapsafbeelding_heeft_een_uuid_als_naam() {
        assert!(image_name("0123abcd-0123-4567-89ab-0123456789ab.webp"));
        assert!(!image_name("0123abcd-0123-4567-89ab-0123456789ab.gif"));
        assert!(!image_name("../etc/passwd.png"));
    }
}
