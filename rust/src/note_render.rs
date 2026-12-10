//! Eigen emoji's (FEP-9098) in de HTML van een reactie en in een naam, uit
//! services/NoteRender.js: `:shortcode:` wordt een plaatje, zoals de
//! Shaer-apps het tonen.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::ap::is_truthy;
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
