//! Wat de inhoud van een Note opmaakt: #hashtags en kale URL's als links, de
//! Hashtag- en Mention-tags, het tagveld van een post, en welke mediaType een
//! bestandsnaam heeft. Uit services/ap-core.js en ActivityPubService.js.
//!
//! De patronen zijn die van JavaScript. Twee dingen kent de regex-crate niet en
//! staan daarom met de hand: een lookahead (in `linkUrls`, en in de YouTube-
//! herkenning), en de witruimte van JavaScripts `\s`, die U+FEFF wel en U+0085
//! niet meetelt -- vandaar [`JS_SPACE`] in plaats van `\s`.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use klonkt_foundation::js;

/// JavaScripts `\s` als tekenklasse-inhoud.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

/// Een patroon waarin `JS_SPACE` voor JavaScripts `\s` staat.
pub fn js_re(pattern: &str) -> Regex {
    re(pattern)
}

fn re(pattern: &str) -> Regex {
    Regex::new(&pattern.replace("JS_SPACE", JS_SPACE)).expect("een geldig patroon")
}

/// `escHtml`: alleen `<`, `>` en `&`, zoals de Note-bouwers het doen.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `str.split(re)` met een vangende groep: de stukken ertussen en de
/// scheidingstekens zelf, om en om.
fn split_keep<'a>(re: &Regex, s: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in re.find_iter(s) {
        out.push(&s[last..m.start()]);
        out.push(m.as_str());
        last = m.end();
    }
    out.push(&s[last..]);
    out
}

static LINK: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(<a(?-u:\b)[^>]*>[\s\S]*?</a>)"));
static IS_LINK: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^<a(?-u:\b)"));

/// `linkHashtags(base, html)`: een #hashtag na het begin, witruimte, `>` of een
/// openend haakje wordt een link naar /tag.
pub fn link_hashtags(base: &str, html: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| re(r"(^|[JS_SPACE>(\[{])#([\p{L}\p{M}\p{N}_]+)"));
    RE.replace_all(html, |c: &regex::Captures<'_>| {
        let tag = &c[2];
        format!(
            "{}<a href=\"{base}/tag/{}\" class=\"mention hashtag\" rel=\"tag\">#{tag}</a>",
            &c[1],
            js::encode_uri_component(&tag.to_lowercase())
        )
    })
    .into_owned()
}

/// De tekens die `linkUrls` als leesteken achter een URL laat staan.
fn is_trail(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '»')
}

fn is_js_space(c: char) -> bool {
    js::is_js_whitespace(c) && !matches!(c, '\u{85}')
}

/// Het hart van `linkUrls` voor een stuk zonder links:
/// `/(^|[\s>([{])(https?:\/\/[^\s<]+?)([.,;:!?)\]»]*)(?=$|[\s<])/g`.
///
/// Zonder lookahead uitgeschreven. Wat het patroon doet: vanaf `http(s)://`
/// pakt het de hele reeks tot de volgende witruimte, `<` of het eind (de
/// lookahead dwingt dat af), en de URL is daarvan het kortste begin waarna
/// alleen nog leestekens komen -- met minstens één teken na de `://`.
fn link_urls_part(s: &str) -> String {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut out = String::with_capacity(s.len());
    let mut copied = 0;
    let mut i = 0;
    while i < chars.len() {
        // Een match begint met een prefix: het begin van de tekst (leeg), of
        // een van de tekens hieronder. Bij het begin probeert JS eerst leeg.
        let candidates: Vec<usize> = if i == 0 { vec![0, 1] } else { vec![1] };
        let mut done = None;
        for pre_len in candidates {
            if pre_len == 1 {
                let c = chars[i].1;
                if !(is_js_space(c) || matches!(c, '>' | '(' | '[' | '{')) {
                    continue;
                }
            }
            let start = i + pre_len;
            if let Some(end) = url_run(s, &chars, start) {
                done = Some((pre_len, start, end));
                break;
            }
        }
        let Some((pre_len, start, end)) = done else {
            i += 1;
            continue;
        };
        let byte = |k: usize| chars.get(k).map_or(s.len(), |c| c.0);
        let run = &s[byte(start)..byte(end)];
        let scheme = if run.starts_with("https://") { 8 } else { 7 };
        // Het kortste begin (minstens één teken na de schema) waarna alleen
        // leestekens volgen.
        let run_chars: Vec<char> = run.chars().collect();
        let mut url_len = scheme + 1;
        while url_len < run_chars.len() && !run_chars[url_len..].iter().all(|c| is_trail(*c)) {
            url_len += 1;
        }
        let url: String = run_chars[..url_len].iter().collect();
        let trail: String = run_chars[url_len..].iter().collect();
        out.push_str(&s[copied..byte(i)]);
        out.push_str(&s[byte(i)..byte(i + pre_len)]);
        out.push_str(&format!(
            "<a href=\"{}\" rel=\"nofollow noopener\" target=\"_blank\">{url}</a>{trail}",
            url.replace('"', "%22")
        ));
        copied = byte(end);
        i = end;
    }
    out.push_str(&s[copied..]);
    out
}

/// Begint op `start` een `http://` of `https://` met minstens één teken
/// erachter dat geen witruimte of `<` is? Dan de index (in tekens) waar de
/// reeks eindigt.
fn url_run(s: &str, chars: &[(usize, char)], start: usize) -> Option<usize> {
    let from = chars.get(start)?.0;
    let rest = &s[from..];
    let scheme = if rest.starts_with("https://") {
        8
    } else if rest.starts_with("http://") {
        7
    } else {
        return None;
    };
    let after = start + scheme;
    let first = chars.get(after)?.1;
    if is_js_space(first) || first == '<' {
        return None;
    }
    let mut end = after;
    while end < chars.len() && !is_js_space(chars[end].1) && chars[end].1 != '<' {
        end += 1;
    }
    Some(end)
}

/// `linkUrls(html)`: kale http(s)-URL's worden links; wat al een `<a>` is
/// blijft staan.
pub fn link_urls(html: &str) -> String {
    split_keep(&LINK, html)
        .into_iter()
        .map(|part| if IS_LINK.is_match(part) { part.to_owned() } else { link_urls_part(part) })
        .collect()
}

/// `hashtagTags(base, content)`: de hashtags die in het lijf gelinkt staan,
/// zoals ze geschreven zijn.
pub fn hashtag_tags(base: &str, content: &str) -> Vec<Value> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        re(r#"(?i)class="[^"]*(?-u:\b)hashtag(?-u:\b)[^"]*"[^>]*>#([\p{L}\p{M}\p{N}_]+)<"#)
    });
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for c in RE.captures_iter(content) {
        let k = c[1].to_lowercase();
        if !seen.insert(k.clone()) {
            continue;
        }
        tags.push(json!({
            "type": "Hashtag",
            "href": format!("{base}/tag/{}", js::encode_uri_component(&k)),
            "name": format!("#{}", &c[1]),
        }));
    }
    tags
}

/// `normalizeTags(t)` voor een tekstkolom: een JSON-array, anders een
/// kommalijst.
pub fn normalize_tags(t: Option<&str>) -> Vec<Value> {
    let Some(t) = t else { return Vec::new() };
    let s = js::trim(t);
    if s.is_empty() {
        return Vec::new();
    }
    if s.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            return match v {
                Value::Array(a) => a,
                _ => Vec::new(),
            };
        }
    }
    s.split(',').map(js::trim).filter(|x| !x.is_empty()).map(|x| Value::String(x.to_owned())).collect()
}

/// Een tag als label (CamelCase) en slug (kleine letters).
pub struct TagParts {
    pub label: String,
    pub slug: String,
}

/// `tagParts(raw)`, met `raw` zoals de lijst hem gaf (`String(raw || '')`).
pub fn tag_parts(raw: &Value) -> Option<TagParts> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"[JS_SPACE_]+"));
    static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}]").unwrap());
    let raw = if js::is_truthy(raw) { js::to_js_string(raw) } else { String::new() };
    let words: Vec<String> = SPLIT
        .split(js::trim(&raw))
        .map(|w| NOT_WORD.replace_all(w, "").into_owned())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }
    let slug = words.concat().to_lowercase();
    if slug.is_empty() {
        return None;
    }
    let label = if words.len() > 1 {
        words
            .iter()
            .map(|w| {
                let mut cs = w.chars();
                let first = cs.next().expect("een woord is niet leeg");
                // `w[0].toUpperCase()`: de eerste UTF-16-eenheid. Voor een teken
                // buiten het BMP is dat een losse surrogaat, die blijft wat hij is.
                let head: String = if first.len_utf16() == 2 { first.to_string() } else { first.to_uppercase().collect() };
                head + cs.as_str()
            })
            .collect()
    } else {
        words[0].clone()
    };
    Some(TagParts { label, slug })
}

/// `tagKey(raw)`: genormaliseerde slug-sleutel van een tag zonder `#`.
pub fn tag_key(raw: &Value) -> String {
    let s = if js::is_truthy(raw) { js::to_js_string(raw) } else { String::new() };
    let trimmed = s.trim_start_matches('#');
    tag_parts(&Value::String(trimmed.to_owned())).map_or(String::new(), |p| p.slug)
}

/// `hashtagsIn(text)`: de #hashtags in een tekst zoals geschreven, ontdubbeld
/// op hun `tag_key`.
pub fn hashtags_in(text: &str) -> Vec<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| re(r"(^|[JS_SPACE>(\[{])#([\p{L}\p{M}\p{N}_]+)"));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for c in RE.captures_iter(text) {
        let raw = &c[2];
        let k = tag_key(&Value::String(raw.to_owned()));
        if k.is_empty() || !seen.insert(k) {
            continue;
        }
        out.push(raw.to_owned());
    }
    out
}

/// `hashtagTagsRuw(base, content)`: de hashtags in een lijf dat nog niet door
/// de renderer is geweest, als kale tekst. Een tag begint met een letter:
/// `#12` in "issue #12" is een nummer.
pub fn hashtag_tags_raw(base: &str, content: &str) -> Vec<Value> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(^|[JS_SPACE>(\[])#(\p{L}[\p{L}\p{M}\p{N}_]*)"));
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for c in RE.captures_iter(content) {
        let k = c[2].to_lowercase();
        if !seen.insert(k.clone()) {
            continue;
        }
        tags.push(json!({
            "type": "Hashtag",
            "href": format!("{base}/tag/{}", js::encode_uri_component(&k)),
            "name": format!("#{}", &c[2]),
        }));
    }
    tags
}

/// `buildHashtagList(base, tagsField, content, { ruw })`: de hashtags uit het
/// lijf eerst, dan het tagveld, ontdubbeld op slug. Met `raw` telt ook een
/// kale #tag in het lijf mee, voor wie rechtstreeks uit `posts.content` leest.
pub fn build_hashtag_list(base: &str, tags_field: Option<&str>, content: &str, raw: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut from_body = hashtag_tags(base, content);
    if raw {
        from_body.extend(hashtag_tags_raw(base, content));
    }
    for h in from_body {
        let name = h["name"].as_str().unwrap_or_default();
        if seen.insert(name[1..].to_lowercase()) {
            out.push(h);
        }
    }
    for t in normalize_tags(tags_field) {
        let Some(p) = tag_parts(&t) else { continue };
        if !seen.insert(p.slug.clone()) {
            continue;
        }
        out.push(json!({
            "type": "Hashtag",
            "href": format!("{base}/tag/{}", js::encode_uri_component(&p.slug)),
            "name": format!("#{}", p.label),
        }));
    }
    out
}

/// `mentionTags(content)`: de Mention-tags uit al gelinkte @vermeldingen.
pub fn mention_tags(content: &str) -> Vec<Value> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<a href="[^"]*" class="u-url mention" data-actor="([^"]+)">@([^<]+)</a>"#).unwrap()
    });
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for c in RE.captures_iter(content) {
        if !seen.insert(c[1].to_owned()) {
            continue;
        }
        tags.push(json!({ "type": "Mention", "href": &c[1], "name": format!("@{}", &c[2]) }));
    }
    tags
}

/// `guessMediaType(u)`: uit de extensie, met image/jpeg als terugval.
pub fn guess_media_type(u: &str) -> &'static str {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.([A-Za-z0-9_]+)$").unwrap());
    let path = u.split('?').next().unwrap_or("");
    let ext = RE.captures(path).map(|c| c[1].to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => "image/jpeg",
    }
}

/// Een URL absoluut maken, zoals de bouwers met `abs(u)` doen
/// (`/^https?:/i`: hier telt `HTTP:` wel als URL).
pub fn absolute(base: &str, u: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?:").unwrap());
    if RE.is_match(u) { u.to_owned() } else { format!("{base}{}{u}", if u.starts_with('/') { "" } else { "/" }) }
}

/// Een Image-object met de mediaType uit de extensie.
pub fn image(url: &str) -> Value {
    json!({ "type": "Image", "mediaType": guess_media_type(url), "url": url })
}

/// Wat `AudioEmbedService.detectProvider(url)` herkent. Alleen wat Klonkt
/// verder gebruikt: welke dienst, en voor YouTube en Vimeo het video-id.
#[derive(Debug, PartialEq, Eq)]
pub enum Provider {
    /// Spotify, Bandcamp, SoundCloud of Apple Music.
    Other,
    /// Een video, een lijst of allebei; `None` als er alleen een lijst is.
    YouTube(Option<String>),
    /// Het id is het EERSTE getal in de URL, niet het getal achter vimeo.com:
    /// Node doet `url.match(/\d+/)`.
    Vimeo(String),
}

pub fn detect_provider(url: &str) -> Option<Provider> {
    static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
    static SIMPLE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)open\.spotify\.com/(track|album|playlist|episode|show)/([A-Za-z0-9]+)",
            r"(?i)bandcamp\.com/(track|album)",
            r"(?i)soundcloud\.com",
            r"(?i)music\.apple\.com/([a-z]{2})/(?:album|playlist|song)/",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    static YOUTUBE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:youtube(?:-nocookie)?\.com/(?:watch\?|playlist\?|embed/|shorts/|live/)|youtu\.be/)").unwrap()
    });
    static YT_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[?&](?:amp;)?list=([A-Za-z0-9_-]{10,60})").unwrap());
    static VIMEO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)vimeo\.com/(?:video/)?([0-9]+)").unwrap());
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").unwrap());
    let url = js::trim(url);
    if !HTTP.is_match(url) {
        return None;
    }
    if SIMPLE.iter().any(|r| r.is_match(url)) {
        return Some(Provider::Other);
    }
    if YOUTUBE.is_match(url) {
        let id = youtube_video_id(url).filter(|id| *id != "videoseries").map(str::to_owned);
        if id.is_some() || YT_LIST.is_match(url) {
            return Some(Provider::YouTube(id));
        }
    }
    if VIMEO.is_match(url) {
        return DIGITS.find(url).map(|m| Provider::Vimeo(m.as_str().to_owned()));
    }
    None
}

/// Of `detectProvider(url)` iets herkent; buildNote wil niet meer weten.
pub fn has_embed_provider(url: &str) -> bool {
    detect_provider(url).is_some()
}

/// `playerUrlFor(url)`: de speler die we in een frame zetten, of `None`. De
/// privacyvriendelijke varianten: nocookie voor YouTube, de eigen speler van
/// een PeerTube-instantie.
pub fn player_url_for(url: &str) -> Option<String> {
    // Zonder Unicode: `\w` en `/i` zoals in JavaScript, alleen ASCII.
    static PEERTUBE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)^https?://([\w.-]+(?::[0-9]+)?)/(?:w|videos/watch)/([\w-]{6,})").unwrap());
    match detect_provider(url) {
        Some(Provider::YouTube(Some(id))) => {
            return Some(format!("https://www.youtube-nocookie.com/embed/{id}?rel=0&modestbranding=1&playsinline=1"));
        }
        Some(Provider::Vimeo(id)) => return Some(format!("https://player.vimeo.com/video/{id}")),
        _ => {}
    }
    PEERTUBE.captures(url).map(|c| format!("https://{}/videos/embed/{}", &c[1], &c[2]))
}

/// Het video-id uit een YouTube-URL: elf tekens, met erachter geen twaalfde
/// (`(?![A-Za-z0-9_-])`). Zoals een backtrackende engine: valt de lookahead
/// op een plek af, dan zoekt hij verder vanaf het volgende teken.
fn youtube_video_id(url: &str) -> Option<&str> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:[?&](?:amp;)?v=|youtu\.be/|/embed/|/shorts/|/live/)([A-Za-z0-9_-]{11})").unwrap()
    });
    let id_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut from = 0;
    while let Some(c) = RE.captures_at(url, from) {
        let m = c.get(1).expect("de groep");
        if !url[m.end()..].starts_with(id_char) {
            return Some(m.as_str());
        }
        let start = c.get(0).expect("de match").start();
        from = start + url[start..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Een object met alleen de velden die er zijn, in de volgorde van invoegen:
/// wat in JavaScript `undefined` is, schrijft JSON.stringify niet.
#[derive(Default)]
pub struct Obj(pub Map<String, Value>);

impl Obj {
    pub fn new() -> Self {
        Obj(Map::new())
    }

    pub fn set(&mut self, k: &str, v: impl Into<Value>) -> &mut Self {
        self.0.insert(k.to_owned(), v.into());
        self
    }

    pub fn opt(&mut self, k: &str, v: Option<impl Into<Value>>) -> &mut Self {
        if let Some(v) = v {
            self.0.insert(k.to_owned(), v.into());
        }
        self
    }

    pub fn build(self) -> Value {
        Value::Object(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kale_urls_als_in_node() {
        // De uitkomsten van linkUrls in Node, letterlijk overgenomen.
        let a = |u: &str| format!("<a href=\"{}\" rel=\"nofollow noopener\" target=\"_blank\">{u}</a>", u.replace('"', "%22"));
        assert_eq!(link_urls("zie https://a.b/c."), format!("zie {}.", a("https://a.b/c")));
        assert_eq!(link_urls("(https://x.y/z)."), format!("({}).", a("https://x.y/z")));
        assert_eq!(link_urls("http://."), a("http://."));
        assert_eq!(link_urls("http://..!"), format!("{}.!", a("http://.")));
        assert_eq!(link_urls("x https://a\"b>c d"), format!("x {} d", a("https://a\"b>c")));
        assert_eq!(
            link_urls("<a href=\"https://q\">https://q</a> https://r,"),
            format!("<a href=\"https://q\">https://q</a> {},", a("https://r"))
        );
        assert_eq!(link_urls("https://a.b/c)!?», ok"), format!("{})!?», ok", a("https://a.b/c")));
        assert_eq!(link_urls("xhttp://no"), "xhttp://no");
        assert_eq!(link_urls(" http:// x"), " http:// x");
        assert_eq!(link_urls("\u{a0}https://nbsp.x"), format!("\u{a0}{}", a("https://nbsp.x")));
    }

    #[test]
    fn hashtags_in_de_tekst_en_in_de_lijst() {
        let html = link_hashtags("https://k", "#Één (#twee) a#drie\n#Één");
        assert!(html.starts_with("<a href=\"https://k/tag/%C3%A9%C3%A9n\" class=\"mention hashtag\" rel=\"tag\">#Één</a>"));
        assert!(html.contains("a#drie"), "geen tag midden in een woord");
        let tags = build_hashtag_list("https://k", Some(r#"["live music", "één", 5, null]"#), &html, false);
        let names: Vec<&str> = tags.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["#Één", "#twee", "#LiveMusic", "#5"]);
        assert_eq!(normalize_tags(Some(" a, b ,,c")), [json!("a"), json!("b"), json!("c")]);
        assert_eq!(normalize_tags(Some("[kapot")), [json!("[kapot")]);
    }

    #[test]
    fn welke_links_een_speler_zijn() {
        assert!(has_embed_provider("https://open.spotify.com/track/abc"));
        assert!(has_embed_provider("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(!has_embed_provider("https://www.youtube.com/watch?v=dQw4w9WgXcQx"), "twaalf tekens is geen id");
        assert!(has_embed_provider("https://youtu.be/xx?v=dQw4w9WgXcQ"), "dan zoekt hij verder");
        assert!(!has_embed_provider("https://www.youtube.com/embed/videoseries"));
        assert!(has_embed_provider("https://www.youtube.com/playlist?list=PL1234567890"));
        assert!(has_embed_provider("https://vimeo.com/123"));
        assert!(!has_embed_provider("ftp://soundcloud.com/x"));
        assert!(!has_embed_provider("https://example.com/"));
        assert_eq!(detect_provider("https://player2.vimeo.com/video/55"), Some(Provider::Vimeo("2".into())), "het eerste getal");
        assert_eq!(
            player_url_for(" https://youtu.be/dQw4w9WgXcQ").as_deref(),
            Some("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?rel=0&modestbranding=1&playsinline=1")
        );
        assert_eq!(player_url_for("https://www.youtube.com/playlist?list=PL1234567890"), None, "een lijst alleen speelt niet");
        assert_eq!(player_url_for("https://tube.example:8080/w/abcdef").as_deref(), Some("https://tube.example:8080/videos/embed/abcdef"));
        assert_eq!(player_url_for(" https://tube.example/w/abcdef"), None, "PeerTube op de ongetrimde URL");
    }

    #[test]
    fn mediatypes_en_absolute_urls() {
        assert_eq!(guess_media_type("/media/a.PNG?x=1.mp4"), "image/png");
        assert_eq!(guess_media_type("/media/a"), "image/jpeg");
        assert_eq!(absolute("https://k", "media/a.png"), "https://k/media/a.png");
        assert_eq!(absolute("https://k", "HTTP://x"), "HTTP://x");
    }

    #[test]
    fn kale_hashtags_beginnen_met_een_letter() {
        let names = |c: &str| -> Vec<String> {
            hashtag_tags_raw("https://k", c).iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(names("#Lofi issue #12 (#Één) a#b [#x] >#y #LOFI"), ["#Lofi", "#Één", "#x", "#y"]);
        assert_eq!(hashtag_tags_raw("https://k", "#Één")[0]["href"], "https://k/tag/%C3%A9%C3%A9n");
    }
}

#[derive(Clone, Debug)]
pub struct MentionPerson {
    pub uri: String,
    pub url: String,
    pub handle: String,
}

pub fn anchor_people(html: &str) -> Vec<MentionPerson> {
    static ANCHOR_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<a href="([^"]*)" class="u-url mention" data-actor="([^"]+)">(@[^<]+)</a>"#).unwrap());
    ANCHOR_RE
        .captures_iter(html)
        .map(|c| MentionPerson { url: c[1].to_owned(), uri: c[2].to_owned(), handle: c[3].to_owned() })
        .collect()
}

pub fn leading_mentions(content: &str) -> Vec<MentionPerson> {
    static LEADING_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)^\s*(?:<p[^>]*>)?\s*((?:<a\b[^>]*class="u-url mention"[^>]*>\s*@[^<]+</a>[\s\u{00a0}]*)+)"#).unwrap()
    });
    let Some(cap) = LEADING_RE.captures(content) else { return vec![] };
    anchor_people(&cap[1])
}
