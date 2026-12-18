//! Account opheffen en downloaden in PAP (`src/routes/pap-departure.js`).

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::{ConnectInfo, Extension, Path, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use url::Url;

use super::pap_actor::move_message;
use super::{guard, query_param, read_body, respond};
use crate::ap::actor::list_guardians;
use crate::ap::actor_id;
use crate::ap::publish::{deliver_actor_update, deliver_direct_note, move_account};
use crate::app::AppState;
use crate::archive_export::{ZipPiece, build_archive, build_personal_data, zip_plan};
use crate::dates::{format_date_locale, zone};
use crate::http::reply::Reply;
use crate::http::request::{Origin, client_key, url_host};
use crate::i18n::{resolve_lang_with, t};
use crate::pap_departure::{
    CLOSING_DAYS, DELETE_GATE, ReqDelOutcome, cancel_deletion, closing_of, delete_account, deletion_blocked, mail_account_notice,
    request_deletion, wards_of,
};
use crate::password::compare as pw_compare;
use crate::render::{PageRequest, render_page};
use crate::row::JsRow;
use crate::session::Session;
use crate::{js, mail, page_data, settings};

fn base_of(state: &AppState, page: &PageRequest) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &page.headers).base_url)
}

fn lang_of(conn: &Connection, state: &AppState, page: &PageRequest, user_id: &str) -> rusqlite::Result<&'static str> {
    let user_lang: Option<String> = conn
        .query_row("SELECT lang FROM users WHERE id = ?", [user_id], |r| r.get(0))
        .optional()?
        .flatten();
    let db_def = settings::get(conn, "default_lang", "")?;
    let sess_lang = page.session.as_ref().and_then(|s| s.get("lang"));
    Ok(resolve_lang_with(sess_lang.as_ref(), user_lang.as_deref(), Some(&db_def), &state.cfg.default_lang, &page.headers))
}

async fn gate(
    state: &AppState,
    session: &Session,
    req: Request,
) -> Result<(PageRequest, JsRow, axum::http::request::Parts, axum::body::Body), Response> {
    let (parts, body) = req.into_parts();
    let page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if let Some(r) = guard::rest_of_app(state, &page).await {
        return Err(r);
    }
    if let Some(r) = guard::require_auth(Some(session), &parts.uri, &parts.headers) {
        return Err(r.finish(&parts.method, &parts.headers));
    }
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let site = state
        .db
        .run(move |conn| conn.query_row("SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1", [&uid], JsRow::from_row).optional())
        .await;
    match site {
        Ok(Some(s)) => Ok((page, s, parts, body)),
        Ok(None) => Err(Reply::new().status(StatusCode::NOT_FOUND).end().finish(&page.method, &page.headers)),
        Err(e) => Err(respond(state, Err(e), &page.method, &page.headers)),
    }
}

async fn show(
    state: &AppState,
    page: &PageRequest,
    site: &JsRow,
    status: StatusCode,
    error: Option<String>,
    notice: Option<String>,
) -> Response {
    let base = base_of(state, page);
    let host = Url::parse(&base).ok().map(|u| url_host(&u)).unwrap_or_default();
    let slug = site.str("slug").unwrap_or_default();
    let moved_to = site.or("moved_to");
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let asked = query_param(page.raw_uri.split_once('?').map(|(_, q)| q), "asked").as_deref() == Some("1");
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let lang = lang_of(conn, &st, &p, &uid)?;
            let tz_set = settings::get(conn, "timezone", "")?;
            let tz = match zone(&tz_set) {
                Ok(z) => z,
                Err(e) => return Err(rusqlite::Error::ToSqlConversionFailure(e.into())),
            };
            let closing_val = match closing_of(conn, &uid)? {
                Some((since, del_at)) => json!({
                    "since": since,
                    "deleteAt": del_at,
                    "date": format_date_locale(&json!(del_at), lang, &tz),
                }),
                None => Value::Null,
            };
            let blocked = if closing_val.is_null() { deletion_blocked(conn, &uid)? } else { None };
            let wards = wards_of(conn, &uid)?;
            let row: Option<(Option<String>, Option<String>)> = conn
                .query_row("SELECT pap_status, email FROM users WHERE id = ?", [&uid], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let may_move = row.as_ref().and_then(|r| r.0.as_deref()) == Some("approved");
            let mailer_on = mail::config(conn, &st.cfg.smtp)?.configured();
            let email = if mailer_on { row.and_then(|r| r.1) } else { None };
            let handle = format!("@{slug}@{host}");
            let data = page_data! {
                "pageTitleKey": "del.title",
                "bodyClass": "on-special",
                "privatePage": true,
                "error": error,
                "notice": notice,
                "closing": closing_val,
                "handle": handle,
                "host": host,
                "days": CLOSING_DAYS,
                "blocked": blocked,
                "asked": asked,
                "wards": wards,
                "mayMove": may_move,
                "movedTo": moved_to,
                "email": email,
            };
            render_page(conn, &st, &p, status, "pages/pap-delete", data)
        })
        .await;
    respond(state, res, &page.method, &page.headers)
}

/// `GET /account/delete`.
pub async fn delete_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    if let Some(acc) = query_param(q, "account") {
        let base = base_of(&state, &page);
        let slug = site.str("slug").unwrap_or_default();
        if acc != actor_id(&base, &slug) {
            let target = format!("/auth/login?switch=1&next={}", js::encode_uri_component(&page.raw_uri));
            return Reply::redirect(StatusCode::FOUND, &target, &page.headers).finish(&page.method, &page.headers);
        }
    }
    show(&state, &page, &site, StatusCode::OK, None, None).await
}

/// `POST /account/delete`.
pub async fn delete_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    let (page, site, _parts, raw_body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let key = client_key(&state.cfg, &page.headers, peer);
    let hit = state.account_deletion_limiter.hit(&key);
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    if hit.limited {
        let st = state.clone();
        let p = page.clone();
        let uid_c = uid.clone();
        let msg = state
            .db
            .run(move |conn| Ok(t(lang_of(conn, &st, &p, &uid_c)?, "del.err_too_many", &[])))
            .await
            .unwrap_or_default();
        let mut res = show(&state, &page, &site, StatusCode::TOO_MANY_REQUESTS, Some(msg), None).await;
        hit.apply(res.headers_mut());
        return res;
    }

    let declared = ["saved", "moved", "final"]
        .iter()
        .all(|k| body.get(*k).and_then(Value::as_str) == Some("1"));
    let pw = body.get("password").map(js::to_js_string).unwrap_or_default();
    let keep_sid = session.id();
    let base = base_of(&state, &page);
    let host = Url::parse(&base).ok().map(|u| url_host(&u)).unwrap_or_default();
    let slug = site.str("slug").unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let uid_c = uid.clone();

    enum Outcome {
        Fail(StatusCode, String),
        Redirect { mailed: Option<(Option<String>, String, String)> },
    }

    let outcome = state
        .db
        .run(move |conn| {
            let lang = lang_of(conn, &st, &p, &uid_c)?;
            if !declared {
                return Ok(Outcome::Fail(StatusCode::BAD_REQUEST, t(lang, "del.err_declare", &[])));
            }
            let row: Option<(Option<String>, Option<String>)> = conn
                .query_row("SELECT password_hash, email FROM users WHERE id = ?", [&uid_c], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let hash = row.as_ref().and_then(|r| r.0.as_deref());
            if !hash.is_some_and(|h| pw_compare(&pw, h).unwrap_or(false)) {
                return Ok(Outcome::Fail(StatusCode::FORBIDDEN, t(lang, "del.err_password", &[])));
            }
            let tz_set = settings::get(conn, "timezone", "")?;
            let tz = zone(&tz_set).map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
            match request_deletion(conn, &uid_c, keep_sid.as_deref())? {
                ReqDelOutcome::Error("already") => Ok(Outcome::Redirect { mailed: None }),
                ReqDelOutcome::Error(err) => Ok(Outcome::Fail(StatusCode::CONFLICT, t(lang, &format!("del.blocked_{err}"), &[]))),
                ReqDelOutcome::Ok { delete_at } => {
                    let date = format_date_locale(&json!(delete_at), lang, &tz);
                    let email = row.and_then(|r| r.1);
                    Ok(Outcome::Redirect {
                        mailed: Some((email, lang.to_owned(), date)),
                    })
                }
            }
        })
        .await;

    let mut res = match outcome {
        Ok(Outcome::Fail(status, msg)) => show(&state, &page, &site, status, Some(msg), None).await,
        Ok(Outcome::Redirect { mailed }) => {
            if let Some((email, lang, date)) = mailed {
                let st_m = state.clone();
                let name = format!("@{slug}@{host}");
                let url = format!("{base}/account/delete");
                tokio::spawn(async move {
                    mail_account_notice(
                        &st_m,
                        email.as_deref(),
                        &lang,
                        "closing",
                        &[("name".into(), name), ("date".into(), date), ("url".into(), url)],
                    )
                    .await;
                });
            }
            if state.account_deletion_limiter.skips_successful() {
                state.account_deletion_limiter.decrement(&key);
            }
            Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers)
        }
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    };
    hit.apply(res.headers_mut());
    res
}

/// `POST /account/delete/ask`.
pub async fn delete_ask(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let slug = site.str("slug").unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let sl = slug.clone();
    let info = state
        .db
        .run(move |conn| {
            let blocked = deletion_blocked(conn, &uid)?;
            if blocked != Some("guardians") {
                return Ok(None);
            }
            let guards = list_guardians(conn, &sl)?;
            let lang = lang_of(conn, &st, &p, &uid)?;
            Ok(Some((guards, t(lang, "del.ask_text", &[]), t(lang, "del.err_ask", &[]))))
        })
        .await;
    let (guards, text, err_msg) = match info {
        Ok(Some(x)) => x,
        Ok(None) => return Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers),
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let base = base_of(&state, &page);
    let sent = deliver_direct_note(&state, &base, &slug, &guards, &text, None, None, None, &[], false, false, None, Some(DELETE_GATE), None)
        .await
        .is_some();
    if !sent {
        return show(&state, &page, &site, StatusCode::BAD_GATEWAY, Some(err_msg), None).await;
    }
    Reply::redirect(StatusCode::SEE_OTHER, "/account/delete?asked=1", &page.headers).finish(&page.method, &page.headers)
}

/// `POST /account/delete/cancel`.
pub async fn delete_cancel(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            if closing_of(conn, &uid)?.is_none() {
                return Ok((None, None));
            }
            let lang = lang_of(conn, &st, &p, &uid)?;
            if !cancel_deletion(conn, &uid)? {
                return Ok((Some(false), Some(t(lang, "del.err_too_late", &[]))));
            }
            Ok((Some(true), Some(t(lang, "del.cancelled", &[]))))
        })
        .await;
    match res {
        Ok((None, _)) => Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers),
        Ok((Some(false), Some(err))) => show(&state, &page, &site, StatusCode::CONFLICT, Some(err), None).await,
        Ok((Some(true), Some(msg))) => {
            let st_c = state.clone();
            let base = base_of(&state, &page);
            let slug = site.str("slug").unwrap_or_default();
            tokio::spawn(async move { deliver_actor_update(&st_c, &base, &slug).await });
            Reply::redirect(StatusCode::SEE_OTHER, &format!("/account?success={}", js::encode_uri_component(&msg)), &page.headers)
                .finish(&page.method, &page.headers)
        }
        Ok(_) => unreachable!(),
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /account/delete/move`.
pub async fn delete_move(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let pre = state
        .db
        .run(move |conn| Ok((closing_of(conn, &uid)?.is_some(), lang_of(conn, &st, &p, &uid)?)))
        .await;
    let (closing, lang) = match pre {
        Ok(x) => x,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if !closing || body.get("confirm").and_then(Value::as_str) != Some("1") {
        return Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers);
    }
    let base = base_of(&state, &page);
    let slug = site.str("slug").unwrap_or_default();
    let site_id = site.str("id").unwrap_or_default();
    let target = body.get("target").map(js::to_js_string).unwrap_or_default();
    let result = move_account(&state, &base, &slug, &target).await;
    let err_code = result.as_ref().err().map(|(c, _)| *c);
    let msg = move_message(err_code, lang);
    let updated = state
        .db
        .run(move |conn| conn.query_row("SELECT * FROM sites WHERE id = ?", [&site_id], JsRow::from_row))
        .await
        .unwrap_or(site);
    if result.is_ok() {
        show(&state, &page, &updated, StatusCode::OK, None, Some(msg)).await
    } else {
        show(&state, &page, &updated, StatusCode::BAD_REQUEST, Some(msg), None).await
    }
}

/// `POST /account/delete/now`.
pub async fn delete_now(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (mut page, site, _parts, raw_body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let uid_c = uid.clone();
    let pre = state
        .db
        .run(move |conn| Ok((closing_of(conn, &uid_c)?.is_some(), lang_of(conn, &st, &p, &uid_c)?)))
        .await;
    let (closing, lang) = match pre {
        Ok(x) => x,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if !closing {
        return Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers);
    }
    if body.get("final").and_then(Value::as_str) != Some("1") {
        let msg = t(lang, "del.err_declare_now", &[]);
        return show(&state, &page, &site, StatusCode::BAD_REQUEST, Some(msg), None).await;
    }
    let base = base_of(&state, &page);
    let host = Url::parse(&base).ok().map(|u| url_host(&u)).unwrap_or_default();
    let slug = site.str("slug").unwrap_or_default();
    let handle = format!("@{slug}@{host}");

    match delete_account(&state, &base, &uid).await {
        Ok(false) => {
            let msg = t(lang, "del.err_busy", &[]);
            show(&state, &page, &site, StatusCode::CONFLICT, Some(msg), None).await
        }
        Ok(true) => {
            session.regenerate();
            session.set("lang", json!(lang));
            page.user = None;
            let st = state.clone();
            let p = page.clone();
            let res = state
                .db
                .run(move |conn| {
                    let data = page_data! {
                        "pageTitleKey": "del.done_title",
                        "bodyClass": "on-special",
                        "privatePage": true,
                        "handle": handle,
                    };
                    render_page(conn, &st, &p, StatusCode::OK, "pages/pap-deleted", data)
                })
                .await;
            respond(&state, res, &page.method, &page.headers)
        }
        Err(e) => respond(&state, Err(crate::db::DbError::Js(e)), &page.method, &page.headers),
    }
}

struct RunningGuard {
    set: std::sync::Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    slug: String,
}
impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut g) = self.set.try_lock() {
            g.remove(&self.slug);
        } else {
            let set = self.set.clone();
            let slug = self.slug.clone();
            tokio::spawn(async move { set.lock().await.remove(&slug) });
        }
    }
}

/// `GET /account/download/:what(posts|data)`.
pub async fn download(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(what): Path<String>,
    req: Request,
) -> Response {
    if what != "posts" && what != "data" {
        return super::pages::fallback(State(state), req).await;
    }
    let (page, site, _parts, _body) = match gate(&state, &session, req).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let slug = site.str("slug").unwrap_or_default();
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    {
        let mut running = state.export_running.lock().await;
        if running.contains(&slug) {
            let st = state.clone();
            let p = page.clone();
            let msg = state
                .db
                .run(move |conn| Ok(t(lang_of(conn, &st, &p, &uid)?, "del.err_download_busy", &[])))
                .await
                .unwrap_or_default();
            return show(&state, &page, &site, StatusCode::TOO_MANY_REQUESTS, Some(msg), None).await;
        }
        running.insert(slug.clone());
    }
    let guard = RunningGuard { set: state.export_running.clone(), slug: slug.clone() };

    let cfg = state.cfg.clone();
    let sl = slug.clone();
    let is_posts = what == "posts";
    let built = state
        .db
        .run(move |conn| {
            let res = if is_posts {
                build_archive(conn, &cfg, &sl, true)
            } else {
                build_personal_data(conn, &cfg, &sl, true)
            };
            res.map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))
        })
        .await;
    let files = match built {
        Ok(f) => f,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let (pieces, total_len) = zip_plan(&files);
    let day = js::iso(jiff::Timestamp::now()).unwrap_or_default().chars().take(10).collect::<String>();
    let fname = format!("{slug}-{}-{day}.zip", if is_posts { "posts-and-media" } else { "account-data" });

    let body = Body::new(ZipStreamBody::new(pieces, guard));
    let mut res = Response::new(body);
    let hdrs = res.headers_mut();
    hdrs.insert(CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    hdrs.insert(CONTENT_LENGTH, HeaderValue::from(total_len));
    hdrs.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    if let Ok(hv) = HeaderValue::from_str(&format!("attachment; filename=\"{fname}\"")) {
        hdrs.insert(CONTENT_DISPOSITION, hv);
    }
    res
}

struct ZipStreamBody {
    rx: tokio::sync::mpsc::Receiver<Result<axum::body::Bytes, std::io::Error>>,
    _guard: RunningGuard,
}

impl ZipStreamBody {
    fn new(pieces: Vec<ZipPiece>, guard: RunningGuard) -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(4);
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            for piece in pieces {
                match piece {
                    ZipPiece::Bytes(b) => {
                        if !b.is_empty() && tx.blocking_send(Ok(axum::body::Bytes::from(b))).is_err() {
                            return;
                        }
                    }
                    ZipPiece::File { path, length } => {
                        let Ok(mut f) = std::fs::File::open(&path) else {
                            let _ = tx.blocking_send(Err(std::io::Error::other("kan bestand niet openen")));
                            return;
                        };
                        let mut read_total = 0u64;
                        let mut buf = vec![0u8; 64 * 1024];
                        loop {
                            match f.read(&mut buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    read_total += n as u64;
                                    if tx.blocking_send(Ok(axum::body::Bytes::copy_from_slice(&buf[..n]))).is_err() {
                                        return;
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.blocking_send(Err(e));
                                    return;
                                }
                            }
                        }
                        if read_total != length {
                            let _ = tx.blocking_send(Err(std::io::Error::other("bestandsgrootte veranderd tijdens downloaden")));
                            return;
                        }
                    }
                }
            }
        });
        Self { rx, _guard: guard }
    }
}

impl hyper::body::Body for ZipStreamBody {
    type Data = axum::body::Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        match self.rx.poll_recv(cx) {
            std::task::Poll::Ready(Some(Ok(bytes))) => std::task::Poll::Ready(Some(Ok(hyper::body::Frame::data(bytes)))),
            std::task::Poll::Ready(Some(Err(e))) => std::task::Poll::Ready(Some(Err(e))),
            std::task::Poll::Ready(None) => std::task::Poll::Ready(None),
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}
