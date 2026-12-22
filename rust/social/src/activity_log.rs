//! Activiteitenlog (`src/services/ActivityLogService.js`): overzicht van eigen
//! boosts, likes, reacties/DM's, posts, gevolgde accounts en blokkades.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};
use url::Url;

use crate::js;
use klonkt_storage::row::row_object;

const VALID_TABS: [&str; 7] = ["all", "boosts", "likes", "replies", "posts", "follows", "blocks"];

fn safe_http_url(u: Option<&str>) -> Option<String> {
    let s = u?.trim();
    let l = s.to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://")).then(|| s.to_owned())
}

fn safe_media_url(u: Option<&str>) -> Option<String> {
    let s = u?.trim();
    let l = s.to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://") || (s.starts_with('/') && !s.starts_with("//"))).then(|| s.to_owned())
}

pub fn to_iso_timestamp(raw: Option<&str>) -> String {
    static SQLITE_TS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}$").unwrap());
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if SQLITE_TS.is_match(s) {
        return format!("{}Z", s.replace(' ', "T"));
    }
    js::date_parse(s).and_then(js::iso).unwrap_or_default()
}

fn decode_basic_entities(s: &str) -> String {
    static NUM_ENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(\d+);").unwrap());
    let base = s
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    NUM_ENT
        .replace_all(&base, |caps: &regex::Captures<'_>| {
            caps[1]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_default()
        })
        .into_owned()
}

fn html_to_text(html: &str) -> String {
    static SHORTCODE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):[^\]]+\]\]").unwrap());
    static BR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</p>").unwrap());
    static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let s = SHORTCODE_RE.replace_all(html, " ");
    let s = BR_RE.replace_all(&s, " ");
    let s = TAG_RE.replace_all(&s, " ");
    let s = decode_basic_entities(&s);
    WS_RE.replace_all(&s, " ").trim().to_owned()
}

fn truncate_ellipsis(s: &str, max_len: usize) -> String {
    if s.chars().count() <= max_len {
        s.to_owned()
    } else {
        let head: String = s.chars().take(max_len.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    }
}

fn tidy_snippet(text: &str, max_len: usize) -> String {
    static RE_PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^RE:\s*https?://\S+\s*").unwrap());
    let cleaned = RE_PREFIX.replace(text, "").trim().to_owned();
    if cleaned.is_empty() { String::new() } else { truncate_ellipsis(&cleaned, max_len) }
}

fn extract_leading_title(html: &str) -> String {
    static LEAD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*<p>\s*<strong>([\s\S]*?)</strong>\s*</p>").unwrap());
    let Some(cap) = LEAD_RE.captures(html) else { return String::new() };
    truncate_ellipsis(&html_to_text(&cap[1]), 110)
}

fn strip_leading_title(html: &str) -> String {
    static LEAD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*<p>\s*<strong>[\s\S]*?</strong>\s*</p>").unwrap());
    LEAD_RE.replace(html, "").into_owned()
}

fn first_image_from_media_json(raw: Option<&str>) -> Option<String> {
    let arr = serde_json::from_str::<Value>(raw?).ok()?.as_array()?.clone();
    for m in arr {
        let Some(obj) = m.as_object() else { continue };
        if let Some(p) = obj.get("poster").and_then(Value::as_str).and_then(|s| safe_media_url(Some(s))) {
            return Some(p);
        }
        let mtype = obj.get("type").and_then(Value::as_str).unwrap_or("");
        if (mtype.is_empty() || mtype.to_ascii_lowercase().starts_with("image/"))
            && let Some(u) = obj.get("url").and_then(Value::as_str).and_then(|s| safe_media_url(Some(s)))
        {
            return Some(u);
        }
    }
    None
}

fn derive_handle_from_uri(uri: &str) -> String {
    let Ok(u) = Url::parse(uri) else { return String::new() };
    let host = u.host_str().unwrap_or("");
    let port_part = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    let seg = u.path().trim_end_matches('/').split('/').filter(|s| !s.is_empty()).next_back().unwrap_or("");
    if seg.is_empty() {
        format!("{host}{port_part}")
    } else {
        format!("@{}@{host}{port_part}", seg.trim_start_matches('@'))
    }
}

fn host_label(uri: &str) -> String {
    let Ok(u) = Url::parse(uri) else { return uri.to_owned() };
    let host = u.host_str().unwrap_or("");
    let port_part = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = u.path();
    if path.is_empty() || path == "/" {
        format!("{host}{port_part}")
    } else {
        format!("{host}{port_part}{path}")
    }
}

fn opt_str(v: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    v.get(key).filter(|x| !x.is_null()).map(js::to_js_string).filter(|s| !s.is_empty())
}

fn safe_query(conn: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> Vec<serde_json::Map<String, Value>> {
    let Ok(mut stmt) = conn.prepare(sql) else { return Vec::new() };
    let Ok(rows) = stmt.query_map(params, row_object) else { return Vec::new() };
    rows.filter_map(Result::ok).collect()
}

pub fn get_site_activity_log(
    conn: &Connection,
    site: Option<&Value>,
    tab_raw: &str,
    q_raw: &str,
    offset: usize,
    limit: usize,
    base: &str,
) -> Value {
    let empty_counts = json!({ "all": 0, "boosts": 0, "likes": 0, "replies": 0, "posts": 0, "follows": 0, "blocks": 0 });
    let Some(slug) = site.and_then(|s| s.get("slug")).and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return json!({ "tab": "all", "q": "", "items": [], "counts": empty_counts, "total": 0, "hasMore": false, "nextOffset": 0 });
    };
    let site_id = site.and_then(|s| s.get("id")).and_then(Value::as_str).unwrap_or("");
    let tab = if VALID_TABS.contains(&tab_raw) { tab_raw } else { "all" };
    let q = q_raw.trim();
    let q_lower = q.to_lowercase();
    let limit = limit.clamp(1, 100);

    let mut all: Vec<Value> = Vec::new();

    // 1. Boosts & Likes
    let reactions = safe_query(
        conn,
        "SELECT rowid, target_uri, kind, created_at
         FROM ap_my_reactions
         WHERE site_slug = ? AND kind IN ('boost', 'like')
         ORDER BY created_at DESC, rowid DESC",
        &[&slug],
    );
    if !reactions.is_empty() {
        let mut seen_u = HashSet::new();
        let target_uris: Vec<String> = reactions
            .iter()
            .filter_map(|r| opt_str(r, "target_uri"))
            .filter(|u| seen_u.insert(u.clone()))
            .collect();
        let mut tl_by_key: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
        if !target_uris.is_empty() {
            let ph = vec!["?"; target_uris.len()].join(",");
            let sql = format!(
                "SELECT id, url, author_uri, author_name, author_handle, author_icon, author_url,
                        content, media_json, visibility, published
                 FROM ap_timeline
                 WHERE slug = ? AND (id IN ({ph}) OR url IN ({ph}))"
            );
            let mut p: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(1 + target_uris.len() * 2);
            p.push(&slug);
            for u in &target_uris {
                p.push(u);
            }
            for u in &target_uris {
                p.push(u);
            }
            for t in safe_query(conn, &sql, &p) {
                if let Some(id) = opt_str(&t, "id") {
                    tl_by_key.insert(id, t.clone());
                }
                if let Some(u) = opt_str(&t, "url") {
                    tl_by_key.entry(u).or_insert(t);
                }
            }
        }
        let missing: Vec<String> = target_uris.iter().filter(|u| !tl_by_key.contains_key(*u)).cloned().collect();
        let mut inter_by_uri: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
        if !missing.is_empty() && !site_id.is_empty() {
            let ph = vec!["?"; missing.len()].join(",");
            let sql = format!(
                "SELECT i.object_uri, i.actor_uri, i.actor_name, i.actor_handle, i.actor_icon, i.actor_url,
                        i.content, i.media_json, i.visibility, p.slug AS post_slug, p.title AS post_title
                 FROM ap_interactions i
                 JOIN posts p ON p.id = i.post_id
                 WHERE p.site_id = ? AND i.object_uri IN ({ph})"
            );
            let mut p: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(1 + missing.len());
            p.push(&site_id);
            for u in &missing {
                p.push(u);
            }
            for r in safe_query(conn, &sql, &p) {
                if let Some(u) = opt_str(&r, "object_uri") {
                    inter_by_uri.insert(u, r);
                }
            }
        }

        for r in reactions {
            let Some(target_uri) = opt_str(&r, "target_uri") else { continue };
            let kind = opt_str(&r, "kind").unwrap_or_default();
            let rowid = r.get("rowid").and_then(Value::as_i64).unwrap_or(0);
            let tl = tl_by_key.get(&target_uri);
            let inter = if tl.is_none() { inter_by_uri.get(&target_uri) } else { None };
            let src = tl.or(inter);
            let is_boost = kind == "boost";
            let content = src.and_then(|s| opt_str(s, "content")).unwrap_or_default();
            let title = extract_leading_title(&content);
            let raw_body = if !title.is_empty() { strip_leading_title(&content) } else { content };
            let snippet = tidy_snippet(&html_to_text(&raw_body), 220);
            let view_url = if let Some(t) = tl {
                safe_http_url(opt_str(t, "url").as_deref())
                    .or_else(|| safe_http_url(opt_str(t, "id").as_deref()))
                    .or_else(|| safe_http_url(Some(&target_uri)))
            } else if let Some(i) = inter
                && let Some(ps) = opt_str(i, "post_slug")
            {
                Some(format!("{base}/{ps}"))
            } else {
                safe_http_url(Some(&target_uri))
            };
            let is_external = view_url.as_deref().is_some_and(|u| {
                let l = u.to_ascii_lowercase();
                l.starts_with("http://") || l.starts_with("https://")
            });
            let vis = src.and_then(|s| opt_str(s, "visibility"));
            let in_cirkel = is_boost && tl.is_some() && matches!(vis.as_deref(), Some("public" | "unlisted"));
            let a_uri = src.and_then(|s| opt_str(s, "author_uri").or_else(|| opt_str(s, "actor_uri")));
            let a_handle = src
                .and_then(|s| opt_str(s, "author_handle").or_else(|| opt_str(s, "actor_handle")))
                .or_else(|| a_uri.as_deref().map(derive_handle_from_uri))
                .unwrap_or_default();
            let a_name = src
                .and_then(|s| opt_str(s, "author_name").or_else(|| opt_str(s, "actor_name")))
                .or_else(|| (!a_handle.is_empty()).then(|| a_handle.clone()))
                .unwrap_or_else(|| host_label(&target_uri));
            let post_title = inter.and_then(|i| opt_str(i, "post_title")).unwrap_or_default();
            let final_title = if !title.is_empty() { title } else { post_title };
            let final_snippet = if !snippet.is_empty() || !final_title.is_empty() { snippet } else { host_label(&target_uri) };

            all.push(json!({
                "id": format!("{kind}:{rowid}"),
                "kind": kind,
                "tab": if is_boost { "boosts" } else { "likes" },
                "at": to_iso_timestamp(opt_str(&r, "created_at").as_deref()),
                "actorName": a_name,
                "actorHandle": a_handle,
                "actorIcon": src.and_then(|s| opt_str(s, "author_icon").or_else(|| opt_str(s, "actor_icon"))).and_then(|s| safe_media_url(Some(&s))),
                "actorUrl": src.and_then(|s| opt_str(s, "author_url").or_else(|| opt_str(s, "actor_url"))).and_then(|s| safe_http_url(Some(&s))),
                "title": final_title,
                "snippet": final_snippet,
                "thumb": src.and_then(|s| opt_str(s, "media_json")).and_then(|m| first_image_from_media_json(Some(&m))),
                "url": view_url,
                "isExternal": is_external,
                "targetUri": target_uri,
                "targetAuthor": a_uri.unwrap_or_default(),
                "visibility": vis,
                "inCirkel": in_cirkel,
                "inTimeline": tl.is_some(),
            }));
        }
    }

    // 2. Replies & Direct Messages
    for o in safe_query(
        conn,
        "SELECT id, post_slug, in_reply_to, to_actor, to_handle, content, visibility, wave, help_request, created_at
         FROM ap_outbox WHERE site_slug = ? ORDER BY created_at DESC",
        &[&slug],
    ) {
        let oid = opt_str(&o, "id").unwrap_or_default();
        let vis = opt_str(&o, "visibility").unwrap_or_else(|| "public".into());
        let is_direct = vis == "direct";
        let to_actor = opt_str(&o, "to_actor").unwrap_or_default();
        let in_reply_to = opt_str(&o, "in_reply_to").unwrap_or_default();
        let handle = opt_str(&o, "to_handle").unwrap_or_else(|| derive_handle_from_uri(&to_actor));
        let snippet = tidy_snippet(&html_to_text(&opt_str(&o, "content").unwrap_or_default()), 220);
        let local_url = opt_str(&o, "post_slug").map(|ps| format!("{base}/{ps}"));
        let remote_url = safe_http_url(Some(&in_reply_to));
        let is_external = local_url.is_none() && remote_url.is_some();
        let view_url = local_url.or(remote_url);
        all.push(json!({
            "id": format!("outbox:{oid}"),
            "kind": if is_direct { "dm" } else { "reply" },
            "tab": "replies",
            "at": to_iso_timestamp(opt_str(&o, "created_at").as_deref()),
            "actorName": if !handle.is_empty() { handle.clone() } else { host_label(&in_reply_to) },
            "actorHandle": handle,
            "actorIcon": Value::Null,
            "actorUrl": safe_http_url(Some(&to_actor)),
            "title": "",
            "snippet": snippet,
            "thumb": Value::Null,
            "url": view_url,
            "isExternal": is_external,
            "targetUri": in_reply_to,
            "visibility": vis,
            "wave": o.get("wave").is_some_and(crate::ap::is_truthy),
            "helpRequest": o.get("help_request").is_some_and(crate::ap::is_truthy),
        }));
    }

    // 3. Own published posts
    if !site_id.is_empty() {
        for p in safe_query(
            conn,
            "SELECT id, slug, title, content, cover_image_url, type, ap_visibility, published_at, created_at
             FROM posts WHERE site_id = ? AND status = 'published'
             ORDER BY COALESCE(published_at, created_at) DESC",
            &[&site_id],
        ) {
            let pid = opt_str(&p, "id").unwrap_or_default();
            let pslug = opt_str(&p, "slug").unwrap_or_default();
            let at_raw = opt_str(&p, "published_at").or_else(|| opt_str(&p, "created_at"));
            all.push(json!({
                "id": format!("post:{pid}"),
                "kind": "post",
                "tab": "posts",
                "at": to_iso_timestamp(at_raw.as_deref()),
                "actorName": "",
                "actorHandle": "",
                "actorIcon": Value::Null,
                "actorUrl": Value::Null,
                "title": opt_str(&p, "title").unwrap_or_default(),
                "snippet": tidy_snippet(&html_to_text(&opt_str(&p, "content").unwrap_or_default()), 220),
                "thumb": opt_str(&p, "cover_image_url").and_then(|s| safe_media_url(Some(&s))),
                "url": format!("{base}/{pslug}"),
                "editUrl": format!("{base}/posts/{pid}/edit"),
                "isExternal": false,
                "visibility": opt_str(&p, "ap_visibility").unwrap_or_else(|| "public".into()),
                "postType": opt_str(&p, "type").unwrap_or_else(|| "post".into()),
            }));
        }
    }

    // 4. Followed accounts
    for f in safe_query(
        conn,
        "SELECT id, actor_uri, handle, name, icon, url, status, auto_boost, created_at
         FROM ap_following WHERE slug = ? ORDER BY created_at DESC",
        &[&slug],
    ) {
        let fid = f.get("id").map(js::to_js_string).unwrap_or_default();
        let a_uri = opt_str(&f, "actor_uri").unwrap_or_default();
        let handle = opt_str(&f, "handle").unwrap_or_else(|| derive_handle_from_uri(&a_uri));
        let url = opt_str(&f, "url").and_then(|s| safe_http_url(Some(&s))).or_else(|| safe_http_url(Some(&a_uri)));
        all.push(json!({
            "id": format!("follow:{fid}"),
            "kind": "follow",
            "tab": "follows",
            "at": to_iso_timestamp(opt_str(&f, "created_at").as_deref()),
            "actorName": opt_str(&f, "name").or_else(|| (!handle.is_empty()).then(|| handle.clone())).unwrap_or(a_uri),
            "actorHandle": handle,
            "actorIcon": opt_str(&f, "icon").and_then(|s| safe_media_url(Some(&s))),
            "actorUrl": url.clone(),
            "title": "",
            "snippet": "",
            "thumb": Value::Null,
            "url": url,
            "isExternal": true,
            "featured": f.get("auto_boost").is_some_and(crate::ap::is_truthy),
            "pending": opt_str(&f, "status").as_deref() == Some("pending"),
        }));
    }

    // 5. Blocks
    for b in safe_query(
        conn,
        "SELECT id, target, kind, label, created_at FROM ap_blocks WHERE slug = ? ORDER BY created_at DESC",
        &[&slug],
    ) {
        let bid = b.get("id").map(js::to_js_string).unwrap_or_default();
        let target = opt_str(&b, "target").unwrap_or_default();
        let kind = opt_str(&b, "kind").unwrap_or_else(|| "actor".into());
        all.push(json!({
            "id": format!("block:{bid}"),
            "kind": "block",
            "tab": "blocks",
            "at": to_iso_timestamp(opt_str(&b, "created_at").as_deref()),
            "actorName": opt_str(&b, "label").unwrap_or_else(|| target.clone()),
            "actorHandle": if kind == "domain" { target } else { String::new() },
            "actorIcon": Value::Null,
            "actorUrl": Value::Null,
            "title": "",
            "snippet": "",
            "thumb": Value::Null,
            "url": format!("{base}/blocking"),
            "isExternal": false,
            "blockKind": kind,
        }));
    }

    all.sort_by(|a, b| {
        let ba = b.get("at").and_then(Value::as_str).unwrap_or("");
        let aa = a.get("at").and_then(Value::as_str).unwrap_or("");
        ba.cmp(aa)
    });

    let searched: Vec<Value> = if q_lower.is_empty() {
        all
    } else {
        all.into_iter()
            .filter(|it| {
                let hay = ["actorName", "actorHandle", "title", "snippet", "targetUri", "url"]
                    .iter()
                    .filter_map(|k| it.get(*k).and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase();
                hay.contains(&q_lower)
            })
            .collect()
    };

    let mut counts = serde_json::Map::new();
    for k in VALID_TABS {
        counts.insert(k.into(), json!(0));
    }
    counts.insert("all".into(), json!(searched.len()));
    for it in &searched {
        if let Some(t) = it.get("tab").and_then(Value::as_str)
            && let Some(c) = counts.get_mut(t)
        {
            *c = json!(c.as_u64().unwrap_or(0) + 1);
        }
    }

    let filtered: Vec<Value> = if tab == "all" {
        searched
    } else {
        searched.into_iter().filter(|it| it.get("tab").and_then(Value::as_str) == Some(tab)).collect()
    };
    let total = filtered.len();
    let page: Vec<Value> = filtered.into_iter().skip(offset).take(limit).collect();
    let has_more = total > offset + limit;

    json!({
        "tab": tab,
        "q": q,
        "items": page,
        "counts": Value::Object(counts),
        "total": total,
        "hasMore": has_more,
        "nextOffset": offset + limit,
    })
}
