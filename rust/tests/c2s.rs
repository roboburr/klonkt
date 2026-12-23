//! C2S- en AP-routes (`POST /outbox`, `GET /inbox`, `/conversations`,
//! `/messages`, `/liked`, `/blocked`, `/follow-requests`, `/sent-follow-requests`,
//! `/queues/*`, `/log`, `/card`, `/thread`, `/object`, `/chain`,
//! `POST /actors/refresh`, `POST|DELETE /identityProofs`, `PUT|DELETE /door`,
//! `GET|PUT /openDoors`, `POST /uploadMedia`).

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{TestApp, enc};
use klonkt::identity_proof;
use rusqlite::params;
use serde_json::{Map, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";

fn setup(env: &[(&str, &str)]) -> TestApp {
    let mut all = vec![("PUBLIC_BASE_URL", BASE)];
    all.extend_from_slice(env);
    let t = TestApp::new(&all);
    t.user("u1", "god");
    t.site("s1", "kind", true, "2026-01-01T00:00:00Z");
    t.site("s2", "ander", false, "2026-01-02T00:00:00Z");
    t
}

fn add_token(t: &TestApp, raw: &str, client: &str, user: &str, site: &str, scope: &str) -> String {
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, client, user, site, scope],
    );
    format!("Bearer {raw}")
}

#[tokio::test]
async fn c2s_outbox_create_update_delete_en_scopes() {
    let t = setup(&[]);
    let rw = add_token(&t, "token-rw-kind-00000000001", "shaer", "u1", "kind", "read write");
    let ro = add_token(&t, "token-ro-kind-00000000001", "shaer", "u1", "kind", "read");
    let wrong = add_token(&t, "token-rw-ander-0000000001", "shaer", "u1", "ander", "read write");

    // Read-only scope geeft FEP-c180 403.
    let c180 = t
        .send(
            "POST",
            "/ap/users/kind/outbox",
            &[("authorization", &ro), ("content-type", "application/activity+json")],
            &json!({ "type": "Note", "content": "<p>mag niet</p>", "to": ["https://www.w3.org/ns/activitystreams#Public"] }).to_string(),
        )
        .await;
    assert_eq!(c180.status, 403);
    assert_eq!(c180.json()["type"], "https://w3id.org/fep/c180#client-not-authorized");

    // Verkeerde site geeft wrong_site.
    let ws = t
        .send(
            "POST",
            "/ap/users/kind/outbox",
            &[("authorization", &wrong), ("content-type", "application/activity+json")],
            &json!({ "type": "Note", "content": "<p>mis</p>", "to": [] }).to_string(),
        )
        .await;
    assert_eq!(ws.status, 403);
    assert_eq!(ws.json()["error"], "wrong_site");

    // Create publieke Note.
    let created = t
        .send(
            "POST",
            "/ap/users/kind/outbox",
            &[("authorization", &rw), ("content-type", "application/activity+json")],
            &json!({
                "type": "Note",
                "content": "<p>Hallo vanuit C2S!</p>",
                "to": ["https://www.w3.org/ns/activitystreams#Public"],
                "cc": ["https://test.example/ap/users/kind/followers"],
            })
            .to_string(),
        )
        .await;
    assert_eq!(created.status, 201, "{}", created.body);
    let note_uri = created.json()["url"].as_str().unwrap().to_owned();
    assert_eq!(created.header("location"), Some(note_uri.as_str()));

    // Outbox toont de aangemaakte post.
    let outbox = t.get_with("/ap/users/kind/outbox", &[("authorization", &rw)]).await.json();
    assert_eq!(outbox["totalItems"], 1);
    assert_eq!(outbox["orderedItems"][0]["object"]["id"], note_uri);

    // Update Note.
    let updated = t
        .send(
            "POST",
            "/ap/users/kind/outbox",
            &[("authorization", &rw), ("content-type", "application/activity+json")],
            &json!({
                "type": "Update",
                "object": { "id": note_uri, "type": "Note", "content": "<p>Bijgewerkt!</p>" },
            })
            .to_string(),
        )
        .await;
    assert_eq!(updated.status, 200, "{}", updated.body);

    // Delete Note.
    let deleted = t
        .send(
            "POST",
            "/ap/users/kind/outbox",
            &[("authorization", &rw), ("content-type", "application/activity+json")],
            &json!({ "type": "Delete", "object": note_uri }).to_string(),
        )
        .await;
    assert_eq!(deleted.status, 202, "{}", deleted.body);
    let after = t.get_with("/ap/users/kind/outbox", &[("authorization", &rw)]).await.json();
    assert_eq!(after["totalItems"], 0);
}

#[tokio::test]
async fn inbox_wortel_paginering_random_en_changes() {
    let t = setup(&[]);
    let rw = add_token(&t, "token-inbox-000000000001", "shaer", "u1", "kind", "read write");
    for i in 0..5 {
        t.exec(
            "INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, published) VALUES (?, 'kind', 'https://elders/u/til', 'Til', '@til@elders', ?, ?)",
            params![format!("https://elders/n/{i}"), format!("<p>post {i}</p>"), format!("2026-10-01T12:0{i}:00Z")],
        );
    }

    let root = t.get_with("/ap/users/kind/inbox", &[("authorization", &rw)]).await;
    assert_eq!(root.status, 200);
    let rj = root.json();
    assert_eq!(rj["type"], "OrderedCollection");
    assert_eq!(rj["orderedItems"].as_array().unwrap().len(), 5);
    let cursor = rj["shaer:cursor"].as_str().unwrap().to_owned();
    let etag = root.header("etag").unwrap().to_owned();

    // If-None-Match geeft 304.
    let not_mod = t
        .get_with("/ap/users/kind/inbox", &[("authorization", &rw), ("if-none-match", &etag)])
        .await;
    assert_eq!(not_mod.status, 304);

    // Nieuwe post en verwijdering via ?changes=1.
    t.exec(
        "INSERT INTO ap_timeline (id, slug, author_uri, author_name, author_handle, content, published) VALUES ('https://elders/n/nieuw', 'kind', 'https://elders/u/til', 'Til', '@til@elders', '<p>vers</p>', '2026-10-01T13:00:00Z')",
        [],
    );
    t.exec("DELETE FROM ap_timeline WHERE id = 'https://elders/n/0'", []);

    let delta = t
        .get_with(&format!("/ap/users/kind/inbox?changes=1&since={}", enc(&cursor)), &[("authorization", &rw)])
        .await;
    assert_eq!(delta.status, 200);
    let dj = delta.json();
    assert_eq!(dj["type"], "OrderedCollectionPage");
    let items = dj["orderedItems"].as_array().unwrap();
    assert!(items.iter().any(|x| x["type"] == "Create" && x["object"]["id"] == "https://elders/n/nieuw"));
    assert!(items.iter().any(|x| x["type"] == "Delete" && x["object"]["id"] == "https://elders/n/0" && x["object"]["type"] == "Tombstone"));

    // ?random=1 geeft een OrderedCollectionPage.
    let rnd = t.get_with("/ap/users/kind/inbox?random=1&limit=2", &[("authorization", &rw)]).await;
    assert_eq!(rnd.status, 200);
    assert_eq!(rnd.json()["type"], "OrderedCollectionPage");
    assert_eq!(rnd.json()["orderedItems"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn gesprekken_berichten_likes_en_blokkades() {
    let t = setup(&[]);
    let rw = add_token(&t, "token-conv-0000000000001", "shaer", "u1", "kind", "read write");
    let oma = "https://elders/u/oma";
    t.exec(
        "INSERT INTO ap_mentions (slug, object_uri, actor_uri, actor_name, content, published) VALUES ('kind', 'https://elders/m/1', ?, 'Oma', '<p>hoi</p>', '2026-10-02T10:00:00Z')",
        params![oma],
    );
    t.exec("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('kind', 'https://elders/m/1', 'like')", []);
    t.exec("INSERT INTO ap_blocks (slug, target, kind, label) VALUES ('kind', 'spam.example', 'domain', 'spam.example')", []);

    let convs = t.get_with("/ap/users/kind/conversations", &[("authorization", &rw)]).await.json();
    assert_eq!(convs["totalItems"], 1);
    assert_eq!(convs["orderedItems"][0]["object"]["shaer:liked"], true);
    assert_eq!(convs["orderedItems"][0]["object"]["shaer:unread"], 1);

    let msgs = t
        .get_with(&format!("/ap/users/kind/messages?with={}", enc(oma)), &[("authorization", &rw)])
        .await;
    assert_eq!(msgs.status, 200);
    assert_eq!(msgs.json()["orderedItems"].as_array().unwrap().len(), 1);

    assert_eq!(t.get_with("/ap/users/kind/messages", &[("authorization", &rw)]).await.status, 400);
    assert_eq!(t.get_with("/ap/users/kind/messages?with=nonsens", &[("authorization", &rw)]).await.status, 400);

    let liked = t.get_with("/ap/users/kind/liked", &[("authorization", &rw)]).await.json();
    assert_eq!(liked["orderedItems"][0]["object"]["id"], "https://elders/m/1");

    // /blocked toont alleen actor-blokkades, geen domeinblokkades.
    t.exec("INSERT INTO ap_blocks (slug, target, kind, label) VALUES ('kind', 'https://elders/u/boos', 'actor', 'https://elders/u/boos')", []);
    let blocked = t.get_with("/ap/users/kind/blocked", &[("authorization", &rw)]).await.json();
    assert_eq!(blocked["totalItems"], 1);
    assert_eq!(blocked["orderedItems"], json!(["https://elders/u/boos"]));
}

#[tokio::test]
async fn queues_follow_requests_en_refresh_en_gated_routes() {
    let t = setup(&[]);
    let rw = add_token(&t, "token-q-0000000000000001", "shaer", "u1", "kind", "read write");
    let ro = add_token(&t, "token-q-ro-0000000000001", "shaer", "u1", "kind", "read");

    for path in [
        "/ap/users/kind/follow-requests",
        "/ap/users/kind/sent-follow-requests",
        "/ap/users/kind/queues/offers",
        "/ap/users/kind/queues/follows",
        "/ap/users/kind/queues/outgoing-follows",
        "/ap/users/kind/queues/wards",
        "/ap/users/kind/queues/guardians",
        "/ap/users/kind/queues/help",
        "/ap/users/kind/log",
    ] {
        assert_eq!(t.get(path).await.status, 403, "{path} zonder bearer");
        let ok = t.get_with(path, &[("authorization", &rw)]).await;
        assert_eq!(ok.status, 200, "{path}: {}", ok.body);
        assert_eq!(ok.json()["type"], "OrderedCollection");
    }

    assert_eq!(t.get("/ap/users/kind/thread?object=https://203.0.113.1/n/1").await.status, 403);
    assert_eq!(t.get_with("/ap/users/kind/thread?object=http://onveilig/n", &[("authorization", &rw)]).await.status, 400);
    assert_eq!(t.get("/ap/users/kind/object?uri=https://203.0.113.1/n/1").await.status, 403);
    assert_eq!(t.get("/ap/users/kind/chain?object=https://203.0.113.1/n/1").await.status, 403);
    assert_eq!(t.get("/ap/users/kind/card?url=https://203.0.113.1/").await.status, 403);

    assert_eq!(
        t.send("POST", "/ap/users/kind/actors/refresh", &[("content-type", "application/json")], r#"{"actors":[]}"#)
            .await
            .status,
        401
    );
    let ref_ok = t
        .send(
            "POST",
            "/ap/users/kind/actors/refresh",
            &[("authorization", &ro), ("content-type", "application/json")],
            r#"{"actors":["http://elders/u/x","https://elders/u/onbekend"]}"#,
        )
        .await;
    assert_eq!(ref_ok.status, 202);
    assert_eq!(ref_ok.json(), json!({ "requested": 0, "skipped": 2 }));
}

#[tokio::test]
async fn identity_proofs_door_open_doors_en_upload_media() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-media-{}", std::process::id()));
    let dir_s = dir.to_string_lossy().into_owned();
    let t = setup(&[("REPLY_MEDIA_PATH", &dir_s)]);
    let c2s = add_token(&t, "token-c2s-00000000000001", "shaer", "u1", "kind", "c2s");
    let door_tok = add_token(&t, "token-door-0000000000001", "playtime", "u1", "kind", "write:door");
    let door_rw = add_token(&t, "token-door-rw-0000000001", "playtime", "u1", "kind", "read write:door");
    let other_door = add_token(&t, "token-door-0000000000002", "other-app", "u1", "kind", "write:door");

    let seed = [7u8; 32];
    let pk = identity_proof::public_key_from_seed(&seed);
    let did = identity_proof::did_key_from_public_key(&pk);
    let actor = format!("{BASE}/ap/users/kind");
    let mut opts = Map::new();
    opts.insert("created".into(), json!("2026-11-15T12:00:00Z"));
    opts.insert("verificationMethod".into(), json!(did));
    opts.insert("proofPurpose".into(), json!("assertionMethod"));
    let mut stmt_map = Map::new();
    stmt_map.insert("@context".into(), json!(identity_proof::STATEMENT_CONTEXT));
    stmt_map.insert("type".into(), json!("VerifiableIdentityStatement"));
    stmt_map.insert("subject".into(), json!(did));
    stmt_map.insert("alsoKnownAs".into(), json!(actor));
    let stmt = identity_proof::sign_eddsa_jcs_2022(&stmt_map, &seed, opts);

    let add_proof = t
        .send(
            "POST",
            "/ap/users/kind/identityProofs",
            &[("authorization", &door_tok), ("content-type", "application/json")],
            &stmt.to_string(),
        )
        .await;
    assert_eq!(add_proof.status, 201, "{}", add_proof.body);

    // Andere write:door-app mag het bewijs niet verwijderen.
    let forbid_del = t
        .send("DELETE", &format!("/ap/users/kind/identityProofs?subject={}", enc(&did)), &[("authorization", &other_door)], "")
        .await;
    assert_eq!(forbid_del.status, 403);

    // Deur zetten, lezen, verwijderen.
    let mut door_opts = Map::new();
    door_opts.insert("created".into(), json!("2026-11-15T12:05:00Z"));
    door_opts.insert("verificationMethod".into(), json!(did));
    door_opts.insert("proofPurpose".into(), json!("assertionMethod"));
    let mut door_map = Map::new();
    door_map.insert("@context".into(), json!(["https://www.w3.org/ns/activitystreams"]));
    door_map.insert("id".into(), json!(format!("{actor}/door")));
    door_map.insert("type".into(), json!("shaer:Door"));
    door_map.insert("attributedTo".into(), json!(actor));
    door_map.insert("shaer:doorId".into(), json!("abcd"));
    let door_doc = identity_proof::sign_eddsa_jcs_2022(&door_map, &seed, door_opts);

    let d_put = t
        .send("PUT", "/ap/users/kind/door", &[("authorization", &door_tok), ("content-type", "application/activity+json")], &door_doc.to_string())
        .await;
    assert_eq!(d_put.status, 201, "{}", d_put.body);
    assert_eq!(t.get("/ap/users/kind/door").await.status, 200);
    assert_eq!(t.send("DELETE", "/ap/users/kind/door", &[("authorization", &door_tok)], "").await.status, 204);
    assert_eq!(t.get("/ap/users/kind/door").await.status, 404);

    // Eigen app kan identity proof ook verwijderen.
    let del_proof = t
        .send("DELETE", &format!("/ap/users/kind/identityProofs?subject={}", enc(&did)), &[("authorization", &door_tok)], "")
        .await;
    assert_eq!(del_proof.status, 204);

    // openDoors lezen (vereist read) en aanzetten (write:door).
    let od0 = t.get_with("/ap/users/kind/openDoors", &[("authorization", &door_rw)]).await;
    assert_eq!(od0.status, 200);
    assert_eq!(od0.json()["shaer:followDoors"], false);
    let od1 = t
        .send(
            "PUT",
            "/ap/users/kind/openDoors",
            &[("authorization", &door_tok), ("content-type", "application/json")],
            r#"{"shaer:followDoors":true}"#,
        )
        .await;
    assert_eq!(od1.status, 200, "{}", od1.body);
    assert_eq!(od1.json()["shaer:followDoors"], true);

    // uploadMedia multipart upload. Een echte PNG: wat niet te lezen is wordt
    // niet bewaard (shaer-5la3).
    let boundary = "----KlonktTestBoundary7MA4YWxkTrZu0gW";
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==")
        .unwrap();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"foto.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(&png);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let ct = format!("multipart/form-data; boundary={boundary}");
    let mut req = axum::http::Request::builder()
        .method("POST")
        .uri("/ap/users/kind/uploadMedia")
        .header("authorization", &c2s)
        .header("content-type", &ct)
        .body(axum::body::Body::from(body))
        .unwrap();
    req.extensions_mut().insert(axum::extract::ConnectInfo("203.0.113.9:40000".parse::<std::net::SocketAddr>().unwrap()));
    let up = t.request(req).await;
    assert_eq!(up.status, 201, "{}", up.body);
    let uj = up.json();
    assert_eq!(uj["mediaType"], "image/png");
    let rel = uj["url"].as_str().unwrap().strip_prefix("/media/reply-media/").unwrap();
    assert!(dir.join(rel).exists());
    let _ = std::fs::remove_dir_all(&dir);
}
