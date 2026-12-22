//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::{admin_audio, admin_listeners, admin_media, admin_playlists};

pub fn audio_admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/audio", get(admin_audio::list))
        .route("/admin/audio/upload", post(admin_audio::upload).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/audio/cleanup", get(admin_audio::cleanup_get).post(admin_audio::cleanup_post))
        .route("/admin/audio/create-link", post(admin_audio::create_link))
        .route("/admin/audio/api/albums", get(admin_audio::api_albums))
        .route("/admin/audio/api/{id}", get(admin_audio::api_get).post(admin_audio::api_update))
        .route("/admin/audio/api/{id}/cover", post(admin_audio::api_cover).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/audio/api/{id}/replace-audio", post(admin_audio::api_replace_audio).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/audio/{id}/downloadable", post(admin_audio::toggle_downloadable))
        .route("/admin/audio/{id}/fedi-open", post(admin_audio::fedi_open))
        .route("/admin/audio/{id}/delete", post(admin_audio::delete_track))
        .route("/admin/playlists", get(admin_playlists::page))
        .route("/admin/playlists/api/list", get(admin_playlists::api_list))
        .route("/admin/playlists/api/tracks", get(admin_playlists::api_tracks))
        .route("/admin/playlists/api", post(admin_playlists::api_create))
        .route("/admin/playlists/api/{id}", get(admin_playlists::api_get).post(admin_playlists::api_update))
        .route("/admin/playlists/api/{id}/delete", post(admin_playlists::api_delete))
        .route("/admin/playlists/api/{id}/cover", post(admin_playlists::api_cover).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/listeners", get(admin_listeners::list))
}

pub fn media_admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/media", get(admin_media::images))
        .route("/admin/media/videos", get(admin_media::videos))
        .route("/admin/media/videos/delete", post(admin_media::delete_video))
        .route("/admin/media/delete", post(admin_media::delete_image))
        .route("/admin/media/cleanup", post(admin_media::cleanup))
}
