//! De og-afbeelding van stap 4, ronde 4 (`GET /og/:slug.png`).

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{SCHEMA, SECRET};
use klonkt::{App, AppState, Db};
use rusqlite::params;
use tower::ServiceExt;

struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static DIR_SEQ: AtomicUsize = AtomicUsize::new(0);

struct OgApp {
    db: Db,
    app: App,
    dir: Arc<TestDir>,
}

impl OgApp {
    fn new(env: &[(&str, &str)]) -> Self {
        let n = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("klonkt-og-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let db_path = root.join("database.sqlite");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(&format!("BEGIN;\n{SCHEMA}\nCOMMIT;")).unwrap();
        drop(conn);

        let mut pairs: Vec<(&str, &str)> = vec![("DATABASE_PATH", db_path.to_str().unwrap()), ("SESSION_SECRET", SECRET)];
        pairs.extend_from_slice(env);
        let cfg = common::config(&pairs);
        let db = Db::open(&db_path, cfg.public_base_url.as_deref()).unwrap();
        let app = klonkt::app(AppState::new(cfg, db.clone()));
        Self { db, app, dir: Arc::new(TestDir(root)) }
    }

    fn seed_site(&self) {
        let conn = self.db.conn().unwrap();
        conn.execute(
            "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'u1', 'u1@t', 'x', 'god')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sites (id, slug, title, tagline, palette, accent, theme_override, owner_id, is_primary) VALUES (?,?,?,?,?,?,?,'u1',1)",
            params!["s1", "kid", "Klonkt Demo", "Geluid zonder ruis", "ocean", "#2563eb", "light"],
        )
        .unwrap();
    }

    async fn req(&self, method: &str, uri: &str, headers: &[(&str, &str)]) -> common::TestResponse {
        let mut b = axum::http::Request::builder().method(method).uri(uri).header("host", "klonkt.test");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let req = b.body(axum::body::Body::empty()).unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = http_body_util::BodyExt::collect(res.into_body()).await.unwrap().to_bytes().to_vec();
        common::TestResponse { status, headers, body: String::from_utf8_lossy(&bytes).into_owned(), bytes }
    }
}

#[tokio::test]
async fn og_kaart_wordt_getekend_en_gecachet() {
    let app = OgApp::new(&[]);
    app.seed_site();

    let r = app.req("GET", "/og/kid.png", &[]).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("image/png"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=86400"));
    let etag = r.header("etag").expect("ETag op PNG").to_owned();
    assert!(etag.starts_with("W/\""));

    // Geldige 1200x630 PNG met zichtbare inhoud.
    assert!(r.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let width = u32::from_be_bytes(r.bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(r.bytes[20..24].try_into().unwrap());
    assert_eq!((width, height), (1200, 630));
    assert!(r.bytes.len() > 5000, "PNG moet getekende tekst en achtergrond bevatten");

    // De kaart ligt nu op schijf onder <data>/og/.
    let og_dir = app.dir.0.join("og");
    let files: Vec<_> = std::fs::read_dir(&og_dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(files[0].path()).unwrap(), r.bytes);

    // 304 via If-None-Match, HEAD en OPTIONS.
    let cached = app.req("GET", "/og/kid.png", &[("if-none-match", &etag)]).await;
    assert_eq!(cached.status, 304);
    assert!(cached.bytes.is_empty());
    assert!(cached.header("content-type").is_none());

    let head = app.req("HEAD", "/og/kid.png", &[]).await;
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-type"), Some("image/png"));
    assert_eq!(head.header("etag"), Some(etag.as_str()));
    assert!(head.bytes.is_empty());

    let opt = app.req("OPTIONS", "/og/kid.png", &[]).await;
    assert_eq!(opt.status, 200);
    assert_eq!(opt.header("allow"), Some("GET,HEAD"));
}

#[tokio::test]
async fn og_leest_bestaande_cache_en_valt_terug() {
    let app = OgApp::new(&[]);
    app.seed_site();

    // Eerst de echte key laten aanmaken, daarna de cache vervangen door andere bytes.
    assert_eq!(app.req("GET", "/og/kid.png", &[]).await.status, 200);
    let cached_path = std::fs::read_dir(app.dir.0.join("og")).unwrap().flatten().next().unwrap().path();
    let sentinel = b"\x89PNG\r\n\x1a\nnode-cache-hit".to_vec();
    std::fs::write(&cached_path, &sentinel).unwrap();

    let hit = app.req("GET", "/OG/kid.PNG/", &[]).await;
    assert_eq!(hit.status, 200);
    assert_eq!(hit.bytes, sentinel);

    // Onbekende site: lege 404 (geen HTML-pagina).
    let miss = app.req("GET", "/og/onbekend.png", &[]).await;
    assert_eq!(miss.status, 404);
    assert!(miss.bytes.is_empty());

    // Ongeldige vormen vallen door naar de shell-404 (of 400 bij foute encoding).
    assert_eq!(app.req("GET", "/og/%E0.png", &[]).await.status, 400);
    for p in ["/og/.png", "/og/sub/kid.png"] {
        let r = app.req("GET", p, &[]).await;
        assert_eq!(r.status, 404, "{p}");
        assert!(r.body.contains("<!DOCTYPE html>"), "{p} hoort door te vallen naar pages/404");
    }
    let post = app.req("POST", "/og/kid.png", &[]).await;
    assert_eq!(post.status, 404);
    assert!(post.body.contains("<!DOCTYPE html>"));

    // Ontbrekend font zonder cache geeft genadig een lege 404.
    let no_font = OgApp::new(&[("ASSETS_DIR", "/nonexistent")]);
    no_font.seed_site();
    let miss_font = no_font.req("GET", "/og/kid.png", &[]).await;
    assert_eq!(miss_font.status, 404);
    assert!(miss_font.bytes.is_empty());

    // In PAP hangt /og niet; in ward-modus wel (vóór de wardpoort).
    let pap = OgApp::new(&[("KLONKT_MODE", "pap")]);
    pap.seed_site();
    let r_pap = pap.req("GET", "/og/kid.png", &[]).await;
    assert_eq!(r_pap.status, 404);
    assert!(r_pap.body.contains("<!DOCTYPE html>"));

    let ward = OgApp::new(&[]);
    ward.seed_site();
    ward.db
        .conn()
        .unwrap()
        .execute(
            "INSERT INTO ap_guardianships (slug, role, other_uri, status, created_at) VALUES ('kid', 'ward', 'https://v.example/users/a', 'accepted', '2026-01-01 00:00:00')",
            [],
        )
        .unwrap();
    let r_ward = ward.req("GET", "/og/kid.png", &[]).await;
    assert_eq!(r_ward.status, 200);
    assert_eq!(r_ward.header("content-type"), Some("image/png"));
}
