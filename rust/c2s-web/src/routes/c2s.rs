//! C2S- en eigenaar-routes uit `routes/activitypub.js` (stap 5, ronde 5):
//! `POST /outbox`, `GET /inbox` (4 poten, `before`/`random`, `since`/`wait`,
//! `?changes=1`, PAP starter-feed), `/conversations`, `/messages`, `/liked`,
//! `/blocked`, `/follow-requests`, `/sent-follow-requests`, `/queues/*`, `/log`,
//! `/card`, `/thread`, `/object`, `/chain`, `POST /actors/refresh`,
//! `POST|DELETE /identityProofs`, `PUT|DELETE /door`, `GET|PUT /openDoors`,
//! `POST /uploadMedia`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Extension, Multipart, RawQuery, Request, State};
use axum::http::header::{AUTHORIZATION, LOCATION, RETRY_AFTER};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use tokio::io::AsyncWriteExt;

use super::actor::UserSlug;
use super::{client_key, query_param, respond};
use crate::ap::blocklist::list_blocks;
use crate::ap::c2s::ingest_outbox_activity;
use crate::ap::cards::preview_card;
use crate::ap::conversation_key::participants_of_key;
use crate::ap::following::{list_sent_follow_requests, refresh_actors_on_request};
use crate::ap::guardianship::{
    check_door, door_announce, door_linked_keys, door_url, door_watch_build_collection,
    door_watch_set_following, door_watch_wait_for_change, external_embeds_allowed,
    external_playback_allowed, follows_collection, guardians_collection, help_collection,
    list_guardians, log_collection, offers_collection, outgoing_follows_collection,
    retry_deferred_offers, ward_gate_allowed, wards_collection,
};
use crate::ap::music::sql_json;
use crate::ap::note::{NoteEnv, build_reply_note};
use crate::ap::outbox::{QuoteEnv, actor_object, preview_object, quote_object, self_author, with_primary_slug};
use crate::ap::publish::{
    filter_thread_to_circle, get_chain_filtered, get_object, get_thread, list_owner_follow_requests,
    wait_for_feed_change,
};
use crate::ap::reactions::get_reactions_for;
use crate::ap::starter::{StarterGates, StarterOutcome, starter_cursor, starter_feed};
use crate::ap::timeline::{
    feed_changes_since, feed_cursor, gate_attachments, get_direct_messages, get_reply_messages,
    get_sent_notes, get_timeline, inbox_page, inbox_random_page, iso_stamp, liked_local_note,
    liked_page, message_rows_by_uri, pap_feed_visibility_changed, reply_rows_by_uri,
    strip_emoji_tags, timeline_attachments, timeline_emojis, timeline_object_links,
    timeline_rows_by_ids, unread_per_conversation, conversation_heads, conversation_history,
};
use crate::ap::{self, CONTEXT, actor_id};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::identity_proof;
use crate::oauth::{self, Bearer};
use crate::row::JsRow;
use crate::{js, random};

const INBOX_LEG_LIMIT: usize = 60;
const MAX_VIDEO_BYTES: usize = 600 * 1024 * 1024;
const MAX_AUDIO_BYTES: usize = 64 * 1024 * 1024;
const MAX_PICTURE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
struct ReaderGates {
    images: bool,
    music: bool,
    video: bool,
    quotes: bool,
    emoji: bool,
    embeds: bool,
    playback: bool,
    external_threads: bool,
    messages: bool,
}

enum AuthMode {
    /// 401 `invalid_bearer` als token ontbreekt; 403 `wrong_site` bij andere slug.
    Bearer401 { pending_outbox: bool, check_readonly: bool },
    /// 401 lege status (`actors/refresh`) als token ontbreekt of niet van deze site is.
    Bearer401Empty,
    /// 403 `{ error: "forbidden" }` zonder bearer of bij andere slug.
    Forbidden403 { check_readonly: bool },
    /// 403 plat `"Forbidden"` (Express `sendStatus(403)`) zonder bearer of bij andere slug.
    Forbidden403Plain,
}

async fn require_auth(
    state: &AppState,
    slug: &str,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    mode: AuthMode,
) -> Result<Bearer, Response> {
    let auth = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let pap = state.cfg.pap;
    let need = oauth::need_for(method, path).unwrap_or("read");
    let sl = slug.to_owned();
    let (pending_outbox, check_readonly, empty_401, prefer_403, plain_403) = match mode {
        AuthMode::Bearer401 { pending_outbox, check_readonly } => (pending_outbox, check_readonly, false, false, false),
        AuthMode::Bearer401Empty => (false, false, true, false, false),
        AuthMode::Forbidden403 { check_readonly } => (false, check_readonly, false, true, false),
        AuthMode::Forbidden403Plain => (false, false, false, true, true),
    };
    let res = state
        .db
        .run(move |conn| {
            let Some(b) = oauth::verify_bearer_opts(conn, pap, auth.as_deref(), &[need], pending_outbox)? else {
                return Ok(Err(if plain_403 {
                    Reply::new().send_status(StatusCode::FORBIDDEN)
                } else if prefer_403 {
                    oauth::json_error(StatusCode::FORBIDDEN, "forbidden", true)
                } else if empty_401 {
                    Reply::new().status(StatusCode::UNAUTHORIZED).end()
                } else {
                    oauth::invalid_bearer()
                }));
            };
            if b.site.str("slug").as_deref() != Some(sl.as_str()) {
                return Ok(Err(if empty_401 {
                    Reply::new().status(StatusCode::UNAUTHORIZED).end()
                } else if plain_403 {
                    Reply::new().send_status(StatusCode::FORBIDDEN)
                } else if prefer_403 {
                    oauth::json_error(StatusCode::FORBIDDEN, "forbidden", true)
                } else {
                    oauth::json_error(StatusCode::FORBIDDEN, "wrong_site", true)
                }));
            }
            if check_readonly && b.user.truthy("readonly") {
                return Ok(Err(oauth::json_error(StatusCode::FORBIDDEN, "read_only_account", true)));
            }
            Ok(Ok(b))
        })
        .await;
    match res {
        Ok(Ok(b)) => Ok(b),
        Ok(Err(r)) => Err(r.finish(method, headers)),
        Err(e) => Err(respond(state, Err(e), method, headers)),
    }
}

fn capabilities_of(conn: &Connection, site: &JsRow, slug: &str) -> (Map<String, Value>, ReaderGates, Vec<String>) {
    let guardians_pairs = list_guardians(conn, slug);
    let guardians: Vec<String> = guardians_pairs.into_iter().map(|(u, _)| u).collect();
    let is_ward = !guardians.is_empty();
    let embeds = external_embeds_allowed(site.int("external_embeds"), is_ward);
    let playback = embeds && external_playback_allowed(site.int("external_playback"), is_ward);
    let ext_threads = ward_gate_allowed(site.int("external_threads"), is_ward);
    let images = ward_gate_allowed(site.int("gate_images"), is_ward);
    let messages = ward_gate_allowed(site.int("gate_messages"), is_ward);
    let compose = ward_gate_allowed(site.int("gate_compose"), is_ward);
    let replies = ward_gate_allowed(site.int("gate_replies"), is_ward);
    let music = ward_gate_allowed(site.int("gate_music"), is_ward);
    let video = ward_gate_allowed(site.int("gate_video"), is_ward);
    let quote_cards = ward_gate_allowed(site.int("gate_quote_cards"), is_ward);
    let custom_emoji = ward_gate_allowed(site.int("gate_custom_emoji"), is_ward);
    let account_move = ward_gate_allowed(site.int("gate_account_move"), is_ward);
    let account_delete = ward_gate_allowed(site.int("gate_account_delete"), is_ward);
    let following = ward_gate_allowed(site.int("gate_following"), is_ward);

    let mut caps = Map::new();
    caps.insert("shaer:externalEmbeds".into(), json!(embeds));
    caps.insert("shaer:externalPlayback".into(), json!(playback));
    caps.insert("shaer:externalLinks".into(), json!(playback));
    caps.insert("shaer:compose".into(), json!(compose));
    caps.insert("shaer:replies".into(), json!(replies));
    caps.insert("shaer:messages".into(), json!(messages));
    caps.insert("shaer:images".into(), json!(images));
    caps.insert("shaer:music".into(), json!(music));
    caps.insert("shaer:video".into(), json!(video));
    caps.insert("shaer:quoteCards".into(), json!(quote_cards));
    caps.insert("shaer:customEmoji".into(), json!(custom_emoji));
    caps.insert("shaer:externalThreads".into(), json!(ext_threads));
    caps.insert("shaer:following".into(), json!(following));
    caps.insert("shaer:accountMove".into(), json!(account_move));
    caps.insert("shaer:accountDelete".into(), json!(account_delete));
    let gates = ReaderGates {
        images,
        music,
        video,
        quotes: quote_cards,
        emoji: custom_emoji,
        embeds,
        playback,
        external_threads: ext_threads,
        messages,
    };
    (caps, gates, guardians)
}

fn unread_json(map: &HashMap<String, (i64, bool)>) -> Value {
    let mut out = Map::new();
    for (other, (n, wave)) in map {
        let mut m = Map::new();
        m.insert("n".into(), json!(n));
        if *wave {
            m.insert("wave".into(), json!(true));
        }
        out.insert(other.clone(), Value::Object(m));
    }
    Value::Object(out)
}

fn author_map_from_row(row: &JsRow, name_col: &str, handle_col: &str, icon_col: &str, url_col: &str, emojis_col: &str, allow_emoji: bool) -> Map<String, Value> {
    let mut info = Map::new();
    if let Some(n) = row.str(name_col).filter(|s| !s.is_empty()) {
        info.insert("name".into(), json!(n));
    }
    if let Some(h) = row.str(handle_col).filter(|s| !s.is_empty()) {
        info.insert("handle".into(), json!(h));
    }
    if let Some(i) = row.str(icon_col).filter(|s| !s.is_empty()) {
        info.insert("icon".into(), json!(i));
    }
    if let Some(u) = row.str(url_col).filter(|s| !s.is_empty()) {
        info.insert("url".into(), json!(u));
    }
    if allow_emoji
        && let Some(raw) = row.str(emojis_col).filter(|s| !s.is_empty())
        && let Ok(Value::Object(em)) = serde_json::from_str::<Value>(&raw)
        && !em.is_empty()
    {
        info.insert("emojis".into(), Value::Object(em));
    }
    info
}

fn apply_quote_and_preview(
    conn: &Connection,
    qenv: &QuoteEnv<'_>,
    row: &JsRow,
    gates: ReaderGates,
    obj: &mut Map<String, Value>,
) {
    if gates.quotes
        && let Ok(Some(q)) = quote_object(conn, qenv, row.value("quote_json"))
    {
        obj.insert("quote".into(), q);
    }
    if gates.embeds
        && let Ok(Some(p)) = preview_object(row.value("embed_json"), gates.playback)
    {
        obj.insert("preview".into(), p);
    }
}

fn build_tags_list(row: &JsRow, allow_emoji: bool) -> Option<Vec<Value>> {
    let mut tags = Vec::new();
    if allow_emoji && let Some(em) = timeline_emojis(row.str("emoji_json").as_deref().filter(|s| !s.is_empty())) {
        tags.extend(em);
    }
    if let Some(ol) = timeline_object_links(row.str("link_json").as_deref().filter(|s| !s.is_empty())) {
        tags.extend(ol);
    }
    (!tags.is_empty()).then_some(tags)
}

fn raw_iso_stamp(v: &Sql) -> Option<String> {
    let Sql::Text(s) = v else { return iso_stamp(v) };
    if s.is_empty() {
        return None;
    }
    if s.contains('T') {
        return if s.ends_with('Z') { Some(s.clone()) } else { iso_stamp(v) };
    }
    Some(format!("{}Z", s.replacen(' ', "T", 1)))
}

fn timeline_item(
    conn: &Connection,
    qenv: &QuoteEnv<'_>,
    me_uri: &str,
    row: &JsRow,
    gates: ReaderGates,
    for_changes: bool,
) -> Value {
    let id = row.str("id").unwrap_or_default();
    let author_uri = row.str("author_uri").unwrap_or_default();
    let published = raw_iso_stamp(row.value("published"))
        .or_else(|| raw_iso_stamp(row.value("created_at")))
        .unwrap_or_else(js::now_iso);
    let vis = row.str("visibility").unwrap_or_else(|| "public".into());
    let (to, cc) = if vis == "followers" || vis == "friends" {
        (json!([format!("{author_uri}/followers")]), json!([me_uri]))
    } else if vis == "unlisted" || vis == "quiet" {
        (json!([format!("{author_uri}/followers")]), json!([ap::PUBLIC, me_uri]))
    } else {
        (json!([ap::PUBLIC]), json!([me_uri]))
    };

    let info = author_map_from_row(row, "author_name", "author_handle", "author_icon", "author_url", "author_emoji_json", gates.emoji);
    let _ = (&to, &cc, for_changes);
    let mut note = Map::new();
    note.insert("id".into(), json!(id));
    note.insert("type".into(), json!("Note"));
    if let Some(attr) = actor_object((!author_uri.is_empty()).then_some(json!(author_uri)), &info) {
        note.insert("attributedTo".into(), attr);
    }
    note.insert("content".into(), json!(row.str("content").unwrap_or_default()));
    note.insert("published".into(), json!(published));
    if let Some(cw) = row.str("cw").filter(|s| !s.is_empty()) {
        note.insert("summary".into(), json!(cw));
    }
    note.insert("sensitive".into(), json!(row.truthy("nsfw") || row.truthy("sensitive")));
    if let Some(u) = row.str("url").filter(|s| !s.is_empty()) {
        note.insert("url".into(), json!(u));
    }
    if let Some(irt) = row.str("in_reply_to").filter(|s| !s.is_empty()) {
        note.insert("inReplyTo".into(), json!(irt));
    }
    let atts = gate_attachments(
        timeline_attachments(row.str("media_json").as_deref()),
        gates.images,
        gates.music,
        gates.video,
    );
    if let Some(a) = atts {
        note.insert("attachment".into(), a);
    }
    apply_quote_and_preview(conn, qenv, row, gates, &mut note);
    if let Some(tags) = build_tags_list(row, gates.emoji) {
        note.insert("tag".into(), Value::Array(tags));
    }
    note.insert("shaer:liked".into(), json!(row.truthy("liked")));
    note.insert("shaer:boosted".into(), json!(row.truthy("boosted")));

    let mut create = Map::new();
    create.insert("id".into(), json!(format!("{id}#create")));
    create.insert("type".into(), json!("Create"));
    if !author_uri.is_empty() {
        create.insert("actor".into(), json!(author_uri));
    }
    create.insert("published".into(), json!(published));
    create.insert("object".into(), Value::Object(note));
    Value::Object(create)
}

#[allow(clippy::too_many_arguments)]
fn message_item(
    conn: &Connection,
    qenv: &QuoteEnv<'_>,
    me_uri: &str,
    me_handle: &str,
    row: &JsRow,
    gates: ReaderGates,
    liked: bool,
    boosted: bool,
    unread_count: Option<i64>,
    in_inbox: bool,
) -> Value {
    let uri = row.str("object_uri").unwrap_or_default();
    let actor = row.str("actor_uri").unwrap_or_default();
    let published = iso_stamp(row.value("published"))
        .or_else(|| iso_stamp(row.value("created_at")))
        .unwrap_or_else(js::now_iso);
    let info = author_map_from_row(row, "actor_name", "actor_handle", "actor_icon", "actor_url", "actor_emoji_json", gates.emoji);

    let mut note = Map::new();
    note.insert("id".into(), json!(uri));
    note.insert("type".into(), json!("Note"));
    if let Some(attr) = actor_object((!actor.is_empty()).then_some(json!(actor)), &info) {
        note.insert("attributedTo".into(), attr);
    }
    note.insert("content".into(), json!(row.str("content").unwrap_or_default()));
    note.insert("published".into(), json!(published));
    if let Some(nu) = row.str("note_url").filter(|s| !s.is_empty()) {
        note.insert("url".into(), json!(nu));
    }
    if let Some(irt) = row.str("in_reply_to").filter(|s| !s.is_empty()) {
        note.insert("inReplyTo".into(), json!(irt));
    }
    note.insert("to".into(), json!([me_uri]));
    let mut tags = vec![json!({
        "type": "Mention",
        "href": me_uri,
        "name": me_handle,
    })];
    if gates.emoji && let Some(em) = timeline_emojis(row.str("emoji_json").as_deref().filter(|s| !s.is_empty())) {
        tags.extend(em);
    }
    note.insert("tag".into(), Value::Array(tags));
    let conv_key = row.str("conv").filter(|s| !s.is_empty()).unwrap_or_else(|| actor.clone());
    if !in_inbox && !conv_key.is_empty() {
        let parts = participants_of_key(&conv_key);
        note.insert("shaer:conversation".into(), json!(conv_key));
        if !parts.is_empty() {
            note.insert("shaer:participants".into(), json!(parts));
        }
    }
    if row.truthy("wave") {
        note.insert("shaer:wave".into(), json!(true));
    }
    if row.truthy("help_request") {
        note.insert("shaer:helpRequest".into(), json!(true));
    }
    let atts = gate_attachments(
        timeline_attachments(row.str("media_json").as_deref()),
        gates.images,
        gates.music,
        gates.video,
    );
    if let Some(a) = atts {
        note.insert("attachment".into(), a);
    }
    apply_quote_and_preview(conn, qenv, row, gates, &mut note);
    if liked && !in_inbox {
        note.insert("shaer:liked".into(), json!(true));
    }
    if boosted {
        note.insert("shaer:boosted".into(), json!(true));
    }
    if let Some(n) = unread_count {
        note.insert("shaer:unread".into(), json!(n));
    }

    let mut create = Map::new();
    create.insert("id".into(), json!(format!("{uri}#create")));
    create.insert("type".into(), json!("Create"));
    if !actor.is_empty() {
        create.insert("actor".into(), json!(actor));
    }
    create.insert("published".into(), json!(published));
    create.insert("object".into(), Value::Object(note));
    Value::Object(create)
}

#[allow(clippy::too_many_arguments)]
fn reply_item(
    conn: &Connection,
    qenv: &QuoteEnv<'_>,
    me_uri: &str,
    me_handle: &str,
    row: &JsRow,
    gates: ReaderGates,
    liked: bool,
    boosted: bool,
) -> Value {
    let uri = row.str("object_uri").unwrap_or_default();
    let actor = row.str("actor_uri").unwrap_or_default();
    let published = iso_stamp(row.value("published"))
        .or_else(|| iso_stamp(row.value("created_at")))
        .unwrap_or_else(js::now_iso);
    let info = author_map_from_row(row, "actor_name", "actor_handle", "actor_icon", "actor_url", "actor_emoji_json", gates.emoji);

    let mut note = Map::new();
    note.insert("id".into(), json!(uri));
    note.insert("type".into(), json!("Note"));
    if let Some(attr) = actor_object((!actor.is_empty()).then_some(json!(actor)), &info) {
        note.insert("attributedTo".into(), attr);
    }
    note.insert("content".into(), sql_json(row.value("content")));
    if let Some(p) = row.str("parent_uri").filter(|s| !s.is_empty()) {
        note.insert("inReplyTo".into(), json!(p));
    }
    note.insert("published".into(), json!(published));
    note.insert("to".into(), json!([me_uri]));
    let mut tags = vec![json!({
        "type": "Mention",
        "href": me_uri,
        "name": me_handle,
    })];
    if gates.emoji && let Some(em) = timeline_emojis(row.str("emoji_json").as_deref().filter(|s| !s.is_empty())) {
        tags.extend(em);
    }
    note.insert("tag".into(), Value::Array(tags));
    let atts = gate_attachments(
        timeline_attachments(row.str("media_json").as_deref()),
        gates.images,
        gates.music,
        gates.video,
    );
    if let Some(a) = atts {
        note.insert("attachment".into(), a);
    }
    apply_quote_and_preview(conn, qenv, row, gates, &mut note);
    if liked {
        note.insert("shaer:liked".into(), json!(true));
    }
    if boosted {
        note.insert("shaer:boosted".into(), json!(true));
    }

    let mut create = Map::new();
    create.insert("id".into(), json!(format!("{uri}#create")));
    create.insert("type".into(), json!("Create"));
    if !actor.is_empty() {
        create.insert("actor".into(), json!(actor));
    }
    create.insert("published".into(), json!(published));
    create.insert("object".into(), Value::Object(note));
    Value::Object(create)
}

fn sent_item(me_uri: &str, me_info: &Map<String, Value>, note_val: Value, gates: ReaderGates) -> Value {
    let note = match note_val {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let nid = note.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let published = note.get("published").cloned().unwrap_or_else(|| json!(js::now_iso()));
    let mut rebuilt = Map::with_capacity(note.len());
    for (k, v) in note {
        if k == "attachment" {
            if let Some(g) = gate_attachments(Some(v), gates.images, gates.music, gates.video) {
                rebuilt.insert(k, g);
            }
        } else if k == "attributedTo" {
            if let Some(attr) = actor_object(Some(json!(me_uri)), me_info) {
                rebuilt.insert(k, attr);
            } else {
                rebuilt.insert(k, v);
            }
        } else if !gates.quotes && matches!(k.as_str(), "quote" | "quoteUri" | "_misskey_quote") {
            continue;
        } else {
            rebuilt.insert(k, v);
        }
    }
    let mut create = Map::new();
    create.insert("id".into(), json!(format!("{nid}#create")));
    create.insert("type".into(), json!("Create"));
    create.insert("actor".into(), json!(me_uri));
    create.insert("published".into(), published);
    create.insert("object".into(), Value::Object(rebuilt));
    Value::Object(create)
}

fn item_object_id(it: &Value) -> Option<&str> {
    it.get("object")
        .and_then(|o| o.get("id"))
        .and_then(Value::as_str)
        .or_else(|| it.get("id").and_then(Value::as_str))
}

fn outbox_rows_by_ids(conn: &Connection, slug: &str, ids: &[String]) -> HashMap<String, JsRow> {
    let list: Vec<&str> = ids.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return HashMap::new();
    }
    let holes = vec!["?"; list.len()].join(",");
    let sql = format!("SELECT * FROM ap_outbox WHERE site_slug = ? AND id IN ({holes})");
    let mut args: Vec<Sql> = Vec::with_capacity(list.len() + 1);
    args.push(Sql::Text(slug.to_owned()));
    for id in list {
        args.push(Sql::Text(id.to_owned()));
    }
    let Ok(mut st) = conn.prepare(&sql) else { return HashMap::new() };
    let mut map = HashMap::new();
    if let Ok(rows) = st.query_map(params_from_iter(args), JsRow::from_row) {
        for r in rows.flatten() {
            if let Some(id) = r.str("id") {
                map.insert(id, r);
            }
        }
    }
    map
}

fn hydrate_inbox_refs(
    conn: &Connection,
    base: &str,
    pap: bool,
    site: &JsRow,
    slug: &str,
    gates: ReaderGates,
    refs: &[crate::ap::timeline::InboxRef],
    unread_counts: Option<&HashMap<String, (i64, bool)>>,
) -> Vec<Value> {
    let mut tl_ids = Vec::new();
    let mut msg_ids = Vec::new();
    let mut rep_ids = Vec::new();
    let mut sent_ids = Vec::new();
    for r in refs {
        match r.leg.as_str() {
            "timeline" => tl_ids.push(r.ref_id.clone()),
            "message" => msg_ids.push(r.ref_id.clone()),
            "reply" => rep_ids.push(r.ref_id.clone()),
            "sent" => sent_ids.push(r.ref_id.clone()),
            _ => {}
        }
    }
    let tl_map: HashMap<String, JsRow> = timeline_rows_by_ids(conn, pap, slug, &tl_ids)
        .into_iter()
        .filter_map(|r| r.str("id").map(|k| (k, r)))
        .collect();
    let msg_map: HashMap<String, JsRow> = message_rows_by_uri(conn, pap, slug, &msg_ids)
        .into_iter()
        .filter_map(|r| r.str("object_uri").map(|k| (k, r)))
        .collect();
    let rep_map: HashMap<String, JsRow> = reply_rows_by_uri(conn, pap, slug, &rep_ids)
        .into_iter()
        .filter_map(|r| r.str("object_uri").map(|k| (k, r)))
        .collect();
    let sent_map = outbox_rows_by_ids(conn, slug, &sent_ids);

    let mut react_uris = msg_ids;
    react_uris.extend(rep_ids);
    let reactions = get_reactions_for(conn, slug, &react_uris);

    let me_uri = actor_id(base, slug);
    let me_info = self_author(base, pap, &with_primary_slug(conn, site).unwrap_or_else(|_| site.clone()));
    let me_handle = me_info.get("handle").and_then(Value::as_str).unwrap_or("").to_owned();
    let nenv = NoteEnv::new(base, pap);
    let public_base = base;
    let qenv = QuoteEnv { pap, public_base };

    let mut seen = HashSet::new();
    let mut items = Vec::with_capacity(refs.len());
    for r in refs {
        let item = match r.leg.as_str() {
            "timeline" => tl_map.get(&r.ref_id).map(|row| timeline_item(conn, &qenv, &me_uri, row, gates, false)),
            "message" => msg_map.get(&r.ref_id).map(|row| {
                let st = reactions.get(&r.ref_id).copied().unwrap_or_default();
                let u_cnt = unread_counts.map(|m| {
                    let ck = row
                        .str("conv")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| row.str("actor_uri").unwrap_or_default());
                    m.get(&ck).map(|(n, _)| *n).unwrap_or(0)
                });
                message_item(conn, &qenv, &me_uri, &me_handle, row, gates, st.liked, st.boosted, u_cnt, false)
            }),
            "reply" => rep_map.get(&r.ref_id).map(|row| {
                let st = reactions.get(&r.ref_id).copied().unwrap_or_default();
                reply_item(conn, &qenv, &me_uri, &me_handle, row, gates, st.liked, st.boosted)
            }),
            "sent" => sent_map.get(&r.ref_id).and_then(|row| {
                build_reply_note(conn, &nenv, site, row)
                    .ok()
                    .map(|n| sent_item(&me_uri, &me_info, n, gates))
            }),
            _ => None,
        };
        if let Some(it) = item
            && let Some(oid) = item_object_id(&it).map(str::to_owned)
            && seen.insert(oid)
        {
            items.push(it);
        }
    }
    items
}

// ── 1. POST /ap/users/:slug/outbox ───────────────────────────────────────────

pub async fn outbox_post(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let headers = req.headers().clone();
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let key = client_key(&state.cfg, &headers, peer);
    let hit = state.ap_inbox_limiter.hit(&key);
    if hit.limited {
        let mut res = Reply::new()
            .status(StatusCode::TOO_MANY_REQUESTS)
            .json(&json!({ "error": "rate_limited" }))
            .finish(&method, &headers);
        hit.apply(res.headers_mut());
        return res;
    }

    let path = format!("/ap/users/{slug}/outbox");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: true, check_readonly: true },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let Ok(body) = axum::body::to_bytes(req.into_body(), 1024 * 1024).await else {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "invalid_activity" }))
            .finish(&method, &headers);
    };

    let Ok(act) = serde_json::from_slice::<Value>(&body) else {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "invalid_activity" }))
            .finish(&method, &headers);
    };
    if !act.is_object() {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "invalid_activity" }))
            .finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let out = ingest_outbox_activity(&state, &base, &bearer.site, &bearer.user, &act).await;
    let st = StatusCode::from_u16(out.status).unwrap_or(StatusCode::BAD_REQUEST);
    let mut rep = Reply::new().status(st);
    if out.status >= 400 {
        let mut err_obj = Map::new();
        if let Some(e) = out.error {
            err_obj.insert("error".into(), json!(e));
        }
        if let Some(d) = out.detail {
            err_obj.insert("detail".into(), json!(d));
        }
        rep = rep.json(&Value::Object(err_obj));
    } else {
        if out.status == 201
            && let Some(loc) = out.url.as_ref().or(out.id.as_ref())
        {
            rep = rep.set(LOCATION, loc);
        }
        // `{ ok: true, id, url, state? }`, zoals Node: `ok` ontbrak hier.
        let mut obj = Map::new();
        obj.insert("ok".into(), json!(true));
        if let Some(id) = out.id {
            obj.insert("id".into(), json!(id));
        }
        if let Some(u) = out.url {
            obj.insert("url".into(), json!(u));
        }
        if let Some(s) = out.state {
            obj.insert("state".into(), json!(s));
        }
        rep = rep.json(&Value::Object(obj));
    }
    let mut res = rep.finish(&method, &headers);
    hit.apply(res.headers_mut());
    res
}

// ── 2. GET /ap/users/:slug/inbox ─────────────────────────────────────────────

pub async fn inbox_get(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/inbox");
    let mut bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let public_base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let q_str = query.as_deref();
    let before = query_param(q_str, "before");
    let since = query_param(q_str, "since");
    let changes = query_param(q_str, "changes").is_some_and(|v| v == "1" || v == "true");
    let random_q = query_param(q_str, "random").is_some_and(|v| v == "1" || v == "true");
    let limit_raw = query_param(q_str, "limit");
    let limit_num = limit_raw
        .as_deref()
        .map(js::to_number)
        .filter(|n| n.is_finite() && *n > 0.0);
    let wait_ms = query_param(q_str, "wait")
        .map(|w| (js::to_number(&w).clamp(0.0, 25.0) * 1000.0).round() as u64)
        .unwrap_or(0);

    if pap && bearer.user.str("pap_status").as_deref() != Some("approved") {
        let sl = slug.clone();
        let site_c = bearer.site.clone();
        let (caps, gates) = match state
            .db
            .run(move |conn| {
                let (caps, g, _) = capabilities_of(conn, &site_c, &sl);
                Ok((
                    caps,
                    StarterGates {
                        images_allowed: g.images,
                        music_allowed: g.music,
                        video_allowed: g.video,
                        quotes_allowed: g.quotes,
                    },
                ))
            })
            .await
        {
            Ok(v) => v,
            Err(e) => return respond(&state, Err(e), &method, &headers),
        };
        let uid = bearer.user.str("id").unwrap_or_default();
        match starter_feed(
            &state,
            &base,
            &slug,
            &uid,
            before.as_deref(),
            since.as_deref(),
            limit_raw.as_deref(),
            wait_ms / 1000,
            gates,
            caps,
        )
        .await
        {
            Ok(StarterOutcome::Reply(rep)) => return rep.finish(&method, &headers),
            Ok(StarterOutcome::Approved) => {
                let uid_c = uid.clone();
                if let Ok(Some(u)) = state
                    .db
                    .run(move |conn| {
                        conn.query_row("SELECT * FROM users WHERE id = ?", [uid_c], JsRow::from_row)
                            .optional()
                    })
                    .await
                {
                    bearer.user = u;
                }
            }
            Err(e) => return respond(&state, Err(e), &method, &headers),
        }
    }

    let before_clean = before.filter(|b| !starter_cursor(Some(b.as_str())));

    if changes && let Some(since_str) = since.as_deref() {
        let (cursor, _changed) = wait_for_feed_change(&state, &slug, since_str, wait_ms).await;
        let sl = slug.clone();
        let base_c = base.clone();
        let pub_c = if public_base.is_empty() { base.clone() } else { public_base.clone() };
        let since_c = since_str.to_owned();
        let cur_c = cursor.clone();
        let site_c = bearer.site.clone();
        let res = state
            .db
            .run(move |conn| {
                let (caps, gates, _guardians) = capabilities_of(conn, &site_c, &sl);
                let vis_changed = pap_feed_visibility_changed(conn, pap, &sl, &since_c);
                let inbox_url = format!("{base_c}/ap/users/{}/inbox", js::encode_uri_component(&sl));
                if vis_changed {
                    let mut doc = Map::new();
                    doc.insert("@context".into(), CONTEXT.clone());
                    doc.insert("id".into(), json!(format!("{inbox_url}?changes=1&since={}", js::encode_uri_component(&since_c))));
                    doc.insert("type".into(), json!("OrderedCollectionPage"));
                    doc.insert("partOf".into(), json!(inbox_url));
                    doc.insert("orderedItems".into(), json!([]));
                    doc.insert("shaer:fullReload".into(), json!(true));
                    doc.insert("shaer:capabilities".into(), Value::Object(caps));
                    doc.insert("shaer:cursor".into(), json!(cur_c));
                    return Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true));
                }
                let changes_list = feed_changes_since(conn, &sl, &since_c, 200);
                let mut refs = Vec::new();
                let mut deleted = Vec::new();
                for ch in &changes_list {
                    if ch.kind == "deleted" {
                        deleted.push(ch.object_uri.clone());
                    } else if ch.kind == "new" || ch.kind == "updated" {
                        refs.push(ch.object_uri.clone());
                    }
                }
                let tl_rows = timeline_rows_by_ids(conn, pap, &sl, &refs);
                let msg_rows = message_rows_by_uri(conn, pap, &sl, &refs);
                let rep_rows = reply_rows_by_uri(conn, pap, &sl, &refs);
                let sent_map = outbox_rows_by_ids(conn, &sl, &refs);
                let tl_map: HashMap<String, JsRow> = tl_rows.into_iter().filter_map(|r| r.str("id").map(|k| (k, r))).collect();
                let msg_map: HashMap<String, JsRow> = msg_rows.into_iter().filter_map(|r| r.str("object_uri").map(|k| (k, r))).collect();
                let rep_map: HashMap<String, JsRow> = rep_rows.into_iter().filter_map(|r| r.str("object_uri").map(|k| (k, r))).collect();
                let reactions = get_reactions_for(conn, &sl, &refs);
                let me_uri = actor_id(&base_c, &sl);
                let me_info = self_author(&base_c, pap, &with_primary_slug(conn, &site_c)?);
                let me_handle = me_info.get("handle").and_then(Value::as_str).unwrap_or("").to_owned();
                let nenv = NoteEnv::new(&base_c, pap);
                let qenv = QuoteEnv { pap, public_base: &pub_c };

                let mut seen = HashSet::new();
                let mut ordered = Vec::new();
                for uri in &refs {
                    if !seen.insert(uri.clone()) {
                        continue;
                    }
                    if let Some(r) = tl_map.get(uri) {
                        ordered.push(timeline_item(conn, &qenv, &me_uri, r, gates, true));
                    } else if let Some(r) = msg_map.get(uri) {
                        let st = reactions.get(uri).copied().unwrap_or_default();
                        ordered.push(message_item(conn, &qenv, &me_uri, &me_handle, r, gates, st.liked, st.boosted, None, true));
                    } else if let Some(r) = rep_map.get(uri) {
                        let st = reactions.get(uri).copied().unwrap_or_default();
                        ordered.push(reply_item(conn, &qenv, &me_uri, &me_handle, r, gates, st.liked, st.boosted));
                    } else if let Some(r) = sent_map.get(uri)
                        && let Ok(n) = build_reply_note(conn, &nenv, &site_c, r)
                    {
                        ordered.push(sent_item(&me_uri, &me_info, n, gates));
                    }
                }
                for uri in deleted {
                    if seen.insert(format!("del:{uri}")) {
                        let note_uri = if uri.starts_with("http://") || uri.starts_with("https://") {
                            uri
                        } else {
                            ap::note_id(&base_c, &uri)
                        };
                        ordered.push(json!({
                            "type": "Delete",
                            "object": { "id": note_uri, "type": "Tombstone" },
                        }));
                    }
                }
                let mut doc = Map::new();
                doc.insert("@context".into(), CONTEXT.clone());
                doc.insert("id".into(), json!(format!("{inbox_url}?changes=1&since={}", js::encode_uri_component(&since_c))));
                doc.insert("type".into(), json!("OrderedCollectionPage"));
                doc.insert("partOf".into(), json!(inbox_url));
                doc.insert("orderedItems".into(), Value::Array(ordered));
                doc.insert("shaer:capabilities".into(), Value::Object(caps));
                doc.insert("shaer:cursor".into(), json!(cur_c));
                Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
            })
            .await;
        return respond(&state, res, &method, &headers);
    }

    if before_clean.is_none() && !random_q && let Some(since_str) = since.as_deref() && wait_ms > 0 {
        let _ = wait_for_feed_change(&state, &slug, since_str, wait_ms).await;
    }

    let sl = slug.clone();
    let base_c = base.clone();
    let pub_c = if public_base.is_empty() { base.clone() } else { public_base };
    let site_c = bearer.site.clone();
    let res = state
        .db
        .run(move |conn| {
            let (caps, gates, _guardians) = capabilities_of(conn, &site_c, &sl);
            let cursor = feed_cursor(conn, &sl);
            let inbox_url = format!("{base_c}/ap/users/{}/inbox", js::encode_uri_component(&sl));
            let me_uri = actor_id(&base_c, &sl);
            let me_info = self_author(&base_c, pap, &with_primary_slug(conn, &site_c)?);
            let me_handle = me_info.get("handle").and_then(Value::as_str).unwrap_or("").to_owned();
            let qenv = QuoteEnv { pap, public_base: &pub_c };

            if random_q || before_clean.is_some() {
                let page = if random_q {
                    inbox_random_page(conn, pap, &sl, limit_num)
                } else {
                    inbox_page(conn, pap, &sl, before_clean.as_deref(), limit_num)
                };
                let items = hydrate_inbox_refs(conn, &base_c, pap, &site_c, &sl, gates, &page.rows, None);
                let lim_suffix = limit_num
                    .map(|n| format!("&limit={}", n.floor().clamp(1.0, 200.0) as i64))
                    .unwrap_or_default();
                let id_cursor = if random_q { page.start.as_deref() } else { before_clean.as_deref() };
                let page_id = if let Some(cur) = id_cursor {
                    format!("{inbox_url}?before={}{lim_suffix}", js::encode_uri_component(cur))
                } else if random_q {
                    format!("{inbox_url}?random=1{lim_suffix}")
                } else {
                    inbox_url.clone()
                };
                let mut doc = Map::new();
                doc.insert("@context".into(), CONTEXT.clone());
                doc.insert("id".into(), json!(page_id));
                doc.insert("type".into(), json!("OrderedCollectionPage"));
                doc.insert("partOf".into(), json!(inbox_url));
                doc.insert("totalItems".into(), json!(items.len()));
                doc.insert("orderedItems".into(), Value::Array(items));
                if page.more
                    && let Some(ref oldest) = page.oldest
                {
                    doc.insert(
                        "next".into(),
                        json!(format!("{inbox_url}?before={}{lim_suffix}", js::encode_uri_component(oldest))),
                    );
                }
                doc.insert("shaer:cursor".into(), json!(cursor));
                doc.insert("shaer:capabilities".into(), Value::Object(caps));
                return Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true));
            }

            let tl = get_timeline(conn, pap, &sl, INBOX_LEG_LIMIT, 0);
            let dms = get_direct_messages(conn, pap, &sl, INBOX_LEG_LIMIT);
            let reps = get_reply_messages(conn, pap, &sl, INBOX_LEG_LIMIT);
            let sent = get_sent_notes(conn, &base_c, pap, &site_c, INBOX_LEG_LIMIT);

            let mut msg_rep_uris: Vec<String> = Vec::with_capacity(dms.len() + reps.len());
            for r in dms.iter().chain(reps.iter()) {
                if let Some(u) = r.str("object_uri") {
                    msg_rep_uris.push(u);
                }
            }
            let reactions = get_reactions_for(conn, &sl, &msg_rep_uris);

            let mut seen = HashSet::new();
            let mut items = Vec::with_capacity(tl.len() + dms.len() + reps.len() + sent.len());
            for r in &tl {
                let it = timeline_item(conn, &qenv, &me_uri, r, gates, false);
                if let Some(id) = item_object_id(&it) {
                    seen.insert(id.to_owned());
                }
                items.push(it);
            }
            for r in &dms {
                let uri = r.str("object_uri").unwrap_or_default();
                if seen.insert(uri.clone()) {
                    let st = reactions.get(&uri).copied().unwrap_or_default();
                    items.push(message_item(conn, &qenv, &me_uri, &me_handle, r, gates, st.liked, st.boosted, None, true));
                }
            }
            for r in &reps {
                let uri = r.str("object_uri").unwrap_or_default();
                if seen.insert(uri.clone()) {
                    let st = reactions.get(&uri).copied().unwrap_or_default();
                    items.push(reply_item(conn, &qenv, &me_uri, &me_handle, r, gates, st.liked, st.boosted));
                }
            }
            for note_val in sent {
                let it = sent_item(&me_uri, &me_info, note_val, gates);
                if let Some(id) = item_object_id(&it) {
                    seen.insert(id.to_owned());
                }
                items.push(it);
            }
            items.sort_by(|a, b| {
                let tb = b.get("published").and_then(Value::as_str).unwrap_or("");
                let ta = a.get("published").and_then(Value::as_str).unwrap_or("");
                tb.cmp(ta)
            });

            // Root `next` volgt het oudste afkappunt van een volle poot.
            let mut cutoffs: Vec<String> = Vec::new();
            if tl.len() >= INBOX_LEG_LIMIT
                && let Some(last) = tl.last()
                && let (Some(stamp), Some(id)) = (
                    iso_stamp(last.value("published")).or_else(|| iso_stamp(last.value("created_at"))),
                    last.str("id"),
                )
            {
                cutoffs.push(format!("{stamp}|{id}"));
            }
            if dms.len() >= INBOX_LEG_LIMIT
                && let Some(last) = dms.last()
                && let (Some(stamp), Some(id)) = (
                    iso_stamp(last.value("published")).or_else(|| iso_stamp(last.value("created_at"))),
                    last.str("object_uri"),
                )
            {
                cutoffs.push(format!("{stamp}|{id}"));
            }
            if reps.len() >= INBOX_LEG_LIMIT
                && let Some(last) = reps.last()
                && let (Some(stamp), Some(id)) = (
                    iso_stamp(last.value("published")).or_else(|| iso_stamp(last.value("created_at"))),
                    last.str("object_uri"),
                )
            {
                cutoffs.push(format!("{stamp}|{id}"));
            }
            if let Some(newest_cutoff) = cutoffs.into_iter().max()
                && !inbox_page(conn, pap, &sl, Some(&newest_cutoff), Some(1.0)).rows.is_empty()
            {
                // Controle: er zijn oudere rijen onder het jongste afkappunt.
                let mut doc = Map::new();
                doc.insert("@context".into(), CONTEXT.clone());
                doc.insert("id".into(), json!(inbox_url));
                doc.insert("type".into(), json!("OrderedCollection"));
                doc.insert("shaer:capabilities".into(), Value::Object(caps));
                doc.insert("shaer:cursor".into(), json!(cursor));
                doc.insert("totalItems".into(), json!(items.len()));
                doc.insert("orderedItems".into(), Value::Array(items));
                doc.insert(
                    "next".into(),
                    json!(format!("{inbox_url}?before={}", js::encode_uri_component(&newest_cutoff))),
                );
                return Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true));
            }

            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(inbox_url));
            doc.insert("type".into(), json!("OrderedCollection"));
            doc.insert("shaer:capabilities".into(), Value::Object(caps));
            doc.insert("shaer:cursor".into(), json!(cursor));
            doc.insert("totalItems".into(), json!(items.len()));
            doc.insert("orderedItems".into(), Value::Array(items));
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 3. GET /ap/users/:slug/conversations ─────────────────────────────────────

pub async fn conversations(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let path = format!("/ap/users/{slug}/conversations");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let public_base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let res = state
        .db
        .run(move |conn| {
            let (_caps, gates, guardians) = capabilities_of(conn, &site_c, &sl);
            let unread = unread_per_conversation(conn, pap, &sl, gates.messages, &guardians);
            let cursor = feed_cursor(conn, &sl);
            let heads = conversation_heads(conn, pap, &sl);
            let refs: Vec<crate::ap::timeline::InboxRef> = heads
                .into_iter()
                .map(|h| crate::ap::timeline::InboxRef {
                    leg: if h.direction == "out" { "sent".into() } else { "message".into() },
                    ref_id: h.ref_id,
                    stamp: h.stamp,
                })
                .collect();
            let pub_c = if public_base.is_empty() { base.as_str() } else { public_base.as_str() };
            let _ = pub_c;
            let items = hydrate_inbox_refs(conn, &base, pap, &site_c, &sl, gates, &refs, Some(&unread));
            let coll_id = format!("{base}/ap/users/{}/conversations", js::encode_uri_component(&sl));
            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(coll_id));
            doc.insert("type".into(), json!("OrderedCollection"));
            doc.insert("totalItems".into(), json!(items.len()));
            doc.insert("orderedItems".into(), Value::Array(items));
            doc.insert("shaer:cursor".into(), json!(cursor));
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 4. GET /ap/users/:slug/messages ──────────────────────────────────────────

pub async fn messages(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/messages");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let q_str = query.as_deref();
    let with_q = query_param(q_str, "with").unwrap_or_default();
    let before = query_param(q_str, "before");
    let limit_num = query_param(q_str, "limit")
        .as_deref()
        .map(js::to_number)
        .filter(|n| n.is_finite() && *n > 0.0);

    let parts = participants_of_key(&with_q);
    let valid = !parts.is_empty() && parts.iter().all(|u| u.starts_with("http://") || u.starts_with("https://"));
    if !valid {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "with must be one or more actor URIs" }))
            .finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let res = state
        .db
        .run(move |conn| {
            let (caps, gates, guardians) = capabilities_of(conn, &site_c, &sl);
            let unread = unread_per_conversation(conn, pap, &sl, gates.messages, &guardians);
            let msg_url = format!("{base}/ap/users/{}/messages", js::encode_uri_component(&sl));
            let page = conversation_history(conn, pap, &sl, &with_q, before.as_deref(), limit_num);
            let refs: Vec<crate::ap::timeline::InboxRef> = page
                .rows
                .into_iter()
                .map(|h| crate::ap::timeline::InboxRef {
                    leg: if h.direction == "out" { "sent".into() } else { "message".into() },
                    ref_id: h.ref_id,
                    stamp: h.stamp,
                })
                .collect();
            let items = hydrate_inbox_refs(conn, &base, pap, &site_c, &sl, gates, &refs, None);
            let lim_suffix = limit_num
                .map(|n| format!("&limit={}", n.floor().clamp(1.0, 200.0) as i64))
                .unwrap_or_default();
            let with_enc = js::encode_uri_component(&with_q);
            let mut page_id = format!("{msg_url}?with={with_enc}");
            if let Some(ref b) = before {
                page_id.push_str(&format!("&before={}", js::encode_uri_component(b)));
            }
            page_id.push_str(&lim_suffix);

            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(page_id));
            doc.insert("type".into(), json!(if before.is_some() { "OrderedCollectionPage" } else { "OrderedCollection" }));
            if before.is_some() {
                doc.insert("partOf".into(), json!(format!("{msg_url}?with={with_enc}")));
            }
            doc.insert("totalItems".into(), json!(items.len()));
            doc.insert("orderedItems".into(), Value::Array(items));
            if page.more
                && let Some(ref oldest) = page.oldest
            {
                doc.insert(
                    "next".into(),
                    json!(format!("{msg_url}?with={with_enc}&before={}{lim_suffix}", js::encode_uri_component(oldest))),
                );
            }
            doc.insert("shaer:unread".into(), unread_json(&unread));
            doc.insert("shaer:capabilities".into(), Value::Object(caps));
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    let _ = get_direct_messages;
    respond(&state, res, &method, &headers)
}

// ── 5. GET /ap/users/:slug/liked ─────────────────────────────────────────────

pub async fn liked(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/liked");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let q_str = query.as_deref();
    let before = query_param(q_str, "before");
    let limit_num = query_param(q_str, "limit")
        .as_deref()
        .map(js::to_number)
        .filter(|n| n.is_finite() && *n > 0.0);
    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let public_base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let sl = slug.clone();
    let site_c = bearer.site.clone();

    let res = state
        .db
        .run(move |conn| {
            let (_caps, gates, _) = capabilities_of(conn, &site_c, &sl);
            let page = liked_page(conn, &sl, before.as_deref(), limit_num);
            let tl_map: HashMap<String, JsRow> = timeline_rows_by_ids(conn, pap, &sl, &page.rows)
                .into_iter()
                .filter_map(|r| r.str("id").map(|k| (k, r)))
                .collect();
            let msg_map: HashMap<String, JsRow> = message_rows_by_uri(conn, pap, &sl, &page.rows)
                .into_iter()
                .filter_map(|r| r.str("object_uri").map(|k| (k, r)))
                .collect();
            let rep_map: HashMap<String, JsRow> = reply_rows_by_uri(conn, pap, &sl, &page.rows)
                .into_iter()
                .filter_map(|r| r.str("object_uri").map(|k| (k, r)))
                .collect();
            let reactions = get_reactions_for(conn, &sl, &page.rows);
            let me_uri = actor_id(&base, &sl);
            let me_info = self_author(&base, pap, &with_primary_slug(conn, &site_c)?);
            let me_handle = me_info.get("handle").and_then(Value::as_str).unwrap_or("").to_owned();
            let pub_c = if public_base.is_empty() { base.as_str() } else { public_base.as_str() };
            let qenv = QuoteEnv { pap, public_base: pub_c };

            let mut items = Vec::with_capacity(page.rows.len());
            for uri in &page.rows {
                if let Some(r) = tl_map.get(uri) {
                    items.push(timeline_item(conn, &qenv, &me_uri, r, gates, false));
                } else if let Some(r) = msg_map.get(uri) {
                    let st = reactions.get(uri).copied().unwrap_or_default();
                    items.push(message_item(conn, &qenv, &me_uri, &me_handle, r, gates, true, st.boosted, None, false));
                } else if let Some(r) = rep_map.get(uri) {
                    let st = reactions.get(uri).copied().unwrap_or_default();
                    items.push(reply_item(conn, &qenv, &me_uri, &me_handle, r, gates, true, st.boosted));
                } else if let Some(mut note) = liked_local_note(conn, &base, pap, &sl, uri) {
                    if let Some(m) = note.as_object_mut() {
                        m.insert("shaer:liked".into(), json!(true));
                    }
                    items.push(note);
                }
            }
            let liked_url = format!("{base}/ap/users/{}/liked", js::encode_uri_component(&sl));
            let lim_suffix = limit_num
                .map(|n| format!("&limit={}", n.floor().clamp(1.0, 100.0) as i64))
                .unwrap_or_default();
            let page_id = if let Some(ref b) = before {
                format!("{liked_url}?before={}{lim_suffix}", js::encode_uri_component(b))
            } else {
                liked_url.clone()
            };
            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(page_id));
            doc.insert("type".into(), json!(if before.is_some() { "OrderedCollectionPage" } else { "OrderedCollection" }));
            if before.is_some() {
                doc.insert("partOf".into(), json!(liked_url));
            }
            doc.insert("orderedItems".into(), Value::Array(items));
            if page.more
                && let Some(oldest) = page.oldest
            {
                doc.insert("next".into(), json!(format!("{liked_url}?before={oldest}{lim_suffix}")));
            }
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 6. GET /ap/users/:slug/blocked ───────────────────────────────────────────

pub async fn blocked(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let path = format!("/ap/users/{slug}/blocked");
    if let Err(r) = require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        return r;
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let sl = slug.clone();
    let res = state
        .db
        .run(move |conn| {
            let rows = list_blocks(conn, &sl);
            let items: Vec<Value> = rows
                .into_iter()
                .filter(|r| r.str("kind").as_deref() == Some("actor"))
                .filter_map(|r| r.str("target").map(|t| json!(t)))
                .collect();
            let id = format!("{base}/ap/users/{}/blocked", js::encode_uri_component(&sl));
            let doc = json!({
                "@context": *CONTEXT,
                "id": id,
                "type": "OrderedCollection",
                "totalItems": items.len(),
                "orderedItems": items,
            });
            Ok(ap::send_ap(&doc, Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 7. GET /ap/users/:slug/follow-requests & /sent-follow-requests ───────────

pub async fn follow_requests(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let path = format!("/ap/users/{slug}/follow-requests");
    if let Err(r) = require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403Plain).await {
        return r;
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let sl = slug.clone();
    let res = state
        .db
        .run(move |conn| {
            let me = actor_id(&base, &sl);
            let rows = list_owner_follow_requests(conn, pap, &base, &sl);
            let items: Vec<Value> = rows
                .into_iter()
                .map(|r| {
                    let mut m = Map::new();
                    m.insert("id".into(), json!(r.str("id").unwrap_or_default()));
                    m.insert("type".into(), json!("Follow"));
                    m.insert("actor".into(), json!(r.str("follower_uri").unwrap_or_default()));
                    m.insert("object".into(), json!(me));
                    if let Some(n) = r.str("follower_name").filter(|s| !s.is_empty()) {
                        m.insert("name".into(), json!(n));
                    }
                    if let Some(h) = r.str("follower_handle").filter(|s| !s.is_empty()) {
                        m.insert("handle".into(), json!(h));
                    }
                    if let Some(i) = r.str("follower_icon").filter(|s| !s.is_empty()) {
                        m.insert("icon".into(), json!(i));
                    }
                    if let Some(ts) = iso_stamp(r.value("created_at")) {
                        m.insert("published".into(), json!(ts));
                    }
                    Value::Object(m)
                })
                .collect();
            let id = format!("{me}/follow-requests");
            let doc = json!({
                "@context": *CONTEXT,
                "id": id,
                "type": "OrderedCollection",
                "totalItems": items.len(),
                "first": format!("{id}?page=1"),
                "last": format!("{id}?page=1"),
                "orderedItems": items,
            });
            Ok(ap::send_ap(&doc, Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

pub async fn sent_follow_requests(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let path = format!("/ap/users/{slug}/sent-follow-requests");
    if let Err(r) = require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403Plain).await {
        return r;
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let sl = slug.clone();
    let res = state
        .db
        .run(move |conn| {
            let me = actor_id(&base, &sl);
            let rows = list_sent_follow_requests(conn, pap, &sl);
            let items: Vec<Value> = rows
                .into_iter()
                .map(|r| {
                    let mut m = Map::new();
                    m.insert("id".into(), json!(r.str("follow_id").unwrap_or_default()));
                    m.insert("type".into(), json!("Follow"));
                    m.insert("actor".into(), json!(me));
                    m.insert("object".into(), json!(r.str("actor_uri").unwrap_or_default()));
                    if let Some(n) = r.str("name").filter(|s| !s.is_empty()) {
                        m.insert("name".into(), json!(n));
                    }
                    if let Some(h) = r.str("handle").filter(|s| !s.is_empty()) {
                        m.insert("handle".into(), json!(h));
                    }
                    if let Some(i) = r.str("icon").filter(|s| !s.is_empty()) {
                        m.insert("icon".into(), json!(i));
                    }
                    if let Some(ts) = iso_stamp(r.value("created_at")) {
                        m.insert("published".into(), json!(ts));
                    }
                    Value::Object(m)
                })
                .collect();
            let id = format!("{me}/sent-follow-requests");
            let doc = json!({
                "@context": *CONTEXT,
                "id": id,
                "type": "OrderedCollection",
                "totalItems": items.len(),
                "first": format!("{id}?page=1"),
                "last": format!("{id}?page=1"),
                "orderedItems": items,
            });
            Ok(ap::send_ap(&doc, Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 8. Guardianship queues & /log ────────────────────────────────────────────

async fn guardian_collection_route<F>(
    state: &AppState,
    slug: &str,
    method: &Method,
    headers: &HeaderMap,
    tail: &str,
    spawn_offer_retry: bool,
    build: F,
) -> Response
where
    F: FnOnce(&Connection, &str, &str, &str, &str) -> Value + Send + 'static,
{
    let path = format!("/ap/users/{slug}{tail}");
    if let Err(r) = require_auth(state, slug, method, &path, headers, AuthMode::Forbidden403 { check_readonly: false }).await {
        return r;
    }
    let base = Origin::of(&state.cfg, headers).base_url;
    let pap = state.cfg.pap;
    if spawn_offer_retry {
        tokio::spawn(retry_deferred_offers(state.federation.clone(), base.clone(), slug.to_owned()));
    }
    let sl = slug.to_owned();
    let t = tail.to_owned();
    let hdrs = headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let me = actor_id(&base, &sl);
            let id = format!("{me}{t}");
            let mut doc = build(conn, &base, &id, &sl, &me);
            if let Some(m) = doc.as_object_mut() {
                let mut ordered = Map::new();
                ordered.insert("@context".into(), CONTEXT.clone());
                for k in ["id", "type", "totalItems", "first", "last", "orderedItems"] {
                    if let Some(v) = m.shift_remove(k) {
                        ordered.insert(k.into(), v);
                    }
                }
                for (k, v) in std::mem::take(m) {
                    if k != "@context" {
                        ordered.insert(k, v);
                    }
                }
                *m = ordered;
            }
            if t == "/log" {
                return Ok(ap::send_ap(&doc, Some("private, no-store"), pap, true));
            }
            // `sendMaybe304`: een ETag en 304 als er niets veranderde, zodat een
            // app na elke actie niet de hele lijst terugkrijgt. Een lege lijst
            // krijgt er geen.
            Ok(ap::send_maybe_304(&hdrs, &doc, None, None))
        })
        .await;
    respond(state, res, method, headers)
}

pub async fn queue_offers(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let now_ms = jiff::Timestamp::now().as_millisecond();
    guardian_collection_route(&state, &slug, &method, &headers, "/queues/offers", true, move |c, _b, id, sl, me| {
        offers_collection(c, id, sl, me, now_ms)
    })
    .await
}

pub async fn queue_follows(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    guardian_collection_route(&state, &slug, &method, &headers, "/queues/follows", false, |c, b, id, sl, me| {
        follows_collection(c, b, id, sl, me)
    })
    .await
}

pub async fn queue_outgoing_follows(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    guardian_collection_route(
        &state,
        &slug,
        &method,
        &headers,
        "/queues/outgoing-follows",
        false,
        |c, b, id, sl, me| outgoing_follows_collection(c, b, id, sl, me),
    )
    .await
}

pub async fn queue_wards(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    guardian_collection_route(&state, &slug, &method, &headers, "/queues/wards", false, |c, b, id, sl, me| {
        wards_collection(c, b, id, sl, me)
    })
    .await
}

pub async fn queue_guardians(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let now_ms = jiff::Timestamp::now().as_millisecond();
    guardian_collection_route(&state, &slug, &method, &headers, "/queues/guardians", false, move |c, _b, id, sl, _me| {
        guardians_collection(c, id, sl, now_ms)
    })
    .await
}

pub async fn queue_help(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    guardian_collection_route(&state, &slug, &method, &headers, "/queues/help", false, |c, _b, id, sl, _me| {
        help_collection(c, id, sl)
    })
    .await
}

pub async fn log_get(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    guardian_collection_route(&state, &slug, &method, &headers, "/log", false, |c, _b, id, sl, _me| {
        log_collection(c, id, sl)
    })
    .await
}

// ── 9. GET /ap/users/:slug/card ──────────────────────────────────────────────

pub async fn card(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/card");
    let bearer = match require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403 { check_readonly: false }).await {
        Ok(b) => b,
        Err(r) => return r,
    };

    let url = query_param(query.as_deref(), "url").unwrap_or_default();
    if !url.starts_with("https://") {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "url must be an https URL" }))
            .finish(&method, &headers);
    }

    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let allowed = state
        .db
        .run(move |conn| {
            let (_, g, _) = capabilities_of(conn, &site_c, &sl);
            Ok(g)
        })
        .await;
    let gates = match allowed {
        Ok(g) => g,
        Err(e) => return respond(&state, Err(e), &method, &headers),
    };
    if !gates.quotes && !gates.embeds {
        return Reply::new()
            .status(StatusCode::FORBIDDEN)
            .json(&json!({ "error": "gated_cards" }))
            .finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let (quote_json, embed_json) = preview_card(&state, &base, &url).await;
    let mut out = Map::new();
    if gates.quotes
        && let Some(ref qj) = quote_json
    {
        let pub_c = state.cfg.public_base_url.as_deref().unwrap_or(base.as_str()).trim_end_matches('/').to_owned();
        let pap = state.cfg.pap;
        let qj_c = qj.clone();
        if let Ok(Some(q)) = state
            .db
            .run(move |conn| quote_object(conn, &QuoteEnv { pap, public_base: &pub_c }, &Sql::Text(qj_c)))
            .await
        {
            out.insert("quote".into(), q);
        }
    }
    if gates.embeds
        && let Some(ref ej) = embed_json
        && let Ok(Some(p)) = preview_object(&Sql::Text(ej.clone()), gates.playback)
    {
        out.insert("preview".into(), p);
    }
    Reply::new()
        .cache_control("private, max-age=300")
        .json(&Value::Object(out))
        .finish(&method, &headers)
}

// ── 10. GET /thread, /object, /chain ─────────────────────────────────────────

fn gate_thread_notes(
    conn: &Connection,
    slug: &str,
    mut notes: Vec<Value>,
    gates: ReaderGates,
) -> Vec<Value> {
    let uris: Vec<String> = notes
        .iter()
        .filter_map(|n| n.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let reactions = get_reactions_for(conn, slug, &uris);
    for n in &mut notes {
        let Some(m) = n.as_object_mut() else { continue };
        let att = m.remove("attachment");
        if let Some(g) = gate_attachments(att, gates.images, gates.music, gates.video) {
            m.insert("attachment".into(), g);
        }
        if !gates.quotes {
            m.remove("quote");
            m.remove("quoteUri");
            m.remove("_misskey_quote");
        }
        if !gates.emoji {
            let tag = m.remove("tag");
            if let Some(s) = strip_emoji_tags(tag) {
                m.insert("tag".into(), s);
            }
            if let Some(Value::Object(attr)) = m.get_mut("attributedTo") {
                let at = attr.remove("tag");
                if let Some(s) = strip_emoji_tags(at) {
                    attr.insert("tag".into(), s);
                }
            }
        }
        let nid = m.get("id").and_then(Value::as_str).unwrap_or("");
        let st = reactions.get(nid).copied().unwrap_or_default();
        m.insert("shaer:liked".into(), json!(st.liked));
        m.insert("shaer:boosted".into(), json!(st.boosted));
    }
    notes
}

fn upstream_fail_reply(source_status: u16) -> Reply {
    if matches!(source_status, 401 | 403 | 404 | 410) {
        Reply::new()
            .status(StatusCode::NOT_FOUND)
            .cache_control("private, no-store")
            .json(&json!({ "error": "not shared by source", "sourceStatus": source_status }))
    } else {
        Reply::new()
            .status(StatusCode::BAD_GATEWAY)
            .cache_control("private, no-store")
            .json(&json!({ "error": "source unreachable" }))
    }
}

pub async fn thread(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/thread");
    let bearer = match require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403 { check_readonly: false }).await {
        Ok(b) => b,
        Err(r) => return r,
    };

    let object_uri = query_param(query.as_deref(), "object").unwrap_or_default();
    if !object_uri.starts_with("https://") {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "object must be an https URL" }))
            .finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let (raw_notes, found, source_status) = get_thread(&state, &base, &slug, &object_uri).await;
    if !found {
        return upstream_fail_reply(source_status).finish(&method, &headers);
    }

    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let obj_c = object_uri.clone();
    let res = state
        .db
        .run(move |conn| {
            let (_, gates, _) = capabilities_of(conn, &site_c, &sl);
            let (filtered, hidden) = if gates.external_threads {
                (raw_notes, 0)
            } else {
                filter_thread_to_circle(conn, &sl, raw_notes)
            };
            let items = gate_thread_notes(conn, &sl, filtered, gates);
            let id = format!("{base}/ap/users/{}/thread?object={}", js::encode_uri_component(&sl), js::encode_uri_component(&obj_c));
            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(id));
            doc.insert("type".into(), json!("OrderedCollection"));
            doc.insert("totalItems".into(), json!(items.len()));
            doc.insert("orderedItems".into(), Value::Array(items));
            if hidden > 0 {
                doc.insert("shaer:hiddenReplies".into(), json!(hidden));
            }
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

pub async fn object(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/object");
    let bearer = match require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403 { check_readonly: false }).await {
        Ok(b) => b,
        Err(r) => return r,
    };

    let uri = query_param(query.as_deref(), "uri").unwrap_or_default();
    if !uri.starts_with("https://") {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "uri must be an https URL" }))
            .finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let (note_opt, found, source_status) = get_object(&state, &base, &slug, &uri).await;
    let Some(note) = note_opt.filter(|_| found) else {
        return upstream_fail_reply(source_status).finish(&method, &headers);
    };

    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let res = state
        .db
        .run(move |conn| {
            let (_, gates, _) = capabilities_of(conn, &site_c, &sl);
            let gated = gate_thread_notes(conn, &sl, vec![note], gates).into_iter().next().unwrap_or(Value::Null);
            Ok(ap::send_ap(&gated, Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

pub async fn chain(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/chain");
    let bearer = match require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403 { check_readonly: false }).await {
        Ok(b) => b,
        Err(r) => return r,
    };

    let object_uri = query_param(query.as_deref(), "object").unwrap_or_default();
    if !object_uri.starts_with("https://") {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .json(&json!({ "error": "object must be an https URL" }))
            .finish(&method, &headers);
    }

    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let gates = match state
        .db
        .run(move |conn| {
            let (_, g, _) = capabilities_of(conn, &site_c, &sl);
            Ok(g)
        })
        .await
    {
        Ok(g) => g,
        Err(e) => return respond(&state, Err(e), &method, &headers),
    };

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let (raw_notes, found, source_status, hidden) = get_chain_filtered(&state, &base, &slug, &object_uri, 20, gates.external_threads).await;
    if !found {
        return upstream_fail_reply(source_status).finish(&method, &headers);
    }

    let sl = slug.clone();
    let obj_c = object_uri.clone();
    let res = state
        .db
        .run(move |conn| {
            let items = gate_thread_notes(conn, &sl, raw_notes, gates);
            let id = format!("{base}/ap/users/{}/chain?object={}", js::encode_uri_component(&sl), js::encode_uri_component(&obj_c));
            let mut doc = Map::new();
            doc.insert("@context".into(), CONTEXT.clone());
            doc.insert("id".into(), json!(id));
            doc.insert("type".into(), json!("OrderedCollection"));
            doc.insert("totalItems".into(), json!(items.len()));
            doc.insert("orderedItems".into(), Value::Array(items));
            if hidden > 0 {
                doc.insert("shaer:hiddenAncestors".into(), json!(hidden));
            }
            Ok(ap::send_ap(&Value::Object(doc), Some("private, no-store"), pap, true))
        })
        .await;
    respond(&state, res, &method, &headers)
}

// ── 11. POST /ap/users/:slug/actors/refresh ──────────────────────────────────

pub async fn actors_refresh(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/ap/users/{slug}/actors/refresh");
    if let Err(r) = require_auth(&state, &slug, &method, &path, &headers, AuthMode::Bearer401Empty).await {
        return r;
    }

    let uris: Vec<String> = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| v.get("actors").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let base = Origin::of(&state.cfg, &headers).base_url;
    let (requested, skipped) = refresh_actors_on_request(&state, &base, &slug, &uris, 50);
    Reply::new()
        .status(StatusCode::ACCEPTED)
        .json(&json!({ "requested": requested, "skipped": skipped }))
        .finish(&method, &headers)
}

// ── 12. POST|DELETE /ap/users/:slug/identityProofs ───────────────────────────

pub async fn identity_proofs_post(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/ap/users/{slug}/identityProofs");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: true },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let Ok(stmt) = serde_json::from_slice::<Value>(&body) else {
        return oauth::json_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_json", true).finish(&method, &headers);
    };
    let base = Origin::of(&state.cfg, &headers).base_url;
    let me = actor_id(&base, &slug);
    let subject = match identity_proof::check_statement(&stmt, &me) {
        Ok(s) => s,
        Err(err) => {
            return oauth::json_error(StatusCode::UNPROCESSABLE_ENTITY, err, true).finish(&method, &headers);
        }
    };

    let full_write = oauth::grants_of(bearer.scope.as_deref()).contains(&"write");
    let client_id = bearer.client_id.clone();
    let sl = slug.clone();
    let sub_c = subject.clone();
    let stmt_c = stmt.clone();
    let res = state
        .db
        .run(move |conn| {
            let existing_raw: Option<String> = conn
                .query_row("SELECT identity_proofs FROM sites WHERE slug = ?", [&sl], |r| r.get(0))
                .optional()?
                .flatten();
            let mut proofs = identity_proof::read_proofs(existing_raw.as_deref());
            let already_present = proofs
                .iter()
                .any(|p| p.get("subject").and_then(Value::as_str) == Some(sub_c.as_str()));

            if !full_write {
                let owner: Option<Option<String>> = conn
                    .query_row(
                        "SELECT client_id FROM identity_proof_clients WHERE slug = ? AND subject = ?",
                        params![sl, sub_c],
                        |r| r.get(0),
                    )
                    .optional()?;
                if already_present {
                    let matches_caller = owner
                        .flatten()
                        .as_deref()
                        .is_some_and(|o| client_id.as_deref() == Some(o));
                    if !matches_caller {
                        return Ok(Err(oauth::client_not_authorized(client_id.as_deref(), Some("write"))));
                    }
                }
            }

            proofs.retain(|p| p.get("subject").and_then(Value::as_str) != Some(sub_c.as_str()));
            proofs.push(stmt_c);
            let encoded = js::stringify(&Value::Array(proofs));
            conn.execute("UPDATE sites SET identity_proofs = ? WHERE slug = ?", params![encoded, sl])?;
            if let Some(ref cid) = client_id {
                conn.execute(
                    "INSERT INTO identity_proof_clients (slug, subject, client_id) VALUES (?,?,?)
                     ON CONFLICT(slug, subject) DO UPDATE SET client_id = excluded.client_id",
                    params![sl, sub_c, cid],
                )?;
            }
            Ok(Ok(!already_present))
        })
        .await;

    match res {
        Ok(Ok(is_new_subject)) => {
            if is_new_subject {
                let st = state.clone();
                let sl = slug.clone();
                let b = base.clone();
                tokio::spawn(async move {
                    crate::ap::publish::deliver_actor_update(&st, &b, &sl).await;
                });
            }
            Reply::new()
                .status(StatusCode::CREATED)
                .json(&json!({ "subject": subject, "alsoKnownAs": me }))
                .finish(&method, &headers)
        }
        Ok(Err(r)) => r.finish(&method, &headers),
        Err(e) => respond(&state, Err(e), &method, &headers),
    }
}

pub async fn identity_proofs_delete(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/identityProofs");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: true },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let subject = query_param(query.as_deref(), "subject").unwrap_or_default();
    if !subject.starts_with("did:key:") {
        return oauth::json_error(StatusCode::BAD_REQUEST, "missing_subject", true).finish(&method, &headers);
    }

    let full_write = oauth::grants_of(bearer.scope.as_deref()).contains(&"write");
    let client_id = bearer.client_id.clone();
    let sl = slug.clone();
    let sub_c = subject.clone();
    let res = state
        .db
        .run(move |conn| {
            let existing_raw: Option<String> = conn
                .query_row("SELECT identity_proofs FROM sites WHERE slug = ?", [&sl], |r| r.get(0))
                .optional()?
                .flatten();
            let mut proofs = identity_proof::read_proofs(existing_raw.as_deref());
            let before_len = proofs.len();
            let present = proofs
                .iter()
                .any(|p| p.get("subject").and_then(Value::as_str) == Some(sub_c.as_str()));
            if !present {
                return Ok(Err(oauth::json_error(StatusCode::NOT_FOUND, "not_found", true)));
            }
            if !full_write {
                let owner: Option<Option<String>> = conn
                    .query_row(
                        "SELECT client_id FROM identity_proof_clients WHERE slug = ? AND subject = ?",
                        params![sl, sub_c],
                        |r| r.get(0),
                    )
                    .optional()?;
                let matches_caller = owner
                    .flatten()
                    .as_deref()
                    .is_some_and(|o| client_id.as_deref() == Some(o));
                if !matches_caller {
                    return Ok(Err(oauth::client_not_authorized(client_id.as_deref(), Some("write"))));
                }
            }
            proofs.retain(|p| p.get("subject").and_then(Value::as_str) != Some(sub_c.as_str()));
            if proofs.len() < before_len {
                let encoded = js::stringify(&Value::Array(proofs));
                conn.execute("UPDATE sites SET identity_proofs = ? WHERE slug = ?", params![encoded, sl])?;
            }
            conn.execute("DELETE FROM identity_proof_clients WHERE slug = ? AND subject = ?", params![sl, sub_c])?;
            Ok(Ok(()))
        })
        .await;

    match res {
        Ok(Ok(())) => {
            let st = state.clone();
            let sl = slug.clone();
            let b = Origin::of(&state.cfg, &headers).base_url;
            tokio::spawn(async move {
                crate::ap::publish::deliver_actor_update(&st, &b, &sl).await;
            });
            Reply::new().status(StatusCode::NO_CONTENT).end().finish(&method, &headers)
        }
        Ok(Err(r)) => r.finish(&method, &headers),
        Err(e) => respond(&state, Err(e), &method, &headers),
    }
}

// ── 13. PUT|DELETE /door, GET|PUT /openDoors ─────────────────────────────────

pub async fn door_put(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/ap/users/{slug}/door");
    let bearer = match require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: true },
    )
    .await
    {
        Ok(b) => b,
        Err(r) => return r,
    };

    let now_ms = jiff::Timestamp::now().as_millisecond();
    if let Err(retry_after) = state.doors.allow_write(&slug, now_ms) {
        return Reply::new()
            .status(StatusCode::TOO_MANY_REQUESTS)
            .cache_control("no-store")
            .set(RETRY_AFTER, &retry_after.to_string())
            .json(&json!({ "error": "rate_limited" }))
            .finish(&method, &headers);
    }

    let Ok(doc) = serde_json::from_slice::<Value>(&body) else {
        return oauth::json_error(StatusCode::BAD_REQUEST, "invalid_json", true).finish(&method, &headers);
    };
    if !doc.is_object() {
        return oauth::json_error(StatusCode::BAD_REQUEST, "invalid_json", true).finish(&method, &headers);
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let durl = door_url(&base, &slug);
    let me = actor_id(&base, &slug);
    let keys = door_linked_keys(&bearer.site);
    if let Err(err) = check_door(&doc, &durl, &me, &keys) {
        return oauth::json_error(StatusCode::UNPROCESSABLE_ENTITY, err, true).finish(&method, &headers);
    }

    let raw_str = String::from_utf8_lossy(&body).into_owned();
    let opened = state.doors.set_own(&slug, raw_str, now_ms);
    if opened {
        let st = state.clone();
        let b = base.clone();
        let sl = slug.clone();
        tokio::spawn(async move {
            let _ = door_announce(&st, &b, &sl, true).await;
        });
    }
    Reply::new()
        .status(if opened { StatusCode::CREATED } else { StatusCode::OK })
        .cache_control("no-store")
        .json(&json!({ "id": durl, "open": true }))
        .finish(&method, &headers)
}

pub async fn door_delete(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let path = format!("/ap/users/{slug}/door");
    if let Err(r) = require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: true },
    )
    .await
    {
        return r;
    }

    if !state.doors.close_own(&slug) {
        return oauth::json_error(StatusCode::NOT_FOUND, "door_closed", true).finish(&method, &headers);
    }
    let st = state.clone();
    let b = Origin::of(&state.cfg, &headers).base_url;
    let sl = slug.clone();
    tokio::spawn(async move {
        let _ = door_announce(&st, &b, &sl, false).await;
    });
    Reply::new()
        .status(StatusCode::NO_CONTENT)
        .cache_control("no-store")
        .end()
        .finish(&method, &headers)
}

pub async fn open_doors_get(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let path = format!("/ap/users/{slug}/openDoors");
    if let Err(r) = require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: false },
    )
    .await
    {
        return r;
    }

    let q_str = query.as_deref();
    let since = query_param(q_str, "since");
    let wait_ms = query_param(q_str, "wait")
        .map(|w| (js::to_number(&w).clamp(0.0, 25.0) * 1000.0).round() as u64)
        .unwrap_or(0);
    if let Some(ref s) = since {
        let (cur, _changed) = door_watch_wait_for_change(&state.doors, &slug, s, wait_ms).await;
        if &cur == s {
            return Reply::new()
                .status(StatusCode::NOT_MODIFIED)
                .vary("Authorization")
                .cache_control("private, no-store")
                .end()
                .finish(&method, &headers);
        }
    }

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let st = state.clone();
    let sl = slug.clone();
    let res = state
        .db
        .run(move |conn| Ok(ap::send_ap(&door_watch_build_collection(conn, &st.doors, &base, &sl), Some("private, no-store"), pap, true)))
        .await;
    respond(&state, res, &method, &headers)
}

pub async fn open_doors_put(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = format!("/ap/users/{slug}/openDoors");
    if let Err(r) = require_auth(
        &state,
        &slug,
        &method,
        &path,
        &headers,
        AuthMode::Bearer401 { pending_outbox: false, check_readonly: true },
    )
    .await
    {
        return r;
    }

    let Ok(val) = serde_json::from_slice::<Value>(&body) else {
        return oauth::json_error(StatusCode::BAD_REQUEST, "invalid_json", true).finish(&method, &headers);
    };
    let Some(on) = val.get("shaer:followDoors").and_then(Value::as_bool) else {
        return oauth::json_error(StatusCode::BAD_REQUEST, "invalid_follow_doors", true).finish(&method, &headers);
    };

    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let sl = slug.clone();
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            conn.execute("UPDATE sites SET follow_doors = ? WHERE slug = ?", params![if on { 1 } else { 0 }, sl])?;
            if !on {
                st.doors.clear_doors(&sl);
            }
            Ok(ap::send_ap(&door_watch_build_collection(conn, &st.doors, &base, &sl), Some("private, no-store"), pap, true))
        })
        .await;

    let st_bg = state.clone();
    let b_bg = Origin::of(&state.cfg, &headers).base_url;
    let sl_bg = slug.clone();
    tokio::spawn(async move {
        door_watch_set_following(&st_bg, &b_bg, &sl_bg, on).await;
    });
    respond(&state, res, &method, &headers)
}

// ── 14. POST /ap/users/:slug/uploadMedia ─────────────────────────────────────

fn media_ext_for(mime: &str) -> Option<&'static str> {
    match mime.to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        "image/png" => Some(".png"),
        "image/webp" => Some(".webp"),
        "image/gif" => Some(".gif"),
        "audio/mpeg" | "audio/mp3" => Some(".mp3"),
        "audio/ogg" => Some(".ogg"),
        "audio/wav" | "audio/x-wav" => Some(".wav"),
        "audio/flac" | "audio/x-flac" => Some(".flac"),
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => Some(".m4a"),
        "audio/webm" => Some(".weba"),
        "video/mp4" => Some(".mp4"),
        "video/webm" => Some(".webm"),
        "video/quicktime" => Some(".mov"),
        _ => None,
    }
}

fn max_bytes_for(mime: &str) -> usize {
    if mime.starts_with("video/") {
        MAX_VIDEO_BYTES
    } else if mime.starts_with("audio/") {
        MAX_AUDIO_BYTES
    } else {
        MAX_PICTURE_BYTES
    }
}

/// Ruim ook bij een afgebroken upload het onvoltooide tijdelijke bestand op.
struct PendingUpload<'a>(&'a Path);

impl Drop for PendingUpload<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

async fn make_poster(file_path: &Path, mime: &str) -> Option<&'static str> {
    let fp = file_path.to_path_buf();
    if mime.starts_with("video/") {
        let ext = ".poster.jpg";
        let poster_path = format!("{}{ext}", fp.display());
        let ok = tokio::task::spawn_blocking(move || {
            Command::new("ffmpeg")
                .args([
                    "-y",
                    "-ss",
                    "0.5",
                    "-i",
                    &fp.to_string_lossy(),
                    "-vframes",
                    "1",
                    "-q:v",
                    "4",
                    &poster_path,
                ])
                .status()
                .is_ok_and(|s| s.success())
                && Path::new(&poster_path).exists()
        })
        .await
        .unwrap_or(false);
        return ok.then_some(ext);
    } else if mime.starts_with("audio/") {
        let ext = ".poster.png";
        let poster_path = format!("{}{ext}", fp.display());
        let ok = tokio::task::spawn_blocking(move || {
            Command::new("ffmpeg")
                .args([
                    "-y",
                    "-i",
                    &fp.to_string_lossy(),
                    "-filter_complex",
                    "showwavespic=s=640x160:colors=#383838",
                    "-frames:v",
                    "1",
                    &poster_path,
                ])
                .status()
                .is_ok_and(|s| s.success())
                && Path::new(&poster_path).exists()
        })
        .await
        .unwrap_or(false);
        return ok.then_some(ext);
    }
    None
}

pub async fn upload_media(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let path = format!("/ap/users/{slug}/uploadMedia");
    let bearer = match require_auth(&state, &slug, &method, &path, &headers, AuthMode::Forbidden403 { check_readonly: true }).await {
        Ok(b) => b,
        Err(r) => return r,
    };

    let sl = slug.clone();
    let site_c = bearer.site.clone();
    let gates = match state
        .db
        .run(move |conn| {
            let (_, g, _) = capabilities_of(conn, &site_c, &sl);
            Ok(g)
        })
        .await
    {
        Ok(g) => g,
        Err(e) => return respond(&state, Err(e), &method, &headers),
    };

    while let Ok(Some(mut field)) = multipart.next_field().await {
        if field.name() != Some("file") && field.file_name().is_none() {
            continue;
        }
        let mime = field.content_type().unwrap_or("").to_ascii_lowercase();
        let Some(ext) = media_ext_for(&mime) else {
            return oauth::json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type", true)
                .finish(&method, &headers);
        };
        if mime.starts_with("image/") && !gates.images {
            return oauth::json_error(StatusCode::FORBIDDEN, "gated_images", true).finish(&method, &headers);
        }
        if mime.starts_with("audio/") && !gates.music {
            return oauth::json_error(StatusCode::FORBIDDEN, "gated_music", true).finish(&method, &headers);
        }
        if mime.starts_with("video/") && !gates.video {
            return oauth::json_error(StatusCode::FORBIDDEN, "gated_video", true).finish(&method, &headers);
        }

        let max_bytes = max_bytes_for(&mime);
        let dir = state.cfg.reply_media_path.clone();
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let filename = format!("{now_ms}-{}{ext}", random::hex::<6>());
        let dest = dir.join(&filename);
        let tmp = dir.join(format!(".{filename}.uploading"));
        let io_error = |e: std::io::Error| {
            tracing::warn!("uploadMedia schrijf-fout: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, "upload_failed")
        };
        // Ook een video van honderden MiB blijft tijdens de upload op schijf.
        // Het definitieve pad verschijnt pas wanneer het hele bestand binnen is.
        let write_res: Result<(), (StatusCode, &'static str)> = async {
            tokio::fs::create_dir_all(&dir).await.map_err(io_error)?;
            let mut file = tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await.map_err(io_error)?;
            let _pending = PendingUpload(&tmp);
            let mut received = 0;
            while let Some(chunk) = field.chunk().await.map_err(|_| (StatusCode::BAD_REQUEST, "upload_failed"))? {
                if received + chunk.len() > max_bytes {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "file_too_large"));
                }
                received += chunk.len();
                file.write_all(&chunk).await.map_err(io_error)?;
            }
            file.flush().await.map_err(io_error)?;
            drop(file);
            // Wat er naast het beeld of geluid in zit -- de plek waar het
            // gemaakt is -- gaat eruit voordat het onder /media komt
            // (shaer-5la3). Lukt dat niet, dan bewaren we het niet.
            if !crate::media_privacy::strip_upload(&tmp, ext).await {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, crate::media_privacy::STRIP_FAILED));
            }
            tokio::fs::rename(&tmp, &dest).await.map_err(io_error)
        }.await;
        if let Err((status, error)) = write_res {
            return oauth::json_error(status, error, true).finish(&method, &headers);
        }

        let url = format!("/media/reply-media/{filename}");
        let poster = make_poster(&dest, &mime).await.map(|pe| format!("{url}{pe}"));
        if state.cfg.pap {
            let rel = format!("reply-media/{filename}");
            let uid = bearer.user.str("id").unwrap_or_default();
            let _ = state
                .db
                .run(move |conn| {
                    conn.execute(
                        "INSERT INTO pap_media_owners (path, user_id) VALUES (?, ?)",
                        params![rel, uid],
                    )?;
                    Ok(())
                })
                .await;
        }
        if mime.starts_with("video/") {
            crate::video_transcode::enqueue(&state.cfg, &dest).await;
        }
        let mut out = Map::new();
        out.insert("url".into(), json!(url));
        out.insert("mediaType".into(), json!(mime));
        if let Some(p) = poster {
            out.insert("poster".into(), json!(p));
        }
        return Reply::new()
            .status(StatusCode::CREATED)
            .cache_control("no-store")
            .json(&Value::Object(out))
            .finish(&method, &headers);
    }

    let _ = BTreeMap::<String, String>::new();
    oauth::json_error(StatusCode::BAD_REQUEST, "no_file", true).finish(&method, &headers)
}
