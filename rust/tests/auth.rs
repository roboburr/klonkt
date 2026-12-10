//! Sessies, inloggen en de poorten: routes/auth.js, express-session met de
//! SqliteSessionStore, `checkOrigin` en de kijkerpoort uit server.js.

mod common;

use common::{SECRET, TestApp, enc};
use rusqlite::params;
use serde_json::{Value, json};

/// `geheim`, gehasht door bcryptjs zoals Node dat doet (kost 4, voor de snelheid).
const HASH: &str = "$2a$04$EDVVAL4p4RbhuNEPz66kJ.YkZzJgC.VtvoX/4R4qm6yMpA5.3mP.6";
const FORM: (&str, &str) = ("content-type", "application/x-www-form-urlencoded");

fn klonkt(env: &[(&str, &str)]) -> TestApp {
    let t = TestApp::new(env);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, palette, theme) VALUES ('u1', 'god', 'god@t', ?, 'god', 'sage', 'dark')",
        params![HASH],
    );
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'kijk', 'kijk@t', ?, 'kijker')", params![HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u3', 'google', 'g@t', '!google-oauth', 'god')", []);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t
}

/// `naam=waarde` uit de Set-Cookie, om terug te sturen.
fn cookie(r: &common::TestResponse) -> String {
    let c = r.header("set-cookie").unwrap_or_else(|| panic!("geen cookie: {} {:?}", r.status, r.headers));
    c.split(';').next().unwrap().to_owned()
}

/// De sid in zo'n cookie.
fn sid(cookie: &str) -> String {
    let v = klonkt::js::decode_uri_component(cookie.split_once('=').unwrap().1).unwrap();
    let signed = v.strip_prefix("s:").unwrap();
    signed[..signed.rfind('.').unwrap()].to_owned()
}

fn row(t: &TestApp, sid: &str) -> Option<(Value, String)> {
    t.db.conn()
        .unwrap()
        .query_row("SELECT data, expiresAt FROM sessions WHERE sid = ?", [sid], |r| {
            Ok((serde_json::from_str(&r.get::<_, String>(0)?).unwrap(), r.get(1)?))
        })
        .ok()
}

async fn login(t: &TestApp, body: &str) -> common::TestResponse {
    t.send("POST", "/auth/login", &[FORM, ("host", "klonkt.test")], body).await
}

#[tokio::test]
async fn inloggen_zet_de_gebruiker_in_een_nieuwe_sessie() {
    let t = klonkt(&[]);
    let r = login(&t, "username=god&password=geheim&next=%2Fadmin").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location"), Some("/admin"));
    let set = r.header("set-cookie").unwrap();
    assert!(set.starts_with("pcms.sid=s%3A"), "{set}");
    assert!(set.ends_with("; HttpOnly; SameSite=Lax"), "in ontwikkeling zonder Secure: {set}");
    assert_eq!(r.header("ratelimit-remaining"), Some("4"), "de headers tellen de poging nog mee");

    let c = cookie(&r);
    let (data, expires_at) = row(&t, &sid(&c)).expect("de sessie is bewaard");
    assert_eq!(
        data["user"],
        json!({ "id": "u1", "username": "god", "email": "god@t", "role": "god", "avatar_url": null, "palette": "sage", "theme": "dark", "readonly": false })
    );
    let keys: Vec<&str> = data["cookie"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["originalMaxAge", "expires", "secure", "httpOnly", "path", "sameSite"]);
    assert_eq!(data["cookie"]["expires"], expires_at.as_str());

    // Met die cookie is inloggen niet meer nodig, en blijft de cookie staan.
    let r = t.get_with("/auth/login?next=%2Fdaar", &[("cookie", &c)]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/daar")));
    assert_eq!(r.header("set-cookie"), None, "een onveranderde sessie krijgt geen nieuwe cookie");
    let r = t.get_with("/auth/login?next=%2F%2Fkwaad.test", &[("cookie", &c)]).await;
    assert_eq!(r.header("location"), Some("/"), "next naar een andere site telt niet");
    let r = t.get_with("/auth/reset-request", &[("cookie", &c)]).await;
    assert_eq!(r.header("location"), Some("/"));
}

#[tokio::test]
async fn een_sessie_van_node_geldt_ook_in_rust() {
    let t = klonkt(&[]);
    // Zoals express-session hem schreef.
    let data = r#"{"cookie":{"originalMaxAge":2592000000,"expires":"2099-01-01T00:00:00.000Z","secure":false,"httpOnly":true,"path":"/","sameSite":"lax"},"user":{"id":"u1","username":"god","role":"god"}}"#;
    t.exec("INSERT INTO sessions (sid, data, expiresAt) VALUES ('van-node', ?, '2099-01-01T00:00:00.000Z')", [data]);
    let c = format!("pcms.sid={}", enc(&format!("s:{}", klonkt::session::sign("van-node", SECRET))));

    let r = t.get_with("/auth/admin", &[("cookie", &c)]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/")));
    let (stored, expires_at) = row(&t, "van-node").unwrap();
    assert_eq!(stored, serde_json::from_str::<Value>(data).unwrap(), "aanraken verandert de inhoud niet");
    assert!(expires_at.as_str() < "2099" && expires_at.ends_with('Z'), "maar schuift expiresAt naar dertig dagen vanaf nu: {expires_at}");

    // Met een andere handtekening is het geen sessie.
    let fake = format!("pcms.sid={}", enc(&format!("s:{}", klonkt::session::sign("van-node", "ander geheim"))));
    let r = t.get_with("/auth/admin", &[("cookie", &fake)]).await;
    assert_eq!((r.status.as_u16(), r.form("/auth/login")), (200, true), "het formulier");
}

#[tokio::test]
async fn een_verlopen_sessie_is_weg() {
    let t = klonkt(&[]);
    let data = r#"{"cookie":{"originalMaxAge":2592000000,"expires":"2020-01-01T00:00:00.000Z","httpOnly":true,"path":"/"},"user":{"id":"u1"}}"#;
    t.exec("INSERT INTO sessions (sid, data, expiresAt) VALUES ('oud', ?, '2020-01-01T00:00:00.000Z')", [data]);
    let c = format!("pcms.sid={}", enc(&format!("s:{}", klonkt::session::sign("oud", SECRET))));
    let r = t.get_with("/auth/admin", &[("cookie", &c)]).await;
    assert_eq!((r.status.as_u16(), r.form("/auth/login")), (200, true), "het formulier");
    assert!(row(&t, "oud").is_none(), "de verlopen rij is opgeruimd");
}

#[tokio::test]
async fn onleesbare_sessiedata_is_een_fout() {
    let t = klonkt(&[]);
    t.exec("INSERT INTO sessions (sid, data, expiresAt) VALUES ('kapot', '{\"user\":1}', '2099-01-01T00:00:00.000Z')", []);
    let c = format!("pcms.sid={}", enc(&format!("s:{}", klonkt::session::sign("kapot", SECRET))));
    assert_eq!(t.get_with("/ap/users/band", &[("cookie", &c)]).await.status, 500, "zonder cookieblok gooide express-session");
}

#[tokio::test]
async fn een_mislukte_inlog_telt_en_een_gelukte_niet() {
    let t = klonkt(&[]);
    assert_eq!(login(&t, "username=god&password=fout").await.status, 401);
    assert_eq!(login(&t, "username=niemand&password=geheim").await.status, 401);
    assert_eq!(login(&t, "username=google&password=geheim").await.status, 401, "alleen Google, geen wachtwoord");
    assert_eq!(login(&t, "username=god").await.status, 400);
    let ok = login(&t, "username=god@t&password=geheim").await;
    assert_eq!(ok.status, 302, "ook met het e-mailadres");
    assert_eq!(ok.header("ratelimit-remaining"), Some("0"));
    assert_eq!(login(&t, "username=god&password=fout").await.status, 401, "de gelukte telde achteraf niet mee");
    let r = login(&t, "username=god&password=geheim").await;
    assert_eq!(r.status, 429, "na vijf mislukte pogingen is het een kwartier dicht, ook voor het goede wachtwoord");
    assert!(r.body.contains("Too many login attempts. Try again in a few minutes."));
    assert!(r.header("retry-after").is_some());
    assert_eq!(r.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(r.header("set-cookie"), None);
    let htmx = t.send("POST", "/auth/login", &[FORM, ("hx-request", "true")], "username=god&password=geheim").await;
    assert_eq!(htmx.status, 200, "Node rendert het formulier zonder de status te zetten");
}

#[tokio::test]
async fn een_json_body_en_wat_bodyparser_weigerde() {
    let t = klonkt(&[]);
    let json = ("content-type", "application/json");
    let r = t.send("POST", "/auth/login", &[json], r#"{"username":"god","password":"geheim"}"#).await;
    assert_eq!(r.status, 302);
    assert_eq!(t.send("POST", "/auth/login", &[json], "{kapot").await.status, 400);
    assert_eq!(t.send("POST", "/auth/login", &[json], r#"{"username":"god","password":5}"#).await.status, 500, "bcryptjs gooide");
    assert_eq!(t.send("POST", "/auth/login", &[FORM], "username=a&username=b&password=x").await.status, 500, "better-sqlite3 gooide");
}

#[tokio::test]
async fn uitloggen_haalt_de_sessie_weg() {
    let t = klonkt(&[]);
    let c = cookie(&login(&t, "username=god&password=geheim").await);
    let r = t.send("POST", "/auth/logout", &[("cookie", &c)], "").await;
    assert_eq!((r.status.as_u16(), r.header("location"), r.header("set-cookie")), (302, Some("/"), None));
    assert!(row(&t, &sid(&c)).is_none());
    assert!(t.get_with("/auth/admin", &[("cookie", &c)]).await.form("/auth/login"), "weer uitgelogd: het formulier");
}

#[tokio::test]
async fn een_vreemde_origin_mag_niets_wijzigen() {
    let t = klonkt(&[]);
    let kwaad = [FORM, ("host", "klonkt.test"), ("origin", "https://kwaad.test")];
    let r = t.send("POST", "/auth/login", &kwaad, "username=god&password=geheim").await;
    assert_eq!((r.status.as_u16(), r.body.as_str()), (403, "Cross-origin request geweigerd"));
    assert_eq!(r.header("set-cookie"), None);
    assert_eq!(t.send("POST", "/nergens", &kwaad, "").await.status, 403);
    assert_eq!(t.send("DELETE", "/ap/users/band", &kwaad, "").await.status, 403, "ook een verkeerde methode op een AP-pad");
    assert_eq!(t.send("POST", "/nergens", &[("origin", "null")], "").await.body, "Ongeldige origin");
    let thuis = [FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test")];
    assert_eq!(t.send("POST", "/nergens", &thuis, "").await.status, 404);
    assert_eq!(t.send("POST", "/nergens", &[], "").await.status, 404, "zonder Origin geen browser");
    assert_eq!(t.get_with("/auth/admin", &[("origin", "https://kwaad.test")]).await.status, 200, "een GET wijzigt niets");
}

#[tokio::test]
async fn een_kijker_mag_kijken_en_niets_wijzigen() {
    let t = klonkt(&[]);
    let c = cookie(&login(&t, "username=kijk&password=geheim").await);
    let r = t.send("POST", "/nergens", &[("cookie", &c)], "").await;
    assert_eq!(r.status, 403);
    let r = t.send("POST", "/auth/logout", &[("cookie", &c), ("hx-request", "true")], "").await;
    assert_eq!((r.status.as_u16(), r.header("hx-retarget"), r.header("hx-reswap")), (200, Some("#pcms-main"), Some("innerHTML")));
    assert!(row(&t, &sid(&c)).is_some(), "uitloggen met een POST mocht een kijker niet");
    assert_eq!(t.get_with("/auth/logout", &[("cookie", &c)]).await.status, 302, "met een GET wel");
    assert!(row(&t, &sid(&c)).is_none());
}

#[tokio::test]
async fn een_verse_installatie_begint_bij_het_eerste_account() {
    let t = TestApp::new(&[]);
    let r = t.get("/auth/login?next=%2Fadmin").await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/auth/register?next=%2Fadmin")));
    assert!(t.get("/auth/register").await.form("/auth/register"), "het formulier");
    let t = klonkt(&[]);
    assert_eq!(t.get("/auth/register?next=%2Fx").await.header("location"), Some("/auth/login?next=%2Fx"));
}

#[tokio::test]
async fn in_productie_gaat_de_cookie_alleen_over_https() {
    let t = klonkt(&[("NODE_ENV", "production"), ("PUBLIC_BASE_URL", "https://klonkt.test")]);
    let r = login(&t, "username=god&password=geheim").await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("set-cookie"), None, "over http geen Secure-cookie");
    let r = t.send("POST", "/auth/login", &[FORM, ("x-forwarded-proto", "https")], "username=god&password=geheim").await;
    assert!(r.header("set-cookie").unwrap().contains("; HttpOnly; Secure; SameSite=Lax"));
}

#[tokio::test]
async fn pap_begint_een_nieuwe_sessie_en_laat_een_geschorste_vallen() {
    let t = klonkt(&[("KLONKT_MODE", "pap")]);
    let r = login(&t, "username=god&password=geheim").await;
    let c = cookie(&r);
    assert!(c.starts_with("pap.sid=s%3A"), "{c}");
    let r = t.get_with("/auth/login", &[("cookie", &c)]).await;
    assert_eq!(r.status, 302);
    let r = t.get_with("/auth/login?switch=1", &[("cookie", &c)]).await;
    assert_eq!((r.status.as_u16(), r.form("/auth/login")), (200, true), "een ander account kiezen: het formulier");

    // Een sessie die er al was, maakt bij inloggen plaats voor een nieuwe.
    let again = t.send("POST", "/auth/login", &[FORM, ("cookie", &c)], "username=god&password=geheim").await;
    let c2 = cookie(&again);
    assert_ne!(sid(&c2), sid(&c));
    assert!(row(&t, &sid(&c)).is_none());

    t.exec("UPDATE users SET pap_suspended_at = '2026-12-01' WHERE id = 'u1'", []);
    let r = t.get_with("/auth/login", &[("cookie", &c2)]).await;
    assert_eq!((r.status.as_u16(), r.form("/auth/login")), (200, true), "geschorst: niet meer ingelogd, dus het formulier");
    assert!(row(&t, &sid(&c2)).is_none());
    assert_eq!(login(&t, "username=god&password=geheim").await.status, 403);
}

#[tokio::test]
async fn options_noemt_de_methoden_zoals_express() {
    let t = klonkt(&[]);
    let r = t.send("OPTIONS", "/auth/login", &[], "").await;
    assert_eq!((r.status.as_u16(), r.header("allow"), r.body.as_str()), (200, Some("GET,HEAD,POST"), "GET,HEAD,POST"));
}
