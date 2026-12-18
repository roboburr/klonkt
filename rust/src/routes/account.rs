//! Accountbeheer: `src/routes/account.js` (`/account`, `/account/profile`,
//! `/account/lang`, `/account/site`, `/account/links`, `/account/oauth/revoke`,
//! `/account/password`, `/account/avatar`, `/account/avatar/remove`, en in PAP
//! `/account/follow-requests` en `/account/sent-follow-requests/retract`).

use std::collections::HashSet;
use std::sync::LazyLock;

use axum::extract::{Extension, FromRequest, Multipart, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::pap_actor::actor_settings;
use super::{guard, query_param, read_body, respond};
use crate::ap::following::{list_sent_follow_requests, retract_follow_request};
use crate::ap::is_truthy;
use crate::ap::publish::{decide_owner_follow_request, deliver_actor_update, list_owner_follow_requests};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::i18n::{SUPPORTED, resolve_lang_with, t};
use crate::oauth;
use crate::pap::{can_federate, record_pap_media_owner};
use crate::password::{compare as pw_compare, hash_sync};
use crate::platforms;
use crate::render::{PageRequest, primary_site, render_page, row_object};
use crate::session::{Session, end_sessions_of};
use crate::{js, page_data, random, settings};

const MAX_AVATAR_BYTES: usize = 5 * 1024 * 1024;
const ALLOWED_AVATAR_EXT: [&str; 5] = [".jpg", ".jpeg", ".png", ".webp", ".gif"];

static RESERVED_USERNAMES: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "admin", "account", "auth", "login", "register", "logout", "user", "users", "api", "fediverse", "posts", "media", "audio",
        "assets", "cirkel", "authorize_interaction",
    ])
});

pub(crate) fn owned_site(conn: &Connection, user: Option<&Value>) -> rusqlite::Result<Option<Value>> {
    let Some(u) = user.filter(|v| is_truthy(v)) else { return Ok(None) };
    let uid = u.get("id").map(js::to_js_string).unwrap_or_default();
    let mut site = conn
        .query_row(
            "SELECT id, title, tagline, slug, owner_id, profile_photo, profile_links FROM sites WHERE owner_id = ? ORDER BY created_at LIMIT 1",
            [&uid],
            row_object,
        )
        .optional()?
        .map(Value::Object);
    if site.is_none() && u.get("role").and_then(Value::as_str) == Some("god") {
        site = primary_site(conn)?.map(Value::Object);
    }
    Ok(site)
}

fn spawn_announce_actor(state: AppState, base: String, site: Value) {
    let Some(owner_id) = site.get("owner_id").map(js::to_js_string) else { return };
    let Some(slug) = site.get("slug").and_then(Value::as_str).map(str::to_owned) else { return };
    tokio::spawn(async move {
        let pap = state.cfg.pap;
        let allowed = state
            .db
            .run(move |conn| can_federate(conn, pap, &owner_id))
            .await
            .unwrap_or(false);
        if allowed {
            deliver_actor_update(&state, &base, &slug).await;
        }
    });
}

fn acct_redirect(headers: &axum::http::HeaderMap, ok: bool, msg: &str, hash: &str) -> Reply {
    let param = if ok { "success" } else { "error" };
    Reply::redirect(StatusCode::FOUND, &format!("/account?{param}={}{hash}", js::encode_uri_component(msg)), headers)
}

async fn check_access(
    state: &AppState,
    session: &Session,
    req: Request,
) -> Result<(PageRequest, axum::http::request::Parts, axum::body::Body), Response> {
    let (parts, body) = req.into_parts();
    let page = PageRequest::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions);
    if let Some(r) = guard::rest_of_app(state, &page).await {
        return Err(r);
    }
    if let Some(r) = guard::require_auth(Some(session), &parts.uri, &parts.headers) {
        return Err(r.finish(&parts.method, &parts.headers));
    }
    Ok((page, parts, body))
}

/// `GET /account`.
pub async fn page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, parts, _body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (st, p) = (state.clone(), page.clone());
    let q = parts.uri.query().map(str::to_owned);
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_val = page.user.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(mut account) = conn
                .query_row(
                    "SELECT id, username, email, role, bio, avatar_url, created_at, password_hash, google_sub, lang, pap_status FROM users WHERE id = ?",
                    [&uid],
                    row_object,
                )
                .optional()? else {
                    return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
                };
            let pw = account.get("password_hash").and_then(Value::as_str).unwrap_or("");
            let has_password = !pw.is_empty() && pw != "!google-oauth";
            account.shift_remove("password_hash");
            account.shift_remove("google_sub");

            let editable_site = owned_site(conn, user_val.as_ref())?;
            let owns_pap_actor = st.cfg.pap
                && editable_site.as_ref().and_then(|s| s.get("owner_id")).map(js::to_js_string).as_deref() == Some(uid.as_str());
            let slug = editable_site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("");
            let site_avatar = editable_site.as_ref().and_then(|s| s.get("profile_photo")).cloned().unwrap_or(Value::Null);
            let profile_links = platforms::parse_profile_links(editable_site.as_ref().and_then(|s| s.get("profile_links")));
            let pap_actor = if st.cfg.pap {
                actor_settings(conn, &st.cfg, &st.themes, &p, &uid)?.unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let base_req = Origin::of(&st.cfg, &p.headers).base_url;
            let follow_requests: Vec<Value> = if owns_pap_actor {
                list_owner_follow_requests(conn, st.cfg.pap, &base_req, slug)
                    .into_iter()
                    .map(|r| Value::Object(r.to_map()))
                    .collect()
            } else {
                Vec::new()
            };
            let sent_follow_requests: Vec<Value> = if owns_pap_actor {
                list_sent_follow_requests(conn, st.cfg.pap, slug)
                    .into_iter()
                    .map(|r| Value::Object(r.to_map()))
                    .collect()
            } else {
                Vec::new()
            };
            let authorizations = oauth::list_authorizations(conn, &uid)?;
            let success = query_param(q.as_deref(), "success").filter(|s| !s.is_empty());
            let error = query_param(q.as_deref(), "error").filter(|s| !s.is_empty());
            let data = page_data! {
                "liveTopic": "account",
                "pageTitle": "Account",
                "bodyClass": "on-special",
                "pageJs": "profile-links",
                "platforms": platforms::list_platforms(),
                "profileLinks": profile_links,
                "account": Value::Object(account),
                "hasPassword": has_password,
                "editableSite": editable_site.unwrap_or(Value::Null),
                "papActor": pap_actor,
                "followRequests": follow_requests,
                "sentFollowRequests": sent_follow_requests,
                "siteAvatar": site_avatar,
                "authorizations": authorizations,
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/account", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /account/profile`.
pub async fn profile(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    static USER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{2,30}$").unwrap());
    static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap());

    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let cur_username = page.user.as_ref().and_then(|u| u.get("username")).map(js::to_js_string).unwrap_or_default();
    let bio_raw = body.get("bio").map(js::to_js_string).unwrap_or_default();
    let bio_trim: String = bio_raw.chars().take(500).collect();
    let bio = js::trim(&bio_trim).to_owned();
    let username = js::trim(&body.get("username").map(js::to_js_string).unwrap_or_default()).to_owned();
    let email = js::trim(&body.get("email").map(js::to_js_string).unwrap_or_default()).to_owned();

    let sess_c = session.clone();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            if !username.is_empty() && username != cur_username {
                if !USER_RE.is_match(&username) {
                    return Ok(acct_redirect(&hdrs, false, "Gebruikersnaam: 2-30 tekens; letters, cijfers, _ en - .", ""));
                }
                if RESERVED_USERNAMES.contains(username.to_ascii_lowercase().as_str()) {
                    return Ok(acct_redirect(&hdrs, false, "Die gebruikersnaam is gereserveerd.", ""));
                }
                let taken = conn
                    .query_row("SELECT 1 FROM users WHERE LOWER(username) = LOWER(?) AND id != ?", params![username, uid], |_| Ok(()))
                    .optional()?
                    .is_some();
                if taken {
                    return Ok(acct_redirect(&hdrs, false, "Die gebruikersnaam is al in gebruik.", ""));
                }
                conn.execute("UPDATE users SET username = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![username, uid])?;
                sess_c.set_user_field("username", json!(username));
            }
            if !email.is_empty() {
                if !EMAIL_RE.is_match(&email) || email.len() > 254 {
                    return Ok(acct_redirect(&hdrs, false, "Voer een geldig e-mailadres in.", ""));
                }
                let taken = conn
                    .query_row("SELECT 1 FROM users WHERE LOWER(email) = LOWER(?) AND id != ?", params![email, uid], |_| Ok(()))
                    .optional()?
                    .is_some();
                if taken {
                    return Ok(acct_redirect(&hdrs, false, "Dit e-mailadres is al in gebruik.", ""));
                }
                conn.execute("UPDATE users SET email = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![email, uid])?;
                sess_c.set_user_field("email", json!(email));
            }
            let bio_db = (!bio.is_empty()).then_some(bio);
            conn.execute("UPDATE users SET bio = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![bio_db, uid])?;
            Ok(acct_redirect(&hdrs, true, "Profiel bijgewerkt", ""))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /account/lang`.
pub async fn lang(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let code = body.get("lang").and_then(Value::as_str).filter(|c| SUPPORTED.contains(c)).map(str::to_owned);
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    if let Some(c) = code {
        let uid_c = uid.clone();
        let c_db = c.clone();
        if let Err(e) = state
            .db
            .run(move |conn| {
                conn.execute("UPDATE users SET lang = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![c_db, uid_c])?;
                Ok(())
            })
            .await
        {
            return respond(&state, Err(e), &page.method, &page.headers);
        }
        session.set_user_field("lang", json!(c));
        session.set("lang", json!(c));
    }
    acct_redirect(&page.headers, true, "Taal opgeslagen", "").finish(&page.method, &page.headers)
}

/// `POST /account/site`.
pub async fn site(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let user_val = page.user.clone();
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let role = page.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str).unwrap_or("").to_owned();
    let title_slice: String = body.get("site_title").map(js::to_js_string).unwrap_or_default().chars().take(200).collect();
    let title = js::trim(&title_slice).to_owned();
    let tag_slice: String = body.get("site_tagline").map(js::to_js_string).unwrap_or_default().chars().take(200).collect();
    let tagline = js::trim(&tag_slice).to_owned();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(s) = owned_site(conn, user_val.as_ref())? else {
                return Ok((None, acct_redirect(&hdrs, false, "Geen site om te bewerken.", "")));
            };
            let owner = s.get("owner_id").map(js::to_js_string).unwrap_or_default();
            if owner != uid && role != "god" {
                return Ok((None, acct_redirect(&hdrs, false, "Geen rechten om deze site te bewerken.", "")));
            }
            if title.is_empty() {
                return Ok((None, acct_redirect(&hdrs, false, "Site-naam mag niet leeg zijn.", "")));
            }
            let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
            let tag_db = (!tagline.is_empty()).then_some(tagline);
            conn.execute("UPDATE sites SET title = ?, tagline = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![title, tag_db, sid])?;
            Ok((Some(s), acct_redirect(&hdrs, true, "Site-naam bijgewerkt", "")))
        })
        .await;
    match res {
        Ok((Some(s), reply)) => {
            if state.cfg.pap {
                let base = Origin::of(&state.cfg, &page.headers).base_url;
                spawn_announce_actor(state.clone(), base, s);
            }
            reply.finish(&page.method, &page.headers)
        }
        Ok((None, reply)) => reply.finish(&page.method, &page.headers),
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /account/links`.
pub async fn links(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let user_val = page.user.clone();
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let role = page.user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str).unwrap_or("").to_owned();
    let encoded_links = platforms::build_profile_links(&body);
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(s) = owned_site(conn, user_val.as_ref())? else {
                return Ok((None, acct_redirect(&hdrs, false, "Geen site om te bewerken.", "")));
            };
            let owner = s.get("owner_id").map(js::to_js_string).unwrap_or_default();
            if owner != uid && role != "god" {
                return Ok((None, acct_redirect(&hdrs, false, "Geen rechten om deze site te bewerken.", "")));
            }
            let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
            conn.execute("UPDATE sites SET profile_links = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![encoded_links, sid])?;
            Ok((Some(s), acct_redirect(&hdrs, true, "Links bijgewerkt", "#links")))
        })
        .await;
    match res {
        Ok((Some(s), reply)) => {
            if state.cfg.pap {
                let base = Origin::of(&state.cfg, &page.headers).base_url;
                spawn_announce_actor(state.clone(), base, s);
            }
            reply.finish(&page.method, &page.headers)
        }
        Ok((None, reply)) => reply.finish(&page.method, &page.headers),
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /account/oauth/revoke`.
pub async fn oauth_revoke(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_lang = page.user.as_ref().and_then(|u| u.get("lang")).and_then(Value::as_str).map(str::to_owned);
    let sess_lang = session.get("lang");
    let def_lang = state.cfg.default_lang.clone();
    let token_hash = body.get("token_hash").and_then(Value::as_str).unwrap_or("").to_owned();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let db_def = settings::get(conn, "default_lang", "")?;
            let lang = resolve_lang_with(sess_lang.as_ref(), user_lang.as_deref(), Some(&db_def), &def_lang, &hdrs);
            let ok = oauth::revoke_authorization(conn, &uid, &token_hash);
            let msg = t(lang, if ok { "acct.oauth_revoked" } else { "acct.oauth_revoke_none" }, &[]);
            Ok(acct_redirect(&hdrs, ok, &msg, ""))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /account/password`.
pub async fn password(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let current = body.get("current").and_then(Value::as_str).unwrap_or("").to_owned();
    let new_pw = body.get("new_password").and_then(Value::as_str).unwrap_or("").to_owned();
    let confirm = body.get("confirm").and_then(Value::as_str).unwrap_or("").to_owned();
    let hdrs = &page.headers;
    if current.is_empty() || new_pw.is_empty() || confirm.is_empty() {
        return acct_redirect(hdrs, false, "Alle wachtwoordvelden zijn verplicht", "").finish(&page.method, hdrs);
    }
    if new_pw.encode_utf16().count() < 8 {
        return acct_redirect(hdrs, false, "Nieuw wachtwoord moet minstens 8 tekens zijn", "").finish(&page.method, hdrs);
    }
    if new_pw != confirm {
        return acct_redirect(hdrs, false, "Nieuwe wachtwoorden komen niet overeen", "").finish(&page.method, hdrs);
    }

    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let keep_sid = session.id();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let row: Option<String> = conn
                .query_row("SELECT password_hash FROM users WHERE id = ?", [&uid], |r| r.get::<_, Option<String>>(0))
                .optional()?
                .flatten();
            let Some(hash) = row.filter(|h| !h.is_empty() && h != "!google-oauth") else {
                return Ok(acct_redirect(&hdrs, false, "Dit account heeft geen wachtwoord (Google-login)", ""));
            };
            if !pw_compare(&current, &hash).unwrap_or(false) {
                return Ok(acct_redirect(&hdrs, false, "Huidig wachtwoord is onjuist", ""));
            }
            let Ok(new_hash) = hash_sync(&json!(new_pw)) else {
                return Ok(Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("Password hash failed"));
            };
            conn.execute("UPDATE users SET password_hash = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![new_hash, uid])?;
            end_sessions_of(conn, &uid, keep_sid.as_deref())?;
            Ok(acct_redirect(
                &hdrs,
                true,
                "Wachtwoord gewijzigd. Je andere sessies en gekoppelde apps zijn uitgelogd.",
                "",
            ))
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}

/// `POST /account/avatar`.
pub async fn avatar(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let req = Request::from_parts(parts, raw_body);
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_val = page.user.clone();
    let pap = state.cfg.pap;

    let site_opt = if pap {
        let s = match state.db.run(move |conn| owned_site(conn, user_val.as_ref())).await {
            Ok(s) => s,
            Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
        };
        if s.as_ref().and_then(|v| v.get("owner_id")).map(js::to_js_string).as_deref() != Some(uid.as_str()) {
            return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers);
        }
        s
    } else {
        None
    };

    let Ok(mut multipart) = Multipart::from_request(req, &state).await else {
        return acct_redirect(&page.headers, false, "No file uploaded", "").finish(&page.method, &page.headers);
    };
    let mut file_bytes: Option<(String, Vec<u8>)> = None;
    while let Ok(Some(mut field)) = multipart.next_field().await {
        if field.name() != Some("avatar") {
            continue;
        }
        let orig = field.file_name().unwrap_or("").to_owned();
        let ext = std::path::Path::new(&orig)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        if !ALLOWED_AVATAR_EXT.contains(&ext.as_str()) {
            return acct_redirect(&page.headers, false, "Avatar must be jpg/png/webp/gif", "").finish(&page.method, &page.headers);
        }
        let mut buf = Vec::new();
        while let Ok(Some(chunk)) = field.chunk().await {
            if buf.len() + chunk.len() > MAX_AVATAR_BYTES {
                return acct_redirect(&page.headers, false, "File too large", "").finish(&page.method, &page.headers);
            }
            buf.extend_from_slice(&chunk);
        }
        file_bytes = Some((ext, buf));
        break;
    }

    let Some((ext, bytes)) = file_bytes else {
        return acct_redirect(&page.headers, false, "No file uploaded", "").finish(&page.method, &page.headers);
    };

    let uid_c = uid.clone();
    let suspended = if site_opt.is_some() {
        state
            .db
            .run(move |conn| {
                Ok(conn
                    .query_row("SELECT 1 FROM users WHERE id = ? AND pap_suspended_at IS NOT NULL", [&uid_c], |_| Ok(()))
                    .is_ok())
            })
            .await
            .unwrap_or(false)
    } else {
        false
    };
    if suspended {
        return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers);
    }

    let dir = state.cfg.avatar_path.clone();
    let raw_name = format!("{}{ext}", random::uuid_v4());
    let raw_name_c = raw_name.clone();
    let dir_c = dir.clone();
    let converted = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        std::fs::create_dir_all(&dir_c)?;
        std::fs::write(dir_c.join(&raw_name_c), &bytes)?;
        Ok(crate::thumbnails::to_webp(&dir_c, &raw_name_c))
    })
    .await;
    let final_name = match converted {
        Ok(Ok(n)) => n,
        _ => return Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).end().finish(&page.method, &page.headers),
    };
    let rel_path = format!("avatars/{final_name}");
    let url = format!("/media/{rel_path}");

    if let Some(site) = site_opt {
        let site_id = site.get("id").map(js::to_js_string).unwrap_or_default();
        let uid_c = uid.clone();
        let rel_c = rel_path.clone();
        let url_c = url.clone();
        let db_res = state
            .db
            .run(move |conn| {
                record_pap_media_owner(conn, &rel_c, &uid_c)?;
                conn.execute("UPDATE sites SET profile_photo = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![url_c, site_id])?;
                Ok(())
            })
            .await;
        if let Err(e) = db_res {
            let p = dir.join(&final_name);
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            return respond(&state, Err(e), &page.method, &page.headers);
        }
        let base = Origin::of(&state.cfg, &page.headers).base_url;
        spawn_announce_actor(state.clone(), base, site);
        return Reply::redirect(StatusCode::FOUND, "/account#actor", &page.headers).finish(&page.method, &page.headers);
    }

    let uid_c = uid.clone();
    let url_c = url.clone();
    let old_url = state
        .db
        .run(move |conn| {
            let old: Option<String> = conn
                .query_row("SELECT avatar_url FROM users WHERE id = ?", [&uid_c], |r| r.get(0))
                .optional()?
                .flatten();
            conn.execute("UPDATE users SET avatar_url = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?", params![url_c, uid_c])?;
            Ok(old)
        })
        .await;
    match old_url {
        Ok(old) => {
            if let Some(o) = old.filter(|s| s.starts_with("/media/avatars/"))
                && let Some(fname) = std::path::Path::new(&o).file_name()
            {
                let p = dir.join(fname);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            }
            session.set_user_field("avatar_url", json!(url));
            acct_redirect(&page.headers, true, "Avatar updated", "").finish(&page.method, &page.headers)
        }
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /account/avatar/remove`.
pub async fn avatar_remove(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, _raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_val = page.user.clone();
    if state.cfg.pap {
        let res = state
            .db
            .run(move |conn| {
                let s = owned_site(conn, user_val.as_ref())?;
                if s.as_ref().and_then(|v| v.get("owner_id")).map(js::to_js_string).as_deref() != Some(uid.as_str()) {
                    return Ok(None);
                }
                let s = s.unwrap();
                let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
                conn.execute("UPDATE sites SET profile_photo = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?", [sid])?;
                Ok(Some(s))
            })
            .await;
        return match res {
            Ok(None) => Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers),
            Ok(Some(s)) => {
                let base = Origin::of(&state.cfg, &page.headers).base_url;
                spawn_announce_actor(state.clone(), base, s);
                Reply::redirect(StatusCode::FOUND, "/account#actor", &page.headers).finish(&page.method, &page.headers)
            }
            Err(e) => respond(&state, Err(e), &page.method, &page.headers),
        };
    }

    let dir = state.cfg.avatar_path.clone();
    let res = state
        .db
        .run(move |conn| {
            let old: Option<String> = conn
                .query_row("SELECT avatar_url FROM users WHERE id = ?", [&uid], |r| r.get(0))
                .optional()?
                .flatten();
            conn.execute("UPDATE users SET avatar_url = NULL, updated_at = CURRENT_TIMESTAMP WHERE id = ?", [&uid])?;
            Ok(old)
        })
        .await;
    match res {
        Ok(old) => {
            if let Some(o) = old.filter(|s| s.starts_with("/media/avatars/"))
                && let Some(fname) = std::path::Path::new(&o).file_name()
            {
                let p = dir.join(fname);
                let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(p)).await;
            }
            session.set_user_field("avatar_url", Value::Null);
            acct_redirect(&page.headers, true, "Avatar removed", "").finish(&page.method, &page.headers)
        }
        Err(e) => respond(&state, Err(e), &page.method, &page.headers),
    }
}

/// `POST /account/follow-requests` (alleen PAP).
pub async fn follow_requests(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_val = page.user.clone();
    let check = state
        .db
        .run(move |conn| {
            if !can_federate(conn, true, &uid)? {
                return Ok(None);
            }
            let s = owned_site(conn, user_val.as_ref())?;
            if s.as_ref().and_then(|v| v.get("owner_id")).map(js::to_js_string).as_deref() != Some(uid.as_str()) {
                return Ok(None);
            }
            Ok(s.and_then(|v| v.get("slug").and_then(Value::as_str).map(str::to_owned)))
        })
        .await;
    let slug = match check {
        Ok(Some(sl)) => sl,
        Ok(None) => return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers),
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    let decision = body.get("decision").and_then(Value::as_str).unwrap_or("");
    let base = Origin::of(&state.cfg, &page.headers).base_url;
    let (st, err) = decide_owner_follow_request(&state, &base, &slug, id, decision).await;
    if err.is_some() {
        let code = StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_REQUEST);
        return Reply::new().status(code).end().finish(&page.method, &page.headers);
    }
    Reply::redirect(StatusCode::SEE_OTHER, "/account#follow-requests", &page.headers).finish(&page.method, &page.headers)
}

/// `POST /account/sent-follow-requests/retract` (alleen PAP).
pub async fn sent_follow_retract(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _parts, raw_body) = match check_access(&state, &session, req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let user_val = page.user.clone();
    let check = state
        .db
        .run(move |conn| {
            let s = owned_site(conn, user_val.as_ref())?;
            if s.as_ref().and_then(|v| v.get("owner_id")).map(js::to_js_string).as_deref() != Some(uid.as_str()) {
                return Ok(None);
            }
            Ok(s.and_then(|v| v.get("slug").and_then(Value::as_str).map(str::to_owned)))
        })
        .await;
    let slug = match check {
        Ok(Some(sl)) => sl,
        Ok(None) => return Reply::new().status(StatusCode::FORBIDDEN).end().finish(&page.method, &page.headers),
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    let actor_uri = body.get("actor_uri").and_then(Value::as_str).unwrap_or("");
    let fid = body.get("id").and_then(Value::as_str).unwrap_or("");
    let base = Origin::of(&state.cfg, &page.headers).base_url;
    match retract_follow_request(&state, &base, &slug, actor_uri, fid).await {
        Ok(_) => Reply::redirect(StatusCode::SEE_OTHER, "/account#sent-follow-requests", &page.headers).finish(&page.method, &page.headers),
        Err((st, _)) => Reply::new()
            .status(StatusCode::from_u16(st).unwrap_or(StatusCode::BAD_REQUEST))
            .end()
            .finish(&page.method, &page.headers),
    }
}
