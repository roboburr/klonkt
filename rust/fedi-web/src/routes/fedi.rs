//! Fediverse-beheer, interacties, blokkades, activiteitenlog en simpele
//! doorverwijzingen (`src/routes/posts.js`, stap 6 ronde 5a).

use axum::extract::{Extension, Path as AxumPath, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::{bad_param, query_param, read_body, respond};
use crate::activity_log::get_site_activity_log;
use crate::ap::actor::derive_handle;
use crate::ap::blocklist::{BlockOutcome, block_target, unblock};
use crate::ap::following::{FollowOutcome, follow_actor, remove_follower, retract_follow_request};
use crate::ap::guardianship::{follows_get_pending, follows_remove, list_guardians};
use crate::ap::inbox::{accept_gated_follow, reject_gated_follow};
use crate::ap::polls::vote_on_remote_poll;
use crate::ap::publish::{
    MentionPerson, ReplyAttachment, ReplyOutcome, ReplyParent, decide_owner_follow_request, deliver_outbox_delete,
    deliver_outbox_update, deliver_reply, interaction_report_target, reject_interaction, resolve_remote_note,
    send_interaction, send_report, set_interaction_boosted, set_interaction_liked,
};
use crate::ap::reactions::{get_reaction, set_reaction};
use crate::ap::transport::safe_fetch;
use crate::ap::{actor_id, is_truthy};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::hub_catalog::lookup_hub_channel;
use crate::hub_invite;
use crate::render::{render_page, row_object};
use crate::row::JsRow;
use crate::session::Session;
use crate::{js, page_data};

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

fn is_viewer(user: Option<&Value>) -> bool {
    user.and_then(|u| u.get("role")).and_then(Value::as_str) == Some("kijker")
}

fn is_fetch(headers: &HeaderMap) -> bool {
    headers.get("x-requested-with").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("fetch"))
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
    let v = raw?;
    let s = js::to_js_string(v);
    let Value::Array(list) = serde_json::from_str::<Value>(&s).ok()? else {
        return None;
    };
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

fn parent_from_note(note: &Value, fallback_uri: &str) -> ReplyParent {
    let object_uri = note.get("object_uri").and_then(Value::as_str).unwrap_or(fallback_uri).to_owned();
    let actor_uri = note.get("actor_uri").and_then(Value::as_str).unwrap_or("").to_owned();
    let actor_handle = note.get("actor_handle").and_then(Value::as_str).unwrap_or("").to_owned();
    let actor_url = note.get("actor_url").and_then(Value::as_str).map(str::to_owned);
    let thread_inboxes = note
        .get("thread_inboxes")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    ReplyParent { object_uri, actor_uri, actor_handle, actor_url, thread_inboxes }
}

fn connect_redirect(dashboard: bool, query: &str, anchor: &str, status: StatusCode, hdrs: &HeaderMap) -> Reply {
    if dashboard {
        let mut target = "/news/preview?panel=connect".to_owned();
        if !query.is_empty() {
            target.push('&');
            target.push_str(query);
        }
        target.push_str("#connect");
        Reply::redirect(StatusCode::SEE_OTHER, &target, hdrs)
    } else {
        let mut target = "/connect".to_owned();
        if !query.is_empty() {
            target.push('?');
            target.push_str(query);
        }
        target.push_str(anchor);
        Reply::redirect(status, &target, hdrs)
    }
}

fn referer_or(headers: &HeaderMap, fallback: &str) -> String {
    headers
        .get("referer")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

// ── Eenvoudige redirects ────────────────────────────────────────────────────

pub async fn redirect_messages(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    Reply::redirect(StatusCode::FOUND, "/messages", &page.headers).finish(&page.method, &page.headers)
}

pub async fn redirect_connect(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    Reply::redirect(StatusCode::FOUND, "/connect", &page.headers).finish(&page.method, &page.headers)
}

// ── Blokkades (/blocking*) ──────────────────────────────────────────────────

pub async fn blocking_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let blocks: Vec<Value> = match site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str) {
                Some(slug) => conn
                    .prepare("SELECT * FROM ap_blocks WHERE slug = ? ORDER BY created_at DESC")?
                    .query_map([slug], row_object)?
                    .filter_map(Result::ok)
                    .map(Value::Object)
                    .collect(),
                None => Vec::new(),
            };
            let data = page_data! {
                "pageTitleKey": "blk.list_title",
                "bodyClass": "on-special",
                "blocks": blocks,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/blocks", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

pub async fn blocking_add(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let target = body.get("target").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let q = if let Some(slug) = slug {
        match block_target(&state, &base, &slug, &target).await {
            BlockOutcome::Ok { label } => format!("success={}", js::encode_uri_component(&format!("{label} geblokkeerd"))),
            BlockOutcome::NotFound => format!("error={}", js::encode_uri_component("Account niet gevonden")),
            BlockOutcome::Empty => format!("error={}", js::encode_uri_component("Voer een @handle of domein in")),
        }
    } else {
        format!("success={}", js::encode_uri_component("Geblokkeerd"))
    };
    let dest = if referer_or(&hdrs, "").contains("/news") { format!("/news?{q}") } else { format!("/blocking?{q}") };
    Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs)
}

pub async fn blocking_remove(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let target = body.get("target").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    if let Ok(Some(slug)) = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
    {
        let st_c = state.clone();
        tokio::spawn(async move {
            unblock(&st_c, &base, &slug, &target).await;
        });
    }
    Reply::redirect(StatusCode::FOUND, &format!("/blocking?success={}", js::encode_uri_component("Deblokkeerd")), &hdrs)
        .finish(&method, &hdrs)
}

// ── Activiteitenlog (/boosts*) ──────────────────────────────────────────────

pub async fn boosts_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q_str = parts.uri.query();
    let tab = query_param(q_str, "tab").unwrap_or_else(|| "all".into());
    let q: String = query_param(q_str, "q").unwrap_or_default().trim().chars().take(120).collect();
    let offset = query_param(q_str, "offset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let success = query_param(q_str, "success").filter(|s| !s.is_empty());
    let error = query_param(q_str, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let log = get_site_activity_log(conn, site.as_ref(), &tab, &q, offset, 40, "");
            let data = page_data! {
                "pageTitleKey": "act.title",
                "bodyClass": "on-special",
                "privatePage": true,
                "log": log,
                "offset": offset,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/activity-log", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

pub async fn boosts_undo(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    if is_viewer(page.user.as_ref()) {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&method, &hdrs);
    }
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let kind = if body.get("kind").and_then(Value::as_str) == Some("like") { "like" } else { "boost" };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let author = body.get("author").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let tab = body.get("tab").map(js::to_js_string).unwrap_or_else(|| "all".into());
    let q = body.get("q").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let base = base_url(&state, &hdrs);

    let mut extra_success: Option<&'static str> = None;
    if !uri.is_empty()
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        let auth_opt = (!author.is_empty()).then_some(author.as_str());
        let _ = send_interaction(&state, &base, &slug, if kind == "boost" { "unboost" } else { "unlike" }, &uri, auth_opt).await;
        let sl_c = slug.clone();
        let u_c = uri.clone();
        let k_c = kind.to_owned();
        let _ = state
            .db
            .run(move |conn| {
                set_reaction(conn, &sl_c, &u_c, &k_c, false, None, None);
                Ok(())
            })
            .await;
        extra_success = Some(if kind == "boost" { "Boost ingetrokken" } else { "Like ingetrokken" });
    }
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    if !tab.is_empty() && tab != "all" {
        ser.append_pair("tab", &tab);
    }
    if !q.is_empty() {
        ser.append_pair("q", &q);
    }
    if let Some(msg) = extra_success {
        ser.append_pair("success", msg);
    }
    let qs = ser.finish();
    let dest = if qs.is_empty() { "/boosts".into() } else { format!("/boosts?{qs}") };
    Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs)
}

// ── Authorize interaction (/authorize_interaction*) ─────────────────────────

pub async fn interact_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let q = parts.uri.query();
    let uri = query_param(q, "uri").unwrap_or_default();
    let reply_only = query_param(q, "dialog").as_deref() == Some("1")
        && hdrs.get("hx-request").and_then(|v| v.to_str().ok()) == Some("true");
    let sent = query_param(q, "sent").is_some_and(|s| !s.is_empty());
    let followed = query_param(q, "followed").is_some_and(|s| !s.is_empty());
    let voted = query_param(q, "voted").is_some_and(|s| !s.is_empty());
    let reported = query_param(q, "reported").is_some_and(|s| !s.is_empty());
    let liked = query_param(q, "liked").is_some_and(|s| !s.is_empty());
    let boosted = query_param(q, "boosted").is_some_and(|s| !s.is_empty());
    let reply_open = reply_only || query_param(q, "reply").is_some_and(|s| !s.is_empty());
    let report_open = query_param(q, "report").is_some_and(|s| !s.is_empty());
    let base = base_url(&state, &hdrs);

    let site = state.db.run(move |conn| load_site(conn, site_ref.as_ref())).await.ok().flatten();
    let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).map(str::to_owned);

    let mut target: Option<Value> = None;
    let mut follow_target: Option<Value> = None;
    if !sent && !followed && !voted && !reported && !uri.is_empty() {
        target = resolve_remote_note(&state, &base, &uri, slug.as_deref()).await;
        if target.is_none() && !reply_only {
            follow_target = crate::ap::following::resolve_remote_actor(&state, &base, &uri, slug.as_deref()).await;
        }
    }

    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let reacted = match (slug.as_deref(), uri.is_empty()) {
                (Some(sl), false) => {
                    let rs = get_reaction(conn, sl, &uri);
                    json!({ "liked": rs.liked, "boosted": rs.boosted })
                }
                _ => json!({ "liked": false, "boosted": false }),
            };
            let site_title = site.as_ref().and_then(|s| s.get("title")).map(js::to_js_string).unwrap_or_default();
            let data = page_data! {
                "pageJs": "authorize-interaction reply-editor",
                "pageTitleKey": "fedi.remote_interact",
                "bodyClass": "on-special",
                "uri": uri,
                "target": target,
                "followTarget": follow_target,
                "sent": sent,
                "followed": followed,
                "voted": voted,
                "reported": reported,
                "liked": liked,
                "boosted": boosted,
                "reacted": reacted,
                "siteTitle": site_title,
                "replyOnly": reply_only,
                "fragmentOnly": reply_only,
                "privatePage": reply_only,
                "replyOpen": reply_open,
                "reportOpen": report_open,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/authorize-interaction", data)
        })
        .await;
    let mut resp = respond(&state, res, &method, &hdrs);
    // Strakkere CSP op /authorize_interaction: toont externe inhoud naast de interactieknoppen.
    let csp = crate::http::security::content_security_policy(&page.nonce).replace("frame-src 'self' https:", "frame-src 'self'");
    if let Ok(val) = axum::http::HeaderValue::from_str(&csp) {
        resp.headers_mut().insert(axum::http::header::CONTENT_SECURITY_POLICY, val);
    }
    resp
}

pub async fn interact_vote(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let choices: Vec<String> = match body.get("choice") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.iter().map(js::to_js_string).collect(),
        Some(v) => vec![js::to_js_string(v)],
    };
    let base = base_url(&state, &hdrs);
    if !uri.is_empty()
        && !choices.is_empty()
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        let _ = vote_on_remote_poll(&state, &base, &slug, &uri, &choices).await;
    }
    Reply::redirect(
        StatusCode::FOUND,
        &format!("/authorize_interaction?voted=1&uri={}", js::encode_uri_component(&uri)),
        &hdrs,
    )
    .finish(&method, &hdrs)
}

pub async fn interact_report(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let actor_uri = body.get("actor_uri").map(js::to_js_string).unwrap_or_default();
    let reason = body.get("reason").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    if (!uri.is_empty() || !actor_uri.is_empty())
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        let _ = send_report(
            &state,
            &base,
            &slug,
            (!uri.is_empty()).then_some(uri.as_str()),
            (!actor_uri.is_empty()).then_some(actor_uri.as_str()),
            &reason,
        )
        .await;
    }
    let redir_u = if !uri.is_empty() { &uri } else { &actor_uri };
    Reply::redirect(
        StatusCode::FOUND,
        &format!("/authorize_interaction?reported=1&uri={}", js::encode_uri_component(redir_u)),
        &hdrs,
    )
    .finish(&method, &hdrs)
}

pub async fn interact_like(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let mut on = false;
    if !uri.is_empty()
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        let sl_c = slug.clone();
        let u_c = uri.clone();
        on = state
            .db
            .run(move |conn| {
                let next = !get_reaction(conn, &sl_c, &u_c).liked;
                set_reaction(conn, &sl_c, &u_c, "like", next, None, None);
                Ok(next)
            })
            .await
            .unwrap_or(false);
        let st_c = state.clone();
        let u_c2 = uri.clone();
        tokio::spawn(async move {
            if let Some(note) = resolve_remote_note(&st_c, &base, &u_c2, None).await {
                let oid = note.get("object_uri").and_then(Value::as_str).unwrap_or(&u_c2);
                let a_uri = note.get("actor_uri").and_then(Value::as_str);
                let _ = send_interaction(&st_c, &base, &slug, if on { "like" } else { "unlike" }, oid, a_uri).await;
            }
        });
    }
    if is_fetch(&hdrs) {
        json_reply(StatusCode::OK, json!({ "ok": true, "on": on }), &method, &hdrs)
    } else {
        Reply::redirect(StatusCode::FOUND, &format!("/authorize_interaction?uri={}", js::encode_uri_component(&uri)), &hdrs)
            .finish(&method, &hdrs)
    }
}

pub async fn interact_boost(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let mut on = false;
    if !uri.is_empty()
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        let sl_c = slug.clone();
        let u_c = uri.clone();
        on = state
            .db
            .run(move |conn| {
                let next = !get_reaction(conn, &sl_c, &u_c).boosted;
                set_reaction(conn, &sl_c, &u_c, "boost", next, None, None);
                Ok(next)
            })
            .await
            .unwrap_or(false);
        let st_c = state.clone();
        let u_c2 = uri.clone();
        tokio::spawn(async move {
            if let Some(note) = resolve_remote_note(&st_c, &base, &u_c2, None).await {
                let oid = note.get("object_uri").and_then(Value::as_str).unwrap_or(&u_c2).to_owned();
                let a_uri = note.get("actor_uri").and_then(Value::as_str);
                let _ = send_interaction(&st_c, &base, &slug, if on { "boost" } else { "unboost" }, &oid, a_uri).await;
                let _ = st_c
                    .db
                    .run(move |conn| {
                        set_reaction(conn, &slug, &u_c2, "boost", on, Some(&oid), None);
                        Ok(())
                    })
                    .await;
            }
        });
    }
    if is_fetch(&hdrs) {
        json_reply(StatusCode::OK, json!({ "ok": true, "on": on }), &method, &hdrs)
    } else {
        Reply::redirect(StatusCode::FOUND, &format!("/authorize_interaction?uri={}", js::encode_uri_component(&uri)), &hdrs)
            .finish(&method, &hdrs)
    }
}

pub async fn interact_follow(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let flag = match (slug, uri.is_empty()) {
        (Some(slug), false) => match follow_actor(&state, &base, &slug, &uri, false, false).await {
            FollowOutcome::Held { .. } => "held=1",
            FollowOutcome::Ok { .. } => "followed=1",
            FollowOutcome::Error { .. } => "error=1",
        },
        _ => "followed=1",
    };
    Reply::redirect(
        StatusCode::FOUND,
        &format!("/authorize_interaction?{flag}&uri={}", js::encode_uri_component(&uri)),
        &hdrs,
    )
    .finish(&method, &hdrs)
}

pub async fn interact_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uri = body.get("uri").map(js::to_js_string).unwrap_or_default();
    let text = body.get("text").map(js::to_js_string).unwrap_or_default();
    let html = body.get("content").map(js::to_js_string).unwrap_or_default();
    let language = body.get("language").map(js::to_js_string).unwrap_or_default();
    let attachments = parse_attachments(body.get("attachments"));
    let mentions = parse_mentions(body.get("mentions"));
    let has_content = !text.trim().is_empty() || !html.trim().is_empty() || !attachments.is_empty();
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();

    if is_fetch(&hdrs) {
        let Some(slug) = slug.filter(|_| !uri.is_empty() && has_content) else {
            return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false }), &method, &hdrs);
        };
        let Some(note) = resolve_remote_note(&state, &base, &uri, Some(&slug)).await else {
            return json_reply(StatusCode::UNPROCESSABLE_ENTITY, json!({ "ok": false }), &method, &hdrs);
        };
        let post_id = note.get("localPostId").and_then(Value::as_str).unwrap_or("").to_owned();
        let parent = parent_from_note(&note, &uri);
        let outcome = deliver_reply(
            &state,
            &base,
            &slug,
            &post_id,
            None,
            &parent,
            &text,
            (!html.is_empty()).then_some(html.as_str()),
            (!language.is_empty()).then_some(language.as_str()),
            &attachments,
            mentions.as_deref(),
            None,
            None,
        )
        .await;
        return match outcome {
            ReplyOutcome::Sent { .. } | ReplyOutcome::Duplicate { .. } => {
                json_reply(StatusCode::OK, json!({ "ok": true }), &method, &hdrs)
            }
            _ => json_reply(StatusCode::UNPROCESSABLE_ENTITY, json!({ "ok": false }), &method, &hdrs),
        };
    }

    if let Some(slug) = slug.filter(|_| !uri.is_empty() && has_content) {
        let st_c = state.clone();
        let u_c = uri.clone();
        tokio::spawn(async move {
            if let Some(note) = resolve_remote_note(&st_c, &base, &u_c, Some(&slug)).await {
                let post_id = note.get("localPostId").and_then(Value::as_str).unwrap_or("").to_owned();
                let parent = parent_from_note(&note, &u_c);
                deliver_reply(
                    &st_c,
                    &base,
                    &slug,
                    &post_id,
                    None,
                    &parent,
                    &text,
                    (!html.is_empty()).then_some(html.as_str()),
                    (!language.is_empty()).then_some(language.as_str()),
                    &attachments,
                    mentions.as_deref(),
                    None,
                    None,
                )
                .await;
            }
        });
    }
    Reply::redirect(
        StatusCode::FOUND,
        &format!("/authorize_interaction?sent=1&uri={}", js::encode_uri_component(&uri)),
        &hdrs,
    )
    .finish(&method, &hdrs)
}

// ── Reacties & moderatie onder eigen posts (/posts/:slug/fedi-*, /interactions/*, /fediverse/*) ──

pub async fn post_fedi_reply(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_slug): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(slug) = percent_encoding::percent_decode_str(&raw_slug).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_slug).finish(&method, &hdrs);
    };
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let iid = body.get("interaction_id").map(js::to_js_string).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let base = base_url(&state, &hdrs);

    enum Pre {
        NoSite,
        NotFound,
        Ok { site_slug: String, post_id: String, post_slug: String, parent: Option<ReplyParent> },
    }

    let pre = match state
        .db
        .run(move |conn| -> rusqlite::Result<Pre> {
            let Some(site) = load_site(conn, site_ref.as_ref())? else { return Ok(Pre::NoSite) };
            let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
            let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            let Some((post_id, post_slug)) = conn
                .query_row("SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?", params![sid, slug], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?
            else {
                return Ok(Pre::NotFound);
            };
            let parent = conn
                .query_row("SELECT * FROM ap_interactions WHERE id = ?", [iid], row_object)
                .optional()?
                .filter(|r| r.get("post_id").and_then(Value::as_str) == Some(post_id.as_str()))
                .map(|r| ReplyParent {
                    object_uri: r.get("object_uri").map(js::to_js_string).unwrap_or_default(),
                    actor_uri: r.get("actor_uri").map(js::to_js_string).unwrap_or_default(),
                    actor_handle: r.get("actor_handle").map(js::to_js_string).unwrap_or_default(),
                    actor_url: r.get("actor_url").and_then(Value::as_str).map(str::to_owned),
                    thread_inboxes: Vec::new(),
                });
            Ok(Pre::Ok { site_slug, post_id, post_slug, parent })
        })
        .await
    {
        Ok(x) => x,
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    match pre {
        Pre::NoSite => Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        Pre::NotFound => Reply::new().status(StatusCode::NOT_FOUND).send("Not found").finish(&method, &hdrs),
        Pre::Ok { site_slug, post_id, post_slug, parent } => {
            let text = body.get("text").map(js::to_js_string).unwrap_or_default();
            let html = body.get("content").map(js::to_js_string).unwrap_or_default();
            let lang = body.get("language").map(js::to_js_string).unwrap_or_default();
            let attachments = parse_attachments(body.get("attachments"));
            let mentions = parse_mentions(body.get("mentions"));
            if let Some(p) = parent
                && (!text.trim().is_empty() || !html.trim().is_empty() || !attachments.is_empty())
            {
                let _ = deliver_reply(
                    &state,
                    &base,
                    &site_slug,
                    &post_id,
                    Some(&post_slug),
                    &p,
                    &text,
                    (!html.is_empty()).then_some(html.as_str()),
                    (!lang.is_empty()).then_some(lang.as_str()),
                    &attachments,
                    mentions.as_deref(),
                    None,
                    None,
                )
                .await;
            }
            Reply::redirect(StatusCode::FOUND, &format!("/{post_slug}#fediverse"), &hdrs).finish(&method, &hdrs)
        }
    }
}

pub async fn post_fedi_react(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_slug): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(slug) = percent_encoding::percent_decode_str(&raw_slug).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_slug).finish(&method, &hdrs);
    };
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let iid = body.get("interaction_id").map(js::to_js_string).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let kind = if body.get("kind").and_then(Value::as_str) == Some("boost") { "boost" } else { "like" };
    let base = base_url(&state, &hdrs);

    enum Out {
        NoSite,
        NotFound,
        Ok { post_slug: String, send: Option<(String, String, String, bool)> },
    }

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Out> {
            let Some(site) = load_site(conn, site_ref.as_ref())? else { return Ok(Out::NoSite) };
            let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
            let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            let Some((post_id, post_slug)) = conn
                .query_row("SELECT id, slug FROM posts WHERE site_id = ? AND slug = ?", params![sid, slug], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?
            else {
                return Ok(Out::NotFound);
            };
            let inter = conn
                .query_row("SELECT id, post_id, object_uri, actor_uri FROM ap_interactions WHERE id = ?", [iid], row_object)
                .optional()?;
            let mut send = None;
            if let Some(row) = inter
                && row.get("post_id").and_then(Value::as_str) == Some(post_id.as_str())
                && let Some(obj_uri) = row.get("object_uri").and_then(Value::as_str).filter(|s| !s.is_empty())
            {
                let cur = get_reaction(conn, &site_slug, obj_uri);
                let on = if kind == "boost" { !cur.boosted } else { !cur.liked };
                set_reaction(conn, &site_slug, obj_uri, kind, on, None, None);
                if kind == "boost" {
                    set_interaction_boosted(conn, iid, on);
                } else {
                    set_interaction_liked(conn, iid, on);
                }
                let actor = row.get("actor_uri").map(js::to_js_string).unwrap_or_default();
                send = Some((site_slug, obj_uri.to_owned(), actor, on));
            }
            Ok(Out::Ok { post_slug, send })
        })
        .await;

    match res {
        Ok(Out::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        Ok(Out::NotFound) => Reply::new().status(StatusCode::NOT_FOUND).send("Not found").finish(&method, &hdrs),
        Ok(Out::Ok { post_slug, send }) => {
            if let Some((sl, obj_uri, actor, on)) = send {
                let st_c = state.clone();
                let act_k = if on { kind } else if kind == "boost" { "unboost" } else { "unlike" };
                tokio::spawn(async move {
                    let _ = send_interaction(&st_c, &base, &sl, act_k, &obj_uri, (!actor.is_empty()).then_some(actor.as_str())).await;
                });
            }
            Reply::redirect(StatusCode::FOUND, &format!("/{post_slug}#fediverse"), &hdrs).finish(&method, &hdrs)
        }
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

pub async fn fediverse_delete(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let base = base_url(&state, &hdrs);
    if let Ok(Some(slug)) = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
    {
        let _ = deliver_outbox_delete(&state, &base, &slug, &id).await;
    }
    let dest = if dashboard { "/news/preview?panel=messages#berichten".into() } else { referer_or(&hdrs, "/fediverse") };
    Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs)
}

pub async fn fediverse_edit(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let Ok(id) = percent_encoding::percent_decode_str(&raw_id).decode_utf8().map(|c| c.into_owned()) else {
        return bad_param(&state.cfg, &raw_id).finish(&method, &hdrs);
    };
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let text = body.get("text").map(js::to_js_string).unwrap_or_default();
    let html = body.get("content").map(js::to_js_string).unwrap_or_default();
    let lang = body.get("language").map(js::to_js_string).unwrap_or_default();
    let mentions = parse_mentions(body.get("mentions"));
    let base = base_url(&state, &hdrs);
    let mut saved = false;
    if (!text.trim().is_empty() || !html.trim().is_empty())
        && let Ok(Some(slug)) = state
            .db
            .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
            .await
    {
        saved = deliver_outbox_update(
            &state,
            &base,
            &slug,
            &id,
            &text,
            (!html.is_empty()).then_some(html.as_str()),
            (!lang.is_empty()).then_some(lang.as_str()),
            mentions.as_deref(),
            None,
            None,
        )
        .await;
    }
    if is_fetch(&hdrs) {
        let status = if saved { StatusCode::OK } else { StatusCode::BAD_REQUEST };
        return json_reply(status, json!({ "ok": saved }), &method, &hdrs);
    }
    let dest = if dashboard { "/news/preview?panel=messages#berichten".into() } else { referer_or(&hdrs, "/fediverse") };
    Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs)
}

pub async fn interaction_remove(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let iid = raw_id.parse::<i64>().unwrap_or(0);
    let _ = state
        .db
        .run(move |conn| {
            if let Some(slug) = load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned)) {
                let _ = reject_interaction(conn, &slug, iid, Some("removed by site owner"));
            }
            Ok(())
        })
        .await;
    Reply::redirect(StatusCode::FOUND, &referer_or(&hdrs, "/"), &hdrs).finish(&method, &hdrs)
}

pub async fn interaction_report(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let iid = raw_id.parse::<i64>().unwrap_or(0);
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let reason: String = body.get("reason").map(js::to_js_string).unwrap_or_default().chars().take(500).collect();
    let base = base_url(&state, &hdrs);
    let tgt = state
        .db
        .run(move |conn| {
            let Some(slug) = load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned)) else {
                return Ok(None);
            };
            Ok(interaction_report_target(conn, &slug, iid).map(|(o, a)| (slug, o, a)))
        })
        .await
        .ok()
        .flatten();
    if let Some((slug, obj_uri, actor_uri)) = tgt
        && (obj_uri.is_some() || actor_uri.is_some())
    {
        let _ = send_report(&state, &base, &slug, obj_uri.as_deref(), actor_uri.as_deref(), &reason).await;
    }
    Reply::redirect(StatusCode::FOUND, &referer_or(&hdrs, "/"), &hdrs).finish(&method, &hdrs)
}

// ── Volgers, connect-acties en hub-koppeling ────────────────────────────────

pub async fn follower_remove(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(raw_id): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let id = raw_id.parse::<i64>().unwrap_or(0);
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let Some(slug) = slug else {
        return connect_redirect(dashboard, "", "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs);
    };
    let ok = remove_follower(&state, &base, &slug, id);
    let q = if ok {
        format!("success={}", js::encode_uri_component("Volger verwijderd"))
    } else {
        format!("error={}", js::encode_uri_component("Volger niet gevonden"))
    };
    connect_redirect(dashboard, &q, "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs)
}

pub async fn connect_approve_followers(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let on = body.get("on").is_some_and(is_truthy);
    let _ = state
        .db
        .run(move |conn| {
            if let Some(site) = load_site(conn, site_ref.as_ref())? {
                let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
                let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
                if list_guardians(conn, &slug).is_empty() {
                    conn.execute(
                        "UPDATE sites SET approve_followers = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                        params![if on { 1 } else { 0 }, sid],
                    )?;
                }
            }
            Ok(())
        })
        .await;
    connect_redirect(dashboard, "", "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs)
}

async fn prepare_hub_join(state: &AppState, base: &str, site_id: &str, slug: &str) -> (&'static str, String, String) {
    let actor_url = actor_id(base, slug);
    let handle = derive_handle(&actor_url).trim_start_matches('@').to_owned();
    let hub = hub_invite::hub_url(&state.cfg);
    let cfg_c = state.cfg.clone();
    let sid_c = site_id.to_owned();
    let sl_c = slug.to_owned();
    let pending: Option<JsRow> = state
        .db
        .run(move |conn| {
            if !list_guardians(conn, &sl_c).is_empty() {
                return Ok(None);
            }
            let mut stmt = conn.prepare("SELECT * FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending'")?;
            let rows: Vec<JsRow> = stmt.query_map([&sl_c], JsRow::from_row)?.filter_map(Result::ok).collect();
            let hit = rows.into_iter().find(|r| {
                r.str("follower_uri").is_some_and(|u| hub_invite::is_hub_actor(&cfg_c, &u))
            });
            if hit.is_none() {
                hub_invite::invite(conn, &sid_c);
            }
            Ok(hit)
        })
        .await
        .ok()
        .flatten();
    if let Some(wacht) = pending {
        let wid = wacht.str("id").unwrap_or_default();
        accept_gated_follow(state, base, &wacht).await;
        let _ = state.db.run(move |conn| { follows_remove(conn, &wid); Ok(()) }).await;
        ("accepted", handle, hub)
    } else {
        ("invited", handle, hub)
    }
}

pub async fn connect_add_to_hub(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let base = base_url(&state, &hdrs);
    let site = state.db.run(move |conn| load_site(conn, site_ref.as_ref())).await.ok().flatten();
    let Some(site) = site else {
        return connect_redirect(dashboard, "", "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs);
    };
    if crate::ap::publish::moved_lock(site.get("moved_to").and_then(Value::as_str)).is_some() {
        return connect_redirect(
            dashboard,
            &format!("error={}", js::encode_uri_component("Dit account is verhuisd")),
            "",
            StatusCode::FOUND,
            &hdrs,
        )
        .finish(&method, &hdrs);
    }
    let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let (mode, handle, hub) = prepare_hub_join(&state, &base, &sid, &slug).await;
    let url = if mode == "accepted" {
        format!("{hub}/?klonkt={}", js::encode_uri_component(&handle))
    } else {
        format!("{hub}/?add={}", js::encode_uri_component(&handle))
    };
    Reply::redirect(StatusCode::SEE_OTHER, &url, &hdrs).finish(&method, &hdrs)
}

fn hub_snapshot_local(conn: &Connection, cfg: &crate::config::Config, base: &str, site: &Value) -> Value {
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let actor_url = actor_id(base, &slug);
    let handle = derive_handle(&actor_url).trim_start_matches('@').to_owned();
    let hub = hub_invite::hub_url(cfg);
    let on = hub_invite::on_hub(conn, cfg, &slug);
    let invite_expires = if on { 0 } else { hub_invite::invite_expires_at(conn, &slug) };
    let invited = invite_expires > 0;
    let ward = !list_guardians(conn, &slug).is_empty();
    let pending_follow = !on && conn
        .prepare("SELECT follower_uri FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending'")
        .ok()
        .and_then(|mut st| st.query_map([&slug], |r| r.get::<_, String>(0)).ok().map(|it| it.filter_map(Result::ok).any(|u| hub_invite::is_hub_actor(cfg, &u))))
        .unwrap_or(false);
    let moved_to = crate::ap::publish::moved_lock(site.get("moved_to").and_then(Value::as_str));
    let state_name = if moved_to.is_some() {
        "moved"
    } else if on {
        "syncing"
    } else if pending_follow && ward {
        "pending_guardian"
    } else if invited || pending_follow {
        "checking"
    } else {
        "idle"
    };
    json!({
        "url": hub,
        "actorUrl": actor_url,
        "handle": handle,
        "onHub": on,
        "invited": invited,
        "inviteExpires": invite_expires,
        "ward": ward,
        "pendingFollow": pending_follow,
        "checking": !on && (invited || pending_follow),
        "movedTo": moved_to,
        "state": state_name,
        "channel": Value::Null,
        "addFormUrl": format!("{hub}/?add={}", js::encode_uri_component(&handle)),
        "channelFormUrl": format!("{hub}/?klonkt={}", js::encode_uri_component(&handle)),
    })
}

/// Een gevolgde site staat pas op live als de exacte actor in de Hub-catalogus staat.
/// De netwerkoproep volgt na de lokale databasequery, zodat geen databaseverbinding
/// bezet blijft terwijl we op de Hub wachten.
async fn hub_snapshot(cfg: &crate::config::Config, mut local: Value) -> Value {
    if local.is_null() || !local.get("movedTo").is_some_and(Value::is_null) {
        return local;
    }
    let actor_url = local.get("actorUrl").and_then(Value::as_str).unwrap_or("");
    let query = local.get("handle").and_then(Value::as_str)
        .and_then(|h| h.split('@').nth(1)).unwrap_or("");
    if let Some(channel) = lookup_hub_channel(cfg, actor_url, query, true).await {
        if local.get("onHub") == Some(&Value::Bool(true)) {
            local["state"] = json!("live");
        }
        local["channel"] = json!({
            "actor": channel["actor"],
            "name": channel["name"],
            "handle": channel["handle"],
            "verified": channel["verified"],
            "trackCount": channel["track_count"],
            "detached": channel["detached"],
        });
    }
    local
}

pub async fn hub_status(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let base = base_url(&state, &hdrs);
    let cfg = state.cfg.clone();
    let snap = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.map(|s| hub_snapshot_local(conn, &cfg, &base, &s))))
        .await;
    match snap {
        Ok(Some(v)) => {
            let snap = hub_snapshot(&state.cfg, v).await;
            Reply::new().set(axum::http::header::CACHE_CONTROL, "private, no-store").json(&snap).finish(&method, &hdrs)
        },
        Ok(None) => Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

pub async fn hub_join(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    if is_viewer(page.user.as_ref()) {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&method, &hdrs);
    }
    let base = base_url(&state, &hdrs);
    let Some(site) = state.db.run(move |conn| load_site(conn, site_ref.as_ref())).await.ok().flatten() else {
        return Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs);
    };
    if crate::ap::publish::moved_lock(site.get("moved_to").and_then(Value::as_str)).is_some() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "ok": false, "error": "moved" }), &method, &hdrs);
    }
    let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let (mode, handle, hub) = prepare_hub_join(&state, &base, &sid, &slug).await;
    let mut submitted = mode == "accepted";
    let mut hub_message = String::new();
    if mode == "invited" {
        let form = url::form_urlencoded::Serializer::new(String::new()).append_pair("domain", &handle).finish();
        if let Ok(r) = safe_fetch(
            &state.cfg,
            axum::http::Method::POST,
            &format!("{hub}/submit"),
            vec![
                ("content-type".into(), "application/x-www-form-urlencoded".into()),
                ("hx-request".into(), "true".into()),
                ("accept".into(), "text/html, application/json".into()),
            ],
            Some(form.into_bytes()),
        )
        .await
            && (200..300).contains(&r.status)
        {
            submitted = true;
            let raw = String::from_utf8_lossy(&r.body);
            hub_message = crate::html_sanitize::to_plain_text(&raw).chars().take(220).collect();
        }
    }
    let cfg = state.cfg.clone();
    let status = state
        .db
        .run(move |conn| Ok(hub_snapshot_local(conn, &cfg, &base, &site)))
        .await
        .unwrap_or(Value::Null);
    let status = hub_snapshot(&state.cfg, status).await;
    json_reply(
        StatusCode::OK,
        json!({
            "ok": true,
            "submitted": submitted,
            "hubMessage": hub_message,
            "fallbackUrl": format!("{hub}/?add={}", js::encode_uri_component(&handle)),
            "status": status,
        }),
        &method,
        &hdrs,
    )
}

pub async fn hub_leave(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    if is_viewer(page.user.as_ref()) {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&method, &hdrs);
    }
    let base = base_url(&state, &hdrs);
    let Some(site) = state.db.run(move |conn| load_site(conn, site_ref.as_ref())).await.ok().flatten() else {
        return Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs);
    };
    let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let cfg = state.cfg.clone();
    let (f_ids, pend_uris): (Vec<i64>, Vec<(String, String)>) = state
        .db
        .run(move |conn| {
            hub_invite::clear_invite(conn, &sid);
            let f_ids: Vec<i64> = conn
                .prepare("SELECT id, actor_uri FROM ap_followers WHERE slug = ?")?
                .query_map([&slug], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .filter_map(Result::ok)
                .filter(|(_, u)| hub_invite::is_hub_actor(&cfg, u))
                .map(|(id, _)| id)
                .collect();
            let pend: Vec<(String, String)> = conn
                .prepare("SELECT id, follower_uri FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending'")?
                .query_map([&slug], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .filter_map(Result::ok)
                .filter(|(_, u)| hub_invite::is_hub_actor(&cfg, u))
                .collect();
            for (pid, _) in &pend {
                follows_remove(conn, pid);
            }
            Ok((f_ids, pend))
        })
        .await
        .unwrap_or_default();
    let slug_c = site.get("slug").map(js::to_js_string).unwrap_or_default();
    for fid in f_ids {
        remove_follower(&state, &base, &slug_c, fid);
    }
    for (_, furi) in pend_uris {
        crate::ap::following::meld_niet_langer_volger(&state, &base, &slug_c, &furi);
    }
    let cfg2 = state.cfg.clone();
    let status = state
        .db
        .run(move |conn| Ok(hub_snapshot_local(conn, &cfg2, &base, &site)))
        .await
        .unwrap_or(Value::Null);
    let status = hub_snapshot(&state.cfg, status).await;
    json_reply(StatusCode::OK, json!({ "ok": true, "status": status }), &method, &hdrs)
}

pub async fn sent_follow_retract(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let actor_uri = body.get("actor_uri").map(js::to_js_string).unwrap_or_default();
    let fid = body.get("id").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let Some(slug) = slug else {
        return Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs);
    };
    match retract_follow_request(&state, &base, &slug, &actor_uri, &fid).await {
        Ok(_) => {
            let fb = if dashboard { format!("success={}", js::encode_uri_component("Verzoek ingetrokken")) } else { String::new() };
            connect_redirect(dashboard, &fb, "#sent-follow-requests", StatusCode::SEE_OTHER, &hdrs).finish(&method, &hdrs)
        }
        Err((code, _)) => {
            if !dashboard {
                let st = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
                Reply::new().status(st).end().finish(&method, &hdrs)
            } else {
                connect_redirect(
                    true,
                    &format!("error={}", js::encode_uri_component("Verzoek kon niet worden ingetrokken")),
                    "#sent-follow-requests",
                    StatusCode::SEE_OTHER,
                    &hdrs,
                )
                .finish(&method, &hdrs)
            }
        }
    }
}

pub async fn follow_request_decide(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    AxumPath(decision): AxumPath<String>,
    req: Request,
) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if decision != "approve" && decision != "deny" {
        return connect_redirect(dashboard, "", "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs);
    }
    let pid = body.get("id").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);

    enum Check {
        NoSite,
        Ward,
        Missing,
        Owner(String, String),
        Direct(String, JsRow),
    }

    let check = state
        .db
        .run(move |conn| -> rusqlite::Result<Check> {
            let Some(site) = load_site(conn, site_ref.as_ref())? else { return Ok(Check::NoSite) };
            let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
            if !list_guardians(conn, &slug).is_empty() {
                return Ok(Check::Ward);
            }
            let Some(pending) = follows_get_pending(conn, &pid) else {
                return Ok(Check::Missing);
            };
            if pending.str("ward_slug").as_deref() != Some(slug.as_str()) || pending.str("status").as_deref() != Some("pending") {
                return Ok(Check::Missing);
            }
            let id = pending.str("id").unwrap_or_default();
            if pending.str("quorum").as_deref() == Some("owner") {
                Ok(Check::Owner(slug, id))
            } else {
                Ok(Check::Direct(id, pending))
            }
        })
        .await;

    match check {
        Ok(Check::NoSite) => connect_redirect(dashboard, "", "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs),
        Ok(Check::Ward) => connect_redirect(
            dashboard,
            &format!("error={}", js::encode_uri_component("Volgverzoeken lopen via je guardians")),
            "",
            StatusCode::FOUND,
            &hdrs,
        )
        .finish(&method, &hdrs),
        Ok(Check::Missing) => connect_redirect(
            dashboard,
            &format!("error={}", js::encode_uri_component("Verzoek niet gevonden")),
            "",
            StatusCode::FOUND,
            &hdrs,
        )
        .finish(&method, &hdrs),
        Ok(Check::Owner(slug, id)) => {
            let (_, err) = decide_owner_follow_request(&state, &base, &slug, &id, if decision == "approve" { "approve" } else { "reject" }).await;
            let q = if err.is_some() {
                format!("error={}", js::encode_uri_component("Verzoek niet gevonden"))
            } else {
                format!(
                    "success={}",
                    js::encode_uri_component(if decision == "approve" { "Volger geaccepteerd" } else { "Verzoek geweigerd" })
                )
            };
            connect_redirect(dashboard, &q, "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs)
        }
        Ok(Check::Direct(id, pending)) => {
            if decision == "approve" {
                accept_gated_follow(&state, &base, &pending).await;
            } else {
                reject_gated_follow(&state, &base, &pending).await;
            }
            let _ = state.db.run(move |conn| { follows_remove(conn, &id); Ok(()) }).await;
            let msg = if decision == "approve" { "Volger geaccepteerd" } else { "Verzoek geweigerd" };
            connect_redirect(dashboard, &format!("success={}", js::encode_uri_component(msg)), "", StatusCode::FOUND, &hdrs)
                .finish(&method, &hdrs)
        }
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

#[allow(dead_code)]
fn _keep_map(_m: Map<String, Value>) {}
