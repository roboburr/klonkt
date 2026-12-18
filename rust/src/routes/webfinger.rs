//! WebFinger en host-meta, uit src/routes/activitypub.js.
//!
//!   GET /.well-known/host-meta        XRD met het lrdd-sjabloon (RFC 6415)
//!   GET /.well-known/host-meta.json   hetzelfde als JRD
//!   GET /.well-known/webfinger        acct:, de wortel van deze server, of een did:key
//!
//! Het antwoord is byte voor byte dat van de Node-server; rust/tools/parity.mjs
//! legt beide naast elkaar op dezelfde database.

use std::sync::LazyLock;

use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use regex::Regex;
use rusqlite::Connection;
use serde_json::json;
use url::Url;

use super::{query_param, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::{Origin, ascii_host, url_host};
use crate::identity_proof;
use crate::js;
use crate::sites;

const JRD: &str = "application/jrd+json; charset=utf-8";

/// `AP.actorId(base, slug)` uit services/ap-core.js.
pub fn actor_id(base: &str, slug: &str) -> String {
    format!("{base}/ap/users/{}", js::encode_uri_component(slug))
}

// ── host-meta ─────────────────────────────────────────────────────────
//
// De klassieke eerste stap van WebFinger: een client die het webfinger-pad niet
// wil raden, vraagt hier de sjabloon op. Twee vormen, want beide worden in het
// wild gevraagd.

fn lrdd_template(origin: &Origin) -> String {
    format!("{}/.well-known/webfinger?resource={{uri}}", origin.base_url)
}

pub async fn host_meta(State(state): State<AppState>, method: Method, headers: HeaderMap) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    Reply::new()
        .content_type("application/xrd+xml; charset=utf-8")
        .cache_control("public, max-age=86400")
        .send(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<XRD xmlns=\"http://docs.oasis-open.org/ns/xri/xrd-1.0\">\n  <Link rel=\"lrdd\" template=\"{}\"/>\n</XRD>",
            lrdd_template(&origin)
        ))
        .finish(&method, &headers)
}

pub async fn host_meta_json(State(state): State<AppState>, method: Method, headers: HeaderMap) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    Reply::new()
        .content_type("application/jrd+json; charset=utf-8")
        .cache_control("public, max-age=86400")
        .send(json!({ "links": [{ "rel": "lrdd", "template": lrdd_template(&origin) }] }).to_string())
        .finish(&method, &headers)
}

// ── WebFinger ─────────────────────────────────────────────────────────

static ACCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:acct:)?@?([^@/]+)@(.+)$").unwrap());

/// De gebruiker die een `resource` bedoelt. Vier spellingen komen in het wild
/// langs (`acct:naam@host`, `naam@host`, `@naam@host`); het antwoord noemt
/// altijd de canonieke `acct:`-vorm, dus coulant zijn kost niets. Een actor-URI
/// hoort hier bewust niet bij (test/webfinger-bare-host.test.js): die is een 400.
fn webfinger_user(resource: &str) -> Option<&str> {
    let r = js::trim(resource);
    if r.is_empty() {
        return None;
    }
    ACCT.captures(r).and_then(|c| c.get(1)).map(|m| m.as_str())
}

/// Is dit een vraag naar de wortel van deze server? FEP-61cf laat een home
/// instance hier ons token-endpoint vinden. Alleen origin plus '/' telt; met een
/// pad blijft het een 400.
fn is_own_root(resource: &str, origin: &Origin) -> bool {
    let r = js::trim(resource);
    let lower = r.get(..8).unwrap_or(r).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    let Ok(u) = Url::parse(r) else { return false };
    if u.path() != "/" && !u.path().is_empty() {
        return false;
    }
    if u.query().is_some_and(|q| !q.is_empty()) || u.fragment().is_some_and(|f| !f.is_empty()) {
        return false;
    }
    ascii_host(&url_host(&u)) == ascii_host(&origin.host)
}

/// De route zelf, op een verbinding. `resource` zoals Express hem gaf, of leeg.
pub fn webfinger_reply(conn: &Connection, pap: bool, origin: &Origin, resource: &str) -> rusqlite::Result<Reply> {
    let base = &origin.base_url;
    let mut reply = Reply::new();
    if pap {
        reply = reply.cache_control("no-store");
    }

    if is_own_root(resource, origin) {
        // Waar een home instance ondertekend een token mag ophalen (FEP-61cf).
        // Host-niveau en niet per site: het token zegt WIE er binnen is.
        return Ok(reply.content_type(JRD).cache_control("public, max-age=300").send(
            json!({
                "subject": format!("{base}/"),
                "links": [{ "rel": "http://purl.org/openwebauth/v1", "href": format!("{base}/owa/token") }],
            })
            .to_string(),
        ));
    }

    // Een did:key: welk account zegt dat het deze sleutel is (FEP-c390)? Alleen
    // wat NU klopt telt: elke verklaring wordt opnieuw nagelopen tegen de actor
    // waar hij op staat, en alleen openbare sites. Twee accounts met dezelfde
    // sleutel staan er allebei: het oude en het nieuwe na een verhuizing.
    let did = js::trim(resource);
    if identity_proof::public_key_from_did_key(did).is_some() {
        let actors: Vec<String> = sites::public_sites_mentioning(conn, pap, did)?
            .into_iter()
            .filter(|site| {
                let me = actor_id(base, &site.slug);
                identity_proof::read_proofs(site.identity_proofs.as_deref()).iter().any(|b| {
                    b.get("subject").and_then(|s| s.as_str()) == Some(did)
                        && identity_proof::check_statement(b, &me).is_ok()
                })
            })
            .map(|site| actor_id(base, &site.slug))
            .collect();
        if actors.is_empty() {
            return Ok(reply.status(StatusCode::NOT_FOUND).end());
        }
        let links: Vec<_> = actors
            .iter()
            .map(|href| json!({ "rel": "self", "type": "application/activity+json", "href": href }))
            .collect();
        // Korter dan bij acct:: wie een sleutel net weghaalde, hoort dat snel terug te zien.
        return Ok(reply
            .content_type(JRD)
            .cache_control(if pap { "public, no-cache" } else { "public, max-age=60" })
            .send(json!({ "subject": did, "aliases": actors, "links": links }).to_string()));
    }

    let Some(user) = webfinger_user(resource) else {
        return Ok(reply.status(StatusCode::BAD_REQUEST).content_type("text/plain").send("bad resource"));
    };
    let primary = sites::primary_slug(conn)?;
    let mut site = sites::address_of(conn, pap, user)?;
    // `acct:<host>@<host>` vraagt de hoofdactor van deze server: zo is een Ward
    // te vinden zonder iemands slug te kennen. Getypt met emoji, geplakt als URL
    // (die de client stil punycodeert) of met de hand als xn--: drie spellingen
    // van één adres, die allemaal dezelfde actor moeten vinden.
    if site.is_none() && ascii_host(user) == ascii_host(&origin.host) {
        if let Some(slug) = &primary {
            site = sites::public_site(conn, pap, slug)?;
        }
    }
    let Some(site) = site else {
        let status = if sites::pap_departed(conn, pap, user)? {
            sites::pap_departed_status(conn, user)?
        } else {
            StatusCode::NOT_FOUND
        };
        return Ok(reply.status(status).end());
    };

    let actor_uri = actor_id(base, &site.slug);
    let profile_url = if primary.as_deref() == Some(site.slug.as_str()) {
        format!("{base}/")
    } else {
        format!("{base}/user/{}", js::encode_uri_component(&site.slug))
    };
    let mut links = vec![json!({ "rel": "self", "type": "application/activity+json", "href": actor_uri })];
    if !pap {
        links.push(json!({ "rel": "http://webfinger.net/rel/profile-page", "type": "text/html", "href": profile_url }));
    }
    // FEP-61cf: hier stuurt een doelsite deze gebruiker heen om zich te bewijzen.
    links.push(json!({ "rel": "http://purl.org/openwebauth/v1#redirect", "href": format!("{base}/magic") }));
    let aliases = if pap { json!([actor_uri]) } else { json!([actor_uri, profile_url]) };
    Ok(reply
        .content_type(JRD)
        .cache_control(if pap { "public, no-cache" } else { "public, max-age=300" })
        .send(
            json!({
                "subject": format!("acct:{}@{}", site.slug, origin.host),
                "aliases": aliases,
                "links": links,
            })
            .to_string(),
        ))
}

pub async fn webfinger(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let origin = Origin::of(&state.cfg, &headers);
    let resource = query_param(query.as_deref(), "resource").unwrap_or_default();
    let pap = state.cfg.pap;
    let result = state.db.run(move |conn| webfinger_reply(conn, pap, &origin, &resource)).await;
    respond(&state, result, &method, &headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_vier_spellingen_van_een_gebruiker() {
        assert_eq!(webfinger_user("acct:kid@test.example"), Some("kid"));
        assert_eq!(webfinger_user("ACCT:kid@test.example"), Some("kid"));
        assert_eq!(webfinger_user("kid@test.example"), Some("kid"));
        assert_eq!(webfinger_user(" @kid@test.example "), Some("kid"));
        assert_eq!(webfinger_user("https://test.example/ap/users/kid"), None, "een actor-URI is geen acct:");
        assert_eq!(webfinger_user(""), None);
    }

    fn origin(base: &str) -> Origin {
        let mut cfg = crate::config::Config::from_lookup(|_| None);
        cfg.public_base_url = Some(base.into());
        Origin::of(&cfg, &HeaderMap::new())
    }

    #[test]
    fn alleen_de_kale_wortel_is_de_wortel() {
        let o = origin("https://test.example");
        assert!(is_own_root("https://test.example", &o));
        assert!(is_own_root("https://test.example/", &o));
        assert!(is_own_root("HTTPS://TEST.EXAMPLE/?", &o), "een lege query telt niet");
        assert!(!is_own_root("https://test.example/ap/users/kid", &o));
        assert!(!is_own_root("https://test.example/?x=1", &o));
        assert!(!is_own_root("https://elders.example/", &o));
        let emoji = origin("https://🩵.is.wildenvrij.nl");
        assert!(is_own_root("https://xn--zz9h.is.wildenvrij.nl/", &emoji));
    }
}
