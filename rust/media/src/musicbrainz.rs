//! MusicBrainz-opzoekingen (`services/MusicBrainzService.js`, `shaer-mbz`).
//! Maximaal 1 verzoek per seconde over het hele proces.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::Method;
use serde_json::{Value, json};
use url::Url;

use crate::ap::is_mbid;
use crate::ap::transport::safe_fetch;
use crate::config::Config;
use crate::http::request::url_host;
use crate::js;

const BASIS: &str = "https://musicbrainz.org/ws/2";

static LAST_REQ: Mutex<Option<Instant>> = Mutex::new(None);
static TURN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn user_agent(cfg: &Config) -> String {
    let base = cfg.public_base_url.as_deref().unwrap_or("").trim_end_matches('/');
    let contact = if !cfg.musicbrainz_contact.is_empty() {
        cfg.musicbrainz_contact.as_str()
    } else if !base.is_empty() {
        base
    } else {
        "geen-contact-ingesteld"
    };
    format!("Klonkt/1.0 ( {contact} )")
}

async fn op_de_beurt() {
    let _g = TURN_LOCK.lock().await;
    let wait = {
        let last = LAST_REQ.lock().unwrap_or_else(|e| e.into_inner());
        last.and_then(|t| Duration::from_secs(1).checked_sub(t.elapsed()))
    };
    if let Some(d) = wait {
        tokio::time::sleep(d).await;
    }
    *LAST_REQ.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

fn kandidaat(a: &Value) -> Option<Value> {
    let id = a.get("id").and_then(Value::as_str)?;
    let name = a.get("name").and_then(Value::as_str)?;
    if id.is_empty() || name.is_empty() {
        return None;
    }
    let ls = a.get("life-span");
    let begin = ls.and_then(|v| v.get("begin")).and_then(Value::as_str).filter(|s| !s.is_empty());
    let ended = ls.and_then(|v| v.get("ended")).and_then(Value::as_bool).unwrap_or(false);
    let end = if ended {
        ls.and_then(|v| v.get("end")).and_then(Value::as_str).filter(|s| !s.is_empty())
    } else {
        None
    };
    let jaren = [begin, end].into_iter().flatten().collect::<Vec<_>>().join(" – ");
    let score = a.get("score").map(js::json_to_number).filter(|n| !n.is_nan()).unwrap_or(0.0);
    Some(json!({
        "mbid": id,
        "naam": name,
        "toelichting": a.get("disambiguation").and_then(Value::as_str).unwrap_or(""),
        "soort": a.get("type").and_then(Value::as_str).unwrap_or(""),
        "land": a.get("country").and_then(Value::as_str).unwrap_or(""),
        "jaren": jaren,
        "url": format!("https://musicbrainz.org/artist/{id}"),
        "score": js::json_number(score),
    }))
}

pub async fn zoek_artiesten(cfg: &Config, naam: &str, limit: usize) -> Vec<Value> {
    let q = js::trim(naam);
    if q.is_empty() {
        return Vec::new();
    }
    let lim = limit.clamp(1, 25);
    let url = format!("{BASIS}/artist?query={}&fmt=json&limit={lim}", js::encode_uri_component(q));
    op_de_beurt().await;
    let Ok(res) = safe_fetch(
        cfg,
        Method::GET,
        &url,
        vec![("accept".into(), "application/json".into()), ("user-agent".into(), user_agent(cfg))],
        None,
    )
    .await
    else {
        return Vec::new();
    };
    if res.status < 200 || res.status >= 300 {
        return Vec::new();
    }
    let Ok(doc) = serde_json::from_slice::<Value>(&res.body) else {
        return Vec::new();
    };
    doc.get("artists")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(kandidaat).collect())
        .unwrap_or_default()
}

pub async fn haal_artiest(cfg: &Config, mbid: &str) -> Option<Value> {
    if !is_mbid(mbid) {
        return None;
    }
    let url = format!("{BASIS}/artist/{}?inc=url-rels&fmt=json", js::encode_uri_component(mbid));
    op_de_beurt().await;
    let res = safe_fetch(
        cfg,
        Method::GET,
        &url,
        vec![("accept".into(), "application/json".into()), ("user-agent".into(), user_agent(cfg))],
        None,
    )
    .await
    .ok()?;
    if res.status < 200 || res.status >= 300 {
        return None;
    }
    let doc = serde_json::from_slice::<Value>(&res.body).ok()?;
    kandidaat(&doc)
}

pub async fn controleer_terugweg(cfg: &Config, mbid: &str, domein: &str) -> (bool, Vec<String>) {
    if !is_mbid(mbid) || domein.is_empty() {
        return (false, Vec::new());
    }
    let Ok(u) = Url::parse(domein) else {
        return (false, Vec::new());
    };
    let host = url_host(&u).to_lowercase();
    if host.is_empty() {
        return (false, Vec::new());
    }
    let url = format!("{BASIS}/artist/{}?inc=url-rels&fmt=json", js::encode_uri_component(mbid));
    op_de_beurt().await;
    let Ok(res) = safe_fetch(
        cfg,
        Method::GET,
        &url,
        vec![("accept".into(), "application/json".into()), ("user-agent".into(), user_agent(cfg))],
        None,
    )
    .await
    else {
        return (false, Vec::new());
    };
    if res.status < 200 || res.status >= 300 {
        return (false, Vec::new());
    }
    let Ok(doc) = serde_json::from_slice::<Value>(&res.body) else {
        return (false, Vec::new());
    };
    let urls: Vec<String> = doc
        .get("relations")
        .and_then(Value::as_array)
        .map(|rels| {
            rels.iter()
                .filter_map(|rel| rel.get("url").and_then(|u| u.get("resource")).and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let wijst = urls
        .iter()
        .any(|u| Url::parse(u).ok().is_some_and(|p| url_host(&p).to_lowercase() == host));
    (wijst, urls)
}
