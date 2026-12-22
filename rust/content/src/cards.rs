//! Wat de kaart, de tegel en de leesweergave van een post in hun preamble
//! uitrekenden (partials/post-card.ejs, post-tile.ejs): de link, het beeld uit
//! de inhoud als er geen omslag is, de titel van een post zonder titel, en de
//! tags. De templates krijgen het als één object (`post_card(...)`,
//! `post_tile(...)`), met de namen uit de view zonder liggend streepje.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use klonkt_foundation::js::is_truthy;
use klonkt_text::js_re;
use crate::js;

static VIDEO: LazyLock<Regex> = LazyLock::new(|| js_re(r#"(?i)<video[^>]*[JS_SPACE]src="([^"]+)"[^>]*>"#));
static POSTER: LazyLock<Regex> = LazyLock::new(|| js_re(r#"(?i)poster="([^"]+)""#));
static IMG: LazyLock<Regex> = LazyLock::new(|| js_re(r#"(?i)<img[^>]*[JS_SPACE]src="([^"]+)""#));
static AUDIO: LazyLock<Regex> = LazyLock::new(|| js_re(r"(?i)<audio[^>]*>"));
static WAVE: LazyLock<Regex> = LazyLock::new(|| js_re(r#"(?i)data-poster="([^"]+)""#));
static TAG: LazyLock<Regex> = LazyLock::new(|| js_re(r"<[^>]*>"));
static ENTITY: LazyLock<Regex> = LazyLock::new(|| js_re(r"&[a-zA-Z#0-9]+;"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
static LAST_WORD: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+[^JS_SPACE]*$"));

/// Het beeld dat een post zonder omslag uit zijn inhoud haalt: de eerste
/// `<video>` (met zijn poster), anders de eerste `<img>`, anders een
/// `<audio>` met de golfvorm die het uploaden tekende.
#[derive(Default)]
struct ContentMedia {
    video: Option<String>,
    poster: Option<String>,
    img: Option<String>,
    audio: bool,
    wave: Option<String>,
}

fn content_media(content: &str) -> ContentMedia {
    let mut m = ContentMedia::default();
    if let Some(v) = VIDEO.captures(content) {
        m.video = Some(v[1].to_owned());
        m.poster = POSTER.captures(&v[0]).map(|p| p[1].to_owned());
    } else if let Some(i) = IMG.captures(content) {
        m.img = Some(i[1].to_owned());
    } else if let Some(a) = AUDIO.find(content) {
        m.audio = true;
        m.wave = WAVE.captures(a.as_str()).map(|w| w[1].to_owned());
    }
    m
}

/// De titel van een post zonder titel: zijn eigen woorden, hooguit 64 tekens.
fn words_title(content: &str) -> String {
    let txt = TAG.replace_all(content, " ");
    let txt = ENTITY.replace_all(&txt, " ");
    let txt = SPACES.replace_all(&txt, " ");
    let txt = js::trim(&txt);
    if js::utf16_len(txt) > 64 {
        let cut = js::slice_utf16(txt, 63);
        format!("{}…", LAST_WORD.replace(cut, ""))
    } else {
        txt.to_owned()
    }
}

/// `post.content` als hij waar is, als tekst.
fn content_of(post: &Value) -> Option<String> {
    post.get("content").filter(|c| is_truthy(c)).map(js::to_js_string)
}

fn field(post: &Value, k: &str) -> Value {
    post.get(k).cloned().unwrap_or(Value::Null)
}

/// `_external`, `_href` en `_ext`: een post van elders linkt naar buiten.
fn links(post: &Value, base: &str) -> (Value, String, bool) {
    let external = post.get("external_url").filter(|v| is_truthy(v)).cloned();
    let href = match &external {
        Some(e) => js::to_js_string(e),
        None => format!("{base}/{}", js::to_js_string(&field(post, "slug"))),
    };
    let ext = external.is_some();
    (external.unwrap_or(Value::Null), href, ext)
}

/// `_tags`: de tags van een post als lijst (JSON, of komma's).
fn tags(post: &Value) -> Value {
    let Some(raw) = post.get("tags").filter(|t| is_truthy(t)) else { return json!([]) };
    match raw {
        Value::Array(_) => raw.clone(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(list @ Value::Array(_)) => list,
            _ => Value::Array(
                s.split(',').map(|t| js::trim(t)).filter(|t| !t.is_empty()).map(|t| Value::String(t.to_owned())).collect(),
            ),
        },
        _ => json!([]),
    }
}

/// De preamble van post-card.ejs.
pub fn post_card(post: &Value, base: &str, locked_title: &str) -> Value {
    let (external, href, ext) = links(post, base);
    let truthy = |k: &str| post.get(k).is_some_and(is_truthy);
    let real_cover = truthy("cover_image_url") || truthy("cover_video_url");
    let content = content_of(post);
    let media = match (&content, real_cover) {
        (Some(c), false) => content_media(c),
        _ => ContentMedia::default(),
    };
    let has_cover = real_cover || media.video.is_some() || media.img.is_some() || media.wave.is_some();
    let mut title = post.get("title").filter(|t| is_truthy(t)).map(js::to_js_string).unwrap_or_default();
    if title.is_empty()
        && let Some(c) = &content
    {
        title = words_title(c);
    }
    if title.is_empty() && truthy("locked") {
        title = format!("🔒 {locked_title}");
    }
    if title.is_empty() {
        title = if media.audio {
            "♪ audio"
        } else if media.video.is_some() {
            "▶ video"
        } else {
            "(zonder titel)"
        }
        .into();
    }
    let type_label = post
        .get("type")
        .filter(|t| is_truthy(t) && t.as_str() != Some("overig") && t.as_str() != Some("post"))
        .map(js::to_js_string)
        .unwrap_or_default();
    let status = post.get("status").filter(|s| is_truthy(s));
    let mut out = Map::new();
    out.insert("base".into(), base.into());
    out.insert("external".into(), external);
    out.insert("href".into(), href.into());
    out.insert("ext".into(), ext.into());
    out.insert("src".into(), post.get("source_name").filter(|s| is_truthy(s)).cloned().unwrap_or(json!("")));
    out.insert("realCover".into(), real_cover.into());
    out.insert("cVideo".into(), media.video.into());
    out.insert("cPoster".into(), media.poster.into());
    out.insert("cImg".into(), media.img.into());
    out.insert("cAudio".into(), media.audio.into());
    out.insert("cWave".into(), media.wave.into());
    out.insert("hasCover".into(), has_cover.into());
    out.insert("title".into(), title.into());
    out.insert("typeLabel".into(), type_label.into());
    out.insert("isPinned".into(), truthy("pinned").into());
    out.insert("isBoost".into(), truthy("isBoost").into());
    out.insert("isDraft".into(), status.is_some_and(|s| s.as_str() != Some("published")).into());
    out.insert("tags".into(), tags(post));
    Value::Object(out)
}

/// De preamble van post-tile.ejs.
pub fn post_tile(post: &Value, base: &str, locked_title: &str) -> Value {
    let truthy = |k: &str| post.get(k).is_some_and(is_truthy);
    let key = ["id", "slug"].iter().find_map(|k| post.get(*k).filter(|v| is_truthy(v)).map(js::to_js_string)).unwrap_or_else(|| "0".into());
    // `charCodeAt(0) * 7 % 360`; een lege sleutel is NaN.
    let hue = match key.encode_utf16().next() {
        Some(u) => json!((u32::from(u) * 7) % 360),
        None => json!("NaN"),
    };
    let has_cover = truthy("cover_image_url") || truthy("cover_video_url");
    let content = content_of(post);
    let media = match (&content, has_cover) {
        (Some(c), false) => content_media(c),
        _ => ContentMedia::default(),
    };
    let show_cover = has_cover || media.video.is_some() || media.img.is_some();
    let mut title = post.get("title").filter(|t| is_truthy(t)).map(js::to_js_string).unwrap_or_default();
    if title.is_empty()
        && let Some(c) = &content
    {
        title = words_title(c);
    }
    if title.is_empty() && truthy("locked") {
        title = format!("🔒 {locked_title}");
    }
    if title.is_empty() {
        title = if media.audio {
            "♪ audio"
        } else if media.video.is_some() || media.img.is_some() {
            ""
        } else {
            "(untitled)"
        }
        .into();
    }
    let type_label =
        post.get("type").filter(|t| is_truthy(t) && t.as_str() != Some("post")).map(js::to_js_string).unwrap_or_default();
    let (external, href, ext) = links(post, base);
    let mut out = Map::new();
    out.insert("tileHue".into(), hue);
    out.insert("isPinned".into(), truthy("pinned").into());
    out.insert("isBoost".into(), truthy("isBoost").into());
    out.insert("hasCover".into(), has_cover.into());
    out.insert("cVideo".into(), media.video.into());
    out.insert("cPoster".into(), media.poster.into());
    out.insert("cImg".into(), media.img.into());
    out.insert("cAudio".into(), media.audio.into());
    out.insert("cWave".into(), media.wave.into());
    out.insert("showCover".into(), show_cover.into());
    out.insert("title".into(), title.into());
    out.insert("typeLabel".into(), type_label.into());
    out.insert("src".into(), post.get("source_name").filter(|s| is_truthy(s)).cloned().unwrap_or(json!("")));
    out.insert("base".into(), base.into());
    out.insert("external".into(), external);
    out.insert("href".into(), href.into());
    out.insert("ext".into(), ext.into());
    Value::Object(out)
}

/// `_ddmmyyyy(iso)` van de kaart: `05-03-2026` in de tijdzone van de server,
/// of niets.
pub fn ddmmyyyy(v: &Value) -> String {
    if !is_truthy(v) {
        return String::new();
    }
    let ts = match v {
        Value::Number(n) => n.as_f64().and_then(js::epoch_ms),
        Value::String(s) => js::date_parse(s),
        _ => None,
    };
    match ts {
        Some(ts) => {
            let d = ts.to_zoned(jiff::tz::TimeZone::system());
            format!("{:02}-{:02}-{}", d.day(), d.month(), d.year())
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn het_beeld_uit_de_inhoud() {
        let m = content_media(r#"<p>x</p><video class="a" src="/v.mp4" poster="/p.jpg"></video><img src="/i.png">"#);
        assert_eq!((m.video.as_deref(), m.poster.as_deref(), m.img.as_deref()), (Some("/v.mp4"), Some("/p.jpg"), None));
        let m = content_media(r#"<IMG alt="" src="/i.png">"#);
        assert_eq!(m.img.as_deref(), Some("/i.png"));
        let m = content_media(r#"<audio data-poster="/w.png" src="/a.mp3">"#);
        assert!(m.audio);
        assert_eq!(m.wave.as_deref(), Some("/w.png"));
    }

    #[test]
    fn de_titel_uit_de_woorden() {
        assert_eq!(words_title("<p>Hallo&amp;  <b>wereld</b></p>"), "Hallo wereld");
        let lang = "woord ".repeat(20);
        assert_eq!(words_title(&lang), format!("{}…", "woord ".repeat(10).trim_end()));
    }

    #[test]
    fn de_tags() {
        assert_eq!(tags(&json!({ "tags": "a, b ,,c" })), json!(["a", "b", "c"]));
        assert_eq!(tags(&json!({ "tags": "[\"x\", 5, null]" })), json!(["x", 5, null]));
        assert_eq!(tags(&json!({ "tags": "[kapot" })), json!(["[kapot"]));
        assert_eq!(tags(&json!({ "tags": "5" })), json!(["5"]));
    }
}
