//! OpenWebAuth, voor zover het de sessie raakt: `?owt=` inwisselen en
//! `/owa/logout`, uit routes/openwebauth.js en services/OpenWebAuthService.js.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{any, get};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{FORM, HASH, TestApp, cookie};
use klonkt::ap::transport::http_date_now;
use klonkt::routes::owa::{decrypt_token, encrypt_token_for, to_bdest};
use rsa::RsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer};
use rusqlite::params;
use serde_json::json;
use tokio::net::TcpListener;

const GAST: &str = "https://elders.example/users/gast";

fn klonkt(env: &[(&str, &str)]) -> TestApp {
    let t = TestApp::new(env);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@t', ?, 'god')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    let now = jiff::Timestamp::now().as_millisecond();
    for (token, age) in [("vers", 0), ("vers2", 1_000), ("vers3", 2_000), ("oud", 4 * 60_000), ("heel-oud", 60 * 60_000)] {
        t.exec("INSERT INTO owa_tokens (token, actor_uri, created_at) VALUES (?, ?, ?)", params![token, GAST, now - age]);
    }
    t
}

fn tokens(t: &TestApp) -> Vec<String> {
    let conn = t.db.conn().unwrap();
    let mut stmt = conn.prepare("SELECT token FROM owa_tokens ORDER BY token").unwrap();
    stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

#[tokio::test]
async fn een_token_wordt_eenmalig_een_gast_in_de_sessie() {
    let t = klonkt(&[]);
    let r = t.get("/?owt=vers&x=1&zid=a%40b.c").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/?x=1")));
    let c = cookie(&r);
    let owa = &t.session(&c).unwrap()["owa"];
    assert_eq!(owa["actor"], GAST);
    assert!(owa["at"].as_i64().unwrap() > 1_700_000_000_000, "milliseconden, zoals Date.now(): {owa}");
    assert_eq!(tokens(&t), ["vers2", "vers3"], "op, en wat over tijd was ook weg");

    // Nog een keer: geen gast, wel weg uit de URL.
    let r = t.get("/?owt=vers").await;
    assert_eq!((r.status.as_u16(), r.header("location"), r.header("set-cookie")), (302, Some("/"), None));

    // Ook voor wie al ingelogd is; die blijft dat.
    let login = t.send("POST", "/auth/login", &[FORM], "username=god&password=geheim").await;
    let mine = cookie(&login);
    let r = t.get_with("/auth/login?owt=vers2&next=%2Fa", &[("cookie", &mine)]).await;
    assert_eq!(r.header("location"), Some("/auth/login?next=%2Fa"), "ook voor de routes van /auth");
    let s = t.session(&mine).unwrap();
    assert_eq!((s["user"]["id"].clone(), s["owa"]["actor"].clone()), (json!("u1"), json!(GAST)));
}

#[tokio::test]
async fn de_federatie_zelf_raakt_de_token_niet_aan() {
    let t = klonkt(&[]);
    let r = t.get_with("/ap/users/band?owt=vers3", &[("accept", "application/activity+json")]).await;
    assert_eq!(r.status, 200);
    assert_eq!(tokens(&t).len(), 5, "niets ingewisseld");
    // Een pad onder /ap zonder route komt wel bij de rest van de app.
    let r = t.get("/ap/users/band/onbekend?owt=vers3").await;
    assert_eq!(r.header("location"), Some("/ap/users/band/onbekend"));
    // Zonder federatie bestaat /ap niet, en wisselt de app ook daar in.
    t.exec("INSERT INTO app_settings (key, value) VALUES ('ap_enabled', '0')", []);
    let r = t.get("/ap/users/band?owt=vers2").await;
    assert_eq!(r.header("location"), Some("/ap/users/band"));
}

#[tokio::test]
async fn wat_geen_token_is_gaat_gewoon_door() {
    let t = klonkt(&[]);
    for (method, path) in [("GET", "/nergens?owt="), ("HEAD", "/nergens?owt=vers"), ("POST", "/nergens?owt=vers")] {
        let r = t.send(method, path, &[], "").await;
        assert_eq!(r.status, 404, "{method} {path}");
    }
    assert_eq!(tokens(&t).len(), 5);
    // De URL zoals URLSearchParams hem opnieuw schreef, met de slash aan het eind.
    let r = t.get("/nergens/?owt=x&y=%20+%7e").await;
    assert_eq!(r.header("location"), Some("/nergens/?y=++%7E"));
    // BEWUST ANDERS DAN NODE: daar bleef `owt[]` staan, en stuurde de URL naar zichzelf.
    let r = t.get("/a?owt[]=x&b=1").await;
    assert_eq!(r.header("location"), Some("/a?b=1"));
}

#[tokio::test]
async fn uitloggen_als_gast_laat_een_lokale_inlog_staan() {
    let t = klonkt(&[("PUBLIC_BASE_URL", "https://klonkt.example//")]);
    let login = t.send("POST", "/auth/login", &[FORM], "username=god&password=geheim").await;
    let mine = cookie(&login);
    t.get_with("/?owt=vers", &[("cookie", &mine)]).await;
    assert!(t.session(&mine).unwrap().get("owa").is_some());

    let r = t.get_with("/owa/logout?next=%2Fterug%3Fa%3D1&owt=vers2", &[("cookie", &mine)]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("https://klonkt.example/terug?a=1")));
    let s = t.session(&mine).unwrap();
    assert!(s.get("owa").is_none() && s["user"]["id"] == "u1", "{s}");
    assert_eq!(tokens(&t), ["vers2", "vers3"], "/owa/logout komt voor de middleware");

    for (next, to) in [("%2F%2Fkwaad.example", "https://klonkt.example/"), ("https%3A%2F%2Fkwaad.example", "https://klonkt.example/"), ("", "https://klonkt.example/")] {
        let r = t.get(&format!("/owa/logout?next={next}")).await;
        assert_eq!(r.header("location"), Some(to), "{next}");
        assert_eq!(r.header("set-cookie"), None, "zonder sessie valt er niets te bewaren");
    }
}

struct FakeRemote {
    host: String,
    base: String,
    priv_pem: String,
    pub_pem: String,
}

async fn start_remote() -> Arc<FakeRemote> {
    let key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = format!("127.0.0.1:{port}");
    let base = format!("http://{host}");
    let remote = Arc::new(FakeRemote {
        host,
        base: base.clone(),
        priv_pem: key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string(),
        pub_pem: key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap(),
    });
    let st = remote.clone();
    let app = Router::new()
        .route(
            "/users/mee",
            get(move |State(r): State<Arc<FakeRemote>>| async move {
                let id = format!("{}/users/mee", r.base);
                let doc = json!({
                    "@context": "https://www.w3.org/ns/activitystreams",
                    "id": id,
                    "type": "Person",
                    "publicKey": { "id": format!("{id}#main-key"), "owner": id, "publicKeyPem": r.pub_pem },
                });
                (StatusCode::OK, [("content-type", "application/activity+json")], serde_json::to_string(&doc).unwrap())
                    .into_response()
            }),
        )
        .route(
            "/.well-known/webfinger",
            get(move |State(r): State<Arc<FakeRemote>>| async move {
                let jrd = json!({
                    "subject": format!("{}/", r.base),
                    "links": [{ "rel": "http://purl.org/openwebauth/v1", "href": format!("{}/owa/token", r.base) }],
                });
                (StatusCode::OK, [("content-type", "application/jrd+json")], serde_json::to_string(&jrd).unwrap())
                    .into_response()
            }),
        )
        .route(
            "/owa/token",
            any(move |State(r): State<Arc<FakeRemote>>, headers: axum::http::HeaderMap| async move {
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                if !auth.starts_with("Signature ") || !headers.contains_key("x-open-web-auth") {
                    return (StatusCode::UNAUTHORIZED, r#"{"success":false}"#).into_response();
                }
                let enc = encrypt_token_for("doeltoken-1234567890abcd", &r.pub_pem).unwrap();
                let _ = enc;
                // Geef een geldig token niet terug voor andermans sleutel: laat /owa/token
                // desnoods de publieke sleutel van de home-actor gebruiken; hieronder overschrijven we met /owa/token-home.
                (StatusCode::BAD_REQUEST, r#"{"success":false}"#).into_response()
            }),
        )
        .with_state(st);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    remote
}

fn sign_auth(key_id: &str, priv_pem: &str, method: &str, path: &str, host: &str, date: &str) -> String {
    let key = RsaPrivateKey::from_pkcs8_pem(priv_pem).unwrap();
    let signer = SigningKey::<Sha256>::new(key);
    let msg = format!("(request-target): {} {path}\nhost: {host}\ndate: {date}", method.to_ascii_lowercase());
    let sig = STANDARD.encode(signer.sign(msg.as_bytes()).to_bytes());
    format!("Signature keyId=\"{key_id}\",algorithm=\"rsa-sha256\",headers=\"(request-target) host date\",signature=\"{sig}\"")
}

#[tokio::test]
async fn owa_token_geeft_versleuteld_token_bij_geldige_authorization_signature() {
    let remote = start_remote().await;
    let t = klonkt(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("AP_ALLOW_HOSTS", &remote.host)]);

    // Zonder handtekening of met foute handtekening: 401.
    let r = t.get("/owa/token").await;
    assert_eq!((r.status.as_u16(), r.json()), (401, json!({ "success": false })));
    let r = t
        .get_with("/owa/token", &[("authorization", "Signature keyId=\"https://elders.example/u#main-key\",signature=\"bm9wZQ==\"")])
        .await;
    assert_eq!((r.status.as_u16(), r.json()), (401, json!({ "success": false })));

    // Met geldige Authorization: Signature tegen onze nep-actor -> versleuteld token dat we weer inwisselen.
    let date = http_date_now();
    let key_id = format!("{}/users/mee#main-key", remote.base);
    let auth = sign_auth(&key_id, &remote.priv_pem, "POST", "/owa/token", "klonkt.test", &date);
    let r = t
        .send("POST", "/owa/token", &[("host", "klonkt.test"), ("date", &date), ("authorization", &auth)], "")
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let j = r.json();
    assert_eq!(j["success"], true);
    let raw = decrypt_token(j["encrypted_token"].as_str().unwrap(), &remote.priv_pem).unwrap();

    let red = t.get(&format!("/?owt={}", common::enc(&raw))).await;
    assert_eq!(red.status, 302);
    let c = cookie(&red);
    assert_eq!(t.session(&c).unwrap()["owa"]["actor"], format!("{}/users/mee", remote.base));
}

#[tokio::test]
async fn owa_login_en_zid_sturen_door_of_met_fout_terug() {
    let t = klonkt(&[("PUBLIC_BASE_URL", "http://klonkt.test")]);

    // Ongeldige handle op POST /owa/login -> terug naar veilige next met owa_error=1.
    let r = t.send("POST", "/owa/login", &[FORM], "handle=geen-host&next=%2Ffans").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("http://klonkt.test/fans?owa_error=1")));

    // Kwaadaardige next wordt ingeslikt naar /.
    let r = t.send("POST", "/owa/login", &[FORM], "handle=&next=%2F%2Fkwaad.example").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("http://klonkt.test/?owa_error=1")));

    // `?zid=` logt nooit iemand in (impersonatie-aanval) en laat geen sessie achter.
    let r = t.get("/een-bericht?zid=bob%40elders.example").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("set-cookie"), None);
    let loc = r.header("location").unwrap();
    assert!(
        loc.starts_with("https://elders.example/magic?owa=1&bdest=") || loc == "http://klonkt.test/een-bericht",
        "onverwachte redirect: {loc}"
    );
    if loc.starts_with("https://elders.example") {
        assert!(loc.contains(&to_bdest("http://klonkt.test/een-bericht")));
    }

    // Wie al als gast is ingelogd slaat `?zid=` over.
    let red = t.get("/?owt=vers").await;
    let c = cookie(&red);
    let r = t.get_with("/?zid=bob%40elders.example", &[("cookie", &c)]).await;
    assert_ne!(r.status, 302, "gast blijft gewoon op de pagina");
}

#[tokio::test]
async fn magic_toestemming_rondgang_en_rate_limit() {
    // Een nep-doel dat verzoeken signeert/uitgeeft met onze eigen publieke sleutel van `band`.
    let t_tmp = klonkt(&[]);
    let (pub_pem_band, _) = klonkt::ap::actor::get_or_create_keys(&t_tmp.db.conn().unwrap(), "band").unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let target_host = format!("127.0.0.1:{port}");
    let target_base = format!("http://{target_host}");
    let pub_arc = Arc::new(pub_pem_band);
    let base_arc = Arc::new(target_base.clone());
    let app = Router::new()
        .route(
            "/.well-known/webfinger",
            get({
                let b = base_arc.clone();
                move || {
                    let b = b.clone();
                    async move {
                        let jrd = json!({
                            "subject": format!("{b}/"),
                            "links": [{ "rel": "http://purl.org/openwebauth/v1", "href": format!("{b}/owa/token") }],
                        });
                        (StatusCode::OK, [("content-type", "application/jrd+json")], serde_json::to_string(&jrd).unwrap())
                            .into_response()
                    }
                }
            }),
        )
        .route(
            "/owa/token",
            any({
                let p = pub_arc.clone();
                move |headers: axum::http::HeaderMap| {
                    let p = p.clone();
                    async move {
                        let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                        if !auth.starts_with("Signature ") || !headers.contains_key("x-open-web-auth") {
                            return (StatusCode::UNAUTHORIZED, r#"{"success":false}"#).into_response();
                        }
                        let enc = encrypt_token_for("doel-token-ABCDEFGHIJKLMNOP", &p).unwrap();
                        (
                            StatusCode::OK,
                            [("content-type", "application/json")],
                            json!({ "success": true, "encrypted_token": enc }).to_string(),
                        )
                            .into_response()
                    }
                }
            }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Zorg dat onze app precies dezelfde `band`-sleutel gebruikt.
    let t = t_tmp.restart(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("AP_ALLOW_HOSTS", &target_host)]);

    let bdest_url = format!("{target_base}/pagina?foo=1");
    let bdest = to_bdest(&bdest_url);

    // Anonieme GET /magic -> door naar /auth/login met next.
    let r = t.get(&format!("/magic?bdest={bdest}")).await;
    assert_eq!(r.status, 302);
    assert!(r.header("location").unwrap().starts_with("/auth/login?next="));

    // Rommel in bdest -> 400.
    let r = t.get("/magic?bdest=niet-hex").await;
    assert_eq!(r.status, 400);

    // Ingelogd als eigenaar -> consent-scherm + POST /magic -> terug met ?owt=...
    let login = t.send("POST", "/auth/login", &[FORM], "username=god&password=geheim").await;
    let mine = cookie(&login);

    let r = t.get_with(&format!("/magic?bdest={bdest}"), &[("cookie", &mine)]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("band") && r.body.contains(&target_host), "{}", r.body);

    let r = t
        .send("POST", "/magic", &[FORM, ("cookie", &mine)], &format!("bdest={bdest}&slug=band"))
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    let loc = r.header("location").unwrap();
    assert_eq!(loc, format!("{bdest_url}&owt=doel-token-ABCDEFGHIJKLMNOP"));

    // De 21e keer binnen een uur -> 429 van owaMagicLimiter.
    for _ in 0..19 {
        let ok = t.send("POST", "/magic", &[FORM, ("cookie", &mine)], "bdest=rommel&slug=band").await;
        assert_eq!(ok.status, 400);
    }
    let beperkt = t.send("POST", "/magic", &[FORM, ("cookie", &mine)], "bdest=rommel&slug=band").await;
    assert_eq!(beperkt.status, 429);

    // Gebruiker zonder eigen site krijgt 403 op GET /magic.
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'zonder', 'u2@t', ?, 'viewer')", params![HASH]);
    let l2 = t.send("POST", "/auth/login", &[FORM], "username=zonder&password=geheim").await;
    let c2 = cookie(&l2);
    let r = t.get_with(&format!("/magic?bdest={bdest}"), &[("cookie", &c2)]).await;
    assert_eq!(r.status, 403);
}
