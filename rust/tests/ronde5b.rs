//! Integratietests voor Stap 6, ronde 5b:
//! `/connect`, `/news`, `/news?append=1`, `/news/following.csv`,
//! `/news/following/import`, `/news/autoboost`, `/news/like`, `/news/boost`,
//! `/news/vote`, `/news/unfollow` en `/news/media` validatie.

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
             INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status)
             VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', 0, 'accepted');
             INSERT INTO ap_following (slug, actor_uri, inbox, handle, name, auto_boost, status, follow_id)
             VALUES ('kid', 'https://other.example/users/carol', 'http://127.0.0.1:9/inbox', '@carol@other.example', 'Carol', 0, 'pending', 'https://klonkt.test/f/1');
             INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at)
             VALUES ('kid', 'https://other.example/users/alice', 'http://127.0.0.1:9/inbox', '@alice@other.example', 'Alice', '2026-12-18 10:00:00');
             INSERT INTO ap_followers (slug, actor_uri, inbox, handle, name, last_delivery_at, last_error_at)
             VALUES ('kid', 'https://other.example/users/bob', 'http://127.0.0.1:9/inbox', '@bob@other.example', 'Bob', '2026-12-17 10:00:00', '2026-12-18 09:00:00');
             INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, poll_json, visibility, published)
             VALUES (
               'https://other.example/notes/1',
               'kid',
               'https://other.example/users/alice',
               '@alice@other.example',
               'Alice',
               '<p>Hallo wereld <a href=\"https://www.youtube.com/watch?v=dQw4w9WgXcQ\">video</a></p>',
               'https://other.example/notes/1',
               '[]',
               NULL,
               'public',
               '2026-12-18T11:55:00Z'
             );
             INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, poll_json, visibility, published)
             VALUES (
               'https://other.example/notes/audio',
               'kid',
               'https://other.example/users/alice',
               '@alice@other.example',
               'Alice',
               '<p>🎵 Luister op <a href=\"https://remote.example/liedje\">remote</a></p><p>Mooi nummer</p>',
               'https://remote.example/liedje',
               '[]',
               NULL,
               'public',
               '2026-12-18T11:50:00Z'
             );
             INSERT INTO ap_timeline (id, slug, author_uri, author_handle, author_name, content, url, media_json, poll_json, visibility, published)
             VALUES (
               'https://other.example/notes/poll',
               'kid',
               'https://other.example/users/alice',
               '@alice@other.example',
               'Alice',
               '<p>Wat kies je?</p>',
               'https://other.example/notes/poll',
               '[]',
               '{{\"multiple\":false,\"options\":[{{\"name\":\"A\",\"count\":2}},{{\"name\":\"B\",\"count\":1}}],\"closed\":false,\"voters\":3,\"voted\":null}}',
               'public',
               '2026-12-18T11:45:00Z'
             );"
        ))
        .unwrap();
    t
}

#[tokio::test]
async fn toegang_en_connect_pagina() {
    let t = setup();
    let god = login(&t, "u1").await;
    let lid = login(&t, "lid").await;

    for (m, p) in [("GET", "/connect"), ("GET", "/news"), ("GET", "/news/following.csv"), ("POST", "/news/autoboost")] {
        let r = t.send(m, p, &[("host", "klonkt.test"), ("cookie", &lid)], "").await;
        assert_eq!(r.status, 403, "{m} {p}");
    }

    let r = t.send("GET", "/connect", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Alice"), "bereikbare contactpersoon ontbreekt");
    assert!(r.body.contains("Bob"), "onbereikbare volger ontbreekt");
    assert!(r.body.contains("Carol"), "verzonden volgverzoek ontbreekt");
    assert!(r.body.contains("conn-unreach"), "onbereikbare sectie ontbreekt");
}

#[tokio::test]
async fn news_en_append_en_csp() {
    let t = setup();
    let god = login(&t, "u1").await;

    let r = t.send("GET", "/news", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Hallo wereld"), "tekst ontbreekt");
    assert!(r.body.contains("tl-embed-klonkt") || r.body.contains("youtube-nocookie"), "embed ontbreekt: {}", r.body);
    assert!(r.body.contains("Wat kies je?"), "poll ontbreekt");
    let csp = r.header("content-security-policy").unwrap_or_default();
    assert!(csp.contains("https://remote.example"), "CSP frame-src niet uitgebreid: {csp}");

    let a = t
        .send("GET", "/news?append=1&offset=0", &[("host", "klonkt.test"), ("cookie", &god), ("hx-request", "true")], "")
        .await;
    assert_eq!(a.status, 200);
    assert!(a.body.contains("Hallo wereld"), "append mist inhoud");
    assert!(!a.body.contains("<!DOCTYPE"), "append hoort een fragment te zijn");
}

#[tokio::test]
async fn acties_csv_en_media_validatie() {
    let t = setup();
    let god = login(&t, "u1").await;

    let csv = t.send("GET", "/news/following.csv", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(csv.status, 200);
    assert!(csv.header("content-type").unwrap_or_default().starts_with("text/csv"));
    assert!(csv.body.contains("alice@other.example"), "csv mist alice: {}", csv.body);

    let imp = t
        .send(
            "POST",
            "/news/following/import",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god)],
            "csv=&next=%2Fadmin%2Fmigrate",
        )
        .await;
    assert_eq!(imp.status, 302);
    assert!(imp.header("location").unwrap_or_default().starts_with("/admin/migrate?error="));

    let ab = t
        .send(
            "POST",
            "/news/autoboost",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god)],
            "actor_uri=https%3A%2F%2Fother.example%2Fusers%2Falice&auto_boost=1",
        )
        .await;
    assert_eq!(ab.status, 302);
    assert!(ab.header("location").unwrap_or_default().contains("success="));
    let flag: i64 = t
        .db
        .conn()
        .unwrap()
        .query_row(
            "SELECT auto_boost FROM ap_following WHERE slug = 'kid' AND actor_uri = 'https://other.example/users/alice'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(flag, 1);

    let lk = t
        .send(
            "POST",
            "/news/like",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god), ("x-requested-with", "fetch")],
            "note=https%3A%2F%2Fother.example%2Fnotes%2F1&author=https%3A%2F%2Fother.example%2Fusers%2Falice",
        )
        .await;
    assert_eq!(lk.status, 200);
    assert!(lk.body.contains("\"on\":true"), "like json: {}", lk.body);

    let bo = t
        .send(
            "POST",
            "/news/boost",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god), ("x-requested-with", "fetch")],
            "note=https%3A%2F%2Fother.example%2Fnotes%2F1&author=https%3A%2F%2Fother.example%2Fusers%2Falice",
        )
        .await;
    assert_eq!(bo.status, 200);
    assert!(bo.body.contains("\"on\":true"), "boost json: {}", bo.body);

    let vt = t
        .send(
            "POST",
            "/news/vote",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god)],
            "note=https%3A%2F%2Fother.example%2Fnotes%2Fpoll&choice=A",
        )
        .await;
    assert_eq!(vt.status, 302);
    assert_eq!(vt.header("location").as_deref(), Some("/news"));

    let unf = t
        .send(
            "POST",
            "/news/unfollow",
            &[FORM, ("host", "klonkt.test"), ("cookie", &god)],
            "actor_uri=https%3A%2F%2Fother.example%2Fusers%2Falice",
        )
        .await;
    assert_eq!(unf.status, 302);
    assert!(unf.header("location").unwrap_or_default().contains("success="));

    let m_bad = t.send("GET", "/news/media", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(m_bad.status, 400);
    let m_404 = t
        .send("GET", "/news/media?note=https%3A%2F%2Fother.example%2Fnotes%2F1&track=0", &[("host", "klonkt.test"), ("cookie", &god)], "")
        .await;
    assert_eq!(m_404.status, 404);
}

#[tokio::test]
async fn news_media_streamt_video_en_audio_groter_dan_vier_mb() {
    use axum::extract::Path;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use http_body_util::BodyExt;
    use serde_json::json;
    use tokio::net::TcpListener;

    const LEN: usize = 5_000_000;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let upstream = axum::Router::new().route(
        "/{file}",
        axum::routing::get(|Path(file): Path<String>, headers: HeaderMap| async move {
            let video = file == "video.mp4";
            if video {
                assert_eq!(headers.get("range").unwrap(), "bytes=128-");
            } else {
                assert!(headers.get("range").is_none());
            }
            let mut response = vec![b'x'; LEN].into_response();
            *response.status_mut() = if video { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
            let out = response.headers_mut();
            out.insert("content-type", if video { "video/mp4" } else { "audio/mpeg" }.parse().unwrap());
            out.insert("accept-ranges", "bytes".parse().unwrap());
            if video {
                out.insert("content-range", "bytes 128-5000127/5000128".parse().unwrap());
            }
            response
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let t = setup().restart(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("KLONKT_HUB_URL", "http://127.0.0.1:9"),
        ("AP_ALLOW_HOSTS", &host),
    ]);
    t.exec(
        "UPDATE ap_timeline SET media_json=?1 WHERE id='https://other.example/notes/1'",
        [json!([
            {"url":format!("http://{host}/video.mp4"),"type":"video/mp4","name":"video.mp4"},
            {"url":format!("http://{host}/audio.mp3"),"type":"audio/mpeg","name":"Track"}
        ]).to_string()],
    );
    let god = login(&t, "u1").await;
    let path = format!("/news/media?note={}", enc("https://other.example/notes/1"));
    let video = t.send("GET", &format!("{path}&track=0"), &[("host", "klonkt.test"), ("cookie", &god), ("range", "bytes=128-")], "").await;
    assert_eq!(video.status, 206);
    assert_eq!(video.header("content-type"), Some("video/mp4"));
    assert_eq!(video.header("content-length"), Some("5000000"));
    assert_eq!(video.header("content-range"), Some("bytes 128-5000127/5000128"));
    assert_eq!(video.header("accept-ranges"), Some("bytes"));
    assert_eq!(video.bytes, vec![b'x'; LEN]);
    let audio = t.send("GET", &format!("{path}&track=1"), &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(audio.status, 200);
    assert_eq!(audio.header("content-type"), Some("audio/mpeg"));
    assert_eq!(audio.bytes, vec![b'x'; LEN]);

    // Ook rechtstreeks gebruikt blijft de body zelf begrensd.
    let capped = klonkt::ap::transport::safe_fetch_media_stream(&t.cfg, &format!("http://{host}/audio.mp3"), vec![]).await.unwrap();
    assert!(capped.into_body(1024).collect().await.is_err());
    server.abort();
}

#[tokio::test]
async fn news_media_hanteert_afzonderlijke_media_limieten() {
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    // Test de lengtecontrole via HEAD; de nepbron hoeft honderden MiB niet op te slaan.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let server = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut socket = BufReader::new(socket);
                let mut line = String::new();
                socket.read_line(&mut line).await.unwrap();
                let path = line.split_whitespace().nth(1).unwrap().to_owned();
                loop {
                    line.clear();
                    if socket.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" { break; }
                }
                let (mime, mib) = match path.as_str() {
                    "/video" => ("video/mp4", 500_u64),
                    "/audio" => ("audio/mpeg", 500),
                    "/generic-video" | "/generic-audio" => ("application/octet-stream", 500),
                    "/oversized-video" => ("video/mp4", 601),
                    _ => panic!("onbekende fixture: {path}"),
                };
                let header = format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", mib * 1024 * 1024);
                socket.get_mut().write_all(header.as_bytes()).await.unwrap();
                // De client vraagt alleen de metadata; geen body genereren.
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            });
        }
    });
    let t = setup().restart(&[
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
        ("KLONKT_HUB_URL", "http://127.0.0.1:9"),
        ("AP_ALLOW_HOSTS", &host),
    ]);
    t.exec(
        "UPDATE ap_timeline SET media_json=?1 WHERE id='https://other.example/notes/1'",
        [json!([
            {"url":format!("http://{host}/video"),"type":"audio/mpeg"},
            {"url":format!("http://{host}/audio"),"type":"video/mp4"},
            {"url":format!("http://{host}/generic-video"),"type":"Video/MP4; codecs=avc1"},
            {"url":format!("http://{host}/generic-audio"),"type":"audio/mpeg"},
            {"url":format!("http://{host}/oversized-video"),"type":"video/mp4"}
        ]).to_string()],
    );
    let god = login(&t, "u1").await;
    let path = format!("/news/media?note={}", enc("https://other.example/notes/1"));
    for (index, status) in [200, 413, 200, 413, 413].into_iter().enumerate() {
        let response = t.send("HEAD", &format!("{path}&track={index}"), &[("host", "klonkt.test"), ("cookie", &god)], "").await;
        assert_eq!(response.status, status, "track {index}: MIME en limiet");
        if status == 200 {
            assert_eq!(response.header("content-type"), Some("video/mp4"));
            assert_eq!(response.header("content-length"), Some("524288000"));
            assert!(response.bytes.is_empty());
        }
    }
    server.abort();
}
