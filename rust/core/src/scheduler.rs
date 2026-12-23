//! `flipScheduledPosts()` uit `src/services/Scheduler.js`. De rest van de
//! planner draait in `klonkt-daemon`; dit deel roept ook het omzetten van een
//! video aan als die klaar is (`video_converter`).

use rusqlite::{Connection, params};

use crate::html_sanitize::to_plain_text;
use crate::video_store::waits_for_video;

/// `flipScheduledPosts()` uit `src/services/Scheduler.js`.
/// Zet verstreken `scheduled` posts op `published`, werkt FTS5 bij en retourneert `(post_id, site_slug)` voor bezorging.
pub fn flip_scheduled_posts(conn: &Connection) -> Vec<(String, String)> {
    let Ok(mut st) = conn.prepare(
        "SELECT p.id, p.site_id, p.content, p.title, u.username, s.slug
           FROM posts p
           JOIN users u ON u.id = p.author_id
           LEFT JOIN sites s ON s.id = p.site_id
          WHERE p.status = 'scheduled' AND p.publish_at IS NOT NULL
            AND datetime(p.publish_at) <= datetime('now')",
    ) else {
        return Vec::new();
    };
    let due: Vec<(String, String, String, String, String, Option<String>)> = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let mut to_deliver = Vec::new();
    for (id, _site_id, content, title, username, slug) in due {
        // VideoConverter roept ons aan zodra hij klaar is (shaer-3y5a.1).
        if waits_for_video(conn, &content).unwrap_or(false) {
            continue;
        }
        let _ = conn.execute(
            "UPDATE posts
                SET status = 'published',
                    published_at = COALESCE(published_at, publish_at, strftime('%Y-%m-%dT%H:%M:%SZ','now'))
              WHERE id = ?",
            [&id],
        );
        let _ = conn.execute("DELETE FROM posts_fts WHERE post_id = ?", [&id]);
        let plain = to_plain_text(&content);
        let _ = conn.execute(
            "INSERT INTO posts_fts(content, title, author, post_id) VALUES (?, ?, ?, ?)",
            params![plain, title, username, id],
        );
        if let Some(sl) = slug.filter(|s| !s.is_empty()) {
            to_deliver.push((id, sl));
        }
    }
    to_deliver
}

