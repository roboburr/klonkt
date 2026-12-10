//! De kleine openbare pagina's van stap 4, ronde 3: zoeken (routes/search.js),
//! tag, soort en auteur (tags.js, types.js, users.js), de changelog, de
//! taalkeuze (lang.js) en de Cirkel (circle.js). De vergelijking byte voor
//! byte met Node doet tools/parity.mjs; hier staat wat elke pagina in elk
//! geval moet doen.

mod common;

use common::{FORM, HASH, TestApp, cookie};
use rusqlite::params;

const HOST: (&str, &str) = ("host", "klonkt.test");

/// Een site `band` met posts in de zoekindex: gewoon, alleen voor vrienden,
/// betaald, voor alleen de mensen erin en een concept. Plus een nummer.
fn klonkt() -> TestApp {
    let t = TestApp::new(&[]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@t', ?, 'god')", params![HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'lid', 'lid@t', ?, 'member')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    let post = |id: &str, status: &str, extra: &str, tags: &str, kind: &str| {
        t.exec(
            &format!(
                "INSERT INTO posts (id, site_id, author_id, slug, title, content, excerpt, status, published_at, fan_only, paid, ap_visibility, tags, type) \
                 VALUES (?, 's1', 'u1', ?, ?, ?, NULL, ?, '2026-03-01 10:00:00', {extra}, ?, ?)"
            ),
            params![id, id, format!("Titel {id}"), format!("<p>Geheime woorden van {id}</p>"), status, tags, kind],
        );
        t.exec(
            "INSERT INTO posts_fts (content, title, author, post_id) VALUES (?, ?, 'god', ?)",
            params![format!("Kokosnoot en geheime woorden van {id}"), format!("Titel {id}"), id],
        );
    };
    post("gewoon", "published", "0, 0, NULL", "[\"Live Music\"]", "post");
    post("vrienden", "published", "1, 0, NULL", "livemusic", "foto");
    post("betaald", "published", "0, 1, NULL", "", "foto");
    post("direct", "published", "0, 0, 'direct'", "#LiveMusic", "foto");
    post("concept", "draft", "0, 0, NULL", "livemusic", "post");
    t.exec("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('m1', 's1', 'a b.mp3', 'audio/a.mp3', 'audio/mpeg', 1)", []);
    t.exec("INSERT INTO audio_tracks (id, site_id, title, artist, media_id) VALUES ('t1', 's1', 'Kokosnoot', 'De Band', 'm1')", []);
    t.exec("INSERT INTO audio_tracks (id, site_id, title, artist) VALUES ('t2', 's1', 'Kokosnoot zonder bestand', 'De Band')", []);
    t
}

async fn login(t: &TestApp, who: &str) -> String {
    cookie(&t.send("POST", "/auth/login", &[HOST, FORM], &format!("username={who}&password=geheim")).await)
}

#[tokio::test]
async fn zoeken() {
    let t = klonkt();
    let r = t.get_with("/search?q=kokos", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("<title>Zoeken: kokos"), "de zoekterm in de titel");
    // De treffer gemarkeerd, alleen wat iedereen mag lezen.
    assert!(r.body.contains("<mark>Kokosnoot</mark>"), "{}", r.body);
    assert!(r.body.contains("href=\"/gewoon\""));
    assert!(!r.body.contains("href=\"/vrienden\""), "een vriendenpost niet voor een bezoeker");
    assert!(!r.body.contains("href=\"/direct\"") && !r.body.contains("href=\"/concept\""));
    // Een betaalde post met zijn teaser, niet met de woorden achter de muur.
    assert!(r.body.contains("href=\"/betaald\""));
    let betaald = &r.body[r.body.find("href=\"/betaald\"").unwrap()..];
    let snippet = &betaald[..betaald.find("</a>").unwrap()];
    assert!(!snippet.contains("<mark>"), "geen fragment van achter de muur: {snippet}");
    // Het nummer met bestand, met zijn stream; zonder bestand niet.
    assert!(r.body.contains("/audio/stream/a%20b.mp3"));
    // (De shell zet alle nummers van de site in PCMS_SITE_TRACKS; het gaat
    // hier om de lijst met resultaten.)
    assert!(r.body.contains("data-pcms-track-id=\"t1\""));
    assert!(!r.body.contains("data-pcms-track-id=\"t2\""));

    // Ingelogd is een vriend.
    let c = login(&t, "lid").await;
    let r = t.get_with("/search?q=kokos", &[HOST, ("cookie", &c)]).await;
    assert!(r.body.contains("href=\"/vrienden\""));
    assert!(!r.body.contains("href=\"/direct\""), "een directe post nooit");

    // Geen woorden om te zoeken: geen fout, geen treffers.
    let r = t.get_with("/search?q=%22%20*", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(!r.body.contains("<span class=\"sr-item-snippet\">"));
}

#[tokio::test]
async fn het_live_vak() {
    let t = klonkt();
    // Te kort: niets, en geen pagina.
    for q in ["", "a", "%20a%20"] {
        let r = t.get_with(&format!("/search/results?q={q}"), &[HOST]).await;
        assert_eq!(r.status, 204, "{q}");
        assert!(r.body.is_empty());
    }
    let r = t.get_with("/search/results?q=kokos", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("private, no-store"));
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert!(!r.body.contains("<body"), "een fragment, geen pagina");
    assert!(r.body.contains("<mark>Kokosnoot</mark>"));

    // Een adres: voor een bezoeker de zin waarom er niets is, en geen verzoek.
    let r = t.get_with("/search/results?q=https://ergens.example/n/1", &[HOST]).await;
    assert!(r.body.contains("sr-fediverse") && r.body.contains("sr-note"));
}

#[tokio::test]
async fn tag_soort_en_auteur() {
    let t = klonkt();
    let r = t.get_with("/tag/live-music", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("<h1>#live-music</h1>"));
    assert!(r.body.contains("href=\"/gewoon\""));
    // De tagpagina put uit de inhoud: alleen wat iedereen mag lezen.
    for slug in ["vrienden", "direct", "concept"] {
        assert!(!r.body.contains(&format!("href=\"/{slug}\"")), "{slug}");
    }
    // Leeg na het hekje: terug naar de voorpagina.
    let r = t.get_with("/tag/%23", &[HOST]).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/"));
    // Een kapotte parameter is een 400.
    assert_eq!(t.get_with("/tag/%E0", &[HOST]).await.status, 400);

    let r = t.get_with("/TYPE/Foto/", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("<h1>Foto</h1>"));
    assert!(r.body.contains("href=\"/vrienden\"") && r.body.contains("href=\"/betaald\""));
    assert!(!r.body.contains("href=\"/direct\""));
    let r = t.get_with("/type/onzin", &[HOST]).await;
    assert_eq!(r.status, 404);
    assert_eq!(r.body, "Unknown type");

    let r = t.get_with("/users/god", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("<h1>god</h1>") && r.body.contains("user-role-god"));
    let r = t.get_with("/users/niemand", &[HOST]).await;
    assert_eq!(r.status, 404);
    assert_eq!(r.body, "User not found");
}

#[tokio::test]
async fn de_changelog() {
    let t = klonkt();
    let r = t.get_with("/changelog", &[HOST, ("accept-language", "en")]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("on-changelog"));
    assert!(r.body.contains("<h2>") || r.body.contains("<h1>"), "de markdown als HTML");
    assert!(!r.body.contains("## "), "geen ruwe markdown-koppen");
}

#[tokio::test]
async fn de_taalkeuze() {
    let t = klonkt();
    let r = t.get_with("/lang/de?r=/archive", &[HOST]).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/archive"));
    let c = cookie(&r);
    assert_eq!(t.session(&c).unwrap()["lang"], "de");
    // Alleen terug naar een pad op deze site.
    for (r_, referer, to) in [
        ("//kwaad.example/x", "", "/"),
        ("https://kwaad.example/", "", "/"),
        ("", "https://kwaad.example/pad?q=1#x", "/pad?q=1"),
    ] {
        let mut h = vec![HOST];
        if !referer.is_empty() {
            h.push(("referer", referer));
        }
        let r = t.get_with(&format!("/lang/en?r={r_}"), &h).await;
        assert_eq!(r.header("location"), Some(to), "{r_} {referer}");
    }
    // Een onbekende taal wordt Nederlands; ingelogd ook op het account.
    let c = login(&t, "lid").await;
    let r = t.get_with("/lang/xx", &[HOST, ("cookie", &c)]).await;
    assert_eq!(r.status, 302);
    assert_eq!(t.one::<String>("SELECT lang FROM users WHERE id = 'u2'", []), "nl");
}

#[tokio::test]
async fn de_cirkel() {
    let t = klonkt();
    // Zonder uitgelicht account of boost: geen Cirkel.
    assert_eq!(t.get_with("/cirkel", &[HOST]).await.status, 404);

    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, name, url, icon, status, auto_boost) VALUES ('band', 'https://m.example/users/a', 'Anna', 'https://m.example/@a', NULL, 'accepted', 1)",
        [],
    );
    let rij = |id: &str, content: &str, visibility: Option<&str>, media: &str| {
        t.exec(
            "INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, url, published, media_json, visibility) \
             VALUES (?, 'band', 'https://m.example/users/a', 'Anna', ?, 'https://m.example/@a/1', '2026-03-01T00:00:00Z', ?, ?)",
            params![id, content, media, visibility],
        );
    };
    rij("https://m.example/n/1", "<p><strong>Een titel</strong></p><p>tekst</p>", Some("public"), "[{\"url\":\"https://m.example/i.png\",\"type\":\"Image\"}]");
    rij("https://m.example/n/2", "<p>Vrienden</p>", Some("friends"), "[]");
    rij("https://m.example/n/3", "<p>Nog niet nagekeken</p>", None, "[]");
    // Een null in de media liet Node omvallen; hier telt hij niet mee.
    rij("https://m.example/n/4", "<p>Kapotte media</p>", Some("public"), "[null, 5]");

    let r = t.get_with("/cirkel", &[HOST]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("on-cirkel"));
    // De omslag van buiten gaat via de beeldproxy; de kaart linkt naar de bron.
    assert!(r.body.contains("Een titel") && r.body.contains("u=https%3A%2F%2Fm.example%2Fi.png"));
    assert!(r.body.contains("href=\"https://m.example/@a/1\"") && r.body.contains("via Anna"));
    assert!(r.body.contains("Kapotte media"));
    assert!(!r.body.contains("Vrienden") && !r.body.contains("Nog niet nagekeken"), "alleen wat openbaar is");
    assert!(r.body.contains("cirkel-member-name\">Anna"), "het lid, als er vijf of minder zijn");

    // "Meer laden": alleen het blok.
    let r = t.get_with("/cirkel?append=1", &[HOST, ("hx-request", "true")]).await;
    assert_eq!(r.status, 200);
    assert!(!r.body.contains("<!DOCTYPE html>") && r.body.contains("hx-swap-oob=\"beforeend:#grid-tiles\""));

    // Zonder federatie geen Cirkel.
    t.exec("INSERT INTO app_settings (key, value) VALUES ('ap_enabled', '0')", []);
    assert_eq!(t.get_with("/cirkel", &[HOST]).await.status, 404);
}

#[tokio::test]
async fn in_pap_alleen_de_taal() {
    let t = TestApp::new(&[("KLONKT_MODE", "pap"), ("PUBLIC_BASE_URL", "https://pap.example")]);
    let host = ("host", "pap.example");
    let r = t.get_with("/lang/en?r=/admin", &[host]).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/admin"));
    for p in ["/search?q=x", "/tag/x", "/type/post", "/users/u1", "/changelog", "/cirkel"] {
        assert_ne!(t.get_with(p, &[host]).await.status, 200, "{p}");
    }
}
