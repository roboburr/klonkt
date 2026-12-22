//! HTTP-routes van de fedi module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{interactions_routes, moderation_routes};
