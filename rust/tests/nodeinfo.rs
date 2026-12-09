//! NodeInfo tegen het echte schema.

mod common;

use common::TestApp;
use rusqlite::params;
use serde_json::json;

fn klonkt() -> TestApp {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "https://test.example")]);
    t.user("u1", "god");
    t.site("s1", "kid", true, "2026-01-01 00:00:00");
    t.site("s2", "oma", false, "2026-06-01 00:00:00");
    t
}

fn post(t: &TestApp, id: &str, site: &str, status: &str) {
    t.exec(
        "INSERT INTO posts (id, site_id, author_id, slug, title, status) VALUES (?,?,?,?,?,?)",
        params![id, site, "u1", id, id, status],
    );
}

#[tokio::test]
async fn de_verwijzing_naar_het_document() {
    let t = klonkt();
    let r = t.get("/.well-known/nodeinfo").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type"), Some("application/json; charset=utf-8"));
    assert_eq!(r.header("cache-control"), Some("public, max-age=3600"));
    assert_eq!(
        r.body,
        r#"{"links":[{"rel":"http://nodeinfo.diaspora.software/ns/schema/2.1","href":"https://test.example/nodeinfo/2.1"}]}"#
    );
}

#[tokio::test]
async fn het_document_telt_openbare_sites_en_gepubliceerde_posts() {
    let t = klonkt();
    t.exec("UPDATE sites SET is_public = 0 WHERE slug = 'oma'", []);
    post(&t, "p1", "s1", "published");
    post(&t, "p2", "s1", "draft");
    post(&t, "p3", "s2", "published");
    let r = t.get("/nodeinfo/2.1").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control"), Some("public, max-age=600"));
    let body = r.json();
    assert_eq!(body["usage"], json!({ "users": { "total": 1 }, "localPosts": 2 }), "een besloten site telt niet als actor, zijn posts wel");
    assert_eq!(body["openRegistrations"], false);
    assert_eq!(body["metadata"]["nodeName"], "Klonkt");
    assert_eq!(body["software"]["version"], klonkt::config::package_version());
    assert_eq!(
        r.body,
        format!(
            r#"{{"version":"2.1","software":{{"name":"klonkt","version":"{}","repository":"https://github.com/roboburr/klonkt"}},"protocols":["activitypub"],"services":{{"inbound":[],"outbound":[]}},"openRegistrations":false,"usage":{{"users":{{"total":1}},"localPosts":2}},"metadata":{{"nodeName":"Klonkt"}}}}"#,
            klonkt::config::package_version()
        ),
        "dezelfde volgorde van sleutels als in Node"
    );
}

#[tokio::test]
async fn pap_noemt_zich_anders_en_laat_aanmelden_toe() {
    let t = klonkt();
    let pap = t.restart(&[("PUBLIC_BASE_URL", "https://test.example"), ("KLONKT_MODE", "pap")]);
    let body = pap.get("/nodeinfo/2.1").await.json();
    assert_eq!(body["metadata"]["nodeName"], "Klonkt-PAP");
    assert_eq!(body["openRegistrations"], true, "er is een beheerder");
    let dicht = t.restart(&[("KLONKT_MODE", "pap"), ("PAP_ENROLLMENT", "off")]);
    assert_eq!(dicht.get("/nodeinfo/2.1").await.json()["openRegistrations"], false);

    pap.exec("UPDATE users SET pap_suspended_at = '2026-12-01'", []);
    assert_eq!(pap.get("/nodeinfo/2.1").await.json()["usage"]["users"]["total"], 0, "geschorst telt niet mee");
}
