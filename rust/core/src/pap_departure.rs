//! Je account opheffen in PAP (`services/PapDeparture.js`, `shaer-5k8g`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use url::Url;

use crate::ap::actor::{ActorEnv, build_actor, get_or_create_keys, list_guardians};
use crate::ap::delivery::{enqueue_delivery, process_delivery_queue};
use crate::ap::forget::forget_actor;
use crate::ap::guardianship::{end_guardianship, list_wards, list_wards_with_handles, ward_gate_allowed};
use crate::ap::transport::fetch_actor;
use crate::ap::{CONTEXT, PUBLIC, actor_id};
use crate::app::AppState;
use crate::config::Config;
use crate::http::request::url_host;
use crate::i18n::t;
use crate::pap::{account_visibility_changed, pap_media_held_by, record_pap_audit};
use crate::row::JsRow;
use crate::session::end_sessions_of;
use crate::thumbnails::THUMB_SIZES;
use crate::{archive_export, js, mail};

pub const CLOSING_DAYS: i64 = 14;
pub const DELETE_GATE: &str = "shaer:accountDelete";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn sites_of(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<JsRow>> {
    let mut stmt = conn.prepare("SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at")?;
    let rows = stmt.query_map([user_id], JsRow::from_row)?;
    rows.collect()
}

/// `deletionBlocked(userId)` uit `services/PapDeparture.js`.
pub fn deletion_blocked(conn: &Connection, user_id: &str) -> rusqlite::Result<Option<&'static str>> {
    let role: Option<String> = conn.query_row("SELECT role FROM users WHERE id = ?", [user_id], |r| r.get(0)).optional()?;
    if role.as_deref() == Some("god") {
        return Ok(Some("administrator"));
    }
    for site in sites_of(conn, user_id)? {
        let slug = site.str("slug").unwrap_or_default();
        let has_guards = !list_guardians(conn, &slug)?.is_empty();
        if !ward_gate_allowed(site.value("gate_account_delete").as_i64_or(), has_guards) {
            return Ok(Some("guardians"));
        }
    }
    Ok(None)
}

trait OptI64 {
    fn as_i64_or(&self) -> Option<i64>;
}
impl OptI64 for rusqlite::types::Value {
    fn as_i64_or(&self) -> Option<i64> {
        match self {
            rusqlite::types::Value::Integer(n) => Some(*n),
            rusqlite::types::Value::Real(n) => Some(*n as i64),
            _ => None,
        }
    }
}

/// `wardsOf(userId)` uit `services/PapDeparture.js`.
pub fn wards_of(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut out = Vec::new();
    for s in sites_of(conn, user_id)? {
        let slug = s.str("slug").unwrap_or_default();
        for (uri, handle, _) in list_wards_with_handles(conn, &slug) {
            out.push(handle.filter(|h| !h.is_empty()).unwrap_or(uri));
        }
    }
    Ok(out)
}

/// `closingOf(userId)` uit `services/PapDeparture.js`.
pub fn closing_of(conn: &Connection, user_id: &str) -> rusqlite::Result<Option<(String, String)>> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row("SELECT pap_closing_at, pap_delete_at FROM users WHERE id = ?", [user_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(row.and_then(|(c, d)| Some((c.filter(|s| !s.is_empty())?, d.unwrap_or_default()))))
}

pub enum ReqDelOutcome {
    Ok { delete_at: String },
    Error(&'static str),
}

/// `requestDeletion(userId, { keepSid })` uit `services/PapDeparture.js`.
pub fn request_deletion(conn: &Connection, user_id: &str, keep_sid: Option<&str>) -> rusqlite::Result<ReqDelOutcome> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<String>, Option<String>)> = tx
        .query_row("SELECT username, pap_suspended_at, pap_closing_at FROM users WHERE id = ?", [user_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((username, susp, closing)) = row else {
        return Ok(ReqDelOutcome::Error("unknown"));
    };
    if closing.as_deref().is_some_and(|s| !s.is_empty()) {
        return Ok(ReqDelOutcome::Error("already"));
    }
    if susp.as_deref().is_some_and(|s| !s.is_empty()) {
        return Ok(ReqDelOutcome::Error("suspended"));
    }
    if let Some(blocked) = deletion_blocked(&tx, user_id)? {
        return Ok(ReqDelOutcome::Error(blocked));
    }
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let now_iso = jiff::Timestamp::from_millisecond(now_ms).ok().and_then(js::iso).unwrap_or_default();
    let del_iso = jiff::Timestamp::from_millisecond(now_ms + CLOSING_DAYS * DAY_MS)
        .ok()
        .and_then(js::iso)
        .unwrap_or_default();
    tx.execute(
        "UPDATE users SET pap_closing_at = ?, pap_delete_at = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        params![now_iso, del_iso, user_id],
    )?;
    end_sessions_of(&tx, user_id, keep_sid)?;
    tx.execute("DELETE FROM push_subscriptions WHERE user_id = ?", [user_id])?;
    account_visibility_changed(&tx)?;
    record_pap_audit(&tx, user_id, "account.closing", user_id, &username, None, None)?;
    tx.commit()?;
    Ok(ReqDelOutcome::Ok { delete_at: del_iso })
}

/// `cancelDeletion(userId)` uit `services/PapDeparture.js`.
pub fn cancel_deletion(conn: &Connection, user_id: &str) -> rusqlite::Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<String>, Option<String>)> = tx
        .query_row("SELECT username, pap_closing_at, pap_delete_at FROM users WHERE id = ?", [user_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((username, closing, delete_at)) = row else {
        return Ok(false);
    };
    if closing.as_deref().is_none_or(str::is_empty) {
        return Ok(false);
    }
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let due_ms = delete_at.as_deref().and_then(js::date_parse).map(|t| t.as_millisecond()).unwrap_or(0);
    if due_ms <= now_ms {
        return Ok(false);
    }
    tx.execute(
        "UPDATE users SET pap_closing_at = NULL, pap_delete_at = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        [user_id],
    )?;
    account_visibility_changed(&tx)?;
    record_pap_audit(&tx, user_id, "account.closing.cancelled", user_id, &username, None, None)?;
    tx.commit()?;
    Ok(true)
}

const SLUG_TABLES: [(&str, &str); 37] = [
    ("ap_attention_requests", "ward_slug"),
    ("ap_blocks", "slug"),
    ("ap_delivery", "slug"),
    ("ap_door_follows", "slug"),
    ("ap_door_subscribers", "slug"),
    ("ap_follow_reviews", "guardian_slug"),
    ("ap_followers", "slug"),
    ("ap_following", "slug"),
    ("ap_gate_requests", "slug"),
    ("ap_gated_offers", "slug"),
    ("ap_gated_reviews", "guardian_slug"),
    ("ap_gated_sent", "guardian_slug"),
    ("ap_gated_votes", "slug"),
    ("ap_guardian_attention", "ward_slug"),
    ("ap_guardian_events", "slug"),
    ("ap_guardian_offer_accepts", "slug"),
    ("ap_guardian_offers", "slug"),
    ("ap_guardianships", "slug"),
    ("ap_lapses", "ward_slug"),
    ("ap_library_followers", "slug"),
    ("ap_mentions", "slug"),
    ("ap_migration", "slug"),
    ("ap_moves", "slug"),
    ("ap_my_reactions", "site_slug"),
    ("ap_sent_reactions", "site_slug"),
    ("ap_outbox", "site_slug"),
    ("ap_pending_follows", "ward_slug"),
    ("ap_pending_outgoing_follows", "ward_slug"),
    ("ap_read_markers", "slug"),
    ("ap_reports", "slug"),
    ("ap_thread_read_markers", "slug"),
    ("ap_timeline", "slug"),
    ("identity_proof_clients", "slug"),
    ("oauth_codes", "site_slug"),
    ("oauth_tokens", "site_slug"),
    ("pap_moderation_actions", "slug"),
    ("ap_feed_state", "slug"),
];

const POST_TABLES: [(&str, &str); 5] = [
    ("ap_interactions", "post_id"),
    ("ap_rejected_objects", "post_id"),
    ("comments", "post_id"),
    ("poll_votes", "post_id"),
    ("posts_fts", "post_id"),
];

const SITE_TABLES: [(&str, &str); 16] = [
    ("audio_tracks", "site_id"),
    ("conversations", "site_id"),
    ("link_clicks", "site_id"),
    ("media", "site_id"),
    ("newsletters", "site_id"),
    ("paid_entitlements", "site_id"),
    ("paid_patreon", "site_id"),
    ("playlists", "site_id"),
    ("posts", "site_id"),
    ("shows", "site_id"),
    ("site_members", "site_id"),
    ("stat_daily", "site_id"),
    ("stat_referrer", "site_id"),
    ("stat_visitor_day", "site_id"),
    ("subscribers", "site_id"),
    // Alleen uit de webeditor, en die heeft een PAP niet: geen bestanden.
    ("videos", "site_id"),
];

const USER_TABLES: [(&str, &str); 13] = [
    ("comments", "author_id"),
    ("messages", "author_id"),
    ("conversations", "user_a_id"),
    ("conversations", "user_b_id"),
    ("notifications", "user_id"),
    ("oauth_codes", "user_id"),
    ("oauth_tokens", "user_id"),
    ("pap_media_owners", "user_id"),
    ("posts", "author_id"),
    ("push_subscriptions", "user_id"),
    ("site_members", "user_id"),
    ("account_app_use", "user_id"),
    ("videos", "user_id"),
];

fn files_of(conn: &Connection, cfg: &Config, user_id: &str, sites: &[JsRow]) -> (Vec<String>, Vec<String>) {
    let mut media = HashSet::new();
    if let Ok(mut st) = conn.prepare("SELECT path FROM pap_media_owners WHERE user_id = ?") {
        let paths: Vec<String> = st.query_map([user_id], |r| r.get(0)).map(|rs| rs.filter_map(Result::ok).collect()).unwrap_or_default();
        for file in paths {
            if let Some(holder) = pap_media_held_by(conn, &file, user_id) {
                let _ = conn.execute("UPDATE pap_media_owners SET user_id = ? WHERE path = ?", params![holder, file]);
            } else {
                media.insert(file);
            }
        }
    }
    let mut photos = vec![
        conn.query_row("SELECT avatar_url FROM users WHERE id = ?", [user_id], |r| r.get::<_, Option<String>>(0))
            .ok()
            .flatten(),
    ];
    for s in sites {
        photos.push(s.or("profile_photo"));
    }
    for url in photos.into_iter().flatten() {
        let Some(file) = url.strip_prefix("/media/") else { continue };
        if !url.starts_with("/media/avatars/") {
            continue;
        }
        let shared = conn
            .query_row(
                "SELECT 1 WHERE EXISTS (SELECT 1 FROM pap_media_owners WHERE path = :file AND user_id <> :uid)
                   OR EXISTS (SELECT 1 FROM sites WHERE profile_photo = :url AND owner_id <> :uid)
                   OR EXISTS (SELECT 1 FROM users WHERE avatar_url = :url AND id <> :uid)",
                rusqlite::named_params! { ":file": file, ":url": url, ":uid": user_id },
                |_| Ok(()),
            )
            .is_ok();
        if !shared {
            media.insert(file.to_owned());
        }
    }
    let audio_root = std::path::absolute(&cfg.audio_path).unwrap_or_else(|_| cfg.audio_path.clone());
    let mut audio = Vec::new();
    for s in sites {
        if let Ok(mut st) = conn.prepare("SELECT storage_path FROM media WHERE site_id = ?") {
            let paths: Vec<String> = st
                .query_map([s.str("id").unwrap_or_default()], |r| r.get::<_, Option<String>>(0))
                .map(|rs| rs.filter_map(Result::ok).flatten().collect())
                .unwrap_or_default();
            for sp in paths {
                if let Some(p) = archive_export::resolve_audio_path(&cfg.audio_path, &sp)
                    && p.starts_with(&audio_root)
                {
                    audio.push(p.to_string_lossy().into_owned());
                }
            }
        }
    }
    (media.into_iter().collect(), audio)
}

fn host_of(url: &str) -> Option<String> {
    Url::parse(url).ok().map(|u| url_host(&u)).filter(|h| !h.is_empty())
}

struct ServerKnow {
    inboxes: Vec<String>,
    held: HashSet<String>,
}

async fn servers_knowing(state: &AppState, base: &str, site: &JsRow) -> ServerKnow {
    let slug = site.str("slug").unwrap_or_default();
    let own = format!("{}/", base.trim_end_matches('/'));
    let (inboxes_raw, people_raw, held) = state
        .db
        .run({
            let sl = slug.clone();
            let own_s = own.clone();
            move |conn| {
                let mut inboxes = HashSet::new();
                for tbl in ["ap_followers", "ap_library_followers"] {
                    if let Ok(mut st) = conn.prepare(&format!("SELECT inbox, shared_inbox FROM {tbl} WHERE slug = ?")) {
                        let rs = st.query_map([&sl], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))?;
                        for (ib, sh) in rs.filter_map(Result::ok) {
                            if let Some(x) = sh.filter(|s| !s.is_empty()).or(ib).filter(|s| !s.is_empty()) {
                                inboxes.insert(x);
                            }
                        }
                    }
                }
                if let Ok(mut st) = conn.prepare("SELECT inbox FROM ap_following WHERE slug = ?") {
                    for ib in st.query_map([&sl], |r| r.get::<_, Option<String>>(0))?.filter_map(Result::ok).flatten() {
                        if !ib.is_empty() {
                            inboxes.insert(ib);
                        }
                    }
                }
                let mut people = HashSet::new();
                if let Ok(mut st) = conn.prepare("SELECT other_uri FROM ap_guardianships WHERE slug = ?") {
                    for u in st.query_map([&sl], |r| r.get::<_, String>(0))?.filter_map(Result::ok) {
                        people.insert(u);
                    }
                }
                let mut held = HashSet::new();
                if let Ok(mut st) = conn.prepare("SELECT reached, to_actor, to_actors, visibility FROM ap_outbox WHERE site_slug = ?") {
                    let rs = st.query_map([&sl], |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    })?;
                    for (reached, ta, tas, vis) in rs.filter_map(Result::ok) {
                        if let Some(arr) = reached.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()) {
                            for ib in arr {
                                inboxes.insert(ib);
                            }
                        }
                        let mut to = Vec::new();
                        if let Some(x) = ta.filter(|s| !s.is_empty()) {
                            to.push(x);
                        }
                        if let Some(arr) = tas.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()) {
                            to.extend(arr.into_iter().filter(|s| !s.is_empty()));
                        }
                        for u in &to {
                            people.insert(u.clone());
                        }
                        if vis.as_deref() == Some("direct") {
                            for u in &to {
                                if !u.starts_with(&own_s)
                                    && let Some(h) = host_of(u)
                                {
                                    held.insert(h);
                                }
                            }
                        }
                    }
                }
                Ok((inboxes, people, held))
            }
        })
        .await
        .unwrap_or_default();

    let mut elsewhere: Vec<String> = inboxes_raw
        .into_iter()
        .filter(|ib| host_of(ib).is_some() && !ib.starts_with(&own))
        .collect();
    let mut covered: HashSet<String> = elsewhere.iter().filter_map(|ib| host_of(ib)).collect();
    for uri in people_raw {
        let Some(host) = host_of(&uri) else { continue };
        if covered.contains(&host) || uri.starts_with(&own) {
            continue;
        }
        covered.insert(host);
        if let Some(actor) = fetch_actor(state, base, &uri, std::slice::from_ref(&slug), "departure").await {
            let inbox = actor
                .get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| actor.get("inbox").and_then(Value::as_str).filter(|s| !s.is_empty()));
            if let Some(ib) = inbox {
                elsewhere.push(ib.to_owned());
            }
        }
    }
    ServerKnow { inboxes: elsewhere, held }
}

fn farewell(conn: &Connection, cfg: &Config, base: &str, site: &JsRow, known: &ServerKnow) -> (bool, Vec<(String, Value)>) {
    let slug = site.str("slug").unwrap_or_default();
    let site_id = site.str("id").unwrap_or_default();
    let me = actor_id(base, &slug);
    let note = |id: &str| format!("{base}/ap/notes/{}", js::encode_uri_component(id));
    let activity = |id: &str, fields: Value| -> Value {
        let mut m = fields.as_object().cloned().unwrap_or_default();
        m.insert("@context".into(), CONTEXT.clone());
        m.insert("id".into(), json!(format!("{me}#{id}")));
        m.insert("actor".into(), json!(me));
        Value::Object(m)
    };
    let stamp = jiff::Timestamp::now().as_millisecond();
    let gone = activity("delete", json!({ "type": "Delete", "to": [PUBLIC], "object": me }));
    let keeps = known.inboxes.iter().any(|ib| host_of(ib).is_some_and(|h| known.held.contains(&h)));
    if !keeps {
        return (keeps, known.inboxes.iter().map(|ib| (ib.clone(), gone.clone())).collect());
    }

    let themes = crate::themes::Themes::new(cfg.themes_dir.clone());
    let mut actor_obj = build_actor(conn, &ActorEnv { base, pap: cfg.pap, themes: &themes }, site).unwrap_or(Value::Null);
    if let Some(m) = actor_obj.as_object_mut() {
        m.insert("name".into(), json!(""));
        m.insert("summary".into(), json!(""));
    }
    let empty = activity(&format!("update-{stamp}"), json!({ "type": "Update", "to": [PUBLIC], "object": actor_obj }));

    let mut objects = Vec::new();
    for sql in [
        "SELECT id FROM posts WHERE site_id = ? AND COALESCE(ap_visibility, 'public') <> 'direct' AND status <> 'draft'",
        "SELECT id FROM ap_outbox WHERE site_slug = ? AND COALESCE(visibility, 'public') <> 'direct'",
    ] {
        let key = if sql.contains("posts") { &site_id } else { &slug };
        if let Ok(mut st) = conn.prepare(sql) {
            for id in st.query_map([key], |r| r.get::<_, String>(0)).into_iter().flatten().filter_map(Result::ok) {
                objects.push(activity(
                    &format!("delete-{id}"),
                    json!({ "type": "Delete", "to": [PUBLIC], "object": { "id": note(&id), "type": "Tombstone" } }),
                ));
            }
        }
    }

    let mut followers = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT actor_uri FROM ap_followers WHERE slug = ?") {
        for (n, uri) in st.query_map([&slug], |r| r.get::<_, String>(0)).into_iter().flatten().filter_map(Result::ok).enumerate() {
            followers.push((
                uri.clone(),
                activity(&format!("reject-{stamp}-{n}"), json!({ "type": "Reject", "to": [uri], "object": { "type": "Follow", "actor": uri, "object": me } })),
            ));
        }
    }
    let mut following = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT actor_uri, follow_id FROM ap_following WHERE slug = ?") {
        for (n, (uri, fid)) in st
            .query_map([&slug], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .enumerate()
        {
            let mut obj = json!({ "type": "Follow", "actor": me, "object": uri });
            if let Some(id) = fid.filter(|s| !s.is_empty()) {
                obj.as_object_mut().unwrap().insert("id".into(), json!(id));
            }
            following.push((uri.clone(), activity(&format!("undo-follow-{stamp}-{n}"), json!({ "type": "Undo", "to": [uri], "object": obj }))));
        }
    }

    let mut likes = Vec::new();
    let mut boosts = Vec::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT r.target_uri, r.kind, s.activity_id FROM ap_my_reactions r
         LEFT JOIN ap_sent_reactions s ON s.site_slug = r.site_slug AND s.target_uri = r.target_uri AND s.kind = r.kind
         WHERE r.site_slug = ?",
    ) {
        let rows: Vec<(String, String, Option<String>)> = st
            .query_map([&slug], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .collect();
        let make_undo = |ty: &str, uri: &str, sent_as: Option<&str>, n: usize| {
            let act_id = sent_as.filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| format!("{me}#{}-{n}", ty.to_ascii_lowercase()));
            activity(
                &format!("undo-{}-{stamp}-{n}", ty.to_ascii_lowercase()),
                json!({ "type": "Undo", "object": { "id": act_id, "type": ty, "actor": me, "object": uri } }),
            )
        };
        for (n, (uri, _kind, sent_as)) in rows.iter().filter(|r| r.1 == "like").enumerate() {
            likes.push((uri.clone(), make_undo("Like", uri, sent_as.as_deref(), n)));
        }
        for (n, (uri, _, sent_as)) in rows.iter().filter(|r| r.1 == "boost" && r.2.is_some()).enumerate() {
            boosts.push(make_undo("Announce", uri, sent_as.as_deref(), n));
        }
    }

    let mut queue = Vec::new();
    let mut told = HashSet::new();
    for inbox in &known.inboxes {
        let Some(host) = host_of(inbox) else { continue };
        if !known.held.contains(&host) {
            queue.push((inbox.clone(), gone.clone()));
            continue;
        }
        queue.push((inbox.clone(), empty.clone()));
        for a in &objects {
            queue.push((inbox.clone(), a.clone()));
        }
        if !told.insert(host.clone()) {
            continue;
        }
        for a in &boosts {
            queue.push((inbox.clone(), a.clone()));
        }
        for (uri, a) in followers.iter().chain(following.iter()).chain(likes.iter()) {
            if host_of(uri).as_deref() == Some(host.as_str()) {
                queue.push((inbox.clone(), a.clone()));
            }
        }
    }
    (keeps, queue)
}

fn erase(conn: &Connection, cfg: &Config, base: &str, user_id: &str, servers: &HashMap<String, ServerKnow>) -> rusqlite::Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<String>)> = tx
        .query_row("SELECT username, pap_closing_at FROM users WHERE id = ?", [user_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((username, closing)) = row else { return Ok(false) };
    if closing.as_deref().is_none_or(str::is_empty) {
        return Ok(false);
    }
    tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
    let sites = sites_of(&tx, user_id)?;
    let (media_files, audio_files) = files_of(&tx, cfg, user_id, &sites);
    record_pap_audit(&tx, user_id, "account.deleted", user_id, &username, None, None)?;

    let posts_sub = "SELECT id FROM posts WHERE author_id = :uid OR site_id IN (SELECT id FROM sites WHERE owner_id = :uid)";
    for (table, col) in POST_TABLES {
        if table == "comments" {
            tx.execute(
                &format!("UPDATE comments SET parent_comment_id = NULL WHERE parent_comment_id IN (SELECT id FROM comments WHERE author_id = :uid OR post_id IN ({posts_sub}))"),
                rusqlite::named_params! { ":uid": user_id },
            )?;
        }
        tx.execute(
            &format!("DELETE FROM {table} WHERE {col} IN ({posts_sub})"),
            rusqlite::named_params! { ":uid": user_id },
        )?;
    }
    tx.execute(
        "DELETE FROM messages WHERE conversation_id IN (SELECT id FROM conversations WHERE user_a_id = :uid OR user_b_id = :uid OR site_id IN (SELECT id FROM sites WHERE owner_id = :uid))",
        rusqlite::named_params! { ":uid": user_id },
    )?;

    for (idx, site) in sites.iter().enumerate() {
        let slug = site.str("slug").unwrap_or_default();
        let site_id = site.str("id").unwrap_or_default();
        let me = actor_id(base, &slug);
        let known = servers.get(&slug);
        let (keeps, queue) = match known {
            Some(k) => farewell(&tx, cfg, base, site, k),
            None => (false, Vec::new()),
        };
        tx.execute("DELETE FROM ap_pending_follow_approvals WHERE follow_id IN (SELECT id FROM ap_pending_follows WHERE ward_slug = ?)", [&slug])?;
        tx.execute("DELETE FROM ap_outgoing_follow_approvals WHERE follow_id IN (SELECT id FROM ap_pending_outgoing_follows WHERE ward_slug = ?)", [&slug])?;
        tx.execute(
            "DELETE FROM ap_my_reactions WHERE target_uri IN (
               SELECT ? || '/ap/notes/' || id FROM posts WHERE site_id = ?
               UNION SELECT ? || '/ap/notes/' || id FROM ap_outbox WHERE site_slug = ?)",
            params![base, site_id, base, slug],
        )?;
        for (table, col) in SITE_TABLES {
            tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?"), [&site_id])?;
        }
        for (table, col) in SLUG_TABLES {
            tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?"), [&slug])?;
        }
        tx.execute("DELETE FROM app_settings WHERE key = 'fedi_notif_seen:' || ?", [&slug])?;
        tx.execute("UPDATE sites SET parent_site_id = NULL WHERE parent_site_id = ?", [&site_id])?;
        tx.execute("DELETE FROM sites WHERE id = ?", [&site_id])?;
        forget_actor(&tx, &me);
        let files_json = if idx == 0 {
            json!({ "media": media_files, "audio": audio_files }).to_string()
        } else {
            "{}".into()
        };
        tx.execute(
            "INSERT INTO pap_departed (slug, files, held) VALUES (?, ?, ?)
             ON CONFLICT(slug) DO UPDATE SET deleted_at = CURRENT_TIMESTAMP, files = excluded.files, held = excluded.held",
            params![slug, files_json, i32::from(keeps)],
        )?;
        for (inbox, activity) in queue {
            enqueue_delivery(&tx, cfg, &slug, &inbox, &activity, false);
        }
    }

    for (table, col) in USER_TABLES {
        tx.execute(&format!("DELETE FROM {table} WHERE {col} = ?"), [user_id])?;
    }
    end_sessions_of(&tx, user_id, None)?;
    tx.execute("DELETE FROM users WHERE id = ?", [user_id])?;
    account_visibility_changed(&tx)?;

    let mut keys = vec![user_id.to_owned()];
    for s in &sites {
        if let Some(id) = s.or("id") {
            keys.push(id);
        }
        if let Some(sl) = s.or("slug") {
            keys.push(sl);
        }
    }
    for key in keys {
        tx.execute("DELETE FROM live_revisions WHERE substr(topic, -length(?) - 1) = ':' || ?", params![key, key])?;
    }
    // De korte gebeurtenissenlog (shaer-1lt4) noemt auteurs en object-ids, ook
    // in de Krant van anderen, en de DELETEs hierboven schreven er net nog bij.
    // Het zijn alleen hints: wie ze mist haalt zijn vak gewoon op. Dus alles weg.
    tx.execute("DELETE FROM live_events", [])?;
    tx.commit()?;
    Ok(true)
}

pub async fn remove_files(state: &AppState, slug: &str) {
    let sl = slug.to_owned();
    let files_raw: Option<String> = state
        .db
        .run(move |conn| {
            conn.query_row("SELECT files FROM pap_departed WHERE slug = ?", [&sl], |r| r.get(0)).optional().map(|x| x.flatten())
        })
        .await
        .ok()
        .flatten();
    let Some(raw) = files_raw else { return };
    let parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let root = std::path::absolute(&state.cfg.media_path).unwrap_or_else(|_| state.cfg.media_path.clone());
    let mut targets: Vec<PathBuf> = parsed
        .get("audio")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(PathBuf::from)
        .collect();
    for rel in parsed.get("media").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let joined = std::path::absolute(root.join(rel)).unwrap_or_else(|_| root.join(rel));
        if !joined.starts_with(&root) {
            continue;
        }
        targets.push(joined.clone());
        for ext in [".poster.jpg", ".poster.png"] {
            targets.push(PathBuf::from(format!("{}{ext}", joined.display())));
        }
        for w in THUMB_SIZES {
            let base_t = root.join(".thumbs").join(w.to_string()).join(rel);
            for ext in ["", ".poster.jpg", ".poster.png"] {
                targets.push(PathBuf::from(format!("{}{ext}.webp", base_t.display())));
            }
        }
    }
    let failed = tokio::task::spawn_blocking(move || {
        let mut errs = 0usize;
        for f in targets {
            if let Err(e) = std::fs::remove_file(&f)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                errs += 1;
            }
        }
        errs
    })
    .await
    .unwrap_or(1);
    if failed == 0 {
        let sl = slug.to_owned();
        let _ = state.db.run(move |conn| conn.execute("UPDATE pap_departed SET files = NULL WHERE slug = ?", [&sl]).map(|_| ())).await;
    }
}

async fn send_farewells(state: &AppState, slug: &str) {
    let mut stuck = 0usize;
    let count = |sl: String| {
        let st = state.clone();
        async move {
            st.db
                .run(move |conn| {
                    conn.query_row(
                        "SELECT COUNT(*) FROM ap_delivery WHERE slug = ? AND datetime(next_at) <= datetime('now')",
                        [&sl],
                        |r| r.get::<_, i64>(0).map(|n| n as usize),
                    )
                })
                .await
                .unwrap_or(0)
        }
    };
    let mut left = count(slug.to_owned()).await;
    while left > 0 && stuck < 5 {
        process_delivery_queue(state).await;
        let now = count(slug.to_owned()).await;
        stuck = if now < left { 0 } else { stuck + 1 };
        left = now;
        tokio::time::sleep(Duration::from_millis(if stuck > 0 { 1000 } else { 100 })).await;
    }
}

pub async fn mail_account_notice(state: &AppState, email: Option<&str>, lang: &str, what: &str, vars: &[(String, String)]) {
    let Some(to) = email.filter(|s| !s.is_empty()).map(str::to_owned) else { return };
    let smtp = state.cfg.smtp.clone();
    let Ok(cfg) = state.db.run(move |conn| mail::config(conn, &smtp)).await else { return };
    if !cfg.configured() {
        return;
    }
    let subject = t(lang, &format!("del.mail_{what}_subject"), vars);
    let text = t(lang, &format!("del.mail_{what}_text"), vars);
    let _ = mail::send(&cfg, mail::Mail { to: &to, subject: &subject, text: &text, html: "" }).await;
}

/// `deleteAccount(userId)` uit `services/PapDeparture.js`.
pub async fn delete_account(state: &AppState, base: &str, user_id: &str) -> Result<bool, String> {
    {
        let mut busy = state.departure_busy.lock().await;
        if busy.contains(user_id) {
            return Ok(false);
        }
        busy.insert(user_id.to_owned());
    }
    let res = delete_account_inner(state, base, user_id).await;
    state.departure_busy.lock().await.remove(user_id);
    res
}

async fn delete_account_inner(state: &AppState, base: &str, user_id: &str) -> Result<bool, String> {
    let uid = user_id.to_owned();
    let info: Option<(Option<String>, String, Vec<JsRow>)> = state
        .db
        .run(move |conn| {
            let user: Option<(Option<String>, Option<String>, Option<String>)> = conn
                .query_row("SELECT email, lang, pap_closing_at FROM users WHERE id = ?", [&uid], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            let Some((email, lang, closing)) = user else { return Ok(None) };
            if closing.as_deref().is_none_or(str::is_empty) {
                return Ok(None);
            }
            let now_iso = js::iso(jiff::Timestamp::now()).unwrap_or_default();
            conn.execute("UPDATE users SET pap_delete_at = ? WHERE id = ?", params![now_iso, uid])?;
            let sites = sites_of(conn, &uid)?;
            Ok(Some((email, lang.unwrap_or_else(|| "en".into()), sites)))
        })
        .await
        .map_err(|e| e.to_string())?;
    let Some((email, lang, sites)) = info else { return Ok(false) };

    let mut servers = HashMap::new();
    for s in &sites {
        let sl = s.str("slug").unwrap_or_default();
        let st = state.clone();
        let sl_c = sl.clone();
        let _ = st.db.run(move |conn| get_or_create_keys(conn, &sl_c).map(|_| ())).await;
        servers.insert(sl.clone(), servers_knowing(state, base, s).await);
        let st = state.clone();
        let sl_c = sl.clone();
        let wards = st.db.run(move |conn| Ok(list_wards(conn, &sl_c))).await.unwrap_or_default();
        for uri in wards {
            let _ = end_guardianship(state, base, &sl, &uri).await;
        }
    }

    let uid = user_id.to_owned();
    let base_s = base.to_owned();
    let cfg = state.cfg.clone();
    let erased = state
        .db
        .run(move |conn| erase(conn, &cfg, &base_s, &uid, &servers))
        .await
        .map_err(|e| e.to_string())?;
    if !erased {
        return Ok(false);
    }

    for s in &sites {
        let sl = s.str("slug").unwrap_or_default();
        remove_files(state, &sl).await;
        let st = state.clone();
        tokio::spawn(async move { send_farewells(&st, &sl).await });
    }
    let host = Path::new(base);
    let _ = host;
    let url_host_str = Url::parse(base).ok().map(|u| url_host(&u)).unwrap_or_default();
    let names = sites
        .iter()
        .filter_map(|s| s.or("slug"))
        .map(|sl| format!("@{sl}@{url_host_str}"))
        .collect::<Vec<_>>()
        .join(", ");
    mail_account_notice(state, email.as_deref(), &lang, "deleted", &[("name".into(), names)]).await;
    Ok(true)
}
