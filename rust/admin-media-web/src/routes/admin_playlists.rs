//! Beheer Playlists (`src/routes/admin-playlists.js`): `/admin/playlists/*`.

use std::fs;
use std::path::Path;

use axum::extract::{Extension, FromRequest, Multipart, Path as AxumPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::{bad_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::playlists;
use crate::random;
use crate::render::{render_page, row_object};
use crate::session::Session;
use crate::{js, page_data};

const MAX_COVER_BYTES: usize = 5 * 1024 * 1024;
const COVER_MIMES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// `GET /admin/playlists`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let list = playlists::list(conn, &site_id)?;
            let data = page_data! {
                "pageJs": "admin-playlists playlist-editor",
                "pageTitleKey": "admin.t_playlists",
                "playlists": list,
                "bodyClass": "on-admin",
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-playlists", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `GET /admin/playlists/api/list`.
pub async fn api_list(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            Ok((StatusCode::OK, json!({ "ok": true, "playlists": playlists::list(conn, &site_id)? })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /admin/playlists/api/tracks`.
pub async fn api_tracks(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            let mut stmt = conn.prepare(
                "SELECT t.id, t.title, t.artist, t.duration, t.cover_url,
                        t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
                 FROM audio_tracks t
                 LEFT JOIN media m ON m.id = t.media_id
                 WHERE t.site_id = ?
                 ORDER BY t.created_at DESC",
            )?;
            let tracks: Vec<Value> = stmt
                .query_map([site_id], row_object)?
                .filter_map(Result::ok)
                .map(|t| {
                    let title = t.get("title").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "Untitled".into());
                    let playable = t.get("filename").is_some_and(crate::ap::is_truthy)
                        || t.get("link_spotify").is_some_and(crate::ap::is_truthy)
                        || t.get("link_youtube").is_some_and(crate::ap::is_truthy)
                        || t.get("link_soundcloud").is_some_and(crate::ap::is_truthy);
                    json!({
                        "id": t.get("id").cloned().unwrap_or(Value::Null),
                        "title": title,
                        "artist": t.get("artist").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default(),
                        "duration": t.get("duration").filter(|v| v.is_number() && crate::ap::is_truthy(v)).cloned().unwrap_or_else(|| json!(0)),
                        "cover": t.get("cover_url").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default(),
                        "playable": playable,
                    })
                })
                .collect();
            Ok((StatusCode::OK, json!({ "ok": true, "tracks": tracks })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /admin/playlists/api/{id}`.
pub async fn api_get(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            let Some(mut pl) = playlists::get(conn, &site_id, &id, None)? else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Playlist niet gevonden" })));
            };
            let pid = pl.get("id").map(js::to_js_string).unwrap_or_default();
            let mut stmt = conn.prepare("SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC")?;
            let track_ids: Vec<Value> = stmt.query_map([pid], |r| r.get::<_, String>(0))?.filter_map(Result::ok).map(Value::String).collect();
            if let Some(obj) = pl.as_object_mut() {
                obj.insert("track_ids".into(), Value::Array(track_ids));
            }
            Ok((StatusCode::OK, json!({ "ok": true, "playlist": pl })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/playlists/api`.
pub async fn api_create(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let val = Value::Object(body);
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            let Some(id) = playlists::create(conn, &site_id, &val)? else {
                return Ok((StatusCode::BAD_REQUEST, json!({ "error": "Aanmaken mislukt (titel verplicht)" })));
            };
            Ok((StatusCode::OK, json!({ "ok": true, "id": id })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/playlists/api/{id}`.
pub async fn api_update(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let val = Value::Object(body);
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            if !playlists::update(conn, &site_id, &id, &val)? {
                return Ok((StatusCode::BAD_REQUEST, json!({ "error": "Bijwerken mislukt" })));
            }
            Ok((StatusCode::OK, json!({ "ok": true })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/playlists/api/{id}/delete`.
pub async fn api_delete(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            if !playlists::delete(conn, &site_id, &id)? {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Playlist niet gevonden" })));
            }
            Ok((StatusCode::OK, json!({ "ok": true })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/playlists/api/{id}/cover`.
pub async fn api_cover(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site, parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "Site required" }), &method, &hdrs);
    };

    let sid_c = site_id.clone();
    let id_c = id.clone();
    let existing = match state
        .db
        .run(move |conn| {
            conn.query_row("SELECT id, cover_url FROM playlists WHERE id = ? AND site_id = ?", params![id_c, sid_c], row_object)
                .optional()
        })
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return json_reply(StatusCode::NOT_FOUND, json!({ "error": "Playlist niet gevonden" }), &method, &hdrs),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    let req = Request::from_parts(parts, raw_body);
    let mut mp = match Multipart::from_request(req, &state).await {
        Ok(m) => m,
        Err(e) => return json_reply(StatusCode::BAD_REQUEST, json!({ "error": e.to_string() }), &method, &hdrs),
    };

    let mut picked: Option<(String, Vec<u8>)> = None;
    while let Ok(Some(mut field)) = mp.next_field().await {
        if field.name() != Some("cover") || field.file_name().is_none() {
            continue;
        }
        let mime = field.content_type().unwrap_or("").to_ascii_lowercase();
        if !COVER_MIMES.contains(&mime.as_str()) {
            return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "Alleen JPEG/PNG/WebP/GIF toegestaan" }), &method, &hdrs);
        }
        let orig = field.file_name().unwrap_or("").to_owned();
        let ext = Path::new(&orig)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_else(|| ".jpg".into());
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > MAX_COVER_BYTES {
                return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "File too large" }), &method, &hdrs);
            }
            buf.extend_from_slice(&chunk);
        }
        if !buf.is_empty() {
            picked = Some((ext, buf));
            break;
        }
    }

    let Some((ext, bytes)) = picked else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "Geen bestand" }), &method, &hdrs);
    };
    // Wat er naast het beeld in zit -- de plek waar het gemaakt is -- gaat
    // eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    let Some(bytes) = crate::media_privacy::strip_image_upload(&ext, &bytes) else {
        return json_reply(StatusCode::UNPROCESSABLE_ENTITY, json!({ "error": crate::media_privacy::STRIP_FAILED }), &method, &hdrs);
    };

    let cover_dir = state.cfg.cover_path.clone();
    let filename = format!("{}{ext}", random::uuid_v4());
    let file_path = cover_dir.join(&filename);
    if let Err(e) = fs::create_dir_all(&cover_dir).and_then(|()| fs::write(&file_path, &bytes)) {
        return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs);
    }

    let new_url = format!("/media/audio-covers/{filename}");
    let url_c = new_url.clone();
    let id_c2 = id.clone();
    let sid_c2 = site_id.clone();
    match state
        .db
        .run(move |conn| {
            conn.execute("UPDATE playlists SET cover_url = ? WHERE id = ? AND site_id = ?", params![url_c, id_c2, sid_c2])
        })
        .await
    {
        Ok(_) => {
            if let Some(old) = existing.get("cover_url").and_then(Value::as_str)
                && let Some(old_name) = old.strip_prefix("/media/audio-covers/")
                && !old_name.contains('/')
                && !old_name.contains("..")
            {
                let _ = fs::remove_file(cover_dir.join(old_name));
            }
            json_reply(StatusCode::OK, json!({ "ok": true, "url": new_url, "cover_url": new_url }), &method, &hdrs)
        }
        Err(e) => {
            let _ = fs::remove_file(&file_path);
            json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs)
        }
    }
}
