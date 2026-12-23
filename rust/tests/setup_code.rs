//! De instelcode (shaer-jrnb), uit test/setup-code.test.js: het eerste account
//! maakt wie de server beheert, niet wie er het eerst is. De code staat in
//! `.setup-code` naast de database, waar `scripts/klonkt-setup-link.sh` hem
//! leest; Rust schrijft hem daar in dezelfde vorm als Node.

mod common;

use common::{FORM, TestApp};

/// Een eigen map voor de database, zodat `.setup-code` van deze toets is.
fn workdir(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("setup-code-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn register(t: &TestApp, body: &str) -> common::TestResponse {
    let full = format!("username=eigenaar&email=e%40example.test&password=example-password&siteName=Echt{body}");
    t.send("POST", "/auth/register", &[FORM, ("host", "klonkt.test")], &full).await
}

fn accounts(t: &TestApp) -> i64 {
    t.one::<i64>("SELECT COUNT(*) FROM users", [])
}

#[tokio::test]
async fn zonder_de_code_van_de_server_wordt_niemand_eigenaar() {
    let dir = workdir("bot");
    let db = dir.join("db.sqlite");
    let env = [("KLONKT_SETUP_CODE", ""), ("DATABASE_PATH", db.to_str().unwrap())];
    let t = TestApp::new(&env);
    let file = dir.join(".setup-code");

    // De pagina vraagt de code, en maakt hem de eerste keer.
    let leeg = t.get("/auth/register").await;
    assert_eq!(leeg.status, 200);
    assert!(leeg.body.contains(r#"name="setupCode" required"#), "{}", leeg.body);
    let code = std::fs::read_to_string(&file).expect("de code staat naast de database");
    assert!(code.ends_with('\n'));
    let code = code.trim().to_owned();
    let tekens = |c: char| c.is_ascii_digit() || (c.is_ascii_uppercase() && !"ILOU".contains(c));
    assert!(code.len() == 14 && code.split('-').all(|g| g.len() == 4 && g.chars().all(tekens)), "{code}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!leeg.body.contains(&code), "de pagina verklapt de code niet");
    let fout = t.get("/auth/register?code=0000-0000-0000").await;
    assert!(fout.body.contains(r#"name="setupCode" required"#));

    // Wat de bot deed: alleen het formulier, raden, of een lijst sturen.
    for extra in [String::new(), "&setupCode=0000-0000-0000".to_owned(), format!("&setupCode={code}&setupCode={code}")] {
        let r = register(&t, &extra).await;
        assert_eq!(r.status, 403, "{extra}");
        assert_eq!(r.alert().as_deref(), Some("Die instelcode klopt niet. Kijk in het serverlog of in het bestand .setup-code naast de database."));
        assert!(!r.body.contains(&code));
        assert!(r.body.contains(r#"name="setupCode" required"#));
    }
    assert_eq!(accounts(&t), 0);

    // Een herstart maakt geen nieuwe code: de link uit het log blijft goed.
    let t = t.restart(&env);
    let link = t.get(&format!("/auth/register?code={code}")).await;
    assert!(link.body.contains(&format!(r#"<input type="hidden" name="setupCode" value="{code}">"#)), "{}", link.body);
    let taal = format!("?r={}", common::enc(&format!("/auth/register?code={}", common::enc(&code))));
    assert!(link.body.contains(&taal), "de taalkeuze houdt de code vast");

    // Een andere fout houdt de goede code vast.
    let r = t.send("POST", "/auth/register", &[FORM, ("host", "klonkt.test")], &format!("setupCode={code}")).await;
    assert_eq!((r.status.as_u16(), r.alert().as_deref()), (200, Some("Alle velden zijn verplicht")));
    assert!(r.body.contains(&format!(r#"name="setupCode" value="{code}""#)));

    // Hoofdletters, streepjes en spaties maken niet uit.
    let los = format!(" {} ", code.to_lowercase().replace('-', ""));
    let goed = register(&t, &format!("&setupCode={}", common::enc(&los))).await;
    assert_eq!(goed.status, 302, "{}", goed.body);
    assert_eq!(accounts(&t), 1);
    assert!(!file.exists(), "de code is op");
    assert_eq!(t.get(&format!("/auth/register?code={code}")).await.header("location"), Some("/auth/login"));
    let tweede = t.send("POST", "/auth/register", &[FORM], &format!("username=tweede&email=t%40t&password=geheim123&setupCode={code}")).await;
    assert_eq!(tweede.header("location"), Some("/auth/login"));
    assert_eq!(accounts(&t), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn klonkt_setup_code_kies_je_zelf_maar_niet_te_kort() {
    let dir = workdir("eigen");
    let db = dir.join("db.sqlite");
    let kort = TestApp::new(&[("KLONKT_SETUP_CODE", "abc"), ("DATABASE_PATH", db.to_str().unwrap())]);
    assert_eq!(register(&kort, "&setupCode=abc").await.status, 403);
    assert!(dir.join(".setup-code").exists(), "te kort: dan de gewone code");

    let eigen = kort.restart(&[("KLONKT_SETUP_CODE", "mijn-eigen-code"), ("DATABASE_PATH", db.to_str().unwrap())]);
    assert_eq!(register(&eigen, "&setupCode=Mijn%20Eigen%20Code").await.status, 302);
    assert!(!dir.join(".setup-code").exists(), "het eerste account ruimt hem op");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bij_het_opstarten_zonder_account_de_link_en_anders_opruimen() {
    let dir = workdir("start");
    let db = dir.join("db.sqlite");
    let cfg = common::config(&[("KLONKT_SETUP_CODE", ""), ("DATABASE_PATH", db.to_str().unwrap())]);
    let (store, _file) = common::fresh_db();
    let conn = store.conn().unwrap();
    klonkt::setup_code::announce(&conn, &cfg, "https://blog.example.com");
    let code = std::fs::read_to_string(dir.join(".setup-code")).unwrap();
    assert_eq!(klonkt::setup_code::setup_code(&conn, &cfg).unwrap().as_deref(), Some(code.trim()));

    conn.execute("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'u1', 'u1@t', 'x', 'god')", []).unwrap();
    assert_eq!(klonkt::setup_code::setup_code(&conn, &cfg).unwrap(), None);
    klonkt::setup_code::announce(&conn, &cfg, "https://blog.example.com");
    assert!(!dir.join(".setup-code").exists(), "met een account geen code meer");
    let _ = std::fs::remove_dir_all(&dir);
}
