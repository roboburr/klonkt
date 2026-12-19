//! Integratietests voor Stap 6, ronde 5d:
//! `/hub` (incl. HTMX-panes), `/hub/audio`, `/hub/recent` en `/hub/played`.

mod common;

use common::{FORM, HASH, TestApp, cookie, enc};

const JSON: (&str, &str) = ("content-type", "application/json");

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
             INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'kid', 'Kid Site', 'u1', 1);"
        ))
        .unwrap();
    t
}

#[tokio::test]
async fn hub_toegang_en_panes() {
    let t = setup();
    let god = login(&t, "u1").await;
    let lid = login(&t, "lid").await;

    for (m, p) in [("GET", "/hub"), ("GET", "/hub/audio"), ("GET", "/hub/recent"), ("POST", "/hub/played")] {
        let r = t.send(m, p, &[("host", "klonkt.test"), ("cookie", &lid)], "").await;
        assert_eq!(r.status, 403, "{m} {p}");
    }

    let r = t.send("GET", "/hub", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("x-robots-tag").as_deref(), Some("noindex, nofollow"));
    assert!(r.body.contains("fd-hub-channels"), "kanalen-pane ontbreekt");
    assert!(r.body.contains("hub-status-dialog"), "status-dialoog ontbreekt");
    assert!(r.body.contains("hub-recent-plays"), "recent-plays ontbreekt");

    for (target, expected) in [("fd-hub-channels", "channels"), ("reader-feed", "feed")] {
        let p = t
            .send(
                "GET",
                "/hub",
                &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", target)],
                "",
            )
            .await;
        assert_eq!(p.status, 200, "pane {target}");
        assert_eq!(p.header("x-klonkt-pane").as_deref(), Some(expected));
        assert!(!p.body.contains("<!DOCTYPE"), "pane {target} moet fragment zijn");
    }

    let rec = t
        .send("GET", "/hub/recent", &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(rec.status, 200);
    assert!(rec.body.contains("hub-recent-plays"));
    assert!(!rec.body.contains("<!DOCTYPE"));
}

#[tokio::test]
async fn hub_audio_en_played_validatie() {
    let t = setup();
    let god = login(&t, "u1").await;

    let a_bad = t.send("GET", "/hub/audio", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(a_bad.status, 400);
    let a_404 = t
        .send("GET", "/hub/audio?post=https%3A%2F%2Fother.example%2Fp1&track=0", &[("host", "klonkt.test"), ("cookie", &god)], "")
        .await;
    assert_eq!(a_404.status, 404);

    let p_bad = t
        .send("POST", "/hub/played", &[JSON, ("host", "klonkt.test"), ("cookie", &god)], "{\"post\":\"\",\"track\":0}")
        .await;
    assert_eq!(p_bad.status, 400);
    let p_404 = t
        .send(
            "POST",
            "/hub/played",
            &[JSON, ("host", "klonkt.test"), ("cookie", &god)],
            "{\"post\":\"https://other.example/p1\",\"track\":0}",
        )
        .await;
    assert_eq!(p_404.status, 404);
}

