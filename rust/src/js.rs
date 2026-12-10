//! Wat de Node-code van JavaScript zelf gebruikt en wat Rust net anders doet.
//!
//! Elke functie hier legt één ingebouwde JS-functie vast zoals de oude code hem
//! aanriep. Klein verschil, maar zichtbaar in een URL of een handtekening: Rusts
//! `trim` kent U+FEFF niet als witruimte, `serde_json` schrijft `1.0` waar
//! `JSON.stringify` `1` schrijft, en sorteert sleutels op codepunt in plaats van
//! op UTF-16.

use std::sync::LazyLock;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use regex::Regex;
use serde_json::{Map, Value};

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

/// Wat `encodeURI` daarbovenop laat staan: de tekens met een betekenis in een
/// URL, `; , / ? : @ & = + $ #`.
const URI: &AsciiSet = &URI_COMPONENT
    .remove(b';')
    .remove(b',')
    .remove(b'/')
    .remove(b'?')
    .remove(b':')
    .remove(b'@')
    .remove(b'&')
    .remove(b'=')
    .remove(b'+')
    .remove(b'$')
    .remove(b'#');

/// `encodeURI(s)`.
pub fn encode_uri(s: &str) -> String {
    utf8_percent_encode(s, URI).to_string()
}

/// Witruimte volgens ECMAScript (WhiteSpace en LineTerminator), wat
/// `String.prototype.trim` weghaalt.
pub fn is_js_whitespace(c: char) -> bool {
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
            } else {
                keys = js_keys(m);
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

/// De sleutels in de volgorde van een JavaScript-object (`Object.keys`): die
/// een array-index zijn ("0", "17") vooraan, oplopend, de rest in volgorde van
/// aanmaken. Een stabiele sortering op alleen die index doet dat.
pub fn js_keys(m: &Map<String, Value>) -> Vec<&String> {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort_by_key(|k| array_index(k).unwrap_or(u32::MAX));
    keys
}

/// Een sleutel die in JavaScript een array-index is: "0" of een getal zonder
/// voorloopnul, kleiner dan 2^32 - 1.
fn array_index(k: &str) -> Option<u32> {
    if k.is_empty() || (k.len() > 1 && k.starts_with('0')) || !k.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    k.parse::<u32>().ok().filter(|&n| n != u32::MAX)
}

/// `JSON.stringify(v)`. Sleutels in de volgorde van een JavaScript-object: de
/// array-indexen oplopend vooraan, daarna de volgorde van aanmaken (serde_json
/// met `preserve_order`).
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

/// `String(v)` voor een geparste JSON-waarde.
pub fn to_js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number(n),
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { to_js_string(x) })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `s.replace(needle, replacement)` (de eerste plek) of met `all` elke plek
/// (`replaceAll`, of een regex met `g`). In de vervanging betekenen `$$`,
/// `$&`, `` $` `` en `$'` wat ze in JavaScript betekenen.
pub fn replace_str(s: &str, needle: &str, replacement: &str, all: bool) -> String {
    if needle.is_empty() {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = 0;
    for (at, _) in s.match_indices(needle) {
        out.push_str(&s[rest..at]);
        let end = at + needle.len();
        let mut chars = replacement.char_indices().peekable();
        while let Some((_, c)) = chars.next() {
            if c != '$' {
                out.push(c);
                continue;
            }
            match chars.peek().map(|&(_, n)| n) {
                Some('$') => out.push('$'),
                Some('&') => out.push_str(needle),
                Some('`') => out.push_str(&s[..at]),
                Some('\'') => out.push_str(&s[end..]),
                _ => {
                    out.push('$');
                    continue;
                }
            }
            chars.next();
        }
        rest = end;
        if !all {
            break;
        }
    }
    out.push_str(&s[rest..]);
    out
}

/// `decodeURIComponent(s)`, of `None` waar JavaScript een URIError gooit: een
/// `%` zonder twee hexcijfers erachter, of bytes die geen UTF-8 vormen.
pub fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let (hi, lo) = (*b.get(i + 1)?, *b.get(i + 2)?);
            if !hi.is_ascii_hexdigit() || !lo.is_ascii_hexdigit() {
                return None;
            }
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Wat `encodeURI` ongemoeid laat.
fn uri_unescaped(c: char) -> bool {
    c.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(c)
}

fn push_encode_uri(out: &mut String, c: char) {
    if uri_unescaped(c) {
        out.push(c);
    } else {
        let mut buf = [0u8; 4];
        for byte in c.encode_utf8(&mut buf).bytes() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
}

/// Wat het npm-pakket `encodeurl` laat staan (`[^\x21\x23-\x3B\x3D\x3F-\x5F\x61-\x7A\x7C\x7E]`).
fn url_char(c: char) -> bool {
    matches!(c, '\x21' | '\x23'..='\x3B' | '\x3D' | '\x3F'..='\x5F' | '\x61'..='\x7A' | '\x7C' | '\x7E')
}

/// Het npm-pakket `encodeurl` (2.0), waarmee Express' `res.location` de
/// Location-header schrijft: wat geen URL-teken is wordt gecodeerd, een
/// bestaande `%XX` blijft staan. Letterlijk naar zijn reguliere expressie, ook
/// waar die verrast: een kapotte `%` neemt het teken erna mee in `encodeURI`,
/// en `%4` aan het eind blijft zoals hij is.
pub fn encode_url(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let hex = |c: Option<&char>| c.is_some_and(char::is_ascii_hexdigit);
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '%' {
            if url_char(c) {
                out.push(c);
            } else {
                push_encode_uri(&mut out, c);
            }
            i += 1;
            continue;
        }
        match chars.get(i + 1) {
            None => {
                out.push_str("%25");
                i += 1;
            }
            Some(&x) if !x.is_ascii_hexdigit() => {
                out.push_str("%25");
                push_encode_uri(&mut out, x);
                i += 2;
            }
            Some(&x) => match chars.get(i + 2) {
                Some(&y) if !hex(Some(&y)) => {
                    out.push_str("%25");
                    out.push(x);
                    push_encode_uri(&mut out, y);
                    i += 3;
                }
                _ => {
                    out.push('%');
                    i += 1;
                }
            },
        }
    }
    out
}

/// Het npm-pakket `escape-html`.
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

static DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$").unwrap());

/// `Number(s)` voor tekst: witruimte eromheen telt niet, leeg is 0, `0x`, `0o`
/// en `0b` zijn grondtallen, en wat geen getal is wordt NaN.
pub fn to_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if t.len() > 2 && t[..2].eq_ignore_ascii_case(prefix) {
            let digits = &t[2..];
            if !digits.chars().all(|c| c.is_digit(radix)) {
                return f64::NAN;
            }
            return digits.chars().fold(0.0, |n, c| n * radix as f64 + c.to_digit(radix).unwrap() as f64);
        }
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if DECIMAL.is_match(t) { t.parse().unwrap_or(f64::NAN) } else { f64::NAN }
}

/// `String(n)` voor een getal.
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else {
        ryu_js::Buffer::new().format_finite(n).to_owned()
    }
}

/// De datumvormen die in de database staan, zoals V8 ze leest: ISO 8601 en de
/// vorm van SQLite (`2026-03-01 12:00:00`), met een `T` of een spatie, met of
/// zonder seconden, breuk en tijdzone.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^([0-9]{4})(?:-([0-9]{1,2})(?:-([0-9]{1,2}))?)?(?:[T ]([0-9]{1,2}):([0-9]{2})(?::([0-9]{2})(?:\.([0-9]+))?)?)?[ ]*(Z|[+-][0-9]{2}:?[0-9]{2})?$",
    )
    .unwrap()
});

/// `new Date(s)` voor tekst: het tijdstip, of `None` waar JavaScript een
/// ongeldige datum maakt (en `toISOString` een RangeError gooit).
///
/// Zoals V8: een datum zonder tijd in strikte ISO-vorm is UTC, alles met een
/// tijd en zonder zone is LOKALE tijd. Voor een tijd uit de database is dat
/// fout (SQLite schrijft UTC); die gaat door [`db_date_parse`]. Een dag voorbij het eind van de maand
/// schuift door (30 februari is 2 maart), 24:00:00 is de volgende dag. Andere
/// vormen die V8's oude parser ook nog slikt ("March 1, 2026") staan niet in
/// de database en geven hier `None`.
pub fn date_parse(s: &str) -> Option<jiff::Timestamp> {
    parse_date(s, jiff::tz::TimeZone::system())
}

/// Een tijd uit de database. Zonder zone is hij UTC, want zo schrijft SQLite
/// hem (`CURRENT_TIMESTAMP`) en zo leest `toISO` hem voor de antwoorden.
///
/// BEWUST ANDERS DAN NODE: `new Date(v)` las die vorm als lokale tijd, zodat
/// een post, een site of een track op een server in CET een uur naast zijn
/// werkelijke moment stond, en naast een antwoord uit dezelfde seconde.
pub fn db_date_parse(s: &str) -> Option<jiff::Timestamp> {
    parse_date(s, jiff::tz::TimeZone::UTC)
}

/// `date_parse` met `local` als zone voor een tijd zonder zone.
fn parse_date(s: &str, local: jiff::tz::TimeZone) -> Option<jiff::Timestamp> {
    use jiff::tz::{Offset, TimeZone};
    let caps = DATE.captures(trim(s))?;
    let num = |i: usize| caps.get(i).map(|m| m.as_str().parse::<i64>().unwrap_or(0));
    let (year, month, day) = (num(1)?, num(2).unwrap_or(1), num(3).unwrap_or(1));
    let (hour, minute, second) = (num(4).unwrap_or(0), num(5).unwrap_or(0), num(6).unwrap_or(0));
    let milli = caps.get(7).map_or(0, |m| {
        let digits: String = m.as_str().chars().chain(std::iter::repeat('0')).take(3).collect();
        digits.parse::<i64>().unwrap_or(0)
    });
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 24 || minute > 59 || second > 59 {
        return None;
    }
    if hour == 24 && (minute, second, milli) != (0, 0, 0) {
        return None;
    }
    let civil = jiff::civil::date(i16::try_from(year).ok()?, month as i8, 1)
        .to_datetime(jiff::civil::Time::midnight())
        .checked_add(
            jiff::Span::new().days(day - 1).hours(hour).minutes(minute).seconds(second).milliseconds(milli),
        )
        .ok()?;
    let strict_date = caps.get(2).is_none_or(|m| m.len() == 2) && caps.get(3).is_none_or(|m| m.len() == 2);
    let tz = match caps.get(8).map(|m| m.as_str()) {
        Some(z) if z.eq_ignore_ascii_case("z") => TimeZone::UTC,
        Some(off) => {
            let digits: String = off[1..].chars().filter(char::is_ascii_digit).collect();
            let (h, m): (i32, i32) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
            let sign = if off.starts_with('-') { -1 } else { 1 };
            TimeZone::fixed(Offset::from_seconds(sign * (h * 3600 + m * 60)).ok()?)
        }
        None if caps.get(4).is_none() && strict_date => TimeZone::UTC,
        None => local,
    };
    let ts = civil.to_zoned(tz).ok()?.timestamp();
    iso(ts).map(|_| ts)
}

/// `Date.prototype.toISOString()`; `None` buiten de jaren 0 tot en met 9999,
/// waar JavaScript een ander formaat schrijft (`+010000-...`).
pub fn iso(ts: jiff::Timestamp) -> Option<String> {
    let utc = ts.to_zoned(jiff::tz::TimeZone::UTC).datetime();
    if !(0..=9999).contains(&utc.year()) {
        return None;
    }
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        utc.year(),
        utc.month(),
        utc.day(),
        utc.hour(),
        utc.minute(),
        utc.second(),
        utc.millisecond()
    ))
}

/// `new Date(s).toISOString()`, of `None` waar JavaScript een RangeError gooit.
pub fn date_to_iso(s: &str) -> Option<String> {
    iso(date_parse(s)?)
}

/// `new Date(ms)` voor een getal: milliseconden sinds 1970, afgekapt.
pub fn epoch_ms(ms: f64) -> Option<jiff::Timestamp> {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return None;
    }
    jiff::Timestamp::from_millisecond(ms.trunc() as i64).ok()
}

/// `new Date(v).toISOString()` voor een databasewaarde: tekst wordt gelezen,
/// zonder zone als UTC (zie [`db_date_parse`]), een getal is milliseconden.
pub fn sql_date_iso(v: &rusqlite::types::Value) -> Option<String> {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Text(t) => iso(db_date_parse(t)?),
        Sql::Integer(n) => iso(epoch_ms(*n as f64)?),
        Sql::Real(f) => iso(epoch_ms(*f)?),
        _ => None,
    }
}

/// `new Date(v).toISOString()` voor een JSON-waarde, zoals een pollveld.
pub fn json_date_iso(v: &Value) -> Option<String> {
    match v {
        Value::String(t) => date_to_iso(t),
        Value::Number(n) => iso(epoch_ms(n.as_f64()?)?),
        Value::Null => iso(epoch_ms(0.0)?),
        Value::Bool(b) => iso(epoch_ms(if *b { 1.0 } else { 0.0 })?),
        Value::Array(_) | Value::Object(_) => date_to_iso(&to_js_string(v)),
    }
}

/// `new Date().toISOString()`.
pub fn now_iso() -> String {
    iso(jiff::Timestamp::now()).expect("het is nu tussen 0 en 9999")
}

/// `Number(v)` voor een JSON-waarde.
pub fn json_to_number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => to_number(s),
        Value::Array(_) => to_number(&to_js_string(v)),
        Value::Object(_) => f64::NAN,
    }
}

/// `Number(v)` voor een databasewaarde.
pub fn sql_to_number(v: &rusqlite::types::Value) -> f64 {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => 0.0,
        Sql::Integer(n) => *n as f64,
        Sql::Real(f) => *f,
        Sql::Text(t) => to_number(t),
        Sql::Blob(_) => f64::NAN,
    }
}

/// `Math.round(x)`: bij een half naar boven, ook onder nul (-2.5 wordt -2).
pub fn math_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// Een getal als JSON-waarde. Gehele getallen als geheel getal, zodat
/// `serde_json` en de vergelijkingen in de toetsen ze herkennen; NaN en
/// Infinity worden `null`, zoals JSON.stringify doet.
pub fn json_number(n: f64) -> Value {
    if !n.is_finite() {
        Value::Null
    } else if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// `typeof v` voor een geparste JSON-waarde.
pub fn type_of(v: &Value) -> &'static str {
    match v {
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
        _ => "object",
    }
}

/// `v.length < n`: tekst telt UTF-16-eenheden, een array zijn elementen, een
/// object alleen als het zelf een veld `length` heeft; de rest heeft geen
/// lengte, en `undefined < n` is onwaar.
pub fn length_below(v: &Value, n: f64) -> bool {
    match v {
        Value::String(s) => (utf16_len(s) as f64) < n,
        Value::Array(a) => (a.len() as f64) < n,
        Value::Object(m) => m.get("length").is_some_and(|l| json_to_number(l) < n),
        _ => false,
    }
}

/// `a === b` voor twee velden uit een body; `None` is `undefined`. Twee
/// arrays of objecten zijn nooit hetzelfde ding.
pub fn strict_equals(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::String(x)), Some(Value::String(y))) => x == y,
        (Some(Value::Bool(x)), Some(Value::Bool(y))) => x == y,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        _ => false,
    }
}

/// `parseInt(s, 10)`: witruimte vooraan, een teken, en dan zoveel cijfers als
/// er staan. Geen cijfers is NaN.
pub fn parse_int(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_whitespace);
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    let n: f64 = digits.parse().unwrap_or(f64::NAN);
    if neg { -n } else { n }
}

/// `s.length`: het aantal UTF-16-code-eenheden.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)`: de eerste `n` UTF-16-code-eenheden. Valt de snede midden
/// in een surrogaatpaar, dan schreef JavaScript een losse surrogaat; die bestaat
/// in Rust niet, dus valt het halve teken hier weg.
pub fn slice_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// `s.slice(0, n)` zoals Node hem schreef: valt de snede midden in een
/// surrogaatpaar, dan werd de losse helft in UTF-8 een U+FFFD.
pub fn slice_utf16_lossy(s: &str, n: usize) -> String {
    let head = slice_utf16(s, n);
    let half = utf16_len(head) < n && utf16_len(s) > utf16_len(head);
    if half { format!("{head}\u{fffd}") } else { head.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn een_halve_surrogaat_wordt_een_vervangteken() {
        assert_eq!(slice_utf16_lossy("ab😀", 3), "ab\u{fffd}");
        assert_eq!(slice_utf16_lossy("ab😀", 4), "ab😀");
        assert_eq!(slice_utf16_lossy("ab", 5), "ab");
        assert_eq!(slice_utf16_lossy("abc", 2), "ab");
    }

    #[test]
    fn sorteren_zoals_v8() {
        let num = |s: &String| s.parse::<f64>().unwrap_or(f64::NAN);
        let mut v: Vec<String> = ["2024", "2026", "2025", "NaN"].iter().map(|s| s.to_string()).collect();
        v8_sort(&mut v, |a, b| num(b) - num(a));
        assert_eq!(v, ["2026", "2025", "2024", "NaN"]);
        let mut v: Vec<String> = ["NaN", "2024", "2026"].iter().map(|s| s.to_string()).collect();
        v8_sort(&mut v, |a, b| num(b) - num(a));
        assert_eq!(v, ["NaN", "2026", "2024"]);
        let mut v: Vec<String> = ["2026", "NaN", "2024", "2025"].iter().map(|s| s.to_string()).collect();
        v8_sort(&mut v, |a, b| num(b) - num(a));
        assert_eq!(v, ["2026", "NaN", "2025", "2024"]);
        assert_eq!(object_key_order(&["b".into(), "10".into(), "2".into(), "-1".into(), "02".into()]), ["2", "10", "b", "-1", "02"]);
    }
    use serde_json::json;

    #[test]
    fn decode_uri_component_als_in_javascript() {
        assert_eq!(decode_uri_component("a%20b%2Fc").as_deref(), Some("a b/c"));
        assert_eq!(decode_uri_component("%F0%9F%A9%B5").as_deref(), Some("🩵"));
        assert_eq!(decode_uri_component("a+b").as_deref(), Some("a+b"));
        assert_eq!(decode_uri_component("%"), None);
        assert_eq!(decode_uri_component("%zz"), None);
        assert_eq!(decode_uri_component("%+f"), None);
        assert_eq!(decode_uri_component("%E0%A4%A"), None);
        assert_eq!(decode_uri_component("%ED%A0%80"), None, "een surrogaat is geen UTF-8");
    }

    #[test]
    fn encode_url_als_het_npm_pakket() {
        assert_eq!(encode_url("https://a.example/user/k%C3%AFd"), "https://a.example/user/k%C3%AFd");
        assert_eq!(encode_url("http://a b/ï"), "http://a%20b/%C3%AF");
        assert_eq!(encode_url("/x%zz"), "/x%25zz");
        assert_eq!(encode_url("/x%4"), "/x%4", "zo staat het in de reguliere expressie");
        assert_eq!(encode_url("/x%4%41"), "/x%254%2541");
        assert_eq!(encode_url("/x%["), "/x%25%5B");
        assert_eq!(encode_url("/[a]|^"), "/[a]|^");
    }

    #[test]
    fn number_als_in_javascript() {
        assert_eq!(to_number(" 12 "), 12.0);
        assert_eq!(to_number(""), 0.0);
        assert_eq!(to_number("0x10"), 16.0);
        assert_eq!(to_number("1e3"), 1000.0);
        assert_eq!(to_number(".5"), 0.5);
        assert_eq!(to_number("5."), 5.0);
        assert!(to_number("12px").is_nan());
        assert!(to_number("inf").is_nan());
        assert!(to_number("-0x10").is_nan());
        assert_eq!(to_number("-Infinity"), f64::NEG_INFINITY);
        assert_eq!(number_to_string(1e20), "100000000000000000000");
        assert_eq!(number_to_string(1e21), "1e+21");
    }

    #[test]
    fn datums_als_v8_in_utc() {
        // De lokale vormen hangen van de tijdzone af; die meet parity.mjs tegen
        // de echte Node-server. Hier wat UTC is, ongeacht de machine.
        assert_eq!(date_to_iso("2026-03-01").as_deref(), Some("2026-03-01T00:00:00.000Z"));
        assert_eq!(date_to_iso("2026").as_deref(), Some("2026-01-01T00:00:00.000Z"));
        assert_eq!(date_to_iso("2026-03-01T12:00:00.5Z").as_deref(), Some("2026-03-01T12:00:00.500Z"));
        assert_eq!(date_to_iso("2026-03-01 12:00:00z").as_deref(), Some("2026-03-01T12:00:00.000Z"));
        assert_eq!(date_to_iso("2026-03-01T12:00:00+0200").as_deref(), Some("2026-03-01T10:00:00.000Z"));
        assert_eq!(date_to_iso("2026-02-30T12:00:00Z").as_deref(), Some("2026-03-02T12:00:00.000Z"));
        assert_eq!(date_to_iso("2026-03-01T24:00:00Z").as_deref(), Some("2026-03-02T00:00:00.000Z"));
        assert_eq!(date_to_iso("0000-01-01").as_deref(), Some("0000-01-01T00:00:00.000Z"));
        for kapot in ["garbage", "2026-13-01", "2026-03-32", "2026-03-01T25:00:00", "2026-03-01T24:00:01", "2026-03-01T12:00:00.", "1709294400000"] {
            assert_eq!(date_to_iso(kapot), None, "{kapot}");
        }
    }

    #[test]
    fn stringify_zet_array_indexen_vooraan() {
        let v: Value = serde_json::from_str(r#"{"b":1,"10":2,"a":3,"2":4,"01":5}"#).unwrap();
        assert_eq!(stringify(&v), r#"{"2":4,"10":2,"b":1,"a":3,"01":5}"#);
    }

    #[test]
    fn slice_utf16_telt_zoals_javascript() {
        assert_eq!(slice_utf16("abc", 2), "ab");
        assert_eq!(slice_utf16("a😀b", 3), "a😀");
        assert_eq!(slice_utf16("a😀b", 2), "a");
    }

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

    #[test]
    fn een_databasetijd_zonder_zone_is_utc() {
        use rusqlite::types::Value as Sql;
        let cet = jiff::tz::TimeZone::fixed(jiff::tz::offset(1));
        let v8 = |s: &str| parse_date(s, cet.clone()).and_then(iso);
        assert_eq!(v8("2026-03-01 10:00:00").as_deref(), Some("2026-03-01T09:00:00.000Z"), "zo las V8 hem in CET");
        for s in ["2026-03-01 10:00:00", "2026-03-01T10:00:00", "2026-03-01T10:00:00Z"] {
            assert_eq!(sql_date_iso(&Sql::Text(s.into())).as_deref(), Some("2026-03-01T10:00:00.000Z"), "{s}");
        }
        assert_eq!(sql_date_iso(&Sql::Text("2026-03-01T10:00:00+02:00".into())).as_deref(), Some("2026-03-01T08:00:00.000Z"));
        assert_eq!(v8("2026-03-01").as_deref(), Some("2026-03-01T00:00:00.000Z"), "een kale datum was al UTC");
    }
}

/// `array.sort(comparefn)` zoals V8 het doet. Een vergelijker die NaN geeft,
/// telt als gelijk.
///
/// Onder de 64 elementen is dat één run: `CountAndMakeRun` en dan
/// `BinaryInsertionSort` uit V8's array-sort.tq, stap voor stap nagedaan, zodat
/// ook een vergelijker die niet consequent is (NaN) dezelfde volgorde geeft.
/// Daarboven voegt TimSort runs samen; dat is stabiel en geeft bij een
/// consequente vergelijker dezelfde volgorde als elke stabiele sortering.
pub fn v8_sort<T>(items: &mut [T], mut cmp: impl FnMut(&T, &T) -> f64) {
    let n = items.len();
    if n < 2 {
        return;
    }
    let mut compare = |a: &T, b: &T| {
        let v = cmp(a, b);
        if v.is_nan() { 0.0 } else { v }
    };
    if n >= 64 {
        items.sort_by(|a, b| compare(a, b).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
        return;
    }
    // CountAndMakeRun(0, n)
    let mut run = 2;
    let descending = compare(&items[1], &items[0]) < 0.0;
    for idx in 2..n {
        let order = compare(&items[idx], &items[idx - 1]);
        if (descending && order >= 0.0) || (!descending && order < 0.0) {
            break;
        }
        run += 1;
    }
    if descending {
        items[..run].reverse();
    }
    // BinaryInsertionSort(0, run, n)
    for start in run..n {
        let (mut left, mut right) = (0, start);
        while left < right {
            let mid = left + ((right - left) >> 1);
            if compare(&items[start], &items[mid]) < 0.0 {
                right = mid;
            } else {
                left = mid + 1;
            }
        }
        items[left..=start].rotate_right(1);
    }
}

/// `Object.keys(obj)` voor sleutels in invoegvolgorde: eerst de array-indexen
/// oplopend, dan de rest zoals ze erbij kwamen.
pub fn object_key_order(keys: &[String]) -> Vec<String> {
    let index = |k: &str| -> Option<u32> {
        let n: u32 = k.parse().ok()?;
        (n.to_string() == k && n != u32::MAX).then_some(n)
    };
    let mut idx: Vec<(u32, String)> = keys.iter().filter_map(|k| index(k).map(|n| (n, k.clone()))).collect();
    idx.sort_by_key(|(n, _)| *n);
    let mut out: Vec<String> = idx.into_iter().map(|(_, k)| k).collect();
    out.extend(keys.iter().filter(|k| index(k).is_none()).cloned());
    out
}
