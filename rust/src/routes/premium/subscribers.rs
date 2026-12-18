//! De inschrijvingen op de nieuwsbrief per site, uit
//! services/SubscriberService.js. Ook de download voor een e-mailadres en
//! "hou me op de hoogte" van de agenda schrijven hier in.
//!
//! Met SMTP is het een dubbele opt-in: `pending` tot de bevestigingslink,
//! dan `confirmed`. Zonder SMTP meteen `confirmed`. Elke inschrijving heeft
//! één token, voor de bevestigingslink en voor de afmeldlink.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::{js, random};

/// Wat `addSubscriber` teruggaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// `{ ok: true, status, token }`: `pending` (de bevestiging moet nog per
    /// mail) of `confirmed`.
    Ok { status: &'static str, token: String },
    /// `{ ok: false, error }`: `no_site` of `invalid_email`.
    Failed(&'static str),
}

/// `isValidEmail(email)`: `^[^\s@]+@[^\s@]+\.[^\s@]+$` op de getrimde tekst,
/// en niet langer dan 254 (in UTF-16, zoals JavaScript telt). `\s` is de
/// witruimte van JavaScript.
pub fn is_valid_email(email: &str) -> bool {
    if js::utf16_len(email) > 254 {
        return false;
    }
    let e = js::trim(email);
    if e.chars().any(js::is_js_whitespace) {
        return false;
    }
    let mut parts = e.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    !local.is_empty() && domain.char_indices().any(|(i, c)| c == '.' && i > 0 && i + 1 < domain.len())
}

/// `newToken()`: 24 willekeurige bytes in hex.
fn new_token() -> String {
    random::hex::<24>()
}

/// `addSubscriber(siteId, email, source, { doubleOptin })`: een nieuwe
/// inschrijving, of een bestaande opnieuw (een afgemelde of nog niet
/// bevestigde krijgt een verse token). Een bevestigde blijft zoals hij is.
pub fn add(conn: &Connection, site_id: &Value, email: &str, source: &str, double_optin: bool) -> rusqlite::Result<Added> {
    let email = js::trim(email).to_lowercase();
    if !crate::ap::is_truthy(site_id) {
        return Ok(Added::Failed("no_site"));
    }
    if !is_valid_email(&email) {
        return Ok(Added::Failed("invalid_email"));
    }
    let site = crate::db::bind_js(site_id).unwrap_or(rusqlite::types::Value::Null);
    let existing = conn
        .query_row(
            "SELECT id, status, token FROM subscribers WHERE site_id = ? AND email = ?",
            params![site, email],
            |r| Ok((r.get::<_, rusqlite::types::Value>(0)?, r.get::<_, rusqlite::types::Value>(1)?, r.get::<_, rusqlite::types::Value>(2)?)),
        )
        .optional()?;
    let status = if double_optin { "pending" } else { "confirmed" };
    if let Some((id, current, token)) = existing {
        // Al bevestigd: niets te doen, en geen tweede mail.
        if current == rusqlite::types::Value::Text("confirmed".into()) {
            let token = crate::ap::music::sql_json(&token);
            return Ok(Added::Ok { status: "confirmed", token: js::to_js_string(&token) });
        }
        let token = new_token();
        conn.execute(
            "UPDATE subscribers SET status = ?, token = ?, source = ?, confirmed_at = CASE WHEN ? = 'confirmed' THEN CURRENT_TIMESTAMP ELSE NULL END WHERE id = ?",
            params![status, token, source, status, id],
        )?;
        return Ok(Added::Ok { status, token });
    }
    let token = new_token();
    conn.execute(
        "INSERT INTO subscribers (id, site_id, email, status, source, token, confirmed_at) VALUES (?,?,?,?,?,?, CASE WHEN ? = 'confirmed' THEN CURRENT_TIMESTAMP ELSE NULL END)",
        params![random::uuid_v4(), site, email, status, source, token, status],
    )?;
    Ok(Added::Ok { status, token })
}

/// De inschrijving bij een token.
fn by_token(conn: &Connection, token: &str) -> rusqlite::Result<Option<rusqlite::types::Value>> {
    if token.is_empty() {
        return Ok(None);
    }
    conn.query_row("SELECT id FROM subscribers WHERE token = ?", [token], |r| r.get(0)).optional()
}

/// `confirm(token)`: de bevestigingslink.
pub fn confirm(conn: &Connection, token: &str) -> rusqlite::Result<bool> {
    let Some(id) = by_token(conn, token)? else { return Ok(false) };
    conn.execute("UPDATE subscribers SET status = 'confirmed', confirmed_at = CURRENT_TIMESTAMP WHERE id = ?", [id])?;
    Ok(true)
}

/// `unsubscribe(token)`: de afmeldlink.
pub fn unsubscribe(conn: &Connection, token: &str) -> rusqlite::Result<bool> {
    let Some(id) = by_token(conn, token)? else { return Ok(false) };
    conn.execute("UPDATE subscribers SET status = 'unsub' WHERE id = ?", [id])?;
    Ok(true)
}

/// `confirmedFor(siteId, source)` uit `services/SubscriberService.js`.
pub fn confirmed_for(conn: &Connection, site_id: &str, source: Option<&str>) -> rusqlite::Result<Vec<(String, String)>> {
    if let Some(src) = source {
        let mut st = conn.prepare("SELECT email, token FROM subscribers WHERE site_id = ? AND status = 'confirmed' AND source = ?")?;
        let rows = st.query_map(params![site_id, src], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    } else {
        let mut st = conn.prepare("SELECT email, token FROM subscribers WHERE site_id = ? AND status = 'confirmed'")?;
        let rows = st.query_map([site_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }
}

/// `counts(siteId)` uit `services/SubscriberService.js`.
pub fn counts(conn: &Connection, site_id: &str) -> rusqlite::Result<Value> {
    let c = |status: &str| -> rusqlite::Result<i64> {
        conn.query_row("SELECT COUNT(*) FROM subscribers WHERE site_id = ? AND status = ?", params![site_id, status], |r| r.get(0))
    };
    Ok(serde_json::json!({
        "confirmed": c("confirmed")?,
        "pending": c("pending")?,
        "unsub": c("unsub")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_adres_zoals_de_regex_van_node_het_las() {
        for ok in ["a@b.nl", " a@b.nl ", "a.b@c.d.e", "x@-.-", "ü@ü.ü"] {
            assert!(is_valid_email(ok), "{ok}");
        }
        for bad in ["", "a", "a@b", "@b.nl", "a@.nl", "a@b.", "a@b@c.nl", "a b@c.nl", "a@b\u{a0}c.nl", "a@b\u{feff}.nl"] {
            assert!(!is_valid_email(bad), "{bad}");
        }
        // NEL (U+0085) is in JavaScript geen witruimte.
        assert!(is_valid_email("a\u{85}@b.nl"));
        assert!(!is_valid_email(&format!("{}@b.nl", "a".repeat(250))));
    }
}
