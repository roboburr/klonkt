//! HTTP-routes van de site module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{posts_routes};
