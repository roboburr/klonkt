//! Lokale AV1-afgeleiden van eigen video-uploads. Een kleine wachtrij op schijf
//! overleeft een herstart. Een gedeeld slot beperkt ffmpeg tot één taak per
//! servergebruiker, ook als meerdere Klonkt-instanties tegelijk draaien.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::config::Config;

const PRIVATE_DIR: &str = ".klonkt-av1";
const ENCODER_PROFILE: &str = "av1-mp4-720p-900k-aac128k-v1";
const ENCODE_TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60);
const PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MAX_MARKER_BYTES: usize = 8192;

#[derive(Debug)]
struct Source {
    root: PathBuf,
    path: PathBuf,
    relative: PathBuf,
    size: u64,
    key: String,
}

fn public_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(name) if !name.as_encoded_bytes().starts_with(b".")))
}

/// Canonieke bron onder de eigen mediamap; geen verborgen bestanden, externe
/// symlinks of andere soorten media. Metadata maakt oude afgeleiden ongeldig.
fn source_identity(media_root: &Path, source: &Path) -> Option<Source> {
    let root = fs::canonicalize(media_root).ok()?;
    let path = fs::canonicalize(source).ok()?;
    let relative = path.strip_prefix(&root).ok()?.to_path_buf();
    if !public_relative(&relative) || relative.to_str().is_none() {
        return None;
    }
    let extension = relative.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(extension.as_str(), "mp4" | "mov" | "webm" | "m4v" | "mkv" | "avi" | "ogv" | "mpeg" | "mpg" | "3gp" | "3g2" | "ts") {
        return None;
    }
    let metadata = fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let mut hash = Sha256::new();
    hash.update(ENCODER_PROFILE.as_bytes());
    hash.update([0]);
    hash.update(relative.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(metadata.len().to_le_bytes());
    hash.update(modified.as_secs().to_le_bytes());
    hash.update(modified.subsec_nanos().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(metadata.dev().to_le_bytes());
        hash.update(metadata.ino().to_le_bytes());
        hash.update(metadata.ctime().to_le_bytes());
        hash.update(metadata.ctime_nsec().to_le_bytes());
    }
    let key = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Some(Source { root, path, relative, size: metadata.len(), key })
}

/// Een bestaande echte map of een nog niet aangemaakte map. Symlinks naar
/// vreemde mappen zijn hier niet toegestaan.
fn directory_or_absent(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidData, "geen echte mediamap")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn ensure_private_dir(path: &Path) -> io::Result<()> {
    if directory_or_absent(path)? {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && directory_or_absent(path)? => Ok(()),
        Err(e) => Err(e),
    }
}

fn existing_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn variant_file(source: &Source) -> PathBuf {
    source.root.join(PRIVATE_DIR).join("variants").join(format!("{}.mp4", source.key))
}

/// Berekent het pad naar een AV1-afgeleide van deze versie van het bronbestand.
/// Het pad kan nog ontbreken; de aanroeper controleert dat de afgeleide bestaat.
/// Een onveilige of ongeldige bestaande afgeleide wordt nooit teruggegeven.
pub fn variant_path(media_root: &Path, source: &Path) -> Option<PathBuf> {
    let src = source_identity(media_root, source)?;
    let private = src.root.join(PRIVATE_DIR);
    directory_or_absent(&private).ok()?;
    directory_or_absent(&private.join("variants")).ok()?;
    let path = variant_file(&src);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && metadata.len() > 0 && metadata.len() < src.size => Some(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(path),
        _ => None,
    }
}

/// Tijdelijke bestanden worden ook op fout en annuleringspaden opgeruimd.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = Temporary(path.with_file_name(format!(".{}.tmp", crate::random::hex::<12>())));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp.0)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    drop(file);
    fs::rename(&temp.0, path)
}

fn enqueue_sync(media_root: &Path, source: &Path) -> io::Result<()> {
    let Some(src) = source_identity(media_root, source) else { return Ok(()) };
    let private = src.root.join(PRIVATE_DIR);
    ensure_private_dir(&private)?;
    let queue = private.join("queue");
    let variants = private.join("variants");
    ensure_private_dir(&queue)?;
    ensure_private_dir(&variants)?;
    let marker_name = format!("{}.json", src.key);
    let marker = queue.join(&marker_name);
    // Een afgehandelde taak (ook als de originele video al kleiner was) wordt
    // niet keer op keer opnieuw opgebouwd.
    if existing_regular(&variants.join(&marker_name)) || existing_regular(&marker) {
        return Ok(());
    }
    let relative = src.relative.to_str().expect("bronpad gecontroleerd");
    let bytes = serde_json::to_vec(relative).map_err(io::Error::other)?;
    if bytes.len() > MAX_MARKER_BYTES {
        return Ok(());
    }
    atomic_write(&marker, &bytes)
}

/// Zet een eigen lokale video na upload in de duurzame wachtrij. De HTTP-route
/// wacht dus nooit op ffmpeg en kan de originele video direct beschikbaar stellen.
pub async fn enqueue(cfg: &Config, source: &Path) {
    let root = cfg.media_path.clone();
    let source = source.to_path_buf();
    match tokio::task::spawn_blocking(move || enqueue_sync(&root, &source)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!("[av1] wachtrij: {e}"),
        Err(e) => tracing::warn!("[av1] wachtrijtaak: {e}"),
    }
}

fn host_lock_path() -> Option<PathBuf> {
    let path = if let Some(path) = std::env::var_os("KLONKT_VIDEO_ENCODE_LOCK").filter(|p| !p.is_empty()) {
        PathBuf::from(path)
    } else {
        let cache = std::env::var_os("XDG_CACHE_HOME").filter(|p| !p.is_empty()).map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
        cache.join("klonkt/video-encode.lock")
    };
    // Een relatief lockbestand zou per werkmap, in plaats van per hostgebruiker, gelden.
    path.is_absolute().then_some(path)
}

#[cfg(unix)]
fn try_host_lock(path: &Path) -> io::Result<Option<File>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    fs::create_dir_all(path.parent().ok_or_else(|| io::Error::other("ongeldig lockpad"))?)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("AV1-slot is geen regulier bestand"));
    }
    // SAFETY: de fd behoort toe aan `file` en blijft geldig tot de File wordt
    // gedropt. flock houdt het slot over alle processen met dit pad vast.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Ok(None)
    } else {
        Err(err)
    }
}

#[cfg(not(unix))]
fn try_host_lock(_path: &Path) -> io::Result<Option<File>> {
    // Zonder procesoverschrijdend slot geen achtergrondencode starten.
    Ok(None)
}

fn hex_name(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn marker_key(path: &Path) -> Option<&str> {
    let key = path.file_stem()?.to_str()?;
    if path.extension() == Some(OsStr::new("json")) && hex_name(key, 64)
    {
        Some(key)
    } else {
        None
    }
}

fn marker_source(root: &Path, marker: &Path) -> Option<Source> {
    let key = marker_key(marker)?;
    if !existing_regular(marker) {
        return None;
    }
    let mut raw = Vec::new();
    File::open(marker).ok()?.take((MAX_MARKER_BYTES + 1) as u64).read_to_end(&mut raw).ok()?;
    if raw.len() > MAX_MARKER_BYTES {
        return None;
    }
    let relative: String = serde_json::from_slice(&raw).ok()?;
    let relative = Path::new(&relative);
    if !public_relative(relative) {
        return None;
    }
    let src = source_identity(root, &root.join(relative))?;
    (src.key == key && src.relative == relative).then_some(src)
}

/// Behoud voltooide markers om verouderde afgeleiden van gewiste/vervangen
/// video's op te ruimen, zonder elke achtergrondtik de hele map te scannen.
fn prune_stale(root: &Path, variants: &Path) {
    let stamp = variants.join(".last-prune");
    if existing_regular(&stamp)
        && fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age < PRUNE_INTERVAL)
    {
        return;
    }
    let Ok(entries) = fs::read_dir(variants) else { return };
    for entry in entries.flatten() {
        let marker = entry.path();
        // Een afgebroken proces kan zijn tijdelijke video op schijf hebben
        // achtergelaten. Het serverbrede slot is vast en er loopt geen andere encode.
        if let Some((key, nonce)) = marker.file_name().and_then(OsStr::to_str)
            .and_then(|name| name.strip_prefix('.')).and_then(|name| name.strip_suffix(".tmp.mp4"))
            .and_then(|name| name.split_once('.'))
            && hex_name(key, 64) && hex_name(nonce, 24)
        {
            let _ = fs::remove_file(marker);
            continue;
        }
        let Some(key) = marker_key(&marker) else { continue };
        if marker_source(root, &marker).is_none() {
            let video = variants.join(format!("{key}.mp4"));
            // Verwijder alleen ons eigen afgeleide bestand en bewaar bij een
            // mislukte verwijdering de marker zodat een latere tik het kan herstellen.
            match fs::remove_file(video) {
                Ok(()) => { let _ = fs::remove_file(marker); }
                Err(e) if e.kind() == io::ErrorKind::NotFound => { let _ = fs::remove_file(marker); }
                Err(_) => {}
            }
        }
    }
    let _ = atomic_write(&stamp, b"");
}

struct Job {
    _lock: File,
    source: Source,
    marker: PathBuf,
    variants: PathBuf,
}

fn next_job(media_root: &Path, lock_path: &Path) -> io::Result<Option<Job>> {
    let root = fs::canonicalize(media_root)?;
    let private = root.join(PRIVATE_DIR);
    let queue = private.join("queue");
    let variants = private.join("variants");
    if !directory_or_absent(&private)? || !directory_or_absent(&queue)? || !directory_or_absent(&variants)? {
        return Ok(None);
    }
    let Some(lock) = try_host_lock(lock_path)? else { return Ok(None) };
    for entry in fs::read_dir(&queue)?.flatten() {
        let marker = entry.path();
        let Some(key) = marker_key(&marker) else { continue };
        let Some(src) = marker_source(&root, &marker) else {
            let _ = fs::remove_file(variants.join(format!("{key}.mp4")));
            let _ = fs::remove_file(marker);
            continue;
        };
        let done = variants.join(format!("{key}.json"));
        if existing_regular(&done) {
            let _ = fs::remove_file(marker);
            continue;
        }
        // Een herstart tussen publicatie en afronding van de marker hoeft de
        // video niet opnieuw te encoderen.
        if let Some(path) = variant_path(&root, &src.path)
            && path.is_file()
        {
            let _ = fs::rename(marker, done);
            continue;
        }
        return Ok(Some(Job { _lock: lock, source: src, marker, variants }));
    }
    prune_stale(&root, &variants);
    Ok(None)
}

fn ffmpeg_path() -> Option<PathBuf> {
    // De installatie op de server is onafhankelijk van de oude Node-modules.
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths)
        .map(|dir| dir.join("ffmpeg")).find(|path| path.is_file()))
}

/// Eén keer per proces de encoder controleren. Een installatie zonder
/// libsvtav1 laat de taken staan tot na installatie en herstart.
async fn encoder_path() -> Option<PathBuf> {
    use tokio::io::AsyncReadExt;
    use tokio::sync::OnceCell;
    const MAX_ENCODER_LIST: u64 = 256 * 1024;
    static ENCODER: OnceCell<Option<PathBuf>> = OnceCell::const_new();
    ENCODER.get_or_init(|| async {
        let found = tokio::time::timeout(Duration::from_secs(10), async {
            let path = ffmpeg_path()?;
            let mut child = Command::new(&path).args(["-hide_banner", "-encoders"])
                .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn().ok()?;
            let mut encoders = Vec::new();
            child.stdout.take()?.take(MAX_ENCODER_LIST + 1).read_to_end(&mut encoders).await.ok()?;
            if encoders.len() as u64 > MAX_ENCODER_LIST || !child.wait().await.ok()?.success() {
                return None;
            }
            String::from_utf8_lossy(&encoders).lines().any(|line| {
                let mut columns = line.split_whitespace();
                columns.next().is_some_and(|flags| flags.starts_with('V')) && columns.next() == Some("libsvtav1")
            }).then_some(path)
        }).await.ok().flatten();
        if found.is_none() {
            tracing::warn!("[av1] ffmpeg met libsvtav1 ontbreekt; taken blijven in de wachtrij");
        }
        found
    }).await.clone()
}

#[cfg(target_os = "linux")]
fn restrict_child_cpu(cmd: &mut Command) -> io::Result<()> {
    let mut allowed: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    // SAFETY: allowed is een geldige, schrijfbare cpu_set_t van de meegegeven grootte.
    if unsafe { libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut allowed) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: de indices blijven binnen CPU_SETSIZE.
    let cpu = (0..libc::CPU_SETSIZE as usize).find(|cpu| unsafe { libc::CPU_ISSET(*cpu, &allowed) })
        .ok_or_else(|| io::Error::other("geen beschikbare CPU"))?;
    let mut only_one: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    // SAFETY: de set is geldig en cpu valt binnen CPU_SETSIZE.
    unsafe { libc::CPU_SET(cpu, &mut only_one) };
    // SAFETY: voor exec gebruikt de child alleen de scheduler-syscall en errno.
    // De lagere prioriteit is best-effort.
    unsafe {
        cmd.pre_exec(move || {
            if libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &only_one) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::nice(10);
            Ok(())
        });
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn restrict_child_cpu(_cmd: &mut Command) -> io::Result<()> {
    Ok(())
}

async fn encode(source: &Path, target: &Path, ffmpeg: &Path) -> io::Result<()> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-threads", "1",
        "-filter_threads", "1", "-filter_complex_threads", "1", "-protocol_whitelist", "file,pipe",
        "-format_whitelist", "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,ogg,mpeg,mpegts", "-i",
    ]).arg(source).args([
        "-map", "0:V:0", "-map", "0:a:0?", "-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1",
        "-vf", "scale=w='min(iw,if(gte(iw,ih),1280,720))':h='min(ih,if(gte(iw,ih),720,1280))':force_original_aspect_ratio=decrease:force_divisible_by=2",
        "-c:v", "libsvtav1", "-preset", "8", "-threads", "1", "-svtav1-params", "lp=1", "-b:v", "900k", "-pix_fmt", "yuv420p",
        "-tag:v", "av01", "-c:a", "aac", "-b:a", "128k", "-ac", "2", "-movflags", "+faststart", "-f", "mp4",
    ]).arg(target).stdout(Stdio::null()).stderr(Stdio::null()).stdin(Stdio::null()).kill_on_drop(true);
    restrict_child_cpu(&mut cmd)?;
    let mut child = cmd.spawn()?;
    match tokio::time::timeout(ENCODE_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(io::Error::other(format!("ffmpeg gestopt: {status}"))),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            // Wacht ook op het beëindigen van de encoder voordat het hostslot vrijkomt.
            let _ = child.kill().await;
            Err(io::Error::new(io::ErrorKind::TimedOut, "ffmpeg time-out"))
        }
    }
}

async fn process_one_locked(media_root: PathBuf, lock_path: PathBuf, ffmpeg: PathBuf) {
    let job = match tokio::task::spawn_blocking(move || next_job(&media_root, &lock_path)).await {
        Ok(Ok(Some(job))) => job,
        Ok(Ok(None)) => return,
        Ok(Err(e)) => return tracing::warn!("[av1] achtergrondwachtrij: {e}"),
        Err(e) => return tracing::warn!("[av1] achtergrondtaak: {e}"),
    };
    let src = &job.source;
    let temp = Temporary(job.variants.join(format!(".{}.{}.tmp.mp4", src.key, crate::random::hex::<12>())));
    let final_path = variant_file(src);
    match encode(&src.path, &temp.0, &ffmpeg).await {
        Ok(()) => {
            // Publiceer alleen een kleinere complete afgeleide van dezelfde versie.
            if source_identity(&src.root, &src.path).is_some_and(|current| current.key == src.key)
                && fs::symlink_metadata(&temp.0).is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() < src.size)
            {
                if let Err(e) = fs::rename(&temp.0, &final_path) {
                    tracing::warn!("[av1] publicatie: {e}");
                }
            }
        }
        Err(e) => tracing::warn!("[av1] origineel blijft beschikbaar: {e}"),
    }
    // Beide uitkomsten zijn afgerond: ook een al kleine originele video of een
    // mislukte encode mag niet bij elke volgende achtergrondtik opnieuw starten.
    if let Err(e) = fs::rename(&job.marker, job.variants.join(format!("{}.json", src.key))) {
        tracing::warn!("[av1] taak afronden: {e}");
        let _ = fs::remove_file(&job.marker);
    }
}

/// Verwerk hooguit één wachtende lokale upload. Bij een bezet serverbreed
/// slot blijft de taak staan en probeert een volgende achtergrondtik opnieuw.
pub async fn process_one(cfg: &Config) {
    // De installatie hoeft geen encodercontrole zolang geen eigen video is
    // geüpload.
    if !cfg.media_path.join(PRIVATE_DIR).is_dir() {
        return;
    }
    let (Some(lock), Some(ffmpeg)) = (host_lock_path(), encoder_path().await) else { return };
    process_one_locked(cfg.media_path.clone(), lock, ffmpeg).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("klonkt-av1-test-{}", crate::random::hex::<12>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn versiepad_blijft_onder_mediamap_en_verandert_met_bron() {
        let root = Scratch::new();
        let other = Scratch::new();
        let video = root.0.join("upload.mp4");
        fs::write(&video, b"0123456789").unwrap();
        let variant = variant_path(&root.0, &video).unwrap();
        assert!(variant.starts_with(root.0.join(PRIVATE_DIR).join("variants")));
        fs::create_dir_all(variant.parent().unwrap()).unwrap();
        fs::write(&variant, b"123").unwrap();
        assert_eq!(variant_path(&root.0, &video).unwrap(), variant);
        fs::write(&video, b"0123456789more").unwrap();
        assert_ne!(variant_path(&root.0, &video).unwrap(), variant);
        let external = other.0.join("video.mp4");
        fs::write(&external, b"0123").unwrap();
        assert!(variant_path(&root.0, &external).is_none());
        #[cfg(unix)]
        {
            let link = root.0.join("symlink.mp4");
            std::os::unix::fs::symlink(&external, &link).unwrap();
            assert!(variant_path(&root.0, &link).is_none());
        }
    }

    #[test]
    fn wachtrij_is_duurzaam_en_slaat_gewiste_bron_over() {
        let root = Scratch::new();
        let video = root.0.join("upload.mp4");
        let lock = root.0.join("encode.lock");
        fs::write(&video, b"een video").unwrap();
        enqueue_sync(&root.0, &video).unwrap();
        enqueue_sync(&root.0, &video).unwrap();
        let queue = root.0.join(PRIVATE_DIR).join("queue");
        assert_eq!(fs::read_dir(&queue).unwrap().count(), 1);
        let first = try_host_lock(&lock).unwrap().unwrap();
        assert!(try_host_lock(&lock).unwrap().is_none());
        drop(first);
        fs::remove_file(video).unwrap();
        assert!(next_job(&root.0, &lock).unwrap().is_none());
        assert_eq!(fs::read_dir(&queue).unwrap().count(), 0);
    }

    #[test]
    fn ruimt_ook_afgeleiden_van_gewiste_uploads_op() {
        let root = Scratch::new();
        let video = root.0.join("upload.mp4");
        let lock = root.0.join("encode.lock");
        fs::write(&video, b"0123456789").unwrap();
        enqueue_sync(&root.0, &video).unwrap();
        let variant = variant_path(&root.0, &video).unwrap();
        let variants = variant.parent().unwrap();
        let terminal = variants.join(format!("{}.json", source_identity(&root.0, &video).unwrap().key));
        fs::write(&variant, b"123").unwrap();
        // Een eerder gepubliceerde video wordt na herstart alleen afgehandeld,
        // zonder nog een encode te starten.
        assert!(next_job(&root.0, &lock).unwrap().is_none());
        assert!(terminal.is_file());
        fs::remove_file(&video).unwrap();
        fs::remove_file(variants.join(".last-prune")).unwrap();
        prune_stale(&root.0, variants);
        assert!(!variant.exists() && !terminal.exists());
    }

    #[tokio::test]
    #[ignore = "vereist ffmpeg met libx264 en libsvtav1"]
    async fn maakt_een_kleinere_av1_afgeleide_lokaal() {
        let root = Scratch::new();
        let source = root.0.join("upload.mp4");
        let lock = root.0.join("encode.lock");
        let ffmpeg = encoder_path().await.expect("ffmpeg met libsvtav1");
        let status = Command::new(&ffmpeg).args([
            "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30",
            "-t", "2", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10", "-threads", "1",
        ]).arg(&source).status().await.unwrap();
        assert!(status.success());
        enqueue_sync(&root.0, &source).unwrap();
        process_one_locked(root.0.clone(), lock, ffmpeg).await;
        let target = variant_path(&root.0, &source).unwrap();
        let metadata = fs::metadata(&target).expect("AV1-afgeleide");
        assert!(metadata.len() > 0 && metadata.len() < fs::metadata(&source).unwrap().len());
        assert!(source.is_file());
        println!("bron {} bytes, AV1 {} bytes", fs::metadata(&source).unwrap().len(), metadata.len());
    }
}
