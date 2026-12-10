//! Insluitingen in het lijf van een post. Uit src/services/AudioEmbedService.js.
//!
//! Een kale URL in een eigen alinea of `[[embed:…]]` wordt een speler (YouTube,
//! Spotify, SoundCloud, Apple Music, Bandcamp, Vimeo, of een los audio- of
//! videobestand), `[[link:…]]` een knop naar het platform, en `[[track:…]]`,
//! `[[album:…]]` en `[[playlist:…]]` Klonkts eigen speler. Wat die laatste drie
//! opzoeken levert de aanroeper als closure, zoals Node er een functie voor
//! meegaf; het antwoord is een JSON-object zoals Node het kreeg. Een veld dat
//! ontbreekt is `undefined`, en de `||`-terugvallen en JSON.stringify volgen
//! JavaScript daarin.
//!
//! De patronen zijn die van JavaScript, met `/i` maar zonder `u`: hoofdletters
//! tellen dan alleen binnen ASCII niet mee. Vandaar `(?i-u:…)`: met Unicode zou
//! een `s` ook `ſ` vangen en een `k` het kelvinteken. Waar JavaScript `\s`
//! schrijft staat hier `JS_SPACE` (zie [`crate::ap::text::js_re`]).

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value, json};

use crate::ap::{self, text::js_re};
use crate::js;

pub use crate::js::escape_html as escape;

// ─── kleine JavaScript-regels ─────────────────────────────────────────

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(ap::is_truthy)
}

/// `String(v)` voor een veld dat al waar bleek.
fn text(v: Option<&Value>) -> String {
    v.map_or_else(|| "undefined".to_owned(), js::to_js_string)
}

/// `this.escape(v)`.
///
/// BEWUST ANDERS DAN NODE: escape() roept `str.replace` aan en gooit op alles
/// wat geen tekst is. Hier wordt een getal eerst tekst zoals `String()` hem
/// schrijft, en `null` of `undefined` lege tekst.
fn esc(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => escape(s),
        Some(v) => escape(&js::to_js_string(v)),
    }
}

/// `this.escape(v || fallback)`.
fn esc_or(v: Option<&Value>, fallback: &str) -> String {
    if truthy(v) { esc(v) } else { escape(fallback) }
}

/// `v || fallback` als waarde, voor JSON.stringify.
fn or(v: Option<&Value>, fallback: Value) -> Value {
    match v {
        Some(v) if ap::is_truthy(v) => v.clone(),
        _ => fallback,
    }
}

/// JSON in een attribuut tussen enkele aanhalingstekens.
fn json_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('\'', "&#39;").replace('<', "&lt;")
}

/// Leeg telt als afwezig, zoals in `a || b`.
fn nonempty(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

/// Een JavaScript-waarde na ToPrimitive: genoeg voor wat de duur van een track
/// hier ondergaat (`+`, `> 0`, `/`, `%` en `${}`). Staat een duur als tekst in
/// de database, dan telt Node hem niet op maar plakt hem erachter, en een
/// bandje heet dan `data-tape-total="0120"`. Dat gebeurt hier ook.
#[derive(Clone, Debug)]
enum Prim {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
}

impl Prim {
    fn of(v: Option<&Value>) -> Prim {
        match v {
            None => Prim::Undefined,
            Some(Value::Null) => Prim::Null,
            Some(Value::Bool(b)) => Prim::Bool(*b),
            Some(Value::Number(n)) => Prim::Num(n.as_f64().unwrap_or(f64::NAN)),
            Some(Value::String(s)) => Prim::Str(s.clone()),
            Some(v) => Prim::Str(js::to_js_string(v)),
        }
    }

    /// ToNumber.
    fn num(&self) -> f64 {
        match self {
            Prim::Undefined => f64::NAN,
            Prim::Null => 0.0,
            Prim::Bool(b) => f64::from(u8::from(*b)),
            Prim::Num(n) => *n,
            Prim::Str(s) => js::to_number(s),
        }
    }

    /// ToString.
    fn string(&self) -> String {
        match self {
            Prim::Undefined => "undefined".into(),
            Prim::Null => "null".into(),
            Prim::Bool(b) => b.to_string(),
            Prim::Num(n) => js::number_to_string(*n),
            Prim::Str(s) => s.clone(),
        }
    }

    /// `a + b`: tekst als een van de twee tekst is, anders een som.
    fn plus(self, other: Prim) -> Prim {
        match (&self, &other) {
            (Prim::Str(_), _) | (_, Prim::Str(_)) => Prim::Str(self.string() + &other.string()),
            _ => Prim::Num(self.num() + other.num()),
        }
    }
}

/// `String(n).padStart(2, '0')` voor een getal.
fn pad2(n: f64) -> String {
    format!("{:0>2}", js::number_to_string(n))
}

// ─── "open in"-links ──────────────────────────────────────────────────

const SVG_SPOTIFY: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2a10 10 0 100 20 10 10 0 000-20zm4.6 14.42a.62.62 0 01-.86.21c-2.35-1.44-5.3-1.76-8.79-.96a.62.62 0 11-.28-1.21c3.8-.87 7.07-.5 9.71 1.11.3.18.39.57.22.85zm1.23-2.73a.78.78 0 01-1.07.26c-2.69-1.66-6.79-2.14-9.97-1.17a.78.78 0 11-.45-1.49c3.63-1.1 8.15-.56 11.24 1.33.36.22.48.7.25 1.07zm.1-2.85C14.66 8.95 9.4 8.78 6.3 9.72a.93.93 0 11-.54-1.79c3.56-1.08 9.37-.87 13.07 1.33a.94.94 0 01-.96 1.61z"/></svg>"#;
const SVG_YOUTUBE: &str = r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M23 7.1a3 3 0 00-2.1-2.12C19.04 4.5 12 4.5 12 4.5s-7.04 0-8.9.48A3 3 0 001 7.1 31.2 31.2 0 00.5 12 31.2 31.2 0 001 16.9a3 3 0 002.1 2.12c1.86.48 8.9.48 8.9.48s7.04 0 8.9-.48A3 3 0 0023 16.9 31.2 31.2 0 0023.5 12 31.2 31.2 0 0023 7.1zM9.75 15.5v-7l6 3.5-6 3.5z"/></svg>"#;
const SVG_SOUNDCLOUD: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 14v4M7.5 11v7M11 9v9"/><path d="M14.5 9.5V18h4a3 3 0 100-6 4 4 0 00-4-2.5z"/></svg>"#;

/// `openInLinks(t)`: kleine links naar Spotify, YouTube en SoundCloud naast de
/// afspeelknop, of niets als de track er geen heeft.
pub fn open_in_links(t: &Value) -> String {
    if !ap::is_truthy(t) {
        return String::new();
    }
    let mut out = String::new();
    for (field, key, label, svg) in [
        ("link_spotify", "spotify", "Spotify", SVG_SPOTIFY),
        ("link_youtube", "youtube", "YouTube", SVG_YOUTUBE),
        ("link_soundcloud", "soundcloud", "SoundCloud", SVG_SOUNDCLOUD),
    ] {
        let url = t.get(field);
        if !truthy(url) {
            continue;
        }
        out.push_str(&format!(
            r#"<a class="pat-link pat-link--{key}" href="{}" target="_blank" rel="noopener noreferrer" title="Open in {label}" aria-label="Open in {label}">{svg}</a>"#,
            esc(url)
        ));
    }
    if out.is_empty() { out } else { format!(r#"<span class="pat-links">{out}</span>"#) }
}

// ─── welke dienst ─────────────────────────────────────────────────────

/// Wat `detectProvider(url)` herkent, met de velden van Node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    /// `spotify`, `bandcamp`, `soundcloud`, `applemusic`, `youtube` of `vimeo`.
    pub provider: &'static str,
    /// Spotify: track, album, playlist, episode of show (in Node `type`).
    pub kind: Option<String>,
    /// Spotify: het id; YouTube: de video (of geen); Vimeo: het eerste getal.
    pub id: Option<String>,
    /// YouTube: de lijst, als die er is.
    pub list: Option<String>,
    /// YouTube: `<video>`, `<video>?list=<L>` of `list:<L>` (in Node `ref`).
    pub reference: Option<String>,
    /// De getrimde URL.
    pub url: String,
}

impl Detected {
    /// Het object zoals Node het teruggaf: dezelfde velden, in dezelfde volgorde.
    pub fn to_value(&self) -> Value {
        let opt = |v: &Option<String>| v.as_deref().map_or(Value::Null, Value::from);
        match self.provider {
            "spotify" => json!({ "provider": "spotify", "type": opt(&self.kind), "id": opt(&self.id), "url": self.url }),
            "youtube" => json!({
                "provider": "youtube",
                "id": opt(&self.id),
                "list": opt(&self.list),
                "ref": opt(&self.reference),
                "url": self.url,
            }),
            "vimeo" => json!({ "provider": "vimeo", "id": opt(&self.id), "url": self.url }),
            p => json!({ "provider": p, "url": self.url }),
        }
    }
}

static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)^https?://").unwrap());

/// `detectProvider(url)`: de dienst achter een http(s)-URL, of `None`.
///
/// Alleen http(s): de patronen eronder zijn niet verankerd, en zonder die eis
/// zou `javascript:alert(1)//youtu.be/x` als speler binnenkomen.
pub fn detect_provider(url: &str) -> Option<Detected> {
    static SPOTIFY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)open\.spotify\.com/(?:track|album|playlist|episode|show)/[A-Za-z0-9]+").unwrap()
    });
    // Het id staat in de EERSTE /track/… van de URL, niet per se in die achter
    // open.spotify.com: Node doet een tweede, losse `url.match`.
    static SPOTIFY_PART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)/(track|album|playlist|episode|show)/([A-Za-z0-9]+)").unwrap());
    static BANDCAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)bandcamp\.com/(?:track|album)").unwrap());
    static SOUNDCLOUD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)soundcloud\.com").unwrap());
    static APPLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)music\.apple\.com/[a-z]{2}/(?:album|playlist|song)/").unwrap());
    static YOUTUBE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)(?:youtube(?:-nocookie)?\.com/(?:watch\?|playlist\?|embed/|shorts/|live/)|youtu\.be/)").unwrap()
    });
    static YT_LIST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)[?&](?:amp;)?list=([A-Za-z0-9_-]{10,60})").unwrap());
    static VIMEO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)vimeo\.com/(?:video/)?[0-9]+").unwrap());
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").unwrap());

    let url = js::trim(url);
    if !HTTP.is_match(url) {
        return None;
    }
    let found = |provider| Detected { provider, kind: None, id: None, list: None, reference: None, url: url.to_owned() };
    if SPOTIFY.is_match(url) {
        let c = SPOTIFY_PART.captures(url).expect("wat SPOTIFY vindt, bevat dit ook");
        return Some(Detected { kind: Some(c[1].to_owned()), id: Some(c[2].to_owned()), ..found("spotify") });
    }
    if BANDCAMP.is_match(url) {
        return Some(found("bandcamp"));
    }
    if SOUNDCLOUD.is_match(url) {
        return Some(found("soundcloud"));
    }
    if APPLE.is_match(url) {
        return Some(found("applemusic"));
    }
    if YOUTUBE.is_match(url) {
        // `videoseries` is een merkteken, geen video, en precies elf tekens lang.
        let id = youtube_video_id(url).filter(|id| *id != "videoseries").map(str::to_owned);
        let list = YT_LIST.captures(url).map(|c| c[1].to_owned());
        let reference = match (&id, &list) {
            (Some(v), Some(l)) => Some(format!("{v}?list={l}")),
            (Some(v), None) => Some(v.clone()),
            (None, Some(l)) => Some(format!("list:{l}")),
            (None, None) => None,
        };
        if reference.is_some() {
            return Some(Detected { id, list, reference, ..found("youtube") });
        }
    }
    if VIMEO.is_match(url) {
        let id = DIGITS.find(url).expect("wat VIMEO vindt, heeft een getal").as_str().to_owned();
        return Some(Detected { id: Some(id), ..found("vimeo") });
    }
    None
}

/// Het video-id uit een YouTube-URL: elf tekens, met erachter geen twaalfde
/// (`(?![A-Za-z0-9_-])`). Zoals een backtrackende engine: valt de lookahead op
/// een plek af, dan zoekt hij verder vanaf het volgende teken. Op één plek kan
/// maar één voorvoegsel passen, dus verder zoeken is alles wat er te doen is.
fn youtube_video_id(url: &str) -> Option<&str> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)(?:[?&](?:amp;)?v=|youtu\.be/|/embed/|/shorts/|/live/)([A-Za-z0-9_-]{11})").unwrap()
    });
    let id_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut from = 0;
    while let Some(c) = RE.captures_at(url, from) {
        let m = c.get(1).expect("de groep");
        if !url[m.end()..].starts_with(id_char) {
            return Some(m.as_str());
        }
        // Een match begint altijd met een ASCII-teken: één byte verder.
        from = c.get(0).expect("de match").start() + 1;
    }
    None
}

// ─── losse mediabestanden ─────────────────────────────────────────────

/// `MEDIA_FILE_EXT.video`.
pub const MEDIA_FILE_EXT_VIDEO: [&str; 5] = ["mp4", "webm", "m4v", "mov", "ogv"];
/// `MEDIA_FILE_EXT.audio`.
pub const MEDIA_FILE_EXT_AUDIO: [&str; 8] = ["mp3", "ogg", "oga", "wav", "m4a", "flac", "opus", "aac"];

/// Wat `detectMediaFile(url)` teruggeeft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFile {
    /// `video` of `audio`.
    pub kind: &'static str,
    /// De URL zoals hij binnenkwam (niet getrimd).
    pub url: String,
}

/// `detectMediaFile(url)`: een los video- of audiobestand, herkend aan de
/// extensie van het pad (zonder query en hekje). Bewust buiten
/// [`detect_provider`]: een kaal bestand heeft geen dienst.
pub fn detect_media_file(url: &str) -> Option<MediaFile> {
    static EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.([a-z0-9]+)$").unwrap());
    if url.is_empty() || !HTTP.is_match(url) {
        return None;
    }
    // `new URL(url).pathname`: de WHATWG-parser, net als die van de url-crate.
    let path = url::Url::parse(url).ok()?.path().to_lowercase();
    let ext = EXT.captures(&path)?.get(1)?.as_str().to_owned();
    let kind = if MEDIA_FILE_EXT_VIDEO.contains(&ext.as_str()) {
        "video"
    } else if MEDIA_FILE_EXT_AUDIO.contains(&ext.as_str()) {
        "audio"
    } else {
        return None;
    };
    Some(MediaFile { kind, url: url.to_owned() })
}

/// `mediaFileEmbed(url)`: een eigen `<video>` of `<audio>` voor een los bestand.
pub fn media_file_embed(url: &str) -> Option<String> {
    let m = detect_media_file(url)?;
    let src = escape(&m.url);
    Some(if m.kind == "video" {
        format!(r#"<figure class="folio-embed folio-embed--video"><video src="{src}" controls preload="metadata" playsinline></video></figure>"#)
    } else {
        format!(r#"<figure class="folio-embed folio-embed--audio"><audio src="{src}" controls preload="metadata"></audio></figure>"#)
    })
}

// ─── spelers ──────────────────────────────────────────────────────────

/// `generateIframe(provider, config)` voor wat [`detect_provider`] vond.
/// YouTube, SoundCloud en Spotify krijgen een plaatshouder die
/// embed-player.js in de browser tot speler maakt; de rest blijft een iframe.
/// `None` als er van deze URL geen speler te maken is.
pub fn generate_iframe(d: &Detected) -> Option<String> {
    match d.provider {
        "youtube" => {
            // De ref draagt de lijst; het id alleen zou er één nummer van maken.
            let reference = nonempty(d.reference.as_deref()).or(d.id.as_deref()).unwrap_or_default();
            let url = match (nonempty(Some(&d.url)), nonempty(d.id.as_deref())) {
                (Some(u), _) => u.to_owned(),
                (None, Some(id)) => format!("https://youtu.be/{id}"),
                (None, None) => format!("https://www.youtube.com/playlist?list={}", d.list.as_deref().unwrap_or("null")),
            };
            Some(embed_placeholder("youtube", reference, Some("video"), &url))
        }
        "soundcloud" => Some(embed_placeholder("soundcloud", &d.url, Some("track"), &d.url)),
        "spotify" => {
            let kind = d.kind.as_deref().unwrap_or("undefined");
            let id = d.id.as_deref().unwrap_or("undefined");
            let url = if d.url.is_empty() { format!("https://open.spotify.com/{kind}/{id}") } else { d.url.clone() };
            Some(embed_placeholder("spotify", &format!("spotify:{kind}:{id}"), Some(kind), &url))
        }
        "bandcamp" => Some(bandcamp_iframe(&d.url)),
        "applemusic" => applemusic_iframe(&d.url),
        "vimeo" => Some(vimeo_iframe(d.id.as_deref().unwrap_or("undefined"))),
        _ => None,
    }
}

/// `embedPlaceholder(provider, ref, type, url)`: de plaatshouder voor een eigen
/// speler. Alles gaat door escape(), want content_html komt ongefilterd op de
/// pagina.
pub fn embed_placeholder(provider: &str, reference: &str, kind: Option<&str>, url: &str) -> String {
    let mut attrs = vec![
        format!(r#"data-embed-provider="{}""#, escape(provider)),
        format!(r#"data-embed-ref="{}""#, escape(reference)),
    ];
    if let Some(kind) = nonempty(kind) {
        attrs.push(format!(r#"data-embed-type="{}""#, escape(kind)));
    }
    attrs.push(format!(r#"data-embed-url="{}""#, escape(url)));
    format!(
        r#"<div class="folio-embed folio-embed--{} pcms-embed pcms-embed-card pcms-embed-loading" {}></div>"#,
        escape(provider),
        attrs.join(" ")
    )
}

/// `spotifyIframe({ type, id })`. Node gebruikt hem zelf niet meer.
pub fn spotify_iframe(kind: &str, id: &str) -> String {
    let src = format!("https://open.spotify.com/embed/{kind}/{id}");
    // Twee regels eindigen in Node op een spatie; die horen erbij.
    [
        r#"<figure class="folio-embed folio-embed--spotify">"#.to_owned(),
        format!(r#"        <iframe src="{}" "#, escape(&src)),
        r#"                style="width:100%;height:152px;border:0;" "#.to_owned(),
        r#"                loading="lazy""#.to_owned(),
        r#"                allow="autoplay; clipboard-write; encrypted-media; fullscreen; picture-in-picture""#.to_owned(),
        format!(r#"                title="Spotify {kind}"></iframe>"#),
        r#"      </figure>"#.to_owned(),
    ]
    .join("\n")
}

/// `bandcampIframe({ url })`.
pub fn bandcamp_iframe(url: &str) -> String {
    let src = format!(
        "https://bandcamp.com/EmbeddedPlayer/url={}/size=large/bgcol=faf8f3/linkcol=c2410c/tracklist=false/transparent=true/",
        js::encode_uri_component(url)
    );
    format!(
        r#"<figure class="folio-embed folio-embed--bandcamp">
        <iframe src="{}"
                style="width:100%;height:470px;border:0;"
                loading="lazy"
                allow="encrypted-media"
                title="Bandcamp player"></iframe>
      </figure>"#,
        escape(&src)
    )
}

/// `soundcloudIframe({ url })`. Node gebruikt hem zelf niet meer.
pub fn soundcloud_iframe(url: &str) -> String {
    // `new URLSearchParams(params).toString()`: application/x-www-form-urlencoded.
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("url", url)
        .append_pair("color", "#ff5500")
        .append_pair("auto_play", "false")
        .append_pair("hide_related", "true")
        .append_pair("show_comments", "false")
        .append_pair("show_user", "true")
        .append_pair("show_reposts", "false")
        .append_pair("show_teaser", "false")
        .append_pair("visual", "true")
        .finish();
    format!(
        r#"<figure class="folio-embed folio-embed--soundcloud">
        <iframe src="{}"
                style="width:100%;height:300px;border:0;"
                loading="lazy"
                allow="autoplay; clipboard-write; encrypted-media"
                title="SoundCloud player"></iframe>
      </figure>"#,
        escape(&format!("https://w.soundcloud.com/player/?{query}"))
    )
}

/// `applemusicIframe({ url })`: een album, nummer of afspeellijst, of `None`
/// als de URL er geen aanwijst. Een afspeellijst heeft geen getal als id maar
/// `pl.…`. De hoogte hangt af van wat je insluit: een los nummer 175px, de
/// rest 450px, zoals Apple's eigen insluitcode.
pub fn applemusic_iframe(url: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)music\.apple\.com/([a-z]{2}/(album|playlist|song)/(?u:[^/?#])+/(?:[0-9]+|pl\.[A-Za-z0-9_-]+))")
            .unwrap()
    });
    let c = RE.captures(url)?;
    let src = format!("https://embed.music.apple.com/{}", &c[1]);
    let height = if c[2].to_lowercase() == "song" { 175 } else { 450 };
    Some(format!(
        r#"<figure class="folio-embed folio-embed--applemusic">
        <iframe src="{}"
                style="width:100%;height:{height}px;border:0;overflow:hidden;border-radius:8px;"
                loading="lazy"
                allow="autoplay; clipboard-write; encrypted-media"
                title="Apple Music"></iframe>
      </figure>"#,
        escape(&src)
    ))
}

/// `youtubeIframe({ id, ref })`: het kale YouTube-frame, met dezelfde drie
/// vormen van ref als de plaatshouder. Een lijst alleen wordt `videoseries`.
pub fn youtube_iframe(id: Option<&str>, reference: Option<&str>) -> String {
    let r = nonempty(reference).or(nonempty(id)).unwrap_or_default();
    let base = "https://www.youtube-nocookie.com/embed/";
    let enc = js::encode_uri_component;
    let src = if let Some(list) = r.strip_prefix("list:") {
        format!("{base}videoseries?list={}", enc(list))
    } else if r.contains("?list=") {
        // `const [v, l] = r.split('?list=')`: de eerste twee stukken.
        let mut parts = r.split("?list=");
        let (v, l) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        format!("{base}{}?list={}", enc(v), enc(l))
    } else {
        format!("{base}{}", enc(r))
    };
    format!(
        r#"<figure class="folio-embed folio-embed--youtube">
        <iframe src="{}"
                style="aspect-ratio:16/9;width:100%;height:auto;border:0;"
                loading="lazy"
                allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture"
                allowfullscreen
                title="YouTube video"></iframe>
      </figure>"#,
        escape(&src)
    )
}

/// `vimeoIframe({ id })`.
pub fn vimeo_iframe(id: &str) -> String {
    format!(
        r#"<figure class="folio-embed folio-embed--vimeo">
        <iframe src="{}"
                style="aspect-ratio:16/9;width:100%;height:auto;border:0;"
                loading="lazy"
                allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture"
                allowfullscreen
                title="Vimeo video"></iframe>
      </figure>"#,
        escape(&format!("https://player.vimeo.com/video/{id}"))
    )
}

// ─── kale URL's en [[embed:…]] ────────────────────────────────────────

const EMBED_MISSING: &str = r#"<div class="post-embed-missing"><em>Embed: niet-ondersteunde of ongeldige URL.</em></div>"#;

/// `autoembed(html)`: een alinea met alleen een URL erin wordt een speler.
/// Twee vormen: `<p>https://…</p>` en `<p><a href="https://…">…</a></p>` (wat
/// marked met GFM-autolinks maakt). Wat geen speler oplevert, blijft staan.
pub fn autoembed(html: &str) -> String {
    // De `[^>]*?` voor href is lui, zoals in Node: de eerste ` href="` in de
    // tag telt, en pas als het verderop misgaat de volgende.
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        js_re(
            r#"(?i-u:<p>)[JS_SPACE]*(?:(?i-u:<a)(?-u:\b)[^>]*?[JS_SPACE](?i-u:href=")([^"]+)"[^>]*>[^<]*(?i-u:</a>)|((?i-u:https?://)[^JS_SPACE<>"']+))[JS_SPACE]*(?i-u:</p>)"#,
        )
    });
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| {
        let url = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
        if let Some(d) = detect_provider(url) {
            return generate_iframe(&d).unwrap_or_else(|| c[0].to_owned());
        }
        media_file_embed(url).unwrap_or_else(|| c[0].to_owned())
    })
    .into_owned()
}

/// `embedMediaShortcodes(html)`: `[[embed:<url>]]` wordt een speler. Een URL
/// die we niet kennen, of wel kennen maar niet kunnen bouwen, geeft een nette
/// melding in plaats van de shortcode zelf.
pub fn embed_media_shortcodes(html: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u:\[\[embed:)([^\]]+)\]\]").unwrap());
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| {
        let url = js::trim(&c[1]).replace("&amp;", "&");
        match detect_provider(&url) {
            Some(d) => generate_iframe(&d).unwrap_or_else(|| EMBED_MISSING.to_owned()),
            None => media_file_embed(&url).unwrap_or_else(|| EMBED_MISSING.to_owned()),
        }
    })
    .into_owned()
}

// ─── [[track:…]] ──────────────────────────────────────────────────────

const PLAY_SVG: &str =
    r#"<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 4l12 8-12 8z"/></svg>"#;

/// `embedTrackShortcodes(html, trackLookup)`: `[[track:<id>]]` wordt een
/// speler. De opzoeker geeft `{ id, title, artist, url, cover, credit,
/// license, link_* }`, met `url` al naar de streamroute; een track zonder
/// `url` heeft alleen links. Een onbekend id blijft staan.
pub fn embed_track_shortcodes(html: &str, mut lookup: impl FnMut(&str) -> Option<Value>) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| match lookup(&c[1]).filter(ap::is_truthy) {
        Some(t) => track_block(&c[1], &t),
        None => c[0].to_owned(),
    })
    .into_owned()
}

fn track_block(id: &str, t: &Value) -> String {
    let title_h = esc_or(t.get("title"), "Untitled");
    let artist_h = esc_or(t.get("artist"), "");
    let credit_bits = [esc_or(t.get("credit"), ""), esc_or(t.get("license"), "")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let artist_div = if artist_h.is_empty() { String::new() } else { format!(r#"<div class="pat-artist">{artist_h}</div>"#) };
    let credit_div = if credit_bits.is_empty() { String::new() } else { format!(r#"<div class="pat-credit">{credit_bits}</div>"#) };
    let links = open_in_links(t);

    // Alleen links, geen bestand: geen afspeelknop.
    if !truthy(t.get("url")) {
        let cover_h = esc_or(t.get("cover"), "");
        let leader = if cover_h.is_empty() {
            r#"<span class="pat-noplay" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg></span>"#.to_owned()
        } else {
            format!(r#"<span class="pat-noplay pat-noplay--cover" style="background-image:url('{cover_h}')" aria-hidden="true"></span>"#)
        };
        return format!(
            r#"<div class="post-audio-track post-audio-track--static" id="track-{id}">
  {leader}
  <div class="pat-info">
    <div class="pat-title">{title_h}</div>
    {artist_div}
    {credit_div}
  </div>
  {links}
</div>"#
        );
    }

    let mut o = Map::new();
    o.insert("id".into(), Value::from(id));
    o.insert("url".into(), t["url"].clone());
    o.insert("title".into(), or(t.get("title"), json!("Untitled")));
    o.insert("artist".into(), or(t.get("artist"), json!("")));
    o.insert("cover".into(), or(t.get("cover"), json!("")));
    o.insert("credit".into(), or(t.get("credit"), json!("")));
    o.insert("license".into(), or(t.get("license"), json!("")));
    let data = json_attr(&js::stringify(&Value::Object(o)));
    let url_h = esc(t.get("url"));
    // id="track-<id>": het anker waar de minispeler naartoe scrolt.
    format!(
        r#"<div class="post-audio-track" id="track-{id}" data-pcms-track-id="{id}" data-pcms-track-url="{url_h}" data-pcms-track='{data}'>
  <button type="button" class="pat-play" aria-label="Play {title_h}">
    {PLAY_SVG}
  </button>
  <div class="pat-info">
    <div class="pat-title">{title_h}</div>
    {artist_div}
    {credit_div}
  </div>
  {links}
</div>"#
    )
}

// ─── [[album:…]] ──────────────────────────────────────────────────────

/// Een id voor het albumblok, zoals Node het maakt met
/// `'album-' + Math.random().toString(36).slice(2, 10)`: acht tekens base36.
pub fn random_album_id() -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let id: String = crate::random::bytes::<8>().iter().map(|b| DIGITS[usize::from(*b) % 36] as char).collect();
    format!("album-{id}")
}

/// `embedAlbumShortcodes(html, albumLookup)`: `[[album:<naam>]]` wordt een
/// albumblok. De opzoeker geeft `{ title, artist, cover, tracks: [...] }`;
/// zonder tracks blijft de shortcode staan. Het blok draagt de speelbare
/// tracks als JSON, voor de wachtrij van audio-player.js.
pub fn embed_album_shortcodes(html: &str, lookup: impl FnMut(&str) -> Option<Value>) -> String {
    embed_album_shortcodes_with(html, lookup, random_album_id)
}

/// [`embed_album_shortcodes`] met de id's van de albumblokken uit `dom_id`
/// (in Node Math.random), zodat een toets ze kan vastzetten.
///
/// BEWUST ANDERS DAN NODE: een `tracks` die geen array is laat de shortcode
/// staan. Node gooit daar (`.filter` of `.map` bestaat niet), of laat hem ook
/// staan als er geen `length` aan zit.
pub fn embed_album_shortcodes_with(
    html: &str,
    mut lookup: impl FnMut(&str) -> Option<Value>,
    mut dom_id: impl FnMut() -> String,
) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[album:([^\]]+)\]\]").unwrap());
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| {
        let name = js::trim(&c[1]);
        let Some(album) = lookup(name).filter(ap::is_truthy) else { return c[0].to_owned() };
        let Some(tracks) = album.get("tracks").and_then(Value::as_array).filter(|t| !t.is_empty()) else {
            return c[0].to_owned();
        };
        album_block(name, &album, tracks, &dom_id())
    })
    .into_owned()
}

fn album_block(name: &str, album: &Value, tracks: &[Value], dom_id: &str) -> String {
    // Alleen wat speelt gaat de wachtrij in; tracks met alleen links staan wel
    // in de lijst.
    let playable: Vec<Value> = tracks.iter().filter(|t| truthy(t.get("url"))).cloned().collect();
    let album_json = json_attr(&js::stringify(&Value::Array(playable)));
    let title_h = esc_or(album.get("title"), name);
    let artist_h = esc_or(album.get("artist"), "");
    let cover_h = if truthy(album.get("cover")) { esc(album.get("cover")) } else { String::new() };

    let items: Vec<String> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = i + 1;
            let t_title = esc_or(t.get("title"), &format!("Track {n}"));
            let t_artist = esc_or(t.get("artist"), "");
            let artist_div = if !t_artist.is_empty() && t_artist != artist_h {
                format!(r#"<div class="pat-artist">{t_artist}</div>"#)
            } else {
                String::new()
            };
            let links = open_in_links(t);
            let tid = t.get("id");
            if !truthy(t.get("url")) {
                let id_attr = if truthy(tid) { format!(r#" id="track-{}""#, text(tid)) } else { String::new() };
                return format!(
                    r#"    <li class="post-audio-track post-audio-track--static"{id_attr}>
      <span class="pat-track-num">{n}.</span>
      <div class="pat-info">
        <div class="pat-title">{t_title}</div>
        {artist_div}
      </div>
      {links}
    </li>"#
                );
            }
            let t_url = esc(t.get("url"));
            let id_attr = if truthy(tid) {
                let tid = text(tid);
                format!(r#" id="track-{tid}" data-pcms-track-id="{tid}""#)
            } else {
                String::new()
            };
            format!(
                r#"    <li class="post-audio-track"{id_attr} data-pcms-track-url="{t_url}" data-pcms-album-id="{dom_id}">
      <button type="button" class="pat-play" aria-label="Play {t_title}">
        {PLAY_SVG}
      </button>
      <div class="pat-info">
        <span class="pat-track-num">{n}.</span>
        <div class="pat-title">{t_title}</div>
        {artist_div}
      </div>
      {links}
    </li>"#
            )
        })
        .collect();
    let track_items = items.join("\n");

    let cover = if cover_h.is_empty() {
        r#"<svg class="post-album-cover-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><path d="M9 17V5l12-2v12"/><circle cx="6" cy="17" r="3"/><circle cx="18" cy="15" r="3"/></svg>"#.to_owned()
    } else {
        format!(r#"<img src="{cover_h}" alt="" class="post-album-cover-img">"#)
    };
    let artist_p = if artist_h.is_empty() { String::new() } else { format!(r#"<p class="post-album-artist">{artist_h}</p>"#) };
    let count = tracks.len();
    let plural = if count == 1 { "" } else { "s" };
    format!(
        r#"<div class="post-album" id="{dom_id}" data-pcms-album='{album_json}' data-pcms-album-title="{title_h}">
  <div class="post-album-header">
    <button type="button" class="post-album-cover-btn" data-pcms-album-id="{dom_id}" aria-label="Play album {title_h}">
      {cover}
      <span class="post-album-play-overlay" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="currentColor"><path d="M8 4l12 8-12 8z"/></svg>
      </span>
    </button>
    <div class="post-album-info">
      <h3 class="post-album-title">{title_h}</h3>
      {artist_p}
      <p class="post-album-count">{count} track{plural}</p>
    </div>
  </div>
  <ol class="post-album-tracks">
{track_items}
  </ol>
</div>"#
    )
}

// ─── [[playlist:…]] ───────────────────────────────────────────────────

/// `SOORTEN` uit assets/js/shared/post-music-type.js.
pub const KINDS: [&str; 3] = ["album", "playlist", "mixtape"];

const EDIT_SVG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 20h9"/><path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4 12.5-12.5z"/></svg>"#;
const DELETE_SVG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><line x1="10" y1="11" x2="10" y2="17"/><line x1="14" y1="11" x2="14" y2="17"/><path d="M9 6V4a2 2 0 0 1 2-2h2a2 2 0 0 1 2 2v2"/></svg>"#;
const DEFAULT_ART_SVG: &str = r#"<svg class="audio-default-art" viewBox="0 0 120 120" fill="none" aria-hidden="true"><circle cx="60" cy="60" r="46" fill="currentColor" fill-opacity="0.14" stroke="currentColor" stroke-opacity="0.34" stroke-width="1.6"/><circle cx="60" cy="60" r="37" stroke="currentColor" stroke-opacity="0.22" stroke-width="1.2"/><circle cx="60" cy="60" r="29" stroke="currentColor" stroke-opacity="0.18" stroke-width="1"/><path d="M27 42 A38 38 0 0 1 78 27" stroke="currentColor" stroke-opacity="0.48" stroke-width="2.2" stroke-linecap="round"/><path d="M93 78 A38 38 0 0 1 42 93" stroke="currentColor" stroke-opacity="0.26" stroke-width="1.6" stroke-linecap="round"/><circle cx="60" cy="60" r="18" fill="currentColor" fill-opacity="0.22" stroke="currentColor" stroke-opacity="0.58" stroke-width="1.5"/><path d="M58 66 V51 L68 49 V62" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="55" cy="66" r="3.3" fill="currentColor"/><circle cx="65" cy="63.5" r="3.3" fill="currentColor"/></svg>"#;

/// `embedPlaylistShortcodes(html, playlistLookup, { isAdmin })`:
/// `[[playlist:<id>]]` wordt een albumblok, of een bandje als de playlist een
/// mixtape is. De opzoeker krijgt het id in kleine letters en geeft wat
/// `PlaylistService.get` geeft. Een onbekende playlist of een zonder tracks
/// geeft een korte melding. Met `is_admin` staan er knoppen om te bewerken en
/// te verwijderen bij.
pub fn embed_playlist_shortcodes(html: &str, mut lookup: impl FnMut(&str) -> Option<Value>, is_admin: bool) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)\[\[playlist:([a-z0-9][a-z0-9-]*)\]\]").unwrap());
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| {
        let id = c[1].to_ascii_lowercase();
        let Some(pl) = lookup(&id).filter(ap::is_truthy) else {
            return format!(r#"<div class="post-playlist-missing"><em>Playlist "{}" niet gevonden.</em></div>"#, escape(&id));
        };
        // BEWUST ANDERS DAN NODE: een `tracks` die geen array is telt als leeg;
        // Node gooit daar verderop.
        match pl.get("tracks").and_then(Value::as_array).filter(|t| !t.is_empty()) {
            Some(tracks) => playlist_block(&id, &pl, tracks, is_admin),
            None => format!(
                r#"<div class="post-playlist-empty"><em>Playlist "{}" heeft geen beschikbare tracks.</em></div>"#,
                esc(pl.get("title"))
            ),
        }
    })
    .into_owned()
}

fn playlist_block(id: &str, pl: &Value, tracks: &[Value], is_admin: bool) -> String {
    let dom_id = format!("album-{id}");
    // De soort zoals hij is opgeslagen; een onbekende is een album.
    let kind = match pl.get("kind") {
        Some(Value::String(k)) if KINDS.contains(&k.as_str()) => k.as_str(),
        _ => "album",
    };
    let kind_label = match kind {
        "playlist" => "📃 Playlist",
        "mixtape" => "📼 Mixtape",
        _ => "💿 Album",
    };
    let title_h = esc_or(pl.get("title"), "Naamloos");
    let artist_h = esc_or(pl.get("artist"), "");
    let cover_h = if truthy(pl.get("cover")) { esc(pl.get("cover")) } else { String::new() };

    // De wachtrij voor audio-player.js, in dezelfde vorm als bij een album.
    // De duur gaat mee omdat een bandje een lengte heeft.
    let queue: Vec<Value> = tracks
        .iter()
        .filter(|t| truthy(t.get("url")))
        .map(|t| {
            let mut o = Map::new();
            // Wat `undefined` is, schrijft JSON.stringify niet.
            if let Some(v) = t.get("id") {
                o.insert("id".into(), v.clone());
            }
            o.insert("url".into(), t["url"].clone());
            if let Some(v) = t.get("title") {
                o.insert("title".into(), v.clone());
            }
            o.insert("artist".into(), or(t.get("artist"), or(pl.get("artist"), json!(""))));
            o.insert("cover".into(), or(t.get("cover"), or(pl.get("cover"), json!(""))));
            // `Number(t.duration) || 0`.
            let d = t.get("duration").map_or(f64::NAN, js::json_to_number);
            o.insert("duration".into(), if d.is_nan() || d == 0.0 { json!(0) } else { js::json_number(d) });
            Value::Object(o)
        })
        .collect();
    let album_json = json_attr(&js::stringify(&Value::Array(queue)));

    // De totale duur voor de metaregel: `s + (t.duration || 0)`.
    let total = tracks.iter().fold(Prim::Num(0.0), |s, t| {
        let d = t.get("duration");
        s.plus(if truthy(d) { Prim::of(d) } else { Prim::Num(0.0) })
    });
    let mut meta = Vec::new();
    if truthy(pl.get("year")) {
        meta.push(text(pl.get("year")));
    }
    meta.push(format!("{}{}", tracks.len(), if tracks.len() == 1 { " track" } else { " tracks" }));
    let total_sec = total.num();
    if total_sec > 0.0 {
        let h = (total_sec / 3600.0).floor();
        let m = ((total_sec % 3600.0) / 60.0).floor();
        if h > 0.0 {
            meta.push(format!("{}h {}m", js::number_to_string(h), js::number_to_string(m)));
        } else {
            // `Math.max(1, m)`, waar NaN NaN blijft.
            let m = if m.is_nan() { m } else { m.max(1.0) };
            meta.push(format!("{} min", js::number_to_string(m)));
        }
    }
    let meta_line = escape(&meta.join(" · "));
    let first_url = esc(tracks.iter().find(|t| truthy(t.get("url"))).and_then(|t| t.get("url")));

    // Een playlist toont per track een hoesje, een album een nummer.
    let items: Vec<String> = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let n = i + 1;
            let t_title_h = esc_or(t.get("title"), &format!("Track {n}"));
            let t_artist_h = esc_or(t.get("artist"), "");
            let t_url = esc(t.get("url"));
            let artist_span = if !t_artist_h.is_empty() && t_artist_h != artist_h {
                format!(r#"<span class="pat-artist">{t_artist_h}</span>"#)
            } else {
                String::new()
            };
            // Ook bij nul, zodat de kolom recht blijft.
            let d = Prim::of(t.get("duration")).num();
            let dur_html = if d > 0.0 {
                format!(r#"<span class="pat-duration">{}:{}</span>"#, js::number_to_string((d / 60.0).floor()), pad2(d % 60.0))
            } else {
                r#"<span class="pat-duration pat-duration-empty">—:—</span>"#.to_owned()
            };
            let leader = if kind == "playlist" && truthy(t.get("cover")) {
                format!(r#"<span class="pat-cover" style="background-image:url({})" aria-hidden="true"></span>"#, esc(t.get("cover")))
            } else {
                format!(r#"<span class="pat-num">{n}</span>"#)
            };
            let links = open_in_links(t);
            let tid = t.get("id");
            if !truthy(t.get("url")) {
                let id_attr = if truthy(tid) { format!(r#" id="track-{}""#, text(tid)) } else { String::new() };
                return format!(
                    r#"    <li class="post-album-track-compact post-album-track-compact--static"{id_attr}>
      <div class="pat-row pat-static">
        {leader}
        <span class="pat-meta">
          <span class="pat-title">{t_title_h}</span>
          {artist_span}
        </span>
        {dur_html}
      </div>
      {links}
    </li>"#
                );
            }
            let url = text(t.get("url"));
            let track_base = escape(url.split('?').next().unwrap_or_default());
            let id_attr = if truthy(tid) {
                let tid = text(tid);
                format!(r#" id="track-{tid}" data-pcms-track-id="{tid}""#)
            } else {
                String::new()
            };
            format!(
                r#"    <li class="post-album-track-compact"{id_attr}>
      <button type="button" class="pat-row"
              data-pcms-track-url="{t_url}"
              data-pcms-album-id="{dom_id}"
              data-pcms-track-base="{track_base}"
              aria-label="Speel {t_title_h}">
        {leader}
        <span class="pat-meta">
          <span class="pat-title">{t_title_h}</span>
          {artist_span}
        </span>
        {dur_html}
      </button>
      {links}
    </li>"#
            )
        })
        .collect();
    let track_items = items.join("\n");

    // Het bandje heeft zijn eigen vorm; de wachtrij en de metaregel zijn gedeeld.
    if kind == "mixtape" {
        return render_tape(&Tape {
            dom_id: &dom_id,
            id,
            title_h: &title_h,
            artist_h: &artist_h,
            cover_h: &cover_h,
            meta_line: &meta_line,
            first_url: &first_url,
            album_json: &album_json,
            tracks,
            is_admin,
        });
    }

    let id_h = escape(id);
    let admin = if is_admin {
        format!(
            r#"  <div class="post-album-actions" role="group" aria-label="Playlist beheren">
    <a class="post-album-action" href="/admin/playlists?edit={id_h}" title="Bewerk playlist" aria-label="Bewerk playlist">
      {EDIT_SVG}
    </a>
    <button type="button" class="post-album-action is-danger" data-pcms-playlist-delete="{id_h}" data-pcms-playlist-title="{title_h}" title="Verwijder playlist" aria-label="Verwijder playlist">
      {DELETE_SVG}
    </button>
  </div>
"#
        )
    } else {
        String::new()
    };
    let cover = if cover_h.is_empty() {
        format!(
            r#"<span class="post-album-cover post-album-cover-empty">
             {DEFAULT_ART_SVG}
           </span>"#
        )
    } else {
        format!(r#"<span class="post-album-cover" style="background-image:url('{cover_h}')"></span>"#)
    };
    let artist_p = if artist_h.is_empty() { String::new() } else { format!(r#"<p class="post-album-artist">{artist_h}</p>"#) };
    format!(
        r#"<div class="post-album" id="{dom_id}"
     data-pcms-album='{album_json}'
     data-pcms-album-title="{title_h}"
     data-pcms-album-kind="{kind}"
     data-pcms-playlist-id="{id_h}">
{admin}  <div class="post-album-header">
    <button type="button" class="post-album-cover-btn"
            data-pcms-track-url="{first_url}"
            data-pcms-album-id="{dom_id}"
            aria-label="Speel {kind}">
      {cover}
      <span class="post-album-cover-play" aria-hidden="true">
        <svg viewBox="0 0 24 24"><path d="M8 4l12 8-12 8z" fill="currentColor"/></svg>
      </span>
    </button>
    <div class="post-album-info">
      <p class="post-album-label">{kind_label}</p>
      <h3 class="post-album-title">{title_h}</h3>
      {artist_p}
      <p class="post-album-meta">{meta_line}</p>
    </div>
  </div>
  <ol class="post-album-tracks post-album-tracks-compact" data-album-kind="{kind}">
{track_items}
  </ol>
</div>"#
    )
}

// ─── het bandje ───────────────────────────────────────────────────────

/// Wat `renderTape({ … })` meekrijgt. De `_h`-velden zijn al ge-escapet.
pub struct Tape<'a> {
    pub dom_id: &'a str,
    pub id: &'a str,
    pub title_h: &'a str,
    pub artist_h: &'a str,
    pub cover_h: &'a str,
    pub meta_line: &'a str,
    pub first_url: &'a str,
    pub album_json: &'a str,
    pub tracks: &'a [Value],
    pub is_admin: bool,
}

/// `fmtDur(sec)`: minuten en seconden, de seconden afgerond naar beneden.
fn fmt_dur(sec: f64) -> String {
    format!("{}:{}", js::number_to_string((sec / 60.0).floor()), pad2((sec % 60.0).floor()))
}

/// `renderTape({ … })`: de mixtape als cassette. Je ziet wat erop staat, maar
/// de lijst is geen knoppenrij om in te prikken: je spoelt per nummer vooruit
/// of terug. De afspeelknop draagt dezelfde data-attributen als de albumhoes,
/// dus audio-player.js speelt hem zonder iets nieuws.
pub fn render_tape(t: &Tape<'_>) -> String {
    let Tape { dom_id, id, title_h, artist_h, cover_h, meta_line, first_url, album_json, tracks, is_admin } = *t;
    // `s + (t.duration > 0 ? t.duration : 0)`.
    let total = tracks.iter().fold(Prim::Num(0.0), |s, tr| {
        let d = Prim::of(tr.get("duration"));
        s.plus(if d.num() > 0.0 { d } else { Prim::Num(0.0) })
    });
    let total_label = if total.num() > 0.0 { fmt_dur(total.num()) } else { String::new() };
    let list: Vec<String> = tracks
        .iter()
        .enumerate()
        .map(|(i, tr)| {
            let t_title = esc_or(tr.get("title"), &format!("Track {}", i + 1));
            let t_url = esc_or(tr.get("url"), "");
            let d = Prim::of(tr.get("duration")).num();
            let dur = if d > 0.0 { fmt_dur(d) } else { "—:—".to_owned() };
            format!(
                r#"      <li class="tape-track" data-tape-index="{i}"><button type="button" class="tape-track-btn" data-tape-track="{i}" data-pcms-album-id="{dom_id}" data-pcms-track-url="{t_url}" aria-label="Speel {t_title}"><span class="tape-track-eq" aria-hidden="true"><i></i><i></i><i></i></span><span class="tape-track-title">{t_title}</span><span class="tape-track-dur">{dur}</span></button></li>"#
            )
        })
        .collect();
    let list = list.join("\n");

    let spool = |dir: &str, label: &str, path: &str| {
        format!(
            r#"    <button type="button" class="tape-btn tape-btn--{dir}" data-tape-go="{dir}" aria-label="{label}" title="{label}">
      <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">{path}</svg>
    </button>"#
        )
    };
    let screw = |cx: f64, cy: f64| {
        let n = js::number_to_string;
        format!(
            r#"<g class="tape-screw-group"><circle class="tape-screw" cx="{}" cy="{}" r="4.2"/><line class="tape-screw-slot" x1="{}" y1="{}" x2="{}" y2="{}"/></g>"#,
            n(cx),
            n(cy),
            n(cx - 2.3),
            n(cy - 1.2),
            n(cx + 2.3),
            n(cy + 1.2)
        )
    };
    let teeth: String = [0, 60, 120, 180, 240, 300]
        .iter()
        .map(|a| format!(r#"<rect class="tape-tooth" x="-2.4" y="-13.5" width="4.8" height="8" rx="1" transform="rotate({a})"/>"#))
        .collect();
    let screws = [screw(20.0, 20.0), screw(320.0, 20.0), screw(20.0, 196.0), screw(320.0, 196.0)].concat();

    let id_h = escape(id);
    let total_attr = total.string();
    let admin = if is_admin {
        format!(
            r#"  <div class="post-album-actions" role="group" aria-label="Mixtape beheren">
    <a class="post-album-action" href="/admin/playlists?edit={id_h}" title="Bewerk mixtape" aria-label="Bewerk mixtape">
      {EDIT_SVG}
    </a>
  </div>
"#
        )
    } else {
        String::new()
    };
    let side = if total_label.is_empty() { String::new() } else { format!(" · {total_label}") };
    let thumb = if cover_h.is_empty() {
        String::new()
    } else {
        format!(r#"<img class="tape-label-thumb" src="{cover_h}" alt="" loading="lazy">"#)
    };
    let artist_span = if artist_h.is_empty() { String::new() } else { format!(r#"<span class="tape-artist">{artist_h}</span>"#) };
    let dot = if !artist_h.is_empty() && !meta_line.is_empty() { " · " } else { "" };
    let back = spool("back", "Terugspoelen", r#"<path d="M11 12l9-7v14zM2 12l9-7v14z"/>"#);
    let fwd = spool("fwd", "Vooruitspoelen", r#"<path d="M13 12L4 5v14zM22 12l-9-7v14z"/>"#);
    let counter = if total_label.is_empty() { "0:00".to_owned() } else { format!("0:00 / {total_label}") };

    format!(
        r##"<div class="post-tape" id="{dom_id}"
     data-pcms-album='{album_json}'
     data-pcms-album-title="{title_h}"
     data-pcms-album-kind="mixtape"
     data-pcms-playlist-id="{id_h}"
     data-tape-total="{total_attr}">
{admin}  <div class="tape-shell">
    <div class="tape-stage">
    <svg class="tape-svg" viewBox="0 0 340 216" role="img" aria-label="Cassette" preserveAspectRatio="xMidYMid meet">
      <defs>
        <clipPath id="tapewin-{dom_id}"><rect x="74" y="102" width="192" height="60" rx="8"/></clipPath>
        <linearGradient id="tapebody-{dom_id}" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="currentColor" stop-opacity="0.16"/>
          <stop offset="100%" stop-color="currentColor" stop-opacity="0.02"/>
        </linearGradient>
        <linearGradient id="tapeglass-{dom_id}" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#ffffff" stop-opacity="0.14"/>
          <stop offset="45%" stop-color="#ffffff" stop-opacity="0.02"/>
          <stop offset="100%" stop-color="#000000" stop-opacity="0.18"/>
        </linearGradient>
      </defs>
      <!-- de behuizing met subtiele afschuining -->
      <rect class="tape-body" x="3" y="3" width="334" height="210" rx="13"/>
      <rect x="3" y="3" width="334" height="210" rx="13" fill="url(#tapebody-{dom_id})"/>
      <rect class="tape-body-inner" x="11" y="11" width="318" height="194" rx="9"/>
      <!-- het labelvlak met accentbalk bovenin -->
      <rect class="tape-labelplate" x="24" y="21" width="292" height="70" rx="6"/>
      <path class="tape-label-stripe" d="M30 21 H310 A6 6 0 0 1 316 27 V31 H24 V27 A6 6 0 0 1 30 21 Z"/>
      <!-- vensterframe + bandvenster -->
      <rect class="tape-window-bezel" x="68" y="96" width="204" height="72" rx="11"/>
      <rect class="tape-glass" x="74" y="102" width="192" height="60" rx="8"/>
      <g clip-path="url(#tapewin-{dom_id})">
        <!-- bandpakketten om de spoelen; links loopt leeg terwijl rechts volloopt -->
        <circle class="tape-pack tape-pack--left" cx="118" cy="132" r="33"/>
        <circle class="tape-pack tape-pack--right" cx="222" cy="132" r="19"/>
        <rect class="tape-ribbon" x="118" y="156" width="104" height="3.2" rx="1"/>
        <!-- meetstreepjes middenin het venster -->
        <g class="tape-scale">
          <line x1="154" y1="126" x2="154" y2="138"/>
          <line x1="162" y1="129" x2="162" y2="135"/>
          <line x1="170" y1="124" x2="170" y2="140"/>
          <line x1="178" y1="129" x2="178" y2="135"/>
          <line x1="186" y1="126" x2="186" y2="138"/>
        </g>
      </g>
      <!-- de twee spoelen met 6 tandjes (gecentreerd op 0,0 in translate-groep zodat draaias altijd exact midden blijft) -->
      <g transform="translate(118 132)">
        <g class="tape-reel tape-reel--left">
          <circle class="tape-hub-ring" cx="0" cy="0" r="16.5"/>
          <circle class="tape-hub" cx="0" cy="0" r="13.5"/>
          {teeth}
          <circle class="tape-hub-core" cx="0" cy="0" r="5"/>
        </g>
      </g>
      <g transform="translate(222 132)">
        <g class="tape-reel tape-reel--right">
          <circle class="tape-hub-ring" cx="0" cy="0" r="16.5"/>
          <circle class="tape-hub" cx="0" cy="0" r="13.5"/>
          {teeth}
          <circle class="tape-hub-core" cx="0" cy="0" r="5"/>
        </g>
      </g>
      <!-- glasglans over het venster -->
      <rect x="74" y="102" width="192" height="60" rx="8" fill="url(#tapeglass-{dom_id})" pointer-events="none"/>
      <!-- klassieke koppenbrug onderaan de cassette -->
      <polygon class="tape-bridge" points="80,213 94,176 246,176 260,213"/>
      <circle class="tape-slot tape-slot--capstan" cx="114" cy="196" r="5.5"/>
      <circle class="tape-slot tape-slot--capstan" cx="226" cy="196" r="5.5"/>
      <circle class="tape-slot" cx="142" cy="198" r="4"/>
      <circle class="tape-slot" cx="198" cy="198" r="4"/>
      <rect class="tape-slot" x="157" y="189" width="26" height="14" rx="3"/>
      <!-- schroefjes in de hoeken -->
      {screws}
    </svg>
    <div class="tape-label">
      <div class="tape-label-top">
        <span class="tape-kind">Mixtape</span>
        <span class="tape-side">SIDE A{side}</span>
      </div>
      <div class="tape-label-main">
        {thumb}
        <div class="tape-label-text">
          <h3 class="tape-title">{title_h}</h3>
          <p class="tape-meta-line">{artist_span}{dot}<span class="tape-meta">{meta_line}</span></p>
        </div>
      </div>
    </div>
    </div>
  </div>
  <div class="tape-deck">
    <div class="tape-controls" role="group" aria-label="Bandje bedienen">
{back}
      <button type="button" class="tape-btn tape-btn--play"
              data-pcms-track-url="{first_url}"
              data-pcms-album-id="{dom_id}"
              data-tape-play
              aria-label="Afspelen"
              aria-pressed="false">
        <svg class="icon-play" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 4l12 8-12 8z"/></svg>
      </button>
      <button type="button" class="tape-btn tape-btn--stop" data-tape-stop aria-label="Stop" title="Stop">
        <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="6" width="12" height="12" rx="1.5"/></svg>
      </button>
{fwd}
    </div>
    <div class="tape-readout">
      <div class="tape-readout-row">
        <p class="tape-now" data-tape-now aria-live="polite"></p>
        <span class="tape-counter mono" data-tape-counter>{counter}</span>
      </div>
      <div class="tape-meter" aria-hidden="true"><div class="tape-meter-fill" data-tape-fill></div></div>
    </div>
  </div>
  <ol class="tape-tracks">
{list}
  </ol>
</div>"##
    )
}

// ─── [[link:…]] ───────────────────────────────────────────────────────

/// `platformLabel(provider)`: de naam van een dienst, voor op een knop.
pub fn platform_label(provider: &str) -> &'static str {
    match provider {
        "spotify" => "Spotify",
        "bandcamp" => "Bandcamp",
        "soundcloud" => "SoundCloud",
        "applemusic" => "Apple Music",
        "youtube" => "YouTube",
        "vimeo" => "Vimeo",
        "tidal" => "Tidal",
        "deezer" => "Deezer",
        "mixcloud" => "Mixcloud",
        _ => "External link",
    }
}

/// `detectLinkPlatform(url)`: de dienst aan de hostnaam, ruimer dan
/// [`detect_provider`] (die over spelers gaat). `None` als de URL niet te
/// lezen is, `other` als we de host niet kennen.
pub fn detect_link_platform(url: &str) -> Option<&'static str> {
    // `new URL(url).hostname`: kleine letters, en een IDN als punycode.
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    let has = |s: &str| host.contains(s);
    Some(if has("open.spotify.com") || host == "spotify.com" {
        "spotify"
    } else if has("bandcamp.com") {
        "bandcamp"
    } else if has("soundcloud.com") {
        "soundcloud"
    } else if has("music.apple.com") || has("itunes.apple.com") {
        "applemusic"
    } else if has("youtube.com") || has("youtu.be") || has("music.youtube.com") {
        "youtube"
    } else if has("vimeo.com") {
        "vimeo"
    } else if has("tidal.com") {
        "tidal"
    } else if has("deezer.com") {
        "deezer"
    } else if has("mixcloud.com") {
        "mixcloud"
    } else {
        "other"
    })
}

/// `embedExternalLinkShortcodes(html)`: `[[link:url]]` of
/// `[[link:url|Eigen tekst]]` wordt een knop "Open in <dienst>" die in een
/// nieuw tabblad opent. Zonder http(s) blijft de shortcode staan.
pub fn embed_external_link_shortcodes(html: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[link:([^\]|]+)(?:\|([^\]]+))?\]\]").unwrap());
    if html.is_empty() {
        return String::new();
    }
    RE.replace_all(html, |c: &Captures<'_>| {
        let url = js::trim(&c[1]);
        if !HTTP.is_match(url) {
            return c[0].to_owned();
        }
        let platform = detect_link_platform(url).unwrap_or("other");
        let label = js::trim(c.get(2).map_or("", |m| m.as_str()));
        let button_text =
            if label.is_empty() { format!("Open in {}", platform_label(platform)) } else { label.to_owned() };
        let url_h = escape(url);
        let text_h = escape(&button_text);
        format!(
            r#"<a class="post-audio-external post-audio-external--{platform}" href="{url_h}" target="_blank" rel="noopener noreferrer" data-platform="{platform}">
  <span class="pae-icon" aria-hidden="true">▶</span>
  <span class="pae-text">{text_h}</span>
  <span class="pae-arrow" aria-hidden="true">↗</span>
</a>"#
        )
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_album_id_heeft_de_vorm_van_node() {
        let id = random_album_id();
        assert!(Regex::new(r"^album-[0-9a-z]{8}$").unwrap().is_match(&id), "{id}");
    }

    #[test]
    fn een_duur_als_tekst_wordt_erachter_geplakt() {
        let p = Prim::Num(0.0).plus(Prim::Str("120".into())).plus(Prim::Num(30.0));
        assert_eq!(p.string(), "012030");
        assert_eq!(Prim::Num(1.5).plus(Prim::Bool(true)).string(), "2.5");
    }
}
