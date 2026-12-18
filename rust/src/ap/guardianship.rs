//! Guardianship (FEP-633c), verzoeken en Playtime-deuren bij binnenkomst
//! (`services/guardianship/*`, `services/door.js`, `services/door-watch.js`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use axum::http::Method;
use axum::http::header::ACCEPT;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::actor::{derive_handle, get_or_create_keys, list_guardians as list_guardian_uris};
use super::actor_id;
use super::delivery::deliver_now_or_queue;
use super::timeline::{first_type, id_of, local_slug_of};
use super::transport::{fetch_actor, safe_fetch};
use crate::app::AppState;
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

#[derive(Default)]
pub struct DoorMemory {
    version: HashMap<String, u64>,
    open: HashMap<String, HashMap<String, (String, i64)>>,
    own: HashMap<String, (String, i64)>,
    ward_guardians_cache: HashMap<String, (i64, Vec<String>)>,
}

#[derive(Default)]
pub struct DoorState {
    mem: Mutex<DoorMemory>,
}

impl DoorState {
    pub fn mark_door(&self, slug: &str, door_id: &str, friend: &str, is_open: bool, since: i64) -> bool {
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
        }
        changed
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

pub async fn door_handle_answer(state: &AppState, act: &Value, signer: &str) -> bool {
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
    if follow.str("status").as_deref() != Some("pending") {
        return ("gone", Some(follow));
    }
    let dec = if decision == "reject" { "reject" } else { "approve" };
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_pending_follow_approvals (follow_id, guardian_uri, decision, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)",
        params![id, guardian_uri, dec],
    );
    let mut rejected = false;
    let mut approvers = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT guardian_uri, decision FROM ap_pending_follow_approvals WHERE follow_id = ?")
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
        let _ = conn.execute("UPDATE ap_pending_follows SET status = 'denied' WHERE id = ?", [id]);
        return ("rejected", Some(follow));
    }
    let valid_g: HashSet<&str> = guardians.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let count = approvers.iter().filter(|a| valid_g.contains(a.as_str())).count();
    if count >= follow_threshold(valid_g.len()) {
        let _ = conn.execute("UPDATE ap_pending_follows SET status = 'accepted' WHERE id = ?", [id]);
        return ("approved", Some(follow));
    }
    ("waiting", Some(follow))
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

fn parse_gated_setting(o: &Value) -> Option<(String, String, bool)> {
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

pub fn gated_progress(conn: &Connection, slug: &str, feature: &str) -> (usize, usize) {
    let votes: i64 = conn
        .query_row("SELECT COUNT(*) FROM ap_gated_votes WHERE slug = ? AND feature = ?", params![slug, feature], |r| r.get(0))
        .unwrap_or(0);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let all = list_guardian_uris(conn, slug).unwrap_or_default();
    let guardians = available_set(conn, slug, &all, now_ms);
    (votes as usize, gated_threshold(guardians.len()))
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

pub async fn existing_guardians_of(state: &AppState, base: &str, ward_uri: &str) -> Vec<String> {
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

pub async fn is_guardian_of_ward(state: &AppState, base: &str, actor_uri: &str, ward_uri: &str) -> bool {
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

pub async fn deliver_to_actor(state: &AppState, base: &str, slug: &str, actor_uri: &str, activity: Value) -> bool {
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

async fn candidate_fitness(state: &AppState, base: &str, candidate_uri: &str) -> &'static str {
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
pub async fn handle_guardianship_inbox(state: &AppState, base: &str, slug: &str, act: &Value) -> bool {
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
                        let (votes, need) = gated_progress(conn, &slug_s, &feat_s);
                        if st != "open" {
                            let _ = conn.execute("DELETE FROM ap_gated_reviews WHERE id = ?", [&offer_s]);
                        }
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
                    let (votes, need) = gated_progress(conn, &slug_s, &feat_s);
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
