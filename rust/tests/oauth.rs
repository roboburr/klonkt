//! OAuth 2.0-routes (`/.well-known/oauth-authorization-server`, `/oauth/register`,
//! `GET|POST /oauth/authorize`, `POST /oauth/token`).

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{FORM, HASH, TestApp, cookie, enc};
use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASE: &str = "https://test.example";
const CB: &str = "https://app.example/callback";

fn setup(env: &[(&str, &str)]) -> TestApp {
    let mut all = vec![("PUBLIC_BASE_URL", BASE)];
    all.extend_from_slice(env);
    let t = TestApp::new(&all);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role, pap_status) VALUES ('u1','robin','r@t',?,'god','approved')",
        params![HASH],
    );
    t.site("s1", "robin", true, "2026-01-01T00:00:00Z");
    t
}

async fn login_robin(t: &TestApp) -> String {
    let r = t
        .send("POST", "/auth/login", &[FORM], "username=robin&password=geheim")
        .await;
    assert_eq!(r.status, 302, "login faalde: {}", r.body);
    cookie(&r)
}

fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[tokio::test]
async fn metadata_en_clientregistratie() {
    let t = setup(&[("KLONKT_MODE", "pap"), ("PAP_ENROLLMENT", "1")]);
    let meta = t.get("/.well-known/oauth-authorization-server").await;
    assert_eq!(meta.status, 200);
    let m = meta.json();
    assert_eq!(m["issuer"], BASE);
    assert_eq!(m["authorization_endpoint"], format!("{BASE}/oauth/authorize"));
    assert_eq!(m["token_endpoint"], format!("{BASE}/oauth/token"));
    assert_eq!(m["registration_endpoint"], format!("{BASE}/oauth/register"));
    assert_eq!(m["code_challenge_methods_supported"], json!(["S256"]));
    assert_eq!(m["account_enrollment_endpoint"], format!("{BASE}/auth/enroll"));
    assert_eq!(m["account_deletion_endpoint"], format!("{BASE}/account/delete"));

    let bad = t
        .send(
            "POST",
            "/oauth/register",
            &[("content-type", "application/json")],
            &json!({ "client_name": "Kwaad", "redirect_uris": ["javascript:alert(1)"] }).to_string(),
        )
        .await;
    assert_eq!(bad.status, 400);

    let reg = t
        .send(
            "POST",
            "/oauth/register",
            &[("content-type", "application/json")],
            &json!({ "client_name": "Shaer App", "redirect_uris": [CB, "com.shaer.app:/cb"] }).to_string(),
        )
        .await;
    assert_eq!(reg.status, 201);
    let client = reg.json();
    assert_eq!(client["client_name"], "Shaer App");
    assert!(client["client_id"].as_str().is_some_and(|s| !s.is_empty()));
}

#[tokio::test]
async fn volledige_pkce_flow_en_token_op_inbox() {
    let t = setup(&[("KLONKT_MODE", "pap")]);
    let reg = t
        .send(
            "POST",
            "/oauth/register",
            &[("content-type", "application/json")],
            &json!({ "client_name": "Shaer", "redirect_uris": [CB, "com.shaer.app:/cb"] }).to_string(),
        )
        .await
        .json();
    let cid = reg["client_id"].as_str().unwrap().to_owned();
    let verifier = "pkce-verifier-met-voldoende-entropie-0123456789";
    let challenge = s256(verifier);

    let q = format!(
        "client_id={}&redirect_uri={}&response_type=code&code_challenge={}&code_challenge_method=S256&scope={}&state=xyz",
        enc(&cid),
        enc(CB),
        enc(&challenge),
        enc("read write")
    );
    let anon = t.get(&format!("/oauth/authorize?{q}")).await;
    assert_eq!(anon.status, 302);
    assert!(anon.header("location").unwrap_or("").starts_with("/auth/login"));

    let sess = login_robin(&t).await;
    let consent = t.get_with(&format!("/oauth/authorize?{q}"), &[("cookie", &sess)]).await;
    assert_eq!(consent.status, 200, "consent HTML verwacht: {}", consent.body);
    assert!(consent.body.contains("Shaer"));
    assert!(consent.body.contains("read write"));

    let deny = t
        .send(
            "POST",
            "/oauth/authorize",
            &[FORM, ("cookie", &sess)],
            &format!("client_id={}&redirect_uri={}&code_challenge={}&scope=read+write&state=xyz&site_slug=robin&decision=deny", enc(&cid), enc(CB), enc(&challenge)),
        )
        .await;
    assert_eq!(deny.status, 302);
    let deny_loc = deny.header("location").unwrap();
    assert!(deny_loc.starts_with(CB) && deny_loc.contains("error=access_denied") && deny_loc.contains("state=xyz"));

    let approve = t
        .send(
            "POST",
            "/oauth/authorize",
            &[FORM, ("cookie", &sess)],
            &format!("client_id={}&redirect_uri={}&code_challenge={}&scope=read+write&state=xyz&site_slug=robin&decision=allow", enc(&cid), enc(CB), enc(&challenge)),
        )
        .await;
    assert_eq!(approve.status, 302);
    let loc = approve.header("location").unwrap();
    assert!(loc.starts_with(CB));
    let code = loc
        .split("code=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_owned();
    let code_dec = klonkt::js::decode_uri_component(&code).unwrap();

    // Aangepast app-schema geeft een HTML-interstitial i.p.v. 302.
    let custom = t
        .send(
            "POST",
            "/oauth/authorize",
            &[FORM, ("cookie", &sess)],
            &format!("client_id={}&redirect_uri={}&code_challenge={}&scope=read&state=s1&site_slug=robin&decision=allow", enc(&cid), enc("com.shaer.app:/cb"), enc(&challenge)),
        )
        .await;
    assert_eq!(custom.status, 200);
    assert!(custom.body.contains("com.shaer.app:/cb?code="));

    let code_custom_enc = custom
        .body
        .split("code=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_owned();
    let code_custom = klonkt::js::decode_uri_component(&code_custom_enc).unwrap();

    // Verkeerde verifier wordt geweigerd (en verbruikt de code).
    let bad_tok = t
        .send(
            "POST",
            "/oauth/token",
            &[FORM],
            &format!("grant_type=authorization_code&code={}&client_id={}&redirect_uri={}&code_verifier=fout", enc(&code_custom), enc(&cid), enc("com.shaer.app:/cb")),
        )
        .await;
    assert_eq!(bad_tok.status, 400);
    assert_eq!(bad_tok.json()["error"], "invalid_grant");

    // Goede verifier geeft bearer token (en verbruikt de code).
    let tok = t
        .send(
            "POST",
            "/oauth/token",
            &[FORM],
            &format!("grant_type=authorization_code&code={}&client_id={}&redirect_uri={}&code_verifier={}", enc(&code_dec), enc(&cid), enc(CB), enc(verifier)),
        )
        .await;
    assert_eq!(tok.status, 200, "{}", tok.body);
    let tj: Value = tok.json();
    assert_eq!(tj["token_type"], "Bearer");
    assert_eq!(tj["scope"], "read write");
    assert_eq!(tj["actor"], format!("{BASE}/ap/users/robin"));
    assert_eq!(tj["account_status"], "approved");
    let bearer = tj["access_token"].as_str().unwrap().to_owned();

    // Hergebruik van dezelfde code faalt.
    let replay = t
        .send(
            "POST",
            "/oauth/token",
            &[FORM],
            &format!("grant_type=authorization_code&code={}&client_id={}&redirect_uri={}&code_verifier={}", enc(&code_dec), enc(&cid), enc(CB), enc(verifier)),
        )
        .await;
    assert_eq!(replay.status, 400);

    // Bearer werkt op de beschermde inbox.
    let inbox = t
        .get_with("/ap/users/robin/inbox", &[("authorization", &format!("Bearer {bearer}"))])
        .await;
    assert_eq!(inbox.status, 200, "{}", inbox.body);
}
