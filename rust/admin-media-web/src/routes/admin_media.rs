//! Beheer Media (`src/routes/admin-media.js`): `/admin/media`, `/admin/media/videos`,
//! verwijderen en opruimen van ongebruikte afbeeldingen en video's.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::{query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{render_page, row_object};
use crate::session::Session;
use crate::{js, page_data};

static IMG_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(jpe?g|png|webp|gif|avif)$").unwrap());
static VIDEO_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(mp4|webm|m4v|mov)$").unwrap());
static IS_SIBLING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)-v\.(mp4|jpg)$").unwrap());
static POST_IMG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"/media/post-images/([^/?#"'\s)]+)"#).unwrap());
static REPLY_MEDIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"/media/reply-media/([^/?#"'\s)]+)"#).unwrap());

fn stem_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

fn base_of_post_image(url: &str) -> Option<String> {
    POST_IMG_RE.captures(url).map(|c| c[1].to_owned())
}

fn usage_map(conn: &Connection, site_id: &str) -> rusqlite::Result<HashMap<String, HashSet<String>>> {
    let mut stmt = conn.prepare("SELECT id, content, cover_image_url, cover_video_url FROM posts WHERE site_id = ?")?;
    let rows = stmt.query_map([site_id], row_object)?;
    let mut map: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows {
        let row = r?;
        let id = row.get("id").map(js::to_js_string).unwrap_or_default();
        if let Some(u) = row.get("cover_image_url").and_then(Value::as_str)
            && let Some(fnm) = base_of_post_image(u)
        {
            map.entry(fnm).or_default().insert(id.clone());
        }
        if let Some(u) = row.get("cover_video_url").and_then(Value::as_str)
            && let Some(fnm) = base_of_post_image(u)
        {
            map.entry(fnm).or_default().insert(id.clone());
        }
        let content = row.get("content").map(js::to_js_string).unwrap_or_default();
        for cap in POST_IMG_RE.captures_iter(&content) {
            map.entry(cap[1].to_owned()).or_default().insert(id.clone());
        }
    }
    Ok(map)
}

fn stat_size(dir: &Path, name: &str) -> u64 {
    fs::metadata(dir.join(name)).map(|m| m.len()).unwrap_or(0)
}

fn stat_mtime_ms(dir: &Path, name: &str) -> f64 {
    fs::metadata(dir.join(name))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

struct ImageEntry {
    file: String,
    stem: String,
    mp4: String,
    has_video: bool,
    used_count: usize,
}

fn image_entries(conn: &Connection, dir: &Path, site_id: &str) -> rusqlite::Result<Vec<ImageEntry>> {
    let used = usage_map(conn, site_id)?;
    let all: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|f| !f.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    let present: HashSet<&str> = all.iter().map(String::as_str).collect();
    let out = all
        .iter()
        .filter(|f| IMG_EXT.is_match(f) && !IS_SIBLING.is_match(f))
        .map(|f| {
            let stem = stem_of(f).to_owned();
            let mp4 = format!("{stem}-v.mp4");
            let has_video = present.contains(mp4.as_str());
            let mut ids: HashSet<&str> = HashSet::new();
            if let Some(s) = used.get(f) {
                ids.extend(s.iter().map(String::as_str));
            }
            if has_video
                && let Some(s) = used.get(&mp4)
            {
                ids.extend(s.iter().map(String::as_str));
            }
            ImageEntry { file: f.clone(), stem, mp4, has_video, used_count: ids.len() }
        })
        .collect();
    Ok(out)
}

fn video_entries(conn: &Connection, dir: &Path, site_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT id, content, c2s_attachments FROM posts WHERE site_id = ?")?;
    let rows = stmt.query_map([site_id], row_object)?;
    let mut used: HashMap<String, HashSet<String>> = HashMap::new();
    for r in rows {
        let row = r?;
        let id = row.get("id").map(js::to_js_string).unwrap_or_default();
        let content = row.get("content").map(js::to_js_string).unwrap_or_default();
        for cap in REPLY_MEDIA_RE.captures_iter(&content) {
            used.entry(cap[1].to_owned()).or_default().insert(id.clone());
        }
        let att_raw = row.get("c2s_attachments").and_then(Value::as_str).unwrap_or("[]");
        if let Ok(Value::Array(list)) = serde_json::from_str::<Value>(att_raw) {
            for a in list {
                let u = a.get("url").map(js::to_js_string).unwrap_or_default();
                if let Some(cap) = REPLY_MEDIA_RE.captures(&u) {
                    used.entry(cap[1].to_owned()).or_default().insert(id.clone());
                }
            }
        }
    }
    let all: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|f| !f.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    let mut items: Vec<(f64, Value)> = all
        .into_iter()
        .filter(|f| VIDEO_EXT.is_match(f))
        .map(|f| {
            let kb = (stat_size(dir, &f) as f64 / 1024.0).round() as u64;
            let mtime = stat_mtime_ms(dir, &f);
            let used_count = used.get(&f).map(HashSet::len).unwrap_or(0);
            let v = json!({
                "file": f,
                "url": format!("/media/reply-media/{f}"),
                "kb": kb,
                "usedCount": used_count,
                "_mtime": mtime,
            });
            (mtime, v)
        })
        .collect();
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(items.into_iter().map(|(_, v)| v).collect())
}

fn is_basename_only(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && name != "." && name != ".."
}

/// `GET /admin/media`.
pub async fn images(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let success = query_param(parts.uri.query(), "success").filter(|s| !s.is_empty());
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
            let dir = &st.cfg.post_images_path;
            let mut items: Vec<(f64, Value)> = image_entries(conn, dir, &site_id)?
                .into_iter()
                .map(|e| {
                    let bytes = stat_size(dir, &e.file) + if e.has_video { stat_size(dir, &e.mp4) } else { 0 };
                    let kb = (bytes as f64 / 1024.0).round() as u64;
                    let mtime = stat_mtime_ms(dir, &e.file);
                    let v = json!({
                        "file": e.file,
                        "url": format!("/media/post-images/{}", e.file),
                        "kb": kb,
                        "hasVideo": e.has_video,
                        "usedCount": e.used_count,
                        "_mtime": mtime,
                    });
                    (mtime, v)
                })
                .collect();
            items.sort_by(|a, b| b.0.total_cmp(&a.0));
            let items: Vec<Value> = items.into_iter().map(|(_, v)| v).collect();
            let unused_count = items.iter().filter(|i| i.get("usedCount").and_then(Value::as_u64).unwrap_or(0) == 0).count();
            let data = page_data! {
                "pageJs": "admin-media",
                "pageTitleKey": "admin.t_media",
                "bodyClass": "on-admin",
                "items": items,
                "unusedCount": unused_count,
                "audioOn": st.cfg.audio,
                "success": success,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-media", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `editorVideos(siteId)`: uit de webeditor (shaer-3y5a.1). Die hebben een
/// rij, met hoe ver ze zijn.
fn editor_videos(conn: &Connection, site_id: &str) -> rusqlite::Result<Vec<Value>> {
    use crate::video_store::{poster_url, posts_with, video_url};
    let rows: Vec<serde_json::Map<String, Value>> = conn
        .prepare("SELECT * FROM videos WHERE site_id = ? AND status <> 'uploading' ORDER BY created_at DESC, rowid DESC")?
        .query_map([site_id], crate::row::row_object)?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::with_capacity(rows.len());
    for v in rows {
        let id = v.get("id").map(js::to_js_string).unwrap_or_default();
        // `Math.round((v.size || v.upload_size) / 1024)`
        let size = v.get("size").and_then(Value::as_f64).filter(|n| *n != 0.0).or_else(|| v.get("upload_size").and_then(Value::as_f64)).unwrap_or(f64::NAN);
        out.push(json!({
            "file": format!("{id}.mp4"),
            "name": v.get("name").cloned().unwrap_or(Value::Null),
            "url": video_url(&id),
            "poster": poster_url(&id),
            "status": v.get("status").cloned().unwrap_or(Value::Null),
            "kb": js::json_number(js::math_round(size / 1024.0)),
            "usedCount": posts_with(conn, &id)?.len(),
        }));
    }
    Ok(out)
}

/// `GET /admin/media/videos`.
pub async fn videos(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let success = query_param(parts.uri.query(), "success").filter(|s| !s.is_empty());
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
            let mut items = editor_videos(conn, &site_id)?;
            items.extend(video_entries(conn, &st.cfg.reply_media_path, &site_id)?);
            let data = page_data! {
                "pageJs": "admin-videos",
                "pageTitleKey": "admin.t_media",
                "bodyClass": "on-admin",
                "items": items,
                "usedBytes": js::json_number(crate::video_store::used_video_bytes(conn, &site_id)?),
                "maxBytes": js::json_number(st.cfg.video_site_bytes),
                "audioOn": st.cfg.audio,
                "success": success,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-videos", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/media/videos/delete`.
pub async fn delete_video(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let raw_file = body.get("file").map(js::to_js_string).unwrap_or_default();
    let file = Path::new(&raw_file).file_name().and_then(|s| s.to_str()).unwrap_or("").to_owned();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dir = state.cfg.reply_media_path.clone();
    let cfg = state.cfg.clone();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "site" })));
            };
            if file.is_empty() || !VIDEO_EXT.is_match(&file) {
                return Ok((StatusCode::BAD_REQUEST, json!({ "error": "bad_file" })));
            }
            let own_id = file.strip_suffix(".mp4").unwrap_or(&file);
            if let Some(own) = crate::video_store::get_video(conn, own_id)?
                && own.get("site_id").and_then(Value::as_str) == Some(site_id.as_str())
            {
                if !crate::video_store::posts_with(conn, own_id)?.is_empty() {
                    return Ok((StatusCode::CONFLICT, json!({ "error": "in_use" })));
                }
                // Wordt hij net omgezet, dan ruimt de wachtrij het resultaat op.
                crate::video_store::remove_video(conn, &cfg, own_id)?;
                return Ok((StatusCode::OK, json!({ "ok": true })));
            }
            let entries = video_entries(conn, &dir, &site_id)?;
            let Some(entry) = entries.iter().find(|e| e.get("file").and_then(Value::as_str) == Some(file.as_str())) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "not_found" })));
            };
            if entry.get("usedCount").and_then(Value::as_u64).unwrap_or(0) > 0 {
                return Ok((StatusCode::CONFLICT, json!({ "error": "in_use" })));
            }
            let _ = fs::remove_file(dir.join(&file));
            Ok((StatusCode::OK, json!({ "ok": true })))
        })
        .await;
    match res {
        Ok((status, val)) => json_reply(status, val, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/media/delete`.
pub async fn delete_image(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
    if site.is_none() {
        return json_reply(StatusCode::NOT_FOUND, json!({ "ok": false, "error": "Site required" }), &method, &hdrs);
    }
    let f = body.get("file").map(js::to_js_string).unwrap_or_default();
    if !is_basename_only(&f) || !IMG_EXT.is_match(&f) {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": "Bad file" }), &method, &hdrs);
    }
    let dir = state.cfg.post_images_path.clone();
    let stem = stem_of(&f).to_owned();
    let mut removed = 0u64;
    for name in [f, format!("{stem}-v.mp4"), format!("{stem}-v.jpg")] {
        let full = dir.join(&name);
        if full.parent() != Some(dir.as_path()) {
            continue;
        }
        if fs::remove_file(full).is_ok() {
            removed += 1;
        }
    }
    json_reply(StatusCode::OK, json!({ "ok": true, "removed": removed }), &method, &hdrs)
}

/// `POST /admin/media/cleanup`.
pub async fn cleanup(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dir = state.cfg.post_images_path.clone();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "ok": false, "error": "Site required" })));
            };
            let mut removed = 0u64;
            for e in image_entries(conn, &dir, &site_id)? {
                if e.used_count > 0 {
                    continue;
                }
                for name in [e.file, e.mp4, format!("{}-v.jpg", e.stem)] {
                    if fs::remove_file(dir.join(name)).is_ok() {
                        removed += 1;
                    }
                }
            }
            Ok((StatusCode::OK, json!({ "ok": true, "removed": removed })))
        })
        .await;
    match res {
        Ok((status, val)) => json_reply(status, val, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}
