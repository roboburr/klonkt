//! Starterfeed voor wachtende PAP-accounts (`services/PapStarterFeed.js`).

use std::collections::HashMap;
use std::time::Duration;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::music::iso_sql;
use super::note::NoteEnv;
use super::outbox::{actor_object, build_create, self_author, with_primary_slug};
use super::timeline::gate_attachments;
use crate::state::FederationState;
use crate::http::reply::Reply;
use crate::js;
use crate::row::JsRow;

const PREFIX: &str = "pap-starter:";

pub fn starter_cursor(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.starts_with(PREFIX))
}

fn decode_page_cursor(value: &str) -> Option<(String, String)> {
    if !starter_cursor(Some(value)) || value.len() > 512 {
        return None;
    }
    let raw = URL_SAFE_NO_PAD.decode(&value[PREFIX.len()..]).ok()?;
    let pair: Value = serde_json::from_slice(&raw).ok()?;
    let arr = pair.as_array()?;
    if arr.len() == 2
        && let (Some(a), Some(b)) = (arr[0].as_str(), arr[1].as_str())
    {
        return Some((a.to_owned(), b.to_owned()));
    }
    None
}

#[derive(Clone, Copy)]
pub struct StarterGates {
    pub images_allowed: bool,
    pub music_allowed: bool,
    pub video_allowed: bool,
    pub quotes_allowed: bool,
}

fn snapshot(
    conn: &Connection,
    pap: bool,
    inbox: &str,
    base: &str,
    before_raw: Option<&str>,
    limit_raw: Option<&str>,
    gates: StarterGates,
) -> rusqlite::Result<Option<(Vec<Value>, Option<String>)>> {
    let before = match before_raw.filter(|s| !s.is_empty()) {
        Some(raw) => match decode_page_cursor(raw) {
            Some(pair) => Some(pair),
            None => return Ok(None),
        },
        None => None,
    };
    let limit = limit_raw
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&n| n != 0)
        .unwrap_or(60)
        .clamp(1, 60) as usize;
    let published = iso_sql("COALESCE(p.published_at, p.created_at)");
    let cursor_sql = if before.is_some() {
        format!("AND ({published}, p.id) < (?, ?)")
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT p.*, {published} AS published_key
           FROM posts p
           JOIN sites s ON s.id = p.site_id
           JOIN users u ON u.id = s.owner_id
          WHERE p.status = 'published'
            AND COALESCE(s.is_public, 1) = 1 AND u.pap_status = 'approved' AND u.pap_suspended_at IS NULL AND u.pap_closing_at IS NULL
            AND COALESCE(p.fan_only, 0) = 0 AND COALESCE(p.paid, 0) = 0
            AND COALESCE(p.ap_visibility, 'public') IN ('public', 'quiet')
            {cursor_sql}
          ORDER BY published_key DESC, p.id DESC LIMIT ?"
    );
    let mut p_vec: Vec<Sql> = Vec::new();
    if let Some((ref k, ref id)) = before {
        p_vec.push(Sql::Text(k.clone()));
        p_vec.push(Sql::Text(id.clone()));
    }
    p_vec.push(Sql::Integer((limit + 1) as i64));
    let mut st = conn.prepare(&sql)?;
    let rows: Vec<JsRow> = st
        .query_map(params_from_iter(p_vec), JsRow::from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = rows.len() > limit;
    let page: Vec<JsRow> = rows.into_iter().take(limit).collect();

    let mut sites: HashMap<String, JsRow> = HashMap::new();
    for post in &page {
        if let Some(sid) = post.str("site_id")
            && !sites.contains_key(&sid)
            && let Some(site) = conn
                .query_row("SELECT * FROM sites WHERE id = ?", [&sid], JsRow::from_row)
                .optional()?
        {
            sites.insert(sid, site);
        }
    }
    let env = NoteEnv::new(base, pap);
    let mut ordered_items = Vec::with_capacity(page.len());
    for post in &page {
        let Some(sid) = post.str("site_id") else { continue };
        let Some(site) = sites.get(&sid) else { continue };
        let mut item = build_create(conn, &env, site, post)?;
        let author = self_author(base, pap, &with_primary_slug(conn, site)?);
        let actor_v = item.get("actor").cloned();
        if let Some(obj) = item.get_mut("object").and_then(Value::as_object_mut) {
            if let Some(attr) = actor_object(actor_v, &author) {
                obj.insert("attributedTo".into(), attr);
            }
            let att = obj.remove("attachment");
            if let Some(gated) = gate_attachments(att, gates.images_allowed, gates.music_allowed, gates.video_allowed) {
                obj.insert("attachment".into(), gated);
            }
            if !gates.quotes_allowed {
                obj.remove("quote");
                obj.remove("quoteUri");
                obj.remove("_misskey_quote");
            }
        }
        ordered_items.push(item);
    }
    let next = if has_more && let Some(last) = page.last() {
        let key = last.str("published_key").unwrap_or_default();
        let pid = last.str("id").unwrap_or_default();
        let tok = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(js::stringify(&json!([key, pid])).as_bytes()));
        Some(format!("{inbox}?before={}&limit={limit}", js::encode_uri_component(&tok)))
    } else {
        None
    };
    Ok(Some((ordered_items, next)))
}

fn page_value(ordered_items: &[Value], next: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("orderedItems".into(), Value::Array(ordered_items.to_vec()));
    if let Some(n) = next {
        m.insert("next".into(), json!(n));
    }
    Value::Object(m)
}

fn cursor_of(page_val: &Value, caps: &Value) -> String {
    let digest = Sha256::digest(js::stringify(&json!([page_val, caps])).as_bytes());
    format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(digest))
}

pub enum StarterOutcome {
    Approved,
    Reply(Reply),
}

pub async fn starter_feed(
    state: &FederationState,
    base: &str,
    slug: &str,
    user_id: &str,
    before: Option<&str>,
    since: Option<&str>,
    limit: Option<&str>,
    wait_s: u64,
    gates: StarterGates,
    capabilities: Map<String, Value>,
) -> Result<StarterOutcome, crate::db::DbError> {
    let id = format!("{base}/ap/users/{}/inbox", js::encode_uri_component(slug));
    let mut caps_map = capabilities;
    caps_map.insert("shaer:compose".into(), json!(false));
    caps_map.insert("shaer:replies".into(), json!(false));
    caps_map.insert("shaer:messages".into(), json!(false));
    caps_map.insert("shaer:accountMove".into(), json!(false));
    let caps = Value::Object(caps_map);

    let pap = state.cfg.pap;
    let id_db = id.clone();
    let base_db = base.to_owned();
    let before_db = before.map(str::to_owned);
    let limit_db = limit.map(str::to_owned);
    let snap = state
        .db
        .run(move |conn| snapshot(conn, pap, &id_db, &base_db, before_db.as_deref(), limit_db.as_deref(), gates))
        .await?;
    let Some((mut ordered_items, mut next)) = snap else {
        return Ok(StarterOutcome::Reply(Reply::new().send_status(StatusCode::BAD_REQUEST)));
    };
    let mut pv = page_value(&ordered_items, next.as_deref());
    let mut cursor = cursor_of(&pv, &caps);

    if before.is_none_or(str::is_empty) && since == Some(cursor.as_str()) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_s);
        loop {
            let uid = user_id.to_owned();
            let u = state
                .db
                .run(move |conn| {
                    conn.query_row(
                        "SELECT pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?",
                        params![uid],
                        JsRow::from_row,
                    )
                    .optional()
                })
                .await?;
            let Some(u) = u else {
                return Ok(StarterOutcome::Reply(Reply::new().send_status(StatusCode::FORBIDDEN)));
            };
            if u.truthy("pap_suspended_at") {
                return Ok(StarterOutcome::Reply(
                    Reply::new().status(StatusCode::FORBIDDEN).json(&json!({ "error": "account_suspended" })),
                ));
            }
            if u.truthy("pap_closing_at") {
                return Ok(StarterOutcome::Reply(
                    Reply::new().status(StatusCode::UNAUTHORIZED).json(&json!({ "error": "invalid_token" })),
                ));
            }
            match u.str("pap_status").as_deref() {
                Some("approved") => return Ok(StarterOutcome::Approved),
                Some("pending") => {}
                _ => return Ok(StarterOutcome::Reply(Reply::new().send_status(StatusCode::FORBIDDEN))),
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            let step = (deadline - now).min(Duration::from_millis(2000));
            tokio::time::sleep(step).await;
        }
        let id_db = id.clone();
        let base_db = base.to_owned();
        let before_db = before.map(str::to_owned);
        let limit_db = limit.map(str::to_owned);
        if let Some((oi, nx)) = state
            .db
            .run(move |conn| snapshot(conn, pap, &id_db, &base_db, before_db.as_deref(), limit_db.as_deref(), gates))
            .await?
        {
            ordered_items = oi;
            next = nx;
            pv = page_value(&ordered_items, next.as_deref());
            cursor = cursor_of(&pv, &caps);
        }
        if since == Some(cursor.as_str()) {
            return Ok(StarterOutcome::Reply(
                Reply::new().vary("Authorization").cache_control("private, no-store").status(StatusCode::NOT_MODIFIED).end(),
            ));
        }
    }

    let paged = before.is_some_and(|s| !s.is_empty());
    let mut doc = Map::new();
    doc.insert("@context".into(), super::CONTEXT.clone());
    doc.insert(
        "id".into(),
        json!(if let Some(b) = before.filter(|s| !s.is_empty()) {
            format!("{id}?before={}", js::encode_uri_component(b))
        } else {
            id.clone()
        }),
    );
    doc.insert("type".into(), json!(if paged { "OrderedCollectionPage" } else { "OrderedCollection" }));
    if paged {
        doc.insert("partOf".into(), json!(id));
    }
    doc.insert("orderedItems".into(), Value::Array(ordered_items));
    if let Some(nx) = next {
        doc.insert("next".into(), json!(nx));
    }
    doc.insert("shaer:capabilities".into(), caps);
    doc.insert("shaer:feedMode".into(), json!("starter"));
    doc.insert("shaer:cursor".into(), json!(cursor));
    Ok(StarterOutcome::Reply(super::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true)))
}
