//! `renderPage` uit middleware/render.js: een pagina als htmx-fragment of als
//! heel document in de shell, met wat elke pagina van de app meekrijgt.
//!
//! Twee vormen, zoals in Node:
//!
//! - een htmx-verzoek (`HX-Request: true` of `?partial=1`, niet in PAP): alleen
//!   de pagina, met de site-chrome out-of-band erachter en in
//!   `HX-Trigger-After-Settle` de bodyklasse, het accent en het palet voor de
//!   nieuwe pagina. Een `?append=1` (meer laden) krijgt alleen de rijen;
//! - anders de pagina in `shell.html`.
//!
//! In beide krijgt elke `<script>` de nonce van dit verzoek (`injectCspNonce`).
//!
//! De bel van een sitebeheerder rekent `inbox.rs` uit.

use std::collections::HashSet;

use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use minijinja::Value as View;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::ap::music::sql_json;
use crate::app::AppState;
use crate::http::reply::Reply;
use crate::view::{self, translator};
use crate::{i18n, js, settings, sites};

/// Wat `renderPage` van het verzoek leest, los van het verzoek zelf zodat het
/// in een databasetaak mee kan.
#[derive(Clone, Debug)]
pub struct PageRequest {
    pub method: Method,
    pub headers: HeaderMap,
    /// `req.originalUrl`: pad én query samen.
    pub raw_uri: String,
    /// `req.path`.
    pub path: String,
    /// `req.query`, zoals qs hem las.
    pub query: Map<String, Value>,
    /// `req.session.user` en `req.session.lang`.
    pub user: Option<Value>,
    pub session_lang: Option<Value>,
    /// `res.locals.cspNonce`.
    pub nonce: String,
    /// `req.session.owa.actor`: de fediverse-actor die zich met OpenWebAuth
    /// aanmeldde (`guestActor`), als hij een niet-lege tekst is.
    pub owa_actor: Option<String>,
    /// Het adres aan de andere kant van de socket (`req.socket.remoteAddress`).
    pub peer: Option<std::net::SocketAddr>,
    /// `req.session`, voor een route die erin schrijft.
    pub session: Option<crate::session::Session>,
    /// `req.body`, zoals bodyParser hem las. Leeg, tenzij de terugvalroute
    /// hem las voor een route die hem gebruikt (`routes::premium::reads_body`).
    pub body: Map<String, Value>,
}

impl PageRequest {
    /// Uit de delen van een verzoek. `uri` is de URL zoals hij binnenkwam
    /// (`req.originalUrl`): daaruit komen `req.path` en `req.query`.
    pub fn new(method: &Method, headers: &HeaderMap, uri: &axum::http::Uri, session: Option<&crate::session::Session>, nonce: &str) -> Self {
        PageRequest {
            method: method.clone(),
            headers: headers.clone(),
            raw_uri: uri.to_string(),
            path: uri.path().to_owned(),
            query: uri.query().map(|q| crate::http::body::qs(q.as_bytes())).unwrap_or_default(),
            user: session.and_then(|s| s.user()),
            session_lang: session.and_then(|s| s.get("lang")),
            nonce: nonce.to_owned(),
            owa_actor: session
                .and_then(|s| s.get("owa"))
                .and_then(|g| g.get("actor").and_then(Value::as_str).filter(|a| !a.is_empty()).map(str::to_owned)),
            peer: None,
            session: session.cloned(),
            body: Map::new(),
        }
    }

    /// Uit de delen van een verzoek, met wat de lagen erop zetten: de sessie,
    /// de nonce en de URL zoals hij binnenkwam.
    pub fn from_parts(method: &Method, headers: &HeaderMap, uri: &axum::http::Uri, ext: &axum::http::Extensions) -> Self {
        let uri = ext.get::<axum::extract::OriginalUri>().map_or(uri, |o| &o.0);
        let nonce = ext.get::<crate::http::security::CspNonce>().map_or("", |n| n.0.as_str());
        let mut page = Self::new(method, headers, uri, ext.get::<crate::session::Session>(), nonce);
        page.peer = ext.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0);
        page
    }

    pub(crate) fn header(&self, name: &str) -> Option<String> {
        self.headers.get(name).map(|v| v.as_bytes().iter().map(|&b| b as char).collect())
    }

    fn query_str(&self, key: &str) -> Option<&str> {
        self.query.get(key).and_then(Value::as_str)
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for PageRequest {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_parts(&parts.method, &parts.headers, &parts.uri, &parts.extensions))
    }
}

/// `renderPage` als heel antwoord, in een eigen databasetaak.
pub async fn page_response(
    state: &AppState,
    page: PageRequest,
    status: StatusCode,
    view_name: &'static str,
    data: Map<String, Value>,
) -> axum::response::Response {
    let (method, headers, st) = (page.method.clone(), page.headers.clone(), state.clone());
    let result = state.db.run(move |conn| render_page(conn, &st, &page, status, view_name, data)).await;
    crate::routes::respond(state, result, &method, &headers)
}

/// Een object voor `data`, met de sleutels in deze volgorde.
#[macro_export]
macro_rules! page_data {
    ($($k:literal : $v:expr),* $(,)?) => {{
        let mut m = serde_json::Map::new();
        $( m.insert($k.to_owned(), serde_json::Value::from($v)); )*
        m
    }};
}

/// Een rij als object, met de kolommen in de volgorde van de tabel (zoals
/// better-sqlite3 hem gaf).
pub fn row_object(row: &rusqlite::Row<'_>) -> rusqlite::Result<Map<String, Value>> {
    let mut out = Map::new();
    let names: Vec<String> = row.as_ref().column_names().map(str::to_owned).collect();
    for (i, name) in names.into_iter().enumerate() {
        out.insert(name, sql_json(&row.get::<_, rusqlite::types::Value>(i)?));
    }
    Ok(out)
}

/// `getPrimarySite()`: de hele rij van de hoofdsite, of anders de oudste.
pub fn primary_site(conn: &Connection) -> rusqlite::Result<Option<Map<String, Value>>> {
    let flagged = conn.query_row("SELECT * FROM sites WHERE is_primary = 1 LIMIT 1", [], row_object).optional()?;
    match flagged {
        Some(site) => Ok(Some(site)),
        None => conn.query_row("SELECT * FROM sites ORDER BY created_at ASC LIMIT 1", [], row_object).optional(),
    }
}

/// `PermissionsService.canAdminSite(user, site)`.
pub fn can_admin_site(conn: &Connection, user: Option<&Value>, site: Option<&Value>) -> rusqlite::Result<bool> {
    let (Some(user), Some(site)) = (user.filter(|u| is_truthy(u)), site.filter(|s| is_truthy(s))) else { return Ok(false) };
    if user.get("role").and_then(Value::as_str) == Some("god") {
        return Ok(true);
    }
    if js::strict_equals(user.get("id"), site.get("owner_id")) {
        return Ok(true);
    }
    let (sid, uid) = (bind(site.get("id")), bind(user.get("id")));
    conn.query_row(
        "SELECT 1 FROM site_members WHERE site_id = ? AND user_id = ? AND role = 'admin' LIMIT 1",
        rusqlite::params![sid, uid],
        |_| Ok(()),
    )
    .optional()
    .map(|r| r.is_some())
}

/// `PermissionsService.canCreatePost(user, site)`.
pub fn can_create_post(conn: &Connection, user: Option<&Value>, site: Option<&Value>) -> rusqlite::Result<bool> {
    let Some(user) = user.filter(|u| is_truthy(u)) else { return Ok(false) };
    if user.get("role").and_then(Value::as_str) == Some("god") {
        return Ok(true);
    }
    let Some(site) = site.filter(|s| is_truthy(s)) else { return Ok(false) };
    if js::strict_equals(user.get("id"), site.get("owner_id")) {
        return Ok(true);
    }
    can_admin_site(conn, Some(user), Some(site))
}

/// Een JSON-waarde als parameter, zoals better-sqlite3 hem bond (een getal als
/// REAL); wat niet te binden is, wordt NULL.
fn bind(v: Option<&Value>) -> rusqlite::types::Value {
    v.and_then(|v| crate::db::bind_js(v).ok()).unwrap_or(rusqlite::types::Value::Null)
}

/// `papManagementRole(account)`.
pub(crate) fn pap_management_role(account: &Map<String, Value>) -> Value {
    let truthy = |k: &str| account.get(k).is_some_and(is_truthy);
    let is = |k: &str, v: &str| account.get(k).and_then(Value::as_str) == Some(v);
    if truthy("pap_suspended_at") || truthy("pap_closing_at") {
        return Value::Null;
    }
    if is("role", "god") {
        return json!("administrator");
    }
    if truthy("pap_moderator") && is("pap_status", "approved") && is("role", "member") && !truthy("readonly") {
        return json!("moderator");
    }
    Value::Null
}

/// `livePage(view, site, user, pap)` uit LiveState.js: welk onderwerp een
/// pagina live volgt, of niets.
pub fn live_page(view: &str, site: Option<&Value>, user: Option<&Value>, pap: bool) -> String {
    let (has_site, has_user) = (site.is_some_and(is_truthy), user.is_some_and(is_truthy));
    if !pap && view == "pages/account" && has_user {
        return "account".into();
    }
    if !pap && has_site {
        if ["pages/home", "pages/post"].contains(&view) {
            return "reader".into();
        }
        if ["pages/news", "pages/connect", "pages/messages", "pages/blocking"].contains(&view) {
            return "fediverse".into();
        }
        if view.starts_with("pages/admin") && has_user {
            let god = user.and_then(|u| u.get("role")).and_then(Value::as_str) == Some("god");
            return if god { "admin" } else { "admin-site" }.into();
        }
    }
    String::new()
}

/// `liveKey(topic, site, user)`.
pub fn live_key(topic: &str, site: Option<&Value>, user: Option<&Value>) -> String {
    let field = |o: Option<&Value>, k: &str| o.and_then(|o| o.get(k)).map(js::to_js_string).unwrap_or_else(|| "undefined".into());
    match topic {
        "account" => format!("account:{}", field(user, "id")),
        "reader" | "admin-site" => format!("{topic}:{}", field(site, "id")),
        "fediverse" | "fediverse-dashboard" => format!("{topic}:{}", field(site, "slug")),
        _ => topic.to_owned(),
    }
}

/// `liveVersion(db, key)`.
pub fn live_version(conn: &Connection, key: &str) -> rusqlite::Result<Value> {
    let rev = conn
        .query_row("SELECT rev FROM live_revisions WHERE topic = ?", [key], |r| r.get::<_, rusqlite::types::Value>(0))
        .optional()?;
    Ok(rev.map(|v| sql_json(&v)).filter(is_truthy).unwrap_or(json!(0)))
}

/// `loadAudioTracks`: de tracks van de site voor de speler, of niets.
pub(crate) fn audio_tracks(conn: &Connection, audio: bool, site: Option<&Value>) -> Value {
    let Some(site) = site.filter(|_| audio) else { return json!([]) };
    if site.get("enable_audio_player").is_some_and(|v| v.as_f64() == Some(0.0)) {
        return json!([]);
    }
    let rows = (|| -> rusqlite::Result<Vec<Value>> {
        let mut stmt = conn.prepare(
            "SELECT t.id, t.title, t.artist, t.duration, t.position, m.filename
             FROM audio_tracks t
             LEFT JOIN media m ON m.id = t.media_id
             WHERE t.site_id = ?
             ORDER BY t.position ASC, t.created_at ASC",
        )?;
        let rows = stmt.query_map([bind(site.get("id"))], row_object)?;
        rows.map(|r| {
            let r = r?;
            let file = r.get("filename").filter(|f| is_truthy(f)).map(js::to_js_string);
            Ok(json!({
                "id": r["id"], "title": r["title"], "artist": r["artist"], "duration": r["duration"], "position": r["position"],
                "media_url": file.map(|f| format!("/audio/stream/{}", js::encode_uri_component(&f))),
            }))
        })
        .collect()
    })();
    // Zoals in Node: een fout hier is een lege speler.
    Value::Array(rows.unwrap_or_default())
}

/// `displayVersion(v)`: `2.0.0-experimental` als `2.0.0 - Experimental`.
pub fn display_version(v: &str) -> String {
    let Some((core, label)) = v.split_once('-') else { return v.to_owned() };
    let core_ok = core.split('.').count() == 3 && core.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let label_ok = !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !core_ok || !label_ok {
        return v.to_owned();
    }
    let words: Vec<String> = label
        .split(['.', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect();
    format!("{core} - {}", words.join(" "))
}

/// `injectCspNonce(html, nonce)`: de nonce op elke `<script` die er nog geen
/// heeft (de regex van Node, zonder look-ahead geschreven).
pub fn inject_csp_nonce(html: &str, nonce: &str) -> String {
    if html.is_empty() || nonce.is_empty() {
        return html.to_owned();
    }
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = 0;
    let mut from = 0;
    while let Some(i) = lower[from..].find("<script").map(|i| i + from) {
        let after = i + "<script".len();
        // `(?![^>]*\snonce=)`: tot de eerste `>` geen witruimte gevolgd door `nonce=`.
        let tag_end = lower[after..].find('>').map_or(lower.len(), |j| after + j);
        let tag = &lower[after..tag_end];
        let has_nonce = tag.match_indices("nonce=").any(|(j, _)| {
            j > 0 && tag[..j].chars().next_back().is_some_and(|c| c.is_whitespace())
        });
        if !has_nonce {
            out.push_str(&html[rest..i]);
            out.push_str(&format!("<script nonce=\"{nonce}\""));
            rest = after;
        }
        from = after;
    }
    out.push_str(&html[rest..]);
    out
}

/// `JSON.stringify(x).replace(/[\u0080-￿]/g, …)`: alleen ASCII, zodat het
/// in een header past.
fn ascii_json(v: &Value) -> String {
    let mut out = String::new();
    for c in js::stringify(v).chars() {
        if (c as u32) < 0x80 {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{:04x}", u));
            }
        }
    }
    out
}

/// De versie onder in de footer: `2.0.0 - Experimental · abc1234`.
fn app_version(state: &AppState) -> String {
    let mut v = display_version(&state.cfg.version);
    if let Some(rev) = state.cfg.revision.as_deref() {
        v.push_str(" · ");
        v.push_str(js::slice_utf16(rev, 7));
    }
    v
}

/// `isPremium()` uit PatreonService.js: Patreon gaf recht, en dat is niet
/// verlopen.
pub fn is_premium(conn: &Connection) -> rusqlite::Result<bool> {
    let entitled = settings::get(conn, "patreon_entitled", "")? == "1";
    let exp = js::to_number(&settings::get(conn, "patreon_token_exp", "0")?);
    let exp = if exp.is_nan() { 0.0 } else { exp };
    Ok(entitled && !(exp != 0.0 && exp * 1000.0 < jiff::Timestamp::now().as_millisecond() as f64))
}

/// `premiumUnlocked()`: zonder premium-slot (`KLONKT_PREMIUM_ENABLED=off`)
/// staat alles open, anders alleen met premium.
pub fn premium_unlocked(conn: &Connection, cfg: &crate::config::Config) -> rusqlite::Result<bool> {
    Ok(!cfg.premium_enabled || is_premium(conn)?)
}

/// `renderPage(req, res, view, data)`, met de status die de route al zette.
pub fn render_page(
    conn: &Connection,
    state: &AppState,
    req: &PageRequest,
    status: StatusCode,
    view_name: &str,
    data: Map<String, Value>,
) -> rusqlite::Result<Reply> {
    render_page_extra(conn, state, req, status, view_name, data, Vec::new())
}

pub fn render_page_extra(
    conn: &Connection,
    state: &AppState,
    req: &PageRequest,
    status: StatusCode,
    view_name: &str,
    data: Map<String, Value>,
    extra_ctx: Vec<(String, View)>,
) -> rusqlite::Result<Reply> {
    let cfg = &state.cfg;
    let is_pap = cfg.pap;
    let pap_management = is_pap && view_name == "pages/pap-admin";
    let is_partial = !is_pap
        && (req.header("hx-request").as_deref() == Some("true") || req.query_str("partial") == Some("1"));
    let truthy = |k: &str| data.get(k).is_some_and(is_truthy);

    let cache_control = if truthy("privatePage") {
        "private, no-store"
    } else if is_partial || truthy("noStore") {
        "no-store"
    } else {
        "no-cache"
    };
    let mut reply = Reply::new()
        .status(status)
        .set(HeaderName::from_static("vary"), "HX-Request, HX-Target")
        .cache_control(cache_control);

    // De gebruiker, ververst uit de database: rol, taal en avatar.
    let mut user = req.user.clone().filter(is_truthy);
    if let Some(Value::Object(u)) = user.as_mut()
        && u.get("id").is_some_and(is_truthy)
    {
        let id = bind(u.get("id"));
        let fresh = conn
            .query_row(
                "SELECT role, lang, readonly, pap_moderator, pap_status, pap_suspended_at, pap_closing_at FROM users WHERE id = ?",
                [&id],
                row_object,
            )
            .optional()?;
        if let Some(fresh) = fresh {
            u.insert("role".into(), fresh["role"].clone());
            u.insert("lang".into(), fresh["lang"].clone());
            u.insert("papManagementRole".into(), if is_pap { pap_management_role(&fresh) } else { json!(false) });
        }
        let photo = conn
            .query_row(
                "SELECT profile_photo FROM sites WHERE owner_id = ? AND profile_photo IS NOT NULL ORDER BY is_primary DESC, created_at ASC LIMIT 1",
                [&id],
                |r| r.get::<_, rusqlite::types::Value>(0),
            )
            .optional()?
            .map(|v| sql_json(&v))
            .filter(is_truthy);
        u.insert("avatar_url".into(), photo.unwrap_or(Value::Null));
    }
    let role = user.as_ref().and_then(|u| u.get("role")).and_then(Value::as_str).map(str::to_owned);
    let user_owns_site = match (&user, role.as_deref()) {
        (Some(u), r) if r != Some("god") => conn
            .query_row("SELECT 1 FROM sites WHERE owner_id = ? LIMIT 1", [bind(u.get("id"))], |_| Ok(()))
            .optional()?
            .is_some(),
        _ => false,
    };

    // De site: wat de route meegaf, anders de hoofdsite (resolveSite, niet in PAP).
    // Routes vóór `resolveSite` (zoals `pages/owa-consent`) hebben in Node geen `req.site`.
    let resolved_site: Option<Value> = if pap_management || view_name == "pages/owa-consent" || is_pap {
        None
    } else {
        primary_site(conn)?.map(Value::Object)
    };
    let site: Option<Value> = if pap_management || view_name == "pages/owa-consent" {
        None
    } else if truthy("site") {
        data.get("site").cloned()
    } else {
        resolved_site.clone()
    };
    let is_viewer = crate::routes::guard::is_viewer(user.as_ref());
    let can_see_beheer = user.is_some() && (matches!(role.as_deref(), Some("god" | "admin" | "kijker")) || user_owns_site);
    let can_manage_fedi = !is_pap && !is_viewer && can_admin_site(conn, user.as_ref(), site.as_ref())?;
    let federation = sites::ap_enabled(conn)?;
    let asset_version = cfg.revision.as_deref().map(|r| js::slice_utf16(r, 12).to_owned()).unwrap_or_default();
    let fediverse_css_version = if asset_version.is_empty() { "49".to_owned() } else { asset_version.clone() };

    let default_lang = settings::get(conn, "default_lang", "")?;
    let user_lang = user.as_ref().and_then(|u| u.get("lang")).filter(|v| is_truthy(v)).map(js::to_js_string);
    let lang = i18n::resolve_lang_with(
        req.session_lang.as_ref(),
        user_lang.as_deref(),
        Some(&default_lang),
        &cfg.default_lang,
        &req.headers,
    );

    // De lay-out (experimental/theme).
    let can_manage_site = user.is_some() && (matches!(role.as_deref(), Some("god" | "admin")) || user_owns_site);
    let body_class = data.get("bodyClass").filter(|v| is_truthy(v)).map(js::to_js_string);
    let is_admin_page = view_name.starts_with("pages/admin")
        || data.get("bodyClass").map(js::to_js_string).unwrap_or_default().split_whitespace().any(|c| c == "on-admin");
    let preview = req.query_str("layout");
    let site_layout_id = site.as_ref().and_then(|s| s.get("layout")).filter(|v| is_truthy(v)).map(js::to_js_string);
    let layout = if is_admin_page {
        None
    } else {
        let previewed = match preview {
            Some("top") if can_manage_site => Some(None),
            Some(p) if can_manage_site => state.themes.get(p).map(Some),
            _ => None,
        };
        match previewed {
            Some(chosen) => chosen,
            None => site_layout_id.as_deref().and_then(|id| state.themes.get(id)),
        }
    };
    let site_layout = site_layout_id.as_deref().and_then(|id| state.themes.get(id));
    let preview_layout = preview.filter(|_| can_manage_site).and_then(|p| state.themes.get(p));
    let mut seen = HashSet::new();
    let layout_sheets: Vec<String> = [site_layout, preview_layout]
        .into_iter()
        .flatten()
        .map(|m| m.stylesheet_url())
        .filter(|u| seen.insert(u.clone()))
        .collect();

    let page_title = match data.get("pageTitleKey").filter(|v| is_truthy(v)) {
        Some(key) => {
            let vars: Vec<(String, String)> = match data.get("pageTitleVars") {
                Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), js::to_js_string(v))).collect(),
                _ => Vec::new(),
            };
            json!(i18n::t(lang, &js::to_js_string(key), &vars))
        }
        None => data.get("pageTitle").cloned().unwrap_or(Value::Null),
    };
    let page_title = if is_truthy(&page_title) {
        page_title
    } else {
        match data.get("site").and_then(|s| s.get("title")).filter(|t| is_truthy(t)) {
            Some(t) => t.clone(),
            None => json!("Klonkt"),
        }
    };
    let page_js = data.get("pageJs").map(js::to_js_string).unwrap_or_default();
    let page_js = if page_js.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b' ' || b == b'-') {
        page_js
    } else {
        String::new()
    };
    let og_origin = match cfg.public_base_url.as_deref() {
        Some(b) => b.to_owned(),
        None => format!(
            "{}://{}",
            crate::http::request::protocol(cfg, &req.headers),
            crate::http::request::host_header(&req.headers)
        ),
    };
    let og_origin = og_origin.trim_end_matches('/').to_owned();
    let premium_enabled = cfg.premium_enabled;
    let is_premium = premium_enabled && is_premium(conn)?;
    let mut locals = Map::new();
    let mut put = |k: &str, v: Value| {
        locals.insert(k.to_owned(), v);
    };
    put("papManagement", json!(pap_management));
    put("papChrome", json!(is_pap));
    put("user", user.clone().unwrap_or(Value::Null));
    put("lang", json!(lang));
    put(
        "langs",
        Value::Array(
            i18n::LANG_NAMES.iter().map(|(c, n)| json!({ "code": c, "name": n, "active": *c == lang })).collect(),
        ),
    );
    put("timezone", json!(settings::get(conn, "timezone", "")?));
    // De bel van een beheerder (getNotifications): het getal, of er een direct
    // bericht ongelezen is, en de laatste acht regels. Een htmx-fragment
    // (fragmentOnly) zonder eigen bel slaat de laatste twee over.
    let site_slug = site.as_ref().map(|s| js::to_js_string(s.get("slug").unwrap_or(&Value::Null)));
    let bell_slug = site_slug.as_deref().filter(|_| can_manage_fedi);
    let base_url = cfg.public_base_url.as_deref();
    let with_bell = federation && (!truthy("fragmentOnly") || truthy("messageBellOob"));
    put("notifUnread", json!(bell_slug.map_or(0, |s| crate::inbox::count_unseen(conn, base_url, s))));
    put(
        "directMessageUnread",
        json!(match bell_slug.filter(|_| with_bell) {
            Some(s) => crate::inbox::has_unread_direct_messages(conn, base_url, s)?,
            None => false,
        }),
    );
    put(
        "bellNotifications",
        Value::Array(bell_slug.filter(|_| with_bell).map_or_else(Vec::new, |s| crate::inbox::bell_notifications(conn, base_url, s, 8))),
    );
    put("userOwnsSite", json!(user_owns_site));
    put("canSeeBeheer", json!(can_see_beheer));
    put("canManageFedi", json!(can_manage_fedi));
    put("apEnabled", json!(federation));
    put("hasCirkel", json!(federation && site_slug.as_deref().is_some_and(|s| crate::inbox::has_cirkel(conn, s))));
    put("isViewer", json!(is_viewer));
    put("canMutate", json!(!is_viewer));
    put("isPremium", json!(is_premium));
    put("premiumEnabled", json!(premium_enabled));
    put("premiumUnlocked", json!(!premium_enabled || is_premium));
    put("siteOwnerAvatar", Value::Null);
    put("site", site.clone().unwrap_or(Value::Null));
    put("audioEnabled", json!(cfg.audio));
    put(
        "audioTracks",
        match data.get("audioTracks").filter(|v| is_truthy(v)) {
            Some(t) => t.clone(),
            None => audio_tracks(conn, cfg.audio, resolved_site.as_ref()),
        },
    );
    put("siteUrlBase", json!(""));
    // De wardmodus (routes/ward_profile.rs): een bezoeker van een ward-site ziet
    // alleen het profiel, en de chrome biedt dan niets aan wat toch dicht is.
    // Met de gebruiker uit de sessie, zoals de poort van Node hem las.
    put("wardProfile", json!(crate::routes::ward_profile::ward_visitor(conn, cfg, req.user.as_ref())?));
    put("platforms_catalog", crate::platforms::catalog().clone());
    put("footerNewsletter", json!(settings::get(conn, "footer_newsletter", "")? == "1"));
    put("agendaEnabled", json!(settings::get(conn, "agenda_enabled", "")? == "1"));
    put("pageTitle", page_title);
    put("appVersion", json!(app_version(state)));
    put("assetVersion", json!(asset_version));
    put("fediverseCssVersion", json!(fediverse_css_version.clone()));
    put(
        "fediverseCssFallback",
        json!(
            truthy("dashboard")
                && is_partial
                && req.header("x-klonkt-fediverse-css").as_deref() != Some(fediverse_css_version.as_str())
        ),
    );
    put("bodyClass", json!(body_class.clone().unwrap_or_else(|| "on-home".into())));
    put(
        "layoutTheme",
        layout.map_or(Value::Null, |l| json!({ "id": l.id, "name": l.name })),
    );
    put("layoutSheets", json!(layout_sheets));
    put("pageJs", json!(page_js));
    put("socialDescr", data.get("socialDescr").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")));
    put("socialImage", data.get("socialImage").filter(|v| is_truthy(v)).cloned().unwrap_or(json!("")));
    put("currentPath", json!(req.path));
    put("ogOrigin", json!(og_origin));
    // `...data`: wat de route meegaf, gaat voor.
    for (k, v) in &data {
        locals.insert(k.clone(), v.clone());
    }
    // `permissions.canCreatePost(user, site)` in de templates, met de `user` en
    // `site` die ze zien.
    let may_post = can_create_post(conn, locals.get("user"), locals.get("site"))?;
    locals.insert("permissions_canCreatePost".into(), json!(may_post));
    // `permissions.canEditPost` en `canDeletePost(user, post, site)` op de
    // postpagina; de twee regels zijn in PermissionsService gelijk.
    if view_name == "pages/post"
        && let Some(post) = locals.get("post").filter(|p| is_truthy(p))
    {
        let user = locals.get("user").filter(|u| is_truthy(u));
        let may_edit = crate::access::can_edit_post(conn, user, post, locals.get("site"))?;
        locals.insert("permissions_canEditPost".into(), json!(may_edit));
        locals.insert("permissions_canDeletePost".into(), json!(may_edit));
    }

    // De live-knop: welke pagina's hun eigen verandering melden.
    let appending = req.query_str("append") == Some("1");
    let topic = if req.method != Method::GET || truthy("fragmentOnly") || appending {
        String::new()
    } else {
        match data.get("liveTopic").filter(|v| is_truthy(v)) {
            Some(t) => js::to_js_string(t),
            None => live_page(view_name, site.as_ref(), user.as_ref(), is_pap),
        }
    };
    let marker = if topic.is_empty() {
        String::new()
    } else {
        let key = live_key(&topic, site.as_ref(), user.as_ref());
        format!(
            "<button hidden type=\"button\" class=\"btn live-refresh\" data-live-view=\"{topic}\" data-version=\"{}\">{}</button>",
            js::to_js_string(&live_version(conn, &key)?),
            i18n::t(lang, "live.refresh", &[])
        )
    };

    // De tijdzone van de datums op de pagina. Een naam die ICU niet kent, gooide
    // in Node pas als een view een datum schreef; hier ook.
    let tz = crate::dates::zone(locals.get("timezone").and_then(Value::as_str).unwrap_or(""));
    let env = &state.views;
    let ctx = |extra: Vec<(String, View)>| {
        let mut m: Vec<(String, View)> = locals.iter().map(|(k, v)| (k.clone(), view::value(v))).collect();
        m.push(("t".into(), translator(lang)));
        m.push(("avatar".into(), avatar_fn(state)));
        m.push(("thumb".into(), thumb_fn(state)));
        m.push(("formatDate".into(), date_fn(&tz, crate::dates::format_date)));
        m.push(("formatDateTime".into(), date_fn(&tz, crate::dates::format_date_time)));
        m.extend(extra);
        // Een map (geen lijst van paren); bij een dubbele naam wint de laatste.
        View::from(m.into_iter().collect::<std::collections::BTreeMap<String, View>>())
    };
    // De body, en voor een htmx-navigatie de trigger.
    let rendered = (|| -> Result<(Option<String>, String), minijinja::Error> {
        let page = env.get_template(&format!("{view_name}.html"))?.render(ctx(extra_ctx.clone()))?;
        let content = marker.clone() + &page;
        if is_partial {
            if appending || truthy("fragmentOnly") {
                return Ok((None, inject_csp_nonce(&content, &req.nonce)));
            }
            let site_field = |k: &str| site.as_ref().and_then(|s| s.get(k)).filter(|v| is_truthy(v)).map(js::to_js_string);
            let accent = site_field("accent")
                .filter(|a| a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_hexdigit()))
                .unwrap_or_else(|| "#e8b04b".into());
            let palette = site_field("palette").unwrap_or_else(|| "klonkt".into());
            let theme = site_field("theme_override").filter(|t| t == "dark" || t == "light").unwrap_or_default();
            let js_modules = format!("chrome {}", locals.get("pageJs").map(js::to_js_string).unwrap_or_default());
            let post_swap = match data.get("post").filter(|p| is_truthy(p)) {
                Some(post) => json!({ "title": post.get("title"), "slug": post.get("slug"), "pageTitle": locals.get("pageTitle") }),
                None => Value::Null,
            };
            let trigger = json!({
                "pcmsNav": {
                    "bodyClass": locals.get("bodyClass"),
                    "accent": accent,
                    "palette": palette,
                    "theme": theme,
                    "js": js::trim(&js_modules),
                    "layout": layout.map_or("top".to_owned(), |l| l.id.clone()),
                },
                "pcmsPostSwap": post_swap,
            });
            // Niet-kritiek in Node: lukt de chrome niet, dan blijft de oude staan.
            let chrome = env
                .get_template("partials/chrome.html")
                .and_then(|t| t.render(ctx(vec![("oob".into(), View::from(true))])))
                .unwrap_or_default();
            return Ok((Some(ascii_json(&trigger)), inject_csp_nonce(&(content + &chrome), &req.nonce)));
        }
        let mut shell_ctx: Vec<(String, View)> = crate::shell::values(&locals).into_iter().map(|(k, v)| (k, view::value(v))).collect();
        shell_ctx.push(("pageContent".into(), View::from_safe_string(content)));
        let shell = env.get_template("shell.html")?.render(ctx(shell_ctx))?;
        Ok((None, inject_csp_nonce(&shell, &req.nonce)))
    })();
    match rendered {
        Ok((trigger, body)) => {
            if let Some(t) = trigger {
                reply = reply.set(HeaderName::from_static("hx-trigger-after-settle"), &t);
            }
            Ok(reply.send(body))
        }
        Err(err) => {
            tracing::error!("[renderPage] Error rendering {view_name}: {err:#}");
            Ok(render_error(cfg.is_dev, view_name, &err))
        }
    }
}

/// Een partial los gerenderd, zoals `ejs.renderFile` hem zag: alleen de
/// meegegeven waarden, met `t` in `lang` en `formatDate` in de tijdzone van de
/// site (`siteTimezone()`).
pub fn render_partial(
    conn: &Connection,
    state: &AppState,
    view_name: &str,
    lang: &'static str,
    data: Map<String, Value>,
) -> Result<String, minijinja::Error> {
    let tz = crate::dates::zone(&settings::get(conn, "timezone", "").unwrap_or_default());
    let mut m: std::collections::BTreeMap<String, View> = data.iter().map(|(k, v)| (k.clone(), view::value(v))).collect();
    m.insert("t".into(), translator(lang));
    m.insert("formatDate".into(), date_fn(&tz, crate::dates::format_date));
    state.views.get_template(&format!("{view_name}.html"))?.render(View::from(m))
}

/// `formatDate` en `formatDateTime` voor in de context, in de tijdzone van de
/// site.
fn date_fn(tz: &Result<jiff::tz::TimeZone, String>, f: fn(&Value, &jiff::tz::TimeZone) -> String) -> View {
    let tz = tz.clone();
    View::from_function(move |v: View| -> Result<String, minijinja::Error> {
        let tz = tz.as_ref().map_err(|e| minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, e.clone()))?;
        let v: Value = serde_json::to_value(&v).unwrap_or(Value::Null);
        Ok(f(&v, tz))
    })
}

/// De foutpagina van renderPage: in productie kaal, in ontwikkeling met de
/// oorzaak.
fn render_error(dev: bool, view_name: &str, err: &minijinja::Error) -> Reply {
    let reply = Reply::new().status(StatusCode::INTERNAL_SERVER_ERROR);
    if !dev {
        return reply.send("Internal Server Error");
    }
    let e = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    reply.send(format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>Render error: {v}</title>\n<style>\n  body {{ font: 14px/1.5 ui-monospace, monospace; max-width: 1100px; margin: 2rem auto; padding: 0 1rem; background:#1a1a1a; color:#eee; }}\n  h1 {{ color:#dc2626; font-family: ui-sans-serif, system-ui; }}\n  h2 {{ color:#fb923c; font-size:1rem; margin-top:1.5rem; }}\n  pre {{ background:#0a0a0a; border:1px solid #333; border-radius:6px; padding:1rem; overflow:auto; white-space:pre-wrap; word-break:break-word; }}\n  .cause {{ background:#3d0a0a; border-color:#7a1a1a; color:#fca5a5; font-weight:600; }}\n</style>\n<h1>Render error in {v}</h1>\n<h2>Cause</h2>\n<pre class=\"cause\">Error: {m}</pre>\n<h2>Stack</h2>\n<pre>{d}</pre>\n\n",
        v = e(view_name),
        m = e(&err.to_string()),
        d = e(&format!("{err:#}")),
    ))
}

/// `avatar(url, w)`: een lokale `/media/`-afbeelding via de thumb-route, een
/// van buiten via de ondertekende proxy.
fn avatar_fn(state: &AppState) -> View {
    image_fn(state, "128")
}

/// `thumb(url, w)`: een omslag als scherpe kleine versie, standaard 480 breed.
fn thumb_fn(state: &AppState) -> View {
    image_fn(state, "480")
}

/// `avatar` en `thumb` uit render.js: een lokale `/media/`-afbeelding via de
/// thumb-route, een van een andere server via de ondertekende proxy.
fn image_fn(state: &AppState, default_width: &'static str) -> View {
    let secret = state.cfg.session_secret.clone().unwrap_or_else(|| "klonkt-img-proxy".into());
    View::from_function(move |url: View, w: Option<View>| -> View {
        let Some(u) = url.as_str().filter(|u| !u.is_empty()) else { return url };
        let width = w.filter(|w| view::truthy(w)).map(|w| view::js_string(&w)).unwrap_or_else(|| default_width.into());
        if u.starts_with("/media/") && !u.starts_with("/media/thumb/") {
            return View::from(format!("/media/thumb/{width}/{}", &u[7..]));
        }
        let lower = u.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return View::from(img_proxy_url(&secret, u, &width));
        }
        url
    })
}

/// `imgProxyUrl(url, width)` uit ThumbnailService.js.
pub fn img_proxy_url(secret: &str, url: &str, width: &str) -> String {
    let mac = crate::session::hmac_sha256(secret.as_bytes(), format!("{width}:{url}").as_bytes());
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    format!("/img/a/{width}?u={}&s={}", js::encode_uri_component(url), &hex[..24])
}

/// `renderNoteBody(nb, lang)` uit render.js (voor Guardian, Krant en Berichten).
pub fn render_note_body(state: &AppState, nb: &Value, lang: &'static str) -> String {
    if !nb.get("content").is_some_and(is_truthy) {
        return String::new();
    }
    let secret = state.cfg.session_secret.clone().unwrap_or_else(|| "klonkt-img-proxy".into());
    let proxy = |default_w: &'static str| {
        let sec = secret.clone();
        View::from_function(move |url: View, w: Option<View>| -> View {
            let Some(u) = url.as_str() else { return url };
            let low = u.to_ascii_lowercase();
            if !(low.starts_with("http://") || low.starts_with("https://")) {
                return url;
            }
            let width = w.filter(|v| view::truthy(v)).map(|v| view::js_string(&v)).unwrap_or_else(|| default_w.into());
            View::from(img_proxy_url(&sec, u, &width))
        })
    };
    let mut ctx: std::collections::BTreeMap<String, View> = std::collections::BTreeMap::new();
    ctx.insert("nb".into(), view::value(nb));
    ctx.insert("t".into(), translator(lang));
    ctx.insert("thumb".into(), proxy("480"));
    ctx.insert("avatar".into(), proxy("128"));
    let Ok(tpl) = state.views.get_template("partials/note-body.html") else {
        return String::new();
    };
    tpl.render(View::from(ctx)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_nonce_komt_op_elke_script_zonder_nonce() {
        let html = "<script>a</script><SCRIPT src=x></SCRIPT><script nonce=\"y\">b</script><script\tNONCE=z><p>&lt;script</p><scripts>";
        assert_eq!(
            inject_csp_nonce(html, "N"),
            "<script nonce=\"N\">a</script><script nonce=\"N\" src=x></SCRIPT><script nonce=\"y\">b</script><script\tNONCE=z><p>&lt;script</p><script nonce=\"N\"s>"
        );
    }

    #[test]
    fn de_versie_zoals_mensen_hem_lezen() {
        assert_eq!(display_version("2.0.0-experimental"), "2.0.0 - Experimental");
        assert_eq!(display_version("2.0.0-rc.1-final"), "2.0.0 - Rc 1 Final");
        assert_eq!(display_version("2.0.0"), "2.0.0");
        assert_eq!(display_version("2.0-x"), "2.0-x");
    }

    #[test]
    fn een_header_blijft_ascii() {
        assert_eq!(ascii_json(&json!({ "t": "Welkom — 🎵" })), r#"{"t":"Welkom \u2014 \ud83c\udfb5"}"#);
    }
}
