//! De premium- en audiopagina's die server.js voor de `/:slug`-route hing,
//! buiten PAP:
//!
//! - `GET /pers`: de perskit (routes/epk.js, `epk.rs`);
//! - `GET`, `POST /nieuwsbrief`, `GET /nieuwsbrief/bevestigen/:token` en
//!   `/nieuwsbrief/uitschrijven/:token`: de nieuwsbrief (newsletter.js,
//!   `newsletter.rs`), met de inschrijvingen in `subscribers.rs`;
//! - `GET /downloads`, `GET`, `POST /download/:id` en
//!   `GET /download/:id/bestand`: een nummer voor een e-mailadres
//!   (download.js, `download.rs`), alleen met audio;
//! - `GET /links` en `/links/go/:i`: de link-in-bio met zijn kliks
//!   (linkbio.js, `linkbio.rs`);
//! - `GET /embed`: de speler voor in een iframe elders (embed.js, `embed.rs`),
//!   alleen met audio;
//! - `GET /shows` en `POST /shows/notify`: de agenda (shows.js, `shows.rs`).
//!
//! Wat de routers van Express zelf deden, doet [`handle`] hier: een pad
//! matchen zonder op hoofdletters te letten, met of zonder slash aan het
//! eind; een parameter die `decodeURIComponent` niet kan lezen is een 400,
//! welke methode het ook is en of de pagina nu bestaat of niet; en OPTIONS
//! krijgt de methoden van het pad. Zei een route in Node `next()` (geen
//! premium, geen site, geen nummer), dan geeft [`handle`] `None` en gaat het
//! verzoek door naar de posts en de 404, net als daar.

mod download;
mod embed;
mod epk;
mod linkbio;
mod newsletter;
mod shows;
pub use klonkt_storage::subscribers;

use axum::http::header::ALLOW;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use rusqlite::Connection;
use serde_json::{Map, Value};

use super::{bad_param, respond};
use crate::app::AppState;
use crate::db::DbError;
use crate::http::reply::Reply;
use crate::js;
use crate::render::{PageRequest, premium_unlocked, primary_site};

/// Welke pagina een pad is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Pers,
    Newsletter,
    Confirm,
    Unsubscribe,
    Downloads,
    Download,
    File,
    Links,
    LinkGo,
    Embed,
    Shows,
    Notify,
}

/// Een route van een van de routers: het pad zoals Express het schreef, en
/// de methoden die het heeft.
struct Route {
    page: Page,
    pattern: &'static str,
    get: bool,
    post: bool,
    /// Alleen met audio (`audioEnabled()`): anders hing de router er niet.
    audio: bool,
}

const fn route(page: Page, pattern: &'static str, get: bool, post: bool, audio: bool) -> Route {
    Route { page, pattern, get, post, audio }
}

/// In de volgorde van server.js, en per router in de volgorde van de routes.
const ROUTES: &[Route] = &[
    route(Page::Pers, "/pers", true, false, false),
    route(Page::Newsletter, "/nieuwsbrief", true, true, false),
    route(Page::Confirm, "/nieuwsbrief/bevestigen/:token", true, false, false),
    route(Page::Unsubscribe, "/nieuwsbrief/uitschrijven/:token", true, false, false),
    route(Page::Downloads, "/downloads", true, false, true),
    route(Page::Download, "/download/:id", true, true, true),
    route(Page::File, "/download/:id/bestand", true, false, true),
    route(Page::Links, "/links", true, false, false),
    route(Page::LinkGo, "/links/go/:i", true, false, false),
    route(Page::Embed, "/embed", true, false, true),
    route(Page::Shows, "/shows", true, false, false),
    route(Page::Notify, "/shows/notify", false, true, false),
];

/// Het pad zoals de routers het zagen: server.js voegde de slashes vooraan
/// samen (een proxy stuurt soms `//pad`).
fn express_path(path: &str) -> String {
    match path.strip_prefix("//") {
        Some(_) => format!("/{}", path.trim_start_matches('/')),
        None => path.to_owned(),
    }
}

/// Een pad tegen een route van Express (`/download/:id/bestand`): de vaste
/// delen zonder op hoofdletters te letten, met of zonder één slash aan het
/// eind, een parameter niet leeg. Geeft de parameters zoals ze in het pad
/// staan, nog niet gedecodeerd.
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

/// De route bij een pad, met zijn parameters.
fn find<'a>(audio: bool, path: &'a str) -> Option<(&'static Route, Vec<&'a str>)> {
    ROUTES.iter().filter(|r| audio || !r.audio).find_map(|r| matches(r.pattern, path).map(|p| (r, p)))
}

/// Of de terugvalroute de body moet lezen: op de paden van een route die
/// `req.body` gebruikt. bodyParser las hem in Node voor elke methode, ook
/// zonder premium of audio; een onleesbare body was dan al een 400.
pub fn reads_body(page: &PageRequest) -> bool {
    let path = express_path(&page.path);
    ROUTES.iter().filter(|r| r.post).any(|r| matches(r.pattern, &path).is_some())
}

/// De routes van epk.js, newsletter.js, download.js, linkbio.js, embed.js en
/// shows.js: `Some` voor een verzoek dat daar hoort, anders `None`.
pub async fn handle(state: &AppState, page: &PageRequest) -> Option<Response> {
    let path = express_path(&page.path);
    let (route, raw) = find(state.cfg.audio, &path)?;
    // `req.path` na server.js: zonder de dubbele slash vooraan (de canonical).
    let collapsed;
    let page = if path != page.path {
        collapsed = PageRequest { path: path.clone(), ..page.clone() };
        &collapsed
    } else {
        page
    };
    let mut params = Vec::with_capacity(raw.len());
    for r in raw {
        match js::decode_uri_component(r) {
            Some(p) => params.push(p),
            None => return Some(bad_param(&state.cfg, r).finish(&page.method, &page.headers)),
        }
    }
    let param = params.into_iter().next().unwrap_or_default();
    let method = &page.method;
    if *method == Method::OPTIONS {
        return Some(options(route).finish(method, &page.headers));
    }
    let read = (*method == Method::GET || *method == Method::HEAD) && route.get;
    let post = *method == Method::POST && route.post;
    match route.page {
        Page::Pers if read => epk::page(state, page).await,
        Page::Newsletter if read => newsletter::form(state, page).await,
        Page::Newsletter if post => newsletter::subscribe(state, page).await,
        Page::Confirm if read => newsletter::confirm(state, page, param).await,
        Page::Unsubscribe if read => newsletter::unsubscribe(state, page, param).await,
        Page::Downloads if read => download::list(state, page).await,
        Page::Download if read => download::capture(state, page, param).await,
        Page::Download if post => download::unlock(state, page, param).await,
        Page::File if read => download::file(state, page, param).await,
        Page::Links if read => linkbio::page(state, page).await,
        Page::LinkGo if read => linkbio::go(state, page, param).await,
        Page::Embed if read => embed::player(state, page).await,
        Page::Shows if read => shows::page(state, page).await,
        Page::Notify if post => shows::notify(state, page).await,
        _ => None,
    }
}

/// Het antwoord van de router op OPTIONS: de methoden van het pad, in de
/// header en als body. HEAD hoort bij GET. Als de 405 van axum, met Allow:
/// `express_methods` om de hele router maakt daar het antwoord van Express
/// van, en haalt Allow van elk ander antwoord.
fn options(route: &Route) -> Reply {
    let mut methods = Vec::new();
    if route.get {
        methods.extend(["GET", "HEAD"]);
    }
    if route.post {
        methods.push("POST");
    }
    Reply::new().status(StatusCode::METHOD_NOT_ALLOWED).set(ALLOW, &methods.join(",")).end()
}

/// Een route in één databasetaak; `None` is `next()`, een fout de
/// foutpagina van server.js (ook een fout van JavaScript, [`DbError::Js`]).
async fn run<F>(state: &AppState, page: &PageRequest, f: F) -> Option<Response>
where
    F: FnOnce(&Connection, &AppState, &PageRequest) -> Result<Option<Reply>, DbError> + Send + 'static,
{
    let (st, p) = (state.clone(), page.clone());
    let result = state.db.run(move |conn| Ok(f(conn, &st, &p))).await.and_then(|r| r);
    Some(finish(state, page, result.transpose()?))
}

/// Het antwoord, of de foutpagina van server.js.
fn finish(state: &AppState, page: &PageRequest, result: Result<Reply, DbError>) -> Response {
    respond(state, result, &page.method, &page.headers)
}

/// `premiumUnlocked()` en `res.locals.site`: de hoofdsite, als de premiumlaag
/// open staat. Anders `next()`.
fn premium_site(conn: &Connection, state: &AppState) -> rusqlite::Result<Option<Value>> {
    if !premium_unlocked(conn, &state.cfg)? {
        return Ok(None);
    }
    Ok(primary_site(conn)?.map(Value::Object))
}

/// `String(v)` van een veld dat er ook niet kan zijn (`undefined`).
fn field_string(v: Option<&Value>) -> String {
    v.map_or_else(|| "undefined".to_owned(), js::to_js_string)
}

/// `x || ''` voor een veld: de waarde als tekst als hij waar is.
fn or_empty(v: Option<&Value>) -> String {
    v.filter(|v| crate::ap::is_truthy(v)).map(js::to_js_string).unwrap_or_default()
}

/// Het e-mailadres van wie ingelogd is, voor in het formulier: `fan.email`
/// als het een `@` heeft.
fn fan_email(page: &PageRequest) -> String {
    match page.user.as_ref().and_then(|u| u.get("email")) {
        Some(Value::String(e)) if e.contains('@') => e.clone(),
        _ => String::new(),
    }
}

/// `(req.body.email || '').trim()`. Een `email` die geen tekst is (een
/// herhaald veld, JSON) liet Node gooien.
fn body_email(body: &Map<String, Value>) -> Result<String, DbError> {
    match body.get("email").filter(|v| crate::ap::is_truthy(v)) {
        None => Ok(String::new()),
        Some(Value::String(s)) => Ok(js::trim(s).to_owned()),
        Some(_) => Err(DbError::Js("TypeError: (req.body.email || \"\").trim is not a function".into())),
    }
}

/// `fullUrl(req, p)` uit newsletter.js en shows.js: PUBLIC_BASE_URL, of
/// `https://` en de Host van het verzoek, zonder één slash aan het eind.
fn full_url(state: &AppState, page: &PageRequest, p: &str) -> String {
    let base = match state.cfg.public_base_url.as_deref() {
        Some(b) => b.to_owned(),
        None => format!("https://{}", page.header("host").unwrap_or_default()),
    };
    format!("{}{p}", base.strip_suffix('/').unwrap_or(&base))
}

/// `esc(s)` uit newsletter.js en shows.js, voor de HTML van een mail.
fn esc(v: Option<&Value>) -> String {
    or_empty(v).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paden_zoals_express_ze_matcht() {
        assert_eq!(matches("/pers", "/pers"), Some(vec![]));
        assert_eq!(matches("/pers", "/PERS/"), Some(vec![]));
        assert_eq!(matches("/pers", "/pers//"), None);
        assert_eq!(matches("/pers", "/pers/x"), None);
        assert_eq!(matches("/pers", "/"), None);
        assert_eq!(matches("/download/:id", "/Download/Ab%20c/"), Some(vec!["Ab%20c"]));
        assert_eq!(matches("/download/:id", "/download/"), None);
        assert_eq!(matches("/download/:id/bestand", "/download//bestand"), None);
        assert_eq!(matches("/download/:id/bestand", "/download/x/BESTAND"), Some(vec!["x"]));
        assert_eq!(express_path("//pers"), "/pers");
        assert_eq!(express_path("///links/go/1"), "/links/go/1");
    }

    #[test]
    fn zonder_audio_geen_downloads_en_geen_speler() {
        assert_eq!(find(true, "/embed").map(|(r, _)| r.page), Some(Page::Embed));
        assert!(find(false, "/embed").is_none());
        assert!(find(false, "/download/x").is_none());
        assert_eq!(find(false, "/links/go/3").map(|(r, p)| (r.page, p)), Some((Page::LinkGo, vec!["3"])));
    }

    #[test]
    fn options_noemt_de_methoden_van_het_pad() {
        let allow = |p: Page| options(ROUTES.iter().find(|r| r.page == p).unwrap()).header("allow");
        assert_eq!(allow(Page::Newsletter).as_deref(), Some("GET,HEAD,POST"));
        assert_eq!(allow(Page::Notify).as_deref(), Some("POST"));
        assert_eq!(allow(Page::Pers).as_deref(), Some("GET,HEAD"));
    }

    #[test]
    fn het_adres_uit_een_body() {
        let body = |v: Value| serde_json::from_value::<Map<String, Value>>(serde_json::json!({ "email": v })).unwrap();
        assert_eq!(body_email(&body(" a@b.nl \u{feff}".into())).unwrap(), "a@b.nl");
        assert_eq!(body_email(&body(Value::Null)).unwrap(), "");
        assert_eq!(body_email(&body(0.into())).unwrap(), "");
        assert!(body_email(&body(serde_json::json!(["a", "b"]))).is_err());
        assert_eq!(body_email(&Map::new()).unwrap(), "");
    }
}
