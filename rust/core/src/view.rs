//! De templates: minijinja, met de regels van EJS waar de views van Node mee
//! geschreven zijn. Elke `src/views/<naam>.ejs` wordt `templates/<naam>.html`,
//! regel voor regel, zodat de uitvoer byte voor byte gelijk blijft.
//!
//! Wat EJS anders deed dan Jinja, en hier dus is nagebouwd:
//!
//! - `<%= x %>` escapet `& < > " '` als `&amp; &lt; &gt; &#34; &#39;`, en
//!   schrijft `undefined` en `null` als niets. In de templates: `{{ x }}`;
//! - `<%- x %>` schrijft zonder escapen, ook niets voor `undefined` en `null`.
//!   In de templates: `{{ x|raw }}`;
//! - een waarde wordt tekst zoals `String()` in JavaScript: `true`, `1` (niet
//!   `1.0`), een lijst met komma's, een object als `[object Object]`;
//! - de regelovergang aan het eind van een bestand blijft staan.
//!
//! Wat een template in Node met JavaScript uitrekende, heet hier een filter of
//! functie met de naam uit Node (`encodeURIComponent`, `JSON.stringify` als
//! `json`); wat te ingewikkeld is voor een template, rekent de route of de
//! shell (`render.rs`) vooraf uit.
//!
//! Een variabele die een template zelf zet (`{% set %}`) ziet een ingesloten
//! template ook. In EJS niet: daar was een `const` in de shell lokaal. Zulke
//! variabelen krijgen daarom een eigen naam (`shell_…`), zodat ze niets van
//! de pagina overschrijven.

use std::path::Path;

use minijinja::value::{Kwargs, Serde, ValueKind};
use minijinja::{Environment, Error, ErrorKind, Output, State, UndefinedBehavior, Value};

use crate::js;

/// De omgeving voor de templates in `dir`. Met `reload` ziet een render een
/// gewijzigd bestand meteen (ontwikkeling); anders wordt elk template één keer
/// gelezen.
pub fn environment(dir: &Path, reload: bool) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_loader(minijinja::path_loader(dir));
    env.set_auto_reload(reload);
    env.set_undefined_behavior(UndefinedBehavior::Lenient);
    env.set_syntax(
        minijinja::syntax::SyntaxConfig::builder()
            .keep_trailing_newline(true)
            .build()
            .expect("de standaardsyntax"),
    );
    env.set_formatter(ejs_formatter);
    env.add_filter("raw", raw);
    env.add_filter("attr", attr);
    env.add_filter("json", json);
    env.add_filter("encodeURIComponent", |v: Value| js::encode_uri_component(&js_string_strict(&v)));
    env.add_filter("toUpperCase", |v: Value| js_string(&v).to_uppercase());
    env.add_filter("toLowerCase", |v: Value| js_string(&v).to_lowercase());
    env.add_filter("slice16", slice16);
    env.add_filter("slice_from", |v: Value, n: usize| -> String {
        let s = js_string(&v);
        let head = js::slice_utf16(&s, n).len();
        s[head..].to_owned()
    });
    env.add_filter("charAt", char_at);
    env.add_filter("nonEmptyLines", non_empty_lines);
    env.add_filter("stringify", |v: Value| -> Result<String, Error> { Ok(json(v)?.as_str().unwrap_or_default().to_owned()) });
    env.add_filter("js_or", |a: Value, b: Value| if truthy(&a) { a } else { b });
    env.add_filter("js_string", |v: Value| js_string(&v));
    env.add_filter("profile_links", profile_links);
    env.add_filter("link_href", link_href);
    env.add_filter("link_val", link_val);
    env.add_filter("ward_link_href", ward_link_href);
    env.add_filter("known_platforms", known_platforms);
    env.add_filter("since_date", since_date);
    env.add_filter("ddmmyyyy", |v: Value| crate::cards::ddmmyyyy(&to_json(&v)));
    env.add_filter("toFixed", to_fixed);
    // `Math.ceil(n)`, als getal zoals JS het schrijft.
    env.add_filter("ceil", |v: f64| {
        let c = v.ceil();
        if c.fract() == 0.0 && c.abs() < 9.007_199_254_740_992e15 { Value::from(c as i64) } else { Value::from(c) }
    });
    env.add_filter("toLocaleString", |v: Value| to_locale_string(&to_json(&v)));
    env.add_filter("urlHost", |v: Value| {
        url::Url::parse(&js_string(&v)).ok().map(|u| crate::http::request::url_host(&u)).unwrap_or_default()
    });
    env.add_filter("strip_proto", |v: Value| -> String {
        let s = js_string(&v);
        if s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://") {
            s[8..].to_owned()
        } else if s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://") {
            s[7..].to_owned()
        } else {
            s
        }
    });
    env.add_filter("from_json", |v: Value| -> Value {
        serde_json::from_str::<serde_json::Value>(&js_string(&v))
            .map(value)
            .unwrap_or_else(|_| Value::from(std::collections::BTreeMap::<String, Value>::new()))
    });
    env.add_filter("push_saved_map", |v: Value| -> Value {
        let mut out = serde_json::Map::new();
        if let Ok(items) = v.try_iter() {
            for s in items {
                let ep = s.get_attr("endpoint").map(|x| js_string(&x)).unwrap_or_default();
                let raw = s.get_attr("alert_types").map(|x| js_string(&x)).unwrap_or_default();
                let parsed = serde_json::from_str::<serde_json::Value>(&raw).unwrap_or_else(|_| serde_json::json!({}));
                out.insert(ep, parsed);
            }
        }
        value(serde_json::Value::Object(out))
    });
    // asset('/assets/...') en assetImports(): de URL met de hash van de inhoud
    // (assets.rs, services/AssetUrl.js in Node).
    env.add_function("asset", |url: Value| crate::assets::asset_url(&js_string(&url)));
    env.add_function("assetImports", || value(serde_json::Value::Object(crate::assets::module_imports())));
    env.add_function("toLocaleMiB", |bytes: Value, lang: Value| -> String {
        let b = f64::try_from(bytes).unwrap_or(0.0);
        format_mib_locale(b, &js_string(&lang))
    });
    env.add_function("mb", |bytes: Value| -> String {
        let n = f64::try_from(bytes).unwrap_or(0.0);
        if n < 1024.0 * 1024.0 {
            format!("{} kB", ((n / 1024.0).round() as i64).max(1))
        } else {
            format!("{} MB", js_to_fixed(n / (1024.0 * 1024.0), 1))
        }
    });
    env.add_function("isFuture", |v: Value| -> bool {
        let s = js_string(&v).replace(' ', "T");
        js::date_parse(&s).map(|ts| ts > jiff::Timestamp::now()).unwrap_or(false)
    });
    env.add_function("actUrl", |base: Value, tab: Value, q: Value, offset: Value, partial: Value| -> String {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        let t = js_string(&tab);
        let qs_q = js_string(&q);
        let off = i64::try_from(offset).unwrap_or(0);
        if !t.is_empty() && t != "all" {
            ser.append_pair("tab", &t);
        }
        if !qs_q.is_empty() {
            ser.append_pair("q", &qs_q);
        }
        if off > 0 {
            ser.append_pair("offset", &off.to_string());
        }
        let mut u = format!("{}/boosts", js_string(&base));
        let qs = ser.finish();
        if !qs.is_empty() {
            u.push('?');
            u.push_str(&qs);
        }
        if truthy(&partial) {
            u.push_str(if u.contains('?') { "&partial=1" } else { "?partial=1" });
        }
        u
    });
    env.add_function("actDayKey", |iso: Value| -> String {
        let s = js_string(&iso);
        if s.is_empty() {
            return String::new();
        }
        js::date_parse(&s).and_then(js::iso).map(|i| i.chars().take(10).collect()).unwrap_or_default()
    });
    env.add_function("actDayLabel", |iso: Value, lang: Value| -> String {
        let s = js_string(&iso);
        let Some(ts) = js::date_parse(&s) else { return String::new() };
        let k: String = js::iso(ts).map(|i| i.chars().take(10).collect()).unwrap_or_default();
        let now = jiff::Timestamp::now();
        let today: String = js::iso(now).map(|i| i.chars().take(10).collect()).unwrap_or_default();
        let yest: String = jiff::Timestamp::from_millisecond(now.as_millisecond() - 86_400_000)
            .ok()
            .and_then(js::iso)
            .map(|i| i.chars().take(10).collect())
            .unwrap_or_default();
        let l = match js_string(&lang).as_str() {
            "en" => "en",
            "de" => "de",
            _ => "nl",
        };
        if k == today {
            return crate::i18n::t(l, "act.today", &[]);
        }
        if k == yest {
            return crate::i18n::t(l, "act.yesterday", &[]);
        }
        let d = ts.to_zoned(jiff::tz::TimeZone::system());
        let m = match (l, d.month()) {
            ("en", 1) => "Jan", ("en", 2) => "Feb", ("en", 3) => "Mar", ("en", 4) => "Apr", ("en", 5) => "May", ("en", 6) => "Jun",
            ("en", 7) => "Jul", ("en", 8) => "Aug", ("en", 9) => "Sep", ("en", 10) => "Oct", ("en", 11) => "Nov", ("en", 12) => "Dec",
            ("de", 1) => "Jan.", ("de", 2) => "Feb.", ("de", 3) => "März", ("de", 4) => "Apr.", ("de", 5) => "Mai", ("de", 6) => "Juni",
            ("de", 7) => "Juli", ("de", 8) => "Aug.", ("de", 9) => "Sept.", ("de", 10) => "Okt.", ("de", 11) => "Nov.", ("de", 12) => "Dez.",
            (_, 1) => "jan", (_, 2) => "feb", (_, 3) => "mrt", (_, 4) => "apr", (_, 5) => "mei", (_, 6) => "jun",
            (_, 7) => "jul", (_, 8) => "aug", (_, 9) => "sep", (_, 10) => "okt", (_, 11) => "nov", _ => "dec",
        };
        match l {
            "de" => format!("{}. {m} {}", d.day(), d.year()),
            _ => format!("{} {m} {}", d.day(), d.year()),
        }
    });
    env.add_function("actTimeShort", |iso: Value| -> String {
        let s = js_string(&iso);
        let Some(ts) = js::date_parse(&s) else { return String::new() };
        let d = ts.to_zoned(jiff::tz::TimeZone::system());
        format!("{:02}:{:02}", d.hour(), d.minute())
    });
    env.add_function("tsMs", |iso: Value| -> f64 {
        let s = js_string(&iso);
        if s.is_empty() {
            return 0.0;
        }
        js::db_date_parse(&s).map_or(0.0, |t| t.as_millisecond() as f64)
    });
    env.add_function("lastIndexOf", |s: Value, needle: Value| -> i64 {
        let hs = js_string(&s);
        let nd = js_string(&needle);
        hs.rfind(&nd).map(|byte_idx| hs[..byte_idx].encode_utf16().count() as i64).unwrap_or(-1)
    });
    env.add_function("sliceBefore", |s: Value, n: i64| -> String {
        if n <= 0 {
            return String::new();
        }
        js::slice_utf16(&js_string(&s), n as usize).to_owned()
    });
    env.add_function("sliceFrom", |s: Value, n: i64| -> String {
        let hs = js_string(&s);
        if n <= 0 {
            return hs;
        }
        let head = js::slice_utf16(&hs, n as usize).len();
        hs[head..].to_owned()
    });
    env.add_function("connectDisplay", |person: Value| -> Value {
        let actor_uri = person.get_attr("actor_uri").map(|v| js_string(&v)).unwrap_or_default();
        let handle_raw = person.get_attr("handle").map(|v| js_string(&v)).unwrap_or_default();
        let handle = if !handle_raw.is_empty() {
            handle_raw
        } else {
            crate::ap::actor::derive_handle(&actor_uri)
        };
        let name_raw = person.get_attr("name").map(|v| js_string(&v)).unwrap_or_default();
        let display = if !name_raw.is_empty() {
            name_raw
        } else if !handle.is_empty() {
            handle.clone()
        } else {
            actor_uri.clone()
        };
        let initial = display
            .strip_prefix('@')
            .unwrap_or(&display)
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default();
        let url_raw = person.get_attr("url").map(|v| js_string(&v)).unwrap_or_default();
        let profile_src = if !url_raw.is_empty() { url_raw } else { actor_uri };
        let profile_url = crate::ap::timeline::safe_url_str(&profile_src).unwrap_or_default();
        value(serde_json::json!({
            "handle": handle,
            "display": display,
            "initial": initial,
            "profileUrl": profile_url,
        }))
    });
    env.add_function("papViewUrl", |view: Value, account: Value, status: Value, category: Value, before: Value| -> String {
        let v = js_string(&view);
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        if truthy(&account) {
            ser.append_pair("account", &js_string(&account));
        }
        if v == "reports" && truthy(&status) {
            ser.append_pair("status", &js_string(&status));
        }
        if v == "audit" && truthy(&category) {
            ser.append_pair("category", &js_string(&category));
        }
        if truthy(&before) {
            ser.append_pair("before", &js_string(&before));
        }
        let qs = ser.finish();
        if qs.is_empty() { format!("/admin/{v}") } else { format!("/admin/{v}?{qs}") }
    });
    env.add_filter("split_ws", |v: Value| -> Vec<String> {
        js_string(&v).split(js::is_js_whitespace).filter(|s| !s.is_empty()).map(str::to_owned).collect()
    });
    env.add_filter("String", |v: Value| js_string_strict(&v));
    // `jsonScript` (services/JsonScript.js): JSON dat binnen een <script> veilig
    // is. `<` als \u003c, U+2028 en U+2029 ontsnapt, en niets wordt `null`.
    env.add_filter("json_script", |v: Value| -> Result<Value, Error> {
        let v = if v.is_undefined() || v.is_none() { Value::from(()) } else { v };
        let text = if v.is_none() { "null".to_owned() } else { json(v)?.as_str().unwrap_or_default().to_owned() };
        Ok(Value::from_safe_string(
            text.replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029"),
        ))
    });
    env.add_function("emojiHtml", |html: Value, tags: Value| {
        Value::from_safe_string(crate::note_render::emoji_html(&to_json(&html), &to_json(&tags)))
    });
    env.add_function("emojiName", |text: Value, tags: Value| {
        Value::from_safe_string(crate::note_render::emoji_name(&to_json(&text), &to_json(&tags)))
    });
    env.add_function("noteContentHtml", |html: Value, tags: Value, embed_url: Option<Value>| {
        let eu = embed_url.as_ref().map(to_json);
        Value::from_safe_string(crate::note_render::note_content_html(&to_json(&html), &to_json(&tags), eu.as_ref()))
    });
    env.add_function("noteQuote", |json: Value| {
        crate::note_render::parse_quote(&to_json(&json)).map_or(Value::from(()), |q| value(&q))
    });
    env.add_function("noteCard", |quote_json: Value, embed_json: Value, suppress: Value| {
        crate::note_render::note_card(&to_json(&quote_json), &to_json(&embed_json), truthy(&suppress))
            .map_or(Value::from(()), |q| value(&q))
    });
    env.add_filter("media_parts", media_parts);
    env.add_function("post_card", |post: Value, base: Value, locked: Value| {
        value(crate::cards::post_card(&to_json(&post), &js_string(&base), &js_string(&locked)))
    });
    env.add_function("post_tile", |post: Value, base: Value, locked: Value| {
        value(crate::cards::post_tile(&to_json(&post), &js_string(&base), &js_string(&locked)))
    });
    env.add_test("truthy", |v: Value| truthy(&v));
    env.add_function("startsWith", |s: Value, prefix: Value| js_string(&s).starts_with(&js_string(&prefix)));
    env.add_function("includes", |s: Value, part: Value| js_string(&s).contains(&js_string(&part)));
    env.add_function("test", regex_test);
    // `new Date().getFullYear()`: het jaar in de tijdzone van de server.
    env.add_function("currentYear", || jiff::Zoned::now().year());
    env
}

/// `/patroon/.test(s)`. De patronen staan in de templates zelf en zijn
/// eenvoudig genoeg om in beide regex-dialecten hetzelfde te betekenen.
fn regex_test(pattern: String, s: Value) -> Result<bool, Error> {
    let re = regex::Regex::new(&pattern).map_err(|e| Error::new(ErrorKind::InvalidOperation, e.to_string()))?;
    Ok(re.is_match(&js_string(&s)))
}

/// `JSON.parse(site.profile_links) || []` uit de profielkop: de lijst met
/// links, of een lege.
///
/// BEWUST ANDERS DAN NODE: een waarde die geen lijst is (een object, een getal,
/// tekst) liet de kop daar gooien bij `forEach`, en dan de hele pagina. Hier is
/// het een lege lijst; een regel in de lijst die geen object is, slaat de
/// template over.
fn profile_links(v: Value) -> Value {
    let parsed = match v.as_str() {
        Some(s) => serde_json::from_str::<serde_json::Value>(s).ok(),
        None => None,
    };
    match parsed {
        Some(list @ serde_json::Value::Array(_)) => value(list),
        _ => Value::from(Vec::<Value>::new()),
    }
}

/// `_linkHref(platform, url)` uit de profielkop (`linkHref` in
/// PlatformIcons.js): `mailto:` en `tel:` ervoor waar dat moet.
fn link_href(url: Value, platform: Value) -> String {
    let u = js::trim(&js_string(&url)).to_owned();
    let p = platform.as_str();
    if p == Some("email") && !u.is_empty() && !u.starts_with("mailto:") {
        return format!("mailto:{u}");
    }
    if p == Some("phone") && !u.is_empty() && !u.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("tel:")) {
        return format!("tel:{}", u.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>());
    }
    u
}

/// `_href(platform, url)` van het wardprofiel: als `link_href`, maar ook een
/// lege link krijgt `mailto:` of `tel:` ervoor.
fn ward_link_href(url: Value, platform: Value) -> String {
    let u = js::trim(&js_string(&url)).to_owned();
    match platform.as_str() {
        Some("email") if !u.starts_with("mailto:") => format!("mailto:{u}"),
        Some("phone") if !u.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("tel:")) => {
            format!("tel:{}", u.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>())
        }
        _ => u,
    }
}

/// `links.filter(l => l && catalog[l.platform])`: de links met een platform
/// dat we kennen.
fn known_platforms(list: Value, catalog: Value) -> Result<Value, Error> {
    let mut out = Vec::new();
    if let Ok(items) = list.try_iter() {
        for l in items {
            if !truthy(&l) {
                continue;
            }
            let key = js_string(&l.get_attr("platform").unwrap_or_default());
            if truthy(&catalog.get_attr(&key).unwrap_or_default()) {
                out.push(l);
            }
        }
    }
    Ok(Value::from(out))
}

/// `_linkVal(url)`: de link zoals hij leest, zonder `mailto:`, `tel:`,
/// `http(s)://` en een slash aan het eind.
fn link_val(url: Value) -> String {
    let u = js_string(&url);
    let lower = u.to_ascii_lowercase();
    let cut = ["mailto:", "tel:", "http://", "https://"].iter().find(|p| lower.starts_with(**p)).map_or(0, |p| p.len());
    let rest = &u[cut..];
    rest.strip_suffix('/').unwrap_or(rest).to_owned()
}

/// Het "lid sinds" van de profielkop (zie `dates::short_date`).
fn since_date(v: Value) -> String {
    match v.kind() {
        ValueKind::String => crate::dates::short_date(v.as_str().unwrap_or_default()),
        ValueKind::Number => match f64::try_from(v).ok().and_then(js::epoch_ms) {
            Some(ts) => crate::dates::short_date(&ts.to_string()),
            None => "Invalid Date".into(),
        },
        _ => String::new(),
    }
}

/// Splitst `media_json` (of een `q.media`-lijst) in `imgs`, `vids` en `auds`,
/// met bescherming tegen niet-lijsten uit `note-body.ejs`.
fn media_parts(v: Value) -> Value {
    let raw = to_json(&v);
    let parsed = match &raw {
        serde_json::Value::String(s) => serde_json::from_str::<serde_json::Value>(s).unwrap_or(serde_json::Value::Null),
        _ => raw,
    };
    let mut imgs = Vec::new();
    let mut vids = Vec::new();
    let mut auds = Vec::new();
    if let serde_json::Value::Array(items) = parsed {
        for item in items {
            let Some(url) = item.get("url").filter(|u| crate::ap::is_truthy(u)) else { continue };
            let _ = url;
            let ty = item.get("type").filter(|t| crate::ap::is_truthy(t)).map(js::to_js_string).unwrap_or_default();
            if ty.is_empty() || ty.starts_with("image/") {
                imgs.push(item);
            } else if ty.starts_with("video/") {
                vids.push(item);
            } else if ty.starts_with("audio/") {
                auds.push(item);
            }
        }
    }
    value(&serde_json::json!({ "imgs": imgs, "vids": vids, "auds": auds }))
}

/// Een contextwaarde terug als serde-waarde.
fn to_json(v: &Value) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

/// `n.toFixed(d)`: afgerond op de exacte waarde, en bij precies de helft
/// naar boven (in grootte), zoals de spec het wil. Rust rondt een exacte helft
/// naar even af, dus het afronden gebeurt hier zelf, op de volledige decimale
/// uitschrijving van het getal.
fn to_fixed(v: Value, digits: usize) -> String {
    let n = f64::try_from(v).unwrap_or(f64::NAN);
    js_to_fixed(n, digits)
}

pub fn js_to_fixed(n: f64, digits: usize) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.abs() >= 1e21 || n.is_infinite() {
        return js::number_to_string(n);
    }
    let neg = n < 0.0;
    // Een f64 heeft een eindige decimale vorm van hooguit 1074 cijfers achter
    // de komma; 1100 is dus exact.
    let exact = format!("{:.1100}", n.abs());
    let (int, frac) = exact.split_once('.').unwrap_or((&exact, ""));
    let mut ds: Vec<u8> = int.bytes().chain(frac.bytes().take(digits)).map(|b| b - b'0').collect();
    let round_up = frac.as_bytes().get(digits).is_some_and(|&b| b >= b'5');
    if round_up {
        let mut i = ds.len();
        loop {
            if i == 0 {
                ds.insert(0, 1);
                break;
            }
            i -= 1;
            if ds[i] == 9 {
                ds[i] = 0;
            } else {
                ds[i] += 1;
                break;
            }
        }
    }
    let int_len = ds.len() - digits;
    let mut out = String::new();
    let all_zero = ds.iter().all(|&d| d == 0);
    if neg && !all_zero {
        out.push('-');
    }
    out.extend(ds[..int_len].iter().map(|d| char::from(b'0' + d)));
    if digits > 0 {
        out.push('.');
        out.extend(ds[int_len..].iter().map(|d| char::from(b'0' + d)));
    }
    out
}

/// `new Date(v).toLocaleString()` in de standaardtaal van Node (`en-US`) en de
/// tijdzone van de server: `1/1/2099, 1:00:00 AM`.
fn to_locale_string(v: &serde_json::Value) -> String {
    let ts = match v {
        serde_json::Value::Number(n) => n.as_f64().and_then(js::epoch_ms),
        serde_json::Value::String(s) => js::date_parse(s),
        serde_json::Value::Null => js::epoch_ms(0.0),
        serde_json::Value::Bool(b) => js::epoch_ms(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    let Some(ts) = ts else { return "Invalid Date".into() };
    let d = ts.to_zoned(jiff::tz::TimeZone::system());
    let (h, ampm) = match d.hour() {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{}/{}/{}, {}:{:02}:{:02} {}", d.month(), d.day(), d.year(), h, d.minute(), d.second(), ampm)
}

/// `(bytes / (1024 * 1024)).toLocaleString(lang, { maximumFractionDigits: 2 })`.
fn format_mib_locale(bytes: f64, lang: &str) -> String {
    let mb = if bytes.is_finite() { bytes / (1024.0 * 1024.0) } else { 0.0 };
    let rounded = (mb * 100.0).round() / 100.0;
    let formatted = format!("{rounded:.2}");
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, ""));
    let frac = frac_part.trim_end_matches('0');
    let en = lang.starts_with("en");
    let thou = if en { ',' } else { '.' };
    let dec = if en { '.' } else { ',' };
    let mut grouped = String::new();
    let digits: Vec<char> = int_part.chars().collect();
    for (i, ch) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(thou);
        }
        grouped.push(*ch);
    }
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}{dec}{frac}")
    }
}

/// `s.charAt(i)`: één UTF-16-eenheid. Een halve surrogaat schrijft Node als
/// U+FFFD.
fn char_at(v: Value, i: usize) -> String {
    let units: Vec<u16> = js_string(&v).encode_utf16().collect();
    units.get(i).map(|u| String::from_utf16_lossy(&[*u])).unwrap_or_default()
}

/// `s.split(/\r?\n/).map(line => line.trim()).filter(Boolean)`.
fn non_empty_lines(v: Value) -> Vec<String> {
    js_string(&v).split('\n').map(|l| js::trim(l.strip_suffix('\r').unwrap_or(l)).to_owned()).filter(|l| !l.is_empty()).collect()
}

/// `String(v)` zoals JavaScript het schrijft. `undefined` en `null` worden
/// niets: zo schreef EJS ze, in beide uitvoertags.
pub fn js_string(v: &Value) -> String {
    match v.kind() {
        ValueKind::Undefined | ValueKind::None => String::new(),
        ValueKind::Bool => if v.is_true() { "true" } else { "false" }.to_owned(),
        ValueKind::Number => match i64::try_from(v.clone()) {
            Ok(i) => i.to_string(),
            Err(_) => f64::try_from(v.clone()).map(js::number_to_string).unwrap_or_default(),
        },
        ValueKind::String => v.as_str().unwrap_or_default().to_owned(),
        ValueKind::Seq | ValueKind::Iterable => v
            .try_iter()
            .map(|items| items.map(|x| js_string(&x)).collect::<Vec<_>>().join(","))
            .unwrap_or_default(),
        ValueKind::Map | ValueKind::Plain | ValueKind::Bytes | ValueKind::Invalid => "[object Object]".to_owned(),
        _ => v.to_string(),
    }
}

/// Of een waarde waar is in JavaScript. Anders dan in Jinja is een lege lijst
/// of een leeg object waar; `NaN` is onwaar.
pub fn truthy(v: &Value) -> bool {
    match v.kind() {
        ValueKind::Seq | ValueKind::Map | ValueKind::Iterable | ValueKind::Plain => true,
        ValueKind::Number => f64::try_from(v.clone()).map(|n| n != 0.0 && !n.is_nan()).unwrap_or(v.is_true()),
        _ => v.is_true(),
    }
}

/// `escapeXML` uit EJS.
pub fn ejs_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// `String(v)` zoals JavaScript het schrijft, ook voor `undefined` en `null`
/// (anders dan in een uitvoertag van EJS).
fn js_string_strict(v: &Value) -> String {
    match v.kind() {
        ValueKind::Undefined => "undefined".into(),
        ValueKind::None => "null".into(),
        _ => js_string(v),
    }
}

/// `{{ x }}` is `<%= x %>`: escapen, behalve wat al veilig is (`|raw`).
fn ejs_formatter(out: &mut Output, _state: &mut State, value: &Value) -> Result<(), Error> {
    let text = js_string(value);
    let written = if value.is_safe() { out.write_str(&text) } else { out.write_str(&ejs_escape(&text)) };
    written.map_err(|_| Error::new(ErrorKind::WriteFailure, "schrijven mislukt"))
}

/// `<%- x %>`.
fn raw(v: Value) -> Value {
    if v.is_safe() { v } else { Value::from_safe_string(js_string(&v)) }
}

/// `_e(s)` uit de shell: escapen voor een attribuut tussen dubbele quotes,
/// zonder de apostrof (die laten link-previews letterlijk zien). Wordt rauw
/// geschreven, net als in Node (`<%- _e(x) %>`).
fn attr(v: Value) -> Value {
    let s = js_string(&v)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    Value::from_safe_string(s)
}

/// `JSON.stringify(x)`, rauw geschreven. `undefined` geeft niets.
fn json(v: Value) -> Result<Value, Error> {
    if v.is_undefined() {
        return Ok(Value::from_safe_string(String::new()));
    }
    let data = serde_json::to_value(&v).map_err(|e| Error::new(ErrorKind::InvalidOperation, e.to_string()))?;
    Ok(Value::from_safe_string(js::stringify(&data)))
}

/// `s.slice(0, n)`, in UTF-16-eenheden zoals JavaScript telt.
fn slice16(v: Value, n: usize) -> String {
    js::slice_utf16(&js_string(&v), n).to_owned()
}

/// Een functie voor in de context: `t('sleutel', { naam: waarde })` in de taal
/// van dit verzoek.
pub fn translator(lang: &'static str) -> Value {
    Value::from_function(move |key: Value, vars: Option<Value>, _kw: Kwargs| -> Result<String, Error> {
        let mut pairs = Vec::new();
        if let Some(vars) = vars.filter(|v| v.kind() == ValueKind::Map) {
            for k in vars.try_iter()? {
                let v = vars.get_item(&k)?;
                // `s.replace(re, vars[k])`: de vervanging is `String(v)`.
                pairs.push((js_string(&k), js_string_strict(&v)));
            }
        }
        Ok(crate::i18n::t(lang, &js_string(&key), &pairs))
    })
}

/// Een serde-waarde als contextwaarde.
pub fn value<T: serde::Serialize>(v: T) -> Value {
    Value::from(Serde(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(src: &str, ctx: serde_json::Value) -> String {
        let mut env = environment(Path::new("/nergens"), false);
        env.add_template_owned("t.html", src.to_owned()).unwrap();
        env.get_template("t.html").unwrap().render(value(ctx)).unwrap()
    }

    #[test]
    fn uitvoer_zoals_ejs() {
        let ctx = json!({ "s": "<a href=\"x\">Jason's & co</a>", "n": null, "i": 3, "f": 1.0, "g": 0.5,
            "b": true, "l": [1, null, "x"], "o": { "a": 1 } });
        assert_eq!(
            render("{{ s }}|{{ s|raw }}|{{ s|attr }}|{{ n }}|{{ nergens }}|{{ n|raw }}", ctx.clone()),
            "&lt;a href=&#34;x&#34;&gt;Jason&#39;s &amp; co&lt;/a&gt;|<a href=\"x\">Jason's & co</a>|&lt;a href=&quot;x&quot;&gt;Jason's &amp; co&lt;/a&gt;|||"
        );
        assert_eq!(render("{{ i }} {{ f }} {{ g }} {{ b }} {{ l }} {{ o }}", ctx.clone()), "3 1 0.5 true 1,,x [object Object]");
        assert_eq!(render("{{ o|json }} {{ s|json }}", ctx), r#"{"a":1} "<a href=\"x\">Jason's & co</a>""#);
    }

    #[test]
    fn de_laatste_regel_blijft_en_een_lege_lijst_is_waar() {
        assert_eq!(render("a\n{% if l is truthy %}ja{% endif %}\n", json!({ "l": [] })), "a\nja\n");
        assert_eq!(render("{{ (x|js_or('b')) }}", json!({ "x": 0 })), "b");
    }

    #[test]
    fn de_kleine_hulpjes_uit_javascript() {
        assert_eq!(render("{{ n|charAt(0)|toUpperCase }}", json!({ "n": "émile" })), "É");
        assert_eq!(render("{{ n|charAt(0) }}", json!({ "n": "🎵x" })), "\u{fffd}");
        assert_eq!(render("{% for r in s|nonEmptyLines %}[{{ r }}]{% endfor %}", json!({ "s": " a \r\n\n b" })), "[a][b]");
        assert_eq!(render("{{ test('^/posts/[^/]+/edit$', p) }}", json!({ "p": "/posts/x/edit" })), "true");
        assert_eq!(render("{{ {'a': '<'}|stringify }}", json!({})), "{&#34;a&#34;:&#34;&lt;&#34;}");
    }

    #[test]
    fn t_vertaalt_in_de_taal_van_het_verzoek() {
        let mut env = environment(Path::new("/nergens"), false);
        env.add_template("t.html", "{{ t('nav.login') }} {{ t('bestaat.niet', {'n': 2}) }}").unwrap();
        let ctx = minijinja::context! { t => translator("en") };
        assert_eq!(env.get_template("t.html").unwrap().render(ctx).unwrap(), "Log in bestaat.niet");
    }
}

#[cfg(test)]
mod include_tests {
    use super::*;

    #[test]
    fn een_include_ziet_de_context_en_wat_with_meegeeft() {
        let mut env = environment(Path::new("/nergens"), false);
        env.add_template("p.html", "[{{ a }}|{{ b }}|{{ shell_x }}]\n").unwrap();
        env.add_template("t.html", "{% set shell_x = 'x' %}{% include 'p.html' %}{% with b = 2 %}{% include 'p.html' %}{% endwith %}").unwrap();
        let out = env.get_template("t.html").unwrap().render(minijinja::context! { a => 1 }).unwrap();
        // Ook `shell_x`: wat een template zet, ziet een include. Zie de moduledoc.
        assert_eq!(out, "[1||x]\n[1|2|x]\n");
    }
}
