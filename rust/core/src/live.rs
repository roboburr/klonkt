//! Live revisies en WebSocket-verbindingen (`services/LiveState.js` en
//! `services/LiveSocket.js`): `GET /ws/views?view=<topic>&site=<slug>`.
//!
//! De triggers op `live_revisions` lopen al in SQLite (`schema.sql`). Deze module
//! levert het actuele revisiegetal (of `{ contacts, feed, messages }` voor het
//! fediverse-dashboard) en de WebSocket-upgrade op `/ws/views` met Origin- en
//! sessie-controle.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use axum::extract::{Extension, RawQuery, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::ap::is_truthy;
use crate::app::AppState;
use crate::http::request::{host_header, origin_of, protocol};
use crate::render::{live_key, live_version, pap_management_role, primary_site, row_object};
use crate::routes::ward_profile::{is_ward_site, sees_whole_site};
use crate::session::{self, Session};
use crate::js;

const DASHBOARD_PANES: [&str; 3] = ["contacts", "feed", "messages"];
const TOPICS: [&str; 8] = [
    "reader",
    "fediverse",
    "fediverse-dashboard",
    "admin",
    "admin-site",
    "account",
    "pap-admin",
    "pap-mod",
];

/// `dashboardRevision(db, slug, pane)` uit `LiveState.js`.
pub fn dashboard_revision(conn: &Connection, slug: &str, pane: &str) -> rusqlite::Result<Value> {
    live_version(conn, &format!("dashboard-{pane}:{slug}"))
}

/// `dashboardRevisions(db, slug)` uit `LiveState.js`.
pub fn dashboard_revisions(conn: &Connection, slug: &str) -> rusqlite::Result<Value> {
    let mut m = Map::new();
    for pane in DASHBOARD_PANES {
        m.insert(pane.to_owned(), dashboard_revision(conn, slug, pane)?);
    }
    Ok(Value::Object(m))
}

/// `liveHash` uit `routes/posts.js` (shaer-1lt4): een live-update vervangt
/// alleen een Krant-item waarvan dit verandert. De eerste zestien tekens van
/// de base64url-sha1 van `JSON.stringify(item)`.
pub fn live_hash(item: &Value) -> String {
    use base64::Engine;
    use sha1::{Digest, Sha1};
    let digest = Sha1::digest(js::stringify(item).as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest).chars().take(16).collect()
}

/// `LIVE_EVENT_LIMIT`: meer gebeurtenissen in een keer heet overflow.
pub const LIVE_EVENT_LIMIT: usize = 200;

/// `dashboardFeedTopic(slug)` uit `LiveState.js`.
pub fn dashboard_feed_topic(slug: &str) -> String {
    format!("dashboard-feed:{slug}")
}

/// `liveEventSeq(db)`: de hoogste cursor in de gebeurtenissenlog.
pub fn live_event_seq(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT coalesce(max(seq), 0) FROM live_events", [], |r| r.get(0))
}

/// Wat `liveEvents` teruggeeft: de nieuwe cursor, de gebeurtenissen en of het
/// er te veel waren.
pub struct LiveEvents {
    pub seq: i64,
    pub events: Vec<Value>,
    pub overflow: bool,
}

/// `liveEvents(db, topic, since)` uit `LiveState.js` (shaer-1lt4): wat er in de
/// Krant gebeurde na `since`. Te veel in een keer (een backfill, een herstel
/// van weergavenamen) heet overflow: dan beslist de pagina niets en haalt ze
/// het vak gewoon op.
pub fn live_events(conn: &Connection, topic: &str, since: i64) -> rusqlite::Result<LiveEvents> {
    let mut st = conn.prepare(
        "SELECT seq, kind, ref, author, media FROM live_events
    WHERE topic = ? AND seq > ? ORDER BY seq LIMIT ?",
    )?;
    type EventRow = (i64, String, Option<String>, Option<String>, Option<String>);
    let rows: Vec<EventRow> = st
        .query_map(rusqlite::params![topic, since, (LIVE_EVENT_LIMIT + 1) as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<_, _>>()?;
    if rows.len() > LIVE_EVENT_LIMIT {
        return Ok(LiveEvents { seq: live_event_seq(conn)?, events: Vec::new(), overflow: true });
    }
    let seq = rows.last().map_or(since.max(0), |r| r.0);
    let events = rows
        .into_iter()
        .map(|(_, kind, rf, author, media)| {
            let mut out = Map::new();
            out.insert("kind".into(), Value::String(kind.clone()));
            out.insert("id".into(), rf.map_or(Value::Null, Value::String));
            if kind == "post" {
                out.insert("author".into(), Value::String(author.unwrap_or_default()));
                let media: Vec<Value> = media
                    .filter(|m| !m.is_empty())
                    .map(|m| m.split(',').map(|x| Value::String(x.to_owned())).collect())
                    .unwrap_or_default();
                out.insert("media".into(), Value::Array(media));
            }
            Value::Object(out)
        })
        .collect();
    Ok(LiveEvents { seq, events, overflow: false })
}

/// `pruneLiveEvents(db)`.
pub fn prune_live_events(conn: &Connection) -> rusqlite::Result<()> {
    crate::schema::prune_live_events(conn, crate::schema::LIVE_EVENT_TTL)
}

/// `frame(ws, version)` uit `LiveSocket.js`: het dashboard krijgt bij zijn
/// revisies wat er per item in de Krant gebeurde (soort, id, auteur, media),
/// genoeg om te beslissen of het vak het item kan bevatten, nooit de inhoud.
fn frame(conn: &Connection, feed_topic: Option<&str>, seq: &mut i64, version: &str) -> rusqlite::Result<String> {
    let Some(topic) = feed_topic else { return Ok(version.to_owned()) };
    let LiveEvents { seq: next, events, overflow } = live_events(conn, topic, *seq)?;
    *seq = next;
    let mut out = match serde_json::from_str::<Value>(version) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    out.insert("seq".into(), Value::from(next));
    out.insert("events".into(), Value::Array(events));
    if overflow {
        out.insert("overflow".into(), Value::Bool(true));
    }
    Ok(js::stringify(&Value::Object(out)))
}

/// `livePayload(db, key)` uit `LiveState.js`.
pub fn live_payload(conn: &Connection, key: &str) -> rusqlite::Result<String> {
    if let Some(slug) = key.strip_prefix("fediverse-dashboard:") {
        let revs = dashboard_revisions(conn, slug)?;
        return Ok(js::stringify(&revs));
    }
    Ok(js::to_js_string(&live_version(conn, key)?))
}

/// `papTopic(topic, userId)` uit `server.js`.
fn pap_topic(conn: &Connection, topic: &str, user_id: Option<&str>) -> rusqlite::Result<Option<String>> {
    let Some(uid) = user_id.filter(|s| !s.is_empty()) else { return Ok(None) };
    if topic == "account" {
        let ok = conn
            .query_row("SELECT 1 FROM users WHERE id = ? AND pap_suspended_at IS NULL", [uid], |_| Ok(()))
            .is_ok();
        return Ok(ok.then(|| format!("account:{uid}")));
    }
    let account = conn
        .query_row(
            "SELECT role, readonly, pap_moderator, pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?",
            [uid],
            row_object,
        )
        .optional()?;
    let role = account.as_ref().map(pap_management_role).unwrap_or(Value::Null);
    let r = role.as_str();
    let matched = (topic == "pap-admin" && r == Some("administrator")) || (topic == "pap-mod" && r == Some("moderator"));
    Ok(matched.then(|| topic.to_owned()))
}

/// `allowed(topic, userId, slug)` uit `LiveSocket.js`.
pub fn allowed(
    conn: &Connection,
    pap: bool,
    topic: &str,
    user_id: Option<&str>,
    slug: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    if pap {
        return pap_topic(conn, topic, user_id);
    }
    let user: Option<Value> = match user_id.filter(|s| !s.is_empty()) {
        Some(uid) => conn
            .query_row("SELECT id, role FROM users WHERE id = ?", [uid], row_object)
            .optional()?
            .map(Value::Object),
        None => None,
    };
    if topic == "account" {
        return Ok(user.as_ref().map(|u| live_key(topic, None, Some(u))));
    }
    if topic == "admin" {
        return Ok((user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god")).then(|| "admin".into()));
    }
    let site: Option<Value> = if topic == "fediverse-dashboard"
        && let Some(sl) = slug.filter(|s| !s.is_empty())
    {
        conn.query_row("SELECT * FROM sites WHERE slug = ?", [sl], row_object)
            .optional()?
            .map(Value::Object)
    } else {
        primary_site(conn)?.map(Value::Object)
    };
    let Some(site) = site else { return Ok(None) };
    if topic == "reader" && (!is_ward_site(conn, Some(&site)) || sees_whole_site(conn, user.as_ref(), Some(&site))) {
        let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
        return Ok(Some(format!("reader:{sid}")));
    }
    if matches!(topic, "admin-site" | "fediverse" | "fediverse-dashboard") && sees_whole_site(conn, user.as_ref(), Some(&site)) {
        return Ok(Some(live_key(topic, Some(&site), user.as_ref())));
    }
    Ok(None)
}

/// `originOf(req.headers.origin) === originOf(PUBLIC_BASE_URL || protocol +
/// '//' + host)`, met `originOf` uit `SiteHost.js` (shaer-21r2): een
/// emoji-domein dat de URL-parser weigert, krijgt toch zijn live-verbinding.
fn check_ws_origin(cfg: &crate::config::Config, headers: &HeaderMap) -> bool {
    let Some(origin_raw) = headers.get("origin").and_then(|v| v.to_str().ok()) else { return false };
    let origin = origin_of(origin_raw);
    let expected = match cfg.public_base_url.as_deref() {
        Some(b) if !b.is_empty() => origin_of(b),
        _ => origin_of(&format!("{}://{}", protocol(cfg, headers), host_header(headers))),
    };
    !origin.is_empty() && origin == expected
}

fn query_val(raw: Option<&str>, key: &str) -> Option<String> {
    url::form_urlencoded::parse(raw?.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

/// `GET /ws/views?view=<topic>&site=<slug>`.
pub async fn ws_views(
    State(state): State<AppState>,
    Extension(sess): Extension<Session>,
    headers: HeaderMap,
    RawQuery(raw_query): RawQuery,
    ws: WebSocketUpgrade,
) -> Response {
    let topic = query_val(raw_query.as_deref(), "view").unwrap_or_default();
    let slug = query_val(raw_query.as_deref(), "site");
    if !TOPICS.contains(&topic.as_str()) || !check_ws_origin(&state.cfg, &headers) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let user_id = sess
        .get("user")
        .filter(|u| is_truthy(u))
        .and_then(|u| u.get("id").filter(|id| is_truthy(id)).map(js::to_js_string));
    let sid = sess.id();
    let pap = state.cfg.pap;
    let topic_c = topic.clone();
    let slug_c = slug.clone();
    let uid_c = user_id.clone();
    let check = state
        .db
        .run(move |conn| {
            let Some(key) = allowed(conn, pap, &topic_c, uid_c.as_deref(), slug_c.as_deref())? else {
                return Ok(None);
            };
            let version = live_payload(conn, &key)?;
            // Het dashboard volgt de Krant per item vanaf nu (shaer-1lt4).
            let feed_topic = key.strip_prefix("fediverse-dashboard:").map(dashboard_feed_topic);
            let mut seq = if feed_topic.is_some() { live_event_seq(conn)? } else { 0 };
            let initial = frame(conn, feed_topic.as_deref(), &mut seq, &version)?;
            Ok(Some((key, (version, initial, feed_topic, seq))))
        })
        .await;
    let (key, initial) = match check {
        Ok(Some(pair)) => pair,
        Ok(None) => return StatusCode::FORBIDDEN.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    ws.max_message_size(128)
        .on_upgrade(move |socket| serve_socket(socket, state, topic, slug, user_id, sid, key, initial))
}

/// Wanneer de gebeurtenissenlog voor het laatst werd opgeruimd (unix-seconden).
/// Node ruimt hem elke 60 tikken van zijn ene timer op; hier heeft elke
/// verbinding een eigen lus, dus ruimt hoogstens een keer per minuut er een op.
static LAST_PRUNE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[allow(clippy::too_many_arguments)]
async fn serve_socket(
    mut socket: WebSocket,
    state: AppState,
    topic: String,
    slug: Option<String>,
    user_id: Option<String>,
    sid: Option<String>,
    key: String,
    (version, initial, feed_topic, seq): (String, String, Option<String>, i64),
) {
    if socket.send(Message::Text(initial.into())).await.is_err() {
        return;
    }
    let mut seq = seq;
    let mut last_version = version;
    let mut alive = true;
    let mut ticks: u64 = 0;
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // De eerste tick slaat direct af; verbruik hem voor we aan de lus beginnen.
    interval.tick().await;

    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Pong(_))) => alive = true,
                Some(Ok(Message::Ping(p))) => {
                    let _ = socket.send(Message::Pong(p)).await;
                }
                Some(Ok(Message::Text(_) | Message::Binary(_))) => {
                    let _ = socket.send(Message::Close(Some(CloseFrame { code: 1008, reason: "".into() }))).await;
                    break;
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
            },
            _ = interval.tick() => {
                ticks += 1;
                let heartbeat = ticks.is_multiple_of(25);
                let now_s = jiff::Timestamp::now().as_second();
                let last = LAST_PRUNE.load(std::sync::atomic::Ordering::Relaxed);
                if now_s - last >= 60
                    && LAST_PRUNE
                        .compare_exchange(last, now_s, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed)
                        .is_ok()
                {
                    let _ = state.db.run(|conn| prune_live_events(conn)).await;
                }
                if heartbeat {
                    if !alive {
                        break;
                    }
                    alive = false;
                    if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
                let key_c = key.clone();
                let Ok(version) = state.db.run(move |conn| live_payload(conn, &key_c)).await else { continue };
                // Controleer rechten alleen bij wijziging of heartbeat, zoals in Node.
                if version == last_version && !heartbeat {
                    continue;
                }
                let (key_c, topic_c, slug_c, uid_c, sid_c) = (key.clone(), topic.clone(), slug.clone(), user_id.clone(), sid.clone());
                let pap = state.cfg.pap;
                let auth_ok = state.db.run(move |conn| {
                    let session_ok = match (&uid_c, &sid_c) {
                        (Some(expected_uid), Some(s)) => session::user_id_for_sid(conn, s).as_deref() == Some(expected_uid.as_str()),
                        (Some(_), None) => false,
                        (None, _) => true,
                    };
                    if !session_ok {
                        return Ok(false);
                    }
                    Ok(allowed(conn, pap, &topic_c, uid_c.as_deref(), slug_c.as_deref())?.as_deref() == Some(key_c.as_str()))
                }).await.unwrap_or(false);
                if !auth_ok {
                    let _ = socket.send(Message::Close(Some(CloseFrame { code: 1008, reason: "Access changed".into() }))).await;
                    break;
                }
                if version != last_version {
                    last_version = version.clone();
                    let ft = feed_topic.clone();
                    let mut s = seq;
                    let Ok((msg, next)) = state
                        .db
                        .run(move |conn| {
                            let msg = frame(conn, ft.as_deref(), &mut s, &version)?;
                            Ok((msg, s))
                        })
                        .await
                    else {
                        continue;
                    };
                    seq = next;
                    if socket.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn origin_vergelijking_zoals_node() {
        let cfg = crate::config::Config::from_lookup(|k| (k == "PUBLIC_BASE_URL").then(|| "https://klonkt.test/sub".into()));
        let mut h = HeaderMap::new();
        h.insert("origin", HeaderValue::from_static("https://klonkt.test"));
        assert!(check_ws_origin(&cfg, &h));
        h.insert("origin", HeaderValue::from_static("http://klonkt.test"));
        assert!(!check_ws_origin(&cfg, &h));
        h.insert("origin", HeaderValue::from_static("https://other.test"));
        assert!(!check_ws_origin(&cfg, &h));
    }
}
