//! De outbox: wat een site heeft uitgebracht, posts en open tracks door elkaar
//! op datum. Uit ActivityPubService.js (`outboxSlice`, `buildOutbox`,
//! `buildCreate`, `selfAuthor`, `actorObject`, `quoteObject`,
//! `previewObject`) en ap-timeline.js (`timelineQuote`, `timelineEmbed`).
//!
//! De DM's voor een ondertekende lezer (`dmVoor`) en de rauwe inhoud voor de
//! instantie waar een account naartoe verhuisde (FEP-1580) hangen aan een
//! HTTP-signature en komen met stap 5.

use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Value, json};

use super::actor::{absolute, channel_urls, list_guardians};
use super::music::{HostPosts, TRACK_COLUMNS, build_track_create, iso_sql, sql_json, track_host_posts};
use super::note::{NoteEnv, build_note, build_reply_note};
use super::text::{Obj, player_url_for};
use super::{CONTEXT, PAGE_SIZE, Paging, actor_id, is_truthy, note_id, paged_collection};
use crate::row::JsRow;
use crate::{js, sites};

/// Eén pagina van de outbox, in SQL: de rijen zelf en het totaal.
pub struct Slice {
    pub posts: Vec<JsRow>,
    pub tracks: Vec<JsRow>,
    pub dms: Vec<JsRow>,
    pub total: f64,
}

/// `outboxSlice(siteId, { fanOnly, metDirect, offset, limit })`.
pub fn outbox_slice(conn: &Connection, site_id: &rusqlite::types::Value, fan_only: bool, met_direct: bool, offset: f64) -> rusqlite::Result<Slice> {
    outbox_slice_for(conn, site_id, fan_only, met_direct, None, offset)
}

/// `outboxSlice(siteId, { fanOnly, metDirect, dmVoor, offset, limit })`: één offset
/// over de UNION van posts, open tracks en directe berichten voor `dm_voor`.
pub fn outbox_slice_for(
    conn: &Connection,
    site_id: &rusqlite::types::Value,
    fan_only: bool,
    met_direct: bool,
    dm_voor: Option<&str>,
    offset: f64,
) -> rusqlite::Result<Slice> {
    // Een vriend ziet de vriendenposts; een post voor alleen de mensen erin
    // alleen wie de maker IS (metDirect). Voor een vreemde de gedeelde regel en
    // niet alleen fan_only: haalt iemand dat vinkje op het web van een direct
    // bericht af, dan stond de tekst hier openbaar (shaer-5c9y).
    let fan_clause = if !fan_only {
        format!("AND {}", klonkt_storage::access_sql::openbaar_sql("p."))
    } else if met_direct {
        String::new()
    } else {
        "AND COALESCE(p.ap_visibility, '') <> 'direct'".to_owned()
    };
    let dm_slug: Option<String> = match dm_voor.filter(|v| !v.is_empty()) {
        Some(_) => conn.query_row("SELECT slug FROM sites WHERE id = ?", [site_id], |r| r.get(0)).optional()?,
        None => None,
    };
    let dm_leg = if dm_slug.is_some() {
        format!(
            "\n    UNION ALL\n    SELECT 'dm', o.id, {} FROM ap_outbox o WHERE o.site_slug = ? AND o.visibility = 'direct'\n      AND (o.to_actor = ? OR EXISTS (SELECT 1 FROM json_each(COALESCE(o.to_actors, '[]')) j WHERE j.value = ?))",
            iso_sql("o.created_at")
        )
    } else {
        String::new()
    };
    let union = format!(
        "
    SELECT 'post' AS soort, p.id AS id, {} AS wanneer
      FROM posts p WHERE p.site_id = ? AND p.status = 'published' {fan_clause}
    UNION ALL
    SELECT 'track', t.id, t.created_at
      FROM audio_tracks t WHERE t.site_id = ? AND t.fedi_open = 1{dm_leg}",
        iso_sql("COALESCE(p.published_at, p.created_at)")
    );
    let page = || -> rusqlite::Result<(f64, Vec<(String, rusqlite::types::Value)>)> {
        let mut args: Vec<rusqlite::types::Value> = vec![site_id.clone(), site_id.clone()];
        if let (Some(slug), Some(actor)) = (&dm_slug, dm_voor) {
            args.push(rusqlite::types::Value::Text(slug.clone()));
            args.push(rusqlite::types::Value::Text(actor.to_owned()));
            args.push(rusqlite::types::Value::Text(actor.to_owned()));
        }
        let total: i64 = conn.query_row(&format!("SELECT COUNT(*) n FROM ({union})"), params_from_iter(args.clone()), |r| r.get(0))?;
        let mut stmt = conn.prepare(&format!("SELECT soort, id FROM ({union}) ORDER BY wanneer DESC LIMIT ? OFFSET ?"))?;
        // Getallen zoals JavaScript ze bindt: een te grote offset is voor
        // SQLite geen geheel getal meer, en dan faalt de query.
        args.push(rusqlite::types::Value::Real(PAGE_SIZE));
        args.push(rusqlite::types::Value::Real(offset.max(0.0)));
        let rows = stmt
            .query_map(params_from_iter(args), |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((total as f64, rows))
    };
    let Ok((total, rows)) = page() else { return Ok(Slice { posts: vec![], tracks: vec![], dms: vec![], total: 0.0 }) };
    let ids = |kind: &str| rows.iter().filter(|(k, _)| k == kind).map(|(_, id)| id.clone()).collect::<Vec<_>>();
    let holes = |n: usize| vec!["?"; n].join(",");
    let (post_ids, track_ids, dm_ids) = (ids("post"), ids("track"), ids("dm"));
    let fetch = |sql: String, args: Vec<rusqlite::types::Value>| -> rusqlite::Result<Vec<JsRow>> {
        if args.is_empty() {
            return Ok(vec![]);
        }
        let mut stmt = conn.prepare(&sql)?;
        let out = stmt.query_map(params_from_iter(args), JsRow::from_row)?.collect();
        out
    };
    // Alle kolommen, zoals /ap/notes/:id: de outbox en de losse Note zijn
    // hetzelfde object.
    let posts = fetch(format!("SELECT * FROM posts WHERE id IN ({})", holes(post_ids.len())), post_ids)?;
    let tracks = fetch(
        format!(
            "SELECT {TRACK_COLUMNS}
       FROM audio_tracks t JOIN media m ON m.id = t.media_id
      WHERE t.id IN ({})",
            holes(track_ids.len())
        ),
        track_ids,
    )?;
    let dms = fetch(format!("SELECT * FROM ap_outbox WHERE id IN ({})", holes(dm_ids.len())), dm_ids)?;
    Ok(Slice { posts, tracks, dms, total })
}

/// `buildSentCreate(base, site, row)`: een van onze verzonden antwoorden/DM's als Create.
pub fn build_sent_create(conn: &Connection, env: &NoteEnv<'_>, site: &JsRow, row: &JsRow) -> rusqlite::Result<Value> {
    let note = build_reply_note(conn, env, site, row)?;
    let mut c = Obj::new();
    c.set("@context", CONTEXT.clone())
        .set("id", format!("{}#create", js::to_js_string(&note["id"])))
        .set("type", "Create")
        .set("actor", actor_id(env.base, &site.str("slug").unwrap_or_default()))
        .opt("published", note.get("published").cloned())
        .opt("to", note.get("to").cloned())
        .opt("cc", note.get("cc").cloned())
        .set("object", note);
    Ok(c.build())
}

/// `buildCreate(base, site, post)`: een post als Create.
pub fn build_create(conn: &Connection, env: &NoteEnv<'_>, site: &JsRow, post: &JsRow) -> rusqlite::Result<Value> {
    let note = build_note(conn, env, site, post)?;
    let mut c = Obj::new();
    c.set("@context", CONTEXT.clone())
        .set("id", format!("{}#create", js::to_js_string(&note["id"])))
        .set("type", "Create")
        .set("actor", actor_id(env.base, &site.str("slug").unwrap_or_default()))
        .opt("published", note.get("published").cloned())
        .opt("to", note.get("to").cloned())
        .opt("cc", note.get("cc").cloned())
        .set("object", note);
    Ok(c.build())
}

/// `Date.parse(x.published || 0) || 0`. Zonder `published` parseert V8 "0"
/// als 1 januari 2000, lokale tijd.
fn when(item: &Value) -> f64 {
    let ms = |s: &str| js::date_parse(s).map_or(0.0, |t| t.as_millisecond() as f64);
    match item.get("published") {
        Some(p) if is_truthy(p) => ms(&js::to_js_string(p)),
        _ => ms("2000-01-01 00:00:00"),
    }
}

/// `buildOutbox(base, site, posts, tracks, { page, totalItems, alGesneden })`:
/// nieuwste eerst, een stabiele sortering zoals Array.prototype.sort.
pub fn build_outbox(
    conn: &Connection,
    env: &NoteEnv<'_>,
    site: &JsRow,
    slice: &Slice,
    page: Option<f64>,
) -> rusqlite::Result<Value> {
    let id = format!("{}/outbox", actor_id(env.base, &site.str("slug").unwrap_or_default()));
    let mut items = slice.posts.iter().map(|p| build_create(conn, env, site, p)).collect::<rusqlite::Result<Vec<_>>>()?;
    for dm in &slice.dms {
        items.push(build_sent_create(conn, env, site, dm)?);
    }
    if !slice.tracks.is_empty() {
        // Eén zoekopdracht voor alle tracks samen, niet per stuk.
        let hosts: HostPosts = if site.truthy("id") { track_host_posts(conn, site.value("id"))? } else { HostPosts::new() };
        for r in &slice.tracks {
            items.push(build_track_create(conn, env.base, site, r, Some(&hosts))?);
        }
    }
    let mut keyed: Vec<(f64, Value)> = items.into_iter().map(|v| (when(&v), v)).collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0));
    let items = keyed.into_iter().map(|(_, v)| v).collect();
    Ok(paged_collection(&id, items, Paging { total_items: Some(slice.total), page, already_sliced: true, ..Default::default() }))
}

/// De rij met `primary_slug`, zoals `channelUrls` hem leest: staat hij er niet
/// op, dan de site met `is_primary = 1`. Zonder werd de byline van de
/// hoofdsite `/user/<slug>`, een pagina die er niet meer is (shaer-o4xw).
pub fn with_primary_slug(conn: &Connection, site: &JsRow) -> rusqlite::Result<JsRow> {
    let mut row = site.clone();
    if !row.has("primary_slug") {
        let slug: Option<String> =
            conn.query_row("SELECT slug FROM sites WHERE is_primary = 1", [], |r| r.get(0)).optional()?;
        row.set("primary_slug", slug.map(rusqlite::types::Value::Text).unwrap_or(rusqlite::types::Value::Null));
    }
    Ok(row)
}

/// `selfAuthor(base, site)`: de eigen naam, handle, pagina en avatar. Geef
/// de rij door [`with_primary_slug`].
pub fn self_author(base: &str, pap: bool, site: &JsRow) -> Map<String, Value> {
    let slug = site.str("slug").unwrap_or_default();
    let mut out = Map::new();
    out.insert("name".into(), if site.truthy("title") { sql_json(site.value("title")) } else { json!(slug) });
    let host = base.strip_prefix("https://").or_else(|| base.strip_prefix("http://")).unwrap_or(base);
    out.insert("handle".into(), format!("@{slug}@{host}").into());
    out.insert("url".into(), channel_urls(base, pap, site).swap_remove(0)["href"].clone());
    if site.truthy("profile_photo") {
        out.insert("icon".into(), absolute(base, &site.str("profile_photo").unwrap_or_default()).into());
    }
    out
}

/// `obj[key]` op een geparste JSON-waarde: alleen een object heeft velden.
fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(key))
}

fn truthy_field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    field(v, key).filter(|x| is_truthy(x))
}

/// `emojiTagsFromMap(emojis)`: FEP-9098 Emoji-tags uit `{shortcode: url}`.
/// `Object.entries` op wat er ook staat: een array of tekst geeft zijn indexen.
fn emoji_tags(emojis: Option<&Value>) -> Option<Value> {
    let entries: Vec<(String, Value)> = match emojis {
        Some(Value::Object(m)) => js::js_keys(m).into_iter().map(|k| (k.clone(), m[k].clone())).collect(),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        Some(Value::String(s)) => s
            .encode_utf16()
            .enumerate()
            .map(|(i, u)| (i.to_string(), Value::String(String::from_utf16_lossy(&[u]))))
            .collect(),
        _ => vec![],
    };
    let tags: Vec<Value> = entries
        .into_iter()
        .filter(|(name, url)| !name.is_empty() && is_truthy(url))
        .map(|(name, url)| json!({ "type": "Emoji", "name": name, "icon": { "type": "Image", "url": url } }))
        .collect();
    (!tags.is_empty()).then_some(Value::Array(tags))
}

/// `actorObject(uri, info)`: een actor ingesloten in `attributedTo`, of de kale
/// URI als we niets van hem weten. `None` is `undefined`.
pub fn actor_object(uri: Option<Value>, info: &Map<String, Value>) -> Option<Value> {
    let uri = uri.filter(is_truthy)?;
    let get = |k: &str| info.get(k).filter(|v| is_truthy(v));
    if get("name").is_none() && get("handle").is_none() && get("icon").is_none() && get("url").is_none() {
        return Some(uri);
    }
    let mut o = Obj::new();
    o.set("id", uri).set("type", "Person");
    o.opt("name", get("name").cloned());
    let handle = get("handle").map(js::to_js_string).unwrap_or_default();
    let local = handle.strip_prefix('@').unwrap_or(&handle).split('@').next().unwrap_or_default().to_owned();
    if !local.is_empty() {
        o.set("preferredUsername", local);
    }
    if let Some(icon) = get("icon") {
        o.set("icon", json!({ "type": "Image", "url": icon }));
    }
    o.opt("url", get("url").cloned());
    o.opt("tag", emoji_tags(info.get("emojis")));
    Some(o.build())
}

/// Een fout die Node als TypeError gooide (`.filter` op iets dat geen array
/// is). Daar bleef het verzoek dan hangen; hier wordt het een 500.
fn type_error() -> rusqlite::Error {
    rusqlite::Error::UserFunctionError("TypeError: not a function".into())
}

/// `(xs || [])` als array, of een TypeError voor iets anders dat waar is.
fn js_array(v: Option<&Value>) -> rusqlite::Result<&[Value]> {
    match v {
        Some(Value::Array(a)) => Ok(a),
        Some(x) if is_truthy(x) => Err(type_error()),
        _ => Ok(&[]),
    }
}

/// `JSON.parse(s)` als het een object (of array) is, anders niets.
fn parse_object(s: &rusqlite::types::Value) -> Option<Value> {
    let rusqlite::types::Value::Text(t) = s else { return None };
    match serde_json::from_str::<Value>(t).ok()? {
        v @ (Value::Object(_) | Value::Array(_)) => Some(v),
        _ => None,
    }
}

/// `canonicalLocalNoteId(base, uri)`: het post-id als `uri` precies de
/// note-URL van deze server is.
fn canonical_local_note_id(base: &str, uri: Option<&Value>) -> Option<String> {
    static PATH: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^/ap/notes/([^/]+)$").unwrap());
    let Some(Value::String(uri)) = uri else { return None };
    if base.is_empty() {
        return None;
    }
    let url = url::Url::parse(uri).ok()?;
    let raw = PATH.captures(url.path()).map(|c| c[1].to_owned()).unwrap_or_default();
    let id = js::decode_uri_component(&raw)?;
    let ours = url::Url::parse(&note_id(base, &id)).ok()?;
    (!id.is_empty() && url.as_str() == ours.as_str()).then_some(id)
}

/// Wat `quoteObject` en de PAP-schorsing nodig hebben.
pub struct QuoteEnv<'a> {
    pub pap: bool,
    /// `PUBLIC_BASE_URL` zonder slash erachter: daar kijkt Node, niet naar
    /// het adres van het verzoek.
    pub public_base: &'a str,
}

/// `quoteObject(quoteJson)`: de geciteerde post als Note (FEP-044f), uit de
/// momentopname die bij het publiceren is opgeslagen.
pub fn quote_object(conn: &Connection, env: &QuoteEnv<'_>, quote_json: &rusqlite::types::Value) -> rusqlite::Result<Option<Value>> {
    let Some(q) = parse_object(quote_json) else { return Ok(None) };
    if env.pap {
        let author_url = field(&q, "author").and_then(|a| field(a, "url"));
        let actor_slug = match author_url {
            Some(Value::String(u)) => sites::local_actor_slug(Some(env.public_base), u),
            _ => None,
        };
        if let Some(slug) = actor_slug {
            if sites::pap_site_suspended(conn, true, &slug)? {
                return Ok(None);
            }
        }
        if let Some(id) = canonical_local_note_id(env.public_base, field(&q, "url")) {
            if sites::pap_note_suspended(conn, true, &id)? {
                return Ok(None);
            }
        }
    }
    let url = field(&q, "url").cloned();
    let mut note = Obj::new();
    note.set("type", "Note").opt("id", url.clone()).opt("url", url.clone());
    note.opt("content", truthy_field(&q, "content").cloned());
    note.opt("published", truthy_field(&q, "published").cloned());
    if let Some(author) = truthy_field(&q, "author") {
        let mut info = Map::new();
        for k in ["name", "handle", "icon"] {
            if let Some(v) = field(author, k) {
                info.insert(k.into(), v.clone());
            }
        }
        let uri = truthy_field(author, "url").cloned().or(url);
        note.opt("attributedTo", actor_object(uri, &info));
    }
    let media: Vec<Value> = js_array(field(&q, "media"))?
        .iter()
        .filter(|m| is_truthy(m) && truthy_field(m, "url").is_some())
        .map(|m| {
            let mut d = Obj::new();
            d.set("type", "Document").opt("mediaType", truthy_field(m, "type").cloned()).opt("url", field(m, "url").cloned());
            d.build()
        })
        .collect();
    if !media.is_empty() {
        note.set("attachment", media);
    }
    note.opt("tag", emoji_tags(field(&q, "emojis")));
    Ok(Some(note.build()))
}

/// `timelineEmbed(embedJson, { playback })`: de opgeslagen linkkaart, met de
/// speler alleen als de poort open staat, en anders de vermelding dat er iets
/// te spelen valt.
fn timeline_embed(embed_json: &rusqlite::types::Value, playback: bool) -> Option<Map<String, Value>> {
    let Value::Object(mut e) = parse_object(embed_json)? else { return None };
    let url = e.get("url").filter(|u| is_truthy(u))?.clone();
    let player = url.as_str().and_then(player_url_for);
    match player {
        Some(p) if playback => {
            e.insert("shaer:playerUrl".into(), p.into());
        }
        Some(_) => {
            e.insert("shaer:playable".into(), true.into());
        }
        None => {}
    }
    Some(e)
}

/// `previewObject(embedJson, { playback })`: de linkkaart als AS2 Page.
pub fn preview_object(embed_json: &rusqlite::types::Value, playback: bool) -> rusqlite::Result<Option<Value>> {
    let Some(e) = timeline_embed(embed_json, playback) else { return Ok(None) };
    let e = Value::Object(e);
    let thumb = js_array(field(&e, "media"))?.iter().find(|m| is_truthy(m) && truthy_field(m, "url").is_some());
    let mut p = Obj::new();
    p.set("type", "Page").opt("url", field(&e, "url").cloned());
    p.opt("name", truthy_field(&e, "title").cloned());
    if let Some(t) = thumb {
        p.set("image", json!({ "type": "Image", "url": t["url"] }));
    }
    if let Some(author) = truthy_field(&e, "author") {
        if let Some(name) = truthy_field(author, "name").or_else(|| truthy_field(author, "handle")) {
            p.set("attributedTo", json!({ "type": "Person", "name": name }));
        }
    }
    p.opt("shaer:playerUrl", truthy_field(&e, "shaer:playerUrl").cloned());
    p.opt("shaer:playable", truthy_field(&e, "shaer:playable").cloned());
    Ok(Some(p.build()))
}

/// `externalEmbedsAllowed` / `externalPlaybackAllowed`: een expliciete 0 of 1
/// van de guardians wint, anders dicht voor een ward en open voor de rest.
fn gate_allows(setting: &rusqlite::types::Value, is_ward: bool) -> bool {
    use rusqlite::types::Value as Sql;
    match setting {
        Sql::Integer(n @ (0 | 1)) => *n == 1,
        Sql::Real(f) if *f == 0.0 || *f == 1.0 => *f == 1.0,
        _ => !is_ward,
    }
}

/// Wat de eigen app van de eigenaar extra krijgt: bij elk item de eigen
/// byline als ingesloten actor, en bij een post de citaatkaart en, langs de
/// eigen poort, de linkkaart.
pub fn decorate_for_owner(
    conn: &Connection,
    env: &NoteEnv<'_>,
    quote_env: &QuoteEnv<'_>,
    site: &JsRow,
    bearer_site: Option<&JsRow>,
    posts: &[JsRow],
    outbox: &mut Value,
) -> rusqlite::Result<()> {
    let me = self_author(env.base, env.pap, &with_primary_slug(conn, site)?);
    let own_id = actor_id(env.base, &site.str("slug").unwrap_or_default());
    let by_note: std::collections::HashMap<String, &JsRow> =
        posts.iter().map(|p| (note_id(env.base, &p.str("id").unwrap_or_else(|| "null".into())), p)).collect();
    let playback = bearer_site
        .map(|bs| {
            let bearer_slug = bs.str("slug").unwrap_or_default();
            let is_ward = list_guardians(conn, &bearer_slug).map(|g| !g.is_empty()).unwrap_or(false);
            gate_allows(bs.value("external_embeds"), is_ward)
                .then(|| gate_allows(bs.value("external_playback"), is_ward))
        })
        .flatten();
    let Some(Value::Array(items)) = outbox.get_mut("orderedItems") else { return Ok(()) };
    for it in items {
        let Some(Value::Object(object)) = it.get_mut("object") else { continue };
        let author = match object.get("attributedTo") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => own_id.clone(),
        };
        set_or_remove(object, "attributedTo", actor_object(Some(author.into()), &me));
        let row = object.get("id").and_then(Value::as_str).and_then(|id| by_note.get(id)).copied();
        if let Some(row) = row {
            set_or_remove(object, "quote", quote_object(conn, quote_env, row.value("quote_json"))?);
            if let Some(playback) = playback {
                set_or_remove(object, "preview", preview_object(row.value("embed_json"), playback)?);
            }
        }
    }
    Ok(())
}

/// `obj[k] = v` met `v` misschien `undefined`: dan schrijft JSON.stringify
/// het veld niet. Een bestaand veld houdt zijn plek.
fn set_or_remove(obj: &mut Map<String, Value>, k: &str, v: Option<Value>) {
    match v {
        Some(v) => {
            obj.insert(k.into(), v);
        }
        None => {
            obj.shift_remove(k);
        }
    }
}
