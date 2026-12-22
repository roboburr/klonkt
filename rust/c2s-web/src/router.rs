//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::c2s;

pub fn open_doors_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}/openDoors", get(c2s::open_doors_get).put(c2s::open_doors_put))
}

pub fn c2s_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}/conversations", get(c2s::conversations))
        .route("/ap/users/{slug}/messages", get(c2s::messages))
        .route("/ap/users/{slug}/liked", get(c2s::liked))
        .route("/ap/users/{slug}/blocked", get(c2s::blocked))
        .route("/ap/users/{slug}/follow-requests", get(c2s::follow_requests))
        .route("/ap/users/{slug}/sent-follow-requests", get(c2s::sent_follow_requests))
        .route("/ap/users/{slug}/queues/offers", get(c2s::queue_offers))
        .route("/ap/users/{slug}/queues/follows", get(c2s::queue_follows))
        .route("/ap/users/{slug}/queues/outgoing-follows", get(c2s::queue_outgoing_follows))
        .route("/ap/users/{slug}/queues/wards", get(c2s::queue_wards))
        .route("/ap/users/{slug}/queues/guardians", get(c2s::queue_guardians))
        .route("/ap/users/{slug}/queues/help", get(c2s::queue_help))
        .route("/ap/users/{slug}/log", get(c2s::log_get))
        .route("/ap/users/{slug}/card", get(c2s::card))
        .route("/ap/users/{slug}/thread", get(c2s::thread))
        .route("/ap/users/{slug}/object", get(c2s::object))
        .route("/ap/users/{slug}/chain", get(c2s::chain))
        .route("/ap/users/{slug}/actors/refresh", post(c2s::actors_refresh))
        .route("/ap/users/{slug}/identityProofs", post(c2s::identity_proofs_post).delete(c2s::identity_proofs_delete))
        .route(
            "/ap/users/{slug}/uploadMedia",
            post(c2s::upload_media).layer(axum::extract::DefaultBodyLimit::disable()),
        )
}
