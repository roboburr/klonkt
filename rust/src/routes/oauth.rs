//! OAuth 2.0-routes voor ActivityPub C2S (`routes/oauth.js`):
//!
//! - `GET /.well-known/oauth-authorization-server` (RFC 8414)
//! - `POST /oauth/register` (RFC 7591, publieke clients)
//! - `GET /oauth/authorize` en `POST /oauth/authorize` (toestemmingsscherm)
//! - `POST /oauth/token` (autorisatiecode + PKCE S256 naar bearertoken)

use std::collections::HashSet;

use axum::extract::{Extension, OriginalUri, RawQuery, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::auth::safe_next;
use super::{guard, pages, read_body, respond};
use crate::ap::music::sql_json;
use crate::ap::{actor_id, is_truthy};
use crate::app::AppState;
use crate::http::body::qs;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::render::{PageRequest, render_page};
use crate::row::JsRow;
use crate::{js, oauth, page_data, sites};

fn query_str(q: &Map<String, Value>, key: &str) -> String {
    q.get(key).filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default()
}

fn body_opt_str(b: &Map<String, Value>, key: &str) -> Option<String> {
    b.get(key).filter(|v| !v.is_null()).map(js::to_js_string)
}

/// `canAuthorizeSite(user, site)` uit `routes/oauth.js`.
fn can_authorize_site(conn: &Connection, pap: bool, user: &Value, site: &JsRow) -> rusqlite::Result<bool> {
    let uid = user.get("id").and_then(Value::as_str).unwrap_or("");
    if uid.is_empty() {
        return Ok(false);
    }
    if pap {
        return Ok(site.str("owner_id").as_deref() == Some(uid));
    }
    if user.get("role").and_then(Value::as_str) == Some("god") || site.str("owner_id").as_deref() == Some(uid) {
        return Ok(true);
    }
    let sid = site.str("id").unwrap_or_default();
    let member = conn
        .query_row(
            "SELECT 1 FROM site_members WHERE site_id = ? AND user_id = ? AND role = 'admin' LIMIT 1",
            params![sid, uid],
            |_| Ok(()),
        )
        .optional()?;
    Ok(member.is_some())
}

fn manageable_sites(conn: &Connection, pap: bool, user: &Value) -> rusqlite::Result<Vec<JsRow>> {
    let mut stmt = conn.prepare("SELECT id, slug, title, owner_id FROM sites ORDER BY created_at")?;
    let all = stmt.query_map([], JsRow::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for s in all {
        if can_authorize_site(conn, pap, user, &s)? {
            out.push(s);
        }
    }
    Ok(out)
}

/// `redirectWith(redirectUri, params)` zonder WHATWG-URL-herserialisatie
/// (aangepaste schema's als `com.shaer.app:/cb` blijven intact).
pub fn redirect_with(redirect_uri: &str, params: &[(&str, Option<&str>)]) -> String {
    let q: Vec<String> = params
        .iter()
        .filter_map(|(k, v)| {
            let val = (*v).filter(|s| !s.is_empty())?;
            Some(format!("{}={}", js::encode_uri_component(k), js::encode_uri_component(val)))
        })
        .collect();
    if q.is_empty() {
        return redirect_uri.to_owned();
    }
    let sep = if redirect_uri.contains('?') { '&' } else { '?' };
    format!("{redirect_uri}{sep}{}", q.join("&"))
}

fn finish_redirect(headers: &HeaderMap, redirect_uri: &str, params: &[(&str, Option<&str>)]) -> Reply {
    let target = redirect_with(redirect_uri, params);
    let lower = redirect_uri.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Reply::redirect(StatusCode::FOUND, &target, headers);
    }
    let attr = target.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    let target_json = js::stringify(&json!(target));
    let html = format!(
        "<!doctype html>\n\
<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
<meta http-equiv=\"refresh\" content=\"0;url={attr}\">\n\
<title>Return to the app</title>\n\
<style>body{{font-family:system-ui,-apple-system,sans-serif;background:#111;color:#eee;margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;text-align:center}}\n\
.box{{padding:1.5rem}}p{{color:#aaa;line-height:1.5}}a.btn{{display:inline-block;margin-top:1.2rem;padding:.85rem 1.7rem;border-radius:12px;background:#5A32E6;color:#fff;text-decoration:none;font-weight:700}}</style>\n\
</head><body><div class=\"box\">\n\
<p>Almost done. If the app doesn't open by itself:</p>\n\
<a class=\"btn\" href=\"{attr}\">Open the app</a>\n\
</div>\n\
<script>location.replace({target_json});</script>\n\
</body></html>"
    );
    Reply::new().content_type("text/html; charset=utf-8").send(html)
}

fn auth_error(
    headers: &HeaderMap,
    redirect_uri: Option<&str>,
    state: Option<&str>,
    error: &str,
    desc: Option<&str>,
) -> Reply {
    if let Some(uri) = redirect_uri.filter(|s| !s.is_empty()) {
        return finish_redirect(headers, uri, &[("error", Some(error)), ("error_description", desc), ("state", state)]);
    }
    Reply::new().status(StatusCode::BAD_REQUEST).json(&json!({
        "error": error,
        "error_description": desc,
    }))
}

/// `scopeLines(parts)` uit `routes/oauth.js`.
pub fn scope_lines(parts: &[String]) -> Vec<&'static str> {
    let mut g: HashSet<&'static str> = HashSet::new();
    for p in parts {
        for grant in oauth::grants_of(Some(p)) {
            g.insert(grant);
        }
    }
    let mut rules = Vec::new();
    if g.contains("read") {
        rules.push("oauth.scope_read");
    }
    if g.contains("write") {
        rules.push("oauth.scope_write");
    } else if g.contains("write:door") {
        rules.push("oauth.scope_door");
    }
    rules
}

async fn pap_closing_or_ap_off(state: &AppState, page: &PageRequest) -> Option<Response> {
    let pap = state.cfg.pap;
    let uid = page.user.as_ref().and_then(|u| u.get("id")).and_then(Value::as_str).map(str::to_owned);
    let check = state
        .db
        .run(move |conn| {
            let ap = sites::ap_enabled(conn)?;
            let closing = if pap {
                sites::pap_account_closing(conn, true, uid.as_deref())?
            } else {
                false
            };
            Ok((ap, closing))
        })
        .await;
    match check {
        Ok((_, true)) => Some(Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &page.headers).finish(&page.method, &page.headers)),
        Ok((false, false)) => Some(pages::page_reply(state, page.clone()).await),
        Ok((true, false)) => None,
        Err(e) => Some(respond(state, Err(e), &page.method, &page.headers)),
    }
}

/// `GET /.well-known/oauth-authorization-server` (RFC 8414).
pub async fn metadata(State(state): State<AppState>, method: Method, headers: HeaderMap) -> Response {
    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let pap_enroll = state.cfg.pap_enrollment;
    let res = state
        .db
        .run(move |conn| {
            let enroll = sites::enrollment_enabled(conn, pap, pap_enroll)?;
            let mut obj = Map::new();
            obj.insert("issuer".into(), json!(base));
            obj.insert("authorization_endpoint".into(), json!(format!("{base}/oauth/authorize")));
            obj.insert("token_endpoint".into(), json!(format!("{base}/oauth/token")));
            obj.insert("registration_endpoint".into(), json!(format!("{base}/oauth/register")));
            obj.insert("response_types_supported".into(), json!(["code"]));
            obj.insert("grant_types_supported".into(), json!(["authorization_code"]));
            obj.insert("code_challenge_methods_supported".into(), json!(["S256"]));
            obj.insert("token_endpoint_auth_methods_supported".into(), json!(["none"]));
            obj.insert("scopes_supported".into(), json!(oauth::SCOPES_SUPPORTED));
            if enroll {
                obj.insert("account_enrollment_endpoint".into(), json!(format!("{base}/auth/enroll")));
            }
            if pap {
                obj.insert("account_deletion_endpoint".into(), json!(format!("{base}/account/delete")));
            }
            Ok(Reply::new().json(&Value::Object(obj)))
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /oauth/register` (RFC 7591).
pub async fn register(State(state): State<AppState>, req: Request) -> Response {
    let page = PageRequest::from_parts(req.method(), req.headers(), req.uri(), req.extensions());
    let (method, headers) = (page.method.clone(), page.headers.clone());
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = pap_closing_or_ap_off(&state, &page).await {
        return r;
    }
    let res = state
        .db
        .run(move |conn| {
            let reply = match oauth::register_client(conn, body.get("client_name"), body.get("redirect_uris"))? {
                Ok(doc) => Reply::new().status(StatusCode::CREATED).json(&doc),
                Err(err) => Reply::new().status(StatusCode::BAD_REQUEST).json(&err),
            };
            Ok(reply)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `GET /oauth/authorize`.
pub async fn authorize_get(
    State(state): State<AppState>,
    page: PageRequest,
    uri: Uri,
    orig: Option<Extension<OriginalUri>>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    if let Some(r) = pap_closing_or_ap_off(&state, &page).await {
        return r;
    }
    let original = orig.as_ref().map_or(&uri, |Extension(o)| &o.0);
    if !page.user.as_ref().is_some_and(is_truthy)
        && let Some(r) = guard::require_auth(None, original, &page.headers)
    {
        return r.finish(&page.method, &page.headers);
    }
    let q = qs(raw_query.as_deref().unwrap_or("").as_bytes());
    let client_id = query_str(&q, "client_id");
    let redirect_uri = query_str(&q, "redirect_uri");
    let response_type = query_str(&q, "response_type");
    let code_challenge = query_str(&q, "code_challenge");
    let code_challenge_method = query_str(&q, "code_challenge_method");
    let scope_opt = q.get("scope").filter(|v| !v.is_null()).map(js::to_js_string);
    let state_param = query_str(&q, "state");
    let expected_actor_val = q.get("expected_actor").cloned();

    let pap = state.cfg.pap;
    let pap_enroll = state.cfg.pap_enrollment;
    let base = Origin::of(&state.cfg, &page.headers).base_url;
    let return_to = if pap { safe_next(Some(&original.to_string()), true) } else { None };
    let user = page.user.clone().unwrap_or(Value::Null);
    let headers = page.headers.clone();
    let method = page.method.clone();
    let st = state.clone();
    let p_clone = page.clone();

    let hdrs = headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(client) = oauth::get_client(conn, &client_id)? else {
                return Ok(Reply::new().status(StatusCode::BAD_REQUEST).json(&json!({ "error": "invalid_client" })));
            };
            if !client.redirect_uris.iter().any(|u| u == &redirect_uri) {
                return Ok(Reply::new().status(StatusCode::BAD_REQUEST).json(&json!({
                    "error": "invalid_request",
                    "error_description": "redirect_uri not registered",
                })));
            }
            let st_opt = (!state_param.is_empty()).then_some(state_param.as_str());
            if response_type != "code" {
                return Ok(auth_error(&hdrs, Some(&redirect_uri), st_opt, "unsupported_response_type", None));
            }
            if code_challenge_method != "S256" || code_challenge.is_empty() {
                return Ok(auth_error(&hdrs, Some(&redirect_uri), st_opt, "invalid_request", Some("PKCE S256 required")));
            }
            let (norm_scope, parts) = match oauth::parse_scope(scope_opt.as_deref()) {
                Ok(v) => v,
                Err((err, desc)) => return Ok(auth_error(&hdrs, Some(&redirect_uri), st_opt, err, Some(&desc))),
            };

            let mut site_list = manageable_sites(conn, pap, &user)?;
            let uid = user.get("id").and_then(Value::as_str).unwrap_or("");
            let expected_actor = if pap { expected_actor_val.as_ref() } else { None };
            if let Some(exp_v) = expected_actor {
                let prefix = actor_id(&base, "");
                let slug = match exp_v.as_str() {
                    Some(s) if s.starts_with(&prefix) => js::decode_uri_component(&s[prefix.len()..]).unwrap_or_default(),
                    _ => String::new(),
                };
                let known = !slug.is_empty()
                    && conn
                        .query_row(
                            "SELECT 1 FROM sites WHERE slug = ? AND (COALESCE(is_public, 1) = 1 OR owner_id = ?)",
                            params![slug, uid],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                let matches_actor = known && exp_v.as_str() == Some(actor_id(&base, &slug).as_str());
                if !matches_actor || return_to.is_none() || sites::pap_site_muted(conn, true, &slug)? {
                    return Ok(auth_error(&hdrs, Some(&redirect_uri), st_opt, "invalid_request", Some("unknown account")));
                }
                site_list.retain(|s| s.str("slug").as_deref() == Some(slug.as_str()));
                if site_list.is_empty() {
                    let rt = return_to.as_deref().unwrap_or("");
                    return Ok(Reply::redirect(
                        StatusCode::FOUND,
                        &format!("/auth/login?switch=1&next={}", js::encode_uri_component(rt)),
                        &hdrs,
                    ));
                }
            }
            if pap {
                let pap_status: Option<String> = conn
                    .query_row("SELECT pap_status FROM users WHERE id = ?", [uid], |r| r.get(0))
                    .optional()?;
                if pap_status.as_deref() == Some("rejected") {
                    return Ok(auth_error(&hdrs, Some(&redirect_uri), st_opt, "access_denied", Some("account rejected")));
                }
            }
            if site_list.is_empty() {
                return Ok(auth_error(
                    &hdrs,
                    Some(&redirect_uri),
                    st_opt,
                    "access_denied",
                    Some("no manageable sites for this account"),
                ));
            }

            let sites_json: Vec<Value> = site_list
                .iter()
                .map(|s| {
                    json!({
                        "id": sql_json(s.value("id")),
                        "slug": sql_json(s.value("slug")),
                        "title": sql_json(s.value("title")),
                        "owner_id": sql_json(s.value("owner_id")),
                    })
                })
                .collect();
            let may_enroll = return_to.is_some()
                && expected_actor.is_none()
                && sites::enrollment_enabled(conn, pap, pap_enroll)?;
            let exp_json = expected_actor
                .and_then(Value::as_str)
                .map(|s| Value::String(s.to_owned()))
                .unwrap_or(Value::Null);
            let lines: Vec<Value> = scope_lines(&parts).into_iter().map(|s| json!(s)).collect();
            let data = page_data! {
                "pageTitleKey": "oauth.title",
                "bodyClass": "on-special",
                "client": json!({
                    "client_id": client.client_id,
                    "client_name": client.client_name,
                    "redirect_uris": client.redirect_uris,
                }),
                "sites": Value::Array(sites_json),
                "scopeLines": Value::Array(lines),
                "returnTo": return_to.clone().map(Value::String).unwrap_or(Value::Null),
                "mayEnroll": may_enroll,
                "params": json!({
                    "client_id": client_id,
                    "redirect_uri": redirect_uri,
                    "code_challenge": code_challenge,
                    "scope": norm_scope,
                    "state": state_param,
                    "expectedActor": exp_json,
                }),
            };
            render_page(conn, &st, &p_clone, StatusCode::OK, "pages/oauth-consent", data)
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /oauth/authorize`.
pub async fn authorize_post(State(state): State<AppState>, req: Request) -> Response {
    let page = PageRequest::from_parts(req.method(), req.headers(), req.uri(), req.extensions());
    let (method, headers) = (page.method.clone(), page.headers.clone());
    let original = req.extensions().get::<OriginalUri>().map_or_else(|| req.uri().clone(), |o| o.0.clone());
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = pap_closing_or_ap_off(&state, &page).await {
        return r;
    }
    if state.cfg.pap
        && let Some(r) = guard::check_origin(&state.cfg, &method, &headers)
    {
        return r.finish(&method, &headers);
    }
    if !page.user.as_ref().is_some_and(is_truthy)
        && let Some(r) = guard::require_auth(None, &original, &headers)
    {
        return r.finish(&method, &headers);
    }

    let client_id = body_opt_str(&body, "client_id").unwrap_or_default();
    let redirect_uri = body_opt_str(&body, "redirect_uri").unwrap_or_default();
    let code_challenge = body_opt_str(&body, "code_challenge").unwrap_or_default();
    let scope = body_opt_str(&body, "scope");
    let state_param = body_opt_str(&body, "state").unwrap_or_default();
    let site_slug = body_opt_str(&body, "site_slug").unwrap_or_default();
    let decision = body_opt_str(&body, "decision").unwrap_or_default();
    let expected_actor = body.get("expected_actor").cloned();

    let pap = state.cfg.pap;
    let base = Origin::of(&state.cfg, &headers).base_url;
    let user = page.user.clone().unwrap_or(Value::Null);
    let h_clone = headers.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(client) = oauth::get_client(conn, &client_id)? else {
                return Ok(Reply::new().status(StatusCode::BAD_REQUEST).json(&json!({
                    "error": "invalid_request",
                    "error_description": "client/redirect mismatch",
                })));
            };
            if !client.redirect_uris.iter().any(|u| u == &redirect_uri) {
                return Ok(Reply::new().status(StatusCode::BAD_REQUEST).json(&json!({
                    "error": "invalid_request",
                    "error_description": "client/redirect mismatch",
                })));
            }
            let st_opt = (!state_param.is_empty()).then_some(state_param.as_str());
            if decision != "allow" {
                return Ok(auth_error(&h_clone, Some(&redirect_uri), st_opt, "access_denied", None));
            }
            let site = conn
                .query_row("SELECT id, slug, owner_id FROM sites WHERE slug = ?", [&site_slug], JsRow::from_row)
                .optional()?;
            let uid = user.get("id").and_then(Value::as_str).unwrap_or("");
            let pap_rejected = if pap {
                conn.query_row("SELECT pap_status FROM users WHERE id = ?", [uid], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten()
                    .as_deref()
                    == Some("rejected")
            } else {
                false
            };
            let allowed = match site.as_ref() {
                Some(s) if can_authorize_site(conn, pap, &user, s)? => {
                    let sl = s.str("slug").unwrap_or_default();
                    let exp_ok = !pap
                        || expected_actor
                            .as_ref()
                            .is_none_or(|e| e.as_str() == Some(actor_id(&base, &sl).as_str()));
                    exp_ok && !pap_rejected
                }
                _ => false,
            };
            if !allowed {
                return Ok(auth_error(
                    &h_clone,
                    Some(&redirect_uri),
                    st_opt,
                    "access_denied",
                    Some("not allowed to post as this site"),
                ));
            }
            let site_sl = site.as_ref().and_then(|s| s.str("slug")).unwrap_or_default();
            match oauth::create_code(
                conn,
                &client_id,
                uid,
                &site_sl,
                &redirect_uri,
                &code_challenge,
                scope.as_deref(),
            )? {
                Ok(code) => Ok(finish_redirect(&h_clone, &redirect_uri, &[("code", Some(&code)), ("state", st_opt)])),
                Err((err, desc)) => Ok(auth_error(&h_clone, Some(&redirect_uri), st_opt, err, Some(&desc))),
            }
        })
        .await;
    respond(&state, res, &method, &headers)
}

/// `POST /oauth/token`.
pub async fn token(State(state): State<AppState>, req: Request) -> Response {
    let page = PageRequest::from_parts(req.method(), req.headers(), req.uri(), req.extensions());
    let (method, headers) = (page.method.clone(), page.headers.clone());
    let body = match read_body(&state, &method, &headers, req.into_body()).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    if let Some(r) = pap_closing_or_ap_off(&state, &page).await {
        return r;
    }
    let grant_type = body_opt_str(&body, "grant_type").unwrap_or_default();
    if grant_type != "authorization_code" {
        return respond(
            &state,
            Ok(Reply::new().cache_control("no-store").status(StatusCode::BAD_REQUEST).json(&json!({
                "error": "unsupported_grant_type",
            }))),
            &method,
            &headers,
        );
    }
    let code = body_opt_str(&body, "code").unwrap_or_default();
    let client_id = body_opt_str(&body, "client_id").unwrap_or_default();
    let redirect_uri = body_opt_str(&body, "redirect_uri").unwrap_or_default();
    let code_verifier = body_opt_str(&body, "code_verifier").unwrap_or_default();
    let pap = state.cfg.pap;
    let base = Origin::of(&state.cfg, &headers).base_url;

    let res = state
        .db
        .run(move |conn| {
            let mut out = match oauth::exchange_code(conn, &code, &client_id, &redirect_uri, &code_verifier)? {
                Ok(v) => v,
                Err(err) => return Ok(Reply::new().cache_control("no-store").status(StatusCode::BAD_REQUEST).json(&err)),
            };
            if pap {
                let tok = out.get("access_token").and_then(Value::as_str).unwrap_or("").to_owned();
                let auth = oauth::verify_bearer(conn, true, Some(&format!("Bearer {tok}")), &[])?;
                let Some(auth) = auth else {
                    oauth::revoke_token(conn, &tok);
                    return Ok(Reply::new()
                        .cache_control("no-store")
                        .status(StatusCode::BAD_REQUEST)
                        .json(&json!({ "error": "invalid_grant" })));
                };
                let slug = auth.site.str("slug").unwrap_or_default();
                out["actor"] = json!(actor_id(&base, &slug));
                out["account_status"] = sql_json(auth.user.value("pap_status"));
            }
            Ok(Reply::new().cache_control("no-store").json(&out))
        })
        .await;
    respond(&state, res, &method, &headers)
}
