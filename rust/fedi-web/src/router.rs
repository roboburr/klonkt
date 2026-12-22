//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::fedi;

pub fn interactions_routes() -> Router<AppState> {
    Router::new()
        .route("/posts/{slug}/fedi-reply", post(fedi::post_fedi_reply))
        .route("/posts/{slug}/fedi-react", post(fedi::post_fedi_react))
        .route("/authorize_interaction", get(fedi::interact_get).post(fedi::interact_post))
        .route("/authorize_interaction/vote", post(fedi::interact_vote))
        .route("/authorize_interaction/report", post(fedi::interact_report))
        .route("/authorize_interaction/like", post(fedi::interact_like))
        .route("/authorize_interaction/boost", post(fedi::interact_boost))
        .route("/authorize_interaction/follow", post(fedi::interact_follow))
        .route("/fediverse", get(fedi::redirect_messages))
        .route("/notifications", get(fedi::redirect_messages))
        .route("/following", get(fedi::redirect_connect))
        .route("/followers", get(fedi::redirect_connect))
}

pub fn moderation_routes() -> Router<AppState> {
    Router::new()
        .route("/fediverse/{id}/delete", post(fedi::fediverse_delete))
        .route("/fediverse/{id}/edit", post(fedi::fediverse_edit))
        .route("/interactions/{id}/remove", post(fedi::interaction_remove))
        .route("/interactions/{id}/report", post(fedi::interaction_report))
        .route("/followers/{id}/remove", post(fedi::follower_remove))
        .route("/connect/approve-followers", post(fedi::connect_approve_followers))
        .route("/connect/add-to-hub", post(fedi::connect_add_to_hub))
        .route("/hub/status", get(fedi::hub_status))
        .route("/hub/join", post(fedi::hub_join))
        .route("/hub/leave", post(fedi::hub_leave))
        .route("/sent-follow-requests/retract", post(fedi::sent_follow_retract))
        .route("/follow-requests/{decision}", post(fedi::follow_request_decide))
        .route("/blocking", get(fedi::blocking_page))
        .route("/blocking/add", post(fedi::blocking_add))
        .route("/blocking/remove", post(fedi::blocking_remove))
        .route("/boosts", get(fedi::boosts_page))
        .route("/boosts/undo", post(fedi::boosts_undo))
}
