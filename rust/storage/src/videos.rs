//! Eigen video's in de tekst van een post (`VideoStore.js`, shaer-3y5a.1): de
//! tag, de rij in `videos`, en wat een andere server erover hoort. Wie erbij
//! mag en het omzetten staan in `klonkt_core::video_store`.
//!
//! In de tekst staat een gewone `<video src="/media/video/<id>.mp4">`. Het
//! bestand ligt in `VIDEO_PATH`, buiten de openbare mediamap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::row::row_object;

/// Een video-id: een uuid v4 zoals `uuid()` hem maakt.
pub const ID: &str = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";

/// `FILE`: de twee bestanden die `/media/video/:file` kent.
pub static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^({ID})\.mp4(\.poster\.jpg)?$")).unwrap());

/// `TAG`: een video uit de webeditor, met zijn sluittag als die er is.
pub static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"<video(?-u:\b)[^>]*(?-u:\b)src="/media/video/({ID})\.mp4"[^>]*>(?:[\s\S]*?</video>)?"#)).unwrap()
});

pub fn video_url(id: &str) -> String {
    format!("/media/video/{id}.mp4")
}

pub fn poster_url(id: &str) -> String {
    format!("{}.poster.jpg", video_url(id))
}

/// `getVideo(id)`.
pub fn get_video(conn: &Connection, id: &str) -> rusqlite::Result<Option<Map<String, Value>>> {
    conn.query_row("SELECT * FROM videos WHERE id = ?", [id], row_object).optional()
}

/// `videoIdsIn(html)`: de video's in deze tekst, elk een keer.
pub fn video_ids_in(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in TAG.captures_iter(html) {
        if !out.iter().any(|x| x == &c[1]) {
            out.push(c[1].to_owned());
        }
    }
    out
}

// ── Waar de bestanden staan ───────────────────────────────────────

/// De map met video's per database. Node las `VIDEO_ROOT` uit de omgeving;
/// hier hoort hij bij de configuratie, en die kent een `Connection` niet. Een
/// `AppState` meldt hem bij het starten aan, zodat ook `buildNote` hem vindt.
static ROOTS: LazyLock<Mutex<HashMap<PathBuf, PathBuf>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(db: &Path) -> PathBuf {
    std::fs::canonicalize(db).unwrap_or_else(|_| db.to_path_buf())
}

/// De map met video's voor de database op `db`.
pub fn register_root(db: &Path, video_root: &Path) {
    let root = std::path::absolute(video_root).unwrap_or_else(|_| video_root.to_path_buf());
    ROOTS.lock().unwrap_or_else(|e| e.into_inner()).insert(key(db), root);
}

/// De map met video's van deze database, als een server hem aanmeldde.
pub fn root_for(conn: &Connection) -> Option<PathBuf> {
    let db = conn.path().filter(|p| !p.is_empty())?;
    ROOTS.lock().unwrap_or_else(|e| e.into_inner()).get(&key(Path::new(db))).cloned()
}

// ── Als bijlage ───────────────────────────────────────────────────

/// Een video als AP-bijlage, met wat een andere server er graag bij weet.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoAttachment {
    pub url: String,
    pub poster: Option<String>,
    pub duration: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// `row?.x || null` voor een getal uit de rij.
fn positive(row: Option<&Map<String, Value>>, key: &str) -> Option<f64> {
    row.and_then(|r| r.get(key)).and_then(Value::as_f64).filter(|n| *n != 0.0 && !n.is_nan())
}

/// `videoAttachments(html)`: wat nog omgezet wordt of mislukte gaat niet mee;
/// een video uit een teruggezet archief heeft geen rij en is er gewoon.
pub fn video_attachments(conn: &Connection, html: &str) -> rusqlite::Result<Vec<VideoAttachment>> {
    let ids = video_ids_in(html);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let root = root_for(conn);
    let mut out = Vec::new();
    for id in ids {
        let row = get_video(conn, &id)?;
        if row.as_ref().is_some_and(|r| r.get("status").and_then(Value::as_str) != Some("ready")) {
            continue;
        }
        let poster_on_disk = root.as_ref().is_some_and(|r| r.join(format!("{id}.mp4.poster.jpg")).exists());
        out.push(VideoAttachment {
            url: video_url(&id),
            poster: poster_on_disk.then(|| poster_url(&id)),
            duration: positive(row.as_ref(), "duration"),
            width: positive(row.as_ref(), "width").map(|n| n as i64),
            height: positive(row.as_ref(), "height").map(|n| n as i64),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    const B: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

    #[test]
    fn de_tag_en_de_ids() {
        let html = format!(
            r#"<p>x</p><video controls src="/media/video/{A}.mp4"></video><video poster="/media/video/{B}.mp4.poster.jpg" src="/media/video/{B}.mp4"><video src="/media/video/{A}.mp4">"#
        );
        assert_eq!(video_ids_in(&html), [A, B]);
        assert!(video_ids_in(r#"<video src="/media/video/kapot.mp4"></video><videos src="/media/video/x.mp4">"#).is_empty());
        assert_eq!(TAG.replace_all(&html, "|"), "<p>x</p>|||");
        assert!(FILE.is_match(&format!("{A}.mp4.poster.jpg")) && !FILE.is_match(&format!("{A}.upload")));
    }
}
