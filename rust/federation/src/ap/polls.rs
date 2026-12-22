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

/// `voteOnPoll(site, questionId, choices)` uit `services/ap-polls.js`.
pub async fn vote_on_poll(
    state: &crate::state::FederationState,
    base: &str,
    slug: &str,
    question_id: &str,
    choices: &[String],
) -> Result<(), &'static str> {
    if base.is_empty() || slug.is_empty() || question_id.is_empty() {
        return Err("config");
    }
    let slug_c = slug.to_owned();
    let qid_c = question_id.to_owned();
    let row: Option<(Option<String>, Option<String>)> = state
        .db
        .run(move |conn| {
            Ok(conn
                .query_row(
                    "SELECT author_uri, poll_json FROM ap_timeline WHERE id = ? AND slug = ? LIMIT 1",
                    params![qid_c, slug_c],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
        .await
        .ok()
        .flatten();
    let Some((author_uri, Some(poll_raw))) = row else { return Err("not_found") };
    let Ok(mut poll) = serde_json::from_str::<Value>(&poll_raw) else { return Err("not_found") };
    if poll.get("closed").is_some_and(is_truthy) {
        return Err("closed");
    }
    if poll.get("voted").is_some_and(is_truthy) {
        return Err("already");
    }
    let valid: std::collections::HashSet<String> = poll
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|o| o.get("name").and_then(Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut picks: Vec<String> = choices.iter().filter(|c| valid.contains(c.as_str())).cloned().collect();
    if picks.is_empty() {
        return Err("invalid");
    }
    let multiple = poll.get("multiple").is_some_and(is_truthy);
    let chosen: Vec<String> = if multiple {
        let mut seen = std::collections::HashSet::new();
        picks.into_iter().filter(|c| seen.insert(c.clone())).collect()
    } else {
        vec![picks.remove(0)]
    };
    let Some(author_uri) = author_uri.filter(|s| !s.is_empty()) else { return Err("unreachable") };
    let Some(author) = super::transport::fetch_actor(state, base, &author_uri, &[], "poll").await else {
        return Err("unreachable");
    };
    let Some(inbox) = author
        .get("inbox")
        .and_then(Value::as_str)
        .or_else(|| author.pointer("/endpoints/sharedInbox").and_then(Value::as_str))
        .map(str::to_owned)
    else {
        return Err("unreachable");
    };
    let me = super::actor_id(base, slug);
    let slug_k = slug.to_owned();
    let private_pem = match state.db.run(move |conn| super::actor::get_or_create_keys(conn, &slug_k).map(|k| k.1)).await {
        Ok(p) => p,
        Err(_) => return Err("config"),
    };
    for name in &chosen {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let nid = format!("{me}/votes/{now_ms}-{}", super::new_rid());
        let published = js::iso(jiff::Timestamp::now()).unwrap_or_default();
        let note = json!({
            "id": nid,
            "type": "Note",
            "attributedTo": me,
            "to": [author_uri],
            "name": name,
            "inReplyTo": question_id,
            "published": published,
        });
        let create = json!({
            "@context": (*super::CONTEXT).clone(),
            "id": format!("{nid}/activity"),
            "type": "Create",
            "actor": me,
            "to": [author_uri],
            "object": note,
        });
        let st_c = state.clone();
        let sl_c = slug.to_owned();
        let in_c = inbox.clone();
        let kid = format!("{me}#main-key");
        let pem = private_pem.clone();
        tokio::spawn(async move {
            super::delivery::deliver_now_or_queue(&st_c, &sl_c, &in_c, &create, &kid, &pem).await;
        });
    }
    if let Some(obj) = poll.as_object_mut() {
        obj.insert(
            "voted".into(),
            if multiple { json!(chosen) } else { Value::String(chosen[0].clone()) },
        );
        if let Some(Value::Array(opts)) = obj.get_mut("options") {
            for o in opts {
                if let Some(name) = o.get("name").and_then(Value::as_str)
                    && chosen.iter().any(|c| c == name)
                {
                    let c = o.get("count").and_then(Value::as_i64).unwrap_or(0) + 1;
                    if let Some(om) = o.as_object_mut() {
                        om.insert("count".into(), json!(c));
                    }
                }
            }
        }
        if let Some(Value::Number(v)) = obj.get("voters") {
            let next = v.as_i64().unwrap_or(0) + 1;
            obj.insert("voters".into(), json!(next));
        }
    }
    let slug_u = slug.to_owned();
    let qid_u = question_id.to_owned();
    let updated_json = serde_json::to_string(&poll).unwrap_or_default();
    let _ = state
        .db
        .run(move |conn| {
            let _ = conn.execute(
                "UPDATE ap_timeline SET poll_json = ? WHERE id = ? AND slug = ?",
                params![updated_json, qid_u, slug_u],
            );
            Ok(())
        })
        .await;
    Ok(())
}

/// `voteOnRemotePoll(site, questionUrl, choices)` uit `services/ap-polls.js`.
pub async fn vote_on_remote_poll(
    state: &crate::state::FederationState,
    base: &str,
    slug: &str,
    question_url: &str,
    choices: &[String],
) -> Result<(), &'static str> {
    let ql = question_url.to_ascii_lowercase();
    if base.is_empty() || slug.is_empty() || !(ql.starts_with("http://") || ql.starts_with("https://")) {
        return Err("config");
    }
    let slug_c = slug.to_owned();
    let moved = state
        .db
        .run(move |conn| {
            Ok(conn
                .query_row("SELECT moved_to FROM sites WHERE slug = ?", [&slug_c], |r| r.get::<_, Option<String>>(0))
                .optional()?
                .flatten())
        })
        .await
        .ok()
        .flatten();
    if super::publish::moved_lock(moved.as_deref()).is_some() {
        return Err("moved");
    }
    let Some(q) = super::transport::fetch_actor(state, base, question_url, &[], "poll").await else {
        return Err("not_found");
    };
    if q.get("type").and_then(Value::as_str) != Some("Question") {
        return Err("not_found");
    }
    let Some(qid) = q.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Err("not_found");
    };
    let Some(poll) = parse_poll(&q) else { return Err("not_found") };
    if poll.get("closed").is_some_and(is_truthy) {
        return Err("closed");
    }
    let valid: std::collections::HashSet<String> = poll
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|o| o.get("name").and_then(Value::as_str).map(str::to_owned)).collect())
        .unwrap_or_default();
    let mut picks: Vec<String> = choices.iter().filter(|c| valid.contains(c.as_str())).cloned().collect();
    if picks.is_empty() {
        return Err("invalid");
    }
    let multiple = poll.get("multiple").is_some_and(is_truthy);
    let chosen: Vec<String> = if multiple {
        let mut seen = std::collections::HashSet::new();
        picks.into_iter().filter(|c| seen.insert(c.clone())).collect()
    } else {
        vec![picks.remove(0)]
    };
    let Some(author_uri) = super::timeline::actor_uri_of(q.get("attributedTo")) else {
        return Err("unreachable");
    };
    let Some(author) = super::transport::fetch_actor(state, base, &author_uri, &[], "poll").await else {
        return Err("unreachable");
    };
    let Some(inbox) = author
        .get("inbox")
        .and_then(Value::as_str)
        .or_else(|| author.pointer("/endpoints/sharedInbox").and_then(Value::as_str))
        .map(str::to_owned)
    else {
        return Err("unreachable");
    };
    let me = super::actor_id(base, slug);
    let slug_k = slug.to_owned();
    let private_pem = match state.db.run(move |conn| super::actor::get_or_create_keys(conn, &slug_k).map(|k| k.1)).await {
        Ok(p) => p,
        Err(_) => return Err("config"),
    };
    for name in chosen {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let nid = format!("{me}/votes/{now_ms}-{}", super::new_rid());
        let published = js::iso(jiff::Timestamp::now()).unwrap_or_default();
        let note = json!({
            "id": nid,
            "type": "Note",
            "attributedTo": me,
            "to": [author_uri],
            "name": name,
            "inReplyTo": qid,
            "published": published,
        });
        let create = json!({
            "@context": (*super::CONTEXT).clone(),
            "id": format!("{nid}/activity"),
            "type": "Create",
            "actor": me,
            "to": [author_uri],
            "object": note,
        });
        let st_c = state.clone();
        let sl_c = slug.to_owned();
        let in_c = inbox.clone();
        let kid = format!("{me}#main-key");
        let pem = private_pem.clone();
        tokio::spawn(async move {
            super::delivery::deliver_now_or_queue(&st_c, &sl_c, &in_c, &create, &kid, &pem).await;
        });
    }
    Ok(())
}
