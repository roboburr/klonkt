//! HTTP-routes van de c2s module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{open_doors_routes, c2s_routes};
