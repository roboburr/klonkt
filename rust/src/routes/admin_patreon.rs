//! Patreon-koppeling (licentieserver): `src/routes/admin-patreon.js`
//! (`/admin/patreon/connect`, `/admin/patreon/callback`, `/admin/patreon/disconnect`).

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;

use super::admin_common::{Gate, access};
use super::{query_param, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::session::Session;
use crate::{js, patreon};

fn redir(headers: &axum::http::HeaderMap, ok: bool, msg: &str) -> Reply {
    let k = if ok { "success" } else { "error" };
    Reply::redirect(StatusCode::FOUND, &format!("/admin/settings?{k}={}", js::encode_uri_component(msg)), headers)
}

/// `GET /admin/patreon/connect`.
pub async fn connect(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !patreon::premium_enabled(&state.cfg) {
        return Reply::redirect(StatusCode::FOUND, "/admin/settings", &page.headers).finish(&page.method, &page.headers);
    }
    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &page.headers).base_url);
    let ret = format!("{base}/admin/patreon/callback");
    let url = format!("{}/oauth/start?return={}", patreon::license_base(&state.cfg), js::encode_uri_component(&ret));
    Reply::redirect(StatusCode::FOUND, &url, &page.headers).finish(&page.method, &page.headers)
}

/// `GET /admin/patreon/callback`.
pub async fn callback(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !patreon::premium_enabled(&state.cfg) {
        return Reply::redirect(StatusCode::FOUND, "/admin/settings", &page.headers).finish(&page.method, &page.headers);
    }
    let q = parts.uri.query();
    if let Some(err) = query_param(q, "klonkt_error").filter(|s| !s.is_empty()) {
        let cents = query_param(q, "klonkt_support_cents")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        let msg = if err == "not_entitled" {
            format!(
                "Patreon gekoppeld, maar nog geen $16 lifetime (nu {:.2} aan steun). Steun de campagne en koppel opnieuw.",
                cents / 100.0
            )
        } else {
            "Patreon-koppeling mislukt.".into()
        };
        return redir(&page.headers, false, &msg).finish(&page.method, &page.headers);
    }
    let token = query_param(q, "klonkt_token").unwrap_or_default();
    let payload = match patreon::verify_entitlement_token(&state.cfg, &token).await {
        Ok(p) if p.get("entitled").is_some_and(crate::ap::is_truthy) => p,
        _ => return redir(&page.headers, false, "Patreon-token kon niet geverifieerd worden.").finish(&page.method, &page.headers),
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            patreon::store_entitlement(conn, &payload, &token)?;
            Ok(redir(&hdrs, true, "Patreon gekoppeld — premium is actief."))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `GET /admin/patreon/disconnect`.
pub async fn disconnect(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            patreon::clear_entitlement(conn)?;
            Ok(redir(&hdrs, true, "Patreon ontkoppeld."))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
