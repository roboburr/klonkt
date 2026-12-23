//! PAP-beheer, audit, moderatie, opslag en gemeenschapsinfo:
//! `PapAccounts.js`, `PapAudit.js`, `PapActivity.js`, `PapModeration.js`,
//! `PapStorage.js`, `PapCommunity.js` en `PostDeletion.js`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use url::Url;

use crate::ap::delivery::canonical_local_note_id;
use crate::ap::music::iso_sql;
use crate::ap::note::note_audience;
use crate::ap::publish::{deliver_delete, deliver_update};
use crate::ap::signers::may_read_note;
use crate::app::AppState;
use crate::config::Config;
use crate::db::DbError;
use crate::html_sanitize::sanitize;
use crate::password::hash_sync;
use crate::render::row_object;
use crate::row::JsRow;
use crate::{js, random, settings};

// ── Audit (PapAudit.js) ───────────────────────────────────────────────────────

pub fn audit_action_labels() -> Value {
    json!({
        "account.created": "Account created",
        "account.enrolled": "Account enrolled",
        "account.approved": "Account approved",
        "account.rejected": "Account rejected",
        "account.suspended": "Account suspended",
        "account.restored": "Account restored",
        "account.closing": "Account deletion requested",
        "account.closing.cancelled": "Account deletion cancelled",
        "account.deleted": "Account deleted",
        "account.moderator.granted": "Post moderator access granted",
        "account.moderator.revoked": "Post moderator access revoked",
        "moderation.report.reviewed": "Report marked reviewed",
        "moderation.report.reopened": "Report reopened",
        "moderation.post.warning": "Content warning applied",
        "moderation.post.hide": "Post hidden",
        "moderation.post.delete": "Post deleted",
    })
}

/// `recordPapAudit(...)` uit `services/PapAudit.js`.
pub fn record_pap_audit(
    conn: &Connection,
    actor_id: &str,
    action: &str,
    target_id: &str,
    target_name: &str,
    report_id: Option<i64>,
    moderation_action_id: Option<i64>,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO pap_audit_events (actor_id, actor_name, action, target_id, target_name, report_id, moderation_action_id)
         VALUES (?, (SELECT username FROM users WHERE id = ?), ?, ?, ?, ?, ?)",
        params![actor_id, actor_id, action, target_id, target_name, report_id, moderation_action_id],
    )?;
    Ok(())
}

/// `readPapAudit({ category, before }, account)` uit `services/PapAudit.js`.
pub fn read_pap_audit(
    conn: &Connection,
    category: &str,
    before: &str,
    account: Option<&str>,
) -> rusqlite::Result<Option<Map<String, Value>>> {
    if !matches!(category, "" | "account" | "moderation") {
        return Ok(None);
    }
    if !before.is_empty() && !before.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let cursor: Option<i64> = if before.is_empty() {
        None
    } else {
        if before.starts_with('0') {
            return Ok(None);
        }
        let Ok(n) = before.parse::<i64>() else { return Ok(None) };
        if n <= 0 {
            return Ok(None);
        }
        Some(n)
    };
    let actions = if category.is_empty() { "*".to_owned() } else { format!("{category}.*") };
    let sql = format!(
        "SELECT id, actor_id, actor_name, action, target_id, target_name, report_id, {} AS created_at
           FROM pap_audit_events
          WHERE (:before IS NULL OR id < :before) AND action GLOB :actions
            AND (:account IS NULL OR actor_id = :account OR (action GLOB 'account.*' AND target_id = :account)
                 OR (action GLOB 'moderation.*' AND target_name IN (SELECT slug FROM sites WHERE owner_id = :account)))
          ORDER BY id DESC LIMIT 51",
        iso_sql("created_at")
    );
    let mut st = conn.prepare(&sql)?;
    let rows: Vec<Value> = st
        .query_map(
            rusqlite::named_params! { ":before": cursor, ":account": account, ":actions": actions },
            row_object,
        )?
        .filter_map(Result::ok)
        .map(Value::Object)
        .collect();
    let has_more = rows.len() > 50;
    let entries: Vec<Value> = rows.into_iter().take(50).collect();
    let next_before = if has_more { entries.last().and_then(|r| r.get("id")).cloned() } else { None };
    let mut out = Map::new();
    out.insert("auditEntries".into(), Value::Array(entries));
    out.insert("auditBefore".into(), next_before.unwrap_or(Value::Null));
    out.insert("auditCategory".into(), json!(category));
    out.insert("auditPaginated".into(), json!(cursor.is_some()));
    Ok(Some(out))
}

// ── Activiteit (PapActivity.js) ────────────────────────────────────────────────

const ACTIVITY_LINKS: &str = "account_events(account, kind, id, stamp) AS (
  SELECT actor_id, 1, id, created_at FROM pap_audit_events
  UNION ALL SELECT target_id, 1, id, created_at FROM pap_audit_events WHERE action GLOB 'account.*'
  UNION ALL SELECT s.owner_id, 1, a.id, a.created_at FROM pap_audit_events a
    JOIN sites s ON s.slug = a.target_name WHERE a.action GLOB 'moderation.*'
  UNION ALL SELECT s.owner_id, 0, r.id, r.created_at FROM ap_reports r JOIN sites s ON s.slug = r.slug
)";

/// `papDirectory()` uit `services/PapActivity.js`.
pub fn pap_directory(conn: &Connection) -> rusqlite::Result<Vec<Value>> {
    let u_cr = iso_sql("u.created_at");
    let st = iso_sql("stamp");
    // Laatste activiteit: beheer rond het account, en wanneer de app het voor
    // het laatst gebruikte (account_app_use, en de tokens van voor die tabel;
    // shaer-yomp).
    let used_at = iso_sql("used_at");
    let last_used = iso_sql("last_used_at");
    let sql = format!(
        "WITH {ACTIVITY_LINKS}, recent AS (
           SELECT account, MAX({st}) AS latest FROM account_events GROUP BY account
         ), used AS (
           SELECT account, MAX(stamp) AS latest FROM (
             SELECT user_id AS account, {used_at} AS stamp FROM account_app_use
             UNION ALL SELECT user_id, {last_used} FROM oauth_tokens WHERE last_used_at IS NOT NULL
           ) GROUP BY account
         )
         SELECT u.id, u.username, u.email, u.role, u.readonly, u.pap_moderator, u.pap_status,
                u.pap_suspended_at, u.pap_closing_at, u.pap_delete_at,
                {u_cr} AS created_at,
                max(coalesce({u_cr}, ''), coalesce(recent.latest, ''), coalesce(used.latest, '')) AS last_action,
                (SELECT slug FROM sites WHERE owner_id = u.id ORDER BY is_primary DESC, created_at, id LIMIT 1) AS slug
           FROM users u LEFT JOIN recent ON recent.account = u.id LEFT JOIN used ON used.account = u.id
          ORDER BY last_action DESC, u.username COLLATE NOCASE, u.id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], row_object)?;
    rows.map(|r| r.map(Value::Object)).collect()
}

/// `readPapActivity(account, before)` uit `services/PapActivity.js`.
pub fn read_pap_activity(conn: &Connection, account: Option<&str>, before: &str) -> rusqlite::Result<Option<(Vec<Value>, Option<String>)>> {
    static BEFORE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+):([01]):([1-9]\d*)$").unwrap());
    let (epoch_b, kind_b, id_b) = if before.is_empty() {
        (None, 0i64, 0i64)
    } else {
        let Some(caps) = BEFORE_RE.captures(before) else { return Ok(None) };
        let (Ok(e), Ok(k), Ok(i)) = (caps[1].parse::<i64>(), caps[2].parse::<i64>(), caps[3].parse::<i64>()) else {
            return Ok(None);
        };
        (Some(e), k, i)
    };
    let keys = if account.is_some() {
        "SELECT DISTINCT kind, id, stamp FROM account_events WHERE account = :account"
    } else {
        "SELECT 0 AS kind, id, created_at AS stamp FROM ap_reports UNION ALL SELECT 1, id, created_at FROM pap_audit_events"
    };
    let sql = format!(
        "WITH {ACTIVITY_LINKS}, events AS ({keys}), page AS (
           SELECT kind, id, coalesce(unixepoch(stamp), 0) AS epoch FROM events
            WHERE :before IS NULL OR (coalesce(unixepoch(stamp), 0), kind, id) < (:before, :kind, :id)
            ORDER BY epoch DESC, kind DESC, id DESC LIMIT 51
         )
         SELECT p.kind, p.id, p.epoch, coalesce(a.created_at, r.created_at) AS created_at,
                a.actor_id, coalesce(a.actor_name, r.actor_name) AS actor_name, a.action, a.target_name, a.target_id, a.report_id,
                r.slug, r.content, r.seen, r.actor_handle, r.actor_uri, r.actor_icon, r.objects
           FROM page p
           LEFT JOIN pap_audit_events a ON p.kind = 1 AND a.id = p.id
           LEFT JOIN ap_reports r ON p.kind = 0 AND r.id = p.id
          ORDER BY p.epoch DESC, p.kind DESC, p.id DESC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let iter = if let Some(acc) = account {
        stmt.query_map(
            rusqlite::named_params! { ":account": acc, ":before": epoch_b, ":kind": kind_b, ":id": id_b },
            row_object,
        )?
    } else {
        stmt.query_map(
            rusqlite::named_params! { ":before": epoch_b, ":kind": kind_b, ":id": id_b },
            row_object,
        )?
    };
    let rows: Vec<Value> = iter.filter_map(Result::ok).map(Value::Object).collect();
    let has_more = rows.len() > 50;
    let entries: Vec<Value> = rows.into_iter().take(50).collect();
    let next = if has_more
        && let Some(last) = entries.last()
    {
        let e = last.get("epoch").and_then(Value::as_i64).unwrap_or(0);
        let k = last.get("kind").and_then(Value::as_i64).unwrap_or(0);
        let i = last.get("id").and_then(Value::as_i64).unwrap_or(0);
        Some(format!("{e}:{k}:{i}"))
    } else {
        None
    };
    Ok(Some((entries, next)))
}

// ── Accounts (PapAccounts.js) ─────────────────────────────────────────────────

/// `canFederate(user)` uit `services/PapAccounts.js`.
pub fn can_federate(conn: &Connection, pap: bool, user_id: &str) -> rusqlite::Result<bool> {
    if !pap {
        return Ok(true);
    }
    let row = conn
        .query_row("SELECT pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?", [user_id], JsRow::from_row)
        .optional()?;
    Ok(row.is_some_and(|u| {
        u.str("pap_status").as_deref() == Some("approved")
            && !u.truthy("pap_suspended_at")
            && !u.truthy("pap_closing_at")
    }))
}

/// `papManagementRoleFor(userId)` uit `services/PapAccounts.js`.
pub fn pap_management_role_for(conn: &Connection, user_id: &str) -> rusqlite::Result<Option<String>> {
    let acc = conn
        .query_row(
            "SELECT role, readonly, pap_moderator, pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?",
            [user_id],
            row_object,
        )
        .optional()?;
    Ok(acc.and_then(|a| crate::render::pap_management_role(&a).as_str().map(str::to_owned)))
}

/// `accountVisibilityChanged()` uit `services/PapAccounts.js`.
pub fn account_visibility_changed(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("UPDATE ap_feed_rev SET n = n + 1", [])?;
    conn.execute(
        "INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
         SELECT slug, ?, (SELECT n FROM ap_feed_rev), 'updated' FROM sites WHERE 1
         ON CONFLICT(slug, object_uri) DO UPDATE SET rev = excluded.rev, at = CURRENT_TIMESTAMP",
        ["pap:account-visibility"],
    )?;
    Ok(())
}

/// `setPapAccountSuspended(id, suspend, actorId)` uit `services/PapAccounts.js`.
pub fn set_pap_account_suspended(conn: &Connection, id: &str, suspend: bool, actor_id: &str) -> rusqlite::Result<u16> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<String>, Option<String>)> = tx
        .query_row("SELECT username, role, pap_suspended_at FROM users WHERE id = ?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((username, role, suspended_at)) = row else {
        return Ok(404);
    };
    if role.as_deref() == Some("god") {
        return Ok(403);
    }
    let was_suspended = suspended_at.as_deref().is_some_and(|s| !s.is_empty());
    if was_suspended == suspend {
        return Ok(303);
    }
    tx.execute(
        "UPDATE users SET pap_suspended_at = CASE WHEN ? THEN CURRENT_TIMESTAMP END, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        params![i32::from(suspend), id],
    )?;
    if suspend {
        tx.execute("DELETE FROM sessions WHERE json_valid(data) AND json_extract(data, '$.user.id') = ?", [id])?;
        tx.execute("DELETE FROM oauth_codes WHERE user_id = ?", [id])?;
    }
    account_visibility_changed(&tx)?;
    let action = if suspend { "account.suspended" } else { "account.restored" };
    record_pap_audit(&tx, actor_id, action, id, &username, None, None)?;
    tx.commit()?;
    Ok(303)
}

/// `reviewPapAccount(id, status, actorId)` uit `services/PapAccounts.js`.
pub fn review_pap_account(conn: &Connection, id: &str, status: &str, actor_id: &str) -> rusqlite::Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let username: Option<String> = tx
        .query_row(
            "UPDATE users SET pap_status = ?, updated_at = CURRENT_TIMESTAMP
             WHERE id = ? AND pap_status = 'pending' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL RETURNING username",
            params![status, id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(username) = username else {
        return Ok(false);
    };
    record_pap_audit(&tx, actor_id, &format!("account.{status}"), id, &username, None, None)?;
    tx.commit()?;
    Ok(true)
}

/// `setPapModerator(id, moderator, actorId)` uit `services/PapAccounts.js`.
pub fn set_pap_moderator(conn: &Connection, id: &str, moderator: bool, actor_id: &str) -> rusqlite::Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let row: Option<(String, Option<i64>)> = tx
        .query_row(
            "SELECT username, pap_moderator FROM users
             WHERE id = ? AND role = 'member' AND pap_status = 'approved'
               AND pap_suspended_at IS NULL AND pap_closing_at IS NULL AND NOT COALESCE(readonly, 0)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((username, prev)) = row else {
        return Ok(false);
    };
    let was = prev.unwrap_or(0) != 0;
    if was != moderator {
        tx.execute("UPDATE users SET pap_moderator = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![i32::from(moderator), id])?;
        let action = if moderator { "account.moderator.granted" } else { "account.moderator.revoked" };
        record_pap_audit(&tx, actor_id, action, id, &username, None, None)?;
    }
    tx.commit()?;
    Ok(true)
}

/// `createPendingAccount(fields, createdBy)` uit `services/PapAccounts.js`.
pub fn create_pending_account(
    conn: &Connection,
    fields: &Map<String, Value>,
    created_by: Option<&str>,
) -> rusqlite::Result<Result<Value, (u16, &'static str)>> {
    static USER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9_-]{3,30}$").unwrap());
    static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap());

    let username = js::trim(&fields.get("username").map(js::to_js_string).unwrap_or_default()).to_ascii_lowercase();
    let email = js::trim(&fields.get("email").map(js::to_js_string).unwrap_or_default()).to_ascii_lowercase();
    let password = fields.get("password").and_then(Value::as_str);
    let pw_ok = password.is_some_and(|p| p.encode_utf16().count() >= 8 && p.len() <= 72);
    if !USER_RE.is_match(&username) || email.len() > 254 || !EMAIL_RE.is_match(&email) || !pw_ok {
        return Ok(Err((400, "Enter a valid username, email address, and password.")));
    }
    let Ok(pw_hash) = hash_sync(&json!(password.unwrap())) else {
        return Ok(Err((400, "Enter a valid username, email address, and password.")));
    };
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let taken = tx
        .query_row("SELECT 1 FROM users WHERE lower(username) = ? OR lower(email) = ?", [&username, &email], |_| Ok(()))
        .optional()?
        .is_some()
        || tx
            .query_row("SELECT 1 FROM pap_departed WHERE lower(slug) = ?", [&username], |_| Ok(()))
            .optional()?
            .is_some();
    if taken {
        return Ok(Err((409, "That username or email is already in use.")));
    }
    let id = random::uuid_v4();
    let site_id = random::uuid_v4();
    let insert = tx
        .execute(
            "INSERT INTO users (id, username, email, password_hash, pap_status) VALUES (?, ?, ?, ?, 'pending')",
            params![id, username, email, pw_hash],
        )
        .and_then(|_| {
            tx.execute(
                "INSERT INTO sites (id, slug, title, owner_id, enable_audio_player) VALUES (?, ?, ?, ?, 0)",
                params![site_id, username, username, id],
            )
        })
        .and_then(|_| tx.execute("INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')", params![site_id, id]));
    match insert {
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::ConstraintViolation => {
            return Ok(Err((409, "That username or email is already in use.")));
        }
        Err(e) => return Err(e),
    }
    let actor = created_by.unwrap_or(&id);
    let action = if created_by.is_some() { "account.created" } else { "account.enrolled" };
    record_pap_audit(&tx, actor, action, &id, &username, None, None)?;
    tx.commit()?;
    Ok(Ok(json!({ "user": { "id": id, "username": username, "email": email, "role": "member" } })))
}

// ── Moderatie (PapModeration.js & PostDeletion.js) ────────────────────────────

/// `deletePost(id)` uit `services/PostDeletion.js`.
pub fn delete_post(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM comments WHERE post_id = ?", [id])?;
    let _ = conn.execute("DELETE FROM posts_fts WHERE post_id = ?", [id]);
    conn.execute("DELETE FROM posts WHERE id = ?", [id])?;
    Ok(())
}

fn reported_notes(report: &Value, base: &str) -> Vec<(String, String)> {
    let raw = report.get("objects").and_then(Value::as_str).unwrap_or("");
    let Ok(Value::Array(objects)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut targets: Vec<(String, String)> = Vec::new();
    let mut pos: HashMap<String, usize> = HashMap::new();
    for v in objects {
        let Some(uri) = v.as_str() else { continue };
        let Some(id) = canonical_local_note_id(base, Some(uri)) else { continue };
        if let Some(&i) = pos.get(&id) {
            targets[i].1 = uri.to_owned();
        } else {
            pos.insert(id.clone(), targets.len());
            targets.push((id, uri.to_owned()));
        }
    }
    targets
}

/// `moderationPreview(post, base)` uit `services/PapModeration.js`.
pub fn moderation_preview(post: &JsRow, base: &str) -> Value {
    let content = sanitize(&post.str("content").unwrap_or_default());
    let origin = Url::parse(base).ok();
    let local_media = |url: Option<String>| -> Option<String> {
        let u = url.filter(|s| !s.is_empty())?;
        let base_u = origin.as_ref()?;
        let resolved = base_u.join(&u).ok()?;
        (resolved.origin() == base_u.origin() && resolved.path().starts_with("/media/")).then(|| resolved.path().to_owned())
    };
    let image = local_media(post.str("cover_image_url"));
    let video = local_media(post.str("cover_video_url"));
    let media = if let Some(v) = video {
        json!([{ "url": v, "type": "video/mp4" }])
    } else if let Some(i) = image {
        json!([{ "url": i, "type": "image/jpeg" }])
    } else {
        json!([])
    };
    json!({
        "content": content,
        "media_json": media.to_string(),
        "quote_json": crate::ap::music::sql_json(post.value("quote_json")),
        "embed_json": crate::ap::music::sql_json(post.value("embed_json")),
    })
}

/// `reportTargets(report, base)` uit `services/PapModeration.js`.
pub fn report_targets(conn: &Connection, report: &Value, base: &str) -> Vec<Value> {
    let slug = report.get("slug").and_then(Value::as_str).unwrap_or("");
    let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [slug], JsRow::from_row).optional().ok().flatten();
    let reporter_uri = report.get("actor_uri").and_then(Value::as_str);
    let mut out = Vec::new();
    for (id, uri) in reported_notes(report, base) {
        let post = site.as_ref().and_then(|s| {
            conn.query_row("SELECT * FROM posts WHERE id = ? AND site_id = ?", params![id, s.str("id").unwrap_or_default()], JsRow::from_row)
                .optional()
                .ok()
                .flatten()
        });
        let actions: Vec<Value> = conn
            .prepare(
                "SELECT a.action, a.created_at, u.username
                   FROM pap_moderation_actions a LEFT JOIN users u ON a.moderator_id = u.id
                  WHERE a.slug = ? AND a.post_id = ? ORDER BY a.id DESC",
            )
            .and_then(|mut st| {
                let rows = st.query_map(params![slug, id], row_object)?;
                Ok(rows.filter_map(Result::ok).map(Value::Object).collect())
            })
            .unwrap_or_default();
        match post {
            None => {
                if !actions.is_empty() {
                    out.push(json!({ "id": id, "uri": uri, "post": Value::Null, "actions": actions, "preview": Value::Null }));
                }
            }
            Some(p) => {
                let st = p.str("status").unwrap_or_default();
                let hidden = st == "moderated" && actions.iter().any(|a| a.get("action").and_then(Value::as_str) == Some("hide"));
                let readable = st == "published" && note_audience(&p) != "direct" && may_read_note(conn, site.as_ref(), &p, reporter_uri);
                if hidden || readable {
                    let preview = moderation_preview(&p, base);
                    let post_val = Value::Object(p.to_map());
                    out.push(json!({ "id": id, "uri": uri, "post": post_val, "actions": actions, "preview": preview }));
                }
            }
        }
    }
    out
}

/// `setPapReportReviewed(reportId, reviewed, actorId)` uit `services/PapModeration.js`.
pub fn set_pap_report_reviewed(conn: &Connection, report_id: i64, reviewed: bool, actor_id: &str) -> rusqlite::Result<()> {
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    let slug: Option<String> = tx
        .query_row(
            "UPDATE ap_reports SET seen = ? WHERE id = ? AND COALESCE(seen, 0) <> ? RETURNING slug",
            params![i32::from(reviewed), report_id, i32::from(reviewed)],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(slug) = slug {
        let action = if reviewed { "moderation.report.reviewed" } else { "moderation.report.reopened" };
        record_pap_audit(&tx, actor_id, action, &report_id.to_string(), &slug, Some(report_id), None)?;
    }
    tx.commit()
}

/// `moderateReportedPost(target, report, moderator, action, warning)` uit `services/PapModeration.js`.
pub async fn moderate_reported_post(
    state: &AppState,
    base: &str,
    report_id: i64,
    slug: &str,
    post_id: &str,
    uri: &str,
    was_published: bool,
    moderator: &str,
    action: &str,
    warning: &str,
) -> Result<(), DbError> {
    let (rep_id, sl, pid, u, mod_id, act, warn) =
        (report_id, slug.to_owned(), post_id.to_owned(), uri.to_owned(), moderator.to_owned(), action.to_owned(), warning.to_owned());
    state
        .db
        .run(move |conn| {
            let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            if act == "warning" {
                tx.execute(
                    "UPDATE posts SET nsfw = 1, content_warning = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                    params![warn, pid],
                )?;
                tx.execute("UPDATE ap_timeline SET nsfw = 1, cw = ? WHERE id = ?", params![warn, u])?;
            } else {
                if act == "hide" {
                    tx.execute("UPDATE posts SET status = 'moderated', pinned = 0, updated_at = CURRENT_TIMESTAMP WHERE id = ?", [&pid])?;
                } else {
                    delete_post(&tx, &pid)?;
                }
                tx.execute("DELETE FROM ap_timeline WHERE id = ?", [&u])?;
                tx.execute("DELETE FROM ap_mentions WHERE object_uri = ?", [&u])?;
                tx.execute("DELETE FROM ap_interactions WHERE object_uri = ?", [&u])?;
            }
            tx.execute(
                "INSERT INTO pap_moderation_actions (report_id, post_id, slug, moderator_id, action) VALUES (?, ?, ?, ?, ?)",
                params![rep_id, pid, sl, mod_id, act],
            )?;
            let mod_action_id = tx.last_insert_rowid();
            record_pap_audit(&tx, &mod_id, &format!("moderation.post.{act}"), &pid, &sl, Some(rep_id), Some(mod_action_id))?;
            tx.commit()
        })
        .await?;

    if was_published {
        let st = state.clone();
        let b = base.to_owned();
        let sl = slug.to_owned();
        let pid = post_id.to_owned();
        let is_warn = action == "warning";
        tokio::spawn(async move {
            if is_warn {
                deliver_update(&st, &b, &sl, &pid).await;
            } else {
                deliver_delete(&st, &b, &sl, &pid).await;
            }
        });
    }
    Ok(())
}

// ── Opslag en media (PapStorage.js) ───────────────────────────────────────────

/// `recordPapMediaOwner(relativePath, userId)` uit `services/PapStorage.js`.
pub fn record_pap_media_owner(conn: &Connection, relative_path: &str, user_id: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO pap_media_owners (path, user_id) VALUES (?, ?)", params![relative_path, user_id])?;
    Ok(())
}

/// `papMediaHeldBy(file, exceptUserId)` uit `services/PapStorage.js`.
pub fn pap_media_held_by(conn: &Connection, file: &str, except_user_id: &str) -> Option<String> {
    let url = format!("/media/{file}\"");
    conn.query_row(
        "SELECT s.owner_id FROM ap_mentions m JOIN sites s ON s.slug = m.slug
          WHERE s.owner_id <> :uid AND COALESCE(m.visibility, 'direct') = 'direct' AND instr(m.media_json, :url) > 0
         UNION ALL
         SELECT s.owner_id FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
          WHERE s.owner_id <> :uid AND i.visibility = 'direct' AND instr(i.media_json, :url) > 0
         LIMIT 1",
        rusqlite::named_params! { ":uid": except_user_id, ":url": url },
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn posix_normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let absolute = p.starts_with('/');
    let trailing = p.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    let mut res = if absolute { format!("/{joined}") } else { joined };
    if trailing && !res.ends_with('/') && !res.is_empty() {
        res.push('/');
    }
    if res.is_empty() { ".".into() } else { res }
}

/// `papMediaSuspended(requestPath)` uit `services/PapStorage.js`.
pub fn pap_media_suspended(conn: &Connection, pap: bool, request_path: &str) -> bool {
    static THUMB_PFX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^thumb/\d+/").unwrap());
    if !pap {
        return false;
    }
    let Some(decoded) = js::decode_uri_component(request_path) else {
        return false;
    };
    let relative = posix_normalize(&decoded);
    let mut file = relative.trim_start_matches('/').to_owned();
    if let Some(m) = THUMB_PFX.find(&file) {
        file = file[m.end()..].to_owned();
    }
    for ext in [".poster.jpg", ".poster.png"] {
        if let Some(f) = file.strip_suffix(ext) {
            file = f.to_owned();
            break;
        }
    }
    let owner: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT u.id, u.pap_suspended_at, u.pap_closing_at FROM pap_media_owners m JOIN users u ON u.id = m.user_id WHERE m.path = ?",
            [&file],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    if let Some((uid, susp, clos)) = owner {
        if susp.as_deref().is_some_and(|s| !s.is_empty()) {
            return true;
        }
        if clos.as_deref().is_some_and(|s| !s.is_empty()) {
            return pap_media_held_by(conn, &file, &uid).is_none();
        }
    }
    if !file.starts_with("avatars/") {
        return false;
    }
    let url = format!("/media/{file}");
    conn.query_row(
        "SELECT 1 FROM users u WHERE (u.pap_suspended_at IS NOT NULL OR u.pap_closing_at IS NOT NULL) AND
         (u.avatar_url = ? OR EXISTS (SELECT 1 FROM sites s WHERE s.owner_id = u.id AND s.profile_photo = ?))",
        params![url, url],
        |_| Ok(()),
    )
    .optional()
    .is_ok_and(|r| r.is_some())
}

fn measure_files(label: &str, files: &[std::path::PathBuf]) -> Value {
    let mut count = 0u64;
    let mut bytes = 0u64;
    for f in files {
        if let Ok(m) = std::fs::symlink_metadata(f)
            && m.is_file()
        {
            count += 1;
            bytes += m.len();
        }
    }
    json!({ "label": label, "count": count, "bytes": bytes })
}

fn walk_files(root: &Path, skip: Option<&Path>) -> Vec<std::path::PathBuf> {
    let Ok(m) = std::fs::symlink_metadata(root) else { return Vec::new() };
    if !m.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if skip.is_some_and(|s| s == p) {
                continue;
            }
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() {
                    dirs.push(p);
                } else if ft.is_file() {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// `papStorageUsage()` uit `services/PapStorage.js`.
pub fn pap_storage_usage(cfg: &Config) -> Vec<Value> {
    let db_path = &cfg.database_path;
    let db_str = db_path.to_string_lossy();
    let db_files = [
        db_path.to_path_buf(),
        std::path::PathBuf::from(format!("{db_str}-wal")),
        std::path::PathBuf::from(format!("{db_str}-shm")),
    ];
    let thumbs = cfg.media_path.join(".thumbs");
    vec![
        measure_files("Database and journal", &db_files),
        measure_files("Uploaded media", &walk_files(&cfg.media_path, Some(&thumbs))),
        measure_files("Audio library", &walk_files(&cfg.audio_path, None)),
        measure_files("Generated thumbnails", &walk_files(&thumbs, None)),
    ]
}

/// `clearPapThumbnails()` uit `services/PapStorage.js`.
pub fn clear_pap_thumbnails(cfg: &Config) -> Result<(), String> {
    let thumbs = cfg.media_path.join(".thumbs");
    for f in walk_files(&thumbs, None) {
        if f.extension().and_then(|e| e.to_str()) == Some("webp")
            && let Err(e) = std::fs::remove_file(&f)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.to_string());
        }
    }
    Ok(())
}

// ── Gemeenschap (PapCommunity.js) ─────────────────────────────────────────────

/// `getPapCommunity()` uit `services/PapCommunity.js`.
pub fn get_pap_community(conn: &Connection) -> Value {
    static IMG_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-f0-9-]{36}\.(?:jpg|png|webp)$").unwrap());
    let raw = settings::get(conn, "pap_community", "{}").unwrap_or_else(|_| "{}".into());
    let parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let graphic = parsed
        .get("graphic")
        .and_then(Value::as_str)
        .filter(|g| IMG_NAME.is_match(g))
        .unwrap_or("");
    let graphic_url = if graphic.is_empty() { String::new() } else { format!("/media/community/{graphic}") };
    json!({
        "graphic": graphic,
        "graphicUrl": graphic_url,
        "graphicAlt": parsed.get("graphicAlt").and_then(Value::as_str).unwrap_or(""),
        "description": parsed.get("description").and_then(Value::as_str).unwrap_or(""),
        "rules": parsed.get("rules").and_then(Value::as_str).unwrap_or(""),
    })
}

fn image_ext(buf: &[u8]) -> Option<&'static str> {
    const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if buf.starts_with(&PNG_SIG) {
        return Some("png");
    }
    if buf.len() >= 3 && buf[0] == 255 && buf[1] == 216 && buf[2] == 255 {
        return Some("jpg");
    }
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

/// `savePapCommunity(fields, file)` uit `services/PapCommunity.js`.
pub async fn save_pap_community(
    state: &AppState,
    fields: &Map<String, Value>,
    file: Option<Vec<u8>>,
) -> Result<Option<&'static str>, DbError> {
    let str_field = |k: &str| -> Result<String, ()> {
        match fields.get(k) {
            None => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(()),
        }
    };
    let (Ok(alt), Ok(desc), Ok(rules)) = (str_field("graphicAlt"), str_field("description"), str_field("rules")) else {
        return Ok(Some("Keep the image description, community description, and rules within their length limits."));
    };
    if alt.encode_utf16().count() > 300 || desc.encode_utf16().count() > 2000 || rules.encode_utf16().count() > 6000 {
        return Ok(Some("Keep the image description, community description, and rules within their length limits."));
    }

    let dir = state.cfg.media_path.join("community");
    let mut uploaded = String::new();
    if let Some(bytes) = file {
        let Some(ext) = image_ext(&bytes) else {
            return Ok(Some("Choose a JPEG, PNG, or WebP image."));
        };
        // Zonder de plek waar de foto gemaakt is (shaer-5la3); onleesbaar = niet bewaren.
        let Some(bytes) = crate::media_privacy::strip_image(&bytes) else {
            return Ok(Some("Choose a JPEG, PNG, or WebP image."));
        };
        uploaded = format!("{}.{ext}", random::uuid_v4());
        let dest = dir.join(&uploaded);
        let d_c = dir.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            std::fs::create_dir_all(&d_c)?;
            std::fs::OpenOptions::new().write(true).create_new(true).open(&dest).and_then(|mut f| {
                use std::io::Write;
                f.write_all(&bytes)
            })
        })
        .await
        .map_err(|e| DbError::Join(e.to_string()))?
        .map_err(|e| DbError::Js(e.to_string()))?;
    }

    let remove_flag = fields.get("removeGraphic").and_then(Value::as_str) == Some("1");
    let up_c = uploaded.clone();
    let res = state
        .db
        .run(move |conn| {
            let prev = get_pap_community(conn).get("graphic").and_then(Value::as_str).unwrap_or("").to_owned();
            let graphic = if !up_c.is_empty() {
                up_c
            } else if remove_flag {
                String::new()
            } else {
                prev.clone()
            };
            let val = json!({
                "graphic": graphic,
                "graphicAlt": js::trim(&alt),
                "description": js::trim(&desc),
                "rules": js::trim(&rules),
            })
            .to_string();
            settings::set(conn, "pap_community", &val)?;
            Ok((prev, graphic))
        })
        .await;

    match res {
        Ok((prev, graphic)) => {
            if prev != graphic && !prev.is_empty() {
                let p = dir.join(&prev);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            }
            Ok(None)
        }
        Err(e) => {
            if !uploaded.is_empty() {
                let p = dir.join(&uploaded);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            }
            Err(e)
        }
    }
}

/// Voorkomt ongebruikte-import-waarschuwing voor `HashSet` in modules die hem nog niet laden.
#[allow(dead_code)]
fn _unused(_: HashSet<String>) {}
