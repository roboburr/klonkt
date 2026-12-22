//! Afpeellijsten, albums en mixtapes (`src/services/PlaylistService.js`).

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::ap::music::KINDS;
use klonkt_storage::row::row_object;
use crate::{js, random};

fn norm_datum(v: Option<&Value>) -> Option<String> {
    let s = v.map(js::to_js_string).unwrap_or_default();
    let s = js::trim(&s);
    if s.len() != 10 {
        return None;
    }
    let bytes = s.as_bytes();
    if !(bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit))
    {
        return None;
    }
    let d: jiff::civil::Date = s.parse().ok()?;
    let formatted = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
    (formatted == s).then_some(formatted)
}

fn norm_mbid(v: Option<&Value>) -> Option<String> {
    let s = v.map(js::to_js_string).unwrap_or_default();
    let s = js::trim(&s).to_ascii_lowercase();
    crate::ap::is_mbid(&s).then_some(s)
}

pub fn norm_kind(v: Option<&Value>) -> &'static str {
    let raw = v.map(js::to_js_string).unwrap_or_default();
    let low = js::trim(&raw).to_ascii_lowercase();
    match low.as_str() {
        "playlist" => KINDS[1],
        "mixtape" => KINDS[2],
        _ => KINDS[0],
    }
}

pub fn is_uitgave(kind: Option<&Value>) -> bool {
    norm_kind(kind) == "album"
}

pub fn normalize_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_lowercase() || low.is_ascii_digit() {
            out.push(low);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out.chars().take(80).collect()
}

pub fn generate_id(conn: &Connection, site_id: &str, title: &str) -> rusqlite::Result<String> {
    let mut base = normalize_id(title);
    if base.is_empty() {
        let hex = random::hex::<4>();
        base = format!("playlist-{}", &hex[..6]);
    }
    let mut id = base.clone();
    let mut i = 2u32;
    let mut stmt = conn.prepare("SELECT 1 FROM playlists WHERE site_id = ? AND id = ?")?;
    while stmt.query_row([site_id, &id], |_| Ok(())).optional()?.is_some() {
        id = format!("{base}-{i}");
        i += 1;
    }
    Ok(id)
}

pub fn list(conn: &Connection, site_id: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.title, p.artist, p.year, p.cover_url, p.kind,
                p.release_date, p.mb_release_id,
                p.created_at, p.updated_at,
                (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = p.id) AS track_count
         FROM playlists p
         WHERE p.site_id = ?
         ORDER BY p.updated_at DESC",
    )?;
    let rows = stmt.query_map([site_id], row_object)?;
    let mut out = Vec::new();
    for r in rows {
        let r = r?;
        let kind = norm_kind(r.get("kind"));
        out.push(json!({
            "id": r.get("id").cloned().unwrap_or(Value::Null),
            "title": r.get("title").cloned().unwrap_or(Value::Null),
            "artist": r.get("artist").and_then(|v| v.as_str()).unwrap_or(""),
            "year": r.get("year").and_then(|v| v.as_i64()).unwrap_or(0),
            "cover": r.get("cover_url").and_then(|v| v.as_str()).unwrap_or(""),
            "kind": kind,
            "release_date": r.get("release_date").and_then(|v| v.as_str()).unwrap_or(""),
            "mb_release_id": r.get("mb_release_id").and_then(|v| v.as_str()).unwrap_or(""),
            "track_count": r.get("track_count").and_then(|v| v.as_i64()).unwrap_or(0),
            "created_at": r.get("created_at").cloned().unwrap_or(Value::Null),
            "updated_at": r.get("updated_at").cloned().unwrap_or(Value::Null),
        }));
    }
    Ok(out)
}

pub fn get(conn: &Connection, site_id: &str, raw_id: &str, url_for: Option<&dyn Fn(&str) -> String>) -> rusqlite::Result<Option<Value>> {
    let id = normalize_id(raw_id);
    if id.is_empty() {
        return Ok(None);
    }
    let Some(p) = conn
        .query_row(
            "SELECT id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at
             FROM playlists WHERE site_id = ? AND id = ?",
            [site_id, &id],
            row_object,
        )
        .optional()?
    else {
        return Ok(None);
    };

    let p_artist = p.get("artist").and_then(|v| v.as_str()).unwrap_or("").to_owned();
    let p_cover = p.get("cover_url").and_then(|v| v.as_str()).unwrap_or("").to_owned();
    let kind_val = p.get("kind");
    let kind = norm_kind(kind_val);
    let uitgave = kind == "album";

    let mut stmt = conn.prepare(
        "SELECT t.id, t.title, t.artist, t.duration, t.cover_url,
                t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
         FROM playlist_tracks pt
         JOIN audio_tracks t ON t.id = pt.track_id
         LEFT JOIN media m ON m.id = t.media_id
         WHERE pt.playlist_id = ?
         ORDER BY pt.position ASC",
    )?;
    let rows = stmt.query_map([&id], row_object)?;
    let mut mapped = Vec::new();
    let mut fallback_cover = String::new();
    for r in rows {
        let r = r?;
        let t_artist = r
            .get("artist")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&p_artist);
        let t_cover = r
            .get("cover_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&p_cover);
        if fallback_cover.is_empty() && !t_cover.is_empty() {
            fallback_cover = t_cover.to_owned();
        }
        let filename = r.get("filename").and_then(|v| v.as_str()).unwrap_or("");
        let url = if !filename.is_empty() {
            url_for.map(|f| f(filename)).unwrap_or_default()
        } else {
            String::new()
        };
        mapped.push(json!({
            "id": r.get("id").cloned().unwrap_or(Value::Null),
            "title": r.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("Untitled"),
            "artist": t_artist,
            "cover": t_cover,
            "duration": r.get("duration").and_then(|v| v.as_i64()).unwrap_or(0),
            "link_spotify": r.get("link_spotify").and_then(|v| v.as_str()).unwrap_or(""),
            "link_youtube": r.get("link_youtube").and_then(|v| v.as_str()).unwrap_or(""),
            "link_soundcloud": r.get("link_soundcloud").and_then(|v| v.as_str()).unwrap_or(""),
            "url": url,
        }));
    }

    let cover = if !p_cover.is_empty() { p_cover } else { fallback_cover };
    Ok(Some(json!({
        "id": p.get("id").cloned().unwrap_or(Value::Null),
        "title": p.get("title").cloned().unwrap_or(Value::Null),
        "artist": p_artist,
        "year": p.get("year").and_then(|v| v.as_i64()).unwrap_or(0),
        "cover": cover,
        "kind": kind,
        "created_at": p.get("created_at").cloned().unwrap_or(Value::Null),
        "release_date": if uitgave { p.get("release_date").and_then(|v| v.as_str()).unwrap_or("") } else { "" },
        "mb_release_id": if uitgave { p.get("mb_release_id").and_then(|v| v.as_str()).unwrap_or("") } else { "" },
        "tracks": mapped,
    })))
}

fn write_tracks(conn: &Connection, playlist_id: &str, site_id: &str, tracks: Option<&Value>) -> rusqlite::Result<()> {
    let Some(Value::Array(arr)) = tracks else { return Ok(()) };
    let ids: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let mut valid = HashSet::new();
    let mut check = conn.prepare("SELECT 1 FROM audio_tracks WHERE site_id = ? AND id = ?")?;
    for tid in &ids {
        if check.query_row([site_id, tid], |_| Ok(())).optional()?.is_some() {
            valid.insert(tid.clone());
        }
    }
    let mut ins = conn.prepare("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)")?;
    let mut pos = 0i64;
    let mut seen = HashSet::new();
    for tid in &ids {
        if !valid.contains(tid) || !seen.insert(tid.clone()) {
            continue;
        }
        ins.execute(params![playlist_id, tid, pos])?;
        pos += 1;
    }
    Ok(())
}

pub fn create(conn: &Connection, site_id: &str, data: &Value) -> rusqlite::Result<Option<String>> {
    let title = data.get("title").map(js::to_js_string).unwrap_or_default();
    let title = js::trim(&title);
    if title.is_empty() {
        return Ok(None);
    }
    let id = generate_id(conn, site_id, title)?;
    let now = js::iso(jiff::Timestamp::now()).unwrap_or_default();
    let kind = norm_kind(data.get("kind"));
    let uitgave = kind == "album";
    let artist_raw = data.get("artist").map(js::to_js_string).unwrap_or_default();
    let artist = (!js::trim(&artist_raw).is_empty()).then(|| js::trim(&artist_raw).to_owned());
    let year = data
        .get("year")
        .map(js::json_to_number)
        .filter(|y| y.is_finite() && *y > 0.0)
        .map(|y| y as i64);
    let cover_raw = data.get("cover").map(js::to_js_string).unwrap_or_default();
    let cover = (!js::trim(&cover_raw).is_empty()).then(|| js::trim(&cover_raw).to_owned());
    let release_date = if uitgave { norm_datum(data.get("release_date")) } else { None };
    let mb_release = if uitgave { norm_mbid(data.get("mb_release_id")) } else { None };

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let run = (|| -> rusqlite::Result<()> {
        conn.execute(
            "INSERT INTO playlists (id, site_id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![id, site_id, title, artist, year, cover, kind, release_date, mb_release, now, now],
        )?;
        write_tracks(conn, &id, site_id, data.get("tracks"))?;
        Ok(())
    })();
    match run {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(Some(id))
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub fn update(conn: &Connection, site_id: &str, raw_id: &str, data: &Value) -> rusqlite::Result<bool> {
    let id = normalize_id(raw_id);
    if id.is_empty() {
        return Ok(false);
    }
    let Some(existing_kind) = conn
        .query_row("SELECT kind FROM playlists WHERE site_id = ? AND id = ?", [site_id, &id], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
    else {
        return Ok(false);
    };
    let Some(obj) = data.as_object() else {
        return Ok(false);
    };
    let nieuw_kind = if let Some(k) = obj.get("kind") {
        norm_kind(Some(k))
    } else {
        let ek = existing_kind.map(Value::String);
        norm_kind(ek.as_ref())
    };

    let mut sets: Vec<&'static str> = Vec::new();
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(v) = obj.get("title") {
        let t = v.as_str().map(js::trim).unwrap_or_default();
        let owned = if v.is_string() { t.to_owned() } else { js::trim(&js::to_js_string(v)).to_owned() };
        if owned.is_empty() {
            return Ok(false);
        }
        sets.push("title = ?");
        vals.push(owned.into());
    }
    if let Some(v) = obj.get("artist") {
        let s = js::trim(&js::to_js_string(v)).to_owned();
        sets.push("artist = ?");
        vals.push(if s.is_empty() { rusqlite::types::Value::Null } else { s.into() });
    }
    if let Some(v) = obj.get("year") {
        let y = js::json_to_number(v);
        sets.push("year = ?");
        vals.push(if y.is_finite() && y > 0.0 {
            rusqlite::types::Value::Integer(y as i64)
        } else {
            rusqlite::types::Value::Null
        });
    }
    if let Some(v) = obj.get("cover") {
        let s = js::trim(&js::to_js_string(v)).to_owned();
        sets.push("cover_url = ?");
        vals.push(if s.is_empty() { rusqlite::types::Value::Null } else { s.into() });
    }
    if obj.contains_key("kind") {
        sets.push("kind = ?");
        vals.push(nieuw_kind.to_owned().into());
    }
    if nieuw_kind != "album" {
        sets.push("release_date = ?");
        vals.push(rusqlite::types::Value::Null);
        sets.push("mb_release_id = ?");
        vals.push(rusqlite::types::Value::Null);
    } else {
        if let Some(v) = obj.get("release_date") {
            sets.push("release_date = ?");
            vals.push(norm_datum(Some(v)).map(Into::into).unwrap_or(rusqlite::types::Value::Null));
        }
        if let Some(v) = obj.get("mb_release_id") {
            sets.push("mb_release_id = ?");
            vals.push(norm_mbid(Some(v)).map(Into::into).unwrap_or(rusqlite::types::Value::Null));
        }
    }
    let now = js::iso(jiff::Timestamp::now()).unwrap_or_default();
    sets.push("updated_at = ?");
    vals.push(now.into());
    vals.push(id.clone().into());
    vals.push(site_id.to_owned().into());

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let run = (|| -> rusqlite::Result<()> {
        if sets.len() > 1 {
            let sql = format!("UPDATE playlists SET {} WHERE id = ? AND site_id = ?", sets.join(", "));
            conn.execute(&sql, rusqlite::params_from_iter(vals))?;
        }
        if let Some(tr) = obj.get("tracks") {
            conn.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?", [&id])?;
            write_tracks(conn, &id, site_id, Some(tr))?;
        }
        Ok(())
    })();
    match run {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(true)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub fn delete(conn: &Connection, site_id: &str, raw_id: &str) -> rusqlite::Result<bool> {
    let id = normalize_id(raw_id);
    if id.is_empty() {
        return Ok(false);
    }
    let ch = conn.execute("DELETE FROM playlists WHERE site_id = ? AND id = ?", [site_id, &id])?;
    Ok(ch > 0)
}
