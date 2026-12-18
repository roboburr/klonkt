//! De muziek als ActivityPub-collecties, uit routes/activitypub.js:
//!
//! - `GET /ap/users/:slug/tracks`: alle open tracks, de kanonieke plek;
//! - `GET /ap/users/:slug/tracks/:id`: één track, los op te halen;
//! - `GET /ap/users/:slug/library` en `/library/followers`: de site als
//!   Funkwhale-Library, en zijn (lege) volgerslijst;
//! - `GET /ap/users/:slug/playlists`: de lijst van playlists, kaal of verrijkt;
//! - `GET /ap/users/:slug/playlists/:id`: één playlist als collectie;
//! - `GET /ap/users/:slug/posts/:id/tracks`: de losse tracks van een post als
//!   één uitgave.
//!
//! Wat gesloten is, is afwezig: een gesloten track geeft een 404, en een
//! collectie telt alleen het open deel. De uitzondering is wie alles mag zien
//! (`magAlles`): de eigen app van de eigenaar, met zijn bearertoken, krijgt in
//! `/tracks` en `/playlists/:id` ook de gesloten nummers.
//!
//! BEWUST ANDERS DAN NODE: een collectie leent alleen van een post die
//! iedereen mag lezen, en van een betaalde post alleen de teaser (zie
//! `release_post` en `build_post_track_collection` in ap/music.rs).
//!
//! WAT NOG NIET MEEKOMT: een ondertekend verzoek. Node gaf de instantie waar
//! een account naartoe verhuist (FEP-1580) ook alles; dat hangt aan de
//! handtekeningen van stap 5.

use axum::extract::{Extension, OriginalUri, RawQuery, State};
use axum::http::header::{AUTHORIZATION, VARY};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::actor::{UserSlug, prefers_enriched};
use super::respond;
use crate::ap::music::{
    TrackOpts, build_library, build_playlist_collection, build_post_track_collection, build_track_audio,
    build_track_collection, library_id, list_playlists, open_track, playlist_open_tracks, site_open_tracks,
};
use crate::ap::signers::is_move_target;
use crate::ap::transport::{SignedRequest, verify_request};
use crate::ap::{self, Paging, paged_collection};
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::http::request::Origin;
use crate::row::JsRow;
use crate::{js, oauth, sites};

/// Wat een route van het verzoek nodig heeft, los van de verbinding.
struct Ask {
    pap: bool,
    base: String,
    slug: String,
    page: Option<f64>,
    authorization: Option<String>,
    verified_actor: Option<String>,
    need: oauth::Need,
    /// Het `:id` achter de slug, gedecodeerd.
    id: String,
}

impl Ask {
    fn of(state: &AppState, slug: String, method: &Method, headers: &HeaderMap, uri: &Uri, query: Option<&str>) -> Self {
        Ask {
            pap: state.cfg.pap,
            base: Origin::of(&state.cfg, headers).base_url,
            slug,
            page: ap::page_number(query),
            authorization: headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned),
            verified_actor: None,
            need: oauth::need_for(method, uri.path()).unwrap_or("read"),
            id: String::new(),
        }
    }
}

async fn resolve_verified(
    state: &AppState,
    method: &Method,
    uri: &Uri,
    orig: Option<&Extension<OriginalUri>>,
    headers: &HeaderMap,
) -> Option<String> {
    if !headers.contains_key("signature") {
        return None;
    }
    let target = orig.map_or(uri, |Extension(o)| &o.0);
    let req_info = SignedRequest {
        method: method.as_str().to_owned(),
        original_url: target.to_string(),
        headers: headers.clone(),
        raw_body: Vec::new(),
        json_body: None,
    };
    verify_request(state, &req_info, None).await.and_then(|d| d.get("id").and_then(Value::as_str).map(str::to_owned))
}

fn not_found() -> Reply {
    Reply::new().status(StatusCode::NOT_FOUND).end()
}

/// `magAlles(req, slug)`: de eigen app van de eigenaar, of de instantie waar
/// dit account naartoe verhuisd is (FEP-1580).
fn may_have_all(conn: &Connection, ask: &Ask) -> rusqlite::Result<bool> {
    let bearer = oauth::verify_bearer(conn, ask.pap, ask.authorization.as_deref(), &[ask.need])?;
    if bearer.is_some_and(|b| b.site.str("slug").as_deref() == Some(ask.slug.as_str())) {
        return Ok(true);
    }
    Ok(ask.verified_actor.as_deref().is_some_and(|actor| is_move_target(conn, &ask.slug, actor)))
}

/// Een route op een openbare site: 404 als die er niet is, anders `answer`.
async fn on_site(
    state: AppState,
    method: Method,
    headers: HeaderMap,
    ask: Ask,
    answer: impl FnOnce(&Connection, &Ask, JsRow) -> rusqlite::Result<Reply> + Send + 'static,
) -> Response {
    let result = state
        .db
        .run(move |conn| {
            let Some(site) = sites::public_site_row(conn, ask.pap, &ask.slug)? else { return Ok(not_found()) };
            answer(conn, &ask, site)
        })
        .await;
    respond(&state, result, &method, &headers)
}

/// Het `:id`-segment op plek `n` van het pad, gedecodeerd zoals Express het
/// deed; een id dat niet te decoderen is, gaf een 400.
fn path_id(state: &AppState, uri: &Uri, n: usize, method: &Method, headers: &HeaderMap) -> Result<String, Response> {
    let raw = uri.path().split('/').nth(n).unwrap_or("");
    js::decode_uri_component(raw).ok_or_else(|| super::bad_param(&state.cfg, raw).finish(method, headers))
}

/// `GET /ap/users/:slug/playlists`. Kaal standaard; verrijkte stubs op
/// verzoek (`Prefer: return=representation`, FEP-9876), en `Vary: Prefer`
/// altijd, want het zijn twee representaties.
pub async fn playlists(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let ask = Ask::of(&state, slug, &method, &headers, &uri, query.as_deref());
    let enriched = prefers_enriched(headers.get("prefer").and_then(|v| v.to_str().ok()));
    on_site(state, method, headers, ask, move |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let body = list_playlists(conn, &ask.base, &site, enriched, ask.page)?;
        let reply = ap::send_ap(&body, None, ask.pap, has_auth).set(VARY, "Prefer").vary("Authorization");
        Ok(if enriched { reply.set(HeaderName::from_static("preference-applied"), "return=representation") } else { reply })
    })
    .await
}

/// `GET /ap/users/:slug/tracks`: alles wat de artiest heeft opengezet, ook
/// wat in geen enkele playlist staat.
pub async fn tracks(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    orig: Option<Extension<OriginalUri>>,
    RawQuery(query): RawQuery,
) -> Response {
    let mut ask = Ask::of(&state, slug, &method, &headers, &uri, query.as_deref());
    ask.verified_actor = resolve_verified(&state, &method, &uri, orig.as_ref(), &headers).await;
    on_site(state, method, headers, ask, |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let all = may_have_all(conn, ask)?;
        let rows = site_open_tracks(conn, site.value("id"), all)?;
        Ok(ap::send_ap(&build_track_collection(conn, &ask.base, &site, &rows, ask.page)?, None, ask.pap, has_auth))
    })
    .await
}

/// `GET /ap/users/:slug/library`: openbaar, want alles erin is opengezet.
/// `?page=` gaat mee: een `first` beloven is een pagina beloven.
pub async fn library(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let ask = Ask::of(&state, slug, &method, &headers, &uri, query.as_deref());
    on_site(state, method, headers, ask, |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let rows = site_open_tracks(conn, site.value("id"), false)?;
        Ok(ap::send_ap(&build_library(conn, &ask.base, &site, &rows, ask.page)?, None, ask.pap, has_auth))
    })
    .await
}

/// `GET /ap/users/:slug/library/followers`: leeg en eerlijk. Wie ons volgt,
/// volgt de actor, niet de bak.
pub async fn library_followers(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let ask = Ask::of(&state, slug, &method, &headers, &uri, query.as_deref());
    on_site(state, method, headers, ask, |_, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let id = format!("{}/followers", library_id(&ask.base, &site));
        let body = paged_collection(&id, Vec::new(), Paging { page: ask.page, ..Default::default() });
        Ok(ap::send_ap(&body, None, ask.pap, has_auth))
    })
    .await
}

/// `GET /ap/users/:slug/tracks/:id`: één open track, met zijn eigen
/// `@context`. Een gesloten track is afwezig, zodat zijn bestaan nergens uit
/// af te leiden is.
pub async fn track(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let id = match path_id(&state, &uri, 5, &method, &headers) {
        Ok(id) => id,
        Err(bad) => return bad,
    };
    let ask = Ask { id, ..Ask::of(&state, slug, &method, &headers, &uri, None) };
    on_site(state, method, headers, ask, |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let Some(row) = open_track(conn, site.value("id"), &ask.id)? else { return Ok(not_found()) };
        let audio = build_track_audio(conn, &ask.base, &site, &row, &TrackOpts { standalone: true, ..Default::default() })?;
        Ok(ap::send_ap(&audio, None, ask.pap, has_auth))
    })
    .await
}

/// `GET /ap/users/:slug/posts/:id/tracks`: 404 als de post geen muzikale
/// eenheid van losse tracks is. Dan is er geen lege collectie, maar geen.
/// Bewust anders dan Node ook een 404 voor een post die niet iedereen mag
/// lezen (zie `build_post_track_collection`).
pub async fn post_tracks(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let id = match path_id(&state, &uri, 5, &method, &headers) {
        Ok(id) => id,
        Err(bad) => return bad,
    };
    let ask = Ask { id, ..Ask::of(&state, slug, &method, &headers, &uri, None) };
    on_site(state, method, headers, ask, |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let post = conn
            .query_row(
                "SELECT id, slug, title, excerpt, content, cover_image_url, tags, paid, fan_only, ap_visibility FROM posts WHERE id = ? AND site_id = ? AND status = 'published'",
                rusqlite::params![ask.id, site.value("id")],
                JsRow::from_row,
            )
            .optional()?;
        let Some(post) = post else { return Ok(not_found()) };
        match build_post_track_collection(conn, &ask.base, &site, &post)? {
            Some(col) => Ok(ap::send_ap(&col, None, ask.pap, has_auth)),
            None => Ok(not_found()),
        }
    })
    .await
}

/// `GET /ap/users/:slug/playlists/:id`: de playlist met zijn open nummers;
/// de eigenaar krijgt de hele plaat.
pub async fn playlist(
    State(state): State<AppState>,
    Extension(UserSlug(slug)): Extension<UserSlug>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    orig: Option<Extension<OriginalUri>>,
) -> Response {
    let id = match path_id(&state, &uri, 5, &method, &headers) {
        Ok(id) => id,
        Err(bad) => return bad,
    };
    let mut ask = Ask { id, ..Ask::of(&state, slug, &method, &headers, &uri, None) };
    ask.verified_actor = resolve_verified(&state, &method, &uri, orig.as_ref(), &headers).await;
    on_site(state, method, headers, ask, |conn, ask, site| {
        let has_auth = ask.authorization.as_deref().is_some_and(|a| !a.is_empty());
        let pl = conn
            .query_row(
                "SELECT id, title, artist, year, cover_url, kind, release_date, mb_release_id, created_at FROM playlists WHERE id = ? AND site_id = ?",
                rusqlite::params![ask.id, site.value("id")],
                JsRow::from_row,
            )
            .optional()?;
        let Some(pl) = pl else { return Ok(not_found()) };
        let all = may_have_all(conn, ask)?;
        let rows = playlist_open_tracks(conn, pl.value("id"), all)?;
        Ok(ap::send_ap(&build_playlist_collection(conn, &ask.base, &site, &pl, &rows)?, None, ask.pap, has_auth))
    })
    .await
}
