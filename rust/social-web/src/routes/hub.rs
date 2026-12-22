//! Klonkt Hub pagina en proxies (`/hub`, `/hub/audio`, `/hub/recent`,
//! `/hub/played`), uit `src/routes/posts.js` (stap 6, ronde 5d).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use axum::extract::{Extension, Request, State};
use axum::http::header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use axum::response::Response;
use minijinja::Value as MjValue;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access};
use super::news::{clip_media_text, hub_connect_data, hub_provider_label, playback_allowed_for, send_status};
use super::{query_param, read_body, respond};
use crate::ap::guardianship::list_guardians;
use crate::ap::publish::moved_lock;
use crate::ap::reactions::get_reactions_for;
use crate::ap::transport::safe_fetch;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::hub_catalog::{
    hub_channel, hub_channels, hub_news, hub_post_item, hub_recent_plays, invalidate_hub_recent_plays,
    resolve_hub_play_ref, resolve_hub_track,
};
use crate::hub_invite::hub_url;
use crate::i18n;
use crate::render::{render_page, render_page_extra, row_object};
use crate::session::Session;
use crate::{js, page_data};

const MAX_HUB_MEDIA_BYTES: usize = 250 * 1024 * 1024;
const MAX_HUB_SEARCH_PAGES: usize = 6;
const MAX_HUB_SEARCH_ITEMS: usize = 20;

fn base_url(state: &AppState, headers: &HeaderMap) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, headers).base_url)
}

fn load_site(conn: &Connection, site_ref: Option<&Value>) -> rusqlite::Result<Option<Value>> {
    let Some(sid) = site_ref.and_then(|s| s.get("id")).and_then(Value::as_str) else {
        return Ok(None);
    };
    conn.query_row("SELECT * FROM sites WHERE id = ?", [sid], row_object)
        .optional()
        .map(|o| o.map(Value::Object))
}

fn valid_cursor(raw: Option<String>) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w-]{1,160}$").unwrap());
    raw.filter(|s| RE.is_match(s)).unwrap_or_default()
}

fn valid_ref(raw: Option<String>) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,32}$").unwrap());
    raw.filter(|s| RE.is_match(s)).unwrap_or_default()
}

fn hub_item_badge(item: &Value, lang: &'static str) -> String {
    if item.get("mixtape") == Some(&Value::Bool(true)) {
        return i18n::t(lang, "tl.hub_type_mixtape", &[]);
    }
    if let Some(tracks) = item.get("tracks").and_then(Value::as_array) {
        if tracks.iter().any(|tr| tr.get("isVideo") == Some(&Value::Bool(true))) {
            return i18n::t(lang, "tl.hub_type_video", &[]);
        }
        if !tracks.is_empty() {
            return i18n::t(lang, "tl.hub_type_audio", &[]);
        }
    }
    item.pointer("/embed/provider")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(hub_provider_label)
        .unwrap_or_default()
}

fn hub_queue_json(item: &Value, allowed: bool, hub_before: &str, actor: &str, post_url: &str) -> String {
    if !allowed {
        return String::new();
    }
    let Some(id) = item.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let mixtape = item.get("mixtape") == Some(&Value::Bool(true));
    let author_name = item.pointer("/author/name").and_then(Value::as_str).unwrap_or("");
    let title = item.get("title").and_then(Value::as_str).unwrap_or("");
    let album = item.get("album").and_then(Value::as_str).unwrap_or("");
    let image = item.get("image").and_then(Value::as_str).unwrap_or("");
    let hub_play = |track_index: u64, recent_ref: &str| {
        let mut hp = Map::new();
        hp.insert("url".into(), json!("/hub/played"));
        hp.insert("post".into(), json!(id));
        hp.insert("track".into(), json!(track_index));
        if !hub_before.is_empty() {
            hp.insert("before".into(), json!(hub_before));
        }
        if !actor.is_empty() {
            hp.insert("actor".into(), json!(actor));
        }
        if mixtape {
            hp.insert("tape".into(), json!(true));
        }
        if !recent_ref.is_empty() {
            hp.insert("ref".into(), json!(recent_ref));
        }
        Value::Object(hp)
    };
    if let Some(tracks) = item.get("tracks").and_then(Value::as_array)
        && !tracks.is_empty()
    {
        let clean_album = if mixtape || tracks.len() > 1 {
            let src = if !album.is_empty() {
                album
            } else if !title.is_empty() {
                title
            } else {
                author_name
            };
            clip_media_text(src, 80)
        } else {
            clip_media_text(album, 80)
        };
        let mapped: Vec<Value> = tracks
            .iter()
            .map(|tr| {
                let idx = tr.get("index").and_then(Value::as_u64).unwrap_or(0);
                let recent_ref = tr.get("recentRef").and_then(Value::as_str).unwrap_or("");
                let tr_title = tr.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(if !title.is_empty() { title } else { "Untitled" });
                let tr_artist = tr.get("artist").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(author_name);
                let mut url = format!("/hub/audio?post={}&track={idx}", js::encode_uri_component(id));
                if !hub_before.is_empty() {
                    url.push_str(&format!("&before={}", js::encode_uri_component(hub_before)));
                }
                if !actor.is_empty() {
                    url.push_str(&format!("&actor={}", js::encode_uri_component(actor)));
                }
                if !recent_ref.is_empty() {
                    url.push_str(&format!("&ref={}", js::encode_uri_component(recent_ref)));
                }
                let mut o = Map::new();
                o.insert("index".into(), json!(idx));
                o.insert("title".into(), json!(clip_media_text(tr_title, 80)));
                o.insert("artist".into(), json!(clip_media_text(tr_artist, 60)));
                o.insert("cover".into(), json!(image));
                o.insert("type".into(), json!(tr.get("type").and_then(Value::as_str).unwrap_or("")));
                o.insert("isVideo".into(), json!(tr.get("isVideo") == Some(&Value::Bool(true))));
                if let Some(d) = tr.get("duration").and_then(Value::as_f64).filter(|&d| d > 0.0) {
                    o.insert("duration".into(), json!(d));
                }
                o.insert("url".into(), json!(url));
                o.insert("hubPlay".into(), hub_play(idx, recent_ref));
                o.insert("postUrl".into(), json!(post_url));
                Value::Object(o)
            })
            .collect();
        return js::stringify(&json!({ "albumName": clean_album, "asTape": mixtape, "tracks": mapped }));
    }
    if let Some(embed) = item.get("embed").filter(|e| e.get("provider").is_some_and(crate::ap::is_truthy)) {
        let provider = embed.get("provider").and_then(Value::as_str).unwrap_or("");
        let t_src = if !title.is_empty() { title } else { provider };
        return js::stringify(&json!({
            "albumName": clip_media_text(album, 80),
            "asTape": false,
            "tracks": [{
                "index": 0,
                "title": clip_media_text(t_src, 80),
                "artist": clip_media_text(author_name, 60),
                "cover": image,
                "embed": embed,
                "hubPlay": hub_play(0, ""),
                "postUrl": post_url,
            }],
        }));
    }
    String::new()
}

fn hub_item_matches(item: &Value, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let mut parts = Vec::new();
    for p in ["/title", "/album", "/warning", "/author/name", "/author/url", "/embed/provider", "/embed/title", "/embed/url"] {
        if let Some(s) = item.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            parts.push(s.to_owned());
        }
    }
    if let Some(html) = item.get("content").and_then(Value::as_str) {
        parts.push(TAG_RE.replace_all(html, " ").into_owned());
    }
    if item.get("mixtape") == Some(&Value::Bool(true)) {
        parts.push("mixtape cassette".into());
    }
    if let Some(tracks) = item.get("tracks").and_then(Value::as_array) {
        for tr in tracks {
            if let Some(s) = tr.get("title").and_then(Value::as_str) {
                parts.push(s.to_owned());
            }
            if let Some(s) = tr.get("artist").and_then(Value::as_str) {
                parts.push(s.to_owned());
            }
            if tr.get("isVideo") == Some(&Value::Bool(true)) {
                parts.push("video".into());
            } else if tr.get("url").is_some_and(crate::ap::is_truthy) {
                parts.push("audio".into());
            }
        }
    }
    let hay = parts.join(" ").to_lowercase();
    terms.iter().all(|t| hay.contains(t.as_str()))
}

fn build_hub_url(actor: &str, q: &str, fq: &str, hub_offset: usize, hub_seed: &str, hub_before: &str, post: &str, layout: &str) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    if !layout.is_empty() {
        ser.append_pair("layout", layout);
    }
    for (k, v) in [
        ("actor", actor),
        ("q", q),
        ("fq", fq),
        ("hubSeed", hub_seed),
        ("hubBefore", hub_before),
        ("post", post),
    ] {
        if !v.is_empty() {
            ser.append_pair(k, v);
        }
    }
    if hub_offset > 0 {
        ser.append_pair("hubOffset", &hub_offset.to_string());
    }
    let qs = ser.finish();
    if qs.is_empty() { "/hub".to_owned() } else { format!("/hub?{qs}") }
}

fn decorate_items(
    items: &mut [Value],
    reactions: &HashMap<String, crate::ap::reactions::ReactionState>,
    lang: &'static str,
    allowed: bool,
    hub_before_default: &str,
    actor: &str,
    layout: &str,
    q: &str,
    fq: &str,
    hub_offset: usize,
    hub_seed: &str,
) {
    for item in items {
        let Some(o) = item.as_object_mut() else { continue };
        let id = o.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        if let Some(st) = reactions.get(&id) {
            o.insert("liked".into(), json!(st.liked));
            o.insert("boosted".into(), json!(st.boosted));
        }
        let item_before = o.get("_hubBefore").and_then(Value::as_str).unwrap_or(hub_before_default).to_owned();
        let author_url = o.get("author").and_then(|a| a.get("url")).and_then(Value::as_str).unwrap_or(actor).to_owned();
        let post_url = if !id.is_empty() {
            build_hub_url(&author_url, q, fq, hub_offset, hub_seed, "", &id, layout)
        } else {
            build_hub_url(actor, q, fq, hub_offset, hub_seed, hub_before_default, "", layout)
        };
        let v_snapshot = Value::Object(o.clone());
        let badge = hub_item_badge(&v_snapshot, lang);
        let queue_attr = hub_queue_json(&v_snapshot, allowed, &item_before, actor, &post_url);
        o.insert("badge".into(), json!(badge));
        o.insert("queueAttr".into(), json!(queue_attr));
    }
}

// ── GET /hub ─────────────────────────────────────────────────────────────────

pub async fn hub_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let qs = parts.uri.query();
    let actor: String = query_param(qs, "actor").unwrap_or_default().trim().chars().take(2048).collect();
    let hub_post: String = query_param(qs, "post").unwrap_or_default().trim().chars().take(2048).collect();
    let hub_before = valid_cursor(query_param(qs, "hubBefore"));
    let q: String = query_param(qs, "q").unwrap_or_default().trim().chars().take(120).collect();
    let fq: String = query_param(qs, "fq").unwrap_or_default().trim().chars().take(250).collect();
    let hub_offset = query_param(qs, "hubOffset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let hub_seed = query_param(qs, "hubSeed")
        .filter(|s| !s.is_empty() && s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_default();
    let layout = query_param(qs, "layout").unwrap_or_default();
    let is_hx = hdrs.get("hx-request").and_then(|v| v.to_str().ok()) == Some("true");
    let target = hdrs.get("hx-target").and_then(|v| v.to_str().ok()).unwrap_or("");
    let pane = if is_hx {
        match target {
            "fd-hub-channels" => "channels",
            "reader-feed" => "feed",
            _ => "",
        }
    } else {
        ""
    };
    let lang = i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let base = base_url(&state, &hdrs);

    let (site, allowed, hub_conn_info, moved_to, slug) = match state
        .db
        .run({
            let st_c = state.clone();
            let b_c = base.clone();
            move |conn| {
                let site = load_site(conn, site_ref.as_ref())?;
                let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("").to_owned();
                let ward = !slug.is_empty() && !list_guardians(conn, &slug).is_empty();
                let allowed = playback_allowed_for(conn, site.as_ref());
                let hub = hub_connect_data(conn, &st_c.cfg, &b_c, site.as_ref(), ward);
                let moved = moved_lock(site.as_ref().and_then(|s| s.get("moved_to")).and_then(Value::as_str));
                Ok((site, allowed, hub, moved, slug))
            }
        })
        .await
    {
        Ok(x) => x,
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let _ = site;

    let mut channels_data: Option<Value> = None;
    let mut seed_out = hub_seed.clone();
    if pane.is_empty() || pane == "channels" {
        channels_data = hub_channels(&state.cfg, hub_offset, &hub_seed, &q, false).await;
        if let Some(s) = channels_data.as_ref().and_then(|c| c.get("seed").and_then(Value::as_str)).filter(|s| !s.is_empty())
            && seed_out.is_empty()
        {
            seed_out = s.to_owned();
        }
    }

    let mut focused_post: Value = Value::Null;
    let mut selected_channel: Value = Value::Null;
    let mut hub_news_data: Value = Value::Null;
    if pane.is_empty() || pane == "feed" {
        if !hub_post.is_empty() {
            if let Some((item, ch)) = hub_post_item(&state.cfg, &hub_post, &actor, &hub_before).await {
                selected_channel = ch.unwrap_or(Value::Null);
                focused_post = item.clone();
                hub_news_data = json!({ "before": Value::Null, "items": [item] });
            } else {
                hub_news_data = json!({ "before": Value::Null, "items": [] });
            }
        } else if !fq.is_empty() {
            let terms: Vec<String> = fq.to_lowercase().split_whitespace().map(str::to_owned).collect();
            let mut matched = Vec::new();
            let mut seen_ids = HashSet::new();
            let mut seen_cursors = HashSet::new();
            seen_cursors.insert(hub_before.clone());
            let mut cursor = hub_before.clone();
            let mut first_ok = false;
            let mut next_before: Option<String> = None;
            for page_idx in 0..MAX_HUB_SEARCH_PAGES {
                let page_opt = if !actor.is_empty() {
                    hub_channel(&state.cfg, &actor, &cursor).await
                } else {
                    hub_news(&state.cfg, &cursor).await
                };
                let Some(pg) = page_opt else {
                    if first_ok {
                        next_before = None;
                    }
                    break;
                };
                first_ok = true;
                if selected_channel.is_null()
                    && let Some(ch) = pg.get("channel")
                {
                    selected_channel = ch.clone();
                }
                if let Some(arr) = pg.get("items").and_then(Value::as_array) {
                    for it in arr {
                        let key = it
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{page_idx}:{}", matched.len()));
                        if !seen_ids.insert(key) {
                            continue;
                        }
                        if hub_item_matches(it, &terms) {
                            let mut copy = it.clone();
                            if let Some(o) = copy.as_object_mut() {
                                o.insert("_hubBefore".into(), json!(cursor));
                            }
                            matched.push(copy);
                        }
                    }
                }
                let pn = pg.get("before").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                let Some(pn) = pn.filter(|s| !seen_cursors.contains(s)) else {
                    next_before = None;
                    break;
                };
                seen_cursors.insert(pn.clone());
                next_before = Some(pn.clone());
                if matched.len() >= MAX_HUB_SEARCH_ITEMS {
                    break;
                }
                cursor = pn;
            }
            if first_ok {
                hub_news_data = json!({ "before": next_before, "items": matched });
            }
        } else {
            let data = if !actor.is_empty() {
                hub_channel(&state.cfg, &actor, &hub_before).await
            } else {
                hub_news(&state.cfg, &hub_before).await
            };
            if let Some(d) = data {
                selected_channel = d.get("channel").cloned().unwrap_or(Value::Null);
                hub_news_data = d;
            }
        }
    }

    let mut recent_data: Value = Value::Null;
    if pane.is_empty() {
        recent_data = hub_recent_plays(&state.cfg, false).await.unwrap_or(Value::Null);
    }

    let mut ids = Vec::new();
    if let Some(arr) = hub_news_data.get("items").and_then(Value::as_array) {
        for it in arr {
            if let Some(id) = it.get("id").and_then(Value::as_str) {
                ids.push(id.to_owned());
            }
        }
    }
    let reactions = if slug.is_empty() || ids.is_empty() {
        HashMap::new()
    } else {
        let sl_c = slug.clone();
        state.db.run(move |conn| Ok(get_reactions_for(conn, &sl_c, &ids))).await.unwrap_or_default()
    };

    if let Some(Value::Array(items)) = hub_news_data.get_mut("items") {
        decorate_items(items, &reactions, lang, allowed, &hub_before, &actor, &layout, &q, &fq, hub_offset, &seed_out);
        if !hub_post.is_empty()
            && let Some(first) = items.first()
        {
            focused_post = first.clone();
        }
    }
    if let Some(Value::Array(items)) = recent_data.get_mut("items") {
        let empty = HashMap::new();
        decorate_items(items, &empty, lang, allowed, "", "", &layout, &q, &fq, hub_offset, &seed_out);
    }

    let verified_actors: Vec<String> = channels_data
        .as_ref()
        .and_then(|c| c.get("channels"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|c| c.get("verified") == Some(&Value::Bool(true)))
                .filter_map(|c| c.get("actor").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let actor_c = actor.clone();
    let q_c = q.clone();
    let fq_c = fq.clone();
    let off_c = hub_offset;
    let seed_c = seed_out.clone();
    let bef_c = hub_before.clone();
    let lay_c = layout.clone();

    let mut common = page_data! {
        "dashboard": true,
        "hubPage": true,
        "privatePage": true,
        "hub": hub_conn_info,
        "actor": actor,
        "hubPost": hub_post,
        "q": q,
        "fq": fq,
        "hubOffset": hub_offset,
        "hubSeed": seed_out,
        "hubBefore": hub_before,
        "hubUrl": "/hub",
        "previewLayout": layout,
        "moreBase": "",
        "hubPlaybackAllowed": allowed,
        "hubChannelsData": channels_data,
        "hubNews": hub_news_data,
        "hubRecent": recent_data,
        "focusedPost": focused_post,
        "selectedChannel": selected_channel,
        "verifiedActors": verified_actors,
        "movedTo": moved_to,
    };

    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let hub_feed_url_fn = MjValue::from_function(move |changes: Option<MjValue>| -> String {
                let mut a = actor_c.clone();
                let mut qv = q_c.clone();
                let mut fqv = fq_c.clone();
                let mut ov = off_c;
                let mut sv = seed_c.clone();
                let mut bv = bef_c.clone();
                let mut pv = String::new();
                if let Some(ch) = changes
                    && let Ok(keys) = ch.try_iter()
                {
                    for k in keys {
                        let ks = k.as_str().unwrap_or("");
                        let val = ch.get_item(&k).ok().unwrap_or_default();
                        let vs = if val.is_none() || val.is_undefined() { String::new() } else { val.to_string() };
                        match ks {
                            "actor" => a = vs,
                            "q" => qv = vs,
                            "fq" => fqv = vs,
                            "hubOffset" => ov = vs.parse::<usize>().unwrap_or(0),
                            "hubSeed" => sv = vs,
                            "hubBefore" => bv = vs,
                            "post" => pv = vs,
                            _ => {}
                        }
                    }
                }
                build_hub_url(&a, &qv, &fqv, ov, &sv, &bv, &pv, &lay_c)
            });
            let extra = vec![("hubFeedUrl".to_owned(), hub_feed_url_fn)];
            let mut reply = if !pane.is_empty() {
                let view = if pane == "channels" { "partials/hub-channels" } else { "partials/dashboard-hub" };
                common.insert("fragmentOnly".into(), json!(true));
                let mut r = render_page_extra(conn, &st, &p, StatusCode::OK, view, common, extra)?;
                r = r.set(HeaderName::from_static("x-klonkt-pane"), pane);
                r
            } else {
                common.insert("pageTitleKey".into(), json!("tl.hub_title"));
                common.insert("bodyClass".into(), json!("on-special on-fedi-desktop on-klonkt-hub"));
                common.insert("pageJs".into(), json!("news feed-photos fediverse-dashboard"));
                render_page_extra(conn, &st, &p, StatusCode::OK, "previews/hub-desktop", common, extra)?
            };
            reply = reply.set(HeaderName::from_static("x-robots-tag"), "noindex, nofollow");
            Ok(reply)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── GET /hub/audio ───────────────────────────────────────────────────────────

pub async fn hub_audio(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let allowed = state
        .db
        .run(move |conn| Ok(playback_allowed_for(conn, load_site(conn, site_ref.as_ref())?.as_ref())))
        .await
        .unwrap_or(false);
    if !allowed {
        return send_status(StatusCode::FORBIDDEN, &method, &hdrs);
    }
    let q = parts.uri.query();
    let post = query_param(q, "post").unwrap_or_default().trim().to_owned();
    let track_idx = query_param(q, "track").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let before = valid_cursor(query_param(q, "before"));
    let actor: String = query_param(q, "actor").unwrap_or_default().trim().chars().take(2048).collect();
    let rref = valid_ref(query_param(q, "ref"));
    if post.is_empty() || track_idx >= 100 {
        return send_status(StatusCode::BAD_REQUEST, &method, &hdrs);
    }
    let Some(resolved) = resolve_hub_track(&state.cfg, &post, track_idx, &before, &actor, &rref).await else {
        return send_status(StatusCode::NOT_FOUND, &method, &hdrs);
    };
    let Some(url) = resolved.get("url").and_then(Value::as_str) else {
        return send_status(StatusCode::NOT_FOUND, &method, &hdrs);
    };
    let mut req_headers = vec![("accept".to_owned(), "audio/*, video/*, */*".to_owned())];
    static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^bytes=\d*-\d*$").unwrap());
    if let Some(rv) = hdrs.get(RANGE).and_then(|v| v.to_str().ok()).map(str::trim)
        && RANGE_RE.is_match(rv)
    {
        req_headers.push(("range".to_owned(), rv.to_owned()));
    }
    let Ok(upstream) = safe_fetch(&state.cfg, Method::GET, url, req_headers, None).await else {
        return send_status(StatusCode::BAD_GATEWAY, &method, &hdrs);
    };
    if !(200..300).contains(&upstream.status) && upstream.status != 206 {
        return send_status(StatusCode::BAD_GATEWAY, &method, &hdrs);
    }
    if upstream.body.len() > MAX_HUB_MEDIA_BYTES {
        return send_status(StatusCode::PAYLOAD_TOO_LARGE, &method, &hdrs);
    }
    let raw_ct = upstream
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let ok_ct = raw_ct.is_empty()
        || raw_ct.starts_with("audio/")
        || raw_ct.starts_with("video/")
        || raw_ct == "application/ogg"
        || raw_ct == "application/octet-stream";
    if !ok_ct {
        return send_status(StatusCode::BAD_GATEWAY, &method, &hdrs);
    }
    let fallback_ct = resolved.get("type").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("audio/mpeg");
    let ct = if raw_ct.starts_with("audio/") || raw_ct.starts_with("video/") || raw_ct == "application/ogg" {
        raw_ct.as_str()
    } else {
        fallback_ct
    };
    let mut reply = Reply::new()
        .status(if upstream.status == 206 { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .content_type(ct)
        .set(CACHE_CONTROL, "private, max-age=300")
        .set(HeaderName::from_static("x-content-type-options"), "nosniff");
    if let Some(cr) = upstream.headers.get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
        reply = reply.set(CONTENT_RANGE, cr);
    }
    if let Some(ar) = upstream.headers.get(ACCEPT_RANGES).and_then(|v| v.to_str().ok()) {
        reply = reply.set(ACCEPT_RANGES, ar);
    }
    reply.send_bytes(upstream.body).finish(&method, &hdrs)
}

// ── GET /hub/recent ──────────────────────────────────────────────────────────

pub async fn hub_recent(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let lang = i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &hdrs);
    let allowed = state
        .db
        .run(move |conn| Ok(playback_allowed_for(conn, load_site(conn, site_ref.as_ref())?.as_ref())))
        .await
        .unwrap_or(false);
    let mut recent = hub_recent_plays(&state.cfg, true).await.unwrap_or(Value::Null);
    if let Some(Value::Array(items)) = recent.get_mut("items") {
        let empty = HashMap::new();
        decorate_items(items, &empty, lang, allowed, "", "", "", "", "", 0, "");
    }
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let data = page_data! {
                "fragmentOnly": true,
                "privatePage": true,
                "hubUrl": "/hub",
                "hubRecent": recent,
            };
            render_page(conn, &st, &p, StatusCode::OK, "partials/hub-recent-plays", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── POST /hub/played ─────────────────────────────────────────────────────────

pub async fn hub_played(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let allowed = state
        .db
        .run(move |conn| Ok(playback_allowed_for(conn, load_site(conn, site_ref.as_ref())?.as_ref())))
        .await
        .unwrap_or(false);
    if !allowed {
        return send_status(StatusCode::FORBIDDEN, &method, &hdrs);
    }
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let post = body.get("post").map(js::to_js_string).unwrap_or_default().trim().to_owned();
    let track_idx = body.get("track").and_then(Value::as_u64).unwrap_or(0) as usize;
    let before = valid_cursor(body.get("before").and_then(Value::as_str).map(str::to_owned));
    let actor: String = body.get("actor").and_then(Value::as_str).unwrap_or("").trim().chars().take(2048).collect();
    let tape = body.get("tape").and_then(Value::as_bool);
    let rref = valid_ref(body.get("ref").and_then(Value::as_str).map(str::to_owned));
    if post.is_empty() || track_idx >= 100 {
        return send_status(StatusCode::BAD_REQUEST, &method, &hdrs);
    }
    let Some(play_ref) = resolve_hub_play_ref(&state.cfg, &post, track_idx, &before, &actor, tape, &rref).await else {
        return send_status(StatusCode::NOT_FOUND, &method, &hdrs);
    };
    let target = format!("{}/played", hub_url(&state.cfg));
    let body_bytes = format!("ref={}", js::encode_uri_component(&play_ref)).into_bytes();
    let req_headers = vec![("content-type".to_owned(), "application/x-www-form-urlencoded".to_owned())];
    let Ok(upstream) = safe_fetch(&state.cfg, Method::POST, &target, req_headers, Some(body_bytes)).await else {
        return send_status(StatusCode::BAD_GATEWAY, &method, &hdrs);
    };
    if !(200..300).contains(&upstream.status) && upstream.status != 429 {
        return send_status(StatusCode::BAD_GATEWAY, &method, &hdrs);
    }
    invalidate_hub_recent_plays(&state.cfg);
    Reply::new().status(StatusCode::NO_CONTENT).finish(&method, &hdrs)
}
