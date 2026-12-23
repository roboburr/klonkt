//! Draagbaar inhoudsarchief en eigen gegevens (`services/ArchiveExportService.js`,
//! `services/MemberDownload.js` en `importFollowing` uit `ArchiveImportService.js`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::ap::conversation_key::participants_of_key;
use crate::ap::music::iso_sql;
use crate::ap::note::parse_emoji_story;
use crate::ap::timeline::whole_conversations;
use crate::config::Config;
use crate::html_sanitize::to_plain_text;
use crate::js;
use crate::pap::pap_media_suspended;
use crate::row::JsRow;

pub const FORMAT_VERSION: u32 = 2;

/// `stableJson(value)`: JSON met op UTF-16 gesorteerde sleutels en 2 spaties inspringen.
pub fn stable_json(value: &Value) -> String {
    fn sort_val(v: &Value) -> Value {
        match v {
            Value::Array(a) => Value::Array(a.iter().map(sort_val).collect()),
            Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                let mut out = Map::new();
                for k in keys {
                    if let Some(val) = m.get(k) {
                        out.insert(k.clone(), sort_val(val));
                    }
                }
                Value::Object(out)
            }
            _ => v.clone(),
        }
    }
    let sorted = sort_val(value);
    format!("{}\n", serde_json::to_string_pretty(&sorted).unwrap_or_else(|_| "null".into()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

// ── CRC32 (deterministische store-zip zoals zlib.crc32 in Node) ────────────────

static CRC_TABLE: LazyLock<[u32; 256]> = LazyLock::new(|| {
    let mut t = [0u32; 256];
    for (n, slot) in t.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    t
});

pub fn crc32_update(buf: &[u8], prev: u32) -> u32 {
    let mut c = !prev;
    for &b in buf {
        c = (c >> 8) ^ CRC_TABLE[((c ^ u32::from(b)) & 0xFF) as usize];
    }
    !c
}

#[derive(Clone, Debug)]
pub enum ExportEntry {
    Bytes(Vec<u8>),
    Disk { path: PathBuf, length: u64, crc: u32, sha256: String },
}

impl ExportEntry {
    pub fn len(&self) -> u64 {
        match self {
            ExportEntry::Bytes(b) => b.len() as u64,
            ExportEntry::Disk { length, .. } => *length,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn crc(&self) -> u32 {
        match self {
            ExportEntry::Bytes(b) => crc32_update(b, 0),
            ExportEntry::Disk { crc, .. } => *crc,
        }
    }

    fn sha256(&self) -> String {
        match self {
            ExportEntry::Bytes(b) => sha256_hex(b),
            ExportEntry::Disk { sha256, .. } => sha256.clone(),
        }
    }
}

fn read_disk_entry(path: &Path, lazy: bool) -> Option<(String, ExportEntry)> {
    if !lazy {
        let bytes = std::fs::read(path).ok()?;
        let hash = sha256_hex(&bytes);
        return Some((hash, ExportEntry::Bytes(bytes)));
    }
    let f = File::open(path).ok()?;
    let mut reader = BufReader::new(f);
    let mut buf = vec![0u8; 64 * 1024];
    let mut hasher = Sha256::new();
    let mut crc = 0u32;
    let mut length = 0u64;
    loop {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        hasher.update(slice);
        crc = crc32_update(slice, crc);
        length += n as u64;
    }
    let hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let hash_copy = hash.clone();
    Some((hash, ExportEntry::Disk { path: path.to_path_buf(), length, crc, sha256: hash_copy }))
}

// ── Tijdstempels, MIME en paden ───────────────────────────────────────────────

fn to_iso(v: &rusqlite::types::Value) -> Option<String> {
    let ts = match v {
        rusqlite::types::Value::Integer(n) => crate::js::epoch_ms(*n as f64),
        rusqlite::types::Value::Real(n) => crate::js::epoch_ms(*n),
        rusqlite::types::Value::Text(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                static NO_ZONE: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(:\d{2}(\.\d+)?)?$").unwrap());
                if NO_ZONE.is_match(t) {
                    js::db_date_parse(&format!("{}Z", t.replacen(' ', "T", 1)))
                } else {
                    js::date_parse(t)
                }
            }
        }
        _ => None,
    }?;
    js::iso(ts)
}

fn ext_of(u: &str) -> String {
    static EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.(\w+)$").unwrap());
    let path = u.split('?').next().unwrap_or("");
    EXT_RE.captures(path).map(|c| c[1].to_ascii_lowercase()).unwrap_or_default()
}

fn mime_of(u: &str) -> &'static str {
    match ext_of(u).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

fn as2_type_of(mime: &str) -> &'static str {
    if mime.starts_with("video/") {
        "Video"
    } else if mime.starts_with("audio/") {
        "Audio"
    } else {
        "Image"
    }
}

/// `resolveAudioPath(storagePath, fs)` uit `config/paths.js`.
pub fn resolve_audio_path(audio_root: &Path, storage_path: &str) -> Option<PathBuf> {
    if storage_path.is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(name) = Path::new(storage_path).file_name() {
        candidates.push(audio_root.join(name));
    }
    if let Ok(abs) = std::path::absolute(storage_path) {
        candidates.push(abs);
    }
    candidates.into_iter().find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// `mediaFile(urlPath)` uit `config/paths.js`: het bestand achter een
/// `/media`-pad, of `None` als het pad ergens anders uitkomt. `/media/video/`
/// is de uitzondering: dat pad heeft zijn eigen map (shaer-3y5a.1).
pub fn media_file(cfg: &Config, url_path: &str) -> Option<PathBuf> {
    let rel = js::decode_uri_component(url_path)?;
    let rest = rel.strip_prefix("/media/")?;
    let (root, rest) = match rest.strip_prefix("video/") {
        Some(r) => (&cfg.video_path, r),
        None => (&cfg.media_path, rest),
    };
    // `path.resolve(root, rest)`: een absoluut deel begint opnieuw, `..` gaat omhoog.
    let root = std::path::absolute(root).ok()?;
    let mut abs = root.clone();
    for comp in Path::new(rest).components() {
        match comp {
            Component::Normal(s) => abs.push(s),
            Component::CurDir => {}
            Component::ParentDir => {
                abs.pop();
            }
            Component::RootDir | Component::Prefix(_) => abs = PathBuf::from("/"),
        }
    }
    (abs != root && abs.starts_with(&root)).then_some(abs)
}

/// `localMediaPath(url, origin)` uit `services/ArchiveExportService.js`.
pub fn local_media_path(cfg: &Config, url: &str, origin: &str) -> Option<PathBuf> {
    if url.is_empty() {
        return None;
    }
    let p = if url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("http:"))
        || url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"))
    {
        let u = Url::parse(url).ok()?;
        let scheme = if u.scheme().is_empty() { String::new() } else { format!("{}:", u.scheme()) };
        let u_origin = format!("{scheme}//{}", crate::http::request::url_host(&u));
        if u_origin != origin {
            return None;
        }
        u.path().to_owned()
    } else {
        url.to_owned()
    };
    media_file(cfg, &p)
}

// ── Volglijst CSV (export en import) ───────────────────────────────────────────

const CSV_HEADER: &str = "Account address,Show boosts,Notify on new posts,Languages,Featured";

fn csv_field(v: &str) -> String {
    if v.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_owned()
    }
}

/// `followingCsv(slug)` uit `services/ArchiveExportService.js`.
pub fn following_csv(conn: &Connection, slug: &str) -> Option<String> {
    let mut stmt = conn
        .prepare(
            "SELECT actor_uri, handle, auto_boost FROM ap_following
              WHERE slug = ? AND status = 'accepted'
              ORDER BY handle IS NULL, handle, actor_uri",
        )
        .ok()?;
    let rows: Vec<(String, Option<String>, i64)> = stmt
        .query_map([slug], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<i64>>(2)?.unwrap_or(0))))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return None;
    }
    let lines: Vec<String> = rows
        .into_iter()
        .map(|(uri, handle, auto_boost)| {
            let addr = handle.filter(|h| !h.is_empty()).unwrap_or(uri);
            let addr = addr.strip_prefix('@').unwrap_or(&addr);
            format!("{},,,,{}", csv_field(addr), if auto_boost != 0 { "true" } else { "false" })
        })
        .collect();
    Some(format!("{CSV_HEADER}\n{}\n", lines.join("\n")))
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if quoted {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut field));
        } else {
            field.push(c);
        }
        i += 1;
    }
    fields.push(field);
    fields
}

pub struct FollowingCsvRow {
    pub address: String,
    pub featured: bool,
}

/// `parseFollowingCsv(text)` uit `services/ArchiveExportService.js`.
pub fn parse_following_csv(text: &str) -> Vec<FollowingCsvRow> {
    static HDR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^\s*"?account address"?\s*(,|$)"#).unwrap());
    static TRUE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(true|1|yes)$").unwrap());
    let lines: Vec<&str> = text.split(['\n', '\r']).filter(|l| !js::trim(l).is_empty()).collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let start = usize::from(HDR_RE.is_match(lines[0]));
    let mut out = Vec::new();
    for line in &lines[start..] {
        let fields = split_csv_line(line);
        let addr = js::trim(fields.first().map(String::as_str).unwrap_or("")).trim_start_matches('@');
        if addr.is_empty() {
            continue;
        }
        let featured = TRUE_RE.is_match(js::trim(fields.get(4).map(String::as_str).unwrap_or("")));
        out.push(FollowingCsvRow { address: addr.to_owned(), featured });
    }
    out
}

pub struct ImportFollowingReport {
    pub followed: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// `importFollowing(site, csvText, { followFn })` uit `services/ArchiveImportService.js`.
pub async fn import_following(
    state: &crate::app::AppState,
    base: &str,
    slug: &str,
    csv_text: &str,
) -> ImportFollowingReport {
    let rows = parse_following_csv(csv_text);
    let self_pfx = format!("{slug}@");
    let mut report = ImportFollowingReport { followed: 0, skipped: 0, failed: 0 };
    for r in rows {
        if !slug.is_empty() && r.address.starts_with(&self_pfx) {
            report.skipped += 1;
            continue;
        }
        match crate::ap::following::follow_actor(state, base, slug, &r.address, r.featured, true).await {
            crate::ap::following::FollowOutcome::Ok { .. } | crate::ap::following::FollowOutcome::Held { .. } => report.followed += 1,
            crate::ap::following::FollowOutcome::Error { .. } => report.failed += 1,
        }
    }
    report
}

// ── buildArchive & buildPersonalData ──────────────────────────────────────────

fn add_cover(
    cfg: &Config,
    url: &str,
    origin: &str,
    files: &mut BTreeMap<String, ExportEntry>,
    media_count: &mut u64,
    lazy: bool,
) -> Option<String> {
    let disk = local_media_path(cfg, url, origin)?;
    let (hash, entry) = read_disk_entry(&disk, lazy)?;
    let ext = ext_of(url);
    let name = if ext.is_empty() { format!("media/{hash}") } else { format!("media/{hash}.{ext}") };
    if !files.contains_key(&name) {
        files.insert(name.clone(), entry);
        *media_count += 1;
    }
    Some(name)
}

fn audio_library(
    conn: &Connection,
    cfg: &Config,
    site_id: &str,
    origin: &str,
    files: &mut BTreeMap<String, ExportEntry>,
    counts: &mut Map<String, Value>,
    lazy: bool,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT t.*, m.storage_path, m.mime_type FROM audio_tracks t
         LEFT JOIN media m ON m.id = t.media_id
         WHERE t.site_id = ?
         ORDER BY COALESCE(t.position, 999999), t.created_at, t.id",
    ) else {
        return map;
    };
    let tracks: Vec<JsRow> = stmt.query_map([site_id], JsRow::from_row).map(|rs| rs.filter_map(Result::ok).collect()).unwrap_or_default();
    if tracks.is_empty() {
        return map;
    }
    let mut items = Vec::new();
    let mut media_cnt = counts.get("media").and_then(Value::as_u64).unwrap_or(0);
    let mut audio_cnt = 0u64;
    let mut audio_missing = 0u64;
    let mut audio_links = 0u64;

    for t in &tracks {
        let storage_path = t.str("storage_path").unwrap_or_default();
        let disk = resolve_audio_path(&cfg.audio_path, &storage_path);
        let mut name: Option<String> = None;
        let mut hash: Option<String> = None;
        if let Some(p) = disk
            && let Some((h, entry)) = read_disk_entry(&p, lazy)
        {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("mp3").to_ascii_lowercase();
            let n = format!("audio/{h}.{ext}");
            if !files.contains_key(&n) {
                files.insert(n.clone(), entry);
                audio_cnt += 1;
            }
            if let Some(id) = t.str("id") {
                map.insert(id, n.clone());
            }
            name = Some(n);
            hash = Some(h);
        }
        let links: Vec<String> = ["link_spotify", "link_youtube", "link_soundcloud"]
            .into_iter()
            .filter_map(|c| t.or(c))
            .collect();
        let link_only = !t.truthy("media_id") && !links.is_empty();
        if name.is_none() && !link_only {
            audio_missing += 1;
        }
        if link_only {
            audio_links += 1;
        }
        let cover_url = t.or("cover_url");
        let cover_file = cover_url.as_deref().and_then(|u| add_cover(cfg, u, origin, files, &mut media_cnt, lazy));
        let mut item = Map::new();
        item.insert("id".into(), crate::ap::music::sql_json(t.value("id")));
        item.insert("name".into(), json!(t.str("title").unwrap_or_default()));
        if let Some(v) = t.or("artist") {
            item.insert("artist".into(), json!(v));
        }
        if let Some(v) = t.or("album") {
            item.insert("album".into(), json!(v));
        }
        if let Some(v) = t.or("duration") {
            item.insert("duration".into(), json!(v));
        }
        if !matches!(t.value("position"), rusqlite::types::Value::Null) {
            item.insert("position".into(), crate::ap::music::sql_json(t.value("position")));
        }
        if let Some(v) = t.or("credit") {
            item.insert("credit".into(), json!(v));
        }
        if let Some(v) = t.or("license") {
            item.insert("license".into(), json!(v));
        }
        if let Some(v) = cover_url {
            item.insert("shaer:coverUrl".into(), json!(v));
        }
        if let Some(v) = cover_file {
            item.insert("shaer:coverFile".into(), json!(v));
        }
        item.insert("shaer:downloadable".into(), json!(i32::from(t.truthy("downloadable"))));
        item.insert("shaer:fediOpen".into(), json!(i32::from(t.truthy("fedi_open"))));
        item.insert("shaer:mediaType".into(), json!(t.or("mime_type").unwrap_or_else(|| "audio/mpeg".into())));
        if let Some(v) = &name {
            item.insert("shaer:file".into(), json!(v));
        }
        if let Some(v) = &hash {
            item.insert("shaer:sha256".into(), json!(v));
        }
        item.insert(
            "shaer:availability".into(),
            json!(if name.is_some() { "included" } else if link_only { "linkOnly" } else { "missing" }),
        );
        if name.is_none() && !storage_path.is_empty() {
            item.insert("shaer:originalPath".into(), json!(storage_path));
        }
        item.insert("url".into(), Value::Array(links.into_iter().map(Value::from).collect()));
        items.push(Value::Object(item));
    }

    counts.insert("media".into(), json!(media_cnt));
    counts.insert("audio".into(), json!(audio_cnt));
    counts.insert("audioMissing".into(), json!(audio_missing));
    if audio_links > 0 {
        counts.insert("audioLinks".into(), json!(audio_links));
    }
    counts.insert("tracks".into(), json!(items.len()));

    let tracks_doc = json!({
        "@context": ["https://www.w3.org/ns/activitystreams", { "shaer": "https://klonkt.com/ns#" }],
        "type": "OrderedCollection",
        "shaer:archive": true,
        "totalItems": items.len(),
        "orderedItems": items,
    });
    files.insert("tracks.json".into(), ExportEntry::Bytes(stable_json(&tracks_doc).into_bytes()));

    if let Ok(mut pls_st) = conn.prepare("SELECT * FROM playlists WHERE site_id = ? ORDER BY created_at, id") {
        let pls: Vec<JsRow> = pls_st.query_map([site_id], JsRow::from_row).map(|rs| rs.filter_map(Result::ok).collect()).unwrap_or_default();
        if !pls.is_empty() {
            let mut lijst = Vec::new();
            for p in &pls {
                let mut m = Map::new();
                m.insert("id".into(), crate::ap::music::sql_json(p.value("id")));
                m.insert("name".into(), json!(p.str("title").unwrap_or_default()));
                if let Some(v) = p.or("artist") {
                    m.insert("artist".into(), json!(v));
                }
                if let Some(v) = p.or("year") {
                    m.insert("year".into(), json!(v));
                }
                if let Some(v) = p.or("kind") {
                    m.insert("shaer:kind".into(), json!(v));
                }
                let cu = p.or("cover_url");
                if let Some(v) = &cu {
                    m.insert("shaer:coverUrl".into(), json!(v));
                }
                if let Some(cf) = cu.as_deref().and_then(|u| add_cover(cfg, u, origin, files, &mut media_cnt, lazy)) {
                    m.insert("shaer:coverFile".into(), json!(cf));
                }
                let p_tracks: Vec<Value> = conn
                    .prepare("SELECT track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position")
                    .and_then(|mut s| {
                        let rs = s.query_map([p.str("id").unwrap_or_default()], |r| {
                            Ok(json!({ "id": r.get::<_, String>(0)?, "position": r.get::<_, i64>(1)? }))
                        })?;
                        Ok(rs.filter_map(Result::ok).collect())
                    })
                    .unwrap_or_default();
                m.insert("shaer:tracks".into(), Value::Array(p_tracks));
                lijst.push(Value::Object(m));
            }
            counts.insert("media".into(), json!(media_cnt));
            counts.insert("playlists".into(), json!(lijst.len()));
            let pl_doc = json!({
                "@context": ["https://www.w3.org/ns/activitystreams", { "shaer": "https://klonkt.com/ns#" }],
                "type": "OrderedCollection",
                "shaer:archive": true,
                "totalItems": lijst.len(),
                "orderedItems": lijst,
            });
            files.insert("playlists.json".into(), ExportEntry::Bytes(stable_json(&pl_doc).into_bytes()));
        }
    }

    map
}

struct MediaRef {
    url: String,
    name: Option<String>,
    rol: &'static str,
    poster_for: Option<String>,
}

fn media_refs_of(conn: &Connection, post: &JsRow) -> Vec<MediaRef> {
    static IMG_SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<img[^>]+src=["']([^"']+)["'][^>]*>"#).unwrap());
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |url: Option<String>, name: Option<String>, rol: &'static str, poster_for: Option<String>| {
        let Some(u) = url.map(|s| js::trim(&s).to_owned()).filter(|s| !s.is_empty()) else { return };
        if !seen.insert(u.clone()) {
            return;
        }
        out.push(MediaRef { url: u, name: name.filter(|s| !s.is_empty()), rol, poster_for });
    };
    let cover_alt = post.str("cover_alt");
    push(post.str("cover_image_url"), cover_alt.clone(), "cover", None);
    push(post.str("cover_video_url"), cover_alt, "coverVideo", None);
    let content = post.str("content").unwrap_or_default();
    for cap in IMG_SRC.captures_iter(&content) {
        push(Some(cap[1].to_owned()), None, "inline", None);
    }
    for v in crate::video_store::video_attachments(conn, &content).unwrap_or_default() {
        push(Some(v.url), None, "inline", None);
        push(v.poster, None, "inline", None);
    }
    if let Some(raw) = post.str("c2s_attachments")
        && let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&raw)
    {
        for a in list {
            let url = a.get("url").and_then(Value::as_str).map(str::to_owned);
            let name = a.get("name").and_then(Value::as_str).map(str::to_owned);
            let p_name = name.as_deref().map(|n| format!("{n} (poster)"));
            let poster = a.get("poster").and_then(Value::as_str).map(str::to_owned);
            push(url.clone(), name, "c2s", None);
            push(poster, p_name, "poster", url);
        }
    }
    out
}

fn audio_of(conn: &Connection, post: &JsRow, audio_map: &HashMap<String, String>) -> Option<Value> {
    static TRACK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
    let content = post.str("content").unwrap_or_default();
    let mut out = Vec::new();
    for cap in TRACK_RE.captures_iter(&content) {
        let id = &cap[1];
        let Ok(Some(t)) = conn.query_row("SELECT * FROM audio_tracks WHERE id = ?", [id], JsRow::from_row).optional() else {
            continue;
        };
        let mut m = Map::new();
        m.insert("shaer:ref".into(), json!(format!("[[track:{id}]]")));
        if let Some(file) = audio_map.get(id) {
            m.insert("shaer:media".into(), json!(file));
        }
        m.insert("name".into(), crate::ap::music::sql_json(t.value("title")));
        for (col, key) in [("artist", "artist"), ("album", "album"), ("duration", "duration"), ("credit", "credit"), ("license", "license")] {
            if let Some(v) = t.or(col) {
                m.insert(key.into(), json!(v));
            }
        }
        let urls: Vec<Value> = ["link_spotify", "link_youtube", "link_soundcloud"]
            .into_iter()
            .filter_map(|c| t.or(c))
            .map(Value::from)
            .collect();
        m.insert("url".into(), Value::Array(urls));
        out.push(Value::Object(m));
    }
    (!out.is_empty()).then(|| Value::Array(out))
}

fn post_object(conn: &Connection, post: &JsRow, site: &JsRow, origin: &str, attachments: Vec<Value>, audio_map: &HashMap<String, String>) -> Value {
    let title = post.str("title").unwrap_or_default();
    let has_title = !js::trim(&title).is_empty();
    let published = to_iso(post.value("published_at")).or_else(|| to_iso(post.value("created_at")));
    let updated = to_iso(post.value("updated_at"));
    let poll = post
        .str("poll_json")
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|d| {
            let opts = d.get("options")?.as_array()?;
            if opts.len() < 2 {
                return None;
            }
            let mapped: Vec<Value> = opts
                .iter()
                .map(|o| {
                    let n = match o.get("name") {
                        Some(v) if !v.is_null() => js::to_js_string(v),
                        _ => js::to_js_string(o),
                    };
                    json!({ "type": "Note", "name": n })
                })
                .collect();
            Some((
                d.get("multiple").is_some_and(crate::ap::is_truthy),
                mapped,
                d.get("endTime").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned),
                d.get("closed").is_some_and(crate::ap::is_truthy),
            ))
        });
    let tags: Vec<Value> = post
        .str("tags")
        .unwrap_or_default()
        .split(',')
        .map(|s| js::trim(s).to_owned())
        .filter(|s| !s.is_empty())
        .map(|t| {
            let clean = t.strip_prefix('#').unwrap_or(&t);
            json!({
                "type": "Hashtag",
                "name": if t.starts_with('#') { t.clone() } else { format!("#{t}") },
                "href": format!("{origin}/tag/{}", js::encode_uri_component(clean)),
            })
        })
        .collect();

    let mut m = Map::new();
    m.insert("@context".into(), json!(["https://www.w3.org/ns/activitystreams", {
        "shaer": "https://klonkt.com/ns#", "toot": "http://joinmastodon.org/ns#", "Hashtag": "as:Hashtag", "sensitive": "as:sensitive"
    }]));
    let pid = post.str("id").unwrap_or_default();
    let slug = post.str("slug").unwrap_or_default();
    let site_slug = site.str("slug").unwrap_or_default();
    m.insert("id".into(), json!(format!("{origin}/ap/notes/{}", js::encode_uri_component(&pid))));
    m.insert("type".into(), json!(if poll.is_some() { "Question" } else if has_title { "Article" } else { "Note" }));
    m.insert("attributedTo".into(), json!(format!("{origin}/ap/users/{}", js::encode_uri_component(&site_slug))));
    if has_title {
        m.insert("name".into(), json!(title));
    }
    let content = post.str("content").unwrap_or_default();
    m.insert("content".into(), json!(content));
    if let Some(lang) = post.or("language") {
        let mut cm = Map::new();
        cm.insert(lang, json!(content));
        m.insert("contentMap".into(), Value::Object(cm));
    }
    if let Some(cw) = post.or("content_warning") {
        m.insert("summary".into(), json!(cw));
    }
    if post.truthy("nsfw") {
        m.insert("sensitive".into(), json!(true));
    }
    m.insert("published".into(), published.clone().map(Value::from).unwrap_or(Value::Null));
    if let Some(u) = updated
        && Some(&u) != published.as_ref()
    {
        m.insert("updated".into(), json!(u));
    }
    m.insert("url".into(), json!(format!("{origin}/{}", js::encode_uri_component(&slug))));
    if !attachments.is_empty() {
        m.insert("attachment".into(), Value::Array(attachments));
    }
    if !tags.is_empty() {
        m.insert("tag".into(), Value::Array(tags));
    }
    if let Some((multiple, opts, end_time, closed)) = poll {
        m.insert(if multiple { "anyOf" } else { "oneOf" }.into(), Value::Array(opts));
        if let Some(et) = end_time {
            m.insert("endTime".into(), json!(et));
        }
        if closed {
            m.insert("closed".into(), json!(true));
        }
    }
    if let Some(q) = post.or("quote_uri") {
        m.insert("quoteUrl".into(), json!(q));
    }
    if let Some(qa) = post.or("quote_actor") {
        m.insert("shaer:quoteActor".into(), json!(qa));
    }
    m.insert("shaer:slug".into(), json!(slug));
    m.insert("shaer:status".into(), json!(post.or("status").unwrap_or_else(|| "draft".into())));
    for (col, key) in [("excerpt", "shaer:excerpt"), ("type", "shaer:type"), ("ap_visibility", "shaer:apVisibility"), ("cover_alt", "shaer:coverAlt")] {
        if let Some(v) = post.or(col) {
            m.insert(key.into(), json!(v));
        }
    }
    for (col, key) in [("pinned", "shaer:pinned"), ("noindex", "shaer:noindex"), ("fan_only", "shaer:fanOnly"), ("paid", "shaer:paid")] {
        if post.truthy(col) {
            m.insert(key.into(), json!(true));
        }
    }
    if post.truthy("paid") && !matches!(post.value("paid_min_cents"), rusqlite::types::Value::Null) {
        m.insert("shaer:paidMinCents".into(), crate::ap::music::sql_json(post.value("paid_min_cents")));
    }
    if let Some(story) = parse_emoji_story(post) {
        m.insert("shaer:emojiStory".into(), story);
    }
    if let Some(pa) = to_iso(post.value("publish_at")) {
        m.insert("shaer:publishAt".into(), json!(pa));
    }
    if post.truthy("view_count") {
        m.insert("shaer:viewCount".into(), crate::ap::music::sql_json(post.value("view_count")));
    }
    if let Some(aud) = audio_of(conn, post, audio_map) {
        m.insert("shaer:audio".into(), aud);
    }
    Value::Object(m)
}

fn readable_markdown(post: &JsRow, obj: &Value) -> String {
    let title = post.or("title").or_else(|| post.or("slug")).unwrap_or_default();
    let slug = post.str("slug").unwrap_or_default();
    let date = obj.get("published").and_then(Value::as_str).unwrap_or("");
    let status = post.or("status").unwrap_or_else(|| "draft".into());
    let mut lines = vec![
        "---".to_owned(),
        format!("title: {}", serde_json::to_string(&title).unwrap_or_default()),
        format!("slug: {}", serde_json::to_string(&slug).unwrap_or_default()),
        format!("date: {date}"),
        format!("status: {status}"),
    ];
    if let Some(cw) = post.or("content_warning") {
        lines.push(format!("content_warning: {}", serde_json::to_string(&cw).unwrap_or_default()));
    }
    lines.push("---".into());
    format!("{}\n{}\n", lines.join("\n"), post.str("content").unwrap_or_default())
}

/// `buildArchive(slug, { lui: true, version })` uit `services/ArchiveExportService.js`.
pub fn build_archive(conn: &Connection, cfg: &Config, slug: &str, lazy: bool) -> Result<BTreeMap<String, ExportEntry>, String> {
    let origin = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let site = conn
        .query_row("SELECT * FROM sites WHERE slug = ?", [slug], JsRow::from_row)
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("onbekende site: {slug}"))?;

    let mut files: BTreeMap<String, ExportEntry> = BTreeMap::new();
    let mut counts: Map<String, Value> = json!({
        "posts": 0, "replies": 0, "media": 0, "mediaMissing": 0,
        "audio": 0, "audioMissing": 0, "tracks": 0, "playlists": 0,
    })
    .as_object()
    .unwrap()
    .clone();

    let site_id = site.str("id").unwrap_or_default();
    let audio_map = audio_library(conn, cfg, &site_id, origin, &mut files, &mut counts, lazy);

    let posts_sql = format!(
        "SELECT * FROM posts WHERE site_id = ? ORDER BY {} ASC, id ASC",
        iso_sql("COALESCE(published_at, created_at)")
    );
    let mut posts_st = conn.prepare(&posts_sql).map_err(|e| e.to_string())?;
    let posts: Vec<JsRow> = posts_st
        .query_map([&site_id], JsRow::from_row)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    let mut media_cnt = counts.get("media").and_then(Value::as_u64).unwrap_or(0);
    let mut media_missing = 0u64;
    let mut post_cnt = 0u64;
    let mut reply_cnt = 0u64;

    for post in &posts {
        let mut attachments = Vec::new();
        for r in media_refs_of(conn, post) {
            let mime = mime_of(&r.url);
            let disk = local_media_path(cfg, &r.url, origin);
            let read = disk.as_deref().and_then(|p| read_disk_entry(p, lazy));
            let orig = if r.url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("http:"))
                || r.url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"))
            {
                r.url.clone()
            } else {
                format!("{origin}{}", r.url)
            };
            let mut a = Map::new();
            a.insert("type".into(), json!(as2_type_of(mime)));
            a.insert("mediaType".into(), json!(mime));
            if let Some(n) = r.name {
                a.insert("name".into(), json!(n));
            }
            if let Some((hash, entry)) = read {
                let ext = ext_of(&r.url);
                let name = if ext.is_empty() { format!("media/{hash}") } else { format!("media/{hash}.{ext}") };
                if !files.contains_key(&name) {
                    files.insert(name.clone(), entry);
                    media_cnt += 1;
                }
                a.insert("url".into(), json!(name));
                a.insert("shaer:availability".into(), json!("included"));
                a.insert("shaer:originalUrl".into(), json!(orig));
                a.insert("shaer:sha256".into(), json!(hash));
            } else {
                media_missing += 1;
                a.insert("url".into(), json!(orig));
                a.insert("shaer:availability".into(), json!("missing"));
                a.insert("shaer:originalUrl".into(), json!(orig));
            }
            a.insert("shaer:role".into(), json!(r.rol));
            if let Some(pf) = r.poster_for {
                a.insert("shaer:posterFor".into(), json!(pf));
            }
            attachments.push(Value::Object(a));
        }

        let obj = post_object(conn, post, &site, origin, attachments, &audio_map);
        let pid = post.str("id").unwrap_or_default();
        let pslug = post.str("slug").unwrap_or_default();
        files.insert(format!("posts/{pid}.json"), ExportEntry::Bytes(stable_json(&obj).into_bytes()));
        files.insert(format!("readable/{pslug}.md"), ExportEntry::Bytes(readable_markdown(post, &obj).into_bytes()));
        post_cnt += 1;

        let rep_sql = format!(
            "SELECT * FROM ap_interactions WHERE post_id = ? AND kind = 'reply' ORDER BY {} ASC, id ASC",
            iso_sql("COALESCE(published, created_at)")
        );
        if let Ok(mut rep_st) = conn.prepare(&rep_sql) {
            let replies: Vec<JsRow> = rep_st.query_map([&pid], JsRow::from_row).map(|rs| rs.filter_map(Result::ok).collect()).unwrap_or_default();
            if !replies.is_empty() {
                let items: Vec<Value> = replies
                    .iter()
                    .map(|r| {
                        let mut m = Map::new();
                        if let Some(v) = r.or("object_uri") {
                            m.insert("id".into(), json!(v));
                        }
                        m.insert("type".into(), json!("Note"));
                        if let Some(v) = r.or("actor_uri") {
                            m.insert("attributedTo".into(), json!(v));
                        }
                        m.insert(
                            "inReplyTo".into(),
                            r.or("parent_uri").map(Value::from).unwrap_or_else(|| obj.get("id").cloned().unwrap_or(Value::Null)),
                        );
                        m.insert("content".into(), json!(r.str("content").unwrap_or_default()));
                        if let Some(p) = to_iso(r.value("published")).or_else(|| to_iso(r.value("created_at"))) {
                            m.insert("published".into(), json!(p));
                        }
                        if let Some(v) = r.or("actor_name") {
                            m.insert("shaer:actorName".into(), json!(v));
                        }
                        if let Some(v) = r.or("actor_handle") {
                            m.insert("shaer:actorHandle".into(), json!(v));
                        }
                        if let Some(v) = r.or("visibility") {
                            m.insert("shaer:visibility".into(), json!(v));
                        }
                        Value::Object(m)
                    })
                    .collect();
                reply_cnt += items.len() as u64;
                let coll = json!({
                    "@context": ["https://www.w3.org/ns/activitystreams", { "shaer": "https://klonkt.com/ns#" }],
                    "type": "OrderedCollection",
                    "shaer:archive": true,
                    "shaer:inReplyTo": obj.get("id"),
                    "totalItems": items.len(),
                    "orderedItems": items,
                });
                files.insert(format!("replies/{pid}.json"), ExportEntry::Bytes(stable_json(&coll).into_bytes()));
            }
        }
    }

    counts.insert("posts".into(), json!(post_cnt));
    counts.insert("replies".into(), json!(reply_cnt));
    counts.insert("media".into(), json!(media_cnt));
    counts.insert("mediaMissing".into(), json!(media_missing));

    if let Some(csv) = following_csv(conn, slug) {
        let count = csv.trim().lines().count().saturating_sub(1);
        files.insert("following.csv".into(), ExportEntry::Bytes(csv.into_bytes()));
        counts.insert("following".into(), json!(count));
    }

    let mut hashes = Map::new();
    for (k, v) in &files {
        hashes.insert(k.clone(), json!(v.sha256()));
    }
    let exported_at = js::iso(jiff::Timestamp::now()).unwrap_or_default();
    let manifest = json!({
        "formatVersion": FORMAT_VERSION,
        "generator": format!("klonkt/{}", cfg.version),
        "exportedAt": exported_at,
        "origin": origin,
        "actor": format!("{origin}/ap/users/{}", js::encode_uri_component(slug)),
        "site": { "slug": slug, "title": site.or("title").unwrap_or_else(|| slug.to_owned()) },
        "counts": Value::Object(counts),
        "files": Value::Object(hashes),
    });
    files.insert("manifest.json".into(), ExportEntry::Bytes(stable_json(&manifest).into_bytes()));
    Ok(files)
}

const PERSONAL_README: &str = "Your account data

account.json        your account and profile, and who your guardians or wards are
conversations/      your conversations, one text file each, from both sides
conversations.json  the same conversations, for software to read
replies.json        the replies you wrote under other people's posts
following.csv       who you follow (Mastodon can import this file)
followers.csv       who follows you
blocks.csv          who you blocked
reactions.csv       what you liked or boosted
media/              the pictures, sound and video that go with these, and your profile photo

A file is only there if there is something in it. All times are in UTC.

Your posts are in the other download: \"Posts and media\".

Pictures and video that someone sent you from another server are on that server,
so you will find a link to them here and not the file. Your password is not
included: this server only keeps it in unreadable form.
";

fn decode_html_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn als_tekst(html: &str) -> String {
    static BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(?:p|div|li|h[1-6]|blockquote|pre)>").unwrap());
    BLOCK_RE
        .split(html)
        .map(|part| decode_html_entities(&to_plain_text(part)))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `buildPersonalData(slug, { lui: true })` uit `services/ArchiveExportService.js`.
pub fn build_personal_data(conn: &Connection, cfg: &Config, slug: &str, lazy: bool) -> Result<BTreeMap<String, ExportEntry>, String> {
    let origin = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let site = conn
        .query_row("SELECT * FROM sites WHERE slug = ?", [slug], JsRow::from_row)
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("onbekende site: {slug}"))?;
    let user = conn
        .query_row("SELECT * FROM users WHERE id = ?", [site.str("owner_id").unwrap_or_default()], JsRow::from_row)
        .optional()
        .map_err(|e| e.to_string())?;

    let me = format!("{origin}/ap/users/{}", js::encode_uri_component(slug));
    let host = Url::parse(origin).ok().map(|u| crate::http::request::url_host(&u)).unwrap_or_default();
    let my_handle = format!("@{slug}@{host}");

    let mut files: BTreeMap<String, ExportEntry> = BTreeMap::new();
    let mut media_cnt = 0u64;
    let mut media_missing = 0u64;

    let parse_json = |raw: Option<String>| -> Option<Value> { serde_json::from_str(&raw?).ok().filter(|v: &Value| !v.is_null()) };

    let rels: Vec<Value> = conn
        .prepare("SELECT role, other_uri, other_handle, status FROM ap_guardianships WHERE slug = ? ORDER BY role, other_uri")
        .and_then(|mut s| {
            let rs = s.query_map([slug], |r| {
                let mut m = Map::new();
                m.insert("youAre".into(), json!(r.get::<_, String>(0)?));
                m.insert("other".into(), json!(r.get::<_, String>(1)?));
                if let Some(h) = r.get::<_, Option<String>>(2)?.filter(|x| !x.is_empty()) {
                    m.insert("handle".into(), json!(h));
                }
                m.insert("status".into(), json!(r.get::<_, String>(3)?));
                Ok(Value::Object(m))
            })?;
            Ok(rs.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();

    let mut acc = Map::new();
    acc.insert("actor".into(), json!(me));
    acc.insert("handle".into(), json!(my_handle));
    if let Some(u) = &user {
        acc.insert("username".into(), crate::ap::music::sql_json(u.value("username")));
        if let Some(v) = u.or("email") {
            acc.insert("email".into(), json!(v));
        }
        if let Some(v) = u.or("bio") {
            acc.insert("bio".into(), json!(v));
        }
        if let Some(v) = u.or("lang") {
            acc.insert("language".into(), json!(v));
        }
        acc.insert("role".into(), crate::ap::music::sql_json(u.value("role")));
        if let Some(v) = to_iso(u.value("created_at")) {
            acc.insert("joined".into(), json!(v));
        }
    }
    let mut prof = Map::new();
    if let Some(v) = site.or("title") {
        prof.insert("name".into(), json!(v));
    }
    if let Some(v) = site.or("tagline") {
        prof.insert("bio".into(), json!(v));
    }
    if let Some(v) = site.or("description") {
        prof.insert("description".into(), json!(v));
    }
    if let Some(v) = parse_json(site.str("profile_links")) {
        prof.insert("links".into(), v);
    }
    let photo = site
        .or("profile_photo")
        .and_then(|u| add_cover(cfg, &u, origin, &mut files, &mut media_cnt, lazy).or(Some(u)));
    if let Some(v) = photo {
        prof.insert("photo".into(), json!(v));
    }
    if let Some(v) = parse_json(site.str("ap_aliases")) {
        prof.insert("formerAccounts".into(), v);
    }
    if let Some(v) = site.or("moved_to") {
        prof.insert("movedTo".into(), json!(v));
    }
    if let Some(v) = parse_json(site.str("identity_proofs")) {
        prof.insert("identityProofs".into(), v);
    }
    prof.insert("approveFollowers".into(), json!(site.truthy("approve_followers")));
    acc.insert("profile".into(), Value::Object(prof));
    acc.insert("guardianship".into(), Value::Array(rels));
    files.insert("account.json".into(), ExportEntry::Bytes(stable_json(&Value::Object(acc)).into_bytes()));

    let site_id = site.str("id").unwrap_or_default();
    let mut in_conv = HashSet::new();
    let mut conversations = Vec::new();
    for (key, refs) in whole_conversations(conn, cfg.pap, slug) {
        let mut names: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
        let mut msgs = Vec::new();
        for c in refs {
            if c.direction == "out" {
                let Ok(Some(r)) = conn
                    .query_row("SELECT * FROM ap_outbox WHERE id = ? AND site_slug = ?", params![c.ref_id, slug], JsRow::from_row)
                    .optional()
                else {
                    continue;
                };
                in_conv.insert(c.ref_id);
                if let (Some(ta), Some(th)) = (r.or("to_actor"), r.or("to_handle")) {
                    names.entry(ta).or_insert((None, Some(th)));
                }
                let att = build_personal_attachments(conn, cfg, origin, &mut files, &mut media_cnt, &mut media_missing, lazy, r.str("attachments"), true);
                msgs.push(personal_out_msg(&r, &me, att));
            } else {
                let r = conn
                    .query_row("SELECT * FROM ap_mentions WHERE slug = ? AND object_uri = ?", params![slug, c.ref_id], JsRow::from_row)
                    .optional()
                    .ok()
                    .flatten()
                    .or_else(|| {
                        conn.query_row(
                            "SELECT i.*, i.parent_uri AS in_reply_to FROM ap_interactions i JOIN posts p ON p.id = i.post_id
                             WHERE p.site_id = ? AND i.object_uri = ? AND i.kind = 'reply'",
                            params![site_id, c.ref_id],
                            JsRow::from_row,
                        )
                        .optional()
                        .ok()
                        .flatten()
                    });
                let Some(r) = r else { continue };
                if let Some(au) = r.or("actor_uri") {
                    names.insert(au, (r.or("actor_name"), r.or("actor_handle")));
                }
                let att = build_personal_attachments(conn, cfg, origin, &mut files, &mut media_cnt, &mut media_missing, lazy, r.str("media_json"), false);
                msgs.push(personal_in_msg(&r, &me, att));
            }
        }
        if msgs.is_empty() {
            continue;
        }
        let parts = participants_of_key(&key);
        let with_uris = if parts.is_empty() { vec![key] } else { parts };
        let with: Vec<Value> = with_uris
            .into_iter()
            .map(|uri| {
                let mut m = Map::new();
                m.insert("id".into(), json!(uri));
                if let Some((nm, h)) = names.get(&uri) {
                    if let Some(n) = nm {
                        m.insert("name".into(), json!(n));
                    }
                    if let Some(hv) = h {
                        m.insert("handle".into(), json!(hv));
                    }
                }
                Value::Object(m)
            })
            .collect();
        conversations.push(json!({ "with": with, "messages": msgs }));
    }

    if !conversations.is_empty() {
        files.insert(
            "conversations.json".into(),
            ExportEntry::Bytes(stable_json(&json!({ "you": me, "conversations": conversations })).into_bytes()),
        );
    }
    let name_of = |name: Option<&str>, id_or_handle: &str| -> String {
        match name.filter(|s| !s.is_empty()) {
            Some(n) => format!("{n} {id_or_handle}"),
            None => id_or_handle.to_owned(),
        }
    };
    static NON_FILE_CH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w.@+-]+").unwrap());
    static PFX_STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^@|^https?://").unwrap());
    for (n, g) in conversations.iter().enumerate() {
        let with = g.get("with").and_then(Value::as_array).cloned().unwrap_or_default();
        let with_labels: Vec<String> = with
            .iter()
            .map(|p| {
                let nm = p.get("name").and_then(Value::as_str);
                let ih = p.get("handle").or_else(|| p.get("id")).and_then(Value::as_str).unwrap_or("");
                name_of(nm, ih)
            })
            .collect();
        let mut lines = vec![format!("Conversation with {}", with_labels.join(", ")), String::new()];
        for b in g.get("messages").and_then(Value::as_array).into_iter().flatten() {
            let attr = b.get("attributedTo").and_then(Value::as_str).unwrap_or("");
            let who = if attr == me {
                format!("You ({my_handle})")
            } else {
                let nm = b.get("shaer:actorName").and_then(Value::as_str);
                let ih = b.get("shaer:actorHandle").and_then(Value::as_str).unwrap_or(attr);
                name_of(nm, ih)
            };
            let stamp = b.get("published").and_then(Value::as_str).unwrap_or("").get(..16).unwrap_or("").replace('T', " ");
            lines.push(format!("{stamp}  {who}"));
            lines.push(als_tekst(b.get("content").and_then(Value::as_str).unwrap_or("")));
            for a in b.get("attachment").and_then(Value::as_array).into_iter().flatten() {
                let ty = a.get("type").and_then(Value::as_str).unwrap_or("");
                let u = a.get("url").and_then(Value::as_str).unwrap_or("");
                let aname = a.get("name").and_then(Value::as_str).map(|x| format!(" ({x})")).unwrap_or_default();
                lines.push(format!("[{ty}: {u}{aname}]"));
            }
            lines.push(String::new());
        }
        let mut compact = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if !line.is_empty() || (i > 0 && !lines[i - 1].is_empty()) {
                compact.push(line.as_str());
            }
        }
        let joined_name = with
            .iter()
            .map(|p| PFX_STRIP.replace(p.get("handle").or_else(|| p.get("id")).and_then(Value::as_str).unwrap_or(""), "").into_owned())
            .collect::<Vec<_>>()
            .join("+");
        let safe_name: String = NON_FILE_CH.replace_all(&joined_name, "_").chars().take(80).collect();
        files.insert(format!("conversations/{:03}-{safe_name}.txt", n + 1), ExportEntry::Bytes(compact.join("\n").into_bytes()));
    }

    let outbox_sql = format!("SELECT * FROM ap_outbox WHERE site_slug = ? ORDER BY {}, id", iso_sql("created_at"));
    let outbox_rows: Vec<JsRow> = conn
        .prepare(&outbox_sql)
        .and_then(|mut s| {
            let rs = s.query_map([slug], JsRow::from_row)?;
            Ok(rs.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();
    let replies: Vec<Value> = outbox_rows
        .into_iter()
        .filter(|r| r.str("id").is_none_or(|id| !in_conv.contains(&id)))
        .map(|r| {
            let att = build_personal_attachments(conn, cfg, origin, &mut files, &mut media_cnt, &mut media_missing, lazy, r.str("attachments"), true);
            personal_out_msg(&r, &me, att)
        })
        .collect();
    if !replies.is_empty() {
        let doc = json!({
            "@context": ["https://www.w3.org/ns/activitystreams", { "shaer": "https://klonkt.com/ns#" }],
            "type": "OrderedCollection",
            "totalItems": replies.len(),
            "orderedItems": replies,
        });
        files.insert("replies.json".into(), ExportEntry::Bytes(stable_json(&doc).into_bytes()));
    }

    if let Some(csv) = following_csv(conn, slug) {
        files.insert("following.csv".into(), ExportEntry::Bytes(csv.into_bytes()));
    }

    let write_csv = |files: &mut BTreeMap<String, ExportEntry>, name: &str, hdr: &str, rows: Vec<Vec<String>>| {
        if rows.is_empty() {
            return;
        }
        let mut lines = vec![hdr.to_owned()];
        for r in rows {
            lines.push(r.into_iter().map(|c| csv_field(&c)).collect::<Vec<_>>().join(","));
        }
        files.insert(format!("{name}.csv"), ExportEntry::Bytes(format!("{}\n", lines.join("\n")).into_bytes()));
    };

    if let Ok(mut s) = conn.prepare("SELECT handle, actor_uri, created_at FROM ap_followers WHERE slug = ? ORDER BY actor_uri") {
        let rows: Vec<Vec<String>> = s
            .query_map([slug], |r| {
                let h = r.get::<_, Option<String>>(0)?.unwrap_or_default();
                let u: String = r.get(1)?;
                let c: rusqlite::types::Value = r.get(2)?;
                Ok(vec![h.strip_prefix('@').unwrap_or(&h).to_owned(), u, to_iso(&c).unwrap_or_default()])
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default();
        write_csv(&mut files, "followers", "Account address,Actor,Since", rows);
    }
    if let Ok(mut s) = conn.prepare("SELECT target, kind, created_at FROM ap_blocks WHERE slug = ? ORDER BY target") {
        let rows: Vec<Vec<String>> = s
            .query_map([slug], |r| {
                let c: rusqlite::types::Value = r.get(2)?;
                Ok(vec![r.get::<_, String>(0)?, r.get::<_, String>(1)?, to_iso(&c).unwrap_or_default()])
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default();
        write_csv(&mut files, "blocks", "Blocked,Kind,Since", rows);
    }
    if let Ok(mut s) = conn.prepare("SELECT target_uri, kind, created_at FROM ap_my_reactions WHERE site_slug = ? ORDER BY target_uri, kind") {
        let rows: Vec<Vec<String>> = s
            .query_map([slug], |r| {
                let c: rusqlite::types::Value = r.get(2)?;
                Ok(vec![r.get::<_, String>(0)?, r.get::<_, String>(1)?, to_iso(&c).unwrap_or_default()])
            })
            .map(|rs| rs.filter_map(Result::ok).collect())
            .unwrap_or_default();
        write_csv(&mut files, "reactions", "Post,Reaction,When", rows);
    }

    let _ = media_missing;
    files.insert("README.txt".into(), ExportEntry::Bytes(PERSONAL_README.as_bytes().to_vec()));
    Ok(files)
}

#[allow(clippy::too_many_arguments)]
fn build_personal_attachments(
    conn: &Connection,
    cfg: &Config,
    origin: &str,
    files: &mut BTreeMap<String, ExportEntry>,
    media_cnt: &mut u64,
    media_missing: &mut u64,
    lazy: bool,
    raw: Option<String>,
    allow_remote: bool,
) -> Vec<Value> {
    let Some(Value::Array(arr)) = raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for a in arr {
        let Some(url) = a.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let may = if allow_remote {
            true
        } else {
            let pfx = format!("{origin}/media/");
            let rel = url.strip_prefix(&pfx).or_else(|| url.strip_prefix("/media/"));
            rel.is_some_and(|p| !pap_media_suspended(conn, cfg.pap, p))
        };
        let stored = if may { add_cover(cfg, url, origin, files, media_cnt, lazy) } else { None };
        if stored.is_none() {
            *media_missing += 1;
        }
        let mime = a
            .get("mediaType")
            .or_else(|| a.get("type"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| mime_of(url));
        let mut m = Map::new();
        m.insert("type".into(), json!(as2_type_of(mime)));
        m.insert("mediaType".into(), json!(mime));
        if let Some(n) = a.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            m.insert("name".into(), json!(n));
        }
        let abs = if url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("http:"))
            || url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"))
        {
            url.to_owned()
        } else {
            format!("{origin}{url}")
        };
        let avail = stored.is_some();
        m.insert("url".into(), json!(stored.unwrap_or(abs)));
        m.insert("shaer:availability".into(), json!(if avail { "included" } else { "missing" }));
        out.push(Value::Object(m));
    }
    out
}

fn personal_out_msg(r: &JsRow, me: &str, att: Vec<Value>) -> Value {
    let origin = me.split("/ap/users/").next().unwrap_or("");
    let parse_arr = |raw: Option<String>| raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()).filter(|v| !v.is_null());
    let mut m = Map::new();
    m.insert("id".into(), json!(format!("{origin}/ap/notes/{}", js::encode_uri_component(&r.str("id").unwrap_or_default()))));
    m.insert("type".into(), json!("Note"));
    m.insert("attributedTo".into(), json!(me));
    m.insert("content".into(), json!(r.str("content").unwrap_or_default()));
    if let Some(p) = to_iso(r.value("created_at")) {
        m.insert("published".into(), json!(p));
    }
    if let Some(v) = r.or("in_reply_to") {
        m.insert("inReplyTo".into(), json!(v));
    }
    if let Some(to) = parse_arr(r.str("to_actors")).or_else(|| r.or("to_actor").map(|t| json!([t]))) {
        m.insert("to".into(), to);
    }
    m.insert("shaer:visibility".into(), json!(r.or("visibility").unwrap_or_else(|| "public".into())));
    if r.truthy("help_request") {
        m.insert("shaer:helpRequest".into(), json!(true));
    }
    if let Some(story) = parse_emoji_story(r) {
        m.insert("shaer:emojiStory".into(), story);
    }
    if !att.is_empty() {
        m.insert("attachment".into(), Value::Array(att));
    }
    Value::Object(m)
}

fn personal_in_msg(r: &JsRow, me: &str, att: Vec<Value>) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), crate::ap::music::sql_json(r.value("object_uri")));
    m.insert("type".into(), json!("Note"));
    m.insert("attributedTo".into(), crate::ap::music::sql_json(r.value("actor_uri")));
    m.insert("content".into(), json!(r.str("content").unwrap_or_default()));
    if let Some(p) = to_iso(r.value("published")).or_else(|| to_iso(r.value("created_at"))) {
        m.insert("published".into(), json!(p));
    }
    if let Some(v) = r.or("in_reply_to") {
        m.insert("inReplyTo".into(), json!(v));
    }
    if let Some(v) = r.or("note_url") {
        m.insert("url".into(), json!(v));
    }
    m.insert("to".into(), json!([me]));
    if let Some(v) = r.or("visibility") {
        m.insert("shaer:visibility".into(), json!(v));
    }
    if r.truthy("help_request") {
        m.insert("shaer:helpRequest".into(), json!(true));
    }
    if let Some(v) = r.or("actor_name") {
        m.insert("shaer:actorName".into(), json!(v));
    }
    if let Some(v) = r.or("actor_handle") {
        m.insert("shaer:actorHandle".into(), json!(v));
    }
    if !att.is_empty() {
        m.insert("attachment".into(), Value::Array(att));
    }
    Value::Object(m)
}

// ── Deterministische store-only ZIP (met optioneel zip64 & streaming) ───────────

const ZIP_32: u64 = 0xFFFF_FFFF;

fn local_header(name: &[u8], crc: u32, length: u32) -> [u8; 30] {
    let mut b = [0u8; 30];
    b[0..4].copy_from_slice(&0x0403_4b50u32.to_le_bytes());
    b[4..6].copy_from_slice(&20u16.to_le_bytes());
    b[6..8].copy_from_slice(&0x0800u16.to_le_bytes());
    b[8..10].copy_from_slice(&0u16.to_le_bytes());
    b[10..12].copy_from_slice(&0u16.to_le_bytes());
    b[12..14].copy_from_slice(&33u16.to_le_bytes());
    b[14..18].copy_from_slice(&crc.to_le_bytes());
    b[18..22].copy_from_slice(&length.to_le_bytes());
    b[22..26].copy_from_slice(&length.to_le_bytes());
    b[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
    b[28..30].copy_from_slice(&0u16.to_le_bytes());
    b
}

fn central_header(name: &[u8], crc: u32, length: u32, offset: u64) -> Vec<u8> {
    let big = offset >= ZIP_32;
    let mut out = Vec::with_capacity(46 + name.len() + if big { 12 } else { 0 });
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    let ver: u16 = if big { 45 } else { 20 };
    out.extend_from_slice(&ver.to_le_bytes());
    out.extend_from_slice(&ver.to_le_bytes());
    out.extend_from_slice(&0x0800u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&33u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&(if big { 12u16 } else { 0u16 }).to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((if big { ZIP_32 } else { offset }) as u32).to_le_bytes());
    out.extend_from_slice(name);
    if big {
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
    }
    out
}

fn zip_tail(count: usize, cd_len: u64, cd_offset: u64) -> Vec<u8> {
    let cnt = count as u64;
    let mut eocd = [0u8; 22];
    eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
    let c16 = cnt.min(0xFFFF) as u16;
    eocd[8..10].copy_from_slice(&c16.to_le_bytes());
    eocd[10..12].copy_from_slice(&c16.to_le_bytes());
    eocd[12..16].copy_from_slice(&(cd_len.min(ZIP_32) as u32).to_le_bytes());
    eocd[16..20].copy_from_slice(&(cd_offset.min(ZIP_32) as u32).to_le_bytes());
    if cnt < 0xFFFF && cd_len < ZIP_32 && cd_offset < ZIP_32 {
        return eocd.to_vec();
    }
    let mut out = Vec::with_capacity(56 + 20 + 22);
    out.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
    out.extend_from_slice(&44u64.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&45u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&cnt.to_le_bytes());
    out.extend_from_slice(&cnt.to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(cd_offset + cd_len).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&eocd);
    out
}

pub enum ZipPiece {
    Bytes(Vec<u8>),
    File { path: PathBuf, length: u64 },
}

/// Bouwt de stukken van de store-only zip en de totale byte-lengte (`zipLengte`).
pub fn zip_plan(files: &BTreeMap<String, ExportEntry>) -> (Vec<ZipPiece>, u64) {
    let mut pieces = Vec::with_capacity(files.len() * 3 + 2);
    let mut central = Vec::new();
    let mut offset = 0u64;
    for (pad, entry) in files {
        let name = pad.as_bytes();
        let len = entry.len() as u32;
        let crc = entry.crc();
        let lh = local_header(name, crc, len);
        pieces.push(ZipPiece::Bytes(lh.to_vec()));
        pieces.push(ZipPiece::Bytes(name.to_vec()));
        match entry {
            ExportEntry::Bytes(b) => pieces.push(ZipPiece::Bytes(b.clone())),
            ExportEntry::Disk { path, length, .. } => pieces.push(ZipPiece::File { path: path.clone(), length: *length }),
        }
        central.extend_from_slice(&central_header(name, crc, len, offset));
        offset += 30 + name.len() as u64 + entry.len();
    }
    let cd_len = central.len() as u64;
    let tail = zip_tail(files.len(), cd_len, offset);
    let total = offset + cd_len + tail.len() as u64;
    pieces.push(ZipPiece::Bytes(central));
    pieces.push(ZipPiece::Bytes(tail));
    (pieces, total)
}

/// Bouwt de complete store-only zip in geheugen (voor `/admin/migrate/export`).
pub fn zip_bytes(files: &BTreeMap<String, ExportEntry>) -> std::io::Result<Vec<u8>> {
    let (pieces, total) = zip_plan(files);
    let mut out = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
    for p in pieces {
        match p {
            ZipPiece::Bytes(b) => out.extend_from_slice(&b),
            ZipPiece::File { path, .. } => {
                out.extend_from_slice(&std::fs::read(&path)?);
            }
        }
    }
    Ok(out)
}
