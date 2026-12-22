//! Het netwerk- en handtekeningentransport onder ActivityPub (`services/ap-transport.js`,
//! stap 3 van shaer-drc):
//!
//! - SSRF-poort (`is_blocked_ip`, `AP_ALLOW_HOSTS`, `safe_fetch`) met DNS-resolving vóór
//!   het verbinden en opnieuw per redirect-hop; cross-origin redirects strippen alle
//!   handtekening- en autorisatiekoppen.
//! - HTTP Signatures (`draft-cavage`, `rsa-sha256`): tekenen (`signed_get_headers`, `deliver`)
//!   en controleren (`verify_request`) met sleutelbinding (`key_binds`), `Date`-replayvenster,
//!   verplichte `Digest` op een body, en per-actor sleutelcache.
//! - `fetch_actor`: eerst lokaal (`local_actor`), anders eerst onbetekend, en alleen bij een
//!   `401`/`403` of ontbrekende sleutel ondertekend als een aangewezen ondertekenaar.

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::http::header::{ACCEPT, CONTENT_TYPE, DATE, HOST, LOCATION, USER_AGENT};
use axum::http::{Extensions, HeaderMap, Method, Uri};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::{BodyExt, Full};
use hyper::Request as HyperRequest;
use hyper::body::{Body as HyperBody, Bytes, Frame, Incoming, SizeHint};
use hyper_util::rt::TokioIo;
use regex::Regex;
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::pkcs1v15::{Signature as RsaSig, SigningKey, VerifyingKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::sha2::{Digest as Sha2Digest, Sha256};
use rsa::signature::{SignatureEncoding, Signer, Verifier};
use rsa::{RsaPrivateKey, RsaPublicKey};
use rusqlite::{Connection, OptionalExtension};
use rustls_pki_types::ServerName;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Url;

use super::actor::{ActorEnv, build_actor, get_or_create_keys};
use super::signers::{acting_as, key_fetch_signers, may_act_as, MAX_SIGNERS};
use crate::state::TransportState;
use crate::config::Config;
use crate::http::request::{Origin, url_host};
use crate::row::JsRow;
use crate::{js, sites};

const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const MEDIA_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 3;
const MAX_ACTOR_BYTES: usize = 2_000_000;
const MAX_JSON_BYTES: usize = 3_000_000;
const MAX_RESPONSE_BYTES: usize = 4_000_000;

static KLONKT_UA: LazyLock<String> =
    LazyLock::new(|| format!("Klonkt/{} (+https://klonkt.com)", crate::config::package_version()));

static TLS_CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    )
});

/// `isBlockedIp(ip)` uit `ap-transport.js`: privé-, loopback-, link-local- en
/// CGNAT-bereiken worden geweigerd op het eerste adres én elke redirect-hop.
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_v4(v4),
        IpAddr::V6(v6) => is_blocked_v6(v6),
    }
}

fn is_blocked_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 127
        || o[0] == 10
        || o[0] == 0
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 100 && (64..=127).contains(&o[1]))
}

fn is_blocked_v6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_blocked_v4(v4);
    }
    let s = ip.segments();
    (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xffff && (s[6] >> 8) == 172)
}

fn is_allowed_test_host(cfg: &Config, url: &Url) -> bool {
    !cfg.ap_allow_hosts.is_empty() && cfg.ap_allow_hosts.iter().any(|h| *h == url_host(url).to_ascii_lowercase())
}

async fn resolve_public_addrs(cfg: &Config, url: &Url) -> Result<Vec<SocketAddr>, String> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("ssrf-bad-scheme".into());
    }
    let host_raw = url.host_str().unwrap_or("");
    let host_bare = host_raw.trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or_else(|| "ssrf-bad-scheme".to_owned())?;
    let allowed = is_allowed_test_host(cfg, url);

    if let Ok(ip) = host_bare.parse::<IpAddr>() {
        if !allowed && is_blocked_ip(ip) {
            return Err("ssrf-blocked-ip".into());
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host_bare, port))
        .await
        .map_err(|e| format!("dns-lookup: {e}"))?
        .collect();
    if addrs.is_empty() || (!allowed && addrs.iter().any(|a| is_blocked_ip(a.ip()))) {
        return Err("ssrf-blocked-host".into());
    }
    Ok(addrs)
}

fn strip_signature_headers(headers: &mut Vec<(String, String)>) {
    headers.retain(|(k, _)| {
        !matches!(k.to_ascii_lowercase().as_str(), "signature" | "date" | "digest" | "authorization")
    });
}

/// Het antwoord van `safe_fetch`.
#[derive(Debug)]
pub struct FetchResponse {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

/// `safeFetch(url, opts, maxRedirects = 3)`: uitgaande HTTP/HTTPS met SSRF-poort
/// per hop en cross-origin strippen van ondertekende headers.
pub async fn safe_fetch(
    cfg: &Config,
    method: Method,
    url: &str,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
) -> Result<FetchResponse, String> {
    safe_fetch_redirects(cfg, method, url, headers, body, MAX_REDIRECTS).await
}

/// Variant met instelbaar redirect-maximum (`0` voor kale domein-resolutie).
pub async fn safe_fetch_redirects(
    cfg: &Config,
    method: Method,
    url: &str,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    max_redirects: usize,
) -> Result<FetchResponse, String> {
    safe_fetch_redirects_limited(cfg, method, url, headers, body, max_redirects, MAX_RESPONSE_BYTES).await
}

/// Als [`safe_fetch_redirects`], maar met eigen maximum aan antwoordbytes.
pub async fn safe_fetch_redirects_limited(
    cfg: &Config,
    method: Method,
    url: &str,
    mut headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    max_redirects: usize,
    max_bytes: usize,
) -> Result<FetchResponse, String> {
    let mut target = Url::parse(url).map_err(|e| format!("bad-url: {e}"))?;
    for hop in 0..=max_redirects {
        let resp = tokio::time::timeout(
            FETCH_TIMEOUT,
            fetch_once(cfg, &target, method.clone(), &headers, body.as_deref(), max_bytes),
        )
        .await
        .map_err(|_| "fetch-timeout".to_owned())??;
        let loc = if (300..400).contains(&resp.status) {
            resp.headers.get(LOCATION).and_then(|v| v.to_str().ok()).map(str::to_owned)
        } else {
            None
        };
        if let Some(loc) = loc
            && hop < max_redirects
        {
            let next = target.join(&loc).map_err(|e| format!("bad-redirect: {e}"))?;
            if next.origin() != target.origin() {
                strip_signature_headers(&mut headers);
            }
            target = next;
            continue;
        }
        return Ok(resp);
    }
    Err("too-many-redirects".into())
}

/// Een streamend antwoord waarvan de grootte pas wordt begrensd zodra de
/// route het mediatype heeft bepaald.
pub struct FetchMediaResponse {
    pub status: u16,
    pub headers: HeaderMap,
    incoming: Incoming,
}

impl FetchMediaResponse {
    pub fn into_body(self, max_bytes: usize) -> axum::body::Body {
        axum::body::Body::new(MediaBody::new(self.incoming, max_bytes, MEDIA_TIMEOUT))
    }
}

/// Begrens de body en geef een stilgevallen bron een time-out. De klok loopt
/// alleen als de afspeelclient op de volgende frame wacht. Zo mag een trage
/// download langer duren zolang er voortgang is.
struct MediaBody {
    inner: Option<Pin<Box<http_body_util::Limited<Incoming>>>>,
    waiting: Option<Pin<Box<tokio::time::Sleep>>>,
    timeout: Duration,
}

impl MediaBody {
    fn new(incoming: Incoming, max_bytes: usize, timeout: Duration) -> Self {
        Self {
            inner: Some(Box::pin(http_body_util::Limited::new(incoming, max_bytes))),
            waiting: None,
            timeout,
        }
    }
}

impl HyperBody for MediaBody {
    type Data = Bytes;
    type Error = axum::BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let Some(inner) = self.inner.as_mut() else { return Poll::Ready(None) };
        match inner.as_mut().poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                self.waiting = None;
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(result) => {
                self.inner = None;
                self.waiting = None;
                Poll::Ready(result)
            }
            Poll::Pending => {
                let timeout = self.timeout;
                let waiting = self.waiting.get_or_insert_with(|| Box::pin(tokio::time::sleep(timeout)));
                if waiting.as_mut().poll(cx).is_ready() {
                    self.inner = None;
                    self.waiting = None;
                    return Poll::Ready(Some(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "media-timeout").into())));
                }
                Poll::Pending
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.as_ref().is_none_or(|body| body.is_end_stream())
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.as_ref().map_or_else(|| SizeHint::with_exact(0), |body| body.size_hint())
    }
}

/// Media van bekende URL's ophalen met de gebruikelijke SSRF-poort en
/// redirectlimiet. De afspeelclient bepaalt via backpressure hoe snel de
/// upstream body wordt gelezen.
pub async fn safe_fetch_media_stream(
    cfg: &Config,
    url: &str,
    mut headers: Vec<(String, String)>,
) -> Result<FetchMediaResponse, String> {
    let mut target = Url::parse(url).map_err(|e| format!("bad-url: {e}"))?;
    let deadline = tokio::time::Instant::now() + MEDIA_TIMEOUT;
    for hop in 0..=MAX_REDIRECTS {
        let response = tokio::time::timeout_at(
            deadline,
            send_request_raw(cfg, &target, Method::GET, &headers, None),
        )
        .await
        .map_err(|_| "fetch-timeout".to_owned())??;
        let status = response.status().as_u16();
        if (300..400).contains(&status)
            && hop < MAX_REDIRECTS
            && let Some(location) = response.headers().get(LOCATION).and_then(|v| v.to_str().ok())
        {
            let next = target.join(location).map_err(|e| format!("bad-redirect: {e}"))?;
            if next.origin() != target.origin() {
                strip_signature_headers(&mut headers);
            }
            target = next;
            continue;
        }
        let (parts, incoming) = response.into_parts();
        return Ok(FetchMediaResponse { status, headers: parts.headers, incoming });
    }
    Err("too-many-redirects".into())
}

const MAX_REMOTE_IMAGE_BYTES: usize = 12 * 1024 * 1024;
const MAX_REMOTE_VIDEO_BYTES: usize = 64 * 1024 * 1024;

/// Haalt een externe afbeelding of videokop op voor `ThumbnailService::getRemoteThumbnail`,
/// met SSRF-poort per redirect-hop en de groottelimieten (12 MB beeld, 64 MB video of
/// 8 MB `Range`-kop). Geeft `Some((bytes, is_video))` terug of `None`.
pub async fn safe_fetch_remote_media(cfg: &Config, url: &str) -> Result<Option<(Vec<u8>, bool)>, String> {
    let mut target = Url::parse(url).map_err(|e| format!("bad-url: {e}"))?;
    let mut headers: Vec<(String, String)> = Vec::new();
    for hop in 0..=MAX_REDIRECTS {
        let res = tokio::time::timeout(
            FETCH_TIMEOUT,
            send_request_raw(cfg, &target, Method::GET, &headers, None),
        )
        .await
        .map_err(|_| "fetch-timeout".to_owned())??;
        let status = res.status().as_u16();
        let resp_headers = res.headers().clone();
        if (300..400).contains(&status)
            && hop < MAX_REDIRECTS
            && let Some(loc) = resp_headers.get(LOCATION).and_then(|v| v.to_str().ok())
        {
            let next = target.join(loc).map_err(|e| format!("bad-redirect: {e}"))?;
            if next.origin() != target.origin() {
                strip_signature_headers(&mut headers);
            }
            target = next;
            continue;
        }
        if !(200..300).contains(&status) {
            return Ok(None);
        }
        let ct = resp_headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let is_video = ct.starts_with("video/");
        if (!ct.starts_with("image/") && !is_video) || ct.starts_with("image/svg") {
            return Ok(None);
        }
        let clen = resp_headers
            .get(axum::http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if is_video {
            if clen > 0 && clen <= MAX_REMOTE_VIDEO_BYTES {
                let body = drain_body(res.into_body(), MAX_REMOTE_VIDEO_BYTES).await?;
                return Ok((!body.is_empty()).then_some((body, true)));
            }
            drop(res);
            let ranged = safe_fetch_redirects_limited(
                cfg,
                Method::GET,
                target.as_str(),
                vec![("Range".into(), "bytes=0-8388607".into())],
                None,
                MAX_REDIRECTS,
                MAX_REMOTE_VIDEO_BYTES,
            )
            .await?;
            if !((200..300).contains(&ranged.status) || ranged.status == 206) || ranged.body.is_empty() {
                return Ok(None);
            }
            return Ok(Some((ranged.body, true)));
        }
        if clen > MAX_REMOTE_IMAGE_BYTES {
            return Ok(None);
        }
        let body = drain_body(res.into_body(), MAX_REMOTE_IMAGE_BYTES).await?;
        return Ok(Some((body, false)));
    }
    Err("too-many-redirects".into())
}

async fn drain_body(mut incoming: hyper::body::Incoming, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|e| format!("read-body: {e}"))?;
        if let Some(chunk) = frame.data_ref() {
            if out.len() + chunk.len() > max_bytes {
                return Err("response-too-large".into());
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}

async fn send_over<S>(
    stream: S,
    target: &Url,
    method: Method,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<hyper::Response<hyper::body::Incoming>, String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("http-handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let pq = match target.query() {
        Some(q) => format!("{}?{q}", target.path()),
        None => target.path().to_owned(),
    };
    let pq = if pq.is_empty() { "/".to_owned() } else { pq };
    let mut builder = HyperRequest::builder().method(method).uri(pq).header(HOST, url_host(target));
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("user-agent")) {
        builder = builder.header(USER_AGENT, KLONKT_UA.as_str());
    }
    for (k, v) in headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    let payload = body.map(Bytes::copy_from_slice).unwrap_or_default();
    let req = builder.body(Full::new(payload)).map_err(|e| format!("build-req: {e}"))?;
    sender.send_request(req).await.map_err(|e| format!("send-req: {e}"))
}

async fn send_request_raw(
    cfg: &Config,
    target: &Url,
    method: Method,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<hyper::Response<hyper::body::Incoming>, String> {
    let addrs = resolve_public_addrs(cfg, target).await?;
    let tcp = TcpStream::connect(&addrs[..]).await.map_err(|e| format!("tcp-connect: {e}"))?;
    if target.scheme() == "https" {
        let host_bare = target.host_str().unwrap_or("").trim_matches(['[', ']']).to_owned();
        let server_name = ServerName::try_from(host_bare).map_err(|_| "tls-bad-sni".to_owned())?;
        let connector = TlsConnector::from(TLS_CONFIG.clone());
        let tls = connector.connect(server_name, tcp).await.map_err(|e| format!("tls-connect: {e}"))?;
        send_over(tls, target, method, headers, body).await
    } else {
        send_over(tcp, target, method, headers, body).await
    }
}

async fn fetch_once(
    cfg: &Config,
    target: &Url,
    method: Method,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    max_bytes: usize,
) -> Result<FetchResponse, String> {
    let res = send_request_raw(cfg, target, method, headers, body).await?;
    let status = res.status().as_u16();
    let resp_headers = res.headers().clone();
    let body = drain_body(res.into_body(), max_bytes).await?;
    Ok(FetchResponse { status, headers: resp_headers, body })
}

/// `asksForSignature(status)`.
pub fn asks_for_signature(status: u16) -> bool {
    status == 401 || status == 403
}

/// Formatteert het huidige tijdstip als HTTP-Date (`toUTCString`), zoals Node's `new Date().toUTCString()`.
pub fn http_date_now() -> String {
    jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .strftime("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

fn parse_http_date_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    jiff::fmt::rfc2822::parse(s)
        .map(|z| z.timestamp().as_millisecond())
        .ok()
        .or_else(|| js::date_parse(s).map(|t| t.as_millisecond()))
}

pub fn parse_public_key(pem: &str) -> Option<RsaPublicKey> {
    RsaPublicKey::from_public_key_pem(pem)
        .or_else(|_| RsaPublicKey::from_pkcs1_pem(pem))
        .ok()
}

pub fn parse_private_key(pem: &str) -> Option<RsaPrivateKey> {
    RsaPrivateKey::from_pkcs8_pem(pem)
        .or_else(|_| RsaPrivateKey::from_pkcs1_pem(pem))
        .ok()
}

pub fn sign_rsa_sha256(private_pem: &str, data: &[u8]) -> Option<String> {
    let key = parse_private_key(private_pem)?;
    let signer = SigningKey::<Sha256>::new(key);
    let sig = signer.sign(data);
    Some(STANDARD.encode(sig.to_bytes()))
}

fn verify_rsa_sha256(public_pem: &str, data: &[u8], sig_b64: &str) -> bool {
    let Ok(raw) = STANDARD.decode(sig_b64.trim().as_bytes()) else { return false };
    let Ok(sig) = RsaSig::try_from(raw.as_slice()) else { return false };
    let Some(key) = parse_public_key(public_pem) else { return false };
    VerifyingKey::<Sha256>::new(key).verify(data, &sig).is_ok()
}

fn sha256_digest_header(body: &[u8]) -> String {
    format!("SHA-256={}", STANDARD.encode(Sha256::digest(body)))
}

/// `localActor(actorUri)` uit `ActivityPubService.js`: een eigen actor op deze
/// server, direct uit de database (zonder netwerk), mét `local: true`.
pub fn local_actor(conn: &Connection, state: &TransportState, base: &str, actor_uri: &str) -> Option<Value> {
    let slug = sites::local_actor_slug(Some(base), actor_uri)?;
    if sites::pap_site_muted(conn, state.cfg.pap, &slug).unwrap_or(true) {
        return None;
    }
    let mut site = conn.query_row("SELECT * FROM sites WHERE slug = ?", [&slug], JsRow::from_row).optional().ok()??;
    let primary: Option<String> = conn
        .query_row("SELECT slug FROM sites WHERE is_primary = 1 LIMIT 1", [], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    if let Some(p) = primary {
        site.set("primary_slug", rusqlite::types::Value::Text(p));
    }
    let env = ActorEnv { base: base.trim_end_matches('/'), pap: state.cfg.pap, themes: &state.themes };
    let mut doc = build_actor(conn, &env, &site).ok()?;
    if let Some(m) = doc.as_object_mut() {
        m.insert("local".into(), Value::Bool(true));
    }
    Some(doc)
}

/// `signedGetHeaders(slug, url, accept)` voor het ondertekend ophalen namens `slug`.
pub fn signed_get_headers(
    conn: &Connection,
    cfg: &Config,
    slug: &str,
    url: &str,
    accept: &str,
) -> Option<Vec<(String, String)>> {
    let base = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    if base.is_empty() || slug.is_empty() || sites::pap_site_muted(conn, cfg.pap, slug).unwrap_or(true) {
        return None;
    }
    if !may_act_as(cfg, slug, url) {
        return None;
    }
    let u = Url::parse(url).ok()?;
    let me = super::actor_id(base, slug);
    let (_, priv_pem) = get_or_create_keys(conn, slug).ok()?;
    let date = http_date_now();
    let target = match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_owned(),
    };
    let signing_string = format!("(request-target): get {target}\nhost: {}\ndate: {date}", url_host(&u));
    let signature = sign_rsa_sha256(&priv_pem, signing_string.as_bytes())?;
    let sig_header = format!(
        "keyId=\"{me}#main-key\",algorithm=\"rsa-sha256\",headers=\"(request-target) host date\",signature=\"{signature}\""
    );
    Some(vec![
        (ACCEPT.to_string(), accept.to_owned()),
        (DATE.to_string(), date),
        ("signature".into(), sig_header),
    ])
}

/// `apGetJson(url, onStatus)`.
pub async fn ap_get_json(cfg: &Config, url: &str) -> (u16, Option<Value>) {
    let headers = vec![(ACCEPT.to_string(), "application/activity+json".to_owned())];
    let Ok(r) = safe_fetch(cfg, Method::GET, url, headers, None).await else {
        return (0, None);
    };
    if !(200..300).contains(&r.status) {
        return (r.status, None);
    }
    let len_hdr = r
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    if len_hdr > MAX_JSON_BYTES || r.body.len() > MAX_JSON_BYTES {
        return (r.status, None);
    }
    (r.status, serde_json::from_slice::<Value>(&r.body).ok())
}

/// `signedGetJson(slug, url)` met onbetekende terugval als `may_act_as` weigert (`KLONKT_SIGNER_GUARD=enforce`).
pub async fn signed_get_json(state: &TransportState, base: &str, slug: &str, url: &str) -> (u16, Option<Value>) {
    let url_s = url.to_owned();
    let slug_s = slug.to_owned();
    let base_s = base.to_owned();
    let st = state.clone();
    enum Pre {
        Muted,
        Local(Value),
        Headers(Option<Vec<(String, String)>>),
    }
    let pre = state
        .db
        .run(move |conn| -> rusqlite::Result<Pre> {
            let pap = st.cfg.pap;
            let pbu = st.cfg.public_base_url.as_deref();
            if sites::pap_actor_suspended(conn, pap, pbu, &url_s)? || sites::pap_site_muted(conn, pap, &slug_s)? {
                return Ok(Pre::Muted);
            }
            if let Some(doc) = local_actor(conn, &st, &base_s, &url_s) {
                return Ok(Pre::Local(doc));
            }
            Ok(Pre::Headers(signed_get_headers(conn, &st.cfg, &slug_s, &url_s, "application/activity+json")))
        })
        .await;
    let headers = match pre {
        Ok(Pre::Muted) | Err(_) => return (404, None),
        Ok(Pre::Local(doc)) => return (200, Some(doc)),
        Ok(Pre::Headers(None)) => return ap_get_json(&state.cfg, url).await,
        Ok(Pre::Headers(Some(h))) => h,
    };
    let Ok(r) = safe_fetch(&state.cfg, Method::GET, url, headers, None).await else {
        return (0, None);
    };
    if !(200..300).contains(&r.status) {
        return (r.status, None);
    }
    let len_hdr = r
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    if len_hdr > MAX_JSON_BYTES || r.body.len() > MAX_JSON_BYTES {
        return (r.status, None);
    }
    (r.status, serde_json::from_slice::<Value>(&r.body).ok())
}

/// `fetchActor(url, { asSlug, reason })`.
pub async fn fetch_actor(
    state: &TransportState,
    base: &str,
    url: &str,
    as_slugs: &[String],
    reason: &str,
) -> Option<Value> {
    let url_s = url.to_owned();
    let base_s = base.to_owned();
    let st = state.clone();
    enum LocalCheck {
        Blocked,
        Local(Value),
        Remote,
    }
    let local = state
        .db
        .run(move |conn| -> rusqlite::Result<LocalCheck> {
            let pap = st.cfg.pap;
            let pbu = st.cfg.public_base_url.as_deref();
            if sites::pap_actor_muted(conn, pap, pbu, &url_s)? || sites::pap_actor_departed(conn, pap, pbu, &url_s)? {
                return Ok(LocalCheck::Blocked);
            }
            if let Some(doc) = local_actor(conn, &st, &base_s, &url_s) {
                return Ok(LocalCheck::Local(doc));
            }
            Ok(LocalCheck::Remote)
        })
        .await;
    match local {
        Ok(LocalCheck::Blocked) | Err(_) => return None,
        Ok(LocalCheck::Local(doc)) => return Some(doc),
        Ok(LocalCheck::Remote) => {}
    }

    let mut status = 0u16;
    let mut doc: Option<Value> = None;
    let headers = vec![(ACCEPT.to_string(), "application/activity+json".to_owned())];
    if let Ok(r) = safe_fetch(&state.cfg, Method::GET, url, headers, None).await {
        status = r.status;
        if (200..300).contains(&status) {
            let len_hdr = r
                .headers
                .get(axum::http::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            if len_hdr > MAX_ACTOR_BYTES || r.body.len() > MAX_ACTOR_BYTES {
                return None;
            }
            doc = serde_json::from_slice::<Value>(&r.body).ok();
        }
    }
    let has_pem = doc
        .as_ref()
        .and_then(|d| d.get("publicKey"))
        .and_then(|k| k.get("publicKeyPem"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let signers: Vec<String> = as_slugs.iter().filter(|s| !s.is_empty()).take(MAX_SIGNERS).cloned().collect();
    if doc.is_some() && (signers.is_empty() || has_pem) {
        return doc;
    }
    if signers.is_empty() || (doc.is_none() && !asks_for_signature(status)) {
        return doc;
    }
    for slug in signers {
        let host = Url::parse(url).ok().map_or_else(|| "?".into(), |u| url_host(&u));
        tracing::info!("[AP] ondertekend als {slug} ({reason}) -> {host}");
        let (st_code, signed) = signed_get_json(state, base, &slug, url).await;
        if signed.as_ref().and_then(|d| d.get("id")).and_then(Value::as_str).is_some_and(|id| !id.is_empty()) {
            return signed;
        }
        if !asks_for_signature(st_code) {
            break;
        }
    }
    doc
}

/// Het binnenkomende verzoek dat `verify_request` controleert.
#[derive(Clone, Debug)]
pub struct SignedRequest {
    pub method: String,
    pub original_url: String,
    pub headers: HeaderMap,
    pub raw_body: Vec<u8>,
    pub json_body: Option<Value>,
}

impl SignedRequest {
    pub fn from_headers(method: &Method, uri: &Uri, ext: &Extensions, headers: &HeaderMap) -> Self {
        let orig = ext.get::<axum::extract::OriginalUri>().map_or(uri, |o| &o.0);
        Self {
            method: method.as_str().to_owned(),
            original_url: orig.to_string(),
            headers: headers.clone(),
            raw_body: Vec::new(),
            json_body: None,
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

fn parse_sig_params(sig_header: &str) -> HashMap<String, String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([a-zA-Z]+)="([^"]*)""#).unwrap());
    let mut map = HashMap::new();
    for cap in RE.captures_iter(sig_header) {
        map.insert(cap[1].to_owned(), cap[2].to_owned());
    }
    map
}

/// `keyBinds(actor, keyId)` uit `ap-transport.js`: de sleutel hoort op dezelfde
/// host als `actor.id` en verwijst naar exact deze `keyId` en `actor.id`.
pub fn key_binds(actor: &Value, key_id: &str) -> bool {
    let Some(key) = actor.get("publicKey").and_then(Value::as_object) else {
        return false;
    };
    if !key.get("publicKeyPem").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
        return false;
    }
    let Some(actor_id) = actor.get("id").and_then(Value::as_str) else {
        return false;
    };
    let (Ok(ku), Ok(au)) = (Url::parse(key_id), Url::parse(actor_id)) else {
        return false;
    };
    if url_host(&ku) != url_host(&au) {
        return false;
    }
    if let Some(kid) = key.get("id").and_then(Value::as_str).filter(|s| !s.is_empty())
        && kid != key_id
    {
        return false;
    }
    if let Some(owner) = key.get("owner").and_then(Value::as_str).filter(|s| !s.is_empty())
        && owner != actor_id
    {
        return false;
    }
    true
}

/// `signatureMatches(req, p, hs, pem)`.
pub fn signature_matches(cfg: &Config, req: &SignedRequest, sig_b64: &str, hs: &[&str], pem: &str) -> bool {
    let mut hosts = Vec::new();
    let mut push_host = |h: Option<String>| {
        if let Some(h) = h
            && !h.is_empty()
            && !hosts.contains(&h)
        {
            hosts.push(h);
        }
    };
    push_host(cfg.public_base_url.as_deref().and_then(|u| Url::parse(u).ok()).map(|u| url_host(&u)));
    push_host(req.header("x-forwarded-host").map(str::to_owned));
    push_host(req.header("host").map(str::to_owned));

    let path = if req.original_url.starts_with("//") {
        format!("/{}", req.original_url.trim_start_matches('/'))
    } else {
        req.original_url.clone()
    };
    let target = format!("{} {path}", req.method.to_ascii_lowercase());

    for host in hosts {
        let mut lines = Vec::with_capacity(hs.len());
        for &h in hs {
            if h == "(request-target)" {
                lines.push(format!("(request-target): {target}"));
            } else if h == "host" {
                lines.push(format!("host: {host}"));
            } else {
                lines.push(format!("{h}: {}", req.header(h).unwrap_or("")));
            }
        }
        if verify_rsa_sha256(pem, lines.join("\n").as_bytes(), sig_b64) {
            return true;
        }
    }
    false
}

/// `verifyRequest(req, asSlug)`: controleert een binnenkomende `Signature`, haalt zo
/// nodig het actor-document op (met sleutelcache + herhaalbegrenzing), en keurt `Date`
/// en eventuele `Digest` af op fouten.
pub async fn verify_request(state: &TransportState, req: &SignedRequest, as_slug: Option<&str>) -> Option<Value> {
    let sig_h = req.header("signature")?;
    let p = parse_sig_params(sig_h);
    let key_id = p.get("keyId").filter(|s| !s.is_empty())?.clone();
    let signature = p.get("signature").filter(|s| !s.is_empty())?.clone();
    let key_actor = key_id.split('#').next().unwrap_or("").to_owned();
    if key_actor.is_empty() {
        return None;
    }

    let hs_raw = p.get("headers").map(String::as_str).unwrap_or("(request-target) host date");
    let hs: Vec<&str> = hs_raw.split_whitespace().collect();

    let base = Origin::of(&state.cfg, &req.headers).base_url;
    let base_db = base.clone();
    let key_actor_db = key_actor.clone();
    let orig_url = req.original_url.clone();
    let json_body = req.json_body.clone();
    let as_slug_owned = as_slug.map(str::to_owned);
    let st = state.clone();

    enum ActorInit {
        Muted,
        Local(Value),
        Signers(Vec<String>),
    }
    let init = state
        .db
        .run(move |conn| -> rusqlite::Result<ActorInit> {
            let pap = st.cfg.pap;
            let pbu = st.cfg.public_base_url.as_deref();
            if sites::pap_actor_muted(conn, pap, pbu, &key_actor_db)? {
                return Ok(ActorInit::Muted);
            }
            if let Some(doc) = local_actor(conn, &st, &base_db, &key_actor_db) {
                return Ok(ActorInit::Local(doc));
            }
            let signers = key_fetch_signers(
                conn,
                pap,
                &base_db,
                &orig_url,
                json_body.as_ref(),
                as_slug_owned.as_deref(),
                &key_actor_db,
            );
            Ok(ActorInit::Signers(signers))
        })
        .await
        .ok()?;

    let (mut actor, mut is_local, signers) = match init {
        ActorInit::Muted => return None,
        ActorInit::Local(doc) => (Some(doc), true, vec![]),
        ActorInit::Signers(s) => (state.key_cache.get(&key_actor), false, s),
    };

    let matches = |doc: Option<&Value>| -> bool {
        let Some(d) = doc else { return false };
        if !key_binds(d, &key_id) {
            return false;
        }
        let Some(pem) = d.get("publicKey").and_then(|k| k.get("publicKeyPem")).and_then(Value::as_str) else {
            return false;
        };
        signature_matches(&state.cfg, req, &signature, &hs, pem)
    };

    let mut ok = matches(actor.as_ref());
    if !ok && !is_local && (actor.is_none() || state.key_cache.may_refetch(&key_actor)) {
        actor = verify_request_with_signers_fetch(state, &base, &key_actor, signers).await;
        ok = matches(actor.as_ref());
        is_local = actor.as_ref().and_then(|a| a.get("local")).and_then(Value::as_bool).unwrap_or(false);
        if let Some(ref doc) = actor
            && key_binds(doc, &key_id)
            && !is_local
        {
            state.key_cache.remember(&key_actor, doc);
        }
    } else if !ok && is_local {
        return None;
    }

    if !ok {
        return None;
    }

    // Replayverdediging: Date hoort getekend en binnen AP_SIG_MAX_SKEW_MIN.
    if !hs.contains(&"date") {
        return None;
    }
    let date_ms = req.header("date").and_then(parse_http_date_ms)?;
    let now_ms = jiff::Timestamp::now().as_millisecond();
    if (now_ms - date_ms).abs() > state.cfg.ap_sig_max_skew_ms {
        return None;
    }

    // Digest is verplicht bij een niet-lege body.
    if !req.raw_body.is_empty() {
        if !hs.contains(&"digest") {
            return None;
        }
        let exp = sha256_digest_header(&req.raw_body);
        if req.header("digest") != Some(exp.as_str()) {
            return None;
        }
    }

    actor
}

/// Optionele stap in het ophalen van een actor met ondertekende terugval als `fetch_actor`.
pub async fn verify_request_with_signers_fetch(
    state: &TransportState,
    base: &str,
    key_actor: &str,
    signers: Vec<String>,
) -> Option<Value> {
    acting_as(signers.clone(), "sleutel van afzender", fetch_actor(state, base, key_actor, &signers, "sleutel")).await
}

/// Helper voor een POST met draft-cavage `Signature` + `Digest` (`deliver` in `ap-transport.js`).
pub fn signed_post_headers(key_id: &str, private_pem: &str, url: &Url, body: &[u8]) -> Option<Vec<(String, String)>> {
    let date = http_date_now();
    let digest = sha256_digest_header(body);
    let signing_string = format!(
        "(request-target): post {}\nhost: {}\ndate: {date}\ndigest: {digest}",
        url.path(),
        url_host(url)
    );
    let sig = sign_rsa_sha256(private_pem, signing_string.as_bytes())?;
    let sig_header = format!(
        "keyId=\"{key_id}\",algorithm=\"rsa-sha256\",headers=\"(request-target) host date digest\",signature=\"{sig}\""
    );
    Some(vec![
        (CONTENT_TYPE.to_string(), "application/activity+json".to_owned()),
        (ACCEPT.to_string(), "application/activity+json".to_owned()),
        (DATE.to_string(), date),
        ("digest".into(), digest),
        ("signature".into(), sig_header),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
    use serde_json::json;

    #[tokio::test]
    async fn media_body_stopt_bij_stilte() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let cfg = Config::from_lookup(|k| (k == "AP_ALLOW_HOSTS").then(|| host.clone()));
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            loop {
                line.clear();
                assert!(socket.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" { break; }
            }
            socket.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\nabcd").await.unwrap();
            // Stuur niets meer. De time-out moet ook de upstreamverbinding sluiten.
            let mut extra = [0; 1024];
            assert_eq!(socket.read(&mut extra).await.unwrap(), 0);
        });
        let response = safe_fetch_media_stream(&cfg, &format!("http://{host}/video"), vec![]).await.unwrap();
        let mut body = MediaBody::new(response.incoming, 8, Duration::from_millis(100));
        assert_eq!(body.size_hint().exact(), Some(8));
        assert_eq!(body.frame().await.unwrap().unwrap().into_data().unwrap(), "abcd");
        let next = tokio::time::timeout(Duration::from_secs(2), body.frame()).await.unwrap().unwrap();
        assert_eq!(next.unwrap_err().downcast::<std::io::Error>().unwrap().kind(), std::io::ErrorKind::TimedOut);
        assert!(body.frame().await.is_none());
        tokio::time::timeout(Duration::from_secs(2), server).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn media_body_behoudt_voortgang_en_trailers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let cfg = Config::from_lookup(|k| (k == "AP_ALLOW_HOSTS").then(|| host.clone()));
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            assert!(socket.read(&mut request).await.unwrap() > 0);
            socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nTrailer: X-End\r\nConnection: close\r\n\r\n").await.unwrap();
            // De totale duur is langer dan de time-out, maar de stream maakt voortgang.
            for _ in 0..6 {
                socket.write_all(b"1\r\nx\r\n").await.unwrap();
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            socket.write_all(b"0\r\nX-End: done\r\n\r\n").await.unwrap();
        });
        let response = safe_fetch_media_stream(&cfg, &format!("http://{host}/video"), vec![]).await.unwrap();
        let body = MediaBody::new(response.incoming, 100, Duration::from_millis(300));
        let collected = tokio::time::timeout(Duration::from_secs(3), body.collect()).await.unwrap().unwrap();
        assert_eq!(collected.trailers().unwrap().get("x-end").unwrap(), "done");
        assert_eq!(collected.to_bytes(), "xxxxxx");
        server.await.unwrap();
    }

    #[test]
    fn ssrf_blokkeert_prive_adressen() {
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("10.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("172.16.0.1".parse().unwrap()));
        assert!(is_blocked_ip("172.31.255.255".parse().unwrap()));
        assert!(!is_blocked_ip("172.32.0.1".parse().unwrap()));
        assert!(is_blocked_ip("192.168.1.1".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("100.64.0.1".parse().unwrap()));
        assert!(is_blocked_ip("::1".parse().unwrap()));
        assert!(is_blocked_ip("fe80::1".parse().unwrap()));
        assert!(is_blocked_ip("fc00::1".parse().unwrap()));
        assert!(is_blocked_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("93.184.216.34".parse().unwrap()));
    }

    #[test]
    fn sleutelbinding_en_handtekening_kloppen() {
        let priv_key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
        let pub_pem = priv_key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap();
        let priv_pem = priv_key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();

        let actor = json!({
            "id": "https://elders.example/users/ann",
            "publicKey": {
                "id": "https://elders.example/users/ann#main-key",
                "owner": "https://elders.example/users/ann",
                "publicKeyPem": pub_pem,
            }
        });
        assert!(key_binds(&actor, "https://elders.example/users/ann#main-key"));
        assert!(!key_binds(&actor, "https://kwaad.example/users/ann#main-key"));
        assert!(!key_binds(&actor, "https://elders.example/users/bob#main-key"));

        let date = http_date_now();
        let signing = format!("(request-target): get /ap/notes/n1?x=1\nhost: klonkt.test\ndate: {date}");
        let sig_b64 = sign_rsa_sha256(&priv_pem, signing.as_bytes()).unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("klonkt.test"));
        headers.insert(DATE, HeaderValue::from_str(&date).unwrap());
        let req = SignedRequest {
            method: "GET".into(),
            original_url: "//ap/notes/n1?x=1".into(),
            headers,
            raw_body: vec![],
            json_body: None,
        };
        let cfg = Config::from_lookup(|_| None);
        assert!(signature_matches(&cfg, &req, &sig_b64, &["(request-target)", "host", "date"], &pub_pem));
        assert!(parse_http_date_ms(&date).is_some());
    }
}
