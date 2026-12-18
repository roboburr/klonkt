//! De muziekcollecties (`/tracks`, `/tracks/:id`, `/library`, `/playlists`,
//! `/playlists/:id`, `/posts/:id/tracks`) en de content negotiation op de
//! menselijke URL's. Met de gevallen uit test/ap-tracks.test.js,
//! test/ap-library.test.js, test/ap-playlist.test.js,
//! test/ap-playlist-discovery.test.js en test/music-uitgave.test.js.

mod common;

use base64::Engine;
use common::TestApp;
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";
const AP: (&str, &str) = ("accept", "application/activity+json");
const OWNER: &str = "eigen-app-van-de-band-0001";
const ME: &str = "https://test.example/ap/users/band";

fn klonkt() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", BASE)]);
    t.user("u1", "god");
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.site("s2", "oma", false, "2026-02-01T00:00:00Z");
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(OWNER.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug) VALUES (?,?,?,?)",
        params![hash, "shaer", "u1", "band"],
    );
    t
}

/// Een track met een eigen bestand, open of dicht.
fn track(t: &TestApp, site: &str, id: &str, title: &str, position: i64, open: bool) {
    t.exec(
        "INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES (?,?,?,?,?,?)",
        params![format!("m-{id}"), site, format!("{id}.mp3"), format!("/x/{id}.mp3"), "audio/mpeg", 1000],
    );
    t.exec(
        "INSERT INTO audio_tracks (id, site_id, media_id, title, duration, fedi_open, position, created_at) VALUES (?,?,?,?,?,?,?,?)",
        params![id, site, format!("m-{id}"), title, 100, open as i64, position, "2026-01-02 00:00:00"],
    );
}

fn playlist(t: &TestApp, site: &str, id: &str, kind: &str, created: &str, tracks: &[&str]) {
    t.exec(
        "INSERT INTO playlists (id, site_id, title, artist, year, kind, created_at) VALUES (?,?,?,?,?,?,?)",
        params![id, site, format!("Lijst {id}"), "De Band", 2026, kind, created],
    );
    for (i, tid) in tracks.iter().enumerate() {
        t.exec("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?,?,?)", params![id, tid, i as i64 + 1]);
    }
}

fn post(t: &TestApp, id: &str, title: &str, content: &str, extra: &[(&str, &str)]) {
    let cols: String = extra.iter().map(|(k, _)| format!(", {k}")).collect();
    let vals: String = extra.iter().map(|(_, v)| format!(", {v}")).collect();
    t.exec(
        &format!("INSERT INTO posts (id, site_id, author_id, slug, title, status, content, published_at{cols}) VALUES (?,?,?,?,?,?,?,?{vals})"),
        params![id, "s1", "u1", id, title, "published", content, "2026-03-01T00:00:00Z"],
    );
}

async fn get(t: &TestApp, path: &str, extra: &[(&str, &str)]) -> (u16, Value, common::TestResponse) {
    let mut headers = vec![AP];
    headers.extend_from_slice(extra);
    let r = t.get_with(path, &headers).await;
    let status = r.status.as_u16();
    let body = if status == 200 { r.json() } else { Value::Null };
    (status, body, r)
}

fn names(items: &Value) -> Vec<&str> {
    items.as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn de_collectie_draagt_elke_open_track_ook_zonder_playlist() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-b", "Twee", 2, true);
    track(&t, "s1", "t-dicht", "Dicht", 3, false);
    track(&t, "s2", "t-oma", "Van oma", 1, true);
    let (status, c, _) = get(&t, "/ap/users/band/tracks", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(c["type"], "OrderedCollection");
    assert_eq!(c["id"], format!("{ME}/tracks"));
    assert_eq!(c["attributedTo"], ME);
    assert_eq!(names(&c["orderedItems"]), ["Een", "Twee"], "dicht is dicht, en oma's track hoort bij oma");
    assert_eq!(c["totalItems"], 2);

    let (_, c, _) = get(&t, "/ap/users/band/tracks", &[("authorization", &format!("Bearer {OWNER}"))]).await;
    assert_eq!(names(&c["orderedItems"]), ["Een", "Twee", "Dicht"], "de eigen app ziet de hele kast");

    let (_, page, _) = get(&t, "/ap/users/band/tracks?page=1", &[]).await;
    assert_eq!(page["type"], "OrderedCollectionPage");
    assert_eq!(page["partOf"], format!("{ME}/tracks"));
    assert_eq!(page["attributedTo"], ME);

    let (status, _, _) = get(&t, "/ap/users/nobody/tracks", &[]).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn een_track_los_met_eigen_context_en_een_gesloten_is_afwezig() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-dicht", "Dicht", 2, false);
    post(&t, "p-los", "Los", "[[track:t-a]]", &[]);
    let (status, a, r) = get(&t, "/ap/users/band/tracks/t-a", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(r.header("content-type"), Some("application/activity+json; charset=utf-8"));
    let keys: Vec<&String> = a.as_object().unwrap().keys().collect();
    assert_eq!(keys[..3], ["@context", "id", "type"], "@context voorop, zoals een los document hoort");
    assert_eq!(a["id"], format!("{ME}/tracks/t-a"));
    assert_eq!(a["library"], format!("{ME}/library"));
    assert_eq!(a["context"], format!("{BASE}/ap/notes/p-los"), "de post die hem uitbrengt");
    assert_eq!(a["url"][0], json!({ "type": "Link", "href": format!("{BASE}/p-los"), "mediaType": "text/html" }));
    assert_eq!(a["url"][1]["href"], format!("{BASE}/audio/stream/t-a.mp3"));

    for path in ["/ap/users/band/tracks/t-dicht", "/ap/users/band/tracks/bestaat-niet", "/ap/users/oma/tracks/t-a"] {
        let (status, _, r) = get(&t, path, &[]).await;
        assert_eq!(status, 404, "{path}");
        assert_eq!(r.body, "", "een kale 404, niet leeg maar afwezig");
    }
    // De eigenaar ziet een gesloten track ook los niet: alleen de collecties
    // kennen `magAlles`.
    let (status, _, _) = get(&t, "/ap/users/band/tracks/t-dicht", &[("authorization", &format!("Bearer {OWNER}"))]).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn de_bibliotheek_heeft_de_vorm_van_funkwhale() {
    let t = klonkt();
    t.exec("UPDATE sites SET title = 'De Band', description = ? WHERE slug = 'band'", params!["x".repeat(600)]);
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-dicht", "Dicht", 2, false);
    let (status, lib, _) = get(&t, "/ap/users/band/library", &[("authorization", &format!("Bearer {OWNER}"))]).await;
    assert_eq!(status, 200);
    let keys: Vec<&String> = lib.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["@context", "id", "type", "name", "attributedTo", "audience", "followers", "summary", "totalItems", "first", "last", "items"]
    );
    assert_eq!(lib["type"], "Library");
    assert_eq!(lib["name"], "De Band");
    assert_eq!(lib["audience"], "https://www.w3.org/ns/activitystreams#Public");
    assert_eq!(lib["followers"], format!("{ME}/library/followers"));
    assert_eq!(lib["summary"].as_str().unwrap().len(), 500);
    assert_eq!(names(&lib["items"]), ["Een"], "ook voor de eigenaar: een bibliotheek is openbaar");

    let (_, page, _) = get(&t, "/ap/users/band/library?page=1", &[]).await;
    assert_eq!(page["type"], "CollectionPage", "een pagina belooft geen nieuwe Library");
    assert_eq!(page["first"], format!("{ME}/library?page=1"));
    assert_eq!(names(&page["items"]), ["Een"]);

    let (_, f, _) = get(&t, "/ap/users/band/library/followers", &[]).await;
    assert_eq!(f["id"], format!("{ME}/library/followers"));
    assert_eq!(f["totalItems"], 0);
}

#[tokio::test]
async fn de_playlistlijst_is_kaal_en_verrijkt_op_verzoek() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-dicht", "Dicht", 2, false);
    playlist(&t, "s1", "pl-b", "album", "2026-01-20 00:00:00", &["t-a", "t-dicht"]);
    playlist(&t, "s1", "pl-a", "playlist", "2026-01-10 00:00:00", &[]);
    playlist(&t, "s2", "pl-oma", "album", "2026-01-01 00:00:00", &[]);
    let (_, bare, r) = get(&t, "/ap/users/band/playlists", &[]).await;
    assert_eq!(bare["orderedItems"], json!([format!("{ME}/playlists/pl-a"), format!("{ME}/playlists/pl-b")]));
    assert_eq!(r.header("vary"), Some("Prefer, Authorization"));
    assert_eq!(r.header("preference-applied"), None);

    let (_, rich, r) = get(&t, "/ap/users/band/playlists", &[("prefer", "return=representation")]).await;
    assert_eq!(r.header("preference-applied"), Some("return=representation"));
    let stub = &rich["orderedItems"][1];
    assert_eq!(stub["id"], format!("{ME}/playlists/pl-b"));
    assert_eq!(stub["totalItems"], 1, "de stub telt alleen het open deel");
    assert!(stub.get("orderedItems").is_none() && stub.get("@context").is_none(), "een stub, geen collectie");
    assert_eq!(stub["summary"], "De Band · 2026");

    let (status, empty, _) = get(&t, "/ap/users/oma/playlists", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(empty["orderedItems"], json!([format!("{BASE}/ap/users/oma/playlists/pl-oma")]));
}

#[tokio::test]
async fn een_playlist_in_eigen_volgorde_met_alleen_open_nummers() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-b", "Twee", 2, true);
    track(&t, "s1", "t-dicht", "Dicht", 3, false);
    playlist(&t, "s1", "pl", "mixtape", "2026-01-10 00:00:00", &["t-b", "t-dicht", "t-a"]);
    let (status, c, _) = get(&t, "/ap/users/band/playlists/pl", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(c["id"], format!("{ME}/playlists/pl"));
    assert_eq!(c["name"], "Lijst pl");
    assert_eq!(names(&c["orderedItems"]), ["Twee", "Een"]);
    assert_eq!(c["duration"], "PT200S", "een bandje telt zijn open nummers op");
    assert!(c.get("released").is_none(), "een bandje is geen uitgave");

    let (_, c, _) = get(&t, "/ap/users/band/playlists/pl?page=2", &[("authorization", &format!("Bearer {OWNER}"))]).await;
    assert_eq!(c["type"], "OrderedCollection", "een playlist is altijd de wortel");
    assert_eq!(names(&c["orderedItems"]), ["Twee", "Dicht", "Een"], "de eigenaar krijgt de hele plaat");

    for path in ["/ap/users/oma/playlists/pl", "/ap/users/band/playlists/nergens", "/ap/users/nobody/playlists/pl"] {
        let (status, _, _) = get(&t, path, &[]).await;
        assert_eq!(status, 404, "{path}");
    }
}

#[tokio::test]
async fn een_album_leent_van_de_post_die_hem_uitbrengt() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    playlist(&t, "s1", "pl-plaat", "album", "2026-01-10 00:00:00", &["t-a"]);
    post(
        &t,
        "p-plaat",
        "De Plaat",
        "<p>Opgenomen in de schuur. #lofi</p>[[playlist:pl-plaat]]",
        &[("cover_image_url", "'/media/hoes.jpg'"), ("tags", "'zolder, lofi'")],
    );
    let (_, c, _) = get(&t, "/ap/users/band/playlists/pl-plaat", &[]).await;
    assert_eq!(c["name"], "De Plaat");
    assert_eq!(c["alsoKnownAs"], "Lijst pl-plaat", "de eigen naam blijft terug te vinden");
    assert_eq!(c["content"], "Opgenomen in de schuur.", "zonder shortcode en zonder losse hashtag");
    assert_eq!(c["image"]["url"], format!("{BASE}/media/hoes.jpg"));
    assert_eq!(c["icon"], c["image"], "geen eigen hoes: die van de post");
    assert_eq!(c["tag"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), ["#lofi", "#zolder"]);
    assert_eq!(c["url"], format!("{BASE}/p-plaat"));
    assert_eq!(c["context"], format!("{BASE}/ap/notes/p-plaat"));
    assert_eq!(c["published"], "2026-03-01T00:00:00.000Z", "de datum van de uitgavepost");
    assert_eq!(c["released"], "2026-03-01");
    assert_eq!(c["orderedItems"][0]["album"], format!("{ME}/playlists/pl-plaat"));
}

#[tokio::test]
async fn losse_tracks_van_een_post_zijn_een_uitgave() {
    let t = klonkt();
    track(&t, "s1", "t-een", "Een", 1, true);
    track(&t, "s1", "t-twee", "Twee", 2, true);
    track(&t, "s1", "t-drie", "Drie", 3, true);
    track(&t, "s1", "t-dicht", "Dicht", 4, false);
    post(
        &t,
        "p-los",
        "Drie nieuwe nummers",
        "<p>Zie #DoenweNiet en issue #12</p>[[track:t-drie]][[track:t-een]][[track:t-dicht]][[track:t-twee]]",
        &[("tags", "'[\"Doen we Niet\",\"lofi\"]'")],
    );
    post(&t, "p-dicht", "Dicht", "[[track:t-dicht]]", &[]);
    post(&t, "p-tekst", "Tekst", "<p>Alleen tekst</p>", &[]);
    let (status, c, _) = get(&t, "/ap/users/band/posts/p-los/tracks", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(c["id"], format!("{ME}/posts/p-los/tracks"));
    assert_eq!(names(&c["orderedItems"]), ["Drie", "Een", "Twee"], "de volgorde van de post");
    assert_eq!(c["name"], "Drie nieuwe nummers");
    assert!(c.get("alsoKnownAs").is_none(), "een collectie van losse tracks had geen eigen naam");
    assert_eq!(c["content"], "Zie en issue", "uit de omschrijving gaat elke #, ook een nummer");
    let tags: Vec<&str> = c["tag"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(tags, ["#DoenweNiet", "#lofi"], "zoals geschreven, en een nummer is geen tag");
    assert_eq!(c["orderedItems"][0]["context"], format!("{BASE}/ap/notes/p-los"));

    for path in ["/ap/users/band/posts/p-dicht/tracks", "/ap/users/band/posts/p-tekst/tracks", "/ap/users/oma/posts/p-los/tracks"] {
        let (status, _, _) = get(&t, path, &[]).await;
        assert_eq!(status, 404, "{path}");
    }
}

#[tokio::test]
async fn een_server_op_een_mensen_url_gaat_naar_de_ap_vorm() {
    let t = klonkt();
    post(&t, "p1", "Hallo", "x", &[]);
    post(&t, "p-fans", "Fans", "x", &[("fan_only", "1")]);
    t.exec("UPDATE posts SET slug = 'hallo-wereld' WHERE id = 'p1'", []);
    t.exec("UPDATE posts SET slug = 'alleen-fans' WHERE id = 'p-fans'", []);
    let to = |r: &common::TestResponse| r.header("location").map(str::to_owned);

    let r = t.get_with("/", &[AP]).await;
    assert_eq!(r.status, 302);
    assert_eq!(to(&r).as_deref(), Some("/ap/users/band"));
    for path in ["/hallo-wereld", "/hallo-wereld/", "//hallo-wereld?x=1"] {
        let r = t.get_with(path, &[AP]).await;
        assert_eq!((r.status.as_u16(), to(&r).as_deref()), (302, Some("/ap/notes/p1")), "{path}");
    }
    let ld = ("accept", r#"application/ld+json; profile="https://www.w3.org/ns/activitystreams""#);
    assert_eq!(t.get_with("/hallo-wereld", &[ld]).await.status, 302);

    // Wat niet naar een Note gaat, krijgt de pagina: de vriendenpoort, de post,
    // of de 404.
    for (path, headers, status) in [
        ("/alleen-fans", vec![AP], 200),
        ("/hallo-wereld", vec![("accept", "text/html")], 200),
        ("/hallo-wereld", vec![], 200),
        ("/onbekend", vec![AP], 404),
        ("/a/b", vec![AP], 404),
    ] {
        let r = t.get_with(path, &headers).await;
        assert_eq!(r.status, status, "{path} {headers:?}");
    }
    assert!(t.get_with("/alleen-fans", &[AP]).await.body.contains("fg-h1"), "de vriendenpoort");
    // PAP kent geen site per instance: `/` stuurt naar het inloggen.
    let pap = t.restart(&[("PUBLIC_BASE_URL", BASE), ("KLONKT_MODE", "pap")]);
    let r = pap.get_with("/", &[AP]).await;
    assert_eq!((r.status.as_u16(), to(&r).as_deref()), (302, Some("/auth/login")));
}

/// Bewust anders dan Node: een openbare collectie leent alleen wat de post
/// zelf openbaar laat zien. Node nam ook een fans-only of direct bericht als
/// uitgave, en leende van een betaalde post het hele lijf.
#[tokio::test]
async fn een_uitgave_leent_alleen_wat_de_post_openbaar_laat_zien() {
    let t = klonkt();
    track(&t, "s1", "t-a", "Een", 1, true);
    track(&t, "s1", "t-fans", "Voor fans", 2, true);
    playlist(&t, "s1", "pl-plaat", "album", "2026-01-10 00:00:00", &["t-a"]);
    playlist(&t, "s1", "pl-geheim", "album", "2026-01-11 00:00:00", &[]);
    playlist(&t, "s1", "pl-betaald", "album", "2026-01-12 00:00:00", &[]);
    post(&t, "p-open", "Openbaar", "<p>Voor iedereen.</p>[[playlist:pl-plaat]]", &[("published_at", "'2026-02-01T00:00:00Z'")]);
    // Nieuwer dan de openbare, dus in Node de uitgave.
    post(&t, "p-fans", "Fans", "<p>Geheim voor fans.</p>[[playlist:pl-plaat]]", &[("fan_only", "1")]);
    post(&t, "p-direct", "Direct", "<p>Geheim direct.</p>[[playlist:pl-geheim]]", &[("ap_visibility", "'direct'")]);
    post(&t, "p-vrienden", "Vrienden", "<p>Geheim.</p>[[track:t-fans]]", &[("ap_visibility", "'friends'")]);
    post(
        &t,
        "p-betaald",
        "Betaald",
        "<p>Eerste alinea #open</p><p>Achter de muur #verborgen</p>[[playlist:pl-betaald]]",
        &[("paid", "1"), ("tags", "'plaat'")],
    );
    let geheim = |c: &Value| c.to_string().contains("Geheim") || c.to_string().contains("muur");

    let (_, c, _) = get(&t, "/ap/users/band/playlists/pl-plaat", &[]).await;
    assert_eq!((c["name"].as_str(), c["content"].as_str()), (Some("Openbaar"), Some("Voor iedereen.")), "de openbare post leent");
    assert!(!geheim(&c), "{c}");

    let (_, c, _) = get(&t, "/ap/users/band/playlists/pl-geheim", &[]).await;
    assert_eq!(c["name"], "Lijst pl-geheim", "een direct bericht leent niets");
    assert!(c.get("content").is_none() && c.get("url").is_none() && c.get("context").is_none());

    let (_, c, _) = get(&t, "/ap/users/band/playlists/pl-betaald", &[]).await;
    assert_eq!(c["name"], "Betaald", "de titel staat ook in de teaser");
    assert_eq!(c["content"], "Eerste alinea #open", "alleen de teaser, zoals de Note");
    let tags: Vec<&str> = c["tag"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(tags, ["#open", "#plaat"], "geen hashtag van achter de muur");
    assert!(!geheim(&c), "{c}");

    let (_, rich, _) = get(&t, "/ap/users/band/playlists", &[("prefer", "return=representation")]).await;
    assert!(!geheim(&rich), "ook de verrijkte lijst niet: {rich}");

    // Een open track in alleen een friends-only post wijst niet naar die post.
    let (_, a, _) = get(&t, "/ap/users/band/tracks/t-fans", &[]).await;
    assert!(a.get("context").is_none(), "{a}");
    assert_eq!(a["url"].as_array().unwrap().len(), 1, "alleen het bestand, geen pagina");

    let (status, _, _) = get(&t, "/ap/users/band/posts/p-vrienden/tracks", &[]).await;
    assert_eq!(status, 404, "geen uitgave van een post die niet iedereen mag lezen");
}
