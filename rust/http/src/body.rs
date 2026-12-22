//! `req.body` en `req.query` zoals Express ze gaf: `bodyParser.json()` en
//! `bodyParser.urlencoded({ extended: true })` met `limit: '10mb'`, en de
//! query-parser `qs`.

use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use serde_json::{Map, Value};

/// `limit: '10mb'`.
pub const LIMIT: usize = 10 * 1024 * 1024;

/// Een body: JSON, of een formulier. Een ander type, of geen body, is een
/// leeg object.
pub fn parse(headers: &HeaderMap, bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let ct = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let media = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if bytes.is_empty() {
        return Ok(Map::new());
    }
    match media.as_str() {
        "application/json" => {
            let text = String::from_utf8_lossy(bytes);
            // `strict`: alleen een object of een array.
            if !matches!(text.trim_start_matches([' ', '\t', '\n', '\r']).chars().next(), Some('{' | '[')) {
                return Err("SyntaxError: Unexpected token in JSON".into());
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(m)) => Ok(m),
                Ok(_) => Ok(Map::new()),
                Err(e) => Err(format!("SyntaxError: {e}")),
            }
        }
        "application/x-www-form-urlencoded" => Ok(qs(bytes)),
        _ => Ok(Map::new()),
    }
}

/// `qs.parse(s)`, voor wat Klonkt ervan gebruikt: een herhaalde sleutel wordt
/// een array, `a[]=` en `a[0]=` ook, en `a[naam]=` een object. Dieper nesten
/// (`a[b][c]`) en de limieten van qs (20 indexen, 1000 parameters) doen hier
/// niet mee.
pub fn qs(bytes: &[u8]) -> Map<String, Value> {
    let mut out: Map<String, Value> = Map::new();
    for (k, v) in url::form_urlencoded::parse(bytes) {
        let v = Value::from(v.into_owned());
        let bracket = k.find('[').filter(|&i| i > 0).and_then(|i| k[i..].find(']').map(|j| (i, &k[i + 1..i + j])));
        match bracket {
            Some((i, name)) if !name.is_empty() && name.parse::<u32>().map_or(true, |n| n > 20) => {
                let base = k[..i].to_owned();
                match out.get_mut(&base) {
                    Some(Value::Object(m)) => {
                        m.insert(name.to_owned(), v);
                    }
                    Some(Value::Array(a)) => a.push(v),
                    Some(prev) => *prev = Value::Array(vec![prev.clone(), v]),
                    None => {
                        let mut m = Map::new();
                        m.insert(name.to_owned(), v);
                        out.insert(base, Value::Object(m));
                    }
                }
            }
            Some((i, _)) => push(&mut out, k[..i].to_owned(), v, true),
            None => push(&mut out, k.into_owned(), v, false),
        }
    }
    out
}

fn push(out: &mut Map<String, Value>, key: String, v: Value, array: bool) {
    match out.get_mut(&key) {
        Some(Value::Array(a)) => a.push(v),
        Some(Value::Object(m)) => {
            let n = m.len().to_string();
            m.insert(n, v);
        }
        Some(prev) => *prev = Value::Array(vec![prev.clone(), v]),
        None if array => {
            out.insert(key, Value::Array(vec![v]));
        }
        None => {
            out.insert(key, v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn de_body_zoals_bodyparser_hem_gaf() {
        let form = |s: &str| {
            let mut h = HeaderMap::new();
            h.insert(CONTENT_TYPE, "application/x-www-form-urlencoded; charset=UTF-8".parse().unwrap());
            Value::Object(parse(&h, s.as_bytes()).unwrap())
        };
        assert_eq!(form("username=a+b&password=%21"), json!({ "username": "a b", "password": "!" }));
        assert_eq!(form("u=1&u=2&v[]=3&w[0]=4"), json!({ "u": ["1", "2"], "v": ["3"], "w": ["4"] }));
        assert_eq!(form("o[a]=1&o[b]=2&p%5Bx%5D=3"), json!({ "o": { "a": "1", "b": "2" }, "p": { "x": "3" } }));
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, "application/json".parse().unwrap());
        assert!(parse(&h, b"\"tekst\"").is_err(), "strict: alleen object of array");
        assert!(parse(&h, b"{kapot").is_err());
        assert_eq!(parse(&h, b"").unwrap(), Map::new());
        assert_eq!(parse(&HeaderMap::new(), b"username=a").unwrap(), Map::new(), "zonder type geen body");
    }
}
