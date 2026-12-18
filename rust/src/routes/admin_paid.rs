//! Betaalde posts configuratie (`src/routes/admin-paid.js`): `/admin/paid/*`.

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;

use super::admin_common::{Gate, access, forbidden_html};
use super::{query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::paid::{self, OwnerConfigPatch};
use crate::render::{premium_unlocked, render_page};
use crate::session::Session;
use crate::{js, page_data};

fn redirect_uri(state: &AppState, headers: &axum::http::HeaderMap) -> String {
    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, headers).base_url);
    format!("{base}/paid/callback")
}

/// `GET /admin/paid`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let saved = query_param(q, "saved").as_deref() == Some("1");
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let ruri = redirect_uri(&state, &page.headers);

    enum GateOut {
        Denied,
        NoSite,
        Ok(Reply),
    }

    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                return Ok(GateOut::Denied);
            }
            let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(GateOut::NoSite);
            };
            let status = paid::owner_status(conn, &st.cfg, &sid)?;
            let ready = paid::crypto_box_ready(&st.cfg);
            let data = page_data! {
                "pageJs": "admin-paid",
                "pageTitleKey": "apaid.t",
                "bodyClass": "on-admin",
                "status": status,
                "secretReady": ready,
                "redirectUri": ruri,
                "saved": saved,
                "error": error,
            };
            Ok(GateOut::Ok(render_page(conn, &st, &p, StatusCode::OK, "pages/admin-paid", data)?))
        })
        .await;

    match res {
        Ok(GateOut::Ok(reply)) => reply.finish(&method, &hdrs),
        Ok(GateOut::Denied) => forbidden_html("Betaalde posts is een premium-functie: koppel Patreon in Beheer, Instellingen.", &method, &hdrs),
        Ok(GateOut::NoSite) => Reply::new().status(StatusCode::BAD_REQUEST).send("Geen site.").finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/paid`.
pub async fn save(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let h_c = hdrs.clone();

    enum SaveOut {
        Denied,
        NoSite,
        Ok(Reply),
    }

    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                return Ok(SaveOut::Denied);
            }
            let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(SaveOut::NoSite);
            };
            if !paid::crypto_box_ready(&st.cfg) {
                return Ok(SaveOut::Ok(Reply::redirect(
                    StatusCode::FOUND,
                    &format!(
                        "/admin/paid?error={}",
                        js::encode_uri_component("De encryptiesleutel kon niet worden aangemaakt of gelezen (schrijfrechten op de opslagmap?); secrets kunnen niet veilig worden opgeslagen.")
                    ),
                    &h_c,
                )));
            }
            let opt_trim = |k: &str| -> Option<String> {
                let s = js::trim(&body.get(k).map(js::to_js_string).unwrap_or_default()).to_owned();
                (!s.is_empty()).then_some(s)
            };
            let eur = js::trim(&body.get("default_min_eur").map(js::to_js_string).unwrap_or_default()).replace(',', ".");
            let cents = (!eur.is_empty()).then(|| eur.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| (n * 100.0).round() as i64)).flatten();
            let patch = OwnerConfigPatch {
                client_id: opt_trim("client_id"),
                client_secret: opt_trim("client_secret"),
                campaign_id: opt_trim("campaign_id"),
                access_token: opt_trim("access_token"),
                refresh_token: opt_trim("refresh_token"),
                token_exp: None,
                default_min_cents: cents,
                patreon_url: Some(opt_trim("patreon_url")),
            };
            match paid::save_owner_config(conn, &st.cfg, &sid, patch) {
                Ok(()) => Ok(SaveOut::Ok(Reply::redirect(StatusCode::FOUND, "/admin/paid?saved=1", &h_c))),
                Err(e) => Ok(SaveOut::Ok(Reply::redirect(
                    StatusCode::FOUND,
                    &format!("/admin/paid?error={}", js::encode_uri_component(&e)),
                    &h_c,
                ))),
            }
        })
        .await;

    match res {
        Ok(SaveOut::Ok(reply)) => reply.finish(&method, &hdrs),
        Ok(SaveOut::Denied) => forbidden_html("Betaalde posts is een premium-functie: koppel Patreon in Beheer, Instellingen.", &method, &hdrs),
        Ok(SaveOut::NoSite) => Reply::new().status(StatusCode::BAD_REQUEST).send("Geen site.").finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/paid/disconnect`.
pub async fn disconnect(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let h_c = hdrs.clone();
    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                return Ok(None);
            }
            if let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) {
                paid::disconnect_owner_config(conn, &sid)?;
                Ok(Some(Reply::redirect(StatusCode::FOUND, "/admin/paid?saved=1", &h_c)))
            } else {
                Ok(Some(Reply::new().status(StatusCode::BAD_REQUEST).send("Geen site.")))
            }
        })
        .await;

    match res {
        Ok(Some(reply)) => reply.finish(&method, &hdrs),
        Ok(None) => forbidden_html("Betaalde posts is een premium-functie: koppel Patreon in Beheer, Instellingen.", &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}
