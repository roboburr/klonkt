//! Kaarten, oEmbed/OpenGraph, citaten en backfill voor inkomende ActivityPub-berichten
//! (`services/EmbedResolver.js` en `fetchNoteAP`/`resolveCard`/`resolveQuote`/`resolveExternalEmbed`/
//! `backfillNewFollower`/`backfillFromOutbox` in `ActivityPubService.js`).

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::http::Method;
use axum::http::header::{ACCEPT, CONTENT_LENGTH, USER_AGENT};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};
use url::Url;

use super::actor_id;
use super::delivery::deliver;
use super::note::NoteEnv;
use super::outbox::build_create;
use super::polls::parse_poll;
use super::signers::{MAX_SIGNERS, acting_as, signer_in_audience};
use super::timeline::{
    actor_info, actor_uri_of, content_warning, extract_emoji_tags, extract_link_json, media_from_note, note_visibility,
    quote_href_of, safe_url, safe_url_str, store_author_emoji, tl_insert,
};
use super::transport::{ap_get_json, asks_for_signature, fetch_actor, safe_fetch, signed_get_json};
use crate::state::FederationState;
use crate::config::Config;
use crate::embed::detect_provider;
use crate::html_sanitize::{escape_html, sanitize, to_plain_text};
use crate::http::request::url_host;
use crate::row::JsRow;
use crate::{js, sites};

const MAX_JSON: usize = 512_000;
const MAX_HEAD: usize = 1_048_576;
const UA: &str = "Mozilla/5.0 (compatible; Klonkt/1.0; +https://klonkt.com)";
const REGISTRY_URL: &str = "https://oembed.com/providers.json";
const REGISTRY_TTL: Duration = Duration::from_secs(24 * 60 * 60);

struct CachedRegistry {
    at: Instant,
    data: Value,
}

static REGISTRY_CACHE: LazyLock<Mutex<Option<CachedRegistry>>> = LazyLock::new(|| Mutex::new(None));

fn decode_entities_basic(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'")
}

/// `findOEmbedEndpoint(html)`.
pub fn find_oembed_endpoint(html: &str) -> Option<String> {
    static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<link\b[^>]*>").unwrap());
    static TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\btype\s*=\s*["']([^"']+)["']"#).unwrap());
    static REL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\brel\s*=\s*["']([^"']+)["']"#).unwrap());
    static HREF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bhref\s*=\s*["']([^"']+)["']"#).unwrap());
    static OEMBED_TYPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)application/(json|xml)\+oembed").unwrap());

    for m in LINK_RE.find_iter(html) {
        let tag = m.as_str();
        let ty = TYPE_RE.captures(tag).map(|c| c[1].to_owned()).unwrap_or_default();
        if !OEMBED_TYPE.is_match(&ty) {
            continue;
        }
        let rel = REL_RE.captures(tag).map(|c| c[1].to_owned()).unwrap_or_default();
        if !rel.is_empty() && !rel.to_ascii_lowercase().contains("alternate") {
            continue;
        }
        let href = HREF_RE.captures(tag).map(|c| c[1].to_owned());
        if let Some(h) = href
            && !h.is_empty()
            && ty.to_ascii_lowercase().contains("json")
        {
            return Some(decode_entities_basic(&h));
        }
    }
    None
}

/// `findOpenGraph(html)`.
pub fn find_open_graph(html: &str) -> Option<(Option<String>, Option<String>, Option<String>)> {
    static META_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<meta\b[^>]*>").unwrap());
    static KEY_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\b(?:property|name)\s*=\s*["']([^"']+)["']"#).unwrap());
    static CONTENT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)\bcontent\s*=\s*["']([^"']*)["']"#).unwrap());

    let mut og_image = None;
    let mut tw_image = None;
    let mut og_title = None;
    let mut tw_title = None;
    let mut og_site = None;

    for m in META_RE.find_iter(html) {
        let tag = m.as_str();
        let Some(kcap) = KEY_RE.captures(tag) else { continue };
        let key = kcap[1].to_ascii_lowercase();
        let Some(vcap) = CONTENT_RE.captures(tag) else { continue };
        let val = decode_entities_basic(&vcap[1]);
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "og:image" if og_image.is_none() => og_image = Some(val),
            "twitter:image" if tw_image.is_none() => tw_image = Some(val),
            "og:title" if og_title.is_none() => og_title = Some(val),
            "twitter:title" if tw_title.is_none() => tw_title = Some(val),
            "og:site_name" if og_site.is_none() => og_site = Some(val),
            _ => {}
        }
    }
    let image = og_image
        .or(tw_image)
        .filter(|u| u.len() >= 7 && (u[..7].eq_ignore_ascii_case("http://") || (u.len() >= 8 && u[..8].eq_ignore_ascii_case("https://"))));
    let title = og_title.or(tw_title);
    if image.is_none() && title.is_none() {
        return None;
    }
    Some((image, title, og_site))
}

fn match_provider_endpoint(url: &str, providers: &Value) -> Option<String> {
    let arr = providers.as_array()?;
    let parsed = Url::parse(url).ok()?;
    let host = url_host(&parsed);
    let host = host.strip_prefix("www.").unwrap_or(&host).to_ascii_lowercase();

    for p in arr {
        let Some(eps) = p.get("endpoints").and_then(Value::as_array) else { continue };
        for ep in eps {
            let Some(raw_t) = ep.get("url").and_then(Value::as_str) else { continue };
            let target = raw_t.replace("{format}", "json");
            let schemes = ep.get("schemes").and_then(Value::as_array);
            if let Some(sc) = schemes
                && !sc.is_empty()
            {
                for s in sc {
                    let Some(pat) = s.as_str() else { continue };
                    let re_str = format!("^{}$", regex::escape(pat).replace("\\*", ".*"));
                    if Regex::new(&format!("(?i){re_str}")).is_ok_and(|re| re.is_match(url)) {
                        return Some(target);
                    }
                }
            } else if let Some(purl) = p.get("provider_url").and_then(Value::as_str).and_then(|u| Url::parse(u).ok()) {
                let ph = url_host(&purl);
                let ph = ph.strip_prefix("www.").unwrap_or(&ph).to_ascii_lowercase();
                if !ph.is_empty() && (host == ph || host.ends_with(&format!(".{ph}"))) {
                    return Some(target);
                }
            }
        }
    }
    None
}

fn oembed_request_url(endpoint: &str, url: &str) -> String {
    let sep = if endpoint.contains('?') { '&' } else { '?' };
    format!("{endpoint}{sep}format=json&url={}", js::encode_uri_component(url))
}

fn looks_like_ap_object(doc: &Value) -> bool {
    let Some(t) = super::timeline::first_type(doc) else { return false };
    matches!(t, "Note" | "Article" | "Page" | "Video" | "Audio" | "Image" | "Question" | "Event")
        && doc.get("id").is_some_and(Value::is_string)
}

async fn safe_json_text(cfg: &Config, url: &str, accept: &str) -> Option<String> {
    let r = safe_fetch(cfg, Method::GET, url, vec![(ACCEPT.to_string(), accept.to_owned())], None)
        .await
        .ok()?;
    if !(200..300).contains(&r.status) {
        return None;
    }
    let len_hdr = r
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    if len_hdr > MAX_JSON || r.body.len() > MAX_JSON {
        return None;
    }
    String::from_utf8(r.body).ok()
}

async fn safe_head(cfg: &Config, url: &str) -> Option<String> {
    let headers = vec![
        (ACCEPT.to_string(), "text/html,application/xhtml+xml".to_owned()),
        (USER_AGENT.to_string(), UA.to_owned()),
    ];
    let r = safe_fetch(cfg, Method::GET, url, headers, None).await.ok()?;
    if !(200..300).contains(&r.status) {
        return None;
    }
    let text = String::from_utf8_lossy(&r.body);
    if text.len() > MAX_HEAD {
        let mut end = MAX_HEAD;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Some(text[..end].to_owned())
    } else {
        Some(text.into_owned())
    }
}

fn from_oembed(url: &str, o: &Value) -> Option<Value> {
    let obj = o.as_object()?;
    let media = match obj.get("thumbnail_url").filter(|v| super::is_truthy(v)) {
        Some(t) => json!([{ "url": js::to_js_string(t), "type": "image/*" }]),
        None => json!([]),
    };
    let final_url = obj
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| u.len() >= 5 && u[..5].eq_ignore_ascii_case("http"))
        .unwrap_or(url);
    let title = obj.get("title").filter(|v| super::is_truthy(v)).map(js::to_js_string);
    let aname = obj.get("author_name").filter(|v| super::is_truthy(v)).map(js::to_js_string);
    let pname = obj.get("provider_name").filter(|v| super::is_truthy(v)).map(js::to_js_string);
    let author = if aname.is_some() || pname.is_some() {
        json!({
            "name": aname.clone().or_else(|| pname.clone()),
            "handle": pname.clone(),
            "icon": Value::Null,
        })
    } else {
        Value::Null
    };
    Some(json!({
        "kind": "oembed",
        "url": final_url,
        "title": title,
        "author": author,
        "provider": pname,
        "media": media,
    }))
}

async fn resolve_oembed_registry(cfg: &Config) -> Option<Value> {
    {
        let guard = REGISTRY_CACHE.lock().ok()?;
        if let Some(c) = guard.as_ref()
            && c.at.elapsed() < REGISTRY_TTL
        {
            return Some(c.data.clone());
        }
    }
    let body = safe_json_text(cfg, REGISTRY_URL, "application/json").await;
    if let Some(b) = body
        && let Ok(parsed) = serde_json::from_str::<Value>(&b)
    {
        if let Ok(mut guard) = REGISTRY_CACHE.lock() {
            *guard = Some(CachedRegistry { at: Instant::now(), data: parsed.clone() });
        }
        return Some(parsed);
    }
    REGISTRY_CACHE.lock().ok()?.as_ref().map(|c| c.data.clone())
}

/// `firstExternalUrl(html)`.
pub fn first_external_url(html: &str) -> Option<String> {
    static A_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<a\b[^>]*href=["']([^"']+)["'][^>]*>"#).unwrap());
    static BAD_CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)mention|hashtag").unwrap());
    for cap in A_TAG.captures_iter(html) {
        let full = &cap[0];
        if BAD_CLASS.is_match(full) {
            continue;
        }
        let href = &cap[1];
        if href.len() >= 7 && (href[..7].eq_ignore_ascii_case("http://") || (href.len() >= 8 && href[..8].eq_ignore_ascii_case("https://"))) {
            return Some(href.to_owned());
        }
    }
    None
}

async fn resolve_embed(cfg: &Config, url: &str) -> Option<Value> {
    let _ = detect_provider;
    if url.len() < 7 || (!url[..7].eq_ignore_ascii_case("http://") && !(url.len() >= 8 && url[..8].eq_ignore_ascii_case("https://"))) {
        return None;
    }
    if let Some(ap_text) = safe_json_text(cfg, url, "application/activity+json, application/ld+json").await
        && let Ok(doc) = serde_json::from_str::<Value>(&ap_text)
        && looks_like_ap_object(&doc)
    {
        return Some(json!({
            "kind": "ap",
            "id": doc.get("id").and_then(Value::as_str).unwrap_or(url),
            "attributedTo": actor_uri_of(doc.get("attributedTo")),
        }));
    }
    if let Some(reg) = resolve_oembed_registry(cfg).await
        && let Some(ep) = match_provider_endpoint(url, &reg)
        && let Some(body) = safe_json_text(cfg, &oembed_request_url(&ep, url), "application/json").await
        && let Ok(o) = serde_json::from_str::<Value>(&body)
        && let Some(card) = from_oembed(url, &o)
    {
        return Some(card);
    }
    if let Some(page) = safe_head(cfg, url).await {
        if let Some(ep) = find_oembed_endpoint(&page)
            && let Some(body) = safe_json_text(cfg, &ep, "application/json").await
            && let Ok(o) = serde_json::from_str::<Value>(&body)
            && let Some(card) = from_oembed(url, &o)
        {
            return Some(card);
        }
        if let Some((image, title, site)) = find_open_graph(&page) {
            return Some(json!({
                "kind": "opengraph",
                "url": url,
                "title": title,
                "author": site.as_ref().map(|s| json!({ "name": s, "handle": Value::Null, "icon": Value::Null })),
                "provider": site,
                "media": image.map(|i| json!([{ "url": i, "type": "image/*" }])).unwrap_or_else(|| json!([])),
            }));
        }
    }
    Some(json!({ "kind": "link", "url": url, "media": [] }))
}

/// `resolveExternalEmbed(html)`.
pub async fn resolve_external_embed(cfg: &Config, html: &str) -> Option<String> {
    let first = first_external_url(html)?;
    let card = resolve_embed(cfg, &first).await?;
    let kind = card.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "ap" || kind == "link" {
        return None;
    }
    let thumb = card
        .get("media")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|m| m.get("url").is_some_and(super::is_truthy)))
        .cloned();
    let title_raw = card.get("title").and_then(Value::as_str);
    if thumb.is_none() && title_raw.is_none() {
        return None;
    }
    let plain = |v: Option<&Value>| -> Value {
        let Some(val) = v.filter(|x| super::is_truthy(x)) else {
            return Value::Null;
        };
        let t = to_plain_text(&js::to_js_string(val));
        let capped: String = t.chars().take(200).collect();
        Value::String(capped)
    };
    let author = card.get("author").and_then(Value::as_object).map(|a| {
        json!({
            "name": plain(a.get("name")),
            "handle": plain(a.get("handle")),
            "icon": a.get("icon").cloned().unwrap_or(Value::Null),
        })
    });
    Some(js::stringify(&json!({
        "url": card.get("url"),
        "kind": kind,
        "provider": plain(card.get("provider")),
        "title": plain(card.get("title")),
        "author": author,
        "media": thumb.map(|t| Value::Array(vec![t])).unwrap_or_else(|| json!([])),
    })))
}

/// `resolveQuoteByUri(url)`: haalt het geciteerde bericht op als compacte JSON-snapshot.
pub async fn resolve_quote_by_uri(state: &FederationState, base: &str, url: &str) -> Option<String> {
    let (status, doc) = ap_get_json(&state.cfg, url).await;
    if !(200..300).contains(&status) {
        return None;
    }
    let q = doc?;
    if !q.is_object() {
        return None;
    }
    let author_uri = actor_uri_of(q.get("attributedTo"));
    let ai = match author_uri.as_deref() {
        Some(au) => Some(actor_info(fetch_actor(state, base, au, &[], "quote").await.as_ref(), au)),
        None => None,
    };
    let mut emojis = serde_json::Map::new();
    if let Some(ej) = extract_emoji_tags(q.get("tag"))
        && let Ok(arr) = serde_json::from_str::<Vec<Value>>(&ej)
    {
        for e in arr {
            let u = e.get("icon").and_then(|ic| {
                ic.get("url")
                    .and_then(Value::as_str)
                    .or_else(|| ic.as_array().and_then(|a| a.first()).and_then(|x| x.get("url")).and_then(Value::as_str))
            });
            if let (Some(n), Some(url_s)) = (e.get("name").and_then(Value::as_str), u) {
                emojis.insert(n.to_owned(), Value::String(url_s.to_owned()));
            }
        }
    }
    let media = serde_json::from_str::<Value>(&media_from_note(&q)).unwrap_or_else(|_| json!([]));
    let mut snap = serde_json::Map::new();
    snap.insert(
        "url".into(),
        Value::String(
            safe_url(q.get("url").or_else(|| q.get("id")))
                .or_else(|| safe_url_str(url))
                .unwrap_or_else(|| url.to_owned()),
        ),
    );
    snap.insert(
        "author".into(),
        ai.map(|i| json!({ "name": i.name, "handle": i.handle, "icon": i.icon })).unwrap_or(Value::Null),
    );
    snap.insert("content".into(), Value::String(sanitize(q.get("content").and_then(Value::as_str).unwrap_or(""))));
    snap.insert("published".into(), q.get("published").cloned().unwrap_or(Value::Null));
    snap.insert("media".into(), media);
    if !emojis.is_empty() {
        snap.insert("emojis".into(), Value::Object(emojis));
    }
    Some(js::stringify(&Value::Object(snap)))
}

/// `resolveQuote(note)`.
pub async fn resolve_quote(state: &FederationState, base: &str, note: &Value) -> Option<String> {
    let url = quote_href_of(note)?;
    resolve_quote_by_uri(state, base, &url).await
}

/// `resolveOwnQuote(html)`: eerste externe link als quoteerbaar AP-object.
pub async fn resolve_own_quote(cfg: &Config, html: &str) -> Option<(String, Option<String>)> {
    let first = first_external_url(html)?;
    let card = resolve_embed(cfg, &first).await?;
    if card.get("kind").and_then(Value::as_str) != Some("ap") {
        return None;
    }
    let id = card.get("id").and_then(Value::as_str)?.to_owned();
    let actor = card.get("attributedTo").and_then(Value::as_str).map(str::to_owned);
    Some((id, actor))
}

/// `previewCard(url)`: `{ quoteJson, embedJson }`.
pub async fn preview_card(state: &FederationState, base: &str, url: &str) -> (Option<String>, Option<String>) {
    if url.len() < 7 || (!url[..7].eq_ignore_ascii_case("http://") && !(url.len() >= 8 && url[..8].eq_ignore_ascii_case("https://"))) {
        return (None, None);
    }
    let html = format!("<a href=\"{}\">x</a>", url.replace('"', "&quot;"));
    if let Some((q_uri, _)) = resolve_own_quote(&state.cfg, &html).await {
        let qj = resolve_quote_by_uri(state, base, &q_uri).await;
        return (qj, None);
    }
    let ej = resolve_external_embed(&state.cfg, &html).await;
    (None, ej)
}

pub enum ResolvedCard {
    Quote(String),
    Embed(String),
}

/// `resolveCard(o)`: `{ column, json }` buiten de band om op te halen.
pub async fn resolve_card(state: &FederationState, base: &str, o: &Value) -> Option<ResolvedCard> {
    if quote_href_of(o).is_some() {
        return resolve_quote(state, base, o).await.map(ResolvedCard::Quote);
    }
    let html = o.get("content").and_then(Value::as_str).unwrap_or("");
    resolve_external_embed(&state.cfg, html).await.map(ResolvedCard::Embed)
}

#[derive(Debug)]
pub enum FetchedNote {
    Gone,
    Doc(Value),
}

/// `fetchNoteAP(url, { signers, reden, eigenRij })`.
pub async fn fetch_note_ap(
    state: &FederationState,
    base: &str,
    url: &str,
    signers: &[String],
    reason: &str,
    eigen_rij: bool,
) -> Option<FetchedNote> {
    let (status, doc) = ap_get_json(&state.cfg, url).await;
    if status == 404 || status == 410 {
        return Some(FetchedNote::Gone);
    }
    if let Some(d) = doc {
        return Some(FetchedNote::Doc(d));
    }
    if !asks_for_signature(status) {
        return None;
    }
    let mut seen = Vec::new();
    for s in signers {
        if !s.is_empty() && !seen.contains(s) {
            seen.push(s.clone());
        }
    }
    seen.truncate(MAX_SIGNERS);
    for slug in seen {
        let host = Url::parse(url).ok().map_or_else(|| "?".into(), |u| url_host(&u));
        tracing::info!("[AP] ondertekend als {slug} ({reason}) -> {host}");
        let (st, signed) = acting_as(
            vec![slug.clone()],
            reason,
            signed_get_json(state, base, &slug, url),
        )
        .await;
        if st == 404 || st == 410 {
            return Some(FetchedNote::Gone);
        }
        if let Some(d) = signed {
            if !eigen_rij {
                let b = base.to_owned();
                let pap = state.cfg.pap;
                let sl = slug.clone();
                let d_cl = d.clone();
                let allowed = state
                    .db
                    .run(move |conn| Ok(signer_in_audience(conn, pap, &b, &d_cl, &sl)))
                    .await
                    .unwrap_or(false);
                if !allowed {
                    return None;
                }
            }
            return Some(FetchedNote::Doc(d));
        }
        if !asks_for_signature(st) {
            break;
        }
    }
    None
}

/// `backfillNewFollower(base, slug, inbox)`.
pub async fn backfill_new_follower(state: &FederationState, base: &str, slug: &str, inbox: &str) {
    if base.is_empty() || slug.is_empty() || inbox.is_empty() {
        return;
    }
    let slug_s = slug.to_owned();
    let base_s = base.to_owned();
    let pap = state.cfg.pap;
    let items: Option<(String, String, Vec<Value>)> = state
        .db
        .run(move |conn| {
            let site_row = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug_s], JsRow::from_row);
            let Ok(site) = site_row else { return Ok(None) };
            let sid = site.str("id").unwrap_or_default();
            let mut stmt = conn.prepare(
                "SELECT id, slug, title, excerpt, content, cover_image_url, cover_video_url, nsfw, content_warning,
                        c2s_attachments, emoji_story_json, published_at, created_at, fan_only, ap_visibility, paid, paid_min_cents
                 FROM posts WHERE site_id = ? AND status = 'published' AND (fan_only IS NULL OR fan_only = 0)
                   AND IFNULL(ap_visibility, 'public') = 'public'
                 ORDER BY strftime('%Y-%m-%dT%H:%M:%fZ', COALESCE(published_at, created_at)) DESC LIMIT 20",
            )?;
            let mut posts: Vec<JsRow> = stmt.query_map([&sid], JsRow::from_row)?.filter_map(Result::ok).collect();
            posts.reverse();
            if posts.is_empty() {
                return Ok(None);
            }
            let (_, priv_pem) = super::actor::get_or_create_keys(conn, &slug_s)?;
            let key_id = format!("{}#main-key", actor_id(&base_s, &slug_s));
            let env = NoteEnv::new(&base_s, pap);
            let mut activities = Vec::with_capacity(posts.len());
            for p in &posts {
                if let Ok(act) = build_create(conn, &env, &site, p) {
                    activities.push(act);
                }
            }
            Ok(Some((key_id, priv_pem, activities)))
        })
        .await
        .ok()
        .flatten();
    let Some((key_id, priv_pem, activities)) = items else { return };
    for act in activities {
        let _ = deliver(state, inbox, &act, &key_id, &priv_pem).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// `backfillFromOutbox(slug, actorUri, limit, { since })`.
pub async fn backfill_from_outbox(state: &FederationState, base: &str, slug: &str, actor_uri: &str, limit: usize) {
    if slug.is_empty() || actor_uri.is_empty() {
        return;
    }
    acting_as(vec![slug.to_owned()], "backfill", async {
        let Some(actor) = fetch_actor(state, base, actor_uri, &[slug.to_owned()], "backfill").await else {
            return;
        };
        let Some(outbox_url) = super::timeline::id_of(actor.get("outbox")).map(str::to_owned) else {
            return;
        };
        let (_, mut page) = signed_get_json(state, base, slug, &outbox_url).await;
        let items_of = |p: &Option<Value>| -> Vec<Value> {
            p.as_ref()
                .and_then(|v| v.get("orderedItems").or_else(|| v.get("items")))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let mut items = items_of(&page);
        if items.is_empty()
            && let Some(first_url) = page.as_ref().and_then(|p| super::timeline::id_of(p.get("first"))).map(str::to_owned)
        {
            (_, page) = signed_get_json(state, base, slug, &first_url).await;
            items = items_of(&page);
        }
        if items.is_empty() {
            return;
        }
        let ai = actor_info(Some(&actor), actor_uri);
        for it in items.into_iter().take(limit) {
            let o = match it.get("object").filter(|x| x.is_object()) {
                Some(inner) => inner,
                None => &it,
            };
            let Some(oid) = o.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
            let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
            if !ty.is_empty() && !matches!(ty, "Note" | "Article" | "Question") {
                continue;
            }
            if o.get("inReplyTo").is_some_and(super::is_truthy) {
                continue;
            }
            if let Some(auth) = actor_uri_of(o.get("attributedTo"))
                && auth != actor_uri
            {
                continue;
            }
            let html = sanitize(o.get("content").and_then(Value::as_str).unwrap_or(""));
            let media = media_from_note(o);
            let poll = parse_poll(o);
            let cw = content_warning(o);
            let vis = note_visibility(o);
            let nsfw = o.get("sensitive").is_some_and(super::is_truthy);
            let pub_s = o.get("published").and_then(Value::as_str).map(str::to_owned);
            let url_s = o.get("url").and_then(Value::as_str).map(str::to_owned);
            let ej = extract_emoji_tags(o.get("tag"));
            let lj = extract_link_json(o);
            let qj = if quote_href_of(o).is_some() {
                resolve_quote(state, base, o).await
            } else {
                None
            };

            let oid_s = oid.to_owned();
            let slug_s = slug.to_owned();
            let au_s = actor_uri.to_owned();
            let ai_c = ai.clone();
            let _ = state
                .db
                .run(move |conn| {
                    tl_insert(
                        conn,
                        &oid_s,
                        &slug_s,
                        &au_s,
                        &ai_c,
                        &html,
                        url_s.as_deref(),
                        pub_s.as_deref(),
                        &media,
                        nsfw,
                        cw.as_deref(),
                        vis,
                    );
                    if let Some(ref e) = ej {
                        let _ = conn.execute("UPDATE ap_timeline SET emoji_json = ? WHERE id = ? AND slug = ?", rusqlite::params![e, oid_s, slug_s]);
                    }
                    store_author_emoji(conn, &oid_s, &slug_s, &ai_c);
                    if let Some(ref l) = lj {
                        let _ = conn.execute("UPDATE ap_timeline SET link_json = ? WHERE id = ? AND slug = ?", rusqlite::params![l, oid_s, slug_s]);
                    }
                    if let Some(ref q) = qj {
                        let _ = conn.execute("UPDATE ap_timeline SET quote_json = ? WHERE id = ? AND slug = ?", rusqlite::params![q, oid_s, slug_s]);
                    }
                    if let Some(p) = poll {
                        let pj = js::stringify(&p);
                        let _ = conn.execute(
                            "UPDATE ap_timeline SET poll_json = COALESCE(poll_json, ?) WHERE id = ? AND slug = ?",
                            rusqlite::params![pj, oid_s, slug_s],
                        );
                    }
                    Ok(())
                })
                .await;
        }
    })
    .await;
}

/// Helper om een escape te gebruiken waar nodig.
pub fn esc_text(s: &str) -> String {
    escape_html(s)
}

pub fn now_host_lower(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let h = url_host(&u).to_ascii_lowercase();
    (!h.is_empty()).then_some(h)
}

pub fn pap_actor_ok(conn: &Connection, pap: bool, base: &str, uri: &str) -> bool {
    !sites::pap_actor_suspended(conn, pap, Some(base), uri).unwrap_or(false)
}
