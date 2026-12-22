//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::get;
use crate::routes::{auth, reset, signup};

pub fn auth_routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", get(auth::login_page).post(auth::login))
        .route("/auth/admin", get(auth::admin_page))
        .route("/auth/register", get(auth::register_page).post(signup::register))
        .route("/auth/enroll", get(signup::enroll_page).post(signup::enroll))
        .route("/auth/reset-request", get(auth::reset_request_page).post(reset::request))
        .route("/auth/reset/{token}", get(reset::page).post(reset::apply))
        .route("/auth/logout", get(auth::logout).post(auth::logout))
}
