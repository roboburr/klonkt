//! De paginateller van services/StatsService.js: statistiek zonder cookies.
//!
//! Per dag en site het aantal pageviews (`stat_daily`) en unieke bezoekers
//! (`stat_visitor_day`). Een bezoeker is een sha256 van een dagelijks zout, IP
//! en user agent: het zout wisselt elke dag, dus niemand is over dagen heen te
//! volgen, en het IP wordt nooit opgeslagen.
//!
//! Node hield het zout ook in het geheugen; hier staat het alleen in
//! `app_settings`, wat op hetzelfde neerkomt.

use std::sync::LazyLock;

use regex::Regex;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::render::PageRequest;
use crate::settings;

/// Bots, crawlers, linkvoorbeelden en scripts tellen niet mee.
static BOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)bot|crawl|spider|slurp|mediapartners|bingpreview|facebookexternalhit|whatsapp|telegram|discord|twitter|linkedin|embedly|pinterest|redditbot|applebot|petalbot|yandex|baidu|duckduckbot|semrush|ahrefs|mj12|dotbot|uptimerobot|pingdom|statuscake|headless|lighthouse|gptbot|claude|ccbot|perplexity|bytespider|amazonbot|googleother|google-read-aloud|python-requests|scrapy|curl|wget|axios|node-fetch|go-http|java/|okhttp|libwww|httpclient|mastodon|pleroma|akkoma|misskey|calckey|firefish|friendica|hubzilla|lemmy|pixelfed|peertube|gotosocial|honk|http\.rb|activitypub|klonkt",
    )
    .unwrap()
});
static AP_ACCEPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)application/(activity|ld)\+json").unwrap());
static V4_PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,3}(\.\d{1,3}){3}:\d+$").unwrap());

/// Vandaag als `YYYY-MM-DD`, in UTC.
fn today() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%d").to_string()
}

/// Het zout van vandaag: hetzelfde na een herstart op dezelfde dag.
fn daily_salt(conn: &Connection) -> rusqlite::Result<String> {
    let d = today();
    let stored = settings::get(conn, "stat_salt", "")?;
    if !stored.is_empty() && settings::get(conn, "stat_salt_day", "")? == d {
        return Ok(stored);
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("het besturingssysteem geeft geen toeval");
    let fresh: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    settings::set(conn, "stat_salt", &fresh)?;
    settings::set(conn, "stat_salt_day", &d)?;
    Ok(fresh)
}

fn user_agent(req: &PageRequest) -> String {
    req.header("user-agent").unwrap_or_default()
}

fn visitor_hash(conn: &Connection, ip: &str, req: &PageRequest) -> rusqlite::Result<String> {
    let digest = Sha256::digest(format!("{}|{ip}|{}", daily_salt(conn)?, user_agent(req)).as_bytes());
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect::<String>()[..32].to_owned())
}

/// De eigenaar en de beheerders tellen niet mee.
fn is_operator(req: &PageRequest) -> bool {
    matches!(req.user.as_ref().and_then(|u| u.get("role")).and_then(|r| r.as_str()), Some("god" | "admin"))
}

/// Een lege user agent, een ondertekend verzoek of een vraag om ActivityPub is
/// een server, geen lezer.
fn is_bot(req: &PageRequest) -> bool {
    let ua = user_agent(req);
    if ua.is_empty() || req.headers.contains_key("signature") {
        return true;
    }
    if AP_ACCEPT.is_match(&req.header("accept").unwrap_or_default()) {
        return true;
    }
    BOT.is_match(&ua)
}

/// `clientIp(req)`: zonder IPv4-in-IPv6-voorvoegsel en zonder poort.
fn client_ip(ip: &str) -> String {
    let ip = ip.strip_prefix("::ffff:").unwrap_or(ip);
    if V4_PORT.is_match(ip) { ip.split(':').next().unwrap_or_default().to_owned() } else { ip.to_owned() }
}

/// De adressen die de beheerder van de telling uitsloot.
fn is_excluded_ip(conn: &Connection, ip: &str) -> bool {
    let ip = client_ip(ip);
    !ip.is_empty()
        && settings::get(conn, "stats_exclude_ips", "")
            .is_ok_and(|list| list.split(',').map(crate::js::trim).any(|x| !x.is_empty() && x == ip))
}

/// De bron van buiten uit de Referer: alleen een geldige URL van een andere
/// host telt.
fn record_referrer(conn: &Connection, site_id: &str, req: &PageRequest) -> rusqlite::Result<()> {
    let Some(r) = req.header("referer").or_else(|| req.header("referrer")).filter(|r| !r.is_empty()) else { return Ok(()) };
    let Ok(url) = url::Url::parse(&r) else { return Ok(()) };
    let host = crate::http::request::url_host(&url);
    let host = host.strip_prefix("www.").unwrap_or(&host).to_lowercase();
    if host.is_empty() {
        return Ok(());
    }
    let own = req.header("host").unwrap_or_default();
    let own = own.strip_prefix("www.").unwrap_or(&own).to_lowercase();
    if host == own {
        return Ok(());
    }
    let short: String = crate::js::slice_utf16(&host, 120).to_owned();
    conn.execute(
        "INSERT INTO stat_referrer (site_id, host, count) VALUES (?, ?, 1)
         ON CONFLICT(site_id, host) DO UPDATE SET count = count + 1",
        [site_id, &short],
    )?;
    Ok(())
}

/// `recordPageview(siteId, req)`. Statistiek breekt nooit een verzoek: een
/// fout wordt gelogd en verder niets.
pub fn record_pageview(conn: &Connection, cfg: &crate::config::Config, site_id: &str, req: &PageRequest) {
    let ip = crate::http::request::request_ip(cfg, &req.headers, req.peer);
    if site_id.is_empty() || is_operator(req) || is_bot(req) || is_excluded_ip(conn, &ip) {
        return;
    }
    let run = || -> rusqlite::Result<()> {
        let d = today();
        conn.execute(
            "INSERT INTO stat_daily (site_id, day, pageviews) VALUES (?, ?, 1)
             ON CONFLICT(site_id, day) DO UPDATE SET pageviews = pageviews + 1",
            [site_id, &d],
        )?;
        let hash = visitor_hash(conn, &ip, req)?;
        conn.execute("INSERT OR IGNORE INTO stat_visitor_day (site_id, day, visitor_hash) VALUES (?, ?, ?)", [site_id, &d, &hash])?;
        record_referrer(conn, site_id, req)
    };
    if let Err(e) = run() {
        tracing::warn!("statistiek: {e}");
    }
}

/// `recordPostView(post, req)`: de teller van de post, en een pageview van
/// zijn site.
pub fn record_post_view(conn: &Connection, cfg: &crate::config::Config, post: &serde_json::Value, req: &PageRequest) {
    let ip = crate::http::request::request_ip(cfg, &req.headers, req.peer);
    let Some(id) = post.get("id").filter(|i| crate::ap::is_truthy(i)) else { return };
    if is_operator(req) || is_bot(req) || is_excluded_ip(conn, &ip) {
        return;
    }
    let id = crate::db::bind_js(id).unwrap_or(rusqlite::types::Value::Null);
    if let Err(e) = conn.execute("UPDATE posts SET view_count = COALESCE(view_count, 0) + 1 WHERE id = ?", [id]) {
        tracing::warn!("statistiek: {e}");
        return;
    }
    let site_id = post.get("site_id").filter(|s| crate::ap::is_truthy(s)).map(crate::js::to_js_string).unwrap_or_default();
    record_pageview(conn, cfg, &site_id, req);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn het_adres_van_de_bezoeker() {
        assert_eq!(client_ip("::ffff:10.0.0.1"), "10.0.0.1");
        assert_eq!(client_ip("10.0.0.1:443"), "10.0.0.1");
        assert_eq!(client_ip("::1"), "::1");
    }
}
