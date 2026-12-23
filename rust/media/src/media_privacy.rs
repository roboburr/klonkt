//! `MediaPrivacy.js`: wat er in een bestand staat en niet in het beeld of het
//! geluid, zoals de plek waar het gemaakt is (shaer-5la3).
//!
//! Een telefoon schrijft in een foto en een film de plek waar hij gemaakt is.
//! Alles onder `/media` is openbaar, dus elke upload verliest wat er naast het
//! beeld of het geluid in zit voordat hij bewaard wordt. Er wordt niets opnieuw
//! gecodeerd. Wat blijft: de stand van een foto, het kleurprofiel (ICC) en de
//! Adobe-markering van een JPEG, en titel, artiest, album en hoes van een film
//! of geluid.
//!
//! Byte voor byte zoals Node: een bestand dat Rust schoonmaakt is gelijk aan
//! het bestand dat Node ervan maakt. Film en geluid gaan door dezelfde ffmpeg
//! met dezelfde argumenten en `+bitexact`.
//!
//! Lukt het niet, dan zegt deze module dat, en mag de aanroeper het origineel
//! niet bewaren: dan staat de plek er nog in.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::js;

/// De foutmelding die Node teruggeeft als een bestand niet te lezen is.
pub const STRIP_FAILED: &str = "This file could not be read, so it was not saved.";

pub const IMAGE_EXT: [&str; 5] = [".jpg", ".jpeg", ".png", ".webp", ".gif"];
pub const AV_EXT: [&str; 11] = [".mp3", ".m4a", ".aac", ".oga", ".ogg", ".opus", ".flac", ".wav", ".mp4", ".webm", ".mov"];

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Jpeg,
    Png,
    Webp,
    Gif,
}

/// `imageKind`: wat voor beeld dit is, aan de bytes en niet aan de naam.
pub fn image_kind(buf: &[u8]) -> Option<ImageKind> {
    if buf.len() >= 3 && buf[..3] == [0xff, 0xd8, 0xff] {
        return Some(ImageKind::Jpeg);
    }
    if buf.len() >= 8 && buf[..8] == PNG_SIGNATURE {
        return Some(ImageKind::Png);
    }
    if buf.len() >= 12 && &buf[..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        return Some(ImageKind::Webp);
    }
    if buf.len() >= 6 && (&buf[..6] == b"GIF87a" || &buf[..6] == b"GIF89a") {
        return Some(ImageKind::Gif);
    }
    None
}

/// `stripImage`: hetzelfde beeld zonder alles eromheen. `None` als het geen
/// beeld is dat we kennen, of als het niet te lezen is.
pub fn strip_image(buf: &[u8]) -> Option<Vec<u8>> {
    match image_kind(buf)? {
        ImageKind::Jpeg => jpeg(buf),
        ImageKind::Png => png(buf),
        ImageKind::Webp => webp(buf),
        // Daar schrijft geen camera een plek in.
        ImageKind::Gif => Some(buf.to_vec()),
    }
}

/// `stripFile` voor een beeld dat nog in het geheugen staat: de extensie kiest
/// (die kiest Klonkt zelf bij het opslaan), de bytes beslissen. `None` bij een
/// extensie die geen beeld is, of een beeld dat niet te lezen is; de aanroeper
/// bewaart dan niets.
pub fn strip_image_upload(ext: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if !IMAGE_EXT.contains(&ext.to_ascii_lowercase().as_str()) {
        return None;
    }
    strip_image(bytes)
}

// ── TIFF: alleen de stand ─────────────────────────────────────────

struct Tiff<'a> {
    buf: &'a [u8],
    le: bool,
}

impl Tiff<'_> {
    fn of(buf: &[u8]) -> Option<Tiff<'_>> {
        if buf.len() < 8 {
            return None;
        }
        let le = match &buf[..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Tiff { buf, le })
    }
    fn u16(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.buf.get(at..at + 2)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.buf.get(at..at + 4)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }
}

/// `tiffOrientation`: de stand (1-8) uit een TIFF-blok zoals EXIF dat is; 1
/// als hij er niet in staat.
fn tiff_orientation(tiff: &[u8]) -> u16 {
    let Some(t) = Tiff::of(tiff) else { return 1 };
    let Some(ifd) = t.u32(4).map(|v| v as usize) else { return 1 };
    if ifd + 2 > tiff.len() {
        return 1;
    }
    let count = t.u16(ifd).unwrap_or(0) as usize;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        if entry + 12 > tiff.len() {
            break;
        }
        if t.u16(entry) == Some(0x0112) && t.u16(entry + 2) == Some(3) {
            let value = t.u16(entry + 8).unwrap_or(1);
            return if (1..=8).contains(&value) { value } else { 1 };
        }
    }
    1
}

/// `orientationTiff`: een TIFF-blok met maar een ding erin, de stand.
fn orientation_tiff(orientation: u16) -> Vec<u8> {
    let mut tiff = Vec::with_capacity(26);
    tiff.extend_from_slice(b"MM");
    tiff.extend_from_slice(&42u16.to_be_bytes());
    tiff.extend_from_slice(&8u32.to_be_bytes()); // het eerste rijtje begint direct
    tiff.extend_from_slice(&1u16.to_be_bytes()); // een veld
    tiff.extend_from_slice(&0x0112u16.to_be_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_be_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes()); // geen volgend rijtje
    tiff
}

// ── JPEG ──────────────────────────────────────────────────────────

/// Van de blokken voor de beelddata blijven alleen de blokken die het beeld
/// beschrijven.
fn keep_jpeg_segment(marker: u8, body: &[u8]) -> bool {
    match marker {
        0xe0 => body.starts_with(b"JFIF\0"),
        0xe2 => body.starts_with(b"ICC_PROFILE\0"),
        0xee => body.starts_with(b"Adobe"),
        0xe0..=0xef => false, // EXIF, XMP, IPTC, MPF en de rest
        0xfe => false,        // commentaar
        _ => true,            // tabellen, frame, scan
    }
}

/// Een JPEG is een rij blokken met een merkteken en een lengte, en na SOS de
/// gecodeerde beelddata zelf. Die laatste blijft byte voor byte gelijk.
fn jpeg(buf: &[u8]) -> Option<Vec<u8>> {
    let mut segments: Vec<&[u8]> = Vec::new();
    let mut orientation = 1;
    let mut scanned = false;
    let mut ended = false;
    let mut at = 2;
    while at + 2 <= buf.len() {
        if buf[at] != 0xff {
            return None;
        }
        let marker = buf[at + 1];
        if marker == 0xff {
            at += 1; // opvulling
            continue;
        }
        if marker == 0xd9 {
            ended = true; // EOI: wat erachter hangt hoort er niet bij
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            segments.push(&buf[at..at + 2]); // los merkteken, zonder lengte
            at += 2;
            continue;
        }
        if at + 4 > buf.len() {
            return None;
        }
        let length = u16::from_be_bytes([buf[at + 2], buf[at + 3]]) as usize;
        if length < 2 || at + 2 + length > buf.len() {
            return None;
        }
        let segment = &buf[at..at + 2 + length];
        let body = &buf[at + 4..at + 2 + length];
        at += 2 + length;
        if marker == 0xda {
            // De scan: daarna beelddata tot het volgende echte merkteken. FF 00
            // is een FF in de data, FF D0-D7 een herstartpunt.
            segments.push(segment);
            let start = at;
            while at + 1 < buf.len() {
                if buf[at] == 0xff {
                    let next = buf[at + 1];
                    if next == 0x00 || (0xd0..=0xd7).contains(&next) {
                        at += 2;
                        continue;
                    }
                    if next != 0xff {
                        break;
                    }
                }
                at += 1;
            }
            if at + 1 >= buf.len() {
                at = buf.len(); // afgekapt bestand: neem de rest
            }
            segments.push(&buf[start..at]);
            scanned = true;
            continue;
        }
        if marker == 0xe1 && body.starts_with(b"Exif\0\0") {
            orientation = tiff_orientation(&body[6..]);
        }
        if keep_jpeg_segment(marker, body) {
            segments.push(segment);
        }
    }
    if !scanned {
        return None;
    }

    let mut out = Vec::with_capacity(buf.len());
    out.extend_from_slice(&buf[..2]);
    let mut rest = &segments[..];
    // JFIF hoort direct na het begin; de stand komt daarachter.
    if let Some(first) = rest.first()
        && first.get(1) == Some(&0xe0)
    {
        out.extend_from_slice(first);
        rest = &rest[1..];
    }
    if orientation != 1 {
        let mut body = b"Exif\0\0".to_vec();
        body.extend_from_slice(&orientation_tiff(orientation));
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&body);
    }
    for s in rest {
        out.extend_from_slice(s);
    }
    if ended || buf.ends_with(&[0xff, 0xd9]) {
        out.extend_from_slice(&[0xff, 0xd9]);
    }
    Some(out)
}

// ── PNG ───────────────────────────────────────────────────────────

/// Deze vijf blokken zeggen iets over de foto en zijn niet de foto.
const PNG_DROP: [&[u8; 4]; 5] = [b"eXIf", b"tEXt", b"iTXt", b"zTXt", b"tIME"];

static CRC_TABLE: LazyLock<[u32; 256]> = LazyLock::new(|| {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    table
});

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for part in parts {
        for &b in *part {
            c = CRC_TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
        }
    }
    c ^ 0xffff_ffff
}

fn png_chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[name, data]).to_be_bytes());
    out
}

fn png(buf: &[u8]) -> Option<Vec<u8>> {
    let mut chunks: Vec<(&[u8], &[u8])> = Vec::new();
    let mut orientation = 1;
    let mut ended = false;
    let mut at = 8;
    while at + 12 <= buf.len() {
        let size = u32::from_be_bytes(buf[at..at + 4].try_into().ok()?) as usize;
        let end = at + 12 + size;
        if end > buf.len() {
            return None;
        }
        let name = &buf[at + 4..at + 8];
        if name == b"eXIf" {
            orientation = tiff_orientation(&buf[at + 8..at + 8 + size]);
        }
        if !PNG_DROP.iter().any(|d| d.as_slice() == name) {
            chunks.push((name, &buf[at..end]));
        }
        at = end;
        if name == b"IEND" {
            ended = true; // wat erachter hangt hoort er niet bij
            break;
        }
    }
    if !ended {
        return None;
    }
    let mut out = Vec::with_capacity(buf.len());
    out.extend_from_slice(&buf[..8]);
    let mut placed = orientation == 1;
    for (name, bytes) in chunks {
        // De stand moet voor de beelddata staan, anders kijkt een lezer er niet naar.
        if !placed && name == b"IDAT" {
            out.extend_from_slice(&png_chunk(b"eXIf", &orientation_tiff(orientation)));
            placed = true;
        }
        out.extend_from_slice(bytes);
    }
    Some(out)
}

// ── WebP ──────────────────────────────────────────────────────────

/// Een rij blokken met een naam en een lengte; EXIF en XMP gaan eruit, de rest
/// schuift op. De stand gaat mee met EXIF: een WebP-lezer kijkt er niet naar.
fn webp(buf: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::with_capacity(buf.len());
    let mut at = 12;
    while at + 8 <= buf.len() {
        let name = &buf[at..at + 4];
        let size = u32::from_le_bytes(buf[at + 4..at + 8].try_into().ok()?) as usize;
        if at + 8 + size > buf.len() {
            return None;
        }
        // Een oneven blok krijgt een vulbyte.
        let end = (at + 8 + size + (size & 1)).min(buf.len());
        let chunk = &buf[at..end];
        if name == b"VP8X" && chunk.len() > 8 {
            let start = body.len();
            body.extend_from_slice(chunk);
            body[start + 8] &= !0x0c; // de vlaggen "er is EXIF" en "er is XMP"
        } else if name != b"EXIF" && name != b"XMP " {
            body.extend_from_slice(chunk);
        }
        at = end;
    }
    let mut out = Vec::with_capacity(12 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    Some(out)
}

// ── Film en geluid ────────────────────────────────────────────────

/// Node neemt `FFMPEG_PATH` of de meegeleverde ffmpeg-static. Zonder
/// node_modules zoekt Rust daarna nog in `PATH`.
static FFMPEG_BIN: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    if let Some(bin) = std::env::var_os("FFMPEG_PATH").filter(|b| !b.is_empty()) {
        let bin = PathBuf::from(bin);
        return bin.exists().then_some(bin);
    }
    let bundled = Path::new("node_modules/ffmpeg-static/ffmpeg");
    if bundled.is_file() {
        return Some(bundled.to_path_buf());
    }
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join("ffmpeg")).find(|p| p.is_file())
});

/// De ffmpeg die Klonkt gebruikt, ook voor het omzetten van video's.
pub fn ffmpeg_bin() -> Option<&'static Path> {
    FFMPEG_BIN.as_deref()
}

/// Zoveel uitvoer laat Node's `execFile` toe (`maxBuffer`).
const MAX_BUFFER: usize = 4 * 1024 * 1024;

/// `run`: ffmpeg draaien met een tijdgrens; de uitvoer als tekst, of een fout
/// bij een exitcode, een overschreden tijd of te veel uitvoer.
async fn run(bin: &Path, args: &[String], timeout: Duration) -> Result<String, String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let work = async {
        let mut out = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let n = stdout.read(&mut chunk).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if out.len() + n > MAX_BUFFER {
                return Err("stdout maxBuffer length exceeded".to_owned());
            }
            out.extend_from_slice(&chunk[..n]);
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("Command failed: {status}"));
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    };
    tokio::time::timeout(timeout, work).await.map_err(|_| "timed out".to_owned())?
}

/// Wat van het werk is en niet van de telefoon van de maker.
const KEEP_TAGS: [&str; 4] = ["title", "artist", "album", "album_artist"];

/// Posities van `c` die niet na een backslash staan, zoals `(?<!\\)c`.
fn unescaped(text: &str, c: char) -> impl Iterator<Item = usize> + '_ {
    let mut prev = None;
    text.char_indices().filter_map(move |(i, ch)| {
        let hit = ch == c && prev != Some('\\');
        prev = Some(ch);
        hit.then_some(i)
    })
}

/// `titlesFromFfmetadata`: de titels uit ffmpegs eigen metadata-formaat, alleen
/// het algemene deel, ontsnapte tekens terug.
pub fn titles_from_ffmetadata(text: &str) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let mut from = 0;
    for at in unescaped(text, '\n') {
        lines.push(&text[from..at]);
        from = at + 1;
    }
    lines.push(&text[from..]);

    let mut tags = Vec::new();
    for line in lines {
        if line.starts_with('[') {
            break; // per stroom of hoofdstuk: daar blijft niets van
        }
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        let Some(at) = unescaped(line, '=').next() else { continue };
        if at < 1 {
            continue;
        }
        let key = line[..at].to_lowercase();
        let mut value = String::new();
        let mut chars = line[at + 1..].chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some(next) => value.push(next),
                    None => value.push('\\'),
                },
                _ => value.push(ch),
            }
        }
        if KEEP_TAGS.contains(&key.as_str()) && !js::trim(&value).is_empty() {
            let value = js::slice_utf16_lossy(&value, 500);
            tags.push((key, value));
        }
    }
    tags
}

/// `stripAv`: hetzelfde bestand zonder de plek en andere persoonlijke
/// gegevens; beeld en geluid gekopieerd, niet opnieuw gecodeerd. Datastromen
/// (de metadatasporen van een telefoon) gaan er helemaal uit.
async fn strip_av(file: &Path, ext: &str) -> bool {
    let Some(bin) = FFMPEG_BIN.as_deref() else { return false };
    let name = file.to_string_lossy();
    let stem = name.strip_suffix(ext).unwrap_or(&name);
    let clean = PathBuf::from(format!("{stem}.clean{ext}"));
    let input = name.clone().into_owned();
    let res: Result<(), String> = async {
        let meta = ["-hide_banner", "-loglevel", "error", "-i", &input, "-f", "ffmetadata", "-"].map(String::from);
        let titles = titles_from_ffmetadata(&run(bin, &meta, Duration::from_secs(60)).await?);
        let mut args: Vec<String> = [
            "-hide_banner", "-loglevel", "error", "-y", "-i", &input,
            "-map", "0", "-map", "-0:d", "-map", "-0:t", "-c", "copy",
            "-map_metadata", "-1", "-map_metadata:s:v", "-1", "-map_metadata:s:a", "-1", "-map_chapters", "-1",
            "-fflags", "+bitexact",
        ]
        .map(String::from)
        .to_vec();
        for (key, value) in titles {
            args.push("-metadata".into());
            args.push(format!("{key}={value}"));
        }
        if [".mp4", ".mov", ".m4a"].contains(&ext.to_ascii_lowercase().as_str()) {
            args.push("-movflags".into());
            args.push("+faststart".into());
        }
        args.push(clean.to_string_lossy().into_owned());
        run(bin, &args, Duration::from_secs(5 * 60)).await?;
        if std::fs::metadata(&clean).map_err(|e| e.to_string())?.len() == 0 {
            return Err("empty output".into());
        }
        replace_with(&clean, file).map_err(|e| e.to_string())
    }
    .await;
    match res {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("[media-privacy] could not strip {}: {e}", base_name(file));
            let _ = std::fs::remove_file(&clean);
            false
        }
    }
}

fn base_name(file: &Path) -> String {
    file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

// ── Het bestand op schijf ────────────────────────────────────────

/// `replaceWith`: het schone bestand op de plek van het origineel, met diens
/// rechten en, als dat mag, diens eigenaar.
fn replace_with(clean: &Path, original: &Path) -> std::io::Result<()> {
    let was = std::fs::metadata(original)?;
    std::fs::set_permissions(clean, was.permissions())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Geen root: dan is hij al van ons.
        let _ = std::os::unix::fs::chown(clean, Some(was.uid()), Some(was.gid()));
    }
    std::fs::rename(clean, original)
}

/// `stripFile`: haalt alles eromheen uit het bestand op `file`, op zijn plek.
/// De extensie kiest. Bij `false` blijft het bestand zoals het was en moet de
/// aanroeper het weggooien.
pub async fn strip_file(file: &Path) -> bool {
    let ext = file.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    strip_file_as(file, &ext).await
}

/// [`strip_file`] voor een bestand waarvan de naam (nog) niet de extensie
/// draagt, zoals een tijdelijk uploadbestand. `ext` met punt.
pub async fn strip_file_as(file: &Path, ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    if AV_EXT.contains(&lower.as_str()) {
        return strip_av(file, ext).await;
    }
    if !IMAGE_EXT.contains(&lower.as_str()) {
        return false;
    }
    let file = file.to_path_buf();
    let res = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let before = std::fs::read(&file).map_err(|e| e.to_string())?;
        let Some(after) = strip_image(&before) else { return Ok(false) };
        if after != before {
            let mut clean = file.clone().into_os_string();
            clean.push(".clean");
            let clean = PathBuf::from(clean);
            std::fs::write(&clean, &after).map_err(|e| e.to_string())?;
            replace_with(&clean, &file).map_err(|e| e.to_string())?;
        }
        Ok(true)
    })
    .await;
    match res {
        Ok(Ok(ok)) => ok,
        Ok(Err(e)) => {
            tracing::warn!("[media-privacy] could not strip: {e}");
            false
        }
        Err(_) => false,
    }
}

/// `stripUpload`: schoonmaken, en lukt dat niet, weggooien. Geeft terug of het
/// bestand er nog is.
pub async fn strip_upload(file: &Path, ext: &str) -> bool {
    if strip_file_as(file, ext).await {
        return true;
    }
    let _ = std::fs::remove_file(file);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: &[u8] = b"52.3781";

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        hay.windows(needle.len()).any(|w| w == needle)
    }

    /// Een EXIF-TIFF zoals een telefoon hem schrijft: stand, en een GPS-blok.
    fn phone_tiff(orientation: u16) -> Vec<u8> {
        let mut t = vec![0u8; 8 + 2 + 2 * 12 + 4 + 2 + 2 * 12 + 4 + 24];
        let w16 = |t: &mut Vec<u8>, at: usize, v: u16| t[at..at + 2].copy_from_slice(&v.to_le_bytes());
        let w32 = |t: &mut Vec<u8>, at: usize, v: u32| t[at..at + 4].copy_from_slice(&v.to_le_bytes());
        t[..2].copy_from_slice(b"II");
        w16(&mut t, 2, 42);
        w32(&mut t, 4, 8);
        w16(&mut t, 8, 2);
        let gps = 8 + 2 + 24 + 4;
        w16(&mut t, 10, 0x0112);
        w16(&mut t, 12, 3);
        w32(&mut t, 14, 1);
        w16(&mut t, 18, orientation);
        w16(&mut t, 22, 0x8825);
        w16(&mut t, 24, 4);
        w32(&mut t, 26, 1);
        w32(&mut t, 30, gps as u32);
        let rationals = gps + 2 + 24 + 4;
        w16(&mut t, gps, 2);
        w16(&mut t, gps + 2, 1);
        w16(&mut t, gps + 4, 2);
        w32(&mut t, gps + 6, 2);
        t[gps + 10..gps + 12].copy_from_slice(b"N\0");
        w16(&mut t, gps + 14, 2);
        w16(&mut t, gps + 16, 5);
        w32(&mut t, gps + 18, 3);
        w32(&mut t, gps + 22, rationals as u32);
        for (i, v) in [52u32, 1, 22, 1, 41, 1].iter().enumerate() {
            w32(&mut t, rationals + i * 4, *v);
        }
        t
    }

    fn seg(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xff, marker];
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    fn orientation_of(jpg: &[u8]) -> u16 {
        let Some(at) = jpg.windows(6).position(|w| w == b"Exif\0\0") else { return 1 };
        tiff_orientation(&jpg[at + 6..])
    }

    /// Een kleine JPEG zonder metadata: SOI, tabellen, frame, scan, EOI.
    fn plain_jpeg() -> Vec<u8> {
        cat(&[
            &[0xff, 0xd8],
            &seg(0xe0, b"JFIF\0\x01\x02\0\0\x01\0\x01\0\0"),
            &seg(0xdb, &[0, 1, 2, 3]),
            &seg(0xc0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]),
            &seg(0xda, &[1, 1, 0, 0, 63, 0]),
            &[0x12, 0xff, 0x00, 0x34],
            &[0xff, 0xd9],
        ])
    }

    fn phone_jpeg(orientation: u16) -> Vec<u8> {
        let plain = plain_jpeg();
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><rdf:Description exif:GPSLatitude=\"52.3781N\"/></x:xmpmeta>";
        cat(&[
            &plain[..2],
            &seg(0xe1, &cat(&[b"Exif\0\0", &phone_tiff(orientation)])),
            &seg(0xe1, xmp),
            &seg(0xed, b"Photoshop 3.0\0 city 52.3781"),
            &seg(0xe2, b"ICC_PROFILE\0\x01\x01kleurprofiel"),
            &seg(0xfe, b"genomen op 52.3781"),
            &plain[2..],
            b"aanhangsel 52.3781",
        ])
    }

    fn scan_of(jpg: &[u8]) -> &[u8] {
        let sos = jpg.windows(2).position(|w| w == [0xff, 0xda]).unwrap();
        let eoi = jpg.windows(2).rposition(|w| w == [0xff, 0xd9]).unwrap();
        &jpg[sos..eoi + 2]
    }

    #[test]
    fn een_jpeg_verliest_zijn_plek_en_houdt_beeld_kleur_en_stand() {
        let before = phone_jpeg(6);
        assert!(contains(&before, PLACE) && contains(&before, &[0x25, 0x88]));
        let after = strip_image(&before).expect("te lezen");
        assert!(!contains(&after, PLACE));
        assert!(!contains(&after, &[0x25, 0x88]));
        assert!(!contains(&after, b"xap/1.0"));
        assert_eq!(orientation_of(&after), 6);
        assert!(contains(&after, b"ICC_PROFILE"));
        assert_eq!(scan_of(&after), scan_of(&before));
        // De stand direct na SOI, als eerste blok.
        assert_eq!(&after[2..4], &[0xff, 0xe1]);
        assert_eq!(strip_image(&after).unwrap(), after, "twee keer verandert niets");
        // Staat JFIF vooraan, dan blijft hij daar en komt de stand erachter.
        let plain = plain_jpeg();
        let jfif_len = 4 + u16::from_be_bytes([plain[4], plain[5]]) as usize - 2;
        let exif = seg(0xe1, &cat(&[b"Exif\0\0", &phone_tiff(6)]));
        let after = strip_image(&cat(&[&plain[..2 + jfif_len], &exif, &plain[2 + jfif_len..]])).unwrap();
        assert_eq!(&after[2..4], &[0xff, 0xe0]);
        assert_eq!(&after[2 + jfif_len..4 + jfif_len], &[0xff, 0xe1]);
        assert_eq!(orientation_of(&after), 6);
    }

    #[test]
    fn een_rechtopstaande_jpeg_krijgt_geen_exif_terug() {
        let after = strip_image(&phone_jpeg(1)).unwrap();
        assert!(!contains(&after, b"Exif"));
        let plain = plain_jpeg();
        assert_eq!(after, cat(&[&plain[..2], &seg(0xe2, b"ICC_PROFILE\0\x01\x01kleurprofiel"), &plain[2..]]));
    }

    #[test]
    fn scans_herstartpunten_en_tabellen_tussen_scans_blijven() {
        let dqt = seg(0xdb, &[0, 1, 2, 3]);
        let sos = seg(0xda, &[1, 1, 0, 0, 63, 0]);
        let dht = seg(0xc4, &[0x10, 9, 9]);
        let scan1: &[u8] = &[0x12, 0xff, 0x00, 0x34, 0xff, 0xd0, 0x56];
        let scan2: &[u8] = &[0x78, 0xff, 0x00];
        let soi: &[u8] = &[0xff, 0xd8];
        let eoi: &[u8] = &[0xff, 0xd9];
        let exif = seg(0xe1, &cat(&[b"Exif\0\0", &phone_tiff(1)]));
        let dirty = cat(&[soi, &exif, &dqt, &sos, scan1, &seg(0xfe, &[0x41]), &dht, &sos, scan2, eoi, b"rest"]);
        assert_eq!(strip_image(&dirty).unwrap(), cat(&[soi, &dqt, &sos, scan1, &dht, &sos, scan2, eoi]));
    }

    #[test]
    fn wat_zich_alleen_jpeg_noemt_wordt_geweigerd() {
        assert_eq!(strip_image(&[0xff, 0xd8, 0xff, 0xe0, 0x00]), None);
        assert_eq!(strip_image(b"not an image"), None);
        assert_eq!(image_kind(b"not an image"), None);
        assert_eq!(strip_image_upload(".jpg", b"geen foto"), None);
        assert_eq!(strip_image_upload(".mp4", &plain_jpeg()), None, "geen beeldextensie");
        assert!(strip_image_upload(".JPG", &plain_jpeg()).is_some());
    }

    fn png_chunks(buf: &[u8]) -> Vec<(Vec<u8>, Vec<u8>, u32)> {
        let mut out = Vec::new();
        let mut at = 8;
        while at + 12 <= buf.len() {
            let size = u32::from_be_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
            let crc = u32::from_be_bytes(buf[at + 8 + size..at + 12 + size].try_into().unwrap());
            out.push((buf[at + 4..at + 8].to_vec(), buf[at + 8..at + 8 + size].to_vec(), crc));
            at += 12 + size;
        }
        out
    }

    fn phone_png(orientation: u16) -> Vec<u8> {
        cat(&[
            &PNG_SIGNATURE,
            &png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]),
            &png_chunk(b"eXIf", &phone_tiff(orientation)),
            &png_chunk(b"tEXt", b"Location\x0052.3781"),
            &png_chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0GPSLatitude=52.3781"),
            &png_chunk(b"tIME", &[0x07, 0xea, 12, 17, 12, 0, 0]),
            &png_chunk(b"IDAT", &[0x78, 0x9c, 0x63, 0x60, 0, 0, 0, 4, 0, 1]),
            &png_chunk(b"IEND", &[]),
            b"aanhangsel 52.3781",
        ])
    }

    #[test]
    fn een_png_verliest_tekst_exif_en_tijd() {
        let after = strip_image(&phone_png(1)).unwrap();
        assert!(!contains(&after, PLACE));
        let names: Vec<Vec<u8>> = png_chunks(&after).into_iter().map(|c| c.0).collect();
        assert_eq!(names, [b"IHDR".to_vec(), b"IDAT".to_vec(), b"IEND".to_vec()]);
    }

    #[test]
    fn een_gedraaide_png_houdt_alleen_de_stand_voor_de_beelddata() {
        let after = strip_image(&phone_png(8)).unwrap();
        assert!(!contains(&after, PLACE) && !contains(&after, &[0x25, 0x88]));
        let chunks = png_chunks(&after);
        let exif = chunks.iter().position(|c| c.0 == b"eXIf").unwrap();
        assert!(exif > 0 && exif < chunks.iter().position(|c| c.0 == b"IDAT").unwrap());
        let (_, data, crc) = &chunks[exif];
        assert_eq!(*crc, crc32(&[b"eXIf", data]));
        assert_eq!(tiff_orientation(data), 8);
        // De standaard-CRC: "IEND" zonder data.
        assert_eq!(crc32(&[b"IEND"]), 0xae42_6082);
    }

    fn riff_chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = name.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        if data.len() & 1 == 1 {
            out.push(0);
        }
        out
    }

    #[test]
    fn een_webp_verliest_exif_xmp_en_de_vlaggen() {
        let mut vp8x = vec![0u8; 10];
        vp8x[0] = 0x0c;
        let body = cat(&[
            &riff_chunk(b"VP8X", &vp8x),
            &riff_chunk(b"VP8L", &[0x2f, 0, 0, 0, 0]),
            &riff_chunk(b"EXIF", &phone_tiff(6)),
            &riff_chunk(b"XMP ", b"GPSLatitude=52.3781x"),
        ]);
        let mut before = b"RIFF".to_vec();
        before.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
        before.extend_from_slice(b"WEBP");
        before.extend_from_slice(&body);
        let after = strip_image(&before).unwrap();
        assert!(!contains(&after, PLACE) && !contains(&after, b"EXIF") && !contains(&after, b"XMP "));
        assert_eq!(u32::from_le_bytes(after[4..8].try_into().unwrap()) as usize, after.len() - 8);
        assert_eq!(after[20] & 0x0c, 0);
        assert!(contains(&after, &riff_chunk(b"VP8L", &[0x2f, 0, 0, 0, 0])));
    }

    #[test]
    fn een_gif_gaat_ongewijzigd_door() {
        let gif = b"GIF89a\x01\0\x01\0\x80\0\0\xff\xff\xff\0\0\0!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        assert_eq!(strip_image(gif).unwrap(), gif.to_vec());
    }

    #[test]
    fn ffmetadata_titels_alleen_het_algemene_deel() {
        let text = ";FFMETADATA1\ntitle=Een \\= twee\\;\nartist=Mila\nlocation=+52+4/\ncomment=x\n[STREAM]\ntitle=stroom\n";
        assert_eq!(
            titles_from_ffmetadata(text),
            [("title".to_owned(), "Een = twee;".to_owned()), ("artist".to_owned(), "Mila".to_owned())]
        );
        // Een ontsnapte regelovergang hoort bij de waarde; een lege waarde valt weg.
        assert_eq!(
            titles_from_ffmetadata("ALBUM=twee\\\nregels\nalbum_artist= \n=x\n"),
            [("album".to_owned(), "twee\nregels".to_owned())]
        );
    }

    #[tokio::test]
    async fn een_onleesbare_upload_wordt_weggegooid() {
        let dir = std::env::temp_dir().join(format!("klonkt-privacy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.jpg");
        std::fs::write(&fake, "geen foto").unwrap();
        assert!(!strip_upload(&fake, ".jpg").await);
        assert!(!fake.exists());
        let odd = dir.join("ding.bin");
        std::fs::write(&odd, plain_jpeg()).unwrap();
        assert!(!strip_upload(&odd, ".bin").await, "geen beeld of geluid aan de naam");
        let up = dir.join(".upload.tmp");
        std::fs::write(&up, phone_jpeg(3)).unwrap();
        assert!(strip_upload(&up, ".jpg").await);
        let stored = std::fs::read(&up).unwrap();
        assert!(!contains(&stored, PLACE));
        assert_eq!(orientation_of(&stored), 3);
        assert!(!dir.join(".upload.tmp.clean").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
