//! De vaste bestanden van een site uit `server.js`: `/manifest.webmanifest`
//! (de PWA), `/favicon.svg` en `/favicon.ico` (een K in de accentkleur) en
//! `/sw.js` (de service worker). Ze hangen achter de posts, zoals in Node:
//! hun namen zijn gereserveerde slugs.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::http::reply::Reply;
use crate::js;

/// De service worker, letterlijk zoals `server.js` hem stuurt.
static SERVICE_WORKER: LazyLock<String> = LazyLock::new(|| {
    std::fs::read_to_string(crate::config::application_root().join("rust/src/routes/sw.js"))
        .expect("sw.js is leesbaar")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Manifest,
    Favicon,
    ServiceWorker,
}

/// Welk bestand bij het pad hoort; zonder op hoofdletters te letten, met of
/// zonder slash aan het eind.
pub fn route(path: &str) -> Option<Route> {
    let p = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path).to_ascii_lowercase();
    match p.as_str() {
        "/manifest.webmanifest" => Some(Route::Manifest),
        "/favicon.svg" | "/favicon.ico" => Some(Route::Favicon),
        "/sw.js" => Some(Route::ServiceWorker),
        _ => None,
    }
}

/// Het bestand bij `route`, voor de site (als die er is).
pub fn reply(site: Option<&Map<String, Value>>, route: Route) -> Reply {
    match route {
        Route::Manifest => manifest(site),
        Route::Favicon => favicon(site.and_then(|s| s.get("accent"))),
        Route::ServiceWorker => Reply::new().content_type("application/javascript").cache_control("no-cache").send(SERVICE_WORKER.as_str()),
    }
}

/// Een teken dat in geen titel staat: daar komt `short_name` in, omdat een
/// halve surrogaat niet in een Rust-string past.
const SHORT_NAME_MARK: &str = "\u{F8FF}klonkt-short-name\u{F8FF}";

/// `/manifest.webmanifest`: één installeerbare app per site.
fn manifest(site: Option<&Map<String, Value>>) -> Reply {
    let get = |k: &str| site.and_then(|s| s.get(k)).filter(|v| is_truthy(v));
    let slug = get("slug");
    let id = slug.map_or_else(|| "klonkt".to_owned(), |s| format!("klonkt-{}", js::to_js_string(s)));
    let name = get("title").cloned().unwrap_or_else(|| "Klonkt".into());
    let obj = json!({
        "id": id,
        "name": name,
        "short_name": SHORT_NAME_MARK,
        "description": get("description").or_else(|| get("tagline")).cloned().unwrap_or_else(|| "".into()),
        "scope": "/",
        "start_url": "/?source=pwa",
        "display": "standalone",
        "display_override": ["standalone", "minimal-ui"],
        "orientation": "any",
        "background_color": "#1a1a17",
        "theme_color": get("accent").cloned().unwrap_or_else(|| "#e8b04b".into()),
        "lang": get("language").cloned().unwrap_or_else(|| "nl".into()),
        "icons": [
            { "src": "/favicon.svg", "sizes": "any", "type": "image/svg+xml" },
            { "src": "/favicon.ico", "sizes": "64x64", "type": "image/x-icon" },
        ],
        "capture_links": "existing-client-navigate",
    });
    let short = short_name_json(&js::to_js_string(&name));
    let body = js::stringify(&obj).replacen(&js::stringify(&Value::from(SHORT_NAME_MARK)), &short, 1);
    Reply::new().cache_control("no-cache").content_type("application/json").send(body)
}

/// `JSON.stringify(title.slice(0, 12))`. Valt de snede midden in een
/// surrogaatpaar, dan schrijft JavaScript de losse helft als `\udXXX`.
fn short_name_json(title: &str) -> String {
    let head = js::slice_utf16(title, 12);
    let quoted = js::stringify(&Value::from(head));
    let cut = js::utf16_len(head);
    match title[head.len()..].chars().next() {
        Some(c) if cut < 12 && c.len_utf16() == 2 => {
            let mut units = [0u16; 2];
            c.encode_utf16(&mut units);
            format!("{}\\u{:04x}\"", &quoted[..quoted.len() - 1], units[0])
        }
        _ => quoted,
    }
}

static ACCENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{3,8}$").unwrap());

/// `_renderFavicon`: een afgeronde tegel in de accentkleur met een witte K.
fn favicon(accent: Option<&Value>) -> Reply {
    let accent = accent.map_or_else(|| "undefined".to_owned(), js::to_js_string);
    let safe = if ACCENT.is_match(&accent) { accent.as_str() } else { "#e8b04b" };
    let svg = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
  <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
    <rect width="64" height="64" rx="14" fill="{safe}"/>
    <text x="50%" y="50%" dy="0.35em" text-anchor="middle"
          font-family="Arial, Helvetica, sans-serif"
          font-size="42" font-weight="800" fill="#fff">K</text>
  </svg>"##
    );
    Reply::new().content_type("image/svg+xml").cache_control("public, max-age=86400").send(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welk_bestand() {
        assert_eq!(route("/manifest.webmanifest"), Some(Route::Manifest));
        assert_eq!(route("/Favicon.ICO/"), Some(Route::Favicon));
        assert_eq!(route("/favicon.svg"), Some(Route::Favicon));
        assert_eq!(route("/sw.js"), Some(Route::ServiceWorker));
        assert_eq!(route("/robots.txt"), None);
    }

    /// De service worker en de favicon staan letterlijk in `server.js`; loopt
    /// die uit de pas, dan valt het hier op.
    #[test]
    fn gelijk_aan_server_js() {
        let server = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/server.js")).unwrap();
        assert!(server.contains(&format!("res.send(`{}`);", SERVICE_WORKER.as_str())));
        let reply = favicon(Some(&Value::from("#123456")));
        let svg = format!("{reply:?}");
        assert!(svg.contains("fill=\\\"#123456\\\""));
        assert!(server.contains("fill=\"${safeAccent}\"/>\n    <text x=\"50%\" y=\"50%\" dy=\"0.35em\" text-anchor=\"middle\"\n          font-family=\"Arial, Helvetica, sans-serif\"\n          font-size=\"42\" font-weight=\"800\" fill=\"#fff\">K</text>\n  </svg>`;"));
    }

    #[test]
    fn de_korte_naam() {
        assert_eq!(short_name_json("Klonkt"), "\"Klonkt\"");
        assert_eq!(short_name_json("Een heel lange titel"), "\"Een heel lan\"");
        // Een emoji op plaats 12 en 13 (UTF-16): JavaScript houdt de eerste helft.
        assert_eq!(short_name_json("Robins band\u{1F3B8}"), "\"Robins band\\ud83c\"");
        assert_eq!(short_name_json("Robins ban\u{1F3B8}x"), "\"Robins ban\u{1F3B8}\"");
    }

    #[test]
    fn de_accentkleur() {
        let svg = |a: Option<&Value>| format!("{:?}", favicon(a));
        assert!(svg(Some(&Value::from("#abc"))).contains("#abc"));
        assert!(svg(Some(&Value::from("red"))).contains("#e8b04b"));
        assert!(svg(Some(&Value::from("#abc\n"))).contains("#e8b04b"));
        assert!(svg(None).contains("#e8b04b"));
    }
}
