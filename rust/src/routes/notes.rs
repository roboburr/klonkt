//! De berichten van routes/activitypub.js:
//!
//! - `GET /ap/notes/:id`: een post als Note, of een van onze verzonden
//!   antwoorden; een browser gaat naar de pagina waar het gesprek staat;
//! - `GET /ap/notes/:id/replies`: de directe antwoorden eronder;
//! - `GET /ap/users/:slug/featured`: de vastgezette posts.
//!
//! WAT NOG NIET MEEKOMT: een ondertekend verzoek (HTTP Signatures). Node
//! haalde dan de sleutel van de vrager op bij diens server en liet een volger
//! een friends-only note lezen, of gaf een geblokkeerde actor een 404. Dat
//! hangt aan het federatiewerk (stap 5). Tot dan behandelt Rust elk verzoek
//! als onondertekend; voor iedereen zonder handtekening, en voor elke
//! handtekening die niet te controleren is, is het antwoord gelijk.

use axum::extract::{Extension, RawQuery, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use super::actor::UserSlug;
use super::respond;
use crate::ap::music::iso_sql;
use crate::ap::note::{NoteEnv, build_note, build_reply_note, note_audience};
use crate::ap::thread::{may_read_sent_note_anonymously, reply_uris, sent_row};
use crate::ap::{self, CONTEXT, Paging, paged_collection};
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::row::JsRow;
use crate::{js, oauth, sites};

/// Het ruwe id-segment uit `/ap/notes/:id[/...]`.
fn raw_id(uri: &Uri) -> &str {
    uri.path().split('/').nth(3).unwrap_or("")
}

/// `{ '@context': AP_CONTEXT, ...note }`.
fn with_context(note: Value) -> Value {
    let mut out = Map::new();
    out.insert("@context".into(), CONTEXT.clone());
    if let Value::Object(m) = note {
        for (k, v) in m {
            out.insert(k, v);
        }
    }
    Value::Object(out)
}

/// `GET /ap/notes/:id`.
pub async fn note(State(state): State<AppState>, method: Method, headers: HeaderMap, uri: Uri) -> Response {
    let raw = raw_id(&uri).to_owned();
    let Some(id) = js::decode_uri_component(&raw) else {
        return super::bad_param(&state.cfg, &raw).finish(&method, &headers);
    };
    let origin = Origin::of(&state.cfg, &headers);
    let (cfg, h) = (state.cfg.clone(), headers.clone());
    let result = state.db.run(move |conn| note_reply(conn, &cfg, &origin.base_url, &id, &h)).await;
    respond(&state, result, &method, &headers)
}

/// In PAP zette de route eerst `Cache-Control: no-store`. Alleen een 404
/// houdt hem: sendAP zet zijn eigen, en in PAP verwijst niets door.
fn note_reply(conn: &Connection, cfg: &Config, base: &str, id: &str, headers: &HeaderMap) -> rusqlite::Result<Reply> {
    let pap = cfg.pap;
    let fresh = || if pap { Reply::new().set(CACHE_CONTROL, "no-store") } else { Reply::new() };
    let not_found = || fresh().status(StatusCode::NOT_FOUND).end();
    if sites::pap_note_suspended(conn, pap, id)? {
        return Ok(not_found());
    }
    let env = NoteEnv { base, pap };
    let post =
        conn.query_row("SELECT * FROM posts WHERE id = ? AND status = 'published'", [id], JsRow::from_row).optional()?;
    let Some(post) = post else { return sent_note(conn, cfg, &env, id, headers, fresh) };
    // Wat niet openbaar is, is voor een vreemde afwezig: dezelfde 404 als een
    // id dat niet bestaat. Wie het mag lezen, bewijst dat met een handtekening.
    if note_audience(&post) != "public" {
        return Ok(not_found());
    }
    let site = conn.query_row("SELECT * FROM sites WHERE id = ?", [post.value("site_id")], JsRow::from_row).optional()?;
    let Some(site) = site else { return Ok(not_found()) };
    if sites::pap_site_suspended(conn, pap, &site.str("slug").unwrap_or_default())? {
        return Ok(not_found());
    }
    let note = build_note(conn, &env, &site, &post)?;
    if !pap && !ap::ap_wants(headers) {
        // Een browser op de AP-URL van een post: naar de pagina van de post.
        let to = note.get("url").filter(|u| ap::is_truthy(u)).map(js::to_js_string).unwrap_or_else(|| format!("{base}/"));
        return Ok(Reply::redirect(StatusCode::FOUND, &to, headers));
    }
    let has_auth = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).is_some_and(|a| !a.is_empty());
    Ok(ap::send_ap(&with_context(note), None, pap, has_auth))
}

/// Geen post: misschien een van onze verzonden antwoorden.
fn sent_note(
    conn: &Connection,
    cfg: &Config,
    env: &NoteEnv<'_>,
    id: &str,
    headers: &HeaderMap,
    fresh: impl Fn() -> Reply,
) -> rusqlite::Result<Reply> {
    let pap = cfg.pap;
    let not_found = || fresh().status(StatusCode::NOT_FOUND).end();
    let Some(row) = sent_row(conn, id)? else { return Ok(not_found()) };
    let slug = row.str("site_slug").unwrap_or_default();
    if sites::pap_site_suspended(conn, pap, &slug)? {
        return Ok(not_found());
    }
    if !may_read_sent_note_anonymously(&row) {
        // Een direct bericht of een friends-only antwoord: de schrijver zelf
        // (met zijn bearertoken) mag, en wie erin geadresseerd staat (stap 5).
        let authorization = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
        let need = oauth::need_for(&Method::GET, "/ap/notes").unwrap_or("read");
        let mine = match oauth::verify_bearer(conn, pap, authorization, &[need]) {
            Ok(b) => b.is_some_and(|b| b.site.str("slug").as_deref() == Some(slug.as_str())),
            Err(_) => return Ok(not_found()),
        };
        if !mine {
            return Ok(not_found());
        }
    }
    // getOutboxNote: dezelfde rij opnieuw, met zijn site.
    let Some(row) = sent_row(conn, id)? else { return Ok(not_found()) };
    if sites::pap_site_suspended(conn, pap, &slug)? {
        return Ok(not_found());
    }
    let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [row.value("site_slug")], JsRow::from_row).optional()?;
    let Some(site) = site else { return Ok(not_found()) };
    let note = build_reply_note(conn, env, &site, &row)?;
    if !pap && !ap::ap_wants(headers) {
        // Een browser op een antwoord: naar waar het op antwoordt.
        let to = match note.get("inReplyTo") {
            Some(Value::String(s)) if HTTP.is_match(s) => s.clone(),
            _ => format!("{}/", env.base),
        };
        return Ok(Reply::redirect(StatusCode::FOUND, &to, headers));
    }
    let has_auth = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).is_some_and(|a| !a.is_empty());
    Ok(ap::send_ap(&with_context(note), None, pap, has_auth))
}

static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());

/// `GET /ap/notes/:id/replies`.
pub async fn replies(State(state): State<AppState>, method: Method, headers: HeaderMap, uri: Uri) -> Response {
    let raw = raw_id(&uri).to_owned();
    let Some(id) = js::decode_uri_component(&raw) else {
        return super::bad_param(&state.cfg, &raw).finish(&method, &headers);
    };
    let origin = Origin::of(&state.cfg, &headers);
    let pap = state.cfg.pap;
    let has_auth = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).is_some_and(|a| !a.is_empty());
    let result = state
        .db
        .run(move |conn| -> rusqlite::Result<Reply> {
            let base = origin.base_url;
            if sites::pap_note_suspended(conn, pap, &id)? {
                return Ok(Reply::new().set(CACHE_CONTROL, "no-store").send_status(StatusCode::NOT_FOUND));
            }
            let items = reply_uris(conn, pap, &base, &id);
            // Het id met het GEDECODEERDE id erin, zoals Node het schreef.
            let body = paged_collection(&format!("{base}/ap/notes/{id}/replies"), items, Paging::default());
            Ok(ap::send_ap(&body, None, pap, has_auth))
        })
        .await;
    respond(&state, result, &method, &headers)
}

/// `GET /ap/users/:slug/featured`: de vastgezette posts, omgekeerd (Mastodon
/// draait de lijst weer om).
pub async fn featured(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    let pap = state.cfg.pap;
    let has_auth = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).is_some_and(|a| !a.is_empty());
    let page = ap::page_number(query.as_deref());
    let result = state
        .db
        .run(move |conn| -> rusqlite::Result<Reply> {
            let base = origin.base_url;
            let Some(site) = sites::public_site_row(conn, pap, &slug)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            };
            // Precies deze kolommen: buildNote beslist op paid, excerpt,
            // fan_only en ap_visibility, en wat hier ontbreekt is undefined.
            let sql = format!(
                "SELECT id, slug, title, content, cover_image_url, cover_video_url, nsfw, content_warning, c2s_attachments, emoji_story_json, published_at, created_at,
            fan_only, ap_visibility, paid, paid_min_cents, excerpt
     FROM posts WHERE site_id = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)
       AND IFNULL(ap_visibility, 'public') IN ('public', 'quiet')
       AND pinned IS NOT NULL AND pinned > 0
     ORDER BY pinned DESC, {} ASC LIMIT 20",
                iso_sql("COALESCE(published_at, created_at)")
            );
            let mut stmt = conn.prepare(&sql)?;
            let posts: Vec<JsRow> = stmt.query_map([site.value("id")], JsRow::from_row)?.collect::<rusqlite::Result<_>>()?;
            let env = NoteEnv { base: &base, pap };
            let items = posts.iter().map(|p| build_note(conn, &env, &site, p)).collect::<rusqlite::Result<Vec<_>>>()?;
            let id = format!("{}/featured", ap::actor_id(&base, &site.str("slug").unwrap_or_default()));
            Ok(ap::send_ap(&paged_collection(&id, items, Paging { page, ..Default::default() }), None, pap, has_auth))
        })
        .await;
    respond(&state, result, &method, &headers)
}
