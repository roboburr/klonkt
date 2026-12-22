//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{any, get, post};
use crate::routes::{actor, ap_extra, inbox, music, nodeinfo, notes, owa, webfinger};

pub fn discovery_routes() -> Router<AppState> {
    Router::new()
        .route("/.well-known/host-meta", get(webfinger::host_meta))
        .route("/.well-known/host-meta.json", get(webfinger::host_meta_json))
        .route("/.well-known/webfinger", get(webfinger::webfinger))
        .route("/.well-known/nodeinfo", get(nodeinfo::discovery))
        .route("/nodeinfo/2.1", get(nodeinfo::nodeinfo))
}

pub fn actors_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}", get(actor::actor))
        .route("/ap/users/{slug}/followers", get(actor::followers))
        .route("/ap/users/{slug}/following", get(actor::following))
}

pub fn featured_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}/featured", get(notes::featured))
        .route("/ap/users/{slug}/follow", get(ap_extra::follow_page))
        .route("/ap/users/{slug}/follow-qr.png", get(ap_extra::follow_qr))
}

pub fn migration_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}/migration", get(ap_extra::migration))
        .route("/ap/users/{slug}/moves", get(ap_extra::moves))
}

pub fn music_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/users/{slug}/playlists", get(music::playlists))
        .route("/ap/users/{slug}/tracks", get(music::tracks))
        .route("/ap/users/{slug}/library", get(music::library))
        .route("/ap/users/{slug}/library/followers", get(music::library_followers))
        .route("/ap/users/{slug}/tracks/{id}", get(music::track))
        .route("/ap/users/{slug}/posts/{id}/tracks", get(music::post_tracks))
        .route("/ap/users/{slug}/playlists/{id}", get(music::playlist))
}

pub fn notes_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/notes/{id}", get(notes::note))
        .route("/ap/notes/{id}/replies", get(notes::replies))
}

pub fn inbox_routes() -> Router<AppState> {
    Router::new()
        .route("/ap/inbox", post(inbox::shared_inbox))
}

pub fn owa_routes() -> Router<AppState> {
    Router::new()
        .route("/owa/token", any(owa::token))
        .route("/owa/login", post(owa::login))
        .route("/magic", get(owa::magic_page).post(owa::magic_post))
        .route("/owa/logout", get(owa::logout))
}
