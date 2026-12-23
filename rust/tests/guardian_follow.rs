//! Een guardian ziet hoe een volgverzoek ervoor staat (shaer-rfp1), en zijn
//! antwoord doet iets, langs elke weg (shaer-hyak): de app (C2S), de web-PWA
//! en het antwoord van een guardian op een andere server, in beide richtingen.
//! Naar `test/guardian-follow-queues.test.js` en
//! `test/guardian-follow-answers.test.js`.

mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::TestApp;
use klonkt::ap::actor_id;
use klonkt::ap::guardianship::{
    declare_away, follows_collection, follows_decide, follows_get_pending, follows_tally, list_guardians,
    outgoing_follows_collection, wards_collection,
};
use klonkt::ap::inbox::{FollowAnswer, answer_follow_request};
use klonkt::ap::transport::signed_post_headers;
use rsa::RsaPrivateKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use url::Url;

const BASE: &str = "http://klonkt.test";

struct Peer {
    base: String,
    host: String,
    priv_pem: String,
    pub_pem: String,
    hits: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Peer {
    fn actor(&self, name: &str) -> String {
        format!("{}/users/{name}", self.base)
    }
}

async fn start_peer() -> Arc<Peer> {
    let key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let peer = Arc::new(Peer {
        base: format!("http://{host}"),
        host,
        priv_pem: key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        pub_pem: key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap(),
        hits: Arc::new(Mutex::new(Vec::new())),
    });
    let app = Router::new()
        .route(
            "/users/{name}",
            get(|State(p): State<Arc<Peer>>, Path(name): Path<String>| async move {
                let id = p.actor(&name);
                let doc = json!({
                    "@context": ["https://www.w3.org/ns/activitystreams", "https://w3id.org/security/v1"],
                    "id": id, "type": "Person", "preferredUsername": name, "inbox": format!("{id}/inbox"),
                    "publicKey": { "id": format!("{id}#main-key"), "owner": id, "publicKeyPem": p.pub_pem },
                });
                (StatusCode::OK, [("content-type", "application/activity+json")], doc.to_string()).into_response()
            }),
        )
        .route(
            "/{*path}",
            post(|State(p): State<Arc<Peer>>, Path(path): Path<String>, _h: HeaderMap, body: Bytes| async move {
                let v = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                p.hits.lock().unwrap().push((format!("{}/{path}", p.base), v));
                (StatusCode::ACCEPTED, "").into_response()
            }),
        )
        .with_state(peer.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    peer
}

fn hier(slug: &str) -> String {
    actor_id(BASE, slug)
}

fn bearer(t: &TestApp, raw: &str, slug: &str) -> String {
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(raw.as_bytes()));
    t.exec(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?,?,?,?,?)",
        params![hash, "shaer", "u1", slug, "c2s"],
    );
    format!("Bearer {raw}")
}

/// `bewaakt(ward, ...guardians)`: de relaties aan beide kanten, zoals de
/// adoptie ze achterlaat. Een guardian hier krijgt de ward in zijn wachtrij.
fn bewaakt(t: &TestApp, ward: &str, guardians: &[String]) {
    for g in guardians {
        t.exec(
            "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES (?, 'ward', ?, 'accepted', CURRENT_TIMESTAMP)",
            params![ward, g],
        );
        if let Some(gs) = g.strip_prefix(&format!("{BASE}/ap/users/")) {
            t.exec(
                "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, created_at) VALUES (?, 'guardian', ?, ?, 'accepted', CURRENT_TIMESTAMP)",
                params![gs, hier(ward), format!("@{ward}@klonkt.test")],
            );
        }
    }
}

fn inkomend(t: &TestApp, id: &str, ward: &str, wie: &str) {
    t.exec(
        "INSERT INTO ap_pending_follows (id, ward_slug, follower_uri, follower_inbox, follower_handle, activity_json, quorum, status, created_at)
         VALUES (?, ?, ?, ?, '@iemand@elders.test', ?, 'any', 'pending', CURRENT_TIMESTAMP)",
        params![id, ward, wie, format!("{wie}/inbox"), json!({ "id": id, "type": "Follow", "actor": wie, "object": hier(ward) }).to_string()],
    );
}

fn uitgaand(t: &TestApp, id: &str, ward: &str, doel: &str) {
    t.exec(
        "INSERT INTO ap_pending_outgoing_follows (id, ward_slug, target_uri, target_inbox, target_handle, quorum, status, created_at)
         VALUES (?, ?, ?, ?, '@band@elders.test', 'any', 'pending', CURRENT_TIMESTAMP)",
        params![id, ward, doel, format!("{doel}/inbox")],
    );
}

fn setup(peer: &Peer) -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", BASE), ("AP_ALLOW_HOSTS", &peer.host)]);
    t.user("u1", "god");
    for (i, slug) in ["mum", "dad", "vreemde", "kid"].iter().enumerate() {
        t.site(&format!("s{i}"), slug, i == 0, "2026-01-01 00:00:00");
        t.exec("UPDATE sites SET is_public = 1, approve_followers = 0 WHERE slug = ?", [slug]);
    }
    bewaakt(&t, "kid", &[hier("mum"), hier("dad")]);
    t
}

fn item<'a>(coll: &'a Value, id: &str) -> Option<&'a Value> {
    coll["orderedItems"].as_array().unwrap().iter().find(|x| x["id"] == id)
}

fn volgt(t: &TestApp, slug: &str, wie: &str) -> bool {
    t.db.conn()
        .unwrap()
        .query_row("SELECT 1 FROM ap_followers WHERE slug = ? AND actor_uri = ?", params![slug, wie], |_| Ok(()))
        .is_ok()
}

async fn hits_van(peer: &Peer, ty: &str, n: usize) -> Vec<(String, Value)> {
    for _ in 0..80 {
        let h: Vec<_> = peer.hits.lock().unwrap().iter().filter(|(_, v)| v["type"] == ty).cloned().collect();
        if h.len() >= n {
            return h;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    peer.hits.lock().unwrap().iter().filter(|(_, v)| v["type"] == ty).cloned().collect()
}

#[tokio::test]
async fn de_wachtrij_draagt_de_stand_en_de_regel() {
    let peer = start_peer().await;
    let t = setup(&peer);
    let conn = t.db.conn().unwrap();
    let vreemde = peer.actor("vreemde");
    inkomend(&t, "f-lokaal", "kid", &vreemde);

    let lees = |id: &str| item(&follows_collection(&conn, BASE, "q", "mum", &hier("mum")), id).cloned().unwrap();
    let it = lees("f-lokaal");
    assert_eq!(it["shaer:approvals"], 0);
    assert_eq!(it["shaer:guardianCount"], 2, "hier stond niets, en dat werd \"0 of 0\"");
    assert_eq!(it["shaer:threshold"], 1, "dezelfde drempel als het besluit: 1 van 2");
    assert_eq!(it["shaer:myVote"], false);
    assert_eq!(it["shaer:ward"], json!(hier("kid")));
    assert_eq!(it["shaer:wardHandle"], "@kid@klonkt.test");
    let sleutels: Vec<&str> = it.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        sleutels,
        [
            "id", "type", "actor", "object", "shaer:direction", "shaer:ward", "shaer:wardHandle", "shaer:follower",
            "shaer:followerHandle", "shaer:quorum", "shaer:approvals", "shaer:guardianCount", "shaer:threshold",
            "shaer:myVote", "published"
        ],
        "de volgorde van Node"
    );

    // Met drie guardians is een ja nog geen besluit.
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES ('kid', 'ward', ?, 'accepted', CURRENT_TIMESTAMP)",
        params![hier("tante")],
    );
    let alle: Vec<String> = list_guardians(&conn, "kid").into_iter().map(|(u, _)| u).collect();
    assert_eq!(follows_decide(&conn, "f-lokaal", &hier("mum"), "approve", &alle).0, "waiting");
    let it = lees("f-lokaal");
    assert_eq!((it["shaer:approvals"].clone(), it["shaer:guardianCount"].clone(), it["shaer:threshold"].clone()), (json!(1), json!(3), json!(2)));
    assert_eq!(it["shaer:myVote"], true, "anders krijgt wie al stemde de knoppen gewoon weer");
    assert!(!follows_tally(&conn, "f-lokaal", &hier("dad")).1);

    // De kop boven het kind noemt dezelfde regel als het verzoek eronder.
    let wards = wards_collection(&conn, BASE, "w", "mum", &hier("mum"));
    let w = item(&wards, &hier("kid")).unwrap();
    assert_eq!((w["shaer:quorum"].clone(), w["shaer:guardianCount"].clone(), w["shaer:threshold"].clone()), (json!("any"), json!(3), json!(2)));
    let ws: Vec<&str> = w.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(ws, ["id", "shaer:handle", "since", "shaer:quorum", "shaer:guardianCount", "shaer:threshold", "shaer:gates"]);

    // Een ward op een andere server krijgt geen verzonnen regel.
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, created_at) VALUES ('mum', 'guardian', ?, '@neef@elders.test', 'accepted', CURRENT_TIMESTAMP)",
        params![peer.actor("neef")],
    );
    let wards = wards_collection(&conn, BASE, "w", "mum", &hier("mum"));
    let w = item(&wards, &peer.actor("neef")).unwrap();
    for k in ["shaer:quorum", "shaer:guardianCount", "shaer:threshold"] {
        assert!(w.get(k).is_none(), "{k}");
    }

    // Wie leest telt altijd mee, ook als hij als slapend te boek staat.
    t.site("s9", "solo", false, "2026-01-01 00:00:00");
    bewaakt(&t, "solo", &[hier("mum")]);
    declare_away(&conn, "solo", &hier("mum"), jiff::Timestamp::now().as_millisecond() + 7 * 86_400_000);
    let wards = wards_collection(&conn, BASE, "w", "mum", &hier("mum"));
    let w = item(&wards, &hier("solo")).unwrap();
    assert_eq!((w["shaer:guardianCount"].clone(), w["shaer:threshold"].clone()), (json!(1), json!(1)));

    // Wat een kind hier wil volgen staat bij zijn guardian, met het kind als actor.
    uitgaand(&t, "q-1", "kid", &peer.actor("band"));
    let it = item(&outgoing_follows_collection(&conn, BASE, "q", "mum", &hier("mum")), "q-1").cloned().unwrap();
    assert_eq!(it["actor"], json!(hier("kid")), "het KIND is de volger, niet de guardian die leest");
    assert_eq!(it["shaer:target"], json!(peer.actor("band")));
    assert_eq!((it["shaer:guardianCount"].clone(), it["shaer:threshold"].clone(), it["shaer:myVote"].clone()), (json!(3), json!(2), json!(false)));
    let eigen = item(&outgoing_follows_collection(&conn, BASE, "q", "kid", &hier("kid")), "q-1").cloned().unwrap();
    assert_eq!(eigen["actor"], json!(hier("kid")), "en het kind zelf leest hetzelfde");
    assert!(item(&outgoing_follows_collection(&conn, BASE, "q", "vreemde", &hier("vreemde")), "q-1").is_none(), "verder niemand");
}

#[tokio::test]
async fn de_app_keurt_goed_en_weigert_in_beide_richtingen() {
    let peer = start_peer().await;
    let t = setup(&peer);
    let mum = bearer(&t, "token-van-mum-000000000001", "mum");
    let dad = bearer(&t, "token-van-dad-000000000001", "dad");
    let vreemde = bearer(&t, "token-van-vreemde-0000001", "vreemde");
    let kid = bearer(&t, "token-van-kid-000000000001", "kid");
    let antwoord = |wie: String, ty: &'static str, id: &'static str| {
        let t = &t;
        async move {
            t.send(
                "POST",
                &format!("/ap/users/{}/outbox", if wie.contains("mum") { "mum" } else if wie.contains("dad") { "dad" } else if wie.contains("kid") { "kid" } else { "vreemde" }),
                &[("authorization", &wie), ("content-type", "application/activity+json")],
                &json!({ "type": ty, "object": id }).to_string(),
            )
            .await
        }
    };

    let anna = peer.actor("anna");
    inkomend(&t, "in-ja", "kid", &anna);
    let r = antwoord(mum.clone(), "Accept", "in-ja").await;
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({ "ok": true, "id": "in-ja", "url": "in-ja" }));
    assert!(volgt(&t, "kid", &anna));
    let acc = hits_van(&peer, "Accept", 1).await;
    assert_eq!(acc[0].1["actor"], json!(hier("kid")), "van het kind, niet van de guardian");
    assert!(follows_get_pending(&t.db.conn().unwrap(), "in-ja").is_none());

    let boris = peer.actor("boris");
    inkomend(&t, "in-nee", "kid", &boris);
    assert_eq!(antwoord(dad.clone(), "Reject", "in-nee").await.status, 202);
    assert!(!volgt(&t, "kid", &boris));
    assert_eq!(hits_van(&peer, "Reject", 1).await.len(), 1);

    uitgaand(&t, "uit-ja", "kid", &peer.actor("band"));
    assert_eq!(antwoord(mum.clone(), "Accept", "uit-ja").await.status, 202);
    let f = hits_van(&peer, "Follow", 1).await;
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].1["actor"], json!(hier("kid")));
    assert_eq!(f[0].1["object"], json!(peer.actor("band")));

    uitgaand(&t, "uit-nee", "kid", &peer.actor("gokken"));
    let voor = peer.hits.lock().unwrap().len();
    assert_eq!(antwoord(mum.clone(), "Reject", "uit-nee").await.status, 202);
    // Te laat is geen succes: wie nu ja zegt, mag niet denken dat het ja werd.
    let laat = antwoord(dad.clone(), "Accept", "uit-nee").await;
    assert_eq!((laat.status.as_u16(), laat.json()["error"].clone()), (409, json!("already_decided")));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(peer.hits.lock().unwrap().len(), voor, "niemand hoeft te horen dat een kind naar hem vroeg");

    // Wie geen guardian is beslist niet, ook het kind zelf niet.
    inkomend(&t, "in-niet", "kid", &peer.actor("carla"));
    uitgaand(&t, "uit-niet", "kid", &peer.actor("dirk"));
    for wie in [vreemde.clone(), kid.clone()] {
        for id in ["in-niet", "uit-niet"] {
            let r = antwoord(wie.clone(), "Accept", id).await;
            assert_eq!((r.status.as_u16(), r.json()["error"].clone()), (403, json!("not_a_guardian")), "{id}");
        }
    }

    // Een onbekend id valt door naar de adoptie, zoals altijd.
    let r = antwoord(mum.clone(), "Accept", "https://elders.test/iets").await;
    assert_eq!((r.status.as_u16(), r.json()["error"].clone()), (404, json!("no_such_offer")));

    // Een gewone eigenaarspoort wordt hier niet geclaimd.
    inkomend(&t, "eig", "vreemde", &peer.actor("eva"));
    let r = antwoord(vreemde.clone(), "Accept", "eig").await;
    assert_eq!((r.status.as_u16(), r.json()["error"].clone()), (404, json!("no_such_offer")));
    assert!(follows_get_pending(&t.db.conn().unwrap(), "eig").is_some());
}

#[tokio::test]
async fn een_kind_elders_en_een_guardian_elders() {
    let peer = start_peer().await;
    let t = setup(&peer);
    let state = klonkt::AppState::new(t.cfg.clone(), t.db.clone());

    // Een kind elders: het antwoord gaat naar zijn server, en de kaart is weg.
    let neef = peer.actor("neefje");
    for (richting, id) in [("incoming", "rev-in"), ("outgoing", "rev-uit")] {
        t.exec(
            "INSERT INTO ap_follow_reviews (id, guardian_slug, ward_uri, ward_inbox, follower_uri, direction, target_uri, status, created_at)
             VALUES (?, 'mum', ?, ?, ?, ?, ?, 'pending', CURRENT_TIMESTAMP)",
            params![id, neef, format!("{neef}/inbox"), if richting == "outgoing" { neef.clone() } else { peer.actor("anna") }, richting, peer.actor("band")],
        );
        let r = answer_follow_request(&state, BASE, "mum", id, "approve").await;
        assert_eq!(r, Some(FollowAnswer::Outcome("sent")));
        let h = hits_van(&peer, "Accept", 1).await;
        let laatste = h.iter().find(|(_, v)| v["object"]["id"] == id).expect("bezorgd");
        assert_eq!(laatste.0, format!("{neef}/inbox"));
        assert_eq!(laatste.1["shaer:followApproval"], true);
        let over: i64 = t
            .db
            .conn()
            .unwrap()
            .query_row("SELECT count(*) FROM ap_follow_reviews WHERE id = ? AND status = 'pending'", [id], |r| r.get(0))
            .unwrap();
        assert_eq!(over, 0, "en de kaart is weg");
    }

    // Een guardian elders: zijn ja telt, ook op wat een kind wilde volgen.
    let oma = peer.actor("oma");
    t.site("s8", "kid2", false, "2026-01-01 00:00:00");
    bewaakt(&t, "kid2", std::slice::from_ref(&oma));
    inkomend(&t, "s2s-in", "kid2", &peer.actor("fien"));
    uitgaand(&t, "s2s-uit", "kid2", &peer.actor("band2"));
    let stuur = |id: &str, van: &str| {
        let body = json!({
            "@context": "https://www.w3.org/ns/activitystreams",
            "id": format!("{van}#{id}-accept"), "type": "Accept", "actor": van, "to": [hier("kid2")],
            "object": { "id": id, "type": "Follow" }, "shaer:followApproval": true,
        });
        let raw = klonkt::js::stringify(&body);
        let target = format!("{}/inbox", hier("kid2"));
        let url = Url::parse(&target).unwrap();
        let key_id = format!("{van}#main-key");
        let mut hdrs = signed_post_headers(&key_id, &peer.priv_pem, &url, raw.as_bytes()).unwrap();
        hdrs.push(("host".into(), "klonkt.test".into()));
        hdrs.push(("content-type".into(), "application/activity+json".into()));
        (hdrs, raw)
    };
    let post = |hdrs: Vec<(String, String)>, raw: String| {
        let t = &t;
        async move {
            let b: Vec<(&str, &str)> = hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            t.send("POST", "/ap/users/kid2/inbox", &b, &raw).await
        }
    };
    let (h, raw) = stuur("s2s-in", &oma);
    assert_eq!(post(h, raw).await.status, 202);
    for _ in 0..40 {
        if volgt(&t, "kid2", &peer.actor("fien")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(volgt(&t, "kid2", &peer.actor("fien")));

    // Dit kwam aan en werd door niemand gelezen: het kind wachtte op een ja dat er al was.
    let (h, raw) = stuur("s2s-uit", &oma);
    assert_eq!(post(h, raw).await.status, 202);
    let mut gevolgd = false;
    for _ in 0..80 {
        gevolgd = peer.hits.lock().unwrap().iter().any(|(_, v)| v["type"] == "Follow" && v["object"] == json!(peer.actor("band2")) && v["actor"] == json!(hier("kid2")));
        if gevolgd {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(gevolgd, "de Follow van het kind ging de deur uit");

    // En van een vreemde elders niet.
    uitgaand(&t, "s2s-vals", "kid2", &peer.actor("casino"));
    let (h, raw) = stuur("s2s-vals", &peer.actor("mallory"));
    let _ = post(h, raw).await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert!(!peer.hits.lock().unwrap().iter().any(|(_, v)| v["type"] == "Follow" && v["object"] == json!(peer.actor("casino"))));
}
