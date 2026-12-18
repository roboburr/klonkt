//! De Cirkel (routes/circle.js): de posts van de accounts die de site
//! uitlicht (auto-boost) en van wat hij zelf boostte, als tijdlijn en grid,
//! zoals de voorpagina. Alleen als er zo'n account of boost is; anders gaat
//! het verzoek door naar de posts (en wordt het meestal een 404).
//!
//! NOG NIET: Node laat de eerste keer per site de oude rijen zonder
//! zichtbaarheid herkeuren (`recheckCirkelOnce`, shaer-7jkp), door ze
//! ondertekend op te halen. Dat is netwerk en hoort bij stap 5. Zonder
//! herkeuring blijven die rijen van de Cirkel af, zoals in Node zolang de
//! herkeuring niet klaar is.

use std::sync::LazyLock;

use axum::http::StatusCode;
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::ap::music::iso_sql;
use crate::ap::text::js_re;
use crate::http::reply::Reply;
use crate::render::{PageRequest, row_object};
use crate::{js, sites};

/// Zoveel posts per blok, net als op de voorpagina.
const CIRKEL_PAGE: f64 = 72.0;

/// `GET /cirkel`, zonder op hoofdletters te letten en met of zonder slash.
pub fn is_route(path: &str) -> bool {
    let bare = path.strip_suffix('/').unwrap_or(path);
    bare.eq_ignore_ascii_case("/cirkel")
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(v) if is_truthy(v) => js::to_js_string(v),
        _ => String::new(),
    }
}

/// `safeUrl(u)`: een http(s)-URL als tekst, anders niets.
fn safe_url(v: Option<&Value>) -> Value {
    static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
    match v {
        Some(Value::String(s)) if HTTP.is_match(s) => Value::String(s.clone()),
        _ => Value::Null,
    }
}

/// `htmlToText(html)`: blokeinden worden een spatie, inline-tags verdwijnen
/// zodat `#<span>tag</span>` één hashtag blijft (`shaer-m9ba`).
pub fn html_to_text(html: &str) -> String {
    static BLOCK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)</?(?:br|p|div|li|ul|ol|blockquote|h[1-6])(?-u:\b)[^>]*>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&[a-z#0-9]+;").unwrap());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
    let s = BLOCK.replace_all(html, " ");
    let s = TAG.replace_all(&s, "");
    let s = ENTITY.replace_all(&s, " ");
    let s = SPACES.replace_all(&s, " ");
    js::trim(&s).to_owned()
}

/// `tidySnippet(text)`: zonder "RE: <url>", een kale URL vooraan, of `#hashtags`.
pub fn tidy_snippet(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| js_re(r"(?i)^RE:[JS_SPACE]*https?://[^JS_SPACE]+[JS_SPACE]*"));
    static URL: LazyLock<Regex> = LazyLock::new(|| js_re(r"(?i)^https?://[^JS_SPACE]+[JS_SPACE]*"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| js_re(r"(^|[JS_SPACE])#[\p{L}\p{M}\p{N}_]+"));
    static SPACES: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
    let s = RE.replace(text, "");
    let s = URL.replace(&s, "");
    let s = TAG.replace_all(&s, "$1");
    let s = SPACES.replace_all(&s, " ");
    js::trim(&s).to_owned()
}

/// `s.length > 90 ? s.slice(0, 90) + '…' : s`. Een snede midden in een
/// surrogaatpaar schreef Node als U+FFFD.
fn clip(s: &str) -> String {
    if js::utf16_len(s) <= 90 {
        return s.to_owned();
    }
    format!("{}…", js::slice_utf16_lossy(s, 90))
}

/// `coverMedia(media_json)`: het eerste plaatje en de eerste video uit de
/// media van een post. Een video of geluid is nooit het plaatje.
fn cover_media(media_json: Option<&Value>) -> (Value, Value) {
    // `safeJson`: alleen een array telt.
    let list = match media_json.and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    // `{ ...m, url: safeUrl(m.url) }` en dan alleen die met een url.
    let media: Vec<(String, Value)> = list
        .iter()
        .filter_map(|m| {
            let url = safe_url(m.get("url"));
            if url.is_null() {
                return None;
            }
            Some((text(m.get("type")), url))
        })
        .collect();
    let has = |t: &str, words: &[&str]| {
        let t = t.to_lowercase();
        words.iter().any(|w| t.contains(w))
    };
    let video = media.iter().find(|(t, _)| has(t, &["video"])).map(|(_, u)| u.clone()).unwrap_or(Value::Null);
    let image = media
        .iter()
        .find(|(t, _)| has(t, &["image"]))
        .or_else(|| media.first().filter(|(t, _)| !has(t, &["video", "audio"])))
        .map(|(_, u)| u.clone())
        .unwrap_or(Value::Null);
    (image, video)
}

fn count(conn: &Connection, sql: &str, slug: &str) -> i64 {
    conn.query_row(sql, [slug], |r| r.get::<_, i64>(0)).unwrap_or(0)
}

fn cirkel_rows_sql(order_and_limit: &str) -> String {
    format!(
        "SELECT t.id, t.author_uri, t.author_name, t.author_handle, t.author_icon, t.author_url,
                t.content, t.url, t.published, t.media_json, t.nsfw, t.cw,
                (rb.target_uri IS NOT NULL) AS boosted,
                rb.created_at AS boosted_at
         FROM ap_timeline t
         LEFT JOIN ap_following f ON f.slug = t.slug AND f.actor_uri = t.author_uri
         LEFT JOIN ap_my_reactions rb ON rb.site_slug = t.slug AND rb.target_uri = t.id AND rb.kind = 'boost'
         WHERE t.slug = ? AND (f.auto_boost = 1 OR rb.target_uri IS NOT NULL)
           AND (t.visibility = 'public' OR (t.visibility = 'unlisted' AND rb.target_uri IS NOT NULL))
         {order_and_limit}"
    )
}

/// `getCirkelPosts(slug, limit, offset)`: van uitgelichte accounts en wat de
/// site boostte, gemengd op datum. Alleen wat de afzender openbaar maakte;
/// 'unlisted' alleen als de site hem zelf boostte. Een fout is een lege lijst.
pub fn cirkel_posts(conn: &Connection, slug: &str, limit: f64, offset: f64) -> Vec<Map<String, Value>> {
    let when = iso_sql("COALESCE(t.published, t.created_at)");
    let boosted = iso_sql("rb.created_at");
    let sql = cirkel_rows_sql(&format!(
        "ORDER BY CASE
           WHEN rb.created_at IS NOT NULL AND {boosted} > {when} THEN {boosted}
           ELSE {when}
         END DESC, t.rowid DESC
         LIMIT ? OFFSET ?"
    ));
    let run = || -> rusqlite::Result<Vec<Map<String, Value>>> {
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map(rusqlite::params![slug, limit, offset], row_object)?.collect()
    };
    run().unwrap_or_default()
}

/// `getCirkelNear(slug, moment, limit)`: dezelfde Cirkel-rijen, maar gesorteerd
/// op afstand tot `moment` (`shaer-m9ba`).
pub fn cirkel_near(conn: &Connection, slug: &str, moment: &str, limit: f64) -> Vec<Map<String, Value>> {
    let when = iso_sql("COALESCE(t.published, t.created_at)");
    let sql = cirkel_rows_sql(&format!(
        "ORDER BY ABS(julianday({when}) - julianday(?)) ASC, t.rowid DESC LIMIT ?"
    ));
    let run = || -> rusqlite::Result<Vec<Map<String, Value>>> {
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map(rusqlite::params![slug, moment, limit], row_object)?.collect()
    };
    run().unwrap_or_default()
}

/// `cirkelCard(r)`: een rij uit de tijdlijn in de vorm die `post-card`,
/// `post-tile` en de verwante berichten lezen.
pub fn cirkel_card(r: &Map<String, Value>) -> Map<String, Value> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| js_re(r"(?i)^[JS_SPACE]*<p>[JS_SPACE]*<strong>((?s:.)*?)</strong>"));
    let content = text(r.get("content"));
    let snippet = tidy_snippet(&html_to_text(&content));
    let real_title = TITLE.captures(&content).map(|c| js::trim(&html_to_text(&c[1])).to_owned()).unwrap_or_default();
    let (image, video) = cover_media(r.get("media_json"));
    let mut name = text(r.get("author_name"));
    if name.is_empty() {
        name = text(r.get("author_handle"));
    }
    if name.is_empty() {
        name = "Onbekend".into();
    }
    let title = if !real_title.is_empty() {
        clip(&real_title)
    } else if !snippet.is_empty() {
        clip(&snippet)
    } else {
        name.clone()
    };
    let published = r.get("published").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert("id".into(), Value::String(format!("ap-{}", js::to_js_string(r.get("id").unwrap_or(&Value::Null)))));
    out.insert("slug".into(), Value::String(String::new()));
    out.insert("title".into(), Value::String(title));
    out.insert("excerpt".into(), Value::String(String::new()));
    out.insert("cover_image_url".into(), image);
    out.insert("cover_video_url".into(), video);
    out.insert("published_at".into(), published.clone());
    out.insert("created_at".into(), published);
    out.insert("type".into(), Value::String("post".into()));
    out.insert("tags".into(), Value::String(String::new()));
    out.insert("pinned".into(), json!(0));
    out.insert("isBoost".into(), json!(r.get("boosted").is_some_and(is_truthy)));
    out.insert("nsfw".into(), json!(if r.get("nsfw").is_some_and(is_truthy) { 1 } else { 0 }));
    out.insert("content_warning".into(), Value::String(text(r.get("cw"))));
    out.insert("status".into(), Value::String("published".into()));
    out.insert("source_name".into(), Value::String(name));
    out.insert("external_url".into(), safe_url(r.get("url")));
    out
}

/// Een rij uit de tijdlijn in de vorm van een eigen post, voor post-card en
/// post-tile.
fn as_post(r: &Map<String, Value>) -> Value {
    Value::Object(cirkel_card(r))
}

/// `GET /cirkel`. `None` waar Node `next()` riep.
pub fn page(conn: &Connection, state: &crate::app::AppState, req: &PageRequest) -> rusqlite::Result<Option<Reply>> {
    let Some(site) = crate::render::primary_site(conn)? else { return Ok(None) };
    let slug = text(site.get("slug"));
    if !sites::ap_enabled(conn)? {
        return Ok(None);
    }
    let featured = count(conn, "SELECT COUNT(*) AS n FROM ap_following WHERE slug = ? AND auto_boost = 1", &slug);
    let boosted = || {
        count(
            conn,
            "SELECT COUNT(*) AS n FROM ap_my_reactions r
             JOIN ap_timeline t ON t.slug = r.site_slug AND t.id = r.target_uri
             WHERE r.site_slug = ? AND r.kind = 'boost'",
            &slug,
        )
    };
    if featured == 0 && boosted() == 0 {
        return Ok(None);
    }

    let append = req.query.get("append").and_then(Value::as_str) == Some("1");
    let offset = match req.query.get("offset").map(|o| js::parse_int(&js::to_js_string(o))) {
        Some(n) if !n.is_nan() && n != 0.0 => n.max(0.0),
        _ => 0.0,
    };
    let rows = cirkel_posts(conn, &slug, CIRKEL_PAGE + 1.0, offset);
    let has_more = rows.len() as f64 > CIRKEL_PAGE;
    let posts: Vec<Value> = rows.iter().take(CIRKEL_PAGE as usize).map(as_post).collect();
    let next_offset = js::json_number(offset + CIRKEL_PAGE);

    let mut data = Map::new();
    data.insert("posts".into(), Value::Array(posts));
    data.insert("hasMore".into(), has_more.into());
    data.insert("nextOffset".into(), next_offset);
    data.insert("moreBase".into(), "".into());
    if append {
        data.insert("morePath".into(), "/cirkel".into());
        return crate::render::render_page(conn, state, req, StatusCode::OK, "partials/home-append", data).map(Some);
    }

    // `getCirkelMembers`: een fout is een lege lijst.
    let members = || -> rusqlite::Result<Vec<Value>> {
        let mut stmt = conn.prepare("SELECT name, url, icon FROM ap_following WHERE slug = ? AND auto_boost = 1 ORDER BY name")?;
        stmt.query_map([&slug], row_object)?
            .map(|r| {
                r.map(|s| {
                    let name = text(s.get("name"));
                    json!({
                        "name": if name.is_empty() { "Onbekend".to_owned() } else { name },
                        "url": safe_url(s.get("url")),
                        "avatar": safe_url(s.get("icon")),
                    })
                })
            })
            .collect()
    };
    data.insert("sites".into(), Value::Array(members().unwrap_or_default()));
    data.insert("pageTitle".into(), "Cirkel".into());
    data.insert("bodyClass".into(), "on-cirkel".into());
    crate::render::render_page(conn, state, req, StatusCode::OK, "pages/circle-feed", data).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_titel_van_een_kaart() {
        assert_eq!(html_to_text("<p>Een &amp; <b>twee</b>\n drie</p>"), "Een twee drie");
        assert_eq!(tidy_snippet("RE: https://x.example/n/1 Hallo"), "Hallo");
        assert_eq!(tidy_snippet("https://x.example Hallo"), "Hallo");
        assert_eq!(clip(&"a".repeat(91)), format!("{}…", "a".repeat(90)));
        assert_eq!(clip(&format!("{}😀", "a".repeat(89))), format!("{}\u{fffd}…", "a".repeat(89)));
    }

    #[test]
    fn het_plaatje_en_de_video() {
        let m = |s: &str| cover_media(Some(&json!(s)));
        assert_eq!(m(r#"[{"url":"https://a/v.mp4","type":"Video"},{"url":"https://a/i.png","type":"Image"}]"#), (json!("https://a/i.png"), json!("https://a/v.mp4")));
        assert_eq!(m(r#"[{"url":"https://a/x.mp3","type":"Audio"}]"#), (Value::Null, Value::Null));
        assert_eq!(m(r#"[{"url":"ftp://a/x"},{"url":"https://a/d"}]"#), (json!("https://a/d"), Value::Null));
        assert_eq!(m(r#""[]""#), (Value::Null, Value::Null));
    }
}
