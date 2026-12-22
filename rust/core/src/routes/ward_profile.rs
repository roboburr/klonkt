//! De wardmodus (middleware/ward-profile.js): een Klonkt met guardians laat een
//! bezoeker alleen het profiel zien (Robins ontwerp, 30-9).
//!
//! AAN ZOLANG DE SITE GUARDIANS HEEFT. Dat staat nergens opgeslagen, het volgt
//! uit de geaccepteerde guardianships (`list_guardians`); een lege set is de
//! weg terug naar een gewone Klonkt.
//!
//! Wat een bezoeker ziet: op `/` het profiel (`pages/ward-profile`), en elke
//! andere pagina stuurt terug naar dat profiel. Wat geen pagina is, krijgt een
//! lege 404. Standaard dicht: wat niet op de lijst hieronder staat, komt er
//! niet langs, zodat een nieuwe route niet vanzelf een kind openzet.
//!
//! Wie alles ziet: de beheerder en een kijker (op rol), en wie de site mag
//! beheren. De rol is die uit de sessie, zoals Node hem las.

use axum::http::{HeaderName, Method, StatusCode};
use axum::response::Response;
use rusqlite::Connection;
use serde_json::{Map, Value};

use crate::ap::is_truthy;
use crate::app::AppState;
use crate::http::negotiate::accepts;
use crate::http::reply::Reply;
use crate::render::{PageRequest, can_admin_site, primary_site, render_page};
use crate::{js, page_data};

/// Wat een bezoeker in de wardmodus wel bereikt. Een map telt met alles eronder.
/// De federatie hangt in server.js voor de poort en komt er nooit langs; ze
/// staat er toch, voor als iemand de volgorde ooit omgooit.
const OPEN_DIRS: [&str; 10] =
    ["/auth", "/account", "/admin", "/guardian", "/audio/stream", "/lang", "/ap", "/.well-known", "/nodeinfo", "/oauth"];
const OPEN_FILES: [&str; 5] = ["/manifest.webmanifest", "/favicon.svg", "/favicon.ico", "/sw.js", "/robots.txt"];

fn is_open_path(p: &str) -> bool {
    OPEN_FILES.contains(&p) || OPEN_DIRS.iter().any(|d| p == *d || p.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// `isWardSite(site)`: heeft deze site guardians?
pub fn is_ward_site(conn: &Connection, site: Option<&Value>) -> bool {
    let Some(slug) = site.and_then(|s| s.get("slug")).filter(|s| is_truthy(s)) else { return false };
    crate::ap::actor::list_guardians(conn, &js::to_js_string(slug)).is_ok_and(|g| !g.is_empty())
}

/// `seesWholeSite(user, site)`: ziet deze gebruiker de hele site?
pub fn sees_whole_site(conn: &Connection, user: Option<&Value>, site: Option<&Value>) -> bool {
    let Some(user) = user.filter(|u| is_truthy(u)) else { return false };
    if matches!(user.get("role").and_then(Value::as_str), Some("god" | "kijker")) {
        return true;
    }
    can_admin_site(conn, Some(user), site).unwrap_or(false)
}

/// `res.locals.wardProfile`: is dit een bezoeker van een ward-site? Dan biedt
/// de chrome niets aan wat toch dicht is.
pub fn ward_visitor(conn: &Connection, cfg: &crate::config::Config, user: Option<&Value>) -> rusqlite::Result<bool> {
    if cfg.pap {
        return Ok(false);
    }
    let site = primary_site(conn)?.map(Value::Object);
    Ok(is_ward_site(conn, site.as_ref()) && !sees_whole_site(conn, user, site.as_ref()))
}

/// De handle van de site op de fediverse: `@slug@host`, met de host uit
/// PUBLIC_BASE_URL of anders uit het verzoek.
fn handle_of(cfg: &crate::config::Config, req: &PageRequest, slug: &str) -> String {
    let host = cfg
        .public_base_url
        .as_deref()
        .and_then(|b| url::Url::parse(b).ok())
        .map(|u| match u.port() {
            Some(p) => format!("{}:{p}", crate::http::request::url_host(&u)),
            None => crate::http::request::url_host(&u),
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| req.header("host").unwrap_or_default());
    if host.is_empty() { format!("@{slug}") } else { format!("@{slug}@{host}") }
}

/// `wardProfileGate`: `None` als het verzoek verder mag, anders het antwoord.
pub async fn gate(state: &AppState, page: &PageRequest) -> Option<Response> {
    if state.cfg.pap {
        return None;
    }
    let (st, p) = (state.clone(), page.clone());
    let result = state
        .db
        .run(move |conn| -> rusqlite::Result<Option<Reply>> {
            let site = primary_site(conn)?.map(Value::Object);
            if !is_ward_site(conn, site.as_ref()) || sees_whole_site(conn, p.user.as_ref(), site.as_ref()) {
                return Ok(None);
            }
            if is_open_path(&p.path) {
                return Ok(None);
            }
            let read = p.method == Method::GET || p.method == Method::HEAD;
            if read && p.path == "/" {
                let site = site.expect("een ward-site heeft een site");
                return render_ward_profile(conn, &st, &p, &site).map(Some);
            }
            if read && p.header("hx-request").as_deref() == Some("true") {
                // Een htmx-navigatie zou het profiel als brokstuk in de pagina
                // zetten; HX-Redirect laat de browser echt naar het profiel gaan.
                return Ok(Some(Reply::new().set(HeaderName::from_static("hx-redirect"), "/").status(StatusCode::NO_CONTENT).end()));
            }
            let accept = p.header("accept");
            if read && accepts(accept.as_deref(), &[("html", "text/html"), ("json", "application/json")]) == Some("html") {
                return Ok(Some(Reply::redirect(StatusCode::FOUND, "/", &p.headers)));
            }
            Ok(Some(Reply::new().status(StatusCode::NOT_FOUND).end()))
        })
        .await
        .transpose()?;
    Some(super::respond(state, result, &page.method, &page.headers))
}

/// `renderWardProfile`: het profiel, in de shell.
fn render_ward_profile(conn: &Connection, state: &AppState, req: &PageRequest, site: &Value) -> rusqlite::Result<Reply> {
    let field = |k: &str| site.get(k).filter(|v| is_truthy(v)).cloned();
    let title = field("profile_name").or_else(|| field("title")).unwrap_or_else(|| site.get("slug").cloned().unwrap_or(Value::Null));
    let slug = js::to_js_string(site.get("slug").unwrap_or(&Value::Null));
    let links = parse_profile_links(site.get("profile_links"));
    let mut data: Map<String, Value> = page_data! { "pageTitle": title, "bodyClass": "on-ward-profile" };
    data.insert("wardHandle".into(), handle_of(&state.cfg, req, &slug).into());
    data.insert("wardLinks".into(), links);
    render_page(conn, state, req, StatusCode::OK, "pages/ward-profile", data)
}

/// `parseProfileLinks(json)` uit PlatformIcons.js: de lijst, of een lege.
fn parse_profile_links(v: Option<&Value>) -> Value {
    match v.filter(|v| is_truthy(v)).and_then(Value::as_str).and_then(|s| serde_json::from_str::<Value>(s).ok()) {
        Some(list @ Value::Array(_)) => list,
        _ => Value::Array(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wat_open_blijft() {
        assert!(is_open_path("/auth/login"));
        assert!(is_open_path("/auth"));
        assert!(is_open_path("/robots.txt"));
        assert!(is_open_path("/.well-known/webfinger"));
        assert!(!is_open_path("/authx"));
        assert!(!is_open_path("/"));
        assert!(!is_open_path("/een"));
        assert!(!is_open_path("/AUTH/login"));
    }
}
