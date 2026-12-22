//! Perskit (EPK), nieuwsbrief, shows en web push in `/admin/*`:
//! `src/routes/admin-epk.js`, `admin-newsletter.js`, `admin-shows.js`, `admin-push.js`.

use std::collections::HashSet;

use axum::extract::{Extension, Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};

use super::admin_common::{Gate, access, forbidden_html};
use klonkt_storage::subscribers;
use super::{query_param, read_body, respond};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::i18n::{resolve_lang_with, t};
use crate::render::{PageRequest, premium_unlocked, render_page, row_object};
use crate::session::Session;
use crate::{js, mail, page_data, push, random, settings};

const MAX_EPK_TRACKS: usize = 5;

fn lang_of(conn: &Connection, state: &AppState, page: &PageRequest) -> rusqlite::Result<&'static str> {
    let db_def = settings::get(conn, "default_lang", "")?;
    let sess = page.session.as_ref().and_then(|s| s.get("lang"));
    let u_lang = page.user.as_ref().and_then(|u| u.get("lang")).and_then(Value::as_str);
    Ok(resolve_lang_with(sess.as_ref(), u_lang, Some(&db_def), &state.cfg.default_lang, &page.headers))
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ── EPK (`/admin/epk`) ──────────────────────────────────────────────────────

/// `GET /admin/epk`.
pub async fn epk_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, parts, _body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let success = query_param(parts.uri.query(), "success").filter(|s| !s.is_empty());
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    enum Out {
        NoSite,
        Denied,
        Ok(Reply),
    }

    let res = state
        .db
        .run(move |conn| {
            let Some(site) = site else { return Ok(Out::NoSite) };
            if !premium_unlocked(conn, &st.cfg)? {
                return Ok(Out::Denied);
            }
            let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
            let mut stmt = conn.prepare("SELECT id, title, artist FROM audio_tracks WHERE site_id = ? ORDER BY position ASC, created_at ASC")?;
            let tracks: Vec<Value> = stmt.query_map([&sid], row_object)?.filter_map(Result::ok).map(Value::Object).collect();
            let raw_chosen = settings::get(conn, &format!("epk_tracks_{sid}"), "")?;
            let chosen: Vec<Value> = serde_json::from_str::<Vec<Value>>(&raw_chosen).unwrap_or_default();
            let data = page_data! {
                "pageJs": "admin-epk",
                "pageTitleKey": "admin.t_epk",
                "bodyClass": "on-admin",
                "site": site,
                "epkBio": settings::get(conn, &format!("epk_bio_{sid}"), "")?,
                "epkContact": settings::get(conn, &format!("epk_contact_{sid}"), "")?,
                "allTracks": tracks,
                "chosenTracks": chosen,
                "maxEpkTracks": MAX_EPK_TRACKS,
                "success": success,
            };
            Ok(Out::Ok(render_page(conn, &st, &p, StatusCode::OK, "pages/admin-epk", data)?))
        })
        .await;

    match res {
        Ok(Out::Ok(reply)) => reply.finish(&method, &hdrs),
        Ok(Out::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Site required").finish(&method, &hdrs),
        Ok(Out::Denied) => forbidden_html("Press kit is a premium feature.", &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/epk`.
pub async fn epk_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::God).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let h_c = hdrs.clone();

    let res = state
        .db
        .run(move |conn| {
            let Some(site) = site else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("Site required"));
            };
            let sid = site.get("id").map(js::to_js_string).unwrap_or_default();
            let bio: String = js::trim(&body.get("epk_bio").map(js::to_js_string).unwrap_or_default()).chars().take(1000).collect();
            let contact: String = js::trim(&body.get("epk_contact").map(js::to_js_string).unwrap_or_default()).chars().take(300).collect();
            settings::set(conn, &format!("epk_bio_{sid}"), &bio)?;
            settings::set(conn, &format!("epk_contact_{sid}"), &contact)?;
            let valid: HashSet<String> = conn
                .prepare("SELECT id FROM audio_tracks WHERE site_id = ?")?
                .query_map([&sid], |r| r.get::<_, String>(0))?
                .filter_map(Result::ok)
                .collect();
            let raw_ids: Vec<String> = match body.get("epk_tracks") {
                Some(Value::Array(a)) => a.iter().map(js::to_js_string).collect(),
                Some(Value::Null) | None => Vec::new(),
                Some(v) => vec![js::to_js_string(v)],
            };
            let chosen: Vec<String> = raw_ids.into_iter().filter(|id| valid.contains(id)).take(MAX_EPK_TRACKS).collect();
            settings::set(conn, &format!("epk_tracks_{sid}"), &Value::Array(chosen.into_iter().map(Value::from).collect()).to_string())?;
            let lang = lang_of(conn, &st, &p)?;
            Ok(Reply::redirect(
                StatusCode::FOUND,
                &format!("/admin/epk?success={}", js::encode_uri_component(&t(lang, "aepk.saved", &[]))),
                &h_c,
            ))
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── Newsletter (`/admin/newsletter`) ────────────────────────────────────────

fn render_newsletter(
    conn: &Connection,
    state: &AppState,
    page: &PageRequest,
    site_id: &str,
    extra: Map<String, Value>,
) -> rusqlite::Result<Reply> {
    let counts = subscribers::counts(conn, site_id)?;
    let history: Vec<Value> = conn
        .prepare("SELECT subject, sent_at, recipient_count FROM newsletters WHERE site_id = ? ORDER BY sent_at DESC LIMIT 10")?
        .query_map([site_id], row_object)?
        .filter_map(Result::ok)
        .map(Value::Object)
        .collect();
    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &page.headers).base_url);
    let smtp = mail::config(conn, &state.cfg.smtp)?.configured();
    let mut data = page_data! {
        "pageTitleKey": "admin.t_newsletter",
        "bodyClass": "on-admin",
        "nlCounts": counts,
        "nlHistory": history,
        "nlSubscribeUrl": format!("{base}/nieuwsbrief"),
        "nlSmtp": smtp,
    };
    for (k, v) in extra {
        data.insert(k, v);
    }
    render_page(conn, state, page, StatusCode::OK, "pages/admin-newsletter", data)
}

/// `GET /admin/newsletter`.
pub async fn newsletter_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    enum Out {
        NoSite,
        Denied(String),
        Ok(Reply),
    }

    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_newsletter", &[]);
                return Ok(Out::Denied(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(Out::NoSite);
            };
            Ok(Out::Ok(render_newsletter(conn, &st, &p, &sid, Map::new())?))
        })
        .await;

    match res {
        Ok(Out::Ok(r)) => r.finish(&method, &hdrs),
        Ok(Out::Denied(m)) => forbidden_html(&m, &method, &hdrs),
        Ok(Out::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Geen site.").finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/newsletter/send`.
pub async fn newsletter_send(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    enum Pre {
        NoSite,
        Denied(String),
        Done(Reply),
        Send { sid: String, title: String, subs: Vec<(String, String)>, mc: mail::MailConfig },
    }

    let subject = js::trim(&body.get("subject").map(js::to_js_string).unwrap_or_default()).to_owned();
    let msg_body = js::trim(&body.get("body").map(js::to_js_string).unwrap_or_default()).to_owned();
    let sub_c = subject.clone();
    let body_c = msg_body.clone();

    let pre = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_newsletter", &[]);
                return Ok(Pre::Denied(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            let Some(ref s) = site else { return Ok(Pre::NoSite) };
            let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
            let title = s.get("title").map(js::to_js_string).unwrap_or_default();
            let mc = mail::config(conn, &st.cfg.smtp)?;
            if !mc.configured() {
                let mut e = Map::new();
                e.insert("nlMsg".into(), json!("SMTP is niet ingesteld — versturen kan nog niet."));
                e.insert("nlMsgKind".into(), json!("bad"));
                return Ok(Pre::Done(render_newsletter(conn, &st, &p, &sid, e)?));
            }
            if sub_c.is_empty() || body_c.is_empty() {
                let mut e = Map::new();
                e.insert("nlMsg".into(), json!("Onderwerp en bericht zijn verplicht."));
                e.insert("nlMsgKind".into(), json!("bad"));
                e.insert("nlSubject".into(), json!(sub_c));
                e.insert("nlBody".into(), json!(body_c));
                return Ok(Pre::Done(render_newsletter(conn, &st, &p, &sid, e)?));
            }
            let subs = subscribers::confirmed_for(conn, &sid, None)?;
            Ok(Pre::Send { sid, title, subs, mc })
        })
        .await;

    let (sid, title, subs, mc) = match pre {
        Ok(Pre::Done(r)) => return r.finish(&method, &hdrs),
        Ok(Pre::NoSite) => return Reply::new().status(StatusCode::NOT_FOUND).send("Geen site.").finish(&method, &hdrs),
        Ok(Pre::Denied(m)) => return forbidden_html(&m, &method, &hdrs),
        Ok(Pre::Send { sid, title, subs, mc }) => (sid, title, subs, mc),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &hdrs).base_url);
    let body_html = esc_html(&msg_body).replace('\n', "<br>");
    let total = subs.len();
    let mut sent = 0usize;
    for (email, token) in subs {
        let unsub = format!("{base}/nieuwsbrief/uitschrijven/{token}");
        let text = format!("{msg_body}\n\n—\nUitschrijven: {unsub}");
        let html = format!(
            "<div>{body_html}</div><hr style=\"margin-top:24px;border:none;border-top:1px solid #ddd\"><p style=\"color:#888;font-size:12px\">Je ontvangt dit omdat je je aanmeldde voor de nieuwsbrief van {}. <a href=\"{unsub}\">Uitschrijven</a>.</p>",
            esc_html(&title)
        );
        if mail::send(&mc, mail::Mail { to: &email, subject: &subject, text: &text, html: &html })
            .await
            .is_ok()
        {
            sent += 1;
        }
    }

    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            conn.execute(
                "INSERT INTO newsletters (id, site_id, subject, body, recipient_count) VALUES (?,?,?,?,?)",
                params![random::uuid_v4(), sid, subject, msg_body, sent as i64],
            )?;
            let mut e = Map::new();
            e.insert("nlMsg".into(), json!(format!("Verstuurd naar {sent} van {total} abonnee(s).")));
            e.insert("nlMsgKind".into(), json!("ok"));
            render_newsletter(conn, &st, &p, &sid, e)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

// ── Shows (`/admin/shows`) ──────────────────────────────────────────────────

fn render_shows(conn: &Connection, state: &AppState, page: &PageRequest, site_id: &str, extra: Map<String, Value>) -> rusqlite::Result<Reply> {
    let shows: Vec<Value> = conn
        .prepare("SELECT * FROM shows WHERE site_id = ? ORDER BY date DESC, time DESC")?
        .query_map([site_id], row_object)?
        .filter_map(Result::ok)
        .map(Value::Object)
        .collect();
    let notify_cnt = subscribers::confirmed_for(conn, site_id, Some("notify"))?.len();
    let smtp = mail::config(conn, &state.cfg.smtp)?.configured();
    let agenda = settings::get(conn, "agenda_enabled", "")? == "1";
    let mut data = page_data! {
        "pageTitleKey": "admin.t_shows",
        "bodyClass": "on-admin",
        "shows": shows,
        "smtp": smtp,
        "notifyCount": notify_cnt,
        "agendaEnabled": agenda,
    };
    for (k, v) in extra {
        data.insert(k, v);
    }
    render_page(conn, state, page, StatusCode::OK, "pages/admin-shows", data)
}

/// `GET /admin/shows`.
pub async fn shows_get(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    enum Out {
        NoSite,
        Denied(String),
        Ok(Reply),
    }

    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_shows", &[]);
                return Ok(Out::Denied(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) else {
                return Ok(Out::NoSite);
            };
            Ok(Out::Ok(render_shows(conn, &st, &p, &sid, Map::new())?))
        })
        .await;

    match res {
        Ok(Out::Ok(r)) => r.finish(&method, &hdrs),
        Ok(Out::Denied(m)) => forbidden_html(&m, &method, &hdrs),
        Ok(Out::NoSite) => Reply::new().status(StatusCode::NOT_FOUND).send("Geen site.").finish(&method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/shows`.
pub async fn shows_post(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, site, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();

    let date = js::trim(&body.get("date").map(js::to_js_string).unwrap_or_default()).to_owned();
    let city = js::trim(&body.get("city").map(js::to_js_string).unwrap_or_default()).to_owned();
    let time = js::trim(&body.get("time").map(js::to_js_string).unwrap_or_default()).to_owned();
    let venue = js::trim(&body.get("venue").map(js::to_js_string).unwrap_or_default()).to_owned();
    let country = js::trim(&body.get("country").map(js::to_js_string).unwrap_or_default()).to_owned();
    let notes = js::trim(&body.get("notes").map(js::to_js_string).unwrap_or_default()).to_owned();
    let mut ticket = js::trim(&body.get("ticket_url").map(js::to_js_string).unwrap_or_default()).to_owned();
    if !ticket.is_empty() && !(ticket.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) || ticket.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))) {
        ticket.clear();
    }
    let want_notify = body.get("notify").is_some_and(crate::ap::is_truthy);

    enum Pre {
        NoSite,
        Denied(String),
        Done(Reply),
        Notify { sid: String, title: String, subs: Vec<(String, String)>, mc: mail::MailConfig },
    }

    let (d_c, c_c, t_c, v_c, co_c, n_c, tk_c) = (date.clone(), city.clone(), time, venue.clone(), country, notes, ticket.clone());
    let pre = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_shows", &[]);
                return Ok(Pre::Denied(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            let Some(ref s) = site else { return Ok(Pre::NoSite) };
            let sid = s.get("id").map(js::to_js_string).unwrap_or_default();
            let title = s.get("title").map(js::to_js_string).unwrap_or_default();
            if d_c.is_empty() || c_c.is_empty() {
                let mut e = Map::new();
                e.insert("msg".into(), json!("Datum en plaats zijn verplicht."));
                e.insert("msgKind".into(), json!("bad"));
                return Ok(Pre::Done(render_shows(conn, &st, &p, &sid, e)?));
            }
            let opt = |x: String| (!x.is_empty()).then_some(x);
            conn.execute(
                "INSERT INTO shows (id, site_id, date, time, city, venue, country, ticket_url, notes) VALUES (?,?,?,?,?,?,?,?,?)",
                params![random::uuid_v4(), sid, d_c, opt(t_c), c_c, opt(v_c), opt(co_c), opt(tk_c), opt(n_c)],
            )?;
            let mc = mail::config(conn, &st.cfg.smtp)?;
            if want_notify && mc.configured() {
                let subs = subscribers::confirmed_for(conn, &sid, Some("notify"))?;
                return Ok(Pre::Notify { sid, title, subs, mc });
            }
            let mut e = Map::new();
            e.insert("msg".into(), json!("Show toegevoegd."));
            e.insert("msgKind".into(), json!("ok"));
            Ok(Pre::Done(render_shows(conn, &st, &p, &sid, e)?))
        })
        .await;

    let (sid, title, subs, mc) = match pre {
        Ok(Pre::Done(r)) => return r.finish(&method, &hdrs),
        Ok(Pre::NoSite) => return Reply::new().status(StatusCode::NOT_FOUND).send("Geen site.").finish(&method, &hdrs),
        Ok(Pre::Denied(m)) => return forbidden_html(&m, &method, &hdrs),
        Ok(Pre::Notify { sid, title, subs, mc }) => (sid, title, subs, mc),
        Err(e) => return respond(&state, Err(e), &method, &hdrs),
    };

    let base = state
        .cfg
        .public_base_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|b| b.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| Origin::of(&state.cfg, &hdrs).base_url);
    let where_str = if venue.is_empty() { city.clone() } else { format!("{city} — {venue}") };
    let subj = format!("Nieuwe show: {where_str} ({date})");
    let mut sent = 0usize;
    for (email, token) in subs {
        let unsub = format!("{base}/nieuwsbrief/uitschrijven/{token}");
        let tick_txt = if ticket.is_empty() { String::new() } else { format!("\nTickets: {ticket}") };
        let text = format!("{title} speelt op {date} in {where_str}.{tick_txt}\n\nUitschrijven: {unsub}");
        let tick_html = if ticket.is_empty() {
            String::new()
        } else {
            format!("<p><a href=\"{ticket}\">Tickets</a></p>")
        };
        let html = format!(
            "<p><strong>{}</strong> speelt op <strong>{}</strong> in {}.</p>{tick_html}<p style=\"color:#888;font-size:12px\"><a href=\"{unsub}\">Uitschrijven</a></p>",
            esc_html(&title),
            esc_html(&date),
            esc_html(&where_str)
        );
        if mail::send(&mc, mail::Mail { to: &email, subject: &subj, text: &text, html: &html })
            .await
            .is_ok()
        {
            sent += 1;
        }
    }
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let msg = if sent > 0 {
                format!("Show toegevoegd. Notify gestuurd naar {sent} abonnee(s).")
            } else {
                "Show toegevoegd.".into()
            };
            let mut e = Map::new();
            e.insert("msg".into(), json!(msg));
            e.insert("msgKind".into(), json!("ok"));
            render_shows(conn, &st, &p, &sid, e)
        })
        .await;
    respond(&state, res, &method, &hdrs)
}

/// `POST /admin/shows/toggle`.
pub async fn shows_toggle(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, raw_body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let body = match read_body(&state, &page.method, &page.headers, raw_body).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let on = body.get("enabled").is_some_and(crate::ap::is_truthy);
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let h_c = hdrs.clone();
    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_shows", &[]);
                return Ok(Err(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            settings::set(conn, "agenda_enabled", if on { "1" } else { "0" })?;
            Ok(Ok(Reply::redirect(StatusCode::FOUND, "/admin/shows", &h_c)))
        })
        .await;
    match res {
        Ok(Ok(r)) => r.finish(&method, &hdrs),
        Ok(Err(m)) => forbidden_html(&m, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

/// `POST /admin/shows/:id/delete`.
pub async fn shows_delete(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let (page, site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let st = state.clone();
    let p = page.clone();
    let method = page.method.clone();
    let hdrs = page.headers.clone();
    let h_c = hdrs.clone();
    let res = state
        .db
        .run(move |conn| {
            if !premium_unlocked(conn, &st.cfg)? {
                let lang = lang_of(conn, &st, &p)?;
                let feat = t(lang, "admin.t_shows", &[]);
                return Ok(Err(t(lang, "aset.premium_gate", &[("feature".into(), feat)])));
            }
            if let Some(sid) = site.as_ref().and_then(|s| s.get("id")).map(js::to_js_string) {
                conn.execute("DELETE FROM shows WHERE id = ? AND site_id = ?", params![id, sid])?;
            }
            Ok(Ok(Reply::redirect(StatusCode::FOUND, "/admin/shows", &h_c)))
        })
        .await;
    match res {
        Ok(Ok(r)) => r.finish(&method, &hdrs),
        Ok(Err(m)) => forbidden_html(&m, &method, &hdrs),
        Err(e) => respond(&state, Err(e), &method, &hdrs),
    }
}

// ── Push (`GET /admin/push`) ────────────────────────────────────────────────

/// `GET /admin/push`.
pub async fn push_page(State(state): State<AppState>, Extension(session): Extension<Session>, req: Request) -> Response {
    let (page, _site, _parts, _body) = match access(&state, &session, req, Gate::SiteManager).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let uid = page.user.as_ref().and_then(|u| u.get("id")).map(js::to_js_string).unwrap_or_default();
    let vapid_key = tokio::task::spawn_blocking({
        let cfg = state.cfg.clone();
        move || push::public_key(&cfg)
    })
    .await
    .ok()
    .flatten();
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let subs = push::list_subscriptions(conn, &uid)?;
            let data = page_data! {
                "pageJs": "admin-push",
                "pageTitleKey": "push.t",
                "bodyClass": "on-admin",
                "vapidKey": vapid_key,
                "subscriptions": subs,
                "defaultAlerts": push::default_alerts(),
            };
            render_page(conn, &st, &p, StatusCode::OK, "pages/admin-push", data)
        })
        .await;
    respond(&state, res, &page.method, &page.headers)
}
