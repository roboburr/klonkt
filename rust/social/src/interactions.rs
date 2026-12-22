//! `getInteractions(postId, base, site)` uit services/ActivityPubService.js:
//! wat het fediverse onder een post deed, klaar voor de postpagina. De
//! antwoorden van een ander en onze eigen antwoorden als één draadje (twee
//! niveaus: een bovenste reactie en alles eronder), en hoeveel likes en boosts
//! er binnenkwamen.
//!
//! Met wat hij aanroept: `replyMedia` en `stripLeadingMentions` uit hetzelfde
//! bestand, en `canonicalReactionUri` en `getReactionsFor` uit
//! services/ap-reactions.js. `deriveHandle` en `normalizeEmojiStory` staan al
//! in [`crate::ap::actor`] en [`crate::ap::note`].
//!
//! De knopen verwijzen in Node naar elkaar (een kind hangt als object in de
//! `children` van zijn voorouder); hier staan ze in één lijst en verwijzen ze
//! met hun plek, en pas aan het eind worden ze JSON.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Value, json};

use crate::ap::actor::derive_handle;
use crate::ap::is_truthy;
use crate::ap::music::{sql_json, sql_truthy};
use crate::ap::note::normalize_emoji_story;
use crate::ap::text::js_re;
use crate::js;
use crate::row::JsRow;

/// Een geparste JSON-waarde met de getallen zoals `JSON.parse` ze gaf: elk
/// getal is een double, dus `2.0`, `1e2` en `-0` zijn gehele getallen (zoals
/// [`js::json_number`] ze schrijft) en een geheel getal boven 2^53 wordt
/// afgerond. Voor wat ongewijzigd uit een JSON-kolom of -pakketje naar buiten
/// gaat.
pub fn js_numbers(v: Value) -> Value {
    match v {
        // Een geheel getal schrijft JavaScript als geheel getal tot 1e21; ook
        // boven 2^53, waar `js::json_number` een double laat staan.
        Value::Number(n) => match n.as_f64().unwrap_or(f64::NAN) {
            f if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.2e18 => Value::from(f as i64),
            f => js::json_number(f),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(js_numbers).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, js_numbers(v))).collect()),
        other => other,
    }
}

/// De TypeError die Node gooide; de route ving hem op en toonde een lege draad.
fn type_error(msg: &str) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(format!("TypeError: {msg}").into())
}

/// Een JSON-waarde als parameter, zoals better-sqlite3 hem bond; wat niet te
/// binden is, gooide daar een TypeError.
fn bind(v: &Value) -> rusqlite::Result<rusqlite::types::Value> {
    crate::db::bind_js(v).map_err(|e| rusqlite::Error::UserFunctionError(e.into()))
}

/// `/^https?:\/\//i.test(s)`. Met de hand en niet met `(?i)`: de regex-crate
/// vouwt dan ook `ſ` tot `s`, JavaScript zonder de u-vlag niet.
fn is_http_url(s: &str) -> bool {
    s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

/// `stripLeadingMentions(html)`: de @vermeldingen vooraan een antwoord eraf,
/// eerst als link en dan als kale tekst. Een lege of ontbrekende inhoud blijft
/// zoals hij was.
///
/// De patronen zijn die van Node, met twee dingen uitgeschreven: de `i`-vlag
/// raakt alleen `<p` en `<a`, dus die staan er als `[pP]` en `[aA]` (de
/// regex-crate zou met `(?i)` ook Unicode-varianten vouwen), en `\w` en `\b`
/// zijn in JavaScript zonder u-vlag ASCII, hier dus ook.
pub fn strip_leading_mentions(html: &str) -> String {
    static LINKS: LazyLock<Regex> = LazyLock::new(|| {
        js_re(r"^([JS_SPACE]*<[pP][^>]*>)?[JS_SPACE]*(?:<[aA](?-u:\b)[^>]*>[JS_SPACE]*@[^<]+</[aA]>[ \u{a0}]*)+")
    });
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
        js_re(r"^([JS_SPACE]*<[pP][^>]*>)?[JS_SPACE]*(?:@[0-9A-Za-z_.-]+(?:@[0-9A-Za-z_.-]+)?[ \u{a0}]+)+")
    });
    let keep_p = |c: &regex::Captures<'_>| c.get(1).map_or(String::new(), |m| m.as_str().to_owned());
    let s = LINKS.replacen(html, 1, keep_p).into_owned();
    PLAIN.replacen(&s, 1, keep_p).into_owned()
}

/// `stripLeadingMentions` op een databasewaarde: `if (!html) return html`.
fn strip_value(v: &rusqlite::types::Value) -> Value {
    match v {
        rusqlite::types::Value::Text(t) if !t.is_empty() => json!(strip_leading_mentions(t)),
        rusqlite::types::Value::Integer(_) | rusqlite::types::Value::Real(_) if sql_truthy(v) => {
            json!(strip_leading_mentions(&js::to_js_string(&sql_json(v))))
        }
        _ => sql_json(v),
    }
}

/// `replyMedia(json)`: de media van een binnenkomende reactie in de vorm van
/// onze eigen antwoorden. Alleen http(s), hooguit vier.
pub fn reply_media(raw: &rusqlite::types::Value) -> Vec<Value> {
    let text = if sql_truthy(raw) { js::to_js_string(&sql_json(raw)) } else { "[]".into() };
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&text) else { return Vec::new() };
    list.iter()
        .filter(|m| is_truthy(m) && m.get("url").and_then(Value::as_str).is_some_and(is_http_url))
        .take(4)
        .map(|m| {
            let mut o = Map::new();
            o.insert("url".into(), m["url"].clone());
            let kind = [m.get("type"), m.get("mediaType")].into_iter().flatten().find(|v| is_truthy(v));
            o.insert("mediaType".into(), json!(kind.map_or(String::new(), js::to_js_string)));
            o.insert("name".into(), json!(m.get("name").and_then(Value::as_str).unwrap_or("")));
            if let Some(p) = m.get("poster").and_then(Value::as_str).filter(|p| is_http_url(p)) {
                o.insert("poster".into(), json!(p));
            }
            Value::Object(o)
        })
        .collect()
}

/// `canonicalReactionUri(slug, uri)`: de object-URI uit de tijdlijn als we de
/// post daar kennen (ook via zijn leesbare permalink), anders de invoer. Een
/// fout is de invoer.
fn canonical_reaction_uri(conn: &Connection, slug: &Value, uri: &str) -> String {
    if !is_truthy(slug) || uri.is_empty() {
        return uri.to_owned();
    }
    let attempt = || -> rusqlite::Result<String> {
        let slug = bind(slug)?;
        if conn
            .query_row("SELECT 1 FROM ap_timeline WHERE slug = ? AND id = ?", rusqlite::params![slug, uri], |_| Ok(()))
            .optional()?
            .is_some()
        {
            return Ok(uri.to_owned());
        }
        let row = conn
            .query_row("SELECT id FROM ap_timeline WHERE slug = ? AND url = ? LIMIT 1", rusqlite::params![slug, uri], |r| {
                r.get::<_, rusqlite::types::Value>(0)
            })
            .optional()?;
        Ok(match row {
            Some(id) if sql_truthy(&id) => js::to_js_string(&sql_json(&id)),
            _ => uri.to_owned(),
        })
    };
    attempt().unwrap_or_else(|_| uri.to_owned())
}

/// Wat ik met een object deed.
#[derive(Clone, Copy, Default)]
struct Mine {
    liked: bool,
    boosted: bool,
}

/// `getReactionsFor(slug, uris)`: voor een hele draad in één vraag, hooguit
/// vijfhonderd verschillende URI's. Een fout is "niets gedaan".
fn reactions_for(conn: &Connection, slug: &Value, uris: &[String]) -> HashMap<String, Mine> {
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    let list: Vec<&String> = uris.iter().filter(|u| !u.is_empty() && seen.insert(u.as_str())).take(500).collect();
    if !is_truthy(slug) || list.is_empty() {
        return out;
    }
    let attempt = || -> rusqlite::Result<Vec<(rusqlite::types::Value, rusqlite::types::Value)>> {
        let sql = format!(
            "SELECT target_uri, kind FROM ap_my_reactions
        WHERE site_slug = ? AND target_uri IN ({})",
            vec!["?"; list.len()].join(",")
        );
        let mut args = vec![bind(slug)?];
        args.extend(list.iter().map(|u| rusqlite::types::Value::Text((*u).clone())));
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
        rows
    };
    for (target, kind) in attempt().unwrap_or_default() {
        let rusqlite::types::Value::Text(target) = target else { continue };
        let cur: &mut Mine = out.entry(target).or_default();
        match kind {
            rusqlite::types::Value::Text(k) if k == "like" => cur.liked = true,
            rusqlite::types::Value::Text(k) if k == "boost" => cur.boosted = true,
            _ => {}
        }
    }
    out
}

/// Een knoop in het draadje: de velden in de volgorde van Node, en daarnaast
/// wat de boom en de deelnemerslijst nodig hebben.
struct Node {
    fields: Map<String, Value>,
    note_id: Option<String>,
    /// `n.parent`, alleen als hij waar is (`r.parent_uri || null`).
    parent: Option<String>,
    mine: bool,
    actor_uri: Value,
    actor_url: Value,
    actor_handle: Value,
    /// `created_at`, voor de sortering.
    created_at: Value,
    children: Vec<usize>,
    participants: Vec<Value>,
}

/// `new Date(v)` als getal (milliseconden, of NaN). Een databasetijd zonder
/// zone is UTC, zoals overal in deze crate ([`js::db_date_parse`]).
fn time_value(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => js::epoch_ms(n.as_f64().unwrap_or(f64::NAN)).map_or(f64::NAN, |t| t.as_millisecond() as f64),
        Value::String(s) => js::db_date_parse(s).map_or(f64::NAN, |t| t.as_millisecond() as f64),
        Value::Array(_) | Value::Object(_) => {
            js::db_date_parse(&js::to_js_string(v)).map_or(f64::NAN, |t| t.as_millisecond() as f64)
        }
    }
}

/// `site && site[k]`: het veld als de site waar is.
fn site_field<'a>(site: &'a Value, k: &str) -> Option<&'a Value> {
    if is_truthy(site) { site.get(k) } else { None }
}

/// De eerste ware waarde, zoals `a || b`.
fn first_truthy<'a>(vals: impl IntoIterator<Item = Option<&'a Value>>) -> Option<&'a Value> {
    vals.into_iter().flatten().find(|v| is_truthy(v))
}

/// De media van een eigen antwoord: de bijlagen, zonder de PNG van een Emoji
/// Story (die tekent de pagina zelf). Een kapotte kolom is een lege lijst; geen
/// array met een Story erbij gooide in Node een TypeError (`m.filter`).
fn own_media(o: &JsRow) -> rusqlite::Result<Value> {
    let m = if o.truthy("attachments") {
        match serde_json::from_str::<Value>(&o.str("attachments").unwrap_or_default()) {
            Ok(v) => js_numbers(v),
            Err(_) => return Ok(json!([])),
        }
    } else {
        json!([])
    };
    let story = o.or("emoji_story_json").and_then(|j| serde_json::from_str::<Value>(&j).ok()).and_then(|v| normalize_emoji_story(&v));
    let Some(render) = story.as_ref().and_then(|st| st.get("render")).filter(|r| is_truthy(r)) else { return Ok(m) };
    let Value::Array(list) = m else { return Err(type_error("m.filter is not a function")) };
    Ok(Value::Array(
        list.into_iter().filter(|a| is_truthy(a) && !js::strict_equals(a.get("url"), Some(render))).collect(),
    ))
}

/// `getInteractions(postId, base, site)`.
///
/// `base` is wat de route meegeeft; was die leeg, dan viel Node terug op
/// PUBLIC_BASE_URL. Die terugval hoort hier bij de aanroeper (de route geeft
/// altijd een basis). Een fout is wat in Node een exceptie was; de route vangt
/// hem en toont dan een lege draad.
pub fn get_interactions(conn: &Connection, post_id: &Value, base: &str, site: &Value) -> rusqlite::Result<Value> {
    let pid = bind(post_id)?;
    let rows: Vec<JsRow> = {
        let mut stmt = conn.prepare(
            "SELECT id, kind, object_uri, parent_uri, actor_uri, actor_name, actor_handle, actor_url, actor_icon, content, published, created_at, acted_boost, acted_like, visibility, emoji_json, actor_emoji_json, media_json FROM ap_interactions WHERE post_id = ? ORDER BY created_at ASC",
        )?;
        let all = stmt.query_map([&pid], JsRow::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        // Privacy: een antwoord voor volgers of een DM hoort niet in de openbare
        // draad; likes en boosts tellen gewoon mee. Zonder zichtbaarheid is openbaar.
        all.into_iter()
            .filter(|r| {
                r.str("kind").as_deref() != Some("reply")
                    || !matches!(r.str("visibility").as_deref(), Some("followers" | "direct" | "onbekend"))
            })
            .collect()
    };
    let is_reply = |r: &JsRow| matches!(r.value("kind"), rusqlite::types::Value::Text(k) if k == "reply");
    let base_clean = base.trim_end_matches('/');
    let post_note_id = (!base_clean.is_empty()).then(|| format!("{base_clean}/ap/notes/{}", js::to_js_string(post_id)));
    // Onze eigen antwoorden tonen de SITE, voor iedereen (niet "Jij").
    let host = url::Url::parse(base_clean).map(|u| crate::http::request::url_host(&u)).unwrap_or_default();
    let site_name = first_truthy([site_field(site, "title"), site_field(site, "slug")]).cloned().unwrap_or_else(|| json!(""));
    let site_handle = match site_field(site, "slug") {
        Some(slug) if is_truthy(slug) && !host.is_empty() => format!("@{}@{host}", js::to_js_string(slug)),
        _ => String::new(),
    };
    let site_url = if base_clean.is_empty() { String::new() } else { format!("{base_clean}/") };
    let site_icon = first_truthy([site_field(site, "profile_photo")]).cloned().unwrap_or(Value::Null);
    let slug = first_truthy([site_field(site, "slug")]).cloned().unwrap_or(Value::Null);

    // Wat JIJ met deze reacties deed, uit de tussentabel en in één vraag; de
    // sleutel gaat door canonicalReactionUri, net als aan de schrijfkant.
    let mut key_order: Vec<String> = Vec::new();
    let mut my_key: HashMap<String, String> = HashMap::new();
    for r in rows.iter().filter(|r| is_reply(r)) {
        let Some(uri) = r.or("object_uri") else { continue };
        let key = canonical_reaction_uri(conn, &slug, &uri);
        if my_key.insert(uri.clone(), key).is_none() {
            key_order.push(uri);
        }
    }
    let keys: Vec<String> = key_order.iter().map(|u| my_key[u].clone()).collect();
    let mine = reactions_for(conn, &slug, &keys);
    let my_reaction = |uri: Option<String>| -> Mine {
        uri.and_then(|u| my_key.get(&u)).and_then(|k| mine.get(k)).copied().unwrap_or_default()
    };

    let mut nodes: Vec<Node> = Vec::new();
    for r in rows.iter().filter(|r| is_reply(r)) {
        let ik = my_reaction(r.str("object_uri"));
        let created_at = if r.truthy("published") { sql_json(r.value("published")) } else { sql_json(r.value("created_at")) };
        let parent = r.or("parent_uri");
        let mut f = Map::new();
        f.insert("noteId".into(), sql_json(r.value("object_uri")));
        f.insert("parent".into(), parent.clone().map_or(Value::Null, Value::from));
        f.insert("mine".into(), json!(false));
        f.insert("id".into(), sql_json(r.value("id")));
        for k in ["actor_uri", "actor_name", "actor_handle", "actor_url", "actor_icon"] {
            f.insert(k.into(), sql_json(r.value(k)));
        }
        f.insert("content".into(), strip_value(r.value("content")));
        f.insert("created_at".into(), created_at.clone());
        f.insert("emoji_json".into(), sql_json(r.value("emoji_json")));
        f.insert("actor_emoji_json".into(), sql_json(r.value("actor_emoji_json")));
        // De media van een ander (shaer-oi26), in de vorm van onze eigen antwoorden.
        f.insert("media".into(), Value::Array(reply_media(r.value("media_json"))));
        f.insert("acted_boost".into(), json!(ik.boosted));
        f.insert("acted_like".into(), json!(ik.liked));
        nodes.push(Node {
            note_id: r.str("object_uri"),
            parent,
            mine: false,
            actor_uri: sql_json(r.value("actor_uri")),
            actor_url: sql_json(r.value("actor_url")),
            actor_handle: sql_json(r.value("actor_handle")),
            created_at,
            fields: f,
            children: Vec::new(),
            participants: Vec::new(),
        });
    }

    // Ook ONZE antwoorden alleen als ze openbaar waren (shaer-7jkp).
    let binnen: HashSet<String> = nodes.iter().filter_map(|n| n.note_id.clone()).collect();
    let site_slug_str = site_field(site, "slug").filter(|s| is_truthy(s)).map(js::to_js_string);
    let own: Vec<JsRow> = {
        let mut stmt = conn.prepare("SELECT * FROM ap_outbox WHERE post_id = ? ORDER BY created_at ASC")?;
        let all = stmt.query_map([&pid], JsRow::from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        all.into_iter().filter(|o| !matches!(o.str("visibility").as_deref(), Some("friends" | "direct"))).collect()
    };
    for o in &own {
        let note_id = if base_clean.is_empty() {
            sql_json(o.value("id"))
        } else {
            json!(format!("{base_clean}/ap/notes/{}", js::to_js_string(&sql_json(o.value("id")))))
        };
        // Op een gedeelde server kan dit een antwoord van een MEDE-GEBRUIKER zijn
        // (shaer-wy1c): eigen site-afzender als zijn antwoord niet al in `binnen` staat.
        let o_site_slug = sql_json(o.value("site_slug"));
        let ander = match site_slug_str.as_deref() {
            Some(s) if o_site_slug.as_str() != Some(s) => Some(
                conn.query_row(
                    "SELECT slug, title, profile_photo FROM sites WHERE slug = ?",
                    [o.value("site_slug")],
                    JsRow::from_row,
                )
                .optional()?,
            ),
            _ => None,
        };
        let note_id_str = match &note_id {
            Value::String(s) => Some(s.as_str()),
            _ => None,
        };
        if ander.is_some() && note_id_str.is_some_and(|u| binnen.contains(u)) {
            continue;
        }
        let parent = o.or("in_reply_to");
        let created_at = sql_json(o.value("created_at"));
        let mut f = Map::new();
        f.insert("noteId".into(), note_id.clone());
        f.insert("parent".into(), parent.clone().map_or(Value::Null, Value::from));
        f.insert("mine".into(), json!(ander.is_none()));
        let (a_uri, a_name, a_handle, a_url, a_icon) = if let Some(row_opt) = ander {
            let a_slug_val = row_opt.as_ref().map(|r| sql_json(r.value("slug"))).unwrap_or_else(|| o_site_slug.clone());
            let a_slug = js::to_js_string(&a_slug_val);
            let a_title = row_opt
                .as_ref()
                .map(|r| sql_json(r.value("title")))
                .filter(is_truthy)
                .unwrap_or_else(|| a_slug_val.clone());
            let a_photo = row_opt
                .as_ref()
                .map(|r| sql_json(r.value("profile_photo")))
                .filter(is_truthy)
                .unwrap_or(Value::Null);
            let uri = crate::ap::actor_id(base_clean, &a_slug);
            f.insert("actor_uri".into(), json!(uri));
            (
                json!(uri),
                a_title,
                json!(format!("@{a_slug}@{host}")),
                json!(uri),
                a_photo,
            )
        } else {
            f.insert("outboxId".into(), sql_json(o.value("id")));
            (
                Value::Null,
                site_name.clone(),
                json!(site_handle),
                json!(site_url),
                site_icon.clone(),
            )
        };
        f.insert("content".into(), strip_value(o.value("content")));
        f.insert("created_at".into(), created_at.clone());
        f.insert("media".into(), own_media(o)?);
        f.insert("actor_name".into(), a_name);
        f.insert("actor_handle".into(), a_handle.clone());
        f.insert("actor_url".into(), a_url.clone());
        f.insert("actor_icon".into(), a_icon);
        nodes.push(Node {
            note_id: note_id.as_str().map(str::to_owned),
            parent,
            mine: a_uri.is_null(),
            actor_uri: a_uri,
            actor_url: a_url,
            actor_handle: a_handle,
            created_at,
            fields: f,
            children: Vec::new(),
            participants: Vec::new(),
        });
    }

    // `new Map(nodes.map(...))`: bij een dubbele noteId wint de laatste.
    let by_id: HashMap<String, usize> = nodes.iter().enumerate().filter_map(|(i, n)| Some((n.note_id.clone()?, i))).collect();

    // Wie er in het gesprek zit, per knoop (u02, de vermeldingenbalk van de
    // antwoordeditor): de schrijver en de schrijvers erboven, zonder onszelf,
    // ieder één keer, hooguit acht.
    for i in 0..nodes.len() {
        let mut seen: HashSet<String> = HashSet::new();
        let mut list = Vec::new();
        let mut cur = Some(i);
        let mut guard = 0;
        while let Some(c) = cur {
            if guard >= 12 || list.len() >= 8 {
                break;
            }
            guard += 1;
            let n = &nodes[c];
            if !n.mine && is_truthy(&n.actor_uri) {
                let uri = js::to_js_string(&n.actor_uri);
                if seen.insert(uri.clone()) {
                    let url = if is_truthy(&n.actor_url) { n.actor_url.clone() } else { n.actor_uri.clone() };
                    let handle = if is_truthy(&n.actor_handle) { n.actor_handle.clone() } else { json!(derive_handle(&uri)) };
                    list.push(json!({ "uri": n.actor_uri, "url": url, "handle": handle }));
                }
            }
            cur = n.parent.as_ref().and_then(|p| by_id.get(p).copied());
        }
        nodes[i].participants = list;
    }

    let is_top = |n: &Node| match &n.parent {
        None => true,
        Some(p) => post_note_id.as_deref() == Some(p.as_str()) || !by_id.contains_key(p),
    };
    let mut tops = Vec::new();
    for i in 0..nodes.len() {
        if is_top(&nodes[i]) {
            tops.push(i);
            continue;
        }
        let (mut anc, mut guard) = (i, 0);
        while !is_top(&nodes[anc]) && guard < 12 {
            guard += 1;
            anc = by_id[nodes[anc].parent.as_ref().expect("geen top, dus een ouder")];
        }
        nodes[anc].children.push(i);
    }
    let times: Vec<f64> = nodes.iter().map(|n| time_value(&n.created_at)).collect();
    let by_time = |a: &usize, b: &usize| times[*a] - times[*b];
    js::v8_sort(&mut tops, by_time);
    for &t in &tops {
        let mut kids = std::mem::take(&mut nodes[t].children);
        js::v8_sort(&mut kids, by_time);
        nodes[t].children = kids;
    }

    let like_count = rows.iter().filter(|r| r.str("kind").as_deref() == Some("like")).count();
    let announce_count = rows.iter().filter(|r| r.str("kind").as_deref() == Some("announce")).count();
    let thread: Vec<Value> = tops.iter().map(|&t| node_json(&nodes, t, 0)).collect();
    let mut out = Map::new();
    out.insert("thread".into(), Value::Array(thread));
    out.insert("likeCount".into(), json!(like_count));
    out.insert("announceCount".into(), json!(announce_count));
    out.insert("total".into(), json!(nodes.len()));
    Ok(Value::Object(out))
}

/// Een knoop met zijn kinderen als JSON. Vanaf de bovenste reacties is het een
/// boom (elke knoop hangt op één plek), dus dit eindigt; de diepte is alleen
/// een vangnet.
fn node_json(nodes: &[Node], i: usize, depth: usize) -> Value {
    let n = &nodes[i];
    let mut o = n.fields.clone();
    let kids = if depth > nodes.len() { Vec::new() } else { n.children.iter().map(|&c| node_json(nodes, c, depth + 1)).collect() };
    o.insert("children".into(), Value::Array(kids));
    o.insert("participants".into(), Value::Array(n.participants.clone()));
    Value::Object(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vermeldingen_vooraan_eraf_zoals_node() {
        assert_eq!(
            strip_leading_mentions(r#"<p><span class="h-card"><a href="https://x/@kid">@kid</a></span> hoi</p>"#),
            r#"<p><span class="h-card"><a href="https://x/@kid">@kid</a></span> hoi</p>"#,
            "een span ervoor is geen link vooraan"
        );
        assert_eq!(strip_leading_mentions(r#"<p><a href="https://x/@kid" class="mention">@kid</a> hoi</p>"#), "<p>hoi</p>");
        assert_eq!(strip_leading_mentions("@alice@m.example @bob hoi"), "hoi");
        assert_eq!(strip_leading_mentions("@jöhn hoi"), "@jöhn hoi", "\\w is in JavaScript ASCII");
        assert_eq!(strip_leading_mentions("<P>@a\u{a0}x"), "<P>x");
    }

    #[test]
    fn media_van_een_reactie() {
        use rusqlite::types::Value as Sql;
        let raw = Sql::Text(r#"[{"url":"https://a/1.jpg","type":"image/jpeg","name":5},{"url":"ftp://x"},null,{"url":"HTTP://b/2.mp4","mediaType":"video/mp4","poster":"https://b/p.jpg"}]"#.into());
        assert_eq!(
            Value::Array(reply_media(&raw)),
            json!([
                { "url": "https://a/1.jpg", "mediaType": "image/jpeg", "name": "" },
                { "url": "HTTP://b/2.mp4", "mediaType": "video/mp4", "name": "", "poster": "https://b/p.jpg" },
            ])
        );
        assert!(reply_media(&Sql::Text("{kapot".into())).is_empty());
        assert!(reply_media(&Sql::Null).is_empty());
    }
}
