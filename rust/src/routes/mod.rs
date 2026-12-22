//! De routes. Elke module zegt bovenaan uit welk Node-bestand hij komt.
//!
//! Vorm: een route-functie is synchroon en krijgt een `&Connection`, net als de
//! better-sqlite3-code waar hij uit komt, en geeft een [`Reply`] terug. De
//! async-handler eromheen haalt alleen het verzoek uit elkaar en draait die
//! functie via [`crate::db::Db::run`].


use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ALLOW, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use std::net::SocketAddr;

use crate::app::AppState;
use crate::http::rate_limit::TOO_MANY;
use crate::http::reply::Reply;
use crate::http::request::client_key;
use crate::sites;

pub use klonkt_core::routes::{query_param, respond, read_body, bad_param, not_found_reply, guard, ward_profile, og, admin_common};
pub use klonkt_auth_web::routes::{auth, reset, signup};
pub use klonkt_account_web::routes::{account, pap_actor, pap_admin};
pub use klonkt_federation_web::routes::{actor, ap_extra, inbox, music, nodeinfo, notes, outbox, owa, webfinger};
pub use klonkt_c2s_web::routes::{c2s};
pub use klonkt_social_web::routes::{hub, messages, news, push};
pub use klonkt_fedi_web::routes::{fedi};
pub use klonkt_media_web::routes::{audio, paid};
pub use klonkt_static_web::routes::{static_files};
pub use klonkt_guardian_web::routes::{guardian};
pub use klonkt_site_web::routes::{circle, feeds, listings, posts, premium, search, site_files};
pub use klonkt_admin_web::routes::{admin, admin_extras, admin_migrate, admin_paid, admin_patreon, admin_seo, admin_settings, admin_sites, admin_stats, admin_updates, admin_users};
pub use klonkt_admin_media_web::routes::{admin_audio, admin_listeners, admin_media, admin_playlists};
pub mod oauth;
pub mod pap_departure;
pub mod pages;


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
