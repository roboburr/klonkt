//! Gedeelde toegangs- en uploadhelpers voor alle `/admin/*`- en `/push/*`-routes.

use axum::body::Body;
use axum::extract::{Multipart, Request};
use axum::http::request::Parts;
use axum::http::{HeaderName, Method, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::guard;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::random;
use crate::render::{PageRequest, can_admin_site, primary_site, row_object};
use crate::session::Session;

pub const ALLOWED_IMAGE_EXT: [&str; 5] = [".jpg", ".jpeg", ".png", ".webp", ".gif"];
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

pub enum Gate {
    Auth,
    God,
    SiteManager,
    SiteManagerBySlug(String),
}

pub fn forbidden_html(text: &str, method: &Method, headers: &axum::http::HeaderMap) -> Response {
    Reply::new().status(StatusCode::FORBIDDEN).send(text).finish(method, headers)
}

/// Voert `rest_of_app` (Origin + kijkerpoort + closing) en de gevraagde
/// auth/rol/site-poort uit vóór elke handler, zonder `&Request` over `.await` te lenen.
pub async fn access(
    state: &AppState,
    session: &Session,
    req: Request,
    gate: Gate,
) -> Result<(PageRequest, Option<Value>, Parts, Body), Response> {
    let (parts, body) = req.into_parts();
    let page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if let Some(r) = guard::rest_of_app(state, &page).await {
        return Err(r);
    }
    if let Some(r) = guard::require_auth(Some(session), &parts.uri, &parts.headers) {
        return Err(r.finish(&parts.method, &parts.headers));
    }
    let user = page.user.clone().unwrap_or(Value::Null);
    let role = user.get("role").and_then(Value::as_str).unwrap_or("").to_owned();
    let is_elevated = role == "god" || role == "kijker";

    if matches!(gate, Gate::God) && !is_elevated {
        return Err(forbidden_html("God role required", &page.method, &page.headers));
    }

    let slug_arg = match &gate {
        Gate::SiteManagerBySlug(s) => Some(s.clone()),
        _ => None,
    };
    let u_c = user.clone();
    let need_by_slug = matches!(gate, Gate::SiteManagerBySlug(_));
    let need_site = matches!(gate, Gate::SiteManager);

    let res = state
        .db
        .run(move |conn: &Connection| -> rusqlite::Result<(Option<Value>, bool)> {
            let site = if let Some(slug) = slug_arg {
                conn.query_row("SELECT id, owner_id FROM sites WHERE slug = ?", [slug], row_object)
                    .optional()?
                    .map(Value::Object)
            } else {
                primary_site(conn)?.map(Value::Object)
            };
            let ok = if is_elevated || (!need_site && !need_by_slug) {
                true
            } else {
                site.as_ref().is_some_and(|s| can_admin_site(conn, Some(&u_c), Some(s)).unwrap_or(false))
            };
            Ok((site, ok))
        })
        .await;

    match res {
        Ok((site, true)) => Ok((page, site, parts, body)),
        Ok((_, false)) => Err(forbidden_html("Geen toegang tot deze site.", &page.method, &page.headers)),
        Err(e) => Err(super::respond(state, Err(e), &page.method, &page.headers)),
    }
}

/// Leest één geüpload afbeeldingsbestand + losse tekstvelden uit een multipart-verzoek,
/// slaat de afbeelding in `dir` op en zet haar om met `to_webp`.
pub async fn read_image_multipart(
    state: &AppState,
    parts: Parts,
    raw_body: Body,
    file_field: &str,
    prefix: &str,
    dir: &std::path::Path,
    bad_ext_msg: &str,
) -> Result<(serde_json::Map<String, Value>, Option<(String, usize, String)>), String> {
    use axum::extract::FromRequest;
    let req = Request::from_parts(parts, raw_body);
    let mut mp = Multipart::from_request(req, state).await.map_err(|e| e.to_string())?;
    let mut fields = serde_json::Map::new();
    let mut picked: Option<(String, String, Vec<u8>)> = None;

    while let Some(mut field) = mp.next_field().await.map_err(|e| e.to_string())? {
        let name = field.name().unwrap_or("").to_owned();
        if name == file_field && field.file_name().is_some() {
            let orig = field.file_name().unwrap_or("").to_owned();
            if orig.is_empty() {
                continue;
            }
            let mime = field.content_type().unwrap_or("application/octet-stream").to_owned();
            let ext = std::path::Path::new(&orig)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_ascii_lowercase()))
                .unwrap_or_default();
            if !ALLOWED_IMAGE_EXT.contains(&ext.as_str()) {
                return Err(bad_ext_msg.to_owned());
            }
            let mut buf = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|e| e.to_string())? {
                if buf.len() + chunk.len() > MAX_IMAGE_BYTES {
                    return Err("File too large".into());
                }
                buf.extend_from_slice(&chunk);
            }
            if !buf.is_empty() {
                picked = Some((ext, mime, buf));
            }
        } else {
            let mut buf = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(|e| e.to_string())? {
                if buf.len() + chunk.len() > 256 * 1024 {
                    return Err("Veld te groot".into());
                }
                buf.extend_from_slice(&chunk);
            }
            fields.insert(name, Value::String(String::from_utf8_lossy(&buf).into_owned()));
        }
    }

    let uploaded = if let Some((ext, mime, bytes)) = picked {
        // Wat er naast het beeld in zit -- de plek waar het gemaakt is -- gaat
        // eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
        // bewaren we het niet; de aanroeper herkent `STRIP_FAILED`.
        let Some(bytes) = crate::media_privacy::strip_image_upload(&ext, &bytes) else {
            return Err(crate::media_privacy::STRIP_FAILED.to_owned());
        };
        let len = bytes.len();
        let dir_c = dir.to_path_buf();
        let raw_name = format!("{prefix}{}{ext}", random::uuid_v4());
        let rn_c = raw_name.clone();
        let stored = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
            std::fs::create_dir_all(&dir_c)?;
            std::fs::write(dir_c.join(&rn_c), &bytes)?;
            Ok(crate::thumbnails::to_webp(&dir_c, &rn_c))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        Some((stored, len, mime))
    } else {
        None
    };

    Ok((fields, uploaded))
}

/// JSON-antwoord met Express-compatibele ETag en 304-ondersteuning.
pub fn json_reply(status: StatusCode, body: Value, method: &Method, headers: &axum::http::HeaderMap) -> Response {
    Reply::new().status(status).json(&body).finish(method, headers)
}

pub fn peer_ip(state: &AppState, page: &PageRequest) -> String {
    crate::stats::current_ip(&state.cfg, &page.headers, page.peer)
}

#[allow(dead_code)]
pub fn _client_key_ref(state: &AppState, page: &PageRequest) -> String {
    client_key(&state.cfg, &page.headers, page.peer)
}

#[allow(dead_code)]
pub fn _hx_header() -> HeaderName {
    HeaderName::from_static("hx-redirect")
}
