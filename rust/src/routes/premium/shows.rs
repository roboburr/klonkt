//! De agenda, de openbare kant (routes/shows.js):
//!
//! - `GET /shows`: de komende optredens en "hou me op de hoogte";
//! - `POST /shows/notify`: inschrijven voor aankondigingen (bron `notify`,
//!   met SMTP een dubbele opt-in).
//!
//! De agenda is opt-in: hij bestaat pas als Beheer hem aanzette
//! (`agenda_enabled` is `1`). Bevestigen en afmelden gaan via de links van de
//! nieuwsbrief.

use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::Connection;
use serde_json::Value;

use super::newsletter::add;
use super::subscribers::Added;
use super::{esc, finish, full_url, or_empty, premium_site, run};
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::mail::{self, Mail};
use crate::page_data;
use crate::render::{PageRequest, render_page, row_object};
use crate::settings;

/// `premiumUnlocked() && agendaOn()` en de site.
fn agenda_site(conn: &Connection, state: &AppState) -> rusqlite::Result<Option<Value>> {
    if settings::get(conn, "agenda_enabled", "")? != "1" {
        return Ok(None);
    }
    premium_site(conn, state)
}

/// `upcoming(siteId)`: de optredens vanaf vandaag (de datum in UTC, zoals
/// `toISOString`), de eerste eerst.
fn upcoming(conn: &Connection, site: &Value) -> rusqlite::Result<Value> {
    let today = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).date().to_string();
    let site_id = crate::db::bind_js(site.get("id").unwrap_or(&Value::Null)).unwrap_or(rusqlite::types::Value::Null);
    let mut stmt = conn.prepare("SELECT * FROM shows WHERE site_id = ? AND date >= ? ORDER BY date ASC, time ASC")?;
    let rows = stmt.query_map(rusqlite::params![site_id, today], row_object)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(rows.into_iter().map(Value::Object).collect()))
}

/// `GET /shows`.
pub async fn page(state: &AppState, page: &PageRequest) -> Option<Response> {
    run(state, page, |conn, st, p| {
        let Some(site) = agenda_site(conn, st)? else { return Ok(None) };
        let query = |k: &str| p.query.get(k).is_some_and(crate::ap::is_truthy);
        let notify = if query("ok") {
            Value::from("done")
        } else if query("check") {
            Value::from("check")
        } else {
            Value::Null
        };
        let data = page_data! {
            "pageTitle": format!("Agenda — {}", or_empty(site.get("title"))),
            "bodyClass": "on-shows",
            "shows": upcoming(conn, &site)?,
            "notifyState": notify,
        };
        Ok(Some(render_page(conn, st, p, StatusCode::OK, "pages/shows", data)?))
    })
    .await
}

/// `POST /shows/notify`.
///
/// BEWUST ANDERS DAN NODE: deze route was async, en een fout erin (een `email`
/// die geen tekst is, de database) liet het verzoek in Express 4 hangen.
/// Hier is het de foutpagina.
pub async fn notify(state: &AppState, page: &PageRequest) -> Option<Response> {
    let done = match add(state, page, "notify", agenda_site).await? {
        Ok(d) => d,
        Err(e) => return Some(finish(state, page, Err(e))),
    };
    let to = match done.added {
        Added::Failed(error) => {
            let msg = if error == "invalid_email" { "Controleer je e-mailadres." } else { "Er ging iets mis." };
            let (st, p, site) = (state.clone(), page.clone(), done.site);
            let result = state
                .db
                .run(move |conn| {
                    let data = page_data! {
                        "pageTitle": "Agenda",
                        "bodyClass": "on-shows",
                        "shows": upcoming(conn, &site)?,
                        "notifyState": "error",
                        "notifyMsg": msg,
                    };
                    render_page(conn, &st, &p, StatusCode::OK, "pages/shows", data)
                })
                .await;
            return Some(finish(state, page, result));
        }
        Added::Ok { status: "pending", token } => {
            let link = full_url(state, page, &format!("/nieuwsbrief/bevestigen/{token}"));
            let unsub = full_url(state, page, &format!("/nieuwsbrief/uitschrijven/{token}"));
            let title = done.site.get("title");
            let sent = mail::send(
                &done.mail,
                Mail {
                    to: &done.email,
                    subject: &format!("Bevestig — show-updates van {}", or_empty(title)),
                    text: &format!("Bevestig dat je show-aankondigingen wilt ontvangen: {link}\n\nUitschrijven: {unsub}"),
                    html: &format!(
                        "<p>Bevestig dat je show-aankondigingen van <strong>{}</strong> wilt ontvangen:</p><p><a href=\"{link}\">Bevestigen</a></p><p style=\"color:#888;font-size:12px\"><a href=\"{unsub}\">Uitschrijven</a></p>",
                        esc(title)
                    ),
                },
            )
            .await;
            match sent {
                Ok(()) => "/shows?check=1",
                Err(e) => {
                    tracing::warn!("[agenda] mail faalde: {e}");
                    "/shows"
                }
            }
        }
        Added::Ok { .. } => "/shows?ok=1",
    };
    Some(finish(state, page, Ok::<_, DbError>(Reply::redirect(StatusCode::FOUND, to, &page.headers))))
}
