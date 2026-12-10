//! De pagina's van een site (routes/posts.js): de voorpagina, het archief en
//! de pagina van één bericht.
//!
//! De voorpagina toont dezelfde berichten drie keer, als tijdlijn, als
//! leesstroom en als grid; de bezoeker kiest de weergave in de browser. Eerst
//! de vastgepinde berichten op hun plaats, dan de rest, nieuwste eerst, in
//! blokken van 72 ("meer laden").
//!
//! Een vriendenpost staat voor iedereen in de lijst, maar alleen wie hem mag
//! lezen krijgt hem met inhoud (`listing_row`). Een post voor alleen de mensen
//! erin staat er voor niemand in.

use std::sync::LazyLock;

use axum::http::StatusCode;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::access::{Viewer, listing_row, niet_direct_sql, post_entry, viewer_for};
use crate::ap::is_truthy;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, primary_site, render_page, row_object};
use crate::{js, page_data};

/// Zoveel berichten per blok op de voorpagina.
const FEED_PAGE: f64 = 72.0;

static HTTP_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());

/// `res.locals.movedTo`: de nieuwe plek van een verhuisde account (FEP-7628),
/// als het een http(s)-URL is.
pub fn moved_to(site: &Value) -> Option<String> {
    site.get("moved_to").filter(|m| is_truthy(m)).map(js::to_js_string).filter(|m| HTTP_URL.is_match(m))
}

/// De berichten van een site voor een lijst, met de kolommen van `SELECT p.*`
/// en de gebruikersnaam van de auteur.
fn listed_posts(conn: &Connection, sql_tail: &str, params: &[&dyn rusqlite::ToSql], v: &Viewer) -> rusqlite::Result<Vec<Value>> {
    let sql = format!(
        "SELECT p.*, u.username as author_username
         FROM posts p JOIN users u ON p.author_id = u.id
         WHERE p.site_id = ? AND p.status = 'published' AND {sql_tail}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params, row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|r| listing_row(conn, Value::Object(r), v)).collect()
}

/// `readerItems(site, rows, req, viewer)`: per bericht wat de leesstroom
/// toont, met het lijf alleen voor wie het mag lezen.
fn reader_items(conn: &Connection, state: &AppState, req: &PageRequest, site: &Value, rows: &[Value], v: &Viewer) -> rusqlite::Result<Value> {
    let is_admin = req.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god");
    let mut out = Vec::with_capacity(rows.len());
    for post in rows {
        let entry = post_entry(conn, post, v, |p| crate::post_body::render_post_body_html(conn, state.cfg.audio, site, p, is_admin))?;
        out.push(json!({ "post": post, "entry": entry }));
    }
    Ok(Value::Array(out))
}

/// Een waarde als parameter, zoals better-sqlite3 hem bond.
fn sql(v: &Value) -> rusqlite::types::Value {
    crate::db::bind_js(v).unwrap_or(rusqlite::types::Value::Null)
}

/// `GET /`: de voorpagina, of de welkomstpagina als er nog geen site is.
pub fn home(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else {
        let data = page_data! { "pageTitle": "Welcome", "bodyClass": "on-special" };
        return render_page(conn, state, req, StatusCode::OK, "pages/welcome", data);
    };
    let v = viewer_for(conn, req, Some(&site), None)?;
    let site_id = site.get("id").cloned().unwrap_or(Value::Null);
    let id = sql(&site_id);

    // Vastgepind eerst, op hun plaats (1 bovenaan); daarna de rest in blokken.
    let pinned_tail = format!("p.pinned > 0 AND {} ORDER BY p.pinned ASC, p.published_at DESC", niet_direct_sql("p."));
    let pinned = listed_posts(conn, &pinned_tail, &[&id], &v)?;

    let append = req.query.get("append").and_then(Value::as_str) == Some("1");
    // `Math.max(0, parseInt(req.query.offset, 10) || 0)`; better-sqlite3 bond
    // het als getal (REAL).
    let offset = match req.query.get("offset").map(|o| js::parse_int(&js::to_js_string(o))) {
        Some(n) if !n.is_nan() && n != 0.0 => n.max(0.0),
        _ => 0.0,
    };
    let tail = format!("p.pinned = 0 AND {} ORDER BY p.published_at DESC LIMIT ? OFFSET ?", niet_direct_sql("p."));
    let mut rows = listed_posts(conn, &tail, &[&id, &(FEED_PAGE + 1.0), &offset], &v)?;
    let has_more = rows.len() as f64 > FEED_PAGE;
    rows.truncate(FEED_PAGE as usize);
    let next_offset = js::json_number(offset + FEED_PAGE);
    let more_base = "";

    if append {
        let items = reader_items(conn, state, req, &site, &rows, &v)?;
        let mut data = Map::new();
        data.insert("posts".into(), Value::Array(rows));
        data.insert("hasMore".into(), has_more.into());
        data.insert("nextOffset".into(), next_offset);
        data.insert("moreBase".into(), more_base.into());
        data.insert("readerItems".into(), items);
        return render_page(conn, state, req, StatusCode::OK, "partials/home-append", data);
    }

    crate::stats::record_pageview(conn, &state.cfg, &js::to_js_string(&site_id), req);

    let moved = moved_to(&site);
    let moved_label = moved.as_deref().map(|m| {
        let (_, handle, _) = crate::ap::actor::actor_display(conn, &js::to_js_string(site.get("slug").unwrap_or(&Value::Null)), m);
        if handle.is_empty() { m.to_owned() } else { handle }
    });
    let all: Vec<Value> = pinned.iter().chain(rows.iter()).cloned().collect();
    let items = reader_items(conn, state, req, &site, &all, &v)?;
    let field = |k: &str| site.get(k).filter(|x| is_truthy(x)).cloned();
    let mut data = Map::new();
    data.insert("pinnedPosts".into(), Value::Array(pinned));
    data.insert("posts".into(), Value::Array(rows));
    data.insert("readerItems".into(), items);
    data.insert("hasMore".into(), has_more.into());
    data.insert("nextOffset".into(), next_offset);
    data.insert("moreBase".into(), more_base.into());
    data.insert("movedTo".into(), moved.into());
    data.insert("movedToLabel".into(), moved_label.into());
    data.insert("pageTitle".into(), site.get("title").cloned().unwrap_or(Value::Null));
    data.insert("socialDescr".into(), field("description").or_else(|| field("tagline")).unwrap_or(json!("")));
    data.insert("bodyClass".into(), "on-home".into());
    data.insert("pageJs".into(), "read tape".into());
    render_page(conn, state, req, StatusCode::OK, "pages/home", data)
}

const MONTHS: [&str; 12] =
    ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"];

/// `new Date(v)`: een getal is milliseconden, een tekst leest V8.
fn js_date(v: &Value) -> Option<jiff::Timestamp> {
    match v {
        Value::Number(n) => n.as_f64().and_then(js::epoch_ms),
        Value::String(s) => js::date_parse(s),
        _ => None,
    }
}

/// `GET /archive`: alle berichten per jaar en maand, nieuwste eerst.
///
/// Node groepeerde in een object (`grouped[jaar][maand]`) en sorteerde de
/// jaren in de view; hier komt de lijst al in die volgorde: de jaren zoals
/// `Object.keys(...).sort((a, b) => b - a)` ze zette, de maanden in de
/// volgorde waarin ze erbij kwamen. Een ongeldige datum is jaar `NaN` en maand
/// `undefined`, zoals in Node.
pub fn archive(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("No site"));
    };
    let sql = format!(
        "SELECT p.*, u.username as author_username
         FROM posts p JOIN users u ON p.author_id = u.id
         WHERE p.site_id = ? AND p.status = 'published' AND {}
         ORDER BY p.published_at DESC",
        niet_direct_sql("p.")
    );
    let mut stmt = conn.prepare(&sql)?;
    let posts = stmt.query_map([sql_param(site.get("id"))], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;

    let mut years: Vec<(String, Vec<(String, Vec<Value>)>)> = Vec::new();
    for post in &posts {
        let published = post.get("published_at").unwrap_or(&Value::Null);
        if !is_truthy(published) {
            continue;
        }
        let (year, month) = match js_date(published) {
            Some(ts) => {
                let d = ts.to_zoned(jiff::tz::TimeZone::system());
                (d.year().to_string(), MONTHS[d.month() as usize - 1].to_owned())
            }
            None => ("NaN".to_owned(), "undefined".to_owned()),
        };
        let y = match years.iter().position(|(k, _)| *k == year) {
            Some(i) => i,
            None => {
                years.push((year, Vec::new()));
                years.len() - 1
            }
        };
        let months = &mut years[y].1;
        match months.iter_mut().find(|(k, _)| *k == month) {
            Some((_, list)) => list.push(Value::Object(post.clone())),
            None => months.push((month, vec![Value::Object(post.clone())])),
        }
    }
    let mut order = js::object_key_order(&years.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    let num = |k: &String| k.parse::<f64>().unwrap_or(f64::NAN);
    js::v8_sort(&mut order, |a, b| num(b) - num(a));
    let grouped: Vec<Value> = order
        .iter()
        .filter_map(|k| years.iter().find(|(y, _)| y == k))
        .map(|(year, months)| {
            let months: Vec<Value> = months.iter().map(|(m, list)| json!({ "month": m, "posts": list })).collect();
            json!({ "year": year, "months": months })
        })
        .collect();

    let mut data = Map::new();
    data.insert("grouped".into(), Value::Array(grouped));
    data.insert("totalPosts".into(), posts.len().into());
    data.insert("pageTitle".into(), format!("Archive - {}", js::to_js_string(site.get("title").unwrap_or(&Value::Null))).into());
    data.insert("bodyClass".into(), "on-archive".into());
    render_page(conn, state, req, StatusCode::OK, "pages/archive", data)
}

fn sql_param(v: Option<&Value>) -> rusqlite::types::Value {
    sql(v.unwrap_or(&Value::Null))
}

/// Slugs die nooit een bericht zijn: daar hangt (of hing) een eigen route.
const RESERVED_SLUGS: [&str; 40] = [
    "auth", "admin", "login", "register", "logout", "archive", "search", "account", "sites", "comments", "posts", "media",
    "audio", "forum", "tag", "type", "user", "users", "artiesten", "leden", "favorieten", "feed.xml", "atom.xml",
    "sitemap.xml", "manifest.webmanifest", "sw.js", "favicon.ico", "favicon.svg", "assets", "authorize_interaction",
    "fediverse", "news", "following", "notifications", "blocking", "boosts", "paid", "push", "guardian", "read",
];

/// `/:slug` van Express: één segment, met of zonder slash erachter. `None`
/// als het pad niet zo is.
pub fn slug_segment(path: &str) -> Option<&str> {
    let rest = path.strip_prefix('/')?;
    let seg = rest.strip_suffix('/').unwrap_or(rest);
    (!seg.is_empty() && !seg.contains('/')).then_some(seg)
}

/// `new Date(v) - 0`: milliseconden, of NaN. `null` is 0.
fn js_date_ms(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        other => js_date(other).map_or(f64::NAN, |t| t.as_millisecond() as f64),
    }
}

/// `postNeighbors(site, post)`: het nieuwere en het oudere bericht, in de
/// volgorde van de voorpagina (vastgepind eerst).
pub fn post_neighbors(conn: &Connection, site: &Value, post: &Value) -> rusqlite::Result<(Value, Value)> {
    let sql = format!(
        "SELECT id, slug, title, pinned FROM posts
         WHERE site_id = ? AND status = 'published' AND {}
         ORDER BY (pinned = 0) ASC, pinned ASC, published_at DESC",
        niet_direct_sql("")
    );
    let mut stmt = conn.prepare(&sql)?;
    let ordered = stmt.query_map([sql_param(site.get("id"))], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
    let id = post.get("id");
    let idx = ordered.iter().position(|p| p.get("id") == id);
    let with_base = |p: &Map<String, Value>| {
        let mut p = p.clone();
        p.insert("_urlBase".into(), json!(""));
        Value::Object(p)
    };
    let newer = idx.filter(|&i| i > 0).map(|i| with_base(&ordered[i - 1])).unwrap_or(Value::Null);
    let older = idx.filter(|&i| i + 1 < ordered.len()).map(|i| with_base(&ordered[i + 1])).unwrap_or(Value::Null);
    Ok((newer, older))
}

/// `parseTags(raw)` van de verwante berichten: `JSON.parse` van de tekst,
/// en alleen een lijst telt. Node gaf hier de al geparste tags van de post
/// mee, dus die gaan eerst door `String()`, zoals `JSON.parse` dat deed.
fn parse_tags(raw: &Value) -> Vec<String> {
    if !is_truthy(raw) {
        return Vec::new();
    }
    match serde_json::from_str::<Value>(&js::to_js_string(raw)) {
        Ok(Value::Array(list)) => list.iter().map(|t| match t {
            Value::Null => "null".to_owned(),
            t => js::to_js_string(t),
        }).collect(),
        _ => Vec::new(),
    }
}

/// De drie verwante berichten: zelfde tags eerst, anders de nieuwste.
fn related_posts(conn: &Connection, site: &Value, post: &Value) -> rusqlite::Result<Value> {
    let sql = format!(
        "SELECT id, slug, title, cover_image_url, cover_video_url, published_at, tags, nsfw, content_warning
         FROM posts
         WHERE site_id = ? AND status = 'published' AND id != ? AND {}
         ORDER BY published_at DESC LIMIT 50",
        niet_direct_sql("")
    );
    let mut stmt = conn.prepare(&sql)?;
    let candidates = stmt
        .query_map([sql_param(site.get("id")), sql_param(post.get("id"))], row_object)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mine: std::collections::HashSet<String> = parse_tags(post.get("tags").unwrap_or(&Value::Null)).into_iter().collect();
    let picked: Vec<Map<String, Value>> = if mine.is_empty() {
        candidates.into_iter().take(3).collect()
    } else {
        let overlap = |p: &Map<String, Value>| {
            parse_tags(p.get("tags").unwrap_or(&Value::Null)).iter().filter(|t| mine.contains(*t)).count() as f64
        };
        let mut with: Vec<(f64, Map<String, Value>)> =
            candidates.iter().map(|p| (overlap(p), p.clone())).filter(|(n, _)| *n > 0.0).collect();
        js::v8_sort(&mut with, |(na, a), (nb, b)| {
            let d = nb - na;
            if d != 0.0 {
                return d;
            }
            js_date_ms(b.get("published_at").unwrap_or(&Value::Null)) - js_date_ms(a.get("published_at").unwrap_or(&Value::Null))
        });
        if with.len() >= 3 {
            with.into_iter().take(3).map(|(_, p)| p).collect()
        } else {
            let ids: Vec<Option<Value>> = with.iter().map(|(_, p)| p.get("id").cloned()).collect();
            let filler = candidates.into_iter().filter(|p| !ids.contains(&p.get("id").cloned()));
            with.into_iter().map(|(_, p)| p).chain(filler).take(3).collect()
        }
    };
    Ok(Value::Array(
        picked
            .into_iter()
            .map(|mut p| {
                p.shift_remove("tags");
                p.insert("_urlBase".into(), json!(""));
                Value::Object(p)
            })
            .collect(),
    ))
}

/// `?u=` van /paid/unlock: een kort geldig, ondertekend bewijs dat deze
/// bezoeker deze betaalde post net ontgrendelde.
fn unlocked_by_query(req: &PageRequest, site: &Value, post: &Value) -> bool {
    let Some(u) = req.query.get("u").filter(|u| is_truthy(u)) else { return false };
    let Some(blob) = crate::paid::verify_blob(&js::to_js_string(u)) else { return false };
    let string_of = |v: Option<&Value>| v.map_or_else(|| "undefined".to_owned(), js::to_js_string);
    blob.get("purpose").and_then(Value::as_str) == Some("unlocked")
        && blob.get("siteId") == site.get("id")
        && string_of(blob.get("post")) == string_of(post.get("slug"))
}

/// `GET /:slug`: één bericht. `None` als Express verder zocht (`next()`):
/// een gereserveerd woord, een onbekende slug, of een post voor alleen de
/// mensen erin.
pub fn post_page(conn: &Connection, state: &AppState, req: &PageRequest, slug: &str) -> rusqlite::Result<Option<Reply>> {
    if RESERVED_SLUGS.contains(&slug) {
        return Ok(None);
    }
    let Some(site) = primary_site(conn)?.map(Value::Object) else { return Ok(None) };
    let found = conn
        .query_row(
            "SELECT p.*, u.username as author_username, u.avatar_url as author_avatar
             FROM posts p JOIN users u ON p.author_id = u.id
             WHERE p.site_id = ? AND p.slug = ?",
            rusqlite::params![sql_param(site.get("id")), slug],
            row_object,
        )
        .optional()?;
    let Some(mut post) = found else { return Ok(None) };
    let post_value = Value::Object(post.clone());
    let session_user = req.user.as_ref().filter(|u| is_truthy(u));
    let can_edit = session_user.is_some() && crate::access::can_edit_post(conn, session_user, &post_value, Some(&site))?;

    if post.get("status").and_then(Value::as_str) != Some("published") && !can_edit {
        return Ok(Some(Reply::new().status(StatusCode::FORBIDDEN).send("Not published")));
    }
    // Alleen voor de mensen erin: voor iedereen behalve de maker de 404 van
    // een onbekende slug.
    if post.get("ap_visibility").and_then(Value::as_str) == Some("direct") && !can_edit {
        return Ok(None);
    }

    // De betaalde poort gaat voor de vriendenpoort: een post die allebei is,
    // gaat open met een passkey en niet met een login.
    let truthy = |k: &str| post.get(k).is_some_and(is_truthy);
    if truthy("paid") && !can_edit && !unlocked_by_query(req, &site, &post_value) {
        let (newer, older) = post_neighbors(conn, &site, &post_value)?;
        let audio = paid_open_audio_html(conn, state, req, &site, &post_value);
        let title = post.get("title").filter(|t| is_truthy(t)).cloned();
        let mut data = Map::new();
        data.insert("pageJs".into(), format!("paid-gate{}", if audio.is_empty() { "" } else { " tape" }).into());
        data.insert("pageTitle".into(), title.clone().unwrap_or(json!("Voor supporters")));
        data.insert("bodyClass".into(), "on-special".into());
        data.insert("pgTitle".into(), title.unwrap_or(json!("")));
        data.insert("pgTeaser".into(), crate::post_body::paid_teaser(&post_value, 280).into());
        data.insert("pgAudio".into(), audio.into());
        data.insert("pgCents".into(), crate::paid::required_cents(conn, site.get("id").unwrap_or(&Value::Null), &post_value)?);
        data.insert("pgSlug".into(), post.get("slug").cloned().unwrap_or(Value::Null));
        data.insert("pgPatronUrl".into(), crate::paid::patreon_url(conn, site.get("id").unwrap_or(&Value::Null))?);
        data.insert("newerPost".into(), newer);
        data.insert("olderPost".into(), older);
        return render_page(conn, state, req, StatusCode::OK, "pages/paid-gate", data).map(Some);
    }

    // Een vriendenpost: ingelogd, of via OpenWebAuth een volger van de site.
    let fedi_follower = match &req.owa_actor {
        Some(a) => crate::access::is_follower_of(conn, site.get("slug").unwrap_or(&Value::Null), a)?,
        None => false,
    };
    if truthy("fan_only") && session_user.is_none() && !fedi_follower {
        let (newer, older) = post_neighbors(conn, &site, &post_value)?;
        let title = post.get("title").filter(|t| is_truthy(t)).cloned();
        let mut data = Map::new();
        data.insert("pageTitle".into(), title.clone().unwrap_or(json!("Alleen voor fans")));
        data.insert("bodyClass".into(), "on-special".into());
        data.insert("fgTitle".into(), title.unwrap_or(json!("")));
        data.insert("fgNext".into(), format!("/{}", js::to_js_string(post.get("slug").unwrap_or(&Value::Null))).into());
        data.insert("owaError".into(), req.query.get("owa_error").is_some_and(is_truthy).into());
        data.insert("newerPost".into(), newer);
        data.insert("olderPost".into(), older);
        return render_page(conn, state, req, StatusCode::OK, "pages/fan-gate", data).map(Some);
    }

    if post.get("status").and_then(Value::as_str) == Some("published") {
        crate::stats::record_post_view(conn, &state.cfg, &post_value, req);
    }

    let is_admin = req.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god");
    let body = crate::post_body::render_post_body_html(conn, state.cfg.audio, &site, &post_value, is_admin)?;
    post.insert("content_html".into(), body.into());
    let tags = match post.get("tags").filter(|t| is_truthy(t)) {
        Some(raw) => serde_json::from_str::<Value>(&js::to_js_string(raw)).unwrap_or(json!([])),
        None => json!([]),
    };
    post.insert("tags".into(), tags);
    let post_value = Value::Object(post.clone());

    let (newer, older) = post_neighbors(conn, &site, &post_value)?;
    let related = related_posts(conn, &site, &post_value)?;

    let base = crate::http::request::Origin::of(&state.cfg, &req.headers).base_url;
    // Een fout bij de reacties breekt de pagina niet, zoals in Node.
    let fediverse = crate::interactions::get_interactions(conn, post.get("id").unwrap_or(&Value::Null), &base, &site)
        .unwrap_or_else(|e| {
            tracing::warn!("reacties bij {slug}: {e}");
            json!({ "thread": [], "likeCount": 0, "announceCount": 0, "total": 0 })
        });
    let can_manage = session_user.is_some() && crate::render::can_admin_site(conn, session_user, Some(&site))?;
    let site_avatar = site.get("profile_photo").filter(|p| is_truthy(p)).cloned().unwrap_or(Value::Null);
    let content = post.get("content").filter(|c| is_truthy(c)).map(js::to_js_string).unwrap_or_default();
    let playable = crate::ap::music::has_playable_audio(conn, &content, &sql_param(site.get("id")));
    let music_ld = crate::music_meta::build(conn, &base, &site, &post_value)?;
    let poll = crate::poll_view::own_poll_view(conn, &post_value)?;

    let field = |k: &str| post.get(k).filter(|v| is_truthy(v)).cloned();
    let title = format!(
        "{} - {}",
        js::to_js_string(post.get("title").unwrap_or(&json!("undefined"))),
        js::to_js_string(site.get("title").unwrap_or(&json!("undefined")))
    );
    let mut data = Map::new();
    data.insert("pageJs".into(), "post reply-editor tape".into());
    data.insert("poll".into(), poll);
    data.insert("post".into(), post_value.clone());
    data.insert("newerPost".into(), newer);
    data.insert("olderPost".into(), older);
    data.insert("relatedPosts".into(), related);
    data.insert("fediverse".into(), fediverse);
    data.insert("canManageSite".into(), can_manage.into());
    data.insert("siteAvatar".into(), site_avatar);
    data.insert("postHasPlayableAudio".into(), playable.into());
    data.insert("musicLd".into(), music_ld);
    data.insert("pageTitle".into(), title.into());
    data.insert("socialDescr".into(), field("excerpt").unwrap_or(json!("")));
    data.insert("socialImage".into(), field("cover_image_url").unwrap_or(json!("")));
    data.insert("bodyClass".into(), "on-post".into());
    render_page(conn, state, req, StatusCode::OK, "pages/post", data).map(Some)
}

/// `paidOpenAudioHtml(site, post, req)`: de muziek van een betaalde post op de
/// poort zelf, maar alleen als ELK nummer waar hij naar wijst open staat. De
/// tekst komt hier niet langs: het lijf krijgt alleen de audio-shortcodes.
fn paid_open_audio_html(conn: &Connection, state: &AppState, req: &PageRequest, site: &Value, post: &Value) -> String {
    static CODES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(?:track|album|playlist):[^\]]+\]\]").unwrap());
    let content = post.get("content").filter(|c| is_truthy(c)).map(js::to_js_string).unwrap_or_default();
    if !crate::paid::post_audio_fedi_open(conn, site.get("id").unwrap_or(&Value::Null), &content) {
        return String::new();
    }
    let codes: Vec<&str> = CODES.find_iter(&content).map(|m| m.as_str()).collect();
    if codes.is_empty() {
        return String::new();
    }
    let only_music = codes.join("\n");
    let mut p = post.clone();
    if let Value::Object(m) = &mut p {
        m.insert("content".into(), only_music.clone().into());
        m.insert("content_rendered".into(), only_music.into());
    }
    let is_admin = req.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god");
    crate::post_body::render_post_body_html(conn, state.cfg.audio, site, &p, is_admin).unwrap_or_default()
}
