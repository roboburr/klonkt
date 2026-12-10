//! De outbox: `/ap/users/:slug/outbox`. Met de gevallen uit
//! test/ap-outbox-paging.test.js, test/ap-outbox-tracks.test.js,
//! test/outbox-diepte.test.js, test/outbox-direct.test.js (de onondertekende
//! helft) en test/outbox-gelijk-aan-note.test.js.

mod common;

use base64::Engine;
use common::TestApp;
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";
const AP: (&str, &str) = ("accept", "application/activity+json");
const OWNER: &str = "eigen-app-van-de-band-0001";

fn klonkt() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", BASE)]);
    t.user("u1", "god");
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.site("s2", "oma", false, "2026-02-01T00:00:00Z");
    for (raw, site) in [(OWNER, "band"), ("eigen-app-van-oma-00000001", "oma")] {
        let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
        t.exec(
            "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug) VALUES (?,?,?,?)",
            params![hash, "shaer", "u1", site],
        );
    }
    t
}

/// Een gepubliceerde post op `band`, met extra kolommen als SQL-waarden.
fn post(t: &TestApp, id: &str, published: &str, extra: &[(&str, &str)]) {
    let cols: String = extra.iter().map(|(k, _)| format!(", {k}")).collect();
    let vals: String = extra.iter().map(|(_, v)| format!(", {v}")).collect();
    t.exec(
        &format!("INSERT INTO posts (id, site_id, author_id, slug, status, content, published_at{cols}) VALUES (?,?,?,?,?,?,?{vals})"),
        params![id, "s1", "u1", id, "published", format!("<p>{id}</p>"), published],
    );
}

fn ids(c: &Value) -> Vec<String> {
    c["orderedItems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["object"]["id"].as_str().unwrap().rsplit('/').next().unwrap().to_owned())
        .collect()
}

async fn outbox(t: &TestApp, query: &str, token: Option<&str>) -> (Value, Option<String>) {
    let auth = token.map(|tk| format!("Bearer {tk}"));
    let mut headers = vec![AP];
    if let Some(a) = &auth {
        headers.push(("authorization", a.as_str()));
    }
    let r = t.get_with(&format!("/ap/users/band/outbox{query}"), &headers).await;
    assert_eq!(r.status, 200, "{}", r.body);
    (r.json(), r.header("cache-control").map(str::to_owned))
}

#[tokio::test]
async fn een_vreemde_ziet_het_openbare_de_eigen_app_ook_de_rest() {
    let t = klonkt();
    post(&t, "open", "2026-03-01T00:00:00Z", &[]);
    post(&t, "fans", "2026-03-02T00:00:00Z", &[("fan_only", "1")]);
    post(&t, "vrienden", "2026-03-03T00:00:00Z", &[("fan_only", "1"), ("ap_visibility", "'friends'")]);
    post(&t, "direct", "2026-03-04T00:00:00Z", &[("fan_only", "1"), ("ap_visibility", "'direct'")]);
    let (c, cache) = outbox(&t, "", None).await;
    assert_eq!(ids(&c), ["open"]);
    assert_eq!(c["totalItems"], 1, "een fans-only post blijft buiten de telling van een vreemde");
    assert_eq!(cache.as_deref(), Some("public, max-age=120"));

    let (c, cache) = outbox(&t, "", Some("eigen-app-van-oma-00000001")).await;
    assert_eq!(ids(&c), ["open"], "de app van een andere site is een vreemde");
    assert_eq!(cache.as_deref(), Some("public, max-age=120"));

    let (c, cache) = outbox(&t, "", Some(OWNER)).await;
    assert_eq!(ids(&c), ["direct", "vrienden", "fans", "open"], "de eigen app krijgt alles, nieuwste eerst");
    assert_eq!(cache.as_deref(), Some("private, no-store"));
    let me = &c["orderedItems"][0]["object"]["attributedTo"];
    assert_eq!(
        *me,
        json!({ "id": "https://test.example/ap/users/band", "type": "Person", "name": "band", "preferredUsername": "band", "url": "https://test.example/" }),
        "de eigen byline wijst naar de hoofdpagina, zoals de actor (Node: /user/band, een pagina die er niet meer is)"
    );
}

#[tokio::test]
async fn de_eigen_app_krijgt_de_citaat_en_linkkaart() {
    let t = klonkt();
    post(&t, "p1", "2026-03-01T00:00:00Z", &[]);
    let quote = json!({
        "url": "https://q.example/n/1", "content": "<p>Geciteerd</p>",
        "author": { "name": "Q", "handle": "@q@q.example", "icon": "https://q.example/q.png", "url": "https://q.example/users/q" },
        "media": [{ "url": "https://q.example/m.png", "type": "image/png" }, null, { "url": "" }],
        "emojis": { "blob": "https://q.example/blob.png" },
    });
    let embed = json!({ "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "title": "Video", "media": [{ "url": "https://i.ytimg.com/x.jpg" }] });
    t.exec("UPDATE posts SET quote_json = ?, embed_json = ? WHERE id = 'p1'", params![quote.to_string(), embed.to_string()]);
    let (c, _) = outbox(&t, "", None).await;
    let n = &c["orderedItems"][0]["object"];
    assert!(n.get("quote").is_none() && n.get("preview").is_none(), "een vreemde krijgt de kaarten niet");

    let (c, _) = outbox(&t, "", Some(OWNER)).await;
    let n = &c["orderedItems"][0]["object"];
    assert_eq!(
        n["quote"],
        json!({
            "type": "Note", "id": "https://q.example/n/1", "url": "https://q.example/n/1", "content": "<p>Geciteerd</p>",
            "attributedTo": { "id": "https://q.example/users/q", "type": "Person", "name": "Q", "preferredUsername": "q", "icon": { "type": "Image", "url": "https://q.example/q.png" } },
            "attachment": [{ "type": "Document", "mediaType": "image/png", "url": "https://q.example/m.png" }],
            "tag": [{ "type": "Emoji", "name": "blob", "icon": { "type": "Image", "url": "https://q.example/blob.png" } }],
        })
    );
    assert_eq!(
        n["preview"],
        json!({
            "type": "Page", "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "name": "Video",
            "image": { "type": "Image", "url": "https://i.ytimg.com/x.jpg" },
            "shaer:playerUrl": "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?rel=0&modestbranding=1&playsinline=1",
        })
    );

    // Een ward: de poort is standaard dicht, tot de guardians hem openen.
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES ('band','ward','https://v.example/u/a','accepted','2026-01-01')",
        [],
    );
    let (c, _) = outbox(&t, "", Some(OWNER)).await;
    assert!(c["orderedItems"][0]["object"].get("preview").is_none(), "geen linkkaart voor een ward");
    t.exec("UPDATE sites SET external_embeds = 1 WHERE slug = 'band'", []);
    let (c, _) = outbox(&t, "", Some(OWNER)).await;
    let p = &c["orderedItems"][0]["object"]["preview"];
    assert_eq!(p["shaer:playable"], true, "de kaart zegt dat er iets te spelen valt");
    assert!(p.get("shaer:playerUrl").is_none(), "maar de speler blijft dicht");
}

#[tokio::test]
async fn doorbladeren_over_het_geheel() {
    let t = klonkt();
    for i in 0..25 {
        post(&t, &format!("p{i:02}"), &format!("2026-03-01T00:{i:02}:00Z"), &[]);
    }
    let (root, _) = outbox(&t, "", None).await;
    assert_eq!(root["type"], "OrderedCollection");
    assert_eq!(root["totalItems"], 25, "de telling is het geheel, niet de pagina");
    assert_eq!((root["first"].as_str(), root["last"].as_str()), (Some("https://test.example/ap/users/band/outbox?page=1"), Some("https://test.example/ap/users/band/outbox?page=2")));
    assert_eq!(ids(&root).len(), 20, "de items blijven inline op de wortel");
    let (one, _) = outbox(&t, "?page=1", None).await;
    let (two, _) = outbox(&t, "?page=2", None).await;
    let (three, _) = outbox(&t, "?page=3", None).await;
    assert_eq!(one["type"], "OrderedCollectionPage");
    assert_eq!(one["partOf"], "https://test.example/ap/users/band/outbox");
    assert_eq!(one["next"], "https://test.example/ap/users/band/outbox?page=2");
    assert!(two.get("next").is_none() && two["prev"] == "https://test.example/ap/users/band/outbox?page=1");
    let mut all = ids(&one);
    all.extend(ids(&two));
    let expected: Vec<String> = (0..25).rev().map(|i| format!("p{i:02}")).collect();
    assert_eq!(all, expected, "geen overlap en niets laten vallen");
    assert!(ids(&three).is_empty(), "de pagina erna is leeg");
}

#[tokio::test]
async fn een_open_track_als_create_audio_door_de_posts_heen() {
    let t = klonkt();
    t.exec("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('m1','s1','a.mp3','audio/a.mp3','audio/mpeg',8000)", []);
    let track = "INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open, created_at) VALUES (?,?,?,?,?,?)";
    t.exec(track, params!["t1", "s1", "Open", "m1", 1, "2026-03-02 00:00:00"]);
    t.exec(track, params!["t2", "s1", "Geheim", "m1", 0, "2026-03-03 00:00:00"]);
    post(&t, "oud", "2026-03-01T00:00:00Z", &[]);
    post(&t, "nieuw", "2026-03-04T00:00:00Z", &[]);
    let (c, _) = outbox(&t, "", None).await;
    assert_eq!(ids(&c), ["nieuw", "t1", "oud"], "door elkaar op datum, nieuwste eerst");
    assert_eq!(c["totalItems"], 3);
    assert!(!c.to_string().contains("Geheim"), "een gesloten track lekt ook zijn titel niet");
    let create = &c["orderedItems"][1];
    assert_eq!(create["id"], "https://test.example/ap/users/band/tracks/t1#create", "een vast id");
    assert_eq!(create["type"], "Create");
    assert_eq!(create["to"], json!(["https://www.w3.org/ns/activitystreams#Public"]));
    assert_eq!(create["cc"], json!(["https://test.example/ap/users/band/followers"]));
    assert_eq!(create["object"]["type"], "Audio");
}

#[tokio::test]
async fn de_outbox_levert_hetzelfde_object_als_de_losse_note() {
    let t = klonkt();
    post(
        &t,
        "p1",
        "2026-03-01T00:00:00Z",
        &[
            ("title", "'Titel'"),
            ("tags", r#"'["zon"]'"#),
            ("poll_json", r#"'{"options":["a","b"]}'"#),
            ("language", "'nl'"),
            ("cover_alt", "'Omslag'"),
            ("cover_image_url", "'/media/c.jpg'"),
        ],
    );
    let (c, _) = outbox(&t, "", None).await;
    let r = t.get_with("/ap/notes/p1", &[AP]).await;
    let mut note = r.json();
    note.as_object_mut().unwrap().shift_remove("@context");
    let create = &c["orderedItems"][0];
    assert_eq!(create["object"], note);
    assert_eq!(create["id"], "https://test.example/ap/notes/p1#create");
    assert_eq!(create["published"], note["published"]);
    assert_eq!(create["object"]["type"], "Question", "de peiling reist mee");
}

#[tokio::test]
async fn een_onbekende_of_besloten_site_heeft_geen_outbox() {
    let t = klonkt();
    t.exec("UPDATE sites SET is_public = 0 WHERE slug = 'oma'", []);
    assert_eq!(t.get("/ap/users/nergens/outbox").await.status, 404);
    let r = t.get_with("/ap/users/oma/outbox", &[("authorization", "Bearer eigen-app-van-oma-00000001")]).await;
    assert_eq!(r.status, 404, "ook niet voor de eigenaar: de outbox leest alleen openbare sites");
}

#[tokio::test]
async fn een_geweigerde_post_noemt_geen_methoden() {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::Request;
    let t = klonkt();
    let raw = "alleen-lezen-van-de-band-01";
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, "lezer", "u1", "band", "read"],
    );
    let mut req = Request::builder()
        .method("POST")
        .uri("/ap/users/band/outbox")
        .header("authorization", format!("Bearer {raw}"))
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo("203.0.113.9:40000".parse::<std::net::SocketAddr>().unwrap()));
    let r = t.request(req).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.header("allow"), None, "Express noemt de methoden alleen bij OPTIONS");
}
