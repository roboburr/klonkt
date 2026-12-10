//! OpenWebAuth, voor zover het de sessie raakt: `?owt=` inwisselen en
//! `/owa/logout`, uit routes/openwebauth.js en services/OpenWebAuthService.js.

mod common;

use common::{FORM, HASH, TestApp, cookie};
use rusqlite::params;
use serde_json::json;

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
