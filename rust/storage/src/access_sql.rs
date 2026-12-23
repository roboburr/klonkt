//! De gedeelde SQL-regels voor wie een post mag zien (`PostAccessService.js`).
//!
//! Ze wonen hier en niet in `core::access`, omdat ook de outbox (`ap-model`)
//! en het herzenden van vastgezette posts (`federation`) ze nodig hebben, en
//! die crates hangen niet van `core` af. `core::access` geeft ze door.

/// `openbaarSql(a)`: alleen wat iedereen mag lezen. Voor de lijsten die uit
/// de inhoud putten (zoeken, de tagpagina, de outbox voor een vreemde): daar
/// is meedoen al prijsgeven.
pub fn openbaar_sql(a: &str) -> String {
    format!("({a}fan_only IS NULL OR {a}fan_only = 0) AND COALESCE({a}ap_visibility, '') NOT IN ('friends', 'direct')")
}

/// `nietDirectSql(a)`: geen post voor alleen de mensen erin.
pub fn niet_direct_sql(a: &str) -> String {
    format!("COALESCE({a}ap_visibility, '') <> 'direct'")
}
