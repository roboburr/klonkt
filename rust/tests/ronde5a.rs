//! Integratietests voor Stap 6, ronde 5a:
//! redirects, `/blocking/*`, `/boosts/*`, `/authorize_interaction/*`,
//! `/posts/:slug/fedi-*`, `/interactions/*`, `/fediverse/*`,
//! `/connect/approve-followers`, `/followers/:id/remove` en `/hub/status`.

mod common;

use common::{FORM, HASH, TestApp, cookie, enc};

async fn login(t: &TestApp, user: &str) -> String {
    let r = t
        .send(
            "POST",
            "/auth/login",
            &[FORM, ("host", "klonkt.test")],
            &format!("username={}&password=geheim", enc(user)),
        )
        .await;
    assert_eq!(r.status, 302, "login {user}: {}", r.body);
    cookie(&r)
}

fn setup() -> TestApp {
    let t = TestApp::new(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("KLONKT_HUB_URL", "http://127.0.0.1:9"),
    ]);
    t.db.conn()
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'u1', 'u1@t', '{HASH}', 'god');
             INSERT INTO users (id, username, email, password_hash, role) VALUES ('u-lid', 'lid', 'lid@t', '{HASH}', 'member');
             INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'kid', 'Kid Site', 'u1', 1);
             INSERT INTO posts (id, site_id, slug, author_id, title, content, status, published_at)
             VALUES ('p1', 's1', 'eerste', 'u1', 'Eerste Post', '<p>hallo</p>', 'published', '2026-12-10T10:00:00Z');
             INSERT INTO ap_interactions (id, post_id, kind, actor_uri, actor_handle, actor_name, object_uri, content)
             VALUES (1, 'p1', 'reply', 'https://other.example/users/a', '@a@other.example', 'Alice', 'https://other.example/notes/1', '<p>mooi</p>');
             INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name)
             VALUES ('kid', 'https://other.example/users/b', 'https://other.example/inbox', '@b@other.example', 'Bob');
             INSERT INTO ap_my_reactions (site_slug, target_uri, kind, created_at)
             VALUES ('kid', 'https://other.example/notes/9', 'boost', '2026-12-18 12:00:00');
             INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, visibility, published)
             VALUES ('https://other.example/notes/9', 'kid', 'https://other.example/users/a', '@a@other.example', 'Alice', '<p>gedeeld</p>', 'https://other.example/notes/9', 'public', '2026-12-18T11:55:00Z');"
        ))
        .unwrap();
    t
}

#[tokio::test]
async fn redirects_en_toegang() {
    let t = setup();
    let god = login(&t, "u1").await;
    let lid = login(&t, "lid").await;

    for p in ["/fediverse", "/notifications", "/following", "/followers"] {
        let r = t.send("GET", p, &[("host", "klonkt.test"), ("cookie", &lid)], "").await;
        assert_eq!(r.status, 403, "{p}");
    }
    assert_eq!(
        t.send("GET", "/fediverse", &[("host", "klonkt.test"), ("cookie", &god)], "").await.header("location").as_deref(),
        Some("/messages")
    );
    assert_eq!(
        t.send("GET", "/notifications", &[("host", "klonkt.test"), ("cookie", &god)], "").await.header("location").as_deref(),
        Some("/messages")
    );
    assert_eq!(
        t.send("GET", "/following", &[("host", "klonkt.test"), ("cookie", &god)], "").await.header("location").as_deref(),
        Some("/connect")
    );
    assert_eq!(
        t.send("GET", "/followers", &[("host", "klonkt.test"), ("cookie", &god)], "").await.header("location").as_deref(),
        Some("/connect")
    );
}

#[tokio::test]
async fn blocking_boosts_en_interact() {
    let t = setup();
    let god = login(&t, "u1").await;

    // Blokkades
    let r = t.send("GET", "/blocking", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = t
        .send("POST", "/blocking/add", &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)], "target=spam.example")
        .await;
    assert_eq!(r.status, 302);
    let r = t.send("GET", "/blocking", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert!(r.body.contains("spam.example"));
    let r = t
        .send("POST", "/blocking/remove", &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)], "target=spam.example")
        .await;
    assert_eq!(r.status, 302);

    // Activiteitenlog (/boosts)
    let r = t.send("GET", "/boosts", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("gedeeld"));
    assert!(r.body.contains("Eerste Post"));

    let r = t.send("GET", "/boosts?tab=boosts&q=gedeeld", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("gedeeld"));

    let r = t
        .send(
            "POST",
            "/boosts/undo",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "kind=boost&uri=https%3A%2F%2Fother.example%2Fnotes%2F9&author=https%3A%2F%2Fother.example%2Fusers%2Fa",
        )
        .await;
    assert_eq!(r.status, 302);
    let cnt: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM ap_my_reactions WHERE site_slug = 'kid' AND kind = 'boost'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cnt, 0);

    // Authorize interaction (leeg formulier + fetch like toggle)
    let r = t.send("GET", "/authorize_interaction", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);

    let r = t
        .send(
            "POST",
            "/authorize_interaction/like",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("x-requested-with", "fetch")],
            "uri=https%3A%2F%2Fother.example%2Fnotes%2F9",
        )
        .await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("\"on\":true"));
}

#[tokio::test]
async fn reacties_volgers_en_hub_status() {
    let t = setup();
    let god = login(&t, "u1").await;

    // Eigen reactie op reactie onder post (toggle like)
    let r = t
        .send(
            "POST",
            "/posts/eerste/fedi-react",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "interaction_id=1&kind=like",
        )
        .await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location").as_deref(), Some("/eerste#fediverse"));

    // Interactie verwijderen (tombstone)
    let r = t
        .send(
            "POST",
            "/interactions/1/remove",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "",
        )
        .await;
    assert_eq!(r.status, 302);

    // Approve-followers aanzetten
    let r = t
        .send(
            "POST",
            "/connect/approve-followers",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "on=1",
        )
        .await;
    assert_eq!(r.status, 302);
    let af: i64 = t.db.conn().unwrap().query_row("SELECT approve_followers FROM sites WHERE id = 's1'", [], |r| r.get(0)).unwrap();
    assert_eq!(af, 1);

    // Volger verwijderen
    let fid: i64 = t.db.conn().unwrap().query_row("SELECT id FROM ap_followers WHERE slug = 'kid'", [], |r| r.get(0)).unwrap();
    let r = t
        .send(
            "POST",
            &format!("/followers/{fid}/remove"),
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "",
        )
        .await;
    assert_eq!(r.status, 302);
    let fcnt: i64 = t.db.conn().unwrap().query_row("SELECT COUNT(*) FROM ap_followers WHERE slug = 'kid'", [], |r| r.get(0)).unwrap();
    assert_eq!(fcnt, 0);

    // Hub status
    let r = t.send("GET", "/hub/status", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("\"state\":\"idle\""));
}

#[tokio::test]
async fn hub_status_wordt_live_na_cataloguscontrole() {
    use axum::{Json, Router, extract::Query, routing::get};
    use serde_json::json;
    use std::{collections::HashMap, sync::{Arc, atomic::{AtomicUsize, Ordering}}};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let hub = format!("http://{host}");
    let reads = Arc::new(AtomicUsize::new(0));
    let server = Router::new().route("/api/channels", get({
        let reads = reads.clone();
        move |Query(q): Query<HashMap<String, String>>| {
            let reads = reads.clone();
            async move {
                assert_eq!(q.get("q").map(String::as_str), Some("klonkt.test"));
                // Een andere actor op hetzelfde domein bewijst geen eigen registratie.
                let other = json!({"actor":"https://klonkt.test/ap/users/other", "name":"Andere site"});
                let own = json!({"actor":"https://klonkt.test/ap/users/kid", "name":"Kid Site",
                    "handle":"kid@klonkt.test", "track_count":5, "verified":true, "detached":false});
                let channels = if reads.fetch_add(1, Ordering::SeqCst) == 1 { vec![other, own] } else { vec![other] };
                Json(json!({"channels":channels}))
            }
        }
    })).route("/submit", axum::routing::post(|| async { "aangemeld" }));
    let mock = tokio::spawn(async move { axum::serve(listener, server).await.unwrap(); });
    let t = setup().restart(&[
        ("PUBLIC_BASE_URL", "https://klonkt.test"),
        ("KLONKT_HUB_URL", &hub),
        ("AP_ALLOW_HOSTS", &host),
    ]);
    t.exec("INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name) VALUES ('kid', ?, ?, '@hub', 'Hub')",
        [format!("{hub}/ap/users/hub"), format!("{hub}/ap/inbox")]);
    let god = login(&t, "u1").await;
    let headers = [("host", "klonkt.test"), ("cookie", &god)];

    // Verbonden, maar de exacte actor is nog niet verschenen in de catalogus.
    let first = t.send("GET", "/hub/status", &headers, "").await;
    assert_eq!(first.status, 200);
    let first = first.json();
    assert_eq!(first["state"], "syncing");
    assert_eq!(first["channel"], serde_json::Value::Null);

    // De volgende controle hoort de catalogus opnieuw te lezen, niet een oude cache.
    let live = t.send("GET", "/hub/status", &headers, "").await;
    assert_eq!(live.status, 200);
    assert_eq!(live.header("cache-control").as_deref(), Some("private, no-store"));
    let live = live.json();
    assert_eq!(live["state"], "live");
    assert_eq!(live["channel"], json!({"actor":"https://klonkt.test/ap/users/kid", "name":"Kid Site",
        "handle":"kid@klonkt.test", "trackCount":5, "verified":true, "detached":false}));
    assert_eq!(live["inviteExpires"], 0);

    let again = t.send("GET", "/hub/status", &headers, "").await;
    assert_eq!(again.json()["state"], "syncing");
    assert_eq!(reads.load(Ordering::SeqCst), 3);

    // Ontkoppel alleen de Hub-volgers en hun openstaande verzoeken.
    let pending = format!("{hub}/ap/users/pending");
    t.exec("INSERT INTO ap_pending_follows (id, ward_slug, follower_uri) VALUES ('hub-pending', 'kid', ?)", [&pending]);
    t.exec("INSERT INTO ap_pending_follows (id, ward_slug, follower_uri) VALUES ('other-pending', 'kid', 'https://other.example/users/pending')", []);
    let action_headers = [FORM, ("host", "klonkt.test"), ("origin", "https://klonkt.test"), ("cookie", &god)];
    let leave = t.send("POST", "/hub/leave", &action_headers, "").await;
    assert_eq!(leave.status, 200);
    assert_eq!(leave.json()["status"]["onHub"], false);
    let conn = t.db.conn().unwrap();
    let (followers, pending): (i64, i64) = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM ap_followers WHERE slug='kid'),
                (SELECT COUNT(*) FROM ap_pending_follows WHERE id='hub-pending')",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!((followers, pending), (1, 0));
    assert_eq!(conn.query_row("SELECT count(*) FROM ap_pending_follows WHERE id='other-pending'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    drop(conn);

    // Opnieuw aanmelden zet daadwerkelijk een uitnodiging, zonder oude verzoeken te verwijderen.
    let join = t.send("POST", "/hub/join", &action_headers, "").await;
    assert_eq!(join.status, 200);
    let status = join.json();
    assert_eq!(status["submitted"], true);
    assert_eq!(status["status"]["state"], "checking");
    assert_eq!(status["status"]["invited"], true);
    assert!(status["status"]["inviteExpires"].as_i64().unwrap() > 0);
    assert_eq!(reads.load(Ordering::SeqCst), 5);
    mock.abort();
}
