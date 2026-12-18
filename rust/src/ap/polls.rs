//! Fediverse-peilingen bij binnenkomst (`services/ap-polls.js`):
//! `parse_poll` (AS2 `Question`) en `record_poll_ballot` (`poll_votes`).

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::is_truthy;
use super::note::parse_own_poll;
use crate::js;

fn json_num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => js::to_number(s),
        Value::Bool(true) => 1.0,
        _ => 0.0,
    }
}

/// `parsePoll(o)`: AS2 `Question` -> compact JSON-object of `None`.
pub fn parse_poll(o: &Value) -> Option<Value> {
    if o.get("type").and_then(Value::as_str) != Some("Question") {
        return None;
    }
    let any_of = o.get("anyOf").and_then(Value::as_array);
    let one_of = o.get("oneOf").and_then(Value::as_array);
    let raw = any_of.or(one_of)?;
    if raw.is_empty() {
        return None;
    }
    let mut options = Vec::new();
    for opt in raw.iter().take(12) {
        let name: String = opt
            .get("name")
            .filter(|v| !v.is_null())
            .map(js::to_js_string)
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        if name.is_empty() {
            continue;
        }
        let count_raw: f64 = opt
            .get("replies")
            .and_then(|r| r.get("totalItems"))
            .map_or(0.0, json_num);
        let count = if count_raw.is_finite() { (count_raw as i64).max(0) } else { 0 };
        options.push(json!({ "name": name, "count": count }));
    }
    if options.is_empty() {
        return None;
    }
    let closed_v = o.get("closed");
    let end_time = o
        .get("endTime")
        .filter(|v| is_truthy(v))
        .cloned()
        .or_else(|| closed_v.filter(|v| v.is_string()).cloned())
        .unwrap_or(Value::Null);
    let end_expired = end_time
        .as_str()
        .and_then(js::date_parse)
        .is_some_and(|ts| ts.as_millisecond() <= jiff::Timestamp::now().as_millisecond());
    let closed = closed_v.is_some_and(is_truthy) || end_expired;
    let voters_n = o.get("votersCount").map(json_num).filter(|n| n.is_finite() && *n != 0.0);
    let voters = voters_n.map_or(Value::Null, |n| json!(n as i64));
    Some(json!({
        "multiple": any_of.is_some(),
        "options": options,
        "endTime": end_time,
        "closed": closed,
        "voters": voters,
        "voted": Value::Null,
    }))
}

/// `recordPollBallot(postId, actorUri, rawChoice)`: geeft `true` terug als het doel
/// een eigen peiling is (ongeacht of de stem geteld of geweigerd werd), zodat een stem
/// nooit per ongeluk als gewone reactie wordt opgeslagen.
pub fn record_poll_ballot(conn: &Connection, post_id: &str, actor_uri: &str, raw_choice: &Value) -> bool {
    let choice: String = if raw_choice.is_null() {
        return false;
    } else {
        js::to_js_string(raw_choice).chars().take(300).collect()
    };
    if choice.is_empty() {
        return false;
    }
    let raw_poll: Option<String> = conn
        .query_row("SELECT poll_json FROM posts WHERE id = ?", [post_id], |r| r.get::<_, Option<String>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten();
    let Some(poll) = parse_own_poll(raw_poll) else {
        return false;
    };
    if poll.closed {
        return true;
    }
    if !poll.options.iter().any(|o| o == &choice) {
        return true;
    }
    if !poll.multiple {
        let seen = conn
            .query_row(
                "SELECT 1 FROM poll_votes WHERE post_id = ? AND actor_uri = ? LIMIT 1",
                params![post_id, actor_uri],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();
        if seen {
            return true;
        }
    }
    let _ = conn.execute(
        "INSERT OR IGNORE INTO poll_votes (post_id, actor_uri, choice) VALUES (?, ?, ?)",
        params![post_id, actor_uri, choice],
    );
    true
}
