//! Een account aanmaken: het eerste account op een verse installatie
//! (`POST /auth/register`) en aanmelden in PAP (`/auth/enroll`), uit
//! routes/auth.js en services/PapAccounts.js.

mod common;

use common::{FORM, HASH, SETUP_CODE, TestApp, cookie, sid};
use rusqlite::params;
use serde_json::json;

async fn register(t: &TestApp, body: &str, extra: &[(&str, &str)]) -> common::TestResponse {
    let mut h = vec![FORM, ("host", "klonkt.test")];
    h.extend_from_slice(extra);
    let body = if body.is_empty() { format!("setupCode={SETUP_CODE}") } else { format!("{body}&setupCode={SETUP_CODE}") };
    t.send("POST", "/auth/register", &h, &body).await
}

#[tokio::test]
async fn het_eerste_account_wordt_de_beheerder_met_een_eigen_site() {
    let t = TestApp::new(&[]);
    for (body, melding) in [
        ("", "Alle velden zijn verplicht"),
        ("username=ab&email=a%40b&password=geheim123", "Gebruikersnaam: 3-32 tekens, letters/cijfers/_/- alleen"),
        ("username=beheer&email=a%40b&password=kort", "Wachtwoord moet minstens 8 tekens zijn"),
    ] {
        let r = register(&t, body, &[]).await;
        assert_eq!((r.status.as_u16(), r.alert().as_deref()), (200, Some(melding)), "{body}");
        assert!(r.form("/auth/register"), "het formulier opnieuw");
    }
    let r = register(
        &t,
        "username=Beheer&email=b%40t&password=geheim123&siteName=%20Mijn%20Klonkt%20&next=%2Fwelkom",
        &[("accept-language", "de-DE,de;q=0.9")],
    )
    .await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/welkom")));
    let c = cookie(&r);
    assert_eq!(
        t.session(&c).unwrap()["user"],
        json!({ "id": t.one::<String>("SELECT id FROM users", []), "username": "Beheer", "email": "b@t", "role": "god", "palette": "klonkt", "theme": "dark" })
    );
    let (role, theme, palette, hash): (String, String, String, String) = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT role, theme, palette, password_hash FROM users", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    assert_eq!((role.as_str(), theme.as_str(), palette.as_str()), ("god", "dark", "sage"));
    assert!(hash.starts_with("$2a$10$") && klonkt::password::compare("geheim123", &hash) == Ok(true));
    let site: (String, String, String, String, String, String) = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT slug, title, description, palette, accent, language FROM sites", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .unwrap();
    assert_eq!(site, ("beheer".into(), "Mijn Klonkt".into(), String::new(), "klonkt".into(), "#e8b04b".into(), "de".into()));
    assert_eq!(t.one::<String>("SELECT role FROM site_members", []), "admin");
    assert_eq!(t.one::<String>("SELECT value FROM app_settings WHERE key = 'default_lang'", []), "de");

    // Daarna is het dicht.
    let r = register(&t, "username=twee&email=c%40t&password=geheim123", &[]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (302, Some("/auth/login")));
    let r = t.get_with("/auth/register", &[("cookie", &c)]).await;
    assert_eq!(r.header("location"), Some("/"));
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users", []), 1);

    // Vijf pogingen per uur, gelukt of niet; de zesde is te veel.
    let r = register(&t, "", &[]).await;
    assert_eq!(r.status, 429);
    assert!(r.body.contains("<p>Too many signup attempts. Try again in a few minutes.</p>"), "{}", r.body);
    assert_eq!(r.header("ratelimit-remaining"), Some("0"));
}

#[tokio::test]
async fn zonder_sitenaam_heet_de_site_naar_de_beheerder_en_een_bestaande_site_blijft() {
    let t = TestApp::new(&[("KLONKT_DEFAULT_LANG", "EN")]);
    let r = register(&t, "username=kid&email=k%40t&password=geheim123", &[("accept-language", "de")]).await;
    assert_eq!(r.status, 302);
    assert_eq!(t.one::<String>("SELECT title || '|' || language FROM sites", []), "kid's Site|en");

    // Een site van vroeger (multi-site) houdt de wizard tegen.
    let t = TestApp::new(&[]);
    // Uit een oude database: een site zonder eigenaar (de foreign key kwam later).
    t.db.conn()
        .unwrap()
        .execute_batch("PRAGMA foreign_keys = OFF; INSERT INTO sites (id, slug, title, owner_id) VALUES ('s0', 'oud', 'Oud', 'weg'); PRAGMA foreign_keys = ON;")
        .unwrap();
    let r = register(&t, "username=nieuw&email=n%40t&password=geheim123", &[]).await;
    assert_eq!(r.status, 302);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sites", []), 1);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM app_settings WHERE key = 'default_lang'", []), 0);
}

#[tokio::test]
async fn wat_node_liet_gooien_gooit_hier_ook_en_laat_hetzelfde_achter() {
    let json = ("content-type", "application/json");
    // Een sitenaam die geen tekst is: de gebruiker staat er al, de site niet.
    let t = TestApp::new(&[]);
    let r = t
        .send("POST", "/auth/register", &[json], r#"{"username":"kid","email":"k@t","password":"geheim123","siteName":5,"setupCode":"toets-instelcode"}"#)
        .await;
    assert_eq!(r.status, 500);
    assert!(r.body.contains("(siteName || \"\").trim is not a function"), "{}", r.body);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users", []), 1);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM sites", []), 0);

    // Een getal als naam: better-sqlite3 bond hem als REAL, dus de tekst 12345.0.
    let t = TestApp::new(&[]);
    let r = t
        .send("POST", "/auth/register", &[json], r#"{"username":12345,"email":"k@t","password":"geheim123","setupCode":"toets-instelcode"}"#)
        .await;
    assert_eq!(r.status, 500);
    assert!(r.body.contains("username.toLowerCase is not a function"), "{}", r.body);
    assert_eq!(t.one::<String>("SELECT username FROM users", []), "12345.0");

    // Een wachtwoord dat geen tekst is, haalt bcrypt niet.
    let t = TestApp::new(&[]);
    let r = t
        .send("POST", "/auth/register", &[json], r#"{"username":"kid","email":"k@t","password":["a","b","c","d","e","f","g","h"],"setupCode":"toets-instelcode"}"#)
        .await;
    assert_eq!(r.status, 500);
    assert!(r.body.contains("Illegal arguments: object, string"), "{}", r.body);
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users", []), 0);
}

// ── PAP ──────────────────────────────────────────────────────────────

const PAP: [(&str, &str); 2] = [("KLONKT_MODE", "pap"), ("PUBLIC_BASE_URL", "https://pap.example")];

fn pap(env: &[(&str, &str)]) -> TestApp {
    let t = TestApp::new(env);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'beheer', 'beheer@klonkt.nl', ?, 'god')", params![HASH]);
    t.exec("INSERT INTO sites (id, slug, title, owner_id) VALUES ('s1', 'kid', 'Kid', 'u1')", []);
    t
}

async fn enroll(t: &TestApp, body: &str, extra: &[(&str, &str)]) -> common::TestResponse {
    let mut h = vec![FORM, ("host", "pap.example")];
    h.extend_from_slice(extra);
    t.send("POST", "/auth/enroll", &h, body).await
}

#[tokio::test]
async fn aanmelden_in_pap_maakt_een_wachtend_account_met_een_site() {
    let t = pap(&PAP);
    let oauth = "/oauth/authorize?client_id=x&expected_actor=y";
    let r = t.get(&format!("/auth/enroll?next={}", common::enc(oauth))).await;
    assert_eq!(r.status, 302);
    assert_eq!(r.header("location").unwrap(), format!("/auth/login?switch=1&next={}", common::enc(oauth)));
    let r = t.get("/auth/enroll").await;
    assert_eq!((r.status.as_u16(), r.form("/auth/enroll")), (200, true), "het formulier");

    for (body, status) in [
        ("username=ab&email=x%40y.z&password=geheim123", 400),
        ("username=nieuw&email=x%40y&password=geheim123", 400),
        ("username=nieuw&email=x%40y.z&password=kort", 400),
        ("username=BEHEER&email=x%40y.z&password=geheim123", 409),
        ("username=kid&email=kid%40y.z&password=geheim123", 409),
    ] {
        let r = enroll(&t, body, &[]).await;
        assert_eq!(r.status, status, "{body}: {}", r.body);
    }
    assert_eq!(t.one::<i64>("SELECT COUNT(*) FROM users", []), 1, "een conflict laat niets achter");
    // Vijf pogingen per uur, gelukt of niet; de zesde is te veel.
    assert_eq!(enroll(&t, "", &[]).await.status, 429);

    // Een herstarte server begint met een nieuwe teller.
    let t = t.restart(&PAP);
    let r = enroll(&t, "username=ander&email=Beheer%40Klonkt.NL&password=geheim123", &[]).await;
    assert_eq!(r.status, 409, "het adres telt zonder hoofdletters");

    // Een bestaande sessie maakt plaats voor een nieuwe.
    let before = t.send("POST", "/auth/login", &[FORM], "username=beheer&password=geheim").await;
    let old = cookie(&before);
    let r = enroll(&t, "username=%20Nieuw%20&email=%20Nieuw%40T.nl%20&password=geheim123&next=%2Fdaar", &[("cookie", &old)]).await;
    assert_eq!((r.status.as_u16(), r.header("location")), (303, Some("/daar")));
    let c = cookie(&r);
    assert_ne!(sid(&c), sid(&old));
    assert!(t.session(&old).is_none(), "de oude sessie is weg");
    let id: String = t.one("SELECT id FROM users WHERE username = 'nieuw'", []);
    assert_eq!(t.session(&c).unwrap()["user"], json!({ "id": id, "username": "nieuw", "email": "nieuw@t.nl", "role": "member" }));
    assert_eq!(t.one::<String>("SELECT pap_status FROM users WHERE id = ?", [&id]), "pending");
    assert_eq!(t.one::<String>("SELECT slug || '|' || title || '|' || enable_audio_player FROM sites WHERE owner_id = ?", [&id]), "nieuw|nieuw|0");
    assert_eq!(t.one::<String>("SELECT role FROM site_members WHERE user_id = ?", [&id]), "admin");
    let audit: String = t.one(
        "SELECT actor_id || '|' || actor_name || '|' || action || '|' || target_id || '|' || target_name FROM pap_audit_events",
        [],
    );
    assert_eq!(audit, format!("{id}|nieuw|account.enrolled|{id}|nieuw"));

    // Wie voor een app een bepaald account moet zijn, wisselt van account.
    let r = enroll(&t, &format!("username=ander&email=a%40b.nl&password=geheim123&next={}", common::enc(oauth)), &[]).await;
    assert_eq!(r.status, 303);
    assert!(r.header("location").unwrap().starts_with("/auth/login?switch=1&next="));
}

#[tokio::test]
async fn aanmelden_kan_alleen_in_pap_met_een_beheerder() {
    for (t, waarom) in [
        (pap(&[]), "zonder PAP"),
        (pap(&[PAP[0], PAP[1], ("PAP_ENROLLMENT", "off")]), "PAP_ENROLLMENT=off"),
        (TestApp::new(&PAP), "zonder beheerder"),
    ] {
        let r = t.get("/auth/enroll").await;
        assert_eq!((r.status.as_u16(), r.body.as_str()), (404, "Not Found"), "{waarom}");
        assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
        let r = enroll(&t, "username=nieuw&email=x%40y.z&password=geheim123", &[]).await;
        assert_eq!(r.status, 404, "{waarom}");
    }
}
