//! Integratietests voor Stap 6, ronde 5c:
//! `/messages`, `/messages?append=1`, `/messages/read`, `/messages/guardianship`,
//! `/messages/quick-reply`, `/messages/reply`, `/news/preview` (incl. HTMX panes)
//! en `/news/preview/revisions`.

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
             VALUES ('p1', 's1', 'welkom', 'u1', 'Welkom', '<p>Hoi</p>', 'published', '2026-12-10T10:00:00Z');
             INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status)
             VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', 0, 'accepted');
             INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at)
             VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', '2026-12-18 10:00:00');
             INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, visibility, published)
             VALUES ('https://other.example/notes/1', 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', '<p>Hallo dashboard</p>', 'https://other.example/notes/1', '[]', 'public', '2026-12-18T11:55:00Z');
             INSERT INTO ap_interactions (id, post_id, kind, actor_uri, actor_handle, actor_name, object_uri, content, created_at)
             VALUES (1, 'p1', 'reply', 'https://other.example/users/alice', '@alice@other.example', 'Alice', 'https://other.example/notes/r1', '<p>Leuke post!</p>', '2026-12-18 12:00:00');
             INSERT INTO ap_mentions (id, slug, actor_uri, actor_handle, actor_name, object_uri, note_url, content, visibility, wave, created_at)
             VALUES (1, 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice', 'https://other.example/notes/m1', 'https://other.example/notes/m1', '<p>Hoi DM</p>', 'direct', 1, '2026-12-18 12:05:00');"
        ))
        .unwrap();
    t
}

#[tokio::test]
async fn toegang_en_messages_en_append() {
    let t = setup();
    let god = login(&t, "u1").await;
    let lid = login(&t, "lid").await;

    for (m, p) in [("GET", "/messages"), ("GET", "/news/preview"), ("GET", "/news/preview/revisions"), ("POST", "/messages/read")] {
        let r = t.send(m, p, &[("host", "klonkt.test"), ("cookie", &lid)], "").await;
        assert_eq!(r.status, 403, "{m} {p}");
    }

    let r = t.send("GET", "/messages", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Alice"), "Alice ontbreekt in berichten");
    assert!(r.body.contains("Leuke post!"), "reactie ontbreekt");
    assert!(r.body.contains("Hoi DM"), "DM ontbreekt");

    let a = t
        .send("GET", "/messages?append=1&offset=0", &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(a.status, 200);
    assert!(!a.body.contains("<!DOCTYPE"), "append hoort fragment te zijn");
    assert!(a.body.contains("Alice"));
}

#[tokio::test]
async fn messages_acties() {
    let t = setup();
    let god = login(&t, "u1").await;

    let rd = t.send("POST", "/messages/read", &[FORM, ("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(rd.status, 302);
    assert_eq!(rd.header("location").as_deref(), Some("/messages#berichten"));

    let g = t
        .send("POST", "/messages/guardianship", &[FORM, ("host", "klonkt.test"), ("cookie", &god)], "answer=accept&offer=")
        .await;
    assert_eq!(g.status, 302);
    assert_eq!(g.header("location").as_deref(), Some("/messages?error=guardianship"));

    let qr = t
        .send(
            "POST",
            "/messages/quick-reply",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god), ("x-requested-with", "fetch")],
            "to=not-a-url&text=hoi",
        )
        .await;
    assert_eq!(qr.status, 400);
    assert!(qr.body.contains("quickreply"));

    let rep = t
        .send(
            "POST",
            "/messages/reply",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god), ("x-requested-with", "fetch")],
            "message_type=reply&message_id=1&text=",
        )
        .await;
    assert_eq!(rep.status, 400);
    assert!(rep.body.contains("reply_empty"));
}

#[tokio::test]
async fn preview_revisions_en_panes() {
    let t = setup();
    let god = login(&t, "u1").await;

    let rev = t.send("GET", "/news/preview/revisions", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(rev.status, 200);
    assert!(rev.body.contains("\"contacts\""), "revisions json: {}", rev.body);
    assert!(rev.body.contains("\"feed\""));
    assert!(rev.body.contains("\"messages\""));

    let hb = t.send("GET", "/news/preview?hub=1&hubBefore=42", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(hb.status, 302);
    assert_eq!(hb.header("location").as_deref(), Some("/hub?hubBefore=42"));

    let full = t.send("GET", "/news/preview", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(full.status, 200);
    assert!(full.body.contains("Hallo dashboard"), "feed mist in desktopdashboard");
    assert!(full.body.contains("Alice"), "contact/bericht mist");
    assert_eq!(full.header("x-robots-tag").as_deref(), Some("noindex, nofollow"));

    for (target, expected_pane) in [
        ("fd-contacts", "contacts"),
        ("reader-feed", "feed"),
        ("fd-message-pane", "messages"),
    ] {
        let p = t
            .send(
                "GET",
                "/news/preview",
                &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", target)],
                "",
            )
            .await;
        assert_eq!(p.status, 200, "pane {target}");
        assert_eq!(p.header("x-klonkt-pane").as_deref(), Some(expected_pane));
        assert!(!p.body.contains("<!DOCTYPE"), "pane {target} moet fragment zijn");
    }
}

#[tokio::test]
async fn preview_meer_laden_behoudt_filter_en_volgende_pagina() {
    let t = setup();
    let god = login(&t, "u1").await;
    t.db.conn().unwrap().execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<145)
         INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, url, media_json, visibility, published)
         SELECT 'https://other.example/paging/' || i, 'kid', 'https://other.example/users/alice', 'Alice',
                '<p>paging ' || i || '</p>', 'https://other.example/paging/' || i, '[]', 'public',
                strftime('%Y-%m-%dT%H:%M:%SZ', '2026-12-19', '+' || i || ' seconds') FROM n;
         INSERT INTO ap_timeline (id, slug, author_uri, author_name, content, media_json, visibility, published)
         VALUES ('https://other.example/paging/bob', 'kid', 'https://other.example/users/bob', 'Bob', '<p>paging Bob</p>', '[]', 'public', '2026-12-19T12:00:00Z');"
    ).unwrap();
    let base = "/news/preview?filter=post&q=paging&actor=https%3A%2F%2Fother.example%2Fusers%2Falice";
    let initial = t.send("GET", base,
        &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", "reader-feed")], "").await;
    assert_eq!(initial.status, 200);
    assert!(initial.body.contains("hx-swap=\"beforeend show:none\""));
    assert!(initial.body.contains("hx-select=\"#tl-feed > li\""));
    assert!(initial.body.contains("hx-select-oob=\"#fd-feed-pager\""));
    assert!(initial.body.contains("offset=72&amp;append=1"));
    assert_eq!(initial.body.matches("data-fd-note=").count(), 72);
    assert!(initial.body.contains("data-fd-note=\"https://other.example/paging/145\""));
    assert!(!initial.body.contains("paging Bob"));
    let headers = [("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", "tl-feed")];
    let second = t.send("GET", &format!("{base}&offset=72&append=1"), &headers, "").await;
    assert_eq!(second.status, 200);
    assert_eq!(second.header("x-klonkt-pane").as_deref(), Some("feed"));
    assert!(!second.body.contains("<!DOCTYPE"));
    assert_eq!(second.body.matches("data-fd-note=").count(), 72);
    assert!(second.body.contains("data-fd-note=\"https://other.example/paging/73\""));
    assert!(!second.body.contains("data-fd-note=\"https://other.example/paging/145\""));
    assert!(second.body.contains("offset=144&amp;append=1"));
    assert!(second.body.contains("id=\"fd-feed-pager\" data-fd-feed-appended"));
    assert!(second.body.contains("filter=post&amp;q=paging&amp;actor=https%3A%2F%2Fother.example%2Fusers%2Falice"));
    let last = t.send("GET", &format!("{base}&offset=144&append=1"), &headers, "").await;
    assert_eq!(last.status, 200);
    assert_eq!(last.body.matches("data-fd-note=").count(), 1);
    assert!(last.body.contains("data-fd-note=\"https://other.example/paging/1\""));
    assert!(last.body.contains("id=\"fd-feed-pager\" data-fd-feed-appended"));
    assert!(!last.body.contains("data-fd-feed-more"));
}
