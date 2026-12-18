//! Transport en ondertekend ActivityPub-lezen (stap 5, ronde 1):
//! HTTP Signatures (RSA-SHA256), de sleutelcache, SSRF-bescherming,
//! 401-authorized-fetch terugval, en de poorten op notes, replies, outbox
//! en muziekcollecties tegen een lokale nep-server op 127.0.0.1.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rsa::RsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer};
use rusqlite::params;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use common::TestApp;
use klonkt::ap::transport::{http_date_now, safe_fetch};

struct FakePeer {
    base: String,
    host: String,
    priv_pem: String,
    pub_pem: String,
    fetches: AtomicUsize,
    redirect_seen_sig: AtomicUsize,
}

async fn start_fake_peer(redirect_to: Option<String>) -> Arc<FakePeer> {
    let k1 = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let host = format!("127.0.0.1:{}", addr.port());
    let base = format!("http://{host}");
    let peer = Arc::new(FakePeer {
        base: base.clone(),
        host,
        priv_pem: k1.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        pub_pem: k1.to_public_key().to_public_key_pem(LineEnding::LF).unwrap(),
        fetches: AtomicUsize::new(0),
        redirect_seen_sig: AtomicUsize::new(0),
    });

    let redirect_target = redirect_to;
    let state = peer.clone();
    let app = Router::new()
        .route(
            "/users/{name}",
            get(
                move |State(p): State<Arc<FakePeer>>, Path(name): Path<String>, headers: HeaderMap| async move {
                    p.fetches.fetch_add(1, Ordering::SeqCst);
                    if name == "prive" && !headers.contains_key("signature") {
                        return (StatusCode::UNAUTHORIZED, "need signature").into_response();
                    }
                    let id = format!("{}/users/{name}", p.base);
                    let doc = json!({
                        "@context": "https://www.w3.org/ns/activitystreams",
                        "id": id,
                        "type": "Person",
                        "preferredUsername": name,
                        "publicKey": {
                            "id": format!("{id}#main-key"),
                            "owner": id,
                            "publicKeyPem": &p.pub_pem,
                        }
                    });
                    (
                        StatusCode::OK,
                        [("content-type", "application/activity+json")],
                        serde_json::to_string(&doc).unwrap(),
                    )
                        .into_response()
                },
            ),
        )
        .route(
            "/redir",
            get(move |headers: HeaderMap| async move {
                if headers.contains_key("signature") {
                    // Alleen bij cross-origin redirect wordt het gestript; op de tweede server mag geen signature aankomen.
                }
                let loc = redirect_target.as_deref().unwrap_or("/");
                (StatusCode::FOUND, [("location", loc)]).into_response()
            }),
        )
        .route(
            "/landing",
            get(|State(p): State<Arc<FakePeer>>, headers: HeaderMap| async move {
                if headers.contains_key("signature") || headers.contains_key("authorization") {
                    p.redirect_seen_sig.fetch_add(1, Ordering::SeqCst);
                }
                (StatusCode::OK, "ok").into_response()
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    peer
}

fn sign_get(key_id: &str, priv_pem: &str, target: &str, host: &str, date: &str) -> Vec<(String, String)> {
    use rsa::pkcs8::DecodePrivateKey;
    let key = RsaPrivateKey::from_pkcs8_pem(priv_pem).unwrap();
    let signer = SigningKey::<Sha256>::new(key);
    let msg = format!("(request-target): get {target}\nhost: {host}\ndate: {date}");
    let sig = STANDARD.encode(signer.sign(msg.as_bytes()).to_bytes());
    let header = format!(
        "keyId=\"{key_id}\",algorithm=\"rsa-sha256\",headers=\"(request-target) host date\",signature=\"{sig}\""
    );
    vec![("date".into(), date.into()), ("signature".into(), header)]
}

async fn fetch_as(t: &TestApp, actor: &str, pem: &str, path: &str, date: &str) -> common::TestResponse {
    let kid = format!("{actor}#main-key");
    let hs = sign_get(&kid, pem, path, "klonkt.test", date);
    let mut all = vec![("host", "klonkt.test"), ("accept", "application/activity+json")];
    for (k, v) in &hs {
        all.push((k.as_str(), v.as_str()));
    }
    t.get_with(path, &all).await
}

#[tokio::test]
async fn ondertekend_lezen_van_note_replies_outbox_en_muziek() {
    let peer = start_fake_peer(None).await;
    let t = TestApp::new(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("AP_ALLOW_HOSTS", &peer.host),
    ]);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    let moved_actor = format!("{}/users/verhuisd", peer.base);
    t.exec("UPDATE sites SET moved_to = ? WHERE id = 's1'", params![moved_actor]);

    let volger = format!("{}/users/volger", peer.base);
    let geblokt = format!("{}/users/geblokt", peer.base);
    let prive = format!("{}/users/prive", peer.base);
    let vreemde = format!("{}/users/vreemde", peer.base);
    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, created_at) VALUES ('kid', ?, CURRENT_TIMESTAMP), ('kid', ?, CURRENT_TIMESTAMP)",
        params![volger, prive],
    );
    t.exec(
        "INSERT INTO ap_blocks (slug, target, kind, label, created_at) VALUES ('kid', ?, 'actor', ?, CURRENT_TIMESTAMP)",
        params![geblokt, geblokt],
    );
    // Openbare en niet-openbare posts, antwoorden en muziek.
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, fan_only, ap_visibility, status, published_at) VALUES
         ('n-pub', 's1', 'u1', 'pub', 'Openbaar', 'Tekst openbaar', 0, 'public', 'published', '2026-03-01 10:00:00'),
         ('n-fans', 's1', 'u1', 'fans', 'Vrienden', 'Alleen vrienden', 1, 'public', 'published', '2026-03-02 10:00:00'),
         ('n-direct', 's1', 'u1', 'direct', 'Direct', '[[track:t-open]] Geheime tekst', 1, 'direct', 'published', '2026-03-03 10:00:00')",
        [],
    );
    t.exec(
        "INSERT INTO media (id, site_id, filename, storage_path, mime_type, size) VALUES
         ('m1', 's1', 'o.mp3', 'audio/o.mp3', 'audio/mpeg', 10),
         ('m2', 's1', 'd.mp3', 'audio/d.mp3', 'audio/mpeg', 10)",
        [],
    );
    t.exec(
        "INSERT INTO audio_tracks (id, site_id, media_id, title, fedi_open) VALUES
         ('t-open', 's1', 'm1', 'Open Track', 1),
         ('t-dicht', 's1', 'm2', 'Dichte Track', 0)",
        [],
    );
    t.exec("INSERT INTO playlists (id, site_id, title) VALUES ('pl-1', 's1', 'Plaat')", []);
    t.exec("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES ('pl-1', 't-dicht', 1)", []);

    t.exec(
        "INSERT INTO ap_outbox (id, site_slug, post_id, in_reply_to, content, visibility, to_actor, to_actors, created_at) VALUES
         ('o-friends', 'kid', 'n-pub', 'http://klonkt.test/ap/notes/n-pub', '<p>Vriendenantwoord</p>', 'friends', NULL, NULL, '2026-03-04 10:00:00'),
         ('o-dm', 'kid', 'n-pub', '', '<p>Privebericht</p>', 'direct', ?, ?, '2026-03-05 10:00:00')",
        params![volger, serde_json::to_string(&vec![&volger]).unwrap()],
    );

    let now = http_date_now();
    // 1. Friends-only note: onbetekend en vreemde 404, volger 200, geblokkeerde 404.
    assert_eq!(t.get_with("/ap/notes/n-fans", &[("host", "klonkt.test"), ("accept", "application/activity+json")]).await.status, 404);
    assert_eq!(fetch_as(&t, &vreemde, &peer.priv_pem, "/ap/notes/n-fans", &now).await.status, 404);
    assert_eq!(fetch_as(&t, &geblokt, &peer.priv_pem, "/ap/notes/n-fans", &now).await.status, 404);
    assert_eq!(fetch_as(&t, &volger, &peer.priv_pem, "/ap/notes/n-fans", &now).await.status, 200);
    // Tweede verzoek als volger gebruikt de sleutelcache (geen extra fetch naar nep-server).
    let fetches_na_volger = peer.fetches.load(Ordering::SeqCst);
    assert_eq!(fetch_as(&t, &volger, &peer.priv_pem, "/ap/notes/n-fans", &now).await.status, 200);
    assert_eq!(peer.fetches.load(Ordering::SeqCst), fetches_na_volger);

    // Geblokkeerde krijgt ook 404 op een openbare note; verlopen Date faalt.
    assert_eq!(fetch_as(&t, &geblokt, &peer.priv_pem, "/ap/notes/n-pub", &now).await.status, 404);
    assert_eq!(fetch_as(&t, &volger, &peer.priv_pem, "/ap/notes/n-fans", "Thu, 01 Jan 1970 00:00:00 GMT").await.status, 404);

    // 401 authorized fetch op /users/prive -> tweede poging ondertekent als kid!
    assert_eq!(fetch_as(&t, &prive, &peer.priv_pem, "/ap/notes/n-fans", &now).await.status, 200);

    // 2. DM in ap_outbox: alleen ontvanger.
    assert_eq!(fetch_as(&t, &vreemde, &peer.priv_pem, "/ap/notes/o-dm", &now).await.status, 404);
    assert_eq!(fetch_as(&t, &volger, &peer.priv_pem, "/ap/notes/o-dm", &now).await.status, 200);

    // 3. Replies: friends-antwoord zichtbaar voor volger (private, no-store), verborgen voor geblokkeerde.
    let rep_volger = fetch_as(&t, &volger, &peer.priv_pem, "/ap/notes/n-pub/replies", &now).await;
    assert_eq!(rep_volger.status, 200);
    assert_eq!(rep_volger.header("cache-control"), Some("private, no-store"));
    assert!(rep_volger.body.contains("o-friends"));
    let rep_geblokt = fetch_as(&t, &geblokt, &peer.priv_pem, "/ap/notes/n-pub/replies", &now).await;
    assert!(!rep_geblokt.body.contains("o-friends"));

    // 4. Outbox: geblokkeerde krijgt lege collectie, volger krijgt n-fans + o-dm, verhuisde instantie krijgt n-direct rauw.
    let ob_blok = fetch_as(&t, &geblokt, &peer.priv_pem, "/ap/users/kid/outbox", &now).await.json();
    assert_eq!(ob_blok["totalItems"], 0);
    assert_eq!(ob_blok["orderedItems"].as_array().unwrap().len(), 0);

    let ob_volger = fetch_as(&t, &volger, &peer.priv_pem, "/ap/users/kid/outbox", &now).await.json();
    let ob_txt = ob_volger.to_string();
    assert!(ob_txt.contains("Alleen vrienden"));
    assert!(ob_txt.contains("Privebericht"));
    assert!(!ob_txt.contains("Geheime tekst"));

    let ob_move = fetch_as(&t, &moved_actor, &peer.priv_pem, "/ap/users/kid/outbox", &now).await.json();
    let move_txt = ob_move.to_string();
    assert!(move_txt.contains("Geheime tekst"));
    assert!(move_txt.contains("[[track:t-open]]"), "verhuisbestemming krijgt rauwe shortcode (FEP-1580)");

    // 5. Muziekcollecties: alleen verhuisbestemming ziet gesloten tracks (FEP-1580).
    let tr_volger = fetch_as(&t, &volger, &peer.priv_pem, "/ap/users/kid/tracks", &now).await.json();
    assert!(!tr_volger.to_string().contains("Dichte Track"));
    let tr_move = fetch_as(&t, &moved_actor, &peer.priv_pem, "/ap/users/kid/tracks", &now).await.json();
    assert!(tr_move.to_string().contains("Dichte Track"));

    let pl_move = fetch_as(&t, &moved_actor, &peer.priv_pem, "/ap/users/kid/playlists/pl-1", &now).await.json();
    assert!(pl_move.to_string().contains("Dichte Track"));
    let _ = Value::Null;
}

#[tokio::test]
async fn ssrf_en_cross_origin_redirect_bescherming() {
    let dest = start_fake_peer(None).await;
    let src = start_fake_peer(Some(format!("{}/landing", dest.base))).await;

    // Zonder AP_ALLOW_HOSTS wordt loopback direct geweigerd.
    let cfg_strict = common::config(&[]);
    let err = safe_fetch(&cfg_strict, axum::http::Method::GET, &format!("{}/landing", dest.base), vec![], None).await.unwrap_err();
    assert!(err.starts_with("ssrf-"), "{err}");

    // Met beide hosts in AP_ALLOW_HOSTS volgt safe_fetch de cross-origin redirect,
    // maar stript Signature en Authorization vóór de tweede hop!
    let allow = format!("{},{}", src.host, dest.host);
    let cfg_allow = common::config(&[("AP_ALLOW_HOSTS", &allow)]);
    let headers = vec![
        ("signature".into(), "sig=1".into()),
        ("authorization".into(), "Bearer geheim".into()),
        ("accept".into(), "application/activity+json".into()),
    ];
    let res = safe_fetch(&cfg_allow, axum::http::Method::GET, &format!("{}/redir", src.base), headers, None).await.unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(dest.redirect_seen_sig.load(Ordering::SeqCst), 0);
}
