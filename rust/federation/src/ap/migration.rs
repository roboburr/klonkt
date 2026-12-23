//! FEP-1580 / FEP-7628 account- en objectmigratie (`services/MigrationService.js`):
//! vertaaltabel `ap_migration`, opgeslagen `Move`-activiteiten `ap_moves`,
//! en collecties `/ap/users/:slug/migration` en `/moves`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use axum::http::Method;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::timeline::note_visibility;
use super::transport::{safe_fetch, signed_get_headers, signed_get_json};
use super::{CONTEXT, PAGE_SIZE, Paging, actor_id, note_id, paged_collection};
use crate::state::FederationState;
use crate::{html_sanitize, js, random};
use crate::row::JsRow;

#[derive(Clone, Debug)]
pub struct MigrationItem {
    pub origin: String,
    pub target: String,
    pub source_actor: String,
}

/// `recordMigrated(slug, { origin, target, sourceActor, isPublic })`.
pub fn record_migrated(conn: &Connection, slug: &str, origin: &str, target: &str, source_actor: &str, is_public: bool) -> bool {
    if slug.is_empty() || origin.is_empty() || target.is_empty() {
        return false;
    }
    conn.execute(
        "INSERT INTO ap_migration (slug, origin, target, source_actor, is_public)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(slug, origin) DO UPDATE SET target = excluded.target",
        params![slug, origin, target, source_actor, if is_public { 1 } else { 0 }],
    )
    .is_ok()
}

pub fn migration_items(conn: &Connection, slug: &str, alles: bool, limit: Option<usize>, offset: usize) -> Vec<MigrationItem> {
    let pub_clause = if alles { "" } else { " AND is_public = 1" };
    let sql = if limit.is_some() {
        format!("SELECT origin, target, source_actor FROM ap_migration WHERE slug = ?1{pub_clause} ORDER BY id DESC LIMIT ?2 OFFSET ?3")
    } else {
        format!("SELECT origin, target, source_actor FROM ap_migration WHERE slug = ?1{pub_clause} ORDER BY id DESC")
    };
    let Ok(mut stmt) = conn.prepare(&sql) else { return vec![] };
    let map_row = |r: &rusqlite::Row<'_>| {
        Ok(MigrationItem {
            origin: r.get::<_, String>(0)?,
            target: r.get::<_, String>(1)?,
            source_actor: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        })
    };
    match limit {
        Some(lim) => stmt
            .query_map(params![slug, lim as i64, offset as i64], map_row)
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        None => stmt
            .query_map([slug], map_row)
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default(),
    }
}

pub fn migration_count(conn: &Connection, slug: &str, alles: bool) -> i64 {
    let pub_clause = if alles { "" } else { " AND is_public = 1" };
    let sql = format!("SELECT COUNT(*) FROM ap_migration WHERE slug = ?{pub_clause}");
    conn.query_row(&sql, [slug], |r| r.get(0)).unwrap_or(0)
}

pub fn al_gemigreerd(conn: &Connection, slug: &str, origin: &str) -> bool {
    conn.query_row("SELECT 1 FROM ap_migration WHERE slug = ? AND origin = ?", params![slug, origin], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

pub fn migration_target(conn: &Connection, slug: &str, origin: &str) -> Option<String> {
    conn.query_row("SELECT target FROM ap_migration WHERE slug = ? AND origin = ?", params![slug, origin], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub fn record_move(
    conn: &Connection,
    slug: &str,
    move_id: &str,
    source_actor: &str,
    target_actor: &str,
    activity: &Value,
    actor_doc: Option<&Value>,
) -> bool {
    if slug.is_empty() || move_id.is_empty() || source_actor.is_empty() || target_actor.is_empty() {
        return false;
    }
    let act_s = js::stringify(activity);
    let actor_s = actor_doc.map(js::stringify);
    conn.execute(
        "INSERT INTO ap_moves (slug, move_id, source_actor, target_actor, activity_json, actor_json)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(slug, move_id) DO NOTHING",
        params![slug, move_id, source_actor, target_actor, act_s, actor_s],
    )
    .is_ok()
}

pub fn move_rows(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut stmt) = conn.prepare("SELECT * FROM ap_moves WHERE slug = ? ORDER BY id") else { return vec![] };
    stmt.query_map([slug], JsRow::from_row)
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn migration_complete(conn: &Connection, slug: &str) -> bool {
    let v: Option<Option<i64>> = conn
        .query_row("SELECT migration_complete FROM sites WHERE slug = ?", [slug], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    match v {
        Some(Some(n)) => n != 0,
        _ => true,
    }
}

pub fn set_migration_complete(conn: &Connection, slug: &str, klaar: bool) {
    let _ = conn.execute(
        "UPDATE sites SET migration_complete = ? WHERE slug = ?",
        params![if klaar { 1 } else { 0 }, slug],
    );
}

/// `buildMigration(base, site, { page, alles })`.
pub fn build_migration(conn: &Connection, base: &str, slug: &str, page: Option<f64>, alles: bool) -> Value {
    let me = actor_id(base, slug);
    let id = format!("{me}/migration");
    let totaal = migration_count(conn, slug, alles) as f64;
    let nr = page.map(|p| {
        let f = p.floor();
        if f.is_finite() && f >= 1.0 { f } else { 1.0 }
    });
    let rows = match nr {
        Some(p) => {
            let offset = ((p - 1.0).max(0.0) * PAGE_SIZE) as usize;
            migration_items(conn, slug, alles, Some(PAGE_SIZE as usize), offset)
        }
        None => vec![],
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("type".into(), "Move".into());
            if !r.source_actor.is_empty() {
                m.insert("actor".into(), r.source_actor.into());
            }
            m.insert("origin".into(), r.origin.into());
            m.insert("target".into(), r.target.into());
            Value::Object(m)
        })
        .collect();

    let mut extra = Map::new();
    extra.insert("attributedTo".into(), me.clone().into());
    extra.insert("moves".into(), format!("{me}/moves").into());
    extra.insert("migrationComplete".into(), migration_complete(conn, slug).into());

    paged_collection(
        &id,
        items,
        Paging {
            total_items: Some(totaal),
            page: nr,
            already_sliced: true,
            unordered: false,
            extra,
        },
    )
}

/// `buildMoves(base, site)`.
pub fn build_moves(conn: &Connection, base: &str, slug: &str) -> Value {
    let me = actor_id(base, slug);
    let rows = move_rows(conn, slug);
    let ordered: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let act: Value = r
                .str("activity_json")
                .and_then(|s| serde_json::from_str(&s).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            let actor_doc: Option<Value> = r
                .str("actor_json")
                .and_then(|s| serde_json::from_str(&s).ok())
                .filter(|v: &Value| !v.is_null());
            let mut m = Map::new();
            m.insert("id".into(), Value::String(r.str("move_id").unwrap_or_default()));
            m.insert("type".into(), "Move".into());
            m.insert("origin".into(), Value::String(r.str("source_actor").unwrap_or_default()));
            m.insert("target".into(), Value::String(r.str("target_actor").unwrap_or_default()));
            m.insert(
                "actor".into(),
                actor_doc.unwrap_or_else(|| Value::String(r.str("source_actor").unwrap_or_default())),
            );
            if let Some(pub_v) = act.get("published").filter(|v| super::is_truthy(v)) {
                m.insert("published".into(), pub_v.clone());
            }
            Value::Object(m)
        })
        .collect();
    let total = ordered.len();
    let mut out = Map::new();
    out.insert("@context".into(), CONTEXT.clone());
    out.insert("id".into(), format!("{me}/moves").into());
    out.insert("type".into(), "OrderedCollection".into());
    out.insert("attributedTo".into(), me.into());
    out.insert("totalItems".into(), (total as i64).into());
    out.insert("orderedItems".into(), Value::Array(ordered));
    Value::Object(out)
}

pub fn migration_status(conn: &Connection, slug: &str) -> Value {
    json!({
        "total": migration_count(conn, slug, true),
        "publiek": migration_count(conn, slug, false),
        "moves": move_rows(conn, slug).len(),
        "complete": migration_complete(conn, slug),
    })
}

/// Links naar bronposts herschrijven zodra slugs lokaal bestaan.
pub fn post_links_bijtrekken(conn: &Connection, site_id: &str, bron_origin: &str) -> usize {
    let bron = bron_origin.trim_end_matches('/');
    if bron.is_empty() {
        return 0;
    }
    let Ok(mut st) = conn.prepare("SELECT id, content FROM posts WHERE site_id = ? AND content LIKE ?") else {
        return 0;
    };
    let like = format!("{bron}/%");
    let rows: Vec<(String, String)> = st
        .query_map([site_id, like.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1).unwrap_or_default())))
        .map(|rs| rs.flatten().collect())
        .unwrap_or_default();
    if rows.is_empty() {
        return 0;
    }
    let Ok(re) = Regex::new(&format!("{}/([A-Za-z0-9._~-]+)", regex::escape(bron))) else {
        return 0;
    };
    let mut updated = 0usize;
    for (id, mut content) in rows {
        let mut touched = false;
        let slugs: Vec<String> = re
            .captures_iter(&content)
            .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
            .collect();
        let mut seen = HashSet::new();
        for slug in slugs {
            if !seen.insert(slug.clone()) || matches!(slug.as_str(), "media" | "audio" | "ap") {
                continue;
            }
            let exists = conn
                .query_row("SELECT 1 FROM posts WHERE site_id = ? AND slug = ?", [site_id, &slug], |_| Ok(()))
                .optional()
                .unwrap_or(None)
                .is_some();
            if exists {
                content = content.replace(&format!("{bron}/{slug}"), &format!("/{slug}"));
                touched = true;
            }
        }
        if touched && conn.execute("UPDATE posts SET content = ? WHERE id = ?", [content.as_str(), id.as_str()]).is_ok() {
            updated += 1;
        }
    }
    updated
}

fn ruw_id(uri: &str) -> Option<String> {
    let tail = uri.split('/').filter(|s| !s.is_empty()).next_back()?;
    let decoded = js::decode_uri_component(tail).unwrap_or_else(|| tail.to_owned());
    (!decoded.is_empty()).then_some(decoded)
}

fn slug_uit_uri(uri: &str) -> String {
    let Ok(u) = url::Url::parse(uri) else {
        return String::new();
    };
    let last = u.path().split('/').filter(|s| !s.is_empty()).next_back().unwrap_or("");
    js::decode_uri_component(last).unwrap_or_else(|| last.to_owned())
}

fn free_slug(conn: &Connection, site_id: &str, raw: &str) -> String {
    let mut base = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_lowercase() || low.is_ascii_digit() {
            base.push(low);
            prev_dash = false;
        } else if !prev_dash && !base.is_empty() {
            base.push('-');
            prev_dash = true;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    let mut base: String = base.chars().take(80).collect();
    if base.is_empty() {
        base = "post".into();
    }
    let mut cand = base.clone();
    let mut n = 2u32;
    while conn
        .query_row("SELECT 1 FROM posts WHERE site_id = ? AND slug = ?", [site_id, &cand], |_| Ok(()))
        .optional()
        .unwrap_or(None)
        .is_some()
    {
        cand = format!("{base}-{n}");
        n += 1;
    }
    cand
}

fn cover_kandidaten(o: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |v: Option<&Value>| {
        let Some(v) = v else { return };
        let u = v
            .as_str()
            .or_else(|| v.get("url").and_then(|u| u.as_str().or_else(|| u.get("href").and_then(Value::as_str))))
            .or_else(|| v.get("href").and_then(Value::as_str));
        if let Some(u) = u.filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            && seen.insert(u.to_owned())
        {
            out.push(u.to_owned());
        }
    };
    push(o.get("image"));
    push(o.get("icon"));
    if let Some(atts) = o.get("attachment").and_then(Value::as_array) {
        for a in atts {
            push(a.get("icon"));
        }
    }
    out
}

fn bron_media_pad(url_str: &str, bron_origin: &str, media_root: &Path) -> Option<(String, PathBuf)> {
    let u = url::Url::parse(url_str).ok()?;
    let orig = format!("{}://{}", u.scheme(), u.host_str().map(|h| match u.port() {
        Some(p) => format!("{h}:{p}"),
        None => h.to_owned(),
    }).unwrap_or_default());
    if !orig.eq_ignore_ascii_case(bron_origin) || !u.path().starts_with("/media/") {
        return None;
    }
    let rel_raw = &u.path()["/media/".len()..];
    let rel = js::decode_uri_component(rel_raw).unwrap_or_else(|| rel_raw.to_owned());
    let mut parts = Vec::new();
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => return None,
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut abs = media_root.to_path_buf();
    for p in &parts {
        abs.push(p);
    }
    Some((format!("/media/{rel}"), abs))
}

fn duur_seconden(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    if let Some(n) = v.as_f64() {
        let r = n.round() as i64;
        return (r > 0).then_some(r);
    }
    let s = v.as_str()?;
    let re = Regex::new(r"^P(?:.*?T)?(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?$").ok()?;
    if let Some(c) = re.captures(s) {
        let h: f64 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
        let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
        let sec: f64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
        let tot = (h * 3600.0 + m * 60.0 + sec).round() as i64;
        return (tot > 0).then_some(tot);
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0).map(|n| n.round() as i64)
}

fn titel_uit_content(html: &str) -> (Option<String>, String) {
    let Ok(re) = Regex::new(r"(?is)^\s*<p>\s*<strong>([\s\S]*?)</strong>\s*</p>") else {
        return (None, html.to_owned());
    };
    let Some(c) = re.captures(html) else {
        return (None, html.to_owned());
    };
    let raw = &c[1];
    let stripped = Regex::new(r"<[^>]+>").map(|r| r.replace_all(raw, "")).unwrap_or_default();
    let titel = stripped
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let titel = js::trim(&titel).to_owned();
    if titel.is_empty() || titel.chars().count() > 300 {
        return (None, html.to_owned());
    }
    let m = c.get(0).unwrap();
    (Some(titel), html[m.end()..].to_owned())
}

async fn haal_bijlage(
    state: &FederationState,
    url: &str,
    root: &Path,
    submap: &str,
    doel: Option<(String, PathBuf)>,
    headers: Option<Vec<(String, String)>>,
    max_bytes: usize,
) -> Option<(String, String, usize, String, String)> {
    let mut hdrs = headers.unwrap_or_else(|| vec![("accept".into(), "*/*".into())]);
    if !hdrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept")) {
        hdrs.push(("accept".into(), "*/*".into()));
    }
    let res = safe_fetch(&state.cfg, Method::GET, url, hdrs, None).await.ok()?;
    if res.status < 200 || res.status >= 300 || res.body.is_empty() || res.body.len() > max_bytes {
        return None;
    }
    let mtype = res
        .headers
        .iter()
        .find(|(k, _)| k.as_str().eq_ignore_ascii_case("content-type"))
        .and_then(|(_, v)| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "application/octet-stream".into());
    let ext = slug_uit_uri(url)
        .rsplit('.')
        .next()
        .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()) && slug_uit_uri(url).contains('.'))
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| {
            let sub: String = mtype.split('/').nth(1).unwrap_or("bin").chars().filter(char::is_ascii_alphanumeric).take(5).collect();
            if sub.is_empty() { "bin".into() } else { sub }
        });
    let naam = format!("{}.{ext}", random::uuid_v4());
    let (rel_url, abs) = match doel {
        Some((rel, abs)) => (rel, abs),
        None => {
            if submap.is_empty() {
                (format!("/media/{naam}"), root.join(&naam))
            } else {
                (format!("/media/{submap}/{naam}"), root.join(submap).join(&naam))
            }
        }
    };
    // Een foto van voor shaer-5la3 kan zijn plek nog dragen. Wat we niet
    // kunnen lezen blijft zoals het op de bron stond: het is al van deze persoon.
    let schoon = klonkt_media::media_privacy::strip_image(&res.body);
    let schoon = schoon.as_deref().unwrap_or(&res.body);
    if let Some(par) = abs.parent() {
        tokio::fs::create_dir_all(par).await.ok()?;
    }
    tokio::fs::write(&abs, schoon).await.ok()?;
    Some((rel_url, mtype, schoon.len(), naam, abs.to_string_lossy().into_owned()))
}

async fn inhoud_media_binnen(
    state: &FederationState,
    site_id: &str,
    html: &str,
    bron_origin: &str,
    rapport_media: &mut usize,
    rapport_fail: &mut usize,
    warnings: &mut Vec<String>,
) -> (String, usize) {
    let mut inhoud = html.to_owned();
    if inhoud.is_empty() || bron_origin.is_empty() {
        return (inhoud, 0);
    }
    let Ok(re) = Regex::new(&format!("{}(/media/[^\"'\\s)<>]+)", regex::escape(bron_origin))) else {
        return (inhoud, 0);
    };
    let urls: Vec<String> = re.find_iter(&inhoud).map(|m| m.as_str().to_owned()).collect();
    let mut seen = HashSet::new();
    let mut n = 0usize;
    for vol in urls {
        if !seen.insert(vol.clone()) {
            continue;
        }
        let Some((rel, abs)) = bron_media_pad(&vol, bron_origin, &state.cfg.media_path) else {
            warnings.push(format!("onbruikbaar mediapad in tekst: {vol}"));
            continue;
        };
        if !abs.exists() {
            let Some((_, mtype, size, _, _)) = haal_bijlage(
                state,
                &vol,
                &state.cfg.media_path,
                "migrated",
                Some((rel.clone(), abs.clone())),
                None,
                25 * 1024 * 1024,
            )
            .await
            else {
                *rapport_fail += 1;
                warnings.push(format!("plaatje in tekst niet opgehaald: {vol}"));
                continue;
            };
            *rapport_media += 1;
            let sid = site_id.to_owned();
            let fname = abs.file_name().and_then(|s| s.to_str()).unwrap_or("").to_owned();
            let abs_s = abs.to_string_lossy().into_owned();
            let _ = state
                .db
                .run(move |conn| {
                    let _ = conn.execute(
                        "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?, ?, ?, ?, ?, ?)",
                        params![random::uuid_v4(), sid, fname, mtype, size as i64, abs_s],
                    );
                    Ok(())
                })
                .await;
        }
        inhoud = inhoud.replace(&vol, &rel);
        n += 1;
    }
    (inhoud, n)
}

/// `ingestFromSource(site, { sourceUri })` uit `services/MigrationService.js`.
pub async fn ingest_from_source(state: &FederationState, site_slug: &str, source_uri: Option<&str>) -> Value {
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    if base.is_empty() || site_slug.is_empty() {
        return json!({ "error": "config" });
    }
    let me = actor_id(&base, site_slug);

    let slug_c = site_slug.to_owned();
    let Ok(Some((site_id, owner_id, ap_aliases_raw))) = state
        .db
        .run(move |conn| {
            conn.query_row(
                "SELECT id, owner_id, ap_aliases FROM sites WHERE slug = ?",
                [&slug_c],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
            )
            .optional()
        })
        .await
    else {
        return json!({ "error": "config" });
    };

    let aka: Vec<String> = ap_aliases_raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
        .map(|arr| arr.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let bron = source_uri
        .map(js::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(str::to_owned)
        .or_else(|| aka.iter().find(|u| u.starts_with("http://") || u.starts_with("https://")).cloned());
    let Some(bron) = bron else {
        return json!({ "error": "no_source" });
    };

    let (_, Some(bron_actor)) = signed_get_json(state, &base, site_slug, &bron).await else {
        return json!({ "error": "unreachable" });
    };
    let Some(bron_actor_id) = bron_actor.get("id").and_then(Value::as_str).map(str::to_owned) else {
        return json!({ "error": "unreachable" });
    };
    let moved_to = bron_actor.get("movedTo").and_then(Value::as_str).unwrap_or("");
    if moved_to != me {
        return json!({ "error": "not_moved_here", "movedTo": bron_actor.get("movedTo").cloned().unwrap_or(Value::Null) });
    }
    if !aka.iter().any(|u| u == &bron_actor_id) {
        return json!({ "error": "no_backreference" });
    }

    let bron_origin = url::Url::parse(&bron_actor_id)
        .ok()
        .map(|u| match u.port() {
            Some(p) => format!("{}://{}:{p}", u.scheme(), u.host_str().unwrap_or("")),
            None => format!("{}://{}", u.scheme(), u.host_str().unwrap_or("")),
        })
        .unwrap_or_default();

    let sc = site_slug.to_owned();
    let bid = bron_actor_id.clone();
    let me_c = me.clone();
    let ba_c = bron_actor.clone();
    let _ = state
        .db
        .run(move |conn| {
            record_move(
                conn,
                &sc,
                &format!("{bid}#move"),
                &bid,
                &me_c,
                &json!({ "type": "Move", "actor": bid, "object": bid, "target": me_c }),
                Some(&ba_c),
            );
            set_migration_complete(conn, &sc, false);
            Ok(())
        })
        .await;

    let mut rapport = json!({
        "bron": bron_actor_id,
        "posts": 0, "overgeslagen": 0, "opnieuw": 0, "postsBijgewerkt": 0,
        "media": 0, "mediaMislukt": 0, "blocks": 0,
        "tracksBinnen": 0, "tracksMislukt": 0, "tracksBijgewerkt": 0, "tracksLinks": 0, "overgeslagenTracks": 0,
        "playlistsBinnen": 0, "playlistsMislukt": 0,
        "waarschuwingen": [],
    });
    let mut warnings: Vec<String> = Vec::new();
    let max = 1000usize;
    let max_bytes = 25 * 1024 * 1024usize;

    // 7. Blokkades eerst.
    if let Some(blocked_url) = bron_actor.get("blocked").and_then(|b| b.as_str().or_else(|| b.get("id").and_then(Value::as_str))) {
        if let (_, Some(coll)) = signed_get_json(state, &base, site_slug, blocked_url).await {
            let items = coll.get("orderedItems").or_else(|| coll.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
            let uris: Vec<String> = items
                .into_iter()
                .filter_map(|b| {
                    b.as_str()
                        .map(str::to_owned)
                        .or_else(|| b.get("object").or_else(|| b.get("id")).and_then(Value::as_str).map(str::to_owned))
                })
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .collect();
            let sc = site_slug.to_owned();
            let cnt = state
                .db
                .run(move |conn| {
                    let mut n = 0usize;
                    for u in uris {
                        if conn.execute("INSERT OR IGNORE INTO ap_blocks (slug, target, kind, label) VALUES (?, ?, 'actor', NULL)", [&sc, &u]).is_ok() {
                            n += 1;
                        }
                    }
                    Ok(n)
                })
                .await
                .unwrap_or(0);
            rapport["blocks"] = json!(cnt);
        }
    } else {
        warnings.push("de bron gaf geen blokkadelijst, zichtbaarheidsvoorkeuren komen niet mee".into());
    }

    let Some(outbox_url) = bron_actor.get("outbox").and_then(|o| o.as_str().or_else(|| o.get("id").and_then(Value::as_str))) else {
        rapport["waarschuwingen"] = json!(warnings);
        rapport["error"] = json!("no_outbox");
        return rapport;
    };
    let (_, mut pagina_opt) = signed_get_json(state, &base, site_slug, outbox_url).await;
    let verwacht = pagina_opt.as_ref().and_then(|p| p.get("totalItems")).and_then(Value::as_u64);
    if let Some(first_url) = pagina_opt
        .as_ref()
        .and_then(|p| p.get("first"))
        .and_then(|f| f.as_str().or_else(|| f.get("id").and_then(Value::as_str)))
    {
        let (_, fp) = signed_get_json(state, &base, site_slug, first_url).await;
        pagina_opt = fp;
    }

    let mut posts_cnt = 0usize;
    let mut skipped_cnt = 0usize;
    let mut opnieuw_cnt = 0usize;
    let mut updated_cnt = 0usize;
    let mut media_cnt = 0usize;
    let mut media_fail = 0usize;
    let mut gezien = 0usize;

    while let Some(pagina) = pagina_opt.take() {
        if gezien >= max {
            break;
        }
        let items = pagina.get("orderedItems").or_else(|| pagina.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
        for it in items {
            if gezien >= max {
                break;
            }
            let o = it.get("object").filter(|v| v.is_object()).unwrap_or(&it);
            let Some(oid) = o.get("id").and_then(Value::as_str) else { continue };
            if let Some(t) = o.get("type").and_then(Value::as_str)
                && !matches!(t, "Note" | "Article" | "Question")
            {
                continue;
            }
            if o.get("inReplyTo").is_some_and(crate::ap::is_truthy) {
                continue;
            }
            if let Some(aut) = o.get("attributedTo").and_then(|a| a.as_str().or_else(|| a.get("id").and_then(Value::as_str)))
                && aut != bron_actor_id
            {
                continue;
            }
            gezien += 1;
            let id = ruw_id(oid).unwrap_or_else(random::uuid_v4);
            let sid_c = site_id.clone();
            let id_c = id.clone();
            let bestaand = state
                .db
                .run(move |conn| {
                    conn.query_row(
                        "SELECT id, content, cover_image_url FROM posts WHERE id = ? AND site_id = ?",
                        [&id_c, &sid_c],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
                    )
                    .optional()
                })
                .await
                .unwrap_or(None);

            if let Some((bid, bcontent, bcover)) = bestaand {
                if !bron_origin.is_empty() && bcontent.as_deref().unwrap_or("").contains(&bron_origin) {
                    let (new_c, n) = inhoud_media_binnen(
                        state,
                        &site_id,
                        bcontent.as_deref().unwrap_or(""),
                        &bron_origin,
                        &mut media_cnt,
                        &mut media_fail,
                        &mut warnings,
                    )
                    .await;
                    if n > 0 {
                        let bid_c = bid.clone();
                        let _ = state
                            .db
                            .run(move |conn| {
                                let _ = conn.execute("UPDATE posts SET content = ? WHERE id = ?", [&new_c, &bid_c]);
                                Ok(())
                            })
                            .await;
                        updated_cnt += 1;
                    }
                }
                if bcover.is_none() {
                    let mut cands: Vec<String> = o
                        .get("attachment")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|a| a.get("mediaType").and_then(Value::as_str).is_some_and(|m| m.starts_with("image/")))
                        .filter_map(|a| a.get("url").and_then(|u| u.as_str().or_else(|| u.get("href").and_then(Value::as_str))).map(str::to_owned))
                        .collect();
                    cands.extend(cover_kandidaten(o));
                    for u in cands {
                        let doel = bron_media_pad(&u, &bron_origin, &state.cfg.media_path);
                        if let Some((url, _, _, _, _)) = haal_bijlage(state, &u, &state.cfg.media_path, "migrated", doel, None, max_bytes).await {
                            let bid_c = bid.clone();
                            let _ = state
                                .db
                                .run(move |conn| {
                                    let _ = conn.execute("UPDATE posts SET cover_image_url = ? WHERE id = ?", [&url, &bid_c]);
                                    Ok(())
                                })
                                .await;
                            media_cnt += 1;
                            updated_cnt += 1;
                            break;
                        }
                    }
                }
                skipped_cnt += 1;
                continue;
            }

            let sc_c = site_slug.to_owned();
            let oid_c = oid.to_owned();
            if state.db.run(move |conn| Ok(migration_target(&conn, &sc_c, &oid_c).is_some())).await.unwrap_or(false) {
                opnieuw_cnt += 1;
            }

            let mut binnen: Vec<(String, String, Option<String>)> = Vec::new();
            if let Some(atts) = o.get("attachment").and_then(Value::as_array) {
                for a in atts.iter().take(20) {
                    let Some(u) = a.as_str().or_else(|| a.get("url").and_then(|u| u.as_str().or_else(|| u.get("href").and_then(Value::as_str)))) else {
                        continue;
                    };
                    if !(u.starts_with("http://") || u.starts_with("https://")) {
                        continue;
                    }
                    let doel = bron_media_pad(u, &bron_origin, &state.cfg.media_path);
                    let Some((g_url, g_mime, g_size, g_fname, g_abs)) =
                        haal_bijlage(state, u, &state.cfg.media_path, "migrated", doel, None, max_bytes).await
                    else {
                        media_fail += 1;
                        warnings.push(format!("bijlage niet opgehaald: {u}"));
                        continue;
                    };
                    let mime = a.get("mediaType").and_then(Value::as_str).unwrap_or(&g_mime).to_owned();
                    let name = a.get("name").and_then(Value::as_str).map(str::to_owned);
                    binnen.push((g_url, mime.clone(), name));
                    media_cnt += 1;
                    let sid_m = site_id.clone();
                    let _ = state
                        .db
                        .run(move |conn| {
                            let _ = conn.execute(
                                "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?, ?, ?, ?, ?, ?)",
                                params![random::uuid_v4(), sid_m, g_fname, mime, g_size as i64, g_abs],
                            );
                            Ok(())
                        })
                        .await;
                }
            }

            let raw_inhoud = o.get("content").and_then(Value::as_str).unwrap_or("");
            let (inhoud, _) = inhoud_media_binnen(state, &site_id, raw_inhoud, &bron_origin, &mut media_cnt, &mut media_fail, &mut warnings).await;

            if !binnen.iter().any(|(_, m, _)| m.starts_with("image/")) {
                for u in cover_kandidaten(o) {
                    let doel = bron_media_pad(&u, &bron_origin, &state.cfg.media_path);
                    let Some((g_url, g_mime, g_size, g_fname, g_abs)) =
                        haal_bijlage(state, &u, &state.cfg.media_path, "migrated", doel, None, max_bytes).await
                    else {
                        media_fail += 1;
                        warnings.push(format!("omslag niet opgehaald: {u}"));
                        continue;
                    };
                    binnen.insert(0, (g_url, g_mime.clone(), None));
                    media_cnt += 1;
                    let sid_m = site_id.clone();
                    let _ = state
                        .db
                        .run(move |conn| {
                            let _ = conn.execute(
                                "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?, ?, ?, ?, ?, ?)",
                                params![random::uuid_v4(), sid_m, g_fname, g_mime, g_size as i64, g_abs],
                            );
                            Ok(())
                        })
                        .await;
                    break;
                }
            }

            let cover_url = binnen.iter().find(|(_, m, _)| m.starts_with("image/")).map(|(u, _, _)| u.clone());
            let rest: Vec<Value> = binnen
                .iter()
                .filter(|(u, _, _)| cover_url.as_ref() != Some(u))
                .map(|(u, m, nm)| {
                    let mut ob = Map::new();
                    ob.insert("url".into(), json!(u));
                    ob.insert("mediaType".into(), json!(m));
                    if let Some(n) = nm {
                        ob.insert("name".into(), json!(n));
                    }
                    Value::Object(ob)
                })
                .collect();

            let (titel, body) = match o.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                Some(t) => (Some(t.to_owned()), inhoud),
                None => titel_uit_content(&inhoud),
            };
            let basis_slug = o
                .get("url")
                .and_then(Value::as_str)
                .map(slug_uit_uri)
                .filter(|s| !s.is_empty())
                .or_else(|| o.get("name").and_then(Value::as_str).map(str::to_owned).filter(|s| !s.is_empty()))
                .or_else(|| ruw_id(oid))
                .unwrap_or_else(|| id.clone());
            let zicht = note_visibility(o);
            let ap_vis = match zicht {
                "unlisted" => Some("quiet"),
                "followers" => Some("friends"),
                "direct" => Some("direct"),
                _ => None,
            };
            let clean_body = html_sanitize::sanitize(&body);
            let tags: Option<String> = o.get("tag").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter(|t| t.get("type").and_then(Value::as_str) == Some("Hashtag"))
                    .filter_map(|t| t.get("name").and_then(Value::as_str))
                    .map(|n| n.strip_prefix('#').unwrap_or(n))
                    .filter(|n| !n.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            }).filter(|s| !s.is_empty());
            let lang = o.get("contentMap").and_then(Value::as_object).and_then(|m| m.keys().next()).cloned();
            let pub_at = o.get("published").and_then(Value::as_str).map(str::to_owned);
            let upd_at = o.get("updated").and_then(Value::as_str).map(str::to_owned).or_else(|| pub_at.clone());
            let cw = o.get("summary").and_then(Value::as_str).map(str::to_owned);
            let nsfw = i32::from(o.get("sensitive").is_some_and(crate::ap::is_truthy));
            let fan_only = i32::from(matches!(ap_vis, Some("friends" | "direct")));
            let c2s_json = (!rest.is_empty()).then(|| js::stringify(&Value::Array(rest)));

            let sid_p = site_id.clone();
            let oid_p = owner_id.clone();
            let id_p = id.clone();
            let oid_ap = oid.to_owned();
            let sc_p = site_slug.to_owned();
            let tgt_ap = note_id(&base, &id);
            let src_actor = bron_actor_id.clone();
            let _ = state
                .db
                .run(move |conn| {
                    let fslug = free_slug(conn, &sid_p, &basis_slug);
                    conn.execute(
                        "INSERT INTO posts
                         (id, site_id, slug, author_id, title, content, excerpt, status, cover_image_url,
                          pinned, type, tags, published_at, created_at, updated_at, fan_only, nsfw, language,
                          content_warning, ap_visibility, c2s_attachments, origin_server)
                         VALUES (?, ?, ?, ?, ?, ?, NULL, 'published', ?, 0, 'post', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'migrated')",
                        params![
                            id_p, sid_p, fslug, oid_p, titel, clean_body, cover_url, tags, pub_at, pub_at, upd_at,
                            fan_only, nsfw, lang, cw, ap_vis, c2s_json
                        ],
                    )?;
                    record_migrated(conn, &sc_p, &oid_ap, &tgt_ap, &src_actor, zicht == "public");
                    Ok(())
                })
                .await;
            posts_cnt += 1;
        }

        let next_url = pagina.get("next").and_then(|v| v.as_str().or_else(|| v.get("id").and_then(Value::as_str))).map(str::to_owned);
        if let Some(nu) = next_url
            && gezien < max
        {
            let (_, np) = signed_get_json(state, &base, site_slug, &nu).await;
            pagina_opt = np;
        }
    }

    if gezien >= max {
        warnings.push(format!("gestopt bij {max} berichten, draai het nog eens voor de rest"));
    }
    if let Some(exp) = verwacht
        && (gezien as u64) < exp
        && gezien < max
    {
        warnings.push(format!("de bron meldt {exp} items en er zijn er {gezien} verwerkt; een pagina is mogelijk niet opgehaald, probeer het nog eens"));
    }

    // Audio tracks uit `streams` + playlists
    let streams: Vec<String> = match bron_actor.get("streams") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let mut track_kaart: HashMap<String, String> = HashMap::new();
    let mut ruw_kaart: HashMap<String, String> = HashMap::new();
    let mut tracks_binnen = 0usize;
    let mut tracks_mislukt = 0usize;
    let mut tracks_bijgewerkt = 0usize;
    let mut tracks_links = 0usize;
    let mut overgeslagen_tracks = 0usize;
    let mut tekst_bijgewerkt = 0usize;
    let mut playlists_binnen = 0usize;
    let mut playlists_mislukt = 0usize;

    if let Some(tracks_url) = streams.iter().find(|u| u.trim_end_matches('/').ends_with("/tracks"))
        && let (_, Some(coll)) = signed_get_json(state, &base, site_slug, tracks_url).await
    {
        let lijst = coll.get("orderedItems").or_else(|| coll.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
        for it in lijst.into_iter().take(max) {
            let a = it.get("object").filter(|v| v.is_object()).unwrap_or(&it);
            let Some(aid) = a.get("id").and_then(Value::as_str) else { continue };
            if a.get("type").and_then(Value::as_str).is_some_and(|t| t != "Audio") {
                continue;
            }
            let tid = ruw_id(aid).unwrap_or_else(random::uuid_v4);
            let sid_c = site_id.clone();
            let tid_c = tid.clone();
            let existing = state
                .db
                .run(move |conn| {
                    conn.query_row(
                        "SELECT id, cover_url, duration, artist FROM audio_tracks WHERE id = ? AND site_id = ?",
                        [&tid_c, &sid_c],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<String>>(3)?)),
                    )
                    .optional()
                })
                .await
                .unwrap_or(None);

            if let Some((eid, ecover, edur, eart)) = existing {
                track_kaart.insert(aid.to_owned(), eid.clone());
                if let Some(r) = ruw_id(aid) {
                    ruw_kaart.insert(r, eid.clone());
                }
                let duur = edur.is_none().then(|| duur_seconden(a.get("duration"))).flatten();
                let artiest = eart.is_none().then(|| a.get("summary").or_else(|| a.get("artist")).and_then(Value::as_str).map(str::to_owned)).flatten();
                let mut hoes = None;
                let h_url = a.get("icon").or_else(|| a.get("image")).and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)));
                if ecover.is_none()
                    && let Some(hu) = h_url.filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                {
                    let sc_h = site_slug.to_owned();
                    let hu_c = hu.to_owned();
                    let cfg_h = state.cfg.clone();
                    let hdrs = state.db.run(move |conn| Ok(signed_get_headers(conn, &cfg_h, &sc_h, &hu_c, "*/*"))).await.ok().flatten();
                    if let Some((u, _, _, _, _)) = haal_bijlage(state, hu, &state.cfg.media_path, "migrated", None, hdrs, max_bytes).await {
                        hoes = Some(u);
                        media_cnt += 1;
                    }
                }
                if duur.is_some() || artiest.is_some() || hoes.is_some() {
                    let _ = state
                        .db
                        .run(move |conn| {
                            let _ = conn.execute(
                                "UPDATE audio_tracks SET duration = COALESCE(?, duration), artist = COALESCE(?, artist), cover_url = COALESCE(?, cover_url) WHERE id = ?",
                                params![duur, artiest, hoes, eid],
                            );
                            Ok(())
                        })
                        .await;
                    tracks_bijgewerkt += 1;
                } else {
                    overgeslagen_tracks += 1;
                }
                continue;
            }

            let urls_arr: Vec<Value> = match a.get("url") {
                Some(Value::Array(arr)) => arr.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            };
            let norm_urls: Vec<(String, String)> = urls_arr
                .into_iter()
                .filter_map(|u| match u {
                    Value::String(s) => Some((s, String::new())),
                    Value::Object(m) => m.get("href").and_then(Value::as_str).map(|h| (h.to_owned(), m.get("mediaType").and_then(Value::as_str).unwrap_or("").to_owned())),
                    _ => None,
                })
                .collect();
            let bestand_link = norm_urls
                .iter()
                .find(|(_, mt)| mt.to_ascii_lowercase().starts_with("audio/"))
                .or_else(|| norm_urls.iter().find(|(h, _)| h.contains("/audio/stream/")))
                .map(|(h, _)| h.clone());
            let externe: Vec<String> = norm_urls
                .iter()
                .map(|(h, _)| h.clone())
                .filter(|h| {
                    let l = h.to_ascii_lowercase();
                    l.contains("spotify") || l.contains("youtube") || l.contains("youtu.be") || l.contains("soundcloud") || l.contains("bandcamp")
                })
                .collect();

            let Some(bron_u) = bestand_link.filter(|u| u.starts_with("http://") || u.starts_with("https://")) else {
                if !externe.is_empty() {
                    let sp = externe.iter().find(|u| u.to_ascii_lowercase().contains("spotify")).cloned();
                    let yt = externe.iter().find(|u| u.to_ascii_lowercase().contains("youtube") || u.to_ascii_lowercase().contains("youtu.be")).cloned();
                    let sc = externe.iter().find(|u| u.to_ascii_lowercase().contains("soundcloud")).cloned();
                    let sid_l = site_id.clone();
                    let tid_l = tid.clone();
                    let name = a.get("name").and_then(Value::as_str).unwrap_or("zonder titel").to_owned();
                    let artist = a.get("summary").or_else(|| a.get("artist")).and_then(Value::as_str).map(str::to_owned);
                    let sc_l = site_slug.to_owned();
                    let aid_l = aid.to_owned();
                    let tgt_l = format!("{me}/ap/tracks/{tid_l}");
                    let src_l = bron_actor_id.clone();
                    let ok = state
                        .db
                        .run(move |conn| {
                            conn.execute(
                                "INSERT OR REPLACE INTO audio_tracks (id, site_id, title, artist, media_id, link_spotify, link_youtube, link_soundcloud, fedi_open) VALUES (?,?,?,?,NULL,?,?,?,0)",
                                params![tid_l, sid_l, name, artist, sp, yt, sc],
                            )?;
                            record_migrated(conn, &sc_l, &aid_l, &tgt_l, &src_l, false);
                            Ok(())
                        })
                        .await
                        .is_ok();
                    if ok {
                        track_kaart.insert(aid.to_owned(), tid.clone());
                        if let Some(r) = ruw_id(aid) {
                            ruw_kaart.insert(r, tid.clone());
                        }
                        tracks_links += 1;
                        tracks_binnen += 1;
                    } else {
                        tracks_mislukt += 1;
                    }
                } else {
                    tracks_mislukt += 1;
                }
                continue;
            };

            let sc_a = site_slug.to_owned();
            let bu_c = bron_u.clone();
            let cfg_a = state.cfg.clone();
            let hdrs_a = state.db.run(move |conn| Ok(signed_get_headers(conn, &cfg_a, &sc_a, &bu_c, "*/*"))).await.ok().flatten();
            let Some((_, g_mime, g_size, g_fname, g_abs)) = haal_bijlage(state, &bron_u, &state.cfg.audio_path, "", None, hdrs_a, max_bytes).await else {
                tracks_mislukt += 1;
                warnings.push(format!("nummer niet opgehaald: {}", a.get("name").and_then(Value::as_str).unwrap_or(&bron_u)));
                continue;
            };
            let mut hoes = None;
            let h_url = a.get("icon").or_else(|| a.get("image")).and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)));
            if let Some(hu) = h_url.filter(|s| s.starts_with("http://") || s.starts_with("https://")) {
                let sc_h = site_slug.to_owned();
                let hu_c = hu.to_owned();
                let cfg_h = state.cfg.clone();
                let hdrs_h = state.db.run(move |conn| Ok(signed_get_headers(conn, &cfg_h, &sc_h, &hu_c, "*/*"))).await.ok().flatten();
                if let Some((u, _, _, _, _)) = haal_bijlage(state, hu, &state.cfg.media_path, "migrated", None, hdrs_h, max_bytes).await {
                    hoes = Some(u);
                    media_cnt += 1;
                } else {
                    warnings.push(format!("hoes niet opgehaald: {}", a.get("name").and_then(Value::as_str).unwrap_or(hu)));
                }
            }

            let mid = random::uuid_v4();
            let sid_t = site_id.clone();
            let tid_t = tid.clone();
            let title = a.get("name").and_then(Value::as_str).unwrap_or("zonder titel").to_owned();
            let artist = a.get("summary").or_else(|| a.get("artist")).and_then(Value::as_str).map(str::to_owned);
            let album = a.get("album").and_then(Value::as_str).map(str::to_owned);
            let dur = duur_seconden(a.get("duration"));
            let sc_t = site_slug.to_owned();
            let aid_t = aid.to_owned();
            let tgt_t = format!("{me}/ap/tracks/{tid_t}");
            let src_t = bron_actor_id.clone();
            let ok = state
                .db
                .run(move |conn| {
                    conn.execute(
                        "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)",
                        params![mid, sid_t, g_fname, g_mime, g_size as i64, g_abs],
                    )?;
                    conn.execute(
                        "INSERT INTO audio_tracks (id, site_id, title, artist, album, duration, media_id, cover_url, fedi_open) VALUES (?,?,?,?,?,?,?,?,0)",
                        params![tid_t, sid_t, title, artist, album, dur, mid, hoes],
                    )?;
                    record_migrated(conn, &sc_t, &aid_t, &tgt_t, &src_t, false);
                    Ok(())
                })
                .await
                .is_ok();
            if ok {
                track_kaart.insert(aid.to_owned(), tid.clone());
                if let Some(r) = ruw_id(aid) {
                    ruw_kaart.insert(r, tid.clone());
                }
                tracks_binnen += 1;
            } else {
                tracks_mislukt += 1;
            }
        }
    }

    let sid_lk = site_id.clone();
    let bo_lk = bron_origin.clone();
    let links_bt = state.db.run(move |conn| Ok(post_links_bijtrekken(conn, &sid_lk, &bo_lk))).await.unwrap_or(0);
    if links_bt > 0 {
        rapport["linksBijgetrokken"] = json!(links_bt);
    }

    let paren: Vec<(String, String)> = ruw_kaart.into_iter().filter(|(o, n)| !o.is_empty() && o != n).collect();
    if !paren.is_empty() {
        let sid_r = site_id.clone();
        tekst_bijgewerkt = state
            .db
            .run(move |conn| {
                let mut n = 0usize;
                for (oud, nieuw) in paren {
                    n += conn
                        .execute(
                            "UPDATE posts SET content = REPLACE(content, ?, ?) WHERE site_id = ? AND content LIKE ?",
                            [
                                format!("[[track:{oud}]]"),
                                format!("[[track:{nieuw}]]"),
                                sid_r.clone(),
                                format!("%[[track:{oud}]]%"),
                            ],
                        )
                        .unwrap_or(0);
                }
                Ok(n)
            })
            .await
            .unwrap_or(0);
    }

    if let Some(pl_url) = streams.iter().find(|u| u.trim_end_matches('/').ends_with("/playlists"))
        && !track_kaart.is_empty()
        && let (_, Some(coll)) = signed_get_json(state, &base, site_slug, pl_url).await
    {
        let lijst = coll.get("orderedItems").or_else(|| coll.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
        for p in lijst.into_iter().take(200) {
            let Some(uri) = p.as_str().or_else(|| p.get("id").and_then(Value::as_str)).map(str::to_owned) else {
                continue;
            };
            let plc = if p.get("orderedItems").or_else(|| p.get("items")).is_some() {
                p
            } else {
                let (_, Some(fetched)) = signed_get_json(state, &base, site_slug, &uri).await else {
                    playlists_mislukt += 1;
                    continue;
                };
                fetched
            };
            let raw_items = plc.get("orderedItems").or_else(|| plc.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
            let nummers: Vec<String> = raw_items
                .iter()
                .filter_map(|x| x.as_str().or_else(|| x.get("id").and_then(Value::as_str)))
                .filter_map(|id| track_kaart.get(id).cloned())
                .collect();
            if nummers.is_empty() {
                warnings.push(format!("playlist {}: geen van de nummers is aangekomen, overgeslagen", plc.get("name").and_then(Value::as_str).unwrap_or(&uri)));
                continue;
            }
            let kwijt = raw_items.len().saturating_sub(nummers.len());
            if kwijt > 0 {
                warnings.push(format!("playlist {}: {kwijt} nummer(s) ontbraken en zijn eruit gelaten", plc.get("name").and_then(Value::as_str).unwrap_or(&uri)));
            }
            let mut pl_hoes = None;
            let h_url = plc.get("icon").or_else(|| plc.get("image")).and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)));
            if let Some(hu) = h_url.filter(|s| s.starts_with("http://") || s.starts_with("https://")) {
                let sc_h = site_slug.to_owned();
                let hu_c = hu.to_owned();
                let cfg_h = state.cfg.clone();
                let hdrs = state.db.run(move |conn| Ok(signed_get_headers(conn, &cfg_h, &sc_h, &hu_c, "*/*"))).await.ok().flatten();
                if let Some((u, _, _, _, _)) = haal_bijlage(state, hu, &state.cfg.media_path, "migrated", None, hdrs, max_bytes).await {
                    pl_hoes = Some(u);
                    media_cnt += 1;
                }
            }
            let pl_id = ruw_id(&uri).unwrap_or_else(random::uuid_v4);
            let sid_pl = site_id.clone();
            let title = plc.get("name").and_then(Value::as_str).unwrap_or("zonder titel").to_owned();
            let artist = plc.get("artist").and_then(Value::as_str).map(str::to_owned);
            let year = plc.get("year").and_then(Value::as_i64);
            let kind = plc.get("shaer:kind").and_then(Value::as_str).map(str::to_owned);
            let sc_pl = site_slug.to_owned();
            let tgt_pl = format!("{me}/ap/playlists/{pl_id}");
            let src_pl = bron_actor_id.clone();
            let ok = state
                .db
                .run(move |conn| {
                    conn.execute(
                        "INSERT INTO playlists (id, site_id, title, artist, year, kind, cover_url) VALUES (?,?,?,?,?,?,?)
                         ON CONFLICT(id) DO UPDATE SET
                           title = excluded.title,
                           artist = COALESCE(playlists.artist, excluded.artist),
                           cover_url = COALESCE(playlists.cover_url, excluded.cover_url)",
                        params![pl_id, sid_pl, title, artist, year, kind, pl_hoes],
                    )?;
                    conn.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?", [&pl_id])?;
                    for (idx, tid) in nummers.iter().enumerate() {
                        conn.execute("INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)", params![pl_id, tid, idx as i64])?;
                    }
                    record_migrated(conn, &sc_pl, &uri, &tgt_pl, &src_pl, false);
                    Ok(())
                })
                .await
                .is_ok();
            if ok {
                playlists_binnen += 1;
            } else {
                playlists_mislukt += 1;
            }
        }
    }

    let sc_done = site_slug.to_owned();
    let _ = state.db.run(move |conn| { set_migration_complete(conn, &sc_done, true); Ok(()) }).await;

    rapport["posts"] = json!(posts_cnt);
    rapport["overgeslagen"] = json!(skipped_cnt);
    rapport["opnieuw"] = json!(opnieuw_cnt);
    rapport["postsBijgewerkt"] = json!(updated_cnt);
    rapport["media"] = json!(media_cnt);
    rapport["mediaMislukt"] = json!(media_fail);
    rapport["tracksBinnen"] = json!(tracks_binnen);
    rapport["tracksMislukt"] = json!(tracks_mislukt);
    rapport["tracksBijgewerkt"] = json!(tracks_bijgewerkt);
    rapport["tracksLinks"] = json!(tracks_links);
    rapport["overgeslagenTracks"] = json!(overgeslagen_tracks);
    if tekst_bijgewerkt > 0 {
        rapport["tekstBijgewerkt"] = json!(tekst_bijgewerkt);
    }
    rapport["playlistsBinnen"] = json!(playlists_binnen);
    rapport["playlistsMislukt"] = json!(playlists_mislukt);
    rapport["waarschuwingen"] = json!(warnings);
    rapport
}
