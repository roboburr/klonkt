//! De lay-outpakketten (experimental/theme): `listLayouts` en `getLayout` uit
//! services/ThemeService.js, voor wat de actor erover zegt.
//!
//! Zoals in Node één keer gelezen per proces: een pakket verandert niet terwijl
//! de server draait.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};

use regex::Regex;
use serde_json::Value;

use crate::js;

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
        self.layouts.get_or_init(|| read_layouts(&self.dir)).iter().find(|m| m.id == id)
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
        let themes = Themes::new(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../src/themes")));
        let m = themes.get("sidebar").expect("het meegeleverde pakket");
        assert_eq!(m.contract, 1.0);
        assert!(themes.get("bestaat-niet").is_none());
    }
}
