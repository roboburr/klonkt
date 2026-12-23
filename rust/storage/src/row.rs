//! Een databaserij zoals better-sqlite3 hem aan JavaScript gaf: een object met
//! een veld per kolom.
//!
//! De Node-code leest rijen als `site.title || site.slug` en `!!site.nsfw`, en
//! die regels hangen aan hoe JavaScript waarden ziet: `''`, `0` en `null` zijn
//! onwaar, en een getal in een tekstkolom is gewoon een getal. [`JsRow`] doet
//! hetzelfde, zodat zo'n regel letterlijk mee kan in plaats van per kolom een
//! type te raden.

use std::collections::HashMap;

use rusqlite::Row;
use rusqlite::types::Value;

#[derive(Clone, Debug, Default)]
pub struct JsRow(HashMap<String, Value>);

impl JsRow {
    /// Alle kolommen van een rij uit `SELECT *` of een andere query.
    pub fn from_row(row: &Row<'_>) -> rusqlite::Result<JsRow> {
        let stmt = row.as_ref();
        let mut map = HashMap::with_capacity(stmt.column_count());
        for (i, name) in stmt.column_names().into_iter().enumerate() {
            map.insert(name.to_owned(), row.get::<_, Value>(i)?);
        }
        Ok(JsRow(map))
    }

    /// De ruwe waarde; een kolom die er niet is, is `NULL` (in JavaScript
    /// `undefined`, wat voor elke regel hier hetzelfde uitpakt).
    pub fn value(&self, col: &str) -> &Value {
        self.0.get(col).unwrap_or(&Value::Null)
    }

    /// `String(row[col])` voor tekst en getallen; `None` voor `null`.
    pub fn str(&self, col: &str) -> Option<String> {
        match self.value(col) {
            Value::Text(t) => Some(t.clone()),
            Value::Integer(n) => Some(n.to_string()),
            Value::Real(f) => Some(crate::js::number_to_string(*f)),
            Value::Null | Value::Blob(_) => None,
        }
    }

    /// Geheel getal uit tekst of getal; `None` bij `null` of onleesbaar.
    pub fn int(&self, col: &str) -> Option<i64> {
        match self.value(col) {
            Value::Integer(n) => Some(*n),
            Value::Real(f) if f.is_finite() => Some(*f as i64),
            Value::Text(t) => t.trim().parse::<i64>().ok(),
            Value::Real(_) | Value::Null | Value::Blob(_) => None,
        }
    }

    /// `!!row[col]`.
    pub fn truthy(&self, col: &str) -> bool {
        sql_truthy(self.value(col))
    }

    /// De waarde als hij waar is, voor `row[col] || iets anders`.
    pub fn or(&self, col: &str) -> Option<String> {
        if self.truthy(col) { self.str(col) } else { None }
    }

    /// Of de rij het veld heeft (`row[col] !== undefined`).
    pub fn has(&self, col: &str) -> bool {
        self.0.contains_key(col)
    }

    /// Een veld zetten, zoals de route `site.primary_slug = ...` deed.
    pub fn set(&mut self, col: &str, value: Value) {
        self.0.insert(col.to_owned(), value);
    }

    /// Naar JSON-map (met getal/tekst zoals `sql_json`).
    pub fn to_map(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        for (k, v) in &self.0 {
            out.insert(k.clone(), sql_json(v));
        }
        out
    }
}

use serde_json::json;
use crate::js;

pub fn sql_truthy(v: &rusqlite::types::Value) -> bool {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => false,
        Sql::Integer(n) => *n != 0,
        Sql::Real(f) => *f != 0.0 && !f.is_nan(),
        Sql::Text(t) => !t.is_empty(),
        Sql::Blob(_) => true,
    }
}

/// Een databasewaarde als JSON, zoals better-sqlite3 hem aan JavaScript gaf.
pub fn sql_json(v: &rusqlite::types::Value) -> serde_json::Value {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => serde_json::Value::Null,
        Sql::Integer(n) => json!(n),
        Sql::Real(f) => js::json_number(*f),
        Sql::Text(t) => json!(t),
        // Een Buffer; komt in deze kolommen niet voor.
        Sql::Blob(_) => json!({}),
    }
}

/// Een rij als object, met de kolommen in de volgorde van de tabel (zoals
/// better-sqlite3 hem gaf).
pub fn row_object(row: &rusqlite::Row<'_>) -> rusqlite::Result<serde_json::Map<String, serde_json::Value>> {
    let mut out = serde_json::Map::new();
    let names: Vec<String> = row.as_ref().column_names().map(str::to_owned).collect();
    for (i, name) in names.into_iter().enumerate() {
        out.insert(name, sql_json(&row.get::<_, rusqlite::types::Value>(i)?));
    }
    Ok(out)
}
