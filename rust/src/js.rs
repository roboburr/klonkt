//! Wat de Node-code van JavaScript zelf gebruikt en wat Rust net anders doet.
//!
//! Elke functie hier legt één ingebouwde JS-functie vast zoals de oude code hem
//! aanriep. Klein verschil, maar zichtbaar in een URL of een handtekening: Rusts
//! `trim` kent U+FEFF niet als witruimte, `serde_json` schrijft `1.0` waar
//! `JSON.stringify` `1` schrijft, en sorteert sleutels op codepunt in plaats van
//! op UTF-16.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

/// De tekens die `encodeURIComponent` ongemoeid laat: A-Z a-z 0-9 - _ . ! ~ * ' ( )
const URI_COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// `encodeURIComponent(s)`.
pub fn encode_uri_component(s: &str) -> String {
    utf8_percent_encode(s, URI_COMPONENT).to_string()
}

/// Witruimte volgens ECMAScript (WhiteSpace en LineTerminator), wat
/// `String.prototype.trim` weghaalt.
fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'
            | '\u{a}'
            | '\u{b}'
            | '\u{c}'
            | '\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// `s.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// Een getal zoals ECMAScript het schrijft (`String(n)`, `JSON.stringify(n)`).
/// In JavaScript is elk getal een double, dus hier ook.
fn number(n: &serde_json::Number) -> String {
    let f = n.as_f64().unwrap_or(0.0);
    let mut buf = ryu_js::Buffer::new();
    buf.format_finite(f).to_owned()
}

/// Een string als JSON-literal, zoals `JSON.stringify` hem schrijft. Voor tekst
/// die uit Rust komt (dus geen losse surrogaten) is dat precies wat serde_json
/// doet: `\b \f \n \r \t`, de rest onder U+0020 als `\u00xx`, verder niets.
fn string(s: &str) -> String {
    serde_json::to_string(s).expect("een string is altijd JSON")
}

fn write_json(v: &Value, sorted: bool, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => out.push_str(&string(s)),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(x, sorted, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            if sorted {
                // RFC 8785: op UTF-16-code-eenheden, wat Array.prototype.sort doet.
                keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            }
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&string(k));
                out.push(':');
                write_json(&m[k], sorted, out);
            }
            out.push('}');
        }
    }
}

/// `JSON.stringify(v)` voor een geparste waarde. Sleutels in de volgorde van
/// het document (serde_json met `preserve_order`). JavaScript zet sleutels die
/// op een geheel getal lijken vooraan; dat verschuift alleen de volgorde, niet de
/// lengte, en waar deze functie gebruikt wordt telt alleen de lengte.
pub fn stringify(v: &Value) -> String {
    let mut out = String::new();
    write_json(v, false, &mut out);
    out
}

/// JCS (RFC 8785): de canonieke JSON-vorm, sleutels gesorteerd op UTF-16 en
/// getallen zoals ECMAScript ze schrijft.
pub fn jcs(v: &Value) -> String {
    let mut out = String::new();
    write_json(v, true, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encode_uri_component_als_in_javascript() {
        assert_eq!(encode_uri_component("kid"), "kid");
        assert_eq!(encode_uri_component("a b/c?d&e"), "a%20b%2Fc%3Fd%26e");
        assert_eq!(encode_uri_component("-_.!~*'()"), "-_.!~*'()");
        assert_eq!(encode_uri_component("🩵"), "%F0%9F%A9%B5");
    }

    #[test]
    fn trim_als_in_javascript() {
        assert_eq!(trim("\u{feff} acct:a@b \n"), "acct:a@b", "U+FEFF is witruimte in JS");
        assert_eq!(trim("\u{85}x"), "\u{85}x", "U+0085 is dat niet");
    }

    #[test]
    fn jcs_sorteert_op_utf16_en_schrijft_getallen_als_ecmascript() {
        // Dezelfde gevallen als test/identity-proofs.test.js.
        assert_eq!(jcs(&json!({ "ﬁ": 1, "😀": 2, "a": 3 })), r#"{"a":3,"😀":2,"ﬁ":1}"#);
        let getallen: Value = serde_json::from_str(r#"{"n":1e21,"m":0.1,"z":-0}"#).unwrap();
        assert_eq!(jcs(&getallen), r#"{"m":0.1,"n":1e+21,"z":0}"#);
        let negatief_nul: Value = serde_json::from_str(r#"{"z":-0.0}"#).unwrap();
        assert_eq!(jcs(&negatief_nul), r#"{"z":0}"#);
    }

    #[test]
    fn stringify_houdt_de_volgorde_en_schrijft_1_als_1() {
        let v: Value = serde_json::from_str(r#"{"b":1.0,"a":[true,null,"\u0001"]}"#).unwrap();
        assert_eq!(stringify(&v), r#"{"b":1,"a":[true,null,"\u0001"]}"#);
    }
}
