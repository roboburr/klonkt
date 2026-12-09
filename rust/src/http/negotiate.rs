//! `req.accepts(types)` uit Express: het npm-pakket `accepts` (1.3) met
//! `negotiator` (0.6) eronder. Welke van de aangeboden types past het best bij
//! de Accept-header?
//!
//! Letterlijk naar die twee pakketten, met hun eigenaardigheden: een type met
//! parameters (`text/html;level=1`) past alleen op een aangeboden type met
//! dezelfde parameters, en een q die geen getal is telt als niet gegeven.

use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;

struct Accepted {
    kind: String,
    subtype: String,
    params: Vec<(String, Option<String>)>,
    q: f64,
    index: usize,
}

/// `quoteCount(s)`.
fn quotes(s: &str) -> usize {
    s.matches('"').count()
}

/// Splitsen op een scheidingsteken, behalve binnen aanhalingstekens
/// (`splitMediaTypes`, `splitParameters`).
fn split_quoted(s: &str, sep: char) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for piece in s.split(sep) {
        match parts.last_mut() {
            Some(last) if quotes(last) % 2 == 1 => {
                last.push(sep);
                last.push_str(piece);
            }
            _ => parts.push(piece.to_owned()),
        }
    }
    parts
}

/// `parseFloat(s)`: het getal vooraan, of NaN.
fn parse_float(s: &str) -> f64 {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[+-]?(?:Infinity|[0-9]+\.?[0-9]*(?:[eE][+-]?[0-9]+)?|\.[0-9]+(?:[eE][+-]?[0-9]+)?)").unwrap()
    });
    let t = crate::js::trim(s);
    match RE.find(t) {
        Some(m) => match m.as_str().trim_start_matches(['+', '-']) {
            "Infinity" => if m.as_str().starts_with('-') { f64::NEG_INFINITY } else { f64::INFINITY },
            _ => m.as_str().parse().unwrap_or(f64::NAN),
        },
        None => f64::NAN,
    }
}

fn parse_media_type(s: &str, index: usize) -> Option<Accepted> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([^\s/;]+)/([^;\s]+)\s*(?:;(.*))?$").unwrap());
    let caps = RE.captures(s)?;
    let mut params = Vec::new();
    let mut q = 1.0;
    if let Some(rest) = caps.get(3).filter(|m| !m.as_str().is_empty()) {
        for p in split_quoted(rest.as_str(), ';') {
            let p = p.trim();
            let (key, val) = match p.find('=') {
                Some(i) => (p[..i].to_lowercase(), Some(p[i + 1..].to_owned())),
                None => (p.to_lowercase(), None),
            };
            let value = val.map(|v| {
                if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') { v[1..v.len() - 1].to_owned() } else { v }
            });
            if key == "q" {
                q = parse_float(value.as_deref().unwrap_or(""));
                break;
            }
            params.retain(|(k, _)| *k != key);
            params.push((key, value));
        }
    }
    Some(Accepted { kind: caps[1].to_owned(), subtype: caps[2].to_owned(), params, q, index })
}

/// JavaScripts `a || b` voor getallen: 0 en NaN zijn onwaar.
fn or(a: f64, b: f64) -> f64 {
    if a != 0.0 && !a.is_nan() { a } else { b }
}

#[derive(Clone, Copy)]
struct Priority {
    i: usize,
    o: f64,
    q: f64,
    s: f64,
}

/// `specify(type, spec, index)` voor een aangeboden type zonder parameters.
fn specify(mime: &str, spec: &Accepted, index: usize) -> Option<Priority> {
    let (kind, subtype) = mime.split_once('/')?;
    let mut s = 0.0;
    if spec.kind.eq_ignore_ascii_case(kind) {
        s += 4.0;
    } else if spec.kind != "*" {
        return None;
    }
    if spec.subtype.eq_ignore_ascii_case(subtype) {
        s += 2.0;
    } else if spec.subtype != "*" {
        return None;
    }
    if !spec.params.is_empty() {
        let all = spec.params.iter().all(|(_, v)| v.as_deref() == Some("*") || v.as_deref().unwrap_or("").is_empty());
        if !all {
            return None;
        }
        s += 1.0;
    }
    Some(Priority { i: index, o: spec.index as f64, q: spec.q, s })
}

/// `req.accepts(...types)`: de sleutel van het beste aangeboden type, of `None`
/// als geen enkel past. Zonder (of met een lege) Accept-header het eerste.
pub fn accepts<'a>(accept: Option<&str>, offered: &[(&'a str, &str)]) -> Option<&'a str> {
    let accept = accept.unwrap_or("");
    if accept.is_empty() {
        return offered.first().map(|(k, _)| *k);
    }
    let accepted: Vec<Accepted> =
        split_quoted(accept, ',').iter().enumerate().filter_map(|(i, s)| parse_media_type(s.trim(), i)).collect();
    let mut priorities: Vec<Priority> = offered
        .iter()
        .enumerate()
        .map(|(index, (_, mime))| {
            let mut best = Priority { i: index, o: -1.0, q: 0.0, s: 0.0 };
            for spec in &accepted {
                if let Some(p) = specify(mime, spec, index) {
                    if or(or(best.s - p.s, best.q - p.q), best.o - p.o) < 0.0 {
                        best = p;
                    }
                }
            }
            best
        })
        .filter(|p| p.q > 0.0)
        .collect();
    priorities.sort_by(|a, b| {
        let d = or(or(or(b.q - a.q, b.s - a.s), a.o - b.o), a.i as f64 - b.i as f64);
        d.partial_cmp(&0.0).unwrap_or(Ordering::Equal)
    });
    priorities.first().map(|p| offered[p.i].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT_HTML: &[(&str, &str)] = &[("text", "text/plain"), ("html", "text/html")];

    #[test]
    fn zoals_express_res_format_kiest() {
        let a = |h: Option<&str>| accepts(h, TEXT_HTML);
        assert_eq!(a(None), Some("text"), "zonder Accept het eerste");
        assert_eq!(a(Some("")), Some("text"));
        assert_eq!(a(Some("*/*")), Some("text"));
        assert_eq!(a(Some("text/html,application/xhtml+xml,*/*;q=0.8")), Some("html"));
        assert_eq!(a(Some("text/*")), Some("text"));
        assert_eq!(a(Some("application/json")), None);
        assert_eq!(a(Some("text/html;level=1")), None, "parameters moeten passen");
        assert_eq!(a(Some("text/plain;q=0.5, text/html")), Some("html"));
        assert_eq!(a(Some("text/html;q=0")), None);
        assert_eq!(a(Some("text/html;q=abc")), None, "NaN is geen kwaliteit");
        assert_eq!(a(Some("text/html;level=*")), Some("html"));
        assert_eq!(a(Some("text/html;q=0.5,text/plain;q=0.5")), Some("html"), "bij gelijke q wint de volgorde van de header");
        assert_eq!(a(Some("*/*;q=0.1,text/html;q=0.1")), Some("html"), "het specifiekere type");
    }
}
