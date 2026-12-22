//! De beveiligingsheaders van src/server.js: helmet 7 met Klonkts eigen CSP,
//! HSTS en frameguard, plus de Permissions-Policy.
//!
//! De waarden zijn gemeten aan de draaiende Node-server en staan hier letterlijk,
//! in de volgorde waarin helmet ze schrijft. Elk antwoord krijgt ze, ook een 404
//! of een 429, net als in Node, waar helmet vóór elke route draait. Een route die
//! zelf een van deze headers zet, wint (in Node overschreef `res.set` in de route
//! wat helmet eerder had gezet).

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::app::AppState;

/// De nonce van dit verzoek voor de strikte script-src. Elke `<script>`-tag in
/// een pagina krijgt hem (middleware/render.js, injectCspNonce); de templates
/// halen hem uit de request-extensies zodra er HTML-pagina's in Rust zijn.
#[derive(Clone, Debug)]
pub struct CspNonce(pub String);

impl CspNonce {
    /// 16 willekeurige bytes in base64, als `crypto.randomBytes(16).toString('base64')`.
    pub fn generate() -> CspNonce {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).expect("het besturingssysteem levert willekeur");
        CspNonce(STANDARD.encode(bytes))
    }
}

/// De Content-Security-Policy, in de volgorde van helmet: eerst Klonkts eigen
/// directieven, dan de standaarden van helmet die niet overschreven zijn.
pub fn content_security_policy(nonce: &str) -> String {
    [
        "default-src 'none'".to_owned(),
        format!("script-src 'strict-dynamic' 'nonce-{nonce}'"),
        "script-src-attr 'none'".into(),
        "style-src 'self' 'unsafe-inline'".into(),
        "img-src 'self' data: https: blob:".into(),
        "connect-src 'self' wss: ws: https://*.spotifycdn.com https://*.scdn.co".into(),
        "media-src 'self' https: blob:".into(),
        "font-src 'self'".into(),
        "frame-src 'self' https:".into(),
        "manifest-src 'self'".into(),
        "worker-src 'self' blob:".into(),
        "base-uri 'self'".into(),
        "form-action 'self'".into(),
        "frame-ancestors 'self'".into(),
        "object-src 'none'".into(),
        "upgrade-insecure-requests".into(),
    ]
    .join(";")
}

/// HSTS: standaard alleen een lange max-age, veilig op elk domein. Met
/// HSTS_STRICT=1 ook includeSubDomains en preload, alleen voor domeinen die je
/// helemaal zelf hebt.
pub fn strict_transport_security(strict: bool) -> &'static str {
    if strict { "max-age=31536000; includeSubDomains; preload" } else { "max-age=31536000" }
}

/// Alle headers voor één antwoord, in de volgorde van helmet.
pub fn headers_for(nonce: &str, hsts_strict: bool) -> Vec<(HeaderName, String)> {
    let h = |name: &'static str, v: &str| (HeaderName::from_static(name), v.to_owned());
    vec![
        h("content-security-policy", &content_security_policy(nonce)),
        h("cross-origin-opener-policy", "same-origin"),
        h("cross-origin-resource-policy", "same-origin"),
        h("origin-agent-cluster", "?1"),
        h("referrer-policy", "strict-origin-when-cross-origin"),
        h("strict-transport-security", strict_transport_security(hsts_strict)),
        h("x-content-type-options", "nosniff"),
        h("x-dns-prefetch-control", "off"),
        h("x-download-options", "noopen"),
        h("x-frame-options", "SAMEORIGIN"),
        h("x-permitted-cross-domain-policies", "none"),
        h("x-xss-protection", "0"),
        // Krachtige functies die Klonkt nooit gebruikt uit, en de Topics API ook.
        h("permissions-policy", "camera=(), microphone=(), geolocation=(), browsing-topics=()"),
    ]
}

/// Headers die een route weghaalde (`res.removeHeader`), op de extensies van
/// het antwoord. In Node had helmet ze al gezet en haalde de route ze weg;
/// hier komen ze er dus niet bij.
#[derive(Clone, Debug)]
pub struct Removed(pub &'static [&'static str]);

fn apply(headers: &mut HeaderMap, list: Vec<(HeaderName, String)>) {
    for (name, value) in list {
        if !headers.contains_key(&name) {
            headers.insert(name, HeaderValue::from_str(&value).expect("vaste header-waarde"));
        }
    }
}

/// De middleware: een nonce in het verzoek, de headers op het antwoord.
pub async fn security_headers(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let nonce = CspNonce::generate();
    req.extensions_mut().insert(nonce.clone());
    let mut res = next.run(req).await;
    let removed = res.extensions_mut().remove::<Removed>();
    let list = headers_for(&nonce.0, state.cfg.hsts_strict);
    let list = list.into_iter().filter(|(n, _)| !removed.as_ref().is_some_and(|r| r.0.contains(&n.as_str()))).collect();
    apply(res.headers_mut(), list);
    // Voor de 404 van een verkeerde methode (routes::express_methods), die
    // buiten deze laag de pagina rendert.
    res.extensions_mut().insert(nonce);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_csp_is_die_van_de_node_server() {
        assert_eq!(
            content_security_policy("N"),
            "default-src 'none';script-src 'strict-dynamic' 'nonce-N';script-src-attr 'none';style-src 'self' 'unsafe-inline';img-src 'self' data: https: blob:;connect-src 'self' wss: ws: https://*.spotifycdn.com https://*.scdn.co;media-src 'self' https: blob:;font-src 'self';frame-src 'self' https:;manifest-src 'self';worker-src 'self' blob:;base-uri 'self';form-action 'self';frame-ancestors 'self';object-src 'none';upgrade-insecure-requests"
        );
    }

    #[test]
    fn de_nonce_is_elke_keer_anders_en_24_tekens() {
        let (a, b) = (CspNonce::generate(), CspNonce::generate());
        assert_ne!(a.0, b.0);
        assert_eq!(a.0.len(), 24);
    }

    #[test]
    fn een_header_van_de_route_wint() {
        let mut h = HeaderMap::new();
        h.insert("x-frame-options", HeaderValue::from_static("DENY"));
        apply(&mut h, headers_for("N", false));
        assert_eq!(h["x-frame-options"], "DENY");
        assert_eq!(h["x-xss-protection"], "0");
    }
}
