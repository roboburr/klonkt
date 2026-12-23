//! Eigen video's: wat er is, wie erbij mag, en hoe hij in een post staat
//! (`VideoStore.js`, shaer-3y5a.1).
//!
//! In de tekst staat een gewone `<video src="/media/video/<id>.mp4">`. Het
//! bestand ligt in `VIDEO_PATH`, buiten de openbare mediamap, zoals de audio:
//! `/media` komt er niet bij en ook een miniatuur kan er niet uit gemaakt
//! worden. Alles gaat door [`video_access`], die vraagt of dit iemand aangaat.
//!
//! De rij in `videos` gaat over het omzetten. Een video uit een teruggezet
//! archief heeft er geen; die is er gewoon.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

pub use klonkt_storage::videos::{FILE, ID, TAG, VideoAttachment, get_video, poster_url, video_attachments, video_ids_in, video_url};

use crate::config::Config;
use crate::row::row_object;
use crate::{i18n, js, sites};

const BUSY: [&str; 3] = ["uploading", "queued", "converting"];
/// Zoveel blijft er altijd vrij op de schijf: een volle schijf legt de hele site stil.
const KEEP_FREE: f64 = 1024.0 * 1024.0 * 1024.0;
const HALF_DAY: i64 = 12 * 60 * 60;

/// `VIDEO_ROOT`: `path.resolve(...)`, dus absoluut.
pub fn video_root(cfg: &Config) -> PathBuf {
    std::path::absolute(&cfg.video_path).unwrap_or_else(|_| cfg.video_path.clone())
}

pub fn video_path(cfg: &Config, id: &str) -> PathBuf {
    video_root(cfg).join(format!("{id}.mp4"))
}

pub fn poster_path(cfg: &Config, id: &str) -> PathBuf {
    video_root(cfg).join(format!("{id}.mp4.poster.jpg"))
}

pub fn upload_path(cfg: &Config, id: &str) -> PathBuf {
    video_root(cfg).join(format!("{id}.upload"))
}

/// `waitsForVideo(html)`: staat er een video in die nog omgezet wordt? Dan
/// gaat de post pas daarna de deur uit.
pub fn waits_for_video(conn: &Connection, html: &str) -> rusqlite::Result<bool> {
    for id in video_ids_in(html) {
        let status = conn.query_row("SELECT status FROM videos WHERE id = ?", [&id], |r| r.get::<_, Option<String>>(0)).optional()?.flatten();
        if status.is_some_and(|s| BUSY.contains(&s.as_str())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `postsWith(id)`: de posts waar deze video in staat.
pub fn posts_with(conn: &Connection, id: &str) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut st = conn.prepare("SELECT * FROM posts WHERE instr(content, ?) > 0")?;
    st.query_map([video_url(id)], row_object)?.collect()
}

// ── Ruimte ────────────────────────────────────────────────────────

/// `usedVideoBytes(siteId)`: wat deze site aan video heeft staan; een lopende
/// upload telt voor wat hij gaat worden.
pub fn used_video_bytes(conn: &Connection, site_id: &str) -> rusqlite::Result<f64> {
    conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN status = 'ready' THEN size WHEN status = 'failed' THEN 0 ELSE upload_size END), 0) FROM videos WHERE site_id = ?",
        [site_id],
        |r| r.get::<_, f64>(0),
    )
}

/// `fs.statfsSync(dir)`: `bavail * bsize`.
fn free_bytes(dir: &Path) -> Option<f64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: een geldige C-string en een struct van de juiste maat.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some(st.f_bavail as f64 * st.f_bsize as f64)
}

/// `roomFor(siteId, bytes)`: past dit erbij? Het origineel en het omgezette
/// bestand staan er even naast elkaar. `None` als het past, anders het
/// antwoord voor de editor.
pub fn room_for(conn: &Connection, cfg: &Config, site_id: &str, bytes: f64) -> std::io::Result<Option<Value>> {
    let sql = |e: rusqlite::Error| std::io::Error::other(e);
    if bytes > cfg.video_max_bytes {
        return Ok(Some(json!({ "error": "too_large", "limit": js::json_number(cfg.video_max_bytes) })));
    }
    if used_video_bytes(conn, site_id).map_err(sql)? + bytes > cfg.video_site_bytes {
        return Ok(Some(json!({ "error": "site_full", "limit": js::json_number(cfg.video_site_bytes) })));
    }
    let root = video_root(cfg);
    std::fs::create_dir_all(&root)?;
    let free = free_bytes(&root).ok_or_else(std::io::Error::last_os_error)?;
    let pending: f64 = conn
        .query_row("SELECT COALESCE(SUM(upload_size), 0) FROM videos WHERE status IN ('uploading', 'queued', 'converting')", [], |r| r.get(0))
        .map_err(sql)?;
    if free < (pending + bytes) * 2.0 + KEEP_FREE {
        return Ok(Some(json!({ "error": "disk_full" })));
    }
    Ok(None)
}

/// `removeVideo(id)`: de rij en alles wat er van op schijf staat.
pub fn remove_video(conn: &Connection, cfg: &Config, id: &str) -> rusqlite::Result<()> {
    if !FILE.is_match(&format!("{id}.mp4")) {
        return Ok(());
    }
    for file in [video_path(cfg, id), poster_path(cfg, id), upload_path(cfg, id)] {
        let _ = std::fs::remove_file(file);
    }
    conn.execute("DELETE FROM videos WHERE id = ?", [id])?;
    Ok(())
}

// ── Wie mag erbij ─────────────────────────────────────────────────

/// `isOpen(id)`: staat hij in een post die iedereen kan openen? Dan is het een
/// gewoon mediabestand, net als een foto. Staat hij alleen in een betaalde
/// post, een concept of nergens, dan is een getekende link nodig.
fn is_open(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM posts WHERE status = 'published' AND COALESCE(paid, 0) = 0 AND instr(content, ?) > 0 LIMIT 1",
        [video_url(id)],
        |_| Ok(()),
    )
    .optional()
    .map(|r| r.is_some())
}

fn sign(cfg: &Config, id: &str, exp: i64) -> String {
    let secret = cfg.session_secret.as_deref().unwrap_or("");
    let mac = crate::session::hmac_sha256(secret.as_bytes(), format!("klonkt-video:{id}:{exp}").as_bytes());
    URL_SAFE_NO_PAD.encode(mac)[..32].to_owned()
}

/// `videoTicket(id)`: een achtervoegsel dat 12 tot 24 uur werkt. In blokken,
/// zodat de browser zijn kopie herkent.
pub fn video_ticket(cfg: &Config, id: &str, now_ms: i64) -> String {
    let exp = (now_ms.div_euclid(1000).div_euclid(HALF_DAY) + 2) * HALF_DAY;
    format!("?e={exp}&s={}", sign(cfg, id, exp))
}

/// `ticketValid(id, req.query)`. `e` en `s` zijn `None` als ze ontbreken of
/// meer dan eens in de query staan (dan maakte qs er een lijst van).
fn ticket_valid(cfg: &Config, id: &str, e: Option<&str>, s: Option<&str>, now_ms: i64) -> bool {
    let exp = e.map_or(f64::NAN, js::to_number);
    let safe = exp.is_finite() && exp.fract() == 0.0 && exp.abs() <= 9_007_199_254_740_991.0;
    if cfg.session_secret.as_deref().is_none_or(str::is_empty) || !safe || exp * 1000.0 < now_ms as f64 {
        return false;
    }
    let Some(s) = s else { return false };
    let want = sign(cfg, id, exp as i64);
    want.len() == s.len() && crate::paid::constant_time_eq(want.as_bytes(), s.as_bytes())
}

/// `isMaker(id, user)`: de maker en wie de site beheert, voor de editor en het beheer.
fn is_maker(conn: &Connection, id: &str, user: Option<&Value>) -> rusqlite::Result<bool> {
    let Some(user) = user.filter(|u| crate::ap::is_truthy(u)) else { return Ok(false) };
    let Some(row) = get_video(conn, id)? else { return Ok(false) };
    let site_id = row.get("site_id").map(js::to_js_string).unwrap_or_default();
    let site = conn.query_row("SELECT * FROM sites WHERE id = ?", [site_id], row_object).optional()?.map(Value::Object);
    sites::can_create_post(conn, Some(user), site.as_ref())
}

/// Wat `GET /media/video/:file` doet voor het bestand verstuurd wordt.
#[derive(Debug, PartialEq, Eq)]
pub enum VideoAccess {
    NotFound,
    Forbidden,
    /// Het bestand, en of iedereen erbij mag.
    File(PathBuf, bool),
}

/// `videoFile(req, res)` tot aan `sendFile`: `file` is de parameter.
pub fn video_access(
    conn: &Connection,
    cfg: &Config,
    file: &str,
    e: Option<&str>,
    s: Option<&str>,
    user: Option<&Value>,
    now_ms: i64,
) -> rusqlite::Result<VideoAccess> {
    let Some(m) = FILE.captures(file) else { return Ok(VideoAccess::NotFound) };
    let id = &m[1];
    let open = is_open(conn, id)?;
    if !open && !ticket_valid(cfg, id, e, s, now_ms) && !is_maker(conn, id, user)? {
        return Ok(VideoAccess::Forbidden);
    }
    let path = video_root(cfg).join(&m[0]);
    if !path.exists() {
        return Ok(VideoAccess::NotFound);
    }
    Ok(VideoAccess::File(path, open))
}

// ── In een post ───────────────────────────────────────────────────

static URL_IN_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"/media/video/[0-9a-f-]+\.mp4(?:\.poster\.jpg)?""#).unwrap());
static HAS_WIDTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\swidth=").unwrap());

/// `renderVideos(html, lang, planned)`: de video's in een post voor op de
/// pagina, met hun maat, zodat de tekst niet verspringt, en een ticket als het
/// bestand niet voor iedereen openstaat. Wie de post te zien krijgt is hier al
/// beslist. `planned`: de post wacht op zijn video, en dat mag de maker weten.
///
/// Node geeft `req.res.locals.lang` mee, en dat wordt nergens gezet: de zin
/// is altijd Nederlands. `lang` is dus `None`, zolang Node dat ook doet.
pub fn render_videos(conn: &Connection, cfg: &Config, html: &str, lang: Option<&str>, planned: bool, now_ms: i64) -> rusqlite::Result<String> {
    if !TAG.is_match(html) {
        return Ok(html.to_owned());
    }
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for c in TAG.captures_iter(html) {
        let whole = c.get(0).unwrap();
        out.push_str(&html[last..whole.start()]);
        last = whole.end();
        let id = &c[1];
        let row = get_video(conn, id)?;
        let status = row.as_ref().and_then(|r| r.get("status")).and_then(Value::as_str);
        if row.is_some() && status != Some("ready") {
            let key = if status == Some("failed") {
                "video.failed"
            } else if planned {
                "video.busy_planned"
            } else {
                "video.busy"
            };
            out.push_str(&format!(r#"<span class="video-wait" role="status">{}</span>"#, i18n::t(lang.unwrap_or(""), key, &[])));
            continue;
        }
        let mut tag = whole.as_str().to_owned();
        if !is_open(conn, id)? {
            let ticket = video_ticket(cfg, id, now_ms).replacen('&', "&amp;", 1);
            tag = URL_IN_TAG
                .replace_all(&tag, |m: &regex::Captures<'_>| {
                    let url = &m[0][..m[0].len() - 1];
                    format!("{url}{ticket}\"")
                })
                .into_owned();
        }
        let width = row.as_ref().and_then(|r| r.get("width")).filter(|w| crate::ap::is_truthy(w));
        if let Some(w) = width
            && !HAS_WIDTH.is_match(&tag)
        {
            let h = row.as_ref().and_then(|r| r.get("height")).map_or_else(|| "undefined".to_owned(), js::to_js_string);
            tag = tag.replacen("<video", &format!(r#"<video width="{}" height="{h}""#, js::to_js_string(w)), 1);
        }
        out.push_str(&tag);
    }
    out.push_str(&html[last..]);
    Ok(out)
}

/// `listingRow` voor een betaalde post: de eigen video staat achter de muur,
/// dus een tegel kan hem niet laten zien. Dan liever de titel dan een leeg kader.
pub fn strip_video_tags(html: &str) -> String {
    static PAID_TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<video(?-u:\b)[^>]*(?-u:\b)src="/media/video/[^>]*>(?:\s*</video>)?"#).unwrap());
    PAID_TAG.replace_all(html, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    fn cfg(secret: Option<&str>) -> Config {
        Config::from_lookup(|k| match k {
            "SESSION_SECRET" => secret.map(str::to_owned),
            _ => None,
        })
    }

    #[test]
    fn een_kaartje_werkt_twaalf_tot_vierentwintig_uur_en_is_niet_te_verlengen() {
        let c = cfg(Some(&"x".repeat(40)));
        let now = 1_766_500_000_000;
        let t = video_ticket(&c, A, now);
        let (e, s) = t[3..].split_once("&s=").unwrap();
        let exp: i64 = e.parse().unwrap();
        assert_eq!(exp % HALF_DAY, 0);
        assert!(exp * 1000 - now > 12 * 3600 * 1000 && exp * 1000 - now <= 24 * 3600 * 1000);
        assert_eq!(s.len(), 32);
        assert!(ticket_valid(&c, A, Some(e), Some(s), now));
        assert!(!ticket_valid(&c, A, Some(&(exp + HALF_DAY).to_string()), Some(s), now), "zelf verlengen");
        assert!(!ticket_valid(&c, A, Some(e), Some(s), exp * 1000 + 1), "verlopen");
        assert!(!ticket_valid(&c, A, Some(e), None, now));
        assert!(!ticket_valid(&cfg(None), A, Some(e), Some(s), now), "zonder SESSION_SECRET geen kaartjes");
        assert_eq!(video_ticket(&c, A, now), video_ticket(&c, A, now + 1000), "in blokken");
    }

    #[test]
    fn een_video_in_een_betaalde_tegel_valt_weg() {
        let html = format!(r#"<p>Teaser.</p><p><video controls src="/media/video/{A}.mp4"></video></p><video src="/x.mp4"></video>"#);
        assert_eq!(strip_video_tags(&html), r#"<p>Teaser.</p><p></p><video src="/x.mp4"></video>"#);
    }
}
