//! PAP actor-instellingen, verhuizen en volglijst CSV: `src/routes/pap-actor.js`
//! (`/account/actor/settings`, `/account/actor/move`, `/account/actor/following.csv`,
//! `/account/actor/following`).

use axum::extract::{Extension, FromRequest, Multipart, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use url::Url;

use super::{guard, read_body, respond};
use crate::ap::actor::{ActorEnv, build_actor};
use crate::ap::actor_id;
use crate::ap::following::webfinger_resolve;
use crate::ap::publish::{deliver_actor_update, move_account};
use crate::app::AppState;
use crate::archive_export::{following_csv, import_following};
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::url_host;
use crate::i18n::t;
use crate::js;
use crate::pap::can_federate;
use crate::render::PageRequest;
use crate::row::JsRow;
use crate::session::Session;
use crate::themes::Themes;

const MAX_CSV_BYTES: usize = 512 * 1024;

/// `actorSettings(userId)` uit `routes/pap-actor.js`.
pub fn actor_settings(conn: &Connection, cfg: &Config, themes: &Themes, req: &PageRequest, user_id: &str) -> rusqlite::Result<Option<Value>> {
    let Some(site) = conn
        .query_row("SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1", [user_id], JsRow::from_row)
        .optional()?
    else {
        return Ok(None);
    };
    let base = cfg
        .public_base_url
        .as_deref()
        .filter(|b| !b.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| crate::http::request::Origin::of(cfg, &req.headers).base_url);
    let slug = site.str("slug").unwrap_or_default();
    let actor = build_actor(conn, &ActorEnv { base: &base, pap: cfg.pap, themes }, &site)?;
    let host = Url::parse(&base).ok().map(|u| url_host(&u)).unwrap_or_default();
    let mut map = site.to_map();
    map.insert("actor".into(), actor);
    map.insert("handle".into(), Value::String(format!("@{slug}@{host}")));
    Ok(Some(Value::Object(map)))
}

fn done(headers: &axum::http::HeaderMap, msg: &str, error: bool) -> Reply {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair(if error { "error" } else { "success" }, msg);
    Reply::redirect(StatusCode::SEE_OTHER, &format!("/account?{}#actor", ser.finish()), headers)
}

/// `moveMessage(result, lang)` uit `routes/pap-actor.js`.
pub fn move_message(err_code: Option<&str>, lang: &str) -> String {
    let key = match err_code {
        None => "pap.move_ok".to_owned(),
        Some(c @ ("no_backreference" | "guarded_account" | "already_moved" | "self" | "not_found" | "unreachable")) => {
            format!("pap.move_{c}")
        }
        Some(_) => "pap.move_failed".to_owned(),
    };
    t(lang, &key, &[])
}

async fn gate(
    state: &AppState,
    session: &Session,
    req: Request,
    mutate: bool,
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
    let pap = state.cfg.pap;
    let check = state
        .db
        .run(move |conn| {
            let site = conn
                .query_row("SELECT * FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1", [&uid], JsRow::from_row)
                .optional()?;
            let ok = can_federate(conn, pap, &uid)?;
            Ok((site, ok))
        })
        .await;
    match check {
        Ok((None, _)) => Err(Reply::new().status(StatusCode::NOT_FOUND).end().finish(&page.method, &page.headers)),
        Ok((Some(_), false)) if mutate => Err(done(
            &page.headers,
            "ActivityPub changes are available after account approval.",
            true,
        )
        .finish(&page.method, &page.headers)),
        Ok((Some(s), _)) => Ok((page, s, parts, body)),
        Err(e) => Err(respond(state, Err(e), &page.method, &page.headers)),
    }
}

/// `parseApAliases(raw, ownActorUri)` uit `routes/admin-sites.js`.
async fn parse_ap_aliases(cfg: &Config, raw: &str, own_actor_uri: &str) -> Result<Vec<String>, ()> {
    let lines: Vec<&str> = raw.split(['\n', '\r']).map(|s| js::trim(s)).filter(|s| !s.is_empty()).collect();
    if lines.len() > 5 {
        return Err(());
    }
    let mut out = Vec::new();
    for line in lines {
        let uri = if line.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://"))
            || line.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        {
            Some(line.to_owned())
        } else if line.contains('@') {
            webfinger_resolve(cfg, line).await
        } else {
            None
        };
        let Some(u) = uri else { return Err(()) };
        if u == own_actor_uri {
            continue;
        }
        if !out.contains(&u) {
            out.push(u);
        }
    }
    Ok(out)
}

fn base_of(cfg: &Config, page: &PageRequest) -> String {
    cfg.public_base_url
        .as_deref()
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| crate::http::request::Origin::of(cfg, &page.headers).base_url)
}

/// `POST /account/actor/settings`.
pub async fn settings(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let slug = site.str("slug").unwrap_or_default();
    let site_id = site.str("id").unwrap_or_default();
    let base = base_of(&state.cfg, &page);
    let raw_aliases = body.get("aliases").map(js::to_js_string).unwrap_or_default();
    let Ok(aliases) = parse_ap_aliases(&state.cfg, &raw_aliases, &actor_id(&base, &slug)).await else {
        return done(&page.headers, "Use up to five former Actor URLs or fediverse handles.", true)
            .finish(&page.method, &page.headers);
    };
    let approve = i32::from(body.get("approve_followers").and_then(Value::as_str) == Some("1"));
    let aliases_json = Value::Array(aliases.into_iter().map(Value::from).collect()).to_string();
    let db_res = state
        .db
        .run(move |conn| {
            conn.execute(
                "UPDATE sites SET ap_aliases = ?, approve_followers = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                params![aliases_json, approve, site_id],
            )?;
            Ok(())
        })
        .await;
    if let Err(e) = db_res {
        return respond(&state, Err(e), &page.method, &page.headers);
    }
    let st_c = state.clone();
    tokio::spawn(async move { deliver_actor_update(&st_c, &base, &slug).await });
    done(&page.headers, "Actor settings saved.", false).finish(&page.method, &page.headers)
}

/// `POST /account/actor/move`.
pub async fn move_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if body.get("confirm").and_then(Value::as_str) != Some("1") {
        return done(&page.headers, "Confirm the account move first.", true).finish(&page.method, &page.headers);
    }
    let slug = site.str("slug").unwrap_or_default();
    let target = body.get("target").map(js::to_js_string).unwrap_or_default();
    let base = base_of(&state.cfg, &page);
    let result = move_account(&state, &base, &slug, &target).await;
    let err_code = result.as_ref().err().map(|(c, _)| *c);
    let msg = move_message(err_code, "en");
    done(&page.headers, &msg, err_code.is_some()).finish(&page.method, &page.headers)
}

/// `GET /account/actor/following.csv`.
pub async fn following_csv_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match gate(&state, &session, req, false).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let slug = site.str("slug").unwrap_or_default();
    let sl = slug.clone();
    let csv = match state.db.run(move |conn| Ok(following_csv(conn, &sl))).await {
        Ok(Some(c)) => c,
        Ok(None) => return done(&page.headers, "Your following list is empty.", true).finish(&page.method, &page.headers),
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let mut r = Reply::new()
        .content_type("text/csv")
        .set(CACHE_CONTROL, "private, no-store")
        .send(csv);
    let disp = format!("attachment; filename=\"following-{slug}.csv\"");
    if let Ok(hv) = HeaderValue::from_str(&disp) {
        r = r.set(CONTENT_DISPOSITION, hv.to_str().unwrap_or("attachment"));
    }
    r.finish(&page.method, &page.headers)
}

/// `POST /account/actor/following`.
pub async fn following_import(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, raw_body) = match gate(&state, &session, req, true).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let req = Request::from_parts(parts, raw_body);
    let Ok(mut multipart) = Multipart::from_request(req, &state).await else {
        return done(&page.headers, "Choose a following CSV file.", true).finish(&page.method, &page.headers);
    };
    let mut csv_buf: Option<Vec<u8>> = None;
    while let Ok(Some(mut field)) = multipart.next_field().await {
        if field.name() != Some("csvfile") {
            continue;
        }
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > MAX_CSV_BYTES {
                return Reply::new().status(StatusCode::PAYLOAD_TOO_LARGE).end().finish(&page.method, &page.headers);
            }
            buf.extend_from_slice(&chunk);
        }
        csv_buf = Some(buf);
        break;
    }
    let csv_raw = csv_buf.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let csv = csv_raw.strip_prefix('\u{feff}').unwrap_or(&csv_raw);
    if js::trim(csv).is_empty() {
        return done(&page.headers, "Choose a following CSV file.", true).finish(&page.method, &page.headers);
    }
    let slug = site.str("slug").unwrap_or_default();
    let base = base_of(&state.cfg, &page);
    let rep = import_following(&state, &base, &slug, csv).await;
    done(
        &page.headers,
        &format!("{} followed, {} skipped, {} failed.", rep.followed, rep.skipped, rep.failed),
        false,
    )
    .finish(&page.method, &page.headers)
}
