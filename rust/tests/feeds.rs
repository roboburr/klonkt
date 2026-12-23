//! De feeds en de vaste bestanden van stap 4, ronde 4: `/feed.xml`,
//! `/tracks.xml`, `/atom.xml`, `/sitemap.xml` (routes/feed.js) en het
//! manifest, de favicon en de service worker uit server.js. De vergelijking
//! byte voor byte met Node doet tools/parity.mjs (in UTC); hier staat wat elke
//! route in elk geval moet doen, en waar Rust bewust anders leest.

mod common;

use common::{HASH, TestApp};
use rusqlite::params;

const HOST: (&str, &str) = ("host", "klonkt.test");

/// Een site `band` met een gewone post, een voor fans, een voor alleen de
/// mensen erin en een concept, en een open en een gesloten nummer.
fn klonkt() -> TestApp {
    let t = TestApp::new(&[]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@t', ?, 'god')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.exec("UPDATE sites SET title = 'De <Band>', description = 'Rock & zo', accent = '#123abc', robots_index = 1 WHERE id = 's1'", []);
    let post = |id: &str, status: &str, published: &str, fan: i64, vis: Option<&str>| {
        t.exec(
            "INSERT INTO posts (id, site_id, author_id, slug, title, excerpt, status, published_at, fan_only, ap_visibility)
             VALUES (?, 's1', 'u1', ?, ?, 'Kort', ?, ?, ?, ?)",
            params![id, id, format!("Titel {id}"), status, published, fan, vis],
        );
    };
    // Zonder zone, zoals SQLite hem schrijft.
    post("gewoon", "published", "2026-04-01 09:30:00", 0, None);
    post("fans", "published", "2026-03-01T00:00:00Z", 1, None);
    post("direct", "published", "2026-05-01T00:00:00Z", 0, Some("direct"));
    post("concept", "draft", "2026-05-02T00:00:00Z", 0, None);
    t.exec("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('m1', 's1', 'a b.mp3', 'audio/a.mp3', 'audio/mpeg', 1234)", []);
    t.exec(
        "INSERT INTO audio_tracks (id, site_id, title, artist, duration, media_id, created_at, fedi_open)
         VALUES ('t1', 's1', 'Open', 'De Band', 200.4, 'm1', '2026-04-02T00:00:00Z', 1)",
        [],
    );
    t.exec("INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open) VALUES ('t2', 's1', 'Dicht', 'm1', 0)", []);
    t
}

#[tokio::test]
async fn de_rss_feed() {
    let t = klonkt();
    let r = t.get_with("/feed.xml", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/rss+xml; charset=utf-8"));
    assert!(r.body.contains("<title>De &lt;Band&gt;</title>"));
    assert!(r.body.contains("<link>http://klonkt.test/gewoon</link>"));
    // Een post voor fans staat erin (zoals in Node); direct en concept niet.
    assert!(r.body.contains("http://klonkt.test/fans"));
    assert!(!r.body.contains("/direct<") && !r.body.contains("/concept<"));
    // BEWUST ANDERS DAN NODE: een tijd zonder zone is UTC, niet de lokale tijd
    // van de server.
    assert!(r.body.contains("<pubDate>Wed, 01 Apr 2026 09:30:00 GMT</pubDate>"), "{}", r.body);
    // Het open nummer met zijn enclosure; het gesloten niet.
    assert!(r.body.contains("<enclosure url=\"http://klonkt.test/audio/stream/a%20b.mp3\" length=\"1234\" type=\"audio/mpeg\" />"));
    assert!(r.body.contains("<itunes:duration>200</itunes:duration>"));
    assert!(r.body.contains("<itunes:category text=\"Music\" />"));
    assert!(!r.body.contains("Dicht"));
    // Nieuwste eerst: het nummer van 2 april boven de post van 1 april.
    assert!(r.body.find("<title>Open</title>").unwrap() < r.body.find("Titel gewoon").unwrap());

    // Achter een proxy: het protocol en de host uit de headers.
    let r = t.get_with("/tracks.xml", &[HOST, ("x-forwarded-proto", "https"), ("x-forwarded-host", "band.example")]).await;
    assert!(r.body.contains("<title>De &lt;Band&gt; \u{2014} muziek</title>"));
    assert!(r.body.contains("https://band.example/tracks.xml"));
    assert!(!r.body.contains("Titel gewoon"), "alleen de nummers");
}

#[tokio::test]
async fn atom_en_de_sitemap() {
    let t = klonkt();
    let r = t.get_with("/atom.xml", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/atom+xml; charset=utf-8"));
    assert!(r.body.contains("<published>2026-04-01T09:30:00.000Z</published>"), "{}", r.body);

    // `updated_at` krijgt bij het invoegen de tijd van nu; zonder telt de publicatie.
    t.exec("UPDATE posts SET updated_at = NULL WHERE id = 'gewoon'", []);
    let r = t.get_with("/sitemap.xml", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("<loc>http://klonkt.test/gewoon</loc>\n    <lastmod>2026-04-01</lastmod>"), "{}", r.body);
    assert!(r.body.contains("<loc>http://klonkt.test/archive</loc>\n    <priority>0.7</priority>"));

    // Een site die niet geïndexeerd wil worden, heeft geen sitemap.
    t.exec("UPDATE sites SET robots_index = 0", []);
    let r = t.get_with("/sitemap.xml", &[HOST]).await;
    assert_eq!(r.status, 404);
    assert_eq!(r.header("x-robots-tag"), Some("noindex"));

    // Een datum die niet te lezen is: de RangeError van Node, de 500.
    t.exec("UPDATE posts SET published_at = 'geen datum' WHERE id = 'gewoon'", []);
    assert_eq!(t.get_with("/atom.xml", &[HOST]).await.status, 500);
    let r = t.get_with("/feed.xml", &[HOST]).await;
    assert!(r.body.contains("<pubDate>Invalid Date</pubDate>"));

    // Geen publicatietijd: dbDate(null) is een ongeldige datum, niet 1970.
    t.exec("UPDATE posts SET published_at = NULL WHERE id = 'gewoon'", []);
    let r = t.get_with("/feed.xml", &[HOST]).await;
    assert!(r.body.contains("<pubDate>Invalid Date</pubDate>"));
    assert!(!r.body.contains("1970"));
    assert_eq!(t.get_with("/atom.xml", &[HOST]).await.status, 500);
}

#[tokio::test]
async fn manifest_favicon_en_service_worker() {
    let t = klonkt();
    let r = t.get_with("/manifest.webmanifest", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("no-cache"));
    let m = r.json();
    assert_eq!(m["id"], "klonkt-band");
    assert_eq!(m["short_name"], "De <Band>");
    assert_eq!(m["theme_color"], "#123abc");
    assert_eq!(m["description"], "Rock & zo");

    let r = t.get_with("/favicon.ico", &[HOST]).await;
    assert_eq!(r.header("content-type"), Some("image/svg+xml; charset=utf-8"));
    assert!(r.body.contains("fill=\"#123abc\""));

    let r = t.get_with("/sw.js", &[HOST]).await;
    assert_eq!(r.header("content-type"), Some("application/javascript; charset=utf-8"));
    assert!(r.body.contains("self.addEventListener('push'"));

    // Zonder site blijven ze er, met de standaardwaarden.
    let leeg = TestApp::new(&[]);
    let m = leeg.get_with("/manifest.webmanifest", &[HOST]).await;
    assert_eq!(m.json()["name"], "Klonkt");
    assert_eq!(leeg.get_with("/feed.xml", &[HOST]).await.body, "No site");
}

#[tokio::test]
async fn in_pap_niet() {
    let t = TestApp::new(&[("KLONKT_MODE", "pap")]);
    for p in ["/feed.xml", "/sitemap.xml", "/manifest.webmanifest", "/sw.js"] {
        assert_eq!(t.get_with(p, &[HOST]).await.status, 404, "{p}");
    }
}
