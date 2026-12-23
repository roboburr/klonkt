//! De link-in-bio met zijn kliks (routes/linkbio.js):
//!
//! - `GET /links`: de profiellinks van de site (`sites.profile_links`, JSON
//!   `[{platform, url}]`) als een rij knoppen, met de iconen van de
//!   platformen;
//! - `GET /links/go/:i`: telt de klik (per url, in `link_clicks`) en stuurt
//!   door. Alleen naar een url die in de eigen profiellinks staat, en alleen
//!   http(s) of mailto: geen open redirect, geen `javascript:`.

use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{Map, Value};

use super::{premium_site, run};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, render_page};
use crate::{js, page_data};

/// `parseLinks(site)`: `parseProfileLinks`, dus alleen de regels die een
/// object zijn. `/links/go/:i` telt in die lijst (shaer-5jer; sinds 429c99ed
/// ook zo in Node).
fn parse_links(site: &Value) -> Vec<Value> {
    crate::platforms::parse_profile_links(site.get("profile_links"))
}

/// De knoppen voor `pages/linkbio`.
///
fn buttons(list: &[Value]) -> Vec<Value> {
    let catalog = crate::platforms::catalog();
    list.iter()
        .enumerate()
        .map(|(i, l)| {
            // Een ontbrekend veld is `undefined`, en dat laat de map weg.
            let field = |k: &str| l.as_object().and_then(|o| o.get(k)).cloned();
            let platform = field("platform");
            let key = platform.as_ref().map_or_else(|| "undefined".to_owned(), js::to_js_string);
            let meta = catalog.get(&key).and_then(Value::as_object);
            let meta_field = |k: &str| meta.and_then(|m| m.get(k)).filter(|v| crate::ap::is_truthy(v)).cloned();
            let mut b = Map::new();
            b.insert("i".into(), Value::from(i));
            if let Some(url) = field("url") {
                b.insert("url".into(), url);
            }
            if let Some(p) = platform.clone() {
                b.insert("platform".into(), p);
            }
            if let Some(label) = meta_field("label").or(platform) {
                b.insert("label".into(), label);
            }
            b.insert("svg".into(), meta_field("svg").unwrap_or_else(|| "".into()));
            b.insert("brand".into(), meta_field("brand").unwrap_or_else(|| "".into()));
            Value::Object(b)
        })
        .collect()
}

/// `GET /links`.
pub async fn page(state: &AppState, page: &PageRequest) -> Option<Response> {
    run(state, page, |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let data = page_data! {
            "pageTitle": format!("{} — links", super::or_empty(site.get("title"))),
            "bodyClass": "on-linkbio",
            "lbLinks": Value::Array(buttons(&parse_links(&site))),
        };
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/linkbio", data)?))
    })
    .await
}


/// `/^https?:\/\//i` of `/^mailto:/i`.
fn allowed(url: &str) -> bool {
    let starts = |p: &str| url.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    starts("http://") || starts("https://") || starts("mailto:")
}

/// `GET /links/go/:i`.
pub async fn go(state: &AppState, page: &PageRequest, i: String) -> Option<Response> {
    run(state, page, move |conn, st, p| {
        let Some(site) = premium_site(conn, st)? else { return Ok(None) };
        let links = parse_links(&site);
        let idx = js::parse_int(&i);
        let index = idx.is_finite() && idx.trunc() == idx && idx >= 0.0;
        let link = if index { links.get(idx as usize) } else { None };
        let Some(url) = link.and_then(|l| l.as_object()).and_then(|l| l.get("url")).filter(|u| crate::ap::is_truthy(u)) else {
            return Ok(None);
        };
        let url = js::to_js_string(url);
        if !allowed(&url) {
            return Ok(Some(Reply::new().status(StatusCode::BAD_REQUEST).send("Bad link")));
        }
        // Tellen mag de doorverwijzing nooit breken.
        let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
        let _ = conn.execute(
            "INSERT INTO link_clicks (site_id, url, clicks, updated_at) VALUES (?, ?, 1, CURRENT_TIMESTAMP)
             ON CONFLICT(site_id, url) DO UPDATE SET clicks = clicks + 1, updated_at = CURRENT_TIMESTAMP",
            rusqlite::params![site_id, url],
        );
        Ok(Some(Reply::redirect(StatusCode::FOUND, &url, &p.headers)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn alleen_http_en_mailto() {
        for ok in ["https://x.nl", "HTTP://x", "MailTo:a@b.nl"] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in ["javascript:alert(1)", "//x.nl", "ftp://x", "https:/x", " https://x", "ſ"] {
            assert!(!allowed(bad), "{bad}");
        }
    }

    #[test]
    fn alleen_objecten_tellen() {
        let site = |links: &str| json!({ "profile_links": links });
        let links = parse_links(&site(r#"[null, "los", {}, [1], { "platform": 7, "url": ["x"] }]"#));
        let b = buttons(&links);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0], json!({ "i": 0, "svg": "", "brand": "" }));
        assert_eq!(b[1], json!({ "i": 1, "url": ["x"], "platform": 7, "label": 7, "svg": "", "brand": "" }));
        assert!(parse_links(&site(r#"{ "0": {} }"#)).is_empty());
        assert!(parse_links(&site("kapot")).is_empty());
        assert!(parse_links(&json!({ "profile_links": null })).is_empty());
    }
}
