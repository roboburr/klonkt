//! `POST /ap/users/:slug/inbox` en `POST /ap/inbox` (`routes/activitypub.js`).

use std::net::SocketAddr;

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, OriginalUri, Path, Request, State};
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::Response;
use serde_json::{Map, Value};

use crate::ap::inbox::handle_inbox;
use crate::ap::signers::acting_as;
use crate::ap::transport::SignedRequest;
use crate::app::AppState;
use crate::db::DbError;
use crate::http::rate_limit::TOO_MANY;
use crate::http::reply::Reply;
use crate::http::request::{Origin, client_key};

use super::respond;

fn is_ap_json_content_type(headers: &HeaderMap) -> bool {
    let ct = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let media = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(
        media.as_str(),
        "application/activity+json" | "application/ld+json" | "application/json"
    )
}

async fn inbox_common(state: AppState, slug_param: Option<String>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method;
    let headers = parts.headers;
    let orig_url = parts
        .extensions
        .get::<OriginalUri>()
        .map(|u| u.0.to_string())
        .unwrap_or_else(|| parts.uri.to_string());
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);

    let key = client_key(&state.cfg, &headers, peer);
    let hit = state.ap_inbox_limiter.hit(&key);
    if hit.limited {
        let mut res = Reply::new()
            .status(StatusCode::TOO_MANY_REQUESTS)
            .send(TOO_MANY)
            .finish(&method, &headers);
        hit.apply(res.headers_mut());
        return res;
    }

    let mut json_body = Value::Object(Map::new());
    let mut verified_raw = Vec::new();
    if is_ap_json_content_type(&headers) {
        let Ok(raw_body) = to_bytes(body, 1024 * 1024).await else {
            let e = DbError::Js("PayloadTooLargeError: request entity too large".into());
            let mut res = respond(&state, Err(e), &method, &headers);
            *res.status_mut() = StatusCode::PAYLOAD_TOO_LARGE;
            hit.apply(res.headers_mut());
            return res;
        };
        if !raw_body.is_empty() {
            let text = String::from_utf8_lossy(&raw_body);
            if !matches!(text.trim_start_matches([' ', '\t', '\n', '\r']).chars().next(), Some('{' | '[')) {
                let mut res = respond(
                    &state,
                    Err(DbError::Js("SyntaxError: Unexpected token in JSON".into())),
                    &method,
                    &headers,
                );
                *res.status_mut() = StatusCode::BAD_REQUEST;
                hit.apply(res.headers_mut());
                return res;
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(v @ Value::Object(_)) | Ok(v @ Value::Array(_)) => {
                    json_body = v;
                    verified_raw = raw_body.to_vec();
                }
                Ok(_) => {
                    verified_raw = raw_body.to_vec();
                }
                Err(e) => {
                    let mut res = respond(&state, Err(DbError::Js(format!("SyntaxError: {e}"))), &method, &headers);
                    *res.status_mut() = StatusCode::BAD_REQUEST;
                    hit.apply(res.headers_mut());
                    return res;
                }
            }
        }
    }

    let signed_req = SignedRequest {
        method: method.as_str().to_owned(),
        original_url: orig_url,
        headers: headers.clone(),
        raw_body: verified_raw,
        json_body: Some(json_body.clone()),
    };
    let base = Origin::of(&state.cfg, &headers).base_url;
    let acting_slugs: Vec<String> = slug_param.iter().cloned().collect();
    let reason = if slug_param.is_some() { "eigen inbox" } else { "gedeelde inbox" };
    let code = acting_as(acting_slugs, reason, async {
        handle_inbox(&state, &base, &signed_req, json_body, slug_param.as_deref(), None).await
    })
    .await;

    let mut res = Reply::new()
        .status(StatusCode::from_u16(code).unwrap_or(StatusCode::ACCEPTED))
        .end()
        .finish(&method, &headers);
    hit.apply(res.headers_mut());
    res
}

/// `POST /ap/users/:slug/inbox`.
pub async fn user_inbox(State(state): State<AppState>, Path(slug): Path<String>, req: Request) -> Response {
    inbox_common(state, Some(slug), req).await
}

/// `POST /ap/inbox`.
pub async fn shared_inbox(State(state): State<AppState>, req: Request) -> Response {
    inbox_common(state, None, req).await
}
