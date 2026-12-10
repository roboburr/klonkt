//! De statische bestanden van stap 4, ronde 4: /assets, /media en /themes
//! zoals express.static en sendFile ze stuurden. De vergelijking byte voor
//! byte met Node doet tools/parity.mjs; hier staat wat in elk geval moet.

mod common;

use common::TestApp;

const HOST: (&str, &str) = ("host", "klonkt.test");

fn app() -> (TestApp, std::path::PathBuf) {
    let media = std::env::temp_dir().join(format!("klonkt-media-{}", std::process::id()));
    std::fs::create_dir_all(media.join("map")).unwrap();
    std::fs::write(media.join("doc.pdf"), "%PDF-1.4 klonkt").unwrap();
    std::fs::write(media.join(".verborgen"), "geheim").unwrap();
    let assets = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/assets");
    let t = TestApp::new(&[("ASSETS_DIR", assets), ("MEDIA_PATH", media.to_str().unwrap())]);
    (t, media)
}

#[tokio::test]
async fn assets_en_media() {
    let (t, _media) = app();
    let r = t.get_with("/assets/css/audio.css", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("text/css; charset=UTF-8"));
    assert_eq!(r.header("accept-ranges"), Some("bytes"));
    let etag = r.header("etag").unwrap().to_owned();
    assert!(etag.starts_with("W/\""));

    // Al in de cache: de 304 zonder inhoud.
    let r = t.get_with("/assets/css/audio.css", &[HOST, ("if-none-match", &etag)]).await;
    assert_eq!(r.status, 304);
    assert!(r.body.is_empty() && r.header("content-type").is_none());

    // Eén bereik: de 206.
    let r = t.get_with("/media/doc.pdf", &[HOST, ("range", "bytes=2-4")]).await;
    assert_eq!(r.status, 206);
    assert_eq!(r.body, "DF-");
    assert_eq!(r.header("content-range"), Some("bytes 2-4/15"));
    assert_eq!(r.header("cross-origin-resource-policy"), Some("cross-origin"));

    // Een map zonder slash: naar de map met slash. Met slash en zonder
    // index.html: door naar de rest van de app (de 404).
    let r = t.get_with("/assets/css?x=1", &[HOST]).await;
    assert_eq!(r.status, 301);
    assert_eq!(r.header("location"), Some("/assets/css/?x=1"));
    assert_eq!(t.get_with("/assets/", &[HOST]).await.status, 404);
    assert_eq!(t.get_with("/media/map/", &[HOST]).await.status, 404);

    // Buiten de map, verborgen, of niet te decoderen: niet geserveerd.
    for p in ["/assets/%2e%2e/package.json", "/media/.verborgen", "/assets/%E0", "/assets/niets.css"] {
        let r = t.get_with(p, &[HOST]).await;
        assert!(r.status == 404 || r.status == 400, "{p}: {}", r.status);
        assert!(!r.body.contains("geheim"), "{p}");
    }
}

#[tokio::test]
async fn themas_en_verkleinen() {
    let (t, _media) = app();
    let r = t.get_with("/themes/sidebar/1.0.0/layout.css", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(t.get_with("/themes/sidebar/9.9.9/layout.css", &[HOST]).await.status, 404);
    assert_eq!(t.get_with("/themes/sidebar/1.0.0/geheim.txt", &[HOST]).await.status, 404);

    // Verkleinen doet Rust nog niet: naar het origineel, zoals Node als het
    // verkleinen mislukte.
    let r = t.get_with("/media/thumb/96/avatars/a%20b.png", &[HOST]).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/media/avatars/a%20b.png"));
    assert_eq!(t.get_with("/media/thumb/97/a.png", &[HOST]).await.status, 400);
    assert_eq!(t.get_with("/img/a/96?u=https%3A%2F%2Fx.example%2Fa.png&s=fout", &[HOST]).await.status, 400);
}
