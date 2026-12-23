//! Een video uploaden in de webeditor, in stukken (`routes/video-upload.js`,
//! shaer-3y5a.1).
//!
//! - `POST   /posts/video-upload`       `{ name, size }` -> 201 met id en offset
//! - `PATCH  /posts/video-upload/:id`   `Upload-Offset` + de volgende bytes
//! - `GET    /posts/video-upload/:id`   hoe ver is hij: uploaden, omzetten, klaar
//! - `DELETE /posts/video-upload/:id`   toch maar niet
//!
//! In stukken, want een proxy laat vaak maar tientallen MB per verzoek door, en
//! na een haperende verbinding gaat hij verder waar hij was. De maat van het
//! bestand op schijf is de waarheid, niet wat iemand denkt verstuurd te hebben.

use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;

use axum::body::Body;
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use rusqlite::params;
use serde_json::{Map, Value, json};

use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, primary_site};
use crate::session::Session;
use crate::video_converter::{can_convert, work_queue};
use crate::video_store::{get_video, poster_url, remove_video, room_for, upload_path, video_url};
use crate::{js, sites};

const CHUNK: u64 = 8 * 1024 * 1024;
const MAX_CHUNK: u64 = 16 * 1024 * 1024;

fn reply(status: StatusCode, body: &Value, method: &Method, headers: &HeaderMap) -> Response {
    Reply::new().status(status).cache_control("no-store").json(body).finish(method, headers)
}

fn size_on_disk(state: &AppState, id: &str) -> u64 {
    std::fs::metadata(upload_path(&state.cfg, id)).map_or(0, |m| m.len())
}

/// `state(row)`: wat de editor over een upload weet.
fn upload_state(state: &AppState, row: &Map<String, Value>) -> Value {
    let id = row.get("id").map(js::to_js_string).unwrap_or_default();
    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
    let size = row.get("upload_size").cloned().unwrap_or(Value::Null);
    let offset = if status == "uploading" { json!(size_on_disk(state, &id)) } else { size.clone() };
    let progress = if status == "converting" { state.video_queue.progress(&id).map_or(Value::Null, js::json_number) } else { Value::Null };
    json!({
        "id": id, "status": status, "size": size, "chunk": CHUNK,
        "offset": offset, "progress": progress, "url": video_url(&id), "poster": poster_url(&id),
    })
}

/// `Number(v)` voor een waarde uit de body.
fn number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Object(_)) => f64::NAN,
        Some(v) => js::to_number(&js::to_js_string(v)),
    }
}

/// `router.use(...)`: geen cache, ingelogd, en mag posts maken op deze site.
async fn gate(state: &AppState, session: &Session, req: Request) -> Result<(PageRequest, Map<String, Value>, Body), Response> {
    let (parts, body) = req.into_parts();
    let page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if let Some(r) = klonkt_core::routes::guard::rest_of_app(state, &page).await {
        return Err(r);
    }
    let Some(user) = session.user() else {
        return Err(reply(StatusCode::UNAUTHORIZED, &json!({ "error": "login" }), &page.method, &page.headers));
    };
    let site = state
        .db
        .run(move |conn| {
            let site = primary_site(conn)?;
            let ok = sites::can_create_post(conn, Some(&user), site.clone().map(Value::Object).as_ref())?;
            Ok(site.filter(|_| ok))
        })
        .await;
    match site {
        Ok(Some(site)) => Ok((page, site, body)),
        Ok(None) => Err(reply(StatusCode::FORBIDDEN, &json!({ "error": "forbidden" }), &page.method, &page.headers)),
        Err(e) => Err(super::respond(state, Err(e), &page.method, &page.headers)),
    }
}

/// `router.param('id')`: een upload van deze site.
async fn video_of(state: &AppState, site: &Map<String, Value>, id: &str) -> Result<Option<Map<String, Value>>, crate::db::DbError> {
    let id = id.to_owned();
    let site_id = site.get("id").cloned();
    state
        .db
        .run(move |conn| Ok(get_video(conn, &id)?.filter(|row| js::strict_equals(row.get("site_id"), site_id.as_ref()))))
        .await
}

/// `POST /posts/video-upload`.
pub async fn begin(State(state): State<AppState>, axum::extract::Extension(session): axum::extract::Extension<Session>, req: Request) -> Response {
    let (page, site, raw) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (method, headers) = (&page.method, &page.headers);
    let body = match super::read_body(&state, method, headers, raw).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let size = number(body.get("size"));
    if !(size.is_finite() && size.fract() == 0.0 && size.abs() <= 9_007_199_254_740_991.0) || size < 1.0 {
        return reply(StatusCode::BAD_REQUEST, &json!({ "error": "bad_size" }), method, headers);
    }
    if !can_convert() {
        return reply(StatusCode::SERVICE_UNAVAILABLE, &json!({ "error": "no_converter" }), method, headers);
    }
    let name = body.get("name").filter(|v| crate::ap::is_truthy(v)).map(js::to_js_string).unwrap_or_default();
    let name = js::slice_utf16(&name, 200).to_owned();
    let user_id = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let site_id = site.get("id").map(js::to_js_string).unwrap_or_default();
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let cfg = &st.cfg;
            match room_for(conn, cfg, &site_id, size) {
                Ok(Some(full)) => return Ok(Err(full)),
                Ok(None) => {}
                Err(e) => return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e))),
            }
            let id = crate::random::uuid_v4();
            let now = js::iso(jiff::Timestamp::now()).unwrap_or_default();
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(upload_path(cfg, &id))
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            conn.execute(
                "INSERT INTO videos (id, site_id, user_id, name, status, upload_size, created_at, updated_at) VALUES (?, ?, ?, ?, 'uploading', ?, ?, ?)",
                params![id, site_id, user_id, name, size as i64, now, now],
            )?;
            Ok(Ok(get_video(conn, &id)?.unwrap_or_default()))
        })
        .await;
    match res {
        Ok(Ok(row)) => reply(StatusCode::CREATED, &upload_state(&state, &row), method, headers),
        Ok(Err(full)) => {
            let status = if full["error"] == "disk_full" { StatusCode::INSUFFICIENT_STORAGE } else { StatusCode::PAYLOAD_TOO_LARGE };
            reply(status, &full, method, headers)
        }
        Err(e) => super::respond(&state, Err(e), method, headers),
    }
}

/// `GET /posts/video-upload/:id`.
pub async fn status(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<Session>,
    UrlPath(id): UrlPath<String>,
    req: Request,
) -> Response {
    let (page, site, _) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    match video_of(&state, &site, &id).await {
        Ok(Some(row)) => reply(StatusCode::OK, &upload_state(&state, &row), &page.method, &page.headers),
        Ok(None) => reply(StatusCode::NOT_FOUND, &json!({ "error": "not_found" }), &page.method, &page.headers),
        Err(e) => super::respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// Waarom een stuk niet helemaal binnenkwam.
enum Broken {
    TooLarge,
    DiskFull,
    Interrupted,
}

/// Schrijft de body achter het bestand, tot `room` bytes. Wat binnen is
/// blijft staan; de volgende poging gaat daar verder.
async fn append(path: std::path::PathBuf, body: Body, mut room: u64) -> Result<(), Broken> {
    let file = std::fs::OpenOptions::new().append(true).open(&path).map_err(|_| Broken::Interrupted)?;
    let mut file = std::io::BufWriter::new(file);
    let mut stream = body.into_data_stream();
    let mut res = Ok(());
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            res = Err(Broken::Interrupted);
            break;
        };
        if chunk.len() as u64 > room {
            res = Err(Broken::TooLarge);
            break;
        }
        room -= chunk.len() as u64;
        if let Err(e) = file.write_all(&chunk) {
            res = Err(if e.kind() == ErrorKind::StorageFull { Broken::DiskFull } else { Broken::Interrupted });
            break;
        }
    }
    match file.flush() {
        Err(e) if res.is_ok() => Err(if e.kind() == ErrorKind::StorageFull { Broken::DiskFull } else { Broken::Interrupted }),
        _ => res,
    }
}

/// `PATCH /posts/video-upload/:id`.
pub async fn chunk(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<Session>,
    UrlPath(id): UrlPath<String>,
    req: Request,
) -> Response {
    let (page, site, body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (method, headers) = (&page.method, &page.headers);
    let row = match video_of(&state, &site, &id).await {
        Ok(Some(row)) => row,
        Ok(None) => return reply(StatusCode::NOT_FOUND, &json!({ "error": "not_found" }), method, headers),
        Err(e) => return super::respond(&state, Err(e), method, headers),
    };
    if row.get("status").and_then(Value::as_str) != Some("uploading") {
        return reply(StatusCode::CONFLICT, &upload_state(&state, &row), method, headers);
    }
    let queue = state.video_queue.clone();
    if queue.is_receiving(&id) {
        return reply(StatusCode::LOCKED, &json!({ "error": "busy" }), method, headers);
    }
    let offset = size_on_disk(&state, &id);
    // `Number(req.get('upload-offset'))`: herhaald is hij `a, b`, en dus geen getal.
    let given: Vec<&str> = headers.get_all("upload-offset").iter().filter_map(|v| v.to_str().ok()).collect();
    let claimed = if given.is_empty() { f64::NAN } else { js::to_number(&given.join(", ")) };
    if claimed != offset as f64 {
        return reply(StatusCode::CONFLICT, &upload_state(&state, &row), method, headers);
    }
    if !queue.start_receiving(&id) {
        return reply(StatusCode::LOCKED, &json!({ "error": "busy" }), method, headers);
    }
    let size = row.get("upload_size").and_then(Value::as_u64).unwrap_or(0);
    let room = MAX_CHUNK.min(size.saturating_sub(offset));
    let written = append(upload_path(&state.cfg, &id), body, room).await;
    queue.stop_receiving(&id);
    match written {
        Ok(()) => {}
        Err(Broken::TooLarge) => return reply(StatusCode::PAYLOAD_TOO_LARGE, &json!({ "error": "too_large" }), method, headers),
        Err(Broken::DiskFull) => return reply(StatusCode::INSUFFICIENT_STORAGE, &json!({ "error": "disk_full" }), method, headers),
        Err(Broken::Interrupted) => return reply(StatusCode::BAD_REQUEST, &json!({ "error": "interrupted" }), method, headers),
    }
    let done = size_on_disk(&state, &id) >= size;
    let (st, id_c) = (state.clone(), id.clone());
    let res = state
        .db
        .run(move |conn| {
            if get_video(conn, &id_c)?.is_none() {
                remove_video(conn, &st.cfg, &id_c)?;
                return Ok(None);
            }
            let now = js::iso(jiff::Timestamp::now()).unwrap_or_default();
            conn.execute("UPDATE videos SET status = ?, updated_at = ? WHERE id = ?", params![if done { "queued" } else { "uploading" }, now, id_c])?;
            get_video(conn, &id_c)
        })
        .await;
    let row = match res {
        Ok(Some(row)) => row,
        Ok(None) => return reply(StatusCode::NOT_FOUND, &json!({ "error": "not_found" }), method, headers),
        Err(e) => return super::respond(&state, Err(e), method, headers),
    };
    let out = reply(StatusCode::OK, &upload_state(&state, &row), method, headers);
    if done {
        tokio::spawn(work_queue(state.clone()));
    }
    out
}

/// `DELETE /posts/video-upload/:id`.
pub async fn cancel(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<Session>,
    UrlPath(id): UrlPath<String>,
    req: Request,
) -> Response {
    let (page, site, _) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (method, headers) = (&page.method, &page.headers);
    let row = match video_of(&state, &site, &id).await {
        Ok(Some(row)) => row,
        Ok(None) => return reply(StatusCode::NOT_FOUND, &json!({ "error": "not_found" }), method, headers),
        Err(e) => return super::respond(&state, Err(e), method, headers),
    };
    if row.get("status").and_then(Value::as_str) != Some("uploading") {
        return reply(StatusCode::CONFLICT, &upload_state(&state, &row), method, headers);
    }
    let st = state.clone();
    match state.db.run(move |conn| remove_video(conn, &st.cfg, &id)).await {
        Ok(()) => reply(StatusCode::OK, &json!({ "ok": true }), method, headers),
        Err(e) => super::respond(&state, Err(e), method, headers),
    }
}
