//! Wat Express en zijn middleware rond elke route deden: beveiligingsheaders,
//! de rate limit op de federatiepaden, federatie uit, ETag en 304, paden zoals
//! Express ze matcht, en een database zonder schema.

mod common;

use axum::body::Body;
use axum::http::Request;
use common::TestApp;
use klonkt::Db;

fn klonkt() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "https://test.example")]);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    t
}

const HELMET: [(&str, &str); 12] = [
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("origin-agent-cluster", "?1"),
    ("referrer-policy", "strict-origin-when-cross-origin"),
    ("strict-transport-security", "max-age=31536000"),
    ("x-content-type-options", "nosniff"),
    ("x-dns-prefetch-control", "off"),
    ("x-download-options", "noopen"),
    ("x-frame-options", "SAMEORIGIN"),
    ("x-permitted-cross-domain-policies", "none"),
    ("x-xss-protection", "0"),
    ("permissions-policy", "camera=(), microphone=(), geolocation=(), browsing-topics=()"),
];

#[tokio::test]
async fn elk_antwoord_draagt_de_headers_van_helmet_ook_een_404() {
    let t = klonkt();
    for uri in ["/nodeinfo/2.1", "/bestaat-niet"] {
        let r = t.get(uri).await;
        for (name, value) in HELMET {
            assert_eq!(r.header(name), Some(value), "{uri}: {name}");
        }
        let csp = r.header("content-security-policy").unwrap();
        assert!(csp.starts_with("default-src 'none';script-src 'strict-dynamic' 'nonce-"), "{csp}");
        assert!(r.header("x-powered-by").is_none());
    }
    let a = t.get("/nodeinfo/2.1").await;
    let b = t.get("/nodeinfo/2.1").await;
    assert_ne!(a.header("content-security-policy"), b.header("content-security-policy"), "een nonce per verzoek");

    let strict = t.restart(&[("HSTS_STRICT", "1")]);
    assert_eq!(
        strict.get("/nodeinfo/2.1").await.header("strict-transport-security"),
        Some("max-age=31536000; includeSubDomains; preload")
    );
}

#[tokio::test]
async fn de_404_is_de_terugvalpagina_van_server_js() {
    let t = klonkt();
    let r = t.get("/bestaat-niet").await;
    assert_eq!(r.status, 404);
    assert_eq!(r.header("content-type"), Some("text/html; charset=utf-8"));
    assert!(r.body.contains("Pagina niet gevonden"));
    assert!(r.header("ratelimit-limit").is_none(), "buiten de federatiepaden geen rate limit");
}

#[tokio::test]
async fn de_federatiepaden_hebben_een_rate_limit_van_300_per_minuut() {
    let t = klonkt();
    let first = t.get("/.well-known/nodeinfo").await;
    assert_eq!(first.header("ratelimit-policy"), Some("300;w=60"));
    assert_eq!(first.header("ratelimit-limit"), Some("300"));
    assert_eq!(first.header("ratelimit-remaining"), Some("299"));
    assert_eq!(first.header("ratelimit-reset"), Some("60"));
    // Ook een pad onder /.well-known dat niet bestaat telt mee, zoals in Express.
    assert_eq!(t.get("/.well-known/bestaat-niet").await.header("ratelimit-remaining"), Some("298"));
    for _ in 0..298 {
        t.get("/nodeinfo/2.1").await;
    }
    let over = t.get("/.well-known/webfinger?resource=acct:kid@test.example").await;
    assert_eq!(over.status, 429);
    assert_eq!(over.body, "Too many requests, please try again later.");
    assert_eq!(over.header("ratelimit-remaining"), Some("0"));
    assert!(over.header("retry-after").is_some());
    assert!(over.header("content-security-policy").is_some(), "ook een 429 krijgt de headers van helmet");

    // Een ander adres heeft zijn eigen teller.
    let mut req = Request::builder().uri("/nodeinfo/2.1").body(Body::empty()).unwrap();
    req.extensions_mut().insert(axum::extract::ConnectInfo("198.51.100.4:1234".parse::<std::net::SocketAddr>().unwrap()));
    assert_eq!(t.request(req).await.status, 200);
}

#[tokio::test]
async fn met_de_federatie_uit_bestaan_webfinger_en_nodeinfo_niet() {
    let t = klonkt();
    t.exec("INSERT INTO app_settings (key, value) VALUES ('ap_enabled', '0')", []);
    for uri in ["/.well-known/webfinger?resource=acct:kid@test.example", "/.well-known/nodeinfo", "/nodeinfo/2.1", "/.well-known/host-meta"] {
        let r = t.get(uri).await;
        assert_eq!(r.status, 404, "{uri}");
        assert!(r.header("ratelimit-limit").is_none(), "{uri}: de hele router werd overgeslagen, de limiet ook");
    }
    // En meteen weer aan: geen cache die een herstart nodig heeft.
    t.exec("UPDATE app_settings SET value = '1' WHERE key = 'ap_enabled'", []);
    assert_eq!(t.get("/nodeinfo/2.1").await.status, 200);
}

#[tokio::test]
async fn een_bekende_etag_geeft_een_304() {
    let t = klonkt();
    let r = t.get("/.well-known/nodeinfo").await;
    let etag = r.header("etag").unwrap().to_owned();
    assert!(etag.starts_with("W/\""), "{etag}");
    let again = t.get_with("/.well-known/nodeinfo", &[("if-none-match", &etag)]).await;
    assert_eq!(again.status, 304);
    assert_eq!(again.body, "");
    assert_eq!(again.header("etag"), Some(etag.as_str()));
    let forced = t.get_with("/.well-known/nodeinfo", &[("if-none-match", &etag), ("cache-control", "no-cache")]).await;
    assert_eq!(forced.status, 200, "no-cache van de client wint");
}

#[tokio::test]
async fn paden_zoals_express_ze_matcht() {
    let t = klonkt();
    assert_eq!(t.get("//.well-known/nodeinfo").await.status, 200, "een proxy die //pad stuurt");
    assert_eq!(t.get("/nodeinfo/2.1/").await.status, 200, "een slash aan het eind");
}

#[tokio::test]
async fn head_geeft_de_headers_zonder_body() {
    let t = klonkt();
    let req = Request::builder().method("HEAD").uri("/nodeinfo/2.1").body(Body::empty()).unwrap();
    let r = t.request(req).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "");
    assert_eq!(r.header("content-type"), Some("application/json; charset=utf-8"));
}

#[test]
fn een_database_zonder_schema_wordt_geweigerd() {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("leeg-{}.sqlite", std::process::id()));
    let _file = common::TempFile(path.clone());
    let err = Db::open(&path, None).err().expect("een lege database is geen Klonkt");
    assert!(err.to_string().contains("geen Klonkt-schema"), "{err}");
}

#[test]
fn het_schema_van_node_laadt_compleet() {
    // Zo veel objecten als initializeDatabase() aanmaakt, min de schaduwtabellen
    // van FTS5 die bij hun virtuele tabel horen.
    let (db, _file) = common::fresh_db();
    let conn = db.conn().unwrap();
    let tables: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'posts_fts_%' AND name NOT LIKE 'sqlite_%'", [], |r| r.get(0))
        .unwrap();
    let in_fixture = common::SCHEMA.matches("\nCREATE TABLE ").count() + common::SCHEMA.matches("\nCREATE VIRTUAL TABLE ").count();
    assert_eq!(tables as usize, in_fixture);
    let rev: i64 = conn.query_row("SELECT n FROM ap_feed_rev", [], |r| r.get(0)).unwrap();
    assert_eq!(rev, 0, "de rij die de initialisatie neerzet staat er ook");
}

#[tokio::test]
async fn een_andere_methode_is_een_404_en_options_somt_de_methoden_op() {
    let t = klonkt();
    let send = |method: &str, uri: &str| Request::builder().method(method).uri(uri).body(Body::empty()).unwrap();
    let options = t.request(send("OPTIONS", "/.well-known/webfinger")).await;
    assert_eq!(options.status, 200, "Express antwoordt zelf op OPTIONS");
    assert_eq!(options.header("allow"), Some("GET,HEAD"));
    assert_eq!(options.body, "GET,HEAD");
    assert_eq!(options.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(options.header("ratelimit-limit"), Some("300"), "ook OPTIONS telt mee voor de rate limit");
    for method in ["POST", "PUT", "DELETE"] {
        let r = t.request(send(method, "/nodeinfo/2.1")).await;
        assert_eq!(r.status, 404, "{method}: Express kent geen 405");
        assert!(r.header("allow").is_none(), "{method}");
    }
}
