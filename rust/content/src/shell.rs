//! Wat bovenin `shell.ejs` werd uitgerekend, voor de kop van elk document: de
//! titel, robots, canonical, de social-tags en de JSON-LD.
//!
//! In EJS waren dit lokale `const`s van de shell, die een ingesloten partial
//! niet zag. Hier staan ze in de context van de shell onder `shell_…` (zie
//! `view.rs`), zodat ze niets van de pagina overschrijven.

use serde_json::{Map, Value, json};

use klonkt_foundation::js::is_truthy;
use crate::js;

/// `x || y` voor JSON-waarden.
fn or(a: Option<&Value>, b: Value) -> Value {
    a.filter(|v| is_truthy(v)).cloned().unwrap_or(b)
}

/// Of `s` past bij `^/(?:search|tag|type|archive|users|account|admin|boosts)(?:$|/)`.
///
/// BEWUST ANDERS: Node toetst hier req.path, en dat is in een gemounte router
/// relatief (/admin/sites wordt /sites, /search wordt /). Zo kregen
/// /search, /account en het beheer géén noindex. Rust toetst het hele pad. Het
/// omgekeerde geval, /auth/admin (in Node /admin, dus noindex), houdt Rust
/// erbij: de inlog van de beheerder hoort niet in een zoekmachine.
fn listing_path(s: &str) -> bool {
    s == "/auth/admin"
        || ["search", "tag", "type", "archive", "users", "account", "admin", "boosts"].iter().any(|p| {
            s.strip_prefix('/').and_then(|r| r.strip_prefix(p)).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
}

/// `_canonical.split(/(?<=^[^/]*\/\/[^/]+)\//)[0]`: schema en host.
fn origin_of(url: &str) -> &str {
    let Some(i) = url.find('/') else { return url };
    if !url[i..].starts_with("//") {
        return url;
    }
    match url[i + 2..].find('/') {
        Some(j) if j > 0 => &url[..i + 2 + j],
        _ => url,
    }
}

/// De `shell_…`-waarden voor de context van de shell, uit de locals van
/// renderPage.
pub fn values(locals: &Map<String, Value>) -> Map<String, Value> {
    let get = |k: &str| locals.get(k).filter(|v| !v.is_null());
    let truthy = |k: &str| locals.get(k).is_some_and(is_truthy);
    let empty = Map::new();
    let in_pap = truthy("papChrome") || truthy("papManagement");
    let site = match locals.get("site").filter(|s| is_truthy(s)) {
        Some(Value::Object(s)) => s,
        _ => &empty,
    };
    let field = |k: &str| site.get(k).filter(|v| is_truthy(v));
    let text = |v: Option<&Value>| v.map(js::to_js_string).unwrap_or_default();
    let url_base = text(get("siteUrlBase").filter(|v| is_truthy(v)));
    let accent = field("accent")
        .map(js::to_js_string)
        .filter(|a| a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| "#e8b04b".into());
    let lang = match (in_pap, get("lang").filter(|v| is_truthy(v))) {
        (true, Some(l)) => js::to_js_string(l),
        _ => field("language").map(js::to_js_string).unwrap_or_else(|| "nl".into()),
    };
    let og_locale = match field("og_locale") {
        Some(l) => js::to_js_string(l),
        None if lang == "nl" => "nl_NL".into(),
        None if js::utf16_len(&lang) == 2 => format!("{lang}_{}", lang.to_uppercase()),
        None => "en_US".into(),
    };
    let body_class = text(get("bodyClass").filter(|v| is_truthy(v)));
    let has_class = |c: &str| body_class.contains(c);
    let (is_post_page, is_home_page, is_special) = (has_class("on-post"), has_class("on-home"), has_class("on-special"));

    // <title> via site.title_template.
    let site_title = if in_pap { json!("Klonkt-PAP") } else { or(field("title"), json!("Klonkt")) };
    let site_title_text = js::to_js_string(&site_title);
    let raw_title = or(get("pageTitle"), site_title.clone());
    let final_title = if raw_title == site_title {
        site_title_text.clone()
    } else {
        let tpl = field("title_template").map(js::to_js_string).unwrap_or_else(|| "{title} — {site}".into());
        let t = js::replace_str(&tpl, "{title}", &js::to_js_string(&raw_title), false);
        js::replace_str(&t, "{site}", &site_title_text, false)
    };

    // Robots.
    let post = get("post").filter(|p| is_truthy(p));
    let post_field = |k: &str| post.and_then(|p| p.get(k)).filter(|v| is_truthy(v));
    let current_path = text(get("currentPath").filter(|v| is_truthy(v)));
    let robots_off = site.get("robots_index").and_then(Value::as_f64) == Some(0.0);
    let mut index = !in_pap && !robots_off;
    if post_field("noindex").is_some() || listing_path(&current_path) {
        index = false;
    }
    let tag_like = ["tag", "type", "archive", "users"].iter().any(|p| current_path.starts_with(&format!("/{p}/")));
    if is_special && (current_path == "/search" || tag_like) {
        index = false;
    }

    // Canonical.
    let og_origin = get("ogOrigin").map(js::to_js_string).unwrap_or_default();
    let canon_base = match field("canonical") {
        Some(c) => js::to_js_string(c),
        None => og_origin.clone(),
    };
    let canonical = (!canon_base.is_empty()).then(|| {
        let base = canon_base.trim_end_matches('/');
        let path = match post_field("slug") {
            Some(slug) => format!("/{}", js::to_js_string(slug)),
            None if !current_path.is_empty() => current_path.clone(),
            None => "/".into(),
        };
        format!("{base}{path}")
    });

    // Social.
    let social_title = or(post_field("title"), site_title.clone());
    let social_descr = or(get("socialDescr"), or(field("default_description"), or(field("description"), json!(""))));
    let (mut social_image, mut og_generated) = (String::new(), false);
    if let Some(img) = get("socialImage").filter(|v| is_truthy(v)) {
        social_image = js::to_js_string(img);
    } else if let Some(img) = field("og_image_default").or_else(|| field("default_cover")) {
        social_image = js::to_js_string(img);
    } else if let (Some(slug), false) = (field("slug"), og_origin.is_empty()) {
        social_image = format!("{og_origin}/og/{}.png", js::encode_uri_component(&js::to_js_string(slug)));
        og_generated = true;
    }
    if social_image.starts_with('/') && !social_image[1..].starts_with('/') && !og_origin.is_empty() {
        social_image = format!("{og_origin}{social_image}");
    }

    // JSON-LD.
    let mut publisher = Map::new();
    let organization = site.get("schema_type").and_then(Value::as_str) == Some("Organization");
    publisher.insert("@type".into(), json!(if organization { "Organization" } else { "Person" }));
    publisher.insert("name".into(), or(field("publisher_name"), site_title.clone()));
    let fallback_url = canonical.as_deref().map_or(Value::Null, |c| json!(format!("{}/", origin_of(c))));
    publisher.insert("url".into(), or(field("publisher_url"), fallback_url));
    if let Some(logo) = field("publisher_logo") {
        publisher.insert("logo".into(), json!({ "@type": "ImageObject", "url": logo }));
    }
    if let Some(mb) = field("mb_artist_id") {
        publisher.insert("sameAs".into(), json!(format!("https://musicbrainz.org/artist/{}", js::to_js_string(mb))));
    }
    let json_ld = if post_field("slug").is_some() {
        let kind = post.and_then(|p| p.get("type")).and_then(Value::as_str);
        let mut ld = Map::new();
        ld.insert("@context".into(), json!("https://schema.org"));
        ld.insert("@type".into(), json!(if matches!(kind, Some("foto" | "video")) { "CreativeWork" } else { "Article" }));
        ld.insert("headline".into(), or(post_field("title"), site_title.clone()));
        ld.insert("description".into(), social_descr.clone());
        let now = || json!(js::now_iso());
        ld.insert("datePublished".into(), or(post_field("published_at"), or(post_field("created_at"), now())));
        ld.insert("dateModified".into(), or(post_field("updated_at"), or(post_field("published_at"), now())));
        ld.insert("publisher".into(), Value::Object(publisher));
        if !social_image.is_empty() {
            ld.insert("image".into(), json!(social_image));
        }
        if let Some(author) = post_field("author_username") {
            ld.insert("author".into(), json!({ "@type": "Person", "name": author }));
        }
        if let Some(Value::Array(tags)) = post.and_then(|p| p.get("tags")).filter(|t| t.as_array().is_some_and(|a| !a.is_empty())) {
            let words: Vec<String> = tags.iter().map(|t| if t.is_null() { String::new() } else { js::to_js_string(t) }).collect();
            ld.insert("keywords".into(), json!(words.join(", ")));
        }
        Some(Value::Object(ld))
    } else if is_home_page {
        Some(json!({
            "@context": "https://schema.org",
            "@type": "WebSite",
            "name": site_title,
            "description": or(field("description"), or(field("default_description"), json!(""))),
            "publisher": publisher,
        }))
    } else {
        None
    };

    // De spelerkaart voor een post met audio.
    let post_audio = post.is_some() && truthy("postHasPlayableAudio") && truthy("premiumUnlocked");
    let embed_url = if post_audio {
        // `encodeURIComponent(post.slug)`: ook `undefined` en `null` worden tekst.
        let slug = post.and_then(|p| p.get("slug")).map_or_else(|| "undefined".into(), js::to_js_string);
        format!("{og_origin}{url_base}/embed?post={}", js::encode_uri_component(&slug))
    } else {
        String::new()
    };

    let palette = match get("palette").filter(|v| is_truthy(v)) {
        Some(p) => p.clone(),
        None => or(field("palette"), json!("klonkt")),
    };
    let layout = match get("layoutTheme").filter(|v| is_truthy(v)) {
        Some(l) => l.get("id").cloned().unwrap_or(Value::Null),
        None => json!("top"),
    };
    let alt = site.get("feed_alt_view").and_then(Value::as_str).filter(|v| ["timeline", "auto"].contains(v)).unwrap_or("reader");
    let feed_view = if site.get("feed_view_default").and_then(Value::as_str) == Some("grid") { "grid" } else { alt };
    let asset_version = get("assetVersion").filter(|v| is_truthy(v)).map(js::to_js_string);

    let mut out = Map::new();
    let mut put = |k: &str, v: Value| {
        out.insert(format!("shell_{k}"), v);
    };
    put("inPap", json!(in_pap));
    put("site", Value::Object(site.clone()));
    put("urlBase", json!(url_base));
    put("accent", json!(accent));
    put("lang", json!(lang));
    put("ogLocale", json!(og_locale));
    put("siteTitle", site_title);
    put("title", json!(final_title));
    put("robots", json!(if index { "index,follow" } else { "noindex,nofollow" }));
    put("canonical", canonical.map_or(Value::Null, Value::from));
    put("socialTitle", social_title);
    put("socialDescr", social_descr);
    put("socialImage", json!(social_image));
    put("ogGenerated", json!(og_generated));
    put("ogType", json!(if is_post_page { "article" } else { "website" }));
    put("jsonLd", json_ld.map_or(Value::Null, |ld| json!(js::json_script(&ld))));
    put("postAudio", json!(post_audio));
    put("embedUrl", json!(embed_url));
    put("fediAssets", json!(!in_pap && (truthy("canManageFedi") || truthy("isViewer") || truthy("dashboard"))));
    put("assetSuffix", json!(asset_version.map(|v| format!("-{v}")).unwrap_or_default()));
    put("palette", palette);
    put("layout", layout);
    put("feedView", json!(feed_view));
    put("feedAlt", json!(alt));
    put("readerPages", json!(if site.get("reader_full_page").is_some_and(is_truthy) { 1 } else { 0 }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_oorsprong_van_een_url() {
        assert_eq!(origin_of("https://x.test/a/b"), "https://x.test");
        assert_eq!(origin_of("https://x.test/"), "https://x.test");
        assert_eq!(origin_of("x.test/a"), "x.test/a");
    }

    #[test]
    fn de_titel_volgt_het_sjabloon_van_de_site() {
        let locals = json!({ "site": { "title": "Band", "title_template": "{site} | {title}" }, "pageTitle": "Over $&" });
        let v = values(locals.as_object().unwrap());
        assert_eq!(v["shell_title"], "Band | Over {title}");
        let locals = json!({ "site": { "title": "Band" }, "pageTitle": "Band" });
        assert_eq!(values(locals.as_object().unwrap())["shell_title"], "Band");
    }

    #[test]
    fn lijsten_worden_niet_geindexeerd() {
        assert!(listing_path("/tag/x"));
        assert!(listing_path("/admin"));
        assert!(!listing_path("/tagged"));
        // Het hele pad, niet dat van de router: wel /admin/sites, niet /auth/login.
        assert!(listing_path("/admin/sites"));
        assert!(listing_path("/auth/admin"));
        assert!(!listing_path("/auth/login"));
        let locals = json!({ "site": { "title": "B", "robots_index": 1 }, "currentPath": "/search" });
        assert_eq!(values(locals.as_object().unwrap())["shell_robots"], "noindex,nofollow");
    }
}
