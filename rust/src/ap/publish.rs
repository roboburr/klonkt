//! Uitgaande ActivityPub-publicaties, interacties, rapportages, verhuizingen
//! en draad-opvraging (`ActivityPubService.js`).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::actor::{ActorEnv, build_actor, derive_handle, get_or_create_keys, list_guardians};
use super::cards::{resolve_external_embed, resolve_own_quote, resolve_quote_by_uri};
use super::conversation_key::conversation_key;
use super::delivery::{DeliveryOutcome, deliver, deliver_now_or_queue};
use super::following::webfinger_resolve;
use super::guardianship::{
    build_gated_offer, carries_guardians, deliver_to_actor, feature_column, follows_decide, follows_get_pending,
    follows_remove, gated_progress, gated_record_sent, list_wards, ward_gate_allowed,
};
use super::inbox::{accept_gated_follow, reject_gated_follow};
use super::note::{NoteEnv, build_note, build_reply_note, normalize_emoji_story, note_audience};
use super::outbox::{build_create, self_author};
use super::polls::parse_poll;
use super::reactions::{remember_sent_reaction, take_sent_reaction};
use super::signers::{is_blocked_any, may_read_note, may_read_sent_note};
use super::text::{esc, link_hashtags, link_urls, mention_tags};
use super::thread::sent_row;
use super::timeline::{
    actor_info, actor_uri_of, ascii_origin, extract_emoji_tags, feed_cursor, find_thread_target, local_slug_of,
    media_from_note, note_visibility, post_id_from_note_url, safe_url_str,
};
use super::transport::{ap_get_json, fetch_actor, signed_get_json};
use super::{CONTEXT, PUBLIC, actor_id, is_truthy, new_rid, note_id};
use crate::app::AppState;
use crate::html_sanitize::{plain_moderation_reason, sanitize, to_plain_text};
use crate::http::request::url_host;
use crate::js;
use crate::row::JsRow;
use crate::sites::{pap_actor_suspended, pap_site_suspended};

fn is_http(s: &str) -> bool {
    (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
}

pub fn moved_lock(moved_to: Option<&str>) -> Option<String> {
    let raw = moved_to?.trim();
    is_http(raw).then(|| raw.to_owned())
}

pub fn moved_refusal(moved_to: Option<&str>, wat: &str) -> Option<String> {
    let target = moved_lock(moved_to)?;
    tracing::warn!("[AP] geweigerd, dit account is verhuisd: {wat} -> {target}");
    Some(target)
}

#[derive(Default)]
struct PinSlot {
    running: bool,
    pending: bool,
    pending_remove: HashSet<String>,
    done: std::sync::Arc<Notify>,
}

#[derive(Default)]
pub struct PublishState {
    pin_resync: Mutex<HashMap<String, PinSlot>>,
    thread_cache: Mutex<HashMap<String, ThreadCacheEntry>>,
    feed_waiters: Mutex<HashMap<String, usize>>,
}

struct ThreadCacheEntry {
    at_ms: i64,
    root_actor: Option<String>,
    notes: Vec<Value>,
    found: bool,
    source_status: u16,
}

/// `linkifyBody(base, html)`: maakt `#hashtags` en kale URL's aanklikbaar buiten `<a>`.
pub fn linkify_body(base: &str, html: &str) -> String {
    static ANCHOR_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<a\b[^>]*>[\s\S]*?</a>").unwrap());
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for m in ANCHOR_SPLIT.find_iter(html) {
        if m.start() > last {
            out.push_str(&link_hashtags(base, &html[last..m.start()]));
        }
        out.push_str(m.as_str());
        last = m.end();
    }
    if last < html.len() {
        out.push_str(&link_hashtags(base, &html[last..]));
    }
    link_urls(&out)
}

pub fn bake_post_content(source: &str) -> String {
    linkify_body("", source)
}

pub async fn resolve_mentions_in_text(state: &AppState, base: &str, html: &str) -> (String, Vec<String>) {
    static MENTION_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?u)(^|[\s>(\[{])@([\p{L}\p{M}\p{N}_.-]+@[\p{L}\p{M}\p{N}.:-]+)").unwrap());
    let mut handles = Vec::new();
    let mut seen = HashSet::new();
    for cap in MENTION_RE.captures_iter(html) {
        let h = cap[2].to_owned();
        if seen.insert(h.clone()) {
            handles.push(h);
        }
    }
    if handles.is_empty() {
        return (html.to_owned(), vec![]);
    }
    let mut out = html.to_owned();
    let mut inboxes = Vec::new();
    for h in handles {
        let Some(actor_uri) = webfinger_resolve(&state.cfg, &format!("@{h}")).await else { continue };
        let actor_doc = fetch_actor(state, base, &actor_uri, &[], "mention").await;
        if let Some(inb) = actor_doc.as_ref().and_then(|d| {
            d.get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .or_else(|| d.get("inbox").and_then(Value::as_str))
        }) {
            inboxes.push(inb.to_owned());
        }
        let info = actor_info(actor_doc.as_ref(), &actor_uri);
        let profile_url = info.url.unwrap_or_else(|| actor_uri.clone());
        let pat = format!(
            r"(?u)(^|[\s>(\[{{])@{}(?![\p{{L}}\p{{M}}\p{{N}}_.-])",
            regex::escape(&h)
        );
        if let Ok(re) = Regex::new(&pat) {
            let href = esc(&profile_url);
            let data = esc(&actor_uri);
            let label = esc(&h);
            out = re
                .replace_all(&out, |caps: &regex::Captures<'_>| {
                    format!("{}<a href=\"{href}\" class=\"u-url mention\" data-actor=\"{data}\">@{label}</a>", &caps[1])
                })
                .into_owned();
        }
    }
    (out, inboxes)
}

pub async fn bake_post_content_with_mentions(state: &AppState, source: &str) -> String {
    let with_hash_urls = bake_post_content(source);
    let (html, _) = resolve_mentions_in_text(state, "", &with_hash_urls).await;
    html
}

fn load_site_and_post(conn: &Connection, slug: &str, post_id: &str) -> Option<(JsRow, JsRow)> {
    let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [slug], JsRow::from_row).optional().ok().flatten()?;
    let post = conn.query_row("SELECT * FROM posts WHERE id = ?", [post_id], JsRow::from_row).optional().ok().flatten()?;
    Some((site, post))
}

fn follower_shared_inboxes(conn: &Connection, slug: &str) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare("SELECT COALESCE(shared_inbox, inbox) FROM ap_followers WHERE slug = ?") else {
        return vec![];
    };
    stmt.query_map([slug], |r| r.get::<_, Option<String>>(0))
        .map(|rs| rs.filter_map(Result::ok).flatten().filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn own_inboxes(base: &str, slug: &str) -> HashSet<String> {
    let b = base.trim_end_matches('/');
    [format!("{b}/ap/users/{}/inbox", js::encode_uri_component(slug)), format!("{b}/ap/inbox")]
        .into_iter()
        .collect()
}

/// `deliverCreate(site, post)`: bezorgt een nieuw bericht bij volgers, genoemden en geciteerde.
pub async fn deliver_create(state: &AppState, base: &str, slug: &str, post_id: &str) {
    if base.is_empty() || slug.is_empty() || post_id.is_empty() {
        return;
    }
    let slug_s = slug.to_owned();
    let pid_s = post_id.to_owned();
    let loaded = state.db.run(move |conn| Ok(load_site_and_post(conn, &slug_s, &pid_s))).await.ok().flatten();
    let Some((site, post)) = loaded else { return };
    if moved_lock(site.str("moved_to").as_deref()).is_some() {
        tracing::warn!("[AP] Create niet bezorgd, account verhuisd: {slug}");
        return;
    }
    if post.str("ap_visibility").as_deref() == Some("direct") {
        return;
    }

    let raw_content = post.str("content").unwrap_or_default();
    let (linked_html, mention_inboxes) = resolve_mentions_in_text(state, base, &raw_content).await;
    let effective_content = if mention_inboxes.is_empty() { raw_content } else { linked_html };
    let baked = bake_post_content(&effective_content);

    let mut quote_uri = post.str("quote_uri");
    let mut quote_actor = post.str("quote_actor");
    if quote_uri.is_none()
        && let Some((qu, qa)) = resolve_own_quote(&state.cfg, &baked).await
    {
        let pid_c = post_id.to_owned();
        let qu_c = qu.clone();
        let qa_c = qa.clone();
        let _ = state
            .db
            .run(move |conn| {
                let _ = conn.execute("UPDATE posts SET quote_uri = ?, quote_actor = ? WHERE id = ?", params![qu_c, qa_c, pid_c]);
                Ok(())
            })
            .await;
        quote_uri = Some(qu);
        quote_actor = qa;
    }

    if post.str("quote_json").is_none() && post.str("embed_json").is_none() {
        if let Some(ref qu) = quote_uri {
            if let Some(qj) = resolve_quote_by_uri(state, base, qu).await {
                let pid_c = post_id.to_owned();
                let _ = state
                    .db
                    .run(move |conn| {
                        let _ = conn.execute("UPDATE posts SET quote_json = ? WHERE id = ?", params![qj, pid_c]);
                        Ok(())
                    })
                    .await;
            }
        } else if let Some(ej) = resolve_external_embed(&state.cfg, &baked).await {
            let pid_c = post_id.to_owned();
            let _ = state
                .db
                .run(move |conn| {
                    let _ = conn.execute("UPDATE posts SET embed_json = ? WHERE id = ?", params![ej, pid_c]);
                    Ok(())
                })
                .await;
        }
    }

    let mut quote_inboxes = Vec::new();
    if let Some(ref qa) = quote_actor
        && let Some(a) = fetch_actor(state, base, qa, &[slug.to_owned()], "quote_notify").await
        && let Some(inb) = a
            .get("endpoints")
            .and_then(|e| e.get("sharedInbox"))
            .and_then(Value::as_str)
            .or_else(|| a.get("inbox").and_then(Value::as_str))
    {
        quote_inboxes.push(inb.to_owned());
    }

    let slug_s = slug.to_owned();
    let pid_s = post_id.to_owned();
    let base_s = base.to_owned();
    let pap = state.cfg.pap;
    let built: Option<(Vec<String>, String, Value)> = state
        .db
        .run(move |conn| {
            let mut inb_set: HashSet<String> = follower_shared_inboxes(conn, &slug_s).into_iter().collect();
            for i in mention_inboxes.into_iter().chain(quote_inboxes) {
                inb_set.insert(i);
            }
            if inb_set.is_empty() {
                return Ok(None);
            }
            let Some((s_row, mut p_row)) = load_site_and_post(conn, &slug_s, &pid_s) else { return Ok(None) };
            p_row.set("content", rusqlite::types::Value::Text(effective_content));
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let env = NoteEnv::new(&base_s, pap);
            let create = build_create(conn, &env, &s_row, &p_row).unwrap_or(Value::Null);
            let inboxes: Vec<String> = inb_set.into_iter().filter(|x| !x.is_empty()).collect();
            Ok(Some((inboxes, pem, create)))
        })
        .await
        .ok()
        .flatten();

    if let Some((inboxes, pem, create)) = built {
        let key_id = format!("{}#main-key", actor_id(base, slug));
        for inbox in inboxes {
            let _ = deliver_now_or_queue(state, slug, &inbox, &create, &key_id, &pem).await;
        }
    }
}

/// `deliverObjectDelete(site, objectId)`: stuurt `Delete(Tombstone)` naar alle volgers.
pub async fn deliver_object_delete(state: &AppState, base: &str, slug: &str, object_id: &str) {
    if base.is_empty() || slug.is_empty() || object_id.is_empty() {
        return;
    }
    let slug_s = slug.to_owned();
    let built: Option<(Vec<String>, String)> = state
        .db
        .run(move |conn| {
            let inb_set: HashSet<String> = follower_shared_inboxes(conn, &slug_s).into_iter().collect();
            if inb_set.is_empty() {
                return Ok(None);
            }
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            Ok(Some((inb_set.into_iter().collect(), pem)))
        })
        .await
        .ok()
        .flatten();
    let Some((inboxes, pem)) = built else { return };
    let me = actor_id(base, slug);
    let del = json!({
        "@context": *CONTEXT,
        "id": format!("{object_id}#delete-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": "Delete",
        "actor": me,
        "to": [PUBLIC],
        "object": { "id": object_id, "type": "Tombstone" },
    });
    let key_id = format!("{me}#main-key");
    for inbox in inboxes {
        let _ = deliver_now_or_queue(state, slug, &inbox, &del, &key_id, &pem).await;
    }
}

pub async fn deliver_delete(state: &AppState, base: &str, slug: &str, post_id: &str) {
    if base.is_empty() || post_id.is_empty() {
        return;
    }
    deliver_object_delete(state, base, slug, &note_id(base, post_id)).await;
}

pub async fn deliver_track_delete(state: &AppState, base: &str, slug: &str, track_id: &str) {
    if base.is_empty() || slug.is_empty() || track_id.is_empty() {
        return;
    }
    let uri = format!("{}/tracks/{}", actor_id(base, slug), js::encode_uri_component(track_id));
    deliver_object_delete(state, base, slug, &uri).await;
}

/// `deliverUpdate(site, post)`: stuurt `Update(Note)` met exact dezelfde `to`/`cc` als de Note.
pub async fn deliver_update(state: &AppState, base: &str, slug: &str, post_id: &str) {
    if base.is_empty() || slug.is_empty() || post_id.is_empty() {
        return;
    }
    let slug_s = slug.to_owned();
    let pid_s = post_id.to_owned();
    let loaded = state.db.run(move |conn| Ok(load_site_and_post(conn, &slug_s, &pid_s))).await.ok().flatten();
    let Some((_, post)) = loaded else { return };
    if post.str("ap_visibility").as_deref() == Some("direct") {
        return;
    }
    let raw_content = post.str("content").unwrap_or_default();
    let (linked_html, mention_inboxes) = resolve_mentions_in_text(state, base, &raw_content).await;
    let effective_content = if mention_inboxes.is_empty() { raw_content } else { linked_html };

    let slug_s = slug.to_owned();
    let pid_s = post_id.to_owned();
    let base_s = base.to_owned();
    let pap = state.cfg.pap;
    let built: Option<(Vec<String>, String, Value)> = state
        .db
        .run(move |conn| {
            let mut inb_set: HashSet<String> = follower_shared_inboxes(conn, &slug_s).into_iter().collect();
            for i in mention_inboxes {
                inb_set.insert(i);
            }
            if inb_set.is_empty() {
                return Ok(None);
            }
            let Some((s_row, mut p_row)) = load_site_and_post(conn, &slug_s, &pid_s) else { return Ok(None) };
            p_row.set("content", rusqlite::types::Value::Text(effective_content));
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let env = NoteEnv::new(&base_s, pap);
            let mut note = build_note(conn, &env, &s_row, &p_row).unwrap_or(Value::Null);
            if let Some(m) = note.as_object_mut() {
                m.insert("updated".into(), js::now_iso().into());
            }
            let to = note.get("to").cloned().unwrap_or_else(|| json!([]));
            let cc = note.get("cc").cloned().unwrap_or_else(|| json!([]));
            let me = actor_id(&base_s, &slug_s);
            let update = json!({
                "@context": *CONTEXT,
                "id": format!("{}#update-{}-{}", note_id(&base_s, &pid_s), jiff::Timestamp::now().as_millisecond(), new_rid()),
                "type": "Update",
                "actor": me,
                "to": to,
                "cc": cc,
                "object": note,
            });
            let inboxes: Vec<String> = inb_set.into_iter().filter(|x| !x.is_empty()).collect();
            Ok(Some((inboxes, pem, update)))
        })
        .await
        .ok()
        .flatten();

    if let Some((inboxes, pem, update)) = built {
        let key_id = format!("{}#main-key", actor_id(base, slug));
        for inbox in inboxes {
            let _ = deliver_now_or_queue(state, slug, &inbox, &update, &key_id, &pem).await;
        }
    }
}

/// `deliverActorUpdate(site)`: stuurt `Update(Person)` naar alle volgers.
pub async fn deliver_actor_update(state: &AppState, base: &str, slug: &str) {
    if base.is_empty() || slug.is_empty() {
        return;
    }
    let slug_s = slug.to_owned();
    let base_s = base.to_owned();
    let cfg = state.cfg.clone();
    let themes = state.themes.clone();
    let built: Option<(Vec<String>, String, Value)> = state
        .db
        .run(move |conn| {
            let inb_set: HashSet<String> = follower_shared_inboxes(conn, &slug_s).into_iter().collect();
            if inb_set.is_empty() {
                return Ok(None);
            }
            let site: Option<JsRow> = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug_s], JsRow::from_row).optional()?;
            let Some(site) = site else { return Ok(None) };
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let env = ActorEnv { base: &base_s, pap: cfg.pap, themes: &themes };
            let doc = build_actor(conn, &env, &site)?;
            let me = actor_id(&base_s, &slug_s);
            let update = json!({
                "@context": *CONTEXT,
                "id": format!("{me}#update-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
                "type": "Update",
                "actor": me,
                "to": [PUBLIC],
                "cc": [format!("{me}/followers")],
                "object": doc,
            });
            Ok(Some((inb_set.into_iter().collect(), pem, update)))
        })
        .await
        .ok()
        .flatten();

    if let Some((inboxes, pem, update)) = built {
        let key_id = format!("{}#main-key", actor_id(base, slug));
        for inbox in inboxes {
            let _ = deliver_now_or_queue(state, slug, &inbox, &update, &key_id, &pem).await;
        }
    }
}

/// `resyncFeaturedPins(site, alsoRemove)`: geserialiseerd per site zodat Remove->Add volgorde klopt.
pub async fn resync_featured_pins(state: &AppState, base: &str, slug: &str, also_remove: Vec<String>) {
    if base.is_empty() || slug.is_empty() {
        return;
    }
    let notify = {
        let mut map = state.publish.pin_resync.lock().unwrap();
        if let Some(slot) = map.get_mut(slug)
            && slot.running
        {
            slot.pending = true;
            for id in &also_remove {
                slot.pending_remove.insert(id.clone());
            }
            Some(slot.done.clone())
        } else {
            let done = std::sync::Arc::new(Notify::new());
            map.insert(
                slug.to_owned(),
                PinSlot { running: true, pending: false, pending_remove: HashSet::new(), done: done.clone() },
            );
            None
        }
    };
    if let Some(n) = notify {
        n.notified().await;
        return;
    }

    let mut extra = also_remove;
    loop {
        do_resync_featured_pins(state, base, slug, &extra).await;
        let next = {
            let mut map = state.publish.pin_resync.lock().unwrap();
            if let Some(slot) = map.get_mut(slug)
                && slot.pending
            {
                slot.pending = false;
                Some(slot.pending_remove.drain().collect::<Vec<String>>())
            } else {
                if let Some(slot) = map.remove(slug) {
                    slot.done.notify_waiters();
                }
                None
            }
        };
        match next {
            Some(v) => extra = v,
            None => break,
        }
    }
}

async fn do_resync_featured_pins(state: &AppState, base: &str, slug: &str, also_remove: &[String]) {
    let slug_s = slug.to_owned();
    let built: Option<(Vec<String>, Vec<String>, String)> = state
        .db
        .run(move |conn| {
            let inb_set: HashSet<String> = follower_shared_inboxes(conn, &slug_s).into_iter().collect();
            if inb_set.is_empty() {
                return Ok(None);
            }
            let site_id: Option<String> = conn
                .query_row("SELECT id FROM sites WHERE slug = ?", [&slug_s], |r| r.get(0))
                .optional()?;
            let Some(site_id) = site_id else { return Ok(None) };
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let sql = format!(
                "SELECT id FROM posts WHERE site_id = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)
                   AND pinned IS NOT NULL AND pinned > 0
                 ORDER BY pinned DESC, {} ASC LIMIT 20",
                super::music::iso_sql("COALESCE(published_at, created_at)")
            );
            let mut stmt = conn.prepare(&sql)?;
            let pinned: Vec<String> = stmt
                .query_map([&site_id], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            Ok(Some((inb_set.into_iter().collect(), pinned, pem)))
        })
        .await
        .ok()
        .flatten();
    let Some((inboxes, pinned, pem)) = built else { return };
    let me = actor_id(base, slug);
    let key_id = format!("{me}#main-key");
    let featured = format!("{me}/featured");
    let mut rm_ids = HashSet::new();
    let mut rm_ordered = Vec::new();
    for id in pinned.iter().chain(also_remove.iter()) {
        if rm_ids.insert(id.clone()) {
            rm_ordered.push(id.clone());
        }
    }
    for id in rm_ordered {
        let rm = json!({
            "@context": *CONTEXT,
            "id": format!("{me}#rm-{id}-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
            "type": "Remove",
            "actor": me,
            "object": note_id(base, &id),
            "target": featured,
            "to": [PUBLIC],
        });
        for inbox in &inboxes {
            let _ = deliver(state, inbox, &rm, &key_id, &pem).await;
        }
    }
    if pinned.is_empty() {
        return;
    }
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    for id in pinned {
        let add = json!({
            "@context": *CONTEXT,
            "id": format!("{me}#add-{id}-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
            "type": "Add",
            "actor": me,
            "object": note_id(base, &id),
            "target": featured,
            "to": [PUBLIC],
            "cc": [format!("{me}/followers")],
        });
        for inbox in &inboxes {
            let _ = deliver(state, inbox, &add, &key_id, &pem).await;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

#[derive(Clone, Debug)]
pub struct MentionPerson {
    pub uri: String,
    pub url: String,
    pub handle: String,
}

fn mention_anchor(uri: &str, url: &str, handle: &str) -> String {
    let disp = if handle.starts_with('@') { handle.to_owned() } else { format!("@{handle}") };
    format!(
        "<a href=\"{}\" class=\"u-url mention\" data-actor=\"{}\">{}</a> ",
        esc(if url.is_empty() { uri } else { url }),
        esc(uri),
        esc(&disp)
    )
}

fn anchor_people(html: &str) -> Vec<MentionPerson> {
    static ANCHOR_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<a href="([^"]*)" class="u-url mention" data-actor="([^"]+)">(@[^<]+)</a>"#).unwrap());
    ANCHOR_RE
        .captures_iter(html)
        .map(|c| MentionPerson { url: c[1].to_owned(), uri: c[2].to_owned(), handle: c[3].to_owned() })
        .collect()
}

pub fn leading_mentions(content: &str) -> Vec<MentionPerson> {
    static LEADING_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^\s*(?:<p[^>]*>)?\s*((?:<a\b[^>]*class="u-url mention"[^>]*>\s*@[^<]+</a>[\s\u{00a0}]*)+)"#).unwrap()
    });
    let Some(cap) = LEADING_RE.captures(content) else { return vec![] };
    anchor_people(&cap[1])
}

#[derive(Clone, Debug)]
pub struct ReplyParent {
    pub object_uri: String,
    pub actor_uri: String,
    pub actor_handle: String,
    pub actor_url: Option<String>,
    pub thread_inboxes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ReplyAttachment {
    pub url: String,
    pub media_type: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub enum ReplyOutcome {
    Sent { id: String, content: String, delivered: usize },
    Duplicate { id: String },
    Moved(String),
    Refused,
}

#[allow(clippy::too_many_arguments)]
pub async fn deliver_reply(
    state: &AppState,
    base: &str,
    slug: &str,
    post_id: &str,
    post_slug: Option<&str>,
    parent: &ReplyParent,
    text: &str,
    html: Option<&str>,
    language: Option<&str>,
    attachments: &[ReplyAttachment],
    mentions: Option<&[MentionPerson]>,
    visibility: Option<&str>,
    emoji_story: Option<&Value>,
) -> ReplyOutcome {
    if base.is_empty() || slug.is_empty() {
        return ReplyOutcome::Refused;
    }
    let slug_s = slug.to_owned();
    let gate_row: Option<(Option<String>, Option<i64>, bool)> = state
        .db
        .run(move |conn| {
            let r: Option<(Option<String>, Option<i64>)> = conn
                .query_row("SELECT moved_to, gate_replies FROM sites WHERE slug = ?", [&slug_s], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((mv, gr)) = r else { return Ok(None) };
            let is_ward = !list_guardians(conn, &slug_s).unwrap_or_default().is_empty();
            Ok(Some((mv, gr, is_ward)))
        })
        .await
        .ok()
        .flatten();
    let Some((moved_to, gate_replies, is_ward)) = gate_row else {
        return ReplyOutcome::Refused;
    };
    if let Some(m) = moved_refusal(moved_to.as_deref(), "reply") {
        return ReplyOutcome::Moved(m);
    }
    if !ward_gate_allowed(gate_replies, is_ward) {
        return ReplyOutcome::Refused;
    }

    let rich_clean = html.map(sanitize).unwrap_or_default();
    let rich = if !to_plain_text(&rich_clean).trim().is_empty() { rich_clean } else { String::new() };
    static MEDIA_URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/[\w./-]+$").unwrap());
    static MEDIA_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(image|audio|video)/").unwrap());
    let valid_media: Vec<ReplyAttachment> = attachments
        .iter()
        .filter(|a| MEDIA_URL_RE.is_match(&a.url) && MEDIA_TYPE_RE.is_match(&a.media_type))
        .take(4)
        .map(|a| ReplyAttachment {
            url: a.url.clone(),
            media_type: a.media_type.clone(),
            name: a.name.chars().take(120).collect(),
        })
        .collect();
    if text.trim().is_empty() && rich.is_empty() && valid_media.is_empty() {
        return ReplyOutcome::Refused;
    }

    let me = actor_id(base, slug);
    let kept: Option<Vec<MentionPerson>> = mentions.map(|ms| {
        ms.iter()
            .filter(|m| is_http(&m.uri) && m.uri != me)
            .take(8)
            .map(|m| MentionPerson {
                uri: m.uri.clone(),
                url: if is_http(&m.url) { m.url.clone() } else { m.uri.clone() },
                handle: if m.handle.is_empty() {
                    derive_handle(&m.uri).chars().take(120).collect()
                } else {
                    m.handle.chars().take(120).collect()
                },
            })
            .collect()
    });

    let p_handle = if !parent.actor_handle.is_empty() {
        parent.actor_handle.clone()
    } else {
        derive_handle(&parent.actor_uri)
    };
    let mention_prefix = match &kept {
        Some(ks) => ks.iter().map(|k| mention_anchor(&k.uri, &k.url, &k.handle)).collect::<String>(),
        None if !parent.actor_uri.is_empty() && parent.actor_uri != me => {
            mention_anchor(&parent.actor_uri, parent.actor_url.as_deref().unwrap_or(""), &p_handle)
        }
        None => String::new(),
    };

    let (mut content, mres_inboxes) = if !rich.is_empty() {
        let (mr_html, inbs) = resolve_mentions_in_text(state, base, &rich).await;
        let processed = link_urls(&link_hashtags(base, &mr_html));
        static BLOCK_START_RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)^<(blockquote|ul|ol|pre|h[1-6]|div|hr)\b").unwrap());
        let c = if let Some(rest) = processed.strip_prefix("<p>") {
            format!("<p>{mention_prefix}{rest}")
        } else if BLOCK_START_RE.is_match(&processed) {
            format!("<p>{mention_prefix}</p>{processed}")
        } else {
            format!("<p>{mention_prefix}{processed}</p>")
        };
        (c, inbs)
    } else {
        let body_html = esc(text.trim()).replace("\r\n", "\n").replace('\n', "<br>");
        let (mr_html, inbs) = resolve_mentions_in_text(state, base, &body_html).await;
        (format!("<p>{mention_prefix}{}</p>", link_urls(&link_hashtags(base, &mr_html))), inbs)
    };
    if content == "<p></p>" {
        content.clear();
    }

    static LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z0-9-]+)?$").unwrap());
    let reply_lang = language.filter(|l| LANG_RE.is_match(l)).map(str::to_owned);
    let media_json: Option<String> = (!valid_media.is_empty()).then(|| {
        let arr: Vec<Value> = valid_media
            .iter()
            .map(|a| json!({ "url": a.url, "mediaType": a.media_type, "name": a.name }))
            .collect();
        js::stringify(&Value::Array(arr))
    });
    let mut story = emoji_story.and_then(normalize_emoji_story);
    if let Some(Value::Object(ref mut m)) = story
        && let Some(r_url) = m.get("render").and_then(Value::as_str).map(str::to_owned)
        && !valid_media.iter().any(|a| a.url == r_url)
    {
        m.shift_remove("render");
    }

    let parent_kept = kept.as_ref().is_none_or(|ks| ks.iter().any(|k| k.uri == parent.actor_uri));
    let to_actor_uri = if parent_kept {
        (!parent.actor_uri.is_empty()).then(|| parent.actor_uri.clone())
    } else {
        kept.as_ref().and_then(|ks| ks.first().map(|k| k.uri.clone()))
    };
    let to_handle = if parent_kept {
        Some(p_handle)
    } else {
        kept.as_ref().and_then(|ks| ks.first().map(|k| k.handle.clone()))
    };

    let slug_s = slug.to_owned();
    let pid_s = post_id.to_owned();
    let pslug_s = post_slug.map(str::to_owned);
    let irt_s = parent.object_uri.clone();
    let c_s = content.clone();
    let mj_s = media_json.clone();
    let vis_s = visibility.map(str::to_owned);
    let story_s = story.map(|v| js::stringify(&v));
    let base_s = base.to_owned();
    let pap = state.cfg.pap;
    let new_id = crate::random::uuid_v4();
    let nid_c = new_id.clone();

    enum DbOut {
        Dup(String),
        Ready(String, Value),
    }
    let Ok(db_res) = state
        .db
        .run(move |conn| {
            let dup: Option<String> = conn
                .query_row(
                    "SELECT id FROM ap_outbox WHERE site_slug = ? AND IFNULL(in_reply_to, '') = ? AND content = ? AND IFNULL(attachments, '') = IFNULL(?, '') LIMIT 1",
                    params![slug_s, irt_s, c_s, mj_s],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(d) = dup {
                return Ok(DbOut::Dup(d));
            }
            conn.execute(
                "INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, to_handle, content, language, attachments, created_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?,CURRENT_TIMESTAMP)",
                params![nid_c, slug_s, pid_s, pslug_s, irt_s, to_actor_uri, to_handle, c_s, reply_lang, mj_s],
            )?;
            if vis_s.as_deref() == Some("friends") {
                let _ = conn.execute("UPDATE ap_outbox SET visibility = 'friends' WHERE id = ?", [&nid_c]);
            }
            if let Some(ref st) = story_s {
                let _ = conn.execute("UPDATE ap_outbox SET emoji_story_json = ? WHERE id = ?", params![st, nid_c]);
            }
            let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug_s], JsRow::from_row)?;
            let row = conn.query_row("SELECT * FROM ap_outbox WHERE id = ?", [&nid_c], JsRow::from_row)?;
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            let env = NoteEnv::new(&base_s, pap);
            let note = build_reply_note(conn, &env, &site, &row)?;
            Ok(DbOut::Ready(pem, note))
        })
        .await
    else {
        return ReplyOutcome::Refused;
    };

    let (pem, note) = match db_res {
        DbOut::Dup(id) => return ReplyOutcome::Duplicate { id },
        DbOut::Ready(p, n) => (p, n),
    };

    let create = json!({
        "@context": *CONTEXT,
        "id": format!("{}#create", note.get("id").and_then(Value::as_str).unwrap_or("")),
        "type": "Create",
        "actor": me,
        "published": note.get("published").cloned().unwrap_or(Value::Null),
        "to": note.get("to").cloned().unwrap_or_else(|| json!([])),
        "cc": note.get("cc").cloned().unwrap_or_else(|| json!([])),
        "object": note,
    });

    let mut inboxes: HashSet<String> = HashSet::new();
    let targets: Vec<String> = match kept {
        Some(ks) => ks.into_iter().map(|k| k.uri).collect(),
        None if !parent.actor_uri.is_empty() && parent.actor_uri != me => vec![parent.actor_uri.clone()],
        None => vec![],
    };
    for uri in targets {
        if let Some(a) = fetch_actor(state, base, &uri, &[slug.to_owned()], "reply_target").await
            && let Some(inb) = a
                .get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .or_else(|| a.get("inbox").and_then(Value::as_str))
        {
            inboxes.insert(inb.to_owned());
        }
    }
    for i in parent.thread_inboxes.iter().chain(mres_inboxes.iter()) {
        if !i.is_empty() {
            inboxes.insert(i.clone());
        }
    }
    let own = own_inboxes(base, slug);
    inboxes.retain(|x| !own.contains(x));

    let reached_list: Vec<String> = inboxes.iter().filter(|s| is_http(s)).cloned().collect();
    let nid_s = new_id.clone();
    let slug_s = slug.to_owned();
    let fol_inboxes = state
        .db
        .run(move |conn| {
            let _ = conn.execute("UPDATE ap_outbox SET reached = ? WHERE id = ?", params![js::stringify(&json!(reached_list)), nid_s]);
            Ok(follower_shared_inboxes(conn, &slug_s))
        })
        .await
        .unwrap_or_default();
    for i in fol_inboxes {
        if !own.contains(&i) {
            inboxes.insert(i);
        }
    }

    let key_id = format!("{me}#main-key");
    let mut delivered = 0usize;
    for inbox in inboxes {
        if deliver_now_or_queue(state, slug, &inbox, &create, &key_id, &pem).await == super::delivery::DeliveryOutcome::Sent {
            delivered += 1;
        }
    }
    ReplyOutcome::Sent { id: new_id, content, delivered }
}

async fn deliver_to_reached(state: &AppState, base: &str, slug: &str, row: &JsRow, activity: &Value, extra: &[String]) -> usize {
    let me = actor_id(base, slug);
    let direct = row.str("visibility").as_deref() == Some("direct");
    let known: Vec<String> = row
        .str("reached")
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();
    let mut inboxes: HashSet<String> = known.iter().chain(extra.iter()).cloned().collect();
    let mut people: HashSet<String> = HashSet::new();
    if direct {
        if let Some(ta) = row.str("to_actor").filter(|s| !s.is_empty()) {
            people.insert(ta);
        }
        if let Some(tas) = row.str("to_actors").and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()) {
            for u in tas {
                if !u.is_empty() {
                    people.insert(u);
                }
            }
        }
    } else {
        if let Some(ta) = row.str("to_actor").filter(|s| !s.is_empty()) {
            people.insert(ta);
        }
        for t in mention_tags(&row.str("content").unwrap_or_default()) {
            if let Some(h) = t.get("href").and_then(Value::as_str) {
                people.insert(h.to_owned());
            }
        }
    }

    let mut delivered = 0usize;
    for uri in people {
        if uri == me {
            continue;
        }
        let is_local = {
            let b_s = base.to_owned();
            let u_s = uri.clone();
            state.db.run(move |conn| Ok(local_slug_of(conn, &b_s, &u_s).is_some())).await.unwrap_or(false)
        };
        if direct && is_local {
            if deliver_to_actor(state, base, slug, &uri, activity.clone()).await {
                delivered += 1;
            }
            continue;
        }
        if !known.is_empty() {
            continue;
        }
        if let Some(a) = fetch_actor(state, base, &uri, &[slug.to_owned()], "reached").await
            && let Some(inb) = a
                .get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .or_else(|| a.get("inbox").and_then(Value::as_str))
        {
            inboxes.insert(inb.to_owned());
        }
    }

    let slug_s = slug.to_owned();
    let pem_opt: Option<String> = state
        .db
        .run(move |conn| {
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            if !direct {
                Ok(Some((pem, follower_shared_inboxes(conn, &slug_s))))
            } else {
                Ok(Some((pem, vec![])))
            }
        })
        .await
        .ok()
        .flatten()
        .map(|(pem, fols)| {
            for f in fols {
                inboxes.insert(f);
            }
            pem
        });
    let Some(pem) = pem_opt else { return delivered };
    let own = own_inboxes(base, slug);
    inboxes.retain(|x| !x.is_empty() && !own.contains(x));
    let key_id = format!("{me}#main-key");
    for inbox in inboxes {
        if deliver_now_or_queue(state, slug, &inbox, activity, &key_id, &pem).await == super::delivery::DeliveryOutcome::Sent {
            delivered += 1;
        }
    }
    delivered
}

pub async fn deliver_outbox_delete(state: &AppState, base: &str, slug: &str, outbox_id: &str) -> bool {
    let oid_s = outbox_id.to_owned();
    let row = state.db.run(move |conn| sent_row(conn, &oid_s)).await.ok().flatten();
    let Some(row) = row else { return false };
    if row.str("site_slug").as_deref() != Some(slug) {
        return false;
    }
    if !base.is_empty() {
        let me = actor_id(base, slug);
        let nid = note_id(base, outbox_id);
        let direct = row.str("visibility").as_deref() == Some("direct");
        let to: Value = if direct {
            let mut v = Vec::new();
            if let Some(ta) = row.str("to_actor") {
                v.push(ta);
            }
            if let Some(tas) = row.str("to_actors").and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()) {
                for u in tas {
                    if !v.contains(&u) {
                        v.push(u);
                    }
                }
            }
            json!(v)
        } else {
            json!([PUBLIC])
        };
        let del = json!({
            "@context": *CONTEXT,
            "id": format!("{nid}#delete-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
            "type": "Delete",
            "actor": me,
            "to": to,
            "object": { "id": nid, "type": "Tombstone" },
        });
        let _ = deliver_to_reached(state, base, slug, &row, &del, &[]).await;
    }
    let oid_s = outbox_id.to_owned();
    let _ = state.db.run(move |conn| conn.execute("DELETE FROM ap_outbox WHERE id = ?", [&oid_s]).map(|_| ())).await;
    true
}

/// `sendFollowDecision(guardianSite, review, decision)`.
pub async fn send_follow_decision(
    state: &AppState,
    base: &str,
    guardian_slug: &str,
    review_id: &str,
    ward_uri: &str,
    ward_inbox: Option<&str>,
    follower_uri: &str,
    follow_json: Option<&str>,
    decision: &str,
) -> bool {
    let me = actor_id(base, guardian_slug);
    let sl = guardian_slug.to_owned();
    let Ok(pem) = state.db.run(move |conn| get_or_create_keys(conn, &sl).map(|(_, p)| p)).await else {
        return false;
    };
    let fo: Value = follow_json
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| json!({ "id": review_id, "type": "Follow", "actor": follower_uri, "object": ward_uri }));
    let activity = json!({
        "@context": *CONTEXT,
        "id": format!("{me}#followdec-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": if decision == "reject" { "Reject" } else { "Accept" },
        "actor": me,
        "to": [ward_uri],
        "object": fo,
        "shaer:followApproval": true,
    });
    if let Some(inb) = ward_inbox.filter(|s| !s.is_empty()) {
        return !matches!(
            deliver_now_or_queue(state, guardian_slug, inb, &activity, &format!("{me}#main-key"), &pem).await,
            DeliveryOutcome::Cancelled
        );
    }
    true
}

/// `proposeGate(site, wardUri, feature, allow)`.
pub async fn propose_gate(
    state: &AppState,
    base: &str,
    guardian_slug: &str,
    ward_uri: &str,
    feature: &str,
    allow: bool,
) -> Result<Value, (u16, &'static str)> {
    let uri = ward_uri.trim();
    if uri.is_empty() {
        return Err((400, "empty_uri"));
    }
    if feature_column(feature).is_none() {
        return Err((400, "unknown_feature"));
    }
    let sl = guardian_slug.to_owned();
    let u_s = uri.to_owned();
    let is_ward = state
        .db
        .run(move |conn| Ok(list_wards(conn, &sl).into_iter().any(|w| w == u_s)))
        .await
        .unwrap_or(false);
    if !is_ward {
        return Err((403, "not_your_ward"));
    }
    let me = actor_id(base, guardian_slug);
    let offer_id = format!("{me}/gated/{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid());
    let offer = build_gated_offer(&offer_id, &me, uri, feature, allow);
    let sl = guardian_slug.to_owned();
    let u_s = uri.to_owned();
    let oid_s = offer_id.clone();
    let feat_s = feature.to_owned();
    let base_s = base.to_owned();
    let progress: Option<(usize, usize, usize)> = state
        .db
        .run(move |conn| {
            gated_record_sent(conn, &oid_s, &sl, &u_s, &feat_s, allow);
            Ok(local_slug_of(conn, &base_s, &u_s).map(|ls| gated_progress(conn, &ls, &feat_s)))
        })
        .await
        .ok()
        .flatten();
    let _ = deliver_to_actor(state, base, guardian_slug, uri, offer).await;
    let mut out = json!({ "ok": true, "allow": allow, "state": "open", "offerId": offer_id });
    if let Some((votes, need, of)) = progress {
        out["votes"] = json!(votes);
        out["need"] = json!(need);
        out["of"] = json!(of);
    } else {
        out["federated"] = json!(true);
    }
    Ok(out)
}

/// `sendInteraction(site, kind, targetNoteId, authorUri)`.
pub async fn send_interaction(
    state: &AppState,
    base: &str,
    slug: &str,
    kind: &str,
    target_note_id: &str,
    author_uri: Option<&str>,
) -> Result<usize, (&'static str, Option<String>)> {
    if base.is_empty() || slug.is_empty() || target_note_id.is_empty() {
        return Err(("config", None));
    }
    let sl = slug.to_owned();
    let mv = state
        .db
        .run(move |conn| {
            let m: Option<Option<String>> = conn
                .query_row("SELECT moved_to FROM sites WHERE slug = ?", [&sl], |r| r.get(0))
                .optional()?;
            Ok(m.flatten())
        })
        .await
        .ok()
        .flatten();
    if let Some(m) = moved_refusal(mv.as_deref(), &format!("interaction:{kind}")) {
        return Err(("moved", Some(m)));
    }

    let me = actor_id(base, slug);
    let fanout = kind == "boost" || kind == "unboost";
    let followers_col = format!("{me}/followers");
    let audience = match author_uri {
        Some(au) if !au.is_empty() => json!([followers_col, au]),
        _ => json!([followers_col]),
    };

    let sl = slug.to_owned();
    let tgt = target_note_id.to_owned();
    let k_s = kind.to_owned();
    let me_s = me.clone();
    let Ok((pem, fols, act)) = state
        .db
        .run(move |conn| {
            let (_, pem) = get_or_create_keys(conn, &sl)?;
            let fols = if fanout { follower_shared_inboxes(conn, &sl) } else { vec![] };
            let ts = jiff::Timestamp::now().as_millisecond();
            let rnd = new_rid();
            let act = if k_s == "unboost" || k_s == "unlike" {
                let inner = if k_s == "unboost" { "Announce" } else { "Like" };
                let sent_as = take_sent_reaction(conn, &sl, &tgt, &k_s[2..])
                    .unwrap_or_else(|| format!("{me_s}/{}/{ts}-{rnd}", inner.to_ascii_lowercase()));
                let mut m = serde_json::Map::new();
                m.insert("@context".into(), CONTEXT.clone());
                m.insert("id".into(), format!("{me_s}/undo/{ts}-{rnd}").into());
                m.insert("type".into(), "Undo".into());
                m.insert("actor".into(), me_s.clone().into());
                m.insert("object".into(), json!({ "id": sent_as, "type": inner, "actor": me_s, "object": tgt }));
                if k_s == "unboost" {
                    m.insert("to".into(), json!([PUBLIC]));
                    m.insert("cc".into(), audience);
                }
                Value::Object(m)
            } else {
                let ty = if k_s == "boost" { "Announce" } else { "Like" };
                let fresh_id = format!("{me_s}/{}/{ts}-{rnd}", ty.to_ascii_lowercase());
                let act_id = remember_sent_reaction(conn, &sl, &tgt, &k_s, &fresh_id);
                let mut m = serde_json::Map::new();
                m.insert("@context".into(), CONTEXT.clone());
                m.insert("id".into(), act_id.into());
                m.insert("type".into(), ty.into());
                m.insert("actor".into(), me_s.into());
                m.insert("object".into(), tgt.into());
                if ty == "Announce" {
                    m.insert("published".into(), js::now_iso().into());
                    m.insert("to".into(), json!([PUBLIC]));
                    m.insert("cc".into(), audience);
                }
                Value::Object(m)
            };
            Ok((pem, fols, act))
        })
        .await
    else {
        return Err(("config", None));
    };

    let mut inboxes: HashSet<String> = HashSet::new();
    if let Some(au) = author_uri.filter(|s| !s.is_empty())
        && let Some(a) = fetch_actor(state, base, au, &[slug.to_owned()], "interaction").await
        && let Some(inb) = a
            .get("inbox")
            .and_then(Value::as_str)
            .or_else(|| a.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str))
    {
        inboxes.insert(inb.to_owned());
    }
    for f in fols {
        inboxes.insert(f);
    }
    let own = own_inboxes(base, slug);
    inboxes.retain(|x| !x.is_empty() && !own.contains(x));
    let key_id = format!("{me}#main-key");
    let count = inboxes.len();
    for inbox in inboxes {
        let _ = deliver_now_or_queue(state, slug, &inbox, &act, &key_id, &pem).await;
    }
    Ok(count)
}

/// `sendReport(site, { objectUri, actorUri, reason })`: stuurt `Flag`.
pub async fn send_report(
    state: &AppState,
    base: &str,
    slug: &str,
    object_uri: Option<&str>,
    actor_uri: Option<&str>,
    reason: &str,
) -> Result<(), &'static str> {
    if base.is_empty() || slug.is_empty() {
        return Err("config");
    }
    let mut target_actor = actor_uri.map(str::to_owned);
    let mut note_uri: Option<String> = None;
    if let Some(ou) = object_uri.filter(|s| is_http(s)) {
        let (st, doc) = ap_get_json(&state.cfg, ou).await;
        if (200..300).contains(&st)
            && let Some(n) = doc
            && let Some(nid) = n.get("id").and_then(Value::as_str)
        {
            note_uri = Some(nid.to_owned());
            if target_actor.is_none() {
                target_actor = actor_uri_of(n.get("attributedTo"));
            }
        } else if target_actor.is_none() {
            return Err("not_found");
        }
    }
    let Some(ta) = target_actor.filter(|s| is_http(s)) else {
        return Err("not_found");
    };
    let Some(a) = fetch_actor(state, base, &ta, &[slug.to_owned()], "report").await else {
        return Err("unreachable");
    };
    let Some(inbox) = a
        .get("inbox")
        .and_then(Value::as_str)
        .or_else(|| a.get("endpoints").and_then(|e| e.get("sharedInbox")).and_then(Value::as_str))
    else {
        return Err("unreachable");
    };
    let sl = slug.to_owned();
    let Ok(pem) = state.db.run(move |conn| get_or_create_keys(conn, &sl).map(|(_, p)| p)).await else {
        return Err("config");
    };
    let me = actor_id(base, slug);
    let mut objects = vec![ta.clone()];
    if let Some(nu) = note_uri.filter(|u| u != &ta) {
        objects.push(nu);
    }
    let clean_reason: String = plain_moderation_reason(reason).chars().take(3000).collect();
    let flag = json!({
        "@context": *CONTEXT,
        "id": format!("{me}#report-{}-{}", jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": "Flag",
        "actor": me,
        "content": clean_reason,
        "object": objects,
        "to": [ta],
    });
    match deliver_now_or_queue(state, slug, inbox, &flag, &format!("{me}#main-key"), &pem).await {
        super::delivery::DeliveryOutcome::Cancelled => Err("account_suspended"),
        _ => Ok(()),
    }
}

/// `moveAccount(site, targetRaw)`: FEP-7628 verhuizing aankondigen met backreference-controle.
pub async fn move_account(state: &AppState, base: &str, slug: &str, target_raw: &str) -> Result<(String, usize), (&'static str, Option<String>)> {
    if base.is_empty() || slug.is_empty() {
        return Err(("config", None));
    }
    let sl = slug.to_owned();
    let gate_check: Option<(Option<String>, Option<i64>, bool)> = state
        .db
        .run(move |conn| {
            let row: Option<(Option<String>, Option<i64>)> = conn
                .query_row("SELECT moved_to, gate_account_move FROM sites WHERE slug = ?", [&sl], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((mv, gm)) = row else { return Ok(None) };
            let is_ward = !list_guardians(conn, &sl).unwrap_or_default().is_empty();
            Ok(Some((mv, gm, is_ward)))
        })
        .await
        .ok()
        .flatten();
    let Some((moved_to, gate_move, is_ward)) = gate_check else {
        return Err(("config", None));
    };
    if let Some(m) = moved_lock(moved_to.as_deref()) {
        return Err(("already_moved", Some(m)));
    }
    if !ward_gate_allowed(gate_move, is_ward) {
        return Err(("guarded_account", None));
    }

    let s = target_raw.trim();
    let target_uri = if is_http(s) {
        safe_url_str(s)
    } else if s.contains('@') {
        webfinger_resolve(&state.cfg, s).await
    } else {
        None
    };
    let Some(target_uri) = target_uri else {
        return Err(("not_found", None));
    };
    let me = actor_id(base, slug);
    if target_uri == me {
        return Err(("self", None));
    }
    let (_, target_opt) = signed_get_json(state, base, slug, &target_uri).await;
    let Some(target_doc) = target_opt else {
        return Err(("unreachable", None));
    };
    let Some(target_id) = target_doc.get("id").and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned) else {
        return Err(("unreachable", None));
    };
    if target_doc.get("inbox").and_then(Value::as_str).is_none_or(str::is_empty) {
        return Err(("unreachable", None));
    }
    let aka: Vec<&str> = match target_doc.get("alsoKnownAs") {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().or_else(|| x.get("id").and_then(Value::as_str))).collect(),
        Some(v) => v.as_str().or_else(|| v.get("id").and_then(Value::as_str)).into_iter().collect(),
        None => vec![],
    };
    if !aka.contains(&me.as_str()) {
        return Err(("no_backreference", None));
    }

    let sl = slug.to_owned();
    let tid_s = target_id.clone();
    let base_s = base.to_owned();
    let cfg = state.cfg.clone();
    let themes = state.themes.clone();
    let Ok((inboxes, pem, update, mv)) = state
        .db
        .run(move |conn| {
            conn.execute("UPDATE sites SET moved_to = ? WHERE slug = ?", params![tid_s, sl])?;
            let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&sl], JsRow::from_row)?;
            let (_, pem) = get_or_create_keys(conn, &sl)?;
            let env = ActorEnv { base: &base_s, pap: cfg.pap, themes: &themes };
            let doc = build_actor(conn, &env, &site)?;
            let me_s = actor_id(&base_s, &sl);
            let ts = jiff::Timestamp::now().as_millisecond();
            let rnd = new_rid();
            let mv = json!({
                "@context": *CONTEXT,
                "id": format!("{me_s}#move-{ts}-{rnd}"),
                "type": "Move",
                "actor": me_s,
                "object": me_s,
                "target": tid_s,
                "to": [format!("{me_s}/followers")],
            });
            let update = json!({
                "@context": *CONTEXT,
                "id": format!("{me_s}#update-{ts}-{rnd}"),
                "type": "Update",
                "actor": me_s,
                "to": [PUBLIC],
                "cc": [format!("{me_s}/followers")],
                "object": doc,
                "published": js::now_iso(),
            });
            let inb: HashSet<String> = follower_shared_inboxes(conn, &sl).into_iter().collect();
            Ok((inb.into_iter().collect::<Vec<String>>(), pem, update, mv))
        })
        .await
    else {
        return Err(("config", None));
    };

    let key_id = format!("{me}#main-key");
    let cnt = inboxes.len();
    for inbox in inboxes {
        let _ = deliver_now_or_queue(state, slug, &inbox, &update, &key_id, &pem).await;
        let _ = deliver_now_or_queue(state, slug, &inbox, &mv, &key_id, &pem).await;
    }
    Ok((target_id, cnt))
}

pub fn reject_interaction(conn: &Connection, slug: &str, interaction_id: i64, reason: Option<&str>) -> Result<(Option<String>, Option<String>), &'static str> {
    if slug.is_empty() {
        return Err("forbidden");
    }
    let row = conn
        .query_row("SELECT post_id, object_uri, actor_uri FROM ap_interactions WHERE id = ?", [interaction_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
        })
        .optional()
        .ok()
        .flatten()
        .ok_or("not_found")?;
    let owns = conn
        .query_row(
            "SELECT 1 FROM posts WHERE id = ? AND site_id = (SELECT id FROM sites WHERE slug = ?)",
            params![row.0, slug],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    if !owns {
        return Err("forbidden");
    }
    if let Some(ref ou) = row.1 {
        let _ = conn.execute(
            "INSERT OR IGNORE INTO ap_rejected_objects (object_uri, post_id, reason) VALUES (?,?,?)",
            params![ou, row.0, reason.unwrap_or("removed by site owner")],
        );
    }
    let _ = conn.execute("DELETE FROM ap_interactions WHERE id = ?", [interaction_id]);
    Ok((row.1, row.2))
}

pub fn interaction_report_target(conn: &Connection, slug: &str, interaction_id: i64) -> Option<(Option<String>, Option<String>)> {
    if slug.is_empty() {
        return None;
    }
    let row = conn
        .query_row("SELECT post_id, object_uri, actor_uri FROM ap_interactions WHERE id = ?", [interaction_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
        })
        .optional()
        .ok()
        .flatten()?;
    let owns = conn
        .query_row(
            "SELECT 1 FROM posts WHERE id = ? AND site_id = (SELECT id FROM sites WHERE slug = ?)",
            params![row.0, slug],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    owns.then_some((row.1, row.2))
}

pub fn set_interaction_boosted(conn: &Connection, id: i64, on: bool) {
    let _ = conn.execute("UPDATE ap_interactions SET acted_boost = ? WHERE id = ?", params![if on { 1 } else { 0 }, id]);
}

pub fn set_interaction_liked(conn: &Connection, id: i64, on: bool) {
    let _ = conn.execute("UPDATE ap_interactions SET acted_like = ? WHERE id = ?", params![if on { 1 } else { 0 }, id]);
}

fn local_note_object_sync(conn: &Connection, pap: bool, base: &str, url: &str, for_slug: Option<&str>) -> Option<Value> {
    let pid = post_id_from_note_url(url, base)?;
    if let Ok(Some(post)) = conn
        .query_row("SELECT * FROM posts WHERE id = ? AND status = 'published'", [&pid], JsRow::from_row)
        .optional()
    {
        let site_id = post.str("site_id").unwrap_or_default();
        let site = conn
            .query_row("SELECT * FROM sites WHERE id = ?", [&site_id], JsRow::from_row)
            .optional()
            .ok()
            .flatten()?;
        let slug = site.str("slug").unwrap_or_default();
        if pap_site_suspended(conn, pap, &slug).unwrap_or(false) {
            return None;
        }
        let non_public = post.truthy("fan_only") || matches!(post.str("ap_visibility").as_deref(), Some("friends") | Some("direct"));
        if non_public && for_slug != Some(slug.as_str()) {
            return None;
        }
        let env = NoteEnv::new(base, pap);
        return build_note(conn, &env, &site, &post).ok();
    }
    if let Ok(Some(row)) = sent_row(conn, &pid) {
        let sl = row.str("site_slug").unwrap_or_default();
        if for_slug == Some(sl.as_str()) || may_read_sent_note(conn, &row, for_slug.map(|s| actor_id(base, s)).as_deref()) {
            let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&sl], JsRow::from_row).ok()?;
            let env = NoteEnv::new(base, pap);
            return build_reply_note(conn, &env, &site, &row).ok();
        }
    }
    let _ = (may_read_note, note_audience, self_author);
    None
}

async fn fetch_note_or_local(state: &AppState, base: &str, url: &str, as_slug: Option<&str>) -> (u16, Option<Value>) {
    let b_s = base.to_owned();
    let u_s = url.to_owned();
    let sl_s = as_slug.map(str::to_owned);
    let pap = state.cfg.pap;
    if let Ok(Some(local)) = state.db.run(move |conn| Ok(local_note_object_sync(conn, pap, &b_s, &u_s, sl_s.as_deref()))).await {
        return (200, Some(local));
    }
    if let Some(sl) = as_slug.filter(|s| !s.is_empty()) {
        return signed_get_json(state, base, sl, url).await;
    }
    let doc = fetch_actor(state, base, url, &[], "remote_note").await;
    (if doc.is_some() { 200 } else { 0 }, doc)
}

/// `resolveRemoteNote(url, { asSlug })`: haalt post + ouder-inboxen op voor reply/boost/like.
pub async fn resolve_remote_note(state: &AppState, base: &str, url: &str, as_slug: Option<&str>) -> Option<Value> {
    if !is_http(url) {
        return None;
    }
    let (_, note) = fetch_note_or_local(state, base, url, as_slug).await;
    let note = note?;
    let obj_id = note.get("id").and_then(Value::as_str).filter(|s| !s.is_empty())?.to_owned();
    let actor_uri = actor_uri_of(note.get("attributedTo"))?;
    let signers: Vec<String> = as_slug.filter(|s| !s.is_empty()).map(|s| vec![s.to_owned()]).unwrap_or_default();
    let actor_doc = fetch_actor(state, base, &actor_uri, &signers, "resolve_note_actor").await;
    let ai = actor_info(actor_doc.as_ref(), &actor_uri);

    let b_s = base.to_owned();
    let oid_s = obj_id.clone();
    let pap = state.cfg.pap;
    let local_post_id = state
        .db
        .run(move |conn| Ok(find_thread_target(conn, pap, &oid_s, &b_s).map(|(p, _)| p)))
        .await
        .ok()
        .flatten()
        .unwrap_or_default();

    let mut thread_inboxes = Vec::new();
    let mut seen_inb = HashSet::new();
    let mut cursor = super::timeline::id_of(note.get("inReplyTo")).map(str::to_owned);
    for _ in 0..6 {
        let Some(u) = cursor.take() else { break };
        let (_, pn_opt) = fetch_note_or_local(state, base, &u, as_slug).await;
        let Some(pn) = pn_opt else { break };
        if let Some(pa) = actor_uri_of(pn.get("attributedTo"))
            && pa != actor_uri
            && let Some(pa_doc) = fetch_actor(state, base, &pa, &signers, "thread_chain").await
            && let Some(inb) = pa_doc
                .get("endpoints")
                .and_then(|e| e.get("sharedInbox"))
                .and_then(Value::as_str)
                .or_else(|| pa_doc.get("inbox").and_then(Value::as_str))
            && seen_inb.insert(inb.to_owned())
        {
            thread_inboxes.push(inb.to_owned());
        }
        cursor = super::timeline::id_of(pn.get("inReplyTo")).map(str::to_owned);
    }

    static SHORTCODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):[^\]]+\]\]").unwrap());
    let mut raw_html = SHORTCODE_RE
        .replace_all(note.get("content").and_then(Value::as_str).unwrap_or(""), "")
        .into_owned();
    let n_type = note.get("type").and_then(Value::as_str).unwrap_or("");
    if let Some(name) = note.get("name").and_then(Value::as_str)
        && !name.is_empty()
        && !n_type.is_empty()
        && n_type != "Note"
    {
        raw_html = format!("<p><strong>{}</strong></p>{raw_html}", esc(name));
    }
    let media_str = media_from_note(&note);
    let media_arr: Vec<Value> = serde_json::from_str(&media_str).unwrap_or_default();
    let images: Vec<String> = media_arr
        .iter()
        .filter(|m| {
            m.get("type")
                .and_then(Value::as_str)
                .is_none_or(|t| t.to_ascii_lowercase().starts_with("image/"))
        })
        .filter_map(|m| m.get("url").and_then(Value::as_str).and_then(safe_url_str))
        .collect();
    let preview: String = to_plain_text(note.get("content").and_then(Value::as_str).unwrap_or(""))
        .chars()
        .take(240)
        .collect();
    let _ = extract_emoji_tags(note.get("tag"));
    Some(json!({
        "object_uri": safe_url_str(&obj_id).unwrap_or(obj_id),
        "actor_uri": actor_uri,
        "actor_url": ai.url,
        "actor_handle": ai.handle,
        "actor_name": ai.name,
        "actor_icon": ai.icon,
        "url": safe_url_str(note.get("url").and_then(Value::as_str).unwrap_or(url)).unwrap_or_else(|| url.to_owned()),
        "content": sanitize(&raw_html),
        "sensitive": note.get("sensitive").is_some_and(is_truthy),
        "cw": super::timeline::content_warning(&note).unwrap_or_default(),
        "images": images,
        "media": media_str,
        "threadInboxes": thread_inboxes,
        "localPostId": local_post_id,
        "poll": parse_poll(&note),
        "preview": preview,
        "visibility": note_visibility(&note),
    }))
}

/// `filterThreadToCircle(slug, notes)` uit `ActivityPubService.js`.
pub fn filter_thread_to_circle(conn: &Connection, slug: &str, notes: Vec<Value>) -> (Vec<Value>, usize) {
    let mut circle = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT actor_uri FROM ap_following WHERE slug = ? AND status = 'accepted'")
        && let Ok(rows) = stmt.query_map([slug], |r| r.get::<_, String>(0))
    {
        for u in rows.flatten() {
            circle.insert(u);
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT actor_uri FROM ap_followers WHERE slug = ?")
        && let Ok(rows) = stmt.query_map([slug], |r| r.get::<_, String>(0))
    {
        for u in rows.flatten() {
            circle.insert(u);
        }
    }
    let mut kept = Vec::new();
    let mut hidden = 0usize;
    for n in notes {
        if actor_uri_of(n.get("attributedTo")).is_some_and(|u| circle.contains(&u)) {
            kept.push(n);
        } else {
            hidden += 1;
        }
    }
    (kept, hidden)
}

fn collection_items(v: &Value) -> Vec<Value> {
    v.get("orderedItems")
        .or_else(|| v.get("items"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn reader_note(o: &Value, actor_uri: &str, author_doc: Option<&Value>, parent_fallback: Option<&str>) -> Value {
    let ai = actor_info(author_doc, actor_uri);
    let media_arr: Vec<Value> = serde_json::from_str(&media_from_note(o)).unwrap_or_default();
    let raw_html = o.get("content").and_then(Value::as_str).unwrap_or("");
    let irt = super::timeline::id_of(o.get("inReplyTo")).or(parent_fallback);
    json!({
        "id": o.get("id").and_then(Value::as_str).unwrap_or(""),
        "type": o.get("type").and_then(Value::as_str).unwrap_or("Note"),
        "attributedTo": {
            "id": actor_uri,
            "name": ai.name,
            "preferredUsername": ai.handle,
            "icon": ai.icon,
            "url": ai.url,
        },
        "content": sanitize(raw_html),
        "published": o.get("published").cloned().unwrap_or(Value::Null),
        "inReplyTo": irt,
        "attachment": media_arr,
        "sensitive": o.get("sensitive").is_some_and(is_truthy),
        "summary": super::timeline::content_warning(o),
    })
}

/// `getThread(slug, objectUri)`: haalt maximaal 30 replies onder een note op (2 min cache).
pub async fn get_thread(state: &AppState, base: &str, slug: &str, object_uri: &str) -> (Vec<Value>, bool, u16) {
    let key = format!("{slug}|{object_uri}");
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let cached = {
        state
            .publish
            .thread_cache
            .lock()
            .unwrap()
            .get(&key)
            .filter(|h| now_ms - h.at_ms < 120_000)
            .map(|h| (h.root_actor.clone(), h.notes.clone(), h.found, h.source_status))
    };
    if let Some((root_opt, notes, found, st)) = cached {
        if state.cfg.pap
            && let Some(ra) = root_opt
        {
            let b_s = base.to_owned();
            if state
                .db
                .run(move |conn| Ok(pap_actor_suspended(conn, true, Some(&b_s), &ra).unwrap_or(false)))
                .await
                .unwrap_or(false)
            {
                return (vec![], false, 404);
            }
        }
        return (notes, found, st);
    }

    let (source_status, note_opt) = fetch_note_or_local(state, base, object_uri, Some(slug)).await;
    let Some(note) = note_opt else {
        return (vec![], false, source_status);
    };
    let root_actor = actor_uri_of(note.get("attributedTo"));
    if let Some(ref ra) = root_actor {
        let ra_s = ra.clone();
        let b_s = base.to_owned();
        let pap = state.cfg.pap;
        if state
            .db
            .run(move |conn| Ok(pap_actor_suspended(conn, pap, Some(&b_s), &ra_s).unwrap_or(false)))
            .await
            .unwrap_or(false)
        {
            return (vec![], false, 404);
        }
    }

    let mut coll: Option<Value> = match note.get("replies") {
        Some(Value::String(u)) => signed_get_json(state, base, slug, u).await.1,
        Some(obj @ Value::Object(_)) => {
            if !collection_items(obj).is_empty() || obj.get("first").is_some() {
                Some(obj.clone())
            } else if let Some(id) = obj.get("id").and_then(Value::as_str) {
                signed_get_json(state, base, slug, id).await.1
            } else {
                Some(obj.clone())
            }
        }
        _ => None,
    };

    if let Some(ref c) = coll
        && collection_items(c).is_empty()
        && let Some(first) = c.get("first")
    {
        coll = match first {
            Value::String(u) => signed_get_json(state, base, slug, u).await.1,
            obj @ Value::Object(_) => Some(obj.clone()),
            _ => None,
        };
    }

    let mut raw_items = Vec::new();
    let mut pages = 0usize;
    while let Some(node) = coll
        && pages < 3
        && raw_items.len() < 30
    {
        pages += 1;
        raw_items.extend(collection_items(&node));
        coll = match node.get("next") {
            Some(Value::String(u)) => signed_get_json(state, base, slug, u).await.1,
            Some(obj @ Value::Object(_)) => Some(obj.clone()),
            _ => None,
        };
    }
    raw_items.truncate(30);

    let mut kept = Vec::new();
    for it in raw_items {
        let obj_opt = match it {
            Value::String(u) => fetch_note_or_local(state, base, &u, Some(slug)).await.1,
            ref m if m.get("object").is_some_and(Value::is_object) => Some(m["object"].clone()),
            other => Some(other),
        };
        let Some(o) = obj_opt else { continue };
        if o.get("id").and_then(Value::as_str).is_none_or(str::is_empty) {
            continue;
        }
        let Some(au) = actor_uri_of(o.get("attributedTo")) else { continue };
        let au_s = au.clone();
        if state.db.run(move |conn| Ok(is_blocked_any(conn, &au_s))).await.unwrap_or(false) {
            continue;
        }
        kept.push((o, au));
    }

    let mut authors = HashMap::new();
    for (_, au) in &kept {
        if !authors.contains_key(au) {
            let doc = fetch_actor(state, base, au, &[slug.to_owned()], "thread_author").await;
            authors.insert(au.clone(), doc);
        }
    }
    let mut notes: Vec<Value> = kept
        .iter()
        .map(|(o, au)| reader_note(o, au, authors.get(au).and_then(|x| x.as_ref()), Some(object_uri)))
        .collect();
    notes.sort_by(|a, b| {
        a.get("published")
            .and_then(Value::as_str)
            .unwrap_or("")
            .cmp(b.get("published").and_then(Value::as_str).unwrap_or(""))
    });

    let mut cache = state.publish.thread_cache.lock().unwrap();
    if cache.len() >= 200
        && let Some(oldest_k) = cache.iter().min_by_key(|(_, v)| v.at_ms).map(|(k, _)| k.clone())
    {
        cache.remove(&oldest_k);
    }
    cache.insert(
        key,
        ThreadCacheEntry { at_ms: now_ms, root_actor, notes: notes.clone(), found: true, source_status },
    );
    (notes, true, source_status)
}

/// `getObject(slug, objectUri)`: één externe of lokale note ondertekend ophalen.
pub async fn get_object(state: &AppState, base: &str, slug: &str, object_uri: &str) -> (Option<Value>, bool, u16) {
    let (status, opt) = fetch_note_or_local(state, base, object_uri, Some(slug)).await;
    let Some(o) = opt else { return (None, false, status) };
    if o.get("id").and_then(Value::as_str).is_none_or(str::is_empty) {
        return (None, false, status);
    }
    let Some(au) = actor_uri_of(o.get("attributedTo")) else { return (None, false, status) };
    let au_s = au.clone();
    let b_s = base.to_owned();
    let pap = state.cfg.pap;
    let blocked_or_susp = state
        .db
        .run(move |conn| Ok(is_blocked_any(conn, &au_s) || pap_actor_suspended(conn, pap, Some(&b_s), &au_s).unwrap_or(false)))
        .await
        .unwrap_or(false);
    if blocked_or_susp {
        return (None, false, 404);
    }
    let author = fetch_actor(state, base, &au, &[slug.to_owned()], "get_object").await;
    (Some(reader_note(&o, &au, author.as_ref(), None)), true, status)
}

/// `getChain(slug, objectUri)`: keten boven een note (oudste eerst).
pub async fn get_chain(state: &AppState, base: &str, slug: &str, object_uri: &str, limit: usize) -> (Vec<Value>, bool, u16) {
    let mut notes = Vec::new();
    let mut seen = HashSet::new();
    let mut uri = Some(object_uri.to_owned());
    while let Some(u) = uri.take()
        && !seen.contains(&u)
        && notes.len() < limit
    {
        seen.insert(u.clone());
        let (note_opt, found, st) = get_object(state, base, slug, &u).await;
        if !found || note_opt.is_none() {
            if notes.is_empty() {
                return (notes, false, st);
            }
            break;
        }
        let n = note_opt.unwrap();
        if let Some(id) = n.get("id").and_then(Value::as_str) {
            seen.insert(id.to_owned());
        }
        uri = n.get("inReplyTo").and_then(Value::as_str).map(str::to_owned);
        notes.insert(0, n);
    }
    (notes, true, 200)
}

/// `getChain(slug, objectUri, { limit, keep })` met per-verzoek cirkelfilter.
pub async fn get_chain_filtered(
    state: &AppState,
    base: &str,
    slug: &str,
    object_uri: &str,
    limit: usize,
    external_threads_open: bool,
) -> (Vec<Value>, bool, u16, usize) {
    let mut notes = Vec::new();
    let mut seen = HashSet::new();
    let mut hidden = 0usize;
    let mut uri = Some(object_uri.to_owned());
    while let Some(u) = uri.take()
        && !seen.contains(&u)
        && notes.len() < limit
    {
        seen.insert(u.clone());
        let (note_opt, found, st) = get_object(state, base, slug, &u).await;
        if !found || note_opt.is_none() {
            if notes.is_empty() {
                return (notes, false, st, hidden);
            }
            break;
        }
        let n = note_opt.unwrap();
        if !external_threads_open {
            let sl = slug.to_owned();
            let n_c = n.clone();
            let in_circle = state
                .db
                .run(move |conn| Ok(!filter_thread_to_circle(conn, &sl, vec![n_c]).0.is_empty()))
                .await
                .unwrap_or(false);
            if !in_circle {
                hidden = 1;
                break;
            }
        }
        if let Some(id) = n.get("id").and_then(Value::as_str) {
            seen.insert(id.to_owned());
        }
        uri = n.get("inReplyTo").and_then(Value::as_str).map(str::to_owned);
        notes.insert(0, n);
    }
    (notes, true, 200, hidden)
}

// ── Wachten op feed-verandering (`waitForFeedChange`) ──────────────────────

const FEED_WAIT_MAX: usize = 4;

struct FeedWaitGuard<'a> {
    state: &'a AppState,
    slug: String,
}

impl Drop for FeedWaitGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.state.publish.feed_waiters.lock() {
            let n = map.get(&self.slug).copied().unwrap_or(1).saturating_sub(1);
            if n > 0 {
                map.insert(self.slug.clone(), n);
            } else {
                map.remove(&self.slug);
            }
        }
    }
}

/// `waitForFeedChange(slug, { since, waitMs })`.
pub async fn wait_for_feed_change(state: &AppState, slug: &str, since: &str, wait_ms: u64) -> (String, bool) {
    let sl = slug.to_owned();
    let mut cursor = state
        .db
        .run(move |conn| Ok(feed_cursor(conn, &sl)))
        .await
        .unwrap_or_else(|_| "0".to_owned());
    if since.is_empty() || since != cursor || wait_ms == 0 {
        return (cursor.clone(), !since.is_empty() && since != cursor);
    }
    {
        let mut map = state.publish.feed_waiters.lock().unwrap();
        let busy = map.get(slug).copied().unwrap_or(0);
        if busy >= FEED_WAIT_MAX {
            return (cursor, false);
        }
        map.insert(slug.to_owned(), busy + 1);
    }
    let _guard = FeedWaitGuard { state, slug: slug.to_owned() };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let step = (deadline - now).min(std::time::Duration::from_millis(1000));
        tokio::time::sleep(step).await;
        let sl = slug.to_owned();
        cursor = state
            .db
            .run(move |conn| Ok(feed_cursor(conn, &sl)))
            .await
            .unwrap_or_else(|_| "0".to_owned());
        if cursor != since {
            return (cursor, true);
        }
    }
    (cursor, false)
}

// ── Directe berichten (guardianship/delivery.js) ───────────────────────────

fn str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// `c2sVisibility(object)` uit `guardianship/delivery.js`.
pub fn c2s_visibility(object: &Value) -> &'static str {
    let to = str_list(object.get("to"));
    let cc = str_list(object.get("cc"));
    let is_public = |x: &str| x == PUBLIC || x == "as:Public" || x == "Public";
    let is_followers = |x: &str| x.trim_end_matches('/').ends_with("/followers");
    if to.iter().any(|x| is_public(x)) {
        return "public";
    }
    if cc.iter().any(|x| is_public(x)) {
        return "quiet";
    }
    if to.iter().any(|x| is_followers(x)) || cc.iter().any(|x| is_followers(x)) {
        return "friends";
    }
    if to.is_empty() && cc.is_empty() {
        return "public";
    }
    "direct"
}

pub fn direct_note_has_content(text: &str, html: &str, attachments: &[ReplyAttachment]) -> bool {
    !text.trim().is_empty() || !html.trim().is_empty() || !attachments.is_empty()
}

fn profile_url(u: Option<&Value>, fallback: &str) -> String {
    let slice: Vec<&Value> = match u {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) => vec![v],
        None => Vec::new(),
    };
    for x in slice {
        let h = x.as_str().or_else(|| x.get("href").and_then(Value::as_str));
        if let Some(s) = h
            && is_http(s)
        {
            return s.to_owned();
        }
    }
    fallback.to_owned()
}

#[derive(Clone)]
struct ResolvedDirect {
    uri: String,
    inbox: String,
    local: bool,
    handle: String,
    handles: Vec<String>,
    url: String,
}

fn link_inline_recipients(html: &str, people: &[ResolvedDirect]) -> (String, HashSet<String>) {
    let mut out = html.to_owned();
    let mut mentioned = HashSet::new();
    for p in people {
        let mut tried = HashSet::new();
        for h_raw in &p.handles {
            let h = h_raw.strip_prefix('@').unwrap_or(h_raw);
            if h.is_empty() || !tried.insert(h.to_owned()) {
                continue;
            }
            let pat = format!(
                r"(?i)(^|[\s>(\[\{{])@{}(?![\p{{L}}\p{{M}}\p{{N}}_-]|\.[\p{{L}}\p{{N}}])",
                regex::escape(h)
            );
            let Ok(re) = Regex::new(&pat) else { continue };
            let anchor = mention_anchor(&p.uri, &p.url, &p.handle);
            let anchor_trimmed = anchor.trim_end();
            let replaced = re
                .replace_all(&out, |caps: &regex::Captures<'_>| format!("{}{}", &caps[1], anchor_trimmed))
                .into_owned();
            if replaced != out {
                out = replaced;
                mentioned.insert(p.uri.clone());
                break;
            }
        }
    }
    (out, mentioned)
}

#[derive(Clone, Copy)]
pub struct HelpMark<'a> {
    pub kind: &'a str,
    pub note_uri: &'a str,
}

#[allow(clippy::too_many_arguments)]
pub async fn deliver_direct_note(
    state: &AppState,
    base: &str,
    slug: &str,
    recipients: &[String],
    text: &str,
    html: Option<&str>,
    language: Option<&str>,
    in_reply_to: Option<&str>,
    attachments: &[ReplyAttachment],
    help_request: bool,
    wave: bool,
    away_until: Option<i64>,
    gate_request: Option<&str>,
    help_mark: Option<HelpMark<'_>>,
) -> Option<(String, String, usize)> {
    let irt = match (in_reply_to, help_mark) {
        (None, Some(hm)) if !hm.note_uri.is_empty() => Some(hm.note_uri.to_owned()),
        (Some(s), _) => Some(s.to_owned()),
        _ => None,
    };
    if base.is_empty() || slug.is_empty() {
        return None;
    }
    let mut list: Vec<String> = Vec::new();
    for u in recipients {
        if is_http(u) && !list.contains(u) {
            list.push(u.clone());
            if list.len() >= 8 {
                break;
            }
        }
    }
    if list.is_empty() || !direct_note_has_content(text, html.unwrap_or(""), attachments) {
        return None;
    }

    let pap = state.cfg.pap;
    let me = actor_id(base, slug);
    let mut resolved = Vec::new();
    for uri in &list {
        let u_s = uri.clone();
        let b_s = base.to_owned();
        let susp = state
            .db
            .run(move |conn| Ok(pap_actor_suspended(conn, pap, Some(&b_s), &u_s).unwrap_or(false)))
            .await
            .unwrap_or(false);
        if susp {
            continue;
        }
        let u_s = uri.clone();
        let b_s = base.to_owned();
        let local_slug: Option<String> = state
            .db
            .run(move |conn| Ok(local_slug_of(conn, &b_s, &u_s)))
            .await
            .ok()
            .flatten();
        let (actor_doc, is_local) = if let Some(ref ls) = local_slug {
            let ls_s = ls.clone();
            let b_s = base.to_owned();
            let cfg_c = state.cfg.clone();
            let themes_c = state.themes.clone();
            let doc = state
                .db
                .run(move |conn| {
                    let Some(site) = conn
                        .query_row("SELECT * FROM sites WHERE slug = ?", [&ls_s], JsRow::from_row)
                        .optional()?
                    else {
                        return Ok(None);
                    };
                    let env = ActorEnv { base: &b_s, pap: cfg_c.pap, themes: &themes_c };
                    Ok(Some(build_actor(conn, &env, &site)?))
                })
                .await
                .ok()
                .flatten();
            (doc, true)
        } else {
            (fetch_actor(state, base, uri, &[slug.to_owned()], "direct_recipient").await, false)
        };
        let Some(a) = actor_doc else { continue };
        let inbox = a
            .get("endpoints")
            .and_then(|e| e.get("sharedInbox"))
            .and_then(Value::as_str)
            .or_else(|| a.get("inbox").and_then(Value::as_str))
            .map(str::to_owned);
        let Some(inbox) = inbox.filter(|s| !s.is_empty()) else { continue };
        if help_request && carries_guardians(&a) {
            continue;
        }
        let host = url::Url::parse(uri).ok().map(|u| url_host(&u)).unwrap_or_default();
        let eigen = a
            .get("preferredUsername")
            .and_then(Value::as_str)
            .filter(|_| !host.is_empty())
            .map(|u| format!("@{u}@{host}"));
        let derived = derive_handle(uri);
        let mut handles = Vec::new();
        if let Some(ref e) = eigen {
            handles.push(e.clone());
        }
        handles.push(derived.clone());
        let handle = eigen.unwrap_or(derived);
        resolved.push(ResolvedDirect {
            uri: uri.clone(),
            inbox,
            local: is_local,
            handle,
            handles,
            url: profile_url(a.get("url"), uri),
        });
    }
    if resolved.is_empty() {
        return None;
    }

    let rich_clean = html.map(sanitize).unwrap_or_default();
    let rich = if !to_plain_text(&rich_clean).trim().is_empty() { rich_clean } else { String::new() };
    let body_html = esc(text.trim()).replace("\r\n", "\n").replace('\n', "<br>");
    let base_input = if !rich.is_empty() { &rich } else { &body_html };
    let (tekst, mentioned) = link_inline_recipients(base_input, &resolved);
    let mention: String = resolved
        .iter()
        .filter(|r| !mentioned.contains(&r.uri))
        .map(|r| mention_anchor(&r.uri, &r.url, &r.handle))
        .collect();
    let processed = link_urls(&link_hashtags(base, &tekst));
    let content = if !rich.is_empty() {
        if mention.is_empty() {
            processed
        } else {
            format!("<p>{mention}</p>{processed}")
        }
    } else {
        format!("<p>{mention}{processed}</p>")
    };

    static LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z0-9-]+)?$").unwrap());
    static MEDIA_URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/[\w./-]+$").unwrap());
    static MEDIA_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(image|audio|video)/").unwrap());
    let lang = language.filter(|l| LANG_RE.is_match(l)).map(str::to_owned);
    let valid_media: Vec<ReplyAttachment> = attachments
        .iter()
        .filter(|a| MEDIA_URL_RE.is_match(&a.url) && MEDIA_TYPE_RE.is_match(&a.media_type))
        .take(4)
        .map(|a| ReplyAttachment {
            url: a.url.clone(),
            media_type: a.media_type.clone(),
            name: a.name.chars().take(120).collect(),
        })
        .collect();
    let media_json: Option<String> = (!valid_media.is_empty()).then(|| {
        let arr: Vec<Value> = valid_media
            .iter()
            .map(|a| json!({ "url": a.url, "mediaType": a.media_type, "name": a.name }))
            .collect();
        js::stringify(&Value::Array(arr))
    });

    let id = crate::random::uuid_v4();
    let recip_uris: Vec<String> = resolved.iter().map(|r| r.uri.clone()).collect();
    let conv = conversation_key(&recip_uris);
    let to_actor = resolved[0].uri.clone();
    let to_handle = resolved[0].handle.clone();
    let remote_reached: Vec<String> = {
        let mut s = Vec::new();
        let mut seen = HashSet::new();
        for r in &resolved {
            if !r.local && seen.insert(r.inbox.clone()) {
                s.push(r.inbox.clone());
            }
        }
        s
    };

    let slug_s = slug.to_owned();
    let id_s = id.clone();
    let base_s = base.to_owned();
    let irt_s = irt.clone();
    let c_s = content.clone();
    let to_actors_json = js::stringify(&json!(recip_uris));
    let reached_json = js::stringify(&json!(remote_reached));
    let hm_kind = help_mark.map(|h| h.kind.to_owned());
    let hm_uri = help_mark.map(|h| h.note_uri.to_owned());
    let greq = gate_request.map(str::to_owned);

    let Ok((mut note, pem)) = state
        .db
        .run(move |conn| {
            let mut ctx = irt_s.as_deref().and_then(|u| {
                let from_m: Option<String> = conn
                    .query_row(
                        "SELECT context FROM ap_mentions WHERE slug = ? AND object_uri = ? AND context IS NOT NULL",
                        params![slug_s, u],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten();
                if from_m.is_some() {
                    return from_m;
                }
                let pid = post_id_from_note_url(u, &base_s)?;
                conn.query_row(
                    "SELECT context FROM ap_outbox WHERE site_slug = ? AND id = ? AND context IS NOT NULL",
                    params![slug_s, pid],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten()
            });
            if ctx.is_none() {
                ctx = Some(format!("{base_s}/ap/contexts/{}", crate::random::uuid_v4()));
            }
            conn.execute(
                "INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, to_actor, to_handle, content, language, attachments, visibility, to_actors, help_request, wave, away_until, conv, context, reached, created_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?,'direct',?,?,?,?,?,?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                params![
                    id_s,
                    slug_s,
                    "",
                    Option::<String>::None,
                    irt_s,
                    to_actor,
                    to_handle,
                    c_s,
                    lang,
                    media_json,
                    to_actors_json,
                    if help_request { 1 } else { 0 },
                    if wave { 1 } else { 0 },
                    away_until,
                    conv,
                    ctx,
                    reached_json
                ],
            )?;
            let row = sent_row(conn, &id_s)?.ok_or_else(|| rusqlite::Error::QueryReturnedNoRows)?;
            let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug_s], JsRow::from_row)?;
            let env = NoteEnv::new(&base_s, pap);
            let n = build_reply_note(conn, &env, &site, &row)?;
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            Ok((n, pem))
        })
        .await
    else {
        return None;
    };

    if let (Some(k), Some(nu)) = (hm_kind, hm_uri) {
        let key = if k == "handled" { "shaer:helpHandled" } else { "shaer:helpPickup" };
        note[key] = json!(nu);
    }
    if let Some(feat) = greq {
        note["shaer:gateRequest"] = json!(feat);
    }
    let create = json!({
        "@context": *CONTEXT,
        "id": format!("{}#create", note["id"].as_str().unwrap_or("")),
        "type": "Create",
        "actor": me,
        "published": note["published"],
        "to": note["to"],
        "cc": note["cc"],
        "object": note,
    });

    let mut delivered = 0usize;
    for r in resolved.iter().filter(|r| r.local) {
        if deliver_to_actor(state, base, slug, &r.uri, create.clone()).await {
            delivered += 1;
        }
    }
    let key_id = format!("{me}#main-key");
    for inb in remote_reached {
        if deliver_now_or_queue(state, slug, &inb, &create, &key_id, &pem).await == DeliveryOutcome::Sent {
            delivered += 1;
        }
    }
    Some((id, content, delivered))
}

/// `deliverOutboxUpdate(site, outboxId, newText, opts)`.
#[allow(clippy::too_many_arguments)]
pub async fn deliver_outbox_update(
    state: &AppState,
    base: &str,
    slug: &str,
    outbox_id: &str,
    new_text: &str,
    html: Option<&str>,
    language: Option<&str>,
    mentions: Option<&[MentionPerson]>,
    attachments: Option<&[ReplyAttachment]>,
    emoji_story: Option<Option<&Value>>,
) -> bool {
    let oid_s = outbox_id.to_owned();
    let row_opt = state.db.run(move |conn| sent_row(conn, &oid_s)).await.ok().flatten();
    let Some(row) = row_opt else { return false };
    if row.str("site_slug").as_deref() != Some(slug) || base.is_empty() {
        return false;
    }
    let text = new_text.trim();
    let rich_clean = html.map(sanitize).unwrap_or_default();
    let rich = if !to_plain_text(&rich_clean).trim().is_empty() { rich_clean } else { String::new() };
    if text.is_empty() && rich.is_empty() {
        return false;
    }
    let me = actor_id(base, slug);
    let direct = row.str("visibility").as_deref() == Some("direct");

    let given: Option<Vec<MentionPerson>> = if direct {
        None
    } else {
        mentions.map(|ms| {
            ms.iter()
                .filter(|m| is_http(&m.uri) && m.uri != me)
                .take(8)
                .map(|m| MentionPerson {
                    uri: m.uri.clone(),
                    url: if is_http(&m.url) { m.url.clone() } else { m.uri.clone() },
                    handle: if m.handle.is_empty() {
                        derive_handle(&m.uri).chars().take(120).collect()
                    } else {
                        m.handle.chars().take(120).collect()
                    },
                })
                .collect()
        })
    };

    static STRIP_LINK_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<a\b[^>]*>\s*(@[^<\s@]+@[^<\s@]+|#[^<\s]+)\s*</a>").unwrap());
    let raw_src = if !rich.is_empty() {
        rich.clone()
    } else {
        esc(text).replace("\r\n", "\n").replace('\n', "<br>")
    };
    let source = STRIP_LINK_RE.replace_all(&raw_src, "$1").into_owned();

    let (mres_html, mention) = if direct {
        let old_anchors: HashMap<String, MentionPerson> = anchor_people(&row.str("content").unwrap_or_default())
            .into_iter()
            .map(|p| (p.uri.clone(), p))
            .collect();
        let mut recip_uris = Vec::new();
        if let Some(ta) = row.str("to_actor").filter(|s| !s.is_empty()) {
            recip_uris.push(ta);
        }
        if let Some(tas) = row.str("to_actors").and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok()) {
            for u in tas {
                if !u.is_empty() && !recip_uris.contains(&u) {
                    recip_uris.push(u);
                }
            }
        }
        let people: Vec<ResolvedDirect> = recip_uris
            .into_iter()
            .map(|uri| {
                let p = old_anchors.get(&uri).cloned().unwrap_or_else(|| {
                    let h = if Some(uri.as_str()) == row.str("to_actor").as_deref() {
                        row.str("to_handle").unwrap_or_else(|| derive_handle(&uri))
                    } else {
                        derive_handle(&uri)
                    };
                    MentionPerson { uri: uri.clone(), url: uri.clone(), handle: h }
                });
                let derived = derive_handle(&p.uri);
                ResolvedDirect {
                    uri: p.uri,
                    inbox: String::new(),
                    local: false,
                    handle: p.handle.clone(),
                    handles: vec![p.handle, derived],
                    url: p.url,
                }
            })
            .collect();
        let (h, mentioned) = link_inline_recipients(&source, &people);
        let prefix: String = people
            .iter()
            .filter(|p| !mentioned.contains(&p.uri))
            .map(|p| mention_anchor(&p.uri, &p.url, &p.handle))
            .collect();
        (h, prefix)
    } else {
        let (h, _) = resolve_mentions_in_text(state, base, &source).await;
        let prefix = if let Some(ref ks) = given {
            let inline: HashSet<String> = anchor_people(&h).into_iter().map(|p| p.uri).collect();
            ks.iter()
                .filter(|k| !inline.contains(&k.uri))
                .map(|k| mention_anchor(&k.uri, &k.url, &k.handle))
                .collect()
        } else {
            let old_leading = leading_mentions(&row.str("content").unwrap_or_default());
            if !old_leading.is_empty() {
                old_leading
                    .iter()
                    .map(|k| mention_anchor(&k.uri, &k.url, &k.handle))
                    .collect()
            } else if let Some(ta) = row.str("to_actor").filter(|s| !s.is_empty()) {
                let doc = fetch_actor(state, base, &ta, &[slug.to_owned()], "edit_mention").await;
                let ai = actor_info(doc.as_ref(), &ta);
                let h_s = row.str("to_handle").unwrap_or_else(|| derive_handle(&ta));
                mention_anchor(&ta, ai.url.as_deref().unwrap_or(""), &h_s)
            } else {
                String::new()
            }
        };
        (h, prefix)
    };

    let processed = link_urls(&link_hashtags(base, &mres_html));
    static BLOCK_START_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^<(blockquote|ul|ol|pre|h[1-6]|div|hr)\b").unwrap());
    let content = if rich.is_empty() {
        format!("<p>{mention}{processed}</p>")
    } else if let Some(rest) = processed.strip_prefix("<p>") {
        format!("<p>{mention}{rest}")
    } else if BLOCK_START_RE.is_match(&processed) {
        if mention.is_empty() {
            processed
        } else {
            format!("<p>{mention}</p>{processed}")
        }
    } else {
        format!("<p>{mention}{processed}</p>")
    };

    static LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z0-9-]+)?$").unwrap());
    static MEDIA_URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/[\w./-]+$").unwrap());
    static MEDIA_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(image|audio|video)/").unwrap());
    let new_lang = language.filter(|l| LANG_RE.is_match(l)).map(str::to_owned);
    let media_update: Option<Option<String>> = attachments.map(|atts| {
        let filtered: Vec<Value> = atts
            .iter()
            .filter(|a| MEDIA_URL_RE.is_match(&a.url) && MEDIA_TYPE_RE.is_match(&a.media_type))
            .take(4)
            .map(|a| json!({ "url": a.url, "mediaType": a.media_type, "name": a.name.chars().take(120).collect::<String>() }))
            .collect();
        (!filtered.is_empty()).then(|| js::stringify(&Value::Array(filtered)))
    });
    let story_update: Option<Option<Value>> = emoji_story.map(|opt| opt.and_then(normalize_emoji_story));

    let oid_s = outbox_id.to_owned();
    let slug_s = slug.to_owned();
    let content_s = content.clone();
    let old_to_actor = row.str("to_actor");
    let given_to: Option<(Option<String>, Option<String>)> = given.map(|ks| {
        let chosen = ks
            .iter()
            .find(|k| Some(k.uri.as_str()) == old_to_actor.as_deref())
            .or_else(|| ks.first());
        (chosen.map(|k| k.uri.clone()), chosen.map(|k| k.handle.clone()))
    });
    let pap = state.cfg.pap;
    let base_s = base.to_owned();

    let Ok(Some((saved_row, mut note, pem))) = state
        .db
        .run(move |conn| {
            let saved = conn
                .query_row(
                    "UPDATE ap_outbox SET content = ?, language = COALESCE(?, language) WHERE id = ? AND site_slug = ? RETURNING *",
                    params![content_s, new_lang, oid_s, slug_s],
                    JsRow::from_row,
                )
                .optional()?;
            let Some(mut srow) = saved else { return Ok(None) };
            if let Some((ta, th)) = given_to {
                if let Some(updated) = conn
                    .query_row(
                        "UPDATE ap_outbox SET to_actor = ?, to_handle = ? WHERE id = ? RETURNING *",
                        params![ta, th, oid_s],
                        JsRow::from_row,
                    )
                    .optional()?
                {
                    srow = updated;
                }
            }
            if let Some(mu) = media_update
                && let Some(updated) = conn
                    .query_row("UPDATE ap_outbox SET attachments = ? WHERE id = ? RETURNING *", params![mu, oid_s], JsRow::from_row)
                    .optional()?
            {
                srow = updated;
            }
            if let Some(su) = story_update {
                let final_story = match su {
                    Some(mut st_val) => {
                        if let Some(m) = st_val.as_object_mut()
                            && let Some(r_url) = m.get("render").and_then(Value::as_str).map(str::to_owned)
                        {
                            let media: Vec<Value> = srow
                                .str("attachments")
                                .and_then(|s| serde_json::from_str(&s).ok())
                                .unwrap_or_default();
                            if !media.iter().any(|a| a.get("url").and_then(Value::as_str) == Some(r_url.as_str())) {
                                m.shift_remove("render");
                            }
                        }
                        Some(js::stringify(&st_val))
                    }
                    None => None,
                };
                if let Some(updated) = conn
                    .query_row(
                        "UPDATE ap_outbox SET emoji_story_json = ? WHERE id = ? RETURNING *",
                        params![final_story, oid_s],
                        JsRow::from_row,
                    )
                    .optional()?
                {
                    srow = updated;
                }
            }
            let site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug_s], JsRow::from_row)?;
            let env = NoteEnv::new(&base_s, pap);
            let n = build_reply_note(conn, &env, &site, &srow)?;
            let (_, pem) = get_or_create_keys(conn, &slug_s)?;
            Ok(Some((srow, n, pem)))
        })
        .await
    else {
        return false;
    };

    if let Some(irt) = saved_row.str("in_reply_to").filter(|s| !s.is_empty()) {
        state.publish.thread_cache.lock().unwrap().remove(&format!("{slug}|{irt}"));
    }
    if direct && note.get("to").and_then(Value::as_array).is_none_or(Vec::is_empty)
        && let Some(ta) = row.str("to_actor")
    {
        note["to"] = json!([ta]);
    }
    let updated_iso = js::iso(jiff::Timestamp::now()).unwrap_or_default();
    note["updated"] = json!(updated_iso);
    let update = json!({
        "@context": *CONTEXT,
        "id": format!("{}#update-{}-{}", note["id"].as_str().unwrap_or(""), jiff::Timestamp::now().as_millisecond(), new_rid()),
        "type": "Update",
        "actor": me,
        "published": note["published"],
        "updated": updated_iso,
        "to": note["to"],
        "cc": note["cc"],
        "object": note,
    });

    if !direct {
        let mut had: HashSet<String> = HashSet::new();
        if let Some(ta) = row.str("to_actor") {
            had.insert(ta);
        }
        had.insert(me.clone());
        for p in anchor_people(&row.str("content").unwrap_or_default()) {
            had.insert(p.uri);
        }
        let mut fresh = HashSet::new();
        for p in anchor_people(&content) {
            if had.contains(&p.uri) {
                continue;
            }
            if let Some(a) = fetch_actor(state, base, &p.uri, &[slug.to_owned()], "edit_new_mention").await
                && let Some(inb) = a
                    .get("endpoints")
                    .and_then(|e| e.get("sharedInbox"))
                    .and_then(Value::as_str)
                    .or_else(|| a.get("inbox").and_then(Value::as_str))
            {
                fresh.insert(inb.to_owned());
            }
        }
        for o in own_inboxes(base, slug) {
            fresh.remove(&o);
        }
        let mut create = update.clone();
        create["id"] = json!(format!("{}#create", note["id"].as_str().unwrap_or("")));
        create["type"] = json!("Create");
        if let Some(m) = create.as_object_mut() {
            m.shift_remove("updated");
        }
        let key_id = format!("{me}#main-key");
        for inb in &fresh {
            let _ = deliver_now_or_queue(state, slug, inb, &create, &key_id, &pem).await;
        }
        let old_row = row;
        let _ = deliver_to_reached(state, base, slug, &old_row, &update, &[]).await;
        if !fresh.is_empty() {
            let oid_s = outbox_id.to_owned();
            let add: Vec<String> = fresh.into_iter().collect();
            let _ = state
                .db
                .run(move |conn| {
                    let cur: Vec<String> = conn
                        .query_row("SELECT reached FROM ap_outbox WHERE id = ?", [&oid_s], |r| r.get::<_, Option<String>>(0))
                        .optional()
                        .ok()
                        .flatten()
                        .flatten()
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or_default();
                    let mut merged = cur;
                    for u in add {
                        if !merged.contains(&u) {
                            merged.push(u);
                        }
                    }
                    let _ = conn.execute("UPDATE ap_outbox SET reached = ? WHERE id = ?", params![js::stringify(&json!(merged)), oid_s]);
                    Ok(())
                })
                .await;
        }
    } else {
        let _ = deliver_to_reached(state, base, slug, &saved_row, &update, &[]).await;
    }
    true
}

/// `reportPost(site, uri, content)` uit `ActivityPubService.js`.
pub async fn report_post(
    state: &AppState,
    base: &str,
    slug: &str,
    site_id: &str,
    site_title: Option<&str>,
    uri: &str,
    content: Option<&str>,
) -> (u16, &'static str) {
    if ascii_origin(uri).is_none() {
        return (400, "invalid_report");
    }
    let reporter = actor_id(base, slug);
    let reason: String = content.unwrap_or("").chars().take(16000).collect();
    let pap = state.cfg.pap;
    let is_own = ascii_origin(uri) == ascii_origin(base);

    let sl = slug.to_owned();
    let sid = site_id.to_owned();
    let u_s = uri.to_owned();
    let b_s = base.to_owned();
    let rep_s = reporter.clone();
    let stitle = site_title.unwrap_or("").to_owned();
    let reason_s = reason.clone();

    enum Action {
        Done(u16, &'static str),
        Federate { actor: String, note_uri: Option<String>, text: String },
        FetchRemote,
    }
    let act = state
        .db
        .run(move |conn| {
            let rec: Option<(String, String)> = conn
                .query_row(
                    "SELECT actor_uri, content FROM ap_mentions WHERE slug = ? AND object_uri = ? AND visibility = 'direct'
                     UNION ALL
                     SELECT i.actor_uri, i.content FROM ap_interactions i JOIN posts p ON p.id = i.post_id
                      WHERE p.site_id = ? AND i.object_uri = ? AND i.kind = 'reply' AND i.visibility = 'direct' LIMIT 1",
                    params![sl, u_s, sid, u_s],
                    |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())),
                )
                .optional()?;
            if let Some((actor_uri, dm_content)) = rec
                && actor_uri != rep_s
            {
                let target_slug = local_slug_of(conn, &b_s, &actor_uri);
                let clean = esc(&plain_moderation_reason(&reason_s));
                if let Some(tsl) = target_slug {
                    let quoted: String = to_plain_text(&dm_content).chars().take(2000).collect();
                    let head: String = plain_moderation_reason(&reason_s).chars().take(900).collect();
                    let full = format!("{} [Private message: “{}”]", esc(&head), quoted);
                    let _ = conn.execute(
                        "INSERT INTO ap_reports (slug, actor_uri, actor_name, actor_handle, actor_icon, content, objects, created_at)
                         VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)",
                        params![tsl, rep_s, stitle, sl, Option::<String>::None, full, js::stringify(&json!([actor_uri, u_s]))],
                    );
                    return Ok(Action::Done(202, ""));
                }
                return Ok(Action::Federate { actor: actor_uri, note_uri: Some(u_s), text: clean });
            }

            if is_own {
                let Some(id) = post_id_from_note_url(&u_s, &b_s) else {
                    return Ok(Action::Done(404, "report_post_not_found"));
                };
                let Some(post) = conn
                    .query_row("SELECT * FROM posts WHERE id = ? AND status = 'published'", [&id], JsRow::from_row)
                    .optional()?
                else {
                    return Ok(Action::Done(404, "report_post_not_found"));
                };
                if post.str("site_id").as_deref() == Some(sid.as_str()) {
                    return Ok(Action::Done(403, "cannot_report_own_post"));
                }
                let post_sid = post.str("site_id").unwrap_or_default();
                let Some(author) = conn
                    .query_row("SELECT * FROM sites WHERE id = ?", [&post_sid], JsRow::from_row)
                    .optional()?
                else {
                    return Ok(Action::Done(404, "report_post_not_found"));
                };
                let auth_slug = author.str("slug").unwrap_or_default();
                if pap_site_suspended(conn, pap, &auth_slug).unwrap_or(false)
                    || note_audience(&post) == "direct"
                    || !may_read_note(conn, Some(&author), &post, Some(&rep_s))
                {
                    return Ok(Action::Done(404, "report_post_not_found"));
                }
                let objs = js::stringify(&json!([actor_id(&b_s, &auth_slug), note_id(&b_s, &id)]));
                let _ = conn.execute(
                    "INSERT INTO ap_reports (slug, actor_uri, actor_name, actor_handle, actor_icon, content, objects, created_at)
                     VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)",
                    params![auth_slug, rep_s, stitle, sl, Option::<String>::None, reason_s, objs],
                );
                return Ok(Action::Done(202, ""));
            }
            Ok(Action::FetchRemote)
        })
        .await;

    match act {
        Ok(Action::Done(st, err)) => (st, err),
        Ok(Action::Federate { actor, note_uri, text }) => {
            match send_report(state, base, slug, note_uri.as_deref(), Some(&actor), &text).await {
                Ok(_) => (202, ""),
                Err(e) => {
                    if e == "account_suspended" {
                        (403, "account_suspended")
                    } else {
                        (502, "unreachable")
                    }
                }
            }
        }
        Ok(Action::FetchRemote) => {
            let (_, note_opt) = signed_get_json(state, base, slug, uri).await;
            let Some(note) = note_opt else { return (404, "report_post_not_found") };
            let Some(note_uri) = note.get("id").and_then(Value::as_str).and_then(safe_url_str) else {
                return (404, "report_post_not_found");
            };
            let Some(author) = actor_uri_of(note.get("attributedTo")).and_then(|u| safe_url_str(&u)) else {
                return (404, "report_post_not_found");
            };
            if ascii_origin(&note_uri).is_none()
                || ascii_origin(&note_uri) == ascii_origin(base)
                || ascii_origin(&author).is_none()
                || note_visibility(&note) == "direct"
            {
                return (404, "report_post_not_found");
            }
            if ascii_origin(&author) == ascii_origin(base) {
                return if author == reporter {
                    (403, "cannot_report_own_post")
                } else {
                    (404, "report_post_not_found")
                };
            }
            let text = esc(&plain_moderation_reason(&reason));
            match send_report(state, base, slug, Some(&note_uri), Some(&author), &text).await {
                Ok(_) => (202, ""),
                Err(e) => {
                    if e == "account_suspended" {
                        (403, "account_suspended")
                    } else {
                        (502, "unreachable")
                    }
                }
            }
        }
        Err(_) => (500, "ingest_error"),
    }
}

/// `listOwnerFollowRequests(slug)`.
pub fn list_owner_follow_requests(conn: &Connection, pap: bool, base: &str, slug: &str) -> Vec<JsRow> {
    if !list_guardians(conn, slug).unwrap_or_default().is_empty() {
        return Vec::new();
    }
    let Ok(mut st) = conn.prepare("SELECT * FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending' ORDER BY created_at DESC") else {
        return Vec::new();
    };
    st.query_map([slug], JsRow::from_row)
        .map(|rs| {
            rs.filter_map(Result::ok)
                .filter(|r| {
                    r.str("quorum").as_deref() == Some("owner")
                        && !pap_actor_suspended(conn, pap, Some(base), &r.str("follower_uri").unwrap_or_default()).unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `decideOwnerFollowRequest(site, id, decision)`.
pub async fn decide_owner_follow_request(
    state: &AppState,
    base: &str,
    slug: &str,
    id: &str,
    decision: &str,
) -> (u16, Option<&'static str>) {
    if id.is_empty() || (decision != "approve" && decision != "reject") {
        return (400, Some("invalid_follow_decision"));
    }
    let sl = slug.to_owned();
    let id_s = id.to_owned();
    let dec_s = decision.to_owned();
    let b_s = base.to_owned();
    let pap = state.cfg.pap;
    enum Claim {
        Err(u16, &'static str),
        Ok(&'static str, JsRow),
    }
    let claimed = state
        .db
        .run(move |conn| {
            if !list_guardians(conn, &sl).unwrap_or_default().is_empty() {
                return Ok(Claim::Err(403, "guardian_approval_required"));
            }
            let Some(req) = follows_get_pending(conn, &id_s) else {
                return Ok(Claim::Err(404, "follow_request_not_found"));
            };
            if req.str("ward_slug").as_deref() != Some(sl.as_str())
                || req.str("quorum").as_deref() != Some("owner")
                || req.str("status").as_deref() != Some("pending")
                || pap_actor_suspended(conn, pap, Some(&b_s), &req.str("follower_uri").unwrap_or_default()).unwrap_or(false)
            {
                return Ok(Claim::Err(404, "follow_request_not_found"));
            }
            let owner = actor_id(&b_s, &sl);
            let (outcome, _) = follows_decide(conn, &id_s, &owner, &dec_s, &[owner.clone()]);
            Ok(Claim::Ok(outcome, req))
        })
        .await;

    match claimed {
        Ok(Claim::Err(st, err)) => (st, Some(err)),
        Ok(Claim::Ok(outcome, req_row)) => {
            if outcome == "approved" {
                accept_gated_follow(state, base, &req_row).await;
            } else if outcome == "rejected" {
                reject_gated_follow(state, base, &req_row).await;
            }
            let id_s = id.to_owned();
            let _ = state.db.run(move |conn| { follows_remove(conn, &id_s); Ok(()) }).await;
            (202, None)
        }
        Err(_) => (500, Some("follow_decision_failed")),
    }
}

