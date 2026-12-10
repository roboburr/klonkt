//! OpenWebAuth (FEP-61cf), uit routes/openwebauth.js en
//! services/OpenWebAuthService.js, voor zover het alleen de sessie raakt:
//!
//! - `?owt=` op elk GET-verzoek dat de federatie niet zelf afhandelde: de
//!   token eenmalig inwisselen voor een gast-identiteit in de sessie
//!   (`session.owa`), en hem dan uit de URL halen, zodat hij niet in de
//!   geschiedenis of een gedeelde link blijft staan. Een onbekende, al
//!   gebruikte of te oude token (drie minuten) geeft geen identiteit, maar
//!   wordt wel weggehaald;
//! - `GET /owa/logout`: weer anoniem; een lokale inlog blijft.
//!
//! WAT NOG NIET MEEKOMT (stap 5): `?zid=` (de stroom starten: de server van
//! de bezoeker opzoeken), `POST /owa/login`, `/owa/token` (ondertekend een
//! token uitgeven) en `/owa/magic`. Die halen een andere server op.

use axum::extract::{Extension, OriginalUri, RawQuery, Request, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use url::Url;

use super::respond;
use crate::ap::is_truthy;
use crate::ap::music::sql_json;
use crate::app::AppState;
use crate::db::DbError;
use crate::http::body::qs;
use crate::http::reply::Reply;
use crate::js;
use crate::session::Session;

/// `TOKEN_TTL_MS`: tussen uitgeven en inwisselen zit alleen een redirect.
pub const TOKEN_TTL_MS: i64 = 3 * 60 * 1000;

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

/// Inwisselen, en door naar dezelfde URL zonder de token.
pub async fn redeem_owt(state: &AppState, owt: Owt) -> Response {
    let Owt { token, headers, session, original } = owt;
    let now = jiff::Timestamp::now().as_millisecond();
    // Een fout bij het inwisselen is in Node gewoon geen identiteit.
    let actor = state.db.run(move |conn| redeem_token(conn, &token, now)).await.ok().flatten();
    if let (Some(actor), Some(session)) = (actor.filter(is_truthy), session) {
        session.set("owa", json!({ "actor": actor, "at": now }));
    }
    let base = state.cfg.public_base_url.as_deref().unwrap_or("https://localhost");
    let target = Url::parse(base)
        .and_then(|b| b.join(&original.to_string()))
        .map(|u| without_token(&u))
        .map_err(|e| DbError::Js(format!("TypeError: Invalid URL: {e}")));
    let reply = target.map(|t| Reply::redirect(StatusCode::FOUND, &t, &headers));
    respond(state, reply, &Method::GET, &headers)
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
    match owt_of(&req) {
        Some(owt) => redeem_owt(&state, owt).await,
        None => next.run(req).await,
    }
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
}
