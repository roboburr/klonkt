//! `MarkdownService.render(markdown)` uit services/MarkdownService.js: eerst
//! een grove schoonmaak (scripts, `on…=`-attributen, `javascript:`), dan
//! marked 11 met `gfm` en `breaks`. Alleen de changelog gebruikt het.
//!
//! Het ontleden doet pulldown-cmark; de HTML schrijft dit bestand zelf, in de
//! vorm van de renderer van marked: `<br>` voor elke regelovergang in een
//! alinea, `&#39;` voor een enkel aanhalingsteken, een strakke lijst zonder
//! `<p>`, een geneste lijst direct achter de tekst van zijn item.
//! `tests/markdown.rs` vergelijkt het met wat marked van de changelogs en van
//! een rij losse gevallen maakte (`tools/dump-markdown-cases.mjs`).

use std::sync::LazyLock;

use std::ops::Range;

use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use regex::Regex;

use crate::ap::text::js_re;

/// `escape(html)` van marked: `& < > " '`.
fn escape(s: &str) -> String {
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

/// `cleanUrl(href)` van marked: `encodeURI`, en `%25` terug naar `%`.
fn clean_url(href: &str) -> String {
    crate::js::encode_uri(href).replace("%25", "%")
}

static SCRIPT_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[sS][cC][rR][iI][pP][tT]\b").unwrap());
static SCRIPT_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</[sS][cC][rR][iI][pP][tT]>").unwrap());
// `on\w+`: \w is in JavaScript zonder u-vlag ASCII, en de i-vlag raakt alleen
// de o en de n.
static ON_QUOTED: LazyLock<Regex> =
    LazyLock::new(|| js_re(r#"[oO][nN][0-9A-Za-z_]+[JS_SPACE]*=[JS_SPACE]*["'][^"']*["']"#));
static ON_BARE: LazyLock<Regex> = LazyLock::new(|| js_re(r"[oO][nN][0-9A-Za-z_]+[JS_SPACE]*=[JS_SPACE]*[^JS_SPACE>]*"));
static JAVASCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[jJ][aA][vV][aA][sS][cC][rR][iI][pP][tT]:").unwrap());

/// `MarkdownService.sanitize(markdown)`.
fn sanitize(md: &str) -> String {
    // `/<script\b[^<]*(?:(?!<\/script>)<[^<]*)*<\/script>/gi`: van `<script`
    // tot en met de eerste `</script>` erna. Zonder sluittag blijft het staan.
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(open) = SCRIPT_OPEN.find(rest) {
        match SCRIPT_CLOSE.find(&rest[open.end()..]) {
            Some(close) => {
                out.push_str(&rest[..open.start()]);
                rest = &rest[open.end() + close.end()..];
            }
            None => {
                out.push_str(&rest[..open.end()]);
                rest = &rest[open.end()..];
            }
        }
    }
    out.push_str(rest);
    let s = ON_QUOTED.replace_all(&out, "");
    let s = ON_BARE.replace_all(&s, "");
    JAVASCRIPT.replace_all(&s, "").into_owned()
}

fn level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Wat er openstaat terwijl de HTML groeit.
#[derive(Default)]
struct State {
    out: String,
    aligns: Vec<Alignment>,
    cell: usize,
    in_head: bool,
    /// Een plaatje: zijn alt-tekst wordt platte tekst.
    image: Option<(String, String, String)>,
}

/// De events met hun plaats in de bron. Tekst die pulldown-cmark in stukken
/// gaf, komt als één stuk: een URL kan over zo'n naad lopen.
fn merged(md: &str, opts: Options) -> Vec<(Event<'_>, Range<usize>)> {
    let mut out: Vec<(Event<'_>, Range<usize>)> = Vec::new();
    for (e, r) in Parser::new_ext(md, opts).into_offset_iter() {
        if let (Event::Text(t), Some((Event::Text(prev), pr))) = (&e, out.last_mut()) {
            *prev = CowStr::from(format!("{prev}{t}"));
            pr.end = r.end;
            continue;
        }
        out.push((e, r));
    }
    out
}

/// De alt-tekst van `![alt](src)` zoals hij in de bron staat, ontsnapt.
fn raw_alt(src: &str) -> String {
    let inner = src.strip_prefix("![").unwrap_or(src);
    let (mut depth, mut end, mut esc) = (0i32, inner.len(), false);
    for (i, c) in inner.char_indices() {
        match c {
            _ if esc => esc = false,
            '\\' => esc = true,
            '[' => depth += 1,
            ']' if depth == 0 => {
                end = i;
                break;
            }
            ']' => depth -= 1,
            _ => {}
        }
    }
    escape(&inner[..end])
}

/// De lege regels (alleen spaties) waarmee de bron verdergaat.
fn blank_lines(rest: &str) -> &str {
    let mut n = 0;
    for line in rest.split_inclusive('\n') {
        if line.ends_with('\n') && line[..line.len() - 1].bytes().all(|b| b == b' ') {
            n += line.len();
        } else {
            break;
        }
    }
    &rest[..n]
}

static URL_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://|ftp://|www\.").unwrap());
static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?i:(?:ftp|https?)://|www\.)(?:[a-zA-Z0-9\-]+\.?)+[^\s<]*").unwrap());
static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._+-]+@[a-zA-Z0-9\-_]+(?:\.[a-zA-Z0-9\-_]*[a-zA-Z0-9])+").unwrap());

/// Het teken mag in het lokale deel van een adres (de vooruitblik in de
/// tekstregel van marked).
fn local_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || ".!#$%&'*+/=?_`{|}~-".contains(c)
}

/// `_backpedal` van marked: leestekens aan het eind horen niet bij de URL, een
/// `)` alleen als hij een `(` sluit, een entiteit aan het eind ook niet.
fn backpedal(url: &str) -> &str {
    let b = url.as_bytes();
    let punct = |c: u8| b"?!.,:;*_'\"~)".contains(&c);
    let mut i = 0;
    let mut end = 0; // tot hier past het patroon
    while i < b.len() {
        let c = b[i];
        if c == b'(' {
            match url[i + 1..].find(')') {
                Some(j) if !url[i + 1..i + 1 + j].contains(')') => {
                    i += j + 2;
                    end = i;
                }
                _ => break,
            }
        } else if c == b'&' {
            let rest = &url[i + 1..];
            let name = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
            if name > 0 && rest.len() == name + 1 && rest.ends_with(';') {
                break;
            }
            i += 1;
            end = i;
        } else if punct(c) {
            let run = b[i..].iter().take_while(|&&x| punct(x)).count();
            if i + run == b.len() {
                break;
            }
            i += run;
            end = i;
        } else {
            i += url[i..].chars().next().map_or(1, char::len_utf8);
            end = i;
        }
    }
    &url[..end]
}

/// Tekst met de autolinks van GFM erin: `https://…`, `www.…` en een adres.
fn autolink(text: &str) -> String {
    let mut out = String::new();
    let mut pos = 0;
    while pos < text.len() {
        let url_at = URL_START.find_at(text, pos).map(|m| m.start());
        let mail_at = email_start(text, pos);
        let Some(at) = [url_at, mail_at].into_iter().flatten().min() else { break };
        let rest = &text[at..];
        let found = if Some(at) == url_at {
            URL.find(rest).map(|m| {
                let u = backpedal(m.as_str());
                let href = if u.len() >= 4 && u[..4].eq_ignore_ascii_case("www.") { format!("http://{u}") } else { u.to_owned() };
                (u.len(), href)
            })
        } else {
            EMAIL.find(rest).filter(|m| !rest[m.end()..].starts_with(['-', '_'])).map(|m| (m.len(), format!("mailto:{}", m.as_str())))
        };
        match found {
            Some((len, href)) if len > 0 => {
                out.push_str(&escape(&text[pos..at]));
                let t = &text[at..at + len];
                out.push_str(&format!("<a href=\"{}\">{}</a>", clean_url(&escape_href(&href)), escape(t)));
                pos = at + len;
            }
            _ => {
                let next = at + text[at..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&escape(&text[pos..next]));
                pos = next;
            }
        }
    }
    out.push_str(&escape(&text[pos..]));
    out
}

/// marked zette `escape(tekst)` in de href van een autolink.
fn escape_href(href: &str) -> String {
    escape(href)
}

/// Waar in de tekst een adres begint: het begin van de rij tekens voor een
/// `@`, als het teken ervoor daar niet bij hoort.
fn email_start(text: &str, from: usize) -> Option<usize> {
    let mut search = from;
    while let Some(i) = text[search..].find('@').map(|i| search + i) {
        let start = text[..i].char_indices().rev().take_while(|(_, c)| local_char(*c)).last().map(|(j, _)| j);
        if let Some(st) = start.filter(|&st| st >= from && st < i) {
            return Some(st);
        }
        search = i + 1;
    }
    None
}

/// `MarkdownService.render(markdown)`.
pub fn render(markdown: &str) -> String {
    if markdown.is_empty() {
        return String::new();
    }
    let md = sanitize(markdown);
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut st = State::default();
    // Een strakke lijst geeft pulldown-cmark zonder Paragraph, net als marked
    // zonder `<p>`; een geneste lijst komt dan direct achter de tekst.
    let mut links = 0usize;
    for (e, range) in merged(&md, opts) {
        if st.image.is_some() && !matches!(e, Event::End(TagEnd::Image)) {
            continue;
        }
        let o = &mut st.out;
        match e {
            Event::Start(tag) => match tag {
                Tag::Paragraph => o.push_str("<p>"),
                Tag::Heading { level: l, .. } => o.push_str(&format!("<h{}>", level(l))),
                Tag::BlockQuote(_) => o.push_str("<blockquote>\n"),
                Tag::CodeBlock(kind) => {
                    match kind {
                        CodeBlockKind::Fenced(lang) if !lang.is_empty() => {
                            let lang = lang.split_whitespace().next().unwrap_or("");
                            o.push_str(&format!("<pre><code class=\"language-{}\">", escape(lang)));
                        }
                        _ => o.push_str("<pre><code>"),
                    }
                }
                Tag::List(start) => {
                    match start {
                        Some(1) => o.push_str("<ol>\n"),
                        Some(n) => o.push_str(&format!("<ol start=\"{n}\">\n")),
                        None => o.push_str("<ul>\n"),
                    }
                }
                Tag::Item => o.push_str("<li>"),
                Tag::Emphasis => o.push_str("<em>"),
                Tag::Strong => o.push_str("<strong>"),
                Tag::Strikethrough => o.push_str("<del>"),
                Tag::Link { link_type, dest_url, title, .. } => {
                    links += 1;
                    let href = if link_type == LinkType::Email { format!("mailto:{dest_url}") } else { dest_url.to_string() };
                    o.push_str(&format!("<a href=\"{}\"", clean_url(&href)));
                    if !title.is_empty() {
                        o.push_str(&format!(" title=\"{}\"", escape(&title)));
                    }
                    o.push('>');
                }
                Tag::Image { dest_url, title, .. } => {
                    // marked neemt de alt-tekst zoals hij er staat, zonder opmaak.
                    st.image = Some((raw_alt(&md[range.clone()]), clean_url(&dest_url), title.to_string()));
                }
                Tag::Table(aligns) => {
                    st.aligns = aligns;
                    o.push_str("<table>\n");
                }
                Tag::TableHead => {
                    st.in_head = true;
                    st.cell = 0;
                    o.push_str("<thead>\n<tr>\n");
                }
                Tag::TableRow => {
                    st.cell = 0;
                    o.push_str("<tr>\n");
                }
                Tag::TableCell => {
                    let cell = if st.in_head { "th" } else { "td" };
                    match st.aligns.get(st.cell) {
                        Some(Alignment::Left) => o.push_str(&format!("<{cell} align=\"left\">")),
                        Some(Alignment::Center) => o.push_str(&format!("<{cell} align=\"center\">")),
                        Some(Alignment::Right) => o.push_str(&format!("<{cell} align=\"right\">")),
                        _ => o.push_str(&format!("<{cell}>")),
                    }
                }
                Tag::HtmlBlock => {}
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => o.push_str("</p>\n"),
                TagEnd::Heading(l) => o.push_str(&format!("</h{}>\n", level(l))),
                TagEnd::BlockQuote(_) => o.push_str("</blockquote>\n"),
                TagEnd::CodeBlock => {
                    // marked: de laatste regelovergang eraf, dan precies één erbij.
                    if !o.ends_with('\n') {
                        o.push('\n');
                    }
                    o.push_str("</code></pre>\n");
                }
                TagEnd::List(ordered) => o.push_str(if ordered { "</ol>\n" } else { "</ul>\n" }),
                TagEnd::Item => o.push_str("</li>\n"),
                TagEnd::Emphasis => o.push_str("</em>"),
                TagEnd::Strong => o.push_str("</strong>"),
                TagEnd::Strikethrough => o.push_str("</del>"),
                TagEnd::Link => {
                    links -= 1;
                    o.push_str("</a>");
                }
                // marked hield de lege regels na een HTML-blok erbij.
                TagEnd::HtmlBlock => o.push_str(blank_lines(&md[range.end..])),
                TagEnd::Image => {
                    if let Some((alt, src, title)) = st.image.take() {
                        let o = &mut st.out;
                        o.push_str(&format!("<img src=\"{src}\" alt=\"{}\"", escape(&alt)));
                        if !title.is_empty() {
                            o.push_str(&format!(" title=\"{}\"", escape(&title)));
                        }
                        o.push('>');
                    }
                }
                TagEnd::Table => {
                    if o.ends_with("</thead>\n") {
                        o.push_str("</table>\n");
                    } else {
                        o.push_str("</tbody></table>\n");
                    }
                }
                TagEnd::TableHead => {
                    st.in_head = false;
                    o.push_str("</tr>\n</thead>\n");
                }
                TagEnd::TableRow => o.push_str("</tr>\n"),
                TagEnd::TableCell => {
                    let cell = if st.in_head { "th" } else { "td" };
                    o.push_str(&format!("</{cell}>\n"));
                    st.cell += 1;
                }
                _ => {}
            },
            Event::Text(t) => {
                if links == 0 {
                    o.push_str(&autolink(&t));
                } else {
                    o.push_str(&escape(&t));
                }
            }
            Event::Code(t) => o.push_str(&format!("<code>{}</code>", escape(&t))),
            Event::Html(h) | Event::InlineHtml(h) => o.push_str(&h),
            Event::SoftBreak | Event::HardBreak => o.push_str("<br>"),
            Event::Rule => o.push_str("<hr>\n"),
            Event::TaskListMarker(done) => {
                o.push_str(if done { "<input checked=\"\" disabled=\"\" type=\"checkbox\"> " } else { "<input disabled=\"\" type=\"checkbox\"> " })
            }
            _ => {}
        }
        // Het lijf van een tabel begint met de eerste rij erna.
        if st.out.ends_with("</thead>\n<tr>\n") {
            let n = st.out.len() - "<tr>\n".len();
            st.out.insert_str(n, "<tbody>");
        }
    }
    st.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_schoonmaak() {
        assert_eq!(sanitize("a<script>x</script>b<SCRIPT src=1>c"), "ab<SCRIPT src=1>c");
        assert_eq!(sanitize("<a onclick=\"x()\">j</a> javascript:alert(1)"), "<a >j</a> alert(1)");
    }

    #[test]
    fn de_vorm_van_marked() {
        assert_eq!(render("# Kop\n\nRegel een\nregel 'twee' & \"drie\""), "<h1>Kop</h1>\n<p>Regel een<br>regel &#39;twee&#39; &amp; &quot;drie&quot;</p>\n");
        assert_eq!(render("- a\n  - b\n- c"), "<ul>\n<li>a<ul>\n<li>b</li>\n</ul>\n</li>\n<li>c</li>\n</ul>\n");
        assert_eq!(render("- a\n\n- b"), "<ul>\n<li><p>a</p>\n</li>\n<li><p>b</p>\n</li>\n</ul>\n");
    }
}
