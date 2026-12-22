//! `ownPollView(post)` en `pollTally(postId)` uit services/ap-polls.js: een
//! peiling op een eigen post zoals de postpagina hem toont, met per keuze het
//! aantal stemmen en het percentage. Stemmen gaat via het fediverse; dit is
//! alleen de weergave.
//!
//! De definitie leest [`crate::ap::note::parse_own_poll`], dezelfde die de
//! Question-vorm op een Note bouwt.

use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::ap::is_truthy;
use crate::ap::music::sql_json;
use crate::ap::note::parse_own_poll;
use crate::interactions::js_numbers;
use crate::js;

/// De velden van `Object.prototype` die een functie zijn. `counts[naam]` vindt
/// die als niemand op een keuze met zo'n naam stemde.
const PROTO_FUNCTIONS: [&str; 11] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// De stand van een peiling: per keuze het aantal stemmen, en hoeveel
/// verschillende stemmers.
pub struct Tally {
    /// `counts`: alleen de eigen velden van het object. Een keuze die
    /// `__proto__` heet, komt er in JavaScript niet in (die toewijzing doet
    /// niets), en dus hier ook niet.
    pub counts: HashMap<String, i64>,
    pub voters: i64,
}

/// `pollTally(postId)`. Een fout (een tabel die er nog niet is, een id dat
/// niet te binden is) laat staan wat er al geteld was.
pub fn poll_tally(conn: &Connection, post_id: Option<&Value>) -> Tally {
    let mut tally = Tally { counts: HashMap::new(), voters: 0 };
    // `post.id` dat er niet is, is `undefined`, en dat bindt better-sqlite3 als NULL.
    let Ok(id) = post_id.map_or(Ok(rusqlite::types::Value::Null), crate::db::bind_js) else { return tally };
    let counts = (|| -> rusqlite::Result<Vec<(rusqlite::types::Value, rusqlite::types::Value)>> {
        let mut stmt = conn.prepare("SELECT choice, COUNT(*) AS n FROM poll_votes WHERE post_id = ? GROUP BY choice")?;
        let rows = stmt.query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    })();
    let Ok(counts) = counts else { return tally };
    for (choice, n) in counts {
        let key = js::to_js_string(&sql_json(&choice));
        if key == "__proto__" {
            continue;
        }
        tally.counts.insert(key, js::sql_to_number(&n) as i64);
    }
    let voters = conn.query_row("SELECT COUNT(DISTINCT actor_uri) AS n FROM poll_votes WHERE post_id = ?", [&id], |r| {
        r.get::<_, i64>(0)
    });
    if let Ok(v) = voters {
        tally.voters = v;
    }
    tally
}

/// `ownPollView(post)`: de opties met aantal en percentage, de totalen en de
/// stand, of `null` als de post geen (geldige) peiling heeft.
///
/// Bij meerkeuze is het percentage het deel van de stemmers (samen kan dat
/// boven de 100 komen), anders het deel van de stemmen. Afgerond met
/// `Math.round`.
pub fn own_poll_view(conn: &Connection, post: &Value) -> rusqlite::Result<Value> {
    // `parseOwnPoll(post && post.poll_json)`: tekst wordt geparst, een object
    // gaat zoals het is (hier via zijn JSON), de rest is geen peiling.
    let raw = if is_truthy(post) {
        match post.get("poll_json") {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(v @ (Value::Object(_) | Value::Array(_))) => Some(js::stringify(v)),
            _ => None,
        }
    } else {
        None
    };
    let Some(poll) = parse_own_poll(raw) else { return Ok(Value::Null) };
    let tally = poll_tally(conn, post.get("id"));
    let total: i64 = tally.counts.values().sum();
    let denom = if poll.multiple { tally.voters } else { total };
    let options: Vec<Value> = poll
        .options
        .iter()
        .map(|name| {
            let mut o = Map::new();
            o.insert("name".into(), json!(name));
            let pct = |count: f64| {
                if denom != 0 { js::json_number(js::math_round(count / denom as f64 * 100.0)) } else { json!(0) }
            };
            match tally.counts.get(name) {
                Some(&n) => {
                    o.insert("count".into(), json!(n));
                    o.insert("pct".into(), pct(n as f64));
                }
                // `counts[naam] || 0` vindt zonder stemmen wat Object.prototype
                // onder die naam heeft: bij `__proto__` het prototype zelf (in
                // JSON `{}`), bij een methode een functie (die JSON.stringify
                // weglaat). Het percentage is dan NaN, in JSON `null`.
                _ if name == "__proto__" => {
                    o.insert("count".into(), json!({}));
                    o.insert("pct".into(), pct(f64::NAN));
                }
                _ if PROTO_FUNCTIONS.contains(&name.as_str()) => {
                    o.insert("pct".into(), pct(f64::NAN));
                }
                _ => {
                    o.insert("count".into(), json!(0));
                    o.insert("pct".into(), pct(0.0));
                }
            }
            Value::Object(o)
        })
        .collect();
    let mut out = Map::new();
    out.insert("multiple".into(), json!(poll.multiple));
    out.insert("options".into(), Value::Array(options));
    out.insert("total".into(), json!(total));
    out.insert("voters".into(), json!(tally.voters));
    out.insert("endTime".into(), js_numbers(poll.end_time.clone()));
    out.insert("closed".into(), json!(poll.closed));
    Ok(Value::Object(out))
}
