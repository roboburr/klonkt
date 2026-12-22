//! HTTP-routes van de auth module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{auth_routes};
