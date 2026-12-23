//! De platformen van de profiellinks (PlatformIcons.js): naam, merkkleur en
//! pictogram per sleutel. `data/platforms.json` komt uit
//! `tools/dump-platforms.mjs`.

use std::sync::LazyLock;

use serde_json::{Map, Value, json};

static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    let bytes = std::fs::read(crate::config::application_root().join("rust/data/platforms.json"))
        .expect("data/platforms.json is leesbaar");
    serde_json::from_slice(&bytes).expect("data/platforms.json is geldige JSON")
});

pub const PLATFORM_ORDER: [&str; 15] = [
    "spotify",
    "bandcamp",
    "soundcloud",
    "applemusic",
    "youtube",
    "vimeo",
    "instagram",
    "twitter",
    "mastodon",
    "github",
    "website",
    "email",
    "telegram",
    "whatsapp",
    "phone",
];

/// `PLATFORMS`: een object met een veld per platform, in de volgorde van Node.
pub fn catalog() -> &'static Value {
    &CATALOG
}

/// `listPlatforms()` uit `PlatformIcons.js`.
pub fn list_platforms() -> Vec<Value> {
    PLATFORM_ORDER
        .iter()
        .filter_map(|&k| {
            let mut obj = CATALOG.get(k)?.as_object()?.clone();
            obj.insert("key".into(), json!(k));
            Some(Value::Object(obj))
        })
        .collect()
}

/// `parseProfileLinks(json)` uit `PlatformIcons.js`: de lijst met alleen de
/// regels die een object zijn. Geen lijst, kapotte JSON of niets is een lege
/// lijst (shaer-5jer; sinds 429c99ed ook zo in Node).
pub fn parse_profile_links(v: Option<&Value>) -> Vec<Value> {
    let Some(raw) = v.and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(list)) => list.into_iter().filter(Value::is_object).collect(),
        _ => Vec::new(),
    }
}

/// `buildProfileLinks(body)` uit `PlatformIcons.js`.
pub fn build_profile_links(body: &Map<String, Value>) -> Option<String> {
    static HTTP: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^https?://").unwrap());
    static EMAIL: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^mailto:|^[^\s@]+@[^\s@]+$").unwrap());

    let to_arr = |k: &str| -> Vec<String> {
        match body.get(k) {
            Some(Value::Array(a)) => a.iter().map(crate::js::to_js_string).collect(),
            Some(Value::Null) | None => Vec::new(),
            Some(v) => vec![crate::js::to_js_string(v)],
        }
    };
    let platforms = to_arr("profile_link_platform");
    let urls = to_arr("profile_link_url");
    let mut out = Vec::new();
    for (i, p_raw) in platforms.iter().enumerate() {
        let p = crate::js::trim(p_raw);
        let u = crate::js::trim(urls.get(i).map(String::as_str).unwrap_or(""));
        if p.is_empty() || u.is_empty() || CATALOG.get(p).is_none() {
            continue;
        }
        if !HTTP.is_match(u) && p != "email" {
            continue;
        }
        if p == "email" && !EMAIL.is_match(u) {
            continue;
        }
        out.push(json!({ "platform": p, "url": u }));
    }
    (!out.is_empty()).then(|| Value::Array(out).to_string())
}
