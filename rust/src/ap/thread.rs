//! Het gesprek onder een note: welke antwoorden in de replies-collectie staan,
//! en wie een van onze verzonden notes mag lezen. Uit ActivityPubService.js
//! (`getReplyUris`, `mayReadSentNote`, `getSentRow`).

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use super::music::sql_json;
use super::signers::may_read_sent_note;
use crate::ap::{actor_id, note_id};
use crate::row::JsRow;
use crate::{js, sites};

/// `getSentRow(id)`: de rij in `ap_outbox` achter een note-id.
pub fn sent_row(conn: &Connection, id: &str) -> rusqlite::Result<Option<JsRow>> {
    conn.query_row("SELECT * FROM ap_outbox WHERE id = ?", [id], JsRow::from_row).optional()
}

/// `mayReadSentNote(row, actorUri)` zonder ondertekende vrager: alleen wat niet
/// direct en niet friends-only is. Met een vrager (een HTTP-signature) komt
/// stap 5.
pub fn may_read_sent_note_anonymously(row: &JsRow) -> bool {
    !matches!(row.str("visibility").as_deref(), Some("direct") | Some("friends"))
}

/// `asciiOrigin(u)`: het origin in ASCII (punycode), kleine letters.
fn ascii_origin(u: &str) -> Option<String> {
    let x = url::Url::parse(u).ok()?;
    let host = match (x.host_str(), x.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        (None, _) => String::new(),
    };
    Some(format!("{}://{host}", x.scheme()).to_lowercase())
}

/// Een URI die `decodeURIComponent` niet kan lezen: in Node een URIError die de
/// lus afbrak.
struct UriError;

/// `postIdFromNoteUrl(url, base)`: het lokale post-id in een note-URL van deze
/// server, of `None`.
fn post_id_from_note_url(url: &str, base: &str) -> Result<Option<String>, UriError> {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"/ap/notes/([^/?#]+)").unwrap());
    if !base.is_empty() {
        let a = ascii_origin(url);
        if a.is_none() || a != ascii_origin(base) {
            return Ok(None);
        }
    }
    match RE.captures(url) {
        Some(c) => js::decode_uri_component(&c[1]).map(Some).ok_or(UriError),
        None => Ok(None),
    }
}

/// `localPostExists(id)`: een post van ons (ook een concept), op een site die
/// in PAP niet weg is.
fn local_post_exists(conn: &Connection, pap: bool, id: &str) -> bool {
    let visible = sites::pap_site_visible(pap, "(SELECT slug FROM sites WHERE id = p.site_id)");
    conn.query_row(&format!("SELECT 1 FROM posts p WHERE id = ?\n      AND {visible}"), [id], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// `getReplyUris(base, postId, { viewer })`: de DIRECTE antwoorden onder een note,
/// eerst die van andere servers, dan onze eigen. Wat friends-only is ziet
/// alleen de eigen schrijver of wie het mag lezen (`viewer`).
pub fn reply_uris_for(conn: &Connection, pap: bool, base: &str, post_id: &str, viewer: Option<&str>) -> Vec<Value> {
    let mut out = Vec::new();
    let _ = collect_replies(conn, pap, base, post_id, viewer, &mut out);
    // Een antwoord van een mede-gebruiker staat in allebei de tabellen (`shaer-wy1c`).
    let mut seen = std::collections::HashSet::new();
    out.retain(|v| seen.insert(v.clone()));
    out
}

pub fn reply_uris(conn: &Connection, pap: bool, base: &str, post_id: &str) -> Vec<Value> {
    reply_uris_for(conn, pap, base, post_id, None)
}

enum Stop {
    Sql,
    Uri,
}

impl From<rusqlite::Error> for Stop {
    fn from(_: rusqlite::Error) -> Self {
        Stop::Sql
    }
}

impl From<UriError> for Stop {
    fn from(_: UriError) -> Self {
        Stop::Uri
    }
}

fn collect_replies(
    conn: &Connection,
    pap: bool,
    base: &str,
    post_id: &str,
    viewer: Option<&str>,
    out: &mut Vec<Value>,
) -> Result<(), Stop> {
    let is_root = local_post_exists(conn, pap, post_id);
    let seg = |uri: &rusqlite::types::Value| -> Result<Option<String>, UriError> {
        match uri {
            rusqlite::types::Value::Text(t) if !t.is_empty() => post_id_from_note_url(t, base),
            rusqlite::types::Value::Integer(n) => post_id_from_note_url(&n.to_string(), base),
            rusqlite::types::Value::Real(f) => post_id_from_note_url(&js::number_to_string(*f), base),
            _ => Ok(None),
        }
    };
    let belongs = |uri: &rusqlite::types::Value| -> Result<bool, Stop> {
        let s = seg(uri)?;
        if is_root {
            let under_reply = match s {
                Some(s) if s != post_id => sent_row(conn, &s)?.is_some(),
                _ => false,
            };
            Ok(!under_reply)
        } else {
            Ok(s.as_deref() == Some(post_id))
        }
    };
    let arg = if is_root { post_id.to_owned() } else { format!("/ap/notes/{post_id}") };
    let incoming_where = if is_root { "post_id = ?" } else { "instr(parent_uri, ?) > 0" };
    let sent_where = if is_root { "post_id = ?" } else { "instr(in_reply_to, ?) > 0" };
    let incoming = rows(
        conn,
        &format!(
            "SELECT object_uri, parent_uri FROM ap_interactions i
      WHERE kind = 'reply' AND {incoming_where} AND object_uri != ''
        AND COALESCE(visibility, 'public') NOT IN ('direct', 'followers', 'onbekend')
        AND {}
      ORDER BY created_at",
            sites::pap_actor_visible(pap, "i.actor_uri")
        ),
        &arg,
    )?;
    let sent = rows(
        conn,
        &format!(
            "SELECT id, site_slug, visibility, to_actor, in_reply_to FROM ap_outbox o
      WHERE {sent_where}
      AND COALESCE(visibility, 'public') != 'direct'
      AND {} ORDER BY rowid",
            sites::pap_site_visible(pap, "o.site_slug")
        ),
        &arg,
    )?;
    for r in incoming {
        if belongs(r.value("parent_uri"))? {
            out.push(sql_json(r.value("object_uri")));
        }
    }
    for r in sent {
        if !belongs(r.value("in_reply_to"))? {
            continue;
        }
        if r.str("visibility").as_deref() == Some("friends") {
            let slug = r.str("site_slug").unwrap_or_default();
            let allowed = viewer
                .filter(|v| !v.is_empty())
                .is_some_and(|v| v == actor_id(base, &slug) || may_read_sent_note(conn, &r, Some(v)));
            if !allowed {
                continue;
            }
        }
        out.push(Value::String(note_id(base, &r.str("id").unwrap_or_else(|| "null".into()))));
    }
    Ok(())
}

fn rows(conn: &Connection, sql: &str, arg: &str) -> rusqlite::Result<Vec<JsRow>> {
    let mut stmt = conn.prepare(sql)?;
    let out = stmt.query_map(params![arg], JsRow::from_row)?.collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_note_van_deze_server_herkennen() {
        let base = "https://klonkt.test";
        let id = |u: &str| post_id_from_note_url(u, base).ok().flatten();
        assert_eq!(id("https://klonkt.test/ap/notes/a%20b").as_deref(), Some("a b"));
        assert_eq!(id("https://KLONKT.test:443/ap/notes/x?y#z").as_deref(), Some("x"));
        assert_eq!(id("https://elders.test/ap/notes/x"), None);
        assert_eq!(id("geen url"), None);
        assert!(post_id_from_note_url("https://klonkt.test/ap/notes/%E0%A4%A", base).is_err());
        assert_eq!(
            ascii_origin("https://🩵.example/x").as_deref(),
            Some("https://xn--zz9h.example"),
            "een host in Unicode is dezelfde als in punycode"
        );
    }
}
