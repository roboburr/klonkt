//! Uitgaande ActivityPub-acties, reacties, blokkades, migratie en extra routes
//! (stap 5, ronde 4): `follow`, `follow-qr.png`, `door`, `migration`, `moves`,
//! `webfinger_resolve`, `follow_actor`, `unfollow_actor`, `retract_follow_request`,
//! `remove_follower`, `block_target`, `unblock`, `deliver_create`/`update`/`delete`,
//! `deliver_actor_update`, `deliver_reply`/`outbox_delete`, `send_interaction`,
//! `send_report`, `move_account`, `get_thread`, `get_chain`, `resolve_remote_note`.

mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt;
use klonkt::ap::actor_id;
use klonkt::ap::blocklist::{BlockOutcome, block_target, list_blocks, unblock};
use klonkt::ap::following::{
    FollowOutcome, follow_actor, list_sent_follow_requests, remove_follower, retract_follow_request, unfollow_actor,
    webfinger_resolve,
};
use klonkt::ap::migration::{record_migrated, record_move};
use klonkt::ap::publish::{
    ReplyOutcome, ReplyParent, deliver_actor_update, deliver_create, deliver_delete, deliver_outbox_delete, deliver_reply,
    deliver_update, get_chain, get_thread, move_account, resolve_remote_note, send_interaction, send_report,
};
use klonkt::ap::reactions::{BoostedNote, boosted_count, get_reaction, set_reaction};
use klonkt::AppState;
use rsa::RsaPrivateKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::sha2::{Digest, Sha256};
use rusqlite::params;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tower::ServiceExt;

#[derive(Clone)]
struct Hit {
    body: Value,
}

struct Peer {
    base: String,
    host: String,
    pub_pem: String,
    _priv_pem: String,
    hits: Arc<Mutex<Vec<Hit>>>,
    aka_new_alice: Arc<Mutex<Vec<String>>>,
}

impl Peer {
    fn actor(&self, name: &str) -> String {
        format!("{}/users/{name}", self.base)
    }
}

async fn start_peer() -> Arc<Peer> {
    let key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = format!("127.0.0.1:{port}");
    let base = format!("http://{host}");
    let peer = Arc::new(Peer {
        base,
        host,
        pub_pem: key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap(),
        _priv_pem: key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        hits: Arc::new(Mutex::new(Vec::new())),
        aka_new_alice: Arc::new(Mutex::new(Vec::new())),
    });
    let st = peer.clone();
    let app = Router::new()
        .route(
            "/.well-known/webfinger",
            get(
                move |State(p): State<Arc<Peer>>, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    let res_q = q.get("resource").cloned().unwrap_or_default();
                    let acct = res_q.strip_prefix("acct:").unwrap_or(&res_q);
                    let user = acct.split('@').next().unwrap_or("");
                    if matches!(user, "alice" | "bob" | "carol" | "blocked" | "newalice") {
                        let href = p.actor(user);
                        return (
                            StatusCode::OK,
                            [("content-type", "application/jrd+json")],
                            json!({
                                "subject": format!("acct:{user}@{}", p.host),
                                "links": [{ "rel": "self", "type": "application/activity+json", "href": href }],
                            })
                            .to_string(),
                        )
                            .into_response();
                    }
                    StatusCode::NOT_FOUND.into_response()
                },
            ),
        )
        .route(
            "/users/{name}",
            get(move |State(p): State<Arc<Peer>>, Path(name): Path<String>| async move {
                let id = p.actor(&name);
                let mut doc = json!({
                    "@context": ["https://www.w3.org/ns/activitystreams", "https://w3id.org/security/v1"],
                    "id": id,
                    "type": "Person",
                    "preferredUsername": name,
                    "name": format!("Peer {name}"),
                    "url": format!("{}/@{name}", p.base),
                    "inbox": format!("{id}/inbox"),
                    "endpoints": { "sharedInbox": format!("{}/inbox", p.base) },
                    "publicKey": { "id": format!("{id}#main-key"), "owner": id, "publicKeyPem": p.pub_pem },
                });
                if name == "newalice" {
                    let aka = p.aka_new_alice.lock().unwrap().clone();
                    if !aka.is_empty() {
                        doc["alsoKnownAs"] = json!(aka);
                    }
                }
                (StatusCode::OK, [("content-type", "application/activity+json")], doc.to_string()).into_response()
            }),
        )
        .route(
            "/notes/parent",
            get(move |State(p): State<Arc<Peer>>| async move {
                (
                    StatusCode::OK,
                    [("content-type", "application/activity+json")],
                    json!({
                        "id": format!("{}/notes/parent", p.base),
                        "type": "Note",
                        "attributedTo": p.actor("alice"),
                        "to": ["https://www.w3.org/ns/activitystreams#Public"],
                        "content": "<p>Ouderbericht</p>",
                        "published": "2026-06-01T10:00:00Z",
                        "replies": format!("{}/notes/parent/replies", p.base),
                    })
                    .to_string(),
                )
                    .into_response()
            }),
        )
        .route(
            "/notes/parent/replies",
            get(
                move |State(p): State<Arc<Peer>>, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    let page = q.get("page").map(String::as_str);
                    let doc = if page == Some("2") {
                        json!({
                            "type": "OrderedCollectionPage",
                            "orderedItems": [
                                {
                                    "id": format!("{}/notes/child", p.base),
                                    "type": "Note",
                                    "attributedTo": p.actor("bob"),
                                    "inReplyTo": format!("{}/notes/parent", p.base),
                                    "content": "<p>Kindreactie</p>",
                                    "published": "2026-06-01T10:05:00Z",
                                },
                                {
                                    "id": format!("{}/notes/blocked-reply", p.base),
                                    "type": "Note",
                                    "attributedTo": p.actor("blocked"),
                                    "inReplyTo": format!("{}/notes/parent", p.base),
                                    "content": "<p>Geblokkeerd</p>",
                                    "published": "2026-06-01T10:06:00Z",
                                }
                            ]
                        })
                    } else {
                        json!({
                            "id": format!("{}/notes/parent/replies", p.base),
                            "type": "OrderedCollection",
                            "first": {
                                "type": "OrderedCollectionPage",
                                "orderedItems": [],
                                "next": format!("{}/notes/parent/replies?page=2", p.base),
                            }
                        })
                    };
                    (StatusCode::OK, [("content-type", "application/activity+json")], doc.to_string()).into_response()
                },
            ),
        )
        .route(
            "/notes/child",
            get(move |State(p): State<Arc<Peer>>| async move {
                (
                    StatusCode::OK,
                    [("content-type", "application/activity+json")],
                    json!({
                        "id": format!("{}/notes/child", p.base),
                        "type": "Note",
                        "attributedTo": p.actor("bob"),
                        "inReplyTo": format!("{}/notes/parent", p.base),
                        "to": ["https://www.w3.org/ns/activitystreams#Public"],
                        "content": "<p>Kindreactie</p>",
                        "published": "2026-06-01T10:05:00Z",
                    })
                    .to_string(),
                )
                    .into_response()
            }),
        )
        .route(
            "/{*path}",
            post(
                move |State(p): State<Arc<Peer>>, Path(_path): Path<String>, _hdrs: HeaderMap, body: Bytes| async move {
                    let parsed = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                    p.hits.lock().unwrap().push(Hit { body: parsed });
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

fn setup(env: &[(&str, &str)]) -> (common::TestApp, AppState) {
    let mut all = vec![("PUBLIC_BASE_URL", "http://klonkt.test")];
    all.extend_from_slice(env);
    let t = common::TestApp::new(&all);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    t.exec("UPDATE sites SET is_public = 1, approve_followers = 0 WHERE slug = 'kid'", []);
    let st = AppState::new(t.cfg.clone(), t.db.clone());
    (t, st)
}

#[tokio::test]
async fn routes_follow_qr_door_migration_en_moves() {
    let (t, _) = setup(&[]);
    let r = t.get("/ap/users/kid/follow").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Follow kid"));
    assert!(r.body.contains("share:social/follow/AP/@kid@klonkt.test"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=3600"));

    let qr = t.get("/ap/users/kid/follow-qr.png").await;
    assert_eq!(qr.status, 200);
    assert_eq!(qr.header("content-type"), Some("image/png"));
    assert_eq!(&qr.bytes[..8], b"\x89PNG\r\n\x1a\n");

    let t_pap = common::TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("KLONKT_MODE", "pap")]);
    t_pap.user("u1", "god");
    t_pap.site("s1", "kid", true, "2026-01-01 00:00:00");
    assert_eq!(t_pap.get("/ap/users/kid/follow").await.status, 404);
    assert_eq!(t_pap.get("/ap/users/kid/follow-qr.png").await.status, 404);

    // Door route: gesloten -> 404; geopend op gedeelde AppState -> 200.
    assert_eq!(t.get("/ap/users/kid/door").await.status, 404);
    let (_db2, file2) = (t.db.clone(), &t);
    let _ = file2;
    let st = AppState::new(t.cfg.clone(), t.db.clone());
    st.doors.set_own(
        "kid",
        json!({"id":"http://klonkt.test/ap/users/kid/door","type":"shaer:Door","shaer:open":true}).to_string(),
        1_700_000_000_000,
    );
    let app = klonkt::app(st);
    let req = Request::builder().uri("/ap/users/kid/door").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers().get("cache-control").and_then(|v| v.to_str().ok()), Some("no-store"));
    let dbody = res.into_body().collect().await.unwrap().to_bytes();
    let dj: Value = serde_json::from_slice(&dbody).unwrap();
    assert_eq!(dj["shaer:open"], true);

    // Migration + moves: publiek ziet alleen is_public=1; bearer ziet alles + private, no-store.
    {
        let conn = t.db.conn().unwrap();
        assert!(record_migrated(&conn, "kid", "https://oud/n/pub", "http://klonkt.test/ap/notes/1", "https://oud/u/kid", true));
        assert!(record_migrated(&conn, "kid", "https://oud/n/priv", "http://klonkt.test/ap/notes/2", "https://oud/u/kid", false));
        assert!(record_move(
            &conn,
            "kid",
            "https://oud/u/kid#move-1",
            "https://oud/u/kid",
            "http://klonkt.test/ap/users/kid",
            &json!({"published":"2026-06-01T00:00:00Z"}),
            Some(&json!({"id":"https://oud/u/kid","type":"Person"})),
        ));
    }
    let mig_root = t.get("/ap/users/kid/migration").await;
    assert_eq!(mig_root.status, 200);
    let mrj = mig_root.json();
    assert_eq!(mrj["totalItems"], 1);
    assert_eq!(mrj["migrationComplete"], true);
    assert_eq!(mrj["moves"], "http://klonkt.test/ap/users/kid/moves");

    let mig_pub = t.get("/ap/users/kid/migration?page=1").await;
    assert_eq!(mig_pub.status, 200);
    let mj = mig_pub.json();
    assert_eq!(mj["totalItems"], 1);
    assert_eq!(mj["orderedItems"][0]["origin"], "https://oud/n/pub");

    let tok = "eigenaar-migratie-token";
    let h = URL_SAFE_NO_PAD.encode(Sha256::digest(tok.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?, 'c1', 'u1', 'kid', 'read write')",
        params![h],
    );
    let mig_own = t.get_with("/ap/users/kid/migration?page=1", &[("authorization", &format!("Bearer {tok}"))]).await;
    assert_eq!(mig_own.status, 200);
    assert_eq!(mig_own.header("cache-control"), Some("private, no-store"));
    assert_eq!(mig_own.json()["totalItems"], 2);

    let mv = t.get("/ap/users/kid/moves").await;
    assert_eq!(mv.status, 200);
    let mvj = mv.json();
    assert_eq!(mvj["totalItems"], 1);
    assert_eq!(mvj["orderedItems"][0]["actor"]["id"], "https://oud/u/kid");
}

#[tokio::test]
async fn volgen_ontvolgen_webfinger_en_blokkades() {
    let peer = start_peer().await;
    let (t, st) = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let base = "http://klonkt.test";

    let resolved = webfinger_resolve(&st.cfg, &format!("@alice@{}", peer.host)).await;
    assert_eq!(resolved.as_deref(), Some(peer.actor("alice").as_str()));

    let res = follow_actor(&st, base, "kid", &format!("@alice@{}", peer.host), false, false).await;
    let fid = match res {
        FollowOutcome::Ok { follow_id, actor, pending, .. } => {
            assert_eq!(actor, peer.actor("alice"));
            assert!(pending);
            follow_id
        }
        other => panic!("verwachtte FollowOutcome::Ok, kreeg {other:?}"),
    };
    assert_eq!(list_sent_follow_requests(&t.db.conn().unwrap(), false, "kid").len(), 1);
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Follow"));

    retract_follow_request(&st, base, "kid", &peer.actor("alice"), &fid).await.unwrap();
    assert_eq!(list_sent_follow_requests(&t.db.conn().unwrap(), false, "kid").len(), 0);
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Undo"));

    // Volg en ontvolg nu op directe URL + check remove_follower Reject(Follow).
    peer.hits.lock().unwrap().clear();
    let _ = follow_actor(&st, base, "kid", &peer.actor("alice"), false, false).await;
    unfollow_actor(&st, base, "kid", &peer.actor("alice")).await;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Undo"));

    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, inbox, created_at) VALUES ('kid', ?, ?, CURRENT_TIMESTAMP)",
        params![peer.actor("carol"), format!("{}/inbox", peer.actor("carol"))],
    );
    let f_id: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT id FROM ap_followers WHERE slug = 'kid' AND actor_uri = ?", [peer.actor("carol")], |r| r.get(0))
        .unwrap();
    assert!(remove_follower(&st, base, "kid", f_id));
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Reject"));

    // Actor-blokkade en domeinblokkade.
    peer.hits.lock().unwrap().clear();
    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, inbox) VALUES ('kid', ?, ?), ('kid', 'https://spam.example/u/x', 'https://spam.example/i'), ('kid', 'https://keep.example/u/y', 'https://keep.example/i')",
        params![peer.actor("bob"), format!("{}/inbox", peer.actor("bob"))],
    );
    let out = block_target(&st, base, "kid", &format!("@bob@{}", peer.host)).await;
    assert_eq!(out, BlockOutcome::Ok { label: format!("@bob@{}", peer.host) });
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Block"));
    unblock(&st, base, "kid", &peer.actor("bob")).await;
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Undo" && h.body["object"]["type"] == "Block"));

    let _ = block_target(&st, base, "kid", "spam.example").await;
    let keep_cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM ap_followers WHERE slug = 'kid'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(keep_cnt, 1, "domeinblokkade laat andere domeinen staan");
    assert_eq!(list_blocks(&t.db.conn().unwrap(), "kid").len(), 1);
}

#[tokio::test]
async fn outbox_publicatie_reacties_reply_en_verhuizing() {
    let peer = start_peer().await;
    let (t, st) = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let base = "http://klonkt.test";
    let alice = peer.actor("alice");

    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, inbox, shared_inbox) VALUES ('kid', ?, ?, ?)",
        params![alice, format!("{alice}/inbox"), format!("{}/inbox", peer.base)],
    );
    t.exec(
        "INSERT INTO posts (id, site_id, slug, author_id, type, title, content, status, ap_visibility, created_at)
         VALUES ('p1', 's1', 'post-1', 'u1', 'note', 'Titel', '<p>Hoi #muziek</p>', 'published', 'public', CURRENT_TIMESTAMP),
                ('p2', 's1', 'post-2', 'u1', 'note', 'DM', '<p>Prive</p>', 'published', 'direct', CURRENT_TIMESTAMP)",
        [],
    );

    deliver_create(&st, base, "kid", "p1").await;
    deliver_create(&st, base, "kid", "p2").await;
    deliver_update(&st, base, "kid", "p1").await;
    deliver_actor_update(&st, base, "kid").await;
    deliver_delete(&st, base, "kid", "p1").await;

    let types: Vec<String> = peer
        .hits
        .lock()
        .unwrap()
        .iter()
        .filter_map(|h| h.body.get("type").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert!(types.contains(&"Create".to_owned()));
    assert!(types.iter().any(|x| x == "Update"));
    assert!(types.contains(&"Delete".to_owned()));
    assert!(!peer.hits.lock().unwrap().iter().any(|h| h.body["object"]["id"] == "http://klonkt.test/ap/notes/p2"));

    // Reacties + Announce + Undo met identiek id.
    peer.hits.lock().unwrap().clear();
    let note_uri = format!("{}/notes/parent", peer.base);
    set_reaction(
        &t.db.conn().unwrap(),
        "kid",
        &note_uri,
        "boost",
        true,
        Some(&note_uri),
        Some(&BoostedNote {
            object_uri: note_uri.clone(),
            actor_uri: alice.clone(),
            actor_name: "Alice".into(),
            actor_handle: "@alice@peer".into(),
            content: "<p>Ouderbericht</p>".into(),
            visibility: Some("public".into()),
            ..Default::default()
        }),
    );
    assert_eq!(boosted_count(&t.db.conn().unwrap(), "kid"), 1);
    assert!(get_reaction(&t.db.conn().unwrap(), "kid", &note_uri).boosted);

    let _ = send_interaction(&st, base, "kid", "boost", &note_uri, Some(&alice)).await.unwrap();
    let _ = send_interaction(&st, base, "kid", "unboost", &note_uri, Some(&alice)).await.unwrap();
    let hits = peer.hits.lock().unwrap().clone();
    let ann_id = hits.iter().find(|h| h.body["type"] == "Announce").unwrap().body["id"].clone();
    let undo_obj_id = hits.iter().find(|h| h.body["type"] == "Undo").unwrap().body["object"]["id"].clone();
    assert_eq!(ann_id, undo_obj_id, "Undo(Announce) draagt exact het originele activity-id");

    // Report Flag + deliverReply + dedup + deliverOutboxDelete.
    send_report(&st, base, "kid", None, Some(&alice), "<p>Spam</p>").await.unwrap();
    assert!(peer.hits.lock().unwrap().iter().any(|h| h.body["type"] == "Flag"));

    let parent = ReplyParent {
        object_uri: note_uri.clone(),
        actor_uri: alice.clone(),
        actor_handle: format!("@alice@{}", peer.host),
        actor_url: Some(alice.clone()),
        thread_inboxes: vec![],
    };
    let outbox_id = match deliver_reply(&st, base, "kid", "p1", Some("post-1"), &parent, "Mooi!", None, Some("nl"), &[], None, None, None).await {
        ReplyOutcome::Sent { id, delivered, .. } => {
            assert!(delivered >= 1);
            id
        }
        other => panic!("verwachtte Sent, kreeg {other:?}"),
    };
    assert!(matches!(
        deliver_reply(&st, base, "kid", "p1", Some("post-1"), &parent, "Mooi!", None, Some("nl"), &[], None, None, None).await,
        ReplyOutcome::Duplicate { .. }
    ));
    assert!(deliver_outbox_delete(&st, base, "kid", &outbox_id).await);

    // MoveAccount: weigert zonder backreference, slaagt met backreference en vergrendelt acties.
    let new_alice = peer.actor("newalice");
    assert_eq!(move_account(&st, base, "kid", &new_alice).await.unwrap_err().0, "no_backreference");
    peer.aka_new_alice.lock().unwrap().push(actor_id(base, "kid"));
    let (target_id, cnt) = move_account(&st, base, "kid", &new_alice).await.unwrap();
    assert_eq!(target_id, new_alice);
    assert_eq!(cnt, 1);
    assert!(matches!(
        follow_actor(&st, base, "kid", &alice, false, false).await,
        FollowOutcome::Error { error: "moved", .. }
    ));
}

#[tokio::test]
async fn draad_en_keten_en_note_resolutie() {
    let peer = start_peer().await;
    let (t, st) = setup(&[("AP_ALLOW_HOSTS", &peer.host)]);
    let base = "http://klonkt.test";
    t.exec(
        "INSERT INTO ap_blocks (slug, kind, target) VALUES ('kid', 'actor', ?)",
        params![peer.actor("blocked")],
    );

    let (notes, found, status) = get_thread(&st, base, "kid", &format!("{}/notes/parent", peer.base)).await;
    assert!(found);
    assert_eq!(status, 200);
    assert_eq!(notes.len(), 1, "geblokkeerde reply gefilterd, kindreactie via first->next gevonden");
    assert_eq!(notes[0]["id"], format!("{}/notes/child", peer.base));

    let (chain, c_found, _) = get_chain(&st, base, "kid", &format!("{}/notes/child", peer.base), 10).await;
    assert!(c_found);
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0]["id"], format!("{}/notes/parent", peer.base));
    assert_eq!(chain[1]["id"], format!("{}/notes/child", peer.base));

    let res = resolve_remote_note(&st, base, &format!("{}/notes/child", peer.base), Some("kid"))
        .await
        .unwrap();
    assert_eq!(res["actor_uri"], peer.actor("bob"));
    assert_eq!(res["threadInboxes"][0], format!("{}/inbox", peer.base));
}
