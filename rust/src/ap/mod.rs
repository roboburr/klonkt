//! ActivityPub: de documenten die Klonkt naar buiten geeft.
//!
//! Uit services/ap-core.js (de primitieven: context, ids, collecties) en de
//! bouwers uit services/ActivityPubService.js. De JSON wordt opgebouwd in de
//! volgorde van de Node-objecten (serde_json met `preserve_order`) en
//! geschreven met [`crate::js::stringify`], zodat de bytes gelijk zijn.

pub mod actor;
pub mod blocklist;
pub mod c2s;
pub mod cards;
pub mod conversation_key;
pub mod delivery;
pub mod following;
pub mod forget;
pub mod guardianship;
pub mod inbox;
pub mod key_cache;
pub mod migration;
pub mod music;
pub mod note;
pub mod outbox;
pub mod polls;
pub mod publish;
pub mod reactions;
pub mod signers;
pub mod starter;
pub mod text;
pub mod thread;
pub mod timeline;
pub mod transport;

use std::sync::LazyLock;

use axum::http::HeaderMap;
use axum::http::header::ACCEPT;
use serde_json::{Map, Value, json};

use crate::http::reply::Reply;
use crate::js;

/// `AP_CONTEXT`: de JSON-LD-context op elk object. Gegenereerd uit de
/// Node-code door rust/tools/dump-ap-context.mjs, zodat er geen tweede,
/// met de hand bijgehouden kopie is die uit de pas kan lopen.
pub static CONTEXT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("context.json")).expect("context.json is JSON"));

pub const PUBLIC: &str = "https://www.w3.org/ns/activitystreams#Public";

/// `AP_CONTENT_TYPE`.
pub const CONTENT_TYPE: &str = "application/activity+json; charset=utf-8";

/// Hoeveel items op een pagina (`PAGINA_GROOTTE`).
pub const PAGE_SIZE: f64 = 20.0;

pub fn actor_id(base: &str, slug: &str) -> String {
    format!("{base}/ap/users/{}", js::encode_uri_component(slug))
}

pub fn note_id(base: &str, post_id: &str) -> String {
    format!("{base}/ap/notes/{}", js::encode_uri_component(post_id))
}

/// Korte toevals-tag (`rid()` in `ActivityPubService.js`).
pub fn new_rid() -> String {
    crate::random::hex::<4>()
}

/// `apWants(req)`: wil de vrager ActivityPub-JSON en niet de HTML-pagina?
pub fn ap_wants(headers: &HeaderMap) -> bool {
    let a = headers.get(ACCEPT).and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    a.contains("application/activity+json") || (a.contains("application/ld+json") && a.contains("activitystreams"))
}

/// `sendAP(res, obj, cacheControl)`: altijd `Vary: Authorization`; met een
/// bearer-token mag niets in een gedeelde cache (`private, no-store`),
/// daarbuiten in PAP `no-cache` en anders twee minuten.
pub fn send_ap(obj: &Value, cache_control: Option<&str>, pap: bool, has_auth: bool) -> Reply {
    let cc = cache_control.unwrap_or(if has_auth {
        "private, no-store"
    } else if pap {
        "public, no-cache"
    } else {
        "public, max-age=120"
    });
    Reply::new().content_type(CONTENT_TYPE).vary("Authorization").cache_control(cc).send(js::stringify(obj))
}

/// `etagFor(body)` uit `ActivityPubService.js`: 27-tekens base64url van SHA-256.
pub fn etag_for(body: &str) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(body.as_bytes());
    let b64 = URL_SAFE_NO_PAD.encode(hash);
    format!("\"{}\"", &b64[..27])
}

/// `sendMaybe304(req, res, obj, opts)` uit `ActivityPubService.js`.
pub fn send_maybe_304(headers: &HeaderMap, obj: &Value, content_type: Option<&str>, cache_control: Option<&str>) -> Reply {
    let body = js::stringify(obj);
    let empty = obj.is_null() || obj.get("orderedItems").and_then(Value::as_array).is_some_and(Vec::is_empty);
    let mut reply = Reply::new().vary("Authorization");
    if !empty {
        let tag = etag_for(&body);
        reply = reply.set(axum::http::header::ETAG, &tag);
        if headers.get(axum::http::header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(tag.as_str()) {
            return reply.status(axum::http::StatusCode::NOT_MODIFIED).end();
        }
    }
    reply
        .content_type(content_type.unwrap_or(CONTENT_TYPE))
        .cache_control(cache_control.unwrap_or("private, no-cache"))
        .send(body)
}

/// `paginaNr(req)`: welke pagina de lezer vraagt. `None` zonder `?page`, en een
/// onleesbaar getal is pagina 1. Een getal zoals JavaScript het ziet (`?page=0x2`
/// is 2), dus als double.
pub fn page_number(raw_query: Option<&str>) -> Option<f64> {
    let raw = crate::routes::query_param(raw_query, "page")?;
    let n = js::to_number(&raw).floor();
    Some(if n.is_finite() && n > 0.0 { n } else { 1.0 })
}

/// De opties van `pagedCollection`.
#[derive(Default)]
pub struct Paging {
    pub total_items: Option<f64>,
    pub page: Option<f64>,
    pub already_sliced: bool,
    pub unordered: bool,
    /// Velden op de wortel (`extra`); van een pagina telt alleen `attributedTo`.
    pub extra: Map<String, Value>,
}

/// `pagedCollection(id, items, opts)` uit ap-core.js: een AS2-collectie met
/// echte paginering, de items ook inline op de wortel.
pub fn paged_collection(id: &str, items: Vec<Value>, opts: Paging) -> Value {
    let count = opts.total_items.unwrap_or(items.len() as f64);
    let basis = if opts.already_sliced { count } else { items.len() as f64 };
    let pages = (basis / PAGE_SIZE).ceil().max(1.0);
    let url = |n: f64| format!("{id}?page={}", js::number_to_string(n));
    let mut out = Map::new();
    out.insert("@context".into(), CONTEXT.clone());
    if let Some(page) = opts.page {
        let n = page.floor().max(1.0);
        let part: Vec<Value> = if opts.already_sliced {
            items
        } else {
            let from = ((n - 1.0) * PAGE_SIZE).min(items.len() as f64) as usize;
            let to = (n * PAGE_SIZE).min(items.len() as f64) as usize;
            items[from..to.max(from)].to_vec()
        };
        out.insert("id".into(), url(n).into());
        out.insert("type".into(), (if opts.unordered { "CollectionPage" } else { "OrderedCollectionPage" }).into());
        out.insert("partOf".into(), id.into());
        out.insert("totalItems".into(), json!(count));
        if opts.unordered {
            out.insert("first".into(), url(1.0).into());
            out.insert("last".into(), url(pages).into());
        }
        if let Some(a) = opts.extra.get("attributedTo").filter(|a| is_truthy(a)) {
            out.insert("attributedTo".into(), a.clone());
        }
        if n > 1.0 {
            out.insert("prev".into(), url(n - 1.0).into());
        }
        if n < pages {
            out.insert("next".into(), url(n + 1.0).into());
        }
        out.insert((if opts.unordered { "items" } else { "orderedItems" }).into(), Value::Array(part));
        return Value::Object(out);
    }
    out.insert("id".into(), id.into());
    out.insert("type".into(), (if opts.unordered { "Collection" } else { "OrderedCollection" }).into());
    for (k, v) in opts.extra {
        out.insert(k, v);
    }
    out.insert("totalItems".into(), json!(count));
    out.insert("first".into(), url(1.0).into());
    out.insert("last".into(), url(pages).into());
    out.insert((if opts.unordered { "items" } else { "orderedItems" }).into(), Value::Array(items));
    Value::Object(out)
}

/// JavaScript-waarheid van een JSON-waarde.
pub fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `isMbid(s)`: een UUID, en niets anders.
pub fn is_mbid(s: &str) -> bool {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
    });
    RE.is_match(js::trim(s))
}

/// `artiestUrl(mbid)`: de MusicBrainz-pagina van een artiest.
pub fn artist_url(mbid: &str) -> Option<String> {
    is_mbid(mbid).then(|| format!("https://musicbrainz.org/artist/{}", js::trim(mbid).to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_context_is_die_van_node() {
        let c = CONTEXT.as_array().unwrap();
        assert_eq!(c[0], "https://www.w3.org/ns/activitystreams");
        assert_eq!(c[2]["shaer"], "https://ns.klonkt.com/shaer#", "met de termen van guardianship");
    }

    #[test]
    fn de_paginanummers_als_pagina_nr() {
        assert_eq!(page_number(None), None);
        assert_eq!(page_number(Some("x=1")), None);
        assert_eq!(page_number(Some("page=2")), Some(2.0));
        assert_eq!(page_number(Some("page=2.7")), Some(2.0));
        assert_eq!(page_number(Some("page=")), Some(1.0));
        assert_eq!(page_number(Some("page=abc")), Some(1.0));
        assert_eq!(page_number(Some("page=-3")), Some(1.0));
        assert_eq!(page_number(Some("page=0x3")), Some(3.0));
        assert_eq!(page_number(Some("page=2&page=3")), Some(1.0), "een array is NaN");
    }

    #[test]
    fn een_pagina_voorbij_het_eind_is_leeg_en_zegt_dat() {
        let items: Vec<Value> = (0..25).map(|i| json!(i)).collect();
        let p = paged_collection("https://x/c", items.clone(), Paging { page: Some(2.0), ..Default::default() });
        assert_eq!(p["orderedItems"].as_array().unwrap().len(), 5);
        assert_eq!(p["prev"], "https://x/c?page=1");
        assert!(p.get("next").is_none());
        let p = paged_collection("https://x/c", items, Paging { page: Some(9.0), ..Default::default() });
        assert_eq!(p["id"], "https://x/c?page=9");
        assert_eq!(p["orderedItems"], json!([]));
    }

    #[test]
    fn musicbrainz_alleen_met_een_uuid() {
        assert_eq!(
            artist_url(" 5B11F4CE-A62D-471E-81FC-A69A8278C7DA ").as_deref(),
            Some("https://musicbrainz.org/artist/5b11f4ce-a62d-471e-81fc-a69a8278c7da")
        );
        assert_eq!(artist_url("geen-uuid"), None);
    }
}
