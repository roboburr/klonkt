//! Globale instellingen: `src/routes/admin-settings.js` (`/admin/settings/*`).

use axum::extract::{Extension, Request, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::Response;
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access, read_image_multipart};
use super::{query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::i18n::SUPPORTED;
use crate::render::render_page;
use crate::session::Session;
use crate::{dates, js, mail, page_data, patreon, settings};

fn clamp_overlay(raw: &str) -> i32 {
    let n = js::parse_int(raw);
    if n.is_nan() { 45 } else { (n as i32).clamp(0, 100) }
}

fn redir(headers: &axum::http::HeaderMap, ok: bool, msg: &str) -> Reply {
    let k = if ok { "success" } else { "error" };
    Reply::redirect(StatusCode::FOUND, &format!("/admin/settings?{k}={}", js::encode_uri_component(msg)), headers)
}

/// `GET /admin/settings`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
            let mc = mail::config(conn, &st.cfg.smtp)?;
            let smtp_info = json!({
                "configured": mc.configured(),
                "host": mc.host,
                "port": if mc.port.fract() == 0.0 { mc.port as i64 } else { 587 },
                "user": mc.user,
                "from": mc.from,
                "passSet": !mc.pass.is_empty(),
            });
            let data = page_data! {
                "pageJs": "admin-settings",
                "pageTitleKey": "admin.t_settings",
                "bodyClass": "on-admin",
                "hubTagline": settings::get(conn, "hub_tagline", "")?,
                "hubIntro": settings::get(conn, "hub_intro", "")?,
                "hubHeroImage": settings::get(conn, "hub_hero_image", "")?,
                "hubHeroOverlay": clamp_overlay(&settings::get(conn, "hub_hero_overlay", "")?),
                "defaultLang": settings::get(conn, "default_lang", "")?,
                "premium": patreon::entitlement_status(conn, &st.cfg)?,
                "smtp": smtp_info,
                "footerNewsletter": settings::get(conn, "footer_newsletter", "")? == "1",
                "apEnabledSetting": settings::get(conn, "ap_enabled", "1")? != "0",
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-settings", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/settings`.
pub async fn save(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let is_mp = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.to_ascii_lowercase().starts_with("multipart/form-data"));

    let hero_dir = state.cfg.hero_path.clone();
    let (fields, uploaded): (Map<String, Value>, Option<String>) = if is_mp {
        match read_image_multipart(
            &state,
            parts,
            raw_body,
            "hub_hero_file",
            "",
            &hero_dir,
            "Hero-afbeelding moet jpg/png/webp/gif zijn",
        )
        .await
        {
            Ok((f, up)) => (f, up.map(|(name, _, _)| name)),
            Err(e) => return redir(&page.headers, false, &e).finish(&page.method, &page.headers),
        }
    } else {
        match read_body(&state, &page.method, &page.headers, raw_body).await {
            Ok(b) => (b, None),
            Err(r) => return r,
        }
    };

    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            if let Some(v) = fields.get("default_lang") {
                let dl = js::to_js_string(v).to_ascii_lowercase();
                settings::set(conn, "default_lang", if SUPPORTED.contains(&dl.as_str()) { &dl } else { "" })?;
            }
            if let Some(v) = fields.get("timezone") {
                let tz = js::trim(&js::to_js_string(v)).to_owned();
                let valid = if !tz.is_empty() && dates::zone(&tz).is_ok() { tz.as_str() } else { "" };
                settings::set(conn, "timezone", valid)?;
            }
            if let Some(v) = fields.get("hub_tagline") {
                let s: String = js::trim(&js::to_js_string(v)).chars().take(120).collect();
                settings::set(conn, "hub_tagline", &s)?;
            }
            if let Some(v) = fields.get("hub_intro") {
                let s: String = js::trim(&js::to_js_string(v)).chars().take(400).collect();
                settings::set(conn, "hub_intro", &s)?;
            }
            let mut remove_old: Option<String> = None;
            if let Some(fname) = uploaded {
                let old = settings::get(conn, "hub_hero_image", "")?;
                if let Some(name) = old.strip_prefix("/media/hero/") {
                    remove_old = std::path::Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned());
                }
                settings::set(conn, "hub_hero_image", &format!("/media/hero/{fname}"))?;
            } else if let Some(v) = fields.get("hub_hero_image") {
                let s: String = js::trim(&js::to_js_string(v)).chars().take(300).collect();
                settings::set(conn, "hub_hero_image", &s)?;
            }
            if let Some(v) = fields.get("hub_hero_overlay") {
                settings::set(conn, "hub_hero_overlay", &clamp_overlay(&js::to_js_string(v)).to_string())?;
            }
            Ok((remove_old, redir(&hdrs, true, "Opgeslagen")))
        })
        .await;

    match res {
        Ok((old, reply)) => {
            if let Some(fname) = old {
                let p = hero_dir.join(fname);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            }
            reply.finish(&page.method, &page.headers)
        }
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /admin/settings/smtp`.
pub async fn smtp(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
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
            if body.get("clear").and_then(Value::as_str) == Some("1") {
                for k in ["smtp_host", "smtp_port", "smtp_user", "smtp_pass", "smtp_from"] {
                    settings::set(conn, k, "")?;
                }
                return Ok(redir(&hdrs, true, "SMTP-instellingen gewist"));
            }
            for k in ["smtp_host", "smtp_port", "smtp_user", "smtp_from"] {
                let val = js::trim(&body.get(k).map(js::to_js_string).unwrap_or_default()).to_owned();
                settings::set(conn, k, &val)?;
            }
            let pass = body.get("smtp_pass").map(js::to_js_string).unwrap_or_default();
            if !pass.is_empty() {
                settings::set(conn, "smtp_pass", &pass)?;
            }
            Ok(redir(&hdrs, true, "SMTP-instellingen opgeslagen"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/settings/footer`.
pub async fn footer(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let on = body.get("footer_newsletter").is_some_and(crate::ap::is_truthy);
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            settings::set(conn, "footer_newsletter", if on { "1" } else { "0" })?;
            Ok(redir(&hdrs, true, "Footer-instelling opgeslagen"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/settings/ap`.
pub async fn ap_mode(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let enabled = if let Some(m) = body.get("mode") {
        js::to_js_string(m) != "solo"
    } else {
        body.get("ap_enabled").is_some_and(crate::ap::is_truthy)
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            settings::set(conn, "ap_enabled", if enabled { "1" } else { "0" })?;
            Ok(redir(&hdrs, true, "Modus opgeslagen"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/settings/smtp/test`.
pub async fn smtp_test(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let user_mail = page.user.as_ref().and_then(|u| u.get("email")).map(js::to_js_string).unwrap_or_default();
    let raw_to = body.get("to").map(js::to_js_string).unwrap_or_default();
    let to = js::trim(if raw_to.is_empty() { &user_mail } else { &raw_to }).to_owned();
    if !to.contains('@') {
        return redir(&page.headers, false, "Geef een geldig test-e-mailadres op.").finish(&page.method, &page.headers);
    }
    let smtp_env = state.cfg.smtp.clone();
    let mc = match state.db.run(move |conn| mail::config(conn, &smtp_env)).await {
        Ok(c) => c,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let mail_res = mail::send(
        &mc,
        mail::Mail {
            to: &to,
            subject: "Klonkt — SMTP-test",
            text: "Gelukt! Je SMTP-instellingen werken. Dit is een testbericht van je Klonkt-site.",
            html: "<p>Gelukt! Je <strong>SMTP-instellingen werken</strong>. Dit is een testbericht van je Klonkt-site.</p>",
        },
    )
    .await;
    match mail_res {
        Ok(()) => redir(&page.headers, true, &format!("Testmail verstuurd naar {to}")).finish(&page.method, &page.headers),
        Err(e) => redir(&page.headers, false, &format!("Testmail mislukt: {e}")).finish(&page.method, &page.headers),
    }
}
