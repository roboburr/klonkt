//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::{admin, admin_extras, admin_migrate, admin_paid, admin_patreon, admin_seo, admin_settings, admin_sites, admin_stats, admin_updates, admin_users};

pub fn admin_routes() -> Router<AppState> {
    Router::new()
        .route("/admin", get(admin::index))
        .route("/admin/handleiding", get(admin::handleiding))
}

pub fn settings_routes() -> Router<AppState> {
    Router::new()
        .route("/admin/migrate", get(admin_migrate::page))
        .route("/admin/migrate/pull", post(admin_migrate::pull))
        .route("/admin/migrate/aliases", post(admin_migrate::aliases))
        .route("/admin/migrate/export", get(admin_migrate::export))
        .route("/admin/migrate/import", post(admin_migrate::import).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/users", get(admin_users::list))
        .route("/admin/users/{id}/role", post(admin_users::set_role))
        .route("/admin/users/{id}/delete", post(admin_users::delete))
        .route("/admin/sites/upload-photo", post(admin_sites::upload_photo).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/sites", get(admin_sites::list))
        .route("/admin/sites/new", get(admin_sites::new_form))
        .route("/admin/sites/create", post(admin_sites::create))
        .route("/admin/sites/{slug}/edit", get(admin_sites::edit_form))
        .route("/admin/sites/{slug}/save", post(admin_sites::save))
        .route("/admin/sites/{slug}/move", post(admin_sites::move_post))
        .route("/admin/sites/{slug}/make-primary", post(admin_sites::make_primary))
        .route("/admin/sites/{slug}/delete", post(admin_sites::delete))
        .route("/admin/settings", get(admin_settings::page).post(admin_settings::save).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/admin/settings/smtp", post(admin_settings::smtp))
        .route("/admin/settings/footer", post(admin_settings::footer))
        .route("/admin/settings/ap", post(admin_settings::ap_mode))
        .route("/admin/settings/smtp/test", post(admin_settings::smtp_test))
        .route("/admin/seo", get(admin_seo::form).post(admin_seo::save))
        .route("/admin/seo/api/musicbrainz", get(admin_seo::mb_search))
        .route("/admin/seo/api/musicbrainz/terugweg", get(admin_seo::mb_backlink))
        .route("/admin/stats", get(admin_stats::page))
        .route("/admin/stats/exclude-ip", post(admin_stats::exclude_ip))
        .route("/admin/updates", get(admin_updates::page))
        .route("/admin/updates/status", get(admin_updates::status))
        .route("/admin/updates/run", post(admin_updates::run_post))
        .route("/admin/patreon/connect", get(admin_patreon::connect))
        .route("/admin/patreon/callback", get(admin_patreon::callback))
        .route("/admin/patreon/disconnect", get(admin_patreon::disconnect))
        .route("/admin/paid", get(admin_paid::page).post(admin_paid::save))
        .route("/admin/paid/connect", get(admin_paid::connect))
        .route("/admin/paid/disconnect", post(admin_paid::disconnect))
        .route("/admin/epk", get(admin_extras::epk_get).post(admin_extras::epk_post))
        .route("/admin/newsletter", get(admin_extras::newsletter_get))
        .route("/admin/newsletter/send", post(admin_extras::newsletter_send))
        .route("/admin/shows", get(admin_extras::shows_get).post(admin_extras::shows_post))
        .route("/admin/shows/toggle", post(admin_extras::shows_toggle))
        .route("/admin/shows/{id}/delete", post(admin_extras::shows_delete))
        .route("/admin/push", get(admin_extras::push_page))
}
