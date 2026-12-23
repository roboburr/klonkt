//! Import van een draagbaar inhoudsarchief (`src/services/ArchiveImportService.js`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::ap::migration::{post_links_bijtrekken, record_migrated};
use crate::ap::note::normalize_emoji_story;
use crate::archive_export::FORMAT_VERSION;
use crate::config::Config;
use crate::render::row_object;
use crate::{js, random};

pub const MAX_TOTAL_UNPACKED: usize = 1024 * 1024 * 1024;
pub const MAX_ENTRY_UNPACKED: usize = 512 * 1024 * 1024;
pub const MAX_ZIP_ENTRIES: usize = 20_000;

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn tijd(iso: Option<&Value>) -> Option<String> {
    let s = iso.and_then(Value::as_str)?;
    if s.is_empty() {
        return None;
    }
    js::date_parse(s).map(|_| s.to_owned())
}

fn u16_le(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_le(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Leest een store- of deflate-zip in met harde uitpaklimieten tegen zip-bommen.
pub fn read_archive_zip(buf: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let eocd = (buf.len().saturating_sub(66_000)..=buf.len().saturating_sub(22))
        .rev()
        .find(|&i| u32_le(buf, i) == Some(0x0605_4b50))
        .ok_or_else(|| "geen zip: het eind-record ontbreekt".to_owned())?;

    let count = u16_le(buf, eocd + 10).unwrap_or(0) as usize;
    if count > MAX_ZIP_ENTRIES {
        return Err(format!("te veel ingangen in de zip ({count}, hooguit {MAX_ZIP_ENTRIES})"));
    }
    let mut p = u32_le(buf, eocd + 16).unwrap_or(0) as usize;
    let mut over = MAX_TOTAL_UNPACKED;

    for _ in 0..count {
        if u32_le(buf, p) != Some(0x0201_4b50) {
            return Err("beschadigde zip: centrale ingang klopt niet".into());
        }
        let methode = u16_le(buf, p + 10).ok_or_else(|| "beschadigde zip".to_owned())?;
        let gecomp = u32_le(buf, p + 20).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let belooft = u32_le(buf, p + 24).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let naam_len = u16_le(buf, p + 28).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let extra_len = u16_le(buf, p + 30).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let comment_len = u16_le(buf, p + 32).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let local_off = u32_le(buf, p + 42).ok_or_else(|| "beschadigde zip".to_owned())? as usize;

        let naam_bytes = buf.get(p + 46..p + 46 + naam_len).ok_or_else(|| "beschadigde zip".to_owned())?;
        let naam = String::from_utf8_lossy(naam_bytes).into_owned();
        let l_naam = u16_le(buf, local_off + 26).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let l_extra = u16_le(buf, local_off + 28).ok_or_else(|| "beschadigde zip".to_owned())? as usize;
        let start = local_off.saturating_add(30).saturating_add(l_naam).saturating_add(l_extra);
        let end = start.saturating_add(gecomp);
        let rauw = buf.get(start..end).ok_or_else(|| format!("beschadigde zip: {naam} loopt voorbij het eind"))?;

        if !naam.ends_with('/') {
            if methode != 0 && methode != 8 {
                return Err(format!("zip-ingang {naam}: onbekende compressie (methode {methode})"));
            }
            let mag = MAX_ENTRY_UNPACKED.min(over);
            let te_groot = || {
                format!(
                    "zip-ingang {naam} wordt uitgepakt te groot (alles samen hooguit {} MB, één ingang hooguit {} MB)",
                    MAX_TOTAL_UNPACKED / 1_048_576,
                    MAX_ENTRY_UNPACKED / 1_048_576
                )
            };
            if belooft > mag {
                return Err(te_groot());
            }
            let inhoud = if methode == 8 {
                let mut dec = DeflateDecoder::new(rauw).take((mag + 1) as u64);
                let mut out = Vec::with_capacity(belooft.min(4 * 1024 * 1024));
                dec.read_to_end(&mut out).map_err(|e| format!("zip uitpakken ({naam}): {e}"))?;
                if out.len() > mag {
                    return Err(te_groot());
                }
                out
            } else {
                if rauw.len() > mag {
                    return Err(te_groot());
                }
                rauw.to_vec()
            };
            over -= inhoud.len();
            files.insert(naam, inhoud);
        }

        p = p.saturating_add(46).saturating_add(naam_len).saturating_add(extra_len).saturating_add(comment_len);
    }

    Ok(files)
}

fn veilig_media_pad(media_root: &Path, url_pad: &str) -> Option<PathBuf> {
    if !url_pad.starts_with("/media/") {
        return None;
    }
    let rel = js::decode_uri_component(&url_pad["/media/".len()..]).unwrap_or_else(|| url_pad["/media/".len()..].to_owned());
    let mut parts = Vec::new();
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => return None,
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = media_root.to_path_buf();
    for p in parts {
        out.push(p);
    }
    Some(out)
}

fn pad_van_origineel(u: Option<&Value>) -> Option<String> {
    let s = u.and_then(Value::as_str)?;
    if s.starts_with("/media/") {
        return Some(s.to_owned());
    }
    let parsed = url::Url::parse(s).ok()?;
    let p = parsed.path();
    p.starts_with("/media/").then(|| p.to_owned())
}

fn basename(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or("")
}

fn bestemming(a: &Value) -> String {
    if let Some(p) = pad_van_origineel(a.get("shaer:originalUrl")) {
        return p;
    }
    let url = a.get("url").and_then(Value::as_str).unwrap_or("");
    format!("/media/archief/{}", basename(url))
}

enum Werk {
    Media { doel: PathBuf, bytes: Vec<u8> },
    Reply { post_id: String, it: Value },
    Track {
        id: String,
        t: Value,
        naam: Option<String>,
        bytes: Option<Vec<u8>>,
        doel: Option<PathBuf>,
        hoes: Option<String>,
    },
    Playlist {
        p: Value,
        id: String,
        items: Vec<(String, i64)>,
        hoes: Option<String>,
    },
    Post {
        id: String,
        obj: Value,
        oude_uri: Option<String>,
    },
}

fn hoes_terug(
    files: &BTreeMap<String, Vec<u8>>,
    media_root: &Path,
    bestand: Option<&str>,
    werk: &mut Vec<Werk>,
) -> Option<String> {
    let b = bestand?;
    let bytes = files.get(b)?;
    if bytes.is_empty() {
        return None;
    }
    let naam = basename(b);
    if naam.is_empty() || naam.starts_with('.') {
        return None;
    }
    let url_pad = format!("/media/archief/{naam}");
    let doel = veilig_media_pad(media_root, &url_pad)?;
    werk.push(Werk::Media { doel, bytes: bytes.clone() });
    Some(url_pad)
}

#[allow(clippy::too_many_arguments)]
pub fn import_archive(
    conn: &Connection,
    cfg: &Config,
    files: &BTreeMap<String, Vec<u8>>,
    slug: &str,
    dry_run: bool,
    overwrite: bool,
) -> Result<Map<String, Value>, String> {
    let mut rapport = json!({
        "formatVersion": null,
        "origin": null,
        "idsBehouden": null,
        "posts": 0,
        "overgeslagen": 0,
        "overschreven": 0,
        "replies": 0,
        "media": 0,
        "mediaMissing": 0,
        "gemist": [],
        "waarschuwingen": [],
        "tracks": 0,
        "tracksMissing": 0,
        "tracksLinks": 0,
        "playlists": 0,
        "linksBijgetrokken": 0,
    })
    .as_object()
    .unwrap()
    .clone();

    let manifest_buf = files.get("manifest.json").ok_or_else(|| "geen manifest.json: dit is geen inhoudsarchief".to_owned())?;
    let manifest: Value = serde_json::from_slice(manifest_buf).map_err(|e| format!("manifest.json ongeldig: {e}"))?;
    let fmt = manifest.get("formatVersion").and_then(Value::as_u64).ok_or_else(|| "manifest zonder bruikbare formatVersion".to_owned())?;
    rapport.insert("formatVersion".into(), json!(fmt));
    if fmt > u64::from(FORMAT_VERSION) {
        return Err(format!("archiefversie {fmt} is nieuwer dan deze Klonkt kent ({FORMAT_VERSION}); geweigerd"));
    }

    let site = conn
        .query_row("SELECT * FROM sites WHERE slug = ?", [slug], row_object)
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("onbekende site: {slug}"))?;
    let site_id = site.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let owner_id = site.get("owner_id").and_then(Value::as_str).unwrap_or("").to_owned();

    let eigen_origin = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let man_origin = manifest.get("origin").and_then(Value::as_str).unwrap_or("");
    rapport.insert("origin".into(), manifest.get("origin").cloned().unwrap_or(Value::Null));
    let ids_behouden = !man_origin.is_empty() && !eigen_origin.is_empty() && man_origin == eigen_origin;
    rapport.insert("idsBehouden".into(), json!(ids_behouden));
    let mut warnings: Vec<String> = Vec::new();
    if !ids_behouden {
        warnings.push(format!(
            "origin verschilt (archief {} vs deze site {}): de berichten krijgen een nieuw AP-adres. Hun interne id blijft, dus verwijzingen binnen je site blijven kloppen.",
            if man_origin.is_empty() { "?" } else { man_origin },
            if eigen_origin.is_empty() { "?" } else { eigen_origin },
        ));
    }

    let mut gemist: Vec<Value> = Vec::new();
    let mut post_cnt = 0u64;
    let mut skipped = 0u64;
    let mut overwritten = 0u64;
    let mut reply_cnt = 0u64;
    let mut media_cnt = 0u64;
    let mut media_missing = 0u64;
    let mut tracks_cnt = 0u64;
    let mut tracks_missing = 0u64;
    let mut tracks_links = 0u64;
    let mut playlists_cnt = 0u64;

    let mut id_kaart: HashMap<String, String> = HashMap::new();
    let mut schrijf: Vec<Werk> = Vec::new();

    for (pad, bytes) in files {
        if !(pad.starts_with("posts/") && pad.ends_with(".json")) {
            continue;
        }
        let o: Value = serde_json::from_slice(bytes).map_err(|e| format!("{pad}: {e}"))?;
        let raw_id_tail = o
            .get("id")
            .and_then(Value::as_str)
            .and_then(|s| s.split("/ap/notes/").nth(1))
            .and_then(|s| js::decode_uri_component(s))
            .unwrap_or_else(|| basename(pad).trim_end_matches(".json").to_owned());
        let oud_id = raw_id_tail;
        let nieuw_id = oud_id.clone();
        id_kaart.insert(oud_id.clone(), nieuw_id.clone());

        let slug_val = o.get("shaer:slug").and_then(Value::as_str).unwrap_or(&nieuw_id);
        let botsing = conn
            .query_row("SELECT 1 FROM posts WHERE id = ?", [&nieuw_id], |_| Ok(()))
            .optional()
            .unwrap_or(None)
            .is_some()
            || conn
                .query_row("SELECT 1 FROM posts WHERE site_id = ? AND slug = ?", [&site_id, slug_val], |_| Ok(()))
                .optional()
                .unwrap_or(None)
                .is_some();

        if botsing && !overwrite {
            skipped += 1;
            continue;
        }
        if botsing {
            overwritten += 1;
        }

        if let Some(atts) = o.get("attachment").and_then(Value::as_array) {
            for a in atts {
                if a.get("shaer:availability").and_then(Value::as_str) == Some("missing") {
                    media_missing += 1;
                    gemist.push(json!({
                        "post": o.get("shaer:slug"),
                        "url": a.get("shaer:originalUrl").or_else(|| a.get("url")),
                    }));
                    continue;
                }
                let aurl = a.get("url").and_then(Value::as_str).unwrap_or("");
                let Some(abuf) = files.get(aurl) else {
                    warnings.push(format!("archief verwijst naar {aurl}, dat er niet in zit"));
                    continue;
                };
                if let Some(expected_sha) = a.get("shaer:sha256").and_then(Value::as_str)
                    && sha256_hex(abuf) != expected_sha
                {
                    warnings.push(format!("{aurl}: checksum klopt niet, overgeslagen"));
                    continue;
                }
                let dest_url = bestemming(a);
                let Some(doel) = veilig_media_pad(&cfg.media_path, &dest_url) else {
                    warnings.push(format!("{aurl}: onbruikbaar doelpad, overgeslagen"));
                    continue;
                };
                schrijf.push(Werk::Media { doel, bytes: abuf.clone() });
                media_cnt += 1;
            }
        }
        let oude_uri = o.get("id").and_then(Value::as_str).map(str::to_owned);
        schrijf.push(Werk::Post { id: nieuw_id, obj: o, oude_uri });
        post_cnt += 1;
    }

    for (pad, bytes) in files {
        if !pad.starts_with("replies/") {
            continue;
        }
        let coll: Value = match serde_json::from_slice(bytes) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if coll.get("shaer:archive") != Some(&Value::Bool(true)) {
            warnings.push(format!("{pad}: niet gemarkeerd als archief, overgeslagen"));
            continue;
        }
        let oud_id = basename(pad).trim_end_matches(".json");
        let Some(post_id) = id_kaart.get(oud_id).cloned() else { continue };
        if let Some(items) = coll.get("orderedItems").and_then(Value::as_array) {
            for it in items {
                schrijf.push(Werk::Reply { post_id: post_id.clone(), it: it.clone() });
                reply_cnt += 1;
            }
        }
    }

    // Tracks
    let mut track_werk = Vec::new();
    let mut bekende_tracks = HashSet::new();
    if let Some(tbuf) = files.get("tracks.json") {
        match serde_json::from_slice::<Value>(tbuf) {
            Ok(coll) => {
                if coll.get("shaer:archive") != Some(&Value::Bool(true)) {
                    warnings.push("tracks.json: niet gemarkeerd als archief, overgeslagen".into());
                } else if let Some(items) = coll.get("orderedItems").and_then(Value::as_array) {
                    for t in items {
                        let id = js::trim(t.get("id").and_then(Value::as_str).unwrap_or("")).to_owned();
                        if id.is_empty() {
                            continue;
                        }
                        let bestand = t.get("shaer:file").and_then(Value::as_str);
                        let bytes = bestand.and_then(|b| files.get(b));
                        let links_len = t.get("url").and_then(Value::as_array).map(|a| a.iter().filter(|u| !u.is_null()).count()).unwrap_or(0);
                        let alleen_links = t.get("shaer:availability").and_then(Value::as_str) == Some("linkOnly")
                            || (bestand.is_none() && links_len > 0);
                        if bytes.is_none_or(|b| b.is_empty()) && !alleen_links {
                            tracks_missing += 1;
                            let name = t.get("name").and_then(Value::as_str).unwrap_or(&id);
                            warnings.push(format!("{name}: geluidsbestand zit niet in het archief, track niet aangemaakt"));
                            continue;
                        }
                        if alleen_links {
                            let hoes = hoes_terug(files, &cfg.media_path, t.get("shaer:coverFile").and_then(Value::as_str), &mut track_werk);
                            bekende_tracks.insert(id.clone());
                            track_werk.push(Werk::Track { id, t: t.clone(), naam: None, bytes: None, doel: None, hoes });
                            tracks_cnt += 1;
                            tracks_links += 1;
                            continue;
                        }
                        let naam = basename(bestand.unwrap_or("")).to_owned();
                        if naam.is_empty() || naam.starts_with('.') {
                            let name = t.get("name").and_then(Value::as_str).unwrap_or(&id);
                            warnings.push(format!("{name}: onbruikbare bestandsnaam, overgeslagen"));
                            continue;
                        }
                        let hoes = hoes_terug(files, &cfg.media_path, t.get("shaer:coverFile").and_then(Value::as_str), &mut track_werk);
                        let doel = cfg.audio_path.join(&naam);
                        bekende_tracks.insert(id.clone());
                        track_werk.push(Werk::Track {
                            id,
                            t: t.clone(),
                            naam: Some(naam),
                            bytes: bytes.cloned(),
                            doel: Some(doel),
                            hoes,
                        });
                        tracks_cnt += 1;
                    }
                }
            }
            Err(_) => warnings.push("tracks.json is onleesbaar".into()),
        }
    }

    // Playlists
    let mut playlist_werk = Vec::new();
    if let Some(pbuf) = files.get("playlists.json") {
        match serde_json::from_slice::<Value>(pbuf) {
            Ok(coll) if coll.get("shaer:archive") == Some(&Value::Bool(true)) => {
                if let Some(items) = coll.get("orderedItems").and_then(Value::as_array) {
                    for p in items {
                        let id = js::trim(p.get("id").and_then(Value::as_str).unwrap_or("")).to_owned();
                        if id.is_empty() {
                            continue;
                        }
                        let raw_tracks = p.get("shaer:tracks").and_then(Value::as_array).cloned().unwrap_or_default();
                        let mut valid_items = Vec::new();
                        for (idx, x) in raw_tracks.iter().enumerate() {
                            let tid = x.get("id").map(js::to_js_string).unwrap_or_default();
                            if bekende_tracks.contains(&tid) {
                                let pos = x.get("position").and_then(Value::as_i64).unwrap_or(idx as i64);
                                valid_items.push((tid, pos));
                            }
                        }
                        let kwijt = raw_tracks.len().saturating_sub(valid_items.len());
                        if kwijt > 0 {
                            let name = p.get("name").and_then(Value::as_str).unwrap_or(&id);
                            warnings.push(format!("playlist {name}: {kwijt} nummer(s) ontbreken en zijn eruit gelaten"));
                        }
                        let hoes = hoes_terug(files, &cfg.media_path, p.get("shaer:coverFile").and_then(Value::as_str), &mut playlist_werk);
                        playlist_werk.push(Werk::Playlist { p: p.clone(), id, items: valid_items, hoes });
                        playlists_cnt += 1;
                    }
                }
            }
            Err(_) => warnings.push("playlists.json is onleesbaar".into()),
            _ => {}
        }
    }

    rapport.insert("posts".into(), json!(post_cnt));
    rapport.insert("overgeslagen".into(), json!(skipped));
    rapport.insert("overschreven".into(), json!(overwritten));
    rapport.insert("replies".into(), json!(reply_cnt));
    rapport.insert("media".into(), json!(media_cnt));
    rapport.insert("mediaMissing".into(), json!(media_missing));
    rapport.insert("gemist".into(), Value::Array(gemist));
    rapport.insert("tracks".into(), json!(tracks_cnt));
    rapport.insert("tracksMissing".into(), json!(tracks_missing));
    rapport.insert("tracksLinks".into(), json!(tracks_links));
    rapport.insert("playlists".into(), json!(playlists_cnt));

    if dry_run {
        rapport.insert("waarschuwingen".into(), json!(warnings));
        return Ok(rapport);
    }

    conn.execute_batch("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
    let run = (|| -> Result<(), String> {
        let mut ins_post = conn
            .prepare(
                "INSERT OR REPLACE INTO posts
                 (id, site_id, slug, author_id, title, content, excerpt, status, cover_image_url, cover_alt, cover_video_url,
                  pinned, type, tags, published_at, created_at, updated_at, noindex, publish_at, fan_only, nsfw, language,
                  content_warning, poll_json, quote_uri, quote_actor, ap_visibility, paid, paid_min_cents, view_count, c2s_attachments, emoji_story_json, origin_server)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,'import')",
            )
            .map_err(|e| e.to_string())?;
        let mut ins_reply = conn
            .prepare(
                "INSERT OR IGNORE INTO ap_interactions
                 (kind, post_id, object_uri, actor_uri, actor_name, actor_handle, content, published, parent_uri, visibility, created_at)
                 VALUES ('reply', ?, ?, ?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
            )
            .map_err(|e| e.to_string())?;

        for item in schrijf.iter().chain(track_werk.iter()).chain(playlist_werk.iter()) {
            match item {
                Werk::Media { doel, bytes } => {
                    if let Some(par) = doel.parent() {
                        std::fs::create_dir_all(par).map_err(|e| e.to_string())?;
                    }
                    // Een archief van voor shaer-5la3 kan foto's met hun plek
                    // dragen. Wat we niet kunnen lezen schrijven we zoals het
                    // was: het is al van deze persoon.
                    let schoon = crate::media_privacy::strip_image(bytes);
                    std::fs::write(doel, schoon.as_deref().unwrap_or(bytes)).map_err(|e| e.to_string())?;
                }
                Werk::Reply { post_id, it } => {
                    let vis = match it.get("shaer:visibility").and_then(Value::as_str) {
                        Some(v @ ("public" | "unlisted" | "followers" | "direct")) => v,
                        _ => "onbekend",
                    };
                    ins_reply
                        .execute(params![
                            post_id,
                            it.get("id").and_then(Value::as_str).unwrap_or(""),
                            it.get("attributedTo").and_then(Value::as_str).unwrap_or(""),
                            it.get("shaer:actorName").and_then(Value::as_str),
                            it.get("shaer:actorHandle").and_then(Value::as_str),
                            it.get("content").and_then(Value::as_str).unwrap_or(""),
                            it.get("published").and_then(Value::as_str),
                            it.get("inReplyTo").and_then(Value::as_str),
                            vis,
                        ])
                        .map_err(|e| e.to_string())?;
                }
                Werk::Track { id, t, naam, bytes, doel, hoes } => {
                    let mut media_id: Option<String> = None;
                    if let (Some(d), Some(b), Some(nm)) = (doel, bytes, naam) {
                        if let Some(par) = d.parent() {
                            std::fs::create_dir_all(par).map_err(|e| e.to_string())?;
                        }
                        std::fs::write(d, b).map_err(|e| e.to_string())?;
                        let mid = random::uuid_v4();
                        let mime = t.get("shaer:mediaType").and_then(Value::as_str).unwrap_or("audio/mpeg");
                        conn.execute(
                            "INSERT INTO media (id, site_id, filename, mime_type, size, storage_path) VALUES (?,?,?,?,?,?)",
                            params![mid, site_id, nm, mime, b.len() as i64, d.to_string_lossy().as_ref()],
                        )
                        .map_err(|e| e.to_string())?;
                        media_id = Some(mid);
                    }
                    let link = |k: &str| -> Option<String> {
                        t.get("url")
                            .and_then(Value::as_array)?
                            .iter()
                            .filter_map(Value::as_str)
                            .find(|u| u.contains(k))
                            .map(str::to_owned)
                    };
                    conn.execute(
                        "INSERT OR REPLACE INTO audio_tracks
                         (id, site_id, title, artist, album, duration, media_id, position, credit, license,
                          cover_url, downloadable, fedi_open, link_spotify, link_youtube, link_soundcloud)
                         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                        params![
                            id,
                            site_id,
                            t.get("name").and_then(Value::as_str).unwrap_or("zonder titel"),
                            t.get("artist").and_then(Value::as_str),
                            t.get("album").and_then(Value::as_str),
                            t.get("duration").and_then(Value::as_i64),
                            media_id,
                            t.get("position").and_then(Value::as_i64),
                            t.get("credit").and_then(Value::as_str),
                            t.get("license").and_then(Value::as_str),
                            hoes.as_deref(),
                            i32::from(t.get("shaer:downloadable").is_some_and(crate::ap::is_truthy)),
                            i32::from(t.get("shaer:fediOpen").is_some_and(crate::ap::is_truthy)),
                            link("spotify"),
                            link("youtube"),
                            link("soundcloud"),
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                }
                Werk::Playlist { p, id, items, hoes } => {
                    conn.execute(
                        "INSERT OR REPLACE INTO playlists (id, site_id, title, artist, year, cover_url, kind) VALUES (?,?,?,?,?,?,?)",
                        params![
                            id,
                            site_id,
                            p.get("name").and_then(Value::as_str).unwrap_or("zonder titel"),
                            p.get("artist").and_then(Value::as_str),
                            p.get("year").and_then(Value::as_i64),
                            hoes.as_deref(),
                            p.get("shaer:kind").and_then(Value::as_str),
                        ],
                    )
                    .map_err(|e| e.to_string())?;
                    conn.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?", [id])
                        .map_err(|e| e.to_string())?;
                    let mut ins_pt = conn
                        .prepare("INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)")
                        .map_err(|e| e.to_string())?;
                    for (tid, pos) in items {
                        ins_pt.execute(params![id, tid, pos]).map_err(|e| e.to_string())?;
                    }
                }
                Werk::Post { id, obj, .. } => {
                    let bijlagen = obj.get("attachment").and_then(Value::as_array).cloned().unwrap_or_default();
                    let pad_van = |a: &Value| -> Option<String> {
                        if a.get("shaer:availability").and_then(Value::as_str) != Some("missing") {
                            Some(bestemming(a))
                        } else {
                            pad_van_origineel(a.get("shaer:originalUrl"))
                        }
                    };
                    let met_rol = |rol: &str| bijlagen.iter().find(|a| a.get("shaer:role").and_then(Value::as_str) == Some(rol));
                    let c2s: Vec<Value> = bijlagen
                        .iter()
                        .filter(|a| a.get("shaer:role").and_then(Value::as_str) == Some("c2s"))
                        .filter_map(|a| {
                            let u = pad_van(a)?;
                            let poster = bijlagen
                                .iter()
                                .find(|x| {
                                    x.get("shaer:role").and_then(Value::as_str) == Some("poster")
                                        && x.get("shaer:posterFor").and_then(Value::as_str) == Some(u.as_str())
                                })
                                .and_then(pad_van);
                            let mut m = Map::new();
                            m.insert("url".into(), json!(u));
                            if let Some(mt) = a.get("mediaType") {
                                m.insert("mediaType".into(), mt.clone());
                            }
                            if let Some(nm) = a.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                                m.insert("name".into(), json!(nm));
                            }
                            if let Some(ps) = poster {
                                m.insert("poster".into(), json!(ps));
                            }
                            Some(Value::Object(m))
                        })
                        .collect();

                    let mut story = obj.get("shaer:emojiStory").and_then(normalize_emoji_story);
                    if let Some(Value::Object(ref mut sm)) = story
                        && let Some(rend) = sm.get("render").and_then(Value::as_str).map(str::to_owned)
                    {
                        let nieuw = bijlagen
                            .iter()
                            .find(|a| a.get("shaer:originalUrl").and_then(Value::as_str).is_some_and(|u| u.ends_with(&rend)))
                            .and_then(pad_van);
                        if let Some(n) = nieuw {
                            sm.insert("render".into(), json!(n));
                        } else {
                            sm.remove("render");
                        }
                    }

                    let opties = obj.get("oneOf").or_else(|| obj.get("anyOf")).and_then(Value::as_array);
                    let poll_json = opties.map(|arr| {
                        let opts: Vec<Value> = arr.iter().map(|x| json!({ "name": x.get("name") })).collect();
                        js::stringify(&json!({
                            "multiple": obj.get("anyOf").is_some_and(Value::is_array),
                            "options": opts,
                            "endTime": obj.get("endTime"),
                            "closed": obj.get("closed").is_some_and(crate::ap::is_truthy),
                        }))
                    });

                    let tags: Option<String> = obj.get("tag").and_then(Value::as_array).map(|arr| {
                        arr.iter()
                            .filter(|t| t.get("type").and_then(Value::as_str) == Some("Hashtag"))
                            .filter_map(|t| t.get("name").and_then(Value::as_str))
                            .map(|n| n.strip_prefix('#').unwrap_or(n))
                            .collect::<Vec<_>>()
                            .join(", ")
                    });
                    let lang = obj
                        .get("contentMap")
                        .and_then(Value::as_object)
                        .and_then(|m| m.keys().next())
                        .cloned();
                    let pub_at = tijd(obj.get("published"));
                    let upd_at = tijd(obj.get("updated")).or_else(|| pub_at.clone());

                    ins_post
                        .execute(params![
                            id,
                            site_id,
                            obj.get("shaer:slug").and_then(Value::as_str).unwrap_or(id),
                            owner_id,
                            obj.get("name").and_then(Value::as_str),
                            obj.get("content").and_then(Value::as_str).unwrap_or(""),
                            obj.get("shaer:excerpt").and_then(Value::as_str),
                            obj.get("shaer:status").and_then(Value::as_str).unwrap_or("draft"),
                            met_rol("cover").and_then(pad_van),
                            obj.get("shaer:coverAlt").and_then(Value::as_str),
                            met_rol("coverVideo").and_then(pad_van),
                            i32::from(obj.get("shaer:pinned").is_some_and(crate::ap::is_truthy)),
                            obj.get("shaer:type").and_then(Value::as_str).unwrap_or("post"),
                            tags,
                            pub_at,
                            pub_at,
                            upd_at,
                            i32::from(obj.get("shaer:noindex").is_some_and(crate::ap::is_truthy)),
                            tijd(obj.get("shaer:publishAt")),
                            i32::from(obj.get("shaer:fanOnly").is_some_and(crate::ap::is_truthy)),
                            i32::from(obj.get("sensitive").is_some_and(crate::ap::is_truthy)),
                            lang,
                            obj.get("summary").and_then(Value::as_str),
                            poll_json,
                            obj.get("quoteUrl").and_then(Value::as_str),
                            obj.get("shaer:quoteActor").and_then(Value::as_str),
                            obj.get("shaer:apVisibility").and_then(Value::as_str),
                            i32::from(obj.get("shaer:paid").is_some_and(crate::ap::is_truthy)),
                            obj.get("shaer:paidMinCents").and_then(Value::as_i64),
                            obj.get("shaer:viewCount").and_then(Value::as_i64).unwrap_or(0),
                            (!c2s.is_empty()).then(|| js::stringify(&Value::Array(c2s))),
                            story.as_ref().map(js::stringify),
                        ])
                        .map_err(|e| e.to_string())?;
                }
            }
        }

        if !ids_behouden && !eigen_origin.is_empty() {
            let actor = manifest.get("actor").and_then(Value::as_str).unwrap_or("");
            for item in &schrijf {
                if let Werk::Post { id, obj, oude_uri: Some(origin) } = item {
                    let fan_only = obj.get("shaer:fanOnly").is_some_and(crate::ap::is_truthy);
                    let direct = obj.get("shaer:apVisibility").and_then(Value::as_str) == Some("direct");
                    record_migrated(
                        conn,
                        slug,
                        origin,
                        &format!("{eigen_origin}/ap/notes/{}", js::encode_uri_component(id)),
                        actor,
                        !(fan_only || direct),
                    );
                }
            }
        }

        if !man_origin.is_empty() && man_origin != eigen_origin {
            let links = post_links_bijtrekken(conn, &site_id, man_origin.trim_end_matches('/'));
            rapport.insert("linksBijgetrokken".into(), json!(links));
        }

        Ok(())
    })();

    match run {
        Ok(()) => {
            conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
            rapport.insert("waarschuwingen".into(), json!(warnings));
            Ok(rapport)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}
