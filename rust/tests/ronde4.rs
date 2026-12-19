//! Integratietests voor Stap 6, ronde 4:
//! `/admin/media/*`, `/admin/migrate/*`, `/admin/audio/*`, `/admin/playlists/*`,
//! `/admin/listeners`, `/audio/*`, `/paid/*` en post-CRUD (`/posts/*`).

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{FORM, HASH, TestApp, TestResponse, cookie, enc};

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let n = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-r4-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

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

async fn send_multipart(t: &TestApp, uri: &str, cookie_hdr: &str, boundary: &str, body: Vec<u8>) -> TestResponse {
    let mut req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "klonkt.test")
        .header("origin", "http://klonkt.test")
        .header("cookie", cookie_hdr)
        .header("content-type", format!("multipart/form-data; boundary={boundary}"))
        .body(Body::from(body))
        .unwrap();
    let peer: std::net::SocketAddr = "203.0.113.9:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(peer));
    t.request(req).await
}

fn multipart_file(boundary: &str, field: &str, filename: &str, mime: &str, data: &[u8], extra: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in extra {
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(data);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

fn setup(tmp: &TempDir, extra_env: &[(&str, &str)]) -> TestApp {
    let audio_dir = tmp.0.join("audio");
    let images_dir = tmp.0.join("post-images");
    let reply_dir = tmp.0.join("reply-media");
    let cover_dir = tmp.0.join("audio-covers");
    std::fs::create_dir_all(&audio_dir).unwrap();
    std::fs::create_dir_all(&images_dir).unwrap();
    std::fs::create_dir_all(&reply_dir).unwrap();
    std::fs::create_dir_all(&cover_dir).unwrap();
    let mut envs: Vec<(&str, String)> = vec![
        ("PUBLIC_BASE_URL", "http://klonkt.test".into()),
        ("KLONKT_AUDIO", "on".into()),
        ("AUDIO_PATH", audio_dir.to_string_lossy().into_owned()),
        ("POST_IMAGES_PATH", images_dir.to_string_lossy().into_owned()),
        ("REPLY_MEDIA_PATH", reply_dir.to_string_lossy().into_owned()),
        ("COVER_PATH", cover_dir.to_string_lossy().into_owned()),
        ("PAID_SECRET", "een-heel-lang-geheim-voor-cryptobox".into()),
    ];
    for (k, v) in extra_env {
        envs.push((k, (*v).to_owned()));
    }
    let env_refs: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let t = TestApp::new(&env_refs);
    t.db.conn().unwrap().execute_batch(
        &format!(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'u1', 'u1@t', '{HASH}', 'god');
             INSERT INTO users (id, username, email, password_hash, role) VALUES ('u-lid', 'lid', 'lid@t', '{HASH}', 'member');
             INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'kid', 'Kid Site', 'u1', 1);
             INSERT INTO posts (id, site_id, slug, author_id, title, content, status, published_at)
             VALUES ('p-use', 's1', 'gebruikt', 'u1', 'Gebruikt', '<p>hallo [[track:tr1]]</p><img src=\"/media/post-images/gebruikt.png\">', 'published', '2026-01-01T00:00:00Z');
             INSERT INTO media (id, site_id, filename, mime_type, size, storage_path)
             VALUES ('m1', 's1', 'lied.mp3', 'audio/mpeg', 16, '{audio}');
             INSERT INTO audio_tracks (id, site_id, title, artist, album, media_id, fedi_open, position)
             VALUES ('tr1', 's1', 'Eerste', 'Artiest', 'Debuut', 'm1', 0, 0);",
            audio = audio_dir.join("lied.mp3").to_string_lossy().replace('\'', "''"),
        ),
    ).unwrap();
    std::fs::write(audio_dir.join("lied.mp3"), b"0123456789abcdef").unwrap();
    std::fs::write(images_dir.join("gebruikt.png"), TINY_PNG).unwrap();
    std::fs::write(images_dir.join("wees.png"), TINY_PNG).unwrap();
    std::fs::write(reply_dir.join("clip.mp4"), b"fake-mp4-bytes").unwrap();
    t
}

#[tokio::test]
async fn admin_media_en_videos_en_cleanup() {
    let tmp = TempDir::new();
    let t = setup(&tmp, &[]);
    let god = login(&t, "u1").await;
    let lid = login(&t, "lid").await;

    let r = t.send("GET", "/admin/media", &[("host", "klonkt.test"), ("cookie", &lid)], "").await;
    assert_eq!(r.status, 403);

    let r = t.send("GET", "/admin/media", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("gebruikt.png"));
    assert!(r.body.contains("wees.png"));

    let r = t.send("GET", "/admin/media/videos", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("clip.mp4"));

    // Cleanup verwijdert alleen de ongebruikte afbeelding.
    let r = t
        .send(
            "POST",
            "/admin/media/cleanup",
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("content-type", "application/json")],
            "{}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("\"removed\":1"));
    assert!(tmp.0.join("post-images/gebruikt.png").exists());
    assert!(!tmp.0.join("post-images/wees.png").exists());

    // Ongebruikte video verwijderen.
    let r = t
        .send(
            "POST",
            "/admin/media/videos/delete",
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("content-type", "application/json")],
            r#"{"file":"clip.mp4"}"#,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!tmp.0.join("reply-media/clip.mp4").exists());
}

#[tokio::test]
async fn admin_audio_playlists_listeners_en_streaming() {
    let tmp = TempDir::new();
    let t = setup(&tmp, &[]);
    let god = login(&t, "u1").await;

    // Audio lijst & API
    let r = t.send("GET", "/admin/audio", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("Eerste"));

    let r = t.send("GET", "/admin/audio/api/albums", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Debuut"));

    let r = t
        .send(
            "POST",
            "/admin/audio/create-link",
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("content-type", "application/json")],
            r#"{"title":"Losse Link"}"#,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let created: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let link_id = created["id"].as_str().unwrap();

    let r = t.send("GET", &format!("/admin/audio/api/{link_id}"), &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Losse Link"));

    let r = t
        .send(
            "POST",
            &format!("/admin/audio/api/{link_id}"),
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("content-type", "application/json")],
            r#"{"title":"Hernamd","artist":"Nieuw"}"#,
        )
        .await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Hernamd"));

    // Cleanup dry-run ziet de link-only track als wees (geen media_id).
    let r = t.send("GET", "/admin/audio/cleanup", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("\"orphanCount\":1"));

    // Streaming: zonder header geweigerd, met X-Audio-Player toegestaan + byte-range + play_count.
    let r = t.send("GET", "/audio/stream/lied.mp3", &[("host", "klonkt.test")], "").await;
    assert_eq!(r.status, 403);

    let r = t.send("GET", "/audio/stream/lied.mp3", &[("host", "klonkt.test"), ("x-audio-player", "1"), ("range", "bytes=0-3")], "").await;
    assert_eq!(r.status, 206);
    assert_eq!(r.body, "0123");
    assert_eq!(r.header("content-range").as_deref(), Some("bytes 0-3/16"));
    let plays: i64 = t.db.conn().unwrap().query_row("SELECT COALESCE(play_count, 0) FROM audio_tracks WHERE id = 'tr1'", [], |r| r.get(0)).unwrap();
    assert_eq!(plays, 1);

    let r = t.send("GET", "/audio/stream/lied.mp3", &[("host", "klonkt.test"), ("x-audio-player", "1"), ("range", "bytes=99-100")], "").await;
    assert_eq!(r.status, 416);

    // Track -> post lookup
    let r = t.send("GET", "/audio/track/tr1/post", &[("host", "klonkt.test")], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("/gebruikt"));

    // Playlists CRUD
    let r = t.send("GET", "/admin/playlists", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);

    let r = t
        .send(
            "POST",
            "/admin/playlists/api",
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god), ("content-type", "application/json")],
            r#"{"title":"Mijn Mix","kind":"mixtape","track_ids":["tr1"]}"#,
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let pid = serde_json::from_str::<serde_json::Value>(&r.body).unwrap()["id"].as_str().unwrap().to_owned();

    let r = t.send("GET", &format!("/admin/playlists/api/{pid}"), &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Mijn Mix"));

    let r = t
        .send(
            "POST",
            &format!("/admin/playlists/api/{pid}/delete"),
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "",
        )
        .await;
    assert_eq!(r.status, 200);

    // Luisteraars
    let r = t.send("GET", "/admin/listeners", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
}

#[tokio::test]
async fn admin_migrate_en_export_en_import() {
    let tmp = TempDir::new();
    let t = setup(&tmp, &[]);
    let god = login(&t, "u1").await;

    let r = t.send("GET", "/admin/migrate", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("Migreren"));

    // Export geeft geldige zip.
    let mut req = Request::builder()
        .method("GET")
        .uri("/admin/migrate/export")
        .header("host", "klonkt.test")
        .header("cookie", &god)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo("203.0.113.9:40000".parse::<std::net::SocketAddr>().unwrap()));
    let r = t.request(req).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type").as_deref(), Some("application/zip"));

    // Droge import met een archief dat alleen een eigen zip bevat geeft 200 met verslag.
    let mut files = std::collections::BTreeMap::new();
    let manifest = serde_json::json!({
        "formatVersion": 1,
        "origin": "http://klonkt.test",
        "counts": { "posts": 1 },
    });
    files.insert("manifest.json".into(), klonkt::archive_export::ExportEntry::Bytes(manifest.to_string().into_bytes()));
    let posts_json = serde_json::json!([{
        "id": "imp-1", "slug": "geimporteerd", "title": "Geïmporteerd",
        "content": "<p>test</p>", "status": "published", "type": "post",
    }]);
    files.insert("posts.json".into(), klonkt::archive_export::ExportEntry::Bytes(posts_json.to_string().into_bytes()));
    let zip = klonkt::archive_export::zip_bytes(&files).unwrap();
    let mp = multipart_file("b1", "archief", "export.zip", "application/zip", &zip, &[]);
    let r = send_multipart(&t, "/admin/migrate/import", &god, "b1", mp).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let cnt: i64 = t.db.conn().unwrap().query_row("SELECT COUNT(*) FROM posts WHERE slug = 'geimporteerd'", [], |r| r.get(0)).unwrap();
    assert_eq!(cnt, 0, "droogloop raakt DB niet aan");
}

#[tokio::test]
async fn post_crud_en_paid_flow() {
    let tmp = TempDir::new();
    let t = setup(&tmp, &[]);
    let god = login(&t, "u1").await;

    // Nieuw formulier
    let r = t.send("GET", "/posts/new", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);

    // Aanmaken
    let r = t
        .send(
            "POST",
            "/posts/create",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "title=Hallo+Wereld&content=%3Cp%3ETekst%3C%2Fp%3E&status=published&type=post",
        )
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    assert_eq!(r.header("location").as_deref(), Some("/hallo-wereld"));

    // Bewerken
    let r = t.send("GET", "/posts/hallo-wereld/edit", &[("host", "klonkt.test"), ("cookie", &god)], "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("Hallo Wereld"));

    // Opslaan + nieuwe slug
    let r = t
        .send(
            "POST",
            "/posts/hallo-wereld/save",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "title=Gewijzigd&slug=admin&content=%3Cp%3ENieuw%3C%2Fp%3E&status=published&type=post",
        )
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    assert_eq!(r.header("location").as_deref(), Some("/admin-post"));

    // Afbeelding uploaden
    let mp = multipart_file("imgb", "image", "test.png", "image/png", TINY_PNG, &[]);
    let r = send_multipart(&t, "/posts/upload-image", &god, "imgb", mp).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("/media/post-images/"));

    // Verwijderen
    let r = t
        .send(
            "POST",
            "/posts/admin-post/delete",
            &[("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "",
        )
        .await;
    assert_eq!(r.status, 302);
    let cnt: i64 = t.db.conn().unwrap().query_row("SELECT COUNT(*) FROM posts WHERE slug = 'admin-post'", [], |r| r.get(0)).unwrap();
    assert_eq!(cnt, 0);

    // Paid zonder configuratie -> 404
    let r = t.send("GET", "/paid/link?post=gebruikt", &[("host", "klonkt.test")], "").await;
    assert_eq!(r.status, 404);
}
