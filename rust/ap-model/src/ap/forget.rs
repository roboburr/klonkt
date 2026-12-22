//! Een actor die niet meer bestaat (shaer-5k8g): weg met wat van hem was
//! (`services/ap-forget.js`).

use rusqlite::{Connection, params};

const BY_ACTOR: &[(&str, &str)] = &[
    ("ap_timeline", "author_uri"),
    ("poll_votes", "actor_uri"),
    ("ap_followers", "actor_uri"),
    ("ap_following", "actor_uri"),
    ("ap_library_followers", "actor_uri"),
    ("ap_pending_follows", "follower_uri"),
    ("ap_pending_outgoing_follows", "target_uri"),
    ("ap_follow_reviews", "follower_uri"),
    ("ap_follow_reviews", "ward_uri"),
    ("ap_follow_reviews", "target_uri"),
    ("ap_door_follows", "friend_uri"),
    ("ap_door_subscribers", "actor_uri"),
    ("ap_guardian_offers", "candidate_uri"),
    ("ap_guardian_offers", "ward_uri"),
    ("ap_gate_requests", "ward_uri"),
    ("ap_gated_reviews", "ward_uri"),
    ("ap_gated_sent", "ward_uri"),
    ("owa_tokens", "actor_uri"),
];

/// `dropBoosts(handle, noteId)`: wat iemand deelde uit de tijdlijnen halen; met `note_id`
/// alleen dat ene bericht. Heeft de gebruiker er zelf iets mee gedaan, dan blijft de rij
/// zonder "gedeeld door".
pub fn drop_boosts(conn: &Connection, handle: &str, note_id: Option<&str>) -> usize {
    if handle.is_empty() {
        return 0;
    }
    let keep_sql = "UPDATE ap_timeline SET reblog_name = NULL, reblog_handle = NULL, reblog_icon = NULL, reblog_emoji_json = NULL
        WHERE reblog_handle = ?1 AND (?2 IS NULL OR id = ?2)
          AND (COALESCE(boosted, 0) = 1 OR COALESCE(liked, 0) = 1
            OR EXISTS (SELECT 1 FROM ap_my_reactions r WHERE r.site_slug = ap_timeline.slug AND r.target_uri = ap_timeline.id))";
    let drop_sql = "DELETE FROM ap_timeline WHERE reblog_handle = ?1 AND (?2 IS NULL OR id = ?2)";
    let _ = conn.execute(keep_sql, params![handle, note_id]);
    conn.execute(drop_sql, params![handle, note_id]).unwrap_or(0)
}

/// `forgetActor(uri)`: ruimt alles op van een opgeheven actor (behalve persoonlijke DMs en
/// hulpvragen, en zonder een ward zijn laatste guardian te ontnemen).
pub fn forget_actor(conn: &Connection, uri: &str) -> usize {
    if uri.is_empty() {
        return 0;
    }
    let mut n = 0usize;
    let mut handles: Vec<String> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT handle FROM ap_following WHERE actor_uri = ?1 AND handle IS NOT NULL
         UNION SELECT handle FROM ap_followers WHERE actor_uri = ?1 AND handle IS NOT NULL",
    ) && let Ok(rows) = stmt.query_map([uri], |r| r.get::<_, Option<String>>(0))
    {
        for h in rows.flatten().flatten() {
            handles.push(h);
        }
    }
    for handle in handles {
        n += drop_boosts(conn, &handle, None);
    }
    for (table, col) in BY_ACTOR {
        let sql = format!("DELETE FROM {table} WHERE {col} = ?");
        n += conn.execute(&sql, [uri]).unwrap_or(0);
    }
    n += conn
        .execute(
            "DELETE FROM ap_mentions WHERE actor_uri = ? AND IFNULL(help_request, 0) = 0 AND COALESCE(visibility, 'direct') <> 'direct'",
            [uri],
        )
        .unwrap_or(0);
    n += conn
        .execute("DELETE FROM ap_interactions WHERE actor_uri = ? AND COALESCE(visibility, 'public') <> 'direct'", [uri])
        .unwrap_or(0);
    n += conn
        .execute("DELETE FROM ap_guardianships WHERE role = 'guardian' AND other_uri = ?", [uri])
        .unwrap_or(0);
    n += conn
        .execute(
            "DELETE FROM ap_guardianships WHERE role = 'ward' AND other_uri = ? AND EXISTS (
                SELECT 1 FROM ap_guardianships o WHERE o.slug = ap_guardianships.slug AND o.role = 'ward'
                  AND o.status = 'accepted' AND o.other_uri <> ap_guardianships.other_uri)",
            [uri],
        )
        .unwrap_or(0);
    n
}
