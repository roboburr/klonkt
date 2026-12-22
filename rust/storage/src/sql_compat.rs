//! Conversies van SQLite-waarden met de bestaande JavaScript-semantiek.

use klonkt_foundation::js::{iso, db_date_parse, epoch_ms, to_number};

/// `new Date(v).toISOString()` voor een databasewaarde: tekst wordt gelezen,
/// zonder zone als UTC (zie [`db_date_parse`]), een getal is milliseconden.
pub fn sql_date_iso(v: &rusqlite::types::Value) -> Option<String> {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Text(t) => iso(db_date_parse(t)?),
        Sql::Integer(n) => iso(epoch_ms(*n as f64)?),
        Sql::Real(f) => iso(epoch_ms(*f)?),
        _ => None,
    }
}


/// `Number(v)` voor een databasewaarde.
pub fn sql_to_number(v: &rusqlite::types::Value) -> f64 {
    use rusqlite::types::Value as Sql;
    match v {
        Sql::Null => 0.0,
        Sql::Integer(n) => *n as f64,
        Sql::Real(f) => *f,
        Sql::Text(t) => to_number(t),
        Sql::Blob(_) => f64::NAN,
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn een_databasetijd_zonder_zone_is_utc() {
        use rusqlite::types::Value as Sql;
        for s in ["2026-03-01 10:00:00", "2026-03-01T10:00:00", "2026-03-01T10:00:00Z"] {
            assert_eq!(sql_date_iso(&Sql::Text(s.into())).as_deref(), Some("2026-03-01T10:00:00.000Z"), "{s}");
        }
        assert_eq!(sql_date_iso(&Sql::Text("2026-03-01T10:00:00+02:00".into())).as_deref(), Some("2026-03-01T08:00:00.000Z"));
    }
}
