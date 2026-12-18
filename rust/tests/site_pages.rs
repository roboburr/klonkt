//! De pagina's van een site (routes/posts.js): de voorpagina, het archief en
//! de pagina van één bericht, met hun poorten; de wardmodus
//! (middleware/ward-profile.js); en de bel van de beheerder. De vergelijking
//! byte voor byte met Node doet tools/parity.mjs; hier staat wat een pagina
//! in elk geval moet doen.

mod common;

use common::{FORM, HASH, TestApp, cookie};
use rusqlite::params;

const HOST: (&str, &str) = ("host", "klonkt.test");

/// Een site `band` met een paar berichten: gewoon, vastgepind, alleen voor
/// vrienden, betaald, een concept en een voor alleen de mensen erin.
fn klonkt() -> TestApp {
    let t = TestApp::new(&[]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@t', ?, 'god')", params![HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'lid', 'lid@t', ?, 'member')", params![HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u3', 'kijk', 'kijk@t', ?, 'kijker')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    let post = |id: &str, title: &str, status: &str, extra: &str, published: &str| {
        t.exec(
            &format!(
                "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, published_at, pinned, fan_only, paid, ap_visibility) \
                 VALUES (?, 's1', 'u1', ?, ?, ?, ?, ?, {extra})"
            ),
            params![id, id, title, format!("<p>Tekst van {title}</p>"), status, published],
        );
    };
    post("gewoon", "Gewoon", "published", "0, 0, 0, NULL", "2026-03-01 10:00:00");
    post("bovenaan", "Bovenaan", "published", "1, 0, 0, NULL", "2025-12-31 10:00:00");
    post("vrienden", "Vrienden", "published", "0, 1, 0, NULL", "2026-02-01 10:00:00");
    post("betaald", "Betaald", "published", "0, 0, 1, NULL", "2026-02-02 10:00:00");
    post("concept", "Concept", "draft", "0, 0, 0, NULL", "2026-02-03 10:00:00");
    post("direct", "Direct", "published", "0, 0, 0, 'direct'", "2026-02-04 10:00:00");
    t
}

async fn login(t: &TestApp, who: &str) -> String {
    cookie(&t.send("POST", "/auth/login", &[HOST, FORM], &format!("username={who}&password=geheim")).await)
}

#[tokio::test]
async fn de_voorpagina() {
    let t = klonkt();
    let r = t.get_with("/", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("<body") && r.body.contains("on-home"), "de voorpagina in de shell");
    // Vastgepind eerst, dan de rest; een concept en een directe post niet.
    let (boven, gewoon) = (r.body.find("/bovenaan").unwrap(), r.body.find("/gewoon").unwrap());
    assert!(boven < gewoon, "vastgepind staat bovenaan");
    assert!(!r.body.contains("/concept") && !r.body.contains("/direct\""), "geen concept, geen directe post");
    // De vriendenpost staat erin, zonder zijn tekst; de betaalde met zijn poort.
    assert!(r.body.contains("/vrienden"));
    assert!(!r.body.contains("Tekst van Vrienden"), "de tekst van een vriendenpost lekt niet");
    assert!(r.body.contains("pb-fan") && r.body.contains("pb-paid"));
    assert!(r.body.contains("Tekst van Gewoon"), "een gewone post staat er helemaal in de leesstroom");

    // Ingelogd is een vriend.
    let c = login(&t, "lid").await;
    let r = t.get_with("/", &[HOST, ("cookie", &c)]).await;
    assert!(r.body.contains("Tekst van Vrienden"));

    // "Meer laden": alleen het blok, zonder shell.
    let r = t.get_with("/?append=1&offset=1", &[HOST, ("hx-request", "true")]).await;
    assert_eq!(r.status, 200);
    assert!(!r.body.contains("<!DOCTYPE html>"));
    assert!(r.body.contains("hx-swap-oob=\"beforeend:#grid-tiles\""));
}

#[tokio::test]
async fn zonder_site_de_welkomstpagina() {
    let t = TestApp::new(&[]);
    let r = t.get_with("/", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("welcome-page") && r.body.contains("/auth/register"), "{}", r.body);
}

#[tokio::test]
async fn het_archief() {
    let t = klonkt();
    let r = t.get_with("/archive", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("archive-page"));
    // Jaren aflopend, en per jaar de maanden zoals ze erbij kwamen.
    let (j26, j25) = (r.body.find("<h2>2026</h2>").unwrap(), r.body.find("<h2>2025</h2>").unwrap());
    assert!(j26 < j25);
    assert!(r.body.contains("<h3>maart</h3>") && r.body.contains("<h3>december</h3>"));
    assert!(!r.body.contains(">\n                  Concept\n"), "geen concept");
    assert!(!r.body.contains("Direct"), "geen directe post");
    // Express laat hoofdletters en een slash erachter toe.
    assert_eq!(t.get_with("/ARCHIVE/", &[HOST]).await.status, 200);
}

#[tokio::test]
async fn de_pagina_van_een_bericht() {
    let t = klonkt();
    let r = t.get_with("/gewoon", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("on-post") && r.body.contains("Tekst van Gewoon"));
    // De buren: in de volgorde van de voorpagina.
    assert!(r.body.contains("class=\"post-nav-prev\" href=\"/bovenaan\""));

    // Een concept: 403 voor een vreemde, de pagina voor de beheerder.
    let r = t.get_with("/concept", &[HOST]).await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (403, "Not published"));
    let c = login(&t, "god").await;
    assert_eq!(t.get_with("/concept", &[HOST, ("cookie", &c)]).await.status, 200);

    // Alleen voor de mensen erin: de 404 van een onbekende slug.
    assert_eq!(t.get_with("/direct", &[HOST]).await.status, 404);
    assert_eq!(t.get_with("/direct", &[HOST, ("cookie", &c)]).await.status, 200);

    // De vriendenpoort en de betaalde poort, zonder de tekst.
    let r = t.get_with("/vrienden", &[HOST]).await;
    assert!(r.body.contains("fg-h1") && !r.body.contains("Tekst van Vrienden"));
    // Een betaalde post toont zijn excerpt als teaser (zonder excerpt het begin
    // van de tekst, zoals Node), en niet het lijf.
    t.exec("UPDATE posts SET excerpt = 'Een voorproefje' WHERE id = 'betaald'", []);
    let r = t.get_with("/betaald", &[HOST]).await;
    assert!(r.body.contains("pg-h2") && r.body.contains("Een voorproefje") && !r.body.contains("Tekst van Betaald"));

    // Een gereserveerd woord, en een slug die niet te decoderen is.
    assert_eq!(t.get_with("/comments", &[HOST]).await.status, 404);
    assert_eq!(t.get_with("/%E0", &[HOST]).await.status, 400);

    // De teller: een bezoeker telt, de beheerder niet.
    t.get_with("/gewoon", &[HOST, ("user-agent", "Mozilla/5.0")]).await;
    t.get_with("/gewoon", &[HOST, ("user-agent", "Mozilla/5.0"), ("cookie", &c)]).await;
    t.get_with("/gewoon", &[HOST, ("user-agent", "curl/8")]).await;
    let views: i64 = t.db.conn().unwrap().query_row("SELECT view_count FROM posts WHERE id = 'gewoon'", [], |r| r.get(0)).unwrap();
    assert_eq!(views, 1);
}

#[tokio::test]
async fn de_wardmodus() {
    let t = klonkt();
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES ('band', 'ward', 'https://v.example/users/a', 'accepted', '2026-01-01 00:00:00')",
        [],
    );
    let r = t.get_with("/", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("on-ward-profile"), "het profiel in plaats van de voorpagina");
    assert!(!r.body.contains("Tekst van Gewoon"));

    let r = t.get_with("/gewoon", &[HOST, ("accept", "text/html")]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/")));
    let r = t.get_with("/gewoon", &[HOST, ("hx-request", "true")]).await;
    assert_eq!((r.status.as_u16(), r.header("hx-redirect")), (204, Some("/")));
    let r = t.get_with("/gewoon", &[HOST, ("accept", "application/json")]).await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (404, ""));
    assert_eq!(t.get_with("/auth/login", &[HOST]).await.status, 200, "inloggen blijft open");

    // De beheerder en een kijker zien alles; een lid niet.
    for who in ["god", "kijk"] {
        let c = login(&t, who).await;
        let r = t.get_with("/", &[HOST, ("cookie", &c)]).await;
        assert!(r.body.contains("on-home"), "{who} ziet de voorpagina");
    }
    let c = login(&t, "lid").await;
    assert!(t.get_with("/", &[HOST, ("cookie", &c)]).await.body.contains("on-ward-profile"));
}

#[tokio::test]
async fn de_bel_van_de_beheerder() {
    let t = klonkt();
    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, name, handle, created_at) VALUES ('band', 'https://m.example/users/anna', 'Anna Volger', '@anna@m.example', datetime('now'))",
        [],
    );
    let r = t.get_with("/", &[HOST]).await;
    assert!(!r.body.contains("@anna@m.example"), "een gast heeft geen bel");
    let c = login(&t, "god").await;
    let r = t.get_with("/", &[HOST, ("cookie", &c)]).await;
    // Een volger staat er met zijn handle, zoals in Node.
    assert!(r.body.contains("nav-bell-item") && r.body.contains("@anna@m.example"), "de nieuwe volger staat in de bel");
}

#[tokio::test]
async fn verwante_berichten_combineren_eigen_en_cirkel_op_tags_en_tijd() {
    let t = klonkt();
    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, status, auto_boost) VALUES ('band', 'https://elders.example/u/kim', 'accepted', 1)",
        [],
    );
    t.exec(
        "INSERT INTO ap_timeline (slug, id, author_uri, author_name, author_handle, content, url, published, visibility) VALUES
         ('band', 'https://elders.example/n/1', 'https://elders.example/u/kim', 'Kim', '@kim@elders.example', '<p>Cirkelkaart over #muziek</p>', 'https://elders.example/@kim/1', '2026-02-28T12:00:00Z', 'public')",
        [],
    );
    t.exec("UPDATE posts SET tags = '[\"muziek\"]' WHERE id = 'gewoon'", []);
    let r = t.get_with("/gewoon", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("https://elders.example/@kim/1"), "cirkelpost staat onder gerelateerd: {}", r.body);
    assert!(r.body.contains("Kim"), "maker van de cirkelpost staat op de kaart");
}
