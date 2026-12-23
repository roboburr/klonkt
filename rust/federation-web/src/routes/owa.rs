//! OpenWebAuth (FEP-61cf), uit `routes/openwebauth.js` en `services/OpenWebAuthService.js`:
//!
//! - `ALL /owa/token`: ondertekend (met `Signature` of `Authorization: Signature`)
//!   een eenmalig versleuteld token uitgeven voor een home instance;
//! - `POST /owa/login`: de bezoeker typt zijn adres, wij webfingeren het
//!   redirect-endpoint (zelfde host) en sturen hem daarheen;
//! - `GET /magic` en `POST /magic`: het toestemmingsscherm (`pages/owa-consent`)
//!   aan de home-kant met `owaMagicLimiter` (20/uur per site-slug);
//! - `GET /owa/logout`: weer anoniem;
//! - `redeem`: middleware die op `GET` naar `?owt=` (inwisselen voor `session.owa`)
//!   en `?zid=` (stroom starten) kijkt.

use std::sync::LazyLock;

use axum::extract::{Extension, OriginalUri, RawQuery, Request, State};
use axum::http::header::{ACCEPT, AUTHORIZATION, DATE, LOCATION};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use regex::Regex;
use rsa::Pkcs1v15Encrypt;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use url::Url;

use super::{read_body, respond};
use crate::ap::actor::get_or_create_keys;
use crate::ap::music::sql_json;
use crate::ap::transport::{
    SignedRequest, http_date_now, parse_private_key, parse_public_key, safe_fetch, sign_rsa_sha256, verify_request,
};
use crate::ap::{actor_id, is_truthy};
use crate::app::AppState;
use crate::config::Config;
use crate::db::DbError;
use crate::http::body::qs;
use crate::http::rate_limit::TOO_MANY;
use crate::http::reply::Reply;
use crate::http::request::url_host;
use crate::render::{PageRequest, page_response};
use crate::session::Session;
use crate::{js, page_data};

/// `TOKEN_TTL_MS`: tussen uitgeven en inwisselen zit alleen een redirect.
pub const TOKEN_TTL_MS: i64 = 3 * 60 * 1000;
pub const REL_TOKEN: &str = "http://purl.org/openwebauth/v1";
pub const REL_REDIRECT: &str = "http://purl.org/openwebauth/v1#redirect";

/// `sweepTokens(now)` en `issueToken(actorUri, now)`.
pub fn issue_token(conn: &Connection, actor_uri: &str, now_ms: i64) -> rusqlite::Result<String> {
    conn.execute("DELETE FROM owa_tokens WHERE created_at < ?", [now_ms - TOKEN_TTL_MS])?;
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).expect("willekeurige bytes");
    let token = URL_SAFE_NO_PAD.encode(raw);
    conn.execute(
        "INSERT INTO owa_tokens (token, actor_uri, created_at) VALUES (?,?,?)",
        params![token, actor_uri, now_ms],
    )?;
    Ok(token)
}

/// `redeemToken(token, now)`: eenmalig. De rij gaat altijd weg, ook als hij
/// te oud bleek, en wat over tijd is gaat mee.
pub fn redeem_token(conn: &Connection, token: &str, now_ms: i64) -> rusqlite::Result<Option<Value>> {
    if token.is_empty() {
        return Ok(None);
    }
    let row = conn
        .query_row("SELECT actor_uri, created_at FROM owa_tokens WHERE token = ?", [token], |r| {
            Ok((r.get::<_, rusqlite::types::Value>(0)?, r.get::<_, rusqlite::types::Value>(1)?))
        })
        .optional()?;
    if row.is_some() {
        conn.execute("DELETE FROM owa_tokens WHERE token = ?", [token])?;
    }
    conn.execute("DELETE FROM owa_tokens WHERE created_at < ?", [now_ms - TOKEN_TTL_MS])?;
    let Some((actor, created_at)) = row else { return Ok(None) };
    // `now - row.created_at > TOKEN_TTL_MS`; NaN is nooit groter.
    if now_ms as f64 - js::sql_to_number(&created_at) > TOKEN_TTL_MS as f64 {
        return Ok(None);
    }
    Ok(Some(sql_json(&actor)))
}

/// `encryptTokenFor(token, publicKeyPem)`: PKCS#1 v1.5 en base64url zonder `=`.
pub fn encrypt_token_for(token: &str, public_pem: &str) -> Option<String> {
    let key = parse_public_key(public_pem)?;
    let encrypted = key.encrypt(&mut rand_core::OsRng, Pkcs1v15Encrypt, token.as_bytes()).ok()?;
    Some(URL_SAFE_NO_PAD.encode(encrypted))
}

/// `decryptToken(encrypted, privatePem)`: uitpakken en controleren op de
/// URL-veilige tekenset (`[A-Za-z0-9._~-]{16,512}`).
pub fn decrypt_token(encrypted: &str, private_pem: &str) -> Option<String> {
    static TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._~-]{16,512}$").unwrap());
    let b64 = encrypted.replace('-', "+").replace('_', "/");
    let ct = STANDARD_NO_PAD.decode(b64.trim_end_matches('=').as_bytes()).ok()?;
    let key = parse_private_key(private_pem)?;
    let plain = key.decrypt(Pkcs1v15Encrypt, &ct).ok()?;
    let text = String::from_utf8(plain).ok()?;
    TOKEN_RE.is_match(&text).then_some(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handle {
    pub user: String,
    pub host: String,
    pub acct: String,
}

/// `parseHandle(input)`: `@iemand@ergens.nl`, `iemand@ergens.nl`, `acct:iemand@ergens.nl`.
pub fn parse_handle(input: &str) -> Option<Handle> {
    static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^@\s/]+)@([^@\s/]+)$").unwrap());
    static HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z0-9.-]+(:\d+)?$").unwrap());
    let s = input.trim();
    let s = if s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("acct:")) { &s[5..] } else { s };
    let s = s.strip_prefix('@').unwrap_or(s);
    let cap = HANDLE.captures(s)?;
    let user = cap[1].to_owned();
    let host = cap[2].to_ascii_lowercase();
    if !HOST.is_match(&host) {
        return None;
    }
    Some(Handle { acct: format!("{user}@{host}"), user, host })
}

/// `discoverRedirectEndpoint(handle)` via WebFinger + terugval op `/magic` (zelfde host).
pub async fn discover_redirect_endpoint(cfg: &Config, handle: &str) -> Option<String> {
    let h = parse_handle(handle)?;
    let wf_url = format!(
        "https://{}/.well-known/webfinger?resource={}",
        h.host,
        js::encode_uri_component(&format!("acct:{}", h.acct))
    );
    let mut href: Option<String> = None;
    if let Ok(r) = safe_fetch(
        cfg,
        Method::GET,
        &wf_url,
        vec![(ACCEPT.to_string(), "application/jrd+json, application/json".into())],
        None,
    )
    .await
        && (200..300).contains(&r.status)
        && let Ok(jrd) = serde_json::from_slice::<Value>(&r.body)
        && let Some(links) = jrd.get("links").and_then(Value::as_array)
    {
        for l in links {
            if l.get("rel").and_then(Value::as_str) == Some(REL_REDIRECT)
                && let Some(u) = l.get("href").and_then(Value::as_str).filter(|s| !s.is_empty())
            {
                href = Some(u.to_owned());
                break;
            }
        }
    }
    let endpoint = href.unwrap_or_else(|| format!("https://{}/magic", h.host));
    let parsed = Url::parse(&endpoint).ok()?;
    if url_host(&parsed).to_ascii_lowercase() != h.host {
        return None;
    }
    Some(endpoint)
}

pub fn to_bdest(url: &str) -> String {
    let mut out = String::with_capacity(url.len() * 2);
    for b in url.as_bytes() {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn from_bdest(hex: &str) -> Option<Url> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for chunk in hex.as_bytes().chunks_exact(2) {
        let s = std::str::from_utf8(chunk).ok()?;
        bytes.push(u8::from_str_radix(s, 16).ok()?);
    }
    let s = String::from_utf8(bytes).ok()?;
    let u = Url::parse(&s).ok()?;
    matches!(u.scheme(), "http" | "https").then_some(u)
}

pub fn build_redirect(endpoint: &str, return_url: &str) -> Option<String> {
    let mut u = Url::parse(endpoint).ok()?;
    u.query_pairs_mut().append_pair("owa", "1").append_pair("bdest", &to_bdest(return_url));
    Some(u.to_string())
}

pub async fn discover_token_endpoint(cfg: &Config, bdest: &Url) -> Option<String> {
    let origin = format!("{}://{}", bdest.scheme(), url_host(bdest));
    let wf_url = format!("{origin}/.well-known/webfinger?resource={}", js::encode_uri_component(&format!("{origin}/")));
    let r = safe_fetch(
        cfg,
        Method::GET,
        &wf_url,
        vec![(ACCEPT.to_string(), "application/jrd+json, application/json".into())],
        None,
    )
    .await
    .ok()?;
    if !(200..300).contains(&r.status) {
        return None;
    }
    let jrd: Value = serde_json::from_slice(&r.body).ok()?;
    let href = jrd
        .get("links")?
        .as_array()?
        .iter()
        .find(|l| l.get("rel").and_then(Value::as_str) == Some(REL_TOKEN))
        .and_then(|l| l.get("href").and_then(Value::as_str))
        .filter(|s| !s.is_empty())?;
    let parsed = Url::parse(href).ok()?;
    if parsed.origin() != bdest.origin() {
        return None;
    }
    Some(href.to_owned())
}

async fn request_token(cfg: &Config, endpoint: &str, key_id: &str, private_pem: &str) -> Option<String> {
    let u = Url::parse(endpoint).ok()?;
    let date = http_date_now();
    let mut nonce_raw = [0u8; 16];
    getrandom::fill(&mut nonce_raw).ok()?;
    let mut nonce = String::with_capacity(32);
    for b in nonce_raw {
        use std::fmt::Write;
        let _ = write!(nonce, "{b:02x}");
    }
    let target = match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_owned(),
    };
    let signing_string = format!(
        "(request-target): get {target}\nhost: {}\ndate: {date}\nx-open-web-auth: {nonce}",
        url_host(&u)
    );
    let sig = sign_rsa_sha256(private_pem, signing_string.as_bytes())?;
    let auth = format!(
        "Signature keyId=\"{key_id}\",algorithm=\"rsa-sha256\",headers=\"(request-target) host date x-open-web-auth\",signature=\"{sig}\""
    );
    let r = safe_fetch(
        cfg,
        Method::GET,
        endpoint,
        vec![
            (ACCEPT.to_string(), "application/json".into()),
            (DATE.to_string(), date),
            ("x-open-web-auth".into(), nonce),
            (AUTHORIZATION.to_string(), auth),
        ],
        None,
    )
    .await
    .ok()?;
    if !(200..300).contains(&r.status) {
        return None;
    }
    let j: Value = serde_json::from_slice(&r.body).ok()?;
    if j.get("success").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    j.get("encrypted_token").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn return_url_for(cfg: &Config, next: Option<&Value>) -> String {
    let base = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let mut p = next.map(js::to_js_string).unwrap_or_else(|| "/".into());
    if !p.starts_with('/') || p.starts_with("//") {
        p = "/".into();
    }
    format!("{base}{p}")
}

/// `metSignatureHeader`: vertaalt `Authorization: Signature ...` naar `Signature`.
fn with_signature_header(headers: &HeaderMap) -> HeaderMap {
    static SIG_AUTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^signature\s+").unwrap());
    if headers.contains_key("signature") {
        return headers.clone();
    }
    let Some(auth) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return headers.clone();
    };
    let Some(m) = SIG_AUTH.find(auth) else {
        return headers.clone();
    };
    let mut out = headers.clone();
    if let Ok(v) = HeaderValue::from_str(&auth[m.end()..]) {
        out.insert("signature", v);
    }
    out
}

/// `ALL /owa/token`: een ondertekend verzoek van de home instance wisselt uit voor een versleuteld token.
pub async fn token(State(state): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method;
    let orig = parts.extensions.get::<OriginalUri>().map_or_else(|| parts.uri.clone(), |o| o.0.clone());
    let raw_body = axum::body::to_bytes(body, crate::http::body::LIMIT).await.unwrap_or_default().to_vec();
    let headers_with_sig = with_signature_header(&parts.headers);
    let signed_req = SignedRequest {
        method: method.as_str().to_owned(),
        original_url: orig.to_string(),
        headers: headers_with_sig,
        raw_body,
        json_body: None,
    };

    let json_reply = |status: StatusCode, val: Value| Reply::new().status(status).json(&val).finish(&method, &parts.headers);
    let Some(verified) = verify_request(&state, &signed_req, None).await else {
        return json_reply(StatusCode::UNAUTHORIZED, json!({ "success": false }));
    };
    let Some(actor_uri) = verified.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned) else {
        return json_reply(StatusCode::UNAUTHORIZED, json!({ "success": false }));
    };
    let Some(pem) = verified
        .get("publicKey")
        .and_then(|k| k.get("publicKeyPem"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        return json_reply(StatusCode::BAD_REQUEST, json!({ "success": false }));
    };

    let now = jiff::Timestamp::now().as_millisecond();
    let issued = state.db.run(move |conn| issue_token(conn, &actor_uri, now)).await;
    let Ok(tok) = issued else {
        return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "success": false }));
    };
    let Some(encrypted) = encrypt_token_for(&tok, &pem) else {
        return json_reply(StatusCode::INTERNAL_SERVER_ERROR, json!({ "success": false }));
    };
    json_reply(StatusCode::OK, json!({ "success": true, "encrypted_token": encrypted }))
}

/// `POST /owa/login`: webfinger de bezoeker en stuur hem naar huis.
pub async fn login(State(state): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let (method, headers) = (parts.method, parts.headers);
    let body = match read_body(&state, &method, &headers, body).await {
        Ok(b) => b,
        Err(res) => return res,
    };
    let terug = return_url_for(&state.cfg, body.get("next"));
    let handle = body.get("handle").map(js::to_js_string).unwrap_or_default();
    let dest = match discover_redirect_endpoint(&state.cfg, &handle).await {
        Some(ep) => build_redirect(&ep, &terug).unwrap_or_else(|| terug.clone()),
        None => match Url::parse(&terug) {
            Ok(mut u) => {
                u.query_pairs_mut().append_pair("owa_error", "1");
                u.to_string()
            }
            Err(_) => format!("{terug}{}owa_error=1", if terug.contains('?') { '&' } else { '?' }),
        },
    };
    Reply::redirect(StatusCode::FOUND, &dest, &headers).finish(&method, &headers)
}

#[derive(Clone)]
struct EigenSite {
    slug: String,
    title: String,
}

fn eigen_sites(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<EigenSite>> {
    let mut stmt =
        conn.prepare("SELECT slug, title FROM sites WHERE owner_id = ? ORDER BY is_primary DESC, created_at ASC")?;
    let rows = stmt
        .query_map([user_id], |r| {
            Ok(EigenSite { slug: r.get(0)?, title: r.get::<_, Option<String>>(1)?.unwrap_or_default() })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// `GET /magic`: het toestemmingsscherm van de home-kant.
pub async fn magic_page(
    State(state): State<AppState>,
    page: PageRequest,
    RawQuery(query): RawQuery,
) -> Response {
    let q = query.as_deref().map(|s| qs(s.as_bytes())).unwrap_or_default();
    let raw_bdest = q.get("bdest").map(js::to_js_string).unwrap_or_default();
    let Some(bdest) = from_bdest(&raw_bdest) else {
        return Reply::new()
            .status(StatusCode::BAD_REQUEST)
            .content_type("text/plain")
            .send("bad bdest")
            .finish(&page.method, &page.headers);
    };
    let Some(uid) = page.user.as_ref().filter(|u| is_truthy(u)).and_then(|u| u.get("id")).map(js::to_js_string) else {
        let terug = format!("/magic?owa=1&bdest={}", js::encode_uri_component(&raw_bdest));
        let to = format!("/auth/login?next={}", js::encode_uri_component(&terug));
        return Reply::redirect(StatusCode::FOUND, &to, &page.headers).finish(&page.method, &page.headers);
    };
    let uid_db = uid.clone();
    let sites = match state.db.run(move |conn| eigen_sites(conn, &uid_db)).await {
        Ok(s) => s,
        Err(e) => return respond(&state, Err(e), &page.method, &page.headers),
    };
    if sites.is_empty() {
        return Reply::new()
            .status(StatusCode::FORBIDDEN)
            .content_type("text/plain")
            .send("geen eigen actor om mee te tekenen")
            .finish(&page.method, &page.headers);
    }
    let host = url_host(&bdest);
    let owa_sites: Vec<Value> = sites.into_iter().map(|s| json!({ "slug": s.slug, "title": s.title })).collect();
    let data = page_data! {
        "pageTitle": format!("Aanmelden bij {host}"),
        "bodyClass": "on-special",
        "owaHost": host,
        "owaBdest": raw_bdest,
        "owaSites": Value::Array(owa_sites),
    };
    page_response(&state, page, StatusCode::OK, "pages/owa-consent", data).await
}

/// `POST /magic`: de gebruiker gaf toestemming; ondertekend token ophalen en
/// ontsleutelen (`owaMagicLimiter` telt elke poging per site-slug).
pub async fn magic_post(State(state): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let (method, headers) = (parts.method, parts.headers);
    let session = parts.extensions.get::<Session>().cloned();
    let body = match read_body(&state, &method, &headers, body).await {
        Ok(b) => b,
        Err(res) => return res,
    };

    let uid = session
        .as_ref()
        .and_then(Session::user)
        .filter(is_truthy)
        .and_then(|u| u.get("id").map(js::to_js_string));
    let slug_key = body
        .get("slug")
        .filter(|v| is_truthy(v))
        .map(js::to_js_string)
        .or_else(|| uid.clone())
        .unwrap_or_else(|| "onbekend".into());
    let hit = state.owa_magic_limiter.hit(&format!("owa:{slug_key}"));
    if hit.limited {
        let mut res = Reply::new().status(StatusCode::TOO_MANY_REQUESTS).send(TOO_MANY).finish(&method, &headers);
        hit.apply(res.headers_mut());
        return res;
    }

    let finish = |reply: Reply| {
        let mut res = reply.finish(&method, &headers);
        hit.apply(res.headers_mut());
        res
    };
    let text_err = |st: StatusCode, msg: &str| finish(Reply::new().status(st).content_type("text/plain").send(msg));

    let raw_bdest = body.get("bdest").map(js::to_js_string).unwrap_or_default();
    let Some(mut bdest) = from_bdest(&raw_bdest) else {
        return text_err(StatusCode::BAD_REQUEST, "bad bdest");
    };
    let Some(uid) = uid else {
        return text_err(StatusCode::UNAUTHORIZED, "niet ingelogd");
    };
    let wanted_slug = body.get("slug").map(js::to_js_string).unwrap_or_default();
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/').to_owned();
    let chosen_keys = state
        .db
        .run(move |conn| -> rusqlite::Result<Option<(String, String)>> {
            let sites = eigen_sites(conn, &uid)?;
            let Some(chosen) = sites.iter().find(|s| s.slug == wanted_slug).or_else(|| sites.first()) else {
                return Ok(None);
            };
            let (_, priv_pem) = get_or_create_keys(conn, &chosen.slug)?;
            Ok(Some((chosen.slug.clone(), priv_pem)))
        })
        .await;
    let Ok(Some((chosen_slug, priv_pem))) = chosen_keys else {
        return text_err(StatusCode::FORBIDDEN, "geen eigen actor");
    };

    let Some(endpoint) = discover_token_endpoint(&state.cfg, &bdest).await else {
        return text_err(StatusCode::BAD_GATEWAY, "die site biedt geen OpenWebAuth aan");
    };
    let key_id = format!("{}#main-key", actor_id(&base, &chosen_slug));
    let Some(encrypted) = request_token(&state.cfg, &endpoint, &key_id, &priv_pem).await else {
        return text_err(StatusCode::BAD_GATEWAY, "geen token gekregen");
    };
    let Some(token) = decrypt_token(&encrypted, &priv_pem) else {
        return text_err(StatusCode::BAD_GATEWAY, "token onleesbaar");
    };
    bdest.query_pairs_mut().append_pair("owt", &token);
    let mut res = Reply::redirect(StatusCode::FOUND, bdest.as_str(), &headers).finish(&method, &headers);
    hit.apply(res.headers_mut());
    // `Location` ongeschonden bewaren via `Url`.
    if let Ok(hv) = HeaderValue::from_str(bdest.as_str()) {
        res.headers_mut().insert(LOCATION, hv);
    }
    res
}

/// De sleutel zoals qs hem las: `owt[]` en `owt[x]` horen bij `owt`.
fn qs_base(key: &str) -> &str {
    match key.find('[') {
        Some(i) if i > 0 && key[i..].contains(']') => &key[..i],
        _ => key,
    }
}

/// Een verzoek met `?owt=`: wat de middleware ervan nodig heeft, los van het
/// verzoek (een body is niet Sync, dus dat blijft niet geleend over een await).
pub struct Owt {
    token: String,
    headers: HeaderMap,
    session: Option<Session>,
    original: axum::http::Uri,
}

/// De middleware van routes/openwebauth.js kijkt alleen naar een GET met een
/// `owt` die iets is. `None`: niets te doen, het verzoek gaat door.
pub fn owt_of(req: &Request) -> Option<Owt> {
    if req.method() != Method::GET {
        return None;
    }
    let query = qs(req.uri().query()?.as_bytes());
    let owt = query.get("owt").filter(|v| is_truthy(v))?;
    Some(Owt {
        token: js::to_js_string(owt),
        headers: req.headers().clone(),
        session: req.extensions().get::<Session>().cloned(),
        original: req.extensions().get::<OriginalUri>().map_or_else(|| req.uri().clone(), |o| o.0.clone()),
    })
}

/// `?zid=` als er geen gast-actor in de sessie staat.
pub struct Zid {
    handle: String,
    headers: HeaderMap,
    original: axum::http::Uri,
}

pub fn zid_of(req: &Request) -> Option<Zid> {
    if req.method() != Method::GET {
        return None;
    }
    let query = qs(req.uri().query()?.as_bytes());
    let zid = query.get("zid").filter(|v| is_truthy(v))?;
    let session = req.extensions().get::<Session>();
    let has_guest = session
        .and_then(|s| s.get("owa"))
        .and_then(|o| o.get("actor").and_then(Value::as_str).map(|s| !s.is_empty()))
        .unwrap_or(false);
    if has_guest {
        return None;
    }
    Some(Zid {
        handle: js::to_js_string(zid),
        headers: req.headers().clone(),
        original: req.extensions().get::<OriginalUri>().map_or_else(|| req.uri().clone(), |o| o.0.clone()),
    })
}

/// Inwisselen, en door naar dezelfde URL zonder de token.
pub async fn redeem_owt(state: &AppState, owt: Owt) -> Response {
    let Owt { token, headers, session, original } = owt;
    let now = jiff::Timestamp::now().as_millisecond();
    // Een fout bij het inwisselen is in Node gewoon geen identiteit.
    let actor = state.db.run(move |conn| redeem_token(conn, &token, now)).await.ok().flatten();
    if let (Some(actor), Some(session)) = (actor.filter(is_truthy), session) {
        session.set("owa", json!({ "actor": actor, "at": now }));
    }
    // Alleen pad en query tellen; de basis is er omdat de parser er een wil.
    // Niet PUBLIC_BASE_URL: een emoji-domein dat hij niet leest gaf hier een
    // 500 (shaer-21r2).
    let target = Url::parse("https://localhost")
        .and_then(|b| b.join(&original.to_string()))
        .map(|u| without_token(&u))
        .map_err(|e| DbError::Js(format!("TypeError: Invalid URL: {e}")));
    let reply = target.map(|t| Reply::redirect(StatusCode::FOUND, &t, &headers));
    respond(state, reply, &Method::GET, &headers)
}

pub async fn start_zid(state: &AppState, zid: Zid) -> Response {
    let Zid { handle, headers, original } = zid;
    let path_without_zid = Url::parse("https://localhost")
        .and_then(|b| b.join(&original.to_string()))
        .map(|u| without_token(&u))
        .unwrap_or_else(|_| "/".into());
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let terug = format!("{base}{path_without_zid}");
    let dest = match discover_redirect_endpoint(&state.cfg, &handle).await {
        Some(ep) => build_redirect(&ep, &terug).unwrap_or(terug),
        None => terug,
    };
    Reply::redirect(StatusCode::FOUND, &dest, &headers).finish(&Method::GET, &headers)
}

/// Synchroon geëxtraheerde OpenWebAuth-middleware-actie (`?owt=` of `?zid=`).
pub enum MiddlewareAction {
    Owt(Owt),
    Zid(Zid),
}

/// Haalt `?owt=` of `?zid=` synchroon uit het verzoek zodat `&Request` niet over
/// een `.await` heen blijft leven.
pub fn middleware_action(req: &Request) -> Option<MiddlewareAction> {
    if let Some(owt) = owt_of(req) {
        return Some(MiddlewareAction::Owt(owt));
    }
    if let Some(zid) = zid_of(req) {
        return Some(MiddlewareAction::Zid(zid));
    }
    None
}

/// Voor `ap_gate` en `redeem`: verwerkt `?owt=` en `?zid=`.
pub async fn run_action(state: &AppState, act: MiddlewareAction) -> Response {
    match act {
        MiddlewareAction::Owt(owt) => redeem_owt(state, owt).await,
        MiddlewareAction::Zid(zid) => start_zid(state, zid).await,
    }
}

/// Pad en query zonder `owt` en `zid`, zoals `URLSearchParams` hem opnieuw
/// schreef. BEWUST ANDERS DAN NODE: Node haalde alleen de sleutels `owt` en
/// `zid` zelf weg, terwijl qs ook `owt[]=` als token las; zo'n URL stuurde
/// naar zichzelf door, eindeloos. Hier gaat alles weg wat qs als `owt` of
/// `zid` las.
fn without_token(u: &Url) -> String {
    let pairs: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !matches!(qs_base(k), "owt" | "zid"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if pairs.is_empty() {
        return u.path().to_owned();
    }
    let search = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish();
    format!("{}?{search}", u.path())
}

/// De middleware om de routes na de federatie.
pub async fn redeem(State(state): State<AppState>, req: Request, next: Next) -> Response {
    if let Some(act) = middleware_action(&req) {
        return run_action(&state, act).await;
    }
    next.run(req).await
}

/// `GET /owa/logout`: `session.owa` weg, en terug naar `?next=` op deze site.
pub async fn logout(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    session.remove("owa");
    let next = query.map(|q| qs(q.as_bytes())).and_then(|q| q.get("next").cloned()).filter(is_truthy);
    let path = next.map_or_else(|| "/".to_owned(), |v| js::to_js_string(&v));
    let path = if !path.starts_with('/') || path.starts_with("//") { "/".to_owned() } else { path };
    let base = state.cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    Reply::redirect(StatusCode::FOUND, &format!("{base}{path}"), &headers).finish(&method, &headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zonder(s: &str) -> String {
        without_token(&Url::parse("https://localhost").unwrap().join(s).unwrap())
    }

    #[test]
    fn de_token_gaat_uit_de_url_zoals_urlsearchparams_hem_schreef() {
        assert_eq!(zonder("/?owt=abc"), "/");
        assert_eq!(zonder("/a/b/?owt=abc&x=1&zid=a%40b"), "/a/b/?x=1");
        assert_eq!(zonder("/p?y=%20+%7e&owt=1"), "/p?y=++%7E");
        assert_eq!(zonder("/p?owt[]=1&owt%5Bx%5D=2&z=3"), "/p?z=3");
        assert_eq!(zonder("//kwaad.test/x?owt=1"), "/x", "een pad dat met // begint is een andere host");
    }

    #[test]
    fn versleutelen_bdest_en_handle() {
        use rsa::RsaPrivateKey;
        use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
        let priv_key = RsaPrivateKey::new(&mut rand_core::OsRng, 2048).unwrap();
        let pub_pem = priv_key.to_public_key().to_public_key_pem(LineEnding::LF).unwrap();
        let priv_pem = priv_key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();

        let tok = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789_-";
        let ct = encrypt_token_for(tok, &pub_pem).unwrap();
        assert_eq!(decrypt_token(&ct, &priv_pem).as_deref(), Some(tok));
        assert!(decrypt_token("ongeldig", &priv_pem).is_none());

        let u = from_bdest(&to_bdest("https://elders.example/pad?a=1")).unwrap();
        assert_eq!(u.as_str(), "https://elders.example/pad?a=1");
        assert!(from_bdest("zzzz").is_none());

        assert_eq!(
            parse_handle("acct:@Bob@Elders.Example").unwrap(),
            Handle { user: "Bob".into(), host: "elders.example".into(), acct: "Bob@elders.example".into() }
        );
        assert!(parse_handle("geen-host").is_none());
    }
}
