//! HTML opschonen voor opslag in de database (`HtmlSanitizerService.js`).

use std::sync::LazyLock;

use regex::Regex;

const ALLOWED_TAGS: &[&str] = &[
    "p", "div", "br", "hr", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "ul", "ol", "li", "figure",
    "figcaption", "table", "thead", "tbody", "tr", "td", "th", "strong", "em", "b", "i", "u", "s", "mark", "small",
    "sub", "sup", "code", "a", "span", "img", "video", "audio", "source",
];

const NON_TEXT_TAGS: &[&str] = &["script", "style", "textarea", "noscript"];
const VOID_TAGS: &[&str] = &["br", "hr", "img", "source"];

const GLOBAL_ATTRS: &[&str] = &["class", "id", "dir", "lang", "data-sc"];
const A_ATTRS: &[&str] = &["href", "title", "target", "rel"];
const IMG_ATTRS: &[&str] = &["src", "alt", "title", "width", "height", "loading"];
const VIDEO_ATTRS: &[&str] = &["src", "controls", "preload", "poster", "width", "height", "loop", "muted", "autoplay", "playsinline"];
const AUDIO_ATTRS: &[&str] = &["src", "controls", "preload", "loop", "muted", "autoplay"];
const SOURCE_ATTRS: &[&str] = &["src", "type"];

/// Escapet `&`, `<`, `>`, `"` voor veilige HTML-uitvoer.
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn allowed_attr(tag: &str, attr: &str) -> bool {
    if GLOBAL_ATTRS.contains(&attr) {
        return true;
    }
    match tag {
        "a" => A_ATTRS.contains(&attr),
        "img" => IMG_ATTRS.contains(&attr),
        "video" => VIDEO_ATTRS.contains(&attr),
        "audio" => AUDIO_ATTRS.contains(&attr),
        "source" => SOURCE_ATTRS.contains(&attr),
        _ => false,
    }
}

fn is_url_attr(attr: &str) -> bool {
    matches!(attr, "href" | "src" | "poster")
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    static NUM_DEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);?").unwrap());
    let s = s
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    NUM_DEC
        .replace_all(&s, |caps: &regex::Captures<'_>| {
            let body = &caps[1];
            let code = if let Some(hex) = body.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                body.parse::<u32>().ok()
            };
            code.and_then(char::from_u32).map_or_else(|| caps[0].to_owned(), |c| c.to_string())
        })
        .into_owned()
}

fn url_scheme_allowed(tag: &str, raw_url: &str) -> bool {
    let cleaned: String = decode_entities(raw_url)
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .collect();
    // Relatieve URL's zonder schema mogen mee, tenzij een dubbelpunt voor een `/`, `?`, `#` zit.
    let before_delims = cleaned.split(['/', '?', '#']).next().unwrap_or(&cleaned);
    let Some(colon) = before_delims.find(':') else {
        return true;
    };
    let scheme = before_delims[..colon].to_ascii_lowercase();
    match tag {
        "img" => matches!(scheme.as_str(), "http" | "https" | "data"),
        "video" | "audio" | "source" => matches!(scheme.as_str(), "http" | "https"),
        "a" => matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel"),
        _ => matches!(scheme.as_str(), "http" | "https" | "mailto" | "tel"),
    }
}

fn encode_attr_value(val: &str) -> String {
    let decoded = decode_entities(val);
    escape_html(&decoded)
}

fn find_tag_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn find_closing_tag(rest: &str, tag: &str) -> Option<usize> {
    let lower = rest.to_ascii_lowercase();
    let pat = format!("</{tag}");
    let mut from = 0;
    while let Some(pos) = lower[from..].find(&pat) {
        let idx = from + pos;
        let after = &lower[idx + pat.len()..];
        let next = after.as_bytes().first().copied();
        if matches!(next, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/'))
            && let Some(end) = after.find('>')
        {
            return Some(idx + pat.len() + end + 1);
        }
        from = idx + pat.len();
    }
    None
}

fn parse_attrs(raw: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let n_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let name = raw[n_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let val = raw[v_start..i].to_owned();
                if i < bytes.len() {
                    i += 1;
                }
                if !name.is_empty() {
                    out.push((name, Some(val)));
                }
            } else {
                let v_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if !name.is_empty() {
                    out.push((name, Some(raw[v_start..i].to_owned())));
                }
            }
        } else if !name.is_empty() {
            out.push((name, None));
        }
    }
    out
}

/// `HtmlSanitizerService.sanitize(html, { media = true, images = media })`.
pub fn sanitize(html: &str) -> String {
    sanitize_with(html, true, true)
}

pub fn sanitize_with(html: &str, media: bool, images: bool) -> String {
    if html.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    while i < html.len() {
        let Some(rel_lt) = html[i..].find('<') else {
            out.push_str(&html[i..]);
            break;
        };
        out.push_str(&html[i..i + rel_lt]);
        let lt = i + rel_lt;
        if html[lt..].starts_with("<!--") {
            if let Some(end) = html[lt + 4..].find("-->") {
                i = lt + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = find_tag_end(html, lt + 1) else {
            // Onvolledige `<` blijft ontsnapt als tekst staan.
            out.push_str("&lt;");
            i = lt + 1;
            continue;
        };
        let raw_inner = html[lt + 1..gt].trim();
        let next_i = gt + 1;
        if raw_inner.starts_with('!') || raw_inner.starts_with('?') {
            i = next_i;
            continue;
        }
        let closing = raw_inner.starts_with('/');
        let inner = raw_inner.strip_prefix('/').unwrap_or(raw_inner).trim_start();
        let name_len = inner.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(inner.len());
        let tag = inner[..name_len].to_ascii_lowercase();
        let rest_attrs = inner[name_len..].trim_end_matches('/').trim();
        let self_closing = raw_inner.ends_with('/') || VOID_TAGS.contains(&tag.as_str());

        if !closing && NON_TEXT_TAGS.contains(&tag.as_str()) {
            if !raw_inner.ends_with('/')
                && let Some(skip) = find_closing_tag(&html[next_i..], &tag)
            {
                i = next_i + skip;
            } else {
                i = next_i;
            }
            continue;
        }

        let allowed = ALLOWED_TAGS.contains(&tag.as_str())
            && (images || tag != "img")
            && (media || !matches!(tag.as_str(), "audio" | "video" | "source"));
        if !allowed {
            i = next_i;
            continue;
        }

        if closing {
            if !VOID_TAGS.contains(&tag.as_str()) {
                out.push_str("</");
                out.push_str(&tag);
                out.push('>');
            }
            i = next_i;
            continue;
        }

        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut target_val: Option<String> = None;
        let mut is_http_href = false;
        for (k, v_opt) in parse_attrs(rest_attrs) {
            if !allowed_attr(&tag, &k) {
                continue;
            }
            let val = v_opt.unwrap_or_default();
            if is_url_attr(&k) && !url_scheme_allowed(&tag, &val) {
                continue;
            }
            if tag == "a" && k == "href" {
                let d = decode_entities(&val);
                let dt = d.trim();
                if dt.len() >= 7 && (dt[..7].eq_ignore_ascii_case("http://") || (dt.len() >= 8 && dt[..8].eq_ignore_ascii_case("https://"))) {
                    is_http_href = true;
                }
            }
            if tag == "a" && k == "target" {
                target_val = Some(val);
                continue;
            }
            if tag == "a" && k == "rel" {
                continue;
            }
            if let Some(pos) = attrs.iter().position(|(ak, _)| *ak == k) {
                attrs[pos].1 = val;
            } else {
                attrs.push((k, val));
            }
        }
        if tag == "a" && is_http_href {
            let tgt = target_val.filter(|t| !t.is_empty()).unwrap_or_else(|| "_blank".to_owned());
            attrs.push(("target".into(), tgt));
            attrs.push(("rel".into(), "noopener noreferrer".into()));
        } else if tag == "a"
            && let Some(tgt) = target_val
        {
            attrs.push(("target".into(), tgt));
        }

        out.push('<');
        out.push_str(&tag);
        for (k, v) in attrs {
            out.push(' ');
            out.push_str(&k);
            if !(matches!(k.as_str(), "controls" | "loop" | "muted" | "autoplay" | "playsinline") && v.is_empty()) {
                out.push_str("=\"");
                out.push_str(&encode_attr_value(&v));
                out.push('"');
            }
        }
        if self_closing && VOID_TAGS.contains(&tag.as_str()) {
            out.push_str(" />");
        } else {
            out.push('>');
        }
        i = next_i;
    }
    out
}

/// `HtmlSanitizerService.toPlainText(html)`.
pub fn to_plain_text(html: &str) -> String {
    if html.is_empty() {
        return String::new();
    }
    let mut text = String::with_capacity(html.len());
    let mut i = 0;
    while i < html.len() {
        let Some(rel_lt) = html[i..].find('<') else {
            text.push_str(&html[i..]);
            break;
        };
        text.push_str(&html[i..i + rel_lt]);
        let lt = i + rel_lt;
        if html[lt..].starts_with("<!--") {
            if let Some(end) = html[lt + 4..].find("-->") {
                i = lt + 4 + end + 3;
            } else {
                break;
            }
            continue;
        }
        let Some(gt) = find_tag_end(html, lt + 1) else {
            text.push('<');
            i = lt + 1;
            continue;
        };
        let raw_inner = html[lt + 1..gt].trim();
        let next_i = gt + 1;
        let closing = raw_inner.starts_with('/');
        let inner = raw_inner.strip_prefix('/').unwrap_or(raw_inner).trim_start();
        let name_len = inner.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(inner.len());
        let tag = inner[..name_len].to_ascii_lowercase();
        if !closing && NON_TEXT_TAGS.contains(&tag.as_str()) && !raw_inner.ends_with('/') {
            if let Some(skip) = find_closing_tag(&html[next_i..], &tag) {
                i = next_i + skip;
            } else {
                i = next_i;
            }
            continue;
        }
        i = next_i;
    }
    let mut collapsed = String::with_capacity(text.len());
    let mut in_ws = true;
    for c in text.chars() {
        if c.is_whitespace() {
            if !in_ws {
                collapsed.push(' ');
                in_ws = true;
            }
        } else {
            collapsed.push(c);
            in_ws = false;
        }
    }
    collapsed.trim().to_owned()
}

/// `plainModerationReason` uit `ap-inbox.js`.
pub fn plain_moderation_reason(content: &str) -> String {
    static BR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
    let spaced = BR.replace_all(content, " ");
    let plain = to_plain_text(&spaced)
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    plain.chars().take(3000).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verwijdert_scripts_en_zet_veilige_links() {
        let dirty = r#"<p onclick="evil()">Hallo <script>alert(1)</script><a href="https://buiten.example/p">klik</a><a href="javascript:alert(2)">nee</a></p>"#;
        let clean = sanitize(dirty);
        assert_eq!(
            clean,
            r#"<p>Hallo <a href="https://buiten.example/p" target="_blank" rel="noopener noreferrer">klik</a><a>nee</a></p>"#
        );
        assert_eq!(to_plain_text("<p>Een<script>geheim</script>  twee\n drie</p>"), "Een twee drie");
    }

    #[test]
    fn data_alleen_op_img() {
        assert_eq!(
            sanitize(r#"<img src="data:image/png;base64,abc" alt="x"><video src="data:video/mp4,x"></video>"#),
            r#"<img src="data:image/png;base64,abc" alt="x" /><video></video>"#
        );
    }
}
