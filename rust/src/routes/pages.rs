//! De menselijke URL's: wat niet onder een route van Rust valt.
//!
//! Voor nu doet dit één ding, de content negotiation van server.js. Een
//! verzoek om ActivityPub (`Accept: application/activity+json`) op de URL van
//! het profiel of van een post gaat naar zijn `/ap/*`-vorm: dezelfde URL geeft
//! een browser HTML en een server JSON, en zo vindt Mastodon een geplakte
//! link. Alles daarbuiten is de 404, tot de pagina's zelf er staan (stap 4).
//!
//! Niet in PAP: daar is geen site per instance, en Node hing deze middleware
//! alleen buiten PAP op.

use axum::extract::{Extension, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};

use super::{not_found_reply, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::row::JsRow;
use crate::session::Session;
use crate::{ap, js};

/// De terugvalroute van de app.
pub async fn fallback(
    State(state): State<AppState>,
    session: Option<Extension<Session>>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    page_reply(&state, method, headers, uri, session.map(|Extension(s)| s)).await
}

/// Ook de ActivityPub-poort komt hier als de federatie uit staat: Node sloeg
/// dan de hele router over, en de rest van de app kreeg het verzoek. Een
/// verzoek dat iets wijzigt, gaat eerst langs de poorten van server.js
/// (`guard`); de content negotiation is alleen voor GET.
pub async fn page_reply(state: &AppState, method: Method, headers: HeaderMap, uri: Uri, session: Option<Session>) -> Response {
    if let Some(r) = super::guard::rest_of_app(&state.cfg, &method, &headers, session.as_ref()) {
        return r.finish(&method, &headers);
    }
    if state.cfg.pap || method != Method::GET || !ap::ap_wants(&headers) {
        return not_found_reply().finish(&method, &headers);
    }
    let path = uri.path().to_owned();
    let h = headers.clone();
    let result = state.db.run(move |conn| negotiate(conn, &path, &h)).await;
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
fn negotiate(conn: &Connection, path: &str, headers: &HeaderMap) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)? else { return Ok(not_found_reply()) };
    let Some(slug) = site.or("slug") else { return Ok(not_found_reply()) };
    let seg = path.trim_matches('/');
    if seg.is_empty() {
        let to = format!("/ap/users/{}", js::encode_uri_component(&slug));
        return Ok(Reply::redirect(StatusCode::FOUND, &to, headers));
    }
    if !seg.contains('/') {
        let post = conn
            .query_row(
                "SELECT id FROM posts WHERE site_id = ? AND slug = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)",
                rusqlite::params![site.value("id"), seg],
                JsRow::from_row,
            )
            .optional();
        if let Ok(Some(post)) = post {
            let id = post.str("id").unwrap_or_else(|| "null".into());
            return Ok(Reply::redirect(StatusCode::FOUND, &format!("/ap/notes/{id}"), headers));
        }
    }
    Ok(not_found_reply())
}
