//! Zachte groepen (shaer-mbji): `services/conversation-key.js`.

use std::collections::BTreeSet;

use serde_json::Value;

use super::PUBLIC;

/// Is dit een persoonlijk adres, en geen publiek of volgerscollectie?
pub fn is_personal_address(uri: &str) -> bool {
    let lower = uri.as_bytes();
    let is_http = lower.len() >= 7 && (uri[..7].eq_ignore_ascii_case("http://") || (uri.len() >= 8 && uri[..8].eq_ignore_ascii_case("https://")));
    if !is_http {
        return false;
    }
    if matches!(uri, u if u == PUBLIC || u == "as:Public" || u == "Public") {
        return false;
    }
    let trimmed = uri.strip_suffix('/').unwrap_or(uri);
    !trimmed.ends_with("/followers")
}

fn address_list(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else {
        return vec![];
    };
    let slice: Vec<&Value> = match v {
        Value::Array(a) => a.iter().collect(),
        other => vec![other],
    };
    slice
        .into_iter()
        .filter_map(|x| match x {
            Value::String(s) => Some(s.clone()),
            Value::Object(m) => m.get("id").and_then(Value::as_str).map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// De andere deelnemers van een binnenkomende note: afzender plus iedereen in `to`/`cc`, zonder `me`.
pub fn participants_of(note: &Value, author: &str, me: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    if is_personal_address(author) {
        set.insert(author.to_owned());
    }
    for u in address_list(note.get("to")).into_iter().chain(address_list(note.get("cc"))) {
        if is_personal_address(&u) {
            set.insert(u);
        }
    }
    set.remove(me);
    set.into_iter().collect()
}

/// De gesprekssleutel van een set deelnemers (`' '` als scheiding tussen URI's).
pub fn conversation_key(others: &[String]) -> String {
    let set: BTreeSet<&str> = others.iter().map(String::as_str).filter(|u| is_personal_address(u)).collect();
    set.into_iter().collect::<Vec<_>>().join(" ")
}

/// De deelnemers uit een gesprekssleutel (`participantsOfKey`).
pub fn participants_of_key(key: &str) -> Vec<String> {
    key.split(' ').filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

/// `contextOf(note)` (FEP-7888).
pub fn context_of(note: &Value) -> Option<String> {
    let c = note.get("context")?;
    let id = match c {
        Value::String(s) => s.as_str(),
        Value::Object(m) => m.get("id").and_then(Value::as_str)?,
        _ => return None,
    };
    if id.len() >= 7 && (id[..7].eq_ignore_ascii_case("http://") || (id.len() >= 8 && id[..8].eq_ignore_ascii_case("https://"))) {
        Some(id.to_owned())
    } else {
        None
    }
}
