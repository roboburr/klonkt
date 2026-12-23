//! Beheer Audio (`src/routes/admin-audio.js`): `/admin/audio/*`.

use std::fs;
use std::path::{Path, PathBuf};

use axum::extract::{Extension, FromRequest, Multipart, Path as AxumPath, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use url::Url;

use super::admin_common::{Gate, access, json_reply};
use super::{bad_param, query_param, read_body, respond};
use crate::ap::music::posts_embedding_track;
use crate::ap::publish::{deliver_track_delete, deliver_update};
use crate::app::AppState;
use crate::audio_transcode::{AudioTags, audio_url, retag_mp3, transcode_to_mp3};
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::i18n;
use crate::random;
use crate::render::{render_page, row_object};
use crate::session::Session;
use crate::{js, page_data};

const ALLOWED_AUDIO_EXT: [&str; 10] = [".mp3", ".m4a", ".mp4", ".aac", ".oga", ".ogg", ".opus", ".flac", ".wav", ".webm"];
const ALLOWED_COVER_EXT: [&str; 5] = [".jpg", ".jpeg", ".png", ".webp", ".gif"];
const MAX_AUDIO_BYTES: usize = 50 * 1024 * 1024;
const MAX_WAV_BYTES: usize = 100 * 1024 * 1024;
const MAX_COVER_BYTES: usize = 5 * 1024 * 1024;

fn ext_lower(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn stem_of(name: &str) -> String {
    Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_owned()
}

fn audio_limit_for(ext: &str) -> usize {
    if ext.eq_ignore_ascii_case(".wav") { MAX_WAV_BYTES } else { MAX_AUDIO_BYTES }
}

fn platform_link(raw: Option<&Value>, domains: &[&str]) -> Option<String> {
    let u = raw.map(js::to_js_string).unwrap_or_default().trim().to_owned();
    if u.is_empty() || !u.to_ascii_lowercase().starts_with("https://") {
        return None;
    }
    let parsed = Url::parse(&u).ok()?;
    let h = parsed.host_str()?.to_ascii_lowercase();
    if domains.iter().any(|d| h == *d || h.ends_with(&format!(".{d}"))) {
        Some(u)
    } else {
        None
    }
}

fn wants_json(headers: &axum::http::HeaderMap) -> bool {
    let accept = headers.get("accept").and_then(|v| v.to_str().ok()).unwrap_or("");
    let xhr = headers.get("x-requested-with").and_then(|v| v.to_str().ok()).unwrap_or("");
    accept.contains("application/json") || xhr.eq_ignore_ascii_case("xmlhttprequest")
}

fn base_url(state: &AppState, headers: &axum::http::HeaderMap) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, headers).base_url)
}

/// `GET /admin/audio`.
pub async fn list(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let embed_url = format!("{}/embed", base_url(&state, &page.headers));

    let res = state
        .db
        .run(move |conn| {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let mut stmt = conn.prepare(
                "SELECT t.id, t.title, t.artist, t.album, t.duration, t.cover_url,
                        t.position, t.created_at, t.downloadable, t.fedi_open, t.media_id,
                        m.filename, m.size, m.mime_type
                 FROM audio_tracks t
                 LEFT JOIN media m ON m.id = t.media_id
                 WHERE t.site_id = ?
                 ORDER BY t.created_at DESC, t.position DESC",
            )?;
            let tracks: Vec<Value> = stmt
                .query_map([site_id], row_object)?
                .filter_map(Result::ok)
                .map(|mut t| {
                    let surl = t.get("filename").and_then(Value::as_str).and_then(audio_url);
                    t.insert("stream_url".into(), surl.map(Value::String).unwrap_or(Value::Null));
                    Value::Object(t)
                })
                .collect();
            let data = page_data! {
                "pageJs": "admin-audio track-editor",
                "pageTitleKey": "admin.t_audio",
                "bodyClass": "on-admin",
                "tracks": tracks,
                "embedUrl": embed_url,
                "error": error,
                "success": success,
                "maxBytesMb": MAX_AUDIO_BYTES / 1024 / 1024,
                "maxWavMb": MAX_WAV_BYTES / 1024 / 1024,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-audio", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/audio/upload`.
pub async fn upload(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let json_mode = wants_json(&hdrs);
    let fail = |status: StatusCode, msg: &str| -> Response {
        if json_mode {
            json_reply(status, json!({ "ok": false, "error": msg }), &method, &hdrs)
        } else {
            Reply::redirect(StatusCode::FOUND, &format!("/admin/audio?error={}", js::encode_uri_component(msg)), &hdrs)
                .finish(&method, &hdrs)
        }
    };

    let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
        return fail(StatusCode::BAD_REQUEST, "missing audio file");
    };

    let req = Request::from_parts(parts, raw_body);
    let mut mp = match Multipart::from_request(req, &state).await {
        Ok(m) => m,
        Err(e) => return fail(StatusCode::BAD_REQUEST, &e.to_string()),
    };

    let mut fields = serde_json::Map::new();
    let mut audio_file: Option<(String, String, Vec<u8>)> = None;
    let mut cover_file: Option<(String, String, Vec<u8>)> = None;

    while let Ok(Some(mut field)) = mp.next_field().await {
        let name = field.name().unwrap_or("").to_owned();
        if (name == "audio" || name == "cover") && field.file_name().is_some() {
            let orig = field.file_name().unwrap_or("").to_owned();
            let ext = ext_lower(&orig);
            if name == "cover" {
                if !ALLOWED_COVER_EXT.contains(&ext.as_str()) {
                    return fail(StatusCode::BAD_REQUEST, "Cover must be jpg/png/webp/gif");
                }
            } else if !ALLOWED_AUDIO_EXT.contains(&ext.as_str()) {
                return fail(StatusCode::BAD_REQUEST, &format!("Unsupported audio type: {ext}"));
            }
            let max_b = if name == "cover" { MAX_COVER_BYTES } else { audio_limit_for(&ext) };
            let mut buf = Vec::new();
            while let Ok(Some(chunk)) = field.chunk().await {
                if buf.len() + chunk.len() > max_b {
                    let msg = if name == "cover" {
                        "cover too large (max 5MB)".to_owned()
                    } else {
                        format!("audio te groot (max {}MB voor {})", max_b / 1024 / 1024, if ext.is_empty() { "dit type" } else { &ext })
                    };
                    return fail(StatusCode::BAD_REQUEST, &msg);
                }
                buf.extend_from_slice(&chunk);
            }
            if name == "cover" {
                cover_file = Some((orig, ext, buf));
            } else {
                audio_file = Some((orig, ext, buf));
            }
        } else {
            let mut buf = Vec::new();
            while let Ok(Some(chunk)) = field.chunk().await {
                if buf.len() + chunk.len() > 256 * 1024 {
                    return fail(StatusCode::BAD_REQUEST, "Veld te groot");
                }
                buf.extend_from_slice(&chunk);
            }
            fields.insert(name, Value::String(String::from_utf8_lossy(&buf).into_owned()));
        }
    }

    let Some((orig_audio, audio_ext, audio_bytes)) = audio_file else {
        return fail(StatusCode::BAD_REQUEST, "missing audio file");
    };
    // De hoes gaat ongewijzigd onder /media; het geluid zelf verliest zijn
    // metadata al bij het omzetten naar mp3 (-map_metadata -1). Zie shaer-5la3.
    let cover_file = match cover_file {
        Some((orig, cext, cbytes)) => match crate::media_privacy::strip_image_upload(&cext, &cbytes) {
            Some(clean) => Some((orig, cext, clean)),
            None => return fail(StatusCode::UNPROCESSABLE_ENTITY, crate::media_privacy::STRIP_FAILED),
        },
        None => None,
    };

    let audio_dir = state.cfg.audio_path.clone();
    let cover_dir = state.cfg.cover_path.clone();
    let _ = fs::create_dir_all(&audio_dir);
    let _ = fs::create_dir_all(&cover_dir);

    let stem = random::uuid_v4();
    let temp_audio_path = audio_dir.join(format!("{stem}{audio_ext}"));
    if let Err(e) = fs::write(&temp_audio_path, &audio_bytes) {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }

    let mut cover_path: Option<PathBuf> = None;
    let cover_url = if let Some((_, cext, cbytes)) = cover_file {
        let cname = format!("{}{cext}", random::uuid_v4());
        let cp = cover_dir.join(&cname);
        if fs::write(&cp, &cbytes).is_ok() {
            cover_path = Some(cp);
            Some(format!("/media/audio-covers/{cname}"))
        } else {
            None
        }
    } else {
        None
    };

    let fallback_title = stem_of(&orig_audio).replace('_', " ").trim().to_owned();
    let final_title = fields
        .get("title")
        .map(js::to_js_string)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title);
    let final_artist = fields.get("artist").map(js::to_js_string).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let final_album = fields.get("album").map(js::to_js_string).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let final_credit = fields
        .get("credit")
        .map(js::to_js_string)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| final_artist.clone());
    let final_license = fields.get("license").map(js::to_js_string).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let link_spotify = platform_link(fields.get("link_spotify"), &["spotify.com"]);
    let link_youtube = platform_link(fields.get("link_youtube"), &["youtube.com", "youtu.be", "music.youtube.com"]);
    let link_soundcloud = platform_link(fields.get("link_soundcloud"), &["soundcloud.com"]);
    let client_dur = fields.get("duration").and_then(|v| js::to_js_string(v).trim().parse::<i64>().ok()).filter(|&d| d > 0);

    let tags = AudioTags {
        title: Some(final_title.clone()),
        artist: final_artist.clone(),
        album: final_album.clone(),
        copyright: final_credit.clone(),
        comment: final_license.clone(),
    };

    let transcoded = match transcode_to_mp3(&temp_audio_path, &audio_dir, &stem, &tags).await {
        Ok(t) => t,
        Err(e) => {
            let _ = fs::remove_file(&temp_audio_path);
            if let Some(cp) = cover_path {
                let _ = fs::remove_file(cp);
            }
            return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("Conversie mislukt: {e}"));
        }
    };

    let track_id = random::uuid_v4();
    let media_id = random::uuid_v4();
    let final_duration = transcoded.duration_sec.filter(|&d| d > 0).or(client_dur);
    let tr_path = transcoded.path.to_string_lossy().into_owned();
    let tr_name = transcoded.filename.clone();
    let tr_mime = transcoded.mime_type;
    let tr_size = transcoded.size;
    let tid_c = track_id.clone();
    let title_c = final_title.clone();
    let artist_c = final_artist.clone();
    let album_c = final_album.clone();

    let db_res = state
        .db
        .run(move |conn| -> rusqlite::Result<()> {
            conn.execute(
                "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?, ?, ?, ?, ?, ?)",
                params![media_id, site_id, tr_name, tr_mime, tr_size as i64, tr_path],
            )?;
            conn.execute(
                "INSERT INTO audio_tracks (id, site_id, title, artist, album, duration, cover_url, credit, license, link_spotify, link_youtube, link_soundcloud, media_id, position)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE((SELECT MAX(position) + 1 FROM audio_tracks WHERE site_id = ?), 0))",
                params![
                    tid_c, site_id, title_c, artist_c, album_c, final_duration, cover_url, final_credit, final_license,
                    link_spotify, link_youtube, link_soundcloud, media_id, site_id
                ],
            )?;
            Ok(())
        })
        .await;

    if let Err(e) = db_res {
        let _ = fs::remove_file(&transcoded.path);
        if let Some(cp) = cover_path {
            let _ = fs::remove_file(cp);
        }
        return fail(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    }

    if json_mode {
        json_reply(
            StatusCode::OK,
            json!({ "ok": true, "id": track_id, "title": final_title, "artist": final_artist, "album": final_album, "size": tr_size }),
            &method,
            &hdrs,
        )
    } else {
        Reply::redirect(
            StatusCode::FOUND,
            &format!("/admin/audio?success={}", js::encode_uri_component(&format!("Uploaded: {final_title}"))),
            &hdrs,
        )
        .finish(&method, &hdrs)
    }
}

/// `POST /admin/audio/{id}/downloadable`.
pub async fn toggle_downloadable(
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
    let h_c = hdrs.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let cur: Option<i64> = conn
                .query_row("SELECT downloadable FROM audio_tracks WHERE id = ? AND site_id = ?", params![id, site_id], |r| r.get(0))
                .optional()?;
            if let Some(d) = cur {
                let next = if d != 0 { 0 } else { 1 };
                conn.execute("UPDATE audio_tracks SET downloadable = ? WHERE id = ? AND site_id = ?", params![next, id, site_id])?;
            }
            Ok(Reply::redirect(StatusCode::FOUND, "/admin/audio", &h_c))
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/audio/{id}/fedi-open`.
pub async fn fedi_open(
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
    let lang = i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let base = base_url(&state, &hdrs);
    let id_c = id.clone();

    enum Outcome {
        NoSite,
        NotFound,
        NoFile,
        Ok(String, Vec<String>),
    }

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Outcome> {
            let Some(s) = site.as_ref() else { return Ok(Outcome::NoSite) };
            let site_id = s.get("id").map(js::to_js_string).unwrap_or_default();
            let site_slug = s.get("slug").map(js::to_js_string).unwrap_or_default();
            let row: Option<(Option<String>, i64)> = conn
                .query_row(
                    "SELECT media_id, COALESCE(fedi_open, 0) FROM audio_tracks WHERE id = ? AND site_id = ?",
                    params![id_c, site_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((media_id, fedi)) = row else { return Ok(Outcome::NotFound) };
            if media_id.as_deref().is_none_or(str::is_empty) {
                return Ok(Outcome::NoFile);
            }
            if fedi != 0 {
                return Ok(Outcome::Ok(site_slug, Vec::new()));
            }
            conn.execute("UPDATE audio_tracks SET fedi_open = 1 WHERE id = ? AND site_id = ?", params![id_c, site_id])?;
            let post_ids = posts_embedding_track(conn, &site_id, &id_c);
            Ok(Outcome::Ok(site_slug, post_ids))
        })
        .await;

    match res {
        Ok(Outcome::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        Ok(Outcome::NotFound) => Reply::redirect(StatusCode::FOUND, "/admin/audio?error=Not%20found", &hdrs).finish(&method, &hdrs),
        Ok(Outcome::NoFile) => {
            let msg = i18n::t(lang, "aaud.fedi_no_file", &[]);
            Reply::redirect(StatusCode::FOUND, &format!("/admin/audio?error={}", js::encode_uri_component(&msg)), &hdrs)
                .finish(&method, &hdrs)
        }
        Ok(Outcome::Ok(slug, post_ids)) => {
            let n = post_ids.len();
            if !post_ids.is_empty() {
                let st_c = state.clone();
                tokio::spawn(async move {
                    for pid in post_ids {
                        deliver_update(&st_c, &base, &slug, &pid).await;
                    }
                });
            }
            let n_str = n.to_string();
            let msg = i18n::t(lang, "aaud.fedi_opened", &[("n".into(), n_str)]);
            Reply::redirect(StatusCode::FOUND, &format!("/admin/audio?success={}", js::encode_uri_component(&msg)), &hdrs)
                .finish(&method, &hdrs)
        }
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/audio/{id}/delete`.
pub async fn delete_track(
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
    let base = base_url(&state, &hdrs);
    let Some(s) = site.as_ref() else {
        return Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs);
    };
    let site_id = s.get("id").map(js::to_js_string).unwrap_or_default();
    let site_slug = s.get("slug").map(js::to_js_string).unwrap_or_default();
    let id_c = id.clone();

    let found: Option<(String, Option<String>, Option<String>)> = match state
        .db
        .run(move |conn| {
            conn.query_row(
                "SELECT t.id, m.id, m.storage_path FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
                 WHERE t.id = ? AND t.site_id = ?",
                params![id_c, site_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    let Some((track_id, media_id, storage_path)) = found else {
        return Reply::redirect(StatusCode::FOUND, "/admin/audio?error=Not+found", &hdrs).finish(&method, &hdrs);
    };

    // Fediverse eerst inlichten terwijl de rij nog bestaat.
    let st_c = state.clone();
    let tid_fedi = track_id.clone();
    tokio::spawn(async move {
        deliver_track_delete(&st_c, &base, &site_slug, &tid_fedi).await;
    });

    let _ = state
        .db
        .run(move |conn| {
            conn.execute("DELETE FROM audio_tracks WHERE id = ?", [&track_id])?;
            if let Some(mid) = media_id {
                conn.execute("DELETE FROM media WHERE id = ?", [mid])?;
            }
            Ok(())
        })
        .await;
    if let Some(sp) = storage_path {
        let _ = fs::remove_file(sp);
    }
    Reply::redirect(StatusCode::FOUND, "/admin/audio?success=Deleted", &hdrs).finish(&method, &hdrs)
}

struct Orphan {
    track_id: String,
    title: Option<String>,
    artist: Option<String>,
    media_id: Option<String>,
    storage_path: Option<String>,
    reason: &'static str,
}

fn find_orphans(conn: &Connection, site_id: &str) -> rusqlite::Result<(usize, Vec<Orphan>)> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.title, t.artist, m.id, m.storage_path
         FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
         WHERE t.site_id = ?",
    )?;
    let rows: Vec<_> = stmt
        .query_map([site_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?
        .filter_map(Result::ok)
        .collect();
    let total = rows.len();
    let mut orphans = Vec::new();
    for (track_id, title, artist, media_id, storage_path) in rows {
        match storage_path.as_deref() {
            None | Some("") => orphans.push(Orphan { track_id, title, artist, media_id, storage_path, reason: "no media row" }),
            Some(p) if fs::metadata(p).is_err() => {
                orphans.push(Orphan { track_id, title, artist, media_id, storage_path, reason: "file missing on disk" });
            }
            _ => {}
        }
    }
    Ok((total, orphans))
}

/// `GET /admin/audio/cleanup`.
pub async fn cleanup_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
            let (total, orphans) = find_orphans(conn, &site_id)?;
            let list: Vec<Value> = orphans
                .into_iter()
                .map(|o| {
                    json!({
                        "track_id": o.track_id,
                        "title": o.title.filter(|s| !s.is_empty()).unwrap_or_else(|| "(zonder titel)".into()),
                        "artist": o.artist.filter(|s| !s.is_empty()).unwrap_or_else(|| "—".into()),
                        "reason": o.reason,
                        "storage_path": o.storage_path,
                    })
                })
                .collect();
            Ok((
                StatusCode::OK,
                json!({
                    "ok": true,
                    "siteId": site_id,
                    "totalTracks": total,
                    "orphanCount": list.len(),
                    "orphans": list,
                    "note": "POST to this same URL to actually delete these rows.",
                }),
            ))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/audio/cleanup`.
pub async fn cleanup_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let base = base_url(&state, &hdrs);
    let Some(s) = site.as_ref() else {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "Site required" }), &method, &hdrs);
    };
    let site_id = s.get("id").map(js::to_js_string).unwrap_or_default();
    let site_slug = s.get("slug").map(js::to_js_string).unwrap_or_default();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Vec<String>> {
            let (_, orphans) = find_orphans(conn, &site_id)?;
            let mut ids = Vec::with_capacity(orphans.len());
            for o in orphans {
                conn.execute("DELETE FROM audio_tracks WHERE id = ?", [&o.track_id])?;
                if let Some(mid) = o.media_id {
                    conn.execute("DELETE FROM media WHERE id = ?", [mid])?;
                }
                ids.push(o.track_id);
            }
            Ok(ids)
        })
        .await;
    match res {
        Ok(ids) => {
            let deleted = ids.len();
            if !ids.is_empty() {
                let st_c = state.clone();
                tokio::spawn(async move {
                    for tid in ids {
                        deliver_track_delete(&st_c, &base, &site_slug, &tid).await;
                    }
                });
            }
            json_reply(StatusCode::OK, json!({ "ok": true, "deleted": deleted }), &method, &hdrs)
        }
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /admin/audio/api/albums`.
pub async fn api_albums(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
                "SELECT DISTINCT album FROM audio_tracks
                 WHERE site_id = ? AND album IS NOT NULL AND album != ''
                 ORDER BY album COLLATE NOCASE",
            )?;
            let albums: Vec<Value> = stmt.query_map([site_id], |r| r.get::<_, String>(0))?.filter_map(Result::ok).map(Value::String).collect();
            Ok((StatusCode::OK, json!({ "ok": true, "albums": albums })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/audio/create-link`.
pub async fn create_link(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
    let title: String = body
        .get("title")
        .map(js::to_js_string)
        .map(|s| s.trim().chars().take(200).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Nieuwe track".into());
    let track_id = random::uuid_v4();
    let tid_c = track_id.clone();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" })));
            };
            conn.execute(
                "INSERT INTO audio_tracks (id, site_id, title, media_id, position)
                 VALUES (?, ?, ?, NULL, COALESCE((SELECT MAX(position) + 1 FROM audio_tracks WHERE site_id = ?), 0))",
                params![tid_c, site_id, title, site_id],
            )?;
            Ok((StatusCode::OK, json!({ "ok": true, "id": tid_c })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /admin/audio/api/{id}`.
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
            let track = conn
                .query_row(
                    "SELECT t.id, t.title, t.artist, t.album, t.duration, t.cover_url,
                            t.credit, t.license, t.link_spotify, t.link_youtube, t.link_soundcloud,
                            t.position, t.created_at, m.filename
                     FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
                     WHERE t.id = ? AND t.site_id = ?",
                    params![id, site_id],
                    row_object,
                )
                .optional()?;
            let Some(mut t) = track else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Track niet gevonden" })));
            };
            let surl = t.get("filename").and_then(Value::as_str).and_then(audio_url);
            t.insert("stream_url".into(), surl.map(Value::String).unwrap_or(Value::Null));
            Ok((StatusCode::OK, json!({ "ok": true, "track": t })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/audio/api/{id}`.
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
    let tags_changed = ["title", "artist", "album", "credit", "license"].iter().any(|k| body.contains_key(*k));

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value, Option<(String, AudioTags)>)> {
            let Some(site_id) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Site required" }), None));
            };
            let exists: Option<String> = conn
                .query_row("SELECT id FROM audio_tracks WHERE id = ? AND site_id = ?", params![id, site_id], |r| r.get(0))
                .optional()?;
            if exists.is_none() {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "Track niet gevonden" }), None));
            }

            let mut sets: Vec<&'static str> = Vec::new();
            let mut vals: Vec<rusqlite::types::Value> = Vec::new();

            if let Some(v) = body.get("title") {
                let s = js::to_js_string(v).trim().to_owned();
                if s.is_empty() {
                    return Ok((StatusCode::BAD_REQUEST, json!({ "error": "Titel is verplicht" }), None));
                }
                sets.push("title = ?");
                vals.push(rusqlite::types::Value::Text(s));
            }
            for (k, col) in [("artist", "artist = ?"), ("album", "album = ?"), ("credit", "credit = ?"), ("license", "license = ?")] {
                if let Some(v) = body.get(k) {
                    let s = js::to_js_string(v).trim().to_owned();
                    sets.push(col);
                    vals.push(if s.is_empty() { rusqlite::types::Value::Null } else { rusqlite::types::Value::Text(s) });
                }
            }
            if let Some(v) = body.get("duration") {
                let d = js::to_js_string(v).trim().parse::<i64>().ok().filter(|&n| n > 0);
                sets.push("duration = ?");
                vals.push(d.map(rusqlite::types::Value::Integer).unwrap_or(rusqlite::types::Value::Null));
            }
            if let Some(v) = body.get("cover_url") {
                let raw = js::to_js_string(v).trim().to_owned();
                let safe = if raw.starts_with("/media/") || raw.starts_with("https://") || raw.starts_with("http://") {
                    Some(raw)
                } else {
                    None
                };
                sets.push("cover_url = ?");
                vals.push(safe.map(rusqlite::types::Value::Text).unwrap_or(rusqlite::types::Value::Null));
            }
            if let Some(v) = body.get("downloadable") {
                sets.push("downloadable = ?");
                vals.push(rusqlite::types::Value::Integer(if crate::ap::is_truthy(v) { 1 } else { 0 }));
            }
            if let Some(v) = body.get("link_spotify") {
                sets.push("link_spotify = ?");
                vals.push(platform_link(Some(v), &["spotify.com"]).map(rusqlite::types::Value::Text).unwrap_or(rusqlite::types::Value::Null));
            }
            if let Some(v) = body.get("link_youtube") {
                sets.push("link_youtube = ?");
                vals.push(
                    platform_link(Some(v), &["youtube.com", "youtu.be", "music.youtube.com"])
                        .map(rusqlite::types::Value::Text)
                        .unwrap_or(rusqlite::types::Value::Null),
                );
            }
            if let Some(v) = body.get("link_soundcloud") {
                sets.push("link_soundcloud = ?");
                vals.push(platform_link(Some(v), &["soundcloud.com"]).map(rusqlite::types::Value::Text).unwrap_or(rusqlite::types::Value::Null));
            }

            if sets.is_empty() {
                return Ok((StatusCode::BAD_REQUEST, json!({ "error": "Niks om te updaten" }), None));
            }
            vals.push(rusqlite::types::Value::Text(id.clone()));
            vals.push(rusqlite::types::Value::Text(site_id.clone()));
            let sql = format!("UPDATE audio_tracks SET {} WHERE id = ? AND site_id = ?", sets.join(", "));
            conn.execute(&sql, rusqlite::params_from_iter(vals))?;

            let mut fresh = conn.query_row(
                "SELECT t.id, t.title, t.artist, t.album, t.duration, t.cover_url, t.credit, t.license, m.storage_path
                 FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
                 WHERE t.id = ? AND t.site_id = ?",
                params![id, site_id],
                row_object,
            )?;
            let sp = fresh.remove("storage_path").and_then(|v| v.as_str().map(str::to_owned));
            let retag = if tags_changed {
                sp.map(|p| {
                    (
                        p,
                        AudioTags {
                            title: fresh.get("title").and_then(Value::as_str).map(str::to_owned),
                            artist: fresh.get("artist").and_then(Value::as_str).map(str::to_owned),
                            album: fresh.get("album").and_then(Value::as_str).map(str::to_owned),
                            copyright: fresh.get("credit").and_then(Value::as_str).map(str::to_owned),
                            comment: fresh.get("license").and_then(Value::as_str).map(str::to_owned),
                        },
                    )
                })
            } else {
                None
            };
            Ok((StatusCode::OK, json!({ "ok": true, "track": fresh }), retag))
        })
        .await;

    match res {
        Ok((s, v, retag)) => {
            if let Some((path, tags)) = retag {
                let _ = retag_mp3(Path::new(&path), &tags).await;
            }
            json_reply(s, v, &method, &hdrs)
        }
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/audio/api/{id}/cover`.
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
            conn.query_row("SELECT id, cover_url FROM audio_tracks WHERE id = ? AND site_id = ?", params![id_c, sid_c], row_object)
                .optional()
        })
        .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return json_reply(StatusCode::NOT_FOUND, json!({ "error": "Track niet gevonden" }), &method, &hdrs),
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
        let ext = ext_lower(field.file_name().unwrap_or(""));
        if !ALLOWED_COVER_EXT.contains(&ext.as_str()) {
            return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "Cover must be jpg/png/webp/gif" }), &method, &hdrs);
        }
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > MAX_COVER_BYTES {
                return json_reply(StatusCode::PAYLOAD_TOO_LARGE, json!({ "error": "Te groot (max 5 MB)" }), &method, &hdrs);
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
    let cd_c = cover_dir.clone();
    let raw_name = format!("{}{ext}", random::uuid_v4());
    let rn_c = raw_name.clone();
    let stored = match tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        fs::create_dir_all(&cd_c)?;
        fs::write(cd_c.join(&rn_c), &bytes)?;
        Ok(crate::thumbnails::to_webp(&cd_c, &rn_c))
    })
    .await
    {
        Ok(Ok(n)) => n,
        Ok(Err(e)) => return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs),
        Err(e) => return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs),
    };

    let new_url = format!("/media/audio-covers/{stored}");
    let url_c = new_url.clone();
    let id_c2 = id.clone();
    let sid_c2 = site_id.clone();
    match state
        .db
        .run(move |conn| conn.execute("UPDATE audio_tracks SET cover_url = ? WHERE id = ? AND site_id = ?", params![url_c, id_c2, sid_c2]))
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
            let _ = fs::remove_file(cover_dir.join(&stored));
            json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs)
        }
    }
}

/// `POST /admin/audio/api/{id}/replace-audio`.
pub async fn api_replace_audio(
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
        return json_reply(StatusCode::NOT_FOUND, json!({ "ok": false, "error": "Site required" }), &method, &hdrs);
    };
    let sid_c = site_id.clone();
    let id_c = id.clone();
    let track = match state
        .db
        .run(move |conn| {
            conn.query_row(
                "SELECT id, media_id FROM audio_tracks WHERE id = ? AND site_id = ?",
                params![id_c, sid_c],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
        })
        .await
    {
        Ok(Some(t)) => t,
        Ok(None) => return json_reply(StatusCode::NOT_FOUND, json!({ "ok": false, "error": "Track niet gevonden" }), &method, &hdrs),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    let req = Request::from_parts(parts, raw_body);
    let mut mp = match Multipart::from_request(req, &state).await {
        Ok(m) => m,
        Err(e) => return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": e.to_string() }), &method, &hdrs),
    };
    let mut picked: Option<(String, Vec<u8>)> = None;
    while let Ok(Some(mut field)) = mp.next_field().await {
        if field.name() != Some("audio") || field.file_name().is_none() {
            continue;
        }
        let ext = ext_lower(field.file_name().unwrap_or(""));
        if !ALLOWED_AUDIO_EXT.contains(&ext.as_str()) {
            return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": format!("Unsupported audio type: {ext}") }), &method, &hdrs);
        }
        let limit = audio_limit_for(&ext);
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > limit {
                return json_reply(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    json!({ "ok": false, "error": format!("Te groot (max {}MB voor {})", limit / 1024 / 1024, if ext.is_empty() { "dit type" } else { &ext }) }),
                    &method,
                    &hdrs,
                );
            }
            buf.extend_from_slice(&chunk);
        }
        if !buf.is_empty() {
            picked = Some((ext, buf));
            break;
        }
    }
    let Some((ext, bytes)) = picked else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": "Geen bestand" }), &method, &hdrs);
    };

    let audio_dir = state.cfg.audio_path.clone();
    let stem = random::uuid_v4();
    let temp_path = audio_dir.join(format!("{stem}{ext}"));
    if let Err(e) = fs::create_dir_all(&audio_dir).and_then(|()| fs::write(&temp_path, &bytes)) {
        return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "ok": false, "error": e.to_string() }), &method, &hdrs);
    }

    let transcoded = match transcode_to_mp3(&temp_path, &audio_dir, &stem, &AudioTags::default()).await {
        Ok(t) => t,
        Err(e) => {
            let _ = fs::remove_file(&temp_path);
            return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "ok": false, "error": format!("Conversie mislukt: {e}") }), &method, &hdrs);
        }
    };

    let new_media_id = random::uuid_v4();
    let tr_name = transcoded.filename.clone();
    let tr_mime = transcoded.mime_type;
    let tr_size = transcoded.size;
    let tr_path = transcoded.path.to_string_lossy().into_owned();
    let dur = transcoded.duration_sec.filter(|&d| d > 0);
    let (track_id, old_media_id) = track;

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Option<String>> {
            conn.execute(
                "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)",
                params![new_media_id, site_id, tr_name, tr_mime, tr_size as i64, tr_path],
            )?;
            conn.execute("UPDATE audio_tracks SET media_id = ? WHERE id = ? AND site_id = ?", params![new_media_id, track_id, site_id])?;
            if let Some(d) = dur {
                conn.execute("UPDATE audio_tracks SET duration = ? WHERE id = ?", params![d, track_id])?;
            }
            let mut old_path = None;
            if let Some(old_mid) = old_media_id
                && old_mid != new_media_id
            {
                old_path = conn
                    .query_row("SELECT storage_path FROM media WHERE id = ?", [&old_mid], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten();
                let _ = conn.execute("DELETE FROM media WHERE id = ?", [old_mid]);
            }
            Ok(old_path)
        })
        .await;

    match res {
        Ok(old_path) => {
            if let Some(op) = old_path {
                let _ = fs::remove_file(op);
            }
            json_reply(
                StatusCode::OK,
                json!({ "ok": true, "stream_url": audio_url(&transcoded.filename), "duration": dur }),
                &method,
                &hdrs,
            )
        }
        Err(e) => json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "ok": false, "error": e.to_string() }), &method, &hdrs),
    }
}
