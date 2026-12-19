//! De routes. Elke module zegt bovenaan uit welk Node-bestand hij komt.
//!
//! Vorm: een route-functie is synchroon en krijgt een `&Connection`, net als de
//! better-sqlite3-code waar hij uit komt, en geeft een [`Reply`] terug. De
//! async-handler eromheen haalt alleen het verzoek uit elkaar en draait die
//! functie via [`crate::db::Db::run`].

pub mod account;
pub mod actor;
pub mod admin;
pub mod admin_audio;
pub mod admin_common;
pub mod admin_extras;
pub mod admin_listeners;
pub mod admin_media;
pub mod admin_migrate;
pub mod admin_paid;
pub mod admin_patreon;
pub mod admin_playlists;
pub mod admin_seo;
pub mod admin_settings;
pub mod admin_sites;
pub mod admin_stats;
pub mod admin_updates;
pub mod admin_users;
pub mod ap_extra;
pub mod audio;
pub mod auth;
pub mod c2s;
pub mod circle;
pub mod fedi;
pub mod feeds;
pub mod guard;
pub mod guardian;
pub mod hub;
pub mod inbox;
pub mod listings;
pub mod messages;
pub mod music;
pub mod news;
pub mod nodeinfo;
pub mod notes;
pub mod oauth;
pub mod og;
pub mod outbox;
pub mod owa;
pub mod pages;
pub mod paid;
pub mod pap_actor;
pub mod pap_admin;
pub mod pap_departure;
pub mod posts;
pub mod premium;
pub mod push;
pub mod reset;
pub mod search;
pub mod site_files;
pub mod static_files;
pub mod signup;
pub mod ward_profile;
pub mod webfinger;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ALLOW, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::{Map, Value};
use std::net::SocketAddr;

use crate::app::AppState;
use crate::db::DbError;
use crate::http::body;
use crate::http::rate_limit::TOO_MANY;
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::sites;

/// Een queryparameter zoals Express (qs) hem aan de route gaf en de route hem met
/// `String(...)` las: herhaald (`?a=1&a=2`) wordt het `1,2`.
pub fn query_param(raw: Option<&str>, name: &str) -> Option<String> {
    let raw = raw?;
    let array = format!("{name}[]");
    let values: Vec<String> = url::form_urlencoded::parse(raw.as_bytes())
        .filter(|(k, _)| k == name || *k == array)
        .map(|(_, v)| v.into_owned())
        .collect();
    (!values.is_empty()).then(|| values.join(","))
}

/// Een fout uit de database wordt de foutpagina van server.js: in ontwikkeling
/// de melding, in productie alleen "Internal Server Error".
pub fn respond(state: &AppState, result: Result<Reply, DbError>, method: &Method, headers: &HeaderMap) -> Response {
    match result {
        Ok(reply) => reply.finish(method, headers),
        Err(e) => {
            tracing::error!("❌ Error: {e}");
            let body = if state.cfg.is_dev {
                format!("<pre>{}</pre>", e.to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
            } else {
                "Internal Server Error".into()
            };
            Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send(body).finish(method, headers)
        }
    }
}

/// De body van het verzoek, zoals bodyParser hem voor elke route las. Te groot
/// of onleesbaar: de foutpagina, met de status die bodyParser aan de fout gaf
/// (413, 400).
pub async fn read_body(
    state: &AppState,
    method: &Method,
    headers: &HeaderMap,
    raw: axum::body::Body,
) -> Result<Map<String, Value>, Response> {
    let bytes = match axum::body::to_bytes(raw, body::LIMIT).await {
        Ok(b) => b,
        Err(_) => {
            let e = DbError::Js("PayloadTooLargeError: request entity too large".into());
            return Err(with_status(respond(state, Err(e), method, headers), StatusCode::PAYLOAD_TOO_LARGE));
        }
    };
    body::parse(headers, &bytes)
        .map_err(|e| with_status(respond(state, Err(DbError::Js(e)), method, headers), StatusCode::BAD_REQUEST))
}

/// De foutpagina van server.js met de status van de fout zelf (`err.status`).
fn with_status(mut res: Response, status: StatusCode) -> Response {
    *res.status_mut() = status;
    res
}

/// Een routeparameter die `decodeURIComponent` niet kan lezen: Express gaf een
/// 400 uit de router, met de melding in ontwikkeling (Node toonde de stack).
pub fn bad_param(cfg: &crate::config::Config, raw: &str) -> Reply {
    let body = if cfg.is_dev {
        let msg = format!("URIError: Failed to decode param '{raw}'");
        format!("<pre>{}</pre>", msg.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
    } else {
        "Internal Server Error".into()
    };
    Reply::new().status(StatusCode::BAD_REQUEST).send(body)
}

const NOT_FOUND_HTML: &str = "<!doctype html><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><div style=\"font-family:system-ui;max-width:500px;margin:4rem auto;text-align:center;padding:2rem\"><h1 style=\"font-size:4rem;margin:0\">404</h1><p>Pagina niet gevonden</p><a href=\"/\">← Home</a></div>";

/// De kale 404 van server.js, voor als het renderen van pages/404 een fout
/// gooit (zie `pages::not_found`).
fn not_found_reply() -> Reply {
    Reply::new().status(StatusCode::NOT_FOUND).send(NOT_FOUND_HTML)
}

/// Express kent geen 405. Een bestaand pad met een andere methode valt daar door
/// naar de 404, behalve OPTIONS: daarop antwoordt de router zelf met 200 en de
/// methoden die het pad wel kent, in de Allow-header en als body. axum geeft in
/// beide gevallen een 405 met die Allow-header; deze laag maakt er het
/// Express-antwoord van.
///
/// Hij hoort om de hele router heen: axum zet Allow pas buiten de lagen die per
/// route draaien. De headers die die lagen al zetten (helmet, rate limit) gaan
/// mee, want in Node stonden die er ook al.
pub async fn express_methods(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let original = req.extensions().get::<axum::extract::OriginalUri>().map_or_else(|| req.uri().clone(), |o| o.0.clone());
    let mut res = next.run(req).await;
    if res.status() != StatusCode::METHOD_NOT_ALLOWED {
        // axum zet Allow op alles wat de terugval van een bestaande route
        // geeft, ook als een poort ervoor al weigerde (een POST op de outbox
        // zonder schrijfrecht: 403). Express noemt de methoden alleen bij
        // OPTIONS, en geen route van ons zet de header zelf.
        res.headers_mut().remove(ALLOW);
        return res;
    }
    let parts = res.into_parts().0;
    let mut kept = parts.headers;
    kept.remove(CONTENT_LENGTH);
    kept.remove(CONTENT_TYPE);
    kept.remove(axum::http::header::ETAG);
    let allow = kept.remove(ALLOW);
    if method == Method::OPTIONS {
        let allow = allow.as_ref().and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        return Reply::with_headers(kept).set(ALLOW, &allow).send(allow).finish(&method, &headers);
    }
    // De 404 van server.js, in de shell, met de sessie en de nonce van dit
    // verzoek (die de lagen hierbinnen op het antwoord zetten).
    let session = parts.extensions.get::<crate::session::Session>().cloned();
    let nonce = parts.extensions.get::<crate::http::security::CspNonce>().map(|n| n.0.clone()).unwrap_or_default();
    let page = crate::render::PageRequest::new(&method, &headers, &original, session.as_ref(), &nonce);
    let st = state.clone();
    let result = state.db.run(move |conn| pages::not_found(conn, &st, &page)).await.map(|r| r.with_kept(kept));
    respond(&state, result, &method, &headers)
}

/// De paden onder `apReadLimiter`. Express matcht een `use`-pad per segment en
/// zonder op hoofdletters te letten: `/ap` en `/ap/...`, niet `/apple`.
fn under_ap_limit(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    ["/ap", "/.well-known", "/nodeinfo"]
        .iter()
        .any(|prefix| p == *prefix || p.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/')))
}

/// Wat de ActivityPub-router van Node voor zijn routes deed: is de federatie uit
/// (`ap_enabled = '0'`), dan bestaan WebFinger, NodeInfo en /ap/* niet; anders
/// geldt de rate limit voor de federatiepaden.
pub async fn ap_gate(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if !under_ap_limit(req.uri().path()) {
        return next.run(req).await;
    }
    let (method, headers) = (req.method().clone(), req.headers().clone());
    match state.db.run(sites::ap_enabled).await {
        Ok(true) => {}
        // Federatie uit: de router van Node werd overgeslagen en de rest van de
        // app kreeg het verzoek. Op deze paden vindt die niets, op de content
        // negotiation na.
        Ok(false) => {
            // Ook OpenWebAuth: die keek naar `?owt=` en `?zid=` na de federatie.
            let owa_act = owa::middleware_action(&req);
            let page = crate::render::PageRequest::from_parts(&method, &headers, req.uri(), req.extensions());
            if let Some(act) = owa_act {
                return owa::run_action(&state, act).await;
            }
            return pages::page_reply(&state, page).await;
        }
        Err(e) => return respond(&state, Err(e), &method, &headers),
    }
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let hit = state.ap_read_limiter.hit(&client_key(&state.cfg, &headers, peer));
    let mut res = if hit.limited {
        Reply::new().status(StatusCode::TOO_MANY_REQUESTS).send(TOO_MANY).finish(&method, &headers)
    } else {
        next.run(req).await
    };
    if !res.headers().contains_key("ratelimit-limit") {
        hit.apply(res.headers_mut());
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_queryparameter_als_express_hem_gaf() {
        assert_eq!(query_param(Some("resource=acct%3Aa%40b"), "resource").as_deref(), Some("acct:a@b"));
        assert_eq!(query_param(Some("resource=a+b"), "resource").as_deref(), Some("a b"));
        assert_eq!(query_param(Some("resource=a&resource=b"), "resource").as_deref(), Some("a,b"));
        assert_eq!(query_param(Some("x=1"), "resource"), None);
        assert_eq!(query_param(None, "resource"), None);
    }

    #[test]
    fn de_rate_limit_geldt_per_padsegment() {
        assert!(under_ap_limit("/ap"));
        assert!(under_ap_limit("/ap/users/kid"));
        assert!(under_ap_limit("/.well-known/webfinger"));
        assert!(under_ap_limit("/NODEINFO/2.1"));
        assert!(!under_ap_limit("/apple"));
        assert!(!under_ap_limit("/"));
        assert!(!under_ap_limit("/assets/app.css"));
    }
}
