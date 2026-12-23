//! De gedeelde domeinlogica van Klonkt, apart compileerbaar.

pub mod app;
pub mod assets;
pub mod routes;
pub mod access;
pub mod archive_export;
pub mod archive_import;
pub mod http;
pub mod hub_catalog;
pub mod hub_invite;
pub mod i18n;
pub mod live;
pub mod mail;
pub mod oauth;
pub mod paid;
pub mod pap;
pub mod pap_departure;
pub mod patreon;
pub mod push;
pub mod render;
pub mod scheduler;
pub mod session;
pub mod setup_code;
pub mod stats;
pub mod video_converter;
pub mod video_store;
pub mod view;

pub use app::AppState;
pub use config::Config;
pub use db::Db;

pub use klonkt_foundation::{dates, html_sanitize, random};

pub use klonkt_config::config;

pub use klonkt_identity::{identity_proof, passkey, password};

pub use klonkt_storage::{db, row, schema, settings, sites};

pub use klonkt_presentation::{themes, platforms, embed};

pub use klonkt_content::{cards, markdown, note_render, post_body, shell};

pub use klonkt_federation::ap;

pub use klonkt_media::{audio_transcode, media_privacy, music_meta, musicbrainz, playlists, thumbnails, video_transcode};

pub use klonkt_social::{activity_log, interactions, inbox, messages, poll_view};

pub mod js {
    pub use klonkt_foundation::js::*;
    pub use klonkt_storage::sql_compat::{sql_date_iso, sql_to_number};
}
