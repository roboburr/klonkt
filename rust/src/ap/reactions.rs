//! Eigen likes en boosts (`services/ap-reactions.js`):
//! `ap_my_reactions`, `ap_sent_reactions`, de afgeleide vlaggen op `ap_timeline`,
//! en `upsert_boosted_note` + `migrate_reactions`.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::{Value, json};

use super::timeline::{ActorInfo, tl_insert};
use crate::js;

const REACTIONS_MIGRATION_VERSION: i64 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReactionState {
    pub liked: bool,
    pub boosted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BoostedNote {
    pub object_uri: String,
    pub actor_uri: String,
    pub actor_name: String,
    pub actor_handle: String,
    pub actor_icon: Option<String>,
    pub actor_url: Option<String>,
    pub content: String,
    pub url: Option<String>,
    pub media: String,
    pub images: Vec<String>,
    pub sensitive: bool,
    pub cw: Option<String>,
    pub visibility: Option<String>,
}

pub fn set_my_reaction(conn: &Connection, slug: &str, uri: &str, kind: &str, on: bool) {
    if on {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO ap_my_reactions (site_slug, target_uri, kind) VALUES (?,?,?)",
            params![slug, uri, kind],
        );
    } else {
        let _ = conn.execute(
            "DELETE FROM ap_my_reactions WHERE site_slug = ? AND target_uri = ? AND kind = ?",
            params![slug, uri, kind],
        );
    }
}

pub fn get_my_reactions(conn: &Connection, slug: &str, uri: &str) -> ReactionState {
    if slug.is_empty() || uri.is_empty() {
        return ReactionState::default();
    }
    let Ok(mut stmt) = conn.prepare("SELECT kind FROM ap_my_reactions WHERE site_slug = ? AND target_uri = ?") else {
        return ReactionState::default();
    };
    let rows: Vec<String> = stmt
        .query_map(params![slug, uri], |r| r.get(0))
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    ReactionState {
        liked: rows.iter().any(|k| k == "like"),
        boosted: rows.iter().any(|k| k == "boost"),
    }
}

pub fn remember_sent_reaction(conn: &Connection, slug: &str, uri: &str, kind: &str, new_id: &str) -> String {
    let key = canonical_reaction_uri(conn, slug, uri);
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_sent_reactions (site_slug, target_uri, kind, activity_id) VALUES (?,?,?,?)",
        params![slug, key, kind, new_id],
    );
    conn.query_row(
        "SELECT activity_id FROM ap_sent_reactions WHERE site_slug = ? AND target_uri = ? AND kind = ?",
        params![slug, key, kind],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or_else(|| new_id.to_owned())
}

pub fn take_sent_reaction(conn: &Connection, slug: &str, uri: &str, kind: &str) -> Option<String> {
    let key = canonical_reaction_uri(conn, slug, uri);
    conn.query_row(
        "DELETE FROM ap_sent_reactions WHERE site_slug = ? AND target_uri = ? AND kind = ? RETURNING activity_id",
        params![slug, key, kind],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

pub fn mark_boosted(conn: &Connection, slug: &str, note_id: &str) {
    let _ = conn.execute("UPDATE ap_timeline SET boosted = 1 WHERE slug = ? AND id = ?", params![slug, note_id]);
}

pub fn unmark_boosted(conn: &Connection, slug: &str, note_id: &str) {
    let _ = conn.execute("UPDATE ap_timeline SET boosted = 0 WHERE slug = ? AND id = ?", params![slug, note_id]);
}

pub fn mark_liked(conn: &Connection, slug: &str, note_id: &str) {
    let _ = conn.execute("UPDATE ap_timeline SET liked = 1 WHERE slug = ? AND id = ?", params![slug, note_id]);
}

pub fn unmark_liked(conn: &Connection, slug: &str, note_id: &str) {
    let _ = conn.execute("UPDATE ap_timeline SET liked = 0 WHERE slug = ? AND id = ?", params![slug, note_id]);
}

pub fn canonical_reaction_uri(conn: &Connection, slug: &str, uri: &str) -> String {
    if slug.is_empty() || uri.is_empty() {
        return uri.to_owned();
    }
    if conn
        .query_row("SELECT 1 FROM ap_timeline WHERE slug = ? AND id = ?", params![slug, uri], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
    {
        return uri.to_owned();
    }
    conn.query_row("SELECT id FROM ap_timeline WHERE slug = ? AND url = ? LIMIT 1", params![slug, uri], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| uri.to_owned())
}

pub fn get_reaction(conn: &Connection, slug: &str, uri: &str) -> ReactionState {
    if slug.is_empty() || uri.is_empty() {
        return ReactionState::default();
    }
    let key = canonical_reaction_uri(conn, slug, uri);
    get_my_reactions(conn, slug, &key)
}

pub fn get_reactions_for(conn: &Connection, slug: &str, uris: &[String]) -> HashMap<String, ReactionState> {
    let mut out = HashMap::new();
    if slug.is_empty() {
        return out;
    }
    let mut seen = HashSet::new();
    let mut list: Vec<String> = Vec::new();
    for u in uris {
        if !u.is_empty() && seen.insert(u.clone()) {
            list.push(u.clone());
            if list.len() >= 500 {
                break;
            }
        }
    }
    if list.is_empty() {
        return out;
    }
    let holes = vec!["?"; list.len()].join(",");
    let sql = format!("SELECT target_uri, kind FROM ap_my_reactions WHERE site_slug = ? AND target_uri IN ({holes})");
    let Ok(mut stmt) = conn.prepare(&sql) else { return out };
    let mut args: Vec<rusqlite::types::Value> = Vec::with_capacity(1 + list.len());
    args.push(rusqlite::types::Value::Text(slug.to_owned()));
    for u in list {
        args.push(rusqlite::types::Value::Text(u));
    }
    if let Ok(rows) = stmt.query_map(params_from_iter(args), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        for (target_uri, kind) in rows.flatten() {
            let entry = out.entry(target_uri).or_insert_with(ReactionState::default);
            if kind == "like" {
                entry.liked = true;
            } else if kind == "boost" {
                entry.boosted = true;
            }
        }
    }
    out
}

fn site_moved_locked(conn: &Connection, slug: &str) -> bool {
    let mv: Option<Option<String>> = conn
        .query_row("SELECT moved_to FROM sites WHERE slug = ?", [slug], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    mv.flatten()
        .is_some_and(|s| s.len() >= 7 && (s[..7].eq_ignore_ascii_case("http://") || s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))))
}

pub fn set_reaction(
    conn: &Connection,
    slug: &str,
    uri: &str,
    kind: &str,
    on: bool,
    flag_uri: Option<&str>,
    boosted_note: Option<&BoostedNote>,
) {
    if slug.is_empty() || uri.is_empty() || (kind != "like" && kind != "boost") {
        return;
    }
    if site_moved_locked(conn, slug) {
        tracing::warn!("[AP] reactie geweigerd, account verhuisd: {slug} {kind}");
        return;
    }
    let resolved_flag = flag_uri
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| boosted_note.map(|n| n.object_uri.clone()).filter(|s| !s.is_empty()))
        .unwrap_or_else(|| canonical_reaction_uri(conn, slug, uri));
    set_my_reaction(conn, slug, &resolved_flag, kind, on);
    if kind == "boost" {
        if !on {
            unmark_boosted(conn, slug, &resolved_flag);
        } else if let Some(note) = boosted_note {
            upsert_boosted_note(conn, slug, note);
        } else {
            mark_boosted(conn, slug, &resolved_flag);
        }
    } else if on {
        mark_liked(conn, slug, &resolved_flag);
    } else {
        unmark_liked(conn, slug, &resolved_flag);
    }
}

pub fn upsert_boosted_note(conn: &Connection, slug: &str, note: &BoostedNote) {
    if slug.is_empty() || note.object_uri.is_empty() {
        return;
    }
    let id = &note.object_uri;
    let media = if !note.media.is_empty() && note.media != "[]" {
        note.media.clone()
    } else {
        let fallback: Vec<Value> = note
            .images
            .iter()
            .map(|u| json!({ "url": u, "type": "image/jpeg" }))
            .collect();
        js::stringify(&Value::Array(fallback))
    };
    let is_http = |s: &str| {
        s.len() >= 8 && (s[..7].eq_ignore_ascii_case("http://") || s[..8].eq_ignore_ascii_case("https://"))
            || s.len() == 7 && s[..7].eq_ignore_ascii_case("http://")
    };
    let row_url = note
        .url
        .as_deref()
        .filter(|u| is_http(u))
        .map(str::to_owned)
        .or_else(|| is_http(id).then(|| id.clone()));
    let ai = ActorInfo {
        name: note.actor_name.clone(),
        handle: note.actor_handle.clone(),
        icon: note.actor_icon.clone(),
        url: note.actor_url.clone(),
        emojis: None,
    };
    let vis = note.visibility.as_deref().unwrap_or("");
    let now_iso = js::now_iso();
    let inserted = tl_insert(
        conn,
        id,
        slug,
        &note.actor_uri,
        &ai,
        &note.content,
        row_url.as_deref(),
        Some(&now_iso),
        &media,
        note.sensitive,
        note.cw.as_deref(),
        vis,
    );
    if inserted == 0 {
        let _ = conn.execute(
            "UPDATE ap_timeline SET content = ?, media_json = CASE WHEN ? = '[]' THEN media_json ELSE ? END,
                nsfw = ?, cw = ?, url = COALESCE(?, url), visibility = COALESCE(?, visibility) WHERE slug = ? AND id = ?",
            params![
                note.content,
                media,
                media,
                if note.sensitive { 1 } else { 0 },
                note.cw,
                row_url,
                note.visibility,
                slug,
                id
            ],
        );
    }
    mark_boosted(conn, slug, id);
}

pub fn boosted_count(conn: &Connection, slug: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM ap_my_reactions r
         JOIN ap_timeline t ON t.slug = r.site_slug AND t.id = r.target_uri
         WHERE r.site_slug = ? AND r.kind = 'boost'",
        [slug],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MigrationReport {
    pub hersleuteld: usize,
    pub aangevuld: usize,
    pub reacties: usize,
    pub overgeslagen: bool,
}

pub fn migrate_reactions(conn: &Connection, force: bool, dry_run: bool) -> MigrationReport {
    let mut out = MigrationReport::default();
    if !force {
        let cur: Option<String> = conn
            .query_row("SELECT value FROM app_settings WHERE key = 'reactions_migration_version'", [], |r| r.get(0))
            .optional()
            .ok()
            .flatten();
        if let Some(s) = cur
            && s.trim().parse::<i64>().unwrap_or(0) >= REACTIONS_MIGRATION_VERSION
        {
            out.overgeslagen = true;
            return out;
        }
    }
    let wees = "FROM ap_my_reactions r JOIN ap_timeline t ON t.slug = r.site_slug AND t.url = r.target_uri
                WHERE NOT EXISTS (SELECT 1 FROM ap_timeline t2 WHERE t2.slug = r.site_slug AND t2.id = r.target_uri)";
    let scheef = |kind: &str, col: &str| {
        format!(
            "FROM ap_timeline t WHERE t.{col} = 1
             AND NOT EXISTS (SELECT 1 FROM ap_my_reactions r WHERE r.site_slug = t.slug AND r.target_uri = t.id AND r.kind = '{kind}')"
        )
    };
    let acted = |kind: &str, col: &str| {
        format!(
            "FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
             WHERE i.{col} = 1 AND IFNULL(i.object_uri, '') <> ''
               AND NOT EXISTS (SELECT 1 FROM ap_my_reactions r WHERE r.site_slug = s.slug AND r.target_uri = i.object_uri AND r.kind = '{kind}')"
        )
    };

    if dry_run {
        let tel = |sql: String| -> usize { conn.query_row(&format!("SELECT COUNT(*) {sql}"), [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize };
        out.hersleuteld = tel(wees.to_owned());
        out.aangevuld = tel(scheef("like", "liked")) + tel(scheef("boost", "boosted"));
        out.reacties = tel(acted("like", "acted_like")) + tel(acted("boost", "acted_boost"));
        return out;
    }

    let Ok(tx) = conn.unchecked_transaction() else { return out };
    out.hersleuteld = tx
        .execute(
            &format!(
                "INSERT OR IGNORE INTO ap_my_reactions (site_slug, target_uri, kind, created_at)
                 SELECT r.site_slug, t.id, r.kind, r.created_at {wees}"
            ),
            [],
        )
        .unwrap_or(0);
    let _ = tx.execute(&format!("DELETE FROM ap_my_reactions WHERE rowid IN (SELECT r.rowid {wees})"), []);
    for (kind, col) in [("like", "liked"), ("boost", "boosted")] {
        out.aangevuld += tx
            .execute(
                &format!(
                    "INSERT OR IGNORE INTO ap_my_reactions (site_slug, target_uri, kind)
                     SELECT t.slug, t.id, '{kind}' {}",
                    scheef(kind, col)
                ),
                [],
            )
            .unwrap_or(0);
    }
    for (kind, col) in [("like", "acted_like"), ("boost", "acted_boost")] {
        out.reacties += tx
            .execute(
                &format!(
                    "INSERT OR IGNORE INTO ap_my_reactions (site_slug, target_uri, kind)
                     SELECT s.slug, i.object_uri, '{kind}' {}",
                    acted(kind, col)
                ),
                [],
            )
            .unwrap_or(0);
    }
    let _ = tx.commit();
    if !force {
        let _ = conn.execute(
            "INSERT OR REPLACE INTO app_settings (key, value) VALUES ('reactions_migration_version', ?)",
            [REACTIONS_MIGRATION_VERSION.to_string()],
        );
    }
    out
}
