//! HTTP-routes van de account module.

pub mod routes;
pub(crate) use klonkt_core::*;

mod router;
pub use router::{account_routes, actor_routes, pap_admin_routes};
