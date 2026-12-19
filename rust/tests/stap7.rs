//! Tests voor Stap 7 (achtergrondwerk): `absence`, `flip_scheduled_posts` en
//! `close_expired_polls`.

mod common;

use common::{HASH, TestApp};
use klonkt::background::{AWAY_MS, absence, close_expired_polls, flip_scheduled_posts};

#[test]
fn wake_absence_regel() {
    assert_eq!(absence(None, 10_000_000), None);
    assert_eq!(absence(Some(0), 10_000_000), None);
    assert_eq!(absence(Some(1_000_000), 1_000_000 + AWAY_MS - 1), None);
    assert_eq!(absence(Some(1_000_000), 1_000_000 + AWAY_MS), Some(1_000_000));
}

#[test]
fn scheduler_publiceert_en_sluit_peilingen() {
    let t = TestApp::new(&[("PUBLIC_BASE_URL", "http://klonkt.test")]);
    let conn = t.db.conn().unwrap();
    conn.execute_batch(&format!(
        "INSERT INTO users (id, username, email, password_hash, role) VALUES ('u1', 'alice', 'a@t', '{HASH}', 'god');
         INSERT INTO sites (id, slug, title, owner_id, is_primary) VALUES ('s1', 'kid', 'Kid', 'u1', 1);
         INSERT INTO posts (id, site_id, slug, author_id, title, content, status, publish_at)
         VALUES ('p-due', 's1', 'klaar', 'u1', 'Klaar', '<p>nu live</p>', 'scheduled', '2020-01-01T00:00:00Z');
         INSERT INTO posts (id, site_id, slug, author_id, title, content, status, publish_at)
         VALUES ('p-later', 's1', 'later', 'u1', 'Later', '<p>straks</p>', 'scheduled', '2099-01-01T00:00:00Z');
         INSERT INTO posts (id, site_id, slug, author_id, title, content, status, published_at, poll_json)
         VALUES ('p-poll', 's1', 'poll', 'u1', 'Poll', '<p>stem</p>', 'published', '2020-01-01T00:00:00Z',
                 '{{\"multiple\":false,\"options\":[{{\"name\":\"Ja\"}},{{\"name\":\"Nee\"}}],\"endTime\":\"2020-01-02T00:00:00Z\",\"closed\":false}}');"
    ))
    .unwrap();

    let pub_out = flip_scheduled_posts(&conn);
    assert_eq!(pub_out, vec![("p-due".to_owned(), "kid".to_owned())]);

    let st_due: String = conn.query_row("SELECT status FROM posts WHERE id = 'p-due'", [], |r| r.get(0)).unwrap();
    let st_later: String = conn.query_row("SELECT status FROM posts WHERE id = 'p-later'", [], |r| r.get(0)).unwrap();
    assert_eq!(st_due, "published");
    assert_eq!(st_later, "scheduled");

    let fts_n: i64 = conn.query_row("SELECT COUNT(*) FROM posts_fts WHERE post_id = 'p-due'", [], |r| r.get(0)).unwrap();
    assert_eq!(fts_n, 1);

    let closed_out = close_expired_polls(&conn);
    assert_eq!(closed_out, vec![("p-poll".to_owned(), "kid".to_owned())]);
    let closed_flag: i64 = conn
        .query_row("SELECT json_extract(poll_json, '$.closed') FROM posts WHERE id = 'p-poll'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(closed_flag, 1);
    assert!(close_expired_polls(&conn).is_empty(), "peiling mag maar 1x dichtgaan");
}
