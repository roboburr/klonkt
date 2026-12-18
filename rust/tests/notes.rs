//! De berichten: `/ap/notes/:id`, de replies eronder en featured. Met de
//! gevallen uit test/ap-notes.test.js, test/paid-posts.test.js,
//! test/polls.test.js, test/replies-collection.test.js en de muziektoetsen,
//! voor zover ze over wat er naar buiten gaat gaan.

mod common;

use base64::Engine;
use common::TestApp;
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";
const AP: (&str, &str) = ("accept", "application/activity+json");
const PUBLIC: &str = "https://www.w3.org/ns/activitystreams#Public";

fn klonkt(env: &[(&str, &str)]) -> TestApp {
    let mut all = vec![("PUBLIC_BASE_URL", BASE)];
    all.extend_from_slice(env);
    let t = TestApp::new(&all);
    t.user("u1", "god");
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.site("s2", "oma", false, "2026-02-01T00:00:00Z");
    t
}

/// Een gepubliceerde post op `band`, met de velden die de toets nodig heeft.
fn post(t: &TestApp, id: &str, fields: &[(&str, Value)]) {
    let mut cols = vec!["id", "site_id", "author_id", "slug", "status", "created_at"];
    let text = |s: &str| rusqlite::types::Value::Text(s.to_owned());
    let mut vals = vec![text(id), text("s1"), text("u1"), text(id), text("published"), text("2026-03-01T09:00:00Z")];
    for (k, v) in fields {
        let v: rusqlite::types::Value = match v {
            Value::Null => rusqlite::types::Value::Null,
            Value::Number(n) => n.as_i64().unwrap().into(),
            Value::String(s) => s.clone().into(),
            other => other.to_string().into(),
        };
        match cols.iter().position(|c| c == k) {
            Some(i) => vals[i] = v,
            None => {
                cols.push(k);
                vals.push(v);
            }
        }
    }
    let holes = vec!["?"; cols.len()].join(",");
    t.exec(&format!("INSERT INTO posts ({}) VALUES ({holes})", cols.join(",")), rusqlite::params_from_iter(vals));
}

fn token(t: &TestApp, raw: &str, site: &str, scope: Option<&str>) {
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, "shaer", "u1", site, scope],
    );
}

async fn note(t: &TestApp, id: &str) -> Value {
    let r = t.get_with(&format!("/ap/notes/{id}"), &[AP]).await;
    assert_eq!(r.status, 200, "{id}: {}", r.body);
    assert_eq!(r.header("content-type"), Some("application/activity+json; charset=utf-8"));
    r.json()
}

#[tokio::test]
async fn een_post_met_titel_hashtags_links_en_beelden() {
    let t = klonkt(&[]);
    post(
        &t,
        "p1",
        &[
            ("title", json!("Hallo <wereld>")),
            (
                "content",
                json!("<p>Regel\nmet #Zon en https://x.example/a.</p><img src=\"/media/a.png\" alt=\"Een a\"><img src=\"weg.png\"><video src=\"/media/v.mp4\"></video>"),
            ),
            ("tags", json!(r#"["Live Music","zon"]"#)),
            ("cover_image_url", json!("/media/cover.jpg")),
            ("cover_alt", json!("Omslag")),
            ("language", json!("nl")),
            ("published_at", json!("2026-03-02T10:00:00Z")),
        ],
    );
    let n = note(&t, "p1").await;
    assert_eq!(n["@context"][0], "https://www.w3.org/ns/activitystreams");
    assert_eq!(n["id"], "https://test.example/ap/notes/p1");
    assert_eq!(n["url"], "https://test.example/p1");
    assert_eq!(n["published"], "2026-03-02T10:00:00.000Z");
    let content = n["content"].as_str().unwrap();
    assert!(content.starts_with("<p><strong>Hallo &lt;wereld&gt;</strong></p><p>Regel<br>met "), "{content}");
    assert!(content.contains(r#"<a href="https://test.example/tag/zon" class="mention hashtag" rel="tag">#Zon</a>"#));
    assert!(content.contains(r#"<a href="https://x.example/a" rel="nofollow noopener" target="_blank">https://x.example/a</a>."#));
    assert!(!content.contains("<img") && !content.contains("<video"), "beeld en video reizen als bijlage");
    assert!(content.ends_with(r#"<p><a href="https://test.example/tag/livemusic" class="mention hashtag" rel="tag">#LiveMusic</a></p>"#));
    assert_eq!(n["contentMap"]["nl"], n["content"]);
    assert_eq!(n["to"], json!([PUBLIC]));
    assert_eq!(n["cc"], json!(["https://test.example/ap/users/band/followers"]));
    let names: Vec<&str> = n["tag"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["#Zon", "#LiveMusic"], "de geschreven vorm gaat voor, het tagveld ontdubbeld");
    assert_eq!(
        n["attachment"],
        json!([
            { "type": "Image", "mediaType": "image/jpeg", "url": "https://test.example/media/cover.jpg", "name": "Omslag" },
            { "type": "Image", "mediaType": "image/png", "url": "https://test.example/media/a.png", "name": "Een a" },
        ]),
        "een relatief pad dat we niet hosten gaat niet mee"
    );
    assert_eq!(n["sensitive"], false);
}

#[tokio::test]
async fn wat_niet_openbaar_is_bestaat_niet() {
    let t = klonkt(&[]);
    post(&t, "fans", &[("fan_only", json!(1))]);
    post(&t, "vrienden", &[("ap_visibility", json!("friends"))]);
    post(&t, "direct", &[("ap_visibility", json!("direct"))]);
    post(&t, "concept", &[("status", json!("draft"))]);
    for id in ["fans", "vrienden", "direct", "concept", "nergens"] {
        let r = t.get_with(&format!("/ap/notes/{id}"), &[AP]).await;
        assert_eq!((r.status.as_u16(), r.body.as_str()), (404, ""), "{id}");
    }
    let r = t.get("/ap/notes/%E0%A4%A").await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn een_browser_gaat_naar_de_post_en_pap_geeft_altijd_json() {
    let t = klonkt(&[]);
    post(&t, "p1", &[("slug", json!("mijn post"))]);
    let r = t.get_with("/ap/notes/p1", &[("accept", "text/html")]).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("https://test.example/mijn%20post"));

    let pap = klonkt(&[("KLONKT_MODE", "pap")]);
    post(&pap, "p1", &[]);
    let r = pap.get("/ap/notes/p1").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("public, no-cache"));
    assert_eq!(r.json()["url"], "https://test.example/ap/notes/p1", "in PAP is de note zijn eigen url");
    let r = pap.get("/ap/notes/nergens").await;
    assert_eq!((r.status.as_u16(), r.header("cache-control")), (404, Some("no-store")));
}

#[tokio::test]
async fn een_betaalde_post_gaat_als_teaser() {
    let t = klonkt(&[]);
    post(
        &t,
        "p1",
        &[
            ("title", json!("Betaald")),
            ("content", json!("<p>Eerste <b>alinea</b> &amp;  meer</p><p>Het geheim</p><img src=\"/media/g.png\">")),
            ("paid", json!(1)),
            ("nsfw", json!(1)),
        ],
    );
    let n = note(&t, "p1").await;
    assert_eq!(
        n["content"],
        "<p><strong>Betaald</strong></p><p>Eerste alinea meer…</p><p><a href=\"https://test.example/p1\">Lees de volledige post (supporters)</a></p>"
    );
    assert!(n.get("attachment").is_none(), "geen beelden achter de muur");
    assert_eq!((n["sensitive"].clone(), n["summary"].clone()), (json!(true), json!("Gevoelige inhoud")), "de waarschuwing reist mee");
    post(&t, "p2", &[("content", json!("<p>Geheim</p>")), ("excerpt", json!("  Kort  ")), ("paid", json!(1))]);
    assert_eq!(
        note(&t, "p2").await["content"],
        "<p>Kort…</p><p><a href=\"https://test.example/p2\">Lees de volledige post (supporters)</a></p>"
    );
}

#[tokio::test]
async fn een_peiling_is_een_question_met_de_stand() {
    let t = klonkt(&[]);
    post(
        &t,
        "p1",
        &[
            ("content", json!("Wat vind je?")),
            ("poll_json", json!(r#"{"options":["Ja","Nee",{"name":"Misschien"}],"endTime":"2099-01-01T00:00:00Z"}"#)),
            ("c2s_attachments", json!(r#"[{"url":"/media/p.png","mediaType":"image/png"}]"#)),
        ],
    );
    let stem = "INSERT INTO poll_votes (post_id, actor_uri, choice) VALUES (?,?,?)";
    t.exec(stem, params!["p1", "https://a/1", "Ja"]);
    t.exec(stem, params!["p1", "https://a/2", "Ja"]);
    t.exec(stem, params!["p1", "https://a/2", "Nee"]);
    let n = note(&t, "p1").await;
    assert_eq!(n["type"], "Question");
    let tally: Vec<(&str, i64)> = n["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["name"].as_str().unwrap(), o["replies"]["totalItems"].as_i64().unwrap()))
        .collect();
    assert_eq!(tally, [("Ja", 2), ("Nee", 1), ("Misschien", 0)]);
    assert_eq!(n["votersCount"], 2);
    assert_eq!(n["endTime"], "2099-01-01T00:00:00.000Z");
    assert!(n.get("closed").is_none());
    assert!(n.get("attachment").is_none(), "een peiling en media sluiten elkaar uit op Mastodon");

    post(&t, "p2", &[("poll_json", json!(r#"{"options":["A","B"],"multiple":true,"endTime":"2001-01-01T00:00:00Z"}"#))]);
    let n = note(&t, "p2").await;
    assert!(n.get("anyOf").is_some());
    assert_eq!(n["closed"], "2001-01-01T00:00:00.000Z");
}

#[tokio::test]
async fn muziek_een_speler_en_het_bandje() {
    let t = klonkt(&[]);
    t.exec("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('m1','s1','a.mp3','audio/a.mp3','audio/mpeg',8000)", []);
    let track = "INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open, duration, created_at) VALUES (?,?,?,?,?,?,?)";
    t.exec(track, params!["t1", "s1", "Open", "m1", 1, 4, "2026-01-02T00:00:00Z"]);
    t.exec(track, params!["t2", "s1", "Dicht", "m1", 0, 4, "2026-01-02T00:00:00Z"]);
    t.exec("INSERT INTO playlists (id, site_id, title, kind, created_at) VALUES ('mix','s1','Bandje','mixtape','2026-01-03T00:00:00Z')", []);
    t.exec("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES ('mix','t1',1), ('mix','t2',2)", []);
    post(&t, "p1", &[("title", json!("Het bandje")), ("content", json!("[[playlist:mix]]")), ("cover_image_url", json!("/media/hoes.png"))]);
    let n = note(&t, "p1").await;
    assert_eq!(
        n["content"],
        "<p><strong>Het bandje</strong></p><p>🎵 <strong><a href=\"https://test.example/p1#track-t1\">Open</a>, <a href=\"https://test.example/p1#track-t2\">Dicht</a></strong> — <a href=\"https://test.example/p1?fc=2\">listen on band</a></p>"
    );
    assert_eq!(n["embedUrl"], "https://test.example/embed?post=p1");
    assert_eq!(n["image"]["url"], "https://test.example/media/hoes.png", "de hoes als image, zodat de spelerkaart blijft");
    let att = n["attachment"].as_array().unwrap();
    assert_eq!(att.len(), 2, "het open nummer en het bandje: {att:?}");
    assert_eq!(att[0]["url"], "https://test.example/audio/stream/a.mp3");
    let tape = &att[1];
    assert_eq!(tape["type"], "Mixtape");
    assert_eq!(tape["name"], "Het bandje", "de post geeft zijn titel");
    assert_eq!(tape["alsoKnownAs"], "Bandje");
    assert_eq!(tape["totalItems"], 1, "alleen wat open staat");
    assert_eq!(tape["duration"], "PT4S");
    let item = &tape["orderedItems"][0];
    assert_eq!(item["id"], "https://test.example/ap/users/band/tracks/t1");
    assert_eq!(item["context"], "https://test.example/ap/notes/p1");
    assert_eq!(item["url"][1]["bitrate"], 16000);
    assert_eq!(n["tag"][0]["href"], "https://test.example/ap/users/band/playlists/mix");
}

#[tokio::test]
async fn een_verzonden_antwoord_en_wie_het_mag_lezen() {
    let t = klonkt(&[]);
    post(&t, "p1", &[]);
    let row = "INSERT INTO ap_outbox (id, site_slug, post_id, post_slug, in_reply_to, content, created_at, visibility, to_actors, help_request) VALUES (?,?,?,?,?,?,?,?,?,?)";
    t.exec(
        row,
        params![
            "r1",
            "band",
            "p1",
            "p1",
            "https://elders.example/n/1",
            "<p>Hoi #Kaal <a href=\"https://test.example/tag/zon\" class=\"mention hashtag\" rel=\"tag\">#Zon</a></p>",
            "2026-03-02 10:00:00",
            None::<String>,
            None::<String>,
            None::<i64>
        ],
    );
    t.exec(
        row,
        params!["r2", "band", "p1", "p1", None::<String>, "<p>Help</p>", "2026-03-02 11:00:00", "direct", r#"["https://m.example/users/a"]"#, 1],
    );
    let n = note(&t, "r1").await;
    assert_eq!(n["inReplyTo"], "https://elders.example/n/1");
    assert_eq!(n["published"], "2026-03-02T10:00:00.000Z", "een antwoord leest SQLite-tijd als UTC");
    assert_eq!(n["cc"], json!([PUBLIC, "https://test.example/ap/users/band/followers"]), "stil-openbaar");
    assert_eq!(
        n["tag"],
        json!([{ "type": "Hashtag", "href": "https://test.example/tag/zon", "name": "#Zon" }]),
        "de inhoud is al gebakken: alleen een gelinkte hashtag is een tag"
    );
    let r = t.get("/ap/notes/r1").await;
    assert_eq!(r.header("location"), Some("https://elders.example/n/1"), "een browser gaat naar waar het op antwoordt");

    let r = t.get_with("/ap/notes/r2", &[AP]).await;
    assert_eq!(r.status, 404, "een DM is voor een vreemde afwezig");
    token(&t, "token-van-de-schrijver-0001", "band", None);
    token(&t, "token-van-een-andere-site01", "oma", None);
    let r = t.get_with("/ap/notes/r2", &[AP, ("authorization", "Bearer token-van-een-andere-site01")]).await;
    assert_eq!(r.status, 404);
    let r = t.get_with("/ap/notes/r2", &[AP, ("authorization", "Bearer token-van-de-schrijver-0001")]).await;
    assert_eq!(r.status, 200);
    let n = r.json();
    assert_eq!((n["to"].clone(), n["cc"].clone()), (json!(["https://m.example/users/a"]), json!([])));
    assert_eq!(n["shaer:helpRequest"], true);
    assert!(n.get("replies").is_none(), "onder een DM hangt geen openbare lijst");
}

#[tokio::test]
async fn de_replies_zijn_alleen_de_directe_antwoorden() {
    let t = klonkt(&[]);
    post(&t, "p1", &[]);
    let note = |id: &str| format!("https://test.example/ap/notes/{id}");
    let ours = "INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, content, visibility) VALUES (?,?,?,?,?,?)";
    t.exec(ours, params!["r1", "band", "p1", note("p1"), "x", None::<String>]);
    t.exec(ours, params!["r2", "band", "p1", note("r1"), "x", None::<String>]);
    t.exec(ours, params!["r3", "band", "p1", note("p1"), "x", "friends"]);
    let theirs = "INSERT INTO ap_interactions (kind, post_id, object_uri, actor_uri, parent_uri, visibility, created_at) VALUES (?,?,?,?,?,?,?)";
    t.exec(theirs, params!["reply", "p1", "https://m/1", "https://m/a", note("p1"), "public", "2026-01-01 00:00:01"]);
    t.exec(theirs, params!["reply", "p1", "https://m/2", "https://m/b", note("r1"), "public", "2026-01-01 00:00:02"]);
    t.exec(theirs, params!["reply", "p1", "https://m/3", "https://m/c", note("p1"), "followers", "2026-01-01 00:00:03"]);
    t.exec(theirs, params!["like", "p1", "https://m/4", "https://m/d", note("p1"), "public", "2026-01-01 00:00:04"]);
    let c = t.get("/ap/notes/p1/replies").await.json();
    assert_eq!(c["id"], "https://test.example/ap/notes/p1/replies");
    assert_eq!(c["orderedItems"], json!(["https://m/1", note("r1")]), "het antwoord op een antwoord hangt daaronder");
    let c = t.get("/ap/notes/r1/replies").await.json();
    assert_eq!(c["orderedItems"], json!(["https://m/2", note("r2")]));
    assert_eq!(t.get("/ap/notes/nergens/replies").await.json()["totalItems"], 0);
}

#[tokio::test]
async fn featured_toont_de_vastgezette_openbare_posts() {
    let t = klonkt(&[]);
    post(&t, "a", &[("pinned", json!(1)), ("published_at", json!("2026-03-01T00:00:00Z"))]);
    post(&t, "b", &[("pinned", json!(2))]);
    post(&t, "c", &[("pinned", json!(1)), ("published_at", json!("2026-02-01T00:00:00Z"))]);
    post(&t, "fans", &[("pinned", json!(9)), ("fan_only", json!(1))]);
    post(&t, "direct", &[("pinned", json!(9)), ("ap_visibility", json!("direct"))]);
    post(&t, "los", &[]);
    let c = t.get("/ap/users/band/featured").await.json();
    let ids: Vec<&str> = c["orderedItems"].as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        ["https://test.example/ap/notes/b", "https://test.example/ap/notes/c", "https://test.example/ap/notes/a"],
        "hoogste pin eerst, bij gelijke pin de oudste"
    );
    assert_eq!(t.get("/ap/users/nergens/featured").await.status, 404);
}

/// Bewust anders dan Node: een tijd uit SQLite zonder zone is UTC, voor een
/// post net zo goed als voor een antwoord. Node las de post als lokale tijd,
/// en op een server in CET stonden ze een uur uit elkaar.
#[tokio::test]
async fn een_post_en_een_antwoord_uit_dezelfde_seconde_vallen_samen() {
    let t = klonkt(&[]);
    post(&t, "p-tijd", &[("published_at", json!("2026-03-01 10:00:00")), ("created_at", json!("2026-03-01 10:00:00"))]);
    t.exec(
        "INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, content, created_at) VALUES (?,?,?,?,?,?)",
        params!["r-tijd", "band", "p-tijd", format!("{BASE}/ap/notes/p-tijd"), "<p>Ja</p>", "2026-03-01 10:00:00"],
    );
    assert_eq!(note(&t, "p-tijd").await["published"], "2026-03-01T10:00:00.000Z");
    assert_eq!(note(&t, "r-tijd").await["published"], "2026-03-01T10:00:00.000Z");
}

#[tokio::test]
async fn een_besloten_antwoord_zonder_ontvanger_wordt_nooit_public() {
    let t = klonkt(&[]);
    post(&t, "p1", &[]);
    t.exec(
        "INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, content, visibility, to_actor) VALUES ('r-priv', 'band', 'p1', 'https://test.example/ap/notes/p1', '<p>Alleen vrienden</p>', 'friends', NULL)",
        [],
    );
    token(&t, "token-band-vrienden-0001", "band", None);
    let r = t.get_with("/ap/notes/r-priv", &[AP, ("authorization", "Bearer token-band-vrienden-0001")]).await;
    assert_eq!(r.status, 200);
    let doc = r.json();
    assert_eq!(doc["to"], json!(["https://test.example/ap/users/band/followers"]));
    assert_eq!(doc["cc"], json!(["https://test.example/ap/users/band/followers"]));
    assert_eq!(r.header("cache-control"), Some("private, no-store"));
    assert_eq!(r.header("vary"), Some("Authorization"));
}
