//! De kleine openbare pagina's: de posts met een tag (routes/tags.js), van
//! één soort (routes/types.js) en van één auteur (routes/users.js), de
//! changelog (routes/changelog.js) en de taalkeuze (routes/lang.js).

use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::access::niet_direct_sql;
use crate::ap::is_truthy;
use crate::ap::text::{normalize_tags, tag_parts};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, primary_site, render_page, row_object};
use crate::{i18n, js, settings};

/// Hoeveel posts de tagpagina ten hoogste toont.
const MAX_TAGGED: usize = 100;

/// `POST_TYPES` uit config/post-types.js.
const POST_TYPES: [&str; 7] = ["post", "foto", "video", "album", "playlist", "mixtape", "audio"];

/// Welke pagina van dit bestand bij een pad hoort, met zijn parameter nog
/// zoals hij in de URL stond. Express matcht zonder op hoofdletters te letten,
/// en met of zonder slash aan het eind.
pub enum Route<'a> {
    Tag(&'a str),
    Type(&'a str),
    User(&'a str),
    Changelog,
    Lang(&'a str),
}

/// `/<prefix>/:param`: het tweede segment, als er precies twee zijn.
fn param<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let head = path.get(..prefix.len() + 1)?;
    if !head[..prefix.len()].eq_ignore_ascii_case(prefix) || !head.ends_with('/') {
        return None;
    }
    let rest = &path[prefix.len() + 1..];
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    (!rest.is_empty() && !rest.contains('/')).then_some(rest)
}

pub fn route(path: &str) -> Option<Route<'_>> {
    if let Some(p) = param(path, "/tag") {
        return Some(Route::Tag(p));
    }
    if let Some(p) = param(path, "/type") {
        return Some(Route::Type(p));
    }
    if let Some(p) = param(path, "/users") {
        return Some(Route::User(p));
    }
    if let Some(p) = param(path, "/lang") {
        return Some(Route::Lang(p));
    }
    let bare = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    bare.eq_ignore_ascii_case("/changelog").then_some(Route::Changelog)
}

fn sql(v: Option<&Value>) -> rusqlite::types::Value {
    crate::db::bind_js(v.unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null)
}

fn no_site() -> Reply {
    Reply::new().status(StatusCode::NOT_FOUND).send("No site")
}

fn title_of(site: &Value) -> String {
    js::to_js_string(site.get("title").unwrap_or(&Value::Null))
}

/// `tagKey(raw)` uit ap-core.js: de sleutel waarop tags elkaar vinden, zonder
/// hoofdletters, spaties en leestekens.
pub fn tag_key(raw: &Value) -> String {
    let s = if is_truthy(raw) { js::to_js_string(raw) } else { String::new() };
    let s = s.trim_start_matches('#');
    tag_parts(&Value::String(s.to_owned())).map(|p| p.slug).unwrap_or_default()
}

/// `findTaggedPosts(siteId, tag)`: de openbare posts met deze tag, nieuwste
/// eerst. Alleen wat iedereen mag zien (shaer-m5s6).
pub fn find_tagged_posts(conn: &Connection, site_id: Option<&Value>, tag: &str) -> rusqlite::Result<Vec<Value>> {
    let key = tag_key(&Value::String(tag.to_owned()));
    if key.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(&format!(
        "SELECT p.id, p.slug, p.title, p.excerpt, p.cover_image_url, p.cover_video_url,
                p.published_at, p.tags, u.username AS author_username
         FROM posts p
         JOIN users u ON u.id = p.author_id
         WHERE p.site_id = ? AND p.status = 'published' AND {}
           AND p.tags IS NOT NULL AND p.tags NOT IN ('', '[]')
         ORDER BY p.published_at DESC",
        crate::access::openbaar_sql("p.")
    ))?;
    let rows = stmt.query_map([sql(site_id)], row_object)?;
    let mut out = Vec::new();
    for row in rows {
        let mut p = row?;
        let tags = p.remove("tags");
        // `normalizeTags`: alleen een tekst heeft tags.
        let list = normalize_tags(tags.as_ref().and_then(Value::as_str));
        if list.iter().any(|t| tag_key(t) == key) {
            out.push(Value::Object(p));
            if out.len() >= MAX_TAGGED {
                break;
            }
        }
    }
    Ok(out)
}

/// `GET /tag/:tag`.
pub fn tag(conn: &Connection, state: &AppState, req: &PageRequest, raw: &str) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else { return Ok(no_site()) };
    let tag = js::trim(raw).trim_start_matches('#');
    if tag.is_empty() {
        return Ok(Reply::redirect(StatusCode::FOUND, "/", &req.headers));
    }
    let mut data = Map::new();
    data.insert("pageTitle".into(), format!("#{tag} — {}", title_of(&site)).into());
    data.insert("bodyClass".into(), "on-special".into());
    data.insert("tag".into(), tag.into());
    data.insert("posts".into(), find_tagged_posts(conn, site.get("id"), tag)?.into());
    render_page(conn, state, req, StatusCode::OK, "pages/tag", data)
}

/// `GET /type/:type`.
pub fn post_type(conn: &Connection, state: &AppState, req: &PageRequest, raw: &str) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else { return Ok(no_site()) };
    let kind = js::trim(&raw.to_lowercase()).to_owned();
    if !POST_TYPES.contains(&kind.as_str()) {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Unknown type"));
    }
    let sql_text = format!(
        "SELECT p.id, p.slug, p.title, p.excerpt, p.cover_image_url, p.cover_video_url,
                p.published_at, p.type, u.username AS author_username
         FROM posts p JOIN users u ON u.id = p.author_id
         WHERE p.site_id = ? AND p.status = 'published' AND p.type = ? AND {}
         ORDER BY p.published_at DESC
         LIMIT 100",
        niet_direct_sql("p.")
    );
    let mut stmt = conn.prepare(&sql_text)?;
    let posts = stmt
        .query_map(rusqlite::params![sql(site.get("id")), kind], row_object)?
        .map(|r| r.map(Value::Object))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // `type[0].toUpperCase() + type.slice(1)`: de soorten zijn ASCII.
    let title = format!("{}{}", kind[..1].to_uppercase(), &kind[1..]);
    let mut data = Map::new();
    data.insert("pageTitle".into(), format!("{title} — {}", title_of(&site)).into());
    data.insert("bodyClass".into(), "on-special".into());
    data.insert("type".into(), kind.into());
    data.insert("posts".into(), posts.into());
    render_page(conn, state, req, StatusCode::OK, "pages/type", data)
}

/// `GET /users/:username`: een auteur en zijn posts op deze site.
pub fn user(conn: &Connection, state: &AppState, req: &PageRequest, raw: &str) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else { return Ok(no_site()) };
    let username = js::trim(raw);
    if username.is_empty() {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Not found"));
    }
    let author = conn
        .query_row(
            "SELECT id, username, bio, avatar_url, role, palette, theme, created_at FROM users WHERE username = ?",
            [username],
            row_object,
        )
        .optional()?;
    let Some(author) = author else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("User not found"));
    };
    let sql_text = format!(
        "SELECT p.id, p.slug, p.title, p.excerpt, p.cover_image_url, p.cover_video_url, p.published_at
         FROM posts p
         WHERE p.author_id = ? AND p.site_id = ? AND p.status = 'published' AND {}
         ORDER BY p.published_at DESC
         LIMIT 100",
        niet_direct_sql("p.")
    );
    let mut stmt = conn.prepare(&sql_text)?;
    let posts = stmt
        .query_map(rusqlite::params![sql(author.get("id")), sql(site.get("id"))], row_object)?
        .map(|r| r.map(Value::Object))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Over alle sites: context, zonder iets te laten zien.
    let total: Value = conn.query_row(
        &format!("SELECT COUNT(*) AS c FROM posts WHERE author_id = ? AND status = 'published' AND {}", niet_direct_sql("")),
        [sql(author.get("id"))],
        |r| r.get::<_, i64>(0).map(Value::from),
    )?;
    let mut data = Map::new();
    data.insert(
        "pageTitle".into(),
        format!("{} — {}", js::to_js_string(author.get("username").unwrap_or(&Value::Null)), title_of(&site)).into(),
    );
    data.insert("bodyClass".into(), "on-special".into());
    data.insert("author".into(), Value::Object(author));
    data.insert("posts".into(), posts.into());
    data.insert("totalPosts".into(), total);
    render_page(conn, state, req, StatusCode::OK, "pages/user", data)
}

/// De wortel van de repo, waar de changelogs staan (naast `rust/`).
fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/..")).to_path_buf()
}

/// `GET /changelog`: de changelog in de taal van de bezoeker, als die
/// vertaling er is, anders de Engelse.
pub fn changelog(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let default_lang = settings::get(conn, "default_lang", "")?;
    // `req.session.user.lang`: de gebruiker zoals de sessie hem bewaarde.
    let user_lang = req.user.as_ref().and_then(|u| u.get("lang")).filter(|v| is_truthy(v)).map(js::to_js_string);
    let lang = i18n::resolve_lang_with(
        req.session_lang.as_ref(),
        user_lang.as_deref(),
        Some(&default_lang),
        &state.cfg.default_lang,
        &req.headers,
    );
    let root = repo_root();
    let mut html = String::new();
    for f in [root.join(format!("CHANGELOG.{lang}.md")), root.join("CHANGELOG.md")] {
        if let Ok(md) = std::fs::read_to_string(&f) {
            html = crate::markdown::render(&md);
            break;
        }
    }
    if html.is_empty() {
        html = format!("<p>{}</p>", i18n::t(lang, "changelog.empty", &[]));
    }
    let mut data = Map::new();
    data.insert("pageTitle".into(), i18n::t(lang, "changelog.title", &[]).into());
    data.insert("bodyClass".into(), "on-changelog".into());
    data.insert("changelogHtml".into(), html.into());
    render_page(conn, state, req, StatusCode::OK, "pages/changelog", data)
}

/// `GET /lang/:code`: de taal van de interface in de sessie, en voor wie
/// ingelogd is ook op het account. Dan terug naar waar de bezoeker vandaan
/// kwam, alleen binnen deze site.
pub fn lang(conn: &Connection, req: &PageRequest, code: &str) -> rusqlite::Result<Reply> {
    let code = if i18n::SUPPORTED.contains(&code) { code } else { "nl" };
    if let Some(session) = &req.session {
        session.set("lang", json!(code));
        if let Some(mut user) = session.user().filter(|u| u.get("id").is_some_and(is_truthy)) {
            let id = sql(user.get("id"));
            // Een oude database zonder kolom `lang`: dan alleen de sessie.
            if conn
                .execute("UPDATE users SET lang = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", rusqlite::params![code, id])
                .is_ok()
                && let Some(u) = user.as_object_mut()
            {
                u.insert("lang".into(), json!(code));
                session.set("user", user);
            }
        }
    }
    // `typeof req.query.r === 'string'`, en alleen een pad op deze site.
    let mut back = req.query.get("r").and_then(Value::as_str).unwrap_or("").to_owned();
    if !back.starts_with('/') || back.starts_with("//") {
        back = match url::Url::parse(&req.header("referer").unwrap_or_default()) {
            Ok(u) => format!("{}{}", u.path(), u.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default()),
            Err(_) => "/".into(),
        };
    }
    let to = if back.is_empty() { "/" } else { &back };
    Ok(Reply::redirect(StatusCode::FOUND, to, &req.headers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welke_pagina() {
        assert!(matches!(route("/tag/Live%20Music"), Some(Route::Tag("Live%20Music"))));
        assert!(matches!(route("/TAG/x/"), Some(Route::Tag("x"))));
        assert!(route("/tag/").is_none() && route("/tag/a/b").is_none() && route("/tags/a").is_none());
        assert!(matches!(route("/Type/foto"), Some(Route::Type("foto"))));
        assert!(matches!(route("/users/kid"), Some(Route::User("kid"))));
        assert!(matches!(route("/changelog/"), Some(Route::Changelog)));
        assert!(matches!(route("/lang/de"), Some(Route::Lang("de"))));
        assert!(route("/changelogs").is_none());
    }

    #[test]
    fn de_sleutel_van_een_tag() {
        assert_eq!(tag_key(&json!("Live Music")), tag_key(&json!("#livemusic")));
        assert_eq!(tag_key(&json!(null)), "");
    }
}
