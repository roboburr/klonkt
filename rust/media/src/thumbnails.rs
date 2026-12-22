//! Schalen op verzoek (`ThumbnailService.js`) en WebP bij upload (`ImageWebpService.js`).
//!
//! - [`get_thumbnail`]: lokale `/media/...` naar `.thumbs/<w>/<rel>.webp` via
//!   ffmpeg's lanczos-filter, met maximaal 3 gelijktijdige ffmpeg-processen.
//!   Geanimeerde GIF/WebP wordt overgeslagen (`None`) zodat de route het
//!   origineel stuurt;
//! - [`get_remote_thumbnail`]: externe afbeeldingen/video's ophalen met SSRF-poort
//!   (`safe_fetch_remote_media`), naar `.thumbs/remote/<w>/<sha256>.webp`;
//! - [`to_webp`]: een geüpload bestand met `cwebp` naar WebP omzetten en bij
//!   succes het origineel wissen.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::process::Command;
use tokio::sync::Semaphore;

use crate::ap::transport::safe_fetch_remote_media;
use crate::config::Config;

pub const THUMB_SIZES: [u32; 7] = [96, 128, 256, 320, 480, 640, 1280];

const MAX_CONCURRENT: usize = 3;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(20);
const CWEBP_QUALITY: &str = "82";

static FFMPEG_SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(MAX_CONCURRENT));
static SEQ: AtomicU64 = AtomicU64::new(0);

static FFMPEG_BIN: LazyLock<Option<PathBuf>> = LazyLock::new(find_ffmpeg);

fn find_ffmpeg() -> Option<PathBuf> {
    let bundled = Path::new("node_modules/ffmpeg-static/ffmpeg");
    if bundled.is_file() {
        return Some(bundled.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("ffmpeg");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Veilig relatief pad onder `root`; `None` bij path-traversal (`..`, NUL of buiten `root`).
fn safe_original(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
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
    let mut out = root.to_path_buf();
    for p in &parts {
        out.push(p);
    }
    Some(out)
}

/// Is het bronbestand een GIF of geanimeerde WebP (`VP8X` + animatiebit `0x02`)?
fn is_animated_src(file: &Path) -> bool {
    let Some(ext) = file.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()) else {
        return false;
    };
    if ext == "gif" {
        return true;
    }
    if ext != "webp" {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(file) else { return false };
    use std::io::Read;
    let mut buf = [0u8; 40];
    let Ok(n) = f.read(&mut buf) else { return false };
    n >= 21 && &buf[12..16] == b"VP8X" && (buf[20] & 0x02) != 0
}

fn is_animated_buf(buf: &[u8]) -> bool {
    if buf.len() < 21 {
        return false;
    }
    if buf.starts_with(b"GIF") {
        return true;
    }
    &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" && &buf[12..16] == b"VP8X" && (buf[20] & 0x02) != 0
}

fn is_markup_buf(buf: &[u8]) -> bool {
    let mut i = if buf.starts_with(&[0xef, 0xbb, 0xbf]) { 3 } else { 0 };
    while i < buf.len() && i < 512 && buf[i].is_ascii_whitespace() {
        i += 1;
    }
    buf.get(i).copied() == Some(b'<')
}

async fn downscale_to_webp(ffmpeg: &Path, input: &Path, output: &Path, width: u32) -> Result<(), String> {
    let _permit = FFMPEG_SLOTS.acquire().await.map_err(|_| "semaphore closed".to_owned())?;
    let filter = format!("scale='min({width},iw)':-2:flags=lanczos");
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-vf", &filter, "-frames:v", "1", "-c:v", "libwebp", "-q:v", "82", "-f", "webp"])
        .arg(output)
        .kill_on_drop(true);
    let out = tokio::time::timeout(FFMPEG_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "ffmpeg timeout".to_owned())?
        .map_err(|e| format!("ffmpeg exec: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffmpeg exit {}: {}", out.status, err.trim()));
    }
    Ok(())
}

/// Geeft het pad naar het gecachete WebP-miniatuur voor een lokaal `/media/<rel>`-bestand,
/// en maakt het zo nodig aan met ffmpeg lanczos. `None` bij ongeldige breedte, ontbrekend
/// bestand, animatie of fout (de aanroeper valt dan terug op het origineel).
pub async fn get_thumbnail(media_root: &Path, rel: &str, width: u32) -> Option<PathBuf> {
    let ffmpeg = FFMPEG_BIN.as_deref()?;
    let orig = safe_original(media_root, rel)?;
    if !std::fs::metadata(&orig).ok()?.is_file() {
        return None;
    }
    let clean_rel = rel.trim_start_matches(['/', '\\']);
    let mut cached_os = media_root.join(".thumbs").join(width.to_string()).join(clean_rel).into_os_string();
    cached_os.push(".webp");
    let cached = PathBuf::from(cached_os);
    if cached.is_file() {
        return Some(cached);
    }
    if is_animated_src(&orig) {
        return None;
    }
    let parent = cached.parent()?;
    if std::fs::create_dir_all(parent).is_err() {
        return None;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = PathBuf::from(format!("{}.tmp-{}-{seq}", cached.display(), std::process::id()));
    match downscale_to_webp(ffmpeg, &orig, &tmp, width).await {
        Ok(()) => {
            if std::fs::rename(&tmp, &cached).is_ok() {
                Some(cached)
            } else {
                let _ = std::fs::remove_file(&tmp);
                None
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!("[thumb] generation failed for {rel}: {e}");
            None
        }
    }
}

/// Haalt een externe afbeelding/videoposter SSRF-veilig op en verkleint hem naar
/// `<media_root>/.thumbs/remote/<width>/<sha256>.webp`.
pub async fn get_remote_thumbnail(cfg: &Config, url: &str, width: u32) -> Option<PathBuf> {
    let ffmpeg = FFMPEG_BIN.as_deref()?;
    if url.is_empty() {
        return None;
    }
    let hash: String = Sha256::digest(url.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let cached = cfg.media_path.join(".thumbs").join("remote").join(width.to_string()).join(format!("{hash}.webp"));
    if cached.is_file() {
        return Some(cached);
    }
    let (buf, is_video) = match safe_fetch_remote_media(cfg, url).await {
        Ok(Some(res)) => res,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!("[thumb-remote] fetch failed for {url}: {e}");
            return None;
        }
    };
    if !is_video && (is_animated_buf(&buf) || is_markup_buf(&buf)) {
        return None;
    }
    let parent = cached.parent()?;
    if std::fs::create_dir_all(parent).is_err() {
        return None;
    }
    let pid = std::process::id();
    let s1 = SEQ.fetch_add(1, Ordering::Relaxed);
    let s2 = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_in = PathBuf::from(format!("{}.in-{pid}-{s1}", cached.display()));
    let tmp_out = PathBuf::from(format!("{}.out-{pid}-{s2}", cached.display()));
    let res = if std::fs::write(&tmp_in, &buf).is_err() {
        None
    } else {
        match downscale_to_webp(ffmpeg, &tmp_in, &tmp_out, width).await {
            Ok(()) if std::fs::rename(&tmp_out, &cached).is_ok() => Some(cached),
            Ok(()) => None,
            Err(e) => {
                tracing::warn!("[thumb-remote] downscale failed for {url}: {e}");
                None
            }
        }
    };
    let _ = std::fs::remove_file(&tmp_in);
    let _ = std::fs::remove_file(&tmp_out);
    res
}

/// `ImageWebpService.toWebp`: zet een geüpload bestand met `cwebp` om naar WebP en
/// wist het origineel bij succes; geeft altijd de uiteindelijke bestandsnaam terug.
pub fn to_webp(dir: &Path, filename: &str) -> String {
    let path = dir.join(filename);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "webp" || ext == "gif" || filename.is_empty() {
        return filename.to_owned();
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(filename);
    let out_name = format!("{stem}.webp");
    let out_path = dir.join(&out_name);
    let ok = std::process::Command::new("cwebp")
        .args(["-quiet", "-q", CWEBP_QUALITY])
        .arg(&path)
        .arg("-o")
        .arg(&out_path)
        .status()
        .is_ok_and(|s| s.success())
        && std::fs::metadata(&out_path).is_ok_and(|m| m.len() > 0);
    if ok {
        let _ = std::fs::remove_file(&path);
        out_name
    } else {
        let _ = std::fs::remove_file(&out_path);
        filename.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_buiten_media_wordt_geweigerd() {
        let root = Path::new("/tmp/media-test");
        assert!(safe_original(root, "../secret").is_none());
        assert!(safe_original(root, "a/../../secret").is_none());
        assert!(safe_original(root, "a/\0b.png").is_none());
        assert_eq!(safe_original(root, "covers/a.png").as_deref(), Some(Path::new("/tmp/media-test/covers/a.png")));
    }

    #[test]
    fn markup_en_animatie_herkennen() {
        assert!(is_markup_buf(b"  \n <svg xmlns=\"...\"></svg>"));
        assert!(is_markup_buf(b"\xef\xbb\xbf<html/>"));
        assert!(!is_markup_buf(b"\x89PNG\r\n\x1a\n"));
        assert!(is_animated_buf(b"GIF89a..............."));
        let mut anim_webp = vec![0u8; 25];
        anim_webp[0..4].copy_from_slice(b"RIFF");
        anim_webp[8..12].copy_from_slice(b"WEBP");
        anim_webp[12..16].copy_from_slice(b"VP8X");
        anim_webp[20] = 0x02;
        assert!(is_animated_buf(&anim_webp));
        anim_webp[20] = 0x00;
        assert!(!is_animated_buf(&anim_webp));
    }
}

