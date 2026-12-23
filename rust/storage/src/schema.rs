//! Database-schema en additieve migraties (`src/config/database.js` +
//! `src/services/LiveState.js`, stap 8).
//!
//! Maakt een lege SQLite-database direct zelf aan met `001-init.sql` en voert
//! daarna exact dezelfde idempotente `CREATE TABLE IF NOT EXISTS`,
//! `ensure_column`, indexen, feed-state-triggers en live-state-triggers uit als
//! Node bij het opstarten.

use rusqlite::{Connection, OptionalExtension};
use url::Url;

const INIT_SQL: &str = include_str!("../../../src/db/migrations/001-init.sql");

fn ensure_column(conn: &Connection, table: &str, column: &str, definition: &str) {
    let sql = format!("ALTER TABLE {table} ADD COLUMN {column} {definition}");
    if let Err(e) = conn.execute_batch(&sql) {
        let msg = e.to_string();
        if !msg.to_ascii_lowercase().contains("duplicate column") {
            tracing::error!("ensure_column({table}.{column}): {msg}");
        }
    }
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.query_row(
        &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = '{column}'"),
        [],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        > 0
}

fn watch_table(
    conn: &Connection,
    name: &str,
    table: &str,
    key: impl Fn(&str) -> String,
    predicate: Option<&dyn Fn(&str) -> String>,
    columns: &str,
    operations: &[&str],
) -> rusqlite::Result<()> {
    for &op in operations {
        let row = if op == "DELETE" { "OLD" } else { "NEW" };
        let change = if op == "UPDATE" && !columns.is_empty() {
            format!("UPDATE OF {columns}")
        } else {
            op.to_owned()
        };
        let pred_row = predicate.map_or_else(|| "1".to_owned(), |f| f(row));
        let bump = |alias: &str, when: String| {
            format!(
                "INSERT INTO live_revisions (topic, rev)
      SELECT {}, 1 WHERE {when}
      ON CONFLICT(topic) DO UPDATE SET rev = rev + 1;",
                key(alias)
            )
        };
        let old_scope = if op == "UPDATE" {
            let pred_old = predicate.map_or_else(|| "1".to_owned(), |f| f("OLD"));
            let pred_new = predicate.map_or_else(|| "1".to_owned(), |f| f("NEW"));
            bump(
                "OLD",
                format!("({pred_old}) AND (NOT ({pred_new}) OR {} IS NOT {})", key("OLD"), key("NEW")),
            )
        } else {
            String::new()
        };
        let sql = format!(
            "CREATE TRIGGER IF NOT EXISTS live_{name}_{op} AFTER {change} ON {table} BEGIN
      {}
      {old_scope}
    END",
            bump(row, pred_row)
        );
        conn.execute_batch(&sql)?;
    }
    Ok(())
}

/// `FEED_EVENT_MEDIA(r)` uit `LiveState.js`: de mediasoorten van een
/// tijdlijnrij (`audio`, `image`, ...), zonder dubbelen.
fn feed_event_media(r: &str) -> String {
    format!(
        "(SELECT group_concat(DISTINCT substr(m.value ->> '$.type', 1, instr(m.value ->> '$.type', '/') - 1))
  FROM json_each(CASE WHEN json_valid({r}.media_json) THEN {r}.media_json ELSE '[]' END) m
  WHERE m.type = 'object' AND instr(m.value ->> '$.type', '/') > 1)"
    )
}

/// `installLiveEvents(db)` uit `LiveState.js` (shaer-1lt4): een teller zegt
/// DAT de Krant veranderde, deze rijen zeggen WAT, per item. Ze leven kort
/// (`prune_live_events`): wie ze mist, krijgt de teller nog.
fn install_live_events(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS live_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    topic TEXT NOT NULL,
    kind TEXT NOT NULL,
    ref TEXT,
    author TEXT,
    media TEXT,
    at INTEGER NOT NULL DEFAULT (unixepoch())
  )",
    )?;
    conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_live_events_topic ON live_events(topic, seq)")?;
    let event = |name: &str, table: &str, op: &str, row: &str, topic: String, kind: &str, rf: &str, author: &str, media: &str| {
        conn.execute_batch(&format!(
            "CREATE TRIGGER IF NOT EXISTS live_event_{name}_{op} AFTER {op} ON {table} BEGIN
      INSERT INTO live_events (topic, kind, ref, author, media)
      VALUES ({topic}, '{kind}', {row}.{rf}, {author}, {media});
    END"
        ))
    };
    let feed = |r: &str| format!("'dashboard-feed:' || {r}");
    event("timeline", "ap_timeline", "INSERT", "NEW", feed("NEW.slug"), "post", "id", "NEW.author_uri", &feed_event_media("NEW"))?;
    event("timeline", "ap_timeline", "UPDATE", "NEW", feed("NEW.slug"), "change", "id", "NULL", "NULL")?;
    event("timeline", "ap_timeline", "DELETE", "OLD", feed("OLD.slug"), "remove", "id", "NULL", "NULL")?;
    for (op, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
        event("reaction", "ap_my_reactions", op, row, feed(&format!("{row}.site_slug")), "reaction", "target_uri", "NULL", "NULL")?;
    }
    prune_live_events(conn, LIVE_EVENT_TTL)?;
    Ok(())
}

/// `LIVE_EVENT_TTL`: zo lang (seconden) blijft een gebeurtenis staan.
pub const LIVE_EVENT_TTL: i64 = 600;

/// `pruneLiveEvents(db, ttl)`.
pub fn prune_live_events(conn: &Connection, ttl: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM live_events WHERE at < unixepoch() - ?", [ttl])?;
    Ok(())
}

fn install_live_state(conn: &Connection) -> rusqlite::Result<()> {
    const ALL: &[&str] = &["INSERT", "UPDATE", "DELETE"];
    const UPD: &[&str] = &["UPDATE"];
    conn.execute_batch("CREATE TABLE IF NOT EXISTS live_revisions (topic TEXT PRIMARY KEY, rev INTEGER NOT NULL)")?;
    install_live_events(conn)?;

    let listed = |r: &str| format!("{r}.status = 'published' AND coalesce({r}.ap_visibility, '') <> 'direct'");
    watch_table(
        conn,
        "reader",
        "posts",
        |r| format!("'reader:' || {r}.site_id"),
        Some(&listed),
        "site_id, slug, title, content, excerpt, status, pinned, published_at, cover_image_url, cover_video_url, cover_alt, ap_visibility, fan_only, paid, paid_min_cents, nsfw, content_warning, type, tags",
        ALL,
    )?;

    let related_site = |r: &str, field: &str| {
        format!("(SELECT s.{field} FROM sites s JOIN posts p ON p.site_id = s.id WHERE p.id = {r}.post_id)")
    };
    let reader_resp_pred = |r: &str| {
        format!(
            "coalesce({r}.visibility, 'public') IN ('public', 'quiet') AND EXISTS (SELECT 1 FROM posts p WHERE p.id = {r}.post_id AND {})",
            listed("p")
        )
    };
    watch_table(
        conn,
        "reader_responses",
        "ap_interactions",
        |r| format!("'reader:' || {}", related_site(r, "id")),
        Some(&reader_resp_pred),
        "content, media_json, visibility",
        ALL,
    )?;

    let inbox_pred = |r: &str| format!("{} IS NOT NULL", related_site(r, "id"));
    watch_table(
        conn,
        "inbox_responses",
        "ap_interactions",
        |r| format!("'fediverse:' || {}", related_site(r, "slug")),
        Some(&inbox_pred),
        "",
        ALL,
    )?;

    for table in [
        "ap_feed_state",
        "ap_following",
        "ap_followers",
        "ap_blocks",
        "ap_read_markers",
        "ap_guardian_offers",
        "ap_guardianships",
    ] {
        watch_table(conn, table, table, |r| format!("'fediverse:' || {r}.slug"), None, "", ALL)?;
    }
    watch_table(conn, "reactions", "ap_my_reactions", |r| format!("'fediverse:' || {r}.site_slug"), None, "", ALL)?;
    let notif_pred = |r: &str| format!("{r}.key GLOB 'fedi_notif_seen:*'");
    watch_table(
        conn,
        "notif_seen",
        "app_settings",
        |r| format!("'fediverse:' || substr({r}.key, 17)"),
        Some(&notif_pred),
        "",
        ALL,
    )?;
    watch_table(conn, "thread_seen", "ap_thread_read_markers", |r| format!("'fediverse:' || {r}.slug"), None, "", ALL)?;

    watch_table(conn, "dashboard_feed", "ap_timeline", |r| format!("'dashboard-feed:' || {r}.slug"), None, "", ALL)?;
    watch_table(conn, "dashboard_reactions", "ap_my_reactions", |r| format!("'dashboard-feed:' || {r}.site_slug"), None, "", ALL)?;
    watch_table(
        conn,
        "dashboard_following",
        "ap_following",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "slug, actor_uri, name, handle, icon, status",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_followers",
        "ap_followers",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "slug, actor_uri, name, handle, icon",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_connect_cirkel",
        "ap_following",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "auto_boost, url",
        UPD,
    )?;
    watch_table(
        conn,
        "dashboard_connect_delivery",
        "ap_followers",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "last_delivery_at, last_error_at",
        UPD,
    )?;
    watch_table(
        conn,
        "dashboard_connect_requests",
        "ap_pending_follows",
        |r| format!("'dashboard-contacts:' || {r}.ward_slug"),
        None,
        "",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_connect_guardians",
        "ap_guardianships",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_connect_settings",
        "sites",
        |r| format!("'dashboard-contacts:' || {r}.slug"),
        None,
        "approve_followers, moved_to, hub_invite_until",
        UPD,
    )?;
    watch_table(
        conn,
        "dashboard_new_followers",
        "ap_followers",
        |r| format!("'dashboard-messages:' || {r}.slug"),
        None,
        "slug, actor_uri, created_at",
        ALL,
    )?;
    for table in ["ap_mentions", "ap_reports", "ap_guardian_offers", "ap_guardian_offer_accepts", "ap_guardianships"] {
        watch_table(
            conn,
            &format!("dashboard_{table}"),
            table,
            |r| format!("'dashboard-messages:' || {r}.slug"),
            None,
            "",
            ALL,
        )?;
    }
    watch_table(conn, "dashboard_sent", "ap_outbox", |r| format!("'dashboard-messages:' || {r}.site_slug"), None, "", ALL)?;
    watch_table(
        conn,
        "dashboard_replies",
        "ap_interactions",
        |r| format!("'dashboard-messages:' || {}", related_site(r, "slug")),
        Some(&inbox_pred),
        "",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_seen",
        "app_settings",
        |r| format!("'dashboard-messages:' || substr({r}.key, 17)"),
        Some(&notif_pred),
        "",
        ALL,
    )?;
    watch_table(
        conn,
        "dashboard_thread_seen",
        "ap_thread_read_markers",
        |r| format!("'dashboard-messages:' || {r}.slug"),
        None,
        "",
        ALL,
    )?;
    let post_site = |r: &str| format!("(SELECT slug FROM sites WHERE id = {r}.site_id)");
    let post_links_pred = |r: &str| {
        format!(
            "{} IS NOT NULL AND (CASE WHEN json_valid({r}.poll_json) THEN json_extract({r}.poll_json, '$.closed') = 1 ELSE 0 END OR EXISTS (SELECT 1 FROM ap_interactions WHERE post_id = {r}.id) OR EXISTS (SELECT 1 FROM ap_outbox WHERE post_id = {r}.id))",
            post_site(r)
        )
    };
    watch_table(
        conn,
        "dashboard_post_links",
        "posts",
        |r| format!("'dashboard-messages:' || {}", post_site(r)),
        Some(&post_links_pred),
        "site_id, slug, title, poll_json",
        ALL,
    )?;
    for table in ["sites", "posts", "site_members", "audio_tracks", "playlists", "shows", "media"] {
        let col = if table == "sites" { "id" } else { "site_id" };
        watch_table(conn, &format!("site_{table}"), table, |r| format!("'admin-site:' || {r}.{col}"), None, "", ALL)?;
    }
    watch_table(conn, "own_account", "users", |r| format!("'account:' || {r}.id"), None, "", ALL)?;
    for table in ["users", "sites", "posts", "app_settings", "site_members", "audio_tracks", "playlists", "shows", "media"] {
        watch_table(conn, &format!("admin_{table}"), table, |_| "'admin'".to_owned(), None, "", ALL)?;
    }
    Ok(())
}

fn feed_state_triggers(conn: &Connection, pap: bool) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ap_read_markers (
          slug TEXT NOT NULL,
          other TEXT NOT NULL,
          cursor TEXT NOT NULL,
          at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, other)
        );
        CREATE TABLE IF NOT EXISTS ap_thread_read_markers (
          slug TEXT NOT NULL,
          thread_key TEXT NOT NULL,
          seen_at INTEGER NOT NULL,
          seen_id INTEGER NOT NULL,
          PRIMARY KEY (slug, thread_key)
        );
        CREATE TABLE IF NOT EXISTS ap_feed_state (
          slug TEXT NOT NULL,
          object_uri TEXT NOT NULL,
          rev INTEGER NOT NULL,
          kind TEXT NOT NULL,
          at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, object_uri)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_feed_state_rev ON ap_feed_state(slug, rev);
        CREATE TABLE IF NOT EXISTS ap_feed_rev (n INTEGER NOT NULL);",
    )?;
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM ap_feed_rev", [], |r| r.get(0))?;
    if n == 0 {
        conn.execute("INSERT INTO ap_feed_rev (n) VALUES (0)", [])?;
    }
    let zet = |naam: &str, event: &str, table: &str, slug: &str, uri: &str, kind: &str, extra: &str, when: &str| {
        let w = if when.is_empty() { String::new() } else { format!(" WHEN {when}") };
        let body = if extra.is_empty() {
            format!("VALUES ({slug}, {uri}, (SELECT n FROM ap_feed_rev), '{kind}')")
        } else {
            extra.to_owned()
        };
        format!(
            "DROP TRIGGER IF EXISTS {naam};
            CREATE TRIGGER {naam} AFTER {event} ON {table}{w} BEGIN
              UPDATE ap_feed_rev SET n = n + 1;
              INSERT INTO ap_feed_state (slug, object_uri, rev, kind)
                {body}
                ON CONFLICT(slug, object_uri) DO UPDATE
                  SET rev = excluded.rev, kind = excluded.kind, at = CURRENT_TIMESTAMP;
            END;"
        )
    };
    let join_posts = |uri: &str, kind: &str| {
        format!("SELECT s.slug, {uri}, (SELECT n FROM ap_feed_rev), '{kind}' FROM posts p JOIN sites s ON s.id = p.site_id")
    };
    let batch = [
        zet("trg_feed_tl_ins", "INSERT", "ap_timeline", "NEW.slug", "NEW.id", "new", "", ""),
        zet("trg_feed_tl_upd", "UPDATE OF content, media_json, nsfw, cw, url, poll_json, quote_json, embed_json", "ap_timeline", "NEW.slug", "NEW.id", "updated", "", ""),
        zet("trg_feed_tl_del", "DELETE", "ap_timeline", "OLD.slug", "OLD.id", "deleted", "", ""),
        zet("trg_feed_mn_ins", "INSERT", "ap_mentions", "NEW.slug", "NEW.object_uri", "new", "", ""),
        zet("trg_feed_mn_upd", "UPDATE OF content, media_json, quote_json, embed_json", "ap_mentions", "NEW.slug", "NEW.object_uri", "updated", "", ""),
        zet("trg_feed_mn_del", "DELETE", "ap_mentions", "OLD.slug", "OLD.object_uri", "deleted", "", ""),
        zet("trg_feed_ob_ins", "INSERT", "ap_outbox", "NEW.site_slug", "NEW.id", "new", "", ""),
        zet("trg_feed_ob_upd", "UPDATE OF content, attachments", "ap_outbox", "NEW.site_slug", "NEW.id", "updated", "", ""),
        zet("trg_feed_ob_del", "DELETE", "ap_outbox", "OLD.site_slug", "OLD.id", "deleted", "", ""),
        zet("trg_feed_ia_ins", "INSERT", "ap_interactions", "", "", "", &format!("{} WHERE p.id = NEW.post_id", join_posts("NEW.object_uri", "new")), "NEW.kind = 'reply'"),
        zet("trg_feed_ia_upd", "UPDATE OF content, media_json, quote_json, embed_json", "ap_interactions", "", "", "", &format!("{} WHERE p.id = NEW.post_id", join_posts("NEW.object_uri", "updated")), "NEW.kind = 'reply'"),
        zet("trg_feed_ia_del", "DELETE", "ap_interactions", "", "", "", &format!("{} WHERE p.id = OLD.post_id", join_posts("OLD.object_uri", "deleted")), "OLD.kind = 'reply'"),
    ]
    .join("\n");
    conn.execute_batch(&batch)?;

    install_live_state(conn)?;

    if pap {
        const ALL: &[&str] = &["INSERT", "UPDATE", "DELETE"];
        for table in ["pap_audit_events", "ap_reports", "users", "sites", "posts", "app_settings"] {
            watch_table(conn, &format!("pap_{table}"), table, |_| "'pap-admin'".to_owned(), None, "", ALL)?;
        }
        let owner_pred = |r: &str| format!("{r}.owner_id IS NOT NULL");
        watch_table(conn, "account_site", "sites", |r| format!("'account:' || {r}.owner_id"), Some(&owner_pred), "", ALL)?;
        for (table, slug_col) in [
            ("ap_pending_follows", "ward_slug"),
            ("ap_pending_outgoing_follows", "ward_slug"),
            ("ap_followers", "slug"),
            ("ap_following", "slug"),
        ] {
            let owner = |r: &str| format!("(SELECT owner_id FROM sites WHERE slug = {r}.{slug_col})");
            let pred = |r: &str| format!("{} IS NOT NULL", owner(r));
            watch_table(
                conn,
                &format!("account_{table}"),
                table,
                |r| format!("'account:' || {}", owner(r)),
                Some(&pred),
                "",
                ALL,
            )?;
        }
        let post_report = |r: &str| {
            format!("EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid({r}.objects) THEN {r}.objects ELSE '[]' END) WHERE type = 'text' AND value LIKE '%/ap/notes/%')")
        };
        watch_table(conn, "mod_reports", "ap_reports", |_| "'pap-mod'".to_owned(), Some(&post_report), "", ALL)?;
        watch_table(conn, "mod_actions", "pap_moderation_actions", |_| "'pap-mod'".to_owned(), None, "", ALL)?;
    }
    Ok(())
}

/// `initializeDatabase()` uit `src/config/database.js`.
/// Volledig idempotent: veilig om bij elke start te draaien op zowel een lege
/// als een bestaande database.
pub fn initialize_database(conn: &Connection, pap: bool) -> rusqlite::Result<()> {
    let has_users: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='users'", [], |_| Ok(()))
        .optional()?
        .is_some();
    if !has_users {
        tracing::info!("Database-schema aanmaken (001-init.sql)...");
        conn.execute_batch(INIT_SQL)?;
    }

    // Additieve kolommen op users & sites
    ensure_column(conn, "users", "pap_status", "TEXT NOT NULL DEFAULT 'approved'");
    ensure_column(conn, "users", "pap_moderator", "INTEGER NOT NULL DEFAULT 0");
    ensure_column(conn, "users", "pap_suspended_at", "TEXT");
    ensure_column(conn, "users", "pap_closing_at", "TEXT");
    ensure_column(conn, "users", "pap_delete_at", "TEXT");
    // Wanneer de app (OAuth, C2S) dit account voor het laatst gebruikte
    // (shaer-yomp). Een eigen tabel en geen kolom in users: users heeft
    // live-triggers, en een token verdwijnt bij uitloggen.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS account_app_use (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    used_at TEXT NOT NULL
  )",
    )?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pap_departed (
          slug TEXT PRIMARY KEY,
          deleted_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
          files TEXT,
          held INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS pap_media_owners (
          path TEXT PRIMARY KEY,
          user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS ap_pending_follows (
          id TEXT PRIMARY KEY,
          ward_slug TEXT NOT NULL,
          follower_uri TEXT NOT NULL,
          follower_inbox TEXT,
          follower_shared_inbox TEXT,
          follower_name TEXT,
          follower_handle TEXT,
          follower_icon TEXT,
          activity_json TEXT,
          quorum TEXT DEFAULT 'any',
          status TEXT DEFAULT 'pending',
          created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS ap_pending_follow_approvals (
          follow_id TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          decision TEXT NOT NULL,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (follow_id, guardian_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_pending_outgoing_follows (
          id TEXT PRIMARY KEY,
          ward_slug TEXT NOT NULL,
          target_uri TEXT NOT NULL,
          target_inbox TEXT,
          target_name TEXT,
          target_handle TEXT,
          target_icon TEXT,
          quorum TEXT DEFAULT 'any',
          status TEXT DEFAULT 'pending',
          created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_ap_outgoing_follows_target
          ON ap_pending_outgoing_follows(ward_slug, target_uri);
        CREATE TABLE IF NOT EXISTS ap_guardian_events (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          kind TEXT NOT NULL,
          payload TEXT,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_ap_guardian_events_slug ON ap_guardian_events(slug, id DESC);
        CREATE TABLE IF NOT EXISTS ap_outgoing_follow_approvals (
          follow_id TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          decision TEXT NOT NULL,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (follow_id, guardian_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_follow_reviews (
          id TEXT NOT NULL,
          guardian_slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          ward_inbox TEXT,
          follower_uri TEXT NOT NULL,
          follower_handle TEXT,
          follower_icon TEXT,
          follow_json TEXT,
          status TEXT DEFAULT 'pending',
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (guardian_slug, id)
        );",
    )?;

    ensure_column(conn, "ap_follow_reviews", "direction", "TEXT DEFAULT 'incoming'");
    ensure_column(conn, "ap_follow_reviews", "target_uri", "TEXT");
    ensure_column(conn, "ap_follow_reviews", "target_handle", "TEXT");

    ensure_column(conn, "sites", "enable_audio_player", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "approve_followers", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "hub_invite_until", "INTEGER");
    ensure_column(conn, "sites", "profile_photo", "TEXT");
    ensure_column(conn, "sites", "mb_artist_id", "TEXT");
    ensure_column(conn, "sites", "mb_artist_name", "TEXT");
    ensure_column(conn, "sites", "allow_circle", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "is_primary", "INTEGER DEFAULT 0");
    if let Ok(None) = conn.query_row("SELECT 1 FROM sites WHERE is_primary = 1 LIMIT 1", [], |_| Ok(())).optional()
        && let Ok(Some(oldest)) = conn
            .query_row("SELECT id FROM sites ORDER BY created_at ASC LIMIT 1", [], |r| r.get::<_, String>(0))
            .optional()
    {
        let _ = conn.execute("UPDATE sites SET is_primary = 1 WHERE id = ?", [oldest]);
    }
    ensure_column(conn, "sites", "twitter", "TEXT");
    ensure_column(conn, "sites", "schema_type", "TEXT DEFAULT 'Person'");
    ensure_column(conn, "sites", "publisher_name", "TEXT");
    ensure_column(conn, "sites", "publisher_url", "TEXT");
    ensure_column(conn, "sites", "publisher_logo", "TEXT");
    ensure_column(conn, "sites", "profile_enabled", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "profile_name", "TEXT");
    ensure_column(conn, "sites", "profile_bio", "TEXT");
    ensure_column(conn, "sites", "profile_links", "TEXT");
    ensure_column(conn, "sites", "feed_view_default", "TEXT DEFAULT 'grid'");
    ensure_column(conn, "sites", "feed_view_switch", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "feed_alt_view", "TEXT DEFAULT 'reader'");
    ensure_column(conn, "sites", "reader_full_page", "INTEGER DEFAULT 0");
    ensure_column(conn, "sites", "identity_proofs", "TEXT");
    ensure_column(conn, "sites", "layout", "TEXT");
    ensure_column(conn, "sites", "show_search", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "show_archive_link", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "external_embeds", "INTEGER");
    ensure_column(conn, "sites", "external_threads", "INTEGER");
    ensure_column(conn, "sites", "gate_replies", "INTEGER");
    ensure_column(conn, "sites", "gate_images", "INTEGER");
    ensure_column(conn, "sites", "gate_messages", "INTEGER");
    ensure_column(conn, "sites", "gate_compose", "INTEGER");
    ensure_column(conn, "sites", "gate_music", "INTEGER");
    ensure_column(conn, "sites", "gate_video", "INTEGER");
    ensure_column(conn, "sites", "gate_quote_cards", "INTEGER");
    ensure_column(conn, "sites", "gate_custom_emoji", "INTEGER");
    ensure_column(conn, "sites", "gate_account_move", "INTEGER");
    ensure_column(conn, "sites", "gate_account_delete", "INTEGER");
    ensure_column(conn, "sites", "gate_following", "INTEGER");
    ensure_column(conn, "sites", "external_playback", "INTEGER");
    ensure_column(conn, "sites", "og_theme", "TEXT");
    ensure_column(conn, "sites", "ap_aliases", "TEXT");
    ensure_column(conn, "sites", "moved_to", "TEXT");
    ensure_column(conn, "sites", "migration_complete", "INTEGER DEFAULT 1");
    ensure_column(conn, "sites", "follow_doors", "INTEGER DEFAULT 0");

    ensure_column(conn, "playlists", "release_date", "TEXT");
    ensure_column(conn, "playlists", "mb_release_id", "TEXT");
    ensure_column(conn, "audio_tracks", "cover_url", "TEXT");
    ensure_column(conn, "audio_tracks", "album", "TEXT");
    ensure_column(conn, "audio_tracks", "play_count", "INTEGER DEFAULT 0");
    ensure_column(conn, "audio_tracks", "downloadable", "INTEGER DEFAULT 0");
    ensure_column(conn, "audio_tracks", "credit", "TEXT");
    ensure_column(conn, "audio_tracks", "license", "TEXT");
    ensure_column(conn, "audio_tracks", "link_spotify", "TEXT");
    ensure_column(conn, "audio_tracks", "link_youtube", "TEXT");
    ensure_column(conn, "audio_tracks", "link_soundcloud", "TEXT");
    ensure_column(conn, "audio_tracks", "fedi_open", "INTEGER DEFAULT 0");

    ensure_column(conn, "users", "reset_token", "TEXT");
    ensure_column(conn, "users", "reset_token_expires", "DATETIME");
    ensure_column(conn, "users", "google_sub", "TEXT");
    ensure_column(conn, "users", "readonly", "INTEGER DEFAULT 0");
    ensure_column(conn, "users", "lang", "TEXT");

    ensure_column(conn, "posts", "noindex", "INTEGER DEFAULT 0");
    ensure_column(conn, "posts", "publish_at", "DATETIME");
    ensure_column(conn, "posts", "fan_only", "INTEGER DEFAULT 0");
    ensure_column(conn, "posts", "nsfw", "INTEGER DEFAULT 0");
    ensure_column(conn, "posts", "cover_video_url", "TEXT");
    ensure_column(conn, "posts", "cover_alt", "TEXT");
    ensure_column(conn, "posts", "language", "TEXT");
    ensure_column(conn, "posts", "content_warning", "TEXT");
    ensure_column(conn, "posts", "type", "TEXT DEFAULT 'post'");
    ensure_column(conn, "posts", "poll_json", "TEXT");
    ensure_column(conn, "posts", "view_count", "INTEGER DEFAULT 0");

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS playlists (
          id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL,
          title TEXT NOT NULL,
          artist TEXT,
          year INTEGER,
          cover_url TEXT,
          kind TEXT DEFAULT 'album',
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          FOREIGN KEY (site_id) REFERENCES sites(id)
        );
        CREATE TABLE IF NOT EXISTS playlist_tracks (
          playlist_id TEXT NOT NULL,
          track_id TEXT NOT NULL,
          position INTEGER NOT NULL DEFAULT 0,
          PRIMARY KEY (playlist_id, track_id),
          FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
          FOREIGN KEY (track_id) REFERENCES audio_tracks(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_playlist_tracks_pos ON playlist_tracks(playlist_id, position);
        CREATE TABLE IF NOT EXISTS app_settings (
          key TEXT PRIMARY KEY,
          value TEXT,
          updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS stat_daily (
          site_id TEXT NOT NULL,
          day TEXT NOT NULL,
          pageviews INTEGER NOT NULL DEFAULT 0,
          PRIMARY KEY (site_id, day)
        );
        CREATE TABLE IF NOT EXISTS stat_visitor_day (
          site_id TEXT NOT NULL,
          day TEXT NOT NULL,
          visitor_hash TEXT NOT NULL,
          PRIMARY KEY (site_id, day, visitor_hash)
        );
        CREATE INDEX IF NOT EXISTS idx_stat_visitor_day ON stat_visitor_day(site_id, day);
        CREATE TABLE IF NOT EXISTS stat_referrer (
          site_id TEXT NOT NULL,
          host TEXT NOT NULL,
          count INTEGER NOT NULL DEFAULT 0,
          PRIMARY KEY (site_id, host)
        );
        CREATE TABLE IF NOT EXISTS subscribers (
          id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL,
          email TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'pending',
          source TEXT DEFAULT 'widget',
          token TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          confirmed_at DATETIME,
          UNIQUE(site_id, email)
        );
        CREATE INDEX IF NOT EXISTS idx_subscribers_site_status ON subscribers(site_id, status);
        CREATE TABLE IF NOT EXISTS newsletters (
          id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL,
          subject TEXT NOT NULL,
          body TEXT NOT NULL,
          sent_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          recipient_count INTEGER DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS shows (
          id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL,
          date TEXT NOT NULL,
          time TEXT,
          city TEXT NOT NULL,
          venue TEXT,
          country TEXT,
          ticket_url TEXT,
          notes TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_shows_site_date ON shows(site_id, date);
        CREATE TABLE IF NOT EXISTS link_clicks (
          site_id TEXT NOT NULL,
          url TEXT NOT NULL,
          clicks INTEGER DEFAULT 0,
          updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (site_id, url)
        );
        CREATE TABLE IF NOT EXISTS ap_keys (
          slug TEXT PRIMARY KEY,
          public_pem TEXT NOT NULL,
          private_pem TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS ap_library_followers (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          actor_uri TEXT NOT NULL,
          inbox TEXT,
          shared_inbox TEXT,
          name TEXT,
          handle TEXT,
          icon TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          last_delivery_at DATETIME,
          last_error_at DATETIME,
          UNIQUE (slug, actor_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_door_subscribers (
          slug TEXT NOT NULL,
          actor_uri TEXT NOT NULL,
          inbox TEXT,
          shared_inbox TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE (slug, actor_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_door_follows (
          slug TEXT NOT NULL,
          friend_uri TEXT NOT NULL,
          door_id TEXT,
          inbox TEXT,
          follow_id TEXT,
          status TEXT NOT NULL DEFAULT 'none',
          checked_at DATETIME,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE (slug, friend_uri)
        );
        CREATE TABLE IF NOT EXISTS identity_proof_clients (
          slug TEXT NOT NULL,
          subject TEXT NOT NULL,
          client_id TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, subject)
        );
        CREATE TABLE IF NOT EXISTS owa_tokens (
          token TEXT PRIMARY KEY,
          actor_uri TEXT NOT NULL,
          created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_owa_tokens_created ON owa_tokens(created_at);
        CREATE TABLE IF NOT EXISTS ap_followers (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          actor_uri TEXT NOT NULL,
          inbox TEXT,
          shared_inbox TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, actor_uri)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_followers_slug ON ap_followers(slug);
        CREATE TABLE IF NOT EXISTS ap_interactions (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          kind TEXT NOT NULL,
          post_id TEXT NOT NULL,
          object_uri TEXT NOT NULL DEFAULT '',
          actor_uri TEXT NOT NULL,
          actor_name TEXT,
          actor_handle TEXT,
          actor_url TEXT,
          actor_icon TEXT,
          content TEXT,
          published TEXT,
          parent_uri TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(kind, post_id, actor_uri, object_uri)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_inter_post ON ap_interactions(post_id, kind);
        CREATE TABLE IF NOT EXISTS ap_rejected_objects (
          object_uri TEXT PRIMARY KEY,
          post_id TEXT,
          reason TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS oauth_clients (
          client_id TEXT PRIMARY KEY,
          client_name TEXT,
          redirect_uris TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS oauth_codes (
          code TEXT PRIMARY KEY,
          client_id TEXT NOT NULL,
          user_id TEXT NOT NULL,
          site_slug TEXT NOT NULL,
          redirect_uri TEXT NOT NULL,
          code_challenge TEXT,
          scope TEXT,
          expires_at DATETIME NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS oauth_tokens (
          token_hash TEXT PRIMARY KEY,
          client_id TEXT NOT NULL,
          user_id TEXT NOT NULL,
          site_slug TEXT NOT NULL,
          scope TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          last_used_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS paid_patreon (
          site_id TEXT PRIMARY KEY,
          client_id TEXT,
          client_secret_enc TEXT,
          campaign_id TEXT,
          access_token_enc TEXT,
          refresh_token_enc TEXT,
          token_exp INTEGER,
          default_min_cents INTEGER DEFAULT 0,
          updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS paid_entitlements (
          credential_id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL,
          public_key TEXT NOT NULL,
          counter INTEGER DEFAULT 0,
          transports TEXT,
          min_cents INTEGER DEFAULT 0,
          expires_at INTEGER NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS push_subscriptions (
          endpoint TEXT PRIMARY KEY,
          user_id TEXT NOT NULL,
          p256dh TEXT NOT NULL,
          auth TEXT NOT NULL,
          alert_types TEXT,
          ua_label TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          last_ok_at DATETIME
        );
        CREATE TABLE IF NOT EXISTS ap_outbox (
          id TEXT PRIMARY KEY,
          site_slug TEXT NOT NULL,
          post_id TEXT NOT NULL,
          post_slug TEXT,
          in_reply_to TEXT,
          to_actor TEXT,
          to_handle TEXT,
          content TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_ap_outbox_post ON ap_outbox(post_id);
        CREATE TABLE IF NOT EXISTS ap_my_reactions (
          site_slug TEXT NOT NULL,
          target_uri TEXT NOT NULL,
          kind TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(site_slug, target_uri, kind)
        );
        CREATE TABLE IF NOT EXISTS ap_sent_reactions (
          site_slug TEXT NOT NULL,
          target_uri TEXT NOT NULL,
          kind TEXT NOT NULL,
          activity_id TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (site_slug, target_uri, kind)
        );
        CREATE TABLE IF NOT EXISTS ap_following (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          actor_uri TEXT NOT NULL,
          handle TEXT, name TEXT, icon TEXT, url TEXT,
          inbox TEXT,
          follow_id TEXT,
          status TEXT DEFAULT 'pending',
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, actor_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_seen_notes (
          uri TEXT PRIMARY KEY,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_ap_seen_notes_age ON ap_seen_notes(created_at);
        CREATE TABLE IF NOT EXISTS ap_timeline (
          id TEXT NOT NULL,
          slug TEXT NOT NULL,
          author_uri TEXT, author_name TEXT, author_handle TEXT, author_icon TEXT, author_url TEXT,
          content TEXT, url TEXT, published TEXT, media_json TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, id)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_timeline_slug ON ap_timeline(slug, published);
        CREATE INDEX IF NOT EXISTS idx_ap_timeline_url ON ap_timeline(slug, url);
        CREATE TABLE IF NOT EXISTS ap_migration (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          origin TEXT NOT NULL,
          target TEXT NOT NULL,
          source_actor TEXT NOT NULL DEFAULT '',
          is_public INTEGER NOT NULL DEFAULT 1,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, origin)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_migration_slug ON ap_migration(slug, id DESC);
        CREATE TABLE IF NOT EXISTS ap_moves (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          move_id TEXT NOT NULL,
          source_actor TEXT NOT NULL,
          target_actor TEXT NOT NULL,
          activity_json TEXT NOT NULL,
          actor_json TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, move_id)
        );
        CREATE TABLE IF NOT EXISTS ap_blocks (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          target TEXT NOT NULL,
          kind TEXT NOT NULL,
          label TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, target)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_blocks_target ON ap_blocks(target);
        CREATE TABLE IF NOT EXISTS ap_guardianships (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          role TEXT NOT NULL,
          other_uri TEXT NOT NULL,
          other_handle TEXT,
          status TEXT NOT NULL,
          offer_id TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, role, other_uri)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_guardianships_slug ON ap_guardianships(slug, role, status);
        CREATE TABLE IF NOT EXISTS ap_guardian_offers (
          offer_id TEXT NOT NULL,
          slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          candidate_uri TEXT NOT NULL,
          existing_guardians TEXT NOT NULL DEFAULT '[]',
          status TEXT NOT NULL DEFAULT 'pending',
          handle TEXT,
          ward_handle TEXT,
          candidate_handle TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, offer_id)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_guardian_offers_slug ON ap_guardian_offers(slug, status);
        CREATE TABLE IF NOT EXISTS ap_guardian_offer_accepts (
          offer_id TEXT NOT NULL,
          slug TEXT NOT NULL,
          party_uri TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, offer_id, party_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_gated_offers (
          offer_id TEXT PRIMARY KEY,
          slug TEXT NOT NULL,
          feature TEXT NOT NULL,
          value INTEGER NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS ap_gated_reviews (
          id TEXT NOT NULL,
          guardian_slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          ward_inbox TEXT,
          proposer TEXT,
          feature TEXT NOT NULL,
          value INTEGER NOT NULL,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (guardian_slug, id)
        );
        CREATE TABLE IF NOT EXISTS ap_gated_sent (
          offer_id TEXT PRIMARY KEY,
          guardian_slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          feature TEXT NOT NULL,
          value INTEGER NOT NULL,
          status TEXT NOT NULL DEFAULT 'open',
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS ap_gated_votes (
          slug TEXT NOT NULL,
          feature TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          value INTEGER NOT NULL,
          opened_at DATETIME NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (slug, feature, guardian_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_guardian_attention (
          ward_slug TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          state TEXT NOT NULL DEFAULT 'active',
          away_until INTEGER,
          PRIMARY KEY (ward_slug, guardian_uri)
        );
        CREATE TABLE IF NOT EXISTS ap_attention_requests (
          ward_slug TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          request_id TEXT NOT NULL,
          asked_at INTEGER NOT NULL,
          PRIMARY KEY (ward_slug, guardian_uri, request_id)
        );
        CREATE TABLE IF NOT EXISTS ap_lapses (
          id TEXT PRIMARY KEY,
          ward_slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          target_uri TEXT NOT NULL,
          opened_by TEXT NOT NULL,
          set_json TEXT NOT NULL,
          accepts_json TEXT NOT NULL DEFAULT '[]',
          rejects_json TEXT NOT NULL DEFAULT '[]',
          opened_at INTEGER NOT NULL,
          window_ms INTEGER NOT NULL,
          cancelled INTEGER NOT NULL DEFAULT 0,
          applied INTEGER NOT NULL DEFAULT 0,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS ap_delivery (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          inbox TEXT NOT NULL,
          body TEXT NOT NULL,
          attempts INTEGER NOT NULL DEFAULT 0,
          next_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_ap_delivery_due ON ap_delivery(next_at);
        CREATE TABLE IF NOT EXISTS poll_votes (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          post_id INTEGER NOT NULL,
          actor_uri TEXT NOT NULL,
          choice TEXT NOT NULL,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(post_id, actor_uri, choice)
        );
        CREATE INDEX IF NOT EXISTS idx_poll_votes_post ON poll_votes(post_id);
        CREATE TABLE IF NOT EXISTS ap_mentions (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          object_uri TEXT NOT NULL,
          note_url TEXT,
          actor_uri TEXT, actor_name TEXT, actor_handle TEXT, actor_icon TEXT, actor_url TEXT,
          content TEXT,
          published TEXT,
          in_reply_to TEXT,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
          UNIQUE(slug, object_uri)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_mentions_slug ON ap_mentions(slug, created_at);
        CREATE TABLE IF NOT EXISTS ap_reports (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          actor_uri TEXT,
          actor_name TEXT, actor_handle TEXT, actor_icon TEXT,
          content TEXT,
          objects TEXT,
          seen INTEGER DEFAULT 0,
          created_at DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_ap_reports_slug ON ap_reports(slug, created_at);
        CREATE TABLE IF NOT EXISTS pap_moderation_actions (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          report_id INTEGER NOT NULL,
          post_id TEXT NOT NULL,
          slug TEXT NOT NULL,
          moderator_id TEXT NOT NULL,
          action TEXT NOT NULL,
          created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_pap_moderation_post ON pap_moderation_actions(slug, post_id, id);
        CREATE TABLE IF NOT EXISTS pap_audit_events (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          actor_id TEXT NOT NULL,
          actor_name TEXT,
          action TEXT NOT NULL,
          target_id TEXT NOT NULL,
          target_name TEXT NOT NULL,
          report_id INTEGER,
          moderation_action_id INTEGER UNIQUE,
          created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        INSERT OR IGNORE INTO pap_audit_events (actor_id, actor_name, action, target_id, target_name,
          report_id, moderation_action_id, created_at)
        SELECT m.moderator_id, u.username, 'moderation.post.' || m.action, m.post_id, m.slug,
               m.report_id, m.id, m.created_at
          FROM pap_moderation_actions m LEFT JOIN users u ON u.id = m.moderator_id
         WHERE NOT EXISTS (SELECT 1 FROM pap_audit_events a WHERE a.moderation_action_id = m.id)
         ORDER BY m.created_at, m.id;
        CREATE TABLE IF NOT EXISTS ap_help_state (
          note_uri TEXT NOT NULL,
          guardian_uri TEXT NOT NULL,
          kind TEXT NOT NULL,
          guardian_handle TEXT,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          PRIMARY KEY (note_uri, guardian_uri, kind)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_help_state_note ON ap_help_state(note_uri);
        CREATE TABLE IF NOT EXISTS ap_gate_requests (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          slug TEXT NOT NULL,
          ward_uri TEXT NOT NULL,
          feature TEXT NOT NULL,
          note_uri TEXT,
          created_at TEXT DEFAULT CURRENT_TIMESTAMP,
          handled_at TEXT,
          UNIQUE (slug, ward_uri, feature, handled_at)
        );
        CREATE INDEX IF NOT EXISTS idx_ap_gate_requests_slug ON ap_gate_requests(slug, handled_at);
        -- Eigen video's in posts, en hoe ver ze zijn met omzetten (video_converter.rs).
        -- status: uploading -> queued -> converting -> ready | failed.
        CREATE TABLE IF NOT EXISTS videos (
          id TEXT PRIMARY KEY,
          site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
          user_id TEXT NOT NULL,
          name TEXT NOT NULL DEFAULT '',
          status TEXT NOT NULL,
          upload_size INTEGER NOT NULL,
          size INTEGER,
          duration REAL,
          width INTEGER,
          height INTEGER,
          attempts INTEGER NOT NULL DEFAULT 0,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        );",
    )?;

    ensure_column(conn, "ap_interactions", "parent_uri", "TEXT");
    ensure_column(conn, "ap_interactions", "acted_boost", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_interactions", "acted_like", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_interactions", "visibility", "TEXT DEFAULT 'public'");
    ensure_column(conn, "ap_interactions", "emoji_json", "TEXT");
    ensure_column(conn, "ap_interactions", "actor_emoji_json", "TEXT");
    ensure_column(conn, "ap_interactions", "media_json", "TEXT");
    ensure_column(conn, "ap_interactions", "quote_json", "TEXT");
    ensure_column(conn, "ap_interactions", "embed_json", "TEXT");

    ensure_column(conn, "ap_delivery", "host", "TEXT");
    ensure_column(conn, "ap_delivery", "tried", "INTEGER DEFAULT 1");
    if let Ok(mut st) = conn.prepare("SELECT id, inbox FROM ap_delivery WHERE host IS NULL")
        && let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
    {
        for (id, inbox) in rows.filter_map(Result::ok) {
            if let Ok(u) = Url::parse(&inbox)
                && let Some(h) = u.host_str()
            {
                let host = match u.port() {
                    Some(p) => format!("{}:{}", h.to_ascii_lowercase(), p),
                    None => h.to_ascii_lowercase(),
                };
                let _ = conn.execute("UPDATE ap_delivery SET host = ? WHERE id = ?", rusqlite::params![host, id]);
            }
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_ap_delivery_inbox ON ap_delivery(inbox, id);
         CREATE INDEX IF NOT EXISTS idx_ap_delivery_host ON ap_delivery(host);",
    )?;

    ensure_column(conn, "ap_following", "auto_boost", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_following", "display_at", "DATETIME");

    ensure_column(conn, "ap_timeline", "boosted", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_timeline", "liked", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_timeline", "nsfw", "INTEGER DEFAULT 0");
    ensure_column(conn, "ap_timeline", "cw", "TEXT");
    ensure_column(conn, "ap_timeline", "visibility", "TEXT");
    ensure_column(conn, "ap_timeline", "emoji_json", "TEXT");
    ensure_column(conn, "ap_timeline", "link_json", "TEXT");
    ensure_column(conn, "ap_timeline", "quote_json", "TEXT");
    ensure_column(conn, "ap_timeline", "embed_json", "TEXT");
    ensure_column(conn, "ap_timeline", "author_emoji_json", "TEXT");
    ensure_column(conn, "ap_timeline", "reblog_emoji_json", "TEXT");
    ensure_column(conn, "ap_timeline", "reblog_name", "TEXT");
    ensure_column(conn, "ap_timeline", "reblog_handle", "TEXT");
    ensure_column(conn, "ap_timeline", "reblog_icon", "TEXT");
    ensure_column(conn, "ap_timeline", "poll_json", "TEXT");
    ensure_column(conn, "ap_timeline", "has_guardians", "INTEGER");

    ensure_column(conn, "posts", "quote_uri", "TEXT");
    ensure_column(conn, "posts", "quote_json", "TEXT");
    ensure_column(conn, "posts", "embed_json", "TEXT");
    ensure_column(conn, "posts", "quote_actor", "TEXT");
    ensure_column(conn, "posts", "content_rendered", "TEXT");
    ensure_column(conn, "posts", "ap_visibility", "TEXT");
    ensure_column(conn, "posts", "paid", "INTEGER DEFAULT 0");
    ensure_column(conn, "posts", "paid_min_cents", "INTEGER");
    ensure_column(conn, "posts", "emoji_story_json", "TEXT");
    ensure_column(conn, "posts", "c2s_attachments", "TEXT");

    ensure_column(conn, "paid_patreon", "patreon_url", "TEXT");

    ensure_column(conn, "ap_followers", "last_delivery_at", "DATETIME");
    ensure_column(conn, "ap_followers", "last_error_at", "DATETIME");
    let had_gate = has_column(conn, "ap_followers", "gate_approved");
    ensure_column(conn, "ap_followers", "gate_approved", "INTEGER DEFAULT 0");
    if !had_gate {
        let _ = conn.execute("UPDATE ap_followers SET gate_approved = 1", []);
    }
    ensure_column(conn, "ap_followers", "name", "TEXT");
    ensure_column(conn, "ap_followers", "handle", "TEXT");
    ensure_column(conn, "ap_followers", "icon", "TEXT");
    ensure_column(conn, "ap_followers", "display_at", "DATETIME");

    ensure_column(conn, "ap_outbox", "language", "TEXT");
    ensure_column(conn, "ap_outbox", "attachments", "TEXT");
    ensure_column(conn, "ap_outbox", "visibility", "TEXT");
    ensure_column(conn, "ap_outbox", "to_actors", "TEXT");
    ensure_column(conn, "ap_outbox", "reached", "TEXT");
    ensure_column(conn, "ap_outbox", "help_request", "INTEGER");
    ensure_column(conn, "ap_outbox", "wave", "INTEGER");
    ensure_column(conn, "ap_outbox", "away_until", "INTEGER");
    ensure_column(conn, "ap_outbox", "emoji_story_json", "TEXT");
    ensure_column(conn, "ap_outbox", "conv", "TEXT");
    ensure_column(conn, "ap_outbox", "context", "TEXT");

    ensure_column(conn, "ap_gated_offers", "proposer", "TEXT");
    ensure_column(conn, "ap_gated_reviews", "decisive", "INTEGER");

    ensure_column(conn, "ap_mentions", "help_request", "INTEGER");
    ensure_column(conn, "ap_mentions", "wave", "INTEGER");
    ensure_column(conn, "ap_mentions", "has_guardians", "INTEGER");
    ensure_column(conn, "ap_mentions", "emoji_json", "TEXT");
    ensure_column(conn, "ap_mentions", "actor_emoji_json", "TEXT");
    ensure_column(conn, "ap_mentions", "media_json", "TEXT");
    ensure_column(conn, "ap_mentions", "quote_json", "TEXT");
    ensure_column(conn, "ap_mentions", "embed_json", "TEXT");
    ensure_column(conn, "ap_mentions", "in_reply_to", "TEXT");
    ensure_column(conn, "ap_mentions", "visibility", "TEXT");
    ensure_column(conn, "ap_mentions", "conv", "TEXT");
    ensure_column(conn, "ap_mentions", "participants", "TEXT");
    ensure_column(conn, "ap_mentions", "context", "TEXT");

    let _ = conn.execute_batch(
        "UPDATE posts SET cover_video_url = NULL WHERE cover_video_url LIKE '/media/reply-media/%' AND instr(content, cover_video_url) > 0;
         UPDATE posts SET cover_image_url = NULL WHERE cover_image_url LIKE '/media/reply-media/%' AND instr(content, cover_image_url) > 0;",
    );

    for (table, col) in [
        ("ap_timeline", "created_at"),
        ("ap_timeline", "published"),
        ("ap_mentions", "created_at"),
        ("ap_mentions", "published"),
        ("ap_interactions", "created_at"),
        ("ap_interactions", "published"),
        ("ap_outbox", "created_at"),
    ] {
        let _ = conn.execute(
            &format!(
                "UPDATE {table} SET {col} = strftime('%Y-%m-%dT%H:%M:%SZ', {col})
                  WHERE {col} IS NOT NULL AND {col} LIKE '____-__-__ %'
                    AND strftime('%Y-%m-%dT%H:%M:%SZ', {col}) IS NOT NULL"
            ),
            [],
        );
    }

    feed_state_triggers(conn, pap)?;
    Ok(())
}

/// `HASHTAG_TAGS_VERSION` uit `src/services/hashtag-backfill.js`.
pub const HASHTAG_TAGS_VERSION: i64 = 1;

/// `migrateHashtagTags()` uit `src/services/hashtag-backfill.js`: zet hashtags
/// uit bestaande posttekst ook in `posts.tags` (idempotent via `app_settings`).
pub fn migrate_hashtag_tags(conn: &Connection) -> usize {
    const KEY: &str = "hashtag_tags_version";
    let cur = conn
        .query_row("SELECT value FROM app_settings WHERE key = ?1", [KEY], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    if cur >= HASHTAG_TAGS_VERSION {
        return 0;
    }
    let rows: Vec<(String, Option<String>, String)> = conn
        .prepare("SELECT id, tags, content FROM posts WHERE content LIKE '%#%'")
        .ok()
        .and_then(|mut st| {
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .ok()
                .map(|it| it.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();
    let mut updated = 0usize;
    let Ok(tx) = conn.unchecked_transaction() else { return 0 };
    for (id, tags_raw, content) in rows {
        let mut list: Vec<String> = klonkt_text::normalize_tags(tags_raw.as_deref())
            .into_iter()
            .map(|v| crate::js::to_js_string(&v))
            .filter(|s| !klonkt_text::tag_key(&serde_json::Value::String(s.clone())).is_empty())
            .collect();
        let mut seen: std::collections::HashSet<String> = list
            .iter()
            .map(|s| klonkt_text::tag_key(&serde_json::Value::String(s.clone())))
            .collect();
        let mut added = false;
        for h in klonkt_text::hashtags_in(&crate::html_sanitize::to_plain_text(&content)) {
            let k = klonkt_text::tag_key(&serde_json::Value::String(h.clone()));
            if !k.is_empty() && seen.insert(k) {
                list.push(h);
                added = true;
            }
        }
        if added {
            let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
            let _ = tx.execute("UPDATE posts SET tags = ?1 WHERE id = ?2", rusqlite::params![json, id]);
            updated += 1;
        }
    }
    let _ = tx.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![KEY, HASHTAG_TAGS_VERSION.to_string()],
    );
    let _ = tx.commit();
    updated
}

fn default_site_title(public_base_url: Option<&str>) -> String {
    if let Some(base) = public_base_url
        && let Ok(u) = Url::parse(base)
        && let Some(host) = u.host_str()
    {
        let h = host.strip_prefix("www.").unwrap_or(host);
        if let Some(label) = h.split('.').next().filter(|s| !s.is_empty()) {
            let mut chars = label.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_uppercase(), chars.as_str());
            }
        }
    }
    "Mijn site".to_owned()
}

/// `ensurePrimarySite()` uit `src/services/ensurePrimarySite.js`: maakt bij een
/// admin zonder sites idempotent een primaire site `'main'` aan.
pub fn ensure_primary_site(conn: &Connection, public_base_url: Option<&str>) -> Option<(String, String)> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM sites", [], |r| r.get(0)).ok()?;
    if count > 0 {
        return None;
    }
    let owner: String = conn
        .query_row("SELECT id FROM users WHERE role IN ('god','admin') ORDER BY created_at LIMIT 1", [], |r| r.get(0))
        .optional()
        .ok()??;
    let site_id = crate::random::uuid_v4();
    let slug = "main".to_owned();
    let title = default_site_title(public_base_url);
    conn.execute(
        "INSERT INTO sites (
            id, slug, title, description, tagline, owner_id,
            language, palette, accent, profile_photo,
            is_public, robots_index, require_login_to_comment, enable_audio_player,
            feed_view_default, is_primary
         ) VALUES (?1, ?2, ?3, '', '', ?4, 'en', 'klonkt', '#e8b04b', NULL, 1, 1, 1, 1, 'grid', 1)",
        rusqlite::params![site_id, slug, title, owner],
    )
    .ok()?;
    let _ = conn.execute(
        "INSERT INTO site_members (site_id, user_id, role) VALUES (?1, ?2, 'admin')",
        rusqlite::params![site_id, owner],
    );
    Some((site_id, slug))
}
