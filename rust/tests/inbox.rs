//! Binnenkomende ActivityPub-inbox (`ap/inbox.rs` + `routes/inbox.rs`):
//! HTTP-handtekeningpoort, blokkades, rate-limit, Follow/Undo/Accept/Reject
//! (ook Funkwhale & bibliotheek), Create/Update/Like/Announce/Delete/Flag,
//! peilingen, doorgestuurde antwoorden, Move + guardianship, en loopback.

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use rsa::RsaPrivateKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rusqlite::params;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use url::Url;

use common::TestApp;
use klonkt::ap::actor_id;
use klonkt::ap::delivery::deliver;
use klonkt::ap::transport::signed_post_headers;

#[derive(Clone)]
struct InboxHit {
    body: Value,
    has_sig: bool,
}

struct FakePeer {
    base: String,
    host: String,
    priv_pem: String,
    pub_pem: String,
    hits: Arc<Mutex<Vec<InboxHit>>>,
    note_fetches: Arc<Mutex<HashMap<String, usize>>>,
    notes: Arc<Mutex<HashMap<String, (u16, Value)>>>,
    aka_map: Arc<Mutex<HashMap<String, Vec<String>>>>,
    key_fetches: AtomicUsize,
}

impl FakePeer {
    fn actor_uri(&self, name: &str) -> String {
        format!("{}/users/{name}", self.base)
    }

    fn key_id(&self, name: &str) -> String {
        format!("{}#main-key", self.actor_uri(name))
    }

    fn sign_post(&self, actor_name: &str, target_url: &str, body_val: &Value) -> (Vec<(String, String)>, String) {
        let raw = klonkt::js::stringify(body_val);
        let url = Url::parse(target_url).unwrap();
        let mut hdrs = signed_post_headers(&self.key_id(actor_name), &self.priv_pem, &url, raw.as_bytes()).unwrap();
        hdrs.push(("host".into(), url.host_str().unwrap().to_owned()));
        (hdrs, raw)
    }
}

async fn start_peer() -> Arc<FakePeer> {
    let key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = format!("127.0.0.1:{port}");
    let base = format!("http://{host}");
    let peer = Arc::new(FakePeer {
        base,
        host,
        priv_pem: key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        pub_pem: key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap(),
        hits: Arc::new(Mutex::new(Vec::new())),
        note_fetches: Arc::new(Mutex::new(HashMap::new())),
        notes: Arc::new(Mutex::new(HashMap::new())),
        aka_map: Arc::new(Mutex::new(HashMap::new())),
        key_fetches: AtomicUsize::new(0),
    });
    let st = peer.clone();
    let app = Router::new()
        .route(
            "/users/{name}",
            get(move |State(p): State<Arc<FakePeer>>, Path(name): Path<String>| async move {
                p.key_fetches.fetch_add(1, Ordering::Relaxed);
                let id = p.actor_uri(&name);
                let mut doc = json!({
                    "@context": ["https://www.w3.org/ns/activitystreams", "https://w3id.org/security/v1"],
                    "id": id,
                    "type": "Person",
                    "preferredUsername": name,
                    "name": format!("Remote {name}"),
                    "inbox": format!("{id}/inbox"),
                    "endpoints": { "sharedInbox": format!("{}/inbox", p.base) },
                    "publicKey": {
                        "id": format!("{id}#main-key"),
                        "owner": id,
                        "publicKeyPem": p.pub_pem,
                    }
                });
                if let Some(aka) = p.aka_map.lock().unwrap().get(&name).cloned() {
                    doc["alsoKnownAs"] = json!(aka);
                }
                (StatusCode::OK, [("content-type", "application/activity+json")], doc.to_string()).into_response()
            }),
        )
        .route(
            "/notes/{id}",
            get(move |State(p): State<Arc<FakePeer>>, Path(id): Path<String>| async move {
                *p.note_fetches.lock().unwrap().entry(id.clone()).or_insert(0) += 1;
                if let Some((code, doc)) = p.notes.lock().unwrap().get(&id).cloned() {
                    let st = StatusCode::from_u16(code).unwrap_or(StatusCode::OK);
                    return (st, [("content-type", "application/activity+json")], doc.to_string()).into_response();
                }
                (StatusCode::NOT_FOUND, "not found").into_response()
            }),
        )
        .route(
            "/{*path}",
            post(
                move |State(p): State<Arc<FakePeer>>, Path(_path): Path<String>, headers: HeaderMap, body: Bytes| async move {
                    let parsed = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                    p.hits.lock().unwrap().push(InboxHit {
                        body: parsed,
                        has_sig: headers.contains_key("signature"),
                    });
                    (StatusCode::ACCEPTED, "").into_response()
                },
            ),
        )
        .with_state(st);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    peer
}

fn setup(env: &[(&str, &str)]) -> TestApp {
    let mut all: Vec<(&str, &str)> = vec![("PUBLIC_BASE_URL", "http://klonkt.test")];
    all.extend_from_slice(env);
    let t = TestApp::new(&all);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    t.exec("UPDATE sites SET is_public = 1, approve_followers = 0 WHERE slug = 'kid'", []);
    t
}

async fn send_inbox(t: &TestApp, path: &str, hdrs: &[(String, String)], raw: &str) -> common::TestResponse {
    let borrowed: Vec<(&str, &str)> = hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    t.send("POST", path, &borrowed, raw).await
}

async fn wait_hit<F: Fn(&InboxHit) -> bool>(peer: &FakePeer, pred: F) -> Option<InboxHit> {
    for _ in 0..40 {
        if let Some(h) = peer.hits.lock().unwrap().iter().find(|h| pred(h)).cloned() {
            return Some(h);
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    None
}

#[tokio::test]
async fn poort_en_handtekening_en_rate_limit() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);

    // Ongetekend -> 401 + inbox-limiet (120, niet overschreven door ap_gate 300).
    let act = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{}/act/1", peer.base),
        "type": "Create",
        "actor": peer.actor_uri("alice"),
        "object": { "id": format!("{}/n/1", peer.base), "type": "Note", "content": "<p>hi</p>" }
    });
    let r = t
        .send(
            "POST",
            "/ap/users/kid/inbox",
            &[("content-type", "application/activity+json"), ("host", "klonkt.test")],
            &act.to_string(),
        )
        .await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("ratelimit-limit"), Some("120"));

    // Kapotte JSON bij AP content-type -> 400.
    let r = t
        .send(
            "POST",
            "/ap/inbox",
            &[("content-type", "application/activity+json"), ("host", "klonkt.test")],
            "{kapot",
        )
        .await;
    assert_eq!(r.status, 400);

    // Getekend maar digest/body verknoeid -> 401.
    let (hdrs, _) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &act);
    let r = send_inbox(&t, "/ap/users/kid/inbox", &hdrs, "{\"type\":\"Delete\"}").await;
    assert_eq!(r.status, 401);

    // Geblokkeerde afzender -> ongetekend stil 202 zonder key fetch en zonder volger.
    let fetches_before = peer.key_fetches.load(Ordering::Relaxed);
    t.exec(
        "INSERT INTO ap_blocks (slug, kind, target) VALUES ('kid', 'actor', ?)",
        params![peer.actor_uri("evil")],
    );
    let evil_act = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{}/act/evil", peer.base),
        "type": "Follow",
        "actor": peer.actor_uri("evil"),
        "object": "http://klonkt.test/ap/users/kid"
    });
    let r = t
        .send(
            "POST",
            "/ap/users/kid/inbox",
            &[("content-type", "application/activity+json"), ("host", "klonkt.test")],
            &evil_act.to_string(),
        )
        .await;
    assert_eq!(r.status, 202);
    assert_eq!(peer.key_fetches.load(Ordering::Relaxed), fetches_before, "geblokkeerde actor haalt geen sleutel op");

    // PAP geschorste gebruiker -> 404.
    let t_pap = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("KLONKT_MODE", "pap")]);
    t_pap.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status, pap_suspended_at) VALUES ('u2','u2','u2@t','x','user','suspended',CURRENT_TIMESTAMP)",
        [],
    );
    t_pap.exec(
        "INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s2','geschorst','G','u2',1)",
        [],
    );
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/geschorst/inbox", &act);
    let r = send_inbox(&t_pap, "/ap/users/geschorst/inbox", &hdrs, &raw).await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn volgen_ontvolgen_bibliotheek_en_funkwhale_accept() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let alice = peer.actor_uri("alice");

    // Follow op /ap/users/kid -> ap_followers + ondertekende Accept terug.
    let follow = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#follow-1"),
        "type": "Follow",
        "actor": alice,
        "object": "http://klonkt.test/ap/users/kid",
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &follow);
    let r = send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await;
    assert_eq!(r.status, 202);
    let fol_cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_followers WHERE slug = 'kid' AND actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(fol_cnt, 1);
    let acc = wait_hit(&peer, |h| h.body.get("type").and_then(Value::as_str) == Some("Accept"))
        .await
        .expect("Accept bezorgd");
    assert_eq!(acc.body["object"]["id"], follow["id"]);
    assert!(acc.has_sig);

    // Follow op /ap/users/kid/library -> ap_library_followers + Accept, Undo haalt hem weg.
    peer.hits.lock().unwrap().clear();
    let lib_follow = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#follow-lib"),
        "type": "Follow",
        "actor": alice,
        "object": "http://klonkt.test/ap/users/kid/library",
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &lib_follow);
    let r = send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await;
    assert_eq!(r.status, 202);
    let lib_cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_library_followers WHERE slug = 'kid' AND actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(lib_cnt, 1);
    assert!(wait_hit(&peer, |h| h.body["type"] == "Accept").await.is_some());

    let undo_lib = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#undo-lib"),
        "type": "Undo",
        "actor": alice,
        "object": lib_follow,
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &undo_lib);
    assert_eq!(send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await.status, 202);
    let lib_after: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_library_followers WHERE slug = 'kid' AND actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(lib_after, 0);

    // Funkwhale Accept op /ap/inbox met een door de peer verzonnen Follow-id in onze namespace.
    let ons_follow_id = "http://klonkt.test/ap/users/kid#follow-999-abc";
    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, follow_id, status, auto_boost, created_at)
         VALUES ('kid', ?, '@alice@peer', 'Alice', ?, ?, 'pending', 0, CURRENT_TIMESTAMP)",
        params![alice, format!("{alice}/inbox"), ons_follow_id],
    );
    let fw_accept = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#accept-fw"),
        "type": "Accept",
        "actor": alice,
        "object": {
            "id": "http://klonkt.test/ap/users/kid#follows/19fd8b00-8f66-4362-b233-542eadfa40fc",
            "type": "Follow",
            "actor": "http://klonkt.test/ap/users/kid",
            "object": alice,
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &fw_accept);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let st_after: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT status FROM ap_following WHERE slug = 'kid' AND actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(st_after, "accepted", "terugval op (site, actor) moet Funkwhale-Accept openzetten");

    // Andere actor mag onze ap_following niet goedkeuren of weigeren.
    let bob = peer.actor_uri("bob");
    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, follow_id, status, auto_boost, created_at)
         VALUES ('kid', ?, '@bob@peer', 'Bob', ?, 'http://klonkt.test/ap/users/kid#follow-888', 'pending', 0, CURRENT_TIMESTAMP)",
        params![bob, format!("{bob}/inbox")],
    );
    let bad_accept = json!({
        "type": "Accept",
        "actor": alice,
        "object": { "id": "http://klonkt.test/ap/users/kid#follow-888", "type": "Follow", "actor": "http://klonkt.test/ap/users/kid", "object": bob }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &bad_accept);
    let _ = send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await;
    let bob_st: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT status FROM ap_following WHERE slug = 'kid' AND actor_uri = ?", [&bob], |r| r.get(0))
        .unwrap();
    assert_eq!(bob_st, "pending");

    // Reject verwijdert de openstaande ap_following-rij.
    let rej = json!({
        "type": "Reject",
        "actor": bob,
        "object": "http://klonkt.test/ap/users/kid#follow-888",
    });
    let (hdrs, raw) = peer.sign_post("bob", "http://klonkt.test/ap/users/kid/inbox", &rej);
    let _ = send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await;
    let bob_cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_following WHERE slug = 'kid' AND actor_uri = ?", [&bob], |r| r.get(0))
        .unwrap();
    assert_eq!(bob_cnt, 0);
}

#[tokio::test]
async fn create_update_like_announce_poll_flag_en_delete() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let alice = peer.actor_uri("alice");

    // Maak dat kid Alice volgt (en Bob ook publiek post -> lokale openbare post + lokale peiling).
    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, status, created_at) VALUES ('kid', ?, '@alice@peer', 'Alice', ?, 'accepted', CURRENT_TIMESTAMP)",
        params![alice, format!("{alice}/inbox")],
    );
    t.exec(
        "INSERT INTO posts (id, site_id, slug, author_id, type, title, content, status, ap_visibility, created_at)
         VALUES ('10', 's1', 'post-pub', 'u1', 'note', 'Publiek', 'Hallo', 'published', 'public', CURRENT_TIMESTAMP)",
        [],
    );
    t.exec(
        "INSERT INTO posts (id, site_id, slug, author_id, type, title, content, status, ap_visibility, created_at)
         VALUES ('11', 's1', 'post-priv', 'u1', 'note', 'Vrienden', 'Geheim', 'published', 'friends', CURRENT_TIMESTAMP)",
        [],
    );
    let poll_json = json!({
        "multiple": false,
        "options": [{"name": "Optie A", "count": 0}, {"name": "Optie B", "count": 0}],
        "closed": false,
    })
    .to_string();
    t.exec(
        "INSERT INTO posts (id, site_id, slug, author_id, type, title, content, status, ap_visibility, poll_json, created_at)
         VALUES ('12', 's1', 'peiling-1', 'u1', 'note', 'Keuze?', 'Kies', 'published', 'public', ?, CURRENT_TIMESTAMP)",
        params![poll_json],
    );

    // 1. Timeline Create(Note) met XSS <script> -> opgeschoond in ap_timeline.
    let note_id = format!("{}/notes/tl-1", peer.base);
    let create_tl = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#c1"),
        "type": "Create",
        "actor": alice,
        "object": {
            "id": note_id,
            "type": "Note",
            "attributedTo": alice,
            "to": ["https://www.w3.org/ns/activitystreams#Public"],
            "content": "<p>Hoi wereld</p><script>alert(1)</script>",
            "published": "2026-10-01T10:00:00Z",
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &create_tl);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let saved_html: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT content FROM ap_timeline WHERE id = ? AND slug = 'kid'", [&note_id], |r| r.get(0))
        .unwrap();
    assert!(saved_html.contains("Hoi wereld"));
    assert!(!saved_html.contains("<script"));

    // 2. Update(Note) -> werkt ap_timeline bij.
    let update_tl = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#u1"),
        "type": "Update",
        "actor": alice,
        "object": {
            "id": note_id,
            "type": "Note",
            "attributedTo": alice,
            "to": ["https://www.w3.org/ns/activitystreams#Public"],
            "content": "<p>Bijgewerkt</p>",
            "updated": "2026-10-01T10:05:00Z",
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &update_tl);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let updated_html: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT content FROM ap_timeline WHERE id = ? AND slug = 'kid'", [&note_id], |r| r.get(0))
        .unwrap();
    assert!(updated_html.contains("Bijgewerkt"));

    // 3. Peilingstem op eigen Question -> poll_votes bijgewerkt, geen losse reply-interactie.
    let vote = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{alice}#vote-1"),
        "type": "Create",
        "actor": alice,
        "object": {
            "id": format!("{}/notes/vote-1", peer.base),
            "type": "Note",
            "attributedTo": alice,
            "name": "Optie A",
            "inReplyTo": "http://klonkt.test/ap/notes/12",
            "to": ["http://klonkt.test/ap/users/kid"],
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/users/kid/inbox", &vote);
    assert_eq!(send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await.status, 202);
    let vote_cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM poll_votes WHERE post_id = 12 AND choice = 'Optie A'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(vote_cnt, 1);

    // 4. Like op publieke post -> opgeslagen; Like op friends-only post -> geweigerd!
    let bob = peer.actor_uri("bob");
    let like_pub = json!({
        "type": "Like",
        "actor": bob,
        "object": "http://klonkt.test/ap/notes/10",
    });
    let (hdrs, raw) = peer.sign_post("bob", "http://klonkt.test/ap/users/kid/inbox", &like_pub);
    assert_eq!(send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await.status, 202);
    let like_priv = json!({
        "type": "Like",
        "actor": bob,
        "object": "http://klonkt.test/ap/notes/11",
    });
    let (hdrs, raw) = peer.sign_post("bob", "http://klonkt.test/ap/users/kid/inbox", &like_priv);
    assert_eq!(send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await.status, 202);
    let pub_likes: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_interactions WHERE post_id = 10 AND kind = 'like'", [], |r| r.get(0))
        .unwrap();
    let priv_likes: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_interactions WHERE post_id = 11 AND kind = 'like'", [], |r| r.get(0))
        .unwrap();
    assert_eq!((pub_likes, priv_likes), (1, 0));

    // 5. Flag -> opgeslagen in ap_reports zonder HTML.
    let flag = json!({
        "type": "Flag",
        "actor": bob,
        "content": "<p>Spam!</p>",
        "object": ["http://klonkt.test/ap/users/kid", "http://klonkt.test/ap/notes/10"],
    });
    let (hdrs, raw) = peer.sign_post("bob", "http://klonkt.test/ap/inbox", &flag);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let rep: (String, String) = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT slug, content FROM ap_reports LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(rep.0, "kid");
    assert_eq!(rep.1, "Spam!");

    // 6. Delete(Note) haalt tijdlijnbericht weg; Delete(Actor) vergeet hele Alice.
    let del_note = json!({ "type": "Delete", "actor": alice, "object": note_id });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &del_note);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let left: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_timeline WHERE id = ?", [&note_id], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);

    let del_actor = json!({ "type": "Delete", "actor": alice, "object": alice });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &del_actor);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let alice_left: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_following WHERE actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(alice_left, 0, "Delete(Actor) vergeet de actor overal");
}

#[tokio::test]
async fn doorgestuurde_antwoorden_en_budget() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let alice = peer.actor_uri("alice");
    let carol = peer.actor_uri("carol");
    t.exec(
        "INSERT INTO posts (id, site_id, slug, author_id, type, title, content, status, ap_visibility, created_at)
         VALUES ('20', 's1', 'p20', 'u1', 'note', 'Draadje', 'Tekst', 'published', 'public', CURRENT_TIMESTAMP)",
        [],
    );

    // Carol zette op haar server een publiek antwoord op onze post 20; Alice stuurt Carols Create door, getekend door Alice.
    let fwd_note_id = format!("{}/notes/ghost-1", peer.base);
    peer.notes.lock().unwrap().insert(
        "ghost-1".into(),
        (
            200,
            json!({
                "id": fwd_note_id,
                "type": "Note",
                "attributedTo": carol,
                "inReplyTo": "http://klonkt.test/ap/notes/20",
                "to": ["https://www.w3.org/ns/activitystreams#Public"],
                "content": "<p>Spookantwoord</p>",
            }),
        ),
    );
    let fwd = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{carol}#fwd-1"),
        "type": "Create",
        "actor": carol,
        "object": {
            "id": fwd_note_id,
            "type": "Note",
            "attributedTo": carol,
            "inReplyTo": "http://klonkt.test/ap/notes/20",
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &fwd);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);
    let intr: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT actor_uri FROM ap_interactions WHERE post_id = 20 AND object_uri = ?", [&fwd_note_id], |r| r.get(0))
        .unwrap();
    assert_eq!(intr, carol);

    // 404 -> 401 (niet geverifieerd) en cachet mislukking voor (obj, actor): tweede poging haalt niet opnieuw op.
    let bad_note_id = format!("{}/notes/missing-1", peer.base);
    let fwd_bad = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{carol}#fwd-bad"),
        "type": "Create",
        "actor": carol,
        "object": {
            "id": bad_note_id,
            "type": "Note",
            "attributedTo": carol,
            "inReplyTo": "http://klonkt.test/ap/notes/20",
        }
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &fwd_bad);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 401);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 401);
    assert_eq!(peer.note_fetches.lock().unwrap().get("missing-1").copied().unwrap_or(0), 1);

    // Budget van 30/min per (signer, object): na 30 is de 31e op.
    let budget = klonkt::ap::inbox::InboxState::default();
    let now = jiff::Timestamp::now().as_millisecond();
    for _ in 0..30 {
        assert!(budget.deref_budget_left(&alice, "https://x/obj", now));
    }
    assert!(!budget.deref_budget_left(&alice, "https://x/obj", now));
}

#[tokio::test]
async fn move_werkt_guardianship_en_relaties_bij() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let old_alice = peer.actor_uri("alice");
    let new_alice = peer.actor_uri("newalice");
    peer.aka_map.lock().unwrap().insert("newalice".into(), vec![old_alice.clone()]);

    t.exec(
        "INSERT INTO ap_following (slug, actor_uri, handle, name, inbox, status, created_at)
         VALUES ('kid', ?, '@alice@peer', 'Alice', ?, 'accepted', CURRENT_TIMESTAMP)",
        params![old_alice, format!("{old_alice}/inbox")],
    );
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES ('kid', 'ward', ?, 'accepted')",
        params![old_alice],
    );

    let mv = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{old_alice}#move-1"),
        "type": "Move",
        "actor": old_alice,
        "object": old_alice,
        "target": new_alice,
    });
    let (hdrs, raw) = peer.sign_post("alice", "http://klonkt.test/ap/inbox", &mv);
    assert_eq!(send_inbox(&t, "/ap/inbox", &hdrs, &raw).await.status, 202);

    let guard_uri: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT other_uri FROM ap_guardianships WHERE slug = 'kid' AND role = 'ward'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(guard_uri, new_alice);
    let fol_new: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_following WHERE slug = 'kid' AND actor_uri = ?", [&new_alice], |r| r.get(0))
        .unwrap();
    assert_eq!(fol_new, 1);
    assert!(wait_hit(&peer, |h| h.body["type"] == "Follow" && h.body["object"] == new_alice).await.is_some());
}

#[tokio::test]
async fn loopback_en_gated_follow_tussen_voogd_en_pupil() {
    let peer = start_peer().await;
    let t = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    t.site("s2", "voogd", false, "2026-01-02 00:00:00");
    t.exec("UPDATE sites SET is_public = 1, approve_followers = 0 WHERE slug = 'voogd'", []);

    let state = klonkt::AppState::new(t.cfg.clone(), t.db.clone());
    let base = "http://klonkt.test";
    let kid_uri = actor_id(base, "kid");
    let voogd_uri = actor_id(base, "voogd");

    // Loopback Follow direct van voogd -> kid zonder enig HTTP-verzoek naar buiten.
    let (_, voogd_pem) = klonkt::ap::actor::get_or_create_keys(&t.db.conn().unwrap(), "voogd").unwrap();
    let loopback_follow = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{voogd_uri}#follow-lb"),
        "type": "Follow",
        "actor": voogd_uri,
        "object": kid_uri,
    });
    let st = deliver(&state, &format!("{kid_uri}/inbox"), &loopback_follow, &format!("{voogd_uri}#main-key"), &voogd_pem)
        .await
        .unwrap();
    assert_eq!(st, 202);
    let lb_fol: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_followers WHERE slug = 'kid' AND actor_uri = ?", [&voogd_uri], |r| r.get(0))
        .unwrap();
    assert_eq!(lb_fol, 1, "loopback moet zonder HTTP door handle_inbox lopen");

    // Nu voogdij instellen: voogd bewaakt kid; vreemde Alice volgt kid -> gated review naar voogd via loopback!
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES ('kid', 'ward', ?, 'accepted')",
        params![voogd_uri],
    );
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status) VALUES ('voogd', 'guardian', ?, 'accepted')",
        params![kid_uri],
    );
    let alice = peer.actor_uri("alice");
    let follow_id = format!("{alice}#follow-gated");
    let gated_follow = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": follow_id,
        "type": "Follow",
        "actor": alice,
        "object": kid_uri,
    });
    let (hdrs, raw) = peer.sign_post("alice", &format!("{kid_uri}/inbox"), &gated_follow);
    assert_eq!(send_inbox(&t, "/ap/users/kid/inbox", &hdrs, &raw).await.status, 202);

    // Wachtrij bij pupil; lokale voogd ziet hem direct zonder Offer-kopie in ap_follow_reviews.
    let pend_id: String = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT id FROM ap_pending_follows WHERE ward_slug = 'kid' AND follower_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(pend_id, follow_id, "gated Follow staat open in ap_pending_follows");

    // Voogd stuurt Accept terug naar pupil -> Accept(Follow) gaat naar Alice en ap_followers krijgt Alice.
    let voogd_acc = json!({
        "@context": "https://www.w3.org/ns/activitystreams",
        "id": format!("{voogd_uri}#approve-1"),
        "type": "Accept",
        "actor": voogd_uri,
        "to": [&kid_uri],
        "shaer:followApproval": true,
        "object": follow_id,
    });
    let st = deliver(&state, &format!("{kid_uri}/inbox"), &voogd_acc, &format!("{voogd_uri}#main-key"), &voogd_pem)
        .await
        .unwrap();
    assert_eq!(st, 202);
    let alice_acc: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_followers WHERE slug = 'kid' AND actor_uri = ?", [&alice], |r| r.get(0))
        .unwrap();
    assert_eq!(alice_acc, 1, "na voogd-Accept is Alice volger");
    assert!(wait_hit(&peer, |h| h.body["type"] == "Accept" && h.body["object"]["id"] == follow_id).await.is_some());
}
