//! `MusicMeta.build(base, site, post)` uit services/MusicMeta.js: de
//! schema.org-gegevens (MusicRecording of MusicAlbum) van een post met
//! gehoste audio, als JSON-LD voor de pagina.
//!
//! Alleen tracks met een bestand (`media_id`) tellen, zoals bij
//! `hasPlayableAudio`. De `url` wijst naar de postpagina met de speler; een
//! bestands-URL komt er nooit in.
//!
//! De pagina schrijft het object met JSON.stringify, dus de volgorde van de
//! sleutels is die van Node: `@context` en `datePublished` komen als laatste.

use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::ap::music::{range_error, sql_json, sql_truthy};
use crate::js;
use crate::row::JsRow;

/// `COLS`.
const COLS: &str = "title, album, duration, credit, license, cover_url, media_id";

static ANY_SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):").unwrap());
static TRACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
static ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
static PLAYLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[playlist:([A-Za-z0-9_-]+)\]\]").unwrap());

/// De TypeError die Node gooide.
fn type_error(msg: &str) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(format!("TypeError: {msg}").into())
}

/// `isoDuration(sec)`: een ISO-8601-duur (`PT3M20S`) uit seconden, of niets
/// bij nul, negatief of onleesbaar. `parseInt`, dus `"3:20"` is drie seconden.
fn iso_duration(sec: &rusqlite::types::Value) -> Option<String> {
    let n = js::parse_int(&js::to_js_string(&sql_json(sec)));
    if n.is_nan() || n == 0.0 || n < 0.0 {
        return None;
    }
    Some(format!("PT{}M{}S", js::number_to_string((n / 60.0).floor()), js::number_to_string(n % 60.0)))
}

/// `absUrl(base, u)`: een absolute URL laten staan, een pad achter de basis
/// zetten. Wat geen tekst is en niet met http begint, had in Node geen
/// `startsWith`: een TypeError.
fn abs_url(base: &str, u: &Value) -> rusqlite::Result<Option<Value>> {
    if !is_truthy(u) {
        return Ok(None);
    }
    let s = js::to_js_string(u);
    let http = s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("http:"))
        || s.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("https:"));
    if http {
        return Ok(Some(u.clone()));
    }
    let Value::String(s) = u else { return Err(type_error("u.startsWith is not a function")) };
    Ok(Some(json!(format!("{base}{}{s}", if s.starts_with('/') { "" } else { "/" }))))
}

/// `resolveTracks(site, content)`: de gehoste tracks achter de
/// [[track]]-, [[album]]- en [[playlist]]-codes, in die volgorde en zonder
/// ontdubbelen. Een fout stopt het zoeken; wat er al was, blijft.
fn resolve_tracks(conn: &Connection, site: &Value, content: &str) -> Vec<JsRow> {
    let mut tracks = Vec::new();
    let mut attempt = || -> rusqlite::Result<()> {
        for c in TRACK.captures_iter(content) {
            let mut stmt = conn.prepare(&format!("SELECT {COLS} FROM audio_tracks WHERE id = ?"))?;
            let mut rows = stmt.query([&c[1]])?;
            if let Some(r) = rows.next()? {
                let r = JsRow::from_row(r)?;
                if r.truthy("media_id") {
                    tracks.push(r);
                }
            }
        }
        for c in ALBUM.captures_iter(content) {
            // `site.id` dat er niet is, is `undefined`: dat bindt better-sqlite3 als NULL.
            let site_id = site.get("id").map_or(Ok(rusqlite::types::Value::Null), crate::db::bind_js);
            let site_id = site_id.map_err(|e| rusqlite::Error::UserFunctionError(e.into()))?;
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLS} FROM audio_tracks WHERE site_id = ? AND album = ? AND media_id IS NOT NULL ORDER BY rowid"
            ))?;
            let rows = stmt.query_map(rusqlite::params![site_id, js::trim(&c[1])], JsRow::from_row)?;
            for r in rows {
                tracks.push(r?);
            }
        }
        for c in PLAYLIST.captures_iter(content) {
            let mut stmt = conn.prepare(
                "SELECT t.title, t.album, t.duration, t.credit, t.license, t.cover_url, t.media_id FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id WHERE pt.playlist_id = ? AND t.media_id IS NOT NULL ORDER BY pt.position",
            )?;
            let rows = stmt.query_map([&c[1]], JsRow::from_row)?;
            for r in rows {
                tracks.push(r?);
            }
        }
        Ok(())
    };
    let _ = attempt();
    tracks
}

/// `new Date(dp).toISOString()` voor een veld van de post, of de RangeError
/// die JavaScript gooide. Tekst zonder zone is een databasetijd en dus UTC
/// (zie [`js::db_date_parse`]).
fn date_iso(v: &Value) -> rusqlite::Result<String> {
    let ts = match v {
        Value::Number(n) => js::epoch_ms(n.as_f64().unwrap_or(f64::NAN)),
        Value::Bool(b) => js::epoch_ms(f64::from(u8::from(*b))),
        Value::Null => js::epoch_ms(0.0),
        Value::String(s) => js::db_date_parse(s),
        Value::Array(_) | Value::Object(_) => js::db_date_parse(&js::to_js_string(v)),
    };
    ts.and_then(js::iso).ok_or_else(range_error)
}

/// Het veld van de post als het waar is, anders het volgende, anders `alt`
/// (`a || b || 'alt'`).
fn or_default(vals: &[Option<&Value>], alt: &str) -> Value {
    vals.iter().flatten().find(|v| is_truthy(v)).map_or_else(|| json!(alt), |v| (*v).clone())
}

/// `build(base, site, post)`: MusicRecording voor één track, MusicAlbum voor
/// meer, of `null` als de post geen gehoste audio heeft. Een fout is wat in
/// Node een exceptie was (een ongeldige datum, een omslag-URL die geen tekst
/// is).
pub fn build(conn: &Connection, base: &str, site: &Value, post: &Value) -> rusqlite::Result<Value> {
    let content = post.get("content").filter(|_| is_truthy(post));
    if !is_truthy(site) || !content.is_some_and(is_truthy) {
        return Ok(Value::Null);
    }
    let content = content.expect("hierboven gezien");
    if !ANY_SHORTCODE.is_match(&js::to_js_string(content)) {
        return Ok(Value::Null);
    }
    let b = base.trim_end_matches('/');
    // Geen tekst: `content.matchAll` gooide binnen de try, dus geen tracks.
    let Value::String(content) = content else { return Ok(Value::Null) };
    let tracks = resolve_tracks(conn, site, content);
    if tracks.is_empty() {
        return Ok(Value::Null);
    }

    let mut artist = Map::new();
    artist.insert("@type".into(), json!("MusicGroup"));
    if let Some(name) = [site.get("title"), site.get("slug")].into_iter().flatten().find(|v| is_truthy(v)).or(site.get("slug")) {
        // `site.title || site.slug`; is die er niet, dan schrijft JSON.stringify geen naam.
        artist.insert("name".into(), name.clone());
    }
    let slug_part = if site.get("is_primary").is_some_and(is_truthy) {
        String::new()
    } else {
        format!("user/{}", js::encode_uri_component(&site.get("slug").map_or("undefined".into(), js::to_js_string)))
    };
    artist.insert("url".into(), json!(format!("{b}/{slug_part}")));
    let artist = Value::Object(artist);
    let post_url = format!("{b}/{}", js::encode_uri_component(&post.get("slug").map_or("undefined".into(), js::to_js_string)));
    let cover = post.get("cover_image_url").unwrap_or(&Value::Null);
    let title = post.get("title");

    let recording = |t: &JsRow, with_top: bool| -> rusqlite::Result<Value> {
        let mut o = Map::new();
        o.insert("@type".into(), json!("MusicRecording"));
        o.insert("name".into(), or_default(&[Some(&sql_json(t.value("title"))), title], "Untitled"));
        if with_top {
            o.insert("byArtist".into(), artist.clone());
            o.insert("url".into(), json!(post_url));
        }
        if sql_truthy(t.value("album")) {
            o.insert("inAlbum".into(), json!({ "@type": "MusicAlbum", "name": sql_json(t.value("album")) }));
        }
        if let Some(d) = iso_duration(t.value("duration")) {
            o.insert("duration".into(), json!(d));
        }
        // Bijvoorbeeld "CC BY 4.0"; daar loopt Klonkt voorop.
        if sql_truthy(t.value("license")) {
            o.insert("license".into(), sql_json(t.value("license")));
        }
        if sql_truthy(t.value("credit")) {
            o.insert("creditText".into(), sql_json(t.value("credit")));
        }
        let cov = match abs_url(b, &sql_json(t.value("cover_url")))? {
            Some(c) => Some(c),
            None => abs_url(b, cover)?,
        };
        if let Some(c) = cov {
            o.insert("image".into(), c);
        }
        Ok(Value::Object(o))
    };

    let mut ld = if tracks.len() > 1 {
        let mut albums: Vec<Value> = Vec::new();
        for t in &tracks {
            let a = sql_json(t.value("album"));
            if is_truthy(&a) && !albums.contains(&a) {
                albums.push(a);
            }
        }
        let mut ld = Map::new();
        ld.insert("@type".into(), json!("MusicAlbum"));
        let name = if albums.len() == 1 { albums[0].clone() } else { or_default(&[title], "Album") };
        ld.insert("name".into(), name);
        ld.insert("byArtist".into(), artist.clone());
        ld.insert("url".into(), json!(post_url));
        ld.insert("numTracks".into(), json!(tracks.len()));
        let list = tracks.iter().map(|t| recording(t, false)).collect::<rusqlite::Result<Vec<_>>>()?;
        ld.insert("track".into(), Value::Array(list));
        let cov = match abs_url(b, cover)? {
            Some(c) => Some(c),
            None => abs_url(b, &sql_json(tracks[0].value("cover_url")))?,
        };
        if let Some(c) = cov {
            ld.insert("image".into(), c);
        }
        if let Some(t) = tracks.iter().find(|t| sql_truthy(t.value("license"))) {
            ld.insert("license".into(), sql_json(t.value("license")));
        }
        ld
    } else {
        match recording(&tracks[0], true)? {
            Value::Object(m) => m,
            _ => unreachable!("een opname is een object"),
        }
    };
    ld.insert("@context".into(), json!("https://schema.org"));
    let dp = [post.get("published_at"), post.get("created_at")].into_iter().flatten().find(|v| is_truthy(v));
    if let Some(dp) = dp {
        ld.insert("datePublished".into(), json!(date_iso(dp)?));
    }
    Ok(Value::Object(ld))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::Value as Sql;

    #[test]
    fn een_duur_zoals_parse_int() {
        assert_eq!(iso_duration(&Sql::Integer(200)).as_deref(), Some("PT3M20S"));
        assert_eq!(iso_duration(&Sql::Real(65.7)).as_deref(), Some("PT1M5S"));
        assert_eq!(iso_duration(&Sql::Text("3:20".into())).as_deref(), Some("PT0M3S"));
        assert_eq!(iso_duration(&Sql::Real(1e21)).as_deref(), Some("PT0M1S"), "String(1e21) is 1e+21");
        assert_eq!(iso_duration(&Sql::Integer(-5)), None);
        assert_eq!(iso_duration(&Sql::Null), None);
    }

    #[test]
    fn een_omslag_wordt_absoluut() {
        assert_eq!(abs_url("https://k.example", &json!("/media/a.jpg")).unwrap(), Some(json!("https://k.example/media/a.jpg")));
        assert_eq!(abs_url("https://k.example", &json!("a.jpg")).unwrap(), Some(json!("https://k.example/a.jpg")));
        assert_eq!(abs_url("https://k.example", &json!("HTTPS://cdn/a.jpg")).unwrap(), Some(json!("HTTPS://cdn/a.jpg")));
        assert_eq!(abs_url("https://k.example", &json!("")).unwrap(), None);
        assert!(abs_url("https://k.example", &json!(5)).is_err(), "een getal heeft geen startsWith");
    }
}
