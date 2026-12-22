//! Audiostreaming (`src/routes/audio.js`): `/audio/stream/{filename}` en `/audio/track/{id}/post`.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::{Extension, OriginalUri, Path as AxumPath, Request, State};
use axum::http::header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use regex::Regex;
use rusqlite::{OptionalExtension, params};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncSeekExt, ReadBuf};

use super::admin_common::json_reply;
use super::{bad_param, respond};
use crate::access::niet_direct_sql;
use crate::ap::signers::is_move_target;
use crate::ap::transport::{SignedRequest, verify_request};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::stats::record_play;

static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^bytes=(\d+)-(\d*)$").unwrap());
static SAFE_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").unwrap());

fn mime_for(filename: &str) -> &'static str {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    match ext.as_str() {
        ".mp3" => "audio/mpeg",
        ".m4a" | ".mp4" => "audio/mp4",
        ".aac" => "audio/aac",
        ".oga" | ".ogg" | ".opus" => "audio/ogg",
        ".flac" => "audio/flac",
        ".wav" => "audio/wav",
        ".webm" => "audio/webm",
        _ => "audio/mpeg",
    }
}

fn is_allowed_header(headers: &axum::http::HeaderMap) -> bool {
    if headers.get("x-audio-player").and_then(|v| v.to_str().ok()) == Some("1") {
        return true;
    }
    matches!(
        headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()),
        Some("same-origin" | "same-site")
    )
}

async fn is_move_target_audio(
    state: &AppState,
    method: &axum::http::Method,
    uri: &axum::http::Uri,
    orig: Option<&OriginalUri>,
    headers: &axum::http::HeaderMap,
    filename: &str,
) -> bool {
    if !headers.contains_key("signature") || filename.is_empty() {
        return false;
    }
    let fn_c = filename.to_owned();
    let like = format!("%{filename}");
    let slug = match state
        .db
        .run(move |conn| {
            conn.query_row(
                "SELECT s.slug FROM audio_tracks t
                 JOIN media m ON t.media_id = m.id
                 JOIN sites s ON s.id = t.site_id
                 WHERE m.storage_path = ? OR m.storage_path LIKE ? LIMIT 1",
                params![fn_c, like],
                |r| r.get::<_, String>(0),
            )
            .optional()
        })
        .await
    {
        Ok(Some(s)) => s,
        _ => return false,
    };
    let target = orig.map_or(uri, |o| &o.0);
    let req_info = SignedRequest {
        method: method.as_str().to_owned(),
        original_url: target.to_string(),
        headers: headers.clone(),
        raw_body: Vec::new(),
        json_body: None,
    };
    let Some(actor_doc) = verify_request(state, &req_info, Some(&slug)).await else {
        return false;
    };
    let Some(actor_id) = actor_doc.get("id").and_then(|v| v.as_str()).map(str::to_owned) else {
        return false;
    };
    state.db.run(move |conn| Ok(is_move_target(conn, &slug, &actor_id))).await.unwrap_or(false)
}

struct FileRangeBody {
    file: tokio::fs::File,
    remaining: u64,
}

impl axum::body::HttpBody for FileRangeBody {
    type Data = axum::body::Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        if self.remaining == 0 {
            return std::task::Poll::Ready(None);
        }
        let to_read = self.remaining.min(64 * 1024) as usize;
        let mut buf = vec![0u8; to_read];
        let mut read_buf = ReadBuf::new(&mut buf);
        match std::pin::Pin::new(&mut self.file).poll_read(cx, &mut read_buf) {
            std::task::Poll::Pending => std::task::Poll::Pending,
            std::task::Poll::Ready(Err(e)) => std::task::Poll::Ready(Some(Err(e))),
            std::task::Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                if n == 0 {
                    self.remaining = 0;
                    return std::task::Poll::Ready(None);
                }
                self.remaining = self.remaining.saturating_sub(n as u64);
                buf.truncate(n);
                std::task::Poll::Ready(Some(Ok(hyper::body::Frame::data(axum::body::Bytes::from(buf)))))
            }
        }
    }
}

/// `GET /audio/stream/{filename}`.
pub async fn stream(
    State(state): State<AppState>,
    AxumPath(raw_filename): AxumPath<String>,
    orig: Option<Extension<OriginalUri>>,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let hdrs = req.headers().clone();
    let uri = req.uri().clone();
    let Ok(filename) = percent_encoding::percent_decode_str(&raw_filename).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_filename).finish(&method, &hdrs);
    };

    let mut allowed = is_allowed_header(&hdrs);
    if !allowed && !filename.is_empty() {
        let fn_c = filename.clone();
        let like = format!("%{filename}");
        allowed = state
            .db
            .run(move |conn| {
                conn.query_row(
                    "SELECT 1 FROM audio_tracks t JOIN media m ON t.media_id = m.id
                     WHERE t.fedi_open = 1 AND (m.storage_path = ? OR m.storage_path LIKE ?) LIMIT 1",
                    params![fn_c, like],
                    |_| Ok(()),
                )
                .optional()
                .map(|o| o.is_some())
            })
            .await
            .unwrap_or(false);
    }
    if !allowed && !is_move_target_audio(&state, &method, &uri, orig.as_ref().map(|e| &e.0), &hdrs, &filename).await {
        return Reply::new().status(StatusCode::FORBIDDEN).send("Direct access not allowed").finish(&method, &hdrs);
    }

    if filename.is_empty() || filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Reply::new().status(StatusCode::BAD_REQUEST).send("Bad filename").finish(&method, &hdrs);
    }

    let audio_dir: PathBuf = state.cfg.audio_path.clone();
    let file_path = audio_dir.join(&filename);
    if !file_path.starts_with(&audio_dir) {
        return Reply::new().status(StatusCode::BAD_REQUEST).send("Bad path").finish(&method, &hdrs);
    }

    let meta = match tokio::fs::metadata(&file_path).await {
        Ok(m) if m.is_file() => m,
        _ => return Reply::new().status(StatusCode::NOT_FOUND).send("Not found").finish(&method, &hdrs),
    };
    let total = meta.len();
    let mime = mime_for(&filename);
    let range = hdrs.get("range").and_then(|v| v.to_str().ok()).map(str::to_owned);

    // Speelstatistiek alleen op de eerste fetch vanuit onze speler.
    if hdrs.get("x-audio-player").and_then(|v| v.to_str().ok()) == Some("1")
        && range.as_deref().is_none_or(|r| r.starts_with("bytes=0-"))
    {
        let fn_c = filename.clone();
        let like = format!("%{filename}");
        let _ = state
            .db
            .run(move |conn| {
                let tr: Option<String> = conn
                    .query_row(
                        "SELECT t.id FROM audio_tracks t JOIN media m ON t.media_id = m.id
                         WHERE m.storage_path = ? OR m.storage_path LIKE ? LIMIT 1",
                        params![fn_c, like],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(tid) = tr {
                    record_play(conn, &tid);
                }
                Ok(())
            })
            .await;
    }

    let mut base_res = Response::builder()
        .header(CONTENT_TYPE, HeaderValue::from_static(mime))
        .header(ACCEPT_RANGES, HeaderValue::from_static("bytes"))
        .header("cross-origin-resource-policy", HeaderValue::from_static("cross-origin"))
        .header(CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400, immutable"))
        .header(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));

    let (status, start, end) = if let Some(r) = range {
        let Some(cap) = RANGE_RE.captures(&r) else {
            return base_res
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(CONTENT_RANGE, format!("bytes */{total}"))
                .body(Body::empty())
                .unwrap();
        };
        let s: u64 = cap[1].parse().unwrap_or(u64::MAX);
        let e: u64 = if cap[2].is_empty() {
            total.saturating_sub(1)
        } else {
            cap[2].parse::<u64>().unwrap_or(0).min(total.saturating_sub(1))
        };
        if s >= total || e < s {
            return base_res
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(CONTENT_RANGE, format!("bytes */{total}"))
                .body(Body::empty())
                .unwrap();
        }
        base_res = base_res.header(CONTENT_RANGE, format!("bytes {s}-{e}/{total}"));
        (StatusCode::PARTIAL_CONTENT, s, e)
    } else {
        (StatusCode::OK, 0, total.saturating_sub(1))
    };

    let len = if total == 0 { 0 } else { end - start + 1 };
    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
        return Reply::new().status(StatusCode::NOT_FOUND).send("Not found").finish(&method, &hdrs);
    };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("Seek failed").finish(&method, &hdrs);
    }
    let body = if method == axum::http::Method::HEAD || len == 0 {
        Body::empty()
    } else {
        Body::new(FileRangeBody { file, remaining: len })
    };

    base_res.status(status).header(CONTENT_LENGTH, len).body(body).unwrap()
}

/// `GET /audio/track/{id}/post`.
pub async fn track_post(
    State(state): State<AppState>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let hdrs = req.headers().clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    if !SAFE_ID_RE.is_match(&id) {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "bad id" }), &method, &hdrs);
    }
    let pattern = format!("%[[track:{id}]]%");
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, serde_json::Value)> {
            let sql = format!(
                "SELECT p.slug, s.slug AS site_slug
                 FROM posts p JOIN sites s ON s.id = p.site_id
                 WHERE p.status = 'published' AND p.content LIKE ? AND {}
                 ORDER BY p.published_at DESC LIMIT 1",
                niet_direct_sql("p.")
            );
            let slug: Option<String> = conn.query_row(&sql, [pattern], |r| r.get(0)).optional()?;
            match slug {
                Some(s) => Ok((StatusCode::OK, json!({ "url": format!("/{s}") }))),
                None => Ok((StatusCode::NOT_FOUND, json!({ "error": "not found" }))),
            }
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}
