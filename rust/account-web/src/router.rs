//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::{account, pap_actor, pap_admin};

pub fn account_routes() -> Router<AppState> {
    Router::new()
        .route("/account", get(account::page))
        .route("/account/profile", post(account::profile))
        .route("/account/lang", post(account::lang))
        .route("/account/site", post(account::site))
        .route("/account/links", post(account::links))
        .route("/account/oauth/revoke", post(account::oauth_revoke))
        .route("/account/password", post(account::password))
        .route("/account/avatar", post(account::avatar).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/account/avatar/remove", post(account::avatar_remove))
}

pub fn actor_routes() -> Router<AppState> {
    Router::new()
        .route("/account/follow-requests", post(account::follow_requests))
        .route("/account/sent-follow-requests/retract", post(account::sent_follow_retract))
        .route("/account/actor/settings", post(pap_actor::settings))
        .route("/account/actor/move", post(pap_actor::move_post))
        .route("/account/actor/following.csv", get(pap_actor::following_csv_get))
        .route("/account/actor/following", post(pap_actor::following_import))
}

pub fn pap_admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin", get(pap_admin::root))
        .route("/admin/activity", get(pap_admin::activity))
        .route("/admin/accounts", get(pap_admin::accounts_open).post(pap_admin::accounts_create))
        .route("/admin/users", get(pap_admin::accounts_open))
        .route("/admin/accounts/{id}/review", post(pap_admin::account_review))
        .route("/admin/users/{id}/moderator", post(pap_admin::user_moderator))
        .route("/admin/users/{id}/suspension", post(pap_admin::user_suspension))
        .route("/admin/reports", get(pap_admin::reports))
        .route("/admin/reports/{id}/review", post(pap_admin::report_review))
        .route("/admin/reports/{id}/posts/{post_id}", post(pap_admin::report_post_action))
        .route("/admin/audit", get(pap_admin::audit))
        .route("/admin/storage", get(pap_admin::storage))
        .route("/admin/storage/thumbnails/clear", post(pap_admin::storage_clear))
        .route("/admin/community", get(pap_admin::community_get).post(pap_admin::community_post).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/stats", get(pap_admin::stats))
        .route("/admin/updates", get(pap_admin::updates))
        .route("/admin/manual", get(pap_admin::manual))
}
