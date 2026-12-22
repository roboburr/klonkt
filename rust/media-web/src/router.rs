//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::{audio, paid};

pub fn audio_routes() -> Router<AppState> {
    Router::new()
        .route("/audio/stream/{filename}", get(audio::stream))
        .route("/audio/track/{id}/post", get(audio::track_post))
}

pub fn paid_routes() -> Router<AppState> {
    Router::new()
        .route("/paid/link", get(paid::link))
        .route("/paid/callback", get(paid::callback))
        .route("/paid/register", post(paid::register))
        .route("/paid/challenge", get(paid::challenge))
        .route("/paid/unlock", post(paid::unlock))
}
