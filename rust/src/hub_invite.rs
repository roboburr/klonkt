//! `[Add to HUB]` uitnodigingen (`src/services/hub-invite.js`).

use rusqlite::{Connection, OptionalExtension, params};
use url::Url;

const GELDIG_MS: i64 = 24 * 3600 * 1000;

pub fn hub_url(cfg: &crate::config::Config) -> String {
    let u = cfg.hub_url.trim().trim_end_matches('/');
    if u.is_empty() { "https://hub.klonkt.com".into() } else { u.to_owned() }
}

fn host_of(uri: &str) -> String {
    Url::parse(uri)
        .ok()
        .map(|u| {
            let h = u.host_str().unwrap_or("").to_ascii_lowercase();
            match u.port() {
                Some(p) => format!("{h}:{p}"),
                None => h,
            }
        })
        .unwrap_or_default()
}

pub fn is_hub_actor(cfg: &crate::config::Config, uri: &str) -> bool {
    !uri.is_empty() && host_of(uri) == host_of(&hub_url(cfg))
}

pub fn invite(conn: &Connection, site_id: &str) {
    let until = jiff::Timestamp::now().as_millisecond() + GELDIG_MS;
    let _ = conn.execute("UPDATE sites SET hub_invite_until = ? WHERE id = ?", params![until, site_id]);
}

pub fn clear_invite(conn: &Connection, site_id: &str) {
    let _ = conn.execute("UPDATE sites SET hub_invite_until = NULL WHERE id = ?", [site_id]);
}

pub fn invite_expires_at(conn: &Connection, slug: &str) -> i64 {
    let now = jiff::Timestamp::now().as_millisecond();
    conn.query_row("SELECT hub_invite_until FROM sites WHERE slug = ?", [slug], |r| r.get::<_, Option<i64>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
        .filter(|&t| t > now)
        .unwrap_or(0)
}

pub fn is_invited(conn: &Connection, cfg: &crate::config::Config, slug: &str, actor_uri: &str) -> bool {
    is_hub_actor(cfg, actor_uri) && invite_expires_at(conn, slug) > 0
}

pub fn on_hub(conn: &Connection, cfg: &crate::config::Config, slug: &str) -> bool {
    let Ok(mut stmt) = conn.prepare("SELECT actor_uri FROM ap_followers WHERE slug = ?") else { return false };
    let Ok(rows) = stmt.query_map([slug], |r| r.get::<_, String>(0)) else { return false };
    rows.filter_map(Result::ok).any(|uri| is_hub_actor(cfg, &uri))
}
