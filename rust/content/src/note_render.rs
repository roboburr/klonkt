//! Eigen emoji's (FEP-9098) in de HTML van een reactie en in een naam, uit
//! services/NoteRender.js: `:shortcode:` wordt een plaatje, zoals de
//! Shaer-apps het tonen.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use klonkt_foundation::js::is_truthy;
use crate::js;

static SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":[A-Za-z0-9_+-]+:").unwrap());

/// `escapeHtml(s)`: `& < > " '`.
fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `escapeAttr(s)`: als `escapeHtml`, zonder de enkele aanhalingstekens.
fn escape_attr(s: &str) -> String {
    escape_html(s).replace("&#39;", "'")
}

/// `emojiMap(json)`: `{ ":shortcode:": url }` uit een lijst Emoji-tags
/// (`[{ name, icon: { url } }]`) of uit een kaart die het al is.
pub fn emoji_map(json: &Value) -> HashMap<String, String> {
    let parsed = match json {
        Value::Null => return HashMap::new(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(v) => v,
            Err(_) => return HashMap::new(),
        },
        v => v.clone(),
    };
    let mut m = HashMap::new();
    match &parsed {
        Value::Array(tags) => {
            for t in tags {
                let icon = t.get("icon");
                // `icon.url || (Array.isArray(icon) && icon[0] && icon[0].url)`
                let url = icon.and_then(|i| i.get("url")).filter(|u| is_truthy(u)).or_else(|| {
                    icon.and_then(Value::as_array).and_then(|a| a.first()).filter(|f| is_truthy(f)).and_then(|f| f.get("url"))
                });
                if let (Some(Value::String(name)), Some(url)) = (t.get("name"), url.filter(|u| is_truthy(u))) {
                    m.insert(name.clone(), js::to_js_string(url));
                }
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                if let Value::String(s) = v {
                    m.insert(k.clone(), s.clone());
                }
            }
        }
        _ => {}
    }
    m
}

fn emoji_img(url: &str, alt: &str) -> String {
    let (url, alt) = (escape_attr(url), escape_attr(alt));
    format!(r#"<img class="emoji" src="{url}" alt="{alt}" title="{alt}" draggable="false" loading="lazy">"#)
}

/// Elke bekende `:shortcode:` in een stuk tekst wordt een plaatje.
fn substitute(text: &str, map: &HashMap<String, String>) -> String {
    SHORTCODE
        .replace_all(text, |c: &regex::Captures<'_>| match map.get(&c[0]).filter(|u| !u.is_empty()) {
            Some(url) => emoji_img(url, &c[0]),
            None => c[0].to_owned(),
        })
        .into_owned()
}

/// `emojiHtml(html, json)`: de emoji's in een al gezuiverd stuk HTML. Alleen
/// in de tekst tussen tags, nooit in een tag of attribuut, en niet in
/// `<code>` of `<pre>`.
pub fn emoji_html(html: &Value, json: &Value) -> String {
    let map = emoji_map(json);
    let html = if is_truthy(html) { js::to_js_string(html) } else { String::new() };
    if html.is_empty() || map.is_empty() {
        return html;
    }
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    let mut code: i64 = 0;
    while i < html.len() {
        if html.as_bytes()[i] == b'<' {
            let Some(close) = html[i..].find('>').map(|c| i + c) else {
                out.push_str(&html[i..]);
                break;
            };
            let raw = &html[i + 1..close];
            let name = raw.strip_prefix('/').unwrap_or(raw);
            let name = name.split(|c: char| js::is_js_whitespace(c) || c == '/' || c == '>').next().unwrap_or("").to_lowercase();
            if name == "code" || name == "pre" {
                code = (code + if raw.starts_with('/') { -1 } else { 1 }).max(0);
            }
            out.push_str(&html[i..=close]);
            i = close + 1;
        } else {
            let end = html[i..].find('<').map_or(html.len(), |n| i + n);
            let text = &html[i..end];
            if code > 0 {
                out.push_str(text);
            } else {
                out.push_str(&substitute(text, &map));
            }
            i = end;
        }
    }
    out
}

/// `emojiName(text, json)`: een naam als veilige HTML, met de emoji's als
/// plaatje.
pub fn emoji_name(text: &Value, json: &Value) -> String {
    // `String(s == null ? '' : s)`
    let text = match text {
        Value::Null => String::new(),
        v => js::to_js_string(v),
    };
    let esc = escape_html(&text);
    let map = emoji_map(json);
    if map.is_empty() { esc } else { substitute(&esc, &map) }
}

static BARE_ANCHOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<a\b([^>]*)>([^<]+)</a>").unwrap());
static CLASS_DQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\bclass\s*=\s*"([^"]*)""#).unwrap());
static CLASS_SQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bclass\s*=\s*'([^']*)'").unwrap());
static ANY_ANCHOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<a\b([^>]*)>(.*?)</a>").unwrap());
static HREF_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bhref\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap());
static EMPTY_PARA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<p>\s*(?:&nbsp;|\u{00a0}|<br\s*/?>)*\s*</p>").unwrap());
static TAG_STRIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static SCHEME_WWW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://(?:www\.)?").unwrap());

fn is_bare_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !s.bytes().any(|b| b.is_ascii_whitespace())
        && s.len() > 8
}

/// `formatBareLinks(html)`: kale URL-ankers inkorten tot een compacte `.tl-bare-url`.
pub fn format_bare_links(html: &str) -> String {
    if html.is_empty() || !html.contains("<a") {
        return html.to_owned();
    }
    BARE_ANCHOR
        .replace_all(html, |caps: &regex::Captures<'_>| {
            let (attrs, inner) = (&caps[1], &caps[2]);
            let trimmed = js::trim(inner);
            if !is_bare_url(trimmed) {
                return caps[0].to_owned();
            }
            let display = SCHEME_WWW.replace(trimmed, "");
            let mut next_attrs = if let Some(c) = CLASS_DQ.captures(attrs) {
                let cls = &c[1];
                let repl = if cls.split_whitespace().any(|w| w == "tl-bare-url") {
                    format!(r#"class="{cls}""#)
                } else if cls.is_empty() {
                    r#"class="tl-bare-url""#.to_owned()
                } else {
                    format!(r#"class="{cls} tl-bare-url""#)
                };
                CLASS_DQ.replace(attrs, repl.as_str()).into_owned()
            } else if let Some(c) = CLASS_SQ.captures(attrs) {
                let cls = &c[1];
                let repl = if cls.split_whitespace().any(|w| w == "tl-bare-url") {
                    format!("class='{cls}'")
                } else if cls.is_empty() {
                    "class='tl-bare-url'".to_owned()
                } else {
                    format!("class='{cls} tl-bare-url'")
                };
                CLASS_SQ.replace(attrs, repl.as_str()).into_owned()
            } else {
                format!("{attrs} class=\"tl-bare-url\"")
            };
            if !next_attrs.to_ascii_lowercase().contains("title=")
                && !regex::Regex::new(r"(?i)\btitle\s*=").unwrap().is_match(&next_attrs)
            {
                next_attrs.push_str(&format!(" title=\"{}\"", trimmed.replace('"', "&quot;")));
            }
            format!("<a{next_attrs}>{display}</a>")
        })
        .into_owned()
}

fn norm_embed_url(u: &url::Url) -> String {
    let h = u.host_str().unwrap_or("").to_ascii_lowercase();
    let h = h.strip_prefix("www.").unwrap_or(&h);
    if h == "youtu.be" {
        let seg = u.path().trim_start_matches('/').split('/').next().unwrap_or("");
        return format!("youtube:{seg}");
    }
    if matches!(h, "youtube.com" | "m.youtube.com" | "music.youtube.com")
        && let Some((_, v)) = u.query_pairs().find(|(k, _)| k == "v")
        && !v.is_empty()
    {
        return format!("youtube:{v}");
    }
    let p = u.path().trim_end_matches('/');
    match u.query() {
        Some(q) if !q.is_empty() => format!("{h}{p}?{q}"),
        _ => format!("{h}{p}"),
    }
}

/// `stripEmbedLink(html, embedUrl)`: haalt een losse link naar het embed-doel weg.
pub fn strip_embed_link(html: &str, embed_url: &str) -> String {
    if html.is_empty() || embed_url.is_empty() || !html.contains("<a") {
        return html.to_owned();
    }
    let Ok(eu) = url::Url::parse(embed_url) else {
        return html.to_owned();
    };
    let target = norm_embed_url(&eu);
    let out = ANY_ANCHOR
        .replace_all(html, |caps: &regex::Captures<'_>| {
            let (attrs, inner) = (&caps[1], &caps[2]);
            let Some(hm) = HREF_ATTR.captures(attrs) else {
                return caps[0].to_owned();
            };
            let href = hm.get(1).or_else(|| hm.get(2)).map_or("", |m| m.as_str()).replace("&amp;", "&");
            if href.is_empty() {
                return caps[0].to_owned();
            }
            let Ok(parsed) = url::Url::parse(&href) else {
                return caps[0].to_owned();
            };
            if norm_embed_url(&parsed) != target {
                return caps[0].to_owned();
            }
            let plain_raw = TAG_STRIP.replace_all(inner, "");
            let plain = js::trim(&plain_raw);
            if plain.is_empty() || is_bare_url(plain) {
                String::new()
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned();
    EMPTY_PARA.replace_all(&out, "").into_owned()
}

/// `noteContentHtml(html, json, embedUrl)`.
pub fn note_content_html(html: &Value, json: &Value, embed_url: Option<&Value>) -> String {
    let raw = if is_truthy(html) { js::to_js_string(html) } else { String::new() };
    let cleaned = match embed_url.filter(|u| is_truthy(u)) {
        Some(u) => Value::String(strip_embed_link(&raw, &js::to_js_string(u))),
        None => Value::String(raw),
    };
    format_bare_links(&emoji_html(&cleaned, json))
}

/// `parseQuote(json)`: een opgeloste quote- of embedkaart, of `None`.
pub fn parse_quote(json: &Value) -> Option<Value> {
    let q = match json {
        Value::Null => return None,
        Value::String(s) => serde_json::from_str::<Value>(s).ok()?,
        v => v.clone(),
    };
    q.get("url").filter(|u| is_truthy(u))?;
    q.is_object().then_some(q)
}

/// De quote- of oEmbed-kaart uit `partials/note-body.ejs`.
pub fn note_card(quote_json: &Value, embed_json: &Value, suppress_embed: bool) -> Option<Value> {
    if let Some(q) = parse_quote(quote_json) {
        return Some(q);
    }
    if suppress_embed {
        return None;
    }
    let emb = parse_quote(embed_json)?;
    let author = emb
        .get("author")
        .filter(|a| is_truthy(a))
        .cloned()
        .or_else(|| {
            emb.get("provider")
                .filter(|p| is_truthy(p))
                .map(|p| serde_json::json!({ "name": p }))
        })
        .unwrap_or(Value::Null);
    let content = match emb.get("title").filter(|t| is_truthy(t)) {
        Some(title) => format!("<p>{}</p>", emoji_name(title, &Value::Null)),
        None => String::new(),
    };
    let media = emb.get("media").filter(|m| is_truthy(m)).cloned().unwrap_or_else(|| serde_json::json!([]));
    Some(serde_json::json!({
        "url": emb.get("url").cloned().unwrap_or(Value::Null),
        "author": author,
        "content": content,
        "media": media,
        "embedUrl": emb.get("url").cloned().unwrap_or(Value::Null),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn emojis_in_tekst_en_naam() {
        let tags = json!(r#"[{"name":":blob:","icon":{"url":"https://e.example/b.png"}},{"name":":x:","icon":[{"url":"/x.png"}]}]"#);
        assert_eq!(
            emoji_html(&json!("<p>hoi :blob: <code>:blob:</code> <a title=\":blob:\">:x:</a></p>"), &tags),
            "<p>hoi <img class=\"emoji\" src=\"https://e.example/b.png\" alt=\":blob:\" title=\":blob:\" draggable=\"false\" loading=\"lazy\"> <code>:blob:</code> <a title=\":blob:\"><img class=\"emoji\" src=\"/x.png\" alt=\":x:\" title=\":x:\" draggable=\"false\" loading=\"lazy\"></a></p>"
        );
        assert_eq!(emoji_name(&json!("A & :blob:'"), &json!(null)), "A &amp; :blob:&#39;");
        assert_eq!(emoji_name(&json!(null), &json!("kapot")), "");
        assert_eq!(emoji_html(&json!(null), &tags), "");
        assert_eq!(emoji_html(&json!("<b"), &json!({":b:": "/b.png"})), "<b");
    }
}
