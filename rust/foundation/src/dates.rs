//! Datums zoals de pagina's van Node ze schreven: `toLocaleDateString` en
//! `toLocaleString` met `nl-NL` (ICU), en `formatDate` en `formatDateTime`
//! uit middleware/render.js.
//!
//! De vormen zijn die van ICU in Node 22:
//!
//! - `formatDate`: `5 maart 2026` (dag, hele maand, jaar);
//! - `formatDateTime`: `5 mrt 2026, 14:07` (`dateStyle: 'medium'`,
//!   `timeStyle: 'short'`);
//! - het "lid sinds" van de profielkop: `05 mrt 2026` (twee cijfers voor de
//!   dag, korte maand).
//!
//! Een tijdzone is die uit Beheer → Instellingen (`timezone`), en anders die
//! van de server, zoals in Node.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::Value;

const MONTHS: [&str; 12] =
    ["januari", "februari", "maart", "april", "mei", "juni", "juli", "augustus", "september", "oktober", "november", "december"];
const MONTHS_EN: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_DE: [&str; 12] =
    ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const SHORT: [&str; 12] = ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"];

/// De tijdzone van een pagina: de instelling, of die van de server. Een naam
/// die ICU niet kent, gooide in Node een RangeError.
pub fn zone(setting: &str) -> Result<TimeZone, String> {
    if setting.is_empty() {
        return Ok(TimeZone::system());
    }
    TimeZone::get(setting).map_err(|_| format!("RangeError: Invalid time zone specified: {setting}"))
}

/// `parseStamp(v)` uit render.js: een getal is milliseconden; een tijd uit de
/// database zonder zone (`2026-07-28 18:20:33`) is UTC; de rest leest
/// `new Date(s)`.
pub fn parse_stamp(v: &Value) -> Option<Timestamp> {
    match v {
        // `if (!v) return null`: ook 0.
        Value::Number(n) => crate::js::epoch_ms(n.as_f64().filter(|n| *n != 0.0 && !n.is_nan())?),
        Value::String(s) if !s.is_empty() => {
            if DB_STAMP.is_match(s) {
                crate::js::db_date_parse(&format!("{}Z", s.replacen(' ', "T", 1)))
            } else {
                crate::js::date_parse(s)
            }
        }
        _ => None,
    }
}

static DB_STAMP: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"^\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}(:\d{2})?$").unwrap());

/// Het jaar zoals ICU het zonder tijdperk schrijft: 99, 2026; voor het jaar
/// 1 het jaar 1 voor Christus, enzovoort.
fn year(y: i16) -> String {
    if y <= 0 { (1 - i32::from(y)).to_string() } else { y.to_string() }
}

/// `formatDate(iso)`: `5 maart 2026`, of niets.
pub fn format_date(v: &Value, tz: &TimeZone) -> String {
    let Some(ts) = parse_stamp(v) else { return String::new() };
    let d = ts.to_zoned(tz.clone());
    format!("{} {} {}", d.day(), MONTHS[d.month() as usize - 1], year(d.year()))
}

/// `new Date(iso).toLocaleDateString(lang === 'en' ? 'en-GB' : lang, { dateStyle: 'long', timeZone })`.
pub fn format_date_locale(v: &Value, lang: &str, tz: &TimeZone) -> String {
    let Some(ts) = parse_stamp(v) else { return String::new() };
    let d = ts.to_zoned(tz.clone());
    let m = d.month() as usize - 1;
    match lang {
        "en" | "en-GB" => format!("{} {} {}", d.day(), MONTHS_EN[m], year(d.year())),
        "de" => format!("{}. {} {}", d.day(), MONTHS_DE[m], year(d.year())),
        _ => format!("{} {} {}", d.day(), MONTHS[m], year(d.year())),
    }
}

/// `formatDateTime(iso)`: `5 mrt 2026, 14:07`, of niets.
pub fn format_date_time(v: &Value, tz: &TimeZone) -> String {
    let Some(ts) = parse_stamp(v) else { return String::new() };
    let d = ts.to_zoned(tz.clone());
    format!("{} {} {}, {:02}:{:02}", d.day(), SHORT[d.month() as usize - 1], year(d.year()), d.hour(), d.minute())
}

/// `new Date(s).toLocaleDateString('nl-NL', { day: '2-digit', month: 'short',
/// year: 'numeric' })` in de tijdzone van de server: `05 mrt 2026`, of
/// `Invalid Date`.
pub fn short_date(s: &str) -> String {
    match crate::js::date_parse(s) {
        Some(ts) => {
            let d = ts.to_zoned(TimeZone::system());
            format!("{:02} {} {}", d.day(), SHORT[d.month() as usize - 1], year(d.year()))
        }
        None => "Invalid Date".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn de_vormen_van_icu() {
        let utc = TimeZone::UTC;
        assert_eq!(format_date(&json!("2026-03-05 14:07:00"), &utc), "5 maart 2026");
        assert_eq!(format_date(&json!("2026-08-05T14:07:00Z"), &utc), "5 augustus 2026");
        assert_eq!(format_date_time(&json!("2026-03-05 04:07:00"), &utc), "5 mrt 2026, 04:07");
        assert_eq!(format_date_time(&json!("2026-03-05T14:07:00Z"), &zone("Europe/Amsterdam").unwrap()), "5 mrt 2026, 15:07");
        assert_eq!(format_date(&json!(0), &utc), "");
        assert_eq!(format_date(&json!(1000), &utc), "1 januari 1970");
        assert_eq!(format_date(&json!("2026-03-05 14:07"), &utc), "5 maart 2026");
        assert_eq!(format_date(&json!("0099-01-01T00:00:00Z"), &utc), "1 januari 99");
        assert_eq!(format_date(&json!(""), &utc), "");
        assert_eq!(format_date(&json!(null), &utc), "");
        assert_eq!(format_date(&json!("garbage"), &utc), "");
        assert!(zone("Mars/Base").is_err());
    }
}
