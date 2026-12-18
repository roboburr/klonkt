//! PAP instantiebeheer en moderatie (`src/routes/pap-admin.js`):
//! `/admin/*` wanneer `KLONKT_MODE=pap`.

use axum::extract::{Extension, FromRequest, Multipart, Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::{guard, query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::pap::{
    audit_action_labels, clear_pap_thumbnails, create_pending_account, get_pap_community, moderate_reported_post, pap_directory,
    pap_management_role_for, pap_storage_usage, read_pap_activity, read_pap_audit, report_targets, review_pap_account, save_pap_community,
    set_pap_account_suspended, set_pap_moderator, set_pap_report_reviewed,
};
use crate::render::{PageRequest, render_page, row_object};
use crate::session::Session;
use crate::{js, page_data};

const MAX_GRAPHIC_BYTES: usize = 5 * 1024 * 1024;
const MAX_FIELD_BYTES: usize = 24 * 1024;
const MAX_PARTS: usize = 8;

fn tools_menu() -> Value {
    json!({
        "storage": "Storage management",
        "community": "Community",
        "stats": "Stats",
        "updates": "Updates",
        "manual": "Manual",
    })
}

fn tab_title(tab: &str) -> &'static str {
    match tab {
        "storage" => "Storage management",
        "community" => "Community",
        "stats" => "Stats",
        "updates" => "Updates",
        "manual" => "Manual",
        "reports" => "Flagged posts",
        "audit" => "Audit log",
        _ => "Activity",
    }
}

struct AdminCtx {
    page: PageRequest,
    uid: String,
    role: String,
    selected: Option<Value>,
}

async fn gate(
    state: &AppState,
    session: &Session,
    req: Request,
    admin_only: bool,
) -> Result<(AdminCtx, axum::http::request::Parts, axum::body::Body), Response> {
    let (parts, body) = req.into_parts();
    let page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if let Some(r) = guard::rest_of_app(state, &page).await {
        return Err(r);
    }
    if let Some(r) = guard::require_auth(Some(session), &parts.uri, &parts.headers) {
        return Err(r.finish(&parts.method, &parts.headers));
    }
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let uid_c = uid.clone();
    let role_opt = match state.db.run(move |conn| pap_management_role_for(conn, &uid_c)).await {
        Ok(Some(r)) => r,
        Ok(None) => return Err(Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers)),
        Err(e) => return Err(respond(state, Err(e), &page.method, &page.headers)),
    };
    if admin_only && role_opt != "administrator" {
        return Err(Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers));
    }

    let q = parts.uri.query();
    let account_q = query_param(q, "account");
    let raw_count = q
        .map(|s| url::form_urlencoded::parse(s.as_bytes()).filter(|(k, _)| k == "account" || k == "account[]").count())
        .unwrap_or(0);
    let selected = if let Some(acc) = account_q.filter(|s| !s.is_empty()) {
        if role_opt != "administrator" {
            return Err(Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers));
        }
        if raw_count > 1 {
            return Err(Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&page.method, &page.headers));
        }
        let sel = state
            .db
            .run(move |conn| conn.query_row("SELECT id, username FROM users WHERE id = ?", [&acc], row_object).optional())
            .await;
        match sel {
            Ok(Some(s)) => Some(Value::Object(s)),
            Ok(None) => return Err(Reply::new().status(StatusCode::NOT_FOUND).end().finish(&page.method, &page.headers)),
            Err(e) => return Err(respond(state, Err(e), &page.method, &page.headers)),
        }
    } else {
        None
    };
    Ok((AdminCtx { page, uid, role: role_opt, selected }, parts, body))
}

fn view_url(view: &str, account: Option<&str>, report_status: Option<&str>, audit_category: Option<&str>, before: Option<&str>) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    if let Some(a) = account.filter(|s| !s.is_empty()) {
        ser.append_pair("account", a);
    }
    if view == "reports"
        && let Some(st) = report_status.filter(|s| !s.is_empty())
    {
        ser.append_pair("status", st);
    }
    if view == "audit"
        && let Some(cat) = audit_category.filter(|s| !s.is_empty())
    {
        ser.append_pair("category", cat);
    }
    if let Some(b) = before.filter(|s| !s.is_empty()) {
        ser.append_pair("before", b);
    }
    let qs = ser.finish();
    if qs.is_empty() { format!("/admin/{view}") } else { format!("/admin/{view}?{qs}") }
}

fn show(conn: &Connection, state: &AppState, ctx: &AdminCtx, status: StatusCode, tab: &str, extra: Map<String, Value>) -> rusqlite::Result<Reply> {
    let is_admin = ctx.role == "administrator";
    let accounts = if is_admin { pap_directory(conn)? } else { Vec::new() };
    let sel_id = ctx.selected.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str);
    let selected = sel_id
        .and_then(|sid| accounts.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(sid)).cloned())
        .unwrap_or(Value::Null);
    let sel_str = selected.get("id").and_then(Value::as_str);
    let rep_status = extra.get("reportStatus").and_then(Value::as_str);
    let aud_cat = extra.get("auditCategory").and_then(Value::as_str);
    let before = query_param(ctx.page.raw_uri.split_once('?').map(|(_, q)| q), "before");
    let return_view = view_url(tab, sel_str, rep_status, aud_cat, before.as_deref());

    let mut data = page_data! {
        "pageTitle": tab_title(tab),
        "bodyClass": "on-special on-pap-management",
        "noStore": true,
        "liveTopic": if is_admin { "pap-admin" } else { "pap-mod" },
        "tab": tab,
        "isAdmin": is_admin,
        "toolsMenu": tools_menu(),
        "accounts": accounts,
        "selected": selected,
        "currentPath": ctx.page.raw_uri.clone(),
        "returnView": return_view,
        "openAccounts": false,
        "error": Value::Null,
    };
    for (k, v) in extra {
        data.insert(k, v);
    }
    render_page(conn, state, &ctx.page, status, "pages/pap-admin", data)
}

fn after_action(headers: &axum::http::HeaderMap, body: &Map<String, Value>, fallback: &str, anchor: &str) -> Reply {
    const PAGES: [&str; 8] = ["activity", "reports", "audit", "storage", "community", "stats", "updates", "manual"];
    let from = body.get("from").and_then(Value::as_str);
    let dest = from
        .filter(|f| {
            PAGES
                .iter()
                .any(|p| *f == format!("/admin/{p}") || f.starts_with(&format!("/admin/{p}?")))
        })
        .unwrap_or(fallback);
    Reply::redirect(StatusCode::SEE_OTHER, &format!("{dest}{anchor}"), headers)
}

fn base_of(state: &AppState, page: &PageRequest) -> String {
    Origin::of(&state.cfg, &page.headers).base_url
}

fn report_view(conn: &Connection, report: &Value, base: &str) -> Value {
    let mut m = report.as_object().cloned().unwrap_or_default();
    let targets: Vec<Value> = report_targets(conn, report, base)
        .into_iter()
        .map(|t| {
            let mut tm = t.as_object().cloned().unwrap_or_default();
            let mut nb = tm.get("preview").and_then(Value::as_object).cloned().unwrap_or_default();
            if let Some(p) = tm.get("post").and_then(Value::as_object) {
                nb.insert("nsfw".into(), p.get("nsfw").cloned().unwrap_or(Value::Null));
                nb.insert("cw".into(), p.get("content_warning").cloned().unwrap_or(Value::Null));
            }
            tm.insert("nb".into(), Value::Object(nb));
            Value::Object(tm)
        })
        .collect();
    m.insert("targets".into(), Value::Array(targets));
    Value::Object(m)
}

fn show_activity(conn: &Connection, state: &AppState, ctx: &AdminCtx, status: StatusCode, mut extra: Map<String, Value>) -> rusqlite::Result<Reply> {
    let before = query_param(ctx.page.raw_uri.split_once('?').map(|(_, q)| q), "before").unwrap_or_default();
    let sel = ctx.selected.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str);
    let Some((raw_entries, next)) = read_pap_activity(conn, sel, &before)? else {
        return Ok(Reply::new().status(StatusCode::BAD_REQUEST).end());
    };
    let base = base_of(state, &ctx.page);
    let entries: Vec<Value> = raw_entries
        .into_iter()
        .map(|row| {
            if row.get("kind").and_then(Value::as_i64) == Some(0) {
                report_view(conn, &row, &base)
            } else {
                row
            }
        })
        .collect();
    extra.insert("entries".into(), Value::Array(entries));
    extra.insert("next".into(), next.map(Value::from).unwrap_or(Value::Null));
    extra.insert("older".into(), json!(!before.is_empty()));
    extra.insert("auditActionLabels".into(), audit_action_labels());
    show(conn, state, ctx, status, "activity", extra)
}

/// `GET /admin`.
pub async fn root(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let to = if ctx.role == "administrator" { "/admin/activity" } else { "/admin/reports" };
    Reply::redirect(StatusCode::FOUND, to, &ctx.page.headers).finish(&ctx.page.method, &ctx.page.headers)
}

/// `GET /admin/activity`.
pub async fn activity(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| show_activity(conn, &st, &ctx, StatusCode::OK, Map::new()))
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /admin/accounts` & `GET /admin/users`.
pub async fn accounts_open(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let mut extra = Map::new();
            extra.insert("openAccounts".into(), json!(true));
            show_activity(conn, &st, &ctx, StatusCode::OK, extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/accounts`.
pub async fn accounts_create(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            match create_pending_account(conn, &body, Some(&ctx.uid))? {
                Ok(_) => Ok(after_action(&ctx.page.headers, &body, "/admin/accounts", "")),
                Err((code, err)) => {
                    let mut extra = Map::new();
                    extra.insert("openAccounts".into(), json!(true));
                    extra.insert("error".into(), json!(err));
                    show_activity(conn, &st, &ctx, StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST), extra)
                }
            }
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/accounts/:id/review`.
pub async fn account_review(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let status = body.get("status").and_then(Value::as_str).unwrap_or("").to_owned();
    if status != "approved" && status != "rejected" {
        return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers);
    }
    let res = state
        .db
        .run(move |conn| {
            if !review_pap_account(conn, &id, &status, &ctx.uid)? {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            }
            Ok(after_action(&ctx.page.headers, &body, "/admin/accounts", ""))
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/users/:id/moderator`.
pub async fn user_moderator(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let mod_flag = match body.get("moderator").and_then(Value::as_str) {
        Some("0") => false,
        Some("1") => true,
        _ => return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers),
    };
    let res = state
        .db
        .run(move |conn| {
            if !set_pap_moderator(conn, &id, mod_flag, &ctx.uid)? {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            }
            Ok(after_action(&ctx.page.headers, &body, "/admin/users", ""))
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/users/:id/suspension`.
pub async fn user_suspension(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let suspend = match body.get("action").and_then(Value::as_str) {
        Some("suspend") => true,
        Some("restore") => false,
        _ => return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers),
    };
    let res = state
        .db
        .run(move |conn| {
            let st = set_pap_account_suspended(conn, &id, suspend, &ctx.uid)?;
            if st == 303 {
                Ok(after_action(&ctx.page.headers, &body, "/admin/users", ""))
            } else {
                Ok(Reply::new().status(StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_REQUEST)).end())
            }
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /admin/reports`.
pub async fn reports(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, parts, _body) = match gate(&state, &session, req, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let q = parts.uri.query();
    let status = query_param(q, "status").unwrap_or_default();
    if !matches!(status.as_str(), "" | "pending" | "reviewed") {
        return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers);
    }
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let seen: Option<i64> = if status.is_empty() { None } else { Some(i64::from(status == "reviewed")) };
            let account = ctx.selected.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str);
            let mut stmt = conn.prepare(
                "SELECT * FROM ap_reports
                 WHERE (:account IS NULL OR slug IN (SELECT slug FROM sites WHERE owner_id = :account))
                   AND (:seen IS NULL OR coalesce(seen, 0) = :seen)
                 ORDER BY created_at DESC, id DESC",
            )?;
            let base = base_of(&st, &ctx.page);
            let moderator = ctx.role == "moderator";
            let mut list = Vec::new();
            let rows = stmt.query_map(rusqlite::named_params! { ":account": account, ":seen": seen }, row_object)?;
            for r in rows.filter_map(Result::ok) {
                let vis = report_view(conn, &Value::Object(r), &base);
                if moderator && vis.get("targets").and_then(Value::as_array).is_none_or(Vec::is_empty) {
                    continue;
                }
                list.push(vis);
                if list.len() == 100 {
                    break;
                }
            }
            let mut extra = Map::new();
            extra.insert("reports".into(), Value::Array(list));
            extra.insert("reportStatus".into(), json!(status));
            show(conn, &st, &ctx, StatusCode::OK, "reports", extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/reports/:id/review`.
pub async fn report_review(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let seen = match body.get("seen").and_then(Value::as_str) {
        Some("0") => false,
        Some("1") => true,
        _ => return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers),
    };
    let base = base_of(&state, &ctx.page);
    let res = state
        .db
        .run(move |conn| {
            let report = id
                .parse::<i64>()
                .ok()
                .and_then(|rid| conn.query_row("SELECT * FROM ap_reports WHERE id = ?", [rid], row_object).optional().ok().flatten())
                .map(Value::Object);
            let Some(rep) = report else { return Ok(Reply::new().status(StatusCode::NOT_FOUND).end()) };
            if ctx.role == "moderator" && report_targets(conn, &rep, &base).is_empty() {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            }
            let rid = rep.get("id").and_then(Value::as_i64).unwrap_or(0);
            set_pap_report_reviewed(conn, rid, seen, &ctx.uid)?;
            Ok(after_action(&ctx.page.headers, &body, "/admin/reports", ""))
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/reports/:id/posts/:postId`.
pub async fn report_post_action(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path((id, post_id)): Path<(String, String)>,
    req: Request,
) -> Response {
    let (ctx, _parts, raw_body) = match gate(&state, &session, req, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let body = match read_body(&state, &method, &headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let action = body.get("action").and_then(Value::as_str).unwrap_or("").to_owned();
    if !matches!(action.as_str(), "warning" | "hide" | "delete") {
        return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers);
    }
    let warning: String = body
        .get("warning")
        .and_then(Value::as_str)
        .map(js::trim)
        .unwrap_or("")
        .chars()
        .take(500)
        .collect();
    if action == "warning" && warning.is_empty() {
        return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers);
    }
    if action == "delete" && body.get("confirm").and_then(Value::as_str) != Some("1") {
        return Reply::new().status(StatusCode::BAD_REQUEST).end().finish(&method, &headers);
    }
    let base = base_of(&state, &ctx.page);
    let b_c = base.clone();
    let pid_c = post_id.clone();
    let lookup = state
        .db
        .run(move |conn| {
            let Some(rep) = id
                .parse::<i64>()
                .ok()
                .and_then(|rid| conn.query_row("SELECT * FROM ap_reports WHERE id = ?", [rid], row_object).optional().ok().flatten())
                .map(Value::Object)
            else {
                return Ok(None);
            };
            let target = report_targets(conn, &rep, &b_c).into_iter().find(|t| {
                t.get("id").and_then(Value::as_str) == Some(pid_c.as_str())
                    && t.get("post").is_some_and(|p| !p.is_null())
            });
            Ok(target.map(|t| (rep, t)))
        })
        .await;
    let (rep, target) = match lookup {
        Ok(Some(x)) => x,
        Ok(None) => return Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &headers),
        Err(e) => return respond(&state, Err(e), &method, &headers),
    };
    let post_status = target
        .get("post")
        .and_then(|p| p.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if post_status != "published" && action != "delete" {
        return Reply::new().status(StatusCode::CONFLICT).end().finish(&method, &headers);
    }
    let rep_id = rep.get("id").and_then(Value::as_i64).unwrap_or(0);
    let rep_slug = rep.get("slug").and_then(Value::as_str).unwrap_or("").to_owned();
    let uri = target.get("uri").and_then(Value::as_str).unwrap_or("").to_owned();
    if let Err(e) = moderate_reported_post(
        &state,
        &base,
        rep_id,
        &rep_slug,
        &post_id,
        &uri,
        post_status == "published",
        &ctx.uid,
        &action,
        &warning,
    )
    .await
    {
        return respond(&state, Err(e), &method, &headers);
    }
    after_action(&headers, &body, "/admin/reports", &format!("#report-{rep_id}")).finish(&method, &headers)
}

/// `GET /admin/audit`.
pub async fn audit(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let q = parts.uri.query();
    let category = query_param(q, "category").unwrap_or_default();
    let before = query_param(q, "before").unwrap_or_default();
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let sel = ctx.selected.as_ref().and_then(|s| s.get("id")).and_then(Value::as_str);
            let Some(mut extra) = read_pap_audit(conn, &category, &before, sel)? else {
                return Ok(Reply::new().status(StatusCode::BAD_REQUEST).end());
            };
            extra.insert("auditActionLabels".into(), audit_action_labels());
            show(conn, &st, &ctx, StatusCode::OK, "audit", extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /admin/storage`.
pub async fn storage(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let cleared = query_param(parts.uri.query(), "cleared").as_deref() == Some("1");
    let cfg = state.cfg.clone();
    let usage = tokio::task::spawn_blocking(move || pap_storage_usage(&cfg)).await.unwrap_or_default();
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let mut extra = Map::new();
            extra.insert("storage".into(), Value::Array(usage));
            extra.insert("cleared".into(), json!(cleared));
            show(conn, &st, &ctx, StatusCode::OK, "storage", extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/storage/thumbnails/clear`.
pub async fn storage_clear(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let cfg = state.cfg.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || clear_pap_thumbnails(&cfg)).await.unwrap_or_else(|e| Err(e.to_string())) {
        return respond(&state, Err(crate::db::DbError::Js(e)), &ctx.page.method, &ctx.page.headers);
    }
    Reply::redirect(StatusCode::SEE_OTHER, "/admin/storage?cleared=1", &ctx.page.headers).finish(&ctx.page.method, &ctx.page.headers)
}

/// `GET /admin/community`.
pub async fn community_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let saved = query_param(parts.uri.query(), "saved").as_deref() == Some("1");
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let mut extra = Map::new();
            extra.insert("community".into(), get_pap_community(conn));
            extra.insert("saved".into(), json!(saved));
            show(conn, &st, &ctx, StatusCode::OK, "community", extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /admin/community`.
pub async fn community_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let req = Request::from_parts(parts, raw_body);
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let mut fields = Map::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut upload_err = false;
    match Multipart::from_request(req, &state).await {
        Ok(mut multipart) => {
            let mut parts = 0usize;
            while let Ok(Some(mut field)) = multipart.next_field().await {
                parts += 1;
                if parts > MAX_PARTS {
                    upload_err = true;
                    break;
                }
                let name = field.name().unwrap_or("").to_owned();
                if name == "graphic" && field.file_name().is_some() {
                    let mut buf = Vec::new();
                    while let Ok(Some(chunk)) = field.chunk().await {
                        if buf.len() + chunk.len() > MAX_GRAPHIC_BYTES {
                            upload_err = true;
                            break;
                        }
                        buf.extend_from_slice(&chunk);
                    }
                    if upload_err {
                        break;
                    }
                    if !buf.is_empty() || !field.file_name().unwrap_or("").is_empty() {
                        file_bytes = Some(buf);
                    }
                } else {
                    let mut buf = Vec::new();
                    while let Ok(Some(chunk)) = field.chunk().await {
                        if buf.len() + chunk.len() > MAX_FIELD_BYTES {
                            upload_err = true;
                            break;
                        }
                        buf.extend_from_slice(&chunk);
                    }
                    if upload_err {
                        break;
                    }
                    fields.insert(name, json!(String::from_utf8_lossy(&buf).into_owned()));
                }
            }
        }
        Err(_) => upload_err = true,
    }
    let err = if upload_err {
        Some("Choose one image up to 5 MB.")
    } else {
        match save_pap_community(&state, &fields, file_bytes).await {
            Ok(e) => e,
            Err(e) => return respond(&state, Err(e), &method, &headers),
        }
    };
    if let Some(msg) = err {
        let st = state.clone();
        let msg_s = msg.to_owned();
        let res = state
            .db
            .run(move |conn| {
                let mut extra = Map::new();
                extra.insert("community".into(), get_pap_community(conn));
                extra.insert("error".into(), json!(msg_s));
                extra.insert("saved".into(), json!(false));
                show(conn, &st, &ctx, StatusCode::BAD_REQUEST, "community", extra)
            })
            .await;
        return respond(&state, res, &method, &headers);
    }
    Reply::redirect(StatusCode::SEE_OTHER, "/admin/community?saved=1", &headers).finish(&method, &headers)
}

/// `GET /admin/stats`.
pub async fn stats(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let stats = conn.query_row(
                "SELECT
                  (SELECT COUNT(*) FROM users WHERE pap_status = 'approved' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL) AS approved,
                  (SELECT COUNT(*) FROM users WHERE pap_status = 'pending' AND pap_suspended_at IS NULL AND pap_closing_at IS NULL) AS pending,
                  (SELECT COUNT(*) FROM users WHERE pap_suspended_at IS NOT NULL) AS suspended,
                  (SELECT COUNT(*) FROM users WHERE pap_closing_at IS NOT NULL) AS closing,
                  (SELECT COUNT(*) FROM posts WHERE status = 'published') AS published,
                  (SELECT COUNT(*) FROM posts WHERE status = 'moderated') AS hidden,
                  (SELECT COUNT(*) FROM ap_reports WHERE NOT seen) AS reports,
                  (SELECT COUNT(*) FROM ap_delivery) AS deliveries",
                [],
                row_object,
            )?;
            let mut extra = Map::new();
            extra.insert("stats".into(), Value::Object(stats));
            show(conn, &st, &ctx, StatusCode::OK, "stats", extra)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /admin/updates`.
pub async fn updates(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    simple_tab(state, session, "updates", req).await
}

/// `GET /admin/manual`.
pub async fn manual(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    simple_tab(state, session, "manual", req).await
}

async fn simple_tab(state: AppState, session: Session, tab: &'static str, req: Request) -> Response {
    let (ctx, _parts, _body) = match gate(&state, &session, req, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (method, headers) = (ctx.page.method.clone(), ctx.page.headers.clone());
    let st = state.clone();
    let res = state
        .db
        .run(move |conn| show(conn, &st, &ctx, StatusCode::OK, tab, Map::new()))
        .await;
    respond(&state, res, &method, &headers)
}
