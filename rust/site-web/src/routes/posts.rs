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

use axum::extract::State;
use axum::http::{HeaderName, StatusCode};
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
        let entry = post_entry(conn, post, v, |p| body_html(conn, state, site, p, is_admin))?;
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

/// `parseTags(raw)` / `eigenTags(raw)`: sleutels zonder pure nummers (`#12`).
fn sleutels(tags: impl IntoIterator<Item = Value>) -> std::collections::HashSet<String> {
    tags.into_iter()
        .map(|t| crate::ap::text::tag_key(&t))
        .filter(|k| !k.is_empty() && !k.bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

fn eigen_tags(raw: &Value) -> std::collections::HashSet<String> {
    match raw {
        Value::Array(list) => sleutels(list.iter().cloned()),
        Value::String(s) => sleutels(crate::ap::text::normalize_tags(Some(s))),
        _ => std::collections::HashSet::new(),
    }
}

/// `noteTags(html)` uit `services/related-posts.js`.
fn note_tags(html: &str) -> std::collections::HashSet<String> {
    static BLOCK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)</?(?:br|p|div|li|ul|ol|blockquote|h[1-6])(?-u:\b)[^>]*>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let s = BLOCK.replace_all(html, " ");
    let s = TAG.replace_all(&s, "");
    let list = crate::ap::text::hashtags_in(&s).into_iter().map(Value::String);
    sleutels(list)
}

/// `eigenTitel(p)` uit `services/related-posts.js`: voor posts zonder titel
/// alleen als ze openbaar zijn (`shaer-8zew`).
fn eigen_titel(p: &Map<String, Value>) -> Value {
    static LAST_WORD: LazyLock<Regex> = LazyLock::new(|| crate::ap::text::js_re(r"[JS_SPACE]+[^JS_SPACE]*$"));
    if let Some(title) = p.get("title").filter(|t| is_truthy(t)) {
        return title.clone();
    }
    let vis = p.get("ap_visibility").filter(|v| is_truthy(v)).map(js::to_js_string);
    let openbaar = !p.get("fan_only").is_some_and(is_truthy) && vis.as_deref().unwrap_or("public") == "public";
    if !openbaar {
        return json!("");
    }
    let content = p.get("content").filter(|c| is_truthy(c)).map(js::to_js_string).unwrap_or_default();
    let tekst = super::circle::tidy_snippet(&super::circle::html_to_text(&content));
    if js::utf16_len(&tekst) > 64 {
        let cut = js::slice_utf16(&tekst, 63);
        json!(format!("{}…", LAST_WORD.replace(cut, "")))
    } else {
        json!(tekst)
    }
}

/// De drie verwante berichten: uit eigen posts én de Cirkel (`shaer-69g2`),
/// gedeelde tags eerst en anders dichtstbij `rond` (`shaer-m9ba`).
fn related_posts(
    conn: &Connection,
    state: &AppState,
    req: &PageRequest,
    site: &Value,
    post: &Value,
    newer: &Value,
    older: &Value,
) -> rusqlite::Result<Value> {
    let rond = post
        .get("published_at")
        .filter(|v| is_truthy(v))
        .or_else(|| post.get("created_at").filter(|v| is_truthy(v)));
    let buren: std::collections::HashSet<Value> = [post.get("id"), newer.get("id"), older.get("id")]
        .into_iter()
        .flatten()
        .filter(|v| is_truthy(v))
        .cloned()
        .collect();
    let eigen_sql = |volgorde: &str| {
        format!(
            "SELECT id, slug, title, content, cover_image_url, cover_video_url, published_at, tags, nsfw, content_warning, fan_only, ap_visibility
             FROM posts
             WHERE site_id = ? AND status = 'published' AND {}
             ORDER BY {volgorde} LIMIT 50",
            niet_direct_sql("")
        )
    };
    let mut eigen_rijen: Vec<Map<String, Value>> = Vec::new();
    let mut eigen_seen: std::collections::HashSet<Value> = std::collections::HashSet::new();
    let mut push_eigen = |rows: Vec<Map<String, Value>>| {
        for r in rows {
            let Some(id) = r.get("id") else { continue };
            if buren.contains(id) || !eigen_seen.insert(id.clone()) {
                continue;
            }
            eigen_rijen.push(r);
        }
    };
    {
        let mut stmt = conn.prepare(&eigen_sql("published_at DESC"))?;
        let rows = stmt.query_map([sql_param(site.get("id"))], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
        push_eigen(rows);
    }
    if let Some(rond_v) = rond {
        let mut stmt = conn.prepare(&eigen_sql("ABS(julianday(published_at) - julianday(?)) ASC"))?;
        let rows = stmt
            .query_map(rusqlite::params![sql_param(site.get("id")), sql_param(Some(rond_v))], row_object)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        push_eigen(rows);
    }
    let eigen: Vec<(Map<String, Value>, std::collections::HashSet<String>)> = eigen_rijen
        .into_iter()
        .map(|mut p| {
            let title = eigen_titel(&p);
            let tags = p.shift_remove("tags").unwrap_or(Value::Null);
            p.shift_remove("content");
            p.insert("title".into(), title);
            p.insert("_urlBase".into(), json!(""));
            (p, eigen_tags(&tags))
        })
        .collect();

    let mut cirkel: Vec<(Map<String, Value>, std::collections::HashSet<String>)> = Vec::new();
    if crate::sites::ap_enabled(conn)? {
        let site_slug = site.get("slug").filter(|s| is_truthy(s)).map(js::to_js_string).unwrap_or_default();
        let base = crate::http::request::Origin::of(&state.cfg, &req.headers).base_url;
        let ik = crate::ap::actor_id(base.trim_end_matches('/'), &site_slug);
        let mut c_rijen: Vec<Map<String, Value>> = Vec::new();
        let mut c_seen: std::collections::HashSet<Value> = std::collections::HashSet::new();
        let mut push_c = |rows: Vec<Map<String, Value>>| {
            for r in rows {
                let Some(id) = r.get("id") else { continue };
                if c_seen.insert(id.clone()) {
                    c_rijen.push(r);
                }
            }
        };
        push_c(super::circle::cirkel_posts(conn, &site_slug, 50.0, 0.0));
        if let Some(rond_v) = rond {
            let moment = js::to_js_string(rond_v);
            push_c(super::circle::cirkel_near(conn, &site_slug, &moment, 50.0));
        }
        for r in c_rijen {
            let author_uri = r.get("author_uri").filter(|v| is_truthy(v)).map(js::to_js_string).unwrap_or_default();
            if author_uri == ik
                || crate::sites::pap_actor_suspended(conn, state.cfg.pap, state.cfg.public_base_url.as_deref(), &author_uri)?
            {
                continue;
            }
            let mut kaart = super::circle::cirkel_card(&r);
            if !kaart.get("external_url").is_some_and(is_truthy) {
                continue;
            }
            if kaart.get("nsfw").is_some_and(is_truthy)
                && let Some(cw) = kaart.get("content_warning").filter(|v| is_truthy(v)).cloned()
            {
                kaart.insert("title".into(), cw);
            }
            let tags = note_tags(&r.get("content").filter(|v| is_truthy(v)).map(js::to_js_string).unwrap_or_default());
            cirkel.push((kaart, tags));
        }
    }

    let mine = eigen_tags(post.get("tags").unwrap_or(&Value::Null));
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Van {
        Eigen,
        Cirkel,
    }
    struct Cand {
        p: Map<String, Value>,
        van: Van,
        raak: f64,
        tijd: f64,
    }
    let tijd = |v: Option<&Value>| -> f64 {
        match v.filter(|v| is_truthy(v)) {
            None => 0.0,
            Some(v) => js::db_date_parse(&js::to_js_string(v)).map_or(0.0, |t| t.as_millisecond() as f64),
        }
    };
    let mut alles: Vec<Cand> = Vec::with_capacity(eigen.len() + cirkel.len());
    for (p, tags) in eigen {
        let raak = tags.iter().filter(|k| mine.contains(*k)).count() as f64;
        let t = tijd(p.get("published_at"));
        alles.push(Cand { p, van: Van::Eigen, raak, tijd: t });
    }
    for (p, tags) in cirkel {
        let raak = tags.iter().filter(|k| mine.contains(*k)).count() as f64;
        let t = tijd(p.get("published_at"));
        alles.push(Cand { p, van: Van::Cirkel, raak, tijd: t });
    }
    js::v8_sort(&mut alles, |a, b| {
        let d = b.raak - a.raak;
        if d != 0.0 { d } else { b.tijd - a.tijd }
    });

    let mut uit: Vec<Cand> = Vec::new();
    let mut rest: Vec<Cand> = Vec::new();
    for item in alles {
        if item.raak > 0.0 && uit.len() < 3 {
            uit.push(item);
        } else if item.raak == 0.0 {
            rest.push(item);
        }
    }
    let anker = rond.and_then(|v| js::db_date_parse(&js::to_js_string(v)).map(|t| t.as_millisecond() as f64));
    if let Some(ank) = anker {
        js::v8_sort(&mut rest, |a, b| {
            let d = (a.tijd - ank).abs() - (b.tijd - ank).abs();
            if d != 0.0 { d } else { b.tijd - a.tijd }
        });
    }
    while uit.len() < 3 && !rest.is_empty() {
        let ne = uit.iter().filter(|x| x.van == Van::Eigen).count();
        let nc = uit.iter().filter(|x| x.van == Van::Cirkel).count();
        let minst = if ne == nc {
            None
        } else if ne < nc {
            Some(Van::Eigen)
        } else {
            Some(Van::Cirkel)
        };
        let i = minst.and_then(|m| rest.iter().position(|x| x.van == m)).unwrap_or(0);
        uit.push(rest.remove(i));
    }
    Ok(Value::Array(uit.into_iter().map(|c| Value::Object(c.p)).collect()))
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
    let body = body_html(conn, state, &site, &post_value, is_admin)?;
    post.insert("content_html".into(), body.into());
    let tags = match post.get("tags").filter(|t| is_truthy(t)) {
        Some(raw) => serde_json::from_str::<Value>(&js::to_js_string(raw)).unwrap_or(json!([])),
        None => json!([]),
    };
    post.insert("tags".into(), tags);
    let post_value = Value::Object(post.clone());

    let (newer, older) = post_neighbors(conn, &site, &post_value)?;
    let related = related_posts(conn, state, req, &site, &post_value, &newer, &older)?;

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
    body_html(conn, state, site, &p, is_admin).unwrap_or_default()
}

/// `renderPostBodyHtml(site, post, req)`: het lijf, en de eigen video's erin
/// met hun maat en zo nodig een kaartje (`renderVideos`, shaer-3y5a.1).
fn body_html(conn: &Connection, state: &AppState, site: &Value, post: &Value, is_admin: bool) -> rusqlite::Result<String> {
    let html = crate::post_body::render_post_body_html(conn, state.cfg.audio, site, post, is_admin)?;
    let planned = post.get("status").and_then(Value::as_str) == Some("scheduled");
    crate::video_store::render_videos(conn, &state.cfg, &html, None, planned, jiff::Timestamp::now().as_millisecond())
}

// ── Post-CRUD (src/routes/posts.js) ─────────────────────────────────────────

const KEUZE_TYPES: [&str; 6] = ["post", "foto", "video", "album", "playlist", "mixtape"];
const POST_TYPES: [&str; 7] = ["post", "foto", "video", "album", "playlist", "mixtape", "audio"];
const POLL_DURATIONS: [i64; 8] = [300, 1800, 3600, 21600, 43200, 86400, 259200, 604800];

fn is_reserved_slug(slug: &str) -> bool {
    RESERVED_SLUGS.contains(&slug)
}

fn slugify(raw: &str) -> String {
    static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    NON_ALNUM.replace_all(&raw.to_ascii_lowercase(), "-").trim_matches('-').to_owned()
}

fn unique_slug(conn: &Connection, site_id: &str, base: &str, except_id: Option<&str>) -> rusqlite::Result<String> {
    let mut candidate = base.to_owned();
    let mut n = 2usize;
    loop {
        let taken: Option<String> = match except_id {
            Some(eid) => conn
                .query_row(
                    "SELECT id FROM posts WHERE site_id = ? AND slug = ? AND id != ?",
                    rusqlite::params![site_id, candidate, eid],
                    |r| r.get(0),
                )
                .optional()?,
            None => conn
                .query_row(
                    "SELECT id FROM posts WHERE site_id = ? AND slug = ?",
                    rusqlite::params![site_id, candidate],
                    |r| r.get(0),
                )
                .optional()?,
        };
        if taken.is_none() {
            return Ok(candidate);
        }
        candidate = format!("{base}-{n}");
        n += 1;
    }
}

fn parse_pinned_rank(raw: Option<&Value>) -> i64 {
    raw.map(js::to_js_string)
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&n| n >= 0)
        .unwrap_or(0)
}

fn parse_poll_form(body: &Map<String, Value>) -> Option<String> {
    if !body.get("poll_enabled").is_some_and(crate::ap::is_truthy) {
        return None;
    }
    let raw_opts: Vec<String> = match body.get("poll_option") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.iter().map(js::to_js_string).collect(),
        Some(v) => vec![js::to_js_string(v)],
    };
    let mut options = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for o in raw_opts {
        let name: String = o.trim().chars().take(100).collect();
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        options.push(json!({ "name": name }));
        if options.len() >= 8 {
            break;
        }
    }
    if options.len() < 2 {
        return None;
    }
    let dur = body.get("poll_duration").map(js::to_js_string).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(86400);
    let secs = if POLL_DURATIONS.contains(&dur) { dur } else { 86400 };
    let end = jiff::Timestamp::from_millisecond(jiff::Timestamp::now().as_millisecond() + secs * 1000).ok()?;
    let end_iso = js::iso(end)?;
    Some(
        json!({
            "multiple": body.get("poll_multiple").is_some_and(crate::ap::is_truthy),
            "options": options,
            "endTime": end_iso,
            "closed": false,
        })
        .to_string(),
    )
}

fn valid_bcp47(raw: Option<&Value>, fallback: &str) -> String {
    static LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z]{2,4})?$").unwrap());
    let s = raw.map(js::to_js_string).unwrap_or_default();
    if LANG_RE.is_match(&s) { s } else { fallback.to_owned() }
}

fn tags_json(raw: Option<&Value>) -> String {
    let list: Vec<String> = raw
        .map(js::to_js_string)
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
}

fn post_base_url(state: &AppState, headers: &axum::http::HeaderMap) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| crate::http::request::Origin::of(&state.cfg, headers).base_url)
}

fn spawn_bake_mentions(state: AppState, post_id: String, raw_content: String) {
    tokio::spawn(async move {
        let html = crate::ap::publish::bake_post_content_with_mentions(&state, &raw_content).await;
        let _ = state
            .db
            .run(move |conn| {
                let _ = conn.execute("UPDATE posts SET content_rendered = ? WHERE id = ?", rusqlite::params![html, post_id]);
                Ok(())
            })
            .await;
    });
}

fn load_full_site(conn: &Connection, site_id: &str) -> rusqlite::Result<Option<Value>> {
    conn.query_row("SELECT * FROM sites WHERE id = ?", [site_id], row_object)
        .optional()
        .map(|o| o.map(Value::Object))
}

/// `POST /posts/upload-image`.
pub async fn upload_image(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access, json_reply, read_image_multipart};
    let (page, _site, parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dir = state.cfg.post_images_path.clone();
    let (_, uploaded) = match read_image_multipart(&state, parts, raw_body, "image", "", &dir, "Only image files allowed").await {
        Ok(x) => x,
        Err(e) => {
            // Niet te lezen, dus niet bewaard (shaer-5la3): 422.
            let status = if e == crate::media_privacy::STRIP_FAILED { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::BAD_REQUEST };
            return json_reply(status, json!({ "error": e }), &method, &hdrs);
        }
    };
    let Some((name, size, mime)) = uploaded else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "No file" }), &method, &hdrs);
    };
    let url = format!("/media/post-images/{name}");
    let src = dir.join(&name);
    let mut video: Option<String> = None;
    if crate::audio_transcode::is_animated_webp(&src) {
        let stem = std::path::Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or(&name);
        let base_name = format!("{stem}-v");
        if let Some(vp) = crate::audio_transcode::animated_webp_to_video(&src, &dir, &base_name).await
            && let Some(vname) = vp.file_name().and_then(|s| s.to_str())
        {
            video = Some(format!("/media/post-images/{vname}"));
        }
    }
    json_reply(StatusCode::OK, json!({ "url": url, "video": video, "size": size, "mime": mime }), &method, &hdrs)
}

/// `POST /posts/upload-reply-media`.
pub async fn upload_reply_media(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use axum::extract::FromRequest;
    use super::admin_common::{Gate, access, json_reply};
    let (page, _site, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let req = axum::extract::Request::from_parts(parts, raw_body);
    let mut mp = match axum::extract::Multipart::from_request(req, &state).await {
        Ok(m) => m,
        Err(e) => return json_reply(StatusCode::BAD_REQUEST, json!({ "error": e.to_string() }), &method, &hdrs),
    };
    let mut picked: Option<(String, String, Vec<u8>)> = None;
    while let Ok(Some(mut field)) = mp.next_field().await {
        if field.name() != Some("media") || field.file_name().is_none() {
            continue;
        }
        let orig = field.file_name().unwrap_or("").to_owned();
        let mime = field.content_type().unwrap_or("").to_owned();
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > 25 * 1024 * 1024 {
                return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "File too large" }), &method, &hdrs);
            }
            buf.extend_from_slice(&chunk);
        }
        if !buf.is_empty() {
            picked = Some((orig, mime, buf));
            break;
        }
    }
    let Some((orig, mime, bytes)) = picked else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "No file" }), &method, &hdrs);
    };
    if !(mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/")) {
        return json_reply(
            StatusCode::BAD_REQUEST,
            json!({ "error": "Media must be an image, audio or video file" }),
            &method,
            &hdrs,
        );
    }
    let ext = std::path::Path::new(&orig)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    let filename = format!("{}{ext}", crate::random::uuid_v4());
    let dir = state.cfg.reply_media_path.clone();
    let dest = dir.join(&filename);
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&dest, &bytes)) {
        return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": e.to_string() }), &method, &hdrs);
    }
    // Wat er naast het beeld of geluid in zit -- de plek waar het gemaakt is --
    // gaat eruit voordat het onder /media komt (shaer-5la3). Lukt dat niet, dan
    // bewaren we het niet.
    if !crate::media_privacy::strip_upload(&dest, &ext).await {
        return json_reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": crate::media_privacy::STRIP_FAILED }),
            &method,
            &hdrs,
        );
    }
    if mime.starts_with("video/") {
        crate::video_transcode::enqueue(&state.cfg, &dest).await;
    }
    let short_name: String = orig.chars().take(120).collect();
    json_reply(
        StatusCode::OK,
        json!({ "url": format!("/media/reply-media/{filename}"), "mediaType": mime, "name": short_name }),
        &method,
        &hdrs,
    )
}

/// `GET /posts/new`.
pub async fn new_form(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access};
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let user = page.user.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(sid) = site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let Some(site) = load_full_site(conn, sid)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            if !crate::render::can_create_post(conn, user.as_ref(), Some(&site))? {
                return Ok(Reply::new().status(StatusCode::FORBIDDEN).send("No permission"));
            }
            let post_obj = json!({
                "id": crate::random::uuid_v4(),
                "title": "", "slug": "", "content": "", "excerpt": "",
                "status": "draft", "pinned": 0, "tags": [],
                "cover_image_url": "",
            });
            let data = page_data! {
                "pageJs": "post-edit playlist-editor",
                "post": post_obj,
                "isNew": true,
                "keuzeTypes": KEUZE_TYPES,
                "pageTitle": "New post",
                "bodyClass": "on-special",
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/post-edit", data)
        })
        .await;
    super::respond(&state, res, &method, &hdrs)
}

/// `POST /posts/create`.
pub async fn create(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access};
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match super::read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let lang_fallback = crate::i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let user = page.user.clone();
    let base = post_base_url(&state, &hdrs);
    let hx = hdrs.contains_key("hx-request");
    let st = state.clone();
    let h_c = hdrs.clone();

    enum Outcome {
        Forbidden,
        Locked(String),
        BadSlug,
        Ok { post_id: String, slug: String, site_slug: String, clean_content: String, federate: bool },
    }

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Outcome> {
            let Some(sid) = site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) else {
                return Ok(Outcome::Forbidden);
            };
            let Some(site) = load_full_site(conn, sid)? else {
                return Ok(Outcome::Forbidden);
            };
            if !crate::render::can_create_post(conn, user.as_ref(), Some(&site))? {
                return Ok(Outcome::Forbidden);
            }
            if let Some(m) = crate::ap::publish::moved_lock(site.get("moved_to").and_then(Value::as_str)) {
                return Ok(Outcome::Locked(m));
            }
            let title = body.get("title").map(js::to_js_string).unwrap_or_default();
            let raw_slug = body.get("slug").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| title.clone());
            let mut final_slug = slugify(&raw_slug);
            if final_slug.is_empty() {
                return Ok(Outcome::BadSlug);
            }
            if is_reserved_slug(&final_slug) {
                final_slug = format!("{final_slug}-post");
            }
            let final_slug = unique_slug(conn, sid, &final_slug, None)?;
            let raw_type = body.get("type").map(js::to_js_string).unwrap_or_default();
            let final_type = if POST_TYPES.contains(&raw_type.as_str()) { raw_type.as_str() } else { "post" };
            let content = body.get("content").map(js::to_js_string).unwrap_or_default();
            let clean_content = crate::html_sanitize::sanitize(&content);
            let excerpt = body.get("excerpt").map(js::to_js_string).unwrap_or_default();
            let cover_image_url = body.get("cover_image_url").map(js::to_js_string).filter(|s| !s.is_empty());
            let cover_video_url = body.get("cover_video_url").map(js::to_js_string).filter(|s| !s.is_empty());
            let cover_alt: Option<String> = body
                .get("cover_alt")
                .map(js::to_js_string)
                .map(|s| s.trim().chars().take(1500).collect::<String>())
                .filter(|s| !s.is_empty());
            let language = valid_bcp47(body.get("language"), lang_fallback);
            let pinned = parse_pinned_rank(body.get("pinned"));
            let tags = tags_json(body.get("tags"));
            let noindex = if body.get("noindex").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            let fan_only = if body.get("fan_only").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            let premium = crate::render::premium_unlocked(conn, &st.cfg)?;
            let paid = if premium && body.get("paid").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            let paid_eur = body.get("paid_min_eur").map(js::to_js_string).unwrap_or_default().replace(',', ".");
            let paid_min_cents = if paid != 0 && !paid_eur.trim().is_empty() {
                paid_eur.trim().parse::<f64>().ok().map(|f| (f * 100.0).round() as i64)
            } else {
                None
            };
            let nsfw = if body.get("nsfw").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            let cw: String = body.get("content_warning").map(js::to_js_string).unwrap_or_default().trim().chars().take(200).collect();
            let poll_json = parse_poll_form(&body);
            let post_id = crate::random::uuid_v4();
            let now_ts = jiff::Timestamp::now();
            let now = js::iso(now_ts).unwrap_or_default();
            let raw_status = body.get("status").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "draft".into());
            let mut final_status = raw_status.clone();
            let mut published_at = (final_status == "published").then(|| now.clone());
            let mut publish_at: Option<String> = None;
            if body.get("schedule_enabled").is_some_and(crate::ap::is_truthy)
                && final_status == "published"
                && let Some(pa_raw) = body.get("publish_at").map(js::to_js_string)
                && let Some(pa) = js::date_parse(&pa_raw)
                && pa > now_ts
            {
                final_status = "scheduled".into();
                publish_at = js::iso(pa);
                published_at = None;
            }
            // Een video die nog omgezet wordt: de post gaat vanzelf live als hij klaar is.
            if final_status == "published" && crate::video_store::waits_for_video(conn, &clean_content)? {
                final_status = "scheduled".into();
                publish_at = Some(now.clone());
                published_at = None;
            }
            let author_id = user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
            let author_name = user.as_ref().and_then(|u| u.get("username")).map(js::to_js_string).unwrap_or_default();
            let stored_title = if title.is_empty() { final_slug.clone() } else { title.clone() };
            let baked = crate::ap::publish::bake_post_content(&clean_content);

            conn.execute(
                "INSERT INTO posts (
                    id, site_id, slug, author_id, title, content, content_rendered, excerpt,
                    status, cover_image_url, cover_video_url, cover_alt, language, pinned, tags, type,
                    noindex, fan_only, paid, paid_min_cents, nsfw, content_warning, poll_json, publish_at,
                    created_at, updated_at, published_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    post_id, sid, final_slug, author_id, stored_title, clean_content, baked, excerpt,
                    final_status, cover_image_url, cover_video_url, cover_alt, language, pinned, tags, final_type,
                    noindex, fan_only, paid, paid_min_cents, nsfw, cw, poll_json, publish_at,
                    now, now, published_at,
                ],
            )?;
            if body.get("fedi_open_audio").is_some_and(crate::ap::is_truthy) {
                crate::paid::set_audio_fedi_open(conn, sid, &clean_content, true);
            }
            if final_status == "published" {
                let plain = crate::html_sanitize::to_plain_text(&clean_content);
                let _ = conn.execute(
                    "INSERT INTO posts_fts(content, title, author, post_id) VALUES (?, ?, ?, ?)",
                    rusqlite::params![plain, title, author_name, post_id],
                );
            }
            let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            Ok(Outcome::Ok {
                post_id,
                slug: final_slug,
                site_slug,
                clean_content,
                federate: final_status == "published" && raw_status == "published",
            })
        })
        .await;

    match res {
        Ok(Outcome::Forbidden) => Reply::new().status(StatusCode::FORBIDDEN).send("No permission").finish(&method, &hdrs),
        Ok(Outcome::Locked(m)) => Reply::new()
            .status(StatusCode::CONFLICT)
            .send(format!(
                "Dit account is verhuisd naar {m}. Nieuwe berichten maak je daar. Wil je terug? Maak het verhuisadres leeg bij Uiterlijk."
            ))
            .finish(&method, &hdrs),
        Ok(Outcome::BadSlug) => Reply::new().status(StatusCode::BAD_REQUEST).send("Title or slug required").finish(&method, &hdrs),
        Ok(Outcome::Ok { post_id, slug, site_slug, clean_content, federate }) => {
            spawn_bake_mentions(state.clone(), post_id.clone(), clean_content);
            if federate {
                let st_c = state.clone();
                tokio::spawn(async move {
                    crate::ap::publish::deliver_create(&st_c, &base, &site_slug, &post_id).await;
                });
            }
            let target = format!("/{slug}");
            if hx {
                Reply::new().set(HeaderName::from_static("hx-redirect"), &target).send("OK").finish(&method, &hdrs)
            } else {
                Reply::redirect(StatusCode::FOUND, &target, &h_c).finish(&method, &hdrs)
            }
        }
        Err(e) => super::respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /posts/{slug}/edit`.
pub async fn edit_form(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    axum::extract::Path(raw_slug): axum::extract::Path<String>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access};
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(slug) = percent_encoding::percent_decode_str(&raw_slug).decode_utf8().map(|c| c.into_owned()) else {
        return super::bad_param(&state.cfg, &raw_slug).finish(&method, &hdrs);
    };
    let st = state.clone();
    let p = page.clone();
    let user = page.user.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(sid) = site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let Some(site) = load_full_site(conn, sid)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let Some(mut post) = conn
                .query_row(
                    "SELECT * FROM posts WHERE site_id = ? AND slug = ?",
                    rusqlite::params![sid, slug],
                    row_object,
                )
                .optional()?
            else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Post not found"));
            };
            let post_val = Value::Object(post.clone());
            if !crate::access::can_edit_post(conn, user.as_ref(), &post_val, Some(&site))? {
                return Ok(Reply::new().status(StatusCode::FORBIDDEN).send("No permission"));
            }
            let tags_parsed: Value = post
                .get("tags")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| json!([]));
            post.insert("tags".into(), tags_parsed);
            let pid = post.get("id").map(js::to_js_string).unwrap_or_default();
            let poll_locked = post.get("poll_json").is_some_and(crate::ap::is_truthy)
                && conn
                    .query_row("SELECT 1 FROM poll_votes WHERE post_id = ? LIMIT 1", [&pid], |_| Ok(()))
                    .optional()
                    .ok()
                    .flatten()
                    .is_some();
            let content = post.get("content").map(js::to_js_string).unwrap_or_default();
            let fedi_open = crate::paid::post_audio_fedi_open(conn, &Value::String(sid.to_owned()), &content);
            let title = format!(
                "Edit: {}",
                post.get("title").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "Untitled".into())
            );
            let data = page_data! {
                "pageJs": "post-edit playlist-editor",
                "post": Value::Object(post),
                "isNew": false,
                "keuzeTypes": KEUZE_TYPES,
                "pollLocked": poll_locked,
                "fediOpenAudio": fedi_open,
                "pageTitle": title,
                "bodyClass": "on-special",
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/post-edit", data)
        })
        .await;
    super::respond(&state, res, &method, &hdrs)
}

/// `POST /posts/{slug}/save`.
pub async fn save(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    axum::extract::Path(raw_slug): axum::extract::Path<String>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access};
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(slug) = percent_encoding::percent_decode_str(&raw_slug).decode_utf8().map(|c| c.into_owned()) else {
        return super::bad_param(&state.cfg, &raw_slug).finish(&method, &hdrs);
    };
    let body = match super::read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let lang_fallback = crate::i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let user = page.user.clone();
    let base = post_base_url(&state, &hdrs);
    let st = state.clone();
    let h_c = hdrs.clone();

    enum Outcome {
        NoSite,
        NotFound,
        Forbidden,
        Locked(String),
        Ok {
            post_id: String,
            final_slug: String,
            site_slug: String,
            clean_content: String,
            fedi_action: Option<bool>,
            resync_pins: Option<Vec<String>>,
        },
    }

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Outcome> {
            let Some(sid) = site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) else {
                return Ok(Outcome::NoSite);
            };
            let Some(site) = load_full_site(conn, sid)? else {
                return Ok(Outcome::NoSite);
            };
            let Some(post_map) = conn
                .query_row(
                    "SELECT * FROM posts WHERE site_id = ? AND slug = ?",
                    rusqlite::params![sid, slug],
                    row_object,
                )
                .optional()?
            else {
                return Ok(Outcome::NotFound);
            };
            let post = Value::Object(post_map);
            if !crate::access::can_edit_post(conn, user.as_ref(), &post, Some(&site))? {
                return Ok(Outcome::Forbidden);
            }
            let old_status = post.get("status").map(js::to_js_string).unwrap_or_default();
            let req_status = body.get("status").map(js::to_js_string).unwrap_or_default();
            if old_status != "published"
                && req_status == "published"
                && let Some(m) = crate::ap::publish::moved_lock(site.get("moved_to").and_then(Value::as_str))
            {
                return Ok(Outcome::Locked(m));
            }
            let post_id = post.get("id").map(js::to_js_string).unwrap_or_default();
            let old_slug = post.get("slug").map(js::to_js_string).unwrap_or_default();
            let old_pinned = post.get("pinned").and_then(Value::as_i64).unwrap_or(0);
            let old_vis = post.get("ap_visibility").map(js::to_js_string).unwrap_or_default();
            let old_poll = post.get("poll_json").and_then(Value::as_str).map(str::to_owned);
            let old_type = post.get("type").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "post".into());

            let has_votes = old_poll.is_some()
                && conn
                    .query_row("SELECT 1 FROM poll_votes WHERE post_id = ? LIMIT 1", [&post_id], |_| Ok(()))
                    .optional()
                    .ok()
                    .flatten()
                    .is_some();
            let poll_json = if has_votes { old_poll } else { parse_poll_form(&body) };

            let title = body.get("title").map(js::to_js_string).unwrap_or_default();
            let content = body.get("content").map(js::to_js_string).unwrap_or_default();
            let clean_content = crate::html_sanitize::sanitize(&content);
            let excerpt = body.get("excerpt").map(js::to_js_string).unwrap_or_default();
            let cover_image_url = body.get("cover_image_url").map(js::to_js_string).filter(|s| !s.is_empty());
            let cover_video_url = body.get("cover_video_url").map(js::to_js_string).filter(|s| !s.is_empty());
            let cover_alt: Option<String> = body
                .get("cover_alt")
                .map(js::to_js_string)
                .map(|s| s.trim().chars().take(1500).collect::<String>())
                .filter(|s| !s.is_empty());
            let language = valid_bcp47(body.get("language"), lang_fallback);
            let new_pinned = parse_pinned_rank(body.get("pinned"));
            let tags = tags_json(body.get("tags"));
            let raw_type = body.get("type").map(js::to_js_string).unwrap_or_default();
            let final_type = if POST_TYPES.contains(&raw_type.as_str()) { raw_type } else { old_type };
            let noindex = if body.get("noindex").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            // Een direct bericht blijft voor de mensen erin: het vinkje 'alleen
            // voor fans' kan het niet breder maken (ap_visibility verandert hier
            // niet mee, shaer-5c9y).
            // Is de premium-laag dicht (de koppeling verviel), dan staan 'alleen
            // voor fans', 'betaald' en 'plannen' niet in het formulier. Wat er
            // niet staat is dan niet uitgezet: de post houdt wat hij had
            // (shaer-1bdd).
            let premium = crate::render::premium_unlocked(conn, &st.cfg)?;
            let field_on = |k: &str| if premium { body.get(k).is_some_and(crate::ap::is_truthy) } else { post.get(k).is_some_and(crate::ap::is_truthy) };
            let fan_only = if field_on("fan_only") || old_vis == "direct" { 1i64 } else { 0 };
            let paid = if field_on("paid") { 1i64 } else { 0 };
            let paid_eur = body.get("paid_min_eur").map(js::to_js_string).unwrap_or_default().replace(',', ".");
            let paid_min_cents: Option<i64> = if !premium {
                post.get("paid_min_cents").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            } else if paid != 0 && !paid_eur.trim().is_empty() {
                paid_eur.trim().parse::<f64>().ok().map(|f| (f * 100.0).round() as i64)
            } else {
                None
            };
            let nsfw = if body.get("nsfw").is_some_and(crate::ap::is_truthy) { 1i64 } else { 0 };
            let cw: String = body.get("content_warning").map(js::to_js_string).unwrap_or_default().trim().chars().take(200).collect();

            let mut final_slug = old_slug.clone();
            if let Some(ns) = body.get("slug").map(js::to_js_string).filter(|s| !s.is_empty() && *s != old_slug) {
                let cleaned = slugify(&ns);
                let safe = if is_reserved_slug(&cleaned) { format!("{cleaned}-post") } else { cleaned };
                final_slug = unique_slug(conn, sid, &safe, Some(&post_id))?;
            }

            let now_ts = jiff::Timestamp::now();
            let now = js::iso(now_ts).unwrap_or_default();
            let action = body.get("action").map(js::to_js_string).unwrap_or_else(|| "save".into());
            let mut final_status = if req_status.is_empty() { old_status.clone() } else { req_status };
            let mut published_at = post.get("published_at").and_then(Value::as_str).map(str::to_owned);
            if action == "publish" {
                final_status = "published".into();
                if published_at.is_none() {
                    published_at = Some(now.clone());
                }
            }
            let mut publish_at: Option<String> = None;
            // Zonder premium-laag houdt een geplande post zijn plan (shaer-1bdd).
            let planned = if premium { body.get("schedule_enabled").is_some_and(crate::ap::is_truthy) } else { old_status == "scheduled" };
            let pa_src = if premium { body.get("publish_at") } else { post.get("publish_at") };
            if planned
                && final_status == "published"
                && let Some(pa_raw) = pa_src.filter(|v| crate::ap::is_truthy(v)).map(js::to_js_string)
                && let Some(pa) = js::date_parse(&pa_raw)
                && pa > now_ts
            {
                final_status = "scheduled".into();
                publish_at = js::iso(pa);
                published_at = None;
            }
            // Een nieuwe video in een post die al live is haalt hem niet offline:
            // die krijgt een Update als hij klaar is. Een andere post wacht erop.
            if final_status == "published" && old_status != "published" && crate::video_store::waits_for_video(conn, &clean_content)? {
                final_status = "scheduled".into();
                publish_at = Some(now.clone());
                published_at = post.get("published_at").and_then(Value::as_str).map(str::to_owned);
            }
            let baked = crate::ap::publish::bake_post_content(&clean_content);

            conn.execute(
                "UPDATE posts SET
                    title = ?, content = ?, content_rendered = ?, excerpt = ?, status = ?,
                    cover_image_url = ?, cover_video_url = ?, cover_alt = ?, language = ?, pinned = ?, tags = ?,
                    type = ?, noindex = ?, fan_only = ?, paid = ?, paid_min_cents = ?, nsfw = ?, content_warning = ?,
                    poll_json = ?, publish_at = ?, slug = ?, published_at = ?, updated_at = ?
                 WHERE id = ?",
                rusqlite::params![
                    title, clean_content, baked, excerpt, final_status,
                    cover_image_url, cover_video_url, cover_alt, language, new_pinned, tags,
                    final_type, noindex, fan_only, paid, paid_min_cents, nsfw, cw,
                    poll_json, publish_at, final_slug, published_at, now, post_id,
                ],
            )?;
            if body.get("fedi_open_audio").is_some_and(crate::ap::is_truthy) {
                crate::paid::set_audio_fedi_open(conn, sid, &clean_content, true);
            }
            let _ = conn.execute("DELETE FROM posts_fts WHERE post_id = ?", [&post_id]);
            if final_status == "published" {
                let plain = crate::html_sanitize::to_plain_text(&clean_content);
                let author_name = user.as_ref().and_then(|u| u.get("username")).map(js::to_js_string).unwrap_or_default();
                let _ = conn.execute(
                    "INSERT INTO posts_fts(content, title, author, post_id) VALUES (?, ?, ?, ?)",
                    rusqlite::params![plain, title, author_name, post_id],
                );
            }
            let fedi_action = if final_status == "published" && old_vis != "direct" {
                Some(old_status != "published")
            } else {
                None
            };
            let resync_pins = if old_pinned != new_pinned {
                Some(if old_pinned > 0 && new_pinned == 0 { vec![post_id.clone()] } else { Vec::new() })
            } else {
                None
            };
            let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            Ok(Outcome::Ok { post_id, final_slug, site_slug, clean_content, fedi_action, resync_pins })
        })
        .await;

    match res {
        Ok(Outcome::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        Ok(Outcome::NotFound) => Reply::new().status(StatusCode::NOT_FOUND).send("Post not found").finish(&method, &hdrs),
        Ok(Outcome::Forbidden) => Reply::new().status(StatusCode::FORBIDDEN).send("No permission").finish(&method, &hdrs),
        Ok(Outcome::Locked(m)) => Reply::new()
            .status(StatusCode::CONFLICT)
            .send(format!("Dit account is verhuisd. Publiceren doe je op {m}. Bestaande berichten bewerken kan hier wel."))
            .finish(&method, &hdrs),
        Ok(Outcome::Ok { post_id, final_slug, site_slug, clean_content, fedi_action, resync_pins }) => {
            spawn_bake_mentions(state.clone(), post_id.clone(), clean_content);
            if let Some(is_create) = fedi_action {
                let st_c = state.clone();
                let b_c = base.clone();
                let sl_c = site_slug.clone();
                let pid_c = post_id.clone();
                tokio::spawn(async move {
                    if is_create {
                        crate::ap::publish::deliver_create(&st_c, &b_c, &sl_c, &pid_c).await;
                    } else {
                        crate::ap::publish::deliver_update(&st_c, &b_c, &sl_c, &pid_c).await;
                    }
                });
            }
            if let Some(unpinned) = resync_pins {
                let st_c = state.clone();
                tokio::spawn(async move {
                    crate::ap::publish::resync_featured_pins(&st_c, &base, &site_slug, unpinned).await;
                });
            }
            Reply::redirect(StatusCode::FOUND, &format!("/{final_slug}"), &h_c).finish(&method, &hdrs)
        }
        Err(e) => super::respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /posts/{slug}/delete`.
pub async fn delete(
    State(state): State<AppState>,
    axum::extract::Extension(session): axum::extract::Extension<crate::session::Session>,
    axum::extract::Path(raw_slug): axum::extract::Path<String>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use super::admin_common::{Gate, access};
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(slug) = percent_encoding::percent_decode_str(&raw_slug).decode_utf8().map(|c| c.into_owned()) else {
        return super::bad_param(&state.cfg, &raw_slug).finish(&method, &hdrs);
    };
    let user = page.user.clone();
    let base = post_base_url(&state, &hdrs);
    let hx = hdrs.contains_key("hx-request");
    let h_c = hdrs.clone();

    enum PreOut {
        NoSite,
        NotFound,
        Forbidden,
        Ok { post_id: String, site_slug: String, was_published: bool },
    }

    let pre = match state
        .db
        .run(move |conn| -> rusqlite::Result<PreOut> {
            let Some(sid) = site_ref.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str) else {
                return Ok(PreOut::NoSite);
            };
            let Some(site) = load_full_site(conn, sid)? else {
                return Ok(PreOut::NoSite);
            };
            let Some(post_map) = conn
                .query_row(
                    "SELECT * FROM posts WHERE site_id = ? AND slug = ?",
                    rusqlite::params![sid, slug],
                    row_object,
                )
                .optional()?
            else {
                return Ok(PreOut::NotFound);
            };
            let post = Value::Object(post_map);
            let is_god = user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god");
            let uid = user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string);
            let owner = site.get("owner_id").map(js::to_js_string);
            let author = post.get("author_id").map(js::to_js_string);
            let can_del = is_god || (uid.is_some() && (uid == owner || uid == author));
            if !can_del {
                return Ok(PreOut::Forbidden);
            }
            let post_id = post.get("id").map(js::to_js_string).unwrap_or_default();
            let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            let was_published = post.get("status").and_then(Value::as_str) == Some("published");
            Ok(PreOut::Ok { post_id, site_slug, was_published })
        })
        .await
    {
        Ok(x) => x,
        Err(e) => return super::respond(&state, Err(e), &method, &hdrs),
    };

    let (post_id, site_slug, was_published) = match pre {
        PreOut::NoSite => return Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        PreOut::NotFound => return Reply::new().status(StatusCode::NOT_FOUND).send("Not found").finish(&method, &hdrs),
        PreOut::Forbidden => return Reply::new().status(StatusCode::FORBIDDEN).send("No permission").finish(&method, &hdrs),
        PreOut::Ok { post_id, site_slug, was_published } => (post_id, site_slug, was_published),
    };

    if was_published {
        crate::ap::publish::deliver_delete(&state, &base, &site_slug, &post_id).await;
    }
    if let Err(e) = state.db.run(move |conn| crate::pap::delete_post(conn, &post_id)).await {
        return super::respond(&state, Err(e), &method, &hdrs);
    }
    if hx {
        Reply::new().set(HeaderName::from_static("hx-redirect"), "/").send("OK").finish(&method, &hdrs)
    } else {
        Reply::redirect(StatusCode::FOUND, "/", &h_c).finish(&method, &hdrs)
    }
}
