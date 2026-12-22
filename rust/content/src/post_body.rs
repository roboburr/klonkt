//! Het lijf van een post zoals de pagina het toont: de gebakken inhoud met de
//! insluitingen erin. Uit src/routes/posts.js (`renderPostBodyHtml`), met wat
//! daarvoor nodig is: `bakePostContent` en `linkifyBody` uit
//! ActivityPubService.js, `get` en `normalizeId` uit PlaylistService.js en
//! `audioUrl` uit AudioStreamService.js. En `paidTeaser` uit
//! PostAccessService.js, de openbare teaser van een betaalde post.
//!
//! Site en post zijn databaserijen als JSON-object, zoals better-sqlite3 ze aan
//! JavaScript gaf: kolomnaam naar waarde.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde_json::{Map, Value, json};

use klonkt_storage::row::sql_json;
use klonkt_text::{self as text, js_re};
use klonkt_foundation::js::is_truthy;
use crate::embed;
use crate::js;

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(is_truthy)
}

/// `String(v || '')`.
fn text_or_empty(v: Option<&Value>) -> String {
    if truthy(v) { v.map(js::to_js_string).unwrap_or_default() } else { String::new() }
}

/// `v || fallback` als waarde.
fn or(v: Option<&Value>, fallback: Value) -> Value {
    match v {
        Some(v) if is_truthy(v) => v.clone(),
        _ => fallback,
    }
}

/// `audioUrl(filename)`: de streamroute van een audiobestand, of `None` als er
/// geen bestand is.
pub fn audio_url(filename: &str) -> Option<String> {
    if filename.is_empty() { None } else { Some(format!("/audio/stream/{}", js::encode_uri_component(filename))) }
}

/// `audioUrl(r.filename)` voor een kolom die waar bleek.
fn audio_url_value(filename: Option<&Value>) -> Value {
    audio_url(&text_or_empty(filename)).map_or(Value::Null, Value::from)
}

/// `linkifyBody(base, html)`: #hashtags en kale URL's als link, met dezelfde
/// regels als de kopie voor de fediverse. Wat al een `<a>…</a>` is, blijft
/// staan: de tekst wordt eromheen geknipt.
pub fn linkify_body(base: &str, html: &str) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u:<a)(?-u:\b)[^>]*>[\s\S]*?(?i-u:</a>)").unwrap());
    static IS_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u:^<a)(?-u:\b)").unwrap());
    // Ook een stuk dat geen hele link is maar wel met `<a ` begint (een tag
    // die nooit sluit), laat Node met rust.
    let tags = |seg: &str| if IS_LINK.is_match(seg) { seg.to_owned() } else { text::link_hashtags(base, seg) };
    let mut with_tags = String::with_capacity(html.len());
    let mut last = 0;
    for m in LINK.find_iter(html) {
        with_tags.push_str(&tags(&html[last..m.start()]));
        with_tags.push_str(m.as_str());
        last = m.end();
    }
    with_tags.push_str(&tags(&html[last..]));
    text::link_urls(&with_tags)
}

/// `bakePostContent(source)`: de bron van een post als HTML voor de pagina,
/// met root-relatieve /tag-links.
pub fn bake_post_content(source: &str) -> String {
    linkify_body("", source)
}

/// `PlaylistService.normalizeId(raw)`: kleine letters, a-z 0-9 en streepjes,
/// hoogstens 80 tekens.
pub fn normalize_id(raw: &str) -> String {
    static NOT_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    if raw.is_empty() {
        return String::new();
    }
    let lower = raw.to_lowercase();
    let dashed = NOT_ALNUM.replace_all(&lower, "-");
    // Na de vervanging staat er alleen ASCII: tekens zijn bytes.
    let trimmed = dashed.trim_matches('-');
    trimmed[..trimmed.len().min(80)].to_owned()
}

/// `normKind(v)`: album, playlist of mixtape; wat we niet kennen is een album.
pub fn norm_kind(v: Option<&Value>) -> &'static str {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::trim(&js::to_js_string(v)).to_lowercase(),
    };
    embed::KINDS.into_iter().find(|k| *k == s).unwrap_or("album")
}

/// Een JSON-waarde als parameter voor SQLite.
///
/// BEWUST ANDERS DAN NODE: better-sqlite3 gooit op een boolean, array of
/// object; hier wordt dat NULL.
fn param(v: &Value) -> Sql {
    match v {
        Value::String(s) => Sql::Text(s.clone()),
        Value::Number(n) => n.as_i64().map_or_else(|| Sql::Real(n.as_f64().unwrap_or(f64::NAN)), Sql::Integer),
        _ => Sql::Null,
    }
}

/// De rijen van een query als JSON-objecten, met de kolommen in de volgorde
/// van de SELECT.
fn rows(conn: &Connection, sql: &str, args: &[Sql]) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
    let out = stmt
        .query_map(rusqlite::params_from_iter(args), |r| {
            let mut m = Map::new();
            for (i, name) in names.iter().enumerate() {
                m.insert(name.clone(), sql_json(&r.get::<_, Sql>(i)?));
            }
            Ok(m)
        })?
        .collect();
    out
}

/// `PlaylistService.get(siteId, id, audioUrl)`: de playlist met zijn tracks
/// in volgorde, in de vorm die [`embed::embed_playlist_shortcodes`]
/// verwacht. Tracks zonder bestand blijven erin, met `url` leeg. `None` als
/// de playlist er niet is.
pub fn playlist_get(conn: &Connection, site_id: &Value, id: &str) -> rusqlite::Result<Option<Value>> {
    let id = normalize_id(id);
    if id.is_empty() {
        return Ok(None);
    }
    let Some(p) = rows(
        conn,
        "SELECT id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at, updated_at
         FROM playlists WHERE site_id = ? AND id = ?",
        &[param(site_id), Sql::Text(id.clone())],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };
    // De koppeltabel kijkt niet naar de site; Node ook niet.
    let tracks = rows(
        conn,
        "SELECT t.id, t.title, t.artist, t.duration, t.cover_url,
                t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
         FROM playlist_tracks pt
         JOIN audio_tracks t   ON t.id = pt.track_id
         LEFT JOIN media m     ON m.id = t.media_id
         WHERE pt.playlist_id = ?
         ORDER BY pt.position ASC",
        &[Sql::Text(id)],
    )?;
    let tracks: Vec<Value> = tracks
        .iter()
        .map(|t| {
            json!({
                "id": t["id"],
                "title": or(t.get("title"), json!("Untitled")),
                "artist": or(t.get("artist"), or(p.get("artist"), json!(""))),
                "cover": or(t.get("cover_url"), or(p.get("cover_url"), json!(""))),
                "duration": or(t.get("duration"), json!(0)),
                "link_spotify": or(t.get("link_spotify"), json!("")),
                "link_youtube": or(t.get("link_youtube"), json!("")),
                "link_soundcloud": or(t.get("link_soundcloud"), json!("")),
                "url": if truthy(t.get("filename")) { audio_url_value(t.get("filename")) } else { json!("") },
            })
        })
        .collect();
    // Geen hoes voor de playlist? Dan die van de eerste track die er een heeft.
    let fallback_cover = tracks.iter().find(|t| truthy(t.get("cover"))).map_or(json!(""), |t| t["cover"].clone());
    let kind = norm_kind(p.get("kind"));
    let release = kind == "album";
    Ok(Some(json!({
        "id": p["id"],
        "title": p["title"],
        "artist": or(p.get("artist"), json!("")),
        "year": or(p.get("year"), json!(0)),
        "cover": or(p.get("cover_url"), fallback_cover),
        "kind": kind,
        "created_at": p["created_at"],
        "release_date": if release { or(p.get("release_date"), json!("")) } else { json!("") },
        "mb_release_id": if release { or(p.get("mb_release_id"), json!("")) } else { json!("") },
        "tracks": tracks,
    })))
}

static TRACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
static ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
static PLAYLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)\[\[playlist:[a-z0-9][a-z0-9-]*\]\]").unwrap());

/// `renderPostBodyHtml(site, post, req)`: de gebakken inhoud plus de laag met
/// spelers. `audio_enabled` is `audioEnabled()` (KLONKT_AUDIO), `is_admin` of
/// de bezoeker `god` is. Zonder audio (de lichte modus) blijven de externe
/// spelers en verdwijnen de eigen shortcodes.
pub fn render_post_body_html(
    conn: &Connection,
    audio_enabled: bool,
    site: &Value,
    post: &Value,
    is_admin: bool,
) -> rusqlite::Result<String> {
    render_post_body_html_with(conn, audio_enabled, site, post, is_admin, embed::random_album_id)
}

/// [`render_post_body_html`] met de id's van de albumblokken uit `album_dom_id`
/// (in Node Math.random), zodat een toets ze kan vastzetten.
pub fn render_post_body_html_with(
    conn: &Connection,
    audio_enabled: bool,
    site: &Value,
    post: &Value,
    is_admin: bool,
    album_dom_id: impl FnMut() -> String,
) -> rusqlite::Result<String> {
    // BEWUST ANDERS DAN NODE: een content_rendered die geen tekst is (een
    // getal) wordt hier tekst; Node gooit daarop verderop in `matchAll`.
    let mut html = match post.get("content_rendered") {
        Some(v) if !v.is_null() && v.as_str() != Some("") => js::to_js_string(v),
        _ => bake_post_content(&text_or_empty(post.get("content"))),
    };
    if !audio_enabled {
        // De lichte modus: geen eigen audio. Externe spelers blijven; de
        // shortcodes voor eigen audio gaan er netjes uit.
        static OWN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i-u:\[\[(?:track|album|playlist):)[^\]]+\]\]").unwrap());
        html = embed::autoembed(&html);
        html = embed::embed_media_shortcodes(&html);
        html = embed::embed_external_link_shortcodes(&html);
        return Ok(OWN.replace_all(&html, "").into_owned());
    }
    // `site.enable_audio_player !== 0`: alleen een echte 0 zet hem uit.
    if site.get("enable_audio_player").and_then(Value::as_f64) == Some(0.0) {
        return Ok(html);
    }
    html = embed::autoembed(&html);
    html = embed::embed_media_shortcodes(&html);
    html = embed::embed_external_link_shortcodes(&html);

    let site_id = site.get("id").map_or(Sql::Null, param);
    let mut failed: Option<rusqlite::Error> = None;

    // De tracks waar [[track:id]] naar wijst, in één query.
    let track_ids: Vec<String> = TRACK.captures_iter(&html).map(|c| c[1].to_owned()).collect();
    if !track_ids.is_empty() {
        let sql = format!(
            "SELECT t.id, t.title, t.artist, t.cover_url, t.credit, t.license,
                    t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
             FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
             WHERE t.site_id = ? AND t.id IN ({})",
            vec!["?"; track_ids.len()].join(",")
        );
        let mut args = vec![site_id.clone()];
        args.extend(track_ids.iter().map(|id| Sql::Text(id.clone())));
        let by_id: HashMap<String, Map<String, Value>> = rows(conn, &sql, &args)?
            .into_iter()
            .filter_map(|r| Some((r.get("id")?.as_str()?.to_owned(), r)))
            .collect();
        html = embed::embed_track_shortcodes(&html, |id| {
            let r = by_id.get(id)?;
            Some(json!({
                "id": r["id"],
                "title": r["title"],
                "artist": r["artist"],
                "cover": r["cover_url"],
                "credit": or(r.get("credit"), json!("")),
                "license": or(r.get("license"), json!("")),
                "link_spotify": or(r.get("link_spotify"), json!("")),
                "link_youtube": or(r.get("link_youtube"), json!("")),
                "link_soundcloud": or(r.get("link_soundcloud"), json!("")),
                // Leeg: een track met alleen links.
                "url": if truthy(r.get("filename")) { audio_url_value(r.get("filename")) } else { json!("") },
            }))
        });
    }

    // [[album:Naam]]: de tracks met dat album, op volgorde.
    let album_names: Vec<String> = ALBUM.captures_iter(&html).map(|c| js::trim(&c[1]).to_owned()).collect();
    if !album_names.is_empty() {
        let sql = format!(
            "SELECT t.id, t.title, t.artist, t.album, t.cover_url, t.position,
                    t.link_spotify, t.link_youtube, t.link_soundcloud, m.filename
             FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
             WHERE t.site_id = ? AND t.album IN ({})
             ORDER BY t.position ASC, t.created_at ASC",
            vec!["?"; album_names.len()].join(",")
        );
        let mut args = vec![site_id.clone()];
        args.extend(album_names.iter().map(|n| Sql::Text(n.clone())));
        let mut by_album: HashMap<String, Vec<Value>> = HashMap::new();
        for r in rows(conn, &sql, &args)? {
            // Een Map-sleutel die geen tekst is, vindt een naam nooit terug.
            let Some(album) = r.get("album").and_then(Value::as_str) else { continue };
            // Tracks met alleen links blijven in het overzicht (url leeg).
            by_album.entry(album.to_owned()).or_default().push(json!({
                "id": r["id"],
                "url": if truthy(r.get("filename")) { audio_url_value(r.get("filename")) } else { json!("") },
                "title": or(r.get("title"), json!("Untitled")),
                "artist": or(r.get("artist"), json!("")),
                "cover": or(r.get("cover_url"), json!("")),
                "link_spotify": or(r.get("link_spotify"), json!("")),
                "link_youtube": or(r.get("link_youtube"), json!("")),
                "link_soundcloud": or(r.get("link_soundcloud"), json!("")),
            }));
        }
        html = embed::embed_album_shortcodes_with(
            &html,
            |name| {
                let tracks = by_album.get(name).filter(|t| !t.is_empty())?;
                Some(json!({
                    "title": name,
                    "artist": or(tracks[0].get("artist"), json!("")),
                    "cover": or(tracks[0].get("cover"), json!("")),
                    "tracks": tracks,
                }))
            },
            album_dom_id,
        );
    }

    // [[playlist:id]]: een eigen ding, dus een wijziging komt in elke post.
    if PLAYLIST.is_match(&html) {
        let site_id = site.get("id").cloned().unwrap_or(Value::Null);
        html = embed::embed_playlist_shortcodes(
            &html,
            |id| match playlist_get(conn, &site_id, id) {
                Ok(pl) => pl,
                Err(e) => {
                    failed.get_or_insert(e);
                    None
                }
            },
            is_admin,
        );
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(html),
    }
}

/// `paidTeaser(post, max = 280)`: wat er van een betaalde post openbaar is.
/// De excerpt, of anders de eerste alinea zonder opmaak, ingekort op een
/// woordgrens met een beletselteken erachter.
///
/// BEWUST ANDERS DAN NODE: valt de snede op `max` midden in een teken buiten
/// het BMP, dan houdt JavaScript een losse surrogaat over; die bestaat in Rust
/// niet, dus valt het halve teken weg (zie [`js::slice_utf16`]).
pub fn paid_teaser(post: &Value, max: usize) -> String {
    static FIRST_P: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u:<p)[^>]*>([\s\S]*?)(?i-u:</p>)").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)&[a-z#0-9]+;").unwrap());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
    static LAST_WORD: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+[^JS_SPACE]*$"));

    let excerpt = text_or_empty(post.get("excerpt"));
    let excerpt = js::trim(&excerpt);
    if !excerpt.is_empty() {
        return excerpt.to_owned();
    }
    let html = text_or_empty(post.get("content"));
    // Geen alinea? Dan de hele inhoud.
    let first_p = FIRST_P.captures(&html).map_or(html.as_str(), |c| c.get(1).map_or("", |m| m.as_str()));
    let t = TAG.replace_all(first_p, " ");
    let t = ENTITY.replace_all(&t, " ");
    let t = SPACES.replace_all(&t, " ");
    let text = js::trim(&t);
    if js::utf16_len(text) > max {
        let cut = LAST_WORD.replace(js::slice_utf16(text, max), "");
        format!("{cut}…")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_zoals_playlistservice_ze_maakt() {
        assert_eq!(normalize_id("Mijn Lijst!"), "mijn-lijst");
        assert_eq!(normalize_id("--a--b--"), "a-b");
        assert_eq!(normalize_id(""), "");
        assert_eq!(normalize_id(&"x".repeat(90)).len(), 80);
        assert_eq!(normalize_id("İs"), "i-s", "de punt van de İ wordt een streepje");
    }

    #[test]
    fn soorten_en_streamurls() {
        assert_eq!(norm_kind(Some(&json!(" MixTape "))), "mixtape");
        assert_eq!(norm_kind(Some(&json!("cassette"))), "album");
        assert_eq!(norm_kind(None), "album");
        assert_eq!(audio_url("a b&c.mp3").as_deref(), Some("/audio/stream/a%20b%26c.mp3"));
        assert_eq!(audio_url(""), None);
    }

    #[test]
    fn linkify_laat_bestaande_links_staan() {
        assert_eq!(
            bake_post_content("<a href=\"/x\">#niet https://a.b</a> #wel"),
            "<a href=\"/x\">#niet https://a.b</a> <a href=\"/tag/wel\" class=\"mention hashtag\" rel=\"tag\">#wel</a>"
        );
        assert_eq!(bake_post_content("<a href=x>#open"), "<a href=x>#open", "een tag die niet sluit");
    }
}
