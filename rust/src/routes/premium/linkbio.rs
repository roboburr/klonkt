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

/// `parseLinks(site)`: wat er in `profile_links` staat, of `[]` als het leeg
/// of geen JSON is (`JSON.parse(...) || []`).
fn parse_links(site: &Value) -> Value {
    let Some(raw) = site.get("profile_links").filter(|v| crate::ap::is_truthy(v)) else { return Value::Array(Vec::new()) };
    match serde_json::from_str::<Value>(&js::to_js_string(raw)) {
        Ok(v) if crate::ap::is_truthy(&v) => v,
        _ => Value::Array(Vec::new()),
    }
}

/// De knoppen voor `pages/linkbio`.
///
/// BEWUST ANDERS DAN NODE: daar was een lijst die geen array is (een object,
/// een tekst) of een `null` erin een TypeError, en de pagina een 500. Hier is
/// zo'n lijst leeg en wordt zo'n link overgeslagen; de andere links houden
/// hun nummer, want `/links/go/:i` telt in de lijst zoals hij is.
fn buttons(links: &Value) -> Vec<Value> {
    let Value::Array(list) = links else { return Vec::new() };
    let catalog = crate::platforms::catalog();
    list.iter()
        .enumerate()
        .filter(|(_, l)| !l.is_null())
        .map(|(i, l)| {
            // Een link die geen object is (een tekst, een getal) heeft geen
            // velden: `undefined`, en die laat de map weg.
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

/// `links[idx]` zoals JavaScript het las: een element van een array, een
/// sleutel van een object. Van een tekst is het een teken, en dat heeft geen
/// `url`; dat valt dus samen met niets.
fn link_at(links: &Value, idx: f64) -> Option<&Value> {
    match links {
        Value::Array(list) => list.get(idx as usize).filter(|_| idx < list.len() as f64),
        Value::Object(map) => map.get(&js::number_to_string(idx + 0.0)),
        _ => None,
    }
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
        let link = if index { link_at(&links, idx) } else { None };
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
    fn een_link_zoals_javascript_hem_opzocht() {
        let list = json!([{ "url": "a" }, null]);
        assert_eq!(link_at(&list, 0.0), Some(&json!({ "url": "a" })));
        assert_eq!(link_at(&list, 1.0), Some(&Value::Null));
        assert_eq!(link_at(&list, 2.0), None);
        let obj = json!({ "0": { "url": "b" } });
        assert_eq!(link_at(&obj, -0.0), Some(&json!({ "url": "b" })));
        assert_eq!(link_at(&json!("abc"), 0.0), None);
    }

    #[test]
    fn knoppen_houden_hun_nummer() {
        let b = buttons(&json!([null, "los", { "platform": 7, "url": ["x"] }]));
        assert_eq!(b.len(), 2);
        assert_eq!(b[0], json!({ "i": 1, "svg": "", "brand": "" }));
        assert_eq!(b[1], json!({ "i": 2, "url": ["x"], "platform": 7, "label": 7, "svg": "", "brand": "" }));
        assert!(buttons(&json!({ "0": {} })).is_empty());
    }
}
