//! Registratie van de HTTP-routes.

use axum::Router;
use klonkt_core::AppState;
use axum::routing::{get, post};
use crate::routes::{hub, messages, news, push};

pub fn news_routes() -> Router<AppState> {
    Router::new()
        .route("/connect", get(news::connect_page))
        .route("/news", get(news::news_page))
        .route("/news/follow", post(news::news_follow))
        .route("/news/unfollow", post(news::news_unfollow))
        .route("/news/autoboost", post(news::news_autoboost))
        .route("/news/like", post(news::news_like))
        .route("/news/boost", post(news::news_boost))
        .route("/news/vote", post(news::news_vote))
        .route("/news/following.csv", get(news::following_csv_get))
        .route("/news/following/import", post(news::following_import).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/news/media", get(news::news_media))
        .route("/news/preview", get(messages::preview_page))
        .route("/news/preview/revisions", get(messages::preview_revisions))
        .route("/hub", get(hub::hub_page))
        .route("/hub/audio", get(hub::hub_audio))
        .route("/hub/recent", get(hub::hub_recent))
        .route("/hub/played", post(hub::hub_played))
        .route("/messages", get(messages::messages_page))
        .route("/messages/read", post(messages::messages_read))
        .route("/messages/guardianship", post(messages::messages_guardianship))
        .route("/messages/quick-reply", post(messages::messages_quick_reply))
        .route("/messages/reply", post(messages::messages_reply))
}

pub fn push_routes() -> Router<AppState> {
    Router::new()
        .route("/push/vapid", get(push::vapid))
        .route("/push/subscribe", post(push::subscribe))
        .route("/push/unsubscribe", post(push::unsubscribe))
        .route("/push/alerts", post(push::alerts))
        .route("/push/test", post(push::test_ping))
}
