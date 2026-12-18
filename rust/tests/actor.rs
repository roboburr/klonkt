//! De actor, followers/following en de poort op /ap/users/:slug. Met de gevallen
//! uit test/channel-actor.test.js, test/scopes.test.js, test/guardianship.test.js
//! en test/identity-proofs.test.js, plus wat Node impliciet deed (de
//! doorverwijzing voor een browser, de sleutels bij de eerste vraag).

mod common;

use base64::Engine;
use common::TestApp;
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";
const AP: (&str, &str) = ("accept", "application/activity+json");

fn klonkt(env: &[(&str, &str)]) -> TestApp {
    let mut all = vec![("PUBLIC_BASE_URL", BASE)];
    all.extend_from_slice(env);
    let t = TestApp::new(&all);
    t.user("u1", "god");
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t.site("s2", "oma", false, "2026-02-01T00:00:00Z");
    t
}

fn token(t: &TestApp, raw: &str, client: &str, user: &str, site: &str, scope: Option<&str>) {
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, client, user, site, scope],
    );
}

async fn actor(t: &TestApp, slug: &str) -> Value {
    let r = t.get_with(&format!("/ap/users/{slug}"), &[AP]).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/activity+json; charset=utf-8"));
    r.json()
}

#[tokio::test]
async fn de_actor_draagt_zijn_webpagina_en_zijn_rss_feed_als_link_array() {
    let t = klonkt(&[]);
    let a = actor(&t, "band").await;
    assert_eq!(a["url"][0], json!({ "type": "Link", "href": "https://test.example/", "mediaType": "text/html" }));
    assert_eq!(a["url"][1], json!({ "type": "Link", "href": "https://test.example/feed.xml", "mediaType": "application/rss+xml" }));
    let oma = actor(&t, "oma").await;
    assert_eq!(oma["url"], json!([{ "type": "Link", "href": "https://test.example/user/oma", "mediaType": "text/html" }]));
}

#[tokio::test]
async fn alleen_opengezette_muziek_maakt_een_muziekkanaal() {
    let t = klonkt(&[]);
    assert!(actor(&t, "band").await.get("category").is_none(), "zonder muziek geen category");
    t.exec("INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES ('m0','s1','d.mp3','audio/d.mp3','audio/mpeg',1)", []);
    t.exec("INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open) VALUES ('t0','s1','Dicht','m0',0)", []);
    assert!(actor(&t, "band").await.get("category").is_none(), "een gated track telt niet");
    t.exec("INSERT INTO audio_tracks (id, site_id, title, media_id, fedi_open) VALUES ('t1','s1','Open','m0',1)", []);
    assert_eq!(actor(&t, "band").await["category"], "music");
}

#[tokio::test]
async fn de_vaste_velden_en_de_sleutel_die_bij_de_eerste_vraag_ontstaat() {
    let t = klonkt(&[]);
    let a = actor(&t, "band").await;
    let id = "https://test.example/ap/users/band";
    assert_eq!(a["id"], id);
    assert_eq!(a["type"], "Person");
    assert_eq!(a["inbox"], format!("{id}/inbox"));
    assert_eq!(a["streams"], json!([format!("{id}/tracks"), format!("{id}/playlists")]));
    assert_eq!(a["shaer:door"], json!({ "id": format!("{id}/door"), "type": "shaer:Door" }));
    assert_eq!(a["endpoints"]["sharedInbox"], "https://test.example/ap/inbox");
    assert_eq!(a["published"], "2026-01-01T00:00:00.000Z");
    assert_eq!(a["manuallyApprovesFollowers"], true, "approve_followers staat standaard aan");
    let pem = a["publicKey"]["publicKeyPem"].as_str().unwrap().to_owned();
    assert!(pem.starts_with("-----BEGIN PUBLIC KEY-----\n") && pem.ends_with("-----END PUBLIC KEY-----\n"), "{pem}");
    let opgeslagen: String =
        t.db.conn().unwrap().query_row("SELECT public_pem FROM ap_keys WHERE slug = 'band'", [], |r| r.get(0)).unwrap();
    assert_eq!(opgeslagen, pem, "de sleutel staat in ap_keys");
    let privaat: String =
        t.db.conn().unwrap().query_row("SELECT private_pem FROM ap_keys WHERE slug = 'band'", [], |r| r.get(0)).unwrap();
    assert!(privaat.starts_with("-----BEGIN PRIVATE KEY-----\n"), "PKCS#8, zoals Node");
    assert_eq!(actor(&t, "band").await["publicKey"]["publicKeyPem"], pem.as_str(), "en blijft dezelfde");
}

#[tokio::test]
async fn een_ward_vraagt_om_goedkeuring_en_noemt_zijn_guardians() {
    let t = klonkt(&[]);
    t.exec("UPDATE sites SET approve_followers = 0", []);
    let voogd = "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES (?,?,?,?,?)";
    t.exec(voogd, params!["oma", "ward", "https://v.example/a", "accepted", "2026-01-01 00:00:00"]);
    t.exec(voogd, params!["oma", "ward", "https://v.example/b", "accepted", "2026-02-01 00:00:00"]);
    t.exec(voogd, params!["oma", "ward", "https://v.example/c", "offered", "2026-03-01 00:00:00"]);
    t.exec(voogd, params!["band", "guardian", "https://w.example/p", "accepted", "2026-01-01 00:00:00"]);
    let oma = actor(&t, "oma").await;
    assert_eq!(oma["manuallyApprovesFollowers"], true, "FEP-633c §5.3");
    assert_eq!(oma["shaer:guardians"], json!(["https://v.example/b", "https://v.example/a"]), "nieuwste eerst, alleen geaccepteerd");
    assert!(oma.get("shaer:isGuardian").is_none());
    let band = actor(&t, "band").await;
    assert_eq!(band["manuallyApprovesFollowers"], false);
    assert_eq!(band["shaer:isGuardian"], true);
    assert_eq!(band["shaer:queues"]["outgoingFollows"], "https://test.example/ap/users/band/queues/outgoing-follows");
}

#[tokio::test]
async fn profiel_verhuizing_en_bewijzen() {
    let t = klonkt(&[]);
    let links = json!([
        { "platform": "Mastodon", "url": "https://m.example/@band" },
        { "url": "http://<b>\"x\"</b>.example" },
        { "url": "ftp://x" },
        "los",
    ]);
    let statement = json!({ "type": "VerifiableIdentityStatement", "subject": "did:key:z6Mk" });
    t.exec(
        "UPDATE sites SET profile_links = ?, ap_aliases = ?, moved_to = ?, mb_artist_id = ?, identity_proofs = ?, profile_photo = ? WHERE slug = 'band'",
        params![
            links.to_string(),
            json!(["https://oud.example/u/band", "ftp://x", 5, "https://test.example/ap/users/band"]).to_string(),
            "https://nieuw.example/users/band",
            " 5B11F4CE-A62D-471E-81FC-A69A8278C7DA ",
            json!([statement, { "kapot": true }]).to_string(),
            "media/foto.png",
        ],
    );
    let a = actor(&t, "band").await;
    assert_eq!(a["alsoKnownAs"], json!(["https://oud.example/u/band"]), "alleen http(s) en niet zichzelf");
    assert_eq!(a["movedTo"], "https://nieuw.example/users/band");
    assert_eq!(a["sameAs"], "https://musicbrainz.org/artist/5b11f4ce-a62d-471e-81fc-a69a8278c7da");
    assert_eq!(a["icon"], json!({ "type": "Image", "url": "https://test.example/media/foto.png" }));
    let att = a["attachment"].as_array().unwrap();
    assert_eq!(att.len(), 3, "twee links en één verklaring: {att:?}");
    assert_eq!(att[0]["name"], "Mastodon");
    assert_eq!(
        att[1]["value"],
        "<a href=\"http://&lt;b&gt;&quot;x&quot;&lt;/b&gt;.example\" rel=\"me nofollow noopener\" target=\"_blank\">&lt;b&gt;\"x\"&lt;/b&gt;.example</a>"
    );
    assert_eq!(att[1]["name"], "Link");
    assert_eq!(att[2], statement, "de verklaring ongewijzigd, achter de links");
}

#[tokio::test]
async fn een_lijst_zonder_verklaringen_laat_een_lege_attachment_staan() {
    // Zo deed Node het: `[...(actor.attachment || []), ...gefilterd]`.
    let t = klonkt(&[]);
    t.exec("UPDATE sites SET identity_proofs = '[\"x\"]' WHERE slug = 'oma'", []);
    assert_eq!(actor(&t, "oma").await["attachment"], json!([]));
    t.exec("UPDATE sites SET identity_proofs = '[]' WHERE slug = 'oma'", []);
    assert!(actor(&t, "oma").await.get("attachment").is_none());
}

#[tokio::test]
async fn het_gekozen_thema_staat_op_de_actor() {
    let t = klonkt(&[]);
    t.exec("UPDATE sites SET layout = 'sidebar' WHERE slug = 'band'", []);
    t.exec("UPDATE sites SET layout = 'bestaat-niet' WHERE slug = 'oma'", []);
    let theme = &actor(&t, "band").await["shaer:theme"];
    assert_eq!(theme["type"], "shaer:Theme");
    assert!(theme["id"].as_str().unwrap().starts_with("https://test.example/themes/sidebar/"));
    assert_eq!(theme["shaer:contract"], 1);
    assert!(actor(&t, "oma").await.get("shaer:theme").is_none());
}

#[tokio::test]
async fn een_browser_gaat_naar_het_profiel() {
    let t = klonkt(&[]);
    let r = t.get("/ap/users/band").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("https://test.example/"));
    assert_eq!(r.body, "Found. Redirecting to https://test.example/", "zonder Accept platte tekst");
    let r = t.get_with("/ap/users/oma", &[("accept", "text/html")]).await;
    assert_eq!(r.header("location"), Some("https://test.example/user/oma"));
    assert_eq!(r.body, "<p>Found. Redirecting to https://test.example/user/oma</p>");
    assert_eq!(r.header("vary"), Some("Accept"));
    let r = t.get_with("/ap/users/oma", &[("accept", "application/ld+json; profile=\"https://www.w3.org/ns/activitystreams\"")]).await;
    assert_eq!(r.status, 200, "ld+json met het AS-profiel is ActivityPub");
}

#[tokio::test]
async fn in_pap_altijd_json_en_geen_kanaal() {
    let t = klonkt(&[("KLONKT_MODE", "pap")]);
    let r = t.get("/ap/users/band").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("public, no-cache"));
    let a = r.json();
    assert_eq!(a["url"], json!([{ "type": "Link", "href": "https://test.example/ap/users/band", "mediaType": "application/activity+json" }]));
    assert!(a.get("streams").is_none());
}

#[tokio::test]
async fn besloten_en_onbekend_bestaan_niet() {
    let t = klonkt(&[]);
    t.exec("UPDATE sites SET is_public = 0 WHERE slug = 'oma'", []);
    for p in ["/ap/users/oma", "/ap/users/nobody", "/ap/users/oma/followers", "/ap/users/nobody/following"] {
        let r = t.get_with(p, &[AP]).await;
        assert_eq!((r.status.as_u16(), r.body.as_str()), (404, ""), "{p}");
    }
    let r = t.get("/ap/users/%E0%A4%A").await;
    assert_eq!(r.status, 400, "een slug die niet te decoderen is");
}

#[tokio::test]
async fn followers_is_voor_iedereen_een_aantal_en_voor_de_eigenaar_de_lijst() {
    let t = klonkt(&[]);
    let volger = "INSERT INTO ap_followers (slug, actor_uri, name, handle, icon, created_at) VALUES (?,?,?,?,?,?)";
    t.exec(volger, params!["band", "https://m.example/users/anna", "Anna", "@anna@m.example", "https://m.example/a.png", "2026-03-01"]);
    t.exec(volger, params!["band", "https://m.example/users/bob", None::<String>, None::<String>, None::<String>, "2026-03-02"]);
    t.exec(
        "INSERT INTO ap_timeline (id, slug, author_uri, author_name) VALUES ('https://m.example/n/1','band','https://m.example/users/bob','Bob')",
        [],
    );
    let r = t.get("/ap/users/band/followers").await;
    assert_eq!(r.header("cache-control"), Some("public, max-age=120"));
    let c = r.json();
    assert_eq!((c["totalItems"].clone(), c["orderedItems"].clone()), (json!(2), json!([])), "geen namen voor de buitenwereld");

    token(&t, "eigenaar-token-van-band-01", "shaer", "u1", "band", None);
    let eigen = [("authorization", "Bearer eigenaar-token-van-band-01")];
    let r = t.get_with("/ap/users/band/followers", &eigen).await;
    assert_eq!(r.header("cache-control"), Some("private, no-store"));
    assert_eq!(r.header("vary"), Some("Prefer, Authorization"));
    assert!(r.header("preference-applied").is_none());
    assert_eq!(r.json()["orderedItems"], json!(["https://m.example/users/anna", "https://m.example/users/bob"]));

    let r = t.get_with("/ap/users/band/followers", &[eigen[0], ("prefer", "return=representation")]).await;
    assert_eq!(r.header("preference-applied"), Some("return=representation"));
    assert_eq!(
        r.json()["orderedItems"],
        json!([
            { "id": "https://m.example/users/anna", "type": "Person", "name": "Anna", "preferredUsername": "anna",
              "icon": { "type": "Image", "url": "https://m.example/a.png" } },
            { "id": "https://m.example/users/bob", "type": "Person", "name": "Bob", "preferredUsername": "bob" },
        ]),
        "de naam van bob uit de tijdlijn, de handle afgeleid uit zijn uri"
    );
    let used: Option<String> = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT last_used_at FROM oauth_tokens", [], |r| r.get(0))
        .unwrap();
    assert!(used.is_some(), "verifyBearer houdt bij wanneer een token gebruikt is");
}

#[tokio::test]
async fn following_telt_alleen_wie_geaccepteerd_heeft() {
    let t = klonkt(&[]);
    let gevolgd = "INSERT INTO ap_following (slug, actor_uri, status) VALUES (?,?,?)";
    t.exec(gevolgd, params!["band", "https://m.example/users/a", "accepted"]);
    t.exec(gevolgd, params!["band", "https://m.example/users/b", "pending"]);
    assert_eq!(t.get("/ap/users/band/following").await.json()["totalItems"], 1);
    token(&t, "lees-token-van-band-000001", "lezer", "u1", "band", Some("read"));
    let r = t.get_with("/ap/users/band/following", &[("authorization", "Bearer lees-token-van-band-000001")]).await;
    assert_eq!(r.status, 200, "read leest de eigenaar-collecties");
    assert_eq!(r.json()["orderedItems"], json!(["https://m.example/users/a"]));
}

#[tokio::test]
async fn een_pagina_van_de_volgers() {
    let t = klonkt(&[]);
    for i in 0..22 {
        t.exec("INSERT INTO ap_followers (slug, actor_uri) VALUES ('oma', ?)", params![format!("https://v.example/{i}")]);
    }
    let p = t.get("/ap/users/oma/followers?page=2").await.json();
    assert_eq!(p["type"], "OrderedCollectionPage");
    assert_eq!(p["id"], "https://test.example/ap/users/oma/followers?page=2");
    assert_eq!(p["totalItems"], 22);
    assert_eq!(p["prev"], "https://test.example/ap/users/oma/followers?page=1");
    assert!(p.get("next").is_none(), "publiek is de lijst leeg, dus er is maar één pagina");
}

#[tokio::test]
async fn de_poort_zegt_waarom_een_token_niet_mag() {
    let t = klonkt(&[]);
    let r = t.get_with("/ap/users/band/followers", &[("authorization", "Bearer onbekend-token-dat-lang-genoeg-is")]).await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("www-authenticate"), Some("Bearer error=\"invalid_token\""));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(r.body, r#"{"error":"invalid_token"}"#);
    let r = t.get_with("/ap/users/band/iets-nieuws", &[("authorization", "Bearer")]).await;
    assert_eq!(r.status, 401, "ook op een pad zonder route, en ook zonder token");

    token(&t, "deur-token-van-band-000001", "playtime", "u1", "band", Some("write:door"));
    let r = t.get_with("/ap/users/band/followers", &[("authorization", "Bearer deur-token-van-band-000001")]).await;
    assert_eq!(r.status, 403);
    assert_eq!(r.header("content-type"), Some("application/problem+json; charset=utf-8"));
    assert_eq!(
        r.json(),
        json!({
            "type": "https://w3id.org/fep/c180#client-not-authorized",
            "title": "Client not authorized",
            "status": 403,
            "detail": "This token's scope does not include read.",
            "client": "playtime",
        })
    );
    let r = t.get_with("/ap/users/band/followers", &[("authorization", "Basic dTE6eA==")]).await;
    assert_eq!(r.status, 200, "een ander schema is geen bearer");
}

#[tokio::test]
async fn in_pap_houdt_een_schorsing_alles_tegen() {
    let t = klonkt(&[("KLONKT_MODE", "pap")]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role, pap_suspended_at) VALUES ('u2','u2','u2@t','x','member','2026-12-01')", []);
    t.exec("INSERT INTO sites (id, slug, title, owner_id) VALUES ('s9','weg','weg','u2')", []);
    token(&t, "token-van-een-geschorste-1", "shaer", "u2", "weg", Some("c2s"));
    let r = t.get_with("/ap/users/band", &[("authorization", "Bearer token-van-een-geschorste-1")]).await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (403, r#"{"error":"account_suspended"}"#));
    let r = t.get("/ap/users/weg").await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (404, "Not Found"));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri) VALUES ('band','https://test.example/ap/users/weg'), ('band','https://m.example/users/a')",
        [],
    );
    assert_eq!(t.get("/ap/users/band/followers").await.json()["totalItems"], 1, "de geschorste volger telt niet mee");
}

#[tokio::test]
async fn in_pap_houdt_vertrek_alleen_het_adres_over_en_opgeheven_geeft_410() {
    let t = klonkt(&[("KLONKT_MODE", "pap")]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role, pap_closing_at) VALUES ('u2','u2','u2@t','x','member','2026-12-10')", []);
    t.exec("INSERT INTO sites (id, slug, title, description, owner_id) VALUES ('s9','vertrekt','Vertrekkend','Geheim bio','u2')", []);
    t.exec("INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES ('tok','shaer','u2','vertrekt','c2s')", []);

    // Onbekende token geeft 401 nog voor de status van de site (shaer-5k8g).
    let r = t.get_with("/ap/users/vertrekt", &[("authorization", "Bearer onbekend-token-van-lang-genoeg")]).await;
    assert_eq!(r.status, 401);
    assert_eq!(r.json()["error"], "invalid_token");

    // Vertrekkend adres geeft alleen kale actorvelden terug, geen bio of collecties behalve core.
    let r = t.get_with("/ap/users/vertrekt", &[AP]).await;
    assert_eq!(r.status, 200);
    let doc = r.json();
    assert_eq!(doc["preferredUsername"], "vertrekt");
    assert!(doc.get("summary").is_none(), "kale actor verbergt profielinhoud");
    assert_eq!(t.get("/ap/users/vertrekt/followers").await.status, 404);
    assert_eq!(t.get("/ap/users/vertrekt/outbox").await.status, 404);
    assert_eq!(t.get("/.well-known/webfinger?resource=acct:vertrekt@test.example").await.status, 200);

    // Opgeheven account in pap_departed: 410 (of 404 met held=1), zonder sleutel ook 410 op GET /.
    t.exec("INSERT INTO pap_departed (slug, held) VALUES ('opgeheven', 0)", []);
    t.exec("INSERT INTO pap_departed (slug, held) VALUES ('bewaard', 1)", []);
    assert_eq!(t.get("/ap/users/opgeheven").await.status, 410);
    assert_eq!(t.get("/.well-known/webfinger?resource=acct:opgeheven@test.example").await.status, 410);
    assert_eq!(t.get("/ap/users/bewaard").await.status, 404);
    assert_eq!(t.get("/.well-known/webfinger?resource=acct:bewaard@test.example").await.status, 404);

    // Opgeheven account met ap_keys behoudt nog zijn publicKey op GET / tot Delete weg is.
    t.exec("INSERT INTO ap_keys (slug, public_pem, private_pem) VALUES ('opgeheven', 'PUB', 'PRIV')", []);
    let r = t.get_with("/ap/users/opgeheven", &[AP]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["publicKey"]["publicKeyPem"], "PUB");
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(t.get("/ap/users/opgeheven/outbox").await.status, 410);
}
