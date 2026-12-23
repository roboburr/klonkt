//! Video's omzetten naar iets dat elke browser speelt: H.264 en AAC in een MP4
//! die meteen begint (`VideoConverter.js`, shaer-3y5a.1). Een telefoon levert
//! vaak HEVC met HDR, en dat speelt in Firefox en op een oudere Android niet.
//!
//! Eén tegelijk, met lage voorrang: op een kleine server moet de site gewoon
//! blijven werken. De rij in `videos` is de wachtrij, dus na een herstart gaat
//! het vanzelf verder. Wat al goed is wordt overgezet zonder opnieuw te coderen.
//!
//! Niets van het origineel blijft bewaard behalve beeld en geluid: ook de plek
//! waar de film gemaakt is niet.
//!
//! Naast de lokale AV1-varianten van `video_transcode` (alleen Rust): die gaan
//! over bestanden onder `/media`, deze over `VIDEO_PATH`. Ze raken elkaar niet.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use rusqlite::{OptionalExtension, params};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::app::AppState;
use crate::config::Config;
use crate::js;
use crate::video_store::{get_video, poster_path, posts_with, remove_video, upload_path, video_path, video_root};

/// Langste kant.
const BOX: i64 = 1920;
/// Daarboven is overzetten zonder coderen te zwaar voor de kijker.
const MAX_KBPS: f64 = 8000.0;
/// Zo lang geen vooruitgang: hij hangt.
const STALLED: Duration = Duration::from_secs(5 * 60);
/// Een video die de server laat omvallen komt niet eeuwig terug.
const MAX_ATTEMPTS: i64 = 5;
/// Een upload waar niemand meer aan werkt.
const ABANDONED_MS: i64 = 24 * 60 * 60 * 1000;
const STDERR_KEEP: usize = 64 * 1024;

/// Wat bij één server hoort: de vlag van de wachtrij, hoe ver een omzetting
/// is, en welke uploads nu binnenkomen. In Node leefden die in de module.
#[derive(Default)]
pub struct VideoQueue {
    working: AtomicBool,
    progress: Mutex<HashMap<String, f64>>,
    receiving: Mutex<HashSet<String>>,
}

impl VideoQueue {
    /// `conversionProgress(id)`: 0..1, alleen voor wie nu meekijkt.
    pub fn progress(&self, id: &str) -> Option<f64> {
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).get(id).copied()
    }

    fn set_progress(&self, id: &str, p: Option<f64>) {
        let mut m = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        match p {
            Some(p) => m.insert(id.to_owned(), p),
            None => m.remove(id),
        };
    }

    /// `receiving.has(id)`.
    pub fn is_receiving(&self, id: &str) -> bool {
        self.receiving.lock().unwrap_or_else(|e| e.into_inner()).contains(id)
    }

    /// `receiving.add(id)`; `false` als er al een stuk binnenkomt.
    pub fn start_receiving(&self, id: &str) -> bool {
        self.receiving.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_owned())
    }

    pub fn stop_receiving(&self, id: &str) {
        self.receiving.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }
}

/// `canConvert()`.
pub fn can_convert() -> bool {
    crate::media_privacy::ffmpeg_bin().is_some()
}

fn now_iso() -> String {
    js::iso(jiff::Timestamp::now()).unwrap_or_default()
}

// ── ffmpeg ────────────────────────────────────────────────────────

static OUT_TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"out_time_us=(\d+)").unwrap());

/// `run(bin, args, { onTime, okCodes })`: draait ffmpeg met lage voorrang;
/// geeft stderr terug. Hangt hij vijf minuten zonder vooruitgang, dan gaat hij
/// dood. Stopt de server, dan stopt ffmpeg mee.
async fn run(bin: &Path, args: &[String], on_time: Option<&(dyn Fn(f64) + Sync)>, ok_codes: &[i32]) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.arg("-hide_banner").arg("-nostdin").args(args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // SAFETY: alleen twee systeemaanroepen tussen fork en exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            #[cfg(target_os = "linux")]
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("geen stdout")?;
    let mut stderr = child.stderr.take().ok_or("geen stderr")?;
    let log_task = tokio::spawn(async move {
        let mut log: Vec<u8> = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            log.extend_from_slice(&buf[..n]);
            if log.len() > STDERR_KEEP {
                log.drain(..log.len() - STDERR_KEEP);
            }
        }
        String::from_utf8_lossy(&log).into_owned()
    });
    let mut last = 0u64;
    let mut deadline = tokio::time::Instant::now() + STALLED;
    let mut buf = [0u8; 4096];
    let mut out_open = true;
    let status = loop {
        tokio::select! {
            r = stdout.read(&mut buf), if out_open => match r {
                Ok(0) | Err(_) => out_open = false,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    let us = OUT_TIME.captures_iter(&text).last().and_then(|c| c[1].parse::<u64>().ok());
                    if let Some(us) = us.filter(|&us| us > last) {
                        last = us;
                        deadline = tokio::time::Instant::now() + STALLED;
                        if let Some(f) = on_time {
                            f(us as f64 / 1e6);
                        }
                    }
                }
            },
            s = child.wait() => break s.map_err(|e| e.to_string())?,
            () = tokio::time::sleep_until(deadline) => {
                let _ = child.start_kill();
                deadline = tokio::time::Instant::now() + Duration::from_secs(3600);
            }
        }
    };
    let log = log_task.await.unwrap_or_default();
    match status.code() {
        Some(code) if ok_codes.contains(&code) => Ok(log),
        code => {
            let last_line = js::trim(&log).rsplit('\n').next().unwrap_or("").to_owned();
            Err(format!("ffmpeg {}: {last_line}", code.map_or_else(|| "null".to_owned(), |c| c.to_string())))
        }
    }
}

/// Wat `ffmpeg -i` over een bestand vertelt.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub width: i64,
    pub height: i64,
    pub square: bool,
    pub duration: Option<f64>,
    pub codec: String,
    pub pixels: String,
    pub hdr: bool,
    pub fps: Option<f64>,
    pub kbps: Option<f64>,
    pub audio: Option<String>,
}

macro_rules! re {
    ($s:expr) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*R
    }};
}

/// Het lezen van `probe(bin, file)`: ffprobe wordt niet meegeleverd, en
/// `ffmpeg -i` vertelt genoeg.
pub fn parse_probe(log: &str) -> Option<Probe> {
    let video = log.split('\n').find(|l| re!(r"Stream #0:\d+.*: Video: ").is_match(l) && !l.contains("attached pic"));
    let size = re!(r"(?-u:, (\d{2,5})x(\d{2,5})\b)").captures(video.unwrap_or(""))?;
    let video = video?;
    let time = re!(r"Duration: (\d+):(\d\d):(\d\d(?:\.\d+)?)").captures(log);
    let sar = re!(r"\[SAR (\d+):(\d+) ").captures(video);
    let (mut w, mut h) = (js::to_number(&size[1]), js::to_number(&size[2]));
    if let Some(s) = &sar
        && s[1] != s[2]
    {
        w = js::math_round(w * js::to_number(&s[1]) / js::to_number(&s[2]));
    }
    if re!(r"rotation of -?(?:90|270)\.").is_match(log) {
        std::mem::swap(&mut w, &mut h);
    }
    let positive = |m: Option<regex::Captures<'_>>| m.map(|c| js::to_number(&c[1])).filter(|n| *n != 0.0 && !n.is_nan());
    Some(Probe {
        width: w as i64,
        height: h as i64,
        square: sar.as_ref().is_none_or(|s| s[1] == s[2]),
        duration: time.map(|t| js::to_number(&t[1]) * 3600.0 + js::to_number(&t[2]) * 60.0 + js::to_number(&t[3])),
        codec: re!(r"(?-u:Video: (\w+))").captures(video).map(|c| c[1].to_owned()).unwrap_or_default(),
        pixels: re!(r"(?-u:, (yuv\w+|\w+p\d*le)\b)").captures(video).map(|c| c[1].to_owned()).unwrap_or_default(),
        hdr: re!(r"arib-std-b67|smpte2084").is_match(video),
        fps: positive(re!(r"([\d.]+) fps").captures(video)),
        kbps: positive(re!(r"bitrate: (\d+) kb/s").captures(log)),
        audio: re!(r"Stream #0:\d+.*: Audio: ((?-u:\w)+)").captures(log).map(|c| c[1].to_owned()),
    })
}

async fn probe(bin: &Path, file: &Path) -> Result<Option<Probe>, String> {
    let log = run(bin, &["-i".into(), file.to_string_lossy().into_owned()], None, &[0, 1]).await?;
    Ok(parse_probe(&log))
}

/// `plays(info)`: speelt dit al overal?
fn plays(i: &Probe) -> bool {
    i.codec == "h264"
        && re!(r"^yuvj?420p$").is_match(&i.pixels)
        && !i.hdr
        && i.square
        && i.width.max(i.height) <= BOX
        && i.width.min(i.height) <= 1080
        && i.fps.unwrap_or(0.0) <= 61.0
        && i.kbps.is_some_and(|k| k <= MAX_KBPS)
}

/// `os.cpus().length`.
fn cpus() -> i64 {
    // SAFETY: sysconf leest alleen.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    if n > 0 { n as i64 } else { 1 }
}

/// `outputArgs(info)`.
pub fn output_args(info: &Probe, cpus: i64) -> Vec<String> {
    let audio: Vec<&str> = if info.audio.as_deref() == Some("aac") { vec!["-c:a", "copy"] } else { vec!["-c:a", "aac", "-b:a", "160k", "-ac", "2"] };
    let mut out: Vec<String> = Vec::new();
    if plays(info) {
        out.extend(["-c:v", "copy"].map(str::to_owned));
        out.extend(audio.into_iter().map(str::to_owned));
        return out;
    }
    // HDR zonder deze stap wordt grauw: de helderheid moet terug naar wat een gewoon scherm kan.
    let tone = if info.hdr { "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv," } else { "" };
    let square = if info.square { "" } else { "scale=w='trunc(iw*sar/2)*2':h=ih,setsar=1," };
    out.push("-vf".into());
    out.push(format!(
        "{square}{tone}scale=w='min({BOX},iw)':h='min({BOX},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p"
    ));
    out.extend(
        ["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-maxrate", "6M", "-bufsize", "12M", "-profile:v", "high", "-g", "120", "-fpsmax", "60", "-threads"]
            .map(str::to_owned),
    );
    out.push((cpus - 1).max(1).to_string());
    out.extend(audio.into_iter().map(str::to_owned));
    out
}

struct Converted {
    size: u64,
    duration: Option<f64>,
    width: i64,
    height: i64,
}

async fn convert(cfg: &Config, queue: &VideoQueue, id: &str) -> Result<Converted, String> {
    let bin = crate::media_privacy::ffmpeg_bin().ok_or("ffmpeg ontbreekt")?;
    let input = upload_path(cfg, id);
    let root = video_root(cfg);
    let pid = std::process::id();
    let tmp = root.join(format!("{id}.{pid}.tmp.mp4"));
    let res = async {
        let info = probe(bin, &input).await?.ok_or("geen beeld in dit bestand")?;
        let mut args: Vec<String> = ["-loglevel", "error", "-y", "-progress", "pipe:1", "-i"].map(str::to_owned).to_vec();
        args.push(input.to_string_lossy().into_owned());
        args.extend(["-map", "0:v:0", "-map", "0:a:0?", "-dn", "-sn"].map(str::to_owned));
        args.extend(output_args(&info, cpus()));
        args.extend(["-map_metadata", "-1", "-map_chapters", "-1", "-fflags", "+bitexact", "-movflags", "+faststart"].map(str::to_owned));
        args.push(tmp.to_string_lossy().into_owned());
        let on_time = |s: f64| {
            if let Some(d) = info.duration.filter(|d| *d != 0.0) {
                queue.set_progress(id, Some((s / d).min(0.99)));
            }
        };
        run(bin, &args, Some(&on_time), &[0]).await?;
        let out = probe(bin, &tmp).await?.ok_or("er kwam geen beeld uit")?;
        let poster = root.join(format!("{id}.{pid}.tmp.jpg"));
        let at = js::number_to_string((out.duration.unwrap_or(0.0) / 2.0).min(1.0));
        let poster_args: Vec<String> = vec![
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
            "-ss".into(),
            at,
            "-i".into(),
            tmp.to_string_lossy().into_owned(),
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            "scale='min(1280,iw)':-2".into(),
            "-q:v".into(),
            "4".into(),
            poster.to_string_lossy().into_owned(),
        ];
        let made = match run(bin, &poster_args, None, &[0]).await {
            Ok(_) => std::fs::rename(&poster, poster_path(cfg, id)).map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        if let Err(e) = made {
            tracing::warn!("[video] geen poster voor {id}: {e}");
            let _ = std::fs::remove_file(&poster);
        }
        std::fs::rename(&tmp, video_path(cfg, id)).map_err(|e| e.to_string())?;
        let size = std::fs::metadata(video_path(cfg, id)).map_err(|e| e.to_string())?.len();
        Ok(Converted { size, duration: out.duration, width: out.width, height: out.height })
    }
    .await;
    let _ = std::fs::remove_file(&tmp);
    queue.set_progress(id, None);
    res
}

// ── De wachtrij ───────────────────────────────────────────────────

fn configured_base(cfg: &Config) -> String {
    cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned()
}

/// `release(id)`: wat op de video wachtte gaat nu live; een post die al live
/// was krijgt een Update.
async fn release(state: &AppState, id: &str) -> Result<(), crate::db::DbError> {
    let id_c = id.to_owned();
    let (created, updated) = state
        .db
        .run(move |conn| {
            let live: Vec<(String, String)> = posts_with(conn, &id_c)?
                .into_iter()
                .filter(|p| p.get("status").and_then(|s| s.as_str()) == Some("published"))
                .map(|p| (js::to_js_string(&p["id"]), js::to_js_string(&p["site_id"])))
                .collect();
            let created = crate::scheduler::flip_scheduled_posts(conn);
            let mut updated = Vec::new();
            for (post_id, site_id) in live {
                conn.execute("UPDATE posts SET updated_at = ? WHERE id = ?", params![now_iso(), post_id])?;
                let slug: Option<String> = conn.query_row("SELECT slug FROM sites WHERE id = ?", [&site_id], |r| r.get(0)).optional()?;
                if let Some(slug) = slug {
                    updated.push((post_id, slug));
                }
            }
            Ok((created, updated))
        })
        .await?;
    let base = configured_base(&state.cfg);
    if base.is_empty() {
        return Ok(());
    }
    for (post_id, slug) in created {
        let (st, b) = (state.clone(), base.clone());
        tokio::spawn(async move { crate::ap::publish::deliver_create(&st, &b, &slug, &post_id).await });
    }
    for (post_id, slug) in updated {
        let (st, b) = (state.clone(), base.clone());
        tokio::spawn(async move { crate::ap::publish::deliver_update(&st, &b, &slug, &post_id).await });
    }
    Ok(())
}

/// `fail(id, error)`: zonder zijn video gaat de post niet vanzelf live; de
/// maker beslist.
async fn fail(state: &AppState, id: &str, error: &str) {
    tracing::warn!("[video] omzetten mislukt {id}: {error}");
    let (id, cfg) = (id.to_owned(), state.cfg.clone());
    let _ = state
        .db
        .run(move |conn| {
            conn.execute("UPDATE videos SET status = 'failed', updated_at = ? WHERE id = ?", params![now_iso(), id])?;
            let _ = std::fs::remove_file(upload_path(&cfg, &id));
            for p in posts_with(conn, &id)? {
                if p.get("status").and_then(|s| s.as_str()) == Some("scheduled") {
                    conn.execute("UPDATE posts SET status = 'draft', publish_at = NULL WHERE id = ?", [js::to_js_string(&p["id"])])?;
                }
            }
            Ok(())
        })
        .await;
}

async fn exists(state: &AppState, id: &str) -> bool {
    let id = id.to_owned();
    state.db.run(move |conn| get_video(conn, &id)).await.ok().flatten().is_some()
}

/// Zet de vlag terug, ook als het werk halverwege stopt.
struct Working<'a>(&'a AtomicBool);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// `workQueue()`: werkt de wachtrij af. Nog een keer aanroepen mag altijd.
pub async fn work_queue(state: AppState) {
    let queue = state.video_queue.clone();
    if queue.working.swap(true, Ordering::SeqCst) {
        return;
    }
    let _working = Working(&queue.working);
    loop {
        let next = state
            .db
            .run(|conn| {
                conn.query_row("SELECT id, attempts FROM videos WHERE status = 'queued' ORDER BY created_at, rowid LIMIT 1", [], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })
                .optional()
            })
            .await;
        let Ok(Some((id, attempts))) = next else { return };
        if attempts >= MAX_ATTEMPTS {
            fail(&state, &id, &format!("na {attempts} pogingen nog niet gelukt")).await;
            continue;
        }
        let id_c = id.clone();
        let _ = state
            .db
            .run(move |conn| {
                conn.execute("UPDATE videos SET status = 'converting', attempts = attempts + 1, updated_at = ? WHERE id = ?", params![now_iso(), id_c])
            })
            .await;
        match convert(&state.cfg, &queue, &id).await {
            Ok(out) => {
                let (id_c, cfg) = (id.clone(), state.cfg.clone());
                let gone = state
                    .db
                    .run(move |conn| {
                        if get_video(conn, &id_c)?.is_none() {
                            // Intussen weggegooid.
                            remove_video(conn, &cfg, &id_c)?;
                            return Ok(true);
                        }
                        conn.execute(
                            "UPDATE videos SET status = 'ready', size = ?, duration = ?, width = ?, height = ?, updated_at = ? WHERE id = ?",
                            params![out.size as i64, out.duration, out.width, out.height, now_iso(), id_c],
                        )?;
                        let _ = std::fs::remove_file(upload_path(&cfg, &id_c));
                        Ok(false)
                    })
                    .await;
                if gone.is_ok_and(|g| !g)
                    && let Err(e) = release(&state, &id).await
                {
                    tracing::error!("[video] klaar, maar de post ging niet live: {e}");
                }
            }
            Err(e) => {
                if exists(&state, &id).await {
                    fail(&state, &id, &e).await;
                }
            }
        }
    }
}

/// `dropAbandoned(now)`: een upload waar een dag niets meer bij kwam.
pub fn drop_abandoned(conn: &rusqlite::Connection, cfg: &Config, now_ms: i64) -> rusqlite::Result<()> {
    let before = jiff::Timestamp::from_millisecond(now_ms - ABANDONED_MS).ok().and_then(js::iso).unwrap_or_default();
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM videos WHERE status = 'uploading' AND updated_at < ?")?
        .query_map([before], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in ids {
        remove_video(conn, cfg, &id)?;
    }
    Ok(())
}

/// `startVideoQueue()`: wat bij een herstart halverwege was begint opnieuw,
/// halve bestanden gaan weg, en elk uur verdwijnt wat niemand afmaakte.
pub fn start_video_queue(state: AppState) {
    tokio::spawn(async move {
        let cfg = state.cfg.clone();
        let _ = state
            .db
            .run(move |conn| {
                conn.execute("UPDATE videos SET status = 'queued' WHERE status = 'converting'", [])?;
                if let Ok(dir) = std::fs::read_dir(video_root(&cfg)) {
                    for f in dir.flatten() {
                        let name = f.file_name().to_string_lossy().into_owned();
                        if name.ends_with(".tmp.mp4") || name.ends_with(".tmp.jpg") {
                            let _ = std::fs::remove_file(f.path());
                        }
                    }
                }
                drop_abandoned(conn, &cfg, jiff::Timestamp::now().as_millisecond())
            })
            .await;
        let st = state.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(60 * 60));
            iv.tick().await;
            loop {
                iv.tick().await;
                let cfg = st.cfg.clone();
                let _ = st.db.run(move |conn| drop_abandoned(conn, &cfg, jiff::Timestamp::now().as_millisecond())).await;
            }
        });
        work_queue(state).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HDR: &str = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'telefoon.mov':
  Duration: 00:00:03.00, start: 0.000000, bitrate: 25000 kb/s
  Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67), 2560x1440 [SAR 1:1 DAR 16:9], 24000 kb/s, 30 fps, 30 tbr, 15360 tbn (default)
  Stream #0:1[0x2](und): Audio: pcm_s16le (sowt / 0x74776F73), 44100 Hz, mono, s16, 705 kb/s (default)
At least one output file must be specified";

    const STAAND: &str = "  Duration: 00:00:04.02, start: 0.000000, bitrate: 120 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(progressive), 640x360 [SAR 1:1 DAR 16:9], 80 kb/s, 30 fps, 30 tbr, 15360 tbn (default)
      Side data:
        displaymatrix: rotation of -90.00 degrees
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, mono, fltp, 69 kb/s (default)";

    #[test]
    fn wat_ffmpeg_over_een_bestand_vertelt() {
        let p = parse_probe(HDR).unwrap();
        assert_eq!((p.width, p.height, p.square, p.hdr), (2560, 1440, true, true));
        assert_eq!((p.codec.as_str(), p.pixels.as_str(), p.audio.as_deref()), ("hevc", "yuv420p10le", Some("pcm_s16le")));
        assert_eq!((p.duration, p.fps, p.kbps), (Some(3.0), Some(30.0), Some(25000.0)));
        assert!(!plays(&p));
        let args = output_args(&p, 4);
        assert!(args[1].starts_with("zscale=t=linear") && args.contains(&"libx264".to_owned()));
        assert_eq!(args[args.len() - 8..].join(" "), "-threads 3 -c:a aac -b:a 160k -ac 2");

        let s = parse_probe(STAAND).unwrap();
        assert_eq!((s.width, s.height, s.duration), (360, 640, Some(4.02)));
        assert!(plays(&s), "al goed: overzetten zonder coderen");
        assert_eq!(output_args(&s, 1), ["-c:v", "copy", "-c:a", "copy"]);

        let scheef = parse_probe("Stream #0:0: Video: h264, yuv420p, 720x576 [SAR 16:15 DAR 4:3], 25 fps").unwrap();
        assert_eq!((scheef.width, scheef.square, scheef.duration, scheef.kbps), (768, false, None, None));
        assert!(output_args(&scheef, 1)[1].starts_with("scale=w='trunc(iw*sar/2)*2'"));
        assert_eq!(parse_probe("Stream #0:0: Video: mjpeg, yuvj420p, 300x300 (attached pic)\nStream #0:1: Audio: mp3"), None);
    }
}
