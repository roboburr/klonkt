//! Uitgaande volgacties, webfinger-resolutie en verversen van profielweergaven
//! (`services/ap-following.js` en `removeFollower`/`refresh*`/`gateOutgoingFollow`
//! in `ActivityPubService.js`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use axum::http::Method;
use axum::http::header::ACCEPT;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use url::Url;

use super::actor::{get_or_create_keys, list_guardians};
use super::cards::backfill_from_outbox;
use super::delivery::deliver_now_or_queue;
use super::guardianship::{deliver_to_actor, outgoing_find_for, outgoing_is_mutual, outgoing_record_pending, record_attention_request, ward_gate_allowed};
use super::publish::moved_refusal;
use super::signers::{acting_as, is_blocked_any};
use super::timeline::{ACTOR_TYPES, actor_info, extract_emoji_tags, local_slug_of, refresh_actor_display, safe_url_str};
use super::transport::{fetch_actor, safe_fetch, safe_fetch_redirects, signed_get_json};
use super::{CONTEXT, actor_id, new_rid};
use crate::state::FederationState;
use crate::config::Config;
use crate::html_sanitize::escape_html;
use crate::js;
use crate::row::JsRow;
use crate::sites;

/// Throttles voor profielverversing (`_gevraagd` + `_laatsteVerversing`), per FederationState.
#[derive(Default)]
pub struct DisplayRefreshState {
    requested: Mutex<HashMap<String, i64>>,
    last_site_refresh: Mutex<HashMap<String, i64>>,
}

/// `webfingerResolve(handle)` uit `ap-following.js`.
pub async fn webfinger_resolve(cfg: &Config, handle: &str) -> Option<String> {
    let h = handle.trim().trim_start_matches('@');
    let mut parts = h.splitn(3, '@');
    let user = parts.next().filter(|s| !s.is_empty())?;
    let host = parts.next().filter(|s| !s.is_empty())?;
    if parts.next().is_some() {
        return None;
    }
    let acct = format!("{user}@{host}");
    let scheme = if cfg.ap_allow_hosts.contains(&host.to_ascii_lowercase()) && host.contains(':') {
        "http"
    } else {
        "https"
    };
    let url = format!("{scheme}://{host}/.well-known/webfinger?resource=acct:{}", js::encode_uri_component(&acct));
    let headers = vec![(ACCEPT.to_string(), "application/jrd+json, application/json".to_owned())];
    let resp = safe_fetch(cfg, Method::GET, &url, headers, None).await.ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    let jrd: Value = serde_json::from_slice(&resp.body).ok()?;
    let links = jrd.get("links").and_then(Value::as_array)?;
    for l in links {
        if l.get("rel").and_then(Value::as_str) == Some("self") {
            let ty = l.get("type").and_then(Value::as_str).unwrap_or("");
            if ty.contains("activity+json") || ty.contains("ld+json") {
                return l.get("href").and_then(Value::as_str).and_then(safe_url_str);
            }
        }
    }
    None
}

async fn resolve_ap_actor(cfg: &Config, site_url: &str) -> Option<String> {
    let headers = vec![(ACCEPT.to_string(), "application/activity+json".to_owned())];
    let resp = safe_fetch_redirects(cfg, Method::GET, site_url, headers, None, 0).await.ok()?;
    if (300..400).contains(&resp.status)
        && let Some(loc) = resp.headers.get("location").and_then(|v| v.to_str().ok())
    {
        return Url::parse(site_url).ok().and_then(|b| b.join(loc).ok()).map(|u| u.to_string());
    }
    (200..300).contains(&resp.status).then(|| site_url.to_owned())
}

pub fn list_following(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut stmt) = conn.prepare("SELECT * FROM ap_following WHERE slug = ? ORDER BY created_at DESC") else {
        return vec![];
    };
    stmt.query_map([slug], JsRow::from_row)
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn list_sent_follow_requests(conn: &Connection, pap: bool, slug: &str) -> Vec<JsRow> {
    let vis = sites::pap_actor_visible(pap, "f.actor_uri");
    let sql = format!(
        "SELECT * FROM ap_following f WHERE slug = ? AND status = 'pending' AND follow_id IS NOT NULL AND {vis} ORDER BY created_at DESC"
    );
    let Ok(mut stmt) = conn.prepare(&sql) else { return vec![] };
    stmt.query_map([slug], JsRow::from_row)
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn list_followers(conn: &Connection, slug: &str) -> Vec<JsRow> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, actor_uri, inbox, shared_inbox, created_at, last_delivery_at, last_error_at, name, handle, icon
         FROM ap_followers WHERE slug = ?
         ORDER BY (last_delivery_at IS NULL) DESC, last_delivery_at ASC, created_at ASC",
    ) else {
        return vec![];
    };
    stmt.query_map([slug], JsRow::from_row)
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// `listConnections(slug, { includePending })` uit `ActivityPubService.js`.
pub fn list_connections(conn: &Connection, slug: &str, include_pending: bool) -> Vec<Value> {
    let mut entries: Vec<serde_json::Map<String, Value>> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();

    for f in list_following(conn, slug) {
        let status = f.str("status");
        if status.as_deref() == Some("pending") && !include_pending {
            continue;
        }
        let Some(actor_uri) = f.str("actor_uri") else { continue };
        let auto_boost = if f.truthy("auto_boost") { 1 } else { 0 };
        let mut m = serde_json::Map::new();
        m.insert("actor_uri".into(), Value::String(actor_uri.clone()));
        m.insert("name".into(), f.str("name").map_or(Value::Null, Value::String));
        m.insert("handle".into(), f.str("handle").map_or(Value::Null, Value::String));
        m.insert("icon".into(), f.str("icon").map_or(Value::Null, Value::String));
        m.insert("url".into(), f.str("url").map_or(Value::Null, Value::String));
        m.insert("auto_boost".into(), json!(auto_boost));
        m.insert("status".into(), status.map_or(Value::Null, Value::String));
        m.insert("following".into(), Value::Bool(true));
        m.insert("follower".into(), Value::Bool(false));
        m.insert("last_delivery_at".into(), Value::Null);
        m.insert("last_error_at".into(), Value::Null);
        m.insert("follower_id".into(), Value::Null);
        if let Some(&idx) = index.get(&actor_uri) {
            entries[idx] = m;
        } else {
            index.insert(actor_uri, entries.len());
            entries.push(m);
        }
    }

    for fo in list_followers(conn, slug) {
        let Some(actor_uri) = fo.str("actor_uri") else { continue };
        let last_deliv = fo.str("last_delivery_at").map_or(Value::Null, Value::String);
        let last_err = fo.str("last_error_at").map_or(Value::Null, Value::String);
        let fo_id = fo.int("id").map_or(Value::Null, |n| json!(n));
        if let Some(&idx) = index.get(&actor_uri) {
            let e = &mut entries[idx];
            e.insert("follower".into(), Value::Bool(true));
            e.insert("last_delivery_at".into(), last_deliv);
            e.insert("last_error_at".into(), last_err);
            e.insert("follower_id".into(), fo_id);
        } else {
            let mut m = serde_json::Map::new();
            m.insert("actor_uri".into(), Value::String(actor_uri.clone()));
            m.insert("name".into(), fo.str("name").map_or(Value::Null, Value::String));
            m.insert("handle".into(), fo.str("handle").map_or(Value::Null, Value::String));
            m.insert("icon".into(), fo.str("icon").map_or(Value::Null, Value::String));
            m.insert("url".into(), Value::Null);
            m.insert("auto_boost".into(), json!(0));
            m.insert("status".into(), Value::Null);
            m.insert("following".into(), Value::Bool(false));
            m.insert("follower".into(), Value::Bool(true));
            m.insert("last_delivery_at".into(), last_deliv);
            m.insert("last_error_at".into(), last_err);
            m.insert("follower_id".into(), fo_id);
            index.insert(actor_uri, entries.len());
            entries.push(m);
        }
    }

    entries
        .into_iter()
        .map(|mut e| {
            let following = e.get("following").and_then(Value::as_bool).unwrap_or(false);
            let follower = e.get("follower").and_then(Value::as_bool).unwrap_or(false);
            let direction = if following && follower {
                "mutual"
            } else if following {
                "following"
            } else {
                "follower"
            };
            let ld = e.get("last_delivery_at").filter(|v| super::is_truthy(v)).map(js::to_js_string);
            let le = e.get("last_error_at").filter(|v| super::is_truthy(v)).map(js::to_js_string);
            let unreachable = follower
                && (ld.is_none()
                    || le.as_deref().is_some_and(|err_s| match ld.as_deref() {
                        None => true,
                        Some(deliv_s) => err_s > deliv_s,
                    }));
            e.insert("direction".into(), Value::String(direction.to_owned()));
            e.insert("unreachable".into(), Value::Bool(unreachable));
            Value::Object(e)
        })
        .collect()
}

pub fn set_auto_boost_flag(conn: &Connection, slug: &str, actor_uri: &str, on: bool) {
    let _ = conn.execute(
        "UPDATE ap_following SET auto_boost = ? WHERE slug = ? AND actor_uri = ?",
        params![if on { 1 } else { 0 }, slug, actor_uri],
    );
}

pub fn set_auto_boost(state: &FederationState, base: &str, slug: &str, actor_uri: &str, on: bool) {
    if let Ok(conn) = state.db.conn() {
        set_auto_boost_flag(&conn, slug, actor_uri, on);
    }
    if on {
        let st = state.clone();
        let b = base.to_owned();
        let sl = slug.to_owned();
        let au = actor_uri.to_owned();
        tokio::spawn(async move {
            backfill_from_outbox(&st, &b, &sl, &au, 20).await;
        });
    }
}

#[derive(Clone, Debug)]
pub enum OutgoingFollowGate {
    Held { id: String, status: String },
    Open,
}

/// `gateOutgoingFollow(site, targetUri)` uit `ActivityPubService.js`.
pub async fn gate_outgoing_follow(state: &FederationState, base: &str, slug: &str, target_uri: &str) -> OutgoingFollowGate {
    if slug.is_empty() || target_uri.is_empty() {
        return OutgoingFollowGate::Open;
    }
    enum GateDb {
        Open,
        Existing(String, String),
        Hold(Vec<String>),
    }
    let slug_s = slug.to_owned();
    let tgt_s = target_uri.to_owned();
    let pre = state
        .db
        .run(move |conn| {
            let guards = list_guardians(conn, &slug_s).unwrap_or_default();
            if guards.is_empty() {
                return Ok(GateDb::Open);
            }
            let gf: Option<i64> = conn
                .query_row("SELECT gate_following FROM sites WHERE slug = ?", [&slug_s], |r| r.get(0))
                .optional()
                .ok()
                .flatten();
            if ward_gate_allowed(gf, true) {
                return Ok(GateDb::Open);
            }
            if guards.iter().any(|g| g == &tgt_s) || outgoing_is_mutual(conn, &slug_s, &tgt_s) {
                return Ok(GateDb::Open);
            }
            if let Some(seen) = outgoing_find_for(conn, &slug_s, &tgt_s) {
                let st = seen.str("status").unwrap_or_else(|| "pending".into());
                if st == "approved" {
                    return Ok(GateDb::Open);
                }
                if st == "pending" || st == "denied" {
                    return Ok(GateDb::Existing(seen.str("id").unwrap_or_default(), st));
                }
            }
            Ok(GateDb::Hold(guards))
        })
        .await
        .unwrap_or(GateDb::Open);

    let guardians = match pre {
        GateDb::Open => return OutgoingFollowGate::Open,
        GateDb::Existing(id, status) => return OutgoingFollowGate::Held { id, status },
        GateDb::Hold(g) => g,
    };

    let ward_actor = actor_id(base, slug);
    let target_doc = fetch_actor(state, base, target_uri, &[slug.to_owned()], "gate_follow").await;
    let ti = actor_info(target_doc.as_ref(), target_uri);
    let target_inbox = target_doc
        .as_ref()
        .and_then(|d| {
            d.get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .or_else(|| d.get("inbox").and_then(Value::as_str))
        })
        .map(str::to_owned);
    let id = format!("{ward_actor}#outfollow-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid());
    let now_ms = jiff::Timestamp::now().as_millisecond();

    let slug_s = slug.to_owned();
    let id_s = id.clone();
    let tgt_s = target_uri.to_owned();
    let inb_s = target_inbox.clone();
    let name_s = ti.name.clone();
    let handle_s = ti.handle.clone();
    let icon_s = ti.icon.clone();
    let guards_c = guardians.clone();
    let base_s = base.to_owned();
    let remote_guards: Vec<String> = state
        .db
        .run(move |conn| {
            outgoing_record_pending(
                conn,
                &slug_s,
                &id_s,
                &tgt_s,
                inb_s.as_deref(),
                &name_s,
                &handle_s,
                icon_s.as_deref(),
            );
            for g in &guards_c {
                record_attention_request(conn, &slug_s, g, &id_s, now_ms);
            }
            let remotes = guards_c
                .into_iter()
                .filter(|g| local_slug_of(conn, &base_s, g).is_none())
                .collect();
            Ok(remotes)
        })
        .await
        .unwrap_or_default();

    let follow_obj = json!({ "id": id, "type": "Follow", "actor": ward_actor, "object": target_uri });
    let slug_s = slug.to_owned();
    let pem: Option<String> = state
        .db
        .run(move |conn| Ok(get_or_create_keys(conn, &slug_s).ok().map(|(_, p)| p)))
        .await
        .ok()
        .flatten();
    if let Some(priv_pem) = pem {
        let decisive = super::guardianship::is_decisive(0, super::guardianship::follow_threshold(guardians.len()));
        for g in remote_guards {
            let st_c = state.clone();
            let b_c = base.to_owned();
            let sl_c = slug.to_owned();
            let wa = ward_actor.clone();
            let fo = follow_obj.clone();
            let p_c = priv_pem.clone();
            tokio::spawn(async move {
                let Some(ga) = fetch_actor(&st_c, &b_c, &g, &[sl_c.clone()], "outfollow_offer").await else { return };
                let ginbox = ga
                    .get("endpoints")
                    .and_then(|e| e.get("sharedInbox"))
                    .and_then(Value::as_str)
                    .or_else(|| ga.get("inbox").and_then(Value::as_str));
                let Some(ginbox) = ginbox else { return };
                let offer = json!({
                    "@context": *CONTEXT,
                    "id": format!("{wa}#outfollowoffer-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
                    "type": "Offer",
                    "actor": wa,
                    "to": [g],
                    "object": fo,
                    "shaer:followApproval": true,
                    "shaer:direction": "outgoing",
                    "shaer:decisive": decisive,
                });
                let _ = deliver_now_or_queue(&st_c, &sl_c, ginbox, &offer, &format!("{wa}#main-key"), &p_c).await;
            });
        }
    }
    OutgoingFollowGate::Held { id, status: "pending".into() }
}

#[derive(Clone, Debug)]
pub enum FollowOutcome {
    Ok { name: String, handle: String, actor: String, follow_id: String, pending: bool },
    Held { id: String, status: String },
    Error { error: &'static str, moved_to: Option<String> },
}

/// `followActor(site, handle, autoBoost, { approved })` uit `ap-following.js`.
pub async fn follow_actor(state: &FederationState, base: &str, slug: &str, handle: &str, auto_boost: bool, approved: bool) -> FollowOutcome {
    if base.is_empty() || slug.is_empty() {
        return FollowOutcome::Error { error: "config", moved_to: None };
    }
    let slug_s = slug.to_owned();
    let mv_site: Option<(Option<String>, String)> = state
        .db
        .run(move |conn| {
            conn.query_row("SELECT moved_to, title FROM sites WHERE slug = ?", [&slug_s], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_else(|| slug_s.clone())))
            })
            .optional()
        })
        .await
        .ok()
        .flatten();
    let Some((moved_to, site_title)) = mv_site else {
        return FollowOutcome::Error { error: "config", moved_to: None };
    };
    if let Some(m) = moved_refusal(moved_to.as_deref(), "follow") {
        return FollowOutcome::Error { error: "moved", moved_to: Some(m) };
    }

    let s = handle.trim();
    let actor_url = if (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
    {
        safe_url_str(s)
    } else if s.contains('@') {
        webfinger_resolve(&state.cfg, s).await
    } else if !s.is_empty() && s.contains('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-/".contains(c)) {
        resolve_ap_actor(&state.cfg, &format!("https://{}", s.trim_matches('/'))).await
    } else {
        None
    };
    let Some(actor_url) = actor_url else {
        return FollowOutcome::Error { error: "not_found", moved_to: None };
    };

    if !approved
        && let OutgoingFollowGate::Held { id, status } = gate_outgoing_follow(state, base, slug, &actor_url).await
    {
        return FollowOutcome::Held { id, status };
    }

    let (_, actor_opt) = signed_get_json(state, base, slug, &actor_url).await;
    let Some(actor) = actor_opt else {
        return FollowOutcome::Error { error: "unreachable", moved_to: None };
    };
    let Some(doc_id) = actor.get("id").and_then(Value::as_str).map(str::to_owned).filter(|v| !v.is_empty()) else {
        return FollowOutcome::Error { error: "unreachable", moved_to: None };
    };
    let Some(doc_inbox) = actor.get("inbox").and_then(Value::as_str).map(str::to_owned).filter(|v| !v.is_empty()) else {
        return FollowOutcome::Error { error: "unreachable", moved_to: None };
    };

    let ai = actor_info(Some(&actor), &doc_id);
    let slug_s = slug.to_owned();
    let id_s = doc_id.clone();
    let existing: Option<(Option<String>, i64, Option<String>)> = state
        .db
        .run(move |conn| {
            conn.query_row(
                "SELECT follow_id, COALESCE(auto_boost, 0), status FROM ap_following WHERE slug = ? AND actor_uri = ?",
                params![slug_s, id_s],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .await
        .ok()
        .flatten();
    if let Some((Some(fid), ab, st)) = existing {
        if auto_boost && ab == 0 {
            set_auto_boost(state, base, slug, &doc_id, true);
        }
        return FollowOutcome::Ok {
            name: ai.name,
            handle: ai.handle,
            actor: doc_id,
            follow_id: fid,
            pending: st.as_deref() == Some("pending"),
        };
    }

    let me = actor_id(base, slug);
    let follow_id = format!("{me}#follow-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid());
    let slug_s = slug.to_owned();
    let doc_id_s = doc_id.clone();
    let ai_c = ai.clone();
    let inb_s = doc_inbox.clone();
    let fid_s = follow_id.clone();
    let Ok((priv_pem, guards)) = state
        .db
        .run(move |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO ap_following (slug, actor_uri, handle, name, icon, url, inbox, follow_id, status, auto_boost, created_at)
                 VALUES (?,?,?,?,?,?,?,?,'pending',?,CURRENT_TIMESTAMP)",
                params![
                    slug_s,
                    doc_id_s,
                    ai_c.handle,
                    ai_c.name,
                    ai_c.icon,
                    ai_c.url,
                    inb_s,
                    fid_s,
                    if auto_boost { 1 } else { 0 }
                ],
            )?;
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let guards = list_guardians(conn, &slug_s).unwrap_or_default();
            Ok((pem, guards))
        })
        .await
    else {
        return FollowOutcome::Error { error: "config", moved_to: None };
    };

    let follow = json!({
        "@context": *CONTEXT,
        "id": follow_id,
        "type": "Follow",
        "actor": me,
        "object": doc_id,
    });
    let _ = deliver_now_or_queue(state, slug, &doc_inbox, &follow, &format!("{me}#main-key"), &priv_pem).await;
    if auto_boost {
        let st = state.clone();
        let b = base.to_owned();
        let sl = slug.to_owned();
        let d = doc_id.clone();
        tokio::spawn(async move {
            backfill_from_outbox(&st, &b, &sl, &d, 20).await;
        });
    }
    if !guards.is_empty() {
        let label = escape_html(if !ai.name.is_empty() { &ai.name } else if !ai.handle.is_empty() { &ai.handle } else { &doc_id });
        let st_title = escape_html(&site_title);
        for g in guards {
            let nid = format!("{me}/follow-notice/{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid());
            let notice = json!({
                "id": format!("{nid}#create"),
                "type": "Create",
                "actor": me,
                "to": [&g],
                "object": {
                    "id": nid,
                    "type": "Note",
                    "attributedTo": me,
                    "to": [&g],
                    "tag": [{ "type": "Mention", "href": g }],
                    "content": format!("<p>👀 {st_title} is now following {label}.</p>"),
                }
            });
            let st = state.clone();
            let b = base.to_owned();
            let sl = slug.to_owned();
            tokio::spawn(async move {
                let _ = deliver_to_actor(&st, &b, &sl, &g, notice).await;
            });
        }
    }

    let slug_s = slug.to_owned();
    let doc_id_s = doc_id.clone();
    let pending = state
        .db
        .run(move |conn| {
            let st: Option<String> = conn
                .query_row(
                    "SELECT status FROM ap_following WHERE slug = ? AND actor_uri = ?",
                    params![slug_s, doc_id_s],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(st.as_deref() == Some("pending"))
        })
        .await
        .unwrap_or(true);
    FollowOutcome::Ok {
        name: ai.name,
        handle: ai.handle,
        actor: doc_id,
        follow_id,
        pending,
    }
}

/// `performApprovedFollow(pending)` uit `ActivityPubService.js`.
pub async fn perform_approved_follow(state: &FederationState, base: &str, ward_slug: &str, target_uri: &str) -> Result<(), &'static str> {
    let acting = vec![ward_slug.to_owned()];
    let res = acting_as(acting, "goedgekeurde follow", follow_actor(state, base, ward_slug, target_uri, false, true)).await;
    match res {
        FollowOutcome::Error { error, .. } => Err(error),
        _ => Ok(()),
    }
}

/// `resolveRemoteActor(input, { asSlug })` uit `ap-following.js`.
pub async fn resolve_remote_actor(state: &FederationState, base: &str, input: &str, as_slug: Option<&str>) -> Option<Value> {
    let s = input.trim();
    let actor_url = if (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
    {
        safe_url_str(s)?
    } else {
        webfinger_resolve(&state.cfg, s).await?
    };
    let signers: Vec<String> = as_slug.filter(|v| !v.is_empty()).map(|v| vec![v.to_owned()]).unwrap_or_default();
    let actor = fetch_actor(state, base, &actor_url, &signers, "resolve_actor").await?;
    let id = actor.get("id").and_then(Value::as_str).filter(|v| !v.is_empty())?;
    let inbox = actor.get("inbox").and_then(Value::as_str).filter(|v| !v.is_empty())?;
    let ai = actor_info(Some(&actor), id);
    Some(json!({
        "actor_uri": id,
        "actor_name": ai.name,
        "actor_handle": ai.handle,
        "actor_url": ai.url,
        "actor_icon": ai.icon,
        "inbox": inbox,
    }))
}

async fn deliver_follow_undo(state: &FederationState, base: &str, slug: &str, actor_uri: &str, inbox: &str, follow_id: &str) {
    let me = actor_id(base, slug);
    let slug_s = slug.to_owned();
    let Ok(priv_pem) = state
        .db
        .run(move |conn| get_or_create_keys(conn, &slug_s).map(|(_, p)| p))
        .await
    else {
        return;
    };
    let undo = json!({
        "@context": *CONTEXT,
        "id": format!("{me}/undo/{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": "Undo",
        "actor": me,
        "object": {
            "id": follow_id,
            "type": "Follow",
            "actor": me,
            "object": actor_uri,
        }
    });
    let _ = deliver_now_or_queue(state, slug, inbox, &undo, &format!("{me}#main-key"), &priv_pem).await;
}

pub async fn retract_follow_request(state: &FederationState, base: &str, slug: &str, actor_uri: &str, follow_id: &str) -> Result<String, (u16, &'static str)> {
    if actor_uri.is_empty() || follow_id.is_empty() {
        return Err((400, "invalid_follow_retraction"));
    }
    let slug_s = slug.to_owned();
    let au_s = actor_uri.to_owned();
    let fid_s = follow_id.to_owned();
    let row: Option<(Option<String>, Option<String>, usize)> = state
        .db
        .run(move |conn| {
            let found: Option<(Option<String>, Option<String>)> = conn
                .query_row(
                    "SELECT follow_id, inbox FROM ap_following WHERE slug = ? AND actor_uri = ?",
                    params![slug_s, au_s],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((stored_fid, inbox)) = found else { return Ok(None) };
            if stored_fid.as_deref() != Some(&fid_s) {
                return Ok(None);
            }
            let ch = conn
                .execute(
                    "DELETE FROM ap_following WHERE slug = ? AND actor_uri = ? AND follow_id = ? AND status = 'pending'",
                    params![slug_s, au_s, fid_s],
                )
                .unwrap_or(0);
            Ok(Some((stored_fid, inbox, ch)))
        })
        .await
        .ok()
        .flatten();
    let Some((_, inbox, ch)) = row else {
        return Err((404, "sent_follow_request_not_found"));
    };
    if ch == 0 {
        return Err((404, "sent_follow_request_not_found"));
    }
    if let Some(inb) = inbox.filter(|s| !s.is_empty()) {
        deliver_follow_undo(state, base, slug, actor_uri, &inb, follow_id).await;
    }
    Ok(actor_uri.to_owned())
}

pub async fn unfollow_actor(state: &FederationState, base: &str, slug: &str, actor_uri: &str) {
    let slug_s = slug.to_owned();
    let au_s = actor_uri.to_owned();
    let row: Option<(Option<String>, Option<String>)> = state
        .db
        .run(move |conn| {
            let r: Option<(Option<String>, Option<String>)> = conn
                .query_row(
                    "SELECT inbox, follow_id FROM ap_following WHERE slug = ? AND actor_uri = ?",
                    params![slug_s, au_s],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let _ = conn.execute("DELETE FROM ap_following WHERE slug = ? AND actor_uri = ?", params![slug_s, au_s]);
            Ok(r)
        })
        .await
        .ok()
        .flatten();
    if let Some((Some(inbox), Some(fid))) = row
        && !inbox.is_empty()
        && !fid.is_empty()
    {
        let st = state.clone();
        let b = base.to_owned();
        let sl = slug.to_owned();
        let au = actor_uri.to_owned();
        tokio::spawn(async move {
            deliver_follow_undo(&st, &b, &sl, &au, &inbox, &fid).await;
        });
    }
}

pub fn meld_niet_langer_volger(state: &FederationState, base: &str, slug: &str, actor_uri: &str) {
    if base.is_empty() || slug.is_empty() || actor_uri.is_empty() {
        return;
    }
    let me = actor_id(base, slug);
    let reject = json!({
        "@context": *CONTEXT,
        "id": format!("{me}#reject-follow-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": "Reject",
        "actor": me,
        "to": [actor_uri],
        "object": { "type": "Follow", "actor": actor_uri, "object": me },
    });
    let st = state.clone();
    let b = base.to_owned();
    let sl = slug.to_owned();
    let au = actor_uri.to_owned();
    tokio::spawn(async move {
        let _ = deliver_to_actor(&st, &b, &sl, &au, reject).await;
    });
}

pub fn remove_follower(state: &FederationState, base: &str, slug: &str, id: i64) -> bool {
    let Ok(conn) = state.db.conn() else { return false };
    let actor_uri: Option<String> = conn
        .query_row("SELECT actor_uri FROM ap_followers WHERE slug = ? AND id = ?", params![slug, id], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    let ch = conn
        .execute("DELETE FROM ap_followers WHERE slug = ? AND id = ?", params![slug, id])
        .unwrap_or(0);
    if ch > 0
        && let Some(au) = actor_uri.filter(|s| !s.is_empty())
    {
        meld_niet_langer_volger(state, base, slug, &au);
    }
    ch > 0
}

pub async fn refresh_stale_displays(state: &FederationState, base: &str, slug: &str, dagen: i64, max: usize) -> (usize, usize) {
    let days = dagen.max(1);
    let slug_s = slug.to_owned();
    let uris: Vec<String> = state
        .db
        .run(move |conn| {
            let oud = format!("(display_at IS NULL OR display_at < datetime('now', '-{days} days'))");
            let sql = format!(
                "SELECT actor_uri FROM ap_followers WHERE slug = ?1 AND {oud}
                 UNION SELECT actor_uri FROM ap_following WHERE slug = ?1 AND status = 'accepted' AND {oud}
                 LIMIT ?2"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![slug_s, max as i64], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            Ok(rows)
        })
        .await
        .unwrap_or_default();

    let bekeken = uris.len();
    let mut ververst = 0usize;
    for uri in uris {
        let (st, doc_opt) = signed_get_json(state, base, slug, &uri).await;
        if let Some(doc) = doc_opt
            && doc.get("id").and_then(Value::as_str) == Some(uri.as_str())
            && doc.get("type").and_then(Value::as_str).is_some_and(|t| ACTOR_TYPES.contains(&t))
        {
            let u_s = uri.clone();
            let d_c = doc.clone();
            let n = state
                .db
                .run(move |conn| Ok(refresh_actor_display(conn, &u_s, &d_c)))
                .await
                .unwrap_or(0);
            if n > 0 {
                ververst += 1;
            }
        } else if (400..500).contains(&st) {
            let sl_s = slug.to_owned();
            let u_s = uri.clone();
            let _ = state
                .db
                .run(move |conn| {
                    let _ = conn.execute(
                        "UPDATE ap_followers SET display_at = CURRENT_TIMESTAMP WHERE slug = ? AND actor_uri = ?",
                        params![sl_s, u_s],
                    );
                    let _ = conn.execute(
                        "UPDATE ap_following SET display_at = CURRENT_TIMESTAMP WHERE slug = ? AND actor_uri = ?",
                        params![sl_s, u_s],
                    );
                    Ok(())
                })
                .await;
        }
    }
    (ververst, bekeken)
}

fn known_actor_sync(conn: &Connection, slug: &str, uri: &str) -> bool {
    let queries = [
        ("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ? LIMIT 1", true),
        ("SELECT 1 FROM ap_following WHERE slug = ? AND actor_uri = ? LIMIT 1", true),
        ("SELECT 1 FROM ap_timeline WHERE slug = ? AND author_uri = ? LIMIT 1", true),
        ("SELECT 1 FROM ap_mentions WHERE slug = ? AND actor_uri = ? LIMIT 1", true),
        ("SELECT 1 FROM ap_interactions WHERE actor_uri = ? LIMIT 1", false),
    ];
    for (sql, with_slug) in queries {
        let hit = if with_slug {
            conn.query_row(sql, params![slug, uri], |_| Ok(())).optional().ok().flatten().is_some()
        } else {
            conn.query_row(sql, [uri], |_| Ok(())).optional().ok().flatten().is_some()
        };
        if hit {
            return true;
        }
    }
    false
}

pub fn refresh_actors_on_request(state: &FederationState, base: &str, slug: &str, uris: &[String], max: usize) -> (usize, usize) {
    let now = jiff::Timestamp::now().as_millisecond();
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for u in uris {
        if u.len() >= 8 && u[..8].eq_ignore_ascii_case("https://") && seen.insert(u.clone()) {
            unique.push(u.clone());
        }
    }
    let mut gaan = Vec::new();
    if let Ok(conn) = state.db.conn() {
        let mut req_map = state.display_refresh.requested.lock().unwrap();
        for uri in unique {
            if gaan.len() >= max {
                break;
            }
            if req_map.get(&uri).is_some_and(|t| now - *t < 24 * 3600 * 1000) {
                continue;
            }
            if is_blocked_any(&conn, &uri) || !known_actor_sync(&conn, slug, &uri) {
                continue;
            }
            req_map.insert(uri.clone(), now);
            gaan.push(uri);
        }
    }
    let gevraagd = gaan.len();
    let overgeslagen = uris.len().saturating_sub(gevraagd);
    if !gaan.is_empty() {
        let st = state.clone();
        let b = base.to_owned();
        let sl = slug.to_owned();
        tokio::spawn(async move {
            for uri in gaan {
                let (_, doc_opt) = signed_get_json(&st, &b, &sl, &uri).await;
                if let Some(doc) = doc_opt
                    && doc.get("id").and_then(Value::as_str) == Some(uri.as_str())
                    && doc.get("type").and_then(Value::as_str).is_some_and(|t| ACTOR_TYPES.contains(&t))
                {
                    let u_s = uri.clone();
                    let d_c = doc.clone();
                    let _ = st.db.run(move |conn| Ok(refresh_actor_display(conn, &u_s, &d_c))).await;
                }
            }
        });
    }
    let _ = extract_emoji_tags;
    (gevraagd, overgeslagen)
}

/// `refreshStaleDisplaysSoon(slug)`: hooguit eens per uur per site op de achtergrond.
pub fn refresh_stale_displays_soon(state: &FederationState, base: &str, slug: &str) {
    if slug.is_empty() || base.is_empty() {
        return;
    }
    let now = jiff::Timestamp::now().as_millisecond();
    {
        let mut guard = state.display_refresh.last_site_refresh.lock().unwrap();
        if guard.get(slug).is_some_and(|t| now - *t < 3600 * 1000) {
            return;
        }
        guard.insert(slug.to_owned(), now);
    }
    let st = state.clone();
    let b = base.to_owned();
    let sl = slug.to_owned();
    tokio::spawn(async move {
        let acting = vec![sl.clone()];
        let _ = acting_as(acting, "avatars verversen", refresh_stale_displays(&st, &b, &sl, 7, 25)).await;
    });
}
