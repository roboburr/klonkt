//! Een direct bericht blijft uit de openbare outbox, ook nadat iemand het op
//! het web bewerkte en 'alleen voor fans' uitzette (shaer-5c9y). Naar
//! `test/direct-na-bewerken.test.js`.

mod common;

use common::{FORM, HASH, TestApp, cookie, enc};

async fn login(t: &TestApp) -> String {
    let r = t
        .send("POST", "/auth/login", &[FORM, ("host", "klonkt.test")], &format!("username={}&password=geheim", enc("maker")))
        .await;
    assert_eq!(r.status, 302, "{}", r.body);
    cookie(&r)
}

/// Alles wat een vreemde kan lezen, met de controle dat de noten zelf dicht zijn.
async fn vreemde(t: &TestApp) -> String {
    let ap = [("accept", "application/activity+json"), ("host", "klonkt.test")];
    let mut alles = String::new();
    for p in ["/outbox", "/outbox?page=1", "/featured", "/featured?page=1"] {
        alles += &t.get_with(&format!("/ap/users/maker{p}"), &ap).await.body;
    }
    for p in ["/", "/archive", "/feed.xml", "/n-direct", "/n-oud"] {
        alles += &t.get_with(p, &[("host", "klonkt.test")]).await.body;
    }
    for id in ["p-direct", "p-oud"] {
        assert_eq!(t.get_with(&format!("/ap/notes/{id}"), &ap).await.status, 404, "{id}");
        // De id-omleiding van /:slug naar de noot hoort er ook niet heen te wijzen.
        let r = t.get_with(&format!("/{id}"), &ap).await;
        assert_ne!(r.header("location"), Some(format!("http://klonkt.test/ap/notes/{id}").as_str()), "{id}");
    }
    alles
}

#[tokio::test]
async fn een_vreemde_leest_een_direct_bericht_nergens_ook_niet_na_bewerken() {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test"), ("KLONKT_PREMIUM_ENABLED", "0")]);
    t.exec(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'maker', 'm@example.test', ?, 'god')",
        [HASH],
    );
    t.site("s1", "maker", true, "2026-01-01T00:00:00Z");
    t.exec("UPDATE sites SET is_public = 1 WHERE id = 's1'", []);
    // Zoals de C2S-outbox ze schrijft: fan_only gaat mee met friends en direct.
    for (id, slug, content, fan, vis) in [
        ("p-open", "open", "<p>voor iedereen</p>", 0, "public"),
        ("p-direct", "n-direct", "<p>alleen voor jou</p>", 1, "direct"),
        // Een rij waar het vinkje al af is: de lijst mag er niet op vertrouwen.
        ("p-oud", "n-oud", "<p>alleen voor jou, ooit bewerkt</p>", 0, "direct"),
    ] {
        t.exec(
            "INSERT INTO posts (id, site_id, author_id, slug, title, content, status, fan_only, ap_visibility, pinned, published_at, created_at)
             VALUES (?, 's1', 'u1', ?, '', ?, 'published', ?, ?, 1, '2026-12-20T10:00:00Z', '2026-12-20T10:00:00Z')",
            rusqlite::params![id, slug, content, fan, vis],
        );
    }
    let eerst = vreemde(&t).await;
    assert!(eerst.contains("voor iedereen"), "de controle: openbare posts staan er wel");
    assert!(!eerst.contains("alleen voor jou"));

    // Op het web bewerkt, met 'alleen voor fans' uit.
    let god = login(&t).await;
    let na = t
        .send(
            "POST",
            "/posts/n-direct/save",
            &[FORM, ("host", "klonkt.test"), ("origin", "http://klonkt.test"), ("cookie", &god)],
            "title=&content=%3Cp%3Ealleen+voor+jou%2C+bijgewerkt%3C%2Fp%3E&status=published&type=post&slug=n-direct",
        )
        .await;
    assert!(na.status.as_u16() < 400, "bewerken gaf {}: {}", na.status, na.body);
    let (content, fan, vis): (String, i64, String) = t
        .db
        .conn()
        .unwrap()
        .query_row("SELECT content, fan_only, ap_visibility FROM posts WHERE id = 'p-direct'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert!(content.contains("bijgewerkt"), "de bewerking is echt aangekomen");
    assert_eq!((fan, vis.as_str()), (1, "direct"));
    assert!(!vreemde(&t).await.contains("alleen voor jou"));
}
