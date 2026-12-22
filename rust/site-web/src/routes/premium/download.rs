//! Een nummer voor een e-mailadres (routes/download.js), alleen met audio:
//!
//! - `GET /downloads`: de nummers die te downloaden zijn;
//! - `GET /download/:id`: het formulier voor één nummer;
//! - `POST /download/:id`: het adres op de lijst (bron `download`, meteen
//!   bevestigd) en het nummer vrij in de sessie, een kwartier lang;
//! - `GET /download/:id/bestand`: het bestand, alleen binnen dat kwartier.
//!
//! Staat er een gepubliceerd bericht met de slug `downloads`, dan hoort de
//! lijst daarbij, en krijgt hij de navigatie naar het nieuwere en oudere
//! bericht, zoals een gewone post.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::subscribers::{self, Added};
use super::{body_email, fan_email, field_string, finish, premium_site, run};
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::page_data;
use crate::render::{PageRequest, render_page, row_object};

/// Hoe lang een nummer na het achterlaten van een adres te downloaden is.
const GRACE_MS: f64 = 15.0 * 60.0 * 1000.0;

/// `dlTrack(siteId, id)`: een nummer van de site dat te downloaden is, met
/// zijn bestand.
fn dl_track(conn: &Connection, site: &Value, id: &str) -> rusqlite::Result<Option<Map<String, Value>>> {
    let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    conn.query_row(
        "SELECT t.id, t.title, t.artist, t.cover_url, m.storage_path, m.filename
           FROM audio_tracks t JOIN media m ON m.id = t.media_id
          WHERE t.id = ? AND t.site_id = ? AND t.downloadable = 1",
        rusqlite::params![id, site_id],
        row_object,
    )
    .optional()
}

/// `path.extname(p)` van Node (posix): de laatste punt en wat erna komt,
/// niet als de naam met die punt begint.
fn extname(p: &str) -> &str {
    let base = &p[p.rfind('/').map_or(0, |i| i + 1)..];
    let bytes = base.as_bytes();
    let (mut start_dot, mut pre_dot_state) = (None, 0);
    for i in (0..bytes.len()).rev() {
        if bytes[i] == b'.' {
            if start_dot.is_none() {
                start_dot = Some(i);
            } else if pre_dot_state != 1 {
                pre_dot_state = 1;
            }
        } else if start_dot.is_some() {
            pre_dot_state = -1;
        }
    }
    match start_dot {
        None => "",
        Some(_) if pre_dot_state == 0 => "",
        Some(d) if pre_dot_state == 1 && d == bytes.len() - 1 && d == 1 => "",
        Some(d) => &base[d..],
    }
}

/// `safeName(title, file)`: de naam van het bestand bij de download, alleen
/// met letters, cijfers, spatie, `_`, `.` en `-`, en de extensie van het
/// bestand.
fn safe_name(title: Option<&Value>, file: &str) -> String {
    let ext = extname(file).to_lowercase();
    let ext = if ext.is_empty() { ".mp3".to_owned() } else { ext };
    let title = match title.filter(|t| crate::ap::is_truthy(t)) {
        Some(t) => crate::js::to_js_string(t),
        None => "track".into(),
    };
    let kept: String = title.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '.' | '-')).collect();
    let base = crate::js::trim(&kept);
    let base = &base[..base.len().min(80)];
    format!("{}{ext}", if base.is_empty() { "track" } else { base })
}

/// Het type bij een extensie (`MIME[ext]`).
fn mime(ext: &str) -> &'static str {
    match ext {
        ".mp3" => "audio/mpeg",
        ".wav" => "audio/wav",
        ".flac" => "audio/flac",
        ".m4a" => "audio/mp4",
        ".ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

/// `GET /downloads`.
pub async fn list(state: &AppState, page: &PageRequest) -> Option<Response> {
    run(state, page, |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
        let mut stmt = conn.prepare(
            "SELECT id, title, artist, cover_url FROM audio_tracks
              WHERE site_id = ? AND downloadable = 1 ORDER BY position ASC, created_at ASC",
        )?;
        let tracks = stmt.query_map([&site_id], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
        // `downloadsPostNav`: een fout hier is geen navigatie, zoals in Node.
        let post = conn
            .query_row(
                "SELECT id, slug, pinned FROM posts WHERE site_id = ? AND slug = 'downloads' AND status = 'published'",
                [&site_id],
                row_object,
            )
            .optional()?;
        let (newer, older) = match post {
            Some(post) => crate::routes::posts::post_neighbors(conn, &site, &Value::Object(post)).unwrap_or((Value::Null, Value::Null)),
            None => (Value::Null, Value::Null),
        };
        let data = page_data! {
            "pageTitle": format!("Downloads — {}", super::or_empty(site.get("title"))),
            "bodyClass": "on-downloads on-special",
            "dlTracks": Value::Array(tracks.into_iter().map(Value::Object).collect()),
            "newerPost": newer,
            "olderPost": older,
        };
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/downloads", data)?))
    })
    .await
}

/// De gegevens van `pages/download` voor een nummer.
fn download_data(track: &Map<String, Value>) -> Map<String, Value> {
    page_data! {
        "pageTitle": format!("{} — download", field_string(track.get("title"))),
        "bodyClass": "on-download",
    }
}

/// `GET /download/:id`.
pub async fn capture(state: &AppState, page: &PageRequest, id: String) -> Option<Response> {
    run(state, page, move |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let Some(track) = dl_track(conn, &site, &id)? else { return Ok(None) };
        let mut data = download_data(&track);
        data.insert("dlState".into(), "form".into());
        data.insert("dlTrack".into(), Value::Object(track));
        data.insert("dlPrefill".into(), fan_email(p).into());
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/download", data)?))
    })
    .await
}

/// `POST /download/:id`: het adres op de lijst, en het nummer vrij.
pub async fn unlock(state: &AppState, page: &PageRequest, id: String) -> Option<Response> {
    let body = page.body.clone();
    run(state, page, move |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let Some(track) = dl_track(conn, &site, &id)? else { return Ok(None) };
        // Een `email` die geen tekst is: de TypeError van Node, de foutpagina.
        let email = body_email(&body)?;
        let added = subscribers::add(conn, site.get("id").unwrap_or(&Value::Null), &email, "download", false)?;
        let mut data = download_data(&track);
        if let Added::Failed(error) = added {
            data.insert("dlState".into(), "form".into());
            data.insert("dlTrack".into(), Value::Object(track));
            data.insert("dlPrefill".into(), email.into());
            let msg = if error == "invalid_email" { "Controleer je e-mailadres." } else { "Er ging iets mis." };
            data.insert("dlError".into(), msg.into());
            return Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/download", data)?));
        }
        // Het nummer vrij in de sessie, met de tijd van nu.
        if let Some(session) = p.session.as_ref() {
            let mut dl = match session.get("dl").filter(|v| crate::ap::is_truthy(v)) {
                Some(Value::Object(m)) => m,
                _ => Map::new(),
            };
            dl.insert(field_string(track.get("id")), json!(jiff::Timestamp::now().as_millisecond()));
            session.set("dl", Value::Object(dl));
        }
        // De auto-start hoort alleen bij `ready`: op het formulier zou hij de
        // vraag om een adres omzeilen.
        let mut ready = page_data! { "pageJs": "download" };
        ready.extend(data);
        ready.insert("dlState".into(), "ready".into());
        ready.insert("dlTrack".into(), Value::Object(track));
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/download", ready)?))
    })
    .await
}

/// Wat `GET /download/:id/bestand` moet sturen.
enum Serve {
    Reply(Reply),
    File { path: PathBuf, name: String, mime: &'static str },
}

/// `GET /download/:id/bestand`: het bestand, als er net een adres is
/// achtergelaten.
pub async fn file(state: &AppState, page: &PageRequest, id: String) -> Option<Response> {
    let (st, p) = (state.clone(), page.clone());
    let result = state
        .db
        .run(move |conn| {
            let Some(site) = premium_site(conn, &st)? else { return Ok(None) };
            let Some(track) = dl_track(conn, &site, &id)? else { return Ok(None) };
            Ok(Some(serve(&st.cfg.audio_path, &p, &track)))
        })
        .await;
    let serve = match result.transpose()? {
        Ok(s) => s,
        Err(e) => return Some(finish(state, page, Err(e))),
    };
    let (path, name, mime) = match serve {
        Serve::Reply(r) => return Some(r.finish(&page.method, &page.headers)),
        Serve::File { path, name, mime } => (path, name, mime),
    };
    let read = tokio::task::spawn_blocking(move || std::fs::read(path)).await;
    let bytes = match read {
        Ok(Ok(b)) => b,
        // Weg tussen de stat en het lezen: zoals een stat die mislukt.
        Ok(Err(_)) => return Some(not_found().finish(&page.method, &page.headers)),
        Err(e) => return Some(finish(state, page, Err(DbError::Join(e.to_string())))),
    };
    // `Content-Disposition` zoals Node hem schreef: een teken boven U+00FF
    // liet `setHeader` gooien.
    let Some(disposition) = latin1_header(&format!("attachment; filename=\"{name}\"")) else {
        let e = DbError::Js("TypeError [ERR_INVALID_CHAR]: Invalid character in header content [\"Content-Disposition\"]".into());
        return Some(finish(state, page, Err(e)));
    };
    // Gestroomd in Node (`createReadStream().pipe(res)`): geen ETag, geen
    // charset; HEAD krijgt dezelfde headers zonder body.
    let mut res = Response::new(Body::from(bytes.clone()));
    let headers = res.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(CONTENT_LENGTH, HeaderValue::from(bytes.len()));
    headers.insert(CONTENT_DISPOSITION, disposition);
    Some(res)
}

/// De kant van `file` in de databasetaak: de sessie, het pad, de stat.
fn serve(audio_path: &Path, page: &PageRequest, track: &Map<String, Value>) -> Serve {
    let key = field_string(track.get("id"));
    let ts = page.session.as_ref().and_then(|s| s.get("dl")).and_then(|dl| dl.get(&key).cloned()).unwrap_or(Value::Null);
    let now = jiff::Timestamp::now().as_millisecond() as f64;
    // `!ts || Date.now() - ts > GRACE_MS`; een tijd die geen getal is, is NaN
    // en dus niet te oud.
    if !crate::ap::is_truthy(&ts) || now - crate::js::json_to_number(&ts) > GRACE_MS {
        return Serve::Reply(Reply::new().status(StatusCode::FORBIDDEN).send("Laat eerst je e-mailadres achter om te downloaden."));
    }
    // Het bestand is de kale bestandsnaam (`storage_path` is een absoluut pad,
    // en dat valt door de controle op slashes), zoals bij /audio/stream.
    let sp = match track.get("filename") {
        Some(v) if crate::ap::is_truthy(v) => crate::js::to_js_string(v),
        _ => return Serve::Reply(Reply::new().status(StatusCode::BAD_REQUEST).send("Bad path")),
    };
    if sp.contains('/') || sp.contains('\\') || sp.contains("..") || sp == "." {
        return Serve::Reply(Reply::new().status(StatusCode::BAD_REQUEST).send("Bad path"));
    }
    let dir = std::path::absolute(audio_path).unwrap_or_else(|_| audio_path.to_owned());
    let path = dir.join(&sp);
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => {}
        _ => return Serve::Reply(not_found()),
    }
    let ext = extname(&sp).to_lowercase();
    Serve::File { path, name: safe_name(track.get("title"), &sp), mime: mime(&ext) }
}

fn not_found() -> Reply {
    Reply::new().status(StatusCode::NOT_FOUND).send("Bestand niet gevonden")
}

/// Een header zoals Node hem schreef: elk teken als één byte (latin1), en
/// niets boven U+00FF.
fn latin1_header(s: &str) -> Option<HeaderValue> {
    let bytes: Option<Vec<u8>> = s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    HeaderValue::from_bytes(&bytes?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extname_zoals_node() {
        for (p, ext) in [
            ("a.mp3", ".mp3"),
            (".mp3", ""),
            ("..mp3", ".mp3"),
            ("a..", "."),
            ("..", ""),
            (".", ""),
            ("a", ""),
            ("x.a.b", ".b"),
            ("a.b..", "."),
            ("dir/a.Flac", ".Flac"),
        ] {
            assert_eq!(extname(p), ext, "{p}");
        }
    }

    #[test]
    fn een_veilige_naam_voor_de_download() {
        assert_eq!(safe_name(Some(&json!("Één <nummer>/2")), "x.FLAC"), "n nummer2.flac");
        assert_eq!(safe_name(Some(&json!("€€€")), "x"), "track.mp3");
        assert_eq!(safe_name(None, "x.wav"), "track.wav");
        assert_eq!(safe_name(Some(&json!("a".repeat(100))), "x.ogg"), format!("{}.ogg", "a".repeat(80)));
        assert_eq!(safe_name(Some(&json!("  a  ")), "x.m4a"), "a.m4a");
    }
}
