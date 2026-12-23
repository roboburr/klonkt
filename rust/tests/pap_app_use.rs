//! PAP-beheer: de laatste activiteit telt het app-gebruik mee (shaer-yomp).
//! Naar de toets in `test/pap-audit.test.js`.

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::TestApp;
use klonkt::oauth::verify_bearer;
use klonkt::pap::pap_directory;
use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

const USER: &str = "app-user";

fn last(conn: &Connection) -> String {
    let all = pap_directory(conn).unwrap();
    let me = all.iter().find(|a| a["id"] == USER).expect("het account staat in de lijst");
    me["last_action"].as_str().unwrap_or_default().to_owned()
}

fn used(conn: &Connection) -> Option<String> {
    conn.query_row("SELECT used_at FROM account_app_use WHERE user_id = ?", [USER], |r| r.get(0)).optional().unwrap()
}

fn ago(s: i64) -> String {
    let t = jiff::Timestamp::now() - jiff::SignedDuration::from_secs(s);
    t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[test]
fn laatste_activiteit_telt_het_laatste_app_gebruik_mee_ook_na_uitloggen() {
    let t = TestApp::new(&[("KLONKT_MODE", "pap")]);
    let conn = t.db.conn().unwrap();
    conn.execute(
        "INSERT INTO users (id, username, email, password_hash, created_at) VALUES (?1, ?1, 'app@example.test', 'unused', '2025-01-01 00:00:00')",
        [USER],
    )
    .unwrap();
    conn.execute("INSERT INTO sites (id, slug, title, owner_id) VALUES ('app-site', 'appuser', 'App', ?)", [USER]).unwrap();
    assert_eq!(last(&conn), "2025-01-01T00:00:00Z");

    // Een token van voor account_app_use telt ook.
    conn.execute(
        "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope, last_used_at) VALUES ('oud', 'c', ?, 'appuser', 'read', '2026-01-02 03:04:05')",
        [USER],
    )
    .unwrap();
    assert_eq!(last(&conn), "2026-01-02T03:04:05Z");

    let token = format!("{:x<40}", "app-token-");
    let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()));
    let insert = "INSERT INTO oauth_tokens (token_hash, client_id, user_id, site_slug, scope) VALUES (?, 'c', ?, 'appuser', 'read write')";
    conn.execute(insert, [&hash, USER]).unwrap();
    let auth = format!("Bearer {token}");
    let verify = |c: &Connection| verify_bearer(c, true, Some(&auth), &["read"]).unwrap();
    assert!(verify(&conn).is_some());
    let first = used(&conn).expect("geschreven");
    assert_eq!(first.len(), 20, "{first}");
    let diff = jiff::Timestamp::now().as_second() - first.parse::<jiff::Timestamp>().unwrap().as_second();
    assert!(diff.abs() < 5);
    assert_eq!(last(&conn), first, "het app-gebruik is nu het laatste");

    // Hoogstens een keer per minuut geschreven.
    conn.execute("UPDATE account_app_use SET used_at = ? WHERE user_id = ?", [ago(30), USER.to_owned()]).unwrap();
    verify(&conn);
    assert_eq!(used(&conn).unwrap(), ago(30));
    conn.execute("UPDATE account_app_use SET used_at = ? WHERE user_id = ?", [ago(120), USER.to_owned()]).unwrap();
    verify(&conn);
    assert!(used(&conn).unwrap() > ago(10));

    // Uitloggen gooit de tokens weg; de laatste activiteit blijft staan.
    let stamp = used(&conn).unwrap();
    conn.execute("DELETE FROM oauth_tokens WHERE user_id = ?", [USER]).unwrap();
    assert_eq!(last(&conn), stamp);

    // Een geweigerd verzoek (geschorst) telt niet.
    conn.execute(insert, [&hash, USER]).unwrap();
    conn.execute("UPDATE users SET pap_suspended_at = '2030-01-01' WHERE id = ?", [USER]).unwrap();
    conn.execute("UPDATE account_app_use SET used_at = ? WHERE user_id = ?", [ago(300), USER.to_owned()]).unwrap();
    assert!(verify(&conn).is_none());
    assert_eq!(used(&conn).unwrap(), ago(300));

    // Beheer telt nog steeds mee als het later is.
    conn.execute(
        "INSERT INTO pap_audit_events (actor_id, action, target_id, target_name, created_at) VALUES ('m', 'account.suspended', ?1, ?1, '2099-01-01T00:00:00Z')",
        [USER],
    )
    .unwrap();
    assert_eq!(last(&conn), "2099-01-01T00:00:00Z");

}
