//! Tijdlijn, interacties, vermeldingen, media, tags en volgers-hulpfuncties
//! voor binnenkomend ActivityPub-verkeer (`services/ap-timeline.js`,
//! `services/ap-following.js`, `services/hub-invite.js`, `services/music/luisteraars.js`,
//! en hulpen uit `services/ActivityPubService.js`).

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};
use url::Url;

use super::actor::derive_handle;
use super::music::iso_sql;
use super::note::{NoteEnv, build_note, build_reply_note};
use super::reactions::get_reactions_for;
use super::signers::{may_read_note, may_read_sent_note};
use super::{PUBLIC, actor_id, is_truthy};
use crate::html_sanitize::{escape_html, sanitize};
use crate::http::request::url_host;
use crate::row::JsRow;
use crate::{js, sites};

pub const ACTOR_TYPES: &[&str] = &["Person", "Service", "Group", "Application", "Organization"];
pub const TIMELINE_TYPES: &[&str] = &["Note", "Article", "Question", "Audio"];

pub fn is_actor_type(v: Option<&str>) -> bool {
    v.is_some_and(|t| ACTOR_TYPES.contains(&t))
}

pub fn is_timeline_type(v: Option<&str>) -> bool {
    v.is_some_and(|t| TIMELINE_TYPES.contains(&t))
}

/// Alleen een http(s)-URL (`safeUrl` uit `ap-core.js`).
pub fn safe_url_str(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let u = Url::parse(s).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| s.to_owned())
}

pub fn safe_url(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).and_then(safe_url_str)
}

pub fn first_type(v: &Value) -> Option<&str> {
    match v.get("type") {
        Some(Value::Array(a)) => a.first().and_then(Value::as_str),
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

pub fn id_of(v: Option<&Value>) -> Option<&str> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.as_str()),
        Value::Object(m) => m.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// `actorUriOf(v)`: `attributedTo` / `actor` als string, object met `id`, of array.
pub fn actor_uri_of(v: Option<&Value>) -> Option<String> {
    let v = v?;
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Array(arr) => arr.iter().find_map(|x| actor_uri_of(Some(x))),
        Value::Object(m) => m.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
        _ => None,
    }
}

pub fn slug_from_actor_url(url: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"/ap/users/([^/?#]+)").unwrap());
    let cap = RE.captures(url)?;
    js::decode_uri_component(&cap[1]).filter(|s| !s.is_empty())
}

/// `localSlugOf(actorUri)`: alleen als het adres met ONZE basis begint en de site bestaat.
pub fn local_slug_of(conn: &Connection, base: &str, actor_uri: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() || !actor_uri.starts_with(&format!("{base}/ap/users/")) {
        return None;
    }
    let slug = slug_from_actor_url(actor_uri)?;
    conn.query_row("SELECT slug FROM sites WHERE slug = ?", [&slug], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
}

pub fn library_owner_slug(conn: &Connection, base: &str, uri: &str) -> Option<String> {
    let prefix = uri.strip_suffix("/library")?;
    local_slug_of(conn, base, prefix)
}

pub fn door_owner_slug(conn: &Connection, base: &str, uri: &str) -> Option<String> {
    let prefix = uri.strip_suffix("/door")?;
    local_slug_of(conn, base, prefix)
}

pub fn ascii_origin(u: &str) -> Option<String> {
    let parsed = Url::parse(u).ok()?;
    Some(format!("{}://{}", parsed.scheme(), url_host(&parsed)).to_ascii_lowercase())
}

/// `postIdFromNoteUrl(url, base)` met IDNA-origin-vergelijking.
pub fn post_id_from_note_url(url: &str, base: &str) -> Option<String> {
    static NOTE_RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"/ap/notes/([^/?#]+)").unwrap());
    let base = base.trim_end_matches('/');
    if !base.is_empty() {
        let a = ascii_origin(url)?;
        let b = ascii_origin(base)?;
        if a != b {
            return None;
        }
    }
    let cap = NOTE_RE.captures(url)?;
    js::decode_uri_component(&cap[1]).filter(|s| !s.is_empty())
}

/// `pickLink(url, test)`: string, Link-object, of array van beide.
pub fn pick_link(url: Option<&Value>, test: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let v = url?;
    let items: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        _ => vec![v],
    };
    for l in items {
        let href_raw = match l {
            Value::String(s) => Some(s.as_str()),
            Value::Object(m) => m.get("href").and_then(Value::as_str),
            _ => None,
        };
        let Some(href) = href_raw.and_then(safe_url_str) else { continue };
        let mt = l
            .as_object()
            .and_then(|m| m.get("mediaType"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if test(&mt) {
            return Some((href, mt));
        }
    }
    None
}

fn read_mixtape(object: &Value) -> Option<Value> {
    if object.get("type").and_then(Value::as_str) != Some("Mixtape") {
        return None;
    }
    let id = object.get("id").and_then(Value::as_str).and_then(safe_url_str)?;
    let raw_items = object.get("orderedItems").and_then(Value::as_array)?;
    let text = |v: Option<&Value>| -> Option<String> {
        let s = v?.as_str()?.trim();
        if s.is_empty() {
            None
        } else {
            Some(s.chars().take(1500).collect())
        }
    };
    let mut ordered_items = Vec::new();
    for track in raw_items {
        if track.get("type").and_then(Value::as_str) != Some("Audio") {
            continue;
        }
        let track_mt = track.get("mediaType").and_then(Value::as_str).unwrap_or("");
        let stream = pick_link(track.get("url"), |mime| {
            mime.len() >= 6 && mime[..6].eq_ignore_ascii_case("audio/")
        })
        .or_else(|| {
            let is_str_url = track.get("url").is_some_and(Value::is_string);
            let ok_mt = track_mt.is_empty() || (track_mt.len() >= 6 && track_mt[..6].eq_ignore_ascii_case("audio/"));
            if is_str_url && ok_mt {
                pick_link(track.get("url"), |_| true)
            } else {
                None
            }
        });
        let Some((stream_href, stream_mt)) = stream else { continue };
        let mut t = Map::new();
        t.insert("type".into(), json!("Audio"));
        if let Some(n) = text(track.get("name")) {
            t.insert("name".into(), json!(n));
        }
        if let Some(d) = text(track.get("duration")) {
            t.insert("duration".into(), json!(d));
        }
        let mt = if !stream_mt.is_empty() {
            stream_mt
        } else if !track_mt.is_empty() {
            track_mt.to_owned()
        } else {
            "audio/mpeg".into()
        };
        t.insert("mediaType".into(), json!(mt));
        t.insert("url".into(), json!(stream_href));
        ordered_items.push(Value::Object(t));
    }
    if ordered_items.is_empty() {
        return None;
    }
    let artist = object
        .get("artist_credit")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|c| {
            text(c.get("credit")).or_else(|| text(c.get("artist").and_then(|a| a.get("name"))))
        });
    let img_src = object
        .get("image")
        .and_then(|im| im.get("url").or(Some(im)));
    let image = pick_link(img_src, |_| true);
    let mut out = Map::new();
    out.insert("type".into(), json!("Mixtape"));
    out.insert("id".into(), json!(id));
    if let Some(n) = text(object.get("name")) {
        out.insert("name".into(), json!(n));
    }
    if let Some(d) = text(object.get("duration")) {
        out.insert("duration".into(), json!(d));
    }
    if let Some(a) = artist {
        out.insert("artist_credit".into(), json!([{ "credit": a }]));
    }
    if let Some((img_href, _)) = image {
        out.insert("image".into(), json!({ "type": "Image", "url": img_href }));
    }
    let total = ordered_items.len();
    out.insert("orderedItems".into(), Value::Array(ordered_items));
    out.insert("totalItems".into(), json!(total));
    Some(Value::Object(out))
}

pub fn note_media(note: &Value) -> Vec<Value> {
    let mut atts: Vec<Value> = Vec::new();
    if let Some(raw_atts) = note.get("attachment").and_then(Value::as_array) {
        for a in raw_atts {
            let Some(u) = safe_url(a.get("url")) else { continue };
            let mt = a.get("mediaType").and_then(Value::as_str).unwrap_or("");
            let mut m = Map::new();
            m.insert("url".into(), json!(u));
            m.insert("type".into(), json!(mt));
            if let Some(name) = a.get("name").and_then(Value::as_str) {
                let capped: String = name.chars().take(1500).collect();
                m.insert("name".into(), json!(capped));
            }
            let icon_url = a.get("icon").and_then(|ic| {
                ic.as_str()
                    .and_then(safe_url_str)
                    .or_else(|| safe_url(ic.get("url")))
            });
            if let Some(iu) = icon_url
                && mt.len() >= 6
                && mt[..6].eq_ignore_ascii_case("video/")
            {
                m.insert("poster".into(), json!(iu));
            }
            atts.push(Value::Object(m));
        }
    }
    let has_img = atts.iter().any(|m| {
        let t = m.get("type").and_then(Value::as_str).unwrap_or("");
        t.is_empty() || t.to_ascii_lowercase().contains("image")
    });
    if !has_img && let Some(raw_im) = note.get("image").filter(|v| is_truthy(v)) {
        let im = raw_im.as_array().and_then(|a| a.first()).unwrap_or(raw_im);
        let iu = im.as_str().and_then(safe_url_str).or_else(|| safe_url(im.get("url")));
        if let Some(u) = iu {
            let mt = im.get("mediaType").and_then(Value::as_str).unwrap_or("image/jpeg");
            atts.push(json!({ "url": u, "type": mt }));
        }
    }
    let mix_items: Vec<&Value> = match note.get("attachment") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(x) => vec![x],
        None => vec![],
    };
    for it in mix_items {
        if let Some(mt) = read_mixtape(it) {
            atts.push(json!({ "mixtape": mt }));
        }
    }
    atts
}

pub fn media_from_note(note: &Value) -> String {
    js::stringify(&Value::Array(note_media(note)))
}

/// `contentWarning(o)`: alleen als `sensitive` waar is en `summary` niet leeg is.
pub fn content_warning(o: &Value) -> Option<String> {
    if !o.get("sensitive").is_some_and(is_truthy) {
        return None;
    }
    let s = o.get("summary").and_then(Value::as_str)?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// `timelineFields(o)`: `(html, atts, url)` voor `Audio`, `Article`/`Question`, `Note`.
pub fn timeline_fields(o: &Value) -> (String, Vec<Value>, Option<String>) {
    let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
    if ty == "Audio" {
        let geluid = pick_link(o.get("url"), |mt| mt.len() >= 6 && mt[..6].eq_ignore_ascii_case("audio/"));
        let pagina = pick_link(o.get("url"), |mt| mt.len() >= 9 && mt[..9].eq_ignore_ascii_case("text/html"))
            .or_else(|| pick_link(o.get("url"), |mt| mt.is_empty()));
        let mut atts = Vec::new();
        if let Some(raw_im) = o.get("image").filter(|v| is_truthy(v)) {
            let im = raw_im.as_array().and_then(|a| a.first()).unwrap_or(raw_im);
            let cover = im.as_str().and_then(safe_url_str).or_else(|| safe_url(im.get("url")));
            if let Some(u) = cover {
                let mt = im.get("mediaType").and_then(Value::as_str).unwrap_or("image/jpeg");
                atts.push(json!({ "url": u, "type": mt }));
            }
        }
        if let Some((u, mt)) = geluid {
            atts.push(json!({ "url": u, "type": if mt.is_empty() { "audio/mpeg" } else { &mt } }));
        }
        let html = o
            .get("name")
            .filter(|v| is_truthy(v))
            .map(js::to_js_string)
            .map(|n| sanitize(&format!("<p>{n}</p>")))
            .unwrap_or_default();
        return (html, atts, pagina.map(|(h, _)| h));
    }

    if !ty.is_empty()
        && ty != "Note"
        && let Some(name) = o.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
    {
        let kop = format!("<p><strong>{}</strong></p>", escape_html(name));
        let content = o.get("content").and_then(Value::as_str).unwrap_or("");
        let pagina = pick_link(o.get("url"), |mt| mt.is_empty() || mt.to_ascii_lowercase().contains("html"));
        return (sanitize(&format!("{kop}{content}")), note_media(o), pagina.map(|(h, _)| h));
    }

    let pagina = pick_link(o.get("url"), |_| true);
    let content = o.get("content").and_then(Value::as_str).unwrap_or("");
    (sanitize(content), note_media(o), pagina.map(|(h, _)| h))
}

/// `noteVisibility(o)`: `'public' | 'unlisted' | 'followers' | 'direct'`.
pub fn note_visibility(o: &Value) -> &'static str {
    let arr = |k: &str| -> Vec<String> {
        match o.get(k) {
            Some(Value::Array(a)) => a.iter().map(js::to_js_string).collect(),
            Some(v) if is_truthy(v) => vec![js::to_js_string(v)],
            _ => vec![],
        }
    };
    let is_pub = |u: &str| u == PUBLIC || u == "as:Public" || u == "Public";
    let to = arr("to");
    let cc = arr("cc");
    if to.iter().any(|u| is_pub(u)) {
        return "public";
    }
    if cc.iter().any(|u| is_pub(u)) {
        return "unlisted";
    }
    if to.iter().chain(cc.iter()).any(|u| u.trim_end_matches('/').ends_with("/followers")) {
        return "followers";
    }
    "direct"
}

pub fn belongs_in_timeline(o: &Value) -> bool {
    o.get("id").is_some_and(is_truthy) && !o.get("inReplyTo").is_some_and(is_truthy) && note_visibility(o) != "direct"
}

#[derive(Clone, Debug)]
pub struct ActorInfo {
    pub name: String,
    pub handle: String,
    pub url: Option<String>,
    pub icon: Option<String>,
    pub emojis: Option<BTreeMap<String, String>>,
}

fn actor_name_emojis(doc: &Value) -> Option<BTreeMap<String, String>> {
    let arr: Vec<&Value> = match doc.get("tag") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) if is_truthy(v) => vec![v],
        _ => return None,
    };
    let mut out = BTreeMap::new();
    for t in arr {
        if first_type(t) != Some("Emoji") {
            continue;
        }
        let Some(name) = t.get("name").and_then(Value::as_str) else { continue };
        let icon = match t.get("icon") {
            Some(Value::Object(m)) => m.get("url").and_then(Value::as_str),
            Some(Value::Array(a)) => a.first().and_then(|x| x.get("url")).and_then(Value::as_str),
            _ => None,
        };
        if let Some(u) = icon.filter(|s| !s.is_empty()) {
            out.insert(name.to_owned(), u.to_owned());
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn actor_info(doc: Option<&Value>, actor_uri: &str) -> ActorInfo {
    static SC_RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r":[A-Za-z0-9_+-]+:").unwrap());
    let host = Url::parse(actor_uri).ok().map(|u| url_host(&u)).unwrap_or_default();
    let pref = doc
        .and_then(|d| d.get("preferredUsername"))
        .filter(|v| is_truthy(v))
        .map(js::to_js_string);
    let handle = match pref {
        Some(p) => format!("@{p}@{host}"),
        None => derive_handle(actor_uri),
    };
    let icon_raw = doc.and_then(|d| d.get("icon")).and_then(|ic| {
        ic.get("url")
            .and_then(Value::as_str)
            .or_else(|| ic.as_array().and_then(|a| a.first()).and_then(|x| x.get("url")).and_then(Value::as_str))
    });
    let name = doc
        .and_then(|d| {
            d.get("name")
                .filter(|v| is_truthy(v))
                .or_else(|| d.get("preferredUsername").filter(|v| is_truthy(v)))
                .map(js::to_js_string)
        })
        .unwrap_or_else(|| handle.clone());
    let profiel = match doc.and_then(|d| d.get("url")) {
        Some(v @ Value::Array(_)) => pick_link(Some(v), |mt| mt.is_empty() || mt.to_ascii_lowercase().contains("html"))
            .map(|(h, _)| h)
            .or_else(|| {
                doc.and_then(|d| safe_url(d.get("id")))
                    .or_else(|| safe_url_str(actor_uri))
            }),
        Some(v) if is_truthy(v) => safe_url(Some(v)).or_else(|| safe_url_str(actor_uri)),
        _ => doc
            .and_then(|d| safe_url(d.get("id")))
            .or_else(|| safe_url_str(actor_uri)),
    };
    let emojis = if SC_RE.is_match(&name) {
        doc.and_then(actor_name_emojis)
    } else {
        None
    };
    ActorInfo {
        name,
        handle,
        url: profiel,
        icon: icon_raw.and_then(safe_url_str),
        emojis,
    }
}

pub fn emoji_json_of(map: Option<&BTreeMap<String, String>>) -> Option<String> {
    map.filter(|m| !m.is_empty())
        .and_then(|m| serde_json::to_string(m).ok())
}

pub fn store_author_emoji(conn: &Connection, id: &str, slug: &str, ai: &ActorInfo) {
    let Some(ej) = emoji_json_of(ai.emojis.as_ref()) else { return };
    let _ = conn.execute(
        "UPDATE ap_timeline SET author_emoji_json = ? WHERE id = ? AND slug = ?",
        params![ej, id, slug],
    );
}

/// `refreshActorDisplay(actorUri, doc)`.
pub fn refresh_actor_display(conn: &Connection, actor_uri: &str, doc: &Value) -> usize {
    if actor_uri.is_empty() || doc.get("id").and_then(Value::as_str) != Some(actor_uri) {
        return 0;
    }
    let fi = actor_info(Some(doc), actor_uri);
    let mut n = 0usize;
    n += conn
        .execute(
            "UPDATE ap_followers SET name = COALESCE(?, name), handle = COALESCE(?, handle), icon = ?, display_at = CURRENT_TIMESTAMP WHERE actor_uri = ?",
            params![fi.name, fi.handle, fi.icon, actor_uri],
        )
        .unwrap_or(0);
    n += conn
        .execute(
            "UPDATE ap_following SET name = COALESCE(?, name), handle = COALESCE(?, handle), icon = ?, url = COALESCE(?, url), display_at = CURRENT_TIMESTAMP WHERE actor_uri = ?",
            params![fi.name, fi.handle, fi.icon, fi.url, actor_uri],
        )
        .unwrap_or(0);
    for (tabel, pre) in [
        ("ap_timeline", "author"),
        ("ap_interactions", "actor"),
        ("ap_mentions", "actor"),
    ] {
        let sql = format!(
            "UPDATE {tabel} SET {pre}_name = COALESCE(?, {pre}_name), {pre}_handle = COALESCE(?, {pre}_handle), {pre}_icon = ? WHERE {pre}_uri = ?"
        );
        n += conn.execute(&sql, params![fi.name, fi.handle, fi.icon, actor_uri]).unwrap_or(0);
    }
    n
}

pub fn extract_emoji_tags(tag: Option<&Value>) -> Option<String> {
    let items: Vec<&Value> = match tag? {
        Value::Array(a) => a.iter().collect(),
        v if is_truthy(v) => vec![v],
        _ => return None,
    };
    let emojis: Vec<Value> = items
        .into_iter()
        .filter(|t| {
            first_type(t) == Some("Emoji")
                && t.get("name").is_some_and(Value::is_string)
                && t.get("icon").is_some_and(is_truthy)
        })
        .cloned()
        .collect();
    if emojis.is_empty() {
        None
    } else {
        Some(js::stringify(&Value::Array(emojis)))
    }
}

pub fn extract_object_link_tags(tag: Option<&Value>) -> Vec<Value> {
    let items: Vec<&Value> = match tag {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) if is_truthy(v) => vec![v],
        _ => return vec![],
    };
    items
        .into_iter()
        .filter(|t| {
            if first_type(t) != Some("Link") {
                return false;
            }
            if t.get("href").and_then(Value::as_str).filter(|s| !s.is_empty()).is_none() {
                return false;
            }
            let mt = t.get("mediaType").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            (mt.starts_with("application/ld+json") && mt.contains("activitystreams"))
                || mt.starts_with("application/activity+json")
        })
        .cloned()
        .collect()
}

pub fn extract_quote_url(note: &Value) -> Option<String> {
    let q = note
        .get("quote")
        .or_else(|| note.get("quoteUrl"))
        .or_else(|| note.get("quoteUri"))
        .or_else(|| note.get("_misskey_quote"))?;
    match q {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Object(m) => m
            .get("id")
            .or_else(|| m.get("href"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        _ => None,
    }
}

pub fn extract_link_json(note: &Value) -> Option<String> {
    let mut links = extract_object_link_tags(note.get("tag"));
    if let Some(q_url) = extract_quote_url(note) {
        let seen = links.iter().any(|l| l.get("href").and_then(Value::as_str) == Some(&q_url));
        if !seen {
            links.push(json!({
                "type": "Link",
                "mediaType": "application/activity+json",
                "href": q_url,
                "rel": ["https://misskey-hub.net/ns#_misskey_quote"],
                "name": q_url,
            }));
        }
    }
    if links.is_empty() {
        None
    } else {
        Some(js::stringify(&Value::Array(links)))
    }
}

pub fn quote_href_of(note: &Value) -> Option<String> {
    if let Some(direct) = extract_quote_url(note) {
        return Some(direct);
    }
    let items: Vec<&Value> = match note.get("tag") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) if is_truthy(v) => vec![v],
        _ => return None,
    };
    for t in items {
        if first_type(t) != Some("Link") {
            continue;
        }
        let Some(href) = t.get("href").and_then(Value::as_str) else { continue };
        let rels: Vec<String> = match t.get("rel") {
            Some(Value::Array(a)) => a.iter().map(js::to_js_string).collect(),
            Some(v) if is_truthy(v) => vec![js::to_js_string(v)],
            _ => vec![],
        };
        if rels.iter().any(|r| r.to_ascii_lowercase().contains("quote")) {
            return Some(href.to_owned());
        }
    }
    None
}

pub fn is_rejected_object(conn: &Connection, uri: &str) -> bool {
    if uri.is_empty() {
        return false;
    }
    conn.query_row("SELECT 1 FROM ap_rejected_objects WHERE object_uri = ?", [uri], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

pub fn local_post_exists(conn: &Connection, pap: bool, id: &str) -> bool {
    let vis = sites::pap_site_visible(pap, "(SELECT slug FROM sites WHERE id = p.site_id)");
    conn.query_row(&format!("SELECT 1 FROM posts p WHERE id = ? AND {vis}"), [id], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

pub fn find_thread_target(conn: &Connection, pap: bool, in_reply_to: &str, base: &str) -> Option<(String, String)> {
    if in_reply_to.is_empty() {
        return None;
    }
    if let Some(seg) = post_id_from_note_url(in_reply_to, base) {
        if local_post_exists(conn, pap, &seg) {
            return Some((seg, in_reply_to.to_owned()));
        }
        let vis = sites::pap_site_visible(pap, "o.site_slug");
        if let Ok(Some(pid)) = conn
            .query_row(&format!("SELECT post_id FROM ap_outbox o WHERE id = ? AND {vis}"), [&seg], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .map(|o| o.flatten())
            && !pid.is_empty()
            && (!pap || local_post_exists(conn, pap, &pid))
        {
            return Some((pid, in_reply_to.to_owned()));
        }
    }
    let vis = sites::pap_actor_visible(pap, "i.actor_uri");
    if let Ok(Some(pid)) = conn
        .query_row(
            &format!("SELECT post_id FROM ap_interactions i WHERE object_uri = ? AND kind = 'reply' AND {vis} LIMIT 1"),
            [in_reply_to],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(|o| o.flatten())
        && !pid.is_empty()
        && (!pap || local_post_exists(conn, pap, &pid))
    {
        return Some((pid, in_reply_to.to_owned()));
    }
    None
}

pub fn local_mention_slugs(conn: &Connection, pap: bool, tags: Option<&Value>, base: &str) -> Vec<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return vec![];
    }
    let items: Vec<&Value> = match tags {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) if is_truthy(v) => vec![v],
        _ => return vec![],
    };
    let prefix = format!("{base}/ap/users/");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for t in items {
        if t.get("type").and_then(Value::as_str) != Some("Mention") {
            continue;
        }
        let Some(href) = t.get("href").and_then(Value::as_str) else { continue };
        if !href.starts_with(&prefix) {
            continue;
        }
        let Some(slug) = slug_from_actor_url(href) else { continue };
        if seen.contains(&slug) || sites::pap_site_suspended(conn, pap, &slug).unwrap_or(false) {
            continue;
        }
        seen.insert(slug.clone());
        if conn
            .query_row("SELECT 1 FROM sites WHERE slug = ?", [&slug], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
        {
            out.push(slug);
        }
    }
    out
}

pub fn hub_is_invited(conn: &Connection, hub_url: &str, slug: &str, actor_uri: &str) -> bool {
    let hub_host = Url::parse(hub_url).ok().map(|u| url_host(&u).to_ascii_lowercase()).unwrap_or_default();
    let act_host = Url::parse(actor_uri).ok().map(|u| url_host(&u).to_ascii_lowercase()).unwrap_or_default();
    if hub_host.is_empty() || act_host != hub_host {
        return false;
    }
    let until: Option<i64> = conn
        .query_row("SELECT hub_invite_until FROM sites WHERE slug = ?", [slug], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    until.is_some_and(|u| u > jiff::Timestamp::now().as_millisecond())
}

#[allow(clippy::too_many_arguments)]
pub fn tl_insert(
    conn: &Connection,
    id: &str,
    slug: &str,
    author_uri: &str,
    ai: &ActorInfo,
    html: &str,
    url: Option<&str>,
    published: Option<&str>,
    media_json: &str,
    nsfw: bool,
    cw: Option<&str>,
    visibility: &str,
) -> usize {
    conn.execute(
        "INSERT OR IGNORE INTO ap_timeline (id, slug, author_uri, author_name, author_handle, author_icon, author_url, content, url, published, media_json, nsfw, cw, visibility, created_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![
            id,
            slug,
            author_uri,
            ai.name,
            ai.handle,
            ai.icon,
            ai.url,
            html,
            url,
            published,
            media_json,
            if nsfw { 1 } else { 0 },
            cw,
            visibility,
        ],
    )
    .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
pub fn interaction_insert(
    conn: &Connection,
    kind: &str,
    post_id: &str,
    object_uri: &str,
    actor_uri: &str,
    ai: &ActorInfo,
    content: Option<&str>,
    published: Option<&str>,
    parent_uri: Option<&str>,
    visibility: &str,
    emoji_json: Option<&str>,
    actor_emoji_json: Option<&str>,
) {
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_interactions (kind, post_id, object_uri, actor_uri, actor_name, actor_handle, actor_url, actor_icon, content, published, parent_uri, visibility, emoji_json, actor_emoji_json, created_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        params![
            kind,
            post_id,
            object_uri,
            actor_uri,
            ai.name,
            ai.handle,
            ai.url,
            ai.icon,
            content,
            published,
            parent_uri,
            visibility,
            emoji_json,
            actor_emoji_json,
        ],
    );
}

pub fn follower_insert_or_update(
    conn: &Connection,
    slug: &str,
    who: &str,
    inbox: &str,
    shared_inbox: Option<&str>,
    ai: &ActorInfo,
) {
    let _ = conn.execute(
        "INSERT OR IGNORE INTO ap_followers (slug, actor_uri, inbox, shared_inbox, name, handle, icon, created_at)
         VALUES (?,?,?,?,?,?,?,CURRENT_TIMESTAMP)",
        params![slug, who, inbox, shared_inbox, ai.name, ai.handle, ai.icon],
    );
    let _ = conn.execute(
        "UPDATE ap_followers SET name = COALESCE(?, name), handle = COALESCE(?, handle), icon = COALESCE(?, icon) WHERE slug = ? AND actor_uri = ?",
        params![ai.name, ai.handle, ai.icon, slug, who],
    );
}

pub fn luisteraar_add(conn: &Connection, slug: &str, actor_uri: &str, inbox: &str, shared_inbox: Option<&str>, ai: &ActorInfo) -> bool {
    if slug.is_empty() || actor_uri.is_empty() {
        return false;
    }
    conn.execute(
        "INSERT INTO ap_library_followers (slug, actor_uri, inbox, shared_inbox, name, handle, icon)
         VALUES (?,?,?,?,?,?,?)
         ON CONFLICT (slug, actor_uri) DO UPDATE SET
           inbox = excluded.inbox, shared_inbox = excluded.shared_inbox,
           name = excluded.name, handle = excluded.handle, icon = excluded.icon",
        params![slug, actor_uri, inbox, shared_inbox, ai.name, ai.handle, ai.icon],
    )
    .is_ok()
}

pub fn luisteraar_remove(conn: &Connection, slug: &str, actor_uri: &str) -> bool {
    conn.execute("DELETE FROM ap_library_followers WHERE slug = ? AND actor_uri = ?", params![slug, actor_uri])
        .unwrap_or(0)
        > 0
}

// ── Leeskant voor C2S-tijdlijn, gesprekken en likes (ap-timeline.js) ───────

const REPLY_COLUMNS: &str = "
      i.object_uri, i.actor_uri, i.actor_name, i.actor_handle, i.actor_icon, i.actor_url,
      i.content, i.published, i.created_at, i.parent_uri, i.post_id,
      i.emoji_json, i.actor_emoji_json, i.media_json, i.quote_json, i.embed_json";

const MESSAGE_COLUMNS: &str = "
      m.object_uri, m.note_url, m.actor_uri, m.actor_name, m.actor_handle, m.actor_icon, m.actor_url,
      m.content, m.published, m.created_at, m.wave, m.help_request, m.in_reply_to,
      m.emoji_json, m.actor_emoji_json, m.media_json, m.quote_json, m.embed_json, m.conv";

fn with_reactions(conn: &Connection, slug: &str, mut rows: Vec<JsRow>) -> Vec<JsRow> {
    let ids: Vec<String> = rows.iter().filter_map(|r| r.str("id")).collect();
    let reacties = get_reactions_for(conn, slug, &ids);
    for r in &mut rows {
        if let Some(id) = r.str("id")
            && let Some(st) = reacties.get(&id)
        {
            r.set("liked", Sql::Integer(if st.liked { 1 } else { 0 }));
            r.set("boosted", Sql::Integer(if st.boosted { 1 } else { 0 }));
        } else {
            r.set("liked", Sql::Integer(0));
            r.set("boosted", Sql::Integer(0));
        }
    }
    rows
}

/// `getTimeline(slug, limit, offset)`.
pub fn get_timeline(conn: &Connection, pap: bool, slug: &str, limit: usize, offset: usize) -> Vec<JsRow> {
    let lim = if limit == 0 { 50 } else { limit } as i64;
    let off = offset as i64;
    let sql = format!(
        "SELECT * FROM ap_timeline t WHERE slug = ? AND {} ORDER BY {} DESC LIMIT ? OFFSET ?",
        sites::pap_actor_visible(pap, "t.author_uri"),
        iso_sql("COALESCE(published, created_at)"),
    );
    let rows = match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params![slug, lim, off], JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    with_reactions(conn, slug, rows)
}

/// `timelineRowsByIds(slug, ids)`.
pub fn timeline_rows_by_ids(conn: &Connection, pap: bool, slug: &str, ids: &[String]) -> Vec<JsRow> {
    let list: Vec<&str> = ids.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Vec::new();
    }
    let holes = vec!["?"; list.len()].join(",");
    let sql = format!(
        "SELECT * FROM ap_timeline t WHERE slug = ? AND id IN ({holes}) AND {}",
        sites::pap_actor_visible(pap, "t.author_uri"),
    );
    let mut p: Vec<Sql> = Vec::with_capacity(list.len() + 1);
    p.push(Sql::Text(slug.to_owned()));
    for id in list {
        p.push(Sql::Text(id.to_owned()));
    }
    let rows = match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params_from_iter(p), JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    with_reactions(conn, slug, rows)
}

/// `messageRowsByUri(slug, uris)`.
pub fn message_rows_by_uri(conn: &Connection, pap: bool, slug: &str, uris: &[String]) -> Vec<JsRow> {
    let list: Vec<&str> = uris.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Vec::new();
    }
    let holes = vec!["?"; list.len()].join(",");
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM ap_mentions m WHERE m.slug = ? AND m.object_uri IN ({holes}) AND {}",
        sites::pap_message_visible(pap, "m", "direct"),
    );
    let mut p: Vec<Sql> = Vec::with_capacity(list.len() + 1);
    p.push(Sql::Text(slug.to_owned()));
    for u in list {
        p.push(Sql::Text(u.to_owned()));
    }
    match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params_from_iter(p), JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// `replyRowsByUri(slug, uris)`.
pub fn reply_rows_by_uri(conn: &Connection, pap: bool, slug: &str, uris: &[String]) -> Vec<JsRow> {
    let list: Vec<&str> = uris.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if list.is_empty() {
        return Vec::new();
    }
    let holes = vec!["?"; list.len()].join(",");
    let sql = format!(
        "SELECT {REPLY_COLUMNS} FROM ap_interactions i
         JOIN posts p ON p.id = i.post_id
         JOIN sites s ON s.id = p.site_id
         WHERE s.slug = ? AND i.kind = 'reply' AND i.object_uri IN ({holes}) AND {}",
        sites::pap_message_visible(pap, "i", "public"),
    );
    let mut p: Vec<Sql> = Vec::with_capacity(list.len() + 1);
    p.push(Sql::Text(slug.to_owned()));
    for u in list {
        p.push(Sql::Text(u.to_owned()));
    }
    match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params_from_iter(p), JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// `getDirectMessages(slug, limit)`.
pub fn get_direct_messages(conn: &Connection, pap: bool, slug: &str, limit: usize) -> Vec<JsRow> {
    let lim = if limit == 0 { 60 } else { limit } as i64;
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS}
         FROM ap_mentions m
         WHERE m.slug = ? AND {}
           AND NOT EXISTS (SELECT 1 FROM ap_timeline t WHERE t.slug = m.slug AND t.id = m.object_uri)
         ORDER BY {} DESC LIMIT ?",
        sites::pap_message_visible(pap, "m", "direct"),
        iso_sql("COALESCE(m.published, m.created_at)"),
    );
    match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params![slug, lim], JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// `getReplyMessages(slug, limit)`.
pub fn get_reply_messages(conn: &Connection, pap: bool, slug: &str, limit: usize) -> Vec<JsRow> {
    let lim = if limit == 0 { 60 } else { limit } as i64;
    let sql = format!(
        "SELECT {REPLY_COLUMNS}
         FROM ap_interactions i
         JOIN posts p ON p.id = i.post_id
         JOIN sites s ON s.id = p.site_id
         WHERE s.slug = ? AND i.kind = 'reply' AND {}
         ORDER BY {} DESC LIMIT ?",
        sites::pap_message_visible(pap, "i", "public"),
        iso_sql("COALESCE(i.published, i.created_at)"),
    );
    match conn.prepare(&sql) {
        Ok(mut st) => st
            .query_map(params![slug, lim], JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// `getSentNotes(base, site, limit)`.
pub fn get_sent_notes(conn: &Connection, base: &str, pap: bool, site: &JsRow, limit: usize) -> Vec<Value> {
    let lim = if limit == 0 { 60 } else { limit } as i64;
    let slug = site.str("slug").unwrap_or_default();
    let rows: Vec<JsRow> = match conn.prepare("SELECT * FROM ap_outbox WHERE site_slug = ? ORDER BY created_at DESC LIMIT ?") {
        Ok(mut st) => st
            .query_map(params![slug, lim], JsRow::from_row)
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let env = NoteEnv::new(base, pap);
    rows.iter().filter_map(|r| build_reply_note(conn, &env, site, r).ok()).collect()
}

/// `getOutboxNote(base, id)`.
pub fn get_outbox_note(conn: &Connection, base: &str, pap: bool, id: &str) -> Option<Value> {
    let row = conn
        .query_row("SELECT * FROM ap_outbox WHERE id = ?", [id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()?;
    let slug = row.str("site_slug").unwrap_or_default();
    if sites::pap_site_suspended(conn, pap, &slug).unwrap_or(false) {
        return None;
    }
    let site = conn
        .query_row("SELECT * FROM sites WHERE slug = ?", [&slug], JsRow::from_row)
        .optional()
        .ok()
        .flatten()?;
    let env = NoteEnv::new(base, pap);
    build_reply_note(conn, &env, &site, &row).ok()
}

/// `feedCursor(slug)`.
pub fn feed_cursor(conn: &Connection, slug: &str) -> String {
    conn.query_row("SELECT MAX(rev) FROM ap_feed_state WHERE slug = ?", [slug], |r| {
        r.get::<_, Option<i64>>(0)
    })
    .ok()
    .flatten()
    .unwrap_or(0)
    .to_string()
}

#[derive(Clone, Debug)]
pub struct FeedChange {
    pub object_uri: String,
    pub kind: String,
    pub rev: i64,
}

/// `feedChangesSince(slug, rev, limit)`.
pub fn feed_changes_since(conn: &Connection, slug: &str, rev: &str, limit: usize) -> Vec<FeedChange> {
    let r = rev.trim().parse::<i64>().unwrap_or(0);
    let lim = if limit == 0 { 200 } else { limit } as i64;
    let Ok(mut st) = conn.prepare(
        "SELECT object_uri, kind, rev FROM ap_feed_state WHERE slug = ? AND rev > ? ORDER BY rev ASC LIMIT ?",
    ) else {
        return Vec::new();
    };
    st.query_map(params![slug, r, lim], |row| {
        Ok(FeedChange {
            object_uri: row.get(0)?,
            kind: row.get(1)?,
            rev: row.get(2)?,
        })
    })
    .map(|rs| rs.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

/// `papFeedVisibilityChanged(slug, cursor)` uit `PapAccounts.js`.
pub fn pap_feed_visibility_changed(conn: &Connection, pap: bool, slug: &str, cursor: &str) -> bool {
    if !pap {
        return false;
    }
    let rev = cursor.trim().parse::<i64>().unwrap_or(0);
    conn.query_row(
        "SELECT 1 FROM ap_feed_state WHERE slug = ? AND object_uri = 'pap:account-visibility' AND rev > ?",
        params![slug, rev],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn conversation_union(pap: bool) -> String {
    let m_when = iso_sql("COALESCE(m.published, m.created_at)");
    let o_when = iso_sql("o.created_at");
    let vis = sites::pap_message_visible(pap, "m", "direct");
    format!(
        "SELECT COALESCE(NULLIF(m.conv, ''), m.actor_uri) AS other, {m_when} AS stamp, 'in' AS direction, m.object_uri AS ref
           FROM ap_mentions m
          WHERE m.slug = :slug AND m.actor_uri IS NOT NULL AND m.actor_uri <> '' AND {vis}
         UNION ALL
         SELECT o.conv AS other, {o_when} AS stamp, 'out' AS direction, o.id AS ref
           FROM ap_outbox o
          WHERE o.site_slug = :slug AND o.visibility = 'direct' AND o.conv IS NOT NULL AND o.conv <> ''
         UNION ALL
         SELECT j.value AS other, {o_when} AS stamp, 'out' AS direction, o.id AS ref
           FROM ap_outbox o
           JOIN json_each(COALESCE(NULLIF(o.to_actors, ''), json_array(o.to_actor))) j
          WHERE o.site_slug = :slug AND o.visibility = 'direct'
            AND (o.conv IS NULL OR o.conv = '')
            AND j.value IS NOT NULL AND j.value <> ''"
    )
}

#[derive(Clone, Debug)]
pub struct ConvHead {
    pub other: String,
    pub stamp: String,
    pub direction: String,
    pub ref_id: String,
}

/// `conversationHeads(slug)`.
pub fn conversation_heads(conn: &Connection, pap: bool, slug: &str) -> Vec<ConvHead> {
    let u = conversation_union(pap);
    let sql = format!(
        "SELECT other, stamp, direction, ref FROM (
           SELECT *, ROW_NUMBER() OVER (PARTITION BY other ORDER BY stamp DESC, ref DESC) AS rn
             FROM ({u})
         ) WHERE rn = 1
         UNION
         SELECT other, stamp, direction, ref FROM (
           SELECT *, ROW_NUMBER() OVER (PARTITION BY other ORDER BY stamp DESC, ref DESC) AS rn
             FROM ({u}) WHERE direction = 'in'
         ) WHERE rn = 1
         ORDER BY stamp DESC, ref DESC"
    );
    let Ok(mut st) = conn.prepare(&sql) else { return Vec::new() };
    st.query_map(&[(":slug", slug)], |r| {
        Ok(ConvHead {
            other: r.get(0)?,
            stamp: r.get(1)?,
            direction: r.get(2)?,
            ref_id: r.get(3)?,
        })
    })
    .map(|rs| rs.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

pub struct ConvPage {
    pub rows: Vec<ConvHead>,
    pub more: bool,
    pub oldest: Option<String>,
}

fn split_cursor(before: Option<&str>) -> (Option<&str>, Option<&str>) {
    let Some(b) = before.filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    match b.find('|') {
        Some(sep) if sep > 0 => (Some(&b[..sep]), Some(&b[sep + 1..])),
        _ => (None, None),
    }
}

/// `conversationHistory(slug, other, { before, limit })`.
pub fn conversation_history(
    conn: &Connection,
    pap: bool,
    slug: &str,
    other: &str,
    before: Option<&str>,
    limit: Option<f64>,
) -> ConvPage {
    let n = limit.map(|l| (l.floor() as i64).clamp(1, 200)).unwrap_or(60) as usize;
    let (b_stamp, b_ref) = split_cursor(before);
    let u = conversation_union(pap);
    let sql = format!(
        "SELECT other, stamp, direction, ref FROM ({u})
          WHERE other = :other
            AND (:bStamp IS NULL OR stamp < :bStamp OR (stamp = :bStamp AND ref < :bRef))
          ORDER BY stamp DESC, ref DESC LIMIT :n"
    );
    let Ok(mut st) = conn.prepare(&sql) else {
        return ConvPage { rows: vec![], more: false, oldest: None };
    };
    let n_plus = (n + 1) as i64;
    let rows: Vec<ConvHead> = st
        .query_map(
            rusqlite::named_params! {
                ":slug": slug,
                ":other": other,
                ":bStamp": b_stamp,
                ":bRef": b_ref,
                ":n": n_plus,
            },
            |r| {
                Ok(ConvHead {
                    other: r.get(0)?,
                    stamp: r.get(1)?,
                    direction: r.get(2)?,
                    ref_id: r.get(3)?,
                })
            },
        )
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let more = rows.len() > n;
    let page: Vec<ConvHead> = rows.into_iter().take(n).collect();
    let oldest = page.last().map(|r| format!("{}|{}", r.stamp, r.ref_id));
    ConvPage { rows: page, more, oldest }
}

/// `wholeConversations(slug)` uit `services/ap-timeline.js`: alle gesprekken van
/// begin tot eind (oudste eerst), inclusief directe reacties onder eigen berichten.
pub fn whole_conversations(conn: &Connection, pap: bool, slug: &str) -> Vec<(String, Vec<ConvHead>)> {
    let u = conversation_union(pap);
    let i_stamp = iso_sql("COALESCE(i.published, i.created_at)");
    let i_vis = sites::pap_message_visible(pap, "i", "public");
    let sql = format!(
        "SELECT other, direction, ref, stamp FROM (
           {u}
           UNION ALL
           SELECT i.actor_uri AS other, {i_stamp} AS stamp, 'in' AS direction, i.object_uri AS ref
             FROM ap_interactions i
             JOIN posts p ON p.id = i.post_id
             JOIN sites s ON s.id = p.site_id
            WHERE s.slug = :slug AND i.kind = 'reply' AND i.visibility = 'direct' AND {i_vis}
         ) ORDER BY stamp, ref"
    );
    let Ok(mut st) = conn.prepare(&sql) else { return Vec::new() };
    let Ok(rows) = st.query_map(&[(":slug", slug)], |r| {
        Ok(ConvHead {
            other: r.get(0)?,
            direction: r.get(1)?,
            ref_id: r.get(2)?,
            stamp: r.get(3)?,
        })
    }) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Vec<ConvHead>)> = Vec::new();
    let mut idx: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for r in rows.filter_map(Result::ok) {
        if let Some(&pos) = idx.get(&r.other) {
            out[pos].1.push(r);
        } else {
            idx.insert(r.other.clone(), out.len());
            out.push((r.other.clone(), vec![r]));
        }
    }
    out
}

/// `markRead(slug, objectUri)`.
pub fn mark_read(conn: &Connection, pap: bool, slug: &str, object_uri: &str) -> Option<(String, String)> {
    let u = conversation_union(pap);
    let sql = format!("SELECT other, stamp, ref FROM ({u}) WHERE ref = :ref ORDER BY stamp DESC LIMIT 1");
    let (other, stamp, ref_id): (String, String, String) = conn
        .query_row(
            &sql,
            rusqlite::named_params! { ":slug": slug, ":ref": object_uri },
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    let cursor = format!("{stamp}|{ref_id}");
    conn.execute(
        "INSERT INTO ap_read_markers (slug, other, cursor) VALUES (?,?,?)
         ON CONFLICT(slug, other) DO UPDATE SET cursor = MAX(cursor, excluded.cursor), at = CURRENT_TIMESTAMP",
        params![slug, other, cursor],
    )
    .ok()?;
    Some((other, cursor))
}

/// `unreadPerConversation(slug, { messagesAllowed, guardians })`.
pub fn unread_per_conversation(
    conn: &Connection,
    pap: bool,
    slug: &str,
    messages_allowed: bool,
    guardians: &[String],
) -> HashMap<String, (i64, bool)> {
    let u = conversation_union(pap);
    let sql = format!(
        "SELECT u.other AS other,
                COUNT(*) AS n,
                MAX(CASE WHEN m.wave = 1 THEN 1 ELSE 0 END) AS wave
           FROM ({u}) u
           LEFT JOIN ap_read_markers r ON r.slug = :slug AND r.other = u.other
           LEFT JOIN ap_mentions m ON m.slug = :slug AND m.object_uri = u.ref
          WHERE u.direction = 'in'
            AND (r.cursor IS NULL OR (u.stamp || '|' || u.ref) > r.cursor)
            AND (:open = 1 OR m.help_request = 1 OR u.other IN (SELECT value FROM json_each(:guardians)))
          GROUP BY u.other"
    );
    let g_json = js::stringify(&json!(guardians));
    let Ok(mut st) = conn.prepare(&sql) else { return HashMap::new() };
    let open_int: i64 = if messages_allowed { 1 } else { 0 };
    st.query_map(
        rusqlite::named_params! {
            ":slug": slug,
            ":open": open_int,
            ":guardians": g_json,
        },
        |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)? != 0))),
    )
    .map(|rs| rs.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

fn inbox_union(pap: bool) -> String {
    let t_when = iso_sql("COALESCE(t.published, t.created_at)");
    let m_when = iso_sql("COALESCE(m.published, m.created_at)");
    let i_when = iso_sql("COALESCE(i.published, i.created_at)");
    let o_when = iso_sql("o.created_at");
    format!(
        "SELECT 'timeline' AS leg, t.id AS ref, {t_when} AS stamp
           FROM ap_timeline t WHERE t.slug = :slug AND {}
         UNION ALL
         SELECT 'message', m.object_uri, {m_when}
           FROM ap_mentions m
          WHERE m.slug = :slug AND {}
            AND NOT EXISTS (SELECT 1 FROM ap_timeline t WHERE t.slug = m.slug AND t.id = m.object_uri)
         UNION ALL
         SELECT 'reply', i.object_uri, {i_when}
           FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
          WHERE s.slug = :slug AND i.kind = 'reply' AND {}
         UNION ALL
         SELECT 'sent', o.id, {o_when}
           FROM ap_outbox o WHERE o.site_slug = :slug",
        sites::pap_actor_visible(pap, "t.author_uri"),
        sites::pap_message_visible(pap, "m", "direct"),
        sites::pap_message_visible(pap, "i", "public"),
    )
}

#[derive(Clone, Debug)]
pub struct InboxRef {
    pub leg: String,
    pub ref_id: String,
    pub stamp: String,
}

pub struct InboxPage {
    pub rows: Vec<InboxRef>,
    pub more: bool,
    pub oldest: Option<String>,
    pub start: Option<String>,
}

/// `inboxPage(slug, { before, limit })`.
pub fn inbox_page(conn: &Connection, pap: bool, slug: &str, before: Option<&str>, limit: Option<f64>) -> InboxPage {
    let n = limit.map(|l| (l.floor() as i64).clamp(1, 200)).unwrap_or(60) as usize;
    let (b_stamp, b_ref) = split_cursor(before);
    let u = inbox_union(pap);
    let sql = format!(
        "SELECT leg, ref, stamp FROM ({u})
          WHERE (:bStamp IS NULL OR stamp < :bStamp OR (stamp = :bStamp AND ref < :bRef))
          ORDER BY stamp DESC, ref DESC LIMIT :n"
    );
    let Ok(mut st) = conn.prepare(&sql) else {
        return InboxPage { rows: vec![], more: false, oldest: None, start: None };
    };
    let n_plus = (n + 1) as i64;
    let rows: Vec<InboxRef> = st
        .query_map(
            rusqlite::named_params! {
                ":slug": slug,
                ":bStamp": b_stamp,
                ":bRef": b_ref,
                ":n": n_plus,
            },
            |r| {
                Ok(InboxRef {
                    leg: r.get(0)?,
                    ref_id: r.get(1)?,
                    stamp: r.get(2)?,
                })
            },
        )
        .map(|rs| rs.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let more = rows.len() > n;
    let page: Vec<InboxRef> = rows.into_iter().take(n).collect();
    let oldest = page.last().map(|r| format!("{}|{}", r.stamp, r.ref_id));
    InboxPage { rows: page, more, oldest, start: None }
}

/// `inboxRandomPage(slug, { limit })`.
pub fn inbox_random_page(conn: &Connection, pap: bool, slug: &str, limit: Option<f64>) -> InboxPage {
    let count_sql = format!(
        "SELECT COUNT(*) FROM ap_timeline t WHERE slug = ? AND {}",
        sites::pap_actor_visible(pap, "t.author_uri"),
    );
    let n: usize = conn.query_row(&count_sql, [slug], |r| r.get::<_, i64>(0)).unwrap_or(0).max(0) as usize;
    if n == 0 {
        return inbox_page(conn, pap, slug, None, limit);
    }
    let rnd = u64::from_le_bytes(crate::random::bytes::<8>()) as usize;
    let k = rnd % n;
    if k == 0 {
        return inbox_page(conn, pap, slug, None, limit);
    }
    let above_sql = format!(
        "SELECT id, {} AS stamp FROM ap_timeline t WHERE slug = ? AND {} ORDER BY stamp DESC, id DESC LIMIT 1 OFFSET ?",
        iso_sql("COALESCE(published, created_at)"),
        sites::pap_actor_visible(pap, "t.author_uri"),
    );
    let start = conn
        .query_row(&above_sql, params![slug, (k - 1) as i64], |r| {
            Ok(format!("{}|{}", r.get::<_, String>(1)?, r.get::<_, String>(0)?))
        })
        .optional()
        .ok()
        .flatten();
    let mut page = inbox_page(conn, pap, slug, start.as_deref(), limit);
    page.start = start;
    page
}

pub struct LikedPage {
    pub rows: Vec<String>,
    pub more: bool,
    pub oldest: Option<i64>,
}

/// `likedPage(slug, { before, limit })`.
pub fn liked_page(conn: &Connection, slug: &str, before: Option<&str>, limit: Option<f64>) -> LikedPage {
    let n = limit.map(|l| (l.floor() as i64).clamp(1, 100)).unwrap_or(30) as usize;
    let cursor = before.and_then(|b| b.trim().parse::<i64>().ok());
    let sql = if cursor.is_some() {
        "SELECT rowid AS rid, target_uri FROM ap_my_reactions WHERE site_slug = ? AND kind = 'like' AND rowid < ? ORDER BY rowid DESC LIMIT ?"
    } else {
        "SELECT rowid AS rid, target_uri FROM ap_my_reactions WHERE site_slug = ? AND kind = 'like' ORDER BY rowid DESC LIMIT ?"
    };
    let n_plus = (n + 1) as i64;
    let rows: Vec<(i64, String)> = match conn.prepare(sql) {
        Ok(mut st) => {
            if let Some(c) = cursor {
                st.query_map(params![slug, c, n_plus], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|rs| rs.filter_map(Result::ok).collect())
                    .unwrap_or_default()
            } else {
                st.query_map(params![slug, n_plus], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|rs| rs.filter_map(Result::ok).collect())
                    .unwrap_or_default()
            }
        }
        Err(_) => Vec::new(),
    };
    let more = rows.len() > n;
    let sliced: Vec<(i64, String)> = rows.into_iter().take(n).collect();
    let oldest = if more { sliced.last().map(|(id, _)| *id) } else { None };
    LikedPage {
        rows: sliced.into_iter().map(|(_, u)| u).collect(),
        more,
        oldest,
    }
}

/// `likedLocalNote(base, slug, uri)`.
pub fn liked_local_note(conn: &Connection, base: &str, pap: bool, slug: &str, uri: &str) -> Option<Value> {
    if ascii_origin(uri) != ascii_origin(base) {
        return None;
    }
    let pid = post_id_from_note_url(uri, base)?;
    if let Ok(Some(row)) = conn
        .query_row("SELECT * FROM ap_outbox WHERE id = ?", [&pid], JsRow::from_row)
        .optional()
    {
        let me = actor_id(base, slug);
        if row.str("site_slug").as_deref() == Some(slug) || may_read_sent_note(conn, &row, Some(&me)) {
            return get_outbox_note(conn, base, pap, &pid);
        }
        return None;
    }
    let post = conn
        .query_row("SELECT * FROM posts WHERE id = ? AND status = 'published'", [&pid], JsRow::from_row)
        .optional()
        .ok()
        .flatten()?;
    let site_id = post.str("site_id").unwrap_or_default();
    let site = conn
        .query_row("SELECT * FROM sites WHERE id = ?", [&site_id], JsRow::from_row)
        .optional()
        .ok()
        .flatten()?;
    let author_slug = site.str("slug").unwrap_or_default();
    if sites::pap_site_suspended(conn, pap, &author_slug).unwrap_or(false) {
        return None;
    }
    let me = actor_id(base, slug);
    if !may_read_note(conn, Some(&site), &post, Some(&me)) {
        return None;
    }
    let env = NoteEnv::new(base, pap);
    build_note(conn, &env, &site, &post).ok()
}

/// `isoStamp(v)` uit `ap-timeline.js`: SQLite-stempels zonder zone als UTC.
pub fn iso_stamp(v: &rusqlite::types::Value) -> Option<String> {
    let s = match v {
        rusqlite::types::Value::Null => return None,
        rusqlite::types::Value::Text(t) => t.clone(),
        rusqlite::types::Value::Integer(i) => i.to_string(),
        rusqlite::types::Value::Real(f) => f.to_string(),
        rusqlite::types::Value::Blob(_) => return None,
    };
    if s.is_empty() {
        return None;
    }
    js::db_date_parse(&s).and_then(js::iso)
}

/// `timelineAttachments(mediaJson)`.
pub fn timeline_attachments(media_json: Option<&str>) -> Option<Value> {
    let raw = media_json.filter(|s| !s.is_empty())?;
    let list: Vec<Value> = serde_json::from_str(raw).ok()?;
    let rows: Vec<Value> = list
        .into_iter()
        .filter(|m| m.is_object() && (is_truthy(&m["url"]) || is_truthy(&m["mixtape"])))
        .map(|m| {
            if is_truthy(&m["mixtape"]) {
                return m["mixtape"].clone();
            }
            let mut a = Map::new();
            a.insert("type".into(), json!("Document"));
            if let Some(t) = m.get("type").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                a.insert("mediaType".into(), json!(t));
            }
            a.insert("url".into(), m["url"].clone());
            if let Some(name) = m.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                a.insert("name".into(), json!(name));
            }
            if let Some(poster) = m.get("poster").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                a.insert("icon".into(), json!({ "type": "Image", "url": poster }));
            }
            Value::Object(a)
        })
        .collect();
    (!rows.is_empty()).then_some(Value::Array(rows))
}

/// `gateAttachments(atts, { images, audio, video })`.
pub fn gate_attachments(atts: Option<Value>, images: bool, audio: bool, video: bool) -> Option<Value> {
    let atts = atts?;
    let was_array = atts.is_array();
    let list = match atts {
        Value::Array(a) => a,
        other => vec![other],
    };
    let out: Vec<Value> = list
        .into_iter()
        .filter(|a| {
            let mt = a.get("mediaType").and_then(Value::as_str).unwrap_or("");
            let ty = a.get("type").and_then(Value::as_str).unwrap_or("");
            if !images && mt.starts_with("image/") {
                return false;
            }
            if !audio && (mt.starts_with("audio/") || ty == "Audio" || ty == "Mixtape") {
                return false;
            }
            if !video && (mt.starts_with("video/") || ty == "Video") {
                return false;
            }
            true
        })
        .map(|mut a| {
            if !images
                && a.get("type").and_then(Value::as_str) == Some("Mixtape")
                && let Some(m) = a.as_object_mut()
            {
                m.remove("image");
                m.remove("icon");
                if let Some(Value::Array(items)) = m.get_mut("orderedItems") {
                    for track in items {
                        if let Some(tm) = track.as_object_mut() {
                            tm.remove("image");
                            tm.remove("icon");
                        }
                    }
                }
            }
            a
        })
        .collect();
    if was_array {
        (!out.is_empty()).then_some(Value::Array(out))
    } else {
        out.into_iter().next()
    }
}

/// `stripEmojiTags(tags)`.
pub fn strip_emoji_tags(tags: Option<Value>) -> Option<Value> {
    let Value::Array(arr) = tags? else {
        return None;
    };
    let out: Vec<Value> = arr
        .into_iter()
        .filter(|t| first_type(t) != Some("Emoji"))
        .collect();
    (!out.is_empty()).then_some(Value::Array(out))
}

/// `timelineEmojis(emojiJson)`.
pub fn timeline_emojis(emoji_json: Option<&str>) -> Option<Vec<Value>> {
    let raw = emoji_json.filter(|s| !s.is_empty())?;
    let arr: Vec<Value> = serde_json::from_str(raw).ok()?;
    (!arr.is_empty()).then_some(arr)
}

/// `timelineObjectLinks(linkJson)`.
pub fn timeline_object_links(link_json: Option<&str>) -> Option<Vec<Value>> {
    let raw = link_json.filter(|s| !s.is_empty())?;
    let arr: Vec<Value> = serde_json::from_str(raw).ok()?;
    (!arr.is_empty()).then_some(arr)
}
