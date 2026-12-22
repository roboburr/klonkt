//! Achtergrondtaken (`src/server.js`, stap 7):
//! - `start_scheduler` (`Scheduler.js`): gepubliceerde/ingeplande posts + verlopen peilingen (elke 60s)
//! - `start_delivery_worker` (`ap-delivery.js`): `process_delivery_queue`
//! - `start_door_worker` (`door-watch.js`): deuren volgen en navragen (na 30s, daarna elk kwartier)
//! - `start_wake_watch` (`wake.js`): wakker worden na >30 min afwezigheid (Update + outbox-inhalen)
//! - `start_departures` (`PapDeparture.js`): opgeheven PAP-accounts opschonen (na 10s, daarna elk uur)

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use crate::ap::cards::backfill_from_outbox;
use crate::ap::delivery::process_delivery_queue;
use crate::ap::guardianship::{door_watch_reconcile, door_watch_refresh};
use crate::ap::publish::{deliver_actor_update, deliver_create, deliver_update};
use crate::app::AppState;
use crate::html_sanitize::to_plain_text;
use crate::js;
use crate::pap_departure::{delete_account, remove_files};
use crate::settings;
use crate::sites;

pub const AWAY_MS: i64 = 30 * 60 * 1000;
const TICK_SECS: u64 = 60;
const DOOR_INITIAL_SECS: u64 = 30;
const DOOR_INTERVAL_SECS: u64 = 15 * 60;
const DEPARTURES_INITIAL_SECS: u64 = 10;
const DEPARTURES_INTERVAL_SECS: u64 = 60 * 60;
const DELIVERY_INTERVAL_SECS: u64 = 30;
const CATCHUP_MAX_ACCOUNTS: usize = 200;
const CATCHUP_PER_ACCOUNT: usize = 40;
const CATCHUP_GAP_MS: u64 = 300;
const ALIVE_KEY: &str = "last_alive_at";

static WAKING: AtomicBool = AtomicBool::new(false);

fn configured_base(state: &AppState) -> String {
    state
        .cfg
        .public_base_url
        .as_deref()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_owned()
}

/// Pure helper uit `wake.js`: is `now - last_alive >= AWAY_MS`?
pub fn absence(last_alive_ms: Option<i64>, now_ms: i64) -> Option<i64> {
    let last = last_alive_ms.filter(|&v| v > 0)?;
    (now_ms - last >= AWAY_MS).then_some(last)
}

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

/// `closeExpiredPolls()` uit `src/services/Scheduler.js`.
/// Markeert verlopen peilingen als `closed: true` en retourneert `(post_id, site_slug)` voor `Update(Question)`.
pub fn close_expired_polls(conn: &Connection) -> Vec<(String, String)> {
    let Ok(mut st) = conn.prepare(
        "SELECT p.id, p.poll_json, s.slug
           FROM posts p
           LEFT JOIN sites s ON s.id = p.site_id
          WHERE p.poll_json IS NOT NULL
            AND p.status = 'published'
            AND json_extract(p.poll_json, '$.endTime') IS NOT NULL
            AND IFNULL(json_extract(p.poll_json, '$.closed'), 0) = 0
            AND datetime(json_extract(p.poll_json, '$.endTime')) <= datetime('now')",
    ) else {
        return Vec::new();
    };
    let due: Vec<(String, String, Option<String>)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (id, raw_poll, slug) in due {
        let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw_poll) else { continue };
        let Some(obj) = val.as_object_mut() else { continue };
        obj.insert("closed".into(), serde_json::Value::Bool(true));
        let updated = js::stringify(&val);
        let _ = conn.execute("UPDATE posts SET poll_json = ? WHERE id = ?", params![updated, id]);
        if let Some(sl) = slug.filter(|s| !s.is_empty()) {
            out.push((id, sl));
        }
    }
    out
}

async fn scheduler_tick(state: &AppState) {
    let base = configured_base(state);
    let Ok((published, closed)) = state
        .db
        .run(|conn| Ok((flip_scheduled_posts(conn), close_expired_polls(conn))))
        .await
    else {
        return;
    };
    if base.is_empty() {
        return;
    }
    for (post_id, slug) in published {
        let st = state.clone();
        let b = base.clone();
        tokio::spawn(async move { deliver_create(&st, &b, &slug, &post_id).await });
    }
    for (post_id, slug) in closed {
        let st = state.clone();
        let b = base.clone();
        tokio::spawn(async move { deliver_update(&st, &b, &slug, &post_id).await });
    }
}

async fn run_wake(state: &AppState, since_ms: i64, now_ms: i64) {
    if WAKING.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    let res = async {
        let base = configured_base(state);
        if base.is_empty() {
            return;
        }
        let Ok(Some((ap_on, site_slugs))) = state
            .db
            .run(|conn| {
                let on = sites::ap_enabled(conn)?;
                if !on {
                    return Ok(None);
                }
                let slugs: Vec<String> = conn
                    .prepare("SELECT slug FROM sites")?
                    .query_map([], |r| r.get(0))?
                    .filter_map(Result::ok)
                    .collect();
                Ok(Some((on, slugs)))
            })
            .await
        else {
            return;
        };
        if !ap_on {
            return;
        }
        for slug in &site_slugs {
            deliver_actor_update(state, &base, slug).await;
        }
        let mut fetched = 0usize;
        for slug in &site_slugs {
            let sl_c = slug.clone();
            let accounts: Vec<String> = state
                .db
                .run(move |conn| {
                    Ok(conn
                        .prepare("SELECT actor_uri FROM ap_following WHERE slug = ? AND status = 'accepted' ORDER BY id LIMIT ?")?
                        .query_map(params![sl_c, CATCHUP_MAX_ACCOUNTS as i64], |r| r.get(0))?
                        .filter_map(Result::ok)
                        .collect())
                })
                .await
                .unwrap_or_default();
            for actor_uri in accounts {
                backfill_from_outbox(state, &base, slug, &actor_uri, CATCHUP_PER_ACCOUNT).await;
                fetched += 1;
                tokio::time::sleep(Duration::from_millis(CATCHUP_GAP_MS)).await;
            }
        }
        let mins = (now_ms - since_ms) / 60_000;
        tracing::info!("[wake] back after {mins} min: Update from {} site(s), caught up {fetched} account(s)", site_slugs.len());
    }
    .await;
    let _ = res;
    WAKING.store(false, Ordering::SeqCst);
}

fn read_and_update_alive(conn: &Connection, now_ms: i64) -> Option<i64> {
    let prev = settings::get(conn, ALIVE_KEY, "")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|&v| v > 0);
    let _ = settings::set(conn, ALIVE_KEY, &now_ms.to_string());
    prev
}

/// `processDepartures()` uit `src/services/PapDeparture.js`.
pub async fn process_departures(state: &AppState, now_ms: i64) {
    let base = configured_base(state);
    let Some(now_iso) = jiff::Timestamp::from_millisecond(now_ms).ok().and_then(js::iso) else { return };
    let now_iso_c = now_iso.clone();
    let Ok((due_users, pending_files)) = state
        .db
        .run(move |conn| {
            let due: Vec<String> = conn
                .prepare("SELECT id FROM users WHERE pap_closing_at IS NOT NULL AND pap_delete_at <= ?")?
                .query_map([&now_iso_c], |r| r.get(0))?
                .filter_map(Result::ok)
                .collect();
            let files: Vec<String> = conn
                .prepare("SELECT slug FROM pap_departed WHERE files IS NOT NULL")?
                .query_map([], |r| r.get(0))?
                .filter_map(Result::ok)
                .collect();
            Ok((due, files))
        })
        .await
    else {
        return;
    };
    if !base.is_empty() {
        for uid in due_users {
            if let Err(e) = delete_account(state, &base, &uid).await {
                tracing::error!("[PAP] opheffen mislukt voor {uid}: {e}");
            }
        }
    }
    for slug in pending_files {
        remove_files(state, &slug).await;
    }
    let _ = state
        .db
        .run(move |conn| {
            conn.execute(
                "DELETE FROM ap_keys
                  WHERE slug IN (SELECT slug FROM pap_departed WHERE datetime(deleted_at) < datetime(?, '-2 days'))
                    AND NOT EXISTS (SELECT 1 FROM ap_delivery d WHERE d.slug = ap_keys.slug)",
                [&now_iso],
            )?;
            Ok(())
        })
        .await;
}

/// Start alle achtergrondtaken zoals `src/server.js` dat doet.
pub fn start_all(state: AppState) {
    // Eigen video-uploads worden buiten het verzoek, één voor één, verwerkt.
    {
        let cfg = state.cfg.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(30));
            iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                iv.tick().await;
                crate::video_transcode::process_one(&cfg).await;
            }
        });
    }
    // 1. PAP departures (alleen in PAP-modus).
    if state.cfg.pap {
        let st = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(DEPARTURES_INITIAL_SECS)).await;
            let mut iv = tokio::time::interval(Duration::from_secs(DEPARTURES_INTERVAL_SECS));
            loop {
                iv.tick().await;
                process_departures(&st, jiff::Timestamp::now().as_millisecond()).await;
            }
        });
    } else {
        // 2. Scheduler voor ingeplande posts en verlopen peilingen.
        let st = state.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(TICK_SECS));
            loop {
                iv.tick().await;
                scheduler_tick(&st).await;
            }
        });
    }

    // 3. Uitgaande bezorgwachtrij met backoff.
    {
        let st = state.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_secs(DELIVERY_INTERVAL_SECS));
            loop {
                iv.tick().await;
                process_delivery_queue(&st).await;
            }
        });
    }

    // 4. Door-watch (volgt open deuren en vraagt ze na herstart na).
    {
        let base = configured_base(&state);
        if !base.is_empty() {
            let st = state.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(DOOR_INITIAL_SECS)).await;
                let mut first = true;
                let mut iv = tokio::time::interval(Duration::from_secs(DOOR_INTERVAL_SECS));
                loop {
                    iv.tick().await;
                    let slugs: Vec<String> = st
                        .db
                        .run(|conn| {
                            Ok(conn
                                .prepare("SELECT slug FROM sites WHERE follow_doors = 1")?
                                .query_map([], |r| r.get(0))?
                                .filter_map(Result::ok)
                                .collect())
                        })
                        .await
                        .unwrap_or_default();
                    for slug in slugs {
                        let _ = door_watch_reconcile(&st, &base, &slug).await;
                        if first {
                            door_watch_refresh(&st, &slug).await;
                        }
                    }
                    first = false;
                }
            });
        }
    }

    // 5. Wake-watch (aankondigen en inhalen na >30 min afwezigheid).
    {
        let st = state.clone();
        tokio::spawn(async move {
            let now = jiff::Timestamp::now().as_millisecond();
            let prev = st.db.run(move |conn| Ok(read_and_update_alive(conn, now))).await.ok().flatten();
            let mut last_tick = Some(now);
            if let Some(since) = absence(prev, now) {
                let st_w = st.clone();
                tokio::spawn(async move { run_wake(&st_w, since, now).await });
            }
            let mut iv = tokio::time::interval(Duration::from_secs(TICK_SECS));
            iv.tick().await; // eerste tick direct overslaan (al gedaan)
            loop {
                iv.tick().await;
                let now = jiff::Timestamp::now().as_millisecond();
                let gat = absence(last_tick, now);
                last_tick = Some(now);
                let _ = st.db.run(move |conn| { let _ = settings::set(conn, ALIVE_KEY, &now.to_string()); Ok(()) }).await;
                if let Some(since) = gat {
                    let st_w = st.clone();
                    tokio::spawn(async move { run_wake(&st_w, since, now).await });
                }
            }
        });
    }
}

// Voorkomt unused waarschuwing als een optie uit staat.
#[allow(dead_code)]
fn _opt_check(c: &Connection) {
    let _ = c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).optional();
}
