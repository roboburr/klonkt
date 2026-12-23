//! De talen en de interfaceteksten, uit services/i18n.js: welke taal een
//! bezoeker krijgt (`resolveLang`) en de tekst bij een sleutel (`t`).
//!
//! Het woordenboek staat in `locales/i18n.json`, geschreven door
//! `tools/dump-i18n.mjs` uit het object in i18n.js, en gaat bij het compileren
//! mee in de binary.

use std::sync::LazyLock;

use axum::http::HeaderMap;
use serde_json::{Map, Value};

use crate::js;
use crate::session::Session;

/// `SUPPORTED`.
pub const SUPPORTED: [&str; 3] = ["nl", "en", "de"];

/// `LANG_NAMES`.
pub const LANG_NAMES: [(&str, &str); 3] = [("nl", "Nederlands"), ("en", "English"), ("de", "Deutsch")];

/// `DICT`, per taal.
static DICT: LazyLock<Map<String, Value>> = LazyLock::new(|| {
    let bytes = std::fs::read(crate::config::application_root().join("rust/locales/i18n.json"))
        .expect("locales/i18n.json is leesbaar");
    serde_json::from_slice(&bytes).expect("locales/i18n.json is geldige JSON")
});

fn lookup(lang: &str, key: &str) -> Option<&'static str> {
    DICT.get(lang)?.get(key)?.as_str()
}

/// `t(lang, key, vars)`: de tekst in die taal, anders in het Nederlands,
/// anders de sleutel zelf; `{naam}` wordt de waarde uit `vars`, met de regels
/// van `String.replace` voor een `$` in die waarde.
pub fn t(lang: &str, key: &str, vars: &[(String, String)]) -> String {
    let l = if SUPPORTED.contains(&lang) { lang } else { "nl" };
    let mut s = lookup(l, key).or_else(|| lookup("nl", key)).unwrap_or(key).to_owned();
    for (k, v) in vars {
        s = js::replace_str(&s, &format!("{{{k}}}"), v, true);
    }
    s
}

/// `t(lang, key)` zonder variabelen, als vaste tekst.
pub fn t_static(lang: &str, key: &'static str) -> &'static str {
    let l = if SUPPORTED.contains(&lang) { lang } else { "nl" };
    lookup(l, key).or_else(|| lookup("nl", key)).unwrap_or(key)
}

fn pick(s: &str) -> Option<&'static str> {
    SUPPORTED.iter().copied().find(|l| *l == s)
}

/// `resolveLang(req)`, zonder de voorkeuren van gebruiker en beheerder: wat de
/// bezoeker deze sessie koos, dan `KLONKT_DEFAULT_LANG`, dan de eerste taal
/// uit Accept-Language, en anders Nederlands.
pub fn resolve_lang(session: Option<&Session>, env_default: &str, headers: &HeaderMap) -> &'static str {
    let lang = session.and_then(|s| s.get("lang"));
    resolve_lang_with(lang.as_ref(), None, None, env_default, headers)
}

/// `resolveLang(req, { userLang, defaultLang })`, zoals renderPage hem vraagt:
/// na de sessie de eigen taal van wie ingelogd is (`users.lang`), dan de
/// standaard uit Beheer (`default_lang`), dan de rest.
pub fn resolve_lang_with(
    session_lang: Option<&Value>,
    user_lang: Option<&str>,
    default_lang: Option<&str>,
    env_default: &str,
    headers: &HeaderMap,
) -> &'static str {
    if let Some(l) = session_lang.and_then(|v| v.as_str().and_then(pick)) {
        return l;
    }
    for preference in [user_lang, default_lang] {
        if let Some(l) = preference.and_then(|p| pick(&p.to_lowercase())) {
            return l;
        }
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
        assert_eq!(resolve_lang_with(None, Some("DE"), Some("en"), "nl", &al("en")), "de");
        assert_eq!(resolve_lang_with(None, Some(""), Some("En"), "de", &al("de")), "en");
    }

    #[test]
    fn een_tekst_valt_terug_op_het_nederlands_en_dan_op_de_sleutel() {
        assert_eq!(t("en", "nav.login", &[]), "Log in");
        assert_eq!(t("xx", "nav.login", &[]), t("nl", "nav.login", &[]));
        assert_eq!(t("de", "bestaat.niet", &[]), "bestaat.niet");
        // Zoals String.replace: `$&` is wat er gevonden werd.
        assert_eq!(js::replace_str("a {n} b {n}", "{n}", "x$&y$$", true), "a x{n}y$ b x{n}y$");
        assert_eq!(js::replace_str("a{n}b", "{n}", "[$`|$'|$1]", true), "a[a|b|$1]b");
    }
}
