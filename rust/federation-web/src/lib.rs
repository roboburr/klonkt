//! HTTP-routes van de federation module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{discovery_routes, actors_routes, featured_routes, migration_routes, music_routes, notes_routes, inbox_routes, owa_routes};
