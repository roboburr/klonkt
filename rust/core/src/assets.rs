//! De URL van een bestand onder `/assets`, met de inhoud als versie, zoals
//! `services/AssetUrl.js` in Node hem maakt.
//!
//! `/assets` staat buiten ontwikkeling een jaar in de cache. Een bestand
//! bereikt een terugkerende bezoeker dus alleen via een nieuwe URL. De versie
//! is de eerste tien tekens van de sha256 van de inhoud: alleen wat echt
//! veranderd is krijgt een nieuwe URL, en er is geen nummer om op te hogen.
//!
//! De hash wordt per bestand onthouden en alleen opnieuw berekend als de
//! grootte of de wijzigtijd verschuift. Een `git pull` die alleen assets raakt,
//! komt zo zonder herstart mee.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const PREFIX: &str = "/assets/";
const LENGTH: usize = 10;

struct Known {
    modified: Option<SystemTime>,
    size: u64,
    hash: String,
}

/// De map met de assets en wat er van elk bestand onthouden is.
pub struct Assets {
    root: PathBuf,
    known: Mutex<HashMap<PathBuf, Known>>,
    missing: Mutex<HashSet<String>>,
}

static ASSETS: OnceLock<Assets> = OnceLock::new();

/// Zet de map met de assets; de eerste aanroep telt.
pub fn init(root: &Path) {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let _ = ASSETS.set(Assets { root: lexical(&root), known: Mutex::default(), missing: Mutex::default() });
}

fn assets() -> &'static Assets {
    ASSETS.get_or_init(|| {
        let root = std::path::absolute("src/assets").unwrap_or_else(|_| PathBuf::from("src/assets"));
        Assets { root: lexical(&root), known: Mutex::default(), missing: Mutex::default() }
    })
}

/// `path.resolve` zonder het bestandssysteem: `.` en `..` weggewerkt.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl Assets {
    /// Het bestand achter een URL-pad, alleen binnen de map met assets.
    fn file(&self, url: &str) -> Option<PathBuf> {
        let rel = url.strip_prefix(PREFIX)?;
        let rel = rel.split(['?', '#']).next().unwrap_or_default();
        let full = lexical(&self.root.join(rel));
        (full.starts_with(&self.root) && full != self.root).then_some(full)
    }

    fn hash(&self, url: &str) -> String {
        let Some(full) = self.file(url) else { return String::new() };
        let Ok(meta) = std::fs::metadata(&full) else {
            if self.missing.lock().unwrap().insert(url.to_owned()) {
                eprintln!("[assets] bestaat niet: {url}");
            }
            return String::new();
        };
        let modified = meta.modified().ok();
        if let Some(k) = self.known.lock().unwrap().get(&full) {
            if k.modified == modified && k.size == meta.len() {
                return k.hash.clone();
            }
        }
        let Ok(bytes) = std::fs::read(&full) else { return String::new() };
        let digest = Sha256::digest(&bytes);
        let hash: String = digest.iter().map(|b| format!("{b:02x}")).collect::<String>()[..LENGTH].to_owned();
        self.known.lock().unwrap().insert(full, Known { modified, size: meta.len(), hash: hash.clone() });
        hash
    }
}

/// De versie van een asset: de eerste tekens van de sha256 van zijn inhoud,
/// of niets als het bestand er niet is.
pub fn asset_hash(url: &str) -> String {
    assets().hash(url)
}

/// `/assets/js/audio-player.js` -> `/assets/js/audio-player.js?v=3f9c0a1b2d`.
pub fn asset_url(url: &str) -> String {
    let hash = asset_hash(url);
    if hash.is_empty() { url.to_owned() } else { format!("{url}?v={hash}") }
}

/// De importmap voor alle modules: elk bestand in `js/mod` en `js/shared`
/// naar zijn eigen geversioneerde URL, op naam gesorteerd.
pub fn module_imports() -> Map<String, Value> {
    let mut imports = Map::new();
    for dir in ["js/mod", "js/shared"] {
        let Ok(entries) = std::fs::read_dir(assets().root.join(dir)) else { continue };
        let mut names: Vec<String> =
            entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.ends_with(".js")).collect();
        names.sort();
        for name in names {
            let url = format!("{PREFIX}{dir}/{name}");
            imports.insert(url.clone(), Value::from(asset_url(&url)));
        }
    }
    imports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_hash_van_de_inhoud() {
        let dir = std::env::temp_dir().join(format!("klonkt-assets-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("js/mod")).unwrap();
        std::fs::write(dir.join("js/mod/a.js"), "abc").unwrap();
        let a = Assets { root: lexical(&dir), known: Mutex::default(), missing: Mutex::default() };
        // sha256("abc") begint met ba7816bf8f.
        assert_eq!(a.hash("/assets/js/mod/a.js"), "ba7816bf8f");
        assert_eq!(a.hash("/assets/js/mod/a.js?x=1"), "ba7816bf8f");
        assert_eq!(a.hash("/assets/../../etc/passwd"), "");
        assert_eq!(a.hash("/assets/js/mod/weg.js"), "");
        assert_eq!(a.hash("/elders/a.js"), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
