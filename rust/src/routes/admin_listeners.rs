//! Beheer Luisteraars (`src/routes/admin-listeners.js`): `GET /admin/listeners`.

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;

use super::admin_common::{Gate, access};
use super::respond;
use crate::ap::music::luisteraars_lijst;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::render_page;
use crate::session::Session;
use crate::{js, page_data};

/// `GET /admin/listeners`.
pub async fn list(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(slug) = site.as_ref().and_then(|s| s.get("slug")).map(js::to_js_string) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("No site"));
            };
            let luisteraars = luisteraars_lijst(conn, &slug);
            let data = page_data! {
                "pageTitleKey": "admin.b_listeners",
                "bodyClass": "on-admin",
                "audioOn": st.cfg.audio,
                "luisteraars": luisteraars,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-listeners", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}
