//! De muziekkant van ActivityPub: welke tracks een post insluit, de open
//! tracks als AS2 `Audio`, het album en het bandje (mixtape) als object, de
//! Link-tags naar de collecties, en die collecties zelf (`/tracks`,
//! `/playlists`, `/library`, de losse tracks van een post). Uit
//! services/music/index.js en de gedeelde regel in
//! assets/js/shared/post-music-type.js.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::note::{note_audience, paid_teaser_text, text_column};
use super::text::{Obj, absolute, build_hashtag_list, image, js_re};
use crate::ap::{PUBLIC, Paging, actor_id, is_mbid, is_truthy, note_id, paged_collection};
use crate::js;
use crate::row::JsRow;

/// `luisteraars.lijst(slug)` uit `services/music/luisteraars.js`.
pub fn luisteraars_lijst(conn: &Connection, slug: &str) -> Vec<Value> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT actor_uri, inbox, shared_inbox, name, handle, icon, created_at, last_delivery_at, last_error_at
         FROM ap_library_followers WHERE slug = ? ORDER BY created_at DESC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([slug], crate::render::row_object) else {
        return Vec::new();
    };
    rows.flatten().map(Value::Object).collect()
}

/// `postsEmbeddingTrack(siteId, trackId)` uit `services/music/index.js`.
pub fn posts_embedding_track(conn: &Connection, site_id: &str, track_id: &str) -> Vec<String> {
    let Ok(Some((tid, album))) = conn
        .query_row(
            "SELECT id, album FROM audio_tracks WHERE id = ? AND site_id = ?",
            [track_id, site_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()
    else {
        return Vec::new();
    };
    let alb = album.as_deref().unwrap_or("");
    let Ok(mut stmt) = conn.prepare(
        "SELECT p.id FROM posts p
         WHERE p.site_id = ? AND p.status = 'published'
           AND p.content LIKE '%[[track:' || ? || ']]%'
         UNION
         SELECT p.id FROM playlist_tracks pt
           JOIN posts p ON p.site_id = ? AND p.status = 'published'
                       AND p.content LIKE '%[[playlist:' || pt.playlist_id || ']]%'
          WHERE pt.track_id = ?
         UNION
         SELECT p.id FROM posts p
          WHERE p.site_id = ? AND p.status = 'published'
            AND ? <> ''
            AND p.content LIKE '%[[album:' || ? || ']]%'",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([site_id, tid.as_str(), site_id, tid.as_str(), site_id, alb, alb], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

/// `TRACK_KOLOMMEN`.
pub const TRACK_COLUMNS: &str = "t.id, t.title, t.artist, t.duration, t.cover_url, t.created_at,
     t.position, t.license,
     m.filename, m.storage_path, m.mime_type, m.size";

/// `SOORTEN`: wat een playlist kan zijn.
pub const KINDS: [&str; 3] = ["album", "playlist", "mixtape"];

static RE_PLAYLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[playlist:([a-z0-9][a-z0-9-]*)\]\]").unwrap());
static RE_ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
static RE_TRACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
/// De playlist-vorm van de Note-bouwers (`[A-Za-z0-9_-]`, met underscore en
/// hoofdlettergevoelig), anders dan [`RE_PLAYLIST`] uit de typering.
static RE_PLAYLIST_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[playlist:([A-Za-z0-9_-]+)\]\]").unwrap());
static ANY_SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):").unwrap());

fn unique(re: &Regex, content: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    re.captures_iter(content).map(|c| js::trim(&c[1]).to_owned()).filter(|x| seen.insert(x.clone())).collect()
}

/// `ingeslotenPlaylists(content)`.
pub fn embedded_playlists(content: &str) -> Vec<String> {
    unique(&RE_PLAYLIST, content)
}

/// Een collectie in een post: een playlist (met id) of een albumnaam.
#[derive(Clone, Debug)]
pub struct Collection {
    pub kind: String,
    pub id: Option<String>,
}

/// De uitkomst van `afleidenUitInsluitingen`, voor zover iemand hem leest.
#[derive(Debug)]
pub struct MusicUnit {
    pub kind: &'static str,
    pub collection: Option<Collection>,
    pub tracks: Vec<String>,
    pub lends_metadata: bool,
}

/// `postMusicType(content, siteId)`: welk soort uitgave is een post? Precies
/// één muzikale eenheid neemt het type over, twee of meer maken er een gewone
/// post van; een playlist die we niet kennen ook.
pub fn post_music_type(conn: &Connection, content: &str, site_id: Option<&str>) -> Option<MusicUnit> {
    let playlists = unique(&RE_PLAYLIST, content);
    let albums = unique(&RE_ALBUM, content);
    let tracks = unique(&RE_TRACK, content);
    if playlists.is_empty() && albums.is_empty() && tracks.is_empty() {
        return None;
    }
    let mut unknown = false;
    let mut collections = Vec::new();
    for id in playlists {
        match playlist_kind(conn, &id, site_id) {
            Some(kind) => collections.push(Collection { kind, id: Some(id) }),
            None => unknown = true,
        }
    }
    collections.extend(albums.into_iter().map(|_| Collection { kind: "album".into(), id: None }));
    let post = |tracks| MusicUnit { kind: "post", collection: None, tracks, lends_metadata: false };
    if unknown {
        return Some(post(tracks));
    }
    if collections.is_empty() {
        return Some(MusicUnit { kind: "playlist", collection: None, tracks, lends_metadata: true });
    }
    if collections.len() == 1 {
        let c0 = collections.remove(0);
        let kind = match (c0.kind.as_str(), tracks.is_empty()) {
            ("mixtape", _) => "mixtape",
            (_, false) => "album",
            ("playlist", true) => "playlist",
            _ => "album",
        };
        return Some(MusicUnit { kind, collection: Some(c0), tracks: Vec::new(), lends_metadata: true });
    }
    Some(post(tracks))
}

/// `playlistKind(id, siteId)`: de gekozen soort, of `None` als hij hier niet
/// bestaat. Wat niet in [`KINDS`] staat, is een album.
fn playlist_kind(conn: &Connection, id: &str, site_id: Option<&str>) -> Option<String> {
    let site_id = site_id?;
    let kind = conn
        .query_row("SELECT kind FROM playlists WHERE id = ? AND site_id = ?", params![id, site_id], |r| {
            r.get::<_, rusqlite::types::Value>(0)
        })
        .optional()
        .ok()??;
    Some(match kind {
        rusqlite::types::Value::Text(k) if KINDS.contains(&k.as_str()) => k,
        _ => "album".into(),
    })
}

/// `hasPlayableAudio(content, siteId)`: speelt er minstens één track die we
/// zelf hosten? Een fout telt als nee.
pub fn has_playable_audio(conn: &Connection, content: &str, site_id: &rusqlite::types::Value) -> bool {
    if content.is_empty() || !ANY_SHORTCODE.is_match(content) {
        return false;
    }
    let attempt = || -> rusqlite::Result<bool> {
        for c in RE_TRACK.captures_iter(content) {
            let media: Option<rusqlite::types::Value> = conn
                .query_row("SELECT media_id FROM audio_tracks WHERE id = ?", [&c[1]], |r| r.get(0))
                .optional()?;
            if media.is_some_and(|m| sql_truthy(&m)) {
                return Ok(true);
            }
        }
        for c in RE_ALBUM.captures_iter(content) {
            let hit = conn
                .query_row(
                    "SELECT 1 FROM audio_tracks WHERE site_id = ? AND album = ? AND media_id IS NOT NULL LIMIT 1",
                    params![site_id, js::trim(&c[1])],
                    |_| Ok(()),
                )
                .optional()?;
            if hit.is_some() {
                return Ok(true);
            }
        }
        for c in RE_PLAYLIST_ID.captures_iter(content) {
            let hit = conn
                .query_row(
                    "SELECT 1 FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id WHERE pt.playlist_id = ? AND t.media_id IS NOT NULL LIMIT 1",
                    [&c[1]],
                    |_| Ok(()),
                )
                .optional()?;
            if hit.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    attempt().unwrap_or(false)
}

pub fn sql_truthy(v: &rusqlite::types::Value) -> bool {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => false,
        Sql::Integer(n) => *n != 0,
        Sql::Real(f) => *f != 0.0 && !f.is_nan(),
        Sql::Text(t) => !t.is_empty(),
        Sql::Blob(_) => true,
    }
}

/// Een databasewaarde als JSON, zoals better-sqlite3 hem aan JavaScript gaf.
pub fn sql_json(v: &rusqlite::types::Value) -> Value {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => Value::Null,
        Sql::Integer(n) => json!(n),
        Sql::Real(f) => js::json_number(*f),
        Sql::Text(t) => json!(t),
        // Een Buffer; komt in deze kolommen niet voor.
        Sql::Blob(_) => json!({}),
    }
}

fn rows(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<JsRow>> {
    let mut stmt = conn.prepare(sql)?;
    let out = stmt.query_map(args, JsRow::from_row)?.collect();
    out
}

/// `openAudioAttachments(base, site, post)`: de opengezette tracks van een post
/// als Audio-bijlage, met het echte bestand. Gesloten tracks staan er niet in.
pub fn open_audio_attachments(conn: &Connection, base: &str, site: &JsRow, post: &JsRow) -> Vec<Value> {
    let content = post.str("content").unwrap_or_default();
    let mut out = Vec::new();
    if !ANY_SHORTCODE.is_match(&content) {
        return out;
    }
    let mut seen = HashSet::new();
    let mut add = |r: &JsRow| {
        let fname = r.or("filename").unwrap_or_else(|| {
            r.or("storage_path").unwrap_or_default().rsplit('/').next().unwrap_or_default().to_owned()
        });
        if fname.is_empty() || !seen.insert(fname.clone()) {
            return;
        }
        let mut a = Obj::new();
        a.set("type", "Audio")
            .set("mediaType", r.or("mime_type").unwrap_or_else(|| "audio/mpeg".into()))
            .set("url", format!("{base}/audio/stream/{}", js::encode_uri_component(&fname)))
            .set("name", if r.truthy("title") { sql_json(r.value("title")) } else { json!("Audio") });
        if let Some(art) = r.or("cover_url").or_else(|| post.or("cover_image_url")) {
            a.set("icon", image(&absolute(base, &art)));
        }
        out.push(a.build());
    };
    const SEL: &str = "SELECT t.title, t.cover_url, m.filename, m.storage_path, m.mime_type FROM audio_tracks t JOIN media m ON m.id = t.media_id WHERE t.fedi_open = 1 AND ";
    let mut attempt = || -> rusqlite::Result<()> {
        for c in RE_TRACK.captures_iter(&content) {
            for r in rows(conn, &format!("{SEL}t.id = ?"), [&c[1]])?.iter().take(1) {
                add(r);
            }
        }
        for c in RE_ALBUM.captures_iter(&content) {
            let sql = format!("{SEL}t.site_id = ? AND t.album = ? ORDER BY t.rowid");
            for r in rows(conn, &sql, params![site.value("id"), js::trim(&c[1])])? {
                add(&r);
            }
        }
        for c in RE_PLAYLIST_ID.captures_iter(&content) {
            let sql = "SELECT t.title, t.cover_url, m.filename, m.storage_path, m.mime_type FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id JOIN media m ON m.id = t.media_id WHERE t.fedi_open = 1 AND pt.playlist_id = ? ORDER BY pt.position";
            for r in rows(conn, sql, [&c[1]])? {
                add(&r);
            }
        }
        Ok(())
    };
    let _ = attempt();
    out
}

/// `playlistOpenTracks(playlistId, { alles })`. Met `all` ook de gesloten
/// nummers: de instantie waar een account naartoe verhuist krijgt de hele
/// plaat (FEP-1580).
pub fn playlist_open_tracks(conn: &Connection, playlist_id: &rusqlite::types::Value, all: bool) -> rusqlite::Result<Vec<JsRow>> {
    let open = if all { "" } else { " AND t.fedi_open = 1" };
    rows(
        conn,
        &format!(
            "SELECT {TRACK_COLUMNS}
     FROM playlist_tracks pt
     JOIN audio_tracks t ON t.id = pt.track_id
     JOIN media m ON m.id = t.media_id
     WHERE pt.playlist_id = ?{open}
     ORDER BY pt.position"
        ),
        [playlist_id],
    )
}

/// `siteOpenTracks(siteId, { alles })`: alles wat een site aan de federatie
/// heeft opengezet, ook wat in geen enkele playlist staat. Met `all` ook de
/// gesloten tracks, voor een verhuizing.
pub fn site_open_tracks(conn: &Connection, site_id: &rusqlite::types::Value, all: bool) -> rusqlite::Result<Vec<JsRow>> {
    let open = if all { "" } else { " AND t.fedi_open = 1" };
    rows(
        conn,
        &format!(
            "SELECT {TRACK_COLUMNS}
     FROM audio_tracks t JOIN media m ON m.id = t.media_id
     WHERE t.site_id = ?{open}
     ORDER BY t.position, t.created_at, t.id"
        ),
        [site_id],
    )
}

/// `openTrack(siteId, trackId)`: één open track, of `None`. Een gesloten
/// track is afwezig, niet leeg.
pub fn open_track(conn: &Connection, site_id: &rusqlite::types::Value, track_id: &str) -> rusqlite::Result<Option<JsRow>> {
    let sql = format!(
        "SELECT {TRACK_COLUMNS}
     FROM audio_tracks t JOIN media m ON m.id = t.media_id
     WHERE t.site_id = ? AND t.id = ? AND t.fedi_open = 1"
    );
    conn.query_row(&sql, params![site_id, track_id], JsRow::from_row).optional()
}

/// `isoSql(expr)` uit database.js: sorteren en vergelijken op ISO-tijd.
pub fn iso_sql(expr: &str) -> String {
    format!("COALESCE(strftime('%Y-%m-%dT%H:%M:%SZ', {expr}), {expr})")
}

/// Een post die iedereen mag lezen (`noteAudience` is `public`), als
/// SQL-voorwaarde op de tabel achter `p`.
fn public_post_sql(p: &str) -> String {
    format!("({p}fan_only IS NULL OR {p}fan_only = 0) AND IFNULL({p}ap_visibility, '') NOT IN ('direct', 'friends')")
}

/// `uitgavePost(siteId, playlistId)`: de nieuwste post die deze playlist als
/// zijn ene muzikale eenheid uitbrengt, of `None`.
///
/// BEWUST ANDERS DAN NODE: alleen een post die iedereen mag lezen. Node nam
/// ook een fans-only, friends-only of direct bericht, en dan stonden zijn
/// titel en tekst in de openbare collectie. `paid` gaat mee, zodat een
/// betaalde post alleen zijn teaser uitleent.
pub fn release_post(conn: &Connection, site_id: &rusqlite::types::Value, playlist_id: &str) -> Option<JsRow> {
    if !sql_truthy(site_id) || playlist_id.is_empty() {
        return None;
    }
    let when = iso_sql("COALESCE(published_at, created_at)");
    let public = public_post_sql("");
    let sql = format!(
        "SELECT id, slug, title, excerpt, content, cover_image_url, tags, paid,
             {when} AS uit_wanneer
      FROM posts
      WHERE site_id = ? AND status = 'published'
        AND content LIKE '%[[playlist:' || ? || ']]%'
        AND {public}
      ORDER BY {when} DESC"
    );
    let candidates = rows(conn, &sql, params![site_id, playlist_id]).ok()?;
    let site_id = site_str(site_id);
    candidates.into_iter().find(|p| {
        post_music_type(conn, &p.str("content").unwrap_or_default(), site_id.as_deref()).is_some_and(|r| {
            r.lends_metadata && r.collection.as_ref().and_then(|c| c.id.as_deref()) == Some(playlist_id)
        })
    })
}

fn site_str(v: &rusqlite::types::Value) -> Option<String> {
    match v {
        rusqlite::types::Value::Text(t) => Some(t.clone()),
        rusqlite::types::Value::Integer(n) => Some(n.to_string()),
        _ => None,
    }
}

/// De post die een track uitbrengt (`trackHostPosts`): rechtstreeks ingesloten
/// gaat voor een album-playlist, die voor een gewone playlist en een
/// albumnaam, en een mixtape is de laatste terugval.
///
/// BEWUST ANDERS DAN NODE: alleen posts die iedereen mag lezen. Een open track
/// wees in Node ook naar een fans-only post (`url` met zijn slug, `context`
/// met zijn id), terwijl `/ap/notes/:id` het bestaan van zo'n post juist voor
/// een vreemde verborgen houdt.
/// Per track-id: het id en de slug van die post.
pub type HostPosts = HashMap<String, (Value, String)>;

pub fn track_host_posts(conn: &Connection, site_id: &rusqlite::types::Value) -> rusqlite::Result<HostPosts> {
    let public = public_post_sql("p.");
    let sql = format!(
        "
    SELECT tid, post_id, post_slug, rang, wanneer FROM (
      SELECT t.id AS tid, p.id AS post_id, p.slug AS post_slug, 1 AS rang,
             COALESCE(p.published_at, p.created_at) AS wanneer
        FROM audio_tracks t
        JOIN posts p ON p.site_id = t.site_id AND p.status = 'published'
                    AND p.content LIKE '%[[track:' || t.id || ']]%'
                    AND {public}
       WHERE t.site_id = ? AND t.fedi_open = 1
      UNION ALL
      SELECT t.id, p.id, p.slug,
             CASE WHEN pl.kind = 'mixtape' THEN 5
                  WHEN pl.kind = 'playlist' THEN 3
                  ELSE 2 END,
             COALESCE(p.published_at, p.created_at)
        FROM playlist_tracks pt
        JOIN audio_tracks t ON t.id = pt.track_id
        LEFT JOIN playlists pl ON pl.id = pt.playlist_id AND pl.site_id = t.site_id
        JOIN posts p ON p.site_id = t.site_id AND p.status = 'published'
                    AND p.content LIKE '%[[playlist:' || pt.playlist_id || ']]%'
                    AND {public}
       WHERE t.site_id = ? AND t.fedi_open = 1
      UNION ALL
      SELECT t.id, p.id, p.slug, 4, COALESCE(p.published_at, p.created_at)
        FROM audio_tracks t
        JOIN posts p ON p.site_id = t.site_id AND p.status = 'published'
                    AND p.content LIKE '%[[album:' || t.album || ']]%'
                    AND {public}
       WHERE t.site_id = ? AND t.fedi_open = 1 AND t.album IS NOT NULL AND t.album <> ''
    ) ORDER BY rang, wanneer DESC
  "
    );
    let mut out = HashMap::new();
    for r in rows(conn, &sql, params![site_id, site_id, site_id])? {
        let tid = r.str("tid").unwrap_or_default();
        out.entry(tid).or_insert_with(|| (sql_json(r.value("post_id")), r.str("post_slug").unwrap_or_else(|| "null".into())));
    }
    Ok(out)
}

/// Per track-id: het album (een playlist-rij) en de post die het uitbrengt.
pub type Albums = HashMap<String, (JsRow, Option<JsRow>)>;

/// `trackAlbums(siteId)`: per track het album (een playlist van soort album)
/// waar hij op staat, met de post die het uitbrengt.
pub fn track_albums(conn: &Connection, site_id: &rusqlite::types::Value) -> rusqlite::Result<Albums> {
    let sql = "
    SELECT pt.track_id AS tid, p.id, p.title, p.artist, p.year, p.cover_url,
           p.release_date, p.mb_release_id, p.created_at
      FROM playlist_tracks pt
      JOIN playlists p ON p.id = pt.playlist_id
     WHERE p.site_id = ? AND p.kind = 'album'
     ORDER BY p.created_at, p.id
  ";
    let mut first: HashMap<String, JsRow> = HashMap::new();
    for r in rows(conn, sql, [site_id])? {
        first.entry(r.str("tid").unwrap_or_default()).or_insert(r);
    }
    let mut per_album: HashMap<String, Option<JsRow>> = HashMap::new();
    let mut out = HashMap::new();
    for (tid, r) in first {
        let album_id = r.str("id").unwrap_or_default();
        let post = per_album.entry(album_id.clone()).or_insert_with(|| release_post(conn, site_id, &album_id)).clone();
        out.insert(tid, (r, post));
    }
    Ok(out)
}

/// `artistCredit(base, site, creditTekst, wanneer)`: de site-actor als artiest,
/// de tekst uit de kolom als `credit`.
fn artist_credit(base: &str, site: &JsRow, credit: &rusqlite::types::Value, when: &str) -> rusqlite::Result<Value> {
    let slug = site.str("slug").unwrap_or_default();
    let published = if site.truthy("created_at") { Value::String(date_or_throw(site.value("created_at"))?) } else { json!(when) };
    let mut artist = Obj::new();
    artist
        .set("type", "Artist")
        .set("id", actor_id(base, &slug))
        .set("name", if site.truthy("title") { sql_json(site.value("title")) } else { sql_json(site.value("slug")) })
        .set("published", published.clone());
    if let Some(mb) = site.str("mb_artist_id").filter(|m| is_mbid(m)) {
        artist.set("musicbrainzId", js::trim(&mb).to_lowercase());
    }
    let mut c = Obj::new();
    c.set("type", "ArtistCredit")
        .set("id", format!("{}#artist-credit", actor_id(base, &slug)))
        .set("published", published)
        .set("artist", artist.build());
    if sql_truthy(credit) {
        c.set("credit", sql_json(credit));
    }
    Ok(json!([c.build()]))
}

/// `new Date(v).toISOString()`, of de RangeError die JavaScript gooide.
pub fn date_or_throw(v: &rusqlite::types::Value) -> rusqlite::Result<String> {
    js::sql_date_iso(v).ok_or_else(range_error)
}

/// De RangeError van `toISOString()` op een ongeldige datum.
pub fn range_error() -> rusqlite::Error {
    rusqlite::Error::UserFunctionError("RangeError: Invalid time value".into())
}

/// `licentieUri(waarde)`: alleen de licenties uit onze eigen keuzelijst.
fn licence_uri(v: Option<String>) -> Option<String> {
    let s = v.unwrap_or_default();
    let s = js::trim(&s);
    if s.is_empty() {
        return None;
    }
    static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
    if HTTP.is_match(s) {
        return Some(s.to_owned());
    }
    Some(
        match s.to_lowercase().as_str() {
            "cc0 1.0 (publiek domein)" => "http://creativecommons.org/publicdomain/zero/1.0/",
            "cc by 4.0" => "http://creativecommons.org/licenses/by/4.0/",
            "cc by-sa 4.0" => "http://creativecommons.org/licenses/by-sa/4.0/",
            "cc by-nc 4.0" => "http://creativecommons.org/licenses/by-nc/4.0/",
            "cc by-nc-sa 4.0" => "http://creativecommons.org/licenses/by-nc-sa/4.0/",
            "cc by-nd 4.0" => "http://creativecommons.org/licenses/by-nd/4.0/",
            _ => return None,
        }
        .to_owned(),
    )
}

/// De opties van `buildTrackAudio`. `hosts` en `albums` zijn de kaarten die
/// een collectie in één keer ophaalde; zonder kaart zoekt hij het per track
/// op, zoals Node. `standalone` voor een track die los wordt opgehaald: dan
/// draagt hij zijn eigen `@context`.
#[derive(Default)]
pub struct TrackOpts<'a> {
    pub cover_fallback: Option<String>,
    pub hosts: Option<&'a HostPosts>,
    pub albums: Option<&'a Albums>,
    pub standalone: bool,
}

/// `buildTrackAudio(base, site, r, opts)`: één track als Audio met een eigen id.
pub fn build_track_audio(conn: &Connection, base: &str, site: &JsRow, r: &JsRow, opts: &TrackOpts) -> rusqlite::Result<Value> {
    let slug = site.str("slug").unwrap_or_default();
    let fname = r.or("filename").unwrap_or_else(|| {
        r.or("storage_path").unwrap_or_default().rsplit('/').next().unwrap_or_default().to_owned()
    });
    let tid = r.str("id").unwrap_or_default();
    let post = match opts.hosts {
        Some(map) => map.get(&tid).cloned(),
        None if site.truthy("id") => track_host_posts(conn, site.value("id"))?.remove(&tid),
        None => None,
    };
    let mut file = Obj::new();
    file.set("type", "Link")
        .set("href", format!("{base}/audio/stream/{}", js::encode_uri_component(&fname)))
        .set("mediaType", r.or("mime_type").unwrap_or_else(|| "audio/mpeg".into()));
    let size = js::sql_to_number(r.value("size"));
    let duration = js::sql_to_number(r.value("duration"));
    if size != 0.0 && !size.is_nan() {
        file.set("size", js::json_number(size));
        if duration != 0.0 && !duration.is_nan() {
            file.set("bitrate", js::json_number(js::math_round(size * 8.0 / duration)));
        }
    }
    let id = format!("{}/tracks/{}", actor_id(base, &slug), js::encode_uri_component(&tid));
    let name = if r.truthy("title") { sql_json(r.value("title")) } else { json!("Audio") };
    let mut urls = Vec::new();
    if let Some((_, post_slug)) = &post {
        urls.push(json!({ "type": "Link", "href": format!("{base}/{post_slug}"), "mediaType": "text/html" }));
    }
    urls.push(file.build());
    let mut a = Obj::new();
    if opts.standalone {
        a.set("@context", crate::ap::CONTEXT.clone());
    }
    a.set("id", id.clone())
        .set("type", "Audio")
        .set("name", name.clone())
        .set("attributedTo", actor_id(base, &slug))
        .set("to", json!([PUBLIC]))
        .set("url", Value::Array(urls))
        .set("library", format!("{}/library", actor_id(base, &slug)));
    if r.truthy("artist") {
        a.set("summary", sql_json(r.value("artist")));
    }
    if let Some((post_id, _)) = &post {
        a.set("context", note_id(base, &js::to_js_string(post_id)));
    }
    let when = if r.truthy("created_at") {
        date_or_throw(r.value("created_at"))?
    } else if site.truthy("created_at") {
        date_or_throw(site.value("created_at"))?
    } else {
        "1970-01-01T00:00:00.000Z".to_owned()
    };
    let position = js::sql_to_number(r.value("position"));
    let mut track = Obj::new();
    track.set("type", "Track").set("id", format!("{id}#track")).set("name", name).set("published", when.clone());
    if position != 0.0 && !position.is_nan() {
        track.set("position", js::json_number(position));
    }
    track.set("artist_credit", artist_credit(base, site, r.value("artist"), &when)?);
    let album = match opts.albums {
        Some(map) => map.get(&tid).cloned(),
        None if site.truthy("id") => track_albums(conn, site.value("id"))?.remove(&tid),
        None => None,
    };
    let mut album_id = None;
    if let Some((pl, release)) = album {
        let obj = build_album_object(base, site, &pl, release.as_ref())?;
        album_id = obj.get("id").cloned();
        track.set("album", obj);
    }
    a.set("track", track.build());
    a.opt("album", album_id);
    if r.truthy("duration") {
        a.set("duration", format!("PT{}S", js::number_to_string(js::math_round(duration))));
    }
    if r.truthy("created_at") {
        a.set("published", date_or_throw(r.value("created_at"))?);
    }
    if position != 0.0 && !position.is_nan() {
        a.set("position", js::json_number(position));
    }
    a.opt("license", licence_uri(r.str("license")));
    if let Some(art) = r.or("cover_url").or_else(|| opts.cover_fallback.clone()) {
        let plate = image(&absolute(base, &art));
        a.set("icon", plate.clone()).set("image", plate);
    }
    Ok(a.build())
}

/// `buildTrackCreate(base, site, r, { hostPosts })`: een track als publicatie,
/// met een vast id, zodat dezelfde track altijd dezelfde activiteit is.
pub fn build_track_create(conn: &Connection, base: &str, site: &JsRow, r: &JsRow, hosts: Option<&HostPosts>) -> rusqlite::Result<Value> {
    let audio = build_track_audio(conn, base, site, r, &TrackOpts { hosts, ..Default::default() })?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    let mut c = Obj::new();
    c.set("@context", crate::ap::CONTEXT.clone())
        .set("id", format!("{}#create", js::to_js_string(&audio["id"])))
        .set("type", "Create")
        .set("actor", me.clone())
        .opt("published", audio.get("published").cloned())
        .set("to", json!([PUBLIC]))
        .set("cc", json!([format!("{me}/followers")]))
        .set("object", audio);
    Ok(c.build())
}

/// Wanneer een uitgave openbaar werd: de post die hem uitbrengt gaat voor
/// (`uit_wanneer`), anders de rij zelf.
fn release_when(pl: &JsRow, release: Option<&JsRow>) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let post_date = match release.filter(|p| p.truthy("uit_wanneer")) {
        Some(p) => Some(date_or_throw(p.value("uit_wanneer"))?),
        None => None,
    };
    let when = match &post_date {
        Some(d) => Some(d.clone()),
        None if pl.truthy("created_at") => Some(date_or_throw(pl.value("created_at"))?),
        None => None,
    };
    Ok((post_date, when))
}

/// `(pl._post && pl._post.title) || pl.title`.
fn release_title(pl: &JsRow, release: Option<&JsRow>) -> Value {
    match release.filter(|p| p.truthy("title")) {
        Some(p) => sql_json(p.value("title")),
        None => sql_json(pl.value("title")),
    }
}

/// `buildAlbumObject(base, site, pl)`.
fn build_album_object(base: &str, site: &JsRow, pl: &JsRow, release: Option<&JsRow>) -> rusqlite::Result<Value> {
    let slug = site.str("slug").unwrap_or_default();
    let (post_date, when) = release_when(pl, release)?;
    let title = release_title(pl, release);
    let mut album = Obj::new();
    album
        .set("type", "Album")
        .set("id", format!("{}/playlists/{}", actor_id(base, &slug), pl.str("id").unwrap_or_else(|| "undefined".into())))
        .set("name", title.clone());
    album.opt("published", when.clone());
    album.set("attributedTo", actor_id(base, &slug)).set(
        "artist_credit",
        artist_credit(base, site, pl.value("artist"), &when.unwrap_or_else(js::now_iso))?,
    );
    if title != sql_json(pl.value("title")) {
        album.set("alsoKnownAs", sql_json(pl.value("title")));
    }
    if pl.truthy("release_date") {
        album.set("released", sql_json(pl.value("release_date")));
    } else if let Some(d) = post_date {
        album.set("released", d[..10].to_owned());
    }
    if pl.truthy("mb_release_id") {
        album.set("musicbrainzId", sql_json(pl.value("mb_release_id")));
    }
    if let Some(cover) = pl.or("cover_url") {
        album.set("image", image(&absolute(base, &cover)));
    }
    Ok(album.build())
}

/// `buildMixtapeObject(base, site, pl, rows)`: het bandje als één object, de
/// nummers erin op volgorde.
fn build_mixtape_object(
    conn: &Connection,
    base: &str,
    site: &JsRow,
    pl: &JsRow,
    release: Option<&JsRow>,
    tracks: &[JsRow],
) -> rusqlite::Result<Value> {
    let slug = site.str("slug").unwrap_or_default();
    let (_, when) = release_when(pl, release)?;
    let title = release_title(pl, release);
    let cover = TrackOpts { cover_fallback: pl.or("cover_url"), ..Default::default() };
    let items = tracks.iter().map(|r| build_track_audio(conn, base, site, r, &cover)).collect::<rusqlite::Result<Vec<_>>>()?;
    let mut tape = Obj::new();
    tape.set("type", "Mixtape")
        .set("id", format!("{}/playlists/{}", actor_id(base, &slug), pl.str("id").unwrap_or_else(|| "undefined".into())))
        .set("name", title.clone());
    tape.opt("published", when.clone());
    tape.set("attributedTo", actor_id(base, &slug))
        .set("artist_credit", artist_credit(base, site, pl.value("artist"), &when.unwrap_or_else(js::now_iso))?)
        .set("totalItems", items.len())
        .set("orderedItems", Value::Array(items));
    if title != sql_json(pl.value("title")) {
        tape.set("alsoKnownAs", sql_json(pl.value("title")));
    }
    let durations: Vec<f64> = tracks
        .iter()
        .map(|r| {
            let d = js::sql_to_number(r.value("duration"));
            if d.is_nan() { 0.0 } else { d }
        })
        .collect();
    if !durations.is_empty() && durations.iter().all(|d| *d > 0.0) {
        let total: f64 = durations.iter().sum();
        tape.set("duration", format!("PT{}S", js::number_to_string(js::math_round(total))));
    }
    if let Some(cover) = pl.or("cover_url") {
        tape.set("image", image(&absolute(base, &cover)));
    }
    Ok(tape.build())
}

/// `mixtapeAttachment(base, site, post)`: het bandje als bijlage, als de post
/// er een is. Elke fout is geen bandje.
pub fn mixtape_attachment(conn: &Connection, base: &str, site: &JsRow, post: &JsRow) -> Option<Value> {
    let content = post.str("content").unwrap_or_default();
    let unit = post_music_type(conn, &content, site_str(site.value("id")).as_deref())?;
    let id = unit.collection.filter(|_| unit.kind == "mixtape")?.id?;
    let pl = rows(conn, "SELECT * FROM playlists WHERE id = ? AND site_id = ?", params![id, site.value("id")])
        .ok()?
        .into_iter()
        .next()?;
    let tracks = playlist_open_tracks(conn, pl.value("id"), false).ok()?;
    build_mixtape_object(conn, base, site, &pl, Some(post), &tracks).ok()
}

/// `playlistLinkTags(base, site, content, post)`: een Link naar elke
/// ingesloten playlist, en naar de losse tracks van de post als die er zijn.
pub fn playlist_link_tags(conn: &Connection, base: &str, site: &JsRow, content: &str, post: Option<&JsRow>) -> Vec<Value> {
    let slug = site.str("slug").unwrap_or_default();
    let mut out = Vec::new();
    let mut attempt = || -> rusqlite::Result<()> {
        for id in embedded_playlists(content) {
            let pl = rows(conn, "SELECT id, title FROM playlists WHERE id = ? AND site_id = ?", params![id, site.value("id")])?;
            if let Some(pl) = pl.first() {
                out.push(json!({
                    "type": "Link",
                    "href": format!("{}/playlists/{}", actor_id(base, &slug), pl.str("id").unwrap_or_default()),
                    "mediaType": "application/activity+json",
                    "name": sql_json(pl.value("title")),
                }));
            }
        }
        let Some(post) = post.filter(|p| p.truthy("id")) else { return Ok(()) };
        let Some(unit) = post_music_type(conn, content, site_str(site.value("id")).as_deref()) else { return Ok(()) };
        if unit.collection.is_none() && !unit.tracks.is_empty() && loose_track_count(conn, site.value("id"), &unit.tracks)? > 0 {
            out.push(json!({
                "type": "Link",
                "href": format!("{}/posts/{}/tracks", actor_id(base, &slug), js::encode_uri_component(&post.str("id").unwrap_or_default())),
                "mediaType": "application/activity+json",
                "name": if post.truthy("title") { sql_json(post.value("title")) } else { json!("Tracks") },
            }));
        }
        Ok(())
    };
    let _ = attempt();
    out
}

/// Hoeveel van deze tracks open staan (`losseTracksVanPost(...).length`).
fn loose_track_count(conn: &Connection, site_id: &rusqlite::types::Value, ids: &[String]) -> rusqlite::Result<usize> {
    Ok(loose_tracks_of_post(conn, site_id, ids)?.len())
}

/// `losseTracksVanPost(siteId, ids)`: de open tracks uit een lijst ids, in de
/// volgorde van die lijst. Een id dat als getal in de database staat, vond de
/// `Map` van Node niet terug met de tekst uit de post; hier ook niet.
fn loose_tracks_of_post(conn: &Connection, site_id: &rusqlite::types::Value, ids: &[String]) -> rusqlite::Result<Vec<JsRow>> {
    if !sql_truthy(site_id) || ids.is_empty() {
        return Ok(Vec::new());
    }
    let holes = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT {TRACK_COLUMNS}
     FROM audio_tracks t JOIN media m ON m.id = t.media_id
     WHERE t.site_id = ? AND t.fedi_open = 1 AND t.id IN ({holes})"
    );
    let mut args: Vec<rusqlite::types::Value> = vec![site_id.clone()];
    args.extend(ids.iter().map(|i| rusqlite::types::Value::Text(i.clone())));
    let mut by_id: HashMap<String, JsRow> = HashMap::new();
    for r in rows(conn, &sql, rusqlite::params_from_iter(args))? {
        if let rusqlite::types::Value::Text(id) = r.value("id") {
            by_id.insert(id.clone(), r);
        }
    }
    Ok(ids.iter().filter_map(|i| by_id.get(i).cloned()).collect())
}

// ── De collecties ────────────────────────────────────────────────────

/// `libraryId(base, site)`: het AS2-id van de bibliotheek van een site.
pub fn library_id(base: &str, site: &JsRow) -> String {
    format!("{}/library", actor_id(base, &site.str("slug").unwrap_or_default()))
}

/// De kaarten die een collectie één keer ophaalt in plaats van per track:
/// welke post een track uitbrengt, en op welk album hij staat.
fn collection_maps(conn: &Connection, site: &JsRow) -> rusqlite::Result<(Option<HostPosts>, Option<Albums>)> {
    if !site.truthy("id") {
        return Ok((None, None));
    }
    let hosts = track_host_posts(conn, site.value("id"))?;
    let albums = track_albums(conn, site.value("id"))?;
    Ok((Some(hosts), Some(albums)))
}

/// De tracks als Audio, met de kaarten van de collectie.
fn audio_items(conn: &Connection, base: &str, site: &JsRow, tracks: &[JsRow], opts: &TrackOpts) -> rusqlite::Result<Vec<Value>> {
    tracks.iter().map(|r| build_track_audio(conn, base, site, r, opts)).collect()
}

/// `{ attributedTo: actorId(base, site.slug) }`.
fn attributed(me: &str) -> Map<String, Value> {
    let mut extra = Map::new();
    extra.insert("attributedTo".into(), json!(me));
    extra
}

/// `buildTrackCollection(base, site, rows, { page })`: alle open tracks van
/// een site, de kanonieke plek voor de muziek.
pub fn build_track_collection(conn: &Connection, base: &str, site: &JsRow, tracks: &[JsRow], page: Option<f64>) -> rusqlite::Result<Value> {
    let (hosts, albums) = collection_maps(conn, site)?;
    let opts = TrackOpts { hosts: hosts.as_ref(), albums: albums.as_ref(), ..Default::default() };
    let items = audio_items(conn, base, site, tracks, &opts)?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    Ok(paged_collection(&format!("{me}/tracks"), items, Paging { page, extra: attributed(&me), ..Default::default() }))
}

/// `buildLibrary(base, site, rows, { page })`: de site als Funkwhale-Library.
/// Een platenkast is geen tijdlijn: `Collection`, niet `OrderedCollection`.
/// `audience` moet erop staan, anders geeft Funkwhale een 500.
pub fn build_library(conn: &Connection, base: &str, site: &JsRow, tracks: &[JsRow], page: Option<f64>) -> rusqlite::Result<Value> {
    let id = library_id(base, site);
    let (hosts, albums) = collection_maps(conn, site)?;
    let opts = TrackOpts { hosts: hosts.as_ref(), albums: albums.as_ref(), ..Default::default() };
    let items = audio_items(conn, base, site, tracks, &opts)?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    let mut extra = Map::new();
    extra.insert("type".into(), json!("Library"));
    extra.insert("name".into(), if site.truthy("title") { sql_json(site.value("title")) } else { sql_json(site.value("slug")) });
    extra.insert("attributedTo".into(), json!(me));
    extra.insert("audience".into(), json!(PUBLIC));
    extra.insert("followers".into(), json!(format!("{id}/followers")));
    if let Some(d) = site.or("description") {
        extra.insert("summary".into(), json!(js::slice_utf16(&d, 500)));
    }
    Ok(paged_collection(&id, items, Paging { page, unordered: true, extra, ..Default::default() }))
}

/// `listPlaylistsAP(base, site, enriched, { page })`: de playlist-collecties
/// van een site. Kaal de URI's; verrijkt (FEP-9876) per playlist een stub met
/// de eerlijke telling, zonder de tracks zelf.
pub fn list_playlists(conn: &Connection, base: &str, site: &JsRow, enriched: bool, page: Option<f64>) -> rusqlite::Result<Value> {
    let found = rows(
        conn,
        "SELECT id, title, artist, year, cover_url FROM playlists WHERE site_id = ? ORDER BY created_at, id",
        [site.value("id")],
    )?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    let items = found
        .iter()
        .map(|p| {
            if !enriched {
                return Ok(json!(format!("{me}/playlists/{}", p.str("id").unwrap_or_else(|| "null".into()))));
            }
            let tracks = playlist_open_tracks(conn, p.value("id"), false)?;
            let mut stub = build_playlist_collection(conn, base, site, p, &tracks)?;
            if let Value::Object(m) = &mut stub {
                // Genest draagt hij de context van zijn omhulsel, en wie de
                // tracks wil, haalt de collectie op.
                m.shift_remove("@context");
                m.shift_remove("orderedItems");
            }
            Ok(stub)
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(paged_collection(&format!("{me}/playlists"), items, Paging { page, extra: attributed(&me), ..Default::default() }))
}

/// `buildPlaylistCollection(base, site, playlist, rows)`: een playlist als
/// collectie. Een album draagt de velden van een uitgave, een bandje die van
/// een mixtape, en de post die hem uitbrengt leent zijn naam, tekst, hoes en
/// tags uit. Zonder `page`: Node gaf hier altijd de wortel.
pub fn build_playlist_collection(conn: &Connection, base: &str, site: &JsRow, playlist: &JsRow, tracks: &[JsRow]) -> rusqlite::Result<Value> {
    let (hosts, albums) = collection_maps(conn, site)?;
    let post = if site.truthy("id") {
        release_post(conn, site.value("id"), &playlist.str("id").unwrap_or_default())
    } else {
        None
    };
    let opts = TrackOpts { cover_fallback: playlist.or("cover_url"), hosts: hosts.as_ref(), albums: albums.as_ref(), ..Default::default() };
    let items = audio_items(conn, base, site, tracks, &opts)?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    let mut extra = Map::new();
    extra.insert("name".into(), sql_json(playlist.value("title")));
    extra.insert("attributedTo".into(), json!(me));
    let id = format!("{me}/playlists/{}", playlist.str("id").unwrap_or_else(|| "null".into()));
    let Value::Object(mut out) = paged_collection(&id, items, Paging { extra, ..Default::default() }) else {
        unreachable!("een collectie is een object")
    };
    let parts: Vec<String> =
        ["artist", "year"].iter().filter(|c| playlist.truthy(c)).map(|c| js::to_js_string(&sql_json(playlist.value(c)))).collect();
    if !parts.is_empty() {
        out.insert("summary".into(), json!(parts.join(" · ")));
    }
    if let Some(cover) = playlist.or("cover_url") {
        out.insert("icon".into(), image(&absolute(base, &cover)));
    }
    let kind = match playlist.value("kind") {
        rusqlite::types::Value::Text(k) if KINDS.contains(&k.as_str()) => k.as_str(),
        _ => "album",
    };
    let copy = |out: &mut Map<String, Value>, from: &Value, fields: &[&str]| {
        for f in fields {
            if let Some(v) = from.get(*f) {
                out.insert((*f).into(), v.clone());
            }
        }
    };
    if kind == "album" {
        let album = build_album_object(base, site, playlist, post.as_ref())?;
        copy(&mut out, &album, &["published", "released", "musicbrainzId", "artist_credit", "image"]);
    }
    if kind == "mixtape" {
        let tape = build_mixtape_object(conn, base, site, playlist, post.as_ref(), tracks)?;
        copy(&mut out, &tape, &["published", "artist_credit", "image", "duration", "alsoKnownAs"]);
    }
    lend_from_post(base, &mut out, post.as_ref());
    Ok(Value::Object(out))
}

/// `buildPostTrackCollection(base, site, post)`: de losse tracks van een post
/// als één uitgave, of `None` als de post geen muzikale eenheid van losse
/// tracks is, of als er geen open track in staat.
///
/// BEWUST ANDERS DAN NODE: ook `None` voor een post die niet iedereen mag
/// lezen. Node gaf de collectie van een fans-only post gewoon, met zijn titel
/// en tekst erin.
pub fn build_post_track_collection(conn: &Connection, base: &str, site: &JsRow, post: &JsRow) -> rusqlite::Result<Option<Value>> {
    if !post.truthy("id") || note_audience(post) != "public" {
        return Ok(None);
    }
    let content = post.or("content").unwrap_or_default();
    let Some(unit) = post_music_type(conn, &content, site_str(site.value("id")).as_deref()) else { return Ok(None) };
    if unit.collection.is_some() || unit.tracks.is_empty() {
        return Ok(None);
    }
    let tracks = loose_tracks_of_post(conn, site.value("id"), &unit.tracks)?;
    if tracks.is_empty() {
        return Ok(None);
    }
    let host = (sql_json(post.value("id")), post.str("slug").unwrap_or_else(|| "null".into()));
    let hosts: HostPosts = tracks.iter().map(|r| (r.str("id").unwrap_or_default(), host.clone())).collect();
    let items = audio_items(conn, base, site, &tracks, &TrackOpts { hosts: Some(&hosts), ..Default::default() })?;
    let me = actor_id(base, &site.str("slug").unwrap_or_default());
    let id = format!("{me}/posts/{}/tracks", js::encode_uri_component(&js::to_js_string(&sql_json(post.value("id")))));
    let Value::Object(mut out) = paged_collection(&id, items, Paging { extra: attributed(&me), ..Default::default() }) else {
        unreachable!("een collectie is een object")
    };
    lend_from_post(base, &mut out, Some(post));
    Ok(Some(Value::Object(out)))
}

/// `leenVanPost(base, site, obj, post)`: de post is de uitgave, en leent zijn
/// titel, tekst, hoes, tags en adres aan de collectie. De eigen naam blijft als
/// `alsoKnownAs` staan als hij afwijkt.
fn lend_from_post(base: &str, obj: &mut Map<String, Value>, post: Option<&JsRow>) {
    let Some(post) = post else { return };
    if post.truthy("title") {
        let title = sql_json(post.value("title"));
        if let Some(name) = obj.get("name").filter(|n| is_truthy(n)).cloned() {
            if name != title {
                obj.insert("alsoKnownAs".into(), name);
            }
        }
        obj.insert("name".into(), title);
    }
    if let Some(text) = post_text(post) {
        obj.insert("content".into(), json!(text));
    }
    if let Some(cover) = post.or("cover_image_url") {
        let plate = image(&absolute(base, &cover));
        obj.insert("image".into(), plate.clone());
        if !obj.get("icon").is_some_and(is_truthy) {
            obj.insert("icon".into(), plate);
        }
    }
    // Van een betaalde post alleen de hashtags uit de teaser: de rest van het
    // lijf staat achter de betaalmuur.
    let content = post.or("content").unwrap_or_default();
    let body = if post.truthy("paid") { paid_teaser_text(post, &content) } else { content };
    let tags = build_hashtag_list(base, text_column(post, "tags").as_deref(), &body, true);
    if !tags.is_empty() {
        obj.insert("tag".into(), Value::Array(tags));
    }
    obj.insert("url".into(), json!(format!("{base}/{}", post.str("slug").unwrap_or_else(|| "null".into()))));
    obj.insert("context".into(), json!(note_id(base, &js::to_js_string(&sql_json(post.value("id"))))));
}

/// `tekstVanPost(post)`: de excerpt, anders het lijf zonder shortcodes (die
/// zijn de muziek, niet het verhaal erover), opmaak en hashtags. `None` als er
/// niets overblijft.
///
/// BEWUST ANDERS DAN NODE: van een betaalde post alleen de teaser die zijn
/// Note ook toont. Node leende het hele lijf, betaalmuur en al.
fn post_text(post: &JsRow) -> Option<String> {
    if post.truthy("paid") {
        let content = post.or("content").unwrap_or_default();
        let teaser = paid_teaser_text(post, &content);
        return (!teaser.is_empty()).then_some(teaser);
    }
    let excerpt = post.or("excerpt").unwrap_or_default();
    let excerpt = js::trim(&excerpt);
    if !excerpt.is_empty() {
        return Some(excerpt.to_owned());
    }
    // De klassen staan uitgeschreven: JavaScripts /[a-z]/i kent geen ſ of K
    // (kelvin), de Unicode-vouwing van de regex-crate wel.
    static SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[[A-Za-z]+:[^\]]*\]\]").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static NBSP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&[nN][bB][sS][pP];").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&[A-Za-z#0-9]+;").unwrap());
    static HASHTAG: LazyLock<Regex> = LazyLock::new(|| js_re(r"(^|[JS_SPACE])#[\p{L}\p{M}\p{N}_]+"));
    static SPACE: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
    let mut bare = post.or("content").unwrap_or_default();
    for re in [&*SHORTCODE, &*TAG, &*NBSP, &*ENTITY, &*HASHTAG, &*SPACE] {
        bare = re.replace_all(&bare, " ").into_owned();
    }
    let bare = js::trim(&bare);
    (!bare.is_empty()).then(|| bare.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(content: &str) -> Option<(&'static str, Option<String>, Vec<String>, bool)> {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE playlists (id TEXT, site_id TEXT, kind TEXT);
             INSERT INTO playlists VALUES ('alb','s','album'), ('mix','s','mixtape'), ('pl','s','playlist'), ('raar','s','iets');",
        )
        .unwrap();
        post_music_type(&conn, content, Some("s"))
            .map(|u| (u.kind, u.collection.and_then(|c| c.id), u.tracks, u.lends_metadata))
    }

    #[test]
    fn de_regel_van_de_uitgave() {
        assert!(kind("geen muziek").is_none());
        assert_eq!(kind("[[track:a]] [[track:b]] [[track:a]]"), Some(("playlist", None, vec!["a".into(), "b".into()], true)));
        assert_eq!(kind("[[playlist:alb]]"), Some(("album", Some("alb".into()), vec![], true)));
        assert_eq!(kind("[[playlist:pl]]"), Some(("playlist", Some("pl".into()), vec![], true)));
        assert_eq!(kind("[[playlist:pl]] [[track:x]]"), Some(("album", Some("pl".into()), vec![], true)), "bonustracks");
        assert_eq!(kind("[[playlist:mix]] [[track:x]]"), Some(("mixtape", Some("mix".into()), vec![], true)));
        assert_eq!(kind("[[playlist:raar]]").map(|k| k.0), Some("album"), "een onbekende soort is een album");
        assert_eq!(kind("[[playlist:alb]] [[album:Naam]]").map(|k| (k.0, k.3)), Some(("post", false)));
        assert_eq!(kind("[[playlist:weg]] [[track:x]]").map(|k| (k.0, k.2)), Some(("post", vec!["x".into()])));
    }

    #[test]
    fn de_omschrijving_uit_het_lijf_van_de_post() {
        let row = |excerpt: Option<&str>, content: &str| {
            let conn = Connection::open_in_memory().unwrap();
            conn.query_row("SELECT ? AS excerpt, ? AS content", params![excerpt, content], JsRow::from_row).unwrap()
        };
        assert_eq!(post_text(&row(Some("  Kort  "), "lang")).as_deref(), Some("Kort"), "de excerpt gaat voor");
        assert_eq!(
            post_text(&row(Some(" "), "<p>Drie&nbsp;schetsen &amp; meer.</p>[[track:a]]<div>&NBSP;</div>")).as_deref(),
            Some("Drie schetsen meer.")
        );
        assert_eq!(post_text(&row(None, "[[track:a]]<div>#lofi #zolder</div>")), None, "alleen tags is geen tekst");
        assert_eq!(post_text(&row(None, "Zie\u{feff}#tag en a#b")).as_deref(), Some("Zie en a#b"), "JavaScripts witruimte");
        assert_eq!(post_text(&row(None, "[[ſtrack:a]] [[Track:b]]")).as_deref(), Some("[[ſtrack:a]]"), "geen Unicode-vouwing");
    }

    #[test]
    fn licenties_uit_de_eigen_lijst() {
        assert_eq!(licence_uri(Some(" CC BY 4.0 ".into())).as_deref(), Some("http://creativecommons.org/licenses/by/4.0/"));
        assert_eq!(licence_uri(Some("Alle rechten voorbehouden".into())), None);
        assert_eq!(licence_uri(Some("https://x/l".into())).as_deref(), Some("https://x/l"));
    }
}
