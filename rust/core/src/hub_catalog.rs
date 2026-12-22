//! Client en cache voor de Klonkt Hub catalogus (`src/services/HubCatalog.js`).

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use axum::http::Method;
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use regex::Regex;
use sha2::{Digest, Sha256};
use serde_json::{Map, Value, json};
use url::Url;

use crate::ap::transport::safe_fetch;
use crate::config::Config;
use crate::html_sanitize::sanitize_with;
use crate::hub_invite::hub_url;
use crate::js;

const CACHE_HIT_MS: i64 = 45_000;
const CACHE_MISS_MS: i64 = 15_000;

struct CacheEntry {
    until: i64,
    value: Value,
}

#[derive(Default)]
struct HubStore {
    responses: HashMap<String, CacheEntry>,
    items: HashMap<String, Value>,
    recent_items: HashMap<String, Value>,
    recent_tracks: HashMap<String, (Value, Value)>,
}

static STORE: LazyLock<Mutex<HubStore>> = LazyLock::new(|| Mutex::new(HubStore::default()));

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn web_url(raw: &str) -> Option<String> {
    let u = Url::parse(raw.trim()).ok()?;
    if u.scheme() == "https" && u.username().is_empty() && u.password().is_none() {
        Some(u.to_string())
    } else {
        None
    }
}

fn resolve_web_url(raw: Option<&str>, base: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(d) = web_url(trimmed) {
        return Some(d);
    }
    let b = Url::parse(base?).ok()?;
    web_url(b.join(trimmed).ok()?.as_str())
}

fn text_clip(v: Option<&Value>, limit: usize) -> String {
    v.and_then(Value::as_str)
        .map(|s| s.chars().take(limit).collect())
        .unwrap_or_default()
}

fn lookup_key(id: &str, tape: bool) -> String {
    format!("{}{id}", if tape { "tape:" } else { "post:" })
}

fn track_ref_hash(url: &str) -> String {
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let out = URL_SAFE_NO_PAD.encode(h.finalize());
    out.chars().take(12).collect()
}

fn image_compare_key(url: &str) -> String {
    static THUMB_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/thumb/\d+/").unwrap());
    let Ok(u) = Url::parse(url) else { return url.to_owned() };
    let p = THUMB_RE.replace(u.path(), "/media/");
    let q = u.query().map(|s| format!("?{s}")).unwrap_or_default();
    format!("{}{p}{q}", u.origin().ascii_serialization())
}

fn collect_images(item: &Value, base_url: Option<&str>) -> Vec<Value> {
    let mut images = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |raw: Option<&str>, name: String| {
        let Some(url) = resolve_web_url(raw, base_url) else { return };
        let key = image_compare_key(&url);
        if !seen.insert(key) {
            return;
        }
        let mut obj = Map::new();
        obj.insert("url".into(), Value::String(url));
        if !name.is_empty() {
            obj.insert("name".into(), Value::String(name.chars().take(300).collect()));
        }
        images.push(Value::Object(obj));
    };
    let alt = text_clip(item.get("image_alt").or_else(|| item.get("imageAlt")), 300);
    push(item.get("image").and_then(Value::as_str), alt);
    for key in ["images", "attachments", "attachment", "media"] {
        let Some(arr) = item.get(key).and_then(Value::as_array) else { continue };
        for entry in arr.iter().take(24) {
            if let Some(s) = entry.as_str() {
                push(Some(s), String::new());
            } else if entry.is_object() {
                let ty = entry.get("type").and_then(Value::as_str).unwrap_or("");
                let mt = entry
                    .get("mediaType")
                    .or_else(|| entry.get("mimeType"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let is_img_mt = mt.to_ascii_lowercase().starts_with("image/");
                if (!ty.is_empty() && ty != "Image") && !is_img_mt {
                    continue;
                }
                if ty.is_empty() && !mt.is_empty() && !is_img_mt {
                    continue;
                }
                let url = entry.get("url").or_else(|| entry.get("href")).and_then(Value::as_str);
                let name = entry.get("name").or_else(|| entry.get("alt")).and_then(Value::as_str).unwrap_or("");
                push(url, name.to_owned());
            }
        }
    }
    images
}

fn normalize_embed(raw: Option<&Value>) -> Option<(Value, Value)> {
    let raw = raw?;
    let kind = text_clip(raw.get("kind"), 32).to_ascii_lowercase();
    let ref_s = text_clip(raw.get("ref").or_else(|| raw.get("url")), 300);
    if kind.is_empty() || ref_s.is_empty() {
        return None;
    }
    let provider = match kind.as_str() {
        "yt" => "youtube",
        "sc" => "soundcloud",
        "sp" => "spotify",
        "am" => "applemusic",
        "tidal" => "tidal",
        "dz" => "deezer",
        "vimeo" => "vimeo",
        "peertube" => "peertube",
        other => other,
    };
    let url: Option<String> = match provider {
        "youtube" => {
            if let Some(list) = ref_s.strip_prefix("list:") {
                Some(format!("https://www.youtube.com/playlist?list={}", js::encode_uri_component(list)))
            } else {
                let vid = ref_s.split("?list=").next().unwrap_or("");
                Some(format!("https://www.youtube.com/watch?v={}", js::encode_uri_component(vid)))
            }
        }
        "soundcloud" => web_url(&ref_s),
        "spotify" => {
            let parts: Vec<&str> = ref_s.split('/').collect();
            (parts.len() == 2).then(|| {
                format!(
                    "https://open.spotify.com/{}/{}",
                    js::encode_uri_component(parts[0]),
                    js::encode_uri_component(parts[1])
                )
            })
        }
        "applemusic" => web_url(&ref_s).or_else(|| {
            static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]{2,3}/").unwrap());
            RE.is_match(&ref_s).then(|| format!("https://music.apple.com/{}", ref_s.trim_start_matches('/')))
        }),
        "tidal" => web_url(&ref_s).or_else(|| {
            static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]+/[A-Za-z0-9-]+$").unwrap());
            static PL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(track|album|playlist|video)s/").unwrap());
            RE.is_match(&ref_s).then(|| format!("https://tidal.com/{}", PL.replace(&ref_s, "$1/")))
        }),
        "deezer" => web_url(&ref_s).or_else(|| {
            static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]+/\d+$").unwrap());
            RE.is_match(&ref_s).then(|| format!("https://www.deezer.com/{}", ref_s.trim_start_matches('/')))
        }),
        "vimeo" => {
            let digits: String = ref_s.chars().filter(|c| c.is_ascii_digit()).collect();
            Some(format!("https://vimeo.com/{}", js::encode_uri_component(&digits)))
        }
        _ => web_url(&ref_s),
    };
    let norm_ref = if provider == "spotify" && ref_s.contains('/') {
        format!("spotify:{}", ref_s.replace('/', ":"))
    } else {
        ref_s.clone()
    };
    Some((
        json!({ "provider": provider, "kind": kind, "ref": norm_ref, "url": url }),
        json!({ "kind": text_clip(raw.get("kind"), 32), "ref": text_clip(raw.get("ref"), 300) }),
    ))
}

fn track_seconds(raw: Option<&Value>) -> Option<f64> {
    static NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(?:\.\d+)?$").unwrap());
    static ISO_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^PT(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?$").unwrap());
    let v = raw?;
    if let Some(n) = v.as_f64() {
        return (n.is_finite() && n > 0.0).then_some(n);
    }
    let s = js::to_js_string(v);
    let t = s.trim();
    if NUM_RE.is_match(t) {
        return t.parse::<f64>().ok().filter(|&n| n > 0.0);
    }
    let c = ISO_RE.captures(t)?;
    if c.get(1).is_none() && c.get(2).is_none() && c.get(3).is_none() {
        return None;
    }
    let h: f64 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let s: f64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let total = h * 3600.0 + m * 60.0 + s;
    (total > 0.0).then_some(total)
}

fn remember_item(id: Option<&str>, mixtape: bool, stored: Value, from_recent: bool) {
    let Some(id) = id.filter(|s| !s.is_empty()) else { return };
    let has_tracks = stored.get("tracks").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let has_embed = stored.get("rawEmbed").is_some_and(|v| !v.is_null());
    if !has_tracks && !has_embed && !mixtape {
        return;
    }
    let mut store = STORE.lock().unwrap();
    let key = lookup_key(id, mixtape);
    if from_recent {
        if store.recent_items.len() >= 200 {
            if let Some(first) = store.recent_items.keys().next().cloned() {
                store.recent_items.remove(&first);
            }
        }
        if let Some(tracks) = stored.get("tracks").and_then(Value::as_array) {
            for tr in tracks {
                if let Some(rr) = tr.get("recentRef").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    if store.recent_tracks.len() >= 300 {
                        if let Some(first) = store.recent_tracks.keys().next().cloned() {
                            store.recent_tracks.remove(&first);
                        }
                    }
                    store.recent_tracks.insert(format!("{id}|{rr}"), (stored.clone(), tr.clone()));
                }
            }
        }
        store.recent_items.insert(key, stored);
    } else {
        if store.items.len() >= 500 {
            if let Some(first) = store.items.keys().next().cloned() {
                store.items.remove(&first);
            }
        }
        store.items.insert(key, stored);
    }
}

fn map_media_item(item: &Value, from_recent: bool) -> Value {
    let id = item.get("id").and_then(Value::as_str).and_then(web_url);
    let title = text_clip(item.get("title"), 300);
    let mixtape = item.get("mixtape") == Some(&Value::Bool(true));
    let mut tracks = Vec::new();
    if let Some(arr) = item.get("tracks").and_then(Value::as_array) {
        for (index, tr) in arr.iter().take(100).enumerate() {
            let Some(url) = tr.get("url").and_then(Value::as_str).and_then(web_url) else { continue };
            let ty = text_clip(tr.get("type"), 80);
            let is_video = ty.to_ascii_lowercase().starts_with("video/");
            let duration = track_seconds(tr.get("duration"));
            let recent_ref = if from_recent && !mixtape { track_ref_hash(&url) } else { String::new() };
            let tr_title = {
                let s = text_clip(tr.get("title"), 300);
                if s.is_empty() { title.clone() } else { s }
            };
            let mut tm = Map::new();
            tm.insert("title".into(), json!(tr_title));
            tm.insert("artist".into(), json!(text_clip(tr.get("artist"), 300)));
            tm.insert("type".into(), json!(ty));
            tm.insert("isVideo".into(), json!(is_video));
            tm.insert("url".into(), json!(url));
            tm.insert("index".into(), json!(index));
            if let Some(d) = duration {
                tm.insert("duration".into(), json!(d));
            }
            if !recent_ref.is_empty() {
                tm.insert("recentRef".into(), json!(recent_ref));
            }
            tracks.push(Value::Object(tm));
        }
    }
    let embed_pair = normalize_embed(item.get("embed"));
    let embed_val = embed_pair.as_ref().map(|(e, _)| e.clone()).unwrap_or(Value::Null);
    let raw_embed = embed_pair.map(|(_, r)| r).unwrap_or(Value::Null);
    let page_url = item.get("url").and_then(Value::as_str).and_then(web_url).or_else(|| id.clone());
    let images = collect_images(item, page_url.as_deref());
    let image = images.first().and_then(|v| v.get("url")).cloned().unwrap_or(Value::Null);
    let content_raw = text_clip(item.get("content"), 15_000);
    let content = sanitize_with(&content_raw, false, true);
    let author = json!({
        "name": text_clip(item.pointer("/author/name"), 300),
        "url": item.pointer("/author/url").and_then(Value::as_str).and_then(web_url),
        "icon": item.pointer("/author/icon").and_then(Value::as_str).and_then(web_url),
    });
    let play_count = item.get("play_count").and_then(Value::as_i64).unwrap_or(0);
    let mapped = json!({
        "id": id,
        "title": title,
        "tracks": tracks,
        "embed": embed_val,
        "image": image,
        "images": images,
        "url": page_url,
        "date": text_clip(item.get("date"), 80),
        "album": text_clip(item.get("album"), 300),
        "playCount": play_count,
        "warning": text_clip(item.get("warning"), 300),
        "sensitive": item.get("sensitive") == Some(&Value::Bool(true)),
        "mixtape": mixtape,
        "author": author,
        "content": content,
    });
    let mut stored = mapped.clone();
    if let Some(o) = stored.as_object_mut() {
        o.insert("rawEmbed".into(), raw_embed);
    }
    remember_item(id.as_deref(), mixtape, stored, from_recent);
    mapped
}

async fn fetch_json(cfg: &Config, url: &str) -> Option<Value> {
    let headers = vec![(ACCEPT.to_string(), "application/json".to_owned())];
    let resp = safe_fetch(cfg, Method::GET, url, headers, None).await.ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    let ct = resp.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !ct.contains("application/json") {
        return None;
    }
    serde_json::from_slice(&resp.body).ok()
}

fn cache_get(key: &str) -> Option<Value> {
    let store = STORE.lock().unwrap();
    let e = store.responses.get(key)?;
    (e.until > now_ms()).then(|| e.value.clone())
}

fn cache_set(key: String, value: Value) {
    let ttl = if value.is_null() { CACHE_MISS_MS } else { CACHE_HIT_MS };
    let mut store = STORE.lock().unwrap();
    if store.responses.len() >= 300 {
        if let Some(first) = store.responses.keys().next().cloned() {
            store.responses.remove(&first);
        }
    }
    store.responses.insert(key, CacheEntry { until: now_ms() + ttl, value });
}

pub fn invalidate_hub_recent_plays(cfg: &Config) {
    let key = format!("recent|{}", hub_url(cfg));
    STORE.lock().unwrap().responses.remove(&key);
}

pub async fn hub_news(cfg: &Config, before: &str) -> Option<Value> {
    let base = hub_url(cfg);
    let key = format!("outbox|{base}|{before}");
    if let Some(v) = cache_get(&key) {
        return (!v.is_null()).then_some(v);
    }
    let mut url = format!("{base}/api/outbox");
    if !before.is_empty() {
        url.push_str(&format!("?before={}", js::encode_uri_component(before)));
    }
    let out = match fetch_json(cfg, &url).await {
        Some(data) => {
            if let Some(arr) = data.get("items").and_then(Value::as_array) {
                let items: Vec<Value> = arr.iter().take(20).filter(|i| i.is_object()).map(|i| map_media_item(i, false)).collect();
                json!({ "before": text_clip(data.get("before"), 160), "items": items })
            } else {
                Value::Null
            }
        }
        None => Value::Null,
    };
    cache_set(key, out.clone());
    (!out.is_null()).then_some(out)
}

pub async fn hub_channels(cfg: &Config, offset: usize, seed: &str, q: &str, fresh: bool) -> Option<Value> {
    let base = hub_url(cfg);
    let key = format!("channels|{base}|{offset}|{seed}|{q}");
    if fresh {
        STORE.lock().unwrap().responses.remove(&key);
    } else if let Some(v) = cache_get(&key) {
        return (!v.is_null()).then_some(v);
    }
    let qs = {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        if offset > 0 {
            ser.append_pair("offset", &offset.to_string());
        }
        if !seed.is_empty() {
            ser.append_pair("seed", seed);
        }
        if !q.is_empty() {
            ser.append_pair("q", q);
        }
        ser.finish()
    };
    let url = if qs.is_empty() { format!("{base}/api/channels") } else { format!("{base}/api/channels?{qs}") };
    let out = match fetch_json(cfg, &url).await {
        Some(data) => {
            if let Some(arr) = data.get("channels").and_then(Value::as_array) {
                let channels: Vec<Value> = arr
                    .iter()
                    .take(50)
                    .filter(|c| c.is_object())
                    .filter_map(|c| {
                        let actor = c.get("actor").and_then(Value::as_str).and_then(web_url)?;
                        let domain = text_clip(c.get("domain"), 300);
                        let name = {
                            let n = text_clip(c.get("name"), 300);
                            if n.is_empty() { domain.clone() } else { n }
                        };
                        Some(json!({
                            "actor": actor,
                            "name": name,
                            "handle": text_clip(c.get("handle"), 300),
                            "domain": domain,
                            "icon": c.get("icon").and_then(Value::as_str).and_then(web_url),
                            "track_count": c.get("track_count").and_then(Value::as_i64).unwrap_or(0),
                            "verified": c.get("verified").is_some_and(crate::ap::is_truthy),
                            "detached": c.get("detached").is_some_and(crate::ap::is_truthy),
                        }))
                    })
                    .collect();
                json!({
                    "total": data.get("total").and_then(Value::as_i64).unwrap_or(0),
                    "offset": data.get("offset").and_then(Value::as_i64).unwrap_or(0),
                    "seed": text_clip(data.get("seed"), 16),
                    "channels": channels,
                })
            } else {
                Value::Null
            }
        }
        None => Value::Null,
    };
    cache_set(key, out.clone());
    (!out.is_null()).then_some(out)
}

/// Zoek de exacte actor in de publieke Hub-catalogus, zoals `lookupHubChannel` in Node.
pub async fn lookup_hub_channel(cfg: &Config, actor_url: &str, query: &str, fresh: bool) -> Option<Value> {
    let target = web_url(actor_url)?;
    let host = if query.is_empty() {
        Url::parse(&target).ok()?.host_str()?.to_owned()
    } else {
        query.to_owned()
    };
    let data = hub_channels(cfg, 0, "", &host, fresh).await?;
    data.get("channels")
        .and_then(Value::as_array)?
        .iter()
        .find(|c| c.get("actor").and_then(Value::as_str) == Some(target.as_str()))
        .cloned()
}

pub async fn hub_channel(cfg: &Config, actor: &str, before: &str) -> Option<Value> {
    let actor_url = web_url(actor)?;
    let base = hub_url(cfg);
    let key = format!("channel|{base}|{actor_url}|{before}");
    if let Some(v) = cache_get(&key) {
        return (!v.is_null()).then_some(v);
    }
    let mut url = format!("{base}/api/channel?actor={}", js::encode_uri_component(&actor_url));
    if !before.is_empty() {
        url.push_str(&format!("&before={}", js::encode_uri_component(before)));
    }
    let out = match fetch_json(cfg, &url).await {
        Some(data) => {
            if let Some(arr) = data.get("items").and_then(Value::as_array) {
                let ch_path = data
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| s.starts_with('/'))
                    .and_then(|p| web_url(&format!("{base}{p}")));
                let channel = json!({
                    "actor": data.get("actor").and_then(Value::as_str).and_then(web_url).unwrap_or_else(|| actor_url.clone()),
                    "name": text_clip(data.get("name"), 300),
                    "handle": text_clip(data.get("handle"), 300),
                    "icon": data.get("icon").and_then(Value::as_str).and_then(web_url),
                    "verified": data.get("verified").is_some_and(crate::ap::is_truthy),
                    "url": ch_path,
                });
                let items: Vec<Value> = arr
                    .iter()
                    .take(20)
                    .filter(|i| i.is_object())
                    .map(|i| {
                        let mut mapped = map_media_item(i, false);
                        if mapped.pointer("/author/name").and_then(Value::as_str).unwrap_or("").is_empty()
                            && let Some(o) = mapped.as_object_mut()
                        {
                            o.insert(
                                "author".into(),
                                json!({
                                    "name": channel["name"],
                                    "url": channel["actor"],
                                    "icon": channel["icon"],
                                }),
                            );
                        }
                        mapped
                    })
                    .collect();
                json!({ "channel": channel, "before": text_clip(data.get("before"), 160), "items": items })
            } else {
                Value::Null
            }
        }
        None => Value::Null,
    };
    cache_set(key, out.clone());
    (!out.is_null()).then_some(out)
}

pub async fn hub_recent_plays(cfg: &Config, fresh: bool) -> Option<Value> {
    let base = hub_url(cfg);
    let key = format!("recent|{base}");
    if fresh {
        STORE.lock().unwrap().responses.remove(&key);
    } else if let Some(v) = cache_get(&key) {
        return (!v.is_null()).then_some(v);
    }
    let out = match fetch_json(cfg, &format!("{base}/api/recent-plays")).await {
        Some(data) => {
            if let Some(arr) = data.get("items").and_then(Value::as_array) {
                let items: Vec<Value> = arr.iter().take(12).filter(|i| i.is_object()).map(|i| map_media_item(i, true)).collect();
                json!({ "items": items })
            } else {
                Value::Null
            }
        }
        None => Value::Null,
    };
    cache_set(key, out.clone());
    (!out.is_null()).then_some(out)
}

fn find_entries(id: &str, preferred_tape: Option<bool>, include_recent: bool) -> Vec<Value> {
    let keys = if preferred_tape == Some(true) {
        [lookup_key(id, true), lookup_key(id, false)]
    } else {
        [lookup_key(id, false), lookup_key(id, true)]
    };
    let store = STORE.lock().unwrap();
    let mut out = Vec::new();
    for k in &keys {
        if let Some(e) = store.items.get(k) {
            out.push(e.clone());
        }
    }
    if include_recent {
        for k in &keys {
            if let Some(e) = store.recent_items.get(k) {
                out.push(e.clone());
            }
        }
    }
    out
}

fn has_preferred(id: &str, preferred_tape: Option<bool>) -> bool {
    let store = STORE.lock().unwrap();
    match preferred_tape {
        None => store.items.contains_key(&lookup_key(id, false)) || store.items.contains_key(&lookup_key(id, true)),
        Some(t) => {
            let k = lookup_key(id, t);
            store.items.contains_key(&k) || store.recent_items.contains_key(&k)
        }
    }
}

async fn lookup_entries(cfg: &Config, post_id: &str, before: &str, actor: &str, preferred_tape: Option<bool>) -> Vec<Value> {
    let Some(id) = web_url(post_id) else { return Vec::new() };
    let mut entries = find_entries(&id, preferred_tape, true);
    if entries.is_empty() || (preferred_tape.is_some() && !has_preferred(&id, preferred_tape)) {
        if !actor.is_empty() {
            let _ = hub_channel(cfg, actor, before).await;
        } else {
            let _ = hub_news(cfg, before).await;
        }
        entries = find_entries(&id, preferred_tape, true);
    }
    if entries.is_empty() || (preferred_tape.is_some() && !has_preferred(&id, preferred_tape)) {
        let _ = hub_recent_plays(cfg, false).await;
        entries = find_entries(&id, preferred_tape, true);
    }
    entries
}

pub async fn hub_post_item(cfg: &Config, post_id: &str, actor: &str, before: &str) -> Option<(Value, Option<Value>)> {
    let id = web_url(post_id)?;
    let entries = lookup_entries(cfg, &id, before, actor, None).await;
    let mut item = entries.into_iter().next();
    if item.is_none() && !actor.is_empty() {
        let _ = hub_news(cfg, before).await;
        item = find_entries(&id, None, true).into_iter().next();
    }
    let mut item = item?;
    let mut ch_actor = web_url(actor).or_else(|| item.pointer("/author/url").and_then(Value::as_str).and_then(web_url));
    if ch_actor.is_none()
        && let Ok(u) = Url::parse(&id)
        && let Some(host) = u.host_str()
    {
        let hlow = host.to_ascii_lowercase();
        if let Some(ch_list) = hub_channels(cfg, 0, "", &hlow, false).await
            && let Some(arr) = ch_list.get("channels").and_then(Value::as_array)
        {
            ch_actor = arr
                .iter()
                .find(|c| c.get("domain").and_then(Value::as_str).is_some_and(|d| d.to_ascii_lowercase() == hlow))
                .and_then(|c| c.get("actor").and_then(Value::as_str).map(str::to_owned));
        }
    }
    let mut channel = None;
    if let Some(ca) = ch_actor
        && let Some(ch_data) = hub_channel(cfg, &ca, "").await
    {
        channel = ch_data.get("channel").cloned();
        if let Some(full) = ch_data
            .get("items")
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id.as_str())))
            .cloned()
        {
            item = full;
        }
    }
    Some((item, channel))
}

pub async fn resolve_hub_track(cfg: &Config, post_id: &str, index: usize, before: &str, actor: &str, recent_ref: &str) -> Option<Value> {
    if index >= 100 {
        return None;
    }
    let id = web_url(post_id)?;
    if !recent_ref.is_empty() {
        let key = format!("{id}|{recent_ref}");
        let hit = STORE.lock().unwrap().recent_tracks.get(&key).map(|(_, tr)| tr.clone());
        if let Some(t) = hit {
            return Some(t);
        }
        let _ = hub_recent_plays(cfg, false).await;
        if let Some((_, tr)) = STORE.lock().unwrap().recent_tracks.get(&key).cloned() {
            return Some(tr);
        }
    }
    let pick = |entries: &[Value]| -> Option<Value> {
        for e in entries {
            if let Some(arr) = e.get("tracks").and_then(Value::as_array)
                && let Some(tr) = arr.iter().find(|t| t.get("index").and_then(Value::as_u64) == Some(index as u64))
            {
                return Some(tr.clone());
            }
        }
        None
    };
    if let Some(t) = pick(&find_entries(&id, None, false)) {
        return Some(t);
    }
    if !actor.is_empty() {
        let _ = hub_channel(cfg, actor, before).await;
    } else {
        let _ = hub_news(cfg, before).await;
    }
    if let Some(t) = pick(&find_entries(&id, None, false)) {
        return Some(t);
    }
    if let Some(t) = pick(&find_entries(&id, None, true)) {
        return Some(t);
    }
    let _ = hub_recent_plays(cfg, false).await;
    pick(&find_entries(&id, None, true))
}

pub async fn resolve_hub_play_ref(
    cfg: &Config,
    post_id: &str,
    track_index: usize,
    before: &str,
    actor: &str,
    tape: Option<bool>,
    recent_ref: &str,
) -> Option<String> {
    if track_index >= 100 {
        return None;
    }
    let id = web_url(post_id)?;
    if !recent_ref.is_empty() && tape != Some(true) {
        let key = format!("{id}|{recent_ref}");
        let hit = STORE.lock().unwrap().recent_tracks.get(&key).map(|(_, tr)| tr.clone());
        let tr = match hit {
            Some(t) => Some(t),
            None => {
                let _ = hub_recent_plays(cfg, false).await;
                STORE.lock().unwrap().recent_tracks.get(&key).map(|(_, tr)| tr.clone())
            }
        };
        if let Some(u) = tr.and_then(|t| t.get("url").and_then(Value::as_str).map(str::to_owned)) {
            return Some(format!("audio:{u}"));
        }
    }
    let entries = lookup_entries(cfg, &id, before, actor, tape).await;
    let matching = match tape {
        None => entries.first(),
        Some(t) => entries.iter().find(|e| e.get("mixtape").and_then(Value::as_bool) == Some(t)).or_else(|| entries.first()),
    }?;
    if matching.get("mixtape") == Some(&Value::Bool(true)) {
        return matching.get("id").and_then(Value::as_str).map(|s| format!("tape:{s}"));
    }
    if let Some(arr) = matching.get("tracks").and_then(Value::as_array)
        && let Some(u) = arr
            .iter()
            .find(|t| t.get("index").and_then(Value::as_u64) == Some(track_index as u64))
            .and_then(|t| t.get("url").and_then(Value::as_str))
    {
        return Some(format!("audio:{u}"));
    }
    let kind = matching.pointer("/rawEmbed/kind").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let r = matching.pointer("/rawEmbed/ref").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    Some(format!("embed:{kind}:{r}"))
}
