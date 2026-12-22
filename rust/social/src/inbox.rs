//! De bel van een sitebeheerder: wat er voor de site binnenkwam (volgers,
//! reacties, meldingen, vermeldingen en eigen peilingen die afliepen), zoals
//! `getNotifications`, `countUnseenNotifications`, `hasUnreadDirectMessages`
//! en `getBellNotifications` uit ActivityPubService.js het rekenden. Plus de
//! twee tellers achter de Cirkel (`autoBoostCount`, `boostedCount`).
//!
//! Alleen lezen. Wat iets als gezien markeert (`markNotificationsSeen`,
//! `markMessageThreadRead`) komt met de pagina Berichten.
//!
//! Een tijd zonder zone is UTC, zoals overal in Rust (zie `js::db_date_parse`).
//! Node las hem met `Date.parse` als lokale tijd; op een server in UTC is dat
//! hetzelfde.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::ap::actor::derive_handle;
use crate::ap::text::js_re;
use crate::row::JsRow;
use crate::{ap, js};

/// Eén regel uit de inbox, met de velden die de bel en de draden lezen.
#[derive(Clone, Debug, Default)]
struct Item {
    kind: String,
    name: Option<String>,
    handle: Option<String>,
    content: Option<String>,
    post_slug: Option<String>,
    post_title: Option<String>,
    visibility: Option<String>,
    actor_uri: Option<String>,
    interaction_id: Option<i64>,
    mention_id: Option<i64>,
    wave: bool,
    help_request: bool,
    /// `created_at` zoals `_msgTs` hem las: milliseconden, 0 als hij niet te lezen is.
    ts: f64,
    read_in_thread: bool,
}

/// `_msgTs(x)`: het moment van een regel, of 0.
fn msg_ts(created_at: &Sql) -> f64 {
    match created_at {
        Sql::Text(s) if !s.is_empty() => js::db_date_parse(s).map_or(0.0, |t| t.as_millisecond() as f64),
        _ => 0.0,
    }
}

/// `msgTs` voor een JSON-waarde (de `endTime` van een peiling).
fn json_ts(v: &Value) -> f64 {
    match v {
        Value::String(s) if !s.is_empty() => js::db_date_parse(s).map_or(0.0, |t| t.as_millisecond() as f64),
        _ => 0.0,
    }
}

const CONV_TYPES: [&str; 3] = ["reply", "mention", "sent"];

/// `threadKey(it)`: bij welk gesprek een regel hoort, of niets.
fn thread_key(it: &Item) -> Option<String> {
    if !CONV_TYPES.contains(&it.kind.as_str()) {
        return None;
    }
    if let Some(slug) = it.post_slug.as_deref().filter(|s| !s.is_empty()) {
        return Some(format!("post:{slug}"));
    }
    let mut who = it.handle.clone().filter(|h| !h.is_empty()).unwrap_or_default();
    if who.is_empty()
        && let Some(uri) = it.actor_uri.as_deref().filter(|u| !u.is_empty())
    {
        who = derive_handle(uri);
    }
    let norm = js::trim(&who).to_lowercase();
    let norm = norm.strip_prefix('@').unwrap_or(&norm);
    (!norm.is_empty()).then(|| format!("actor:{norm}"))
}

/// `messageSequence(message)`.
fn sequence(it: &Item) -> f64 {
    if it.kind.as_str() == "sent" {
        return 9007199254740991.0;
    }
    it.interaction_id.filter(|n| *n != 0).or(it.mention_id).unwrap_or(0) as f64
}

/// Per gesprek tot waar het gelezen is (`ap_thread_read_markers`).
type Markers = HashMap<String, (f64, f64)>;

fn read_markers(conn: &Connection, slug: &str) -> Markers {
    let read = || -> rusqlite::Result<Markers> {
        let mut stmt = conn.prepare("SELECT thread_key, seen_at, seen_id FROM ap_thread_read_markers WHERE slug = ?")?;
        let rows = stmt.query_map([slug], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                (sql_number(&r.get(1)?), sql_number(&r.get(2)?)),
            ))
        })?;
        rows.collect()
    };
    read().unwrap_or_default()
}

fn sql_number(v: &Sql) -> f64 {
    js::sql_to_number(v)
}

/// `messageReadInThread(item, markers)`.
fn read_in_thread(it: &Item, markers: &Markers) -> bool {
    if markers.is_empty() {
        return false;
    }
    let Some((seen_at, seen_id)) = thread_key(it).and_then(|k| markers.get(&k).copied()) else { return false };
    it.ts < seen_at || (it.ts == seen_at && sequence(it) <= seen_id)
}

/// `notificationsSeenAt(slug)`: wanneer de meldingen voor het laatst gezien
/// zijn, in milliseconden (0 = nooit).
fn seen_at(conn: &Connection, slug: &str) -> f64 {
    let row = conn
        .query_row("SELECT value FROM app_settings WHERE key = ?", [format!("fedi_notif_seen:{slug}")], |r| r.get::<_, Sql>(0))
        .optional();
    match row {
        Ok(Some(Sql::Text(s))) => js::date_parse(&s).map_or(0.0, |t| t.as_millisecond() as f64),
        _ => 0.0,
    }
}

/// `actorId(PUBLIC_BASE_URL, slug)`: de eigen actor, zoals Node hem uit de
/// omgeving las (zonder basis-URL begint hij met `/ap`).
fn own_actor(public_base_url: Option<&str>, slug: &str) -> String {
    ap::actor_id(public_base_url.unwrap_or("").trim_end_matches('/'), slug)
}

/// `getNotifications(slug, limit, { unreadOnly })`: de inbox, nieuwste eerst.
fn notifications(
    conn: &Connection,
    public_base_url: Option<&str>,
    slug: &str,
    limit: usize,
    unread_only: bool,
) -> Vec<Item> {
    let markers = read_markers(conn, slug);
    let seen = if unread_only { seen_at(conn, slug) } else { 0.0 };
    let cap = if unread_only && !markers.is_empty() { 1000 } else { 1000.min(80.max(limit)) } as i64;
    let mut out: Vec<Item> = Vec::new();
    let mut add = |mut item: Item| {
        if read_in_thread(&item, &markers) {
            item.read_in_thread = true;
        }
        if !unread_only || (!item.read_in_thread && item.ts > seen) {
            out.push(item);
        }
    };
    let rows = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<Vec<JsRow>> {
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(args, JsRow::from_row)?;
        rows.collect()
    };
    let int = |r: &JsRow, col: &str| match r.value(col) {
        Sql::Integer(n) => Some(*n),
        _ => None,
    };

    if let Ok(list) = rows(
        "SELECT actor_uri, created_at FROM ap_followers WHERE slug = ? ORDER BY created_at DESC LIMIT ?",
        &[&slug, &cap],
    ) {
        for f in list {
            add(Item {
                kind: "follow".into(),
                handle: Some(derive_handle(&f.str("actor_uri").unwrap_or_default())),
                ts: msg_ts(f.value("created_at")),
                ..Item::default()
            });
        }
    }

    // Een lokaal bezorgd eigen antwoord kan ook als interactie terugkomen; het
    // staat al als verzonden bericht in de outbox.
    let me = own_actor(public_base_url, slug);
    let extra = if unread_only {
        ""
    } else {
        ", i.actor_name, i.actor_url, i.actor_icon, i.content, i.published, i.visibility, i.emoji_json, i.actor_emoji_json, i.media_json, i.quote_json, i.embed_json, p.title AS post_title"
    };
    let sql = format!(
        "SELECT i.id AS interaction_id, i.kind, i.actor_uri, i.actor_handle, i.created_at, p.slug AS post_slug {extra}
         FROM ap_interactions i LEFT JOIN posts p ON p.id = i.post_id
         WHERE p.site_id = (SELECT id FROM sites WHERE slug = ?)
           AND (i.kind <> 'reply' OR i.actor_uri <> ?)
         ORDER BY i.created_at DESC, i.id DESC LIMIT ?"
    );
    if let Ok(list) = rows(&sql, &[&slug, &me, &cap]) {
        for r in list {
            add(Item {
                kind: r.str("kind").unwrap_or_else(|| "null".into()),
                name: r.str("actor_name"),
                handle: r.str("actor_handle"),
                content: r.str("content").map(|c| crate::interactions::strip_leading_mentions(&c)),
                post_slug: r.str("post_slug"),
                post_title: r.str("post_title"),
                visibility: Some(r.or("visibility").unwrap_or_else(|| "public".into())),
                actor_uri: r.str("actor_uri"),
                interaction_id: int(&r, "interaction_id"),
                ts: msg_ts(r.value("created_at")),
                ..Item::default()
            });
        }
    }

    let extra = if unread_only { "" } else { ", actor_uri, actor_name, actor_handle, actor_icon, content, objects" };
    if let Ok(list) =
        rows(&format!("SELECT created_at {extra} FROM ap_reports WHERE slug = ? ORDER BY created_at DESC LIMIT ?"), &[&slug, &cap])
    {
        for r in list {
            add(Item {
                kind: "report".into(),
                name: r.str("actor_name"),
                handle: r.str("actor_handle"),
                content: r.str("content"),
                ts: msg_ts(r.value("created_at")),
                ..Item::default()
            });
        }
    }

    let extra = if unread_only {
        ""
    } else {
        ", visibility, object_uri, note_url, actor_name, actor_icon, actor_url, content, wave, help_request, published, emoji_json, actor_emoji_json, media_json, quote_json, embed_json"
    };
    if let Ok(list) = rows(
        &format!("SELECT id, actor_uri, actor_handle, created_at {extra} FROM ap_mentions WHERE slug = ? ORDER BY created_at DESC, id DESC LIMIT ?"),
        &[&slug, &cap],
    ) {
        for r in list {
            add(Item {
                kind: "mention".into(),
                mention_id: int(&r, "id"),
                name: r.str("actor_name"),
                handle: r.str("actor_handle"),
                content: r.str("content").map(|c| crate::interactions::strip_leading_mentions(&c)),
                visibility: Some(r.or("visibility").unwrap_or_else(|| "public".into())),
                wave: r.truthy("wave"),
                help_request: r.truthy("help_request"),
                actor_uri: r.str("actor_uri"),
                ts: msg_ts(r.value("created_at")),
                ..Item::default()
            });
        }
    }

    // Eigen peilingen die afliepen: een regel "de uitslag is er".
    let polls = || -> rusqlite::Result<Vec<JsRow>> {
        let Some(site_id) = conn.query_row("SELECT id FROM sites WHERE slug = ?", [slug], |r| r.get::<_, Sql>(0)).optional()? else {
            return Ok(Vec::new());
        };
        let mut stmt = conn.prepare(
            "SELECT id, slug, title, poll_json FROM posts
             WHERE site_id = ? AND poll_json IS NOT NULL
               AND json_extract(poll_json, '$.closed') = 1
               AND json_extract(poll_json, '$.endTime') IS NOT NULL
             ORDER BY json_extract(poll_json, '$.endTime') DESC LIMIT 20",
        )?;
        let rows = stmt.query_map([site_id], JsRow::from_row)?;
        rows.collect()
    };
    if let Ok(list) = polls() {
        for p in list {
            let raw = p.str("poll_json");
            if ap::note::parse_own_poll(raw.clone()).is_none() {
                continue;
            }
            let end = raw
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("endTime").cloned())
                .unwrap_or(Value::Null);
            add(Item {
                kind: "poll_done".into(),
                post_slug: p.str("slug"),
                post_title: p.str("title"),
                ts: if ap::is_truthy(&end) { json_ts(&end) } else { 0.0 },
                ..Item::default()
            });
        }
    }

    out.sort_by(|a, b| b.ts.partial_cmp(&a.ts).unwrap_or(std::cmp::Ordering::Equal));
    out.truncate(if limit == 0 { 60 } else { limit });
    out
}

/// `countUnseenNotifications(slug)`: het getal op de bel.
pub fn count_unseen(conn: &Connection, public_base_url: Option<&str>, slug: &str) -> usize {
    notifications(conn, public_base_url, slug, 50, true).len()
}

/// `hasUnreadDirectMessages(slug)`: is er een direct bericht dat nog niet
/// gelezen is?
pub fn has_unread_direct_messages(conn: &Connection, public_base_url: Option<&str>, slug: &str) -> rusqlite::Result<bool> {
    let markers = read_markers(conn, slug);
    let seen = seen_at(conn, slug);
    let me = own_actor(public_base_url, slug);
    let mut stmt = conn.prepare(
        "SELECT 'mention' AS type, m.id AS mentionId, NULL AS interactionId, m.actor_uri AS actorUri,
           m.actor_handle AS handle, m.created_at, NULL AS post_slug
         FROM ap_mentions m WHERE m.slug = ?1 AND m.visibility = 'direct'
           AND m.actor_uri <> ?2 AND COALESCE(m.wave, 0) = 0 AND COALESCE(m.help_request, 0) = 0
         UNION ALL
         SELECT 'reply', NULL, i.id, i.actor_uri, i.actor_handle, i.created_at, p.slug
         FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id
         WHERE s.slug = ?1 AND i.kind = 'reply' AND i.visibility = 'direct' AND i.actor_uri <> ?2",
    )?;
    let mut rows = stmt.query(params![slug, me])?;
    while let Some(row) = rows.next()? {
        let r = JsRow::from_row(row)?;
        let int = |col: &str| match r.value(col) {
            Sql::Integer(n) => Some(*n),
            _ => None,
        };
        let item = Item {
            kind: r.str("type").unwrap_or_default(),
            mention_id: int("mentionId"),
            interaction_id: int("interactionId"),
            actor_uri: r.str("actorUri"),
            handle: r.str("handle"),
            post_slug: r.str("post_slug"),
            ts: msg_ts(r.value("created_at")),
            ..Item::default()
        };
        if item.ts > seen && !read_in_thread(&item, &markers) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `bellText(html)`: een voorproefje zonder opmaak, hooguit 96 tekens.
fn bell_text(html: &str) -> String {
    // Eén keer compileren: met de Unicode-witruimte van JS_SPACE kost dat per
    // aanroep meer dan het vervangen zelf.
    static TAG: LazyLock<Regex> = LazyLock::new(|| js_re("<[^>]*>"));
    static NBSP: LazyLock<Regex> = LazyLock::new(|| js_re("(?i)&nbsp;|&#160;"));
    static SPACE: LazyLock<Regex> = LazyLock::new(|| js_re("[JS_SPACE]+"));
    let s = TAG.replace_all(html, " ");
    let s = NBSP.replace_all(&s, " ");
    let s = s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">");
    let s = SPACE.replace_all(&s, " ");
    js::slice_utf16(js::trim(&s), 96).to_owned()
}

/// `getBellNotifications(slug, limit)`: de regels onder de bel, ongelezen
/// directe berichten eerst, dan ongelezen, dan de rest; elk nieuwste eerst.
pub fn bell_notifications(conn: &Connection, public_base_url: Option<&str>, slug: &str, limit: usize) -> Vec<Value> {
    if slug.is_empty() {
        return Vec::new();
    }
    let seen = seen_at(conn, slug);
    // Het voorproefje (bell_text) pas na het sorteren, voor de regels die
    // getoond worden.
    let mut items: Vec<(u8, f64, Value, String)> = notifications(conn, public_base_url, slug, 24.max(limit * 3), false)
        .into_iter()
        .filter(|it| !it.wave && !it.help_request)
        .map(|it| {
            let is_direct = it.visibility.as_deref() == Some("direct");
            let is_unread = !it.read_in_thread && it.ts > seen;
            let key = if is_direct || it.kind.as_str() == "reply" || it.kind.as_str() == "mention" { thread_key(&it) } else { None };
            let rank = if is_unread && is_direct { 2 } else { u8::from(is_unread) };
            let actor = it.name.clone().filter(|n| !n.is_empty()).or_else(|| it.handle.clone().filter(|h| !h.is_empty()));
            let item = json!({
                "type": it.kind.as_str(),
                "isDirect": is_direct,
                "isUnread": is_unread,
                "actor": actor.unwrap_or_default(),
                "handle": it.handle.clone().filter(|h| !h.is_empty()).unwrap_or_default(),
                "preview": "",
                "postSlug": it.post_slug.clone().filter(|s| !s.is_empty()).unwrap_or_default(),
                "postTitle": it.post_title.clone().filter(|s| !s.is_empty()).unwrap_or_default(),
                "threadKey": key.unwrap_or_default(),
            });
            (rank, it.ts, item, it.content.unwrap_or_default())
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)));
    items
        .into_iter()
        .take(limit)
        .map(|(_, _, mut v, content)| {
            v["preview"] = json!(bell_text(&content));
            v
        })
        .collect()
}

/// `autoBoostCount(slug) > 0 || boostedCount(slug) > 0`: heeft de site een
/// Cirkel?
pub fn has_cirkel(conn: &Connection, slug: &str) -> bool {
    let count = |sql: &str| conn.query_row(sql, [slug], |r| r.get::<_, i64>(0)).unwrap_or(0);
    count("SELECT COUNT(*) AS n FROM ap_following WHERE slug = ? AND auto_boost = 1") > 0
        || count(
            "SELECT COUNT(*) AS n FROM ap_my_reactions r
             JOIN ap_timeline t ON t.slug = r.site_slug AND t.id = r.target_uri
             WHERE r.site_slug = ? AND r.kind = 'boost'",
        ) > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_vermeldingen_vooraan_gaan_eraf() {
        assert_eq!(crate::interactions::strip_leading_mentions("<p><a href=\"x\">@anna</a> hoi</p>"), "<p>hoi</p>");
        assert_eq!(crate::interactions::strip_leading_mentions("<p>@anna@m.example\u{a0}@bob hoi</p>"), "<p>hoi</p>");
        assert_eq!(crate::interactions::strip_leading_mentions("hoi @anna"), "hoi @anna");
    }

    #[test]
    fn het_voorproefje_van_de_bel() {
        assert_eq!(bell_text("<p>a&nbsp;&amp;\n<b>b</b></p>"), "a & b");
        assert_eq!(bell_text(&"x".repeat(200)).len(), 96);
    }

    #[test]
    fn een_gesprek_hangt_aan_de_post_of_aan_de_persoon() {
        let it = |kind: &str, slug: Option<&str>, handle: Option<&str>, uri: Option<&str>| Item {
            kind: kind.into(),
            post_slug: slug.map(str::to_owned),
            handle: handle.map(str::to_owned),
            actor_uri: uri.map(str::to_owned),
            ..Item::default()
        };
        assert_eq!(thread_key(&it("reply", Some("een"), Some("@a@b"), None)).as_deref(), Some("post:een"));
        assert_eq!(thread_key(&it("mention", None, Some(" @Anna@M.example "), None)).as_deref(), Some("actor:anna@m.example"));
        assert_eq!(thread_key(&it("mention", None, None, Some("https://m.example/users/bob"))).as_deref(), Some("actor:bob@m.example"));
        assert_eq!(thread_key(&it("like", Some("een"), None, None)), None);
    }
}
