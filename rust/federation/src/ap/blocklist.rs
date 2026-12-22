//! De blokkadelijst (`services/BlocklistService.js` + `bezorgBlokkade` in
//! `ActivityPubService.js`): `ap_blocks`, opschonen van opgeslagen inhoud, en het
//! bezorgen van `Block` en `Undo(Block)` aan geblokkeerde actors.

use rusqlite::{Connection, params};
use serde_json::json;
use url::Url;

use super::following::webfinger_resolve;
use super::guardianship::deliver_to_actor;
use super::{CONTEXT, actor_id, new_rid};
use crate::state::FederationState;
use crate::http::request::url_host;
use crate::row::JsRow;

pub use super::signers::is_blocked_any;

pub fn list_blocks(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut stmt) = conn.prepare("SELECT * FROM ap_blocks WHERE slug = ? ORDER BY created_at DESC") else {
        return vec![];
    };
    stmt.query_map([slug], JsRow::from_row)
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

fn purge_blocked(conn: &Connection, kind: &str, target: &str) {
    if kind == "domain" {
        for (table, col) in [
            ("ap_interactions", "actor_uri"),
            ("ap_timeline", "author_uri"),
            ("ap_followers", "actor_uri"),
        ] {
            let Ok(mut stmt) = conn.prepare(&format!(
                "SELECT DISTINCT {col} FROM {table} WHERE {col} IS NOT NULL AND {col} != ''"
            )) else { continue };
            let uris: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default();
            for u in uris {
                let h = Url::parse(&u).ok().map(|x| url_host(&x)).unwrap_or_default();
                if h == target {
                    let _ = conn.execute(&format!("DELETE FROM {table} WHERE {col} = ?"), [&u]);
                }
            }
        }
    } else {
        let _ = conn.execute("DELETE FROM ap_interactions WHERE actor_uri = ?", [target]);
        let _ = conn.execute("DELETE FROM ap_timeline WHERE author_uri = ?", [target]);
        let _ = conn.execute("DELETE FROM ap_followers WHERE actor_uri = ?", [target]);
    }
}

async fn bezorg_blokkade(state: &FederationState, base: &str, slug: &str, target: &str, undo: bool) {
    let me = actor_id(base, slug);
    let ts = jiff::Timestamp::now().as_millisecond();
    let rnd = new_rid();
    let blok = json!({
        "id": format!("{me}#block-{ts}-{rnd}"),
        "type": "Block",
        "actor": me,
        "object": target,
        "to": [target],
    });
    let activiteit = if undo {
        let mut m = serde_json::Map::new();
        m.insert("@context".into(), CONTEXT.clone());
        m.insert("id".into(), format!("{me}#unblock-{ts}-{rnd}").into());
        m.insert("type".into(), "Undo".into());
        m.insert("actor".into(), me.into());
        m.insert("object".into(), blok);
        m.insert("to".into(), json!([target]));
        serde_json::Value::Object(m)
    } else {
        let mut m = blok.as_object().cloned().unwrap_or_default();
        m.insert("@context".into(), CONTEXT.clone());
        serde_json::Value::Object(m)
    };
    let ok = deliver_to_actor(state, base, slug, target, activiteit).await;
    tracing::info!(
        "[AP] {} {slug} -> {target} {}",
        if undo { "Undo(Block)" } else { "Block" },
        if ok { "bezorgd" } else { "niet bezorgd" }
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockOutcome {
    Ok { label: String },
    Empty,
    NotFound,
}

/// `blockTarget(site, input)` uit `BlocklistService.js`.
pub async fn block_target(state: &FederationState, base: &str, slug: &str, input: &str) -> BlockOutcome {
    let raw = input.trim();
    if slug.is_empty() || raw.is_empty() {
        return BlockOutcome::Empty;
    }
    let (kind, target, label) = if (raw.len() >= 7 && raw[..7].eq_ignore_ascii_case("http://"))
        || (raw.len() >= 8 && raw[..8].eq_ignore_ascii_case("https://"))
    {
        ("actor".to_owned(), raw.to_owned(), raw.to_owned())
    } else if raw.contains('@') {
        let Some(actor_url) = webfinger_resolve(&state.cfg, raw).await else {
            return BlockOutcome::NotFound;
        };
        let lbl = if raw.starts_with('@') { raw.to_owned() } else { format!("@{raw}") };
        ("actor".to_owned(), actor_url, lbl)
    } else {
        let dom = raw.to_ascii_lowercase();
        ("domain".to_owned(), dom.clone(), dom)
    };

    let slug_s = slug.to_owned();
    let kind_s = kind.clone();
    let target_s = target.clone();
    let label_s = label.clone();
    let _ = state
        .db
        .run(move |conn| {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO ap_blocks (slug, target, kind, label, created_at) VALUES (?,?,?,?,CURRENT_TIMESTAMP)",
                params![slug_s, target_s, kind_s, label_s],
            );
            purge_blocked(conn, &kind_s, &target_s);
            Ok(())
        })
        .await;

    tracing::info!("[AP] block {slug} {kind} {target}");
    if kind == "actor" {
        bezorg_blokkade(state, base, slug, &target, false).await;
    }
    BlockOutcome::Ok { label }
}

/// `unblock(site, target)` uit `BlocklistService.js`.
pub async fn unblock(state: &FederationState, base: &str, slug: &str, target: &str) {
    let slug_s = slug.to_owned();
    let target_s = target.to_owned();
    let kind: String = state
        .db
        .run(move |conn| {
            let k: Option<String> = conn
                .query_row(
                    "SELECT kind FROM ap_blocks WHERE slug = ? AND target = ?",
                    params![slug_s, target_s],
                    |r| r.get(0),
                )
                .ok();
            let _ = conn.execute("DELETE FROM ap_blocks WHERE slug = ? AND target = ?", params![slug_s, target_s]);
            Ok(k.unwrap_or_else(|| "actor".to_owned()))
        })
        .await
        .unwrap_or_else(|_| "actor".to_owned());

    if kind == "actor" {
        bezorg_blokkade(state, base, slug, target, true).await;
    }
}
