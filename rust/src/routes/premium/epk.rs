//! `GET /pers`: de perskit (routes/epk.js). Een openbare pagina voor boekers
//! en pers: foto, titel, een korte bio, de nummers, de laatste berichten en
//! een knop om contact op te nemen. Alleen het bestaan ervan is premium.
//!
//! Het contactadres komt uit Beheer (`epk_contact_<site>`, anders
//! `epk_contact`), nooit uit het account: zo lekt het inlogadres niet.

use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::Connection;
use serde_json::{Map, Value};

use super::{premium_site, run};
use crate::access::niet_direct_sql;
use crate::app::AppState;
use crate::db::DbError;
use crate::render::{PageRequest, render_page, row_object};
use crate::{js, page_data, settings};

/// Hoeveel nummers en berichten de perskit toont.
const MAX: usize = 5;

/// `fmtDur(s)` uit epk.ejs: een duur in seconden als `m:ss`, met het
/// rekenwerk van JavaScript (`parseInt`, `Math.floor`, `%`).
pub fn fmt_dur(v: &Value) -> String {
    let s = js::parse_int(&js::to_js_string(v));
    let s = if s.is_nan() || s == 0.0 { 0.0 } else { s };
    let m = (s / 60.0).floor();
    let x = js::number_to_string(s % 60.0);
    let pad = 2usize.saturating_sub(js::utf16_len(&x));
    format!("{}:{}{x}", js::number_to_string(m), "0".repeat(pad))
}

/// De nummers die de beheerder koos (`epk_tracks_<site>`, hoogstens vijf, in
/// zijn volgorde), als de instelling een lijst is. Een id die er twee keer
/// in staat, staat er ook twee keer op.
fn chosen_ids(conn: &Connection, site_id: &str) -> rusqlite::Result<Vec<String>> {
    let raw = settings::get(conn, &format!("epk_tracks_{site_id}"), "")?;
    let raw = if raw.is_empty() { "[]".to_owned() } else { raw };
    Ok(match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Array(list)) => list.into_iter().filter_map(|x| x.as_str().map(str::to_owned)).take(MAX).collect(),
        _ => Vec::new(),
    })
}

fn tracks(conn: &Connection, site: &Value, site_id: &str) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    let chosen = chosen_ids(conn, site_id)?;
    let rows = if chosen.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT title, artist, duration, cover_url, COALESCE(play_count, 0) AS plays
               FROM audio_tracks
              WHERE site_id = ?
              ORDER BY plays DESC, position ASC, created_at ASC
              LIMIT 5",
        )?;
        stmt.query_map([&id], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        let marks = vec!["?"; chosen.len()].join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT id, title, artist, duration, cover_url, COALESCE(play_count, 0) AS plays
               FROM audio_tracks WHERE site_id = ? AND id IN ({marks})"
        ))?;
        let mut args: Vec<rusqlite::types::Value> = vec![id];
        args.extend(chosen.iter().map(|c| rusqlite::types::Value::Text(c.clone())));
        let found = stmt.query_map(rusqlite::params_from_iter(args), row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
        // In de gekozen volgorde.
        chosen.iter().filter_map(|c| found.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(c.as_str())).cloned()).collect()
    };
    Ok(rows
        .into_iter()
        .map(|mut t| {
            let dur = fmt_dur(t.get("duration").unwrap_or(&Value::Null));
            t.insert("epk_dur".into(), dur.into());
            t
        })
        .collect())
}

fn posts(conn: &Connection, site: &Value) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    let mut stmt = conn.prepare(&format!(
        "SELECT slug, title, created_at
           FROM posts
          WHERE site_id = ? AND status = 'published' AND {}
          ORDER BY created_at DESC
          LIMIT 5",
        niet_direct_sql("")
    ))?;
    stmt.query_map([id], row_object)?.collect()
}

/// `GET /pers`.
pub async fn page(state: &AppState, page: &PageRequest) -> Option<Response> {
    run(state, page, |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let site_id = super::field_string(site.get("id"));
        let tracks = tracks(conn, &site, &site_id)?;
        let posts = posts(conn, &site)?;
        let contact = match settings::get(conn, &format!("epk_contact_{site_id}"), "")? {
            c if !c.is_empty() => c,
            _ => settings::get(conn, "epk_contact", "")?,
        };
        let bio = match settings::get(conn, &format!("epk_bio_{site_id}"), "")? {
            b if !b.is_empty() => b,
            _ => match site.get("tagline").filter(|t| crate::ap::is_truthy(t)) {
                None => String::new(),
                Some(Value::String(t)) => t.clone(),
                // Een tagline die geen tekst is, heeft geen `trim`.
                Some(_) => return Err(DbError::Js("TypeError: (getSetting(...) || site.tagline || \"\").trim is not a function".into())),
            },
        };
        let title = match site.get("title").filter(|t| crate::ap::is_truthy(t)) {
            Some(t) => js::to_js_string(t),
            None => "Perskit".into(),
        };
        let data = page_data! {
            "pageTitle": format!("{title} — Perskit"),
            "bodyClass": "on-epk",
            "epkTracks": Value::Array(tracks.into_iter().map(Value::Object).collect()),
            "epkPosts": Value::Array(posts.into_iter().map(Value::Object).collect()),
            "epkContact": js::trim(&contact),
            "epkBio": js::trim(&bio),
        };
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/epk", data)?))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn een_duur_zoals_fmtdur_hem_schreef() {
        assert_eq!(fmt_dur(&json!(200)), "3:20");
        assert_eq!(fmt_dur(&json!(59)), "0:59");
        assert_eq!(fmt_dur(&json!(3605.9)), "60:05");
        assert_eq!(fmt_dur(&json!("7 min")), "0:07");
        assert_eq!(fmt_dur(&json!("geen")), "0:00");
        assert_eq!(fmt_dur(&json!(-5)), "-1:-5");
        assert_eq!(fmt_dur(&json!(-60)), "-1:00");
    }
}
