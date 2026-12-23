//! De menselijke URL's: wat niet onder een route van Rust valt.
//!
//! Voor nu doet dit één ding, de content negotiation van server.js. Een
//! verzoek om ActivityPub (`Accept: application/activity+json`) op de URL van
//! het profiel of van een post gaat naar zijn `/ap/*`-vorm: dezelfde URL geeft
//! een browser HTML en een server JSON, en zo vindt Mastodon een geplakte
//! link. Alles daarbuiten is de 404 van server.js, in de shell
//! (`pages/404`), tot de pagina's zelf er staan.
//!
//! Niet in PAP: daar is geen site per instance, en Node hing deze middleware
//! alleen buiten PAP op.

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};

use super::{not_found_reply, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, render_page};
use crate::row::JsRow;
use crate::{ap, js};

/// De terugvalroute van de app. bodyParser las in Node de body van elk
/// verzoek, voor alle poorten; hier alleen op de paden van een route die hem
/// gebruikt (`premium::reads_body`), ook voor de poorten. Onleesbaar is de
/// 400 van bodyParser.
pub async fn fallback(State(state): State<AppState>, req: axum::extract::Request) -> Response {
    let (parts, body) = req.into_parts();
    // De statische bestanden hingen in server.js voor bijna alles. Zij zien
    // het pad mét slash aan het eind (`/assets/` is niet `/assets`); alleen
    // de voorloopslashes zijn samengevoegd, zoals server.js dat deed.
    let original = parts.extensions.get::<axum::extract::OriginalUri>().map_or_else(|| parts.uri.clone(), |o| o.0.clone());
    let raw_path = original.path();
    let static_path =
        if raw_path.starts_with("//") { format!("/{}", raw_path.trim_start_matches('/')) } else { raw_path.to_owned() };
    let user = parts.extensions.get::<crate::session::Session>().and_then(crate::session::Session::user);
    if let Some(r) = super::static_files::video_file(&state, &parts.method, &parts.headers, &static_path, original.query(), user).await {
        return r;
    }
    if let Some(r) = super::static_files::handle(&state, &parts.method, &parts.headers, &static_path, original.query()).await {
        return r;
    }
    let mut page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if !state.cfg.pap && (super::premium::reads_body(&page) || super::guardian::reads_body(&page)) {
        match super::read_body(&state, &page.method, &page.headers, body).await {
            Ok(b) => page.body = b,
            Err(res) => return res,
        }
    }
    page_reply(&state, page).await
}

/// De pagina's van routes/posts.js, en anders de 404. Express laat een
/// GET-route ook HEAD beantwoorden. In PAP hangt de router er niet.
fn site_page(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let read = req.method == Method::GET || req.method == Method::HEAD;
    if read && state.cfg.pap && req.path == "/" {
        return pap_home(conn, req);
    }
    // De kleine routers van server.js; de taalkeuze hangt ook in PAP.
    if read && let Some(route) = super::listings::route(&req.path) {
        use super::listings::Route;
        let decoded = |raw: &str| js::decode_uri_component(raw).ok_or_else(|| super::bad_param(&state.cfg, raw));
        let reply = match route {
            Route::Lang(raw) => Some(decoded(raw).map(|code| super::listings::lang(conn, req, &code))),
            _ if state.cfg.pap => None,
            Route::Tag(raw) => Some(decoded(raw).map(|t| super::listings::tag(conn, state, req, &t))),
            Route::Type(raw) => Some(decoded(raw).map(|t| super::listings::post_type(conn, state, req, &t))),
            Route::User(raw) => Some(decoded(raw).map(|u| super::listings::user(conn, state, req, &u))),
            Route::Changelog => Some(Ok(super::listings::changelog(conn, state, req))),
        };
        match reply {
            Some(Ok(r)) => return r,
            Some(Err(bad)) => return Ok(bad),
            None => {}
        }
    }
    if read && !state.cfg.pap {
        match super::search::route(&req.path) {
            Some(super::search::Route::Page) => return super::search::page(conn, state, req),
            Some(super::search::Route::Results) => return super::search::results(conn, state, req),
            None => {}
        }
    }
    if read
        && !state.cfg.pap
        && let Some(route) = super::feeds::route(&req.path)
    {
        return super::feeds::reply(conn, &state.cfg, &req.headers, route);
    }
    if read
        && !state.cfg.pap
        && super::circle::is_route(&req.path)
        && let Some(r) = super::circle::page(conn, state, req)?
    {
        return Ok(r);
    }
    if read && !state.cfg.pap {
        // Express matcht een pad zonder op hoofdletters te letten, en met of
        // zonder slash aan het eind.
        let path = req.path.to_ascii_lowercase();
        if req.path == "/" {
            return super::posts::home(conn, state, req);
        }
        if path == "/archive" || path == "/archive/" {
            return super::posts::archive(conn, state, req);
        }
        if let Some(raw) = super::posts::slug_segment(&req.path) {
            // `req.params.slug`, gedecodeerd zoals de router van Express het
            // deed; niet te decoderen is de 400 van de router.
            let Some(slug) = js::decode_uri_component(raw) else { return Ok(super::bad_param(&state.cfg, raw)) };
            if let Some(reply) = super::posts::post_page(conn, state, req, &slug)? {
                return Ok(reply);
            }
        }
        // Het manifest, de favicon en de service worker hingen in server.js
        // achter de posts.
        if let Some(route) = super::site_files::route(&req.path) {
            let site = crate::render::primary_site(conn)?;
            return Ok(super::site_files::reply(site.as_ref(), route));
        }
    }
    not_found(conn, state, req)
}

/// `GET /` in PAP: er is geen site per instance, dus naar het inloggen, het
/// beheer (wie een beheerrol heeft) of het eigen account.
fn pap_home(conn: &Connection, req: &PageRequest) -> rusqlite::Result<Reply> {
    let to = match req.user.as_ref().filter(|u| crate::ap::is_truthy(u)) {
        None => "/auth/login",
        Some(user) => {
            let id = crate::db::bind_js(user.get("id").unwrap_or(&serde_json::Value::Null)).unwrap_or(rusqlite::types::Value::Null);
            let account = conn
                .query_row("SELECT role, readonly, pap_moderator, pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?", [id], crate::render::row_object)
                .optional()?;
            let role = account.map(|a| crate::render::pap_management_role(&a)).unwrap_or(serde_json::Value::Null);
            if crate::ap::is_truthy(&role) { "/admin" } else { "/account" }
        }
    };
    Ok(Reply::redirect(StatusCode::FOUND, to, &req.headers))
}

/// De 404 van server.js: `pages/404` in de shell.
pub fn not_found(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let mut data = serde_json::Map::new();
    data.insert("pageTitle".into(), "404 — niet gevonden".into());
    data.insert("bodyClass".into(), "on-special on-404".into());
    // Gooit renderPage (de database), dan de kale pagina, zoals in server.js.
    render_page(conn, state, req, StatusCode::NOT_FOUND, "pages/404", data).or_else(|e| {
        tracing::error!("404-pagina: {e}");
        Ok(not_found_reply())
    })
}

/// Ook de ActivityPub-poort komt hier als de federatie uit staat: Node sloeg
/// dan de hele router over, en de rest van de app kreeg het verzoek. Een
/// verzoek dat iets wijzigt, gaat eerst langs de poorten van server.js
/// (`guard`); de content negotiation is alleen voor GET.
pub async fn page_reply(state: &AppState, page: PageRequest) -> Response {
    let (method, headers) = (page.method.clone(), page.headers.clone());
    // De og-kaarten hangen in server.js direct voor resolveSite (en de poorten), alleen buiten PAP.
    if !state.cfg.pap
        && let Some(raw) = super::og::raw_slug(&page.path)
    {
        if method == Method::OPTIONS {
            if js::decode_uri_component(raw).is_none() {
                return respond(state, Ok(super::bad_param(&state.cfg, raw)), &method, &headers);
            }
            return Reply::new()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .set(axum::http::header::ALLOW, "GET,HEAD")
                .end()
                .finish(&method, &headers);
        }
        if method == Method::GET || method == Method::HEAD {
            let Some(slug) = js::decode_uri_component(raw) else {
                return respond(state, Ok(super::bad_param(&state.cfg, raw)), &method, &headers);
            };
            let st = state.clone();
            let result = state.db.run(move |conn| super::og::card(conn, &st, &slug)).await;
            return respond(state, result, &method, &headers);
        }
    }
    // De content negotiation hing in server.js direct na resolveSite, voor de
    // poorten: ook een ward-site wijst een server naar zijn actor.
    if !state.cfg.pap && method == Method::GET && ap::ap_wants(&headers) {
        let (path, h) = (page.path.clone(), headers.clone());
        match state.db.run(move |conn| negotiate(conn, &path, &h)).await {
            Ok(Some(redirect)) => return respond(state, Ok(redirect), &method, &headers),
            Ok(None) => {}
            Err(e) => return respond(state, Err(e), &method, &headers),
        }
    }
    if let Some(r) = super::guard::rest_of_app(state, &page).await {
        return r;
    }
    if !state.cfg.pap
        && let Some(r) = super::guardian::handle(state, &page).await
    {
        return r;
    }
    // De routers die server.js voor postsRoutes hing, in PAP niet.
    if !state.cfg.pap
        && let Some(r) = super::premium::handle(state, &page).await
    {
        return r;
    }
    let st = state.clone();
    let result = state.db.run(move |conn| site_page(conn, &st, &page)).await;
    respond(state, result, &method, &headers)
}

/// `getPrimarySite()`: de hoofdsite, of anders de oudste.
fn primary_site(conn: &Connection) -> rusqlite::Result<Option<JsRow>> {
    let flagged = conn.query_row("SELECT * FROM sites WHERE is_primary = 1 LIMIT 1", [], JsRow::from_row).optional()?;
    match flagged {
        Some(site) => Ok(Some(site)),
        None => conn.query_row("SELECT * FROM sites ORDER BY created_at ASC LIMIT 1", [], JsRow::from_row).optional(),
    }
}

/// Het profiel naar de actor, een post naar zijn Note. Een fout bij het
/// zoeken van de post valt terug op de pagina, zoals in Node.
fn negotiate(conn: &Connection, path: &str, headers: &HeaderMap) -> rusqlite::Result<Option<Reply>> {
    let Some(site) = primary_site(conn)? else { return Ok(None) };
    let Some(slug) = site.or("slug") else { return Ok(None) };
    let seg = path.trim_matches('/');
    if seg.is_empty() {
        let to = format!("/ap/users/{}", js::encode_uri_component(&slug));
        return Ok(Some(Reply::redirect(StatusCode::FOUND, &to, headers)));
    }
    if !seg.contains('/') {
        // De gedeelde regel: een direct bericht zonder fan_only-vinkje leidt
        // niet naar zijn note (shaer-5c9y).
        let post = conn
            .query_row(
                &format!(
                    "SELECT id FROM posts WHERE site_id = ? AND slug = ? AND status = 'published' AND {}",
                    crate::access::openbaar_sql("")
                ),
                rusqlite::params![site.value("id"), seg],
                JsRow::from_row,
            )
            .optional();
        if let Ok(Some(post)) = post {
            let id = post.str("id").unwrap_or_else(|| "null".into());
            return Ok(Some(Reply::redirect(StatusCode::FOUND, &format!("/ap/notes/{id}"), headers)));
        }
    }
    Ok(None)
}
