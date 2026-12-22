//! Geavanceerde SEO-instellingen & MusicBrainz-koppeling: `src/routes/admin-seo.js`
//! (`/admin/seo`, `/admin/seo/api/musicbrainz`, `/admin/seo/api/musicbrainz/terugweg`).

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::params;
use serde_json::{Value, json};

use super::admin_common::{Gate, access, json_reply};
use super::{query_param, read_body, respond};
use crate::ap::is_mbid;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::musicbrainz;
use crate::render::{primary_site, render_page};
use crate::session::Session;
use crate::{js, page_data};

fn trim_or_null(v: Option<&Value>, max: usize) -> Option<String> {
    let raw = v.map(js::to_js_string).unwrap_or_default();
    let s = js::trim(&raw);
    (!s.is_empty()).then(|| s.chars().take(max).collect())
}

/// `GET /admin/seo`.
pub async fn form(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(site) = primary_site(conn)?.map(Value::Object) else {
                return Ok(Reply::redirect(
                    StatusCode::FOUND,
                    &format!("/admin/sites/new?error={}", js::encode_uri_component("Maak eerst een site aan")),
                    &hdrs,
                ));
            };
            let data = page_data! {
                "pageTitleKey": "admin.t_seo",
                "pageJs": "admin-seo",
                "bodyClass": "on-admin",
                "site": site,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-seo", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `GET /admin/seo/api/musicbrainz`.
pub async fn mb_search(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q_param = query_param(parts.uri.query(), "q").unwrap_or_default();
    let fallback = site
        .as_ref()
        .and_then(|s| {
            [s.get("publisher_name"), s.get("title")]
                .into_iter()
                .flatten()
                .find_map(|v| v.as_str().filter(|st| !st.is_empty()).map(str::to_owned))
        })
        .unwrap_or_default();
    let q = js::trim(if q_param.is_empty() { &fallback } else { &q_param }).to_owned();
    if q.is_empty() {
        return json_reply(StatusCode::OK, json!({ "ok": true, "q": "", "kandidaten": [] }), &page.method, &page.headers);
    }
    if is_mbid(&q) {
        let one = musicbrainz::haal_artiest(&state.cfg, &q).await;
        let kandidaten: Vec<Value> = one.into_iter().collect();
        return json_reply(
            StatusCode::OK,
            json!({ "ok": true, "q": q, "kandidaten": kandidaten }),
            &page.method,
            &page.headers,
        );
    }
    let kandidaten = musicbrainz::zoek_artiesten(&state.cfg, &q, 8).await;
    json_reply(
        StatusCode::OK,
        json!({ "ok": true, "q": q, "kandidaten": kandidaten }),
        &page.method,
        &page.headers,
    )
}

/// `GET /admin/seo/api/musicbrainz/terugweg`.
pub async fn mb_backlink(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let mbid = js::trim(&query_param(parts.uri.query(), "mbid").unwrap_or_default()).to_ascii_lowercase();
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    if !is_mbid(&mbid) || base.is_empty() {
        return json_reply(
            StatusCode::OK,
            json!({ "ok": true, "verified": false, "urls": [] }),
            &page.method,
            &page.headers,
        );
    }
    let (verified, urls) = musicbrainz::controleer_terugweg(&state.cfg, &mbid, base).await;
    json_reply(
        StatusCode::OK,
        json!({ "ok": true, "verified": verified, "urls": urls }),
        &page.method,
        &page.headers,
    )
}

/// `POST /admin/seo`.
pub async fn save(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(primary) = primary_site(conn)? else {
                return Ok(Reply::redirect(
                    StatusCode::FOUND,
                    &format!("/admin/seo?error={}", js::encode_uri_component("Geen site gevonden")),
                    &hdrs,
                ));
            };
            let primary_id = primary.get("id").map(js::to_js_string).unwrap_or_default();
            let schema_type = if body.get("schema_type").and_then(Value::as_str) == Some("Organization") {
                "Organization"
            } else {
                "Person"
            };
            let mb_raw = js::trim(&body.get("mb_artist_id").map(js::to_js_string).unwrap_or_default()).to_ascii_lowercase();
            let mb_artist_id = is_mbid(&mb_raw).then_some(mb_raw);
            let mb_artist_name = if mb_artist_id.is_some() {
                trim_or_null(body.get("mb_artist_name"), 200)
            } else {
                None
            };
            let og_theme = match body.get("og_theme").and_then(Value::as_str) {
                Some(t @ ("light" | "dark")) => Some(t.to_owned()),
                _ => None,
            };
            let title_template: String = body
                .get("title_template")
                .map(js::to_js_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "{title} — {site}".into())
                .chars()
                .take(200)
                .collect();

            conn.execute(
                "UPDATE sites SET
                  robots_index = ?,
                  title_template = ?,
                  canonical = ?,
                  default_description = ?,
                  og_image_default = ?,
                  og_theme = ?,
                  og_locale = ?,
                  author = ?,
                  twitter = ?,
                  facebook_app_id = ?,
                  google_verification = ?,
                  bing_verification = ?,
                  pinterest_verification = ?,
                  yandex_verification = ?,
                  schema_type = ?,
                  publisher_name = ?,
                  publisher_url = ?,
                  publisher_logo = ?,
                  mb_artist_id = ?, mb_artist_name = ?,
                  updated_at = CURRENT_TIMESTAMP
                 WHERE id = ?",
                params![
                    i32::from(body.get("robots_index").is_some_and(crate::ap::is_truthy)),
                    title_template,
                    trim_or_null(body.get("canonical"), 200),
                    trim_or_null(body.get("default_description"), 500),
                    trim_or_null(body.get("og_image_default"), 500),
                    og_theme,
                    trim_or_null(body.get("og_locale"), 32),
                    trim_or_null(body.get("author"), 120),
                    trim_or_null(body.get("twitter"), 64),
                    trim_or_null(body.get("facebook_app_id"), 64),
                    trim_or_null(body.get("google_verification"), 200),
                    trim_or_null(body.get("bing_verification"), 200),
                    trim_or_null(body.get("pinterest_verification"), 200),
                    trim_or_null(body.get("yandex_verification"), 200),
                    schema_type,
                    trim_or_null(body.get("publisher_name"), 200),
                    trim_or_null(body.get("publisher_url"), 200),
                    trim_or_null(body.get("publisher_logo"), 500),
                    mb_artist_id,
                    mb_artist_name,
                    primary_id,
                ],
            )?;
            Ok(Reply::redirect(
                StatusCode::FOUND,
                &format!("/admin/seo?success={}", js::encode_uri_component("SEO-instellingen opgeslagen")),
                &hdrs,
            ))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
