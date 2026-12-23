//! De inkomende ActivityPub-schakelkast (`services/ap-inbox.js`,
//! `dereferenceForwarded`, `handleMoveInbox`, `handleFollowApprovalInbox`,
//! `acceptGatedFollow`, `rejectGatedFollow` uit `ActivityPubService.js`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use url::Url;

use super::actor::{get_or_create_keys, list_guardians as list_guardian_uris};
use super::actor_id;
use super::cards::{
    FetchedNote, ResolvedCard, backfill_from_outbox, backfill_new_follower, fetch_note_ap, resolve_card,
    resolve_external_embed, resolve_quote,
};
use super::conversation_key::{context_of, conversation_key, participants_of};
use super::delivery::{deliver, deliver_now_or_queue};
use super::forget::{drop_boosts, forget_actor};
use super::guardianship::{
    available_set, declare_away, door_in_sky, door_subscribe, door_unsubscribe, follow_threshold, follows_decide,
    follows_get_pending, follows_record_pending, follows_remove, gatereq_parse, gatereq_record, get_follow_review,
    handle_guardianship_inbox, help_parse_marker, help_record, is_away, is_decisive, is_guardian_of_ward,
    is_help_request, is_wave, list_wards, object_has_guardians, one_answer, outgoing_decide, outgoing_get_pending,
    parse_end_time, parse_undo_relationship, record_attention_request, record_follow_review, remove_follow_review,
    withdraw_pending_follow,
};
use super::polls::{parse_poll, record_poll_ballot};
use super::signers::{MAX_SIGNERS, acting_as, is_blocked_any, note_owners, signer_in_audience};
use super::timeline::{
    ACTOR_TYPES, actor_info, actor_uri_of, belongs_in_timeline, content_warning, door_owner_slug, extract_emoji_tags,
    extract_link_json, find_thread_target, first_type, follower_insert_or_update, hub_is_invited, id_of,
    interaction_insert, is_actor_type, is_rejected_object, is_timeline_type, library_owner_slug, local_mention_slugs,
    local_post_exists, local_slug_of, luisteraar_add, luisteraar_remove, media_from_note, note_visibility,
    post_id_from_note_url, quote_href_of, refresh_actor_display, safe_url, safe_url_str, slug_from_actor_url,
    store_author_emoji, emoji_json_of, timeline_fields, tl_insert,
};
use super::transport::{SignedRequest, ap_get_json, asks_for_signature, fetch_actor, signed_get_json, verify_request};
use super::{CONTEXT, PUBLIC, is_truthy};
use crate::state::FederationState;
use crate::html_sanitize::{plain_moderation_reason, sanitize};
use crate::http::request::url_host;
use crate::js;
use crate::row::JsRow;
use crate::sites;

const DEREF_MISS_MS: i64 = 30 * 60 * 1000;
const DEREF_BUDGET_PER_MS: i64 = 10 * 60 * 1000;
const DEREF_BUDGET_MAX: usize = 30;
const SEEN_NOTES_DAYS: i64 = 30;

const GATED_TYPES: &[&str] = &[
    "Create", "Like", "Announce", "Follow", "Delete", "Undo", "Accept", "Reject", "Add", "Remove", "Update", "Flag",
    "Offer", "Move",
];

#[derive(Default)]
struct InboxMemory {
    deref_miss: HashMap<String, i64>,
    deref_lanes: HashMap<String, (i64, usize)>,
    seen_since_prune: usize,
}

#[derive(Default)]
pub struct InboxState {
    mem: Mutex<InboxMemory>,
}

impl InboxState {
    fn deref_key(uri: &str, claimed_actor: Option<&str>) -> String {
        let basis = match Url::parse(uri) {
            Ok(u) => format!("{}://{}{}", u.scheme(), url_host(&u).to_ascii_lowercase(), u.path()),
            Err(_) => uri.to_owned(),
        };
        match claimed_actor {
            Some(c) if !c.is_empty() => format!("{basis}\0{c}"),
            _ => basis,
        }
    }

    pub fn deref_recently_failed(&self, uri: &str, claimed_actor: Option<&str>, now_ms: i64) -> bool {
        let Ok(mut mem) = self.mem.lock() else { return false };
        let mut keys = vec![Self::deref_key(uri, None)];
        if let Some(c) = claimed_actor {
            keys.push(Self::deref_key(uri, Some(c)));
        }
        for k in keys {
            if let Some(&t) = mem.deref_miss.get(&k) {
                if now_ms - t > DEREF_MISS_MS {
                    mem.deref_miss.remove(&k);
                    continue;
                }
                return true;
            }
        }
        false
    }

    pub fn note_deref_failure(&self, uri: &str, claimed_actor: Option<&str>, now_ms: i64) {
        let Ok(mut mem) = self.mem.lock() else { return };
        if mem.deref_miss.len() > 500 {
            let mut entries: Vec<(String, i64)> = mem.deref_miss.iter().map(|(k, v)| (k.clone(), *v)).collect();
            entries.sort_by_key(|e| e.1);
            for (k, _) in entries.into_iter().take(250) {
                mem.deref_miss.remove(&k);
            }
        }
        mem.deref_miss.insert(Self::deref_key(uri, claimed_actor), now_ms);
    }

    pub fn deref_budget_left(&self, signer_id: &str, obj_id: &str, now_ms: i64) -> bool {
        let (Ok(su), Ok(ou)) = (Url::parse(signer_id), Url::parse(obj_id)) else {
            return false;
        };
        let lane = format!("{}>{}", url_host(&su).to_ascii_lowercase(), url_host(&ou).to_ascii_lowercase());
        let Ok(mut mem) = self.mem.lock() else { return false };
        let expired = mem.deref_lanes.get(&lane).is_none_or(|b| now_ms - b.0 > DEREF_BUDGET_PER_MS);
        if expired {
            if mem.deref_lanes.len() > 1000 {
                mem.deref_lanes.retain(|_, v| now_ms - v.0 <= DEREF_BUDGET_PER_MS);
            }
            mem.deref_lanes.insert(lane.clone(), (now_ms, 0));
        }
        let b = mem.deref_lanes.get_mut(&lane).expect("lane aanwezig");
        if b.1 >= DEREF_BUDGET_MAX {
            return false;
        }
        b.1 += 1;
        true
    }

    pub fn reset_for_tests(&self) {
        if let Ok(mut mem) = self.mem.lock() {
            mem.deref_miss.clear();
            mem.deref_lanes.clear();
        }
    }

    fn bump_seen_prune(&self) -> bool {
        let Ok(mut mem) = self.mem.lock() else { return false };
        mem.seen_since_prune += 1;
        if mem.seen_since_prune >= 500 {
            mem.seen_since_prune = 0;
            true
        } else {
            false
        }
    }
}

fn known_note_uri(conn: &rusqlite::Connection, base: &str, uri: &str) -> bool {
    if uri.is_empty() {
        return false;
    }
    let base = base.trim_end_matches('/');
    if !base.is_empty()
        && let Some(rest) = uri.strip_prefix(&format!("{base}/ap/notes/"))
    {
        let raw = rest.split(['?', '#']).next().unwrap_or("");
        if let Some(seg) = js::decode_uri_component(raw) {
            if conn.query_row("SELECT 1 FROM ap_outbox WHERE id = ?", [&seg], |_| Ok(())).ok().is_some() {
                return true;
            }
            if conn.query_row("SELECT 1 FROM posts WHERE id = ?", [&seg], |_| Ok(())).ok().is_some() {
                return true;
            }
        }
    }
    conn.query_row("SELECT 1 FROM ap_timeline WHERE id = ? LIMIT 1", [uri], |_| Ok(())).ok().is_some()
        || conn.query_row("SELECT 1 FROM ap_interactions WHERE object_uri = ? LIMIT 1", [uri], |_| Ok(())).ok().is_some()
        || conn.query_row("SELECT 1 FROM ap_seen_notes WHERE uri = ? LIMIT 1", [uri], |_| Ok(())).ok().is_some()
}

fn remember_note_uri(state: &FederationState, uri: &str) {
    if uri.is_empty() {
        return;
    }
    let uri_s = uri.to_owned();
    let prune = state.inbox_state.bump_seen_prune();
    let db = state.db.clone();
    if let Ok(conn) = db.conn() {
        let _ = conn.execute("INSERT OR IGNORE INTO ap_seen_notes (uri) VALUES (?)", [&uri_s]);
        if prune {
            let _ = conn.execute(
                &format!("DELETE FROM ap_seen_notes WHERE datetime(created_at) < datetime('now', '-{SEEN_NOTES_DAYS} days')"),
                [],
            );
        }
    }
}

enum DerefResult {
    OverBudget,
    Skipped,
    Fetched(Value),
}

async fn dereference_forwarded(
    state: &FederationState,
    base: &str,
    act: &Value,
    claimed_actor: &str,
    act_type: &str,
    slug_param: Option<&str>,
    signer_id: &str,
) -> DerefResult {
    if act_type != "Create" && act_type != "Update" {
        return DerefResult::Skipped;
    }
    let Some(o) = act.get("object") else { return DerefResult::Skipped };
    let Some(obj_id) = id_of(Some(o)).map(str::to_owned) else { return DerefResult::Skipped };
    if obj_id.len() < 8 || (!obj_id[..8].eq_ignore_ascii_case("https://") && state.cfg.ap_allow_hosts.is_empty()) {
        // In productie alleen https://; in testomgevingen (`AP_ALLOW_HOSTS`) ook http://127.0.0.1.
        if !obj_id[..8.min(obj_id.len())].eq_ignore_ascii_case("https://") {
            let allowed_local = Url::parse(&obj_id)
                .ok()
                .is_some_and(|u| state.cfg.ap_allow_hosts.contains(&url_host(&u).to_ascii_lowercase()));
            if !allowed_local {
                return DerefResult::Skipped;
            }
        }
    }
    let (Ok(ou), Ok(au)) = (Url::parse(&obj_id), Url::parse(claimed_actor)) else {
        return DerefResult::Skipped;
    };
    if url_host(&ou).to_ascii_lowercase() != url_host(&au).to_ascii_lowercase() {
        return DerefResult::Skipped;
    }
    let parent = match o.as_object().and_then(|m| id_of(m.get("inReplyTo"))) {
        Some(p) => p.to_owned(),
        None => return DerefResult::Skipped,
    };

    let base_s = base.to_owned();
    let p_clone = parent.clone();
    let known = state
        .db
        .run(move |conn| Ok(known_note_uri(conn, &base_s, &p_clone)))
        .await
        .unwrap_or(false);
    if !known {
        return DerefResult::Skipped;
    }
    let now_ms = jiff::Timestamp::now().as_millisecond();
    if state.inbox_state.deref_recently_failed(&obj_id, Some(claimed_actor), now_ms) {
        return DerefResult::Skipped;
    }
    if !state.inbox_state.deref_budget_left(signer_id, &obj_id, now_ms) {
        return DerefResult::OverBudget;
    }

    let (mut status, mut fetched) = ap_get_json(&state.cfg, &obj_id).await;
    let mut via_signed: Option<String> = None;
    if fetched.is_none() && asks_for_signature(status) {
        let base_s = base.to_owned();
        let parent_s = parent.clone();
        let sp = slug_param.map(str::to_owned);
        let pap = state.cfg.pap;
        let signers: Vec<String> = state
            .db
            .run(move |conn| {
                let mut list = Vec::new();
                if let Some(s) = sp {
                    list.push(s);
                }
                for owner in note_owners(conn, pap, &base_s, &parent_s) {
                    if !list.contains(&owner) {
                        list.push(owner);
                    }
                }
                if list.is_empty() && !pap {
                    let vis = sites::pap_site_visible(pap, "s.slug");
                    if let Ok(Some(first)) = conn.query_row(&format!("SELECT slug FROM sites s WHERE {vis} ORDER BY rowid LIMIT 1"), [], |r| r.get::<_, String>(0))
                        .optional()
                    {
                        list.push(first);
                    }
                }
                list.truncate(MAX_SIGNERS);
                Ok(list)
            })
            .await
            .unwrap_or_default();

        for slug in signers {
            let (st, doc) = acting_as(
                vec![slug.clone()],
                "doorgestuurd antwoord",
                signed_get_json(state, base, &slug, &obj_id),
            )
            .await;
            status = st;
            if doc.is_some() {
                fetched = doc;
                via_signed = Some(slug);
                break;
            }
            if !asks_for_signature(status) {
                break;
            }
        }
    }

    let Some(doc) = fetched.filter(|d| d.get("id").and_then(Value::as_str) == Some(obj_id.as_str())) else {
        state.inbox_state.note_deref_failure(&obj_id, None, now_ms);
        return DerefResult::Skipped;
    };
    let attributed = id_of(doc.get("attributedTo")).unwrap_or("");
    if attributed != claimed_actor {
        state.inbox_state.note_deref_failure(&obj_id, Some(claimed_actor), now_ms);
        return DerefResult::Skipped;
    }
    let real_parent = id_of(doc.get("inReplyTo")).unwrap_or("");
    if real_parent != parent {
        state.inbox_state.note_deref_failure(&obj_id, Some(claimed_actor), now_ms);
        return DerefResult::Skipped;
    }
    if let Some(slug) = via_signed {
        let base_s = base.to_owned();
        let pap = state.cfg.pap;
        let d_c = doc.clone();
        let allowed = state
            .db
            .run(move |conn| Ok(signer_in_audience(conn, pap, &base_s, &d_c, &slug)))
            .await
            .unwrap_or(false);
        if !allowed {
            return DerefResult::Skipped;
        }
    }
    DerefResult::Fetched(doc)
}

fn spawn_card_update(state: FederationState, base: String, o: Value, table: &'static str, slug: Option<String>, key_a: String, key_b: String) {
    tokio::spawn(async move {
        let Some(card) = resolve_card(&state, &base, &o).await else { return };
        let (col, json) = match card {
            ResolvedCard::Quote(j) => ("quote_json", j),
            ResolvedCard::Embed(j) => ("embed_json", j),
        };
        let _ = state
            .db
            .run(move |conn| {
                match table {
                    "ap_interactions" => {
                        let _ = conn.execute(
                            &format!("UPDATE ap_interactions SET {col} = ? WHERE kind = 'reply' AND post_id = ? AND actor_uri = ? AND object_uri = ?"),
                            rusqlite::params![json, slug.unwrap_or_default(), key_a, key_b],
                        );
                    }
                    "ap_mentions" => {
                        let _ = conn.execute(
                            &format!("UPDATE ap_mentions SET {col} = ? WHERE slug = ? AND object_uri = ?"),
                            rusqlite::params![json, slug.unwrap_or_default(), key_a],
                        );
                    }
                    _ => {}
                }
                Ok(())
            })
            .await;
    });
}

fn spawn_timeline_card(state: FederationState, base: String, o: Value, slugs: Vec<String>, note_id: String, has_quote: bool) {
    tokio::spawn(async move {
        let json_opt = if has_quote {
            resolve_quote(&state, &base, &o).await
        } else {
            let html = o.get("content").and_then(Value::as_str).unwrap_or("");
            resolve_external_embed(&state.cfg, html).await
        };
        let Some(json) = json_opt else { return };
        let col = if has_quote { "quote_json" } else { "embed_json" };
        let _ = state
            .db
            .run(move |conn| {
                for sl in slugs {
                    let _ = conn.execute(
                        &format!("UPDATE ap_timeline SET {col} = ? WHERE id = ? AND slug = ?"),
                        rusqlite::params![json, note_id, sl],
                    );
                }
                Ok(())
            })
            .await;
    });
}

fn spawn_refresh_cards_after_edit(state: FederationState, base: String, o: Value, oid: String, author: String, html: String, tables: Vec<&'static str>) {
    let plain = html.replace("&amp;", "&");
    tokio::spawn(async move {
        let card = resolve_card(&state, &base, &o).await;
        let _ = state
            .db
            .run(move |conn| {
                for table in tables {
                    let where_clause = match table {
                        "ap_timeline" => "id = ? AND author_uri = ?",
                        "ap_interactions" => "object_uri = ? AND actor_uri = ?",
                        "ap_mentions" => "object_uri = ? AND actor_uri = ? AND IFNULL(help_request, 0) = 0",
                        _ => continue,
                    };
                    if let Some(ref c) = card {
                        let (embed, quote) = match c {
                            ResolvedCard::Embed(j) => (Some(j.as_str()), None),
                            ResolvedCard::Quote(j) => (None, Some(j.as_str())),
                        };
                        let _ = conn.execute(
                            &format!("UPDATE {table} SET embed_json = ?, quote_json = ? WHERE {where_clause}"),
                            rusqlite::params![embed, quote, oid, author],
                        );
                    } else if let Ok(mut stmt) = conn.prepare(&format!("SELECT rowid AS rid, embed_json FROM {table} WHERE {where_clause}"))
                        && let Ok(rows) = stmt.query_map(rusqlite::params![oid, author], |r| {
                            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                        })
                    {
                        for (rid, ej) in rows.flatten() {
                            let url = ej
                                .as_deref()
                                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                                .and_then(|v| v.get("url").and_then(Value::as_str).map(str::to_owned));
                            if let Some(u) = url
                                && !plain.contains(&u)
                            {
                                let _ = conn.execute(&format!("UPDATE {table} SET embed_json = NULL WHERE rowid = ?"), [rid]);
                            }
                        }
                    }
                }
                Ok(())
            })
            .await;
    });
}

/// `acceptGatedFollow(pending)`.
pub async fn accept_gated_follow(state: &FederationState, base: &str, pending: &JsRow) {
    let slug = pending.str("ward_slug").unwrap_or_default();
    let follower_uri = pending.str("follower_uri").unwrap_or_default();
    let inbox = pending.str("follower_inbox").unwrap_or_default();
    let shared_inbox = pending.str("follower_shared_inbox");
    let fname = pending.str("follower_name").unwrap_or_default();
    let fhandle = pending.str("follower_handle").unwrap_or_default();
    let ficon = pending.str("follower_icon");
    let activity_json = pending.str("activity_json");
    if slug.is_empty() || follower_uri.is_empty() || inbox.is_empty() {
        return;
    }
    let me = actor_id(base, &slug);

    let slug_s = slug.clone();
    let fol_s = follower_uri.clone();
    let inb_s = inbox.clone();
    let sh_s = shared_inbox.clone();
    let me_s = me.clone();
    let (priv_pem, filled) = state
        .db
        .run(move |conn| {
            let ai = super::timeline::ActorInfo {
                name: fname,
                handle: fhandle,
                url: None,
                icon: ficon,
                emojis: None,
            };
            follower_insert_or_update(conn, &slug_s, &fol_s, &inb_s, sh_s.as_deref(), &ai);
            let _ = conn.execute(
                "UPDATE ap_followers SET gate_approved = 1 WHERE slug = ? AND actor_uri = ?",
                rusqlite::params![slug_s, fol_s],
            );
            let (_, priv_pem) = get_or_create_keys(conn, &slug_s)?;
            let filled = sh_s.as_deref().is_some_and(|sh| {
                conn.query_row(
                    "SELECT 1 FROM ap_followers WHERE slug = ? AND shared_inbox = ? AND actor_uri != ? LIMIT 1",
                    rusqlite::params![slug_s, sh, fol_s],
                    |_| Ok(()),
                )
                .ok()
                .is_some()
            });
            Ok((priv_pem, filled))
        })
        .await
        .unwrap_or_default();
    let original = activity_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| json!({ "type": "Follow", "actor": follower_uri, "object": me_s }));
    let accept = json!({
        "@context": *CONTEXT,
        "id": format!("{me}#accept-{}", jiff::Timestamp::now().as_millisecond()),
        "type": "Accept",
        "actor": me,
        "object": original,
    });
    let _ = deliver_now_or_queue(state, &slug, &inbox, &accept, &format!("{me}#main-key"), &priv_pem).await;
    if !filled {
        let st_c = state.clone();
        let b_c = base.to_owned();
        let target_inb = shared_inbox.unwrap_or(inbox);
        tokio::spawn(async move {
            backfill_new_follower(&st_c, &b_c, &slug, &target_inb).await;
        });
    }
}

/// `rejectGatedFollow(pending)`.
pub async fn reject_gated_follow(state: &FederationState, base: &str, pending: &JsRow) {
    let slug = pending.str("ward_slug").unwrap_or_default();
    let follower_uri = pending.str("follower_uri").unwrap_or_default();
    let inbox = pending.str("follower_inbox").unwrap_or_default();
    let activity_json = pending.str("activity_json");
    if slug.is_empty() || inbox.is_empty() {
        return;
    }
    let me = actor_id(base, &slug);
    let slug_s = slug.clone();
    let Ok(priv_pem) = state.db.run(move |conn| Ok(get_or_create_keys(conn, &slug_s)?.1)).await else { return };
    let original = activity_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .filter(|v| !v.is_null())
        .unwrap_or_else(|| json!({ "type": "Follow", "actor": follower_uri, "object": me }));
    let reject = json!({
        "@context": *CONTEXT,
        "id": format!("{me}#reject-{}", jiff::Timestamp::now().as_millisecond()),
        "type": "Reject",
        "actor": me,
        "object": original,
    });
    let _ = deliver_now_or_queue(state, &slug, &inbox, &reject, &format!("{me}#main-key"), &priv_pem).await;
}

/// Wat een antwoord van een guardian op een volgverzoek opleverde: de uitkomst
/// (`approved`, `rejected`, `waiting`, `gone`, of `sent` als een andere server
/// telt), of een fout met de uitkomst die al vaststond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FollowAnswer {
    Outcome(&'static str),
    Error { error: &'static str, outcome: Option<&'static str> },
}

/// `tallyFollowAnswer(id, guardianUri, decision)`: het antwoord van een
/// guardian tellen bij de ward die HIER woont, en doen wat eruit volgt (§5.3,
/// beide richtingen). None: dit is geen verzoek van een ward.
///
/// EEN PLEK, want dit stond er vier keer en maar een was compleet
/// (shaer-hyak): de web-PWA telde zelf, de app kreeg op Approve een 404
/// "no_such_offer", en een ja van een guardian elders op wat een kind wilde
/// volgen werd door niemand gelezen.
pub async fn tally_follow_answer(state: &FederationState, base: &str, id: &str, guardian_uri: &str, decision: &str) -> Option<FollowAnswer> {
    let dec = if decision == "reject" { "reject" } else { "approve" };
    let id_s = id.to_owned();
    let g_s = guardian_uri.to_owned();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    // (inkomend, uitkomst, rij) of een fout.
    let step: Option<Result<(bool, &'static str, Option<JsRow>), &'static str>> = state
        .db
        .run(move |conn| {
            let inkomend = follows_get_pending(conn, &id_s);
            let is_in = inkomend.is_some();
            let Some(verzoek) = inkomend.or_else(|| outgoing_get_pending(conn, &id_s)) else {
                return Ok(None);
            };
            let ward_slug = verzoek.str("ward_slug").unwrap_or_default();
            let alle = list_guardian_uris(conn, &ward_slug).unwrap_or_default();
            // Een gewone eigenaarspoort, geen ward.
            if alle.is_empty() {
                return Ok(None);
            }
            if !alle.iter().any(|g| g == &g_s) {
                return Ok(Some(Err("not_a_guardian")));
            }
            // Antwoorden is wat een guardian terugtelt (3.6), en de meerderheid
            // loopt over wie beschikbaar is (3.5). In die volgorde, anders telt
            // hij zelf niet mee.
            one_answer(conn, &g_s, now_ms);
            let set = available_set(conn, &ward_slug, &alle, now_ms);
            let (outcome, row) = if is_in {
                follows_decide(conn, &id_s, &g_s, dec, &set)
            } else {
                outgoing_decide(conn, &id_s, &g_s, dec, &set)
            };
            Ok(Some(Ok((is_in, outcome, row))))
        })
        .await
        .ok()
        .flatten();
    let (is_in, outcome, row) = match step? {
        Ok(t) => t,
        Err(e) => return Some(FollowAnswer::Error { error: e, outcome: None }),
    };
    if let Some(follow) = row {
        if is_in {
            if outcome == "approved" {
                accept_gated_follow(state, base, &follow).await;
            } else if outcome == "rejected" {
                reject_gated_follow(state, base, &follow).await;
            }
            if outcome == "approved" || outcome == "rejected" {
                let id_s = id.to_owned();
                let _ = state.db.run(move |conn| { follows_remove(conn, &id_s); Ok(()) }).await;
            }
        } else if outcome == "approved" {
            // Alleen een ja gaat de deur uit. Een nee blijft hier: de follow is
            // nooit verstuurd, dus er valt niets terug te draaien en niemand te
            // melden dat een kind naar hem vroeg. De rij blijft staan als het
            // besluit zelf.
            let ws = follow.str("ward_slug").unwrap_or_default();
            let tu = follow.str("target_uri").unwrap_or_default();
            if let Err(e) = super::following::perform_approved_follow(state, base, &ws, &tu).await {
                tracing::warn!("[AP] volgbesluit uitvoeren: {id} {e}");
                return Some(FollowAnswer::Error { error: "delivery", outcome: Some(outcome) });
            }
        }
    }
    Some(FollowAnswer::Outcome(outcome))
}

/// `answerFollowRequest(guardianSite, id, decision)`: een guardian HIER
/// antwoordt op een volgverzoek, uit de app (C2S) of uit de web-PWA. Woont de
/// ward elders, dan gaat het antwoord naar diens server en telt die; woont hij
/// hier, dan tellen we zelf. None als we het verzoek niet kennen.
pub async fn answer_follow_request(state: &FederationState, base: &str, guardian_slug: &str, id: &str, decision: &str) -> Option<FollowAnswer> {
    if guardian_slug.is_empty() || id.is_empty() {
        return None;
    }
    let sl = guardian_slug.to_owned();
    let id_s = id.to_owned();
    let review = state.db.run(move |conn| Ok(get_follow_review(conn, &sl, &id_s))).await.ok().flatten();
    if let Some(rev) = review {
        let ok = super::publish::send_follow_decision(
            state,
            base,
            guardian_slug,
            id,
            &rev.str("ward_uri").unwrap_or_default(),
            rev.str("ward_inbox").as_deref(),
            &rev.str("follower_uri").unwrap_or_default(),
            rev.str("follow_json").as_deref(),
            decision,
        )
        .await;
        if !ok {
            tracing::warn!("[AP] volgbesluit versturen: {id}");
            return Some(FollowAnswer::Error { error: "delivery", outcome: None });
        }
        let sl = guardian_slug.to_owned();
        let id_s = id.to_owned();
        let _ = state.db.run(move |conn| { remove_follow_review(conn, &sl, &id_s); Ok(()) }).await;
        return Some(FollowAnswer::Outcome(if decision == "reject" { "rejected" } else { "sent" }));
    }
    tally_follow_answer(state, base, id, &actor_id(base, guardian_slug), decision).await
}

async fn handle_follow_approval_inbox(state: &FederationState, base: &str, act: &Value, slug_param: Option<&str>) -> bool {
    let Some(ty) = first_type(act) else { return false };
    let Some(actor_uri) = id_of(act.get("actor")).map(str::to_owned) else { return false };

    if ty == "Offer" {
        let Some(fo) = act.get("object").filter(|o| o.is_object()) else { return false };
        if first_type(fo) != Some("Follow") {
            return false;
        }
        let Some(follow_id) = fo.get("id").and_then(Value::as_str).map(str::to_owned) else { return false };
        let Some(follower) = id_of(fo.get("actor")).map(str::to_owned) else { return false };
        let ward_uri = actor_uri;
        let mut recips: Vec<String> = match act.get("to") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        if let Some(sp) = slug_param {
            recips.push(actor_id(base, sp));
        }
        let uitgaand = act.get("shaer:direction").and_then(Value::as_str) == Some("outgoing") || follower == ward_uri;
        let doel = if uitgaand { id_of(fo.get("object")).map(str::to_owned) } else { None };

        let mut unique_slugs = Vec::new();
        for r in recips {
            if let Some(gs) = slug_from_actor_url(&r)
                && !unique_slugs.contains(&gs)
            {
                unique_slugs.push(gs);
            }
        }
        let mut stored = false;
        for gslug in unique_slugs {
            let gs = gslug.clone();
            let wu = ward_uri.clone();
            let guards_ward = state
                .db
                .run(move |conn| Ok(super::guardianship::get_relation(conn, &gs, "guardian", &wu)))
                .await
                .unwrap_or(false);
            if !guards_ward {
                continue;
            }
            let ward_doc = fetch_actor(state, base, &ward_uri, &[gslug.clone()], "follow_review").await;
            let ward_inbox = ward_doc.as_ref().and_then(|d| d.get("inbox")).and_then(Value::as_str).map(str::to_owned);
            let f_doc = fetch_actor(state, base, &follower, &[gslug.clone()], "follow_review").await;
            let fai = actor_info(f_doc.as_ref(), &follower);
            let d_doc = match doel.as_deref() {
                Some(d) => fetch_actor(state, base, d, &[gslug.clone()], "follow_review").await,
                None => None,
            };
            let dai = doel.as_deref().map(|d| actor_info(d_doc.as_ref(), d));
            let target_handle = dai.map(|i| i.handle);
            let fid_s = follow_id.clone();
            let wu_s = ward_uri.clone();
            let fol_s = follower.clone();
            let fo_json = js::stringify(fo);
            let dir_s = if uitgaand { "outgoing" } else { "incoming" };
            let doel_s = doel.clone();
            let _ = state
                .db
                .run(move |conn| {
                    record_follow_review(
                        conn,
                        &gslug,
                        &fid_s,
                        &wu_s,
                        ward_inbox.as_deref(),
                        &fol_s,
                        &fai.handle,
                        fai.icon.as_deref(),
                        &fo_json,
                        dir_s,
                        doel_s.as_deref(),
                        target_handle.as_deref(),
                    );
                    Ok(())
                })
                .await;
            stored = true;
        }
        return stored;
    }

    // Leg 4: I am the ward; a guardian decided. Dezelfde telling als de app en
    // het web, in beide richtingen (shaer-hyak): een ja op wat een kind wilde
    // volgen werd hier eerst door niemand gelezen.
    let Some(follow_id) = id_of(act.get("object")).map(str::to_owned) else { return false };
    let dec = if ty == "Reject" { "reject" } else { "approve" };
    // Alleen een echte guardian van deze ward beslist.
    match tally_follow_answer(state, base, &follow_id, &actor_uri, dec).await {
        None => false,
        Some(FollowAnswer::Error { error: "not_a_guardian", .. }) => false,
        Some(_) => true,
    }
}

/// `unfollowActor` + `followActor` voor `handle_move_inbox`.
async fn move_refollow(state: &FederationState, base: &str, slug: &str, old_uri: &str, new_uri: &str, auto_boost: bool) {
    let slug_s = slug.to_owned();
    let old_s = old_uri.to_owned();
    let old_row: Option<(Option<String>, Option<String>)> = state
        .db
        .run(move |conn| {
            let row = conn
                .query_row(
                    "SELECT inbox, follow_id FROM ap_following WHERE slug = ? AND actor_uri = ?",
                    rusqlite::params![slug_s, old_s],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()?;
            conn.execute("DELETE FROM ap_following WHERE slug = ? AND actor_uri = ?", rusqlite::params![slug_s, old_s])?;
            Ok(row)
        })
        .await
        .ok()
        .flatten();

    let me = actor_id(base, slug);
    let slug_s = slug.to_owned();
    let priv_pem: Option<String> = state
        .db
        .run(move |conn| Ok(get_or_create_keys(conn, &slug_s).ok().map(|(_, p)| p)))
        .await
        .ok()
        .flatten();
    if let (Some((Some(old_inb), Some(old_fid))), Some(pem)) = (old_row, priv_pem.as_deref()) {
        let undo = json!({
            "@context": *CONTEXT,
            "id": format!("{me}/undo-{}", jiff::Timestamp::now().as_millisecond()),
            "type": "Undo",
            "actor": me,
            "object": { "id": old_fid, "type": "Follow", "actor": me, "object": old_uri },
        });
        let _ = deliver_now_or_queue(state, slug, &old_inb, &undo, &format!("{me}#main-key"), pem).await;
    }

    let slug_s = slug.to_owned();
    let new_s = new_uri.to_owned();
    let already = state
        .db
        .run(move |conn| {
            Ok(conn
                .query_row("SELECT 1 FROM ap_following WHERE slug = ? AND actor_uri = ?", rusqlite::params![slug_s, new_s], |_| Ok(()))
                .optional()?
                .is_some())
        })
        .await
        .unwrap_or(false);
    if already {
        return;
    }

    // Poort voor een ward (`gateOutgoingFollow`), rekening houdend met het al
    // bijgewerkte `ap_guardianships`.
    let slug_s = slug.to_owned();
    let new_s = new_uri.to_owned();
    let held = state
        .db
        .run(move |conn| {
            let guards = list_guardian_uris(conn, &slug_s).unwrap_or_default();
            if guards.is_empty() {
                return Ok(false);
            }
            let gate_val: Option<i64> = conn
                .query_row("SELECT gate_following FROM sites WHERE slug = ?", [&slug_s], |r| r.get(0))
                .optional()?
                .flatten();
            if gate_val == Some(1) {
                return Ok(false);
            }
            if guards.iter().any(|g| g == &new_s) {
                return Ok(false);
            }
            let mutual = conn
                .query_row(
                    "SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ? AND gate_approved = 1",
                    rusqlite::params![slug_s, new_s],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if mutual {
                return Ok(false);
            }
            let status: Option<String> = conn
                .query_row(
                    "SELECT status FROM ap_pending_outgoing_follows WHERE ward_slug = ? AND target_uri = ?",
                    rusqlite::params![slug_s, new_s],
                    |r| r.get(0),
                )
                .optional()?;
            if status.as_deref() == Some("approved") {
                return Ok(false);
            }
            Ok(true)
        })
        .await
        .unwrap_or(false);
    if held {
        return;
    }

    let Some(actor_doc) = fetch_actor(state, base, new_uri, &[slug.to_owned()], "move_follow").await else { return };
    let Some(doc_id) = actor_doc.get("id").and_then(Value::as_str).map(str::to_owned) else { return };
    let Some(doc_inbox) = actor_doc.get("inbox").and_then(Value::as_str).map(str::to_owned) else { return };
    let ai = actor_info(Some(&actor_doc), &doc_id);
    let follow_id = format!("{me}#follow-{}", jiff::Timestamp::now().as_millisecond());

    let slug_s = slug.to_owned();
    let doc_id_s = doc_id.clone();
    let doc_inb_s = doc_inbox.clone();
    let fid_s = follow_id.clone();
    let _ = state
        .db
        .run(move |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO ap_following (slug, actor_uri, handle, name, icon, url, inbox, follow_id, status, auto_boost, created_at)
                 VALUES (?,?,?,?,?,?,?,?,'pending',?,CURRENT_TIMESTAMP)",
                rusqlite::params![
                    slug_s,
                    doc_id_s,
                    ai.handle,
                    ai.name,
                    ai.icon,
                    ai.url,
                    doc_inb_s,
                    fid_s,
                    if auto_boost { 1 } else { 0 }
                ],
            )?;
            Ok(())
        })
        .await;
    if let Some(pem) = priv_pem {
        let follow = json!({
            "@context": *CONTEXT,
            "id": follow_id,
            "type": "Follow",
            "actor": me,
            "object": doc_id,
        });
        let _ = deliver_now_or_queue(state, slug, &doc_inbox, &follow, &format!("{me}#main-key"), &pem).await;
        if auto_boost {
            let st_c = state.clone();
            let b_c = base.to_owned();
            let sl_c = slug.to_owned();
            tokio::spawn(async move {
                backfill_from_outbox(&st_c, &b_c, &sl_c, &doc_id, 20).await;
            });
        }
    }
}

async fn handle_move_inbox(state: &FederationState, base: &str, act: &Value, verified_actor: &str) -> u16 {
    let Some(old_uri) = id_of(act.get("object")).map(str::to_owned) else { return 400 };
    let Some(new_uri) = id_of(act.get("target")).map(str::to_owned) else { return 400 };
    if old_uri == new_uri {
        return 400;
    }
    if verified_actor.is_empty() || (verified_actor != old_uri && verified_actor != new_uri) {
        return 401;
    }
    let old_s = old_uri.clone();
    let new_s = new_uri.clone();
    let (rows, blocked) = state
        .db
        .run(move |conn| {
            let mut stmt = conn.prepare("SELECT slug, auto_boost FROM ap_following WHERE actor_uri = ?")?;
            let rows: Vec<(String, bool)> = stmt
                .query_map([&old_s], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0) != 0)))?
                .filter_map(Result::ok)
                .collect();
            let blocked = is_blocked_any(conn, &new_s);
            Ok((rows, blocked))
        })
        .await
        .unwrap_or((vec![], false));
    if rows.is_empty() || blocked {
        return 202;
    }
    let Some(target) = fetch_actor(state, base, &new_uri, &[], "move_target").await else { return 202 };
    let Some(target_id) = target.get("id").and_then(Value::as_str).map(str::to_owned) else { return 202 };
    let aka: Vec<&str> = match target.get("alsoKnownAs") {
        Some(Value::Array(a)) => a.iter().filter_map(|x| id_of(Some(x))).collect(),
        Some(v) => id_of(Some(v)).into_iter().collect(),
        None => vec![],
    };
    if !aka.contains(&old_uri.as_str()) {
        return 202;
    }

    // Eerst ap_guardianships bijwerken, daarna pas re-follow!
    let old_s = old_uri.clone();
    let new_s = new_uri.clone();
    let _ = state
        .db
        .run(move |conn| {
            let _ = conn.execute(
                "UPDATE ap_guardianships SET other_uri = ? WHERE other_uri = ? AND status = 'accepted'",
                rusqlite::params![new_s, old_s],
            );
            Ok(())
        })
        .await;
    for (slug, auto_boost) in rows {
        move_refollow(state, base, &slug, &old_uri, &target_id, auto_boost).await;
    }
    202
}

async fn handle_follow(state: &FederationState, base: &str, act: &Value, slug_param: Option<&str>, verified_id: Option<&str>) -> u16 {
    let Some(who) = id_of(act.get("actor")).map(str::to_owned) else { return 400 };
    let obj_uri = id_of(act.get("object")).unwrap_or("").to_owned();
    let base_s = base.to_owned();
    let obj_s = obj_uri.clone();
    let door_slug: Option<String> = state
        .db
        .run(move |conn| Ok(door_owner_slug(conn, &base_s, &obj_s)))
        .await
        .ok()
        .flatten();
    if let Some(dslug) = door_slug {
        let Some(remote) = fetch_actor(state, base, &who, &[], "door_follow").await else { return 202 };
        let Some(inb) = remote.get("inbox").and_then(Value::as_str).map(str::to_owned) else { return 202 };
        let sh = remote.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str).map(str::to_owned);
        let me = actor_id(base, &dslug);
        let dslug_c = dslug.clone();
        let who_c = who.clone();
        let inb_c = inb.clone();
        let (welkom, priv_pem) = state
            .db
            .run(move |conn| {
                let (_, priv_pem) = get_or_create_keys(conn, &dslug_c)?;
                let w = door_in_sky(conn, &dslug_c, &who_c);
                if w {
                    door_subscribe(conn, &dslug_c, &who_c, &inb_c, sh.as_deref());
                }
                Ok((w, priv_pem))
            })
            .await
            .unwrap_or_default();
        if priv_pem.is_empty() {
            return 202;
        }
        let reply = json!({
            "@context": *CONTEXT,
            "id": format!("{me}#{}-door-{}", if welkom { "accept" } else { "reject" }, jiff::Timestamp::now().as_millisecond()),
            "type": if welkom { "Accept" } else { "Reject" },
            "actor": me,
            "object": act,
        });
        let st_c = state.clone();
        tokio::spawn(async move {
            let _ = deliver(&st_c, &inb, &reply, &format!("{me}#main-key"), &priv_pem).await;
        });
        return 202;
    }

    let base_s = base.to_owned();
    let obj_s = obj_uri.clone();
    let lib_slug: Option<String> = state
        .db
        .run(move |conn| Ok(library_owner_slug(conn, &base_s, &obj_s)))
        .await
        .ok()
        .flatten();
    if let Some(lslug) = lib_slug {
        let Some(remote) = fetch_actor(state, base, &who, &[], "library_follow").await else { return 202 };
        let Some(inb) = remote.get("inbox").and_then(Value::as_str).map(str::to_owned) else { return 202 };
        let sh = remote.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str).map(str::to_owned);
        let fi = actor_info(Some(&remote), &who);
        let lslug_c = lslug.clone();
        let inb_c = inb.clone();
        let priv_pem: String = state
            .db
            .run(move |conn| {
                luisteraar_add(conn, &lslug_c, &who, &inb_c, sh.as_deref(), &fi);
                Ok(get_or_create_keys(conn, &lslug_c)?.1)
            })
            .await
            .unwrap_or_default();
        if priv_pem.is_empty() {
            return 202;
        }
        let me = actor_id(base, &lslug);
        let accept = json!({
            "@context": *CONTEXT,
            "id": format!("{me}#accept-library-{}", jiff::Timestamp::now().as_millisecond()),
            "type": "Accept",
            "actor": me,
            "object": act,
        });
        let st_c = state.clone();
        tokio::spawn(async move {
            let _ = deliver(&st_c, &inb, &accept, &format!("{me}#main-key"), &priv_pem).await;
        });
        return 202;
    }

    let slug: Option<String> = match slug_param {
        Some(s) => Some(s.to_owned()),
        None => {
            let base_s = base.to_owned();
            let obj_s = obj_uri.clone();
            state
                .db
                .run(move |conn| Ok(local_slug_of(conn, &base_s, &obj_s)))
                .await
                .ok()
                .flatten()
        }
    };
    let Some(slug) = slug else { return 400 };
    let slug_s = slug.clone();
    let pap = state.cfg.pap;
    if state
        .db
        .run(move |conn| sites::pap_site_suspended(conn, pap, &slug_s))
        .await
        .unwrap_or(false)
    {
        return 404;
    }
    let Some(remote) = fetch_actor(state, base, &who, &[slug.clone()], "follow").await else { return 202 };
    let Some(inb) = remote.get("inbox").and_then(Value::as_str).map(str::to_owned) else { return 202 };
    let slug_s = slug.clone();
    if state
        .db
        .run(move |conn| sites::pap_site_suspended(conn, pap, &slug_s))
        .await
        .unwrap_or(false)
    {
        return 404;
    }

    let sh = remote.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str).map(str::to_owned);
    let fi = actor_info(Some(&remote), &who);
    let follow_id = act
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{who}#follow-{}", jiff::Timestamp::now().as_millisecond()));

    enum GateChoice {
        WardGated { ward_guardians: Vec<String>, priv_pem: String },
        OwnerGated,
        AcceptNow { priv_pem: String, instance_filled: bool },
    }
    let slug_s = slug.clone();
    let who_s = who.clone();
    let inb_s = inb.clone();
    let sh_s = sh.clone();
    let fid_s = follow_id.clone();
    let fi_c = fi.clone();
    let act_c = act.clone();
    let hub_url = state.cfg.hub_url.clone();
    let ver_ok = verified_id == Some(who.as_str());
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let base_s = base.to_owned();

    let Ok(choice) = state
        .db
        .run(move |conn| {
            let guards = list_guardian_uris(conn, &slug_s).unwrap_or_default();
            if !guards.is_empty() && !guards.iter().any(|g| g == &who_s) {
                follows_record_pending(
                    conn,
                    &fid_s,
                    &slug_s,
                    &who_s,
                    &inb_s,
                    sh_s.as_deref(),
                    &fi_c.name,
                    &fi_c.handle,
                    fi_c.icon.as_deref(),
                    &act_c,
                    "any",
                );
                let (_, pem) = get_or_create_keys(conn, &slug_s)?;
                for g in &guards {
                    record_attention_request(conn, &slug_s, g, &fid_s, now_ms);
                }
                return Ok(GateChoice::WardGated { ward_guardians: guards, priv_pem: pem });
            }
            let owner_gate: i64 = conn
                .query_row("SELECT COALESCE(approve_followers, 0) FROM sites WHERE slug = ?", [&slug_s], |r| r.get(0))
                .unwrap_or(0);
            let pre_approved = ver_ok && hub_is_invited(conn, &hub_url, &slug_s, &who_s);
            if owner_gate != 0 && !pre_approved {
                follows_record_pending(
                    conn,
                    &fid_s,
                    &slug_s,
                    &who_s,
                    &inb_s,
                    sh_s.as_deref(),
                    &fi_c.name,
                    &fi_c.handle,
                    fi_c.icon.as_deref(),
                    &act_c,
                    "owner",
                );
                return Ok(GateChoice::OwnerGated);
            }
            follower_insert_or_update(conn, &slug_s, &who_s, &inb_s, sh_s.as_deref(), &fi_c);
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let instance_filled = sh_s.as_deref().is_some_and(|sh_u| {
                conn.query_row(
                    "SELECT 1 FROM ap_followers WHERE slug = ? AND shared_inbox = ? AND actor_uri != ? LIMIT 1",
                    rusqlite::params![slug_s, sh_u, who_s],
                    |_| Ok(()),
                )
                .ok()
                .is_some()
            });
            let _ = base_s;
            Ok(GateChoice::AcceptNow { priv_pem: pem, instance_filled })
        })
        .await
    else {
        return 202;
    };

    match choice {
        GateChoice::OwnerGated => 202,
        GateChoice::WardGated { ward_guardians, priv_pem } => {
            let ward_actor = actor_id(base, &slug);
            let follow_obj = json!({ "id": follow_id, "type": "Follow", "actor": who, "object": ward_actor });
            let decisive = is_decisive(0, follow_threshold(ward_guardians.len()));
            let prefix = format!("{}/", base.trim_end_matches('/'));
            for g in ward_guardians {
                let g_local = if g.starts_with(&prefix) {
                    let gs = g.clone();
                    state
                        .db
                        .run(move |conn| {
                            Ok(slug_from_actor_url(&gs)
                                .filter(|s| conn.query_row("SELECT 1 FROM sites WHERE slug = ?", [s], |_| Ok(())).ok().is_some())
                                .is_some())
                        })
                        .await
                        .unwrap_or(false)
                } else {
                    false
                };
                if !g_local {
                    let st_c = state.clone();
                    let b_c = base.to_owned();
                    let sl_c = slug.clone();
                    let wa = ward_actor.clone();
                    let fo = follow_obj.clone();
                    let pem = priv_pem.clone();
                    tokio::spawn(async move {
                        let Some(ga) = fetch_actor(&st_c, &b_c, &g, &[sl_c.clone()], "follow_offer").await else { return };
                        let ginbox = ga
                            .get("endpoints")
                            .and_then(|e| e.get("sharedInbox"))
                            .and_then(Value::as_str)
                            .or_else(|| ga.get("inbox").and_then(Value::as_str));
                        let Some(ginbox) = ginbox else { return };
                        let offer = json!({
                            "@context": *CONTEXT,
                            "id": format!("{wa}#followoffer-{}", jiff::Timestamp::now().as_millisecond()),
                            "type": "Offer",
                            "actor": wa,
                            "to": [g],
                            "object": fo,
                            "shaer:followApproval": true,
                            "shaer:decisive": decisive,
                        });
                        let _ = deliver_now_or_queue(&st_c, &sl_c, ginbox, &offer, &format!("{wa}#main-key"), &pem).await;
                    });
                }
            }
            202
        }
        GateChoice::AcceptNow { priv_pem, instance_filled } => {
            let me = actor_id(base, &slug);
            let accept = json!({
                "@context": *CONTEXT,
                "id": format!("{me}#accept-{}", jiff::Timestamp::now().as_millisecond()),
                "type": "Accept",
                "actor": me,
                "object": act,
            });
            let st_c = state.clone();
            let inb_c = inb.clone();
            tokio::spawn(async move {
                let _ = deliver(&st_c, &inb_c, &accept, &format!("{me}#main-key"), &priv_pem).await;
            });
            if !instance_filled {
                let st_c = state.clone();
                let b_c = base.to_owned();
                let target_inb = sh.unwrap_or(inb);
                tokio::spawn(async move {
                    backfill_new_follower(&st_c, &b_c, &slug, &target_inb).await;
                });
            }
            202
        }
    }
}

async fn handle_undo(state: &FederationState, base: &str, act: &Value, slug_param: Option<&str>, verified: Option<&Value>) -> u16 {
    let Some(obj) = act.get("object").filter(|o| o.is_object()) else { return 202 };
    let ot = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let who = id_of(act.get("actor")).map(str::to_owned);
    if ot == "Follow" {
        let target = id_of(obj.get("object")).unwrap_or("").to_owned();
        let orig_actor = id_of(obj.get("actor")).map(str::to_owned);
        let obj_id = obj.get("id").and_then(Value::as_str).map(str::to_owned);
        let base_s = base.to_owned();
        let sp = slug_param.map(str::to_owned);
        let ver_c = verified.cloned();
        let _ = state
            .db
            .run(move |conn| {
                let Some(wie) = who.as_deref() else { return Ok(()) };
                if let Some(dslug) = door_owner_slug(conn, &base_s, &target) {
                    door_unsubscribe(conn, &dslug, wie);
                    return Ok(());
                }
                if let Some(lslug) = library_owner_slug(conn, &base_s, &target)
                    && luisteraar_remove(conn, &lslug, wie)
                {
                    return Ok(());
                }
                let Some(slug) = slug_from_actor_url(&target) else { return Ok(()) };
                if target != actor_id(&base_s, &slug) || sp.as_deref().is_some_and(|s| s != slug) {
                    return Ok(());
                }
                if orig_actor.as_deref().is_some_and(|o| o != wie) {
                    return Ok(());
                }
                if let Some(ref fid) = obj_id
                    && withdraw_pending_follow(conn, fid, &slug, wie)
                {
                    return Ok(());
                }
                let _ = conn.execute("DELETE FROM ap_followers WHERE slug = ? AND actor_uri = ?", rusqlite::params![slug, wie]);
                let _ = ver_c;
                Ok(())
            })
            .await;
        return 202;
    }

    if ot == "Like" || ot == "Announce" {
        let tgt_id = id_of(obj.get("object")).map(str::to_owned);
        let base_s = base.to_owned();
        let ot_low = ot.to_ascii_lowercase();
        let ver_c = verified.cloned();
        let _ = state
            .db
            .run(move |conn| {
                let Some(wie) = who.as_deref() else { return Ok(()) };
                if let Some(ref tid) = tgt_id {
                    if let Some(pid) = post_id_from_note_url(tid, &base_s) {
                        let _ = conn.execute(
                            "DELETE FROM ap_interactions WHERE kind = ? AND post_id = ? AND actor_uri = ?",
                            rusqlite::params![ot_low, pid, wie],
                        );
                    }
                    if ot_low == "announce" {
                        let mut handles = HashSet::new();
                        handles.insert(actor_info(ver_c.as_ref(), wie).handle);
                        if let Ok(mut stmt) = conn.prepare("SELECT handle FROM ap_following WHERE actor_uri = ? AND handle IS NOT NULL")
                            && let Ok(rows) = stmt.query_map([wie], |r| r.get::<_, Option<String>>(0))
                        {
                            for h in rows.flatten().flatten() {
                                handles.insert(h);
                            }
                        }
                        for h in handles {
                            drop_boosts(conn, &h, Some(tid));
                        }
                    }
                }
                Ok(())
            })
            .await;
    }
    202
}

async fn resolve_actor(state: &FederationState, base: &str, verified: Option<&Value>, uri: &str) -> Option<Value> {
    if let Some(v) = verified
        && v.get("id").and_then(Value::as_str) == Some(uri)
    {
        return Some(v.clone());
    }
    fetch_actor(state, base, uri, &[], "inbox_actor").await
}

async fn handle_create(state: &FederationState, base: &str, act: &Value, slug_param: Option<&str>, verified: Option<&Value>) -> u16 {
    let Some(o) = act.get("object").filter(|x| x.is_object()) else { return 202 };
    if !is_timeline_type(o.get("type").and_then(Value::as_str)) {
        return 202;
    }
    let actor_uri = id_of(act.get("actor")).map(str::to_owned);
    let is_local_actor = actor_uri.as_deref().is_some_and(|au| slug_param.is_some_and(|sp| au == actor_id(base, sp)));

    if o.get("name").is_some_and(is_truthy)
        && o.get("inReplyTo").is_some_and(is_truthy)
        && let Some(ref au) = actor_uri
        && !is_local_actor
    {
        let in_reply = id_of(o.get("inReplyTo")).unwrap_or("").to_owned();
        let seg = post_id_from_note_url(&in_reply, base);
        if let Some(seg_s) = seg {
            let pap = state.cfg.pap;
            let au_s = au.clone();
            let raw_choice = o["name"].clone();
            let handled = state
                .db
                .run(move |conn| {
                    if !local_post_exists(conn, pap, &seg_s) {
                        return Ok(false);
                    }
                    Ok(record_poll_ballot(conn, &seg_s, &au_s, &raw_choice))
                })
                .await
                .unwrap_or(false);
            if handled {
                return 202;
            }
        }
    }

    let in_reply_to = id_of(o.get("inReplyTo")).unwrap_or("").to_owned();
    let base_s = base.to_owned();
    let pap = state.cfg.pap;
    let au_c = actor_uri.clone();
    let in_r_c = in_reply_to.clone();
    let reply_info: Option<(String, String, Option<String>, bool)> = state
        .db
        .run(move |conn| {
            let tgt = find_thread_target(conn, pap, &in_r_c, &base_s);
            let Some((post_id, parent_uri)) = tgt else { return Ok(None) };
            let post_owner: Option<String> = conn
                .query_row(
                    "SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ?",
                    [&post_id],
                    |r| r.get(0),
                )
                .optional()?;
            let own_post = post_owner.is_some()
                && au_c.as_deref().and_then(|u| local_slug_of(conn, &base_s, u)).as_deref() == post_owner.as_deref();
            Ok(Some((post_id, parent_uri, post_owner, own_post)))
        })
        .await
        .ok()
        .flatten();

    let oid = o.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let has_tgt = reply_info.is_some();
    let post_owner = reply_info.as_ref().and_then(|r| r.2.clone());

    if let (Some((post_id, parent_uri, _, own_post)), Some(au)) = (&reply_info, actor_uri.as_deref())
        && !is_local_actor
        && !*own_post
    {
        let doc = resolve_actor(state, base, verified, au).await;
        let ai = actor_info(doc.as_ref(), au);
        let html = sanitize(o.get("content").and_then(Value::as_str).unwrap_or(""));
        let oid_s = oid.clone();
        let pid_s = post_id.clone();
        let par_s = parent_uri.clone();
        let au_s = au.to_owned();
        let vis = note_visibility(o);
        let ej = extract_emoji_tags(o.get("tag"));
        let aej = emoji_json_of(ai.emojis.as_ref());
        let mj = media_from_note(o);
        let pub_s = o.get("published").and_then(Value::as_str).map(str::to_owned);
        let tombstone = state
            .db
            .run(move |conn| {
                if is_rejected_object(conn, &oid_s) {
                    return Ok(true);
                }
                interaction_insert(
                    conn,
                    "reply",
                    &pid_s,
                    &oid_s,
                    &au_s,
                    &ai,
                    Some(&html),
                    pub_s.as_deref(),
                    Some(&par_s),
                    vis,
                    ej.as_deref(),
                    aej.as_deref(),
                );
                if mj != "[]" {
                    let _ = conn.execute(
                        "UPDATE ap_interactions SET media_json = ? WHERE kind = 'reply' AND post_id = ? AND actor_uri = ? AND object_uri = ?",
                        rusqlite::params![mj, pid_s, au_s, oid_s],
                    );
                }
                Ok(false)
            })
            .await
            .unwrap_or(false);
        if tombstone {
            return 202;
        }
        spawn_card_update(
            state.clone(),
            base.to_owned(),
            o.clone(),
            "ap_interactions",
            Some(post_id.clone()),
            au.to_owned(),
            oid.clone(),
        );
    }

    if !has_tgt
        && let Some(au) = actor_uri.as_deref()
        && !is_local_actor
        && belongs_in_timeline(o)
    {
        let au_s = au.to_owned();
        let subs: Vec<String> = state
            .db
            .run(move |conn| {
                let vis = sites::pap_site_visible(pap, "f.slug");
                let Ok(mut stmt) = conn.prepare(&format!("SELECT slug FROM ap_following f WHERE actor_uri = ? AND {vis}")) else {
                    return Ok(vec![]);
                };
                Ok(stmt.query_map([&au_s], |r| r.get::<_, String>(0))?.filter_map(Result::ok).collect())
            })
            .await
            .unwrap_or_default();
        if !subs.is_empty() {
            let doc = resolve_actor(state, base, verified, au).await;
            let ai = actor_info(doc.as_ref(), au);
            let (html, atts, tl_url) = timeline_fields(o);
            let media = js::stringify(&Value::Array(atts));
            let poll = parse_poll(o);
            let cw = content_warning(o);
            let vis = note_visibility(o);
            let nsfw = o.get("sensitive").is_some_and(is_truthy);
            let has_g = object_has_guardians(o);
            let ej = extract_emoji_tags(o.get("tag"));
            let lj = extract_link_json(o);
            let pub_s = o.get("published").and_then(Value::as_str).map(str::to_owned);
            let oid_s = oid.clone();
            let au_s = au.to_owned();
            let subs_c = subs.clone();
            let _ = state
                .db
                .run(move |conn| {
                    for s in &subs_c {
                        tl_insert(
                            conn,
                            &oid_s,
                            s,
                            &au_s,
                            &ai,
                            &html,
                            tl_url.as_deref(),
                            pub_s.as_deref(),
                            &media,
                            nsfw,
                            cw.as_deref(),
                            vis,
                        );
                        if has_g {
                            let _ = conn.execute(
                                "UPDATE ap_timeline SET has_guardians = 1 WHERE id = ? AND slug = ?",
                                rusqlite::params![oid_s, s],
                            );
                        }
                        if let Some(ref e) = ej {
                            let _ = conn.execute(
                                "UPDATE ap_timeline SET emoji_json = ? WHERE id = ? AND slug = ?",
                                rusqlite::params![e, oid_s, s],
                            );
                        }
                        store_author_emoji(conn, &oid_s, s, &ai);
                        if let Some(ref l) = lj {
                            let _ = conn.execute(
                                "UPDATE ap_timeline SET link_json = ? WHERE id = ? AND slug = ?",
                                rusqlite::params![l, oid_s, s],
                            );
                        }
                        if let Some(ref p) = poll {
                            let _ = conn.execute(
                                "UPDATE ap_timeline SET poll_json = ? WHERE id = ? AND slug = ?",
                                rusqlite::params![js::stringify(p), oid_s, s],
                            );
                        }
                    }
                    Ok(())
                })
                .await;
            spawn_timeline_card(
                state.clone(),
                base.to_owned(),
                o.clone(),
                subs,
                oid.clone(),
                quote_href_of(o).is_some(),
            );
        }
    }

    if !has_tgt
        && let Some(au) = actor_uri.as_deref()
        && !is_local_actor
        && !oid.is_empty()
        && !in_reply_to.is_empty()
        && note_visibility(o) != "direct"
    {
        let au_s = au.to_owned();
        let followed = state
            .db
            .run(move |conn| {
                Ok(conn
                    .query_row("SELECT 1 FROM ap_following WHERE actor_uri = ? LIMIT 1", [&au_s], |_| Ok(()))
                    .optional()?
                    .is_some())
            })
            .await
            .unwrap_or(false);
        if followed {
            remember_note_uri(state, &oid);
        }
    }

    if !has_tgt
        && let Some(au) = actor_uri.as_deref()
        && !is_local_actor
        && let Some((kind, note_uri)) = help_parse_marker(o)
    {
        let nu = note_uri.clone();
        let ward_uri: Option<String> = state
            .db
            .run(move |conn| {
                Ok(conn
                    .query_row(
                        "SELECT actor_uri FROM ap_mentions WHERE object_uri = ? AND help_request = 1 LIMIT 1",
                        [&nu],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?)
            })
            .await
            .ok()
            .flatten();
        if let Some(wu) = ward_uri
            && is_guardian_of_ward(state, base, au, &wu).await
        {
            let doc = resolve_actor(state, base, verified, au).await;
            let ai = actor_info(doc.as_ref(), au);
            let au_s = au.to_owned();
            let _ = state
                .db
                .run(move |conn| {
                    help_record(conn, &note_uri, &au_s, kind, Some(&ai.handle));
                    Ok(())
                })
                .await;
        }
    }

    if let Some(au) = actor_uri.as_deref()
        && !is_local_actor
        && !oid.is_empty()
    {
        let tags_c = o.get("tag").cloned();
        let base_s = base.to_owned();
        let au_s = au.to_owned();
        let slugs: Vec<String> = state
            .db
            .run(move |conn| {
                let own_slug = local_slug_of(conn, &base_s, &au_s);
                let list = local_mention_slugs(conn, pap, tags_c.as_ref(), &base_s)
                    .into_iter()
                    .filter(|s| post_owner.as_deref() != Some(s.as_str()) && own_slug.as_deref() != Some(s.as_str()))
                    .collect();
                Ok(list)
            })
            .await
            .unwrap_or_default();
        if !slugs.is_empty() {
            let doc = resolve_actor(state, base, verified, au).await;
            let ai = actor_info(doc.as_ref(), au);
            let html = sanitize(o.get("content").and_then(Value::as_str).unwrap_or(""));
            let help = is_help_request(o);
            let wave = is_wave(o);
            let has_g = object_has_guardians(o);
            let away = is_away(o);
            let end_until = parse_end_time(o.get("endTime"));
            let gatereq_feat = gatereq_parse(o);
            let ouder = id_of(o.get("inReplyTo")).and_then(safe_url_str);
            let vis = note_visibility(o);
            let note_url = safe_url(o.get("url"));
            let pub_s = o.get("published").and_then(Value::as_str).map(str::to_owned);
            let ej = extract_emoji_tags(o.get("tag"));
            let aej = emoji_json_of(ai.emojis.as_ref());
            let mj = media_from_note(o);
            let ctx_s = context_of(o);
            let now_ms = jiff::Timestamp::now().as_millisecond();

            let mut inserted_slugs = Vec::new();
            for slug in slugs {
                let ander = if vis == "direct" {
                    participants_of(o, au, &actor_id(base, &slug))
                } else {
                    vec![au.to_owned()]
                };
                let conv = {
                    let k = conversation_key(&ander);
                    if k.is_empty() { au.to_owned() } else { k }
                };
                let ander_json = js::stringify(&json!(ander));
                let sl_c = slug.clone();
                let oid_c = oid.clone();
                let nu_c = note_url.clone();
                let au_c = au.to_owned();
                let ai_c = ai.clone();
                let html_c = html.clone();
                let pub_c = pub_s.clone();
                let oud_c = ouder.clone();
                let ej_c = ej.clone();
                let aej_c = aej.clone();
                let mj_c = mj.clone();
                let ctx_c = ctx_s.clone();
                let gfeat_c = gatereq_feat.clone();
                let changed = state
                    .db
                    .run(move |conn| {
                        if away
                            && list_guardian_uris(conn, &sl_c).unwrap_or_default().iter().any(|g| g == &au_c)
                            && let Some(until) = end_until.filter(|&u| u > now_ms)
                        {
                            declare_away(conn, &sl_c, &au_c, until);
                        }
                        if let Some(ref feat) = gfeat_c
                            && list_wards(conn, &sl_c).iter().any(|w| w == &au_c)
                        {
                            gatereq_record(conn, &sl_c, &au_c, feat, Some(&oid_c));
                        }
                        let ch = conn
                            .execute(
                                "INSERT OR IGNORE INTO ap_mentions (slug, object_uri, note_url, actor_uri, actor_name, actor_handle, actor_icon, actor_url, content, published, in_reply_to, help_request, wave, has_guardians, emoji_json, actor_emoji_json, media_json, conv, participants, context, visibility, created_at)
                                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                                rusqlite::params![
                                    sl_c,
                                    oid_c,
                                    nu_c,
                                    au_c,
                                    ai_c.name,
                                    ai_c.handle,
                                    ai_c.icon,
                                    ai_c.url,
                                    html_c,
                                    pub_c,
                                    oud_c,
                                    if help { 1 } else { 0 },
                                    if wave { 1 } else { 0 },
                                    if has_g { 1 } else { 0 },
                                    ej_c,
                                    aej_c,
                                    mj_c,
                                    conv,
                                    ander_json,
                                    ctx_c,
                                    vis
                                ],
                            )
                            .unwrap_or(0);
                        Ok(ch > 0)
                    })
                    .await
                    .unwrap_or(false);
                if changed {
                    inserted_slugs.push(slug);
                }
            }
            for slug in inserted_slugs {
                spawn_card_update(
                    state.clone(),
                    base.to_owned(),
                    o.clone(),
                    "ap_mentions",
                    Some(slug),
                    oid.clone(),
                    String::new(),
                );
            }
        }
    }
    202
}

async fn handle_update_note(state: &FederationState, base: &str, act: &Value, claimed_actor: &str) -> u16 {
    let Some(o) = act.get("object").filter(|x| x.is_object()) else { return 202 };
    let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
    if !matches!(ty, "Note" | "Article" | "Question") {
        return 202;
    }
    let Some(oid) = o.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned) else {
        return 202;
    };
    if claimed_actor.is_empty() {
        return 202;
    }
    let html = sanitize(o.get("content").and_then(Value::as_str).unwrap_or(""));
    let media = media_from_note(o);
    let nsfw = if o.get("sensitive").is_some_and(is_truthy) { 1 } else { 0 };
    let cw = content_warning(o);
    let url_s = o.get("url").and_then(Value::as_str).map(str::to_owned);
    let poll = parse_poll(o);
    let ej = extract_emoji_tags(o.get("tag"));

    let oid_s = oid.clone();
    let actor_s = claimed_actor.to_owned();
    let html_s = html.clone();
    let edited: Vec<&'static str> = state
        .db
        .run(move |conn| {
            let mut before: [Option<String>; 3] = [None, None, None];
            let queries = [
                ("ap_timeline", "SELECT content FROM ap_timeline WHERE id = ? AND author_uri = ? LIMIT 1"),
                ("ap_interactions", "SELECT content FROM ap_interactions WHERE object_uri = ? AND actor_uri = ? LIMIT 1"),
                ("ap_mentions", "SELECT content FROM ap_mentions WHERE object_uri = ? AND actor_uri = ? AND IFNULL(help_request, 0) = 0 LIMIT 1"),
            ];
            for (i, (_, sql)) in queries.iter().enumerate() {
                before[i] = conn
                    .query_row(sql, rusqlite::params![oid_s, actor_s], |r| r.get::<_, Option<String>>(0))
                    .optional()
                    .ok()
                    .flatten()
                    .flatten();
            }
            let _ = conn.execute(
                "UPDATE ap_timeline SET content = ?, media_json = ?, nsfw = ?, cw = ?, url = COALESCE(?, url) WHERE id = ? AND author_uri = ?",
                rusqlite::params![html_s, media, nsfw, cw, url_s, oid_s, actor_s],
            );
            if let Some(ref p) = poll
                && let Ok(mut stmt) = conn.prepare("SELECT rowid AS rid, poll_json FROM ap_timeline WHERE id = ? AND author_uri = ?")
                && let Ok(rows) = stmt.query_map(rusqlite::params![oid_s, actor_s], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                })
            {
                for (rid, old_pj) in rows.flatten() {
                    let voted = old_pj
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .and_then(|v| v.get("voted").cloned())
                        .unwrap_or(Value::Null);
                    let mut p_c = p.clone();
                    if let Some(m) = p_c.as_object_mut() {
                        m.insert("voted".into(), voted);
                    }
                    let _ = conn.execute("UPDATE ap_timeline SET poll_json = ? WHERE rowid = ?", rusqlite::params![js::stringify(&p_c), rid]);
                }
            }
            let _ = conn.execute(
                "UPDATE ap_interactions SET content = ? WHERE object_uri = ? AND actor_uri = ?",
                rusqlite::params![html_s, oid_s, actor_s],
            );
            let _ = conn.execute(
                "UPDATE ap_mentions SET content = ?, media_json = ?, emoji_json = ? WHERE object_uri = ? AND actor_uri = ? AND IFNULL(help_request, 0) = 0",
                rusqlite::params![html_s, media, ej, oid_s, actor_s],
            );
            let mut changed_tables = Vec::new();
            for (i, (tbl, _)) in queries.iter().enumerate() {
                if let Some(ref prev) = before[i]
                    && prev != &html_s
                {
                    changed_tables.push(*tbl);
                }
            }
            Ok(changed_tables)
        })
        .await
        .unwrap_or_default();
    if !edited.is_empty() {
        spawn_refresh_cards_after_edit(state.clone(), base.to_owned(), o.clone(), oid, claimed_actor.to_owned(), html, edited);
    }
    202
}

async fn handle_like_or_announce(
    state: &FederationState,
    base: &str,
    act: &Value,
    act_type: &str,
    slug_param: Option<&str>,
    verified: Option<&Value>,
) -> u16 {
    let Some(obj_url) = id_of(act.get("object")).map(str::to_owned) else { return 202 };
    let Some(actor_uri) = id_of(act.get("actor")).map(str::to_owned) else { return 202 };
    let is_local_actor = slug_param.is_some_and(|sp| actor_uri == actor_id(base, sp));
    if is_local_actor {
        return 202;
    }

    if let Some(pid) = post_id_from_note_url(&obj_url, base) {
        let pap = state.cfg.pap;
        let pid_s = pid.clone();
        enum LocalTgt {
            Missing,
            NonPublic,
            Public,
        }
        let tgt = state
            .db
            .run(move |conn| {
                if !local_post_exists(conn, pap, &pid_s) {
                    return Ok(LocalTgt::Missing);
                }
                let row = conn
                    .query_row("SELECT COALESCE(fan_only, 0), COALESCE(ap_visibility, 'public') FROM posts WHERE id = ?", [&pid_s], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })
                    .optional()?;
                if let Some((fo, vis)) = row
                    && (fo != 0 || vis == "direct" || vis == "friends")
                {
                    return Ok(LocalTgt::NonPublic);
                }
                Ok(LocalTgt::Public)
            })
            .await
            .unwrap_or(LocalTgt::Missing);

        match tgt {
            LocalTgt::NonPublic => return 202,
            LocalTgt::Public => {
                let doc = resolve_actor(state, base, verified, &actor_uri).await;
                let ai = actor_info(doc.as_ref(), &actor_uri);
                let kind = act_type.to_ascii_lowercase();
                let vis = note_visibility(act);
                let aej = emoji_json_of(ai.emojis.as_ref());
                let _ = state
                    .db
                    .run(move |conn| {
                        interaction_insert(
                            conn,
                            &kind,
                            &pid,
                            "",
                            &actor_uri,
                            &ai,
                            None,
                            None,
                            None,
                            vis,
                            None,
                            aej.as_deref(),
                        );
                        Ok(())
                    })
                    .await;
                return 202;
            }
            LocalTgt::Missing => {}
        }
    }

    if act_type == "Announce" {
        let au_s = actor_uri.clone();
        let pap = state.cfg.pap;
        let subs: Vec<String> = state
            .db
            .run(move |conn| {
                let vis = sites::pap_site_visible(pap, "f.slug");
                let Ok(mut stmt) = conn.prepare(&format!("SELECT slug FROM ap_following f WHERE actor_uri = ? AND {vis}")) else {
                    return Ok(vec![]);
                };
                Ok(stmt.query_map([&au_s], |r| r.get::<_, String>(0))?.filter_map(Result::ok).collect())
            })
            .await
            .unwrap_or_default();
        if subs.is_empty() {
            return 202;
        }
        let Some(FetchedNote::Doc(bn)) = fetch_note_ap(state, base, &obj_url, &subs, "boost", false).await else {
            return 202;
        };
        let bty = bn.get("type").and_then(Value::as_str).unwrap_or("");
        let Some(bn_id) = bn.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned) else {
            return 202;
        };
        if bty != "Note" && bty != "Article" {
            return 202;
        }
        let orig_uri = actor_uri_of(bn.get("attributedTo"));
        if let Some(ref ou) = orig_uri {
            let ou_s = ou.clone();
            let pbu = state.cfg.public_base_url.clone();
            let denied = state
                .db
                .run(move |conn| {
                    Ok(sites::pap_actor_suspended(conn, pap, pbu.as_deref(), &ou_s).unwrap_or(false) || is_blocked_any(conn, &ou_s))
                })
                .await
                .unwrap_or(false);
            if denied {
                return 202;
            }
        }
        let oai = match orig_uri.as_deref() {
            Some(ou) => {
                let odoc = if verified.and_then(|v| v.get("id")).and_then(Value::as_str) == Some(ou) {
                    verified.cloned()
                } else {
                    acting_as(subs.clone(), "boost-auteur", fetch_actor(state, base, ou, &subs, "boost-auteur")).await
                };
                actor_info(odoc.as_ref(), ou)
            }
            None => actor_info(None, ""),
        };
        let b_doc = resolve_actor(state, base, verified, &actor_uri).await;
        let booster = actor_info(b_doc.as_ref(), &actor_uri);
        let html = sanitize(bn.get("content").and_then(Value::as_str).unwrap_or(""));
        let media = media_from_note(&bn);
        let cw = content_warning(&bn);
        let vis = note_visibility(&bn);
        let nsfw = bn.get("sensitive").is_some_and(is_truthy);
        let bn_url = bn.get("url").and_then(Value::as_str).map(str::to_owned);
        let now_iso = js::iso(jiff::Timestamp::now()).unwrap_or_default();
        let ej = extract_emoji_tags(bn.get("tag"));
        let lj = extract_link_json(&bn);
        let bej = emoji_json_of(booster.emojis.as_ref());

        let subs_c = subs.clone();
        let bn_id_c = bn_id.clone();
        let orig_s = orig_uri.unwrap_or_default();
        let _ = state
            .db
            .run(move |conn| {
                for s in &subs_c {
                    let ins = tl_insert(
                        conn,
                        &bn_id_c,
                        s,
                        &orig_s,
                        &oai,
                        &html,
                        bn_url.as_deref(),
                        Some(&now_iso),
                        &media,
                        nsfw,
                        cw.as_deref(),
                        vis,
                    );
                    if ins > 0 {
                        let _ = conn.execute(
                            "UPDATE ap_timeline SET reblog_name = ?, reblog_handle = ?, reblog_icon = ?, reblog_emoji_json = ? WHERE slug = ? AND id = ?",
                            rusqlite::params![booster.name, booster.handle, booster.icon, bej, s, bn_id_c],
                        );
                    }
                    store_author_emoji(conn, &bn_id_c, s, &oai);
                    if let Some(ref e) = ej {
                        let _ = conn.execute(
                            "UPDATE ap_timeline SET emoji_json = ? WHERE id = ? AND slug = ?",
                            rusqlite::params![e, bn_id_c, s],
                        );
                    }
                    if let Some(ref l) = lj {
                        let _ = conn.execute(
                            "UPDATE ap_timeline SET link_json = ? WHERE id = ? AND slug = ?",
                            rusqlite::params![l, bn_id_c, s],
                        );
                    }
                }
                Ok(())
            })
            .await;
        if quote_href_of(&bn).is_some() {
            spawn_timeline_card(state.clone(), base.to_owned(), bn, subs, bn_id, true);
        }
    }
    202
}

async fn handle_accept_or_reject(state: &FederationState, base: &str, act: &Value, act_type: &str, slug_param: Option<&str>) -> u16 {
    let Some(obj) = act.get("object") else { return 202 };
    let Some(actor_uri) = id_of(act.get("actor")).map(str::to_owned) else { return 202 };
    let fid = id_of(Some(obj)).map(str::to_owned);

    if act_type == "Accept" {
        let mut mij = slug_param.map(str::to_owned);
        if mij.is_none()
            && let Some(oa) = obj.as_object().and_then(|m| id_of(m.get("actor")))
        {
            mij = slug_from_actor_url(oa);
        }
        let klonkt_follow_id = mij
            .as_deref()
            .zip(fid.as_deref())
            .is_some_and(|(m, f)| f.starts_with(&format!("{}#follow-", actor_id(base, m))));
        let fid_s = fid.clone();
        let mij_s = mij.clone();
        let au_s = actor_uri.clone();
        let raak: usize = state
            .db
            .run(move |conn| {
                let mut ch = 0usize;
                if let Some(ref f) = fid_s {
                    ch = conn
                        .execute(
                            "UPDATE ap_following SET status = 'accepted' WHERE follow_id = ? AND actor_uri = ?",
                            rusqlite::params![f, au_s],
                        )
                        .unwrap_or(0);
                }
                if ch == 0
                    && !klonkt_follow_id
                    && let Some(ref m) = mij_s
                {
                    ch = conn
                        .execute(
                            "UPDATE ap_following SET status = 'accepted' WHERE slug = ? AND actor_uri = ? AND status = 'pending'",
                            rusqlite::params![m, au_s],
                        )
                        .unwrap_or(0);
                }
                Ok(ch)
            })
            .await
            .unwrap_or(0);
        if raak > 0
            && let Some(m) = mij
        {
            let st_c = state.clone();
            let b_c = base.to_owned();
            tokio::spawn(async move {
                backfill_from_outbox(&st_c, &b_c, &m, &actor_uri, 20).await;
            });
        }
        return 202;
    }

    // Reject
    let orig_actor = obj.as_object().and_then(|m| id_of(m.get("actor")));
    let slug = slug_param
        .map(str::to_owned)
        .or_else(|| orig_actor.and_then(slug_from_actor_url));
    if let Some(sl) = slug {
        let base_s = base.to_owned();
        let au_s = actor_uri.clone();
        let _ = state
            .db
            .run(move |conn| {
                let stored_fid: Option<Option<String>> = conn
                    .query_row(
                        "SELECT follow_id FROM ap_following WHERE slug = ? AND actor_uri = ?",
                        rusqlite::params![sl, au_s],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(stored) = stored_fid {
                    let prefix = format!("{}#follow-", actor_id(&base_s, &sl));
                    let ok = match fid.as_deref() {
                        Some(f) if f.starts_with(&prefix) => stored.as_deref() == Some(f),
                        _ => true,
                    };
                    if ok {
                        let _ = conn.execute("DELETE FROM ap_following WHERE slug = ? AND actor_uri = ?", rusqlite::params![sl, au_s]);
                    }
                }
                Ok(())
            })
            .await;
    }
    202
}

/// De inkomende ActivityPub-inbox (`handleInbox` uit `ap-inbox.js`).
pub async fn handle_inbox(
    state: &FederationState,
    base: &str,
    req: &SignedRequest,
    mut act: Value,
    slug_param: Option<&str>,
    pre_verified: Option<Value>,
) -> u16 {
    let act_type = act.get("type").and_then(Value::as_str).unwrap_or("").to_owned();
    let verified = match pre_verified {
        Some(v) => Some(v),
        None => verify_request(state, req, slug_param).await,
    };
    let claimed_actor = id_of(act.get("actor")).map(str::to_owned);

    // PAP-schorsingen & blocklist.
    let sp_s = slug_param.map(str::to_owned);
    let ca_s = claimed_actor.clone();
    let pap = state.cfg.pap;
    let pbu = state.cfg.public_base_url.clone();
    enum PreGate {
        Ok,
        NotFound,
        Blocked,
    }
    let gate = state
        .db
        .run(move |conn| {
            if sp_s.as_deref().is_some_and(|s| sites::pap_site_suspended(conn, pap, s).unwrap_or(false))
                || ca_s.as_deref().is_some_and(|a| sites::pap_actor_muted(conn, pap, pbu.as_deref(), a).unwrap_or(false))
            {
                return Ok(PreGate::NotFound);
            }
            if ca_s.as_deref().is_some_and(|a| is_blocked_any(conn, a)) {
                return Ok(PreGate::Blocked);
            }
            Ok(PreGate::Ok)
        })
        .await
        .unwrap_or(PreGate::Ok);
    match gate {
        PreGate::NotFound => return 404,
        PreGate::Blocked => return 202,
        PreGate::Ok => {}
    }

    if GATED_TYPES.contains(&act_type.as_str()) {
        let mut forwarded_obj: Option<Value> = None;
        if let (Some(v), Some(ca)) = (verified.as_ref(), claimed_actor.as_deref())
            && let Some(vid) = v.get("id").and_then(Value::as_str)
            && vid != ca
        {
            match dereference_forwarded(state, base, &act, ca, &act_type, slug_param, vid).await {
                DerefResult::OverBudget => return 429,
                DerefResult::Fetched(doc) => {
                    if let Some(m) = act.as_object_mut() {
                        m.insert("object".into(), doc.clone());
                    }
                    forwarded_obj = Some(doc);
                }
                DerefResult::Skipped => {}
            }
        }
        let sig_ok = forwarded_obj.is_some()
            || verified
                .as_ref()
                .and_then(|v| v.get("id").and_then(Value::as_str))
                .zip(claimed_actor.as_deref())
                .is_some_and(|(vid, ca)| vid == ca);
        if !sig_ok {
            return 401;
        }
        if let Some(ca) = claimed_actor.clone() {
            let now_ms = jiff::Timestamp::now().as_millisecond();
            let _ = state.db.run(move |conn| { one_answer(conn, &ca, now_ms); Ok(()) }).await;
        }
    }

    if matches!(act_type.as_str(), "Update" | "Delete" | "Move")
        && let Some(ca) = claimed_actor.as_deref()
        && id_of(act.get("object")) == Some(ca)
    {
        state.key_cache.forget(ca);
    }

    let ca_ref = claimed_actor.as_deref().unwrap_or("");
    if matches!(act_type.as_str(), "Accept" | "Reject") && super::guardianship::door_handle_answer(state, &act, ca_ref).await {
        return 202;
    }
    if act_type == "Update" && act.get("object").and_then(first_type) == Some("shaer:Door") {
        let st_c = state.clone();
        let act_c = act.clone();
        let ca_s = ca_ref.to_owned();
        let _ = state.db.run(move |conn| { super::guardianship::door_handle_update(conn, &st_c.doors, &act_c, &ca_s); Ok(()) }).await;
        return 202;
    }
    if act_type == "Update"
        && let Some(o) = act.get("object").filter(|x| x.is_object())
        && is_actor_type(first_type(o))
    {
        if o.get("id").and_then(Value::as_str) == claimed_actor.as_deref()
            && !ca_ref.is_empty()
        {
            let ca_s = ca_ref.to_owned();
            let o_c = o.clone();
            let _ = state.db.run(move |conn| { refresh_actor_display(conn, &ca_s, &o_c); Ok(()) }).await;
        }
        return 202;
    }

    if matches!(act_type.as_str(), "Offer" | "Accept" | "Reject")
        && act.get("shaer:followApproval") == Some(&Value::Bool(true))
        && handle_follow_approval_inbox(state, base, &act, slug_param).await
    {
        return 202;
    }

    if matches!(act_type.as_str(), "Offer" | "Accept" | "Reject")
        || (act_type == "Undo" && parse_undo_relationship(&act).is_some())
    {
        let mut recips: Vec<String> = match act.get("to") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => vec![],
        };
        if let Some((w, _)) = parse_undo_relationship(&act)
            .or_else(|| act.get("object").and_then(super::guardianship::parse_relationship))
        {
            recips.push(w);
        }
        let sp_s = slug_param.map(str::to_owned);
        let b_s = base.to_owned();
        let cand: Vec<String> = state
            .db
            .run(move |conn| {
                let mut set = Vec::new();
                if let Some(s) = sp_s
                    && conn.query_row("SELECT 1 FROM sites WHERE slug = ?", [&s], |_| Ok(())).ok().is_some()
                {
                    set.push(s);
                }
                for r in recips {
                    if let Some(s) = local_slug_of(conn, &b_s, &r)
                        && !set.contains(&s)
                    {
                        set.push(s);
                    }
                }
                Ok(set)
            })
            .await
            .unwrap_or_default();
        let mut consumed = false;
        for slug in cand {
            if handle_guardianship_inbox(state, base, &slug, &act).await {
                consumed = true;
            }
        }
        if consumed {
            return 202;
        }
    }

    if act_type == "Flag" {
        let objs: Vec<String> = match act.get("object") {
            Some(Value::Array(a)) => a.iter().filter_map(|o| id_of(Some(o)).map(str::to_owned)).collect(),
            Some(o) => id_of(Some(o)).map(str::to_owned).into_iter().collect(),
            None => vec![],
        };
        let base_s = base.to_owned();
        let reporter_doc = verified.clone();
        let ca_s = ca_ref.to_owned();
        let reason = act.get("content").and_then(Value::as_str).unwrap_or("").to_owned();
        let _ = state
            .db
            .run(move |conn| {
                let mut target_slug: Option<String> = None;
                let mut note_ids: Vec<String> = Vec::new();
                for u in &objs {
                    if let Some(s) = local_slug_of(conn, &base_s, u) {
                        if target_slug.is_none() {
                            target_slug = Some(s);
                        }
                        continue;
                    }
                    if let Some(pid) = post_id_from_note_url(u, &base_s) {
                        note_ids.push(pid);
                    }
                }
                if target_slug.is_none() && let Some(pid) = note_ids.first() {
                    target_slug = conn
                        .query_row("SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ? LIMIT 1", [pid], |r| {
                            r.get::<_, String>(0)
                        })
                        .optional()?;
                }
                if let Some(slug) = target_slug {
                    let info = actor_info(reporter_doc.as_ref(), &ca_s);
                    let capped: Vec<String> = objs.into_iter().take(20).collect();
                    let _ = conn.execute(
                        "INSERT INTO ap_reports (slug, actor_uri, actor_name, actor_handle, actor_icon, content, objects, created_at)
                         VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)",
                        rusqlite::params![
                            slug,
                            (!ca_s.is_empty()).then_some(ca_s.as_str()),
                            info.name,
                            info.handle,
                            info.icon,
                            plain_moderation_reason(&reason),
                            js::stringify(&json!(capped))
                        ],
                    );
                }
                Ok(())
            })
            .await;
        return 202;
    }

    if act_type == "Move" {
        return handle_move_inbox(state, base, &act, ca_ref).await;
    }
    if act_type == "Follow" {
        let vid = verified.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str);
        return handle_follow(state, base, &act, slug_param, vid).await;
    }
    if act_type == "Undo" {
        return handle_undo(state, base, &act, slug_param, verified.as_ref()).await;
    }
    if act_type == "Create" {
        return handle_create(state, base, &act, slug_param, verified.as_ref()).await;
    }
    if act_type == "Update" {
        return handle_update_note(state, base, &act, ca_ref).await;
    }
    if act_type == "Like" || act_type == "Announce" {
        return handle_like_or_announce(state, base, &act, &act_type, slug_param, verified.as_ref()).await;
    }
    if act_type == "Delete" {
        if let Some(oid) = id_of(act.get("object")).map(str::to_owned)
            && !ca_ref.is_empty()
        {
            if oid == ca_ref {
                let ca_s = ca_ref.to_owned();
                let _ = state.db.run(move |conn| { forget_actor(conn, &ca_s); Ok(()) }).await;
                return 202;
            }
            let ca_s = ca_ref.to_owned();
            let _ = state
                .db
                .run(move |conn| {
                    let _ = conn.execute(
                        "DELETE FROM ap_interactions WHERE object_uri = ? AND actor_uri = ?",
                        rusqlite::params![oid, ca_s],
                    );
                    let _ = conn.execute(
                        "DELETE FROM ap_timeline WHERE id = ? AND author_uri = ?",
                        rusqlite::params![oid, ca_s],
                    );
                    let _ = conn.execute(
                        "DELETE FROM ap_mentions WHERE object_uri = ? AND actor_uri = ? AND IFNULL(help_request, 0) = 0",
                        rusqlite::params![oid, ca_s],
                    );
                    let same_host = match (Url::parse(&oid), Url::parse(&ca_s)) {
                        (Ok(ou), Ok(au)) => url_host(&ou).eq_ignore_ascii_case(&url_host(&au)),
                        _ => false,
                    };
                    if same_host {
                        let _ = conn.execute("DELETE FROM ap_my_reactions WHERE target_uri = ?", [&oid]);
                    }
                    Ok(())
                })
                .await;
        }
        return 202;
    }
    if act_type == "Accept" || act_type == "Reject" {
        return handle_accept_or_reject(state, base, &act, &act_type, slug_param).await;
    }

    let _ = ACTOR_TYPES;
    let _ = PUBLIC;
    202
}

/// Loopback-ingang voor bezorging op dezelfde machine (`deliverHere` in `ActivityPubService.js`).
pub fn handle_inbox_loopback<'a>(
    state: &'a FederationState,
    inbox_url: &'a str,
    headers: &'a [(String, String)],
    raw_body: &'a [u8],
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<u16>> + Send + 'a>> {
    Box::pin(async move {
    let base = state.cfg.public_base_url.as_deref()?.trim_end_matches('/').to_owned();
    if base.is_empty() || !inbox_url.starts_with(&format!("{base}/")) {
        return None;
    }
    let parsed = Url::parse(inbox_url).ok()?;
    let shared = inbox_url == format!("{base}/ap/inbox");
    let target = if !shared { inbox_url.strip_suffix("/inbox") } else { None };
    let pap = state.cfg.pap;
    let target_s = target.map(str::to_owned);
    let base_s = base.clone();

    enum Check {
        Suspended,
        NotLocal,
        Ok(Option<String>),
    }
    let check = state
        .db
        .run(move |conn| {
            if let Some(ref t) = target_s {
                if sites::pap_actor_suspended(conn, pap, Some(&base_s), t).unwrap_or(false) {
                    return Ok(Check::Suspended);
                }
                let Some(slug) = local_slug_of(conn, &base_s, t) else {
                    return Ok(Check::NotLocal);
                };
                if sites::pap_site_muted(conn, pap, &slug).unwrap_or(false) {
                    return Ok(Check::NotLocal);
                }
                return Ok(Check::Ok(Some(slug)));
            }
            Ok(Check::Ok(None))
        })
        .await
        .ok()?;

    let slug_param = match check {
        Check::Suspended => return Some(404),
        Check::NotLocal => return None,
        Check::Ok(s) => s,
    };
    let act: Value = serde_json::from_slice(raw_body).ok()?;
    let mut hmap = axum::http::HeaderMap::new();
    for (k, v) in headers {
        if let (Ok(hn), Ok(hv)) = (
            axum::http::header::HeaderName::from_bytes(k.to_ascii_lowercase().as_bytes()),
            axum::http::HeaderValue::from_str(v),
        ) {
            hmap.insert(hn, hv);
        }
    }
    let signed_req = SignedRequest {
        method: "POST".into(),
        original_url: parsed.path().to_owned(),
        headers: hmap,
        raw_body: raw_body.to_vec(),
        json_body: Some(act.clone()),
    };
    let acting_slugs: Vec<String> = slug_param.iter().cloned().collect();
    let reason = if slug_param.is_some() { "eigen inbox" } else { "gedeelde inbox" };
    let code = acting_as(acting_slugs, reason, async {
        handle_inbox(state, &base, &signed_req, act, slug_param.as_deref(), None).await
    })
    .await;
    Some(code)
    })
}
