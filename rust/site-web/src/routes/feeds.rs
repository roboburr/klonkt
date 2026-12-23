//! De feeds van een site (`routes/feed.js`): `/feed.xml` en `/tracks.xml`
//! (RSS 2.0 met de iTunes-velden van een podcastkanaal), `/atom.xml` en
//! `/sitemap.xml`.
//!
//! Een tijd uit de database zonder zone lezen deze routes als UTC, zoals de
//! rest van de Rust-kant (`js::db_date_parse`); Node las hem als lokale tijd.
//! Een datum die niet te lezen is, gooit hier dezelfde RangeError als in Node
//! waar `toISOString` hem tegenkwam (Atom, sitemap): de 500.

use axum::http::{HeaderMap, StatusCode};
use jiff::Timestamp;
use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::access::niet_direct_sql;
use crate::ap::is_truthy;
use crate::ap::music::{site_open_tracks, sql_json};
use crate::config::Config;
use crate::http::reply::Reply;
use crate::js;
use crate::render::{primary_site, row_object};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Feed,
    Tracks,
    Atom,
    Sitemap,
}

/// Welke feed bij het pad hoort. Express matcht zonder op hoofdletters te
/// letten, met of zonder slash aan het eind.
pub fn route(path: &str) -> Option<Route> {
    let p = path.strip_suffix('/').filter(|p| !p.is_empty()).unwrap_or(path).to_ascii_lowercase();
    match p.as_str() {
        "/feed.xml" => Some(Route::Feed),
        "/tracks.xml" => Some(Route::Tracks),
        "/atom.xml" => Some(Route::Atom),
        "/sitemap.xml" => Some(Route::Sitemap),
        _ => None,
    }
}

/// De feed bij `route`, of de 404 zonder site.
pub fn reply(conn: &Connection, cfg: &Config, headers: &HeaderMap, route: Route) -> rusqlite::Result<Reply> {
    let Some(site) = primary_site(conn)? else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("No site"));
    };
    // `res.locals.siteUrlBase` is in Rust altijd leeg: één site, op de wortel.
    let base = site_origin(cfg, headers);
    match route {
        Route::Feed => rss(conn, &site, &base, false),
        Route::Tracks => rss(conn, &site, &base, true),
        Route::Atom => atom(conn, &site, &base),
        Route::Sitemap => sitemap(conn, &site, &base),
    }
}

/// `escapeXml(s)`: `null` en `undefined` zijn leeg, de rest gaat door `String`.
fn esc(v: &Value) -> String {
    if v.is_null() {
        return String::new();
    }
    esc_str(&js::to_js_string(v))
}

fn esc_str(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Een header zoals Node hem gaf: herhaald is hij met `, ` aaneengeregen.
fn joined(headers: &HeaderMap, name: &str) -> String {
    headers.get_all(name).iter().map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()).collect::<Vec<_>>().join(", ")
}

/// `siteOrigin(req)`: de headers van de proxy zoals ze binnenkomen, anders
/// `req.protocol` en de Host.
fn site_origin(cfg: &Config, headers: &HeaderMap) -> String {
    let proto = Some(joined(headers, "x-forwarded-proto"))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| crate::http::request::protocol(cfg, headers).to_owned());
    let host = Some(joined(headers, "x-forwarded-host"))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| crate::http::request::host_header(headers).to_owned());
    format!("{proto}://{host}")
}

/// `new Date(v)` voor een databasewaarde. `None` is een ongeldige datum.
fn new_date(v: &Value) -> Option<Timestamp> {
    match v {
        Value::String(s) => js::db_date_parse(s),
        Value::Number(n) => js::epoch_ms(n.as_f64()?),
        Value::Null => js::epoch_ms(0.0),
        Value::Bool(b) => js::epoch_ms(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// `dbDate(v)` (services/DbTime.js): een getal is een tijdstip, al het andere
/// wordt tekst. Anders dan `new Date(null)` is niets dus een ongeldige datum.
fn db_date(v: &Value) -> Option<Timestamp> {
    match v {
        Value::Number(n) => js::epoch_ms(n.as_f64()?),
        Value::String(s) => js::db_date_parse(s.trim()),
        _ => None,
    }
}

/// `Date.parse(d)`, en 0 voor wat niet te lezen is (`wanneer`).
fn when(v: &Value) -> f64 {
    match v {
        Value::String(s) => js::db_date_parse(s).map_or(0.0, |t| t.as_millisecond() as f64),
        _ => 0.0,
    }
}

/// `Date.prototype.toUTCString()`: `Tue, 02 Jan 2026 10:00:00 GMT`.
fn utc_string(ts: Option<Timestamp>) -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(ts) = ts else { return "Invalid Date".into() };
    let d = ts.to_zoned(jiff::tz::TimeZone::UTC).datetime();
    let year = if d.year() < 0 { format!("-{:06}", -i32::from(d.year())) } else { format!("{:04}", d.year()) };
    format!(
        "{}, {:02} {} {year} {:02}:{:02}:{:02} GMT",
        DAYS[d.weekday().to_monday_zero_offset() as usize],
        d.day(),
        MONTHS[(d.month() - 1) as usize],
        d.hour(),
        d.minute(),
        d.second()
    )
}

/// `new Date(v).toISOString()`, of de RangeError die Node gooide.
fn iso_or_throw(v: &Value) -> rusqlite::Result<String> {
    new_date(v)
        .and_then(js::iso)
        .ok_or_else(|| rusqlite::Error::UserFunctionError("RangeError: Invalid time value".into()))
}

/// `postsForFeed(siteId)`: de laatste dertig gepubliceerde posts, behalve
/// wat alleen voor de mensen erin is.
fn posts_for_feed(conn: &Connection, site_id: &Value) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let sql = format!(
        "SELECT p.id, p.slug, p.title, p.excerpt, p.content, p.published_at, p.updated_at,
           u.username AS author_username, u.email AS author_email
    FROM posts p JOIN users u ON u.id = p.author_id
    WHERE p.site_id = ? AND p.status = 'published' AND {}
    ORDER BY p.published_at DESC
    LIMIT ?",
        niet_direct_sql("p.")
    );
    let mut stmt = conn.prepare(&sql)?;
    let id = crate::db::bind_js(site_id).unwrap_or(rusqlite::types::Value::Null);
    let rows = stmt.query_map(rusqlite::params![id, 30], row_object)?.collect();
    rows
}

fn get<'a>(m: &'a Map<String, Value>, k: &str) -> &'a Value {
    m.get(k).unwrap_or(&Value::Null)
}

/// `a || b`: de eerste waarde die waar is, anders de laatste.
fn or<'a>(vals: &[&'a Value]) -> &'a Value {
    vals.iter().find(|v| is_truthy(v)).copied().unwrap_or_else(|| vals.last().copied().unwrap_or(&Value::Null))
}

/// Een sjabloon-invulling `${v}`: `String(v)`, ook voor `null`.
fn tpl(v: &Value) -> String {
    js::to_js_string(v)
}

/// `/feed.xml` en `/tracks.xml` (`stuurFeed`).
fn rss(conn: &Connection, site: &Map<String, Value>, base: &str, only_tracks: bool) -> rusqlite::Result<Reply> {
    let site_id = get(site, "id");
    let posts = if only_tracks { Vec::new() } else { posts_for_feed(conn, site_id)? };
    let sid = crate::db::bind_js(site_id).unwrap_or(rusqlite::types::Value::Null);
    // De kolommen als waarden zoals JavaScript ze zag.
    let cols = ["id", "title", "artist", "duration", "cover_url", "created_at", "filename", "storage_path", "mime_type", "size"];
    let tracks: Vec<Map<String, Value>> = site_open_tracks(conn, &sid, false)?
        .iter()
        .map(|t| cols.iter().map(|c| ((*c).to_owned(), sql_json(t.value(c)))).collect())
        .collect();

    let last_build = match posts.first().map(|p| get(p, "published_at")).filter(|v| is_truthy(v)) {
        Some(v) => new_date(v),
        None => match tracks.first().map(|t| get(t, "created_at")).filter(|v| is_truthy(v)) {
            Some(v) => new_date(v),
            None => Some(Timestamp::now()),
        },
    };

    // `abs(u)`: een pad onder de basis, een volledige URL zoals hij is.
    let abs = |u: &Value| -> Option<String> {
        if !is_truthy(u) {
            return None;
        }
        let u = js::to_js_string(u);
        let lower = u.to_ascii_lowercase();
        if lower.starts_with("http:") || lower.starts_with("https:") {
            Some(u)
        } else {
            Some(format!("{base}{}{u}", if u.starts_with('/') { "" } else { "/" }))
        }
    };
    let art = abs(or(&[get(site, "profile_photo"), get(site, "og_image_default"), &Value::Null]));
    let summary = or(&[get(site, "description"), get(site, "tagline")]);
    let channel_tags = [
        Some(format!("    <itunes:author>{}</itunes:author>", esc(or(&[get(site, "author"), get(site, "title"), &Value::from("")])))),
        is_truthy(summary).then(|| format!("    <itunes:summary>{}</itunes:summary>", esc(summary))),
        art.map(|a| format!("    <itunes:image href=\"{}\" />", esc_str(&a))),
        (!tracks.is_empty()).then(|| "    <itunes:category text=\"Music\" />".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");

    let mut items: Vec<(f64, String)> = Vec::new();
    for p in &posts {
        let link = format!("{base}/{}", tpl(get(p, "slug")));
        let author = format!(
            "{} ({})",
            tpl(or(&[get(p, "author_email"), &Value::from("noreply@localhost")])),
            tpl(get(p, "author_username"))
        );
        items.push((
            when(get(p, "published_at")),
            format!(
                "    <item>
      <title>{}</title>
      <link>{}</link>
      <guid isPermaLink=\"true\">{}</guid>
      <pubDate>{}</pubDate>
      <author>{}</author>
      <description>{}</description>
    </item>",
                esc(or(&[get(p, "title"), &Value::from("(untitled)")])),
                esc_str(&link),
                esc_str(&link),
                utc_string(db_date(get(p, "published_at"))),
                esc_str(&author),
                esc(or(&[get(p, "excerpt"), &Value::from("")])),
            ),
        ));
    }
    let slug = js::encode_uri_component(&tpl(get(site, "slug")));
    for t in &tracks {
        let file = if is_truthy(get(t, "filename")) {
            tpl(get(t, "filename"))
        } else {
            let empty = Value::from("");
            tpl(or(&[get(t, "storage_path"), &empty])).rsplit('/').next().unwrap_or("").to_owned()
        };
        let guid = format!("{base}/ap/users/{slug}/tracks/{}", js::encode_uri_component(&tpl(get(t, "id"))));
        let created = get(t, "created_at");
        let pub_date = if is_truthy(created) { new_date(created) } else { Some(Timestamp::now()) };
        let size = js::json_to_number(get(t, "size"));
        let size = if size.is_nan() || size == 0.0 { "0".to_owned() } else { js::number_to_string(size) };
        let enclosure = format!("{base}/audio/stream/{}", js::encode_uri_component(&file));
        let mut xml = format!(
            "    <item>
      <title>{}</title>
      <guid isPermaLink=\"false\">{}</guid>
      <pubDate>{}</pubDate>
      <description>{}</description>
      <enclosure url=\"{}\" length=\"{size}\" type=\"{}\" />",
            esc(or(&[get(t, "title"), &Value::from("Audio")])),
            esc_str(&guid),
            utc_string(pub_date),
            esc(or(&[get(t, "artist"), &Value::from("")])),
            esc_str(&enclosure),
            esc(or(&[get(t, "mime_type"), &Value::from("audio/mpeg")])),
        );
        if is_truthy(get(t, "duration")) {
            let d = js::math_round(js::json_to_number(get(t, "duration")));
            xml.push_str(&format!("\n      <itunes:duration>{}</itunes:duration>", js::number_to_string(d)));
        }
        if is_truthy(get(t, "artist")) {
            xml.push_str(&format!("\n      <itunes:author>{}</itunes:author>", esc(get(t, "artist"))));
        }
        if let Some(cover) = abs(get(t, "cover_url")) {
            xml.push_str(&format!("\n      <itunes:image href=\"{}\" />", esc_str(&cover)));
        }
        xml.push_str("\n    </item>");
        items.push((when(created), xml));
    }
    js::v8_sort(&mut items, |a, b| b.0 - a.0);
    let items = items.into_iter().map(|(_, xml)| xml).collect::<Vec<_>>().join("\n");

    let title = if only_tracks { esc_str(&format!("{} \u{2014} muziek", tpl(get(site, "title")))) } else { esc(get(site, "title")) };
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" xmlns:content=\"http://purl.org/rss/1.0/modules/content/\" xmlns:itunes=\"http://www.itunes.com/dtds/podcast-1.0.dtd\">
  <channel>
    <title>{title}</title>
    <link>{}</link>
    <description>{}</description>
    <language>{}</language>
    <lastBuildDate>{}</lastBuildDate>
    <atom:link href=\"{}\" rel=\"self\" type=\"application/rss+xml\" />
{channel_tags}
{items}
  </channel>
</rss>",
        esc_str(&format!("{base}/")),
        esc(or(&[get(site, "description"), get(site, "tagline"), &Value::from("")])),
        esc(or(&[get(site, "language"), &Value::from("nl")])),
        utc_string(last_build),
        esc_str(&format!("{base}{}", if only_tracks { "/tracks.xml" } else { "/feed.xml" })),
    );
    Ok(Reply::new().content_type("application/rss+xml; charset=utf-8").send(body))
}

/// `/atom.xml`.
fn atom(conn: &Connection, site: &Map<String, Value>, base: &str) -> rusqlite::Result<Reply> {
    let posts = posts_for_feed(conn, get(site, "id"))?;
    let updated = match posts.first() {
        Some(p) if is_truthy(get(p, "updated_at")) => iso_or_throw(get(p, "updated_at"))?,
        Some(p) if is_truthy(get(p, "published_at")) => iso_or_throw(get(p, "published_at"))?,
        _ => js::now_iso(),
    };
    let mut entries = Vec::new();
    for p in &posts {
        let link = esc_str(&format!("{base}/{}", tpl(get(p, "slug"))));
        entries.push(format!(
            "  <entry>
    <title>{}</title>
    <link href=\"{link}\" />
    <id>{link}</id>
    <updated>{}</updated>
    <published>{}</published>
    <author><name>{}</name></author>
    <summary>{}</summary>
  </entry>",
            esc(or(&[get(p, "title"), &Value::from("(untitled)")])),
            iso_or_throw(or(&[get(p, "updated_at"), get(p, "published_at")]))?,
            db_date(get(p, "published_at"))
                .and_then(js::iso)
                .ok_or_else(|| rusqlite::Error::UserFunctionError("RangeError: Invalid time value".into()))?,
            esc(get(p, "author_username")),
            esc(or(&[get(p, "excerpt"), &Value::from("")])),
        ));
    }
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<feed xmlns=\"http://www.w3.org/2005/Atom\">
  <title>{}</title>
  <link href=\"{}\" />
  <link href=\"{}\" rel=\"self\" />
  <id>{}</id>
  <updated>{updated}</updated>
  <subtitle>{}</subtitle>
{}
</feed>",
        esc(get(site, "title")),
        esc_str(&format!("{base}/")),
        esc_str(&format!("{base}/atom.xml")),
        esc_str(&format!("{base}/")),
        esc(or(&[get(site, "description"), get(site, "tagline"), &Value::from("")])),
        entries.join("\n"),
    );
    Ok(Reply::new().content_type("application/atom+xml; charset=utf-8").send(body))
}

/// `/sitemap.xml`, of de 404 als de site niet geïndexeerd wil worden.
fn sitemap(conn: &Connection, site: &Map<String, Value>, base: &str) -> rusqlite::Result<Reply> {
    // `site.robots_index === 0`.
    if get(site, "robots_index").as_f64() == Some(0.0) {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).set(axum::http::HeaderName::from_static("x-robots-tag"), "noindex").send("No sitemap"));
    }
    let sql = format!(
        "SELECT slug, COALESCE(updated_at, published_at) AS lastmod
    FROM posts
    WHERE site_id = ? AND status = 'published' AND {}
    ORDER BY lastmod DESC
    LIMIT 1000",
        niet_direct_sql("")
    );
    let mut stmt = conn.prepare(&sql)?;
    let id = crate::db::bind_js(get(site, "id")).unwrap_or(rusqlite::types::Value::Null);
    let posts: Vec<Map<String, Value>> = stmt.query_map([id], row_object)?.collect::<rusqlite::Result<_>>()?;

    let mut urls: Vec<(String, Value, &str)> = vec![
        (format!("{base}/"), posts.first().map_or(Value::Null, |p| get(p, "lastmod").clone()), "1.0"),
        (format!("{base}/archive"), Value::Null, "0.7"),
    ];
    for p in &posts {
        urls.push((format!("{base}/{}", tpl(get(p, "slug"))), get(p, "lastmod").clone(), "0.8"));
    }
    let mut out = Vec::new();
    for (loc, lastmod, priority) in &urls {
        let lastmod = if is_truthy(lastmod) {
            let iso = iso_or_throw(lastmod)?;
            format!("\n    <lastmod>{}</lastmod>", &iso[..10])
        } else {
            String::new()
        };
        out.push(format!("  <url>\n    <loc>{}</loc>{lastmod}\n    <priority>{priority}</priority>\n  </url>", esc_str(loc)));
    }
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">
{}
</urlset>",
        out.join("\n")
    );
    Ok(Reply::new().content_type("application/xml; charset=utf-8").send(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welke_feed() {
        assert_eq!(route("/feed.xml"), Some(Route::Feed));
        assert_eq!(route("/FEED.XML/"), Some(Route::Feed));
        assert_eq!(route("/tracks.xml"), Some(Route::Tracks));
        assert_eq!(route("/atom.xml"), Some(Route::Atom));
        assert_eq!(route("/sitemap.xml"), Some(Route::Sitemap));
        assert_eq!(route("/feed.xml//"), None);
        assert_eq!(route("/feedxxml"), None);
    }

    #[test]
    fn de_datum_zoals_to_utc_string() {
        let ts = js::db_date_parse("2026-01-02T10:00:00.000Z");
        assert_eq!(utc_string(ts), "Fri, 02 Jan 2026 10:00:00 GMT");
        assert_eq!(utc_string(None), "Invalid Date");
        assert_eq!(utc_string(new_date(&Value::Null)), "Thu, 01 Jan 1970 00:00:00 GMT");
    }

    #[test]
    fn xml_ontsnappen() {
        assert_eq!(esc(&Value::from("a&b<c>\"d'")), "a&amp;b&lt;c&gt;&quot;d&apos;");
        assert_eq!(esc(&Value::Null), "");
        assert_eq!(esc(&Value::from(5)), "5");
    }
}
