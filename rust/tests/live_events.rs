//! De Krant per item (shaer-1lt4, shaer-510y): de server zegt wat er gebeurde,
//! de pagina beslist zelf of het in haar open weergave hoort. Naar
//! `test/live-feed-events.test.js`, plus de route en de hash per item.

mod common;

use common::TestApp;
use klonkt::live::{LIVE_EVENT_LIMIT, dashboard_feed_topic, live_event_seq, live_events, live_hash, prune_live_events};
use rusqlite::Connection;
use serde_json::json;

const TIMELINE: &str = "INSERT INTO ap_timeline (slug, id, author_uri, media_json) VALUES (?, ?, ?, ?)";

fn tel(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn gebeurtenissen_overflow_en_opruimen() {
    let t = TestApp::new(&[]);
    let conn = t.db.conn().unwrap();
    let topic = dashboard_feed_topic("owner");

    // Elke Krant-wijziging laat een gebeurtenis achter, per site.
    let since = live_event_seq(&conn).unwrap();
    let media = r#"[{"type":"audio/mpeg","url":"https://remote.test/a.mp3"},{"type":"image/png"},"kapot",{"type":"zonder-slash"}]"#;
    conn.execute(TIMELINE, rusqlite::params!["owner", "https://remote.test/a", "https://remote.test/alice", media]).unwrap();
    conn.execute(TIMELINE, rusqlite::params!["elders", "https://remote.test/b", "https://remote.test/bob", None::<String>]).unwrap();
    conn.execute("UPDATE ap_timeline SET content = 'nieuw' WHERE id = 'https://remote.test/a'", []).unwrap();
    conn.execute("INSERT INTO ap_my_reactions (site_slug, target_uri, kind) VALUES ('owner', 'https://remote.test/a', 'like')", []).unwrap();
    conn.execute("DELETE FROM ap_timeline WHERE id = 'https://remote.test/a'", []).unwrap();
    let r = live_events(&conn, &topic, since).unwrap();
    assert!(!r.overflow);
    assert_eq!(r.seq, live_event_seq(&conn).unwrap());
    assert_eq!(
        json!(r.events),
        json!([
            { "kind": "post", "id": "https://remote.test/a", "author": "https://remote.test/alice", "media": ["audio", "image"] },
            { "kind": "change", "id": "https://remote.test/a" },
            { "kind": "reaction", "id": "https://remote.test/a" },
            { "kind": "remove", "id": "https://remote.test/a" },
        ])
    );
    let elders: Vec<_> = live_events(&conn, &dashboard_feed_topic("elders"), since).unwrap().events.into_iter().map(|e| e["kind"].clone()).collect();
    assert_eq!(elders, [json!("post")]);
    assert!(live_events(&conn, &topic, r.seq).unwrap().events.is_empty(), "na de cursor is er niets meer");

    // Te veel tegelijk is overflow, met de cursor voorbij de stapel.
    let since = live_event_seq(&conn).unwrap();
    for i in 0..=LIVE_EVENT_LIMIT {
        conn.execute(TIMELINE, rusqlite::params!["owner", format!("https://remote.test/burst/{i}"), "https://remote.test/alice", None::<String>])
            .unwrap();
    }
    let r = live_events(&conn, &topic, since).unwrap();
    assert!(r.overflow);
    assert!(r.events.is_empty());
    assert_eq!(r.seq, live_event_seq(&conn).unwrap());

    // Oude gebeurtenissen verdwijnen; de teller blijft.
    conn.execute("UPDATE live_events SET at = at - 3600", []).unwrap();
    prune_live_events(&conn).unwrap();
    assert_eq!(tel(&conn, "SELECT count(*) FROM live_events"), 0);
    let before = live_event_seq(&conn).unwrap();
    conn.execute(TIMELINE, rusqlite::params!["owner", "https://remote.test/na", "https://remote.test/alice", None::<String>]).unwrap();
    assert_eq!(live_events(&conn, &topic, 0).unwrap().events.len(), 1);
    assert!(tel(&conn, "SELECT max(seq) FROM live_events") > before - 1);
}

#[test]
fn de_hash_van_een_item_is_die_van_node() {
    // crypto.createHash('sha1').update(JSON.stringify(item)).digest('base64url').slice(0, 16)
    assert_eq!(live_hash(&json!({ "id": "x", "n": 1 })), "EUTEHoUDopZ1_4H2");
    assert_eq!(live_hash(&json!({ "id": "x", "n": 1 })).len(), 16);
    assert_ne!(live_hash(&json!({ "id": "x", "n": 2 })), live_hash(&json!({ "id": "x", "n": 1 })));
}
