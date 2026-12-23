//! De twee poorten die server.js voor de rest van de app zette, na de
//! federatie, OpenWebAuth en OAuth:
//!
//! - `checkOrigin`, de lichte CSRF-verdediging: een verzoek dat iets wijzigt
//!   en een Origin meestuurt van een andere host, krijgt een 403. Zonder
//!   Origin mag het door (geen browser, dus geen CSRF), en `SameSite=Lax` op
//!   de sessiecookie is de tweede laag;
//! - de kijkerpoort: een kijkeraccount (rol `kijker`, of het oude
//!   `readonly`) mag alles zien en niets wijzigen. Dit is de enige
//!   schrijfpoort voor die accounts, dus hij sluit alles af wat geen GET, HEAD
//!   of OPTIONS is.
//!
//! In Node kwam elk verzoek dat de routes daarvoor niet afhandelden, langs deze
//! poorten: ook een POST op een pad dat alleen een GET-route heeft. Daarom
//! draaien ze hier op drie plekken: in de terugvalroute, bij een verkeerde
//! methode op een bestaand pad ([`fall_through`]), en in de routes die in Node
//! na de poorten kwamen (/auth).
//!
//! En de poortjes die een route zelf voor zich zet (`requireAuth`,
//! `requireGod`): wie niet ingelogd is, gaat naar het inlogformulier en komt
//! daarna terug. Nog geen route gebruikt ze; ze komen met de pagina's.
//! `requireSiteManager` wacht op `resolveSite` (stap 4).
//!

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;

use crate::ap::is_truthy;
use crate::app::AppState;
use crate::config::Config;
use crate::http::reply::Reply;
use crate::http::request::host_of;
use crate::js;
use crate::page_data;
use crate::render::{PageRequest, render_page};
use crate::session::Session;

/// GET, HEAD en OPTIONS wijzigen niets; de rest wel.
pub fn mutating(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// `req.get(name)`: de header als latin1-tekst, zoals Node hem gaf.
fn raw_header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name).map(|v| v.as_bytes().iter().map(|&b| b as char).collect())
}

/// `checkOrigin(req, res, next)`.
pub fn check_origin(cfg: &Config, method: &Method, headers: &HeaderMap) -> Option<Reply> {
    if !mutating(method) {
        return None;
    }
    let origin = raw_header(headers, "origin").filter(|o| !o.is_empty())?;
    // `hostOf(origin)` (shaer-21r2): ook een emoji-domein dat de URL-parser
    // weigert, en verder niets.
    let origin_host = host_of(&origin);
    if origin_host.is_empty() {
        return Some(Reply::new().status(StatusCode::FORBIDDEN).send("Ongeldige origin"));
    }
    // Achter een proxy is Host soms het adres van de backend; de host uit
    // PUBLIC_BASE_URL en X-Forwarded-Host stelt de beheerder of de proxy in,
    // en die kan een browser van een slachtoffer niet vervalsen.
    let mut allowed = vec![raw_header(headers, "host"), raw_header(headers, "x-forwarded-host")];
    if let Some(public) = cfg.public_base_url.as_deref().filter(|b| !b.is_empty()) {
        allowed.push(Some(host_of(public)));
    }
    if allowed.iter().flatten().any(|h| *h == origin_host) {
        return None;
    }
    Some(Reply::new().status(StatusCode::FORBIDDEN).send("Cross-origin request geweigerd"))
}

/// `isViewer(user)` uit middleware/auth.js.
pub fn is_viewer(user: Option<&Value>) -> bool {
    let Some(user) = user.filter(|u| is_truthy(u)) else { return false };
    user.get("role").and_then(Value::as_str) == Some("kijker") || user.get("readonly").is_some_and(is_truthy)
}

/// De kijkerpoort van server.js: `pages/viewer-blocked` in de shell, met een
/// 403. htmx wisselt niets om bij een 4xx; dus voor htmx een 200, en de
/// melding in #pcms-main.
pub async fn viewer_gate(state: &AppState, page: &PageRequest) -> Option<Response> {
    if !mutating(&page.method) || !is_viewer(page.user.as_ref()) {
        return None;
    }
    let htmx = page.header("hx-request").as_deref() == Some("true");
    let status = if htmx { StatusCode::OK } else { StatusCode::FORBIDDEN };
    // De wardpoort komt in server.js pas na deze poort: de vlag staat nog uit.
    let data = page_data! { "pageTitle": "Kijker-modus", "bodyClass": "on-special", "wardProfile": false };
    let (st, p) = (state.clone(), page.clone());
    let result = state
        .db
        .run(move |conn| render_page(conn, &st, &p, status, "pages/viewer-blocked", data))
        .await
        .map(|reply| match htmx {
            true => reply
                .set(HeaderName::from_static("hx-retarget"), "#pcms-main")
                .set(HeaderName::from_static("hx-reswap"), "innerHTML"),
            false => reply,
        });
    Some(super::respond(state, result, &page.method, &page.headers))
}

static WHILE_CLOSING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^/(?:account/(?:delete|download)|auth|lang|assets|media|themes|ap|\.well-known|nodeinfo)(?:/|$)").unwrap()
});

/// `whileClosing` uit server.js (`shaer-5k8g`): wie in PAP zijn account opheft
/// mag alleen nog naar de vertrekpagina, downloaden, in/uitloggen of taal kiezen.
async fn closing_gate(state: &AppState, page: &PageRequest) -> Option<Response> {
    if !state.cfg.pap || WHILE_CLOSING.is_match(&page.path) {
        return None;
    }
    let uid = page.user.as_ref().and_then(|u| u.get("id")).and_then(Value::as_str)?.to_owned();
    let headers = page.headers.clone();
    let (method, pap) = (page.method.clone(), state.cfg.pap);
    let closing = state.db.run(move |conn| crate::sites::pap_account_closing(conn, pap, Some(&uid))).await;
    match closing {
        Ok(true) => Some(Reply::redirect(StatusCode::SEE_OTHER, "/account/delete", &headers).finish(&method, &headers)),
        Ok(false) => None,
        Err(e) => Some(super::respond(state, Err(e), &method, &headers)),
    }
}

/// De poorten, in de volgorde van server.js: whileClosing (PAP), checkOrigin,
/// de kijkerpoort en de wardpoort.
pub async fn rest_of_app(state: &AppState, page: &PageRequest) -> Option<Response> {
    if let Some(r) = closing_gate(state, page).await {
        return Some(r);
    }
    if let Some(r) = check_origin(&state.cfg, &page.method, &page.headers) {
        return Some(r.finish(&page.method, &page.headers));
    }
    if let Some(r) = viewer_gate(state, page).await {
        return Some(r);
    }
    super::ward_profile::gate(state, page).await
}

/// `loginRedirect(req, res)` uit middleware/auth.js: naar het inlogformulier,
/// met de gevraagde URL als `next`. htmx volgt geen 302 naar een hele pagina,
/// dus die krijgt een 401 en `HX-Redirect`.
pub fn login_redirect_str(original: &str, headers: &HeaderMap) -> Reply {
    let target = format!("/auth/login?next={}", js::encode_uri_component(original));
    if raw_header(headers, "hx-request").as_deref() == Some("true") {
        return Reply::new()
            .set(HeaderName::from_static("hx-redirect"), &target)
            .status(StatusCode::UNAUTHORIZED)
            .send("Login required");
    }
    Reply::redirect(StatusCode::FOUND, &target, headers)
}

fn login_redirect(original: &Uri, headers: &HeaderMap) -> Reply {
    login_redirect_str(&original.to_string(), headers)
}

/// `requireAuth` op basis van een al gelezen [`PageRequest`] zonder `Session`-extensie.
pub fn require_auth_page(page: &PageRequest) -> Option<Reply> {
    page.user
        .as_ref()
        .filter(|u| is_truthy(u))
        .is_none()
        .then(|| login_redirect_str(&page.raw_uri, &page.headers))
}

/// `requireAuth`: alleen voor wie ingelogd is. `original` is
/// `req.originalUrl`.
pub fn require_auth(session: Option<&Session>, original: &Uri, headers: &HeaderMap) -> Option<Reply> {
    session.and_then(Session::user).is_none().then(|| login_redirect(original, headers))
}

/// `requireGod`: de beheerder, of een kijker (die mag Beheer zien; wijzigen
/// houdt de kijkerpoort tegen).
pub fn require_god(session: Option<&Session>, original: &Uri, headers: &HeaderMap) -> Option<Reply> {
    let Some(user) = session.and_then(Session::user) else { return Some(login_redirect(original, headers)) };
    let role = user.get("role").and_then(Value::as_str);
    (role != Some("god") && role != Some("kijker"))
        .then(|| Reply::new().status(StatusCode::FORBIDDEN).send("God role required"))
}

/// Een bestaand pad met een andere methode: in Express vond de router daar
/// niets en ging het verzoek door naar de rest van de app, dus langs de
/// poorten. axum geeft een 405; staat een poort dicht, dan wordt het diens
/// antwoord, anders maakt `express_methods` er de 404 van. OPTIONS beantwoordt
/// de router zelf, voor de poorten.
///
/// Binnen de ActivityPub-poort, zodat de rate-limitheaders die Node al gezet
/// had, ook hier op het antwoord staan.
pub async fn fall_through(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let page = PageRequest::from_parts(req.method(), req.headers(), req.uri(), req.extensions());
    let res = next.run(req).await;
    if res.status() != StatusCode::METHOD_NOT_ALLOWED || page.method == Method::OPTIONS {
        return res;
    }
    rest_of_app(&state, &page).await.unwrap_or(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn cfg(public: Option<&str>) -> Config {
        Config::from_lookup(|k| match k {
            "PUBLIC_BASE_URL" => public.map(str::to_owned),
            _ => None,
        })
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn alleen_een_vreemde_origin_wordt_geweigerd() {
        let c = cfg(None);
        let post = Method::POST;
        let status = |h: &HeaderMap| check_origin(&c, &post, h).map(|r| r.status_code().as_u16());
        assert_eq!(status(&headers(&[("host", "klonkt.test")])), None, "zonder Origin geen browser");
        assert_eq!(status(&headers(&[("host", "klonkt.test"), ("origin", "http://klonkt.test")])), None);
        assert_eq!(status(&headers(&[("host", "klonkt.test"), ("origin", "https://KLONKT.test:443")])), None);
        assert_eq!(status(&headers(&[("host", "klonkt.test"), ("origin", "https://kwaad.test")])), Some(403));
        assert_eq!(status(&headers(&[("host", "klonkt.test"), ("origin", "null")])), Some(403));
        assert_eq!(status(&headers(&[("host", "localhost:3000"), ("x-forwarded-host", "klonkt.test"), ("origin", "https://klonkt.test")])), None);
        assert_eq!(check_origin(&c, &Method::GET, &headers(&[("origin", "https://kwaad.test")])).map(|_| ()), None);
        let achter_proxy = cfg(Some("https://klonkt.test/"));
        assert!(check_origin(&achter_proxy, &post, &headers(&[("host", "127.0.0.1:3000"), ("origin", "https://klonkt.test")])).is_none());
    }

    #[test]
    fn wie_niet_ingelogd_is_gaat_naar_het_formulier_en_komt_terug() {
        let uri: Uri = "/account/x?a=1&b=%C3%A9".parse().unwrap();
        let r = require_auth(None, &uri, &HeaderMap::new()).expect("doorgestuurd");
        assert_eq!(r.status_code(), StatusCode::FOUND);
        let hx = require_auth(None, &uri, &headers(&[("hx-request", "true")])).expect("doorgestuurd");
        assert_eq!(hx.status_code(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            hx.header("hx-redirect").as_deref(),
            Some("/auth/login?next=%2Faccount%2Fx%3Fa%3D1%26b%3D%25C3%25A9")
        );
    }

    #[test]
    fn een_kijker_is_een_rol_of_het_oude_vlagje() {
        assert!(is_viewer(Some(&serde_json::json!({ "role": "kijker" }))));
        assert!(is_viewer(Some(&serde_json::json!({ "role": "god", "readonly": true }))));
        assert!(!is_viewer(Some(&serde_json::json!({ "role": "god", "readonly": false }))));
        assert!(!is_viewer(None));
    }
}
