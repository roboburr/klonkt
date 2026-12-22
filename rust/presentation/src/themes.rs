//! De lay-outpakketten (experimental/theme): `listLayouts` en `getLayout` uit
//! services/ThemeService.js, voor wat de actor erover zegt.
//!
//! Zoals in Node één keer gelezen per proces: een pakket verandert niet terwijl
//! de server draait.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::js;

/// Gecureerde accentkleuren (`ThemeService.ACCENTS`).
pub const ACCENTS: [(&str, &str, &str); 10] = [
    ("klonkt", "Klonkt-geel", "#e8b04b"),
    ("red", "Candy-rood", "#e11d48"),
    ("amber", "Amber", "#d97706"),
    ("forest", "Groen", "#16a34a"),
    ("teal", "Turquoise", "#0d9488"),
    ("ocean", "Blauw", "#2563eb"),
    ("indigo", "Indigo", "#4f46e5"),
    ("violet", "Violet", "#7c3aed"),
    ("plum", "Magenta", "#c026d3"),
    ("pink", "Roze", "#db2777"),
];

pub fn list_palettes() -> Vec<Value> {
    vec![
        json!({ "key": "klonkt", "name": "Klonkt", "light": { "paper": "#ffffff", "ink": "#09090b", "accent": "#c98a2a" }, "dark": { "paper": "#0a0a0a", "ink": "#fafafa", "accent": "#e8b04b" } }),
        json!({ "key": "forest", "name": "Forest", "light": { "paper": "#f2f6ed", "ink": "#1a2e15", "accent": "#4d7c2a" }, "dark": { "paper": "#0d1f12", "ink": "#dcf2d0", "accent": "#6fae3f" } }),
        json!({ "key": "ocean", "name": "Ocean", "light": { "paper": "#eef4fb", "ink": "#0f2942", "accent": "#1d6fe0" }, "dark": { "paper": "#081726", "ink": "#d6e8fb", "accent": "#5ba0f5" } }),
        json!({ "key": "teal", "name": "Teal", "light": { "paper": "#ecf7f5", "ink": "#0c2e2a", "accent": "#0d9488" }, "dark": { "paper": "#06201d", "ink": "#d4f2ec", "accent": "#2dd4bf" } }),
        json!({ "key": "lilac", "name": "Lilac", "light": { "paper": "#faf4fb", "ink": "#2a1830", "accent": "#a855f7" }, "dark": { "paper": "#170a1c", "ink": "#f3e2f7", "accent": "#c084fc" } }),
        json!({ "key": "sunset", "name": "Sunset", "light": { "paper": "#fdf4f3", "ink": "#2e1618", "accent": "#d6477f" }, "dark": { "paper": "#1f0a14", "ink": "#fce7f3", "accent": "#f06fa3" } }),
        json!({ "key": "candy", "name": "Candy", "light": { "paper": "#fdf1f3", "ink": "#3a1018", "accent": "#e11d48" }, "dark": { "paper": "#220810", "ink": "#fde0e6", "accent": "#fb6f8b" } }),
        json!({ "key": "amber", "name": "Amber", "light": { "paper": "#fdf6e9", "ink": "#3a2a0c", "accent": "#d97706" }, "dark": { "paper": "#221a08", "ink": "#fdeecb", "accent": "#f0a93a" } }),
    ]
}

pub fn list_accents() -> Vec<Value> {
    ACCENTS
        .iter()
        .map(|(k, n, c)| json!({ "key": k, "name": n, "color": c }))
        .collect()
}

pub fn validate_accent(hex: &str) -> Option<&'static str> {
    let t = hex.trim().to_ascii_lowercase();
    ACCENTS.iter().find(|(_, _, c)| c.eq_ignore_ascii_case(&t)).map(|(_, _, c)| *c)
}

/// `LAYOUT_CONTRACT`: het contract dat deze Klonkt kent.
pub const LAYOUT_CONTRACT: f64 = 1.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub id: String,
    pub name: String,
    pub version: String,
    pub contract: f64,
    pub stylesheet: String,
}

impl Layout {
    /// `layoutStylesheetUrl(m)`.
    pub fn stylesheet_url(&self) -> String {
        format!("/themes/{}/{}/{}", self.id, self.version, self.stylesheet)
    }

    /// `layoutManifestUrl(m)`.
    pub fn manifest_url(&self) -> String {
        format!("/themes/{}/{}/theme.json", self.id, self.version)
    }
}

/// `isLayoutId(id)`: een naam en geen pad.
pub fn is_layout_id(id: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9.-]{0,63}$").unwrap());
    RE.is_match(id) && !id.contains("..")
}

/// `validateLayoutManifest(m, dirName)`, met de reden in de log.
fn validate(m: &Value, dir_name: &str) -> Option<Layout> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$").unwrap());
    static STYLESHEET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z0-9][a-z0-9._-]*\.css$").unwrap());
    let fout = |waarom: String| {
        tracing::warn!("[theme] {dir_name}: {waarom}");
        None
    };
    let Some(m) = m.as_object() else { return fout("geen geldige theme.json".into()) };
    let id = m.get("id").and_then(Value::as_str).filter(|id| is_layout_id(id));
    let Some(id) = id else {
        return fout(format!("ongeldig id {}", m.get("id").map(js::stringify).unwrap_or_else(|| "undefined".into())));
    };
    if id != dir_name {
        return fout(format!("id {id} hoort in een map met die naam"));
    }
    let Some(name) = m.get("name").and_then(Value::as_str).filter(|n| !js::trim(n).is_empty()) else {
        return fout("naam ontbreekt".into());
    };
    let Some(version) = m.get("version").and_then(Value::as_str).filter(|v| VERSION.is_match(v)) else {
        return fout("versie is geen x.y.z".into());
    };
    let contract = m.get("contract").and_then(Value::as_f64);
    if contract != Some(LAYOUT_CONTRACT) {
        let gezien = m.get("contract").map(js::stringify).unwrap_or_else(|| "undefined".into());
        return fout(format!("contract {gezien}, deze Klonkt kent 1"));
    }
    let Some(stylesheet) = m.get("stylesheet").and_then(Value::as_str).filter(|s| STYLESHEET.is_match(s)) else {
        return fout("stylesheet ontbreekt of is geen bestandsnaam".into());
    };
    Some(Layout {
        id: id.to_owned(),
        name: js::slice_utf16(js::trim(name), 80).to_owned(),
        version: version.to_owned(),
        contract: LAYOUT_CONTRACT,
        stylesheet: stylesheet.to_owned(),
    })
}

fn read_layouts(dir: &Path) -> Vec<Layout> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) || !is_layout_id(&name) {
            continue;
        }
        let raw = std::fs::read_to_string(entry.path().join("theme.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let Some(raw) = raw else {
            tracing::warn!("[theme] {name}: theme.json onleesbaar");
            continue;
        };
        let Some(m) = validate(&raw, &name) else { continue };
        if !entry.path().join(&m.stylesheet).exists() {
            tracing::warn!("[theme] {name}: {} ontbreekt", m.stylesheet);
            continue;
        }
        out.push(m);
    }
    out
}

/// De pakketten in een map, gelezen bij de eerste vraag.
#[derive(Debug)]
pub struct Themes {
    dir: PathBuf,
    layouts: OnceLock<Vec<Layout>>,
}

impl Themes {
    pub fn new(dir: PathBuf) -> Themes {
        Themes { dir, layouts: OnceLock::new() }
    }

    /// `getLayout(id)`.
    pub fn get(&self, id: &str) -> Option<&Layout> {
        if !is_layout_id(id) {
            return None;
        }
        self.list().iter().find(|m| m.id == id)
    }

    /// `listLayouts()`.
    pub fn list(&self) -> &[Layout] {
        self.layouts.get_or_init(|| read_layouts(&self.dir))
    }

    pub fn list_json(&self) -> Vec<Value> {
        self.list()
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "name": m.name,
                    "version": m.version,
                    "contract": m.contract,
                    "stylesheet": m.stylesheet,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn een_id_is_een_naam_en_geen_pad() {
        assert!(is_layout_id("sidebar"));
        assert!(is_layout_id("a.b-c"));
        assert!(!is_layout_id("../x"));
        assert!(!is_layout_id("a..b"));
        assert!(!is_layout_id("Sidebar"));
        assert!(!is_layout_id(""));
    }

    #[test]
    fn een_manifest_moet_kloppen() {
        let goed = json!({ "id": "x", "name": " X ", "version": "1.2.3", "contract": 1, "stylesheet": "x.css" });
        let m = validate(&goed, "x").unwrap();
        assert_eq!((m.name.as_str(), m.manifest_url()), ("X", "/themes/x/1.2.3/theme.json".into()));
        assert!(validate(&goed, "y").is_none(), "id en map horen gelijk");
        let mut fout = goed.clone();
        fout["contract"] = json!(2);
        assert!(validate(&fout, "x").is_none());
        let mut fout = goed.clone();
        fout["version"] = json!("1.2");
        assert!(validate(&fout, "x").is_none());
        let mut fout = goed;
        fout["stylesheet"] = json!("../x.css");
        assert!(validate(&fout, "x").is_none());
    }

    #[test]
    fn de_pakketten_uit_de_repo() {
        let themes = Themes::new(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../src/themes")));
        let m = themes.get("sidebar").expect("het meegeleverde pakket");
        assert_eq!(m.contract, 1.0);
        assert!(themes.get("bestaat-niet").is_none());
    }
}
