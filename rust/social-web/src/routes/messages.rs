//! Berichten (`/messages*`) en het desktopdashboard (`/news/preview*`),
//! uit `src/routes/posts.js` (stap 6, ronde 5c).

use std::collections::{HashMap, HashSet};

use axum::extract::{Extension, Request, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::Response;
use minijinja::Value as MjValue;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::news::{embeds_allowed_for, hub_connect_data, page_timeline};
use super::{query_param, read_body, respond};
use crate::ap::actor::derive_handle;
use crate::ap::c2s::ingest_outbox_activity;
use crate::ap::following::{list_connections, refresh_stale_displays_soon, webfinger_resolve};
use crate::ap::guardianship::{availability_statuses_for, list_guardians, offers_collection};
use crate::ap::note::note_audience;
use crate::ap::publish::{
    MentionPerson, ReplyAttachment, ReplyOutcome, ReplyParent, deliver_direct_note, deliver_reply, moved_lock,
};
use crate::ap::signers::is_blocked_any;
use crate::ap::timeline::safe_url_str;
use crate::ap::{actor_id, is_truthy, note_id};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::http::security::content_security_policy;
use crate::i18n;
use crate::live::{LiveEvents, dashboard_feed_topic, dashboard_revision, dashboard_revisions, live_event_seq, live_events};
use crate::messages::{
    dashboard_timeline, get_interaction_by_id, get_messages, get_sent_row, mark_message_thread_read,
    mark_notifications_seen, normalize_account_handle, notifications_seen_at, thread_key_map,
};
use crate::render::{render_page, render_page_extra, row_object};
use crate::row::JsRow;
use crate::session::Session;
use crate::settings;
use crate::sites;
use crate::{js, page_data};

const FEED_PAGE: usize = 72;
/// Wat het dashboard (/news/preview) per keer van Krant en Berichten laat zien.
/// Node bouwt er 72 tegelijk; met tientallen berichten en posts werd de pagina
/// zo 1 MB HTML en duurde elke wissel ernaartoe een halve seconde. Rust begint
/// met 24 en laadt de volgende 24 zodra de knop onderaan in beeld komt.
const DASHBOARD_PAGE: usize = 24;
/// Hoeveel van de nieuwste berichten een gesprek op het dashboard laat zien.
/// Lange gesprekken waren daarna het zwaarste deel van /news/preview: op dev
/// twee gesprekken van 75 en 40 berichten, samen 335 KB HTML. De oudere komen
/// bovenaan het gesprek met "Meer laden" (GET /messages?dashboard=1&thread=).
const DASHBOARD_THREAD_TAIL: usize = 12;

/// Alle waarden van een herhaalde queryparameter (`?full=a&full=b`), los. De
/// sleutels van gesprekken kunnen een komma bevatten, dus niet via query_param.
fn query_values(raw: Option<&str>, name: &str) -> Vec<String> {
    let Some(raw) = raw else { return Vec::new() };
    url::form_urlencoded::parse(raw.as_bytes())
        .filter(|(k, v)| k == name && !v.is_empty())
        .map(|(_, v)| v.into_owned())
        .collect()
}

/// Platte tekst van een bericht, alleen voor het zoekveld van Berichten.
fn search_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Welke gesprekken in Berichten op het dashboard hoe ver open staan.
#[derive(Default)]
struct ThreadView {
    /// Met "Meer laden" helemaal geopend: blijven heel.
    full: HashSet<String>,
    /// Open of al eens geopend (rust-navigation.js stuurt ze mee als
    /// `unfold`): hun nieuwste berichten. De rest staat ingeklapt.
    unfolded: HashSet<String>,
}

/// Kort de gesprekken op het dashboard in. Een ingeklapt gesprek toont alleen
/// zijn ongelezen ontvangen berichten (pages/messages, .is-collapsed), dus de
/// rest blijft weg tot de lezer het opent (`threadFolded`; rust-navigation.js
/// haalt ze dan op). Op dev was dat een derde van de HTML van het dashboard,
/// allemaal onzichtbaar. Een open gesprek houdt zijn nieuwste berichten, en
/// altijd het nieuwste ontvangen bericht: daar richt het antwoordveld zich op
/// (messages.js, conversationTarget). Ongelezen berichten blijven altijd. De
/// tekst van wat wegvalt gaat mee als `olderText`, zodat zoeken het gesprek
/// nog vindt.
fn shorten_threads(items: &mut [Value], view: &ThreadView, seen_at: i64) {
    let ts = |m: &Value| {
        m.get("created_at")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .and_then(js::db_date_parse)
            .map_or(0, |t| t.as_millisecond())
    };
    let sent = |m: &Value| m.get("type").and_then(Value::as_str) == Some("sent");
    for thread in items {
        let Some(to) = thread.as_object_mut() else { continue };
        if to.get("type").and_then(Value::as_str) != Some("thread") {
            continue;
        }
        let key = to.get("key").and_then(Value::as_str).unwrap_or("");
        if view.full.contains(key) {
            to.insert("threadFull".into(), Value::Bool(true));
            continue;
        }
        let folded = !view.unfolded.contains(key);
        let Some(Value::Array(msgs)) = to.get_mut("messages") else { continue };
        let unread = msgs
            .iter()
            .position(|m| !sent(m) && !m.get("readInThread").is_some_and(is_truthy) && ts(m) > seen_at);
        let start = if folded {
            unread.unwrap_or(msgs.len())
        } else {
            if msgs.len() <= DASHBOARD_THREAD_TAIL {
                continue;
            }
            let mut start = msgs.len() - DASHBOARD_THREAD_TAIL;
            if let Some(i) = msgs.iter().rposition(|m| !sent(m)) {
                start = start.min(i);
            }
            unread.map_or(start, |i| start.min(i))
        };
        if start == 0 {
            continue;
        }
        let text = msgs
            .drain(..start)
            .map(|m| {
                let who = m
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| m.get("handle").and_then(Value::as_str))
                    .unwrap_or("");
                format!("{who} {}", search_text(m.get("content").and_then(Value::as_str).unwrap_or("")))
            })
            .collect::<Vec<_>>()
            .join(" ");
        to.insert("olderCount".into(), json!(start));
        to.insert("olderText".into(), Value::String(text));
        if folded {
            to.insert("threadFolded".into(), Value::Bool(true));
        }
    }
}
const DASHBOARD_FILTERS: [&str; 7] = ["latest", "today", "yesterday", "likes", "video", "audio", "post"];

fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, headers).base_url)
}

fn load_site(conn: &Connection, site_ref: Option<&Value>) -> rusqlite::Result<Option<Value>> {
    let Some(sid) = site_ref.and_then(|s| s.get("id")).and_then(Value::as_str) else {
        return Ok(None);
    };
    conn.query_row("SELECT * FROM sites WHERE id = ?", [sid], row_object)
        .optional()
        .map(|o| o.map(Value::Object))
}

fn load_site_jsrow(conn: &Connection, site_ref: Option<&Value>) -> rusqlite::Result<Option<JsRow>> {
    let Some(sid) = site_ref.and_then(|s| s.get("id")).and_then(Value::as_str) else {
        return Ok(None);
    };
    conn.query_row("SELECT * FROM sites WHERE id = ?", [sid], JsRow::from_row).optional()
}

fn is_viewer(user: Option<&Value>) -> bool {
    user.and_then(|u| u.get("role")).and_then(Value::as_str) == Some("kijker")
}

fn is_fetch(headers: &HeaderMap) -> bool {
    headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("fetch"))
}

fn is_http(s: &str) -> bool {
    (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
}

fn message_return(dashboard: bool) -> &'static str {
    if dashboard { "/news/preview" } else { "/messages" }
}

fn contact_handle(person: &Value) -> String {
    let h = person
        .get("handle")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| derive_handle(person.get("actor_uri").and_then(Value::as_str).unwrap_or("")));
    format!("@{}", h.trim_start_matches('@'))
}

fn parse_attachments(raw: Option<&Value>) -> Vec<ReplyAttachment> {
    let Some(s) = raw.map(js::to_js_string) else { return Vec::new() };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&s) else { return Vec::new() };
    list.into_iter()
        .filter_map(|v| {
            let url = v.get("url").and_then(Value::as_str)?.to_owned();
            let media_type = v.get("mediaType").and_then(Value::as_str).unwrap_or("").to_owned();
            let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            Some(ReplyAttachment { url, media_type, name })
        })
        .collect()
}

fn parse_mentions(raw: Option<&Value>) -> Option<Vec<MentionPerson>> {
    let s = js::to_js_string(raw?);
    let Value::Array(list) = serde_json::from_str::<Value>(&s).ok()? else { return None };
    Some(
        list.into_iter()
            .filter_map(|item| {
                let uri = item.get("uri").and_then(Value::as_str)?.to_owned();
                let url = item.get("url").and_then(Value::as_str).unwrap_or(&uri).to_owned();
                let handle = item.get("handle").and_then(Value::as_str).unwrap_or("").to_owned();
                Some(MentionPerson { uri, url, handle })
            })
            .collect(),
    )
}

/// `dashboard`: None op de gewone Berichten-pagina (alles), Some op het
/// dashboard, met welke gesprekken daar hoe ver open staan.
fn inbox_page_data(
    conn: &Connection,
    base: &str,
    site: Option<&Value>,
    offset: usize,
    limit: usize,
    dashboard: Option<&ThreadView>,
) -> Value {
    let Some(site) = site else {
        return json!({
            "items": [],
            "hasMore": false,
            "nextOffset": offset + limit,
            "seenAt": 0,
        });
    };
    let slug = site.get("slug").and_then(Value::as_str).unwrap_or("");
    let embeds_ok = embeds_allowed_for(conn, Some(site));
    let mut page = get_messages(conn, base, slug, limit + 1, offset);
    if !embeds_ok {
        for item in &mut page {
            if let Some(obj) = item.as_object_mut() {
                if obj.contains_key("embed_json") {
                    obj.insert("embed_json".into(), Value::Null);
                }
                if let Some(Value::Array(msgs)) = obj.get_mut("messages") {
                    for m in msgs {
                        if let Some(mo) = m.as_object_mut()
                            && mo.contains_key("embed_json")
                        {
                            mo.insert("embed_json".into(), Value::Null);
                        }
                    }
                }
            }
        }
    }
    let has_more = page.len() > limit;
    let mut items: Vec<Value> = page.into_iter().take(limit).collect();
    let profiles: HashMap<String, Value> = list_connections(conn, slug, false)
        .into_iter()
        .filter_map(|p| {
            let uri = p.get("actor_uri").and_then(Value::as_str)?.to_owned();
            Some((uri, p))
        })
        .collect();
    for thread in &mut items {
        let Some(to) = thread.as_object_mut() else { continue };
        if to.get("type").and_then(Value::as_str) != Some("thread") {
            continue;
        }
        let people_len = to.get("people").and_then(Value::as_array).map_or(0, Vec::len);
        if people_len > 1 {
            continue;
        }
        let actor_uri = to.get("replyTo").and_then(|r| r.get("actorUri")).and_then(Value::as_str).unwrap_or("").to_owned();
        let Some(cached) = profiles.get(&actor_uri) else { continue };
        let person = to.get("people").and_then(Value::as_array).and_then(|a| a.first());
        let p_icon = person.and_then(|p| p.get("icon")).filter(|v| is_truthy(v));
        let p_handle = person.and_then(|p| p.get("handle")).filter(|v| is_truthy(v));
        if p_icon.is_some() && p_handle.is_some() {
            continue;
        }
        let p_name = person.and_then(|p| p.get("name")).filter(|v| is_truthy(v));
        to.insert(
            "contact".into(),
            json!({
                "name": p_name.or_else(|| cached.get("name")).cloned().unwrap_or(Value::Null),
                "handle": p_handle.or_else(|| cached.get("handle")).cloned().unwrap_or(Value::Null),
                "icon": p_icon.or_else(|| cached.get("icon")).cloned().unwrap_or(Value::Null),
            }),
        );
    }
    let seen_at = notifications_seen_at(conn, slug);
    if let Some(view) = dashboard {
        shorten_threads(&mut items, view, seen_at);
    }
    json!({
        "items": items,
        "hasMore": has_more,
        "nextOffset": offset + limit,
        "seenAt": seen_at,
    })
}

fn pending_guardian_offers(conn: &Connection, base: &str, site: Option<&Value>) -> Vec<Value> {
    let Some(slug) = site.and_then(|s| s.get("slug")).and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let me = actor_id(base, slug);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let col = offers_collection(conn, &format!("{me}/queues/offers"), slug, &me, now_ms);
    col.get("orderedItems")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|o| {
                    o.get("shaer:ward").and_then(Value::as_str) == Some(me.as_str())
                        && o.get("shaer:needsMyAccept").is_some_and(is_truthy)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn message_update(conn: &Connection, slug: &str, id: Option<&str>) -> Value {
    let sent = id.and_then(|oid| get_sent_row(conn, oid)).filter(|r| r.get("site_slug").and_then(Value::as_str) == Some(slug));
    let thread = sent.as_ref().and_then(|r| {
        let mut copy = r.clone();
        copy.insert("type".into(), json!("sent"));
        thread_key_map(&copy)
    });
    let message_id = sent.as_ref().and_then(|r| r.get("id")).cloned().unwrap_or(Value::Null);
    json!({
        "ok": true,
        "revision": dashboard_revision(conn, slug, "messages").unwrap_or(json!(0)),
        "thread": thread,
        "messageId": message_id,
    })
}

fn connect_page_data(conn: &Connection, cfg: &crate::config::Config, base: &str, site: Option<&Value>, dashboard: bool) -> Map<String, Value> {
    let slug = site.and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("");
    let guardians = if slug.is_empty() { Vec::new() } else { list_guardians(conn, slug) };
    let g_uris: Vec<String> = guardians.iter().map(|(u, _)| u.clone()).collect();
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let statuses = if slug.is_empty() {
        HashMap::new()
    } else {
        availability_statuses_for(conn, slug, &g_uris, now_ms)
    };
    let my_guardians: Vec<Value> = guardians
        .iter()
        .map(|(uri, handle_opt)| {
            let h = handle_opt
                .as_deref()
                .filter(|s| s.starts_with('@'))
                .map(str::to_owned)
                .unwrap_or_else(|| derive_handle(uri));
            let (avail, away_until) = statuses.get(uri).cloned().unwrap_or_else(|| ("active".to_owned(), None));
            json!({ "handle": h, "availability": avail, "awayUntil": away_until })
        })
        .collect();
    let connections = if slug.is_empty() { Vec::new() } else { list_connections(conn, slug, dashboard) };
    let mut reachable: Vec<Value> = connections
        .iter()
        .filter(|c| !c.get("unreachable").is_some_and(is_truthy))
        .cloned()
        .collect();
    let unreachable: Vec<Value> = connections
        .iter()
        .filter(|c| c.get("unreachable").is_some_and(is_truthy))
        .cloned()
        .collect();
    reachable.sort_by_key(|p| i32::from(p.get("status").and_then(Value::as_str) == Some("pending")));

    let follow_requests: Vec<Value> = if !slug.is_empty() && guardians.is_empty() {
        conn.prepare("SELECT * FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending' ORDER BY created_at DESC")
            .ok()
            .and_then(|mut st| st.query_map([slug], row_object).ok().map(|it| it.filter_map(Result::ok).map(Value::Object).collect()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let sent_follow_requests: Vec<Value> = if !slug.is_empty() {
        let vis = sites::pap_actor_visible(cfg.pap, "f.actor_uri");
        let sql = format!(
            "SELECT * FROM ap_following f WHERE slug = ? AND status = 'pending' AND follow_id IS NOT NULL AND {vis} ORDER BY created_at DESC"
        );
        conn.prepare(&sql)
            .ok()
            .and_then(|mut st| st.query_map([slug], row_object).ok().map(|it| it.filter_map(Result::ok).map(Value::Object).collect()))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let approve_followers = site.and_then(|s| s.get("approve_followers")).is_some_and(is_truthy);
    let hub = hub_connect_data(conn, cfg, base, site, !guardians.is_empty());
    let connect_form_attrs = if dashboard {
        r##"data-connect-post hx-boost="true" hx-target="#fd-contacts" hx-swap="outerHTML show:none""##
    } else {
        ""
    };
    let mut m = Map::new();
    m.insert("connections".into(), Value::Array(connections));
    m.insert("reachableConnections".into(), Value::Array(reachable));
    m.insert("unreachableConnections".into(), Value::Array(unreachable));
    m.insert("myGuardians".into(), Value::Array(my_guardians));
    m.insert("followRequests".into(), Value::Array(follow_requests));
    m.insert("sentFollowRequests".into(), Value::Array(sent_follow_requests));
    m.insert("approveFollowers".into(), json!(approve_followers));
    m.insert("hub".into(), hub);
    m.insert("connectPrefix".into(), json!(""));
    m.insert("connectSuffix".into(), json!(if dashboard { "?dashboard=1" } else { "" }));
    m.insert("connectFormAttrs".into(), json!(connect_form_attrs));
    m
}

// ── GET /messages ────────────────────────────────────────────────────────────

pub async fn messages_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let append = query_param(q, "append").as_deref() == Some("1");
    let dashboard = query_param(q, "dashboard").as_deref() == Some("1");
    let offset = query_param(q, "offset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let open_thread = query_param(q, "openThread").filter(|s| !s.is_empty());
    // Rust: "Meer laden" bovenaan een ingekort gesprek op het dashboard, of
    // met tail=1 de nieuwste berichten van een ingeklapt gesprek.
    let thread = query_values(q, "thread").into_iter().next().filter(|_| dashboard);
    let tail = query_param(q, "tail").as_deref() == Some("1");
    let msg_count = query_param(q, "messageCount").and_then(|s| s.parse::<usize>().ok());
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let base = base_url(&state, &page.headers);
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            if let Some(key) = thread {
                // Hetzelfde venster als de kolom zelf (messageCount), zodat
                // de volgende verversing hetzelfde gesprek laat zien.
                let limit = msg_count.map_or(DASHBOARD_PAGE, |c| c.clamp(DASHBOARD_PAGE, 1000));
                let view = ThreadView {
                    full: if tail { HashSet::new() } else { HashSet::from([key.clone()]) },
                    unfolded: HashSet::from([key.clone()]),
                };
                let inbox = inbox_page_data(conn, &base, site.as_ref(), 0, limit, Some(&view));
                let items: Vec<Value> = inbox["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|t| t.get("key").and_then(Value::as_str) == Some(key.as_str()))
                    .cloned()
                    .collect();
                if items.is_empty() {
                    return Ok(Reply::new().status(StatusCode::NOT_FOUND).content_type("text/plain; charset=utf-8").send("Not Found"));
                }
                // fragmentOnly: geen pcmsNav-trigger, anders zet de shell de
                // pagina opnieuw op (bodyklasse, chat terug naar onderen).
                let data = page_data! {
                    "items": items,
                    "seen": inbox["seenAt"].clone(),
                    "dashboard": true,
                    "privatePage": true,
                    "fragmentOnly": true,
                };
                return render_page(conn, &st, &p, StatusCode::OK, "partials/msg-thread-full", data);
            }
            let page_size = if dashboard { DASHBOARD_PAGE } else { FEED_PAGE };
            let folded = ThreadView::default();
            let inbox = inbox_page_data(conn, &base, site.as_ref(), offset, page_size, dashboard.then_some(&folded));
            if append {
                let data = page_data! {
                    "items": inbox["items"].clone(),
                    "hasMore": inbox["hasMore"].clone(),
                    "nextOffset": inbox["nextOffset"].clone(),
                    "seenAt": inbox["seenAt"].clone(),
                    "seen": inbox["seenAt"].clone(),
                    "moreBase": "",
                    "dashboard": dashboard,
                    "privatePage": true,
                };
                return render_page(conn, &st, &p, StatusCode::OK, "partials/messages-append", data);
            }
            if let Some(slug) = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str)
                && !is_viewer(p.user.as_ref())
                && success.as_deref() != Some("reply_sent")
            {
                mark_notifications_seen(conn, slug);
            }
            let offers = pending_guardian_offers(conn, &base, site.as_ref());
            let data = page_data! {
                "pageTitleKey": "msg.title",
                "bodyClass": "on-special",
                "pageJs": "messages reply-editor",
                "items": inbox["items"].clone(),
                "hasMore": inbox["hasMore"].clone(),
                "nextOffset": inbox["nextOffset"].clone(),
                "seenAt": inbox["seenAt"].clone(),
                "moreBase": "",
                "guardianOffers": offers,
                "openThread": open_thread,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/messages", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── POST /messages/read ──────────────────────────────────────────────────────

pub async fn messages_read(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let _ = state
        .db
        .run(move |conn| {
            if let Some(slug) = load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned)) {
                mark_notifications_seen(conn, &slug);
            }
            Ok(())
        })
        .await;
    let loc = format!("{}#berichten", message_return(dashboard));
    Reply::redirect(StatusCode::FOUND, &loc, &hdrs).finish(&method, &hdrs)
}

// ── POST /messages/guardianship ──────────────────────────────────────────────

pub async fn messages_guardianship(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let back = message_return(dashboard);
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let answer = match body.get("answer").and_then(Value::as_str) {
        Some("accept") => Some("Accept"),
        Some("reject") => Some("Reject"),
        _ => None,
    };
    let offer = body.get("offer").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let Some(answer) = answer.filter(|_| !offer.is_empty()) else {
        return Reply::redirect(StatusCode::FOUND, &format!("{back}?error=guardianship"), &hdrs).finish(&method, &hdrs);
    };
    let base = base_url(&state, &hdrs);
    let uid = page.user.as_ref().and_then(|u| u.get("id")).and_then(Value::as_str).map(str::to_owned);
    let loaded = state
        .db
        .run(move |conn| {
            let site = load_site_jsrow(conn, site_ref.as_ref())?;
            let user = match uid {
                Some(id) => conn.query_row("SELECT * FROM users WHERE id = ?", [id], JsRow::from_row).optional()?,
                None => None,
            };
            Ok((site, user))
        })
        .await
        .ok();
    if let Some((Some(site), Some(user))) = loaded {
        let act = json!({ "type": answer, "object": offer });
        let r = ingest_outbox_activity(&state, &base, &site, &user, &act).await;
        if r.status < 400 {
            let flag = if answer == "Accept" { "guardian_accepted" } else { "guardian_rejected" };
            return Reply::redirect(StatusCode::FOUND, &format!("{back}?success={flag}"), &hdrs).finish(&method, &hdrs);
        }
    }
    Reply::redirect(StatusCode::FOUND, &format!("{back}?error=guardianship"), &hdrs).finish(&method, &hdrs)
}

// ── POST /messages/quick-reply ───────────────────────────────────────────────

pub async fn messages_quick_reply(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let back = message_return(dashboard);
    let via_fetch = is_fetch(&hdrs);
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let fail = |reason: &str| {
        if via_fetch {
            json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": reason }), &method, &hdrs)
        } else {
            Reply::redirect(StatusCode::FOUND, &format!("{back}?error={reason}"), &hdrs).finish(&method, &hdrs)
        }
    };
    let to = body.get("to").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let text: String = body.get("text").map(js::to_js_string).unwrap_or_default().trim().chars().take(200).collect();
    if !is_http(&to) || text.is_empty() {
        return fail("quickreply");
    }
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let Some(slug) = slug else { return fail("quickreply") };
    let base = base_url(&state, &hdrs);
    let recipients = vec![to];
    let Some((id, _, _)) = deliver_direct_note(
        &state,
        &base,
        &slug,
        &recipients,
        &text,
        None,
        None,
        None,
        &[],
        false,
        true,
        None,
        None,
        None,
    )
    .await
    else {
        return fail("quickreply");
    };
    let sl_c = slug.clone();
    let id_c = id.clone();
    let update = state.db.run(move |conn| Ok(message_update(conn, &sl_c, Some(&id_c)))).await.unwrap_or_else(|_| json!({ "ok": true }));
    if via_fetch && dashboard {
        return json_reply(StatusCode::OK, update, &method, &hdrs);
    }
    let thread = update.get("thread").and_then(Value::as_str).unwrap_or("");
    let mut loc = back.to_owned();
    if !thread.is_empty() {
        loc.push_str(&format!("?openThread={}", js::encode_uri_component(thread)));
    }
    if dashboard {
        loc.push_str("#berichten");
    }
    if via_fetch {
        json_reply(StatusCode::OK, json!({ "ok": true, "location": loc }), &method, &hdrs)
    } else {
        Reply::redirect(StatusCode::FOUND, &loc, &hdrs).finish(&method, &hdrs)
    }
}

// ── POST /messages/reply ─────────────────────────────────────────────────────

enum ReplyTarget {
    Direct {
        recipients: Vec<String>,
        in_reply_to: Option<String>,
        read_through: Map<String, Value>,
    },
    PostReply {
        post_id: String,
        post_slug: Option<String>,
        parent: ReplyParent,
        visibility: Option<&'static str>,
        read_through: Map<String, Value>,
    },
}

fn message_reply_target(conn: &Connection, base: &str, site_id: &str, slug: &str, msg_type: &str, id: &str) -> Option<ReplyTarget> {
    let post_by_id = |pid: &str| -> Option<JsRow> {
        conn.query_row("SELECT id, slug, fan_only, ap_visibility FROM posts WHERE site_id = ? AND id = ?", params![site_id, pid], JsRow::from_row)
            .optional()
            .ok()
            .flatten()
    };
    match msg_type {
        "mention" => {
            let note = conn
                .query_row(
                    "SELECT id, actor_uri, actor_handle, object_uri, created_at FROM ap_mentions WHERE slug = ? AND object_uri = ?",
                    params![slug, id],
                    row_object,
                )
                .optional()
                .ok()
                .flatten()?;
            let actor_uri = note.get("actor_uri").and_then(Value::as_str)?.to_owned();
            let obj_uri = note.get("object_uri").and_then(Value::as_str)?.to_owned();
            let mut rt = Map::new();
            rt.insert("type".into(), json!("mention"));
            rt.insert("mentionId".into(), note.get("id").cloned().unwrap_or(Value::Null));
            rt.insert("handle".into(), note.get("actor_handle").cloned().unwrap_or(Value::Null));
            rt.insert("actorUri".into(), json!(actor_uri));
            rt.insert("created_at".into(), note.get("created_at").cloned().unwrap_or(Value::Null));
            Some(ReplyTarget::Direct { recipients: vec![actor_uri], in_reply_to: Some(obj_uri), read_through: rt })
        }
        "reply" => {
            let iid = id.parse::<i64>().ok()?;
            let parent = get_interaction_by_id(conn, iid)?;
            if parent.get("kind").and_then(Value::as_str) != Some("reply") {
                return None;
            }
            let obj_uri = parent.get("object_uri").and_then(Value::as_str).filter(|s| !s.is_empty())?.to_owned();
            let pid = parent.get("post_id").and_then(Value::as_str)?;
            let post = post_by_id(pid)?;
            let post_slug = post.str("slug").unwrap_or_default();
            let actor_uri = parent.get("actor_uri").and_then(Value::as_str).unwrap_or("").to_owned();
            let mut rt = Map::new();
            rt.insert("type".into(), json!("reply"));
            rt.insert("interactionId".into(), parent.get("id").cloned().unwrap_or(Value::Null));
            rt.insert("post_slug".into(), json!(post_slug));
            rt.insert("created_at".into(), parent.get("created_at").cloned().unwrap_or(Value::Null));
            let vis = parent.get("visibility").and_then(Value::as_str).unwrap_or("");
            if matches!(vis, "followers" | "direct" | "onbekend") || post.str("ap_visibility").as_deref() == Some("direct") {
                return Some(ReplyTarget::Direct { recipients: vec![actor_uri], in_reply_to: Some(obj_uri), read_through: rt });
            }
            let aud = if note_audience(&post) == "followers" { Some("friends") } else { None };
            Some(ReplyTarget::PostReply {
                post_id: post.str("id").unwrap_or_default(),
                post_slug: Some(post_slug),
                parent: ReplyParent {
                    object_uri: obj_uri,
                    actor_uri,
                    actor_handle: parent.get("actor_handle").and_then(Value::as_str).unwrap_or("").to_owned(),
                    actor_url: parent.get("actor_url").and_then(Value::as_str).map(str::to_owned),
                    thread_inboxes: Vec::new(),
                },
                visibility: aud,
                read_through: rt,
            })
        }
        "sent" => {
            let row = get_sent_row(conn, id)?;
            if row.get("site_slug").and_then(Value::as_str) != Some(slug) {
                return None;
            }
            let irt = note_id(base, row.get("id").and_then(Value::as_str).unwrap_or(""));
            let post = row.get("post_id").and_then(Value::as_str).filter(|s| !s.is_empty()).and_then(post_by_id);
            let mut rt = row.clone();
            rt.insert("type".into(), json!("sent"));
            let r_vis = row.get("visibility").and_then(Value::as_str).unwrap_or("");
            if r_vis == "direct" || post.as_ref().and_then(|p| p.str("ap_visibility")).as_deref() == Some("direct") {
                let mut recipients: Vec<String> = row
                    .get("to_actors")
                    .and_then(Value::as_str)
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                if recipients.is_empty()
                    && let Some(ta) = row.get("to_actor").and_then(Value::as_str).filter(|s| !s.is_empty())
                {
                    recipients.push(ta.to_owned());
                }
                return Some(ReplyTarget::Direct { recipients, in_reply_to: Some(irt), read_through: rt });
            }
            let friends = r_vis == "friends" || post.as_ref().is_some_and(|p| note_audience(p) == "followers");
            Some(ReplyTarget::PostReply {
                post_id: post.as_ref().and_then(|p| p.str("id")).unwrap_or_default(),
                post_slug: post.as_ref().and_then(|p| p.str("slug")),
                parent: ReplyParent {
                    object_uri: irt,
                    actor_uri: row.get("to_actor").and_then(Value::as_str).unwrap_or("").to_owned(),
                    actor_handle: row.get("to_handle").and_then(Value::as_str).unwrap_or("").to_owned(),
                    actor_url: None,
                    thread_inboxes: Vec::new(),
                },
                visibility: if friends { Some("friends") } else { None },
                read_through: rt,
            })
        }
        _ => None,
    }
}

async fn resolve_message_recipient(state: &AppState, slug: &str, input: &str, selected_actor: &str) -> Option<(String, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 320 {
        return None;
    }
    let key = trimmed.trim_start_matches('@').to_ascii_lowercase();
    let sl_c = slug.to_owned();
    let sel_c = selected_actor.to_owned();
    let matches: Vec<(String, String)> = state
        .db
        .run(move |conn| {
            Ok(list_connections(conn, &sl_c, false)
                .into_iter()
                .filter_map(|p| {
                    let h = contact_handle(&p);
                    if h.trim_start_matches('@').to_ascii_lowercase() != key {
                        return None;
                    }
                    let uri = p.get("actor_uri").and_then(Value::as_str)?.to_owned();
                    if !sel_c.is_empty() && uri != sel_c {
                        return None;
                    }
                    Some((uri, h))
                })
                .collect())
        })
        .await
        .unwrap_or_default();
    if matches.len() == 1 {
        return matches.into_iter().next();
    }
    if !selected_actor.is_empty() || matches.len() > 1 {
        return None;
    }
    let handle = normalize_account_handle(trimmed)?;
    let uri = webfinger_resolve(&state.cfg, &handle).await?;
    Some((uri, handle))
}

pub async fn messages_reply(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let back = message_return(dashboard);
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let site_opt = state.db.run(move |conn| load_site(conn, site_ref.as_ref())).await.ok().flatten();
    let Some(site) = site_opt else {
        return Reply::new().status(StatusCode::NOT_FOUND).content_type("text/plain; charset=utf-8").send("Site required").finish(&method, &hdrs);
    };
    let site_id = site.get("id").map(js::to_js_string).unwrap_or_default();
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let msg_type = body.get("message_type").map(js::to_js_string).unwrap_or_default();
    let msg_id = body.get("message_id").map(js::to_js_string).unwrap_or_default();
    let addressed = !msg_type.is_empty() || !msg_id.is_empty();
    let compose = body.contains_key("recipient");
    let want_json = (addressed || compose) && is_fetch(&hdrs);
    let fail = |err: &str| {
        if want_json {
            json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": err }), &method, &hdrs)
        } else {
            Reply::redirect(StatusCode::FOUND, &format!("{back}?error={err}"), &hdrs).finish(&method, &hdrs)
        }
    };

    let text = body.get("text").map(js::to_js_string).unwrap_or_default();
    let html = body.get("content").map(js::to_js_string).unwrap_or_default();
    let html_opt = (!html.is_empty()).then_some(html.as_str());
    let language = body.get("language").map(js::to_js_string).unwrap_or_default();
    let lang_opt = (!language.is_empty()).then_some(language.as_str());
    let attachments = parse_attachments(body.get("attachments"));
    let mentions = parse_mentions(body.get("mentions"));
    if text.trim().is_empty() && html.trim().is_empty() && attachments.is_empty() {
        return fail("reply_empty");
    }
    if (addressed || compose) && moved_lock(site.get("moved_to").and_then(Value::as_str)).is_some() {
        return fail("reply_failed");
    }

    let base = base_url(&state, &hdrs);
    let interaction_id = body.get("interaction_id").map(js::to_js_string).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let post_slug = body.get("post_slug").map(js::to_js_string).unwrap_or_default();
    let to_actor = body.get("to").map(js::to_js_string).unwrap_or_default();

    let (saved_id, read_through): (String, Option<Map<String, Value>>) = if addressed {
        let b_c = base.clone();
        let sid_c = site_id.clone();
        let sl_c = slug.clone();
        let mt_c = msg_type.clone();
        let mi_c = msg_id.clone();
        let Some(target) = state.db.run(move |conn| Ok(message_reply_target(conn, &b_c, &sid_c, &sl_c, &mt_c, &mi_c))).await.ok().flatten() else {
            return fail("reply_target");
        };
        match target {
            ReplyTarget::Direct { recipients, in_reply_to, read_through } => {
                let Some((id, _, _)) = deliver_direct_note(
                    &state,
                    &base,
                    &slug,
                    &recipients,
                    &text,
                    html_opt,
                    lang_opt,
                    in_reply_to.as_deref(),
                    &attachments,
                    false,
                    false,
                    None,
                    None,
                    None,
                )
                .await
                else {
                    return fail("reply_failed");
                };
                (id, Some(read_through))
            }
            ReplyTarget::PostReply { post_id, post_slug, parent, visibility, read_through } => {
                match deliver_reply(
                    &state,
                    &base,
                    &slug,
                    &post_id,
                    post_slug.as_deref(),
                    &parent,
                    &text,
                    html_opt,
                    lang_opt,
                    &attachments,
                    mentions.as_deref(),
                    visibility,
                    None,
                )
                .await
                {
                    ReplyOutcome::Sent { id, .. } | ReplyOutcome::Duplicate { id } => (id, Some(read_through)),
                    _ => return fail("reply_failed"),
                }
            }
        }
    } else if compose {
        let rec_input = body.get("recipient").map(js::to_js_string).unwrap_or_default();
        let Some((uri, _handle)) = resolve_message_recipient(&state, &slug, &rec_input, &to_actor).await else {
            return fail("reply_target");
        };
        let uri_c = uri.clone();
        if state.db.run(move |conn| Ok(is_blocked_any(conn, &uri_c))).await.unwrap_or(false) {
            return fail("reply_target");
        }
        let recipients = vec![uri];
        let Some((id, _, _)) = deliver_direct_note(
            &state,
            &base,
            &slug,
            &recipients,
            &text,
            html_opt,
            lang_opt,
            None,
            &attachments,
            false,
            false,
            None,
            None,
            None,
        )
        .await
        else {
            return fail("reply_failed");
        };
        (id, None)
    } else if interaction_id > 0 && !post_slug.is_empty() {
        let sid_c = site_id.clone();
        let ps_c = post_slug.clone();
        let found = state
            .db
            .run(move |conn| {
                let post = conn
                    .query_row("SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?", params![sid_c, ps_c], row_object)
                    .optional()?;
                let parent = get_interaction_by_id(conn, interaction_id);
                Ok((post, parent))
            })
            .await
            .ok();
        let Some((Some(post), Some(parent))) = found else { return fail("reply_target") };
        if parent.get("post_id") != post.get("id") {
            return fail("reply_target");
        }
        let rp = ReplyParent {
            object_uri: parent.get("object_uri").and_then(Value::as_str).unwrap_or("").to_owned(),
            actor_uri: parent.get("actor_uri").and_then(Value::as_str).unwrap_or("").to_owned(),
            actor_handle: parent.get("actor_handle").and_then(Value::as_str).unwrap_or("").to_owned(),
            actor_url: parent.get("actor_url").and_then(Value::as_str).map(str::to_owned),
            thread_inboxes: Vec::new(),
        };
        let pid = post.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let pslug = post.get("slug").and_then(Value::as_str).unwrap_or("").to_owned();
        let mut rt = Map::new();
        rt.insert("type".into(), parent.get("kind").cloned().unwrap_or(Value::Null));
        rt.insert("interactionId".into(), parent.get("id").cloned().unwrap_or(Value::Null));
        rt.insert("post_slug".into(), json!(pslug));
        rt.insert("created_at".into(), parent.get("created_at").cloned().unwrap_or(Value::Null));
        match deliver_reply(
            &state,
            &base,
            &slug,
            &pid,
            Some(&pslug),
            &rp,
            &text,
            html_opt,
            lang_opt,
            &attachments,
            mentions.as_deref(),
            None,
            None,
        )
        .await
        {
            ReplyOutcome::Sent { id, .. } | ReplyOutcome::Duplicate { id } => (id, Some(rt)),
            _ => return fail("reply_failed"),
        }
    } else if is_http(&to_actor) {
        let recipients = vec![to_actor];
        let Some((id, _, _)) = deliver_direct_note(
            &state,
            &base,
            &slug,
            &recipients,
            &text,
            html_opt,
            lang_opt,
            None,
            &attachments,
            false,
            false,
            None,
            None,
            None,
        )
        .await
        else {
            return fail("reply_failed");
        };
        (id, None)
    } else {
        return fail("reply_target");
    };

    let sl_f = slug.clone();
    let id_f = saved_id.clone();
    let update = state
        .db
        .run(move |conn| {
            if let Some(rt) = read_through {
                mark_message_thread_read(conn, &sl_f, &rt);
            }
            Ok(message_update(conn, &sl_f, Some(&id_f)))
        })
        .await
        .unwrap_or_else(|_| json!({ "ok": true }));
    if want_json {
        return json_reply(StatusCode::OK, if dashboard { update } else { json!({ "ok": true }) }, &method, &hdrs);
    }
    let mut loc = format!("{back}?success=reply_sent");
    if let Some(th) = update.get("thread").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        loc.push_str(&format!("&openThread={}", js::encode_uri_component(th)));
    }
    if dashboard {
        loc.push_str("#berichten");
    }
    Reply::redirect(StatusCode::FOUND, &loc, &hdrs).finish(&method, &hdrs)
}

// ── GET /news/preview/revisions ──────────────────────────────────────────────

pub async fn preview_revisions(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    // `Number(req.query.since)`: zonder since is er nog geen beginpunt, dus
    // alleen de cursor en geen achterstand (shaer-1lt4).
    let since = query_param(parts.uri.query(), "since").map_or(f64::NAN, |s| js::to_number(&s));
    let since = (since.fract() == 0.0 && since.abs() <= 9_007_199_254_740_991.0 && since >= 0.0).then_some(since as i64);
    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let Some(slug) = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str) else {
                return Ok(None);
            };
            let feed = match since {
                Some(n) => live_events(conn, &dashboard_feed_topic(slug), n)?,
                None => LiveEvents { seq: live_event_seq(conn)?, events: Vec::new(), overflow: false },
            };
            let mut out = match dashboard_revisions(conn, slug)? {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            out.insert("seq".into(), Value::from(feed.seq));
            out.insert("events".into(), Value::Array(feed.events));
            if feed.overflow {
                out.insert("overflow".into(), Value::Bool(true));
            }
            Ok(Some(Value::Object(out)))
        })
        .await;
    match res {
        Ok(Some(revs)) => Reply::new().cache_control("private, no-store").json(&revs).finish(&method, &hdrs),
        Ok(None) => Reply::new().status(StatusCode::NOT_FOUND).content_type("text/plain; charset=utf-8").send("Not Found").finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

// ── GET /news/preview ────────────────────────────────────────────────────────

pub async fn preview_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let qs = parts.uri.query();
    if query_param(qs, "hub").as_deref() == Some("1") {
        let hb = query_param(qs, "hubBefore")
            .filter(|s| !s.is_empty() && s.len() <= 18 && s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0'));
        let dest = match hb {
            Some(b) => format!("/hub?hubBefore={}", js::encode_uri_component(&b)),
            None => "/hub".to_owned(),
        };
        return Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs);
    }

    let filter_raw = query_param(qs, "filter").unwrap_or_default();
    let filter = if DASHBOARD_FILTERS.contains(&filter_raw.as_str()) { filter_raw } else { "latest".to_owned() };
    let q: String = query_param(qs, "q").unwrap_or_default().trim().chars().take(250).collect();
    let actor: String = query_param(qs, "actor").unwrap_or_default().chars().take(2048).collect();
    let offset = query_param(qs, "offset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let layout = query_param(qs, "layout").unwrap_or_default();
    let panel = query_param(qs, "panel").unwrap_or_default();
    let success_q = query_param(qs, "success").filter(|s| !s.is_empty());
    let error_q = query_param(qs, "error").filter(|s| !s.is_empty());
    let open_thread = query_param(qs, "openThread").filter(|s| !s.is_empty());
    let msg_count = query_param(qs, "messageCount").and_then(|s| s.parse::<usize>().ok());
    // Rust: gesprekken die de lezer met "Meer laden" helemaal opende, en die
    // open staan of al eens openstonden (zie shorten_threads).
    let mut thread_view = ThreadView {
        full: query_values(qs, "full").into_iter().collect(),
        unfolded: query_values(qs, "unfold").into_iter().collect(),
    };
    thread_view.unfolded.extend(open_thread.clone());
    let is_hx = hdrs.get("hx-request").and_then(|v| v.to_str().ok()) == Some("true");
    let target = hdrs.get("hx-target").and_then(|v| v.to_str().ok()).unwrap_or("");
    let dashboard_append = is_hx && target == "tl-feed" && query_param(qs, "append").as_deref() == Some("1");
    let pane = if is_hx {
        match target {
            "fd-contacts" => "contacts",
            "reader-feed" => "feed",
            "tl-feed" if dashboard_append => "feed",
            "fd-message-pane" => "messages",
            _ => "",
        }
    } else {
        ""
    };
    let dashboard_url = "/news/preview".to_owned();
    let build_feed_url = |filter_v: &str, q_v: &str, actor_v: &str, offset_v: Option<usize>, layout_v: &str| {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        if !layout_v.is_empty() {
            ser.append_pair("layout", layout_v);
        }
        if !filter_v.is_empty() && filter_v != "latest" {
            ser.append_pair("filter", filter_v);
        }
        if !q_v.is_empty() {
            ser.append_pair("q", q_v);
        }
        if !actor_v.is_empty() {
            ser.append_pair("actor", actor_v);
        }
        if let Some(off) = offset_v
            && off > 0
        {
            ser.append_pair("offset", &off.to_string());
        }
        let encoded = ser.finish();
        if encoded.is_empty() { dashboard_url.clone() } else { format!("{dashboard_url}?{encoded}") }
    };

    let post_url = build_feed_url(&filter, &q, &actor, None, &layout);
    let lang = i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let base = base_url(&state, &hdrs);
    let nonce = page.nonce.clone();
    let pap = state.cfg.pap;
    let st = state.clone();
    let p = page.clone();

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("").to_owned();
            let revisions = if slug.is_empty() {
                json!({ "contacts": 0, "feed": 0, "messages": 0 })
            } else {
                dashboard_revisions(conn, &slug)?
            };
            let moved_to = moved_lock(site.as_ref().and_then(|s| s.get("moved_to")).and_then(Value::as_str));
            let connect_panel = panel == "connect";
            let mut common = page_data! {
                "dashboard": true,
                "dashboardAppend": dashboard_append,
                "privatePage": true,
                "filter": filter.clone(),
                "q": q.clone(),
                "actor": actor.clone(),
                "offset": offset,
                "pageSize": DASHBOARD_PAGE,
                "dashboardUrl": dashboard_url,
                "previewLayout": layout.clone(),
                "moreBase": "",
                "revisions": revisions,
                "success": Value::Null,
                "error": Value::Null,
                "movedTo": moved_to,
            };

            let mut loaded_connections: Option<Vec<Value>> = None;
            if pane.is_empty() || pane == "contacts" {
                let cdata = connect_page_data(conn, &st.cfg, &base, site.as_ref(), true);
                if let Some(Value::Array(arr)) = cdata.get("connections") {
                    loaded_connections = Some(arr.clone());
                }
                for (k, v) in cdata {
                    common.insert(k, v);
                }
                common.insert("connectSuccess".into(), if connect_panel { success_q.clone().map_or(Value::Null, Value::String) } else { Value::Null });
                common.insert("connectError".into(), if connect_panel { error_q.clone().map_or(Value::Null, Value::String) } else { Value::Null });
            }

            let mut csp_origins = std::collections::BTreeSet::new();
            if pane.is_empty() || pane == "feed" {
                let contact = if !slug.is_empty() && !actor.is_empty() {
                    let list = loaded_connections.unwrap_or_else(|| list_connections(conn, &slug, true));
                    list.into_iter().find(|person| person.get("actor_uri").and_then(Value::as_str) == Some(actor.as_str()))
                } else {
                    None
                };
                let tz = settings::get(conn, "timezone", "")?;
                let rows = if slug.is_empty() {
                    Vec::new()
                } else {
                    dashboard_timeline(conn, pap, &slug, &filter, &q, &actor, offset, DASHBOARD_PAGE + 1, &tz)
                };
                let (timeline, has_more, origins) = page_timeline(conn, site.as_ref(), rows, lang, "", &post_url, DASHBOARD_PAGE);
                csp_origins = origins;
                if !actor.is_empty() {
                    let post = timeline.iter().find(|r| r.get("author_uri").and_then(Value::as_str) == Some(actor.as_str()));
                    if contact.is_some() || post.is_some() {
                        let handle = if let Some(ref c) = contact {
                            contact_handle(c)
                        } else {
                            post.and_then(|r| r.get("author_handle").and_then(Value::as_str))
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| derive_handle(&actor))
                        };
                        let name = contact
                            .as_ref()
                            .and_then(|c| c.get("name").and_then(Value::as_str))
                            .filter(|s| !s.is_empty())
                            .or_else(|| post.and_then(|r| r.get("author_name").and_then(Value::as_str)).filter(|s| !s.is_empty()))
                            .unwrap_or(&handle);
                        let icon = contact
                            .as_ref()
                            .and_then(|c| c.get("icon"))
                            .filter(|v| is_truthy(v))
                            .or_else(|| post.and_then(|r| r.get("author_icon")).filter(|v| is_truthy(v)))
                            .cloned()
                            .unwrap_or(Value::Null);
                        let url_src = contact
                            .as_ref()
                            .and_then(|c| c.get("url").and_then(Value::as_str))
                            .filter(|s| !s.is_empty())
                            .or_else(|| post.and_then(|r| r.get("author_url").and_then(Value::as_str)).filter(|s| !s.is_empty()))
                            .unwrap_or(&actor);
                        common.insert(
                            "selectedActor".into(),
                            json!({
                                "handle": handle,
                                "name": name,
                                "icon": icon,
                                "url": safe_url_str(url_src).unwrap_or_default(),
                            }),
                        );
                    }
                }
                common.insert("timeline".into(), Value::Array(timeline));
                common.insert("hasMore".into(), json!(has_more));
                common.insert("nextOffset".into(), json!(offset + DASHBOARD_PAGE));
            }

            if pane.is_empty() || pane == "messages" {
                let limit = if !pane.is_empty() {
                    msg_count.map(|c| c.clamp(DASHBOARD_PAGE, 1000)).unwrap_or(DASHBOARD_PAGE)
                } else {
                    DASHBOARD_PAGE
                };
                common.insert("inbox".into(), inbox_page_data(conn, &base, site.as_ref(), 0, limit, Some(&thread_view)));
                common.insert("guardianOffers".into(), Value::Array(pending_guardian_offers(conn, &base, site.as_ref())));
                common.insert("openThread".into(), open_thread.clone().map_or(Value::Null, Value::String));
                let show_msg_fb = pane.is_empty() && !connect_panel;
                common.insert("messageSuccess".into(), if show_msg_fb { success_q.clone().map_or(Value::Null, Value::String) } else { Value::Null });
                common.insert("messageError".into(), if show_msg_fb { error_q.clone().map_or(Value::Null, Value::String) } else { Value::Null });
            }

            let filter_c = filter.clone();
            let q_c = q.clone();
            let actor_c = actor.clone();
            let layout_c = layout.clone();
            let feed_url_fn = MjValue::from_function(move |changes: Option<MjValue>| -> String {
                let mut f = filter_c.clone();
                let mut qv = q_c.clone();
                let mut av = actor_c.clone();
                let mut off: Option<usize> = None;
                if let Some(ch) = changes
                    && let Ok(keys) = ch.try_iter()
                {
                    for k in keys {
                        let ks = k.as_str().unwrap_or("");
                        let val = ch.get_item(&k).ok().unwrap_or_default();
                        let vs = if val.is_none() || val.is_undefined() { String::new() } else { val.to_string() };
                        match ks {
                            "filter" => f = vs,
                            "q" => qv = vs,
                            "actor" => av = vs,
                            "offset" => off = vs.parse::<usize>().ok(),
                            _ => {}
                        }
                    }
                }
                let mut ser = url::form_urlencoded::Serializer::new(String::new());
                if !layout_c.is_empty() {
                    ser.append_pair("layout", &layout_c);
                }
                if !f.is_empty() && f != "latest" {
                    ser.append_pair("filter", &f);
                }
                if !qv.is_empty() {
                    ser.append_pair("q", &qv);
                }
                if !av.is_empty() {
                    ser.append_pair("actor", &av);
                }
                if let Some(o) = off
                    && o > 0
                {
                    ser.append_pair("offset", &o.to_string());
                }
                let encoded = ser.finish();
                if encoded.is_empty() { "/news/preview".to_owned() } else { format!("/news/preview?{encoded}") }
            });
            let extra = vec![("feedUrl".to_owned(), feed_url_fn)];

            let mut reply = if !pane.is_empty() {
                let view = match pane {
                    "contacts" => "partials/dashboard-contacts",
                    "feed" => "pages/news",
                    _ => "partials/dashboard-messages",
                };
                common.insert("fragmentOnly".into(), json!(true));
                common.insert("messageBellOob".into(), json!(pane == "messages"));
                let mut r = render_page_extra(conn, &st, &p, StatusCode::OK, view, common, extra)?;
                r = r.set(HeaderName::from_static("x-klonkt-pane"), pane);
                r
            } else {
                if !slug.is_empty() {
                    refresh_stale_displays_soon(&st, &base, &slug);
                }
                let section = if connect_panel {
                    "connect"
                } else if open_thread.is_some() {
                    "berichten"
                } else {
                    "krant"
                };
                common.insert("pageTitleKey".into(), json!("tl.title"));
                common.insert("bodyClass".into(), json!("on-special on-fedi-desktop"));
                common.insert("dashboardSection".into(), json!(section));
                common.insert("pageJs".into(), json!("news messages reply-editor feed-photos fediverse-dashboard"));
                render_page_extra(conn, &st, &p, StatusCode::OK, "previews/fediverse-desktop", common, extra)?
            };
            reply = reply.set(HeaderName::from_static("x-robots-tag"), "noindex, nofollow");
            if !csp_origins.is_empty() {
                let extra_csp = csp_origins.into_iter().collect::<Vec<_>>().join(" ");
                let csp = content_security_policy(&nonce);
                static FRAME_RE: std::sync::LazyLock<regex::Regex> =
                    std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)frame-src ([^;]*)").unwrap());
                let updated = FRAME_RE.replace(&csp, |caps: &regex::Captures<'_>| format!("frame-src {} {extra_csp}", &caps[1]));
                reply = reply.set(HeaderName::from_static("content-security-policy"), &updated);
            }
            let _ = (CACHE_CONTROL, HashSet::<String>::new());
            Ok(reply)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}
