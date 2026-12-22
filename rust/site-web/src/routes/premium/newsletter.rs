//! De nieuwsbrief, de openbare kant (routes/newsletter.js):
//!
//! - `GET /nieuwsbrief`: het formulier (premium);
//! - `POST /nieuwsbrief`: inschrijven, met SMTP als dubbele opt-in;
//! - `GET /nieuwsbrief/bevestigen/:token`: de bevestigingslink (premium);
//! - `GET /nieuwsbrief/uitschrijven/:token`: de afmeldlink. Altijd, ook zonder
//!   premium: wie ingeschreven is, moet er altijd af kunnen.
//!
//! De links in de mail zijn absoluut: PUBLIC_BASE_URL, of `https://` en de
//! Host van het verzoek.

use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::Connection;
use serde_json::{Map, Value};

use super::subscribers::{self, Added};
use super::{body_email, esc, fan_email, finish, full_url, or_empty, premium_site, run};
use crate::app::AppState;
use crate::db::DbError;
use crate::mail::{self, Mail};
use crate::page_data;
use crate::render::{PageRequest, premium_unlocked, primary_site, render_page};

/// `show(req, res, state, extra)`: de pagina in een van zijn standen.
fn show(conn: &Connection, state: &AppState, page: &PageRequest, state_name: &str, extra: Map<String, Value>) -> rusqlite::Result<crate::http::reply::Reply> {
    let site = primary_site(conn)?;
    let title = match site.as_ref() {
        Some(s) => format!("Nieuwsbrief — {}", super::field_string(s.get("title"))),
        None => "Nieuwsbrief".into(),
    };
    let mut data = page_data! { "pageTitle": title, "bodyClass": "on-newsletter", "nlState": state_name };
    data.extend(extra);
    render_page(conn, state, page, StatusCode::OK, "pages/newsletter", data)
}

/// `GET /nieuwsbrief`.
pub async fn form(state: &AppState, page: &PageRequest) -> Option<Response> {
    run(state, page, |conn, st, p| {
        if premium_site(conn, st)?.is_none() {
            return Ok(None);
        }
        Ok(Some(show(conn, st, p, "form", page_data! { "nlPrefill": fan_email(p) })?))
    })
    .await
}

/// Wat de database bij een inschrijving deed, en hoe er gemaild wordt.
pub(super) struct Subscribed {
    pub site: Value,
    pub email: String,
    pub added: Added,
    pub mail: mail::MailConfig,
}

/// De poort, het adres uit de body en de inschrijving, in één databasetaak.
/// `None` is `next()`; `Some(Err)` een fout van JavaScript in Node.
pub(super) async fn add(
    state: &AppState,
    page: &PageRequest,
    source: &'static str,
    gate: fn(&Connection, &AppState) -> rusqlite::Result<Option<Value>>,
) -> Option<Result<Subscribed, DbError>> {
    let (st, body) = (state.clone(), page.body.clone());
    let result = state
        .db
        .run(move |conn| {
            let Some(site) = gate(conn, &st)? else { return Ok(None) };
            let email = match body_email(&body) {
                Ok(e) => e,
                Err(e) => return Ok(Some(Err(e))),
            };
            let mail = mail::config(conn, &st.cfg.smtp)?;
            let added = subscribers::add(conn, site.get("id").unwrap_or(&Value::Null), &email, source, mail.configured())?;
            Ok(Some(Ok(Subscribed { site, email, added, mail })))
        })
        .await;
    match result {
        Ok(r) => r,
        Err(e) => Some(Err(e)),
    }
}

/// `POST /nieuwsbrief`.
///
/// BEWUST ANDERS DAN NODE: deze route was async, en een fout erin (een `email`
/// die geen tekst is, de database) liet het verzoek in Express 4 hangen.
/// Hier is het de foutpagina.
pub async fn subscribe(state: &AppState, page: &PageRequest) -> Option<Response> {
    let done = match add(state, page, "widget", premium_site).await? {
        Ok(d) => d,
        Err(e) => return Some(finish(state, page, Err(e))),
    };
    let email = done.email.clone();
    let (state_name, extra) = match done.added {
        Added::Failed(error) => {
            let s = if error == "invalid_email" { "invalid" } else { "error" };
            (s, page_data! { "nlPrefill": email })
        }
        Added::Ok { status: "pending", token } => {
            let link = full_url(state, page, &format!("/nieuwsbrief/bevestigen/{token}"));
            let unsub = full_url(state, page, &format!("/nieuwsbrief/uitschrijven/{token}"));
            let title = done.site.get("title");
            let named = match title.filter(|t| crate::ap::is_truthy(t)) {
                Some(t) => crate::js::to_js_string(t),
                None => "nieuwsbrief".into(),
            };
            let sent = mail::send(
                &done.mail,
                Mail {
                    to: &email,
                    subject: &format!("Bevestig je inschrijving — {named}"),
                    text: &format!(
                        "Bevestig je inschrijving op de nieuwsbrief van {}:\n{link}\n\nNiet aangevraagd? Negeer deze mail. Uitschrijven: {unsub}",
                        or_empty(title)
                    ),
                    html: &format!(
                        "<p>Bevestig je inschrijving op de nieuwsbrief van <strong>{}</strong>:</p><p><a href=\"{link}\">Inschrijving bevestigen</a></p><p style=\"color:#888;font-size:12px\">Niet aangevraagd? Negeer deze mail. <a href=\"{unsub}\">Uitschrijven</a></p>",
                        esc(title)
                    ),
                },
            )
            .await;
            match sent {
                Ok(()) => ("check", page_data! { "nlEmail": email }),
                Err(e) => {
                    tracing::warn!("[nieuwsbrief] mail faalde: {e}");
                    ("smtperror", Map::new())
                }
            }
        }
        Added::Ok { .. } => ("done", page_data! { "nlEmail": email }),
    };
    let (st, p) = (state.clone(), page.clone());
    let result = state.db.run(move |conn| show(conn, &st, &p, state_name, extra)).await;
    Some(finish(state, page, result))
}

/// `GET /nieuwsbrief/bevestigen/:token`.
pub async fn confirm(state: &AppState, page: &PageRequest, token: String) -> Option<Response> {
    run(state, page, move |conn, st, p| {
        if !premium_unlocked(conn, &st.cfg)? {
            return Ok(None);
        }
        let ok = subscribers::confirm(conn, &token)?;
        Ok(Some(show(conn, st, p, if ok { "confirmed" } else { "badtoken" }, Map::new())?))
    })
    .await
}

/// `GET /nieuwsbrief/uitschrijven/:token`: zonder poort.
pub async fn unsubscribe(state: &AppState, page: &PageRequest, token: String) -> Option<Response> {
    run(state, page, move |conn, st, p| {
        let ok = subscribers::unsubscribe(conn, &token)?;
        Ok(Some(show(conn, st, p, if ok { "unsubbed" } else { "badtoken" }, Map::new())?))
    })
    .await
}
