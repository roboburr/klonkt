//! HTTP-routes van de media module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{audio_routes, paid_routes};
