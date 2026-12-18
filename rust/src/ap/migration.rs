//! FEP-1580 / FEP-7628 account- en objectmigratie (`services/MigrationService.js`):
//! vertaaltabel `ap_migration`, opgeslagen `Move`-activiteiten `ap_moves`,
//! en collecties `/ap/users/:slug/migration` en `/moves`.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::{CONTEXT, PAGE_SIZE, Paging, actor_id, paged_collection};
use crate::js;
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
