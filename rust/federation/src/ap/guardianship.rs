//! Guardianship (FEP-633c), verzoeken en Playtime-deuren bij binnenkomst
//! (`services/guardianship/*`, `services/door.js`, `services/door-watch.js`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use axum::http::Method;
use axum::http::header::ACCEPT;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use super::actor::{derive_handle, get_or_create_keys, list_guardians as list_guardian_uris};
use super::delivery::deliver_now_or_queue;
use super::timeline::{first_type, id_of, local_slug_of};
use super::transport::{fetch_actor, safe_fetch};
use super::{Paging, actor_id, new_rid, paged_collection};
use crate::state::FederationState;
use crate::identity_proof::{public_key_from_did_key, verify_eddsa_jcs_2022};
use crate::js;
use crate::row::JsRow;

pub const GUARDIAN_RELATIONSHIP: &str = "https://ns.klonkt.com/shaer#Guardian";
pub const GUARDIAN_RELATIONSHIP_COMPACT: &str = "shaer:Guardian";
pub const POLICY_REQUEST_TTL_MS: i64 = 7 * 24 * 3600 * 1000;
pub const POLICY_MISSES_FOR_DORMANT: usize = 3;
pub const LAPSE_WINDOW_MS: i64 = 14 * 24 * 3600 * 1000;
pub const GATED_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
const DOOR_GUARDIAN_CACHE_MS: i64 = 5 * 60 * 1000;

pub fn is_guardian_relationship(v: &str) -> bool {
    v == GUARDIAN_RELATIONSHIP || v == GUARDIAN_RELATIONSHIP_COMPACT
}

pub fn carries_guardians(doc: &Value) -> bool {
    match doc.get("shaer:guardians") {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(m)) => m.get("items").and_then(Value::as_array).map_or(true, |a| !a.is_empty()),
        _ => false,
    }
}

pub fn is_help_request(o: &Value) -> bool {
    o.get("shaer:helpRequest") == Some(&Value::Bool(true)) || o.get("helpRequest") == Some(&Value::Bool(true))
}

pub fn is_wave(o: &Value) -> bool {
    o.get("shaer:wave") == Some(&Value::Bool(true)) || o.get("wave") == Some(&Value::Bool(true))
}

pub fn object_has_guardians(o: &Value) -> bool {
    o.get("shaer:hasGuardians") == Some(&Value::Bool(true)) || o.get("hasGuardians") == Some(&Value::Bool(true))
}

pub fn is_away(o: &Value) -> bool {
    o.get("shaer:away") == Some(&Value::Bool(true)) || o.get("away") == Some(&Value::Bool(true))
}

pub fn parse_end_time(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    match v {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64),
        Value::String(s) if !s.trim().is_empty() => js::date_parse(s).map(|ts| ts.as_millisecond()),
        _ => None,
    }
}

// ── Playtime-deuren (in-geheugen stand voor door-watch.js) ───────────────────

pub const MAX_DOOR_BYTES: usize = 8192;
pub const DOOR_WRITES_PER_HOUR: usize = 60;
pub const DOOR_WATCH_NEW_PER_ROUND: usize = 25;
pub const DOOR_WATCH_RETRY_AFTER_MS: i64 = 7 * 24 * 3600 * 1000;

#[derive(Default)]
pub struct DoorMemory {
    boot: String,
    version: HashMap<String, u64>,
    open: HashMap<String, HashMap<String, (String, i64)>>,
    own: HashMap<String, (String, i64)>,
    own_writes: HashMap<String, Vec<i64>>,
    waiters: HashMap<String, Arc<Notify>>,
    ward_guardians_cache: HashMap<String, (i64, Vec<String>)>,
}

pub struct DoorState {
    mem: Mutex<DoorMemory>,
}

impl Default for DoorState {
    fn default() -> Self {
        let mem = DoorMemory {
            boot: format!("{:x}", jiff::Timestamp::now().as_millisecond().max(0)),
            ..Default::default()
        };
        Self { mem: Mutex::new(mem) }
    }
}

impl DoorState {
    pub fn mark_door(&self, slug: &str, door_id: &str, friend: &str, is_open: bool, since: i64) -> bool {
        let mut notify_opt = None;
        let changed = {
            let Ok(mut mem) = self.mem.lock() else { return false };
            let changed = if is_open {
                let entry = mem.open.entry(slug.to_owned()).or_default();
                if entry.get(door_id).is_some_and(|(f, _)| f == friend) {
                    false
                } else {
                    entry.insert(door_id.to_owned(), (friend.to_owned(), since));
                    true
                }
            } else {
                let mut removed = false;
                if let Some(m) = mem.open.get_mut(slug) {
                    removed = m.remove(door_id).is_some();
                    if m.is_empty() {
                        mem.open.remove(slug);
                    }
                }
                removed
            };
            if changed {
                *mem.version.entry(slug.to_owned()).or_insert(0) += 1;
                notify_opt = mem.waiters.remove(slug);
            }
            changed
        };
        if let Some(n) = notify_opt {
            n.notify_waiters();
        }
        changed
    }

    pub fn clear_doors(&self, slug: &str) -> bool {
        let mut notify_opt = None;
        let removed = {
            let Ok(mut mem) = self.mem.lock() else { return false };
            let removed = mem.open.remove(slug).is_some();
            if removed {
                *mem.version.entry(slug.to_owned()).or_insert(0) += 1;
                notify_opt = mem.waiters.remove(slug);
            }
            removed
        };
        if let Some(n) = notify_opt {
            n.notify_waiters();
        }
        removed
    }

    pub fn cursor(&self, slug: &str) -> String {
        let Ok(mem) = self.mem.lock() else { return "0.0".to_owned() };
        let v = mem.version.get(slug).copied().unwrap_or(0);
        format!("{}.{v}", mem.boot)
    }

    pub fn list_open_doors(&self, slug: &str) -> Vec<(String, String, i64)> {
        let Ok(mem) = self.mem.lock() else { return Vec::new() };
        let Some(m) = mem.open.get(slug) else { return Vec::new() };
        let mut items: Vec<(String, String, i64)> = m.iter().map(|(id, (f, s))| (id.clone(), f.clone(), *s)).collect();
        items.sort_by(|a, b| b.2.cmp(&a.2));
        items
    }

    pub fn wait_notifier(&self, slug: &str) -> Arc<Notify> {
        let Ok(mut mem) = self.mem.lock() else { return Arc::new(Notify::new()) };
        mem.waiters.entry(slug.to_owned()).or_insert_with(|| Arc::new(Notify::new())).clone()
    }

    pub fn allow_write(&self, slug: &str, now_ms: i64) -> Result<(), u64> {
        let Ok(mut mem) = self.mem.lock() else { return Ok(()) };
        let hour_ago = now_ms - 3_600_000;
        let recent = mem.own_writes.entry(slug.to_owned()).or_default();
        recent.retain(|&t| t > hour_ago);
        if recent.len() >= DOOR_WRITES_PER_HOUR {
            let retry_ms = (recent[0] + 3_600_000 - now_ms).max(1);
            let secs = (retry_ms as f64 / 1000.0).ceil().max(1.0) as u64;
            return Err(secs);
        }
        recent.push(now_ms);
        Ok(())
    }

    pub fn is_open(&self, slug: &str, door_id: &str) -> bool {
        self.mem
            .lock()
            .ok()
            .and_then(|m| m.open.get(slug).and_then(|d| d.get(door_id)).map(|_| true))
            .unwrap_or(false)
    }

    pub fn cached_guardians(&self, ward_uri: &str, now_ms: i64) -> Option<Vec<String>> {
        let mem = self.mem.lock().ok()?;
        let (at, list) = mem.ward_guardians_cache.get(ward_uri)?;
        if now_ms - *at < DOOR_GUARDIAN_CACHE_MS {
            Some(list.clone())
        } else {
            None
        }
    }

    pub fn cache_guardians(&self, ward_uri: &str, now_ms: i64, list: Vec<String>) {
        if let Ok(mut mem) = self.mem.lock() {
            if mem.ward_guardians_cache.len() > 500 {
                mem.ward_guardians_cache.clear();
            }
            mem.ward_guardians_cache.insert(ward_uri.to_owned(), (now_ms, list));
        }
    }

    pub fn get_own(&self, slug: &str) -> Option<(String, i64)> {
        self.mem.lock().ok()?.own.get(slug).cloned()
    }

    pub fn set_own(&self, slug: &str, body: String, now_ms: i64) -> bool {
        let Ok(mut mem) = self.mem.lock() else { return false };
        let opened_at = mem.own.get(slug).map(|(_, t)| *t).unwrap_or(now_ms);
        let came_online = !mem.own.contains_key(slug);
        mem.own.insert(slug.to_owned(), (body, opened_at));
        came_online
    }

    pub fn close_own(&self, slug: &str) -> bool {
        self.mem.lock().ok().and_then(|mut m| m.own.remove(slug)).is_some()
    }
}

pub fn door_in_sky(conn: &Connection, slug: &str, actor_uri: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?",
        params![slug, actor_uri],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
        || conn
            .query_row(
                "SELECT 1 FROM ap_following WHERE slug = ? AND actor_uri = ? AND status = 'accepted'",
                params![slug, actor_uri],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
}

pub fn door_subscribe(conn: &Connection, slug: &str, actor_uri: &str, inbox: &str, shared_inbox: Option<&str>) -> bool {
    if slug.is_empty() || actor_uri.is_empty() {
        return false;
    }
    conn.execute(
        "INSERT INTO ap_door_subscribers (slug, actor_uri, inbox, shared_inbox) VALUES (?,?,?,?)
         ON CONFLICT (slug, actor_uri) DO UPDATE SET inbox = excluded.inbox, shared_inbox = excluded.shared_inbox",
        params![slug, actor_uri, inbox, shared_inbox],
    )
    .is_ok()
}

pub fn door_unsubscribe(conn: &Connection, slug: &str, actor_uri: &str) -> bool {
    conn.execute(
        "DELETE FROM ap_door_subscribers WHERE slug = ? AND actor_uri = ?",
        params![slug, actor_uri],
    )
    .unwrap_or(0)
        > 0
}

pub async fn door_handle_answer(state: &FederationState, act: &Value, signer: &str) -> bool {
    let Some(ty) = first_type(act) else { return false };
    if signer.is_empty() || act.get("object").is_none() {
        return false;
    }
    let obj = &act["object"];
    let fid = id_of(Some(obj)).map(str::to_owned);
    let doel = obj.as_object().and_then(|m| id_of(m.get("object"))).map(str::to_owned);
    let signer_s = signer.to_owned();
    let row: Option<(String, String, String)> = state
        .db
        .run(move |conn| {
            if let Some(ref f) = fid
                && let Some(r) = conn
                    .query_row(
                        "SELECT slug, door_id, friend_uri FROM ap_door_follows WHERE follow_id = ? AND friend_uri = ?",
                        params![f, signer_s],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
            {
                return Ok(Some(r));
            }
            if let Some(ref d) = doel
                && let Some(r) = conn
                    .query_row(
                        "SELECT slug, door_id, friend_uri FROM ap_door_follows WHERE door_id = ? AND friend_uri = ?",
                        params![d, signer_s],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?
            {
                return Ok(Some(r));
            }
            Ok(None)
        })
        .await
        .ok()
        .flatten();
    let Some((slug, door_id, friend_uri)) = row else {
        return false;
    };
    let is_accept = ty == "Accept";
    let slug_db = slug.clone();
    let friend_db = friend_uri.clone();
    let _ = state
        .db
        .run(move |conn| {
            if is_accept {
                conn.execute(
                    "UPDATE ap_door_follows SET status = 'accepted' WHERE slug = ? AND friend_uri = ?",
                    params![slug_db, friend_db],
                )?;
            } else {
                let iso = js::iso(jiff::Timestamp::now()).unwrap_or_default();
                conn.execute(
                    "UPDATE ap_door_follows SET status = 'rejected', checked_at = ? WHERE slug = ? AND friend_uri = ?",
                    params![iso, slug_db, friend_db],
                )?;
            }
            Ok(())
        })
        .await;
    if is_accept {
        let st = state.clone();
        let door_c = door_id.clone();
        let friend_c = friend_uri.clone();
        tokio::spawn(async move {
            if let Ok(r) = safe_fetch(
                &st.cfg,
                Method::GET,
                &door_c,
                vec![(ACCEPT.to_string(), "application/activity+json".into())],
                None,
            )
            .await
            {
                if r.status == 200 {
                    let now = jiff::Timestamp::now().as_millisecond();
                    let since = serde_json::from_slice::<Value>(&r.body)
                        .ok()
                        .and_then(|d| d.get("proof").and_then(|p| p.get("created")).and_then(Value::as_str).and_then(js::date_parse))
                        .map(|ts| ts.as_millisecond())
                        .unwrap_or(now);
                    st.doors.mark_door(&slug, &door_c, &friend_c, true, since);
                } else if r.status == 404 || r.status == 410 {
                    st.doors.mark_door(&slug, &door_c, &friend_c, false, 0);
                }
            }
        });
    } else {
        state.doors.mark_door(&slug, &door_id, &friend_uri, false, 0);
    }
    true
}

pub fn door_handle_update(conn: &Connection, doors: &DoorState, act: &Value, signer: &str) -> bool {
    let Some(o) = act.get("object").and_then(Value::as_object) else {
        return false;
    };
    if o.get("type").and_then(Value::as_str) != Some("shaer:Door") {
        return false;
    }
    let Some(door_id) = o.get("id").and_then(Value::as_str) else {
        return false;
    };
    if let Some(attr) = o.get("attributedTo").and_then(Value::as_str)
        && attr != signer
    {
        return true;
    }
    let is_open = o.get("shaer:open") != Some(&Value::Bool(false));
    let now = jiff::Timestamp::now().as_millisecond();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT slug, status FROM ap_door_follows WHERE door_id = ? AND friend_uri = ? AND status IN ('pending', 'accepted')",
    ) && let Ok(rows) = stmt.query_map(params![door_id, signer], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        for (slug, status) in rows.flatten() {
            if status == "pending" {
                let _ = conn.execute(
                    "UPDATE ap_door_follows SET status = 'accepted' WHERE slug = ? AND friend_uri = ?",
                    params![slug, signer],
                );
            }
            doors.mark_door(&slug, door_id, signer, is_open, now);
        }
    }
    true
}

// ── Relaties, hulp en poortverzoeken ─────────────────────────────────────────

pub fn get_relation(conn: &Connection, slug: &str, role: &str, other_uri: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM ap_guardianships WHERE slug = ? AND role = ? AND other_uri = ?",
        params![slug, role, other_uri],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

pub fn list_wards(conn: &Connection, slug: &str) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT other_uri FROM ap_guardianships WHERE slug = ? AND role = 'guardian' AND status = 'accepted' ORDER BY created_at DESC",
    ) else {
        return vec![];
    };
    stmt.query_map([slug], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

pub fn help_parse_marker(o: &Value) -> Option<(&'static str, String)> {
    if let Some(h) = o.get("shaer:helpHandled").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(("handled", h.to_owned()));
    }
    if let Some(p) = o.get("shaer:helpPickup").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(("pickup", p.to_owned()));
    }
    None
}

pub fn help_record(conn: &Connection, note_uri: &str, guardian_uri: &str, kind: &str, handle: Option<&str>) {
    if note_uri.is_empty() || guardian_uri.is_empty() {
        return;
    }
    let k = if kind == "handled" { "handled" } else { "pickup" };
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_help_state (note_uri, guardian_uri, kind, guardian_handle) VALUES (?,?,?,?)",
        params![note_uri, guardian_uri, k, handle],
    );
}

pub fn gatereq_parse(o: &Value) -> Option<String> {
    o.get("shaer:gateRequest")
        .or_else(|| o.get("gateRequest"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn gatereq_record(conn: &Connection, slug: &str, ward_uri: &str, feature: &str, note_uri: Option<&str>) {
    if slug.is_empty() || ward_uri.is_empty() || feature.is_empty() {
        return;
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_gate_requests (slug, ward_uri, feature, note_uri) VALUES (?,?,?,?)",
        params![slug, ward_uri, feature, note_uri],
    );
}

// ── Beschikbaarheid (§3.6) ────────────────────────────────────────────────────

pub fn availability_effective(conn: &Connection, ward_slug: &str, guardian_uri: &str, now_ms: i64) -> String {
    let row: Option<(String, Option<i64>)> = conn
        .query_row(
            "SELECT state, away_until FROM ap_guardian_attention WHERE ward_slug = ? AND guardian_uri = ?",
            params![ward_slug, guardian_uri],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    match row {
        Some((st, until)) if st == "away" => {
            if until.is_some_and(|u| now_ms < u) {
                "away".into()
            } else {
                "active".into()
            }
        }
        Some((st, _)) => st,
        None => "active".into(),
    }
}

pub fn availability_statuses_for(
    conn: &Connection,
    ward_slug: &str,
    guardian_uris: &[String],
    now_ms: i64,
) -> std::collections::HashMap<String, (String, Option<i64>)> {
    let mut out = std::collections::HashMap::new();
    for g in guardian_uris {
        availability_observe(conn, ward_slug, g, now_ms);
        let eff = availability_effective(conn, ward_slug, g, now_ms);
        let away_until = conn
            .query_row(
                "SELECT state, away_until FROM ap_guardian_attention WHERE ward_slug = ? AND guardian_uri = ?",
                params![ward_slug, g],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|(s, u)| (s == "away").then_some(u).flatten())
            .filter(|&u| now_ms < u);
        out.insert(g.clone(), (eff, away_until));
    }
    out
}

pub fn declare_away(conn: &Connection, ward_slug: &str, guardian_uri: &str, until_ms: i64) {
    let _ = conn.execute(
        "DELETE FROM ap_attention_requests WHERE ward_slug = ? AND guardian_uri = ?",
        params![ward_slug, guardian_uri],
    );
    let _ = conn.execute(
        "INSERT INTO ap_guardian_attention (ward_slug, guardian_uri, state, away_until)
         VALUES (?,?, 'away', ?)
         ON CONFLICT(ward_slug, guardian_uri) DO UPDATE SET state = 'away', away_until = excluded.away_until",
        params![ward_slug, guardian_uri, until_ms],
    );
}

pub fn record_attention_request(conn: &Connection, ward_slug: &str, guardian_uri: &str, request_id: &str, now_ms: i64) {
    if availability_effective(conn, ward_slug, guardian_uri, now_ms) == "away" {
        return;
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_attention_requests (ward_slug, guardian_uri, request_id, asked_at) VALUES (?,?,?,?)",
        params![ward_slug, guardian_uri, request_id, now_ms],
    );
}

pub fn availability_observe(conn: &Connection, ward_slug: &str, guardian_uri: &str, now_ms: i64) -> bool {
    if availability_effective(conn, ward_slug, guardian_uri, now_ms) != "active" {
        return false;
    }
    let misses: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM ap_attention_requests WHERE ward_slug = ? AND guardian_uri = ? AND asked_at <= ?",
            params![ward_slug, guardian_uri, now_ms - POLICY_REQUEST_TTL_MS],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if (misses as usize) < POLICY_MISSES_FOR_DORMANT {
        return false;
    }
    let _ = conn.execute(
        "INSERT INTO ap_guardian_attention (ward_slug, guardian_uri, state, away_until)
         VALUES (?,?, 'dormant', NULL)
         ON CONFLICT(ward_slug, guardian_uri) DO UPDATE SET state = 'dormant', away_until = NULL",
        params![ward_slug, guardian_uri],
    );
    true
}

pub fn available_set(conn: &Connection, ward_slug: &str, guardian_uris: &[String], now_ms: i64) -> Vec<String> {
    guardian_uris
        .iter()
        .filter(|g| {
            availability_observe(conn, ward_slug, g, now_ms);
            availability_effective(conn, ward_slug, g, now_ms) == "active"
        })
        .cloned()
        .collect()
}

fn lapse_threshold(set_size: usize) -> usize {
    set_size / 2 + 1
}

fn lapse_outcome(row: &JsRow, now_ms: i64) -> &'static str {
    if row.truthy("cancelled") {
        return "cancelled";
    }
    let opened = js::sql_to_number(row.value("opened_at")) as i64;
    let window = js::sql_to_number(row.value("window_ms")) as i64;
    if now_ms - opened < window {
        return "open";
    }
    let accepts = serde_json::from_str::<Vec<Value>>(&row.str("accepts_json").unwrap_or_default())
        .map_or(0, |v| v.len());
    let set_len = serde_json::from_str::<Vec<Value>>(&row.str("set_json").unwrap_or_default())
        .map_or(0, |v| v.len());
    if accepts >= lapse_threshold(set_len) { "completed" } else { "failed" }
}

/// `availability.oneAnswer(guardianUri, now)`.
pub fn one_answer(conn: &Connection, guardian_uri: &str, now_ms: i64) {
    if guardian_uri.is_empty() {
        return;
    }
    let _ = conn.execute(
        "UPDATE ap_guardian_attention SET state = 'active', away_until = NULL WHERE guardian_uri = ?",
        [guardian_uri],
    );
    let _ = conn.execute("DELETE FROM ap_attention_requests WHERE guardian_uri = ?", [guardian_uri]);
    if let Ok(mut stmt) = conn.prepare("SELECT * FROM ap_lapses WHERE target_uri = ? AND cancelled = 0 AND applied = 0")
        && let Ok(rows) = stmt.query_map([guardian_uri], JsRow::from_row)
    {
        for r in rows.flatten() {
            if lapse_outcome(&r, now_ms) == "open" {
                let _ = conn.execute("UPDATE ap_lapses SET cancelled = 1 WHERE id = ?", [r.value("id")]);
            }
        }
    }
}

fn parse_lapse(o: &Value) -> Option<(String, String)> {
    let m = o.as_object()?;
    let ty = first_type(o)?;
    if ty != "shaer:Lapse" && ty != "Lapse" {
        return None;
    }
    let ward = m.get("shaer:ward").or_else(|| m.get("ward")).and_then(Value::as_str)?;
    let target = id_of(m.get("object"))?;
    Some((ward.to_owned(), target.to_owned()))
}

fn get_lapse(conn: &Connection, id: &str) -> Option<JsRow> {
    conn.query_row("SELECT * FROM ap_lapses WHERE id = ?", [id], JsRow::from_row).optional().ok().flatten()
}

fn open_lapse(conn: &Connection, id: &str, ward_slug: &str, ward_uri: &str, target: &str, opened_by: &str, now_ms: i64) -> Result<(), &'static str> {
    let guardians = list_guardian_uris(conn, ward_slug).unwrap_or_default();
    if !guardians.iter().any(|g| g == target) {
        return Err("not_a_guardian");
    }
    if guardians.len() <= 1 {
        return Err("would_emancipate");
    }
    availability_observe(conn, ward_slug, target, now_ms);
    if availability_effective(conn, ward_slug, target, now_ms) != "dormant" {
        return Err("not_dormant");
    }
    let avail = available_set(conn, ward_slug, &guardians, now_ms);
    let set: Vec<String> = avail.into_iter().filter(|g| g != target).collect();
    if !set.iter().any(|g| g == opened_by) {
        return Err("not_in_available_set");
    }
    let _ = conn.execute(
        "INSERT INTO ap_lapses (id, ward_slug, ward_uri, target_uri, opened_by, set_json, accepts_json, opened_at, window_ms)
         VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            id,
            ward_slug,
            ward_uri,
            target,
            opened_by,
            js::stringify(&json!(set)),
            js::stringify(&json!([opened_by])),
            now_ms,
            LAPSE_WINDOW_MS
        ],
    );
    Ok(())
}

fn lapse_vote(conn: &Connection, id: &str, actor: &str, accept: bool, now_ms: i64) -> bool {
    let Some(row) = get_lapse(conn, id) else { return false };
    if lapse_outcome(&row, now_ms) != "open" {
        return true;
    }
    let set: Vec<String> = serde_json::from_str(&row.str("set_json").unwrap_or_default()).unwrap_or_default();
    if !set.iter().any(|s| s == actor) {
        return true;
    }
    let mut accepts: Vec<String> = serde_json::from_str(&row.str("accepts_json").unwrap_or_default()).unwrap_or_default();
    let mut rejects: Vec<String> = serde_json::from_str(&row.str("rejects_json").unwrap_or_default()).unwrap_or_default();
    if accept {
        rejects.retain(|x| x != actor);
        if !accepts.iter().any(|x| x == actor) {
            accepts.push(actor.to_owned());
        }
    } else {
        accepts.retain(|x| x != actor);
        if !rejects.iter().any(|x| x == actor) {
            rejects.push(actor.to_owned());
        }
    }
    let _ = conn.execute(
        "UPDATE ap_lapses SET accepts_json = ?, rejects_json = ? WHERE id = ?",
        params![js::stringify(&json!(accepts)), js::stringify(&json!(rejects)), id],
    );
    true
}

// ── Volgpoort (§5.3) ──────────────────────────────────────────────────────────

pub fn follow_threshold(set_size: usize) -> usize {
    set_size.div_ceil(2).max(1)
}

#[allow(clippy::too_many_arguments)]
pub fn follows_record_pending(
    conn: &Connection,
    id: &str,
    ward_slug: &str,
    follower: &str,
    inbox: &str,
    shared_inbox: Option<&str>,
    name: &str,
    handle: &str,
    icon: Option<&str>,
    activity: &Value,
    quorum: &str,
) {
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_pending_follows
         (id, ward_slug, follower_uri, follower_inbox, follower_shared_inbox, follower_name, follower_handle, follower_icon, activity_json, quorum, created_at)
         VALUES (?,?,?,?,?,?,?,?,?,?, CURRENT_TIMESTAMP)",
        params![id, ward_slug, follower, inbox, shared_inbox, name, handle, icon, js::stringify(activity), quorum],
    );
}

pub fn follows_get_pending(conn: &Connection, id: &str) -> Option<JsRow> {
    conn.query_row("SELECT * FROM ap_pending_follows WHERE id = ?", [id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()
}

pub fn follows_decide(conn: &Connection, id: &str, guardian_uri: &str, decision: &str, guardians: &[String]) -> (&'static str, Option<JsRow>) {
    let Some(follow) = follows_get_pending(conn, id) else {
        return ("gone", None);
    };
    let res = decide_follow_quorum(conn, &follow, "ap_pending_follows", "ap_pending_follow_approvals", id, guardian_uri, decision, guardians);
    (res, Some(follow))
}

fn decide_follow_quorum(
    conn: &Connection,
    row: &JsRow,
    table: &str,
    approvals_table: &str,
    id: &str,
    guardian_uri: &str,
    decision: &str,
    guardians: &[String],
) -> &'static str {
    if row.str("status").as_deref() != Some("pending") {
        return "gone";
    }
    let dec = if decision == "reject" { "reject" } else { "approve" };
    let ins_sql = format!("INSERT OR IGNORE INTO {approvals_table} (follow_id, guardian_uri, decision, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)");
    let _ = conn.execute(&ins_sql, params![id, guardian_uri, dec]);
    let mut rejected = false;
    let mut approvers = HashSet::new();
    let sel_sql = format!("SELECT guardian_uri, decision FROM {approvals_table} WHERE follow_id = ?");
    if let Ok(mut stmt) = conn.prepare(&sel_sql)
        && let Ok(rows) = stmt.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        for (gu, d) in rows.flatten() {
            if d == "reject" {
                rejected = true;
            } else {
                approvers.insert(gu);
            }
        }
    }
    if rejected {
        let _ = conn.execute(&format!("UPDATE {table} SET status = 'denied' WHERE id = ?"), [id]);
        return "rejected";
    }
    let valid_g: HashSet<&str> = guardians.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let count = approvers.iter().filter(|a| valid_g.contains(a.as_str())).count();
    if count >= follow_threshold(valid_g.len()) {
        let _ = conn.execute(&format!("UPDATE {table} SET status = 'accepted' WHERE id = ?"), [id]);
        return "approved";
    }
    "waiting"
}

pub fn list_follows_for_ward(conn: &Connection, ward_slug: &str) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([ward_slug], JsRow::from_row).map(|rs| rs.flatten().collect()).unwrap_or_default()
}

pub fn list_outgoing_for_ward(conn: &Connection, ward_slug: &str) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_pending_outgoing_follows WHERE ward_slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([ward_slug], JsRow::from_row).map(|rs| rs.flatten().collect()).unwrap_or_default()
}

pub fn outgoing_get_pending(conn: &Connection, id: &str) -> Option<JsRow> {
    conn.query_row("SELECT * FROM ap_pending_outgoing_follows WHERE id = ?", [id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()
}

pub fn outgoing_decide(conn: &Connection, id: &str, guardian_uri: &str, decision: &str, guardians: &[String]) -> (&'static str, Option<JsRow>) {
    let Some(follow) = outgoing_get_pending(conn, id) else {
        return ("gone", None);
    };
    let res = decide_follow_quorum(conn, &follow, "ap_pending_outgoing_follows", "ap_outgoing_follow_approvals", id, guardian_uri, decision, guardians);
    (res, Some(follow))
}

pub fn list_follow_reviews(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_follow_reviews WHERE guardian_slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([slug], JsRow::from_row).map(|rs| rs.flatten().collect()).unwrap_or_default()
}

pub fn get_follow_review(conn: &Connection, slug: &str, id: &str) -> Option<JsRow> {
    conn.query_row("SELECT * FROM ap_follow_reviews WHERE guardian_slug = ? AND id = ?", params![slug, id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()
}

pub fn remove_follow_review(conn: &Connection, slug: &str, id: &str) {
    let _ = conn.execute("DELETE FROM ap_follow_reviews WHERE guardian_slug = ? AND id = ?", params![slug, id]);
}

pub fn follows_remove(conn: &Connection, id: &str) {
    let _ = conn.execute("DELETE FROM ap_pending_follows WHERE id = ?", [id]);
}

pub fn withdraw_pending_follow(conn: &Connection, id: &str, slug: &str, follower: &str) -> bool {
    let changed = conn
        .execute(
            "DELETE FROM ap_pending_follows WHERE id = ? AND ward_slug = ? AND follower_uri = ? AND status = 'pending'",
            params![id, slug, follower],
        )
        .unwrap_or(0);
    if changed == 0 {
        return false;
    }
    let _ = conn.execute("DELETE FROM ap_pending_follow_approvals WHERE follow_id = ?", [id]);
    true
}

#[allow(clippy::too_many_arguments)]
pub fn record_follow_review(
    conn: &Connection,
    guardian_slug: &str,
    id: &str,
    ward_uri: &str,
    ward_inbox: Option<&str>,
    follower: &str,
    follower_handle: &str,
    follower_icon: Option<&str>,
    follow_json: &str,
    direction: &str,
    target: Option<&str>,
    target_handle: Option<&str>,
) {
    let dir = if direction == "outgoing" { "outgoing" } else { "incoming" };
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_follow_reviews
         (id, guardian_slug, ward_uri, ward_inbox, follower_uri, follower_handle, follower_icon, follow_json, direction, target_uri, target_handle, created_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?, CURRENT_TIMESTAMP)",
        params![id, guardian_slug, ward_uri, ward_inbox, follower, follower_handle, follower_icon, follow_json, dir, target, target_handle],
    );
}

// ── Gated settings (§5.6) ─────────────────────────────────────────────────────

pub fn feature_column(feature: &str) -> Option<&'static str> {
    match feature {
        "shaer:externalEmbeds" => Some("external_embeds"),
        "shaer:externalPlayback" => Some("external_playback"),
        "shaer:externalThreads" => Some("external_threads"),
        "shaer:images" => Some("gate_images"),
        "shaer:messages" => Some("gate_messages"),
        "shaer:compose" => Some("gate_compose"),
        "shaer:replies" => Some("gate_replies"),
        "shaer:music" => Some("gate_music"),
        "shaer:video" => Some("gate_video"),
        "shaer:quoteCards" => Some("gate_quote_cards"),
        "shaer:customEmoji" => Some("gate_custom_emoji"),
        "shaer:accountMove" => Some("gate_account_move"),
        "shaer:accountDelete" => Some("gate_account_delete"),
        "shaer:following" => Some("gate_following"),
        _ => None,
    }
}

pub fn parse_gated_setting(o: &Value) -> Option<(String, String, bool)> {
    let m = o.as_object()?;
    let ty = first_type(o)?;
    if ty != "shaer:GatedSetting" && ty != "GatedSetting" {
        return None;
    }
    let ward = m.get("shaer:ward").or_else(|| m.get("ward")).and_then(Value::as_str)?;
    let feature = m.get("shaer:feature").or_else(|| m.get("feature")).and_then(Value::as_str)?;
    let val = m.get("shaer:value").or_else(|| m.get("value"));
    let bool_val = match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => s == "true",
        _ => false,
    };
    Some((ward.to_owned(), feature.to_owned(), bool_val))
}

pub fn gated_threshold(set_size: usize) -> usize {
    set_size / 2 + 1
}

pub fn is_decisive(votes: usize, need: usize) -> bool {
    (need as isize - votes as isize) <= 1
}

fn tally_gated(votes: &[(String, bool)], guardian_set: &[String], age_ms: i64) -> (&'static str, Option<bool>) {
    let set: HashSet<&str> = guardian_set.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if set.is_empty() {
        return ("expired", None);
    }
    let need = gated_threshold(set.len());
    let mut seen: HashMap<&str, bool> = HashMap::new();
    for (g, v) in votes {
        if set.contains(g.as_str()) {
            seen.insert(g.as_str(), *v);
        }
    }
    let yes = seen.values().filter(|&&v| v).count();
    let no = seen.len() - yes;
    if yes >= need {
        return ("settled", Some(true));
    }
    if no >= need {
        return ("settled", Some(false));
    }
    let undecided = set.len() - seen.len();
    if yes + undecided < need && no + undecided < need {
        return ("expired", None);
    }
    if age_ms >= GATED_WINDOW_MS {
        return ("expired", None);
    }
    ("open", None)
}

fn record_gated_vote(conn: &Connection, slug: &str, feature: &str, guardian_uri: &str, value: bool) -> (&'static str, Option<bool>) {
    let Some(column) = feature_column(feature) else {
        return ("expired", None);
    };
    let all = list_guardian_uris(conn, slug).unwrap_or_default();
    if !all.iter().any(|g| g == guardian_uri) {
        return ("expired", None);
    }
    let now_ms = jiff::Timestamp::now().as_millisecond();
    one_answer(conn, guardian_uri, now_ms);
    let guardians = available_set(conn, slug, &all, now_ms);

    let existing: Option<String> = conn
        .query_row(
            "SELECT MIN(opened_at) FROM ap_gated_votes WHERE slug = ? AND feature = ?",
            params![slug, feature],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let mut opened_at = existing
        .as_deref()
        .and_then(js::date_parse)
        .map(|ts| ts.as_millisecond())
        .unwrap_or(now_ms);
    if now_ms - opened_at >= GATED_WINDOW_MS {
        let _ = conn.execute("DELETE FROM ap_gated_votes WHERE slug = ? AND feature = ?", params![slug, feature]);
        opened_at = now_ms;
    }
    let opened_iso = js::iso(jiff::Timestamp::from_millisecond(opened_at).expect("tijd")).unwrap_or_default();
    let _ = conn.execute(
        "INSERT INTO ap_gated_votes (slug, feature, guardian_uri, value, opened_at)
         VALUES (?,?,?,?,?)
         ON CONFLICT(slug, feature, guardian_uri) DO UPDATE SET value = excluded.value",
        params![slug, feature, guardian_uri, if value { 1 } else { 0 }, opened_iso],
    );
    let mut votes = Vec::new();
    if let Ok(mut stmt) = conn.prepare("SELECT guardian_uri, value FROM ap_gated_votes WHERE slug = ? AND feature = ?")
        && let Ok(rows) = stmt.query_map(params![slug, feature], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)))
    {
        votes = rows.flatten().collect();
    }
    let (state_s, val_s) = tally_gated(&votes, &guardians, now_ms - opened_at);
    if state_s == "settled"
        && let Some(v) = val_s
    {
        let _ = conn.execute(&format!("UPDATE sites SET {column} = ? WHERE slug = ?"), params![if v { 1 } else { 0 }, slug]);
        let _ = conn.execute("DELETE FROM ap_gated_votes WHERE slug = ? AND feature = ?", params![slug, feature]);
    } else if state_s == "expired" {
        let _ = conn.execute("DELETE FROM ap_gated_votes WHERE slug = ? AND feature = ?", params![slug, feature]);
    }
    (state_s, val_s)
}

pub fn gated_progress(conn: &Connection, slug: &str, feature: &str) -> (usize, usize, usize) {
    let votes: i64 = conn
        .query_row("SELECT COUNT(*) FROM ap_gated_votes WHERE slug = ? AND feature = ?", params![slug, feature], |r| r.get(0))
        .unwrap_or(0);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let all = list_guardian_uris(conn, slug).unwrap_or_default();
    let guardians = available_set(conn, slug, &all, now_ms);
    (votes as usize, gated_threshold(guardians.len()), guardians.len())
}

pub fn ward_gate_allowed(setting: Option<i64>, is_ward: bool) -> bool {
    match setting {
        Some(0) => false,
        Some(1) => true,
        _ => !is_ward,
    }
}

pub fn build_gated_offer(offer_id: &str, actor: &str, ward: &str, feature: &str, value: bool) -> Value {
    json!({
        "id": offer_id,
        "type": "Offer",
        "actor": actor,
        "to": [ward],
        "object": {
            "type": "shaer:GatedSetting",
            "shaer:ward": ward,
            "shaer:feature": feature,
            "shaer:value": value,
        }
    })
}

pub fn gated_record_sent(conn: &Connection, offer_id: &str, guardian_slug: &str, ward_uri: &str, feature: &str, value: bool) {
    let _ = conn.execute(
        "INSERT OR REPLACE INTO ap_gated_sent (offer_id, guardian_slug, ward_uri, feature, value) VALUES (?,?,?,?,?)",
        params![offer_id, guardian_slug, ward_uri, feature, if value { 1 } else { 0 }],
    );
}

pub fn outgoing_is_mutual(conn: &Connection, ward_slug: &str, target_uri: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ? AND gate_approved = 1",
        params![ward_slug, target_uri],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

pub fn outgoing_find_for(conn: &Connection, ward_slug: &str, target_uri: &str) -> Option<JsRow> {
    conn.query_row(
        "SELECT * FROM ap_pending_outgoing_follows WHERE ward_slug = ? AND target_uri = ?",
        params![ward_slug, target_uri],
        JsRow::from_row,
    )
    .optional()
    .ok()
    .flatten()
}

#[allow(clippy::too_many_arguments)]
pub fn outgoing_record_pending(
    conn: &Connection,
    ward_slug: &str,
    id: &str,
    target_uri: &str,
    inbox: Option<&str>,
    name: &str,
    handle: &str,
    icon: Option<&str>,
) {
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_pending_outgoing_follows
         (id, ward_slug, target_uri, target_inbox, target_name, target_handle, target_icon, quorum, created_at)
         VALUES (?,?,?,?,?,?,?,'any', CURRENT_TIMESTAMP)",
        params![id, ward_slug, target_uri, inbox, name, handle, icon],
    );
}

// ── Handshake-status (`offers.js` + `handshake.js`) ──────────────────────────

pub fn parse_relationship(rel: &Value) -> Option<(String, String)> {
    let m = rel.as_object()?;
    if first_type(rel)? != "Relationship" {
        return None;
    }
    let r = m.get("relationship").and_then(Value::as_str).unwrap_or("");
    if !is_guardian_relationship(r) {
        return None;
    }
    let ward = id_of(m.get("subject"))?;
    let candidate = id_of(m.get("object"))?;
    Some((ward.to_owned(), candidate.to_owned()))
}

pub fn parse_undo_relationship(act: &Value) -> Option<(String, String)> {
    if first_type(act)? != "Undo" {
        return None;
    }
    parse_relationship(act.get("object")?)
}

pub async fn existing_guardians_of(state: &FederationState, base: &str, ward_uri: &str) -> Vec<String> {
    let wu = ward_uri.to_owned();
    let base_s = base.to_owned();
    let local: Option<Vec<String>> = state
        .db
        .run(move |conn| {
            let Some(slug) = local_slug_of(conn, &base_s, &wu) else {
                return Ok(None);
            };
            Ok(Some(list_guardian_uris(conn, &slug).unwrap_or_default()))
        })
        .await
        .ok()
        .flatten();
    if let Some(list) = local {
        return list;
    }
    let Some(doc) = fetch_actor(state, base, ward_uri, &[], "guardians").await else {
        return vec![];
    };
    doc.get("shaer:guardians")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

pub async fn is_guardian_of_ward(state: &FederationState, base: &str, actor_uri: &str, ward_uri: &str) -> bool {
    if actor_uri.is_empty() || ward_uri.is_empty() {
        return false;
    }
    let now_ms = jiff::Timestamp::now().as_millisecond();
    if let Some(cached) = state.doors.cached_guardians(ward_uri, now_ms) {
        return cached.iter().any(|g| g == actor_uri);
    }
    let list = existing_guardians_of(state, base, ward_uri).await;
    if !list.is_empty() {
        state.doors.cache_guardians(ward_uri, now_ms, list.clone());
    }
    list.iter().any(|g| g == actor_uri)
}

pub async fn deliver_to_actor(state: &FederationState, base: &str, slug: &str, actor_uri: &str, activity: Value) -> bool {
    let me = actor_id(base, slug);
    if actor_uri == me {
        return false;
    }
    let Some(actor_doc) = fetch_actor(state, base, actor_uri, &[slug.to_owned()], "guardianship").await else {
        return false;
    };
    let inbox = actor_doc
        .get("inbox")
        .and_then(Value::as_str)
        .or_else(|| actor_doc.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str))
        .map(str::to_owned);
    let Some(inbox) = inbox else { return false };
    let slug_s = slug.to_owned();
    let priv_pem: Option<String> = state
        .db
        .run(move |conn| Ok(get_or_create_keys(conn, &slug_s).ok().map(|(_, p)| p)))
        .await
        .ok()
        .flatten();
    let Some(priv_pem) = priv_pem else { return false };
    let mut payload = activity;
    if let Some(m) = payload.as_object_mut()
        && !m.contains_key("@context")
    {
        m.insert("@context".into(), super::CONTEXT.clone());
    }
    let _ = deliver_now_or_queue(state, slug, &inbox, &payload, &format!("{me}#main-key"), &priv_pem).await;
    true
}

fn offers_parties(row: &JsRow) -> Vec<String> {
    let mut out = vec![
        row.str("ward_uri").unwrap_or_default(),
        row.str("candidate_uri").unwrap_or_default(),
    ];
    let existing: Vec<String> = serde_json::from_str(&row.str("existing_guardians").unwrap_or_default()).unwrap_or_default();
    out.extend(existing);
    out
}

fn offers_ready(conn: &Connection, o: &JsRow) -> bool {
    if o.str("status").as_deref() != Some("pending") {
        return false;
    }
    let slug = o.str("slug").unwrap_or_default();
    let oid = o.str("offer_id").unwrap_or_default();
    let mut acc = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT party_uri FROM ap_guardian_offer_accepts WHERE slug = ? AND offer_id = ?")
        && let Ok(rows) = stmt.query_map(params![slug, oid], |r| r.get::<_, String>(0))
    {
        for p in rows.flatten() {
            acc.insert(p);
        }
    }
    let ward = o.str("ward_uri").unwrap_or_default();
    let cand = o.str("candidate_uri").unwrap_or_default();
    let existing: Vec<String> = serde_json::from_str(&o.str("existing_guardians").unwrap_or_default()).unwrap_or_default();
    let existing_ok = existing.is_empty() || existing.iter().any(|g| acc.contains(g));
    acc.contains(&ward) && acc.contains(&cand) && existing_ok
}

fn offers_accept(conn: &Connection, slug: &str, offer_id: &str, party: &str) {
    let Ok(o) = conn.query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![slug, offer_id], JsRow::from_row) else {
        return;
    };
    if o.str("status").as_deref() != Some("pending") || !offers_parties(&o).iter().any(|p| p == party) {
        return;
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_guardian_offer_accepts (offer_id, slug, party_uri, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)",
        params![offer_id, slug, party],
    );
}

async fn candidate_fitness(state: &FederationState, base: &str, candidate_uri: &str) -> &'static str {
    let cu = candidate_uri.to_owned();
    let base_s = base.to_owned();
    let local: Option<bool> = state
        .db
        .run(move |conn| {
            let Some(slug) = local_slug_of(conn, &base_s, &cu) else {
                return Ok(None);
            };
            Ok(Some(!list_guardian_uris(conn, &slug).unwrap_or_default().is_empty()))
        })
        .await
        .ok()
        .flatten();
    if let Some(has_g) = local {
        return if has_g { "malformed" } else { "ok" };
    }
    let Some(doc) = fetch_actor(state, base, candidate_uri, &[], "candidate_fitness").await else {
        return "unverified";
    };
    if carries_guardians(&doc) { "malformed" } else { "ok" }
}

fn drop_guardian_from_ward(conn: &Connection, ward_slug: &str, guardian_uri: &str) {
    let set = list_guardian_uris(conn, ward_slug).unwrap_or_default();
    if !set.iter().any(|g| g == guardian_uri) || set.len() <= 1 {
        return;
    }
    let _ = conn.execute(
        "DELETE FROM ap_guardianships WHERE slug = ? AND role = 'ward' AND other_uri = ?",
        params![ward_slug, guardian_uri],
    );
}

/// `Guardianship.handleGuardianshipInbox(site, act)` uit `handshake.js`.
pub async fn handle_guardianship_inbox(state: &FederationState, base: &str, slug: &str, act: &Value) -> bool {
    let Some(ty) = first_type(act) else { return false };
    if !matches!(ty, "Offer" | "Accept" | "Reject" | "Undo") {
        return false;
    }
    let me = actor_id(base, slug);
    let actor = id_of(act.get("actor")).unwrap_or("").to_owned();

    if ty == "Undo" {
        let Some((ward, guardian)) = parse_undo_relationship(act) else { return false };
        let slug_s = slug.to_owned();
        let me_s = me.clone();
        return state
            .db
            .run(move |conn| {
                if ward == me_s {
                    if actor != guardian {
                        return Ok(false);
                    }
                    drop_guardian_from_ward(conn, &slug_s, &guardian);
                    return Ok(true);
                }
                Ok(get_relation(conn, &slug_s, "guardian", &ward))
            })
            .await
            .unwrap_or(false);
    }

    if ty == "Offer" {
        if let Some((ward, feature, value)) = act.get("object").and_then(parse_gated_setting) {
            let Some(offer_id) = id_of(act.get("id")).map(str::to_owned) else { return false };
            if ward == me {
                let obj_clone = act["object"].clone();
                let slug_s = slug.to_owned();
                let actor_s = actor.clone();
                let offer_s = offer_id.clone();
                let feat_s = feature.clone();
                let (state_s, val_s, others, need, votes, proposer_out) = state
                    .db
                    .run(move |conn| {
                        let _ = conn.execute(
                            "INSERT OR REPLACE INTO ap_gated_offers (offer_id, slug, feature, value, proposer) VALUES (?,?,?,?,?)",
                            params![offer_s, slug_s, feat_s, if value { 1 } else { 0 }, actor_s],
                        );
                        let (st, v) = record_gated_vote(conn, &slug_s, &feat_s, &actor_s, value);
                        let others: Vec<String> = list_guardian_uris(conn, &slug_s)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|g| g != &actor_s)
                            .collect();
                        let (votes, need, _) = gated_progress(conn, &slug_s, &feat_s);
                        if st != "open" {
                            let _ = conn.execute("DELETE FROM ap_gated_reviews WHERE id = ?", [&offer_s]);
                        }
                        let _ = conn.execute(
                            "INSERT INTO ap_guardian_events (slug, kind, payload, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)",
                            params![
                                slug_s,
                                "gated_setting",
                                js::stringify(&json!({ "kind": "gated_setting", "feature": feat_s, "value": value, "state": st }))
                            ],
                        );
                        let proposer: Option<String> = conn
                            .query_row("SELECT proposer FROM ap_gated_offers WHERE offer_id = ?", [&offer_s], |r| r.get(0))
                            .optional()
                            .ok()
                            .flatten();
                        Ok((st, v, others, need, votes, proposer))
                    })
                    .await
                    .unwrap_or(("expired", None, vec![], 1, 0, None));

                if state_s == "open" {
                    let dec = is_decisive(votes, need);
                    for g in others {
                        let fwd = json!({
                            "id": offer_id,
                            "type": "Offer",
                            "actor": me,
                            "to": [g],
                            "object": obj_clone,
                            "shaer:proposer": actor,
                            "shaer:decisive": dec,
                        });
                        let st_c = state.clone();
                        let b_c = base.to_owned();
                        let sl_c = slug.to_owned();
                        tokio::spawn(async move {
                            let _ = deliver_to_actor(&st_c, &b_c, &sl_c, &g, fwd).await;
                        });
                    }
                } else if let (Some(prop), Some(final_v)) = (proposer_out, val_s)
                    && prop != me
                {
                    let agreed = final_v == value;
                    let answer = json!({
                        "id": format!("{me}#gatedanswer-{}", jiff::Timestamp::now().as_millisecond()),
                        "type": if agreed { "Accept" } else { "Reject" },
                        "actor": me,
                        "to": [&prop],
                        "object": offer_id,
                    });
                    let st_c = state.clone();
                    let b_c = base.to_owned();
                    let sl_c = slug.to_owned();
                    tokio::spawn(async move {
                        let _ = deliver_to_actor(&st_c, &b_c, &sl_c, &prop, answer).await;
                    });
                }
                return true;
            }
            let slug_s = slug.to_owned();
            let ward_s = ward.clone();
            let is_my_ward = state
                .db
                .run(move |conn| Ok(get_relation(conn, &slug_s, "guardian", &ward_s)))
                .await
                .unwrap_or(false);
            if is_my_ward {
                let ward_doc = fetch_actor(state, base, &ward, &[slug.to_owned()], "gated_review").await;
                let ward_inbox = ward_doc.as_ref().and_then(|d| d.get("inbox")).and_then(Value::as_str).map(str::to_owned);
                let proposer = act
                    .get("shaer:proposer")
                    .and_then(Value::as_str)
                    .unwrap_or(&actor)
                    .to_owned();
                let decisive = act.get("shaer:decisive") != Some(&Value::Bool(false));
                let slug_s = slug.to_owned();
                let _ = state
                    .db
                    .run(move |conn| {
                        conn.execute(
                            "INSERT INTO ap_gated_reviews (id, guardian_slug, ward_uri, ward_inbox, proposer, feature, value, decisive)
                             VALUES (?,?,?,?,?,?,?,?)
                             ON CONFLICT(guardian_slug, id) DO UPDATE SET value = excluded.value, ward_inbox = excluded.ward_inbox, decisive = excluded.decisive",
                            params![
                                offer_id,
                                slug_s,
                                ward,
                                ward_inbox,
                                proposer,
                                feature,
                                if value { 1 } else { 0 },
                                if decisive { 1 } else { 0 }
                            ],
                        )?;
                        Ok(())
                    })
                    .await;
                return true;
            }
            return false;
        }

        if let Some((ward, target)) = act.get("object").and_then(parse_lapse) {
            if ward != me {
                return false;
            }
            let lid = id_of(act.get("id"))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{me}/lapses/{}", jiff::Timestamp::now().as_millisecond()));
            let now_ms = jiff::Timestamp::now().as_millisecond();
            let slug_s = slug.to_owned();
            let me_s = me.clone();
            let target_s = target.clone();
            let actor_s = actor.clone();
            let res = state
                .db
                .run(move |conn| Ok(open_lapse(conn, &lid, &slug_s, &me_s, &target_s, &actor_s, now_ms)))
                .await
                .unwrap_or(Err("err"));
            if res.is_ok() {
                let st_c = state.clone();
                let b_c = base.to_owned();
                let sl_c = slug.to_owned();
                let act_c = act.clone();
                tokio::spawn(async move {
                    let _ = deliver_to_actor(&st_c, &b_c, &sl_c, &target, act_c).await;
                });
            }
            return true;
        }

        let Some((ward, cand)) = act.get("object").and_then(parse_relationship) else {
            return false;
        };
        let recipients: Vec<String> = match act.get("to") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        let existing: Vec<String> = recipients.into_iter().filter(|u| u != &ward).collect();
        if ward != me && !existing.iter().any(|g| g == &me) {
            return false;
        }
        let Some(offer_id) = id_of(act.get("id")).map(str::to_owned) else { return false };
        if candidate_fitness(state, base, &cand).await == "malformed" {
            let reject = json!({
                "id": format!("{me}#answers-{}", jiff::Timestamp::now().as_millisecond()),
                "type": "Reject",
                "actor": me,
                "to": [&cand],
                "object": offer_id,
                "shaer:notATeapot": true,
            });
            let _ = deliver_to_actor(state, base, slug, &cand, reject).await;
            return true;
        }
        let slug_s = slug.to_owned();
        let ward_h = derive_handle(&ward);
        let cand_h = derive_handle(&cand);
        let _ = state
            .db
            .run(move |conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO ap_guardian_offers (offer_id, slug, ward_uri, candidate_uri, existing_guardians, status, ward_handle, candidate_handle, created_at)
                     VALUES (?,?,?,?,?,'pending',?,?,CURRENT_TIMESTAMP)",
                    params![offer_id, slug_s, ward, cand, js::stringify(&json!(existing)), ward_h, cand_h],
                )?;
                offers_accept(conn, &slug_s, &offer_id, &cand);
                Ok(())
            })
            .await;
        return true;
    }

    // Accept / Reject van een aanbod, gate-voorstel of lapse.
    let Some(offer_id) = id_of(act.get("object")).map(str::to_owned) else { return false };
    let is_accept = ty == "Accept";

    enum PendingKind {
        SentMatched(bool),
        Gated(String, bool, Option<String>),
        Lapse,
        Handshake(bool),
        None,
    }

    let slug_s = slug.to_owned();
    let oid_s = offer_id.clone();
    let act_s = actor.clone();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let kind = state
        .db
        .run(move |conn| {
            if let Some(sent_ward) = conn
                .query_row(
                    "SELECT ward_uri FROM ap_gated_sent WHERE offer_id = ? AND guardian_slug = ?",
                    params![oid_s, slug_s],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                if act_s != sent_ward {
                    return Ok(PendingKind::SentMatched(false));
                }
                let out = if is_accept { "accepted" } else { "rejected" };
                conn.execute("UPDATE ap_gated_sent SET status = ? WHERE offer_id = ?", params![out, oid_s])?;
                return Ok(PendingKind::SentMatched(true));
            }
            if let Some((gs_slug, gs_feat, gs_val, gs_prop)) = conn
                .query_row(
                    "SELECT slug, feature, value, proposer FROM ap_gated_offers WHERE offer_id = ?",
                    [&oid_s],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, Option<String>>(3)?)),
                )
                .optional()?
                && gs_slug == slug_s
            {
                let v = if is_accept { gs_val } else { !gs_val };
                let (st, settled_val) = record_gated_vote(conn, &gs_slug, &gs_feat, &act_s, v);
                if st == "settled" {
                    return Ok(PendingKind::Gated(gs_feat, settled_val.unwrap_or(v) == gs_val, gs_prop));
                }
                return Ok(PendingKind::Gated(gs_feat, false, None));
            }
            if lapse_vote(conn, &oid_s, &act_s, is_accept, now_ms) {
                return Ok(PendingKind::Lapse);
            }
            let Some(offer) = conn
                .query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![slug_s, oid_s], JsRow::from_row)
                .optional()?
            else {
                return Ok(PendingKind::None);
            };
            if !offers_parties(&offer).iter().any(|p| p == &act_s) {
                return Ok(PendingKind::None);
            }
            if !is_accept {
                conn.execute(
                    "UPDATE ap_guardian_offers SET status = 'void' WHERE slug = ? AND offer_id = ? AND status = 'pending'",
                    params![slug_s, oid_s],
                )?;
                return Ok(PendingKind::Handshake(false));
            }
            offers_accept(conn, &slug_s, &oid_s, &act_s);
            let ready = conn
                .query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![slug_s, oid_s], JsRow::from_row)
                .optional()?
                .is_some_and(|o| offers_ready(conn, &o));
            Ok(PendingKind::Handshake(ready))
        })
        .await
        .unwrap_or(PendingKind::None);

    match kind {
        PendingKind::SentMatched(b) => b,
        PendingKind::Lapse => true,
        PendingKind::None => false,
        PendingKind::Gated(feat, agreed, Some(prop)) => {
            if prop != me {
                let answer = json!({
                    "id": format!("{me}#gatedanswer-{}", jiff::Timestamp::now().as_millisecond()),
                    "type": if agreed { "Accept" } else { "Reject" },
                    "actor": me,
                    "to": [&prop],
                    "object": offer_id,
                });
                let st_c = state.clone();
                let b_c = base.to_owned();
                let sl_c = slug.to_owned();
                tokio::spawn(async move {
                    let _ = deliver_to_actor(&st_c, &b_c, &sl_c, &prop, answer).await;
                });
            }
            let _ = feat;
            true
        }
        PendingKind::Gated(feat, _, None) => {
            // `herzieDoorslag` voor open gated-setting.
            let slug_s = slug.to_owned();
            let feat_s = feat.clone();
            let act_s = actor.clone();
            let oid_s = offer_id.clone();
            let to_notify: Option<(bool, Option<String>, Vec<String>)> = state
                .db
                .run(move |conn| {
                    let (votes, need, _) = gated_progress(conn, &slug_s, &feat_s);
                    if !is_decisive(votes, need) {
                        return Ok(None);
                    }
                    let row = conn
                        .query_row("SELECT value, proposer FROM ap_gated_offers WHERE offer_id = ?", [&oid_s], |r| {
                            Ok((r.get::<_, i64>(0)? != 0, r.get::<_, Option<String>>(1)?))
                        })
                        .optional()?;
                    let Some((val, prop)) = row else { return Ok(None) };
                    let guards: Vec<String> = list_guardian_uris(conn, &slug_s)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|g| g != &act_s && prop.as_deref() != Some(g.as_str()))
                        .collect();
                    Ok(Some((val, prop, guards)))
                })
                .await
                .ok()
                .flatten();
            if let Some((val, prop, guards)) = to_notify {
                for g in guards {
                    let msg = json!({
                        "id": offer_id,
                        "type": "Offer",
                        "actor": me,
                        "to": [&g],
                        "object": { "type": "shaer:GatedSetting", "shaer:ward": me, "shaer:feature": feat, "shaer:value": val },
                        "shaer:proposer": prop,
                        "shaer:decisive": true,
                    });
                    let st_c = state.clone();
                    let b_c = base.to_owned();
                    let sl_c = slug.to_owned();
                    tokio::spawn(async move {
                        let _ = deliver_to_actor(&st_c, &b_c, &sl_c, &g, msg).await;
                    });
                }
            }
            true
        }
        PendingKind::Handshake(false) => true,
        PendingKind::Handshake(true) => {
            let slug_s = slug.to_owned();
            let oid_s = offer_id.clone();
            let cand_opt: Option<(String, String, Option<String>, Option<String>)> = state
                .db
                .run(move |conn| {
                    Ok(conn
                        .query_row(
                            "SELECT ward_uri, candidate_uri, ward_handle, candidate_handle FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?",
                            params![slug_s, oid_s],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )
                        .optional()?)
                })
                .await
                .ok()
                .flatten();
            let Some((ward_uri, cand_uri, ward_h, cand_h)) = cand_opt else { return true };
            match candidate_fitness(state, base, &cand_uri).await {
                "malformed" => {
                    let slug_s = slug.to_owned();
                    let oid_s = offer_id.clone();
                    let _ = state
                        .db
                        .run(move |conn| {
                            conn.execute("UPDATE ap_guardian_offers SET status = 'void' WHERE slug = ? AND offer_id = ?", params![slug_s, oid_s])?;
                            Ok(())
                        })
                        .await;
                }
                "unverified" => {}
                _ => {
                    let slug_s = slug.to_owned();
                    let oid_s = offer_id.clone();
                    let base_s = base.to_owned();
                    let _ = state
                        .db
                        .run(move |conn| {
                            let handle = format!("{cand_uri}/inbox");
                            conn.execute(
                                "UPDATE ap_guardian_offers SET status = 'committed', handle = COALESCE(?, handle) WHERE slug = ? AND offer_id = ? AND status = 'pending'",
                                params![handle, slug_s, oid_s],
                            )?;
                            if let Some(ws) = local_slug_of(conn, &base_s, &ward_uri) {
                                conn.execute(
                                    "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, offer_id, created_at)
                                     VALUES (?,?,?,?, 'accepted', ?, CURRENT_TIMESTAMP)
                                     ON CONFLICT(slug, role, other_uri) DO UPDATE SET status='accepted', offer_id=excluded.offer_id",
                                    params![ws, "ward", cand_uri, cand_h, oid_s],
                                )?;
                            }
                            if let Some(cs) = local_slug_of(conn, &base_s, &cand_uri) {
                                conn.execute(
                                    "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, offer_id, created_at)
                                     VALUES (?,?,?,?, 'accepted', ?, CURRENT_TIMESTAMP)
                                     ON CONFLICT(slug, role, other_uri) DO UPDATE SET status='accepted', offer_id=excluded.offer_id",
                                    params![cs, "guardian", ward_uri, ward_h, oid_s],
                                )?;
                            }
                            Ok(())
                        })
                        .await;
                }
            }
            true
        }
    }
}

pub fn external_embeds_allowed(setting: Option<i64>, is_ward: bool) -> bool {
    ward_gate_allowed(setting, is_ward)
}

pub fn external_playback_allowed(setting: Option<i64>, is_ward: bool) -> bool {
    ward_gate_allowed(setting, is_ward)
}

pub fn list_guardians(conn: &Connection, slug: &str) -> Vec<(String, Option<String>)> {
    let Ok(mut st) = conn.prepare(
        "SELECT other_uri, other_handle FROM ap_guardianships WHERE slug = ? AND role = 'ward' AND status = 'accepted' ORDER BY created_at DESC",
    ) else {
        return Vec::new();
    };
    st.query_map([slug], |r| Ok((r.get(0)?, r.get(1)?)))
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn list_wards_with_handles(conn: &Connection, slug: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let Ok(mut st) = conn.prepare(
        "SELECT other_uri, other_handle, created_at FROM ap_guardianships WHERE slug = ? AND role = 'guardian' AND status = 'accepted' ORDER BY created_at DESC",
    ) else {
        return Vec::new();
    };
    st.query_map([slug], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn list_ward_rows(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare(
        "SELECT * FROM ap_guardianships WHERE slug = ? AND role = 'guardian' AND status = 'accepted' ORDER BY created_at DESC",
    ) else {
        return Vec::new();
    };
    st.query_map([slug], JsRow::from_row).map(|rs| rs.flatten().collect()).unwrap_or_default()
}

// ── Playtime-deur (door.js) ──────────────────────────────────────────────────

pub fn door_url(base: &str, slug: &str) -> String {
    format!("{}/door", actor_id(base, slug))
}

pub fn door_stub(base: &str, slug: &str) -> Value {
    json!({ "id": door_url(base, slug), "type": "shaer:Door" })
}

pub fn door_linked_keys(site: &JsRow) -> Vec<String> {
    let Some(raw) = site.str("identity_proofs") else {
        return Vec::new();
    };
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    arr.into_iter()
        .filter_map(|b| b.get("subject").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

fn did_of_vm(vm: &str) -> Option<&str> {
    let did = vm.split('#').next().unwrap_or("");
    let rest = did.strip_prefix("did:key:z")?;
    (!rest.is_empty() && rest.bytes().all(|b| matches!(b, b'1'..=b'9' | b'A'..=b'H' | b'J'..=b'N' | b'P'..=b'Z' | b'a'..=b'k' | b'm'..=b'z')))
        .then_some(did)
}

pub fn check_door(doc: &Value, url: &str, actor: &str, keys: &[String]) -> Result<(), &'static str> {
    let Some(m) = doc.as_object() else {
        return Err("not_an_object");
    };
    let serialized = js::stringify(doc);
    if serialized.len() > MAX_DOOR_BYTES {
        return Err("too_large");
    }
    if m.get("id").and_then(Value::as_str) != Some(url) {
        return Err("id_is_not_this_door");
    }
    if let Some(attr) = m.get("attributedTo")
        && attr.as_str() != Some(actor)
    {
        return Err("attributedTo_is_not_this_actor");
    }
    let Some(proof) = m.get("proof").and_then(Value::as_object) else {
        return Err("no_proof");
    };
    if proof.get("proofPurpose").and_then(Value::as_str) != Some("assertionMethod") {
        return Err("wrong_proofPurpose");
    }
    let vm = proof.get("verificationMethod").and_then(Value::as_str).unwrap_or("");
    let Some(did) = did_of_vm(vm) else {
        return Err("verificationMethod_is_not_an_ed25519_did_key");
    };
    let Some(raw_pk) = public_key_from_did_key(did) else {
        return Err("verificationMethod_is_not_an_ed25519_did_key");
    };
    if !keys.iter().any(|k| k == did) {
        return Err("key_not_linked_to_actor");
    }
    if !verify_eddsa_jcs_2022(doc, &raw_pk) {
        return Err("bad_signature");
    }
    Ok(())
}

pub async fn door_announce(state: &FederationState, base: &str, slug: &str, is_open: bool) -> usize {
    let sl = slug.to_owned();
    let Ok(Some((subs, pem))) = state
        .db
        .run(move |conn| {
            let mut st = conn.prepare("SELECT actor_uri, inbox, shared_inbox FROM ap_door_subscribers WHERE slug = ? ORDER BY created_at")?;
            let subs: Vec<(String, String)> = st
                .query_map([&sl], |r| {
                    let a: String = r.get(0)?;
                    let inb: Option<String> = r.get(1)?;
                    let sh: Option<String> = r.get(2)?;
                    Ok((a, sh.or(inb).unwrap_or_default()))
                })?
                .filter_map(Result::ok)
                .collect();
            if subs.is_empty() {
                return Ok(None);
            }
            let (_, pem) = get_or_create_keys(conn, &sl)?;
            Ok(Some((subs, pem)))
        })
        .await
    else {
        return 0;
    };
    let me = actor_id(base, slug);
    let to_actors: Vec<String> = subs.iter().map(|(a, _)| a.clone()).collect();
    let mut obj = door_stub(base, slug);
    obj["attributedTo"] = json!(me);
    obj["shaer:open"] = json!(is_open);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let update = json!({
        "@context": *super::CONTEXT,
        "id": format!("{}#{}-{}", door_url(base, slug), if is_open { "online" } else { "closed" }, now_ms),
        "type": "Update",
        "actor": me,
        "to": to_actors,
        "object": obj,
    });
    let mut inboxes = Vec::new();
    let mut seen = HashSet::new();
    for (_, inb) in subs {
        if !inb.is_empty() && seen.insert(inb.clone()) {
            inboxes.push(inb);
        }
    }
    let key_id = format!("{me}#main-key");
    let count = inboxes.len();
    for inb in inboxes {
        let st = state.clone();
        let sl = slug.to_owned();
        let upd = update.clone();
        let kid = key_id.clone();
        let p = pem.clone();
        tokio::spawn(async move {
            let _ = deliver_now_or_queue(&st, &sl, &inb, &upd, &kid, &p).await;
        });
    }
    count
}

// ── door-watch.js ────────────────────────────────────────────────────────────

pub fn door_watch_is_on(conn: &Connection, slug: &str) -> bool {
    conn.query_row("SELECT follow_doors FROM sites WHERE slug = ?", [slug], |r| r.get::<_, Option<i64>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
        .is_some_and(|v| v != 0)
}

pub fn door_watch_build_collection(conn: &Connection, doors: &DoorState, base: &str, slug: &str) -> Value {
    let items: Vec<Value> = doors
        .list_open_doors(slug)
        .into_iter()
        .map(|(id, friend, since_ms)| {
            let open_since = jiff::Timestamp::from_millisecond(since_ms)
                .ok()
                .and_then(js::iso)
                .unwrap_or_default();
            json!({
                "id": id,
                "type": "shaer:Door",
                "attributedTo": friend,
                "shaer:openSince": open_since,
            })
        })
        .collect();
    json!({
        "@context": *super::CONTEXT,
        "id": format!("{}/openDoors", actor_id(base, slug)),
        "type": "OrderedCollection",
        "shaer:followDoors": door_watch_is_on(conn, slug),
        "shaer:cursor": doors.cursor(slug),
        "totalItems": items.len(),
        "orderedItems": items,
    })
}

pub async fn door_watch_wait_for_change(doors: &DoorState, slug: &str, since: &str, wait_ms: u64) -> (String, bool) {
    let cur = doors.cursor(slug);
    if since.is_empty() || since != cur || wait_ms == 0 {
        return (cur.clone(), !since.is_empty() && since != cur);
    }
    let notifier = doors.wait_notifier(slug);
    // Dubbelcheck na registreren notifier tegen gemiste updates tussendoor.
    let cur2 = doors.cursor(slug);
    if cur2 != since {
        return (cur2, true);
    }
    let _ = tokio::time::timeout(std::time::Duration::from_millis(wait_ms), notifier.notified()).await;
    let final_cur = doors.cursor(slug);
    let changed = final_cur != since;
    (final_cur, changed)
}

fn door_of_actor(actor: &Value, friend: &str) -> Option<String> {
    let d = actor.get("shaer:door")?.as_object()?;
    let id = d.get("id").and_then(Value::as_str)?;
    if super::timeline::ascii_origin(id) != super::timeline::ascii_origin(friend) {
        return None;
    }
    Some(id.to_owned())
}

pub async fn door_watch_set_following(state: &FederationState, base: &str, slug: &str, on: bool) {
    let sl = slug.to_owned();
    let base_s = base.to_owned();
    if on {
        let _ = state
            .db
            .run(move |conn| {
                conn.execute("UPDATE sites SET follow_doors = 1 WHERE slug = ?", [&sl])?;
                Ok(())
            })
            .await;
        door_watch_reconcile(state, &base_s, slug).await;
        door_watch_refresh(state, slug).await;
        return;
    }
    let me = actor_id(base, slug);
    let sl = slug.to_owned();
    let undo_list: Option<(Vec<(String, String, String, String)>, String)> = state
        .db
        .run(move |conn| {
            conn.execute("UPDATE sites SET follow_doors = 0 WHERE slug = ?", [&sl])?;
            let mut st = conn.prepare(
                "SELECT friend_uri, door_id, inbox, follow_id FROM ap_door_follows WHERE slug = ? AND status IN ('pending', 'accepted')",
            )?;
            let rows: Vec<(String, String, String, String)> = st
                .query_map([&sl], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    ))
                })?
                .filter_map(Result::ok)
                .collect();
            conn.execute("DELETE FROM ap_door_follows WHERE slug = ?", [&sl])?;
            let (_, pem) = get_or_create_keys(conn, &sl)?;
            Ok(Some((rows, pem)))
        })
        .await
        .ok()
        .flatten();
    state.doors.clear_doors(slug);
    if let Some((rows, pem)) = undo_list {
        let key_id = format!("{me}#main-key");
        let now_ms = jiff::Timestamp::now().as_millisecond();
        for (friend, door_id, inbox, follow_id) in rows {
            if inbox.is_empty() || follow_id.is_empty() {
                continue;
            }
            let act = json!({
                "@context": *super::CONTEXT,
                "id": format!("{follow_id}#undo-{now_ms}"),
                "type": "Undo",
                "actor": me,
                "to": [friend],
                "object": { "id": follow_id, "type": "Follow", "actor": me, "object": door_id },
            });
            let _ = deliver_now_or_queue(state, slug, &inbox, &act, &key_id, &pem).await;
        }
    }
}

pub async fn door_watch_reconcile(state: &FederationState, base: &str, slug: &str) -> usize {
    let sl = slug.to_owned();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let Ok(Some((to_undo, to_check, pem))) = state
        .db
        .run(move |conn| {
            if !door_watch_is_on(conn, &sl) {
                return Ok(None);
            }
            let mut sky = HashSet::new();
            if let Ok(mut st) = conn.prepare("SELECT actor_uri FROM ap_followers WHERE slug = ?")
                && let Ok(rows) = st.query_map([&sl], |r| r.get::<_, String>(0))
            {
                for u in rows.flatten() {
                    sky.insert(u);
                }
            }
            if let Ok(mut st) = conn.prepare("SELECT actor_uri FROM ap_following WHERE slug = ? AND status = 'accepted'")
                && let Ok(rows) = st.query_map([&sl], |r| r.get::<_, String>(0))
            {
                for u in rows.flatten() {
                    sky.insert(u);
                }
            }
            let mut known: HashMap<String, (String, String, String, String, i64)> = HashMap::new();
            if let Ok(mut st) = conn.prepare(
                "SELECT friend_uri, door_id, inbox, follow_id, status, checked_at FROM ap_door_follows WHERE slug = ?",
            ) && let Ok(rows) = st.query_map([&sl], |r| {
                let checked = r
                    .get::<_, Option<String>>(5)?
                    .and_then(|s| js::date_parse(&s))
                    .map(|ts| ts.as_millisecond())
                    .unwrap_or(0);
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    r.get::<_, String>(4)?,
                    checked,
                ))
            }) {
                for (f, d, inb, fid, st_s, chk) in rows.flatten() {
                    known.insert(f, (d, inb, fid, st_s, chk));
                }
            }
            let mut to_undo = Vec::new();
            for (friend, (door_id, inbox, follow_id, status, _)) in &known {
                if sky.contains(friend) {
                    continue;
                }
                if status == "pending" || status == "accepted" {
                    to_undo.push((friend.clone(), door_id.clone(), inbox.clone(), follow_id.clone()));
                }
                let _ = conn.execute(
                    "DELETE FROM ap_door_follows WHERE slug = ? AND friend_uri = ?",
                    params![sl, friend],
                );
            }
            let mut to_check = Vec::new();
            for friend in sky {
                let needs = match known.get(&friend) {
                    None => true,
                    Some((_, _, _, status, checked)) => {
                        (status == "none" || status == "rejected") && (now_ms - *checked > DOOR_WATCH_RETRY_AFTER_MS)
                    }
                };
                if needs {
                    to_check.push(friend);
                    if to_check.len() >= DOOR_WATCH_NEW_PER_ROUND {
                        break;
                    }
                }
            }
            let (_, pem) = get_or_create_keys(conn, &sl)?;
            Ok(Some((to_undo, to_check, pem)))
        })
        .await
    else {
        return 0;
    };

    let me = actor_id(base, slug);
    let key_id = format!("{me}#main-key");
    for (friend, door_id, inbox, follow_id) in to_undo {
        if !door_id.is_empty() {
            state.doors.mark_door(slug, &door_id, &friend, false, 0);
        }
        if !inbox.is_empty() && !follow_id.is_empty() {
            let act = json!({
                "@context": *super::CONTEXT,
                "id": format!("{follow_id}#undo-{now_ms}"),
                "type": "Undo",
                "actor": me,
                "to": [friend],
                "object": { "id": follow_id, "type": "Follow", "actor": me, "object": door_id },
            });
            let _ = deliver_now_or_queue(state, slug, &inbox, &act, &key_id, &pem).await;
        }
    }

    let mut followed = 0usize;
    let iso = jiff::Timestamp::from_millisecond(now_ms).ok().and_then(js::iso).unwrap_or_default();
    for friend in to_check {
        let actor = fetch_actor(state, base, &friend, &[], "door_watch").await;
        let door_id = actor.as_ref().and_then(|a| door_of_actor(a, &friend));
        let inbox = actor
            .as_ref()
            .and_then(|a| a.get("inbox").and_then(Value::as_str))
            .map(str::to_owned);
        match (door_id, inbox) {
            (Some(did), Some(inb)) if !did.is_empty() && !inb.is_empty() => {
                let fid = format!("{me}#follow-door-{now_ms}-{}", new_rid());
                let act = json!({
                    "@context": *super::CONTEXT,
                    "id": fid,
                    "type": "Follow",
                    "actor": me,
                    "object": did,
                    "to": [friend],
                });
                let sl = slug.to_owned();
                let fr = friend.clone();
                let did_s = did.clone();
                let inb_s = inb.clone();
                let fid_s = fid.clone();
                let iso_s = iso.clone();
                let _ = state
                    .db
                    .run(move |conn| {
                        conn.execute(
                            "INSERT INTO ap_door_follows (slug, friend_uri, door_id, inbox, follow_id, status, checked_at) VALUES (?,?,?,?,?,'pending',?)
                             ON CONFLICT (slug, friend_uri) DO UPDATE SET door_id = excluded.door_id, inbox = excluded.inbox,
                               follow_id = excluded.follow_id, status = 'pending', checked_at = excluded.checked_at",
                            params![sl, fr, did_s, inb_s, fid_s, iso_s],
                        )?;
                        Ok(())
                    })
                    .await;
                let _ = deliver_now_or_queue(state, slug, &inb, &act, &key_id, &pem).await;
                followed += 1;
            }
            _ => {
                let sl = slug.to_owned();
                let fr = friend.clone();
                let iso_s = iso.clone();
                let _ = state
                    .db
                    .run(move |conn| {
                        conn.execute(
                            "INSERT INTO ap_door_follows (slug, friend_uri, status, checked_at) VALUES (?,?,'none',?)
                             ON CONFLICT (slug, friend_uri) DO UPDATE SET status = 'none', checked_at = excluded.checked_at",
                            params![sl, fr, iso_s],
                        )?;
                        Ok(())
                    })
                    .await;
            }
        }
    }
    followed
}

pub async fn door_watch_refresh(state: &FederationState, slug: &str) {
    let sl = slug.to_owned();
    let Ok(rows) = state
        .db
        .run(move |conn| {
            let mut st = conn.prepare(
                "SELECT friend_uri, door_id FROM ap_door_follows WHERE slug = ? AND status = 'accepted' AND door_id IS NOT NULL",
            )?;
            let rows: Vec<(String, String)> = st
                .query_map([&sl], |r| Ok((r.get(0)?, r.get(1)?)))?
                .filter_map(Result::ok)
                .collect();
            Ok(rows)
        })
        .await
    else {
        return;
    };
    for (friend, door_id) in rows {
        if let Ok(r) = safe_fetch(
            &state.cfg,
            Method::GET,
            &door_id,
            vec![(ACCEPT.to_string(), "application/activity+json".into())],
            None,
        )
        .await
        {
            if r.status == 200 {
                let now = jiff::Timestamp::now().as_millisecond();
                let since = serde_json::from_slice::<Value>(&r.body)
                    .ok()
                    .and_then(|d| d.get("proof").and_then(|p| p.get("created")).and_then(Value::as_str).and_then(js::date_parse))
                    .map(|ts| ts.as_millisecond())
                    .unwrap_or(now);
                state.doors.mark_door(slug, &door_id, &friend, true, since);
            } else if r.status == 404 || r.status == 410 {
                state.doors.mark_door(slug, &door_id, &friend, false, 0);
            }
        }
    }
}

// ── Wachtrijen voor guardians en wards (guardianship/queues.js) ──────────────

fn collection_no_context(id: &str, items: Vec<Value>) -> Value {
    let mut doc = paged_collection(id, items, Paging::default());
    if let Some(m) = doc.as_object_mut() {
        m.remove("@context");
    }
    doc
}

fn offers_expire_and_list(conn: &Connection, slug: &str, me: &str, now_ms: i64) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_guardian_offers WHERE slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    let rows: Vec<JsRow> = st
        .query_map([slug], JsRow::from_row)
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    const OFFER_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;
    let mut out = Vec::new();
    for r in rows {
        let due = r
            .str("created_at")
            .as_deref()
            .and_then(js::db_date_parse)
            .map(|ts| ts.as_millisecond() + OFFER_WINDOW_MS);
        if due.is_some_and(|d| d <= now_ms) {
            let oid = r.str("offer_id").unwrap_or_default();
            let new_status = if offers_ready(conn, &r) { "unverified" } else { "expired" };
            let _ = conn.execute(
                "UPDATE ap_guardian_offers SET status = ? WHERE slug = ? AND offer_id = ?",
                params![new_status, slug, oid],
            );
            continue;
        }
        if offers_parties(&r).iter().any(|p| p == me) {
            out.push(r);
        }
    }
    out
}

fn offers_accepts_list(conn: &Connection, slug: &str, offer_id: &str) -> Vec<String> {
    let Ok(mut st) = conn.prepare("SELECT party_uri FROM ap_guardian_offer_accepts WHERE slug = ? AND offer_id = ?") else {
        return Vec::new();
    };
    let mut list: Vec<String> = st
        .query_map(params![slug, offer_id], |r| r.get(0))
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    list.sort();
    list
}

pub fn lapse_queue_items(conn: &Connection, slug: &str, me: &str, now_ms: i64) -> Vec<Value> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_lapses WHERE applied = 0 AND cancelled = 0") else {
        return Vec::new();
    };
    let rows: Vec<JsRow> = st
        .query_map([], JsRow::from_row)
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let mut items = Vec::new();
    for row in rows {
        let outcome = lapse_outcome(&row, now_ms);
        if outcome == "completed" && !row.truthy("applied") {
            let ws = row.str("ward_slug").unwrap_or_default();
            let guardians = list_guardian_uris(conn, &ws).unwrap_or_default();
            if guardians.len() > 1 {
                let target = row.str("target_uri").unwrap_or_default();
                let id = row.str("id").unwrap_or_default();
                let _ = conn.execute(
                    "DELETE FROM ap_guardianships WHERE slug = ? AND role = 'ward' AND other_uri = ?",
                    params![ws, target],
                );
                let _ = conn.execute("UPDATE ap_lapses SET applied = 1 WHERE id = ?", params![id]);
            }
            continue;
        }
        if outcome != "open" {
            continue;
        }
        let set: Vec<String> = serde_json::from_str(&row.str("set_json").unwrap_or_default()).unwrap_or_default();
        if row.str("ward_slug").as_deref() != Some(slug) && !set.iter().any(|s| s == me) {
            continue;
        }
        let accepts: Vec<String> = serde_json::from_str(&row.str("accepts_json").unwrap_or_default()).unwrap_or_default();
        let rejects: Vec<String> = serde_json::from_str(&row.str("rejects_json").unwrap_or_default()).unwrap_or_default();
        let opened_at = js::sql_to_number(row.value("opened_at")) as i64;
        let window_ms = js::sql_to_number(row.value("window_ms")) as i64;
        items.push(json!({
            "id": super::music::sql_json(row.value("id")),
            "type": "Offer",
            "actor": super::music::sql_json(row.value("opened_by")),
            "object": {
                "type": "shaer:Lapse",
                "shaer:ward": super::music::sql_json(row.value("ward_uri")),
                "object": super::music::sql_json(row.value("target_uri")),
            },
            "shaer:set": set,
            "shaer:accepts": accepts.len(),
            "shaer:threshold": lapse_threshold(set.len()),
            "shaer:myVote": accepts.iter().any(|x| x == me) || rejects.iter().any(|x| x == me),
            "shaer:outcome": "open",
            "shaer:closesAt": opened_at + window_ms,
        }));
    }
    items
}

pub fn offers_collection(conn: &Connection, id: &str, slug: &str, me: &str, now_ms: i64) -> Value {
    let mut items: Vec<Value> = offers_expire_and_list(conn, slug, me, now_ms)
        .into_iter()
        .map(|o| {
            let oid = o.str("offer_id").unwrap_or_default();
            let ward = o.str("ward_uri").unwrap_or_default();
            let cand = o.str("candidate_uri").unwrap_or_default();
            let existing: Vec<String> =
                serde_json::from_str(&o.str("existing_guardians").unwrap_or_default()).unwrap_or_default();
            let acc = offers_accepts_list(conn, slug, &oid);
            let ready = offers_ready(conn, &o);
            let mut item = Map::new();
            item.insert("id".into(), json!(oid));
            item.insert("type".into(), json!("Offer"));
            item.insert("actor".into(), json!(cand));
            item.insert("object".into(), json!({ "type": "Relationship", "subject": ward, "relationship": "shaer:Guardian", "object": cand }));
            item.insert("shaer:ward".into(), json!(ward));
            item.insert("shaer:candidate".into(), json!(cand));
            item.insert("shaer:existingGuardians".into(), json!(existing));
            item.insert("shaer:acceptedBy".into(), json!(acc));
            item.insert("shaer:needsMyAccept".into(), json!(!acc.iter().any(|a| a == me)));
            item.insert("shaer:readyToCommit".into(), json!(ready));
            item.insert("shaer:iAmCandidate".into(), json!(me == cand));
            if let Some(wh) = o.str("ward_handle").filter(|s| !s.is_empty()) {
                item.insert("shaer:wardHandle".into(), json!(wh));
            }
            if let Some(ch) = o.str("candidate_handle").filter(|s| !s.is_empty()) {
                item.insert("shaer:candidateHandle".into(), json!(ch));
            }
            item.insert("published".into(), super::music::sql_json(o.value("created_at")));
            Value::Object(item)
        })
        .collect();
    items.extend(lapse_queue_items(conn, slug, me, now_ms));
    collection_no_context(id, items)
}

pub fn list_deferred_offers(conn: &Connection, slug: &str) -> Vec<String> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_guardian_offers WHERE slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([slug], JsRow::from_row)
        .map(|rs| rs.filter_map(Result::ok).filter(|o| offers_ready(conn, o)).filter_map(|o| o.str("offer_id")).collect())
        .unwrap_or_default()
}

fn review_queue_item(conn: &Connection, r: &JsRow, me: &str) -> Value {
    let fid = r.str("id").unwrap_or_default();
    let mut votes: Vec<(String, String)> = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT guardian_uri, decision FROM ap_pending_follow_approvals WHERE follow_id = ?")
        && let Ok(rows) = st.query_map([&fid], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
    {
        votes = rows.flatten().collect();
    }
    let outgoing = r.str("direction").as_deref() == Some("outgoing");
    let ward = r.str("ward_uri").unwrap_or_default();
    let follower = r.str("follower_uri").unwrap_or_default();
    let target = r.str("target_uri").unwrap_or_default();
    let mut m = Map::new();
    m.insert("id".into(), json!(fid));
    m.insert("type".into(), json!("Follow"));
    m.insert("actor".into(), json!(if outgoing { &ward } else { &follower }));
    m.insert("object".into(), json!(if outgoing { &target } else { &ward }));
    m.insert("shaer:direction".into(), json!(if outgoing { "outgoing" } else { "incoming" }));
    m.insert("shaer:ward".into(), json!(ward));
    if outgoing {
        if !target.is_empty() {
            m.insert("shaer:target".into(), json!(target));
        }
        if let Some(th) = r.str("target_handle").filter(|s| !s.is_empty()) {
            m.insert("shaer:targetHandle".into(), json!(th));
        }
    } else {
        m.insert("shaer:follower".into(), json!(follower));
        if let Some(fh) = r.str("follower_handle").filter(|s| !s.is_empty()) {
            m.insert("shaer:followerHandle".into(), json!(fh));
        }
    }
    m.insert("shaer:quorum".into(), json!("all"));
    m.insert("shaer:approvals".into(), json!(votes.iter().filter(|(_, d)| d == "approve").count()));
    m.insert("shaer:myVote".into(), json!(votes.iter().any(|(g, _)| g == me)));
    m.insert("published".into(), super::music::sql_json(r.value("created_at")));
    Value::Object(m)
}

pub fn list_follow_reviews_by_dir(conn: &Connection, slug: &str, dir: &str) -> Vec<JsRow> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_follow_reviews WHERE guardian_slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([slug], JsRow::from_row)
        .map(|rs| {
            rs.filter_map(Result::ok)
                .filter(|r| {
                    let d = if r.str("direction").as_deref() == Some("outgoing") { "outgoing" } else { "incoming" };
                    d == dir
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `follows.tally(id, me)`: de stand van een lopend volgverzoek op een LOKALE
/// ward, voor wie hem leest (shaer-rfp1).
pub fn follows_tally(conn: &Connection, id: &str, me: &str) -> (usize, bool) {
    let mut votes: Vec<(String, String)> = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT guardian_uri, decision FROM ap_pending_follow_approvals WHERE follow_id = ?")
        && let Ok(rows) = st.query_map([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
    {
        votes = rows.flatten().collect();
    }
    (votes.iter().filter(|(_, d)| d == "approve").count(), votes.iter().any(|(g, _)| g == me))
}

/// `slugOf(uri)` uit `queues.js`: de slug van een actor-uri op DEZE instance,
/// of None als hij elders woont. Anders dan `local_slug_of` vraagt Node niet of
/// de site bestaat; een ward zonder site heeft dan ook geen guardians of
/// verzoeken, maar de regel volgt Node letterlijk.
fn queue_slug_of(base: &str, uri: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let rest = uri.strip_prefix(&format!("{base}/ap/users/"))?;
    let first = rest.split(['/', '?', '#']).next().unwrap_or("");
    js::decode_uri_component(first).filter(|s| !s.is_empty())
}

/// `followRule(wardSlug, me)`: tegen hoeveel guardians een stem van `me` telt,
/// en hoeveel ja's genoeg zijn. Dezelfde rekening als het besluit zelf
/// (beschikbare set, `follow_threshold`). `me` telt altijd mee: wie leest
/// terwijl hij als slapend te boek staat, komt met zijn antwoord weer in de set
/// (3.6); zonder hem stond er "0 of 0" op het moment dat juist zijn stem beslist.
fn follow_rule(conn: &Connection, ward_slug: &str, me: &str, now_ms: i64) -> (usize, usize) {
    let alle = list_guardian_uris(conn, ward_slug).unwrap_or_default();
    let mut set: Vec<String> = available_set(conn, ward_slug, &alle, now_ms);
    if alle.iter().any(|g| g == me) && !set.iter().any(|g| g == me) {
        set.push(me.to_owned());
    }
    let n = set.iter().collect::<HashSet<_>>().len();
    (n, follow_threshold(n))
}

pub fn follows_collection(conn: &Connection, base: &str, id: &str, slug: &str, me: &str) -> Value {
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let mut items: Vec<Value> = list_follow_reviews_by_dir(conn, slug, "incoming")
        .iter()
        .map(|r| review_queue_item(conn, r, me))
        .collect();
    for (ward_uri, ward_handle, _) in list_wards_with_handles(conn, slug) {
        let Some(ward_slug) = queue_slug_of(base, &ward_uri) else {
            continue;
        };
        let (guardian_count, threshold) = follow_rule(conn, &ward_slug, me, now_ms);
        for p in list_follows_for_ward(conn, &ward_slug) {
            let (approvals, my_vote) = follows_tally(conn, &p.str("id").unwrap_or_default(), me);
            let mut m = Map::new();
            m.insert("id".into(), super::music::sql_json(p.value("id")));
            m.insert("type".into(), json!("Follow"));
            m.insert("actor".into(), super::music::sql_json(p.value("follower_uri")));
            m.insert("object".into(), json!(ward_uri));
            m.insert("shaer:direction".into(), json!("incoming"));
            m.insert("shaer:ward".into(), json!(ward_uri));
            if let Some(wh) = ward_handle.as_deref().filter(|s| !s.is_empty()) {
                m.insert("shaer:wardHandle".into(), json!(wh));
            }
            m.insert("shaer:follower".into(), super::music::sql_json(p.value("follower_uri")));
            if let Some(fh) = p.str("follower_handle").filter(|s| !s.is_empty()) {
                m.insert("shaer:followerHandle".into(), json!(fh));
            }
            // De stand hoorde er altijd bij en ontbrak alleen hier (shaer-rfp1):
            // de app las "0 of 0 guardians approved", en wie al gestemd had
            // kreeg de knoppen gewoon weer.
            m.insert("shaer:quorum".into(), json!(p.str("quorum").filter(|q| !q.is_empty()).unwrap_or_else(|| "any".to_owned())));
            m.insert("shaer:approvals".into(), json!(approvals));
            m.insert("shaer:guardianCount".into(), json!(guardian_count));
            m.insert("shaer:threshold".into(), json!(threshold));
            m.insert("shaer:myVote".into(), json!(my_vote));
            m.insert("published".into(), super::music::sql_json(p.value("created_at")));
            items.push(Value::Object(m));
        }
    }
    collection_no_context(id, items)
}

/// `outgoing.queueItem(o, me, ward = me)`: een verzoek zoals de Shaer-apps het
/// lezen. Leest het kind zelf, dan is de actor `me`; leest zijn guardian, dan
/// geeft de wachtrij de ward mee.
fn outgoing_queue_item(conn: &Connection, o: &JsRow, me: &str, ward: &str) -> Map<String, Value> {
    let oid = o.str("id").unwrap_or_default();
    let mut answers: Vec<(String, String)> = Vec::new();
    if let Ok(mut ast) = conn.prepare("SELECT guardian_uri, decision FROM ap_outgoing_follow_approvals WHERE follow_id = ?")
        && let Ok(arows) = ast.query_map([&oid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
    {
        answers = arows.flatten().collect();
    }
    let target = o.str("target_uri").unwrap_or_default();
    let mut m = Map::new();
    m.insert("id".into(), json!(oid));
    m.insert("type".into(), json!("Follow"));
    m.insert("actor".into(), json!(ward));
    m.insert("object".into(), json!(target));
    m.insert("shaer:direction".into(), json!("outgoing"));
    m.insert("shaer:target".into(), json!(target));
    if let Some(th) = o.str("target_handle").filter(|s| !s.is_empty()) {
        m.insert("shaer:targetHandle".into(), json!(th));
    }
    m.insert("shaer:quorum".into(), json!(o.str("quorum").filter(|q| !q.is_empty()).unwrap_or_else(|| "any".to_owned())));
    m.insert("shaer:approvals".into(), json!(answers.iter().filter(|(_, d)| d == "approve").count()));
    m.insert("shaer:myVote".into(), json!(answers.iter().any(|(g, _)| g == me)));
    m.insert("published".into(), super::music::sql_json(o.value("created_at")));
    m
}

pub fn outgoing_follows_collection(conn: &Connection, base: &str, id: &str, slug: &str, me: &str) -> Value {
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let mut items: Vec<Value> = list_outgoing_for_ward(conn, slug)
        .iter()
        .map(|o| Value::Object(outgoing_queue_item(conn, o, me, me)))
        .collect();
    // Een ward op DEZE server (shaer-hyak). Ontbrak, terwijl de PWA hem wel
    // toont: op een Klonkt-PAP wonen kind en guardian altijd naast elkaar, en
    // daar wachtte een kind dus op iemand die het verzoek nooit te zien kreeg.
    for (ward_uri, ward_handle, _) in list_wards_with_handles(conn, slug) {
        let Some(ward_slug) = queue_slug_of(base, &ward_uri) else {
            continue;
        };
        let (guardian_count, threshold) = follow_rule(conn, &ward_slug, me, now_ms);
        for o in list_outgoing_for_ward(conn, &ward_slug) {
            let mut m = outgoing_queue_item(conn, &o, me, &ward_uri);
            m.insert("shaer:ward".into(), json!(ward_uri));
            if let Some(wh) = ward_handle.as_deref().filter(|s| !s.is_empty()) {
                m.insert("shaer:wardHandle".into(), json!(wh));
            }
            m.insert("shaer:guardianCount".into(), json!(guardian_count));
            m.insert("shaer:threshold".into(), json!(threshold));
            items.push(Value::Object(m));
        }
    }
    for r in list_follow_reviews_by_dir(conn, slug, "outgoing") {
        items.push(review_queue_item(conn, &r, me));
    }
    collection_no_context(id, items)
}

pub fn ward_gates(conn: &Connection, base: &str, my_slug: &str, ward_uri: &str) -> Vec<Value> {
    struct GateSpec {
        feature: &'static str,
        kind: &'static str,
        reversible: bool,
        needs: Option<&'static str>,
        fixed: Option<bool>,
        available: bool,
    }
    const CATALOG: &[GateSpec] = &[
        GateSpec { feature: "shaer:externalEmbeds", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:externalPlayback", kind: "setting", reversible: true, needs: Some("shaer:externalEmbeds"), fixed: None, available: true },
        GateSpec { feature: "shaer:externalThreads", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:images", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:messages", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:compose", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:replies", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:music", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:video", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:quoteCards", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:customEmoji", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:accountMove", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:accountDelete", kind: "setting", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:follows", kind: "perRequest", reversible: true, needs: None, fixed: Some(false), available: true },
        GateSpec { feature: "shaer:following", kind: "perRequest", reversible: true, needs: None, fixed: None, available: true },
        GateSpec { feature: "shaer:publicProfile", kind: "setting", reversible: true, needs: None, fixed: None, available: false },
        GateSpec { feature: "shaer:independence", kind: "handover", reversible: false, needs: None, fixed: None, available: false },
    ];

    let guardian_count: Option<usize> = local_slug_of(conn, base, ward_uri).map(|ws| list_guardians(conn, &ws).len());
    let now_ms = jiff::Timestamp::now().as_millisecond();

    let mut known_settings: HashMap<&'static str, (bool, bool)> = HashMap::new();
    for g in CATALOG {
        if g.available && feature_column(g.feature).is_some()
            && let Ok(Some(v)) = conn
                .query_row(
                    "SELECT value FROM ap_gated_sent WHERE guardian_slug = ? AND ward_uri = ? AND feature = ? AND status = 'accepted' ORDER BY created_at DESC LIMIT 1",
                    params![my_slug, ward_uri, g.feature],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
        {
            known_settings.insert(g.feature, (v != 0, true));
        }
    }

    let mut proposals: HashMap<String, (bool, &'static str)> = HashMap::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT feature, value, status, created_at FROM ap_gated_sent WHERE guardian_slug = ? AND ward_uri = ? GROUP BY feature HAVING MAX(created_at) ORDER BY created_at DESC",
    ) && let Ok(rows) = st.query_map(params![my_slug, ward_uri], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)? != 0,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    }) {
        for (feat, val, st_s, created) in rows.flatten() {
            let status_str = match st_s.as_deref() {
                Some("accepted") => "accepted",
                Some("rejected") => "rejected",
                _ => {
                    let expired = created
                        .as_deref()
                        .and_then(js::db_date_parse)
                        .is_some_and(|ts| now_ms - ts.as_millisecond() >= GATED_WINDOW_MS);
                    if expired { "expired" } else { "open" }
                }
            };
            proposals.insert(feat, (val, status_str));
        }
    }

    let wait_in = list_follow_reviews_by_dir(conn, my_slug, "incoming")
        .into_iter()
        .filter(|r| r.str("ward_uri").as_deref() == Some(ward_uri))
        .count();
    let wait_out = list_follow_reviews_by_dir(conn, my_slug, "outgoing")
        .into_iter()
        .filter(|r| r.str("ward_uri").as_deref() == Some(ward_uri))
        .count();

    let mut requested: HashMap<String, usize> = HashMap::new();
    if let Ok(mut st) = conn.prepare("SELECT feature FROM ap_gate_requests WHERE slug = ? AND ward_uri = ? AND handled_at IS NULL")
        && let Ok(rows) = st.query_map(params![my_slug, ward_uri], |r| r.get::<_, String>(0))
    {
        for f in rows.flatten() {
            *requested.entry(f).or_insert(0) += 1;
        }
    }

    CATALOG
        .iter()
        .map(|g| {
            let (mut val, mut decided) = match known_settings.get(g.feature) {
                Some(&(v, d)) => (Some(v), d),
                None => (Some(false), false),
            };
            if !g.available || feature_column(g.feature).is_none() {
                // `settings` voor !available zit niet in known_settings -> null, false
                val = None;
                decided = false;
            }
            if let Some(fv) = g.fixed {
                val = Some(fv);
                decided = true;
            }
            let blocked_by = g.needs.and_then(|need| {
                known_settings
                    .get(need)
                    .and_then(|&(nv, nd)| (nd && !nv).then_some(need))
            });
            let mut m = Map::new();
            m.insert("feature".into(), json!(g.feature));
            m.insert("kind".into(), json!(g.kind));
            m.insert("reversible".into(), json!(g.reversible));
            m.insert("value".into(), val.map_or(Value::Null, |v| json!(v)));
            m.insert("decided".into(), json!(decided));
            m.insert("available".into(), json!(g.available));
            m.insert("fixed".into(), json!(g.fixed.is_some()));
            m.insert("adjustable".into(), json!(g.available && g.fixed.is_none() && blocked_by.is_none()));
            if let Some(bb) = blocked_by {
                m.insert("blockedBy".into(), json!(bb));
            }
            m.insert(
                "threshold".into(),
                match guardian_count {
                    Some(c) if c > 0 => json!({ "need": gated_threshold(c), "of": c }),
                    _ => Value::Null,
                },
            );
            if let Some((pv, pst)) = proposals.get(g.feature) {
                m.insert("proposal".into(), json!({ "feature": g.feature, "value": pv, "status": pst }));
            }
            let w_count = match g.feature {
                "shaer:follows" => wait_in,
                "shaer:following" => wait_out,
                _ => 0,
            };
            if w_count > 0 {
                m.insert("waiting".into(), json!(w_count));
            }
            if let Some(&rc) = requested.get(g.feature)
                && rc > 0
            {
                m.insert("requested".into(), json!(rc));
            }
            Value::Object(m)
        })
        .collect()
}

pub fn wards_collection(conn: &Connection, base: &str, id: &str, slug: &str, me: &str) -> Value {
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let items: Vec<Value> = list_wards_with_handles(conn, slug)
        .into_iter()
        .map(|(uri, handle, since)| {
            let mut m = Map::new();
            m.insert("id".into(), json!(uri));
            if let Some(h) = handle.filter(|s| !s.is_empty()) {
                m.insert("shaer:handle".into(), json!(h));
            }
            if let Some(s) = since {
                m.insert("since".into(), json!(s));
            }
            // De volgregel van dit kind, als het hier woont. Zonder dit vulde de
            // app zelf "all" in, en dat sprak het verzoek eronder tegen
            // (shaer-rfp1). Een ward op een andere server houdt zijn
            // guardian-set zelf bij: daarvoor verzinnen we niets.
            if let Some(ward_slug) = queue_slug_of(base, &uri) {
                let (guardian_count, threshold) = follow_rule(conn, &ward_slug, me, now_ms);
                if guardian_count > 0 {
                    m.insert("shaer:quorum".into(), json!("any"));
                    m.insert("shaer:guardianCount".into(), json!(guardian_count));
                    m.insert("shaer:threshold".into(), json!(threshold));
                }
            }
            m.insert("shaer:gates".into(), Value::Array(ward_gates(conn, base, slug, &uri)));
            Value::Object(m)
        })
        .collect();
    collection_no_context(id, items)
}

pub fn guardians_collection(conn: &Connection, id: &str, slug: &str, now_ms: i64) -> Value {
    let uris = list_guardian_uris(conn, slug).unwrap_or_default();
    let items: Vec<Value> = uris
        .into_iter()
        .map(|g| {
            availability_observe(conn, slug, &g, now_ms);
            let eff = availability_effective(conn, slug, &g, now_ms);
            let away_until = conn
                .query_row(
                    "SELECT state, away_until FROM ap_guardian_attention WHERE ward_slug = ? AND guardian_uri = ?",
                    params![slug, g],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)),
                )
                .optional()
                .ok()
                .flatten()
                .and_then(|(s, u)| (s == "away").then_some(u).flatten())
                .filter(|&u| now_ms < u);
            let running = conn
                .query_row(
                    "SELECT * FROM ap_lapses WHERE ward_slug = ? AND target_uri = ? AND cancelled = 0 AND applied = 0",
                    params![slug, g],
                    JsRow::from_row,
                )
                .optional()
                .ok()
                .flatten()
                .filter(|row| lapse_outcome(row, now_ms) == "open")
                .and_then(|row| row.str("id"));
            json!({
                "id": g,
                "shaer:availability": eff,
                "shaer:awayUntil": away_until,
                "shaer:lapse": running,
            })
        })
        .collect();
    collection_no_context(id, items)
}

pub fn log_collection(conn: &Connection, id: &str, slug: &str) -> Value {
    let mut items = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT id, kind, payload, created_at FROM ap_guardian_events WHERE slug = ? ORDER BY id DESC LIMIT 50")
        && let Ok(rows) = st.query_map([slug], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
    {
        for (n, kind, payload_s, created) in rows.flatten() {
            let mut m = Map::new();
            m.insert("id".into(), json!(format!("{id}/{n}")));
            m.insert("type".into(), json!("shaer:Event"));
            m.insert("shaer:kind".into(), json!(kind));
            if let Some(c) = created {
                m.insert("published".into(), json!(c));
            }
            if let Some(Value::Object(extra)) = payload_s.as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) {
                for (k, v) in extra {
                    if v.is_null() {
                        continue;
                    }
                    let key = if k.starts_with("shaer:") { k } else { format!("shaer:{k}") };
                    m.insert(key, v);
                }
            }
            items.push(Value::Object(m));
        }
    }
    collection_no_context(id, items)
}

pub fn help_collection(conn: &Connection, id: &str, slug: &str) -> Value {
    let mut rows: Vec<JsRow> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT object_uri, note_url, actor_uri, actor_name, actor_handle, actor_icon, content, published, created_at
         FROM ap_mentions WHERE slug = ? AND help_request = 1 ORDER BY created_at DESC",
    ) && let Ok(rs) = st.query_map([slug], JsRow::from_row)
    {
        rows = rs.flatten().collect();
    }
    let ward_set: HashSet<String> = list_wards(conn, slug).into_iter().collect();
    let uris: Vec<String> = rows.iter().filter_map(|r| r.str("object_uri")).collect();
    let mut state_rows: HashMap<String, Vec<JsRow>> = HashMap::new();
    if !uris.is_empty()
        && let Ok(mut st) = conn.prepare("SELECT * FROM ap_help_state WHERE note_uri IN (SELECT value FROM json_each(?)) ORDER BY created_at ASC")
        && let Ok(rs) = st.query_map([js::stringify(&json!(uris))], JsRow::from_row)
    {
        for r in rs.flatten() {
            if let Some(nu) = r.str("note_uri") {
                state_rows.entry(nu).or_default().push(r);
            }
        }
    }

    let mut open_items = Vec::new();
    let mut closed_items = Vec::new();
    for r in rows {
        let uri = r.str("object_uri").unwrap_or_default();
        let actor_uri = r.str("actor_uri").unwrap_or_default();
        let still_ward = ward_set.contains(&actor_uri);
        let hs = state_rows.get(&uri).map(Vec::as_slice).unwrap_or(&[]);
        let pickups: Vec<&JsRow> = hs.iter().filter(|x| x.str("kind").as_deref() == Some("pickup")).collect();
        let done = hs.iter().find(|x| x.str("kind").as_deref() == Some("handled"));
        let oldest_pickup_ms = pickups
            .iter()
            .filter_map(|x| x.str("created_at").as_deref().and_then(js::db_date_parse).map(|t| t.as_millisecond()))
            .min();
        let open = still_ward && done.is_none();
        let former_ward = !still_ward;
        let mut m = Map::new();
        m.insert("id".into(), json!(uri));
        m.insert("type".into(), json!("Note"));
        m.insert("attributedTo".into(), json!(actor_uri));
        if let Some(ah) = r.str("actor_handle").filter(|s| !s.is_empty()) {
            m.insert("shaer:handle".into(), json!(ah));
        }
        m.insert("content".into(), json!(r.str("content").unwrap_or_default()));
        m.insert("published".into(), super::music::sql_json(r.value("published")));
        if m.get("published").is_some_and(Value::is_null) {
            m.insert("published".into(), super::music::sql_json(r.value("created_at")));
        }
        m.insert("shaer:helpRequest".into(), json!(true));
        m.insert("shaer:open".into(), json!(open));
        if let Some(d) = done {
            if let Some(by) = d.str("guardian_handle").or_else(|| d.str("guardian_uri")) {
                m.insert("shaer:handledBy".into(), json!(by));
            }
            if let Some(at) = d.str("created_at") {
                m.insert("shaer:handledAt".into(), json!(at));
            }
        }
        let picked_list: Vec<String> = pickups
            .iter()
            .filter_map(|p| p.str("guardian_handle").or_else(|| p.str("guardian_uri")))
            .collect();
        m.insert("shaer:pickedUpBy".into(), json!(picked_list));
        if done.is_none()
            && let Some(ms) = oldest_pickup_ms
            && let Some(iso) = jiff::Timestamp::from_millisecond(ms).ok().and_then(js::iso)
        {
            m.insert("shaer:oldestPickupAt".into(), json!(iso));
        }
        if former_ward {
            m.insert("shaer:formerWard".into(), json!(true));
        }
        let item = Value::Object(m);
        if open {
            open_items.push(item);
        } else if closed_items.len() < 50 {
            closed_items.push(item);
        }
    }
    open_items.extend(closed_items);
    let mut coll = collection_no_context(id, open_items);
    if let Some(m) = coll.as_object_mut() {
        m.insert("shaer:openComplete".into(), json!(true));
    }
    coll
}

// ── Outbox-handshake (guardianship/handshake.js handleOutbox) ──────────────

pub async fn retry_deferred_offers(state: FederationState, base: String, slug: String) {
    let oids = state
        .db
        .run({
            let sl = slug.clone();
            move |conn| Ok(list_deferred_offers(conn, &sl))
        })
        .await
        .unwrap_or_default();
    for oid in oids {
        let _ = maybe_commit_offer(&state, &base, &slug, &oid).await;
    }
}

pub async fn maybe_commit_offer(state: &FederationState, base: &str, slug: &str, offer_id: &str) -> (bool, Option<&'static str>, Option<String>) {
    let sl = slug.to_owned();
    let oid = offer_id.to_owned();
    let info: Option<(bool, String, String, Option<String>, Option<String>)> = state
        .db
        .run(move |conn| {
            let Some(o) = conn
                .query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![sl, oid], JsRow::from_row)
                .optional()?
            else {
                return Ok(None);
            };
            Ok(Some((
                offers_ready(conn, &o),
                o.str("ward_uri").unwrap_or_default(),
                o.str("candidate_uri").unwrap_or_default(),
                o.str("ward_handle"),
                o.str("candidate_handle"),
            )))
        })
        .await
        .ok()
        .flatten();
    let Some((true, ward_uri, cand_uri, ward_h, cand_h)) = info else {
        return (false, None, None);
    };
    match candidate_fitness(state, base, &cand_uri).await {
        "malformed" => {
            let sl = slug.to_owned();
            let oid = offer_id.to_owned();
            let _ = state
                .db
                .run(move |conn| {
                    conn.execute("UPDATE ap_guardian_offers SET status = 'void' WHERE slug = ? AND offer_id = ?", params![sl, oid])?;
                    Ok(())
                })
                .await;
            (false, Some("not_a_teapot"), Some(cand_uri))
        }
        "unverified" => (false, None, None),
        _ => {
            let sl = slug.to_owned();
            let oid = offer_id.to_owned();
            let base_s = base.to_owned();
            let cu = cand_uri.clone();
            let wu = ward_uri.clone();
            let _ = state
                .db
                .run(move |conn| {
                    let handle = format!("{cu}/inbox");
                    conn.execute(
                        "UPDATE ap_guardian_offers SET status = 'committed', handle = COALESCE(?, handle) WHERE slug = ? AND offer_id = ? AND status = 'pending'",
                        params![handle, sl, oid],
                    )?;
                    if let Some(ws) = local_slug_of(conn, &base_s, &wu) {
                        conn.execute(
                            "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, offer_id, created_at)
                             VALUES (?,?,?,?, 'accepted', ?, CURRENT_TIMESTAMP)
                             ON CONFLICT(slug, role, other_uri) DO UPDATE SET status='accepted', offer_id=excluded.offer_id",
                            params![ws, "ward", cu, cand_h, oid],
                        )?;
                    }
                    if let Some(cs) = local_slug_of(conn, &base_s, &cu) {
                        conn.execute(
                            "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, offer_id, created_at)
                             VALUES (?,?,?,?, 'accepted', ?, CURRENT_TIMESTAMP)
                             ON CONFLICT(slug, role, other_uri) DO UPDATE SET status='accepted', offer_id=excluded.offer_id",
                            params![cs, "guardian", wu, ward_h, oid],
                        )?;
                    }
                    Ok(())
                })
                .await;
            (true, None, Some(cand_uri))
        }
    }
}

pub async fn handle_guardianship_outbox(state: &FederationState, base: &str, slug: &str, act: &Value) -> Option<(u16, Value)> {
    let ty = first_type(act)?;
    if !matches!(ty, "Offer" | "Accept" | "Reject" | "Undo") {
        return None;
    }
    let me = actor_id(base, slug);
    let me_s = me.clone();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let _ = state
        .db
        .run(move |conn| {
            one_answer(conn, &me_s, now_ms);
            Ok(())
        })
        .await;

    if ty == "Undo" {
        let (ward, cand) = parse_undo_relationship(act)?;
        if cand != me {
            return Some((403, json!({ "error": "not_your_relation" })));
        }
        let sl = slug.to_owned();
        let w_s = ward.clone();
        let removed = state
            .db
            .run(move |conn| {
                if !get_relation(conn, &sl, "guardian", &w_s) {
                    return Ok(false);
                }
                conn.execute("DELETE FROM ap_guardianships WHERE slug = ? AND role = 'guardian' AND other_uri = ?", params![sl, w_s])?;
                Ok(true)
            })
            .await
            .unwrap_or(false);
        if !removed {
            return Some((404, json!({ "error": "not_guarding" })));
        }
        let others = existing_guardians_of(state, base, &ward).await;
        let mut recips = vec![ward.clone()];
        recips.extend(others.into_iter().filter(|g| g != &me));
        let undo_act = json!({
            "@context": *super::CONTEXT,
            "id": format!("{me}#end-{now_ms}"),
            "type": "Undo",
            "actor": me,
            "to": recips,
            "object": { "type": "Relationship", "subject": ward, "relationship": GUARDIAN_RELATIONSHIP_COMPACT, "object": me },
        });
        for r in recips {
            if r != me {
                let _ = deliver_to_actor(state, base, slug, &r, undo_act.clone()).await;
            }
        }
        return Some((202, json!({ "ok": true })));
    }

    if ty == "Offer" {
        if let Some((ward, target)) = act.get("object").and_then(parse_lapse) {
            let id = format!("{me}/lapses/{now_ms}-{}", new_rid());
            let offer = json!({
                "@context": *super::CONTEXT,
                "id": id,
                "type": "Offer",
                "actor": me,
                "to": [ward],
                "object": { "type": "shaer:Lapse", "shaer:ward": ward, "object": target },
            });
            let ok = deliver_to_actor(state, base, slug, &ward, offer).await;
            return Some((202, json!({ "ok": true, "id": id, "url": id, "delivered": usize::from(ok) })));
        }
        let (ward, cand) = parse_relationship(act.get("object")?)?;
        if cand != me {
            return Some((403, json!({ "error": "only_the_candidate_offers" })));
        }
        let sl = slug.to_owned();
        let is_ward = state
            .db
            .run(move |conn| Ok(!list_guardian_uris(conn, &sl).unwrap_or_default().is_empty()))
            .await
            .unwrap_or(false);
        if is_ward {
            return Some((403, json!({ "error": "a_ward_cannot_guard" })));
        }
        let existing = existing_guardians_of(state, base, &ward).await;
        let offer_id = format!("{me}/offers/{now_ms}-{}", new_rid());
        let wh = derive_handle(&ward);
        let ch = derive_handle(&me);
        let sl = slug.to_owned();
        let oid_s = offer_id.clone();
        let w_s = ward.clone();
        let me_s = me.clone();
        let ex_json = js::stringify(&json!(existing));
        let _ = state
            .db
            .run(move |conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO ap_guardian_offers (offer_id, slug, ward_uri, candidate_uri, existing_guardians, status, ward_handle, candidate_handle, created_at) VALUES (?,?,?,?,?,'pending',?,?,CURRENT_TIMESTAMP)",
                    params![oid_s, sl, w_s, me_s, ex_json, wh, ch],
                )?;
                offers_accept(conn, &sl, &oid_s, &me_s);
                Ok(())
            })
            .await;
        let mut recipients = vec![ward.clone()];
        recipients.extend(existing);
        let act_out = json!({
            "@context": *super::CONTEXT,
            "id": offer_id,
            "type": "Offer",
            "actor": me,
            "to": recipients,
            "object": { "type": "Relationship", "subject": ward, "relationship": GUARDIAN_RELATIONSHIP_COMPACT, "object": me },
        });
        let mut delivered = 0usize;
        for r in recipients {
            if r != me && deliver_to_actor(state, base, slug, &r, act_out.clone()).await {
                delivered += 1;
            }
        }
        return Some((202, json!({ "ok": true, "id": offer_id, "url": offer_id, "delivered": delivered })));
    }

    // Accept / Reject
    let Some(offer_id) = id_of(act.get("object")).map(str::to_owned) else {
        return Some((400, json!({ "error": "missing_offer" })));
    };
    enum Res {
        LapseErr(&'static str),
        LapseOk(usize, usize),
        NoOffer,
        GuardianWardConflict,
        Rejected(Vec<String>),
        Accepted(Vec<String>, String),
    }
    let sl = slug.to_owned();
    let oid_s = offer_id.clone();
    let me_s = me.clone();
    let is_accept = ty == "Accept";
    let res = state
        .db
        .run(move |conn| {
            if let Some(lrow) = get_lapse(conn, &oid_s) {
                let outcome = lapse_outcome(&lrow, now_ms);
                if outcome != "open" {
                    return Ok(Res::LapseErr(if outcome == "cancelled" { "cancelled" } else { "closed" }));
                }
                let set: Vec<String> = serde_json::from_str(&lrow.str("set_json").unwrap_or_default()).unwrap_or_default();
                if !set.iter().any(|x| x == &me_s) {
                    return Ok(Res::LapseErr("not_in_set"));
                }
                lapse_vote(conn, &oid_s, &me_s, is_accept, now_ms);
                let lfresh = get_lapse(conn, &oid_s).unwrap();
                let acc: Vec<String> = serde_json::from_str(&lfresh.str("accepts_json").unwrap_or_default()).unwrap_or_default();
                return Ok(Res::LapseOk(acc.len(), lapse_threshold(set.len())));
            }
            let Some(o) = conn
                .query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![sl, oid_s], JsRow::from_row)
                .optional()?
            else {
                return Ok(Res::NoOffer);
            };
            let others: Vec<String> = offers_parties(&o).into_iter().filter(|p| p != &me_s).collect();
            if !is_accept {
                conn.execute("UPDATE ap_guardian_offers SET status = 'void' WHERE slug = ? AND offer_id = ?", params![sl, oid_s])?;
                return Ok(Res::Rejected(others));
            }
            if me_s == o.str("ward_uri").unwrap_or_default() && !list_wards(conn, &sl).is_empty() {
                return Ok(Res::GuardianWardConflict);
            }
            offers_accept(conn, &sl, &oid_s, &me_s);
            let cand = o.str("candidate_uri").unwrap_or_default();
            Ok(Res::Accepted(others, cand))
        })
        .await;

    match res {
        Ok(Res::LapseErr(e)) => {
            let st = if e == "not_in_set" { 403 } else { 409 };
            Some((st, json!({ "error": e })))
        }
        Ok(Res::LapseOk(accepts, threshold)) => Some((
            202,
            json!({ "ok": true, "id": offer_id, "url": offer_id, "shaer:outcome": "open", "shaer:accepts": accepts, "shaer:threshold": threshold }),
        )),
        Ok(Res::NoOffer) => Some((404, json!({ "error": "no_such_offer" }))),
        Ok(Res::GuardianWardConflict) => Some((403, json!({ "error": "a_guardian_cannot_be_guarded" }))),
        Ok(Res::Rejected(others)) => {
            let ans = json!({
                "@context": *super::CONTEXT,
                "id": format!("{me}/answers/{now_ms}-{}", new_rid()),
                "type": "Reject",
                "actor": me,
                "to": others,
                "object": offer_id,
            });
            for o in others {
                let _ = deliver_to_actor(state, base, slug, &o, ans.clone()).await;
            }
            Some((202, json!({ "ok": true, "id": offer_id, "url": offer_id })))
        }
        Ok(Res::Accepted(others, cand)) => {
            let ans = json!({
                "@context": *super::CONTEXT,
                "id": format!("{me}/answers/{now_ms}-{}", new_rid()),
                "type": "Accept",
                "actor": me,
                "to": others,
                "object": offer_id,
            });
            for o in &others {
                let _ = deliver_to_actor(state, base, slug, o, ans.clone()).await;
            }
            let (done, refused, _) = maybe_commit_offer(state, base, slug, &offer_id).await;
            if let Some(ref_reason) = refused {
                let family: Vec<String> = others.iter().filter(|u| *u != &cand).cloned().collect();
                if !family.is_empty() {
                    let msg = json!({
                        "@context": *super::CONTEXT,
                        "id": format!("{me}/answers/{now_ms}-{}", new_rid()),
                        "type": "Reject",
                        "actor": me,
                        "to": family,
                        "object": offer_id,
                        "shaer:notATeapot": true,
                    });
                    for u in family {
                        let _ = deliver_to_actor(state, base, slug, &u, msg.clone()).await;
                    }
                }
                if others.iter().any(|u| u == &cand) {
                    let msg = json!({
                        "@context": *super::CONTEXT,
                        "id": format!("{me}/answers/{now_ms}-{}", new_rid()),
                        "type": "Reject",
                        "actor": me,
                        "to": [cand],
                        "object": offer_id,
                    });
                    let _ = deliver_to_actor(state, base, slug, &cand, msg).await;
                }
                return Some((202, json!({ "ok": true, "id": offer_id, "url": offer_id, "committed": false, "refused": ref_reason })));
            }
            let sl = slug.to_owned();
            let oid_s = offer_id.clone();
            let ready = state
                .db
                .run(move |conn| {
                    let o = conn
                        .query_row("SELECT * FROM ap_guardian_offers WHERE slug = ? AND offer_id = ?", params![sl, oid_s], JsRow::from_row)
                        .optional()?;
                    Ok(o.is_some_and(|row| offers_ready(conn, &row)))
                })
                .await
                .unwrap_or(false);
            Some((202, json!({ "ok": true, "id": offer_id, "url": offer_id, "committed": done, "readyToCommit": ready })))
        }
        Err(_) => Some((500, json!({ "error": "ingest_error" }))),
    }
}

/// `wardGuardianStatuses(wardUri)` uit `queues.js` (voor Guardian-dashboard).
pub fn ward_guardian_statuses(conn: &Connection, base: &str, ward_uri: &str, now_ms: i64) -> Option<Vec<Value>> {
    let ward_slug = local_slug_of(conn, base, ward_uri)?;
    let rows = list_guardians(conn, &ward_slug);
    let statuses = guardians_collection(conn, "", &ward_slug, now_ms);
    let status_map: HashMap<&str, &Value> = statuses
        .get("orderedItems")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("id").and_then(Value::as_str).map(|id| (id, v)))
                .collect()
        })
        .unwrap_or_default();
    Some(
        rows.into_iter()
            .map(|(uri, handle)| {
                let st = status_map.get(uri.as_str()).copied();
                json!({
                    "uri": uri,
                    "handle": handle,
                    "availability": st.and_then(|v| v.get("shaer:availability")).and_then(Value::as_str).unwrap_or("active"),
                    "awayUntil": st.and_then(|v| v.get("shaer:awayUntil")).cloned().unwrap_or(Value::Null),
                    "lapse": st.and_then(|v| v.get("shaer:lapse")).cloned().unwrap_or(Value::Null),
                })
            })
            .collect(),
    )
}

/// `gated.listSent(guardianSlug, wardUri)` + `sentStatus` voor het Guardian-paneel.
pub fn list_gated_sent(conn: &Connection, guardian_slug: &str, ward_uri: &str, now_ms: i64) -> Vec<Value> {
    let Ok(mut st) = conn.prepare(
        "SELECT feature, value, status, created_at FROM ap_gated_sent
         WHERE guardian_slug = ? AND ward_uri = ? GROUP BY feature HAVING MAX(created_at) ORDER BY created_at DESC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = st.query_map(params![guardian_slug, ward_uri], JsRow::from_row) else {
        return Vec::new();
    };
    rows.flatten()
        .map(|r| {
            let status = match r.str("status").as_deref() {
                Some("accepted") => "accepted",
                Some("rejected") => "rejected",
                _ => {
                    let expired = r
                        .str("created_at")
                        .as_deref()
                        .and_then(js::db_date_parse)
                        .is_some_and(|ts| now_ms - ts.as_millisecond() >= GATED_WINDOW_MS);
                    if expired { "expired" } else { "open" }
                }
            };
            json!({
                "feature": r.str("feature").unwrap_or_default(),
                "value": r.truthy("value"),
                "created": super::music::sql_json(r.value("created_at")),
                "status": status,
            })
        })
        .collect()
}

/// `gated.listGatedReviews(guardianSlug)` + `gateConsequence` + `decisive`.
pub fn list_gated_reviews(conn: &Connection, guardian_slug: &str) -> Vec<Value> {
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_gated_reviews WHERE guardian_slug = ? ORDER BY created_at DESC") else {
        return Vec::new();
    };
    let Ok(rows) = st.query_map([guardian_slug], JsRow::from_row) else {
        return Vec::new();
    };
    rows.flatten()
        .map(|r| {
            let feature = r.str("feature").unwrap_or_default();
            let value = r.truthy("value");
            let consequence = if value {
                let c = if feature == "shaer:independence" {
                    "irreversible"
                } else if feature.starts_with("shaer:") {
                    // Onbekende of bekende omkeerbare poorten: vergelijk GATE_CATALOGUE.
                    if matches!(
                        feature.as_str(),
                        "shaer:externalEmbeds"
                            | "shaer:externalPlayback"
                            | "shaer:externalThreads"
                            | "shaer:images"
                            | "shaer:messages"
                            | "shaer:compose"
                            | "shaer:replies"
                            | "shaer:music"
                            | "shaer:video"
                            | "shaer:quoteCards"
                            | "shaer:customEmoji"
                            | "shaer:accountMove"
                            | "shaer:accountDelete"
                            | "shaer:follows"
                            | "shaer:following"
                            | "shaer:publicProfile"
                    ) {
                        "reversible"
                    } else {
                        "unknown"
                    }
                } else {
                    "unknown"
                };
                Value::String(c.to_owned())
            } else {
                Value::Null
            };
            let decisive = r.int("decisive").is_none_or(|d| d != 0);
            json!({
                "id": super::music::sql_json(r.value("id")),
                "ward": super::music::sql_json(r.value("ward_uri")),
                "proposer": super::music::sql_json(r.value("proposer")),
                "feature": feature,
                "value": value,
                "consequence": consequence,
                "decisive": decisive,
            })
        })
        .collect()
}

pub fn get_gated_review(conn: &Connection, guardian_slug: &str, id: &str) -> Option<JsRow> {
    conn.query_row("SELECT * FROM ap_gated_reviews WHERE guardian_slug = ? AND id = ?", params![guardian_slug, id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()
}

pub fn remove_gated_review(conn: &Connection, guardian_slug: &str, id: &str) {
    let _ = conn.execute("DELETE FROM ap_gated_reviews WHERE guardian_slug = ? AND id = ?", params![guardian_slug, id]);
}

/// `listGuardianEvents(slug, limit = 50)` voor `/guardian/api/events`.
pub fn list_guardian_events(conn: &Connection, slug: &str, limit: usize) -> Vec<Value> {
    let items = log_collection(conn, "", slug);
    items
        .get("orderedItems")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(limit)
                .filter_map(|v| {
                    let id = v.get("id").and_then(Value::as_str).and_then(|s| s.rsplit('/').next()).and_then(|n| n.parse::<i64>().ok());
                    let mut m = Map::new();
                    if let Some(n) = id {
                        m.insert("id".into(), json!(n));
                    }
                    if let Some(k) = v.get("shaer:kind") {
                        m.insert("kind".into(), k.clone());
                    }
                    if let Some(p) = v.get("published") {
                        m.insert("created".into(), p.clone());
                    }
                    if let Some(obj) = v.as_object() {
                        for (k, val) in obj {
                            if let Some(stripped) = k.strip_prefix("shaer:")
                                && stripped != "kind"
                            {
                                m.insert(stripped.to_owned(), val.clone());
                            }
                        }
                    }
                    Some(Value::Object(m))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `helpItemsFor(slug, historyLimit = 50)` uit `queues.js`, met alle kolommen voor `renderNoteBody`.
pub fn help_items_for(conn: &Connection, slug: &str, history_limit: usize) -> Vec<(JsRow, Value)> {
    let mut rows: Vec<JsRow> = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT object_uri, note_url, actor_uri, actor_name, actor_handle, actor_icon, content, published, created_at,
                emoji_json, actor_emoji_json, media_json, quote_json, embed_json
         FROM ap_mentions WHERE slug = ? AND help_request = 1 ORDER BY created_at DESC",
    ) && let Ok(rs) = st.query_map([slug], JsRow::from_row)
    {
        rows = rs.flatten().collect();
    }
    let ward_set: HashSet<String> = list_wards(conn, slug).into_iter().collect();
    let uris: Vec<String> = rows.iter().filter_map(|r| r.str("object_uri")).collect();
    let mut state_rows: HashMap<String, Vec<JsRow>> = HashMap::new();
    if !uris.is_empty()
        && let Ok(mut st) = conn.prepare("SELECT * FROM ap_help_state WHERE note_uri IN (SELECT value FROM json_each(?)) ORDER BY created_at ASC")
        && let Ok(rs) = st.query_map([js::stringify(&json!(uris))], JsRow::from_row)
    {
        for r in rs.flatten() {
            if let Some(nu) = r.str("note_uri") {
                state_rows.entry(nu).or_default().push(r);
            }
        }
    }
    let mut open_items = Vec::new();
    let mut closed_items = Vec::new();
    for r in rows {
        let uri = r.str("object_uri").unwrap_or_default();
        let actor_uri = r.str("actor_uri").unwrap_or_default();
        let still_ward = ward_set.contains(&actor_uri);
        let hs = state_rows.get(&uri).map(Vec::as_slice).unwrap_or(&[]);
        let pickups: Vec<&JsRow> = hs.iter().filter(|x| x.str("kind").as_deref() == Some("pickup")).collect();
        let done = hs.iter().find(|x| x.str("kind").as_deref() == Some("handled"));
        let oldest_pickup_ms = pickups
            .iter()
            .filter_map(|x| x.str("created_at").as_deref().and_then(js::db_date_parse).map(|t| t.as_millisecond()))
            .min();
        let open = still_ward && done.is_none();
        let picked: Vec<Value> = pickups
            .iter()
            .map(|p| json!({
                "guardian": super::music::sql_json(p.value("guardian_uri")),
                "handle": super::music::sql_json(p.value("guardian_handle")),
                "at": super::music::sql_json(p.value("created_at")),
            }))
            .collect();
        let handled = done.map(|d| {
            json!({
                "guardian": super::music::sql_json(d.value("guardian_uri")),
                "handle": super::music::sql_json(d.value("guardian_handle")),
                "at": super::music::sql_json(d.value("created_at")),
            })
        });
        let oldest_iso = if done.is_none() {
            oldest_pickup_ms.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok().and_then(js::iso))
        } else {
            None
        };
        let mut st_map = Map::new();
        st_map.insert("pickedUpBy".into(), json!(picked));
        st_map.insert("handled".into(), json!(handled));
        st_map.insert("oldestPickupAt".into(), json!(oldest_iso));
        st_map.insert("open".into(), json!(open));
        if !still_ward {
            st_map.insert("formerWard".into(), json!(true));
        }
        let state = Value::Object(st_map);
        if open {
            open_items.push((r, state));
        } else if closed_items.len() < history_limit {
            closed_items.push((r, state));
        }
    }
    open_items.extend(closed_items);
    open_items
}

/// `endGuardianship(site, wardUri)` uit `handshake.js` (voor `/guardian/wards/remove`).
pub async fn end_guardianship(state: &FederationState, base: &str, slug: &str, ward_uri: &str) -> (u16, Value) {
    let sl = slug.to_owned();
    let w_s = ward_uri.to_owned();
    let has_rel = state
        .db
        .run(move |conn| Ok(get_relation(conn, &sl, "guardian", &w_s)))
        .await
        .unwrap_or(false);
    if !has_rel {
        return (404, json!({ "error": "not_my_ward" }));
    }
    let me = actor_id(base, slug);
    let set = existing_guardians_of(state, base, ward_uri).await;
    let others: Vec<String> = set.iter().filter(|g| *g != &me).cloned().collect();
    if !set.is_empty() && others.is_empty() {
        return (409, json!({ "error": "would_emancipate" }));
    }
    let mut recips = vec![ward_uri.to_owned()];
    recips.extend(others.iter().cloned());
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let undo_act = json!({
        "@context": *super::CONTEXT,
        "id": format!("{me}/undo/{now_ms}-{}", new_rid()),
        "type": "Undo",
        "actor": me,
        "to": recips,
        "object": { "type": "Relationship", "subject": ward_uri, "relationship": GUARDIAN_RELATIONSHIP_COMPACT, "object": me },
    });
    let mut delivered = 0usize;
    for r in &recips {
        if r != &me && deliver_to_actor(state, base, slug, r, undo_act.clone()).await {
            delivered += 1;
        }
    }
    let sl = slug.to_owned();
    let w_s = ward_uri.to_owned();
    let b_s = base.to_owned();
    let me_s = me.clone();
    let _ = state
        .db
        .run(move |conn| {
            conn.execute("DELETE FROM ap_guardianships WHERE slug = ? AND role = 'guardian' AND other_uri = ?", params![sl, w_s])?;
            if let Some(ws) = local_slug_of(conn, &b_s, &w_s) {
                drop_guardian_from_ward(conn, &ws, &me_s);
            }
            let _ = conn.execute(
                "INSERT INTO ap_guardian_events (slug, kind, payload, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)",
                params![sl, "guardianship_ended", js::stringify(&json!({ "ward": w_s, "delivered": delivered }))],
            );
            Ok(())
        })
        .await;
    (202, json!({ "ok": true, "delivered": delivered, "guardiansLeft": others.len() }))
}

