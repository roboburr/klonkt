//! Een foto vertelt niet waar hij genomen is (shaer-5la3), langs de routes:
//! wat onder /media komt verliest zijn plek, en wat niet te lezen is wordt
//! geweigerd (422) en niet bewaard. De bytes zelf toetst `media_privacy.rs`.

mod common;

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{FORM, HASH, TestApp, TestResponse, cookie};

const PLACE: &[u8] = b"52.3781";
const STRIP_FAILED: &str = "This file could not be read, so it was not saved.";

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn seg(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, marker];
    out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// Een kleine JPEG met de plek in XMP en in een commentaar.
fn phone_jpeg() -> Vec<u8> {
    [
        &[0xff, 0xd8][..],
        &seg(0xe1, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta exif:GPSLatitude=\"52.3781N\"/>"),
        &seg(0xfe, b"genomen op 52.3781"),
        &seg(0xdb, &[0, 1, 2, 3]),
        &seg(0xc0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]),
        &seg(0xda, &[1, 1, 0, 0, 63, 0]),
        &[0x12, 0xff, 0x00, 0x34, 0xff, 0xd9],
    ]
    .concat()
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(name: &str) -> (TestApp, Dir) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("privacy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let media = dir.join("media").to_string_lossy().into_owned();
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("MEDIA_PATH", &media)]);
    t.db.conn()
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'u1', 'u1@t', '{HASH}', 'god');
             INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'kid', 'Kid', 'u1', 1);"
        ))
        .unwrap();
    (t, Dir(dir))
}

async fn login(t: &TestApp) -> String {
    let r = t.send("POST", "/auth/login", &[FORM, ("host", "klonkt.test")], "username=u1&password=geheim").await;
    assert_eq!(r.status, 302, "{}", r.body);
    cookie(&r)
}

async fn upload(t: &TestApp, uri: &str, cookie: &str, field: &str, filename: &str, mime: &str, data: &[u8]) -> TestResponse {
    let b = "grens";
    let mut body = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
    let mut req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("host", "klonkt.test")
        .header("origin", "http://klonkt.test")
        .header("cookie", cookie)
        .header("content-type", format!("multipart/form-data; boundary={b}"))
        .body(Body::from(body))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo("203.0.113.9:40000".parse::<std::net::SocketAddr>().unwrap()));
    t.request(req).await
}

fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).map(|d| d.map(|e| e.unwrap().path()).collect()).unwrap_or_default()
}

#[tokio::test]
async fn een_postafbeelding_verliest_zijn_plek_en_onleesbaar_wordt_geweigerd() {
    let (t, dir) = setup("post");
    let c = login(&t).await;
    let images = dir.0.join("media/post-images");

    let r = upload(&t, "/posts/upload-image", &c, "image", "strand.jpg", "image/jpeg", &phone_jpeg()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let j = r.json();
    let name = j["url"].as_str().unwrap().strip_prefix("/media/post-images/").unwrap().to_owned();
    let stored = std::fs::read(images.join(&name)).unwrap();
    assert!(!contains(&stored, PLACE) && !contains(&stored, b"xap/1.0"), "de plek blijft buiten /media");
    assert!(j["size"].as_u64().unwrap() < phone_jpeg().len() as u64, "de maat is die van het schone bestand");

    let r = upload(&t, "/posts/upload-image", &c, "image", "kapot.jpg", "image/jpeg", b"geen foto").await;
    assert_eq!((r.status.as_u16(), r.json()["error"].as_str()), (422, Some(STRIP_FAILED)));
    assert_eq!(files(&images).len(), 1, "niets bewaard");
}

#[tokio::test]
async fn antwoordmedia_film_en_foto() {
    let (t, dir) = setup("reply");
    let c = login(&t).await;
    let reply = dir.0.join("media/reply-media");

    let r = upload(&t, "/posts/upload-reply-media", &c, "media", "film.mp4", "video/mp4", b"geen film, wel 52.3781").await;
    assert_eq!((r.status.as_u16(), r.json()["error"].as_str()), (422, Some(STRIP_FAILED)));
    assert!(files(&reply).is_empty(), "een onleesbare film blijft niet staan");

    let r = upload(&t, "/posts/upload-reply-media", &c, "media", "Strand.JPG", "image/jpeg", &phone_jpeg()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let url = r.json()["url"].as_str().unwrap().to_owned();
    let stored = std::fs::read(reply.join(url.strip_prefix("/media/reply-media/").unwrap())).unwrap();
    assert!(!contains(&stored, PLACE));
}

#[tokio::test]
async fn profielfoto_en_avatar_weigeren_wat_niet_te_lezen_is() {
    let (t, dir) = setup("avatar");
    let c = login(&t).await;
    let r = upload(&t, "/admin/sites/upload-photo", &c, "photo", "ik.png", "image/png", b"geen png").await;
    assert_eq!(r.status, 422);
    assert_eq!(r.json(), serde_json::json!({ "ok": false, "error": STRIP_FAILED }));

    let r = upload(&t, "/account/avatar", &c, "avatar", "ik.webp", "image/webp", b"RIFF").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some(format!("/account?error={}", common::enc(STRIP_FAILED)).as_str()));
    assert!(files(&dir.0.join("media/avatars")).is_empty());
}
