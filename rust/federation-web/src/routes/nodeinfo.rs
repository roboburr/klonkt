//! NodeInfo, uit src/routes/activitypub.js: de standaard-metadata waaraan
//! fediverse-tools Klonkt herkennen.
//!
//!   GET /.well-known/nodeinfo   waar het document staat
//!   GET /nodeinfo/2.1           het document

use axum::extract::State;
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use rusqlite::Connection;
use serde_json::json;

use super::respond;
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::sites::{enrollment_enabled, pap_site_visible};

pub async fn discovery(State(state): State<AppState>, method: Method, headers: HeaderMap) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    Reply::new()
        .content_type("application/json")
        .cache_control("public, max-age=3600")
        .send(
            json!({ "links": [{
                "rel": "http://nodeinfo.diaspora.software/ns/schema/2.1",
                "href": format!("{}/nodeinfo/2.1", origin.base_url),
            }] })
            .to_string(),
        )
        .finish(&method, &headers)
}

/// Het document. "users" zijn de openbare AP-actors (sites), niet de
/// accountrijen. Een telling die faalt is 0, zoals in Node.
pub fn nodeinfo_reply(conn: &Connection, cfg: &Config) -> rusqlite::Result<Reply> {
    let count = |sql: String| conn.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
    let users = count(format!(
        "SELECT COUNT(*) c FROM sites s WHERE (is_public IS NULL OR is_public = 1) AND {}",
        pap_site_visible(cfg.pap, "s.slug")
    ));
    let posts = count(format!(
        "SELECT COUNT(*) c FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.status = 'published' AND {}",
        pap_site_visible(cfg.pap, "s.slug")
    ));
    let open_registrations = enrollment_enabled(conn, cfg.pap, cfg.pap_enrollment)?;
    Ok(Reply::new().content_type("application/json; charset=utf-8").cache_control("public, max-age=600").send(
        json!({
            "version": "2.1",
            "software": { "name": "klonkt", "version": cfg.version, "repository": "https://github.com/roboburr/klonkt" },
            "protocols": ["activitypub"],
            "services": { "inbound": [], "outbound": [] },
            "openRegistrations": open_registrations,
            "usage": { "users": { "total": users }, "localPosts": posts },
            "metadata": { "nodeName": if cfg.pap { "Klonkt-PAP" } else { "Klonkt" } },
        })
        .to_string(),
    ))
}

pub async fn nodeinfo(State(state): State<AppState>, method: Method, headers: HeaderMap) -> Response {
    let cfg = state.cfg.clone();
    let result = state.db.run(move |conn| nodeinfo_reply(conn, &cfg)).await;
    respond(&state, result, &method, &headers)
}
