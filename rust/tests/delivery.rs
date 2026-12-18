//! Uitgaande ActivityPub-bezorging, wachtrij en backoff (stap 5, ronde 2):
//! `deliver`, `deliver_now_or_queue`, `enqueue_delivery`, `cancel_undelivered`
//! en `process_delivery_queue` tegen lokale nep-inboxen op 127.0.0.1.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use klonkt::AppState;
use klonkt::ap::actor::get_or_create_keys;
use klonkt::ap::actor_id;
use klonkt::ap::delivery::{
    DeliveryOutcome, cancel_undelivered, deliver, deliver_now_or_queue, delivery_backoff_minutes, delivery_expired,
    enqueue_delivery, inbox_host, process_delivery_queue,
};
use rusqlite::params;
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[derive(Clone)]
struct InboxHit {
    host: String,
    path: String,
    body: Value,
    has_sig: bool,
    has_digest: bool,
}

struct FakeServer {
    host: String,
    base: String,
    status: Mutex<u16>,
    hits: Arc<Mutex<Vec<InboxHit>>>,
}

async fn start_inbox(initial_status: u16, hits: Arc<Mutex<Vec<InboxHit>>>) -> Arc<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = format!("127.0.0.1:{port}");
    let base = format!("http://{host}");
    let srv = Arc::new(FakeServer { host, base, status: Mutex::new(initial_status), hits });
    let st = srv.clone();
    let app = Router::new()
        .route(
            "/{*path}",
            post(
                move |State(s): State<Arc<FakeServer>>,
                      axum::extract::Path(path): axum::extract::Path<String>,
                      headers: HeaderMap,
                      body: Bytes| async move {
                    let parsed = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                    s.hits.lock().unwrap().push(InboxHit {
                        host: s.host.clone(),
                        path: format!("/{path}"),
                        body: parsed,
                        has_sig: headers.contains_key("signature"),
                        has_digest: headers.contains_key("digest"),
                    });
                    let code = *s.status.lock().unwrap();
                    (StatusCode::from_u16(code).unwrap_or(StatusCode::OK), "ok").into_response()
                },
            ),
        )
        .with_state(st);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    srv
}

async fn unused_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("127.0.0.1:{port}")
}

fn setup_state(env: &[(&str, &str)]) -> (AppState, Arc<common::TempFile>) {
    let (db, file) = common::fresh_db();
    let cfg = common::config(env);
    let conn = db.conn().unwrap();
    conn.execute("INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1','u1','u1@t','x','god')", [])
        .unwrap();
    conn.execute(
        "INSERT INTO sites (id, slug, title, owner_id, is_primary, created_at) VALUES ('s1','kind','kind','u1',1,'2026-01-01 00:00:00')",
        [],
    )
    .unwrap();
    (AppState::new(cfg, db), file)
}

fn rows(state: &AppState) -> Vec<(i64, String, String, Option<String>, Value, i64, String, i64)> {
    let conn = state.db.conn().unwrap();
    let mut stmt = conn
        .prepare("SELECT id, slug, inbox, host, body, attempts, next_at, tried FROM ap_delivery ORDER BY id")
        .unwrap();
    stmt.query_map([], |r| {
        let body_s: String = r.get(4)?;
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            serde_json::from_str(&body_s).unwrap_or(Value::Null),
            r.get(5)?,
            r.get(6)?,
            r.get(7)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn insert_due(state: &AppState, inbox: &str, act: &Value, attempts: i64, offset_min: i64, age_days: i64, tried: i64) -> i64 {
    let conn = state.db.conn().unwrap();
    let next_expr = if offset_min == 0 {
        "datetime('now')".to_owned()
    } else {
        format!("datetime('now', '{offset_min:+} minutes')")
    };
    let created_expr = if age_days == 0 {
        "CURRENT_TIMESTAMP".to_owned()
    } else {
        format!("datetime('now', '-{age_days} days')")
    };
    conn.execute(
        &format!(
            "INSERT INTO ap_delivery (slug, inbox, host, body, attempts, next_at, created_at, tried)
             VALUES ('kind', ?, ?, ?, ?, {next_expr}, {created_expr}, ?)"
        ),
        params![inbox, inbox_host(inbox), serde_json::to_string(act).unwrap(), attempts, tried],
    )
    .unwrap();
    conn.last_insert_rowid()
}

#[tokio::test]
async fn backoff_vervaltijd_en_pap_actor_mute() {
    assert_eq!(delivery_backoff_minutes(0), 1);
    assert_eq!(delivery_backoff_minutes(1), 5);
    assert_eq!(delivery_backoff_minutes(2), 15);
    assert_eq!(delivery_backoff_minutes(7), 1440);
    assert_eq!(delivery_backoff_minutes(99), 1440);

    let now = jiff::Timestamp::now().as_millisecond();
    assert!(!delivery_expired("2099-01-01 00:00:00", now));
    let six_days_ago = klonkt::js::iso(jiff::Timestamp::from_millisecond(now - 6 * 86_400_000).unwrap()).unwrap();
    assert!(delivery_expired(&six_days_ago, now));

    let hits = Arc::new(Mutex::new(Vec::new()));
    let srv = start_inbox(202, hits.clone()).await;
    let (state, _f) = setup_state(&[
        ("PUBLIC_BASE_URL", "http://test.example"),
        ("AP_ALLOW_HOSTS", &srv.host),
        ("KLONKT_MODE", "pap"),
    ]);
    let (_, priv_pem) = get_or_create_keys(&state.db.conn().unwrap(), "kind").unwrap();
    let key_id = format!("{}#main-key", actor_id("http://test.example", "kind"));
    let inbox = format!("{}/inbox", srv.base);
    let act = json!({ "type": "Create", "id": "http://test.example/c/1", "object": { "id": "http://test.example/n/1" } });

    // Stille site in PAP-stand: deliver geeft 403 zonder een verzoek te sturen.
    state
        .db
        .conn()
        .unwrap()
        .execute("UPDATE users SET pap_suspended_at = CURRENT_TIMESTAMP WHERE id = 'u1'", [])
        .unwrap();
    let code = deliver(&state, &inbox, &act, &key_id, &priv_pem).await.unwrap();
    assert_eq!(code, 403);
    assert!(hits.lock().unwrap().is_empty());

    // Actieve site: ondertekend verzoek komt aan met Signature + Digest.
    state.db.conn().unwrap().execute("UPDATE users SET pap_suspended_at = NULL WHERE id = 'u1'", []).unwrap();
    let code = deliver(&state, &inbox, &act, &key_id, &priv_pem).await.unwrap();
    assert_eq!(code, 202);
    let recorded = hits.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "/inbox");
    assert!(recorded[0].has_sig && recorded[0].has_digest);
    assert_eq!(recorded[0].body["id"], "http://test.example/c/1");
}

#[tokio::test]
async fn backoff_vervalt_en_slaagt_in_de_wachtrij() {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let srv_a = start_inbox(500, hits.clone()).await;
    let srv_b = start_inbox(202, hits.clone()).await;
    let allow = format!("{},{}", srv_a.host, srv_b.host);
    let (state, _f) = setup_state(&[("PUBLIC_BASE_URL", "http://test.example"), ("AP_ALLOW_HOSTS", &allow)]);

    let inbox_a = format!("{}/inbox", srv_a.base);
    let inbox_b = format!("{}/inbox", srv_b.base);
    state
        .db
        .conn()
        .unwrap()
        .execute("INSERT INTO ap_followers (slug, actor_uri, inbox, created_at) VALUES ('kind','https://peer/a',?,CURRENT_TIMESTAMP)", [&inbox_a])
        .unwrap();

    // 500 -> pogingen stijgen en next_at schuift ~1 min op.
    let id1 = insert_due(&state, &inbox_a, &json!({ "type": "Create", "id": "c1" }), 0, 0, 0, 0);
    process_delivery_queue(&state).await;
    let all = rows(&state);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, id1);
    assert_eq!(all[0].5, 1, "attempts verhoogd na 500");

    // Na 202 verdwijnt de rij uit ap_delivery en wordt last_delivery_at gezet.
    *srv_a.status.lock().unwrap() = 202;
    state.db.conn().unwrap().execute("UPDATE ap_delivery SET next_at = datetime('now', '-1 minutes')", []).unwrap();
    process_delivery_queue(&state).await;
    assert!(rows(&state).is_empty());
    let delivered_at: Option<String> = state
        .db
        .conn()
        .unwrap()
        .query_row("SELECT last_delivery_at FROM ap_followers WHERE inbox = ?", [&inbox_a], |r| r.get(0))
        .unwrap();
    assert!(delivered_at.is_some());

    // Na 5 dagen en een mislukte poging geeft hij op en zet last_error_at.
    *srv_a.status.lock().unwrap() = 500;
    insert_due(&state, &inbox_a, &json!({ "type": "Create", "id": "c-oud" }), 3, 0, 6, 0);
    insert_due(&state, &inbox_b, &json!({ "type": "Create", "id": "b-ok" }), 0, 0, 0, 0);
    process_delivery_queue(&state).await;
    assert!(rows(&state).is_empty(), "verlopen opgeruimd, b afgeleverd");
    let err_at: Option<String> = state
        .db
        .conn()
        .unwrap()
        .query_row("SELECT last_error_at FROM ap_followers WHERE inbox = ?", [&inbox_a], |r| r.get(0))
        .unwrap();
    assert!(err_at.is_some());
}

#[tokio::test]
async fn offline_herkenning_en_ssrf_tellen_als_in_node() {
    let dead1 = unused_port().await;
    let dead2 = unused_port().await;
    let allow = format!("{dead1},{dead2}");
    let (state, _f) = setup_state(&[("PUBLIC_BASE_URL", "http://test.example"), ("AP_ALLOW_HOSTS", &allow)]);

    // Twee dode netwerk-servers -> offline: pogingen blijven staan en oude rij blijft bewaard.
    let id1 = insert_due(&state, &format!("http://{dead1}/inbox"), &json!({ "type": "Create", "id": "n1" }), 3, 0, 6, 0);
    let id2 = insert_due(&state, &format!("http://{dead2}/inbox"), &json!({ "type": "Create", "id": "n2" }), 1, 0, 0, 0);
    process_delivery_queue(&state).await;
    let by_id: HashMap<i64, _> = rows(&state).into_iter().map(|r| (r.0, r.5)).collect();
    assert_eq!(by_id.get(&id1), Some(&3));
    assert_eq!(by_id.get(&id2), Some(&1));

    // Eén dode server is gewone backoff en telt wel mee.
    state.db.conn().unwrap().execute("DELETE FROM ap_delivery WHERE id = ?", [id1]).unwrap();
    state.db.conn().unwrap().execute("UPDATE ap_delivery SET next_at = datetime('now', '-1 minutes') WHERE id = ?", [id2]).unwrap();
    process_delivery_queue(&state).await;
    assert_eq!(rows(&state)[0].5, 2);

    // SSRF-weigeringen tellen wel degelijk (geen netwerkstoring).
    state.db.conn().unwrap().execute("DELETE FROM ap_delivery", []).unwrap();
    let s1 = insert_due(&state, "http://127.0.0.2:9/inbox", &json!({ "type": "Create", "id": "ssrf1" }), 0, 0, 0, 0);
    let s2 = insert_due(&state, "http://127.0.0.3:9/inbox", &json!({ "type": "Create", "id": "ssrf2" }), 0, 0, 0, 0);
    process_delivery_queue(&state).await;
    let by_id: HashMap<i64, _> = rows(&state).into_iter().map(|r| (r.0, r.5)).collect();
    assert_eq!(by_id.get(&s1), Some(&1));
    assert_eq!(by_id.get(&s2), Some(&1));
}

#[tokio::test]
async fn volgorde_per_inbox_en_backoff_per_server() {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let srv_a = start_inbox(503, hits.clone()).await;
    let srv_b = start_inbox(202, hits.clone()).await;
    let allow = format!("{},{}", srv_a.host, srv_b.host);
    let (state, _f) = setup_state(&[("PUBLIC_BASE_URL", "http://test.example"), ("AP_ALLOW_HOSTS", &allow)]);

    let (_, priv_pem) = get_or_create_keys(&state.db.conn().unwrap(), "kind").unwrap();
    let key_id = "http://test.example/ap/users/kind#main-key";

    // Eén 503 naar host A schuift /x, /y en /z op; /y en /z houden 0 pogingen; host B gaat door.
    for p in ["/x", "/y", "/z"] {
        insert_due(&state, &format!("{}{p}", srv_a.base), &json!({ "type": "Create", "id": p }), 0, 0, 0, 0);
    }
    insert_due(&state, &format!("{}/inbox", srv_b.base), &json!({ "type": "Create", "id": "b1" }), 0, 0, 0, 0);
    process_delivery_queue(&state).await;
    {
        let h = hits.lock().unwrap();
        assert_eq!(h.iter().filter(|x| x.host == srv_a.host).count(), 1);
        assert_eq!(h.iter().filter(|x| x.host == srv_b.host).count(), 1);
    }
    let rem = rows(&state);
    assert_eq!(rem.len(), 3);
    assert_eq!((rem[0].5, rem[1].5, rem[2].5), (1, 0, 0));

    // Delete op dezelfde inbox haalt onbezorgde Create weg (tenzij tried=1).
    state.db.conn().unwrap().execute("DELETE FROM ap_delivery", []).unwrap();
    hits.lock().unwrap().clear();
    let inbox_b = format!("{}/inbox", srv_b.base);
    let obj_id = "http://test.example/ap/notes/p1";
    insert_due(&state, &inbox_b, &json!({ "type": "Create", "id": "c-p1", "object": { "id": obj_id } }), 0, 30, 0, 0);
    let outcome = deliver_now_or_queue(
        &state,
        "kind",
        &inbox_b,
        &json!({ "type": "Delete", "id": "d-p1", "object": obj_id }),
        key_id,
        &priv_pem,
    )
    .await;
    assert_eq!(outcome, DeliveryOutcome::Cancelled);
    assert!(rows(&state).is_empty(), "onbezorgde Create ingetrokken samen met Delete");
    assert!(hits.lock().unwrap().is_empty());

    // Met tried=1 was hij mogelijk al aangekomen -> Delete gaat achteraan in de rij (en annuleert niet als Cancelled).
    insert_due(&state, &inbox_b, &json!({ "type": "Create", "id": "c-p2", "object": { "id": obj_id } }), 0, 30, 0, 1);
    let c = cancel_undelivered(&state.db.conn().unwrap(), &inbox_b, obj_id);
    assert_eq!(c.cancelled, 1);
    assert!(c.may_have_arrived);

    // Direct versturen gaat niet voorbij een wachtende rij, noch een server in backoff.
    state.db.conn().unwrap().execute("DELETE FROM ap_delivery", []).unwrap();
    hits.lock().unwrap().clear();
    *srv_a.status.lock().unwrap() = 202;
    let inbox_a = format!("{}/inbox", srv_a.base);
    insert_due(&state, &inbox_a, &json!({ "type": "Create", "id": "q1" }), 0, -1, 0, 0);
    let out = deliver_now_or_queue(&state, "kind", &inbox_a, &json!({ "type": "Delete", "id": "q1-del" }), key_id, &priv_pem).await;
    assert_eq!(out, DeliveryOutcome::Queued);
    assert!(hits.lock().unwrap().is_empty());
    assert_eq!(rows(&state).len(), 2);

    // Andere inbox op dezelfde server terwijl die server in backoff zit -> ook Queued zonder HTTP-verzoek.
    state.db.conn().unwrap().execute("DELETE FROM ap_delivery", []).unwrap();
    insert_due(&state, &format!("{}/ander", srv_a.base), &json!({ "type": "Create", "id": "r1" }), 0, 30, 0, 0);
    let out = deliver_now_or_queue(&state, "kind", &format!("{}/nog-een", srv_a.base), &json!({ "type": "Create", "id": "r2" }), key_id, &priv_pem).await;
    assert_eq!(out, DeliveryOutcome::Queued);
    assert!(hits.lock().unwrap().is_empty());

    // Zonder wachtrij op host B gaat direct versturen meteen door.
    let out = deliver_now_or_queue(&state, "kind", &inbox_b, &json!({ "type": "Create", "id": "s1" }), key_id, &priv_pem).await;
    assert_eq!(out, DeliveryOutcome::Sent);
    assert_eq!(hits.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn pap_verbergt_wachtende_create_en_update() {
    let hits = Arc::new(Mutex::new(Vec::new()));
    let srv = start_inbox(202, hits.clone()).await;
    let (state, _f) = setup_state(&[
        ("PUBLIC_BASE_URL", "http://test.example"),
        ("AP_ALLOW_HOSTS", &srv.host),
        ("KLONKT_MODE", "pap"),
    ]);
    let obj_url = "http://test.example/ap/notes/verborgen";
    let create = json!({ "id": format!("{obj_url}#create"), "type": "Create", "object": { "id": obj_url, "type": "Note" } });
    let update = json!({ "id": format!("{obj_url}#update"), "type": "Update", "object": { "id": obj_url, "type": "Note" } });
    let inbox = format!("{}/inbox", srv.base);

    insert_due(&state, &inbox, &create, 0, 0, 0, 0);
    state
        .db
        .conn()
        .unwrap()
        .execute("INSERT INTO pap_moderation_actions (report_id, post_id, slug, moderator_id, action) VALUES (1, 'verborgen', 'kind', 'moderator', 'hide')", [])
        .unwrap();

    process_delivery_queue(&state).await;
    enqueue_delivery(&state.db.conn().unwrap(), &state.cfg, "kind", &inbox, &update, false);
    let out = deliver_now_or_queue(&state, "kind", &inbox, &update, "unused", "unused").await;
    assert_eq!(out, DeliveryOutcome::Cancelled);
    assert!(rows(&state).is_empty());
    assert!(hits.lock().unwrap().is_empty());
}
