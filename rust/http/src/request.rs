//! Wat een route over het verzoek wil weten: onder welke basis-URL de server
//! gezien wordt, en wie er vraagt (voor de rate limit).
//!
//! Express rekent dit uit met `trust proxy`; deze functies doen precies dat voor
//! de ene instelling die Klonkt gebruikt: één proxy vertrouwen, of geen.

use std::net::SocketAddr;

use axum::http::HeaderMap;
use axum::http::header::HOST;
use url::Url;

use crate::config::Config;
use crate::js;

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// `req.protocol`: met een vertrouwde proxy het eerste deel van
/// X-Forwarded-Proto, anders `http` (TLS eindigt nooit bij deze server).
pub fn protocol<'a>(cfg: &Config, headers: &'a HeaderMap) -> &'a str {
    if cfg.trust_proxy {
        if let Some(h) = header(headers, "x-forwarded-proto").filter(|h| !h.is_empty()) {
            return h.split(',').next().unwrap_or(h).trim();
        }
    }
    "http"
}

/// `req.get('host')`. Ontbreekt hij, dan schreef Express letterlijk `undefined`
/// in de URL; dat is hier hetzelfde, zodat het gedrag niet stilletjes verschuift.
pub fn host_header(headers: &HeaderMap) -> &str {
    headers.get(HOST).and_then(|v| v.to_str().ok()).unwrap_or("undefined")
}

/// Hoe de buitenwereld deze server ziet, per verzoek.
#[derive(Clone, Debug)]
pub struct Origin {
    /// `baseUrl(req)`: PUBLIC_BASE_URL, of protocol en Host van het verzoek,
    /// zonder slash aan het eind.
    pub base_url: String,
    /// `hostOf(req)`: de host van die basis, zoals de URL-parser hem schrijft
    /// (kleine letters, punycode, poort alleen als die niet de standaard is).
    pub host: String,
}

impl Origin {
    pub fn of(cfg: &Config, headers: &HeaderMap) -> Origin {
        let raw = match &cfg.public_base_url {
            Some(b) => b.clone(),
            None => format!("{}://{}", protocol(cfg, headers), host_header(headers)),
        };
        let base_url = raw.trim_end_matches('/').to_owned();
        // `siteHost(baseUrl(req)) || req.get('host')` (shaer-21r2).
        let host = Some(host_of(&base_url)).filter(|h| !h.is_empty()).unwrap_or_else(|| host_header(headers).to_owned());
        Origin { base_url, host }
    }
}

/// `new URL(x).host`: host plus poort, de standaardpoort van het schema weggelaten.
pub fn url_host(u: &Url) -> String {
    match (u.host_str(), u.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        (None, _) => String::new(),
    }
}

/// `lees(adres)` uit `services/SiteHost.js` (shaer-21r2): host en origin van
/// een adres, ook als de URL-parser het adres zelf niet leest.
///
/// Een emoji-domein staat als punycode in PUBLIC_BASE_URL. Zit er een ZWJ in
/// (U+200D, zoals in de staande vrouw van lia), dan weigerde Node 20 het in
/// new URL(); een parser die dat ook doet, gaf op zo'n site "Ongeldige origin"
/// op elk formulier, een dichte live-verbinding en een 500 op `?owt=`.
///
/// De parser blijft de baas. Alleen voor een http(s)-adres met een
/// xn--label lezen we host en poort zelf, en streng: letters, cijfers, punt en
/// streepje. Geen gebruikersnaam, geen spatie, geen los teken. Al het andere
/// dat de parser weigert, blijft geweigerd: hier hangt de CSRF-controle aan.
fn site_host_read(adres: &str) -> (String, String) {
    let s = js::trim(adres);
    if let Ok(u) = Url::parse(s) {
        let origin = u.origin().ascii_serialization();
        return (url_host(&u), if origin == "null" { String::new() } else { origin });
    }
    punycode_fallback(s)
}

/// De terugval van [`site_host_read`] voor wat de parser weigert: alleen een
/// http(s)-adres met een xn--label, en verder niets.
fn punycode_fallback(s: &str) -> (String, String) {
    static PUNYCODE_ADRES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(https?)://((?:[a-z0-9-]+\.)*[a-z0-9-]+)(?::(\d{1,5}))?(?:[/?#]|$)").unwrap()
    });
    let Some(m) = PUNYCODE_ADRES.captures(s) else { return (String::new(), String::new()) };
    let schema = m[1].to_ascii_lowercase();
    let naam = m[2].to_ascii_lowercase();
    // `String(Number(m[3]))`: voorloopnullen vallen weg.
    let poort = m.get(3).map(|p| p.as_str().trim_start_matches('0')).map(|p| if p.is_empty() { "0".to_owned() } else { p.to_owned() });
    let te_groot = poort.as_deref().is_some_and(|p| p.parse::<u32>().unwrap_or(u32::MAX) > 65535);
    if !naam.split('.').any(|label| label.starts_with("xn--")) || te_groot {
        return (String::new(), String::new());
    }
    let standaard = if schema == "https" { "443" } else { "80" };
    let host = match poort {
        Some(p) if p != standaard => format!("{naam}:{p}"),
        _ => naam,
    };
    let origin = format!("{schema}://{host}");
    (host, origin)
}

/// `hostOf(adres)` uit `services/SiteHost.js`: `example.org:3000`, of leeg als
/// het geen adres is.
pub fn host_of(adres: &str) -> String {
    site_host_read(adres).0
}

/// `originOf(adres)` uit `services/SiteHost.js`: `https://example.org:3000`,
/// of leeg als het geen webadres is.
pub fn origin_of(adres: &str) -> String {
    site_host_read(adres).1
}

/// `asciiHost(h)`: een hostnaam zoals DNS hem opslaat. `🩵.is.wildenvrij.nl` en
/// `xn--zz9h.is.wildenvrij.nl` zijn dezelfde host; vergelijk dus deze vorm en
/// nooit de bytes die de client toevallig stuurde.
pub fn ascii_host(h: &str) -> String {
    match Url::parse(&format!("https://{h}")) {
        Ok(u) => url_host(&u).to_lowercase(),
        Err(_) => js::trim(h).to_lowercase(),
    }
}

/// `req.ip` met de rate-limit-sleutel van middleware/rate-limit.js eroverheen:
/// IPv4 los, IPv6 per /64 (één aansluiting krijgt een heel /64-blok).
pub fn client_key(cfg: &Config, headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    normalize_key(&request_ip(cfg, headers, peer))
}

/// `req.ip`: met één vertrouwde proxy het laatste adres in X-Forwarded-For,
/// het adres dat die proxy zag. Zonder vertrouwen telt alleen de socket.
pub fn request_ip(cfg: &Config, headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let socket = peer.map(|p| p.ip().to_string()).unwrap_or_default();
    let forwarded = if cfg.trust_proxy {
        header(headers, "x-forwarded-for")
            .and_then(|h| h.rsplit(',').next())
            .map(|s| s.trim_matches(' ').to_owned())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    forwarded.unwrap_or(socket)
}

/// `clientKey(req)` uit middleware/rate-limit.js, op een al bekend adres.
pub fn normalize_key(ip: &str) -> String {
    let mut ip = ip.to_owned();
    // a.b.c.d:poort -> a.b.c.d
    if let Some((addr, port)) = ip.rsplit_once(':') {
        if is_ipv4(addr) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            ip = addr.to_owned();
        }
    }
    if let Some(v4) = ip
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("::ffff:"))
        .and_then(|_| ip.get(7..))
        .filter(|rest| is_ipv4(rest))
    {
        return v4.to_owned();
    }
    if ip.contains(':') {
        let left = if ip.contains("::") { ip.split("::").next().unwrap_or("") } else { ip.as_str() };
        let mut groups: Vec<&str> = left.split(':').filter(|g| !g.is_empty()).collect();
        while groups.len() < 4 {
            groups.push("0");
        }
        return format!("{}::/64", groups[..4].join(":"));
    }
    if ip.is_empty() { "unknown".into() } else { ip }
}

/// `/^\d{1,3}(\.\d{1,3}){3}$/`
fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn cfg(trust: bool, base: Option<&str>) -> Config {
        let mut c = Config::from_lookup(|_| None);
        c.trust_proxy = trust;
        c.public_base_url = base.map(str::to_owned);
        c
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn de_basis_komt_uit_public_base_url_of_uit_het_verzoek() {
        let h = headers(&[("host", "Klonkt.Example:3050"), ("x-forwarded-proto", "https, http")]);
        let o = Origin::of(&cfg(false, None), &h);
        assert_eq!(o.base_url, "http://Klonkt.Example:3050", "zonder vertrouwen telt X-Forwarded-Proto niet");
        assert_eq!(o.host, "klonkt.example:3050");
        let o = Origin::of(&cfg(true, None), &h);
        assert_eq!(o.base_url, "https://Klonkt.Example:3050");
        let o = Origin::of(&cfg(false, Some("https://🩵.is.wildenvrij.nl//")), &h);
        assert_eq!(o.base_url, "https://🩵.is.wildenvrij.nl");
        assert_eq!(o.host, "xn--zz9h.is.wildenvrij.nl");
        let o = Origin::of(&cfg(false, Some("https://x.example:443")), &h);
        assert_eq!(o.host, "x.example", "de standaardpoort valt weg");
    }

    const HOST: &str = "xn--1ug26vqu9rgp9h.is.wildenvrij.nl";

    #[test]
    fn host_en_origin_van_een_emoji_domein() {
        let lia = format!("https://{HOST}");
        assert_eq!(host_of(&format!("{lia}/pad?x=1")), HOST);
        assert_eq!(origin_of(&lia.to_uppercase()), lia);
        assert_eq!(origin_of(&format!("{lia}:443")), lia);
        assert_eq!(origin_of(&format!("{lia}:8443")), format!("{lia}:8443"));
        assert_eq!(host_of("http://localhost:3000/"), "localhost:3000");
        assert_eq!(origin_of("https://liz.is.wildenvrij.nl/a"), "https://liz.is.wildenvrij.nl");
        assert_eq!(origin_of("javascript:alert(1)"), "");
        assert_ne!(origin_of(&format!("{lia}.evil.test")), lia);
    }

    #[test]
    fn de_terugval_maakt_niets_toegankelijk_dat_geweigerd_hoort_te_zijn() {
        let lia = format!("https://{HOST}");
        for adres in [
            format!("https://evil.test@{HOST}"),
            format!("{lia}:99999"),
            format!("{lia}\\@evil.test"),
            format!("{lia} .evil.test"),
            format!("{lia}%2eevil.test"),
            "https://a b.test".to_owned(),
            format!("ftp://{HOST}"),
            "null".to_owned(),
            String::new(),
        ] {
            // Wat de parser zelf aanneemt mag een host hebben; wat hij weigert,
            // krijgt er via de terugval geen.
            if Url::parse(&adres).is_err() {
                assert_eq!(host_of(&adres), "", "{adres}");
                assert_eq!(origin_of(&adres), "", "{adres}");
            }
        }
        // De terugval zelf, los van wat de parser van dit domein vindt.
        assert_eq!(punycode_fallback(&format!("{lia}/x")), (HOST.to_owned(), lia.clone()));
        assert_eq!(punycode_fallback(&lia.to_uppercase()), (HOST.to_owned(), lia.clone()));
        assert_eq!(punycode_fallback(&format!("{lia}:8443")), (format!("{HOST}:8443"), format!("{lia}:8443")));
        assert_eq!(punycode_fallback(&format!("https://evil.test@{HOST}")), (String::new(), String::new()));
        assert_eq!(punycode_fallback(&format!("{lia}:99999")), (String::new(), String::new()));
        assert_eq!(punycode_fallback("https://geen-punycode.test"), (String::new(), String::new()));
        assert_eq!(punycode_fallback(&format!("http://{HOST}:0080/")), (HOST.to_owned(), format!("http://{HOST}")));
    }

    #[test]
    fn ascii_host_vergelijkt_dns_vormen() {
        assert_eq!(ascii_host("🩵.is.wildenvrij.nl"), "xn--zz9h.is.wildenvrij.nl");
        assert_eq!(ascii_host("XN--ZZ9H.is.wildenvrij.nl"), "xn--zz9h.is.wildenvrij.nl");
        assert_eq!(ascii_host("Host.Example:8080"), "host.example:8080");
    }

    #[test]
    fn de_sleutel_van_de_rate_limit() {
        assert_eq!(normalize_key("203.0.113.7"), "203.0.113.7");
        assert_eq!(normalize_key("203.0.113.7:51234"), "203.0.113.7");
        assert_eq!(normalize_key("::ffff:203.0.113.7"), "203.0.113.7");
        assert_eq!(normalize_key("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
        assert_eq!(normalize_key("2001:db8::1"), "2001:db8:0:0::/64");
        assert_eq!(normalize_key("::1"), "0:0:0:0::/64");
        assert_eq!(normalize_key(""), "unknown");
    }

    #[test]
    fn achter_een_vertrouwde_proxy_telt_het_laatste_doorgestuurde_adres() {
        let peer = Some("127.0.0.1:5000".parse().unwrap());
        let h = headers(&[("x-forwarded-for", "198.51.100.1, 203.0.113.7")]);
        assert_eq!(client_key(&cfg(true, None), &h, peer), "203.0.113.7");
        assert_eq!(client_key(&cfg(false, None), &h, peer), "127.0.0.1", "zonder vertrouwen: de socket");
        assert_eq!(client_key(&cfg(true, None), &HeaderMap::new(), peer), "127.0.0.1");
        assert_eq!(client_key(&cfg(true, None), &HeaderMap::new(), None), "unknown");
    }
}
