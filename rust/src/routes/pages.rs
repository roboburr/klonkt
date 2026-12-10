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

/// De terugvalroute van de app.
pub async fn fallback(State(state): State<AppState>, page: PageRequest) -> Response {
    page_reply(&state, page).await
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
    if let Some(r) = super::guard::rest_of_app(state, &page).await {
        return r;
    }
    let (method, headers) = (page.method.clone(), page.headers.clone());
    let negotiates = !state.cfg.pap && method == Method::GET && ap::ap_wants(&headers);
    let (st, h) = (state.clone(), headers.clone());
    let result = state
        .db
        .run(move |conn| match negotiates.then(|| negotiate(conn, &page.path, &h)).transpose()? {
            Some(Some(redirect)) => Ok(redirect),
            _ => not_found(conn, &st, &page),
        })
        .await;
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
        let post = conn
            .query_row(
                "SELECT id FROM posts WHERE site_id = ? AND slug = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)",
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
