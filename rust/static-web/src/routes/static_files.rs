//! De statische bestanden: `/assets` (de eigen css, js en fonts), `/media`
//! (de uploads) en `/themes/:id/:version/:file` (de lay-outpakketten), zoals
//! `express.static` en `res.sendFile` ze stuurden (serve-static 1.16, send
//! 0.19): een zwakke ETag uit grootte en mtime, Last-Modified, een 304 als de
//! browser hem al heeft, één bereik (206) voor audio en video, en een map
//! zonder slash wordt een 301 naar de map met slash.
//!
//! Waar send een fout gaf (niet gevonden, een pad buiten de map, een
//! verborgen bestand, een bereik dat niet kan), viel serve-static door naar
//! de rest van de app: hier is dat `None`, en het verzoek gaat verder.
//!
//! Bestanden en bytebereiken worden in begrensde delen gestreamd.
//! `/media/thumb/:w/*` en `/img/a/:w` verkleinen met ffmpeg naar WebP en
//! vallen op het origineel terug als dat niet lukt.

use std::path::Path;
use std::time::SystemTime;

use axum::body::{Body, Bytes};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG,
    LAST_MODIFIED, LOCATION, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

use crate::app::AppState;
use crate::http::mime_types::TYPES;
use crate::http::reply::Reply;
use crate::js;

/// Hoe één map geserveerd wordt.
struct Mount<'a> {
    root: &'a Path,
    /// `maxAge` in seconden, en `immutable`.
    max_age: u64,
    immutable: bool,
    /// Headers die de route zelf al zette (`setHeaders`, of voor `sendFile`).
    preset: Vec<(HeaderName, String)>,
}

/// `app.use(prefix, ...)`: het pad onder de mount, of `None` als het pad er
/// niet onder valt. Express kijkt niet naar hoofdletters; `/assets` zelf is
/// `/` (en serve-static ziet dan dat er geen slash stond).
fn mounted<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let head = path.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = &path[prefix.len()..];
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// De statische routes van server.js, in hun volgorde; `None` als geen ervan
/// het verzoek afhandelt.
pub async fn handle(state: &AppState, method: &Method, headers: &HeaderMap, path: &str, query: Option<&str>) -> Option<Response> {
    let cfg = &state.cfg;
    let (dev, pap) = (cfg.is_dev, cfg.pap);
    // De AV1-wachtrij en afgeleiden zijn intern. Ook de thumbnailroutes
    // mogen er niet rechtstreeks bij; een afgeleide hoort bij het origineel.
    if mounted(path, "/media")
        .and_then(js::decode_uri_component)
        .is_some_and(|p| p.split('/').any(|part| part == ".klonkt-av1"))
    {
        return Some(av1_unavailable());
    }
    if let Some(rest) = mounted(path, "/assets") {
        let mount = Mount { root: &cfg.assets_dir, max_age: if dev { 0 } else { 31_536_000 }, immutable: false, preset: vec![] };
        if let Some(r) = serve_static(&mount, method, headers, path, rest, query, false).await {
            return Some(r);
        }
    }
    if (*method == Method::GET || *method == Method::HEAD)
        && let Some(r) = theme_file(state, method, headers, path).await
    {
        return Some(r);
    }
    if (*method == Method::GET || *method == Method::HEAD)
        && let Some(r) = thumbnail(state, method, headers, path, query).await
    {
        return Some(r);
    }
    if let Some(rest) = mounted(path, "/media") {
        if pap && pap_media_suspended(state, rest).await {
            let mut res = Response::new(Body::from("Not Found"));
            *res.status_mut() = StatusCode::NOT_FOUND;
            res.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
            res.headers_mut().insert(ETAG, HeaderValue::from_str(&crate::http::reply::weak_etag(b"Not Found")).unwrap());
            return Some(res);
        }
        let mut preset = vec![(HeaderName::from_static("cross-origin-resource-policy"), "cross-origin".to_owned())];
        if pap {
            preset.push((CACHE_CONTROL, "public, no-cache".to_owned()));
        }
        let mount = Mount { root: &cfg.media_path, max_age: if pap || dev { 0 } else { 31_536_000 }, immutable: !pap && !dev, preset };
        let av1 = query.is_some_and(|q| url::form_urlencoded::parse(q.as_bytes()).any(|(k, v)| k == "av1" && v == "1"));
        if let Some(r) = serve_static(&mount, method, headers, path, rest, query, av1).await {
            return Some(r);
        }
    }
    None
}

fn av1_unavailable() -> Response {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::NOT_FOUND;
    res.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

const THUMB_SIZES: [f64; 7] = [96.0, 128.0, 256.0, 320.0, 480.0, 640.0, 1280.0];

/// `/media/thumb/:w/*` en `/img/a/:w` (`ThumbnailService.js`): schaalt met ffmpeg
/// lanczos naar gecachete WebP, en stuurt bij animatie, SVG of missend/mislukt
/// beeld een 302 naar het origineel. Een breedte die niet mag of een handtekening
/// die niet klopt: de 400, zoals in Node.
async fn thumbnail(state: &AppState, method: &Method, headers: &HeaderMap, path: &str, query: Option<&str>) -> Option<Response> {
    let bad = || {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::BAD_REQUEST;
        Some(res)
    };
    if let Some(rest) = mounted(path, "/media/thumb").and_then(|r| r.strip_prefix('/')) {
        let (w, rel) = rest.split_once('/')?;
        if w.is_empty() {
            return None;
        }
        let rel = js::decode_uri_component(rel)?;
        let width = js::parse_int(&js::decode_uri_component(w)?);
        if !THUMB_SIZES.contains(&width) {
            return bad();
        }
        if state.cfg.pap && pap_media_suspended(state, &format!("/{rel}")).await {
            let mut res = Response::new(Body::from("Not Found"));
            *res.status_mut() = StatusCode::NOT_FOUND;
            res.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return Some(res);
        }
        if let Some(file) = crate::thumbnails::get_thumbnail(&state.cfg.media_path, &rel, width as u32).await
            && let Ok(meta) = std::fs::metadata(&file)
        {
            let cc = if state.cfg.pap || state.cfg.is_dev {
                "no-cache"
            } else {
                "public, max-age=31536000, immutable"
            };
            let preset = vec![
                (HeaderName::from_static("cross-origin-resource-policy"), "cross-origin".to_owned()),
                (CACHE_CONTROL, cc.to_owned()),
            ];
            if let Some(res) = send_file(&Mount { root: &state.cfg.media_path, max_age: 0, immutable: false, preset }, method, headers, &file, &meta).await {
                return Some(res);
            }
        }
        let to = format!("/media/{}", rel.split('/').map(js::encode_uri_component).collect::<Vec<_>>().join("/"));
        return Some(crate::http::reply::Reply::redirect(StatusCode::FOUND, &to, headers).finish(method, headers));
    }
    let w = mounted(path, "/img/a").and_then(|r| r.strip_prefix('/'))?;
    let w = w.strip_suffix('/').unwrap_or(w);
    if w.is_empty() || w.contains('/') {
        return None;
    }
    let w = js::decode_uri_component(w)?;
    let q: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(query.unwrap_or("").as_bytes()).into_owned().fold(Default::default(), |mut m, (k, v)| {
            m.entry(k).or_insert(v);
            m
        });
    let width = js::parse_int(&w);
    let (u, sig) = (q.get("u").cloned().unwrap_or_default(), q.get("s").cloned().unwrap_or_default());
    let secret = state.cfg.session_secret.clone().unwrap_or_else(|| "klonkt-img-proxy".into());
    let want = crate::render::img_proxy_url(&secret, &u, &js::number_to_string(width));
    let ok = THUMB_SIZES.contains(&width) && !u.is_empty() && !sig.is_empty() && want.ends_with(&format!("&s={sig}"));
    if !ok {
        return bad();
    }
    if let Some(file) = crate::thumbnails::get_remote_thumbnail(&state.cfg, &u, width as u32).await
        && let Ok(meta) = std::fs::metadata(&file)
    {
        let cc = if state.cfg.is_dev { "no-cache" } else { "public, max-age=604800" };
        let preset = vec![
            (HeaderName::from_static("cross-origin-resource-policy"), "cross-origin".to_owned()),
            (CACHE_CONTROL, cc.to_owned()),
        ];
        if let Some(res) = send_file(&Mount { root: &state.cfg.media_path, max_age: 0, immutable: false, preset }, method, headers, &file, &meta).await {
            return Some(res);
        }
    }
    Some(crate::http::reply::Reply::redirect(StatusCode::FOUND, &u, headers).finish(method, headers))
}

/// Los bestand sturen met `ETag`, `Last-Modified`, `304` en optionele headers
/// (bijv. voor `/guardian/app.js` en `/guardian/app.css`).
pub async fn send_single_file(
    method: &Method,
    headers: &HeaderMap,
    path: &Path,
    preset: Vec<(HeaderName, String)>,
) -> Option<Response> {
    let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    let root = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mount = Mount { root: &root, max_age: 0, immutable: false, preset };
    send_file(&mount, method, headers, path, &meta).await
}

/// `app.get('/media/video/:file', videoFile)` (shaer-3y5a.1), niet in PAP:
/// de eigen video's staan buiten de openbare mediamap en vragen eerst of het
/// mag. Hangt voor `/media`, net als in server.js; `None` als het pad er niet
/// onder valt. Express kijkt niet naar hoofdletters, en een slash erachter
/// telt niet.
pub async fn video_file(
    state: &AppState,
    method: &Method,
    headers: &HeaderMap,
    path: &str,
    query: Option<&str>,
    user: Option<serde_json::Value>,
) -> Option<Response> {
    use crate::video_store::{VideoAccess, video_access};
    if state.cfg.pap || !(*method == Method::GET || *method == Method::HEAD) {
        return None;
    }
    let rest = mounted(path, "/media/video")?.strip_prefix('/')?;
    let raw = rest.strip_suffix('/').unwrap_or(rest);
    if raw.is_empty() || raw.contains('/') {
        return None;
    }
    let Some(file) = js::decode_uri_component(raw) else {
        return Some(super::bad_param(&state.cfg, raw).finish(method, headers));
    };
    // `req.query.e` en `.s`: alleen als ze één keer gegeven zijn.
    let one = |key: &str| {
        let mut all = query.into_iter().flat_map(|q| url::form_urlencoded::parse(q.as_bytes())).filter(|(k, _)| k == key);
        match (all.next(), all.next()) {
            (Some((_, v)), None) => Some(v.into_owned()),
            _ => None,
        }
    };
    let (e, s) = (one("e"), one("s"));
    let cfg = state.cfg.clone();
    let now = jiff::Timestamp::now().as_millisecond();
    let access = state
        .db
        .run(move |conn| video_access(conn, &cfg, &file, e.as_deref(), s.as_deref(), user.as_ref(), now))
        .await;
    let status = |code: StatusCode, preset: &[(HeaderName, &str)]| {
        let mut r = Reply::new();
        for (k, v) in preset {
            r = r.set(k.clone(), v);
        }
        Some(r.send_status(code).finish(method, headers))
    };
    let no_store = [(CACHE_CONTROL, "no-store")];
    match access {
        Ok(VideoAccess::NotFound) => status(StatusCode::NOT_FOUND, &no_store),
        Ok(VideoAccess::Forbidden) => status(StatusCode::FORBIDDEN, &no_store),
        Ok(VideoAccess::File(file, open)) => {
            let mut preset = vec![(CACHE_CONTROL, if open { "public, max-age=31536000, immutable" } else { "private, max-age=3600" }.to_owned())];
            if open {
                preset.push((HeaderName::from_static("cross-origin-resource-policy"), "cross-origin".to_owned()));
            }
            let kept: Vec<(HeaderName, &str)> = preset.iter().map(|(k, v)| (k.clone(), v.as_str())).collect();
            match send_single_file(method, headers, &file, preset.clone()).await {
                Some(r) => Some(r),
                // De fout van sendFile: de callback stuurt een 404.
                None => status(StatusCode::NOT_FOUND, &kept),
            }
        }
        Err(e) => Some(super::respond(state, Err(e), method, headers)),
    }
}

/// `/themes/:id/:version/:file`: alleen wat het pakket zelf noemt.
async fn theme_file(state: &AppState, method: &Method, headers: &HeaderMap, path: &str) -> Option<Response> {
    let rest = mounted(path, "/themes")?;
    let rest = rest.strip_prefix('/')?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    let [id, version, file] = parts[..] else { return None };
    if id.is_empty() || version.is_empty() || file.is_empty() {
        return None;
    }
    let decode = |s: &str| js::decode_uri_component(s);
    let (Some(id), Some(version), Some(file)) = (decode(id), decode(version), decode(file)) else {
        let raw = [id, version, file].into_iter().find(|s| decode(s).is_none()).unwrap_or("");
        return Some(super::bad_param(&state.cfg, raw).finish(method, headers));
    };
    let target = state
        .themes
        .get(&id)
        .filter(|m| m.version == version && (file == m.stylesheet || file == "theme.json"))
        .map(|m| state.cfg.themes_dir.join(&m.id).join(&file));
    let Some(target) = target else {
        let mut res = Response::new(Body::empty());
        *res.status_mut() = StatusCode::NOT_FOUND;
        return Some(res);
    };
    let cache = if state.cfg.is_dev { "no-cache" } else { "public, max-age=31536000, immutable" };
    let preset = vec![(CACHE_CONTROL, cache.to_owned()), (X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned())];
    let root = target.parent().map(Path::to_path_buf).unwrap_or_default();
    let mount = Mount { root: &root, max_age: 0, immutable: false, preset };
    let meta = std::fs::metadata(&target).ok().filter(std::fs::Metadata::is_file)?;
    send_file(&mount, method, headers, &target, &meta).await
}

/// `papMediaSuspended(req.path)`: een upload van een geschorst of vertrekkend account.
async fn pap_media_suspended(state: &AppState, rest: &str) -> bool {
    let pap = state.cfg.pap;
    if !pap {
        return false;
    }
    let r = rest.to_owned();
    state.db.run(move |conn| Ok(crate::pap::pap_media_suspended(conn, pap, &r))).await.unwrap_or(false)
}

/// `path.posix.normalize`.
fn posix_normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let absolute = p.starts_with('/');
    let trailing = p.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let mut s = out.join("/");
    if s.is_empty() && !absolute {
        s = ".".into();
    }
    if trailing && !s.is_empty() && s != "." {
        s.push('/');
    } else if trailing && s == "." {
        s = "./".into();
    }
    if absolute { format!("/{s}") } else { s }
}

/// `express.static`: `rest` is `req.url` onder de mount (nog gecodeerd).
async fn serve_static(m: &Mount<'_>, method: &Method, headers: &HeaderMap, original: &str, rest: &str, query: Option<&str>, av1: bool) -> Option<Response> {
    if *method != Method::GET && *method != Method::HEAD {
        return None;
    }
    // serve-static: `/assets` zonder slash is het lege pad, met slash `/`.
    let raw = if rest.is_empty() { "" } else { rest };
    let decoded = js::decode_uri_component(raw)?;
    if decoded.contains('\0') {
        return None;
    }
    let mut parts = vec![String::new()];
    let mut target = m.root.to_path_buf();
    if !decoded.is_empty() {
        let norm = posix_normalize(&format!("./{decoded}"));
        if norm.split('/').any(|s| s == "..") {
            return None;
        }
        parts = norm.split('/').map(str::to_owned).collect();
        target = m.root.join(norm.trim_start_matches("./"));
    }
    // Een verborgen bestand (de laatste naam begint met een punt): genegeerd.
    let dotted = parts.iter().any(|p| p.len() > 1 && p.starts_with('.'));
    if dotted && parts.last().is_some_and(|l| l.starts_with('.')) {
        return None;
    }
    if av1 {
        // De gewone pad- en PAP-controles gelden voor het bronbestand. Een
        // missende variant krijgt een aparte 404, zodat de speler het
        // originele bestand kan blijven gebruiken.
        let Some(variant) = crate::video_transcode::variant_path(m.root, &target) else {
            return Some(av1_unavailable());
        };
        let Some(meta) = std::fs::metadata(&variant).ok().filter(std::fs::Metadata::is_file) else {
            return Some(av1_unavailable());
        };
        let mut preset = m.preset.clone();
        preset.push((HeaderName::from_static("x-klonkt-video-codec"), "av1".into()));
        let alternate = Mount { root: m.root, max_age: m.max_age, immutable: m.immutable, preset };
        return Some(send_file(&alternate, method, headers, &variant, &meta).await.unwrap_or_else(av1_unavailable));
    }
    let has_slash = raw.ends_with('/');
    if has_slash {
        let index = target.join("index.html");
        let meta = std::fs::metadata(&index).ok().filter(std::fs::Metadata::is_file)?;
        return send_file(m, method, headers, &index, &meta).await;
    }
    let meta = std::fs::metadata(&target).ok()?;
    if meta.is_dir() {
        return Some(redirect_dir(original, query));
    }
    send_file(m, method, headers, &target, &meta).await
}

/// De 301 van serve-static voor een map zonder slash.
fn redirect_dir(original: &str, query: Option<&str>) -> Response {
    let mut pathname = format!("{original}/");
    while pathname.starts_with("//") {
        pathname.remove(0);
    }
    let loc = js::encode_url(&match query {
        Some(q) => format!("{pathname}?{q}"),
        None => pathname,
    });
    let doc = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Redirecting</title>\n</head>\n<body>\n<pre>Redirecting to {}</pre>\n</body>\n</html>\n",
        js::escape_html(&loc)
    );
    let mut res = Response::new(Body::from(doc));
    *res.status_mut() = StatusCode::MOVED_PERMANENTLY;
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=UTF-8"));
    h.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Ok(v) = HeaderValue::from_str(&loc) {
        h.insert(LOCATION, v);
    }
    res
}

/// `mime.lookup(path)` met de charset erbij, zoals send hem zette.
fn content_type(path: &Path) -> String {
    let s = path.to_string_lossy();
    let ext = s.rsplit(['.', '/', '\\']).next().unwrap_or("").to_lowercase();
    let ty = TYPES.binary_search_by(|(e, _)| (*e).cmp(ext.as_str())).map_or("application/octet-stream", |i| TYPES[i].1);
    let text = ty.starts_with("text/") || ty.starts_with("application/javascript") || ty.starts_with("application/json");
    if text { format!("{ty}; charset=UTF-8") } else { ty.to_owned() }
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty())
}

/// `parseHttpDate`: milliseconden, of `None` (NaN).
fn http_date(s: &str) -> Option<i64> {
    jiff::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(s.trim())
        .ok()
        .map(|t| t.as_millisecond())
        .or_else(|| js::date_parse(s).map(|t| t.as_millisecond()))
}

/// `parseTokenList` van send en fresh: de tokens tussen komma's.
fn token_list(s: &str) -> Vec<&str> {
    s.split(',').map(str::trim).filter(|t| !t.is_empty()).collect()
}

fn etag_matches(list: &str, etag: &str) -> bool {
    token_list(list).iter().any(|m| *m == etag || format!("W/{m}") == etag || *m == format!("W/{etag}"))
}

/// Het npm-pakket `fresh` 0.5.
fn is_fresh(req: &HeaderMap, etag: &str, last_modified: &str) -> bool {
    let since = header(req, "if-modified-since");
    let none_match = header(req, "if-none-match");
    if since.is_none() && none_match.is_none() {
        return false;
    }
    if let Some(cc) = header(req, "cache-control")
        && regex::Regex::new(r"(?:^|,)\s*?no-cache\s*?(?:,|$)").unwrap().is_match(cc)
    {
        return false;
    }
    if let Some(nm) = none_match
        && nm != "*"
        && !etag_matches(nm, etag)
    {
        return false;
    }
    if let Some(since) = since {
        match (http_date(last_modified), http_date(since)) {
            (Some(lm), Some(s)) if lm <= s => {}
            _ => return false,
        }
    }
    true
}

/// `range-parser` 1.2 met `combine`: de bereiken, `Err(-1)` als er geen kan,
/// `Err(-2)` als de header niet te lezen is.
fn parse_range(size: u64, s: &str) -> Result<Vec<(u64, u64)>, i8> {
    let Some(eq) = s.find('=') else { return Err(-2) };
    let size = size as f64;
    let mut ranges: Vec<(usize, f64, f64)> = Vec::new();
    for (i, part) in s[eq + 1..].split(',').enumerate() {
        let mut bits = part.split('-');
        let (a, b) = (bits.next().unwrap_or(""), bits.next());
        let mut start = js::parse_int(a);
        let mut end = b.map_or(f64::NAN, js::parse_int);
        if start.is_nan() {
            start = size - end;
            end = size - 1.0;
        } else if end.is_nan() {
            end = size - 1.0;
        }
        if end > size - 1.0 {
            end = size - 1.0;
        }
        if start.is_nan() || end.is_nan() || start > end || start < 0.0 {
            continue;
        }
        ranges.push((i, start, end));
    }
    if ranges.is_empty() {
        return Err(-1);
    }
    // combineRanges: op volgorde van begin samenvoegen, dan terug in de
    // volgorde van de header.
    let mut sorted = ranges.clone();
    sorted.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(usize, f64, f64)> = Vec::new();
    for r in sorted {
        match merged.last_mut() {
            Some(cur) if r.1 <= cur.2 + 1.0 => {
                if r.2 > cur.2 {
                    cur.2 = r.2;
                }
                cur.0 = cur.0.min(r.0);
            }
            _ => merged.push(r),
        }
    }
    merged.sort_by_key(|r| r.0);
    Ok(merged.into_iter().map(|(_, a, b)| (a as u64, b as u64)).collect())
}

/// `SendStream.prototype.send`: de headers, een 304, één bereik, en de
/// bytes. `None` waar send een fout gaf (412, 416) en serve-static doorviel;
/// de headers die send dan al gezet had, hingen in Node nog aan het antwoord
/// erna, in Rust niet.
async fn send_file(m: &Mount<'_>, method: &Method, req: &HeaderMap, path: &Path, meta: &std::fs::Metadata) -> Option<Response> {
    let size = meta.len();
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    // Node: `new Date(Math.round(mtimeMs))`.
    let mtime_ms = mtime
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| js::math_round(d.as_secs() as f64 * 1000.0 + f64::from(d.subsec_nanos()) / 1e6) as i64);
    let last_modified = jiff::Timestamp::from_millisecond(mtime_ms).map(utc_string).unwrap_or_default();
    let etag = format!("W/\"{size:x}-{mtime_ms:x}\"");

    let mut h = HeaderMap::new();
    for (name, value) in &m.preset {
        if let Ok(v) = HeaderValue::from_str(value) {
            h.insert(name.clone(), v);
        }
    }
    h.entry(ACCEPT_RANGES).or_insert(HeaderValue::from_static("bytes"));
    if !h.contains_key(CACHE_CONTROL) {
        let mut cc = format!("public, max-age={}", m.max_age);
        if m.immutable {
            cc.push_str(", immutable");
        }
        h.insert(CACHE_CONTROL, HeaderValue::from_str(&cc).unwrap());
    }
    h.insert(LAST_MODIFIED, HeaderValue::from_str(&last_modified).unwrap_or(HeaderValue::from_static("")));
    h.insert(ETAG, HeaderValue::from_str(&etag).unwrap());
    if !h.contains_key(CONTENT_TYPE) {
        h.insert(CONTENT_TYPE, HeaderValue::from_str(&content_type(path)).unwrap());
    }

    let conditional = ["if-match", "if-unmodified-since", "if-none-match", "if-modified-since"].iter().any(|n| header(req, n).is_some());
    if conditional {
        let failed = if let Some(im) = header(req, "if-match") {
            im != "*" && !etag_matches(im, &etag)
        } else if let Some(since) = header(req, "if-unmodified-since").and_then(http_date) {
            http_date(&last_modified).is_none_or(|lm| lm > since)
        } else {
            false
        };
        if failed {
            // send gaf de 412 als fout, en serve-static viel dan door.
            return None;
        }
        if is_fresh(req, &etag, &last_modified) {
            h.retain_content_free();
            let mut res = Response::new(Body::empty());
            *res.status_mut() = StatusCode::NOT_MODIFIED;
            *res.headers_mut() = h;
            return Some(res);
        }
    }

    let (mut start, mut len) = (0u64, size);
    let mut status = StatusCode::OK;
    if let Some(range) = header(req, "range").filter(|r| r.trim_start_matches(' ').starts_with("bytes=")) {
        let fresh_range = match header(req, "if-range") {
            None => true,
            Some(ir) if ir.contains('"') => ir.contains(&etag),
            Some(ir) => matches!((http_date(&last_modified), http_date(ir)), (Some(lm), Some(i)) if lm <= i),
        };
        match parse_range(size, range) {
            // De 416 was een fout van send: serve-static viel door.
            Err(-1) if fresh_range => return None,
            Ok(r) if fresh_range && r.len() == 1 => {
                let (a, b) = r[0];
                status = StatusCode::PARTIAL_CONTENT;
                h.insert(CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {a}-{b}/{size}")).unwrap());
                start = a;
                len = b - a + 1;
            }
            _ => {}
        }
    }
    h.insert(CONTENT_LENGTH, HeaderValue::from(len));
    let body = if *method == Method::HEAD {
        Body::empty()
    } else {
        let mut file = tokio::fs::File::open(path).await.ok()?;
        file.seek(SeekFrom::Start(start)).await.ok()?;
        let stream = futures_util::stream::try_unfold((file, len), |(mut file, remaining)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let mut chunk = vec![0; remaining.min(64 * 1024) as usize];
            let read = file.read(&mut chunk).await?;
            if read == 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "mediabestand is ingekort"));
            }
            chunk.truncate(read);
            Ok(Some((Bytes::from(chunk), (file, remaining - read as u64))))
        });
        Body::from_stream(stream)
    };
    let mut res = Response::new(body);
    *res.status_mut() = status;
    *res.headers_mut() = h;
    Some(res)
}

/// `Date.prototype.toUTCString()`.
fn utc_string(ts: jiff::Timestamp) -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let d = ts.to_zoned(jiff::tz::TimeZone::UTC).datetime();
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        DAYS[d.weekday().to_monday_zero_offset() as usize],
        d.day(),
        MONTHS[(d.month() - 1) as usize],
        d.year(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

/// `removeContentHeaderFields` van send: weg met elke `Content-*` behalve
/// `Content-Location`.
trait ContentFree {
    fn retain_content_free(&mut self);
}

impl ContentFree for HeaderMap {
    fn retain_content_free(&mut self) {
        let names: Vec<HeaderName> =
            self.keys().filter(|n| n.as_str().starts_with("content-") && n.as_str() != "content-location").cloned().collect();
        for n in names {
            self.remove(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onder_de_mount() {
        assert_eq!(mounted("/assets/css/a.css", "/assets"), Some("/css/a.css"));
        assert_eq!(mounted("/ASSETS/x", "/assets"), Some("/x"));
        assert_eq!(mounted("/assets", "/assets"), Some(""));
        assert_eq!(mounted("/assetsx", "/assets"), None);
        assert_eq!(mounted("/a", "/assets"), None);
    }

    #[test]
    fn normaliseren_zoals_node() {
        assert_eq!(posix_normalize("./a/../b"), "b");
        assert_eq!(posix_normalize("./a/../../x"), "../x");
        assert_eq!(posix_normalize("./a//b/"), "a/b/");
        assert_eq!(posix_normalize("/../a"), "/a");
        assert_eq!(posix_normalize("./"), "./");
    }

    #[test]
    fn het_type() {
        assert_eq!(content_type(Path::new("a/b.css")), "text/css; charset=UTF-8");
        assert_eq!(content_type(Path::new("x.JS")), "application/javascript; charset=UTF-8");
        assert_eq!(content_type(Path::new("f.woff2")), "font/woff2");
        assert_eq!(content_type(Path::new("plaat.avif")), "application/octet-stream");
        assert_eq!(content_type(Path::new("map/json")), "application/json; charset=UTF-8");
    }

    #[test]
    fn bereiken() {
        assert_eq!(parse_range(1000, "bytes=0-99"), Ok(vec![(0, 99)]));
        assert_eq!(parse_range(1000, "bytes=-100"), Ok(vec![(900, 999)]));
        assert_eq!(parse_range(1000, "bytes=900-"), Ok(vec![(900, 999)]));
        assert_eq!(parse_range(1000, "bytes=0-5,3-10"), Ok(vec![(0, 10)]));
        assert_eq!(parse_range(1000, "bytes=0-1,5-6").map(|r| r.len()), Ok(2));
        assert_eq!(parse_range(1000, "bytes=2000-"), Err(-1));
        assert_eq!(parse_range(1000, "bytes"), Err(-2));
    }
}
