//! De actor en zijn openbare collecties, uit routes/activitypub.js:
//!
//! - de poort op alles onder `/ap/users/:slug` (bearer-token, scope, PAP);
//! - `GET /ap/users/:slug`: de actor, of voor een browser een doorverwijzing
//!   naar het profiel (content negotiation);
//! - `GET /ap/users/:slug/followers` en `/following`: voor iedereen alleen een
//!   aantal, voor de eigenaar de lijst.
//!
//! Wat Node na een verrijkte lijst nog deed, oude namen en avatars op de
//! achtergrond verversen (`refreshStaleDisplaysSoon`), haalt actors op bij
//! andere servers. Dat komt met het federatiewerk (stap 5); het antwoord zelf
//! is hetzelfde.

use std::sync::LazyLock;

use axum::extract::{Extension, RawQuery, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, VARY};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use regex::Regex;
use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::Value;

use super::respond;
use crate::ap::actor::{ActorEnv, build_actor, build_actor_ref, build_departed_actor};
use crate::ap::{self, Paging, paged_collection};
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::themes::Themes;
use crate::{js, oauth, sites};

/// De slug uit `/ap/users/:slug`, gedecodeerd door [`users_gate`].
#[derive(Clone, Debug)]
pub struct UserSlug(pub String);

/// Wat Express' `router.use('/ap/users/:slug')` matcht, zonder op hoofdletters
/// te letten: de ruwe slug en het pad erna (`req.path` in de poort).
fn split_users_path(path: &str) -> Option<(&str, &str)> {
    const PREFIX: &str = "/ap/users/";
    if !path.get(..PREFIX.len())?.eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let rest = &path[PREFIX.len()..];
    let end = rest.find('/').unwrap_or(rest.len());
    (end > 0).then(|| (&rest[..end], &rest[end..]))
}

fn header_str<'a>(headers: &'a HeaderMap, name: HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// De poort van routes/activitypub.js op alles onder `/ap/users/:slug`, voor
/// elke methode, ook op paden die (nog) geen route hebben:
///
/// - een token van een geschorst PAP-account: 403 `account_suspended`;
/// - een geschorste PAP-site: 404;
/// - een Bearer-header met een token dat we niet kennen: 401 `invalid_token`;
/// - een token dat we kennen maar waarvan de scope het verzoek niet dekt:
///   FEP-c180, zodat een app hoort waarom (shaer-4jb1).
///
/// Een slug die niet te decoderen is, gaf in Express een 400 uit de router.
pub async fn users_gate(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let Some((raw, rest)) = split_users_path(&path) else { return next.run(req).await };
    let (method, headers) = (req.method().clone(), req.headers().clone());
    let Some(slug) = js::decode_uri_component(raw) else {
        return super::bad_param(&state.cfg, raw).finish(&method, &headers);
    };
    let rest = if rest.is_empty() { "/".to_owned() } else { rest.to_owned() };
    let authorization = header_str(&headers, AUTHORIZATION).map(str::to_owned);
    let base = Origin::of(&state.cfg, &headers).base_url;
    let pap = state.cfg.pap;
    let (gate_slug, gate_method) = (slug.clone(), method.clone());
    let verdict = state
        .db
        .run(move |conn| gate(conn, pap, &base, &gate_slug, authorization.as_deref(), &gate_method, &rest))
        .await;
    match verdict {
        Ok(None) => {
            req.extensions_mut().insert(UserSlug(slug));
            next.run(req).await
        }
        other => respond(&state, other.map(|r| r.expect("een weigering")), &method, &headers),
    }
}

fn gate(
    conn: &Connection,
    pap: bool,
    base: &str,
    slug: &str,
    authorization: Option<&str>,
    method: &Method,
    rest: &str,
) -> rusqlite::Result<Option<Reply>> {
    static OUTBOX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^/outbox/?$").unwrap());
    let has_auth = authorization.is_some_and(|a| !a.is_empty());
    let token = oauth::inspect_bearer(conn, pap, authorization)?;
    if token.as_ref().is_some_and(|t| t.pap_suspended) {
        return Ok(Some(oauth::json_error(StatusCode::FORBIDDEN, "account_suspended", true)));
    }
    if token.is_none() && oauth::looks_like_bearer(authorization.unwrap_or("")) {
        return Ok(Some(oauth::invalid_bearer()));
    }
    let reading = *method == Method::GET || *method == Method::HEAD;
    if sites::pap_departed(conn, pap, slug)? {
        if reading && rest == "/" {
            if let Some(last) = build_departed_actor(conn, base, slug)? {
                return Ok(Some(ap::send_ap(&last, Some("no-store"), pap, has_auth)));
            }
        }
        return Ok(Some(Reply::new().set(CACHE_CONTROL, "no-store").send_status(sites::pap_departed_status(conn, slug)?)));
    }
    let address = reading && rest == "/" && !sites::pap_site_muted(conn, pap, slug)?;
    if !address && sites::pap_site_suspended(conn, pap, slug)? {
        return Ok(Some(Reply::new().set(CACHE_CONTROL, "no-store").send_status(StatusCode::NOT_FOUND)));
    }
    let Some(token) = token else { return Ok(None) };
    let need = oauth::need_for(method, rest);
    let pending_outbox = *method == Method::POST && OUTBOX.is_match(rest);
    let status = token.pap_status.as_deref();
    let wants_write = need.is_some_and(|n| n.starts_with("write"));
    if pap && (status == Some("rejected") || (!pending_outbox && wants_write && status != Some("approved"))) {
        let error = if status == Some("rejected") { "account_rejected" } else { "account_pending" };
        return Ok(Some(oauth::json_error(StatusCode::FORBIDDEN, error, false)));
    }
    match need {
        Some(n) if !oauth::scope_allows(token.scope.as_deref(), &[n]) => {
            Ok(Some(oauth::client_not_authorized(token.client_id.as_deref(), Some(n))))
        }
        _ => Ok(None),
    }
}

/// `GET /ap/users/:slug`.
pub async fn actor(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    let (cfg, themes, h) = (state.cfg.clone(), state.themes.clone(), headers.clone());
    let result = state.db.run(move |conn| actor_reply(conn, &cfg, &themes, &origin.base_url, &slug, &h)).await;
    respond(&state, result, &method, &headers)
}

fn actor_reply(
    conn: &Connection,
    cfg: &Config,
    themes: &Themes,
    base: &str,
    slug: &str,
    headers: &HeaderMap,
) -> rusqlite::Result<Reply> {
    let Some(mut site) = sites::address_of_row(conn, cfg.pap, slug)? else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
    };
    let primary = sites::primary_slug(conn)?;
    if !cfg.pap && !ap::ap_wants(headers) {
        // Een browser op de actor-URL: naar het profiel voor mensen.
        let site_slug = site.str("slug").unwrap_or_default();
        let human = if primary.as_deref() == Some(site_slug.as_str()) {
            "/".to_owned()
        } else {
            format!("/user/{}", js::encode_uri_component(&site_slug))
        };
        return Ok(Reply::redirect(StatusCode::FOUND, &format!("{base}{human}"), headers));
    }
    site.set("primary_slug", primary.map(Sql::Text).unwrap_or(Sql::Null));
    let env = ActorEnv { base, pap: cfg.pap, themes };
    let has_auth = header_str(headers, AUTHORIZATION).is_some_and(|a| !a.is_empty());
    Ok(ap::send_ap(&build_actor(conn, &env, &site)?, None, cfg.pap, has_auth))
}

/// Welke van de twee collecties.
#[derive(Clone, Copy)]
enum Social {
    Followers,
    Following,
}

/// `prefersEnriched(prefer)`: vraagt de client om namen en avatars (FEP-9876)?
pub fn prefers_enriched(prefer: Option<&str>) -> bool {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(^|[,;\s])return=representation($|[,;\s])").unwrap());
    RE.is_match(prefer.unwrap_or(""))
}

/// `GET /ap/users/:slug/followers`.
pub async fn followers(
    state: State<AppState>,
    slug: Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    query: RawQuery,
) -> Response {
    social(state, slug, method, headers, query, Social::Followers).await
}

/// `GET /ap/users/:slug/following`.
pub async fn following(
    state: State<AppState>,
    slug: Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    query: RawQuery,
) -> Response {
    social(state, slug, method, headers, query, Social::Following).await
}

async fn social(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    which: Social,
) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    let base_bg = origin.base_url.clone();
    let slug_bg = slug.clone();
    let pap = state.cfg.pap;
    let authorization = header_str(&headers, AUTHORIZATION).map(str::to_owned);
    let has_auth = authorization.as_deref().is_some_and(|a| !a.is_empty());
    let prefer = header_str(&headers, HeaderName::from_static("prefer")).map(str::to_owned);
    let enrich_bg = prefers_enriched(prefer.as_deref());
    let page = ap::page_number(query.as_deref());
    let need = oauth::need_for(&method, "/").unwrap_or("read");
    let result = state
        .db
        .run(move |conn| {
            social_reply(conn, pap, &origin.base_url, &slug, which, authorization.as_deref(), prefer.as_deref(), page, need)
        })
        .await;
    if has_auth && enrich_bg && matches!(&result, Ok(r) if r.status_code() == StatusCode::OK) {
        crate::ap::following::refresh_stale_displays_soon(&state, &base_bg, &slug_bg);
    }
    respond(&state, result, &method, &headers)
}

#[allow(clippy::too_many_arguments)]
fn social_reply(
    conn: &Connection,
    pap: bool,
    base: &str,
    slug: &str,
    which: Social,
    authorization: Option<&str>,
    prefer: Option<&str>,
    page: Option<f64>,
    need: oauth::Need,
) -> rusqlite::Result<Reply> {
    let auth = oauth::verify_bearer(conn, pap, authorization, &[need])?;
    let owner = auth.filter(|a| a.site.str("slug").as_deref() == Some(slug));
    let site = match &owner {
        Some(a) => a.site.clone(),
        None => match sites::public_site_row(conn, pap, slug)? {
            Some(s) => s,
            None => return Ok(Reply::new().status(StatusCode::NOT_FOUND).end()),
        },
    };
    let site_slug = site.str("slug").unwrap_or_default();
    let id = format!(
        "{}/{}",
        ap::actor_id(base, &site_slug),
        match which {
            Social::Followers => "followers",
            Social::Following => "following",
        }
    );
    let visible = sites::pap_actor_visible(pap, "f.actor_uri");
    if owner.is_some() {
        let sql = match which {
            Social::Followers => {
                format!("SELECT actor_uri FROM ap_followers f WHERE slug = ? AND {visible} ORDER BY created_at")
            }
            Social::Following => format!(
                "SELECT actor_uri FROM ap_following f WHERE slug = ? AND status = 'accepted' AND {visible} ORDER BY created_at"
            ),
        };
        let uris = uris(conn, &sql, &site_slug);
        // De volgers hebben geen vangnet in Node, following wel (een tabel
        // die er misschien niet is).
        let uris = match which {
            Social::Followers => uris?,
            Social::Following => uris.unwrap_or_default(),
        };
        let enrich = prefers_enriched(prefer);
        let items: Vec<Value> = if enrich {
            uris.iter().map(|u| build_actor_ref(conn, &site_slug, u)).collect()
        } else {
            uris.into_iter().map(Value::String).collect()
        };
        let total = items.len() as f64;
        let body = paged_collection(&id, items, Paging { total_items: Some(total), page, ..Default::default() });
        let has_auth = authorization.is_some_and(|a| !a.is_empty());
        let reply = ap::send_ap(&body, Some("private, no-store"), pap, has_auth).set(VARY, "Prefer").vary("Authorization");
        return Ok(if enrich { reply.set(HeaderName::from_static("preference-applied"), "return=representation") } else { reply });
    }
    let sql = match which {
        Social::Followers => format!("SELECT COUNT(*) n FROM ap_followers f WHERE slug = ? AND {visible}"),
        Social::Following => {
            format!("SELECT COUNT(*) n FROM ap_following f WHERE slug = ? AND status = 'accepted' AND {visible}")
        }
    };
    let n = conn.query_row(&sql, [&site_slug], |r| r.get::<_, i64>(0));
    let n = match which {
        Social::Followers => n?,
        Social::Following => n.unwrap_or(0),
    };
    let body = paged_collection(&id, Vec::new(), Paging { total_items: Some(n as f64), page, ..Default::default() });
    let has_auth = authorization.is_some_and(|a| !a.is_empty());
    Ok(ap::send_ap(&body, None, pap, has_auth))
}

fn uris(conn: &Connection, sql: &str, slug: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([slug], |r| r.get::<_, String>(0))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn het_pad_zoals_express_het_matcht() {
        assert_eq!(split_users_path("/ap/users/kid"), Some(("kid", "")));
        assert_eq!(split_users_path("/AP/Users/kid/outbox"), Some(("kid", "/outbox")));
        assert_eq!(split_users_path("/ap/users/k%C3%AFd/a/b"), Some(("k%C3%AFd", "/a/b")));
        assert_eq!(split_users_path("/ap/users/"), None);
        assert_eq!(split_users_path("/ap/users//x"), None);
        assert_eq!(split_users_path("/ap/usersx/kid"), None);
        assert_eq!(split_users_path("/ap"), None);
    }

    #[test]
    fn verrijkt_alleen_op_verzoek() {
        assert!(prefers_enriched(Some("return=representation")));
        assert!(prefers_enriched(Some("handling=lenient; RETURN=representation")));
        assert!(!prefers_enriched(Some("return=minimal")));
        assert!(!prefers_enriched(Some("return=representationx")));
        assert!(!prefers_enriched(None));
    }
}
