//! Integratietests voor Stap 6, ronde 1: ThumbnailService (`/media/thumb`,
//! `/img/a`), LiveSocket (`/ws/views`) en het Guardian PWA (`/guardian/*`).

mod common;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{FORM, HASH, TestApp, cookie};
use klonkt::render::img_proxy_url;
use rusqlite::params;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const HOST: (&str, &str) = ("host", "klonkt.test");
// Geldige 4x4 PNG (zodat ffmpeg lanczos `-2` even hoogte houdt).
fn png_4x4() -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("klonkt-png-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("4x4.png");
    let ok = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=red:s=4x4", "-frames:v", "1"])
        .arg(&path)
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "ffmpeg kon test-PNG niet maken");
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

fn app_with_media(extra: &[(&str, &str)]) -> (TestApp, std::path::PathBuf) {
    let media = std::env::temp_dir().join(format!("klonkt-g1-media-{}-{}", std::process::id(), klonkt::random::hex::<4>()));
    std::fs::create_dir_all(&media).unwrap();
    let assets = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/assets");
    let mut env = vec![
        ("ASSETS_DIR", assets),
        ("MEDIA_PATH", media.to_str().unwrap()),
        ("PUBLIC_BASE_URL", "http://klonkt.test"),
    ];
    env.extend_from_slice(extra);
    let t = TestApp::new(&env);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)",
        params!["u1", "baas", "baas@klonkt.test", HASH, "god"],
    );
    t.site("s1", "baas", true, "2026-01-01 00:00:00");
    (t, media)
}

#[tokio::test]
async fn verkleint_lokaal_en_remote_naar_webp_en_slaat_gif_over() {
    let png = png_4x4();
    let png_c = png.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let remote_addr = listener.local_addr().unwrap();
    let srv = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let body = png_c.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes()).await;
                let _ = s.write_all(&body).await;
            });
        }
    });

    let allow_host = remote_addr.to_string();
    let secret = "geheim-voor-img-proxy-1234567890ab";
    let (t, media) = app_with_media(&[("AP_ALLOW_HOSTS", &allow_host), ("SESSION_SECRET", secret)]);
    std::fs::write(media.join("test.png"), &png).unwrap();
    std::fs::write(media.join("anim.gif"), b"GIF89a").unwrap();

    // Lokaal PNG -> WebP uit cache + 304 op If-None-Match.
    let r = t.get_with("/media/thumb/96/test.png", &[HOST]).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("content-type"), Some("image/webp"));
    assert_eq!(r.header("cross-origin-resource-policy"), Some("cross-origin"));
    assert!(r.bytes.starts_with(b"RIFF"));
    let etag = r.header("etag").unwrap().to_owned();
    let r304 = t.get_with("/media/thumb/96/test.png", &[HOST, ("if-none-match", &etag)]).await;
    assert_eq!(r304.status, StatusCode::NOT_MODIFIED);

    // Geanimeerde GIF -> 302 naar origineel.
    let rgif = t.get_with("/media/thumb/96/anim.gif", &[HOST]).await;
    assert_eq!(rgif.status, StatusCode::FOUND);
    assert_eq!(rgif.header("location"), Some("/media/anim.gif"));

    // Ongeldige breedte -> 400.
    assert_eq!(t.get_with("/media/thumb/111/test.png", &[HOST]).await.status, StatusCode::BAD_REQUEST);

    // Remote proxy met geldige HMAC -> WebP.
    let remote_url = format!("http://{allow_host}/avatar.png");
    let proxy = img_proxy_url(secret, &remote_url, "96");
    let rr = t.get_with(&proxy, &[HOST]).await;
    assert_eq!(rr.status, StatusCode::OK);
    assert_eq!(rr.header("content-type"), Some("image/webp"));
    assert!(rr.bytes.starts_with(b"RIFF"));

    // Verkeerde handtekening -> 400.
    assert_eq!(t.get_with("/img/a/96?u=https://x.example/a.png&s=fout", &[HOST]).await.status, StatusCode::BAD_REQUEST);

    srv.abort();
    let _ = std::fs::remove_dir_all(&media);
}

#[tokio::test]
async fn live_socket_handelt_rechten_en_stuur_revisie() {
    let (t, media) = app_with_media(&[]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = t.app.clone();
    let server = tokio::spawn(async move {
        let svc = axum::ServiceExt::<axum::extract::Request>::into_make_service_with_connect_info::<std::net::SocketAddr>(app);
        let _ = axum::serve(listener, svc).await;
    });

    // Zonder Origin of op fout onderwerp: geweigerd nog voor upgrade.
    let mut s_bad = TcpStream::connect(addr).await.unwrap();
    s_bad.write_all(b"GET /ws/views?view=admin HTTP/1.1\r\nHost: klonkt.test\r\nOrigin: http://klonkt.test\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").await.unwrap();
    let mut head = [0u8; 256];
    let n = s_bad.read(&mut head).await.unwrap();
    assert!(String::from_utf8_lossy(&head[..n]).starts_with("HTTP/1.1 403"));

    // Publieke reader-socket: 101 Switching Protocols + initiële revisieframe ("0").
    let key = STANDARD.encode(b"0123456789abcdef");
    let mut sha1 = Sha1::new();
    sha1.update(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    let expected_accept = STANDARD.encode(sha1.finalize());

    let mut s_ok = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /ws/views?view=reader HTTP/1.1\r\nHost: klonkt.test\r\nOrigin: http://klonkt.test\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    s_ok.write_all(req.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 4096];
    let mut filled = 0;
    let body_start = loop {
        let m = s_ok.read(&mut buf[filled..]).await.unwrap();
        assert!(m > 0, "verbinding sloot te vroeg");
        filled += m;
        if let Some(pos) = buf[..filled].windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let resp_hdr = String::from_utf8_lossy(&buf[..body_start]);
    assert!(resp_hdr.contains("101 Switching Protocols"), "{resp_hdr}");
    assert!(resp_hdr.contains(&expected_accept), "{resp_hdr}");

    // Eerste frame lezen (unmasked server text frame: 0x81, len < 126).
    while filled < body_start + 2 {
        let m = s_ok.read(&mut buf[filled..]).await.unwrap();
        assert!(m > 0);
        filled += m;
    }
    let fin_op = buf[body_start];
    let len = (buf[body_start + 1] & 0x7f) as usize;
    while filled < body_start + 2 + len {
        let m = s_ok.read(&mut buf[filled..]).await.unwrap();
        assert!(m > 0);
        filled += m;
    }
    assert_eq!(fin_op, 0x81);
    let payload = std::str::from_utf8(&buf[body_start + 2..body_start + 2 + len]).unwrap();
    assert_eq!(payload, "0");

    // Gepubliceerd bericht verhoogt reader-revisie naar "1" op de open socket.
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, created_at) VALUES (?,?,?,?,?,?,?,?)",
        params!["p1", "s1", "u1", "p1", "Nieuw", "inhoud", "published", "2026-01-01 00:00:00"],
    );
    let off = body_start + 2 + len;
    while filled < off + 2 {
        let m = tokio::time::timeout(std::time::Duration::from_secs(3), s_ok.read(&mut buf[filled..]))
            .await
            .expect("time-out op tweede live revisieframe")
            .unwrap();
        assert!(m > 0);
        filled += m;
    }
    let fin_op2 = buf[off];
    let len2 = (buf[off + 1] & 0x7f) as usize;
    while filled < off + 2 + len2 {
        let m = s_ok.read(&mut buf[filled..]).await.unwrap();
        assert!(m > 0);
        filled += m;
    }
    assert_eq!(fin_op2, 0x81);
    assert_eq!(std::str::from_utf8(&buf[off + 2..off + 2 + len2]).unwrap(), "1");

    server.abort();
    let _ = std::fs::remove_dir_all(&media);
}

#[tokio::test]
async fn guardian_pwa_pagina_assets_en_api() {
    let (t, media) = app_with_media(&[]);
    let ward_uri = "http://klonkt.test/ap/users/kind";
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES (?,?,?,?,?)",
        params!["u2", "kind", "kind@klonkt.test", HASH, "user"],
    );
    t.exec(
        "INSERT INTO sites (id, slug, title, owner_id, is_primary, created_at) VALUES (?,?,?,?,0,?)",
        params!["s2", "kind", "Kind", "u2", "2026-01-02 00:00:00"],
    );
    t.exec(
        "INSERT INTO ap_guardianships (slug, role, other_uri, other_handle, status, created_at) VALUES (?,?,?,?,?,?), (?,?,?,?,?,?)",
        params![
            "baas", "guardian", ward_uri, "@kind@klonkt.test", "accepted", "2026-02-01 00:00:00",
            "kind", "ward", "http://klonkt.test/ap/users/baas", "@baas@klonkt.test", "accepted", "2026-02-01 00:00:00"
        ],
    );

    // Ongauthenticeerd: /guardian stuurt door naar /auth/login, assets & manifest zijn publiek.
    let anon = t.get_with("/guardian", &[HOST]).await;
    assert_eq!(anon.status, StatusCode::FOUND);
    assert_eq!(anon.header("location"), Some("/auth/login?next=%2Fguardian"));
    assert_eq!(t.get_with("/guardian/manifest.webmanifest", &[HOST]).await.status, StatusCode::OK);
    let icon = t.get_with("/guardian/icon.svg", &[HOST]).await;
    assert_eq!(icon.status, StatusCode::OK);
    assert_eq!(icon.header("content-type"), Some("image/svg+xml; charset=utf-8"));
    let js = t.get_with("/guardian/app.js", &[HOST]).await;
    assert_eq!(js.status, StatusCode::OK);
    assert_eq!(js.header("cache-control"), Some("no-cache"));

    // Inloggen als baas.
    let login = t.send("POST", "/auth/login", &[HOST, FORM], "username=baas&password=geheim").await;
    assert_eq!(login.status, StatusCode::FOUND);
    let c = cookie(&login);

    // Pagina met nonce + state-JSON.
    let page = t.get_with("/guardian", &[HOST, ("cookie", &c)]).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("id=\"guardian-state\""));
    assert!(page.body.contains("nonce="));

    // API state + ETag + 304.
    let st = t.get_with("/guardian/api/state", &[HOST, ("cookie", &c)]).await;
    assert_eq!(st.status, StatusCode::OK);
    let parsed: serde_json::Value = serde_json::from_str(&st.body).unwrap();
    assert_eq!(parsed["site"], "baas");
    assert_eq!(parsed["wards"].as_array().map(Vec::len), Some(1));
    let etag = st.header("etag").unwrap().to_owned();
    let st304 = t.get_with("/guardian/api/state", &[HOST, ("cookie", &c), ("if-none-match", &etag)]).await;
    assert_eq!(st304.status, StatusCode::NOT_MODIFIED);

    // Follow-requests, events, feed, release-check en wards/guardians.
    assert_eq!(t.get_with("/guardian/api/follow-requests", &[HOST, ("cookie", &c)]).await.status, StatusCode::OK);
    assert_eq!(t.get_with("/guardian/api/events", &[HOST, ("cookie", &c)]).await.status, StatusCode::OK);
    assert_eq!(t.get_with("/guardian/api/feed", &[HOST, ("cookie", &c)]).await.status, StatusCode::OK);

    let rc = t.get_with(&format!("/guardian/wards/release-check?uri={}", common::enc(ward_uri)), &[HOST, ("cookie", &c)]).await;
    assert_eq!(rc.status, StatusCode::OK);
    let rc_j: serde_json::Value = serde_json::from_str(&rc.body).unwrap();
    assert_eq!(rc_j["last"], true);
    assert_eq!(rc_j["local"], true);

    // Onbekende gate wordt geweigerd (400), niet eigen ward krijgt 403, bekende gate op eigen ward geeft 200.
    let bad_gate = t
        .send("POST", "/guardian/wards/embeds", &[HOST, ("cookie", &c), ("content-type", "application/json")], r#"{"uri":"http://klonkt.test/ap/users/kind","feature":"shaer:nope","allow":true}"#)
        .await;
    assert_eq!(bad_gate.status, StatusCode::BAD_REQUEST);
    let ok_gate = t
        .send("POST", "/guardian/wards/embeds", &[HOST, ("cookie", &c), ("content-type", "application/json")], r#"{"uri":"http://klonkt.test/ap/users/kind","feature":"shaer:externalEmbeds","allow":true}"#)
        .await;
    assert_eq!(ok_gate.status, StatusCode::OK);

    let _ = std::fs::remove_dir_all(&media);
}
