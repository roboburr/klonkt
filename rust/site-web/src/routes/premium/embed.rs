//! `GET /embed`: de speler voor in een iframe op een andere site
//! (routes/embed.js), alleen met audio. Een losse pagina, zonder de shell.
//!
//! De pagina komt van ons, dus het audio uit de iframe blijft van dezelfde
//! origin en de poort van /audio/stream laat het door, ook op een vreemde
//! site. Alleen de frameguard van helmet en `frame-ancestors` gaan open, zodat
//! andere sites ons mogen inbedden.
//!
//! Met `?post=<slug>` speelt hij alleen de nummers van dat bericht (de
//! spelerkaart in de fediverse): de codes `[[track:…]]`, `[[album:…]]` en
//! `[[playlist:…]]` erin, in die volgorde, elk nummer één keer.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::response::Response;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use super::{finish, premium_site};
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::http::security::Removed;
use crate::js;
use crate::render::{PageRequest, audio_tracks};

/// De CSP van de speler: inbedden mag overal.
const CSP: &str = "default-src 'self'; media-src 'self' blob: https:; img-src 'self' data: https:; style-src 'unsafe-inline'; script-src 'unsafe-inline' 'self'; frame-ancestors *";

static TRACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
static ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
static PLAYLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[playlist:([A-Za-z0-9_-]+)\]\]").unwrap());

/// De nummers van een bericht, in de volgorde van de codes, elk één keer.
/// `None` als het bericht er niet is of niets bevat: dan speelt de hele site.
fn post_track_ids(conn: &Connection, site_id: &rusqlite::types::Value, slug: &str) -> rusqlite::Result<Option<Vec<Value>>> {
    let content: Option<Value> = conn
        .query_row("SELECT content FROM posts WHERE site_id = ? AND slug = ? AND status = 'published'", rusqlite::params![site_id, slug], |r| {
            Ok(crate::ap::music::sql_json(&r.get::<_, rusqlite::types::Value>(0)?))
        })
        .optional()?;
    let Some(content) = content.filter(|c| crate::ap::is_truthy(c)) else { return Ok(None) };
    // Een inhoud die geen tekst is, heeft geen `matchAll`: de TypeError viel
    // in Node terug op de hele site.
    let Value::String(content) = content else { return Ok(None) };
    let mut ids: Vec<Value> = Vec::new();
    let mut add = |id: Value| {
        if crate::ap::is_truthy(&id) && !ids.iter().any(|x| js::strict_equals(Some(x), Some(&id))) {
            ids.push(id);
        }
    };
    for m in TRACK.captures_iter(&content) {
        add(Value::from(&m[1]));
    }
    for m in ALBUM.captures_iter(&content) {
        let mut stmt = conn.prepare("SELECT id FROM audio_tracks WHERE site_id = ? AND album = ? ORDER BY position")?;
        let rows = stmt.query_map(rusqlite::params![site_id, js::trim(&m[1])], |r| r.get::<_, rusqlite::types::Value>(0))?;
        for r in rows {
            add(crate::ap::music::sql_json(&r?));
        }
    }
    for m in PLAYLIST.captures_iter(&content) {
        let mut stmt = conn.prepare("SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position")?;
        let rows = stmt.query_map([&m[1]], |r| r.get::<_, rusqlite::types::Value>(0))?;
        for r in rows {
            add(crate::ap::music::sql_json(&r?));
        }
    }
    Ok(Some(ids))
}

/// De nummers voor de speler: die van de site met een bestand, of alleen die
/// van het bericht uit `?post=`.
fn tracks(conn: &Connection, site: &Value, post: &str) -> Vec<Value> {
    let all: Vec<Value> = match audio_tracks(conn, true, Some(site)) {
        Value::Array(list) => list
            .into_iter()
            .map(|t| json!({ "id": t["id"], "title": t["title"], "artist": t["artist"], "duration": t["duration"], "url": t["media_url"] }))
            .filter(|t| crate::ap::is_truthy(&t["url"]))
            .collect(),
        _ => Vec::new(),
    };
    if post.is_empty() {
        return all;
    }
    let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    match post_track_ids(conn, &site_id, post) {
        // Strikt de nummers van het bericht: niet terugvallen op de hele site
        // (dat liet bij een bericht met alleen een link vreemde nummers zien).
        Ok(Some(ids)) => ids.iter().filter_map(|id| all.iter().find(|t| js::strict_equals(Some(&t["id"]), Some(id))).cloned()).collect(),
        Ok(None) | Err(_) => all,
    }
}

/// `GET /embed`.
///
/// BEWUST ANDERS DAN NODE: de nummers gaan als `<%- JSON.stringify(...) %>`
/// in een `<script>`, en een titel met `</script>` brak daar uit (XSS vanuit
/// de titel van een nummer). Hier met `json_script`: `<` wordt `<`.
pub async fn player(state: &AppState, page: &PageRequest) -> Option<Response> {
    let (st, p) = (state.clone(), page.clone());
    let result = state
        .db
        .run(move |conn| {
            let Some(site) = premium_site(conn, &st)? else { return Ok(None) };
            let post = match p.query.get("post").filter(|v| crate::ap::is_truthy(v)) {
                Some(v) => js::to_js_string(v),
                None => String::new(),
            };
            let tracks = tracks(conn, &site, &post);
            let mut ctx = BTreeMap::new();
            ctx.insert("site".to_owned(), crate::view::value(&site));
            ctx.insert("embedTracks".to_owned(), crate::view::value(&Value::Array(tracks)));
            ctx.insert("siteUrlBase".to_owned(), crate::view::value(&json!("")));
            let html = st.views.get_template("pages/embed-player.html").and_then(|t| t.render(minijinja::Value::from(ctx)));
            Ok(Some(html.map_err(|e| DbError::Js(e.to_string()))))
        })
        .await;
    let html = match result.transpose()? {
        Ok(Ok(html)) => html,
        Ok(Err(e)) | Err(e) => return Some(finish(state, page, Err(e))),
    };
    let mut res = Reply::new().set(CONTENT_SECURITY_POLICY, CSP).send(html).finish(&page.method, &page.headers);
    // `res.removeHeader('X-Frame-Options')`.
    res.headers_mut().remove("x-frame-options");
    res.extensions_mut().insert(Removed(&["x-frame-options"]));
    Some(res)
}
