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
    env.add_filter("encodeURIComponent", |v: Value| js::encode_uri_component(&js_string(&v)));
    env.add_filter("toUpperCase", |v: Value| js_string(&v).to_uppercase());
    env.add_filter("toLowerCase", |v: Value| js_string(&v).to_lowercase());
    env.add_filter("slice16", slice16);
    env.add_filter("charAt", char_at);
    env.add_filter("nonEmptyLines", non_empty_lines);
    env.add_filter("stringify", |v: Value| -> Result<String, Error> { Ok(json(v)?.as_str().unwrap_or_default().to_owned()) });
    env.add_filter("js_or", |a: Value, b: Value| if truthy(&a) { a } else { b });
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
