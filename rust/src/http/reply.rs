//! Een antwoord zoals Express het verstuurt.
//!
//! De Node-routes eindigen in `res.send(tekst)` of `res.end()`, en Express doet
//! daar stilletjes meer bij dan de route zelf zegt: een charset in het
//! Content-Type, een zwakke ETag, en een 304 als de client die ETag al heeft.
//! Clients en caches rekenen daarop, dus [`Reply`] doet het ook. Zo leest een
//! overgezette route als de oude: status, headers, `send` of `end`.

use std::sync::LazyLock;

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LOCATION, VARY};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use regex::Regex;
use sha1::{Digest, Sha1};

#[derive(Debug)]
enum Payload {
    /// `res.send(tekst)`.
    Send(String),
    /// `res.send(buffer)`: binaire bytes (zonder utf8-charset op Content-Type).
    Bytes(Vec<u8>),
    /// `res.end()`: geen body, geen Content-Type, geen ETag.
    End,
    /// `res.end(body)`: precies deze bytes, zonder wat `send` erbij doet.
    Raw(String),
}

#[derive(Debug)]
pub struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    payload: Payload,
}

impl Default for Reply {
    fn default() -> Self {
        Reply { status: StatusCode::OK, headers: HeaderMap::new(), payload: Payload::End }
    }
}

impl Reply {
    pub fn new() -> Self {
        Self::default()
    }

    /// Verder op headers die al gezet zijn, zoals in Express, waar middleware
    /// eerder in de keten ze op hetzelfde antwoord-object had gezet.
    pub fn with_headers(headers: HeaderMap) -> Self {
        Reply { headers, ..Self::default() }
    }

    /// De headers die eerder in de keten al op het antwoord stonden, onder
    /// wat dit antwoord zelf zet (dat gaat voor, zoals `res.setHeader`).
    pub fn with_kept(mut self, kept: HeaderMap) -> Self {
        let mut name = None;
        for (n, v) in kept {
            if let Some(n) = n {
                name = Some(n);
            }
            let Some(n) = name.clone() else { continue };
            if !self.headers.contains_key(&n) || kept_more(&n) {
                self.headers.append(n, v);
            }
        }
        self
    }

    /// `res.status(n)`.
    pub fn status(mut self, status: StatusCode) -> Self {
        self.status = status;
        self
    }

    /// `res.set(naam, waarde)`: vervangt een eerdere waarde.
    pub fn set(mut self, name: HeaderName, value: &str) -> Self {
        let value = HeaderValue::from_str(value).expect("een header-waarde uit eigen code");
        self.headers.insert(name, value);
        self
    }

    /// `res.vary(naam)`: voegt `field` toe aan `Vary` als hij er nog niet staat.
    pub fn vary(self, field: &str) -> Self {
        let next = match self.headers.get(VARY).and_then(|v| v.to_str().ok()) {
            None => field.to_owned(),
            Some(existing) if existing.split(',').any(|p| p.trim().eq_ignore_ascii_case(field)) => {
                existing.to_owned()
            }
            Some(existing) => format!("{existing}, {field}"),
        };
        self.set(VARY, &next)
    }

    /// `res.type(t)`.
    pub fn content_type(self, value: &str) -> Self {
        self.set(CONTENT_TYPE, value)
    }

    /// `res.set('Cache-Control', v)`.
    pub fn cache_control(self, value: &str) -> Self {
        self.set(CACHE_CONTROL, value)
    }

    /// `res.send(tekst)`.
    pub fn send(mut self, body: impl Into<String>) -> Self {
        self.payload = Payload::Send(body.into());
        self
    }

    /// `res.send(buffer)`: binaire inhoud (zoals een PNG).
    pub fn send_bytes(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.payload = Payload::Bytes(body.into());
        self
    }

    /// `res.json(obj)`: `JSON.stringify`, en zonder eigen type `application/json`.
    pub fn json(self, obj: &serde_json::Value) -> Self {
        let r = if self.headers.contains_key(CONTENT_TYPE) { self } else { self.content_type("application/json") };
        r.send(crate::js::stringify(obj))
    }

    /// `res.sendStatus(code)`: de statustekst als platte tekst.
    pub fn send_status(self, status: StatusCode) -> Self {
        self.status(status).content_type("text/plain").send(status.canonical_reason().unwrap_or(""))
    }

    /// `res.redirect(status, url)` uit Express 4: Location door `encodeurl`, en
    /// een body naar wat de Accept-header vraagt (`res.format`): platte tekst,
    /// HTML, of niets. Zonder ETag, want Express eindigt hier met `end`.
    pub fn redirect(status: StatusCode, url: &str, request: &HeaderMap) -> Self {
        let address = crate::js::encode_url(url);
        let accept = request.get(axum::http::header::ACCEPT).and_then(|v| v.to_str().ok());
        let message = status.canonical_reason().unwrap_or("");
        let offered = [("text", "text/plain"), ("html", "text/html")];
        let mut r = Reply::new().status(status).set(LOCATION, &address).set(VARY, "Accept");
        let body = match super::negotiate::accepts(accept, &offered) {
            Some("text") => {
                r = r.content_type("text/plain; charset=utf-8");
                format!("{message}. Redirecting to {address}")
            }
            Some(_) => {
                r = r.content_type("text/html; charset=utf-8");
                format!("<p>{message}. Redirecting to {}</p>", crate::js::escape_html(&address))
            }
            None => String::new(),
        };
        r.payload = Payload::Raw(body);
        r
    }

    /// `res.end()`.
    pub fn end(mut self) -> Self {
        self.payload = Payload::End;
        self
    }

    pub fn status_code(&self) -> StatusCode {
        self.status
    }

    /// Een header die al gezet is.
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
    }

    /// Maak het HTTP-antwoord, met wat Express er bij `send` bijdoet. De methode
    /// en headers van het verzoek zijn nodig voor de 304.
    pub fn finish(self, method: &Method, request: &HeaderMap) -> Response {
        let Reply { mut status, mut headers, payload } = self;
        let body = match payload {
            Payload::End => Body::empty(),
            Payload::Raw(body) => Body::from(body),
            Payload::Send(body) => {
                let ct = headers
                    .get(CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(with_utf8_charset)
                    .unwrap_or_else(|| "text/html; charset=utf-8".into());
                headers.insert(CONTENT_TYPE, HeaderValue::from_str(&ct).expect("content-type"));
                finish_sendable(&mut status, &mut headers, method, request, body.into_bytes())
            }
            Payload::Bytes(body) => {
                if !headers.contains_key(CONTENT_TYPE) {
                    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
                }
                finish_sendable(&mut status, &mut headers, method, request, body)
            }
        };
        let mut res = Response::new(body);
        *res.status_mut() = status;
        *res.headers_mut() = headers;
        res
    }
}

fn finish_sendable(
    status: &mut StatusCode,
    headers: &mut HeaderMap,
    method: &Method,
    request: &HeaderMap,
    body: Vec<u8>,
) -> Body {
    if !headers.contains_key(ETAG) {
        headers.insert(ETAG, HeaderValue::from_str(&weak_etag(&body)).expect("etag"));
    }
    let etag = headers.get(ETAG).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let may_be_fresh =
        (*method == Method::GET || *method == Method::HEAD) && (status.is_success() || *status == StatusCode::NOT_MODIFIED);
    if may_be_fresh && is_fresh(request, &etag) {
        *status = StatusCode::NOT_MODIFIED;
    }
    if *status == StatusCode::NOT_MODIFIED || *status == StatusCode::NO_CONTENT {
        headers.remove(CONTENT_TYPE);
        Body::empty()
    } else {
        Body::from(body)
    }
}

/// Express' `setCharset(type, 'utf-8')`: elke tekst gaat als UTF-8 de deur uit.
fn with_utf8_charset(ct: &str) -> String {
    let mut parts = ct.split(';').map(str::trim).filter(|p| !p.is_empty());
    let mime = parts.next().unwrap_or("text/html").to_owned();
    let mut params: Vec<String> = parts
        .filter(|p| !p.to_ascii_lowercase().starts_with("charset="))
        .map(str::to_owned)
        .collect();
    params.push("charset=utf-8".into());
    params.sort();
    format!("{mime}; {}", params.join("; "))
}

/// De zwakke ETag van het npm-pakket `etag`: lengte in hex en de eerste 27
/// tekens van de base64-SHA-1 van de body.
/// Een header die meerdere keren mag staan (Set-Cookie): bij `with_kept`
/// komt hij erbij in plaats van vervangen te worden.
fn kept_more(name: &HeaderName) -> bool {
    name == axum::http::header::SET_COOKIE
}

pub fn weak_etag(body: &[u8]) -> String {
    let hash = STANDARD.encode(Sha1::digest(body));
    format!("W/\"{:x}-{}\"", body.len(), &hash[..27])
}

static NO_CACHE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|,)\s*?no-cache\s*?(?:,|$)").unwrap());

fn joined(headers: &HeaderMap, name: HeaderName) -> Option<String> {
    let all: Vec<&str> = headers.get_all(name).iter().filter_map(|v| v.to_str().ok()).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

/// Het npm-pakket `fresh`, voor een antwoord met alleen een ETag (deze server
/// zet geen Last-Modified, dus If-Modified-Since maakt nooit vers).
fn is_fresh(request: &HeaderMap, etag: &str) -> bool {
    let none_match = joined(request, IF_NONE_MATCH);
    let modified_since = joined(request, IF_MODIFIED_SINCE);
    if none_match.is_none() && modified_since.is_none() {
        return false;
    }
    if joined(request, CACHE_CONTROL).is_some_and(|cc| NO_CACHE.is_match(&cc)) {
        return false;
    }
    if let Some(nm) = none_match.filter(|nm| nm != "*") {
        if etag.is_empty() {
            return false;
        }
        let matches = nm
            .split([' ', ','])
            .filter(|t| !t.is_empty())
            .any(|t| t == etag || format!("W/{t}") == etag || t == format!("W/{etag}"));
        if !matches {
            return false;
        }
    }
    modified_since.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_etag_is_die_van_express() {
        // Gemeten aan de Node-server: 'bad resource' en de lege body.
        assert_eq!(weak_etag(b"bad resource"), "W/\"c-jA9TaLY/TiYP0FokMLUqVF80NBg\"");
        assert_eq!(weak_etag(b""), "W/\"0-2jmj7l5rSw0yVb/vlWAYkK/YBwk\"");
    }

    #[test]
    fn send_zet_een_utf8_charset() {
        assert_eq!(with_utf8_charset("application/json"), "application/json; charset=utf-8");
        assert_eq!(with_utf8_charset("application/jrd+json; charset=utf-8"), "application/jrd+json; charset=utf-8");
        assert_eq!(with_utf8_charset("text/plain;charset=latin1"), "text/plain; charset=utf-8");
    }

    fn req(pairs: &[(HeaderName, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(k.clone(), HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn vers_volgens_het_pakket_fresh() {
        let e = "W/\"c-abc\"";
        assert!(!is_fresh(&req(&[]), e));
        assert!(is_fresh(&req(&[(IF_NONE_MATCH, e)]), e));
        assert!(is_fresh(&req(&[(IF_NONE_MATCH, "\"x\", W/\"c-abc\"")]), e));
        assert!(is_fresh(&req(&[(IF_NONE_MATCH, "\"c-abc\"")]), e), "zwak vergelijken");
        assert!(is_fresh(&req(&[(IF_NONE_MATCH, "*")]), e));
        assert!(!is_fresh(&req(&[(IF_NONE_MATCH, e), (CACHE_CONTROL, "no-cache")]), e));
        assert!(!is_fresh(&req(&[(IF_NONE_MATCH, "\"ander\"")]), e));
        assert!(!is_fresh(&req(&[(IF_MODIFIED_SINCE, "Wed, 09 Dec 2026 18:44:53 GMT")]), e));
    }

    #[test]
    fn een_bekende_etag_geeft_304_zonder_body_of_type() {
        let etag = weak_etag(b"hallo");
        let res = Reply::new()
            .content_type("text/plain")
            .send("hallo")
            .finish(&Method::GET, &req(&[(IF_NONE_MATCH, &etag)]));
        assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
        assert!(res.headers().get(CONTENT_TYPE).is_none());
        let res = Reply::new()
            .status(StatusCode::NOT_FOUND)
            .send("weg")
            .finish(&Method::GET, &req(&[(IF_NONE_MATCH, &weak_etag(b"weg"))]));
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "alleen 2xx en 304 kunnen vers zijn");
    }
}
