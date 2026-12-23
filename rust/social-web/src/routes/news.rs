//! Fediverse-tijdlijn (`/news*`) en contactenbeheer (`/connect`),
//! uit `src/routes/posts.js` (stap 6, ronde 5b).

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use axum::extract::{Extension, Multipart, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ACCEPT_RANGES, RANGE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use url::Url;

use super::admin_common::{Gate, access, json_reply};
use super::{query_param, read_body, respond};
use crate::ap::actor::derive_handle;
use crate::ap::following::{
    FollowOutcome, follow_actor, list_connections, refresh_stale_displays_soon, set_auto_boost, unfollow_actor,
};
use crate::ap::guardianship::{
    availability_statuses_for, external_embeds_allowed, external_playback_allowed, list_guardians,
};
use crate::ap::polls::vote_on_poll;
use crate::ap::publish::{moved_lock, resolve_remote_note, send_interaction};
use crate::ap::reactions::{BoostedNote, get_reaction, set_reaction};
use crate::ap::transport::safe_fetch_media_stream;
use crate::ap::{actor_id, is_truthy};
use crate::app::AppState;
use crate::archive_export::{following_csv, import_following};
use crate::embed::detect_provider;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::http::security::content_security_policy;
use crate::hub_invite;
use crate::i18n;
use crate::render::{render_page, row_object};
use crate::session::Session;
use crate::sites;
use crate::{js, page_data};

const FEED_PAGE: usize = 72;
const MAX_FOLLOWING_CSV_BYTES: usize = 512 * 1024;
const MAX_HUB_AUDIO_BYTES: usize = 250 * 1024 * 1024;
const MAX_HUB_VIDEO_BYTES: usize = 600 * 1024 * 1024;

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

fn is_fetch(headers: &HeaderMap) -> bool {
    headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("fetch"))
}

fn connect_redirect(dashboard: bool, query: &str, anchor: &str, status: StatusCode, hdrs: &HeaderMap) -> Reply {
    if dashboard {
        let mut target = "/news/preview?panel=connect".to_owned();
        if !query.is_empty() {
            target.push('&');
            target.push_str(query);
        }
        target.push_str("#connect");
        Reply::redirect(StatusCode::SEE_OTHER, &target, hdrs)
    } else {
        let mut target = "/connect".to_owned();
        if !query.is_empty() {
            target.push('?');
            target.push_str(query);
        }
        target.push_str(anchor);
        Reply::redirect(status, &target, hdrs)
    }
}

pub(crate) fn hub_connect_data(conn: &Connection, cfg: &crate::config::Config, base: &str, site: Option<&Value>, ward: bool) -> Value {
    let Some(site) = site else { return Value::Null };
    let slug = site.get("slug").map(js::to_js_string).unwrap_or_default();
    let actor_url = actor_id(base, &slug);
    let handle = derive_handle(&actor_url).trim_start_matches('@').to_owned();
    let on_hub = hub_invite::on_hub(conn, cfg, &slug);
    let pending_follow = if on_hub {
        false
    } else {
        conn.prepare("SELECT follower_uri FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending'")
            .ok()
            .and_then(|mut st| {
                st.query_map([&slug], |r| r.get::<_, String>(0))
                    .ok()
                    .map(|it| it.filter_map(Result::ok).any(|u| hub_invite::is_hub_actor(cfg, &u)))
            })
            .unwrap_or(false)
    };
    let invite_expires = if on_hub { 0 } else { hub_invite::invite_expires_at(conn, &slug) };
    let invited = invite_expires > 0;
    json!({
        "url": hub_invite::hub_url(cfg),
        "onHub": on_hub,
        "ward": ward,
        "handle": handle,
        "actorUrl": actor_url,
        "invited": invited,
        "inviteExpires": invite_expires,
        "pendingFollow": pending_follow,
        "checking": !on_hub && (invited || pending_follow),
    })
}

fn site_opt_i64(site: Option<&Value>, key: &str) -> Option<i64> {
    site.and_then(|s| s.get(key)).and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    })
}

pub(crate) fn embeds_allowed_for(conn: &Connection, site: Option<&Value>) -> bool {
    let Some(s) = site else { return true };
    let slug = s.get("slug").map(js::to_js_string).unwrap_or_default();
    let is_ward = !list_guardians(conn, &slug).is_empty();
    external_embeds_allowed(site_opt_i64(Some(s), "external_embeds"), is_ward)
}

pub(crate) fn playback_allowed_for(conn: &Connection, site: Option<&Value>) -> bool {
    let Some(s) = site else { return true };
    let slug = s.get("slug").map(js::to_js_string).unwrap_or_default();
    let is_ward = !list_guardians(conn, &slug).is_empty();
    let ext_emb = site_opt_i64(Some(s), "external_embeds");
    if !external_embeds_allowed(ext_emb, is_ward) {
        return false;
    }
    external_playback_allowed(site_opt_i64(Some(s), "external_playback"), is_ward)
}

// ── Timeline media & embeds (src/routes/posts.js) ────────────────────────────

pub(crate) fn clip_media_text(raw: &str, max: usize) -> String {
    let s = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s;
    }
    let cut: String = chars.into_iter().take(max.saturating_sub(1)).collect();
    let sp = cut.rfind(' ');
    let threshold = ((max as f64) * 0.55) as usize;
    let trimmed = if let Some(idx) = sp
        && cut[..idx].chars().count() > threshold
    {
        &cut[..idx]
    } else {
        cut.as_str()
    };
    format!("{}\u{2026}", trimmed.trim_end())
}

fn parse_iso_duration(raw: Option<&Value>) -> i64 {
    static ISO_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?$").unwrap());
    static NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(?:\.\d+)?$").unwrap());
    let Some(v) = raw else { return 0 };
    if let Some(n) = v.as_f64() {
        return if n.is_finite() && n > 0.0 { n.round() as i64 } else { 0 };
    }
    let Some(s) = v.as_str() else { return 0 };
    let t = s.trim();
    if NUM_RE.is_match(t) {
        return t.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0).map(|n| n.round() as i64).unwrap_or(0);
    }
    let Some(c) = ISO_RE.captures(t) else { return 0 };
    let h: f64 = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    let s: f64 = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    ((h * 3600.0) + (m * 60.0) + s).round() as i64
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn extract_klonkt_track_names(html: &str) -> Vec<String> {
    static BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<p>🎵([\s\S]*?)</p>").unwrap());
    static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<a\b[^>]*#track-[^>]*>([\s\S]*?)</a>").unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    if !html.contains('🎵') {
        return Vec::new();
    }
    let Some(b) = BLOCK_RE.captures(html).and_then(|c| c.get(1)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for c in LINK_RE.captures_iter(b.as_str()) {
        let stripped = TAG_RE.replace_all(&c[1], " ");
        let clean = clip_media_text(&decode_basic_entities(&stripped), 80);
        if !clean.is_empty() {
            out.push(clean);
        }
    }
    out
}

fn extract_content_title(html: &str) -> String {
    static P_STRONG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<p>\s*<(?:strong|b)>([\s\S]*?)</(?:strong|b)>\s*</p>").unwrap());
    static ANY_HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<(?:h[1-3]|strong|b)>([\s\S]*?)</(?:h[1-3]|strong|b)>").unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    let Some(m) = P_STRONG.captures(html).or_else(|| ANY_HEAD.captures(html)).and_then(|c| c.get(1)) else {
        return String::new();
    };
    let stripped = TAG_RE.replace_all(m.as_str(), " ");
    clip_media_text(&decode_basic_entities(&stripped), 80)
}

fn is_http(s: &str) -> bool {
    (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
}

struct TimelineTrack {
    index: usize,
    title: String,
    artist: String,
    cover: String,
    media_type: String,
    is_video: bool,
    url: String,
    duration: i64,
}

struct TimelineMedia {
    mixtape: bool,
    title: String,
    album: String,
    artist: String,
    cover: String,
    tracks: Vec<TimelineTrack>,
}

fn extract_timeline_media(media_json: &str, author_name_raw: &str, content_html: &str) -> TimelineMedia {
    let list: Vec<Value> = serde_json::from_str::<Value>(media_json)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let fallback_cover = list
        .iter()
        .find_map(|m| {
            let u = m.get("url").and_then(Value::as_str)?;
            if !is_http(u) {
                return None;
            }
            let ty = m.get("type").and_then(Value::as_str).unwrap_or("");
            (ty.is_empty() || ty.to_ascii_lowercase().starts_with("image/")).then(|| u.to_owned())
        })
        .unwrap_or_default();
    let author_name = clip_media_text(author_name_raw, 60);

    if let Some(mix) = list.iter().find_map(|m| {
        let mx = m.get("mixtape")?;
        let items = mx.get("orderedItems").and_then(Value::as_array)?;
        (!items.is_empty()).then_some(mx)
    }) {
        let cover = mix
            .pointer("/image/url")
            .and_then(Value::as_str)
            .filter(|u| is_http(u))
            .map(str::to_owned)
            .unwrap_or_else(|| fallback_cover.clone());
        let credit_raw = mix
            .pointer("/artist_credit/0/credit")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(&author_name);
        let credit = clip_media_text(credit_raw, 60);
        let artist = if !credit.is_empty() { credit } else { author_name.clone() };
        let mut tracks = Vec::new();
        for item in mix.get("orderedItems").and_then(Value::as_array).unwrap().iter().take(100) {
            let Some(u) = item.get("url").and_then(Value::as_str).filter(|u| is_http(u)) else { continue };
            let raw_ty = item
                .get("mediaType")
                .or_else(|| item.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("audio/mpeg");
            let lower = raw_ty.to_ascii_lowercase();
            let is_video = lower.starts_with("video/");
            let media_type = if is_video || lower.starts_with("audio/") { raw_ty } else { "audio/mpeg" };
            let duration = parse_iso_duration(item.get("duration"));
            let title_raw = item
                .get("name")
                .or_else(|| item.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let title = {
                let c = clip_media_text(title_raw, 80);
                if c.is_empty() { format!("Track {}", tracks.len() + 1) } else { c }
            };
            tracks.push(TimelineTrack {
                index: tracks.len(),
                title,
                artist: artist.clone(),
                cover: cover.clone(),
                media_type: media_type.to_owned(),
                is_video,
                url: u.to_owned(),
                duration,
            });
        }
        if !tracks.is_empty() {
            let mix_title = {
                let c = clip_media_text(mix.get("name").and_then(Value::as_str).unwrap_or(""), 80);
                if c.is_empty() { "Mixtape".to_owned() } else { c }
            };
            return TimelineMedia {
                mixtape: true,
                title: mix_title.clone(),
                album: mix_title,
                artist,
                cover,
                tracks,
            };
        }
    }

    let klonkt_names = extract_klonkt_track_names(content_html);
    let content_title = extract_content_title(content_html);
    let playable: Vec<&Value> = list
        .iter()
        .filter(|m| {
            let Some(u) = m.get("url").and_then(Value::as_str) else { return false };
            let Some(ty) = m.get("type").and_then(Value::as_str) else { return false };
            let l = ty.to_ascii_lowercase();
            is_http(u) && (l.starts_with("audio/") || l.starts_with("video/"))
        })
        .collect();
    let playable_len = playable.len();
    let tracks: Vec<TimelineTrack> = playable
        .into_iter()
        .take(100)
        .enumerate()
        .map(|(i, m)| {
            let u = m.get("url").and_then(Value::as_str).unwrap_or("");
            let ty = m.get("type").and_then(Value::as_str).unwrap_or("audio/mpeg");
            let is_video = ty.to_ascii_lowercase().starts_with("video/");
            let duration = parse_iso_duration(m.get("duration"));
            let cover = m
                .get("poster")
                .and_then(Value::as_str)
                .filter(|p| is_http(p))
                .map(str::to_owned)
                .unwrap_or_else(|| fallback_cover.clone());
            let fallback_title = klonkt_names
                .get(i)
                .cloned()
                .filter(|s| !s.is_empty())
                .or_else(|| (playable_len == 1 && !content_title.is_empty()).then(|| content_title.clone()))
                .unwrap_or_else(|| if is_video { "Video".to_owned() } else { format!("Track {}", i + 1) });
            let name_c = clip_media_text(m.get("name").and_then(Value::as_str).unwrap_or(""), 80);
            TimelineTrack {
                index: i,
                title: if name_c.is_empty() { fallback_title } else { name_c },
                artist: author_name.clone(),
                cover,
                media_type: ty.to_owned(),
                is_video,
                url: u.to_owned(),
                duration,
            }
        })
        .collect();
    let album_title = if !content_title.is_empty() {
        content_title
    } else if !author_name.is_empty() {
        author_name.clone()
    } else {
        "Audio".to_owned()
    };
    let title = if tracks.len() == 1 {
        tracks[0].title.clone()
    } else if tracks.len() > 1 {
        album_title.clone()
    } else {
        String::new()
    };
    let album = if tracks.len() > 1 { album_title } else { String::new() };
    let cover = tracks.first().map(|t| t.cover.clone()).unwrap_or(fallback_cover);
    TimelineMedia { mixtape: false, title, album, artist: author_name, cover, tracks }
}

pub(crate) fn hub_provider_label(provider: &str) -> String {
    match provider.to_ascii_lowercase().as_str() {
        "youtube" => "YouTube · Video".into(),
        "vimeo" => "Vimeo · Video".into(),
        "peertube" => "PeerTube · Video".into(),
        "spotify" => "Spotify".into(),
        "soundcloud" => "SoundCloud".into(),
        "applemusic" => "Apple Music".into(),
        "bandcamp" => "Bandcamp".into(),
        "tidal" => "Tidal".into(),
        "deezer" => "Deezer".into(),
        p if !p.is_empty() => {
            let mut ch = p.chars();
            match ch.next() {
                Some(first) => first.to_uppercase().to_string() + ch.as_str(),
                None => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn hub_media_badge(mixtape: bool, tracks: &[TimelineTrack], embed_provider: Option<&str>, lang: &'static str) -> String {
    if mixtape {
        return i18n::t(lang, "tl.hub_type_mixtape", &[]);
    }
    if tracks.iter().any(|t| t.is_video) {
        return i18n::t(lang, "tl.hub_type_video", &[]);
    }
    if !tracks.is_empty() {
        return i18n::t(lang, "tl.hub_type_audio", &[]);
    }
    embed_provider.map(hub_provider_label).unwrap_or_default()
}

#[derive(Clone)]
struct EmbedRef {
    provider: &'static str,
    reference: String,
    url: String,
    raw_url: String,
}

fn timeline_embed_at(u: &str) -> Option<EmbedRef> {
    static TIDAL_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^https?://(?:listen\.)?tidal\.com/(?:browse/)?(track|album|playlist|video)/([A-Za-z0-9_-]+)").unwrap());
    static DEEZER_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^https?://(?:www\.)?deezer\.com/(?:[a-z]+/)?(track|album|playlist|episode)/(\d+)").unwrap());
    static PT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^https?://([\w.-]+(?::\d+)?)/(?:w|videos/watch)/([\w-]{6,})").unwrap());
    if let Some(p) = detect_provider(u) {
        match p.provider {
            "youtube" => {
                let reference = p
                    .reference
                    .or_else(|| p.id.map(|id| id))
                    .unwrap_or_default();
                return Some(EmbedRef { provider: "youtube", reference, url: u.to_owned(), raw_url: u.to_owned() });
            }
            "spotify" => {
                let ty = p.kind.unwrap_or_default();
                let id = p.id.unwrap_or_default();
                return Some(EmbedRef {
                    provider: "spotify",
                    reference: format!("spotify:{ty}:{id}"),
                    url: u.to_owned(),
                    raw_url: u.to_owned(),
                });
            }
            "soundcloud" => {
                let sc = p.url;
                return Some(EmbedRef { provider: "soundcloud", reference: sc.clone(), url: sc, raw_url: u.to_owned() });
            }
            "vimeo" => {
                return Some(EmbedRef {
                    provider: "vimeo",
                    reference: p.id.unwrap_or_default(),
                    url: u.to_owned(),
                    raw_url: u.to_owned(),
                });
            }
            "applemusic" => {
                return Some(EmbedRef { provider: "applemusic", reference: u.to_owned(), url: u.to_owned(), raw_url: u.to_owned() });
            }
            "bandcamp" => {
                return Some(EmbedRef { provider: "bandcamp", reference: u.to_owned(), url: u.to_owned(), raw_url: u.to_owned() });
            }
            _ => {}
        }
    }
    if let Some(c) = TIDAL_RE.captures(u) {
        return Some(EmbedRef {
            provider: "tidal",
            reference: format!("tidal:{}:{}", c[1].to_ascii_lowercase(), &c[2]),
            url: u.to_owned(),
            raw_url: u.to_owned(),
        });
    }
    if let Some(c) = DEEZER_RE.captures(u) {
        return Some(EmbedRef {
            provider: "deezer",
            reference: format!("deezer:{}:{}", c[1].to_ascii_lowercase(), &c[2]),
            url: u.to_owned(),
            raw_url: u.to_owned(),
        });
    }
    if let Some(c) = PT_RE.captures(u) {
        return Some(EmbedRef {
            provider: "peertube",
            reference: c[2].to_owned(),
            url: format!("https://{}/videos/embed/{}", &c[1], &c[2]),
            raw_url: u.to_owned(),
        });
    }
    None
}

fn plain_embed_ref(r: &str) -> Option<String> {
    let u = Url::parse(r).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).unwrap_or(&host);
    let path = u.path().trim_end_matches('/').to_ascii_lowercase();
    Some(format!("{host}{path}"))
}

fn same_timeline_embed(a: &EmbedRef, b: &EmbedRef) -> bool {
    if a.provider != b.provider {
        return false;
    }
    if a.reference == b.reference {
        return true;
    }
    let Some(pa) = plain_embed_ref(&a.reference) else { return false };
    plain_embed_ref(&b.reference).is_some_and(|pb| pa == pb)
}

fn extract_timeline_embed(html: &str, embed_json: Option<&str>, extra_urls: &[&str]) -> Option<(EmbedRef, String, String)> {
    static HREF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)href=["']([^"']+)["']"#).unwrap());
    let mut candidates: Vec<String> = HREF_RE.captures_iter(html).map(|c| c[1].replace("&amp;", "&")).collect();
    let emb_meta: Option<Value> = embed_json.and_then(|s| serde_json::from_str(s).ok());
    if let Some(u) = emb_meta.as_ref().and_then(|v| v.get("url")).and_then(Value::as_str) {
        candidates.push(u.to_owned());
    }
    for u in extra_urls {
        if !u.is_empty() {
            candidates.push((*u).to_owned());
        }
    }
    let card_embed = emb_meta.as_ref().and_then(|v| v.get("url")).and_then(Value::as_str).and_then(timeline_embed_at);
    let mut seen = HashSet::new();
    for raw in candidates {
        let u = raw.trim().to_owned();
        if u.is_empty() || !seen.insert(u.clone()) {
            continue;
        }
        let Some(found) = timeline_embed_at(&u) else { continue };
        let card = card_embed.as_ref().filter(|ce| same_timeline_embed(&found, ce)).and(emb_meta.as_ref());
        let title = card
            .and_then(|v| v.get("title"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| extract_content_title(html));
        let cover = card
            .and_then(|v| v.pointer("/media/0/url"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        return Some((found, title, cover));
    }
    None
}

fn timeline_embed_html(html: &str) -> Option<String> {
    static HREF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)href=["']([^"']+)["']"#).unwrap());
    static PT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^https?://([\w.-]+(?::\d+)?)/(?:w|videos/watch)/([\w-]{6,})").unwrap());
    static AM_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)music\.apple\.com/([a-z]{2}/(?:album|playlist|song)/[^/?#]+/[0-9]+)").unwrap());
    let mut seen = HashSet::new();
    for c in HREF_RE.captures_iter(html) {
        let u = &c[1];
        if !seen.insert(u.to_owned()) {
            continue;
        }
        let Some(p) = detect_provider(u) else {
            if let Some(pt) = PT_RE.captures(u) {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame" src="https://{}/videos/embed/{}" title="PeerTube" loading="lazy" frameborder="0" allow="autoplay; fullscreen; picture-in-picture" allowfullscreen></iframe>"#,
                    &pt[1], &pt[2]
                ));
            }
            continue;
        };
        match p.provider {
            "youtube" if p.id.is_some() => {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame" src="https://www.youtube-nocookie.com/embed/{}" title="YouTube" loading="lazy" frameborder="0" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture" allowfullscreen></iframe>"#,
                    p.id.unwrap()
                ));
            }
            "spotify" => {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame tl-embed-spotify" src="https://open.spotify.com/embed/{}/{}" title="Spotify" loading="lazy" frameborder="0" allow="encrypted-media"></iframe>"#,
                    p.kind.unwrap_or_default(),
                    p.id.unwrap_or_default()
                ));
            }
            "soundcloud" => {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame tl-embed-sc" src="https://w.soundcloud.com/player/?url={}&color=%23ff5500&visual=false" title="SoundCloud" loading="lazy" frameborder="0" allow="autoplay" scrolling="no"></iframe>"#,
                    js::encode_uri_component(&p.url)
                ));
            }
            "vimeo" => {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame" src="https://player.vimeo.com/video/{}" title="Vimeo" loading="lazy" frameborder="0" allow="autoplay; fullscreen; picture-in-picture" allowfullscreen></iframe>"#,
                    p.id.unwrap_or_default()
                ));
            }
            "bandcamp" => {
                return Some(format!(
                    r#"<iframe class="tl-embed-frame tl-embed-bandcamp" src="https://bandcamp.com/EmbeddedPlayer/url={}/size=large/bgcol=faf8f3/linkcol=c2410c/tracklist=false/transparent=true/" title="Bandcamp" loading="lazy" frameborder="0" allow="encrypted-media"></iframe>"#,
                    js::encode_uri_component(u)
                ));
            }
            "applemusic" => {
                if let Some(am) = AM_RE.captures(u) {
                    return Some(format!(
                        r#"<iframe class="tl-embed-frame tl-embed-apple" src="https://embed.music.apple.com/{}" title="Apple Music" loading="lazy" frameborder="0" allow="autoplay; encrypted-media"></iframe>"#,
                        &am[1]
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

fn klonkt_audio_embed(html: &str, url: &str) -> Option<(String, String, String, String)> {
    static MUSIC_P: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<p>🎵[\s\S]*?</p>\s*").unwrap());
    if !html.contains('🎵') || url.is_empty() {
        return None;
    }
    let u = Url::parse(url).ok()?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return None;
    }
    let slug = u.path().trim_matches('/');
    if slug.is_empty() || slug.contains('/') {
        return None;
    }
    let origin = u.origin().ascii_serialization();
    let src = format!("{origin}/embed?post={}", js::encode_uri_component(slug));
    let content = MUSIC_P.replace(html, "").into_owned();
    let iframe = format!(
        r#"<iframe class="tl-embed-frame tl-embed-klonkt" src="{src}" title="Audio" loading="lazy" frameborder="0" allow="autoplay; encrypted-media"></iframe>"#
    );
    Some((origin, src, content, iframe))
}

pub(crate) fn page_timeline(
    conn: &Connection,
    site: Option<&Value>,
    raw_rows: Vec<Map<String, Value>>,
    lang: &'static str,
    more_base: &str,
    post_url: &str,
    page_size: usize,
) -> (Vec<Value>, bool, BTreeSet<String>) {
    static MUSIC_P: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<p>🎵[\s\S]*?</p>\s*").unwrap());
    let mut csp_origins = BTreeSet::new();
    let embeds_ok = embeds_allowed_for(conn, site);
    let may_play = playback_allowed_for(conn, site);
    let has_more = raw_rows.len() > page_size;
    let mut timeline = Vec::with_capacity(raw_rows.len().min(page_size));

    for mut row in raw_rows.into_iter().take(page_size) {
        if !embeds_ok {
            row.insert("embed_json".into(), Value::Null);
        }
        let id = row.get("id").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
        let url_s = row.get("url").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
        let mut content = row.get("content").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
        // `let content = p.content`: een lege post blijft null in het item (liveHash).
        let content_null = row.get("content").is_none_or(Value::is_null);
        let media_json = row.get("media_json").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
        let author_name = row.get("author_name").filter(|v| !v.is_null()).map(js::to_js_string).unwrap_or_default();
        let embed_json = row.get("embed_json").filter(|v| !v.is_null()).map(js::to_js_string);

        let mut fedi_media: Option<Value> = None;
        let mut fedi_queue_json = String::new();
        let mut has_fedi_tracks = false;
        let mut has_fedi_video = false;
        let mut has_fedi_embed = false;
        let mut strip_url: Option<String> = None;

        if !id.is_empty() {
            let media = extract_timeline_media(&media_json, &author_name, &content);
            if !media.tracks.is_empty() {
                has_fedi_tracks = true;
                has_fedi_video = media.tracks.iter().any(|t| t.is_video);
                let badge = hub_media_badge(media.mixtape, &media.tracks, None, lang);
                let tracks_json: Vec<Value> = media
                    .tracks
                    .iter()
                    .map(|tr| {
                        let mut tm = Map::new();
                        tm.insert("index".into(), json!(tr.index));
                        tm.insert("title".into(), json!(tr.title));
                        tm.insert(
                            "artist".into(),
                            json!(if !tr.artist.is_empty() { tr.artist.clone() } else { media.artist.clone() }),
                        );
                        tm.insert(
                            "cover".into(),
                            json!(if !tr.cover.is_empty() { tr.cover.clone() } else { media.cover.clone() }),
                        );
                        tm.insert("type".into(), json!(tr.media_type));
                        tm.insert("isVideo".into(), json!(tr.is_video));
                        if tr.duration > 0 {
                            tm.insert("duration".into(), json!(tr.duration));
                        }
                        tm.insert(
                            "url".into(),
                            json!(format!("{more_base}/news/media?note={}&track={}", js::encode_uri_component(&id), tr.index)),
                        );
                        tm.insert("postUrl".into(), json!(post_url));
                        Value::Object(tm)
                    })
                    .collect();
                let album_name = if media.mixtape || media.tracks.len() > 1 {
                    if !media.album.is_empty() { media.album.clone() } else { media.title.clone() }
                } else {
                    String::new()
                };
                fedi_queue_json = js::stringify(&json!({
                    "albumName": album_name,
                    "asTape": media.mixtape,
                    "tracks": tracks_json,
                }));
                let tracks_meta: Vec<Value> = media
                    .tracks
                    .iter()
                    .map(|tr| {
                        let mut tm = Map::new();
                        tm.insert("index".into(), json!(tr.index));
                        tm.insert("title".into(), json!(tr.title));
                        tm.insert("artist".into(), json!(tr.artist));
                        tm.insert("cover".into(), json!(tr.cover));
                        tm.insert("type".into(), json!(tr.media_type));
                        tm.insert("isVideo".into(), json!(tr.is_video));
                        tm.insert("url".into(), json!(tr.url));
                        if tr.duration > 0 {
                            tm.insert("duration".into(), json!(tr.duration));
                        }
                        Value::Object(tm)
                    })
                    .collect();
                fedi_media = Some(json!({
                    "mixtape": media.mixtape,
                    "title": media.title,
                    "album": media.album,
                    "artist": media.artist,
                    "cover": media.cover,
                    "tracks": tracks_meta,
                    "badge": badge,
                    "embed": Value::Null,
                    "stripUrl": Value::Null,
                }));
                if content.contains('🎵') {
                    content = MUSIC_P.replace(&content, "").into_owned();
                }
            } else if may_play
                && let Some((emb, emb_title, emb_cover)) =
                    extract_timeline_embed(&content, embed_json.as_deref(), &[url_s.as_str(), id.as_str()])
            {
                has_fedi_embed = true;
                // `embed: emb`: de hele vondst, met titel en plaatje (liveHash).
                let (emb_title_raw, emb_cover_raw) = (emb_title.clone(), emb_cover.clone());
                let badge = hub_media_badge(false, &[], Some(emb.provider), lang);
                let title_src = if !emb_title.is_empty() {
                    emb_title
                } else if !badge.is_empty() {
                    badge.clone()
                } else {
                    emb.provider.to_owned()
                };
                let title = clip_media_text(&title_src, 80);
                let cover = if !emb_cover.is_empty() { emb_cover } else { media.cover };
                strip_url = Some(if !emb.raw_url.is_empty() { emb.raw_url.clone() } else { emb.url.clone() });
                fedi_queue_json = js::stringify(&json!({
                    "albumName": "",
                    "asTape": false,
                    "tracks": [{
                        "index": 0,
                        "title": title,
                        "artist": media.artist,
                        "cover": cover,
                        "embed": { "provider": emb.provider, "ref": emb.reference, "url": emb.url },
                        "postUrl": post_url,
                    }],
                }));
                fedi_media = Some(json!({
                    "mixtape": false,
                    "title": title,
                    "album": "",
                    "artist": media.artist,
                    "cover": cover,
                    "tracks": [],
                    "embed": { "provider": emb.provider, "ref": emb.reference, "url": emb.url, "rawUrl": emb.raw_url, "title": emb_title_raw, "cover": emb_cover_raw },
                    "badge": badge,
                    "stripUrl": strip_url,
                }));
            }
        }

        let mut embed_html: Option<String> = None;
        let mut embed_url: Option<String> = None;
        if fedi_queue_json.is_empty() {
            if may_play {
                embed_html = timeline_embed_html(&content);
            }
            if embed_html.is_none()
                && let Some((origin, src, new_content, html)) = klonkt_audio_embed(&content, &url_s)
            {
                embed_html = Some(html);
                content = new_content;
                embed_url = Some(src);
                csp_origins.insert(origin);
            }
        }

        let poll: Value = row
            .get("poll_json")
            .filter(|v| !v.is_null())
            .and_then(|v| v.as_str())
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);

        let has_q = !fedi_queue_json.is_empty();
        let suppress_audio = has_q || embed_html.is_some() || embed_url.is_some();
        let suppress_video = has_q && has_fedi_video;
        let suppress_embed_card = has_q && has_fedi_embed;
        let _ = has_fedi_tracks;

        row.insert("content".into(), if content_null && content.is_empty() { Value::Null } else { Value::String(content) });
        row.insert("embedHtml".into(), embed_html.map_or(Value::Null, Value::String));
        row.insert("embedUrl".into(), embed_url.map_or(Value::Null, Value::String));
        row.insert("fediMedia".into(), fedi_media.unwrap_or(Value::Null));
        row.insert("fediQueueJson".into(), Value::String(fedi_queue_json));
        row.insert("poll".into(), poll);
        // Een live-update vervangt alleen een item waarvan dit verandert
        // (shaer-1lt4). Over precies wat Node in het item heeft: de velden
        // hieronder zijn van Rust zelf en tellen niet mee.
        let hash = crate::live::live_hash(&Value::Object(row.clone()));
        row.insert("liveHash".into(), Value::String(hash));
        row.insert("suppressAudio".into(), Value::Bool(suppress_audio));
        row.insert("suppressVideo".into(), Value::Bool(suppress_video));
        row.insert("suppressEmbedCard".into(), Value::Bool(suppress_embed_card));
        row.insert("embedStripUrl".into(), strip_url.map_or(Value::Null, Value::String));
        timeline.push(Value::Object(row));
    }
    (timeline, has_more, csp_origins)
}

fn timeline_rows_with_reactions(conn: &Connection, pap: bool, slug: &str, limit: usize, offset: usize) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let lim = if limit == 0 { 50 } else { limit } as i64;
    let off = offset as i64;
    let sql = format!(
        "SELECT * FROM ap_timeline t WHERE slug = ? AND {} ORDER BY COALESCE(published, created_at) DESC LIMIT ? OFFSET ?",
        sites::pap_actor_visible(pap, "t.author_uri"),
    );
    let mut rows: Vec<Map<String, Value>> = conn
        .prepare(&sql)?
        .query_map(params![slug, lim, off], row_object)?
        .filter_map(Result::ok)
        .collect();
    let uris: Vec<String> = rows.iter().filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned)).collect();
    let mine = crate::ap::reactions::get_reactions_for(conn, slug, &uris);
    // `withReactions`: op elke rij een boolean, ook zonder reactie (liveHash).
    for r in &mut rows {
        let st = r.get("id").and_then(Value::as_str).and_then(|id| mine.get(id));
        r.insert("liked".into(), Value::Bool(st.is_some_and(|s| s.liked)));
        r.insert("boosted".into(), Value::Bool(st.is_some_and(|s| s.boosted)));
    }
    Ok(rows)
}

// ── GET /news ────────────────────────────────────────────────────────────────

pub async fn news_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let append = query_param(q, "append").as_deref() == Some("1");
    let offset = query_param(q, "offset")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let lang = i18n::resolve_lang(Some(&session), &state.cfg.default_lang, &page.headers);
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let nonce = page.nonce.clone();
    let pap = state.cfg.pap;

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("");
            let rows = if slug.is_empty() {
                Vec::new()
            } else {
                timeline_rows_with_reactions(conn, pap, slug, FEED_PAGE + 1, offset)?
            };
            let (timeline, has_more, csp_origins) = page_timeline(conn, site.as_ref(), rows, lang, "", "/news", FEED_PAGE);
            let mut reply = if append {
                let data = page_data! {
                    "timeline": timeline,
                    "hasMore": has_more,
                    "nextOffset": offset + FEED_PAGE,
                    "moreBase": "",
                };
                render_page(conn, &st, &p, StatusCode::OK, "partials/news-append", data)?
            } else {
                let data = page_data! {
                    "pageJs": "news",
                    "pageTitle": "News",
                    "bodyClass": "on-special",
                    "timeline": timeline,
                    "hasMore": has_more,
                    "nextOffset": offset + FEED_PAGE,
                    "moreBase": "",
                    "success": success,
                    "error": error,
                };
                render_page(conn, &st, &p, StatusCode::OK, "pages/news", data)?
            };
            if !csp_origins.is_empty() {
                let extra = csp_origins.into_iter().collect::<Vec<_>>().join(" ");
                let csp = content_security_policy(&nonce);
                static FRAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)frame-src ([^;]*)").unwrap());
                let updated = FRAME_RE.replace(&csp, |caps: &regex::Captures<'_>| format!("frame-src {} {extra}", &caps[1]));
                reply = reply.set(HeaderName::from_static("content-security-policy"), &updated);
            }
            Ok(reply)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── GET /connect ─────────────────────────────────────────────────────────────

pub async fn connect_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let q = parts.uri.query();
    let success = query_param(q, "success").filter(|s| !s.is_empty());
    let error = query_param(q, "error").filter(|s| !s.is_empty());
    let base = base_url(&state, &page.headers);
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let pap = state.cfg.pap;

    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("").to_owned();
            if !slug.is_empty() {
                refresh_stale_displays_soon(&st, &base, &slug);
            }
            let guardians = if slug.is_empty() { Vec::new() } else { list_guardians(conn, &slug) };
            let g_uris: Vec<String> = guardians.iter().map(|(u, _)| u.clone()).collect();
            let now_ms = jiff::Timestamp::now().as_millisecond();
            let statuses = if slug.is_empty() {
                std::collections::HashMap::new()
            } else {
                availability_statuses_for(conn, &slug, &g_uris, now_ms)
            };
            let my_guardians: Vec<Value> = guardians
                .iter()
                .map(|(uri, handle_opt)| {
                    let h = handle_opt
                        .as_deref()
                        .filter(|s| s.starts_with('@'))
                        .map(str::to_owned)
                        .unwrap_or_else(|| derive_handle(uri));
                    let (avail, away_until) = statuses
                        .get(uri)
                        .cloned()
                        .unwrap_or_else(|| ("active".to_owned(), None));
                    json!({
                        "handle": h,
                        "availability": avail,
                        "awayUntil": away_until,
                    })
                })
                .collect();
            let connections = if slug.is_empty() { Vec::new() } else { list_connections(conn, &slug, false) };
            let follow_requests: Vec<Value> = if !slug.is_empty() && guardians.is_empty() {
                conn.prepare("SELECT * FROM ap_pending_follows WHERE ward_slug = ? AND status = 'pending' ORDER BY created_at DESC")?
                    .query_map([&slug], row_object)?
                    .filter_map(Result::ok)
                    .map(Value::Object)
                    .collect()
            } else {
                Vec::new()
            };
            let sent_follow_requests: Vec<Value> = if !slug.is_empty() {
                let vis = sites::pap_actor_visible(pap, "f.actor_uri");
                let sql = format!(
                    "SELECT * FROM ap_following f WHERE slug = ? AND status = 'pending' AND follow_id IS NOT NULL AND {vis} ORDER BY created_at DESC"
                );
                conn.prepare(&sql)?
                    .query_map([&slug], row_object)?
                    .filter_map(Result::ok)
                    .map(Value::Object)
                    .collect()
            } else {
                Vec::new()
            };
            let approve_followers = site.as_ref().and_then(|s| s.get("approve_followers")).is_some_and(is_truthy);
            let hub = hub_connect_data(conn, &st.cfg, &base, site.as_ref(), !guardians.is_empty());
            let moved_to = moved_lock(site.as_ref().and_then(|s| s.get("moved_to")).and_then(Value::as_str));
            let data = page_data! {
                "pageTitleKey": "tl.connect",
                "bodyClass": "on-special",
                "privatePage": true,
                "connections": connections,
                "myGuardians": my_guardians,
                "followRequests": follow_requests,
                "sentFollowRequests": sent_follow_requests,
                "approveFollowers": approve_followers,
                "hub": hub,
                "movedTo": moved_to,
                "connectPrefix": "",
                "connectSuffix": "",
                "connectFormAttrs": "",
                "success": success,
                "error": error,
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/connect", data)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── POST /news/follow, /unfollow, /autoboost ─────────────────────────────────

pub async fn news_follow(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let handle = body.get("handle").map(js::to_js_string).unwrap_or_default();
    let auto_boost = body.get("auto_boost").is_some_and(is_truthy);
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let mut q = format!("success={}", js::encode_uri_component("Volgverzoek verstuurd"));
    if let Some(slug) = slug
        && !handle.trim().is_empty()
    {
        match follow_actor(&state, &base, &slug, &handle, auto_boost, false).await {
            FollowOutcome::Error { error: "moved", moved_to } => {
                let to = moved_to.unwrap_or_default();
                q = format!("error={}", js::encode_uri_component(&format!("Dit account is verhuisd naar {to}. Volgen doe je daarvandaan.")));
            }
            FollowOutcome::Error { error: "not_found", .. } => {
                q = format!("error={}", js::encode_uri_component("Account niet gevonden"));
            }
            FollowOutcome::Error { error: "unreachable", .. } => {
                q = format!("error={}", js::encode_uri_component("Server onbereikbaar"));
            }
            FollowOutcome::Error { .. } => {
                q = format!("error={}", js::encode_uri_component("Volgen mislukt"));
            }
            FollowOutcome::Held { status, .. } => {
                let msg = if status == "denied" { "Je guardians hebben dit geweigerd" } else { "Je verzoek ligt bij je guardians" };
                q = format!("success={}", js::encode_uri_component(msg));
            }
            FollowOutcome::Ok { name, .. } => {
                let label = if !name.is_empty() { name } else { handle };
                q = format!("success={}", js::encode_uri_component(&format!("Je volgt nu {label}")));
            }
        }
    }
    connect_redirect(dashboard, &q, "", StatusCode::FOUND, &hdrs).finish(&method, &hdrs)
}

pub async fn news_unfollow(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let actor_uri = body.get("actor_uri").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    if let Some(slug) = slug
        && !actor_uri.is_empty()
    {
        unfollow_actor(&state, &base, &slug, &actor_uri).await;
    }
    connect_redirect(dashboard, &format!("success={}", js::encode_uri_component("Ontvolgd")), "", StatusCode::FOUND, &hdrs)
        .finish(&method, &hdrs)
}

pub async fn news_autoboost(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let dashboard = query_param(parts.uri.query(), "dashboard").as_deref() == Some("1");
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let actor_uri = body.get("actor_uri").map(js::to_js_string).unwrap_or_default();
    let on = body.get("auto_boost").is_some_and(is_truthy);
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    if let Some(slug) = slug
        && !actor_uri.is_empty()
    {
        set_auto_boost(&state, &base, &slug, &actor_uri, on);
    }
    let msg = if on { "Uitgelicht ✨" } else { "Niet meer uitgelicht" };
    connect_redirect(dashboard, &format!("success={}", js::encode_uri_component(msg)), "", StatusCode::FOUND, &hdrs)
        .finish(&method, &hdrs)
}

// ── POST /news/like, /boost, /vote ───────────────────────────────────────────

pub async fn news_like(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let note = body.get("note").map(js::to_js_string).unwrap_or_default();
    let author = body.get("author").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let mut on = false;
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    if let Some(slug) = slug
        && !note.is_empty()
    {
        let sl_c = slug.clone();
        let n_c = note.clone();
        on = !state.db.run(move |conn| Ok(get_reaction(conn, &sl_c, &n_c).liked)).await.unwrap_or(false);
        let author_opt = (!author.is_empty()).then_some(author.as_str());
        let _ = send_interaction(&state, &base, &slug, if on { "like" } else { "unlike" }, &note, author_opt).await;
        let sl_u = slug;
        let n_u = note;
        let _ = state.db.run(move |conn| { set_reaction(conn, &sl_u, &n_u, "like", on, None, None); Ok(()) }).await;
    }
    if is_fetch(&hdrs) {
        return json_reply(StatusCode::OK, json!({ "ok": true, "on": on }), &method, &hdrs);
    }
    Reply::redirect(StatusCode::FOUND, "/news", &hdrs).finish(&method, &hdrs)
}

pub async fn news_boost(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let note = body.get("note").map(js::to_js_string).unwrap_or_default();
    let author = body.get("author").map(js::to_js_string).unwrap_or_default();
    let base = base_url(&state, &hdrs);
    let mut on = false;
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    if let Some(slug) = slug
        && !note.is_empty()
    {
        let sl_c = slug.clone();
        let n_c = note.clone();
        on = !state.db.run(move |conn| Ok(get_reaction(conn, &sl_c, &n_c).boosted)).await.unwrap_or(false);
        let author_opt = (!author.is_empty()).then_some(author.as_str());
        let _ = send_interaction(&state, &base, &slug, if on { "boost" } else { "unboost" }, &note, author_opt).await;
        let boosted_note = if on {
            let resolved = tokio::time::timeout(
                Duration::from_secs(3),
                resolve_remote_note(&state, &base, &note, Some(&slug)),
            )
            .await
            .ok()
            .flatten();
            resolved.map(|rn| {
                let s_opt = |k: &str| rn.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                let images = rn
                    .get("images")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                BoostedNote {
                    object_uri: s_opt("object_uri").unwrap_or_else(|| note.clone()),
                    actor_uri: s_opt("actor_uri").unwrap_or_else(|| author.clone()),
                    actor_name: s_opt("actor_name").unwrap_or_default(),
                    actor_handle: s_opt("actor_handle").unwrap_or_default(),
                    actor_icon: s_opt("actor_icon"),
                    actor_url: s_opt("actor_url"),
                    content: s_opt("content").unwrap_or_default(),
                    url: s_opt("url"),
                    media: s_opt("media").unwrap_or_else(|| "[]".into()),
                    images,
                    sensitive: rn.get("sensitive").is_some_and(is_truthy),
                    cw: s_opt("cw"),
                    visibility: s_opt("visibility"),
                }
            })
        } else {
            None
        };
        let sl_u = slug;
        let n_u = note;
        let _ = state
            .db
            .run(move |conn| {
                let flag = boosted_note.as_ref().map(|b| b.object_uri.as_str());
                set_reaction(conn, &sl_u, &n_u, "boost", on, flag, boosted_note.as_ref());
                Ok(())
            })
            .await;
    }
    if is_fetch(&hdrs) {
        return json_reply(StatusCode::OK, json!({ "ok": true, "on": on }), &method, &hdrs);
    }
    Reply::redirect(StatusCode::FOUND, "/news", &hdrs).finish(&method, &hdrs)
}

pub async fn news_vote(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let body = match read_body(&state, &method, &hdrs, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let note = body.get("note").map(js::to_js_string).unwrap_or_default();
    let choices: Vec<String> = match body.get("choice") {
        Some(Value::Array(arr)) => arr.iter().map(js::to_js_string).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(v) => vec![js::to_js_string(v)],
    };
    let base = base_url(&state, &hdrs);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    if let Some(slug) = slug
        && !note.is_empty()
        && !choices.is_empty()
    {
        let _ = vote_on_poll(&state, &base, &slug, &note, &choices).await;
    }
    Reply::redirect(StatusCode::FOUND, "/news", &hdrs).finish(&method, &hdrs)
}

// ── GET /news/following.csv, POST /news/following/import ─────────────────────

pub async fn following_csv_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let res = state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("");
            let csv = if slug.is_empty() { None } else { following_csv(conn, slug) };
            Ok((slug.to_owned(), csv))
        })
        .await;
    match res {
        Ok((slug, Some(csv))) => Reply::new()
            .content_type("text/csv; charset=utf-8")
            .set(CONTENT_DISPOSITION, &format!("attachment; filename=\"following-{slug}.csv\""))
            .set(CACHE_CONTROL, "private, no-store")
            .send(csv)
            .finish(&method, &hdrs),
        Ok((_, None)) => Reply::redirect(
            StatusCode::FOUND,
            &format!("/connect?error={}", js::encode_uri_component("Je volgt nog niemand")),
            &hdrs,
        )
        .finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

pub async fn following_import(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let ct = hdrs.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let mut file_csv: Option<String> = None;
    let mut text_csv = String::new();
    let mut next_val = String::new();

    if ct.starts_with("multipart/form-data") {
        let mut mp = match <Multipart as axum::extract::FromRequest<AppState>>::from_request(Request::from_parts(parts, raw_body), &state).await {
            Ok(m) => m,
            Err(_) => {
                return Reply::redirect(
                    StatusCode::FOUND,
                    &format!("/connect?error={}", js::encode_uri_component("Geen lijst ontvangen")),
                    &hdrs,
                )
                .finish(&method, &hdrs);
            }
        };
        while let Ok(Some(field)) = mp.next_field().await {
            let name = field.name().unwrap_or("").to_owned();
            if name == "csvfile" {
                if let Ok(bytes) = field.bytes().await
                    && bytes.len() <= MAX_FOLLOWING_CSV_BYTES
                    && !bytes.is_empty()
                {
                    let s = String::from_utf8_lossy(&bytes);
                    file_csv = Some(s.strip_prefix('\u{feff}').unwrap_or(&s).to_owned());
                }
            } else if name == "csv" {
                if let Ok(t) = field.text().await {
                    text_csv = t;
                }
            } else if name == "next" {
                if let Ok(t) = field.text().await {
                    next_val = t;
                }
            }
        }
    } else {
        let body = match read_body(&state, &method, &hdrs, raw_body).await {
            Ok(b) => b,
            Err(r) => return r,
        };
        text_csv = body.get("csv").map(js::to_js_string).unwrap_or_default();
        next_val = body.get("next").map(js::to_js_string).unwrap_or_default();
    }

    static NEXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/[A-Za-z0-9/_-]*$").unwrap());
    let terug = if NEXT_RE.is_match(&next_val) { next_val } else { "/connect".to_owned() };
    let csv = file_csv.unwrap_or(text_csv);
    let slug = state
        .db
        .run(move |conn| Ok(load_site(conn, site_ref.as_ref())?.and_then(|s| s.get("slug").and_then(Value::as_str).map(str::to_owned))))
        .await
        .ok()
        .flatten();
    let Some(slug) = slug.filter(|_| !csv.trim().is_empty()) else {
        return Reply::redirect(
            StatusCode::FOUND,
            &format!("{terug}?error={}", js::encode_uri_component("Geen lijst ontvangen")),
            &hdrs,
        )
        .finish(&method, &hdrs);
    };
    let base = base_url(&state, &hdrs);
    let r = import_following(&state, &base, &slug, &csv).await;
    let mut delen = vec![format!("{} gevolgd", r.followed)];
    if r.skipped > 0 {
        delen.push(format!("{} overgeslagen", r.skipped));
    }
    if r.failed > 0 {
        delen.push(format!("{} mislukt", r.failed));
    }
    let key = if r.failed > 0 { "error" } else { "success" };
    let dest = format!("{terug}?{key}={}", js::encode_uri_component(&delen.join(", ")));
    Reply::redirect(StatusCode::FOUND, &dest, &hdrs).finish(&method, &hdrs)
}

// ── GET /news/media ──────────────────────────────────────────────────────────

fn lookup_timeline_media_row(conn: &Connection, slug: &str, note_id: &str) -> Option<(String, String)> {
    if let Ok(Some(r)) = conn
        .query_row(
            "SELECT media_json, author_name FROM ap_timeline WHERE slug = ? AND id = ?",
            params![slug, note_id],
            |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default())),
        )
        .optional()
    {
        return Some(r);
    }
    if let Ok(Some(r)) = conn
        .query_row(
            "SELECT media_json, actor_name FROM ap_mentions WHERE slug = ? AND object_uri = ?",
            params![slug, note_id],
            |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default())),
        )
        .optional()
    {
        return Some(r);
    }
    conn.query_row(
        "SELECT i.media_json, i.actor_name FROM ap_interactions i
         JOIN posts p ON p.id = i.post_id
         JOIN sites s ON s.id = p.site_id
         WHERE s.slug = ? AND i.kind = 'reply' AND i.object_uri = ? LIMIT 1",
        params![slug, note_id],
        |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default())),
    )
    .optional()
    .ok()
    .flatten()
}

pub(crate) fn send_status(status: StatusCode, method: &Method, hdrs: &HeaderMap) -> Response {
    let text = status.canonical_reason().unwrap_or("");
    Reply::new()
        .status(status)
        .content_type("text/plain; charset=utf-8")
        .send(text)
        .finish(method, hdrs)
}

pub async fn news_media(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site_ref, parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let q = parts.uri.query();
    let note_id = query_param(q, "note").unwrap_or_default().trim().to_owned();
    let track_idx = query_param(q, "track")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    if note_id.is_empty() || track_idx >= 100 {
        return send_status(StatusCode::BAD_REQUEST, &method, &hdrs);
    }
    let row = match state
        .db
        .run(move |conn| {
            let site = load_site(conn, site_ref.as_ref())?;
            let Some(slug) = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str) else {
                return Ok(None);
            };
            Ok(lookup_timeline_media_row(conn, slug, &note_id))
        })
        .await
    {
        Ok(r) => r,
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };
    let Some((media_json, author_name)) = row else {
        return send_status(StatusCode::NOT_FOUND, &method, &hdrs);
    };
    let media = extract_timeline_media(&media_json, &author_name, "");
    let Some(resolved) = media.tracks.into_iter().find(|t| t.index == track_idx && !t.url.is_empty()) else {
        return send_status(StatusCode::NOT_FOUND, &method, &hdrs);
    };
    proxy_safe_media(&state, &method, &hdrs, &resolved.url, &resolved.media_type).await
}

fn is_playable_mime(value: &str) -> bool {
    if value == "application/ogg" {
        return true;
    }
    let Some(subtype) = value.strip_prefix("audio/").or_else(|| value.strip_prefix("video/")) else { return false };
    !subtype.is_empty() && subtype.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
}

/// De gedeelde stream-proxy voor /news/media en /hub/audio. Geeft Range,
/// Content-Length en de mediatypen van de bron door, zonder een hele video
/// in het geheugen op te slaan.
/// De bezoeker maakt daarbij alleen verbinding met zijn eigen Klonkt-server.
pub(crate) async fn proxy_safe_media(
    state: &AppState,
    method: &Method,
    hdrs: &HeaderMap,
    url: &str,
    fallback_ct: &str,
) -> Response {
    let mut req_headers = vec![("accept".to_owned(), "audio/*, video/*, */*".to_owned())];
    static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^bytes=\d*-\d*$").unwrap());
    if let Some(rv) = hdrs.get(RANGE).and_then(|v| v.to_str().ok()).map(str::trim)
        && RANGE_RE.is_match(rv)
    {
        req_headers.push(("range".to_owned(), rv.to_owned()));
    }
    let Ok(upstream) = safe_fetch_media_stream(&state.cfg, url, req_headers).await else {
        return send_status(StatusCode::BAD_GATEWAY, method, hdrs);
    };
    if !(200..300).contains(&upstream.status) {
        return send_status(StatusCode::BAD_GATEWAY, method, hdrs);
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
    let fallback_ct = fallback_ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ct = if is_playable_mime(&raw_ct) {
        raw_ct.as_str()
    } else if raw_ct.is_empty() || raw_ct == "application/octet-stream" {
        if is_playable_mime(&fallback_ct) { fallback_ct.as_str() } else { "audio/mpeg" }
    } else {
        return send_status(StatusCode::BAD_GATEWAY, method, hdrs);
    };
    let max_bytes = if ct.starts_with("video/") { MAX_HUB_VIDEO_BYTES } else { MAX_HUB_AUDIO_BYTES };
    if upstream.headers.get(CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|len| len > max_bytes as u64)
    {
        return send_status(StatusCode::PAYLOAD_TOO_LARGE, method, hdrs);
    }
    let Ok(ct) = HeaderValue::from_str(ct) else {
        return send_status(StatusCode::BAD_GATEWAY, method, hdrs);
    };
    let status = if upstream.status == 206 { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
    let mut out_headers = HeaderMap::new();
    out_headers.insert(CONTENT_TYPE, ct);
    out_headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=300"));
    out_headers.insert(HeaderName::from_static("x-content-type-options"), HeaderValue::from_static("nosniff"));
    for name in [CONTENT_RANGE, ACCEPT_RANGES, CONTENT_LENGTH] {
        if let Some(value) = upstream.headers.get(&name) {
            out_headers.insert(name, value.clone());
        }
    }
    let mut reply = Response::new(upstream.into_body(max_bytes));
    *reply.status_mut() = status;
    *reply.headers_mut() = out_headers;
    reply
}
