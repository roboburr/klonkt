//! De talen, uit services/i18n.js. Nu alleen welke taal een bezoeker krijgt;
//! de vertalingen zelf komen met de shell (stap 4).

use axum::http::HeaderMap;

use crate::js;
use crate::session::Session;

/// `SUPPORTED`.
pub const SUPPORTED: [&str; 3] = ["nl", "en", "de"];

/// `resolveLang(req)`, zonder de voorkeuren van gebruiker en beheerder (die
/// geeft de aanroeper mee waar Node ze meegaf): wat de bezoeker deze sessie
/// koos, dan `KLONKT_DEFAULT_LANG`, dan de eerste taal uit Accept-Language,
/// en anders Nederlands.
pub fn resolve_lang(session: Option<&Session>, env_default: &str, headers: &HeaderMap) -> &'static str {
    let pick = |s: &str| SUPPORTED.iter().copied().find(|l| *l == s);
    if let Some(l) = session.and_then(|s| s.get("lang")).and_then(|v| v.as_str().and_then(pick)) {
        return l;
    }
    if let Some(l) = pick(env_default) {
        return l;
    }
    // Node voegde herhaalde headers samen met ", ".
    let al = headers
        .get_all("accept-language")
        .iter()
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect::<String>())
        .collect::<Vec<_>>()
        .join(", ")
        .to_lowercase();
    let first = js::trim(al.split(',').next().unwrap_or(""));
    pick(js::slice_utf16(first, 2)).unwrap_or("nl")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn al(v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("accept-language", v.parse().unwrap());
        h
    }

    #[test]
    fn de_eerste_taal_van_de_browser_of_nederlands() {
        assert_eq!(resolve_lang(None, "", &al("de-DE,de;q=0.9")), "de");
        assert_eq!(resolve_lang(None, "", &al(" EN-gb")), "en");
        assert_eq!(resolve_lang(None, "", &al("fr, de")), "nl", "alleen de eerste telt");
        assert_eq!(resolve_lang(None, "en", &al("de")), "en", "de instantie gaat voor de browser");
        assert_eq!(resolve_lang(None, "xx", &HeaderMap::new()), "nl");
    }
}
