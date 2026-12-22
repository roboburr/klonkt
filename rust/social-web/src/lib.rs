//! HTTP-routes van de social module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{news_routes, push_routes};
