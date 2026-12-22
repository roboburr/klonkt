//! Gebruikersbeheer: `src/routes/admin-users.js`
//! (`/admin/users`, `/admin/users/:id/role`, `/admin/users/:id/delete`).

use axum::extract::{Extension, Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;

use super::admin_common::{Gate, access};
use super::{query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::js;
use crate::page_data;
use crate::render::{render_page, row_object};
use crate::session::Session;

fn god_count(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'god'", [], |r| r.get(0))
}

fn redirect_users(headers: &axum::http::HeaderMap, ok: bool, msg: &str) -> Reply {
    let key = if ok { "success" } else { "error" };
    Reply::redirect(StatusCode::FOUND, &format!("/admin/users?{key}={}", js::encode_uri_component(msg)), headers)
}

/// `GET /admin/users`.
pub async fn list(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT u.id, u.username, u.email, u.role, u.created_at, u.avatar_url, u.readonly,
                        (SELECT COUNT(*) FROM posts p WHERE p.author_id = u.id) AS post_count,
                        (SELECT COUNT(*) FROM sites s WHERE s.owner_id = u.id) AS site_count
                 FROM users u
                 ORDER BY u.created_at DESC",
            )?;
            let users: Vec<Value> = stmt.query_map([], row_object)?.filter_map(Result::ok).map(Value::Object).collect();
            let data = page_data! {
                "pageTitleKey": "admin.t_users",
                "bodyClass": "on-admin",
                "users": users,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-users", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/users/:id/role`.
pub async fn set_role(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let new_role = body.get("role").map(js::to_js_string).unwrap_or_default();
    if !matches!(new_role.as_str(), "kijker" | "member" | "admin" | "god") {
        return Reply::redirect(StatusCode::FOUND, "/admin/users?error=Invalid+role", &page.headers).finish(&page.method, &page.headers);
    }
    let self_id = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let target: Option<(String, String)> = conn
                .query_row("SELECT id, role FROM users WHERE id = ?", [&id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((tid, trole)) = target else {
                return Ok(Reply::redirect(StatusCode::FOUND, "/admin/users?error=User+not+found", &hdrs));
            };
            if tid == self_id && new_role != "god" {
                return Ok(redirect_users(&hdrs, false, "Cannot demote yourself"));
            }
            if trole == "god" && new_role != "god" && god_count(conn)? <= 1 {
                return Ok(redirect_users(&hdrs, false, "Cannot demote the only remaining god"));
            }
            conn.execute("UPDATE users SET role = ?, readonly = 0, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![new_role, id])?;
            Ok(redirect_users(&hdrs, true, "Role updated"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/users/:id/delete`.
pub async fn delete(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let self_id = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let target: Option<(String, String, String)> = conn
                .query_row("SELECT id, role, username FROM users WHERE id = ?", [&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((tid, trole, uname)) = target else {
                return Ok(Reply::redirect(StatusCode::FOUND, "/admin/users?error=User+not+found", &hdrs));
            };
            if tid == self_id {
                return Ok(redirect_users(&hdrs, false, "Cannot delete yourself"));
            }
            if trole == "god" && god_count(conn)? <= 1 {
                return Ok(redirect_users(&hdrs, false, "Cannot delete the only remaining god"));
            }
            let del_res = (|| -> rusqlite::Result<()> {
                let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
                let mut st = tx.prepare("SELECT id FROM sites WHERE owner_id = ?")?;
                let sids: Vec<String> = st.query_map([&id], |r| r.get(0))?.filter_map(Result::ok).collect();
                drop(st);
                for sid in &sids {
                    tx.execute("DELETE FROM comments WHERE post_id IN (SELECT id FROM posts WHERE site_id = ?)", [sid])?;
                    tx.execute("DELETE FROM posts WHERE site_id = ?", [sid])?;
                    tx.execute("DELETE FROM playlists WHERE site_id = ?", [sid])?;
                    tx.execute("DELETE FROM audio_tracks WHERE site_id = ?", [sid])?;
                    tx.execute("DELETE FROM site_members WHERE site_id = ?", [sid])?;
                    tx.execute("DELETE FROM sites WHERE id = ?", [sid])?;
                }
                tx.execute("DELETE FROM comments WHERE post_id IN (SELECT id FROM posts WHERE author_id = ?)", [&id])?;
                tx.execute("DELETE FROM posts WHERE author_id = ?", [&id])?;
                tx.execute("DELETE FROM comments WHERE author_id = ?", [&id])?;
                tx.execute("DELETE FROM site_members WHERE user_id = ?", [&id])?;
                tx.execute("DELETE FROM users WHERE id = ?", [&id])?;
                tx.commit()?;
                Ok(())
            })();
            match del_res {
                Ok(()) => Ok(redirect_users(&hdrs, true, &format!("Gebruiker verwijderd: {uname}"))),
                Err(_) => Ok(redirect_users(&hdrs, false, "Verwijderen mislukt (mogelijk gekoppelde data).")),
            }
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
