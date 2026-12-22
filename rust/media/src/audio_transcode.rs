//! Audio-transcodering + ID3-herlabeling via `ffmpeg` (`src/services/AudioTranscoder.js`),
//! stream-URL's (`src/services/AudioStreamService.js`) en geanimeerde cover-loops
//! (`src/services/VideoCoverService.js`).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;

use tokio::process::Command;

use crate::js;

static FFMPEG_BIN: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let bundled = Path::new("node_modules/ffmpeg-static/ffmpeg");
    if bundled.is_file() {
        return Some(bundled.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join("ffmpeg");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
});

/// `audioUrl(filename)` uit `services/AudioStreamService.js`.
pub fn audio_url(filename: &str) -> Option<String> {
    if filename.is_empty() {
        return None;
    }
    Some(format!("/audio/stream/{}", js::encode_uri_component(filename)))
}

#[derive(Default, Clone, Debug)]
pub struct AudioTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub copyright: Option<String>,
    pub comment: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TranscodedAudio {
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub mime_type: &'static str,
    pub duration_sec: Option<i64>,
}

fn parse_ffmpeg_duration(stderr: &str) -> Option<i64> {
    for line in stderr.lines() {
        let Some(pos) = line.find("Duration:") else { continue };
        let rest = line[pos + "Duration:".len()..].trim_start();
        let token = rest.split([',', ' ']).next().unwrap_or("");
        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() != 3 {
            continue;
        }
        let h: f64 = parts[0].parse().ok()?;
        let m: f64 = parts[1].parse().ok()?;
        let s: f64 = parts[2].parse().ok()?;
        let total = h * 3600.0 + m * 60.0 + s;
        if total.is_finite() && total > 0.0 {
            return Some(total.round() as i64);
        }
    }
    None
}

fn push_tags(cmd: &mut Command, tags: &AudioTags) {
    for (k, v) in [
        ("title", tags.title.as_deref()),
        ("artist", tags.artist.as_deref()),
        ("album", tags.album.as_deref()),
        ("copyright", tags.copyright.as_deref()),
        ("comment", tags.comment.as_deref()),
    ] {
        if let Some(val) = v.filter(|s| !s.is_empty()) {
            cmd.arg("-metadata").arg(format!("{k}={val}"));
        }
    }
}

pub async fn transcode_to_mp3(
    input_path: &Path,
    output_dir: &Path,
    output_base_name: &str,
    tags: &AudioTags,
) -> Result<TranscodedAudio, String> {
    let ffmpeg = FFMPEG_BIN.as_ref().ok_or_else(|| "ffmpeg niet gevonden".to_owned())?;
    if !input_path.is_file() {
        return Err("bronbestand ontbreekt".into());
    }
    tokio::fs::create_dir_all(output_dir).await.map_err(|e| e.to_string())?;
    let final_filename = format!("{output_base_name}.mp3");
    let final_path = output_dir.join(&final_filename);
    let tmp_path = output_dir.join(format!("{output_base_name}.transcoding-{}.mp3", std::process::id()));

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-y", "-i"])
        .arg(input_path)
        .args([
            "-c:a", "libmp3lame", "-b:a", "192k", "-ac", "2", "-ar", "44100",
            "-f", "mp3", "-id3v2_version", "3", "-map_metadata", "-1", "-vn",
        ]);
    push_tags(&mut cmd, tags);
    cmd.arg(&tmp_path).stdout(Stdio::null()).stderr(Stdio::piped());

    let res = match cmd.output().await {
        Ok(out) => out,
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(format!("Transcode failed: {e}"));
        }
    };
    let stderr = String::from_utf8_lossy(&res.stderr);
    if !res.status.success() {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        let tail: Vec<&str> = stderr.lines().rev().take(6).collect();
        let msg: Vec<&str> = tail.into_iter().rev().collect();
        return Err(format!("Transcode failed: {}", msg.join("\n")));
    }
    let meta = match tokio::fs::metadata(&tmp_path).await {
        Ok(m) if m.len() > 0 => m,
        _ => {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err("Transcoded output is empty (input may be corrupt)".into());
        }
    };
    let duration_sec = parse_ffmpeg_duration(&stderr);

    tokio::fs::rename(&tmp_path, &final_path).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        e.to_string()
    })?;

    if std::fs::canonicalize(input_path).ok() != std::fs::canonicalize(&final_path).ok() {
        let _ = tokio::fs::remove_file(input_path).await;
    }

    Ok(TranscodedAudio {
        filename: final_filename,
        path: final_path,
        size: meta.len(),
        mime_type: "audio/mpeg",
        duration_sec,
    })
}

pub async fn retag_mp3(file_path: &Path, tags: &AudioTags) -> Result<u64, String> {
    let ffmpeg = FFMPEG_BIN.as_ref().ok_or_else(|| "ffmpeg niet gevonden".to_owned())?;
    if !file_path.is_file() {
        return Err("audiobestand ontbreekt".into());
    }
    let dir = file_path.parent().unwrap_or_else(|| Path::new("."));
    let base = file_path.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
    let tmp_path = dir.join(format!("{base}.retag-{}.mp3", std::process::id()));

    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-y", "-i"])
        .arg(file_path)
        .args(["-c:a", "copy", "-f", "mp3", "-id3v2_version", "3", "-map_metadata", "-1", "-vn"]);
    push_tags(&mut cmd, tags);
    cmd.arg(&tmp_path).stdout(Stdio::null()).stderr(Stdio::piped());

    let out = cmd.output().await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        e.to_string()
    })?;
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(format!("ffmpeg retag: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let size = tokio::fs::metadata(&tmp_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if size == 0 {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err("retag output is empty".into());
    }
    tokio::fs::rename(&tmp_path, file_path).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        e.to_string()
    })?;
    Ok(size)
}

/// True wanneer `file` een geanimeerde WebP is (`VP8X` + animatiebit `0x02`).
pub fn is_animated_webp(file_path: &Path) -> bool {
    let is_webp = file_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("webp"));
    if !is_webp {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(file_path) else { return false };
    use std::io::Read;
    let mut b = [0u8; 40];
    let Ok(n) = f.read(&mut b) else { return false };
    n >= 21 && &b[12..16] == b"VP8X" && (b[20] & 0x02) != 0
}

/// Best-effort geanimeerde WebP naar MP4 (zoals VideoCoverService.js): levert
/// `None` als `ffmpeg` animatie-decoding niet ondersteunt zodat de afbeelding blijft.
pub async fn animated_webp_to_video(src_path: &Path, out_dir: &Path, base_name: &str) -> Option<PathBuf> {
    let ffmpeg = FFMPEG_BIN.as_ref()?;
    if tokio::fs::create_dir_all(out_dir).await.is_err() {
        return None;
    }
    let video_path = out_dir.join(format!("{base_name}.mp4"));
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-t", "60", "-i"])
        .arg(src_path)
        .args([
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "-an",
            "-y",
        ])
        .arg(&video_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    if out.status.success() && tokio::fs::metadata(&video_path).await.is_ok_and(|m| m.len() > 0) {
        Some(video_path)
    } else {
        let _ = tokio::fs::remove_file(&video_path).await;
        None
    }
}
