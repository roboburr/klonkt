//! Betaalde posts: wat de postpagina en de Patreon-routes erover vragen.
//!
//! - `signBlob` en `verifyBlob` uit services/CryptoBox.js, met de sleutel
//!   (`key()`) waar ze mee tekenen: het staatloze, ondertekende pakketje voor
//!   de OAuth-state en de WebAuthn-challenge, en voor `?u=` op een post;
//! - `postAudioFediOpen(siteId, content)` uit routes/posts.js;
//! - `requiredCents(siteId, post)`, `defaultMinCents(siteId)` en
//!   `patreonUrl(siteId)` uit services/PaidPatreonService.js.
//!
//! De sleutel is scrypt(geheim, 'klonkt-paid', 32) met de standaarden van Node
//! (N = 16384, r = 8, p = 1). Het geheim komt uit PAID_SECRET als dat minstens
//! zestien tekens heeft, en anders uit `.paid-secret` naast de database; die
//! file wordt de eerste keer gemaakt (0600). Node en Rust op dezelfde database
//! lezen zo hetzelfde bestand en tekenen met dezelfde sleutel.
//!
//! scrypt staat hier met de hand, op HMAC-SHA256 uit [`crate::session`]: de
//! crate heeft geen scrypt-afhankelijkheid, en het is weinig code. De toetsen
//! leggen hem naast de vectoren uit RFC 7914 en naast `crypto.scryptSync`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use base64::Engine;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD, URL_SAFE_NO_PAD};
use base64::engine::DecodePaddingMode;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::ap::music::sql_json;
use crate::interactions::js_numbers;
use crate::js;
use crate::row::JsRow;
use crate::session::hmac_sha256;

// ── De sleutel ───────────────────────────────────────────────────────

/// De sleutel van CryptoBox: 32 bytes uit scrypt.
#[derive(Clone)]
pub struct PaidKey([u8; 32]);

impl PaidKey {
    /// `crypto.scryptSync(geheim, 'klonkt-paid', 32)`.
    pub fn from_secret(secret: &str) -> PaidKey {
        let mut out = [0u8; 32];
        scrypt(secret.as_bytes(), b"klonkt-paid", 16384, 8, 1, &mut out);
        PaidKey(out)
    }

    /// `key()`: het geheim zoals `resolveSecret` het vindt, en daaruit de
    /// sleutel. `paid_secret` is PAID_SECRET, `database_path` DATABASE_PATH.
    /// Een fout is een `.paid-secret` die niet te schrijven was; Node gooide
    /// dan ook, en hield de functie dicht in plaats van met een sleutel te
    /// tekenen die een herstart niet overleeft.
    pub fn resolve(paid_secret: Option<&str>, database_path: &Path) -> io::Result<PaidKey> {
        Ok(PaidKey::from_secret(&resolve_secret(paid_secret, database_path)?))
    }
}

/// `resolveSecret()`: PAID_SECRET wint als hij lang genoeg is, anders de file.
fn resolve_secret(paid_secret: Option<&str>, database_path: &Path) -> io::Result<String> {
    if let Some(s) = paid_secret.filter(|s| js::utf16_len(s) >= 16) {
        return Ok(s.to_owned());
    }
    file_secret(&key_file_path(database_path))
}

/// `keyFilePath()`: `.paid-secret` in de map van de database; bij `:memory:`
/// in `storage`.
fn key_file_path(database_path: &Path) -> PathBuf {
    let dir = if database_path == Path::new(":memory:") {
        PathBuf::from("storage")
    } else {
        match database_path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        }
    };
    dir.join(".paid-secret")
}

/// `fileSecret()`: het bewaarde geheim, of een nieuw (32 willekeurige bytes in
/// base64) dat meteen wordt weggeschreven. Een file met minder dan zestien
/// tekens wordt overschreven, net als in Node. Onleesbare UTF-8 leest als
/// U+FFFD, zoals `readFileSync(f, 'utf8')`: anders zou een bestaande sleutel
/// hier voor ontbrekend doorgaan en overschreven worden.
fn file_secret(file: &Path) -> io::Result<String> {
    if let Ok(bytes) = std::fs::read(file) {
        let text = String::from_utf8_lossy(&bytes);
        let existing = js::trim(&text);
        if js::utf16_len(existing) >= 16 {
            return Ok(existing.to_owned());
        }
    }
    let generated = STANDARD.encode(crate::random::bytes::<32>());
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    write_private(file, &generated)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
    }
    Ok(generated)
}

/// `fs.writeFileSync(f, s, { mode: 0o600 })`: de modus geldt alleen voor een
/// nieuw bestand.
fn write_private(file: &Path, s: &str) -> io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(file)?.write_all(s.as_bytes())
}

/// De sleutel van dit proces (`_key` in Node): één keer uitgerekend, en pas
/// bewaard als dat lukte.
static KEY: Mutex<Option<PaidKey>> = Mutex::new(None);

/// Zet de sleutel van dit proces, bijvoorbeeld bij het starten uit de
/// instellingen, of in een toets.
pub fn install_key(key: PaidKey) {
    *KEY.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
}

/// `key()`: de sleutel van dit proces. Is hij nog niet gezet, dan zoals Node
/// hem vindt: PAID_SECRET en DATABASE_PATH uit de omgeving (die .env al heeft
/// aangevuld), met dezelfde standaard als [`crate::Config`].
pub fn process_key() -> io::Result<PaidKey> {
    if let Some(k) = KEY.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(k);
    }
    let secret = std::env::var("PAID_SECRET").ok();
    let db = std::env::var("DATABASE_PATH").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| "storage/database.sqlite".into());
    let key = key_for(secret.as_deref(), Path::new(&db))?;
    install_key(key.clone());
    Ok(key)
}

/// Sleutel op basis van expliciete Config (`cfg.paid_secret`, `cfg.database_path`),
/// veilig voor parallelle tests en voor de app.
pub fn key_for(paid_secret: Option<&str>, database_path: &Path) -> io::Result<PaidKey> {
    static BY_PATH: Mutex<Option<(Option<String>, PathBuf, PaidKey)>> = Mutex::new(None);
    let mut guard = BY_PATH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, p, k)) = guard.as_ref()
        && s.as_deref() == paid_secret
        && p == database_path
    {
        return Ok(k.clone());
    }
    let key = PaidKey::resolve(paid_secret, database_path)?;
    *guard = Some((paid_secret.map(str::to_owned), database_path.to_path_buf(), key.clone()));
    Ok(key)
}

pub fn crypto_box_ready(cfg: &crate::config::Config) -> bool {
    key_for(cfg.paid_secret.as_deref(), &cfg.database_path).is_ok()
}

pub fn encrypt_with(key: &PaidKey, plaintext: &str) -> Result<String, String> {
    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let iv = crate::random::bytes::<12>();
    let unbound = UnboundKey::new(&AES_256_GCM, &key.0).map_err(|_| "aes key")?;
    let aead = LessSafeKey::new(unbound);
    let mut in_out = plaintext.as_bytes().to_vec();
    let tag = aead
        .seal_in_place_separate_tag(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut in_out)
        .map_err(|_| "aes encrypt")?;
    Ok(format!("{}:{}:{}", STANDARD.encode(iv), STANDARD.encode(tag.as_ref()), STANDARD.encode(in_out)))
}

pub fn decrypt_with(key: &PaidKey, blob: &str) -> Option<String> {
    use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    if blob.is_empty() {
        return None;
    }
    let parts: Vec<&str> = blob.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let iv_vec = STANDARD.decode(parts[0]).ok()?;
    let iv: [u8; 12] = iv_vec.try_into().ok()?;
    let tag = STANDARD.decode(parts[1]).ok()?;
    let ct = STANDARD.decode(parts[2]).ok()?;
    let mut combined = Vec::with_capacity(ct.len() + tag.len());
    combined.extend_from_slice(&ct);
    combined.extend_from_slice(&tag);
    let unbound = UnboundKey::new(&AES_256_GCM, &key.0).ok()?;
    let aead = LessSafeKey::new(unbound);
    let pt = aead.open_in_place(Nonce::assume_unique_for_key(iv), Aad::empty(), &mut combined).ok()?;
    String::from_utf8(pt.to_vec()).ok()
}

// ── scrypt (RFC 7914) ────────────────────────────────────────────────

/// PBKDF2-HMAC-SHA256 met één ronde, wat scrypt aan beide kanten gebruikt.
fn pbkdf2_sha256_once(password: &[u8], salt: &[u8], out: &mut [u8]) {
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let mut msg = Vec::with_capacity(salt.len() + 4);
        msg.extend_from_slice(salt);
        msg.extend_from_slice(&(i as u32 + 1).to_be_bytes());
        let t = hmac_sha256(password, &msg);
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

/// Salsa20/8: de kern, acht rondes, met de invoer erbij opgeteld.
fn salsa20_8(b: &mut [u32; 16]) {
    fn qr(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        x[b] ^= x[a].wrapping_add(x[d]).rotate_left(7);
        x[c] ^= x[b].wrapping_add(x[a]).rotate_left(9);
        x[d] ^= x[c].wrapping_add(x[b]).rotate_left(13);
        x[a] ^= x[d].wrapping_add(x[c]).rotate_left(18);
    }
    let mut x = *b;
    for _ in 0..4 {
        qr(&mut x, 0, 4, 8, 12);
        qr(&mut x, 5, 9, 13, 1);
        qr(&mut x, 10, 14, 2, 6);
        qr(&mut x, 15, 3, 7, 11);
        qr(&mut x, 0, 1, 2, 3);
        qr(&mut x, 5, 6, 7, 4);
        qr(&mut x, 10, 11, 8, 9);
        qr(&mut x, 15, 12, 13, 14);
    }
    for (o, v) in b.iter_mut().zip(x) {
        *o = o.wrapping_add(v);
    }
}

/// scryptBlockMix: `2r` blokken van zestien woorden door Salsa20/8, de even
/// uitkomsten voorin en de oneven erachter.
fn block_mix(input: &[u32], out: &mut [u32], r: usize) {
    let mut x = [0u32; 16];
    x.copy_from_slice(&input[(2 * r - 1) * 16..2 * r * 16]);
    for i in 0..2 * r {
        for (k, v) in x.iter_mut().enumerate() {
            *v ^= input[i * 16 + k];
        }
        salsa20_8(&mut x);
        let dst = if i % 2 == 0 { i / 2 } else { r + i / 2 };
        out[dst * 16..dst * 16 + 16].copy_from_slice(&x);
    }
}

/// scryptROMix op één blok van `128 * r` bytes.
fn ro_mix(block: &mut [u8], n: usize, r: usize) {
    let words = 32 * r;
    let mut x: Vec<u32> = block.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let mut y = vec![0u32; words];
    let mut v = vec![0u32; words * n];
    for i in 0..n {
        v[i * words..(i + 1) * words].copy_from_slice(&x);
        block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    for _ in 0..n {
        let j = x[(2 * r - 1) * 16] as usize & (n - 1);
        for (a, b) in x.iter_mut().zip(&v[j * words..(j + 1) * words]) {
            *a ^= b;
        }
        block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    for (c, w) in block.chunks_exact_mut(4).zip(x) {
        c.copy_from_slice(&w.to_le_bytes());
    }
}

/// scrypt(P, S, N, r, p, dkLen). `n` is een macht van twee.
fn scrypt(password: &[u8], salt: &[u8], n: usize, r: usize, p: usize, out: &mut [u8]) {
    let mut b = vec![0u8; p * 128 * r];
    pbkdf2_sha256_once(password, salt, &mut b);
    for chunk in b.chunks_exact_mut(128 * r) {
        ro_mix(chunk, n, r);
    }
    pbkdf2_sha256_once(password, &b, out);
}

// ── Het ondertekende pakketje ────────────────────────────────────────

/// `Buffer.from(b, 'base64url')`: met of zonder `=`, en met overtollige bits
/// aan het eind. Node slikt nog meer (het gewone base64-alfabet, witruimte),
/// maar wat hier gelezen wordt, heeft eerst de handtekening moeten halen, en
/// die zetten alleen wij, op wat [`sign_blob_with`] schreef.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent).with_decode_allow_trailing_bits(true),
);

/// Twee byte-reeksen gelijk, in een tijd die niet van de inhoud afhangt
/// (`crypto.timingSafeEqual`, na de lengtevergelijking).
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Het pakketje bij een gegeven `exp` en `nonce`: `{ ...payload, exp, nonce }`
/// als JSON, in base64url, een punt, en de HMAC daarover. Staan `exp` of
/// `nonce` al in de payload, dan houden ze hun plek, zoals bij de spread.
pub fn sign_blob_with(key: &PaidKey, payload: &Map<String, Value>, exp: f64, nonce: &str) -> String {
    let mut body = payload.clone();
    body.insert("exp".into(), js::json_number(exp));
    body.insert("nonce".into(), json!(nonce));
    let b = URL_SAFE_NO_PAD.encode(js::stringify(&Value::Object(body)));
    let tag = URL_SAFE_NO_PAD.encode(hmac_sha256(&key.0, b.as_bytes()));
    format!("{b}.{tag}")
}

/// `signBlob(payload, ttlSeconds)`: geldig tot nu plus `ttl_seconds` (in Node
/// standaard 600), met een willekeurige nonce. Een fout is een sleutel die er
/// niet is (zie [`PaidKey::resolve`]).
pub fn sign_blob(payload: &Map<String, Value>, ttl_seconds: f64) -> io::Result<String> {
    let key = process_key()?;
    let exp = (now_ms() / 1000.0).floor() + ttl_seconds;
    Ok(sign_blob_with(&key, payload, exp, &crate::random::hex::<8>()))
}

/// [`sign_blob`] met de sleutel uit `cfg`, zoals `/paid/callback` hem controleert.
pub fn sign_blob_cfg(cfg: &crate::config::Config, payload: &Map<String, Value>, ttl_seconds: f64) -> io::Result<String> {
    let key = key_for(cfg.paid_secret.as_deref(), &cfg.database_path)?;
    let exp = (now_ms() / 1000.0).floor() + ttl_seconds;
    Ok(sign_blob_with(&key, payload, exp, &crate::random::hex::<8>()))
}

fn now_ms() -> f64 {
    jiff::Timestamp::now().as_millisecond() as f64
}

/// `verifyBlob(token)` met een gegeven sleutel en tijd: de payload als de
/// handtekening klopt en `exp` niet voorbij is, anders `None`. Na de tweede
/// punt telt niets meer mee, zoals `split('.')` met destructuring.
pub fn verify_blob_with(key: &PaidKey, token: &str, now_ms: f64) -> Option<Value> {
    let mut parts = token.split('.');
    let (b, tag) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if b.is_empty() || tag.is_empty() {
        return None;
    }
    let expected = URL_SAFE_NO_PAD.encode(hmac_sha256(&key.0, b.as_bytes()));
    if !constant_time_eq(tag.as_bytes(), expected.as_bytes()) {
        return None;
    }
    let bytes = LENIENT.decode(b).ok()?;
    let payload = js_numbers(serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok()?);
    if !is_truthy(&payload) {
        return None;
    }
    if let Some(exp) = payload.get("exp").filter(|e| is_truthy(e)) {
        if js::json_to_number(exp) * 1000.0 < now_ms {
            return None;
        }
    }
    Some(payload)
}

/// `verifyBlob(token)`: met de sleutel van dit proces en de tijd van nu.
///
/// BEWUST ANDERS DAN NODE: is er geen sleutel (PAID_SECRET te kort en
/// `.paid-secret` niet te schrijven), dan gooide `key()` en werd het verzoek
/// een 500. Hier is het pakketje dan ongeldig: zonder sleutel is niets te
/// controleren, en de route geeft daarop al het antwoord voor een verlopen
/// koppeling.
pub fn verify_blob(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let (b, tag) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if b.is_empty() || tag.is_empty() {
        return None;
    }
    let key = process_key().ok()?;
    verify_blob_with(&key, token, now_ms())
}

// ── Audio op het fediverse ───────────────────────────────────────────

static ANY_SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):").unwrap());
static TRACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
static ALBUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
static PLAYLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[playlist:([A-Za-z0-9_-]+)\]\]").unwrap());

/// Een JSON-waarde als parameter, zoals better-sqlite3 hem bond; wat niet te
/// binden is, gooide daar een TypeError.
fn bind(v: &Value) -> rusqlite::Result<rusqlite::types::Value> {
    crate::db::bind_js(v).map_err(|e| rusqlite::Error::UserFunctionError(e.into()))
}

/// `setAudioFediOpen(siteId, content, open)`: eenrichtings-vlag op gehoste tracks
/// uit [[track:]], [[album:]] en [[playlist:]] shortcodes.
pub fn set_audio_fedi_open(conn: &Connection, site_id: &str, content: &str, open: bool) {
    if !open || site_id.is_empty() {
        return;
    }
    let _ = (|| -> rusqlite::Result<()> {
        for c in TRACK.captures_iter(content) {
            conn.execute("UPDATE audio_tracks SET fedi_open = 1 WHERE id = ? AND site_id = ?", [&c[1], site_id])?;
        }
        for c in ALBUM.captures_iter(content) {
            conn.execute(
                "UPDATE audio_tracks SET fedi_open = 1 WHERE site_id = ? AND album = ?",
                [site_id, js::trim(&c[1])],
            )?;
        }
        for c in PLAYLIST.captures_iter(content) {
            conn.execute(
                "UPDATE audio_tracks SET fedi_open = 1 WHERE site_id = ? AND id IN (SELECT track_id FROM playlist_tracks WHERE playlist_id = ?)",
                [site_id, &c[1]],
            )?;
        }
        Ok(())
    })();
}

/// `postAudioFediOpen(siteId, content)`: verwijst de post naar gehoste audio,
/// en staat die allemaal open voor het fediverse? Dat is de beginstand van het
/// vinkje in de editor. Een track telt zo vaak als hij genoemd wordt; een
/// fout stopt het tellen (de stand tot dan telt).
///
/// `content` is `post.content || ''`: de aanroeper maakt van niets een lege tekst.
pub fn post_audio_fedi_open(conn: &Connection, site_id: &Value, content: &str) -> bool {
    if !ANY_SHORTCODE.is_match(content) {
        return false;
    }
    let (mut total, mut open) = (0u32, 0u32);
    let mut tally = |r: &JsRow| {
        if r.truthy("media_id") {
            total += 1;
            if r.truthy("fedi_open") {
                open += 1;
            }
        }
    };
    let _ = (|| -> rusqlite::Result<()> {
        for c in TRACK.captures_iter(content) {
            let sid = bind(site_id)?;
            let r = conn
                .query_row("SELECT fedi_open, media_id FROM audio_tracks WHERE id = ? AND site_id = ?", rusqlite::params![&c[1], sid], JsRow::from_row)
                .optional()?;
            if let Some(r) = r {
                tally(&r);
            }
        }
        for c in ALBUM.captures_iter(content) {
            let sid = bind(site_id)?;
            let mut stmt = conn.prepare("SELECT fedi_open, media_id FROM audio_tracks WHERE site_id = ? AND album = ? AND media_id IS NOT NULL")?;
            for r in stmt.query_map(rusqlite::params![sid, js::trim(&c[1])], JsRow::from_row)? {
                tally(&r?);
            }
        }
        for c in PLAYLIST.captures_iter(content) {
            let mut stmt = conn.prepare(
                "SELECT t.fedi_open, t.media_id FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id WHERE pt.playlist_id = ? AND t.media_id IS NOT NULL",
            )?;
            for r in stmt.query_map([&c[1]], JsRow::from_row)? {
                tally(&r?);
            }
        }
        Ok(())
    })();
    total > 0 && open == total
}

// ── Patreon ──────────────────────────────────────────────────────────

/// `defaultMinCents(siteId)`: de standaardprijs van de eigenaar, of 0. De
/// waarde zoals hij in de kolom staat.
pub fn default_min_cents(conn: &Connection, site_id: &Value) -> rusqlite::Result<Value> {
    let row = conn
        .query_row("SELECT default_min_cents FROM paid_patreon WHERE site_id = ?", [bind(site_id)?], |r| {
            r.get::<_, rusqlite::types::Value>(0)
        })
        .optional()?;
    Ok(match row {
        Some(v) if crate::ap::music::sql_truthy(&v) => sql_json(&v),
        _ => json!(0),
    })
}

/// `requiredCents(siteId, post)`: wat een betaalde post vraagt, in centen.
/// Geen prijs op de post (`null`) is de standaard van de eigenaar; 0 is een
/// echte prijs (shaer-e56n).
pub fn required_cents(conn: &Connection, site_id: &Value, post: &Value) -> rusqlite::Result<Value> {
    let c = if is_truthy(post) { post.get("paid_min_cents") } else { Some(&Value::Null) };
    match c {
        None | Some(Value::Null) => default_min_cents(conn, site_id),
        Some(c) => {
            let n = js::json_to_number(c);
            let n = if n.is_nan() || n == 0.0 { 0.0 } else { n };
            Ok(js::json_number(n.max(0.0)))
        }
    }
}

/// `patreonUrl(siteId)`: de openbare Patreon-pagina van de eigenaar, voor de
/// knop "Word supporter", of `null`.
///
/// Node ging via `getOwnerConfig`, dat ook de geheimen ontsleutelde (en zo de
/// eerste keer `.paid-secret` kon aanmaken); die doen voor deze vraag niet
/// mee, dus hier alleen de kolom.
pub fn patreon_url(conn: &Connection, site_id: &Value) -> rusqlite::Result<Value> {
    let row = conn.query_row("SELECT * FROM paid_patreon WHERE site_id = ?", [bind(site_id)?], JsRow::from_row).optional()?;
    Ok(match row {
        Some(r) if r.truthy("patreon_url") => sql_json(r.value("patreon_url")),
        _ => Value::Null,
    })
}

pub struct OwnerConfig {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub campaign_id: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub token_exp: i64,
    pub default_min_cents: i64,
    pub patreon_url: Option<String>,
}

pub struct OwnerConfigPatch {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub campaign_id: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub token_exp: Option<i64>,
    pub default_min_cents: Option<i64>,
    /// `None`: behouden; `Some(None)`: wissen; `Some(Some(u))`: zetten.
    pub patreon_url: Option<Option<String>>,
}

pub fn get_owner_config(conn: &Connection, cfg: &crate::config::Config, site_id: &str) -> rusqlite::Result<Option<OwnerConfig>> {
    let row = conn.query_row("SELECT * FROM paid_patreon WHERE site_id = ?", [site_id], JsRow::from_row).optional()?;
    let Some(r) = row else { return Ok(None) };
    let key = key_for(cfg.paid_secret.as_deref(), &cfg.database_path).ok();
    let dec = |col: &str| -> Option<String> {
        let raw = r.str(col).filter(|s| !s.is_empty())?;
        key.as_ref().and_then(|k| decrypt_with(k, &raw))
    };
    Ok(Some(OwnerConfig {
        client_id: r.str("client_id").filter(|s| !s.is_empty()),
        client_secret: dec("client_secret_enc"),
        campaign_id: r.str("campaign_id").filter(|s| !s.is_empty()),
        access_token: dec("access_token_enc"),
        refresh_token: dec("refresh_token_enc"),
        token_exp: match r.value("token_exp") {
            rusqlite::types::Value::Integer(n) => *n,
            rusqlite::types::Value::Real(n) => *n as i64,
            _ => 0,
        },
        default_min_cents: match r.value("default_min_cents") {
            rusqlite::types::Value::Integer(n) => *n,
            rusqlite::types::Value::Real(n) => *n as i64,
            _ => 0,
        },
        patreon_url: r.str("patreon_url").filter(|s| !s.is_empty()),
    }))
}

/// `ownerStatus(siteId)` uit `services/PaidPatreonService.js`.
pub fn owner_status(conn: &Connection, cfg: &crate::config::Config, site_id: &str) -> rusqlite::Result<Value> {
    let Some(c) = get_owner_config(conn, cfg, site_id)? else {
        return Ok(json!({ "configured": false, "connected": false, "defaultMinCents": 0 }));
    };
    Ok(json!({
        "configured": c.client_id.is_some() && c.client_secret.is_some(),
        "connected": c.access_token.is_some() && c.campaign_id.is_some(),
        "clientId": c.client_id,
        "campaignId": c.campaign_id,
        "defaultMinCents": c.default_min_cents,
        "tokenExp": c.token_exp,
        "hasSecret": c.client_secret.is_some(),
        "patreonUrl": c.patreon_url,
    }))
}

/// `saveOwnerConfig(siteId, patch)` uit `services/PaidPatreonService.js`.
pub fn save_owner_config(
    conn: &Connection,
    cfg: &crate::config::Config,
    site_id: &str,
    patch: OwnerConfigPatch,
) -> Result<(), String> {
    let key = key_for(cfg.paid_secret.as_deref(), &cfg.database_path)
        .map_err(|_| "encryption key unavailable: cannot store Patreon secrets".to_owned())?;
    let cur = get_owner_config(conn, cfg, site_id).map_err(|e| e.to_string())?;
    let client_id = patch.client_id.or_else(|| cur.as_ref().and_then(|c| c.client_id.clone()));
    let client_secret = patch.client_secret.or_else(|| cur.as_ref().and_then(|c| c.client_secret.clone()));
    let campaign_id = patch.campaign_id.or_else(|| cur.as_ref().and_then(|c| c.campaign_id.clone()));
    let access_token = patch.access_token.or_else(|| cur.as_ref().and_then(|c| c.access_token.clone()));
    let refresh_token = patch.refresh_token.or_else(|| cur.as_ref().and_then(|c| c.refresh_token.clone()));
    let token_exp = patch.token_exp.or_else(|| cur.as_ref().map(|c| c.token_exp)).unwrap_or(0);
    let default_min_cents = patch.default_min_cents.or_else(|| cur.as_ref().map(|c| c.default_min_cents)).unwrap_or(0).max(0);
    let patreon_url = match patch.patreon_url {
        Some(v) => v,
        None => cur.and_then(|c| c.patreon_url),
    };
    let enc = |v: Option<String>| -> Result<Option<String>, String> {
        v.map(|s| encrypt_with(&key, &s)).transpose()
    };
    conn.execute(
        "INSERT INTO paid_patreon
          (site_id, client_id, client_secret_enc, campaign_id, access_token_enc, refresh_token_enc, token_exp, default_min_cents, patreon_url, updated_at)
          VALUES (?,?,?,?,?,?,?,?,?,CURRENT_TIMESTAMP)
         ON CONFLICT(site_id) DO UPDATE SET
          client_id=excluded.client_id, client_secret_enc=excluded.client_secret_enc,
          campaign_id=excluded.campaign_id, access_token_enc=excluded.access_token_enc,
          refresh_token_enc=excluded.refresh_token_enc, token_exp=excluded.token_exp,
          default_min_cents=excluded.default_min_cents, patreon_url=excluded.patreon_url, updated_at=CURRENT_TIMESTAMP",
        rusqlite::params![
            site_id,
            client_id,
            enc(client_secret)?,
            campaign_id,
            enc(access_token)?,
            enc(refresh_token)?,
            token_exp,
            default_min_cents,
            patreon_url,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// `forgetCreatorToken(siteId)`: het token en de campagne waar het bij hoorde
/// vergeten, de rest houden. Voor een andere client id: een token ververst
/// alleen bij de client die het uitgaf (shaer-bfa8).
pub fn forget_creator_token(conn: &Connection, site_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE paid_patreon SET access_token_enc = NULL, refresh_token_enc = NULL,
      token_exp = 0, campaign_id = NULL, updated_at = CURRENT_TIMESTAMP WHERE site_id = ?",
        [site_id],
    )?;
    Ok(())
}

pub const AUTHORIZE_URL: &str = "https://www.patreon.com/oauth2/authorize";

/// `authorizeUrl`: waar Patreon om toestemming vraagt. Patrons en de eigenaar
/// gaan door dezelfde deur met dezelfde redirect-URI (`/paid/callback`); de
/// getekende state houdt ze uit elkaar.
pub fn authorize_url(client_id: &str, redirect_uri: &str, scope: &str, state: &str) -> String {
    format!(
        "{AUTHORIZE_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}",
        js::encode_uri_component(client_id),
        js::encode_uri_component(redirect_uri),
        js::encode_uri_component(scope),
        js::encode_uri_component(state),
    )
}

pub const TOKEN_URL: &str = "https://www.patreon.com/api/oauth2/token";
pub const CAMPAIGNS_URL: &str = "https://www.patreon.com/api/oauth2/v2/campaigns";

/// Een antwoord van Patreon: status en body. De routes halen het met
/// `safe_fetch`; de toetsen bootsen Patreon na.
pub type Fetched = Result<(u16, Vec<u8>), String>;

/// `fetchCampaign`: de eigen campagne van dit token, met zijn openbare pagina.
/// `None` als het token geen campagne heeft of de vraag mislukt.
pub async fn fetch_campaign<F, Fut>(token: &str, fetch: &F) -> Option<(String, Option<String>)>
where
    F: Fn(&'static str, String, Vec<(String, String)>, Option<Vec<u8>>) -> Fut,
    Fut: Future<Output = Fetched>,
{
    let (status, body) = fetch("GET", format!("{CAMPAIGNS_URL}?fields%5Bcampaign%5D=url"), vec![("authorization".into(), format!("Bearer {token}"))], None)
        .await
        .ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let j: Value = serde_json::from_slice(&body).ok()?;
    let c = j.pointer("/data/0")?;
    let id = c.get("id").filter(|v| is_truthy(v))?;
    let url = c.pointer("/attributes/url").and_then(Value::as_str).filter(|u| u.starts_with("https://")).map(str::to_owned);
    Some((js::to_js_string(id), url))
}

/// Wat een geslaagde koppeling van Patreon meebrengt (shaer-bfa8).
pub struct OwnerConnect {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: i64,
    pub campaign_id: String,
    pub campaign_url: Option<String>,
}

/// Het eerste deel van `connectOwner`: de code inwisselen bij de eigen client
/// van de eigenaar en de campagne van het nieuwe token opvragen. De fout is de
/// code die `/admin/paid?fail=` toont: `token` of `no_campaign`.
pub async fn exchange_owner_code<F, Fut>(c: &OwnerConfig, code: &str, redirect_uri: &str, fetch: &F) -> Result<OwnerConnect, &'static str>
where
    F: Fn(&'static str, String, Vec<(String, String)>, Option<Vec<u8>>) -> Fut,
    Fut: Future<Output = Fetched>,
{
    let (Some(client_id), Some(client_secret)) = (&c.client_id, &c.client_secret) else {
        return Err("unconfigured");
    };
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("client_id", client_id)
        .append_pair("client_secret", client_secret)
        .append_pair("redirect_uri", redirect_uri)
        .finish();
    let headers = vec![("content-type".into(), "application/x-www-form-urlencoded".into())];
    let (status, body) = fetch("POST", TOKEN_URL.to_owned(), headers, Some(form.into_bytes())).await.map_err(|_| "token")?;
    if !(200..300).contains(&status) {
        return Err("token");
    }
    let tok: Value = serde_json::from_slice(&body).map_err(|_| "token")?;
    let access_token = match tok.get("access_token") {
        Some(v) if is_truthy(v) => js::to_js_string(v),
        _ => return Err("token"),
    };
    let (campaign_id, campaign_url) = fetch_campaign(&access_token, fetch).await.ok_or("no_campaign")?;
    let refresh_token = tok.get("refresh_token").filter(|v| is_truthy(v)).map(js::to_js_string);
    // `parseInt(tok.expires_in, 10) || 0`
    let expires_in = tok.get("expires_in").map(|v| js::parse_int(&js::to_js_string(v))).filter(|n| n.is_finite()).unwrap_or(0.0) as i64;
    Ok(OwnerConnect { access_token, refresh_token, expires_in, campaign_id, campaign_url })
}

/// Het tweede deel van `connectOwner`: pas als alles lukte wordt er iets
/// bewaard. Geen refresh-token van een eerdere koppeling blijft achter, en een
/// pagina die de eigenaar zelf gaf wint van die van de campagne.
pub fn store_owner_connect(conn: &Connection, cfg: &crate::config::Config, site_id: &str, got: OwnerConnect) -> Result<(), String> {
    let own_url = get_owner_config(conn, cfg, site_id).map_err(|e| e.to_string())?.and_then(|c| c.patreon_url);
    forget_creator_token(conn, site_id).map_err(|e| e.to_string())?;
    let keep_url = own_url.is_some() || got.campaign_url.is_none();
    save_owner_config(
        conn,
        cfg,
        site_id,
        OwnerConfigPatch {
            client_id: None,
            client_secret: None,
            campaign_id: Some(got.campaign_id),
            access_token: Some(got.access_token),
            refresh_token: got.refresh_token,
            token_exp: Some(jiff::Timestamp::now().as_second() + got.expires_in),
            default_min_cents: None,
            patreon_url: if keep_url { None } else { Some(got.campaign_url) },
        },
    )
}

/// `disconnect(siteId)` uit `services/PaidPatreonService.js`.
pub fn disconnect_owner_config(conn: &Connection, site_id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM paid_patreon WHERE site_id = ?", [site_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Patreon zoals de koppeling hem ziet: een token-eindpunt en /campaigns.
    /// Houdt bij wat er gevraagd werd.
    struct NepPatreon {
        token: (u16, Value),
        campaigns: Value,
        calls: Mutex<Vec<(String, Vec<(String, String)>, Option<String>)>>,
    }

    impl NepPatreon {
        fn new() -> Self {
            NepPatreon {
                token: (200, json!({ "access_token": "new-acc", "refresh_token": "new-ref", "expires_in": 2678400 })),
                campaigns: json!({ "data": [{ "type": "campaign", "id": "777", "attributes": { "url": "https://www.patreon.com/maker" } }] }),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn fetch(&self) -> impl Fn(&'static str, String, Vec<(String, String)>, Option<Vec<u8>>) -> std::future::Ready<Fetched> + '_ {
            move |_, url, headers, body| {
                self.calls.lock().unwrap().push((url.clone(), headers, body.map(|b| String::from_utf8(b).unwrap())));
                std::future::ready(if url.starts_with(TOKEN_URL) {
                    Ok((self.token.0, serde_json::to_vec(&self.token.1).unwrap()))
                } else if url.starts_with(CAMPAIGNS_URL) {
                    Ok((200, serde_json::to_vec(&self.campaigns).unwrap()))
                } else {
                    Ok((404, b"{}".to_vec()))
                })
            }
        }
    }

    fn eigen(client: bool) -> OwnerConfig {
        OwnerConfig {
            client_id: client.then(|| "cid".into()),
            client_secret: client.then(|| "geheim".into()),
            campaign_id: None,
            access_token: None,
            refresh_token: None,
            token_exp: 0,
            default_min_cents: 0,
            patreon_url: None,
        }
    }

    #[tokio::test]
    async fn koppelen_wisselt_de_code_bij_de_eigen_client_en_vraagt_de_campagne() {
        let p = NepPatreon::new();
        let got = exchange_owner_code(&eigen(true), "de-code", "https://test.example/paid/callback", &p.fetch()).await.unwrap();
        assert_eq!((got.access_token.as_str(), got.refresh_token.as_deref(), got.expires_in), ("new-acc", Some("new-ref"), 2678400));
        assert_eq!((got.campaign_id.as_str(), got.campaign_url.as_deref()), ("777", Some("https://www.patreon.com/maker")));
        let calls = p.calls.lock().unwrap();
        let form: Vec<(String, String)> = url::form_urlencoded::parse(calls[0].2.as_deref().unwrap().as_bytes()).into_owned().collect();
        let want = [("grant_type", "authorization_code"), ("code", "de-code"), ("client_id", "cid"), ("client_secret", "geheim"), ("redirect_uri", "https://test.example/paid/callback")];
        assert_eq!(form, want.map(|(k, v)| (k.to_owned(), v.to_owned())));
        assert_eq!(calls[1].0, "https://www.patreon.com/api/oauth2/v2/campaigns?fields%5Bcampaign%5D=url");
        assert_eq!(calls[1].1, [("authorization".to_owned(), "Bearer new-acc".to_owned())], "/campaigns met het NIEUWE token");
    }

    #[tokio::test]
    async fn weigeren_zonder_client_een_afgewezen_code_of_geen_campagne() {
        let p = NepPatreon::new();
        assert_eq!(exchange_owner_code(&eigen(false), "c", "r", &p.fetch()).await.err(), Some("unconfigured"));
        let mut p = NepPatreon::new();
        p.token = (401, json!({ "error": "invalid_grant" }));
        assert_eq!(exchange_owner_code(&eigen(true), "c", "r", &p.fetch()).await.err(), Some("token"));
        let mut p = NepPatreon::new();
        p.token = (200, json!({ "refresh_token": "x" }));
        assert_eq!(exchange_owner_code(&eigen(true), "c", "r", &p.fetch()).await.err(), Some("token"));
        let mut p = NepPatreon::new();
        p.campaigns = json!({ "data": [] });
        assert_eq!(exchange_owner_code(&eigen(true), "c", "r", &p.fetch()).await.err(), Some("no_campaign"));
        // Een pagina die geen https is telt niet; zonder refresh-token geen refresh-token.
        let mut p = NepPatreon::new();
        p.token = (200, json!({ "access_token": "nieuw", "expires_in": "60" }));
        p.campaigns = json!({ "data": [{ "id": 5, "attributes": { "url": "http://x" } }] });
        let got = exchange_owner_code(&eigen(true), "c", "r", &p.fetch()).await.unwrap();
        assert_eq!((got.refresh_token, got.expires_in, got.campaign_id.as_str(), got.campaign_url), (None, 60, "5", None));
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn scrypt_volgens_rfc_7914() {
        let mut out = [0u8; 64];
        scrypt(b"", b"", 16, 1, 1, &mut out);
        assert_eq!(
            hex(&out),
            "77d6576238657b203b19ca42c18a0497f16b4844e3074ae8dfdffa3fede21442fcd0069ded0948f8326a753a0fc81f17e8d3e0fb2e0d3628cf35e20c38d18906"
        );
        scrypt(b"password", b"NaCl", 1024, 8, 16, &mut out);
        assert_eq!(
            hex(&out),
            "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
        );
    }

    #[test]
    fn het_geheim_uit_de_omgeving_of_de_file() {
        let dir = std::env::temp_dir().join(format!("klonkt-paid-{}", std::process::id()));
        let db = dir.join("sub/db.sqlite");
        assert_eq!(resolve_secret(Some("zestien-tekens-!"), &db).unwrap(), "zestien-tekens-!");
        // Te kort: dan de file, die er nog niet is en dus gemaakt wordt.
        let made = resolve_secret(Some("kort"), &db).unwrap();
        assert_eq!(made.len(), 44, "32 bytes in base64");
        let file = dir.join("sub/.paid-secret");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), made);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(resolve_secret(None, &db).unwrap(), made, "de tweede keer dezelfde");
        std::fs::write(&file, "  een-bestaand-geheim-van-node \n").unwrap();
        assert_eq!(resolve_secret(None, &db).unwrap(), "een-bestaand-geheim-van-node");
        std::fs::write(&file, "te kort").unwrap();
        assert_ne!(resolve_secret(None, &db).unwrap(), "te kort", "te kort wordt overschreven");
        assert_eq!(key_file_path(Path::new(":memory:")), PathBuf::from("storage/.paid-secret"));
        assert_eq!(key_file_path(Path::new("db.sqlite")), PathBuf::from("./.paid-secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tekenen_en_controleren() {
        let key = PaidKey(*b"0123456789abcdef0123456789abcdef");
        let mut payload = Map::new();
        payload.insert("site".into(), json!("kid"));
        payload.insert("exp".into(), json!(1));
        let token = sign_blob_with(&key, &payload, 2_000_000_000.0, "00ff");
        let out = verify_blob_with(&key, &token, 1_000_000_000_000.0).unwrap();
        assert_eq!(js::stringify(&out), r#"{"site":"kid","exp":2000000000,"nonce":"00ff"}"#, "exp houdt zijn plek");
        assert_eq!(verify_blob_with(&key, &token, 2_000_000_000_001.0), None, "verlopen");
        assert_eq!(verify_blob_with(&key, &format!("{token}.extra"), 0.0), Some(out));
        assert_eq!(verify_blob_with(&key, &token.replace('.', ".x"), 0.0), None);
        assert_eq!(verify_blob_with(&PaidKey([7; 32]), &token, 0.0), None, "een andere sleutel");
    }
}
