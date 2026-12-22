//! Routehelpers die ook de domeinlogica nodig heeft.

pub mod guard;
pub mod ward_profile;
pub mod og;

pub mod admin_common;

use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use serde_json::{Map, Value};
use crate::http::body;
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;

/// Een fout uit de database wordt de foutpagina van server.js: in ontwikkeling
/// de melding, in productie alleen "Internal Server Error".
pub fn respond(state: &AppState, result: Result<Reply, DbError>, method: &Method, headers: &HeaderMap) -> Response {
    match result {
        Ok(reply) => reply.finish(method, headers),
        Err(e) => {
            tracing::error!("❌ Error: {e}");
            let body = if state.cfg.is_dev {
                format!("<pre>{}</pre>", e.to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
            } else {
                "Internal Server Error".into()
            };
            Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send(body).finish(method, headers)
        }
    }
}


/// De body van het verzoek, zoals bodyParser hem voor elke route las. Te groot
/// of onleesbaar: de foutpagina, met de status die bodyParser aan de fout gaf
/// (413, 400).
pub async fn read_body(
    state: &AppState,
    method: &Method,
    headers: &HeaderMap,
    raw: axum::body::Body,
) -> Result<Map<String, Value>, Response> {
    let bytes = match axum::body::to_bytes(raw, body::LIMIT).await {
        Ok(b) => b,
        Err(_) => {
            let e = DbError::Js("PayloadTooLargeError: request entity too large".into());
            return Err(with_status(respond(state, Err(e), method, headers), StatusCode::PAYLOAD_TOO_LARGE));
        }
    };
    body::parse(headers, &bytes)
        .map_err(|e| with_status(respond(state, Err(DbError::Js(e)), method, headers), StatusCode::BAD_REQUEST))
}

/// De foutpagina van server.js met de status van de fout zelf (`err.status`).
fn with_status(mut res: Response, status: StatusCode) -> Response {
    *res.status_mut() = status;
    res
}

/// Een routeparameter die `decodeURIComponent` niet kan lezen: Express gaf een
/// 400 uit de router, met de melding in ontwikkeling (Node toonde de stack).
pub fn bad_param(cfg: &crate::config::Config, raw: &str) -> Reply {
    let body = if cfg.is_dev {
        let msg = format!("URIError: Failed to decode param '{raw}'");
        format!("<pre>{}</pre>", msg.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
    } else {
        "Internal Server Error".into()
    };
    Reply::new().status(StatusCode::BAD_REQUEST).send(body)
}

const NOT_FOUND_HTML: &str = "<!doctype html><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><div style=\"font-family:system-ui;max-width:500px;margin:4rem auto;text-align:center;padding:2rem\"><h1 style=\"font-size:4rem;margin:0\">404</h1><p>Pagina niet gevonden</p><a href=\"/\">← Home</a></div>";

/// De kale 404 van server.js, voor als het renderen van pages/404 een fout
/// gooit (zie `pages::not_found`).
pub fn not_found_reply() -> Reply {
    Reply::new().status(StatusCode::NOT_FOUND).send(NOT_FOUND_HTML)
}

pub use klonkt_http::query_param;
