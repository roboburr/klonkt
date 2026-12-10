//! De pagina's in de shell (renderPage uit middleware/render.js): de 404, de
//! inlogpagina's en de kijkerpagina. De byte-voor-byte vergelijking met Node
//! doet tools/parity.mjs; hier staat wat een pagina in elk geval moet zijn.

mod common;

use common::{FORM, HASH, TestApp, cookie};
use rusqlite::params;

const HOST: (&str, &str) = ("host", "klonkt.test");

fn klonkt() -> TestApp {
    let t = TestApp::new(&[]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'god', 'god@t', ?, 'god')", params![HASH]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u2', 'kijk', 'kijk@t', ?, 'kijker')", params![HASH]);
    t.site("s1", "band", true, "2026-01-01T00:00:00Z");
    t
}

/// De nonce uit de CSP: elk script en elke stylesheet van de pagina draagt hem.
fn nonce(r: &common::TestResponse) -> String {
    let csp = r.header("content-security-policy").expect("een CSP");
    let start = csp.find("'nonce-").expect("een nonce in de CSP") + 7;
    csp[start..start + csp[start..].find('\'').unwrap()].to_owned()
}

#[tokio::test]
async fn de_404_is_een_pagina_in_de_shell() {
    let t = klonkt();
    let r = t.get_with("/onbekend", &[HOST]).await;
    assert_eq!(r.status, 404, "{}", r.body);
    assert!(r.body.contains("<!DOCTYPE html>\n<html lang=\"nl\""), "de shell");
    assert!(r.body.contains("<section class=\"nf\">"), "de pagina zelf");
    assert!(r.body.contains("<link rel=\"canonical\" href=\"http://klonkt.test/onbekend\">"));
    assert_eq!(r.header("cache-control"), Some("no-cache"));
    assert_eq!(r.header("vary"), Some("HX-Request, HX-Target"));
    let n = nonce(&r);
    assert!(r.body.contains(&format!("<script nonce=\"{n}\"")), "de nonce staat op de scripts");
    assert!(!r.body.contains("<script>") && !r.body.contains("<script src"), "geen script zonder nonce");
}

#[tokio::test]
async fn htmx_krijgt_de_pagina_zonder_shell() {
    let t = klonkt();
    for (uri, extra) in [("/onbekend", ("hx-request", "true")), ("/onbekend?partial=1", ("x-niets", "x"))] {
        let r = t.get_with(uri, &[HOST, extra]).await;
        assert_eq!(r.status, 404, "{uri}");
        assert!(!r.body.contains("<!DOCTYPE"), "{uri}: geen shell");
        assert!(r.body.starts_with("<section class=\"nf\">"), "{uri}: de pagina voorop");
        assert!(r.body.contains("<div id=\"pcms-chrome\" hx-swap-oob=\"true\">"), "{uri}: de chrome out-of-band");
        let trigger: serde_json::Value = serde_json::from_str(r.header("hx-trigger-after-settle").expect("een trigger")).unwrap();
        assert_eq!(trigger["pcmsNav"]["bodyClass"], "on-special on-404", "{uri}");
    }
}

#[tokio::test]
async fn een_andere_methode_op_een_bestaand_pad_is_de_404_pagina() {
    let t = klonkt();
    let r = t.send("POST", "/nodeinfo/2.1", &[HOST], "").await;
    assert_eq!(r.status, 404);
    assert!(r.body.contains("<section class=\"nf\">"));
    assert_eq!(r.header("allow"), None, "Express kent geen 405");
}

#[tokio::test]
async fn de_inlogpagina_en_haar_foutmelding() {
    let t = klonkt();
    let r = t.get_with("/auth/login?next=%2Fdaar", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("action=\"/auth/login\""), "het formulier");
    assert!(r.body.contains("name=\"next\" value=\"/daar\""), "next gaat mee");
    // BEWUST ANDERS dan Node: het hele pad, niet /login van de router.
    assert!(r.body.contains("<link rel=\"canonical\" href=\"http://klonkt.test/auth/login\">"));
    assert!(r.body.contains("<meta name=\"robots\" content=\"index,follow\">"));

    let r = t.send("POST", "/auth/login", &[HOST, FORM], "username=god&password=fout").await;
    assert_eq!(r.status, 401);
    assert!(r.body.contains("<!DOCTYPE html>") && r.body.contains("action=\"/auth/login\""), "het formulier opnieuw");
    assert!(r.body.contains("name=\"username\"") && r.body.contains("value=\"god\""), "met wat er was ingevuld");
}

#[tokio::test]
async fn de_inlog_van_de_beheerder_staat_niet_in_een_zoekmachine() {
    let t = klonkt();
    let r = t.get_with("/auth/admin", &[HOST]).await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("<meta name=\"robots\" content=\"noindex,nofollow\">"));
}

#[tokio::test]
async fn een_kijker_krijgt_de_kijkerpagina() {
    let t = klonkt();
    let c = cookie(&t.send("POST", "/auth/login", &[HOST, FORM], "username=kijk&password=geheim").await);
    let r = t.send("POST", "/nergens", &[HOST, ("cookie", &c)], "").await;
    assert_eq!(r.status, 403);
    assert!(r.body.contains("<!DOCTYPE html>") && r.body.contains("class=\"container vb-page\""));
    assert!(r.body.contains("<title>Kijker-modus"), "{}", &r.body[..r.body.find("</title>").unwrap_or(0)]);

    // htmx: een 200, en de pagina komt in plaats van de inhoud.
    let r = t.send("POST", "/nergens", &[HOST, ("cookie", &c), ("hx-request", "true")], "").await;
    assert_eq!((r.status.as_u16(), r.header("hx-retarget"), r.header("hx-reswap")), (200, Some("#pcms-main"), Some("innerHTML")));
    assert!(r.body.starts_with("<div class=\"container vb-page\">"));

    // Kijken mag: een GET is gewoon de 404.
    let r = t.get_with("/nergens", &[HOST, ("cookie", &c)]).await;
    assert_eq!(r.status, 404);
}
