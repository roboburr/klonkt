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
    // Rust laadt op het dashboard 24 per keer (Node 72). De volgende komen
    // alleen via de knop, drie keer spatie of doortrekken (shaer-1log), niet
    // vanzelf bij scrollen.
    assert!(initial.body.contains("offset=24&amp;append=1"));
    assert!(!initial.body.contains("intersect"));
    assert!(initial.body.contains("data-fd-feed-more"));
    assert!(initial.body.contains(" data-load-more "));
    assert_eq!(initial.body.matches("data-fd-note=").count(), 24);
    assert!(initial.body.contains("data-fd-note=\"https://other.example/paging/145\""));
    assert!(!initial.body.contains("paging Bob"));
    let headers = [("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true"), ("hx-target", "tl-feed")];
    let second = t.send("GET", &format!("{base}&offset=24&append=1"), &headers, "").await;
    assert_eq!(second.status, 200);
    assert_eq!(second.header("x-klonkt-pane").as_deref(), Some("feed"));
    assert!(!second.body.contains("<!DOCTYPE"));
    assert_eq!(second.body.matches("data-fd-note=").count(), 24);
    assert!(second.body.contains("data-fd-note=\"https://other.example/paging/121\""));
    assert!(!second.body.contains("data-fd-note=\"https://other.example/paging/145\""));
    assert!(second.body.contains("offset=48&amp;append=1"));
    assert!(second.body.contains("id=\"fd-feed-pager\" data-fd-feed-appended"));
    assert!(second.body.contains("filter=post&amp;q=paging&amp;actor=https%3A%2F%2Fother.example%2Fusers%2Falice"));
    let last = t.send("GET", &format!("{base}&offset=144&append=1"), &headers, "").await;
    assert_eq!(last.status, 200);
    assert_eq!(last.body.matches("data-fd-note=").count(), 1);
    assert!(last.body.contains("data-fd-note=\"https://other.example/paging/1\""));
    assert!(last.body.contains("id=\"fd-feed-pager\" data-fd-feed-appended"));
    assert!(!last.body.contains("data-fd-feed-more"));
}

#[tokio::test]
async fn dashboard_kort_lange_gesprekken_in() {
    // Rust: op het dashboard komt een ingeklapt gesprek zonder zijn gelezen
    // berichten, en toont een open gesprek alleen zijn nieuwste 12, met "Meer
    // laden" bovenaan. Wat wegvalt staat er als zoektekst.
    let t = setup();
    let god = login(&t, "u1").await;
    t.db.conn().unwrap().execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(2) UNION ALL SELECT i+1 FROM n WHERE i<31)
         INSERT INTO ap_mentions (id, slug, actor_uri, actor_handle, actor_name, object_uri, note_url, content, visibility, wave, created_at)
         SELECT i, 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice',
                'https://other.example/notes/m' || i, 'https://other.example/notes/m' || i,
                '<p>bericht ' || i || ' &amp; zo</p>', 'direct', 0,
                strftime('%Y-%m-%d %H:%M:%S', '2026-12-18 12:05:00', '+' || i || ' minutes') FROM n;"
    ).unwrap();
    // Gelezen, anders blijven ongelezen berichten altijd staan.
    let rd = t.send("POST", "/messages/read", &[FORM, ("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(rd.status, 302);
    let hx = [("host", "klonkt.test"), ("cookie", god.as_str()), ("hx-request", "true"), ("hx-target", "fd-message-pane")];

    // Ingeklapt en alles gelezen: geen enkel bericht, wel de zoektekst en het
    // adres waar rust-navigation.js de nieuwste ophaalt.
    let folded = t.send("GET", "/news/preview", &hx, "").await;
    assert_eq!(folded.status, 200);
    assert!(folded.body.contains("data-thread=\"actor:alice@other.example\""), "{}", folded.body);
    assert!(folded.body.contains(" data-thread-folded=\"/messages?dashboard=1&amp;tail=1&amp;thread=actor%3Aalice%40other.example\""));
    assert!(!folded.body.contains("<p>bericht 31 &amp; zo</p>"));
    assert!(folded.body.contains("<span hidden>Alice Hoi DM Alice bericht 2 &amp; zo"));
    assert!(folded.body.contains("Alice bericht 31 &amp; zo</span>"));

    // Opengeklapt: de nieuwste 12, los opgehaald of bij een verversing.
    let tail = t
        .send("GET", "/messages?dashboard=1&tail=1&thread=actor%3Aalice%40other.example&messageCount=24",
              &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(tail.status, 200);
    let unfolded = t.send("GET", "/news/preview?unfold=actor%3Aalice%40other.example", &hx, "").await;
    let opened = t.send("GET", "/news/preview?panel=messages&openThread=actor%3Aalice%40other.example", &hx, "").await;
    for short in [&tail, &unfolded, &opened] {
        assert!(short.body.contains("hx-get=\"/messages?dashboard=1&amp;thread=actor%3Aalice%40other.example\""), "{}", short.body);
        assert!(short.body.contains("<p>bericht 20 &amp; zo</p>"));
        assert!(!short.body.contains("<p>bericht 19 &amp; zo</p>"));
        // De weggelaten tekst staat er verborgen, voor het zoekveld.
        assert!(short.body.contains("<span hidden>Alice Hoi DM Alice bericht 2 &amp; zo"));
        assert!(short.body.contains("Alice bericht 19 &amp; zo</span>"));
        // Alleen dit gesprek; andere in de kolom blijven ingeklapt.
        assert!(short.body.contains("<ul class=\"msg-thread-msgs\" id=\"msg-thread-actor%3Aalice%40other.example\"><li class=\"msg-thread-older\">"));
    }

    let all = t
        .send("GET", "/messages?dashboard=1&thread=actor%3Aalice%40other.example&messageCount=24",
              &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(all.status, 200);
    assert!(!all.body.contains("<!DOCTYPE"));
    assert!(all.body.contains("<p>bericht 2 &amp; zo</p>") && all.body.contains("<p>bericht 31 &amp; zo</p>"));
    assert!(all.body.contains("data-thread-full"));
    assert!(!all.body.contains("msg-thread-older") && !all.body.contains("id=\"load-more\""));

    // Een verversing met het geopende gesprek laat het heel.
    let kept = t.send("GET", "/news/preview?full=actor%3Aalice%40other.example", &hx, "").await;
    assert!(kept.body.contains("<p>bericht 2 &amp; zo</p>") && kept.body.contains("data-thread-full"));

    let gone = t
        .send("GET", "/messages?dashboard=1&thread=actor%3Aniemand%40nergens", &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(gone.status, 404);

    // Een ongelezen bericht blijft in een ingeklapt gesprek zichtbaar.
    t.db.conn().unwrap().execute_batch(
        "INSERT INTO ap_mentions (id, slug, actor_uri, actor_handle, actor_name, object_uri, note_url, content, visibility, wave, created_at)
         VALUES (32, 'kid', 'https://other.example/users/alice', '@alice@other.example', 'Alice',
                 'https://other.example/notes/m32', 'https://other.example/notes/m32',
                 '<p>bericht 32 &amp; zo</p>', 'direct', 0, '2099-01-01 00:00:00');"
    ).unwrap();
    let unread = t.send("GET", "/news/preview", &hx, "").await;
    assert!(unread.body.contains("<p>bericht 32 &amp; zo</p>") && !unread.body.contains("<p>bericht 31 &amp; zo</p>"));
    assert!(unread.body.contains(" data-thread-folded=") && unread.body.contains("Alice bericht 31 &amp; zo</span>"));

    // De gewone Berichten-pagina blijft alles laten zien, zoals Node.
    let page = t.send("GET", "/messages", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    // De klasse staat ook in de chatopmaak (partials/chat-style); het gaat om de knop.
    assert!(page.body.contains("<p>bericht 2 &amp; zo</p>") && !page.body.contains("<li class=\"msg-thread-older\""));
}

#[tokio::test]
async fn zwaai_en_los_emoji_bericht_worden_verstuurd() {
    use std::sync::{Arc, Mutex};
    use axum::{Json, Router, http::StatusCode, routing::{get, post}};
    use serde_json::{Value, json};

    // De ontvanger en inbox bestaan alleen tijdens deze toets, op loopback.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let peer = format!("http://{host}/ap/users/peer");
    let inbox = format!("http://{host}/inbox");
    let actor = json!({
        "id": peer, "type": "Person", "preferredUsername": "peer", "inbox": inbox,
        "publicKey": { "id": format!("{peer}#main-key"), "owner": peer, "publicKeyPem": "test-key" },
    });
    let received = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = received.clone();
    let fake = Router::new()
        .route("/ap/users/peer", get(move || { let a = actor.clone(); async { Json(a) } }))
        .route("/inbox", post(move |headers: axum::http::HeaderMap, Json(body): Json<Value>| {
            let captured = captured.clone();
            async move {
                assert!(headers.contains_key("signature"));
                captured.lock().unwrap().push(body);
                StatusCode::ACCEPTED
            }
        }));
    let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("AP_ALLOW_HOSTS", &host)]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1','u1','u1@t',?,'god')", [HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1','kid','Kid','u1',1)", []);
    let parent = format!("http://{host}/notes/1");
    t.exec("INSERT INTO ap_mentions (id, slug, actor_uri, actor_handle, actor_name, object_uri, note_url, content, visibility, wave)
            VALUES (1,'kid',?,'@peer@localhost','Peer',?,?,'<p>Hoi</p>','direct',1)", [&peer, &parent, &parent]);
    let god = login(&t, "u1").await;
    let headers = [FORM, ("host", "klonkt.test"), ("cookie", god.as_str()), ("x-requested-with", "fetch")];
    let before = t.get_with("/news/preview/revisions", &headers).await.json()["messages"].as_i64().unwrap();
    let waved = t.send("POST", "/messages/quick-reply?dashboard=1", &headers, &format!("to={}&text={}", enc(&peer), enc("👋"))).await;
    assert_eq!(waved.status, 200, "{}", waved.body);
    let wave_json = waved.json();
    assert_eq!(wave_json["ok"], true);
    let wave_id = wave_json["messageId"].as_str().unwrap();
    let wave_revision = wave_json["revision"].as_i64().unwrap();
    assert!(wave_revision > before);
    assert!(wave_json["thread"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(t.one::<i64>("SELECT wave FROM ap_outbox WHERE id=? AND to_actor=? AND visibility='direct' AND instr(content,'👋')>0", [wave_id, &peer]), 1);

    let reply = t.send("POST", "/messages/reply?dashboard=1", &headers, &format!("message_type=mention&message_id={}&text={}", enc(&parent), enc("🎵"))).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let reply_json = reply.json();
    assert_eq!(reply_json["ok"], true);
    let reply_id = reply_json["messageId"].as_str().unwrap();
    assert!(reply_json["revision"].as_i64().unwrap() > wave_revision);
    assert_eq!(t.one::<i64>("SELECT wave FROM ap_outbox WHERE id=? AND to_actor=? AND visibility='direct' AND instr(content,'🎵')>0", [reply_id, &peer]), 0);

    // Beide activiteiten zijn werkelijk bij de nep-inbox aangekomen.
    let hits = received.lock().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["type"], "Create");
    assert_eq!(hits[0]["object"]["shaer:wave"], true);
    assert!(hits[0]["object"]["content"].as_str().unwrap().contains("👋"));
    assert_eq!(hits[1]["type"], "Create");
    assert_eq!(hits[1]["object"]["inReplyTo"], parent);
    assert!(hits[1]["object"]["content"].as_str().unwrap().contains("🎵"));
    drop(hits);
    server.abort();
}
