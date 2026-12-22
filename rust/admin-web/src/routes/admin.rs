//! Admin-startpagina en handleiding: `src/routes/admin.js` (`/admin`, `/admin/handleiding`).

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use klonkt_storage::sites::owned_site;
use super::admin_common::{Gate, access, forbidden_html};
use super::respond;
use crate::ap::music::iso_sql;
use crate::app::AppState;
use crate::render::{PageRequest, primary_site, render_page, row_object};
use crate::session::Session;
use crate::{js, page_data, sites};

fn site_posts(conn: &Connection, site_id: &str, limit: i64) -> rusqlite::Result<Vec<Value>> {
    let order = iso_sql("COALESCE(updated_at, published_at, created_at)");
    let sql = format!(
        "SELECT slug, title, status, published_at, created_at, updated_at
         FROM posts WHERE site_id = ?
         ORDER BY (status != 'published') DESC, {order} DESC
         LIMIT ?"
    );
    let mut st = conn.prepare(&sql)?;
    let rows = st.query_map(params![site_id, limit], row_object)?;
    let mut out = Vec::new();
    for r in rows {
        let mut m = r?;
        let slug = m.get("slug").and_then(Value::as_str).unwrap_or("").to_owned();
        let is_draft = m.get("status").and_then(Value::as_str) != Some("published");
        m.insert("isDraft".into(), json!(is_draft));
        m.insert("editUrl".into(), json!(format!("/posts/{slug}/edit")));
        m.insert("viewUrl".into(), json!(format!("/{slug}")));
        out.push(Value::Object(m));
    }
    Ok(out)
}

/// `GET /admin`.
pub async fn index(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let role = page.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str).unwrap_or("").to_owned();
    let user_val = page.user.clone();
    let st = state.clone();
    let p: PageRequest = page.clone();

    if role != "god" && role != "kijker" {
        let hdrs = page.headers.clone();
        let method = page.method.clone();
        let res = state
            .db
            .run(move |conn| {
                let Some(my_site) = owned_site(conn, user_val.as_ref())? else {
                    return Ok(None);
                };
                let sid = my_site.get("id").map(js::to_js_string).unwrap_or_default();
                let posts_tot: i64 = conn.query_row("SELECT COUNT(*) FROM posts WHERE site_id = ?", [&sid], |r| r.get(0))?;
                let pub_tot: i64 = conn.query_row("SELECT COUNT(*) FROM posts WHERE site_id = ? AND status = 'published'", [&sid], |r| r.get(0))?;
                let posts = site_posts(conn, &sid, 60)?;
                let data = page_data! {
                    "pageTitleKey": "admin.t_hub",
                    "bodyClass": "on-admin",
                    "mySite": my_site,
                    "mine": json!({ "posts": posts_tot, "published": pub_tot }),
                    "posts": posts,
                };
                Ok(Some(render_page(conn, &st, &p, StatusCode::OK, "pages/my-site", data)?))
            })
            .await;
        return match res {
            Ok(Some(reply)) => reply.finish(&method, &hdrs),
            Ok(None) => forbidden_html("Geen beheer beschikbaar voor dit account.", &method, &hdrs),
            Err(e) => respond(&state, Err(e), &method, &hdrs),
        };
    }

    let res = state
        .db
        .run(move |conn| {
            let primary = primary_site(conn)?.map(Value::Object);
            let users_c: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
            let sites_c: i64 = conn.query_row("SELECT COUNT(*) FROM sites", [], |r| r.get(0))?;
            let posts_c: i64 = conn.query_row("SELECT COUNT(*) FROM posts", [], |r| r.get(0))?;
            let pub_c: i64 = conn.query_row("SELECT COUNT(*) FROM posts WHERE status = 'published'", [], |r| r.get(0))?;
            let circles_on = sites::ap_enabled(conn)?;
            let posts = if let Some(ref s) = primary {
                let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
                site_posts(conn, &sid, 60)?
            } else {
                Vec::new()
            };
            let data = page_data! {
                "pageTitleKey": "admin.t_admin",
                "bodyClass": "on-admin",
                "circlesOn": circles_on,
                "primarySite": primary.unwrap_or(Value::Null),
                "stats": json!({ "users": users_c, "sites": sites_c, "posts": posts_c, "published": pub_c }),
                "posts": posts,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `GET /admin/handleiding`.
pub async fn handleiding(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let data = page_data! {
                "pageJs": "admin-help",
                "pageTitleKey": "admin.t_manual",
                "bodyClass": "on-admin",
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-help", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
