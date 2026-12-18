//! De gethematiseerde og-afbeelding (`GET /og/:slug.png`, 1200x630 PNG) uit
//! `routes/og.js` en `services/OgImageService.js`: getekend met `resvg` en het
//! Fraunces-font, en bewaard in `<data>/og/<sleutel>.png`. Staat hij daar al
//! (bijv. door Node getekend), dan gaan die bytes direct terug.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;
use resvg::{tiny_skia, usvg};
use rusqlite::{Connection, OptionalExtension};
use sha1::{Digest, Sha1};

use crate::app::AppState;
use crate::http::reply::Reply;
use crate::js;
use crate::row::JsRow;

const TEMPLATE_VERSION: u8 = 1;
const OG_WIDTH: u32 = 1200;

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
struct PaletteVariant {
    paper: &'static str,
    ink: &'static str,
    accent: &'static str,
}

#[derive(Clone, Copy, Debug)]
struct Palette {
    name: &'static str,
    light: PaletteVariant,
    dark: PaletteVariant,
}

/// De acht kleurenpaletten uit `ThemeService.PALETTES`.
const PALETTES: &[Palette] = &[
    Palette {
        name: "klonkt",
        light: PaletteVariant { paper: "#ffffff", ink: "#09090b", accent: "#c98a2a" },
        dark: PaletteVariant { paper: "#0a0a0a", ink: "#fafafa", accent: "#e8b04b" },
    },
    Palette {
        name: "forest",
        light: PaletteVariant { paper: "#f2f6ed", ink: "#1a2e15", accent: "#4d7c2a" },
        dark: PaletteVariant { paper: "#0d1f12", ink: "#dcf2d0", accent: "#6fae3f" },
    },
    Palette {
        name: "ocean",
        light: PaletteVariant { paper: "#eef4fb", ink: "#0f2942", accent: "#1d6fe0" },
        dark: PaletteVariant { paper: "#081726", ink: "#d6e8fb", accent: "#5ba0f5" },
    },
    Palette {
        name: "teal",
        light: PaletteVariant { paper: "#ecf7f5", ink: "#0c2e2a", accent: "#0d9488" },
        dark: PaletteVariant { paper: "#06201d", ink: "#d4f2ec", accent: "#2dd4bf" },
    },
    Palette {
        name: "lilac",
        light: PaletteVariant { paper: "#faf4fb", ink: "#2a1830", accent: "#a855f7" },
        dark: PaletteVariant { paper: "#170a1c", ink: "#f3e2f7", accent: "#c084fc" },
    },
    Palette {
        name: "sunset",
        light: PaletteVariant { paper: "#fdf4f3", ink: "#2e1618", accent: "#d6477f" },
        dark: PaletteVariant { paper: "#1f0a14", ink: "#fce7f3", accent: "#f06fa3" },
    },
    Palette {
        name: "candy",
        light: PaletteVariant { paper: "#fdf1f3", ink: "#3a1018", accent: "#e11d48" },
        dark: PaletteVariant { paper: "#220810", ink: "#fde0e6", accent: "#fb6f8b" },
    },
    Palette {
        name: "amber",
        light: PaletteVariant { paper: "#fdf6e9", ink: "#3a2a0c", accent: "#d97706" },
        dark: PaletteVariant { paper: "#221a08", ink: "#fdeecb", accent: "#f0a93a" },
    },
];

/// De eenmalig geladen fontdatabase (`assets/fonts/fraunces-og.ttf`) per AppState.
#[derive(Debug)]
pub struct FontCache {
    assets_dir: PathBuf,
    loaded: OnceLock<Option<(Arc<usvg::fontdb::Database>, String)>>,
}

impl FontCache {
    pub fn new(assets_dir: PathBuf) -> Self {
        Self { assets_dir, loaded: OnceLock::new() }
    }

    fn get(&self) -> Option<(Arc<usvg::fontdb::Database>, String)> {
        self.loaded
            .get_or_init(|| {
                let bytes = std::fs::read(self.assets_dir.join("fonts/fraunces-og.ttf")).ok()?;
                let mut db = usvg::fontdb::Database::new();
                db.load_font_data(bytes);
                let family = db.faces().next()?.families.first()?.0.clone();
                db.set_serif_family(&family);
                db.set_sans_serif_family(&family);
                Some((Arc::new(db), family))
            })
            .clone()
    }
}

/// De ruwe `:slug`-parameter uit `/og/:slug.png` (buiten hoofdletters om), of
/// `None` als het pad niet bij de og-router hoort (bijv. `/og/.png` of een subpad).
pub fn raw_slug(path: &str) -> Option<&str> {
    let path = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    let prefix = path.get(..3)?;
    if !prefix.eq_ignore_ascii_case("/og") {
        return None;
    }
    let rest = path[3..].strip_prefix('/')?;
    if rest.contains('/') || rest.len() <= 4 {
        return None;
    }
    let (slug, ext) = rest.split_at(rest.len() - 4);
    ext.eq_ignore_ascii_case(".png").then_some(slug)
}

/// `GET /og/:slug.png`.
pub fn card(conn: &Connection, state: &AppState, slug: &str) -> rusqlite::Result<Reply> {
    let not_found = || Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
    let site = conn
        .query_row(
            "SELECT slug, title, tagline, description, palette, accent, theme_override, og_theme FROM sites WHERE slug = ?",
            [slug],
            JsRow::from_row,
        )
        .optional();
    let Ok(Some(site)) = site else {
        return not_found();
    };
    let Some(png) = og_image_for(state, &site) else {
        return not_found();
    };
    Ok(Reply::new()
        .content_type("image/png")
        .cache_control("public, max-age=86400")
        .send_bytes(png))
}

fn find_palette(name: Option<&str>) -> (&'static str, &'static Palette) {
    if let Some(n) = name
        && let Some(p) = PALETTES.iter().find(|p| p.name == n)
    {
        return (p.name, p);
    }
    ("klonkt", &PALETTES[0])
}

fn variant(palette: &Palette, theme: &str) -> PaletteVariant {
    if theme == "light" { palette.light } else { palette.dark }
}

fn cache_dir(database_path: &Path) -> PathBuf {
    database_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("og")
}

fn cache_key(slug: &str, palette: &str, accent: &str, theme: &str, title: &str, desc: &str) -> String {
    let input = format!("{TEMPLATE_VERSION}\x1f{slug}\x1f{palette}\x1f{accent}\x1f{theme}\x1f{title}\x1f{desc}");
    let digest = Sha1::digest(input.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn og_image_for(state: &AppState, site: &JsRow) -> Option<Vec<u8>> {
    let slug = site.or("slug")?;
    let palette_raw = site.or("palette");
    let (palette_name, palette) = find_palette(palette_raw.as_deref());
    let theme = match site.str("og_theme").as_deref() {
        Some("light") => "light",
        Some("dark") => "dark",
        _ => {
            if site.str("theme_override").as_deref() == Some("light") {
                "light"
            } else {
                "dark"
            }
        }
    };
    let pal = variant(palette, theme);
    let accent = site.or("accent").unwrap_or_else(|| pal.accent.to_owned());
    let title_raw = site.or("title").unwrap_or_default();
    let desc_raw = site.or("tagline").or_else(|| site.or("description")).unwrap_or_default();

    let key = cache_key(&slug, palette_name, &accent, theme, &title_raw, &desc_raw);
    let dir = cache_dir(&state.cfg.database_path);
    let file = dir.join(format!("{key}.png"));
    if let Ok(cached) = std::fs::read(&file) {
        return Some(cached);
    }

    let (fontdb, family) = state.og_fonts.get()?;
    let svg = build_svg(site, pal, &accent);
    let mut opt = usvg::Options::default();
    opt.fontdb = fontdb;
    opt.font_family = family;
    let tree = usvg::Tree::from_str(&svg, &opt).ok()?;
    let size = tree.size();
    let height = ((OG_WIDTH as f32) * size.height() / size.width()).round() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(OG_WIDTH, height)?;
    let scale = (OG_WIDTH as f32) / size.width();
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    let png = pixmap.encode_png().ok()?;

    if std::fs::create_dir_all(&dir).is_ok() {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("{key}.png.{}.{n}.tmp", std::process::id()));
        if std::fs::write(&tmp, &png).is_ok() && std::fs::rename(&tmp, &file).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Some(png)
}

fn hx(h: &str) -> [f64; 3] {
    let cleaned = h.replace('#', "");
    let expanded;
    let hex = if cleaned.chars().count() == 3 {
        expanded = cleaned.chars().flat_map(|c| [c, c]).collect::<String>();
        &expanded
    } else {
        &cleaned
    };
    let parse = |start: usize| -> f64 {
        let slice: String = hex.chars().skip(start).take(2).collect();
        let valid: String = slice.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        if valid.is_empty() { 0.0 } else { u8::from_str_radix(&valid, 16).map_or(0.0, f64::from) }
    };
    [parse(0), parse(2), parse(4)]
}

fn rgb(a: [f64; 3]) -> String {
    let clamp = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", clamp(a[0]), clamp(a[1]), clamp(a[2]))
}

fn mix(a: &str, b: &str, t: f64) -> String {
    let [a0, a1, a2] = hx(a);
    let [b0, b1, b2] = hx(b);
    rgb([a0 + (b0 - a0) * t, a1 + (b1 - a1) * t, a2 + (b2 - a2) * t])
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
    out
}

fn build_svg(site: &JsRow, pal: PaletteVariant, accent: &str) -> String {
    let paper = pal.paper;
    let ink = pal.ink;
    let paper2 = mix(paper, ink, 0.08);
    let muted = mix(ink, paper, 0.42);

    let title_owned = site.or("title").unwrap_or_else(|| "Klonkt".into());
    let mut title = js::trim(&title_owned).to_owned();
    if js::utf16_len(&title) > 38 {
        title = format!("{}…", js::slice_utf16(&title, 37));
    }

    let tag_owned = site.or("tagline").or_else(|| site.or("description")).unwrap_or_default();
    let mut tag = js::trim(&tag_owned).to_owned();
    if js::utf16_len(&tag) > 74 {
        tag = format!("{}…", js::slice_utf16(&tag, 73));
    }

    let tlen = js::utf16_len(&title);
    let tsize = if tlen <= 12 {
        100
    } else if tlen <= 20 {
        82
    } else if tlen <= 30 {
        64
    } else {
        54
    };
    let tag_el = if tag.is_empty() {
        String::new()
    } else {
        format!("\n  <text x=\"98\" y=\"462\" font-size=\"34\" fill=\"{muted}\">{}</text>", esc(&tag))
    };

    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1200\" height=\"630\">
  <defs>
    <linearGradient id=\"bg\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">
      <stop offset=\"0\" stop-color=\"{paper}\"/><stop offset=\"1\" stop-color=\"{paper2}\"/>
    </linearGradient>
    <radialGradient id=\"glow\" cx=\"0.85\" cy=\"0.12\" r=\"0.7\">
      <stop offset=\"0\" stop-color=\"{accent}\" stop-opacity=\"0.20\"/>
      <stop offset=\"1\" stop-color=\"{accent}\" stop-opacity=\"0\"/>
    </radialGradient>
  </defs>
  <rect width=\"1200\" height=\"630\" fill=\"url(#bg)\"/>
  <rect width=\"1200\" height=\"630\" fill=\"url(#glow)\"/>
  <rect x=\"0\" y=\"0\" width=\"14\" height=\"630\" fill=\"{accent}\"/>
  <g transform=\"translate(96,232)\">
    <rect x=\"0\"  y=\"14\" width=\"11\" height=\"34\" rx=\"3\" fill=\"{accent}\"/>
    <rect x=\"18\" y=\"0\"  width=\"11\" height=\"48\" rx=\"3\" fill=\"{accent}\"/>
    <rect x=\"36\" y=\"22\" width=\"11\" height=\"26\" rx=\"3\" fill=\"{accent}\"/>
    <rect x=\"54\" y=\"8\"  width=\"11\" height=\"40\" rx=\"3\" fill=\"{accent}\"/>
  </g>
  <text x=\"96\" y=\"400\" font-size=\"{tsize}\" fill=\"{ink}\">{}</text>{tag_el}
  <text x=\"96\" y=\"566\" font-size=\"30\" fill=\"{accent}\">klonkt</text>
</svg>",
        esc(&title)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::Value;

    #[test]
    fn pad_herkent_enkelvoudige_slug_met_png() {
        assert_eq!(raw_slug("/og/kid.png"), Some("kid"));
        assert_eq!(raw_slug("/OG/kid.PNG"), Some("kid"));
        assert_eq!(raw_slug("/og/a.b.png"), Some("a.b"));
        assert_eq!(raw_slug("/og/.png"), None);
        assert_eq!(raw_slug("/og/a/b.png"), None);
        assert_eq!(raw_slug("/og/kid.jpg"), None);
        assert_eq!(raw_slug("/ogg/kid.png"), None);
    }

    #[test]
    fn kleur_en_sleutel_als_node() {
        assert_eq!(mix("#0a0a0a", "#fafafa", 0.08), "#1d1d1d");
        assert_eq!(mix("#fafafa", "#0a0a0a", 0.42), "#959595");
        assert_eq!(mix("#ffffff", "#09090b", 0.08), "#ebebeb");
        assert_eq!(
            cache_key("kid", "klonkt", "#e8b04b", "dark", "Klonkt", ""),
            "61ef55b1d32b7650"
        );
    }

    #[test]
    fn svg_inkorten_en_escapen() {
        let mut site = JsRow::default();
        site.set("title", Value::Text("A & B <C> ".into()));
        site.set("tagline", Value::Text("x".repeat(80)));
        let svg = build_svg(&site, PALETTES[0].dark, "#e8b04b");
        assert!(svg.contains("<text x=\"96\" y=\"400\" font-size=\"100\" fill=\"#fafafa\">A &amp; B &lt;C&gt;</text>"));
        let expected_tag = format!("{}…", "x".repeat(73));
        assert!(svg.contains(&format!("<text x=\"98\" y=\"462\" font-size=\"34\" fill=\"#959595\">{expected_tag}</text>")));
    }
}
