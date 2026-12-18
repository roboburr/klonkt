//! Web Push endpoints (`src/routes/push.js`): `/push/*`.

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::{read_body, respond};
use crate::app::AppState;
use crate::i18n::{resolve_lang_with, t};
use crate::session::Session;
use crate::{js, push, settings};

/// `GET /push/vapid`.
pub async fn vapid(State(state): State<AppState>, req: Request) -> Response {
    let method = req.method().clone();
    let headers = req.headers().clone();
    let key = tokio::task::spawn_blocking(move || push::public_key(&state.cfg)).await.ok().flatten();
    match key {
        Some(k) => json_reply(StatusCode::OK, json!({ "publicKey": k }), &method, &headers),
        None => json_reply(StatusCode::SERVICE_UNAVAILABLE, json!({ "error": "push_unavailable" }), &method, &headers),
    }
}

/// `POST /push/subscribe`.
pub async fn subscribe(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let ready = tokio::task::spawn_blocking({
        let cfg = state.cfg.clone();
        move || push::push_ready(&cfg)
    })
    .await
    .unwrap_or(false);
    if !ready {
        return json_reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "error": "push_unavailable" }),
            &page.method,
            &page.headers,
        );
    }
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let sub = body.get("subscription").and_then(Value::as_object);
    let endpoint = sub.and_then(|s| s.get("endpoint")).map(js::to_js_string).unwrap_or_default();
    let keys = sub.and_then(|s| s.get("keys")).and_then(Value::as_object);
    let p256dh = keys.and_then(|k| k.get("p256dh")).map(js::to_js_string).unwrap_or_default();
    let auth = keys.and_then(|k| k.get("auth")).map(js::to_js_string).unwrap_or_default();
    let alerts = body.get("alerts").and_then(Value::as_object).cloned();
    let ua: String = body.get("uaLabel").map(js::to_js_string).unwrap_or_default().chars().take(120).collect();

    let ok = match state
        .db
        .run(move |conn| push::save_subscription(conn, &endpoint, &uid, &p256dh, &auth, alerts.as_ref(), Some(&ua)))
        .await
    {
        Ok(b) => b,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if !ok {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "bad_subscription" }), &page.method, &page.headers);
    }
    json_reply(StatusCode::OK, json!({ "ok": true }), &page.method, &page.headers)
}

/// `POST /push/unsubscribe`.
pub async fn unsubscribe(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let endpoint = body.get("endpoint").map(js::to_js_string).unwrap_or_default();
    if endpoint.is_empty() {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), &page.method, &page.headers);
    }
    let deleted = match state
        .db
        .run(move |conn| {
            let own: Option<String> = conn
                .query_row("SELECT user_id FROM push_subscriptions WHERE endpoint = ?", [&endpoint], |r| r.get(0))
                .ok();
            if own.as_deref() != Some(uid.as_str()) {
                return Ok(false);
            }
            push::delete_subscription(conn, &endpoint)
        })
        .await
    {
        Ok(b) => b,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if !deleted {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), &page.method, &page.headers);
    }
    json_reply(StatusCode::OK, json!({ "ok": true }), &page.method, &page.headers)
}

/// `POST /push/alerts`.
pub async fn alerts(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let endpoint = body.get("endpoint").map(js::to_js_string).unwrap_or_default();
    let alerts_obj = body.get("alerts").and_then(Value::as_object).cloned();
    if endpoint.is_empty() {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), &page.method, &page.headers);
    }
    let updated = match state
        .db
        .run(move |conn| {
            let own: Option<String> = conn
                .query_row("SELECT user_id FROM push_subscriptions WHERE endpoint = ?", [&endpoint], |r| r.get(0))
                .ok();
            if own.as_deref() != Some(uid.as_str()) {
                return Ok(false);
            }
            push::update_alerts(conn, &endpoint, &uid, alerts_obj.as_ref())
        })
        .await
    {
        Ok(b) => b,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if !updated {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "not_found" }), &page.method, &page.headers);
    }
    json_reply(StatusCode::OK, json!({ "ok": true }), &page.method, &page.headers)
}

/// `POST /push/test`.
pub async fn test_ping(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let u_lang = page.user.as_ref().and_then(|u| u.get("lang")).and_then(Value::as_str).map(str::to_owned);
    let sess_lang = page.session.as_ref().and_then(|s| s.get("lang"));
    let def_lang = state.cfg.default_lang.clone();
    let hdrs = page.headers.clone();
    let lang = state
        .db
        .run(move |conn| {
            let db_def = settings::get(conn, "default_lang", "")?;
            Ok(resolve_lang_with(sess_lang.as_ref(), u_lang.as_deref(), Some(&db_def), &def_lang, &hdrs))
        })
        .await
        .unwrap_or("nl");
    let sent = push::notify_user(
        &state.db,
        &state.cfg,
        &uid,
        "test",
        &t(lang, "push.n_test_t", &[]),
        &t(lang, "push.n_test_b", &[]),
        "/admin/push",
    )
    .await;
    json_reply(StatusCode::OK, json!({ "ok": true, "sent": sent }), &page.method, &page.headers)
}
