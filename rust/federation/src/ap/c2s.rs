//! Client-to-Server-inname op `/ap/users/:slug/outbox` (`services/ap-c2s.js`).

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::actor::{derive_handle, list_guardians};
use super::blocklist::{BlockOutcome, block_target, unblock};
use super::following::{follow_actor, gate_outgoing_follow, retract_follow_request, unfollow_actor, FollowOutcome, OutgoingFollowGate};
use super::guardianship::{
    gatereq_parse, handle_guardianship_outbox, help_parse_marker, help_record, is_away,
    is_help_request, is_wave, parse_end_time, parse_gated_setting, ward_gate_allowed,
};
use super::note::normalize_emoji_story;
use super::publish::{
    MentionPerson, ReplyAttachment, ReplyOutcome, ReplyParent, HelpMark, bake_post_content,
    bake_post_content_with_mentions, c2s_visibility, decide_owner_follow_request, deliver_create,
    deliver_delete, deliver_direct_note, deliver_outbox_delete, deliver_outbox_update, deliver_reply,
    deliver_update, propose_gate, report_post, resolve_remote_note, send_interaction,
};
use super::reactions::set_reaction;
use super::text::{hashtags_in, tag_key};
use super::timeline::{actor_info, first_type, post_id_from_note_url};
use super::transport::fetch_actor;
use super::{PUBLIC, actor_id, is_truthy, note_id};
use crate::state::FederationState;
use crate::html_sanitize::{sanitize, to_plain_text};
use crate::js;
use crate::row::JsRow;
use crate::sites::pap_site_suspended;

#[derive(Clone, Debug, Default)]
pub struct C2sResult {
    pub status: u16,
    pub id: Option<String>,
    pub url: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub detail: Option<String>,
    pub delivered: Option<bool>,
    pub committed: Option<bool>,
    pub ready_to_commit: Option<bool>,
    /// `shaer:outcome`: wat een antwoord op een volgverzoek opleverde.
    pub outcome: Option<String>,
}

impl C2sResult {
    fn err(status: u16, error: &str) -> Self {
        Self { status, error: Some(error.to_owned()), ..Default::default() }
    }
    fn err_detail(status: u16, error: &str, detail: String) -> Self {
        Self { status, error: Some(error.to_owned()), detail: Some(detail), ..Default::default() }
    }
}

fn c2s_id_of(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(s) = v.as_str() {
        return (!s.is_empty()).then(|| s.to_owned());
    }
    let m = v.as_object()?;
    m.get("id")
        .or_else(|| m.get("href"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn is_http(s: &str) -> bool {
    (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn local_media(base: &str, list: Option<&Value>) -> Vec<ReplyAttachment> {
    let Some(Value::Array(arr)) = list else { return Vec::new() };
    let base_prefix = base.trim_end_matches('/');
    arr.iter()
        .filter_map(|a| {
            let m = a.as_object()?;
            let raw_url = m.get("url").and_then(Value::as_str).unwrap_or("");
            let url = if !base_prefix.is_empty() && raw_url.starts_with(base_prefix) {
                &raw_url[base_prefix.len()..]
            } else {
                raw_url
            };
            let mt = m.get("mediaType").and_then(Value::as_str).unwrap_or("");
            let name: String = m.get("name").and_then(Value::as_str).unwrap_or("").chars().take(120).collect();
            Some(ReplyAttachment { url: url.to_owned(), media_type: mt.to_owned(), name })
        })
        .collect()
}

fn story_from(base: &str, object: &Value) -> Option<Value> {
    let raw = object.get("shaer:emojiStory")?.as_object()?;
    let mut clone = raw.clone();
    if let Some(r) = clone.get("render").and_then(Value::as_str).map(str::to_owned) {
        let bp = base.trim_end_matches('/');
        if !bp.is_empty() && r.starts_with(&format!("{bp}/")) {
            clone.insert("render".into(), json!(&r[bp.len()..]));
        }
    }
    normalize_emoji_story(&Value::Object(clone))
}

#[derive(Clone)]
struct C2sMediaItem {
    url: String,
    media_type: String,
    name: String,
    poster: Option<String>,
}

fn c2s_media(media_root: &Path, list: Option<&Value>) -> Vec<C2sMediaItem> {
    static MEDIA_URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/[\w./-]+$").unwrap());
    static MEDIA_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(image|audio|video)/").unwrap());
    let Some(Value::Array(arr)) = list else { return Vec::new() };
    arr.iter()
        .filter_map(|a| {
            let m = a.as_object()?;
            let url = m.get("url").and_then(Value::as_str)?;
            let mt = m.get("mediaType").and_then(Value::as_str).unwrap_or("");
            if !MEDIA_URL_RE.is_match(url) || !MEDIA_TYPE_RE.is_match(mt) {
                return None;
            }
            let name: String = m.get("name").and_then(Value::as_str).unwrap_or("").chars().take(120).collect();
            let poster_ext = if mt.starts_with("video/") {
                Some(".poster.jpg")
            } else if mt.starts_with("audio/") {
                Some(".poster.png")
            } else {
                None
            };
            let poster = poster_ext.and_then(|ext| {
                let rel = url.strip_prefix("/media/")?;
                let candidate = media_root.join(format!("{rel}{ext}"));
                candidate.exists().then(|| format!("{url}{ext}"))
            });
            Some(C2sMediaItem { url: url.to_owned(), media_type: mt.to_owned(), name, poster })
        })
        .take(4)
        .collect()
}

fn esc_attr(t: &str) -> String {
    t.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

fn c2s_story_and_media(normalized: Option<Value>, media: &[C2sMediaItem]) -> (Option<Value>, String) {
    let mut story = normalized;
    let render_url = story.as_ref().and_then(|s| s.get("render").and_then(Value::as_str).map(str::to_owned));
    let mut active_render = None;
    if let Some(ref ru) = render_url {
        if media.iter().any(|m| &m.url == ru) {
            active_render = Some(ru.clone());
        } else if let Some(Value::Object(m)) = story {
            let mut m = m;
            m.shift_remove("render");
            story = Some(Value::Object(m));
        }
    }
    let media_html: String = media
        .iter()
        .filter(|a| active_render.as_deref() != Some(a.url.as_str()))
        .map(|a| {
            if a.media_type.starts_with("image/") {
                format!("<p><img src=\"{}\" alt=\"{}\"></p>", a.url, esc_attr(&a.name))
            } else if a.media_type.starts_with("audio/") {
                let dp = a.poster.as_deref().map(|p| format!(" data-poster=\"{p}\"")).unwrap_or_default();
                format!("<p><audio controls preload=\"metadata\"{dp} src=\"{}\"></audio></p>", a.url)
            } else {
                let ps = a.poster.as_deref().map(|p| format!(" poster=\"{p}\"")).unwrap_or_default();
                format!("<p><video controls playsinline preload=\"metadata\"{ps} src=\"{}\"></video></p>", a.url)
            }
        })
        .collect();
    (story, media_html)
}

async fn mentions_from(state: &FederationState, base: &str, slug: &str, object: &Value) -> Option<Vec<MentionPerson>> {
    let tag_val = object.get("tag")?;
    let tags: Vec<&Value> = match tag_val {
        Value::Array(arr) => arr.iter().collect(),
        other => vec![other],
    };
    let mut seen = HashSet::new();
    let mut raw = Vec::new();
    for t in tags {
        if t.get("type").and_then(Value::as_str) == Some("Mention")
            && let Some(href) = t.get("href").and_then(Value::as_str)
            && is_http(href)
            && seen.insert(href.to_owned())
        {
            let h = t.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            raw.push((href.to_owned(), h));
        }
    }
    if raw.is_empty() {
        return tag_val.as_array().is_some_and(Vec::is_empty).then(Vec::new);
    }
    let mut out = Vec::with_capacity(raw.len().min(8));
    for (uri, handle_hint) in raw.into_iter().take(8) {
        let doc = fetch_actor(state, base, &uri, &[slug.to_owned()], "c2s_mention").await;
        if let Some(d) = doc {
            let info = actor_info(Some(&d), &uri);
            let url = info.url.unwrap_or_else(|| uri.clone());
            let handle = if d.get("preferredUsername").and_then(Value::as_str).is_some() || handle_hint.is_empty() {
                info.handle
            } else {
                handle_hint
            };
            out.push(MentionPerson { uri, url, handle });
        } else {
            out.push(MentionPerson { uri: uri.clone(), url: uri, handle: handle_hint });
        }
    }
    Some(out)
}

async fn c2s_create_post(state: &FederationState, base: &str, site: &JsRow, user: &JsRow, object: &Value) -> C2sResult {
    let raw_content = object
        .get("content")
        .and_then(Value::as_str)
        .or_else(|| object.get("source").and_then(|s| s.get("content")).and_then(Value::as_str))
        .unwrap_or("");
    let html = sanitize(raw_content);
    let media = c2s_media(&state.cfg.media_path, object.get("attachment"));
    if html.trim().is_empty() && media.is_empty() {
        return C2sResult::err(400, "empty_note");
    }
    let (story, media_html) = c2s_story_and_media(story_from(base, object), &media);
    let title: String = to_plain_text(object.get("name").and_then(Value::as_str).unwrap_or(""))
        .trim()
        .chars()
        .take(200)
        .collect();
    let post_id = crate::random::uuid_v4();
    let slug = format!("n-{}", &post_id[..8]);
    let now = js::now_iso();
    let vis = c2s_visibility(object);
    let fan_only: i64 = if vis == "friends" || vis == "direct" { 1 } else { 0 };
    let lang = object
        .get("language")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("nl")
        .to_owned();

    let mut tags: Vec<String> = Vec::new();
    let mut seen_tags = HashSet::new();
    for t in hashtags_in(&to_plain_text(&html)) {
        let k = tag_key(&json!(t));
        if !k.is_empty() && seen_tags.insert(k) {
            tags.push(t);
        }
    }
    let obj_tags: Vec<&Value> = match object.get("tag") {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) => vec![v],
        None => Vec::new(),
    };
    for t in obj_tags {
        if t.get("type").and_then(Value::as_str) == Some("Hashtag")
            && let Some(n) = t.get("name").and_then(Value::as_str)
        {
            let cleaned = n.trim_start_matches('#').to_owned();
            let k = tag_key(&json!(cleaned));
            if !k.is_empty() && seen_tags.insert(k) {
                tags.push(cleaned);
            }
        }
    }

    let full_content = format!("{html}{media_html}");
    let baked = bake_post_content(&full_content);
    let tags_json = (!tags.is_empty()).then(|| js::stringify(&json!(tags)));
    let media_json = (!media.is_empty()).then(|| {
        let arr: Vec<Value> = media
            .iter()
            .map(|a| {
                let mut m = serde_json::Map::new();
                m.insert("url".into(), json!(a.url));
                m.insert("mediaType".into(), json!(a.media_type));
                m.insert("name".into(), json!(a.name));
                if let Some(ref p) = a.poster {
                    m.insert("poster".into(), json!(p));
                }
                Value::Object(m)
            })
            .collect();
        js::stringify(&Value::Array(arr))
    });
    let story_json = story.as_ref().map(js::stringify);

    let site_id = site.value("id").clone();
    let site_slug = site.str("slug").unwrap_or_default();
    let user_id = user.value("id").clone();
    let username = user.str("username").unwrap_or_default();
    let pid_s = post_id.clone();
    let title_s = title.clone();
    let slug_s = slug.clone();
    let fc_s = full_content.clone();
    let plain_html = to_plain_text(&html);
    let now_s = now.clone();
    let lang_s = lang.clone();
    let vis_s = vis.to_owned();

    let ins = state
        .db
        .run(move |conn| {
            conn.execute(
                "INSERT INTO posts (id, site_id, slug, author_id, title, content, excerpt, status, type, language, fan_only, ap_visibility, tags, created_at, updated_at, published_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![pid_s, site_id, slug_s, user_id, title_s, fc_s, "", "published", "post", lang_s, fan_only, vis_s, tags_json, now_s, now_s, now_s],
            )?;
            if let Some(mj) = media_json {
                let _ = conn.execute("UPDATE posts SET c2s_attachments = ? WHERE id = ?", params![mj, pid_s]);
            }
            if let Some(sj) = story_json {
                let _ = conn.execute("UPDATE posts SET emoji_story_json = ? WHERE id = ?", params![sj, pid_s]);
            }
            let _ = conn.execute("UPDATE posts SET content_rendered = ? WHERE id = ?", params![baked, pid_s]);
            let _ = conn.execute(
                "INSERT INTO posts_fts(content, title, author, post_id) VALUES (?,?,?,?)",
                params![plain_html, title_s, username, pid_s],
            );
            Ok(())
        })
        .await;
    if ins.is_err() {
        return C2sResult::err(500, "ingest_error");
    }

    let st_c = state.clone();
    let fc_c = full_content.clone();
    let pid_c = post_id.clone();
    tokio::spawn(async move {
        let h = bake_post_content_with_mentions(&st_c, &fc_c).await;
        let _ = st_c
            .db
            .run(move |conn| {
                let _ = conn.execute("UPDATE posts SET content_rendered = ? WHERE id = ?", params![h, pid_c]);
                Ok(())
            })
            .await;
    });

    if vis != "direct" {
        let st_c = state.clone();
        let b_c = base.to_owned();
        let sl_c = site_slug;
        let pid_c = post_id.clone();
        tokio::spawn(async move {
            deliver_create(&st_c, &b_c, &sl_c, &pid_c).await;
        });
    }

    C2sResult {
        status: 201,
        id: Some(post_id.clone()),
        url: Some(note_id(base, &post_id)),
        ..Default::default()
    }
}

async fn c2s_update_post(
    state: &FederationState,
    base: &str,
    site: &JsRow,
    user: &JsRow,
    post: &JsRow,
    object: &Value,
) -> C2sResult {
    static MEDIA_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(img|video|audio)\b").unwrap());
    let old_content = post.str("content").unwrap_or_default();
    if !post.truthy("c2s_attachments") && MEDIA_TAG_RE.is_match(&old_content) {
        return C2sResult::err(409, "edit_on_web");
    }
    let raw_content = object
        .get("content")
        .and_then(Value::as_str)
        .or_else(|| object.get("source").and_then(|s| s.get("content")).and_then(Value::as_str))
        .unwrap_or("");
    let html = sanitize(raw_content);
    let media: Vec<C2sMediaItem> = if let Some(att_arr @ Value::Array(_)) = object.get("attachment") {
        let norm_val = Value::Array(
            local_media(base, Some(att_arr))
                .into_iter()
                .map(|a| json!({ "url": a.url, "mediaType": a.media_type, "name": a.name }))
                .collect(),
        );
        c2s_media(&state.cfg.media_path, Some(&norm_val))
    } else {
        post.str("c2s_attachments")
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| {
                Some(C2sMediaItem {
                    url: v.get("url")?.as_str()?.to_owned(),
                    media_type: v.get("mediaType")?.as_str()?.to_owned(),
                    name: v.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                    poster: v.get("poster").and_then(Value::as_str).map(str::to_owned),
                })
            })
            .collect()
    };
    if html.trim().is_empty() && media.is_empty() {
        return C2sResult::err(400, "empty_note");
    }
    let bron = if object.as_object().is_some_and(|m| m.contains_key("shaer:emojiStory")) {
        story_from(base, object)
    } else {
        post.str("emoji_story_json")
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| normalize_emoji_story(&v))
    };
    let (story, media_html) = c2s_story_and_media(bron, &media);
    static LANG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z0-9-]+)?$").unwrap());
    let lang = object
        .get("language")
        .and_then(Value::as_str)
        .filter(|l| LANG_RE.is_match(l))
        .map(str::to_owned)
        .or_else(|| post.str("language"));
    let content = format!("{html}{media_html}");
    let now = js::now_iso();
    let baked = bake_post_content(&content);
    let media_json = (!media.is_empty()).then(|| {
        let arr: Vec<Value> = media
            .iter()
            .map(|a| {
                let mut m = serde_json::Map::new();
                m.insert("url".into(), json!(a.url));
                m.insert("mediaType".into(), json!(a.media_type));
                m.insert("name".into(), json!(a.name));
                if let Some(ref p) = a.poster {
                    m.insert("poster".into(), json!(p));
                }
                Value::Object(m)
            })
            .collect();
        js::stringify(&Value::Array(arr))
    });
    let story_json = story.as_ref().map(js::stringify);
    let pid = post.str("id").unwrap_or_default();
    let site_slug = site.str("slug").unwrap_or_default();
    let is_pub_public = post.str("status").as_deref() == Some("published") && post.str("ap_visibility").as_deref() != Some("direct");
    let pid_s = pid.clone();
    let content_s = content.clone();
    let plain_html = to_plain_text(&html);
    let title = post.str("title").unwrap_or_default();
    let username = user.str("username").unwrap_or_default();
    let is_pub = post.str("status").as_deref() == Some("published");

    let _ = state
        .db
        .run(move |conn| {
            conn.execute(
                "UPDATE posts SET content = ?, language = ?, c2s_attachments = ?, emoji_story_json = ?, updated_at = ? WHERE id = ?",
                params![content_s, lang, media_json, story_json, now, pid_s],
            )?;
            let _ = conn.execute("UPDATE posts SET content_rendered = ? WHERE id = ?", params![baked, pid_s]);
            let _ = conn.execute("DELETE FROM posts_fts WHERE post_id = ?", [&pid_s]);
            if is_pub {
                let _ = conn.execute(
                    "INSERT INTO posts_fts(content, title, author, post_id) VALUES (?,?,?,?)",
                    params![plain_html, title, username, pid_s],
                );
            }
            Ok(())
        })
        .await;

    let st_c = state.clone();
    let c_c = content.clone();
    let p_c = pid.clone();
    tokio::spawn(async move {
        let h = bake_post_content_with_mentions(&st_c, &c_c).await;
        let _ = st_c
            .db
            .run(move |conn| {
                let _ = conn.execute("UPDATE posts SET content_rendered = ? WHERE id = ?", params![h, p_c]);
                Ok(())
            })
            .await;
    });

    if is_pub_public {
        let st_c = state.clone();
        let b_c = base.to_owned();
        let p_c = pid.clone();
        tokio::spawn(async move {
            deliver_update(&st_c, &b_c, &site_slug, &p_c).await;
        });
    }

    C2sResult { status: 200, id: Some(pid.clone()), url: Some(note_id(base, &pid)), ..Default::default() }
}

/// `ingestOutboxActivity(site, user, activity)` uit `services/ap-c2s.js`.
pub async fn ingest_outbox_activity(
    state: &FederationState,
    base: &str,
    site: &JsRow,
    user: &JsRow,
    activity: &Value,
) -> C2sResult {
    if base.is_empty() || !activity.is_object() {
        return C2sResult::err(400, "invalid_activity");
    }
    let slug = site.str("slug").unwrap_or_default();
    let pap = state.cfg.pap;
    let susp = {
        let sl = slug.clone();
        state
            .db
            .run(move |conn| pap_site_suspended(conn, pap, &sl))
            .await
            .unwrap_or(false)
    };
    if susp {
        return C2sResult::err(403, "account_suspended");
    }

    let raw_ty = first_type(activity).unwrap_or("");
    let (ty, object) = if raw_ty == "Note" || raw_ty == "Article" {
        ("Create", Some(activity))
    } else {
        (raw_ty, activity.get("object"))
    };

    let can_federate = !pap
        || (user.str("pap_status").as_deref() == Some("approved")
            && !user.truthy("pap_suspended_at")
            && !user.truthy("pap_closing_at"));
    let inner_ty = object.and_then(first_type).unwrap_or("");
    if !can_federate
        && (user.str("pap_status").as_deref() != Some("pending")
            || !(ty == "Follow" || ty == "Read" || (ty == "Undo" && inner_ty == "Follow")))
    {
        return C2sResult::err(403, "account_pending");
    }

    if (ty == "Accept" || ty == "Reject") && activity.get("shaer:ownerFollowRequest") == Some(&Value::Bool(true)) {
        if site.value("owner_id") != user.value("id") {
            return C2sResult::err(403, "follow_request_owner_required");
        }
        let oid = c2s_id_of(object).unwrap_or_default();
        let dec = if ty == "Accept" { "approve" } else { "reject" };
        let (st, err) = decide_owner_follow_request(state, base, &slug, &oid, dec).await;
        return match err {
            Some(e) => C2sResult::err(st, e),
            None => C2sResult { status: st, ..Default::default() },
        };
    }

    // §5.3: een guardian antwoordt op een volgverzoek, van of aan zijn ward.
    // Voor de adoptie hieronder, want die antwoordt op ELK onbekend id met 404
    // "no_such_offer", en dat was wat Approve in de app deed (shaer-hyak).
    // Alleen claimen wat we herkennen: None valt gewoon door.
    if ty == "Accept" || ty == "Reject" {
        let id = c2s_id_of(object).unwrap_or_default();
        let dec = if ty == "Reject" { "reject" } else { "approve" };
        match super::inbox::answer_follow_request(state, base, &slug, &id, dec).await {
            Some(super::inbox::FollowAnswer::Error { error, .. }) => {
                return C2sResult::err(if error == "not_a_guardian" { 403 } else { 502 }, error);
            }
            // Al besloten is geen succes: wie nu nee zegt moet niet denken dat
            // het nee werd.
            Some(super::inbox::FollowAnswer::Outcome("gone")) => return C2sResult::err(409, "already_decided"),
            Some(super::inbox::FollowAnswer::Outcome(outcome)) => {
                return C2sResult {
                    status: 202,
                    id: Some(id.clone()),
                    url: Some(id),
                    outcome: Some(outcome.to_owned()),
                    ..Default::default()
                };
            }
            None => {}
        }
    }

    if matches!(ty, "Offer" | "Accept" | "Reject")
        && let Some((st, body)) = handle_guardianship_outbox(state, base, &slug, activity).await
    {
        if let Some(e) = body.get("error").and_then(Value::as_str) {
            return C2sResult::err(st, e);
        }
        return C2sResult {
            status: st,
            id: body.get("id").and_then(Value::as_str).map(str::to_owned),
            url: body.get("url").and_then(Value::as_str).map(str::to_owned),
            delivered: body.get("delivered").and_then(Value::as_bool),
            committed: body.get("committed").and_then(Value::as_bool),
            ready_to_commit: body.get("readyToCommit").and_then(Value::as_bool),
            ..Default::default()
        };
    }

    if ty == "Offer"
        && let Some((ward, feature, allow)) = object.and_then(parse_gated_setting)
    {
        return match propose_gate(state, base, &slug, &ward, &feature, allow).await {
            Ok(v) => C2sResult {
                status: 201,
                id: v.get("offerId").and_then(Value::as_str).map(str::to_owned),
                ..Default::default()
            },
            Err((st, e)) => C2sResult::err(st, e),
        };
    }

    match ty {
        "Create" => {
            let Some(obj) = object.filter(|o| o.is_object()) else {
                return C2sResult::err(400, "missing_object");
            };
            let is_ward = {
                let sl = slug.clone();
                state
                    .db
                    .run(move |conn| Ok(!list_guardians(conn, &sl).unwrap_or_default().is_empty()))
                    .await
                    .unwrap_or(false)
            };
            let is_help = is_help_request(obj);
            let gate_req = gatereq_parse(obj);
            let direct = c2s_visibility(obj) == "direct";
            if !is_help && gate_req.is_none() {
                if direct && !ward_gate_allowed(site.int("gate_messages"), is_ward) {
                    return C2sResult::err(403, "gated_messages");
                }
                if !direct && obj.get("inReplyTo").is_none_or(|v| !is_truthy(v)) && !ward_gate_allowed(site.int("gate_compose"), is_ward) {
                    return C2sResult::err(403, "gated_compose");
                }
                if obj.get("inReplyTo").is_some_and(is_truthy) && !ward_gate_allowed(site.int("gate_replies"), is_ward) {
                    return C2sResult::err(403, "gated_replies");
                }
                let atts: Vec<&Value> = match obj.get("attachment") {
                    Some(Value::Array(a)) => a.iter().collect(),
                    Some(v) if v.is_object() => vec![v],
                    _ => Vec::new(),
                };
                for a in atts {
                    let mt = a.get("mediaType").and_then(Value::as_str).unwrap_or("");
                    let at = a.get("type").and_then(Value::as_str).unwrap_or("");
                    let (col_val, err_name) = if mt.starts_with("image/") || at == "Image" {
                        (site.int("gate_images"), "gated_images")
                    } else if mt.starts_with("audio/") || at == "Audio" {
                        (site.int("gate_music"), "gated_music")
                    } else if mt.starts_with("video/") || at == "Video" {
                        (site.int("gate_video"), "gated_video")
                    } else {
                        continue;
                    };
                    if !ward_gate_allowed(col_val, is_ward) {
                        return C2sResult::err(403, err_name);
                    }
                }
            }

            let source_content = obj.get("source").and_then(|s| s.get("content")).and_then(Value::as_str);
            let plain = source_content
                .map(str::to_owned)
                .unwrap_or_else(|| to_plain_text(obj.get("content").and_then(Value::as_str).unwrap_or("")));
            let has_att = obj.get("attachment").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
            if plain.trim().is_empty() && !has_att {
                return C2sResult::err(400, "empty_note");
            }

            if direct {
                let mut recipients = Vec::new();
                for u in str_list(obj.get("to")).into_iter().chain(str_list(obj.get("cc"))) {
                    if is_http(&u) && !u.trim_end_matches('/').ends_with("/followers") && u != PUBLIC && !recipients.contains(&u) {
                        recipients.push(u);
                    }
                }
                if recipients.is_empty() {
                    return C2sResult::err(400, "no_recipients");
                }
                let atts = local_media(base, obj.get("attachment"));
                let away_until = if is_away(obj) {
                    let now_ms = jiff::Timestamp::now().as_millisecond();
                    let Some(until) = parse_end_time(obj.get("endTime")).filter(|&t| t > now_ms) else {
                        return C2sResult::err(400, "away_needs_an_end");
                    };
                    Some(until)
                } else {
                    None
                };
                let mark = help_parse_marker(obj);
                if let Some((ref mk, ref nu)) = mark {
                    let me = actor_id(base, &slug);
                    let nu_s = nu.clone();
                    let me_s = me.clone();
                    let mk_s = *mk;
                    let _ = state
                        .db
                        .run(move |conn| {
                            help_record(conn, &nu_s, &me_s, mk_s, Some(&derive_handle(&me_s)));
                            Ok(())
                        })
                        .await;
                }
                let hm = mark.as_ref().map(|(k, u)| HelpMark { kind: k, note_uri: u });
                let irt = obj.get("inReplyTo").and_then(Value::as_str);
                let lang = obj.get("language").and_then(Value::as_str);
                let out = deliver_direct_note(
                    state,
                    base,
                    &slug,
                    &recipients,
                    &plain,
                    None,
                    lang,
                    irt,
                    &atts,
                    is_help,
                    is_wave(&obj),
                    away_until,
                    gate_req.as_deref(),
                    hm,
                )
                .await;
                return match out {
                    Some((id, _, _)) => C2sResult { status: 201, url: Some(note_id(base, &id)), id: Some(id), ..Default::default() },
                    None => C2sResult::err(502, "direct_failed"),
                };
            }

            if obj.get("inReplyTo").is_some_and(is_truthy) {
                let irt_uri = c2s_id_of(obj.get("inReplyTo")).unwrap_or_default();
                let Some(parent_val) = resolve_remote_note(state, base, &irt_uri, Some(&slug)).await else {
                    return C2sResult::err(502, "cannot_resolve_inReplyTo");
                };
                let parent = ReplyParent {
                    object_uri: parent_val["object_uri"].as_str().unwrap_or("").to_owned(),
                    actor_uri: parent_val["actor_uri"].as_str().unwrap_or("").to_owned(),
                    actor_handle: parent_val["actor_handle"].as_str().unwrap_or("").to_owned(),
                    actor_url: parent_val["actor_url"].as_str().map(str::to_owned),
                    thread_inboxes: parent_val["threadInboxes"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default(),
                };
                let local_pid = parent_val["localPostId"].as_str().unwrap_or("").to_owned();
                let atts = local_media(base, obj.get("attachment"));
                let genoemd = mentions_from(state, base, &slug, obj).await;
                let es = story_from(base, obj);
                let res = deliver_reply(
                    state,
                    base,
                    &slug,
                    &local_pid,
                    None,
                    &parent,
                    &plain,
                    obj.get("content").and_then(Value::as_str),
                    obj.get("language").and_then(Value::as_str),
                    &atts,
                    genoemd.as_deref(),
                    Some(c2s_visibility(obj)),
                    es.as_ref(),
                )
                .await;
                return match res {
                    ReplyOutcome::Sent { id, .. } => C2sResult { status: 201, url: Some(note_id(base, &id)), id: Some(id), ..Default::default() },
                    _ => C2sResult::err(502, "reply_failed"),
                };
            }

            c2s_create_post(state, base, site, user, obj).await
        }
        "Read" => {
            let Some(target_uri) = c2s_id_of(object) else {
                return C2sResult::err(400, "missing_object");
            };
            let sl = slug.clone();
            let hit = state
                .db
                .run(move |conn| Ok(super::timeline::mark_read(conn, pap, &sl, &target_uri).is_some()))
                .await
                .unwrap_or(false);
            C2sResult { status: if hit { 200 } else { 202 }, ..Default::default() }
        }
        "Flag" => {
            let Some(uri) = c2s_id_of(object).filter(|u| is_http(u)) else {
                return C2sResult::err(400, "invalid_report");
            };
            let reason = match activity.get("content") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.as_str()),
                _ => return C2sResult::err(400, "invalid_report"),
            };
            let sid = site.str("id").unwrap_or_default();
            let stitle = site.str("title");
            let (st, err) = report_post(state, base, &slug, &sid, stitle.as_deref(), &uri, reason).await;
            if err.is_empty() {
                C2sResult { status: st, ..Default::default() }
            } else {
                C2sResult::err(st, err)
            }
        }
        "Like" | "Announce" => {
            let Some(target_uri) = c2s_id_of(object) else {
                return C2sResult::err(400, "missing_object");
            };
            if let Some(local_pid) = post_id_from_note_url(&target_uri, base) {
                let forbidden = state
                    .db
                    .run(move |conn| {
                        let p = conn
                            .query_row("SELECT fan_only, ap_visibility FROM posts WHERE id = ?", [&local_pid], JsRow::from_row)
                            .optional()?;
                        Ok(p.is_some_and(|r| r.truthy("fan_only") || matches!(r.str("ap_visibility").as_deref(), Some("direct" | "friends"))))
                    })
                    .await
                    .unwrap_or(false);
                if forbidden {
                    return C2sResult::err(403, "not_public");
                }
            }
            let note = resolve_remote_note(state, base, &target_uri, Some(&slug)).await;
            let obj_uri = note
                .as_ref()
                .and_then(|n| n.get("object_uri").and_then(Value::as_str))
                .unwrap_or(&target_uri)
                .to_owned();
            let author_uri = note
                .as_ref()
                .and_then(|n| n.get("actor_uri").and_then(Value::as_str))
                .map(str::to_owned);
            let kind = if ty == "Announce" { "boost" } else { "like" };
            let _ = send_interaction(state, base, &slug, kind, &obj_uri, author_uri.as_deref()).await;
            let boosted_note = if ty == "Announce" {
                note.as_ref().map(|n| super::reactions::BoostedNote {
                    object_uri: n["object_uri"].as_str().unwrap_or("").to_owned(),
                    actor_uri: n["actor_uri"].as_str().unwrap_or("").to_owned(),
                    actor_name: n["actor_name"].as_str().unwrap_or("").to_owned(),
                    actor_handle: n["actor_handle"].as_str().unwrap_or("").to_owned(),
                    actor_icon: n["actor_icon"].as_str().map(str::to_owned),
                    actor_url: n["actor_url"].as_str().map(str::to_owned),
                    content: n["content"].as_str().unwrap_or("").to_owned(),
                    url: n["url"].as_str().map(str::to_owned),
                    media: n["media"].as_str().unwrap_or("").to_owned(),
                    images: n["images"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default(),
                    sensitive: n["sensitive"].as_bool().unwrap_or(false),
                    cw: n["cw"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
                    visibility: n["visibility"].as_str().map(str::to_owned),
                })
            } else {
                None
            };
            let sl = slug.clone();
            let tu = target_uri.clone();
            let ou = obj_uri.clone();
            let _ = state
                .db
                .run(move |conn| {
                    set_reaction(conn, &sl, &tu, kind, true, Some(&ou), boosted_note.as_ref());
                    Ok(())
                })
                .await;
            C2sResult { status: 202, url: Some(obj_uri), ..Default::default() }
        }
        "Follow" => {
            let Some(actor_uri) = c2s_id_of(object) else {
                return C2sResult::err(400, "missing_object");
            };
            match gate_outgoing_follow(state, base, &slug, &actor_uri).await {
                OutgoingFollowGate::Held { id, status } => {
                    let st_label = if status == "denied" { "refused_by_guardian" } else { "awaiting_guardian" };
                    return C2sResult {
                        status: 202,
                        url: Some(actor_uri),
                        id: Some(id),
                        state: Some(st_label.to_owned()),
                        ..Default::default()
                    };
                }
                OutgoingFollowGate::Open => {}
            }
            match follow_actor(state, base, &slug, &actor_uri, false, false).await {
                FollowOutcome::Ok { follow_id, pending, actor, .. } => C2sResult {
                    status: 202,
                    url: Some(actor),
                    id: Some(follow_id),
                    state: pending.then(|| "awaiting_recipient".to_owned()),
                    ..Default::default()
                },
                FollowOutcome::Held { id, status } => {
                    let st_label = if status == "denied" { "refused_by_guardian" } else { "awaiting_guardian" };
                    C2sResult {
                        status: 202,
                        url: Some(actor_uri),
                        id: Some(id),
                        state: Some(st_label.to_owned()),
                        ..Default::default()
                    }
                }
                FollowOutcome::Error { error, .. } => C2sResult::err(502, error),
            }
        }
        "Block" => {
            let Some(target_uri) = c2s_id_of(object) else {
                return C2sResult::err(400, "missing_object");
            };
            match block_target(state, base, &slug, &target_uri).await {
                BlockOutcome::Ok { .. } => C2sResult { status: 202, url: Some(target_uri), ..Default::default() },
                BlockOutcome::Empty => C2sResult::err(400, "missing_object"),
                BlockOutcome::NotFound => C2sResult::err(404, "not_found"),
            }
        }
        "Undo" => {
            let Some(inner) = object.filter(|v| v.is_object()) else {
                return C2sResult::err(400, "unsupported_undo");
            };
            let inner_type = first_type(inner).unwrap_or("");
            let inner_target = c2s_id_of(inner.get("object"));
            if inner_type == "Follow" {
                let it = inner_target.unwrap_or_default();
                if activity.get("shaer:retractFollowRequest") == Some(&Value::Bool(true)) {
                    if site.value("owner_id") != user.value("id") {
                        return C2sResult::err(403, "follow_request_owner_required");
                    }
                    let fid = inner.get("id").and_then(Value::as_str).unwrap_or("");
                    return match retract_follow_request(state, base, &slug, &it, fid).await {
                        Ok(url) => C2sResult { status: 202, url: Some(url), ..Default::default() },
                        Err((st, e)) => C2sResult::err(st, e),
                    };
                }
                unfollow_actor(state, base, &slug, &it).await;
                return C2sResult { status: 202, url: Some(it), ..Default::default() };
            }
            if inner_type == "Block" {
                let Some(it) = inner_target else {
                    return C2sResult::err(400, "missing_object");
                };
                let st_c = state.clone();
                let b_c = base.to_owned();
                let sl_c = slug.clone();
                let it_c = it.clone();
                tokio::spawn(async move {
                    let _ = unblock(&st_c, &b_c, &sl_c, &it_c).await;
                });
                return C2sResult { status: 202, url: Some(it), ..Default::default() };
            }
            if inner_type == "Like" || inner_type == "Announce" {
                let it = inner_target.unwrap_or_default();
                let kind = if inner_type == "Announce" { "unboost" } else { "unlike" };
                let rkind = if inner_type == "Announce" { "boost" } else { "like" };
                let note = resolve_remote_note(state, base, &it, Some(&slug)).await;
                let obj_uri = note
                    .as_ref()
                    .and_then(|n| n.get("object_uri").and_then(Value::as_str))
                    .unwrap_or(&it)
                    .to_owned();
                let author_uri = note
                    .as_ref()
                    .and_then(|n| n.get("actor_uri").and_then(Value::as_str))
                    .map(str::to_owned);
                let _ = send_interaction(state, base, &slug, kind, &obj_uri, author_uri.as_deref()).await;
                let sl = slug.clone();
                let it_s = it.clone();
                let ou = obj_uri.clone();
                let _ = state
                    .db
                    .run(move |conn| {
                        set_reaction(conn, &sl, &it_s, rkind, false, Some(&ou), None);
                        Ok(())
                    })
                    .await;
                return C2sResult { status: 202, url: Some(obj_uri), ..Default::default() };
            }
            C2sResult::err(400, "unsupported_undo")
        }
        "Delete" => {
            let Some(target_uri) = c2s_id_of(object) else {
                return C2sResult::err(400, "missing_object");
            };
            if let Some(pid) = post_id_from_note_url(&target_uri, base) {
                let pid_s = pid.clone();
                let post_opt = state
                    .db
                    .run(move |conn| conn.query_row("SELECT * FROM posts WHERE id = ?", [&pid_s], JsRow::from_row).optional())
                    .await
                    .ok()
                    .flatten();
                if let Some(post) = post_opt {
                    if post.value("site_id") != site.value("id") {
                        return C2sResult::err(403, "not_your_note");
                    }
                    if post.str("status").as_deref() == Some("published") {
                        deliver_delete(state, base, &slug, &pid).await;
                    }
                    let pid_s = pid.clone();
                    let _ = state
                        .db
                        .run(move |conn| {
                            let _ = conn.execute("DELETE FROM comments WHERE post_id = ?", [&pid_s]);
                            let _ = conn.execute("DELETE FROM posts_fts WHERE post_id = ?", [&pid_s]);
                            conn.execute("DELETE FROM posts WHERE id = ?", [&pid_s])?;
                            Ok(())
                        })
                        .await;
                    return C2sResult { status: 202, url: Some(target_uri), ..Default::default() };
                }
                if deliver_outbox_delete(state, base, &slug, &pid).await {
                    return C2sResult { status: 202, url: Some(target_uri), ..Default::default() };
                }
            }
            C2sResult::err(404, "not_your_note")
        }
        "Update" => {
            let Some(obj) = object.filter(|o| o.is_object()) else {
                return C2sResult::err(400, "missing_object");
            };
            let target_uri = c2s_id_of(object);
            let Some(pid) = target_uri.as_deref().and_then(|u| post_id_from_note_url(u, base)) else {
                return C2sResult::err(404, "not_your_note");
            };
            let pid_s = pid.clone();
            let post_opt = state
                .db
                .run(move |conn| conn.query_row("SELECT * FROM posts WHERE id = ?", [&pid_s], JsRow::from_row).optional())
                .await
                .ok()
                .flatten();
            if let Some(post) = post_opt {
                if post.value("site_id") != site.value("id") {
                    return C2sResult::err(403, "not_your_note");
                }
                return c2s_update_post(state, base, site, user, &post, obj).await;
            }
            let src = obj.get("source").and_then(|s| s.get("content")).and_then(Value::as_str);
            let plain = src
                .map(str::to_owned)
                .unwrap_or_else(|| to_plain_text(obj.get("content").and_then(Value::as_str).unwrap_or("")));
            let mentions = mentions_from(state, base, &slug, obj).await;
            let atts = if obj.get("attachment").is_some_and(Value::is_array) {
                Some(local_media(base, obj.get("attachment")))
            } else {
                None
            };
            let story_val = story_from(base, obj);
            let has_story = obj.as_object().is_some_and(|m| m.contains_key("shaer:emojiStory"));
            let story_opt = has_story.then_some(story_val.as_ref());
            let ok = deliver_outbox_update(
                state,
                base,
                &slug,
                &pid,
                &plain,
                obj.get("content").and_then(Value::as_str),
                obj.get("language").and_then(Value::as_str),
                mentions.as_deref(),
                atts.as_deref(),
                story_opt,
            )
            .await;
            if ok {
                C2sResult { status: 200, url: target_uri, ..Default::default() }
            } else {
                C2sResult::err(404, "not_your_note")
            }
        }
        other => C2sResult::err_detail(400, "unsupported_type", if other.is_empty() { "none".to_owned() } else { other.to_owned() }),
    }
}
