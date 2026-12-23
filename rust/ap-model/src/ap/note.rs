//! `buildNote`: een post, of een van onze verzonden antwoorden, als AS2 Note.
//! Uit services/ActivityPubService.js, met wat hij aanroept: de peiling
//! (ap-polls.js), de Emoji Story (emoji-story.js), de guardianship-velden
//! (guardianship/notes.js) en de quote (FEP-044f).
//!
//! Eén ingang voor elke Note, zoals in Node. Een antwoord (een rij uit
//! `ap_outbox`) is de eenvoudige vorm: de inhoud is al gebakken. Een post gaat
//! door de hele pijplijn: titel in de inhoud, afbeeldingen als bijlage, audio
//! als link naar de speler (of als Audio als hij opengezet is), hashtags en
//! URL's als links, en wie er vermeld wordt in `cc`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::music::{self, date_or_throw, range_error, sql_json, sql_truthy};
use super::text::{self, Obj, absolute, esc, guess_media_type};
use crate::ap::{CONTEXT, PUBLIC, actor_id, is_truthy, note_id};
use crate::js;
use crate::row::JsRow;

/// `FEDI_CARD_VER`: verhoogd als de spelerkaart van vorm verandert, zodat
/// Mastodon hem opnieuw ophaalt.
const FEDI_CARD_VER: &str = "2";

/// Waar een Note gebouwd wordt.
pub struct NoteEnv<'a> {
    pub base: &'a str,
    pub pap: bool,
    pub raw_content: bool,
}

impl<'a> NoteEnv<'a> {
    pub fn new(base: &'a str, pap: bool) -> Self {
        Self { base, pap, raw_content: false }
    }
}

static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?:").unwrap());
static HTTP_SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());

/// `toISO(v)` uit ActivityPubService: SQLite-tijd als UTC, en bij niets of
/// onzin het huidige moment. Een tijd met `T` maar zonder zone las Node hier
/// lokaal; Rust leest elke databasetijd als UTC (zie `js::db_date_parse`).
fn to_iso(v: &rusqlite::types::Value) -> String {
    if !sql_truthy(v) {
        return js::now_iso();
    }
    let s = match v {
        rusqlite::types::Value::Text(t) => t.clone(),
        rusqlite::types::Value::Integer(n) => n.to_string(),
        rusqlite::types::Value::Real(f) => js::number_to_string(*f),
        _ => String::new(),
    };
    let s = if s.contains('T') || s.contains('Z') { s } else { format!("{}Z", s.replacen(' ', "T", 1)) };
    js::db_date_parse(&s).and_then(js::iso).unwrap_or_else(js::now_iso)
}

/// `new Date(a || b || Date.now()).toISOString()`.
fn published(post: &JsRow) -> rusqlite::Result<String> {
    for col in ["published_at", "created_at"] {
        if post.truthy(col) {
            return date_or_throw(post.value(col));
        }
    }
    Ok(js::now_iso())
}

/// `hasGuardiansProps(slug)`: de hint dat de schrijver een ward is.
fn has_guardians(conn: &Connection, slug: &str, out: &mut Obj) {
    if !slug.is_empty() && crate::ap::actor::list_guardians(conn, slug).is_ok_and(|g| !g.is_empty()) {
        out.set("shaer:hasGuardians", true);
    }
}

/// `normalizeEmojiStory(raw)`: de bron van een Emoji Story zoals hij uit mag,
/// of `None`.
pub fn normalize_emoji_story(raw: &Value) -> Option<Value> {
    const SIZE: f64 = 25.0;
    static CONTROL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\x00-\x1f\x7f]").unwrap());
    static RENDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/media/[A-Za-z0-9_./-]+$").unwrap());
    let obj = raw.as_object()?;
    let cells_in = obj.get("cells")?.as_array()?;
    let mut seen = HashSet::new();
    let mut cells: Vec<(i64, i64, Value)> = Vec::new();
    for c in cells_in.iter().take((SIZE * SIZE) as usize) {
        let Some(c) = c.as_object() else { continue };
        // Een ontbrekend veld is `undefined`, en `Number(undefined)` is NaN.
        let r = c.get("r").map_or(f64::NAN, js::json_to_number);
        let k = c.get("c").map_or(f64::NAN, js::json_to_number);
        if !is_integer(r) || !is_integer(k) || r < 0.0 || k < 0.0 || r >= SIZE || k >= SIZE {
            continue;
        }
        let e = match c.get("e") {
            Some(Value::String(s)) => js::trim(&CONTROL.replace_all(s, "")).to_owned(),
            _ => String::new(),
        };
        if e.is_empty() || js::utf16_len(&e) > 16 {
            continue;
        }
        let (r, k) = (r as i64, k as i64);
        if !seen.insert((r, k)) {
            continue;
        }
        let mut cel = Map::new();
        cel.insert("r".into(), json!(r));
        cel.insert("c".into(), json!(k));
        cel.insert("e".into(), json!(e));
        if let Some(Value::String(b)) = c.get("b") {
            let b = js::slice_utf16(js::trim(&CONTROL.replace_all(b, " ")), 140).to_owned();
            if !b.is_empty() {
                cel.insert("b".into(), json!(b));
            }
        }
        cells.push((r, k, Value::Object(cel)));
    }
    if cells.is_empty() {
        return None;
    }
    cells.sort_by_key(|(r, k, _)| (*r, *k));
    let mut out = Obj::new();
    out.set("v", 1).set("cols", 25).set("rows", 25).set("cells", cells.into_iter().map(|c| c.2).collect::<Vec<_>>());
    if let Some(Value::String(render)) = obj.get("render") {
        if RENDER.is_match(render) {
            out.set("render", render.clone());
        }
    }
    Some(out.build())
}

fn is_integer(n: f64) -> bool {
    n.is_finite() && n.fract() == 0.0
}

/// `parseEmojiStory(json)` uit de kolom.
pub fn parse_emoji_story(row: &JsRow) -> Option<Value> {
    let raw = row.or("emoji_story_json")?;
    normalize_emoji_story(&serde_json::from_str(&raw).ok()?)
}

/// De Emoji Story met een absolute `render`.
fn story_with_render(story: Value, render_abs: impl Fn(&str) -> String) -> Value {
    let mut story = story;
    if let Some(r) = story.get("render").and_then(Value::as_str).map(str::to_owned) {
        story["render"] = json!(render_abs(&r));
    }
    story
}

/// Een eigen peiling (`parseOwnPoll`).
pub struct Poll {
    pub multiple: bool,
    pub options: Vec<String>,
    pub end_time: Value,
    pub closed: bool,
}

pub fn parse_own_poll(raw: Option<String>) -> Option<Poll> {
    let d: Value = serde_json::from_str(&raw?).ok()?;
    if !is_truthy(&d) {
        return None;
    }
    let options: Vec<String> = d
        .get("options")?
        .as_array()?
        .iter()
        .map(|o| {
            let x = match o.get("name") {
                Some(n) if !n.is_null() && o.is_object() => n,
                _ => o,
            };
            let s = if is_truthy(x) { js::to_js_string(x) } else { String::new() };
            js::slice_utf16(&s, 300).to_owned()
        })
        .filter(|n| !n.is_empty())
        .collect();
    if options.len() < 2 {
        return None;
    }
    let end_time = d.get("endTime").filter(|v| is_truthy(v)).cloned().unwrap_or(Value::Null);
    let closed = d.get("closed").is_some_and(is_truthy)
        || (is_truthy(&end_time)
            && js::date_parse(&js::to_js_string(&end_time)).is_some_and(|t| t <= jiff::Timestamp::now()));
    Some(Poll { multiple: d.get("multiple").is_some_and(is_truthy), options, end_time, closed })
}

/// `pollTally(postId)`: per keuze het aantal stemmen, en hoeveel stemmers.
fn poll_tally(conn: &Connection, post_id: &rusqlite::types::Value) -> (HashMap<String, Value>, i64) {
    let mut counts = HashMap::new();
    let mut voters = 0;
    let attempt = |counts: &mut HashMap<String, Value>, voters: &mut i64| -> rusqlite::Result<()> {
        let mut stmt = conn.prepare("SELECT choice, COUNT(*) AS n FROM poll_votes WHERE post_id = ? GROUP BY choice")?;
        let rows = stmt.query_map([post_id], |r| Ok((r.get::<_, rusqlite::types::Value>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (choice, n) = row?;
            counts.insert(js::to_js_string(&sql_json(&choice)), json!(n));
        }
        *voters = conn.query_row(
            "SELECT COUNT(DISTINCT actor_uri) AS n FROM poll_votes WHERE post_id = ?",
            [post_id],
            |r| r.get::<_, i64>(0),
        )?;
        Ok(())
    };
    let _ = attempt(&mut counts, &mut voters);
    (counts, voters)
}

/// `applyPollToNote(note, postId, poll)`: de Note wordt een Question met de
/// opties en de stand, en zonder bijlagen.
fn apply_poll(conn: &Connection, note: &mut Obj, post_id: &rusqlite::types::Value, poll: &Poll) -> rusqlite::Result<()> {
    let (counts, voters) = poll_tally(conn, post_id);
    let opts: Vec<Value> = poll
        .options
        .iter()
        .map(|name| {
            let n = counts.get(name).filter(|v| is_truthy(v)).cloned().unwrap_or(json!(0));
            json!({ "type": "Note", "name": name, "replies": { "type": "Collection", "totalItems": n } })
        })
        .collect();
    note.set("type", "Question");
    note.set(if poll.multiple { "anyOf" } else { "oneOf" }, Value::Array(opts));
    let end = if is_truthy(&poll.end_time) { Some(js::json_date_iso(&poll.end_time).ok_or_else(range_error)?) } else { None };
    note.opt("endTime", end.clone());
    if poll.closed {
        note.set("closed", end.unwrap_or_else(js::now_iso));
    }
    note.set("votersCount", voters);
    note.0.shift_remove("attachment");
    Ok(())
}

/// `applyQuoteProps(note, quoteUri, quoteActor)` (FEP-044f).
fn apply_quote(note: &mut Obj, quote_uri: &rusqlite::types::Value, quote_actor: &rusqlite::types::Value) {
    let rusqlite::types::Value::Text(uri) = quote_uri else { return };
    if !HTTP_SLASHES.is_match(uri) {
        return;
    }
    note.set("quote", uri.clone()).set("quoteUrl", uri.clone()).set("_misskey_quote", uri.clone());
    if let Some(Value::Array(tags)) = note.0.get_mut("tag") {
        tags.push(json!({
            "type": "Link",
            "mediaType": "application/ld+json; profile=\"https://www.w3.org/ns/activitystreams\"",
            "href": uri,
            "rel": ["https://misskey-hub.net/ns#_misskey_quote"],
            "name": uri,
        }));
    }
    if let rusqlite::types::Value::Text(actor) = quote_actor {
        if HTTP_SLASHES.is_match(actor) {
            if let Some(Value::Array(cc)) = note.0.get_mut("cc") {
                if !cc.iter().any(|c| c.as_str() == Some(actor)) {
                    cc.push(json!(actor));
                }
            }
        }
    }
}

/// `noteAudience(post)`: public, followers of direct.
pub fn note_audience(post: &JsRow) -> &'static str {
    let vis = post.str("ap_visibility");
    if vis.as_deref() == Some("direct") {
        "direct"
    } else if post.truthy("fan_only") || vis.as_deref() == Some("friends") {
        "followers"
    } else {
        "public"
    }
}

/// `buildReplyNote(base, site, row)`: een van onze verzonden notes uit
/// `ap_outbox`.
pub fn build_reply_note(conn: &Connection, env: &NoteEnv<'_>, site: &JsRow, row: &JsRow) -> rusqlite::Result<Value> {
    let base = env.base;
    let slug = site.str("slug").unwrap_or_default();
    let id = note_id(base, &row.str("id").unwrap_or_default());
    let me = actor_id(base, &slug);
    let vis = row.str("visibility");
    let direct = vis.as_deref() == Some("direct");
    let attachment = row.or("attachments").and_then(|raw| reply_attachments(base, &raw));
    let mut n = Obj::new();
    n.set("id", id.clone()).set("type", "Note").set("attributedTo", me.clone());
    if row.truthy("in_reply_to") {
        n.set("inReplyTo", sql_json(row.value("in_reply_to")));
    }
    if !direct {
        n.set("replies", format!("{id}/replies"));
    }
    if row.truthy("context") {
        n.set("context", sql_json(row.value("context")));
    }
    let content = sql_json(row.value("content"));
    n.set("content", content.clone());
    if row.truthy("language") {
        let mut map = Map::new();
        map.insert(row.str("language").unwrap_or_default(), content);
        n.set("contentMap", Value::Object(map));
    }
    n.opt("attachment", attachment);
    if env.pap {
        n.set("url", id.clone());
    } else if row.truthy("post_slug") {
        n.set("url", format!("{base}/{}", js::encode_uri_component(&row.str("post_slug").unwrap_or_default())));
    }
    n.set("published", to_iso(row.value("created_at")));
    let to = if direct {
        let raw = row.or("to_actors").unwrap_or_else(|| "[]".into());
        serde_json::from_str::<Value>(&raw)
            .map_err(|e| rusqlite::Error::UserFunctionError(format!("SyntaxError: {e}").into()))?
    } else if row.truthy("to_actor") {
        json!([sql_json(row.value("to_actor"))])
    } else if vis.as_deref() == Some("friends") {
        json!([format!("{me}/followers")])
    } else {
        json!([PUBLIC])
    };
    n.set("to", to);
    n.set(
        "cc",
        if direct {
            json!([])
        } else if vis.as_deref() == Some("friends") {
            json!([format!("{me}/followers")])
        } else {
            json!([PUBLIC, format!("{me}/followers")])
        },
    );
    if direct && row.truthy("help_request") {
        n.set("shaer:helpRequest", true);
    }
    if direct && row.truthy("wave") {
        n.set("shaer:wave", true);
    }
    if direct && row.truthy("away_until") {
        n.set("shaer:away", true).set("endTime", date_or_throw(row.value("away_until"))?);
    }
    has_guardians(conn, &slug, &mut n);
    if let Some(story) = parse_emoji_story(row) {
        n.set("shaer:emojiStory", story_with_render(story, |r| format!("{base}{r}")));
    }
    let content = row.str("content").unwrap_or_default();
    let mut tags = text::mention_tags(&content);
    tags.extend(text::hashtag_tags(base, &content));
    n.set("tag", tags);
    Ok(n.build())
}

/// De bijlagen van een antwoord (`attachments`, JSON). Een fout in een van de
/// items laat de hele lijst vallen, zoals de try in Node.
fn reply_attachments(base: &str, raw: &str) -> Option<Value> {
    let list: Value = serde_json::from_str(raw).ok()?;
    let list = list.as_array().filter(|l| !l.is_empty())?;
    let mut out = Vec::new();
    for a in list {
        let mt = a.get("mediaType")?.as_str()?;
        let kind = if mt.starts_with("image/") {
            "Image"
        } else if mt.starts_with("audio/") {
            "Audio"
        } else {
            "Video"
        };
        let url = match a.get("url") {
            Some(u) => js::to_js_string(u),
            None => "undefined".into(),
        };
        let url = if HTTP.is_match(&url) { url } else { format!("{base}{url}") };
        let mut item = Obj::new();
        item.set("type", kind).set("mediaType", mt).set("url", url);
        if let Some(name) = a.get("name").filter(|n| is_truthy(n)) {
            item.set("name", name.clone());
        }
        out.push(item.build());
    }
    Some(Value::Array(out))
}

/// Een bijlage in wording: de URL, de beschrijving, en wat C2S erbij gaf.
#[derive(Default)]
struct Media {
    url: String,
    name: Value,
    media_type: Option<Value>,
    poster: Option<String>,
    /// Van een eigen video (shaer-3y5a.1): wat een andere server er graag bij weet.
    duration: Option<f64>,
    width: Option<i64>,
    height: Option<i64>,
}

/// `buildNote(base, site, post)` voor een post uit `posts`. Alleen de kolommen
/// die de aanroeper selecteerde tellen: een ontbrekende is `undefined`.
pub fn build_note(conn: &Connection, env: &NoteEnv<'_>, site: &JsRow, post: &JsRow) -> rusqlite::Result<Value> {
    let base = env.base;
    let slug = site.str("slug").unwrap_or_default();
    let id = note_id(base, &post.str("id").unwrap_or_default());
    let a_id = actor_id(base, &slug);
    let followers = format!("{a_id}/followers");
    let permalink = if env.pap {
        id.clone()
    } else {
        format!("{base}/{}", js::encode_uri_component(&post.str("slug").unwrap_or_else(|| "undefined".into())))
    };
    let title = post.or("title");
    let title_html = title.as_ref().map(|t| format!("<p><strong>{}</strong></p>", esc(t))).unwrap_or_default();
    let content = post.or("content").unwrap_or_default();

    if post.truthy("paid") {
        return paid_teaser(conn, env, site, post, &id, &a_id, &permalink, &title_html, &content);
    }

    static AUDIO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):").unwrap());
    let had_audio = AUDIO.is_match(&content);
    let playable = music::has_playable_audio(conn, &content, site.value("id"));
    let has_embed = {
        static EMBED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[embed:").unwrap());
        static URL: LazyLock<Regex> = LazyLock::new(|| text::js_re(r#"(?i)https?://[^JS_SPACE"'<>]+"#));
        EMBED.is_match(&content) || URL.find_iter(&content).any(|m| text::has_embed_provider(m.as_str()))
    };
    let track_embed_links = if playable { Vec::new() } else { track_embed_links(conn, &content) };
    let no_images = playable || has_embed || !track_embed_links.is_empty();

    let mut urls: Vec<Media> = Vec::new();
    c2s_attachments(base, post, &mut urls);
    // Een video uit de webeditor staat als tag in de tekst. Voor de cover: is de
    // eerste bijlage een video, dan toont Mastodon de speler.
    for v in klonkt_storage::videos::video_attachments(conn, &content)? {
        urls.push(Media {
            url: absolute(base, &v.url),
            name: Value::Null,
            media_type: Some(json!("video/mp4")),
            poster: v.poster.map(|p| absolute(base, &p)),
            duration: v.duration,
            width: v.width,
            height: v.height,
        });
    }
    let cover_name = |p: &JsRow| if p.truthy("cover_alt") { sql_json(p.value("cover_alt")) } else { json!("") };
    if post.truthy("cover_video_url") && !no_images {
        urls.push(Media { url: absolute(base, &post.str("cover_video_url").unwrap_or_default()), name: cover_name(post), media_type: None, poster: None, ..Default::default() });
    } else if post.truthy("cover_image_url") && !no_images {
        urls.push(Media { url: absolute(base, &post.str("cover_image_url").unwrap_or_default()), name: cover_name(post), media_type: None, poster: None, ..Default::default() });
    }
    static IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<img(?-u:\b)[^>]*>").unwrap());
    static SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?-u:\b)src="([^"]+)""#).unwrap());
    static ALT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?-u:\b)alt="([^"]*)""#).unwrap());
    let mut body = content.clone();
    if !no_images {
        for m in IMG.find_iter(&body) {
            let tag = m.as_str();
            let Some(src) = SRC.captures(tag).map(|c| c[1].to_owned()) else { continue };
            if !(HTTP_SLASHES.is_match(&src) || src.starts_with("/media/")) {
                continue;
            }
            let alt = ALT.captures(tag).map(|c| c[1].to_owned()).unwrap_or_default();
            urls.push(Media { url: absolute(base, &src), name: json!(alt), media_type: None, poster: None, ..Default::default() });
        }
    }
    body = IMG.replace_all(&body, "").into_owned();
    for t in ["video", "audio"] {
        let pair = Regex::new(&format!(r"(?i)<{t}(?-u:\b)[^>]*>[\s\S]*?</{t}>")).unwrap();
        let single = Regex::new(&format!(r"(?i)<{t}(?-u:\b)[^>]*/?>")).unwrap();
        body = pair.replace_all(&body, "").into_owned();
        body = single.replace_all(&body, "").into_owned();
    }
    let labels = audio_labels(conn, site, &body);
    let open_audio = music::open_audio_attachments(conn, base, site, post);
    static SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):[^\]]+\]\]").unwrap());
    static EMBED_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[embed:([^\]]+)\]\]").unwrap());
    if !env.raw_content {
        body = SHORTCODE.replace_all(&body, "").into_owned();
    }
    body = EMBED_CODE
        .replace_all(&body, |c: &regex::Captures<'_>| {
            let u = esc(&js::trim(&c[1]).replace("&amp;", "&"));
            format!("<p><a href=\"{u}\">{u}</a></p>")
        })
        .into_owned();
    if had_audio && !env.raw_content {
        let lbl = labels
            .iter()
            .take(4)
            .map(|(tid, t)| match tid {
                Some(tid) if !env.pap => format!("<a href=\"{permalink}#track-{}\">{}</a>", esc(tid), esc(t)),
                _ => esc(t),
            })
            .collect::<Vec<_>>()
            .join(", ");
        if !track_embed_links.is_empty() {
            body.push_str(&format!("<p>🎵 {}</p>", if lbl.is_empty() { String::new() } else { format!("<strong>{lbl}</strong>") }));
            for u in &track_embed_links {
                let eu = esc(u);
                body.push_str(&format!("<p><a href=\"{eu}\">{eu}</a></p>"));
            }
        } else {
            let listen = if playable && !env.pap { format!("{permalink}?fc={FEDI_CARD_VER}") } else { permalink.clone() };
            let site_title = site.or("title").unwrap_or_else(|| "the site".into());
            body.push_str(&format!(
                "<p>🎵 {}<a href=\"{listen}\">listen on {}</a></p>",
                if lbl.is_empty() { String::new() } else { format!("<strong>{lbl}</strong> — ") },
                esc(&site_title)
            ));
        }
    }
    static NEWLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r?\n").unwrap());
    body = NEWLINE.replace_all(&body, "<br>").into_owned();
    body = text::link_hashtags(base, &body);
    body = text::link_urls(&body);
    {
        let inline: HashSet<String> = text::hashtag_tags(base, &body)
            .iter()
            .map(|h| h["name"].as_str().unwrap_or_default()[1..].to_lowercase())
            .collect();
        let mut added = HashSet::new();
        let links: Vec<String> = text::normalize_tags(text_column(post, "tags").as_deref())
            .iter()
            .filter_map(text::tag_parts)
            .filter(|p| !inline.contains(&p.slug) && added.insert(p.slug.clone()))
            .map(|p| {
                format!(
                    "<a href=\"{base}/tag/{}\" class=\"mention hashtag\" rel=\"tag\">#{}</a>",
                    js::encode_uri_component(&p.slug),
                    p.label
                )
            })
            .collect();
        if !links.is_empty() {
            body.push_str(&format!("<p>{}</p>", links.join(" ")));
        }
    }
    let mut seen = HashSet::new();
    let mut attachment: Vec<Value> = urls
        .into_iter()
        .filter(|x| !x.url.is_empty() && seen.insert(x.url.clone()))
        .map(|x| {
            let mt = x.media_type.filter(is_truthy).unwrap_or_else(|| json!(guess_media_type(&x.url)));
            let mts = js::to_js_string(&mt).to_lowercase();
            let kind = if mts.starts_with("image/") {
                "Image"
            } else if mts.starts_with("video/") {
                "Video"
            } else if mts.starts_with("audio/") {
                "Audio"
            } else {
                "Document"
            };
            let mut a = Obj::new();
            a.set("type", kind).set("mediaType", mt).set("url", x.url);
            if is_truthy(&x.name) {
                a.set("name", js::slice_utf16(&js::to_js_string(&x.name), 1500).to_owned());
            }
            if let Some(p) = x.poster {
                a.set("icon", json!({ "type": "Image", "url": p }));
            }
            if let Some(d) = x.duration {
                a.set("duration", format!("PT{}S", js::math_round(d).max(1.0)));
            }
            if let (Some(w), Some(h)) = (x.width, x.height) {
                a.set("width", w).set("height", h);
            }
            a.build()
        })
        .collect();
    attachment.extend(open_audio);
    if let Some(tape) = music::mixtape_attachment(conn, base, site, post) {
        attachment.push(tape);
    }

    let mentions = text::mention_tags(&body);
    let mention_cc: Vec<Value> = mentions.iter().map(|t| t["href"].clone()).collect();
    let vis = post.str("ap_visibility");
    let direct = vis.as_deref() == Some("direct");
    let quiet = vis.as_deref() == Some("quiet");
    let fan_only = post.truthy("fan_only");
    let mut note = Obj::new();
    note.set("id", id.clone())
        .set("type", "Note")
        .set("attributedTo", a_id.clone())
        .set("content", format!("{title_html}{body}"))
        .set("url", permalink.clone())
        .set("published", published(post)?);
    note.set(
        "to",
        if direct {
            Value::Array(mention_cc.clone())
        } else if fan_only || quiet {
            json!([followers])
        } else {
            json!([PUBLIC])
        },
    );
    let cc = if direct {
        Vec::new()
    } else {
        let mut cc: Vec<Value> = Vec::new();
        let mut push = |v: Value| {
            if !cc.contains(&v) {
                cc.push(v);
            }
        };
        if quiet {
            push(json!(PUBLIC));
        }
        if !(fan_only || quiet) {
            push(json!(followers));
        }
        for m in &mention_cc {
            push(m.clone());
        }
        cc
    };
    note.set("cc", cc);
    let mut tags = text::build_hashtag_list(base, text_column(post, "tags").as_deref(), &body, false);
    tags.extend(mentions);
    tags.extend(music::playlist_link_tags(conn, base, site, &content, Some(post)));
    note.set("tag", tags).set("replies", format!("{id}/replies")).set("sensitive", post.truthy("nsfw"));
    has_guardians(conn, &slug, &mut note);
    apply_quote(&mut note, post.value("quote_uri"), post.value("quote_actor"));
    if let Some(story) = parse_emoji_story(post) {
        note.set("shaer:emojiStory", story_with_render(story, |r| absolute(base, r)));
    }
    if post.truthy("nsfw") {
        note.set("summary", warning(post));
    }
    if !attachment.is_empty() {
        note.set("attachment", attachment);
    }
    if post.truthy("cover_image_url") && no_images {
        let cov = absolute(base, &post.str("cover_image_url").unwrap_or_default());
        let mut img = Obj::new();
        img.set("type", "Image").set("mediaType", guess_media_type(&cov)).set("url", cov);
        if post.truthy("cover_alt") {
            img.set("name", js::slice_utf16(&post.str("cover_alt").unwrap_or_default(), 1500).to_owned());
        }
        note.set("image", img.build());
    }
    if playable && !env.pap {
        note.set("embedUrl", format!("{base}/embed?post={}", js::encode_uri_component(&post.str("slug").unwrap_or_else(|| "undefined".into()))));
    }
    static LANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]{2,3}(-[A-Za-z]{2,4})?$").unwrap());
    if let Some(lang) = post.or("language").filter(|l| LANG.is_match(l)) {
        let content = note.0["content"].clone();
        let mut map = Map::new();
        map.insert(lang, content);
        note.set("contentMap", Value::Object(map));
    }
    if let Some(poll) = parse_own_poll(post.or("poll_json")) {
        apply_poll(conn, &mut note, post.value("id"), &poll)?;
    }
    Ok(note.build())
}

/// Een kolom als tekst, alleen als hij tekst is: `normalizeTags` doet niets
/// met een getal.
pub fn text_column(post: &JsRow, col: &str) -> Option<String> {
    match post.value(col) {
        rusqlite::types::Value::Text(t) => Some(t.clone()),
        _ => None,
    }
}

/// `post.content_warning || 'Gevoelige inhoud'`.
fn warning(post: &JsRow) -> Value {
    if post.truthy("content_warning") { sql_json(post.value("content_warning")) } else { json!("Gevoelige inhoud") }
}

/// De externe links van tracks zonder eigen bestand (Spotify, YouTube,
/// SoundCloud), ontdubbeld, hooguit zes.
fn track_embed_links(conn: &Connection, content: &str) -> Vec<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[track:([A-Za-z0-9_-]+)\]\]").unwrap());
    let mut out: Vec<String> = Vec::new();
    let mut attempt = || -> rusqlite::Result<()> {
        for c in RE.captures_iter(content) {
            let row = conn
                .query_row(
                    "SELECT media_id, link_spotify, link_youtube, link_soundcloud FROM audio_tracks WHERE id = ?",
                    [&c[1]],
                    JsRow::from_row,
                )
                .optional()?;
            let Some(r) = row else { continue };
            if r.truthy("media_id") {
                continue;
            }
            for col in ["link_spotify", "link_youtube", "link_soundcloud"] {
                if let rusqlite::types::Value::Text(u) = r.value(col) {
                    if HTTP_SLASHES.is_match(u) && !out.contains(u) {
                        out.push(u.clone());
                    }
                }
            }
        }
        Ok(())
    };
    let _ = attempt();
    out.truncate(6);
    out
}

/// De titels van de audio in een post, in de volgorde van de post, elk met
/// zijn track-id voor een link naar `#track-<id>`.
fn audio_labels(conn: &Connection, site: &JsRow, body: &str) -> Vec<(Option<String>, String)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\[\[(track|album|playlist):([^\]]+)\]\]").unwrap());
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut add = |id: Option<String>, title: &rusqlite::types::Value| {
        let t = if sql_truthy(title) { js::to_js_string(&sql_json(title)) } else { String::new() };
        let t = js::trim(&t).to_owned();
        if t.is_empty() {
            return;
        }
        let key = id.clone().filter(|i| !i.is_empty()).unwrap_or_else(|| format!("naam:{t}"));
        if !seen.insert(key) {
            return;
        }
        out.push((id.filter(|i| !i.is_empty()), t));
    };
    let mut attempt = || -> rusqlite::Result<()> {
        for c in RE.captures_iter(body) {
            let kind = c[1].to_lowercase();
            let value = js::trim(&c[2]).to_owned();
            let sql = match kind.as_str() {
                "track" => "SELECT id, title FROM audio_tracks WHERE id = ?",
                "album" => "SELECT id, title FROM audio_tracks WHERE site_id = ? AND album = ? ORDER BY rowid",
                _ => "SELECT t.id, t.title FROM playlist_tracks pt JOIN audio_tracks t ON t.id = pt.track_id WHERE pt.playlist_id = ? ORDER BY pt.position",
            };
            let mut stmt = conn.prepare(sql)?;
            let rows: Vec<JsRow> = if kind == "album" {
                stmt.query_map(params![site.value("id"), value], JsRow::from_row)?.collect::<rusqlite::Result<_>>()?
            } else {
                stmt.query_map([&value], JsRow::from_row)?.collect::<rusqlite::Result<_>>()?
            };
            let rows = if kind == "track" { rows.into_iter().take(1).collect() } else { rows };
            if kind == "album" && rows.is_empty() {
                add(None, &rusqlite::types::Value::Text(value));
                continue;
            }
            for r in rows {
                add(r.or("id"), r.value("title"));
            }
        }
        Ok(())
    };
    let _ = attempt();
    out
}

/// De bijlagen die een C2S-client meegaf (`c2s_attachments`), met hun echte
/// mediaType. Wat geen array is levert niets; een item met een URL die geen
/// tekst is, gooide in Node een TypeError en stopte de lus daar.
fn c2s_attachments(base: &str, post: &JsRow, urls: &mut Vec<Media>) {
    let raw = post.or("c2s_attachments").unwrap_or_else(|| "[]".into());
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&raw) else { return };
    for a in list {
        let Some(url) = a.get("url").filter(|u| is_truthy(u)) else { continue };
        let Some(url) = url.as_str() else { return };
        let poster = match a.get("poster").filter(|p| is_truthy(p)) {
            Some(Value::String(p)) => Some(absolute(base, p)),
            Some(_) => return,
            None => None,
        };
        urls.push(Media {
            url: absolute(base, url),
            name: a.get("name").filter(|n| is_truthy(n)).cloned().unwrap_or(json!("")),
            media_type: a.get("mediaType").cloned(),
            poster,
            ..Default::default()
        });
    }
}

/// Wat er van een betaalde post openbaar is: de excerpt, of anders de eerste
/// alinea van `content` zonder opmaak, op 280 tekens.
pub fn paid_teaser_text(post: &JsRow, content: &str) -> String {
    static FIRST_P: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<p[^>]*>([\s\S]*?)</p>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&[a-z#0-9]+;").unwrap());
    let first_p = FIRST_P.captures(content).map(|c| c[1].to_owned()).unwrap_or_default();
    let excerpt = post.or("excerpt").unwrap_or_default();
    match js::trim(&excerpt) {
        "" => {
            let t = TAG.replace_all(&first_p, " ");
            let t = ENTITY.replace_all(&t, " ");
            let t = collapse_js_space(&t);
            js::slice_utf16(js::trim(&t), 280).to_owned()
        }
        e => e.to_owned(),
    }
}

/// De betaalde post: een openbare teaser met een link, nooit de volledige
/// tekst. De opengezette audio reist wel mee, met het bandje als er iets open
/// in zit.
#[allow(clippy::too_many_arguments)]
fn paid_teaser(
    conn: &Connection,
    env: &NoteEnv<'_>,
    site: &JsRow,
    post: &JsRow,
    id: &str,
    a_id: &str,
    permalink: &str,
    title_html: &str,
    content: &str,
) -> rusqlite::Result<Value> {
    let base = env.base;
    let teaser = paid_teaser_text(post, content);
    let mut open = music::open_audio_attachments(conn, base, site, post);
    if let Some(tape) = music::mixtape_attachment(conn, base, site, post) {
        if !open.is_empty() {
            open.push(tape);
        }
    }
    let mut n = Obj::new();
    n.set("@context", CONTEXT.clone())
        .set("id", id)
        .set("type", "Note")
        .set("attributedTo", a_id)
        .set(
            "content",
            format!(
                "{title_html}<p>{}{}</p><p><a href=\"{permalink}\">Lees de volledige post (supporters)</a></p>",
                esc(&teaser),
                if teaser.is_empty() { "" } else { "…" }
            ),
        )
        .set("url", permalink)
        .set("published", {
            let v = if post.truthy("published_at") { post.value("published_at") } else { post.value("created_at") };
            to_iso(v)
        });
    if !open.is_empty() {
        n.set("attachment", open);
    }
    n.set("to", json!([PUBLIC]))
        .set("cc", json!([format!("{a_id}/followers")]))
        .set("tag", text::hashtag_tags(base, content))
        .set("replies", format!("{id}/replies"))
        .set("sensitive", post.truthy("nsfw"));
    if post.truthy("nsfw") {
        n.set("summary", warning(post));
    }
    has_guardians(conn, &site.str("slug").unwrap_or_default(), &mut n);
    Ok(n.build())
}

/// `.replace(/\s+/g, ' ')` met JavaScripts witruimte.
fn collapse_js_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if js::is_js_whitespace(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_emoji_story_zoals_hij_uit_mag() {
        let raw = json!({
            "cells": [
                { "r": 2, "c": "1", "e": " 🐱\u{1} ", "b": "  hoi\njij " },
                { "r": 0, "c": 5, "e": "🌳" },
                { "r": 0, "c": 5, "e": "dubbel" },
                { "r": 25, "c": 0, "e": "buiten" },
                { "r": 1.5, "c": 0, "e": "half" },
                { "r": 1, "c": 1, "e": "" },
                { "c": 1, "e": "geen rij" },
                { "r": null, "c": 3, "e": "null is nul" },
                "geen object",
            ],
            "render": "/media/story.png",
        });
        let s = normalize_emoji_story(&raw).unwrap();
        assert_eq!(
            s,
            json!({ "v": 1, "cols": 25, "rows": 25, "cells": [
                { "r": 0, "c": 3, "e": "null is nul" },
                { "r": 0, "c": 5, "e": "🌳" },
                { "r": 2, "c": 1, "e": "🐱", "b": "hoi jij" },
            ], "render": "/media/story.png" })
        );
        assert!(normalize_emoji_story(&json!({ "cells": [] })).is_none());
        assert!(normalize_emoji_story(&json!({ "cells": [{ "r": 0, "c": 0, "e": "x" }], "render": "/elders/x.png" })).unwrap().get("render").is_none());
    }

    #[test]
    fn een_eigen_peiling() {
        let p = parse_own_poll(Some(r#"{"options":["Ja",{"name":"Nee"},{"name":0},{},null],"multiple":1,"endTime":"2001-01-01T00:00:00Z"}"#.into())).unwrap();
        assert_eq!(p.options, ["Ja", "Nee", "[object Object]"]);
        assert!(p.multiple && p.closed);
        assert!(parse_own_poll(Some(r#"{"options":["alleen"]}"#.into())).is_none());
        assert!(!parse_own_poll(Some(r#"{"options":["a","b"],"endTime":"2999-01-01"}"#.into())).unwrap().closed);
    }

    #[test]
    fn de_tijd_van_een_antwoord_is_utc() {
        use rusqlite::types::Value as Sql;
        assert_eq!(to_iso(&Sql::Text("2026-03-01 10:00:00".into())), "2026-03-01T10:00:00.000Z");
        assert_eq!(to_iso(&Sql::Text("2026-03-01".into())), "2026-03-01T00:00:00.000Z");
        assert_eq!(to_iso(&Sql::Text("2026-03-01T10:00:00Z".into())), "2026-03-01T10:00:00.000Z");
    }
}
