//! De actor van een site en wat erbij hoort: `buildActor`, `channelUrls`,
//! `getOrCreateKeys`, de guardianship-velden, en de verrijkte verwijzingen naar
//! volgers (`actorDisplay`, `buildActorRef`).
//!
//! Uit services/ActivityPubService.js, services/ap-transport.js,
//! services/guardianship/relations.js, services/music/index.js en
//! services/ThemeService.js.

use std::sync::LazyLock;

use regex::Regex;
use rsa::RsaPrivateKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::{CONTEXT, actor_id, artist_url, is_truthy};
use crate::js;
use crate::row::JsRow;
use crate::themes::Themes;

/// Wat [`build_actor`] van buiten nodig heeft.
pub struct ActorEnv<'a> {
    pub base: &'a str,
    pub pap: bool,
    pub themes: &'a Themes,
}

/// `getOrCreateKeys(slug)`: de RSA-sleutels van een actor, bij de eerste vraag
/// gemaakt (2048 bits, SPKI en PKCS#8 in PEM, zoals Node ze schrijft).
pub fn get_or_create_keys(conn: &Connection, slug: &str) -> rusqlite::Result<(String, String)> {
    let select = |conn: &Connection| {
        conn.query_row("SELECT public_pem, private_pem FROM ap_keys WHERE slug = ?", params![slug], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()
    };
    if let Some(keys) = select(conn)? {
        return Ok(keys);
    }
    let private = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).expect("een RSA-sleutel maken");
    let public_pem = private.to_public_key().to_public_key_pem(LineEnding::LF).expect("SPKI-PEM");
    let private_pem = private.to_pkcs8_pem(LineEnding::LF).expect("PKCS#8-PEM").to_string();
    conn.execute(
        "INSERT OR IGNORE INTO ap_keys (slug, public_pem, private_pem, created_at) VALUES (?,?,?,CURRENT_TIMESTAMP)",
        params![slug, public_pem, private_pem],
    )?;
    Ok(select(conn)?.unwrap_or((public_pem, private_pem)))
}

/// `listGuardians(slug)`: de geaccepteerde guardians van een lokale ward, de
/// nieuwste eerst.
pub fn list_guardians(conn: &Connection, slug: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT other_uri FROM ap_guardianships WHERE slug=? AND role=? AND status='accepted' ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![slug, "ward"], |r| r.get::<_, String>(0))?;
    rows.collect()
}

fn is_guardian(conn: &Connection, slug: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM ap_guardianships WHERE slug=? AND role=? AND status='accepted' LIMIT 1",
            params![slug, "guardian"],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// `actorProps(id, slug)` uit guardianship/relations.js (FEP-633c §2).
fn guardianship_props(conn: &Connection, id: &str, slug: &str, out: &mut Map<String, Value>) -> rusqlite::Result<()> {
    out.insert(
        "shaer:queues".into(),
        json!({
            "offers": format!("{id}/queues/offers"),
            "follows": format!("{id}/queues/follows"),
            "outgoingFollows": format!("{id}/queues/outgoing-follows"),
            "wards": format!("{id}/queues/wards"),
            "guardians": format!("{id}/queues/guardians"),
            "help": format!("{id}/queues/help"),
        }),
    );
    out.insert("shaer:log".into(), format!("{id}/log").into());
    let guardians = list_guardians(conn, slug)?;
    if !guardians.is_empty() {
        out.insert("shaer:guardians".into(), json!(guardians));
    } else if is_guardian(conn, slug)? {
        out.insert("shaer:isGuardian".into(), true.into());
    }
    Ok(())
}

/// `channelCategory(site)`: 'music' zodra er een opengezette track is. Een
/// fout telt als geen muziek, zoals in Node.
fn channel_category(conn: &Connection, site: &JsRow) -> Option<&'static str> {
    conn.query_row(
        "SELECT 1 FROM audio_tracks WHERE site_id = ? AND fedi_open = 1 LIMIT 1",
        params![site.value("id")],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .map(|_| "music")
}

/// `channelUrls(base, site)`: de webpagina en, voor de hoofdsite, de RSS-feed.
/// `site` draagt `primary_slug`, zoals de route hem erop zette.
/// Zonder `primary_slug` op de rij is geen enkele site de hoofdsite: zo leest
/// de outbox het, met de kale rij uit `publicSite`.
pub fn channel_urls(base: &str, pap: bool, site: &JsRow) -> Vec<Value> {
    let slug = site.str("slug").unwrap_or_default();
    if pap {
        return vec![json!({ "type": "Link", "href": actor_id(base, &slug), "mediaType": "application/activity+json" })];
    }
    let primary = site.str("primary_slug").is_some_and(|p| p == slug);
    let page = if primary {
        format!("{base}/")
    } else {
        format!("{base}/user/{}", js::encode_uri_component(&slug))
    };
    let mut out = vec![json!({ "type": "Link", "href": page, "mediaType": "text/html" })];
    if primary {
        out.push(json!({ "type": "Link", "href": format!("{base}/feed.xml"), "mediaType": "application/rss+xml" }));
    }
    out
}

/// Een pad op deze server absoluut maken, zoals buildActor dat met de
/// profielfoto doet (`/^https?:/` zonder i: `HTTP:` telt als pad).
pub fn absolute(base: &str, u: &str) -> String {
    if u.starts_with("http:") || u.starts_with("https:") {
        u.to_owned()
    } else {
        format!("{base}{}{u}", if u.starts_with('/') { "" } else { "/" })
    }
}

/// `JSON.parse(row[col] || '[]')`, of `None` waar JSON.parse een fout gooit.
fn parse_json_column(site: &JsRow, col: &str) -> Option<Value> {
    let raw = site.or(col).unwrap_or_else(|| "[]".into());
    serde_json::from_str(&raw).ok()
}

/// De `esc` uit buildActor: alleen `<`, `>` en `&`.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `buildActor(base, site)`. `site` is de rij uit `publicSite`, met
/// `primary_slug` erop gezet.
pub fn build_actor(conn: &Connection, env: &ActorEnv<'_>, site: &JsRow) -> rusqlite::Result<Value> {
    static HTTP_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
    static HTTP_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?:").unwrap());

    let base = env.base;
    let slug = site.str("slug").unwrap_or_default();
    let id = actor_id(base, &slug);
    let (public_pem, _) = get_or_create_keys(conn, &slug)?;
    let is_ward = list_guardians(conn, &slug).map(|g| !g.is_empty()).unwrap_or(false);

    let mut a = Map::new();
    a.insert("@context".into(), CONTEXT.clone());
    a.insert("id".into(), id.clone().into());
    a.insert("type".into(), "Person".into());
    a.insert("preferredUsername".into(), slug.clone().into());
    a.insert("name".into(), site.or("title").unwrap_or_else(|| slug.clone()).into());
    a.insert("summary".into(), site.or("tagline").or_else(|| site.or("description")).unwrap_or_default().into());
    a.insert("url".into(), Value::Array(channel_urls(env.base, env.pap, site)));
    if let Some(category) = channel_category(conn, site) {
        a.insert("category".into(), category.into());
    }
    a.insert("manuallyApprovesFollowers".into(), (is_ward || site.truthy("approve_followers")).into());
    a.insert("discoverable".into(), true.into());
    a.insert("inbox".into(), format!("{id}/inbox").into());
    a.insert("outbox".into(), format!("{id}/outbox").into());
    a.insert("followers".into(), format!("{id}/followers").into());
    a.insert("following".into(), format!("{id}/following").into());
    a.insert("shaer:followRequests".into(), format!("{id}/follow-requests").into());
    a.insert("shaer:sentFollowRequests".into(), format!("{id}/sent-follow-requests").into());
    a.insert("featured".into(), format!("{id}/featured").into());
    if !env.pap {
        a.insert("streams".into(), json!([format!("{id}/tracks"), format!("{id}/playlists")]));
    }
    a.insert("blocked".into(), format!("{id}/blocked").into());
    a.insert("liked".into(), format!("{id}/liked").into());
    a.insert("migration".into(), format!("{id}/migration").into());
    a.insert("moves".into(), format!("{id}/moves").into());
    a.insert("shaer:door".into(), json!({ "id": format!("{id}/door"), "type": "shaer:Door" }));
    a.insert("shaer:openDoors".into(), format!("{id}/openDoors").into());
    guardianship_props(conn, &id, &slug, &mut a)?;
    if let Some(m) = site.or("layout").and_then(|l| env.themes.get(&l)) {
        a.insert(
            "shaer:theme".into(),
            json!({
                "type": "shaer:Theme",
                "id": format!("{base}{}", m.manifest_url()),
                "name": m.name,
                "shaer:version": m.version,
                "shaer:contract": m.contract,
            }),
        );
    }
    a.insert(
        "endpoints".into(),
        json!({
            "sharedInbox": format!("{base}/ap/inbox"),
            "oauthAuthorizationEndpoint": format!("{base}/oauth/authorize"),
            "oauthTokenEndpoint": format!("{base}/oauth/token"),
            "uploadMedia": format!("{id}/uploadMedia"),
            "shaer:identityProofs": format!("{id}/identityProofs"),
        }),
    );
    a.insert("publicKey".into(), json!({ "id": format!("{id}#main-key"), "owner": id, "publicKeyPem": public_pem }));

    if let Some(photo) = site.or("profile_photo") {
        a.insert("icon".into(), json!({ "type": "Image", "url": absolute(base, &photo) }));
    }
    if site.truthy("created_at") {
        if let Some(published) = js::sql_date_iso(site.value("created_at")) {
            a.insert("published".into(), published.into());
        }
    }
    // FEP-7628: vroegere identiteiten, alleen http(s) en niet de actor zelf.
    if let Some(Value::Array(aka)) = parse_json_column(site, "ap_aliases") {
        let clean: Vec<Value> = aka
            .into_iter()
            .filter(|u| u.as_str().is_some_and(|s| HTTP_URL.is_match(s) && s != id))
            .collect();
        if !clean.is_empty() {
            a.insert("alsoKnownAs".into(), Value::Array(clean));
        }
    }
    if let Some(moved) = site.or("moved_to").filter(|m| HTTP_URL.is_match(m)) {
        a.insert("movedTo".into(), moved.into());
    }
    if let Some(mb) = site.str("mb_artist_id").and_then(|m| artist_url(&m)) {
        a.insert("sameAs".into(), mb.into());
    }
    // Profiellinks als PropertyValue (rel=me), dan de identiteitsbewijzen.
    if let Some(Value::Array(links)) = parse_json_column(site, "profile_links") {
        let rows: Vec<Value> = links
            .iter()
            .filter_map(|l| {
                let l = l.as_object()?;
                let url = l.get("url").filter(|u| is_truthy(u)).map(js::to_js_string)?;
                if !HTTP_SCHEME.is_match(&url) {
                    return None;
                }
                let platform = l.get("platform").filter(|p| is_truthy(p)).map(js::to_js_string);
                let shown = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(&url);
                Some(json!({
                    "type": "PropertyValue",
                    "name": esc(platform.as_deref().unwrap_or("Link")),
                    "value": format!(
                        "<a href=\"{}\" rel=\"me nofollow noopener\" target=\"_blank\">{}</a>",
                        esc(&url).replace('"', "&quot;"),
                        esc(shown)
                    ),
                }))
            })
            .collect();
        if !rows.is_empty() {
            a.insert("attachment".into(), Value::Array(rows));
        }
    }
    if let Some(Value::Array(proofs)) = parse_json_column(site, "identity_proofs") {
        if !proofs.is_empty() {
            let mut all = match a.remove("attachment") {
                Some(Value::Array(rows)) => rows,
                _ => Vec::new(),
            };
            all.extend(proofs.into_iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("VerifiableIdentityStatement")));
            a.insert("attachment".into(), Value::Array(all));
        }
    }
    // Wie vertrekt (shaer-5k8g) houdt alleen een adres over: genoeg om zijn
    // Move en Delete te controleren, en niets dat nog iets over hem zegt.
    if crate::sites::pap_site_suspended(conn, env.pap, &slug)? {
        return Ok(bare_actor(a));
    }
    Ok(Value::Object(a))
}

const BARE_ACTOR_KEYS: &[&str] = &[
    "@context", "id", "type", "preferredUsername", "manuallyApprovesFollowers",
    "inbox", "outbox", "followers", "following", "endpoints", "publicKey",
    "alsoKnownAs", "movedTo",
];

fn bare_actor(mut actor: Map<String, Value>) -> Value {
    let mut out = Map::new();
    for k in BARE_ACTOR_KEYS {
        if let Some(v) = actor.shift_remove(*k) {
            out.insert((*k).to_owned(), v);
        }
    }
    Value::Object(out)
}

/// `buildDepartedActor(base, slug)`: kaal adres zolang Delete onderweg kan
/// zijn (`ap_keys` nog aanwezig), anders `None` (`404`/`410`).
pub fn build_departed_actor(conn: &Connection, base: &str, slug: &str) -> rusqlite::Result<Option<Value>> {
    let key = conn
        .query_row("SELECT public_pem FROM ap_keys WHERE slug = ?", params![slug], |r| r.get::<_, String>(0))
        .optional()?;
    let Some(public_pem) = key else { return Ok(None) };
    let id = actor_id(base, slug);
    let mut out = Map::new();
    out.insert("@context".into(), CONTEXT.clone());
    out.insert("id".into(), id.clone().into());
    out.insert("type".into(), "Person".into());
    out.insert("preferredUsername".into(), slug.into());
    out.insert("inbox".into(), format!("{id}/inbox").into());
    out.insert("outbox".into(), format!("{id}/outbox").into());
    out.insert("publicKey".into(), json!({ "id": format!("{id}#main-key"), "owner": id, "publicKeyPem": public_pem }));
    Ok(Some(Value::Object(out)))
}

/// `deriveHandle(actorUri)`: `@laatste-padsegment@host`.
pub fn derive_handle(uri: &str) -> String {
    match url::Url::parse(uri) {
        Ok(u) => {
            let seg = u.path().split('/').filter(|s| !s.is_empty()).next_back().unwrap_or("");
            format!("@{seg}@{}", crate::http::request::url_host(&u))
        }
        Err(_) => uri.to_owned(),
    }
}

/// `actorDisplay(slug, uri)`: naam, handle en avatar uit wat we al weten.
pub(crate) fn actor_display(conn: &Connection, slug: &str, uri: &str) -> (Option<String>, String, Option<String>) {
    let queries: [(&str, bool); 5] = [
        ("SELECT name, handle, icon FROM ap_followers WHERE slug = ?1 AND actor_uri = ?2", true),
        ("SELECT name, handle, icon FROM ap_following WHERE slug = ?1 AND actor_uri = ?2", true),
        ("SELECT actor_name AS name, actor_handle AS handle, actor_icon AS icon FROM ap_interactions WHERE actor_uri = ?1 AND (actor_name IS NOT NULL OR actor_icon IS NOT NULL) ORDER BY created_at DESC LIMIT 1", false),
        ("SELECT author_name AS name, author_handle AS handle, author_icon AS icon FROM ap_timeline WHERE author_uri = ?1 AND (author_name IS NOT NULL OR author_icon IS NOT NULL) LIMIT 1", false),
        ("SELECT actor_name AS name, actor_handle AS handle, actor_icon AS icon FROM ap_mentions WHERE actor_uri = ?1 AND (actor_name IS NOT NULL OR actor_icon IS NOT NULL) ORDER BY created_at DESC LIMIT 1", false),
    ];
    for (sql, with_slug) in queries {
        let row = if with_slug {
            conn.query_row(sql, params![slug, uri], JsRow::from_row).optional()
        } else {
            conn.query_row(sql, params![uri], JsRow::from_row).optional()
        };
        // Een fout breekt de hele reeks af, zoals de ene try om alles in Node.
        let Ok(row) = row else { break };
        if let Some(r) = row.filter(|r| r.truthy("name") || r.truthy("icon")) {
            return (r.str("name"), r.or("handle").unwrap_or_else(|| derive_handle(uri)), r.str("icon"));
        }
    }
    (None, derive_handle(uri), None)
}

/// `buildActorRef(slug, uri)`: een actor-verwijzing met naam en avatar, voor de
/// eigenaar die erom vraagt (FEP-9876).
pub fn build_actor_ref(conn: &Connection, slug: &str, uri: &str) -> Value {
    let (name, handle, icon) = actor_display(conn, slug, uri);
    let user = handle.strip_prefix('@').map(|h| h.split('@').next().unwrap_or("").to_owned());
    let mut out = Map::new();
    out.insert("id".into(), uri.into());
    out.insert("type".into(), "Person".into());
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        out.insert("name".into(), n.into());
    }
    if let Some(u) = user.filter(|u| !u.is_empty()) {
        out.insert("preferredUsername".into(), u.into());
    }
    if let Some(i) = icon.filter(|i| !i.is_empty()) {
        out.insert("icon".into(), json!({ "type": "Image", "url": i }));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_handle_uit_de_uri() {
        assert_eq!(derive_handle("https://m.example/users/kid"), "@kid@m.example");
        assert_eq!(derive_handle("https://m.example:8443/@kid/"), "@@kid@m.example:8443");
        assert_eq!(derive_handle("geen uri"), "geen uri");
    }

    #[test]
    fn datums_als_getal_zijn_milliseconden() {
        use rusqlite::types::Value as Sql;
        assert_eq!(js::sql_date_iso(&Sql::Integer(0)).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(js::sql_date_iso(&Sql::Real(1.5e15)), None, "voorbij het jaar 9999 schrijft JS een ander formaat");
    }
}
