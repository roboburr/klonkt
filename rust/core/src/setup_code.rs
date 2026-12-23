//! `SetupCode.js`: de instelcode. Wie de server beheert maakt het eerste
//! account (shaer-jrnb).
//!
//! Op een verse Klonkt werd de eerste die `/auth/register` invulde eigenaar,
//! en bots lezen mee met nieuwe certificaten. Nu vraagt de pagina om een code
//! die alleen te zien is voor wie bij de server kan: in het log, en in
//! `.setup-code` naast de database. Dat bestand lezen de installerscripts
//! (`scripts/klonkt-setup-link.sh`), dus Rust schrijft het op dezelfde plek en
//! in dezelfde vorm als Node: `XXXX-XXXX-XXXX` en een regelovergang, modus 0600.
//!
//! De code geldt zolang er geen enkel account is, en verdwijnt daarna. Met
//! `KLONKT_SETUP_CODE` kies je hem zelf, voor een onbemande installatie.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::{js, random};

/// Zonder I, L, O en U: niet te verwarren bij het overtikken. 32 tekens, dus
/// twaalf stuks is 60 bits.
const TEKENS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LENGTE: usize = 12;
const MINIMUM: usize = 8;

/// `onthouden` uit Node, per bestand: in de toetsen draaien meerdere servers
/// in één proces.
static ONTHOUDEN: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());

/// `kaal`: hoofdletters, en alleen cijfers en letters.
fn kaal(v: &str) -> String {
    v.to_uppercase().chars().filter(|c| c.is_ascii_digit() || c.is_ascii_uppercase()).collect()
}

/// `mooi`: in groepjes van vier, met streepjes.
fn mooi(v: &str) -> String {
    v.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// `.setup-code` naast de database, zoals `path.dirname(DATABASE_PATH)`.
pub fn code_file(cfg: &Config) -> PathBuf {
    cfg.database_path.parent().unwrap_or(Path::new("")).join(".setup-code")
}

/// De zelfgekozen code, als hij lang genoeg is.
fn eigen(cfg: &Config) -> Option<String> {
    let raw = cfg.setup_code.as_deref()?;
    (kaal(raw).len() >= MINIMUM).then(|| js::trim(raw).to_owned())
}

/// `isSetupMode()`: nog geen enkel account.
pub fn is_setup_mode(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get::<_, i64>(0)).map(|c| c == 0)
}

/// `setupCode()`: de geldige code, of `None` als er al een account is. Maakt
/// hem de eerste keer, en bewaart hem dan in `.setup-code`.
pub fn setup_code(conn: &Connection, cfg: &Config) -> rusqlite::Result<Option<String>> {
    if !is_setup_mode(conn)? {
        return Ok(None);
    }
    if let Some(code) = eigen(cfg) {
        return Ok(Some(code));
    }
    let file = code_file(cfg);
    let mut memo = ONTHOUDEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(code) = memo.get(&file) {
        return Ok(Some(code.clone()));
    }
    if let Ok(text) = std::fs::read_to_string(&file) {
        let bewaard = kaal(&text);
        if bewaard.len() == LENGTE {
            let code = mooi(&bewaard);
            memo.insert(file, code.clone());
            return Ok(Some(code));
        }
    }
    let code = mooi(&random::bytes::<LENGTE>().iter().map(|b| TEKENS[(b & 31) as usize] as char).collect::<String>());
    memo.insert(file.clone(), code.clone());
    if let Err(e) = write_code(&file, &code) {
        // Een alleen-lezen map: de code staat nog in het log, en is na een
        // herstart een andere. Nooit een reden om de pagina open te zetten.
        tracing::warn!("[setup-code] niet bewaard: {e}");
    }
    Ok(Some(code))
}

fn write_code(file: &Path, code: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    opts.open(file)?.write_all(format!("{code}\n").as_bytes())
}

/// `checkSetupCode`: klopt deze code? Hoofdletters, streepjes en spaties maken
/// niet uit. Wat geen tekst is (twee keer hetzelfde veld) klopt nooit.
pub fn check_setup_code(conn: &Connection, cfg: &Config, input: Option<&Value>) -> rusqlite::Result<bool> {
    let goed = kaal(setup_code(conn, cfg)?.as_deref().unwrap_or(""));
    let gegeven = match input {
        Some(Value::String(s)) => kaal(s),
        _ => String::new(),
    };
    if goed.is_empty() || gegeven.is_empty() {
        return Ok(false);
    }
    let (a, b) = (Sha256::digest(goed.as_bytes()), Sha256::digest(gegeven.as_bytes()));
    Ok(a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0)
}

/// `checkSetupCode(x) ? formText(x) : ''`: wat de pagina als verborgen veld
/// meegeeft.
/// Zoals in Node maakt dit de code als hij er nog niet is, ook zonder invoer.
pub fn form_code(conn: &Connection, cfg: &Config, input: Option<&Value>) -> rusqlite::Result<String> {
    Ok(match input {
        Some(Value::String(s)) if check_setup_code(conn, cfg, input)? => s.clone(),
        _ => {
            setup_code(conn, cfg)?;
            String::new()
        }
    })
}

/// `clearSetupCode`: het eerste account bestaat, de code is op.
pub fn clear_setup_code(cfg: &Config) {
    let file = code_file(cfg);
    ONTHOUDEN.lock().unwrap_or_else(|e| e.into_inner()).remove(&file);
    let _ = std::fs::remove_file(&file);
}

/// `announceSetupCode`: bij het opstarten de link tonen zolang er niemand is,
/// en anders opruimen.
pub fn announce(conn: &Connection, cfg: &Config, base_url: &str) {
    let code = match setup_code(conn, cfg) {
        Ok(Some(code)) => code,
        Ok(None) => return clear_setup_code(cfg),
        Err(e) => {
            tracing::warn!("[setup-code] {e}");
            return;
        }
    };
    if cfg.setup_code.as_deref().is_some_and(|raw| kaal(raw).len() < MINIMUM) {
        eprintln!("⚠️  KLONKT_SETUP_CODE is shorter than {MINIMUM} characters and is ignored.");
    }
    println!("🔐 No account yet. Create the administrator with this link:");
    println!("   {base_url}/auth/register?code={}", js::encode_uri_component(&code));
    if eigen(cfg).is_none() {
        let file = code_file(cfg);
        let shown = std::path::absolute(&file).unwrap_or(file);
        println!("   (the code is also in {})", shown.display());
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kaal_en_mooi_zoals_node() {
        assert_eq!(kaal(" ab-c d\u{df}9 "), "ABCDSS9");
        assert_eq!(mooi("ABCDEFGHJKMN"), "ABCD-EFGH-JKMN");
        assert_eq!(mooi("ABCDE"), "ABCD-E");
    }

    #[test]
    fn het_bestand_staat_naast_de_database() {
        let cfg = Config::from_lookup(|k| (k == "DATABASE_PATH").then(|| "/var/lib/klonkt/a/db.sqlite".to_owned()));
        assert_eq!(code_file(&cfg), Path::new("/var/lib/klonkt/a/.setup-code"));
        let cfg = Config::from_lookup(|_| None);
        assert_eq!(code_file(&cfg), Path::new("storage/.setup-code"));
        let cfg = Config::from_lookup(|k| (k == "DATABASE_PATH").then(|| ":memory:".to_owned()));
        assert_eq!(code_file(&cfg), Path::new(".setup-code"));
    }
}
