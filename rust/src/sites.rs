//! Sites, instellingen en de PAP-zichtbaarheid: de queries die de eerste routes
//! nodig hebben, letterlijk uit de Node-code.

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, params};

use crate::row::JsRow;

/// `papSiteVisible(slugColumn)` uit services/PapAccounts.js: in PAP verdwijnt een
/// site waarvan de eigenaar geschorst is. Buiten PAP is elke site zichtbaar.
pub fn pap_site_visible(pap: bool, slug_column: &str) -> String {
    if pap {
        format!(
            "NOT EXISTS (SELECT 1 FROM sites pap_site JOIN users pap_user ON pap_user.id = pap_site.owner_id
    WHERE pap_site.slug = {slug_column} AND pap_user.pap_suspended_at IS NOT NULL)"
        )
    } else {
        "1".into()
    }
}

/// `localActorSlug(uri)` uit services/PapAccounts.js: de slug achter een
/// actor-uri van deze server (`<PUBLIC_BASE_URL>/ap/users/<slug>`), alleen als
/// die uri precies zo gecodeerd is als wij hem zouden schrijven.
pub fn local_actor_slug(public_base_url: Option<&str>, uri: &str) -> Option<String> {
    let base = public_base_url.unwrap_or("").trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let path = uri.strip_prefix(&format!("{base}/ap/users/"))?;
    let slug = crate::js::decode_uri_component(path)?;
    (!slug.is_empty() && crate::js::encode_uri_component(&slug) == path).then_some(slug)
}

/// `papNoteSuspended(id)`: in PAP is een note weg als de eigenaar van zijn site
/// geschorst is, of het nu een post is of een van onze verzonden antwoorden.
pub fn pap_note_suspended(conn: &Connection, pap: bool, id: &str) -> rusqlite::Result<bool> {
    if !pap || id.is_empty() {
        return Ok(false);
    }
    Ok(conn
        .query_row(
            "SELECT 1 FROM sites s JOIN users u ON u.id = s.owner_id
    WHERE u.pap_suspended_at IS NOT NULL AND (
      s.id = (SELECT site_id FROM posts WHERE id = ?) OR s.slug = (SELECT site_slug FROM ap_outbox WHERE id = ?)
    ) LIMIT 1",
            params![id, id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// `papSiteSuspended(slug)`: in PAP is de site van een geschorste eigenaar weg.
pub fn pap_site_suspended(conn: &Connection, pap: bool, slug: &str) -> rusqlite::Result<bool> {
    if !pap || slug.is_empty() {
        return Ok(false);
    }
    let visible: i64 = conn.query_row(&format!("SELECT {} AS visible", pap_site_visible(pap, "?")), params![slug], |r| r.get(0))?;
    Ok(visible == 0)
}

/// `papActorVisible(uriColumn)`: dezelfde zichtbaarheid voor een actor-uri.
pub fn pap_actor_visible(pap: bool, uri_column: &str) -> String {
    pap_site_visible(pap, &format!("pap_local_actor_slug({uri_column})"))
}

/// `getPrimarySite()` uit middleware/site.js, alleen de slug: de site met
/// `is_primary`, en anders de oudste.
pub fn primary_slug(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let flagged = conn
        .query_row("SELECT slug FROM sites WHERE is_primary = 1 LIMIT 1", [], |r| r.get(0))
        .optional()?;
    match flagged {
        Some(slug) => Ok(Some(slug)),
        None => conn
            .query_row("SELECT slug FROM sites ORDER BY created_at ASC LIMIT 1", [], |r| r.get(0))
            .optional(),
    }
}

/// Een openbare site zoals de federatie hem ziet.
#[derive(Clone, Debug)]
pub struct PublicSite {
    pub slug: String,
    /// `sites.identity_proofs`, als het tekst is.
    pub identity_proofs: Option<String>,
}

fn public_site_fields(r: &rusqlite::Row<'_>) -> rusqlite::Result<PublicSite> {
    let identity_proofs = match r.get_ref(1)? {
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        _ => None,
    };
    Ok(PublicSite { slug: r.get(0)?, identity_proofs })
}

/// `publicSite(slug)` uit routes/activitypub.js.
pub fn public_site(conn: &Connection, pap: bool, slug: &str) -> rusqlite::Result<Option<PublicSite>> {
    let sql = format!(
        "SELECT slug, identity_proofs FROM sites s WHERE slug = ? AND (is_public IS NULL OR is_public = 1) AND {}",
        pap_site_visible(pap, "s.slug")
    );
    conn.query_row(&sql, params![slug], public_site_fields).optional()
}

/// `publicSite(slug)` als hele rij (`SELECT *`), voor wie meer nodig heeft dan
/// de slug: de actor en de collecties.
pub fn public_site_row(conn: &Connection, pap: bool, slug: &str) -> rusqlite::Result<Option<JsRow>> {
    let sql = format!(
        "SELECT * FROM sites s WHERE slug = ? AND (is_public IS NULL OR is_public = 1) AND {}",
        pap_site_visible(pap, "s.slug")
    );
    conn.query_row(&sql, params![slug], JsRow::from_row).optional()
}

/// De openbare sites waarvan `identity_proofs` deze did noemt, op slug. De LIKE
/// voorselecteert alleen; de route loopt elke verklaring daarna echt na.
pub fn public_sites_mentioning(conn: &Connection, pap: bool, did: &str) -> rusqlite::Result<Vec<PublicSite>> {
    let sql = format!(
        "SELECT slug, identity_proofs FROM sites s WHERE identity_proofs LIKE ? AND (is_public IS NULL OR is_public = 1)
      AND {} ORDER BY slug",
        pap_site_visible(pap, "s.slug")
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![format!("%{did}%")], public_site_fields)?;
    rows.collect()
}

/// `apEnabled()` uit services/SettingsService.js: federatie staat aan tenzij
/// `app_settings.ap_enabled` de tekst '0' is.
///
/// Node bewaarde de instellingen in een cache die alleen zijn eigen
/// `setSetting` bijwerkte; hier wordt per verzoek gelezen. Dat kost één
/// primaire-sleutel-lookup en ziet een wijziging door een ander proces meteen.
pub fn ap_enabled(conn: &Connection) -> rusqlite::Result<bool> {
    let disabled = conn
        .query_row("SELECT value FROM app_settings WHERE key = 'ap_enabled'", [], |r| {
            Ok(matches!(r.get_ref(0)?, ValueRef::Text(b"0")))
        })
        .optional()?;
    Ok(!disabled.unwrap_or(false))
}

/// `enrollmentEnabled()` uit services/PapAccounts.js: in PAP kan men zich
/// aanmelden zodra er een beheerder is, tenzij PAP_ENROLLMENT=off.
pub fn enrollment_enabled(conn: &Connection, pap: bool, pap_enrollment: bool) -> rusqlite::Result<bool> {
    if !pap || !pap_enrollment {
        return Ok(false);
    }
    Ok(conn
        .query_row("SELECT 1 FROM users WHERE role = 'god' LIMIT 1", [], |_| Ok(()))
        .optional()?
        .is_some())
}
