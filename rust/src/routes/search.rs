//! Zoeken (routes/search.js): de pagina `/search?q=…` en het live vak onder
//! de zoekbalk (`/search/results`), allebei met dezelfde render
//! (partials/search-results).
//!
//! Doorzocht worden, op de hoofdsite: de posts (FTS5, op voorvoegsel), de
//! nummers (titel, artiest, album), de optredens als de agenda openbaar is,
//! en een handvol vaste pagina's op naam.
//!
//! NOG NIET: een geplakt adres (`https://…`) of een handle (`@naam@server`)
//! wordt in Node voor een beheerder opgehaald, als post of als profiel. Dat
//! is een verzoek naar een andere server en hoort bij stap 5. Tot dan vindt
//! Rust er niets, en zegt de pagina wat Node zegt als het ophalen mislukt.
//! Ook een adres van een post op deze site zelf (`localNoteObject`) valt
//! daaronder.

use std::sync::LazyLock;

use axum::http::{HeaderName, StatusCode};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::access::{Access, niet_direct_sql, openbaar_sql, post_access, sees_friends_only, viewer_for};
use crate::ap::is_truthy;
use crate::ap::text::js_re;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::render::{PageRequest, primary_site, render_page, row_object};
use crate::{i18n, js, settings};

/// De twee tekens waarmee `snippet()` de treffer markeert; pas na het
/// opschonen worden het `<mark>`-tags (shaer-y029).
const MARK_IN: char = '\u{2}';
const MARK_UIT: char = '\u{3}';

/// Hoeveel van elk soort resultaat.
struct Limits {
    posts: i64,
    tracks: i64,
    events: i64,
    pages: usize,
}

const LIMITS: Limits = Limits { posts: 50, tracks: 25, events: 25, pages: 8 };

/// De pagina's van dit bestand. De router hangt aan `/search`, dus Express
/// matcht `/search` en `/search/results`, zonder op hoofdletters te letten en
/// met of zonder slash erachter.
pub enum Route {
    Page,
    Results,
}

pub fn route(path: &str) -> Option<Route> {
    let bare = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path);
    if bare.eq_ignore_ascii_case("/search") {
        Some(Route::Page)
    } else if bare.eq_ignore_ascii_case("/search/results") {
        Some(Route::Results)
    } else {
        None
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(v) if is_truthy(v) => js::to_js_string(v),
        _ => String::new(),
    }
}

/// `buildFtsQuery(q)`: elk woord tussen aanhalingstekens met een `*`, zodat
/// er geen FTS-syntaxis in kan.
fn fts_query(q: &str) -> Option<String> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    let terms: Vec<String> = SPLIT.split(q).filter(|t| !t.is_empty()).map(|t| format!("\"{t}\"*")).collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// `likeArg(q)`.
fn like_arg(q: &str) -> String {
    let mut out = String::from("%");
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// `escHtml(s)`: alleen `&`, `<` en `>`.
fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `.replace(/(^|\s)>+(?=\s)/g, '$1')`: een markdown-citaat weg. De regex
/// crate kent geen vooruitblik, dus met de hand, met dezelfde volgorde van
/// treffers.
fn drop_quote_marks(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        // `^`: alleen aan het begin, en zonder iets te verbruiken.
        let start = if i == 0 && chars[0] == '>' {
            Some(0)
        } else if js::is_js_whitespace(chars[i]) && chars.get(i + 1) == Some(&'>') {
            Some(i + 1)
        } else {
            None
        };
        if let Some(run) = start {
            let mut end = run;
            while chars.get(end) == Some(&'>') {
                end += 1;
            }
            if chars.get(end).is_some_and(|c| js::is_js_whitespace(*c)) {
                if run > i {
                    out.push(chars[i]);
                }
                i = end;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// `cleanSnippet(raw, excerpt)`: het fragment rond de treffer zonder
/// markdown, als veilige HTML, met de treffer in `<mark>`. Is er niets van
/// over, dan het begin van de excerpt.
pub fn clean_snippet(raw: &str, excerpt: &str) -> String {
    static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
    static SHORTCODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[[^\]]*?\]\]").unwrap());
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[|\]\]").unwrap());
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[#*_`~]+").unwrap());
    static SPACES: LazyLock<Regex> = LazyLock::new(|| js_re(r"[JS_SPACE]+"));
    static ONLY_DOTS: LazyLock<Regex> = LazyLock::new(|| js_re(r"^[…JS_SPACE]*$"));
    let s = IMAGE.replace_all(raw, " ");
    let s = SHORTCODE.replace_all(&s, " ");
    let s = BRACKETS.replace_all(&s, " ");
    let s = drop_quote_marks(&s);
    let s = MARKUP.replace_all(&s, " ");
    let s = s.replace('<', "&lt;").replace('>', "&gt;");
    let s = SPACES.replace_all(&s, " ");
    let s = js::trim(&s);
    let kaal: String = s.chars().filter(|c| *c != MARK_IN && *c != MARK_UIT).collect();
    if kaal.is_empty() || ONLY_DOTS.is_match(&kaal) {
        return esc_html(&js::slice_utf16_lossy(excerpt, 160));
    }
    s.replace(MARK_IN, "<mark>").replace(MARK_UIT, "</mark>")
}

/// `lookupUri(q)`: is dit een adres en geen zoekterm? Alleen met http(s)://
/// ervoor, zonder spatie, met een punt in de hostnaam; zonder `#…`.
pub fn lookup_uri(q: &str) -> Option<String> {
    static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
    let s = js::trim(q);
    if !HTTP.is_match(s) || s.chars().any(js::is_js_whitespace) {
        return None;
    }
    let mut u = url::Url::parse(s).ok()?;
    if u.scheme() != "http" && u.scheme() != "https" {
        return None;
    }
    if !u.host_str().is_some_and(|h| h.contains('.')) {
        return None;
    }
    u.set_fragment(None);
    Some(u.to_string())
}

/// `normalizeAccountHandle(input)` uit ap-core.js: `@naam@server` met een
/// echte domeinnaam, de server in kleine letters.
pub fn lookup_handle(q: &str) -> Option<String> {
    static HANDLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i-u)^@?([a-z0-9_.-]+)@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,})$").unwrap());
    let c = HANDLE.captures(js::trim(q))?;
    Some(format!("@{}@{}", &c[1], c[2].to_ascii_lowercase()))
}

/// `mayLookUp(req, res)`: mag deze bezoeker een adres laten ophalen? Dezelfde
/// grens als /authorize_interaction.
fn may_look_up(conn: &Connection, req: &PageRequest, site: &Value) -> rusqlite::Result<bool> {
    let Some(u) = req.user.as_ref() else { return Ok(false) };
    if matches!(u.get("role").and_then(Value::as_str), Some("god" | "kijker")) {
        return Ok(true);
    }
    crate::render::can_admin_site(conn, Some(u), Some(site))
}

/// `searchSite(req, res, rawQ, lim)`: alles wat bij de zoekterm hoort, behalve
/// het adres.
fn search_site(conn: &Connection, state: &AppState, req: &PageRequest, site: &Value, raw_q: &str) -> rusqlite::Result<Map<String, Value>> {
    let lang = i18n::resolve_lang_with(req.session_lang.as_ref(), None, None, &state.cfg.default_lang, &req.headers);
    let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    let like = like_arg(raw_q);
    let mut query_error = false;

    // 1. Posts. Alleen wat deze bezoeker ook mag lezen (shaer-8zew): gevonden
    // worden zegt al dat het woord erin staat.
    let viewer = viewer_for(conn, req, Some(site), None)?;
    let zichtbaar = if sees_friends_only(&viewer) { niet_direct_sql("p.") } else { openbaar_sql("p.") };
    let mut results = Vec::new();
    if let Some(fts) = fts_query(raw_q) {
        let sql = format!(
            "SELECT p.slug, p.title, p.excerpt, p.published_at, u.username AS author_username,
                    p.id, p.site_id, p.author_id, p.status, p.paid, p.fan_only, p.ap_visibility, p.content,
                    snippet(posts_fts, 0, '{MARK_IN}', '{MARK_UIT}', '…', 18) AS snippet, bm25(posts_fts) AS score
             FROM posts_fts
             JOIN posts p ON p.id = posts_fts.post_id
             JOIN users u ON u.id = p.author_id
             WHERE posts_fts MATCH ? AND p.site_id = ? AND p.status = 'published' AND {zichtbaar}
             ORDER BY score ASC LIMIT ?"
        );
        let rows = (|| -> rusqlite::Result<Vec<Map<String, Value>>> {
            let mut stmt = conn.prepare(&sql)?;
            stmt.query_map(rusqlite::params![fts, site_id, LIMITS.posts], row_object)?.collect()
        })();
        match rows {
            Ok(rows) => {
                for r in rows {
                    let post = Value::Object(r);
                    // Een betaalde post toont zijn teaser, niet de woorden
                    // rond de treffer: die kwamen van achter de muur.
                    let snippet = if post_access(conn, &post, &viewer)? == Access::Paid {
                        esc_html(&crate::post_body::paid_teaser(&post, 280))
                    } else {
                        clean_snippet(&text(post.get("snippet")), &text(post.get("excerpt")))
                    };
                    let f = |k: &str| post.get(k).cloned().unwrap_or(Value::Null);
                    results.push(json!({
                        "slug": f("slug"), "title": f("title"), "excerpt": f("excerpt"), "published_at": f("published_at"),
                        "author_username": f("author_username"), "score": f("score"), "snippet": snippet,
                    }));
                }
            }
            Err(_) => query_error = true,
        }
    }

    // 2. Nummers, alleen die met een bestand, met de post waar ze in staan.
    let tracks = (|| -> rusqlite::Result<Vec<Value>> {
        let mut stmt = conn.prepare(
            "SELECT t.id, t.title, t.artist, t.album, t.cover_url, t.play_count, m.filename
             FROM audio_tracks t LEFT JOIN media m ON m.id = t.media_id
             WHERE t.site_id = :site
               AND ( t.title LIKE :like ESCAPE '\\' OR t.artist LIKE :like ESCAPE '\\' OR t.album LIKE :like ESCAPE '\\' )
             ORDER BY t.play_count DESC, t.title ASC LIMIT :lim",
        )?;
        let rows: Vec<Map<String, Value>> = stmt
            .query_map(rusqlite::named_params! { ":site": site_id, ":like": like, ":lim": LIMITS.tracks }, row_object)?
            .collect::<rusqlite::Result<_>>()?;
        let playable: Vec<&Map<String, Value>> = rows.iter().filter(|t| t.get("filename").is_some_and(is_truthy)).collect();
        let mut posts: Vec<(Value, String)> = Vec::new();
        if !playable.is_empty() {
            let mut stmt = conn.prepare(&format!(
                "SELECT slug, content FROM posts WHERE site_id = ? AND status = 'published' AND {} ORDER BY published_at DESC",
                niet_direct_sql("")
            ))?;
            posts = stmt
                .query_map([&site_id], row_object)?
                .map(|r| r.map(|p| (p.get("slug").cloned().unwrap_or(Value::Null), text(p.get("content")))))
                .collect::<rusqlite::Result<_>>()?;
        }
        let find = |needle: &str| posts.iter().find(|(_, c)| !c.is_empty() && c.contains(needle));
        let mut out = Vec::new();
        for tr in playable {
            let id = js::to_js_string(tr.get("id").unwrap_or(&Value::Null));
            let album = text(tr.get("album"));
            let mut hit = find(&format!("[[track:{id}]]"));
            if hit.is_none() && !album.is_empty() {
                hit = find(&format!("[[album:{album}]]"));
            }
            if hit.is_none() {
                let mut stmt = conn.prepare_cached("SELECT playlist_id FROM playlist_tracks WHERE track_id = ?")?;
                let track_id = crate::db::bind_js(tr.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
                let plids: Vec<String> = stmt
                    .query_map([track_id], row_object)?
                    .map(|r| r.map(|p| js::to_js_string(p.get("playlist_id").unwrap_or(&Value::Null))))
                    .collect::<rusqlite::Result<_>>()?;
                if !plids.is_empty() {
                    hit = posts.iter().find(|(_, c)| !c.is_empty() && plids.iter().any(|pl| c.contains(&format!("[[playlist:{pl}]]"))));
                }
            }
            let filename = text(tr.get("filename"));
            out.push(json!({
                "id": tr.get("id"),
                "title": tr.get("title").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("Untitled")),
                "artist": tr.get("artist").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")),
                "album": tr.get("album").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")),
                "cover": tr.get("cover_url").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")),
                "url": crate::post_body::audio_url(&filename),
                "postUrl": hit.map(|(slug, _)| format!("/{}", js::to_js_string(slug))),
            }));
        }
        Ok(out)
    })()
    .unwrap_or_else(|_| {
        query_error = true;
        Vec::new()
    });

    // 3. Optredens, alleen als de agenda openbaar is.
    let unlocked = crate::render::premium_unlocked(conn, &state.cfg)?;
    let agenda = unlocked && settings::get(conn, "agenda_enabled", "")? == "1";
    let mut events = Vec::new();
    if agenda {
        let found = (|| -> rusqlite::Result<Vec<Value>> {
            let mut stmt = conn.prepare(
                "SELECT date, time, city, venue, country FROM shows
                 WHERE site_id = :site
                   AND ( city LIKE :like ESCAPE '\\' OR venue LIKE :like ESCAPE '\\'
                      OR country LIKE :like ESCAPE '\\' OR notes LIKE :like ESCAPE '\\' OR date LIKE :like ESCAPE '\\' )
                 ORDER BY date ASC LIMIT :lim",
            )?;
            stmt.query_map(rusqlite::named_params! { ":site": site_id, ":like": like, ":lim": LIMITS.events }, row_object)?
                .map(|r| {
                    r.map(|e| {
                        let place: Vec<String> = ["venue", "city", "country"]
                            .iter()
                            .filter_map(|k| e.get(*k).filter(|v| is_truthy(v)).map(js::to_js_string))
                            .collect();
                        json!({
                            "date": e.get("date"),
                            "time": e.get("time").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")),
                            "where": place.join(", "),
                            "url": "/shows",
                        })
                    })
                })
                .collect()
        })();
        match found {
            Ok(e) => events = e,
            Err(_) => query_error = true,
        }
    }

    // 4. Pagina's: de vaste, alleen die er zijn, op hun (vertaalde) naam.
    let archive = site.get("show_archive_link").is_none_or(is_truthy);
    let candidates = [
        ("search.page_agenda", "/shows", agenda),
        ("search.page_downloads", "/downloads", unlocked),
        ("search.page_links", "/links", unlocked),
        ("search.page_perskit", "/pers", unlocked),
        ("search.page_archive", "/archive", archive),
    ];
    let ql = raw_q.to_lowercase();
    let pages: Vec<Value> = candidates
        .iter()
        .filter(|(_, _, on)| *on)
        .map(|(key, url, _)| (i18n::t(lang, key, &[]), *url))
        .filter(|(label, _)| label.to_lowercase().contains(&ql))
        .take(LIMITS.pages)
        .map(|(label, url)| json!({ "label": label, "url": url }))
        .collect();

    let mut out = Map::new();
    out.insert("results".into(), Value::Array(results));
    out.insert("tracks".into(), Value::Array(tracks));
    out.insert("events".into(), Value::Array(events));
    out.insert("pages".into(), Value::Array(pages));
    out.insert("queryError".into(), query_error.into());
    Ok(out)
}

/// `gather(req, res, rawQ)`: wat er bij een zoekopdracht hoort, voor de
/// pagina en het live vak.
fn gather(conn: &Connection, state: &AppState, req: &PageRequest, site: &Value, raw_q: &str) -> rusqlite::Result<Map<String, Value>> {
    let remote_uri = lookup_uri(raw_q).or_else(|| lookup_handle(raw_q));
    let may_lookup = remote_uri.is_some() && may_look_up(conn, req, site)?;
    let mut r = search_site(conn, state, req, site, raw_q)?;
    let len = |k: &str| r.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    let total = len("results") + len("tracks") + len("events") + len("pages");
    let mut data = Map::new();
    data.insert("query".into(), raw_q.into());
    for k in ["results", "tracks", "events", "pages"] {
        data.insert(k.into(), r.remove(k).unwrap_or(Value::Null));
    }
    data.insert("total".into(), total.into());
    data.insert("queryError".into(), r.remove("queryError").unwrap_or(Value::Null));
    data.insert("remoteUri".into(), remote_uri.into());
    // Stap 5: het ophalen zelf. Tot dan vindt Rust niets.
    data.insert("remote".into(), Value::Null);
    data.insert("remoteKind".into(), Value::Null);
    data.insert("mayLookup".into(), may_lookup.into());
    data.insert("remoteReacted".into(), json!({ "liked": false, "boosted": false }));
    data.insert("siteTitle".into(), text(site.get("title")).into());
    Ok(data)
}

/// De zoekterm uit de query: `String(q || '').trim().slice(0, 2048)`.
fn raw_query(req: &PageRequest) -> String {
    let q = text(req.query.get("q"));
    js::slice_utf16_lossy(js::trim(&q), 2048)
}

/// `GET /search`: het zoekvlak, open, met de resultaten erin.
pub fn page(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)?.map(Value::Object) else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("No site"));
    };
    let raw_q = raw_query(req);
    let mut data = if raw_q.is_empty() {
        let mut m = Map::new();
        m.insert("query".into(), "".into());
        m
    } else {
        gather(conn, state, req, &site, &raw_q)?
    };
    let title = if raw_q.is_empty() { "Zoeken".to_owned() } else { format!("Zoeken: {raw_q}") };
    data.insert("pageTitle".into(), title.into());
    data.insert("bodyClass".into(), "on-special".into());
    render_page(conn, state, req, StatusCode::OK, "pages/search", data)
}

/// `GET /search/results`: het live vak, dezelfde render als de pagina, als
/// los fragment. Niet bewaren: het hangt van rechten en reacties af.
pub fn results(conn: &Connection, state: &AppState, req: &PageRequest) -> rusqlite::Result<Reply> {
    let site = primary_site(conn)?.map(Value::Object);
    let raw_q = raw_query(req);
    let Some(site) = site.filter(|_| js::utf16_len(&raw_q) >= 2) else {
        return Ok(Reply::new().status(StatusCode::NO_CONTENT).end());
    };
    let mut data = gather(conn, state, req, &site, &raw_q)?;
    let default_lang = settings::get(conn, "default_lang", "")?;
    let user_lang = req.user.as_ref().and_then(|u| u.get("lang")).filter(|v| is_truthy(v)).map(js::to_js_string);
    let lang = i18n::resolve_lang_with(req.session_lang.as_ref(), user_lang.as_deref(), Some(&default_lang), &state.cfg.default_lang, &req.headers);
    data.insert("siteUrlBase".into(), "".into());
    let html = match crate::render::render_partial(conn, state, "partials/search-results", lang, data) {
        Ok(html) => html,
        Err(err) => {
            tracing::error!("[search] Error rendering partials/search-results: {err:#}");
            return Ok(Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("Internal Server Error"));
        }
    };
    Ok(Reply::new()
        .set(HeaderName::from_static("cache-control"), "private, no-store")
        .content_type("text/html; charset=utf-8")
        .send(html))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_zoekterm_voor_fts() {
        assert_eq!(fts_query("hallo, wereld!").as_deref(), Some("\"hallo\"* \"wereld\"*"));
        assert_eq!(fts_query("\"OR\" NEAR(").as_deref(), Some("\"OR\"* \"NEAR\"*"));
        assert_eq!(fts_query("!!"), None);
        assert_eq!(like_arg("50%_a\\"), "%50\\%\\_a\\\\%");
    }

    /// De verwachtingen komen uit Node (cleanSnippet, lookupUri en
    /// normalizeAccountHandle).
    #[test]
    fn het_fragment() {
        let c = |a: &str, b: &str| clean_snippet(a, b);
        assert_eq!(c("a > citaat \u{2}woord\u{3} <b> ![x](y) [[track:1]] **vet**", ""), "a citaat <mark>woord</mark> &lt;b&gt; vet");
        assert_eq!(c("> begin", ""), "begin");
        assert_eq!(c(" >> x >y", ""), "x &gt;y");
        assert_eq!(c("…  ", "Een <excerpt> & meer"), "Een &lt;excerpt&gt; &amp; meer");
        assert_eq!(c("", ""), "");
        assert_eq!(c("x\n> > y", ""), "x y");
        assert_eq!(c(">\u{a0}z", ""), "z");
        assert_eq!(c(">>", ""), "&gt;&gt;");
    }

    #[test]
    fn adres_of_handle() {
        let u = |s: &str| lookup_uri(s);
        assert_eq!(u(" https://m.example/@a/1#reply ").as_deref(), Some("https://m.example/@a/1"));
        assert_eq!(u("https://localhost/x"), None);
        assert_eq!(u("m.example/x"), None);
        assert_eq!(u("https://a.example/ b"), None);
        assert_eq!(u("HTTPS://M.Example/Pad?x=1#y").as_deref(), Some("https://m.example/Pad?x=1"));
        assert_eq!(u("https://ünï.example/x").as_deref(), Some("https://xn--n-nga1b.example/x"));
        assert_eq!(u("https://a.example:443/x").as_deref(), Some("https://a.example/x"));
        assert_eq!(u("http://a.example").as_deref(), Some("http://a.example/"));
        assert_eq!(u("https://user:pw@a.example/x").as_deref(), Some("https://user:pw@a.example/x"));
        assert_eq!(lookup_handle("Robin@Voorbeeld.Example").as_deref(), Some("@Robin@voorbeeld.example"));
        assert_eq!(lookup_handle("@robin"), None);
        assert_eq!(lookup_handle(" @a@b.nl ").as_deref(), Some("@a@b.nl"));
        assert_eq!(lookup_handle("a@b.c"), None);
    }
}
