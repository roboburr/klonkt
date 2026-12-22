//! HTTP-routes van de admin module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{admin_routes, settings_routes};
