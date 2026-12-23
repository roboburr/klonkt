//! Betaalde posts patron-link en passkey-flow (`src/routes/paid.js`): `/paid/*`.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::admin_common::json_reply;
use super::{query_param, read_body, respond};
use crate::ap::transport::safe_fetch;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::paid::{self, OwnerConfig, OwnerConfigPatch, PaidKey};
use crate::passkey;
use crate::render::{PageRequest, premium_unlocked, primary_site, render_page};
use crate::{js, page_data, random};

use crate::paid::TOKEN_URL;

/// Patreon via `safe_fetch`, in de vorm die `paid::exchange_owner_code` vraagt.
fn patreon(cfg: &crate::config::Config) -> impl Fn(&'static str, String, Vec<(String, String)>, Option<Vec<u8>>) -> std::pin::Pin<Box<dyn Future<Output = paid::Fetched> + Send>> {
    let cfg = cfg.clone();
    move |method, url, headers, body| {
        let cfg = cfg.clone();
        Box::pin(async move {
            let method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
            safe_fetch(&cfg, method, &url, headers, body).await.map(|r| (r.status, r.body))
        })
    }
}

fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, headers).base_url)
}

fn now_ms() -> f64 {
    jiff::Timestamp::now().as_millisecond() as f64
}

fn sign_with_cfg(cfg: &crate::config::Config, payload: &Map<String, Value>, ttl_seconds: f64) -> Option<String> {
    let key: PaidKey = paid::key_for(cfg.paid_secret.as_deref(), &cfg.database_path).ok()?;
    let exp = (now_ms() / 1000.0).floor() + ttl_seconds;
    Some(paid::sign_blob_with(&key, payload, exp, &random::hex::<8>()))
}

fn verify_with_cfg(cfg: &crate::config::Config, token: &str) -> Option<Value> {
    let key = paid::key_for(cfg.paid_secret.as_deref(), &cfg.database_path).ok()?;
    paid::verify_blob_with(&key, token, now_ms())
}

struct Ready {
    site_id: String,
    site_slug: String,
    cfg: OwnerConfig,
}

fn check_ready(conn: &Connection, cfg: &crate::config::Config) -> rusqlite::Result<Option<Ready>> {
    let Some(site_obj) = primary_site(conn)? else { return Ok(None) };
    let site = Value::Object(site_obj);
    if !premium_unlocked(conn, cfg)? || !paid::crypto_box_ready(cfg) {
        return Ok(None);
    }
    let site_id = site.get("id").map(js::to_js_string).unwrap_or_default();
    let site_slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let Some(owner_cfg) = paid::get_owner_config(conn, cfg, &site_id)? else {
        return Ok(None);
    };
    if owner_cfg.client_id.as_deref().is_none_or(str::is_empty) || owner_cfg.campaign_id.as_deref().is_none_or(str::is_empty) {
        return Ok(None);
    }
    Ok(Some(Ready { site_id, site_slug, cfg: owner_cfg }))
}

fn pick_campaign_membership(identity: &Value, campaign_id: &str) -> Option<(Option<String>, i64)> {
    if campaign_id.is_empty() {
        return None;
    }
    let inc = identity.get("included")?.as_array()?;
    for it in inc {
        if it.get("type").and_then(Value::as_str) != Some("member") {
            continue;
        }
        let cid = it
            .pointer("/relationships/campaign/data/id")
            .map(js::to_js_string)
            .unwrap_or_default();
        if cid != campaign_id {
            continue;
        }
        let status = it.pointer("/attributes/patron_status").and_then(Value::as_str).map(str::to_owned);
        let entitled = it
            .pointer("/attributes/currently_entitled_amount_cents")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let cents = if status.as_deref() == Some("active_patron") { entitled.max(0) } else { 0 };
        return Some((status, cents));
    }
    None
}

async fn refresh_creator_token(state: &AppState, site_id: &str, c: &OwnerConfig) -> Option<String> {
    let now = jiff::Timestamp::now().as_second();
    let needs = c.refresh_token.is_some() && (c.access_token.is_none() || c.token_exp <= now + 3600);
    if !needs {
        return c.access_token.clone();
    }
    let (Some(cid), Some(csec), Some(rt)) = (&c.client_id, &c.client_secret, &c.refresh_token) else {
        return c.access_token.clone();
    };
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "refresh_token")
        .append_pair("refresh_token", rt)
        .append_pair("client_id", cid)
        .append_pair("client_secret", csec)
        .finish();
    let res = safe_fetch(
        &state.cfg,
        Method::POST,
        TOKEN_URL,
        vec![("content-type".into(), "application/x-www-form-urlencoded".into())],
        Some(form.into_bytes()),
    )
    .await
    .ok()?;
    if res.status < 200 || res.status >= 300 {
        return c.access_token.clone();
    }
    let j: Value = serde_json::from_slice(&res.body).ok()?;
    let new_at = j.get("access_token").and_then(Value::as_str)?.to_owned();
    let new_rt = j.get("refresh_token").and_then(Value::as_str).map(str::to_owned).or_else(|| c.refresh_token.clone());
    let exp_in = j.get("expires_in").and_then(Value::as_i64).unwrap_or(0);
    let sid_c = site_id.to_owned();
    let at_c = new_at.clone();
    let cfg_c = state.cfg.clone();
    let _ = state
        .db
        .run(move |conn| {
            let _ = paid::save_owner_config(
                conn,
                &cfg_c,
                &sid_c,
                OwnerConfigPatch {
                    client_id: None,
                    client_secret: None,
                    campaign_id: None,
                    access_token: Some(at_c),
                    refresh_token: new_rt,
                    token_exp: Some(jiff::Timestamp::now().as_second() + exp_in),
                    default_min_cents: None,
                    patreon_url: None,
                },
            );
            Ok(())
        })
        .await;
    Some(new_at)
}

async fn fetch_owner_campaign_id(state: &AppState, site_id: &str, c: &OwnerConfig) -> Option<String> {
    let token = refresh_creator_token(state, site_id, c).await?;
    paid::fetch_campaign(&token, &patreon(&state.cfg)).await.map(|(id, _)| id)
}

struct PatronVerify {
    member: bool,
    status: Option<String>,
    cents: Option<i64>,
    failed: bool,
}

async fn verify_patron(state: &AppState, site_id: &str, c: &OwnerConfig, code: &str, redirect_uri: &str) -> PatronVerify {
    let fail = PatronVerify { member: false, status: None, cents: None, failed: true };
    let (Some(cid), Some(csec)) = (&c.client_id, &c.client_secret) else {
        return fail;
    };
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("client_id", cid)
        .append_pair("client_secret", csec)
        .append_pair("redirect_uri", redirect_uri)
        .finish();
    let Ok(token_res) = safe_fetch(
        &state.cfg,
        Method::POST,
        TOKEN_URL,
        vec![("content-type".into(), "application/x-www-form-urlencoded".into())],
        Some(form.into_bytes()),
    )
    .await
    else {
        return fail;
    };
    if token_res.status < 200 || token_res.status >= 300 {
        return fail;
    }
    let Ok(tok) = serde_json::from_slice::<Value>(&token_res.body) else {
        return fail;
    };
    let Some(access_token) = tok.get("access_token").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return fail;
    };
    let id_url = "https://www.patreon.com/api/oauth2/v2/identity?include=memberships.campaign&fields%5Bmember%5D=patron_status,currently_entitled_amount_cents";
    let Ok(id_res) = safe_fetch(
        &state.cfg,
        Method::GET,
        id_url,
        vec![("authorization".into(), format!("Bearer {access_token}"))],
        None,
    )
    .await
    else {
        return fail;
    };
    if id_res.status < 200 || id_res.status >= 300 {
        return fail;
    }
    let Ok(identity) = serde_json::from_slice::<Value>(&id_res.body) else {
        return fail;
    };

    let owner_campaign = fetch_owner_campaign_id(state, site_id, c).await;
    let campaign_id = owner_campaign.clone().or_else(|| c.campaign_id.clone()).unwrap_or_default();
    if let Some(oc) = owner_campaign
        && Some(oc.as_str()) != c.campaign_id.as_deref()
    {
        let sid_c = site_id.to_owned();
        let cfg_c = state.cfg.clone();
        let _ = state
            .db
            .run(move |conn| {
                let _ = paid::save_owner_config(
                    conn,
                    &cfg_c,
                    &sid_c,
                    OwnerConfigPatch {
                        client_id: None,
                        client_secret: None,
                        campaign_id: Some(oc),
                        access_token: None,
                        refresh_token: None,
                        token_exp: None,
                        default_min_cents: None,
                        patreon_url: None,
                    },
                );
                Ok(())
            })
            .await;
    }

    match pick_campaign_membership(&identity, &campaign_id) {
        Some((status, cents)) => PatronVerify { member: true, status, cents: Some(cents), failed: false },
        None => PatronVerify { member: false, status: None, cents: None, failed: false },
    }
}

/// `GET /paid/link?post=<slug>`.
pub async fn link(State(state): State<AppState>, req: Request) -> Response {
    let method = req.method().clone();
    let hdrs = req.headers().clone();
    let slug = query_param(req.uri().query(), "post").map(|s| s.trim().to_owned()).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let st = state.clone();
    let h_c = hdrs.clone();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<Reply> {
            let Some(r) = check_ready(conn, &st.cfg)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            };
            let post = if !slug.is_empty() {
                conn.query_row(
                    "SELECT slug, paid, paid_min_cents FROM posts WHERE site_id = ? AND slug = ?",
                    params![r.site_id, slug],
                    |row| {
                        Ok(json!({
                            "slug": row.get::<_, String>(0)?,
                            "paid": row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                            "paid_min_cents": row.get::<_, Option<i64>>(2)?,
                        }))
                    },
                )
                .optional()?
            } else {
                None
            };
            let Some(post) = post.filter(|p| p.get("paid").and_then(Value::as_i64).unwrap_or(0) != 0) else {
                return Ok(Reply::redirect(StatusCode::FOUND, &format!("/{slug}"), &h_c));
            };
            let cents_val = paid::required_cents(conn, &Value::String(r.site_id.clone()), &post)?;
            let cents = cents_val.as_i64().or_else(|| cents_val.as_f64().map(|f| f as i64)).unwrap_or(0);
            let pslug = post.get("slug").map(js::to_js_string).unwrap_or_default();
            let mut payload = Map::new();
            payload.insert("purpose".into(), json!("patron"));
            payload.insert("siteId".into(), json!(r.site_id));
            payload.insert("cents".into(), json!(cents));
            payload.insert("post".into(), json!(pslug));
            let Some(signed) = sign_with_cfg(&st.cfg, &payload, 900.0) else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
            };
            let client_id = r.cfg.client_id.unwrap_or_default();
            let url = paid::authorize_url(&client_id, &format!("{base}/paid/callback"), "identity identity.memberships", &signed);
            Ok(Reply::redirect(StatusCode::FOUND, &url, &h_c))
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `GET /paid/callback`.
pub async fn callback(State(state): State<AppState>, req: Request) -> Response {
    let page = PageRequest::from_parts(req.method(), req.headers(), req.uri(), req.extensions());
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let q = req.uri().query();
    let state_tok = query_param(q, "state").unwrap_or_default();
    let code = query_param(q, "code").unwrap_or_default();
    let has_error = query_param(q, "error").is_some_and(|s| !s.is_empty());
    let base = base_url(&state, &hdrs);

    // De eigenaar terug van het koppelen van zijn campagne (shaer-bfa8).
    let payload = verify_with_cfg(&state.cfg, &state_tok);
    if let Some(pl) = payload.as_ref().filter(|pl| pl.get("purpose").and_then(Value::as_str) == Some("owner")) {
        let error = has_error;
        return owner_callback(&state, &page, pl, &code, error, &base).await;
    }

    let st = state.clone();
    let p = page.clone();
    let ready_info = match state
        .db
        .run(move |conn| -> rusqlite::Result<Option<(Ready, Option<String>)>> {
            let Some(r) = check_ready(conn, &st.cfg)? else {
                return Ok(None);
            };
            let purl = paid::patreon_url(conn, &Value::String(r.site_id.clone()))?.as_str().map(str::to_owned);
            Ok(Some((r, purl)))
        })
        .await
    {
        Ok(Some(x)) => x,
        Ok(None) => return Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let (r, patron_url) = ready_info;

    let Some(payload) = payload.filter(|pl| {
        pl.get("purpose").and_then(Value::as_str) == Some("patron")
            && pl.get("siteId").and_then(Value::as_str) == Some(r.site_id.as_str())
    }) else {
        let st_c = state.clone();
        let res = state
            .db
            .run(move |conn| {
                let data = page_data! { "pageTitleKey": "pres.t", "bodyClass": "on-post", "ok": false, "reason": "expired" };
                render_page(conn, &st_c, &p, StatusCode::OK, "pages/paid-result", data)
            })
            .await;
        return respond(&state, res, &method, &hdrs);
    };

    let post_slug = payload.get("post").map(js::to_js_string).unwrap_or_default();
    let needed_cents = payload.get("cents").and_then(Value::as_i64).unwrap_or(0);

    if has_error || code.is_empty() {
        let st_c = state.clone();
        let res = state
            .db
            .run(move |conn| {
                let data = page_data! {
                    "pageTitleKey": "pres.t", "bodyClass": "on-post", "ok": false,
                    "reason": "declined", "postSlug": post_slug, "patronUrl": patron_url,
                };
                render_page(conn, &st_c, &p, StatusCode::OK, "pages/paid-result", data)
            })
            .await;
        return respond(&state, res, &method, &hdrs);
    }

    let v = verify_patron(&state, &r.site_id, &r.cfg, &code, &format!("{base}/paid/callback")).await;
    if v.failed {
        let st_c = state.clone();
        let res = state
            .db
            .run(move |conn| {
                let data = page_data! {
                    "pageTitleKey": "pres.t", "bodyClass": "on-post", "ok": false,
                    "reason": "failed", "postSlug": post_slug, "patronUrl": patron_url,
                };
                render_page(conn, &st_c, &p, StatusCode::OK, "pages/paid-result", data)
            })
            .await;
        return respond(&state, res, &method, &hdrs);
    }

    let cents_opt = v.cents.filter(|_| v.member);
    let Some(cents) = cents_opt.filter(|&c| c >= needed_cents) else {
        let reason = if v.status.as_deref() == Some("active_patron") { "tier" } else { "notpatron" };
        let have_cents = cents_opt.unwrap_or(0);
        let st_c = state.clone();
        let res = state
            .db
            .run(move |conn| {
                let data = page_data! {
                    "pageTitleKey": "pres.t", "bodyClass": "on-post", "ok": false,
                    "reason": reason, "neededCents": needed_cents, "haveCents": have_cents,
                    "postSlug": post_slug, "patronUrl": patron_url,
                };
                render_page(conn, &st_c, &p, StatusCode::OK, "pages/paid-result", data)
            })
            .await;
        return respond(&state, res, &method, &hdrs);
    };

    let options = passkey::registration_options(&base, &r.site_slug);
    let challenge = options.get("challenge").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut reg_payload = Map::new();
    reg_payload.insert("purpose".into(), json!("reg"));
    reg_payload.insert("siteId".into(), json!(r.site_id));
    reg_payload.insert("cents".into(), json!(cents));
    reg_payload.insert("challenge".into(), json!(challenge));
    let reg_blob = sign_with_cfg(&state.cfg, &reg_payload, 900.0).unwrap_or_default();
    let options_json = serde_json::to_string(&options).unwrap_or_else(|_| "{}".into());

    let st_c = state.clone();
    let res = state
        .db
        .run(move |conn| {
            let data = page_data! {
                "pageJs": "paid-passkey", "pageTitleKey": "ppk.t", "bodyClass": "on-post",
                "optionsJson": options_json, "regBlob": reg_blob, "postSlug": post_slug,
            };
            render_page(conn, &st_c, &p, StatusCode::OK, "pages/paid-passkey", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `ownerCallback`: de eigenaar terug van Patreon. Dezelfde redirect-URI als
/// de patrons, dus de eigenaar zet maar een regel bij Patreon. De getekende
/// state zegt welke god begon, en de sessie moet nog die god zijn: een
/// uitgelekte state koppelt geen campagne van een ander.
async fn owner_callback(state: &AppState, page: &PageRequest, payload: &Value, code: &str, has_error: bool, base: &str) -> Response {
    let (method, hdrs) = (&page.method, &page.headers);
    let user = page.user.clone();
    let st = state.clone();
    let payload_c = payload.clone();
    let site = match state
        .db
        .run(move |conn| -> rusqlite::Result<Result<String, StatusCode>> {
            let Some(site) = primary_site(conn)? else { return Ok(Err(StatusCode::FORBIDDEN)) };
            let site_id = site.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
            let u = user.as_ref().filter(|u| u.is_object());
            let same = payload_c.get("siteId").and_then(Value::as_str) == Some(site_id.as_str())
                && u.is_some_and(|u| {
                    u.get("role").and_then(Value::as_str) == Some("god")
                        && payload_c.get("user").and_then(Value::as_str) == Some(js::to_js_string(u.get("id").unwrap_or(&Value::Null)).as_str())
                });
            if !same {
                return Ok(Err(StatusCode::FORBIDDEN));
            }
            if !premium_unlocked(conn, &st.cfg)? || !paid::crypto_box_ready(&st.cfg) {
                return Ok(Err(StatusCode::NOT_FOUND));
            }
            Ok(Ok(site_id))
        })
        .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(StatusCode::FORBIDDEN)) => {
            return Reply::new().status(StatusCode::FORBIDDEN).send("God role required").finish(method, hdrs);
        }
        Ok(Err(status)) => return Reply::new().status(status).end().finish(method, hdrs),
        Err(e) => return respond(state, Err(e), method, hdrs),
    };
    let back = |q: &str| Reply::redirect(StatusCode::FOUND, &format!("/admin/paid?{q}"), hdrs).finish(method, hdrs);
    if has_error || code.is_empty() {
        return back("fail=declined");
    }
    match connect_owner(state, &site, code, &format!("{base}/paid/callback")).await {
        Ok(()) => back("connected=1"),
        Err(fail) => back(&format!("fail={}", js::encode_uri_component(fail))),
    }
}

/// `connectOwner`: de code inwisselen, en pas als alles lukte bewaren. Een
/// mislukte poging laat een bestaande koppeling staan.
async fn connect_owner(state: &AppState, site_id: &str, code: &str, redirect_uri: &str) -> Result<(), &'static str> {
    let (cfg, sid) = (state.cfg.clone(), site_id.to_owned());
    let c = state.db.run(move |conn| paid::get_owner_config(conn, &cfg, &sid)).await.map_err(|_| "token")?;
    let Some(c) = c.filter(|c| c.client_id.is_some() && c.client_secret.is_some()) else {
        return Err("unconfigured");
    };
    let got = paid::exchange_owner_code(&c, code, redirect_uri, &patreon(&state.cfg)).await?;
    let (cfg, sid) = (state.cfg.clone(), site_id.to_owned());
    match state.db.run(move |conn| Ok(paid::store_owner_connect(conn, &cfg, &sid, got))).await {
        Ok(Ok(())) => Ok(()),
        _ => Err("token"),
    }
}

/// `POST /paid/register`.
pub async fn register(State(state): State<AppState>, req: Request) -> Response {
    let (parts, raw_body) = req.into_parts();
    let method = parts.method;
    let hdrs = parts.headers;
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let base = base_url(&state, &hdrs);
    let st = state.clone();
    let ready = match state.db.run(move |conn| check_ready(conn, &st.cfg)).await {
        Ok(Some(r)) => r,
        Ok(None) => return json_reply(StatusCode::NOT_FOUND, json!({ "error": "unavailable" }), &method, &hdrs),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let blob = body.get("blob").map(js::to_js_string).unwrap_or_default();
    let Some(payload) = verify_with_cfg(&state.cfg, &blob).filter(|pl| {
        pl.get("purpose").and_then(Value::as_str) == Some("reg")
            && pl.get("siteId").and_then(Value::as_str) == Some(ready.site_id.as_str())
    }) else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "bad_challenge" }), &method, &hdrs);
    };
    let challenge = payload.get("challenge").and_then(Value::as_str).unwrap_or("");
    let response_obj = body.get("response").cloned().unwrap_or(Value::Null);
    let Some(cred) = passkey::verify_registration(&base, &response_obj, challenge) else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "verify_failed" }), &method, &hdrs);
    };
    let cents = payload.get("cents").and_then(Value::as_i64).unwrap_or(0);
    let sid = ready.site_id;
    let res = state
        .db
        .run(move |conn| {
            passkey::store_entitlement(conn, &sid, &cred, cents)?;
            Ok(())
        })
        .await;
    match res {
        Ok(()) => json_reply(StatusCode::OK, json!({ "ok": true }), &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `GET /paid/challenge?post=<slug>`.
pub async fn challenge(State(state): State<AppState>, req: Request) -> Response {
    let method = req.method().clone();
    let hdrs = req.headers().clone();
    let slug = query_param(req.uri().query(), "post").map(|s| s.trim().to_owned()).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let st = state.clone();

    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(r) = check_ready(conn, &st.cfg)? else {
                return Ok((StatusCode::NOT_FOUND, json!({})));
            };
            let post = if !slug.is_empty() {
                conn.query_row(
                    "SELECT slug, paid, paid_min_cents FROM posts WHERE site_id = ? AND slug = ?",
                    params![r.site_id, slug],
                    |row| {
                        Ok(json!({
                            "slug": row.get::<_, String>(0)?,
                            "paid": row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                            "paid_min_cents": row.get::<_, Option<i64>>(2)?,
                        }))
                    },
                )
                .optional()?
            } else {
                None
            };
            let Some(post) = post.filter(|p| p.get("paid").and_then(Value::as_i64).unwrap_or(0) != 0) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "not_paid" })));
            };
            let cents_val = paid::required_cents(conn, &Value::String(r.site_id.clone()), &post)?;
            let cents = cents_val.as_i64().or_else(|| cents_val.as_f64().map(|f| f as i64)).unwrap_or(0);
            let options = passkey::authentication_options(&base);
            let ch = options.get("challenge").and_then(Value::as_str).unwrap_or("").to_owned();
            let mut payload = Map::new();
            payload.insert("purpose".into(), json!("auth"));
            payload.insert("siteId".into(), json!(r.site_id));
            payload.insert("cents".into(), json!(cents));
            payload.insert("post".into(), json!(post.get("slug").map(js::to_js_string).unwrap_or_default()));
            payload.insert("challenge".into(), json!(ch));
            let Some(blob) = sign_with_cfg(&st.cfg, &payload, 300.0) else {
                return Ok((StatusCode::NOT_FOUND, json!({})));
            };
            Ok((StatusCode::OK, json!({ "options": options, "blob": blob })))
        })
        .await;
    match res {
        Ok((s, v)) if s == StatusCode::NOT_FOUND && v.as_object().is_some_and(Map::is_empty) => {
            Reply::new().status(StatusCode::NOT_FOUND).end().finish(&method, &hdrs)
        }
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /paid/unlock`.
pub async fn unlock(State(state): State<AppState>, req: Request) -> Response {
    let (parts, raw_body) = req.into_parts();
    let method = parts.method;
    let hdrs = parts.headers;
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let base = base_url(&state, &hdrs);
    let st = state.clone();
    let ready = match state.db.run(move |conn| check_ready(conn, &st.cfg)).await {
        Ok(Some(r)) => r,
        Ok(None) => return json_reply(StatusCode::NOT_FOUND, json!({ "error": "unavailable" }), &method, &hdrs),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let blob = body.get("blob").map(js::to_js_string).unwrap_or_default();
    let Some(payload) = verify_with_cfg(&state.cfg, &blob).filter(|pl| {
        pl.get("purpose").and_then(Value::as_str) == Some("auth")
            && pl.get("siteId").and_then(Value::as_str) == Some(ready.site_id.as_str())
    }) else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "bad_challenge" }), &method, &hdrs);
    };
    let response_obj = body.get("response").cloned().unwrap_or(Value::Null);
    let cred_id = response_obj.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    if cred_id.is_empty() {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "no_entitlement" }), &method, &hdrs);
    }
    let needed_cents = payload.get("cents").and_then(Value::as_i64).unwrap_or(0);
    let post_slug = payload.get("post").map(js::to_js_string).unwrap_or_default();
    let challenge = payload.get("challenge").and_then(Value::as_str).unwrap_or("").to_owned();

    let sid = ready.site_id.clone();
    let cid = cred_id.clone();
    let st_c = state.clone();
    let res = state
        .db
        .run(move |conn| -> rusqlite::Result<(StatusCode, Value)> {
            let Some(ent) = passkey::get_entitlement(conn, &cid, &sid)? else {
                return Ok((StatusCode::FORBIDDEN, json!({ "error": "no_entitlement" })));
            };
            if ent.min_cents < needed_cents {
                return Ok((StatusCode::FORBIDDEN, json!({ "error": "tier" })));
            }
            let Some(new_counter) = passkey::verify_assertion(&base, &response_obj, &challenge, &ent) else {
                return Ok((StatusCode::BAD_REQUEST, json!({ "error": "verify_failed" })));
            };
            passkey::bump_counter(conn, &cid, new_counter)?;
            let post_paid: Option<i64> = conn
                .query_row(
                    "SELECT COALESCE(paid, 0) FROM posts WHERE site_id = ? AND slug = ? AND status = 'published'",
                    params![sid, post_slug],
                    |r| r.get(0),
                )
                .optional()?;
            if post_paid != Some(1) {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "gone" })));
            }
            let mut u_payload = Map::new();
            u_payload.insert("purpose".into(), json!("unlocked"));
            u_payload.insert("siteId".into(), json!(sid));
            u_payload.insert("post".into(), json!(post_slug));
            let Some(token) = sign_with_cfg(&st_c.cfg, &u_payload, 120.0) else {
                return Ok((StatusCode::NOT_FOUND, json!({ "error": "unavailable" })));
            };
            let redirect = format!("/{}?u={}", js::encode_uri_component(&post_slug), js::encode_uri_component(&token));
            Ok((StatusCode::OK, json!({ "ok": true, "redirect": redirect })))
        })
        .await;
    match res {
        Ok((s, v)) => json_reply(s, v, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}
