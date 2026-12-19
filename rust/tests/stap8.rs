//! Tests voor Stap 8: een lege database geinitialiseerd door Rust komt qua
//! tabellen, kolommen, indexen en triggers overeen met Node's `schema.sql`.

use std::collections::BTreeSet;

use klonkt::schema::{ensure_primary_site, initialize_database, migrate_hashtag_tags};
use rusqlite::Connection;

fn schema_snapshot(conn: &Connection) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>, BTreeSet<(String, String)>) {
    let list = |kind: &str| -> BTreeSet<String> {
        conn.prepare(&format!("SELECT name FROM sqlite_master WHERE type = '{kind}' AND name NOT LIKE 'sqlite_%' ORDER BY name"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let tables = list("table");
    let indexes = list("index");
    let triggers = list("trigger");
    let mut cols = BTreeSet::new();
    for t in &tables {
        if t.contains("_fts_") {
            continue;
        }
        let mut st = conn.prepare(&format!("PRAGMA table_info(\"{t}\")")).unwrap();
        let rows = st.query_map([], |r| Ok(r.get::<_, String>(1)?)).unwrap();
        for c in rows {
            cols.insert((t.clone(), c.unwrap()));
        }
    }
    (tables, indexes, triggers, cols)
}

#[test]
fn rust_schema_komt_overeen_met_node_fixture() {
    let rust_conn = Connection::open_in_memory().unwrap();
    initialize_database(&rust_conn, false).unwrap();
    // Tweede keer draaien moet volledig idempotent zijn.
    initialize_database(&rust_conn, false).unwrap();

    let node_conn = Connection::open_in_memory().unwrap();
    node_conn.execute_batch(include_str!("fixtures/schema.sql")).unwrap();

    let (rt, ri, rtr, rc) = schema_snapshot(&rust_conn);
    let (nt, ni, ntr, nc) = schema_snapshot(&node_conn);

    assert_eq!(rt, nt, "tabellen verschillen\n  alleen rust: {:?}\n  alleen node: {:?}", rt.difference(&nt).collect::<Vec<_>>(), nt.difference(&rt).collect::<Vec<_>>());
    assert_eq!(rc, nc, "kolommen verschillen\n  alleen rust: {:?}\n  alleen node: {:?}", rc.difference(&nc).collect::<Vec<_>>(), nc.difference(&rc).collect::<Vec<_>>());
    assert_eq!(ri, ni, "indexen verschillen\n  alleen rust: {:?}\n  alleen node: {:?}", ri.difference(&ni).collect::<Vec<_>>(), ni.difference(&ri).collect::<Vec<_>>());
    assert_eq!(rtr, ntr, "triggers verschillen\n  alleen rust: {:?}\n  alleen node: {:?}", rtr.difference(&ntr).collect::<Vec<_>>(), ntr.difference(&rtr).collect::<Vec<_>>());
}

#[test]
fn pap_triggers_worden_aangemaakt() {
    let conn = Connection::open_in_memory().unwrap();
    initialize_database(&conn, true).unwrap();
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'live_pap_%'", [], |r| r.get(0))
        .unwrap();
    assert!(n >= 18, "verwacht minstens 18 pap-triggers, kreeg {n}");
}

#[test]
fn opstartmigraties_primary_site_en_hashtags() {
    let conn = Connection::open_in_memory().unwrap();
    initialize_database(&conn, false).unwrap();
    conn.execute(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'admin', 'a@t', 'h', 'god')",
        [],
    )
    .unwrap();
    let created = ensure_primary_site(&conn, Some("https://www.klonkt.test"));
    assert_eq!(created.as_ref().map(|(_, s)| s.as_str()), Some("main"));
    assert!(ensure_primary_site(&conn, Some("https://www.klonkt.test")).is_none(), "idempotent");
    let (site_id, title): (String, String) =
        conn.query_row("SELECT id, title FROM sites WHERE slug = 'main'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(title, "Klonkt");

    conn.execute(
        "INSERT INTO posts (id, site_id, slug, author_id, title, content, tags, status) VALUES ('p1', ?1, 't', 'u1', 'T', '<p>Hoi #LiveMusic #klonkt</p>', '[\"live music\"]', 'published')",
        [&site_id],
    )
    .unwrap();
    assert_eq!(migrate_hashtag_tags(&conn), 1);
    let tags: String = conn.query_row("SELECT tags FROM posts WHERE id = 'p1'", [], |r| r.get(0)).unwrap();
    assert_eq!(tags, r#"["live music","klonkt"]"#);
    assert_eq!(migrate_hashtag_tags(&conn), 0, "idempotent");
}
