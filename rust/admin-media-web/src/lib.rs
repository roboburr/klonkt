//! HTTP-routes van de admin-media module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{audio_admin_routes, media_admin_routes};
