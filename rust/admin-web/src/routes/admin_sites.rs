//! Sitebeheer: `src/routes/admin-sites.js` (`/admin/sites/*`).

use std::collections::HashSet;
use std::sync::LazyLock;

use axum::extract::{Extension, Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use super::admin_common::{Gate, access, json_reply, read_image_multipart};
use super::{query_param, read_body, respond};
use crate::ap::actor_id;
use crate::ap::following::webfinger_resolve;
use crate::ap::publish::{deliver_actor_update, move_account};
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::render::{render_page, row_object};
use crate::session::Session;
use crate::{js, page_data, platforms, random, themes};

static RESERVED_SLUGS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "auth", "admin", "login", "register", "logout", "archive", "search",
        "account", "sites", "comments", "posts", "media", "audio",
        "forum", "tag", "user", "users", "artiesten", "leden", "feed.xml", "atom.xml", "sitemap.xml",
        "manifest.webmanifest", "sw.js", "favicon.ico", "favicon.svg", "assets",
        "paid", "push", "guardian",
    ])
});

fn valid_owner_id(conn: &Connection, raw: Option<&Value>) -> rusqlite::Result<Option<String>> {
    let id = raw.map(js::to_js_string).unwrap_or_default();
    let trimmed = js::trim(&id);
    if trimmed.is_empty() {
        return Ok(None);
    }
    let exists = conn.query_row("SELECT 1 FROM users WHERE id = ?", [trimmed], |_| Ok(())).optional()?.is_some();
    Ok(exists.then(|| trimmed.to_owned()))
}

fn grant_site_admin(conn: &Connection, site_id: &str, user_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO site_members (site_id, user_id, role) VALUES (?, ?, 'admin')
         ON CONFLICT(site_id, user_id) DO UPDATE SET role = 'admin'",
        params![site_id, user_id],
    )?;
    Ok(())
}

fn owner_candidates(conn: &Connection) -> rusqlite::Result<Vec<Value>> {
    let mut st = conn.prepare("SELECT id, username, role FROM users ORDER BY username")?;
    let rows = st.query_map([], row_object)?;
    rows.map(|r| r.map(Value::Object)).collect()
}

pub async fn parse_ap_aliases(cfg: &Config, raw: &str, own_actor_uri: &str) -> Result<Vec<String>, String> {
    let lines: Vec<&str> = raw.split(['\n', '\r']).map(|s| js::trim(s)).filter(|s| !s.is_empty()).collect();
    if lines.len() > 5 {
        return Err(format!("{} (max 5)", lines[5]));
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
        let Some(u) = uri else { return Err(line.to_owned()) };
        if u == own_actor_uri {
            continue;
        }
        if !out.contains(&u) {
            out.push(u);
        }
    }
    Ok(out)
}

fn redir(headers: &axum::http::HeaderMap, path: &str, ok: bool, msg: &str) -> Reply {
    let key = if ok { "success" } else { "error" };
    Reply::redirect(StatusCode::FOUND, &format!("{path}?{key}={}", js::encode_uri_component(msg)), headers)
}

/// `POST /admin/sites/upload-photo`.
pub async fn upload_photo(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, raw_body) = match access(&state, &session, req, Gate::Auth).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let dir = state.cfg.avatar_path.clone();
    match read_image_multipart(&state, parts, raw_body, "photo", "site-", &dir, "Alleen JPG/PNG/WebP/GIF toegestaan").await {
        Ok((_, Some((filename, size, mime)))) => json_reply(
            StatusCode::OK,
            json!({ "ok": true, "url": format!("/media/avatars/{filename}"), "size": size, "mime": mime }),
            &page.method,
            &page.headers,
        ),
        Ok((_, None)) => json_reply(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "Geen bestand ontvangen" }),
            &page.method,
            &page.headers,
        ),
        Err(e) => json_reply(
            // Niet te lezen, dus niet bewaard (shaer-5la3): 422.
            if e == crate::media_privacy::STRIP_FAILED { StatusCode::UNPROCESSABLE_ENTITY } else { StatusCode::BAD_REQUEST },
            json!({ "ok": false, "error": e }),
            &page.method,
            &page.headers,
        ),
    }
}

/// `GET /admin/sites`.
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
                "SELECT s.id, s.slug, s.title, s.description, s.created_at,
                        s.is_public, s.robots_index, s.is_primary,
                        u.username AS owner_username,
                        (SELECT COUNT(*) FROM posts WHERE site_id = s.id) AS post_count
                 FROM sites s LEFT JOIN users u ON u.id = s.owner_id
                 ORDER BY s.is_primary DESC, s.created_at DESC",
            )?;
            let sites: Vec<Value> = stmt.query_map([], row_object)?.filter_map(Result::ok).map(Value::Object).collect();
            let data = page_data! {
                "pageTitleKey": "admin.t_sites",
                "bodyClass": "on-admin",
                "sites": sites,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-sites", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `GET /admin/sites/new`.
pub async fn new_form(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let owner_q = query_param(parts.uri.query(), "owner");
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let owner_id = valid_owner_id(conn, owner_q.as_deref().map(Value::from).as_ref())?.unwrap_or(uid);
            let users = owner_candidates(conn)?;
            let site = json!({
                "slug": "", "owner_id": owner_id,
                "title": "", "description": "", "tagline": "", "language": "nl",
                "palette": "klonkt", "accent": "#e8b04b", "profile_photo": "",
                "profile_enabled": 1, "profile_name": "", "profile_bio": "",
                "is_public": 1, "robots_index": 1, "require_login_to_comment": 1,
                "enable_audio_player": 1, "comments_moderation_mode": "moderate",
                "feed_view_default": "grid", "feed_view_switch": 1,
                "show_search": 1, "show_archive_link": 1,
                "title_template": "{title} — {site}", "twitter": "", "canonical": "",
                "google_verification": "", "bing_verification": "", "pinterest_verification": "", "yandex_verification": "",
                "custom_css": "", "custom_head_html": "", "custom_foot_html": "",
            });
            let data = page_data! {
                "pageJs": "admin-site-edit",
                "pageTitleKey": "admin.t_newsite",
                "bodyClass": "on-admin",
                "isNew": true,
                "site": site,
                "users": users,
                "palettes": themes::list_palettes(),
                "layouts": st.themes.list_json(),
                "accents": themes::list_accents(),
                "platforms": platforms::list_platforms(),
                "apAliases": "",
                "error": Value::Null,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-site-edit", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/sites/create`.
pub async fn create(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    static SLUG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9_-]{2,40}$").unwrap());
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let slug = js::trim(&body.get("slug").map(js::to_js_string).unwrap_or_default()).to_ascii_lowercase();
    if !SLUG_RE.is_match(&slug) {
        return redir(&page.headers, "/admin/sites/new", false, "Slug: 2-40 chars, letters/numbers/underscore/dash")
            .finish(&page.method, &page.headers);
    }
    if RESERVED_SLUGS.contains(slug.as_str()) {
        return redir(&page.headers, "/admin/sites/new", false, "That slug is reserved").finish(&page.method, &page.headers);
    }
    let self_id = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let exists = conn.query_row("SELECT id FROM sites WHERE slug = ?", [&slug], |_| Ok(())).optional()?.is_some();
            if exists {
                return Ok(redir(&hdrs, "/admin/sites/new", false, "Slug already taken"));
            }
            let truthy_or = |k: &str, def: bool| -> i32 {
                match body.get(k) {
                    None => i32::from(def),
                    Some(v) => i32::from(crate::ap::is_truthy(v)),
                }
            };
            let title: String = body.get("title").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| slug.clone()).chars().take(200).collect();
            let desc: String = body.get("description").map(js::to_js_string).unwrap_or_default().chars().take(500).collect();
            let tagline: String = body.get("tagline").map(js::to_js_string).unwrap_or_default().chars().take(200).collect();
            let owner_id = valid_owner_id(conn, body.get("owner_id"))?.unwrap_or(self_id);
            let lang = body.get("language").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "nl".into());
            let palette = body.get("palette").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "klonkt".into());
            let accent = body.get("accent").map(js::to_js_string).and_then(|h| themes::validate_accent(&h).map(str::to_owned)).unwrap_or_else(|| "#e8b04b".into());
            let photo = body.get("profile_photo").map(js::to_js_string).filter(|s| !s.is_empty());
            let feed_def = if body.get("feed_view_default").and_then(Value::as_str) == Some("grid") || !body.contains_key("feed_view_default") { "grid" } else { "reader" };
            let site_id = random::uuid_v4();
            conn.execute(
                "INSERT INTO sites (
                    id, slug, title, description, tagline, owner_id,
                    language, palette, accent, profile_photo,
                    is_public, robots_index, require_login_to_comment, enable_audio_player,
                    feed_view_default
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    site_id, slug, title, desc, tagline, owner_id,
                    lang, palette, accent, photo,
                    truthy_or("is_public", true),
                    truthy_or("robots_index", true),
                    truthy_or("require_login_to_comment", true),
                    truthy_or("enable_audio_player", true),
                    feed_def,
                ],
            )?;
            grant_site_admin(conn, &site_id, &owner_id)?;
            Ok(redir(&hdrs, &format!("/admin/sites/{slug}/edit"), true, "Site aangemaakt"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `GET /admin/sites/:slug/edit`.
pub async fn edit_form(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(slug): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, parts, _body) = match access(&state, &session, req, Gate::SiteManagerBySlug(slug.clone())).await {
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
            let Some(site_obj) = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug], row_object).optional()? else {
                return Ok(Reply::redirect(StatusCode::FOUND, "/admin/sites?error=Not+found", &hdrs));
            };
            let site = Value::Object(site_obj);
            let title = site.get("title").map(js::to_js_string).unwrap_or_default();
            let aliases = site
                .get("ap_aliases")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
                .map(|arr| arr.iter().map(js::to_js_string).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            let users = owner_candidates(conn)?;
            let data = page_data! {
                "pageJs": "admin-site-edit",
                "pageTitleKey": "admin.t_editsite",
                "pageTitleVars": json!({ "title": title }),
                "bodyClass": "on-admin",
                "isNew": false,
                "site": site,
                "users": users,
                "palettes": themes::list_palettes(),
                "layouts": st.themes.list_json(),
                "accents": themes::list_accents(),
                "platforms": platforms::list_platforms(),
                "apAliases": aliases,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-site-edit", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/sites/:slug/move`.
pub async fn move_post(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(slug): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManagerBySlug(slug.clone())).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let exists = state
        .db
        .run({
            let sl = slug.clone();
            move |conn| conn.query_row("SELECT 1 FROM sites WHERE slug = ?", [sl], |_| Ok(())).optional()
        })
        .await;
    if !matches!(exists, Ok(Some(_))) {
        return Reply::redirect(StatusCode::FOUND, "/admin/sites?error=Not+found", &page.headers).finish(&page.method, &page.headers);
    }
    let target = body.get("move_target").map(js::to_js_string).unwrap_or_default();
    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &page.headers).base_url);
    match move_account(&state, &base, &slug, &target).await {
        Ok((tgt, inboxes)) => {
            redir(
                &page.headers,
                &format!("/admin/sites/{slug}/edit"),
                true,
                &format!("Verhuizing aangekondigd naar {tgt} ({inboxes} inboxen)."),
            )
            .finish(&page.method, &page.headers)
        }
        Err((code, _)) => {
            let msg = match code {
                "guarded_account" => "Dit account heeft guardians; verhuizen kan pas als de guardianship mee kan (shaer-tge).",
                "no_backreference" => "Het nieuwe profiel claimt dit account niet in zijn aliassen. Zet daar eerst dit adres als alias.",
                "not_found" => "Nieuw adres niet gevonden. Gebruik @naam@server of een actor-URL.",
                "unreachable" => "Het nieuwe profiel is niet bereikbaar.",
                "self" => "Dat is dit account zelf.",
                _ => "Verhuizen mislukte; probeer het opnieuw.",
            };
            redir(&page.headers, &format!("/admin/sites/{slug}/edit"), false, msg).finish(&page.method, &page.headers)
        }
    }
}

/// `POST /admin/sites/:slug/save`.
pub async fn save(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(slug): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManagerBySlug(slug.clone())).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let sl_c = slug.clone();
    let row: Option<(String, Option<String>)> = match state
        .db
        .run(move |conn| {
            conn.query_row("SELECT id, ap_aliases FROM sites WHERE slug = ?", [sl_c], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let Some((site_id, cur_aliases)) = row else {
        return Reply::redirect(StatusCode::FOUND, "/admin/sites?error=Not+found", &page.headers).finish(&page.method, &page.headers);
    };

    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let mut new_aliases_json = cur_aliases.clone();
    if let Some(raw_al) = body.get("ap_aliases") {
        let raw_str = js::to_js_string(raw_al);
        match parse_ap_aliases(&state.cfg, &raw_str, &actor_id(&base, &slug)).await {
            Ok(arr) => new_aliases_json = (!arr.is_empty()).then(|| json!(arr).to_string()),
            Err(e) => {
                return redir(
                    &page.headers,
                    &format!("/admin/sites/{slug}/edit"),
                    false,
                    &format!("Alias niet herkend of niet vindbaar: {e}"),
                )
                .finish(&page.method, &page.headers);
            }
        }
    }

    let aliases_changed = cur_aliases != new_aliases_json;
    let role = page.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str).unwrap_or("").to_owned();
    let st_c = state.clone();
    let hdrs = page.headers.clone();
    let sl_c = slug.clone();
    let al_c = new_aliases_json.clone();

    let res = state
        .db
        .run(move |conn| {
            let feed_alt = match body.get("feed_alt_view").and_then(Value::as_str) {
                Some(v @ ("timeline" | "auto")) => v,
                _ => "reader",
            };
            let feed_def = if body.get("feed_view_default").and_then(Value::as_str) == Some("grid") { "grid" } else { feed_alt };
            let theme_override = match body.get("theme_override").and_then(Value::as_str) {
                Some(v @ ("light" | "dark")) => v,
                _ => "",
            };
            let layout = body
                .get("layout")
                .and_then(Value::as_str)
                .filter(|l| st_c.themes.get(l).is_some())
                .map(str::to_owned);
            let accent = body
                .get("accent")
                .map(js::to_js_string)
                .and_then(|h| themes::validate_accent(&h).map(str::to_owned))
                .unwrap_or_else(|| "#e8b04b".into());
            let flag = |k: &str| i32::from(body.get(k).is_some_and(crate::ap::is_truthy));
            let text_lim = |k: &str, max: usize| -> String {
                body.get(k).map(js::to_js_string).unwrap_or_default().chars().take(max).collect()
            };
            let opt_str = |k: &str| -> Option<String> { body.get(k).map(js::to_js_string).filter(|s| !s.is_empty()) };

            conn.execute(
                "UPDATE sites SET
                   title = ?, description = ?, tagline = ?, language = ?,
                   palette = ?, accent = ?, theme_override = ?, layout = ?, profile_photo = ?,
                   profile_enabled = ?,
                   ap_aliases = ?,
                   is_public = ?, robots_index = ?, require_login_to_comment = ?,
                   enable_audio_player = ?,
                   approve_followers = ?,
                   feed_view_default = ?, feed_view_switch = ?, feed_alt_view = ?, reader_full_page = ?,
                   show_search = ?, show_archive_link = ?,
                   custom_css = ?, custom_head_html = ?, custom_foot_html = ?,
                   updated_at = CURRENT_TIMESTAMP
                 WHERE id = ?",
                params![
                    text_lim("title", 200),
                    text_lim("description", 500),
                    text_lim("tagline", 200),
                    body.get("language").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "nl".into()),
                    body.get("palette").map(js::to_js_string).filter(|s| !s.is_empty()).unwrap_or_else(|| "klonkt".into()),
                    accent,
                    theme_override,
                    layout,
                    opt_str("profile_photo"),
                    flag("profile_enabled"),
                    al_c,
                    flag("is_public"),
                    flag("robots_index"),
                    flag("require_login_to_comment"),
                    flag("enable_audio_player"),
                    flag("approve_followers"),
                    feed_def,
                    flag("feed_view_switch"),
                    feed_alt,
                    flag("reader_full_page"),
                    flag("show_search"),
                    flag("show_archive_link"),
                    opt_str("custom_css"),
                    opt_str("custom_head_html"),
                    opt_str("custom_foot_html"),
                    site_id,
                ],
            )?;
            if role == "god"
                && let Some(new_owner) = valid_owner_id(conn, body.get("owner_id"))?
            {
                conn.execute("UPDATE sites SET owner_id = ? WHERE id = ?", params![new_owner, site_id])?;
                grant_site_admin(conn, &site_id, &new_owner)?;
            }
            Ok(redir(&hdrs, &format!("/admin/sites/{sl_c}/edit"), true, "Opgeslagen"))
        })
        .await;
    if res.is_ok() && aliases_changed {
        let st_bg = state.clone();
        let b_bg = Origin::of(&state.cfg, &page.headers).base_url;
        tokio::spawn(async move { deliver_actor_update(&st_bg, &b_bg, &slug).await });
    }
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/sites/:slug/make-primary`.
pub async fn make_primary(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(slug): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let sid: Option<String> = conn.query_row("SELECT id FROM sites WHERE slug = ?", [&slug], |r| r.get(0)).optional()?;
            let Some(sid) = sid else {
                return Ok(Reply::redirect(StatusCode::FOUND, "/admin/sites?error=Niet+gevonden", &hdrs));
            };
            let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            tx.execute("UPDATE sites SET is_primary = 0", [])?;
            tx.execute("UPDATE sites SET is_primary = 1 WHERE id = ?", [sid])?;
            tx.commit()?;
            Ok(redir(&hdrs, "/admin/sites", true, "Primaire site bijgewerkt"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /admin/sites/:slug/delete`.
pub async fn delete(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(slug): Path<String>,
    req: Request,
) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let sid: Option<String> = conn.query_row("SELECT id FROM sites WHERE slug = ?", [&slug], |r| r.get(0)).optional()?;
            let Some(sid) = sid else {
                return Ok(Reply::redirect(StatusCode::FOUND, "/admin/sites?error=Not+found", &hdrs));
            };
            let cnt: i64 = conn.query_row("SELECT COUNT(*) FROM posts WHERE site_id = ?", [&sid], |r| r.get(0))?;
            if cnt > 0 {
                return Ok(redir(&hdrs, "/admin/sites", false, &format!("Cannot delete: site has {cnt} post(s). Delete posts first.")));
            }
            conn.execute("DELETE FROM site_members WHERE site_id = ?", [&sid])?;
            conn.execute("DELETE FROM audio_tracks WHERE site_id = ?", [&sid])?;
            conn.execute("DELETE FROM sites WHERE id = ?", [&sid])?;
            Ok(redir(&hdrs, "/admin/sites", true, "Site deleted"))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
