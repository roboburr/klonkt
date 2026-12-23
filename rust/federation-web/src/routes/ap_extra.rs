//! Aanvullende publieke en S2S-routes van `routes/activitypub.js`:
//! - `GET /ap/users/:slug/follow` (interstitial pagina)
//! - `GET /ap/users/:slug/follow-qr.png` (600x600 QR-PNG via `qrcode` + `resvg`)
//! - `GET /ap/users/:slug/door` (Playtime-deur in geheugen)
//! - `GET /ap/users/:slug/migration` (FEP-1580 migratiecollectie)
//! - `GET /ap/users/:slug/moves` (FEP-7628 verhuizingslog)

use std::fmt::Write;

use axum::extract::{Extension, OriginalUri, RawQuery, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use qrcode::{Color, QrCode};
use resvg::{tiny_skia, usvg};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::actor::UserSlug;
use super::respond;
use crate::ap::migration::{build_migration, build_moves};
use crate::ap::signers::{OutboxAudience, outbox_audience};
use crate::ap::transport::{SignedRequest, verify_request};
use crate::ap::{self};
use crate::app::AppState;
use crate::html_sanitize::escape_html;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::{js, oauth, sites};

/// `GET /ap/users/:slug/follow`: HTML-pagina met "Open in Shaer" + fediverse-handle.
pub async fn follow_page(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if state.cfg.pap {
        return respond(&state, Ok(Reply::new().send_status(StatusCode::NOT_FOUND)), &method, &headers);
    }
    let origin = Origin::of(&state.cfg, &headers);
    let sl = slug.clone();
    let row = state
        .db
        .run(move |conn| {
            conn.query_row("SELECT slug, title FROM sites WHERE slug = ?", [&sl], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .optional()
        })
        .await;
    let res = match row {
        Ok(Some((s, title_opt))) => {
            // `hostOf(req)`: de host van de basis, ook voor een emoji-domein
            // dat de URL-parser weigert (shaer-21r2).
            let host = origin.host.clone();
            let handle = format!("@{s}@{host}");
            let name = escape_html(title_opt.as_deref().filter(|t| !t.is_empty()).unwrap_or(&s));
            let h_esc = escape_html(&handle);
            let html = format!(
                r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Follow {name}</title>
<style>
  body {{ font-family: system-ui, sans-serif; margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center;
         background: linear-gradient(160deg, #5A32E6, #2a1a5e); color: #fff; text-align: center; }}
  main {{ padding: 32px; max-width: 420px; }}
  h1 {{ font-size: 1.5rem; margin: 0 0 .4rem; }}
  .handle {{ opacity: .85; font-family: ui-monospace, monospace; word-break: break-all; }}
  a.go {{ display: block; margin: 28px auto 14px; padding: 16px 28px; border-radius: 999px; background: #fff; color: #2a1a5e;
         font-weight: 700; font-size: 1.15rem; text-decoration: none; }}
  p.small {{ font-size: .85rem; opacity: .75; line-height: 1.5; }}
</style></head><body><main>
  <h1>Follow {name}</h1>
  <div class="handle">{h_esc}</div>
  <a class="go" href="share:social/follow/AP/{h_esc}">Open in Shaer</a>
  <p class="small">No Shaer? Any fediverse app can follow {h_esc}.</p>
</main></body></html>"#
            );
            Ok(Reply::new()
                .content_type("text/html; charset=utf-8")
                .cache_control("public, max-age=3600")
                .send(html))
        }
        Ok(None) => Ok(Reply::new().status(StatusCode::NOT_FOUND).end()),
        Err(e) => Err(e),
    };
    respond(&state, res, &method, &headers)
}

fn render_qr_png(url: &str) -> Option<Vec<u8>> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    let w = code.width();
    let side = w + 2;
    let mut path = String::with_capacity(w * w * 6);
    for (i, c) in code.to_colors().into_iter().enumerate() {
        if c == Color::Dark {
            let x = (i % w) + 1;
            let y = (i / w) + 1;
            let _ = write!(path, "M{x},{y}h1v1h-1z");
        }
    }
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" shape-rendering="crispEdges"><rect width="{side}" height="{side}" fill="#ffffff"/><path d="{path}" fill="#000000"/></svg>"##
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(600, 600)?;
    let scale = 600.0 / side as f32;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

/// `GET /ap/users/:slug/follow-qr.png`.
pub async fn follow_qr(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if state.cfg.pap {
        return respond(&state, Ok(Reply::new().send_status(StatusCode::NOT_FOUND)), &method, &headers);
    }
    let origin = Origin::of(&state.cfg, &headers);
    let sl = slug.clone();
    let found = state
        .db
        .run(move |conn| {
            conn.query_row("SELECT slug FROM sites WHERE slug = ?", [&sl], |r| r.get::<_, String>(0))
                .optional()
        })
        .await;
    let res = match found {
        Ok(Some(s)) => {
            let follow_url = format!("{}/ap/users/{}/follow", origin.base_url, js::encode_uri_component(&s));
            match render_qr_png(&follow_url) {
                Some(png) => Ok(Reply::new()
                    .content_type("image/png")
                    .cache_control("public, max-age=86400")
                    .send_bytes(png)),
                None => Ok(Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).end()),
            }
        }
        Ok(None) => Ok(Reply::new().status(StatusCode::NOT_FOUND).end()),
        Err(e) => Err(e),
    };
    respond(&state, res, &method, &headers)
}

/// `GET /ap/users/:slug/door`: openbare Playtime-deur.
pub async fn door_get(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let reply = match state.doors.get_own(&slug) {
        Some((body, _)) => Reply::new()
            .content_type("application/activity+json; charset=utf-8")
            .cache_control("no-store")
            .send(body),
        None => Reply::new()
            .status(StatusCode::NOT_FOUND)
            .cache_control("no-store")
            .json(&json!({ "error": "door_closed" })),
    };
    respond(&state, Ok(reply), &method, &headers)
}

/// `GET /ap/users/:slug/migration`: FEP-1580 migratiecollectie.
pub async fn migration(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    orig: Option<Extension<OriginalUri>>,
    RawQuery(query): RawQuery,
) -> Response {
    let authorization = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let verified_actor = if headers.contains_key("signature") {
        let target = orig.as_ref().map_or(&uri, |Extension(o)| &o.0);
        let req_info = SignedRequest {
            method: method.as_str().to_owned(),
            original_url: target.to_string(),
            headers: headers.clone(),
            raw_body: Vec::new(),
            json_body: None,
        };
        verify_request(&state, &req_info, None)
            .await
            .and_then(|d| d.get("id").and_then(Value::as_str).map(str::to_owned))
    } else {
        None
    };

    let pap = state.cfg.pap;
    let base = Origin::of(&state.cfg, &headers).base_url;
    let public_base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let page = ap::page_number(query.as_deref());
    let need = oauth::need_for(&method, "/migration").unwrap_or("read");

    let res = state
        .db
        .run(move |conn| {
            let Some(site) = sites::public_site_row(conn, pap, &slug)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            };
            let site_slug = site.str("slug").unwrap_or_default();
            let has_auth = authorization.as_deref().is_some_and(|a| !a.is_empty());
            let bearer = oauth::verify_bearer(conn, pap, authorization.as_deref(), &[need])?;
            let bearer_slug = bearer.as_ref().and_then(|b| b.site.str("slug"));
            let aud = outbox_audience(conn, &site_slug, bearer_slug.as_deref(), verified_actor.as_deref());
            let _ = &public_base;
            let alles = aud == OutboxAudience::Friend;
            let doc = build_migration(conn, &base, &site_slug, page, alles);
            let _ = CACHE_CONTROL;
            Ok(ap::send_ap(&doc, alles.then_some("private, no-store"), pap, has_auth))
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /ap/users/:slug/moves`: FEP-7628 verhuizingslog.
pub async fn moves(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let pap = state.cfg.pap;
    let base = Origin::of(&state.cfg, &headers).base_url;
    let res = state
        .db
        .run(move |conn| {
            let Some(site) = sites::public_site_row(conn, pap, &slug)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            };
            let site_slug = site.str("slug").unwrap_or_default();
            let doc = build_moves(conn, &base, &site_slug);
            Ok(ap::send_ap(&doc, None, pap, false))
        })
        .await;
    respond(&state, res, &method, &headers)
}
