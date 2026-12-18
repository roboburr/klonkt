//! `GET /ap/users/:slug/outbox` uit routes/activitypub.js: wat een site heeft
//! uitgebracht, gepagineerd over posts en open tracks samen.
//!
//! Wie vraagt, beslist wat hij ziet. De eigen app van de eigenaar (bearer)
//! krijgt ook de fans-only posts en die voor alleen de mensen erin, met bij
//! elk item de eigen byline en de citaat- en linkkaart; iedereen anders het
//! openbare deel. WAT NOG NIET MEEKOMT: een ondertekend verzoek. Node gaf een
//! volger of guardian de vriendenposts, een geblokkeerde actor een lege
//! outbox, de lezer de DM's die aan hem gericht waren, en de instantie waar
//! het account naartoe verhuisde de rauwe inhoud (FEP-1580). Dat komt met
//! stap 5; tot dan is elk verzoek onondertekend.

use axum::extract::{Extension, RawQuery, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use rusqlite::Connection;

use super::actor::UserSlug;
use super::respond;
use crate::ap::note::NoteEnv;
use crate::ap::outbox::{QuoteEnv, build_outbox, decorate_for_owner, outbox_slice};
use crate::ap::{self, PAGE_SIZE};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::{oauth, sites};

/// Alles wat het antwoord bepaalt, los van de verbinding.
struct Ask {
    pap: bool,
    base: String,
    public_base: String,
    slug: String,
    authorization: Option<String>,
    page: Option<f64>,
    need: oauth::Need,
}

pub async fn outbox(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let ask = Ask {
        pap: state.cfg.pap,
        base: Origin::of(&state.cfg, &headers).base_url,
        public_base: state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned(),
        slug,
        authorization: headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned),
        page: ap::page_number(query.as_deref()),
        need: oauth::need_for(&method, "/outbox").unwrap_or("read"),
    };
    let result = state.db.run(move |conn| outbox_reply(conn, &ask)).await;
    respond(&state, result, &method, &headers)
}

fn outbox_reply(conn: &Connection, ask: &Ask) -> rusqlite::Result<Reply> {
    let Some(site) = sites::public_site_row(conn, ask.pap, &ask.slug)? else {
        return Ok(Reply::new().status(StatusCode::NOT_FOUND).end());
    };
    let bearer = oauth::verify_bearer(conn, ask.pap, ask.authorization.as_deref(), &[ask.need])?;
    if sites::pap_site_suspended(conn, ask.pap, &site.str("slug").unwrap_or_default())? {
        return Ok(Reply::new().set(CACHE_CONTROL, "no-store").send_status(StatusCode::NOT_FOUND));
    }
    // outboxAudience zonder handtekening: 'friend' is alleen de eigenaar.
    let owner = bearer.filter(|b| b.site.str("slug").as_deref() == Some(ask.slug.as_str()));
    let friend = owner.is_some();
    let offset = (ask.page.unwrap_or(1.0).max(1.0) - 1.0) * PAGE_SIZE;
    let slice = outbox_slice(conn, site.value("id"), friend, friend, offset)?;
    let env = NoteEnv { base: &ask.base, pap: ask.pap };
    let mut ob = build_outbox(conn, &env, &site, &slice, ask.page)?;
    if let Some(owner) = &owner {
        let quote_env = QuoteEnv { pap: ask.pap, public_base: &ask.public_base };
        decorate_for_owner(conn, &env, &quote_env, &site, &owner.site, &slice.posts, &mut ob)?;
    }
    let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
    Ok(ap::send_ap(&ob, friend.then_some("private, no-store"), ask.pap, has_auth))
}
