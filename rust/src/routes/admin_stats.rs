//! Beheerstatistieken zonder cookies: `src/routes/admin-stats.js`
//! (`/admin/stats`, `/admin/stats/exclude-ip`).

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;

use super::admin_common::{Gate, access, forbidden_html, peer_ip};
use super::{query_param, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{premium_unlocked, render_page, row_object};
use crate::session::Session;
use crate::{js, page_data, stats};

/// `GET /admin/stats`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let days_q = query_param(parts.uri.query(), "days")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|d| matches!(d, 7 | 14 | 30 | 90))
        .unwrap_or(14);
    let my_ip = peer_ip(&state, &page);
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                return Ok(None);
            }
            let link_clicks: Vec<Value> = if let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) {
                conn.prepare("SELECT url, clicks FROM link_clicks WHERE site_id = ? AND clicks > 0 ORDER BY clicks DESC LIMIT 50")
                    .and_then(|mut stq| {
                        let rows = stq.query_map([sid], row_object)?;
                        Ok(rows.filter_map(Result::ok).map(Value::Object).collect())
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let excluded = stats::get_excluded_ips(conn);
            let ip_excluded = !my_ip.is_empty() && excluded.iter().any(|x| x == &my_ip);
            let data = page_data! {
                "pageTitleKey": "admin.t_stats",
                "bodyClass": "on-admin",
                "stats": stats::get_stats(conn, days_q)?,
                "linkClicks": link_clicks,
                "myIp": my_ip,
                "ipExcluded": ip_excluded,
            };
            Ok(Some(render_page(conn, &st, &p, StatusCode::OK, "pages/admin-stats", data)?))
        })
        .await;

    match res {
        Ok(Some(reply)) => reply.finish(&method, &hdrs),
        Ok(None) => forbidden_html("Statistieken is een premium-functie — koppel Patreon in Beheer → Instellingen.", &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/stats/exclude-ip`.
pub async fn exclude_ip(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let ip = peer_ip(&state, &page);
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            if !ip.is_empty() {
                let mut list = stats::get_excluded_ips(conn);
                if let Some(pos) = list.iter().position(|x| x == &ip) {
                    list.remove(pos);
                } else {
                    list.push(ip);
                }
                stats::set_excluded_ips(conn, &list)?;
            }
            Ok(Reply::redirect(StatusCode::FOUND, "/admin/stats", &hdrs))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
