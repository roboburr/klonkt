//! Verenigde inbox / Berichten (`ActivityPubService.js`: `getMessages`,
//! `groupConversations`, `threadKey`, `markNotificationsSeen`,
//! `notificationsSeenAt`, `markMessageThreadRead`, `getSentRow`,
//! `getInteractionById`) en `dashboardTimeline` (`ap-timeline.js`).

use std::collections::{HashMap, HashSet};

use regex::Regex;
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde_json::{Map, Value, json};

use crate::ap::actor::derive_handle;
use crate::ap::actor_id;
use crate::interactions::strip_leading_mentions;
use crate::js;
use crate::poll_view::own_poll_view;
use klonkt_storage::row::row_object;
use crate::sites;

const CONV_TYPES: [&str; 3] = ["reply", "mention", "sent"];
const MAX_SAFE_INT: i64 = 9_007_199_254_740_991;

fn msg_ts_val(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::String(s)) if !s.is_empty() => js::db_date_parse(s).map_or(0, |t| t.as_millisecond()),
        _ => 0,
    }
}

fn msg_ts_map(m: &Map<String, Value>) -> i64 {
    msg_ts_val(m.get("created_at"))
}

fn message_sequence(m: &Map<String, Value>) -> i64 {
    if m.get("type").and_then(Value::as_str) == Some("sent") {
        return MAX_SAFE_INT;
    }
    m.get("interactionId")
        .and_then(Value::as_i64)
        .filter(|&n| n != 0)
        .or_else(|| m.get("mentionId").and_then(Value::as_i64))
        .unwrap_or(0)
}

pub fn normalize_account_handle(input: &str) -> Option<String> {
    use std::sync::LazyLock;
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^@?([a-z0-9_.-]+)@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})$").unwrap());
    let caps = RE.captures(input.trim())?;
    Some(format!("@{}@{}", &caps[1], caps[2].to_ascii_lowercase()))
}

pub fn mark_notifications_seen(conn: &Connection, slug: &str) {
    let key = format!("fedi_notif_seen:{slug}");
    let now = js::now_iso();
    let _ = conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?, ?, CURRENT_TIMESTAMP)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        params![key, now],
    );
}

pub fn notifications_seen_at(conn: &Connection, slug: &str) -> i64 {
    let key = format!("fedi_notif_seen:{slug}");
    conn.query_row("SELECT value FROM app_settings WHERE key = ?", [key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|s| js::date_parse(&s))
        .map_or(0, |t| t.as_millisecond())
}

pub fn thread_key_map(it: &Map<String, Value>) -> Option<String> {
    let ty = it.get("type").and_then(Value::as_str)?;
    if !CONV_TYPES.contains(&ty) {
        return None;
    }
    if let Some(slug) = it.get("post_slug").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Some(format!("post:{slug}"));
    }
    let mut who = it
        .get("handle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| it.get("to_handle").and_then(Value::as_str).filter(|s| !s.is_empty()))
        .unwrap_or("")
        .to_owned();
    if who.is_empty()
        && let Some(uri) = it
            .get("actorUri")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| it.get("to_actor").and_then(Value::as_str).filter(|s| !s.is_empty()))
    {
        who = derive_handle(uri);
    }
    if who.is_empty()
        && let Some(raw) = it.get("to_actors").and_then(Value::as_str)
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw)
        && let Some(first) = arr.first().and_then(Value::as_str).filter(|s| !s.is_empty())
    {
        who = derive_handle(first);
    }
    let norm = who.trim().to_ascii_lowercase();
    let norm = norm.strip_prefix('@').unwrap_or(&norm);
    (!norm.is_empty()).then(|| format!("actor:{norm}"))
}

pub fn mark_message_thread_read(conn: &Connection, slug: &str, msg: &Map<String, Value>) {
    let Some(key) = thread_key_map(msg) else { return };
    let stamp = msg_ts_map(msg);
    if stamp == 0 {
        return;
    }
    let seq = message_sequence(msg);
    let _ = conn.execute(
        "INSERT INTO ap_thread_read_markers (slug, thread_key, seen_at, seen_id)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(slug, thread_key) DO UPDATE
         SET seen_at = excluded.seen_at, seen_id = excluded.seen_id
         WHERE (excluded.seen_at, excluded.seen_id) > (seen_at, seen_id)",
        params![slug, key, stamp, seq],
    );
}

fn read_markers(conn: &Connection, slug: &str) -> HashMap<String, (i64, i64)> {
    conn.prepare("SELECT thread_key, seen_at, seen_id FROM ap_thread_read_markers WHERE slug = ?")
        .ok()
        .and_then(|mut st| {
            st.query_map([slug], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
        })
        .unwrap_or_default()
}

fn is_read_in_thread(m: &Map<String, Value>, markers: &HashMap<String, (i64, i64)>) -> bool {
    if markers.is_empty() {
        return false;
    }
    let Some(key) = thread_key_map(m) else { return false };
    let Some(&(seen_at, seen_id)) = markers.get(&key) else { return false };
    let stamp = msg_ts_map(m);
    stamp < seen_at || (stamp == seen_at && message_sequence(m) <= seen_id)
}

pub fn get_sent_row(conn: &Connection, id: &str) -> Option<Map<String, Value>> {
    conn.query_row("SELECT * FROM ap_outbox WHERE id = ?", [id], row_object).optional().ok().flatten()
}

pub fn get_interaction_by_id(conn: &Connection, id: i64) -> Option<Map<String, Value>> {
    conn.query_row("SELECT * FROM ap_interactions WHERE id = ?", [id], row_object).optional().ok().flatten()
}

fn outbox_editable_text(content: &str) -> String {
    use std::sync::LazyLock;
    static BR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    static A_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<a\b[^>]*>([\s\S]*?)</a>").unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let s = BR_RE.replace_all(content, "\n");
    let s = A_RE.replace_all(&s, "$1");
    let s = TAG_RE.replace_all(&s, "");
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").trim().to_owned()
}

fn outbox_media_json(attachments: Option<&str>) -> Value {
    let Some(raw) = attachments.filter(|s| !s.is_empty()) else { return Value::Null };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(raw) else { return Value::Null };
    let mut media = Vec::new();
    for a in list {
        if let Some(url) = a.get("url").filter(|v| crate::ap::is_truthy(v)).cloned() {
            let ty = a
                .get("mediaType")
                .filter(|v| crate::ap::is_truthy(v))
                .or_else(|| a.get("type").filter(|v| crate::ap::is_truthy(v)))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let mut o = Map::new();
            o.insert("url".into(), url);
            o.insert("type".into(), ty);
            if let Some(name) = a.get("name").filter(|v| crate::ap::is_truthy(v)).cloned() {
                o.insert("name".into(), name);
            }
            media.push(Value::Object(o));
        }
    }
    if media.is_empty() { Value::Null } else { Value::String(js::stringify(&Value::Array(media))) }
}

fn get_notifications_maps(conn: &Connection, base: &str, slug: &str, limit: usize) -> Vec<Map<String, Value>> {
    let markers = read_markers(conn, slug);
    let cap = 1000.min(80.max(if limit == 0 { 60 } else { limit })) as i64;
    let mut out: Vec<Map<String, Value>> = Vec::new();
    let mut add = |mut item: Map<String, Value>| {
        if is_read_in_thread(&item, &markers) {
            item.insert("readInThread".into(), Value::Bool(true));
        }
        out.push(item);
    };

    if let Ok(mut st) = conn.prepare("SELECT actor_uri, created_at FROM ap_followers WHERE slug = ? ORDER BY created_at DESC LIMIT ?")
        && let Ok(rows) = st.query_map(params![slug, cap], row_object)
    {
        for r in rows.filter_map(Result::ok) {
            let uri = r.get("actor_uri").and_then(Value::as_str).unwrap_or("");
            let mut m = Map::new();
            m.insert("type".into(), json!("follow"));
            m.insert("handle".into(), json!(derive_handle(uri)));
            m.insert("url".into(), json!(uri));
            m.insert("created_at".into(), r.get("created_at").cloned().unwrap_or(Value::Null));
            add(m);
        }
    }

    let me = actor_id(base.trim_end_matches('/'), slug);
    if let Ok(mut st) = conn.prepare(
        "SELECT i.id AS interaction_id, i.kind, i.actor_uri, i.actor_handle, i.created_at, p.slug AS post_slug,
                i.actor_name, i.actor_url, i.actor_icon, i.content, i.published, i.visibility,
                i.emoji_json, i.actor_emoji_json, i.media_json, i.quote_json, i.embed_json, p.title AS post_title
           FROM ap_interactions i LEFT JOIN posts p ON p.id = i.post_id
          WHERE p.site_id = (SELECT id FROM sites WHERE slug = ?)
            AND (i.kind <> 'reply' OR i.actor_uri <> ?)
          ORDER BY i.created_at DESC, i.id DESC LIMIT ?",
    ) && let Ok(rows) = st.query_map(params![slug, me, cap], row_object)
    {
        for r in rows.filter_map(Result::ok) {
            let mut m = Map::new();
            m.insert("type".into(), r.get("kind").cloned().unwrap_or(Value::Null));
            m.insert("name".into(), r.get("actor_name").cloned().unwrap_or(Value::Null));
            m.insert("handle".into(), r.get("actor_handle").cloned().unwrap_or(Value::Null));
            m.insert("url".into(), r.get("actor_url").cloned().unwrap_or(Value::Null));
            m.insert("icon".into(), r.get("actor_icon").cloned().unwrap_or(Value::Null));
            m.insert("interactionId".into(), r.get("interaction_id").cloned().unwrap_or(Value::Null));
            m.insert("actorUri".into(), r.get("actor_uri").cloned().unwrap_or(Value::Null));
            let content = r
                .get("content")
                .and_then(Value::as_str)
                .map(strip_leading_mentions)
                .map_or(Value::Null, Value::String);
            m.insert("content".into(), content);
            m.insert("post_slug".into(), r.get("post_slug").cloned().unwrap_or(Value::Null));
            m.insert("post_title".into(), r.get("post_title").cloned().unwrap_or(Value::Null));
            m.insert("created_at".into(), r.get("created_at").cloned().unwrap_or(Value::Null));
            m.insert("published".into(), r.get("published").cloned().unwrap_or(Value::Null));
            for col in ["emoji_json", "actor_emoji_json", "media_json", "quote_json", "embed_json"] {
                m.insert(col.into(), r.get(col).cloned().unwrap_or(Value::Null));
            }
            let vis = r.get("visibility").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("public");
            m.insert("visibility".into(), json!(vis));
            add(m);
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT created_at, actor_uri, actor_name, actor_handle, actor_icon, content, objects
           FROM ap_reports WHERE slug = ? ORDER BY created_at DESC LIMIT ?",
    ) && let Ok(rows) = st.query_map(params![slug, cap], row_object)
    {
        static NOTE_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"/ap/notes/([^/?#]+)").unwrap());
        for r in rows.filter_map(Result::ok) {
            let mut about = Vec::new();
            if let Some(raw) = r.get("objects").and_then(Value::as_str)
                && let Ok(Value::Array(objs)) = serde_json::from_str::<Value>(raw)
            {
                for u in objs {
                    let us = js::to_js_string(&u);
                    if let Some(c) = NOTE_RE.captures(&us) {
                        let pid = js::decode_uri_component(&c[1]).unwrap_or_else(|| c[1].to_owned());
                        if let Ok(Some((ps, pt))) = conn
                            .query_row("SELECT slug, title FROM posts WHERE id = ?", [pid], |row| {
                                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                            })
                            .optional()
                        {
                            let title = pt.filter(|s| !s.is_empty()).unwrap_or_else(|| ps.clone());
                            about.push(json!({ "slug": ps, "title": title }));
                        }
                    }
                }
            }
            let mut m = Map::new();
            m.insert("type".into(), json!("report"));
            m.insert("name".into(), r.get("actor_name").cloned().unwrap_or(Value::Null));
            m.insert("handle".into(), r.get("actor_handle").cloned().unwrap_or(Value::Null));
            m.insert("url".into(), r.get("actor_uri").cloned().unwrap_or(Value::Null));
            m.insert("icon".into(), r.get("actor_icon").cloned().unwrap_or(Value::Null));
            m.insert("content".into(), r.get("content").cloned().unwrap_or(Value::Null));
            m.insert("objects".into(), Value::Array(about));
            m.insert("created_at".into(), r.get("created_at").cloned().unwrap_or(Value::Null));
            add(m);
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT id, actor_uri, actor_handle, created_at, visibility, object_uri, note_url,
                actor_name, actor_icon, actor_url, content, wave, help_request, published,
                emoji_json, actor_emoji_json, media_json, quote_json, embed_json
           FROM ap_mentions WHERE slug = ? ORDER BY created_at DESC, id DESC LIMIT ?",
    ) && let Ok(rows) = st.query_map(params![slug, cap], row_object)
    {
        for r in rows.filter_map(Result::ok) {
            let mut m = Map::new();
            m.insert("type".into(), json!("mention"));
            m.insert("mentionId".into(), r.get("id").cloned().unwrap_or(Value::Null));
            m.insert("name".into(), r.get("actor_name").cloned().unwrap_or(Value::Null));
            m.insert("handle".into(), r.get("actor_handle").cloned().unwrap_or(Value::Null));
            let actor_url = r
                .get("actor_url")
                .filter(|v| crate::ap::is_truthy(v))
                .or_else(|| r.get("actor_uri"))
                .cloned()
                .unwrap_or(Value::Null);
            m.insert("url".into(), actor_url);
            m.insert("icon".into(), r.get("actor_icon").cloned().unwrap_or(Value::Null));
            let content = r
                .get("content")
                .and_then(Value::as_str)
                .map(strip_leading_mentions)
                .map_or(Value::Null, Value::String);
            m.insert("content".into(), content);
            let note_url = r
                .get("note_url")
                .filter(|v| crate::ap::is_truthy(v))
                .or_else(|| r.get("object_uri"))
                .cloned()
                .unwrap_or(Value::Null);
            m.insert("note_url".into(), note_url);
            m.insert("objectUri".into(), r.get("object_uri").cloned().unwrap_or(Value::Null));
            let vis = r.get("visibility").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("public");
            m.insert("visibility".into(), json!(vis));
            m.insert("wave".into(), json!(if r.get("wave").is_some_and(crate::ap::is_truthy) { 1 } else { 0 }));
            m.insert("help_request".into(), json!(if r.get("help_request").is_some_and(crate::ap::is_truthy) { 1 } else { 0 }));
            m.insert("actorUri".into(), r.get("actor_uri").cloned().unwrap_or(Value::Null));
            m.insert("created_at".into(), r.get("created_at").cloned().unwrap_or(Value::Null));
            m.insert("published".into(), r.get("published").cloned().unwrap_or(Value::Null));
            for col in ["emoji_json", "actor_emoji_json", "media_json", "quote_json", "embed_json"] {
                m.insert(col.into(), r.get(col).cloned().unwrap_or(Value::Null));
            }
            add(m);
        }
    }

    if let Ok(Some(site_id)) = conn.query_row("SELECT id FROM sites WHERE slug = ?", [slug], |r| r.get::<_, String>(0)).optional()
        && let Ok(mut st) = conn.prepare(
            "SELECT id, slug, title, poll_json FROM posts
              WHERE site_id = ? AND poll_json IS NOT NULL
                AND json_extract(poll_json, '$.closed') = 1
                AND json_extract(poll_json, '$.endTime') IS NOT NULL
              ORDER BY json_extract(poll_json, '$.endTime') DESC LIMIT 20",
        )
        && let Ok(rows) = st.query_map([site_id], row_object)
    {
        for p in rows.filter_map(Result::ok) {
            let p_val = Value::Object(p.clone());
            let Ok(view) = own_poll_view(conn, &p_val) else { continue };
            if view.is_null() {
                continue;
            }
            let end_time = p
                .get("poll_json")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v.get("endTime").cloned())
                .unwrap_or(Value::Null);
            let mut m = Map::new();
            m.insert("type".into(), json!("poll_done"));
            m.insert("post_slug".into(), p.get("slug").cloned().unwrap_or(Value::Null));
            m.insert("post_title".into(), p.get("title").cloned().unwrap_or(Value::Null));
            m.insert("poll".into(), view);
            m.insert("created_at".into(), end_time);
            add(m);
        }
    }

    // Elke datum één keer lezen, niet bij elke vergelijking (stabiel, zoals sort_by).
    out.sort_by_cached_key(|m| std::cmp::Reverse(msg_ts_map(m)));
    out.truncate(if limit == 0 { 60 } else { limit });
    out
}

fn group_conversations(items: Vec<Map<String, Value>>, seen_at: i64) -> Vec<Value> {
    let mut threads: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Map<String, Value>> = Vec::new();

    for it in items {
        let Some(key) = thread_key_map(&it) else {
            out.push(it);
            continue;
        };
        let post_slug = it.get("post_slug").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        let post_title = it.get("post_title").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
        if let Some(&idx) = threads.get(&key) {
            let t = &mut out[idx];
            if let Some(ps) = post_slug {
                match t.get_mut("post") {
                    Some(Value::Object(po)) => {
                        if po.get("title").is_none_or(Value::is_null)
                            && let Some(pt) = post_title
                        {
                            po.insert("title".into(), Value::String(pt));
                        }
                    }
                    _ => {
                        t.insert("post".into(), json!({ "slug": ps, "title": post_title }));
                    }
                }
            }
            if let Some(Value::Array(msgs)) = t.get_mut("messages") {
                msgs.push(Value::Object(it));
            }
        } else {
            let created_at = it.get("created_at").cloned().unwrap_or(Value::Null);
            let post_obj = post_slug.map(|ps| json!({ "slug": ps, "title": post_title })).unwrap_or(Value::Null);
            let mut t = Map::new();
            t.insert("type".into(), json!("thread"));
            t.insert("key".into(), json!(key));
            t.insert("post".into(), post_obj);
            t.insert("people".into(), Value::Array(Vec::new()));
            t.insert("messages".into(), Value::Array(vec![Value::Object(it)]));
            t.insert("created_at".into(), created_at);
            threads.insert(key, out.len());
            out.push(t);
        }
    }

    out.into_iter()
        .map(|mut t| {
            if t.get("type").and_then(Value::as_str) != Some("thread") {
                return Value::Object(t);
            }
            let mut msgs: Vec<Map<String, Value>> = t
                .remove("messages")
                .and_then(|v| match v {
                    Value::Array(a) => Some(a.into_iter().filter_map(|x| match x { Value::Object(m) => Some(m), _ => None }).collect()),
                    _ => None,
                })
                .unwrap_or_default();
            msgs.sort_by_cached_key(|m| (msg_ts_map(m), message_sequence(m)));
            let count = msgs.len();
            let mut seen_people = HashSet::new();
            let mut people: Vec<Value> = Vec::new();
            for m in &msgs {
                if m.get("type").and_then(Value::as_str) == Some("sent") {
                    continue;
                }
                let h = m
                    .get("handle")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| m.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()));
                let Some(h) = h else { continue };
                if seen_people.insert(h.to_owned()) {
                    people.push(json!({
                        "name": m.get("name").cloned().unwrap_or(Value::Null),
                        "handle": m.get("handle").cloned().unwrap_or(Value::Null),
                        "icon": m.get("icon").cloned().unwrap_or(Value::Null),
                        "url": m.get("url").cloned().unwrap_or(Value::Null),
                    }));
                }
            }
            let mine = msgs.iter().any(|m| m.get("type").and_then(Value::as_str) == Some("sent"));
            let last_in = msgs.iter().rev().find(|m| m.get("type").and_then(Value::as_str) != Some("sent"));
            let fallback_to_actor = msgs
                .iter()
                .find_map(|m| m.get("to_actor").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned))
                .or_else(|| {
                    msgs.iter().find_map(|m| {
                        let raw = m.get("to_actors").and_then(Value::as_str)?;
                        let Value::Array(arr) = serde_json::from_str::<Value>(raw).ok()? else { return None };
                        arr.first().and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
                    })
                });
            let reply_to = json!({
                "interactionId": last_in.and_then(|m| m.get("interactionId")).cloned().unwrap_or(Value::Null),
                "messageType": last_in.and_then(|m| m.get("type")).cloned().unwrap_or(Value::Null),
                "messageId": last_in
                    .and_then(|m| m.get("interactionId").filter(|v| !v.is_null()).or_else(|| m.get("objectUri")))
                    .cloned()
                    .unwrap_or(Value::Null),
                "postSlug": t.get("post").and_then(|p| p.get("slug")).cloned().unwrap_or(Value::Null),
                "actorUri": last_in
                    .and_then(|m| m.get("actorUri").filter(|v| crate::ap::is_truthy(v)).or_else(|| m.get("url")))
                    .cloned()
                    .or_else(|| fallback_to_actor.map(Value::String))
                    .unwrap_or(Value::Null),
            });

            let thread_new = msgs.iter().any(|m| {
                m.get("type").and_then(Value::as_str) != Some("sent")
                    && !m.get("readInThread").is_some_and(crate::ap::is_truthy)
                    && msg_ts_map(m) > seen_at
            });
            let thread_has_wave = msgs.iter().any(|m| {
                m.get("type").and_then(Value::as_str) == Some("mention") && m.get("wave").is_some_and(crate::ap::is_truthy)
            });
            let first_to = msgs.iter().find_map(|m| m.get("to_handle").and_then(Value::as_str).filter(|s| !s.is_empty()));
            let thread_handle = if people.len() <= 1 {
                people
                    .first()
                    .and_then(|p| p.get("handle").and_then(Value::as_str).filter(|s| !s.is_empty()))
                    .or(first_to)
                    .unwrap_or("")
                    .to_owned()
            } else {
                String::new()
            };
            let thread_label = if people.len() > 1 {
                people
                    .iter()
                    .map(|p| {
                        p.get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .or_else(|| p.get("handle").and_then(Value::as_str).filter(|s| !s.is_empty()))
                            .unwrap_or("?")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                String::new()
            };

            t.insert("count".into(), json!(count));
            t.insert("people".into(), Value::Array(people));
            t.insert("messages".into(), Value::Array(msgs.into_iter().map(Value::Object).collect()));
            t.insert("mine".into(), json!(mine));
            t.insert("replyTo".into(), reply_to);
            t.insert("threadNew".into(), json!(thread_new));
            t.insert("threadHandle".into(), json!(thread_handle));
            t.insert("threadLabel".into(), json!(thread_label));
            t.insert("threadHasWave".into(), json!(thread_has_wave));
            Value::Object(t)
        })
        .collect()
}

pub fn get_messages(conn: &Connection, base: &str, slug: &str, limit: usize, offset: usize) -> Vec<Value> {
    let lim = if limit == 0 { 60 } else { limit };
    let need = offset + lim + 100;
    let seen_at = notifications_seen_at(conn, slug);
    let mut items = get_notifications_maps(conn, base, slug, need);

    if let Ok(mut st) = conn.prepare("SELECT * FROM ap_outbox WHERE site_slug = ? ORDER BY created_at DESC LIMIT ?")
        && let Ok(rows) = st.query_map(params![slug, need as i64], row_object)
    {
        for m in rows.filter_map(Result::ok) {
            let mut sm = Map::new();
            sm.insert("type".into(), json!("sent"));
            sm.insert("outboxId".into(), m.get("id").cloned().unwrap_or(Value::Null));
            sm.insert("to_handle".into(), m.get("to_handle").cloned().unwrap_or(Value::Null));
            sm.insert("to_actor".into(), m.get("to_actor").cloned().unwrap_or(Value::Null));
            sm.insert("to_actors".into(), m.get("to_actors").cloned().unwrap_or(Value::Null));
            sm.insert("visibility".into(), m.get("visibility").cloned().unwrap_or(Value::Null));
            sm.insert("in_reply_to".into(), m.get("in_reply_to").cloned().unwrap_or(Value::Null));
            sm.insert("post_slug".into(), m.get("post_slug").cloned().unwrap_or(Value::Null));
            let raw_content = m.get("content").and_then(Value::as_str).unwrap_or("");
            let cleaned = strip_leading_mentions(raw_content);
            let editable = outbox_editable_text(&cleaned);
            let vis = m.get("visibility").and_then(Value::as_str).unwrap_or("");
            let mentions: Value = if vis == "direct" {
                Value::Null
            } else {
                Value::Array(
                    klonkt_text::leading_mentions(raw_content)
                        .into_iter()
                        .map(|p| json!({ "uri": p.uri, "url": p.url, "handle": p.handle }))
                        .collect(),
                )
            };
            sm.insert("content".into(), Value::String(cleaned));
            sm.insert("editable".into(), Value::String(editable));
            sm.insert("mentions".into(), mentions);
            sm.insert("language".into(), m.get("language").cloned().unwrap_or(Value::Null));
            sm.insert("created_at".into(), m.get("created_at").cloned().unwrap_or(Value::Null));
            sm.insert("media_json".into(), outbox_media_json(m.get("attachments").and_then(Value::as_str)));
            items.push(sm);
        }
    }

    let missing: Vec<String> = {
        let mut s = HashSet::new();
        for it in &items {
            if let Some(ps) = it.get("post_slug").and_then(Value::as_str).filter(|x| !x.is_empty())
                && !it.get("post_title").is_some_and(crate::ap::is_truthy)
            {
                s.insert(ps.to_owned());
            }
        }
        s.into_iter().collect()
    };
    if !missing.is_empty() {
        let holes = vec!["?"; missing.len()].join(",");
        let sql = format!(
            "SELECT slug, title FROM posts WHERE slug IN ({holes}) AND site_id = (SELECT id FROM sites WHERE slug = ?)"
        );
        let mut args: Vec<Sql> = missing.into_iter().map(Sql::Text).collect();
        args.push(Sql::Text(slug.to_owned()));
        if let Ok(mut st) = conn.prepare(&sql)
            && let Ok(rows) = st.query_map(params_from_iter(args), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
        {
            let by_slug: HashMap<String, Option<String>> = rows.filter_map(Result::ok).collect();
            for it in &mut items {
                if let Some(ps) = it.get("post_slug").and_then(Value::as_str).filter(|x| !x.is_empty())
                    && !it.get("post_title").is_some_and(crate::ap::is_truthy)
                    && let Some(title) = by_slug.get(ps).and_then(|o| o.as_deref())
                {
                    it.insert("post_title".into(), json!(title));
                }
            }
        }
    }

    items.sort_by_cached_key(|m| std::cmp::Reverse(msg_ts_map(m)));
    let mut grouped: Vec<Map<String, Value>> = Vec::new();
    for it in items {
        let ty = it.get("type").and_then(Value::as_str);
        if matches!(ty, Some("like" | "announce"))
            && let Some(prev) = grouped.last_mut()
            && prev.get("type").and_then(Value::as_str) == ty
            && prev.get("post_slug") == it.get("post_slug")
        {
            let name_of = |m: &Map<String, Value>| {
                m.get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| m.get("handle").and_then(Value::as_str).filter(|s| !s.is_empty()))
                    .unwrap_or("?")
                    .to_owned()
            };
            let prev_first = name_of(prev);
            let cur = name_of(&it);
            let count = prev.get("count").and_then(Value::as_i64).unwrap_or(1) + 1;
            let actors = prev.entry("actors".to_owned()).or_insert_with(|| Value::Array(vec![json!(prev_first)]));
            if let Value::Array(arr) = actors {
                arr.push(json!(cur));
            }
            prev.insert("count".into(), json!(count));
            continue;
        }
        grouped.push(it);
    }

    group_conversations(grouped, seen_at)
        .into_iter()
        .skip(offset)
        .take(lim)
        .collect()
}

// ── dashboardTimeline (`src/services/ap-timeline.js`) ────────────────────────

fn dashboard_replies(conn: &Connection, pap: bool, slug: &str, actor: &str, q: &str) -> Vec<Map<String, Value>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let q_low = q.to_lowercase();
    let mut push = |mut row: Map<String, Value>| {
        let Some(id) = row.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned) else { return };
        if !seen.insert(id) {
            return;
        }
        if !actor.is_empty() && row.get("author_uri").and_then(Value::as_str) != Some(actor) {
            return;
        }
        if !q_low.is_empty() {
            let hay = format!(
                "{} {} {}",
                row.get("content").and_then(Value::as_str).unwrap_or(""),
                row.get("author_name").and_then(Value::as_str).unwrap_or(""),
                row.get("author_handle").and_then(Value::as_str).unwrap_or(""),
            )
            .to_lowercase();
            if !hay.contains(&q_low) {
                return;
            }
        }
        row.insert("is_reply".into(), Value::Bool(true));
        out.push(row);
    };

    let vis_i = sites::pap_actor_visible(pap, "i.actor_uri");
    let sql_i = format!(
        "SELECT i.object_uri AS id, i.actor_uri AS author_uri, i.actor_name AS author_name,
                i.actor_handle AS author_handle, i.actor_icon AS author_icon,
                COALESCE(i.actor_url, i.actor_uri) AS author_url, i.content, i.object_uri AS url,
                COALESCE(i.published, i.created_at) AS published, i.created_at,
                COALESCE(i.media_json, '[]') AS media_json, i.emoji_json, i.actor_emoji_json,
                i.quote_json, i.embed_json, i.parent_uri AS in_reply_to
           FROM ap_interactions i
           JOIN posts p ON p.id = i.post_id
           JOIN sites s ON s.id = p.site_id
          WHERE s.slug = ? AND i.kind = 'reply' AND COALESCE(i.visibility, 'public') != 'direct' AND {vis_i}
          ORDER BY COALESCE(i.published, i.created_at) DESC LIMIT 120"
    );
    if let Ok(mut st) = conn.prepare(&sql_i)
        && let Ok(rows) = st.query_map([slug], row_object)
    {
        for r in rows.filter_map(Result::ok) {
            push(r);
        }
    }

    let vis_m = sites::pap_actor_visible(pap, "m.actor_uri");
    let sql_m = format!(
        "SELECT m.object_uri AS id, m.actor_uri AS author_uri, m.actor_name AS author_name,
                m.actor_handle AS author_handle, m.actor_icon AS author_icon,
                COALESCE(m.note_url, m.actor_uri) AS author_url, m.content,
                COALESCE(m.note_url, m.object_uri) AS url,
                COALESCE(m.published, m.created_at) AS published, m.created_at,
                COALESCE(m.media_json, '[]') AS media_json, m.emoji_json, m.actor_emoji_json,
                m.quote_json, m.embed_json, m.in_reply_to
           FROM ap_mentions m
          WHERE m.slug = ? AND m.in_reply_to IS NOT NULL AND m.in_reply_to != ''
            AND COALESCE(m.visibility, 'public') != 'direct' AND {vis_m}
          ORDER BY COALESCE(m.published, m.created_at) DESC LIMIT 120"
    );
    if let Ok(mut st) = conn.prepare(&sql_m)
        && let Ok(rows) = st.query_map([slug], row_object)
    {
        for r in rows.filter_map(Result::ok) {
            push(r);
        }
    }

    out
}

fn attach_reactions(conn: &Connection, slug: &str, rows: &mut [Map<String, Value>]) {
    let uris: Vec<String> = rows.iter().filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned)).collect();
    let mine = crate::ap::reactions::get_reactions_for(conn, slug, &uris);
    // `r.liked = !!(x && x.liked)`: op elke rij een boolean, ook zonder
    // reactie. Het item wordt gehasht (liveHash), dus een 0 uit SQL telt.
    for r in rows {
        let st = r.get("id").and_then(Value::as_str).and_then(|id| mine.get(id));
        r.insert("liked".into(), Value::Bool(st.is_some_and(|s| s.liked)));
        r.insert("boosted".into(), Value::Bool(st.is_some_and(|s| s.boosted)));
    }
}

fn stamp_ms(m: &Map<String, Value>) -> i64 {
    let v = m
        .get("published")
        .filter(|x| crate::ap::is_truthy(x))
        .or_else(|| m.get("created_at"));
    msg_ts_val(v)
}

pub fn dashboard_timeline(
    conn: &Connection,
    pap: bool,
    slug: &str,
    filter: &str,
    q: &str,
    actor: &str,
    offset: usize,
    limit: usize,
    timezone: &str,
) -> Vec<Map<String, Value>> {
    let include_replies = filter == "latest" || filter == "post";
    let vis_t = sites::pap_actor_visible(pap, "t.author_uri");
    let mut conds = vec!["t.slug = ?".to_owned(), vis_t];
    let mut args: Vec<Sql> = vec![Sql::Text(slug.to_owned())];
    if !actor.is_empty() {
        conds.push("t.author_uri = ?".into());
        args.push(Sql::Text(actor.to_owned()));
    }
    if !q.is_empty() {
        conds.push(
            "instr(lower(coalesce(t.content,'') || ' ' || coalesce(t.author_name,'') || ' ' || coalesce(t.author_handle,'')), lower(?)) > 0"
                .into(),
        );
        args.push(Sql::Text(q.to_owned()));
    }
    if filter == "likes" {
        conds.push(
            "EXISTS (SELECT 1 FROM ap_my_reactions r WHERE r.site_slug = t.slug AND r.target_uri = t.id AND r.kind = 'like')"
                .into(),
        );
    }
    if matches!(filter, "audio" | "video" | "post") {
        let not = if filter == "post" { "NOT " } else { "" };
        let holes = if filter == "post" { "?,?" } else { "?" };
        conds.push(format!(
            "{not}EXISTS (
               SELECT 1 FROM json_each(CASE WHEN json_valid(t.media_json) THEN t.media_json ELSE '[]' END) m
               WHERE CASE WHEN m.type = 'object' THEN substr(m.value ->> '$.type', 1, instr(m.value ->> '$.type', '/') - 1) END IN ({holes})
             )"
        ));
        if filter == "post" {
            args.push(Sql::Text("audio".into()));
            args.push(Sql::Text("video".into()));
        } else {
            args.push(Sql::Text(filter.into()));
        }
    }

    if matches!(filter, "today" | "yesterday") {
        let tz = crate::dates::zone(timezone).unwrap_or_else(|_| jiff::tz::TimeZone::UTC);
        let now_z = jiff::Timestamp::now().to_zoned(tz.clone());
        let target_date = if filter == "yesterday" {
            now_z.date().yesterday().unwrap_or_else(|_| now_z.date())
        } else {
            now_z.date()
        };
        let day_str = target_date.to_string();
        let noon = target_date.at(12, 0, 0, 0).to_zoned(tz.clone()).map(|z| z.timestamp().as_second()).unwrap_or(0);
        conds.push("unixepoch(COALESCE(t.published, t.created_at)) BETWEEN ? AND ?".into());
        args.push(Sql::Integer(noon - 108_000));
        args.push(Sql::Integer(noon + 108_000));
        let sql = format!(
            "SELECT t.*, unixepoch(COALESCE(t.published, t.created_at)) AS epoch FROM ap_timeline t WHERE {} ORDER BY COALESCE(t.published, t.created_at) DESC, t.id",
            conds.join(" AND ")
        );
        let mut rows = Vec::new();
        let mut skipped = 0usize;
        if let Ok(mut st) = conn.prepare(&sql)
            && let Ok(iter) = st.query_map(params_from_iter(args), row_object)
        {
            for r in iter.filter_map(Result::ok) {
                let ep = r.get("epoch").and_then(Value::as_i64).unwrap_or(0);
                let d_str = jiff::Timestamp::from_second(ep).map(|ts| ts.to_zoned(tz.clone()).date().to_string()).unwrap_or_default();
                if d_str != day_str {
                    continue;
                }
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                rows.push(r);
                if rows.len() == limit {
                    break;
                }
            }
        }
        attach_reactions(conn, slug, &mut rows);
        return rows;
    }

    let sql_lim = if include_replies { (offset + limit + 60) as i64 } else { limit as i64 };
    let sql_off = if include_replies { 0i64 } else { offset as i64 };
    args.push(Sql::Integer(sql_lim));
    args.push(Sql::Integer(sql_off));
    let sql = format!(
        "SELECT t.* FROM ap_timeline t WHERE {} ORDER BY COALESCE(t.published, t.created_at) DESC, t.id LIMIT ? OFFSET ?",
        conds.join(" AND ")
    );
    let mut tl_rows: Vec<Map<String, Value>> = conn
        .prepare(&sql)
        .ok()
        .and_then(|mut st| st.query_map(params_from_iter(args), row_object).ok().map(|it| it.filter_map(Result::ok).collect()))
        .unwrap_or_default();

    if !include_replies {
        attach_reactions(conn, slug, &mut tl_rows);
        return tl_rows;
    }
    let replies = dashboard_replies(conn, pap, slug, actor, q);
    if replies.is_empty() {
        let mut sliced: Vec<Map<String, Value>> = tl_rows.into_iter().skip(offset).take(limit).collect();
        attach_reactions(conn, slug, &mut sliced);
        return sliced;
    }
    let seen: HashSet<String> = tl_rows.iter().filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned)).collect();
    for r in replies {
        if let Some(id) = r.get("id").and_then(Value::as_str)
            && !seen.contains(id)
        {
            tl_rows.push(r);
        }
    }
    tl_rows.sort_by(|a, b| stamp_ms(b).cmp(&stamp_ms(a)));
    let mut sliced: Vec<Map<String, Value>> = tl_rows.into_iter().skip(offset).take(limit).collect();
    attach_reactions(conn, slug, &mut sliced);
    sliced
}
