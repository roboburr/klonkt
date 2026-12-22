//! De app: gedeelde toestand en de router, in de volgorde van src/server.js.


use axum::Router;
use axum::extract::Request;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use tower::Layer;
use tower::util::{MapRequest, MapRequestLayer};

use crate::http::normalize_path;
use crate::http::security::security_headers;
use crate::routes::{self, actor, ap_extra, c2s, guard, inbox, oauth, outbox, owa, pages, pap_departure};
use crate::session;
pub use klonkt_core::app::AppState;

/// De routes, met de middleware van server.js eromheen. Lagen in axum draaien
/// van buiten naar binnen in omgekeerde volgorde van `.layer`: eerst de
/// beveiligingsheaders (helmet), dan de sessie, dan de ActivityPub-poort
/// (federatie aan, rate limit), dan de poort op `/ap/users/:slug` (bearer en
/// scope), dan wat een verkeerde methode op een bestaand pad doorgeeft aan de
/// rest van de app (`guard::fall_through`), dan de route. Om het geheel zit de
/// vertaling van axums 405 naar wat Express deed.
///
/// De routes staan in twee groepen, zoals in server.js: eerst de federatie en
/// de routes van OpenWebAuth, dan de middleware die `?owt=` inwisselt, dan de
/// rest van de app (en de terugval). Een GET op een ActivityPub-route raakt
/// `?owt=` dus niet aan; een GET op alles daarna wel.
pub fn router(state: AppState) -> Router {
    let pap = state.cfg.pap;
    let mut rest = Router::new()
        // Inloggen en accounts (routes/auth.js), voor zover het zonder pagina kan.
        .merge(klonkt_auth_web::auth_routes())
        // Accountbeheer (routes/account.js).
        .merge(klonkt_account_web::account_routes());
    if pap {
        rest = rest
            .merge(klonkt_account_web::actor_routes())
            .route("/account/delete", get(pap_departure::delete_page).post(pap_departure::delete_post))
            .route("/account/delete/ask", post(pap_departure::delete_ask))
            .route("/account/delete/cancel", post(pap_departure::delete_cancel))
            .route("/account/delete/move", post(pap_departure::delete_move))
            .route("/account/delete/now", post(pap_departure::delete_now))
            .route("/account/download/{what}", get(pap_departure::download))
            .merge(klonkt_account_web::pap_admin_routes());
    } else {
        if state.cfg.audio {
            rest = rest
                .merge(klonkt_admin_media_web::audio_admin_routes())
                .merge(klonkt_media_web::audio_routes());
        }
        rest = rest
            .merge(klonkt_admin_web::admin_routes())
            .merge(klonkt_admin_media_web::media_admin_routes())
            .merge(klonkt_admin_web::settings_routes())
            .merge(klonkt_media_web::paid_routes())
            .merge(klonkt_site_web::posts_routes())
            .merge(klonkt_fedi_web::interactions_routes())
            .merge(klonkt_social_web::news_routes())
            .merge(klonkt_fedi_web::moderation_routes())
            .merge(klonkt_social_web::push_routes());
    }
    let rest = rest
        .fallback(pages::fallback)
        .layer(from_fn_with_state(state.clone(), owa::redeem));
    let routes = Router::new()
        // ActivityPub: ontdekken (routes/activitypub.js).
        .merge(klonkt_federation_web::discovery_routes())
        // ActivityPub: de actor en zijn collecties.
        .merge(klonkt_federation_web::actors_routes())
        .route("/ap/users/{slug}/outbox", get(outbox::outbox).post(c2s::outbox_post))
        .merge(klonkt_federation_web::featured_routes())
        .route("/ap/users/{slug}/door", get(ap_extra::door_get).put(c2s::door_put).delete(c2s::door_delete))
        .merge(klonkt_c2s_web::open_doors_routes())
        .merge(klonkt_federation_web::migration_routes())
        .merge(klonkt_c2s_web::c2s_routes())
        // ActivityPub: de muziek.
        .merge(klonkt_federation_web::music_routes())
        // ActivityPub: de berichten en inboxen.
        .merge(klonkt_federation_web::notes_routes())
        .route("/ap/users/{slug}/inbox", get(c2s::inbox_get).post(inbox::user_inbox))
        .merge(klonkt_federation_web::inbox_routes())
        // OAuth 2.0 (routes/oauth.js).
        .route("/.well-known/oauth-authorization-server", get(oauth::metadata))
        .route("/oauth/register", post(oauth::register))
        .route("/oauth/authorize", get(oauth::authorize_get).post(oauth::authorize_post))
        .route("/oauth/token", post(oauth::token))
        // OpenWebAuth (routes/openwebauth.js): token-endpoint, aanmelden en
        // toestemming vóór `?owt=`/`?zid=` en de CSRF-poort.
        .merge(klonkt_federation_web::owa_routes())
        .route("/ws/views", get(crate::live::ws_views))
        .merge(rest)
        .layer(from_fn_with_state(state.clone(), guard::fall_through))
        .layer(from_fn_with_state(state.clone(), actor::users_gate))
        .layer(from_fn_with_state(state.clone(), routes::ap_gate))
        .layer(from_fn_with_state(state.clone(), session::layer))
        .layer(from_fn_with_state(state.clone(), security_headers))
        .with_state(state.clone());
    // Om de hele router heen, niet per route: zie routes::express_methods.
    Router::new().fallback_service(routes).layer(from_fn_with_state(state, routes::express_methods))
}

pub type App = MapRequest<Router, fn(Request) -> Request>;

/// De hele app zoals hij geserveerd wordt: het pad eerst genormaliseerd, zoals
/// Express het zou matchen, en dan pas de router.
pub fn app(state: AppState) -> App {
    MapRequestLayer::new(normalize_path as fn(Request) -> Request).layer(router(state))
}
