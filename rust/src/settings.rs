//! `app_settings`, uit services/SettingsService.js: wat de beheerder instelt.
//!
//! Node las de tabel één keer in een cache; Rust leest per verzoek (zie
//! "Bewuste verschillen" in docs/rust-rewrite.md).

use rusqlite::{Connection, OptionalExtension};

/// `getSetting(key, def)`: de waarde, of `def` als er geen rij is. Een rij met
/// NULL gaf in Node `null` (en dus geen standaard); hier wordt dat een lege
/// tekst, wat voor elke plek die het leest op hetzelfde neerkomt.
pub fn get(conn: &Connection, key: &str, def: &str) -> rusqlite::Result<String> {
    let row: Option<Option<String>> = conn
        .query_row("SELECT value FROM app_settings WHERE key = ?", [key], |r| r.get(0))
        .optional()?;
    Ok(match row {
        Some(v) => v.unwrap_or_default(),
        None => def.to_owned(),
    })
}

/// `setSetting(key, value)`.
pub fn set(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?, ?, CURRENT_TIMESTAMP)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        [key, value],
    )?;
    Ok(())
}
