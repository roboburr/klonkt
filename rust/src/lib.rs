//! Klonkt in Rust.
//!
//! Een big-bang-herschrijving van de Node-server (src/server.js): deze crate
//! groeit naast Node tot hij alles kan, en vervangt hem dan in één keer. Tot dat
//! moment draait hij tegen dezelfde SQLite-database en bedient hij dezelfde
//! URL's met hetzelfde antwoord. De aanpak en de volgorde staan in
//! docs/rust-rewrite.md.

pub mod ap;
pub mod app;
pub mod config;
pub mod db;
pub mod http;
pub mod identity_proof;
pub mod i18n;
pub mod js;
pub mod mail;
pub mod oauth;
pub mod password;
pub mod random;
pub mod render;
pub mod routes;
pub mod row;
pub mod session;
pub mod settings;
pub mod shell;
pub mod sites;
pub mod themes;
pub mod view;

pub use app::{App, AppState, app, router};
pub use config::Config;
pub use db::Db;
