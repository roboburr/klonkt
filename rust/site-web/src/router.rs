//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::posts;

pub fn posts_routes() -> Router<AppState> {
    Router::new()
        .route("/posts/upload-image", post(posts::upload_image).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/posts/upload-reply-media", post(posts::upload_reply_media).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/posts/new", get(posts::new_form))
        .route("/posts/create", post(posts::create))
        .route("/posts/{slug}/edit", get(posts::edit_form))
        .route("/posts/{slug}/save", post(posts::save))
        .route("/posts/{slug}/delete", post(posts::delete))
}
