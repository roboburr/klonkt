//! De Guardian PWA (FEP-633c), uit `routes/guardian.js`:
//! een afzonderlijke, installeerbare hoek voor guardians om wards te adopteren,
//! hulpvragen en volgverzoeken af te handelen, beschikbaarheid/lapse te beheren
//! en poorten voor te stellen.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::guard::require_auth_page;
use super::static_files::send_single_file;
use super::{bad_param, respond};
use crate::ap::c2s::ingest_outbox_activity;
use crate::ap::following::{perform_approved_follow, webfinger_resolve};
use crate::ap::guardianship::{
    available_set, deliver_to_actor, end_guardianship, feature_column, follows_decide, follows_get_pending, follows_remove,
    get_follow_review, get_gated_review, help_items_for, help_record, lapse_queue_items,
    list_follow_reviews, list_follows_for_ward, list_gated_reviews, list_gated_sent,
    list_guardian_events, list_guardians, list_outgoing_for_ward, list_ward_rows, list_wards,
    offers_collection, one_answer, outgoing_decide, outgoing_get_pending, remove_follow_review,
    remove_gated_review, ward_gates, ward_guardian_statuses,
};
use crate::ap::inbox::{accept_gated_follow, reject_gated_follow};
use crate::ap::music::sql_json;
use crate::ap::publish::{deliver_direct_note, propose_gate, send_follow_decision};
use crate::ap::timeline::get_timeline;
use crate::ap::transport::fetch_actor;
use crate::ap::{actor_id, etag_for, is_truthy, send_maybe_304};
use crate::app::AppState;
use crate::dates::{format_date_time, zone};
use crate::http::reply::Reply;
use crate::i18n::{resolve_lang_with, t};
use crate::note_render::emoji_name;
use crate::render::{PageRequest, inject_csp_nonce, primary_site, render_note_body, row_object};
use crate::row::JsRow;
use crate::{js, settings, view};

#[derive(Clone, Copy)]
enum RouteKind {
    Page,
    ApiState,
    ApiFeed,
    ApiFollowRequests,
    ApiEvents,
    ApiFollowPost,
    ApiOutgoingFollowPost,
    ApiWave,
    ApiHelp,
    Adopt,
    ApiAway,
    ApiLapse,
    ApiGated,
    Offer,
    AppJs,
    AppCss,
    ReleaseCheck,
    WardsGuardians,
    WardsRemove,
    WardsEmbeds,
    Manifest,
    IconSvg,
}

struct Route {
    kind: RouteKind,
    pattern: &'static str,
    get: bool,
    post: bool,
}

const fn rt(kind: RouteKind, pattern: &'static str, get: bool, post: bool) -> Route {
    Route { kind, pattern, get, post }
}

const ROUTES: &[Route] = &[
    rt(RouteKind::Page, "/guardian", true, false),
    rt(RouteKind::ApiState, "/guardian/api/state", true, false),
    rt(RouteKind::ApiFeed, "/guardian/api/feed", true, false),
    rt(RouteKind::ApiFollowRequests, "/guardian/api/follow-requests", true, false),
    rt(RouteKind::ApiEvents, "/guardian/api/events", true, false),
    rt(RouteKind::ApiFollowPost, "/guardian/api/follow/:id", false, true),
    rt(RouteKind::ApiOutgoingFollowPost, "/guardian/api/outgoing-follow/:id", false, true),
    rt(RouteKind::ApiWave, "/guardian/api/wave", false, true),
    rt(RouteKind::ApiHelp, "/guardian/api/help/:kind", false, true),
    rt(RouteKind::Adopt, "/guardian/adopt", false, true),
    rt(RouteKind::ApiAway, "/guardian/api/away", false, true),
    rt(RouteKind::ApiLapse, "/guardian/api/lapse", false, true),
    rt(RouteKind::ApiGated, "/guardian/api/gated/:id", false, true),
    rt(RouteKind::Offer, "/guardian/offer", false, true),
    rt(RouteKind::AppJs, "/guardian/app.js", true, false),
    rt(RouteKind::AppCss, "/guardian/app.css", true, false),
    rt(RouteKind::ReleaseCheck, "/guardian/wards/release-check", true, false),
    rt(RouteKind::WardsGuardians, "/guardian/wards/guardians", true, false),
    rt(RouteKind::WardsRemove, "/guardian/wards/remove", false, true),
    rt(RouteKind::WardsEmbeds, "/guardian/wards/embeds", false, true),
    rt(RouteKind::Manifest, "/guardian/manifest.webmanifest", true, false),
    rt(RouteKind::IconSvg, "/guardian/icon.svg", true, false),
];

fn express_path(path: &str) -> String {
    if path.starts_with("//") {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        path.to_owned()
    }
}

fn matches<'a>(pattern: &str, path: &'a str) -> Option<Vec<&'a str>> {
    let path = if path.len() > 1 { path.strip_suffix('/').unwrap_or(path) } else { path };
    let mut segments = path.strip_prefix('/')?.split('/');
    let mut params = Vec::new();
    for want in pattern.strip_prefix('/')?.split('/') {
        let got = segments.next()?;
        if want.starts_with(':') {
            if got.is_empty() {
                return None;
            }
            params.push(got);
        } else if !got.eq_ignore_ascii_case(want) {
            return None;
        }
    }
    segments.next().is_none().then_some(params)
}

fn find<'a>(path: &'a str) -> Option<(&'static Route, Vec<&'a str>)> {
    ROUTES.iter().find_map(|r| matches(r.pattern, path).map(|p| (r, p)))
}

/// Of `fallback` de body moet lezen: alle POST-routes van `/guardian`.
pub fn reads_body(page: &PageRequest) -> bool {
    let path = express_path(&page.path);
    ROUTES.iter().filter(|r| r.post).any(|r| matches(r.pattern, &path).is_some())
}

fn options(r: &Route) -> Reply {
    let (allow, body) = match (r.get, r.post) {
        (true, true) => ("GET,HEAD,POST", "GET,HEAD,POST"),
        (true, false) => ("GET,HEAD", "GET,HEAD"),
        (false, true) => ("POST", "POST"),
        (false, false) => ("", ""),
    };
    Reply::new().set(ALLOW, allow).send(body)
}

fn json_reply(status: StatusCode, val: Value) -> Reply {
    Reply::new().status(status).content_type("application/json; charset=utf-8").send(js::stringify(&val))
}

fn base_of(state: &AppState) -> String {
    state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned()
}

fn req_lang(state: &AppState, page: &PageRequest) -> &'static str {
    resolve_lang_with(page.session_lang.as_ref(), None, None, &state.cfg.default_lang, &page.headers)
}

fn user_id_of(page: &PageRequest) -> Option<String> {
    page.user
        .as_ref()
        .filter(|u| is_truthy(u))
        .and_then(|u| u.get("id").filter(|id| is_truthy(id)).map(js::to_js_string))
}

fn site_for_user(conn: &Connection, user_id: &str, want: &str) -> rusqlite::Result<Option<JsRow>> {
    let want = want.trim();
    if !want.is_empty()
        && let Some(s) = conn
            .query_row("SELECT * FROM sites WHERE slug = ? AND owner_id = ?", params![want, user_id], JsRow::from_row)
            .optional()?
    {
        return Ok(Some(s));
    }
    conn.query_row("SELECT * FROM sites WHERE owner_id = ? ORDER BY id LIMIT 1", [user_id], JsRow::from_row)
        .optional()
}

fn body_or_query_str(page: &PageRequest, key: &str) -> String {
    page.query
        .get(key)
        .filter(|v| is_truthy(v))
        .map(js::to_js_string)
        .or_else(|| page.body.get(key).filter(|v| is_truthy(v)).map(js::to_js_string))
        .unwrap_or_default()
}

fn body_str(page: &PageRequest, key: &str) -> String {
    page.body
        .get(key)
        .filter(|v| is_truthy(v))
        .map(js::to_js_string)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

const UI_KEYS: &[&str] = &[
    "sent", "sent_retry", "sending", "not_found", "failed", "network",
    "pending", "active", "retract", "release", "release_confirm", "open", "push_unavailable",
    "embeds_on", "embeds_off", "embeds_propose", "embeds_waiting",
    "accept", "reject", "complete", "awaiting_others", "coguard",
    "settings_title", "panel_open", "panel_close", "panel_help", "panel_help_empty",
    "panel_follow", "panel_follow_empty", "follow_out_line", "panel_posts", "panel_posts_empty",
    "panel_actions", "badge_help", "badge_follow", "badge_follow_one", "help_empty",
    "release_title", "release_effect", "release_local", "release_step_down",
    "release_last", "release_unknown", "release_yes", "release_no",
    "avail_available", "avail_away", "avail_dormant", "panel_guards", "panel_guards_remote",
    "lapse_propose", "lapse_line", "lapse_tally", "lapse_note", "lapse_agree", "lapse_disagree", "voted",
    "away_title", "away_sub", "away_week", "away_month", "away_done",
    "gated_title", "gated_line_on", "gated_line_off", "gated_agree", "gated_disagree",
    "play_propose", "play_on", "play_off",
    "prop_line", "prop_embeds", "prop_play", "prop_on", "prop_off",
    "prop_st_open", "prop_st_accepted", "prop_st_rejected", "prop_st_expired",
    "panel_guards_far",
    "gate_externalEmbeds", "gate_externalPlayback", "gate_externalThreads",
    "gate_follows", "gate_following",
    "gate_kind_setting", "gate_kind_perRequest", "gate_kind_handover",
    "gate_unknown", "gate_always", "gate_threshold", "gate_threshold_unknown",
    "gate_irreversible", "gate_waiting", "gate_blocked", "gate_propose",
    "help_pick", "help_close", "help_picked_by", "help_handled_by", "help_handled_note",
    "help_close_ask", "help_close_yes", "help_just_now", "help_hours", "help_days", "help_former_ward",
    "warn_reversible", "warn_irreversible", "warn_unknown", "warn_tally_elsewhere", "warn_decides", "warn_not_last", "warn_go", "warn_back",
    "help_archive", "help_archive_hide", "panel_history",
    "log_show", "log_hide", "evr_not_a_teapot",
    "ev_offer_rejected", "ev_offer_refused", "ev_committed", "ev_guardian_left",
    "ev_coguardian_left", "ev_gated_outcome", "ev_lapse_opened",
    "gate_propose_open", "gate_propose_close", "gate_default_off",
    "gate_images", "gate_messages", "gate_compose", "gate_replies", "gate_music", "gate_video", "gate_quoteCards", "gate_asked",
    "gate_customEmoji", "gate_publicProfile", "gate_accountMove", "gate_accountDelete", "gate_independence",
    "gate_unavailable", "gate_planned_note", "gates_summary", "gates_show", "gates_hide",
    "nav_overview", "nav_care", "nav_connect", "nav_prefs", "nav_menu", "nav_close",
    "theme_toggle", "theme_light", "theme_dark",
    "ov_sub", "ov_attention", "ov_card_access", "ov_card_open", "ov_all_protected",
    "ov_stat_care", "ov_stat_help", "ov_stat_waiting",
    "tab_action", "tab_access", "tab_feed", "tab_team",
    "action_calm_title", "action_calm_sub", "access_intro", "feed_readonly_note",
    "follow_in_line", "follow_for_ward", "gated_prop_on", "gated_prop_off",
    "status_on", "status_off", "status_default_off", "status_waiting", "status_always_guarded", "status_planned", "asked_badge",
    "cat_media", "cat_media_sub", "cat_social", "cat_social_sub", "cat_network", "cat_network_sub",
    "cat_account", "cat_account_sub", "cat_planned", "cat_planned_sub",
    "desc_images", "desc_music", "desc_video", "desc_externalEmbeds", "desc_externalPlayback",
    "desc_compose", "desc_replies", "desc_messages", "desc_externalThreads", "desc_quoteCards",
    "desc_customEmoji", "desc_follows", "desc_following", "desc_accountMove", "desc_accountDelete",
    "desc_publicProfile", "desc_independence",
    "wards_title", "wards_empty", "adopt_title", "adopt_sub", "adopt_label", "adopt_btn",
    "pending_title", "pending_sub", "push_title", "push_sub", "push_on", "push_off",
    "help_title", "help_sub",
];

fn ui_strings(lang: &str) -> Value {
    let mut m = Map::new();
    for k in UI_KEYS {
        m.insert((*k).to_owned(), json!(t(lang, &format!("guardian.{k}"), &[])));
    }
    m.insert("wave".into(), json!(t(lang, "guardian.wave", &[])));
    m.insert("waved".into(), json!(t(lang, "guardian.waved", &[])));
    Value::Object(m)
}

fn ward_gate_setting(conn: &Connection, base: &str, uri: &str, col: &str) -> Option<bool> {
    if base.is_empty() || !uri.starts_with(&format!("{base}/")) {
        return None;
    }
    let slug = uri.trim().trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty())?;
    let sql = if col == "external_playback" {
        "SELECT external_playback FROM sites WHERE slug = ?"
    } else {
        "SELECT external_embeds FROM sites WHERE slug = ?"
    };
    let val: Option<i64> = conn.query_row(sql, [slug], |r| r.get::<_, Option<i64>>(0)).optional().ok().flatten().flatten();
    Some(val == Some(1))
}

fn dashboard_state(conn: &Connection, state: &AppState, slug: &str, lang: &'static str) -> Value {
    let base = base_of(state);
    let me = actor_id(&base, slug);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let tz_str = settings::get(conn, "timezone", "").unwrap_or_default();
    let tz = zone(&tz_str).unwrap_or_else(|_| jiff::tz::TimeZone::system());

    let help_items: Vec<Value> = help_items_for(conn, slug, 50)
        .into_iter()
        .map(|(r, st)| {
            let mut m = Map::new();
            for col in [
                "object_uri", "note_url", "actor_uri", "actor_name", "actor_handle", "actor_icon",
                "content", "published", "created_at", "emoji_json", "actor_emoji_json",
                "media_json", "quote_json", "embed_json",
            ] {
                m.insert(col.into(), sql_json(r.value(col)));
            }
            let nb = Value::Object(m.clone());
            let stamp = r.value("published").clone();
            let stamp_val = if is_truthy(&sql_json(&stamp)) { sql_json(&stamp) } else { sql_json(r.value("created_at")) };
            m.insert("state".into(), st);
            m.insert("body_html".into(), json!(render_note_body(state, &nb, lang)));
            m.insert(
                "name_html".into(),
                json!(emoji_name(&sql_json(r.value("actor_name")), &sql_json(r.value("actor_emoji_json")))),
            );
            m.insert("when_text".into(), json!(format_date_time(&stamp_val, &tz)));
            Value::Object(m)
        })
        .collect();

    let mut prof_map: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    if let Ok(mut st) = conn.prepare("SELECT actor_uri, name, icon FROM ap_following WHERE slug = ?")
        && let Ok(rs) = st.query_map([slug], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)))
    {
        for (u, n, i) in rs.flatten() {
            prof_map.insert(u, (n.filter(|s| !s.is_empty()), i.filter(|s| !s.is_empty())));
        }
    }

    let wards: Vec<Value> = list_ward_rows(conn, slug)
        .into_iter()
        .map(|w| {
            let uri = w.str("other_uri").unwrap_or_default();
            let (dn, av) = prof_map.get(&uri).cloned().unwrap_or((None, None));
            let mut m = Map::new();
            m.insert("id".into(), sql_json(w.value("id")));
            m.insert("slug".into(), sql_json(w.value("slug")));
            m.insert("role".into(), sql_json(w.value("role")));
            m.insert("other_uri".into(), sql_json(w.value("other_uri")));
            m.insert("other_handle".into(), sql_json(w.value("other_handle")));
            m.insert("status".into(), sql_json(w.value("status")));
            m.insert("offer_id".into(), sql_json(w.value("offer_id")));
            m.insert("created_at".into(), sql_json(w.value("created_at")));
            m.insert("display_name".into(), dn.map_or(Value::Null, Value::String));
            m.insert("avatar_url".into(), av.map_or(Value::Null, Value::String));
            m.insert("embeds".into(), ward_gate_setting(conn, &base, &uri, "external_embeds").map_or(Value::Null, Value::Bool));
            m.insert("playback".into(), ward_gate_setting(conn, &base, &uri, "external_playback").map_or(Value::Null, Value::Bool));
            m.insert(
                "guardians".into(),
                ward_guardian_statuses(conn, &base, &uri, now_ms).map_or(Value::Null, Value::Array),
            );
            m.insert("proposals".into(), Value::Array(list_gated_sent(conn, slug, &uri, now_ms)));
            m.insert("gates".into(), Value::Array(ward_gates(conn, &base, slug, &uri)));
            Value::Object(m)
        })
        .collect();

    let offers = offers_collection(conn, &format!("{me}/queues/offers"), slug, &me, now_ms)
        .get("orderedItems")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let lapses = lapse_queue_items(conn, slug, &me, now_ms);
    let gated_reviews = list_gated_reviews(conn, slug);

    json!({
        "site": slug,
        "me": me,
        "wards": wards,
        "offers": offers,
        "lapses": lapses,
        "gatedReviews": gated_reviews,
        "help": help_items,
        "strings": ui_strings(lang),
    })
}

async fn load_site_and_user(state: &AppState, page: &PageRequest) -> Result<(String, JsRow, JsRow), Reply> {
    if let Some(r) = require_auth_page(page) {
        return Err(r);
    }
    let Some(uid) = user_id_of(page) else {
        return Err(require_auth_page(page).unwrap_or_else(|| json_reply(StatusCode::NOT_FOUND, json!({ "error": "no_site" }))));
    };
    let want = body_or_query_str(page, "site");
    let found = state
        .db
        .run(move |conn| {
            let site = site_for_user(conn, &uid, &want)?;
            let user = conn.query_row("SELECT * FROM users WHERE id = ?", [&uid], JsRow::from_row).optional()?;
            Ok((site, user))
        })
        .await
        .map_err(|_| json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": "db" })))?;
    match found {
        (Some(s), Some(u)) => Ok((s.str("slug").unwrap_or_default(), s, u)),
        _ => Err(json_reply(StatusCode::NOT_FOUND, json!({ "error": "no_site" }))),
    }
}

async fn load_site(state: &AppState, page: &PageRequest) -> Result<(String, JsRow), Reply> {
    let (sl, site, _) = load_site_and_user(state, page).await?;
    Ok((sl, site))
}

/// Alle `/guardian`-routes, behalve onder PAP (`None` als niet gematcht).
pub async fn handle(state: &AppState, page: &PageRequest) -> Option<Response> {
    let path = express_path(&page.path);
    let (route, raw_params) = find(&path)?;
    let collapsed;
    let page = if path != page.path {
        collapsed = PageRequest { path: path.clone(), ..page.clone() };
        &collapsed
    } else {
        page
    };
    let mut params = Vec::with_capacity(raw_params.len());
    for r in raw_params {
        match js::decode_uri_component(r) {
            Some(p) => params.push(p),
            None => return Some(bad_param(&state.cfg, r).finish(&page.method, &page.headers)),
        }
    }
    let id = params.into_iter().next().unwrap_or_default();
    let method = &page.method;
    if *method == Method::OPTIONS {
        return Some(options(route).finish(method, &page.headers));
    }
    let read = (*method == Method::GET || *method == Method::HEAD) && route.get;
    let post = *method == Method::POST && route.post;

    match route.kind {
        RouteKind::Page if read => Some(page_html(state, page).await),
        RouteKind::ApiState if read => Some(api_state(state, page).await),
        RouteKind::ApiFeed if read => Some(api_feed(state, page).await),
        RouteKind::ApiFollowRequests if read => Some(api_follow_requests(state, page).await),
        RouteKind::ApiEvents if read => Some(api_events(state, page).await),
        RouteKind::ApiFollowPost if post => Some(api_follow_post(state, page, id).await),
        RouteKind::ApiOutgoingFollowPost if post => Some(api_outgoing_follow_post(state, page, id).await),
        RouteKind::ApiWave if post => Some(api_wave(state, page).await),
        RouteKind::ApiHelp if post => Some(api_help(state, page, id).await),
        RouteKind::Adopt if post => Some(adopt(state, page).await),
        RouteKind::ApiAway if post => Some(api_away(state, page).await),
        RouteKind::ApiLapse if post => Some(api_lapse(state, page).await),
        RouteKind::ApiGated if post => Some(api_gated(state, page, id).await),
        RouteKind::Offer if post => Some(offer(state, page).await),
        RouteKind::AppJs if read => pwa_asset(state, page, "js/guardian.js", "application/javascript; charset=utf-8").await,
        RouteKind::AppCss if read => pwa_asset(state, page, "css/guardian.css", "text/css; charset=utf-8").await,
        RouteKind::ReleaseCheck if read => Some(wards_release_check(state, page).await),
        RouteKind::WardsGuardians if read => Some(wards_guardians(state, page).await),
        RouteKind::WardsRemove if post => Some(wards_remove(state, page).await),
        RouteKind::WardsEmbeds if post => Some(wards_embeds(state, page).await),
        RouteKind::Manifest if read => Some(manifest(state, page).await),
        RouteKind::IconSvg if read => Some(icon_svg().finish(method, &page.headers)),
        _ => None,
    }
}

async fn page_html(state: &AppState, page: &PageRequest) -> Response {
    if let Some(r) = require_auth_page(page) {
        return r.finish(&page.method, &page.headers);
    }
    let Some(uid) = user_id_of(page) else {
        return Reply::new().status(StatusCode::NOT_FOUND).send("No site for this account.").finish(&page.method, &page.headers);
    };
    let want = body_or_query_str(page, "site");
    let lang = req_lang(state, page);
    let st = state.clone();
    let p = page.clone();
    let res = state
        .db
        .run(move |conn| {
            let Some(site) = site_for_user(conn, &uid, &want)? else {
                return Ok(Reply::new().status(StatusCode::NOT_FOUND).send("No site for this account."));
            };
            let slug = site.str("slug").unwrap_or_default();
            let mut sites_list = Vec::new();
            let mut stmt = conn.prepare("SELECT slug, title FROM sites WHERE owner_id = ? ORDER BY id")?;
            for row in stmt.query_map([&uid], row_object)? {
                sites_list.push(Value::Object(row?));
            }
            let dstate = dashboard_state(conn, &st, &slug, lang);
            let mut ctx: BTreeMap<String, minijinja::Value> = BTreeMap::new();
            ctx.insert("state".into(), view::value(&dstate));
            ctx.insert("sites".into(), view::value(&Value::Array(sites_list)));
            ctx.insert("lang".into(), minijinja::Value::from(lang));
            ctx.insert("t".into(), view::translator(lang));
            ctx.insert("cspNonce".into(), minijinja::Value::from(p.nonce.clone()));
            let Ok(tpl) = st.views.get_template("pages/guardian.html") else {
                return Ok(Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("Internal Server Error"));
            };
            match tpl.render(minijinja::Value::from(ctx)) {
                Ok(html) => Ok(Reply::new().send(inject_csp_nonce(&html, &p.nonce))),
                Err(e) => {
                    tracing::error!("[guardian] render error: {e:#}");
                    Ok(Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR).send("Internal Server Error"))
                }
            }
        })
        .await;
    respond(state, res, &page.method, &page.headers)
}

async fn api_state(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let lang = req_lang(state, page);
    let wacht_s = (js::parse_int(&body_or_query_str(page, "wait")).max(0.0).min(50.0)) as u64;
    let inm = page.header("if-none-match");

    let build = |conn: &Connection| -> rusqlite::Result<Value> { Ok(dashboard_state(conn, state, &slug, lang)) };
    let st = state.clone();
    let sl = slug.clone();
    let cur = state.db.run(move |conn| Ok(dashboard_state(conn, &st, &sl, lang))).await;
    let Ok(val) = cur else {
        return respond(state, cur.map(|_| unreachable!()), &page.method, &page.headers);
    };
    let _ = build;
    let now_etag = etag_for(&js::stringify(&val));
    if wacht_s == 0 || inm.as_deref() != Some(now_etag.as_str()) {
        return send_maybe_304(&page.headers, &val, Some("application/json"), None).finish(&page.method, &page.headers);
    }

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(wacht_s);
    let mut final_val = val;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let step = (deadline - now).min(std::time::Duration::from_millis(500));
        tokio::time::sleep(step).await;
        let st = state.clone();
        let sl = slug.clone();
        let Ok(next_val) = state.db.run(move |conn| Ok(dashboard_state(conn, &st, &sl, lang))).await else {
            break;
        };
        if etag_for(&js::stringify(&next_val)) != now_etag {
            final_val = next_val;
            break;
        }
    }
    send_maybe_304(&page.headers, &final_val, Some("application/json"), None).finish(&page.method, &page.headers)
}

async fn api_feed(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let lang = req_lang(state, page);
    let base = base_of(state);
    let st = state.clone();
    let sl = slug.clone();
    let b_c = base.clone();
    let missing: Vec<String> = state
        .db
        .run(move |conn| {
            let wards = list_wards(conn, &sl);
            let mut m = Vec::new();
            for w in &wards {
                let already = conn
                    .query_row("SELECT 1 FROM ap_following WHERE slug = ? AND actor_uri = ?", params![sl, w], |_| Ok(()))
                    .is_ok();
                if !already {
                    m.push(w.clone());
                }
            }
            Ok(m)
        })
        .await
        .unwrap_or_default();
    if !missing.is_empty() {
        let mut remote = Vec::new();
        for w in missing {
            if !b_c.is_empty() && w.starts_with(&b_c) {
                let _ = crate::ap::following::follow_actor(&st, &b_c, &slug, &w, false, false).await;
                let st_bg = st.clone();
                let sl_bg = slug.clone();
                let b_bg = b_c.clone();
                tokio::spawn(async move {
                    crate::ap::cards::backfill_from_outbox(&st_bg, &b_bg, &sl_bg, &w, 20).await;
                });
            } else {
                remote.push(w);
            }
        }
        if !remote.is_empty() {
            let st_bg = st.clone();
            let sl_bg = slug.clone();
            let b_bg = b_c.clone();
            tokio::spawn(async move {
                for w in remote {
                    let _ = crate::ap::following::follow_actor(&st_bg, &b_bg, &sl_bg, &w, false, false).await;
                    crate::ap::cards::backfill_from_outbox(&st_bg, &b_bg, &sl_bg, &w, 20).await;
                }
            });
        }
    }
    let st = state.clone();
    let sl = slug.clone();
    let res = state
        .db
        .run(move |conn| {
            let ward_set: HashSet<String> = list_wards(conn, &sl).into_iter().collect();
            let tz_str = settings::get(conn, "timezone", "").unwrap_or_default();
            let tz = zone(&tz_str).unwrap_or_else(|_| jiff::tz::TimeZone::system());
            let items: Vec<Value> = get_timeline(conn, st.cfg.pap, &sl, 60, 0)
                .into_iter()
                .filter(|p| p.str("author_uri").is_some_and(|au| ward_set.contains(&au)))
                .map(|p| {
                    let mut m = Map::new();
                    for col in ["content", "emoji_json", "media_json", "quote_json", "embed_json", "cw"] {
                        m.insert(col.into(), sql_json(p.value(col)));
                    }
                    let nb = Value::Object(m);
                    let media = match p.str("media_json").as_deref().and_then(|s| serde_json::from_str::<Value>(s).ok()) {
                        Some(Value::Array(a)) => Value::Array(a),
                        _ => json!([]),
                    };
                    let stamp = if is_truthy(&sql_json(p.value("published"))) {
                        sql_json(p.value("published"))
                    } else {
                        sql_json(p.value("created_at"))
                    };
                    let author = p
                        .str("author_handle")
                        .filter(|s| !s.is_empty())
                        .or_else(|| p.str("author_name").filter(|s| !s.is_empty()))
                        .unwrap_or_else(|| p.str("author_uri").unwrap_or_default());
                    json!({
                        "id": sql_json(p.value("id")),
                        "author": author,
                        "authorUri": sql_json(p.value("author_uri")),
                        "authorName": sql_json(p.value("author_name")),
                        "authorIcon": sql_json(p.value("author_icon")),
                        "content": sql_json(p.value("content")),
                        "url": sql_json(p.value("url")),
                        "published": stamp,
                        "when_text": format_date_time(&stamp, &tz),
                        "cw": if is_truthy(&sql_json(p.value("cw"))) { sql_json(p.value("cw")) } else { Value::Null },
                        "media": media,
                        "body_html": render_note_body(&st, &nb, lang),
                    })
                })
                .collect();
            Ok(json_reply(StatusCode::OK, json!({ "items": items, "following": ward_set.len() })))
        })
        .await;
    respond(state, res, &page.method, &page.headers)
}

async fn api_follow_requests(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let base = base_of(state);
    let host = url::Url::parse(&base).ok().map(|u| crate::http::request::url_host(&u)).unwrap_or_default();
    let res = state
        .db
        .run(move |conn| {
            let mut items = Vec::new();
            for w_uri in list_wards(conn, &slug) {
                if !w_uri.starts_with(&base) {
                    continue;
                }
                let Some(w_slug) = w_uri.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()) else {
                    continue;
                };
                for f in list_follows_for_ward(conn, w_slug) {
                    let follower = f
                        .str("follower_handle")
                        .filter(|s| !s.is_empty())
                        .or_else(|| f.str("follower_name").filter(|s| !s.is_empty()))
                        .unwrap_or_else(|| f.str("follower_uri").unwrap_or_default());
                    items.push(json!({
                        "id": sql_json(f.value("id")),
                        "direction": "incoming",
                        "ward": format!("@{w_slug}@{host}"),
                        "wardUri": w_uri,
                        "follower": follower,
                        "followerIcon": sql_json(f.value("follower_icon")),
                        "remote": false,
                        "created": sql_json(f.value("created_at")),
                    }));
                }
                for o in list_outgoing_for_ward(conn, w_slug) {
                    let target = o
                        .str("target_handle")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| o.str("target_uri").unwrap_or_default());
                    items.push(json!({
                        "id": sql_json(o.value("id")),
                        "direction": "outgoing",
                        "ward": format!("@{w_slug}@{host}"),
                        "wardUri": w_uri,
                        "target": target,
                        "remote": false,
                        "created": sql_json(o.value("created_at")),
                    }));
                }
            }
            for rev in list_follow_reviews(conn, &slug) {
                let ward_uri = rev.str("ward_uri").unwrap_or_default();
                let ward_name = url::Url::parse(&ward_uri)
                    .ok()
                    .map(|u| {
                        let sl = u.path().trim_end_matches('/').rsplit('/').next().unwrap_or("");
                        format!("@{sl}@{}", crate::http::request::url_host(&u))
                    })
                    .unwrap_or_else(|| ward_uri.clone());
                let uitgaand = rev.str("direction").as_deref() == Some("outgoing");
                let mut m = Map::new();
                m.insert("id".into(), sql_json(rev.value("id")));
                m.insert("direction".into(), json!(if uitgaand { "outgoing" } else { "incoming" }));
                m.insert("ward".into(), json!(ward_name));
                m.insert("wardUri".into(), json!(ward_uri));
                if !uitgaand {
                    let f = rev
                        .str("follower_handle")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| rev.str("follower_uri").unwrap_or_default());
                    m.insert("follower".into(), json!(f));
                    m.insert("followerIcon".into(), sql_json(rev.value("follower_icon")));
                } else {
                    let t_val = rev
                        .str("target_handle")
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| rev.str("target_uri").unwrap_or_default());
                    m.insert("target".into(), json!(t_val));
                }
                m.insert("remote".into(), json!(true));
                m.insert("created".into(), sql_json(rev.value("created_at")));
                items.push(Value::Object(m));
            }
            Ok(json_reply(StatusCode::OK, json!({ "items": items })))
        })
        .await;
    respond(state, res, &page.method, &page.headers)
}

async fn api_events(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let res = state
        .db
        .run(move |conn| Ok(json_reply(StatusCode::OK, json!({ "items": list_guardian_events(conn, &slug, 50) }))))
        .await;
    respond(state, res, &page.method, &page.headers)
}

async fn api_follow_post(state: &AppState, page: &PageRequest, id: String) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let base = base_of(state);
    let me = actor_id(&base, &slug);
    let decision = if body_str(page, "decision") == "reject" { "reject" } else { "approve" };

    let sl = slug.clone();
    let id_c = id.clone();
    let review = state.db.run(move |conn| Ok(get_follow_review(conn, &sl, &id_c))).await.ok().flatten();
    if let Some(rev) = review {
        let ok = send_follow_decision(
            state,
            &base,
            &slug,
            &id,
            &rev.str("ward_uri").unwrap_or_default(),
            rev.str("ward_inbox").as_deref(),
            &rev.str("follower_uri").unwrap_or_default(),
            rev.str("follow_json").as_deref(),
            decision,
        )
        .await;
        if !ok {
            return json_reply(StatusCode::BAD_GATEWAY, json!({ "error": "delivery" })).finish(&page.method, &page.headers);
        }
        let sl = slug.clone();
        let id_c = id.clone();
        let _ = state.db.run(move |conn| { remove_follow_review(conn, &sl, &id_c); Ok(()) }).await;
        let out = if decision == "reject" { "rejected" } else { "sent" };
        return json_reply(StatusCode::OK, json!({ "ok": true, "outcome": out })).finish(&page.method, &page.headers);
    }

    let now_ms = jiff::Timestamp::now().as_millisecond();
    let id_c = id.clone();
    let me_c = me.clone();
    let step = state
        .db
        .run(move |conn| {
            let Some(pending) = follows_get_pending(conn, &id_c) else {
                return Ok(Err((StatusCode::NOT_FOUND, "gone")));
            };
            let ws = pending.str("ward_slug").unwrap_or_default();
            let all_g: Vec<String> = list_guardians(conn, &ws).into_iter().map(|(u, _)| u).collect();
            if !all_g.iter().any(|g| g == &me_c) {
                return Ok(Err((StatusCode::FORBIDDEN, "not_a_guardian")));
            }
            one_answer(conn, &me_c, now_ms);
            let avail = available_set(conn, &ws, &all_g, now_ms);
            let (outcome, row) = follows_decide(conn, &id_c, &me_c, decision, &avail);
            Ok(Ok((outcome, row)))
        })
        .await;
    match step {
        Ok(Ok((outcome, row))) => {
            if let Some(ref f) = row {
                if outcome == "approved" {
                    accept_gated_follow(state, &base, f).await;
                    let fid = f.str("id").unwrap_or_default();
                    let _ = state.db.run(move |conn| { follows_remove(conn, &fid); Ok(()) }).await;
                } else if outcome == "rejected" {
                    reject_gated_follow(state, &base, f).await;
                    let fid = f.str("id").unwrap_or_default();
                    let _ = state.db.run(move |conn| { follows_remove(conn, &fid); Ok(()) }).await;
                }
            }
            json_reply(StatusCode::OK, json!({ "ok": true, "outcome": outcome })).finish(&page.method, &page.headers)
        }
        Ok(Err((st, msg))) => json_reply(st, json!({ "error": msg })).finish(&page.method, &page.headers),
        Err(_) => json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": "db" })).finish(&page.method, &page.headers),
    }
}

async fn api_outgoing_follow_post(state: &AppState, page: &PageRequest, id: String) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let base = base_of(state);
    let me = actor_id(&base, &slug);
    let decision = if body_str(page, "decision") == "reject" { "reject" } else { "approve" };
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let id_c = id.clone();
    let me_c = me.clone();
    let step = state
        .db
        .run(move |conn| {
            let Some(pending) = outgoing_get_pending(conn, &id_c) else {
                return Ok(Err((StatusCode::NOT_FOUND, "gone")));
            };
            let ws = pending.str("ward_slug").unwrap_or_default();
            let all_g: Vec<String> = list_guardians(conn, &ws).into_iter().map(|(u, _)| u).collect();
            if !all_g.iter().any(|g| g == &me_c) {
                return Ok(Err((StatusCode::FORBIDDEN, "not_a_guardian")));
            }
            one_answer(conn, &me_c, now_ms);
            let avail = available_set(conn, &ws, &all_g, now_ms);
            let (outcome, row) = outgoing_decide(conn, &id_c, &me_c, decision, &avail);
            Ok(Ok((outcome, row)))
        })
        .await;
    match step {
        Ok(Ok((outcome, row))) => {
            if outcome == "approved"
                && let Some(f) = row
            {
                let ws = f.str("ward_slug").unwrap_or_default();
                let tu = f.str("target_uri").unwrap_or_default();
                if perform_approved_follow(state, &base, &ws, &tu).await.is_err() {
                    return json_reply(StatusCode::BAD_GATEWAY, json!({ "error": "delivery", "outcome": outcome }))
                        .finish(&page.method, &page.headers);
                }
            }
            json_reply(StatusCode::OK, json!({ "ok": true, "outcome": outcome })).finish(&page.method, &page.headers)
        }
        Ok(Err((st, msg))) => json_reply(st, json!({ "error": msg })).finish(&page.method, &page.headers),
        Err(_) => json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": "db" })).finish(&page.method, &page.headers),
    }
}

async fn api_wave(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let ward_uri = body_str(page, "ward");
    let sl = slug.clone();
    let wu = ward_uri.clone();
    let is_ward = state
        .db
        .run(move |conn| Ok(!wu.is_empty() && list_wards(conn, &sl).into_iter().any(|w| w == wu)))
        .await
        .unwrap_or(false);
    if !is_ward {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "not_your_ward" })).finish(&page.method, &page.headers);
    }
    let text_raw = body_str(page, "text");
    let clipped: String = js::slice_utf16(&text_raw, 200).to_owned();
    let text = if clipped.is_empty() { "👋 thinking of you" } else { &clipped };
    let base = base_of(state);
    match deliver_direct_note(state, &base, &slug, &[ward_uri], text, None, None, None, &[], false, true, None, None, None).await {
        Some((_, _, delivered)) => json_reply(StatusCode::OK, json!({ "ok": true, "delivered": delivered })).finish(&page.method, &page.headers),
        None => json_reply(StatusCode::BAD_GATEWAY, json!({ "error": "delivery" })).finish(&page.method, &page.headers),
    }
}

async fn api_help(state: &AppState, page: &PageRequest, kind_param: String) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let kind = if kind_param == "handled" { "handled" } else { "pickup" };
    let note_uri = body_str(page, "note");
    let ward_uri = body_str(page, "ward");
    let low = note_uri.to_ascii_lowercase();
    if note_uri.is_empty() || (!low.starts_with("http://") && !low.starts_with("https://")) {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "no_note" })).finish(&page.method, &page.headers);
    }
    let base = base_of(state);
    let me = actor_id(&base, &slug);
    let sl = slug.clone();
    let wu = ward_uri.clone();
    let nu = note_uri.clone();
    let me_c = me.clone();
    let is_ward = state
        .db
        .run(move |conn| {
            if !list_wards(conn, &sl).into_iter().any(|w| w == wu) {
                return Ok(false);
            }
            let handle = crate::ap::actor::derive_handle(&me_c);
            help_record(conn, &nu, &me_c, kind, Some(&handle));
            Ok(true)
        })
        .await
        .unwrap_or(false);
    if !is_ward {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "not_your_ward" })).finish(&page.method, &page.headers);
    }
    let others = crate::ap::guardianship::existing_guardians_of(state, &base, &ward_uri).await;
    let mut recipients = vec![ward_uri];
    recipients.extend(others);
    recipients.retain(|u| !u.is_empty() && u != &me);
    let text = if kind == "handled" { "Deze hulpvraag is afgehandeld." } else { "Ik kijk hiernaar." };
    let hm = Some(crate::ap::publish::HelpMark { kind, note_uri: &note_uri });
    let delivered = deliver_direct_note(state, &base, &slug, &recipients, text, None, None, None, &[], false, false, None, None, hm)
        .await
        .map_or(0, |(_, _, d)| d);
    json_reply(StatusCode::OK, json!({ "ok": true, "delivered": delivered, "recipients": recipients.len() }))
        .finish(&page.method, &page.headers)
}

async fn adopt(state: &AppState, page: &PageRequest) -> Response {
    let (slug, site, user) = match load_site_and_user(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let handle = body_str(page, "handle");
    if handle.is_empty() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "empty_handle" })).finish(&page.method, &page.headers);
    }
    let base = base_of(state);
    let low = handle.to_ascii_lowercase();
    let ward_uri = if low.starts_with("http://") || low.starts_with("https://") {
        Some(handle)
    } else {
        webfinger_resolve(&state.cfg, &handle).await
    };
    let Some(ward_uri) = ward_uri else {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "not_found" })).finish(&page.method, &page.headers);
    };
    let me = actor_id(&base, &slug);
    let act = json!({
        "type": "Offer",
        "object": { "type": "Relationship", "subject": ward_uri, "relationship": "shaer:Guardian", "object": me },
    });
    let r = ingest_outbox_activity(state, &base, &site, &user, &act).await;
    if r.status >= 400 && r.status != 502 {
        let sc = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return json_reply(sc, json!({ "error": r.error.unwrap_or_else(|| "offer_failed".into()) }))
            .finish(&page.method, &page.headers);
    }
    json_reply(StatusCode::OK, json!({ "ok": true, "ward": ward_uri, "delivered": r.delivered != Some(false) }))
        .finish(&page.method, &page.headers)
}

async fn api_away(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let days_raw = page.body.get("days").map(js::to_js_string).unwrap_or_default();
    let n = js::parse_int(&days_raw);
    if n.is_nan() || n <= 0.0 {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "away_needs_an_end" })).finish(&page.method, &page.headers);
    }
    let days = (n as i64).clamp(1, 365);
    let sl = slug.clone();
    let wards = state.db.run(move |conn| Ok(list_wards(conn, &sl))).await.unwrap_or_default();
    if wards.is_empty() {
        return json_reply(StatusCode::CONFLICT, json!({ "error": "no_wards" })).finish(&page.method, &page.headers);
    }
    let until = jiff::Timestamp::now().as_millisecond() + days * 24 * 3600 * 1000;
    let d = jiff::Timestamp::from_millisecond(until)
        .ok()
        .map(|ts| ts.to_zoned(jiff::tz::TimeZone::system()))
        .map(|z| format!("{}-{}-{}", z.day(), z.month(), z.year()))
        .unwrap_or_default();
    let lang = req_lang(state, page);
    let text = t(lang, "guardian.away_msg", &[("date".into(), d)]);
    let base = base_of(state);
    match deliver_direct_note(state, &base, &slug, &wards, &text, None, None, None, &[], false, false, Some(until), None, None).await {
        Some((id, _, _)) if !id.is_empty() => json_reply(StatusCode::OK, json!({ "ok": true, "until": until })).finish(&page.method, &page.headers),
        _ => json_reply(StatusCode::BAD_GATEWAY, json!({ "error": "away_failed" })).finish(&page.method, &page.headers),
    }
}

async fn api_lapse(state: &AppState, page: &PageRequest) -> Response {
    let (slug, site, user) = match load_site_and_user(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let ward = body_str(page, "ward");
    let target = body_str(page, "target");
    if ward.is_empty() || target.is_empty() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "missing_ward_or_target" })).finish(&page.method, &page.headers);
    }
    let sl = slug.clone();
    let w_s = ward.clone();
    let is_ward = state.db.run(move |conn| Ok(list_wards(conn, &sl).into_iter().any(|w| w == w_s))).await.unwrap_or(false);
    if !is_ward {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "not_my_ward" })).finish(&page.method, &page.headers);
    }
    let base = base_of(state);
    let act = json!({
        "type": "Offer",
        "object": { "type": "shaer:Lapse", "shaer:ward": ward, "object": target },
    });
    let r = ingest_outbox_activity(state, &base, &site, &user, &act).await;
    if r.status >= 400 {
        let sc = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return json_reply(sc, json!({ "error": r.error.unwrap_or_else(|| "lapse_failed".into()) })).finish(&page.method, &page.headers);
    }
    json_reply(StatusCode::OK, json!({ "ok": true, "lapse": r.id })).finish(&page.method, &page.headers)
}

async fn api_gated(state: &AppState, page: &PageRequest, id: String) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let sl = slug.clone();
    let id_c = id.clone();
    let review = state.db.run(move |conn| Ok(get_gated_review(conn, &sl, &id_c))).await.ok().flatten();
    let Some(rev) = review else {
        return json_reply(StatusCode::NOT_FOUND, json!({ "error": "gone" })).finish(&page.method, &page.headers);
    };
    let agree = body_str(page, "answer") != "reject";
    let base = base_of(state);
    let me = actor_id(&base, &slug);
    let ward_uri = rev.str("ward_uri").unwrap_or_default();
    let rev_id = rev.str("id").unwrap_or(id);
    let activity = json!({
        "id": format!("{me}#gated-{}", jiff::Timestamp::now().as_millisecond()),
        "type": if agree { "Accept" } else { "Reject" },
        "actor": me,
        "to": [ward_uri],
        "object": rev_id,
    });
    if !deliver_to_actor(state, &base, &slug, &ward_uri, activity).await {
        return json_reply(StatusCode::BAD_GATEWAY, json!({ "error": "delivery" })).finish(&page.method, &page.headers);
    }
    let sl = slug.clone();
    let rid_c = rev_id;
    let _ = state.db.run(move |conn| { remove_gated_review(conn, &sl, &rid_c); Ok(()) }).await;
    json_reply(StatusCode::OK, json!({ "ok": true, "answer": if agree { "accept" } else { "reject" } }))
        .finish(&page.method, &page.headers)
}

async fn offer(state: &AppState, page: &PageRequest) -> Response {
    let (_, site, user) = match load_site_and_user(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let offer_id = body_str(page, "offer");
    if offer_id.is_empty() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "empty_offer" })).finish(&page.method, &page.headers);
    }
    let answer = if body_str(page, "answer") == "reject" { "Reject" } else { "Accept" };
    let base = base_of(state);
    let r = ingest_outbox_activity(state, &base, &site, &user, &json!({ "type": answer, "object": offer_id })).await;
    if r.status >= 400 {
        let sc = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return json_reply(sc, json!({ "error": r.error.unwrap_or_else(|| "answer_failed".into()) }))
            .finish(&page.method, &page.headers);
    }
    json_reply(
        StatusCode::OK,
        json!({ "ok": true, "committed": r.committed == Some(true), "readyToCommit": r.ready_to_commit == Some(true) }),
    )
    .finish(&page.method, &page.headers)
}

async fn pwa_asset(state: &AppState, page: &PageRequest, rel: &str, ctype: &str) -> Option<Response> {
    let file = state.cfg.assets_dir.join(rel);
    let preset = vec![
        (CACHE_CONTROL, "no-cache".to_owned()),
        (CONTENT_TYPE, ctype.to_owned()),
    ];
    send_single_file(&page.method, &page.headers, &file, preset).await
}

async fn wards_release_check(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let uri = body_or_query_str(page, "uri").trim().to_owned();
    if uri.is_empty() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "empty_uri" })).finish(&page.method, &page.headers);
    }
    let base = base_of(state);
    let sl = slug.clone();
    let u_s = uri.clone();
    let check = state
        .db
        .run(move |conn| {
            if !list_wards(conn, &sl).into_iter().any(|w| w == u_s) {
                return Ok(None);
            }
            let local = !base.is_empty() && u_s.starts_with(&format!("{base}/"));
            let g_count = if local {
                let ws = u_s.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                Some(list_guardians(conn, ws).len())
            } else {
                None
            };
            Ok(Some((local, g_count)))
        })
        .await;
    let Ok(Some((local, local_count))) = check else {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "not_my_ward" })).finish(&page.method, &page.headers);
    };
    let guardians = if local {
        local_count
    } else {
        fetch_actor(state, &base_of(state), &uri, &[slug], "release_check").await.map(|doc| {
            match doc.get("shaer:guardians") {
                Some(Value::Array(a)) => a.len(),
                Some(Value::String(_)) => 1,
                Some(Value::Object(o)) => o.get("items").and_then(Value::as_array).map_or(0, Vec::len),
                _ => 0,
            }
        })
    };
    let last = guardians.map(|g| g <= 1);
    json_reply(StatusCode::OK, json!({ "guardians": guardians, "last": last, "local": local })).finish(&page.method, &page.headers)
}

async fn wards_guardians(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let uri = body_or_query_str(page, "uri").trim().to_owned();
    let base = base_of(state);
    let now_ms = jiff::Timestamp::now().as_millisecond();
    let sl = slug.clone();
    let u_s = uri.clone();
    let local_res = state
        .db
        .run(move |conn| {
            if !list_wards(conn, &sl).into_iter().any(|w| w == u_s) {
                return Ok(None);
            }
            Ok(Some(ward_guardian_statuses(conn, &base, &u_s, now_ms)))
        })
        .await;
    let Ok(Some(maybe_local)) = local_res else {
        return json_reply(StatusCode::FORBIDDEN, json!({ "error": "not_my_ward" })).finish(&page.method, &page.headers);
    };
    if let Some(guardians) = maybe_local {
        return json_reply(StatusCode::OK, json!({ "local": true, "guardians": guardians })).finish(&page.method, &page.headers);
    }
    let doc = fetch_actor(state, &base_of(state), &uri, &[slug], "wards_guardians").await;
    let raw_g = doc.as_ref().and_then(|d| d.get("shaer:guardians")).cloned();
    let list: Vec<Value> = match raw_g {
        Some(Value::Object(o)) => o.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
        Some(Value::Array(a)) => a,
        Some(Value::String(s)) => vec![Value::String(s)],
        _ => vec![],
    };
    let guardians: Vec<Value> = list
        .into_iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .map(|u| {
            let handle = url::Url::parse(&u)
                .ok()
                .map(|p| {
                    let s = p.path().trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    format!("@{s}@{}", crate::http::request::url_host(&p))
                })
                .unwrap_or_else(|| u.clone());
            json!({ "uri": u, "handle": handle })
        })
        .collect();
    json_reply(StatusCode::OK, json!({ "local": false, "guardians": guardians })).finish(&page.method, &page.headers)
}

async fn wards_remove(state: &AppState, page: &PageRequest) -> Response {
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let uri = body_str(page, "uri");
    if uri.is_empty() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "empty_uri" })).finish(&page.method, &page.headers);
    }
    let base = base_of(state);
    let (status, out) = end_guardianship(state, &base, &slug, &uri).await;
    let sc = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    if status >= 400 {
        json_reply(sc, out).finish(&page.method, &page.headers)
    } else {
        json_reply(
            StatusCode::OK,
            json!({ "ok": true, "delivered": out["delivered"], "guardiansLeft": out["guardiansLeft"] }),
        )
        .finish(&page.method, &page.headers)
    }
}

async fn wards_embeds(state: &AppState, page: &PageRequest) -> Response {
    let feature = match page.body.get("feature").filter(|v| is_truthy(v)).map(js::to_js_string) {
        Some(f) if !f.is_empty() => f,
        _ => "shaer:externalEmbeds".to_owned(),
    };
    if feature_column(&feature).is_none() {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "error": "unknown_feature" })).finish(&page.method, &page.headers);
    }
    let (slug, _) = match load_site(state, page).await {
        Ok(s) => s,
        Err(r) => return r.finish(&page.method, &page.headers),
    };
    let uri = page.body.get("uri").filter(|v| is_truthy(v)).map(js::to_js_string).unwrap_or_default();
    let allow = page.body.get("allow").and_then(Value::as_bool) == Some(true);
    let base = base_of(state);
    match propose_gate(state, &base, &slug, &uri, &feature, allow).await {
        Ok(v) => json_reply(StatusCode::OK, v).finish(&page.method, &page.headers),
        Err((st, msg)) => {
            let sc = StatusCode::from_u16(st).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            json_reply(sc, json!({ "error": msg })).finish(&page.method, &page.headers)
        }
    }
}

async fn manifest(state: &AppState, page: &PageRequest) -> Response {
    let res = state
        .db
        .run(|conn| {
            let site = primary_site(conn)?;
            let slug = site.as_ref().and_then(|s| s.get("slug")).and_then(Value::as_str).unwrap_or("guardian");
            let lang = site.as_ref().and_then(|s| s.get("language")).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("nl");
            let body = json!({
                "id": format!("klonkt-guardian-{slug}"),
                "name": "Klonkt Guardian",
                "short_name": "Guardian",
                "description": "Ward management and help requests for guardians.",
                "scope": "/guardian/",
                "start_url": "/guardian?source=pwa",
                "display": "standalone",
                "display_override": ["standalone", "minimal-ui"],
                "orientation": "any",
                "background_color": "#faf7f4",
                "theme_color": "#c54b1c",
                "lang": lang,
                "icons": [
                    { "src": "/guardian/icon.svg", "sizes": "any", "type": "image/svg+xml" },
                ],
            });
            Ok(Reply::new().cache_control("no-cache").content_type("application/json; charset=utf-8").send(js::stringify(&body)))
        })
        .await;
    respond(state, res, &page.method, &page.headers)
}

fn icon_svg() -> Reply {
    let svg = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\">\n",
        "  <rect width=\"64\" height=\"64\" rx=\"14\" fill=\"#ff6b35\"/>\n",
        "  <text x=\"50%\" y=\"50%\" dy=\"0.35em\" text-anchor=\"middle\" font-size=\"36\">&#128735;</text>\n",
        "</svg>"
    );
    Reply::new().content_type("image/svg+xml").cache_control("public, max-age=86400").send(svg)
}
