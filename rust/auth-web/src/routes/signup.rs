//! Een account aanmaken, uit routes/auth.js en services/PapAccounts.js:
//!
//! - `POST /auth/register`: het eerste account op een verse installatie, de
//!   beheerder (`god`), met een eigen site in de taal van de bezoeker (die
//!   ook de standaardtaal wordt). Zodra er een gebruiker is, gaat het naar
//!   het inlogformulier: er is geen openbare registratie;
//! - `GET` en `POST /auth/enroll`: in PAP meldt iemand zich aan. Het account
//!   wacht op goedkeuring (`pap_status = 'pending'`), krijgt meteen een site
//!   met dezelfde naam, en de aanmelding staat in het logboek. Wie inlogt voor
//!   een OAuth-app die een bepaald account verwacht, gaat naar het
//!   inlogformulier.
//!
//! Beide achter de `registerLimiter`: vijf pogingen per uur per IP. Een fout
//! is het formulier met de melding erop.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Extension, RawQuery, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Map, Value, json};

use super::auth::{REGISTER_LIMIT, behind, or_root, query_string, register_data, safe_next, setup_mode};
use super::{guard, read_body, respond};
use crate::ap::is_truthy;
use crate::app::AppState;
use crate::db::{DbError, bind_js};
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::page_data;
use crate::password::hash_sync;
use crate::render::{PageRequest, page_response};
use crate::session::Session;
use crate::sites::enrollment_enabled;
use crate::{i18n, js, random, settings};

/// Hoe een poging afloopt.
enum Signup {
    /// Naar elders (status, adres).
    Redirect(StatusCode, String),
    /// Ingelogd: de gebruiker voor de sessie, en waarheen.
    In(Value, String),
    /// Het formulier met een foutmelding, met de status die Node gaf.
    Error(StatusCode, &'static str),
}

/// Wat een POST hier van het verzoek meekrijgt.
struct Post {
    state: AppState,
    session: Session,
    page: PageRequest,
    body: Map<String, Value>,
}

/// Body, poorten en limiter: wat elke POST hier eerst doet.
async fn post(state: AppState, session: Session, req: Request, route: impl FnOnce(Post) -> futures_route::Route) -> Response {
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
    let seen = body.clone();
    let route = route(Post { state: state.clone(), session, page: page.clone(), body });
    behind(&state, &limiter, &key, page, REGISTER_LIMIT, &seen, route).await
}

/// Een uitkomst naar het antwoord. `error_page` geeft bij een melding het
/// formulier en zijn gegevens.
async fn finish(
    post: Post,
    result: Result<Result<Signup, String>, DbError>,
    regenerate: bool,
    error_page: impl FnOnce(&Post, &'static str) -> (&'static str, Map<String, Value>),
) -> Response {
    let (state, session) = (&post.state, &post.session);
    let (method, headers) = (&post.page.method, &post.page.headers);
    let reply = match result {
        Ok(Ok(Signup::Redirect(status, to))) => Ok(Reply::redirect(status, &to, headers)),
        Ok(Ok(Signup::In(user, to))) => {
            if regenerate {
                session.regenerate();
            }
            session.set("user", user);
            let status = if regenerate { StatusCode::SEE_OTHER } else { StatusCode::FOUND };
            Ok(Reply::redirect(status, &to, headers))
        }
        Ok(Ok(Signup::Error(status, msg))) => {
            let (view, data) = error_page(&post, msg);
            return page_response(state, post.page.clone(), status, view, data).await;
        }
        Ok(Err(js)) => Err(DbError::Js(js)),
        Err(e) => Err(e),
    };
    respond(state, reply, method, headers)
}

/// Waar de futures van de routes hun vorm vandaan halen.
mod futures_route {
    pub type Route = std::pin::Pin<Box<dyn Future<Output = axum::response::Response> + Send>>;
}

// ── POST /auth/register ──────────────────────────────────────────────

/// `POST /auth/register`.
pub async fn register(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    post(state, session, req, |post| {
        Box::pin(async move {
            let pap = post.state.cfg.pap;
            let lang = i18n::resolve_lang(Some(&post.session), &post.state.cfg.default_lang, &post.page.headers);
            let body = post.body.clone();
            let cfg = post.state.cfg.clone();
            let result = post.state.db.run(move |conn| first_account(conn, &cfg, pap, &body, lang)).await;
            let (result, code) = match result {
                Ok((r, code)) => (Ok(r), code),
                Err(e) => (Err(e), String::new()),
            };
            finish(post, result, false, |post, error| {
                let next = safe_next(post.body.get("next").and_then(Value::as_str), pap).unwrap_or_default();
                ("pages/auth-register", register_data(lang, Value::from(error), Some(&post.body), &next, &code))
            })
            .await
        })
    })
    .await
}

/// De gegevens van `pages/pap-enroll`.
fn enroll_data(next: &str, error: Option<&str>) -> Map<String, Value> {
    page_data! { "pageTitle": "Create account", "bodyClass": "on-special on-auth", "next": next, "error": error }
}

/// `/^[a-z0-9_-]{3,32}$/i` zonder de vlag `u`: alleen ASCII, ook met `i`.
fn valid_setup_name(name: &str) -> bool {
    (3..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// De route zelf, met de instelcode die de pagina bij een fout weer meegeeft.
fn first_account(
    conn: &Connection,
    cfg: &crate::config::Config,
    pap: bool,
    body: &Map<String, Value>,
    lang: &'static str,
) -> rusqlite::Result<(Result<Signup, String>, String)> {
    // Dicht zodra er een gebruiker is: geen tweede beheerder via deze route.
    if !setup_mode(conn)? {
        return Ok((Ok(Signup::Redirect(StatusCode::FOUND, "/auth/login".into())), String::new()));
    }
    // Voor al het andere: zonder de code van de server komt niemand verder
    // (shaer-jrnb).
    let code = body.get("setupCode");
    if !crate::setup_code::check_setup_code(conn, cfg, code)? {
        return Ok((Ok(Signup::Error(StatusCode::FORBIDDEN, i18n::t_static(lang, "setup.code_wrong"))), String::new()));
    }
    let code = code.and_then(Value::as_str).unwrap_or_default().to_owned();
    let result = account_after_code(conn, cfg, pap, body, lang)?;
    Ok((result, code))
}

/// Na de code. Zoals in Node zonder transactie: gooit het aanmaken van de
/// site, dan staat de gebruiker er al.
fn account_after_code(
    conn: &Connection,
    cfg: &crate::config::Config,
    pap: bool,
    body: &Map<String, Value>,
    lang: &'static str,
) -> rusqlite::Result<Result<Signup, String>> {
    let field = |k: &str| body.get(k).cloned().unwrap_or(Value::Null);
    let (username, email, password, site_name) = (field("username"), field("email"), field("password"), field("siteName"));
    let next = safe_next(body.get("next").and_then(Value::as_str), pap).unwrap_or_default();
    if !is_truthy(&username) || !is_truthy(&email) || !is_truthy(&password) {
        return Ok(Ok(Signup::Error(StatusCode::OK, "Alle velden zijn verplicht")));
    }
    if !valid_setup_name(&js::to_js_string(&username)) {
        return Ok(Ok(Signup::Error(StatusCode::OK, "Gebruikersnaam: 3-32 tekens, letters/cijfers/_/- alleen")));
    }
    if js::length_below(&password, 8.0) {
        return Ok(Ok(Signup::Error(StatusCode::OK, "Wachtwoord moet minstens 8 tekens zijn")));
    }
    let user_id = random::uuid_v4();
    let hash = match hash_sync(&password) {
        Ok(h) => h,
        Err(e) => return Ok(Err(e)),
    };
    let (who, mail) = match (bind_js(&username), bind_js(&email)) {
        (Ok(u), Ok(m)) => (u, m),
        (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
    };
    conn.execute(
        "INSERT INTO users (id, username, email, password_hash, role, theme, palette)
         VALUES (?, ?, ?, ?, 'god', 'dark', 'sage')",
        rusqlite::params![user_id, who, mail, hash],
    )?;
    crate::setup_code::clear_setup_code(cfg);

    // De eigen site, met de naam en de taal uit de wizard.
    let has_site = conn.query_row("SELECT 1 FROM sites LIMIT 1", [], |_| Ok(())).optional()?.is_some();
    if !has_site {
        let site_id = random::uuid_v4();
        let title = if !is_truthy(&site_name) {
            String::new()
        } else if let Value::String(s) = &site_name {
            js::slice_utf16(js::trim(s), 80).to_owned()
        } else {
            return Ok(Err("TypeError: (siteName || \"\").trim is not a function".into()));
        };
        let title = if title.is_empty() { format!("{}'s Site", js::to_js_string(&username)) } else { title };
        let Value::String(name) = &username else {
            return Ok(Err("TypeError: username.toLowerCase is not a function".into()));
        };
        conn.execute(
            "INSERT INTO sites (id, slug, title, description, owner_id, palette, accent, language)
             VALUES (?, ?, ?, ?, ?, 'klonkt', '#e8b04b', ?)",
            rusqlite::params![site_id, name.to_lowercase(), title, "", user_id, lang],
        )?;
        conn.execute("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')", [&site_id, &user_id])?;
        // Niet fataal in Node.
        if let Err(e) = settings::set(conn, "default_lang", lang) {
            tracing::warn!("default_lang: {e}");
        }
    }

    let user = json!({ "id": user_id, "username": username, "email": email, "role": "god", "palette": "klonkt", "theme": "dark" });
    Ok(Ok(Signup::In(user, or_root(&next).to_owned())))
}

// ── /auth/enroll (PAP) ───────────────────────────────────────────────

/// `hasExpectedOAuthActor(next)`: een OAuth-verzoek dat een bepaald account
/// verwacht. Wie zich dan aanmeldt, maakt een ander account dan de app wil.
pub fn has_expected_oauth_actor(next: &str, pap: bool) -> bool {
    pap && next
        .strip_prefix("/oauth/authorize?")
        .is_some_and(|q| url::form_urlencoded::parse(q.as_bytes()).any(|(k, _)| k == "expected_actor"))
}

/// Naar het inlogformulier, om van account te wisselen.
fn switch_account(next: &str) -> String {
    format!("/auth/login?switch=1&next={}", js::encode_uri_component(next))
}

/// `GET /auth/enroll`.
pub async fn enroll_page(State(state): State<AppState>, page: PageRequest, RawQuery(query): RawQuery) -> Response {
    let (method, headers) = (page.method.clone(), page.headers.clone());
    let cfg = state.cfg.clone();
    let enabled = state.db.run(move |conn| enrollment_enabled(conn, cfg.pap, cfg.pap_enrollment)).await;
    match enabled {
        Ok(true) => {}
        Ok(false) => return Reply::new().send_status(StatusCode::NOT_FOUND).finish(&method, &headers),
        Err(e) => return respond(&state, Err(e), &method, &headers),
    }
    let next = safe_next(query_string(query.as_deref(), "next").as_deref(), state.cfg.pap).unwrap_or_else(|| "/account".into());
    if has_expected_oauth_actor(&next, state.cfg.pap) {
        return Reply::redirect(StatusCode::FOUND, &switch_account(&next), &headers).finish(&method, &headers);
    }
    page_response(&state, page, StatusCode::OK, "pages/pap-enroll", enroll_data(&next, None)).await
}

/// `POST /auth/enroll`.
pub async fn enroll(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    post(state, session, req, |post| {
        Box::pin(async move {
            let cfg = post.state.cfg.clone();
            let pap = cfg.pap;
            let body = post.body.clone();
            let result = post
                .state
                .db
                .run(move |conn| {
                    if !enrollment_enabled(conn, cfg.pap, cfg.pap_enrollment)? {
                        return Ok(Ok(None));
                    }
                    let next = safe_next(body.get("next").and_then(Value::as_str), cfg.pap).unwrap_or_else(|| "/account".into());
                    if has_expected_oauth_actor(&next, cfg.pap) {
                        return Ok(Ok(Some(Signup::Redirect(StatusCode::SEE_OTHER, switch_account(&next)))));
                    }
                    Ok(Ok(Some(match create_pending_account(conn, &body, None)? {
                        Ok(user) => Signup::In(user, next),
                        Err((status, msg)) => Signup::Error(status, msg),
                    })))
                })
                .await;
            match result {
                Ok(Ok(None)) => Reply::new().send_status(StatusCode::NOT_FOUND).finish(&post.page.method, &post.page.headers),
                other => {
                    let result = other.map(|r| r.map(|s| s.expect("een uitkomst")));
                    finish(post, result, true, |post, error| {
                        let next = safe_next(post.body.get("next").and_then(Value::as_str), pap).unwrap_or_else(|| "/account".into());
                        ("pages/pap-enroll", enroll_data(&next, Some(error)))
                    })
                    .await
                }
            }
        })
    })
    .await
}

/// `/^[a-z0-9_-]{3,30}$/`, na `toLowerCase()`.
fn valid_pap_name(name: &str) -> bool {
    (3..=30).contains(&name.len()) && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// `/^[^\s@]+@[^\s@]+\.[^\s@]+$/` met de witruimte van JavaScript.
fn valid_email(email: &str) -> bool {
    let part = |s: &str| !s.is_empty() && !s.contains(|c: char| c == '@' || js::is_js_whitespace(c));
    let Some((local, domain)) = email.split_once('@') else { return false };
    // Het domein: iets, een punt, iets; de regex mag elke punt kiezen.
    part(local) && domain.char_indices().any(|(i, c)| c == '.' && part(&domain[..i]) && part(&domain[i + 1..]))
}

/// `createPendingAccount(fields, createdBy)`: de gebruiker voor de sessie, of
/// status en melding.
pub fn create_pending_account(
    conn: &Connection,
    fields: &Map<String, Value>,
    created_by: Option<&str>,
) -> rusqlite::Result<Result<Value, (StatusCode, &'static str)>> {
    let text = |k: &str| match fields.get(k).filter(|v| is_truthy(v)) {
        Some(v) => js::trim(&js::to_js_string(v)).to_lowercase(),
        None => String::new(),
    };
    let (username, email) = (text("username"), text("email"));
    let password = fields.get("password");
    let ok = valid_pap_name(&username)
        && js::utf16_len(&email) <= 254
        && valid_email(&email)
        && matches!(password, Some(Value::String(p)) if js::utf16_len(p) >= 8 && p.len() <= 72);
    if !ok {
        return Ok(Err((StatusCode::BAD_REQUEST, "Enter a valid username, email address, and password.")));
    }
    let hash = hash_sync(password.expect("gecontroleerd")).expect("tekst gecontroleerd");
    match create_account(conn, &username, &email, &hash, created_by) {
        Ok(r) => Ok(r),
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => {
            Ok(Err((StatusCode::CONFLICT, "That username or email is already in use.")))
        }
        Err(e) => Err(e),
    }
}

/// Account, site en logregel in één transactie (`db.transaction(...).immediate`).
fn create_account(
    conn: &Connection,
    username: &str,
    email: &str,
    hash: &str,
    created_by: Option<&str>,
) -> rusqlite::Result<Result<Value, (StatusCode, &'static str)>> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let taken = tx
        .query_row("SELECT 1 FROM users WHERE lower(username) = ? OR lower(email) = ?", [username, email], |_| Ok(()))
        .optional()?
        .is_some()
        || tx
            .query_row("SELECT 1 FROM pap_departed WHERE lower(slug) = ?", [username], |_| Ok(()))
            .optional()?
            .is_some();
    if taken {
        tx.commit()?;
        return Ok(Err((StatusCode::CONFLICT, "That username or email is already in use.")));
    }
    let (id, site_id) = (random::uuid_v4(), random::uuid_v4());
    tx.execute(
        "INSERT INTO users (id, username, email, password_hash, pap_status) VALUES (?, ?, ?, ?, 'pending')",
        [&id, username, email, hash],
    )?;
    tx.execute(
        "INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?, ?, ?, ?, 0)",
        [&site_id, username, username, &id],
    )?;
    tx.execute("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')", [&site_id, &id])?;
    let actor = created_by.unwrap_or(&id).to_owned();
    let action = if created_by.is_some() { "account.created" } else { "account.enrolled" };
    record_pap_audit(&tx, &actor, action, &id, username)?;
    tx.commit()?;
    Ok(Ok(json!({ "id": id, "username": username, "email": email, "role": "member" })))
}

/// `recordPapAudit(actorId, action, targetId, targetName)` uit services/PapAudit.js.
pub fn record_pap_audit(conn: &Connection, actor_id: &str, action: &str, target_id: &str, target_name: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO pap_audit_events (actor_id, actor_name, action, target_id, target_name, report_id, moderation_action_id)
         VALUES (?, (SELECT username FROM users WHERE id = ?), ?, ?, ?, NULL, NULL)",
        [actor_id, actor_id, action, target_id, target_name],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namen_zoals_de_regex_van_node() {
        assert!(valid_setup_name("Beheer_1-x"));
        assert!(!valid_setup_name("ab"));
        assert!(!valid_setup_name("ſtijn"), "zonder de vlag u matcht /i geen lange s");
        assert!(!valid_setup_name("\u{212a}lonkt"), "en geen kelvinteken");
        assert!(valid_pap_name("nieuw"));
        assert!(!valid_pap_name("Nieuw"));
        assert!(!valid_pap_name(&"x".repeat(31)));
    }

    #[test]
    fn een_adres_zoals_de_regex_van_node() {
        assert!(valid_email("a@b.c"));
        assert!(valid_email("a@b.c.d"));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a@.c"));
        assert!(!valid_email("a@b."));
        assert!(!valid_email("a b@c.d"));
        assert!(!valid_email("a@b@c.d"));
        assert!(!valid_email("a@b.\u{a0}c"), "witruimte zoals JavaScript hem kent");
        assert!(valid_email("a@b.\u{85}c"), "NEL is in JavaScript geen witruimte");
    }

    #[test]
    fn alleen_een_oauth_verzoek_met_een_verwacht_account() {
        assert!(has_expected_oauth_actor("/oauth/authorize?client_id=x&expected_actor=y", true));
        assert!(!has_expected_oauth_actor("/oauth/authorize?client_id=x&expected_actor=y", false));
        assert!(!has_expected_oauth_actor("/oauth/authorize?client_id=x", true));
        assert!(!has_expected_oauth_actor("/account?expected_actor=y", true));
    }
}
