//! Een geplande post gaat net zo de deur uit als een gewone (shaer-f6zy): een
//! geplande BETAALDE post stuurt alleen de teaser, een stille blijft stil en
//! een direct bericht gaat niet naar volgers. Naar `test/gepland-heel.test.js`.
//!
//! In Rust lazen `deliver_create` en `deliver_update` de hele rij al zelf; deze
//! toets houdt dat zo.

mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use common::TestApp;
use klonkt::AppState;
use klonkt::ap::publish::deliver_update;
use klonkt::background::flip_scheduled_posts;
use klonkt::ap::publish::deliver_create;
use serde_json::Value;
use tokio::net::TcpListener;

async fn volger() -> (String, Arc<Mutex<Vec<Value>>>) {
    let ontvangen = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let app = Router::new()
        .route(
            "/inbox",
            post(|State(o): State<Arc<Mutex<Vec<Value>>>>, body: Bytes| async move {
                o.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                StatusCode::ACCEPTED
            }),
        )
        .with_state(ontvangen.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (host, ontvangen)
}

async fn wacht(o: &Mutex<Vec<Value>>, n: usize) {
    for _ in 0..80 {
        if o.lock().unwrap().len() >= n {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

fn van(o: &Mutex<Vec<Value>>, id: &str) -> Value {
    o.lock()
        .unwrap()
        .iter()
        .rfind(|a| a["object"]["id"].as_str().is_some_and(|x| x.ends_with(&format!("/{id}"))))
        .cloned()
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn een_geplande_betaalde_post_stuurt_alleen_de_teaser_een_stille_blijft_stil() {
    let (host, ontvangen) = volger().await;
    let base = "https://k.test";
    let t = TestApp::new(&[("PUBLIC_BASE_URL", base), ("AP_ALLOW_HOSTS", &host), ("KLONKT_PREMIUM_ENABLED", "off")]);
    t.exec("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u', 'u', 'u@example.test', 'x', 'god')", []);
    t.exec("INSERT INTO sites (id, owner_id, slug, title, is_primary) VALUES ('s', 'u', 'maker', 'Maker', 1)", []);
    t.exec(
        "INSERT INTO ap_followers (slug, actor_uri, inbox) VALUES ('maker', ?, ?)",
        [format!("http://{host}/actor"), format!("http://{host}/inbox")],
    );
    for (id, content, excerpt, paid, vis) in [
        ("betaald", "<p>Eerste alinea.</p><p>ACHTER-DE-MUUR</p>", "De teaser", 1, None),
        ("stil", "<p>stille post</p>", "", 0, Some("quiet")),
        ("direct", "<p>ALLEEN-VOOR-JOU</p>", "", 0, Some("direct")),
    ] {
        t.exec(
            "INSERT INTO posts (id, site_id, author_id, slug, title, content, excerpt, status, publish_at, created_at, paid, paid_min_cents, tags, ap_visibility, fan_only)
             VALUES (?1, 's', 'u', ?1, ?1, ?2, ?3, 'scheduled', '2026-01-01T00:00:00Z', '2025-12-31T00:00:00Z', ?4, 500, '[\"toets\"]', ?5, 0)",
            rusqlite::params![id, content, excerpt, paid, vis],
        );
    }
    let st = AppState::new(t.cfg.clone(), t.db.clone());
    let due = flip_scheduled_posts(&t.db.conn().unwrap());
    assert_eq!(due.len(), 3);
    // Zoals de planner ze aflevert.
    for (id, slug) in due {
        deliver_create(&st, base, &slug, &id).await;
    }
    wacht(&ontvangen, 2).await;
    let alles = serde_json::to_string(&*ontvangen.lock().unwrap()).unwrap();
    assert_eq!(ontvangen.lock().unwrap().len(), 2, "het directe bericht gaat niet naar volgers: {alles}");
    assert!(van(&ontvangen, "betaald").to_string().contains("De teaser"));
    assert!(!alles.contains("ACHTER-DE-MUUR") && !alles.contains("ALLEEN-VOOR-JOU"));
    let stil = van(&ontvangen, "stil");
    assert!(!stil["object"]["to"].to_string().contains("#Public"), "stil blijft stil");
    let tags: Vec<&str> = stil["object"]["tag"].as_array().unwrap().iter().filter_map(|x| x["name"].as_str()).collect();
    assert_eq!(tags, ["#toets"]);

    // Ook een bijwerking leest de hele rij.
    ontvangen.lock().unwrap().clear();
    t.exec(
        "UPDATE posts SET content = '<p>Nieuw begin.</p><p>ACHTER-DE-MUUR</p>', excerpt = 'Nieuwe teaser' WHERE id = 'betaald'",
        [],
    );
    deliver_update(&st, base, "maker", "betaald").await;
    wacht(&ontvangen, 1).await;
    let alles = serde_json::to_string(&*ontvangen.lock().unwrap()).unwrap();
    assert!(alles.contains("Nieuwe teaser"), "{alles}");
    assert!(!alles.contains("ACHTER-DE-MUUR"));
}
