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

use axum::extract::{Extension, OriginalUri, RawQuery, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::Connection;
use serde_json::Value;

use super::actor::UserSlug;
use super::respond;
use crate::ap::note::NoteEnv;
use crate::ap::outbox::{QuoteEnv, Slice, build_outbox, decorate_for_owner, outbox_slice_for};
use crate::ap::signers::{OutboxAudience, is_move_target, outbox_audience};
use crate::ap::transport::{SignedRequest, verify_request};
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
    verified_actor: Option<String>,
    page: Option<f64>,
    need: oauth::Need,
}

pub async fn outbox(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    orig: Option<Extension<OriginalUri>>,
    RawQuery(query): RawQuery,
) -> Response {
    let authorization = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let verified_actor = if headers.contains_key("signature") {
        let target = orig.as_ref().map_or(&uri, |Extension(o)| &o.0);
        let req_info = SignedRequest {
            method: method.as_str().to_owned(),
            original_url: target.to_string(),
            headers: headers.clone(),
            raw_body: Vec::new(),
            json_body: None,
        };
        verify_request(&state, &req_info, None).await.and_then(|d| d.get("id").and_then(Value::as_str).map(str::to_owned))
    } else {
        None
    };
    let ask = Ask {
        pap: state.cfg.pap,
        base: Origin::of(&state.cfg, &headers).base_url,
        public_base: state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned(),
        slug,
        authorization,
        verified_actor,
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
    let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
    let bearer_slug = bearer.as_ref().and_then(|b| b.site.str("slug"));
    let verified_actor = if bearer.is_some() { None } else { ask.verified_actor.as_deref() };
    let audience = outbox_audience(conn, &ask.slug, bearer_slug.as_deref(), verified_actor);
    if audience == OutboxAudience::Blocked {
        let env = NoteEnv::new(&ask.base, ask.pap);
        let empty = Slice { posts: vec![], tracks: vec![], dms: vec![], total: 0.0 };
        let ob = build_outbox(conn, &env, &site, &empty, ask.page)?;
        return Ok(ap::send_ap(&ob, Some("private, no-store"), ask.pap, has_auth));
    }
    let offset = (ask.page.unwrap_or(1.0).max(1.0) - 1.0) * PAGE_SIZE;
    let rauwe_inhoud = verified_actor.is_some_and(|a| is_move_target(conn, &ask.slug, a));
    let met_direct = bearer_slug.as_deref() == Some(ask.slug.as_str()) || rauwe_inhoud;
    let fan_only = audience == OutboxAudience::Friend;
    let slice = outbox_slice_for(conn, site.value("id"), fan_only, met_direct, verified_actor, offset)?;
    let env = NoteEnv { base: &ask.base, pap: ask.pap, raw_content: rauwe_inhoud };
    let mut ob = build_outbox(conn, &env, &site, &slice, ask.page)?;
    if fan_only {
        let quote_env = QuoteEnv { pap: ask.pap, public_base: &ask.public_base };
        decorate_for_owner(conn, &env, &quote_env, &site, bearer.as_ref().map(|b| &b.site), &slice.posts, &mut ob)?;
    }
    let cc = (fan_only || !slice.dms.is_empty()).then_some("private, no-store");
    Ok(ap::send_ap(&ob, cc, ask.pap, has_auth))
}
