//! Beslissingen over wie ondertekent en wat een geverifieerde actor mag lezen:
//! `ap-signers.js`, `acting-user.js`, `BlocklistService.isBlockedAny`, en de
//! toegangsregels uit `ActivityPubService.js` (`outboxAudience`, `mayReadNote`,
//! `mayReadSentNote`, `isMoveTarget`, `isWardGuardian`).

use std::collections::HashSet;
use std::future::Future;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use url::Url;

use super::actor::list_guardians;
use super::note::note_audience;
use super::{PUBLIC, actor_id, is_truthy};
use crate::config::{Config, SignerGuard};
use crate::http::request::url_host;
use crate::js;
use crate::row::JsRow;
use crate::sites;

/// `MAX_SIGNERS`: één poging, en bij 401/403 hooguit nog één.
pub const MAX_SIGNERS: usize = 2;

#[derive(Clone, Debug, Default)]
struct ActingContext {
    slugs: HashSet<String>,
    reasons: Vec<String>,
}

tokio::task_local! {
    static ACTING: ActingContext;
}

/// `actingAs(slugs, reden, fn)` uit `acting-user.js` (additief binnen een async taak).
pub async fn acting_as<F, T>(slugs: Vec<String>, reason: &str, fut: F) -> T
where
    F: Future<Output = T>,
{
    let mut ctx = ACTING.try_with(|c| c.clone()).unwrap_or_default();
    for s in slugs {
        if !s.is_empty() {
            ctx.slugs.insert(s);
        }
    }
    ctx.reasons.push(reason.to_owned());
    ACTING.scope(ctx, fut).await
}

/// `mayActAs(slug, url)` uit `acting-user.js`.
pub fn may_act_as(cfg: &Config, slug: &str, target_url: &str) -> bool {
    if cfg.signer_guard == SignerGuard::Off {
        return true;
    }
    let ctx = ACTING.try_with(|c| c.clone()).ok();
    if ctx.as_ref().is_some_and(|c| c.slugs.contains(slug)) {
        return true;
    }
    let host = Url::parse(target_url).ok().map_or_else(|| "?".into(), |u| url_host(&u));
    let where_str = match ctx {
        Some(c) => {
            let mut who: Vec<_> = c.slugs.into_iter().collect();
            who.sort();
            let who_str = if who.is_empty() { "(niemand)".to_owned() } else { who.join(",") };
            format!("binnen {who_str} [{}]", c.reasons.join(" > "))
        }
        None => "zonder handelende gebruiker".into(),
    };
    let denied = if cfg.signer_guard == SignerGuard::Enforce { " (geweigerd)" } else { "" };
    tracing::warn!("[AP] bewaking{denied}: ondertekenen als {slug} {where_str} -> {host}");
    cfg.signer_guard != SignerGuard::Enforce
}

fn site_visible(conn: &Connection, pap: bool, slug: &str) -> bool {
    if slug.is_empty() {
        return false;
    }
    !sites::pap_site_suspended(conn, pap, slug).unwrap_or(true)
}

/// `${base}/ap/users/<slug>` -> `Some(slug)`.
pub fn local_actor_slug(base: &str, uri: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let rest = uri.strip_prefix(&format!("{base}/ap/users/"))?;
    let seg = rest.split(['/', '?', '#']).next().unwrap_or("");
    js::decode_uri_component(seg).filter(|s| !s.is_empty())
}

/// `noteOwners(uri)` uit `ap-signers.js`.
pub fn note_owners(conn: &Connection, pap: bool, base: &str, uri: &str) -> Vec<String> {
    if uri.is_empty() {
        return vec![];
    }
    let base = base.trim_end_matches('/');
    let mut out = Vec::new();
    let mut push = |slug: Option<String>| {
        if let Some(s) = slug
            && !s.is_empty()
            && !out.contains(&s)
            && site_visible(conn, pap, &s)
        {
            out.push(s);
        }
    };
    if !base.is_empty()
        && let Some(rest) = uri.strip_prefix(&format!("{base}/ap/notes/"))
    {
        let raw = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some(seg) = js::decode_uri_component(raw) {
            push(conn.query_row("SELECT site_slug FROM ap_outbox WHERE id = ?", [&seg], |r| r.get(0)).optional().ok().flatten());
            push(
                conn.query_row("SELECT s.slug FROM posts p JOIN sites s ON s.id = p.site_id WHERE p.id = ?", [&seg], |r| r.get(0))
                    .optional()
                    .ok()
                    .flatten(),
            );
        }
        return out;
    }
    if let Ok(mut st) = conn.prepare("SELECT DISTINCT slug FROM ap_timeline WHERE id = ?")
        && let Ok(rows) = st.query_map([uri], |r| r.get::<_, String>(0))
    {
        for s in rows.flatten() {
            push(Some(s));
        }
    }
    if let Ok(mut st) = conn.prepare(
        "SELECT DISTINCT s.slug FROM ap_interactions i JOIN posts p ON p.id = i.post_id JOIN sites s ON s.id = p.site_id WHERE i.object_uri = ?",
    ) && let Ok(rows) = st.query_map([uri], |r| r.get::<_, String>(0))
    {
        for s in rows.flatten() {
            push(Some(s));
        }
    }
    out
}

/// `localFollowersOf(actorUri)` uit `ap-signers.js`.
pub fn local_followers_of(conn: &Connection, pap: bool, actor_uri: &str) -> Vec<String> {
    if actor_uri.is_empty() {
        return vec![];
    }
    let vis = sites::pap_site_visible(pap, "f.slug");
    let Ok(mut st) = conn.prepare(&format!("SELECT slug FROM ap_following f WHERE actor_uri = ? AND status = 'accepted' AND {vis} ORDER BY id")) else {
        return vec![];
    };
    st.query_map([actor_uri], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// `resourceOwners(req)` uit `ap-signers.js`.
pub fn resource_owners(conn: &Connection, pap: bool, base: &str, original_url: &str) -> Vec<String> {
    let path = original_url.split(['?', '#']).next().unwrap_or("");
    if let Some(rest) = path.strip_prefix("/ap/users/") {
        let seg = rest.split('/').next().unwrap_or("");
        return match js::decode_uri_component(seg) {
            Some(s) if site_visible(conn, pap, &s) => vec![s],
            _ => vec![],
        };
    }
    if let Some(rest) = path.strip_prefix("/ap/notes/") {
        let seg = rest.split('/').next().unwrap_or("");
        if !seg.is_empty() {
            return note_owners(conn, pap, base, &format!("{}/ap/notes/{seg}", base.trim_end_matches('/')));
        }
    }
    vec![]
}

fn id_of(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) => Some(s.as_str()),
        Value::Object(m) => m.get("id").and_then(Value::as_str),
        _ => None,
    }
}

fn list_of(v: Option<&Value>) -> Vec<&Value> {
    match v {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(other) if is_truthy(other) => vec![other],
        _ => vec![],
    }
}

fn onderwerpen(conn: &Connection, pap: bool, base: &str, body: &Value) -> Vec<String> {
    if !body.is_object() {
        return vec![];
    }
    let obj_val = body.get("object");
    let obj = obj_val.filter(|v| v.is_object());
    let mut out = Vec::new();
    let mut push = |s: Option<String>| {
        if let Some(s) = s
            && !s.is_empty()
            && !out.contains(&s)
        {
            out.push(s);
        }
    };
    let note_owners_local = |u: &str| -> Vec<String> {
        let b = base.trim_end_matches('/');
        if !b.is_empty() && u.starts_with(&format!("{b}/ap/notes/")) {
            note_owners(conn, pap, b, u)
        } else {
            vec![]
        }
    };
    if let Some(u) = obj_val.and_then(id_of) {
        push(local_actor_slug(base, u));
        for s in note_owners_local(u) {
            push(Some(s));
        }
    }
    if let Some(ouder) = obj.and_then(|o| o.get("inReplyTo")).and_then(id_of) {
        for s in note_owners_local(ouder) {
            push(Some(s));
        }
    }
    for key in ["to", "cc"] {
        for v in list_of(body.get(key)) {
            if let Some(u) = id_of(v) {
                push(local_actor_slug(base, u));
            }
        }
        if let Some(o) = obj {
            for v in list_of(o.get(key)) {
                if let Some(u) = id_of(v) {
                    push(local_actor_slug(base, u));
                }
            }
        }
    }
    if let Some(o) = obj {
        for t in list_of(o.get("tag")) {
            if t.get("type").and_then(Value::as_str) == Some("Mention")
                && let Some(u) = t.get("href").and_then(id_of)
            {
                push(local_actor_slug(base, u));
            }
        }
    }
    out.into_iter().filter(|s| site_visible(conn, pap, s)).collect()
}

/// `keyFetchSigners(req, asSlug, keyActor)` uit `ap-signers.js`.
pub fn key_fetch_signers(
    conn: &Connection,
    pap: bool,
    base: &str,
    original_url: &str,
    body: Option<&Value>,
    as_slug: Option<&str>,
    key_actor: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    if let Some(s) = as_slug.filter(|s| site_visible(conn, pap, s)) {
        push(s.to_owned());
    }
    for s in resource_owners(conn, pap, base, original_url) {
        push(s);
    }
    if let Some(b) = body {
        for s in onderwerpen(conn, pap, base, b) {
            push(s);
        }
    }
    for s in local_followers_of(conn, pap, key_actor) {
        push(s);
    }
    if out.is_empty() && !pap && let Some(s) = any_signing_slug(conn, pap) && !s.is_empty() {
        out.push(s);
    }
    out.truncate(MAX_SIGNERS);
    out
}

/// `anySigningSlug()`: eerste zichtbare site (alleen buiten PAP).
pub fn any_signing_slug(conn: &Connection, pap: bool) -> Option<String> {
    let vis = sites::pap_site_visible(pap, "s.slug");
    conn.query_row(&format!("SELECT slug FROM sites s WHERE {vis} ORDER BY rowid LIMIT 1"), [], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

/// `signerInAudience(doc, slug)` uit `ap-signers.js`.
pub fn signer_in_audience(conn: &Connection, pap: bool, base: &str, doc: &Value, slug: &str) -> bool {
    if !doc.is_object() || slug.is_empty() {
        return false;
    }
    let mut addrs: Vec<&str> = Vec::new();
    for k in ["to", "cc", "bto", "bcc"] {
        for v in list_of(doc.get(k)) {
            if let Some(u) = id_of(v) {
                addrs.push(u);
            }
        }
    }
    if addrs.iter().any(|u| *u == PUBLIC || *u == "as:Public" || *u == "Public") {
        return true;
    }
    let me = actor_id(base, slug);
    if addrs.iter().any(|u| *u == me) {
        return true;
    }
    if list_of(doc.get("tag")).iter().any(|t| {
        t.get("type").and_then(Value::as_str) == Some("Mention") && t.get("href").and_then(id_of) == Some(me.as_str())
    }) {
        return true;
    }
    let auteur = match doc.get("attributedTo") {
        Some(Value::Array(a)) => a.first().and_then(id_of),
        Some(v) => id_of(v),
        None => None,
    };
    let Some(auteur) = auteur else { return false };
    addrs.iter().any(|u| u.ends_with("/followers") || u.ends_with("/followers/"))
        && local_followers_of(conn, pap, auteur).iter().any(|s| s == slug)
}

/// `isBlockedAny(actorUri)` uit `BlocklistService.js`.
pub fn is_blocked_any(conn: &Connection, actor_uri: &str) -> bool {
    if actor_uri.is_empty() {
        return false;
    }
    let domain = Url::parse(actor_uri).ok().map(|u| url_host(&u)).unwrap_or_default();
    conn.query_row(
        "SELECT 1 FROM ap_blocks WHERE (kind='actor' AND target=?) OR (kind='domain' AND target=?) LIMIT 1",
        params![actor_uri, domain],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// `isMoveTarget(slug, actorUri)` (FEP-1580).
pub fn is_move_target(conn: &Connection, slug: &str, actor_uri: &str) -> bool {
    if slug.is_empty() || actor_uri.is_empty() {
        return false;
    }
    let moved_to: Option<Option<String>> =
        conn.query_row("SELECT moved_to FROM sites WHERE slug = ?", [slug], |r| r.get(0)).optional().ok().flatten();
    matches!(moved_to, Some(Some(m)) if m == actor_uri)
}

/// `isWardGuardian(wardSlug, actorUri)`.
pub fn is_ward_guardian(conn: &Connection, ward_slug: &str, actor_uri: &str) -> bool {
    if ward_slug.is_empty() || actor_uri.is_empty() {
        return false;
    }
    list_guardians(conn, ward_slug).is_ok_and(|g| g.iter().any(|u| u == actor_uri))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxAudience {
    Public,
    Friend,
    Blocked,
}

/// `outboxAudience(slug, { bearerSlug, verifiedActor })`.
pub fn outbox_audience(conn: &Connection, slug: &str, bearer_slug: Option<&str>, verified_actor: Option<&str>) -> OutboxAudience {
    if bearer_slug == Some(slug) {
        return OutboxAudience::Friend;
    }
    let Some(actor) = verified_actor.filter(|a| !a.is_empty()) else {
        return OutboxAudience::Public;
    };
    if is_blocked_any(conn, actor) {
        return OutboxAudience::Blocked;
    }
    if is_move_target(conn, slug, actor) {
        return OutboxAudience::Friend;
    }
    let is_follower = conn
        .query_row("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?", params![slug, actor], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some();
    if is_follower || is_ward_guardian(conn, slug, actor) {
        return OutboxAudience::Friend;
    }
    OutboxAudience::Public
}

/// `mayReadNote(site, post, actorUri)`.
pub fn may_read_note(conn: &Connection, site: Option<&JsRow>, post: &JsRow, actor_uri: Option<&str>) -> bool {
    let aud = note_audience(post);
    if aud == "public" {
        return true;
    }
    let (Some(site), Some(actor)) = (site, actor_uri.filter(|a| !a.is_empty())) else {
        return false;
    };
    let slug = site.str("slug").unwrap_or_default();
    if is_move_target(conn, &slug, actor) {
        return true;
    }
    if aud == "direct" {
        return false;
    }
    let blocked_actor = conn
        .query_row(
            "SELECT 1 FROM ap_blocks WHERE slug = ? AND kind = 'actor' AND target = ?",
            params![slug, actor],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some();
    if blocked_actor {
        return false;
    }
    if let Ok(u) = Url::parse(actor) {
        let host = url_host(&u);
        let blocked_domain = conn
            .query_row(
                "SELECT 1 FROM ap_blocks WHERE slug = ? AND kind = 'domain' AND target = ?",
                params![slug, host],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();
        if blocked_domain {
            return false;
        }
    }
    conn.query_row("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?", params![slug, actor], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// `mayReadSentNote(row, actorUri)` (uit `ActivityPubService.js` + `ap/thread.rs`).
pub fn may_read_sent_note(conn: &Connection, row: &JsRow, actor_uri: Option<&str>) -> bool {
    let vis = row.or("visibility").unwrap_or_else(|| "public".into());
    if vis != "direct" && vis != "friends" {
        return true;
    }
    let Some(actor) = actor_uri.filter(|a| !a.is_empty()) else {
        return false;
    };
    if row.or("to_actor").as_deref() == Some(actor) {
        return true;
    }
    if vis == "direct" {
        let raw = row.or("to_actors").unwrap_or_else(|| "[]".into());
        return serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| v.as_array().map(|a| a.iter().any(|x| x.as_str() == Some(actor))))
            .unwrap_or(false);
    }
    let slug = row.str("site_slug").unwrap_or_default();
    conn.query_row("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?", params![slug, actor], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn publiek_herkennen_voor_ondertekenaar() {
        let conn = Connection::open_in_memory().unwrap();
        let pub_doc = json!({ "to": [PUBLIC] });
        assert!(signer_in_audience(&conn, false, "https://klonkt.test", &pub_doc, "kid"));
        let direct = json!({ "to": ["https://klonkt.test/ap/users/kid"] });
        assert!(signer_in_audience(&conn, false, "https://klonkt.test", &direct, "kid"));
        assert!(!signer_in_audience(&conn, false, "https://klonkt.test", &direct, "oma"));
        let mentioned = json!({ "tag": [{ "type": "Mention", "href": "https://klonkt.test/ap/users/kid" }] });
        assert!(signer_in_audience(&conn, false, "https://klonkt.test", &mentioned, "kid"));
    }

    #[test]
    fn sent_note_met_ontvangers() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("CREATE TABLE ap_followers (slug TEXT, actor_uri TEXT)", []).unwrap();
        conn.execute("INSERT INTO ap_followers VALUES ('kid', 'https://elders.example/u/ann')", []).unwrap();
        let mut dm = JsRow::default();
        dm.set("visibility", rusqlite::types::Value::Text("direct".into()));
        dm.set("to_actors", rusqlite::types::Value::Text("[\"https://elders.example/u/bob\"]".into()));
        assert!(may_read_sent_note(&conn, &dm, Some("https://elders.example/u/bob")));
        assert!(!may_read_sent_note(&conn, &dm, Some("https://elders.example/u/ann")));

        let mut friends = JsRow::default();
        friends.set("visibility", rusqlite::types::Value::Text("friends".into()));
        friends.set("site_slug", rusqlite::types::Value::Text("kid".into()));
        assert!(may_read_sent_note(&conn, &friends, Some("https://elders.example/u/ann")));
        assert!(!may_read_sent_note(&conn, &friends, Some("https://elders.example/u/bob")));
    }
}
