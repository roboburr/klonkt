//! Uitgaande bezorging, wachtrij en backoff (`ap-transport.js`, `shaer-xzab`):
//!
//! - `deliver`: tekent een activiteit met RSA-SHA256 (`Signature` + `Digest`) en
//!   verstuurt hem over `safe_fetch` (`POST`).
//! - `enqueue_delivery` / `cancel_undelivered` / `deliver_now_or_queue`: zet
//!   activiteiten op volgorde per inbox; een `Delete` haalt niet-geprobeerde
//!   wachtende `Create`/`Update` uit de rij.
//! - `process_delivery_queue`: werkt tot 30 oudste rijen per inbox af, deelt
//!   backoff per server, herkent offline-zijn across >1 servers zonder pogingen
//!   te tellen, en geeft na 5 dagen (`DELIVERY_MAX_AGE_MS`) op.

use std::collections::HashSet;

use axum::http::Method;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use url::Url;

use super::actor::get_or_create_keys;
use super::actor_id;
use super::transport::{safe_fetch, signed_post_headers};
use crate::state::FederationState;
use crate::config::Config;
use crate::http::request::url_host;
use crate::row::JsRow;
use crate::{js, sites};

/// Vijf dagen in milliseconden (`DELIVERY_MAX_AGE_MS`).
pub const DELIVERY_MAX_AGE_MS: i64 = 5 * 24 * 60 * 60 * 1000;
const DELIVERY_BACKOFF_MIN: [i64; 8] = [1, 5, 15, 60, 180, 360, 720, 1440];
const OFFLINE_RETRY_MIN: i64 = 2;

/// `deliveryBackoffMinutes(attemptsSoFar)`.
pub fn delivery_backoff_minutes(attempts_so_far: i64) -> i64 {
    let idx = attempts_so_far.clamp(0, (DELIVERY_BACKOFF_MIN.len() - 1) as i64) as usize;
    DELIVERY_BACKOFF_MIN[idx]
}

/// `inboxHost(inbox)`: `host:port` (of `host`) in kleine letters, of `None`.
pub fn inbox_host(inbox: &str) -> Option<String> {
    Url::parse(inbox).ok().map(|u| url_host(&u).to_ascii_lowercase()).filter(|h| !h.is_empty())
}

/// `deliveryExpired(createdAt, now)`: ouder dan 5 dagen (SQLite-UTC of ISO-8601).
pub fn delivery_expired(created_at: &str, now_ms: i64) -> bool {
    if created_at.is_empty() {
        return false;
    }
    js::db_date_parse(created_at)
        .map(|ts| now_ms - ts.as_millisecond() >= DELIVERY_MAX_AGE_MS)
        .unwrap_or(false)
}

/// `isNetworkError(e)`: alles behalve een expliciete SSRF-weigering.
pub fn is_network_error(err: &str) -> bool {
    !err.starts_with("ssrf")
}

fn object_id_of(activity: &Value) -> Option<&str> {
    let o = activity.get("object")?;
    match o {
        Value::String(s) => Some(s.as_str()),
        Value::Object(m) => m.get("id").and_then(Value::as_str),
        _ => None,
    }
}

pub fn canonical_local_note_id(base: &str, uri: Option<&str>) -> Option<String> {
    static PATH: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^/ap/notes/([^/]+)$").unwrap());
    let uri = uri?;
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let url = Url::parse(uri).ok()?;
    let raw = PATH.captures(url.path()).map(|c| c[1].to_owned()).unwrap_or_default();
    let id = js::decode_uri_component(&raw)?;
    let ours = Url::parse(&crate::ap::note_id(base, &id)).ok()?;
    (!id.is_empty() && url.as_str() == ours.as_str()).then_some(id)
}

fn withdrawn_post(conn: &Connection, cfg: &Config, slug: &str, activity: &Value) -> bool {
    let ty = activity.get("type").and_then(Value::as_str);
    if !cfg.pap || !matches!(ty, Some("Create") | Some("Update")) {
        return false;
    }
    let base = cfg.public_base_url.as_deref().unwrap_or("");
    let Some(id) = canonical_local_note_id(base, object_id_of(activity)) else {
        return false;
    };
    conn.query_row(
        "SELECT 1 FROM pap_moderation_actions WHERE slug = ? AND post_id = ? AND action IN ('hide', 'delete') LIMIT 1",
        params![slug, id],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CancelResult {
    pub cancelled: usize,
    pub may_have_arrived: bool,
}

/// `cancelUndelivered(inbox, objectId)`: haalt niet-afgeleverde Create/Update
/// van hetzelfde object voor deze inbox uit de wachtrij.
pub fn cancel_undelivered(conn: &Connection, inbox: &str, object_id: &str) -> CancelResult {
    if inbox.is_empty() || object_id.is_empty() {
        return CancelResult::default();
    }
    let Ok(mut stmt) = conn.prepare("SELECT id, body, attempts, tried FROM ap_delivery WHERE inbox = ?") else {
        return CancelResult::default();
    };
    let Ok(rows) = stmt.query_map([inbox], JsRow::from_row) else {
        return CancelResult::default();
    };
    let mut res = CancelResult::default();
    for row in rows.flatten() {
        let Some(act) = row.str("body").and_then(|b| serde_json::from_str::<Value>(&b).ok()) else {
            continue;
        };
        if !matches!(act.get("type").and_then(Value::as_str), Some("Create") | Some("Update")) {
            continue;
        }
        if object_id_of(&act) != Some(object_id) {
            continue;
        }
        if row.truthy("tried")
            || matches!(row.value("attempts"), rusqlite::types::Value::Integer(n) if *n > 0)
        {
            res.may_have_arrived = true;
        }
        let _ = conn.execute("DELETE FROM ap_delivery WHERE id = ?", params![row.value("id")]);
        res.cancelled += 1;
    }
    res
}

/// `enqueueDelivery(slug, inbox, activity, { tried })`.
pub fn enqueue_delivery(conn: &Connection, cfg: &Config, slug: &str, inbox: &str, activity: &Value, tried: bool) {
    if slug.is_empty() || inbox.is_empty() || !activity.is_object() {
        return;
    }
    if sites::pap_site_muted(conn, cfg.pap, slug).unwrap_or(true) {
        return;
    }
    if withdrawn_post(conn, cfg, slug, activity) {
        return;
    }
    let _ = conn.execute(
        "INSERT INTO ap_delivery (slug, inbox, host, body, attempts, next_at, tried) VALUES (?,?,?,?,0,CURRENT_TIMESTAMP,?)",
        params![slug, inbox, inbox_host(inbox), js::stringify(activity), if tried { 1 } else { 0 }],
    );
}

fn mark_follower_delivery(conn: &Connection, slug: &str, inbox: &str, ok: bool) {
    if slug.is_empty() || inbox.is_empty() {
        return;
    }
    let sql = if ok {
        "UPDATE ap_followers SET last_delivery_at = CURRENT_TIMESTAMP WHERE slug = ? AND (inbox = ? OR shared_inbox = ?)"
    } else {
        "UPDATE ap_followers SET last_error_at = CURRENT_TIMESTAMP WHERE slug = ? AND (inbox = ? OR shared_inbox = ?)"
    };
    let _ = conn.execute(sql, params![slug, inbox, inbox]);
}

/// `deliver(inboxUrl, bodyObj, keyId, privatePem)`: tekent een activiteit en
/// verstuurt hem naar `inbox_url`.
pub async fn deliver(
    state: &FederationState,
    inbox_url: &str,
    activity: &Value,
    key_id: &str,
    private_pem: &str,
) -> Result<u16, String> {
    let actor = key_id.split('#').next().unwrap_or("").to_owned();
    let st = state.clone();
    let muted = state
        .db
        .run(move |conn| sites::pap_actor_muted(conn, st.cfg.pap, st.cfg.public_base_url.as_deref(), &actor))
        .await
        .unwrap_or(false);
    if muted {
        return Ok(403);
    }
    let url = Url::parse(inbox_url).map_err(|e| format!("bad-inbox-url: {e}"))?;
    let body = js::stringify(activity).into_bytes();
    let headers = signed_post_headers(key_id, private_pem, &url, &body).ok_or_else(|| "sign-failed".to_owned())?;
    if let Some(code) = super::inbox::handle_inbox_loopback(state, inbox_url, &headers, &body).await {
        return Ok(code);
    }
    let resp = safe_fetch(&state.cfg, Method::POST, inbox_url, headers, Some(body)).await?;
    Ok(resp.status)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    Sent,
    Queued,
    Cancelled,
}

/// `deliverNowOrQueue(slug, inbox, activity, keyId, privPem)`.
pub async fn deliver_now_or_queue(
    state: &FederationState,
    slug: &str,
    inbox: &str,
    activity: &Value,
    key_id: &str,
    priv_pem: &str,
) -> DeliveryOutcome {
    if inbox.is_empty() {
        return DeliveryOutcome::Queued;
    }
    enum Gate {
        Cancelled,
        QueueNow,
        TryNow,
    }
    let st = state.clone();
    let slug_s = slug.to_owned();
    let inbox_s = inbox.to_owned();
    let act_c = activity.clone();
    let gate = state
        .db
        .run(move |conn| {
            if sites::pap_site_muted(conn, st.cfg.pap, &slug_s).unwrap_or(false) {
                return Ok(Gate::Cancelled);
            }
            if withdrawn_post(conn, &st.cfg, &slug_s, &act_c) {
                return Ok(Gate::Cancelled);
            }
            if act_c.get("type").and_then(Value::as_str) == Some("Delete")
                && let Some(oid) = object_id_of(&act_c)
            {
                let c = cancel_undelivered(conn, &inbox_s, oid);
                if c.cancelled > 0 && !c.may_have_arrived {
                    return Ok(Gate::Cancelled);
                }
            }
            let may_send = sites::pap_site_may_send(st.cfg.pap, "d.slug");
            let pend = conn
                .query_row(
                    &format!("SELECT 1 FROM ap_delivery d WHERE inbox = ? AND {may_send} LIMIT 1"),
                    [&inbox_s],
                    |_| Ok(()),
                )
                .optional()
                .ok()
                .flatten()
                .is_some();
            let host_waits = inbox_host(&inbox_s)
                .and_then(|h| {
                    conn.query_row(
                        "SELECT 1 FROM ap_delivery WHERE host = ? AND datetime(next_at) > datetime('now') LIMIT 1",
                        [&h],
                        |_| Ok(()),
                    )
                    .optional()
                    .ok()
                    .flatten()
                })
                .is_some();
            if pend || host_waits {
                enqueue_delivery(conn, &st.cfg, &slug_s, &inbox_s, &act_c, false);
                Ok(Gate::QueueNow)
            } else {
                Ok(Gate::TryNow)
            }
        })
        .await;

    match gate {
        Ok(Gate::Cancelled) => return DeliveryOutcome::Cancelled,
        Ok(Gate::QueueNow) => return DeliveryOutcome::Queued,
        Ok(Gate::TryNow) | Err(_) => {}
    }

    if let Ok(code) = deliver(state, inbox, activity, key_id, priv_pem).await
        && (200..300).contains(&code)
    {
        let slug_s = slug.to_owned();
        let inbox_s = inbox.to_owned();
        let _ = state.db.run(move |conn| Ok(mark_follower_delivery(conn, &slug_s, &inbox_s, true))).await;
        return DeliveryOutcome::Sent;
    }

    let st = state.clone();
    let slug_s = slug.to_owned();
    let inbox_s = inbox.to_owned();
    let act_c = activity.clone();
    let _ = state
        .db
        .run(move |conn| Ok(enqueue_delivery(conn, &st.cfg, &slug_s, &inbox_s, &act_c, true)))
        .await;
    DeliveryOutcome::Queued
}

struct DueRow {
    id: i64,
    slug: String,
    inbox: String,
    host: Option<String>,
    created_at: String,
    attempts: i64,
    activity: Option<Value>,
    key_id: String,
    priv_pem: String,
    withdrawn: bool,
}

enum Outcome {
    Delete(i64),
    Succeeded { id: i64, slug: String, inbox: String },
    Failed { row: DueRow, network: bool, host: Option<String> },
    Skipped { id: i64 },
}

/// `processDeliveryQueue()` uit `ap-transport.js`: werkt maximaal 30 oudste
/// rijen per inbox af, met server-brede backoff en offline-herkenning.
pub async fn process_delivery_queue(state: &FederationState) {
    let Ok(_guard) = state.delivery_lock.try_lock() else {
        return;
    };
    let st = state.clone();
    let due_rows: Vec<DueRow> = match state
        .db
        .run(move |conn| -> rusqlite::Result<Vec<DueRow>> {
            let base = st.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
            let may_d = sites::pap_site_may_send(st.cfg.pap, "d.slug");
            let may_o = sites::pap_site_may_send(st.cfg.pap, "o.slug");
            let sql = format!(
                "SELECT d.id, d.slug, d.inbox, d.host, d.body, d.attempts, d.created_at
                 FROM ap_delivery d
                 WHERE datetime(d.next_at) <= datetime('now')
                   AND {may_d}
                   AND NOT EXISTS (SELECT 1 FROM ap_delivery o WHERE o.inbox = d.inbox AND o.id < d.id AND {may_o})
                 ORDER BY d.id LIMIT 30"
            );
            let mut stmt = conn.prepare(&sql)?;
            let raw_rows = stmt
                .query_map([], JsRow::from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut out = Vec::with_capacity(raw_rows.len());
            for r in raw_rows {
                if sites::pap_site_muted(conn, st.cfg.pap, &r.str("slug").unwrap_or_default()).unwrap_or(false) {
                    continue;
                }
                let id = match r.value("id") {
                    rusqlite::types::Value::Integer(n) => *n,
                    _ => continue,
                };
                let slug = r.str("slug").unwrap_or_default();
                let inbox = r.str("inbox").unwrap_or_default();
                let host = r.or("host").or_else(|| inbox_host(&inbox));
                let attempts = match r.value("attempts") {
                    rusqlite::types::Value::Integer(n) => *n,
                    _ => 0,
                };
                let created_at = r.str("created_at").unwrap_or_default();
                let activity = r.str("body").and_then(|b| serde_json::from_str::<Value>(&b).ok());
                let withdrawn = activity.as_ref().is_some_and(|a| withdrawn_post(conn, &st.cfg, &slug, a));
                let (key_id, priv_pem) = if !withdrawn && activity.is_some() {
                    let (_, priv_pem) = get_or_create_keys(conn, &slug)?;
                    (format!("{}#main-key", actor_id(&base, &slug)), priv_pem)
                } else {
                    (String::new(), String::new())
                };
                out.push(DueRow { id, slug, inbox, host, created_at, attempts, activity, key_id, priv_pem, withdrawn });
            }
            Ok(out)
        })
        .await
    {
        Ok(rows) if !rows.is_empty() => rows,
        _ => return,
    };

    let mut down = HashSet::new();
    let mut answered = false;
    let mut done = Vec::new();
    let mut failed = Vec::new();
    let mut skipped = Vec::new();

    for row in due_rows {
        if row.withdrawn {
            done.push(Outcome::Delete(row.id));
            continue;
        }
        if let Some(ref h) = row.host
            && down.contains(h)
        {
            skipped.push(Outcome::Skipped { id: row.id });
            continue;
        }
        let mut ok = false;
        let mut network = false;
        if let Some(ref activity) = row.activity {
            match deliver(state, &row.inbox, activity, &row.key_id, &row.priv_pem).await {
                Ok(code) => {
                    answered = true;
                    ok = (200..300).contains(&code);
                }
                Err(e) => {
                    network = is_network_error(&e);
                }
            }
        }
        if ok {
            done.push(Outcome::Succeeded { id: row.id, slug: row.slug, inbox: row.inbox });
        } else {
            let host = row.host.clone();
            if let Some(ref h) = host {
                down.insert(h.clone());
            }
            failed.push(Outcome::Failed { row, network, host });
        }
    }

    let _ = state
        .db
        .run(move |conn| {
            for item in done {
                match item {
                    Outcome::Delete(id) => {
                        let _ = conn.execute("DELETE FROM ap_delivery WHERE id = ?", [id]);
                    }
                    Outcome::Succeeded { id, slug, inbox } => {
                        mark_follower_delivery(conn, &slug, &inbox, true);
                        let _ = conn.execute("DELETE FROM ap_delivery WHERE id = ?", [id]);
                    }
                    Outcome::Failed { .. } | Outcome::Skipped { .. } => {}
                }
            }
            if failed.is_empty() {
                return Ok(());
            }
            let now_ms = jiff::Timestamp::now().as_millisecond();
            let mut fail_hosts = HashSet::new();
            let mut all_network = true;
            for item in &failed {
                if let Outcome::Failed { network, host, .. } = item {
                    if !*network {
                        all_network = false;
                    }
                    if let Some(h) = host {
                        fail_hosts.insert(h.clone());
                    }
                }
            }
            let offline = !answered && all_network && fail_hosts.len() > 1;
            if offline {
                let later = js::iso(jiff::Timestamp::from_millisecond(now_ms + OFFLINE_RETRY_MIN * 60_000).expect("tijd"))
                    .unwrap_or_default();
                for item in &failed {
                    if let Outcome::Failed { row, .. } = item {
                        let _ = conn.execute("UPDATE ap_delivery SET next_at = ? WHERE id = ?", params![later, row.id]);
                    }
                }
                for item in &skipped {
                    if let Outcome::Skipped { id } = item {
                        let _ = conn.execute("UPDATE ap_delivery SET next_at = ? WHERE id = ?", params![later, id]);
                    }
                }
                tracing::warn!(
                    "[AP] delivery: no network for {} deliveries to {} servers; retrying in {} min, attempts untouched",
                    failed.len(),
                    fail_hosts.len(),
                    OFFLINE_RETRY_MIN
                );
                return Ok(());
            }

            for item in failed {
                if let Outcome::Failed { row, host, .. } = item {
                    if delivery_expired(&row.created_at, now_ms) {
                        mark_follower_delivery(conn, &row.slug, &row.inbox, false);
                        let _ = conn.execute("DELETE FROM ap_delivery WHERE id = ?", [row.id]);
                        tracing::warn!(
                            "[AP] delivery gave up after {} tries over 5 days -> {}",
                            row.attempts + 1,
                            row.inbox
                        );
                        continue;
                    }
                    let mins = delivery_backoff_minutes(row.attempts);
                    let next = js::iso(jiff::Timestamp::from_millisecond(now_ms + mins * 60_000).expect("tijd"))
                        .unwrap_or_default();
                    let _ = conn.execute(
                        "UPDATE ap_delivery SET attempts = ?, next_at = ? WHERE id = ?",
                        params![row.attempts + 1, next, row.id],
                    );
                    if let Some(h) = host {
                        let _ = conn.execute(
                            "UPDATE ap_delivery SET next_at = ? WHERE host = ? AND datetime(next_at) < datetime(?)",
                            params![next, h, next],
                        );
                    }
                }
            }
            Ok(())
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_en_vervaltijd_als_node() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, 7, 30].map(delivery_backoff_minutes),
            [1, 5, 15, 60, 180, 360, 720, 1440, 1440]
        );
        let nu = js::date_parse("2026-10-26T12:00:00Z").unwrap().as_millisecond();
        assert!(!delivery_expired("2026-10-21 12:00:01", nu));
        assert!(delivery_expired("2026-10-21 12:00:00", nu));
    }
}
