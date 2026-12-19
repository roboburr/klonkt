//! Klonkt in Rust.
//!
//! Een big-bang-herschrijving van de Node-server (src/server.js): deze crate
//! groeit naast Node tot hij alles kan, en vervangt hem dan in één keer. Tot dat
//! moment draait hij tegen dezelfde SQLite-database en bedient hij dezelfde
//! URL's met hetzelfde antwoord. De aanpak en de volgorde staan in
//! docs/rust-rewrite.md.

pub mod access;
pub mod activity_log;
pub mod ap;
pub mod app;
pub mod archive_export;
pub mod archive_import;
pub mod audio_transcode;
pub mod background;
pub mod cards;
pub mod config;
pub mod dates;
pub mod db;
pub mod embed;
pub mod html_sanitize;
pub mod http;
pub mod hub_catalog;
pub mod hub_invite;
pub mod identity_proof;
pub mod i18n;
pub mod inbox;
pub mod interactions;
pub mod js;
pub mod live;
pub mod mail;
pub mod messages;
pub mod markdown;
pub mod music_meta;
pub mod musicbrainz;
pub mod note_render;
pub mod oauth;
pub mod paid;
pub mod passkey;
pub mod pap;
pub mod pap_departure;
pub mod password;
pub mod patreon;
pub mod platforms;
pub mod playlists;
pub mod poll_view;
pub mod post_body;
pub mod push;
pub mod random;
pub mod render;
pub mod routes;
pub mod row;
pub mod schema;
pub mod session;
pub mod settings;
pub mod shell;
pub mod stats;
pub mod sites;
pub mod themes;
pub mod thumbnails;
pub mod view;

pub use app::{App, AppState, app, router};
pub use config::Config;
pub use db::Db;
