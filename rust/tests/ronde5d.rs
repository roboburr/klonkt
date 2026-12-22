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
async fn hub_feed_append_behoudt_filters_en_stopt_bij_herhaalde_cursor() {
    use std::collections::HashMap;

    use axum::extract::Query;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use serde_json::json;

    const ACTOR: &str = "https://other.example/users/music";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let mock = axum::Router::new().route(
        "/api/channel",
        axum::routing::get(|Query(q): Query<HashMap<String, String>>| async move {
            assert_eq!(q.get("actor").map(String::as_str), Some(ACTOR));
            let (page, before, count) = match q.get("before").map(String::as_str) {
                None => (1, "page-2", 20),
                Some("page-2") => (2, "page-3", 20),
                Some("page-3") => (3, "page-3", 2),
                _ => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
            };
            let items: Vec<_> = (0..count)
                .map(|n| json!({
                    "id": format!("https://other.example/posts/{page}-{n}"),
                    "title": if page == 3 && n == 1 { "No match".into() } else { format!("Song page {page}-{n}") },
                    "author": {"name": "Music", "url": ACTOR},
                }))
                .collect();
            axum::Json(json!({"actor": ACTOR, "before": before, "items": items})).into_response()
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let t = setup().restart(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("KLONKT_HUB_URL", &format!("http://{host}")),
        ("AP_ALLOW_HOSTS", &host),
    ]);
    let god = login(&t, "u1").await;
    let url = format!("/hub?actor={}&q=channel&fq=Song&layout=desktop&hubOffset=4&hubSeed=abcd", enc(ACTOR));
    let ordinary = [("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", "reader-feed")];
    let append = [("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", "fd-hub-feed-list")];

    let first = t.send("GET", &url, &ordinary, "").await;
    assert_eq!(first.status, 200);
    assert!(first.body.contains("Song page 1-0"));
    assert!(first.body.contains("hx-select=\"#fd-hub-feed-list > li\""));
    assert!(first.body.contains("hx-select-oob=\"#fd-hub-feed-pager\""));
    assert!(first.body.contains("hx-sync=\"#reader-feed:drop\""));
    assert!(first.body.contains("hubBefore=page-2&amp;hubOffset=4&amp;append=1"));

    let second = t.send("GET", &format!("{url}&hubBefore=page-2&append=1"), &append, "").await;
    assert_eq!(second.status, 200);
    assert_eq!(second.header("x-klonkt-pane"), Some("feed"));
    assert!(!second.body.contains("<!DOCTYPE"));
    assert!(!second.body.contains("Song page 1-0"));
    assert!(second.body.contains("Song page 2-0"));
    let pager = second.body.split_once("id=\"fd-hub-feed-pager\"").unwrap().1.split_once("</nav>").unwrap().0;
    for expected in ["data-fd-feed-appended", "layout=desktop", "q=channel", "fq=Song", "hubSeed=abcd", "hubBefore=page-3&amp;hubOffset=4&amp;append=1"] {
        assert!(pager.contains(expected), "{expected} ontbreekt: {pager}");
    }
    assert!(pager.contains(&format!("actor={}", enc(ACTOR))));
    assert_eq!(pager.matches("<a ").count(), 1);

    let last = t.send("GET", &format!("{url}&hubBefore=page-3&append=1"), &append, "").await;
    assert_eq!(last.status, 200);
    assert!(last.body.contains("Song page 3-0"));
    assert!(!last.body.contains("No match"));
    assert!(last.body.contains("data-fd-feed-appended"));
    assert!(!last.body.contains("data-fd-feed-more"));

    let failed = t.send("GET", &format!("{url}&hubBefore=unavailable&append=1"), &append, "").await;
    assert_eq!(failed.status, 502);
    let missing_cursor = t.send("GET", &format!("{url}&append=1"), &append, "").await;
    assert_eq!(missing_cursor.status, 400);
    server.abort();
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

