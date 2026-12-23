//! Vervalt de Patreon-koppeling, dan verdwijnen "betaald", "alleen voor fans"
//! en "plannen" uit de editor. Een post opslaan mag ze dan niet uitzetten
//! (shaer-1bdd). Naar `test/premium-verlopen.test.js`.

mod common;

use common::{FORM, HASH, TestApp, cookie, enc};
use serde_json::{Value, json};

const LATER: &str = "2099-01-01T00:00:00.000Z";

async fn login(t: &TestApp) -> String {
    let r = t
        .send("POST", "/auth/login", &[FORM, ("host", "klonkt.test")], &format!("username={}&password=geheim", enc("u")))
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    cookie(&r)
}

fn nieuw(t: &TestApp, id: &str, status: &str, publish_at: Option<&str>, paid: i64, cents: Option<i64>, fan: i64) {
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, publish_at, created_at, published_at, paid, paid_min_cents, fan_only)
         VALUES (?1, 's', 'u', ?1, ?1, '<p>x</p>', ?2, ?3, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', ?4, ?5, ?6)",
        rusqlite::params![id, status, publish_at, paid, cents, fan],
    );
}

async fn bewaar(t: &TestApp, god: &str, slug: &str, velden: &str) -> Value {
    let body = format!("title={slug}&content=%3Cp%3Espelfout+weg%3C%2Fp%3E&status=published{velden}");
    let r = t
        .send("POST", &format!("/posts/{slug}/save"), &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", god)], &body)
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    t.db.conn()
        .unwrap()
        .query_row("SELECT content, status, publish_at, paid, paid_min_cents, fan_only FROM posts WHERE slug = ?", [slug], |r| {
            Ok(json!({
                "content": r.get::<_, String>(0)?, "status": r.get::<_, String>(1)?, "publish_at": r.get::<_, Option<String>>(2)?,
                "paid": r.get::<_, i64>(3)?, "paid_min_cents": r.get::<_, Option<i64>>(4)?, "fan_only": r.get::<_, i64>(5)?,
            }))
        })
        .unwrap()
}

#[tokio::test]
async fn zonder_geldige_koppeling_blijft_de_poort_en_met_koppeling_beslist_het_formulier() {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("KLONKT_PREMIUM_ENABLED", "on")]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'u', 'u@example.test', ?, 'god')", [HASH]);
    t.exec("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'maker', 'Maker', 1)", []);
    let god = login(&t).await;
    nieuw(&t, "betaald", "published", None, 1, Some(700), 0);
    nieuw(&t, "fans", "published", None, 0, None, 1);
    nieuw(&t, "gepland", "scheduled", Some(LATER), 0, None, 0);
    let tekst = "<p>spelfout weg</p>";

    // Opslaan zonder geldige koppeling laat de poort van een post staan.
    assert_eq!(
        bewaar(&t, &god, "betaald", "").await,
        json!({ "content": tekst, "status": "published", "publish_at": null, "paid": 1, "paid_min_cents": 700, "fan_only": 0 })
    );
    assert_eq!(
        bewaar(&t, &god, "fans", "").await,
        json!({ "content": tekst, "status": "published", "publish_at": null, "paid": 0, "paid_min_cents": null, "fan_only": 1 })
    );
    assert_eq!(
        bewaar(&t, &god, "gepland", "").await,
        json!({ "content": tekst, "status": "scheduled", "publish_at": LATER, "paid": 0, "paid_min_cents": null, "fan_only": 0 })
    );

    // Met een geldige koppeling beslist het formulier, zoals altijd.
    t.exec("INSERT INTO app_settings (key, value) VALUES ('patreon_entitled', '1')", []);
    assert_eq!(
        bewaar(&t, &god, "betaald", "&paid=1&paid_min_eur=9%2C50").await,
        json!({ "content": tekst, "status": "published", "publish_at": null, "paid": 1, "paid_min_cents": 950, "fan_only": 0 })
    );
    assert_eq!(bewaar(&t, &god, "betaald", "").await["paid"], 0);
    assert_eq!(bewaar(&t, &god, "fans", "").await["fan_only"], 0);
    assert_eq!(bewaar(&t, &god, "gepland", "").await["status"], "published");
}
